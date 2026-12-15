use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum EntityKind {
    Human,
    Device,
    Service,
    Workload,
    Application,
    // Software that reasons and acts, such as an LLM agent calling tools, with
    // an identity of its own. (A plain comment: a doc comment changes the
    // bootstrap schema's shape for the whole enum.)
    Agent,
}

impl EntityKind {
    /// Machine identities authenticate with machine secrets (shared keys, API keys,
    /// certificates) rather than human passwords. Every kind except `Human` is a machine.
    pub fn is_machine(&self) -> bool {
        !matches!(self, EntityKind::Human)
    }
}

#[derive(
    Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, sqlx::Type,
)]
#[sqlx(type_name = "text", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum EntityStatus {
    #[default]
    Active,
    Inactive,
    Suspended,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, sqlx::Type,
)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum CredentialKind {
    Password,
    /// Bearer token credential (`atom_...`). Serves both provisioned "API key" use
    /// (unscoped) and self-service personal tokens (scoped via a permission ceiling).
    AccessToken,
    Certificate,
    SharedKey,
}

impl CredentialKind {
    /// Single authority for which credential kinds an entity kind may hold.
    /// `SharedKey` is a retrievable machine secret and is forbidden for humans;
    /// all other kinds are unrestricted at this layer.
    pub fn allowed_for(&self, entity: &EntityKind) -> bool {
        match self {
            CredentialKind::SharedKey => entity.is_machine(),
            CredentialKind::Password
            | CredentialKind::AccessToken
            | CredentialKind::Certificate => true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum CredentialStatus {
    Active,
    RevocationPending,
    Revoked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum AuditOutcome {
    Allow,
    Deny,
    Error,
}

#[derive(
    Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, sqlx::Type,
)]
#[sqlx(type_name = "text", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum TenantStatus {
    #[default]
    Active,
    Inactive,
    Frozen,
    Deleted,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum DeletedFilter {
    #[default]
    Live,
    Deleted,
    All,
}

/// Filters a tenant invitation list by outcome. Absent (`None`) means no
/// filtering — every invitation regardless of state, matching prior behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InvitationState {
    Pending,
    Accepted,
    Rejected,
    Revoked,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum SortDir {
    Asc,
    #[default]
    Desc,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum EntityOrderField {
    #[default]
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

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum GroupOrderField {
    #[default]
    CreatedAt,
    UpdatedAt,
    Name,
    Status,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum TenantOrderField {
    #[default]
    CreatedAt,
    UpdatedAt,
    Name,
    Alias,
    Status,
}

impl DeletedFilter {
    pub fn as_str(self) -> &'static str {
        match self {
            DeletedFilter::Live => "live",
            DeletedFilter::Deleted => "deleted",
            DeletedFilter::All => "all",
        }
    }
}
