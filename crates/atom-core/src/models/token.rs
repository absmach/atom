use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::enums::CredentialStatus;

/// What a scoped access token allows: one action (`read`, `create`,
/// `update`, `delete` or one of the app's own) on the records of one of its
/// models, in any tenant or only `tenant_id`, on every record or only
/// `record_id`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccessTokenScope {
    pub model: String,
    pub action: String,
    pub tenant_id: Option<Uuid>,
    pub record_id: Option<Uuid>,
}

/// Response after creating an access token — token shown once, never again.
#[derive(Debug, Serialize)]
pub struct AccessTokenResponse {
    pub credential_id: Uuid,
    pub token: String,
    pub name: String,
    pub description: Option<String>,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize)]
pub struct AccessTokenSummary {
    pub credential_id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub identifier: Option<String>,
    pub status: CredentialStatus,
    /// True when the token allows only its scopes (self-service tokens); false
    /// for provisioned, full-authority API keys.
    pub scoped: bool,
    pub scopes: Vec<AccessTokenScope>,
    pub expires_at: Option<DateTime<Utc>>,
    /// Last successful authentication with this token, stamped at a five-minute
    /// granularity. `None` = never used.
    pub last_used_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    /// `Some("config")` when provisioned from the bootstrap YAML. The UI
    /// renders these read-only; the API rejects revoke and permission-replace
    /// with 409 conflict.
    pub managed_by: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateAccessToken {
    pub name: String,
    pub description: Option<String>,
    pub expires_at: Option<DateTime<Utc>>,
    pub scopes: Vec<AccessTokenScope>,
}

#[derive(Debug, Serialize)]
pub struct SharedKeyResponse {
    pub credential_id: Uuid,
    pub key: String,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateSharedKey {
    pub expires_at: Option<DateTime<Utc>>,
    pub description: Option<String>,
    pub key: Option<String>,
}

/// An access token to create: for the caller, or for `subject_id`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewAccessToken {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
    /// What a scoped token allows.
    #[serde(default)]
    pub scopes: Vec<AccessTokenScope>,
    /// Who the token is for, when not the caller.
    #[serde(default)]
    pub subject_id: Option<Uuid>,
    /// Whether the token allows only its scopes; otherwise it acts with its
    /// owner's full authority and carries none.
    #[serde(default = "scoped_by_default")]
    pub scoped: bool,
}

fn scoped_by_default() -> bool {
    true
}

/// A scoped token's new scopes.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccessTokenScopes {
    pub scopes: Vec<AccessTokenScope>,
}

/// Which access tokens to list: the caller's, or `subject_id`'s.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccessTokenQuery {
    pub subject_id: Option<Uuid>,
    pub status: Option<CredentialStatus>,
    /// Only the apps the person let in, or only the tokens somebody made.
    pub connected: Option<bool>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

/// An entity's new password. Not `Debug`, so that it is never logged.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewPassword {
    pub password: String,
}

/// The caller's password change. Not `Debug`, so that it is never logged.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PasswordChange {
    pub current_password: String,
    pub new_password: String,
}
