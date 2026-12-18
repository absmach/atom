//! Apps on Atom: the models of the Proton app Atom runs,
//! read as the caller may read them.
//!
//! `POST /app/list` takes Proton's list query (`model`, `filters`, `sort`,
//! `joins`, `limit`, `after`) and an optional `tenant_id` (the token's tenant
//! when left out), and returns the records the caller may read, with the
//! fields they may not read as null.
//!
//! `/app/grants` and `/app/roles` manage the access the app's admins give at
//! runtime: grants of its `@grant` templates, and custom roles that bundle
//! them. Who manages access to a record is the app's `manage_access` action on
//! it, which no scoped token does; custom roles are managed on the tenant
//! record.
//!
//! A scoped access token does here only what its ceiling names: an
//! `object_type` limit of `app:<Model>` (object kind `app`) for one model, a
//! `platform` or `tenant` limit for every model, in its tenant if it names
//! one, and an `object` limit the one record of that id. Its `write` is an
//! update. A limit on Atom's own objects allows nothing here.

use atom_app::{GrantError, ListError, ListQuery, NewGrant, RecordRef};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    audit, auth::AuthContext, authz::proton, db::DbTransaction, error::AppError,
    models::enums::AuditOutcome, state::AppState,
};

/// Commit a change to who may do what with its event, and audit it; a refusal
/// is audited too. Returns the id of what changed.
async fn record(
    state: &AppState,
    auth: &AuthContext,
    tenant: Option<Uuid>,
    event: &str,
    target_id: Option<Uuid>,
    details: Value,
    result: Result<(Uuid, DbTransaction<'static>), GrantError>,
) -> Result<Uuid, AppError> {
    let (db, enabled) = (state.pool(), state.config.events.enabled());
    let mut event = audit::AuditEvent {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: tenant,
        target_kind: Some("app_access"),
        target_id,
        event,
        outcome: AuditOutcome::Allow,
        details,
    };
    match result {
        Ok((id, tx)) => {
            event.target_id = Some(id);
            audit::commit_with_audit(db, tx, enabled, &event).await?;
            Ok(id)
        }
        Err(e) => {
            if matches!(e, GrantError::Forbidden) {
                event.outcome = AuditOutcome::Deny;
                audit::write(db, enabled, event).await;
            }
            Err(grant_error(e))
        }
    }
}

#[derive(Deserialize)]
pub struct ListRequest {
    #[serde(default)]
    tenant_id: Option<Uuid>,
    /// Also count every record the caller may read, filters applied.
    #[serde(default)]
    total: bool,
    #[serde(flatten)]
    query: ListQuery,
}

/// Who asks: the caller, and its token when the token is scoped, so plans
/// apply the token's scopes. A scoped token whose credential is unknown is
/// refused.
fn who(auth: &AuthContext) -> Result<atom_app::Who, AppError> {
    let token = match (auth.scoped, auth.credential_id) {
        (false, _) => None,
        (true, Some(c)) => Some(c),
        (true, None) => return Err(AppError::Forbidden),
    };
    Ok(atom_app::Who {
        caller: auth.entity_id,
        token,
    })
}

/// The tenant an operation runs in: the one the request names, or the
/// caller's own when it belongs to one. A caller that belongs to a tenant acts
/// in it alone, and a request about a model kept per tenant (all of them, for
/// an operation that names no model) must say which. An app with no tenant
/// asks for none.
pub(crate) fn tenant_of(
    auth: &AuthContext,
    named: Option<Uuid>,
    model: Option<&str>,
) -> Result<Option<Uuid>, AppError> {
    if let (Some(own), Some(named)) = (auth.tenant_id, named) {
        if own != named {
            return Err(AppError::Forbidden);
        }
    }
    let tenant = named.or(auth.tenant_id);
    if tenant.is_none() && app()?.per_tenant(model) {
        return Err(AppError::bad_request(
            "this is kept per tenant: name the tenant (tenant_id)",
        ));
    }
    Ok(tenant)
}

fn app() -> Result<&'static atom_app::App, AppError> {
    atom_app::atom_project()
        .map_err(|e| AppError::Internal(anyhow::anyhow!("Atom's Proton project: {e}")))
}

fn list_error(e: ListError) -> AppError {
    match e {
        ListError::Plan(_) | ListError::NotAnId(_) => AppError::bad_request(e.to_string()),
        ListError::UnknownCaller => AppError::unauthorized(e.to_string()),
        ListError::Inactive | ListError::Outsider => AppError::Forbidden,
        ListError::Database(e) => AppError::Database(e),
    }
}

