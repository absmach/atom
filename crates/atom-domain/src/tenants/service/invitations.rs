//! Invitations to a tenant: made and revoked by who manages its members,
//! accepted or rejected by the invitee.

use atom_app::atom::MemberChange;
use serde_json::json;
use uuid::Uuid;

use super::{members::require_members, on_tenant};
use crate::{
    audit::AuditMeta,
    auth::AuthContext,
    error::AppError,
    models::tenant::{
        CreateTenantInvitation, ListTenantInvitations, TenantInvitation, TenantInvitationList,
    },
    operation::{audited, callout},
    state::AppState,
    tenants::{email, repo},
};

pub async fn list(
    state: &AppState,
    auth: &AuthContext,
    tenant: Uuid,
    params: ListTenantInvitations,
) -> Result<TenantInvitationList, AppError> {
    callout(state, auth, "tenantInvitations", || {
        json!({
            "tenantId": tenant,
            "state": params.state,
            "limit": params.limit,
            "offset": params.offset,
        })
    })
    .await?;
    require_members(state, auth, tenant, MemberChange::ListInvitations, []).await?;
    repo::list_tenant_invitations(state.pool(), tenant, params).await
}

/// The caller's own invitations, to any tenant.
pub async fn mine(
    state: &AppState,
    auth: &AuthContext,
    params: ListTenantInvitations,
) -> Result<TenantInvitationList, AppError> {
    callout(state, auth, "myTenantInvitations", || {
        json!({
            "state": params.state,
            "limit": params.limit,
            "offset": params.offset,
        })
    })
    .await?;
    in_person(auth)?;
    repo::list_user_invitations(state.pool(), auth.entity_id, params).await
}

/// Invite a person, or invite them again: the new invitation replaces the old
/// one. The email links to the address Atom is configured with. It is sent once
/// the invitation is made, which stands when that fails: the answer says so.
pub async fn create(
    state: &AppState,
    auth: &AuthContext,
    tenant: Uuid,
    input: CreateTenantInvitation,
) -> Result<TenantInvitation, AppError> {
    callout(state, auth, "createTenantInvitation", || {
        json!({ "tenantId": tenant, "input": {
            "inviteeUserId": input.invitee_user_id,
            "inviteeEmail": input.invitee_email,
            "roles": input.roles,
        } })
    })
    .await?;
    let details = json!({ "entity_id": input.invitee_user_id, "roles": input.roles });
    let result = async {
        // Before the work an invitation takes; it is asked again when made.
        let roles = input.roles.clone();
        require_members(state, auth, tenant, MemberChange::Invite, roles).await?;
        let (events, expiry) = (
            state.config.events.enabled(),
            state.config.invitation_expiry_secs,
        );
        repo::create_invitation(state.pool(), events, tenant, auth, input, expiry).await
    }
    .await;
    let meta = on_tenant(auth, tenant, "tenant_invitation.create");
    let created = audited(state, meta, details, result).await?;
    let mut invitation = created.invitation;
    if let (Some(to), Some(token)) = (&created.email, &created.token) {
        let sent = email::send_invitation_email(&state.config, to, token).await;
        invitation.mailed = Some(sent.unwrap_or_else(|err| {
            tracing::warn!(invitation = %invitation.id, "invitation email failed: {err}");
            false
        }));
    }
    Ok(invitation)
}

pub async fn revoke(
    state: &AppState,
    auth: &AuthContext,
    tenant: Uuid,
    invitation: Uuid,
) -> Result<(), AppError> {
    callout(
        state,
        auth,
        "revokeTenantInvitation",
        || json!({ "tenantId": tenant, "invitationId": invitation }),
    )
    .await?;
    let events = state.config.events.enabled();
    let result =
        repo::revoke_invitation_by_id(state.pool(), events, tenant, auth, invitation).await;
    let meta = on_tenant(auth, tenant, "tenant_invitation.revoke");
    audited(state, meta, json!({ "invitation_id": invitation }), result).await
}

/// Join `tenant` with the roles of the caller's invitation to it.
pub async fn accept(state: &AppState, auth: &AuthContext, tenant: Uuid) -> Result<(), AppError> {
    callout(
        state,
        auth,
        "acceptTenantInvitation",
        || json!({ "tenantId": tenant }),
    )
    .await?;
    let events = state.config.events.enabled();
    let result = match in_person(auth) {
        Ok(()) => repo::accept_invitation(state.pool(), events, tenant, auth.entity_id).await,
        Err(refused) => Err(refused),
    };
    let meta = on_tenant(auth, tenant, "tenant_invitation.accept");
    audited(state, meta, json!({}), result).await
}

/// Refuses a scoped token: which tenants its owner is in is no record of the
/// app that a scope could name.
fn in_person(auth: &AuthContext) -> Result<(), AppError> {
    match auth.scoped {
        true => Err(AppError::Forbidden),
        false => Ok(()),
    }
}

/// Join the tenant an emailed `token` invites the caller to. Returns its id.
/// The callout is not sent the token: whoever holds it can join.
pub async fn accept_token(
    state: &AppState,
    auth: &AuthContext,
    token: &str,
) -> Result<Uuid, AppError> {
    callout(state, auth, "acceptTenantInvitationToken", || json!({})).await?;
    let events = state.config.events.enabled();
    let result = match in_person(auth) {
        Ok(()) => repo::accept_invitation_token(state.pool(), events, token, auth.entity_id).await,
        Err(refused) => Err(refused),
    };
    let meta = AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: None,
        target_kind: "tenant",
        target_id: None,
        event: "tenant_invitation.accept",
    };
    audited(state, meta, json!({}), result).await
}

/// Decline the caller's invitation to `tenant`.
pub async fn reject(state: &AppState, auth: &AuthContext, tenant: Uuid) -> Result<(), AppError> {
    callout(
        state,
        auth,
        "rejectTenantInvitation",
        || json!({ "tenantId": tenant }),
    )
    .await?;
    let events = state.config.events.enabled();
    let result = match in_person(auth) {
        Ok(()) => repo::reject_invitation(state.pool(), events, tenant, auth.entity_id).await,
        Err(refused) => Err(refused),
    };
    let meta = on_tenant(auth, tenant, "tenant_invitation.reject");
    audited(state, meta, json!({}), result).await
}
