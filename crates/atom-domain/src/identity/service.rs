mod storage;
use crate::db::Database;
use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use chrono::{DateTime, Duration, Utc};
use openidconnect::{
    core::{CoreAuthenticationFlow, CoreClient, CoreProviderMetadata},
    reqwest, AuthorizationCode, ClientId, ClientSecret, CsrfToken, IssuerUrl, Nonce,
    PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, Scope,
};
use rand::RngCore;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

use crate::{
    audit,
    auth::{encode_jwt, require_any_capability, scope_for_tenant, AuthContext, Scope as AuthScope},
    config::{Config, OidcProviderConfig, SigningKeyConfig},
    crypto,
    db::DbTransaction,
    error::{db_err, entity_write_conflict, unique_violation_constraint, AppError},
    keys::LoadedKey,
    mail,
    models::{
        entity::{validate_entity_name, Entity, UpdateEntity, MAX_ENTITY_NAME_CHARS},
        enums::{AuditOutcome, CredentialKind, CredentialStatus, EntityKind, EntityStatus},
        refresh_token::TokenPairResponse,
        session::{
            EmailChangeConfirmRequest, EmailChangeRequest, LoginResponse, OAuthCallbackQuery,
            OAuthLoginResponse, OAuthVerificationResponse, PasswordResetConfirmRequest,
            PasswordResetRequest, SignupRequest, SignupResponse,
        },
        token::{CreateSharedKey, SharedKeyResponse},
    },
    state::AppState,
};

// Access-token lifecycle moved to `identity::access_tokens`; re-exported so
// callers keep the one `service::` entry point for identity operations.
pub use super::access_tokens::{
    access_token_owner, create_access_token, create_access_token_in_tx, list_access_tokens,
    replace_access_token_scopes, replace_access_token_scopes_in_tx, revoke_access_token,
    revoke_access_token_in_tx, ListAccessTokens, MAX_ACCESS_TOKEN_SCOPES,
};

pub fn hash_secret(secret: &[u8]) -> Result<String, AppError> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(secret, &salt)
        .map(|h| h.to_string())
        .map_err(|e| AppError::bad_request(format!("hash error: {e}")))
}

pub fn verify_secret(secret: &[u8], hash: &str) -> bool {
    PasswordHash::new(hash)
        .ok()
        .map(|h| Argon2::default().verify_password(secret, &h).is_ok())
        .unwrap_or(false)
}

const DEFAULT_MIN_PASSWORD_CHARS: usize = 12;

fn checked_expiration_from_now(setting: &str, expiry_secs: u64) -> Result<DateTime<Utc>, AppError> {
    let seconds = i64::try_from(expiry_secs).map_err(|_| {
        AppError::Internal(anyhow::anyhow!(
            "{setting} is too large to represent as a duration"
        ))
    })?;
    let duration = Duration::try_seconds(seconds).ok_or_else(|| {
        AppError::Internal(anyhow::anyhow!(
            "{setting} is too large to represent as a duration"
        ))
    })?;
    Utc::now().checked_add_signed(duration).ok_or_else(|| {
        AppError::Internal(anyhow::anyhow!(
            "{setting} is too large to represent as an expiration time"
        ))
    })
}

#[derive(Debug, Clone)]
pub struct CredentialAuthentication {
    pub entity_id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub credential_id: Uuid,
    /// The credential kind that actually authenticated, so callers (audit, gRPC)
    /// report the truth rather than the kind the client claimed.
    pub kind: CredentialKind,
    pub email_verified: Option<bool>,
}

#[derive(Debug, Clone, Copy)]
pub struct CredentialLoginRequest<'a> {
    pub identifier: &'a str,
    pub secret: &'a str,
    pub tenant_id: Option<Uuid>,
    pub tenant_alias: Option<&'a str>,
    pub kind: CredentialKind,
}

