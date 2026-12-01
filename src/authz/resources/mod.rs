//! Resource repository contract: the domain operations callers use, taking
//! and returning domain types ([`Resource`], [`CreateResource`], …) — never a
//! driver row, a bind parameter, or a SQL fragment.
//!
//! This is the pilot for the repository-per-domain pattern described in
//! `product-docs/development/database-backends/REPOSITORY-PATTERN.md`: the
//! `postgres` and `sqlite` submodules each own their native SQL for the same
//! set of operations, selected by matching on the already-connected
//! [`Database`]/[`DbTransaction`] (no separate backend-selector type —
//! `Database` already *is* that selector). Writes execute their statements
//! inside the caller's transaction and hand control back to the caller for
//! the atomic commit-with-outbox-event step ([`crate::audit`]), so the
//! mutation and its outbox row commit together exactly as every other
//! domain's writes do.

mod postgres;
mod sqlite;

use serde_json::Value;
use uuid::Uuid;

use crate::{
    audit,
    db::{Database, DbTransaction},
    error::{db_err, AppError},
    models::resource::{CreateResource, ListResources, Resource, ResourceList, UpdateResource},
};

/// Object group membership is a set, and a scalar attribute cannot express one.
/// The attribute write path is gone: membership is mutated only through the
/// explicit `addResourceToObjectGroup` / `removeResourceFromObjectGroup` /
/// `clearResourceObjectGroups` mutations. Rejecting the attribute rather than
/// ignoring it keeps the break loud — a caller that still sends it would
/// otherwise believe it had placed the resource in a group.
fn reject_parent_group_attribute(attrs: &Value) -> Result<(), AppError> {
    if attrs.get("parent_group_id").is_some() {
        return Err(AppError::bad_request(
            "the parent_group_id attribute is no longer supported; \
             use addResourceToObjectGroup / removeResourceFromObjectGroup",
        ));
    }
    Ok(())
}

fn search_pattern(q: Option<String>) -> Option<String> {
    q.map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .map(|value| format!("%{value}%"))
}

/// The validated fields of a new resource row, bundled so each backend's
/// `insert` takes one argument instead of nine.
pub(super) struct NewResource<'a> {
    pub id: Uuid,
    pub kind: &'a str,
    pub profile_id: Option<Uuid>,
    pub profile_version_id: Option<Uuid>,
    pub name: Option<&'a str>,
    pub alias: Option<&'a str>,
    pub tenant_id: Option<Uuid>,
    pub owner_id: Option<Uuid>,
    pub attributes: &'a Value,
}

#[derive(sqlx::FromRow)]
pub(super) struct LockedResourceRow {
    pub kind: String,
    pub profile_id: Option<Uuid>,
    pub profile_version_id: Option<Uuid>,
    pub attributes: Value,
}

pub(super) struct ResourceUpdate<'a> {
    pub id: Uuid,
    pub name: Option<String>,
    pub profile_id: Option<Uuid>,
    pub profile_version_id: Option<Uuid>,
    pub attributes: Option<&'a Value>,
    pub alias_is_set: bool,
    pub alias: Option<String>,
}

pub(crate) struct ProposedResourceProfile<'a> {
    pub tenant_id: Option<Uuid>,
    pub current_kind: &'a str,
    pub current_profile_id: Option<Uuid>,
    pub current_profile_version_id: Option<Uuid>,
    pub current_attributes: &'a Value,
    pub req_profile_id: Option<Uuid>,
    pub req_profile_version_id: Option<Uuid>,
    pub new_attributes: Option<&'a Value>,
}

async fn resolve_and_validate_version_in_tx(
    tx: &mut DbTransaction<'_>,
    profile_id: Uuid,
    requested_version_id: Option<Uuid>,
    require_non_disabled: bool,
    attributes: &Value,
) -> Result<Uuid, AppError> {
    let version = match requested_version_id {
        Some(version_id) => {
            let version = crate::identity::profile_repo::lock_profile_version_in_tx(tx, version_id)
                .await?
                .ok_or_else(|| {
                    AppError::not_found(format!("profile version {version_id} not found"))
                })?;
            if version.profile_id != profile_id {
                return Err(AppError::bad_request(format!(
                    "profile_version_id {version_id} does not belong to profile_id {profile_id}"
                )));
            }
            if require_non_disabled && version.status == "disabled" {
                return Err(AppError::bad_request(format!(
                    "profile version {version_id} is disabled"
                )));
            }
            version
        }
        None => {
            crate::identity::profile_repo::lock_latest_active_profile_version_in_tx(tx, profile_id)
                .await?
                .ok_or_else(|| {
                    AppError::bad_request(format!("profile {profile_id} has no active version"))
                })?
        }
    };
    crate::schema::validate_json_schema(&version.json_schema, attributes)?;
    Ok(version.id)
}

