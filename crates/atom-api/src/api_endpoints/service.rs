//! Custom API endpoint operations, for every API: each asks its callout,
//! checks the caller, makes the change with its event, and records a failure.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::repo;
use crate::{
    audit::AuditMeta,
    auth::AuthContext,
    authz::proton::{self, Check},
    error::AppError,
    models::api_endpoint::{
        ApiEndpoint, ApiEndpointExecutionList, ApiEndpointList, CreateApiEndpoint,
        ListApiEndpointExecutions, ListApiEndpoints, UpdateApiEndpoint,
    },
    operation::{audited, callout},
    state::AppState,
};

/// Which endpoints to list.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EndpointQuery {
    pub tenant_id: Option<Uuid>,
    pub status: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

/// A page of an endpoint's executions.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

/// A new endpoint.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewEndpoint {
    pub tenant_id: Option<Uuid>,
    pub key: String,
    pub name: String,
    pub description: Option<String>,
    pub method: String,
    pub path: String,
    pub operation_kind: String,
    pub graphql: String,
    pub auth_mode: Option<String>,
    pub service_entity_id: Option<Uuid>,
    pub variables_mapping: Option<Value>,
    pub request_schema: Option<Value>,
    pub response_mapping: Option<Value>,
    pub status: Option<String>,
}

/// What changes on an endpoint: a field left out stays.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EndpointChanges {
    pub key: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub method: Option<String>,
    pub path: Option<String>,
    pub operation_kind: Option<String>,
    pub graphql: Option<String>,
    pub auth_mode: Option<String>,
    pub service_entity_id: Option<Uuid>,
    pub variables_mapping: Option<Value>,
    pub request_schema: Option<Value>,
    pub response_mapping: Option<Value>,
    pub status: Option<String>,
}

/// `value`'s fields as GraphQL names them, nulls left out.
fn graphql_args(value: &impl Serialize) -> Value {
    let Ok(Value::Object(fields)) = serde_json::to_value(value) else {
        return json!({});
    };
    let camel = |name: &str| {
        let mut out = String::with_capacity(name.len());
        let mut upper = false;
        for c in name.chars() {
            if c == '_' {
                upper = true;
            } else if upper {
                out.extend(c.to_uppercase());
                upper = false;
            } else {
                out.push(c);
            }
        }
        out
    };
    let fields: Map<String, Value> = fields
        .into_iter()
        .filter(|(_, value)| !value.is_null())
        .map(|(name, value)| (camel(&name), value))
        .collect();
    Value::Object(fields)
}

/// Endpoints are the platform's to manage.
async fn require_manage(state: &AppState, auth: &AuthContext) -> Result<(), AppError> {
    let check = Check::platform(auth, "manage_platform");
    proton::require(state.pool(), auth, check).await
}

/// The endpoints the caller may read: all of them for who reads the platform,
/// else those of the tenants the caller reads.
pub async fn list(
    state: &AppState,
    auth: &AuthContext,
    query: EndpointQuery,
) -> Result<ApiEndpointList, AppError> {
    callout(state, auth, "apiEndpoints", || graphql_args(&query)).await?;
    let check = Check::platform(auth, "read_platform");
    let everything = proton::allowed(state.pool(), auth, check).await?;
    let tenants = if everything {
        None
    } else {
        Some(proton::member_tenants_allowing(state.pool(), auth, "read").await?)
    };
    let params = ListApiEndpoints {
        tenant_id: query.tenant_id,
        status: query.status,
        limit: query.limit.unwrap_or(20),
        offset: query.offset.unwrap_or(0),
    };
    repo::list_api_endpoints(state.pool(), params, tenants.as_deref()).await
}

/// One endpoint.
pub async fn get(state: &AppState, auth: &AuthContext, id: Uuid) -> Result<ApiEndpoint, AppError> {
    callout(state, auth, "apiEndpoint", || json!({ "id": id })).await?;
    proton::require_endpoint(state.pool(), auth, id, false).await?;
    repo::get_api_endpoint(state.pool(), id).await
}

/// What an endpoint ran, newest first.
pub async fn executions(
    state: &AppState,
    auth: &AuthContext,
    endpoint_id: Uuid,
    page: Page,
) -> Result<ApiEndpointExecutionList, AppError> {
    let args = || {
        let mut args = graphql_args(&page);
        args["endpointId"] = json!(endpoint_id);
        args
    };
    callout(state, auth, "apiEndpointExecutions", args).await?;
    proton::require_endpoint(state.pool(), auth, endpoint_id, false).await?;
    let params = ListApiEndpointExecutions {
        endpoint_id,
        limit: page.limit.unwrap_or(20),
        offset: page.offset.unwrap_or(0),
    };
    repo::list_api_endpoint_executions(state.pool(), params).await
}

