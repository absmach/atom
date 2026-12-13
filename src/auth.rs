mod repository;

use crate::db::Database;
use axum::{
    async_trait,
    extract::{FromRef, FromRequestParts},
    http::{header, request::Parts, HeaderMap, Method},
};
use chrono::Utc;
use jsonwebtoken::{
    decode, decode_header, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    cache::{
        entries::{
            CredentialCacheEntry, EntityStatusCacheEntry, SessionCacheEntry, TenantStatusCacheEntry,
        },
        keys as cache_keys, CacheCategory, Lookup,
    },
    error::AppError,
    keys::{ActiveKeys, LoadedKey},
    models::enums::{CredentialStatus, Effect, EntityStatus, ScopeKind, TenantStatus},
    state::AppState,
};

pub const AUTH_COOKIE_NAME: &str = "atom_token";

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
    /// True when authenticated by a *scoped* access token — its authority is
    /// capped by `ceiling`. Fails closed: a scoped token with an empty ceiling
    /// grants nothing.
    pub scoped: bool,
    /// The loaded permission ceiling for a scoped access token; `None` for
    /// unscoped tokens and JWT/session auth (no cap).
    pub ceiling: Option<std::sync::Arc<crate::authz::repo::CredentialCeiling>>,
    /// Where the authenticating token came from (`Authorization: Bearer` vs
    /// `atom_token` cookie). `None` in synthetic/test contexts or non-HTTP
    /// transports.
    pub token_source: Option<AuthTokenSource>,
    /// The cache backing this request's grant-expansion lookups (see
    /// `src/cache/mod.rs`). Carried here — rather than threaded as an extra
    /// parameter through every capability gate (`has_capability_in_scope`,
    /// `require_any_capability`, ...) and through `authz::engine::evaluate`/
    /// `explain` — because those have dozens of call sites across the
    /// codebase, while `AuthContext` is constructed in exactly a few places.
    /// `None` reproduces pre-caching behavior exactly.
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

pub fn encode_jwt_with(
    entity_id: Uuid,
    session_id: Uuid,
    tenant_id: Option<Uuid>,
    signer: &JwtSigner,
    expiry_secs: u64,
    issuer: &str,
    audience: &str,
) -> Result<String, AppError> {
    let header = Header {
        alg: Algorithm::ES256,
        kid: Some(signer.kid.clone()),
        ..Header::default()
    };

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
    let claims = Claims {
        iss: issuer.to_string(),
        aud: audience.to_string(),
        sub: entity_id.to_string(),
        sid: session_id.to_string(),
        tid: tenant_id.map(|t| t.to_string()),
        iat: now,
        exp: expires_at,
    };

    encode(&header, &claims, &signer.key)
        .map_err(|e| AppError::Internal(anyhow::anyhow!("encode jwt: {e}")))
}

fn decode_jwt(
    token: &str,
    keys: &ActiveKeys,
    issuer: &str,
    audience: &str,
) -> Result<Claims, AppError> {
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

    decode::<Claims>(token, &decoding_key, &validation)
        .map(|d| d.claims)
        .map_err(|e| AppError::unauthorized(format!("invalid token: {e}")))
}

// ─── API key ──────────────────────────────────────────────────────────────────

/// Shared codec for every `<prefix><32-hex-id>_<64-hex-secret>` credential
/// in this module — only the prefix differs. Two older, unparameterized
/// copies of this layout also exist in `identity::service`/`tenants::repo`
/// (a different return type each), left untouched here.
fn make_prefixed_token(prefix: &str, id: Uuid, secret_bytes: &[u8; 32]) -> String {
    let id_hex = hex::encode(id.as_bytes());
    let secret_hex = hex::encode(secret_bytes);
    format!("{prefix}{id_hex}_{secret_hex}")
}