/// Resolves a new resource's `(kind, profile_id, profile_version_id)` and
/// validates `attributes` inside `tx`. Shared by single resource creates,
/// domain helpers (`insert_resource_in_tx`), and `commitObjectChanges`.
///
/// Lock order: any enforced-profile advisory lock (`lock_enforced_profile_in_tx`,
/// global key then tenant key) MUST be acquired before locking `profiles` rows
/// (`FOR SHARE` / `UPDATE`) so concurrent `createProfile` / `updateProfile`
/// transactions can never invert advisory and row locks.
pub(crate) async fn resolve_resource_create_profile_in_tx(
    tx: &mut DbTransaction<'_>,
    tenant_id: Option<Uuid>,
    requested_kind: Option<&str>,
    requested_profile_id: Option<Uuid>,
    requested_profile_version_id: Option<Uuid>,
    attributes: &Value,
) -> Result<(String, Option<Uuid>, Option<Uuid>), AppError> {
    let requested_kind = requested_kind.map(str::trim).filter(|k| !k.is_empty());

    if let Some(profile_id) = requested_profile_id {
        // Peek immutable `(tenant_id, object_kind, kind)` without `FOR SHARE` so
        // `lock_enforced_profile_in_tx` acquires its advisory locks before any
        // `profiles` row lock is held.
        let profile = crate::identity::profile_repo::peek_profile_in_tx(tx, profile_id)
            .await?
            .ok_or_else(|| AppError::not_found(format!("profile {profile_id} not found")))?;
        if profile.object_kind != "resource" {
            return Err(AppError::bad_request(format!(
                "profile {profile_id} is for object_kind '{}', not 'resource'",
                profile.object_kind
            )));
        }
        if profile.tenant_id.is_some() && profile.tenant_id != tenant_id {
            return Err(AppError::bad_request(format!(
                "profile {profile_id} belongs to a different tenant"
            )));
        }
        if profile.status != "active" {
            return Err(AppError::bad_request(format!(
                "profile {profile_id} is not active"
            )));
        }
        if let Some(rk) = requested_kind {
            if rk != profile.kind {
                return Err(AppError::bad_request(format!(
                    "profile kind '{}' conflicts with requested resource kind '{rk}'",
                    profile.kind
                )));
            }
        }
        if profile.kind.is_empty() || profile.kind.len() > 255 {
            return Err(AppError::bad_request("invalid kind"));
        }
        let kind = profile.kind;
        if let Some(enforced) = crate::identity::profile_repo::lock_enforced_profile_in_tx(
            tx, tenant_id, "resource", &kind,
        )
        .await?
        {
            if enforced.id != profile_id {
                return Err(AppError::bad_request(format!(
                    "resource kind '{kind}' requires enforced profile {}",
                    enforced.id
                )));
            }
        }
        // Acquire `FOR SHARE` on the target profile row after the advisory lock
        // and re-verify mutable `status`.
        let locked_profile = crate::identity::profile_repo::lock_profile_in_tx(tx, profile_id)
            .await?
            .ok_or_else(|| AppError::not_found(format!("profile {profile_id} not found")))?;
        if locked_profile.status != "active" {
            return Err(AppError::bad_request(format!(
                "profile {profile_id} is not active"
            )));
        }
        let version_id = resolve_and_validate_version_in_tx(
            tx,
            profile_id,
            requested_profile_version_id,
            true,
            attributes,
        )
        .await?;
        return Ok((kind, Some(profile_id), Some(version_id)));
    }

    if requested_profile_version_id.is_some() {
        return Err(AppError::bad_request(
            "profile_version_id requires profile_id",
        ));
    }
    let kind = requested_kind
        .ok_or_else(|| AppError::bad_request("kind is required without profile_id"))?
        .to_string();
    if kind.is_empty() || kind.len() > 255 {
        return Err(AppError::bad_request("invalid kind"));
    }

    if let Some(enforced) =
        crate::identity::profile_repo::lock_enforced_profile_in_tx(tx, tenant_id, "resource", &kind)
            .await?
    {
        let version_id =
            resolve_and_validate_version_in_tx(tx, enforced.id, None, true, attributes).await?;
        return Ok((kind, Some(enforced.id), Some(version_id)));
    }

    Ok((kind, None, None))
}

