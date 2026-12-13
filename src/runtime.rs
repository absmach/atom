//! Standalone Atom startup and coordinated shutdown.
//!
//! The configured database owns durable application state. Each process recreates its pools,
//! keys and clients from the database and externally supplied configuration.

mod storage;

use anyhow::Context;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{
    appspec::{self, ApplyAppSpecInput, PlanAppSpecInput},
    audit,
    auth::AuthContext,
    bootstrap, cache, callout, certs, cli, config, db, events, grpc, http_server, identity, keys,
    metrics, purge, routes,
    state::{self, AppState, GrpcRuntimeStatus},
};

/// Selects which Atom runtime surfaces and maintenance loops are active in a
/// process. `combined()` runs everything; `api(...)` runs listeners without
/// background maintenance workers; `worker()` runs maintenance workers without
/// network listeners.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuntimeOptions {
    pub serve_http: bool,
    pub serve_grpc: bool,
    pub run_workers: bool,
}

impl RuntimeOptions {
    pub const fn combined() -> Self {
        Self {
            serve_http: true,
            serve_grpc: true,
            run_workers: true,
        }
    }

    pub const fn api(serve_grpc: bool) -> Self {
        Self {
            serve_http: true,
            serve_grpc,
            run_workers: false,
        }
    }

    pub const fn worker() -> Self {
        Self {
            serve_http: false,
            serve_grpc: false,
            run_workers: true,
        }
    }
}

impl Default for RuntimeOptions {
    fn default() -> Self {
        Self::combined()
    }
}

/// Initializes persisted state; callers own logging and the process runtime.
pub async fn initialize(cfg: config::Config) -> anyhow::Result<AppState> {
    initialize_with_lock_wait(cfg, "atom", Duration::ZERO).await
}

/// Initializes persisted state using an explicit SQLite lock role and wait
/// timeout.
pub async fn initialize_with_lock_wait(
    cfg: config::Config,
    role: &str,
    lock_wait: Duration,
) -> anyhow::Result<AppState> {
    metrics::init(cfg.metrics.enabled);
    let database =
        db::Database::connect_with_options(&cfg.database_url, &cfg.db_pool, role, lock_wait)
            .await?;
    log_database_connected(&cfg.database_url, &database);
    let pool = database.clone();
    let bootstrap_cfg = match cfg.bootstrap_file.as_deref() {
        Some(path) => Some(bootstrap::load(Path::new(path)).await?),
        None => None,
    };

    database.run_migrations().await?;
    tracing::info!("migrations applied");

    let cache = init_cache(&cfg.cache).await?;
    apply_bootstrap_state(&pool, &cfg, bootstrap_cfg.as_ref(), cache.as_ref()).await?;

    let active_keys = keys::load_active_keys(&pool, &cfg.signing_keys).await?;

    let callouts_config = callout::CalloutsConfig::load_from_env().await?;
    let callout_service = callout::CalloutService::build(callouts_config).await?;
    // Storage is built and checked before serving so a misconfigured or
    // unreachable backend fails startup, not the first upload.
    let storage = crate::storage::build(&cfg.storage)
        .await
        .context("configure file storage")?;
    storage
        .check_writable()
        .await
        .context("file storage is not reachable and writable")?;
    let mut state = state::AppState::new(database, cfg.clone(), active_keys, cache)
        .with_callouts(callout_service)
        .with_storage(storage);
    if cfg.events.enabled() {
        let publisher = events::publisher::AmqpPublisher::connect(&cfg.events)
            .await
            .with_context(|| {
                "failed to connect to the configured AMQP broker for event publishing"
            })?;
        state = state.with_event_publisher(std::sync::Arc::new(publisher));
        tracing::info!(
            "event publishing enabled (AMQP exchange {:?}, routing key {})",
            cfg.events.amqp_exchange,
            cfg.events.amqp_routing_key
        );
    } else {
        tracing::info!("event publishing disabled (ATOM_EVENTS_AMQP_URL not set)");
    }
    Ok(state)
}

/// Initializes persisted state for `atom worker` without HTTP/gRPC listeners,
/// callout clients, or config-file bootstrap.
pub async fn initialize_worker(
    cfg: config::Config,
    lock_wait: Duration,
) -> anyhow::Result<AppState> {
    metrics::init(cfg.metrics.enabled);
    let database =
        db::Database::connect_with_options(&cfg.database_url, &cfg.db_pool, "worker", lock_wait)
            .await?;
    log_database_connected(&cfg.database_url, &database);
    let pool = database.clone();

    database.run_migrations().await?;
    tracing::info!("migrations applied");

    certs::authority::key_provider::validate_startup(&pool, &cfg.pki_ca_keys).await?;
    keys::bootstrap_if_needed(&pool, &cfg.signing_keys).await?;
    let active_keys = keys::load_active_keys(&pool, &cfg.signing_keys).await?;

    let storage = crate::storage::build(&cfg.storage)
        .await
        .context("configure file storage")?;
    storage
        .check_writable()
        .await
        .context("file storage is not reachable and writable")?;

    let mut state =
        state::AppState::new(database, cfg.clone(), active_keys, None).with_storage(storage);
    if cfg.events.enabled() {
        let publisher = events::publisher::AmqpPublisher::connect(&cfg.events)
            .await
            .with_context(|| {
                "failed to connect to the configured AMQP broker for event publishing"
            })?;
        state = state.with_event_publisher(std::sync::Arc::new(publisher));
        tracing::info!(
            "event publishing enabled (AMQP exchange {:?}, routing key {})",
            cfg.events.amqp_exchange,
            cfg.events.amqp_routing_key
        );
    }
    Ok(state)
}

fn log_database_connected(url: &str, database: &db::Database) {
    match db::location(url) {
        Ok(loc) => tracing::info!(backend = %loc.kind, location = %loc, "database connected"),
        Err(_) => tracing::info!(backend = %database.kind(), "database connected"),
    }
}

async fn apply_bootstrap_state(
    pool: &db::Database,
    cfg: &config::Config,
    bootstrap_cfg: Option<&bootstrap::BootstrapConfig>,
    cache: Option<&cache::CacheClient>,
) -> anyhow::Result<()> {
    certs::authority::key_provider::validate_startup(pool, &cfg.pki_ca_keys).await?;

    if let Some(ref path) = cfg.pki_root_cert_path {
        bootstrap_pki_root(pool, path).await?;
    }

    match (
        cfg.pki_platform_intermediate_cert_path.as_deref(),
        cfg.pki_platform_intermediate_key_path.as_deref(),
    ) {
        (Some(cert_path), Some(key_path)) => {
            bootstrap_platform_intermediate(pool, &cfg.pki_ca_keys, cert_path, key_path).await?;
        }
        (Some(_), None) | (None, Some(_)) => {
            tracing::warn!(
                "ATOM_PKI_PLATFORM_INTERMEDIATE_CERT_PATH and \
                 ATOM_PKI_PLATFORM_INTERMEDIATE_KEY_PATH must be set together; \
                 skipping platform intermediate bootstrap"
            );
        }
        (None, None) => {}
    }

    if let Some(ref secret) = cfg.admin_secret {
        bootstrap_admin_credentials(pool, cfg.admin_entity_id, secret).await?;
    }
    if let Some(ref secret) = cfg.service_secret {
        bootstrap_password_credentials(pool, cfg.service_entity_id, secret, "service").await?;
    }

    if let (Some(path), Some(bootstrap_cfg)) = (cfg.bootstrap_file.as_deref(), bootstrap_cfg) {
        bootstrap::apply_with_cache_and_events(
            pool,
            &cfg.signing_keys,
            bootstrap_cfg,
            cache,
            cfg.events.enabled(),
        )
        .await?;
        tracing::info!("bootstrap file applied: {path}");
    }

    keys::bootstrap_if_needed(pool, &cfg.signing_keys).await?;
    Ok(())
}

/// Runs all enabled Atom surfaces and drains their database work on shutdown.
/// A drain timeout is an error, never a successful graceful shutdown.
pub async fn run(
    cfg: config::Config,
    shutdown: CancellationToken,
    drain_timeout: Duration,
) -> anyhow::Result<()> {
    run_with_options(
        cfg,
        RuntimeOptions::combined(),
        "atom",
        Duration::ZERO,
        shutdown,
        drain_timeout,
    )
    .await
}

/// Runs the selected Atom runtime surfaces/workers and drains cleanly on
/// shutdown (checkpointing SQLite WAL before closing the pool).
pub async fn run_with_options(
    cfg: config::Config,
    opts: RuntimeOptions,
    role: &str,
    lock_wait: Duration,
    shutdown: CancellationToken,
    drain_timeout: Duration,
) -> anyhow::Result<()> {
    if drain_timeout.is_zero() {
        anyhow::bail!("Atom drain timeout must be positive");
    }
    let state = if !opts.serve_http && !opts.serve_grpc && opts.run_workers {
        initialize_worker(cfg, lock_wait).await?
    } else {
        initialize_with_lock_wait(cfg, role, lock_wait).await?
    };
    serve_with_options(state, opts, shutdown, drain_timeout, None).await
}

