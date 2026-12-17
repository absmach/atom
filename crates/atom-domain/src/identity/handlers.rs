use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Redirect, Response},
    Form, Json,
};
use chrono::Utc;
use uuid::Uuid;

use crate::{
    audit,
    auth::{
        has_capability_in_scope, require_capability, require_read_access, scope_for_tenant,
        AuthContext, Scope, AUTH_COOKIE_NAME,
    },
    error::AppError,
    models::{
        enums::AuditOutcome,
        session::{
            EmailChangeConfirmRequest, EmailChangeRequest, LoginRequest, OAuthCallbackQuery,
            OAuthExchangeRequest, OAuthStartQuery, PasswordResetConfirmRequest,
            PasswordResetRequest, PublicAuthConfigResponse, ResendVerificationRequest,
            SignupRequest, VerifyEmailQuery,
        },
    },
    state::AppState,
};

use super::{repo, service};

async fn require_credential_management(
    state: &AppState,
    auth: &AuthContext,
    target_entity_id: Uuid,
) -> Result<Option<Uuid>, AppError> {
    auth.reject_scoped_credential_management()?;
    let target = repo::get_entity(state.pool(), target_entity_id).await?;
    if has_capability_in_scope(
        state.pool(),
        auth,
        "manage",
        Scope::Object(target_entity_id),
    )
    .await?
    {
        return Ok(target.tenant_id);
    }
    require_capability(
        state.pool(),
        auth,
        "manage",
        scope_for_tenant(target.tenant_id),
    )
    .await?;
    Ok(target.tenant_id)
}

// ─── Auth ─────────────────────────────────────────────────────────────────────

pub async fn public_auth_config(State(state): State<AppState>) -> Json<PublicAuthConfigResponse> {
    let oauth_providers = if state.config.self_registration_enabled {
        state
            .config
            .oidc_providers
            .iter()
            .map(|provider| provider.name.clone())
            .collect()
    } else {
        Vec::new()
    };

    Json(PublicAuthConfigResponse {
        signup_enabled: state.config.self_registration_enabled,
        self_registration_enabled: state.config.self_registration_enabled,
        oauth_providers,
        email_verification_required: true,
        dev_allow_unverified_email_login: state.config.dev_allow_unverified_email_login,
    })
}

pub async fn login(
    State(state): State<AppState>,
    Json(req): Json<LoginRequest>,
) -> Result<Response, AppError> {
    use crate::models::enums::CredentialKind;
    match req.kind {
        CredentialKind::Password | CredentialKind::SharedKey => {
            let keys = state.keys.read().await;
            let resp = service::login_credential_with_tenant(
                state.pool(),
                &state.config,
                &keys.primary,
                service::CredentialLoginRequest {
                    identifier: &req.identifier,
                    secret: &req.secret,
                    tenant_id: req.tenant_id,
                    tenant_alias: req.tenant_alias.as_deref(),
                    kind: req.kind,
                },
            )
            .await?;
            let cookie = auth_cookie(
                &resp.token,
                resp.expires_at,
                state.config.auth_cookie_secure,
                state.config.auth_cookie_domain.as_deref(),
            );
            let mut response = (StatusCode::OK, Json(resp)).into_response();
            response.headers_mut().append(
                header::SET_COOKIE,
                HeaderValue::from_str(&cookie)
                    .map_err(|err| AppError::Internal(anyhow::anyhow!("set auth cookie: {err}")))?,
            );
            Ok(response)
        }
        other => Err(AppError::bad_request(format!(
            "unsupported credential kind: {other:?}"
        ))),
    }
}

pub async fn signup(
    State(state): State<AppState>,
    Json(req): Json<SignupRequest>,
) -> Result<impl IntoResponse, AppError> {
    if !state.config.self_registration_enabled {
        return Err(AppError::Forbidden);
    }

    let resp = service::signup_human(state.pool(), &state.config, req).await?;
    Ok((StatusCode::ACCEPTED, Json(resp)))
}

pub async fn verify_email(
    State(state): State<AppState>,
    Query(query): Query<VerifyEmailQuery>,
) -> Result<impl IntoResponse, AppError> {
    service::verify_email(state.pool(), &query.token).await?;
    Ok(Json(serde_json::json!({"verified": true})))
}