pub fn validate_password_strength(password: &str) -> Result<(), AppError> {
    let min_password_chars = std::env::var("ATOM_MIN_PASSWORD_CHARS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(DEFAULT_MIN_PASSWORD_CHARS);
    if password.chars().count() < min_password_chars {
        return Err(AppError::bad_request(format!(
            "password must be at least {min_password_chars} characters"
        )));
    }
    if password.chars().all(char::is_whitespace) {
        return Err(AppError::bad_request("password cannot be blank"));
    }
    Ok(())
}

pub async fn login_password(
    pool: &Database,
    cfg: &Config,
    primary_key: &LoadedKey,
    identifier: &str,
    secret: &str,
) -> Result<LoginResponse, AppError> {
    login_password_with_tenant(pool, cfg, primary_key, identifier, secret, None, None).await
}

pub async fn login_password_with_tenant(
    pool: &Database,
    cfg: &Config,
    primary_key: &LoadedKey,
    identifier: &str,
    secret: &str,
    tenant_id: Option<Uuid>,
    tenant_alias: Option<&str>,
) -> Result<LoginResponse, AppError> {
    login_credential_with_tenant(
        pool,
        cfg,
        primary_key,
        CredentialLoginRequest {
            identifier,
            secret,
            tenant_id,
            tenant_alias,
            kind: CredentialKind::Password,
        },
    )
    .await
}

pub async fn login_credential_with_tenant(
    pool: &Database,
    cfg: &Config,
    primary_key: &LoadedKey,
    request: CredentialLoginRequest<'_>,
) -> Result<LoginResponse, AppError> {
    let result = do_login_credential(pool, cfg, primary_key, request).await;

    let (entity_id_opt, tenant_id_opt, outcome, kind) = match &result {
        Ok((r, kind)) => {
            let tenant_id = storage::entity_tenant(pool, r.entity_id)
                .await
                .ok()
                .flatten()
                .flatten();
            (
                Some(r.entity_id),
                tenant_id,
                AuditOutcome::Allow,
                Some(*kind),
            )
        }
        Err(AppError::Unauthorized(_)) => (None, None, AuditOutcome::Deny, None),
        Err(_) => return result.map(|(r, _)| r),
    };

    audit::write_hot_path(
        pool,
        cfg.audit_policy,
        cfg.events.enabled(),
        audit::HotPathAuditKind::AuthLogin,
        audit::AuditEvent {
            actor_entity_id: entity_id_opt,
            tenant_id: tenant_id_opt,
            target_kind: entity_id_opt.map(|_| "entity"),
            target_id: entity_id_opt,
            event: "auth.login",
            outcome,
            details: serde_json::json!({
                "identifier": request.identifier,
                "credential_kind": kind,
            }),
        },
    )
    .await;

    result.map(|(r, _)| r)
}

async fn do_login_credential(
    pool: &Database,
    cfg: &Config,
    primary_key: &LoadedKey,
    request: CredentialLoginRequest<'_>,
) -> Result<(LoginResponse, CredentialKind), AppError> {
    let login_tenant_id =
        resolve_login_tenant(pool, request.tenant_id, request.tenant_alias).await?;
    let authenticated = authenticate_credential_in_tenant(
        pool,
        cfg,
        request.identifier,
        request.secret,
        login_tenant_id,
        request.kind,
    )
    .await?;
    let response = create_login_response(
        pool,
        cfg,
        primary_key,
        authenticated.entity_id,
        authenticated.email_verified,
    )
    .await?;
    Ok((response, authenticated.kind))
}

pub async fn resolve_credential_auth_tenant(
    pool: &Database,
    tenant_id: Option<Uuid>,
    tenant_alias: Option<&str>,
) -> Result<Option<Uuid>, AppError> {
    resolve_login_tenant(pool, tenant_id, tenant_alias).await
}

pub async fn authenticate_password_credential_in_tenant(
    pool: &Database,
    cfg: &Config,
    identifier: &str,
    secret: &str,
    tenant_id: Option<Uuid>,
) -> Result<CredentialAuthentication, AppError> {
    authenticate_credential_in_tenant(
        pool,
        cfg,
        identifier,
        secret,
        tenant_id,
        CredentialKind::Password,
    )
    .await
}

pub async fn authenticate_credential_in_tenant(
    pool: &Database,
    cfg: &Config,
    identifier: &str,
    secret: &str,
    tenant_id: Option<Uuid>,
    requested_kind: CredentialKind,
) -> Result<CredentialAuthentication, AppError> {
    let attempt_identifier = login_attempt_identifier(identifier);
    if let Err(err) = ensure_login_not_throttled(
        pool,
        &attempt_identifier,
        tenant_id,
        cfg.login_failure_limit,
        cfg.login_failure_window_secs,
    )
    .await
    {
        record_login_attempt(pool, &attempt_identifier, tenant_id, false).await;
        return Err(err);
    }

    let result = async {
        let identity = resolve_login_identity(pool, identifier, tenant_id).await?;

        if identity.status != EntityStatus::Active {
            return Err(AppError::unauthorized("entity is not active"));
        }
        // Avoid password verification work for a principal that cannot receive
        // a session. Session creation repeats this check under a row lock.
        ensure_login_target_active(pool, identity.entity_id).await?;

        let credential = credential_for_login(
            pool,
            &cfg.signing_keys,
            identity.entity_id,
            secret,
            identity.credential_identifier.as_deref(),
            requested_kind,
        )
        .await?;

        if credential.kind == CredentialKind::Password
            && identity.email_verified == Some(false)
            && !cfg.dev_allow_unverified_email_login
        {
            return Err(AppError::unauthorized("email verification required"));
        }

        Ok(CredentialAuthentication {
            entity_id: identity.entity_id,
            tenant_id: tenant_id.or(identity.tenant_id),
            credential_id: credential.id,
            kind: credential.kind,
            email_verified: identity.email_verified,
        })
    }
    .await;

    record_login_attempt(pool, &attempt_identifier, tenant_id, result.is_ok()).await;
    result
}

fn login_attempt_identifier(identifier: &str) -> String {
    normalize_email_lossy(identifier)
}

async fn ensure_login_target_active(pool: &Database, entity_id: Uuid) -> Result<(), AppError> {
    let ok: Option<Uuid> = storage::active_login_entity(pool, entity_id)
        .await
        .map_err(db_err)?;
    if ok.is_none() {
        return Err(AppError::unauthorized("entity is not active"));
    }
    Ok(())
}

async fn ensure_login_not_throttled(
    pool: &Database,
    identifier: &str,
    tenant_id: Option<Uuid>,
    failure_limit: i64,
    failure_window_secs: i64,
) -> Result<(), AppError> {
    let failures: i64 =
        storage::recent_failed_logins(pool, identifier, tenant_id, failure_window_secs.to_string())
            .await
            .map_err(db_err)?;

    if failures >= failure_limit {
        Err(AppError::rate_limited(
            "too many failed login attempts",
            u64::try_from(failure_window_secs).unwrap_or(1),
        ))
    } else {
        Ok(())
    }
}

async fn record_login_attempt(
    pool: &Database,
    identifier: &str,
    tenant_id: Option<Uuid>,
    success: bool,
) {
    if let Err(err) = storage::record_login_attempt(pool, identifier, tenant_id, success).await {
        tracing::warn!("login attempt record failed: {err}");
    }
}

pub async fn signup_human(
    pool: &Database,
    cfg: &Config,
    req: SignupRequest,
) -> Result<SignupResponse, AppError> {
    let name = req.name.clone();
    let email = req.email.clone();

    // Validation, argon2 hashing and token generation all happen before any
    // transaction is open — see `PreparedSignup`.
    let prepared = match prepare_signup_human(cfg, req) {
        Ok(prepared) => prepared,
        Err(err) => return Err(record_signup_rejection(pool, cfg, &name, &email, err).await),
    };

    let mut tx = pool.begin().await.map_err(db_err)?;
    if let Err(err) = write_signup_human(&mut tx, &prepared).await {
        drop(tx);
        return Err(record_signup_rejection(pool, cfg, &name, &email, err).await);
    }

    let event = audit::AuditEvent {
        actor_entity_id: Some(prepared.entity_id),
        tenant_id: None,
        target_kind: Some("entity"),
        target_id: Some(prepared.entity_id),
        event: "auth.signup",
        outcome: AuditOutcome::Allow,
        details: serde_json::json!({
            "name": name,
            "email": normalize_email_lossy(&email),
        }),
    };
    // The signup writes and the `auth.signup` event commit together.
    audit::commit_with_audit(pool, tx, cfg.events.enabled(), &event).await?;

    // Only once the account is durable. Sending inside the transaction would
    // hold a pooled connection across a blocking template read and a full SMTP
    // round-trip on a public, unauthenticated endpoint, and would make an SMTP
    // outage roll the account back — the caller can retry via
    // `resend_verification` instead.
    send_verification_email(cfg, &prepared.email, &prepared.token).await?;

    Ok(SignupResponse {
        entity_id: prepared.entity_id,
        email: prepared.email,
        verification_required: true,
    })
}

/// Records a failed signup attempt and hands the error back.
///
/// Only authorization-shaped failures are a signup *decision* worth an
/// `auth.signup` row; internal and database errors are surfaced without one, as
/// they always have been. Both the pre-transaction and write phases classify
/// through here, so a `BadRequest` raised by either is audited identically.
async fn record_signup_rejection(
    pool: &Database,
    cfg: &Config,
    name: &str,
    email: &str,
    err: AppError,
) -> AppError {
    if !matches!(
        err,
        AppError::Unauthorized(_) | AppError::BadRequest(_) | AppError::Forbidden
    ) {
        return err;
    }
    audit::write(
        pool,
        cfg.events.enabled(),
        audit::AuditEvent {
            actor_entity_id: None,
            tenant_id: None,
            target_kind: None,
            target_id: None,
            event: "auth.signup",
            outcome: AuditOutcome::Deny,
            details: serde_json::json!({
                "name": name,
                "email": normalize_email_lossy(email),
            }),
        },
    )
    .await;
    err
}

/// Everything a signup needs computed *before* its transaction opens.
///
/// Password strength checks, two argon2 hashes and token generation are
/// deliberately slow; running them while a transaction is open would hold a
/// pooled connection for their whole duration.
struct PreparedSignup {
    entity_id: Uuid,
    email_id: Uuid,
    email: String,
    name: String,
    attributes: Value,
    password_hash: String,
    token_id: Uuid,
    token: String,
    token_hash: String,
    expires_at: DateTime<Utc>,
}

fn prepare_signup_human(cfg: &Config, req: SignupRequest) -> Result<PreparedSignup, AppError> {
    let name = validate_entity_name(&req.name)?;
    if req.password.is_empty() {
        return Err(AppError::bad_request("password is required"));
    }
    validate_password_strength(&req.password)?;
    let email = normalize_email(&req.email)?;
    // The email a person signs up with is the request's own `email`.
    crate::models::attributes::refuse_unkept(Some(&req.attributes), &[], "this caller's model")?;
    let attributes = normalize_json_object(req.attributes);
    let password_hash = hash_secret(req.password.as_bytes())?;
    let (token_id, token_secret, token) = new_secret_token("atomv");
    let token_hash = hash_secret(token_secret.as_bytes())?;
    let expires_at = checked_expiration_from_now(
        "ATOM_EMAIL_VERIFICATION_EXPIRY_SECS",
        cfg.email_verification_expiry_secs,
    )?;

    Ok(PreparedSignup {
        entity_id: Uuid::new_v4(),
        email_id: Uuid::new_v4(),
        email,
        name,
        attributes,
        password_hash,
        token_id,
        token,
        token_hash,
        expires_at,
    })
}

/// SQL only — every expensive step already ran in [`prepare_signup_human`].
async fn write_signup_human(
    tx: &mut DbTransaction<'_>,
    prepared: &PreparedSignup,
) -> Result<(), AppError> {
    storage::insert_signup_entity(
        tx,
        prepared.entity_id,
        EntityKind::Human,
        &prepared.name,
        &prepared.attributes,
    )
    .await
    .map_err(|err| signup_conflict(err, "Username already taken"))?;

    super::repo::add_authenticated_user_membership_in_tx(tx, prepared.entity_id).await?;

    storage::insert_signup_email(tx, prepared.email_id, prepared.entity_id, &prepared.email)
        .await
        .map_err(|err| signup_conflict(err, "Email address already taken"))?;

    storage::insert_signup_password(
        tx,
        Uuid::new_v4(),
        prepared.entity_id,
        CredentialKind::Password,
        &prepared.email,
        &prepared.password_hash,
    )
    .await
    .map_err(db_err)?;

    insert_email_token_in_tx(
        tx,
        prepared.token_id,
        prepared.entity_id,
        prepared.email_id,
        prepared.token_hash.clone(),
        prepared.expires_at,
    )
    .await
}

fn signup_conflict(err: sqlx::Error, message: &str) -> AppError {
    if crate::error::is_unique_violation(&err) {
        return AppError::conflict(message);
    }
    db_err(err)
}

pub async fn verify_email(pool: &Database, token: &str) -> Result<(), AppError> {
    let (token_id, token_secret) = parse_secret_token(token, "atomv")
        .ok_or_else(|| AppError::bad_request("invalid verification token"))?;

    let row = storage::verification_token(pool, token_id)
        .await
        .map_err(|e| match e {
            sqlx::Error::RowNotFound => AppError::bad_request("invalid verification token"),
            other => AppError::Database(other),
        })?;

    let secret_hash: String = row.secret_hash;
    let expires_at: DateTime<Utc> = row.expires_at;
    let consumed_at: Option<DateTime<Utc>> = row.consumed_at;
    if consumed_at.is_some() || expires_at < Utc::now() {
        return Err(AppError::bad_request("verification token expired"));
    }
    if !verify_secret(token_secret.as_bytes(), &secret_hash) {
        return Err(AppError::bad_request("invalid verification token"));
    }

    let email_id: Uuid = row.email_id;
    let entity_id: Uuid = row.entity_id;
    let mut tx = pool.begin().await.map_err(db_err)?;
    if super::repo::lock_active_entity(&mut tx, entity_id)
        .await?
        .is_none()
    {
        return Err(AppError::bad_request("invalid verification token"));
    }
    let updated = storage::consume_verification_token(&mut tx, token_id)
        .await
        .map_err(db_err)?;
    if updated == 0 {
        return Err(AppError::bad_request("verification token expired"));
    }
    storage::verify_canonical_email(&mut tx, email_id)
        .await
        .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(())
}

pub async fn resend_verification(
    pool: &Database,
    cfg: &Config,
    email: &str,
) -> Result<(), AppError> {
    let email = normalize_email(email)?;
    let row = storage::unverified_email_owner(pool, &email)
        .await
        .map_err(db_err)?;

    let Some(row) = row else {
        return Ok(());
    };

    let email_id: Uuid = row.email_id;
    let entity_id: Uuid = row.entity_id;
    let (token_id, token_secret, token) = new_secret_token("atomv");
    let token_hash = hash_secret(token_secret.as_bytes())?;
    let expires_at = checked_expiration_from_now(
        "ATOM_EMAIL_VERIFICATION_EXPIRY_SECS",
        cfg.email_verification_expiry_secs,
    )?;

    storage::insert_verification_token(pool, token_id, entity_id, email_id, token_hash, expires_at)
        .await
        .map_err(db_err)?;

    if let Err(err) = send_verification_email(cfg, &email, &token).await {
        tracing::warn!("verification email resend failed: {err}");
    }
    Ok(())
}

pub async fn request_password_reset(
    pool: &Database,
    cfg: &Config,
    req: PasswordResetRequest,
) -> Result<(), AppError> {
    let email = normalize_email(&req.email)?;
    let row = storage::password_reset_email_owner(pool, &email)
        .await
        .map_err(db_err)?;

    let Some(row) = row else {
        return Ok(());
    };

    let email_id: Uuid = row.email_id;
    let entity_id: Uuid = row.entity_id;
    let (token_id, token_secret, token) = new_secret_token("atomr");
    let token_hash = hash_secret(token_secret.as_bytes())?;
    let expires_at = Utc::now() + Duration::minutes(30);

    storage::insert_password_reset_token(
        pool, token_id, entity_id, email_id, token_hash, expires_at,
    )
    .await
    .map_err(db_err)?;

    if let Err(err) =
        send_password_reset_email(cfg, &email, &cfg.password_reset_redirect, &token).await
    {
        tracing::warn!("password reset email send failed: {err}");
    }
    Ok(())
}

pub async fn reset_password(
    pool: &Database,
    cache: Option<&crate::cache::CacheClient>,
    req: PasswordResetConfirmRequest,
) -> Result<(), AppError> {
    if let Some(confirm_password) = req.confirm_password.as_deref() {
        if confirm_password != req.password {
            return Err(AppError::bad_request(
                "password confirmation does not match",
            ));
        }
    }
    validate_password_strength(&req.password)?;
    let (token_id, token_secret) = parse_secret_token(&req.token, "atomr")
        .ok_or_else(|| AppError::bad_request("invalid password reset token"))?;

    let row = storage::password_reset_token(pool, token_id)
        .await
        .map_err(|e| match e {
            sqlx::Error::RowNotFound => AppError::bad_request("invalid password reset token"),
            other => AppError::Database(other),
        })?;

    let secret_hash: String = row.secret_hash;
    let expires_at: DateTime<Utc> = row.expires_at;
    let consumed_at: Option<DateTime<Utc>> = row.consumed_at;
    if consumed_at.is_some() || expires_at < Utc::now() {
        return Err(AppError::bad_request("password reset token expired"));
    }
    if !verify_secret(token_secret.as_bytes(), &secret_hash) {
        return Err(AppError::bad_request("invalid password reset token"));
    }

    let entity_id: Uuid = row.entity_id;
    let email_id: Uuid = row.email_id;
    let email: String = storage::email_address(pool, email_id)
        .await
        .map_err(db_err)?;
    let password_hash = hash_secret(req.password.as_bytes())?;

    let mut tx = pool.begin().await.map_err(db_err)?;
    if super::repo::lock_active_entity(&mut tx, entity_id)
        .await?
        .is_none()
    {
        return Err(AppError::bad_request("invalid password reset token"));
    }
    ensure_no_active_config_managed_credential_in_tx(&mut tx, entity_id, CredentialKind::Password)
        .await?;

    // Every active session is about to be bulk-revoked below — enumerated
    // *inside* the transaction, right after the entity lock: `create_session`
    // takes that same lock, so a concurrently created session either
    // committed before we acquired it (visible here) or is blocked until we
    // finish. A pre-transaction pool query could miss one, leaving its cache
    // entry uninvalidated indefinitely. See `src/cache/mod.rs`'s consistency
    // model.
    let session_keys: Vec<String> = storage::active_session_ids(&mut tx, entity_id)
        .await
        .map_err(db_err)?
        .into_iter()
        .map(crate::cache::keys::session)
        .collect();

    let cache_lease = match cache {
        Some(cache) => Some(
            cache
                .begin(crate::cache::CacheCategory::Session, &session_keys)
                .await?,
        ),
        None => None,
    };
    let outcome =
        finish_password_reset_in_tx(&mut tx, token_id, entity_id, &email, password_hash).await;
    let outcome = match outcome {
        Ok(()) => tx.commit().await.map_err(db_err),
        Err(err) => {
            let original = err.to_string();
            match tx.rollback().await {
                Ok(()) => Err(err),
                Err(rollback_err) => Err(AppError::Internal(anyhow::anyhow!(
                    "password reset failed: {original}; rollback also failed: {rollback_err}"
                ))),
            }
        }
    };
    if let (Some(cache), Some(lease)) = (cache, cache_lease) {
        cache.end(lease).await;
    }
    outcome
}

async fn finish_password_reset_in_tx(
    tx: &mut DbTransaction<'_>,
    token_id: Uuid,
    entity_id: Uuid,
    email: &str,
    password_hash: String,
) -> Result<(), AppError> {
    let updated = storage::consume_password_reset_token(tx, token_id)
        .await
        .map_err(db_err)?;
    if updated == 0 {
        return Err(AppError::bad_request("password reset token expired"));
    }
    storage::revoke_passwords(tx, entity_id)
        .await
        .map_err(db_err)?;
    storage::insert_replacement_password(
        tx,
        Uuid::new_v4(),
        entity_id,
        CredentialKind::Password,
        email,
        password_hash,
    )
    .await
    .map_err(db_err)?;
    storage::revoke_sessions(tx, entity_id)
        .await
        .map_err(db_err)?;
    // A password reset is a full identity-state reset: a pending email-change
    // request was minted under the pre-reset credential state (possibly by a
    // briefly-compromised session) and must die with it. Otherwise an attacker
    // who requested a change to their own mailbox could wait out the owner's
    // password recovery, then confirm — re-pointing password recovery at the
    // attacker's inbox and taking over the account permanently. The mirror of
    // the confirm flow invalidating old-state verification/reset tokens in
    // the other direction.
    storage::invalidate_email_changes(tx, entity_id)
        .await
        .map_err(db_err)?;
    Ok(())
}

// ─── Email change (issue #110, workstream A) ───────────────────────────────
//
// A dedicated verify-before-apply flow, deliberately separate from the
// generic self-profile path (`self_profile::try_update`), which excludes
// email precisely because it is a login/recovery/OAuth-linking identifier,
// not display metadata. `attributes.email` stays out of the self-profile
// allowlist; this is the only self-service way a global human can change it.
//
// Scope: global human identities only (`tenant_id IS NULL`), matching #109's
// precedent. Issue #99's tenant-local human identities need this state and
// these tokens bound to a home tenant, which this flow does not yet do —
// extending it is out of scope here and left to #99's implementation.

/// `POST /auth/email/change/request`. Requires a real, recent session — no
/// access token, scoped or unscoped, and no session older than
/// `cfg.email_change_max_session_age_secs`. There is no dedicated step-up/
/// reauthentication mechanism in Atom; the session-recency check is the
/// deliberate stand-in (see the field doc on `Config::email_change_max_session_age_secs`).
/// Mutates nothing in `entity_emails`, `entities.attributes`, or credentials —
/// only inserts a token. Enumeration-resistant: a proposed email already
/// live on another account returns `Ok(())` exactly like a fresh token would,
/// without minting one or sending mail — mirrors `request_password_reset`/
/// `resend_verification`.
pub async fn request_email_change(
    pool: &Database,
    cfg: &Config,
    auth: &AuthContext,
    req: EmailChangeRequest,
) -> Result<(), AppError> {
    let session_id = auth.require_session()?;

    let entity = super::repo::get_entity(pool, auth.entity_id).await?;
    if entity.kind != EntityKind::Human || entity.tenant_id.is_some() {
        return Err(AppError::bad_request(
            "self-service email change is only available for global human accounts",
        ));
    }

    let session_created_at: DateTime<Utc> = storage::session_created_at(pool, session_id)
        .await
        .map_err(db_err)?;
    let max_age = Duration::seconds(cfg.email_change_max_session_age_secs as i64);
    if Utc::now().signed_duration_since(session_created_at) > max_age {
        return Err(AppError::unauthorized(
            "this session is too old to request an email change; log in again",
        ));
    }

    let new_email = normalize_email(&req.new_email)?;
    let current_email: Option<String> = storage::current_email(pool, auth.entity_id)
        .await
        .map_err(db_err)?;
    let Some(current_email) = current_email else {
        return Err(AppError::bad_request("account has no email on file"));
    };
    if new_email == current_email {
        return Err(AppError::bad_request(
            "new email must differ from the current email",
        ));
    }

    let taken: bool = storage::email_is_taken(pool, &new_email)
        .await
        .map_err(db_err)?;
    if taken {
        return Ok(());
    }

    let (token_id, token_secret, token) = new_secret_token("atomc");
    let token_hash = hash_secret(token_secret.as_bytes())?;
    let expires_at = checked_expiration_from_now(
        "ATOM_EMAIL_CHANGE_EXPIRY_SECS",
        cfg.email_change_expiry_secs,
    )?;

    let mut tx = pool.begin().await.map_err(db_err)?;
    // Serialize issuance on the entity lock — the same lock, taken in the
    // same order, that `confirm_email_change` and every other identity
    // mutation uses. Without it, two overlapping requests each supersede
    // only what was already committed, miss each other's uncommitted insert,
    // and both land live: two honourable pending tokens, with either
    // proposed email confirmable — the opposite of "latest request only".
    if super::repo::lock_active_entity(&mut tx, auth.entity_id)
        .await?
        .is_none()
    {
        return Err(AppError::not_found("account not found"));
    }
    // A config-managed identity belongs to the bootstrap YAML; applying a
    // self-service email change to it would desync the database from the
    // file and break the next startup's reconciliation. The confirm
    // transaction enforces the same guard — checked here too so a dead-end
    // token is never minted and mailed at all.
    crate::managed_by::ensure_not_config_managed_in_tx(&mut tx, "entities", auth.entity_id).await?;
    // Supersede older pending requests for this entity — only the most
    // recent one is honourable, and confirming a stale one would apply a
    // proposed email the user may no longer want.
    storage::supersede_email_changes(&mut tx, auth.entity_id)
        .await
        .map_err(db_err)?;
    storage::insert_email_change(
        &mut tx,
        storage::InsertEmailChange {
            token_id,
            entity_id: auth.entity_id,
            session_id,
            current_email: &current_email,
            new_email: &new_email,
            token_hash: &token_hash,
            expires_at,
        },
    )
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;

    if let Err(err) = send_email_change_email(cfg, &new_email, &token).await {
        tracing::warn!("email change confirmation send failed: {err}");
    }
    Ok(())
}

/// `POST /auth/email/change/confirm`. Unauthenticated by design (like
/// `reset_password`) — the token itself, proven only by receipt at the
/// proposed mailbox, is the credential. Deliberately does **not** require the
/// requesting session to still be alive: the token is emailed to a different
/// inbox than the one the browser session lives in, so pinning confirmation
/// to that exact session would block the common cross-device flow (request
/// from a laptop, confirm from the phone the new mail arrived on) for no
/// extra security the confirmation transaction doesn't already provide by
/// revoking every session on success.
pub async fn confirm_email_change(
    pool: &Database,
    cfg: &Config,
    cache: Option<&crate::cache::CacheClient>,
    events_enabled: bool,
    req: EmailChangeConfirmRequest,
) -> Result<(), AppError> {
    let (token_id, token_secret) = parse_secret_token(&req.token, "atomc")
        .ok_or_else(|| AppError::bad_request("invalid email change token"))?;

    let row = storage::email_change_token(pool, token_id)
        .await
        .map_err(|e| match e {
            sqlx::Error::RowNotFound => AppError::bad_request("invalid email change token"),
            other => AppError::Database(other),
        })?;

    let secret_hash: String = row.secret_hash;
    let expires_at: DateTime<Utc> = row.expires_at;
    let consumed_at: Option<DateTime<Utc>> = row.consumed_at;
    if consumed_at.is_some() || expires_at < Utc::now() {
        return Err(AppError::bad_request("email change token expired"));
    }
    if !verify_secret(token_secret.as_bytes(), &secret_hash) {
        return Err(AppError::bad_request("invalid email change token"));
    }

    let entity_id: Uuid = row.entity_id;
    let current_email: String = row.current_email;
    let new_email: String = row.new_email;

    let mut tx = pool.begin().await.map_err(db_err)?;
    if super::repo::lock_active_entity(&mut tx, entity_id)
        .await?
        .is_none()
    {
        return Err(AppError::bad_request("invalid email change token"));
    }
    // The authoritative ownership guard — the same check the request path
    // applies. The entity row is already locked above, so the marker cannot
    // be stamped by a concurrent bootstrap reconciliation between the check
    // and the writes it protects.
    crate::managed_by::ensure_not_config_managed_in_tx(&mut tx, "entities", entity_id).await?;

    // Same lock ordering as every other identity mutation touching this
    // table (`sync_entity_email_from_attrs_in_tx`, `verify_email`,
    // `reset_password`): the active entity first, then the canonical email
    // row. `deleted_at IS NULL` treats a since-deactivated email (e.g. an
    // admin cleared `attributes.email`) the same as one that changed — both
    // fail the drift check below rather than resurrecting a removed row.
    let locked_email: Option<(Uuid, String)> = storage::lock_current_email(&mut tx, entity_id)
        .await
        .map_err(db_err)?;
    let Some((email_id, live_email)) = locked_email else {
        return Err(AppError::bad_request(
            "your email address changed since this request was made; request the change again",
        ));
    };
    if live_email != current_email {
        // Fail safely: the precondition this token was issued under no
        // longer holds. Deliberately does not consume the token — if
        // whatever changed the email gets reverted, a legitimate retry with
        // the same token should still be able to succeed, and the token is
        // still bounded by its own expiry either way.
        return Err(AppError::bad_request(
            "your email address changed since this request was made; request the change again",
        ));
    }

    let consumed = storage::consume_email_change(&mut tx, token_id)
        .await
        .map_err(db_err)?;
    if consumed == 0 {
        return Err(AppError::bad_request(
            "email change token already used or expired",
        ));
    }
    // Defensive re-sweep: consume every other still-pending token for this
    // entity, so only one email change can ever land from a confirm. Issuance
    // now serializes on the same entity lock (see the request path), so at
    // most one pending token exists at any committed instant — the sweep
    // stays as belt-and-braces against rows predating that serialization.
    storage::consume_other_email_changes(&mut tx, entity_id)
        .await
        .map_err(db_err)?;

    // Old-state cleanup: outstanding verification/reset tokens tied to the
    // email being replaced can never be redeemed against the new one.
    super::repo::invalidate_email_tokens_in_tx(&mut tx, email_id).await?;

    let entity_row = storage::entity_email_mirror(&mut tx, entity_id)
        .await
        .map_err(db_err)?;
    let attributes: Value = entity_row.attributes;
    let external_id: Option<String> = entity_row.external_id;

    // Explicit case-insensitive recheck, ahead of and independent from the
    // unique index below. `idx_entity_emails_email` is a plain (case-
    // sensitive) index — it only enforces case-insensitive uniqueness
    // transitively, because every writer normalizes to lowercase before
    // storing (`normalize_email`/`normalize_email_lossy`). Checking with
    // `lower()` here does not depend on that invariant holding for every row
    // that could ever exist (a bootstrap-provisioned row predating a
    // normalization fix, for one) — see AGENTS.md on why this codebase
    // never trusts a single-path invariant for uniqueness.
    let case_insensitive_collision: bool = storage::email_collision(&mut tx, &new_email, entity_id)
        .await
        .map_err(db_err)?;
    if case_insensitive_collision {
        return Err(AppError::conflict("Email address already taken"));
    }

    storage::change_canonical_email(&mut tx, email_id, &new_email)
        .await
        .map_err(entity_write_conflict)?;

    storage::change_password_identifier(&mut tx, entity_id, &new_email)
        .await
        .map_err(db_err)?;

    // Compatibility mirror: only entities that already carry `attributes.email`
    // (bootstrap-provisioned or admin-managed rows — see
    // `sync_entity_email_from_attrs_in_tx`) get it kept in sync. An entity that
    // never had the key does not gain one here; this flow's canonical write is
    // always `entity_emails`.
    if attributes.get("email").is_some() {
        let mut updated = attributes;
        updated["email"] = Value::String(new_email.clone());
        storage::change_email_mirror(&mut tx, entity_id, updated)
            .await
            .map_err(db_err)?;
    }

    // Enumerated under the entity lock taken above, so no session created
    // concurrently (itself gated on the same lock — see `create_session_in_tx`)
    // can be missed. Every session is revoked, including the requesting one:
    // a fresh login is required everywhere, matching `reset_password`.
    let session_ids: Vec<Uuid> = storage::email_change_sessions(&mut tx, entity_id)
        .await
        .map_err(db_err)?;
    let session_keys: Vec<String> = session_ids
        .iter()
        .copied()
        .map(crate::cache::keys::session)
        .collect();
    let entity_status_keys = [crate::cache::keys::entity_status(entity_id)];

    let leases = match cache {
        Some(cache) => Some(
            crate::cache::invalidate::begin_all(
                cache,
                &[
                    (
                        crate::cache::CacheCategory::Session,
                        session_keys.as_slice(),
                    ),
                    (
                        crate::cache::CacheCategory::EntityStatus,
                        entity_status_keys.as_slice(),
                    ),
                ],
            )
            .await?,
        ),
        None => None,
    };

    let outcome = async {
        storage::revoke_email_change_sessions(&mut tx, entity_id)
            .await
            .map_err(db_err)?;

        audit::commit_with_audit(
            pool,
            tx,
            events_enabled,
            &audit::AuditEvent {
                actor_entity_id: Some(entity_id),
                tenant_id: None,
                target_kind: Some("entity"),
                target_id: Some(entity_id),
                event: "entity.update",
                outcome: AuditOutcome::Allow,
                details: serde_json::json!({
                    "external_id": external_id,
                    "field": "email",
                }),
            },
        )
        .await
    }
    .await;

    if let (Some(cache), Some(leases)) = (cache, leases) {
        crate::cache::invalidate::end_all(cache, leases).await;
    }
    outcome?;

    if let Err(err) = send_email_change_notice_email(cfg, &current_email, &new_email).await {
        tracing::warn!("email change old-address notice send failed: {err}");
    }
    Ok(())
}

async fn send_email_change_email(cfg: &Config, email: &str, token: &str) -> Result<(), AppError> {
    let confirm_url = url_with_params(&cfg.email_change_redirect, &[("token", token)]);
    mail::send_templated_email(
        cfg,
        mail::EmailTemplate::EmailChange,
        email,
        &confirm_url,
        &[("confirm_url", confirm_url.as_str())],
    )
    .await
}

/// Sent to the address being *replaced*, after the change has committed.
/// Carries no token/link/secret by design — an attacker who triggered an
/// unwanted change must not be able to harvest anything useful from this
/// message, and a legitimate recipient needs no link to act on: the account
/// is already changed, so the remedy is contacting an administrator.
async fn send_email_change_notice_email(
    cfg: &Config,
    old_email: &str,
    new_email: &str,
) -> Result<(), AppError> {
    mail::send_templated_email(
        cfg,
        mail::EmailTemplate::EmailChangeNotice,
        old_email,
        new_email,
        &[("new_email", new_email)],
    )
    .await
}

pub async fn oauth_start(
    pool: &Database,
    cfg: &Config,
    provider_name: &str,
    return_to: Option<String>,
    client_state: Option<String>,
) -> Result<String, AppError> {
    if client_state
        .as_ref()
        .is_some_and(|state| state.is_empty() || state.len() > 256)
    {
        return Err(AppError::bad_request("invalid client state"));
    }
    let provider = oidc_provider(cfg, provider_name)?;
    let return_to = normalize_return_to(return_to)?;
    let (pkce_challenge, pkce_verifier) = PkceCodeChallenge::new_random_sha256();
    let (state_id, state_secret, state_token) = new_secret_token("atoms");
    let state_hash = hash_secret(state_secret.as_bytes())?;
    let nonce = Nonce::new_random();

    storage::insert_oauth_state(
        pool,
        storage::InsertOauthState {
            state_id,
            name: &provider.name,
            state_hash,
            pkce_verifier: pkce_verifier.secret(),
            nonce: nonce.secret(),
            return_to: return_to.as_deref(),
            client_state: client_state.as_deref(),
            expires_at: checked_expiration_from_now(
                "ATOM_OAUTH_STATE_EXPIRY_SECS",
                cfg.oauth_state_expiry_secs,
            )?,
        },
    )
    .await
    .map_err(db_err)?;

    if github_provider(provider) {
        return super::oauth_github::authorize_url(
            cfg,
            provider,
            &state_token,
            pkce_challenge.as_str(),
        );
    }
    let client = oidc_client(cfg, provider).await?;
    let mut request = client.authorize_url(
        CoreAuthenticationFlow::AuthorizationCode,
        || CsrfToken::new(state_token),
        || nonce,
    );
    if provider.name == "apple" {
        request = request.add_extra_param("response_mode", "form_post");
    } else {
        request = request.set_pkce_challenge(pkce_challenge);
    }
    for scope in oidc_scopes(provider) {
        request = request.add_scope(Scope::new(scope));
    }
    let (url, _, _) = request.url();
    Ok(url.to_string())
}

pub async fn oauth_callback(
    pool: &Database,
    cfg: &Config,
    primary_key: &LoadedKey,
    provider_name: &str,
    query: OAuthCallbackQuery,
) -> String {
    match oauth_callback_inner(pool, cfg, primary_key, provider_name, query).await {
        Ok(url) => url,
        Err(_) => redirect_with_error(cfg, "Sign-in failed. Please try again."),
    }
}

async fn oauth_callback_inner(
    pool: &Database,
    cfg: &Config,
    _primary_key: &LoadedKey,
    provider_name: &str,
    query: OAuthCallbackQuery,
) -> Result<String, AppError> {
    let OAuthCallbackQuery {
        code,
        state,
        error,
        user,
    } = query;
    if let Some(error) = error {
        return Err(AppError::unauthorized(format!(
            "oauth provider error: {error}"
        )));
    }
    let code = code.ok_or_else(|| AppError::bad_request("missing oauth code"))?;
    let state = state.ok_or_else(|| AppError::bad_request("missing oauth state"))?;
    let provider = oidc_provider(cfg, provider_name)?;
    let state_row = consume_oauth_state(pool, &provider.name, &state).await?;
    let ProviderIdentity {
        subject,
        email,
        picture,
        name,
    } = if github_provider(provider) {
        super::oauth_github::exchange(cfg, provider, &code, &state_row.pkce_verifier).await?
    } else {
        oidc_identity(cfg, provider, code, &state_row, user.as_deref()).await?
    };
    let profile = serde_json::json!({
        "subject": subject,
        "email": email,
        "email_verified": true,
        "picture": picture,
        "name": name
    });
    let entity_id = match upsert_oauth_identity(
        pool,
        &provider.name,
        &subject,
        &email,
        name.as_deref(),
        profile,
    )
    .await?
    {
        OAuthIdentityOutcome::Linked(entity_id) => entity_id,
        OAuthIdentityOutcome::EmailVerificationRequired(entity_id) => {
            let verification_code = match state_row.client_state.as_deref() {
                Some(binding) => Some(
                    create_exchange_code_with_prefix(
                        pool,
                        entity_id,
                        cfg.auth_exchange_code_expiry_secs,
                        Some(binding),
                        Some(&email),
                        "atomv",
                    )
                    .await?,
                ),
                None => None,
            };
            return Ok(redirect_for_oauth_verification(
                cfg,
                state_row.client_state.as_deref(),
                verification_code.as_deref(),
            ));
        }
    };
    let code = create_exchange_code(
        pool,
        entity_id,
        cfg.auth_exchange_code_expiry_secs,
        state_row.client_state.as_deref(),
        Some(&email),
    )
    .await?;

    Ok(redirect_with_code(
        cfg,
        &code,
        state_row.return_to.as_deref(),
    ))
}

/// Who a provider says signed in: its stable subject, the verified email, and
/// the profile picture and display name it offers, if any.
#[derive(Debug, PartialEq)]
pub(super) struct ProviderIdentity {
    pub(super) subject: String,
    pub(super) email: String,
    pub(super) picture: Option<String>,
    pub(super) name: Option<String>,
}

/// A provider's display name as Atom keeps it: cleaned by the entity-name
/// rules, or nothing, so a bad value falls back to the email instead of
/// failing the sign-in. Direction marks are dropped. Names with other
/// invisible or direction-changing characters, a joiner that does not sit
/// between two visible characters, or no letter or digit are refused, since
/// they can pose as another name.
pub(super) fn provider_name(name: Option<&str>) -> Option<String> {
    let name: String = name?
        .chars()
        .filter(|c| !matches!(c, '\u{61C}' | '\u{200E}' | '\u{200F}'))
        .collect();
    let name = validate_entity_name(&name).ok()?;
    let chars: Vec<char> = name.chars().collect();
    let joiners_between_letters = chars.iter().enumerate().all(|(i, c)| {
        !matches!(c, '\u{200C}' | '\u{200D}')
            || (i > 0
                && is_joinable(chars[i - 1])
                && chars.get(i + 1).is_some_and(|next| is_joinable(*next)))
    });
    let spoofable = chars.iter().any(|c| is_invisible_char(*c)) || !joiners_between_letters;
    (!spoofable && chars.iter().any(|c| c.is_alphanumeric())).then_some(name)
}

/// A character a ZWNJ or ZWJ may sit next to: visible, not whitespace, and
/// not another joiner.
fn is_joinable(c: char) -> bool {
    !c.is_whitespace() && !is_invisible_char(c) && !matches!(c, '\u{200C}' | '\u{200D}')
}

/// Characters that are invisible or reorder text, or that render as blanks
/// although Unicode counts them as letters.
fn is_invisible_char(c: char) -> bool {
    matches!(
        c,
        '\u{AD}'
            | '\u{600}'..='\u{605}'
            | '\u{6DD}'
            | '\u{70F}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{180E}'
            | '\u{200B}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{E0000}'..='\u{E007F}'
    )
}

/// The OIDC display name: the `name` claim, else the given and family names
/// together, else the given name alone.
fn oidc_display_name(
    name: Option<&str>,
    given: Option<&str>,
    family: Option<&str>,
) -> Option<String> {
    if let Some(name) = provider_name(name) {
        return Some(name);
    }
    if let (Some(given), Some(family)) = (given, family) {
        if let Some(full) = provider_name(Some(&format!("{given} {family}"))) {
            return Some(full);
        }
    }
    provider_name(given)
}

/// The name in the `user` form field Apple posts on the first authorization.
fn apple_display_name(user: Option<&str>) -> Option<String> {
    let user: Value = serde_json::from_str(user?).ok()?;
    let part = |key: &str| user["name"][key].as_str();
    oidc_display_name(None, part("firstName"), part("lastName"))
}

const MAX_PICTURE_URL_LEN: usize = 2048;

/// A provider's picture URL as Atom keeps it: an absolute `https` URL of
/// bounded length, or nothing. Atom only records the address; whether to show
/// it, link to it or copy it is the relying application's choice.
pub(super) fn provider_picture(url: Option<&str>) -> Option<String> {
    let url = url?.trim();
    if url.is_empty() || url.len() > MAX_PICTURE_URL_LEN {
        return None;
    }
    let parsed = url::Url::parse(url).ok()?;
    (parsed.scheme() == "https" && parsed.host_str().is_some()).then(|| parsed.into())
}

fn github_provider(provider: &OidcProviderConfig) -> bool {
    provider.name == "github" && provider.issuer == "https://github.com"
}

async fn oidc_identity(
    cfg: &Config,
    provider: &OidcProviderConfig,
    code: String,
    state: &OAuthStateRow,
    apple_user: Option<&str>,
) -> Result<ProviderIdentity, AppError> {
    if provider.name == "apple" {
        // Apple's ID token carries no picture or name; the name arrives in the
        // callback's `user` field on the first authorization only.
        let (subject, email) =
            super::oauth_apple::exchange(cfg, provider, &code, &state.nonce).await?;
        return Ok(ProviderIdentity {
            subject,
            email,
            picture: None,
            name: apple_display_name(apple_user),
        });
    }
    let client = oidc_client(cfg, provider).await?;

    let http_client = oidc_http_client()?;
    let request = client
        .exchange_code(AuthorizationCode::new(code))
        .map_err(|e| AppError::Internal(anyhow::anyhow!("oauth code exchange setup: {e}")))?;
    let request = request.set_pkce_verifier(PkceCodeVerifier::new(state.pkce_verifier.clone()));
    let token_response = request
        .request_async(&http_client)
        .await
        .map_err(|e| AppError::unauthorized(format!("oauth token exchange failed: {e}")))?;

    let id_token = token_response
        .extra_fields()
        .id_token()
        .ok_or_else(|| AppError::unauthorized("oauth provider did not return id_token"))?;
    let verifier = client.id_token_verifier();
    let nonce = Nonce::new(state.nonce.clone());
    let claims = id_token
        .claims(&verifier, &nonce)
        .map_err(|e| AppError::unauthorized(format!("invalid id_token: {e}")))?;

    if claims.email_verified() != Some(true) {
        return Err(AppError::unauthorized("oauth email is not verified"));
    }
    let email = claims
        .email()
        .map(|email| normalize_email_lossy(email.as_str()))
        .ok_or_else(|| AppError::unauthorized("oauth provider did not return email"))?;
    let subject = claims.subject().as_str().to_string();
    let picture = provider_picture(
        claims
            .picture()
            .and_then(|picture| picture.get(None))
            .map(|picture| picture.as_str()),
    );
    let name = oidc_display_name(
        claims.name().and_then(|v| v.get(None)).map(|v| v.as_str()),
        claims
            .given_name()
            .and_then(|v| v.get(None))
            .map(|v| v.as_str()),
        claims
            .family_name()
            .and_then(|v| v.get(None))
            .map(|v| v.as_str()),
    );
    Ok(ProviderIdentity {
        subject,
        email,
        picture,
        name,
    })
}

pub async fn oauth_exchange(
    pool: &Database,
    cfg: &Config,
    primary_key: &LoadedKey,
    code: &str,
    client_state: Option<&str>,
) -> Result<OAuthLoginResponse, AppError> {
    let row = consume_oauth_code(pool, code, client_state, "atomx").await?;
    let entity_id = row.entity_id;
    let login = create_login_response(pool, cfg, primary_key, entity_id, Some(true)).await?;
    // The callback that minted this code has just refreshed the identity it
    // signed in with, so the most recently refreshed one is that identity.
    let picture = storage::latest_oauth_picture(pool, entity_id)
        .await
        .map_err(db_err)?;
    Ok(OAuthLoginResponse {
        login,
        email: row.email,
        picture,
    })
}

/// A single-use provider result for a relying application's registration
/// checks. It grants no session, verifies no email and links no provider.
pub async fn oauth_verification(
    pool: &Database,
    code: &str,
    client_state: Option<&str>,
) -> Result<OAuthVerificationResponse, AppError> {
    if client_state.is_none_or(str::is_empty) {
        return Err(AppError::bad_request("invalid exchange binding"));
    }
    let row = consume_oauth_code(pool, code, client_state, "atomv").await?;
    let email = row
        .email
        .ok_or_else(|| AppError::bad_request("invalid exchange code"))?;
    Ok(OAuthVerificationResponse {
        entity_id: row.entity_id,
        email,
    })
}

async fn consume_oauth_code(
    pool: &Database,
    code: &str,
    client_state: Option<&str>,
    prefix: &str,
) -> Result<storage::ExchangeCode, AppError> {
    let (code_id, code_secret) = parse_secret_token(code, prefix)
        .ok_or_else(|| AppError::bad_request("invalid exchange code"))?;
    let row = storage::exchange_code(pool, code_id)
        .await
        .map_err(|e| match e {
            sqlx::Error::RowNotFound => AppError::bad_request("invalid exchange code"),
            other => AppError::Database(other),
        })?;

    if row.client_state.as_deref() != client_state {
        return Err(AppError::bad_request("invalid exchange binding"));
    }
    if row.consumed_at.is_some()
        || row.expires_at < Utc::now()
        || !verify_secret(
            oauth_code_secret(prefix, &code_secret).as_bytes(),
            &row.secret_hash,
        )
    {
        return Err(AppError::bad_request("invalid exchange code"));
    }

    let updated = storage::consume_exchange_code(pool, code_id)
        .await
        .map_err(db_err)?;
    if updated == 0 {
        return Err(AppError::bad_request("invalid exchange code"));
    }
    Ok(row)
}

pub async fn refresh_session(
    pool: &Database,
    cfg: &Config,
    signer: &crate::auth::JwtSigner,
    entity_id: Uuid,
    session_id: Uuid,
) -> Result<LoginResponse, AppError> {
    let mut tx = pool.begin().await.map_err(db_err)?;
    let Some((_, tenant_id)) = super::repo::lock_active_entity(&mut tx, entity_id).await? else {
        return Err(AppError::unauthorized("entity is not active"));
    };

    let session =
        super::repo::refresh_session_in_tx(&mut tx, session_id, entity_id, cfg.jwt_expiry_secs)
            .await?;
    let token = crate::auth::encode_jwt_with(
        entity_id,
        session.id,
        tenant_id,
        signer,
        cfg.jwt_expiry_secs,
        &cfg.jwt_issuer,
        &cfg.jwt_audience,
    )?;
    tx.commit().await.map_err(db_err)?;

    // `session.expires_at` is the row's (possibly long, refresh-token-family)
    // deadline preserved by `refresh_session_in_tx`'s GREATEST — not
    // necessarily when this JWT itself expires. Report the JWT's own
    // expiry, matching `create_login_response`'s handling of the same
    // distinction.
    let access_token_expires_at = Utc::now() + Duration::seconds(cfg.jwt_expiry_secs as i64);

    Ok(LoginResponse {
        token: token.clone(),
        entity_id,
        session_id: session.id,
        expires_at: access_token_expires_at,
        email_verified: None,
        verification_required: false,
        access_token: token,
        access_token_expires_at,
        refresh_token: None,
        refresh_token_expires_at: None,
    })
}

const REFRESH_TOKEN_INVALID: &str = "invalid refresh token";

/// Fire-and-forget audit for a refresh-token exchange that denies without
/// mutating anything. `Deny` outcomes are never suppressed by audit policy
/// (unlike `Allow`), so every rejection reason gets recorded — see `reason`.
async fn deny_refresh_token_exchange(
    pool: &Database,
    cfg: &Config,
    reason: &'static str,
    token_id: Option<Uuid>,
    entity_id: Option<Uuid>,
    tenant_id: Option<Uuid>,
    session_id: Option<Uuid>,
) -> AppError {
    audit::write_hot_path(
        pool,
        cfg.audit_policy,
        cfg.events.enabled(),
        audit::HotPathAuditKind::AuthRefresh,
        audit::AuditEvent {
            actor_entity_id: entity_id,
            tenant_id,
            target_kind: Some("refresh_token"),
            target_id: token_id,
            event: "auth.refresh",
            outcome: AuditOutcome::Deny,
            details: serde_json::json!({ "reason": reason, "session_id": session_id }),
        },
    )
    .await;
    AppError::unauthorized(REFRESH_TOKEN_INVALID)
}

/// Rolls back the open exchange transaction and awaits it before denying.
/// `deny_refresh_token_exchange` acquires its own pool connection for the
/// audit write, which would deadlock under `max_connections = 1` against a
/// transaction connection still checked out.
#[allow(clippy::too_many_arguments)]
async fn deny_refresh_token_exchange_rollback(
    tx: DbTransaction<'_>,
    pool: &Database,
    cfg: &Config,
    reason: &'static str,
    token_id: Option<Uuid>,
    entity_id: Option<Uuid>,
    tenant_id: Option<Uuid>,
    session_id: Option<Uuid>,
) -> AppError {
    if let Err(err) = tx.rollback().await {
        tracing::warn!(error = %err, "refresh token exchange rollback failed");
    }
    deny_refresh_token_exchange(
        pool, cfg, reason, token_id, entity_id, tenant_id, session_id,
    )
    .await
}

/// Exchanges a presented refresh token for a new access JWT + rotated
/// refresh token (issue #100); every rejection reason returns the identical
/// [`REFRESH_TOKEN_INVALID`] error, so a caller can never probe whether a
/// token, session, entity, or tenant exists. `cache` is only touched on the
/// replay-detected branch, since that's the only path that revokes the
/// session.
pub async fn exchange_refresh_token(
    pool: &Database,
    cfg: &Config,
    signer: &crate::auth::JwtSigner,
    cache: Option<&crate::cache::CacheClient>,
    presented: &str,
) -> Result<TokenPairResponse, AppError> {
    if !cfg.refresh_tokens.enabled {
        return Err(AppError::unauthorized(REFRESH_TOKEN_INVALID));
    }
    // No audit write for a value that doesn't even parse as `atom_rt_...` —
    // it names no real-looking credential, so it must not cost an
    // unauthenticated caller a free `audit_logs` row per request.
    let Some((token_id, secret_bytes)) = crate::auth::parse_refresh_token(presented) else {
        return Err(AppError::unauthorized(REFRESH_TOKEN_INVALID));
    };

    let mut tx = pool.begin().await.map_err(db_err)?;

    // Discover the owning entity/tenant with a plain, unlocked read, then
    // take the canonical tenant -> entity order *before* locking the token
    // and session rows below — see `RefreshTokenOwner`'s docs.
    let Some(owner) = super::refresh_tokens::lookup_refresh_token_owner(&mut tx, token_id).await?
    else {
        return Err(deny_refresh_token_exchange_rollback(
            tx,
            pool,
            cfg,
            "not_found",
            Some(token_id),
            None,
            None,
            None,
        )
        .await);
    };

    // `lock_active_entity` returns `Err(NotFound)`, not `Ok(None)`, when the
    // entity is active but its tenant isn't — and that error's message
    // carries the tenant id. Matched explicitly here so it can't propagate
    // past the generic-error handling below.
    let tenant_id = match super::repo::lock_active_entity(&mut tx, owner.entity_id).await {
        Ok(Some((_, tenant_id))) => tenant_id,
        Ok(None) => {
            return Err(deny_refresh_token_exchange_rollback(
                tx,
                pool,
                cfg,
                "entity_inactive",
                Some(token_id),
                Some(owner.entity_id),
                owner.tenant_id,
                Some(owner.session_id),
            )
            .await);
        }
        Err(AppError::NotFound(_)) => {
            return Err(deny_refresh_token_exchange_rollback(
                tx,
                pool,
                cfg,
                "tenant_inactive",
                Some(token_id),
                Some(owner.entity_id),
                owner.tenant_id,
                Some(owner.session_id),
            )
            .await);
        }
        Err(err) => return Err(err),
    };

    let Some(locked) =
        super::refresh_tokens::lock_refresh_token_for_exchange(&mut tx, token_id).await?
    else {
        return Err(deny_refresh_token_exchange_rollback(
            tx,
            pool,
            cfg,
            "not_found",
            Some(token_id),
            Some(owner.entity_id),
            owner.tenant_id,
            Some(owner.session_id),
        )
        .await);
    };

    let verified = match cfg.signing_keys.key_encryption_key.as_ref() {
        // Config validation refuses to enable the feature without a KEK, so
        // reaching `None` here means that invariant was bypassed at runtime
        // (e.g. key rotation cleared it) — fail closed rather than treat any
        // secret as valid.
        Some(kek) => crypto::hmac_sha256_verify(kek.expose(), &secret_bytes, &locked.secret_hash),
        None => false,
    };
    if !verified {
        return Err(deny_refresh_token_exchange_rollback(
            tx,
            pool,
            cfg,
            "bad_secret",
            Some(token_id),
            Some(locked.entity_id),
            locked.tenant_id,
            Some(locked.session_id),
        )
        .await);
    }

    // Already revoked is a plain, cheap deny. Replaying it must not re-run
    // the revoke transaction on every repeat, or an attacker holding one
    // dead token can drive that indefinitely for free.
    if locked.revoked_at.is_some() {
        return Err(deny_refresh_token_exchange_rollback(
            tx,
            pool,
            cfg,
            "already_revoked",
            Some(token_id),
            Some(locked.entity_id),
            locked.tenant_id,
            Some(locked.session_id),
        )
        .await);
    }
    // A token already consumed but not yet revoked is the *first* detection
    // of replay: the loser of a concurrent exchange also lands here after
    // the winner commits, so this revokes the session and the winner's new
    // replacement too — required by the issue's concurrency spec, not a bug
    // to soften later.
    if locked.consumed_at.is_some() {
        // Only this branch mutates `sessions`, so only it pays for a cache
        // barrier. The far more common rotation-success path never touches
        // the session row and would otherwise version-bump its cache entry
        // for nothing.
        let session_key = crate::cache::keys::session(locked.session_id);
        let lease = match cache {
            Some(cache) => match cache
                .begin(
                    crate::cache::CacheCategory::Session,
                    std::slice::from_ref(&session_key),
                )
                .await
            {
                Ok(lease) => Some(lease),
                Err(err) => {
                    if let Err(rollback_err) = tx.rollback().await {
                        tracing::warn!(error = %rollback_err, "refresh token exchange rollback failed");
                    }
                    return Err(err);
                }
            },
            None => None,
        };
        let commit_result =
            match super::refresh_tokens::revoke_family_in_tx(&mut tx, locked.session_id).await {
                Ok(()) => {
                    let event = audit::AuditEvent {
                        actor_entity_id: Some(locked.entity_id),
                        tenant_id: locked.tenant_id,
                        target_kind: Some("session"),
                        target_id: Some(locked.session_id),
                        event: "auth.refresh.reuse_detected",
                        outcome: AuditOutcome::Deny,
                        details: serde_json::json!({ "token_id": token_id }),
                    };
                    audit::commit_with_audit(pool, tx, cfg.events.enabled(), &event).await
                }
                Err(err) => Err(err),
            };
        if let (Some(cache), Some(lease)) = (cache, lease) {
            cache.end(lease).await;
        }
        commit_result?;
        return Err(AppError::unauthorized(REFRESH_TOKEN_INVALID));
    }

    if locked.family_expires_at <= Utc::now() {
        return Err(deny_refresh_token_exchange_rollback(
            tx,
            pool,
            cfg,
            "expired",
            Some(token_id),
            Some(locked.entity_id),
            locked.tenant_id,
            Some(locked.session_id),
        )
        .await);
    }
    if locked.session_revoked_at.is_some() || locked.session_expires_at <= Utc::now() {
        return Err(deny_refresh_token_exchange_rollback(
            tx,
            pool,
            cfg,
            "session_inactive",
            Some(token_id),
            Some(locked.entity_id),
            locked.tenant_id,
            Some(locked.session_id),
        )
        .await);
    }
    // Tenant/entity are already locked and validated above, before the
    // token/session lock — `tenant_id` from that check is still current.

    let (new_secret, new_digest) = super::refresh_tokens::new_secret(&cfg.signing_keys)?;
    let new_token_id = Uuid::new_v4();
    super::refresh_tokens::consume_and_rotate_in_tx(
        &mut tx,
        token_id,
        new_token_id,
        locked.session_id,
        &new_digest,
        locked.family_expires_at,
    )
    .await?;

    let access_token_expires_at =
        Utc::now() + Duration::seconds(cfg.refresh_tokens.access_token_expiry_secs as i64);
    let jwt = crate::auth::encode_jwt_with(
        locked.entity_id,
        locked.session_id,
        tenant_id,
        signer,
        cfg.refresh_tokens.access_token_expiry_secs,
        &cfg.jwt_issuer,
        &cfg.jwt_audience,
    )?;
    let refresh_token = crate::auth::make_refresh_token(new_token_id, &new_secret);

    let event = audit::AuditEvent {
        actor_entity_id: Some(locked.entity_id),
        tenant_id,
        target_kind: Some("session"),
        target_id: Some(locked.session_id),
        event: "auth.refresh.rotate",
        outcome: AuditOutcome::Allow,
        details: serde_json::json!({ "old_token_id": token_id, "new_token_id": new_token_id }),
    };
    audit::commit_with_audit(pool, tx, cfg.events.enabled(), &event).await?;

    Ok(TokenPairResponse {
        access_token: jwt,
        refresh_token,
        access_token_expires_at,
        refresh_token_expires_at: locked.family_expires_at,
        entity_id: locked.entity_id,
        session_id: locked.session_id,
    })
}

async fn create_login_response(
    pool: &Database,
    cfg: &Config,
    primary_key: &LoadedKey,
    entity_id: Uuid,
    email_verified: Option<bool>,
) -> Result<LoginResponse, AppError> {
    let mut tx = pool.begin().await.map_err(db_err)?;
    let Some((_, tenant_id)) = super::repo::lock_active_entity(&mut tx, entity_id).await? else {
        return Err(AppError::unauthorized("entity is not active"));
    };

    // With refresh tokens enabled, `sessions.expires_at` becomes the
    // family's absolute deadline (long-lived) and the JWT's own lifetime is
    // the separate, short-lived `access_token_expiry_secs`. Disabled, both
    // are `jwt_expiry_secs` exactly as before this feature existed.
    let (session_expiry_secs, access_token_expiry_secs) = if cfg.refresh_tokens.enabled {
        (
            cfg.refresh_tokens.refresh_token_expiry_secs,
            cfg.refresh_tokens.access_token_expiry_secs,
        )
    } else {
        (cfg.jwt_expiry_secs, cfg.jwt_expiry_secs)
    };

    let session =
        super::repo::create_session_in_tx(&mut tx, entity_id, session_expiry_secs).await?;
    let token = encode_jwt(
        entity_id,
        session.id,
        tenant_id,
        primary_key,
        access_token_expiry_secs,
        &cfg.jwt_issuer,
        &cfg.jwt_audience,
    )?;
    // Disabled: identical to `session.expires_at`, matching this field's old
    // value exactly. `handlers::auth_cookie` uses it as the cookie's
    // Max-Age, so it must always mean "when does `token` expire".
    let access_token_expires_at = if cfg.refresh_tokens.enabled {
        Utc::now() + Duration::seconds(access_token_expiry_secs as i64)
    } else {
        session.expires_at
    };

    let refresh_token = if cfg.refresh_tokens.enabled {
        Some(
            super::refresh_tokens::create_refresh_token_family_in_tx(
                &mut tx,
                &cfg.signing_keys,
                session.id,
                session.expires_at,
            )
            .await?,
        )
    } else {
        None
    };

    tx.commit().await.map_err(db_err)?;
    Ok(LoginResponse {
        token: token.clone(),
        entity_id,
        session_id: session.id,
        expires_at: access_token_expires_at,
        email_verified,
        verification_required: email_verified == Some(false),
        access_token: token,
        access_token_expires_at,
        refresh_token,
        refresh_token_expires_at: cfg.refresh_tokens.enabled.then_some(session.expires_at),
    })
}

struct LoginIdentity {
    entity_id: Uuid,
    tenant_id: Option<Uuid>,
    status: EntityStatus,
    email_verified: Option<bool>,
    credential_identifier: Option<String>,
}

struct PasswordCredential {
    id: Uuid,
    kind: CredentialKind,
    secret_hash: String,
}

async fn resolve_login_identity(
    pool: &Database,
    identifier: &str,
    tenant_id: Option<Uuid>,
) -> Result<LoginIdentity, AppError> {
    if let Ok(email) = normalize_email(identifier) {
        if let Some(identity) = login_identity_by_email(pool, &email, tenant_id).await? {
            return Ok(identity);
        }
    }

    let row = login_entity_row(pool, identifier, tenant_id).await?;
    let entity_id = row.id;
    Ok(LoginIdentity {
        entity_id,
        tenant_id: row.tenant_id,
        status: row.status,
        email_verified: entity_email_verified(pool, entity_id).await?,
        credential_identifier: None,
    })
}

async fn entity_email_verified(pool: &Database, entity_id: Uuid) -> Result<Option<bool>, AppError> {
    let row = storage::email_verification_status(pool, entity_id)
        .await
        .map_err(db_err)?;

    let email_count: i64 = row.email_count;
    if email_count == 0 {
        return Ok(None);
    }
    Ok(Some(row.any_verified))
}

async fn login_identity_by_email(
    pool: &Database,
    email: &str,
    tenant_id: Option<Uuid>,
) -> Result<Option<LoginIdentity>, AppError> {
    let canonical = storage::canonical_login_identity(pool, email, tenant_id)
        .await
        .map_err(db_err)?;

    if let Some(row) = canonical {
        let verified_at: Option<DateTime<Utc>> = row.verified_at;
        return Ok(Some(LoginIdentity {
            entity_id: row.id,
            tenant_id: row.tenant_id,
            status: row.status,
            email_verified: Some(verified_at.is_some()),
            credential_identifier: Some(email.to_string()),
        }));
    }

    let mut rows = storage::legacy_login_identities(pool, email, tenant_id)
        .await
        .map_err(db_err)?;

    if rows.is_empty() {
        return Ok(None);
    }
    if rows.len() > 1 {
        let message = if tenant_id.is_none() {
            "tenant_id or tenant_alias required for this identifier"
        } else {
            "invalid credentials"
        };
        return Err(AppError::unauthorized(message));
    }

    let row = rows.remove(0);
    Ok(Some(LoginIdentity {
        entity_id: row.id,
        tenant_id: row.tenant_id,
        status: row.status,
        email_verified: None,
        credential_identifier: None,
    }))
}

async fn credential_for_login(
    pool: &Database,
    signing_keys: &SigningKeyConfig,
    entity_id: Uuid,
    secret: &str,
    identifier: Option<&str>,
    requested_kind: CredentialKind,
) -> Result<PasswordCredential, AppError> {
    match requested_kind {
        CredentialKind::Password => {
            if let Some(credential) =
                password_credential_for_login(pool, entity_id, identifier).await?
            {
                if verify_secret(secret.as_bytes(), &credential.secret_hash) {
                    return Ok(credential);
                }
            }
            Err(AppError::unauthorized("invalid credentials"))
        }
        CredentialKind::SharedKey => {
            shared_key_credential_for_login(pool, signing_keys, entity_id, secret).await
        }
        CredentialKind::AccessToken | CredentialKind::Certificate => Err(AppError::bad_request(
            format!("unsupported credential kind: {requested_kind:?}"),
        )),
    }
}

async fn password_credential_for_login(
    pool: &Database,
    entity_id: Uuid,
    identifier: Option<&str>,
) -> Result<Option<PasswordCredential>, AppError> {
    let row = storage::password_credential(
        pool,
        entity_id,
        CredentialKind::Password,
        CredentialStatus::Active,
        identifier,
    )
    .await
    .map_err(db_err)?;

    let Some(row) = row else {
        return Ok(None);
    };

    let secret_hash = row
        .secret_hash
        .ok_or_else(|| AppError::unauthorized("invalid credentials"))?;
    Ok(Some(PasswordCredential {
        id: row.id,
        kind: CredentialKind::Password,
        secret_hash,
    }))
}

async fn shared_key_credential_for_login(
    pool: &Database,
    signing_keys: &SigningKeyConfig,
    entity_id: Uuid,
    secret: &str,
) -> Result<PasswordCredential, AppError> {
    // Fast path: server-generated shared keys embed their own credential id, so a
    // single indexed lookup + one verify authenticates in O(1) regardless of how
    // many keys the entity holds.
    if let Some(cred_id) = embedded_shared_key_credential_id(secret) {
        if let Some(credential) = active_shared_key_by_id(pool, entity_id, cred_id).await? {
            if verify_secret(secret.as_bytes(), &credential.secret_hash) {
                return Ok(credential);
            }
        }
    }

    let lookup_hash = shared_key_lookup_hash(signing_keys, secret.as_bytes())?;
    for credential in active_shared_keys_by_lookup_hash(pool, entity_id, &lookup_hash).await? {
        if verify_secret(secret.as_bytes(), &credential.secret_hash) {
            return Ok(credential);
        }
    }

    // Compatibility fallback for rows created before lookup digests existed.
    // Modern shared-key rows must be found by credential id or lookup hash.
    for credential in active_shared_keys_without_lookup_hash(pool, entity_id).await? {
        if verify_secret(secret.as_bytes(), &credential.secret_hash) {
            return Ok(credential);
        }
    }
    Err(AppError::unauthorized("invalid credentials"))
}

/// Parse the credential UUID embedded in a server-generated shared key
/// (`atom_shared_<credid-hex>_<random-hex>`). Returns `None` for operator-supplied
/// keys that do not follow this layout.
fn embedded_shared_key_credential_id(secret: &str) -> Option<Uuid> {
    let rest = secret.strip_prefix("atom_shared_")?;
    let id_hex = rest.split('_').next()?;
    let bytes = hex::decode(id_hex).ok()?;
    Uuid::from_slice(&bytes).ok()
}

async fn active_shared_key_by_id(
    pool: &Database,
    entity_id: Uuid,
    credential_id: Uuid,
) -> Result<Option<PasswordCredential>, AppError> {
    let row = storage::shared_key_by_id(
        pool,
        credential_id,
        entity_id,
        CredentialKind::SharedKey,
        CredentialStatus::Active,
    )
    .await
    .map_err(db_err)?;

    row.map(shared_key_credential_from_row).transpose()
}

async fn active_shared_keys_by_lookup_hash(
    pool: &Database,
    entity_id: Uuid,
    lookup_hash: &[u8],
) -> Result<Vec<PasswordCredential>, AppError> {
    let rows = storage::shared_keys_by_digest(
        pool,
        entity_id,
        CredentialKind::SharedKey,
        CredentialStatus::Active,
        lookup_hash,
    )
    .await
    .map_err(db_err)?;

    rows.into_iter()
        .map(shared_key_credential_from_row)
        .collect()
}

async fn active_shared_keys_without_lookup_hash(
    pool: &Database,
    entity_id: Uuid,
) -> Result<Vec<PasswordCredential>, AppError> {
    let rows = storage::legacy_shared_keys(
        pool,
        entity_id,
        CredentialKind::SharedKey,
        CredentialStatus::Active,
    )
    .await
    .map_err(db_err)?;

    rows.into_iter()
        .map(shared_key_credential_from_row)
        .collect()
}

fn shared_key_credential_from_row(
    row: storage::SecretCredential,
) -> Result<PasswordCredential, AppError> {
    let secret_hash = row
        .secret_hash
        .ok_or_else(|| AppError::unauthorized("invalid credentials"))?;
    Ok(PasswordCredential {
        id: row.id,
        kind: CredentialKind::SharedKey,
        secret_hash,
    })
}

async fn login_entity_row(
    pool: &Database,
    identifier: &str,
    tenant_id: Option<Uuid>,
) -> Result<storage::StoredLoginIdentity, AppError> {
    if let Ok(entity_id) = Uuid::parse_str(identifier) {
        let row = match tenant_id {
            Some(tenant_id) => storage::login_entity_in_tenant(pool, entity_id, tenant_id).await,
            None => storage::login_entity_by_id(pool, entity_id).await,
        }
        .map_err(db_err)?;

        return row.ok_or_else(|| AppError::unauthorized("invalid credentials"));
    }

    let mut rows = match tenant_id {
        Some(tenant_id) => {
            storage::login_entities_by_tenant_name(pool, identifier, tenant_id).await
        }
        None => storage::login_entities_by_name(pool, identifier).await,
    }
    .map_err(db_err)?;

    if rows.is_empty() {
        if let (Some(tenant_id), Some(alias)) = (tenant_id, normalize_alias(Some(identifier))) {
            rows = storage::login_entities_by_alias(pool, alias, tenant_id)
                .await
                .map_err(db_err)?;
        }
    }

    if rows.is_empty() {
        return Err(AppError::unauthorized("invalid credentials"));
    }
    if tenant_id.is_none() && rows.len() > 1 {
        return Err(AppError::unauthorized(
            "tenant_id or tenant_alias required for this identifier",
        ));
    }
    Ok(rows.remove(0))
}

async fn resolve_login_tenant(
    pool: &Database,
    tenant_id: Option<Uuid>,
    tenant_alias: Option<&str>,
) -> Result<Option<Uuid>, AppError> {
    let tenant_alias = normalize_alias(tenant_alias);
    validate_tenant_selector(tenant_id, tenant_alias.as_deref())?;

    let Some(row) = (match (tenant_id, tenant_alias) {
        (Some(tenant_id), None) => storage::login_tenant_by_id(pool, tenant_id).await,
        (None, Some(tenant_alias)) => storage::login_tenant_by_alias(pool, tenant_alias).await,
        (None, None) => return Ok(None),
        (Some(_), Some(_)) => {
            return Err(AppError::bad_request(
                "provide either tenant_id or tenant_alias, not both",
            ))
        }
    })
    .map_err(db_err)?
    else {
        return Err(AppError::unauthorized("invalid credentials"));
    };

    let status: String = row.status;
    if status != "active" {
        return Err(AppError::unauthorized("tenant is not active"));
    }
    Ok(Some(row.id))
}

async fn insert_email_token_in_tx(
    tx: &mut DbTransaction<'_>,
    token_id: Uuid,
    entity_id: Uuid,
    email_id: Uuid,
    token_hash: String,
    expires_at: DateTime<Utc>,
) -> Result<(), AppError> {
    storage::insert_email_token(tx, token_id, entity_id, email_id, token_hash, expires_at)
        .await
        .map_err(db_err)?;
    Ok(())
}

async fn send_verification_email(cfg: &Config, email: &str, token: &str) -> Result<(), AppError> {
    let verification_url = url_with_params(&cfg.email_verification_redirect, &[("token", token)]);
    mail::send_templated_email(
        cfg,
        mail::EmailTemplate::Verification,
        email,
        &verification_url,
        &[("verification_url", verification_url.as_str())],
    )
    .await
}

async fn send_password_reset_email(
    cfg: &Config,
    email: &str,
    redirect_url: &str,
    token: &str,
) -> Result<(), AppError> {
    let reset_url = url_with_params(redirect_url, &[("token", token)]);
    mail::send_templated_email(
        cfg,
        mail::EmailTemplate::PasswordReset,
        email,
        &reset_url,
        &[("reset_url", reset_url.as_str())],
    )
    .await
}

struct OAuthStateRow {
    client_state: Option<String>,
    pkce_verifier: String,
    nonce: String,
    return_to: Option<String>,
}

async fn consume_oauth_state(
    pool: &Database,
    provider: &str,
    state: &str,
) -> Result<OAuthStateRow, AppError> {
    let (state_id, state_secret) = parse_secret_token(state, "atoms")
        .ok_or_else(|| AppError::bad_request("invalid oauth state"))?;
    let row = storage::oauth_state(pool, state_id, provider)
        .await
        .map_err(|e| match e {
            sqlx::Error::RowNotFound => AppError::bad_request("invalid oauth state"),
            other => AppError::Database(other),
        })?;

    let state_hash: String = row.state_hash;
    let expires_at: DateTime<Utc> = row.expires_at;
    let consumed_at: Option<DateTime<Utc>> = row.consumed_at;
    if consumed_at.is_some()
        || expires_at < Utc::now()
        || !verify_secret(state_secret.as_bytes(), &state_hash)
    {
        return Err(AppError::bad_request("invalid oauth state"));
    }

    let updated = storage::consume_oauth_state(pool, state_id)
        .await
        .map_err(db_err)?;
    if updated == 0 {
        return Err(AppError::bad_request("invalid oauth state"));
    }

    Ok(OAuthStateRow {
        client_state: row.client_state,
        pkce_verifier: row.pkce_verifier,
        nonce: row.nonce,
        return_to: row.return_to,
    })
}

#[derive(Debug, PartialEq, Eq)]
enum OAuthIdentityOutcome {
    Linked(Uuid),
    EmailVerificationRequired(Uuid),
}

/// The unique index on human names (one per tenant, or among the global ones).
const ENTITY_NAME_INDEX: &str = "human_name_live";

async fn upsert_oauth_identity(
    pool: &Database,
    provider: &str,
    subject: &str,
    email: &str,
    display_name: Option<&str>,
    profile: Value,
) -> Result<OAuthIdentityOutcome, AppError> {
    // Two first sign-ins can pick the same free name; the loser rolls back
    // and picks again.
    for _ in 0..2 {
        if let Some(outcome) =
            upsert_oauth_identity_once(pool, provider, subject, email, display_name, &profile)
                .await?
        {
            return Ok(outcome);
        }
    }
    Err(AppError::Internal(anyhow::anyhow!(
        "oauth entity name kept colliding"
    )))
}

/// `None` when another sign-in took the chosen entity name first.
async fn upsert_oauth_identity_once(
    pool: &Database,
    provider: &str,
    subject: &str,
    email: &str,
    display_name: Option<&str>,
    profile: &Value,
) -> Result<Option<OAuthIdentityOutcome>, AppError> {
    let mut tx = pool.begin().await.map_err(db_err)?;
    if let Some(row) = storage::linked_oauth_entity(&mut tx, provider, subject)
        .await
        .map_err(db_err)?
    {
        let entity_id: Uuid = row.entity_id;
        if super::repo::lock_active_entity(&mut tx, entity_id)
            .await?
            .is_none()
        {
            return Err(AppError::unauthorized("entity is not active"));
        }
        storage::update_oauth_identity(&mut tx, provider, subject, email, profile.clone())
            .await
            .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
        return Ok(Some(OAuthIdentityOutcome::Linked(entity_id)));
    }

    // Locks both the matched `entity_emails` row and its `entities` row.
    // Locking only `e` would let this auto-link read a soon-to-be-stale email
    // concurrently with `identity::service::confirm_email_change`, which
    // updates `entity_emails` without ever touching `entities` when the
    // entity has no `attributes.email` mirror — a plain `e`-only lock would
    // not serialize against that write at all, letting this transaction
    // commit an OAuth link keyed to an email the entity no longer owns by
    // the time it observes the row. Locking `ee` too forces this query to
    // wait for `confirm_email_change`'s (or the admin sync path's) `entity_emails
    // FOR UPDATE`, then re-check `ee.email` against the now-current row.
    let entity_id = match storage::lock_oauth_email(&mut tx, email)
        .await
        .map_err(db_err)?
    {
        Some(row) => {
            let verified_at: Option<DateTime<Utc>> = row.verified_at;
            if verified_at.is_none() {
                return Ok(Some(OAuthIdentityOutcome::EmailVerificationRequired(
                    row.entity_id,
                )));
            }
            let entity_id = row.entity_id;
            if super::repo::lock_active_entity(&mut tx, entity_id)
                .await?
                .is_none()
            {
                return Err(AppError::unauthorized("entity is not active"));
            }
            super::repo::add_authenticated_user_membership_in_tx(&mut tx, entity_id).await?;
            entity_id
        }
        None => {
            let entity_id = Uuid::new_v4();
            let name = free_entity_name(&mut tx, display_name, email).await?;
            match storage::insert_oauth_entity(&mut tx, entity_id, EntityKind::Human, &name).await {
                Err(e) if unique_violation_constraint(&e) == Some(ENTITY_NAME_INDEX) => {
                    return Ok(None);
                }
                inserted => inserted.map_err(db_err)?,
            };
            super::repo::add_authenticated_user_membership_in_tx(&mut tx, entity_id).await?;
            storage::insert_verified_oauth_email(&mut tx, Uuid::new_v4(), entity_id, email)
                .await
                .map_err(db_err)?;
            entity_id
        }
    };

    storage::insert_oauth_identity(
        &mut tx,
        storage::InsertOauthIdentity {
            id: Uuid::new_v4(),
            entity_id,
            provider,
            subject,
            email,
            profile: profile.clone(),
        },
    )
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(Some(OAuthIdentityOutcome::Linked(entity_id)))
}

/// The first name no other tenant-less entity holds: the provider's, the
/// email's local part, then the local part with a number and finally a random
/// suffix. Entity names are unique among tenant-less entities, so taking an
/// existing one would fail the sign-in.
async fn free_entity_name(
    tx: &mut DbTransaction<'_>,
    display_name: Option<&str>,
    email: &str,
) -> Result<String, AppError> {
    let local = email_local_name(email);
    let numbered = (2..10).map(|n| format!("{local}-{n}"));
    let candidates = display_name
        .map(str::to_owned)
        .into_iter()
        .chain(std::iter::once(local.clone()))
        .chain(numbered);
    for name in candidates.filter(|name| validate_entity_name(name).is_ok()) {
        if !storage::oauth_entity_name_taken(tx, &name)
            .await
            .map_err(db_err)?
        {
            return Ok(name);
        }
    }
    let mut suffix = [0u8; 4];
    OsRng.fill_bytes(&mut suffix);
    Ok(format!("{local}-{}", hex::encode(suffix)))
}

/// The email's local part as a base for an entity name: valid under the
/// entity-name rules and short enough to take a numeric or random suffix, or
/// "human" when the local part is unusable.
fn email_local_name(email: &str) -> String {
    let local: String = email
        .split('@')
        .next()
        .unwrap_or_default()
        .chars()
        .take(MAX_ENTITY_NAME_CHARS - 16)
        .collect();
    let usable = !local.chars().any(is_invisible_char) && local.chars().any(char::is_alphanumeric);
    validate_entity_name(&local)
        .ok()
        .filter(|_| usable)
        .unwrap_or_else(|| "human".to_string())
}

async fn create_exchange_code(
    pool: &Database,
    entity_id: Uuid,
    expiry_secs: u64,
    client_state: Option<&str>,
    email: Option<&str>,
) -> Result<String, AppError> {
    create_exchange_code_with_prefix(pool, entity_id, expiry_secs, client_state, email, "atomx")
        .await
}

// Bind the purpose into the hashed secret, not just the editable token prefix:
// changing an `atomv` prefix to `atomx` must never turn recovery into login.
fn oauth_code_secret(prefix: &str, secret: &str) -> String {
    match prefix {
        "atomv" => format!("oauth-email-verification:{secret}"),
        _ => secret.to_owned(),
    }
}

async fn create_exchange_code_with_prefix(
    pool: &Database,
    entity_id: Uuid,
    expiry_secs: u64,
    client_state: Option<&str>,
    email: Option<&str>,
    prefix: &str,
) -> Result<String, AppError> {
    let (code_id, code_secret, code) = new_secret_token(prefix);
    let code_hash = hash_secret(oauth_code_secret(prefix, &code_secret).as_bytes())?;
    let mut tx = pool.begin().await.map_err(db_err)?;
    if super::repo::lock_active_entity(&mut tx, entity_id)
        .await?
        .is_none()
    {
        return Err(AppError::unauthorized("entity is not active"));
    }
    storage::insert_exchange_code(
        &mut tx,
        code_id,
        entity_id,
        code_hash,
        checked_expiration_from_now("ATOM_AUTH_EXCHANGE_CODE_EXPIRY_SECS", expiry_secs)?,
        client_state,
        email,
    )
    .await
    .map_err(db_err)?;
    tx.commit().await.map_err(db_err)?;
    Ok(code)
}

async fn oidc_client(
    cfg: &Config,
    provider: &OidcProviderConfig,
) -> Result<
    CoreClient<
        openidconnect::EndpointSet,
        openidconnect::EndpointNotSet,
        openidconnect::EndpointNotSet,
        openidconnect::EndpointNotSet,
        openidconnect::EndpointMaybeSet,
        openidconnect::EndpointMaybeSet,
    >,
    AppError,
> {
    let http_client = oidc_http_client()?;
    let metadata = CoreProviderMetadata::discover_async(
        IssuerUrl::new(provider.issuer.clone())
            .map_err(|e| AppError::Internal(anyhow::anyhow!("invalid oidc issuer: {e}")))?,
        &http_client,
    )
    .await
    .map_err(|e| AppError::Internal(anyhow::anyhow!("oidc discovery failed: {e}")))?;
    let client = CoreClient::from_provider_metadata(
        metadata,
        ClientId::new(provider.client_id.clone()),
        Some(ClientSecret::new(provider.client_secret.clone())),
    )
    .set_redirect_uri(
        RedirectUrl::new(format!(
            "{}/auth/oauth/{}/callback",
            cfg.public_base_url.trim_end_matches('/'),
            provider.name
        ))
        .map_err(|e| AppError::Internal(anyhow::anyhow!("invalid oidc redirect url: {e}")))?,
    );
    Ok(client)
}

pub(super) fn oidc_http_client() -> Result<reqwest::Client, AppError> {
    reqwest::ClientBuilder::new()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| AppError::Internal(anyhow::anyhow!("build oidc http client: {e}")))
}

