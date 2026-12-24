use async_graphql::{Context, Object, Result, ID};

use crate::{
    models::{enums::TenantStatus, tenant as tenant_model, tenant::ListTenants},
    state::AppState,
    tenants::service::{self, invitations, members},
};

use super::{
    auth::{gql_error, require_auth},
    types::{
        parse_deleted_filter, parse_id, parse_invitation_state, parse_optional_entity_status,
        parse_optional_id, parse_optional_tenant_status, parse_sort_dir, parse_tenant_order,
        CreateTenantInput, CreateTenantInvitationInput, EntityList, GqlDeletedFilter,
        GqlEntityStatus, GqlInvitationState, GqlSortDir, GqlTenantOrderField, GqlTenantStatus,
        InvitationTokenInput, Membership, MembershipList, Tenant, TenantInvitation,
        TenantInvitationList, TenantList, UpdateTenantInput,
    },
};

#[derive(Default)]
pub struct TenantQuery;

#[Object]
impl TenantQuery {
    #[allow(clippy::too_many_arguments)]
    async fn tenants(
        &self,
        ctx: &Context<'_>,
        id: Option<ID>,
        id_contains: Option<String>,
        q: Option<String>,
        name: Option<String>,
        alias: Option<String>,
        tags: Option<String>,
        status: Option<GqlTenantStatus>,
        deleted: Option<GqlDeletedFilter>,
        order: Option<GqlTenantOrderField>,
        dir: Option<GqlSortDir>,
        limit: Option<i32>,
        offset: Option<i32>,
    ) -> Result<TenantList> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let params = ListTenants {
            id: parse_optional_id(id, "id")?,
            id_contains,
            q,
            name,
            alias,
            tags,
            status: parse_optional_tenant_status(status),
            deleted: parse_deleted_filter(deleted),
            limit: limit.map(i64::from).unwrap_or(20),
            offset: offset.map(i64::from).unwrap_or(0),
            order: parse_tenant_order(order),
            dir: parse_sort_dir(dir),
        };
        let list = service::list(state, &auth, params)
            .await
            .map_err(gql_error)?;
        Ok(TenantList {
            items: list.items.into_iter().map(Tenant::from).collect(),
            total: list.total,
        })
    }

    async fn tenant(&self, ctx: &Context<'_>, id: ID) -> Result<Tenant> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(id, "id")?;
        let tenant = service::get(state, &auth, id).await.map_err(gql_error)?;
        Ok(tenant.into())
    }

    #[allow(clippy::too_many_arguments)]
    async fn tenant_members(
        &self,
        ctx: &Context<'_>,
        tenant_id: ID,
        q: Option<String>,
        id: Option<String>,
        status: Option<GqlEntityStatus>,
        limit: Option<i32>,
        offset: Option<i32>,
    ) -> Result<EntityList> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let tenant_id = parse_id(tenant_id, "tenantId")?;
        let params = tenant_model::ListTenantMembers {
            q,
            id,
            status: parse_optional_entity_status(status),
            limit: limit.map(i64::from).unwrap_or(20),
            offset: offset.map(i64::from).unwrap_or(0),
        };
        let list = members::list(state, &auth, tenant_id, params).await;
        let list = list.map_err(gql_error)?;

        Ok(EntityList {
            items: list.items.into_iter().map(Into::into).collect(),
            total: list.total,
        })
    }

    /// Active memberships and their roles: a tenant's, or one caller's.
    async fn memberships(
        &self,
        ctx: &Context<'_>,
        tenant_id: Option<ID>,
        entity_id: Option<ID>,
        limit: Option<i32>,
        offset: Option<i32>,
    ) -> Result<MembershipList> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let params = tenant_model::ListMemberships {
            tenant_id: parse_optional_id(tenant_id, "tenantId")?,
            entity_id: parse_optional_id(entity_id, "entityId")?,
            limit: limit.map(i64::from).unwrap_or(20),
            offset: offset.map(i64::from).unwrap_or(0),
        };
        let list = members::memberships(state, &auth, params).await;
        let list = list.map_err(gql_error)?;

        Ok(MembershipList {
            items: list.items.into_iter().map(Membership).collect(),
            total: list.total,
        })
    }

    async fn tenant_assignable_entities(
        &self,
        ctx: &Context<'_>,
        tenant_id: ID,
        q: String,
        limit: Option<i32>,
        offset: Option<i32>,
    ) -> Result<EntityList> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let tenant_id = parse_id(tenant_id, "tenantId")?;
        let limit = limit.map(i64::from).unwrap_or(20);
        let offset = offset.map(i64::from).unwrap_or(0);
        let list = members::assignable(state, &auth, tenant_id, &q, limit, offset).await;
        let list = list.map_err(gql_error)?;

        Ok(EntityList {
            items: list.items.into_iter().map(Into::into).collect(),
            total: list.total,
        })
    }

    async fn tenant_invitations(
        &self,
        ctx: &Context<'_>,
        tenant_id: ID,
        limit: Option<i32>,
        offset: Option<i32>,
        state: Option<GqlInvitationState>,
    ) -> Result<TenantInvitationList> {
        let auth = require_auth(ctx)?;
        let app_state = ctx.data::<AppState>()?;
        let tenant_id = parse_id(tenant_id, "tenantId")?;
        let params = tenant_model::ListTenantInvitations {
            limit: limit.map(i64::from).unwrap_or(20),
            offset: offset.map(i64::from).unwrap_or(0),
            state: parse_invitation_state(state),
        };
        let list = invitations::list(app_state, &auth, tenant_id, params).await;
        let list = list.map_err(gql_error)?;

        Ok(TenantInvitationList {
            items: list.items.into_iter().map(TenantInvitation::from).collect(),
            total: list.total,
        })
    }

    /// The roles the caller holds in the tenant, by name.
    async fn my_tenant_roles(&self, ctx: &Context<'_>, tenant_id: ID) -> Result<Vec<String>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let tenant_id = parse_id(tenant_id, "tenantId")?;
        service::my_roles(state, &auth, tenant_id)
            .await
            .map_err(gql_error)
    }

    async fn my_tenant_invitations(
        &self,
        ctx: &Context<'_>,
        limit: Option<i32>,
        offset: Option<i32>,
        state: Option<GqlInvitationState>,
    ) -> Result<TenantInvitationList> {
        let auth = require_auth(ctx)?;
        let app_state = ctx.data::<AppState>()?;
        let params = tenant_model::ListTenantInvitations {
            limit: limit.map(i64::from).unwrap_or(20),
            offset: offset.map(i64::from).unwrap_or(0),
            state: parse_invitation_state(state),
        };
        let list = invitations::mine(app_state, &auth, params).await;
        let list = list.map_err(gql_error)?;

        Ok(TenantInvitationList {
            items: list.items.into_iter().map(TenantInvitation::from).collect(),
            total: list.total,
        })
    }
}

