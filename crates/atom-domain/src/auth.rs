mod repository;

use crate::db::Database;
use axum::{
    async_trait,
    extract::{FromRef, FromRequestParts},
    http::{header, request::Parts, HeaderMap, HeaderName, HeaderValue, Method},
};
use chrono::Utc;
use jsonwebtoken::{
    decode, decode_header, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation,
};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, OnceLock};
use uuid::Uuid;

use crate::{
    cache::{
        entries::{
            CredentialCacheEntry, EntityStatusCacheEntry, SessionCacheEntry, TenantStatusCacheEntry,
        },
        keys as cache_keys, CacheCategory, Lookup,
    },
    config::Config,
    error::AppError,
    keys::{ActiveKeys, LoadedKey},
    models::enums::{CredentialStatus, EntityStatus, TenantStatus},
    state::AppState,
};

pub const AUTH_COOKIE_NAME: &str = "atom_token";
/// A browser's refresh token. Only `/auth/refresh` reads it.
pub const REFRESH_COOKIE_NAME: &str = "atom_refresh";
/// A superadmin's browser while it reads as a user. It goes before the
/// superadmin's own cookie, and stays when the viewing has ended: until the
/// superadmin says so, the browser is nobody's rather than theirs.
pub const VIEW_COOKIE_NAME: &str = "atom_view";

/// Whose cookie a request came with, in the answer to it. A page that sends it
/// back is refused once the cookie is somebody else's: what it shows is not
/// theirs, and what it does would be done as them.
pub const CALLER_HEADER: HeaderName = HeaderName::from_static("atom-caller");

/// The claim of the job that a server of the app's own does, on the calls that
/// it makes for it.
pub const JOB_HEADER: HeaderName = HeaderName::from_static("atom-job");

/// The caller that a request's cookie named, once it is known.
#[derive(Clone, Default)]
pub struct Caller(Arc<OnceLock<Uuid>>);

impl Caller {
    pub fn header(&self) -> Option<HeaderValue> {
        HeaderValue::from_str(&self.0.get()?.to_string()).ok()
    }

