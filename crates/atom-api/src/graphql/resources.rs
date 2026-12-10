use async_graphql::{Context, Object, Result, ID};
use serde_json::Value;

use crate::{
    audit,
    auth::Scope,
    authz::{engine, repo as authz_repo, resources as resource_repo},
    error::AppError,
    models::{
        access::AuthorizedObjectIdsQuery,
        enums::DeletedFilter,
        resource::{CreateResource, ListResources, ResourceAttributeQuery, UpdateResource},
    },
    state::AppState,
};

use super::{
    auth::{gql_error, require_any_capability, require_auth, scope_for_tenant},
    types::{
        parse_deleted_filter, parse_id, parse_optional_id, parse_resource_order, parse_sort_dir,
        CreateResourceInput, GqlAttributeValueType, GqlDeletedFilter, GqlResourceOrderField,
        GqlSortDir, Resource, ResourceList, UpdateResourceInput,
    },
};

#[derive(Default)]
pub struct ResourceQuery;

#[Object]
impl ResourceQuery {
    #[graphql(
        deprecation = "Generic resources are retired: declare the model in your app's Cedar schema and use /app; `atom app move` moves existing resources."
    )]
    async fn resource_kinds(
        &self,
        ctx: &Context<'_>,
        tenant_id: Option<ID>,
    ) -> Result<Vec<String>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let tenant_id = parse_optional_id(tenant_id, "tenantId")?;

        authz_repo::authorized_resource_kinds(state.pool(), &auth, auth.entity_id, tenant_id)
            .await
            .map_err(gql_error)
    }

    /// List resources the caller can read.
    /// `attributesIn` matches resources whose top-level attribute equals any of
    /// the listed values: an object mapping a key to a non-empty array of
    /// scalars (any of within a key, all keys must match), ANDed with the other
    /// filters. `orderAttribute` sorts by one top-level attribute instead of
    /// `order`, compared as `orderAttributeType` (TEXT by default); resources
    /// without a usable value sort last in both directions and ties break by
    /// creation time, newest first. TEXT ordering is defined for string
    /// attributes; other JSON types compare by backend-specific rendering.
    #[allow(clippy::too_many_arguments)]
    #[graphql(
        deprecation = "Generic resources are retired: declare the model in your app's Cedar schema and use /app; `atom app move` moves existing resources."
    )]
    async fn resources(
        &self,
        ctx: &Context<'_>,
        q: Option<String>,
        kind: Option<String>,
        tenant_id: Option<ID>,
        attributes_contains: Option<Value>,
        attributes_in: Option<Value>,
        parent_group_id: Option<ID>,
        include_descendants: Option<bool>,
        deleted: Option<GqlDeletedFilter>,
        order: Option<GqlResourceOrderField>,
        order_attribute: Option<String>,
        order_attribute_type: Option<GqlAttributeValueType>,
        dir: Option<GqlSortDir>,
        limit: Option<i32>,
        offset: Option<i32>,
    ) -> Result<ResourceList> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let tenant_id = parse_optional_id(tenant_id, "tenantId")?;
        let parent_group_id = parse_optional_id(parent_group_id, "parentGroupId")?;
        let deleted = parse_deleted_filter(deleted);
        let order = parse_resource_order(order);
        let dir = parse_sort_dir(dir);
        let limit = limit.map(i64::from).unwrap_or(20);
        let offset = offset.map(i64::from).unwrap_or(0);
        let include_descendants = include_descendants.unwrap_or(false);
        let attrs = ResourceAttributeQuery::new(
            order_attribute,
            order_attribute_type.map(Into::into),
            attributes_in,
        )
        .map_err(gql_error)?;

        if deleted != DeletedFilter::Live {
            require_any_capability(state.pool(), &auth, &[("manage", Scope::Platform)]).await?;
            let list = resource_repo::list_resources(
                state.pool(),
                ListResources {
                    q,
                    kind: kind.clone(),
                    tenant_id,
                    attributes_contains,
                    parent_group_id,
                    include_descendants,
                    deleted,
                    limit,
                    offset,
                    order,
                    dir,
                    attrs,
                },
            )
            .await
            .map_err(gql_error)?;
            return Ok(ResourceList {
                items: list.items.into_iter().map(Resource::from).collect(),
                total: list.total,
            });
        }

        let object_type = kind.as_deref().map(|kind| {
            if kind.contains(':') {
                kind.to_string()
            } else {
                format!("resource:{kind}")
            }
        });
        let authorized = authz_repo::authorized_object_ids(
            state.pool(),
            &auth,
            AuthorizedObjectIdsQuery {
                subject_id: auth.entity_id,
                action: "read".to_string(),
                object_kind: "resource".to_string(),
                object_type,
                tenant_id,
                id: None,
                q,
                attributes_contains,
                external_id: None,
                profile_id: None,
                entity_status: None,
                group_type: None,
                parent_group_id,
                include_descendants,
                limit,
                offset,
                entity_order: Default::default(),
                resource_order: order,
                group_order: Default::default(),
                dir,
                resource_attrs: attrs,
            },
        )
        .await
        .map_err(gql_error)?;
        let items = resource_repo::list_resources_by_ids(state.pool(), &authorized.ids)
            .await
            .map_err(gql_error)?;

        Ok(ResourceList {
            items: items.into_iter().map(Resource::from).collect(),
            total: authorized.total,
        })
    }

    #[graphql(
        deprecation = "Generic resources are retired: declare the model in your app's Cedar schema and use /app; `atom app move` moves existing resources."
    )]
    async fn resource(&self, ctx: &Context<'_>, id: ID) -> Result<Resource> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(id, "id")?;
        let resource = resource_repo::get_resource(state.pool(), id)
            .await
            .map_err(gql_error)?;
        // Object read decision via the PDP. `manage` implies `read`, so the caller
        // may read the resource if they can read or manage it.
        if !engine::allows_any(
            state.pool(),
            &auth,
            auth.entity_id,
            "resource",
            id,
            &["read", "manage"],
        )
        .await
        .map_err(gql_error)?
        {
            return Err(gql_error(AppError::Forbidden));
        }
        Ok(resource.into())
    }
}