/// Validates a resource update against its bound or enforced profile inside
/// `tx`. Shared by `update_resource_with_audit` and `commitObjectChanges`.
///
/// Lock order: `lock_enforced_profile_in_tx` acquires its advisory locks before
/// `lock_profile_in_tx` takes any `profiles` row lock (`FOR SHARE`).
pub(crate) async fn resolve_resource_update_profile_in_tx(
    tx: &mut DbTransaction<'_>,
    proposed: ProposedResourceProfile<'_>,
) -> Result<(Option<Uuid>, Option<Uuid>), AppError> {
    if proposed.req_profile_id.is_none()
        && proposed.req_profile_version_id.is_none()
        && proposed.new_attributes.is_none()
    {
        return Ok((
            proposed.current_profile_id,
            proposed.current_profile_version_id,
        ));
    }
    if proposed.current_profile_id.is_none()
        && proposed.req_profile_id.is_none()
        && proposed.req_profile_version_id.is_some()
    {
        return Err(AppError::bad_request(
            "profile_version_id requires profile_id",
        ));
    }

    let enforced = crate::identity::profile_repo::lock_enforced_profile_in_tx(
        tx,
        proposed.tenant_id,
        "resource",
        proposed.current_kind,
    )
    .await?;

    let target_profile_id = if let Some(enforced) = &enforced {
        if let Some(req_pid) = proposed.req_profile_id {
            if req_pid != enforced.id {
                return Err(AppError::bad_request(format!(
                    "resource kind '{}' requires enforced profile {}",
                    proposed.current_kind, enforced.id
                )));
            }
        }
        Some(enforced.id)
    } else {
        proposed.req_profile_id.or(proposed.current_profile_id)
    };

    let Some(profile_id) = target_profile_id else {
        return Ok((None, None));
    };

    let profile = crate::identity::profile_repo::lock_profile_in_tx(tx, profile_id)
        .await?
        .ok_or_else(|| AppError::not_found(format!("profile {profile_id} not found")))?;
    if profile.object_kind != "resource" {
        return Err(AppError::bad_request(format!(
            "profile {profile_id} is for object_kind '{}', not 'resource'",
            profile.object_kind
        )));
    }
    if profile.tenant_id.is_some() && profile.tenant_id != proposed.tenant_id {
        return Err(AppError::bad_request(format!(
            "profile {profile_id} belongs to a different tenant"
        )));
    }
    let profile_changed = Some(profile_id) != proposed.current_profile_id;
    if profile_changed && profile.status != "active" {
        return Err(AppError::bad_request(format!(
            "profile {profile_id} is not active"
        )));
    }
    if profile.kind != proposed.current_kind {
        return Err(AppError::bad_request(format!(
            "profile kind '{}' conflicts with resource kind '{}'",
            profile.kind, proposed.current_kind
        )));
    }

    let requested_version_id = if proposed.req_profile_version_id.is_some() {
        proposed.req_profile_version_id
    } else if profile_changed {
        None
    } else {
        proposed.current_profile_version_id
    };
    let require_non_disabled = profile_changed
        || proposed.req_profile_version_id.is_some()
        || proposed.current_profile_version_id.is_none();
    let effective_attrs = proposed
        .new_attributes
        .unwrap_or(proposed.current_attributes);
    let version_id = resolve_and_validate_version_in_tx(
        tx,
        profile_id,
        requested_version_id,
        require_non_disabled,
        effective_attrs,
    )
    .await?;

    Ok((Some(profile_id), Some(version_id)))
}