fn grant_error(e: GrantError) -> AppError {
    match e {
        GrantError::Forbidden => AppError::Forbidden,
        GrantError::NotFound => AppError::not_found(e.to_string()),
        GrantError::List(e) => list_error(e),
        GrantError::Database(e) => AppError::Database(e),
        GrantError::NoGrants | GrantError::Invalid(_) | GrantError::NoTenant => {
            AppError::bad_request(e.to_string())
        }
    }
}

/// `GET /app/models`: the app's models and their fields, for a client that
/// shows any app. It is the app's shape, the same for every caller, and says
/// nothing of any record.
pub async fn models(_auth: AuthContext) -> Result<Json<Value>, AppError> {
    let app = app()?;
    Ok(Json(json!({
        "tenant_model": app.tenant_model(),
        "items": app.models(),
    })))
}

pub async fn list(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<ListRequest>,
) -> Result<Json<Value>, AppError> {
    let app = app()?;
    let tenant = tenant_of(&auth, req.tenant_id, Some(&req.query.model))?;
    let items = app
        .list(state.pool(), who(&auth)?, tenant, &req.query)
        .await
        .map_err(list_error)?;
    if !req.total {
        return Ok(Json(json!({ "items": items })));
    }
    let total = app
        .count(state.pool(), who(&auth)?, tenant, &req.query)
        .await
        .map_err(list_error)?;
    Ok(Json(json!({ "items": items, "total": total })))
}

#[derive(Deserialize)]
pub struct GrantRequest {
    #[serde(default)]
    tenant_id: Option<Uuid>,
    #[serde(flatten)]
    grant: NewGrant,
}

