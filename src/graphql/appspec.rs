use std::collections::BTreeSet;

use async_graphql::{Context, Enum, InputObject, Object, Result, SimpleObject, ID};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{appspec, auth::Scope, models::enums::ScopeKind, state::AppState};

use super::{
    auth::{gql_error, require_any_capability, require_auth},
    types::{parse_id, parse_optional_id},
};

#[derive(Default)]
pub struct AppSpecQuery;

#[derive(Default)]
pub struct AppSpecMutation;

#[derive(SimpleObject)]
#[graphql(name = "AtomCapabilities")]
pub struct GqlAtomCapabilities {
    pub schema_version: u32,
    pub kernel_version: String,
    pub object_coordination_version: i32,
    pub supported_capabilities: Vec<String>,
    pub configured_oidc_providers: Vec<String>,
    pub smtp_configured: bool,
    pub file_storage_enabled: bool,
    pub events_enabled: bool,
}

impl From<appspec::AtomCapabilities> for GqlAtomCapabilities {
    fn from(value: appspec::AtomCapabilities) -> Self {
        Self {
            schema_version: value.schema_version,
            kernel_version: value.kernel_version,
            object_coordination_version: value.object_coordination_version,
            supported_capabilities: value.supported_capabilities,
            configured_oidc_providers: value.configured_oidc_providers,
            smtp_configured: value.smtp_configured,
            file_storage_enabled: value.file_storage_enabled,
            events_enabled: value.events_enabled,
        }
    }
}

#[derive(SimpleObject)]
#[graphql(name = "ManagedObjectsManifest")]
pub struct GqlManagedObjectsManifest {
    pub profile_ids: Vec<ID>,
    pub profile_version_ids: Vec<ID>,
    pub action_ids: Vec<ID>,
    pub action_assignment_rule_ids: Vec<ID>,
    pub object_group_ids: Vec<ID>,
    pub permission_block_ids: Vec<ID>,
    pub role_ids: Vec<ID>,
    pub role_assignment_ids: Vec<ID>,
    pub default_member_role_ids: Vec<ID>,
    pub api_endpoint_ids: Vec<ID>,
}

impl From<appspec::ManagedObjectsManifest> for GqlManagedObjectsManifest {
    fn from(value: appspec::ManagedObjectsManifest) -> Self {
        Self {
            profile_ids: id_list(value.profile_ids),
            profile_version_ids: id_list(value.profile_version_ids),
            action_ids: id_list(value.action_ids),
            action_assignment_rule_ids: id_list(value.action_assignment_rule_ids),
            object_group_ids: id_list(value.object_group_ids),
            permission_block_ids: id_list(value.permission_block_ids),
            role_ids: id_list(value.role_ids),
            role_assignment_ids: id_list(value.role_assignment_ids),
            default_member_role_ids: id_list(value.default_member_role_ids),
            api_endpoint_ids: id_list(value.api_endpoint_ids),
        }
    }
}

#[derive(SimpleObject)]
#[graphql(name = "AppSpecState")]
pub struct GqlAppSpecState {
    pub app_id: ID,
    pub tenant_id: Option<ID>,
    pub app_key: String,
    pub environment: String,
    pub current_revision: i64,
    pub spec: Value,
    pub spec_sha256: String,
    pub managed_objects: GqlManagedObjectsManifest,
    pub created_by: Option<ID>,
    pub updated_by: Option<ID>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<appspec::AppSpecState> for GqlAppSpecState {
    fn from(value: appspec::AppSpecState) -> Self {
        Self {
            app_id: ID(value.app_id.to_string()),
            tenant_id: value.tenant_id.map(|u| ID(u.to_string())),
            app_key: value.app_key,
            environment: value.environment,
            current_revision: value.current_revision,
            spec: value.spec,
            spec_sha256: value.spec_sha256,
            managed_objects: value.managed_objects.into(),
            created_by: value.created_by.map(|u| ID(u.to_string())),
            updated_by: value.updated_by.map(|u| ID(u.to_string())),
            created_at: value.created_at.to_rfc3339(),
            updated_at: value.updated_at.to_rfc3339(),
        }
    }
}

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(name = "AppSpecPlanAction", rename_items = "snake_case")]
pub enum GqlPlanAction {
    Create,
    Update,
    Noop,
    Remove,
    BlockedIncompatible,
}

