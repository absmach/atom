//! `/tenants/:id/members`: a tenant's members and their roles.

use axum::{extract::State, http::StatusCode};
use serde::Deserialize;
use uuid::Uuid;

use super::{Json, Path, Query};
use crate::{
    auth::AuthContext,
    error::AppError,
    models::{
        entity::EntityList,
        tenant::{ListMemberships, ListTenantMembers, MembershipList},
    },
    state::AppState,
    tenants::service::members,
};

/// `GET /tenants/:id/members`
pub async fn list(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(tenant): Path<Uuid>,
    Query(params): Query<ListTenantMembers>,
) -> Result<axum::Json<EntityList>, AppError> {
    let list = members::list(&state, &auth, tenant, params).await;
    list.map(axum::Json)
}

/// `GET /memberships`
pub async fn memberships(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(params): Query<ListMemberships>,
) -> Result<axum::Json<MembershipList>, AppError> {
    let list = members::memberships(&state, &auth, params).await;
    list.map(axum::Json)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Search {
    q: String,
    #[serde(default = "page")]
    limit: i64,
    #[serde(default)]
    offset: i64,
}

fn page() -> i64 {
    20
}

/// `GET /tenants/:id/assignable-entities`
pub async fn assignable(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(tenant): Path<Uuid>,
    Query(Search { q, limit, offset }): Query<Search>,
) -> Result<axum::Json<EntityList>, AppError> {
    let list = members::assignable(&state, &auth, tenant, &q, limit, offset).await;
    list.map(axum::Json)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewMember {
    /// Left out, an existing member keeps its roles.
    roles: Option<Vec<String>>,
}

/// `PUT /tenants/:id/members/:entity_id`
pub async fn add(
    State(state): State<AppState>,
    auth: AuthContext,
    Path((tenant, entity)): Path<(Uuid, Uuid)>,
    Json(NewMember { roles }): Json<NewMember>,
) -> Result<StatusCode, AppError> {
    members::add(&state, &auth, tenant, entity, roles).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemberRoles {
    roles: Vec<String>,
}

/// `PATCH /tenants/:id/members/:entity_id`
pub async fn set_roles(
    State(state): State<AppState>,
    auth: AuthContext,
    Path((tenant, entity)): Path<(Uuid, Uuid)>,
    Json(MemberRoles { roles }): Json<MemberRoles>,
) -> Result<StatusCode, AppError> {
    members::set_roles(&state, &auth, tenant, entity, roles).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /tenants/:id/members/:entity_id`
pub async fn remove(
    State(state): State<AppState>,
    auth: AuthContext,
    Path((tenant, entity)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, AppError> {
    members::remove(&state, &auth, tenant, entity).await?;
    Ok(StatusCode::NO_CONTENT)
}
