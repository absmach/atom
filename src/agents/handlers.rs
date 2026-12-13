use super::{contract::*, knowledge, workflow};
use crate::{
    auth::AuthContext,
    error::AppError,
    models::enums::{EntityKind, EntityStatus},
    request_id::RequestId,
    state::AppState,
};
use axum::{
    extract::{DefaultBodyLimit, Path, Query, Request, State},
    http::{header, HeaderMap, HeaderValue},
    middleware::{self, Next},
    response::Response,
    routing::{get, post, put},
    Extension, Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/agents/definitions", get(list).post(create))
        .route("/v1/agents/definitions/:id", put(update))
        .route("/v1/agents/definitions/:id/runs", get(history).post(start))
        .route("/v1/agents/runs/:id/:decision", post(decide))
        .route("/v1/agents/runner/claim", post(claim))
        .route("/v1/agents/runner/submit", post(submit))
        .route("/v1/agents/runner/fail", post(fail))
        .layer(DefaultBodyLimit::max(16 * 1024))
        .layer(middleware::from_fn(private_response))
}

async fn private_response(req: Request, next: Next) -> Response {
    let start = std::time::Instant::now();
    let mut res = next.run(req).await;
    crate::metrics::agent_request(start.elapsed(), res.status().as_u16());
    res.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    res
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Workspace {
    tenant_id: Option<Uuid>,
}

async fn owner(s: &AppState, a: &AuthContext, w: Workspace) -> Result<Scope, AppError> {
    a.require_session()?;
    if a.credential_id.is_some()
        || (a.tenant_id.is_some() && w.tenant_id.is_some() && a.tenant_id != w.tenant_id)
    {
        return Err(AppError::Forbidden);
    }
    let scope = Scope {
        owner_id: a.entity_id,
        tenant_id: a
            .tenant_id
            .or(w.tenant_id)
            .ok_or_else(|| AppError::bad_request("select a tenant"))?,
    };
    knowledge::authorize_owner(s, &scope).await?;
    Ok(scope)
}

// No system credential, interactive token or general-purpose service grant
// may double as a runner. Only this configured credential can lease work.
async fn service(s: &AppState, headers: &HeaderMap) -> Result<Uuid, AppError> {
    let a = crate::auth::authenticate_runner(s, headers).await?;
    let id = a.credential_id.ok_or(AppError::Forbidden)?;
    if Some(id) != s.config.agents.credential_id || a.session_id.is_some() || a.tenant_id.is_some()
    {
        return Err(AppError::Forbidden);
    }
    let entity = crate::identity::repo::get_entity(&s.db, a.entity_id).await?;
    if entity.kind != EntityKind::Service
        || entity.status != EntityStatus::Active
        || entity.tenant_id.is_some()
        || !crate::authz::repo::effective_grants_for_subject(&s.db, a.entity_id)
            .await?
            .is_empty()
    {
        return Err(AppError::Forbidden);
    }
    Ok(id)
}

async fn create(
    State(s): State<AppState>,
    a: AuthContext,
    Query(w): Query<Workspace>,
    Json(input): Json<Input>,
) -> Result<Json<Definition>, AppError> {
    let scope = owner(&s, &a, w).await?;
    workflow::save(&s, &scope, None, input).await.map(Json)
}
async fn update(
    State(s): State<AppState>,
    a: AuthContext,
    Query(w): Query<Workspace>,
    Path(id): Path<Uuid>,
    Json(input): Json<Input>,
) -> Result<Json<Definition>, AppError> {
    let scope = owner(&s, &a, w).await?;
    workflow::save(&s, &scope, Some(id), input).await.map(Json)
}
async fn list(
    State(s): State<AppState>,
    a: AuthContext,
    Query(w): Query<Workspace>,
) -> Result<Json<Vec<Definition>>, AppError> {
    let scope = owner(&s, &a, w).await?;
    workflow::list(&s, &scope).await.map(Json)
}
async fn start(
    State(s): State<AppState>,
    a: AuthContext,
    Query(w): Query<Workspace>,
    Path(id): Path<Uuid>,
    Extension(request): Extension<RequestId>,
) -> Result<Json<Run>, AppError> {
    let scope = owner(&s, &a, w).await?;
    let run = workflow::start(&s, &scope, id, request.as_str()).await?;
    tracing::info!(run_id=%run.id,"digest requested");
    Ok(Json(run))
}
async fn history(
    State(s): State<AppState>,
    a: AuthContext,
    Query(w): Query<Workspace>,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<Run>>, AppError> {
    let scope = owner(&s, &a, w).await?;
    workflow::history(&s, &scope, id).await.map(Json)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    #[serde(default)]
    digest: String,
}

async fn decide(
    State(s): State<AppState>,
    a: AuthContext,
    Query(w): Query<Workspace>,
    Path((id, decision)): Path<(Uuid, String)>,
    Json(input): Json<Decision>,
) -> Result<Json<Value>, AppError> {
    let scope = owner(&s, &a, w).await?;
    match decision.as_str() {
        "cancel" if input.digest.is_empty() => (),
        "approve" | "reject" if !input.digest.is_empty() => (),
        _ => {
            return Err(AppError::bad_request(
                "invalid decision or missing preview digest",
            ))
        }
    }
    workflow::decide(&s, &scope, id, &decision, &input.digest).await?;
    tracing::info!(run_id=%id, decision,"digest decision");
    Ok(Json(json!({"ok":true})))
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Claim {
    Verify { verify_run_id: Uuid },
    Next {},
}

async fn claim(
    State(s): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Claim>,
) -> Result<Json<Value>, AppError> {
    let id = service(&s, &headers).await?;
    let work: Option<Work> = match input {
        Claim::Next {} => workflow::claim(&s, id).await?,
        Claim::Verify { verify_run_id } => workflow::claim_first(&s, id, verify_run_id).await?,
    };
    Ok(Json(json!({"work":work})))
}
async fn submit(
    State(s): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Submit>,
) -> Result<Json<Value>, AppError> {
    let id = service(&s, &headers).await?;
    workflow::submit(&s, id, input).await?;
    Ok(Json(json!({"ok":true})))
}
async fn fail(
    State(s): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Fail>,
) -> Result<Json<Value>, AppError> {
    let id = service(&s, &headers).await?;
    workflow::fail(&s, id, input).await?;
    Ok(Json(json!({"ok":true})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_verification_claim_never_falls_back_to_queue() {
        assert!(matches!(
            serde_json::from_value::<Claim>(json!({})),
            Ok(Claim::Next {})
        ));
        let id = Uuid::new_v4();
        assert!(
            matches!(serde_json::from_value::<Claim>(json!({"verify_run_id":id})), Ok(Claim::Verify { verify_run_id }) if verify_run_id == id)
        );
        for value in [
            json!({"verify_run_id":null}),
            json!({"verify_run_id":"invalid"}),
            json!({"run_id":id}),
            json!({"verify_run_id":id,"extra":true}),
        ] {
            assert!(serde_json::from_value::<Claim>(value).is_err());
        }
    }
}
