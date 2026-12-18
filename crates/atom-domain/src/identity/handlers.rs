use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Redirect, Response},
    Form, Json,
};
use chrono::Utc;
use uuid::Uuid;

use crate::{
    auth::{AuthContext, AUTH_COOKIE_NAME},
    error::AppError,
    models::session::{
        EmailChangeConfirmRequest, EmailChangeRequest, LoginRequest, OAuthCallbackQuery,
        OAuthExchangeRequest, OAuthStartQuery, PasswordResetConfirmRequest, PasswordResetRequest,
        PublicAuthConfigResponse, ResendVerificationRequest, SignupRequest, VerifyEmailQuery,
    },
    state::AppState,
};

use super::{repo, service};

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

/// `POST /auth/login`: signs in, and sets the session cookie.
pub async fn login(
    State(state): State<AppState>,
    auth: Option<AuthContext>,
    Json(req): Json<LoginRequest>,
) -> Result<Response, AppError> {
    let resp = super::sign_in::login(&state, &auth.unwrap_or_default(), req).await?;
    let cookie = auth_cookie(
        &resp.token,
        resp.expires_at,
        state.config.auth_cookie_secure,
        state.config.auth_cookie_domain.as_deref(),
    );
    with_cookie((StatusCode::OK, Json(resp)).into_response(), &cookie)
}

/// `POST /auth/signup`
pub async fn signup(
    State(state): State<AppState>,
    auth: Option<AuthContext>,
    Json(req): Json<SignupRequest>,
) -> Result<impl IntoResponse, AppError> {
    let resp = super::sign_in::signup(&state, &auth.unwrap_or_default(), req).await?;
    Ok((StatusCode::ACCEPTED, Json(resp)))
}

/// `POST /auth/refresh`: a new access token and refresh token for a refresh
/// token, which is the credential: no `Authorization` header is needed.
pub async fn refresh(
    State(state): State<AppState>,
    auth: Option<AuthContext>,
    Json(req): Json<super::sign_in::Refresh>,
) -> Result<impl IntoResponse, AppError> {
    let resp = super::sign_in::refresh_token(&state, &auth.unwrap_or_default(), req).await?;
    Ok(Json(resp))
}

/// `POST /auth/session/refresh`: extend the caller's session, and its cookie.
/// Deprecated: `POST /auth/refresh` replaces it.
pub async fn refresh_session(
    State(state): State<AppState>,
    auth: AuthContext,
) -> Result<Response, AppError> {
    let resp = super::sign_in::refresh_session(&state, &auth).await?;
    let cookie = auth_cookie(
        &resp.token,
        resp.expires_at,
        state.config.auth_cookie_secure,
        state.config.auth_cookie_domain.as_deref(),
    );
    with_cookie(Json(resp).into_response(), &cookie)
}

fn with_cookie(mut response: Response, cookie: &str) -> Result<Response, AppError> {
    let value = HeaderValue::from_str(cookie)
        .map_err(|err| AppError::Internal(anyhow::anyhow!("set auth cookie: {err}")))?;
    response.headers_mut().append(header::SET_COOKIE, value);
    Ok(response)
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

/// `POST /auth/logout`: ends the session, and clears its cookie.
pub async fn logout(
    State(state): State<AppState>,
    auth: AuthContext,
) -> Result<Response, AppError> {
    super::sign_in::logout(&state, &auth).await?;
    let cookie = clear_auth_cookie(
        state.config.auth_cookie_secure,
        state.config.auth_cookie_domain.as_deref(),
    );
    with_cookie(
        Json(serde_json::json!({"authenticated": false})).into_response(),
        &cookie,
    )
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

/// `GET /auth/sessions/:id`
pub async fn get_session(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, AppError> {
    Ok(Json(super::sign_in::session(&state, &auth, id).await?))
}

/// `GET /system/health`: GraphQL's `health`. Atom answers, unless the callout
/// for `health` refuses. Probes use `/health/live`, which asks nothing.
pub async fn health(
    State(state): State<AppState>,
    auth: Option<AuthContext>,
) -> Result<impl IntoResponse, AppError> {
    let status = super::sign_in::health(&state, &auth.unwrap_or_default()).await?;
    Ok(Json(serde_json::json!({ "status": status })))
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

// ─── Signing keys ─────────────────────────────────────────────────────────────

/// GET /.well-known/jwks.json — unauthenticated, returns public keys.
pub async fn jwks(State(state): State<AppState>) -> impl IntoResponse {
    let keys = state.keys.read().await;
    Json(keys.to_jwks())
}
