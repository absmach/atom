//! Codes and refresh tokens, which an app exchanges for access.
//!
//! Every token that comes of one code is of one family, which has the code's
//! id. A code or refresh token that is used again was copied: its family ends,
//! access tokens included.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

use super::{clients, clients::Client, person, scopes, OAuthError, Params};
use crate::{
    audit::{self, AuditEvent},
    auth::{encode_oauth_jwt, make_prefixed_token, parse_prefixed_token, JwtSigner, OAuthToken},
    cache::{invalidate::guarded_mutation, keys, CacheCategory},
    config::Config,
    crypto,
    db::{on_pool, on_tx, At, Database, DbTransaction},
    error::{db_err, AppError},
    identity::{access_tokens, refresh_tokens::new_secret},
    models::enums::AuditOutcome,
    state::AppState,
};

pub(crate) const CODE_PREFIX: &str = "atom_oc_";
pub(crate) const REFRESH_PREFIX: &str = "atom_ort_";

/// How long an app has to exchange its code.
const CODE_SECS: i64 = 60;
/// How long a refresh token that was used still brings the one that came of it,
/// the same each time: the answer may have been lost, or two processes of one
/// app may share the token.
const LEEWAY_SECS: i64 = 30;

/// What an app gets for its code or refresh token.
#[derive(Debug, Serialize)]
pub struct Tokens {
    pub access_token: String,
    pub token_type: &'static str,
    pub expires_in: u64,
    pub scope: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id_token: Option<String>,
}

/// One person's leave for one app.
#[derive(Debug, sqlx::FromRow)]
struct Grant {
    credential_id: Uuid,
    entity_id: Uuid,
    client: Uuid,
    scope: String,
    tenant_id: Option<Uuid>,
}

#[derive(Debug, sqlx::FromRow)]
struct Code {
    secret_hash: Vec<u8>,
    redirect_uri: String,
    code_challenge: Option<String>,
    nonce: Option<String>,
    auth_time: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    consumed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, sqlx::FromRow)]
struct Refresh {
    family: Uuid,
    secret_hash: Vec<u8>,
    auth_time: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    consumed_at: Option<DateTime<Utc>>,
    revoked_at: Option<DateTime<Utc>>,
}

/// What a code is for.
pub(crate) struct NewCode<'a> {
    pub credential_id: Uuid,
    pub redirect_uri: &'a str,
    pub code_challenge: Option<&'a str>,
    pub nonce: Option<&'a str>,
    pub auth_time: DateTime<Utc>,
}

/// A new code, which works once and for a minute.
pub(crate) async fn new_code(
    tx: &mut DbTransaction<'_>,
    config: &Config,
    code: NewCode<'_>,
) -> Result<String, AppError> {
    let id = Uuid::new_v4();
    let (secret, digest) = new_secret(&config.signing_keys)?;
    on_tx!(tx, |conn| sqlx::query(
        "INSERT INTO oauth_codes (id, credential_id, secret_hash, redirect_uri,
                                  code_challenge, nonce, auth_time, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id)
    .bind(code.credential_id)
    .bind(digest)
    .bind(code.redirect_uri)
    .bind(code.code_challenge)
    .bind(code.nonce)
    .bind(At(code.auth_time))
    .bind(At(Utc::now() + Duration::seconds(CODE_SECS)))
    .execute(conn)
    .await
    .map(drop))
    .map_err(db_err)?;
    Ok(make_prefixed_token(CODE_PREFIX, id, &secret))
}

fn is_secret(config: &Config, secret: &[u8], digest: &[u8]) -> bool {
    let kek = config.signing_keys.key_encryption_key.as_ref();
    kek.is_some_and(|kek| crypto::hmac_sha256_verify(kek.expose(), secret, digest))
}

/// Whether `verifier` is what the app made `challenge` of (PKCE, S256).
fn proves(verifier: &str, challenge: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-._~".contains(&b);
    (43..=128).contains(&verifier.len())
        && verifier.bytes().all(plain)
        && URL_SAFE_NO_PAD.encode(crypto::sha256(verifier.as_bytes())) == challenge
}

