//! Platform roles: roles a caller holds outside any tenant (`atom-admin`),
//! which the app's rules name as `context.platform_roles`. Granting and
//! revoking one is managing the platform; one the bootstrap file provisions
//! (`managed_by = 'config'`) changes only there.

mod postgres;
mod sqlite;

use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::{
    db::{Database, DbTransaction},
    error::{db_err, AppError},
};

/// One caller holding one platform role.
#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct PlatformRole {
    pub principal_id: Uuid,
    pub role: String,
    pub managed_by: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// A role name: lowercase, as the app's rules write it.
pub fn valid_role(role: &str) -> bool {
    let mut chars = role.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// The platform roles held, by `principal` when given, by caller and role.
pub async fn list(pool: &Database, principal: Option<Uuid>) -> Result<Vec<PlatformRole>, AppError> {
    match pool {
        Database::Postgres(pool) => postgres::list(pool, principal).await,
        Database::Sqlite(lite) => sqlite::list(&lite.pool, principal).await,
    }
    .map_err(db_err)
}

/// Grant `role` to `principal`; `false` when it already held it.
pub async fn grant_in_tx(
    tx: &mut DbTransaction<'_>,
    principal: Uuid,
    role: &str,
    managed_by: Option<&str>,
) -> Result<bool, AppError> {
    match tx {
        DbTransaction::Postgres(tx) => postgres::insert(tx, principal, role, managed_by).await,
        DbTransaction::Sqlite(tx) => sqlite::insert(tx, principal, role, managed_by).await,
    }
    .map_err(db_err)
}

/// Revoke `role` from `principal`; `false` when it did not hold it. One the
/// bootstrap file provisions is refused.
pub async fn revoke_in_tx(
    tx: &mut DbTransaction<'_>,
    principal: Uuid,
    role: &str,
) -> Result<bool, AppError> {
    let managed = match tx {
        DbTransaction::Postgres(tx) => postgres::managed_by(tx, principal, role).await,
        DbTransaction::Sqlite(tx) => sqlite::managed_by(tx, principal, role).await,
    }
    .map_err(db_err)?;
    match managed {
        None => return Ok(false),
        Some(Some(_)) => {
            return Err(AppError::Conflict(
                "this platform role is provisioned by the bootstrap file; change it there".into(),
            ))
        }
        Some(None) => {}
    }
    match tx {
        DbTransaction::Postgres(tx) => postgres::delete(tx, principal, role).await,
        DbTransaction::Sqlite(tx) => sqlite::delete(tx, principal, role).await,
    }
    .map_err(db_err)?;
    Ok(true)
}

/// Mark `principal`'s `role` as provisioned by `managed_by` (the bootstrap
/// file).
pub async fn claim_in_tx(
    tx: &mut DbTransaction<'_>,
    principal: Uuid,
    role: &str,
    managed_by: &str,
) -> Result<(), AppError> {
    match tx {
        DbTransaction::Postgres(tx) => {
            postgres::set_managed_by(tx, principal, role, managed_by).await
        }
        DbTransaction::Sqlite(tx) => sqlite::set_managed_by(tx, principal, role, managed_by).await,
    }
    .map_err(db_err)
}
