//! `/entities`: callers and devices, and what may happen to one.

use axum::{extract::State, http::StatusCode};
use serde::Deserialize;
use uuid::Uuid;

use super::{Json, Path, Query};
use crate::{
    auth::AuthContext,
    error::AppError,
    identity::entities,
    models::entity::{
        default_relation, CreateEntity, CreateOwnership, Entity, EntityList, ListEntities,
        Ownership, UpdateEntity,
    },
    state::AppState,
};

type Answer<T> = Result<axum::Json<T>, AppError>;

/// `GET /entities`
pub async fn list(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(params): Query<ListEntities>,
) -> Answer<EntityList> {
    entities::list(&state, &auth, params).await.map(axum::Json)
}

/// `POST /entities`
pub async fn create(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(input): Json<CreateEntity>,
) -> Result<(StatusCode, axum::Json<Entity>), AppError> {
    let entity = entities::create(&state, &auth, input).await?;
    Ok((StatusCode::CREATED, axum::Json(entity)))
}

/// `GET /entities/:id`
pub async fn get(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Answer<Entity> {
    entities::get(&state, &auth, id).await.map(axum::Json)
}

/// `PATCH /entities/:id`
pub async fn update(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
    Json(input): Json<UpdateEntity>,
) -> Answer<Entity> {
    let updated = entities::update(&state, &auth, id, input).await;
    updated.map(axum::Json)
}

/// `DELETE /entities/:id`
pub async fn delete(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AppError> {
    entities::delete(&state, &auth, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /entities/:id/enable`
pub async fn enable(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Answer<Entity> {
    entities::enable(&state, &auth, id).await.map(axum::Json)
}

/// `POST /entities/:id/disable`
pub async fn disable(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Answer<Entity> {
    entities::disable(&state, &auth, id).await.map(axum::Json)
}

/// `POST /entities/:id/restore`
pub async fn restore(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Answer<Entity> {
    entities::restore(&state, &auth, id).await.map(axum::Json)
}

/// `POST /entities/:id/purge`
pub async fn purge(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AppError> {
    entities::purge(&state, &auth, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /entities/:id/owned`
pub async fn owned(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(owner): Path<Uuid>,
) -> Answer<EntityList> {
    let items = entities::owned(&state, &auth, owner).await?;
    let total = items.len() as i64;
    Ok(axum::Json(EntityList { items, total }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewOwnership {
    #[serde(default = "default_relation")]
    relation: String,
}

/// `PUT /entities/:id/owned/:owned_id`
pub async fn add_ownership(
    State(state): State<AppState>,
    auth: AuthContext,
    Path((owner, owned_id)): Path<(Uuid, Uuid)>,
    Json(NewOwnership { relation }): Json<NewOwnership>,
) -> Answer<Ownership> {
    let input = CreateOwnership { owned_id, relation };
    let added = entities::add_ownership(&state, &auth, owner, input).await;
    added.map(axum::Json)
}

/// `DELETE /entities/:id/owned/:owned_id`
pub async fn remove_ownership(
    State(state): State<AppState>,
    auth: AuthContext,
    Path((owner, owned)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, AppError> {
    entities::remove_ownership(&state, &auth, owner, owned).await?;
    Ok(StatusCode::NO_CONTENT)
}
