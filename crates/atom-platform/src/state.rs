use std::sync::Arc;

use tokio::sync::RwLock;

use crate::{
    cache::CacheClient, callout::CalloutService, config::Config, db::Database,
    events::publisher::EventPublisher, keys::ActiveKeys, rate_limit::RateLimiter,
    storage::StorageResolver,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrpcRuntimeState {
    Starting,
    Serving,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrpcRuntimeStatus {
    pub state: GrpcRuntimeState,
    pub address: String,
    pub message: String,
}

impl GrpcRuntimeStatus {
    pub fn starting(address: impl Into<String>) -> Self {
        let address = address.into();
        Self {
            state: GrpcRuntimeState::Starting,
            message: format!("starting on {address}"),
            address,
        }
    }

    pub fn serving(address: impl Into<String>) -> Self {
        let address = address.into();
        Self {
            state: GrpcRuntimeState::Serving,
            message: format!("serving on {address}"),
            address,
        }
    }

    pub fn error(address: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            state: GrpcRuntimeState::Error,
            address: address.into(),
            message: message.into(),
        }
    }
}

tokio::task_local! {
    /// Set while a request that may only read is served.
    static READS_ONLY: ();
}

#[derive(Clone)]
pub struct AppState {
    /// Backend-neutral database handle. Storage code that has not yet moved
    /// onto `Database`/`DbTransaction` reaches the pool through
    /// [`AppState::pool`] rather than this field directly, so a repository
    /// migration to the façade never touches transport call sites.
    pub db: Database,
    /// The same database over connections that cannot write, for requests
    /// that only read as someone else. `None` when that is off.
    reader: Option<Database>,
    /// Tracks database work that can outlive a request during runtime drain.
    pub background_tasks: tokio_util::task::TaskTracker,
    pub config: Config,
    /// Unexpected missing declarations accepted at startup in warning mode.
    pub missing_app_requirements: usize,
    pub keys: Arc<RwLock<ActiveKeys>>,
    pub rate_limiter: Arc<RateLimiter>,
    /// Delivers domain events out of the outbox (see `src/events/mod.rs`).
    /// `None` (the default) means no broker is configured: event publishing
    /// is a complete no-op — no outbox rows are written, no poller runs.
    /// Set via [`AppState::with_event_publisher`], since connecting to a
    /// broker is an async operation `AppState::new` (sync) can't perform.
    pub event_publisher: Option<Arc<dyn EventPublisher>>,
    /// Callout service — dispatches per-op callouts to configured external
    /// policy endpoints. When callouts are disabled or unconfigured, this is
    /// a cheap no-op ([`CalloutService::disabled`]).
    pub callouts: CalloutService,
    /// The code of the app's operations, registered before Atom serves.
    pub operations: Arc<atom_app::operations::Operations>,
    /// Wakes who runs the app's jobs, or waits for one: one was started that
    /// can run now. It says `true` once Atom stops.
    pub jobs: Arc<tokio::sync::watch::Sender<bool>>,
    /// Sends the requests of the app's functions and hooks.
    pub outbound: Arc<crate::outbound::Outbound>,
    /// `None` when caching is disabled or unconfigured — every call site
    /// checks this and falls through to Postgres, so the service runs
    /// cache-free with zero behavior change (this is what keeps `cargo test`
    /// and local dev working without Redis).
    pub cache: Option<Arc<CacheClient>>,
    /// Where file bytes live (`src/storage/`). Disabled unless
    /// `ATOM_STORAGE_BACKEND` is set; installed via [`AppState::with_storage`].
    pub storage: StorageResolver,
    grpc_status: Arc<RwLock<GrpcRuntimeStatus>>,
}

impl AppState {
    pub fn new(
        db: impl Into<Database>,
        config: Config,
        keys: ActiveKeys,
        cache: Option<CacheClient>,
    ) -> Self {
        let grpc_status = GrpcRuntimeStatus::starting(config.grpc_addr.clone());
        let outbound = crate::outbound::Outbound::new(config.app_local_hosts.clone());
        AppState {
            db: db.into(),
            reader: None,
            missing_app_requirements: 0,
            background_tasks: tokio_util::task::TaskTracker::new(),
            config,
            keys: Arc::new(RwLock::new(keys)),
            rate_limiter: Arc::new(RateLimiter::default()),
            event_publisher: None,
            callouts: CalloutService::disabled(),
            operations: Arc::default(),
            jobs: Arc::default(),
            outbound: Arc::new(outbound),
            cache: cache.map(Arc::new),
            storage: StorageResolver::disabled(),
            grpc_status: Arc::new(RwLock::new(grpc_status)),
        }
    }

    /// State for tests that must never reach a database (see
    /// [`Database::unreachable_for_tests`]), so a guard that runs before any
    /// query is the only thing that can answer. Like `Config::for_tests`, it
    /// is not gated on `cfg(test)`, so other crates' tests can use it.
    pub fn for_tests_without_database() -> Self {
        use crate::keys::LoadedKey;

        let primary = LoadedKey {
            kid: "test".into(),
            public_key_pem: String::new(),
            private_key_pem: String::new(),
            x_b64: String::new(),
            y_b64: String::new(),
        };
        AppState::new(
            Database::unreachable_for_tests(),
            Config::for_tests(),
            ActiveKeys {
                primary,
                standby: None,
            },
            None,
        )
    }

    /// Installs an event publisher (e.g. the AMQP-backed one, once connected
    /// in `main.rs`, or a test-only mock that records calls). Does not
    /// affect any other field.
    pub fn with_event_publisher(mut self, publisher: Arc<dyn EventPublisher>) -> Self {
        self.event_publisher = Some(publisher);
        self
    }

    /// Installs a built callout service (built in `main.rs` because endpoint
    /// setup — TLS/mTLS load, gRPC connect — is async). Defaults to
    /// [`CalloutService::disabled`] when unset.
    pub fn with_callouts(mut self, callouts: CalloutService) -> Self {
        self.callouts = callouts;
        self
    }

    /// Installs the code of the app's operations.
    pub fn with_operations(mut self, operations: atom_app::operations::Operations) -> Self {
        self.operations = Arc::new(operations);
        self
    }

    /// Installs the file storage resolver (built from configuration in
    /// `runtime::initialize`, or a test's own store).
    pub fn with_storage(mut self, storage: StorageResolver) -> Self {
        self.storage = storage;
        self
    }

    /// Opens the connections that cannot write ([`AppState::reading_only`]).
    pub async fn with_reader(mut self) -> anyhow::Result<Self> {
        self.reader = Some(self.db.read_only(&self.config.db_pool).await?);
        Ok(self)
    }

    /// Does `work` with [`AppState::pool`] over connections that cannot
    /// write; `None`, and no work done, when there are none.
    pub async fn reading_only<F: std::future::Future>(&self, work: F) -> Option<F::Output> {
        self.reader.as_ref()?;
        Some(READS_ONLY.scope((), work).await)
    }

    /// The database handle every repository and service takes as `&Database`.
    pub fn pool(&self) -> &Database {
        match &self.reader {
            Some(reader) if READS_ONLY.try_with(|()| ()).is_ok() => reader,
            _ => &self.db,
        }
    }

    /// Closes every connection, once all work has ended.
    pub async fn close(&self) {
        if let Some(reader) = &self.reader {
            reader.close().await;
        }
        self.db.close().await;
    }

    /// Opens a new top-level transaction through the façade, replacing the
    /// old `state.pool().begin()` (which returned a bare `sqlx::Transaction`)
    /// now that mutation call sites hand transactions to backend-neutral
    /// commit helpers as [`crate::db::DbTransaction`].
    pub async fn begin(&self) -> Result<crate::db::DbTransaction<'static>, sqlx::Error> {
        self.pool().begin().await
    }

    pub async fn grpc_status(&self) -> GrpcRuntimeStatus {
        self.grpc_status.read().await.clone()
    }

    pub async fn set_grpc_status(&self, status: GrpcRuntimeStatus) {
        *self.grpc_status.write().await = status;
    }
}
