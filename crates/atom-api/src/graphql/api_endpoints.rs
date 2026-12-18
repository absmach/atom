use async_graphql::{Context, Object, Result, ID};

use crate::{
    api_endpoints::service::{self, EndpointChanges, EndpointQuery, NewEndpoint, Page},
    state::AppState,
};

use super::{
    auth::{gql_error, require_auth},
    types::{
        parse_id, parse_optional_id, ApiEndpoint, ApiEndpointExecution, ApiEndpointExecutionList,
        ApiEndpointList, CreateApiEndpointInput, UpdateApiEndpointInput,
    },
};

#[derive(Default)]
pub struct ApiEndpointQuery;

#[Object]
impl ApiEndpointQuery {
    async fn api_endpoints(
        &self,
        ctx: &Context<'_>,
        tenant_id: Option<ID>,
        status: Option<String>,
        limit: Option<i32>,
        offset: Option<i32>,
    ) -> Result<ApiEndpointList> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let query = EndpointQuery {
            tenant_id: parse_optional_id(tenant_id, "tenantId")?,
            status,
            limit: limit.map(i64::from),
            offset: offset.map(i64::from),
        };
        let list = service::list(state, &auth, query)
            .await
            .map_err(gql_error)?;
        Ok(ApiEndpointList {
            items: list.items.into_iter().map(ApiEndpoint::from).collect(),
            total: list.total,
        })
    }

    async fn api_endpoint(&self, ctx: &Context<'_>, id: ID) -> Result<ApiEndpoint> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(id, "id")?;
        let endpoint = service::get(state, &auth, id).await.map_err(gql_error)?;
        Ok(endpoint.into())
    }

    async fn api_endpoint_executions(
        &self,
        ctx: &Context<'_>,
        endpoint_id: ID,
        limit: Option<i32>,
        offset: Option<i32>,
    ) -> Result<ApiEndpointExecutionList> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let endpoint_id = parse_id(endpoint_id, "endpointId")?;
        let page = Page {
            limit: limit.map(i64::from),
            offset: offset.map(i64::from),
        };
        let list = service::executions(state, &auth, endpoint_id, page)
            .await
            .map_err(gql_error)?;
        Ok(ApiEndpointExecutionList {
            items: list
                .items
                .into_iter()
                .map(ApiEndpointExecution::from)
                .collect(),
            total: list.total,
        })
    }
}

#[derive(Default)]
pub struct ApiEndpointMutation;

#[Object]
impl ApiEndpointMutation {
    async fn create_api_endpoint(
        &self,
        ctx: &Context<'_>,
        input: CreateApiEndpointInput,
    ) -> Result<ApiEndpoint> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let input = NewEndpoint {
            tenant_id: parse_optional_id(input.tenant_id, "tenantId")?,
            key: input.key,
            name: input.name,
            description: input.description,
            method: input.method,
            path: input.path,
            operation_kind: input.operation_kind,
            graphql: input.graphql,
            auth_mode: input.auth_mode,
            service_entity_id: parse_optional_id(input.service_entity_id, "serviceEntityId")?,
            variables_mapping: input.variables_mapping,
            request_schema: input.request_schema,
            response_mapping: input.response_mapping,
            status: input.status,
        };
        let endpoint = service::create(state, &auth, input)
            .await
            .map_err(gql_error)?;
        Ok(endpoint.into())
    }

    async fn update_api_endpoint(
        &self,
        ctx: &Context<'_>,
        id: ID,
        input: UpdateApiEndpointInput,
    ) -> Result<ApiEndpoint> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(id, "id")?;
        let changes = EndpointChanges {
            key: input.key,
            name: input.name,
            description: input.description,
            method: input.method,
            path: input.path,
            operation_kind: input.operation_kind,
            graphql: input.graphql,
            auth_mode: input.auth_mode,
            service_entity_id: parse_optional_id(input.service_entity_id, "serviceEntityId")?,
            variables_mapping: input.variables_mapping,
            request_schema: input.request_schema,
            response_mapping: input.response_mapping,
            status: input.status,
        };
        let endpoint = service::update(state, &auth, id, changes)
            .await
            .map_err(gql_error)?;
        Ok(endpoint.into())
    }

    async fn enable_api_endpoint(&self, ctx: &Context<'_>, id: ID) -> Result<ApiEndpoint> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(id, "id")?;
        let endpoint = service::enable(state, &auth, id).await.map_err(gql_error)?;
        Ok(endpoint.into())
    }

    async fn disable_api_endpoint(&self, ctx: &Context<'_>, id: ID) -> Result<ApiEndpoint> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(id, "id")?;
        let endpoint = service::disable(state, &auth, id)
            .await
            .map_err(gql_error)?;
        Ok(endpoint.into())
    }
}
