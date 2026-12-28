//! Atom's check API, for every API: may a subject do an action on a record of
//! the app's model? The app's Cedar rules answer, through Proton. Each
//! operation asks its callout first.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    audit,
    auth::AuthContext,
    authz::{access, proton},
    error::AppError,
    models::enums::AuditOutcome,
    operation::{callout, graphql_args},
    state::AppState,
};

/// One check: may `subject_id` do `action` on the record `id` of `model`?
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckRequest {
    pub subject_id: Uuid,
    pub model: String,
    pub id: Uuid,
    pub action: String,
    /// The tenant the request is in; without one, only records outside any
    /// tenant are reached.
    pub tenant_id: Option<Uuid>,
    /// The request attributes the app declares on the action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<BTreeMap<String, String>>,
}

/// The control plane can also address outside-tenant records on models
/// with an optional tenant. A bound caller always uses its home tenant.
pub(crate) fn check_tenant(
    auth: &AuthContext,
    named: Option<Uuid>,
    model: &str,
) -> Result<Option<Uuid>, AppError> {
    if named.is_none() && auth.tenant_id.is_none() {
        let app = atom_app::atom_project()
            .map_err(|e| AppError::Internal(anyhow::anyhow!("Atom app: {e}")))?;
        let schema = app.schema();
        if schema
            .models
            .get(model)
            .is_some_and(|m| schema.may_be_outside(m))
        {
            return Ok(None);
        }
    }
    crate::app::tenant_of(auth, named, Some(model))
}

impl CheckRequest {
    fn check(&self) -> proton::Check<'_> {
        proton::Check {
            kind: "check",
            subject: self.subject_id,
            model: &self.model,
            id: self.id,
            tenant: self.tenant_id,
            action: &self.action,
        }
    }

    fn context(&self) -> BTreeMap<String, String> {
        self.context.clone().unwrap_or_default()
    }
}

/// The answer to a check.
#[derive(Debug, Serialize)]
pub struct Decision {
    pub allowed: bool,
    pub reason: &'static str,
}

/// How the app's rules reached an answer.
#[derive(Debug, Serialize)]
pub struct Explanation {
    pub allowed: bool,
    pub steps: Vec<Step>,
}

/// One step of an explanation.
#[derive(Debug, Serialize)]
pub struct Step {
    /// `guard`, `allow` or `deny`; or `active`, `token`, `caller` when Atom
    /// refuses before asking the rule.
    pub kind: String,
    pub rule: String,
    pub holds: bool,
}

