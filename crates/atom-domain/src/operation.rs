//! What every operation does, whichever API asks for it.

use serde_json::Value;

use crate::{
    audit::{self, AuditEvent, AuditMeta},
    auth::AuthContext,
    callout::{envelope::Actor, CalloutOutcome},
    error::AppError,
    models::enums::AuditOutcome,
    state::AppState,
};

/// The operations every API shares, by their GraphQL names: each asks its own
/// callout, and REST serves it too.
pub const SHARED: [&str; 67] = [
    "tenants",
    "tenant",
    "myTenantRoles",
    "createTenant",
    "updateTenant",
    "deleteTenant",
    "restoreTenant",
    "purgeTenant",
    "enableTenant",
    "disableTenant",
    "freezeTenant",
    "tenantMembers",
    "tenantAssignableEntities",
    "addTenantMember",
    "setTenantMemberRoles",
    "removeTenantMember",
    "tenantInvitations",
    "myTenantInvitations",
    "createTenantInvitation",
    "revokeTenantInvitation",
    "acceptTenantInvitation",
    "acceptTenantInvitationToken",
    "rejectTenantInvitation",
    "entities",
    "entity",
    "createEntity",
    "updateEntity",
    "deleteEntity",
    "restoreEntity",
    "purgeEntity",
    "enableEntity",
    "disableEntity",
    "ownedEntities",
    "addOwnership",
    "removeOwnership",
    "credentials",
    "accessTokens",
    "changeOwnPassword",
    "createPassword",
    "createAccessToken",
    "replaceAccessTokenScopes",
    "revokeAccessToken",
    "createSharedKey",
    "revealSharedKey",
    "revokeCredential",
    "certificates",
    "certificate",
    "issueGeneratedCertificateV2",
    "issueCertificateFromCsrV2",
    "renewCertificateFromCsrV2",
    "renewGeneratedCertificateV2",
    "revokeCertificateV2",
    "revokeEntityCertificates",
    "bulkRevokeCertificates",
    "pkiAuthority",
    "pkiAuthorities",
    "beginTenantAuthorityProvisioning",
    "provisionTenantAuthorityAutomatically",
    "beginAuthorityRetirement",
    "completeAuthorityRetirement",
    "apiEndpoints",
    "apiEndpoint",
    "apiEndpointExecutions",
    "createApiEndpoint",
    "updateApiEndpoint",
    "enableApiEndpoint",
    "disableApiEndpoint",
];

/// Ask the callout configured for the operation `name`, if there is one, with
/// the `args` the operation was given. A refusal is recorded. An operation asks before it does
/// anything, its own checks included.
pub async fn callout(
    state: &AppState,
    auth: &AuthContext,
    name: &str,
    args: impl FnOnce() -> Value,
) -> Result<(), AppError> {
    if state.callouts.operation(name).is_none() {
        return Ok(());
    }
    let actor = Actor::from(auth);
    let asked = state.callouts.check(name, actor, args()).await;
    match asked {
        CalloutOutcome::Allow | CalloutOutcome::NotConfigured => Ok(()),
        CalloutOutcome::Deny {
            reason,
            endpoint_id,
        } => {
            audit_callout_deny(state, auth, name, &endpoint_id, &reason);
            Err(AppError::Denied(format!(
                "callout denied ({endpoint_id}): {reason}"
            )))
        }
    }
}

/// Record that the endpoint `endpoint` refused `operation`.
fn audit_callout_deny(
    state: &AppState,
    auth: &AuthContext,
    operation: &str,
    endpoint: &str,
    reason: &str,
) {
    let pool = state.pool().clone();
    let actor_id = (!auth.entity_id.is_nil()).then_some(auth.entity_id);
    let tenant_id = auth.tenant_id;
    let events_enabled = state.config.events.enabled();
    let details = serde_json::json!({
        "operation": operation,
        "endpoint": endpoint,
        "reason": reason,
    });
    state.background_tasks.spawn(async move {
        audit::write(
            &pool,
            events_enabled,
            AuditEvent {
                actor_entity_id: actor_id,
                tenant_id,
                target_kind: Some("callout"),
                target_id: None,
                event: "callout.deny",
                outcome: AuditOutcome::Deny,
                details,
            },
        )
        .await;
    });
}

/// `result`, recorded as `meta` says when it is a failure. A success is
/// recorded by the change itself, in its transaction.
pub async fn audited<T>(
    state: &AppState,
    meta: AuditMeta<'_>,
    details: Value,
    result: Result<T, AppError>,
) -> Result<T, AppError> {
    if let Err(error) = &result {
        let events_enabled = state.config.events.enabled();
        audit::observe_error(state.pool(), events_enabled, &meta, &details, error).await;
    }
    result
}
