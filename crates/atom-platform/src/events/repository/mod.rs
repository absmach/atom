//! Outbox repository contract. Delivery policy stays in the events service.
mod postgres;
mod sqlite;
use super::DomainEventPayload;
use crate::{
    db::{on_db, on_pool, on_tx, Database, DbTransaction, IntoTarget},
    error::AppError,
};
use chrono::{DateTime, Utc};
use uuid::Uuid;

#[derive(sqlx::FromRow)]
pub(super) struct OutboxRow {
    pub id: Uuid,
    pub payload: serde_json::Value,
}

pub(super) async fn append<'e, E>(executor: E, payload: &DomainEventPayload) -> Result<(), AppError>
where
    E: IntoTarget<'e>,
{
    on_db!(executor, append(payload))
}

pub(super) async fn claim_delivery(
    tx: &mut DbTransaction<'_>,
    batch_size: i64,
    max_attempts: i32,
) -> Result<Vec<OutboxRow>, AppError> {
    on_tx!(tx, claim_delivery(batch_size, max_attempts))
}

pub(super) async fn record_delivery_failure(
    tx: &mut DbTransaction<'_>,
    ids: &[Uuid],
    error: &str,
) -> Result<(), AppError> {
    on_tx!(tx, record_delivery_failure(ids, error))
}

pub(super) async fn mark_delivered(
    tx: &mut DbTransaction<'_>,
    ids: &[Uuid],
) -> Result<(), AppError> {
    on_tx!(tx, mark_delivered(ids))
}

pub(super) async fn quarantine(
    tx: &mut DbTransaction<'_>,
    ids: &[Uuid],
    error: &str,
) -> Result<Vec<(Uuid, i32)>, AppError> {
    on_tx!(tx, quarantine(ids, error))
}

pub(super) async fn purge_batch(
    pool: &Database,
    cutoff: DateTime<Utc>,
    max_attempts: i32,
    batch_size: i64,
) -> Result<u64, AppError> {
    on_pool!(pool, purge_batch(cutoff, max_attempts, batch_size))
}
