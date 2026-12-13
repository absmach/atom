use serde::Serialize;
use uuid::Uuid;

use super::{postgres, source_changed, sqlite, Scope};
use crate::{
    db::{Database, DbTransaction, IntoTarget, Target},
    error::{db_err, AppError},
};

#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
pub(super) struct Source {
    pub revision: i64,
    pub sha256: String,
    pub size_bytes: i64,
    pub content_type: String,
    pub public: bool,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub(super) struct Passage {
    pub start: i64,
    pub end: i64,
    pub text: String,
}

#[derive(Debug, Clone, Copy, sqlx::FromRow)]
pub(super) struct IndexKey {
    pub tenant_id: Uuid,
    pub owner_id: Uuid,
    pub source_id: Uuid,
}

pub(super) async fn active_owner<'e>(
    executor: impl IntoTarget<'e>,
    scope: &Scope,
) -> Result<bool, AppError> {
    match executor.into_target() {
        Target::PoolPostgres(pool) => postgres::active_owner(pool, scope).await,
        Target::PoolSqlite(pool) => sqlite::active_owner(pool, scope).await,
        Target::ConnectionPostgres(conn) => postgres::active_owner(conn, scope).await,
        Target::ConnectionSqlite(conn) => sqlite::active_owner(conn, scope).await,
    }
    .map_err(db_err)
}

pub(super) async fn source(
    pool: &Database,
    scope: &Scope,
    id: Uuid,
) -> Result<Option<Source>, AppError> {
    match pool {
        Database::Postgres(pool) => postgres::source(pool, scope, id, false).await,
        Database::Sqlite(db) => sqlite::source(&db.pool, scope, id).await,
    }
    .map_err(db_err)
}

pub(super) async fn indexed(
    pool: &Database,
    scope: &Scope,
    id: Uuid,
    version: &Source,
) -> Result<bool, AppError> {
    match pool {
        Database::Postgres(pool) => postgres::indexed(pool, scope, id, version).await,
        Database::Sqlite(db) => sqlite::indexed(&db.pool, scope, id, version).await,
    }
    .map_err(db_err)
}

pub(super) async fn passages(
    pool: &Database,
    scope: &Scope,
    id: Uuid,
    version: &Source,
) -> Result<Vec<Passage>, AppError> {
    match pool {
        Database::Postgres(pool) => postgres::passages(pool, scope, id, version).await,
        Database::Sqlite(db) => sqlite::passages(&db.pool, scope, id, version).await,
    }
    .map_err(db_err)
}

pub(super) async fn replace(
    pool: &Database,
    scope: &Scope,
    id: Uuid,
    expected: &Source,
    parts: impl Iterator<Item = Passage>,
) -> Result<(), AppError> {
    let parts: Vec<_> = parts.collect();
    let parts = serde_json::to_string(&parts).map_err(|e| AppError::Internal(e.into()))?;

    let mut tx = pool.begin().await.map_err(db_err)?;
    super::authorize_owner_on(&mut tx, scope).await?;
    let key = IndexKey {
        tenant_id: scope.tenant_id,
        owner_id: scope.owner_id,
        source_id: id,
    };
    match &mut tx {
        DbTransaction::Postgres(conn) => {
            let current = postgres::source(&mut **conn, scope, id, true)
                .await
                .map_err(db_err)?;
            if current.as_ref() != Some(expected) {
                return Err(source_changed());
            }
            postgres::remove_index(&mut **conn, key)
                .await
                .map_err(db_err)?;
            postgres::insert(&mut **conn, key, expected, &parts)
                .await
                .map_err(db_err)?;
        }
        DbTransaction::Sqlite(conn) => {
            let current = sqlite::source(&mut **conn, scope, id)
                .await
                .map_err(db_err)?;
            if current.as_ref() != Some(expected) {
                return Err(source_changed());
            }
            sqlite::remove_index(&mut **conn, key)
                .await
                .map_err(db_err)?;
            sqlite::insert(&mut **conn, key, expected, &parts)
                .await
                .map_err(db_err)?;
        }
    }
    tx.commit().await.map_err(db_err)
}

pub(super) async fn cleanup_keys(
    pool: &Database,
    after: Option<IndexKey>,
    limit: i64,
) -> Result<Vec<IndexKey>, AppError> {
    match pool {
        Database::Postgres(pool) => postgres::cleanup_keys(pool, after, limit).await,
        Database::Sqlite(db) => sqlite::cleanup_keys(&db.pool, after, limit).await,
    }
    .map_err(db_err)
}

pub(super) async fn remove_stale(pool: &Database, key: IndexKey) -> Result<bool, AppError> {
    match pool {
        Database::Postgres(pool) => postgres::remove_stale(pool, key).await,
        Database::Sqlite(db) => sqlite::remove_stale(&db.pool, key).await,
    }
    .map_err(db_err)
}

pub(super) async fn remove_index(pool: &Database, key: IndexKey) -> Result<(), AppError> {
    match pool {
        Database::Postgres(pool) => postgres::remove_index(pool, key).await,
        Database::Sqlite(db) => sqlite::remove_index(&db.pool, key).await,
    }
    .map_err(db_err)
}