impl From<Value> for Explanation {
    fn from(explained: Value) -> Self {
        let steps = explained["steps"]
            .as_array()
            .map(|steps| {
                steps
                    .iter()
                    .map(|step| Step {
                        kind: step["kind"].as_str().unwrap_or_default().to_string(),
                        rule: step["rule"].as_str().unwrap_or_default().to_string(),
                        holds: step["holds"].as_bool().unwrap_or(false),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            allowed: explained["allowed"].as_bool().unwrap_or(false),
            steps,
        }
    }
}

/// Which records a subject may do an action on.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdsRequest {
    pub subject_id: Uuid,
    pub model: String,
    pub action: String,
    pub tenant_id: Option<Uuid>,
    /// At most this many ids (default 100, at most 1000).
    pub limit: Option<i64>,
    /// The `next_after` of the previous page.
    pub after: Option<Uuid>,
}

/// A page of record ids.
#[derive(Debug, Serialize)]
pub struct IdPage {
    pub ids: Vec<Uuid>,
    /// Pass as `after` for the next page; none when this page is the last.
    pub next_after: Option<Uuid>,
}

/// The most checks one bulk check takes.
pub const BULK_LIMIT: usize = 20;

/// A decision, in words.
pub fn reason(allowed: bool) -> &'static str {
    match allowed {
        true => "the app's rules allow it",
        false => "the app's rules allow no such action",
    }
}

/// The records `request.subject_id` may do `request.action` on.
pub async fn authorized_ids(
    state: &AppState,
    auth: &AuthContext,
    mut request: IdsRequest,
) -> Result<IdPage, AppError> {
    request.tenant_id = check_tenant(auth, request.tenant_id, &request.model)?;
    let args = || json!({ "input": graphql_args(&request) });
    callout(state, auth, "authorizedObjectIds", args).await?;
    let (subject, tenant) = (request.subject_id, request.tenant_id);
    access::require_authz_check_access(state.pool(), auth, subject, tenant).await?;
    let limit = request.limit.unwrap_or(100).clamp(1, 1000) as u32;
    let ids = proton::authorized_ids(
        state.pool(),
        auth,
        subject,
        tenant,
        &request.model,
        &request.action,
        limit,
        request.after,
    )
    .await?;
    let next_after = (ids.len() == limit as usize)
        .then(|| ids.last().copied())
        .flatten();
    Ok(IdPage { ids, next_after })
}

/// Answer one check.
pub async fn check(
    state: &AppState,
    auth: &AuthContext,
    mut request: CheckRequest,
) -> Result<Decision, AppError> {
    request.tenant_id = check_tenant(auth, request.tenant_id, &request.model)?;
    let args = || json!({ "input": graphql_args(&request) });
    callout(state, auth, "authzCheck", args).await?;
    decide(state, auth, &request, "api").await
}

/// Answer at most [`BULK_LIMIT`] checks, in order and all about one moment.
/// One the caller may not ask fails them all, before any is answered.
pub async fn bulk_check(
    state: &AppState,
    auth: &AuthContext,
    mut requests: Vec<CheckRequest>,
) -> Result<Vec<Decision>, AppError> {
    if requests.len() > BULK_LIMIT {
        return Err(AppError::bad_request(format!(
            "input must contain at most {BULK_LIMIT} items"
        )));
    }
    for request in &mut requests {
        request.tenant_id = check_tenant(auth, request.tenant_id, &request.model)?;
    }
    let args = || {
        let input: Vec<_> = requests.iter().map(graphql_args).collect();
        json!({ "input": input })
    };
    callout(state, auth, "authzBulkCheck", args).await?;
    // Whether the caller may ask depends on the subject and the tenant alone.
    let mut asked = HashSet::new();
    for request in &requests {
        let (subject, tenant) = (request.subject_id, request.tenant_id);
        if asked.insert((subject, tenant)) {
            access::require_authz_check_access(state.pool(), auth, subject, tenant).await?;
        }
        proton::askable(&request.model, &request.action, &request.context())?;
    }
    let checks = requests.iter().map(|r| (r.check(), r.context())).collect();
    let answers = proton::allowed_each(state.pool(), auth, checks).await?;
    let mut decisions = Vec::with_capacity(requests.len());
    for (request, allowed) in requests.iter().zip(answers) {
        decisions.push(decided(state, auth, request, allowed, "api").await);
    }
    Ok(decisions)
}

/// How the app's rules answer one check.
pub async fn explain(
    state: &AppState,
    auth: &AuthContext,
    mut request: CheckRequest,
) -> Result<Explanation, AppError> {
    request.tenant_id = check_tenant(auth, request.tenant_id, &request.model)?;
    let args = || json!({ "input": graphql_args(&request) });
    callout(state, auth, "authzExplain", args).await?;
    crate::auth::require_explain_access(state.pool(), auth).await?;
    let explained = proton::explain(state.pool(), auth, request.check(), request.context()).await?;
    let explanation = Explanation::from(explained);
    let record = record(auth, &request, explanation.allowed, "authz.explain", "api");
    audit::write(state.pool(), state.config.events.enabled(), record).await;
    Ok(explanation)
}

/// Answer one check the caller may ask, and audit it on the hot path: after
/// its callout, whichever API asked (`transport`).
pub async fn decide(
    state: &AppState,
    auth: &AuthContext,
    request: &CheckRequest,
    transport: &str,
) -> Result<Decision, AppError> {
    let (subject, tenant) = (request.subject_id, request.tenant_id);
    access::require_authz_check_access(state.pool(), auth, subject, tenant).await?;
    let context = request.context();
    proton::askable(&request.model, &request.action, &context)?;
    let allowed = proton::allowed_in_context(state.pool(), auth, request.check(), context).await?;
    Ok(decided(state, auth, request, allowed, transport).await)
}

/// The answer to a check, audited.
async fn decided(
    state: &AppState,
    auth: &AuthContext,
    request: &CheckRequest,
    allowed: bool,
    transport: &str,
) -> Decision {
    audit::write_hot_path(
        state.pool(),
        state.config.audit_policy,
        state.config.events.enabled(),
        audit::HotPathAuditKind::AuthzCheck,
        record(auth, request, allowed, "authz.check", transport),
    )
    .await;
    Decision {
        allowed,
        reason: reason(allowed),
    }
}

fn record(
    auth: &AuthContext,
    request: &CheckRequest,
    allowed: bool,
    event: &'static str,
    transport: &str,
) -> audit::AuditEvent<'static> {
    audit::AuditEvent {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: request.tenant_id,
        target_kind: Some("record"),
        target_id: Some(request.id),
        event,
        outcome: match allowed {
            true => AuditOutcome::Allow,
            false => AuditOutcome::Deny,
        },
        details: json!({
            "subject_id": request.subject_id,
            "model": request.model,
            "id": request.id,
            "action": request.action,
            "reason": reason(allowed),
            "transport": transport,
        }),
    }
}
