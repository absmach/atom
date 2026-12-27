//! Outbox repository contract. Delivery policy stays in the events service.
mod postgres;
mod sqlite;
use super::DomainEventPayload;
use crate::{
    db::{on_db, on_pool, on_tx, Database, DbTransaction, IntoTarget},
    error::{db_err, AppError},
};
use chrono::{DateTime, Utc};
use uuid::Uuid;

#[derive(sqlx::FromRow)]
pub(super) struct OutboxRow {
    pub id: Uuid,
    pub payload: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

pub(super) async fn append<'e, E>(executor: E, payload: &DomainEventPayload) -> Result<(), AppError>
where
    E: IntoTarget<'e>,
{
    on_db!(executor, append(payload))
}

/// Whether an event waits for delivery. A read alone, so that polling an empty
/// outbox takes no write lock.
pub(super) async fn due(pool: &Database, max_attempts: i32) -> Result<bool, AppError> {
    on_pool!(pool, |conn| sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM event_outbox
         WHERE delivered_at IS NULL AND (NOT unparseable OR attempts < $1)
           AND (available_at IS NULL OR available_at <= now()))",
    )
    .bind(max_attempts)
    .fetch_one(conn)
    .await
    .map_err(db_err))
}

/// Takes the oldest waiting events for `lease_secs`, oldest first.
pub(super) async fn claim(
    pool: &Database,
    claim: Uuid,
    lease_secs: i64,
    batch_size: i64,
    max_attempts: i32,
) -> Result<Vec<OutboxRow>, AppError> {
    let mut rows: Vec<OutboxRow> =
        on_pool!(pool, claim(claim, lease_secs, batch_size, max_attempts))?;
    rows.sort_by_key(|row| row.created_at);
    Ok(rows)
}

/// Gives the events back at once, with why they were not delivered.
pub(super) async fn release(
    tx: &mut DbTransaction<'_>,
    claim: Uuid,
    ids: &[Uuid],
    error: &str,
) -> Result<(), AppError> {
    on_tx!(tx, release(claim, ids, error))
}

/// Gives one event back, not to be tried again for 1, 2, 4 seconds and so on
/// with each attempt, up to `max_wait_secs`.
pub(super) async fn refused(
    tx: &mut DbTransaction<'_>,
    claim: Uuid,
    id: Uuid,
    error: &str,
    max_wait_secs: i64,
) -> Result<(), AppError> {
    on_tx!(tx, refused(claim, id, error, max_wait_secs))
}

pub(super) async fn mark_delivered(
    tx: &mut DbTransaction<'_>,
    claim: Uuid,
    ids: &[Uuid],
) -> Result<(), AppError> {
    on_tx!(tx, mark_delivered(claim, ids))
}

pub(super) async fn quarantine(
    tx: &mut DbTransaction<'_>,
    claim: Uuid,
    ids: &[Uuid],
    error: &str,
) -> Result<Vec<(Uuid, i32)>, AppError> {
    on_tx!(tx, quarantine(claim, ids, error))
}

pub(super) async fn purge_batch(
    pool: &Database,
    cutoff: DateTime<Utc>,
    max_attempts: i32,
    batch_size: i64,
) -> Result<u64, AppError> {
    on_pool!(pool, purge_batch(cutoff, max_attempts, batch_size))
}