    /// Refuses a page that was opened for another than `entity_id`.
    pub fn check(&self, headers: &HeaderMap, entity_id: Uuid) -> Result<(), AppError> {
        let _ = self.0.set(entity_id);
        match headers.get(CALLER_HEADER) {
            Some(opened_for) if *opened_for != *entity_id.to_string() => Err(AppError::conflict(
                "someone else is signed in to this browser now: open the page again",
            )),
            _ => Ok(()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthTokenSource {
    Authorization,
    Cookie,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Claims {
    pub iss: String,
    pub aud: String,
    pub sub: String,
    pub sid: String,
    pub tid: Option<String>,
    pub exp: usize,
    pub iat: usize,
    /// Who reads as `sub`, in a viewing's token (RFC 8693, 4.1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub act: Option<Act>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Act {
    pub sub: String,
}

#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub struct AuthContext {
    pub entity_id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub session_id: Option<Uuid>,
    /// The credential that authenticated this request, when it was an access
    /// token (`atom_...`). `None` for JWT/session auth.
    pub credential_id: Option<Uuid>,
    /// True when authenticated by a *scoped* access token: Proton narrows
    /// every decision to the token's scopes (`credential_id`), read on each
    /// decision. A scoped token holding no scope allows nothing.
    pub scoped: bool,
    /// The superadmin who reads as `entity_id` ([`crate::view_as`]).
    pub viewer: Option<Uuid>,
    /// The claim of the job that the request is made for, as it says itself
    /// ([`JOB_HEADER`]).
    pub claim: Option<String>,
    /// The cache backing this request's lookups (see `src/cache/mod.rs`).
    /// Carried here rather than threaded through every call site, since
    /// `AuthContext` is constructed in exactly a few places. `None` reproduces
    /// pre-caching behavior exactly.
    pub cache: Option<std::sync::Arc<crate::cache::CacheClient>>,
}

/// Extractor that requires the authenticated entity to hold a `manage` policy
/// binding with scope `all`. Returns 403 if the check fails.
#[allow(dead_code)]
pub struct RequireManage(pub AuthContext);

// ─── JWT ──────────────────────────────────────────────────────────────────────

/// The parsed form of a primary key, ready to sign with. Derived from a
/// [`LoadedKey`] via [`JwtSigner::from_key`].
///
/// Exists so a caller holding the `ActiveKeys` read guard can take what it
/// needs and release the guard before doing I/O, without cloning `LoadedKey`
/// — which would duplicate the raw PKCS8 private-key PEM on the heap for the
/// duration. This holds only the parsed key that signing requires anyway.
pub struct JwtSigner {
    kid: String,
    key: EncodingKey,
}

impl JwtSigner {
    pub fn from_key(primary: &LoadedKey) -> Result<Self, AppError> {
        Ok(Self {
            kid: primary.kid.clone(),
            key: EncodingKey::from_ec_pem(primary.private_key_pem.as_bytes())
                .map_err(|e| AppError::Internal(anyhow::anyhow!("encode jwt: {e}")))?,
        })
    }
}

pub fn encode_jwt(
    entity_id: Uuid,
    session_id: Uuid,
    tenant_id: Option<Uuid>,
    primary: &LoadedKey,
    expiry_secs: u64,
    issuer: &str,
    audience: &str,
) -> Result<String, AppError> {
    encode_jwt_with(
        entity_id,
        session_id,
        tenant_id,
        &JwtSigner::from_key(primary)?,
        expiry_secs,
        issuer,
        audience,
    )
}

/// What the header of a viewing's token says it is, so that any other is told
/// apart without reading further.
const VIEWING_TYPE: &str = "view-as+jwt";

/// Whom a viewing's token is for. Not the audience of other tokens: an app's
/// own server that checks Atom's tokens by itself would take it for the
/// user's, and write. It refuses one until it says that it takes these too.
fn viewing_audience(audience: &str) -> String {
    format!("{audience}#view-as")
}

/// The token of a viewing: `viewer` reads as `entity_id`.
pub(crate) fn encode_viewing_jwt(
    entity_id: Uuid,
    viewer: Uuid,
    session_id: Uuid,
    tenant_id: Option<Uuid>,
    signer: &JwtSigner,
    expiry_secs: u64,
    config: &Config,
) -> Result<String, AppError> {
    let mut claims = claims(
        entity_id,
        session_id,
        tenant_id,
        expiry_secs,
        &config.jwt_issuer,
        &viewing_audience(&config.jwt_audience),
    )?;
    claims.act = Some(Act {
        sub: viewer.to_string(),
    });
    sign(&claims, VIEWING_TYPE, signer)
}

pub fn encode_jwt_with(
    entity_id: Uuid,
    session_id: Uuid,
    tenant_id: Option<Uuid>,
    signer: &JwtSigner,
    expiry_secs: u64,
    issuer: &str,
    audience: &str,
) -> Result<String, AppError> {
    let claims = claims(
        entity_id,
        session_id,
        tenant_id,
        expiry_secs,
        issuer,
        audience,
    )?;
    sign(&claims, "JWT", signer)
}

/// What the header of an OAuth access token says it is (RFC 9068).
const OAUTH_TYPE: &str = "at+jwt";

/// Whom an OAuth access token is for. Not the audience of a session's token,
/// for the reason a viewing's has its own: an app's own server that checks
/// Atom's tokens by itself would let another app do all that the person may.
fn oauth_audience(audience: &str) -> String {
    format!("{audience}#oauth")
}

/// An app's access to a person's account. What it may do is not here: that is
/// asked of the database each time, by `cid`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OAuthClaims {
    pub iss: String,
    pub aud: String,
    pub sub: Uuid,
    pub client_id: String,
    /// The scopes the person agreed to, for whoever reads the token.
    pub scope: String,
    /// The grant's credential.
    pub cid: Uuid,
    /// The sign-in this came of: its refresh tokens have the same.
    pub family: Uuid,
    pub jti: Uuid,
    pub iat: i64,
    pub exp: i64,
}

/// What an OAuth access token says, but for what follows from the deployment.
pub(crate) struct OAuthToken<'a> {
    pub entity_id: Uuid,
    pub client_id: &'a str,
    pub scope: &'a str,
    pub credential_id: Uuid,
    pub family: Uuid,
}

/// Who a person is, for one app (OpenID Connect's ID token). It opens nothing
/// here: it names the app, not Atom, as the one it is for.
pub(crate) fn encode_id_token(
    claims: &serde_json::Map<String, serde_json::Value>,
    signer: &JwtSigner,
) -> Result<String, AppError> {
    sign(claims, "JWT", signer)
}

pub(crate) fn encode_oauth_jwt(
    token: OAuthToken<'_>,
    signer: &JwtSigner,
    config: &Config,
) -> Result<String, AppError> {
    let now = Utc::now().timestamp();
    let claims = OAuthClaims {
        iss: config.jwt_issuer.clone(),
        aud: oauth_audience(&config.jwt_audience),
        sub: token.entity_id,
        client_id: token.client_id.to_string(),
        scope: token.scope.to_string(),
        cid: token.credential_id,
        family: token.family,
        jti: Uuid::new_v4(),
        iat: now,
        exp: now.saturating_add_unsigned(config.oauth_provider.access_token_secs),
    };
    sign(&claims, OAUTH_TYPE, signer)
}

/// What `token`, an OAuth access token, says, once its signature, time and
/// audience hold. Whether the grant still does is for [`authenticate_token`].
pub(crate) async fn oauth_claims(state: &AppState, token: &str) -> Result<OAuthClaims, AppError> {
    if !state.config.oauth_provider.enabled || !says(token, OAUTH_TYPE) {
        return Err(AppError::unauthorized("invalid token"));
    }
    let keys = state.keys.read().await;
    let config = &state.config;
    let audience = oauth_audience(&config.jwt_audience);
    decode_jwt(token, &keys, &config.jwt_issuer, &audience)
}

async fn auth_from_oauth(state: &AppState, token: &str) -> Result<AuthContext, AppError> {
    let claims = oauth_claims(state, token).await?;
    let snapshot = credential_snapshot(state, claims.cid).await?;
    // The token names both; that they belong together is the database's word.
    if snapshot.entity_id != claims.sub || !snapshot.scoped {
        return Err(AppError::unauthorized("invalid token"));
    }
    check_credential_state(&snapshot)?;
    // Of several connections of one app, one may have ended alone.
    if !crate::oauth::tokens::lives(state.pool(), claims.family).await? {
        return Err(AppError::unauthorized("invalid token"));
    }
    stamp_usage(state, claims.cid).await;
    Ok(credential_auth_context(state, claims.cid, &snapshot))
}

fn sign<T: Serialize>(claims: &T, typ: &str, signer: &JwtSigner) -> Result<String, AppError> {
    let header = Header {
        typ: Some(typ.into()),
        alg: Algorithm::ES256,
        kid: Some(signer.kid.clone()),
        ..Header::default()
    };
    encode(&header, claims, &signer.key)
        .map_err(|e| AppError::Internal(anyhow::anyhow!("encode jwt: {e}")))
}

fn claims(
    entity_id: Uuid,
    session_id: Uuid,
    tenant_id: Option<Uuid>,
    expiry_secs: u64,
    issuer: &str,
    audience: &str,
) -> Result<Claims, AppError> {
    let now = usize::try_from(Utc::now().timestamp()).map_err(|_| {
        AppError::Internal(anyhow::anyhow!(
            "current time cannot be represented in JWT NumericDate"
        ))
    })?;
    let expiry_secs = usize::try_from(expiry_secs).map_err(|_| {
        AppError::Internal(anyhow::anyhow!(
            "JWT_EXPIRY_SECS cannot be represented in JWT NumericDate"
        ))
    })?;
    let expires_at = now.checked_add(expiry_secs).ok_or_else(|| {
        AppError::Internal(anyhow::anyhow!(
            "JWT_EXPIRY_SECS is too large to represent the JWT expiration"
        ))
    })?;
    Ok(Claims {
        iss: issuer.to_string(),
        aud: audience.to_string(),
        sub: entity_id.to_string(),
        sid: session_id.to_string(),
        tid: tenant_id.map(|t| t.to_string()),
        iat: now,
        exp: expires_at,
        act: None,
    })
}

fn decode_jwt<T: serde::de::DeserializeOwned>(
    token: &str,
    keys: &ActiveKeys,
    issuer: &str,
    audience: &str,
) -> Result<T, AppError> {
    let header =
        decode_header(token).map_err(|e| AppError::unauthorized(format!("invalid token: {e}")))?;

    let kid = header
        .kid
        .ok_or_else(|| AppError::unauthorized("token missing kid claim"))?;

    let key = keys
        .key_for(&kid)
        .ok_or_else(|| AppError::unauthorized("token signed with unknown or retired key"))?;

    let decoding_key = DecodingKey::from_ec_pem(key.public_key_pem.as_bytes())
        .map_err(|e| AppError::Internal(anyhow::anyhow!("decode key parse: {e}")))?;

    let mut validation = Validation::new(Algorithm::ES256);
    validation.validate_exp = true;
    validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    validation.set_issuer(&[issuer]);
    validation.set_audience(&[audience]);

    decode::<T>(token, &decoding_key, &validation)
        .map(|d| d.claims)
        .map_err(|e| AppError::unauthorized(format!("invalid token: {e}")))
}

// ─── API key ──────────────────────────────────────────────────────────────────

/// Shared codec for every `<prefix><32-hex-id>_<64-hex-secret>` credential
/// in this module — only the prefix differs. Two older, unparameterized
/// copies of this layout also exist in `identity::service`/`tenants::repo`
/// (a different return type each), left untouched here.
pub(crate) fn make_prefixed_token(prefix: &str, id: Uuid, secret_bytes: &[u8; 32]) -> String {
    let id_hex = hex::encode(id.as_bytes());
    let secret_hex = hex::encode(secret_bytes);
    format!("{prefix}{id_hex}_{secret_hex}")
}

pub(crate) fn parse_prefixed_token(prefix: &str, token: &str) -> Option<(Uuid, [u8; 32])> {
    let rest = token.strip_prefix(prefix)?;
    if rest.len() != 32 + 1 + 64 {
        return None;
    }
    let (id_hex, tail) = rest.split_at(32);
    let secret_hex = tail.strip_prefix('_')?;

    let id_bytes = hex::decode(id_hex).ok()?;
    let id: [u8; 16] = id_bytes.try_into().ok()?;

    let secret_bytes = hex::decode(secret_hex).ok()?;
    let secret: [u8; 32] = secret_bytes.try_into().ok()?;

    Some((Uuid::from_bytes(id), secret))
}

pub fn make_api_key(cred_id: Uuid, secret_bytes: &[u8; 32]) -> String {
    make_prefixed_token("atom_", cred_id, secret_bytes)
}

pub fn parse_api_key(key: &str) -> Option<(Uuid, [u8; 32])> {
    parse_prefixed_token("atom_", key)
}

// ─── Refresh token ────────────────────────────────────────────────────────────

/// Prefix distinguishing a refresh token from an `atom_` API key/shared key.
/// Refresh tokens authenticate only the `refreshToken` GraphQL mutation and
/// must never be accepted anywhere `atom_...` API keys are.
pub const REFRESH_TOKEN_PREFIX: &str = "atom_rt_";

pub fn make_refresh_token(token_id: Uuid, secret_bytes: &[u8; 32]) -> String {
    make_prefixed_token(REFRESH_TOKEN_PREFIX, token_id, secret_bytes)
}

pub fn parse_refresh_token(token: &str) -> Option<(Uuid, [u8; 32])> {
    parse_prefixed_token(REFRESH_TOKEN_PREFIX, token)
}

// ─── Token dispatch ───────────────────────────────────────────────────────────

async fn auth_from_token(state: &AppState, token: &str) -> Result<AuthContext, AppError> {
    // A refresh token must never authenticate as a Bearer/API-key credential.
    // It shares the `atom_` prefix family, so reject it here explicitly
    // rather than relying on `parse_api_key`'s incidental length mismatch.
    let exchanged = [
        REFRESH_TOKEN_PREFIX,
        crate::oauth::tokens::CODE_PREFIX,
        crate::oauth::tokens::REFRESH_PREFIX,
    ];
    if exchanged.iter().any(|prefix| token.starts_with(prefix)) {
        return Err(AppError::unauthorized("invalid credential"));
    }
    if token.starts_with("atom_") {
        return auth_from_api_key(state, token).await;
    }
    if says(token, OAUTH_TYPE) {
        return auth_from_oauth(state, token).await;
    }
    auth_from_jwt(state, token).await
}

/// A snapshot of the fields `auth_from_jwt` needs, regardless of whether they
/// came from a cache hit or a fresh Postgres load — one canonical check
/// function (`check_session_entity_tenant`) validates either shape
/// identically, so the deny logic can never drift between the cached and
/// uncached paths.
struct SessionEntityTenantSnapshot {
    session_entity_id: Uuid,
    revoked_at: Option<chrono::DateTime<Utc>>,
    expires_at: chrono::DateTime<Utc>,
    entity_tenant_id: Option<Uuid>,
    entity_status: EntityStatus,
    tenant_status: Option<TenantStatus>,
}

/// The existing session/entity/tenant join, unchanged from before caching was
/// introduced. This remains the single cache-miss loader — it is never split
/// into per-field queries.
async fn load_session_entity_tenant(
    pool: &Database,
    session_id: Uuid,
    entity_id: Uuid,
) -> Result<SessionEntityTenantSnapshot, AppError> {
    repository::load_session_entity_tenant(pool, session_id, entity_id).await
}

/// The one canonical set of deny checks for JWT/session authentication —
/// consumed identically whether `snapshot` came from a cache hit or a fresh
/// Postgres load.
fn check_session_entity_tenant(
    snapshot: &SessionEntityTenantSnapshot,
    expected_entity_id: Uuid,
    expected_tenant_id: Option<Uuid>,
) -> Result<(), AppError> {
    if snapshot.session_entity_id != expected_entity_id {
        return Err(AppError::unauthorized("session not found"));
    }
    if snapshot.revoked_at.is_some() {
        return Err(AppError::unauthorized("session revoked"));
    }
    if snapshot.expires_at < Utc::now() {
        return Err(AppError::unauthorized("session expired"));
    }
    if snapshot.entity_status != EntityStatus::Active {
        return Err(AppError::unauthorized("entity is not active"));
    }
    if expected_tenant_id != snapshot.entity_tenant_id {
        return Err(AppError::unauthorized("token tenant does not match entity"));
    }
    if let Some(tenant_status) = &snapshot.tenant_status {
        if *tenant_status != TenantStatus::Active {
            return Err(AppError::unauthorized("tenant is not active"));
        }
    }
    Ok(())
}

/// Pin the live authentication state before reading directory permissions.
/// The transport has already verified the secret or JWT. Only mutable state
/// needs checking again, without consulting the request cache.
pub(crate) async fn listing_snapshot(
    db: &Database,
    auth: &AuthContext,
) -> Result<crate::db::DbTransaction<'static>, AppError> {
    let mut tx = db.read_snapshot().await.map_err(crate::error::db_err)?;
    if let Some(id) = auth.session_id {
        let session = repository::load_session_entity_tenant(&mut tx, id, auth.entity_id).await?;
        check_session_entity_tenant(&session, auth.entity_id, auth.tenant_id)?;
    }
    if let Some(id) = auth.credential_id {
        repository::check_access_token(&mut tx, id, auth).await?;
    }
    Ok(tx)
}

fn jwt_auth_context(
    state: &AppState,
    entity_id: Uuid,
    session_id: Uuid,
    snapshot: &SessionEntityTenantSnapshot,
) -> AuthContext {
    AuthContext {
        entity_id,
        tenant_id: snapshot.entity_tenant_id,
        session_id: Some(session_id),
        cache: state.cache.clone(),
        ..Default::default()
    }
}

/// What `token`, a viewing's, says, once its signature, time and audience hold.
pub(crate) async fn viewing_claims(state: &AppState, token: &str) -> Result<Claims, AppError> {
    let keys = state.keys.read().await;
    let config = &state.config;
    let audience = viewing_audience(&config.jwt_audience);
    decode_jwt(token, &keys, &config.jwt_issuer, &audience)
}

/// Whether `token` says it is a viewing's. Nothing is verified: it only
/// chooses how the request is served, and a token that lies is refused there.
pub fn says_viewing(token: &str) -> bool {
    says(token, VIEWING_TYPE)
}

/// Whether the header of `token` names the type `typ`, unverified.
fn says(token: &str, typ: &str) -> bool {
    !token.starts_with("atom_")
        && decode_header(token).is_ok_and(|header| header.typ.as_deref() == Some(typ))
}

async fn auth_from_jwt(state: &AppState, token: &str) -> Result<AuthContext, AppError> {
    let keys = state.keys.read().await;
    let claims: Result<Claims, _> = decode_jwt(
        token,
        &keys,
        &state.config.jwt_issuer,
        &state.config.jwt_audience,
    );
    drop(keys);
    let claims = match claims {
        Ok(claims) => claims,
        // Last, since hardly any token is one: a viewing's, within a request
        // that may read as someone else, which asked about it in full.
        Err(error) => {
            let viewed = crate::view_as::current().ok_or(error)?;
            let sid = viewing_claims(state, token).await?.sid;
            return (viewed.session_id.is_some_and(|s| s.to_string() == sid))
                .then_some(viewed)
                .ok_or_else(|| AppError::unauthorized("another viewing's token"));
        }
    };

    let entity_id: Uuid = claims
        .sub
        .parse()
        .map_err(|_| AppError::unauthorized("invalid entity id in token"))?;
    let session_id: Uuid = claims
        .sid
        .parse()
        .map_err(|_| AppError::unauthorized("invalid session id in token"))?;
    let tenant_id: Option<Uuid> = claims
        .tid
        .as_deref()
        .map(|s| s.parse())
        .transpose()
        .map_err(|_| AppError::unauthorized("invalid tenant id in token"))?;

    let Some(cache) = &state.cache else {
        let snapshot = load_session_entity_tenant(state.pool(), session_id, entity_id).await?;
        check_session_entity_tenant(&snapshot, entity_id, tenant_id)?;
        return Ok(jwt_auth_context(state, entity_id, session_id, &snapshot));
    };

    let session_key = cache_keys::session(session_id);
    let entity_key = cache_keys::entity_status(entity_id);
    let tenant_key = tenant_id.map(cache_keys::tenant_status);

    // All three keys are known up front — the tenant key comes from the `tid`
    // claim, not from the entity entry as it does in `auth_from_api_key` — so
    // they are read in one pipelined round trip rather than three serial ones
    // on three separate pooled connections, before any request work starts.
    let mut batch_keys: Vec<&str> = vec![&session_key, &entity_key];
    if let Some(key) = &tenant_key {
        batch_keys.push(key);
    }
    let mut raw = cache.lookup_many(&batch_keys).await.into_iter();
    let session_raw = raw.next().unwrap_or_default();
    let entity_raw = raw.next().unwrap_or_default();
    let tenant_raw = raw.next();

    let session_lookup = cache
        .decode::<SessionCacheEntry>(CacheCategory::Session, &session_key, session_raw)
        .await;
    let entity_lookup = cache
        .decode::<EntityStatusCacheEntry>(CacheCategory::EntityStatus, &entity_key, entity_raw)
        .await;
    let tenant_lookup = match (&tenant_key, tenant_raw) {
        (Some(key), Some(raw)) => Some(
            cache
                .decode::<TenantStatusCacheEntry>(CacheCategory::TenantStatus, key, raw)
                .await,
        ),
        _ => None,
    };

    // Full cache hit across every key this token needs: validate entirely in
    // memory, no Postgres round trip.
    if let (Lookup::Hit(session), Lookup::Hit(entity)) = (&session_lookup, &entity_lookup) {
        let tenant_hit = match (&tenant_key, &tenant_lookup) {
            (None, _) => Some(None),
            (Some(_), Some(Lookup::Hit(tenant))) => Some(Some(tenant)),
            _ => None,
        };
        if let Some(tenant_opt) = tenant_hit {
            let snapshot = SessionEntityTenantSnapshot {
                session_entity_id: session.entity_id,
                revoked_at: session.revoked_at,
                expires_at: session.expires_at,
                entity_tenant_id: entity.tenant_id,
                entity_status: entity.status.clone(),
                tenant_status: tenant_opt.map(|t| t.status.clone()),
            };
            check_session_entity_tenant(&snapshot, entity_id, tenant_id)?;
            return Ok(jwt_auth_context(state, entity_id, session_id, &snapshot));
        }
    }

    // Any miss/dirty/unavailable key: fall back to the existing combined
    // query, unchanged, then best-effort populate whichever entries missed.
    let snapshot = load_session_entity_tenant(state.pool(), session_id, entity_id).await?;

    if let Lookup::Miss { version, epoch } = session_lookup {
        let entry = SessionCacheEntry {
            entity_id,
            revoked_at: snapshot.revoked_at,
            expires_at: snapshot.expires_at,
        };
        cache
            .try_populate(CacheCategory::Session, &session_key, version, epoch, &entry)
            .await;
    }
    if let Lookup::Miss { version, epoch } = entity_lookup {
        let entry = EntityStatusCacheEntry {
            status: snapshot.entity_status.clone(),
            tenant_id: snapshot.entity_tenant_id,
        };
        cache
            .try_populate(
                CacheCategory::EntityStatus,
                &entity_key,
                version,
                epoch,
                &entry,
            )
            .await;
    }
    // `tenant_key` is derived from the token's `tid` claim, but
    // `load_session_entity_tenant` joins tenants through `e.tenant_id` — so
    // `snapshot.tenant_status` describes the *entity's current* tenant. The
    // two differ whenever a token outlives a tenant move, and populating the
    // claim's key with the current tenant's payload would write one tenant's
    // status under another tenant's key (e.g. marking a suspended tenant
    // active for everyone, off a request that `check_session_entity_tenant`
    // is about to reject anyway). Only populate when the version we observed
    // belongs to the key the payload actually describes.
    if let (Some(tenant_key), Some(Lookup::Miss { version, epoch })) = (&tenant_key, tenant_lookup)
    {
        if let (Some(entity_tenant_id), Some(tenant_status)) =
            (snapshot.entity_tenant_id, &snapshot.tenant_status)
        {
            if *tenant_key == cache_keys::tenant_status(entity_tenant_id) {
                let entry = TenantStatusCacheEntry {
                    status: tenant_status.clone(),
                };
                cache
                    .try_populate(
                        CacheCategory::TenantStatus,
                        tenant_key,
                        version,
                        epoch,
                        &entry,
                    )
                    .await;
            }
        }
    }

    check_session_entity_tenant(&snapshot, entity_id, tenant_id)?;
    Ok(jwt_auth_context(state, entity_id, session_id, &snapshot))
}

/// A snapshot of every field `auth_from_api_key` needs, regardless of whether
/// it came from cache hits or a fresh Postgres load — one canonical function
/// (`verify_api_key_snapshot`) validates either shape identically.
struct CredentialSnapshot {
    entity_id: Uuid,
    tenant_id: Option<Uuid>,
    secret_hash: Option<String>,
    secret_lookup_hash: Option<Vec<u8>>,
    status: CredentialStatus,
    expires_at: Option<chrono::DateTime<Utc>>,
    scoped: bool,
    entity_status: EntityStatus,
    tenant_status: Option<TenantStatus>,
}

impl CredentialSnapshot {
    fn from_cache_entries(
        cred: &CredentialCacheEntry,
        entity: &EntityStatusCacheEntry,
        tenant: Option<&TenantStatusCacheEntry>,
    ) -> Self {
        Self {
            entity_id: cred.entity_id,
            // From the entity entry, not `cred` — see `CredentialCacheEntry`'s
            // doc comment for why the credential entry carries no tenant_id
            // of its own.
            tenant_id: entity.tenant_id,
            secret_hash: cred.secret_hash.clone(),
            secret_lookup_hash: cred.secret_lookup_hash.clone(),
            status: cred.status.clone(),
            expires_at: cred.expires_at,
            scoped: cred.scoped,
            entity_status: entity.status.clone(),
            tenant_status: tenant.map(|t| t.status.clone()),
        }
    }
}

fn credential_cache_entry(snapshot: &CredentialSnapshot) -> CredentialCacheEntry {
    CredentialCacheEntry {
        entity_id: snapshot.entity_id,
        status: snapshot.status.clone(),
        secret_hash: snapshot.secret_hash.clone(),
        secret_lookup_hash: snapshot.secret_lookup_hash.clone(),
        expires_at: snapshot.expires_at,
        scoped: snapshot.scoped,
    }
}

/// The existing credential/entity/tenant join, unchanged from before caching
/// was introduced. This remains the single cache-miss loader for all three
/// cached entities it touches — it is never split into per-field queries.
async fn load_credential_row(
    pool: &Database,
    cred_id: Uuid,
) -> Result<CredentialSnapshot, AppError> {
    repository::load_credential_row(pool, cred_id).await
}

/// The one canonical set of deny checks for API-key authentication —
/// consumed identically whether `snapshot` came from cache hits or a fresh
/// Postgres load. Secret verification runs before any state check, so a
/// caller holding only a credential ID cannot learn the token's
/// revoked/expired status — caching the row does not change this order.
fn verify_api_key_snapshot(
    snapshot: &CredentialSnapshot,
    secret_bytes: &[u8],
    kek: Option<&crate::config::SecretBytes>,
) -> Result<(), AppError> {
    let verified = match &snapshot.secret_lookup_hash {
        Some(stored) => {
            let kek = kek.ok_or_else(|| AppError::unauthorized("invalid api key"))?;
            crate::crypto::hmac_sha256_verify(kek.expose(), secret_bytes, stored)
        }
        None => {
            let hash = snapshot
                .secret_hash
                .as_deref()
                .ok_or_else(|| AppError::unauthorized("invalid credential"))?;
            use argon2::{
                password_hash::{PasswordHash, PasswordVerifier},
                Argon2,
            };
            let parsed = PasswordHash::new(hash)
                .map_err(|_| AppError::unauthorized("invalid credential"))?;
            Argon2::default()
                .verify_password(secret_bytes, &parsed)
                .is_ok()
        }
    };
    if !verified {
        return Err(AppError::unauthorized("invalid api key"));
    }
    check_credential_state(snapshot)
}

/// Whether the credential, its owner and the owner's tenant all hold now.
fn check_credential_state(snapshot: &CredentialSnapshot) -> Result<(), AppError> {
    if snapshot.status != CredentialStatus::Active {
        return Err(AppError::unauthorized("api key revoked"));
    }
    if let Some(exp) = snapshot.expires_at {
        if exp < Utc::now() {
            return Err(AppError::unauthorized("api key expired"));
        }
    }
    if snapshot.entity_status != EntityStatus::Active {
        return Err(AppError::unauthorized("entity is not active"));
    }
    if let Some(tenant_status) = &snapshot.tenant_status {
        if *tenant_status != TenantStatus::Active {
            return Err(AppError::unauthorized("tenant is not active"));
        }
    }
    Ok(())
}

/// Runs the shared post-verification steps (opportunistic verifier upgrade,
/// usage stamp, scoped-ceiling load) and builds the `AuthContext`. Shared by
/// every `auth_from_api_key` path (cached or not) so these never drift.
async fn finish_api_key_auth(
    state: &AppState,
    cred_id: Uuid,
    secret_bytes: &[u8],
    snapshot: &CredentialSnapshot,
) -> Result<AuthContext, AppError> {
    verify_api_key_snapshot(
        snapshot,
        secret_bytes,
        state.config.signing_keys.key_encryption_key.as_ref(),
    )?;

    // Opportunistic verifier upgrade: a token minted without a KEK verifies via
    // argon2, paying the KDF on every request. Once a KEK is configured, swap to
    // the keyed digest on first successful use. Best-effort — a failed upgrade
    // must never fail an otherwise-valid authentication. Guarded by the cache
    // barrier (not a bare DEL) so a concurrent reader can't repopulate the
    // credential cache entry with the stale verifier after this commits.
    if snapshot.secret_lookup_hash.is_none() {
        if let Some(kek) = state.config.signing_keys.key_encryption_key.as_ref() {
            let digest = crate::crypto::hmac_sha256(kek.expose(), secret_bytes);
            let credential_key = cache_keys::credential(cred_id);
            let result = crate::cache::invalidate::guarded_mutation(
                state.cache.as_deref(),
                CacheCategory::Credential,
                std::slice::from_ref(&credential_key),
                || async { repository::upgrade_verifier(state.pool(), cred_id, &digest).await },
            )
            .await;
            if let Err(err) = result {
                tracing::warn!(
                    credential_id = %cred_id,
                    error = %err,
                    "access-token verifier upgrade failed"
                );
            }
        }
    }

    stamp_usage(state, cred_id).await;
    Ok(credential_auth_context(state, cred_id, snapshot))
}

/// Usage stamp for the token listing ("revoke unused tokens"), throttled to
/// one write per credential per five minutes so the auth hot path stays
/// read-mostly. Best-effort: a failed stamp never fails authentication.
/// Not cached data, so no invalidation is needed.
async fn stamp_usage(state: &AppState, cred_id: Uuid) {
    if let Err(err) = repository::touch_usage(state.pool(), cred_id).await {
        tracing::warn!(
            credential_id = %cred_id,
            error = %err,
            "access-token usage stamp failed"
        );
    }
}

fn credential_auth_context(
    state: &AppState,
    cred_id: Uuid,
    snapshot: &CredentialSnapshot,
) -> AuthContext {
    AuthContext {
        entity_id: snapshot.entity_id,
        tenant_id: snapshot.tenant_id,
        session_id: None,
        credential_id: Some(cred_id),
        scoped: snapshot.scoped,
        viewer: None,
        claim: None,
        cache: state.cache.clone(),
    }
}

/// What a request with `headers` says it is made for.
pub fn claim_of(headers: &HeaderMap) -> Option<String> {
    let claim = headers.get(JOB_HEADER)?;
    Some(String::from_utf8_lossy(claim.as_bytes()).into_owned())
}

async fn auth_from_api_key(state: &AppState, key: &str) -> Result<AuthContext, AppError> {
    let (cred_id, secret_bytes) =
        parse_api_key(key).ok_or_else(|| AppError::unauthorized("malformed api key"))?;

    let snapshot = credential_snapshot(state, cred_id).await?;
    finish_api_key_auth(state, cred_id, &secret_bytes, &snapshot).await
}

/// The credential `cred_id` with its owner's state, from the cache where it is
/// there. Nothing about it is verified yet.
async fn credential_snapshot(
    state: &AppState,
    cred_id: Uuid,
) -> Result<CredentialSnapshot, AppError> {
    let Some(cache) = &state.cache else {
        return load_credential_row(state.pool(), cred_id).await;
    };

    let credential_key = cache_keys::credential(cred_id);
    let credential_lookup = cache
        .lookup::<CredentialCacheEntry>(CacheCategory::Credential, &credential_key)
        .await;

    if let Lookup::Hit(cred_entry) = &credential_lookup {
        let entity_key = cache_keys::entity_status(cred_entry.entity_id);
        let entity_lookup = cache
            .lookup::<EntityStatusCacheEntry>(CacheCategory::EntityStatus, &entity_key)
            .await;

        // Tenant context is derived from the entity's own (freshly
        // invalidated) cache entry, never from the credential entry: a
        // tenant move invalidates `entity_status` but not `credential`, so a
        // stale `cred_entry` would otherwise check the entity's *former*
        // tenant's status and hand the request an `AuthContext.tenant_id`
        // for a tenant the entity no longer belongs to.
        if let Lookup::Hit(entity_entry) = &entity_lookup {
            let tenant_key = entity_entry.tenant_id.map(cache_keys::tenant_status);
            let tenant_lookup = match &tenant_key {
                Some(k) => Some(
                    cache
                        .lookup::<TenantStatusCacheEntry>(CacheCategory::TenantStatus, k)
                        .await,
                ),
                None => None,
            };
            let tenant_hit = match (&tenant_key, &tenant_lookup) {
                (None, _) => Some(None),
                (Some(_), Some(Lookup::Hit(t))) => Some(Some(t)),
                _ => None,
            };
            if let Some(tenant_opt) = tenant_hit {
                return Ok(CredentialSnapshot::from_cache_entries(
                    cred_entry,
                    entity_entry,
                    tenant_opt,
                ));
            }
        }

        // Credential hit but entity/tenant status missed (or the entity's
        // current tenant's status wasn't cached): reuse the same combined
        // query the cold-start path uses below, and best-effort populate
        // whichever entries missed — always keyed off `row`'s freshly
        // joined entity_id/tenant_id, mirroring the cold-start path exactly,
        // never off the credential entry's stale copy.
        let row = load_credential_row(state.pool(), cred_id).await?;
        // `entity_key` (and the version observed for it) came from
        // `cred_entry.entity_id`, which is the credential entry's own,
        // possibly stale copy; the payload below comes from `row`. Populate
        // only when the two agree, so entity A's key can never be given
        // entity B's status and tenant.
        if let Lookup::Miss { version, epoch } = entity_lookup {
            if entity_key == cache_keys::entity_status(row.entity_id) {
                let entry = EntityStatusCacheEntry {
                    status: row.entity_status.clone(),
                    tenant_id: row.tenant_id,
                };
                cache
                    .try_populate(
                        CacheCategory::EntityStatus,
                        &entity_key,
                        version,
                        epoch,
                        &entry,
                    )
                    .await;
            }
        }
        if let (Some(tenant_id), Some(tenant_status)) = (row.tenant_id, &row.tenant_status) {
            let tenant_key = cache_keys::tenant_status(tenant_id);
            if let Lookup::Miss { version, epoch } = cache
                .lookup::<TenantStatusCacheEntry>(CacheCategory::TenantStatus, &tenant_key)
                .await
            {
                let entry = TenantStatusCacheEntry {
                    status: tenant_status.clone(),
                };
                cache
                    .try_populate(
                        CacheCategory::TenantStatus,
                        &tenant_key,
                        version,
                        epoch,
                        &entry,
                    )
                    .await;
            }
        }
        return Ok(row);
    }

    // Credential missed (or dirty/unavailable): one combined query loads
    // everything; populate the credential entry and, best-effort, the
    // entity/tenant entries too (each with its own freshly-observed version).
    let row = load_credential_row(state.pool(), cred_id).await?;

    if let Lookup::Miss { version, epoch } = credential_lookup {
        let entry = credential_cache_entry(&row);
        cache
            .try_populate(
                CacheCategory::Credential,
                &credential_key,
                version,
                epoch,
                &entry,
            )
            .await;
    }
    // Both keys are already known from `row`, so their version reads go out
    // in one pipelined round trip instead of two serial ones.
    let entity_key = cache_keys::entity_status(row.entity_id);
    let tenant_key = row.tenant_id.map(cache_keys::tenant_status);
    let mut batch_keys: Vec<&str> = vec![&entity_key];
    if let Some(key) = &tenant_key {
        batch_keys.push(key);
    }
    let mut raw = cache.lookup_many(&batch_keys).await.into_iter();
    let entity_raw = raw.next().unwrap_or_default();
    let tenant_raw = raw.next();

    if let Lookup::Miss { version, epoch } = cache
        .decode::<EntityStatusCacheEntry>(CacheCategory::EntityStatus, &entity_key, entity_raw)
        .await
    {
        let entry = EntityStatusCacheEntry {
            status: row.entity_status.clone(),
            tenant_id: row.tenant_id,
        };
        cache
            .try_populate(
                CacheCategory::EntityStatus,
                &entity_key,
                version,
                epoch,
                &entry,
            )
            .await;
    }
    if let (Some(tenant_key), Some(tenant_raw), Some(tenant_status)) =
        (&tenant_key, tenant_raw, &row.tenant_status)
    {
        if let Lookup::Miss { version, epoch } = cache
            .decode::<TenantStatusCacheEntry>(CacheCategory::TenantStatus, tenant_key, tenant_raw)
            .await
        {
            let entry = TenantStatusCacheEntry {
                status: tenant_status.clone(),
            };
            cache
                .try_populate(
                    CacheCategory::TenantStatus,
                    tenant_key,
                    version,
                    epoch,
                    &entry,
                )
                .await;
        }
    }

    Ok(row)
}

impl AuthContext {
    /// Credential management (minting or rewriting credentials) is never available
    /// to a scoped access token, even for its own entity — otherwise a
    /// least-privilege token could mint or widen a sibling credential and
    /// self-escalate. `Ok` for unscoped/JWT auth.
    pub fn reject_scoped_credential_management(&self) -> Result<(), AppError> {
        if self.scoped {
            return Err(AppError::Forbidden);
        }
        Ok(())
    }

