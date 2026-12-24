mod postgres;
mod sqlite;
use super::*;
use crate::db::on_tx;
pub(super) async fn select_doomed(
    tx: &mut DbTransaction<'_>,
    table: &str,
    cutoff: chrono::DateTime<Utc>,
    batch_size: i64,
) -> Result<Vec<Uuid>, AppError> {
    on_tx!(tx, select_doomed(table, cutoff, batch_size))
}
pub(super) async fn delete_by_ids(
    tx: &mut DbTransaction<'_>,
    table: &str,
    ids: &[Uuid],
) -> Result<i64, AppError> {
    on_tx!(tx, delete_by_ids(table, ids))
}
pub(super) async fn claim_sweep(tx: &mut DbTransaction<'_>) -> Result<bool, AppError> {
    on_tx!(tx, claim_sweep())
}
pub(super) async fn prepare_entity_purge(
    tx: &mut DbTransaction<'_>,
    ids: &[Uuid],
) -> Result<Vec<Uuid>, AppError> {
    on_tx!(tx, prepare_entity_purge(ids))
}