pub async fn resend_verification(
    State(state): State<AppState>,
    Json(req): Json<ResendVerificationRequest>,
) -> Result<impl IntoResponse, AppError> {
    service::resend_verification(state.pool(), &state.config, &req.email).await?;
    Ok(StatusCode::ACCEPTED)
}

pub async fn request_password_reset(
    State(state): State<AppState>,
    Json(req): Json<PasswordResetRequest>,
) -> Result<impl IntoResponse, AppError> {
    service::request_password_reset(state.pool(), &state.config, req).await?;
    Ok(StatusCode::ACCEPTED)
}

pub async fn reset_password(
    State(state): State<AppState>,
    Json(req): Json<PasswordResetConfirmRequest>,
) -> Result<impl IntoResponse, AppError> {
    service::reset_password(state.pool(), state.cache.as_deref(), req).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn request_email_change(
    State(state): State<AppState>,
    auth: AuthContext,
    Json(req): Json<EmailChangeRequest>,
) -> Result<impl IntoResponse, AppError> {
    service::request_email_change(state.pool(), &state.config, &auth, req).await?;
    Ok(StatusCode::ACCEPTED)
}

pub async fn confirm_email_change(
    State(state): State<AppState>,
    Json(req): Json<EmailChangeConfirmRequest>,
) -> Result<impl IntoResponse, AppError> {
    service::confirm_email_change(
        state.pool(),
        &state.config,
        state.cache.as_deref(),
        state.config.events.enabled(),
        req,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn oauth_start(
    State(state): State<AppState>,
    Path(provider): Path<String>,
    Query(query): Query<OAuthStartQuery>,
) -> Result<impl IntoResponse, AppError> {
    if !state.config.self_registration_enabled {
        return Err(AppError::Forbidden);
    }
    let url = service::oauth_start(
        state.pool(),
        &state.config,
        &provider,
        query.return_to,
        query.client_state,
    )
    .await?;
    Ok(Redirect::temporary(&url))
}

pub async fn oauth_callback(
    State(state): State<AppState>,
    Path(provider): Path<String>,
    Query(query): Query<OAuthCallbackQuery>,
) -> Result<impl IntoResponse, AppError> {
    let keys = state.keys.read().await;
    let url = service::oauth_callback(
        state.pool(),
        &state.config,
        &keys.primary,
        &provider,
        query.without_user(),
    )
    .await;
    Ok(Redirect::temporary(&url))
}

// Apple sends an application/x-www-form-urlencoded POST when requesting email.
// Provider state authenticates this callback; no browser cookie is required.
pub async fn oauth_callback_post(
    State(state): State<AppState>,
    Path(provider): Path<String>,
    Form(query): Form<OAuthCallbackQuery>,
) -> Result<impl IntoResponse, AppError> {
    if provider != "apple" {
        return Err(AppError::not_found(
            "POST callback is only supported for Apple",
        ));
    }
    let keys = state.keys.read().await;
    let url =
        service::oauth_callback(state.pool(), &state.config, &keys.primary, &provider, query).await;
    // A 303 turns Apple's POST into a GET on the frontend. A 307 would replay
    // the provider form to the frontend, which is not a provider callback.
    Ok(Redirect::to(&url))
}

pub async fn oauth_exchange(
    State(state): State<AppState>,
    Json(req): Json<OAuthExchangeRequest>,
) -> Result<impl IntoResponse, AppError> {
    let keys = state.keys.read().await;
    let resp = service::oauth_exchange(
        state.pool(),
        &state.config,
        &keys.primary,
        &req.code,
        req.client_state.as_deref(),
    )
    .await?;
    Ok(Json(resp))
}

pub async fn oauth_verification(
    State(state): State<AppState>,
    Json(req): Json<OAuthExchangeRequest>,
) -> Result<impl IntoResponse, AppError> {
    let result =
        service::oauth_verification(state.pool(), &req.code, req.client_state.as_deref()).await?;
    Ok(Json(result))
}

pub async fn logout(
    State(state): State<AppState>,
    auth: AuthContext,
) -> Result<Response, AppError> {
    let event = audit::AuditEvent {
        actor_entity_id: Some(auth.entity_id),
        tenant_id: auth.tenant_id,
        target_kind: Some("entity"),
        target_id: Some(auth.entity_id),
        event: "auth.logout",
        outcome: AuditOutcome::Allow,
        details: serde_json::json!({}),
    };

    match auth.session_id {
        Some(session_id) => {
            // The barrier must span the revoke *and* its commit, not just
            // the revoke: releasing it before `commit_with_audit`'s internal
            // `tx.commit()` lets a concurrent reader load the still-
            // uncommitted (pre-revoke) row from Postgres and repopulate the
            // cache with it, right after the barrier that was supposed to
            // block exactly that — see `src/cache/mod.rs`.
            crate::cache::invalidate::guarded_mutation(
                state.cache.as_deref(),
                crate::cache::CacheCategory::Session,
                std::slice::from_ref(&crate::cache::keys::session(session_id)),
                || async {
                    let mut tx = state.begin().await.map_err(crate::error::db_err)?;
                    repo::revoke_session_in_tx(&mut tx, session_id).await?;
                    audit::commit_with_audit(
                        state.pool(),
                        tx,
                        state.config.events.enabled(),
                        &event,
                    )
                    .await
                },
            )
            .await?;
        }
        None => {
            let tx = state.begin().await.map_err(crate::error::db_err)?;
            audit::commit_with_audit(state.pool(), tx, state.config.events.enabled(), &event)
                .await?;
        }
    }
    let mut response = Json(serde_json::json!({"authenticated": false})).into_response();
    response.headers_mut().append(
        header::SET_COOKIE,
        HeaderValue::from_str(&clear_auth_cookie(
            state.config.auth_cookie_secure,
            state.config.auth_cookie_domain.as_deref(),
        ))
        .map_err(|err| AppError::Internal(anyhow::anyhow!("clear auth cookie: {err}")))?,
    );
    Ok(response)
}

pub async fn introspect(auth: AuthContext) -> Result<impl IntoResponse, AppError> {
    Ok(Json(serde_json::json!({
        "active": true,
        "entity_id": auth.entity_id,
        "tenant_id": auth.tenant_id,
        "session_id": auth.session_id,
    })))
}

pub async fn current_session(
    State(state): State<AppState>,
    auth: AuthContext,
) -> Result<impl IntoResponse, AppError> {
    let expires_at = if let Some(session_id) = auth.session_id {
        Some(
            repo::get_session(state.pool(), session_id)
                .await?
                .expires_at,
        )
    } else {
        None
    };

    Ok(Json(serde_json::json!({
        "authenticated": true,
        "session": {
            "entityId": auth.entity_id,
            "tenantId": auth.tenant_id,
            "sessionId": auth.session_id,
            "expiresAt": expires_at,
        }
    })))
}

pub async fn get_session(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, AppError> {
    let session = repo::get_session(state.pool(), id).await?;
    if session.entity_id != auth.entity_id {
        let entity = repo::get_entity(state.pool(), session.entity_id).await?;
        require_read_access(state.pool(), &auth, entity.tenant_id, session.entity_id).await?;
    }
    Ok(Json(session))
}

fn auth_cookie(
    token: &str,
    expires_at: chrono::DateTime<Utc>,
    secure: bool,
    domain: Option<&str>,
) -> String {
    let max_age = (expires_at - Utc::now()).num_seconds().max(1);
    let secure = if secure { "; Secure" } else { "" };
    let domain = domain
        .map(|value| format!("; Domain={value}"))
        .unwrap_or_default();
    format!(
        "{AUTH_COOKIE_NAME}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{domain}{secure}"
    )
}

fn clear_auth_cookie(secure: bool, domain: Option<&str>) -> String {
    let secure = if secure { "; Secure" } else { "" };
    let domain = domain
        .map(|value| format!("; Domain={value}"))
        .unwrap_or_default();
    format!(
        "{AUTH_COOKIE_NAME}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0; Expires=Thu, 01 Jan 1970 00:00:00 GMT{domain}{secure}"
    )
}

// ─── Credentials ──────────────────────────────────────────────────────────────

pub async fn create_password(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(entity_id): Path<Uuid>,
    Json(body): Json<serde_json::Value>,
) -> Result<impl IntoResponse, AppError> {
    let tenant_id = require_credential_management(&state, &auth, entity_id).await?;
    let password = body
        .get("password")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::bad_request("missing 'password' field"))?;
    let mut tx = state.begin().await.map_err(crate::error::db_err)?;
    let credential_id = service::create_password_in_tx(&mut tx, entity_id, password).await?;
    audit::commit_with_audit(
        state.pool(),
        tx,
        state.config.events.enabled(),
        &audit::AuditEvent {
            actor_entity_id: Some(auth.entity_id),
            tenant_id,
            target_kind: Some("credential"),
            target_id: Some(credential_id),
            event: "credential.create",
            outcome: AuditOutcome::Allow,
            details: serde_json::json!({
                "entity_id": entity_id,
                "kind": "password",
            }),
        },
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn list_credentials(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(entity_id): Path<Uuid>,
) -> Result<impl IntoResponse, AppError> {
    require_credential_management(&state, &auth, entity_id).await?;
    let creds = service::list_credentials(state.pool(), entity_id).await?;
    Ok(Json(serde_json::json!({"items": creds})))
}

pub async fn revoke_credential(
    State(state): State<AppState>,
    auth: AuthContext,
    Path((entity_id, cred_id)): Path<(Uuid, Uuid)>,
) -> Result<impl IntoResponse, AppError> {
    // Credential lifecycle is unscoped-only: a scoped access token must not revoke
    // credentials even when its ceiling grants `revoke` on the object.
    auth.reject_scoped_credential_management()?;
    let tenant_id =
        if has_capability_in_scope(state.pool(), &auth, "revoke", Scope::Object(cred_id)).await? {
            credential_tenant_id(state.pool(), entity_id, cred_id).await?
        } else {
            require_credential_management(&state, &auth, entity_id).await?
        };
    // `revoke_credential` isn't kind-filtered — it can revoke an access-token
    // credential too, not just password, so it must invalidate the same
    // `atom:v1:credential:*` key `revoke_access_token` does.
    crate::cache::invalidate::guarded_mutation(
        state.cache.as_deref(),
        crate::cache::CacheCategory::Credential,
        std::slice::from_ref(&crate::cache::keys::credential(cred_id)),
        || async {
            let mut tx = state.begin().await.map_err(crate::error::db_err)?;
            service::revoke_credential_in_tx(&mut tx, entity_id, cred_id).await?;
            audit::commit_with_audit(
                state.pool(),
                tx,
                state.config.events.enabled(),
                &audit::AuditEvent {
                    actor_entity_id: Some(auth.entity_id),
                    tenant_id,
                    target_kind: Some("entity"),
                    target_id: Some(entity_id),
                    event: "credential.revoke",
                    outcome: AuditOutcome::Allow,
                    details: serde_json::json!({"credential_id": cred_id}),
                },
            )
            .await
        },
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn credential_tenant_id(
    pool: &crate::db::Database,
    entity_id: Uuid,
    credential_id: Uuid,
) -> Result<Option<Uuid>, AppError> {
    crate::identity::repo::credential_tenant_id(pool, entity_id, credential_id).await
}

// ─── Signing keys ─────────────────────────────────────────────────────────────

/// GET /.well-known/jwks.json — unauthenticated, returns public keys.
pub async fn jwks(State(state): State<AppState>) -> impl IntoResponse {
    let keys = state.keys.read().await;
    Json(keys.to_jwks())
}

/// POST /auth/keys/rotate — requires signing-key rotation permission.
pub async fn rotate_keys(
    State(state): State<AppState>,
    auth: AuthContext,
) -> Result<impl IntoResponse, AppError> {
    crate::authz::proton::require(
        state.pool(),
        &auth,
        crate::authz::proton::Check::platform(&auth, "rotate_keys"),
    )
    .await?;
    let new_keys = crate::keys::rotate(state.pool(), &state.config.signing_keys).await?;
    *state.keys.write().await = new_keys;
    Ok(StatusCode::NO_CONTENT)
}