impl From<appspec::PlanAction> for GqlPlanAction {
    fn from(value: appspec::PlanAction) -> Self {
        match value {
            appspec::PlanAction::Create => Self::Create,
            appspec::PlanAction::Update => Self::Update,
            appspec::PlanAction::Noop => Self::Noop,
            appspec::PlanAction::Remove => Self::Remove,
            appspec::PlanAction::BlockedIncompatible => Self::BlockedIncompatible,
        }
    }
}

#[derive(SimpleObject)]
#[graphql(name = "AppSpecPlanDiffItem")]
pub struct GqlPlanDiffItem {
    pub action: GqlPlanAction,
    pub resource_kind: String,
    pub key: String,
    pub target_id: Option<ID>,
    pub path: Option<String>,
    pub summary: String,
    pub reason: Option<String>,
    pub affected_count: Option<i64>,
    pub sample_ids: Vec<ID>,
}

impl From<appspec::PlanDiffItem> for GqlPlanDiffItem {
    fn from(value: appspec::PlanDiffItem) -> Self {
        Self {
            action: value.action.into(),
            resource_kind: value.resource_kind,
            key: value.key,
            target_id: value.target_id.map(|u| ID(u.to_string())),
            path: value.path,
            summary: value.summary,
            reason: value.reason,
            affected_count: value.affected_count,
            sample_ids: id_list(value.sample_ids),
        }
    }
}

#[derive(SimpleObject)]
#[graphql(name = "AppSpecPlan")]
pub struct GqlAppSpecPlan {
    pub app_id: ID,
    pub app_key: String,
    pub tenant_id: Option<ID>,
    pub environment: String,
    pub current_revision: i64,
    pub target_revision: i64,
    pub revision_matches: bool,
    pub compatible: bool,
    pub has_changes: bool,
    pub creates: usize,
    pub updates: usize,
    pub noops: usize,
    pub removes: usize,
    pub blocked: usize,
    pub items: Vec<GqlPlanDiffItem>,
    pub spec_sha256: String,
}

impl From<appspec::AppSpecPlan> for GqlAppSpecPlan {
    fn from(value: appspec::AppSpecPlan) -> Self {
        Self {
            app_id: ID(value.app_id.to_string()),
            app_key: value.app_key,
            tenant_id: value.tenant_id.map(|u| ID(u.to_string())),
            environment: value.environment,
            current_revision: value.current_revision,
            target_revision: value.target_revision,
            revision_matches: value.revision_matches,
            compatible: value.compatible,
            has_changes: value.has_changes,
            creates: value.creates,
            updates: value.updates,
            noops: value.noops,
            removes: value.removes,
            blocked: value.blocked,
            items: value.items.into_iter().map(Into::into).collect(),
            spec_sha256: value.spec_sha256,
        }
    }
}

#[derive(SimpleObject)]
#[graphql(name = "AppSpecApplyResult")]
pub struct GqlAppSpecApplyResult {
    pub app_id: ID,
    pub app_key: String,
    pub tenant_id: Option<ID>,
    pub environment: String,
    pub revision: i64,
    pub request_id: ID,
    pub idempotent_replay: bool,
    pub spec_sha256: String,
    pub plan: GqlAppSpecPlan,
    pub applied_at: String,
}

impl From<appspec::AppSpecApplyResult> for GqlAppSpecApplyResult {
    fn from(value: appspec::AppSpecApplyResult) -> Self {
        Self {
            app_id: ID(value.app_id.to_string()),
            app_key: value.app_key,
            tenant_id: value.tenant_id.map(|u| ID(u.to_string())),
            environment: value.environment,
            revision: value.revision,
            request_id: ID(value.request_id.to_string()),
            idempotent_replay: value.idempotent_replay,
            spec_sha256: value.spec_sha256,
            plan: value.plan.into(),
            applied_at: value.applied_at.to_rfc3339(),
        }
    }
}

#[derive(InputObject)]
pub struct PlanAppSpecInput {
    pub spec: Value,
    pub expected_revision: Option<i64>,
    pub allow_destructive: Option<bool>,
}

#[derive(InputObject)]
pub struct ApplyAppSpecInput {
    pub request_id: ID,
    pub spec: Value,
    pub expected_revision: Option<i64>,
    pub allow_destructive: Option<bool>,
}