    /// Returns the session id, or `Forbidden` for any access-token
    /// authentication (scoped or unscoped). `session_id` is `None` for every
    /// token-based auth path (see `finish_api_key_auth`/`finish_token_auth`)
    /// and `Some` only for JWT/cookie session auth, which never sets
    /// `scoped`; the `scoped` check is defense in depth, not load-bearing.
    /// Used by flows narrower than `reject_scoped_credential_management`'s
    /// "not scoped" bar — e.g. the self-service email-change request, which
    /// must not be reachable by *any* access token, unscoped included,
    /// because a token was never proof of a live, interactive login.
    pub fn require_session(&self) -> Result<Uuid, AppError> {
        match self.session_id {
            Some(session_id) if !self.scoped => Ok(session_id),
            _ => Err(AppError::Forbidden),
        }
    }
}

/// Validate a Bearer token (JWT or API key) and return the authenticated context.
/// Used by the gRPC layer, which bypasses the Axum extractor.
pub async fn authenticate_token(state: &AppState, token: &str) -> Result<AuthContext, AppError> {
    auth_from_token(state, token).await
}

pub fn token_from_headers(
    headers: &HeaderMap,
) -> Result<Option<(&str, AuthTokenSource)>, AppError> {
    if let Some(value) = headers.get(header::AUTHORIZATION) {
        let value = value
            .to_str()
            .map_err(|_| AppError::unauthorized("invalid Authorization header"))?;
        let token = value
            .strip_prefix("Bearer ")
            .ok_or_else(|| AppError::unauthorized("Authorization header must use Bearer"))?;
        return Ok(Some((token, AuthTokenSource::Authorization)));
    }

    let token = cookie(headers, VIEW_COOKIE_NAME).or_else(|| cookie(headers, AUTH_COOKIE_NAME));
    Ok(token.map(|token| (token, AuthTokenSource::Cookie)))
}

/// The value of the cookie `name`, when it has one.
pub fn cookie<'h>(headers: &'h HeaderMap, name: &str) -> Option<&'h str> {
    cookies(headers)
        .filter_map(|part| part.split_once('='))
        .find(|(n, v)| *n == name && !v.trim().is_empty())
        .map(|(_, v)| v.trim())
}