pub async fn serve(
    state: AppState,
    shutdown: CancellationToken,
    drain_timeout: Duration,
) -> anyhow::Result<()> {
    serve_inner(state, shutdown, drain_timeout, None).await
}

async fn serve_inner(
    state: AppState,
    shutdown: CancellationToken,
    drain_timeout: Duration,
    ready: Option<CancellationToken>,
) -> anyhow::Result<()> {
    serve_with_options(
        state,
        RuntimeOptions::combined(),
        shutdown,
        drain_timeout,
        ready,
    )
    .await
}

async fn serve_with_options(
    state: AppState,
    opts: RuntimeOptions,
    shutdown: CancellationToken,
    drain_timeout: Duration,
    ready: Option<CancellationToken>,
) -> anyhow::Result<()> {
    if drain_timeout.is_zero() {
        anyhow::bail!("Atom drain timeout must be positive");
    }
    if !opts.serve_http && !opts.serve_grpc && !opts.run_workers {
        anyhow::bail!("Atom runtime requires at least one enabled surface or worker");
    }
    let cfg = state.config.clone();

    let grpc_parts = if opts.serve_grpc {
        let grpc_addr = cfg.grpc_addr.parse()?;
        let grpc_listener = grpc::bind_listener(grpc_addr).await?;
        let grpc_bound_addr = grpc_listener.local_addr()?;
        let grpc_tls = grpc::load_tls_config(&cfg).await?;
        state
            .set_grpc_status(GrpcRuntimeStatus::starting(grpc_bound_addr.to_string()))
            .await;
        Some((grpc_listener, grpc_tls))
    } else {
        state.set_grpc_status(GrpcRuntimeStatus::disabled()).await;
        None
    };

    let http_parts = if opts.serve_http {
        let enrollment = certs::enrollment::tls::prepare(&state).await?;
        let http_listener = tokio::net::TcpListener::bind(&cfg.listen_addr).await?;
        Some((enrollment, http_listener))
    } else {
        None
    };

    let api_stop = shutdown.child_token();
    let jobs_stop = CancellationToken::new();
    let mut workers = JoinSet::new();
    if opts.run_workers {
        for (name, handle) in [
            (
                "agents",
                crate::agents::spawn(state.clone(), jobs_stop.clone()),
            ),
            (
                "audit",
                audit::spawn_retention_cleanup_with_shutdown(state.clone(), jobs_stop.clone()),
            ),
            (
                "purge",
                purge::spawn_purge_cleanup_with_shutdown(state.clone(), jobs_stop.clone()),
            ),
            (
                "refresh_tokens",
                purge::spawn_refresh_token_cleanup_with_shutdown(state.clone(), jobs_stop.clone()),
            ),
            (
                "events",
                events::spawn_event_publisher_with_shutdown(state.clone(), jobs_stop.clone()),
            ),
            (
                "pki",
                certs::lifecycle::spawn_with_shutdown(state.clone(), jobs_stop.clone()),
            ),
            (
                "blob_deletions",
                crate::files::worker::spawn_blob_deletion_with_shutdown(
                    state.clone(),
                    jobs_stop.clone(),
                ),
            ),
        ] {
            if let Some(handle) = handle {
                workers.spawn(async move { (name, handle.await) });
            }
        }
    }

    let mut servers = JoinSet::new();
    if let Some((grpc_listener, grpc_tls)) = grpc_parts {
        let grpc_state = state.clone();
        let grpc_stop = api_stop.clone();
        servers.spawn(async move {
            (
                "grpc",
                grpc::serve_with_shutdown(
                    grpc_listener,
                    grpc_state,
                    grpc_tls,
                    grpc_stop.cancelled_owned(),
                )
                .await,
            )
        });
    }
    if let Some((enrollment, http_listener)) = http_parts {
        if let Some(prepared) = enrollment {
            let enrollment_state = state.clone();
            let enrollment_stop = api_stop.clone();
            servers.spawn(async move {
                (
                    "enrollment",
                    certs::enrollment::tls::serve_with_shutdown(
                        prepared,
                        enrollment_state,
                        enrollment_stop.cancelled_owned(),
                    )
                    .await,
                )
            });
        }
        let app = routes::create_router(state.clone());
        let http_stop = api_stop.clone();
        servers.spawn(async move {
            (
                "http",
                http_server::serve_with_shutdown(
                    http_listener,
                    app,
                    cfg.http_server,
                    cfg.rate_limits.ipv6_prefix_len,
                    http_stop.cancelled_owned(),
                )
                .await,
            )
        });
    }

    if !shutdown.is_cancelled() {
        if let Some(ready) = ready {
            ready.cancel();
        }
    }

    let mut outcome = if servers.is_empty() && workers.is_empty() {
        shutdown.cancelled().await;
        Ok(())
    } else {
        tokio::select! {
            biased;
            _ = shutdown.cancelled() => Ok(()),
            stopped = servers.join_next(), if !servers.is_empty() => match stopped {
                Some(Ok((name, Ok(())))) => Err(anyhow::anyhow!("Atom {name} server stopped unexpectedly")),
                Some(Ok((name, Err(error)))) => Err(error.context(format!("Atom {name} server failed"))),
                Some(Err(error)) => Err(anyhow::anyhow!("Atom server task failed: {error}")),
                None => Err(anyhow::anyhow!("Atom has no serving tasks")),
            },
            stopped = workers.join_next(), if !workers.is_empty() => match stopped {
                Some(Ok((name, Ok(())))) => Err(anyhow::anyhow!("Atom {name} worker stopped unexpectedly")),
                Some(Ok((name, Err(error)))) => Err(anyhow::anyhow!("Atom {name} worker failed: {error}")),
                Some(Err(error)) => Err(anyhow::anyhow!("Atom worker supervisor failed: {error}")),
                None => Err(anyhow::anyhow!("Atom worker supervision ended unexpectedly")),
            },
        }
    };
    api_stop.cancel();
    jobs_stop.cancel();

    let drain = async {
        while let Some(stopped) = servers.join_next().await {
            match stopped {
                Ok((_, Ok(()))) => {}
                Ok((name, Err(error))) => {
                    outcome = Err(error.context(format!("Atom {name} server failed during drain")));
                }
                Err(error) => {
                    outcome = Err(anyhow::anyhow!(
                        "Atom server task failed during drain: {error}"
                    ));
                }
            }
        }
        // API producers have stopped. Closing the tracker now cannot race a
        // new request-side callout audit spawn. Workers finish their active pass.
        state.background_tasks.close();
        state.background_tasks.wait().await;
        while let Some(stopped) = workers.join_next().await {
            match stopped {
                Ok((_, Ok(()))) => {}
                Ok((name, Err(error))) => {
                    outcome = Err(anyhow::anyhow!(
                        "Atom {name} worker failed during drain: {error}"
                    ));
                }
                Err(error) => {
                    outcome = Err(anyhow::anyhow!(
                        "Atom worker supervisor failed during drain: {error}"
                    ));
                }
            }
        }
        certs::authority::key_provider::wait_for_idle().await;
        if let Err(err) = state.pool().checkpoint_sqlite_truncate().await {
            tracing::warn!(error = %err, "SQLite WAL checkpoint on shutdown failed");
        }
        state.pool().close().await;
    };
    if tokio::time::timeout(drain_timeout, drain).await.is_err() {
        // Never wait past the deadline. The executable also bounds Tokio
        // shutdown because a native HSM call cannot be forcibly cancelled.
        servers.abort_all();
        workers.abort_all();
        anyhow::bail!(
            "Atom drain deadline exceeded; background database or native HSM work may remain"
        );
    }
    outcome
}

/// Applies database migrations, checkpoints SQLite WAL if applicable, and
/// closes the database cleanly.
pub async fn run_migrate(
    database_url: &str,
    db_pool: &config::DbPoolConfig,
    lock_wait: Duration,
) -> anyhow::Result<()> {
    let db =
        db::Database::connect_with_options(database_url, db_pool, "migrate", lock_wait).await?;
    log_database_connected(database_url, &db);
    let result = async {
        db.run_migrations().await?;
        tracing::info!("migrations applied");
        db.checkpoint_sqlite_truncate().await?;
        Ok::<(), anyhow::Error>(())
    }
    .await;
    db.close().await;
    result
}