/// Creates a resource and atomically commits its `resource.create` outbox
/// event in the same transaction (`audit::commit_with_observation` performs
/// the commit; nothing here commits early). Locks the owning tenant first,
/// same ordering the rest of the codebase's mutations use.
pub async fn create_resource_with_audit(
    pool: &Database,
    events_enabled: bool,
    actor_id: Option<Uuid>,
    req: CreateResource,
) -> Result<Resource, AppError> {
    let id = req.id.unwrap_or_else(Uuid::new_v4);
    let attrs = if req.attributes.is_null() {
        serde_json::json!({})
    } else {
        req.attributes
    };
    reject_parent_group_attribute(&attrs)?;
    let alias = crate::models::alias::validate_alias_opt(req.alias)?;

    let mut tx = pool.begin().await.map_err(db_err)?;
    crate::tenants::repo::lock_optional_active_tenant(&mut tx, req.tenant_id).await?;
    let (kind, profile_id, profile_version_id) = resolve_resource_create_profile_in_tx(
        &mut tx,
        req.tenant_id,
        Some(&req.kind),
        req.profile_id,
        req.profile_version_id,
        &attrs,
    )
    .await?;

    let new = NewResource {
        id,
        kind: &kind,
        profile_id,
        profile_version_id,
        name: req.name.as_deref(),
        alias: alias.as_deref(),
        tenant_id: req.tenant_id,
        owner_id: req.owner_id,
        attributes: &attrs,
    };
    let resource = match &mut tx {
        DbTransaction::Postgres(pg_tx) => postgres::insert(pg_tx, new).await?,
        DbTransaction::Sqlite(lite_tx) => sqlite::insert(lite_tx, new).await?,
    };

    let meta = audit::AuditMeta {
        actor_entity_id: actor_id,
        tenant_id: resource.tenant_id,
        target_kind: "resource",
        target_id: Some(resource.id),
        event: "resource.create",
    };
    let details = serde_json::json!({
        "kind": resource.kind,
        "name": resource.name,
        "alias": resource.alias,
        "attributes": resource.attributes,
    });
    audit::commit_with_observation(tx, events_enabled, &meta, &details).await?;
    Ok(resource)
}

/// Inserts a resource inside the caller's transaction, with the same
/// validation and tenant lock as [`create_resource_with_audit`], leaving the
/// commit (and its outbox event) to the caller. For domains that create a
/// resource together with rows of their own, such as `crate::files`.
pub(crate) async fn insert_resource_in_tx(
    tx: &mut DbTransaction<'_>,
    req: CreateResource,
) -> Result<Resource, AppError> {
    let id = req.id.unwrap_or_else(Uuid::new_v4);
    let attrs = if req.attributes.is_null() {
        serde_json::json!({})
    } else {
        req.attributes
    };
    reject_parent_group_attribute(&attrs)?;
    let alias = crate::models::alias::validate_alias_opt(req.alias)?;
    crate::tenants::repo::lock_optional_active_tenant(tx, req.tenant_id).await?;
    let (kind, profile_id, profile_version_id) = resolve_resource_create_profile_in_tx(
        tx,
        req.tenant_id,
        Some(&req.kind),
        req.profile_id,
        req.profile_version_id,
        &attrs,
    )
    .await?;
    let new = NewResource {
        id,
        kind: &kind,
        profile_id,
        profile_version_id,
        name: req.name.as_deref(),
        alias: alias.as_deref(),
        tenant_id: req.tenant_id,
        owner_id: req.owner_id,
        attributes: &attrs,
    };
    match tx {
        DbTransaction::Postgres(pg_tx) => postgres::insert(pg_tx, new).await,
        DbTransaction::Sqlite(lite_tx) => sqlite::insert(lite_tx, new).await,
    }
}

/// Locks a live resource for a mutation in the caller's transaction, in the
/// order every resource mutation uses (tenant row, then resource row), and
/// refuses a config-managed one. Returns its tenant.
pub(crate) async fn lock_live_resource_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Option<Uuid>, AppError> {
    let tenant_id = match tx {
        DbTransaction::Postgres(pg_tx) => postgres::live_tenant_id(pg_tx, id).await?,
        DbTransaction::Sqlite(lite_tx) => sqlite::live_tenant_id(lite_tx, id).await?,
    };
    let Some(tenant_id) = tenant_id else {
        return Err(AppError::not_found(format!("resource {id} not found")));
    };
    crate::tenants::repo::lock_optional_active_tenant(tx, tenant_id).await?;
    let locked = match tx {
        DbTransaction::Postgres(pg_tx) => postgres::lock_live_row(pg_tx, id, tenant_id).await?,
        DbTransaction::Sqlite(lite_tx) => sqlite::lock_live_row(lite_tx, id, tenant_id).await?,
    };
    if locked.is_none() {
        return Err(AppError::not_found(format!("resource {id} not found")));
    }
    crate::managed_by::ensure_not_config_managed_in_tx(tx, "resources", id).await?;
    Ok(tenant_id)
}