#[Object]
impl AppSpecQuery {
    async fn atom_capabilities(&self, ctx: &Context<'_>) -> Result<GqlAtomCapabilities> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        auth.require_builder_bearer().map_err(gql_error)?;

        let mut scopes = Vec::new();
        if let Some(tid) = auth.tenant_id {
            scopes.push(Scope::Tenant(tid));
        } else {
            scopes.push(Scope::Platform);
            let grants = auth
                .effective_grants(state.pool())
                .await
                .map_err(gql_error)?;
            let mut tenant_ids = BTreeSet::new();
            for grant in grants.iter() {
                if grant.scope_kind == ScopeKind::Tenant {
                    if let Some(tid) = grant
                        .scope_ref
                        .as_deref()
                        .and_then(|s| Uuid::parse_str(s).ok())
                    {
                        tenant_ids.insert(tid);
                    }
                }
                if let Some(tid) = grant.tenant_boundary {
                    tenant_ids.insert(tid);
                }
            }
            if let Some(ceiling) = auth.ceiling_for(auth.entity_id) {
                for entry in &ceiling.entries {
                    if entry.scope_kind == ScopeKind::Tenant {
                        if let Some(tid) = entry
                            .scope_ref
                            .as_deref()
                            .and_then(|s| Uuid::parse_str(s).ok())
                        {
                            tenant_ids.insert(tid);
                        }
                    }
                    if let Some(tid) = entry.tenant_boundary {
                        tenant_ids.insert(tid);
                    }
                }
            }
            for tid in tenant_ids {
                scopes.push(Scope::Tenant(tid));
            }
        }

        let mut checks = Vec::with_capacity(scopes.len() * 4);
        for scope in &scopes {
            checks.push(("appspec.read", scope.clone()));
            checks.push(("appspec.plan", scope.clone()));
            checks.push(("appspec.apply", scope.clone()));
            checks.push(("manage", scope.clone()));
        }
        require_any_capability(state.pool(), &auth, &checks).await?;

        Ok(appspec::capabilities(&state.config).into())
    }

    async fn app_spec(
        &self,
        ctx: &Context<'_>,
        tenant_id: Option<ID>,
        app_id: Option<ID>,
    ) -> Result<Option<GqlAppSpecState>> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let tenant_id = parse_optional_id(tenant_id, "tenantId")?;
        let app_id = parse_optional_id(app_id, "appId")?;
        appspec::get_appspec(state, &auth, tenant_id, app_id)
            .await
            .map(|opt| opt.map(Into::into))
            .map_err(gql_error)
    }

    async fn plan_app_spec(
        &self,
        ctx: &Context<'_>,
        input: PlanAppSpecInput,
    ) -> Result<GqlAppSpecPlan> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        appspec::plan_appspec(
            state,
            &auth,
            appspec::PlanAppSpecInput {
                spec: input.spec,
                expected_revision: input.expected_revision,
                allow_destructive: input.allow_destructive.unwrap_or(false),
            },
        )
        .await
        .map(Into::into)
        .map_err(gql_error)
    }
}

#[Object]
impl AppSpecMutation {
    async fn apply_app_spec(
        &self,
        ctx: &Context<'_>,
        input: ApplyAppSpecInput,
    ) -> Result<GqlAppSpecApplyResult> {
        let auth = require_auth(ctx)?;
        let state = ctx.data::<AppState>()?;
        let request_id = parse_id(input.request_id, "requestId")?;
        let audit_tenant_id = input
            .spec
            .get("app")
            .and_then(|app| app.get("tenant_id"))
            .and_then(Value::as_str)
            .and_then(|s| Uuid::parse_str(s).ok())
            .or(auth.tenant_id);
        let audit_app_id = input
            .spec
            .get("app")
            .and_then(|app| app.get("id"))
            .and_then(Value::as_str)
            .and_then(|s| Uuid::parse_str(s).ok());

        let result = appspec::apply_appspec(
            state,
            &auth,
            appspec::ApplyAppSpecInput {
                request_id,
                spec: input.spec,
                expected_revision: input.expected_revision,
                allow_destructive: input.allow_destructive.unwrap_or(false),
            },
        )
        .await;

        if let Err(ref err) = result {
            crate::audit::observe_error(
                state.pool(),
                state.config.events.enabled(),
                &crate::audit::AuditMeta {
                    actor_entity_id: Some(auth.entity_id),
                    tenant_id: audit_tenant_id,
                    target_kind: "tenant",
                    target_id: audit_tenant_id.or(audit_app_id),
                    event: "appspec.apply",
                },
                &json!({ "request_id": request_id }),
                err,
            )
            .await;
        }

        result.map(Into::into).map_err(gql_error)
    }
}

fn id_list(ids: Vec<Uuid>) -> Vec<ID> {
    ids.into_iter().map(|u| ID(u.to_string())).collect()
}
