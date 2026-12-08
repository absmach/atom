//! Apps on Atom (spike, branch neutron-no-core): the models of Atom's Neutron
//! project, read as the caller may read them.
//!
//! `POST /app/list` takes Neutron's list query (`model`, `filters`, `sort`,
//! `joins`, `limit`, `after`) and an optional `tenant_id` (the token's tenant
//! when left out), and returns the records the caller may read, with the
//! fields they may not read as null.

use atom_app::{ListError, ListQuery};
use axum::{extract::State, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{auth::AuthContext, error::AppError, state::AppState};

#[derive(Deserialize)]
pub struct ListRequest {
    #[serde(default)]
    tenant_id: Option<Uuid>,
    #[serde(flatten)]
    query: ListQuery,
}

pub async fn list(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<ListRequest>,
) -> Result<Json<Value>, AppError> {
    let app = atom_app::atom_project()
        .map_err(|e| AppError::Internal(anyhow::anyhow!("Atom's Neutron project: {e}")))?;
    let tenant = req.tenant_id.or(auth.tenant_id);
    let items = app
        .list(state.pool(), auth.entity_id, tenant, &req.query)
        .await
        .map_err(|e| match e {
            ListError::Plan(_) | ListError::NotAnId(_) | ListError::Unsupported => {
                AppError::bad_request(e.to_string())
            }
            ListError::UnknownCaller => AppError::unauthorized(e.to_string()),
            ListError::Database(e) => AppError::Database(e),
        })?;
    Ok(Json(json!({ "items": items })))
}