fn oidc_provider<'a>(
    cfg: &'a Config,
    provider_name: &str,
) -> Result<&'a OidcProviderConfig, AppError> {
    cfg.oidc_providers
        .iter()
        .find(|provider| provider.name == provider_name)
        .ok_or_else(|| AppError::not_found("oauth provider not configured"))
}

fn oidc_scopes(provider: &OidcProviderConfig) -> Vec<String> {
    let mut scopes = provider.scopes.clone();
    if !scopes.iter().any(|scope| scope == "openid") {
        scopes.push("openid".into());
    }
    if !scopes.iter().any(|scope| scope == "email") {
        scopes.push("email".into());
    }
    scopes
}

fn redirect_with_code(cfg: &Config, code: &str, return_to: Option<&str>) -> String {
    url_with_params(
        &cfg.oauth_success_redirect,
        &[("code", code), ("return_to", return_to.unwrap_or(""))],
    )
}

fn redirect_with_error(cfg: &Config, error: &str) -> String {
    url_with_params(&cfg.oauth_error_redirect, &[("error", error)])
}

fn redirect_for_oauth_verification(
    cfg: &Config,
    client_state: Option<&str>,
    verification_code: Option<&str>,
) -> String {
    // This is an actionable outcome only after provider authentication. Return
    // no identity information, and let the client bind it to its browser flow.
    let mut params = vec![
        (
            "error",
            "Verify your existing account email before linking social sign-in.",
        ),
        ("error_code", "email_verification_required"),
    ];
    if let Some(state) = client_state {
        params.push(("client_state", state));
    }
    if let Some(code) = verification_code {
        params.push(("verification_code", code));
    }
    url_with_params(&cfg.oauth_error_redirect, &params)
}

