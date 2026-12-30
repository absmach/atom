//! Credential and access-token operations, for every API: each asks its
//! callout, checks the caller, makes the change with its event, and records a
//! failure.

use serde::Serialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::{repo, service};
use crate::{
    audit::{self, AuditEvent, AuditMeta},
    auth::{has_capability_in_scope, scope_for_tenant, AuthContext, Scope},
    authz::proton,
    cache::{invalidate::guarded_mutation, keys, CacheCategory},
    error::{db_err, AppError},
    models::{
        enums::AuditOutcome,
        token::{
            AccessTokenQuery, AccessTokenResponse, AccessTokenScope, AccessTokenSummary,
            CreateAccessToken, CreateSharedKey, NewAccessToken, NewPassword, PasswordChange,
            SharedKeyResponse,
        },
    },
    operation::{audited, callout},
    state::AppState,
};

/// An entity's credentials, without their secrets.
#[derive(Serialize)]
pub struct CredentialList {
    pub items: Vec<service::CredentialSummary>,
    pub total: i64,
}

/// A page of access tokens, and how many there are.
#[derive(Serialize)]
pub struct AccessTokenList {
    pub items: Vec<AccessTokenSummary>,
    pub total: i64,
}

/// Fails unless the caller may manage the credentials of `target`: itself, or
/// an entity it manages, as the app's `manage_credentials` rules decide when
/// the target is one of its callers. Scoped tokens never may. Returns the
/// target's tenant.
pub async fn require_management(
    state: &AppState,
    auth: &AuthContext,
    target: Uuid,
) -> Result<Option<Uuid>, AppError> {
    auth.reject_scoped_credential_management()?;
    let pool = state.pool();
    let entity = repo::get_entity(pool, target).await?;
    if auth.entity_id == target {
        return Ok(entity.tenant_id);
    }
    let tenant = entity.tenant_id;
    let manages = has_capability_in_scope(pool, auth, "manage", Scope::Object(target)).await?
        || has_capability_in_scope(pool, auth, "manage", scope_for_tenant(tenant)).await?;
    let kind = serde_json::to_value(&entity.kind).map_err(|e| AppError::Internal(e.into()))?;
    let allowed = match kind.as_str().and_then(proton::caller_model) {
        None => manages,
        Some(model) => {
            let check = proton::Check {
                kind: "credential",
                subject: auth.entity_id,
                model,
                id: target,
                tenant,
                action: "manage_credentials",
            };
            proton::allowed(pool, auth, check).await?
        }
    };
    if !allowed {
        return Err(AppError::Forbidden);
    }
    Ok(tenant)
}

/// The audit record of `event` on a credential, by the caller.
fn on_credential<'a>(auth: &AuthContext, id: Option<Uuid>, event: &'a str) -> AuditMeta<'a> {
    AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: None,
        target_kind: "credential",
        target_id: id,
        event,
    }
}

/// The audit record of `event` on an entity's credentials, by the caller.
fn on_entity<'a>(auth: &AuthContext, id: Uuid, event: &'a str) -> AuditMeta<'a> {
    AuditMeta {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: None,
        target_kind: "entity",
        target_id: Some(id),
        event,
    }
}

fn without_nulls(mut value: Value) -> Value {
    if let Some(map) = value.as_object_mut() {
        map.retain(|_, value| !value.is_null());
    }
    value
}

fn scope_args(scopes: &[AccessTokenScope]) -> Value {
    let scopes = scopes.iter().map(|scope| {
        without_nulls(json!({
            "model": scope.model,
            "action": scope.action,
            "tenantId": scope.tenant_id,
            "recordId": scope.record_id,
        }))
    });
    Value::Array(scopes.collect())
}

/// An entity's credentials.
pub async fn list(
    state: &AppState,
    auth: &AuthContext,
    entity_id: Uuid,
) -> Result<CredentialList, AppError> {
    callout(
        state,
        auth,
        "credentials",
        || json!({ "entityId": entity_id }),
    )
    .await?;
    require_management(state, auth, entity_id).await?;
    let items = service::list_credentials(state.pool(), entity_id).await?;
    let total = items.len() as i64;
    Ok(CredentialList { items, total })
}

