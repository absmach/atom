//! Signing-key persistence. Key generation, encryption, loading and rotation policy remain shared.
mod postgres;
mod sql;
mod sqlite;
use super::{KeyStorageValues, SigningKeyStorageSummary};
use crate::error::db_err;
use crate::{
    db::{on_db, on_pool, on_tx, Database, DbTransaction, IntoTarget},
    error::AppError,
};
use chrono::{DateTime, Utc};

#[derive(sqlx::FromRow)]
pub(super) struct StoredKey {
    pub kid: String,
    pub public_key: String,
    pub private_key: Option<String>,
    pub private_key_ciphertext: Option<Vec<u8>>,
    pub private_key_nonce: Option<Vec<u8>>,
    pub private_key_key_id: Option<String>,
    pub private_key_encryption_alg: Option<String>,
    pub status: String,
}
#[derive(sqlx::FromRow)]
pub(super) struct KeyMetadata {
    pub kid: String,
    pub algorithm: String,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub has_plaintext: bool,
    pub has_ciphertext: bool,
    pub private_key_key_id: Option<String>,
}

pub(super) async fn active_keys<'e, E>(executor: E) -> Result<Vec<StoredKey>, AppError>
where
    E: IntoTarget<'e>,
{
    on_db!(executor, |executor| sqlx::query_as(sql::ACTIVE_KEYS)
        .fetch_all(executor)
        .await
        .map_err(db_err))
}

pub(super) async fn insert_primary<'e, E>(
    executor: E,
    kid: &str,
    public_pem: &str,
    storage: KeyStorageValues,
) -> Result<(), AppError>
where
    E: IntoTarget<'e>,
{
    on_db!(executor, |executor| {
        sqlx::query(sql::INSERT_PRIMARY)
            .bind(kid)
            .bind(public_pem)
            .bind(storage.plaintext)
            .bind(storage.ciphertext)
            .bind(storage.nonce)
            .bind(storage.key_id)
            .bind(storage.encryption_alg)
            .execute(executor)
            .await
            .map_err(db_err)?;
        Ok(())
    })
}

pub(super) async fn primary_count(pool: &Database) -> Result<i64, AppError> {
    on_pool!(pool, |pool| sqlx::query_scalar(sql::PRIMARY_COUNT)
        .fetch_one(pool)
        .await
        .map_err(db_err))
}

pub(super) async fn demote_active(tx: &mut DbTransaction<'_>) -> Result<(), AppError> {
    on_tx!(tx, |conn| {
        sqlx::query(sql::RETIRE_STANDBY)
            .execute(&mut *conn)
            .await
            .map_err(db_err)?;
        sqlx::query(sql::DEMOTE_PRIMARY)
            .execute(conn)
            .await
            .map_err(db_err)?;
        Ok(())
    })
}

pub(super) async fn legacy_keys(pool: &Database) -> Result<Vec<(String, String)>, AppError> {
    on_pool!(pool, |pool| sqlx::query_as(sql::LEGACY_KEYS)
        .fetch_all(pool)
        .await
        .map_err(db_err))
}

pub(super) async fn encrypt_legacy(
    pool: &Database,
    kid: &str,
    ciphertext: &[u8],
    nonce: &[u8],
    key_id: &str,
    algorithm: &str,
) -> Result<(), AppError> {
    on_pool!(pool, |pool| {
        sqlx::query(sql::ENCRYPT_LEGACY)
            .bind(kid)
            .bind(ciphertext)
            .bind(nonce)
            .bind(key_id)
            .bind(algorithm)
            .execute(pool)
            .await
            .map_err(db_err)?;
        Ok(())
    })
}

pub(super) async fn metadata(pool: &Database) -> Result<Vec<KeyMetadata>, AppError> {
    on_pool!(pool, |pool| sqlx::query_as(sql::KEY_METADATA)
        .fetch_all(pool)
        .await
        .map_err(db_err))
}

pub(super) async fn storage_summary(pool: &Database) -> Result<SigningKeyStorageSummary, AppError> {
    on_pool!(pool, storage_summary())
}
