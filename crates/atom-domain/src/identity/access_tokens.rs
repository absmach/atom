//! Access-token lifecycle: minting (scoped and unscoped), scope replacement,
//! owner listing, and revocation. Verification lives in `crate::auth`
//! (`auth_from_api_key`); Proton applies a scoped token's scopes inside every
//! plan (`atom_app::Who::token`).

mod repository;

use crate::db::Database;
use argon2::password_hash::rand_core::OsRng;
use chrono::Utc;
use rand::RngCore;
use uuid::Uuid;

use crate::{
    auth::make_api_key,
    config::SigningKeyConfig,
    crypto,
    db::DbTransaction,
    error::{db_err, AppError},
    models::{
        enums::CredentialStatus,
        token::{AccessTokenResponse, AccessTokenScope, AccessTokenSummary, CreateAccessToken},
    },
};

use super::service::hash_secret;

/// A token's scopes are loaded on every decision it is used for, so an
/// unbounded list is a per-request cost. Least-privilege tokens should be
/// narrow anyway; this cap keeps the worst case flat.
pub const MAX_ACCESS_TOKEN_SCOPES: usize = 100;

pub async fn create_access_token(
    pool: &Database,
    signing_keys: &SigningKeyConfig,
    entity_id: Uuid,
    req: CreateAccessToken,
    scoped: bool,
) -> Result<AccessTokenResponse, AppError> {
    let mut tx = pool.begin().await.map_err(db_err)?;
    let response = create_access_token_in_tx(&mut tx, signing_keys, entity_id, req, scoped).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(response)
}

/// The caller owns the commit, so an audited caller can bind the mint and its
/// `credential.create` event into one transaction via
/// [`crate::audit::commit_with_audit`].
pub async fn create_access_token_in_tx(
    tx: &mut DbTransaction<'_>,
    signing_keys: &SigningKeyConfig,
    entity_id: Uuid,
    req: CreateAccessToken,
    scoped: bool,
) -> Result<AccessTokenResponse, AppError> {
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::bad_request("access token name is required"));
    }
    // A scoped token needs at least one scope (with none it allows nothing).
    // An unscoped token acts with the owner's full authority and carries none.
    if !scoped && !req.scopes.is_empty() {
        return Err(AppError::bad_request(
            "unscoped access token must not carry scopes",
        ));
    }
    let scopes = if scoped {
        valid_scopes(req.scopes)?
    } else {
        Vec::new()
    };
    if let Some(expires_at) = req.expires_at {
        if expires_at <= Utc::now() {
            return Err(AppError::bad_request(
                "access token expiration must be in the future",
            ));
        }
    }
    let description = req
        .description
        .map(|description| description.trim().to_string())
        .filter(|description| !description.is_empty());

    let cred_id = Uuid::new_v4();
    let mut secret_bytes = [0u8; 32];
    OsRng.fill_bytes(&mut secret_bytes);
    // Verifier: keyed HMAC-SHA256 under the deployment KEK, matching the
    // shared-key lookup digest. The secret is 32 random bytes, so a memory-hard
    // KDF adds per-request CPU without adding security; the KEK keying means a
    // DB-only leak cannot verify guesses offline. Argon2 remains the fallback
    // for deployments without a KEK (and for tokens minted before this change).
    let (secret_hash, secret_lookup_hash) = match signing_keys.key_encryption_key.as_ref() {
        Some(kek) => (None, Some(crypto::hmac_sha256(kek.expose(), &secret_bytes))),
        None => (Some(hash_secret(&secret_bytes)?), None),
    };
    let token = make_api_key(cred_id, &secret_bytes);
    let key_prefix = token[..13].to_string();
    let metadata = serde_json::json!({ "name": &name, "description": &description });

    if super::repo::lock_active_entity(tx, entity_id)
        .await?
        .is_none()
    {
        return Err(AppError::not_found(format!(
            "active entity {entity_id} not found"
        )));
    }
    // A scoped token allows only its scopes; an unscoped token
    // (`scoped = false`) acts with the owner's full authority.
    repository::insert_token(
        tx,
        repository::NewToken {
            id: cred_id,
            entity_id,
            key_prefix,
            secret_hash,
            secret_lookup_hash,
            scoped,
            expires_at: req.expires_at,
            metadata,
        },
    )
    .await?;

    for scope in &scopes {
        repository::insert_scope(tx, cred_id, scope).await?;
    }

    Ok(AccessTokenResponse {
        credential_id: cred_id,
        token,
        name,
        description,
        expires_at: req.expires_at,
    })
}