/// Applies migrations, PKI bootstrap, admin/service credentials, YAML bootstrap,
/// and signing-key bootstrap idempotently, then exits.
pub async fn run_bootstrap(
    mut cfg: config::Config,
    file_override: Option<PathBuf>,
    lock_wait: Duration,
) -> anyhow::Result<()> {
    if let Some(path) = file_override {
        cfg.bootstrap_file = Some(path.to_string_lossy().into_owned());
    }
    let db =
        db::Database::connect_with_options(&cfg.database_url, &cfg.db_pool, "bootstrap", lock_wait)
            .await?;
    log_database_connected(&cfg.database_url, &db);
    let result = async {
        let bootstrap_cfg = match cfg.bootstrap_file.as_deref() {
            Some(path) => Some(bootstrap::load(Path::new(path)).await?),
            None => None,
        };
        db.run_migrations().await?;
        tracing::info!("migrations applied");
        let cache = init_cache(&cfg.cache).await?;
        apply_bootstrap_state(&db, &cfg, bootstrap_cfg.as_ref(), cache.as_ref()).await?;
        db.checkpoint_sqlite_truncate().await?;
        Ok::<(), anyhow::Error>(())
    }
    .await;
    db.close().await;
    result
}

/// Executes one bounded maintenance job pass and returns a JSON summary.
pub async fn run_job(
    cfg: config::Config,
    kind: cli::JobKind,
    lock_wait: Duration,
) -> anyhow::Result<serde_json::Value> {
    let role = format!("job:{}", kind.as_str());
    let db = db::Database::connect_with_options(&cfg.database_url, &cfg.db_pool, &role, lock_wait)
        .await?;
    let result = async {
        let summary = match kind {
            cli::JobKind::AuditRetention => {
                let outbox_deleted = events::cleanup_expired_outbox(
                    &db,
                    cfg.audit_retention.days,
                    cfg.events.outbox_max_attempts,
                    cfg.audit_retention.cleanup_batch_size,
                )
                .await?;
                let retention = audit::cleanup_expired(&db, cfg.audit_retention).await?;
                serde_json::json!({
                    "job": kind.as_str(),
                    "deleted_rows": retention.deleted_rows,
                    "outbox_deleted_rows": outbox_deleted,
                    "cutoff": retention.cutoff,
                })
            }
            cli::JobKind::Purge => {
                let summary = purge::purge_expired(&db, cfg.purge).await?;
                serde_json::json!({
                    "job": kind.as_str(),
                    "deleted_rows": summary.deleted_rows,
                    "cutoff": summary.cutoff,
                })
            }
            cli::JobKind::RefreshTokens => {
                let deleted_rows =
                    identity::refresh_tokens::purge_expired(&db, cfg.purge.batch_size).await?;
                serde_json::json!({
                    "job": kind.as_str(),
                    "deleted_rows": deleted_rows,
                })
            }
            cli::JobKind::Events => {
                if !cfg.events.enabled() {
                    serde_json::json!({
                        "job": kind.as_str(),
                        "enabled": false,
                        "delivered": 0,
                    })
                } else {
                    let publisher = events::publisher::AmqpPublisher::connect(&cfg.events)
                        .await
                        .with_context(|| {
                            "failed to connect to the configured AMQP broker for event publishing"
                        })?;
                    let delivered =
                        events::deliver_outbox_batch(&db, &publisher, &cfg.events).await?;
                    serde_json::json!({
                        "job": kind.as_str(),
                        "enabled": true,
                        "delivered": delivered,
                    })
                }
            }
            cli::JobKind::Pki => {
                let mut pki_cfg = cfg.pki_lifecycle;
                pki_cfg.enabled = true;
                let summary = certs::lifecycle::sweep_once(
                    &db,
                    pki_cfg,
                    cfg.events.enabled(),
                    chrono::Utc::now(),
                )
                .await?;
                serde_json::json!({
                    "job": kind.as_str(),
                    "lock_acquired": summary.lock_acquired,
                    "certificate_events": summary.certificate_events,
                    "authority_events": summary.authority_events,
                })
            }
            cli::JobKind::BlobDeletions => {
                let storage = crate::storage::build(&cfg.storage)
                    .await
                    .context("configure file storage")?;
                if !storage.enabled() {
                    serde_json::json!({
                        "job": kind.as_str(),
                        "enabled": false,
                        "deleted": 0,
                        "failed": 0,
                    })
                } else {
                    storage
                        .check_writable()
                        .await
                        .context("file storage is not reachable and writable")?;
                    let summary =
                        crate::files::worker::delete_due_with(&db, &cfg.storage, &storage).await?;
                    serde_json::json!({
                        "job": kind.as_str(),
                        "enabled": true,
                        "deleted": summary.deleted,
                        "failed": summary.failed,
                    })
                }
            }
            cli::JobKind::SqliteCheckpoint => {
                if db.kind() != db::DatabaseKind::Sqlite {
                    anyhow::bail!("sqlite-checkpoint job requires a SQLite DATABASE_URL");
                }
                db.checkpoint_sqlite_truncate().await?;
                serde_json::json!({
                    "job": kind.as_str(),
                    "checkpointed": true,
                })
            }
        };
        db.checkpoint_sqlite_truncate().await?;
        Ok::<serde_json::Value, anyhow::Error>(summary)
    }
    .await;
    db.close().await;
    result
}

/// Runs `PRAGMA wal_checkpoint(TRUNCATE)` under the SQLite single-owner lock.
pub async fn run_sqlite_checkpoint(
    database_url: &str,
    db_pool: &config::DbPoolConfig,
    lock_wait: Duration,
) -> anyhow::Result<serde_json::Value> {
    if db::classify_url(database_url)? != db::DatabaseKind::Sqlite {
        anyhow::bail!("`atom sqlite checkpoint` requires a SQLite DATABASE_URL");
    }
    let db =
        db::Database::connect_with_options(database_url, db_pool, "sqlite-checkpoint", lock_wait)
            .await?;
    let result = db.checkpoint_sqlite_truncate().await;
    db.close().await;
    result?;
    Ok(serde_json::json!({
        "status": "ok",
        "checkpointed": true,
    }))
}

/// Creates a self-contained SQLite backup (and optional local blobs snapshot +
/// manifest) under the SQLite single-owner lock.
pub async fn run_sqlite_backup(
    database_url: &str,
    db_pool: &config::DbPoolConfig,
    out: &Path,
    blobs_dir: Option<&Path>,
    lock_wait: Duration,
) -> anyhow::Result<serde_json::Value> {
    if db::classify_url(database_url)? != db::DatabaseKind::Sqlite {
        anyhow::bail!("`atom sqlite backup` requires a SQLite DATABASE_URL");
    }
    let protected_paths = sqlite_protected_paths(database_url)?;
    let out_owned = out.to_path_buf();
    let blobs_src_owned = blobs_dir.map(Path::to_path_buf);
    let blobs_dest_owned = blobs_dir.map(|_| append_path_suffix(out, ".blobs"));
    let blobs_stage_owned = blobs_dest_owned
        .as_ref()
        .map(|dest| append_path_suffix(dest, &format!(".tmp.{}", Uuid::new_v4())));
    let manifest_owned = blobs_dir.map(|_| append_path_suffix(out, ".manifest.json"));

    {
        let protected_for_check = protected_paths.clone();
        let out_for_check = out_owned.clone();
        let blobs_src_for_check = blobs_src_owned.clone();
        let blobs_dest_for_check = blobs_dest_owned.clone();
        let blobs_stage_for_check = blobs_stage_owned.clone();
        let manifest_for_check = manifest_owned.clone();
        tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
            validate_target_against_protected(
                "backup output",
                &out_for_check,
                &protected_for_check,
            )?;
            let out_stage = append_path_suffix(&out_for_check, &format!(".tmp.{}", Uuid::new_v4()));
            validate_target_against_protected(
                "backup output staging path",
                &out_stage,
                &protected_for_check,
            )?;
            if let Some(blobs_src) = blobs_src_for_check.as_deref() {
                let blobs_dest = blobs_dest_for_check
                    .as_deref()
                    .expect("blobs_dest present when blobs_dir is Some");
                let blobs_stage = blobs_stage_for_check
                    .as_deref()
                    .expect("blobs_stage present when blobs_dir is Some");
                let manifest_path = manifest_for_check
                    .as_deref()
                    .expect("manifest_path present when blobs_dir is Some");
                validate_snapshot_paths(blobs_src, &out_for_check)?;
                validate_snapshot_paths_with_stage(
                    blobs_src,
                    blobs_dest,
                    blobs_stage,
                    &protected_for_check,
                )?;
                validate_snapshot_paths(blobs_src, manifest_path)?;
                validate_target_against_protected(
                    "backup manifest",
                    manifest_path,
                    &protected_for_check,
                )?;
            }
            Ok(())
        })
        .await
        .map_err(|e| anyhow::anyhow!("backup path pre-validation failed: {e}"))??;
    }

    let db = db::Database::connect_with_options(database_url, db_pool, "sqlite-backup", lock_wait)
        .await?;
    let report = match db.backup_sqlite_to(out).await {
        Ok(report) => report,
        Err(err) => {
            db.close().await;
            return Err(err);
        }
    };

    let mut summary = match serde_json::to_value(&report) {
        Ok(summary) => summary,
        Err(err) => {
            db.close().await;
            return Err(err.into());
        }
    };
    if let (Some(blobs_src), Some(blobs_dest), Some(blobs_stage), Some(manifest_path)) = (
        blobs_src_owned,
        blobs_dest_owned,
        blobs_stage_owned,
        manifest_owned,
    ) {
        let blobs_dest_for_copy = blobs_dest.clone();
        let copy_res = tokio::task::spawn_blocking(move || {
            copy_dir_snapshot_with_stage(
                &blobs_src,
                &blobs_dest_for_copy,
                &blobs_stage,
                &protected_paths,
            )
        })
        .await
        .map_err(|e| anyhow::anyhow!("blob backup task failed: {e}"));
        db.close().await;
        let blob_files = copy_res??;

        let manifest = serde_json::json!({
            "db_path": report.path,
            "db_sha256": report.sha256,
            "size_bytes": report.size_bytes,
            "migration_count": report.migration_count,
            "created_at": chrono::Utc::now().to_rfc3339(),
            "blobs_dir": blobs_dest,
            "blob_count": blob_files.len(),
            "blob_files": blob_files,
        });
        let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
        let manifest_tmp = append_path_suffix(&manifest_path, &format!(".tmp.{}", Uuid::new_v4()));
        tokio::fs::write(&manifest_tmp, &manifest_bytes).await?;
        tokio::fs::rename(&manifest_tmp, &manifest_path).await?;

        if let Some(obj) = summary.as_object_mut() {
            obj.insert("blobs_dir".into(), serde_json::to_value(&blobs_dest)?);
            obj.insert(
                "manifest_path".into(),
                serde_json::to_value(&manifest_path)?,
            );
            obj.insert("blob_count".into(), serde_json::json!(blob_files.len()));
            obj.insert("blob_files".into(), serde_json::to_value(&blob_files)?);
        }
    } else {
        db.close().await;
    }
    Ok(summary)
}