fn url_with_params(base: &str, params: &[(&str, &str)]) -> String {
    match Url::parse(base) {
        Ok(mut url) => {
            {
                let mut query = url.query_pairs_mut();
                for (key, value) in params {
                    if !value.is_empty() {
                        query.append_pair(key, value);
                    }
                }
            }
            url.to_string()
        }
        Err(_) => {
            let mut url = base.to_string();
            let mut first = !url.contains('?');
            for (key, value) in params {
                if !value.is_empty() {
                    url.push(if first { '?' } else { '&' });
                    first = false;
                    url.push_str(key);
                    url.push('=');
                    url.push_str(value);
                }
            }
            url
        }
    }
}

fn new_secret_token(prefix: &str) -> (Uuid, String, String) {
    let id = Uuid::new_v4();
    let mut secret_bytes = [0u8; 32];
    OsRng.fill_bytes(&mut secret_bytes);
    let secret = hex::encode(secret_bytes);
    let token = format!("{prefix}_{}_{}", hex::encode(id.as_bytes()), secret);
    (id, secret, token)
}

fn parse_secret_token(token: &str, prefix: &str) -> Option<(Uuid, String)> {
    let rest = token.strip_prefix(&format!("{prefix}_"))?;
    if rest.len() != 32 + 1 + 64 {
        return None;
    }
    let (id_hex, tail) = rest.split_at(32);
    let secret = tail.strip_prefix('_')?;
    let id_bytes = hex::decode(id_hex).ok()?;
    let id: [u8; 16] = id_bytes.try_into().ok()?;
    if hex::decode(secret).ok()?.len() != 32 {
        return None;
    }
    Some((Uuid::from_bytes(id), secret.to_string()))
}

