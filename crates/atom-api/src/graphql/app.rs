//! App models vary by deployment. JSON inputs use the same request structs
//! and field names as REST, including opaque app-defined field names.
use super::auth::{gql_error, require_auth};
use crate::{app, state::AppState};
use async_graphql::{Context, Json, Object, Result};
use serde_json::Value;

#[derive(Default)]
pub struct AppQuery;

#[Object]
impl AppQuery {
    async fn app_models(&self, ctx: &Context<'_>) -> Result<Json<Value>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        app::models(state, &auth).await.map(Json).map_err(gql_error)
    }

    async fn app_list(
        &self,
        ctx: &Context<'_>,
        input: Json<app::ListRequest>,
    ) -> Result<Json<Value>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        app::list(state, &auth, input.0)
            .await
            .map(Json)
            .map_err(gql_error)
    }

    async fn app_summary(
        &self,
        ctx: &Context<'_>,
        input: Json<app::SummaryRequest>,
    ) -> Result<Json<Value>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        app::summary(state, &auth, input.0)
            .await
            .map(Json)
            .map_err(gql_error)
    }

    async fn app_get(
        &self,
        ctx: &Context<'_>,
        input: Json<app::GetRequest>,
    ) -> Result<Json<Value>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        app::get(state, &auth, input.0)
            .await
            .map(Json)
            .map_err(gql_error)
    }

    async fn app_list_grants(
        &self,
        ctx: &Context<'_>,
        input: Json<app::GrantsQuery>,
    ) -> Result<Json<Value>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        app::list_grants(state, &auth, input.0)
            .await
            .map(Json)
            .map_err(gql_error)
    }

    async fn app_holders(
        &self,
        ctx: &Context<'_>,
        input: Json<app::HoldersQuery>,
    ) -> Result<Json<Value>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        app::holders(state, &auth, input.0)
            .await
            .map(Json)
            .map_err(gql_error)
    }

    async fn app_list_members(
        &self,
        ctx: &Context<'_>,
        input: Json<app::MembersQuery>,
    ) -> Result<Json<Value>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        app::list_members(state, &auth, input.0)
            .await
            .map(Json)
            .map_err(gql_error)
    }

    async fn app_check(
        &self,
        ctx: &Context<'_>,
        input: Json<app::CheckRequest>,
    ) -> Result<Json<Value>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        app::check(state, &auth, input.0)
            .await
            .map(Json)
            .map_err(gql_error)
    }

    async fn app_explain(
        &self,
        ctx: &Context<'_>,
        input: Json<app::CheckRequest>,
    ) -> Result<Json<Value>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        app::explain(state, &auth, input.0)
            .await
            .map(Json)
            .map_err(gql_error)
    }

    async fn app_access(
        &self,
        ctx: &Context<'_>,
        input: Json<app::AccessRequest>,
    ) -> Result<Json<Value>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        app::access(state, &auth, input.0)
            .await
            .map(Json)
            .map_err(gql_error)
    }
}

#[derive(Default)]
pub struct AppMutation;

#[Object]
impl AppMutation {
    async fn app_create_grant(
        &self,
        ctx: &Context<'_>,
        input: Json<app::GrantRequest>,
    ) -> Result<Json<Value>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        app::create_grant(state, &auth, input.0)
            .await
            .map(Json)
            .map_err(gql_error)
    }

    async fn app_delete_grant(
        &self,
        ctx: &Context<'_>,
        input: Json<app::DeleteAccessRequest>,
    ) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        app::delete_grant(state, &auth, input.0)
            .await
            .map(|()| true)
            .map_err(gql_error)
    }

    async fn app_create_role(
        &self,
        ctx: &Context<'_>,
        input: Json<app::RoleRequest>,
    ) -> Result<Json<Value>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        app::create_role(state, &auth, input.0)
            .await
            .map(Json)
            .map_err(gql_error)
    }

    async fn app_delete_role(
        &self,
        ctx: &Context<'_>,
        input: Json<app::DeleteAccessRequest>,
    ) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        app::delete_role(state, &auth, input.0)
            .await
            .map(|()| true)
            .map_err(gql_error)
    }

    async fn app_create(
        &self,
        ctx: &Context<'_>,
        input: Json<app::CreateRequest>,
    ) -> Result<Json<Value>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        app::create(state, &auth, input.0)
            .await
            .map(Json)
            .map_err(gql_error)
    }

    async fn app_update(
        &self,
        ctx: &Context<'_>,
        input: Json<app::UpdateRequest>,
    ) -> Result<Json<Value>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        app::update(state, &auth, input.0)
            .await
            .map(Json)
            .map_err(gql_error)
    }

    async fn app_write(
        &self,
        ctx: &Context<'_>,
        input: Json<app::WriteRequest>,
    ) -> Result<Json<Value>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        app::write(state, &auth, input.0)
            .await
            .map(Json)
            .map_err(gql_error)
    }

    async fn app_execute(
        &self,
        ctx: &Context<'_>,
        input: Json<app::ExecuteRequest>,
    ) -> Result<Json<Value>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        app::execute(state, &auth, input.0)
            .await
            .map(Json)
            .map_err(gql_error)
    }

    async fn app_delete(&self, ctx: &Context<'_>, input: Json<app::DeleteRequest>) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        app::delete(state, &auth, input.0)
            .await
            .map(|()| true)
            .map_err(gql_error)
    }

    async fn app_members(
        &self,
        ctx: &Context<'_>,
        input: Json<app::MemberRequest>,
    ) -> Result<Json<Value>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        app::members(state, &auth, input.0)
            .await
            .map(Json)
            .map_err(gql_error)
    }
}
