use async_graphql::{Context, Enum, InputObject, MaybeUndefined, Object, Result, SimpleObject, ID};
use chrono::{DateTime, Utc};
use serde_json::Value;
use uuid::Uuid;

use crate::{
    identity::{repo as identity_repo, service as identity_service},
    models::{
        access as access_model, api_endpoint as api_endpoint_model, entity as entity_model,
        enums::{
            AuditOutcome, CredentialKind, CredentialStatus, DeletedFilter, EntityKind,
            EntityOrderField, EntityStatus, InvitationState, SortDir, TenantOrderField,
            TenantStatus,
        },
        profile as profile_model, refresh_token as refresh_token_model, session as session_model,
        tenant as tenant_model, token as token_model,
    },
    state::AppState,
};

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(name = "EntityKind", rename_items = "snake_case")]
pub enum GqlEntityKind {
    Human,
    Device,
    Service,
    Workload,
    Application,
    Agent,
}

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(name = "EntityStatus", rename_items = "snake_case")]
pub enum GqlEntityStatus {
    Active,
    Inactive,
    Suspended,
}

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(name = "TenantStatus", rename_items = "snake_case")]
pub enum GqlTenantStatus {
    Active,
    Inactive,
    Frozen,
    Deleted,
}

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(name = "DeletedFilter", rename_items = "snake_case")]
pub enum GqlDeletedFilter {
    Live,
    Deleted,
    All,
}

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(name = "SortDir", rename_items = "snake_case")]
pub enum GqlSortDir {
    Asc,
    Desc,
}

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(name = "InvitationState", rename_items = "snake_case")]
pub enum GqlInvitationState {
    Pending,
    Accepted,
    Rejected,
    Revoked,
}

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(name = "EntityOrderField", rename_items = "snake_case")]
pub enum GqlEntityOrderField {
    CreatedAt,
    UpdatedAt,
    Name,
    Username,
    FirstName,
    LastName,
    Email,
    Kind,
    Status,
}

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(name = "TenantOrderField", rename_items = "snake_case")]
pub enum GqlTenantOrderField {
    CreatedAt,
    UpdatedAt,
    Name,
    Alias,
    Status,
}

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(
    name = "CreateActionAssignmentRuleDecision",
    rename_items = "snake_case"
)]
pub enum GqlCreateActionAssignmentRuleDecision {
    Allow,
    Deny,
}

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(name = "CredentialKind", rename_items = "snake_case")]
pub enum GqlCredentialKind {
    Password,
    AccessToken,
    Certificate,
    SharedKey,
}

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(name = "AuditOutcome", rename_items = "snake_case")]
pub enum GqlAuditOutcome {
    Allow,
    Deny,
    Error,
}

pub struct Profile(pub profile_model::Profile);

#[Object]
impl Profile {
    async fn id(&self) -> ID {
        id(self.0.id)
    }

    async fn tenant_id(&self) -> Option<ID> {
        self.0.tenant_id.map(id)
    }

    async fn object_kind(&self) -> &str {
        &self.0.object_kind
    }

    async fn kind(&self) -> &str {
        &self.0.kind
    }

    async fn key(&self) -> &str {
        &self.0.key
    }

    async fn display_name(&self) -> &str {
        &self.0.display_name
    }

    async fn description(&self) -> Option<&str> {
        self.0.description.as_deref()
    }

    async fn status(&self) -> &str {
        &self.0.status
    }

    async fn enforced(&self) -> bool {
        self.0.enforced
    }

    async fn created_at(&self) -> String {
        timestamp(self.0.created_at)
    }

    async fn updated_at(&self) -> Option<String> {
        self.0.updated_at.map(timestamp)
    }
}

pub struct ProfileVersion(pub profile_model::ProfileVersion);

#[Object]
impl ProfileVersion {
    async fn id(&self) -> ID {
        id(self.0.id)
    }

    async fn profile_id(&self) -> ID {
        id(self.0.profile_id)
    }

    async fn version(&self) -> i32 {
        self.0.version
    }

    async fn json_schema(&self) -> &Value {
        &self.0.json_schema
    }

    async fn ui_schema(&self) -> &Value {
        &self.0.ui_schema
    }

    async fn status(&self) -> &str {
        &self.0.status
    }

    async fn created_at(&self) -> String {
        timestamp(self.0.created_at)
    }
}

pub struct Entity(pub entity_model::Entity);

#[Object]
impl Entity {
    async fn revision(&self) -> i64 {
        self.0.revision
    }
    async fn id(&self) -> ID {
        id(self.0.id)
    }

    async fn kind(&self) -> GqlEntityKind {
        GqlEntityKind::from(&self.0.kind)
    }

    async fn profile_id(&self) -> Option<ID> {
        self.0.profile_id.map(id)
    }

    async fn profile_version_id(&self) -> Option<ID> {
        self.0.profile_version_id.map(id)
    }

    async fn name(&self) -> &str {
        &self.0.name
    }

    async fn alias(&self) -> Option<&str> {
        self.0.alias.as_deref()
    }

    /// Identifier assigned outside Atom (serial number, MAC, SKU). Returned
    /// byte-identical to what was stored.
    async fn external_id(&self) -> Option<&str> {
        self.0.external_id.as_deref()
    }

    async fn tenant_id(&self) -> Option<ID> {
        self.0.tenant_id.map(id)
    }

    /// Every object group the entity belongs to. Membership is many-to-many, so
    /// this is a set — there is no single "parent" group.
    async fn object_group_ids(&self, ctx: &Context<'_>) -> Result<Vec<ID>> {
        let state = ctx.data::<AppState>()?;
        identity_repo::get_entity_object_groups(state.pool(), self.0.id)
            .await
            .map(|group_ids| group_ids.into_iter().map(id).collect())
            .map_err(|err| async_graphql::Error::new(err.to_string()))
    }

