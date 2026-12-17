//! Resolving an entity's alias path to its UUIDs.

mod postgres;
mod sqlite;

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
            match pool {
                Database::Postgres(pool) => postgres::active_tenant(pool, id).await,
                Database::Sqlite(lite) => sqlite::active_tenant(&lite.pool, id).await,
            }
            .map_err(db_err)?
            .ok_or_else(|| AppError::not_found(format!("active tenant {id} not found")))?,
        ),
        (None, Some(alias), false) => Some(
            match pool {
                Database::Postgres(pool) => postgres::active_tenant_by_alias(pool, alias).await,
                Database::Sqlite(lite) => sqlite::active_tenant_by_alias(&lite.pool, alias).await,
            }
            .map_err(db_err)?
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
    let object_id = match pool {
        Database::Postgres(pool) => postgres::entity(pool, tenant_id, &object_alias).await,
        Database::Sqlite(lite) => sqlite::entity(&lite.pool, tenant_id, &object_alias).await,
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
