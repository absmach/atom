//! Atom's check API over GraphQL: the resolvers call [`crate::checks`].

use std::collections::BTreeMap;

use async_graphql::{Context, Object, Result, ID};

use crate::{
    checks::{self, CheckRequest, IdsRequest},
    error::AppError,
    state::AppState,
};

use super::{
    auth::{gql_error, require_auth},
    types::{
        parse_id, parse_optional_id, AuthorizedObjectIdList, AuthorizedObjectIdsInput,
        AuthzCheckInput, AuthzExplainResponse, AuthzExplainStep, AuthzResponse,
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
        let request = IdsRequest {
            subject_id: parse_id(input.subject_id, "subjectId")?,
            model: input.model,
            action: input.action,
            tenant_id: parse_optional_id(input.tenant_id, "tenantId")?,
            limit: input.limit.map(i64::from),
            after: parse_optional_id(input.after, "after")?,
        };
        let page = checks::authorized_ids(state, &auth, request)
            .await
            .map_err(gql_error)?;
        Ok(AuthorizedObjectIdList {
            ids: page.ids.into_iter().map(|id| ID(id.to_string())).collect(),
            next_after: page.next_after.map(|id| ID(id.to_string())),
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
        let decision = checks::check(state, &auth, request(input)?)
            .await
            .map_err(gql_error)?;
        Ok(response(decision))
    }

    async fn authz_explain(
        &self,
        ctx: &Context<'_>,
        input: AuthzCheckInput,
    ) -> Result<AuthzExplainResponse> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let explained = checks::explain(state, &auth, request(input)?)
            .await
            .map_err(gql_error)?;
        Ok(AuthzExplainResponse {
            allowed: explained.allowed,
            steps: explained
                .steps
                .into_iter()
                .map(|step| AuthzExplainStep {
                    kind: step.kind,
                    rule: step.rule,
                    holds: step.holds,
                })
                .collect(),
        })
    }

    async fn authz_bulk_check(
        &self,
        ctx: &Context<'_>,
        input: Vec<AuthzCheckInput>,
    ) -> Result<Vec<AuthzResponse>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let requests = input.into_iter().map(request).collect::<Result<_>>()?;
        let decisions = checks::bulk_check(state, &auth, requests)
            .await
            .map_err(gql_error)?;
        Ok(decisions.into_iter().map(response).collect())
    }
}

fn request(input: AuthzCheckInput) -> Result<CheckRequest> {
    Ok(CheckRequest {
        subject_id: parse_id(input.subject_id, "subjectId")?,
        model: input.model,
        id: parse_id(input.id, "id")?,
        action: input.action,
        tenant_id: parse_optional_id(input.tenant_id, "tenantId")?,
        context: input.context.map(context).transpose()?,
    })
}

fn response(decision: checks::Decision) -> AuthzResponse {
    AuthzResponse {
        allowed: decision.allowed,
        reason: decision.reason.into(),
    }
}

/// The request attributes of a check: an object of strings.
fn context(value: serde_json::Value) -> Result<BTreeMap<String, String>> {
    let bad = || {
        gql_error(AppError::bad_request(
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