/// `POST /app/grants`: make a grant.
pub async fn create_grant(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<GrantRequest>,
) -> Result<(StatusCode, Json<Value>), AppError> {
    let tenant = tenant_of(&auth, req.tenant_id, None)?;
    let result = app()?
        .grant(state.pool(), who(&auth)?, tenant, &req.grant)
        .await;
    let g = &req.grant;
    let details = json!({
        "template": g.template,
        "role_id": g.role_id,
        "principal": g.principal.as_ref().map(|p| json!({ "type": p.model, "id": p.id })),
        "group": g.group.as_ref().map(|p| json!({ "type": p.model, "id": p.id })),
        "resource": { "type": g.resource.model, "id": g.resource.id },
        "expires_at": g.expires_at,
    });
    let id = record(&state, &auth, tenant, "app.grant", None, details, result).await?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

#[derive(Deserialize)]
pub struct GrantsQuery {
    #[serde(default)]
    tenant_id: Option<Uuid>,
    resource_type: String,
    resource_id: Uuid,
}

/// `GET /app/grants?resource_type=…&resource_id=…`: the grants on a record.
pub async fn list_grants(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(q): Query<GrantsQuery>,
) -> Result<Json<Value>, AppError> {
    let tenant = tenant_of(&auth, q.tenant_id, None)?;
    let r = RecordRef {
        model: q.resource_type,
        id: q.resource_id,
    };
    let items = app()?
        .grants_on(state.pool(), who(&auth)?, tenant, &r)
        .await
        .map_err(grant_error)?;
    Ok(Json(json!({ "items": items })))
}

#[derive(Deserialize)]
pub struct HoldersQuery {
    #[serde(default)]
    tenant_id: Option<Uuid>,
    model: String,
    id: Uuid,
    action: String,
    #[serde(default)]
    after: Option<Uuid>,
    #[serde(default)]
    limit: Option<u32>,
}

/// `GET /app/holders?model=…&id=…&action=…`: who may do the action on the
/// record, a page at a time; `next` is the `after` of the next page.
pub async fn holders(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(q): Query<HoldersQuery>,
) -> Result<Json<Value>, AppError> {
    let tenant = tenant_of(&auth, q.tenant_id, Some(&q.model))?;
    let limit = q.limit.unwrap_or(100).clamp(1, 500);
    let r = RecordRef {
        model: q.model,
        id: q.id,
    };
    let items = app()?
        .holders(
            state.pool(),
            who(&auth)?,
            tenant,
            &r,
            &q.action,
            q.after,
            limit,
        )
        .await
        .map_err(grant_error)?;
    let next = (items.len() == limit as usize)
        .then(|| items.last().map(|i| i["id"].clone()))
        .flatten();
    Ok(Json(json!({ "items": items, "next": next })))
}

#[derive(Deserialize)]
pub struct TenantQuery {
    #[serde(default)]
    tenant_id: Option<Uuid>,
}

/// `DELETE /app/grants/{id}`: take a grant back.
pub async fn delete_grant(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
    Query(q): Query<TenantQuery>,
) -> Result<StatusCode, AppError> {
    let tenant = tenant_of(&auth, q.tenant_id, None)?;
    let result = app()?
        .revoke(state.pool(), who(&auth)?, tenant, id)
        .await
        .map(|tx| (id, tx));
    record(
        &state,
        &auth,
        tenant,
        "app.revoke",
        Some(id),
        json!({}),
        result,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct RoleRequest {
    #[serde(default)]
    tenant_id: Option<Uuid>,
    name: String,
    templates: Vec<String>,
}

/// `POST /app/roles`: make a custom role of templates.
pub async fn create_role(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<RoleRequest>,
) -> Result<(StatusCode, Json<Value>), AppError> {
    let tenant = tenant_of(&auth, req.tenant_id, None)?;
    let result = app()?
        .create_role(state.pool(), who(&auth)?, tenant, &req.name, &req.templates)
        .await;
    let details = json!({ "name": req.name, "templates": req.templates });
    let event = "app.role.create";
    let id = record(&state, &auth, tenant, event, None, details, result).await?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

/// `DELETE /app/roles/{id}`: remove a custom role and its grants.
pub async fn delete_role(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
    Query(q): Query<TenantQuery>,
) -> Result<StatusCode, AppError> {
    let tenant = tenant_of(&auth, q.tenant_id, None)?;
    let result = app()?
        .delete_role(state.pool(), who(&auth)?, tenant, id)
        .await
        .map(|tx| (id, tx));
    record(
        &state,
        &auth,
        tenant,
        "app.role.delete",
        Some(id),
        json!({}),
        result,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct CheckRequest {
    #[serde(default)]
    tenant_id: Option<Uuid>,
    model: String,
    id: Uuid,
    /// `read`, `update.name`, or one of the app's own actions (`publish`).
    action: String,
    /// The request attributes the app declares on the action: a broker
    /// topic's `subtopic`.
    #[serde(default)]
    context: std::collections::BTreeMap<String, String>,
}

impl CheckRequest {
    // An identity may ask about itself outside any workspace. The normal
    // policy and token ceiling still decide whether it may read the field.
    fn tenant(&self, auth: &AuthContext) -> Result<Option<Uuid>, AppError> {
        if self.id == auth.entity_id && (self.action == "read" || self.action.starts_with("read."))
        {
            return crate::checks::check_tenant(auth, self.tenant_id, &self.model);
        }
        tenant_of(auth, self.tenant_id, Some(&self.model))
    }
}

/// `POST /app/check`: whether the caller may do an action on a record. In a
/// tenant that is not active, nothing.
pub async fn check(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<CheckRequest>,
) -> Result<Json<Value>, AppError> {
    let tenant = req.tenant(&auth)?;
    let allowed = match app()?
        .check_in_context(
            state.pool(),
            who(&auth)?,
            tenant,
            &req.model,
            req.id,
            &req.action,
            req.context,
        )
        .await
    {
        Err(ListError::Inactive) => false,
        answer => answer.map_err(list_error)?,
    };
    Ok(Json(json!({ "allowed": allowed })))
}

#[derive(Deserialize)]
pub struct WriteRequest {
    #[serde(default)]
    tenant_id: Option<Uuid>,
    model: String,
    /// The record to update or delete; none to create one.
    #[serde(default)]
    id: Option<Uuid>,
    #[serde(default)]
    values: serde_json::Map<String, Value>,
}

/// `POST /app/create`: create a record where the caller's rules allow it.
pub async fn create(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<WriteRequest>,
) -> Result<(StatusCode, Json<Value>), AppError> {
    let tenant = tenant_of(&auth, req.tenant_id, Some(&req.model))?;
    let values = atom_app::write_values(&req.values).map_err(list_error)?;
    let (id, tx) = app()?
        .create(state.pool(), who(&auth)?, tenant, &req.model, &values)
        .await
        .map_err(list_error)?
        .unzip();
    let event = "app.record.create";
    wrote(&state, &auth, tenant, event, id, fields(&req), tx).await?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

/// A write of an app record, made or refused. Updates, deletes and changes
/// to a set are audited, creates only observed, as Atom's own objects are;
/// each goes out as an event when events are on. A write is committed here,
/// with its event: both last, or neither. One that was refused has no
/// transaction, and is forbidden.
async fn wrote(
    state: &AppState,
    auth: &AuthContext,
    tenant: Option<Uuid>,
    event: &str,
    target_id: Option<Uuid>,
    details: Value,
    tx: Option<DbTransaction<'static>>,
) -> Result<(), AppError> {
    let (db, enabled) = (state.pool(), state.config.events.enabled());
    let (actor_entity_id, target_kind) = (Some(auth.entity_id), "app_record");
    let mut audited = audit::AuditEvent {
        actor_entity_id,
        tenant_id: tenant,
        target_kind: Some(target_kind),
        target_id,
        event,
        outcome: AuditOutcome::Allow,
        details,
    };
    match tx {
        Some(tx) if event == "app.record.create" => {
            let meta = audit::AuditMeta {
                actor_entity_id,
                tenant_id: tenant,
                target_kind,
                target_id,
                event,
            };
            audit::commit_with_observation(tx, enabled, &meta, &audited.details).await
        }
        Some(tx) => audit::commit_with_audit(db, tx, enabled, &audited).await,
        None => {
            audited.outcome = AuditOutcome::Deny;
            audit::write(db, enabled, audited).await;
            Err(AppError::Forbidden)
        }
    }
}

fn fields(req: &WriteRequest) -> Value {
    json!({ "model": req.model, "fields": req.values.keys().collect::<Vec<_>>() })
}

fn target_id(req: &WriteRequest) -> Result<Uuid, AppError> {
    req.id
        .ok_or_else(|| AppError::bad_request("name the record: id"))
}

/// `POST /app/update`: update a record where the caller's rules allow it.
pub async fn update(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<WriteRequest>,
) -> Result<Json<Value>, AppError> {
    let tenant = tenant_of(&auth, req.tenant_id, Some(&req.model))?;
    let id = target_id(&req)?;
    let values = atom_app::write_values(&req.values).map_err(list_error)?;
    let written = app()?
        .update(state.pool(), who(&auth)?, tenant, &req.model, id, &values)
        .await
        .map_err(list_error)?;
    let event = "app.record.update";
    wrote(
        &state,
        &auth,
        tenant,
        event,
        Some(id),
        fields(&req),
        written,
    )
    .await?;
    Ok(Json(json!({ "id": id })))
}

/// `POST /app/delete`: delete a record where the caller's rules allow it.
/// Atom's callers and tenants are deleted by `deleteEntity` and `deleteTenant`.
pub async fn delete(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<WriteRequest>,
) -> Result<StatusCode, AppError> {
    let tenant = tenant_of(&auth, req.tenant_id, Some(&req.model))?;
    let id = target_id(&req)?;
    let written = app()?
        .delete(state.pool(), who(&auth)?, tenant, &req.model, id)
        .await
        .map_err(list_error)?;
    let details = json!({ "model": req.model });
    wrote(
        &state,
        &auth,
        tenant,
        "app.record.delete",
        Some(id),
        details,
        written,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct MemberRequest {
    #[serde(default)]
    tenant_id: Option<Uuid>,
    model: String,
    id: Uuid,
    /// A set field of the model: `publishers`.
    field: String,
    member: Uuid,
    /// Remove the member, in place of adding it.
    #[serde(default)]
    remove: bool,
}

/// `POST /app/members`: add a member to a set field of a record (connect a
/// device to a channel), or remove it, where the caller's rules allow it.
pub async fn members(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<MemberRequest>,
) -> Result<StatusCode, AppError> {
    let tenant = tenant_of(&auth, req.tenant_id, Some(&req.model))?;
    let written = app()?
        .member(
            state.pool(),
            who(&auth)?,
            tenant,
            &req.model,
            req.id,
            &req.field,
            req.member,
            !req.remove,
        )
        .await
        .map_err(list_error)?;
    let details = json!({ "model": req.model, "field": req.field, "member": req.member, "removed": req.remove });
    wrote(
        &state,
        &auth,
        tenant,
        "app.record.members",
        Some(req.id),
        details,
        written,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /app/explain`: why the caller may or may not do an action on a
/// record: the tenant guard and each allow and deny, with whether it holds.
/// A caller or tenant that is not active is a step of its own.
pub async fn explain(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<CheckRequest>,
) -> Result<Json<Value>, AppError> {
    let tenant = req.tenant(&auth)?;
    let check = proton::Check {
        kind: "check",
        subject: auth.entity_id,
        model: &req.model,
        id: req.id,
        tenant,
        action: &req.action,
    };
    let why = proton::explain(state.pool(), &auth, check, req.context).await?;
    Ok(Json(why))
}