/// The app a request to the token endpoint is from. `basic` is what its
/// `Authorization` header says.
async fn requesting(
    state: &AppState,
    params: &Params,
    basic: Option<(String, String)>,
) -> Result<Client, OAuthError> {
    let (id, secret) = match &basic {
        Some((id, secret)) => {
            let same = params.get("client_id").is_none_or(|named| named == id);
            if !same || params.get("client_secret").is_some() {
                return Err(OAuthError::request("the app says who it is in two ways"));
            }
            (id.as_str(), Some(secret.as_str()))
        }
        None => (params.need("client_id")?, params.get("client_secret")),
    };
    let client = clients::find(state.pool(), id).await?;
    let client = client.ok_or_else(OAuthError::client)?;
    client.verify(&state.config, secret)?;
    Ok(client)
}

/// `POST /oauth/token`, with the form `body`.
pub async fn exchange(
    state: &AppState,
    body: &str,
    basic: Option<(String, String)>,
) -> Result<Tokens, OAuthError> {
    let params = Params::read(body)?;
    let grant_type = params.need("grant_type")?;
    let client = requesting(state, &params, basic).await?;
    params.check_resources(&state.config)?;
    match grant_type {
        "authorization_code" => exchange_code(state, &client, &params).await,
        "refresh_token" => exchange_refresh(state, &client, &params).await,
        _ => Err(OAuthError::new(
            "unsupported_grant_type",
            "authorization_code or refresh_token",
        )),
    }
}

/// The grant that `table`'s row `id` belongs to, when it is `client`'s and
/// still holds. Locks the person and the credential, in the order everything
/// else does, before the row itself.
async fn hold(
    tx: &mut DbTransaction<'_>,
    table: &'static str,
    id: Uuid,
    client: &Client,
) -> Result<Grant, OAuthError> {
    let grant: Option<Grant> = on_tx!(tx, |conn| sqlx::query_as(&format!(
        "SELECT g.credential_id, g.entity_id, g.client, g.scope, g.tenant_id
         FROM {table} t JOIN oauth_grants g ON g.credential_id = t.credential_id
         WHERE t.id = $1"
    ))
    .bind(id)
    .fetch_optional(conn)
    .await)
    .map_err(db_err)?;
    let grant = grant
        .filter(|grant| grant.client == client.id)
        .ok_or_else(OAuthError::grant)?;
    match access_tokens::hold_grant_in_tx(tx, grant.entity_id, grant.credential_id).await? {
        true => Ok(grant),
        false => Err(OAuthError::grant()),
    }
}

async fn exchange_code(
    state: &AppState,
    client: &Client,
    params: &Params,
) -> Result<Tokens, OAuthError> {
    let (id, secret) =
        parse_prefixed_token(CODE_PREFIX, params.need("code")?).ok_or_else(OAuthError::grant)?;
    let redirect_uri = params.get("redirect_uri");
    let verifier = params.get("code_verifier");

    let mut tx = state.begin().await.map_err(db_err)?;
    let grant = hold(&mut tx, "oauth_codes", id, client).await?;
    let code: Code = on_tx!(&mut tx, |conn, locking| sqlx::query_as(&format!(
        "SELECT secret_hash, redirect_uri, code_challenge, nonce, auth_time, expires_at,
                consumed_at
         FROM oauth_codes WHERE id = $1 {}",
        locking("FOR UPDATE")
    ))
    .bind(id)
    .fetch_one(conn)
    .await)
    .map_err(db_err)?;
    if !is_secret(&state.config, &secret, &code.secret_hash) {
        return Err(OAuthError::grant());
    }
    if code.consumed_at.is_some() {
        drop(tx);
        end(state, &grant, id, Ending::Reused("code")).await?;
        return Err(OAuthError::grant());
    }
    let proven = match (&code.code_challenge, verifier) {
        (Some(challenge), Some(verifier)) => proves(verifier, challenge),
        (None, None) => true,
        // A verifier for a code without a challenge: somebody took the
        // challenge out on the way here.
        _ => false,
    };
    if !proven || redirect_uri != Some(&code.redirect_uri) || code.expires_at <= Utc::now() {
        return Err(OAuthError::grant());
    }
    on_tx!(&mut tx, |conn| sqlx::query(
        "UPDATE oauth_codes SET consumed_at = now() WHERE id = $1"
    )
    .bind(id)
    .execute(conn)
    .await
    .map(drop))
    .map_err(db_err)?;
    let of = Of {
        family: id,
        auth_time: code.auth_time,
        nonce: code.nonce.as_deref(),
        next: Next::first(&state.config)?,
        event: "oauth.exchange",
    };
    issue(state, tx, client, &grant, of).await
}

