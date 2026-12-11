use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use super::enums::{AuditOutcome, CredentialKind, CredentialStatus, EntityKind};

#[derive(Debug, Deserialize)]
pub struct AuditQuery {
    pub actor_entity_id: Option<Uuid>,
    pub tenant_id: Option<Uuid>,
    pub target_kind: Option<String>,
    pub target_id: Option<Uuid>,
    pub event: Option<String>,
    pub outcome: Option<AuditOutcome>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    #[serde(default = "default_audit_limit")]
    pub limit: i64,
    #[serde(default)]
    pub offset: i64,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct AuditLogItem {
    pub id: Uuid,
    pub actor_entity_id: Option<Uuid>,
    pub tenant_id: Option<Uuid>,
    pub target_kind: Option<String>,
    pub target_id: Option<Uuid>,
    pub event: String,
    pub outcome: AuditOutcome,
    pub details: Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
pub struct AuditLogResponse {
    pub items: Vec<AuditLogItem>,
    pub total: i64,
}

#[derive(Debug, Deserialize)]
pub struct ExpiringCredentialsQuery {
    #[serde(default = "default_days")]
    pub days: i64,
    pub entity_id: Option<Uuid>,
    pub kind: Option<CredentialKind>,
    #[serde(default = "default_admin_limit")]
    pub limit: i64,
    #[serde(default)]
    pub offset: i64,
}

#[derive(Debug, Serialize)]
pub struct ExpiringCredentialItem {
    pub id: Uuid,
    pub entity_id: Uuid,
    pub entity_name: String,
    pub entity_kind: EntityKind,
    pub kind: CredentialKind,
    pub status: CredentialStatus,
    pub expires_at: DateTime<Utc>,
    pub days_remaining: i64,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
pub struct ExpiringCredentialsResponse {
    pub items: Vec<ExpiringCredentialItem>,
    pub total: i64,
}

fn default_audit_limit() -> i64 {
    50
}

fn default_admin_limit() -> i64 {
    50
}

fn default_days() -> i64 {
    30
}