    async fn status(&self) -> GqlEntityStatus {
        GqlEntityStatus::from(&self.0.status)
    }

    async fn attributes(&self) -> &Value {
        &self.0.attributes
    }

    async fn deleted_at(&self) -> Option<String> {
        self.0.deleted_at.map(timestamp)
    }

    async fn deleted_by(&self) -> Option<ID> {
        self.0.deleted_by.map(id)
    }

    async fn created_at(&self) -> String {
        timestamp(self.0.created_at)
    }

    async fn updated_at(&self) -> Option<String> {
        self.0.updated_at.map(timestamp)
    }

    /// `"config"` when the row was provisioned from the bootstrap YAML.
    /// The UI uses this to disable mutation buttons on config-managed rows.
    async fn managed_by(&self) -> Option<&str> {
        self.0.managed_by.as_deref()
    }
}

pub struct Session(pub session_model::Session);

#[Object]
impl Session {
    async fn id(&self) -> ID {
        id(self.0.id)
    }

    async fn entity_id(&self) -> ID {
        id(self.0.entity_id)
    }

    async fn expires_at(&self) -> String {
        timestamp(self.0.expires_at)
    }

    async fn revoked_at(&self) -> Option<String> {
        self.0.revoked_at.map(timestamp)
    }

    async fn created_at(&self) -> String {
        timestamp(self.0.created_at)
    }
}

pub struct SignupResponse(pub session_model::SignupResponse);

#[Object]
impl SignupResponse {
    async fn entity_id(&self) -> ID {
        id(self.0.entity_id)
    }

    async fn email(&self) -> &str {
        &self.0.email
    }

    async fn verification_required(&self) -> bool {
        self.0.verification_required
    }
}

pub struct LoginResponse(pub session_model::LoginResponse);

#[Object]
impl LoginResponse {
    async fn token(&self) -> &str {
        &self.0.token
    }

    async fn entity_id(&self) -> ID {
        id(self.0.entity_id)
    }

    async fn session_id(&self) -> ID {
        id(self.0.session_id)
    }

    async fn expires_at(&self) -> String {
        timestamp(self.0.expires_at)
    }

    async fn email_verified(&self) -> Option<bool> {
        self.0.email_verified
    }

    async fn verification_required(&self) -> bool {
        self.0.verification_required
    }

    /// Compatibility alias for `token` — always equal to it (issue #100).
    async fn access_token(&self) -> &str {
        &self.0.access_token
    }

    async fn access_token_expires_at(&self) -> String {
        timestamp(self.0.access_token_expires_at)
    }

    /// Plaintext refresh token, shown only in this response. `null` unless
    /// `ATOM_REFRESH_TOKENS_ENABLED=true`.
    async fn refresh_token(&self) -> Option<&str> {
        self.0.refresh_token.as_deref()
    }

    /// Also the refresh-token family's absolute deadline.
    async fn refresh_token_expires_at(&self) -> Option<String> {
        self.0.refresh_token_expires_at.map(timestamp)
    }
}

/// Input for the `refreshToken` mutation (issue #100).
#[derive(InputObject)]
pub struct RefreshTokenInput {
    pub refresh_token: String,
}

pub struct TokenPairResponse(pub refresh_token_model::TokenPairResponse);

#[Object]
impl TokenPairResponse {
    /// Compatibility alias for `accessToken` — always equal to it.
    async fn token(&self) -> &str {
        &self.0.access_token
    }

    async fn access_token(&self) -> &str {
        &self.0.access_token
    }

    async fn refresh_token(&self) -> &str {
        &self.0.refresh_token
    }

    async fn access_token_expires_at(&self) -> String {
        timestamp(self.0.access_token_expires_at)
    }

    async fn refresh_token_expires_at(&self) -> String {
        timestamp(self.0.refresh_token_expires_at)
    }

    async fn entity_id(&self) -> ID {
        id(self.0.entity_id)
    }

    async fn session_id(&self) -> ID {
        id(self.0.session_id)
    }
}

impl From<refresh_token_model::TokenPairResponse> for TokenPairResponse {
    fn from(response: refresh_token_model::TokenPairResponse) -> Self {
        TokenPairResponse(response)
    }
}

pub struct Tenant(pub tenant_model::Tenant);

#[Object]
impl Tenant {
    async fn id(&self) -> ID {
        id(self.0.id)
    }

    async fn name(&self) -> &str {
        &self.0.name
    }

    async fn alias(&self) -> Option<&str> {
        self.0.alias.as_deref()
    }

    async fn status(&self) -> GqlTenantStatus {
        GqlTenantStatus::from(&self.0.status)
    }

    async fn tags(&self) -> &[String] {
        &self.0.tags
    }

    async fn attributes(&self) -> &Value {
        &self.0.attributes
    }

    async fn created_by(&self) -> Option<ID> {
        self.0.created_by.map(id)
    }

    async fn updated_by(&self) -> Option<ID> {
        self.0.updated_by.map(id)
    }

    async fn deleted_at(&self) -> Option<String> {
        self.0.deleted_at.map(timestamp)
    }

    async fn deleted_by(&self) -> Option<ID> {
        self.0.deleted_by.map(id)
    }

    async fn created_at(&self) -> String {
        timestamp(self.0.created_at)
    }

    async fn updated_at(&self) -> Option<String> {
        self.0.updated_at.map(timestamp)
    }

    /// `"config"` when provisioned from the bootstrap YAML.
    async fn managed_by(&self) -> Option<&str> {
        self.0.managed_by.as_deref()
    }
}