#[derive(Default)]
pub struct ResourceMutation;

fn resource_update_fields(input: &UpdateResourceInput) -> Vec<&'static str> {
    [
        input.name.is_some().then_some("name"),
        (!matches!(input.alias, async_graphql::MaybeUndefined::Undefined)).then_some("alias"),
        input.profile_id.is_some().then_some("profile_id"),
        input
            .profile_version_id
            .is_some()
            .then_some("profile_version_id"),
        input.attributes.is_some().then_some("attributes"),
    ]
    .into_iter()
    .flatten()
    .collect()
}

#[Object]
impl ResourceMutation {
    #[graphql(
        deprecation = "Generic resources are retired: declare the model in your app's Cedar schema and use /app; `atom app move` moves existing resources."
    )]
    async fn create_resource(
        &self,
        ctx: &Context<'_>,
        input: CreateResourceInput,
    ) -> Result<Resource> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let tenant_id = parse_optional_id(input.tenant_id, "tenantId")?;
        let id = parse_optional_id(input.id, "id")?;
        let profile_id = parse_optional_id(input.profile_id, "profileId")?;
        let profile_version_id = parse_optional_id(input.profile_version_id, "profileVersionId")?;
        let owner_id = parse_optional_id(input.owner_id, "ownerId")?;
        let meta = audit::AuditMeta {
            actor_entity_id: Some(auth.entity_id),
            tenant_id,
            target_kind: "resource",
            target_id: id,
            event: "resource.create",
        };
        let details = serde_json::json!({
            "kind": input.kind,
            "name": input.name,
            "alias": input.alias,
        });

        let result = async {
            crate::auth::require_any_capability(
                state.pool(),
                &auth,
                &[
                    ("manage", scope_for_tenant(tenant_id)),
                    ("write", scope_for_tenant(tenant_id)),
                ],
            )
            .await?;

            resource_repo::create_resource_with_audit(
                state.pool(),
                state.config.events.enabled(),
                Some(auth.entity_id),
                CreateResource {
                    id,
                    kind: input.kind.unwrap_or_default(),
                    profile_id,
                    profile_version_id,
                    name: input.name,
                    alias: input.alias,
                    tenant_id,
                    owner_id,
                    attributes: input.attributes.unwrap_or(serde_json::Value::Null),
                },
            )
            .await
        }
        .await;

        if let Err(ref err) = result {
            audit::observe_error(
                state.pool(),
                state.config.events.enabled(),
                &meta,
                &details,
                err,
            )
            .await;
        }

        result.map(Resource::from).map_err(gql_error)
    }

    #[graphql(
        deprecation = "Generic resources are retired: declare the model in your app's Cedar schema and use /app; `atom app move` moves existing resources."
    )]
    async fn update_resource(
        &self,
        ctx: &Context<'_>,
        id: ID,
        input: UpdateResourceInput,
    ) -> Result<Resource> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(id, "id")?;
        let profile_id = parse_optional_id(input.profile_id.clone(), "profileId")?;
        let profile_version_id =
            parse_optional_id(input.profile_version_id.clone(), "profileVersionId")?;
        let updated_fields = resource_update_fields(&input);
        let meta = audit::AuditMeta {
            actor_entity_id: Some(auth.entity_id),
            tenant_id: None,
            target_kind: "resource",
            target_id: Some(id),
            event: "resource.update",
        };
        let details = serde_json::json!({ "updated_fields": updated_fields });

        let result = async {
            let existing = resource_repo::get_resource(state.pool(), id).await?;
            crate::auth::require_any_capability(
                state.pool(),
                &auth,
                &[
                    ("manage", crate::auth::Scope::Object(id)),
                    ("manage", scope_for_tenant(existing.tenant_id)),
                ],
            )
            .await?;

            resource_repo::update_resource_with_audit(
                state.pool(),
                state.config.events.enabled(),
                Some(auth.entity_id),
                id,
                UpdateResource {
                    name: input.name,
                    alias: input.alias.into(),
                    profile_id,
                    profile_version_id,
                    attributes: input.attributes,
                },
                updated_fields,
            )
            .await
        }
        .await;

        if let Err(ref err) = result {
            audit::observe_error(
                state.pool(),
                state.config.events.enabled(),
                &meta,
                &details,
                err,
            )
            .await;
        }

        result.map(Resource::from).map_err(gql_error)
    }

    #[graphql(
        deprecation = "Generic resources are retired: declare the model in your app's Cedar schema and use /app; `atom app move` moves existing resources."
    )]
    async fn delete_resource(&self, ctx: &Context<'_>, id: ID) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(id, "id")?;
        let meta = audit::AuditMeta {
            actor_entity_id: Some(auth.entity_id),
            tenant_id: None,
            target_kind: "resource",
            target_id: Some(id),
            event: "resource.delete",
        };
        let details = serde_json::json!({});

        let result = async {
            let existing = resource_repo::get_resource(state.pool(), id).await?;
            crate::auth::require_any_capability(
                state.pool(),
                &auth,
                &[
                    ("manage", crate::auth::Scope::Object(id)),
                    ("manage", scope_for_tenant(existing.tenant_id)),
                ],
            )
            .await?;

            resource_repo::delete_resource_with_audit(
                state.pool(),
                state.config.events.enabled(),
                Some(auth.entity_id),
                id,
                Some(auth.entity_id),
            )
            .await
        }
        .await;

        if let Err(ref err) = result {
            audit::observe_error(
                state.pool(),
                state.config.events.enabled(),
                &meta,
                &details,
                err,
            )
            .await;
        }

        result.map(|_| true).map_err(gql_error)
    }

    /// Restore a soft-deleted resource within the retention window. Platform-admin
    /// only and audit-logged.
    #[graphql(
        deprecation = "Generic resources are retired: declare the model in your app's Cedar schema and use /app; `atom app move` moves existing resources."
    )]
    async fn restore_resource(&self, ctx: &Context<'_>, id: ID) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(id, "id")?;
        let meta = audit::AuditMeta {
            actor_entity_id: Some(auth.entity_id),
            tenant_id: None,
            target_kind: "resource",
            target_id: Some(id),
            event: "resource.restore",
        };
        let details = serde_json::json!({});

        let result = async {
            crate::auth::require_any_capability(
                state.pool(),
                &auth,
                &[("manage", Scope::Platform)],
            )
            .await?;
            resource_repo::restore_resource_with_audit(
                state.pool(),
                state.config.events.enabled(),
                Some(auth.entity_id),
                id,
                Some(auth.entity_id),
            )
            .await
        }
        .await;

        if let Err(ref err) = result {
            audit::observe_error(
                state.pool(),
                state.config.events.enabled(),
                &meta,
                &details,
                err,
            )
            .await;
        }

        result.map(|_| true).map_err(gql_error)
    }

    /// Physically purge an already-soft-deleted resource, bypassing the retention
    /// window. Deliberate, irreversible, platform-admin only, and audit-logged.
    #[graphql(
        deprecation = "Generic resources are retired: declare the model in your app's Cedar schema and use /app; `atom app move` moves existing resources."
    )]
    async fn purge_resource(&self, ctx: &Context<'_>, id: ID) -> Result<bool> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let id = parse_id(id, "id")?;
        let meta = audit::AuditMeta {
            actor_entity_id: Some(auth.entity_id),
            tenant_id: None,
            target_kind: "resource",
            target_id: Some(id),
            event: "resource.purge",
        };
        let details = serde_json::json!({});

        let result = async {
            crate::auth::require_any_capability(
                state.pool(),
                &auth,
                &[("manage", Scope::Platform)],
            )
            .await?;
            resource_repo::purge_resource_with_audit(
                state.pool(),
                state.config.events.enabled(),
                Some(auth.entity_id),
                id,
            )
            .await
        }
        .await;

        if let Err(ref err) = result {
            audit::observe_error(
                state.pool(),
                state.config.events.enabled(),
                &meta,
                &details,
                err,
            )
            .await;
        }

        result.map(|_| true).map_err(gql_error)
    }

    /// Add the resource to an object group. Membership is many-to-many, so this
    /// adds to the set rather than replacing it, and re-adding an existing
    /// membership is an idempotent no-op.
    #[graphql(
        deprecation = "Generic resources are retired: declare the model in your app's Cedar schema and use /app; `atom app move` moves existing resources."
    )]
    async fn add_resource_to_object_group(
        &self,
        ctx: &Context<'_>,
        resource_id: ID,
        object_group_id: ID,
    ) -> Result<Resource> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let resource_id = parse_id(resource_id, "resourceId")?;
        let group_id = parse_id(object_group_id, "objectGroupId")?;
        let result = async {
            let resource = resource_repo::get_resource(state.pool(), resource_id).await?;
            crate::auth::require_any_capability(
                state.pool(),
                &auth,
                &[
                    ("manage", crate::auth::Scope::Object(resource_id)),
                    ("write", crate::auth::Scope::Object(resource_id)),
                    ("write", crate::auth::Scope::Object(group_id)),
                    ("manage", scope_for_tenant(resource.tenant_id)),
                    ("write", scope_for_tenant(resource.tenant_id)),
                ],
            )
            .await?;
            authz_repo::add_resource_to_object_group_with_audit(
                state.pool(),
                state.config.events.enabled(),
                Some(auth.entity_id),
                resource_id,
                group_id,
            )
            .await
        }
        .await;
        if let Err(ref err) = result {
            let meta = audit::AuditMeta {
                actor_entity_id: Some(auth.entity_id),
                tenant_id: None,
                target_kind: "resource",
                target_id: Some(resource_id),
                event: "resource.object_group.add",
            };
            let details = serde_json::json!({ "group_id": group_id });
            audit::observe_error(
                state.pool(),
                state.config.events.enabled(),
                &meta,
                &details,
                err,
            )
            .await;
        }
        result.map(Resource::from).map_err(gql_error)
    }

    /// Remove the resource from **one** object group; its other memberships,
    /// and the grants that flow through them, are untouched.
    #[graphql(
        deprecation = "Generic resources are retired: declare the model in your app's Cedar schema and use /app; `atom app move` moves existing resources."
    )]
    async fn remove_resource_from_object_group(
        &self,
        ctx: &Context<'_>,
        resource_id: ID,
        object_group_id: ID,
    ) -> Result<Resource> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let resource_id = parse_id(resource_id, "resourceId")?;
        let group_id = parse_id(object_group_id, "objectGroupId")?;
        let result = async {
            require_resource_group_manage(state, &auth, resource_id).await?;
            authz_repo::remove_resource_from_object_group_with_audit(
                state.pool(),
                state.config.events.enabled(),
                Some(auth.entity_id),
                resource_id,
                group_id,
            )
            .await
        }
        .await;
        if let Err(ref err) = result {
            let meta = audit::AuditMeta {
                actor_entity_id: Some(auth.entity_id),
                tenant_id: None,
                target_kind: "resource",
                target_id: Some(resource_id),
                event: "resource.object_group.remove",
            };
            let details = serde_json::json!({ "group_id": group_id });
            audit::observe_error(
                state.pool(),
                state.config.events.enabled(),
                &meta,
                &details,
                err,
            )
            .await;
        }
        result.map(Resource::from).map_err(gql_error)
    }

    /// Remove the resource from **every** object group it belongs to. Kept
    /// distinct from `removeResourceFromObjectGroup` so "clear the group" can
    /// never be read as either one by accident.
    #[graphql(
        deprecation = "Generic resources are retired: declare the model in your app's Cedar schema and use /app; `atom app move` moves existing resources."
    )]
    async fn clear_resource_object_groups(
        &self,
        ctx: &Context<'_>,
        resource_id: ID,
    ) -> Result<Resource> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let resource_id = parse_id(resource_id, "resourceId")?;
        let result = async {
            require_resource_group_manage(state, &auth, resource_id).await?;
            authz_repo::clear_resource_object_groups_with_audit(
                state.pool(),
                state.config.events.enabled(),
                Some(auth.entity_id),
                resource_id,
            )
            .await
        }
        .await;
        if let Err(ref err) = result {
            let meta = audit::AuditMeta {
                actor_entity_id: Some(auth.entity_id),
                tenant_id: None,
                target_kind: "resource",
                target_id: Some(resource_id),
                event: "resource.object_groups.clear",
            };
            let details = serde_json::json!({});
            audit::observe_error(
                state.pool(),
                state.config.events.enabled(),
                &meta,
                &details,
                err,
            )
            .await;
        }
        result.map(Resource::from).map_err(gql_error)
    }
}

/// Group-membership mutations on a resource need write/manage over the resource
/// itself (or its tenant). Shared by remove-from-one and remove-from-all so the
/// two removal semantics cannot drift apart on authorization.
async fn require_resource_group_manage(
    state: &AppState,
    auth: &crate::auth::AuthContext,
    resource_id: uuid::Uuid,
) -> std::result::Result<(), crate::error::AppError> {
    let resource = resource_repo::get_resource(state.pool(), resource_id).await?;
    crate::auth::require_any_capability(
        state.pool(),
        auth,
        &[
            ("manage", crate::auth::Scope::Object(resource_id)),
            ("write", crate::auth::Scope::Object(resource_id)),
            ("manage", scope_for_tenant(resource.tenant_id)),
            ("write", scope_for_tenant(resource.tenant_id)),
        ],
    )
    .await
}