/// Verifies a standalone SQLite backup file in an isolated read-only pool
/// without reading `Config::from_env()` or touching any live `.atom-lock`.
pub async fn run_sqlite_verify_restore(file: &Path) -> anyhow::Result<db::SqliteVerifyReport> {
    db::verify_sqlite_backup(file).await
}

/// Output from `atom appspec ...`, allowing `plan` to emit structured JSON
/// diff output before exiting non-zero on incompatibility or revision conflict.
#[derive(Debug, Clone)]
pub struct AppspecCliOutcome {
    pub output: serde_json::Value,
    pub failure: Option<String>,
}

fn placeholder_active_keys() -> keys::ActiveKeys {
    keys::ActiveKeys {
        primary: keys::LoadedKey {
            kid: "cli-unused".into(),
            public_key_pem: String::new(),
            private_key_pem: String::new(),
            x_b64: String::new(),
            y_b64: String::new(),
        },
        standby: None,
    }
}

/// Executes `atom appspec <capabilities|get|plan|apply>` directly against
/// `crate::appspec`, honoring SQLite single-owner locking (`--lock-wait-secs`)
/// and truncating the SQLite WAL after `apply`.
pub async fn run_appspec_cli(
    cfg: config::Config,
    cmd: cli::AppspecCommand,
) -> anyhow::Result<AppspecCliOutcome> {
    match cmd {
        cli::AppspecCommand::Capabilities { .. } => Ok(AppspecCliOutcome {
            output: serde_json::to_value(appspec::capabilities(&cfg))?,
            failure: None,
        }),
        cli::AppspecCommand::Get {
            tenant_id,
            app_id,
            lock_wait_secs,
            ..
        } => {
            let db = db::Database::connect_with_options(
                &cfg.database_url,
                &cfg.db_pool,
                "appspec-get",
                Duration::from_secs(lock_wait_secs),
            )
            .await?;
            let auth = AuthContext {
                entity_id: cfg.admin_entity_id,
                tenant_id,
                ..Default::default()
            };
            let state = AppState::new(db.clone(), cfg, placeholder_active_keys(), None);
            let result = appspec::get_appspec(&state, &auth, tenant_id, app_id).await;
            db.close().await;
            let found = result?;
            Ok(AppspecCliOutcome {
                output: serde_json::to_value(&found)?,
                failure: None,
            })
        }
        cli::AppspecCommand::Plan {
            file,
            tenant_id,
            expected_revision,
            allow_destructive,
            actor_id,
            lock_wait_secs,
            ..
        } => {
            let spec = read_and_parse_spec_file(&file).await?;
            let db = db::Database::connect_with_options(
                &cfg.database_url,
                &cfg.db_pool,
                "appspec-plan",
                Duration::from_secs(lock_wait_secs),
            )
            .await?;
            let auth = AuthContext {
                entity_id: actor_id.unwrap_or(cfg.admin_entity_id),
                tenant_id,
                ..Default::default()
            };
            let state = AppState::new(db.clone(), cfg, placeholder_active_keys(), None);
            let result = appspec::plan_appspec(
                &state,
                &auth,
                PlanAppSpecInput {
                    spec,
                    expected_revision,
                    allow_destructive,
                },
            )
            .await;
            db.close().await;
            let plan = result?;
            let failure = if !plan.compatible {
                Some(format!(
                    "AppSpec plan reported {} incompatible item(s)",
                    plan.blocked
                ))
            } else if !plan.revision_matches {
                Some(format!(
                    "AppSpec plan revision mismatch (current revision is {})",
                    plan.current_revision
                ))
            } else {
                None
            };
            Ok(AppspecCliOutcome {
                output: serde_json::to_value(&plan)?,
                failure,
            })
        }
        cli::AppspecCommand::Apply {
            file,
            tenant_id,
            expected_revision,
            request_id,
            allow_destructive,
            actor_id,
            lock_wait_secs,
            ..
        } => {
            let spec = read_and_parse_spec_file(&file).await?;
            let db = db::Database::connect_with_options(
                &cfg.database_url,
                &cfg.db_pool,
                "appspec-apply",
                Duration::from_secs(lock_wait_secs),
            )
            .await?;
            let cache = match init_cache(&cfg.cache).await {
                Ok(cache) => cache,
                Err(err) => {
                    db.close().await;
                    return Err(err);
                }
            };
            let auth = AuthContext {
                entity_id: actor_id.unwrap_or(cfg.admin_entity_id),
                tenant_id,
                ..Default::default()
            };
            let state = AppState::new(db.clone(), cfg, placeholder_active_keys(), cache);
            let result = appspec::apply_appspec(
                &state,
                &auth,
                ApplyAppSpecInput {
                    request_id: request_id.unwrap_or_else(Uuid::new_v4),
                    spec,
                    expected_revision,
                    allow_destructive,
                },
            )
            .await;
            let checkpoint_res = if result.is_ok() {
                db.checkpoint_sqlite_truncate().await
            } else {
                Ok(())
            };
            db.close().await;
            let applied = result?;
            checkpoint_res?;
            Ok(AppspecCliOutcome {
                output: serde_json::to_value(&applied)?,
                failure: None,
            })
        }
    }
}

async fn read_and_parse_spec_file(path: &Path) -> anyhow::Result<serde_json::Value> {
    let raw = tokio::fs::read_to_string(path)
        .await
        .with_context(|| format!("failed to read AppSpec file {}", path.display()))?;
    let is_json = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"));
    let parsed: serde_json::Value = if is_json {
        serde_json::from_str(&raw)
            .with_context(|| format!("invalid JSON AppSpec in {}", path.display()))?
    } else {
        serde_yaml::from_str(&raw)
            .with_context(|| format!("invalid YAML AppSpec in {}", path.display()))?
    };
    if !parsed.is_object() {
        anyhow::bail!(
            "AppSpec file {} must contain a YAML/JSON object",
            path.display()
        );
    }
    Ok(parsed)
}

fn append_path_suffix(base: &Path, suffix: &str) -> PathBuf {
    let mut os = base.as_os_str().to_owned();
    os.push(suffix);
    PathBuf::from(os)
}

fn resolve_snapshot_path(path: &Path) -> anyhow::Result<PathBuf> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut resolved = PathBuf::new();
    for component in abs.components() {
        match component {
            std::path::Component::Prefix(prefix) => resolved.push(prefix.as_os_str()),
            std::path::Component::RootDir => resolved.push(component.as_os_str()),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if resolved.exists() {
                    resolved = std::fs::canonicalize(&resolved)?;
                }
                resolved.pop();
            }
            std::path::Component::Normal(part) => {
                resolved.push(part);
                if resolved.exists() {
                    resolved = std::fs::canonicalize(&resolved)?;
                }
            }
        }
    }
    Ok(resolved)
}

