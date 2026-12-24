//! PostgreSQL implementation of the file repository contract in [`super`].

use chrono::{DateTime, Utc};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use super::{NewFileObject, QueuedBlob, COLUMNS};
use crate::{
    error::{db_err, AppError},
    FileObject,
};

pub(super) async fn insert(
    tx: &mut PgConnection,
    new: &NewFileObject<'_>,
) -> Result<FileObject, AppError> {
    sqlx::query_as::<_, FileObject>(&format!(
        "INSERT INTO file_objects AS f
             (id, tenant_id, owner_id, name, alias, storage_key, size_bytes, content_type, sha256, public)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
         RETURNING {COLUMNS}"
    ))
    .bind(new.id)
    .bind(new.tenant_id)
    .bind(new.owner_id)
    .bind(new.name)
    .bind(new.alias)
    .bind(new.storage_key)
    .bind(new.size_bytes)
    .bind(new.content_type)
    .bind(new.sha256)
    .bind(new.public)
    .fetch_one(tx)
    .await
    .map_err(db_err)
}

pub(super) async fn replace_blob(
    tx: &mut PgConnection,
    id: Uuid,
    new: &NewFileObject<'_>,
) -> Result<FileObject, AppError> {
    sqlx::query_as::<_, FileObject>(&format!(
        "UPDATE file_objects AS f
         SET storage_key = $2, size_bytes = $3, content_type = $4, sha256 = $5,
             public = $6, updated_at = now()
         WHERE f.id = $1
         RETURNING {COLUMNS}"
    ))
    .bind(id)
    .bind(new.storage_key)
    .bind(new.size_bytes)
    .bind(new.content_type)
    .bind(new.sha256)
    .bind(new.public)
    .fetch_one(tx)
    .await
    .map_err(db_err)
}

pub(super) async fn lock_tenant(tx: &mut PgConnection, tenant_id: Uuid) -> Result<(), AppError> {
    sqlx::query("SELECT 1 FROM tenants WHERE id = $1 FOR UPDATE")
        .bind(tenant_id)
        .execute(tx)
        .await
        .map(|_| ())
        .map_err(db_err)
}

pub(super) async fn tenant_usage(tx: &mut PgConnection, tenant_id: Uuid) -> Result<i64, AppError> {
    sqlx::query_scalar::<_, i64>(
        "SELECT COALESCE(SUM(size_bytes), 0)::BIGINT FROM file_objects WHERE tenant_id = $1",
    )
    .bind(tenant_id)
    .fetch_one(tx)
    .await
    .map_err(db_err)
}

pub(super) async fn claim_due(
    pool: &PgPool,
    claim_id: Uuid,
    cutoff: DateTime<Utc>,
    lease_cutoff: DateTime<Utc>,
    limit: i64,
) -> Result<Vec<QueuedBlob>, AppError> {
    sqlx::query_as::<_, QueuedBlob>(
        "UPDATE blob_deletions SET claim_id = $1, claimed_at = now()
         WHERE storage_key IN (
                   SELECT storage_key FROM blob_deletions
                   WHERE queued_at <= $2 AND (claim_id IS NULL OR claimed_at <= $3)
                   ORDER BY queued_at LIMIT $4
                   FOR UPDATE SKIP LOCKED
               )
         RETURNING storage_key, tenant_id, attempts, claim_id",
    )
    .bind(claim_id)
    .bind(cutoff)
    .bind(lease_cutoff)
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(db_err)
}
