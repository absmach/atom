use axum::{
    body::HttpBody as _,
    extract::{FromRequest as _, Path, Query, Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Redirect, Response},
    Form, Json,
};
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::{
    auth::{
        cookie, require_trusted_origin, token_from_headers, AuthContext, AuthTokenSource,
        AUTH_COOKIE_NAME, REFRESH_COOKIE_NAME, VIEW_COOKIE_NAME,
    },
    config::Config,
    error::AppError,
    models::session::{
        EmailChangeConfirmRequest, EmailChangeRequest, LoginRequest, OAuthCallbackQuery,
        OAuthExchangeRequest, OAuthStartQuery, PasswordResetConfirmRequest, PasswordResetRequest,
        PublicAuthConfigResponse, ResendVerificationRequest, SignupRequest, VerifyEmailQuery,
    },
    state::AppState,
    view_as,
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

/// `POST /auth/login`: signs in, and sets the session cookie; with refresh
/// tokens enabled, the refresh token's cookie too.
pub async fn login(
    State(state): State<AppState>,
    auth: Option<AuthContext>,
    Json(req): Json<LoginRequest>,
) -> Result<Response, AppError> {
    let resp = super::sign_in::login(&state, &auth.unwrap_or_default(), req).await?;
    let mut cookies = vec![auth_cookie(&state.config, &resp.token, resp.expires_at)];
    if let (Some(token), Some(until)) = (&resp.refresh_token, resp.refresh_token_expires_at) {
        cookies.push(refresh_cookie(&state.config, token, until));
    }
    with_cookies((StatusCode::OK, Json(resp)).into_response(), &cookies)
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
///
/// A browser sends no body: its refresh token is in a cookie no script reads.
/// The answer sets both cookies and holds neither token, so a script that got
/// onto the page cannot take them from here.
pub async fn refresh(
    State(state): State<AppState>,
    auth: Option<AuthContext>,
    request: Request,
) -> Result<Response, AppError> {
    let auth = auth.unwrap_or_default();
    let headers = request.headers();
    if headers.contains_key(header::CONTENT_TYPE) || !request.body().is_end_stream() {
        let req = match Json::<super::sign_in::Refresh>::from_request(request, &state).await {
            Ok(Json(req)) => req,
            Err(refused) => return Ok(refused.into_response()),
        };
        let pair = super::sign_in::refresh_token(&state, &auth, req).await?;
        return Ok(Json(pair).into_response());
    }
    let refresh_token = cookie(headers, REFRESH_COOKIE_NAME)
        .ok_or_else(|| AppError::unauthorized("missing refresh token"))?
        .to_owned();
    require_trusted_origin(headers, &state.config)?;
    let req = super::sign_in::Refresh { refresh_token };
    let pair = match super::sign_in::refresh_token(&state, &auth, req).await {
        Ok(pair) => pair,
        // It will not work later either.
        Err(e @ AppError::Unauthorized(_)) => {
            return with_cookies(e.into_response(), &clear_cookies(&state.config))
        }
        Err(e) => return Err(e),
    };
    let cookies = [
        auth_cookie(
            &state.config,
            &pair.access_token,
            pair.access_token_expires_at,
        ),
        refresh_cookie(
            &state.config,
            &pair.refresh_token,
            pair.refresh_token_expires_at,
        ),
    ];
    let body = serde_json::json!({
        "access_token_expires_at": pair.access_token_expires_at,
        "refresh_token_expires_at": pair.refresh_token_expires_at,
        "entity_id": pair.entity_id,
        "session_id": pair.session_id,
    });
    with_cookies(Json(body).into_response(), &cookies)
}

/// `POST /auth/session/refresh`: extend the caller's session, and its cookie.
/// Deprecated: `POST /auth/refresh` replaces it.
pub async fn refresh_session(
    State(state): State<AppState>,
    auth: AuthContext,
) -> Result<Response, AppError> {
    let resp = super::sign_in::refresh_session(&state, &auth).await?;
    let cookie = auth_cookie(&state.config, &resp.token, resp.expires_at);
    with_cookies(Json(resp).into_response(), &[cookie])
}

fn with_cookies(mut response: Response, cookies: &[String]) -> Result<Response, AppError> {
    for cookie in cookies {
        let value = HeaderValue::from_str(cookie)
            .map_err(|err| AppError::Internal(anyhow::anyhow!("set auth cookie: {err}")))?;
        response.headers_mut().append(header::SET_COOKIE, value);
    }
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

/// `POST /auth/logout`: ends the session, and clears its cookies.
pub async fn logout(
    State(state): State<AppState>,
    auth: AuthContext,
) -> Result<Response, AppError> {
    if auth.viewer.is_some() {
        // Only the viewing ends: the superadmin is still signed in.
        view_as::end(&state, &auth).await?;
        return with_cookies(
            Json(serde_json::json!({"authenticated": false})).into_response(),
            &[clear_view_cookie(&state.config)],
        );
    }
    super::sign_in::logout(&state, &auth).await?;
    with_cookies(
        Json(serde_json::json!({"authenticated": false})).into_response(),
        &clear_cookies(&state.config),
    )
}

/// `POST /auth/view-as`: a superadmin reads as a user for a few minutes. In a
/// browser, all of Atom and the app is read as them until it ends, and by
/// nobody from then until `POST /auth/logout`.
pub async fn view_as(
    State(state): State<AppState>,
    headers: HeaderMap,
    auth: AuthContext,
    Json(ask): Json<view_as::Ask>,
) -> Result<Response, AppError> {
    let viewing = view_as::start(&state, &auth, ask).await?;
    let browser = matches!(
        token_from_headers(&headers),
        Ok(Some((_, AuthTokenSource::Cookie)))
    );
    let cookies = browser.then(|| view_cookie(&state.config, &viewing));
    with_cookies(
        (StatusCode::CREATED, Json(&viewing)).into_response(),
        cookies.as_slice(),
    )
}

/// `GET /auth/view-as`: when the caller was viewed as, by whom and why.
pub async fn viewings(
    State(state): State<AppState>,
    auth: AuthContext,
) -> Result<impl IntoResponse, AppError> {
    let items = view_as::mine(&state, &auth).await?;
    Ok(Json(serde_json::json!({ "items": items })))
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

    let viewer = match auth.viewer {
        Some(id) => Some(serde_json::json!({
            "entityId": id,
            "name": view_as::name(&state, id).await?,
            "as": view_as::name(&state, auth.entity_id).await?,
        })),
        None => None,
    };

    Ok(Json(serde_json::json!({
        "authenticated": true,
        "session": {
            "entityId": auth.entity_id,
            "tenantId": auth.tenant_id,
            "sessionId": auth.session_id,
            "expiresAt": expires_at,
            "viewer": viewer,
            "canViewAs": view_as::offered(&state, &auth).await?,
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

fn auth_cookie(config: &Config, token: &str, expires_at: DateTime<Utc>) -> String {
    let max_age = (expires_at - Utc::now()).num_seconds().max(1);
    let attributes = cookie_attributes(config);
    format!(
        "{AUTH_COOKIE_NAME}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{attributes}"
    )
}

/// It has no end of its own: gone with the viewing, it would leave the pages
/// that are open to the superadmin's own cookie.
fn view_cookie(config: &Config, viewing: &view_as::Viewing) -> String {
    let attributes = cookie_attributes(config);
    let token = &viewing.token;
    format!("{VIEW_COOKIE_NAME}={token}; Path=/; HttpOnly; SameSite=Lax{attributes}")
}

/// Has the browser forget the viewing, and be the superadmin's again.
pub fn clear_view_cookie(config: &Config) -> String {
    let [session, _] = clear_cookies(config);
    session.replacen(AUTH_COOKIE_NAME, VIEW_COOKIE_NAME, 1)
}

/// Its path is `/`: a web server may have Atom under a prefix Atom does not
/// see. Only the UI's own requests need it, so no other site's link sends it.
fn refresh_cookie(config: &Config, token: &str, expires_at: DateTime<Utc>) -> String {
    let max_age = (expires_at - Utc::now()).num_seconds().max(1);
    let attributes = cookie_attributes(config);
    format!("{REFRESH_COOKIE_NAME}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{attributes}")
}

fn clear_cookies(config: &Config) -> [String; 2] {
    let attributes = cookie_attributes(config);
    [(AUTH_COOKIE_NAME, "Lax"), (REFRESH_COOKIE_NAME, "Strict")].map(|(name, site)| {
        format!(
            "{name}=; Path=/; HttpOnly; SameSite={site}; Max-Age=0; Expires=Thu, 01 Jan 1970 00:00:00 GMT{attributes}"
        )
    })
}

/// `Domain` and `Secure`, as the deployment sets them.
fn cookie_attributes(config: &Config) -> String {
    let domain = config.auth_cookie_domain.as_deref();
    let domain = domain.map(|d| format!("; Domain={d}")).unwrap_or_default();
    let secure = if config.auth_cookie_secure {
        "; Secure"
    } else {
        ""
    };
    format!("{domain}{secure}")
}

// ─── Signing keys ─────────────────────────────────────────────────────────────

/// GET /.well-known/jwks.json — unauthenticated, returns public keys.
pub async fn jwks(State(state): State<AppState>) -> impl IntoResponse {
    let keys = state.keys.read().await;
    Json(keys.to_jwks())
}