/// Each `name=value`. HTTP/2 may bring them in several headers.
fn cookies(headers: &HeaderMap) -> impl Iterator<Item = &str> {
    (headers.get_all(header::COOKIE).iter())
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';').map(str::trim))
}

/// Has the request come from nobody: without the cookies that sign it in.
pub fn forget_caller(headers: &mut HeaderMap) {
    let ours = [VIEW_COOKIE_NAME, AUTH_COOKIE_NAME, REFRESH_COOKIE_NAME];
    let others: Vec<_> = cookies(headers)
        .filter(|part| !ours.contains(&part.split('=').next().unwrap_or_default()))
        .collect();
    let others = HeaderValue::from_str(&others.join("; "));
    headers.remove(header::COOKIE);
    if let Ok(others) = others {
        headers.insert(header::COOKIE, others);
    }
}

pub fn is_unsafe_method(method: &Method) -> bool {
    !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

/// A request that changes something with a cookie comes from one of Atom's own
/// pages, or from an origin the deployment lists.
pub fn require_trusted_origin(headers: &HeaderMap, config: &Config) -> Result<(), AppError> {
    if is_same_origin(headers, config) {
        return Ok(());
    }
    require_listed_origin(headers, &config.cors_allowed_origins)
}

/// A page's origin is one the deployment lists. The page's own address does
/// not count: another site can have its name lead to Atom.
pub fn require_listed_origin(
    headers: &HeaderMap,
    allowed_origins: &[String],
) -> Result<(), AppError> {
    if let Some(origin) = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
    {
        return check_allowed_origin(origin, allowed_origins);
    }

    if let Some(referer) = headers
        .get(header::REFERER)
        .and_then(|value| value.to_str().ok())
    {
        let parsed = url::Url::parse(referer).map_err(|_| AppError::Forbidden)?;
        let Some(host) = parsed.host_str() else {
            return Err(AppError::Forbidden);
        };
        let mut origin = format!("{}://{}", parsed.scheme(), host);
        if let Some(port) = parsed.port() {
            origin.push(':');
            origin.push_str(&port.to_string());
        }
        return check_allowed_origin(&origin, allowed_origins);
    }

    Err(AppError::Forbidden)
}

/// Whether the page that asks is served from the address it asks. Browsers say
/// so in `Sec-Fetch-Site`, which no page can set. They leave it out over plain
/// HTTP to another machine: there the origin must be the host asked, and only
/// where cookies go over plain HTTP at all.
fn is_same_origin(headers: &HeaderMap, config: &Config) -> bool {
    let text = |name| {
        headers
            .get(name)
            .and_then(|v: &HeaderValue| v.to_str().ok())
    };
    match text(HeaderName::from_static("sec-fetch-site")) {
        Some(site) => site == "same-origin",
        None if config.auth_cookie_secure => false,
        None => match (text(header::ORIGIN), text(header::HOST)) {
            (Some(origin), Some(host)) => origin.strip_prefix("http://") == Some(host),
            _ => false,
        },
    }
}

fn check_allowed_origin(origin: &str, allowed_origins: &[String]) -> Result<(), AppError> {
    let origin = origin.trim_end_matches('/');
    if allowed_origins
        .iter()
        .any(|allowed| allowed.trim_end_matches('/') == origin)
    {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

// ─── Admin authorization ──────────────────────────────────────────────────────

/// Where a capability check applies: the platform, a tenant, or one object.
/// Each becomes a check in Atom's app (see [`crate::authz::proton::Check::of`]).
#[derive(Debug, Clone, Copy)]
pub enum Scope {
    /// Above any tenant: the platform's one record.
    Platform,
    /// A tenant.
    Tenant(Uuid),
    /// One object: a caller, when the app has a model of it.
    Object(Uuid),
}

/// Whether the app allows the caller `capability_name` at `scope`.
pub async fn has_capability_in_scope(
    pool: &Database,
    auth: &AuthContext,
    capability_name: &str,
    scope: Scope,
) -> Result<bool, AppError> {
    crate::authz::proton::allows_any(pool, auth, &[(capability_name, scope)]).await
}

/// Forbidden unless the app allows the caller any of `checks`.
pub async fn require_any_capability(
    pool: &Database,
    auth: &AuthContext,
    checks: &[(&str, Scope)],
) -> Result<(), AppError> {
    match crate::authz::proton::allows_any(pool, auth, checks).await? {
        true => Ok(()),
        false => Err(AppError::Forbidden),
    }
}

pub fn scope_for_tenant(tenant_id: Option<Uuid>) -> Scope {
    match tenant_id {
        Some(tenant_id) => Scope::Tenant(tenant_id),
        None => Scope::Platform,
    }
}

pub async fn require_read_access(
    pool: &Database,
    auth: &AuthContext,
    tenant_id: Option<Uuid>,
    object_id: Uuid,
) -> Result<(), AppError> {
    let tenant_scope = scope_for_tenant(tenant_id);
    require_any_capability(
        pool,
        auth,
        &[
            ("read", Scope::Object(object_id)),
            ("manage", Scope::Object(object_id)),
            ("read", tenant_scope),
            ("manage", tenant_scope),
        ],
    )
    .await
}

pub async fn require_explain_access(pool: &Database, auth: &AuthContext) -> Result<(), AppError> {
    crate::authz::proton::require(
        pool,
        auth,
        crate::authz::proton::Check::platform(auth, "manage_platform"),
    )
    .await
}

/// Convenience for the common platform-`manage` check used by the existing
/// `RequireManage` extractor and admin hygiene endpoints.
pub async fn has_global_manage(pool: &Database, auth: &AuthContext) -> Result<bool, AppError> {
    crate::authz::proton::allowed(
        pool,
        auth,
        crate::authz::proton::Check::platform(auth, "manage_platform"),
    )
    .await
}

/// Imperative gate: returns `Forbidden` if the entity does not hold the
/// requested capability at the given scope. Use from handlers that need a
/// finer check than `RequireManage`.
pub async fn require_capability(
    pool: &Database,
    auth: &AuthContext,
    capability_name: &str,
    scope: Scope,
) -> Result<(), AppError> {
    if has_capability_in_scope(pool, auth, capability_name, scope).await? {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

// ─── Axum extractors ──────────────────────────────────────────────────────────

#[async_trait]
impl<S> FromRequestParts<S> for AuthContext
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let app_state = AppState::from_ref(state);

        let (token, source) = token_from_headers(&parts.headers)?
            .ok_or_else(|| AppError::unauthorized("missing authentication"))?;
        if source == AuthTokenSource::Cookie && is_unsafe_method(&parts.method) {
            require_trusted_origin(&parts.headers, &app_state.config)?;
        }

        let mut auth = auth_from_token(&app_state, token).await?;
        auth.claim = claim_of(&parts.headers);
        if source == AuthTokenSource::Cookie {
            let caller = parts.extensions.get::<Caller>().cloned();
            (caller.unwrap_or_default()).check(&parts.headers, auth.entity_id)?;
        }
        Ok(auth)
    }
}

#[async_trait]
impl<S> FromRequestParts<S> for RequireManage
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let app_state = AppState::from_ref(state);
        let auth = AuthContext::from_request_parts(parts, state).await?;

        if !has_global_manage(app_state.pool(), &auth).await? {
            return Err(AppError::Forbidden);
        }

        Ok(RequireManage(auth))
    }
}

/// Who is asking, as a callout's request describes them.
impl From<&AuthContext> for crate::callout::envelope::Actor {
    fn from(auth: &AuthContext) -> Self {
        Self {
            entity_id: auth.entity_id.to_string(),
            tenant_id: auth.tenant_id.map(|t| t.to_string()).unwrap_or_default(),
            scope: if auth.credential_id.is_some() {
                "access_token".to_string()
            } else if auth.session_id.is_some() {
                "session".to_string()
            } else {
                String::new()
            },
            credential_id: auth
                .credential_id
                .map(|c| c.to_string())
                .unwrap_or_default(),
            source_ip: String::new(),
            user_agent: String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use jsonwebtoken::{Algorithm, Header};
    use serde_json::Value;
    use uuid::Uuid;

    use super::{make_api_key, parse_api_key, require_trusted_origin, Claims};
    use crate::config::Config;
    use axum::http::HeaderMap;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        pairs
            .iter()
            .map(|(k, v)| (k.parse().unwrap(), v.parse().unwrap()))
            .collect()
    }

    #[test]
    fn only_atoms_own_pages_and_listed_origins_may_write_with_a_cookie() {
        let mut config = Config::for_tests();
        config.cors_allowed_origins = vec!["https://app.example.com".into()];
        let ok = |config: &Config, h: &[(&'static str, &str)]| {
            require_trusted_origin(&headers(h), config).is_ok()
        };

        config.auth_cookie_secure = true;
        let host = ("host", "atom.example.com");
        assert!(ok(&config, &[host, ("sec-fetch-site", "same-origin")]));
        for site in ["same-site", "cross-site", "none"] {
            assert!(!ok(
                &config,
                &[
                    host,
                    ("sec-fetch-site", site),
                    ("origin", "https://evil.test")
                ]
            ));
        }
        assert!(ok(
            &config,
            &[
                host,
                ("sec-fetch-site", "cross-site"),
                ("origin", "https://app.example.com")
            ]
        ));
        // A page over plain HTTP is not the one over HTTPS.
        assert!(!ok(&config, &[host, ("origin", "http://atom.example.com")]));

        // A machine on the local network, over plain HTTP.
        config.auth_cookie_secure = false;
        let host = ("host", "10.0.0.5:8080");
        assert!(ok(&config, &[host, ("origin", "http://10.0.0.5:8080")]));
        assert!(!ok(&config, &[host, ("origin", "http://10.0.0.5:9090")]));
        assert!(!ok(&config, &[host, ("origin", "null")]));
        assert!(!ok(&config, &[host]));
    }

    #[test]
    fn api_key_encoding_matches_the_v1_persisted_contract() {
        let contract: Value =
            serde_json::from_str(include_str!("../../../api/v1/persisted-semantics.json"))
                .expect("valid persisted-semantics contract");
        let encodings = &contract["encodings"];
        assert_eq!(encodings["apiKeyPrefix"], "atom_");
        assert_eq!(
            encodings["apiKeyCanonicalFormat"],
            "atom_<32-lowercase-hex-credential-id>_<64-lowercase-hex-secret>"
        );
        assert_eq!(encodings["apiKeyAcceptedHexCase"], "case_insensitive");

        let credential_id = Uuid::parse_str("00112233-4455-6677-8899-aabbccddeeff").expect("UUID");
        let secret = [0xabu8; 32];
        let canonical = make_api_key(credential_id, &secret);
        assert_eq!(
            canonical,
            "atom_00112233445566778899aabbccddeeff_abababababababababababababababababababababababababababababababab"
        );
        assert_eq!(parse_api_key(&canonical), Some((credential_id, secret)));
        assert_eq!(
            parse_api_key(&canonical.to_ascii_uppercase().replacen("ATOM_", "atom_", 1)),
            Some((credential_id, secret))
        );
        assert!(parse_api_key("atom_0011_deadbeef").is_none());
    }

    #[test]
    fn jwt_header_and_claim_serialization_match_the_v1_contract() {
        use std::collections::BTreeSet;

        let contract: Value =
            serde_json::from_str(include_str!("../../../api/v1/jwt-contract.json"))
                .expect("valid JWT v1 contract");
        let header = Header {
            alg: Algorithm::ES256,
            kid: Some("v1-signing-key".to_string()),
            ..Header::default()
        };
        let serialized_header = serde_json::to_value(&header).expect("serialize JWT header");
        let header_keys = serialized_header
            .as_object()
            .expect("JWT header object")
            .keys()
            .cloned()
            .collect::<BTreeSet<_>>();
        let contract_header_keys = contract["header"]["requiredProperties"]
            .as_array()
            .expect("header property array")
            .iter()
            .map(|value| value.as_str().expect("header property").to_string())
            .collect::<BTreeSet<_>>();
        assert_eq!(header_keys, contract_header_keys);
        assert_eq!(
            serialized_header["typ"],
            contract["header"]["issuedValues"]["typ"]
        );
        assert_eq!(
            serialized_header["alg"],
            contract["header"]["issuedValues"]["alg"]
        );
        assert_eq!(serialized_header["kid"], "v1-signing-key");

        let entity_id =
            Uuid::parse_str("00112233-4455-6677-8899-aabbccddeeff").expect("entity UUID");
        let session_id =
            Uuid::parse_str("10213243-5465-7687-98a9-bacbdcedfe0f").expect("session UUID");
        let claims = Claims {
            iss: "https://issuer.example".to_string(),
            aud: "atom-consumer".to_string(),
            sub: entity_id.to_string(),
            sid: session_id.to_string(),
            tid: None,
            iat: 1_700_000_000,
            act: None,
            exp: 1_700_003_600,
        };
        let serialized_claims = serde_json::to_value(&claims).expect("serialize JWT claims");
        let claim_keys = serialized_claims
            .as_object()
            .expect("JWT claim object")
            .keys()
            .cloned()
            .collect::<BTreeSet<_>>();
        let contract_claim_keys = contract["claims"]["issuedProperties"]
            .as_array()
            .expect("claim property array")
            .iter()
            .map(|value| value.as_str().expect("claim property").to_string())
            .collect::<BTreeSet<_>>();
        assert_eq!(claim_keys, contract_claim_keys);
        assert_eq!(serialized_claims["sub"], entity_id.to_string());
        assert_eq!(serialized_claims["sid"], session_id.to_string());
        assert!(serialized_claims["tid"].is_null());
        assert_eq!(
            serialized_claims["exp"].as_u64().unwrap() - serialized_claims["iat"].as_u64().unwrap(),
            3600
        );
        assert_eq!(contract["permissionsInToken"], false);

        let auth_source = include_str!("auth.rs");
        for required in [
            "alg: Algorithm::ES256",
            "kid: Some(signer.kid.clone())",
            "let mut validation = Validation::new(Algorithm::ES256);",
            "validation.set_required_spec_claims(&[\"exp\", \"iss\", \"aud\", \"sub\"]);",
            "validation.set_issuer(&[issuer]);",
            "validation.set_audience(&[audience]);",
            "token missing kid claim",
            "token signed with unknown or retired key",
        ] {
            assert!(
                auth_source.contains(required),
                "missing JWT semantic: {required}"
            );
        }
    }

    #[test]
    fn refresh_token_encoding_round_trips_and_rejects_malformed_input() {
        use super::{make_refresh_token, parse_refresh_token};

        let token_id = Uuid::parse_str("00112233-4455-6677-8899-aabbccddeeff").expect("UUID");
        let secret = [0xcdu8; 32];
        let encoded = make_refresh_token(token_id, &secret);
        assert_eq!(
            encoded,
            format!(
                "atom_rt_00112233445566778899aabbccddeeff_{}",
                hex::encode(secret)
            )
        );
        assert_eq!(parse_refresh_token(&encoded), Some((token_id, secret)));

        // Case-insensitive hex, like the API-key format.
        assert_eq!(
            parse_refresh_token(
                &encoded
                    .to_ascii_uppercase()
                    .replacen("ATOM_RT_", "atom_rt_", 1)
            ),
            Some((token_id, secret))
        );

        // Malformed / truncated / wrong-prefix inputs never parse.
        assert!(parse_refresh_token("atom_rt_0011_deadbeef").is_none());
        assert!(parse_refresh_token("atom_00112233445566778899aabbccddeeff_cd").is_none());
        assert!(parse_refresh_token("not-a-token").is_none());

        // A refresh token must never parse as a plain API key or vice versa —
        // the two formats are disjoint despite sharing the `atom_` family.
        assert!(super::parse_api_key(&encoded).is_none());

        // The dispatch guard in `auth_from_token` matches on this exact
        // prefix; keep the constant and the format's literal prefix in sync
        // (a DB-gated end-to-end check of the full `authenticate_token` path
        // lives in `tests/it/m51_refresh_tokens.rs`).
        assert!(encoded.starts_with(super::REFRESH_TOKEN_PREFIX));
    }
}
