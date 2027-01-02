//! Application operations shared by REST, GraphQL and MCP. A configured
//! callout receives the typed request under input, with the app's field
//! names unchanged. Caller identity and token scopes come from Atom.

use crate::operation::callout;
use atom_app::jobs::Taken;
use atom_app::operations::{Call, Fault, Operation};
use atom_app::{
    Asked, GrantError, ListError, ListQuery, Named, NewGrant, RecordRef, Related, Summary, Unmade,
    Write,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    audit, auth::AuthContext, authz::proton, db::DbTransaction, error::AppError, functions, jobs,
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

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ListRequest {
    #[serde(default)]
    pub(crate) tenant_id: Option<Uuid>,
    /// Also count every record the caller may read, filters applied.
    #[serde(default)]
    pub(crate) total: bool,
    /// Also say which of these the caller may do with each record: the names
    /// that [`CheckRequest`] takes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) actions: Option<Vec<String>>,
    /// The same of any record of the answer. The app's GraphQL asks so.
    #[serde(skip_deserializing, skip_serializing_if = "Vec::is_empty")]
    pub(crate) asked: Vec<Asked>,
    #[serde(flatten)]
    pub(crate) query: ListQuery,
}

/// Who asks: the caller, and its token when the token is scoped, so plans
/// apply the token's scopes. A scoped token whose credential is unknown is
/// refused.
pub(crate) fn who(auth: &AuthContext) -> Result<atom_app::Who, AppError> {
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

pub(crate) fn app() -> Result<&'static atom_app::App, AppError> {
    atom_app::atom_project()
        .map_err(|e| AppError::Internal(anyhow::anyhow!("Atom's Proton project: {e}")))
}

pub(crate) fn list_error(e: ListError) -> AppError {
    match e {
        ListError::Plan(_) | ListError::NotAnId(_) => AppError::bad_request(e.to_string()),
        ListError::Member
        | ListError::Set(_)
        | ListError::Taken
        | ListError::KeyUsed
        | ListError::Lost => AppError::Conflict(e.to_string()),
        ListError::Moved(revision) => AppError::Moved {
            message: e.to_string(),
            revision,
        },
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

/// An operation as its callers know it. Where its code is, is not theirs.
fn described(of: &atom_app::operations::Operation) -> Value {
    let mut out =
        json!({ "name": of.name, "model": of.model, "input": of.input, "result": of.result });
    if of.outside.is_some() {
        out["function"] = json!(true);
    }
    out
}

/// `GET /app/models`: the app's models and their fields, for a client that
/// shows any app. It is the app's shape, the same for every caller, and says
/// nothing of any record.
pub async fn models(state: &AppState, auth: &AuthContext) -> Result<Value, AppError> {
    callout(state, auth, "appModels", || json!({})).await?;
    let app = app()?;
    let mut out = json!({
        "tenant_model": app.tenant_model(),
        "items": app.models(),
    });
    if !app.operations().is_empty() {
        out["operations"] = app.operations().iter().map(described).collect();
    }
    Ok(out)
}

/// `POST /app/list`: a page of the records the caller may read.
pub async fn list(
    state: &AppState,
    auth: &AuthContext,
    req: ListRequest,
) -> Result<Value, AppError> {
    let mut page = list_page(state, auth, &req).await?;
    let mut out = json!({ "next": req.query.next(&page.items), "items": page.items });
    if let Some(total) = page.total {
        out["total"] = total.into();
    }
    if req.actions.is_some() {
        let allowed = page.allowed.remove(&req.query.model);
        out["allowed"] = allowed.unwrap_or_default().into();
    }
    Ok(out)
}

/// The page that `req` asks for.
pub(crate) async fn list_page(
    state: &AppState,
    auth: &AuthContext,
    req: &ListRequest,
) -> Result<atom_app::Page, AppError> {
    callout(state, auth, "appList", || json!({"input": req})).await?;
    let tenant = tenant_of(auth, req.tenant_id, Some(&req.query.model))?;
    let mut asked = req.asked.clone();
    if let Some(actions) = &req.actions {
        asked.push(Asked {
            model: req.query.model.clone(),
            actions: actions.clone(),
            under: Vec::new(),
            id: "id".into(),
        });
    }
    let beside = atom_app::Beside {
        total: req.total,
        asked: &asked,
    };
    app()?
        .page(state.pool(), who(auth)?, tenant, &req.query, beside)
        .await
        .map_err(list_error)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SummaryRequest {
    #[serde(default)]
    tenant_id: Option<Uuid>,
    #[serde(flatten)]
    of: Summary,
}

/// `POST /app/summary`: the records the caller may read, in groups and added
/// up.
pub async fn summary(
    state: &AppState,
    auth: &AuthContext,
    req: SummaryRequest,
) -> Result<Value, AppError> {
    callout(state, auth, "appSummary", || json!({"input": &req})).await?;
    let tenant = tenant_of(auth, req.tenant_id, Some(&req.of.model))?;
    let groups = app()?
        .summary(state.pool(), who(auth)?, tenant, &req.of)
        .await
        .map_err(list_error)?;
    Ok(json!({ "items": groups }))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GetRequest {
    #[serde(default)]
    pub(crate) tenant_id: Option<Uuid>,
    pub(crate) model: String,
    pub(crate) id: Uuid,
    /// Reference fields whose records come along.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) joins: Vec<String>,
    /// The fields to return; none for all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) fields: Vec<String>,
    /// Records that belong to it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) related: Vec<Related>,
    /// Sets whose members come along, by id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) sets: Vec<String>,
    /// As in a [`ListRequest`].
    #[serde(skip_deserializing, skip_serializing_if = "Vec::is_empty")]
    pub(crate) asked: Vec<Asked>,
}

/// `POST /app/get`: one record, as a list has it. One the caller may not read
/// is not found, as one that is not there.
pub async fn get(state: &AppState, auth: &AuthContext, req: GetRequest) -> Result<Value, AppError> {
    let found = get_page(state, auth, req).await?.items.pop();
    let record = found.ok_or_else(|| AppError::not_found("no such record"))?;
    Ok(Value::Object(record))
}

/// The page of the one record that `req` asks for: empty without it.
pub(crate) async fn get_page(
    state: &AppState,
    auth: &AuthContext,
    req: GetRequest,
) -> Result<atom_app::Page, AppError> {
    callout(state, auth, "appGet", || json!({"input": &req})).await?;
    let tenant = tenant_of(auth, req.tenant_id, Some(&req.model))?;
    let (db, who) = (state.pool(), who(auth)?);
    let of = ListQuery {
        model: req.model,
        joins: req.joins,
        fields: req.fields,
        related: req.related,
        sets: req.sets,
        ..ListQuery::default()
    };
    app()?
        .get(db, who, tenant, req.id, of, &req.asked)
        .await
        .map_err(list_error)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GrantRequest {
    #[serde(default)]
    tenant_id: Option<Uuid>,
    #[serde(flatten)]
    grant: NewGrant,
}

/// `POST /app/grants`: make a grant.
pub async fn create_grant(
    state: &AppState,
    auth: &AuthContext,
    req: GrantRequest,
) -> Result<Value, AppError> {
    callout(state, auth, "appCreateGrant", || json!({"input": &req})).await?;
    let tenant = tenant_of(auth, req.tenant_id, None)?;
    let result = app()?
        .grant(state.pool(), who(auth)?, tenant, &req.grant)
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
    let id = record(state, auth, tenant, "app.grant", None, details, result).await?;
    Ok(json!({ "id": id }))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GrantsQuery {
    #[serde(default)]
    tenant_id: Option<Uuid>,
    resource_type: String,
    resource_id: Uuid,
}

/// `GET /app/grants?resource_type=…&resource_id=…`: the grants on a record.
pub async fn list_grants(
    state: &AppState,
    auth: &AuthContext,
    q: GrantsQuery,
) -> Result<Value, AppError> {
    callout(state, auth, "appListGrants", || json!({"input": &q})).await?;
    let tenant = tenant_of(auth, q.tenant_id, None)?;
    let r = RecordRef {
        model: q.resource_type,
        id: q.resource_id,
    };
    let items = app()?
        .grants_on(state.pool(), who(auth)?, tenant, &r)
        .await
        .map_err(grant_error)?;
    Ok(json!({ "items": items }))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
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
    state: &AppState,
    auth: &AuthContext,
    q: HoldersQuery,
) -> Result<Value, AppError> {
    callout(state, auth, "appHolders", || json!({"input": &q})).await?;
    let tenant = tenant_of(auth, q.tenant_id, Some(&q.model))?;
    let limit = q.limit.unwrap_or(100).clamp(1, 500);
    let r = RecordRef {
        model: q.model,
        id: q.id,
    };
    let items = app()?
        .holders(
            state.pool(),
            who(auth)?,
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
    Ok(json!({ "items": items, "next": next }))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteAccessRequest {
    pub id: Uuid,
    #[serde(default)]
    pub tenant_id: Option<Uuid>,
}

/// `DELETE /app/grants/{id}`: take a grant back.
pub async fn delete_grant(
    state: &AppState,
    auth: &AuthContext,
    q: DeleteAccessRequest,
) -> Result<(), AppError> {
    callout(state, auth, "appDeleteGrant", || json!({"input": &q})).await?;
    let id = q.id;
    let tenant = tenant_of(auth, q.tenant_id, None)?;
    let result = app()?
        .revoke(state.pool(), who(auth)?, tenant, id)
        .await
        .map(|tx| (id, tx));
    record(
        state,
        auth,
        tenant,
        "app.revoke",
        Some(id),
        json!({}),
        result,
    )
    .await?;
    Ok(())
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RoleRequest {
    #[serde(default)]
    tenant_id: Option<Uuid>,
    name: String,
    templates: Vec<String>,
}

/// `POST /app/roles`: make a custom role of templates.
pub async fn create_role(
    state: &AppState,
    auth: &AuthContext,
    req: RoleRequest,
) -> Result<Value, AppError> {
    callout(state, auth, "appCreateRole", || json!({"input": &req})).await?;
    let tenant = tenant_of(auth, req.tenant_id, None)?;
    let result = app()?
        .create_role(state.pool(), who(auth)?, tenant, &req.name, &req.templates)
        .await;
    let details = json!({ "name": req.name, "templates": req.templates });
    let event = "app.role.create";
    let id = record(state, auth, tenant, event, None, details, result).await?;
    Ok(json!({ "id": id }))
}

/// `DELETE /app/roles/{id}`: remove a custom role and its grants.
pub async fn delete_role(
    state: &AppState,
    auth: &AuthContext,
    q: DeleteAccessRequest,
) -> Result<(), AppError> {
    callout(state, auth, "appDeleteRole", || json!({"input": &q})).await?;
    let id = q.id;
    let tenant = tenant_of(auth, q.tenant_id, None)?;
    let result = app()?
        .delete_role(state.pool(), who(auth)?, tenant, id)
        .await
        .map(|tx| (id, tx));
    record(
        state,
        auth,
        tenant,
        "app.role.delete",
        Some(id),
        json!({}),
        result,
    )
    .await?;
    Ok(())
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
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
    state: &AppState,
    auth: &AuthContext,
    req: CheckRequest,
) -> Result<Value, AppError> {
    callout(state, auth, "appCheck", || json!({"input": &req})).await?;
    let tenant = req.tenant(auth)?;
    let allowed = match app()?
        .check_in_context(
            state.pool(),
            who(auth)?,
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
    Ok(json!({ "allowed": allowed }))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CreateRequest {
    pub(crate) tenant_id: Option<Uuid>,
    pub(crate) model: String,
    pub(crate) values: serde_json::Map<String, Value>,
    /// See [`WriteRequest`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) retry_key: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateRequest {
    pub(crate) tenant_id: Option<Uuid>,
    pub(crate) model: String,
    pub(crate) id: Uuid,
    /// The revision of the record that the caller read, for a model that keeps
    /// one: when someone else wrote it since, nothing is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) expected_revision: Option<i64>,
    pub(crate) values: serde_json::Map<String, Value>,
    /// See [`WriteRequest`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) retry_key: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteRequest {
    pub(crate) tenant_id: Option<Uuid>,
    pub(crate) model: String,
    pub(crate) id: Uuid,
    /// The revision of the record that the caller read, for a model that keeps
    /// one: when someone else wrote it since, nothing is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) expected_revision: Option<i64>,
    /// See [`WriteRequest`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) retry_key: Option<String>,
}

/// `POST /app/create`: create a record where the caller's rules allow it.
pub async fn create(
    state: &AppState,
    auth: &AuthContext,
    req: CreateRequest,
) -> Result<Value, AppError> {
    callout(state, auth, "appCreate", || json!({"input": &req})).await?;
    let write = Write::Create {
        model: req.model,
        values: req.values,
    };
    one(state, auth, req.tenant_id, req.retry_key, write).await
}

/// `POST /app/update`: update a record where the caller's rules allow it.
pub async fn update(
    state: &AppState,
    auth: &AuthContext,
    req: UpdateRequest,
) -> Result<Value, AppError> {
    callout(state, auth, "appUpdate", || json!({"input": &req})).await?;
    let write = Write::Update {
        model: req.model,
        id: Named::Id(req.id),
        expected_revision: req.expected_revision,
        values: req.values,
    };
    one(state, auth, req.tenant_id, req.retry_key, write).await
}

/// `POST /app/delete`: delete a record where the caller's rules allow it.
/// Atom's callers and tenants are deleted by `deleteEntity` and `deleteTenant`.
pub async fn delete(
    state: &AppState,
    auth: &AuthContext,
    req: DeleteRequest,
) -> Result<(), AppError> {
    callout(state, auth, "appDelete", || json!({"input": &req})).await?;
    let write = Write::Delete {
        model: req.model,
        id: Named::Id(req.id),
        expected_revision: req.expected_revision,
    };
    let done = one(state, auth, req.tenant_id, req.retry_key, write).await;
    done.map(drop)
}

/// The job that a server of the app's own does, and that `auth` makes this
/// request for. One that is another's now is a conflict.
async fn job_of(state: &AppState, auth: &AuthContext) -> Result<Option<Taken>, AppError> {
    match &auth.claim {
        Some(claim) => jobs::held(state, auth, claim).await.map(Some),
        None => Ok(None),
    }
}

/// Make `write` alone, a group of one.
async fn one(
    state: &AppState,
    auth: &AuthContext,
    tenant: Option<Uuid>,
    retry_key: Option<String>,
    write: Write,
) -> Result<Value, AppError> {
    let group = atom_app::Group {
        tenant: tenant_of(auth, tenant, Some(write.model()))?,
        retry_key: retry_key.as_deref(),
        job: None,
        writes: &[write],
    };
    let made = make(state, auth, group).await;
    made.map_err(|(_, e)| e).map(|mut items| items.remove(0))
}

/// The answer to a change of record `id`, which was `read` at a revision if
/// its model keeps one: each write counts one.
fn changed(id: Uuid, read: Option<i64>) -> Value {
    match read {
        Some(read) => json!({ "id": id, "revision": read + 1 }),
        None => json!({ "id": id }),
    }
}

fn fields(model: &str, values: &serde_json::Map<String, Value>) -> Value {
    json!({ "model": model, "fields": values.keys().collect::<Vec<_>>() })
}

fn delete_error(e: ListError) -> AppError {
    match e {
        ListError::Database(sqlx::Error::Database(e)) if e.is_foreign_key_violation() => {
            AppError::Conflict("other records still refer to this one".into())
        }
        e => list_error(e),
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WriteRequest {
    #[serde(default)]
    tenant_id: Option<Uuid>,
    /// Made in order. A record that an earlier one created is named as
    /// `{"created": 0}`, by the place of that write.
    writes: Vec<Write>,
    /// The caller's own name for the request. Sent again under it when the
    /// answer was lost, it is answered as before and nothing is made again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retry_key: Option<String>,
}

/// What a write of a group is on its own: its operation, event and details.
fn alone(write: &Write) -> (&'static str, &'static str, Value) {
    match write {
        Write::Create { model, values } => {
            ("appCreate", "app.record.create", fields(model, values))
        }
        Write::Update { model, values, .. } => {
            ("appUpdate", "app.record.update", fields(model, values))
        }
        Write::Delete { model, .. } => {
            ("appDelete", "app.record.delete", json!({ "model": model }))
        }
        Write::Members {
            model,
            field,
            member,
            remove,
            ..
        } => (
            "appMembers",
            "app.record.members",
            json!({ "model": model, "field": field, "member": member, "removed": remove }),
        ),
    }
}

/// `POST /app/write`: several writes, all of them or none, each where the
/// caller's rules allow it after those before it.
pub async fn write(
    state: &AppState,
    auth: &AuthContext,
    req: WriteRequest,
) -> Result<Value, AppError> {
    callout(state, auth, "appWrite", || json!({"input": &req})).await?;
    let (max, writes) = (atom_app::MAX_WRITES, &req.writes);
    if writes.is_empty() || writes.len() > max {
        return Err(AppError::bad_request(format!("send 1 to {max} writes")));
    }
    let mut tenant = req.tenant_id;
    for write in writes {
        tenant = tenant_of(auth, req.tenant_id, Some(write.model()))?;
        // A callout on an operation is asked however the operation is made.
        callout(state, auth, alone(write).0, || {
            let mut input = json!(write);
            if let Some(input) = input.as_object_mut() {
                input.remove("op");
                input.insert("tenant_id".into(), json!(req.tenant_id));
            }
            json!({ "input": input })
        })
        .await?;
    }
    let group = atom_app::Group {
        tenant,
        retry_key: req.retry_key.as_deref(),
        job: None,
        writes,
    };
    match make(state, auth, group).await {
        Ok(items) => Ok(json!({ "items": items })),
        Err((Some(at), e)) => Err(at_write(at, e)),
        Err((None, e)) => Err(e),
    }
}

/// Make the writes of `group`, and answer each. An error that is of one of
/// them comes with its place. Updates, deletes and changes to a set are
/// audited, creates only observed, as Atom's own objects are; each goes out as
/// an event when events are on. The writes are committed here with their
/// events: all last, or none.
async fn make(
    state: &AppState,
    auth: &AuthContext,
    group: atom_app::Group<'_>,
) -> Result<Vec<Value>, (Option<usize>, AppError)> {
    let whole = |e| (None, e);
    let job = job_of(state, auth).await.map_err(whole)?;
    let group = atom_app::Group {
        job: job.as_ref(),
        ..group
    };
    let (tenant, writes) = (group.tenant, group.writes);
    let of = |write: &Write, target_id| {
        let (_, event, mut details) = alone(write);
        if let Some(job) = &job {
            for_job(&mut details, job);
        }
        audit::AuditEvent {
            actor_entity_id: Some(auth.entity_id),
            tenant_id: tenant,
            target_kind: Some("app_record"),
            target_id,
            event,
            outcome: AuditOutcome::Allow,
            details,
        }
    };
    let (app, db) = (app().map_err(whole)?, state.pool());
    let enabled = state.config.events.enabled();
    let who = who(auth).map_err(whole)?;
    let made = app.write(db, who, group).await;
    let atom_app::Written { ids, started, tx } = match made.map_err(|e| whole(list_error(e)))? {
        Ok(made) => made,
        Err(Unmade { at, why: None }) => {
            let id = match &writes[at] {
                Write::Update { id, .. } | Write::Delete { id, .. } | Write::Members { id, .. } => {
                    match id {
                        Named::Id(id) => Some(*id),
                        Named::Created { .. } => None,
                    }
                }
                Write::Create { .. } => None,
            };
            let mut event = of(&writes[at], id);
            event.outcome = AuditOutcome::Deny;
            audit::write(db, enabled, event).await;
            return Err(whole(AppError::Forbidden));
        }
        Err(Unmade { at, why: Some(e) }) => {
            let of = match &writes[at] {
                Write::Delete { .. } => delete_error,
                _ => list_error,
            };
            return Err((Some(at), of(e)));
        }
    };
    // Made before under its key: with its events, then.
    if let Some(tx) = tx {
        let failed = started.failed.iter();
        let events: Vec<_> = writes
            .iter()
            .zip(&ids)
            .map(|(write, id)| (of(write, Some(*id)), !write.is_create()))
            .chain(failed.map(|job| (jobs::failed(job, None), true)))
            .collect();
        let done = audit::commit_all(db, tx, enabled, &events).await;
        done.map_err(whole)?;
        jobs::committed(state, &started);
    }
    let counted = |model: &str| app.schema().models.get(model)?.revision();
    let items: Vec<Value> = writes
        .iter()
        .zip(ids)
        .map(|(write, id)| match write {
            Write::Create { model, .. } => changed(id, counted(model).map(|_| 0)),
            Write::Update {
                expected_revision, ..
            }
            | Write::Members {
                expected_revision, ..
            } => changed(id, *expected_revision),
            Write::Delete { .. } => changed(id, None),
        })
        .collect();
    Ok(items)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExecuteRequest {
    /// One of the app's own: `Item.reserve`.
    pub(crate) operation: String,
    #[serde(default)]
    pub(crate) tenant_id: Option<Uuid>,
    /// The record it is called on.
    pub(crate) id: Uuid,
    #[serde(default)]
    pub(crate) input: serde_json::Map<String, Value>,
    /// See [`WriteRequest`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) retry_key: Option<String>,
}

/// The event of a call of an operation.
pub(crate) const EXECUTE: &str = "app.operation.execute";

/// What stands in the way of running the app's operations as Atom is set up.
/// Their code reads and writes inside a transaction, where no other service
/// can be asked: a callout on such a read or write would be left out.
pub fn unready(state: &AppState) -> Result<(), String> {
    let all = app().map_err(|e| e.to_string())?.operations();
    if all.is_empty() {
        return Ok(());
    }
    const INSIDE: [&str; 6] = [
        "appGet",
        "appList",
        "appCreate",
        "appUpdate",
        "appDelete",
        "appMembers",
    ];
    if let Some(name) = (INSIDE.iter()).find(|n| state.callouts.operation(n).is_some()) {
        return Err(format!(
            "the app's operations do not run with a callout on {name}: put it on appExecute"
        ));
    }
    let needs = all.iter().find(|of| of.requires_events);
    match needs.filter(|_| !state.config.events.enabled()) {
        Some(of) => Err(format!(
            "`{}` requires events: set ATOM_EVENTS_AMQP_URL",
            of.name
        )),
        None => Ok(()),
    }
}

/// What a call is made for, and by.
#[derive(Clone, Copy)]
pub(crate) struct By<'a> {
    /// The job that it is made for.
    pub job: Option<&'a Taken>,
    /// The function or hook whose code makes it.
    pub function: Option<&'a str>,
}

/// `POST /app/execute`: run one of the app's operations or functions on a
/// record, where the caller's rules allow its action. All that the code of an
/// operation writes lasts, or none.
pub async fn execute(
    state: &AppState,
    auth: &AuthContext,
    req: ExecuteRequest,
) -> Result<Value, AppError> {
    let job = job_of(state, auth).await?;
    let by = By {
        job: job.as_ref(),
        function: None,
    };
    execute_for(state, auth, req, by).await
}

/// [`execute`], made by the code of a function, or by a client.
pub(crate) async fn execute_for(
    state: &AppState,
    auth: &AuthContext,
    req: ExecuteRequest,
    by: By<'_>,
) -> Result<Value, AppError> {
    callout(state, auth, "appExecute", || json!({"input": &req})).await?;
    unready(state).map_err(AppError::ServiceUnavailable)?;
    let model = req.operation.split('.').next();
    let call = Call {
        operation: &req.operation,
        tenant: tenant_of(auth, req.tenant_id, model)?,
        target: req.id,
        input: &req.input,
        retry_key: req.retry_key.as_deref(),
        job: by.job,
        ends: false,
        function: by.function,
    };
    let function = |of: &&Operation| of.outside.is_some() && of.name == call.operation;
    if let Some(of) = app()?.operations().iter().find(function) {
        if by.function.is_some() {
            let says = format!("`{}` is a function: run an operation", of.name);
            return Err(AppError::BadRequest(says));
        }
        let done = functions::call(state, auth, of, call).await?;
        let result = done.map_err(|e| functions::told(&of.name, e))?;
        return Ok(json!({ "result": result }));
    }
    let event = executed(auth.entity_id, &call, call.target, EXECUTE);
    match run(state, who(auth)?, call).await? {
        Ok(result) => Ok(json!({ "result": result })),
        Err(e) => {
            if matches!(e, Fault::Forbidden) {
                let details = json!({ "operation": req.operation });
                let event = audit::AuditEvent {
                    outcome: AuditOutcome::Deny,
                    details,
                    ..event
                };
                audit::write(state.pool(), state.config.events.enabled(), event).await;
            }
            Err(fault(&req.operation, e))
        }
    }
}

/// Have the details of an event name the `job` that it came of.
pub(crate) fn for_job(details: &mut Value, job: &Taken) {
    details["job"] = json!(job.name);
    details["started_by"] = json!(job.actor);
}

/// An event of `call`, about record `id`.
pub(crate) fn executed<'a>(
    caller: Uuid,
    call: &Call<'_>,
    id: Uuid,
    event: &'a str,
) -> audit::AuditEvent<'a> {
    audit::AuditEvent {
        actor_entity_id: Some(caller),
        tenant_id: call.tenant,
        target_kind: Some("app_record"),
        target_id: Some(id),
        event,
        outcome: AuditOutcome::Allow,
        details: json!({}),
    }
}

/// Run `call`, of a caller or a job, and commit what it did with its events:
/// what the operation answered, or why nothing of it lasts.
pub(crate) async fn run(
    state: &AppState,
    who: atom_app::Who,
    call: Call<'_>,
) -> Result<Result<Value, Fault>, AppError> {
    let (db, enabled) = (state.pool(), state.config.events.enabled());
    let (caller, operation, job) = (who.caller, call.operation, call.job);
    let function = call.function;
    let of = |id, name, details| audit::AuditEvent {
        details,
        ..executed(caller, &call, id, name)
    };
    let done = match app()?.execute(db, &state.operations, who, &call).await {
        Ok(done) => done,
        Err(e) => return Ok(Err(e)),
    };
    // Ran before under its key: with its events, then.
    if let Some(tx) = done.tx {
        let records: Vec<_> = (done.writes.iter())
            .map(|(write, id)| json!({ "event": alone(write).1, "model": write.model(), "id": id }))
            .collect();
        let mut details = json!({ "operation": operation, "records": records });
        if let Some(job) = job {
            for_job(&mut details, job);
        }
        if let Some(function) = function {
            details["function"] = json!(function);
        }
        let mut events = vec![(of(call.target, EXECUTE, details), true)];
        events.extend(done.writes.iter().map(|(write, id)| {
            let (_, name, mut details) = alone(write);
            details["operation"] = json!(operation);
            (of(*id, name, details), !write.is_create())
        }));
        let failed = done.started.failed.iter();
        events.extend(failed.map(|job| (jobs::failed(job, None), true)));
        audit::commit_all(db, tx, enabled, &events).await?;
        jobs::committed(state, &done.started);
    }
    Ok(Ok(done.result))
}

pub(crate) fn fault(operation: &str, e: Fault) -> AppError {
    match e {
        Fault::Invalid(m) | Fault::Refused(m) => AppError::BadRequest(m),
        Fault::Forbidden => AppError::Forbidden,
        Fault::NotFound | Fault::Unknown(_) => AppError::not_found(e.to_string()),
        Fault::Conflict(m) => AppError::Conflict(m),
        Fault::TimedOut | Fault::Unreachable(_) => AppError::ServiceUnavailable(e.to_string()),
        Fault::App(e) => list_error(e),
        // For the developer, in the log.
        Fault::Broken(_) | Fault::Database => {
            AppError::Internal(anyhow::anyhow!("the operation `{operation}`: {e}"))
        }
    }
}

/// `e`, saying which write of the group it is of.
fn at_write(at: usize, e: AppError) -> AppError {
    let named = |m: String| format!("write {at}: {m}");
    match e {
        AppError::BadRequest(m) => AppError::BadRequest(named(m)),
        AppError::Conflict(m) => AppError::Conflict(named(m)),
        AppError::Moved { message, revision } => AppError::Moved {
            message: named(message),
            revision,
        },
        e => e,
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MemberRequest {
    #[serde(default)]
    pub(crate) tenant_id: Option<Uuid>,
    pub(crate) model: String,
    pub(crate) id: Uuid,
    /// The revision of the record that the caller read, for a model that keeps
    /// one: when someone else wrote it since, nothing is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) expected_revision: Option<i64>,
    /// A set field of the model: `publishers`.
    pub(crate) field: String,
    pub(crate) member: Uuid,
    /// Remove the member, in place of adding it.
    #[serde(default)]
    pub(crate) remove: bool,
    /// See [`WriteRequest`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) retry_key: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MembersQuery {
    #[serde(default)]
    tenant_id: Option<Uuid>,
    model: String,
    id: Uuid,
    /// A set field of the model: `publishers`.
    field: String,
    #[serde(default)]
    after: Option<Uuid>,
    #[serde(default)]
    limit: Option<u32>,
}

/// `GET /app/members?model=…&id=…&field=…`: who is in a set field of a record,
/// a page at a time, for whoever may read the record and the field; `next` is
/// the `after` of the next page. Their ids alone, as a reference has them: what
/// more the caller may read of them, a list tells.
pub async fn list_members(
    state: &AppState,
    auth: &AuthContext,
    q: MembersQuery,
) -> Result<Value, AppError> {
    callout(state, auth, "appListMembers", || json!({"input": &q})).await?;
    let tenant = tenant_of(auth, q.tenant_id, Some(&q.model))?;
    let limit = q.limit.unwrap_or(100).clamp(1, 500);
    let (db, who) = (state.pool(), who(auth)?);
    let ids = app()?
        .members(db, who, tenant, &q.model, q.id, &q.field, q.after, limit)
        .await
        .map_err(list_error)?
        .ok_or(AppError::Forbidden)?;
    let next = ids.last().filter(|_| ids.len() == limit as usize);
    let items: Vec<_> = ids.iter().map(|id| json!({ "id": id })).collect();
    Ok(json!({ "items": items, "next": next }))
}

/// `POST /app/members`: add a member to a set field of a record (connect a
/// device to a channel), or remove it, where the caller's rules allow it.
pub async fn members(
    state: &AppState,
    auth: &AuthContext,
    req: MemberRequest,
) -> Result<Value, AppError> {
    callout(state, auth, "appMembers", || json!({"input": &req})).await?;
    let write = Write::Members {
        model: req.model,
        id: Named::Id(req.id),
        expected_revision: req.expected_revision,
        field: req.field,
        member: Named::Id(req.member),
        remove: req.remove,
    };
    one(state, auth, req.tenant_id, req.retry_key, write).await
}

/// `POST /app/explain`: why the caller may or may not do an action on a
/// record: the tenant guard and each allow and deny, with whether it holds.
/// A caller or tenant that is not active is a step of its own.
pub async fn explain(
    state: &AppState,
    auth: &AuthContext,
    req: CheckRequest,
) -> Result<Value, AppError> {
    callout(state, auth, "appExplain", || json!({"input": &req})).await?;
    let tenant = req.tenant(auth)?;
    let check = proton::Check {
        kind: "check",
        subject: auth.entity_id,
        model: &req.model,
        id: req.id,
        tenant,
        action: &req.action,
    };
    let why = proton::explain(state.pool(), auth, check, req.context).await?;
    Ok(why)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AccessRequest {
    #[serde(default)]
    tenant_id: Option<Uuid>,
    model: String,
    id: Uuid,
    /// Whose access, when it is not the caller's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    subject_id: Option<Uuid>,
}

/// `POST /app/access`: all that the caller may do with a record, and with
/// each of its fields: for a page that offers no more than that. A record it
/// may not read is not found, and the answer says no more than for a record
/// that is not there: the steps of the rules would tell what it holds.
///
/// A server that draws the page asks about the person it draws it for, as
/// `subject_id`: that takes `check_access`, as `/authz/check` does, and is
/// answered without the steps.
pub async fn access(
    state: &AppState,
    auth: &AuthContext,
    req: AccessRequest,
) -> Result<Value, AppError> {
    callout(state, auth, "appAccess", || json!({"input": &req})).await?;
    if let Some(subject) = req.subject_id.filter(|s| *s != auth.entity_id) {
        let tenant = crate::checks::check_tenant(auth, req.tenant_id, &req.model)?;
        crate::authz::access::require_authz_check_access(state.pool(), auth, subject, tenant)
            .await?;
        let access = app()?.access_of(state.pool(), subject, tenant, &req.model, req.id);
        return Ok(json!(access.await.map_err(list_error)?));
    }
    let tenant = tenant_of(auth, req.tenant_id, Some(&req.model))?;
    let app = app()?;
    let caller = who(auth)?;
    let survey = |id| app.access(state.pool(), caller, tenant, &req.model, id);
    let mut access = survey(req.id).await.map_err(list_error)?;
    if !access.readable() {
        // Whether it is there or not, the answer is for a record that is not.
        access = survey(Uuid::new_v4()).await.map_err(list_error)?;
    }
    Ok(json!(access))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_accept_only_their_own_fields() {
        let id = Uuid::new_v4();
        let create = json!({"model":"Item","values":{}});
        let update = json!({"model":"Item","id":id,"values":{}});
        let delete = json!({"model":"Item","id":id});
        assert!(serde_json::from_value::<CreateRequest>(create.clone()).is_ok());
        assert!(serde_json::from_value::<UpdateRequest>(update.clone()).is_ok());
        assert!(serde_json::from_value::<DeleteRequest>(delete.clone()).is_ok());
        assert!(serde_json::from_value::<CreateRequest>(update.clone()).is_err());
        assert!(serde_json::from_value::<CreateRequest>(json!({"model":"Item"})).is_err());
        assert!(serde_json::from_value::<UpdateRequest>(create).is_err());
        assert!(serde_json::from_value::<UpdateRequest>(delete).is_err());
        assert!(serde_json::from_value::<DeleteRequest>(update).is_err());
    }
}
