//! Tenant operations, for every API: each asks its callout, checks the
//! caller and does the work.

use serde_json::json;
use uuid::Uuid;

use super::repo;
use crate::{
    auth::{has_capability_in_scope, AuthContext, Scope},
    authz::proton,
    db::Database,
    error::AppError,
    models::{
        enums::DeletedFilter,
        tenant::{ListTenants, Tenant, TenantList},
    },
    operation::callout,
    state::AppState,
};

/// The tenants the caller may read. Deleted ones are for who runs the
/// platform.
pub async fn list(
    state: &AppState,
    auth: &AuthContext,
    params: ListTenants,
) -> Result<TenantList, AppError> {
    callout(state, auth, "tenants", || {
        let mut args = json!({
            "id": params.id,
            "idContains": params.id_contains,
            "q": params.q,
            "name": params.name,
            "alias": params.alias,
            "tags": params.tags,
            "status": params.status,
            "deleted": params.deleted,
            "order": params.order,
            "dir": params.dir,
            "limit": params.limit,
            "offset": params.offset,
        });
        if let Some(args) = args.as_object_mut() {
            args.retain(|_, value| !value.is_null());
        }
        args
    })
    .await?;
    if params.deleted != DeletedFilter::Live {
        let check = proton::Check::platform(auth, "manage_platform");
        proton::require(state.pool(), auth, check).await?;
        repo::list_tenants(state.pool(), params).await
    } else if reads_every_tenant(state.pool(), auth).await? {
        repo::list_tenants(state.pool(), params).await
    } else {
        repo::list_tenants_for_entity(state.pool(), auth, params).await
    }
}

pub async fn get(state: &AppState, auth: &AuthContext, id: Uuid) -> Result<Tenant, AppError> {
    callout(state, auth, "tenant", || json!({ "id": id })).await?;
    require_read(state, auth, id).await?;
    repo::get_tenant(state.pool(), id).await
}

/// The roles the caller holds in the tenant, by name.
pub async fn my_roles(
    state: &AppState,
    auth: &AuthContext,
    id: Uuid,
) -> Result<Vec<String>, AppError> {
    callout(state, auth, "myTenantRoles", || json!({ "tenantId": id })).await?;
    require_read(state, auth, id).await?;
    let roles = repo::member_roles(state.pool(), id, auth.entity_id).await?;
    Ok(roles.unwrap_or_default())
}

/// May the caller read `tenant`: whoever may list every tenant, a member
/// (even of an inactive tenant), or whom the app's rules allow.
async fn require_read(state: &AppState, auth: &AuthContext, tenant: Uuid) -> Result<(), AppError> {
    if reads_every_tenant(state.pool(), auth).await?
        || repo::member_roles(state.pool(), tenant, auth.entity_id)
            .await?
            .is_some()
    {
        return Ok(());
    }
    let check = proton::Check::tenant(auth, tenant, "read");
    proton::require(state.pool(), auth, check).await
}

async fn reads_every_tenant(pool: &Database, auth: &AuthContext) -> Result<bool, AppError> {
    for capability in ["read", "manage"] {
        if has_capability_in_scope(pool, auth, capability, Scope::Platform).await? {
            return Ok(true);
        }
    }
    Ok(false)
}
