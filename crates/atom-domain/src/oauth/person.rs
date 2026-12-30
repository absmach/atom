//! Who a person is, as OpenID Connect tells an app: in the ID token that comes
//! with the others, and at the userinfo endpoint.

use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::{issuer, scopes};
use crate::{
    auth::{authenticate_token, encode_id_token, oauth_claims, JwtSigner},
    db::{on_pool, Database},
    error::{db_err, AppError},
    identity::repo,
    state::AppState,
};

/// Everything an app may learn, for the metadata.
pub(crate) const CLAIMS: [&str; 13] = [
    "sub",
    "iss",
    "aud",
    "exp",
    "iat",
    "auth_time",
    "nonce",
    "name",
    "given_name",
    "family_name",
    "picture",
    "email",
    "email_verified",
];

/// What `scope`, names separated by spaces, tells about the person.
async fn claims(db: &Database, id: Uuid, scope: &str) -> Result<Map<String, Value>, AppError> {
    let has = |name: &str| scope.split(' ').any(|s| s == name);
    let mut told = Map::new();
    told.insert("sub".into(), json!(id));
    if has(scopes::PROFILE) {
        let person = repo::get_entity(db, id).await?;
        told.insert("name".into(), json!(person.name));
        for (claim, attribute) in [
            ("given_name", "first_name"),
            ("family_name", "last_name"),
            ("picture", "picture"),
        ] {
            let value = person.attributes.get(attribute).and_then(Value::as_str);
            if let Some(value) = value.filter(|v| !v.is_empty()) {
                told.insert(claim.into(), json!(value));
            }
        }
    }
    if has(scopes::EMAIL) {
        if let Some((email, verified)) = email(db, id).await? {
            told.insert("email".into(), json!(email));
            // An app that finds its accounts by email must look at this.
            told.insert("email_verified".into(), json!(verified));
        }
    }
    Ok(told)
}

/// The person's email, and whether they showed that it is theirs.
pub(crate) async fn email(db: &Database, id: Uuid) -> Result<Option<(String, bool)>, AppError> {
    on_pool!(db, |pool| sqlx::query_as(
        "SELECT email, verified_at IS NOT NULL FROM entity_emails
         WHERE entity_id = $1 AND deleted_at IS NULL"
    )
    .bind(id)
    .fetch_optional(pool)
    .await)
    .map_err(db_err)
}

/// The ID token: that the person with the id `entity` signed in at `auth_time`
/// and is now going to the app `client_id`.
pub(crate) async fn id_token(
    state: &AppState,
    signer: &JwtSigner,
    (entity, client_id, scope): (Uuid, &str, &str),
    auth_time: DateTime<Utc>,
    nonce: Option<&str>,
) -> Result<String, AppError> {
    let now = Utc::now().timestamp();
    let lasts = state.config.oauth_provider.access_token_secs;
    let mut told = claims(state.pool(), entity, scope).await?;
    told.insert("iss".into(), json!(issuer(&state.config)));
    told.insert("aud".into(), json!(client_id));
    told.insert("iat".into(), json!(now));
    told.insert("exp".into(), json!(now.saturating_add_unsigned(lasts)));
    told.insert("auth_time".into(), json!(auth_time.timestamp()));
    if let Some(nonce) = nonce {
        told.insert("nonce".into(), json!(nonce));
    }
    encode_id_token(&told, signer)
}

/// `/oauth/userinfo`: who the person is that `token` was given for.
pub async fn userinfo(state: &AppState, token: &str) -> Result<Map<String, Value>, AppError> {
    super::enabled(state)?;
    // Whether the grant still holds first, then what it was for.
    authenticate_token(state, token).await?;
    let said = oauth_claims(state, token).await?;
    if !said.scope.split(' ').any(|s| s == scopes::OPENID) {
        return Err(AppError::Forbidden);
    }
    claims(state.pool(), said.sub, &said.scope).await
}