pub struct TenantInvitation(pub tenant_model::TenantInvitation);

#[Object]
impl TenantInvitation {
    async fn id(&self) -> ID {
        id(self.0.id)
    }

    async fn tenant_id(&self) -> ID {
        id(self.0.tenant_id)
    }

    async fn invitee_user_id(&self) -> Option<ID> {
        self.0.invitee_user_id.map(id)
    }

    async fn invitee_name(&self) -> Option<&str> {
        self.0.invitee_name.as_deref()
    }

    async fn invitee_email(&self) -> Option<&str> {
        self.0.invitee_email.as_deref()
    }

    async fn invited_by(&self) -> ID {
        id(self.0.invited_by)
    }

    /// The roles the invitee holds in the tenant once it accepts.
    async fn roles(&self) -> &[String] {
        &self.0.roles.0
    }

    async fn accepted_at(&self) -> Option<String> {
        self.0.accepted_at.map(timestamp)
    }

    async fn rejected_at(&self) -> Option<String> {
        self.0.rejected_at.map(timestamp)
    }

    async fn revoked_at(&self) -> Option<String> {
        self.0.revoked_at.map(timestamp)
    }

    async fn created_at(&self) -> String {
        timestamp(self.0.created_at)
    }

    async fn updated_at(&self) -> Option<String> {
        self.0.updated_at.map(timestamp)
    }
}

pub struct ApiEndpoint(pub api_endpoint_model::ApiEndpoint);

#[Object]
impl ApiEndpoint {
    async fn id(&self) -> ID {
        id(self.0.id)
    }

    async fn tenant_id(&self) -> Option<ID> {
        self.0.tenant_id.map(id)
    }

    async fn key(&self) -> &str {
        &self.0.key
    }

    async fn name(&self) -> &str {
        &self.0.name
    }

    async fn description(&self) -> Option<&str> {
        self.0.description.as_deref()
    }

    async fn method(&self) -> &str {
        &self.0.method
    }

    async fn path(&self) -> &str {
        &self.0.path
    }

    async fn operation_kind(&self) -> &str {
        &self.0.operation_kind
    }

    async fn graphql(&self) -> &str {
        &self.0.graphql
    }

    async fn auth_mode(&self) -> &str {
        &self.0.auth_mode
    }

    async fn service_entity_id(&self) -> Option<ID> {
        self.0.service_entity_id.map(id)
    }

    async fn variables_mapping(&self) -> &Value {
        &self.0.variables_mapping
    }

    async fn request_schema(&self) -> &Value {
        &self.0.request_schema
    }

    async fn response_mapping(&self) -> &Value {
        &self.0.response_mapping
    }

    async fn status(&self) -> &str {
        &self.0.status
    }

    async fn created_by(&self) -> Option<ID> {
        self.0.created_by.map(id)
    }

    async fn updated_by(&self) -> Option<ID> {
        self.0.updated_by.map(id)
    }

    async fn created_at(&self) -> String {
        timestamp(self.0.created_at)
    }

    async fn updated_at(&self) -> Option<String> {
        self.0.updated_at.map(timestamp)
    }
}

pub struct ApiEndpointExecution(pub api_endpoint_model::ApiEndpointExecution);

#[Object]
impl ApiEndpointExecution {
    async fn id(&self) -> ID {
        id(self.0.id)
    }

    async fn endpoint_id(&self) -> Option<ID> {
        self.0.endpoint_id.map(id)
    }

    async fn caller_entity_id(&self) -> Option<ID> {
        self.0.caller_entity_id.map(id)
    }

    async fn status(&self) -> &str {
        &self.0.status
    }

    async fn request_summary(&self) -> &Value {
        &self.0.request_summary
    }

    async fn response_summary(&self) -> &Value {
        &self.0.response_summary
    }

    async fn error(&self) -> Option<&str> {
        self.0.error.as_deref()
    }

    async fn created_at(&self) -> String {
        timestamp(self.0.created_at)
    }
}

pub struct Credential(pub CredentialData);

pub struct CredentialData {
    pub id: Uuid,
    pub entity_id: Option<Uuid>,
    pub kind: CredentialKind,
    pub identifier: Option<String>,
    pub status: CredentialStatus,
    pub expires_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub managed_by: Option<String>,
}

#[Object]
impl Credential {
    async fn id(&self) -> ID {
        id(self.0.id)
    }

    async fn entity_id(&self) -> Option<ID> {
        self.0.entity_id.map(id)
    }

    async fn kind(&self) -> GqlCredentialKind {
        GqlCredentialKind::from(&self.0.kind)
    }

    async fn identifier(&self) -> Option<&str> {
        self.0.identifier.as_deref()
    }

    async fn status(&self) -> &'static str {
        credential_status_as_str(&self.0.status)
    }

    async fn expires_at(&self) -> Option<String> {
        self.0.expires_at.map(timestamp)
    }

    async fn created_at(&self) -> String {
        timestamp(self.0.created_at)
    }

    /// `"config"` when the credential was provisioned from the bootstrap YAML.
    /// The UI uses this to render the row read-only.
    async fn managed_by(&self) -> Option<&str> {
        self.0.managed_by.as_deref()
    }
}

pub struct SharedKeyResponse(pub token_model::SharedKeyResponse);

#[Object]
impl SharedKeyResponse {
    async fn credential_id(&self) -> ID {
        id(self.0.credential_id)
    }

    async fn key(&self) -> &str {
        &self.0.key
    }

    async fn expires_at(&self) -> Option<String> {
        self.0.expires_at.map(timestamp)
    }
}

