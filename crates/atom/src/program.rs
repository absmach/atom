//! Atom inside a program of your own.
//!
//! ```no_run
//! use atom::program::{Atom, Context, Fault};
//! use serde::Deserialize;
//! use uuid::Uuid;
//!
//! #[derive(Deserialize)]
//! struct Reserve {
//!     quantity: i64,
//! }
//!
//! async fn reserve(ctx: Context, input: Reserve) -> Result<Uuid, Fault> {
//!     if input.quantity <= 0 {
//!         return Err(Fault::invalid("quantity must be more than 0"));
//!     }
//!     let item = ctx.get("Item", ctx.target()).await?;
//!     let left = serde_json::json!({ "stock": { "add": -input.quantity } });
//!     ctx.update("Item", ctx.target(), &left, item.revision()).await?;
//!     Ok(ctx.target())
//! }
//!
//! fn main() -> anyhow::Result<()> {
//!     Atom::new().operation("Item.reserve", reserve).run()
//! }
//! ```
//!
//! That is the whole of Atom, set up by the same environment, with the code of
//! the app's operations in it. The `atom-server` program is this program with none.
//!
//! `atom test` starts it as `<program> test <file>`, on a SQLite database that
//! it filled: it makes the calls of the app's `access.tests.toml` and ends.

use std::future::Future;
use std::time::Duration;

use anyhow::Context as _;
use serde::{de::DeserializeOwned, Serialize};
use tokio_util::sync::CancellationToken;
use tracing_subscriber::EnvFilter;

pub use atom_app::operations::{Context, Fault, Input, Operations, Record};

use crate::{config, runtime, shutdown};

// Suppress Lapin's raw payload dump; our publisher logs the decoded event.
const LAPIN_RETURNED_MESSAGE_FILTER: &str = "lapin::returned_messages=error";

/// Atom, and the code of your own it runs.
#[derive(Default)]
pub struct Atom {
    operations: Operations,
}

impl Atom {
    pub fn new() -> Self {
        Self::default()
    }

    /// `code` is the operation `proton.toml` gives the handler `native:<name>`.
    /// Atom calls it in a transaction, and again from its start when another's
    /// write came first: it does nothing that a rollback does not undo. It
    /// answers with the `result` that is declared there.
    pub fn operation<I, O, F, Fut>(mut self, name: &str, code: F) -> Self
    where
        I: DeserializeOwned,
        O: Serialize,
        F: Fn(Context, I) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<O, Fault>> + Send + 'static,
    {
        self.operations = self.operations.operation(name, code);
        self
    }

    /// How long one call of an operation may take, its retries included: 5
    /// seconds without this.
    pub fn time_limit(mut self, time: Duration) -> Self {
        self.operations = self.operations.time_limit(time);
        self
    }

    /// How many operations run at once: 32 without this.
    pub fn at_once(mut self, calls: usize) -> Self {
        self.operations = self.operations.at_once(calls);
        self
    }

    /// Serve until the process is told to stop. It reads the environment and
    /// `.env`, sets up logging, and has an async runtime of its own: call it
    /// from a plain `main`.
    pub fn run(self) -> anyhow::Result<()> {
        let executor = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        let mut args = std::env::args().skip(1);
        let result = match (args.next().as_deref(), args.next()) {
            (Some("test"), Some(file)) => executor.block_on(test(self.operations, &file)),
            _ => executor.block_on(serve(self.operations)),
        };
        // Native HSM calls may outlive their request timeout. Do not hang forever
        // while Tokio waits for its blocking pool after the drain deadline expires.
        executor.shutdown_timeout(Duration::from_secs(1));
        result
    }
}