fn parse_prefixed_token(prefix: &str, token: &str) -> Option<(Uuid, [u8; 32])> {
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
    if token.starts_with(REFRESH_TOKEN_PREFIX) {
        return Err(AppError::unauthorized("invalid credential"));
    }
    if token.starts_with("atom_") {
        return auth_from_api_key(state, token).await;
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

async fn auth_from_jwt(state: &AppState, token: &str) -> Result<AuthContext, AppError> {
    let keys = state.keys.read().await;
    let claims = decode_jwt(
        token,
        &keys,
        &state.config.jwt_issuer,
        &state.config.jwt_audience,
    )?;
    drop(keys);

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

    // Usage stamp for the token listing ("revoke unused tokens"), throttled to
    // one write per credential per five minutes so the auth hot path stays
    // read-mostly. Best-effort: a failed stamp never fails authentication.
    // Not cached data, so no invalidation is needed.
    if let Err(err) = repository::touch_usage(state.pool(), cred_id).await {
        tracing::warn!(
            credential_id = %cred_id,
            error = %err,
            "access-token usage stamp failed"
        );
    }

    // Scoped access tokens carry a permission ceiling loaded here once per
    // request and intersected with the owner's live grants at every
    // authorization point.
    let ceiling = if snapshot.scoped {
        let ceiling: crate::authz::repo::CredentialCeiling = crate::cache::cached_or_load(
            state.cache.as_deref(),
            CacheCategory::CredentialCeiling,
            &cache_keys::cred_ceiling(cred_id),
            || crate::authz::repo::load_credential_ceiling(state.pool(), cred_id),
        )
        .await?;
        Some(std::sync::Arc::new(ceiling))
    } else {
        None
    };

    Ok(AuthContext {
        entity_id: snapshot.entity_id,
        tenant_id: snapshot.tenant_id,
        session_id: None,
        credential_id: Some(cred_id),
        scoped: snapshot.scoped,
        ceiling,
        token_source: None,
        cache: state.cache.clone(),
    })
}

/// The configured runner credential is reserved for the three agent operations.
/// Always authenticate its live row, independently of the general token cache.
pub(crate) async fn authenticate_runner(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<AuthContext, AppError> {
    let Some((token, AuthTokenSource::Authorization)) = token_from_headers(headers)? else {
        return Err(AppError::unauthorized(
            "runner requires bearer authentication",
        ));
    };
    let (id, secret) = parse_api_key(token).ok_or(AppError::Forbidden)?;
    if !state.config.agents.enabled || state.config.agents.credential_id != Some(id) {
        return Err(AppError::Forbidden);
    }
    let row = load_credential_row(state.pool(), id).await?;
    let mut auth = finish_api_key_auth(state, id, &secret, &row).await?;
    if auth.scoped || auth.ceiling.is_some() {
        return Err(AppError::Forbidden);
    }
    auth.token_source = Some(AuthTokenSource::Authorization);
    Ok(auth)
}

async fn auth_from_api_key(state: &AppState, key: &str) -> Result<AuthContext, AppError> {
    let (cred_id, secret_bytes) =
        parse_api_key(key).ok_or_else(|| AppError::unauthorized("malformed api key"))?;

    // A runner must never acquire ordinary self-service, GraphQL, MCP or
    // gRPC authority, even when dispatch or scheduling is stopped.
    if state.config.agents.credential_id == Some(cred_id) {
        return Err(AppError::Forbidden);
    }

    let Some(cache) = &state.cache else {
        let row = load_credential_row(state.pool(), cred_id).await?;
        return finish_api_key_auth(state, cred_id, &secret_bytes, &row).await;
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
                let snapshot =
                    CredentialSnapshot::from_cache_entries(cred_entry, entity_entry, tenant_opt);
                return finish_api_key_auth(state, cred_id, &secret_bytes, &snapshot).await;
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
        return finish_api_key_auth(state, cred_id, &secret_bytes, &row).await;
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

    finish_api_key_auth(state, cred_id, &secret_bytes, &row).await
}

impl AuthContext {
    /// Load the authenticated entity's canonical grant expansion for one
    /// authorization decision. This deliberately hits the DB (or, when
    /// caching is enabled, the cache-aside path backed by `self.cache`) on
    /// each gate/PDP entry so policy writes take effect for the next check,
    /// even inside a multi-field GraphQL request. This is the single
    /// canonical cache-aware grants loader; `authz::engine`'s delegated
    /// (non-self-check) path shares the same cache category via
    /// `load_decision_context`, keyed the same way.
    pub async fn effective_grants(
        &self,
        pool: &Database,
    ) -> Result<std::sync::Arc<Vec<crate::authz::repo::EffectiveGrant>>, AppError> {
        crate::cache::cached_or_load(
            self.cache.as_deref(),
            CacheCategory::Grants,
            &cache_keys::grants(self.entity_id),
            || crate::authz::repo::effective_grants_for_subject(pool, self.entity_id),
        )
        .await
        .map(std::sync::Arc::new)
    }

    /// The permission ceiling to apply when `subject_id` is the token owner
    /// acting on its own behalf. Returns `None` for unscoped/JWT auth and for
    /// decisions about a *different* subject (delegated `authz.check`), where the
    /// caller's token must not alter the subject's decision.
    pub fn ceiling_for(&self, subject_id: Uuid) -> Option<&crate::authz::repo::CredentialCeiling> {
        if self.scoped && subject_id == self.entity_id {
            self.ceiling.as_deref()
        } else {
            None
        }
    }

    /// The credential whose ceiling must filter an authorized listing when the
    /// listed subject is the token owner itself. `None` for unscoped/JWT auth
    /// and for delegated listings about another subject (the caller's ceiling
    /// caps its right to *invoke* the listing via the gates, not the other
    /// subject's answer — same rule as `ceiling_for`). Passed into the listing
    /// SQL, which intersects the owner's grants with the token's unconditional
    /// ceiling entries.
    pub fn ceiling_credential_for(&self, subject_id: Uuid) -> Option<Uuid> {
        self.ceiling_for(subject_id).and(self.credential_id)
    }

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

    /// Rejects ambient browser cookies (`AuthTokenSource::Cookie`).
    ///
    /// Builder endpoints (`appSpec`, `planAppSpec`, `applyAppSpec`, and MCP)
    /// must only be invoked with an explicit Bearer credential (or internal
    /// non-HTTP/test contexts where `token_source` is `None`), never via an
    /// ambient browser cookie.
    pub fn require_builder_bearer(&self) -> Result<(), AppError> {
        if self.token_source == Some(AuthTokenSource::Cookie) {
            return Err(AppError::Forbidden);
        }
        Ok(())
    }

    /// Rejects both ambient cookies and interactive JWT sessions, requiring an
    /// explicit access-token credential (`credential_id.is_some()`, `session_id.is_none()`).
    pub fn require_builder_token_credential(&self) -> Result<(), AppError> {
        self.require_builder_bearer()?;
        if self.session_id.is_some() || self.credential_id.is_none() {
            return Err(AppError::Forbidden);
        }
        Ok(())
    }
}

/// Whether a scoped token's `ceiling` permits `action_id` at `scopes`. `None`
/// (unscoped token, JWT, or system/background context) imposes no cap. A scoped
/// ceiling that does not match — including an empty one — returns `false`, so the
/// gate fails closed. Conditional ceiling entries cannot satisfy the coarse gate
/// (`gate_action_allows` requires an unconditional allow), matching the gate's own
/// treatment of conditional grants.
fn ceiling_permits_gate(
    ceiling: Option<&crate::authz::repo::CredentialCeiling>,
    action_id: Uuid,
    scopes: &[ScopeCheck],
) -> bool {
    match ceiling {
        Some(ceiling) => gate_action_allows(&ceiling.entries, action_id, scopes),
        None => true,
    }
}

/// Validate a Bearer token (JWT or API key) and return the authenticated context.
/// Used by the gRPC layer, which bypasses the Axum extractor.
pub async fn authenticate_token(state: &AppState, token: &str) -> Result<AuthContext, AppError> {
    auth_from_token(state, token).await
}

/// Validate a token and record the HTTP [`AuthTokenSource`] it was extracted
/// from on the returned [`AuthContext`].
pub async fn authenticate_token_with_source(
    state: &AppState,
    token: &str,
    source: AuthTokenSource,
) -> Result<AuthContext, AppError> {
    let mut auth = auth_from_token(state, token).await?;
    auth.token_source = Some(source);
    Ok(auth)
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

    Ok(cookie_token(headers).map(|token| (token, AuthTokenSource::Cookie)))
}

fn cookie_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::COOKIE)?.to_str().ok()?;
    for part in value.split(';') {
        let (name, value) = part.trim().split_once('=')?;
        if name == AUTH_COOKIE_NAME && !value.trim().is_empty() {
            return Some(value.trim());
        }
    }
    None
}

pub fn is_unsafe_method(method: &Method) -> bool {
    !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

pub fn require_trusted_origin(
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

/// Scope an authorisation gate evaluates against. M4 introduces tenant and
/// object-scoped gates so endpoints can check the protected object they mutate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    /// Platform layer (the top of the hierarchy). Matches a binding with
    /// `scope_kind = 'platform'`.
    Platform,
    /// Tenant layer. Matches a binding with `scope_kind = 'tenant'` and
    /// `scope_ref = <tenant>`, or a `platform` binding (which inherits).
    Tenant(Uuid),
    /// Collection / object-type layer (e.g. `resource:posts`). Matches a binding
    /// with `scope_kind = 'object_type'` and `scope_ref = <object_type>`,
    /// `scope_kind = 'object_kind'` and `scope_ref = <object_kind>`, or
    /// `tenant` / `platform` bindings.
    ObjectType {
        tenant_id: Option<Uuid>,
        object_kind: String,
        object_type: String,
    },
    /// Exact object layer. Matches a binding with `scope_kind = 'object'` and
    /// `scope_ref = <object>`, or a `platform` binding (which inherits).
    Object(Uuid),
}

/// Returns true if `entity_id` holds an `allow` binding granting
/// `capability_name` at the supplied scope. Direct entity bindings, group
/// bindings, capability grants, and role grants (with the named capability in
/// the role) are all considered.
///
/// `Scope::Platform` matches only platform-scope bindings.
/// `Scope::Tenant(t)` matches tenant-scope bindings whose ref equals `t`, exact
/// object grants do the same for `scope_kind = object`, and both inherit from
/// platform-scope bindings for the same capability.
pub async fn has_capability_in_scope(
    pool: &Database,
    auth: &AuthContext,
    capability_name: &str,
    scope: Scope,
) -> Result<bool, AppError> {
    let entity_id = auth.entity_id;
    if !actor_is_active(pool, entity_id).await? {
        return Ok(false);
    }
    if let Scope::Tenant(tenant_id)
    | Scope::ObjectType {
        tenant_id: Some(tenant_id),
        ..
    } = &scope
    {
        if !tenant_is_active(pool, *tenant_id).await? {
            return Ok(false);
        }
    }
    let Some(action_id) = action_id_by_name(pool, capability_name).await? else {
        return Ok(false);
    };
    let grants = auth.effective_grants(pool).await?;
    let gate_tenant = gate_tenant_context(pool, &scope).await?;
    let scopes = [(scope, gate_tenant)];
    // A scoped access token can never exceed its ceiling, even when the owner's
    // own grants would allow the action.
    Ok(gate_action_allows(&grants, action_id, &scopes)
        && ceiling_permits_gate(auth.ceiling_for(entity_id), action_id, &scopes))
}

/// The tenant whose objects the gate concerns, used to apply the same assignment
/// tenant boundary the PDP enforces (`EffectiveGrant::tenant_boundary`). A
/// platform gate has no tenant; a tenant gate is that tenant; an object gate is
/// the object's owning tenant, resolved here exactly as the PDP resolves it.
/// A missing object and a platform/global object both resolve to `None`.
async fn gate_tenant_context(pool: &Database, scope: &Scope) -> Result<Option<Uuid>, AppError> {
    Ok(match scope {
        Scope::Platform => None,
        Scope::Tenant(tenant_id) => Some(*tenant_id),
        Scope::ObjectType { tenant_id, .. } => *tenant_id,
        Scope::Object(object_id) => crate::authz::repo::object_tenant_id_by_id(pool, *object_id)
            .await?
            .flatten(),
    })
}

/// Coarse control-plane decision over the canonical grant expansion: does the
/// subject hold an *unconditional* `allow` for `action_id` at one of `scopes`,
/// not overridden by a deny? Group membership is already resolved recursively by
/// the expansion, and role-linked blocks carry their own scope/effect.
///
/// **All `scopes` for the action are evaluated together.** A caller that accepts
/// either an exact-object grant or a tenant-wide grant (e.g. `require_read_access`)
/// passes both scopes here, so a deny at the narrower scope (an exact-object
/// deny) overrides an allow at the broader one (a tenant-wide allow) — exactly as
/// the PDP applies deny-override. Evaluating each scope independently and
/// returning on the first allow would let a tenant allow bypass an object deny.
///
/// Gates **fail closed on ABAC conditions** because they run without request
/// context, and several callers use the gate as the final authorization (e.g.
/// `createEntity` has no object to re-check against the PDP):
/// - only an *unconditional* allow satisfies the gate — a conditional allow
///   cannot be verified here, so it does not grant the precondition (otherwise a
///   `manage if context.mfa` grant would pass without MFA);
/// - *any* matching deny blocks, conditional or not — a deny we cannot fully
///   evaluate is assumed to apply.
///
/// Object-specific decisions must still call the PDP, which evaluates the
/// conditions this gate deliberately ignores. The trade-off is that a subject
/// whose only access is conditional will not pass a coarse gate; that is the
/// safe direction for an administrative precondition.
///
/// Each scope carries its `gate_tenant` (see [`gate_tenant_context`]); a grant's
/// assignment tenant boundary is applied against the scope it matches, just as
/// the PDP does, so a platform- or object-scoped block reached through a
/// tenant-bounded assignment cannot satisfy a gate for another tenant's object.
/// A requested scope paired with the tenant whose objects it concerns (its
/// [`gate_tenant_context`]), the unit `gate_action_allows` evaluates.
type ScopeCheck = (Scope, Option<Uuid>);

fn gate_action_allows(
    grants: &[crate::authz::repo::EffectiveGrant],
    action_id: Uuid,
    scopes: &[ScopeCheck],
) -> bool {
    let mut allow = false;
    for grant in grants {
        if grant.capability_id != action_id {
            continue;
        }
        // The grant applies if it matches any requested scope under that scope's
        // assignment tenant boundary. A tenant-bounded grant only applies to that
        // tenant's objects, matching the PDP.
        let applies = scopes.iter().any(|(scope, gate_tenant)| {
            gate_scope_satisfied(grant, scope)
                && grant
                    .tenant_boundary
                    .is_none_or(|boundary| Some(boundary) == *gate_tenant)
        });
        if !applies {
            continue;
        }
        match grant.effect {
            Effect::Deny => return false,
            Effect::Allow if is_unconditional(&grant.conditions) => allow = true,
            Effect::Allow => {}
        }
    }
    allow
}

fn gate_scope_satisfied(grant: &crate::authz::repo::EffectiveGrant, scope: &Scope) -> bool {
    match scope {
        Scope::Platform => grant.scope_kind == ScopeKind::Platform,
        Scope::Tenant(tenant_id) => {
            grant.scope_kind == ScopeKind::Platform
                || (grant.scope_kind == ScopeKind::Tenant
                    && grant.scope_ref.as_deref() == Some(tenant_id.to_string().as_str()))
        }
        Scope::ObjectType {
            tenant_id,
            object_kind,
            object_type,
        } => {
            grant.scope_kind == ScopeKind::Platform
                || (grant.scope_kind == ScopeKind::Tenant
                    && tenant_id.is_some_and(|tid| {
                        grant.scope_ref.as_deref() == Some(tid.to_string().as_str())
                    }))
                || (grant.scope_kind == ScopeKind::ObjectKind
                    && grant.scope_ref.as_deref() == Some(object_kind.as_str()))
                || (grant.scope_kind == ScopeKind::ObjectType
                    && grant.scope_ref.as_deref() == Some(object_type.as_str()))
        }
        Scope::Object(object_id) => {
            grant.scope_kind == ScopeKind::Platform
                || (grant.scope_kind == ScopeKind::Object
                    && grant.scope_ref.as_deref() == Some(object_id.to_string().as_str()))
        }
    }
}

fn is_unconditional(conditions: &serde_json::Value) -> bool {
    conditions.as_object().is_some_and(|map| map.is_empty())
}

async fn actor_is_active(pool: &Database, entity_id: Uuid) -> Result<bool, AppError> {
    repository::actor_is_active(pool, entity_id).await
}

async fn tenant_is_active(pool: &Database, tenant_id: Uuid) -> Result<bool, AppError> {
    repository::tenant_is_active(pool, tenant_id).await
}

async fn action_id_by_name(pool: &Database, name: &str) -> Result<Option<Uuid>, AppError> {
    repository::action_id_by_name(pool, name).await
}

pub async fn require_any_capability(
    pool: &Database,
    auth: &AuthContext,
    checks: &[(&str, Scope)],
) -> Result<(), AppError> {
    let entity_id = auth.entity_id;
    if checks.is_empty() {
        return Err(AppError::Forbidden);
    }
    if !actor_is_active(pool, entity_id).await? {
        return Err(AppError::Forbidden);
    }
    // Load the subject's grants and resolve the candidate action names once,
    // then evaluate the candidates in memory instead of firing one expansion
    // query per candidate.
    let grants = auth.effective_grants(pool).await?;
    let names: Vec<&str> = checks.iter().map(|(name, _)| *name).collect();
    let action_ids = action_ids_by_name(pool, &names).await?;
    let mut tenant_active: std::collections::HashMap<Uuid, bool> = std::collections::HashMap::new();
    // Resolved owning tenant per object id, so a repeated object scope across the
    // candidate list (e.g. read + manage on the same object) is looked up once.
    let mut object_tenant: std::collections::HashMap<Uuid, Option<Uuid>> =
        std::collections::HashMap::new();

    // Group the requested scopes by action, preserving order, so each action is
    // evaluated across all of its scopes together (cross-scope deny-override).
    let mut by_action: Vec<(Uuid, Vec<ScopeCheck>)> = Vec::new();
    for (capability_name, scope) in checks {
        let Some(&action_id) = action_ids.get(*capability_name) else {
            continue;
        };
        if let Scope::Tenant(tenant_id)
        | Scope::ObjectType {
            tenant_id: Some(tenant_id),
            ..
        } = scope
        {
            let active = match tenant_active.get(tenant_id) {
                Some(&active) => active,
                None => {
                    let active = tenant_is_active(pool, *tenant_id).await?;
                    tenant_active.insert(*tenant_id, active);
                    active
                }
            };
            // An inactive tenant's scope cannot grant anything; drop it.
            if !active {
                continue;
            }
        }
        let gate_tenant = match scope {
            Scope::Platform => None,
            Scope::Tenant(tenant_id) => Some(*tenant_id),
            Scope::ObjectType { tenant_id, .. } => *tenant_id,
            Scope::Object(object_id) => match object_tenant.get(object_id) {
                Some(&tenant) => tenant,
                None => {
                    let tenant = gate_tenant_context(pool, scope).await?;
                    object_tenant.insert(*object_id, tenant);
                    tenant
                }
            },
        };
        match by_action.iter_mut().find(|(id, _)| *id == action_id) {
            Some((_, action_scopes)) => action_scopes.push((scope.clone(), gate_tenant)),
            None => by_action.push((action_id, vec![(scope.clone(), gate_tenant)])),
        }
    }

    // Any one action whose combined scopes yield an allow (not overridden by a
    // deny at any of them) authorizes the request.
    let ceiling = auth.ceiling_for(entity_id);
    for (action_id, action_scopes) in &by_action {
        if gate_action_allows(&grants, *action_id, action_scopes)
            && ceiling_permits_gate(ceiling, *action_id, action_scopes)
        {
            return Ok(());
        }
    }
    Err(AppError::Forbidden)
}

async fn action_ids_by_name(
    pool: &Database,
    names: &[&str],
) -> Result<std::collections::HashMap<String, Uuid>, AppError> {
    repository::action_ids_by_name(pool, names).await
}

pub fn scope_for_tenant(tenant_id: Option<Uuid>) -> Scope {
    match tenant_id {
        Some(tenant_id) => Scope::Tenant(tenant_id),
        None => Scope::Platform,
    }
}

pub fn scope_for_resource_type(tenant_id: Option<Uuid>, kind: &str) -> Scope {
    Scope::ObjectType {
        tenant_id,
        object_kind: "resource".to_string(),
        object_type: format!("resource:{kind}"),
    }
}

pub async fn require_list_access(
    pool: &Database,
    auth: &AuthContext,
    tenant_id: Option<Uuid>,
) -> Result<(), AppError> {
    let scope = scope_for_tenant(tenant_id);
    require_any_capability(pool, auth, &[("read", scope.clone()), ("manage", scope)]).await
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
            ("read", tenant_scope.clone()),
            ("manage", tenant_scope),
        ],
    )
    .await
}

pub async fn require_role_read(
    pool: &Database,
    auth: &AuthContext,
    tenant_id: Option<Uuid>,
) -> Result<(), AppError> {
    let scope = scope_for_tenant(tenant_id);
    require_any_capability(
        pool,
        auth,
        &[("role.manage", scope.clone()), ("read", scope)],
    )
    .await
}

/// Gate for reading policy records in a tenant (or platform when `tenant_id` is
/// `None`): `policy.manage`, `read`, or `manage` at that scope.
pub async fn require_policy_read(
    pool: &Database,
    auth: &AuthContext,
    tenant_id: Option<Uuid>,
) -> Result<(), AppError> {
    let scope = scope_for_tenant(tenant_id);
    require_any_capability(
        pool,
        auth,
        &[
            ("policy.manage", scope.clone()),
            ("read", scope.clone()),
            ("manage", scope),
        ],
    )
    .await
}

pub async fn require_explain_access(pool: &Database, auth: &AuthContext) -> Result<(), AppError> {
    require_any_capability(
        pool,
        auth,
        &[
            ("policy.manage", Scope::Platform),
            ("manage", Scope::Platform),
        ],
    )
    .await
}

/// Convenience for the common platform-`manage` check used by the existing
/// `RequireManage` extractor and admin hygiene endpoints.
pub async fn has_global_manage(pool: &Database, auth: &AuthContext) -> Result<bool, AppError> {
    has_capability_in_scope(pool, auth, "manage", Scope::Platform).await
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
            require_trusted_origin(&parts.headers, &app_state.config.cors_allowed_origins)?;
        }

        let mut auth = auth_from_token(&app_state, token).await?;
        auth.token_source = Some(source);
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

#[cfg(test)]
mod tests {
    use jsonwebtoken::{Algorithm, Header};
    use serde_json::Value;
    use uuid::Uuid;

    use super::{make_api_key, parse_api_key, Claims};

    #[test]
    fn api_key_encoding_matches_the_v1_persisted_contract() {
        let contract: Value =
            serde_json::from_str(include_str!("../api/v1/persisted-semantics.json"))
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

        let contract: Value = serde_json::from_str(include_str!("../api/v1/jwt-contract.json"))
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
        // lives in `tests/m51_refresh_tokens.rs`).
        assert!(encoded.starts_with(super::REFRESH_TOKEN_PREFIX));
    }

    #[test]
    fn require_builder_bearer_rejects_cookies_and_allows_bearer_or_internal() {
        use super::{AuthContext, AuthTokenSource};

        let cookie_auth = AuthContext {
            entity_id: Uuid::new_v4(),
            token_source: Some(AuthTokenSource::Cookie),
            ..Default::default()
        };
        assert!(matches!(
            cookie_auth.require_builder_bearer(),
            Err(crate::error::AppError::Forbidden)
        ));

        let bearer_auth = AuthContext {
            entity_id: Uuid::new_v4(),
            token_source: Some(AuthTokenSource::Authorization),
            ..Default::default()
        };
        assert!(bearer_auth.require_builder_bearer().is_ok());

        let internal_auth = AuthContext {
            entity_id: Uuid::new_v4(),
            ..Default::default()
        };
        assert!(internal_auth.require_builder_bearer().is_ok());

        let session_bearer_auth = AuthContext {
            entity_id: Uuid::new_v4(),
            session_id: Some(Uuid::new_v4()),
            token_source: Some(AuthTokenSource::Authorization),
            ..Default::default()
        };
        assert!(session_bearer_auth.require_builder_bearer().is_ok());
        assert!(matches!(
            session_bearer_auth.require_builder_token_credential(),
            Err(crate::error::AppError::Forbidden)
        ));

        let token_bearer_auth = AuthContext {
            entity_id: Uuid::new_v4(),
            credential_id: Some(Uuid::new_v4()),
            token_source: Some(AuthTokenSource::Authorization),
            ..Default::default()
        };
        assert!(token_bearer_auth.require_builder_token_credential().is_ok());
    }
}
