//! Platform roles: roles a caller holds outside any tenant (`atom-admin`),
//! which the app's rules name as `context.platform_roles`. Granting and
//! revoking one is managing the platform; one the bootstrap file provisions
//! (`managed_by = 'config'`) changes only there.

use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::{
    db::{Database, DbTransaction},
    error::{db_err, AppError},
};

/// One caller holding one platform role.
#[derive(Debug, Clone, sqlx::FromRow)]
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
    let sql = "SELECT principal_id, role, managed_by, created_at FROM platform_roles
               WHERE ($1 IS NULL OR principal_id = $1) ORDER BY principal_id, role";
    match pool {
        Database::Postgres(p) => {
            sqlx::query_as(&sql.replace("$1 IS NULL", "$1::uuid IS NULL"))
                .bind(principal)
                .fetch_all(p)
                .await
        }
        Database::Sqlite(l) => sqlx::query_as(sql).bind(principal).fetch_all(&l.pool).await,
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
    let sql = "INSERT INTO platform_roles (principal_id, role, managed_by) VALUES ($1, $2, $3)
               ON CONFLICT (principal_id, role) DO NOTHING";
    match tx {
        DbTransaction::Postgres(pg) => sqlx::query(sql)
            .bind(principal)
            .bind(role)
            .bind(managed_by)
            .execute(&mut **pg)
            .await
            .map(|r| r.rows_affected() == 1),
        DbTransaction::Sqlite(lite) => sqlx::query(sql)
            .bind(principal)
            .bind(role)
            .bind(managed_by)
            .execute(&mut **lite)
            .await
            .map(|r| r.rows_affected() == 1),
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
    let managed: Option<Option<String>> = {
        let sql = "SELECT managed_by FROM platform_roles WHERE principal_id = $1 AND role = $2";
        match tx {
            DbTransaction::Postgres(pg) => {
                sqlx::query_scalar(sql)
                    .bind(principal)
                    .bind(role)
                    .fetch_optional(&mut **pg)
                    .await
            }
            DbTransaction::Sqlite(lite) => {
                sqlx::query_scalar(sql)
                    .bind(principal)
                    .bind(role)
                    .fetch_optional(&mut **lite)
                    .await
            }
        }
        .map_err(db_err)?
    };
    match managed {
        None => return Ok(false),
        Some(Some(_)) => {
            return Err(AppError::Conflict(
                "this platform role is provisioned by the bootstrap file; change it there".into(),
            ))
        }
        Some(None) => {}
    }
    let sql = "DELETE FROM platform_roles WHERE principal_id = $1 AND role = $2";
    match tx {
        DbTransaction::Postgres(pg) => sqlx::query(sql)
            .bind(principal)
            .bind(role)
            .execute(&mut **pg)
            .await
            .map(|_| ()),
        DbTransaction::Sqlite(lite) => sqlx::query(sql)
            .bind(principal)
            .bind(role)
            .execute(&mut **lite)
            .await
            .map(|_| ()),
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
    let sql = "UPDATE platform_roles SET managed_by = $3 WHERE principal_id = $1 AND role = $2";
    match tx {
        DbTransaction::Postgres(pg) => sqlx::query(sql)
            .bind(principal)
            .bind(role)
            .bind(managed_by)
            .execute(&mut **pg)
            .await
            .map(|_| ()),
        DbTransaction::Sqlite(lite) => sqlx::query(sql)
            .bind(principal)
            .bind(role)
            .bind(managed_by)
            .execute(&mut **lite)
            .await
            .map(|_| ()),
    }
    .map_err(db_err)
}