/// The caller's access tokens, or those of `subject_id` when the caller may
/// manage its credentials, so that who provisions a token can follow it.
pub async fn access_tokens(
    state: &AppState,
    auth: &AuthContext,
    query: AccessTokenQuery,
) -> Result<AccessTokenList, AppError> {
    callout(state, auth, "accessTokens", || {
        without_nulls(json!({
            "subjectId": query.subject_id,
            "status": query.status,
            "connected": query.connected,
            "limit": query.limit,
            "offset": query.offset,
        }))
    })
    .await?;
    // Which tokens there are is no record that a scope could name.
    auth.reject_scoped_credential_management()?;
    let owner = query.subject_id.unwrap_or(auth.entity_id);
    if owner != auth.entity_id {
        require_management(state, auth, owner).await?;
    }
    let params = service::ListAccessTokens {
        status: query.status,
        connected: query.connected,
        limit: query.limit.unwrap_or(100),
        offset: query.offset.unwrap_or(0),
    };
    let (items, total) = service::list_access_tokens(state.pool(), owner, params).await?;
    Ok(AccessTokenList { items, total })
}

/// The caller changes its own password, given the current one. Its other
/// sessions end.
pub async fn change_own_password(
    state: &AppState,
    auth: &AuthContext,
    change: PasswordChange,
) -> Result<(), AppError> {
    // No argument: both are passwords.
    callout(state, auth, "changeOwnPassword", || json!({})).await?;
    let meta = AuditMeta {
        tenant_id: auth.tenant_id,
        ..on_credential(auth, None, "credential.create")
    };
    let details = json!({
        "entity_id": auth.entity_id,
        "kind": "password",
        "self_service": true,
    });
    let result = async {
        auth.reject_scoped_credential_management()?;
        let (current, new) = (&change.current_password, &change.new_password);
        service::change_own_password(state, auth, current, new).await
    }
    .await;
    audited(state, meta, details, result).await
}

/// Set an entity's password; the one it had stops working. A caller setting
/// its own may do so only when it has none: changing one takes the current.
pub async fn create_password(
    state: &AppState,
    auth: &AuthContext,
    entity_id: Uuid,
    input: NewPassword,
) -> Result<(), AppError> {
    callout(
        state,
        auth,
        "createPassword",
        || json!({ "entityId": entity_id }),
    )
    .await?;
    let event = "credential.create";
    let details = json!({ "entity_id": entity_id, "kind": "password" });
    let result = async {
        let tenant_id = require_management(state, auth, entity_id).await?;
        let own = entity_id == auth.entity_id;
        let mut tx = state.begin().await.map_err(db_err)?;
        let id = service::set_password_in_tx(&mut tx, entity_id, &input.password, own).await?;
        let record = AuditEvent {
            actor_entity_id: Some(auth.entity_id),
            tenant_id,
            target_kind: Some("credential"),
            target_id: Some(id),
            event: "credential.create",
            outcome: AuditOutcome::Allow,
            details: details.clone(),
        };
        audit::commit_with_audit(state.pool(), tx, state.config.events.enabled(), &record).await
    }
    .await;
    audited(state, on_credential(auth, None, event), details, result).await
}

/// Create an access token, shown once. A scoped token cannot create one, so it
/// cannot make a broader sibling of itself. An unscoped token, or one for
/// another entity, takes managing the owner's credentials.
pub async fn create_access_token(
    state: &AppState,
    auth: &AuthContext,
    input: NewAccessToken,
) -> Result<AccessTokenResponse, AppError> {
    callout(state, auth, "createAccessToken", || {
        json!({ "input": without_nulls(json!({
            "name": input.name,
            "description": input.description,
            "expiresAt": input.expires_at,
            "scopes": scope_args(&input.scopes),
            "subjectId": input.subject_id,
            "scoped": input.scoped,
        })) })
    })
    .await?;
    let owner = input.subject_id.unwrap_or(auth.entity_id);
    let delegated = owner != auth.entity_id;
    let scoped = input.scoped;
    let event = "credential.create";
    let details = json!({
        "entity_id": owner,
        "kind": "access_token",
        "scoped": scoped,
        "delegated": delegated,
        "name": input.name,
    });
    let result = async {
        // Recorded in the owner's tenant, so that a delegated token shows
        // in that tenant's trail.
        let tenant_id = if delegated || !scoped {
            require_management(state, auth, owner).await?
        } else {
            auth.reject_scoped_credential_management()?;
            auth.tenant_id
        };
        let request = CreateAccessToken {
            name: input.name,
            description: input.description,
            expires_at: input.expires_at,
            scopes: input.scopes,
        };
        let keys = &state.config.signing_keys;
        let mut tx = state.begin().await.map_err(db_err)?;
        let token =
            service::create_access_token_in_tx(&mut tx, keys, owner, request, scoped).await?;
        let mut recorded = details.clone();
        recorded["name"] = json!(token.name);
        recorded["credential_id"] = json!(token.credential_id);
        let record = AuditEvent {
            actor_entity_id: Some(auth.entity_id),
            tenant_id,
            target_kind: Some("credential"),
            target_id: Some(token.credential_id),
            event: "credential.create",
            outcome: AuditOutcome::Allow,
            details: recorded,
        };
        audit::commit_with_audit(state.pool(), tx, state.config.events.enabled(), &record).await?;
        Ok(token)
    }
    .await;
    audited(state, on_credential(auth, None, event), details, result).await
}