fn normalize_email(email: &str) -> Result<String, AppError> {
    let normalized = normalize_email_lossy(email);
    let Some((local, domain)) = normalized.split_once('@') else {
        return Err(AppError::bad_request("email is required"));
    };
    if local.is_empty() || domain.is_empty() || !domain.contains('.') {
        return Err(AppError::bad_request("invalid email"));
    }
    Ok(normalized)
}

fn normalize_email_lossy(email: &str) -> String {
    email.trim().to_ascii_lowercase()
}

fn normalize_json_object(value: Value) -> Value {
    if value.is_null() {
        serde_json::json!({})
    } else {
        value
    }
}

/// Normalize a alias for *lookup* (login/selector): trim, drop empty, and
/// case-fold so it matches the `lower(alias)` unique index. Lookup does not
/// reject malformed slugs (a non-matching alias simply finds no tenant); strict
/// slug validation happens on the write path via `models::alias::validate_alias`.
fn normalize_alias(alias: Option<&str>) -> Option<String> {
    alias
        .map(str::trim)
        .filter(|alias| !alias.is_empty())
        .map(str::to_ascii_lowercase)
}

fn validate_tenant_selector(
    tenant_id: Option<Uuid>,
    tenant_alias: Option<&str>,
) -> Result<(), AppError> {
    if tenant_id.is_some() && tenant_alias.is_some() {
        return Err(AppError::bad_request(
            "provide either tenant_id or tenant_alias, not both",
        ));
    }
    Ok(())
}

fn normalize_return_to(return_to: Option<String>) -> Result<Option<String>, AppError> {
    let Some(return_to) = return_to.map(|value| value.trim().to_string()) else {
        return Ok(None);
    };
    if return_to.is_empty() {
        return Ok(None);
    }
    if return_to.starts_with('/') && !return_to.starts_with("//") && !return_to.contains("://") {
        return Ok(Some(return_to));
    }
    Err(AppError::bad_request(
        "return_to must be a same-origin path",
    ))
}

