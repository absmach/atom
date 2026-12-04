//! Declarative `AppSpec v1` types, deterministic ID derivation, and plan/apply contracts.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::models::enums::{Effect, EntityKind, ObjectKind, SubjectKind};

pub const APPSPEC_SCHEMA_VERSION: u32 = 1;
pub const MANAGED_BY_APPSPEC: &str = "appspec";
pub const KERNEL_VERSION: &str = "1.0";
pub const OBJECT_COORDINATION_VERSION: i32 = 1;

const ATOM_APPSPEC_NAMESPACE: &[u8] = b"atom:appspec:v1:";

fn default_true() -> bool {
    true
}

fn default_collection_status() -> String {
    "active".to_string()
}

fn default_kernel_version() -> String {
    KERNEL_VERSION.to_string()
}

/// Declarative backend specification (`AppSpec v1`) for AI-built applications
/// running on Atom. Unknown fields are strictly rejected so unsupported
/// declarations never fall back silently.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppSpecV1 {
    pub schema_version: u32,
    pub app: AppMetadata,
    #[serde(default)]
    pub capabilities: CapabilityRequirements,
    #[serde(default)]
    pub auth: AppAuthSpec,
    #[serde(default)]
    pub collections: Vec<AppCollectionSpec>,
    #[serde(default)]
    pub actions: Vec<AppActionSpec>,
    #[serde(default)]
    pub action_assignment_rules: Vec<AppAssignmentRuleSpec>,
    #[serde(default)]
    pub object_groups: Vec<AppObjectGroupSpec>,
    #[serde(default)]
    pub permission_blocks: Vec<AppPermissionBlockSpec>,
    #[serde(default)]
    pub roles: Vec<AppRoleSpec>,
    #[serde(default)]
    pub role_assignments: Vec<AppRoleAssignmentSpec>,
    #[serde(default)]
    pub api_endpoints: Vec<AppApiEndpointSpec>,
    #[serde(default)]
    pub secrets: Vec<AppSecretRefSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppMetadata {
    pub id: Uuid,
    pub key: String,
    pub name: String,
    pub environment: AppEnvironment,
    #[serde(default)]
    pub tenant_id: Option<Uuid>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AppEnvironment {
    Development,
    Preview,
    Staging,
    Production,
}

impl AppEnvironment {
    pub fn as_str(self) -> &'static str {
        match self {
            AppEnvironment::Development => "development",
            AppEnvironment::Preview => "preview",
            AppEnvironment::Staging => "staging",
            AppEnvironment::Production => "production",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CapabilityRequirements {
    #[serde(default = "default_kernel_version")]
    pub kernel_version: String,
    #[serde(default)]
    pub required: Vec<String>,
    #[serde(default)]
    pub min_object_coordination_version: Option<i32>,
}

impl Default for CapabilityRequirements {
    fn default() -> Self {
        Self {
            kernel_version: default_kernel_version(),
            required: Vec::new(),
            min_object_coordination_version: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppAuthSpec {
    #[serde(default)]
    pub default_member_roles: Vec<String>,
    #[serde(default)]
    pub required_oauth_providers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppCollectionSpec {
    pub kind: String,
    #[serde(default)]
    pub profile_id: Option<Uuid>,
    #[serde(default)]
    pub profile_key: Option<String>,
    pub display_name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default = "default_true")]
    pub enforced: bool,
    #[serde(default = "default_collection_status")]
    pub status: String,
    pub schema: AppCollectionSchemaSpec,
}

impl AppCollectionSpec {
    pub fn resolved_profile_key(&self) -> &str {
        self.profile_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.kind.trim())
    }

    pub fn resolved_profile_id(&self, tenant_id: Option<Uuid>) -> Uuid {
        self.profile_id.unwrap_or_else(|| {
            deterministic_profile_id(tenant_id, self.kind.trim(), self.resolved_profile_key())
        })
    }

    pub fn resolved_version_id(&self, tenant_id: Option<Uuid>) -> Uuid {
        deterministic_profile_version_id(self.resolved_profile_id(tenant_id), self.schema.version)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppCollectionSchemaSpec {
    pub version: i32,
    pub json_schema: Value,
    #[serde(default)]
    pub ui_schema: Option<Value>,
    #[serde(default = "default_collection_status")]
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppActionSpec {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub applicability: Vec<AppActionApplicabilitySpec>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppActionApplicabilitySpec {
    pub object_kind: ObjectKind,
    #[serde(default)]
    pub object_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppAssignmentRuleSpec {
    pub key: String,
    #[serde(default)]
    pub id: Option<Uuid>,
    pub entity_kind: EntityKind,
    pub action_name: String,
    pub object_kind: ObjectKind,
    #[serde(default)]
    pub object_type: Option<String>,
    pub decision: String,
    #[serde(default)]
    pub is_absolute: bool,
}

impl AppAssignmentRuleSpec {
    pub fn resolved_id(&self, tenant_id: Option<Uuid>) -> Uuid {
        self.id
            .unwrap_or_else(|| deterministic_assignment_rule_id(tenant_id, &self.key))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppObjectGroupSpec {
    pub key: String,
    #[serde(default)]
    pub id: Option<Uuid>,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub parent_key: Option<String>,
    #[serde(default)]
    pub attributes: Option<Value>,
}

impl AppObjectGroupSpec {
    pub fn resolved_id(&self, tenant_id: Option<Uuid>) -> Uuid {
        self.id
            .unwrap_or_else(|| deterministic_object_group_id(tenant_id, &self.key))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppPermissionBlockSpec {
    pub key: String,
    #[serde(default)]
    pub id: Option<Uuid>,
    pub scope: AppScopeSpec,
    pub actions: Vec<String>,
    #[serde(default)]
    pub effect: Effect,
    #[serde(default)]
    pub conditions: Option<Value>,
}

impl AppPermissionBlockSpec {
    pub fn resolved_id(&self, tenant_id: Option<Uuid>) -> Uuid {
        self.id
            .unwrap_or_else(|| deterministic_permission_block_id(tenant_id, &self.key))
    }
}

/// Permission-block scope modes aligned with `bootstrap::ScopeMode`,
/// `Scope::ObjectType` (`resource:<kind>`), and `ScopeKind::Owner`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScopeMode {
    Platform,
    Tenant,
    ObjectKind,
    ObjectType,
    Object,
    Group,
    GroupDirectObjects,
    GroupDescendantObjects,
    GroupChildGroups,
    GroupDescendantGroups,
    Owner,
}

impl ScopeMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ScopeMode::Platform => "platform",
            ScopeMode::Tenant => "tenant",
            ScopeMode::ObjectKind => "object_kind",
            ScopeMode::ObjectType => "object_type",
            ScopeMode::Object => "object",
            ScopeMode::Group => "group",
            ScopeMode::GroupDirectObjects => "group_direct_objects",
            ScopeMode::GroupDescendantObjects => "group_descendant_objects",
            ScopeMode::GroupChildGroups => "group_child_groups",
            ScopeMode::GroupDescendantGroups => "group_descendant_groups",
            ScopeMode::Owner => "owner",
        }
    }

    pub fn is_group(self) -> bool {
        matches!(
            self,
            ScopeMode::Group
                | ScopeMode::GroupDirectObjects
                | ScopeMode::GroupDescendantObjects
                | ScopeMode::GroupChildGroups
                | ScopeMode::GroupDescendantGroups
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppScopeSpec {
    pub mode: ScopeMode,
    #[serde(default)]
    pub tenant_id: Option<Uuid>,
    #[serde(default)]
    pub object_kind: Option<ObjectKind>,
    #[serde(default)]
    pub object_type: Option<String>,
    #[serde(default)]
    pub object_id: Option<Uuid>,
    #[serde(default)]
    pub group_key: Option<String>,
    #[serde(default)]
    pub group_id: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppRoleSpec {
    pub key: String,
    #[serde(default)]
    pub id: Option<Uuid>,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub permission_blocks: Vec<String>,
}

impl AppRoleSpec {
    pub fn resolved_id(&self, tenant_id: Option<Uuid>) -> Uuid {
        self.id
            .unwrap_or_else(|| deterministic_role_id(tenant_id, &self.key))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppRoleAssignmentSpec {
    pub key: String,
    #[serde(default)]
    pub id: Option<Uuid>,
    pub subject_kind: SubjectKind,
    pub subject_id: Uuid,
    pub role: String,
}

impl AppRoleAssignmentSpec {
    pub fn resolved_id(&self, tenant_id: Option<Uuid>) -> Uuid {
        self.id
            .unwrap_or_else(|| deterministic_role_assignment_id(tenant_id, &self.key))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppApiEndpointSpec {
    pub key: String,
    #[serde(default)]
    pub id: Option<Uuid>,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub method: String,
    pub path: String,
    pub operation_kind: String,
    pub graphql: String,
    #[serde(default)]
    pub auth_mode: Option<String>,
    #[serde(default)]
    pub service_entity_id: Option<Uuid>,
    #[serde(default)]
    pub variables_mapping: Option<Value>,
    #[serde(default)]
    pub request_schema: Option<Value>,
    #[serde(default)]
    pub response_mapping: Option<Value>,
    #[serde(default)]
    pub status: Option<String>,
}

impl AppApiEndpointSpec {
    pub fn resolved_id(&self, tenant_id: Option<Uuid>) -> Uuid {
        self.id
            .unwrap_or_else(|| deterministic_api_endpoint_id(tenant_id, &self.key))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppSecretRefSpec {
    pub key: String,
    pub kind: SecretRefKind,
    #[serde(default)]
    pub env_var: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default = "default_true")]
    pub required: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SecretRefKind {
    Env,
    OidcProvider,
    Smtp,
    SigningKey,
}

impl SecretRefKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SecretRefKind::Env => "env",
            SecretRefKind::OidcProvider => "oidc_provider",
            SecretRefKind::Smtp => "smtp",
            SecretRefKind::SigningKey => "signing_key",
        }
    }
}

// ─── Service / API Result Types ──────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtomCapabilities {
    pub schema_version: u32,
    pub kernel_version: String,
    pub object_coordination_version: i32,
    pub supported_capabilities: Vec<String>,
    pub configured_oidc_providers: Vec<String>,
    pub smtp_configured: bool,
    pub file_storage_enabled: bool,
    pub events_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppSpecState {
    pub app_id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub app_key: String,
    pub environment: String,
    pub current_revision: i64,
    pub spec: Value,
    pub spec_sha256: String,
    pub managed_objects: ManagedObjectsManifest,
    pub created_by: Option<Uuid>,
    pub updated_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanAppSpecInput {
    pub spec: Value,
    #[serde(default)]
    pub expected_revision: Option<i64>,
    #[serde(default)]
    pub allow_destructive: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApplyAppSpecInput {
    pub request_id: Uuid,
    pub spec: Value,
    #[serde(default)]
    pub expected_revision: Option<i64>,
    #[serde(default)]
    pub allow_destructive: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanAction {
    Create,
    Update,
    Noop,
    Remove,
    BlockedIncompatible,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanDiffItem {
    pub action: PlanAction,
    pub resource_kind: String,
    pub key: String,
    #[serde(default)]
    pub target_id: Option<Uuid>,
    #[serde(default)]
    pub path: Option<String>,
    pub summary: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub affected_count: Option<i64>,
    #[serde(default)]
    pub sample_ids: Vec<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSpecPlan {
    pub app_id: Uuid,
    pub app_key: String,
    pub tenant_id: Option<Uuid>,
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
    pub items: Vec<PlanDiffItem>,
    pub spec_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSpecApplyResult {
    pub app_id: Uuid,
    pub app_key: String,
    pub tenant_id: Option<Uuid>,
    pub environment: String,
    pub revision: i64,
    pub request_id: Uuid,
    pub idempotent_replay: bool,
    pub spec_sha256: String,
    pub plan: AppSpecPlan,
    pub applied_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ManagedObjectsManifest {
    #[serde(default)]
    pub profile_ids: Vec<Uuid>,
    #[serde(default)]
    pub profile_version_ids: Vec<Uuid>,
    #[serde(default)]
    pub action_ids: Vec<Uuid>,
    #[serde(default)]
    pub action_assignment_rule_ids: Vec<Uuid>,
    #[serde(default)]
    pub object_group_ids: Vec<Uuid>,
    #[serde(default)]
    pub permission_block_ids: Vec<Uuid>,
    #[serde(default)]
    pub role_ids: Vec<Uuid>,
    #[serde(default)]
    pub role_assignment_ids: Vec<Uuid>,
    #[serde(default)]
    pub default_member_role_ids: Vec<Uuid>,
    #[serde(default)]
    pub api_endpoint_ids: Vec<Uuid>,
}

// ─── Deterministic UUIDv5-style Derivation & Digests ─────────────────────────

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, bytes);
    hex::encode(digest.as_ref())
}

fn deterministic_uuid(tenant_id: Option<Uuid>, tag: &str, key: &str) -> Uuid {
    let scope = tenant_id
        .map(|id| id.to_string())
        .unwrap_or_else(|| "platform".to_string());
    let payload = format!(
        "{}{}:{}:{}",
        std::str::from_utf8(ATOM_APPSPEC_NAMESPACE).unwrap_or("atom:appspec:v1:"),
        scope,
        tag,
        key
    );
    let digest = ring::digest::digest(&ring::digest::SHA256, payload.as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest.as_ref()[..16]);
    // Set UUID version 5 (0101xxxx) and RFC 4122 variant (10xxxxxx).
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

pub fn deterministic_profile_id(tenant_id: Option<Uuid>, kind: &str, profile_key: &str) -> Uuid {
    deterministic_uuid(
        tenant_id,
        "profile",
        &format!("{}:{}", kind.trim(), profile_key.trim()),
    )
}

pub fn deterministic_profile_version_id(profile_id: Uuid, version: i32) -> Uuid {
    deterministic_uuid(None, "profile_version", &format!("{profile_id}:v{version}"))
}

pub fn deterministic_action_id(name: &str) -> Uuid {
    deterministic_uuid(None, "action", name.trim())
}

pub fn deterministic_assignment_rule_id(tenant_id: Option<Uuid>, key: &str) -> Uuid {
    deterministic_uuid(tenant_id, "action_assignment_rule", key.trim())
}

pub fn deterministic_object_group_id(tenant_id: Option<Uuid>, key: &str) -> Uuid {
    deterministic_uuid(tenant_id, "object_group", key.trim())
}

pub fn deterministic_permission_block_id(tenant_id: Option<Uuid>, key: &str) -> Uuid {
    deterministic_uuid(tenant_id, "permission_block", key.trim())
}

pub fn deterministic_role_id(tenant_id: Option<Uuid>, key: &str) -> Uuid {
    deterministic_uuid(tenant_id, "role", key.trim())
}

pub fn deterministic_role_assignment_id(tenant_id: Option<Uuid>, key: &str) -> Uuid {
    deterministic_uuid(tenant_id, "role_assignment", key.trim())
}

pub fn deterministic_api_endpoint_id(tenant_id: Option<Uuid>, key: &str) -> Uuid {
    deterministic_uuid(tenant_id, "api_endpoint", key.trim())
}
