//! Storage for file metadata and the blob deletion queue. Domain inputs and
//! results only; each backend owns its SQL in [`postgres`] and [`sqlite`]
//! (see `product-docs/development/database-backends/REPOSITORY-PATTERN.md`).

mod postgres;
mod sqlite;

use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::FileObject;
use crate::{
    db::{Database, DbTransaction},
    error::AppError,
};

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
    match pool {
        Database::Postgres(pg) => postgres::queue(pg, key, tenant_id).await,
        Database::Sqlite(db) => sqlite::queue(&db.pool, key, tenant_id).await,
    }
}

/// Takes `key` off the deletion queue, in the transaction that starts to refer
/// to it, if no worker has claimed it. `false` means one has -- the upload
/// outlasted the grace period and its bytes are being deleted -- so the caller
/// must not commit a reference to it.
pub(crate) async fn unqueue_in_tx(tx: &mut DbTransaction<'_>, key: &str) -> Result<bool, AppError> {
    match tx {
        DbTransaction::Postgres(pg) => postgres::unqueue(pg, key).await,
        DbTransaction::Sqlite(lite) => sqlite::unqueue(lite, key).await,
    }
}

pub(crate) async fn insert_in_tx(
    tx: &mut DbTransaction<'_>,
    new: &NewFileObject<'_>,
) -> Result<FileObject, AppError> {
    match tx {
        DbTransaction::Postgres(pg) => postgres::insert(pg, new).await,
        DbTransaction::Sqlite(lite) => sqlite::insert(lite, new).await,
    }
}

/// The file `id` whose tenant, if it has one, is active and not deleted.
/// Deleting or suspending a tenant leaves its files in place, so without the
/// tenant check a public file or a signed link would keep serving its bytes;
/// every access path goes through here.
pub async fn get(pool: &Database, id: Uuid) -> Result<Option<FileObject>, AppError> {
    match pool {
        Database::Postgres(pg) => postgres::get(pg, id).await,
        Database::Sqlite(db) => sqlite::get(&db.pool, id).await,
    }
}

pub(crate) async fn get_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<FileObject>, AppError> {
    match tx {
        DbTransaction::Postgres(pg) => postgres::get_in_tx(pg, id).await,
        DbTransaction::Sqlite(lite) => sqlite::get_in_tx(lite, id).await,
    }
}

/// Removes file `id`; `false` when there was none. Its bytes are queued for
/// deletion by the table's trigger, in this transaction.
pub(crate) async fn delete_in_tx(tx: &mut DbTransaction<'_>, id: Uuid) -> Result<bool, AppError> {
    match tx {
        DbTransaction::Postgres(pg) => postgres::delete(pg, id).await,
        DbTransaction::Sqlite(lite) => sqlite::delete(lite, id).await,
    }
}

/// Points a file at new bytes. The replaced key is queued for deletion by the
/// table's trigger, in this transaction.
pub(crate) async fn replace_blob_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
    new: &NewFileObject<'_>,
) -> Result<FileObject, AppError> {
    match tx {
        DbTransaction::Postgres(pg) => postgres::replace_blob(pg, id, new).await,
        DbTransaction::Sqlite(lite) => sqlite::replace_blob(lite, id, new).await,
    }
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
        DbTransaction::Sqlite(_) => Ok(()),
    }
}

/// Bytes a tenant keeps. Called with the tenant row locked, so concurrent uploads are
/// counted in turn.
pub(crate) async fn tenant_usage_in_tx(
    tx: &mut DbTransaction<'_>,
    tenant_id: Uuid,
) -> Result<i64, AppError> {
    match tx {
        DbTransaction::Postgres(pg) => postgres::tenant_usage(pg, tenant_id).await,
        DbTransaction::Sqlite(lite) => sqlite::tenant_usage(lite, tenant_id).await,
    }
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
    match pool {
        Database::Postgres(pg) => {
            postgres::claim_due(pg, claim_id, cutoff, lease_cutoff, limit).await
        }
        Database::Sqlite(db) => {
            sqlite::claim_due(&db.pool, claim_id, cutoff, lease_cutoff, limit).await
        }
    }
}

/// Removes a claimed key once its bytes are gone. A no-op if the claim was
/// cleared meanwhile (a late upload requeued the key) or retaken after its
/// lease expired.
pub(crate) async fn finish_deletion(pool: &Database, blob: &QueuedBlob) -> Result<(), AppError> {
    match pool {
        Database::Postgres(pg) => postgres::finish(pg, blob).await,
        Database::Sqlite(db) => sqlite::finish(&db.pool, blob).await,
    }
}

/// Releases a claim after a failed deletion, for a later pass.
pub(crate) async fn release(
    pool: &Database,
    blob: &QueuedBlob,
    error: &str,
) -> Result<(), AppError> {
    let error: String = error.chars().take(1000).collect();
    match pool {
        Database::Postgres(pg) => postgres::release(pg, blob, &error).await,
        Database::Sqlite(db) => sqlite::release(&db.pool, blob, &error).await,
    }
}

/// True when a file row still refers to `key`: a claimed key is only deleted
/// when nothing does.
pub(crate) async fn referenced(pool: &Database, key: &str) -> Result<bool, AppError> {
    match pool {
        Database::Postgres(pg) => postgres::referenced(pg, key).await,
        Database::Sqlite(db) => sqlite::referenced(&db.pool, key).await,
    }
}