pub async fn create_password(
    pool: &Database,
    entity_id: Uuid,
    password: &str,
) -> Result<Uuid, AppError> {
    let mut tx = pool.begin().await.map_err(db_err)?;
    let id = create_password_in_tx(&mut tx, entity_id, password).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(id)
}

/// Set an entity's password: the one it had stops working. The caller owns the
/// commit, so an audited caller can bind the credential write and its domain
/// event into one transaction via [`crate::audit::commit_with_audit`].
pub async fn create_password_in_tx(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    password: &str,
) -> Result<Uuid, AppError> {
    set_password_in_tx(tx, entity_id, password, false).await
}

/// Set an entity's password, as [`create_password_in_tx`]. With `first`, only
/// when it has none: changing a password takes the current one.
pub async fn set_password_in_tx(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    password: &str,
    first: bool,
) -> Result<Uuid, AppError> {
    let Some((kind, _)) = super::repo::lock_active_entity(tx, entity_id).await? else {
        return Err(AppError::not_found(format!(
            "active entity {entity_id} not found"
        )));
    };
    ensure_no_active_config_managed_credential_in_tx(tx, entity_id, CredentialKind::Password)
        .await?;
    validate_password_for_kind(&kind, password)?;
    let active = CredentialStatus::Active;
    let current = storage::active_password_hashes(tx, entity_id, CredentialKind::Password, active)
        .await
        .map_err(db_err)?;
    if first && !current.is_empty() {
        return Err(AppError::conflict(
            "a password is already set: change it with the current password",
        ));
    }
    replace_password_in_tx(tx, entity_id, password).await
}

/// Revoke the entity's passwords and store `password` in their place, under the
/// entity's email, so that signing in with the email finds it.
async fn replace_password_in_tx(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    password: &str,
) -> Result<Uuid, AppError> {
    let identifier: Option<String> = storage::password_identifier(tx, entity_id)
        .await
        .map_err(db_err)?;
    storage::revoke_unmanaged_passwords(
        tx,
        entity_id,
        CredentialKind::Password,
        CredentialStatus::Revoked,
        CredentialStatus::Active,
    )
    .await
    .map_err(db_err)?;
    let hash = hash_secret(password.as_bytes())?;
    let id = Uuid::new_v4();
    storage::insert_changed_password(
        tx,
        id,
        entity_id,
        CredentialKind::Password,
        identifier,
        hash,
    )
    .await
    .map_err(db_err)?;
    Ok(id)
}

pub async fn change_own_password_in_tx(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    current_password: &str,
    new_password: &str,
) -> Result<Uuid, AppError> {
    let Some((kind, _)) = super::repo::lock_active_entity(tx, entity_id).await? else {
        return Err(AppError::not_found(format!(
            "active entity {entity_id} not found"
        )));
    };
    ensure_no_active_config_managed_credential_in_tx(tx, entity_id, CredentialKind::Password)
        .await?;
    validate_password_for_kind(&kind, new_password)?;

    let rows = storage::active_password_hashes(
        tx,
        entity_id,
        CredentialKind::Password,
        CredentialStatus::Active,
    )
    .await
    .map_err(db_err)?;

    let current_matches = rows.iter().any(|row| {
        row.secret_hash
            .as_ref()
            .map(|hash| verify_secret(current_password.as_bytes(), hash))
            .unwrap_or(false)
    });
    if !current_matches {
        return Err(AppError::unauthorized("current password is incorrect"));
    }

    replace_password_in_tx(tx, entity_id, new_password).await
}

/// The caller changes its own password, given the current one. Its other
/// sessions end; the one it changes the password from stays. Wrong current
/// passwords count toward the sign-in throttle, so a held session cannot be used
/// to guess the password.
pub async fn change_own_password(
    state: &AppState,
    auth: &AuthContext,
    current_password: &str,
    new_password: &str,
) -> Result<(), AppError> {
    let pool = state.pool();
    let cfg = &state.config;
    let entity_id = auth.entity_id;
    let attempt = format!("password-change:{entity_id}");
    let (limit, window) = (cfg.login_failure_limit, cfg.login_failure_window_secs);
    ensure_login_not_throttled(pool, &attempt, None, limit, window).await?;

    let mut tx = pool.begin().await.map_err(db_err)?;
    let changed =
        change_own_password_in_tx(&mut tx, entity_id, current_password, new_password).await;
    let credential_id = match changed {
        Ok(id) => id,
        Err(err) => {
            // Ended before the attempt is written: SQLite has one writer.
            if let Err(rollback) = tx.rollback().await {
                tracing::warn!("password change rollback failed: {rollback}");
            }
            if let AppError::Unauthorized(_) = err {
                record_login_attempt(pool, &attempt, None, false).await;
            }
            return Err(err);
        }
    };

    // Enumerated under the entity lock the change took, which signing in takes
    // too, so no session is created meanwhile and left in the cache.
    let ended: Vec<String> = storage::active_session_ids(&mut tx, entity_id)
        .await
        .map_err(db_err)?
        .into_iter()
        .filter(|id| Some(*id) != auth.session_id)
        .map(crate::cache::keys::session)
        .collect();
    let lease = match state.cache.as_deref() {
        Some(cache) => Some(
            cache
                .begin(crate::cache::CacheCategory::Session, &ended)
                .await?,
        ),
        None => None,
    };
    let outcome = async {
        storage::revoke_other_sessions(&mut tx, entity_id, auth.session_id)
            .await
            .map_err(db_err)?;
        let event = audit::AuditEvent {
            actor_entity_id: Some(entity_id),
            tenant_id: auth.tenant_id,
            target_kind: Some("credential"),
            target_id: Some(credential_id),
            event: "credential.create",
            outcome: AuditOutcome::Allow,
            details: serde_json::json!({
                "entity_id": entity_id,
                "kind": "password",
                "self_service": true,
                "sessions_ended": ended.len(),
            }),
        };
        audit::commit_with_audit(pool, tx, cfg.events.enabled(), &event).await
    }
    .await;
    if let (Some(cache), Some(lease)) = (state.cache.as_deref(), lease) {
        cache.end(lease).await;
    }
    outcome?;
    record_login_attempt(pool, &attempt, None, true).await;
    Ok(())
}

fn validate_password_for_kind(kind: &EntityKind, password: &str) -> Result<(), AppError> {
    if kind.is_machine() {
        validate_machine_secret(password)
    } else {
        validate_password_strength(password)
    }
}

fn validate_machine_secret(secret: &str) -> Result<(), AppError> {
    if secret.chars().all(char::is_whitespace) {
        return Err(AppError::bad_request("password cannot be blank"));
    }
    Ok(())
}

pub async fn create_shared_key(
    pool: &Database,
    signing_keys: &SigningKeyConfig,
    entity_id: Uuid,
    req: CreateSharedKey,
) -> Result<SharedKeyResponse, AppError> {
    let mut tx = pool.begin().await.map_err(db_err)?;
    let response = create_shared_key_in_tx(&mut tx, signing_keys, entity_id, req).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(response)
}

/// See [`create_password_in_tx`] — the caller owns the commit so the credential
/// write and its domain event land atomically.
pub async fn create_shared_key_in_tx(
    tx: &mut DbTransaction<'_>,
    signing_keys: &SigningKeyConfig,
    entity_id: Uuid,
    req: CreateSharedKey,
) -> Result<SharedKeyResponse, AppError> {
    let cred_id = Uuid::new_v4();
    let Some((kind, _)) = super::repo::lock_active_entity(tx, entity_id).await? else {
        return Err(AppError::not_found(format!(
            "active entity {entity_id} not found"
        )));
    };
    ensure_no_active_config_managed_credential_in_tx(tx, entity_id, CredentialKind::SharedKey)
        .await?;
    if req
        .expires_at
        .is_some_and(|expires_at| expires_at <= Utc::now())
    {
        return Err(AppError::bad_request(
            "shared key expiration must be in the future",
        ));
    }
    if !CredentialKind::SharedKey.allowed_for(&kind) {
        return Err(AppError::bad_request(
            "shared keys cannot be created for human entities",
        ));
    }

    let key = match req.key {
        Some(key) => {
            validate_machine_secret(&key)?;
            key
        }
        None => make_shared_key(cred_id),
    };
    let hash = hash_secret(key.as_bytes())?;
    // The recoverable copy is envelope-encrypted; the plaintext never touches the DB.
    let sealed = encrypt_recoverable_secret(signing_keys, cred_id, key.as_bytes())?;
    let lookup_hash = shared_key_lookup_hash(signing_keys, key.as_bytes())?;
    let metadata = serde_json::json!({ "description": req.description });

    storage::insert_shared_key(
        tx,
        storage::InsertSharedKey {
            cred_id,
            entity_id,
            kind: CredentialKind::SharedKey,
            hash,
            ciphertext: sealed.ciphertext,
            nonce: sealed.nonce,
            key_encryption_key_id: &signing_keys.key_encryption_key_id,
            encryption_algorithm: crypto::AEAD_ALG,
            lookup_hash,
            expires_at: req.expires_at,
            metadata,
        },
    )
    .await
    .map_err(db_err)?;

    Ok(SharedKeyResponse {
        credential_id: cred_id,
        key,
        expires_at: req.expires_at,
    })
}

/// Config ownership of password/shared-key credentials is an aggregate
/// invariant: once one active row of a kind is config-managed, the API must
/// not add a competing row or replace the configured secret. Callers must
/// hold the entity lock first, which serializes the no-row case with bootstrap.
async fn ensure_no_active_config_managed_credential_in_tx(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    kind: CredentialKind,
) -> Result<(), AppError> {
    let label = match kind {
        CredentialKind::Password => "password",
        CredentialKind::SharedKey => "shared_key",
        CredentialKind::AccessToken | CredentialKind::Certificate => {
            return Err(AppError::Internal(anyhow::anyhow!(
                "config-managed singleton guard called for non-singleton credential kind"
            )))
        }
    };
    let managed_id: Option<Uuid> = storage::lock_managed_credential(tx, entity_id, kind)
        .await
        .map_err(db_err)?;
    if managed_id.is_some() {
        return Err(AppError::conflict(format!(
            "{label} credential is managed by the bootstrap config file and cannot be modified via the API"
        )));
    }
    Ok(())
}

pub async fn reveal_shared_key(
    pool: &Database,
    signing_keys: &SigningKeyConfig,
    entity_id: Uuid,
    credential_id: Uuid,
) -> Result<SharedKeyResponse, AppError> {
    // Reveal exposes the plaintext key. Config-managed rows must never leak
    // that material, so ownership is checked in the same locking statement
    // that reads the ciphertext. `FOR SHARE OF c` waits for a concurrent
    // bootstrap ownership stamp and makes Postgres re-check `managed_by` on
    // the winning row version; a separate precheck would have an MVCC race.
    // Return not_found so this path does not acknowledge that a protected
    // credential exists.
    let row = storage::reveal_shared_key(pool, credential_id, entity_id, CredentialKind::SharedKey)
        .await
        .map_err(|e| match e {
            sqlx::Error::RowNotFound => AppError::not_found("shared key not found"),
            other => AppError::Database(other),
        })?;

    let status: CredentialStatus = row.status;
    if status != CredentialStatus::Active {
        return Err(AppError::unauthorized("shared key revoked"));
    }
    let expires_at: Option<DateTime<Utc>> = row.expires_at;
    if expires_at.is_some_and(|expires_at| expires_at < Utc::now()) {
        return Err(AppError::unauthorized("shared key expired"));
    }

    let entity_status: EntityStatus = row.entity_status;
    if entity_status != EntityStatus::Active {
        return Err(AppError::unauthorized("entity is not active"));
    }
    if let Some(tenant_status) = row.tenant_status {
        if tenant_status != crate::models::enums::TenantStatus::Active {
            return Err(AppError::unauthorized("tenant is not active"));
        }
    }

    let secret_hash: Option<String> = row.secret_hash;
    let secret_hash = secret_hash.ok_or_else(lost_shared_key_error)?;
    let ciphertext: Option<Vec<u8>> = row.secret_ciphertext;
    let nonce: Option<Vec<u8>> = row.secret_nonce;
    let (Some(ciphertext), Some(nonce)) = (ciphertext, nonce) else {
        return Err(lost_shared_key_error());
    };

    let kek = signing_keys
        .key_encryption_key
        .as_ref()
        .ok_or_else(lost_shared_key_error)?;
    let key_bytes = crypto::decrypt(kek.expose(), credential_id.as_bytes(), &ciphertext, &nonce)
        .map_err(|_| lost_shared_key_error())?;
    let key = String::from_utf8(key_bytes).map_err(|_| lost_shared_key_error())?;

    if !verify_secret(key.as_bytes(), &secret_hash) {
        return Err(lost_shared_key_error());
    }

    Ok(SharedKeyResponse {
        credential_id,
        key,
        expires_at,
    })
}

/// Envelope-encrypt a recoverable credential secret, binding the ciphertext to the
/// credential id. Requires the deployment KEK; refuses to fall back to plaintext.
fn encrypt_recoverable_secret(
    signing_keys: &SigningKeyConfig,
    credential_id: Uuid,
    plaintext: &[u8],
) -> Result<crypto::Sealed, AppError> {
    let kek = signing_keys.key_encryption_key.as_ref().ok_or_else(|| {
        AppError::bad_request(
            "ATOM_KEY_ENCRYPTION_KEY must be set to create retrievable shared keys",
        )
    })?;
    crypto::encrypt(kek.expose(), credential_id.as_bytes(), plaintext)
}

fn shared_key_lookup_hash(
    signing_keys: &SigningKeyConfig,
    plaintext: &[u8],
) -> Result<Vec<u8>, AppError> {
    let kek = signing_keys.key_encryption_key.as_ref().ok_or_else(|| {
        AppError::bad_request(
            "ATOM_KEY_ENCRYPTION_KEY must be set to authenticate retrievable shared keys",
        )
    })?;
    Ok(crypto::hmac_sha256(kek.expose(), plaintext))
}

fn lost_shared_key_error() -> AppError {
    AppError::conflict(
        "could not retrieve the shared key; the stored key is lost, please set a new shared key",
    )
}

fn make_shared_key(cred_id: Uuid) -> String {
    let mut secret_bytes = [0u8; 32];
    OsRng.fill_bytes(&mut secret_bytes);
    format!(
        "atom_shared_{}_{}",
        hex::encode(cred_id.as_bytes()),
        hex::encode(secret_bytes)
    )
}

/// Authorize and update an entity through the single service-layer entry point.
///
/// A real session may use the narrowly defined global-human self-profile path.
/// Every other request, including access-token authentication and all
/// administrative fields, must satisfy the normal ceiling-aware source gate.
/// Moving the entity additionally requires authority in the destination tenant.
pub async fn update_entity_authorized(
    state: &AppState,
    auth: &AuthContext,
    id: Uuid,
    req: UpdateEntity,
    event: &str,
    audit_details: Value,
) -> Result<Entity, AppError> {
    let (pool, cache) = (state.pool(), state.cache.as_deref());
    let events_enabled = state.config.events.enabled();
    let req = match super::self_profile::try_update(
        pool,
        cache,
        events_enabled,
        auth,
        id,
        req,
        audit_details.clone(),
    )
    .await?
    {
        super::self_profile::SelfProfileUpdate::Updated(entity) => return Ok(entity),
        super::self_profile::SelfProfileUpdate::NotApplicable(req) => req,
    };

    let existing = super::repo::get_entity(pool, id).await?;
    require_any_capability(
        pool,
        auth,
        &[
            ("manage", AuthScope::Object(id)),
            ("manage", scope_for_tenant(existing.tenant_id)),
            ("write", scope_for_tenant(existing.tenant_id)),
        ],
    )
    .await?;

    if let Some(destination_tenant_id) = req
        .tenant_id
        .filter(|destination| Some(*destination) != existing.tenant_id)
    {
        let destination_scope = AuthScope::Tenant(destination_tenant_id);
        require_any_capability(
            pool,
            auth,
            &[("manage", destination_scope), ("write", destination_scope)],
        )
        .await?;
    }

    let mutate = || {
        super::repo::update_entity_with_expected_tenant_and_audit(
            pool,
            events_enabled,
            auth.entity_id,
            id,
            existing.tenant_id,
            req,
            (event, audit_details),
        )
    };
    let Some(cache) = cache else {
        return mutate().await;
    };

    // Entity kind, tenant, and active status all affect authorization and
    // authentication. Keep the entity's status behind one barrier for the
    // complete transaction.
    let entity_status_keys = [crate::cache::keys::entity_status(id)];
    let groups = [(
        crate::cache::CacheCategory::EntityStatus,
        entity_status_keys.as_slice(),
    )];
    let leases = crate::cache::invalidate::begin_all(cache, &groups).await?;
    let result = mutate().await;
    crate::cache::invalidate::end_all(cache, leases).await;
    result
}

/// Soft-deletes an entity with a cache barrier spanning the whole
/// transaction. The one entry point for entity deletion on every caller
/// (REST and GraphQL alike), so no caller can under-invalidate.
///
/// `entity_status` invalidation alone is *not* sufficient: this also revokes
/// the entity's sessions and access-token credentials, which
/// [`super::repo::restore_entity`] deliberately never reinstates. Without their own
/// invalidation, a stale cached session or credential becomes a full hit
/// again the moment a later restore repopulates `entity_status` as active —
/// despite staying revoked in Postgres. See
/// [`super::repo::lock_entity_and_collect_revocation_ids_in_tx`] for why the
/// ids are enumerated inside the same locked transaction.
pub async fn delete_entity(
    pool: &Database,
    cache: Option<&crate::cache::CacheClient>,
    events_enabled: bool,
    id: Uuid,
    deleted_by: Option<Uuid>,
) -> Result<(), AppError> {
    delete_entity_with_expected_tenant(pool, cache, events_enabled, id, deleted_by, None).await
}

/// Ceiling-aware, authorized entity deletion. Like updates, deleting oneself
/// carries no implicit authority: the caller must hold the normal object or
/// tenant manage grant.
pub async fn delete_entity_authorized(
    state: &AppState,
    auth: &AuthContext,
    id: Uuid,
) -> Result<(), AppError> {
    let (pool, cache) = (state.pool(), state.cache.as_deref());
    let events_enabled = state.config.events.enabled();
    let existing = super::repo::get_entity(pool, id).await?;
    require_any_capability(
        pool,
        auth,
        &[
            ("manage", AuthScope::Object(id)),
            ("manage", scope_for_tenant(existing.tenant_id)),
        ],
    )
    .await?;
    delete_entity_with_expected_tenant(
        pool,
        cache,
        events_enabled,
        id,
        Some(auth.entity_id),
        Some(existing.tenant_id),
    )
    .await
}