/// One action on the records of one of the app's models that a scoped
/// access token allows: in every tenant or one, on every record or one.
pub struct AccessTokenScope(pub token_model::AccessTokenScope);

#[Object]
impl AccessTokenScope {
    async fn model(&self) -> &str {
        &self.0.model
    }

    async fn action(&self) -> &str {
        &self.0.action
    }

    async fn tenant_id(&self) -> Option<ID> {
        self.0.tenant_id.map(id)
    }

    async fn record_id(&self) -> Option<ID> {
        self.0.record_id.map(id)
    }
}

pub struct AccessToken(pub token_model::AccessTokenSummary);

#[Object]
impl AccessToken {
    async fn credential_id(&self) -> ID {
        id(self.0.credential_id)
    }

    async fn name(&self) -> &str {
        &self.0.name
    }

    async fn description(&self) -> Option<&str> {
        self.0.description.as_deref()
    }

    async fn identifier(&self) -> Option<&str> {
        self.0.identifier.as_deref()
    }

    async fn status(&self) -> &'static str {
        credential_status_as_str(&self.0.status)
    }

    async fn scoped(&self) -> bool {
        self.0.scoped
    }

    async fn scopes(&self) -> Vec<AccessTokenScope> {
        self.0
            .scopes
            .iter()
            .cloned()
            .map(AccessTokenScope)
            .collect()
    }

    async fn expires_at(&self) -> Option<String> {
        self.0.expires_at.map(timestamp)
    }

    async fn last_used_at(&self) -> Option<String> {
        self.0.last_used_at.map(timestamp)
    }

    async fn created_at(&self) -> String {
        timestamp(self.0.created_at)
    }

    /// `"config"` when the token was provisioned from the bootstrap YAML.
    /// The UI uses this to render the row read-only.
    async fn managed_by(&self) -> Option<&str> {
        self.0.managed_by.as_deref()
    }
}

pub struct AccessTokenResponse(pub token_model::AccessTokenResponse);

#[Object]
impl AccessTokenResponse {
    async fn credential_id(&self) -> ID {
        id(self.0.credential_id)
    }

    async fn token(&self) -> &str {
        &self.0.token
    }

    async fn name(&self) -> &str {
        &self.0.name
    }

    async fn description(&self) -> Option<&str> {
        self.0.description.as_deref()
    }

    async fn expires_at(&self) -> Option<String> {
        self.0.expires_at.map(timestamp)
    }
}

pub struct Ownership(pub entity_model::Ownership);

#[Object]
impl Ownership {
    async fn owner_id(&self) -> ID {
        id(self.0.owner_id)
    }

    async fn owned_id(&self) -> ID {
        id(self.0.owned_id)
    }

    async fn relation(&self) -> &str {
        &self.0.relation
    }

    async fn created_at(&self) -> String {
        timestamp(self.0.created_at)
    }
}

/// The app's answer to one check.
pub struct AuthzResponse {
    pub allowed: bool,
    pub reason: String,
}

#[Object]
impl AuthzResponse {
    async fn allowed(&self) -> bool {
        self.allowed
    }

    /// Why, in words.
    async fn reason(&self) -> &str {
        &self.reason
    }
}

/// Why the app allows a check or not: its tenant guard, and each allow and
/// deny of the rule with whether it holds. Allowed is the guard, some allow,
/// and no deny.
#[derive(SimpleObject)]
pub struct AuthzExplainResponse {
    pub allowed: bool,
    pub steps: Vec<AuthzExplainStep>,
}

/// One step of an explanation.
#[derive(SimpleObject)]
pub struct AuthzExplainStep {
    /// `guard`, `allow` or `deny`; or `active`, `token`, `caller` when Atom
    /// refuses before asking the rule.
    pub kind: String,
    pub rule: String,
    pub holds: bool,
}

