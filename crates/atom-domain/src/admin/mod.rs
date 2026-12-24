//! Administrative listings: the audit trail and credentials nearing expiry.
//! Who may see them is decided by the caller (`proton`); these only read.

mod postgres;
mod sqlite;

use crate::{
    db::{on_pool, Database},
    error::{db_err, AppError},
    models::{
        access::{
            AuditLogItem, AuditLogResponse, ExpiringCredentialItem, ExpiringCredentialsQuery,
            ExpiringCredentialsResponse,
        },
        enums::CredentialKind,
    },
};
use chrono::Utc;
use uuid::Uuid;

/// The audit rows matching `params`; with `allowed_tenant_ids`, only those
/// of these tenants.
pub async fn audit_logs(
    pool: &Database,
    params: crate::models::access::AuditQuery,
    allowed_tenant_ids: Option<Vec<Uuid>>,
) -> Result<AuditLogResponse, AppError> {
    on_pool!(pool, audit_logs(params, allowed_tenant_ids))
}

/// Credentials expiring within `params.days`, or expired already.
pub async fn expiring_credentials(
    pool: &Database,
    params: ExpiringCredentialsQuery,
) -> Result<ExpiringCredentialsResponse, AppError> {
    on_pool!(pool, expiring_credentials(params))
}