/// Marks a resource updated (which also advances its revision) when
/// something it owns changed, as a file's bytes do on replacement, and
/// returns the updated row from the same transaction.
pub(crate) async fn touch_and_fetch_resource_in_tx(
    tx: &mut DbTransaction<'_>,
    id: Uuid,
) -> Result<Resource, AppError> {
    match tx {
        DbTransaction::Postgres(pg_tx) => postgres::touch_and_fetch(pg_tx, id).await,
        DbTransaction::Sqlite(lite_tx) => sqlite::touch_and_fetch(lite_tx, id).await,
    }
}

pub async fn create_resource(pool: &Database, req: CreateResource) -> Result<Resource, AppError> {
    create_resource_with_audit(pool, false, None, req).await
}

pub async fn get_resource(pool: &Database, id: Uuid) -> Result<Resource, AppError> {
    match pool {
        Database::Postgres(pg_pool) => postgres::get(pg_pool, id).await,
        Database::Sqlite(db) => sqlite::get(&db.pool, id).await,
    }
}

pub async fn list_resources_by_ids(
    pool: &Database,
    ids: &[Uuid],
) -> Result<Vec<Resource>, AppError> {
    match pool {
        Database::Postgres(pg_pool) => postgres::list_by_ids(pg_pool, ids).await,
        Database::Sqlite(db) => sqlite::list_by_ids(&db.pool, ids).await,
    }
}

pub async fn list_resources(
    pool: &Database,
    params: ListResources,
) -> Result<ResourceList, AppError> {
    match pool {
        Database::Postgres(pg_pool) => postgres::list(pg_pool, &params).await,
        Database::Sqlite(db) => sqlite::list(&db.pool, &params).await,
    }
}

/// Updates a resource's mutable fields and commits its `resource.update`
/// outbox event atomically. Locking order matches every other mutation:
/// read the owning tenant, lock the tenant row, lock the resource row, run
/// the config-managed guard, then write.
pub async fn update_resource_with_audit(
    pool: &Database,
    events_enabled: bool,
    actor_id: Option<Uuid>,
    id: Uuid,
    req: UpdateResource,
    updated_fields: Vec<&'static str>,
) -> Result<Resource, AppError> {
    let replacement_attributes = req.attributes.map(|attrs| {
        if attrs.is_null() {
            serde_json::json!({})
        } else {
            attrs
        }
    });
    if let Some(attrs) = replacement_attributes.as_ref() {
        reject_parent_group_attribute(attrs)?;
    }
    let alias = crate::models::alias::validate_alias_update(req.alias)?;
    let alias_is_set = alias.is_some();
    let alias = alias.flatten();

    let mut tx = pool.begin().await.map_err(db_err)?;
    let tenant_id = match &mut tx {
        DbTransaction::Postgres(pg_tx) => postgres::live_tenant_id(pg_tx, id).await?,
        DbTransaction::Sqlite(lite_tx) => sqlite::live_tenant_id(lite_tx, id).await?,
    };
    let Some(tenant_id) = tenant_id else {
        return Err(AppError::not_found(format!("resource {id} not found")));
    };
    crate::tenants::repo::lock_optional_active_tenant(&mut tx, tenant_id).await?;
    let locked = match &mut tx {
        DbTransaction::Postgres(pg_tx) => postgres::lock_live_row(pg_tx, id, tenant_id).await?,
        DbTransaction::Sqlite(lite_tx) => sqlite::lock_live_row(lite_tx, id, tenant_id).await?,
    };
    let Some(locked) = locked else {
        return Err(AppError::not_found(format!("resource {id} not found")));
    };
    crate::managed_by::ensure_not_config_managed_in_tx(&mut tx, "resources", id).await?;

    let (profile_id, profile_version_id) = resolve_resource_update_profile_in_tx(
        &mut tx,
        ProposedResourceProfile {
            tenant_id,
            current_kind: &locked.kind,
            current_profile_id: locked.profile_id,
            current_profile_version_id: locked.profile_version_id,
            current_attributes: &locked.attributes,
            req_profile_id: req.profile_id,
            req_profile_version_id: req.profile_version_id,
            new_attributes: replacement_attributes.as_ref(),
        },
    )
    .await?;

    let update = ResourceUpdate {
        id,
        name: req.name,
        profile_id,
        profile_version_id,
        attributes: replacement_attributes.as_ref(),
        alias_is_set,
        alias,
    };
    let resource = match &mut tx {
        DbTransaction::Postgres(pg_tx) => postgres::apply_update(pg_tx, update).await?,
        DbTransaction::Sqlite(lite_tx) => sqlite::apply_update(lite_tx, update).await?,
    };

    let event = audit::AuditEvent {
        actor_entity_id: actor_id,
        tenant_id: resource.tenant_id,
        target_kind: Some("resource"),
        target_id: Some(id),
        event: "resource.update",
        outcome: crate::models::enums::AuditOutcome::Allow,
        details: serde_json::json!({ "updated_fields": updated_fields }),
    };
    audit::commit_with_audit(pool, tx, events_enabled, &event).await?;
    Ok(resource)
}

