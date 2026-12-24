//! Native sqlite signing-key storage.
use super::SigningKeyStorageSummary;
use crate::error::{db_err, AppError};
use sqlx::SqlitePool as Database;

pub(super) async fn storage_summary(pool: &Database) -> Result<SigningKeyStorageSummary, AppError> {
    sqlx::query_as("SELECT COUNT(*) AS total, COUNT(*) FILTER (WHERE private_key_ciphertext IS NOT NULL) AS encrypted, COUNT(*) FILTER (WHERE private_key IS NOT NULL) AS plaintext FROM signing_keys")
        .fetch_one(pool).await.map_err(db_err)
}
