//! Counts the statements SQLx runs, without those that only begin and end a
//! transaction or a savepoint.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

use tracing_subscriber::{layer::Context, prelude::*, Layer};

static COUNTING: AtomicBool = AtomicBool::new(false);
static COUNTED: AtomicUsize = AtomicUsize::new(0);

/// SQLx says what it ran as `tracing` events: listen to them alone.
struct Statements;

impl<S: tracing::Subscriber> Layer<S> for Statements {
    fn register_callsite(
        &self,
        of: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        match of.target() == "sqlx::query" {
            true => tracing::subscriber::Interest::sometimes(),
            false => tracing::subscriber::Interest::never(),
        }
    }

    fn enabled(&self, of: &tracing::Metadata<'_>, _: Context<'_, S>) -> bool {
        of.target() == "sqlx::query" && COUNTING.load(Relaxed)
    }

    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        event.record(&mut Summary);
    }
}

/// Counts an event by its `summary`: how the statement begins.
struct Summary;

impl tracing::field::Visit for Summary {
    fn record_str(&mut self, field: &tracing::field::Field, text: &str) {
        let control = ["BEGIN", "COMMIT", "ROLLBACK", "SAVEPOINT", "RELEASE"];
        if field.name() == "summary" && !control.iter().any(|c| text.starts_with(c)) {
            COUNTED.fetch_add(1, Relaxed);
        }
    }

    fn record_debug(&mut self, _: &tracing::field::Field, _: &dyn std::fmt::Debug) {}
}

/// Before anything is counted. Once does for a process.
pub fn watch() {
    let _ = tracing_subscriber::registry().with(Statements).try_init();
}

/// The statements of the whole process between two moments.
pub struct Count;

impl Count {
    pub fn start() -> Self {
        COUNTED.store(0, Relaxed);
        COUNTING.store(true, Relaxed);
        Self
    }

    pub fn end(self) -> usize {
        COUNTING.store(false, Relaxed);
        COUNTED.load(Relaxed)
    }
}
