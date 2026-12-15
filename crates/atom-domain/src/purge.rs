//! Physical purge of soft-deleted rows.
//!
//! Soft delete sets a `deleted_at` tombstone and hides the row everywhere
//! (authz, listing, login). This background job permanently removes rows whose
//! tombstone is older than the configured retention, reusing the existing
//! foreign-key cascades (the same removal a hard delete used to perform). It is
//! disabled by default — see [`crate::config::PurgeConfig`].

mod storage;

use chrono::{Duration, Utc};
use uuid::Uuid;

use crate::{
    audit,
    config::PurgeConfig,
    db::{Database, DbTransaction},
    error::AppError,
    models::enums::AuditOutcome,
    state::AppState,
};

/// Simple object tables purged generically (one batch each). Entities (their
/// enrollment windows go first) and tenants (cascade across every table) are
/// handled specially in [`purge_expired`].
const PURGE_TABLES: &[&str] = &["principal_groups"];

#[derive(Debug, Clone)]
pub struct PurgeSummary {
    pub deleted_rows: i64,
    pub cutoff: chrono::DateTime<Utc>,
}

pub fn spawn_purge_cleanup(state: AppState) {
    drop(spawn_purge_cleanup_with_shutdown(
        state,
        tokio_util::sync::CancellationToken::new(),
    ));
}

/// Starts a tracked worker. An active pass finishes before observing shutdown.
pub fn spawn_purge_cleanup_with_shutdown(
    state: AppState,
    shutdown: tokio_util::sync::CancellationToken,
) -> Option<tokio::task::JoinHandle<()>> {
    let cfg = state.config.purge;
    if !cfg.enabled {
        tracing::info!("soft-delete purge disabled");
        return None;
    }

    let tasks = state.background_tasks.clone();
    Some(tasks.spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(cfg.interval_secs));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                biased;
                _ = shutdown.cancelled() => break,
                _ = interval.tick() => {}
            }
            match purge_expired(state.pool(), cfg).await {
                Ok(summary) if summary.deleted_rows > 0 => {
                    audit::write(
                        state.pool(),
                        state.config.events.enabled(),
                        audit::AuditEvent {
                            actor_entity_id: None,
                            tenant_id: None,
                            target_kind: None,
                            target_id: None,
                            event: "purge.cleanup",
                            outcome: AuditOutcome::Allow,
                            details: serde_json::json!({
                                "deleted_rows": summary.deleted_rows,
                                "cutoff": summary.cutoff,
                                "retention_days": cfg.retention_days,
                                "batch_size": cfg.batch_size,
                            }),
                        },
                    )
                    .await;
                }
                Ok(_) => {}
                Err(err) => tracing::warn!("soft-delete purge failed: {err}"),
            }
        }
    }))
}

/// Bounded cleanup of expired refresh-token history, gated on
/// `ATOM_REFRESH_TOKENS_ENABLED` independent of the soft-delete
/// `ATOM_PURGE_ENABLED` flag above, but reusing its `interval_secs`/
/// `batch_size` for cadence. Only ever deletes rows whose
/// `family_expires_at` has already passed, so replay detection stays
/// available for the whole life of a family.
pub fn spawn_refresh_token_cleanup(state: AppState) {
    drop(spawn_refresh_token_cleanup_with_shutdown(
        state,
        tokio_util::sync::CancellationToken::new(),
    ));
}

/// Starts a tracked worker. An active pass finishes before observing shutdown.
pub fn spawn_refresh_token_cleanup_with_shutdown(
    state: AppState,
    shutdown: tokio_util::sync::CancellationToken,
) -> Option<tokio::task::JoinHandle<()>> {
    let refresh_cfg = state.config.refresh_tokens;
    if !refresh_cfg.enabled {
        return None;
    }
    let interval_secs = state.config.purge.interval_secs;
    let batch_size = state.config.purge.batch_size;

    let tasks = state.background_tasks.clone();
    Some(tasks.spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(interval_secs));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                biased;
                _ = shutdown.cancelled() => break,
                _ = interval.tick() => {}
            }
            match crate::identity::refresh_tokens::purge_expired(state.pool(), batch_size).await {
                Ok(0) => {}
                Ok(deleted_rows) => {
                    audit::write(
                        state.pool(),
                        state.config.events.enabled(),
                        audit::AuditEvent {
                            actor_entity_id: None,
                            tenant_id: None,
                            target_kind: None,
                            target_id: None,
                            event: "auth.refresh.cleanup",
                            outcome: AuditOutcome::Allow,
                            details: serde_json::json!({ "deleted_rows": deleted_rows }),
                        },
                    )
                    .await;
                }
                Err(err) => tracing::warn!("refresh token cleanup failed: {err}"),
            }
        }
    }))
}

/// Physically delete one bounded batch of tombstoned rows per table.
///
/// A transaction-scoped advisory lock ensures only one application replica
/// performs cleanup at a time.
pub async fn purge_expired(pool: &Database, cfg: PurgeConfig) -> Result<PurgeSummary, AppError> {
    let cutoff = Utc::now() - Duration::days(cfg.retention_days);
    let mut tx = pool.begin().await?;
    let acquired = storage::claim_sweep(&mut tx).await?;

    if !acquired {
        return Ok(PurgeSummary {
            deleted_rows: 0,
            cutoff,
        });
    }

    let mut deleted_rows = 0_i64;
    for table in PURGE_TABLES {
        let ids = storage::select_doomed(&mut tx, table, cutoff, cfg.batch_size).await?;
        deleted_rows += storage::delete_by_ids(&mut tx, table, &ids).await?;
    }

    let entity_ids = storage::select_doomed(&mut tx, "entities", cutoff, cfg.batch_size).await?;
    if !entity_ids.is_empty() {
        storage::prepare_entity_purge(&mut tx, &entity_ids).await?;
        deleted_rows += storage::delete_by_ids(&mut tx, "entities", &entity_ids).await?;
    }

    // Tenants: their PKI first, then the cascade across every table.
    let tenant_ids = storage::select_doomed(&mut tx, "tenants", cutoff, cfg.batch_size).await?;
    if !tenant_ids.is_empty() {
        crate::tenants::repo::purge_tenant_pki_in_tx(&mut tx, &tenant_ids).await?;
        deleted_rows += storage::delete_by_ids(&mut tx, "tenants", &tenant_ids).await?;
    }

    tx.commit().await?;

    Ok(PurgeSummary {
        deleted_rows,
        cutoff,
    })
}
