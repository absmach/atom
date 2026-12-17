//! Atom's check API: may a subject do an action on a record of the app's
//! model? The app's Cedar rules answer, through Proton.

use async_graphql::{Context, Object, Result, ID};
use uuid::Uuid;

use crate::{
    audit,
    auth::AuthContext,
    authz::{access, proton},
    config::AuditPolicyConfig,
    models::enums::AuditOutcome,
    state::AppState,
};

use super::{
    auth::{gql_error, require_auth, require_explain_access},
    types::{
        parse_id, parse_optional_id, AuthorizedObjectIdList, AuthorizedObjectIdsInput,
        AuthzCheckInput, AuthzExplainResponse, AuthzResponse,
    },
};

#[derive(Default)]
pub struct AuthzQuery;

#[Object]
impl AuthzQuery {
    async fn authorized_object_ids(
        &self,
        ctx: &Context<'_>,
        input: AuthorizedObjectIdsInput,
    ) -> Result<AuthorizedObjectIdList> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let subject = parse_id(input.subject_id, "subjectId")?;
        let tenant = parse_optional_id(input.tenant_id, "tenantId")?;
        let after = parse_optional_id(input.after, "after")?;
        access::require_authz_check_access(state.pool(), &auth, subject, tenant)
            .await
            .map_err(gql_error)?;
        let limit = input.limit.unwrap_or(100).clamp(1, 1000) as u32;
        let ids = proton::authorized_ids(
            state.pool(),
            &auth,
            subject,
            tenant,
            &input.model,
            &input.action,
            limit,
            after,
        )
        .await
        .map_err(gql_error)?;
        let next_after = (ids.len() == limit as usize)
            .then(|| ids.last().map(|id| ID(id.to_string())))
            .flatten();
        Ok(AuthorizedObjectIdList {
            ids: ids.into_iter().map(|id| ID(id.to_string())).collect(),
            next_after,
        })
    }
}

#[derive(Default)]
pub struct AuthzMutation;

#[Object]
impl AuthzMutation {
    async fn authz_check(
        &self,
        ctx: &Context<'_>,
        input: AuthzCheckInput,
    ) -> Result<AuthzResponse> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        check(state, &auth, input).await
    }

    async fn authz_explain(
        &self,
        ctx: &Context<'_>,
        input: AuthzCheckInput,
    ) -> Result<AuthzExplainResponse> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        require_explain_access(state.pool(), &auth).await?;
        let request = Request::parse(input)?;
        let context = request.context.clone();
        let explained = proton::explain(state.pool(), &auth, request.check(), context)
            .await
            .map_err(gql_error)?;
        let response = AuthzExplainResponse::from(explained);
        audit_check(
            state,
            auth.entity_id,
            &request,
            response.allowed,
            "authz.explain",
            None,
        )
        .await;
        Ok(response)
    }

    async fn authz_bulk_check(
        &self,
        ctx: &Context<'_>,
        input: Vec<AuthzCheckInput>,
    ) -> Result<Vec<AuthzResponse>> {
        let auth = require_auth(ctx)?;
        if input.len() > 20 {
            return Err(gql_error(crate::error::AppError::bad_request(
                "input must contain at most 20 items",
            )));
        }
        let state = ctx.data::<AppState>()?;
        let mut responses = Vec::with_capacity(input.len());
        for item in input {
            responses.push(check(state, &auth, item).await?);
        }
        Ok(responses)
    }
}

/// One parsed check.
pub(crate) struct Request {
    pub subject: Uuid,
    pub model: String,
    pub id: Uuid,
    pub action: String,
    pub tenant: Option<Uuid>,
    pub context: std::collections::BTreeMap<String, String>,
}

impl Request {
    fn parse(input: AuthzCheckInput) -> Result<Self> {
        Ok(Self {
            subject: parse_id(input.subject_id, "subjectId")?,
            model: input.model,
            id: parse_id(input.id, "id")?,
            action: input.action,
            tenant: parse_optional_id(input.tenant_id, "tenantId")?,
            context: context(input.context)?,
        })
    }

    pub fn check(&self) -> proton::Check<'_> {
        proton::Check {
            kind: "check",
            subject: self.subject,
            model: &self.model,
            id: self.id,
            tenant: self.tenant,
            action: &self.action,
        }
    }
}

async fn check(
    state: &AppState,
    auth: &AuthContext,
    input: AuthzCheckInput,
) -> Result<AuthzResponse> {
    let request = Request::parse(input)?;
    access::require_authz_check_access(state.pool(), auth, request.subject, request.tenant)
        .await
        .map_err(gql_error)?;
    proton::known(&request.model, &request.action).map_err(gql_error)?;
    let allowed =
        proton::allowed_in_context(state.pool(), auth, request.check(), request.context.clone())
            .await
            .map_err(gql_error)?;
    audit_check(
        state,
        auth.entity_id,
        &request,
        allowed,
        "authz.check",
        Some(state.config.audit_policy),
    )
    .await;
    Ok(AuthzResponse {
        allowed,
        reason: reason(allowed).into(),
    })
}

/// The request attributes of a check: an object of strings.
fn context(value: Option<serde_json::Value>) -> Result<std::collections::BTreeMap<String, String>> {
    let Some(value) = value else {
        return Ok(Default::default());
    };
    let bad = || {
        gql_error(crate::error::AppError::bad_request(
            "context must be an object of strings",
        ))
    };
    value
        .as_object()
        .ok_or_else(bad)?
        .iter()
        .map(|(k, v)| Ok((k.clone(), v.as_str().ok_or_else(bad)?.to_string())))
        .collect()
}

/// A decision, in words.
pub(crate) fn reason(allowed: bool) -> &'static str {
    match allowed {
        true => "the app's rules allow it",
        false => "the app's rules allow no such action",
    }
}

/// Audit one check, or explanation: on the hot path, sampled by
/// `audit_policy`, for checks.
async fn audit_check(
    state: &AppState,
    actor: Uuid,
    request: &Request,
    allowed: bool,
    event: &'static str,
    audit_policy: Option<AuditPolicyConfig>,
) {
    let event = audit::AuditEvent {
        actor_entity_id: Some(actor),
        tenant_id: request.tenant,
        target_kind: Some("record"),
        target_id: Some(request.id),
        event,
        outcome: match allowed {
            true => AuditOutcome::Allow,
            false => AuditOutcome::Deny,
        },
        details: serde_json::json!({
            "subject_id": request.subject,
            "model": request.model,
            "id": request.id,
            "action": request.action,
            "reason": reason(allowed),
        }),
    };
    let events = state.config.events.enabled();
    match audit_policy {
        Some(policy) => {
            audit::write_hot_path(
                state.pool(),
                policy,
                events,
                audit::HotPathAuditKind::AuthzCheck,
                event,
            )
            .await
        }
        None => audit::write(state.pool(), events, event).await,
    }
}
