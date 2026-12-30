//! Signing in and out, for every API: each operation asks its callout, then
//! does what it does. Most are open to anyone; the caller of those is
//! `AuthContext::default()`, nobody.

use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::{repo, service};
use crate::{
    audit::{self, AuditEvent},
    auth::{require_read_access, AuthContext, JwtSigner},
    cache::{invalidate::guarded_mutation, keys, CacheCategory},
    error::{db_err, AppError},
    models::{
        enums::{AuditOutcome, CredentialKind},
        refresh_token::TokenPairResponse,
        session::{LoginRequest, LoginResponse, Session, SignupRequest, SignupResponse},
    },
    operation::callout,
    state::AppState,
};

/// A refresh token to exchange.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Refresh {
    pub refresh_token: String,
}

/// Whether Atom answers: always, unless the callout for `health` refuses.
pub async fn health(state: &AppState, auth: &AuthContext) -> Result<&'static str, AppError> {
    callout(state, auth, "health", || json!({})).await?;
    Ok("ok")
}

/// One session: the caller's own, unless its token is scoped, or one of an
/// entity the caller reads.
pub async fn session(state: &AppState, auth: &AuthContext, id: Uuid) -> Result<Session, AppError> {
    callout(state, auth, "session", || json!({ "id": id })).await?;
    let session = repo::get_session(state.pool(), id).await?;
    if session.entity_id != auth.entity_id || auth.scoped {
        let entity = repo::get_entity(state.pool(), session.entity_id).await?;
        require_read_access(state.pool(), auth, entity.tenant_id, session.entity_id).await?;
    }
    Ok(session)
}

/// Sign in with a password or shared key.
pub async fn login(
    state: &AppState,
    auth: &AuthContext,
    request: LoginRequest,
) -> Result<LoginResponse, AppError> {
    let args = || {
        let mut input = json!({ "identifier": request.identifier, "kind": request.kind });
        if let Some(tenant) = request.tenant_id {
            input["tenantId"] = json!(tenant);
        }
        if let Some(alias) = &request.tenant_alias {
            input["tenantAlias"] = json!(alias);
        }
        json!({ "input": input })
    };
    callout(state, auth, "login", args).await?;
    if !matches!(
        request.kind,
        CredentialKind::Password | CredentialKind::SharedKey
    ) {
        return Err(AppError::bad_request(format!(
            "unsupported credential kind: {:?}",
            request.kind
        )));
    }
    let keys = state.keys.read().await;
    service::login_credential_with_tenant(
        state.pool(),
        &state.config,
        &keys.primary,
        service::CredentialLoginRequest {
            identifier: &request.identifier,
            secret: &request.secret,
            tenant_id: request.tenant_id,
            tenant_alias: request.tenant_alias.as_deref(),
            kind: request.kind,
        },
    )
    .await
}

/// Sign up a person, when self-registration is on.
pub async fn signup(
    state: &AppState,
    auth: &AuthContext,
    request: SignupRequest,
) -> Result<SignupResponse, AppError> {
    let args = || {
        let mut input = json!({ "name": request.name, "email": request.email });
        if !request.attributes.is_null() {
            input["attributes"] = request.attributes.clone();
        }
        json!({ "input": input })
    };
    callout(state, auth, "signup", args).await?;
    if !state.config.self_registration_enabled {
        return Err(AppError::Forbidden);
    }
    service::signup_human(state.pool(), &state.config, request).await
}

/// End the caller's session, if it signed in with one.
pub async fn logout(state: &AppState, auth: &AuthContext) -> Result<(), AppError> {
    callout(state, auth, "logout", || json!({})).await?;
    let event = AuditEvent {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: auth.tenant_id,
        target_kind: Some("entity"),
        target_id: Some(auth.entity_id),
        event: "auth.logout",
        outcome: AuditOutcome::Allow,
        details: json!({}),
    };
    let events = state.config.events.enabled();
    let Some(session_id) = auth.session_id else {
        let tx = state.begin().await.map_err(db_err)?;
        return audit::commit_with_audit(state.pool(), tx, events, &event).await;
    };
    // The barrier spans the revoke and its commit: released before the
    // commit, a concurrent reader could cache the uncommitted, still live,
    // session again.
    let key = [keys::session(session_id)];
    guarded_mutation(
        state.cache.as_deref(),
        CacheCategory::Session,
        &key,
        || async {
            let mut tx = state.begin().await.map_err(db_err)?;
            repo::revoke_session_in_tx(&mut tx, session_id).await?;
            audit::commit_with_audit(state.pool(), tx, events, &event).await
        },
    )
    .await
}

/// The signer of new access tokens, derived under the key lock and released
/// at once: a copy of the key would leave its PEM unzeroized on the heap,
/// and holding the lock would block rotation for a transaction.
async fn signer(state: &AppState) -> Result<JwtSigner, AppError> {
    let keys = state.keys.read().await;
    JwtSigner::from_key(&keys.primary)
}

/// A new access token and refresh token for a refresh token. The refresh
/// token is never sent to a callout: it is a secret.
pub async fn refresh_token(
    state: &AppState,
    auth: &AuthContext,
    request: Refresh,
) -> Result<TokenPairResponse, AppError> {
    callout(state, auth, "refreshToken", || json!({ "input": {} })).await?;
    if !state.config.refresh_tokens.enabled {
        return Err(AppError::unauthorized("invalid refresh token"));
    }
    let signer = signer(state).await?;
    service::exchange_refresh_token(
        state.pool(),
        &state.config,
        &signer,
        state.cache.as_deref(),
        &request.refresh_token,
    )
    .await
}

/// Extend the caller's session. Deprecated: refresh tokens replace it.
pub async fn refresh_session(
    state: &AppState,
    auth: &AuthContext,
) -> Result<LoginResponse, AppError> {
    callout(state, auth, "refreshSession", || json!({})).await?;
    let session_id = auth
        .session_id
        .ok_or_else(|| AppError::unauthorized("session refresh requires a session token"))?;
    let signer = signer(state).await?;
    // Extends the same session's expiry: the cached, shorter one goes.
    let key = [keys::session(session_id)];
    guarded_mutation(state.cache.as_deref(), CacheCategory::Session, &key, || {
        service::refresh_session(
            state.pool(),
            &state.config,
            &signer,
            auth.entity_id,
            session_id,
        )
    })
    .await
}