async fn delete_entity_with_expected_tenant(
    pool: &Database,
    cache: Option<&crate::cache::CacheClient>,
    events_enabled: bool,
    id: Uuid,
    deleted_by: Option<Uuid>,
    expected_tenant_id: Option<Option<Uuid>>,
) -> Result<(), AppError> {
    super::repo::ensure_not_config_managed_entity(pool, id).await?;
    let Some(cache) = cache else {
        return match expected_tenant_id {
            Some(expected_tenant_id) => {
                super::repo::delete_entity_with_expected_tenant_and_audit(
                    pool,
                    events_enabled,
                    deleted_by,
                    id,
                    deleted_by,
                    expected_tenant_id,
                )
                .await
            }
            None => {
                super::repo::delete_entity_with_audit(
                    pool,
                    events_enabled,
                    deleted_by,
                    id,
                    deleted_by,
                )
                .await
            }
        };
    };

    let mut tx = pool.begin().await.map_err(db_err)?;
    // Lock and enumerate *before* establishing the barrier: the entity is
    // still fully active at this point, so a concurrent cache read has
    // nothing dirty to react to yet. Only once the barrier below is up does
    // a concurrent read stop trusting the (about-to-be-stale) cache entries
    // and fall through to Postgres — flipping status first would leave a
    // window where a concurrent request keeps taking full cache hits on the
    // pre-delete entity/session/credential entries and runs past the point
    // this delete commits.
    let (session_ids, credential_ids) = match expected_tenant_id {
        Some(expected_tenant_id) => {
            super::repo::lock_entity_and_collect_revocation_ids_for_tenant_in_tx(
                &mut tx,
                id,
                expected_tenant_id,
            )
            .await?
        }
        None => super::repo::lock_entity_and_collect_revocation_ids_in_tx(&mut tx, id).await?,
    };
    let session_keys: Vec<String> = session_ids
        .iter()
        .copied()
        .map(crate::cache::keys::session)
        .collect();
    let credential_keys: Vec<String> = credential_ids
        .iter()
        .copied()
        .map(crate::cache::keys::credential)
        .collect();
    let entity_status_keys = [crate::cache::keys::entity_status(id)];
    let groups: [(crate::cache::CacheCategory, &[String]); 3] = [
        (
            crate::cache::CacheCategory::EntityStatus,
            &entity_status_keys,
        ),
        (crate::cache::CacheCategory::Session, &session_keys),
        (crate::cache::CacheCategory::Credential, &credential_keys),
    ];
    let leases = crate::cache::invalidate::begin_all(cache, &groups).await?;
    let outcome = super::repo::deactivate_and_finish_entity_deletion_in_tx(
        &mut tx,
        events_enabled,
        deleted_by,
        deleted_by,
        id,
    )
    .await;
    match outcome {
        Ok((tenant_id, details)) => {
            crate::audit::commit_observed_with_cache_and_audit(
                pool,
                tx,
                cache,
                leases,
                (),
                crate::audit::AuditEvent {
                    actor_entity_id: deleted_by,
                    tenant_id,
                    target_kind: Some("entity"),
                    target_id: Some(id),
                    event: "entity.delete",
                    outcome: crate::models::enums::AuditOutcome::Allow,
                    details,
                },
            )
            .await
        }
        Err(err) => {
            crate::cache::invalidate::end_all(cache, leases).await;
            Err(err)
        }
    }
}

pub async fn revoke_credential(
    pool: &Database,
    entity_id: Uuid,
    cred_id: Uuid,
) -> Result<(), AppError> {
    let mut tx = pool.begin().await.map_err(db_err)?;
    revoke_credential_in_tx(&mut tx, entity_id, cred_id, false).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(())
}

/// See [`create_password_in_tx`] — the caller owns the commit so the revocation
/// and its domain event land atomically.
///
/// Config-managed credentials (`managed_by='config'`) are visible via the
/// list APIs so the UI can flag them read-only; this mutation refuses with
/// 409 conflict so rotation stays in the YAML.
///
/// With `keep_password`, a password is refused: a caller removes its own only by
/// changing it, with the current one.
pub async fn revoke_credential_in_tx(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    cred_id: Uuid,
    keep_password: bool,
) -> Result<(), AppError> {
    let row: Option<(String, Option<String>)> =
        storage::lock_credential_owner(tx, cred_id, entity_id)
            .await
            .map_err(db_err)?;
    let (kind, managed_by) = match row {
        Some(row) => row,
        None => return Err(AppError::not_found("credential not found")),
    };
    if managed_by.as_deref() == Some("config") {
        return Err(AppError::conflict(
            "credential is managed by the bootstrap config file and cannot be revoked via the API",
        ));
    }
    if kind == "certificate" {
        return Err(AppError::bad_request(
            "use the exact certificate revocation API for certificate credentials",
        ));
    }
    if keep_password && kind == "password" {
        return Err(AppError::conflict(
            "a password is changed with the current one, not revoked",
        ));
    }
    // Overwrite any prior revocation provenance (e.g. a `tenant_deleted` marker
    // from a tenant soft delete) with this explicit revocation, so a later tenant
    // restore — which only reactivates credentials still marked `tenant_deleted` —
    // cannot resurrect a credential an admin has deliberately revoked.
    let result = storage::revoke_credential(tx, cred_id, entity_id)
        .await
        .map_err(db_err)?;
    if result == 0 {
        return Err(AppError::not_found("credential not found"));
    }
    Ok(())
}

pub async fn list_credentials(
    pool: &Database,
    entity_id: Uuid,
) -> Result<Vec<CredentialSummary>, AppError> {
    // Config-managed credentials are surfaced with `managed_by='config'` so
    // the UI can flag them read-only. The metadata below carries no secret
    // material. Mutation endpoints (revoke/reveal/replace) still refuse to
    // touch them, and `reveal_shared_key` in particular refuses to read the
    // plaintext key out of a config-managed row.
    let rows = storage::credentials(pool, entity_id)
        .await
        .map_err(db_err)?;

    Ok(rows)
}

#[derive(serde::Serialize, sqlx::FromRow)]
pub struct CredentialSummary {
    pub id: Uuid,
    pub kind: CredentialKind,
    pub identifier: Option<String>,
    pub status: CredentialStatus,
    pub expires_at: Option<chrono::DateTime<Utc>>,
    pub created_at: chrono::DateTime<Utc>,
    pub managed_by: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oauth_verification_redirect_has_only_fixed_reason_and_browser_binding() {
        let mut cfg = Config::for_tests();
        cfg.oauth_error_redirect = "https://builder.example.test/auth/callback".into();
        let url = Url::parse(&redirect_for_oauth_verification(
            &cfg,
            Some("browser&state"),
            Some("atomv_opaque-code"),
        ))
        .expect("redirect URL");
        assert_eq!(url.host_str(), Some("builder.example.test"));
        assert_eq!(url.path(), "/auth/callback");
        let params = url
            .query_pairs()
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(params.len(), 4);
        assert_eq!(params["verification_code"], "atomv_opaque-code");
        assert!(!params.contains_key("email"));
        assert!(!params.contains_key("entity_id"));
        assert_eq!(params["error_code"], "email_verification_required");
        assert_eq!(params["client_state"], "browser&state");
        assert_eq!(
            params["error"],
            "Verify your existing account email before linking social sign-in."
        );
    }

    #[test]
    fn oauth_verification_redirect_supports_clients_without_browser_binding() {
        let cfg = Config::for_tests();
        let url =
            Url::parse(&redirect_for_oauth_verification(&cfg, None, None)).expect("redirect URL");
        let params = url
            .query_pairs()
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(params.len(), 2);
        assert_eq!(params["error_code"], "email_verification_required");
        assert!(!params.contains_key("client_state"));
    }

    #[tokio::test]
    #[ignore]
    async fn oidc_auto_link_requires_a_previously_verified_email() {
        let pool = atom_app::testing::database().await;

        let entity_id = Uuid::new_v4();
        let email = format!("oidc-unverified-{entity_id}@example.test");
        crate::test_db::query(
            "INSERT INTO entities (id, kind, name, status, attributes)
             VALUES ($1, 'human', $2, 'active', '{}')",
            r#"INSERT INTO entities (id, kind, name, status, attributes)
             VALUES ($1, 'human', $2, 'active', '{}')"#,
        )
        .bind(entity_id)
        .bind(format!("oidc-unverified-{entity_id}"))
        .execute(&pool)
        .await
        .expect("insert entity");
        crate::test_db::query(
            "INSERT INTO entity_emails (id, entity_id, email) VALUES ($1, $2, $3)",
            r#"INSERT INTO entity_emails (id, entity_id, email) VALUES ($1, $2, $3)"#,
        )
        .bind(Uuid::new_v4())
        .bind(entity_id)
        .bind(&email)
        .execute(&pool)
        .await
        .expect("insert unverified email");

        let result = upsert_oauth_identity(
            &pool,
            "test-provider",
            &format!("subject-{entity_id}"),
            &email,
            None,
            serde_json::json!({}),
        )
        .await;
        assert_eq!(
            result.expect("verification outcome"),
            OAuthIdentityOutcome::EmailVerificationRequired(entity_id)
        );
        let links: i64 = crate::test_db::query_scalar(
            "SELECT COUNT(*) FROM oauth_identities WHERE entity_id = $1",
            r#"SELECT COUNT(*) FROM oauth_identities WHERE entity_id = $1"#,
        )
        .bind(entity_id)
        .fetch_one(&pool)
        .await
        .expect("count rejected links");
        assert_eq!(links, 0);
        let verified: bool = crate::test_db::query_scalar(
            "SELECT verified_at IS NOT NULL FROM entity_emails WHERE entity_id = $1",
            "SELECT verified_at IS NOT NULL FROM entity_emails WHERE entity_id = $1",
        )
        .bind(entity_id)
        .fetch_one(&pool)
        .await
        .expect("pending email remains unverified");
        assert!(!verified);
        let codes: i64 = crate::test_db::query_scalar(
            "SELECT COUNT(*) FROM auth_exchange_codes WHERE entity_id = $1",
            "SELECT COUNT(*) FROM auth_exchange_codes WHERE entity_id = $1",
        )
        .bind(entity_id)
        .fetch_one(&pool)
        .await
        .expect("count exchange codes");
        assert_eq!(codes, 0);

        let cfg = Config::for_tests();
        let (kid, public_key_pem, private_key_pem) = crate::keys::generate_key_pair().expect("key");
        let key = LoadedKey {
            kid,
            public_key_pem,
            private_key_pem,
            x_b64: String::new(),
            y_b64: String::new(),
        };
        let recovery = create_exchange_code_with_prefix(
            &pool,
            entity_id,
            600,
            Some("browser"),
            Some(&email),
            "atomv",
        )
        .await
        .expect("recovery code");
        assert!(oauth_verification(&pool, &recovery, None).await.is_err());
        assert!(oauth_verification(&pool, &recovery, Some("other-browser"))
            .await
            .is_err());
        assert!(
            oauth_exchange(&pool, &cfg, &key, &recovery, Some("browser"))
                .await
                .is_err()
        );
        let disguised_login = recovery.replacen("atomv_", "atomx_", 1);
        assert!(
            oauth_exchange(&pool, &cfg, &key, &disguised_login, Some("browser"))
                .await
                .is_err()
        );
        let response = oauth_verification(&pool, &recovery, Some("browser"))
            .await
            .expect("bound recovery");
        assert_eq!(response.entity_id, entity_id);
        assert_eq!(response.email, email);
        let response = serde_json::to_value(response).expect("recovery JSON");
        assert_eq!(response.as_object().expect("object").len(), 2);
        assert!(response.get("token").is_none());
        assert!(response.get("session_id").is_none());
        assert!(oauth_verification(&pool, &recovery, Some("browser"))
            .await
            .is_err());
        let sessions: i64 = crate::test_db::query_scalar(
            "SELECT COUNT(*) FROM sessions WHERE entity_id = $1",
            "SELECT COUNT(*) FROM sessions WHERE entity_id = $1",
        )
        .bind(entity_id)
        .fetch_one(&pool)
        .await
        .expect("no recovery session");
        assert_eq!(sessions, 0);
        let verified: bool = crate::test_db::query_scalar(
            "SELECT verified_at IS NOT NULL FROM entity_emails WHERE entity_id = $1",
            "SELECT verified_at IS NOT NULL FROM entity_emails WHERE entity_id = $1",
        )
        .bind(entity_id)
        .fetch_one(&pool)
        .await
        .expect("recovery does not verify email");
        assert!(!verified);

        let expiring = create_exchange_code_with_prefix(
            &pool,
            entity_id,
            600,
            Some("browser"),
            Some(&email),
            "atomv",
        )
        .await
        .expect("expiring recovery");
        let (id, _) = parse_secret_token(&expiring, "atomv").expect("format");
        crate::test_db::query(
            "UPDATE auth_exchange_codes SET expires_at = $2 WHERE id = $1",
            "UPDATE auth_exchange_codes SET expires_at = $2 WHERE id = $1",
        )
        .bind(id)
        .bind(Utc::now() - Duration::seconds(1))
        .execute(&pool)
        .await
        .expect("expire");
        assert!(oauth_verification(&pool, &expiring, Some("browser"))
            .await
            .is_err());
        let raced = create_exchange_code_with_prefix(
            &pool,
            entity_id,
            600,
            Some("browser"),
            Some(&email),
            "atomv",
        )
        .await
        .expect("raced recovery");
        let (first, second) = tokio::join!(
            oauth_verification(&pool, &raced, Some("browser")),
            oauth_verification(&pool, &raced, Some("browser")),
        );
        assert_ne!(first.is_ok(), second.is_ok());

        crate::test_db::query(
            "UPDATE entity_emails SET verified_at = now() WHERE entity_id = $1",
            r#"UPDATE entity_emails SET verified_at = now() WHERE entity_id = $1"#,
        )
        .bind(entity_id)
        .execute(&pool)
        .await
        .expect("verify email");
        let linked = upsert_oauth_identity(
            &pool,
            "test-provider",
            &format!("subject-{entity_id}"),
            &email,
            None,
            serde_json::json!({}),
        )
        .await
        .expect("verified address may link");
        assert_eq!(linked, OAuthIdentityOutcome::Linked(entity_id));
    }
    #[tokio::test]
    #[ignore]
    async fn oauth_exchange_is_browser_bound_single_use_and_returns_verified_email() {
        let pool = atom_app::testing::database().await;
        let cfg = Config::for_tests();
        let email = format!("social-{}@example.test", Uuid::new_v4());
        let OAuthIdentityOutcome::Linked(entity) = upsert_oauth_identity(
            &pool,
            "test",
            &Uuid::new_v4().to_string(),
            &email,
            None,
            serde_json::json!({"picture": "https://avatars.githubusercontent.com/u/42?v=4"}),
        )
        .await
        .expect("identity") else {
            panic!("a new verified provider identity must not require local verification");
        };
        let verified: bool = crate::test_db::query_scalar(
            "SELECT verified_at IS NOT NULL FROM entity_emails WHERE entity_id = $1",
            "SELECT verified_at IS NOT NULL FROM entity_emails WHERE entity_id = $1",
        )
        .bind(entity)
        .fetch_one(&pool)
        .await
        .expect("new provider email is verified");
        assert!(verified);
        let code = create_exchange_code(&pool, entity, 600, Some("browser"), Some(&email))
            .await
            .expect("exchange code");
        let (kid, public_key_pem, private_key_pem) = crate::keys::generate_key_pair().expect("key");
        let key = LoadedKey {
            kid,
            public_key_pem,
            private_key_pem,
            x_b64: String::new(),
            y_b64: String::new(),
        };
        assert!(oauth_exchange(&pool, &cfg, &key, &code, None)
            .await
            .is_err());
        assert!(
            oauth_exchange(&pool, &cfg, &key, &code, Some("other-browser"))
                .await
                .is_err()
        );
        let disguised_recovery = code.replacen("atomx_", "atomv_", 1);
        assert!(
            oauth_verification(&pool, &disguised_recovery, Some("browser"))
                .await
                .is_err()
        );
        let response = oauth_exchange(&pool, &cfg, &key, &code, Some("browser"))
            .await
            .expect("bound exchange");
        assert_eq!(response.email.as_deref(), Some(email.as_str()));
        assert_eq!(
            response.picture.as_deref(),
            Some("https://avatars.githubusercontent.com/u/42?v=4")
        );
        assert_eq!(response.login.entity_id, entity);
        assert_eq!(response.login.email_verified, Some(true));
        assert!(!response.login.token.is_empty());
        assert!(oauth_exchange(&pool, &cfg, &key, &code, Some("browser"))
            .await
            .is_err());
        let old_client_code = create_exchange_code(&pool, entity, 600, None, None)
            .await
            .expect("legacy code");
        assert!(oauth_exchange(&pool, &cfg, &key, &old_client_code, None)
            .await
            .is_ok());
        let expired = create_exchange_code(&pool, entity, 600, Some("browser"), Some(&email))
            .await
            .expect("expiring code");
        let (id, _) = parse_secret_token(&expired, "atomx").expect("code format");
        crate::test_db::query(
            "UPDATE auth_exchange_codes SET expires_at = $2 WHERE id = $1",
            "UPDATE auth_exchange_codes SET expires_at = $2 WHERE id = $1",
        )
        .bind(id)
        .bind(Utc::now() - Duration::seconds(1))
        .execute(&pool)
        .await
        .expect("expire");
        assert!(oauth_exchange(&pool, &cfg, &key, &expired, Some("browser"))
            .await
            .is_err());
    }