async fn exchange_refresh(
    state: &AppState,
    client: &Client,
    params: &Params,
) -> Result<Tokens, OAuthError> {
    let (id, secret) = parse_prefixed_token(REFRESH_PREFIX, params.need("refresh_token")?)
        .ok_or_else(OAuthError::grant)?;

    let next = Next::after(&state.config, id, &secret)?;
    let mut tx = state.begin().await.map_err(db_err)?;
    let grant = hold(&mut tx, "oauth_refresh_tokens", id, client).await?;
    let token = lock_refresh(&mut tx, id).await?;
    let now = Utc::now();
    if !is_secret(&state.config, &secret, &token.secret_hash)
        || token.revoked_at.is_some()
        || token.expires_at <= now
    {
        return Err(OAuthError::grant());
    }
    let reused = match token.consumed_at {
        None => false,
        Some(at) => {
            at + Duration::seconds(LEEWAY_SECS) < now || !is_unused(&mut tx, next.id).await?
        }
    };
    if reused {
        drop(tx);
        end(state, &grant, token.family, Ending::Reused("refresh_token")).await?;
        return Err(OAuthError::grant());
    }
    // An app may ask for less than it has; it gets what the person agreed to,
    // which the answer says. It may not ask for more.
    let mut asked = params.get("scope").unwrap_or_default().split_whitespace();
    if !asked.all(|asked| grant.scope.split(' ').any(|has| has == asked)) {
        return Err(OAuthError::new(
            "invalid_scope",
            "more than the person agreed to",
        ));
    }
    on_tx!(&mut tx, |conn| sqlx::query(
        "UPDATE oauth_refresh_tokens SET consumed_at = now()
         WHERE id = $1 AND consumed_at IS NULL"
    )
    .bind(id)
    .execute(conn)
    .await
    .map(drop))
    .map_err(db_err)?;
    let of = Of {
        family: token.family,
        auth_time: token.auth_time,
        nonce: None,
        next,
        event: "oauth.refresh",
    };
    issue(state, tx, client, &grant, of).await
}

async fn lock_refresh(tx: &mut DbTransaction<'_>, id: Uuid) -> Result<Refresh, AppError> {
    on_tx!(tx, |conn, locking| sqlx::query_as(&format!(
        "SELECT family, secret_hash, auth_time, expires_at, consumed_at, revoked_at
         FROM oauth_refresh_tokens WHERE id = $1 {}",
        locking("FOR UPDATE")
    ))
    .bind(id)
    .fetch_one(conn)
    .await)
    .map_err(db_err)
}

/// The sign-in that new tokens come of.
struct Of<'a> {
    family: Uuid,
    auth_time: DateTime<Utc>,
    nonce: Option<&'a str>,
    next: Next,
    event: &'static str,
}

/// The refresh token an app gets next. After the first, each one is made of the
/// one before and Atom's key, so that asking twice with one token brings the
/// same: a family is one line of tokens, and never branches.
struct Next {
    id: Uuid,
    secret: [u8; 32],
    digest: Vec<u8>,
}

impl Next {
    fn first(config: &Config) -> Result<Self, AppError> {
        let (secret, digest) = new_secret(&config.signing_keys)?;
        let id = Uuid::new_v4();
        Ok(Self { id, secret, digest })
    }

    fn after(config: &Config, id: Uuid, secret: &[u8]) -> Result<Self, AppError> {
        let kek = (config.signing_keys.key_encryption_key.as_ref())
            .ok_or_else(|| AppError::Internal(anyhow::anyhow!("no key for refresh tokens")))?;
        let made = |what: &[u8]| -> [u8; 32] {
            let of = [b"atom oauth refresh ", what, b" ", id.as_bytes(), secret].concat();
            let mut out = [0; 32];
            out.copy_from_slice(&crypto::hmac_sha256(kek.expose(), &of));
            out
        };
        let mut id = [0; 16];
        id.copy_from_slice(&made(b"id")[..16]);
        let secret = made(b"secret");
        Ok(Self {
            id: uuid::Builder::from_random_bytes(id).into_uuid(),
            digest: crypto::hmac_sha256(kek.expose(), &secret),
            secret,
        })
    }
}

