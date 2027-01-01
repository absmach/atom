//! HTTP extraction and response codes for the shared app operations.
use super::{Json, Path, Query};
use crate::{app, auth::AuthContext, error::AppError, functions, jobs, state::AppState};
use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TenantQuery {
    tenant_id: Option<Uuid>,
}

pub async fn models(
    State(state): State<AppState>,
    auth: AuthContext,
) -> Result<axum::Json<Value>, AppError> {
    Ok(axum::Json(app::models(&state, &auth).await?))
}

pub async fn list(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<app::ListRequest>,
) -> Result<axum::Json<Value>, AppError> {
    Ok(axum::Json(app::list(&state, &auth, req).await?))
}

pub async fn summary(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<app::SummaryRequest>,
) -> Result<axum::Json<Value>, AppError> {
    Ok(axum::Json(app::summary(&state, &auth, req).await?))
}

pub async fn get(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<app::GetRequest>,
) -> Result<axum::Json<Value>, AppError> {
    Ok(axum::Json(app::get(&state, &auth, req).await?))
}

pub async fn create_grant(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<app::GrantRequest>,
) -> Result<(StatusCode, axum::Json<Value>), AppError> {
    Ok((
        StatusCode::CREATED,
        axum::Json(app::create_grant(&state, &auth, req).await?),
    ))
}

pub async fn list_grants(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(q): Query<app::GrantsQuery>,
) -> Result<axum::Json<Value>, AppError> {
    Ok(axum::Json(app::list_grants(&state, &auth, q).await?))
}

pub async fn holders(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(q): Query<app::HoldersQuery>,
) -> Result<axum::Json<Value>, AppError> {
    Ok(axum::Json(app::holders(&state, &auth, q).await?))
}

pub async fn delete_grant(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
    Query(q): Query<TenantQuery>,
) -> Result<StatusCode, AppError> {
    app::delete_grant(
        &state,
        &auth,
        app::DeleteAccessRequest {
            id,
            tenant_id: q.tenant_id,
        },
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn create_role(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<app::RoleRequest>,
) -> Result<(StatusCode, axum::Json<Value>), AppError> {
    Ok((
        StatusCode::CREATED,
        axum::Json(app::create_role(&state, &auth, req).await?),
    ))
}

pub async fn delete_role(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
    Query(q): Query<TenantQuery>,
) -> Result<StatusCode, AppError> {
    app::delete_role(
        &state,
        &auth,
        app::DeleteAccessRequest {
            id,
            tenant_id: q.tenant_id,
        },
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn check(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<app::CheckRequest>,
) -> Result<axum::Json<Value>, AppError> {
    Ok(axum::Json(app::check(&state, &auth, req).await?))
}

pub async fn create(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<app::CreateRequest>,
) -> Result<(StatusCode, axum::Json<Value>), AppError> {
    Ok((
        StatusCode::CREATED,
        axum::Json(app::create(&state, &auth, req).await?),
    ))
}

pub async fn update(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<app::UpdateRequest>,
) -> Result<axum::Json<Value>, AppError> {
    Ok(axum::Json(app::update(&state, &auth, req).await?))
}

pub async fn delete(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<app::DeleteRequest>,
) -> Result<StatusCode, AppError> {
    app::delete(&state, &auth, req).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn write(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<app::WriteRequest>,
) -> Result<axum::Json<Value>, AppError> {
    Ok(axum::Json(app::write(&state, &auth, req).await?))
}

pub async fn execute(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<app::ExecuteRequest>,
) -> Result<axum::Json<Value>, AppError> {
    Ok(axum::Json(app::execute(&state, &auth, req).await?))
}

pub async fn jobs(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(of): Query<jobs::Filter>,
) -> Result<axum::Json<Value>, AppError> {
    Ok(axum::Json(jobs::list(&state, &auth, of).await?))
}

pub async fn retry_job(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<jobs::RetryRequest>,
) -> Result<StatusCode, AppError> {
    jobs::retry(&state, &auth, req).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn take_job(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<jobs::TakeRequest>,
) -> Result<axum::Json<Value>, AppError> {
    Ok(axum::Json(jobs::take_one(&state, &auth, req).await?))
}

pub async fn keep_job(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<jobs::ClaimRequest>,
) -> Result<axum::Json<Value>, AppError> {
    Ok(axum::Json(jobs::keep(&state, &auth, req).await?))
}

pub async fn job_done(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<jobs::ClaimRequest>,
) -> Result<StatusCode, AppError> {
    jobs::done(&state, &auth, req).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn job_failed(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<jobs::FailRequest>,
) -> Result<StatusCode, AppError> {
    jobs::fail(&state, &auth, req).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Text is answered as it is, for a service that asks for a word of its own.
pub async fn hook(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, AppError> {
    let sent = functions::sent(&body, &headers, query)?;
    Ok(match functions::heard(&state, &name, sent).await? {
        Value::Null => StatusCode::OK.into_response(),
        Value::String(text) => text.into_response(),
        other => axum::Json(other).into_response(),
    })
}

pub async fn list_members(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(q): Query<app::MembersQuery>,
) -> Result<axum::Json<Value>, AppError> {
    Ok(axum::Json(app::list_members(&state, &auth, q).await?))
}

pub async fn members(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<app::MemberRequest>,
) -> Result<axum::Json<Value>, AppError> {
    Ok(axum::Json(app::members(&state, &auth, req).await?))
}

pub async fn explain(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<app::CheckRequest>,
) -> Result<axum::Json<Value>, AppError> {
    Ok(axum::Json(app::explain(&state, &auth, req).await?))
}

pub async fn access(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<app::AccessRequest>,
) -> Result<axum::Json<Value>, AppError> {
    Ok(axum::Json(app::access(&state, &auth, req).await?))
}