    #[tokio::test]
    #[ignore]
    async fn apple_authorization_requests_the_name_scope_with_form_post() {
        use axum::{routing::get, Json, Router};
        let pool = atom_app::testing::database().await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("listen");
        let issuer = format!("http://{}", listener.local_addr().expect("address"));
        let discovery_issuer = issuer.clone();
        let app = Router::new()
            .route(
                "/.well-known/openid-configuration",
                get(move || {
                    let issuer = discovery_issuer.clone();
                    async move {
                        Json(serde_json::json!({
                            "issuer": issuer,
                            "authorization_endpoint": format!("{issuer}/authorize"),
                            "token_endpoint": format!("{issuer}/token"),
                            "jwks_uri": format!("{issuer}/keys"),
                            "response_types_supported": ["code"],
                            "subject_types_supported": ["public"],
                            "id_token_signing_alg_values_supported": ["RS256"]
                        }))
                    }
                }),
            )
            .route(
                "/keys",
                get(|| async {
                    Json(
                        serde_json::from_str::<Value>(include_str!("testdata/oidc-test-jwks.json"))
                            .expect("JWKS"),
                    )
                }),
            );
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("server");
        });
        let mut cfg = Config::for_tests();
        cfg.oidc_providers.push(OidcProviderConfig {
            name: "apple".into(),
            issuer,
            client_id: "client".into(),
            client_secret: "secret".into(),
            scopes: crate::config::APPLE_SCOPES.map(String::from).to_vec(),
        });
        let url = oauth_start(&pool, &cfg, "apple", None, None)
            .await
            .expect("start");
        server.abort();
        let url = Url::parse(&url).expect("URL");
        let param = |key: &str| {
            url.query_pairs()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.into_owned())
        };
        let scopes = param("scope").expect("scope");
        assert!(scopes.split(' ').any(|scope| scope == "name"), "{scopes}");
        assert_eq!(param("response_mode").as_deref(), Some("form_post"));
    }

    #[tokio::test]
    #[ignore]
    async fn github_state_is_provider_bound_and_single_use() {
        let pool = atom_app::testing::database().await;
        let mut cfg = Config::for_tests();
        cfg.oidc_providers.push(OidcProviderConfig {
            name: "github".into(),
            issuer: "https://github.com".into(),
            client_id: "client".into(),
            client_secret: "secret".into(),
            scopes: vec![],
        });
        let url = oauth_start(
            &pool,
            &cfg,
            "github",
            Some("/dashboard".into()),
            Some("browser".into()),
        )
        .await
        .expect("start");
        let url = Url::parse(&url).expect("URL");
        let state = url
            .query_pairs()
            .find(|(key, _)| key == "state")
            .expect("state")
            .1
            .into_owned();
        assert!(consume_oauth_state(&pool, "google", &state).await.is_err());
        let consumed = consume_oauth_state(&pool, "github", &state)
            .await
            .expect("consume");
        assert_eq!(consumed.client_state.as_deref(), Some("browser"));
        assert_eq!(consumed.return_to.as_deref(), Some("/dashboard"));
        assert!(consume_oauth_state(&pool, "github", &state).await.is_err());
    }
    #[tokio::test]
    async fn google_and_apple_oidc_verify_tokens_and_use_correct_token_authentication() {
        use axum::{
            extract::Form,
            http::HeaderMap,
            routing::{get, post},
            Json, Router,
        };
        use std::collections::HashMap;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("listen");
        let issuer = format!("http://{}", listener.local_addr().expect("address"));
        let discovery_issuer = issuer.clone();
        let token_issuer = issuer.clone();
        let app = Router::new()
            .route("/.well-known/openid-configuration", get(move || {
                let issuer = discovery_issuer.clone();
                async move { Json(serde_json::json!({
                    "issuer":issuer, "authorization_endpoint":format!("{issuer}/authorize"),
                    "token_endpoint":format!("{issuer}/token"), "jwks_uri":format!("{issuer}/keys"),
                    "response_types_supported":["code"], "subject_types_supported":["public"],
                    "id_token_signing_alg_values_supported":["RS256"],
                    "token_endpoint_auth_methods_supported":["client_secret_basic","client_secret_post"]
                })) }
            }))
            .route("/keys", get(|| async { Json(serde_json::from_str::<Value>(include_str!("testdata/oidc-test-jwks.json")).expect("JWKS")) }))
            .route("/token", post(move |headers: HeaderMap, Form(body): Form<HashMap<String, String>>| {
                let issuer = token_issuer.clone();
                async move {
                    let code = body.get("code").expect("code");
                    let apple = code.starts_with("apple");
                    if apple {
                        assert_eq!(body.get("client_secret").map(String::as_str), Some("client-secret"));
                        assert!(!body.contains_key("code_verifier"));
                    } else {
                        assert!(headers.contains_key("authorization"));
                        assert_eq!(body.get("code_verifier").map(String::as_str), Some("verifier"));
                    }
                    let now = Utc::now().timestamp();
                    let claims = serde_json::json!({
                        "iss":issuer, "sub":"stable-subject",
                        "aud":if code.contains("audience") {"other-client"} else {"client"},
                        "iat":now, "exp":if code.contains("expired") {now-3600} else {now+600},
                        "nonce":if code.contains("nonce") {"wrong-nonce"} else {"nonce"},
                        "email":"verified@example.test",
                        "picture":"https://lh3.googleusercontent.com/a/photo",
                        "name":"Ada Lovelace",
                        "email_verified":if code.contains("unverified") {Value::Bool(false)} else if apple {Value::String("true".into())} else {Value::Bool(true)}
                    });
                    let mut header = jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256);
                    header.kid = Some("test-only".into());
                    let key = jsonwebtoken::EncodingKey::from_rsa_pem(include_bytes!("testdata/oidc-test-key.pem")).expect("test key");
                    let mut id_token = jsonwebtoken::encode(&header, &claims, &key).expect("ID token");
                    if code.contains("signature") {
                        let start = id_token.rfind('.').expect("signature separator") + 1;
                        let replacement = if &id_token[start..start + 1] == "A" { "B" } else { "A" };
                        id_token.replace_range(start..start + 1, replacement);
                    }
                    Json(serde_json::json!({"access_token":"provider-token", "token_type":"bearer", "id_token":id_token}))
                }
            }));
        let app = app.clone().merge(Router::new().nest("/auth", app));
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("server");
        });
        let cfg = Config::for_tests();
        let state = OAuthStateRow {
            client_state: None,
            pkce_verifier: "verifier".into(),
            nonce: "nonce".into(),
            return_to: None,
        };
        for name in ["google", "apple"] {
            let provider = OidcProviderConfig {
                name: name.into(),
                issuer: issuer.clone(),
                client_id: "client".into(),
                client_secret: "client-secret".into(),
                scopes: vec!["openid".into(), "email".into()],
            };
            let apple_user = (name == "apple")
                .then_some(r#"{"name":{"firstName":"Ada","lastName":"Lovelace"}}"#);
            let identity =
                oidc_identity(&cfg, &provider, format!("{name}-valid"), &state, apple_user)
                    .await
                    .expect("valid OIDC identity");
            assert_eq!(
                identity,
                ProviderIdentity {
                    subject: "stable-subject".into(),
                    email: "verified@example.test".into(),
                    // Apple's ID token is read without its picture.
                    picture: (name == "google")
                        .then(|| "https://lh3.googleusercontent.com/a/photo".into()),
                    name: Some("Ada Lovelace".into()),
                }
            );
            for invalid in ["nonce", "audience", "expired", "unverified", "signature"] {
                assert!(
                    oidc_identity(&cfg, &provider, format!("{name}-{invalid}"), &state, None)
                        .await
                        .is_err(),
                    "{name}: {invalid}"
                );
            }
        }
        server.abort();
    }

    #[test]
    fn oidc_display_name_prefers_name_then_given_and_family() {
        let some = |v: &str| Some(v.to_string());
        assert_eq!(
            oidc_display_name(Some(" Ada L "), Some("A"), Some("B")),
            some("Ada L")
        );
        assert_eq!(
            oidc_display_name(None, Some("Ada"), Some("Lovelace")),
            some("Ada Lovelace")
        );
        assert_eq!(
            oidc_display_name(Some("  "), Some("Ada"), None),
            some("Ada")
        );
        assert_eq!(oidc_display_name(None, None, Some("Lovelace")), None);
        assert_eq!(oidc_display_name(None, None, None), None);
        let long = "a".repeat(crate::models::entity::MAX_ENTITY_NAME_CHARS + 1);
        assert_eq!(
            oidc_display_name(Some(&long), Some("Ada"), Some("Lovelace")),
            some("Ada Lovelace")
        );
        assert_eq!(oidc_display_name(Some("Ada\nAdmin"), None, None), None);
        assert_eq!(provider_name(Some("\u{7}")), None);
        for spoof in [
            "\u{202E}Ada",
            "Ada\u{2066}",
            "\u{200B}",
            "\u{FEFF}\u{2060}",
            "Ad\u{200D}",
            "\u{200D}Ada",
            "A\u{200C} b",
            "\u{3164}",
            "\u{115F}\u{1160}",
            "\u{FFA0}Ada",
            "...",
        ] {
            assert_eq!(provider_name(Some(spoof)), None, "{spoof:?}");
        }
        assert_eq!(provider_name(Some("Zoë 李")).as_deref(), Some("Zoë 李"));
        assert_eq!(
            provider_name(Some("Ada 👩\u{200D}💻")).as_deref(),
            Some("Ada 👩\u{200D}💻")
        );
        let persian = "محمد\u{200C}رضا";
        assert_eq!(provider_name(Some(persian)).as_deref(), Some(persian));
        assert_eq!(
            provider_name(Some("\u{200F}محمد\u{200E}رضا\u{61C}")).as_deref(),
            Some("محمدرضا")
        );
        assert_eq!(provider_name(Some("\u{200F}")), None);
        assert_eq!(provider_name(None), None);
    }

    #[test]
    fn apple_display_name_reads_the_first_authorization_user_field() {
        let user = r#"{"name":{"firstName":"Ada","lastName":"Lovelace"},"email":"a@b.test"}"#;
        assert_eq!(
            apple_display_name(Some(user)).as_deref(),
            Some("Ada Lovelace")
        );
        assert_eq!(
            apple_display_name(Some(r#"{"name":{"firstName":"Ada"}}"#)).as_deref(),
            Some("Ada")
        );
        for unusable in [
            None,
            Some(""),
            Some("not json"),
            Some("{}"),
            Some(r#"{"name":"Ada"}"#),
        ] {
            assert_eq!(apple_display_name(unusable), None, "{unusable:?}");
        }
    }

    #[tokio::test]
    #[ignore]
    async fn new_oauth_entity_gets_the_provider_name_and_a_linked_one_keeps_its_own() {
        let pool = atom_app::testing::database().await;
        let id = Uuid::new_v4();
        let subject = format!("subject-{id}");
        let email = format!("ada.l-{id}@example.test");
        let name_of = |entity: Uuid| {
            let pool = pool.clone();
            async move {
                crate::test_db::query_scalar::<String>(
                    "SELECT name FROM entities WHERE id = $1",
                    "SELECT name FROM entities WHERE id = $1",
                )
                .bind(entity)
                .fetch_one(&pool)
                .await
                .expect("entity name")
            }
        };
        let OAuthIdentityOutcome::Linked(entity) = upsert_oauth_identity(
            &pool,
            "test-provider",
            &subject,
            &email,
            Some("Ada Lovelace"),
            serde_json::json!({"name": "Ada Lovelace"}),
        )
        .await
        .expect("new identity") else {
            panic!("a new verified provider identity must not require local verification");
        };
        assert_eq!(name_of(entity).await, "Ada Lovelace");

        crate::test_db::query(
            "UPDATE entities SET name = 'Ada Renamed' WHERE id = $1",
            "UPDATE entities SET name = 'Ada Renamed' WHERE id = $1",
        )
        .bind(entity)
        .execute(&pool)
        .await
        .expect("rename");
        let again = upsert_oauth_identity(
            &pool,
            "test-provider",
            &subject,
            &email,
            Some("Someone Else"),
            serde_json::json!({"name": "Someone Else"}),
        )
        .await
        .expect("repeat login");
        assert_eq!(again, OAuthIdentityOutcome::Linked(entity));
        assert_eq!(name_of(entity).await, "Ada Renamed");

        let other = format!("fallback-{id}@example.test");
        let OAuthIdentityOutcome::Linked(fallback) = upsert_oauth_identity(
            &pool,
            "test-provider",
            &format!("subject-fallback-{id}"),
            &other,
            None,
            serde_json::json!({}),
        )
        .await
        .expect("fallback identity") else {
            panic!("new identity");
        };
        assert_eq!(name_of(fallback).await, format!("fallback-{id}"));

        // A repeat login without a name (Apple after its first authorization)
        // keeps the name stored in the profile.
        let stored_name = |subject: String| {
            let pool = pool.clone();
            async move {
                crate::test_db::query_scalar::<Option<String>>(
                    "SELECT profile->>'name' FROM oauth_identities WHERE subject = $1",
                    "SELECT json_extract(profile, '$.name') FROM oauth_identities WHERE subject = $1",
                )
                .bind(subject)
                .fetch_one(&pool)
                .await
                .expect("stored name")
            }
        };
        upsert_oauth_identity(
            &pool,
            "test-provider",
            &subject,
            &email,
            None,
            serde_json::json!({"name": null}),
        )
        .await
        .expect("repeat login without a name");
        assert_eq!(
            stored_name(subject.clone()).await.as_deref(),
            Some("Someone Else")
        );
        upsert_oauth_identity(
            &pool,
            "test-provider",
            &subject,
            &email,
            Some("Ada Again"),
            serde_json::json!({"name": "Ada Again"}),
        )
        .await
        .expect("repeat login with a name");
        assert_eq!(
            stored_name(subject.clone()).await.as_deref(),
            Some("Ada Again")
        );
        assert_eq!(name_of(entity).await, "Ada Renamed");

        // A profile stored before names were kept has no `name` key.
        crate::test_db::query(
            "UPDATE oauth_identities SET profile = '{}' WHERE subject = $1",
            "UPDATE oauth_identities SET profile = '{}' WHERE subject = $1",
        )
        .bind(&subject)
        .execute(&pool)
        .await
        .expect("strip stored name");
        upsert_oauth_identity(
            &pool,
            "test-provider",
            &subject,
            &email,
            None,
            serde_json::json!({"name": null}),
        )
        .await
        .expect("repeat login without a name on an old profile");
        assert_eq!(stored_name(subject.clone()).await, None);
        upsert_oauth_identity(
            &pool,
            "test-provider",
            &subject,
            &email,
            Some("Ada Back"),
            serde_json::json!({"name": "Ada Back"}),
        )
        .await
        .expect("repeat login with a name on an old profile");
        assert_eq!(
            stored_name(subject.clone()).await.as_deref(),
            Some("Ada Back")
        );

        // Linking a verified existing account by email keeps its own name.
        let existing = Uuid::new_v4();
        let existing_email = format!("existing-{id}@example.test");
        crate::test_db::query(
            "INSERT INTO entities (id, kind, name, status, attributes)
             VALUES ($1, 'human', 'Existing Name', 'active', '{}')",
            r#"INSERT INTO entities (id, kind, name, status, attributes)
             VALUES ($1, 'human', 'Existing Name', 'active', '{}')"#,
        )
        .bind(existing)
        .execute(&pool)
        .await
        .expect("insert entity");
        crate::test_db::query(
            "INSERT INTO entity_emails (id, entity_id, email, verified_at) VALUES ($1, $2, $3, now())",
            r#"INSERT INTO entity_emails (id, entity_id, email, verified_at) VALUES ($1, $2, $3, now())"#,
        )
        .bind(Uuid::new_v4())
        .bind(existing)
        .bind(&existing_email)
        .execute(&pool)
        .await
        .expect("insert verified email");
        let linked = upsert_oauth_identity(
            &pool,
            "test-provider",
            &format!("subject-existing-{id}"),
            &existing_email,
            Some("Provider Name"),
            serde_json::json!({"name": "Provider Name"}),
        )
        .await
        .expect("link by verified email");
        assert_eq!(linked, OAuthIdentityOutcome::Linked(existing));
        assert_eq!(name_of(existing).await, "Existing Name");
    }

    #[test]
    fn email_local_name_is_always_a_valid_entity_name() {
        assert_eq!(email_local_name("ada.l@example.test"), "ada.l");
        for unusable in [
            "@example.test",
            "\u{7}b@example.test",
            "\u{200B}@x.test",
            "\u{202E}@x.test",
            "...@x.test",
            "",
        ] {
            assert_eq!(email_local_name(unusable), "human", "{unusable:?}");
        }
        let long = format!("{}@example.test", "a".repeat(400));
        let name = email_local_name(&long);
        assert!(validate_entity_name(&format!("{name}-ffffffff")).is_ok());
        assert!(name.starts_with("aaaa"));
    }

    #[tokio::test]
    #[ignore]
    async fn new_oauth_entities_with_taken_names_get_free_ones() {
        let pool = atom_app::testing::database().await;
        let id = Uuid::new_v4();
        let provider_name = format!("John Smith {id}");
        let mut names = Vec::new();
        for (n, domain) in ["x.test", "y.test", "z.test"].into_iter().enumerate() {
            let email = format!("john-{id}@{domain}");
            let OAuthIdentityOutcome::Linked(entity) = upsert_oauth_identity(
                &pool,
                "test-provider",
                &format!("subject-{n}-{id}"),
                &email,
                Some(&provider_name),
                serde_json::json!({}),
            )
            .await
            .expect("sign-up must not fail on a taken name") else {
                panic!("new identity");
            };
            names.push(
                crate::test_db::query_scalar::<String>(
                    "SELECT name FROM entities WHERE id = $1",
                    "SELECT name FROM entities WHERE id = $1",
                )
                .bind(entity)
                .fetch_one(&pool)
                .await
                .expect("entity name"),
            );
        }
        assert_eq!(
            names,
            [
                provider_name.clone(),
                format!("john-{id}"),
                format!("john-{id}-2")
            ]
        );

        // A soft-deleted holder frees its name again.
        crate::test_db::query(
            "UPDATE entities SET deleted_at = now() WHERE name = $1",
            "UPDATE entities SET deleted_at = now() WHERE name = $1",
        )
        .bind(&provider_name)
        .execute(&pool)
        .await
        .expect("soft-delete holder");
        let OAuthIdentityOutcome::Linked(reused) = upsert_oauth_identity(
            &pool,
            "test-provider",
            &format!("subject-3-{id}"),
            &format!("john-{id}@w.test"),
            Some(&provider_name),
            serde_json::json!({}),
        )
        .await
        .expect("sign-up reuses a freed name") else {
            panic!("new identity");
        };
        let reused_name: String = crate::test_db::query_scalar(
            "SELECT name FROM entities WHERE id = $1",
            "SELECT name FROM entities WHERE id = $1",
        )
        .bind(reused)
        .fetch_one(&pool)
        .await
        .expect("entity name");
        assert_eq!(reused_name, provider_name);
    }

    #[test]
    fn provider_picture_keeps_only_bounded_https_urls() {
        assert_eq!(
            provider_picture(Some(" https://avatars.githubusercontent.com/u/42?v=4 ")),
            Some("https://avatars.githubusercontent.com/u/42?v=4".into())
        );
        for refused in [
            None,
            Some(""),
            Some("http://example.test/photo.png"),
            Some("javascript:alert(1)"),
            Some("data:image/png;base64,AAAA"),
            Some("/relative/photo.png"),
        ] {
            assert_eq!(provider_picture(refused), None, "{refused:?}");
        }
        let long = format!("https://example.test/{}", "a".repeat(MAX_PICTURE_URL_LEN));
        assert_eq!(provider_picture(Some(&long)), None);
    }
}