/// Whether the refresh token `id` is there and was not used yet.
async fn is_unused(tx: &mut DbTransaction<'_>, id: Uuid) -> Result<bool, AppError> {
    on_tx!(tx, |conn| sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM oauth_refresh_tokens
                        WHERE id = $1 AND consumed_at IS NULL AND revoked_at IS NULL)"
    )
    .bind(id)
    .fetch_one(conn)
    .await)
    .map_err(db_err)
}

/// New tokens for `grant`, and the end of `tx`.
async fn issue(
    state: &AppState,
    mut tx: DbTransaction<'_>,
    client: &Client,
    grant: &Grant,
    of: Of<'_>,
) -> Result<Tokens, OAuthError> {
    let config = &state.config;
    let agreed: Vec<String> = grant.scope.split(' ').map(str::to_string).collect();
    // `read` is every model the app has now, not when the person agreed.
    let allowed = scopes::expand(&agreed, grant.tenant_id)?;
    access_tokens::set_grant_scopes_in_tx(&mut tx, grant.credential_id, &allowed).await?;
    let refresh_token = match scopes::stays(&agreed) {
        true => Some(new_refresh(&mut tx, config, grant, &of).await?),
        false => None,
    };
    on_tx!(&mut tx, |conn| sqlx::query(
        "UPDATE credentials SET last_used_at = now() WHERE id = $1"
    )
    .bind(grant.credential_id)
    .execute(conn)
    .await
    .map(drop))
    .map_err(db_err)?;
    let signer = JwtSigner::from_key(&state.keys.read().await.primary)?;
    let token = OAuthToken {
        entity_id: grant.entity_id,
        client_id: &client.client_id,
        scope: &grant.scope,
        credential_id: grant.credential_id,
        family: of.family,
    };
    let access_token = encode_oauth_jwt(token, &signer, config)?;
    let event = event(grant, of.family, of.event, AuditOutcome::Allow, client);
    audit::commit_with_audit(state.pool(), tx, config.events.enabled(), &event).await?;
    let id_token = match agreed.iter().any(|scope| scope == scopes::OPENID) {
        true => {
            let of_whom = (grant.entity_id, client.client_id.as_str(), &*grant.scope);
            Some(person::id_token(state, &signer, of_whom, of.auth_time, of.nonce).await?)
        }
        false => None,
    };
    Ok(Tokens {
        access_token,
        token_type: "Bearer",
        expires_in: config.oauth_provider.access_token_secs,
        scope: grant.scope.clone(),
        refresh_token,
        id_token,
    })
}

fn event(
    grant: &Grant,
    family: Uuid,
    event: &'static str,
    outcome: AuditOutcome,
    client: &Client,
) -> AuditEvent<'static> {
    AuditEvent {
        actor_entity_id: Some(grant.entity_id),
        tenant_id: None,
        target_kind: Some("credential"),
        target_id: Some(grant.credential_id),
        event,
        outcome,
        details: json!({ "client_id": client.client_id, "family": family }),
    }
}