/// Create an endpoint.
pub async fn create(
    state: &AppState,
    auth: &AuthContext,
    input: NewEndpoint,
) -> Result<ApiEndpoint, AppError> {
    callout(
        state,
        auth,
        "createApiEndpoint",
        || json!({ "input": graphql_args(&input) }),
    )
    .await?;
    let tenant_id = input.tenant_id;
    let result = async {
        require_manage(state, auth).await?;
        let object = |value: Option<Value>| value.unwrap_or_else(|| json!({}));
        let request = CreateApiEndpoint {
            tenant_id: input.tenant_id,
            key: input.key,
            name: input.name,
            description: input.description,
            method: input.method,
            path: input.path,
            operation_kind: input.operation_kind,
            graphql: input.graphql,
            auth_mode: input.auth_mode,
            service_entity_id: input.service_entity_id,
            variables_mapping: object(input.variables_mapping),
            request_schema: object(input.request_schema),
            response_mapping: object(input.response_mapping),
            status: input.status,
        };
        let events = state.config.events.enabled();
        repo::create_api_endpoint_with_audit(state.pool(), events, Some(auth.entity_id), request)
            .await
    }
    .await;
    let meta = AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id,
        target_kind: "api_endpoint",
        target_id: None,
        event: "api_endpoint.create",
    };
    audited(state, meta, json!({}), result).await
}

/// Change an endpoint.
pub async fn update(
    state: &AppState,
    auth: &AuthContext,
    id: Uuid,
    changes: EndpointChanges,
) -> Result<ApiEndpoint, AppError> {
    callout(
        state,
        auth,
        "updateApiEndpoint",
        || json!({ "id": id, "input": graphql_args(&changes) }),
    )
    .await?;
    let result = async {
        require_manage(state, auth).await?;
        let request = UpdateApiEndpoint {
            key: changes.key,
            name: changes.name,
            description: changes.description,
            method: changes.method,
            path: changes.path,
            operation_kind: changes.operation_kind,
            graphql: changes.graphql,
            auth_mode: changes.auth_mode,
            service_entity_id: changes.service_entity_id,
            variables_mapping: changes.variables_mapping,
            request_schema: changes.request_schema,
            response_mapping: changes.response_mapping,
            status: changes.status,
        };
        let events = state.config.events.enabled();
        repo::update_api_endpoint_with_audit(
            state.pool(),
            events,
            Some(auth.entity_id),
            id,
            request,
        )
        .await
    }
    .await;
    let meta = AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: None,
        target_kind: "api_endpoint",
        target_id: Some(id),
        event: "api_endpoint.update",
    };
    audited(state, meta, json!({}), result).await
}

/// Let callers reach an endpoint.
pub async fn enable(
    state: &AppState,
    auth: &AuthContext,
    id: Uuid,
) -> Result<ApiEndpoint, AppError> {
    callout(state, auth, "enableApiEndpoint", || json!({ "id": id })).await?;
    let result = async {
        require_manage(state, auth).await?;
        let events = state.config.events.enabled();
        repo::enable_api_endpoint_with_audit(state.pool(), events, Some(auth.entity_id), id).await
    }
    .await;
    let meta = AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: None,
        target_kind: "api_endpoint",
        target_id: Some(id),
        event: "api_endpoint.enable",
    };
    audited(state, meta, json!({}), result).await
}

/// Stop callers reaching an endpoint.
pub async fn disable(
    state: &AppState,
    auth: &AuthContext,
    id: Uuid,
) -> Result<ApiEndpoint, AppError> {
    callout(state, auth, "disableApiEndpoint", || json!({ "id": id })).await?;
    let result = async {
        require_manage(state, auth).await?;
        let events = state.config.events.enabled();
        repo::disable_api_endpoint_with_audit(state.pool(), events, Some(auth.entity_id), id).await
    }
    .await;
    let meta = AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: None,
        target_kind: "api_endpoint",
        target_id: Some(id),
        event: "api_endpoint.disable",
    };
    audited(state, meta, json!({}), result).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callout_arguments_use_graphql_names_without_nulls() {
        let changes = EndpointChanges {
            operation_kind: Some("query".into()),
            service_entity_id: Some(Uuid::nil()),
            ..Default::default()
        };
        assert_eq!(
            graphql_args(&changes),
            json!({ "operationKind": "query", "serviceEntityId": Uuid::nil() })
        );
        assert_eq!(graphql_args(&Page::default()), json!({}));
    }
}
