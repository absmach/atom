//! A tenant's members: who they are, who may join them, and their roles.

use serde_json::json;
use uuid::Uuid;

use super::on_tenant;
use crate::{
    auth::AuthContext,
    authz::proton,
    error::AppError,
    models::{
        entity::EntityList,
        tenant::{ListMemberships, ListTenantMembers, MembershipList},
    },
    operation::{audited, callout},
    state::AppState,
    tenants::repo,
};

/// Refused unless the caller manages the tenant's members and invitations.
pub(super) async fn require_members(
    state: &AppState,
    auth: &AuthContext,
    tenant: Uuid,
) -> Result<(), AppError> {
    let check = proton::Check::members(auth, tenant);
    proton::require(state.pool(), auth, check).await
}

pub async fn list(
    state: &AppState,
    auth: &AuthContext,
    tenant: Uuid,
    params: ListTenantMembers,
) -> Result<EntityList, AppError> {
    let ListTenantMembers {
        q,
        id,
        status,
        limit,
        offset,
    } = params;
    callout(state, auth, "tenantMembers", || {
        json!({
            "tenantId": tenant,
            "q": q,
            "id": id,
            "status": status,
            "limit": limit,
            "offset": offset,
        })
    })
    .await?;
    require_members(state, auth, tenant).await?;
    repo::list_tenant_members(state.pool(), tenant, q, id, status, limit, offset).await
}

/// Who holds which roles where: a tenant's memberships, for who manages its
/// members, or one caller's, for itself. Any other question is about the whole
/// platform.
pub async fn memberships(
    state: &AppState,
    auth: &AuthContext,
    params: ListMemberships,
) -> Result<MembershipList, AppError> {
    let ListMemberships {
        tenant_id,
        entity_id,
        limit,
        offset,
    } = params;
    callout(state, auth, "memberships", || {
        json!({
            "tenantId": tenant_id,
            "entityId": entity_id,
            "limit": limit,
            "offset": offset,
        })
    })
    .await?;
    match tenant_id {
        // A scoped token reads no more than its scopes, its caller's own too.
        _ if entity_id == Some(auth.entity_id) && !auth.scoped => {}
        Some(tenant) => require_members(state, auth, tenant).await?,
        None => {
            let check = proton::Check::platform(auth, "read_platform");
            proton::require(state.pool(), auth, check).await?;
        }
    }
    repo::list_memberships(state.pool(), tenant_id, entity_id, limit, offset).await
}

/// Callers that match `q` and could be made members.
pub async fn assignable(
    state: &AppState,
    auth: &AuthContext,
    tenant: Uuid,
    q: &str,
    limit: i64,
    offset: i64,
) -> Result<EntityList, AppError> {
    let q = q.trim();
    callout(
        state,
        auth,
        "tenantAssignableEntities",
        || json!({ "tenantId": tenant, "q": q, "limit": limit, "offset": offset }),
    )
    .await?;
    if q.len() < 3 {
        return Err(AppError::bad_request(
            "q must contain at least 3 characters",
        ));
    }
    require_members(state, auth, tenant).await?;
    repo::list_tenant_assignable_entities(state.pool(), tenant, q.into(), limit, offset).await
}

/// Make `entity` an active member. Without `roles` it keeps those it has.
pub async fn add(
    state: &AppState,
    auth: &AuthContext,
    tenant: Uuid,
    entity: Uuid,
    roles: Option<Vec<String>>,
) -> Result<(), AppError> {
    callout(
        state,
        auth,
        "addTenantMember",
        || json!({ "tenantId": tenant, "entityId": entity, "roles": roles }),
    )
    .await?;
    let details = json!({ "entity_id": entity, "roles": roles });
    let result = async {
        require_members(state, auth, tenant).await?;
        let (events, by) = (state.config.events.enabled(), Some(auth.entity_id));
        repo::add_tenant_member_with_audit(state.pool(), events, by, tenant, entity, roles).await
    }
    .await;
    let meta = on_tenant(auth, tenant, "tenant_member.add");
    audited(state, meta, details, result).await
}

/// Set the roles an active member holds: the app's tenant roles, by name.
pub async fn set_roles(
    state: &AppState,
    auth: &AuthContext,
    tenant: Uuid,
    entity: Uuid,
    roles: Vec<String>,
) -> Result<(), AppError> {
    callout(
        state,
        auth,
        "setTenantMemberRoles",
        || json!({ "tenantId": tenant, "entityId": entity, "roles": roles }),
    )
    .await?;
    let details = json!({ "entity_id": entity, "roles": roles });
    let result = async {
        require_members(state, auth, tenant).await?;
        let (events, by) = (state.config.events.enabled(), Some(auth.entity_id));
        let pool = state.pool();
        repo::set_tenant_member_roles_with_audit(pool, events, by, tenant, entity, roles).await
    }
    .await;
    let meta = on_tenant(auth, tenant, "tenant_member.update");
    audited(state, meta, details, result).await
}

pub async fn remove(
    state: &AppState,
    auth: &AuthContext,
    tenant: Uuid,
    entity: Uuid,
) -> Result<(), AppError> {
    callout(
        state,
        auth,
        "removeTenantMember",
        || json!({ "tenantId": tenant, "entityId": entity }),
    )
    .await?;
    let result = async {
        require_members(state, auth, tenant).await?;
        let (events, by) = (state.config.events.enabled(), Some(auth.entity_id));
        repo::remove_tenant_member_with_audit(state.pool(), events, by, tenant, entity).await
    }
    .await;
    let meta = on_tenant(auth, tenant, "tenant_member.remove");
    audited(state, meta, json!({ "entity_id": entity }), result).await
}