/// The credential of an app that `entity_id` lets in ([`crate::oauth`]): a
/// scoped token without a secret, so nobody signs in with it. The caller has
/// locked the entity.
pub(crate) async fn open_grant_in_tx(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    app: &str,
    description: &str,
) -> Result<Uuid, AppError> {
    let id = Uuid::new_v4();
    let token = repository::NewToken {
        id,
        entity_id,
        key_prefix: "oauth".to_string(),
        secret_hash: None,
        secret_lookup_hash: None,
        scoped: true,
        expires_at: None,
        metadata: serde_json::json!({ "name": app, "description": description }),
    };
    repository::insert_token(tx, token).await?;
    Ok(id)
}

/// Whether the credential `cred_id` still holds, locked until the end of `tx`.
pub(crate) async fn hold_grant_in_tx(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    cred_id: Uuid,
) -> Result<bool, AppError> {
    let active = super::repo::lock_active_entity(tx, entity_id).await?;
    Ok(active.is_some()
        && repository::lock_active_token(tx, entity_id, cred_id)
            .await?
            .is_some())
}

/// Has the grant `cred_id` allow `scopes` alone. There may be none, and more
/// than a token that is asked for by hand can have: `read` is one scope of
/// OAuth's for every model of the app.
pub(crate) async fn set_grant_scopes_in_tx(
    tx: &mut DbTransaction<'_>,
    cred_id: Uuid,
    scopes: &[AccessTokenScope],
) -> Result<(), AppError> {
    let mut now = repository::scopes(tx, cred_id).await?;
    now.sort();
    let mut wanted: Vec<_> = (scopes.iter())
        .map(|s| (s.model.clone(), s.action.clone(), s.tenant_id))
        .collect();
    wanted.sort();
    if now == wanted {
        return Ok(());
    }
    repository::clear_scopes(tx, cred_id).await?;
    for scope in scopes {
        repository::insert_scope(tx, cred_id, scope).await?;
    }
    Ok(())
}

/// Replace a scoped access token's scopes. `entity_id` must be the token's
/// owner (the row filter enforces it); the GraphQL layer authorizes the
/// caller — owner self-service or a delegated admin via the
/// credential-management gate — before resolving the owner id passed here.
pub async fn replace_access_token_scopes(
    pool: &Database,
    entity_id: Uuid,
    cred_id: Uuid,
    scopes: Vec<AccessTokenScope>,
) -> Result<(), AppError> {
    let mut tx = pool.begin().await.map_err(db_err)?;
    replace_access_token_scopes_in_tx(&mut tx, entity_id, cred_id, scopes).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(())
}

/// See [`create_access_token_in_tx`] — the caller owns the commit so the
/// scope rewrite and its `credential.update` event land atomically.
pub async fn replace_access_token_scopes_in_tx(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    cred_id: Uuid,
    scopes: Vec<AccessTokenScope>,
) -> Result<(), AppError> {
    let scopes = valid_scopes(scopes)?;
    // Look the token up once and reject config-managed rows with a 409
    // conflict — the same shape as the entity guards.
    let row = repository::lock_active_token(tx, entity_id, cred_id).await?;
    match row {
        None => return Err(AppError::not_found("access token not found")),
        Some((_, Some(mgr))) if mgr == "config" => {
            return Err(AppError::conflict(
                "access token is managed by the bootstrap config file and cannot be modified via the API",
            ))
        }
        Some((false, _)) => {
            return Err(AppError::bad_request(
                "cannot set scopes on an unscoped access token",
            ))
        }
        Some((true, _)) => {}
    }
    if crate::oauth::tokens::is_grant(tx, cred_id).await? {
        return Err(AppError::conflict(
            "this is an app's connection: connect the app again to change what it may do",
        ));
    }
    repository::clear_scopes(tx, cred_id).await?;
    for scope in &scopes {
        repository::insert_scope(tx, cred_id, scope).await?;
    }
    Ok(())
}