/// Make the calls of the app's tests on the database in `file`, and print what
/// became of them as the one line of the output. The settings of the code have
/// their defaults, so that a test says the same on every machine. Its secrets
/// are not asked for: a test calls no other service.
async fn test(operations: Operations, file: &str) -> anyhow::Result<()> {
    let app = atom_app::atom_project().map_err(|e| anyhow::anyhow!("Atom's Proton app: {e}"))?;
    let dir = app.dir().context("ATOM_APP_DIR names no app")?;
    let suite = proton_core::project::load(dir)?.suite.unwrap_or_default();
    let env = |name: &str| match app.settings().iter().find(|of| of.name == name) {
        Some(of) if of.default.is_some() => Err(std::env::VarError::NotPresent),
        Some(_) => std::env::var(name),
        None => Ok("a secret".into()),
    };
    let operations = runtime::ready(app, operations, env).await?;
    let pool = config::DbPoolConfig::default();
    let db = crate::db::Database::connect(&format!("sqlite://{file}"), &pool).await?;
    let results = app.calls(&db, &operations, suite).await?;
    println!("{}", serde_json::to_string(&results)?);
    Ok(())
}

async fn serve(operations: Operations) -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    let cfg = config::Config::from_env()?;
    init_tracing(&cfg.logging)?;
    tracing::info!(
        version = crate::build_info::VERSION,
        revision = crate::build_info::REVISION,
        "starting atom"
    );
    let drain_timeout = Duration::from_secs(cfg.http_server.shutdown_drain_timeout_secs);
    let stop = CancellationToken::new();
    let serving = runtime::run_with(cfg, operations, stop.clone(), drain_timeout);
    tokio::pin!(serving);
    tokio::select! {
        result = &mut serving => result,
        _ = shutdown::shutdown_signal() => {
            stop.cancel();
            // This outer deadline also covers a signal received during startup.
            tokio::time::timeout(drain_timeout, serving)
                .await
                .context("Atom shutdown deadline exceeded")?
        }
    }
}

fn tracing_filter(level: &str) -> anyhow::Result<EnvFilter> {
    let filter = EnvFilter::try_new(level)
        .context("ATOM_LOG_LEVEL/RUST_LOG must be a valid tracing filter")?
        .add_directive(
            LAPIN_RETURNED_MESSAGE_FILTER
                .parse()
                .context("the static lapin tracing filter must be valid")?,
        );
    Ok(filter)
}

fn init_tracing(logging: &config::LoggingConfig) -> anyhow::Result<()> {
    let filter = tracing_filter(&logging.level)?;

    match logging.format {
        config::LogFormat::Text => tracing_subscriber::fmt().with_env_filter(filter).init(),
        config::LogFormat::Json => tracing_subscriber::fmt()
            .json()
            .with_env_filter(filter)
            .init(),
    }

    Ok(())
}

#[cfg(test)]
mod tracing_tests {
    use super::*;
    use std::{
        io::Write,
        sync::{Arc, Mutex},
    };

    #[derive(Clone)]
    struct SharedWriter(Arc<Mutex<Vec<u8>>>);

    impl Write for SharedWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("capture buffer lock").write(buf)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn tracing_suppresses_lapin_returned_message_byte_dump() {
        let output = Arc::new(Mutex::new(Vec::new()));
        let writer_output = Arc::clone(&output);
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_env_filter(tracing_filter("warn").expect("valid tracing filter"))
            .with_writer(move || SharedWriter(Arc::clone(&writer_output)))
            .finish();

        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!(
                target: "lapin::returned_messages",
                data = ?[123_u8, 34, 101, 118, 101, 110, 116],
                "Server returned us a message"
            );
            tracing::warn!(
                target: "atom::events::publisher",
                payload = %r#"{"event":"resource.create"}"#,
                "AMQP broker returned an unroutable event"
            );
        });

        let output = String::from_utf8(output.lock().expect("capture buffer lock").clone())
            .expect("tracing output is UTF-8");
        assert!(!output.contains("Server returned us a message"));
        assert!(!output.contains("[123, 34, 101"));
        assert!(output.contains("AMQP broker returned an unroutable event"));
        assert!(output.contains(r#"{"event":"resource.create"}"#));
    }
}