pub async fn update_resource(
    pool: &Database,
    id: Uuid,
    req: UpdateResource,
) -> Result<Resource, AppError> {
    update_resource_with_audit(pool, false, None, id, req, Vec::new()).await
}

/// Soft-deletes a resource and commits its `resource.delete` outbox event
/// atomically.
pub async fn delete_resource_with_audit(
    pool: &Database,
    events_enabled: bool,
    actor_id: Option<Uuid>,
    id: Uuid,
    deleted_by: Option<Uuid>,
) -> Result<(), AppError> {
    let mut tx = pool.begin().await.map_err(db_err)?;
    let tenant_id = match &mut tx {
        DbTransaction::Postgres(pg_tx) => postgres::live_tenant_id(pg_tx, id).await?,
        DbTransaction::Sqlite(lite_tx) => sqlite::live_tenant_id(lite_tx, id).await?,
    };
    let Some(tenant_id) = tenant_id else {
        return Err(AppError::not_found(format!("resource {id} not found")));
    };
    crate::tenants::repo::lock_tenant_rows_in_order(&mut tx, &[tenant_id]).await?;
    crate::managed_by::ensure_not_config_managed_in_tx(&mut tx, "resources", id).await?;
    let live = match &mut tx {
        DbTransaction::Postgres(pg_tx) => postgres::is_live(pg_tx, id).await?,
        DbTransaction::Sqlite(lite_tx) => sqlite::is_live(lite_tx, id).await?,
    };
    if !live {
        return Err(AppError::not_found(format!("resource {id} not found")));
    }
    let rows_affected = match &mut tx {
        DbTransaction::Postgres(pg_tx) => postgres::soft_delete(pg_tx, id, deleted_by).await?,
        DbTransaction::Sqlite(lite_tx) => sqlite::soft_delete(lite_tx, id, deleted_by).await?,
    };
    if rows_affected == 0 {
        return Err(AppError::not_found(format!("resource {id} not found")));
    }

    let event = audit::AuditEvent {
        actor_entity_id: actor_id,
        tenant_id,
        target_kind: Some("resource"),
        target_id: Some(id),
        event: "resource.delete",
        outcome: crate::models::enums::AuditOutcome::Allow,
        details: serde_json::json!({}),
    };
    audit::commit_with_audit(pool, tx, events_enabled, &event).await?;
    Ok(())
}

pub async fn delete_resource(
    pool: &Database,
    id: Uuid,
    deleted_by: Option<Uuid>,
) -> Result<(), AppError> {
    delete_resource_with_audit(pool, false, None, id, deleted_by).await
}

