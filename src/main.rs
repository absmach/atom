use anyhow::Context;
use atom::{
    cli::{Cli, Command, SqliteCommand},
    config, runtime, shutdown,
};
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use tracing_subscriber::EnvFilter;

// Suppress Lapin's raw payload dump; our publisher logs the decoded event.
const LAPIN_RETURNED_MESSAGE_FILTER: &str = "lapin::returned_messages=error";

fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    let command = Cli::parse()?;
    match command {
        Command::Help(text) => {
            println!("{text}");
            Ok(())
        }
        Command::Version => {
            println!(
                "atom {} ({})",
                atom::build_info::VERSION,
                atom::build_info::REVISION
            );
            Ok(())
        }
        other => {
            let executor = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?;
            let result = executor.block_on(run_command(other));
            // Native HSM calls may outlive their request timeout. Do not hang forever
            // while Tokio waits for its blocking pool after the drain deadline expires.
            executor.shutdown_timeout(Duration::from_secs(1));
            result
        }
    }
}

async fn run_command(command: Command) -> anyhow::Result<()> {
    match command {
        Command::Help(_) | Command::Version => Ok(()),
        Command::Serve { grpc } => {
            run_server(
                "serve",
                runtime::RuntimeOptions {
                    serve_http: true,
                    serve_grpc: grpc,
                    run_workers: true,
                },
                "atom",
                Duration::ZERO,
            )
            .await
        }
        Command::Api { grpc } => {
            run_server(
                "api",
                runtime::RuntimeOptions::api(grpc),
                "api",
                Duration::ZERO,
            )
            .await
        }
        Command::Worker { lock_wait_secs } => {
            run_server(
                "worker",
                runtime::RuntimeOptions::worker(),
                "worker",
                Duration::from_secs(lock_wait_secs),
            )
            .await
        }
        Command::Migrate { lock_wait_secs } => {
            let cfg = config::Config::from_env()?;
            init_tracing(&cfg.logging, false)?;
            runtime::run_migrate(
                &cfg.database_url,
                &cfg.db_pool,
                Duration::from_secs(lock_wait_secs),
            )
            .await
        }
        Command::Bootstrap {
            file,
            lock_wait_secs,
        } => {
            let cfg = config::Config::from_env()?;
            init_tracing(&cfg.logging, false)?;
            runtime::run_bootstrap(cfg, file, Duration::from_secs(lock_wait_secs)).await
        }
        Command::Job {
            kind,
            lock_wait_secs,
            json,
        } => {
            let cfg = config::Config::from_env()?;
            init_tracing(&cfg.logging, json)?;
            let summary = runtime::run_job(cfg, kind, Duration::from_secs(lock_wait_secs)).await?;
            emit_output(&summary, json)
        }
        Command::Appspec(cmd) => {
            let cfg = config::Config::from_env()?;
            let json = cmd.is_json();
            init_tracing(&cfg.logging, json)?;
            let outcome = runtime::run_appspec_cli(cfg, cmd).await?;
            emit_output(&outcome.output, json)?;
            if let Some(err) = outcome.failure {
                anyhow::bail!("{err}");
            }
            Ok(())
        }
        Command::Sqlite(SqliteCommand::Checkpoint {
            lock_wait_secs,
            json,
        }) => {
            let cfg = config::Config::from_env()?;
            init_tracing(&cfg.logging, json)?;
            let summary = runtime::run_sqlite_checkpoint(
                &cfg.database_url,
                &cfg.db_pool,
                Duration::from_secs(lock_wait_secs),
            )
            .await?;
            emit_output(&summary, json)
        }
        Command::Sqlite(SqliteCommand::Backup {
            out,
            blobs_dir,
            lock_wait_secs,
            json,
        }) => {
            let cfg = config::Config::from_env()?;
            init_tracing(&cfg.logging, json)?;
            let summary = runtime::run_sqlite_backup(
                &cfg.database_url,
                &cfg.db_pool,
                &out,
                blobs_dir.as_deref(),
                Duration::from_secs(lock_wait_secs),
            )
            .await?;
            emit_output(&summary, json)
        }
        Command::Sqlite(SqliteCommand::VerifyRestore { file, json }) => {
            let logging = config::LoggingConfig::from_env().unwrap_or_default();
            init_tracing(&logging, json)?;
            let report = runtime::run_sqlite_verify_restore(&file).await?;
            let value = serde_json::to_value(&report)?;
            emit_output(&value, json)
        }
    }
}

async fn run_server(
    mode: &str,
    opts: runtime::RuntimeOptions,
    role: &str,
    lock_wait: Duration,
) -> anyhow::Result<()> {
    let cfg = config::Config::from_env()?;
    init_tracing(&cfg.logging, false)?;
    tracing::info!(
        version = atom::build_info::VERSION,
        revision = atom::build_info::REVISION,
        mode = mode,
        grpc = opts.serve_grpc,
        workers = opts.run_workers,
        "starting atom"
    );
    let drain_timeout = Duration::from_secs(cfg.http_server.shutdown_drain_timeout_secs);
    let stop = CancellationToken::new();
    let serving =
        runtime::run_with_options(cfg, opts, role, lock_wait, stop.clone(), drain_timeout);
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

fn emit_output(value: &serde_json::Value, json: bool) -> anyhow::Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(value)?);
    } else {
        println!("{value}");
    }
    Ok(())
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

fn init_tracing(logging: &config::LoggingConfig, stderr_only: bool) -> anyhow::Result<()> {
    let filter = tracing_filter(&logging.level)?;

    match (logging.format, stderr_only) {
        (config::LogFormat::Text, false) => {
            tracing_subscriber::fmt().with_env_filter(filter).init()
        }
        (config::LogFormat::Text, true) => tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(std::io::stderr)
            .init(),
        (config::LogFormat::Json, false) => tracing_subscriber::fmt()
            .json()
            .with_env_filter(filter)
            .init(),
        (config::LogFormat::Json, true) => tracing_subscriber::fmt()
            .json()
            .with_env_filter(filter)
            .with_writer(std::io::stderr)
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
