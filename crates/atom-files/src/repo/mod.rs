//! Storage for file metadata and the blob deletion queue. Domain inputs and
//! results only; each backend owns its SQL in [`postgres`] and [`sqlite`]
//! (see `product-docs/development/database-backends/REPOSITORY-PATTERN.md`).

mod postgres;
mod sqlite;

use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::FileObject;
use crate::error::db_err;
use crate::{
    db::{on_pool, on_tx, Database, DbTransaction},
    error::AppError,
};

const COLUMNS: &str = "f.id, f.tenant_id, f.owner_id, f.name, f.alias, f.storage_key, \
                       f.size_bytes, f.content_type, f.sha256, f.public, f.created_at, f.updated_at";

/// A file as it is written: what its uploader said, and the facts about its
/// bytes.
pub(crate) struct NewFileObject<'a> {
    pub id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub owner_id: Option<Uuid>,
    pub name: Option<&'a str>,
    pub alias: Option<&'a str>,
    pub storage_key: &'a str,
    pub size_bytes: i64,
    pub content_type: &'a str,
    pub sha256: &'a str,
    pub public: bool,
}

/// A key the worker has claimed on the deletion queue. The row stays until
/// [`finish_deletion`] or [`release`] with the same `claim_id`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct QueuedBlob {
    pub storage_key: String,
    pub tenant_id: Option<Uuid>,
    pub attempts: i32,
    pub claim_id: Uuid,
}

/// Queues `key` for deletion ahead of writing it, outside any transaction:
/// if the upload that writes it never commits, the queue still collects it.
/// Also clears any claim on it: an upload that lost the race with the worker
/// requeues its key this way, so the worker's acknowledgement no longer
/// matches and the bytes that landed after its delete are collected later.
pub(crate) async fn queue_upload(
    pool: &Database,
    key: &str,
    tenant_id: Option<Uuid>,
) -> Result<(), AppError> {
    on_pool!(pool, |pool| sqlx::query(
        "INSERT INTO blob_deletions (storage_key, tenant_id) VALUES ($1, $2)
         ON CONFLICT (storage_key) DO UPDATE
         SET queued_at = now(), claim_id = NULL, claimed_at = NULL",
    )
    .bind(key)
    .bind(tenant_id)
    .execute(pool)
    .await
    .map(|_| ())
    .map_err(db_err))
}

/// Takes `key` off the deletion queue, in the transaction that starts to refer
/// to it, if no worker has claimed it. `false` means one has -- the upload
/// outlasted the grace period and its bytes are being deleted -- so the caller
/// must not commit a reference to it.
pub(crate) async fn unqueue_in_tx(tx: &mut DbTransaction<'_>, key: &str) -> Result<bool, AppError> {
    on_tx!(tx, |tx| sqlx::query(
        "DELETE FROM blob_deletions WHERE storage_key = $1 AND claim_id IS NULL"
    )
    .bind(key)
    .execute(tx)
    .await
    .map(|done| done.rows_affected() == 1)
    .map_err(db_err))
}

pub(crate) async fn insert_in_tx(
    tx: &mut DbTransaction<'_>,
    new: &NewFileObject<'_>,
) -> Result<FileObject, AppError> {
    on_tx!(tx, insert(new))
}

