//! Entity operations, for every API: each asks its callout, checks the
//! caller, makes the change with its event, and records a failure.

use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::{repo, service};
use crate::{
    audit::AuditMeta,
    auth::{require_any_capability, require_read_access, scope_for_tenant, AuthContext, Scope},
    authz::proton,
    cache::{invalidate::guarded_mutation, keys, CacheCategory},
    error::AppError,
    models::{
        entity::UpdateEntity,
        entity::{CreateEntity, CreateOwnership, Entity, EntityList, ListEntities, Ownership},
        enums::{DeletedFilter, EntityStatus},
    },
    operation::{audited, callout},
    state::AppState,
};

/// The audit record of `event` on an entity, by the caller.
fn on_entity<'a>(auth: &AuthContext, id: Uuid, event: &'a str) -> AuditMeta<'a> {
    AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: None,
        target_kind: "entity",
        target_id: Some(id),
        event,
    }
}

async fn require_platform_admin(state: &AppState, auth: &AuthContext) -> Result<(), AppError> {
    let check = proton::Check::platform(auth, "manage_platform");
    proton::require(state.pool(), auth, check).await
}

/// The entities the caller may read. Deleted ones are for who runs the
/// platform.
pub async fn list(
    state: &AppState,
    auth: &AuthContext,
    params: ListEntities,
) -> Result<EntityList, AppError> {
    callout(state, auth, "entities", || {
        let mut args = json!({
            "id": params.id,
            "q": params.q,
            "kind": params.kind,
            "externalId": params.external_id,
            "tenantId": params.tenant_id,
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
        require_platform_admin(state, auth).await?;
        return repo::list_entities(state.pool(), params).await;
    }
    repo::list_entities_for_caller(state.pool(), auth, params).await
}

/// One entity, if the app's rules let the caller read it. A caller reads
/// itself, unless its token is scoped: then the rules decide, with its scopes.
pub async fn get(state: &AppState, auth: &AuthContext, id: Uuid) -> Result<Entity, AppError> {
    callout(state, auth, "entity", || json!({ "id": id })).await?;
    let entity = repo::get_entity(state.pool(), id).await?;
    if auth.entity_id == id && !auth.scoped {
        return Ok(entity);
    }
    match proton::Check::caller(state.pool(), auth, id, "read").await? {
        Some(check) => proton::require(state.pool(), auth, check).await?,
        None => return Err(AppError::Forbidden),
    }
    Ok(entity)
}

pub async fn create(
    state: &AppState,
    auth: &AuthContext,
    input: CreateEntity,
) -> Result<Entity, AppError> {
    callout(state, auth, "createEntity", || {
        json!({ "input": {
            "id": input.id,
            "kind": input.kind,
            "name": input.name,
            "alias": input.alias,
            "externalId": input.external_id,
            "tenantId": input.tenant_id,
            "attributes": input.attributes,
        } })
    })
    .await?;
    let meta = AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: input.tenant_id,
        target_kind: "entity",
        target_id: input.id,
        event: "entity.create",
    };
    let details = json!({
        "kind": input.kind,
        "name": input.name,
        "alias": input.alias,
        "external_id": input.external_id,
    });
    let result = async {
        let scope = scope_for_tenant(input.tenant_id);
        let manage = [("manage", scope), ("write", scope)];
        require_any_capability(state.pool(), auth, &manage).await?;
        let events = state.config.events.enabled();
        repo::create_entity_with_audit(state.pool(), events, Some(auth.entity_id), input).await
    }
    .await;
    audited(state, meta, details, result).await
}

pub async fn update(
    state: &AppState,
    auth: &AuthContext,
    id: Uuid,
    input: UpdateEntity,
) -> Result<Entity, AppError> {
    // Only what changes: an alias or external id of null clears it.
    let mut changes = Map::new();
    let mut updated = Vec::new();
    let mut change = |name: &str, field: &'static str, value: Option<Value>| {
        if let Some(value) = value {
            changes.insert(name.to_string(), value);
            updated.push(field);
        }
    };
    change("name", "name", input.name.as_ref().map(|v| json!(v)));
    change("kind", "kind", input.kind.as_ref().map(|v| json!(v)));
    change("alias", "alias", input.alias.as_ref().map(|v| json!(v)));
    let external_id = input.external_id.as_ref().map(|v| json!(v));
    change("externalId", "external_id", external_id);
    let tenant_id = input.tenant_id.map(|v| json!(v));
    change("tenantId", "tenant_id", tenant_id);
    change("status", "status", input.status.as_ref().map(|v| json!(v)));
    change("attributes", "attributes", input.attributes.clone());

    let args = || json!({ "id": id, "input": changes });
    callout(state, auth, "updateEntity", args).await?;
    let event = "entity.update";
    let details = json!({ "updated_fields": updated });
    let result =
        service::update_entity_authorized(state, auth, id, input, event, details.clone()).await;
    audited(state, on_entity(auth, id, event), details, result).await
}

/// Make an entity active.
pub async fn enable(state: &AppState, auth: &AuthContext, id: Uuid) -> Result<Entity, AppError> {
    callout(state, auth, "enableEntity", || json!({ "id": id })).await?;
    set_status(state, auth, id, EntityStatus::Active, "entity.enable").await
}

/// Make an entity inactive: it can no longer sign in.
pub async fn disable(state: &AppState, auth: &AuthContext, id: Uuid) -> Result<Entity, AppError> {
    callout(state, auth, "disableEntity", || json!({ "id": id })).await?;
    set_status(state, auth, id, EntityStatus::Inactive, "entity.disable").await
}

async fn set_status(
    state: &AppState,
    auth: &AuthContext,
    id: Uuid,
    status: EntityStatus,
    event: &str,
) -> Result<Entity, AppError> {
    let change = UpdateEntity {
        name: None,
        kind: None,
        alias: None,
        external_id: None,
        tenant_id: None,
        status: Some(status),
        attributes: None,
    };
    let result = service::update_entity_authorized(state, auth, id, change, event, json!({})).await;
    audited(state, on_entity(auth, id, event), json!({}), result).await
}

/// Delete an entity: it is hidden, and [`restore`] brings it back until it is
/// purged. Its sessions and credentials are revoked.
pub async fn delete(state: &AppState, auth: &AuthContext, id: Uuid) -> Result<(), AppError> {
    let mut args = json!({ "id": id });
    if state.callouts.operation("deleteEntity").is_some() {
        // So that a policy can tell a device from a person. An entity that is
        // not there is refused below.
        if let Ok(entity) = repo::get_entity(state.pool(), id).await {
            args["kind"] = json!(entity.kind);
        }
    }
    callout(state, auth, "deleteEntity", || args).await?;
    let result = service::delete_entity_authorized(state, auth, id).await;
    let meta = on_entity(auth, id, "entity.delete");
    audited(state, meta, json!({}), result).await
}

/// Bring back a deleted entity that is not purged yet. Its sessions and
/// credentials stay revoked: it signs in again.
pub async fn restore(state: &AppState, auth: &AuthContext, id: Uuid) -> Result<Entity, AppError> {
    callout(state, auth, "restoreEntity", || json!({ "id": id })).await?;
    let result = async {
        require_platform_admin(state, auth).await?;
        let (events, by) = (state.config.events.enabled(), Some(auth.entity_id));
        guarded_mutation(
            state.cache.as_deref(),
            CacheCategory::EntityStatus,
            &[keys::entity_status(id)],
            || repo::restore_entity_with_audit(state.pool(), events, by, id, by),
        )
        .await
    }
    .await;
    let meta = on_entity(auth, id, "entity.restore");
    audited(state, meta, json!({}), result).await?;
    repo::get_entity(state.pool(), id).await
}

/// Erase a deleted entity now. It cannot be brought back.
pub async fn purge(state: &AppState, auth: &AuthContext, id: Uuid) -> Result<(), AppError> {
    callout(state, auth, "purgeEntity", || json!({ "id": id })).await?;
    let result = async {
        require_platform_admin(state, auth).await?;
        let (events, by) = (state.config.events.enabled(), Some(auth.entity_id));
        repo::purge_entity_with_audit(state.pool(), events, by, id).await
    }
    .await;
    let meta = on_entity(auth, id, "entity.purge");
    audited(state, meta, json!({}), result).await.map(drop)
}

/// The entities `owner` answers for.
pub async fn owned(
    state: &AppState,
    auth: &AuthContext,
    owner: Uuid,
) -> Result<Vec<Entity>, AppError> {
    let args = || json!({ "ownerId": owner });
    callout(state, auth, "ownedEntities", args).await?;
    let tenant = repo::get_entity(state.pool(), owner).await?.tenant_id;
    require_read_access(state.pool(), auth, tenant, owner).await?;
    repo::list_owned(state.pool(), owner).await
}

/// Make `owner` answer for an entity.
pub async fn add_ownership(
    state: &AppState,
    auth: &AuthContext,
    owner: Uuid,
    CreateOwnership { owned_id, relation }: CreateOwnership,
) -> Result<Ownership, AppError> {
    callout(
        state,
        auth,
        "addOwnership",
        || json!({ "ownerId": owner, "ownedId": owned_id, "relation": relation }),
    )
    .await?;
    let details = json!({ "owner_id": owner, "relation": relation });
    let result = async {
        require_both_managed(state, auth, owner, owned_id).await?;
        let (events, by) = (state.config.events.enabled(), auth.entity_id);
        repo::create_ownership(state.pool(), events, by, owner, owned_id, relation).await
    }
    .await;
    let meta = on_entity(auth, owned_id, "entity_ownership.add");
    audited(state, meta, details, result).await
}

/// `owner` no longer answers for an entity.
pub async fn remove_ownership(
    state: &AppState,
    auth: &AuthContext,
    owner: Uuid,
    owned: Uuid,
) -> Result<(), AppError> {
    let args = || json!({ "ownerId": owner, "ownedId": owned });
    callout(state, auth, "removeOwnership", args).await?;
    let result = async {
        let tenant = require_both_managed(state, auth, owner, owned).await?;
        let (events, by) = (state.config.events.enabled(), auth.entity_id);
        repo::delete_ownership(state.pool(), events, by, owner, (owned, tenant)).await
    }
    .await;
    let meta = on_entity(auth, owned, "entity_ownership.remove");
    audited(state, meta, json!({ "owner_id": owner }), result).await
}

/// Refuse a caller who does not manage both the owner and the owned entity,
/// whose tenant is the answer.
async fn require_both_managed(
    state: &AppState,
    auth: &AuthContext,
    owner: Uuid,
    owned: Uuid,
) -> Result<Option<Uuid>, AppError> {
    let owner = repo::get_entity(state.pool(), owner).await?;
    let owned = repo::get_entity(state.pool(), owned).await?;
    for entity in [&owner, &owned] {
        let manage = [
            ("manage", Scope::Object(entity.id)),
            ("manage", scope_for_tenant(entity.tenant_id)),
        ];
        require_any_capability(state.pool(), auth, &manage).await?;
    }
    Ok(owned.tenant_id)
}
