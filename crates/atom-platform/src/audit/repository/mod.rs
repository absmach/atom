//! Audit-log storage. Fire-and-forget policy and commit sequencing stay in audit.rs.
mod postgres;
mod sqlite;
use crate::{
    audit::AuditEvent,
    db::{on_db, on_pool, Database, IntoTarget},
    error::AppError,
};
use chrono::{DateTime, Utc};

pub(super) async fn append<'e, E>(executor: E, event: &AuditEvent<'_>) -> Result<(), AppError>
where
    E: IntoTarget<'e>,
{
    on_db!(executor, append(event))
}

pub(super) async fn purge_batch(
    pool: &Database,
    cutoff: DateTime<Utc>,
    batch_size: i64,
) -> Result<u64, AppError> {
    on_pool!(pool, purge_batch(cutoff, batch_size))
}

pub(super) async fn forget_write_keys(
    pool: &Database,
    before: DateTime<Utc>,
) -> Result<u64, AppError> {
    on_pool!(pool, forget_write_keys(before))
}
