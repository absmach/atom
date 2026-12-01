//! Deletes queued blobs from the store once they are older than the grace
//! period. The grace period covers uploads still streaming: their own key is
//! queued while they write it, and they take it off the queue when they
//! commit.

use chrono::Utc;

use super::repo::{self, QueuedBlob};
use crate::{
    config::StorageConfig,
    db::Database,
    error::AppError,
    state::AppState,
    storage::{BlobKey, StorageResolver},
};

/// What one pass did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DeletionSummary {
    pub deleted: usize,
    pub failed: usize,
}

pub fn spawn_blob_deletion_with_shutdown(
    state: AppState,
    shutdown: tokio_util::sync::CancellationToken,
) -> Option<tokio::task::JoinHandle<()>> {
    if !state.storage.enabled() {
        return None;
    }
    let interval_secs = state.config.storage.deletion_interval_secs;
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
            match delete_due(&state).await {
                Ok(summary) if summary.deleted > 0 || summary.failed > 0 => {
                    tracing::info!(
                        deleted = summary.deleted,
                        failed = summary.failed,
                        "blob deletion pass"
                    );
                }
                Ok(_) => {}
                Err(err) => tracing::warn!(error = %err, "blob deletion pass failed"),
            }
        }
    }))
}

/// One pass: claims due keys, deletes their bytes, and only then removes
/// each key from the queue. A key whose deletion failed is released for a
/// later pass; one whose worker stopped mid-batch is retaken once its lease
/// expires.
pub async fn delete_due(state: &AppState) -> Result<DeletionSummary, AppError> {
    delete_due_with(state.pool(), &state.config.storage, &state.storage).await
}

/// Executes one bounded blob-deletion pass using explicit storage dependencies
/// so one-shot CLI jobs do not need full HTTP/JWT key initialization.
pub async fn delete_due_with(
    pool: &Database,
    config: &StorageConfig,
    storage: &StorageResolver,
) -> Result<DeletionSummary, AppError> {
    let now = Utc::now();
    let ago = |secs: u64| now - chrono::Duration::seconds(i64::try_from(secs).unwrap_or(i64::MAX));
    let claimed = repo::claim_due(
        pool,
        ago(config.deletion_grace_secs),
        ago(config.deletion_lease_secs),
        config.deletion_batch,
    )
    .await?;
    let mut summary = DeletionSummary::default();
    for blob in claimed {
        match delete_one(pool, storage, &blob).await {
            Ok(()) => {
                repo::finish_deletion(pool, &blob).await?;
                summary.deleted += 1;
            }
            Err(err) => {
                summary.failed += 1;
                tracing::warn!(key = %blob.storage_key, attempts = blob.attempts + 1, error = %err, "blob deletion failed");
                repo::release(pool, &blob, &err.to_string()).await?;
            }
        }
    }
    Ok(summary)
}

async fn delete_one(
    pool: &Database,
    storage: &StorageResolver,
    blob: &QueuedBlob,
) -> Result<(), AppError> {
    // Keys are never reused, so a referenced key is one a file still needs;
    // it is acknowledged without deleting its bytes.
    if repo::referenced(pool, &blob.storage_key).await? {
        return Ok(());
    }
    let Ok(key) = BlobKey::parse(blob.storage_key.clone()) else {
        tracing::warn!(key = %blob.storage_key, "dropping an invalid key from the deletion queue");
        return Ok(());
    };
    let store = storage.for_tenant(blob.tenant_id).await?;
    store.delete(&key).await?;
    Ok(())
}
