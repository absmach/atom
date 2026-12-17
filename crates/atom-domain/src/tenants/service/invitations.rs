//! Invitations to a tenant: made and revoked by who manages its members,
//! accepted or rejected by the invitee.

use serde_json::json;
use uuid::Uuid;

use super::members::require_members;
use crate::{
    auth::AuthContext,
    error::AppError,
    models::tenant::{
        CreateTenantInvitation, ListTenantInvitations, TenantInvitation, TenantInvitationList,
    },
    operation::callout,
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
    require_members(state, auth, tenant).await?;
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
    repo::list_user_invitations(state.pool(), auth.entity_id, params).await
}

/// Invite a person, or invite them again: the new invitation replaces the old
/// one. The email links to the address Atom is configured with.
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
            "resend": input.resend,
        } })
    })
    .await?;
    require_members(state, auth, tenant).await?;
    let expiry = state.config.invitation_expiry_secs;
    let by = auth.entity_id;
    let created = repo::create_invitation(state.pool(), tenant, by, input, expiry).await?;
    if let (Some(to), Some(token)) = (&created.email, &created.token) {
        email::send_invitation_email(&state.config, to, token).await?;
    }
    Ok(created.invitation)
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
    require_members(state, auth, tenant).await?;
    repo::revoke_invitation_by_id(state.pool(), tenant, invitation).await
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
    repo::accept_invitation(state.pool(), tenant, auth.entity_id).await
}

/// Join the tenant an emailed `token` invites the caller to. Returns its id.
/// The callout is not sent the token: whoever holds it can join.
pub async fn accept_token(
    state: &AppState,
    auth: &AuthContext,
    token: &str,
) -> Result<Uuid, AppError> {
    callout(state, auth, "acceptTenantInvitationToken", || json!({})).await?;
    repo::accept_invitation_token(state.pool(), token, auth.entity_id).await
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
    repo::reject_invitation(state.pool(), tenant, auth.entity_id).await
}
