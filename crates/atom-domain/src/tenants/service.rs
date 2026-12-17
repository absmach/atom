//! Tenant operations, for every API: each asks its callout, checks the
//! caller, makes the change with its event, and records a failure.

use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::repo;
use crate::{
    audit::AuditMeta,
    auth::{has_capability_in_scope, require_any_capability, AuthContext, Scope},
    authz::proton,
    db::Database,
    error::AppError,
    models::{
        enums::DeletedFilter,
        tenant::{CreateTenant, ListTenants, Tenant, TenantList, UpdateTenant},
    },
    operation::{audited, callout},
    state::AppState,
};

/// The audit record of `event` on `tenant`, by the caller.
fn on_tenant<'a>(auth: &AuthContext, tenant: Uuid, event: &'a str) -> AuditMeta<'a> {
    AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: Some(tenant),
        target_kind: "tenant",
        target_id: Some(tenant),
        event,
    }
}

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

/// Create a tenant with the caller as its first admin.
pub async fn create(
    state: &AppState,
    auth: &AuthContext,
    input: CreateTenant,
) -> Result<Tenant, AppError> {
    callout(state, auth, "createTenant", || {
        json!({ "input": {
            "id": input.id,
            "name": input.name,
            "alias": input.alias,
            "tags": input.tags,
            "attributes": input.attributes,
        } })
    })
    .await?;
    let meta = AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: None,
        target_kind: "tenant",
        target_id: input.id,
        event: "tenant.create",
    };
    let details = json!({ "name": input.name, "alias": input.alias });
    let result = async {
        let check = proton::Check::platform(auth, "create_tenant");
        proton::require(state.pool(), auth, check).await?;
        repo::create_tenant_with_audit(
            state.pool(),
            state.config.events.enabled(),
            Some(auth.entity_id),
            input,
            Some(auth.entity_id),
        )
        .await
    }
    .await;
    audited(state, meta, details, result).await
}

pub async fn update(
    state: &AppState,
    auth: &AuthContext,
    id: Uuid,
    input: UpdateTenant,
) -> Result<Tenant, AppError> {
    callout(state, auth, "updateTenant", || {
        // Only what changes: an alias of null clears it.
        let mut changes = Map::new();
        let mut change = |name: &str, value: Option<Value>| {
            changes.extend(value.map(|value| (name.to_string(), value)));
        };
        change("name", input.name.as_ref().map(|v| json!(v)));
        change("alias", input.alias.as_ref().map(|v| json!(v)));
        change("tags", input.tags.as_ref().map(|v| json!(v)));
        change("attributes", input.attributes.clone());
        json!({ "id": id, "input": changes })
    })
    .await?;
    let result = async {
        let manage = [("manage", Scope::Platform), ("manage", Scope::Tenant(id))];
        require_any_capability(state.pool(), auth, &manage).await?;
        repo::update_tenant_with_audit(
            state.pool(),
            state.config.events.enabled(),
            Some(auth.entity_id),
            id,
            input,
            Some(auth.entity_id),
        )
        .await
    }
    .await;
    let meta = on_tenant(auth, id, "tenant.update");
    audited(state, meta, json!({}), result).await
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
