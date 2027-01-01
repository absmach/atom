//! Tenant operations, for every API: each asks its callout, checks the
//! caller, makes the change with its event, and records a failure.

pub mod invitations;
pub mod members;

use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::repo;
use crate::{
    audit::{self, AuditEvent, AuditMeta},
    auth::{has_capability_in_scope, AuthContext, Scope},
    authz::proton,
    cache::{
        invalidate::{begin_all, end_all, guarded_mutation},
        keys, CacheCategory, CacheClient,
    },
    db::Database,
    error::{db_err, AppError},
    models::{
        enums::{AuditOutcome, TenantStatus},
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
    repo::list_tenants_for_caller(state.pool(), auth, params).await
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
        require_update(state, auth, id, &input).await?;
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

/// May the caller change what `input` names of `tenant`: who runs the platform,
/// or whom the app's rules let update the tenant and each field that is sent.
async fn require_update(
    state: &AppState,
    auth: &AuthContext,
    tenant: Uuid,
    input: &UpdateTenant,
) -> Result<(), AppError> {
    if has_capability_in_scope(state.pool(), auth, "manage", Scope::Platform).await? {
        return Ok(());
    }
    let asked = [
        ("update", true),
        ("update.name", input.name.is_some()),
        ("update.alias", input.alias.is_some()),
    ];
    let checks = (asked.into_iter().filter(|(_, sent)| *sent))
        .map(|(action, _)| {
            let check = proton::Check::tenant(auth, tenant, action);
            (check, Default::default())
        })
        .collect();
    let answers = proton::allowed_each(state.pool(), auth, checks).await?;
    match answers.into_iter().all(|allowed| allowed) {
        true => Ok(()),
        false => Err(AppError::Forbidden),
    }
}

/// May the caller delete `tenant`: who runs the platform, or whom the app's
/// rules let. Only the first brings it back.
async fn require_delete(
    state: &AppState,
    auth: &AuthContext,
    tenant: Uuid,
) -> Result<(), AppError> {
    let platform = proton::Check::platform(auth, "manage_platform");
    if proton::allowed(state.pool(), auth, platform).await? {
        return Ok(());
    }
    let check = proton::Check::tenant(auth, tenant, "delete");
    proton::require(state.pool(), auth, check).await
}

/// Change a tenant's status, or delete it (`TenantStatus::Deleted`): a deleted
/// tenant is hidden, and [`restore`] brings it back until it is purged. Every
/// status but active also revokes its members' sessions.
pub async fn set_status(
    state: &AppState,
    auth: &AuthContext,
    id: Uuid,
    status: TenantStatus,
) -> Result<Tenant, AppError> {
    let (operation, event) = match status {
        TenantStatus::Active => ("enableTenant", "tenant.enable"),
        TenantStatus::Inactive => ("disableTenant", "tenant.disable"),
        TenantStatus::Frozen => ("freezeTenant", "tenant.freeze"),
        TenantStatus::Deleted => ("deleteTenant", "tenant.delete"),
    };
    callout(state, auth, operation, || json!({ "id": id })).await?;
    let meta = on_tenant(auth, id, event);
    let details = match status {
        TenantStatus::Deleted => json!({}),
        _ => json!({ "status": status }),
    };
    let result = async {
        if status == TenantStatus::Deleted {
            require_delete(state, auth, id).await?;
        } else {
            let check = proton::Check::platform(auth, "manage_platform");
            proton::require(state.pool(), auth, check).await?;
        }
        match state.cache.as_deref() {
            None => write_status(state, auth, id, status, event).await,
            // Re-enabling revokes nothing, so the tenant's status is all that
            // is cached of it.
            Some(cache) if status == TenantStatus::Active => {
                guarded_mutation(
                    Some(cache),
                    CacheCategory::TenantStatus,
                    &[keys::tenant_status(id)],
                    || write_status(state, auth, id, status, event),
                )
                .await
            }
            Some(cache) => {
                revoke_with_status(state, cache, auth, id, status, &meta, &details).await
            }
        }
    }
    .await;
    audited(state, meta, details, result).await
}

async fn write_status(
    state: &AppState,
    auth: &AuthContext,
    id: Uuid,
    status: TenantStatus,
    event: &'static str,
) -> Result<Tenant, AppError> {
    let (pool, events) = (state.pool(), state.config.events.enabled());
    let by = Some(auth.entity_id);
    if status == TenantStatus::Deleted {
        repo::soft_delete_tenant_with_audit(pool, events, by, id, by).await
    } else {
        repo::change_tenant_status_with_audit(pool, events, by, id, status, event).await
    }
}

/// [`write_status`] where sessions are cached. The change revokes the members'
/// sessions, so no cached one may stay readable: it would count again as soon
/// as the tenant is active. The sessions are listed under the tenant's lock,
/// and kept out of the cache before any of them changes.
async fn revoke_with_status(
    state: &AppState,
    cache: &CacheClient,
    auth: &AuthContext,
    id: Uuid,
    status: TenantStatus,
    meta: &AuditMeta<'_>,
    details: &Value,
) -> Result<Tenant, AppError> {
    let (events, by) = (state.config.events.enabled(), Some(auth.entity_id));
    let mut tx = state.begin().await.map_err(db_err)?;
    let sessions = repo::lock_tenant_and_collect_session_ids_in_tx(&mut tx, id).await?;
    let sessions: Vec<String> = sessions.into_iter().map(keys::session).collect();
    let tenant = [keys::tenant_status(id)];
    let groups: [(CacheCategory, &[String]); 2] = [
        (CacheCategory::TenantStatus, &tenant),
        (CacheCategory::Session, &sessions),
    ];
    let leases = begin_all(cache, &groups).await?;
    let changed = if status == TenantStatus::Deleted {
        repo::deactivate_and_finish_tenant_soft_delete_in_tx(&mut tx, events, by, by, id).await
    } else {
        repo::change_tenant_status_in_tx(&mut tx, events, by, id, status, meta.event).await
    };
    match changed {
        Ok(tenant) => {
            audit::commit_observed_with_cache_groups(tx, cache, leases, tenant, meta, details).await
        }
        Err(error) => {
            end_all(cache, leases).await;
            Err(error)
        }
    }
}

/// Bring back a deleted tenant that is not purged yet, and what is in it.
/// Sessions and certificates stay revoked: members sign in again.
pub async fn restore(state: &AppState, auth: &AuthContext, id: Uuid) -> Result<Tenant, AppError> {
    callout(state, auth, "restoreTenant", || json!({ "id": id })).await?;
    let (events, by) = (state.config.events.enabled(), Some(auth.entity_id));
    let meta = on_tenant(auth, id, "tenant.restore");
    let result = async {
        let check = proton::Check::platform(auth, "manage_platform");
        proton::require(state.pool(), auth, check).await?;
        let Some(cache) = state.cache.as_deref() else {
            return repo::restore_tenant_with_audit(state.pool(), events, by, id, by).await;
        };
        // Credentials work again too. A cached one says it does not, whatever
        // the tenant's status, until it leaves the cache.
        let mut tx = state.begin().await.map_err(db_err)?;
        let (restored, credentials) =
            repo::reactivate_tenant_and_collect_credential_ids_in_tx(&mut tx, id, by).await?;
        let credentials: Vec<String> = credentials.into_iter().map(keys::credential).collect();
        let tenant = [keys::tenant_status(id)];
        let groups: [(CacheCategory, &[String]); 2] = [
            (CacheCategory::TenantStatus, &tenant),
            (CacheCategory::Credential, &credentials),
        ];
        let leases = begin_all(cache, &groups).await?;
        if let Err(error) = repo::finish_tenant_restore_in_tx(&mut tx, events, by, id).await {
            end_all(cache, leases).await;
            return Err(error);
        }
        let event = AuditEvent {
            actor_entity_id: by,
            tenant_id: Some(id),
            target_kind: Some(meta.target_kind),
            target_id: Some(id),
            event: meta.event,
            outcome: AuditOutcome::Allow,
            details: json!({}),
        };
        let pool = state.pool();
        audit::commit_observed_with_cache_and_audit(pool, tx, cache, leases, restored, event).await
    }
    .await;
    audited(state, meta, json!({}), result).await
}

/// Erase a deleted tenant and all its data now. It cannot be brought back.
pub async fn purge(state: &AppState, auth: &AuthContext, id: Uuid) -> Result<(), AppError> {
    callout(state, auth, "purgeTenant", || json!({ "id": id })).await?;
    let result = async {
        let check = proton::Check::platform(auth, "manage_platform");
        proton::require(state.pool(), auth, check).await?;
        let (events, by) = (state.config.events.enabled(), Some(auth.entity_id));
        repo::purge_tenant_with_audit(state.pool(), events, by, id).await
    }
    .await;
    let meta = on_tenant(auth, id, "tenant.purge");
    audited(state, meta, json!({}), result).await.map(drop)
}

/// May the caller read `tenant`: whoever may list every tenant, a member
/// (even of an inactive tenant), or whom the app's rules allow. For a scoped
/// token the rules alone decide, with its scopes.
async fn require_read(state: &AppState, auth: &AuthContext, tenant: Uuid) -> Result<(), AppError> {
    if reads_every_tenant(state.pool(), auth).await?
        || !auth.scoped
            && repo::member_roles(state.pool(), tenant, auth.entity_id)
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