/// A scoped token's scopes, checked and without repeats: at least one, at
/// most [`MAX_ACCESS_TOKEN_SCOPES`], each naming one of the app's models and
/// an action on it: `read`, `create`, `update`, `delete` or one of the app's
/// own. The actions Atom checks for itself, such as `manage_access`, a scoped
/// token never has.
fn valid_scopes(scopes: Vec<AccessTokenScope>) -> Result<Vec<AccessTokenScope>, AppError> {
    if scopes.is_empty() {
        return Err(AppError::bad_request(
            "access token requires at least one scope",
        ));
    }
    if scopes.len() > MAX_ACCESS_TOKEN_SCOPES {
        return Err(AppError::bad_request(format!(
            "access token supports at most {MAX_ACCESS_TOKEN_SCOPES} scopes"
        )));
    }
    for scope in &scopes {
        crate::authz::proton::scopable(&scope.model, &scope.action)?;
    }
    let mut scopes = scopes;
    scopes.sort();
    scopes.dedup();
    Ok(scopes)
}

/// Filters and paging for the token listing. `status = None` lists all tokens.
#[derive(Debug, Default)]
pub struct ListAccessTokens {
    pub status: Option<CredentialStatus>,
    /// Only the apps the owner let in, or only the tokens somebody made.
    pub connected: Option<bool>,
    pub limit: i64,
    pub offset: i64,
}

pub async fn list_access_tokens(
    pool: &Database,
    entity_id: Uuid,
    params: ListAccessTokens,
) -> Result<(Vec<AccessTokenSummary>, i64), AppError> {
    repository::list_access_tokens(pool, entity_id, params).await
}

/// The owner (entity id) of an access-token credential; `NotFound` when the id
/// does not exist or is not an access token. Used by the GraphQL layer to route
/// owner vs delegated (admin) lifecycle operations.
pub async fn access_token_owner(pool: &Database, cred_id: Uuid) -> Result<Uuid, AppError> {
    repository::access_token_owner(pool, cred_id).await
}

pub async fn revoke_access_token(
    pool: &Database,
    entity_id: Uuid,
    cred_id: Uuid,
) -> Result<(), AppError> {
    let mut tx = pool.begin().await.map_err(db_err)?;
    revoke_access_token_in_tx(&mut tx, entity_id, cred_id).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(())
}

/// See [`create_access_token_in_tx`] — the caller owns the commit so the
/// revocation and its `credential.revoke` event land atomically.
///
/// Bootstrap-provisioned tokens (`managed_by='config'`) are visible via the
/// list APIs so the UI can flag them read-only, but revoke returns 409
/// conflict — rotation lives in the YAML.
pub async fn revoke_access_token_in_tx(
    tx: &mut DbTransaction<'_>,
    entity_id: Uuid,
    cred_id: Uuid,
) -> Result<(), AppError> {
    let managed_by = repository::lock_token_owner(tx, entity_id, cred_id).await?;
    match managed_by {
        None => return Err(AppError::not_found("access token not found")),
        Some(Some(value)) if value == "config" => {
            return Err(AppError::conflict(
                "access token is managed by the bootstrap config file and cannot be revoked via the API",
            ))
        }
        _ => {}
    }
    repository::revoke(tx, entity_id, cred_id).await?;

    Ok(())
}