/// Who a token operation acts for, whether it is delegated, and the tenant to
/// record it in: the owner's own token takes only an unscoped caller; another's
/// takes managing the owner's credentials.
async fn token_owner(
    state: &AppState,
    auth: &AuthContext,
    credential_id: Uuid,
) -> Result<(Uuid, bool, Option<Uuid>), AppError> {
    auth.reject_scoped_credential_management()?;
    let owner = service::access_token_owner(state.pool(), credential_id).await?;
    if owner == auth.entity_id {
        return Ok((owner, false, auth.tenant_id));
    }
    let tenant_id = require_management(state, auth, owner).await?;
    Ok((owner, true, tenant_id))
}

fn token_details(credential_id: Uuid, (owner, delegated, _): (Uuid, bool, Option<Uuid>)) -> Value {
    json!({
        "entity_id": owner,
        "kind": "access_token",
        "delegated": delegated,
        "credential_id": credential_id,
    })
}

/// Replace what a scoped token allows. A scoped token cannot widen any.
pub async fn replace_access_token_scopes(
    state: &AppState,
    auth: &AuthContext,
    credential_id: Uuid,
    scopes: Vec<AccessTokenScope>,
) -> Result<(), AppError> {
    callout(
        state,
        auth,
        "replaceAccessTokenScopes",
        || json!({ "credentialId": credential_id, "scopes": scope_args(&scopes) }),
    )
    .await?;
    let event = "credential.update";
    let result = async {
        let target = token_owner(state, auth, credential_id).await?;
        let mut tx = state.begin().await.map_err(db_err)?;
        service::replace_access_token_scopes_in_tx(&mut tx, target.0, credential_id, scopes)
            .await?;
        let record = AuditEvent {
            actor_entity_id: Some(auth.entity_id),
            tenant_id: target.2,
            target_kind: Some("credential"),
            target_id: Some(credential_id),
            event: "credential.update",
            outcome: AuditOutcome::Allow,
            details: token_details(credential_id, target),
        };
        audit::commit_with_audit(state.pool(), tx, state.config.events.enabled(), &record).await
    }
    .await;
    let details = json!({ "credential_id": credential_id });
    audited(
        state,
        on_credential(auth, Some(credential_id), event),
        details,
        result,
    )
    .await
}

/// Revoke an access token: it stops working at once.
pub async fn revoke_access_token(
    state: &AppState,
    auth: &AuthContext,
    credential_id: Uuid,
) -> Result<(), AppError> {
    let args = || json!({ "credentialId": credential_id });
    callout(state, auth, "revokeAccessToken", args).await?;
    let event = "credential.revoke";
    let result = async {
        let target = token_owner(state, auth, credential_id).await?;
        let key = [keys::credential(credential_id)];
        guarded_mutation(
            state.cache.as_deref(),
            CacheCategory::Credential,
            &key,
            || async {
                let mut tx = state.begin().await.map_err(db_err)?;
                service::revoke_access_token_in_tx(&mut tx, target.0, credential_id).await?;
                let record = AuditEvent {
                    actor_entity_id: Some(auth.entity_id),
                    tenant_id: target.2,
                    target_kind: Some("credential"),
                    target_id: Some(credential_id),
                    event: "credential.revoke",
                    outcome: AuditOutcome::Allow,
                    details: token_details(credential_id, target),
                };
                let events = state.config.events.enabled();
                audit::commit_with_audit(state.pool(), tx, events, &record).await
            },
        )
        .await
    }
    .await;
    let details = json!({ "credential_id": credential_id });
    audited(
        state,
        on_credential(auth, Some(credential_id), event),
        details,
        result,
    )
    .await
}