async fn new_refresh(
    tx: &mut DbTransaction<'_>,
    config: &Config,
    grant: &Grant,
    of: &Of<'_>,
) -> Result<String, AppError> {
    let Next { id, secret, digest } = &of.next;
    let lasts = i64::try_from(config.oauth_provider.refresh_token_secs).unwrap_or(i64::MAX / 1000);
    let until = Utc::now() + Duration::try_seconds(lasts).unwrap_or(Duration::days(3650));
    on_tx!(tx, |conn| sqlx::query(
        "INSERT INTO oauth_refresh_tokens
             (id, family, credential_id, secret_hash, auth_time, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(id)
    .bind(of.family)
    .bind(grant.credential_id)
    .bind(digest)
    .bind(At(of.auth_time))
    .bind(At(until))
    .execute(conn)
    .await
    .map(drop))
    .map_err(db_err)?;
    Ok(make_prefixed_token(REFRESH_PREFIX, *id, secret))
}

// ─── The end of a connection ─────────────────────────────────────────────────

enum Ending {
    /// Something that works once was used again.
    Reused(&'static str),
    /// The app said it is done.
    Revoked,
}

/// Ends the family `family`; the grant too, when nothing else lives of it, so
/// that the person no longer sees the app as connected. One without refresh
/// tokens stays: whether another sign-in of it still counts is not written down.
async fn end(
    state: &AppState,
    grant: &Grant,
    family: Uuid,
    ending: Ending,
) -> Result<(), AppError> {
    let key = [keys::credential(grant.credential_id)];
    guarded_mutation(
        state.cache.as_deref(),
        CacheCategory::Credential,
        &key,
        || async {
            let mut tx = state.begin().await.map_err(db_err)?;
            let (entity, credential) = (grant.entity_id, grant.credential_id);
            access_tokens::hold_grant_in_tx(&mut tx, entity, credential).await?;
            on_tx!(&mut tx, |conn| sqlx::query(
                "UPDATE oauth_refresh_tokens SET revoked_at = now()
                 WHERE family = $1 AND revoked_at IS NULL"
            )
            .bind(family)
            .execute(conn)
            .await
            .map(drop))
            .map_err(db_err)?;
            let agreed: Vec<String> = grant.scope.split(' ').map(str::to_string).collect();
            if scopes::stays(&agreed) {
                on_tx!(&mut tx, |conn| sqlx::query(
                    "UPDATE credentials SET status = 'revoked'
                     WHERE id = $1 AND status = 'active'
                       AND NOT EXISTS (
                         SELECT 1 FROM oauth_refresh_tokens
                         WHERE credential_id = $1 AND revoked_at IS NULL
                           AND consumed_at IS NULL AND expires_at > now())
                       AND NOT EXISTS (
                         SELECT 1 FROM oauth_codes
                         WHERE credential_id = $1 AND consumed_at IS NULL
                           AND expires_at > now())"
                )
                .bind(credential)
                .execute(conn)
                .await
                .map(drop))
                .map_err(db_err)?;
            } else {
                mark_ended(&mut tx, &state.config, credential, family).await?;
            }
            let (event, outcome, details) = match ending {
                Ending::Reused(what) => (
                    "oauth.reuse_detected",
                    AuditOutcome::Deny,
                    json!({ "family": family, "reused": what }),
                ),
                Ending::Revoked => (
                    "oauth.revoke",
                    AuditOutcome::Allow,
                    json!({ "family": family }),
                ),
            };
            let event = AuditEvent {
                actor_entity_id: Some(entity),
                tenant_id: None,
                target_kind: Some("credential"),
                target_id: Some(credential),
                event,
                outcome,
                details,
            };
            let events = state.config.events.enabled();
            audit::commit_with_audit(state.pool(), tx, events, &event).await
        },
    )
    .await
}

/// Writes down that `family`, which has no refresh token, ended: a row that no
/// token opens, for as long as its access tokens could last.
async fn mark_ended(
    tx: &mut DbTransaction<'_>,
    config: &Config,
    credential: Uuid,
    family: Uuid,
) -> Result<(), AppError> {
    let lasts = i64::try_from(config.oauth_provider.access_token_secs).unwrap_or(i64::MAX / 1000);
    let until = Utc::now() + Duration::try_seconds(lasts).unwrap_or(Duration::days(3650));
    on_tx!(tx, |conn| sqlx::query(
        "INSERT INTO oauth_refresh_tokens
             (id, family, credential_id, secret_hash, auth_time, expires_at, revoked_at)
         VALUES ($1, $1, $2, $3, now(), $4, now())
         ON CONFLICT (id) DO NOTHING"
    )
    .bind(family)
    .bind(credential)
    .bind(Vec::<u8>::new())
    .bind(At(until))
    .execute(conn)
    .await
    .map(drop))
    .map_err(db_err)
}

/// `POST /oauth/revoke` (RFC 7009): the app is done with a token, and so with
/// all that came of the same code. A token that does not work is no error.
pub async fn revoke(
    state: &AppState,
    body: &str,
    basic: Option<(String, String)>,
) -> Result<(), OAuthError> {
    let params = Params::read(body)?;
    let token = params.need("token")?;
    let client = requesting(state, &params, basic).await?;
    let family = match parse_prefixed_token(REFRESH_PREFIX, token) {
        Some((id, secret)) => {
            let mut tx = state.begin().await.map_err(db_err)?;
            match hold(&mut tx, "oauth_refresh_tokens", id, &client).await {
                Ok(grant) => {
                    let kept = lock_refresh(&mut tx, id).await?;
                    let right = is_secret(&state.config, &secret, &kept.secret_hash);
                    right.then_some((grant, kept.family))
                }
                Err(refused) if refused == OAuthError::grant() => None,
                Err(failed) => return Err(failed),
            }
        }
        None => match crate::auth::oauth_claims(state, token).await {
            Ok(said) => grant_of(state.pool(), said.cid)
                .await?
                .filter(|grant| grant.client == client.id)
                .map(|grant| (grant, said.family)),
            Err(_) => None,
        },
    };
    if let Some((grant, family)) = family {
        end(state, &grant, family, Ending::Revoked).await?;
    }
    Ok(())
}

async fn grant_of(db: &Database, credential: Uuid) -> Result<Option<Grant>, AppError> {
    on_pool!(db, |pool| sqlx::query_as(
        "SELECT credential_id, entity_id, client, scope, tenant_id
         FROM oauth_grants WHERE credential_id = $1"
    )
    .bind(credential)
    .fetch_optional(pool)
    .await)
    .map_err(db_err)
}

/// Whether the family of an access token was ended before the token's time.
/// Its refresh tokens are kept longer than any access token lasts, and one
/// without any has a row that says so.
pub(crate) async fn ended(db: &Database, family: Uuid) -> Result<bool, AppError> {
    on_pool!(db, |pool| sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM oauth_refresh_tokens
                        WHERE family = $1 AND revoked_at IS NOT NULL)"
    )
    .bind(family)
    .fetch_one(pool)
    .await)
    .map_err(db_err)
}

/// Whether the credential `id` is an app's, not a token somebody made.
pub(crate) async fn is_grant(tx: &mut DbTransaction<'_>, id: Uuid) -> Result<bool, AppError> {
    on_tx!(tx, |conn| sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM oauth_grants WHERE credential_id = $1)"
    )
    .bind(id)
    .fetch_one(conn)
    .await)
    .map_err(db_err)
}

