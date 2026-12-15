use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::enums::CredentialStatus;

/// What a scoped access token allows: one action (`read`, `create`,
/// `update` or `delete`) on the records of one of the app's models, in any
/// tenant or only `tenant_id`, on every record or only `record_id`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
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
pub struct CreateSharedKey {
    pub expires_at: Option<DateTime<Utc>>,
    pub description: Option<String>,
    pub key: Option<String>,
}
