//! Running the platform, and Atom's check API.

use axum::extract::State;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{Json, Path, Query};
use crate::{
    auth::AuthContext,
    checks::{self, CheckRequest, Decision, Explanation, IdPage, IdsRequest},
    error::AppError,
    health::SystemStatus,
    keys::SigningKeyMetadata,
    models::access::{AuditLogResponse, ExpiringCredentialsResponse},
    platform::{self, AuditFilter, Changed, ExpiringFilter},
    platform_roles::PlatformRole,
    state::AppState,
};

type Answer<T> = Result<axum::Json<T>, AppError>;

/// `GET /audit-logs`
pub async fn audit_logs(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(filter): Query<AuditFilter>,
) -> Answer<AuditLogResponse> {
    platform::audit_logs(&state, &auth, filter)
        .await
        .map(axum::Json)
}

/// `GET /entities/:id/audit-logs`
pub async fn entity_audit_logs(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Answer<AuditLogResponse> {
    platform::entity_audit_logs(&state, &auth, id)
        .await
        .map(axum::Json)
}

/// `GET /credentials/expiring`
pub async fn expiring_credentials(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(filter): Query<ExpiringFilter>,
) -> Answer<ExpiringCredentialsResponse> {
    platform::expiring_credentials(&state, &auth, filter)
        .await
        .map(axum::Json)
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleQuery {
    principal_id: Option<Uuid>,
}

/// `GET /platform-roles`
pub async fn platform_roles(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(query): Query<RoleQuery>,
) -> Answer<Vec<PlatformRole>> {
    platform::platform_roles(&state, &auth, query.principal_id)
        .await
        .map(axum::Json)
}

/// `PUT /platform-roles/:principal_id/:role`
pub async fn grant_platform_role(
    State(state): State<AppState>,
    auth: AuthContext,
    Path((principal, role)): Path<(Uuid, String)>,
) -> Answer<Changed> {
    platform::grant_platform_role(&state, &auth, principal, role)
        .await
        .map(axum::Json)
}

/// `DELETE /platform-roles/:principal_id/:role`
pub async fn revoke_platform_role(
    State(state): State<AppState>,
    auth: AuthContext,
    Path((principal, role)): Path<(Uuid, String)>,
) -> Answer<Changed> {
    platform::revoke_platform_role(&state, &auth, principal, role)
        .await
        .map(axum::Json)
}

/// The platform's status with its build: the public readiness checks leave
/// the build out, this is for who manages the platform.
#[derive(Serialize)]
pub struct Status {
    version: &'static str,
    revision: &'static str,
    #[serde(flatten)]
    status: SystemStatus,
}

/// `GET /system/status`
pub async fn system_status(State(state): State<AppState>, auth: AuthContext) -> Answer<Status> {
    let status = platform::system_status(&state, &auth).await?;
    Ok(axum::Json(Status {
        version: status.version,
        revision: status.revision,
        status,
    }))
}

/// `GET /signing-keys`
pub async fn signing_keys(
    State(state): State<AppState>,
    auth: AuthContext,
) -> Answer<Vec<SigningKeyMetadata>> {
    platform::signing_keys(&state, &auth).await.map(axum::Json)
}

/// `POST /signing-keys/rotate`
pub async fn rotate_signing_keys(
    State(state): State<AppState>,
    auth: AuthContext,
) -> Result<axum::http::StatusCode, AppError> {
    platform::rotate_signing_keys(&state, &auth).await?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

/// `POST /authz/check`
pub async fn check(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(request): Json<CheckRequest>,
) -> Answer<Decision> {
    checks::check(&state, &auth, request).await.map(axum::Json)
}

/// `POST /authz/check/bulk`
pub async fn bulk_check(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(requests): Json<Vec<CheckRequest>>,
) -> Answer<Vec<Decision>> {
    checks::bulk_check(&state, &auth, requests)
        .await
        .map(axum::Json)
}

/// `POST /authz/explain`
pub async fn explain(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(request): Json<CheckRequest>,
) -> Answer<Explanation> {
    checks::explain(&state, &auth, request)
        .await
        .map(axum::Json)
}

/// `POST /authz/authorized-ids`
pub async fn authorized_ids(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(request): Json<IdsRequest>,
) -> Answer<IdPage> {
    checks::authorized_ids(&state, &auth, request)
        .await
        .map(axum::Json)
}