/// Deletes what no longer works, at most `batch` of each: codes, refresh
/// tokens, connections nobody used for as long as a refresh token lasts, and
/// the apps that described themselves and are connected to nobody.
pub async fn purge(state: &AppState, batch: i64) -> Result<u64, AppError> {
    let now = Utc::now();
    let ago = |secs: u64| {
        let secs = i64::try_from(secs).ok().and_then(Duration::try_seconds);
        now - secs.unwrap_or(Duration::days(3650))
    };
    let cfg = &state.config.oauth_provider;
    let mut deleted = 0;
    for (sql, before) in [
        (
            // Kept a while after they expired, to tell a code that is used
            // again from one that never was.
            "DELETE FROM oauth_codes WHERE id IN (
                 SELECT id FROM oauth_codes WHERE expires_at < $1 LIMIT $2)",
            ago(cfg.access_token_secs),
        ),
        (
            "DELETE FROM oauth_refresh_tokens WHERE id IN (
                 SELECT id FROM oauth_refresh_tokens WHERE expires_at < $1 LIMIT $2)",
            now,
        ),
        (
            "DELETE FROM credentials WHERE id IN (
                 SELECT k.id FROM credentials k
                 JOIN oauth_grants g ON g.credential_id = k.id
                 WHERE COALESCE(k.last_used_at, k.created_at) < $1
                   AND NOT EXISTS (SELECT 1 FROM oauth_refresh_tokens t
                                   WHERE t.credential_id = k.id AND t.revoked_at IS NULL
                                     AND t.consumed_at IS NULL AND t.expires_at > now())
                 LIMIT $2)",
            ago(cfg.refresh_token_secs),
        ),
        (
            "DELETE FROM oauth_clients WHERE id IN (
                 SELECT c.id FROM oauth_clients c
                 WHERE c.from_document AND c.updated_at < $1
                   AND NOT EXISTS (SELECT 1 FROM oauth_grants g WHERE g.client = c.id)
                 LIMIT $2)",
            ago(cfg.access_token_secs),
        ),
    ] {
        deleted += on_pool!(state.pool(), |pool| sqlx::query(sql)
            .bind(At(before))
            .bind(batch)
            .execute(pool)
            .await
            .map(|done| done.rows_affected()))
        .map_err(db_err)?;
    }
    Ok(deleted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_verifier_proves_its_own_challenge_alone() {
        // RFC 7636, appendix B.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert!(proves(verifier, challenge));
        assert!(!proves(challenge, challenge));
        assert!(!proves(&verifier[..42], challenge));
        assert!(!proves("", ""));
        let short = "short";
        let of_short = URL_SAFE_NO_PAD.encode(crypto::sha256(short.as_bytes()));
        assert!(!proves(short, &of_short), "too short to be a secret");
    }
}