fn sqlite_protected_paths(database_url: &str) -> anyhow::Result<Vec<(&'static str, PathBuf)>> {
    match db::sqlite::parse_location(database_url)? {
        db::sqlite::SqliteLocation::Memory => Ok(Vec::new()),
        db::sqlite::SqliteLocation::File(db_path) => Ok(vec![
            ("live SQLite database", db_path.clone()),
            (
                "live SQLite lock file",
                db::sqlite::SingleOwnerLock::lock_path_for(&db_path),
            ),
            ("live SQLite WAL file", append_path_suffix(&db_path, "-wal")),
            ("live SQLite SHM file", append_path_suffix(&db_path, "-shm")),
        ]),
    }
}

fn check_paths_disjoint(
    target_label: &str,
    target: &Path,
    target_canon: &Path,
    protected_label: &str,
    protected: &Path,
    protected_canon: &Path,
) -> anyhow::Result<()> {
    if target_canon == protected_canon {
        anyhow::bail!(
            "{target_label} {} overlaps {protected_label} {}",
            target.display(),
            protected.display()
        );
    }
    if protected_canon.starts_with(target_canon) {
        anyhow::bail!(
            "{target_label} {} cannot contain {protected_label} {}",
            target.display(),
            protected.display()
        );
    }
    if target_canon.starts_with(protected_canon) {
        anyhow::bail!(
            "{target_label} {} cannot be inside {protected_label} {}",
            target.display(),
            protected.display()
        );
    }
    Ok(())
}

