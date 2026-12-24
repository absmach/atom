//! Native sqlite API endpoint storage.

use super::{endpoint_db_err, API_ENDPOINT_COLS, API_ENDPOINT_EXECUTION_COLS};
use serde_json::Value;
use sqlx::{SqliteConnection as Connection, SqlitePool as Database};
use uuid::Uuid;

use crate::{
    error::{db_err, AppError},
    models::api_endpoint::{
        ApiEndpoint, ApiEndpointExecution, ApiEndpointList, CreateApiEndpoint, ListApiEndpoints,
        UpdateApiEndpoint,
    },
};

pub(super) async fn list_api_endpoints(
    pool: &Database,
    params: ListApiEndpoints,
    in_tenants: Option<&[Uuid]>,
) -> Result<ApiEndpointList, AppError> {
    let in_tenants = in_tenants.map(|ids| {
        serde_json::to_string(&ids.iter().map(Uuid::to_string).collect::<Vec<_>>())
            .expect("ids serialize")
    });
    let limit = params.limit.clamp(1, 100);
    let offset = params.offset.max(0);
    let tenant_id = params.tenant_id;
    let status = params.status;

    let items = sqlx::query_as::<_, ApiEndpoint>(&format!(
        r#"SELECT {API_ENDPOINT_COLS} FROM api_endpoints
           WHERE ($1 IS NULL OR tenant_id = $1)
             AND ($2 IS NULL OR status = $2)
             AND ($5 IS NULL OR atom_text(tenant_id) IN (SELECT value FROM json_each($5)))
           ORDER BY tenant_id NULLS FIRST, key
           LIMIT $3 OFFSET $4"#,
    ))
    .bind(tenant_id)
    .bind(status.clone())
    .bind(limit)
    .bind(offset)
    .bind(in_tenants.clone())
    .fetch_all(pool)
    .await
    .map_err(endpoint_db_err)?;

    let total: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM api_endpoints
           WHERE ($1 IS NULL OR tenant_id = $1)
             AND ($2 IS NULL OR status = $2)
             AND ($3 IS NULL OR atom_text(tenant_id) IN (SELECT value FROM json_each($3)))"#,
    )
    .bind(tenant_id)
    .bind(status)
    .bind(in_tenants)
    .fetch_one(pool)
    .await
    .map_err(db_err)?;

    Ok(ApiEndpointList { items, total })
}

pub(super) async fn record_api_endpoint_execution(
    pool: &Database,
    endpoint_id: Option<Uuid>,
    caller_entity_id: Option<Uuid>,
    status: &str,
    request_summary: Value,
    response_summary: Value,
    error: Option<String>,
) -> Result<ApiEndpointExecution, AppError> {
    sqlx::query_as::<_, ApiEndpointExecution>(&format!(
        r#"INSERT INTO api_endpoint_executions
           (id, endpoint_id, caller_entity_id, status, request_summary, response_summary, error)
           VALUES ($1, $2, $3, $4, $5, $6, $7)
           RETURNING {API_ENDPOINT_EXECUTION_COLS}"#,
    ))
    .bind(Uuid::new_v4())
    .bind(endpoint_id)
    .bind(caller_entity_id)
    .bind(status)
    .bind(request_summary.to_string())
    .bind(response_summary.to_string())
    .bind(error)
    .fetch_one(pool)
    .await
    .map_err(endpoint_db_err)
}

pub(super) async fn insert_endpoint(
    conn: &mut Connection,
    id: Uuid,
    req: CreateApiEndpoint,
    actor_id: Option<Uuid>,
) -> Result<ApiEndpoint, AppError> {
    sqlx::query_as::<_, ApiEndpoint>(&format!(
        r#"INSERT INTO api_endpoints
           (id, tenant_id, key, name, description, method, path, operation_kind,
            graphql, auth_mode, service_entity_id, variables_mapping, request_schema,
            response_mapping, status, created_by, updated_by)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8,
                   $9, $10, $11, $12, $13, $14, $15, $16, $16)
           RETURNING {API_ENDPOINT_COLS}"#,
    ))
    .bind(id)
    .bind(req.tenant_id)
    .bind(req.key)
    .bind(req.name)
    .bind(req.description)
    .bind(req.method)
    .bind(req.path)
    .bind(req.operation_kind)
    .bind(req.graphql)
    .bind(req.auth_mode)
    .bind(req.service_entity_id)
    .bind(req.variables_mapping.to_string())
    .bind(req.request_schema.to_string())
    .bind(req.response_mapping.to_string())
    .bind(req.status)
    .bind(actor_id)
    .fetch_one(conn)
    .await
    .map_err(endpoint_db_err)
}

pub(super) async fn update_endpoint(
    conn: &mut Connection,
    id: Uuid,
    req: UpdateApiEndpoint,
    actor_id: Option<Uuid>,
) -> Result<ApiEndpoint, AppError> {
    sqlx::query_as::<_, ApiEndpoint>(&format!(
        r#"UPDATE api_endpoints
           SET key               = COALESCE($2, key),
               name              = COALESCE($3, name),
               description       = COALESCE($4, description),
               method            = COALESCE($5, method),
               path              = COALESCE($6, path),
               operation_kind    = COALESCE($7, operation_kind),
               graphql           = COALESCE($8, graphql),
               auth_mode         = COALESCE($9, auth_mode),
               service_entity_id = COALESCE($10, service_entity_id),
               variables_mapping = COALESCE($11, variables_mapping),
               request_schema    = COALESCE($12, request_schema),
               response_mapping  = COALESCE($13, response_mapping),
               status            = COALESCE($14, status),
               updated_by        = $15,
               updated_at        = now()
           WHERE id = $1
           RETURNING {API_ENDPOINT_COLS}"#,
    ))
    .bind(id)
    .bind(req.key)
    .bind(req.name)
    .bind(req.description)
    .bind(req.method)
    .bind(req.path)
    .bind(req.operation_kind)
    .bind(req.graphql)
    .bind(req.auth_mode)
    .bind(req.service_entity_id)
    .bind(req.variables_mapping.map(|value| value.to_string()))
    .bind(req.request_schema.map(|value| value.to_string()))
    .bind(req.response_mapping.map(|value| value.to_string()))
    .bind(req.status)
    .bind(actor_id)
    .fetch_one(conn)
    .await
    .map_err(|e| match e {
        sqlx::Error::RowNotFound => AppError::not_found(format!("api endpoint {id} not found")),
        other => endpoint_db_err(other),
    })
}
