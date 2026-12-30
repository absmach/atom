//! Running the platform, for every API: the audit trail, credentials nearing
//! expiry, platform roles, status and signing keys. Each operation asks its
//! callout, checks the caller, makes any change with its event, and records
//! a failure.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{
    admin,
    audit::{self, AuditEvent, AuditMeta},
    auth::AuthContext,
    authz::proton::{self, Check},
    error::{db_err, AppError},
    health,
    keys::{self, SigningKeyMetadata},
    models::{
        access::{
            AuditLogResponse, AuditQuery, ExpiringCredentialsQuery, ExpiringCredentialsResponse,
        },
        enums::{AuditOutcome, CredentialKind},
    },
    operation::{audited, callout, graphql_args},
    platform_roles::{self, PlatformRole},
    state::AppState,
};

/// Which audit rows to list.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditFilter {
    pub actor_entity_id: Option<Uuid>,
    pub tenant_id: Option<Uuid>,
    pub target_kind: Option<String>,
    pub target_id: Option<Uuid>,
    pub event: Option<String>,
    pub outcome: Option<AuditOutcome>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

/// Which credentials nearing expiry to list.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpiringFilter {
    /// Within this many days, or expired already (default 30).
    pub days: Option<i64>,
    pub entity_id: Option<Uuid>,
    pub kind: Option<CredentialKind>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

/// Whether a grant or revocation changed anything.
#[derive(Debug, Serialize)]
pub struct Changed {
    pub changed: bool,
}

async fn allowed(
    state: &AppState,
    auth: &AuthContext,
    action: &'static str,
) -> Result<bool, AppError> {
    proton::allowed(state.pool(), auth, Check::platform(auth, action)).await
}

async fn require(
    state: &AppState,
    auth: &AuthContext,
    action: &'static str,
) -> Result<(), AppError> {
    proton::require(state.pool(), auth, Check::platform(auth, action)).await
}

/// The tenants whose audit the caller reads: all, for who reads or manages
/// the platform (`None`); else those it administers, `requested` among them.
async fn audit_tenants(
    state: &AppState,
    auth: &AuthContext,
    requested: Option<Uuid>,
) -> Result<Option<Vec<Uuid>>, AppError> {
    if allowed(state, auth, "read_platform").await?
        || allowed(state, auth, "manage_platform").await?
    {
        return Ok(None);
    }
    // A tenant's audit is for whoever may update the tenant: its admins.
    let tenants = proton::member_tenants_allowing(state.pool(), auth, "update").await?;
    match requested {
        Some(tenant) if tenants.contains(&tenant) => Ok(Some(vec![tenant])),
        Some(_) => Err(AppError::Forbidden),
        None if tenants.is_empty() => Err(AppError::Forbidden),
        None => Ok(Some(tenants)),
    }
}

/// The audit rows the caller may read, newest first.
pub async fn audit_logs(
    state: &AppState,
    auth: &AuthContext,
    filter: AuditFilter,
) -> Result<AuditLogResponse, AppError> {
    callout(state, auth, "auditLogs", || graphql_args(&filter)).await?;
    let tenants = audit_tenants(state, auth, filter.tenant_id).await?;
    let query = AuditQuery {
        actor_entity_id: filter.actor_entity_id,
        tenant_id: filter.tenant_id,
        target_kind: filter.target_kind,
        target_id: filter.target_id,
        event: filter.event,
        outcome: filter.outcome,
        from: filter.from,
        to: filter.to,
        limit: filter.limit.unwrap_or(50),
        offset: filter.offset.unwrap_or(0),
    };
    admin::audit_logs(state.pool(), query, tenants).await
}

/// What happened to an entity, newest first: its most recent 50 audit rows
/// the caller may read.
pub async fn entity_audit_logs(
    state: &AppState,
    auth: &AuthContext,
    entity_id: Uuid,
) -> Result<AuditLogResponse, AppError> {
    let args = || json!({ "entityId": entity_id });
    callout(state, auth, "entityAuditLogs", args).await?;
    let tenants = audit_tenants(state, auth, None).await?;
    let query = AuditQuery {
        actor_entity_id: None,
        tenant_id: None,
        target_kind: Some("entity".into()),
        target_id: Some(entity_id),
        event: None,
        outcome: None,
        from: None,
        to: None,
        limit: 50,
        offset: 0,
    };
    admin::audit_logs(state.pool(), query, tenants).await
}

/// Credentials nearing expiry, or expired already, soonest first.
pub async fn expiring_credentials(
    state: &AppState,
    auth: &AuthContext,
    filter: ExpiringFilter,
) -> Result<ExpiringCredentialsResponse, AppError> {
    callout(state, auth, "expiringCredentials", || graphql_args(&filter)).await?;
    require(state, auth, "manage_platform").await?;
    let query = ExpiringCredentialsQuery {
        days: filter.days.unwrap_or(30),
        entity_id: filter.entity_id,
        kind: filter.kind,
        limit: filter.limit.unwrap_or(50),
        offset: filter.offset.unwrap_or(0),
    };
    admin::expiring_credentials(state.pool(), query).await
}