/// Create a shared key for a device or service, shown now and revealed again
/// on request.
pub async fn create_shared_key(
    state: &AppState,
    auth: &AuthContext,
    entity_id: Uuid,
    input: CreateSharedKey,
) -> Result<SharedKeyResponse, AppError> {
    // The key itself never goes to a callout.
    callout(state, auth, "createSharedKey", || {
        json!({ "entityId": entity_id, "input": without_nulls(json!({
            "expiresAt": input.expires_at,
            "description": input.description,
        })) })
    })
    .await?;
    let event = "credential.create";
    let details = json!({ "kind": "shared_key" });
    let result = async {
        let tenant_id = require_management(state, auth, entity_id).await?;
        let keys = &state.config.signing_keys;
        let mut tx = state.begin().await.map_err(db_err)?;
        let key = service::create_shared_key_in_tx(&mut tx, keys, entity_id, input).await?;
        let record = AuditEvent {
            actor_entity_id: Some(auth.entity_id),
            tenant_id,
            target_kind: Some("entity"),
            target_id: Some(entity_id),
            event: "credential.create",
            outcome: AuditOutcome::Allow,
            details: json!({ "kind": "shared_key", "credential_id": key.credential_id }),
        };
        audit::commit_with_audit(state.pool(), tx, state.config.events.enabled(), &record).await?;
        Ok(key)
    }
    .await;
    audited(state, on_entity(auth, entity_id, event), details, result).await
}

/// A shared key again, in plain text. Every reveal is recorded.
pub async fn reveal_shared_key(
    state: &AppState,
    auth: &AuthContext,
    entity_id: Uuid,
    credential_id: Uuid,
) -> Result<SharedKeyResponse, AppError> {
    let args = || json!({ "entityId": entity_id, "credentialId": credential_id });
    callout(state, auth, "revealSharedKey", args).await?;
    let event = "credential.reveal";
    let details = json!({ "kind": "shared_key", "credential_id": credential_id });
    let result = async {
        let tenant_id = require_management(state, auth, entity_id).await?;
        let keys = &state.config.signing_keys;
        let key = service::reveal_shared_key(state.pool(), keys, entity_id, credential_id).await?;
        let record = AuditEvent {
            actor_entity_id: Some(auth.entity_id),
            tenant_id,
            target_kind: Some("entity"),
            target_id: Some(entity_id),
            event: "credential.reveal",
            outcome: AuditOutcome::Allow,
            details: details.clone(),
        };
        audit::write(state.pool(), state.config.events.enabled(), record).await;
        Ok(key)
    }
    .await;
    audited(state, on_entity(auth, entity_id, event), details, result).await
}

/// Revoke one of an entity's credentials, if the caller manages its
/// credentials or may revoke that credential. A caller's own password is
/// changed, not revoked; a certificate is revoked through PKI.
pub async fn revoke_credential(
    state: &AppState,
    auth: &AuthContext,
    entity_id: Uuid,
    credential_id: Uuid,
) -> Result<(), AppError> {
    let args = || json!({ "entityId": entity_id, "credentialId": credential_id });
    callout(state, auth, "revokeCredential", args).await?;
    let event = "credential.revoke";
    let details = json!({ "credential_id": credential_id });
    let result = async {
        // Even a scoped token whose scopes allow revoking it cannot.
        auth.reject_scoped_credential_management()?;
        let pool = state.pool();
        let revokes = Scope::Object(credential_id);
        let tenant_id = if has_capability_in_scope(pool, auth, "revoke", revokes).await? {
            repo::credential_tenant_id(pool, entity_id, credential_id).await?
        } else {
            require_management(state, auth, entity_id).await?
        };
        let own = entity_id == auth.entity_id;
        // Any credential, access tokens too, so the cached one goes as well.
        let key = [keys::credential(credential_id)];
        guarded_mutation(
            state.cache.as_deref(),
            CacheCategory::Credential,
            &key,
            || async {
                let mut tx = state.begin().await.map_err(db_err)?;
                service::revoke_credential_in_tx(&mut tx, entity_id, credential_id, own).await?;
                let record = AuditEvent {
                    actor_entity_id: Some(auth.entity_id),
                    tenant_id,
                    target_kind: Some("entity"),
                    target_id: Some(entity_id),
                    event: "credential.revoke",
                    outcome: AuditOutcome::Allow,
                    details: details.clone(),
                };
                let events = state.config.events.enabled();
                audit::commit_with_audit(pool, tx, events, &record).await
            },
        )
        .await
    }
    .await;
    audited(state, on_entity(auth, entity_id, event), details, result).await
}