#[derive(Default)]
pub struct TenantMutation;

#[Object]
impl TenantMutation {
    async fn create_tenant(&self, ctx: &Context<'_>, input: CreateTenantInput) -> Result<Tenant> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let input = tenant_model::CreateTenant {
            id: parse_optional_id(input.id, "id")?,
            name: input.name,
            alias: input.alias,
            tags: input.tags.unwrap_or_default(),
            attributes: input.attributes.unwrap_or(serde_json::Value::Null),
        };
        let created = service::create(state, &auth, input).await;
        created.map(Into::into).map_err(gql_error)
    }

    async fn update_tenant(
        &self,
        ctx: &Context<'_>,
        id: ID,
        input: UpdateTenantInput,
    ) -> Result<Tenant> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let tenant_id = parse_id(id, "id")?;
        let input = tenant_model::UpdateTenant {
            name: input.name,
            alias: input.alias.into(),
            tags: input.tags,
            attributes: input.attributes,
        };
        let updated = service::update(state, &auth, tenant_id, input).await;
        updated.map(Into::into).map_err(gql_error)
    }

    async fn delete_tenant(&self, ctx: &Context<'_>, id: ID) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(id, "id")?;
        let deleted = service::set_status(state, &auth, id, TenantStatus::Deleted).await;
        deleted.map(|_| true).map_err(gql_error)
    }

    /// Restore a soft-deleted tenant within the retention window. Reactivates the
    /// tenant and un-hides its children automatically; revoked sessions and
    /// certificates are not reinstated, so members must re-authenticate.
    /// Admin-only and audit-logged.
    async fn restore_tenant(&self, ctx: &Context<'_>, id: ID) -> Result<Tenant> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(id, "id")?;
        let restored = service::restore(state, &auth, id).await;
        restored.map(Into::into).map_err(gql_error)
    }

    /// Physically purge an already-soft-deleted tenant and all its data,
    /// bypassing the purge retention window. Deliberate, irreversible, admin-only.
    async fn purge_tenant(&self, ctx: &Context<'_>, id: ID) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(id, "id")?;
        let purged = service::purge(state, &auth, id).await;
        purged.map(|_| true).map_err(gql_error)
    }

    async fn enable_tenant(&self, ctx: &Context<'_>, id: ID) -> Result<Tenant> {
        change_tenant_status(ctx, id, TenantStatus::Active).await
    }

    async fn disable_tenant(&self, ctx: &Context<'_>, id: ID) -> Result<Tenant> {
        change_tenant_status(ctx, id, TenantStatus::Inactive).await
    }

    async fn freeze_tenant(&self, ctx: &Context<'_>, id: ID) -> Result<Tenant> {
        change_tenant_status(ctx, id, TenantStatus::Frozen).await
    }

    async fn create_tenant_invitation(
        &self,
        ctx: &Context<'_>,
        tenant_id: ID,
        input: CreateTenantInvitationInput,
    ) -> Result<TenantInvitation> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let tenant_id = parse_id(tenant_id, "tenantId")?;
        let input = tenant_model::CreateTenantInvitation {
            invitee_user_id: parse_optional_id(input.invitee_user_id, "inviteeUserId")?,
            invitee_email: input.invitee_email,
            roles: input.roles.unwrap_or_default(),
        };
        let created = invitations::create(state, &auth, tenant_id, input).await;
        created.map(Into::into).map_err(gql_error)
    }

    async fn accept_tenant_invitation(&self, ctx: &Context<'_>, tenant_id: ID) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let tenant_id = parse_id(tenant_id, "tenantId")?;
        let accepted = invitations::accept(state, &auth, tenant_id).await;
        accepted.map(|_| true).map_err(gql_error)
    }

    async fn accept_tenant_invitation_token(
        &self,
        ctx: &Context<'_>,
        input: InvitationTokenInput,
    ) -> Result<ID> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let tenant = invitations::accept_token(state, &auth, &input.token).await;
        tenant.map(ID::from).map_err(gql_error)
    }

    async fn reject_tenant_invitation(&self, ctx: &Context<'_>, tenant_id: ID) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let tenant_id = parse_id(tenant_id, "tenantId")?;
        let rejected = invitations::reject(state, &auth, tenant_id).await;
        rejected.map(|_| true).map_err(gql_error)
    }

    async fn revoke_tenant_invitation(
        &self,
        ctx: &Context<'_>,
        tenant_id: ID,
        invitation_id: ID,
    ) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let tenant_id = parse_id(tenant_id, "tenantId")?;
        let invitation_id = parse_id(invitation_id, "invitationId")?;
        let revoked = invitations::revoke(state, &auth, tenant_id, invitation_id).await;
        revoked.map(|_| true).map_err(gql_error)
    }

    async fn remove_tenant_member(
        &self,
        ctx: &Context<'_>,
        tenant_id: ID,
        entity_id: ID,
    ) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let tenant_id = parse_id(tenant_id, "tenantId")?;
        let entity_id = parse_id(entity_id, "entityId")?;
        let result = members::remove(state, &auth, tenant_id, entity_id).await;
        result.map(|_| true).map_err(gql_error)
    }

    async fn add_tenant_member(
        &self,
        ctx: &Context<'_>,
        tenant_id: ID,
        entity_id: ID,
        roles: Option<Vec<String>>,
    ) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let tenant_id = parse_id(tenant_id, "tenantId")?;
        let entity_id = parse_id(entity_id, "entityId")?;
        let result = members::add(state, &auth, tenant_id, entity_id, roles).await;
        result.map(|_| true).map_err(gql_error)
    }

    /// Set the roles an active member holds in the tenant: the app's tenant
    /// roles, by name.
    async fn set_tenant_member_roles(
        &self,
        ctx: &Context<'_>,
        tenant_id: ID,
        entity_id: ID,
        roles: Vec<String>,
    ) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let tenant_id = parse_id(tenant_id, "tenantId")?;
        let entity_id = parse_id(entity_id, "entityId")?;
        let result = members::set_roles(state, &auth, tenant_id, entity_id, roles).await;
        result.map(|_| true).map_err(gql_error)
    }
}

async fn change_tenant_status(ctx: &Context<'_>, id: ID, status: TenantStatus) -> Result<Tenant> {
    let auth = require_auth(ctx)?;
    let state = ctx.data::<AppState>()?;
    let id = parse_id(id, "id")?;
    let changed = service::set_status(state, &auth, id, status).await;
    changed.map(Into::into).map_err(gql_error)
}

#[cfg(test)]
mod tests {
    #[test]
    fn tenant_id_filters_keep_the_frozen_graphql_signature() {
        let schema = crate::graphql::schema_sdl();
        let tenants_field = schema
            .lines()
            .find(|line| line.trim_start().starts_with("tenants("))
            .expect("tenants query field");

        assert!(
            tenants_field.starts_with("\ttenants(id: ID, idContains: String,"),
            "unexpected tenants query signature: {tenants_field}"
        );
        assert!(!tenants_field.contains("tenants(id: String"));
    }
}