fn validate_target_against_protected(
    target_label: &str,
    target: &Path,
    protected_paths: &[(&'static str, PathBuf)],
) -> anyhow::Result<()> {
    if protected_paths.is_empty() {
        return Ok(());
    }
    let target_canon = resolve_snapshot_path(target)?;
    for (protected_label, protected) in protected_paths {
        let protected_canon = resolve_snapshot_path(protected)?;
        check_paths_disjoint(
            target_label,
            target,
            &target_canon,
            protected_label,
            protected,
            &protected_canon,
        )?;
    }
    Ok(())
}

fn validate_snapshot_paths(src: &Path, dest: &Path) -> anyhow::Result<()> {
    let stage = append_path_suffix(dest, &format!(".tmp.{}", Uuid::new_v4()));
    validate_snapshot_paths_with_stage(src, dest, &stage, &[])
}

fn validate_snapshot_paths_with_stage(
    src: &Path,
    dest: &Path,
    stage: &Path,
    protected_paths: &[(&'static str, PathBuf)],
) -> anyhow::Result<()> {
    if !src.is_dir() {
        anyhow::bail!(
            "blobs directory {} does not exist or is not a directory",
            src.display()
        );
    }
    let src_canon = std::fs::canonicalize(src)?;
    let dest_canon = resolve_snapshot_path(dest)?;
    if dest_canon == src_canon || dest_canon.starts_with(&src_canon) {
        anyhow::bail!(
            "snapshot destination {} cannot be inside source directory {}",
            dest.display(),
            src.display()
        );
    }
    if src_canon.starts_with(&dest_canon) {
        anyhow::bail!(
            "snapshot destination {} cannot contain source directory {}",
            dest.display(),
            src.display()
        );
    }
    let stage_canon = resolve_snapshot_path(stage)?;
    if stage_canon == src_canon || stage_canon.starts_with(&src_canon) {
        anyhow::bail!(
            "snapshot staging directory {} cannot be inside source directory {}",
            stage.display(),
            src.display()
        );
    }
    if src_canon.starts_with(&stage_canon) {
        anyhow::bail!(
            "snapshot staging directory {} cannot contain source directory {}",
            stage.display(),
            src.display()
        );
    }
    for (protected_label, protected) in protected_paths {
        let protected_canon = resolve_snapshot_path(protected)?;
        check_paths_disjoint(
            "snapshot destination",
            dest,
            &dest_canon,
            protected_label,
            protected,
            &protected_canon,
        )?;
        check_paths_disjoint(
            "snapshot staging directory",
            stage,
            &stage_canon,
            protected_label,
            protected,
            &protected_canon,
        )?;
    }
    Ok(())
}

#[cfg_attr(not(test), allow(dead_code))]
fn copy_dir_snapshot(src: &Path, dest: &Path) -> anyhow::Result<Vec<String>> {
    let stage = append_path_suffix(dest, &format!(".tmp.{}", Uuid::new_v4()));
    copy_dir_snapshot_with_stage(src, dest, &stage, &[])
}

fn copy_dir_snapshot_with_stage(
    src: &Path,
    dest: &Path,
    stage: &Path,
    protected_paths: &[(&'static str, PathBuf)],
) -> anyhow::Result<Vec<String>> {
    validate_snapshot_paths_with_stage(src, dest, stage, protected_paths)?;
    let src_canon = std::fs::canonicalize(src)?;
    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    validate_snapshot_paths_with_stage(src, dest, stage, protected_paths)?;
    let stage_canon = resolve_snapshot_path(stage)?;
    std::fs::create_dir_all(stage)?;

    let mut files = Vec::new();
    if let Err(err) = copy_dir_recursive(&src_canon, &src_canon, &stage_canon, &mut files) {
        let _ = std::fs::remove_dir_all(stage);
        return Err(err);
    }
    files.sort();

    if dest.exists() {
        std::fs::remove_dir_all(dest)?;
    }
    if let Err(err) = std::fs::rename(stage, dest) {
        let _ = std::fs::remove_dir_all(stage);
        return Err(err.into());
    }
    Ok(files)
}

fn copy_dir_recursive(
    root: &Path,
    current: &Path,
    dest_root: &Path,
    files: &mut Vec<String>,
) -> anyhow::Result<()> {
    for entry in std::fs::read_dir(current)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let src_path = entry.path();
        if src_path == dest_root
            || src_path.starts_with(dest_root)
            || (file_type.is_dir()
                && matches!(
                    std::fs::canonicalize(&src_path),
                    Ok(canon)
                        if canon == dest_root
                            || dest_root.starts_with(&canon)
                            || canon.starts_with(dest_root)
                ))
        {
            anyhow::bail!(
                "snapshot destination {} overlaps source directory {}",
                dest_root.display(),
                src_path.display()
            );
        }
        let rel = src_path
            .strip_prefix(root)
            .map_err(|e| anyhow::anyhow!("strip prefix failed: {e}"))?;
        let dst_path = dest_root.join(rel);
        if file_type.is_dir() {
            std::fs::create_dir_all(&dst_path)?;
            copy_dir_recursive(root, &src_path, dest_root, files)?;
        } else if file_type.is_file() {
            if let Some(parent) = dst_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&src_path, &dst_path)?;
            files.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(())
}

/// Builds the Redis-backed cache in prepare or enabled mode.
///
/// `None` means "caching is not configured", and every mutation guard becomes
/// a pure pass-through on that basis. So a configured cache that merely can't
/// reach Redis right now must never degrade to `None`: this process would go
/// on mutating grants, sessions, and credentials without invalidating entries
/// that other replicas are still serving, and a revoke here would stay
/// authorized there. Unreachable Redis is a runtime condition, not a
/// configuration one — the client is retained either way, and its own
/// behavior covers the outage: reads fall through to Postgres as misses,
/// while `begin` fails and so refuses security-sensitive mutations until
/// Redis returns (see `src/cache/mod.rs` and `src/cache/invalidate.rs`).
///
/// A *build* failure is fatal regardless: an unparseable URL cannot recover.
/// `ATOM_CACHE_FAIL_FAST_ON_STARTUP` then decides whether an unreachable
/// Redis should also abort startup, rather than boot into the refusing state.
async fn init_cache(cfg: &config::CacheConfig) -> anyhow::Result<Option<cache::CacheClient>> {
    if !cfg.mode.configured() {
        return Ok(None);
    }
    let client = cache::CacheClient::build(cfg).context("cache configuration is invalid")?;
    match client.probe(cfg.connect_timeout_ms).await {
        Ok(()) => tracing::info!(
            mode = ?cfg.mode,
            namespace = %cfg.namespace,
            "cache configured; connected to Redis"
        ),
        Err(err) if cfg.fail_fast_on_startup => {
            return Err(
                err.context("cache connect failed and ATOM_CACHE_FAIL_FAST_ON_STARTUP=true")
            );
        }
        Err(err) => tracing::error!(
            "cache configured but not ready: {err}. Reads fall through to Postgres; \
             security-sensitive mutations are refused until the cache is safely initialized or \
             the process is restarted, as the reported condition requires."
        ),
    }
    Ok(Some(client))
}

async fn bootstrap_pki_root(pool: &db::Database, path: &str) -> anyhow::Result<()> {
    let pem = tokio::fs::read_to_string(path)
        .await
        .with_context(|| format!("failed to read ATOM_PKI_ROOT_CERT_PATH ({path})"))?;
    let mut tx = pool
        .begin()
        .await
        .context("failed to open PKI root bootstrap transaction")?;
    let outcome = certs::authority::provisioning::import_root_mutation_in_tx(&mut tx, &pem)
        .await
        .with_context(|| format!("importing PKI root from {path}"))?;
    tx.commit()
        .await
        .context("failed to commit PKI root bootstrap")?;
    let authority = &outcome.value;
    if outcome.changed {
        tracing::info!(
            path = %path,
            authority_id = %authority.id,
            subject = %authority.subject,
            fingerprint = authority.fingerprint_sha256.as_deref().unwrap_or(""),
            "PKI root certificate imported at bootstrap"
        );
    } else {
        tracing::info!(
            path = %path,
            authority_id = %authority.id,
            "PKI root certificate already present; bootstrap is a no-op"
        );
    }
    Ok(())
}

async fn bootstrap_platform_intermediate(
    pool: &db::Database,
    ca_keys: &config::PkiCaKeyConfig,
    cert_path: &str,
    key_path: &str,
) -> anyhow::Result<()> {
    let cert_pem = tokio::fs::read_to_string(cert_path)
        .await
        .with_context(|| {
            format!("failed to read ATOM_PKI_PLATFORM_INTERMEDIATE_CERT_PATH ({cert_path})")
        })?;
    let key_pem = tokio::fs::read_to_string(key_path).await.with_context(|| {
        format!("failed to read ATOM_PKI_PLATFORM_INTERMEDIATE_KEY_PATH ({key_path})")
    })?;
    let mut tx = pool
        .begin()
        .await
        .context("failed to open PKI platform intermediate bootstrap transaction")?;
    let mut outcome = certs::authority::provisioning::import_platform_intermediate_mutation_in_tx(
        &mut tx, ca_keys, &cert_pem, &key_pem,
    )
    .await
    .with_context(|| format!("importing platform intermediate from {cert_path}"))?;
    tx.commit()
        .await
        .context("failed to commit PKI platform intermediate bootstrap")?;
    let authority = outcome.value.clone();
    if outcome.changed {
        tracing::info!(
            cert_path = %cert_path,
            authority_id = %authority.id,
            subject = %authority.subject,
            fingerprint = authority.fingerprint_sha256.as_deref().unwrap_or(""),
            "PKI platform intermediate imported at bootstrap"
        );
    } else {
        tracing::info!(
            cert_path = %cert_path,
            authority_id = %authority.id,
            "PKI platform intermediate already present; bootstrap is a no-op"
        );
    }
    outcome.commit_generated_key();
    Ok(())
}

async fn bootstrap_admin_credentials(
    pool: &db::Database,
    admin_entity_id: Uuid,
    secret: &str,
) -> anyhow::Result<()> {
    bootstrap_password_credentials(pool, admin_entity_id, secret, "admin").await
}

async fn bootstrap_password_credentials(
    pool: &db::Database,
    entity_id: Uuid,
    secret: &str,
    label: &str,
) -> anyhow::Result<()> {
    identity::service::validate_password_strength(secret).map_err(|e| anyhow::anyhow!("{e}"))?;
    let hash =
        identity::service::hash_secret(secret.as_bytes()).map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut tx = pool
        .begin()
        .await
        .with_context(|| format!("failed to begin {label} password bootstrap transaction"))?;
    if identity::repo::lock_active_entity(&mut tx, entity_id)
        .await
        .map_err(|e| anyhow::anyhow!("{label} password bootstrap: {e}"))?
        .is_none()
    {
        anyhow::bail!("active {label} entity {entity_id} not found");
    }
    let created = storage::ensure_initial_password(&mut tx, entity_id, &hash).await?;
    tx.commit()
        .await
        .with_context(|| format!("failed to commit {label} password bootstrap"))?;
    if created {
        tracing::info!("{label} password bootstrapped");
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_state(cfg: config::Config) -> AppState {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .acquire_timeout(Duration::from_millis(50))
            .connect_lazy("postgres://unused:unused@127.0.0.1:1/unused")
            .unwrap();
        AppState::new(
            pool,
            cfg,
            keys::ActiveKeys {
                primary: keys::LoadedKey {
                    kid: "runtime-test".into(),
                    public_key_pem: String::new(),
                    private_key_pem: String::new(),
                    x_b64: String::new(),
                    y_b64: String::new(),
                },
                standby: None,
            },
            None,
        )
    }

    #[tokio::test]
    async fn shutdown_waits_for_tracked_work_before_closing_the_pool() {
        let mut cfg = config::Config::for_tests();
        cfg.listen_addr = "127.0.0.1:0".into();
        cfg.grpc_addr = "127.0.0.1:0".into();
        let state = test_state(cfg);
        let pool = state.pool().clone();
        let (release, released) = tokio::sync::oneshot::channel();
        state.background_tasks.spawn(async move {
            released.await.unwrap();
        });
        let stop = CancellationToken::new();
        let ready = CancellationToken::new();
        let serving = serve_inner(
            state,
            stop.clone(),
            Duration::from_secs(3),
            Some(ready.clone()),
        );
        tokio::pin!(serving);
        tokio::select! {
            result = &mut serving => panic!("exited before startup: {result:?}"),
            _ = tokio::time::timeout(Duration::from_secs(2), ready.cancelled()) => {
                assert!(ready.is_cancelled());
            }
        }
        stop.cancel();
        tokio::select! {
            biased;
            result = &mut serving => panic!("did not wait for tracked work: {result:?}"),
            _ = std::future::ready(()) => {}
        }
        assert!(!pool.is_closed());
        release.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(4), serving)
            .await
            .unwrap()
            .unwrap();
        assert!(pool.is_closed());
    }

    #[tokio::test]
    async fn unexpected_worker_failure_stops_the_runtime() {
        let mut cfg = config::Config::for_tests();
        cfg.listen_addr = "127.0.0.1:0".into();
        cfg.grpc_addr = "127.0.0.1:0".into();
        // Production config rejects zero. Inject it here to crash the worker.
        cfg.audit_retention.cleanup_interval_secs = 0;
        let state = test_state(cfg);
        let pool = state.pool().clone();
        let result = tokio::time::timeout(
            Duration::from_secs(3),
            serve(state, CancellationToken::new(), Duration::from_secs(2)),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert!(result.to_string().contains("audit worker failed"));
        assert!(pool.is_closed());
    }

    #[tokio::test]
    async fn refresh_token_worker_failure_stops_the_runtime() {
        let mut cfg = config::Config::for_tests();
        cfg.listen_addr = "127.0.0.1:0".into();
        cfg.grpc_addr = "127.0.0.1:0".into();
        cfg.refresh_tokens.enabled = true;
        cfg.purge.enabled = false;
        // Invalid only in this test: force the independent refresh worker to fail.
        cfg.purge.interval_secs = 0;
        let state = test_state(cfg);
        let pool = state.pool().clone();
        let result = tokio::time::timeout(
            Duration::from_secs(3),
            serve(state, CancellationToken::new(), Duration::from_secs(2)),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert!(result.to_string().contains("refresh_tokens worker failed"));
        assert!(pool.is_closed());
    }

    #[tokio::test]
    async fn refresh_token_cleanup_observes_shutdown_without_database_work() {
        let mut cfg = config::Config::for_tests();
        cfg.refresh_tokens.enabled = true;
        let state = test_state(cfg);
        let stop = CancellationToken::new();
        stop.cancel();
        let handle = purge::spawn_refresh_token_cleanup_with_shutdown(state, stop).unwrap();
        tokio::time::timeout(Duration::from_secs(1), handle)
            .await
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn occupied_listener_never_signals_runtime_readiness() {
        let occupied = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut cfg = config::Config::for_tests();
        cfg.listen_addr = occupied.local_addr().unwrap().to_string();
        cfg.grpc_addr = "127.0.0.1:0".into();
        let state = test_state(cfg);
        let ready = CancellationToken::new();
        let result = serve_inner(
            state,
            CancellationToken::new(),
            Duration::from_secs(2),
            Some(ready.clone()),
        )
        .await;
        assert!(result.is_err());
        assert!(!ready.is_cancelled());
    }

    #[tokio::test]
    async fn api_without_grpc_marks_grpc_disabled_and_skips_workers() {
        let mut cfg = config::Config::for_tests();
        cfg.listen_addr = "127.0.0.1:0".into();
        cfg.grpc_addr = "127.0.0.1:0".into();
        // Would crash the audit worker if workers were spawned.
        cfg.audit_retention.cleanup_interval_secs = 0;
        let state = test_state(cfg);
        let pool = state.pool().clone();
        let stop = CancellationToken::new();
        let ready = CancellationToken::new();
        let serving = serve_with_options(
            state.clone(),
            RuntimeOptions::api(false),
            stop.clone(),
            Duration::from_secs(3),
            Some(ready.clone()),
        );
        tokio::pin!(serving);
        tokio::select! {
            result = &mut serving => panic!("exited before startup: {result:?}"),
            _ = tokio::time::timeout(Duration::from_secs(2), ready.cancelled()) => {
                assert!(ready.is_cancelled());
            }
        }
        assert_eq!(
            state.grpc_status().await.state,
            crate::state::GrpcRuntimeState::Disabled
        );
        stop.cancel();
        tokio::time::timeout(Duration::from_secs(3), serving)
            .await
            .unwrap()
            .unwrap();
        assert!(pool.is_closed());
    }

    #[tokio::test]
    async fn worker_only_mode_skips_listeners_and_drains_cleanly() {
        let occupied_http = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let occupied_grpc = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut cfg = config::Config::for_tests();
        cfg.listen_addr = occupied_http.local_addr().unwrap().to_string();
        cfg.grpc_addr = occupied_grpc.local_addr().unwrap().to_string();
        let state = test_state(cfg);
        let pool = state.pool().clone();
        let stop = CancellationToken::new();
        let ready = CancellationToken::new();
        let serving = serve_with_options(
            state,
            RuntimeOptions::worker(),
            stop.clone(),
            Duration::from_secs(3),
            Some(ready.clone()),
        );
        tokio::pin!(serving);
        tokio::select! {
            result = &mut serving => panic!("exited before startup: {result:?}"),
            _ = tokio::time::timeout(Duration::from_secs(2), ready.cancelled()) => {
                assert!(ready.is_cancelled());
            }
        }
        stop.cancel();
        tokio::time::timeout(Duration::from_secs(3), serving)
            .await
            .unwrap()
            .unwrap();
        assert!(pool.is_closed());
    }

    #[test]
    fn copy_dir_snapshot_rejects_overlapping_destinations_and_copies_siblings() {
        let dir = std::env::temp_dir().join(format!("atom-snapshot-test-{}", uuid::Uuid::new_v4()));
        let src = dir.join("blobs");
        let other = dir.join("other");
        std::fs::create_dir_all(src.join("nested")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(src.join("nested").join("blob.bin"), b"hello-blob").unwrap();

        // Reject dest == src
        assert!(copy_dir_snapshot(&src, &src).is_err());

        // Reject dest directly inside src and nested non-existent subdirs inside src
        assert!(copy_dir_snapshot(&src, &src.join("out")).is_err());
        assert!(copy_dir_snapshot(&src, &src.join("a").join("b").join("out")).is_err());

        // Reject relative / parent-traversal paths resolving inside src
        let traversal_from_other = other.join("..").join("blobs").join("out");
        assert!(copy_dir_snapshot(&src, &traversal_from_other).is_err());
        let traversal_inside_src = src.join("nonexistent").join("..").join("out");
        assert!(copy_dir_snapshot(&src, &traversal_inside_src).is_err());

        // Cleanly copy to a sibling directory
        let dest = dir.join("blobs.bak");
        let files = copy_dir_snapshot(&src, &dest).unwrap();
        assert_eq!(files, vec!["nested/blob.bin".to_string()]);
        assert_eq!(
            std::fs::read(dest.join("nested").join("blob.bin")).unwrap(),
            b"hello-blob"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn run_sqlite_backup_prevalidates_blob_overlap_before_creating_backup_files() {
        struct TempDirGuard(PathBuf);
        impl Drop for TempDirGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let dir = std::env::temp_dir().join(format!(
            "atom-backup-prevalidate-test-{}",
            uuid::Uuid::new_v4()
        ));
        let _guard = TempDirGuard(dir.clone());
        let db_path = dir.join("app.db");
        let blobs = dir.join("blobs");
        std::fs::create_dir_all(blobs.join("nested")).unwrap();
        std::fs::write(blobs.join("nested").join("blob.bin"), b"blob-payload").unwrap();

        let database_url = format!("sqlite://{}", db_path.display());
        let db_pool = config::DbPoolConfig::default();
        let db = db::Database::connect_with_options(
            &database_url,
            &db_pool,
            "test-migrate",
            Duration::from_secs(2),
        )
        .await
        .unwrap();
        db.run_migrations().await.unwrap();
        db.close().await;
        drop(db);

        let lock_path = db_path.with_file_name("app.db.atom-lock");
        assert!(!lock_path.exists());

        // 1. Reject --out directly inside blobs_dir without creating backup.db
        let direct_inside = blobs.join("backup.db");
        let err1 = run_sqlite_backup(
            &database_url,
            &db_pool,
            &direct_inside,
            Some(&blobs),
            Duration::from_secs(2),
        )
        .await
        .unwrap_err();
        assert!(
            err1.to_string()
                .contains("cannot be inside source directory"),
            "unexpected err1: {err1}"
        );
        assert!(!direct_inside.exists());
        assert!(!lock_path.exists());

        // 2. Reject --out in a new nested subdirectory inside blobs_dir without creating dirs or .db
        let nested_inside = blobs.join("nested").join("new").join("backup.db");
        let err2 = run_sqlite_backup(
            &database_url,
            &db_pool,
            &nested_inside,
            Some(&blobs),
            Duration::from_secs(2),
        )
        .await
        .unwrap_err();
        assert!(err2
            .to_string()
            .contains("cannot be inside source directory"));
        assert!(!blobs.join("nested").join("new").exists());
        assert!(!nested_inside.exists());
        assert!(!lock_path.exists());

        // 3. Reject when <out>.blobs symlink points inside blobs_dir without writing <out>
        #[cfg(unix)]
        {
            let sym_out = dir.join("preexisting_sym.db");
            let sym_blobs = dir.join("preexisting_sym.db.blobs");
            std::os::unix::fs::symlink(&blobs, &sym_blobs).unwrap();
            let err3 = run_sqlite_backup(
                &database_url,
                &db_pool,
                &sym_out,
                Some(&blobs),
                Duration::from_secs(2),
            )
            .await
            .unwrap_err();
            assert!(err3
                .to_string()
                .contains("cannot be inside source directory"));
            assert!(!sym_out.exists());
            assert!(!lock_path.exists());
        }

        // Verify blobs_dir contains ONLY the original nested/blob.bin entry
        let root_entries: Vec<String> = std::fs::read_dir(&blobs)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(root_entries, vec!["nested".to_string()]);
        let nested_entries: Vec<String> = std::fs::read_dir(blobs.join("nested"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(nested_entries, vec!["blob.bin".to_string()]);

        // 4. Valid sibling backup succeeds and releases lock cleanly
        let clean_out = dir.join("backups").join("clean.db");
        let summary = run_sqlite_backup(
            &database_url,
            &db_pool,
            &clean_out,
            Some(&blobs),
            Duration::from_secs(2),
        )
        .await
        .unwrap();
        assert!(clean_out.is_file());
        assert_eq!(summary["blob_count"], 1);
        assert_eq!(
            std::fs::read(
                dir.join("backups")
                    .join("clean.db.blobs")
                    .join("nested")
                    .join("blob.bin")
            )
            .unwrap(),
            b"blob-payload"
        );
        assert!(!lock_path.exists());
    }

    #[test]
    fn copy_dir_snapshot_rejects_ancestor_destinations() {
        let dir = std::env::temp_dir().join(format!(
            "atom-snapshot-ancestor-test-{}",
            uuid::Uuid::new_v4()
        ));
        let blobs_ancestor = dir.join("snapshot.db.blobs");
        let live_src = blobs_ancestor.join("live");
        std::fs::create_dir_all(live_src.join("nested")).unwrap();
        std::fs::write(live_src.join("nested").join("blob.bin"), b"live-blob").unwrap();

        let err_parent = copy_dir_snapshot(&live_src, &blobs_ancestor).unwrap_err();
        assert!(
            err_parent
                .to_string()
                .contains("cannot contain source directory"),
            "unexpected err_parent: {err_parent}"
        );

        let err_grandparent = copy_dir_snapshot(&live_src, &dir).unwrap_err();
        assert!(
            err_grandparent
                .to_string()
                .contains("cannot contain source directory"),
            "unexpected err_grandparent: {err_grandparent}"
        );

        let traversal_ancestor = blobs_ancestor.join("other").join("..");
        let err_traversal = copy_dir_snapshot(&live_src, &traversal_ancestor).unwrap_err();
        assert!(
            err_traversal
                .to_string()
                .contains("cannot contain source directory"),
            "unexpected err_traversal: {err_traversal}"
        );

        let ancestor_entries: Vec<String> = std::fs::read_dir(&blobs_ancestor)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(ancestor_entries, vec!["live".to_string()]);
        assert_eq!(
            std::fs::read(live_src.join("nested").join("blob.bin")).unwrap(),
            b"live-blob"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn run_sqlite_backup_rejects_ancestor_blob_snapshot_destination() {
        struct TempDirGuard(PathBuf);
        impl Drop for TempDirGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let dir = std::env::temp_dir().join(format!(
            "atom-backup-ancestor-test-{}",
            uuid::Uuid::new_v4()
        ));
        let _guard = TempDirGuard(dir.clone());
        let db_path = dir.join("app.db");
        let blobs_ancestor = dir.join("snapshot.db.blobs");
        let live_src = blobs_ancestor.join("live");
        std::fs::create_dir_all(live_src.join("nested")).unwrap();
        std::fs::write(live_src.join("nested").join("blob.bin"), b"live-payload").unwrap();

        let database_url = format!("sqlite://{}", db_path.display());
        let db_pool = config::DbPoolConfig::default();
        let db = db::Database::connect_with_options(
            &database_url,
            &db_pool,
            "test-migrate",
            Duration::from_secs(2),
        )
        .await
        .unwrap();
        db.run_migrations().await.unwrap();
        db.close().await;
        drop(db);

        let lock_path = db_path.with_file_name("app.db.atom-lock");
        assert!(!lock_path.exists());

        // 1. --blobs-dir <dir>/snapshot.db.blobs/live --out <dir>/snapshot.db
        let out_path = dir.join("snapshot.db");
        let err = run_sqlite_backup(
            &database_url,
            &db_pool,
            &out_path,
            Some(&live_src),
            Duration::from_secs(2),
        )
        .await
        .unwrap_err();
        assert!(
            err.to_string().contains("cannot contain source directory"),
            "unexpected err: {err}"
        );
        assert!(!out_path.exists());
        assert!(!dir.join("snapshot.db.manifest.json").exists());
        assert!(!lock_path.exists());

        let ancestor_entries: Vec<String> = std::fs::read_dir(&blobs_ancestor)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(ancestor_entries, vec!["live".to_string()]);
        assert_eq!(
            std::fs::read(live_src.join("nested").join("blob.bin")).unwrap(),
            b"live-payload"
        );

        // 2. --blobs-dir <dir>/snapshot.db/live --out <dir>/snapshot.db
        let out_as_ancestor_live = out_path.join("live");
        std::fs::create_dir_all(out_as_ancestor_live.join("nested")).unwrap();
        std::fs::write(
            out_as_ancestor_live.join("nested").join("blob.bin"),
            b"live-out-payload",
        )
        .unwrap();
        let err2 = run_sqlite_backup(
            &database_url,
            &db_pool,
            &out_path,
            Some(&out_as_ancestor_live),
            Duration::from_secs(2),
        )
        .await
        .unwrap_err();
        assert!(
            err2.to_string().contains("cannot contain source directory"),
            "unexpected err2: {err2}"
        );
        assert!(!lock_path.exists());
        let out_entries: Vec<String> = std::fs::read_dir(&out_path)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(out_entries, vec!["live".to_string()]);
        assert_eq!(
            std::fs::read(out_as_ancestor_live.join("nested").join("blob.bin")).unwrap(),
            b"live-out-payload"
        );
    }

    #[tokio::test]
    async fn run_sqlite_backup_rejects_blob_destination_and_stage_overlapping_live_database() {
        struct TempDirGuard(PathBuf);
        impl Drop for TempDirGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let dir = std::env::temp_dir().join(format!(
            "atom-backup-db-overlap-test-{}",
            uuid::Uuid::new_v4()
        ));
        let _guard = TempDirGuard(dir.clone());
        let blobs_dest_dir = dir.join("snapshot.db.blobs");
        let db_path = blobs_dest_dir.join("atom.db");
        let live_blobs = dir.join("live-blobs");
        std::fs::create_dir_all(&blobs_dest_dir).unwrap();
        std::fs::create_dir_all(live_blobs.join("nested")).unwrap();
        std::fs::write(live_blobs.join("nested").join("blob.bin"), b"live-blob").unwrap();

        let database_url = format!("sqlite://{}", db_path.display());
        let db_pool = config::DbPoolConfig::default();
        let db = db::Database::connect_with_options(
            &database_url,
            &db_pool,
            "test-migrate",
            Duration::from_secs(2),
        )
        .await
        .unwrap();
        db.run_migrations().await.unwrap();
        db.close().await;
        drop(db);

        let db_bytes_before = std::fs::read(&db_path).unwrap();
        let lock_path = db_path.with_file_name("atom.db.atom-lock");
        assert!(!lock_path.exists());

        // 1. db_path = <dir>/snapshot.db.blobs/atom.db, out = <dir>/snapshot.db, blobs_dir = <dir>/live-blobs
        let out_path = dir.join("snapshot.db");
        let err = run_sqlite_backup(
            &database_url,
            &db_pool,
            &out_path,
            Some(&live_blobs),
            Duration::from_secs(2),
        )
        .await
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("cannot contain live SQLite database"),
            "unexpected err: {err}"
        );
        assert!(db_path.is_file());
        assert_eq!(std::fs::read(&db_path).unwrap(), db_bytes_before);
        assert!(!lock_path.exists());
        assert!(!out_path.exists());
        assert!(!dir.join("snapshot.db.manifest.json").exists());

        // 2. Symlinked <dir>/sym.db.blobs -> <dir>/snapshot.db.blobs must also be rejected
        #[cfg(unix)]
        {
            let sym_out = dir.join("sym.db");
            let sym_blobs = dir.join("sym.db.blobs");
            std::os::unix::fs::symlink(&blobs_dest_dir, &sym_blobs).unwrap();
            let sym_err = run_sqlite_backup(
                &database_url,
                &db_pool,
                &sym_out,
                Some(&live_blobs),
                Duration::from_secs(2),
            )
            .await
            .unwrap_err();
            assert!(
                sym_err
                    .to_string()
                    .contains("cannot contain live SQLite database"),
                "unexpected sym_err: {sym_err}"
            );
            assert!(db_path.is_file());
            assert!(!sym_out.exists());
            assert!(!lock_path.exists());
        }

        // 3. Reject out overlapping live database or its lock/wal/shm companion files
        for (label, bad_out) in [
            ("db", db_path.clone()),
            ("lock", lock_path.clone()),
            ("wal", append_path_suffix(&db_path, "-wal")),
            ("shm", append_path_suffix(&db_path, "-shm")),
        ] {
            let err_out = run_sqlite_backup(
                &database_url,
                &db_pool,
                &bad_out,
                None,
                Duration::from_secs(2),
            )
            .await
            .unwrap_err();
            assert!(
                err_out.to_string().contains("overlaps live SQLite"),
                "unexpected err for {label}: {err_out}"
            );
            assert!(db_path.is_file());
            assert!(!lock_path.exists());
        }

        // 4. Reject staging directory overlapping live database or its lock/wal/shm files
        let protected = sqlite_protected_paths(&database_url).unwrap();
        let safe_dest = dir.join("safe.db.blobs");
        let overlapping_stage = dir.join("snapshot.db.blobs");
        let stage_err = validate_snapshot_paths_with_stage(
            &live_blobs,
            &safe_dest,
            &overlapping_stage,
            &protected,
        )
        .unwrap_err();
        assert!(
            stage_err.to_string().contains("snapshot staging directory")
                && stage_err
                    .to_string()
                    .contains("cannot contain live SQLite database"),
            "unexpected stage_err: {stage_err}"
        );
        assert!(db_path.is_file());
        assert!(!safe_dest.exists());

        // 5. Valid sibling backup layout still works even when sharing the parent directory
        let sibling_db = dir.join("atom.db");
        let sibling_url = format!("sqlite://{}", sibling_db.display());
        let sibling_conn = db::Database::connect_with_options(
            &sibling_url,
            &db_pool,
            "test-migrate-sibling",
            Duration::from_secs(2),
        )
        .await
        .unwrap();
        sibling_conn.run_migrations().await.unwrap();
        sibling_conn.close().await;
        drop(sibling_conn);

        let sibling_out = dir.join("sibling_snapshot.db");
        let summary = run_sqlite_backup(
            &sibling_url,
            &db_pool,
            &sibling_out,
            Some(&live_blobs),
            Duration::from_secs(2),
        )
        .await
        .unwrap();
        assert!(sibling_out.is_file());
        assert_eq!(summary["blob_count"], 1);
        assert_eq!(
            std::fs::read(
                dir.join("sibling_snapshot.db.blobs")
                    .join("nested")
                    .join("blob.bin")
            )
            .unwrap(),
            b"live-blob"
        );
    }
}