/// The file `id` whose tenant, if it has one, is active and not deleted.
/// Deleting or suspending a tenant leaves its files in place, so without the
/// tenant check a public file or a signed link would keep serving its bytes;
/// every access path goes through here.
pub async fn get(pool: &Database, id: Uuid) -> Result<Option<FileObject>, AppError> {
    on_pool!(pool, |pool| sqlx::query_as::<_, FileObject>(&format!(
        "SELECT {COLUMNS} FROM file_objects f
         LEFT JOIN tenants t ON t.id = f.tenant_id
         WHERE f.id = $1
           AND (f.tenant_id IS NULL OR (t.status = 'active' AND t.deleted_at IS NULL))"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(db_err))
}

pub(crate) async fn get_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<FileObject>, AppError> {
    on_tx!(tx, |tx, locking| {
        sqlx::query_as::<_, FileObject>(&format!(
            "SELECT {COLUMNS} FROM file_objects f WHERE f.id = $1 {}",
            locking("FOR UPDATE")
        ))
        .bind(id)
        .fetch_optional(tx)
        .await
        .map_err(db_err)
    })
}

/// Removes file `id`; `false` when there was none. Its bytes are queued for
/// deletion by the table's trigger, in this transaction.
pub(crate) async fn delete_in_tx(tx: &mut DbTransaction<'_>, id: Uuid) -> Result<bool, AppError> {
    on_tx!(tx, |tx| sqlx::query(
        "DELETE FROM file_objects WHERE id = $1"
    )
    .bind(id)
    .execute(tx)
    .await
    .map(|done| done.rows_affected() == 1)
    .map_err(db_err))
}

/// Points a file at new bytes. The replaced key is queued for deletion by the
/// table's trigger, in this transaction.
pub(crate) async fn replace_blob_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    new: &NewFileObject<'_>,
) -> Result<FileObject, AppError> {
    on_tx!(tx, replace_blob(id, new))
}

/// Locks tenant `tenant_id`'s row, so uploads into it are counted against
/// its quota one after another. SQLite transactions already hold its single
/// write reservation.
pub(crate) async fn lock_tenant_in_tx(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(pg) => postgres::lock_tenant(pg, tenant_id).await,
        DbTransaction::Sqlite(_, _) => Ok(()),
    }
}

/// Bytes a tenant keeps. Called with the tenant row locked, so concurrent uploads are
/// counted in turn.
pub(crate) async fn tenant_usage_in_tx(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
) -> Result<i64, AppError> {
    on_tx!(tx, tenant_usage(tenant_id))
}

/// Claims up to `limit` keys queued before `cutoff` whose earlier claim, if
/// any, was taken before `lease_cutoff` (its worker is presumed gone), oldest
/// first. The rows stay until the worker acknowledges each one, so a worker
/// that stops mid-batch loses nothing. PostgreSQL skips rows another replica
/// is claiming.
pub(crate) async fn claim_due(
    pool: &Database,
    cutoff: DateTime<Utc>,
    lease_cutoff: DateTime<Utc>,
    limit: i64,
) -> Result<Vec<QueuedBlob>, AppError> {
    let claim_id = Uuid::new_v4();
    on_pool!(pool, claim_due(claim_id, cutoff, lease_cutoff, limit))
}

/// Removes a claimed key once its bytes are gone. A no-op if the claim was
/// cleared meanwhile (a late upload requeued the key) or retaken after its
/// lease expired.
pub(crate) async fn finish_deletion(pool: &Database, blob: &QueuedBlob) -> Result<(), AppError> {
    on_pool!(pool, |pool| sqlx::query(
        "DELETE FROM blob_deletions WHERE storage_key = $1 AND claim_id = $2"
    )
    .bind(&blob.storage_key)
    .bind(blob.claim_id)
    .execute(pool)
    .await
    .map(|_| ())
    .map_err(db_err))
}

/// Releases a claim after a failed deletion, for a later pass.
pub(crate) async fn release(
    pool: &Database,
    blob: &QueuedBlob,
    error: &str,
) -> Result<(), AppError> {
    let error: String = error.chars().take(1000).collect();
    on_pool!(pool, |pool| {
        let error: &str = &error;
        sqlx::query(
            "UPDATE blob_deletions
         SET claim_id = NULL, claimed_at = NULL, attempts = attempts + 1,
             last_error = $3, queued_at = now()
         WHERE storage_key = $1 AND claim_id = $2",
        )
        .bind(&blob.storage_key)
        .bind(blob.claim_id)
        .bind(error)
        .execute(pool)
        .await
        .map(|_| ())
        .map_err(db_err)
    })
}

/// True when a file row still refers to `key`: a claimed key is only deleted
/// when nothing does.
pub(crate) async fn referenced(pool: &Database, key: &str) -> Result<bool, AppError> {
    on_pool!(pool, |pool| sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM file_objects WHERE storage_key = $1)",
    )
    .bind(key)
    .fetch_one(pool)
    .await
    .map_err(db_err))
}