/// The platform roles held, by `principal` when given. A caller sees its
/// own, unless its token is scoped; seeing anyone's is reading the platform.
pub async fn platform_roles(
    state: &AppState,
    auth: &AuthContext,
    principal: Option<Uuid>,
) -> Result<Vec<PlatformRole>, AppError> {
    let args = || graphql_args(&json!({ "principal_id": principal }));
    callout(state, auth, "platformRoles", args).await?;
    if principal != Some(auth.entity_id) || auth.scoped {
        require(state, auth, "read_platform").await?;
    }
    platform_roles::list(state.pool(), principal).await
}

/// Give `principal` the platform role `role`; changed when it did not hold
/// it already.
pub async fn grant_platform_role(
    state: &AppState,
    auth: &AuthContext,
    principal: Uuid,
    role: String,
) -> Result<Changed, AppError> {
    let args = || json!({ "principalId": principal, "role": role });
    callout(state, auth, "grantPlatformRole", args).await?;
    let result = change_role(state, auth, principal, &role, true).await;
    let meta = AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: None,
        target_kind: "entity",
        target_id: Some(principal),
        event: "platform_role.grant",
    };
    audited(state, meta, json!({ "role": role }), result).await
}

/// Take the platform role `role` from `principal`; changed when it held it.
/// One the bootstrap file provisions changes only there.
pub async fn revoke_platform_role(
    state: &AppState,
    auth: &AuthContext,
    principal: Uuid,
    role: String,
) -> Result<Changed, AppError> {
    let args = || json!({ "principalId": principal, "role": role });
    callout(state, auth, "revokePlatformRole", args).await?;
    let result = change_role(state, auth, principal, &role, false).await;
    let meta = AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: None,
        target_kind: "entity",
        target_id: Some(principal),
        event: "platform_role.revoke",
    };
    audited(state, meta, json!({ "role": role }), result).await
}

async fn change_role(
    state: &AppState,
    auth: &AuthContext,
    principal: Uuid,
    role: &str,
    grant: bool,
) -> Result<Changed, AppError> {
    if !platform_roles::valid_role(role) {
        return Err(AppError::bad_request(
            "a platform role is lowercase letters, digits, `_` and `-`, starting with a letter",
        ));
    }
    require(state, auth, "manage_platform").await?;
    let mut tx = state.begin().await.map_err(db_err)?;
    let changed = match grant {
        true => platform_roles::grant_in_tx(&mut tx, principal, role, None).await,
        false => platform_roles::revoke_in_tx(&mut tx, principal, role).await,
    };
    let changed = match changed {
        Ok(changed) => changed,
        Err(error) => {
            let _ = tx.rollback().await;
            return Err(error);
        }
    };
    let details = json!({ "role": role, "changed": changed });
    let record = match grant {
        true => AuditEvent {
            actor_entity_id: Some(auth.entity_id),
            tenant_id: None,
            target_kind: Some("entity"),
            target_id: Some(principal),
            event: "platform_role.grant",
            outcome: AuditOutcome::Allow,
            details,
        },
        false => AuditEvent {
            actor_entity_id: Some(auth.entity_id),
            tenant_id: None,
            target_kind: Some("entity"),
            target_id: Some(principal),
            event: "platform_role.revoke",
            outcome: AuditOutcome::Allow,
            details,
        },
    };
    let events = state.config.events.enabled();
    audit::commit_with_audit(state.pool(), tx, events, &record).await?;
    Ok(Changed { changed })
}

/// How the platform is: its components, pool, keys, retention and limits.
pub async fn system_status(
    state: &AppState,
    auth: &AuthContext,
) -> Result<health::SystemStatus, AppError> {
    callout(state, auth, "systemStatus", || json!({})).await?;
    require(state, auth, "manage_platform").await?;
    let (_, axum::Json(status)) = health::readiness(state).await;
    Ok(status)
}

/// The signing keys, without their key material.
pub async fn signing_keys(
    state: &AppState,
    auth: &AuthContext,
) -> Result<Vec<SigningKeyMetadata>, AppError> {
    callout(state, auth, "signingKeys", || json!({})).await?;
    require(state, auth, "read_platform").await?;
    keys::list_metadata(state.pool()).await
}

/// Make a new primary signing key; the old one stays to validate tokens it
/// signed.
pub async fn rotate_signing_keys(state: &AppState, auth: &AuthContext) -> Result<(), AppError> {
    callout(state, auth, "rotateSigningKeys", || json!({})).await?;
    let result = async {
        require(state, auth, "rotate_keys").await?;
        let mut tx = state.begin().await.map_err(db_err)?;
        let new_keys = match keys::rotate_in_tx(&mut tx, &state.config.signing_keys).await {
            Ok(new_keys) => new_keys,
            Err(error) => {
                let _ = tx.rollback().await;
                return Err(error);
            }
        };
        let record = AuditEvent {
            actor_entity_id: Some(auth.entity_id),
            tenant_id: None,
            target_kind: Some("signing_key"),
            target_id: None,
            event: "signing_key.rotate",
            outcome: AuditOutcome::Allow,
            details: json!({ "transport": "api" }),
        };
        let events = state.config.events.enabled();
        audit::commit_with_audit(state.pool(), tx, events, &record).await?;
        // Only swap the in-memory key set once the rotation is durably
        // committed: a rolled-back rotation would leave the process signing
        // with a primary key no longer in the database.
        *state.keys.write().await = new_keys;
        Ok(())
    }
    .await;
    let meta = AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: None,
        target_kind: "signing_key",
        target_id: None,
        event: "signing_key.rotate",
    };
    audited(state, meta, json!({ "transport": "api" }), result).await
}
