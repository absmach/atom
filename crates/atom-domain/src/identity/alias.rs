//! Resolving an entity's alias path to its UUIDs.

use crate::{
    db::Database,
    error::{db_err, AppError},
};
use uuid::Uuid;

/// The UUIDs an alias path resolves to.
#[derive(Debug, Clone, Copy)]
pub struct ResolvedAlias {
    pub tenant_id: Option<Uuid>,
    pub object_id: Uuid,
}

/// Resolve a human alias path to canonical UUIDs.
///
/// Two-level: first resolve the tenant (by id, or case-folded `alias`), then the
/// entity by its case-folded `alias` within that tenant. Global entities are
/// selected explicitly and resolve with no tenant UUID. Resolution reveals only
/// the UUIDs; the actual authorization is the subsequent check by UUID.
/// Returns `NotFound` if either level is missing.
pub async fn resolve_alias(
    pool: &Database,
    tenant_id: Option<Uuid>,
    tenant_alias: Option<&str>,
    global: bool,
    object_alias: &str,
) -> Result<ResolvedAlias, AppError> {
    let tenant_alias = tenant_alias
        .map(str::trim)
        .filter(|alias| !alias.is_empty());
    let tenant_id = match (tenant_id, tenant_alias, global) {
        (Some(id), None, false) => Some(
            active_tenant(pool, "id = $1", id)
                .await?
                .ok_or_else(|| AppError::not_found(format!("active tenant {id} not found")))?,
        ),
        (None, Some(alias), false) => Some(
            active_tenant(pool, "lower(alias) = lower($1)", alias.to_string())
                .await?
                .ok_or_else(|| AppError::not_found(format!("tenant alias '{alias}' not found")))?,
        ),
        (None, None, true) => None,
        _ => {
            return Err(AppError::bad_request(
                "provide exactly one tenant selector: tenant_id, tenant_alias, or global",
            ))
        }
    };

    let object_alias = object_alias.trim().to_ascii_lowercase();
    if object_alias.is_empty() {
        return Err(AppError::bad_request("object_alias must not be empty"));
    }
    let sql = "SELECT id FROM entities
               WHERE tenant_id IS NOT DISTINCT FROM $1 AND lower(alias) = $2
                 AND deleted_at IS NULL";
    let object_id: Option<Uuid> = match pool {
        Database::Postgres(p) => {
            sqlx::query_scalar(sql)
                .bind(tenant_id)
                .bind(&object_alias)
                .fetch_optional(p)
                .await
        }
        Database::Sqlite(l) => {
            sqlx::query_scalar(sql)
                .bind(tenant_id)
                .bind(&object_alias)
                .fetch_optional(&l.pool)
                .await
        }
    }
    .map_err(db_err)?;
    let object_id = object_id.ok_or_else(|| {
        let scope = tenant_id
            .map(|id| format!("tenant {id}"))
            .unwrap_or_else(|| "global scope".to_string());
        AppError::not_found(format!("alias '{object_alias}' not found in {scope}"))
    })?;
    Ok(ResolvedAlias {
        tenant_id,
        object_id,
    })
}

/// The active tenant matching `predicate` on `value`.
async fn active_tenant<T>(
    pool: &Database,
    predicate: &str,
    value: T,
) -> Result<Option<Uuid>, AppError>
where
    T: for<'q> sqlx::Encode<'q, sqlx::Postgres>
        + sqlx::Type<sqlx::Postgres>
        + for<'q> sqlx::Encode<'q, sqlx::Sqlite>
        + sqlx::Type<sqlx::Sqlite>
        + Send,
{
    let sql = format!(
        "SELECT id FROM tenants WHERE {predicate} AND status = 'active' AND deleted_at IS NULL"
    );
    match pool {
        Database::Postgres(p) => sqlx::query_scalar(&sql).bind(value).fetch_optional(p).await,
        Database::Sqlite(l) => {
            sqlx::query_scalar(&sql)
                .bind(value)
                .fetch_optional(&l.pool)
                .await
        }
    }
    .map_err(db_err)
}
