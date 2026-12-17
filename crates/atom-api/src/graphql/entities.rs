use async_graphql::{Context, Object, Result, ID};

use crate::{identity::entities, models::entity as entity_model, state::AppState};

use super::{
    auth::{gql_error, require_auth},
    types::{
        parse_deleted_filter, parse_entity_order, parse_id, parse_optional_entity_kind,
        parse_optional_entity_status, parse_optional_id, parse_sort_dir, CreateEntityInput, Entity,
        EntityList, GqlDeletedFilter, GqlEntityKind, GqlEntityOrderField, GqlEntityStatus,
        GqlSortDir, Ownership, UpdateEntityInput,
    },
};

#[derive(Default)]
pub struct EntityQuery;

#[Object]
impl EntityQuery {
    async fn owned_entities(&self, ctx: &Context<'_>, owner_id: ID) -> Result<Vec<Entity>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let owner = parse_id(owner_id, "ownerId")?;
        let owned = entities::owned(state, &auth, owner)
            .await
            .map_err(gql_error)?;
        Ok(owned.into_iter().map(Entity::from).collect())
    }

    async fn entity(&self, ctx: &Context<'_>, id: ID) -> Result<Entity> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let entity = entities::get(state, &auth, parse_id(id, "id")?).await;
        entity.map(Into::into).map_err(gql_error)
    }

    #[allow(clippy::too_many_arguments)]
    async fn entities(
        &self,
        ctx: &Context<'_>,
        id: Option<String>,
        q: Option<String>,
        kind: Option<GqlEntityKind>,
        external_id: Option<String>,
        tenant_id: Option<ID>,
        status: Option<GqlEntityStatus>,
        deleted: Option<GqlDeletedFilter>,
        order: Option<GqlEntityOrderField>,
        dir: Option<GqlSortDir>,
        limit: Option<i32>,
        offset: Option<i32>,
    ) -> Result<EntityList> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let params = entity_model::ListEntities {
            id,
            q,
            kind: parse_optional_entity_kind(kind),
            external_id,
            tenant_id: parse_optional_id(tenant_id, "tenantId")?,
            status: parse_optional_entity_status(status),
            deleted: parse_deleted_filter(deleted),
            limit: limit.map(i64::from).unwrap_or(20),
            offset: offset.map(i64::from).unwrap_or(0),
            order: parse_entity_order(order),
            dir: parse_sort_dir(dir),
        };
        let list = entities::list(state, &auth, params)
            .await
            .map_err(gql_error)?;
        Ok(EntityList {
            items: list.items.into_iter().map(Entity::from).collect(),
            total: list.total,
        })
    }
}

#[derive(Default)]
pub struct EntityMutation;

#[Object]
impl EntityMutation {
    async fn create_entity(&self, ctx: &Context<'_>, input: CreateEntityInput) -> Result<Entity> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let input = entity_model::CreateEntity {
            id: parse_optional_id(input.id, "id")?,
            kind: parse_optional_entity_kind(input.kind),
            name: input.name,
            alias: input.alias,
            external_id: input.external_id,
            tenant_id: parse_optional_id(input.tenant_id, "tenantId")?,
            attributes: input.attributes.unwrap_or_default(),
        };
        let created = entities::create(state, &auth, input).await;
        created.map(Into::into).map_err(gql_error)
    }

    async fn update_entity(
        &self,
        ctx: &Context<'_>,
        id: ID,
        input: UpdateEntityInput,
    ) -> Result<Entity> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(id, "id")?;
        let input = entity_model::UpdateEntity {
            name: input.name,
            kind: parse_optional_entity_kind(input.kind),
            alias: input.alias.into(),
            external_id: input.external_id.into(),
            tenant_id: parse_optional_id(input.tenant_id, "tenantId")?,
            status: input.status.map(Into::into),
            attributes: input.attributes,
        };
        let updated = entities::update(state, &auth, id, input).await;
        updated.map(Into::into).map_err(gql_error)
    }

    async fn delete_entity(&self, ctx: &Context<'_>, id: ID) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let deleted = entities::delete(state, &auth, parse_id(id, "id")?).await;
        deleted.map(|()| true).map_err(gql_error)
    }

    /// Restore a soft-deleted entity while it is still within the purge
    /// retention window. Reinstates the identity (and frees the access it
    /// carried), so it is platform-admin-only and audit-logged. Revoked
    /// credentials and sessions are not reinstated — the entity must
    /// re-authenticate.
    async fn restore_entity(&self, ctx: &Context<'_>, id: ID) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let restored = entities::restore(state, &auth, parse_id(id, "id")?).await;
        restored.map(|_| true).map_err(gql_error)
    }

    /// Physically purge an already-soft-deleted entity, bypassing the retention
    /// window. Deliberate, irreversible, platform-admin only, and audit-logged.
    async fn purge_entity(&self, ctx: &Context<'_>, id: ID) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let purged = entities::purge(state, &auth, parse_id(id, "id")?).await;
        purged.map(|()| true).map_err(gql_error)
    }

    async fn enable_entity(&self, ctx: &Context<'_>, id: ID) -> Result<Entity> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let enabled = entities::enable(state, &auth, parse_id(id, "id")?).await;
        enabled.map(Into::into).map_err(gql_error)
    }

    async fn disable_entity(&self, ctx: &Context<'_>, id: ID) -> Result<Entity> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let disabled = entities::disable(state, &auth, parse_id(id, "id")?).await;
        disabled.map(Into::into).map_err(gql_error)
    }

    async fn add_ownership(
        &self,
        ctx: &Context<'_>,
        owner_id: ID,
        owned_id: ID,
        relation: Option<String>,
    ) -> Result<Ownership> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let owner = parse_id(owner_id, "ownerId")?;
        let input = entity_model::CreateOwnership {
            owned_id: parse_id(owned_id, "ownedId")?,
            relation: relation.unwrap_or_else(entity_model::default_relation),
        };
        let added = entities::add_ownership(state, &auth, owner, input).await;
        added.map(Into::into).map_err(gql_error)
    }

    async fn remove_ownership(
        &self,
        ctx: &Context<'_>,
        owner_id: ID,
        owned_id: ID,
    ) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let owner = parse_id(owner_id, "ownerId")?;
        let owned = parse_id(owned_id, "ownedId")?;
        let removed = entities::remove_ownership(state, &auth, owner, owned).await;
        removed.map(|()| true).map_err(gql_error)
    }
}
