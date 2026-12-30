//! Atom as an OAuth provider, over HTTP: what apps ask, and the consent page's
//! own two requests. What each does is [`atom_domain::oauth`]'s.

use axum::{
    extract::{RawQuery, State},
    http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Serialize;
use serde_json::{Map, Value};
use url::form_urlencoded;

use crate::{
    auth::{token_from_headers, AuthContext, AuthTokenSource},
    error::AppError,
    state::AppState,
};
use atom_domain::oauth::{
    self,
    authorize::{self, Answer, Decision},
    person, tokens, OAuthError,
};

/// What tells a browser and everything on the way to keep no copy.
const NO_STORE: [(HeaderName, HeaderValue); 2] = [
    (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
    (header::PRAGMA, HeaderValue::from_static("no-cache")),
];

/// `GET /.well-known/oauth-authorization-server`, and the same at
/// `/.well-known/openid-configuration`.
pub async fn metadata(State(state): State<AppState>) -> Result<Json<Value>, AppError> {
    oauth::enabled(&state)?;
    Ok(Json(oauth::metadata(&state.config)))
}

/// `GET /.well-known/oauth-protected-resource`
pub async fn resource(State(state): State<AppState>) -> Result<Json<Value>, AppError> {
    oauth::enabled(&state)?;
    Ok(Json(oauth::resource_metadata(&state.config, "")))
}

/// `GET /.well-known/oauth-protected-resource/mcp`
pub async fn mcp_resource(State(state): State<AppState>) -> Result<Json<Value>, AppError> {
    oauth::enabled(&state)?;
    Ok(Json(oauth::resource_metadata(&state.config, "/mcp")))
}

/// `GET /oauth/authorize`: an app sent the person here. They go back to it at
/// once when they let it in before, and to the consent page otherwise, which
/// says what is wrong with a request too.
pub async fn authorize(
    State(state): State<AppState>,
    auth: Option<AuthContext>,
    RawQuery(query): RawQuery,
) -> Result<Response, AppError> {
    // When the person was first asked is for Atom to say, not for the app.
    let asked = without_asked_at(query.as_deref().unwrap_or_default());
    oauth::enabled(&state)?;
    let to = match authorize::consider(&state, auth.as_ref(), &asked).await {
        Ok(Answer::Go { redirect_to }) => redirect_to,
        Ok(Answer::Ask(_)) | Err(_) => {
            let now = chrono::Utc::now().timestamp();
            format!(
                "{}?{asked}&asked_at={now}",
                state.config.oauth_provider.consent_url
            )
        }
    };
    see_other(&to)
}

/// `POST /oauth/authorize`: the same with the parameters in a form. A browser
/// sends no cookies with a form of another site's, so it asks again by `GET`.
pub async fn authorize_form(
    State(state): State<AppState>,
    body: String,
) -> Result<Response, AppError> {
    oauth::enabled(&state)?;
    let base = oauth::issuer(&state.config);
    see_other(&format!(
        "{base}/oauth/authorize?{}",
        without_asked_at(&body)
    ))
}

fn without_asked_at(query: &str) -> String {
    form_urlencoded::Serializer::new(String::new())
        .extend_pairs(
            form_urlencoded::parse(query.as_bytes()).filter(|(name, _)| name != "asked_at"),
        )
        .finish()
}

fn see_other(to: &str) -> Result<Response, AppError> {
    let to = HeaderValue::from_str(to).map_err(|e| AppError::Internal(e.into()))?;
    let headers = [
        (header::LOCATION, to),
        (
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        ),
    ];
    Ok((StatusCode::SEE_OTHER, NO_STORE, headers).into_response())
}

/// `GET /oauth/authorization`: what the consent page shows for the request in
/// its own address, or where the person goes on to without being asked.
pub async fn question(
    State(state): State<AppState>,
    auth: AuthContext,
    RawQuery(query): RawQuery,
) -> Result<Response, AppError> {
    let query = query.unwrap_or_default();
    let answer = authorize::consider(&state, Some(&auth), &query).await?;
    Ok((NO_STORE, Json(answer)).into_response())
}

#[derive(Serialize)]
pub struct Onward {
    redirect_to: String,
}

/// `POST /oauth/authorization`: the person's answer.
pub async fn decide(
    State(state): State<AppState>,
    auth: AuthContext,
    crate::rest::Json(decision): crate::rest::Json<Decision>,
) -> Result<Response, AppError> {
    let redirect_to = authorize::decide(&state, &auth, decision).await?;
    Ok((NO_STORE, Json(Onward { redirect_to })).into_response())
}

/// `POST /oauth/token`
pub async fn token(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: String,
) -> Result<Response, OAuthError> {
    let basic = form_and_basic(&state, &headers)?;
    let tokens = tokens::exchange(&state, &body, basic).await?;
    Ok((NO_STORE, Json(tokens)).into_response())
}

/// `POST /oauth/revoke`
pub async fn revoke(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: String,
) -> Result<Response, OAuthError> {
    let basic = form_and_basic(&state, &headers)?;
    tokens::revoke(&state, &body, basic).await?;
    Ok((StatusCode::OK, NO_STORE).into_response())
}

/// Checks that the request brings a form, and returns the app's id and secret
/// when its `Authorization` header has them.
fn form_and_basic(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Option<(String, String)>, OAuthError> {
    oauth::enabled(state)
        .map_err(|_| OAuthError::new("invalid_request", "the OAuth provider is off"))?;
    let kind = headers.get(header::CONTENT_TYPE);
    let kind = kind.and_then(|kind| kind.to_str().ok()).unwrap_or_default();
    let kind = kind.split(';').next().unwrap_or_default().trim();
    if !kind.eq_ignore_ascii_case("application/x-www-form-urlencoded") {
        return Err(OAuthError::new(
            "invalid_request",
            "send application/x-www-form-urlencoded",
        ));
    }
    let said = headers.get(header::AUTHORIZATION);
    let Some((scheme, value)) =
        (said.and_then(|said| said.to_str().ok())).and_then(|said| said.split_once(' '))
    else {
        return Ok(None);
    };
    if !scheme.eq_ignore_ascii_case("basic") {
        return Ok(None);
    }
    // Atom's ids and secrets have nothing in them that would be escaped.
    let decoded = STANDARD.decode(value.trim()).ok();
    let decoded = decoded.and_then(|bytes| String::from_utf8(bytes).ok());
    let pair = decoded.as_deref().and_then(|text| text.split_once(':'));
    match pair {
        Some((id, secret)) => Ok(Some((id.to_string(), secret.to_string()))),
        None => Err(OAuthError::new(
            "invalid_client",
            "the Authorization header cannot be read",
        )),
    }
}

/// `GET /oauth/userinfo` and `POST /oauth/userinfo`
pub async fn userinfo(State(state): State<AppState>, headers: HeaderMap) -> Response {
    match who(&state, &headers).await {
        Ok(person) => (NO_STORE, Json(person)).into_response(),
        Err(error) => {
            let mut response = error.into_response();
            let says = match response.status() {
                StatusCode::UNAUTHORIZED => r#"Bearer error="invalid_token""#,
                StatusCode::FORBIDDEN => r#"Bearer error="insufficient_scope", scope="openid""#,
                _ => return response,
            };
            let says = HeaderValue::from_static(says);
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, says);
            response
        }
    }
}

async fn who(state: &AppState, headers: &HeaderMap) -> Result<Map<String, Value>, AppError> {
    match token_from_headers(headers)? {
        Some((token, AuthTokenSource::Authorization)) => person::userinfo(state, token).await,
        Some((_, AuthTokenSource::Cookie)) | None => {
            Err(AppError::unauthorized("userinfo needs a Bearer token"))
        }
    }
}