/// Restores a soft-deleted resource and commits its `resource.restore`
/// outbox event atomically. Refuses when the owning tenant is itself
/// soft-deleted (restore the tenant first).
pub async fn restore_resource_with_audit(
    pool: &Database,
    events_enabled: bool,
    actor_id: Option<Uuid>,
    id: Uuid,
    restored_by: Option<Uuid>,
) -> Result<(), AppError> {
    let _ = restored_by;
    let mut tx = pool.begin().await.map_err(db_err)?;

    let expected_tenant_id = match &mut tx {
        DbTransaction::Postgres(pg_tx) => postgres::deleted_tenant_id(pg_tx, id).await?,
        DbTransaction::Sqlite(lite_tx) => sqlite::deleted_tenant_id(lite_tx, id).await?,
    };
    let Some(expected_tenant_id) = expected_tenant_id else {
        return Err(AppError::not_found(format!(
            "no soft-deleted resource {id} to restore"
        )));
    };
    crate::tenants::repo::lock_tenant_rows_in_order(&mut tx, &[expected_tenant_id]).await?;
    crate::managed_by::ensure_not_config_managed_in_tx(&mut tx, "resources", id).await?;

    let tenant_info = match &mut tx {
        DbTransaction::Postgres(pg_tx) => {
            postgres::deleted_tenant_info(pg_tx, id, expected_tenant_id).await?
        }
        DbTransaction::Sqlite(lite_tx) => {
            sqlite::deleted_tenant_info(lite_tx, id, expected_tenant_id).await?
        }
    };
    let (tenant_id, _is_tenant_deleted) = match tenant_info {
        None => {
            return Err(AppError::not_found(format!(
                "no soft-deleted resource {id} to restore"
            )))
        }
        Some((_, true)) => {
            return Err(AppError::conflict(
                "the resource's tenant is soft-deleted; restore the tenant first",
            ))
        }
        Some((t_id, false)) => (t_id, false),
    };

    match &mut tx {
        DbTransaction::Postgres(pg_tx) => postgres::restore_row(pg_tx, id).await?,
        DbTransaction::Sqlite(lite_tx) => sqlite::restore_row(lite_tx, id).await?,
    }

    let event = audit::AuditEvent {
        actor_entity_id: actor_id,
        tenant_id,
        target_kind: Some("resource"),
        target_id: Some(id),
        event: "resource.restore",
        outcome: crate::models::enums::AuditOutcome::Allow,
        details: serde_json::json!({}),
    };
    audit::commit_with_audit(pool, tx, events_enabled, &event).await?;
    Ok(())
}

pub async fn restore_resource(
    pool: &Database,
    id: Uuid,
    restored_by: Option<Uuid>,
) -> Result<(), AppError> {
    restore_resource_with_audit(pool, false, None, id, restored_by).await
}

/// Physically removes an already-soft-deleted resource, bypassing the purge
/// retention window. Irreversible: FK cascades drop its group links, and
/// object-scoped permission blocks referencing it by bare `object_id` (no
/// foreign key) are swept by the shared
/// [`crate::authz::repo::purge_authz_references_for_ids`] cleanup. A soft
/// delete is required first. Returns the purged row's tenant.
pub async fn purge_resource_with_audit(
    pool: &Database,
    events_enabled: bool,
    actor_id: Option<Uuid>,
    id: Uuid,
) -> Result<Option<Uuid>, AppError> {
    let mut tx = pool.begin().await.map_err(db_err)?;

    let expected_tenant_id = match &mut tx {
        DbTransaction::Postgres(pg_tx) => postgres::any_tenant_id(pg_tx, id).await?,
        DbTransaction::Sqlite(lite_tx) => sqlite::any_tenant_id(lite_tx, id).await?,
    };
    let Some(expected_tenant_id) = expected_tenant_id else {
        return Err(AppError::not_found(format!(
            "no soft-deleted resource {id} to purge"
        )));
    };
    crate::tenants::repo::lock_tenant_rows_in_order(&mut tx, &[expected_tenant_id]).await?;
    crate::managed_by::ensure_not_config_managed_in_tx(&mut tx, "resources", id).await?;

    let purged_tenant_id = match &mut tx {
        DbTransaction::Postgres(pg_tx) => postgres::purge_row(pg_tx, id).await?,
        DbTransaction::Sqlite(lite_tx) => sqlite::purge_row(lite_tx, id).await?,
    };
    let tenant_id = purged_tenant_id
        .ok_or_else(|| AppError::not_found(format!("no soft-deleted resource {id} to purge")))?;

    crate::authz::repo::purge_authz_references_for_ids(&mut tx, &[id]).await?;

    let event = audit::AuditEvent {
        actor_entity_id: actor_id,
        tenant_id,
        target_kind: Some("resource"),
        target_id: Some(id),
        event: "resource.purge",
        outcome: crate::models::enums::AuditOutcome::Allow,
        details: serde_json::json!({}),
    };
    audit::commit_with_audit(pool, tx, events_enabled, &event).await?;
    Ok(tenant_id)
}

pub async fn purge_resource(pool: &Database, id: Uuid) -> Result<Option<Uuid>, AppError> {
    purge_resource_with_audit(pool, false, None, id).await
}