impl From<serde_json::Value> for AuthzExplainResponse {
    fn from(explained: serde_json::Value) -> Self {
        let steps = explained["steps"]
            .as_array()
            .map(|steps| {
                steps
                    .iter()
                    .map(|step| AuthzExplainStep {
                        kind: step["kind"].as_str().unwrap_or_default().to_string(),
                        rule: step["rule"].as_str().unwrap_or_default().to_string(),
                        holds: step["holds"].as_bool().unwrap_or(false),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            allowed: explained["allowed"].as_bool().unwrap_or(false),
            steps,
        }
    }
}

pub struct AuditLog(pub access_model::AuditLogItem);

#[Object]
impl AuditLog {
    async fn id(&self) -> ID {
        id(self.0.id)
    }

    async fn actor_entity_id(&self) -> Option<ID> {
        self.0.actor_entity_id.map(id)
    }

    async fn tenant_id(&self) -> Option<ID> {
        self.0.tenant_id.map(id)
    }

    async fn target_kind(&self) -> Option<&str> {
        self.0.target_kind.as_deref()
    }

    async fn target_id(&self) -> Option<ID> {
        self.0.target_id.map(id)
    }

    async fn event(&self) -> &str {
        &self.0.event
    }

    async fn outcome(&self) -> GqlAuditOutcome {
        GqlAuditOutcome::from(&self.0.outcome)
    }

    async fn details(&self) -> &Value {
        &self.0.details
    }

    async fn created_at(&self) -> String {
        timestamp(self.0.created_at)
    }
}

#[derive(InputObject)]
pub struct LoginInput {
    pub identifier: String,
    pub secret: String,
    pub tenant_id: Option<ID>,
    pub tenant_alias: Option<String>,
    #[graphql(default = "password")]
    pub kind: String,
}

#[derive(InputObject)]
pub struct SignupInput {
    pub name: String,
    pub email: String,
    pub password: String,
    #[graphql(default)]
    pub attributes: async_graphql::Json<serde_json::Value>,
}

#[derive(InputObject)]
pub struct CreateProfileInput {
    pub tenant_id: Option<ID>,
    pub object_kind: String,
    pub kind: String,
    pub key: String,
    pub display_name: String,
    pub description: Option<String>,
    pub status: Option<String>,
    pub enforced: Option<bool>,
}

#[derive(InputObject)]
pub struct CreateProfileVersionInput {
    pub version: i32,
    pub json_schema: Option<Value>,
    pub ui_schema: Option<Value>,
    pub status: Option<String>,
}

#[derive(InputObject)]
pub struct UpdateProfileInput {
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub status: Option<String>,
    pub enforced: Option<bool>,
}

// Status only — jsonSchema/uiSchema stay immutable once a version is created,
// since a bound entity's writes validate against exactly the schema its
// version had at bind time. Retargeting that schema out from under it would
// silently change what already-bound entities are allowed to write.
#[derive(InputObject)]
pub struct UpdateProfileVersionInput {
    pub status: Option<String>,
}

#[derive(InputObject)]
pub struct CreateEntityInput {
    pub id: Option<ID>,
    pub profile_id: Option<ID>,
    pub profile_version_id: Option<ID>,
    pub kind: Option<GqlEntityKind>,
    pub name: String,
    pub alias: Option<String>,
    /// Identifier assigned outside Atom (serial number, MAC, SKU). Opaque and
    /// unvalidated, case-sensitive, trimmed, unique per tenant among live
    /// entities.
    pub external_id: Option<String>,
    pub tenant_id: Option<ID>,
    pub attributes: Option<Value>,
}

#[derive(InputObject)]
pub struct UpdateEntityInput {
    pub name: Option<String>,
    pub kind: Option<GqlEntityKind>,
    pub alias: MaybeUndefined<String>,
    /// Omit to leave unchanged, or pass `null` to clear.
    pub external_id: MaybeUndefined<String>,
    pub tenant_id: Option<ID>,
    pub profile_id: Option<ID>,
    pub profile_version_id: Option<ID>,
    pub status: Option<GqlEntityStatus>,
    pub attributes: Option<Value>,
}

#[derive(InputObject)]
pub struct CreateTenantInput {
    pub id: Option<ID>,
    pub name: String,
    pub alias: Option<String>,
    pub tags: Option<Vec<String>>,
    pub attributes: Option<Value>,
}

#[derive(InputObject)]
pub struct UpdateTenantInput {
    pub name: Option<String>,
    pub alias: MaybeUndefined<String>,
    pub tags: Option<Vec<String>>,
    pub attributes: Option<Value>,
}

#[derive(InputObject)]
pub struct CreateTenantInvitationInput {
    pub invitee_user_id: Option<ID>,
    pub invitee_email: Option<String>,
    /// The roles the invitee will hold in the tenant: the app's tenant roles.
    pub roles: Option<Vec<String>>,
    pub resend: Option<bool>,
    pub redirect_url: Option<String>,
}

#[derive(InputObject)]
pub struct InvitationTokenInput {
    pub token: String,
}

#[derive(InputObject)]
pub struct CreateApiEndpointInput {
    pub tenant_id: Option<ID>,
    pub key: String,
    pub name: String,
    pub description: Option<String>,
    pub method: String,
    pub path: String,
    pub operation_kind: String,
    pub graphql: String,
    pub auth_mode: Option<String>,
    pub service_entity_id: Option<ID>,
    pub variables_mapping: Option<Value>,
    pub request_schema: Option<Value>,
    pub response_mapping: Option<Value>,
    pub status: Option<String>,
}

#[derive(InputObject)]
pub struct UpdateApiEndpointInput {
    pub key: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub method: Option<String>,
    pub path: Option<String>,
    pub operation_kind: Option<String>,
    pub graphql: Option<String>,
    pub auth_mode: Option<String>,
    pub service_entity_id: Option<ID>,
    pub variables_mapping: Option<Value>,
    pub request_schema: Option<Value>,
    pub response_mapping: Option<Value>,
    pub status: Option<String>,
}

#[derive(InputObject)]
pub struct CreateAccessTokenInput {
    pub name: String,
    pub description: Option<String>,
    pub expires_at: Option<String>,
    /// What a scoped token allows: `Model:action` on the app's records.
    #[graphql(default)]
    pub scopes: Vec<AccessTokenScopeInput>,
    /// Mint the token for another subject (delegated). Omitted or equal to the
    /// caller = self-service. A different subject requires an unscoped caller with
    /// credential management over the target; the token still allows only what
    /// the target may do.
    pub subject_id: Option<ID>,
    /// Whether the token allows only its `scopes`. Defaults to `true`. `false`
    /// mints an *unscoped* token that acts with the owner's full authority and
    /// must be sent with no scopes. Minting an unscoped token requires
    /// credential-management authority over the owner.
    pub scoped: Option<bool>,
}

/// One scope of an access token: `action` (`read`, `create`, `update` or
/// `delete`) on the records of the app's `model`, only in `tenantId` and only
/// on the record `recordId` when given.
#[derive(InputObject)]
pub struct AccessTokenScopeInput {
    pub model: String,
    pub action: String,
    pub tenant_id: Option<ID>,
    pub record_id: Option<ID>,
}

#[derive(InputObject)]
pub struct CreateSharedKeyInput {
    pub expires_at: Option<String>,
    pub description: Option<String>,
    pub key: Option<String>,
}

/// One check: may `subjectId` do `action` on record `id` of the app's
/// `model`, in `tenantId`?
#[derive(InputObject)]
pub struct AuthzCheckInput {
    pub subject_id: ID,
    pub model: String,
    pub id: ID,
    pub action: String,
    /// The tenant the request is in; without one, only records outside any
    /// tenant are reached.
    pub tenant_id: Option<ID>,
    /// The request attributes the app declares on the action, as an object
    /// of strings.
    pub context: Option<Value>,
}

#[derive(Default)]
pub struct ProfileList {
    pub items: Vec<Profile>,
    pub total: i64,
}

#[Object]
impl ProfileList {
    async fn items(&self) -> &[Profile] {
        &self.items
    }

    async fn total(&self) -> i64 {
        self.total
    }
}

#[derive(Default)]
pub struct EntityList {
    pub items: Vec<Entity>,
    pub total: i64,
}

#[Object]
impl EntityList {
    async fn items(&self) -> &[Entity] {
        &self.items
    }

    async fn total(&self) -> i64 {
        self.total
    }
}

#[derive(Default)]
pub struct TenantList {
    pub items: Vec<Tenant>,
    pub total: i64,
}

#[Object]
impl TenantList {
    async fn items(&self) -> &[Tenant] {
        &self.items
    }

    async fn total(&self) -> i64 {
        self.total
    }
}

#[derive(Default)]
pub struct TenantInvitationList {
    pub items: Vec<TenantInvitation>,
    pub total: i64,
}

#[Object]
impl TenantInvitationList {
    async fn items(&self) -> &[TenantInvitation] {
        &self.items
    }

    async fn total(&self) -> i64 {
        self.total
    }
}

#[derive(Default)]
pub struct ApiEndpointList {
    pub items: Vec<ApiEndpoint>,
    pub total: i64,
}

#[Object]
impl ApiEndpointList {
    async fn items(&self) -> &[ApiEndpoint] {
        &self.items
    }

    async fn total(&self) -> i64 {
        self.total
    }
}

#[derive(Default)]
pub struct ApiEndpointExecutionList {
    pub items: Vec<ApiEndpointExecution>,
    pub total: i64,
}

#[Object]
impl ApiEndpointExecutionList {
    async fn items(&self) -> &[ApiEndpointExecution] {
        &self.items
    }

    async fn total(&self) -> i64 {
        self.total
    }
}

#[derive(Default)]
pub struct CredentialList {
    pub items: Vec<Credential>,
    pub total: i64,
}

#[derive(Default)]
pub struct AccessTokenList {
    pub items: Vec<AccessToken>,
    pub total: i64,
}

#[derive(Default, SimpleObject)]
pub struct AuthorizedObjectIdList {
    pub ids: Vec<ID>,
    /// Pass as `after` for the next page; none when this page is the last.
    pub next_after: Option<ID>,
}

/// Which records of the app's `model` may `subjectId` do `action` on, in
/// `tenantId`?
#[derive(InputObject)]
pub struct AuthorizedObjectIdsInput {
    pub subject_id: ID,
    pub model: String,
    pub action: String,
    pub tenant_id: Option<ID>,
    /// At most this many ids (default 100, at most 1000).
    pub limit: Option<i32>,
    /// The `nextAfter` of the previous page.
    pub after: Option<ID>,
}

#[derive(Default)]
pub struct AuditLogList {
    pub items: Vec<AuditLog>,
    pub total: i64,
}

#[Object]
impl AuditLogList {
    async fn items(&self) -> &[AuditLog] {
        &self.items
    }

    async fn total(&self) -> i64 {
        self.total
    }
}

#[Object]
impl CredentialList {
    async fn items(&self) -> &[Credential] {
        &self.items
    }

    async fn total(&self) -> i64 {
        self.total
    }
}

#[Object]
impl AccessTokenList {
    async fn items(&self) -> &[AccessToken] {
        &self.items
    }

    async fn total(&self) -> i64 {
        self.total
    }
}

impl From<profile_model::Profile> for Profile {
    fn from(profile: profile_model::Profile) -> Self {
        Profile(profile)
    }
}

impl From<profile_model::ProfileVersion> for ProfileVersion {
    fn from(version: profile_model::ProfileVersion) -> Self {
        ProfileVersion(version)
    }
}

impl From<entity_model::Entity> for Entity {
    fn from(entity: entity_model::Entity) -> Self {
        Entity(entity)
    }
}

impl From<session_model::Session> for Session {
    fn from(session: session_model::Session) -> Self {
        Session(session)
    }
}

impl From<session_model::SignupResponse> for SignupResponse {
    fn from(response: session_model::SignupResponse) -> Self {
        SignupResponse(response)
    }
}

impl From<session_model::LoginResponse> for LoginResponse {
    fn from(response: session_model::LoginResponse) -> Self {
        LoginResponse(response)
    }
}

impl From<tenant_model::Tenant> for Tenant {
    fn from(tenant: tenant_model::Tenant) -> Self {
        Tenant(tenant)
    }
}

impl From<tenant_model::TenantInvitation> for TenantInvitation {
    fn from(invitation: tenant_model::TenantInvitation) -> Self {
        TenantInvitation(invitation)
    }
}

impl From<api_endpoint_model::ApiEndpoint> for ApiEndpoint {
    fn from(endpoint: api_endpoint_model::ApiEndpoint) -> Self {
        ApiEndpoint(endpoint)
    }
}

impl From<api_endpoint_model::ApiEndpointExecution> for ApiEndpointExecution {
    fn from(execution: api_endpoint_model::ApiEndpointExecution) -> Self {
        ApiEndpointExecution(execution)
    }
}

impl From<identity_service::CredentialSummary> for Credential {
    fn from(credential: identity_service::CredentialSummary) -> Self {
        Credential(CredentialData {
            id: credential.id,
            entity_id: None,
            kind: credential.kind,
            identifier: credential.identifier,
            status: credential.status,
            expires_at: credential.expires_at,
            created_at: credential.created_at,
            managed_by: credential.managed_by,
        })
    }
}

impl From<token_model::SharedKeyResponse> for SharedKeyResponse {
    fn from(response: token_model::SharedKeyResponse) -> Self {
        SharedKeyResponse(response)
    }
}

impl From<token_model::AccessTokenSummary> for AccessToken {
    fn from(token: token_model::AccessTokenSummary) -> Self {
        AccessToken(token)
    }
}

impl From<token_model::AccessTokenResponse> for AccessTokenResponse {
    fn from(response: token_model::AccessTokenResponse) -> Self {
        AccessTokenResponse(response)
    }
}

impl From<entity_model::Ownership> for Ownership {
    fn from(ownership: entity_model::Ownership) -> Self {
        Ownership(ownership)
    }
}

impl From<access_model::AuditLogItem> for AuditLog {
    fn from(log: access_model::AuditLogItem) -> Self {
        AuditLog(log)
    }
}

impl From<access_model::ExpiringCredentialItem> for Credential {
    fn from(credential: access_model::ExpiringCredentialItem) -> Self {
        Credential(CredentialData {
            id: credential.id,
            entity_id: Some(credential.entity_id),
            kind: credential.kind,
            identifier: None,
            status: credential.status,
            expires_at: Some(credential.expires_at),
            created_at: credential.created_at,
            // ExpiringCredentialItem is a compliance report of about-to-expire
            // rows; bootstrap credentials have no expiry, so they'll never
            // appear here — leave managed_by as None.
            managed_by: None,
        })
    }
}

pub fn parse_id(value: ID, name: &str) -> async_graphql::Result<Uuid> {
    value
        .as_str()
        .parse()
        .map_err(|_| async_graphql::Error::new(format!("{name} must be a UUID")))
}

pub fn parse_optional_id(value: Option<ID>, name: &str) -> async_graphql::Result<Option<Uuid>> {
    value.map(|id| parse_id(id, name)).transpose()
}

pub fn parse_optional_timestamp(
    value: Option<String>,
    name: &str,
) -> async_graphql::Result<Option<DateTime<Utc>>> {
    value
        .map(|value| {
            DateTime::parse_from_rfc3339(&value)
                .map(|value| value.with_timezone(&Utc))
                .map_err(|_| async_graphql::Error::new(format!("{name} must be RFC3339")))
        })
        .transpose()
}

pub fn parse_optional_entity_kind(value: Option<GqlEntityKind>) -> Option<EntityKind> {
    value.map(EntityKind::from)
}

pub fn parse_optional_entity_status(value: Option<GqlEntityStatus>) -> Option<EntityStatus> {
    value.map(EntityStatus::from)
}

pub fn parse_optional_audit_outcome(value: Option<GqlAuditOutcome>) -> Option<AuditOutcome> {
    value.map(AuditOutcome::from)
}

pub fn parse_optional_credential_kind(value: Option<GqlCredentialKind>) -> Option<CredentialKind> {
    value.map(CredentialKind::from)
}

pub fn parse_optional_tenant_status(value: Option<GqlTenantStatus>) -> Option<TenantStatus> {
    value.map(TenantStatus::from)
}

pub fn parse_deleted_filter(value: Option<GqlDeletedFilter>) -> DeletedFilter {
    value.map(DeletedFilter::from).unwrap_or_default()
}

/// `None` means no filtering (every state), unlike `parse_deleted_filter`
/// which always resolves to a concrete default.
pub fn parse_invitation_state(value: Option<GqlInvitationState>) -> Option<InvitationState> {
    value.map(InvitationState::from)
}

pub fn parse_sort_dir(value: Option<GqlSortDir>) -> SortDir {
    value.map(SortDir::from).unwrap_or_default()
}

pub fn parse_entity_order(value: Option<GqlEntityOrderField>) -> EntityOrderField {
    value.map(EntityOrderField::from).unwrap_or_default()
}

pub fn parse_tenant_order(value: Option<GqlTenantOrderField>) -> TenantOrderField {
    value.map(TenantOrderField::from).unwrap_or_default()
}

impl From<GqlEntityKind> for EntityKind {
    fn from(kind: GqlEntityKind) -> Self {
        match kind {
            GqlEntityKind::Human => EntityKind::Human,
            GqlEntityKind::Device => EntityKind::Device,
            GqlEntityKind::Service => EntityKind::Service,
            GqlEntityKind::Workload => EntityKind::Workload,
            GqlEntityKind::Application => EntityKind::Application,
            GqlEntityKind::Agent => EntityKind::Agent,
        }
    }
}

impl From<&EntityKind> for GqlEntityKind {
    fn from(kind: &EntityKind) -> Self {
        match kind {
            EntityKind::Human => GqlEntityKind::Human,
            EntityKind::Device => GqlEntityKind::Device,
            EntityKind::Service => GqlEntityKind::Service,
            EntityKind::Workload => GqlEntityKind::Workload,
            EntityKind::Application => GqlEntityKind::Application,
            EntityKind::Agent => GqlEntityKind::Agent,
        }
    }
}

impl From<GqlEntityStatus> for EntityStatus {
    fn from(status: GqlEntityStatus) -> Self {
        match status {
            GqlEntityStatus::Active => EntityStatus::Active,
            GqlEntityStatus::Inactive => EntityStatus::Inactive,
            GqlEntityStatus::Suspended => EntityStatus::Suspended,
        }
    }
}

impl From<&EntityStatus> for GqlEntityStatus {
    fn from(status: &EntityStatus) -> Self {
        match status {
            EntityStatus::Active => GqlEntityStatus::Active,
            EntityStatus::Inactive => GqlEntityStatus::Inactive,
            EntityStatus::Suspended => GqlEntityStatus::Suspended,
        }
    }
}

impl From<GqlTenantStatus> for TenantStatus {
    fn from(status: GqlTenantStatus) -> Self {
        match status {
            GqlTenantStatus::Active => TenantStatus::Active,
            GqlTenantStatus::Inactive => TenantStatus::Inactive,
            GqlTenantStatus::Frozen => TenantStatus::Frozen,
            GqlTenantStatus::Deleted => TenantStatus::Deleted,
        }
    }
}

impl From<GqlDeletedFilter> for DeletedFilter {
    fn from(filter: GqlDeletedFilter) -> Self {
        match filter {
            GqlDeletedFilter::Live => DeletedFilter::Live,
            GqlDeletedFilter::Deleted => DeletedFilter::Deleted,
            GqlDeletedFilter::All => DeletedFilter::All,
        }
    }
}

impl From<GqlInvitationState> for InvitationState {
    fn from(state: GqlInvitationState) -> Self {
        match state {
            GqlInvitationState::Pending => InvitationState::Pending,
            GqlInvitationState::Accepted => InvitationState::Accepted,
            GqlInvitationState::Rejected => InvitationState::Rejected,
            GqlInvitationState::Revoked => InvitationState::Revoked,
        }
    }
}

impl From<GqlSortDir> for SortDir {
    fn from(dir: GqlSortDir) -> Self {
        match dir {
            GqlSortDir::Asc => SortDir::Asc,
            GqlSortDir::Desc => SortDir::Desc,
        }
    }
}

impl From<GqlEntityOrderField> for EntityOrderField {
    fn from(field: GqlEntityOrderField) -> Self {
        match field {
            GqlEntityOrderField::CreatedAt => EntityOrderField::CreatedAt,
            GqlEntityOrderField::UpdatedAt => EntityOrderField::UpdatedAt,
            GqlEntityOrderField::Name => EntityOrderField::Name,
            GqlEntityOrderField::Username => EntityOrderField::Username,
            GqlEntityOrderField::FirstName => EntityOrderField::FirstName,
            GqlEntityOrderField::LastName => EntityOrderField::LastName,
            GqlEntityOrderField::Email => EntityOrderField::Email,
            GqlEntityOrderField::Kind => EntityOrderField::Kind,
            GqlEntityOrderField::Status => EntityOrderField::Status,
        }
    }
}

impl From<GqlTenantOrderField> for TenantOrderField {
    fn from(field: GqlTenantOrderField) -> Self {
        match field {
            GqlTenantOrderField::CreatedAt => TenantOrderField::CreatedAt,
            GqlTenantOrderField::UpdatedAt => TenantOrderField::UpdatedAt,
            GqlTenantOrderField::Name => TenantOrderField::Name,
            GqlTenantOrderField::Alias => TenantOrderField::Alias,
            GqlTenantOrderField::Status => TenantOrderField::Status,
        }
    }
}

impl From<&TenantStatus> for GqlTenantStatus {
    fn from(status: &TenantStatus) -> Self {
        match status {
            TenantStatus::Active => GqlTenantStatus::Active,
            TenantStatus::Inactive => GqlTenantStatus::Inactive,
            TenantStatus::Frozen => GqlTenantStatus::Frozen,
            TenantStatus::Deleted => GqlTenantStatus::Deleted,
        }
    }
}

impl From<GqlAuditOutcome> for AuditOutcome {
    fn from(outcome: GqlAuditOutcome) -> Self {
        match outcome {
            GqlAuditOutcome::Allow => AuditOutcome::Allow,
            GqlAuditOutcome::Deny => AuditOutcome::Deny,
            GqlAuditOutcome::Error => AuditOutcome::Error,
        }
    }
}

impl From<&AuditOutcome> for GqlAuditOutcome {
    fn from(outcome: &AuditOutcome) -> Self {
        match outcome {
            AuditOutcome::Allow => GqlAuditOutcome::Allow,
            AuditOutcome::Deny => GqlAuditOutcome::Deny,
            AuditOutcome::Error => GqlAuditOutcome::Error,
        }
    }
}

impl From<GqlCredentialKind> for CredentialKind {
    fn from(kind: GqlCredentialKind) -> Self {
        match kind {
            GqlCredentialKind::Password => CredentialKind::Password,
            GqlCredentialKind::AccessToken => CredentialKind::AccessToken,
            GqlCredentialKind::Certificate => CredentialKind::Certificate,
            GqlCredentialKind::SharedKey => CredentialKind::SharedKey,
        }
    }
}

impl From<&CredentialKind> for GqlCredentialKind {
    fn from(kind: &CredentialKind) -> Self {
        match kind {
            CredentialKind::Password => GqlCredentialKind::Password,
            CredentialKind::AccessToken => GqlCredentialKind::AccessToken,
            CredentialKind::Certificate => GqlCredentialKind::Certificate,
            CredentialKind::SharedKey => GqlCredentialKind::SharedKey,
        }
    }
}

fn credential_status_as_str(status: &CredentialStatus) -> &'static str {
    match status {
        CredentialStatus::Active => "active",
        CredentialStatus::RevocationPending => "revocation_pending",
        CredentialStatus::Revoked => "revoked",
    }
}

fn id(value: Uuid) -> ID {
    ID(value.to_string())
}

fn timestamp(value: DateTime<Utc>) -> String {
    value.to_rfc3339()
}
