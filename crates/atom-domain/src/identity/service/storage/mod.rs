//! Typed identity persistence; credential policy, cryptography and transaction ownership stay in the service.
mod postgres;
mod sqlite;
use super::*;
use crate::db::{on_pool, on_tx};

#[derive(sqlx::FromRow)]
pub(super) struct EmailToken {
    pub(super) entity_id: Uuid,
    pub(super) email_id: Uuid,
    pub(super) secret_hash: String,
    pub(super) expires_at: DateTime<Utc>,
    pub(super) consumed_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
pub(super) struct EmailOwner {
    pub(super) email_id: Uuid,
    pub(super) entity_id: Uuid,
}

#[derive(sqlx::FromRow)]
pub(super) struct EmailChangeToken {
    pub(super) entity_id: Uuid,
    pub(super) current_email: String,
    pub(super) new_email: String,
    pub(super) secret_hash: String,
    pub(super) expires_at: DateTime<Utc>,
    pub(super) consumed_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
pub(super) struct EntityEmailMirror {
    pub(super) attributes: Value,
    pub(super) external_id: Option<String>,
}

#[derive(sqlx::FromRow)]
pub(super) struct ExchangeCode {
    pub(super) client_state: Option<String>,
    pub(super) email: Option<String>,
    pub(super) entity_id: Uuid,
    pub(super) secret_hash: String,
    pub(super) expires_at: DateTime<Utc>,
    pub(super) consumed_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
pub(super) struct EmailVerificationStatus {
    pub(super) email_count: i64,
    pub(super) any_verified: bool,
}

#[derive(sqlx::FromRow)]
pub(super) struct CanonicalLoginIdentity {
    pub(super) id: Uuid,
    pub(super) tenant_id: Option<Uuid>,
    pub(super) status: EntityStatus,
    pub(super) verified_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
pub(super) struct StoredLoginIdentity {
    pub(super) id: Uuid,
    pub(super) tenant_id: Option<Uuid>,
    pub(super) status: EntityStatus,
}

#[derive(sqlx::FromRow)]
pub(super) struct SecretCredential {
    pub(super) id: Uuid,
    pub(super) secret_hash: Option<String>,
}

#[derive(sqlx::FromRow)]
pub(super) struct StoredTenant {
    pub(super) id: Uuid,
    pub(super) status: String,
}

#[derive(sqlx::FromRow)]
pub(super) struct StoredOAuthState {
    pub(super) client_state: Option<String>,
    pub(super) state_hash: String,
    pub(super) pkce_verifier: String,
    pub(super) nonce: String,
    pub(super) return_to: Option<String>,
    pub(super) expires_at: DateTime<Utc>,
    pub(super) consumed_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
pub(super) struct OAuthEntity {
    pub(super) entity_id: Uuid,
}

#[derive(sqlx::FromRow)]
pub(super) struct OAuthEmail {
    pub(super) entity_id: Uuid,
    pub(super) verified_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
pub(super) struct PasswordHashRecord {
    pub(super) secret_hash: Option<String>,
}

#[derive(sqlx::FromRow)]
pub(super) struct RecoverableSharedKey {
    pub(super) expires_at: Option<DateTime<Utc>>,
    pub(super) status: CredentialStatus,
    pub(super) secret_hash: Option<String>,
    pub(super) secret_ciphertext: Option<Vec<u8>>,
    pub(super) secret_nonce: Option<Vec<u8>>,
    pub(super) entity_status: EntityStatus,
    pub(super) tenant_status: Option<crate::models::enums::TenantStatus>,
}

pub(super) async fn entity_tenant(
    pool: &Database,
    entity_id: Uuid,
) -> Result<Option<Option<Uuid>>, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_scalar::<_, Option<Uuid>>(
        r#"SELECT tenant_id FROM entities WHERE id = $1"#
    )
    .bind(entity_id)
    .fetch_optional(pool)
    .await)
}

pub(super) async fn active_login_entity(
    pool: &Database,
    entity_id: Uuid,
) -> Result<Option<Uuid>, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_scalar::<_, Uuid>(
        r#"SELECT e.id
           FROM entities e
           LEFT JOIN tenants t ON t.id = e.tenant_id
           WHERE e.id = $1
             AND e.status = 'active'
             AND e.deleted_at IS NULL
             AND (e.tenant_id IS NULL OR (t.deleted_at IS NULL AND t.status = 'active'))"#,
    )
    .bind(entity_id)
    .fetch_optional(pool)
    .await)
}

pub(super) async fn recent_failed_logins(
    pool: &Database,
    identifier: &str,
    tenant_id: Option<Uuid>,
    window_seconds: String,
) -> Result<i64, sqlx::Error> {
    on_pool!(
        pool,
        recent_failed_logins(identifier, tenant_id, window_seconds)
    )
}

pub(super) async fn delete_old_login_attempts(
    pool: &Database,
    window_seconds: String,
    limit: i64,
) -> Result<u64, sqlx::Error> {
    on_pool!(pool, delete_old_login_attempts(window_seconds, limit))
}

/// Deletes what signing in leaves behind that ran out before `$1`: `$2` of each
/// table, and what a viewing names never. `$lock` ends the choice of rows.
macro_rules! ran_out {
    ($lock:literal) => {
        ran_out!($lock:
            "sessions" and "NOT EXISTS (SELECT 1 FROM viewings v
                WHERE v.session_id = t.id OR v.viewer_session_id = t.id)",
            "auth_exchange_codes",
            "oauth_login_states",
            "email_verification_tokens",
            "email_change_tokens",
            "password_reset_tokens",
        )
    };
    ($lock:literal: $($table:literal $(and $more:literal)?),* $(,)?) => { [$(concat!(
        "DELETE FROM ", $table, " WHERE id IN (SELECT t.id FROM ", $table,
        " t WHERE t.expires_at < $1", $(" AND ", $more,)? " LIMIT $2 ", $lock, ")"
    )),*] };
}
use ran_out;

pub(super) async fn delete_old_sign_ins(
    pool: &Database,
    before: DateTime<Utc>,
    limit: i64,
) -> Result<u64, sqlx::Error> {
    on_pool!(pool, delete_old_sign_ins(before, limit))
}

pub(super) async fn record_login_attempt(
    pool: &Database,
    identifier: &str,
    tenant_id: Option<Uuid>,
    success: bool,
) -> Result<u64, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query(
        r#"INSERT INTO auth_login_attempts (identifier, tenant_id, success)
           VALUES ($1, $2, $3)"#,
    )
    .bind(identifier)
    .bind(tenant_id)
    .bind(success)
    .execute(pool)
    .await
    .map(|r| r.rows_affected()))
}

pub(super) async fn insert_signup_entity(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
    kind: EntityKind,
    name: &str,
    attributes: &Value,
) -> Result<u64, sqlx::Error> {
    on_tx!(
        conn,
        insert_signup_entity(entity_id, kind, name, attributes)
    )
}

pub(super) async fn insert_signup_email(
    conn: &mut DbTransaction<'_>,
    email_id: Uuid,
    entity_id: Uuid,
    email: &str,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, |conn| sqlx::query(
        r#"INSERT INTO entity_emails (id, entity_id, email)
           VALUES ($1, $2, $3)"#,
    )
    .bind(email_id)
    .bind(entity_id)
    .bind(email)
    .execute(&mut *conn)
    .await
    .map(|r| r.rows_affected()))
}

pub(super) async fn insert_signup_password(
    conn: &mut DbTransaction<'_>,
    credential_id: Uuid,
    entity_id: Uuid,
    kind: CredentialKind,
    email: &str,
    password_hash: &str,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, |conn| sqlx::query(
        r#"INSERT INTO credentials (id, entity_id, kind, identifier, secret_hash)
           VALUES ($1, $2, $3, $4, $5)"#,
    )
    .bind(credential_id)
    .bind(entity_id)
    .bind(kind)
    .bind(email)
    .bind(password_hash)
    .execute(&mut *conn)
    .await
    .map(|r| r.rows_affected()))
}

pub(super) async fn verification_token(
    pool: &Database,
    token_id: Uuid,
) -> Result<EmailToken, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_as::<_, EmailToken>(
        r#"SELECT entity_id, email_id, secret_hash, expires_at, consumed_at
           FROM email_verification_tokens
           WHERE id = $1"#,
    )
    .bind(token_id)
    .fetch_one(pool)
    .await)
}

pub(super) async fn consume_verification_token(
    conn: &mut DbTransaction<'_>,
    token_id: Uuid,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, |conn| {
        sqlx::query(r#"UPDATE email_verification_tokens SET consumed_at = now() WHERE id = $1 AND consumed_at IS NULL"#).bind(token_id).execute(&mut *conn).await.map(|r|r.rows_affected())
    })
}

pub(super) async fn verify_canonical_email(
    conn: &mut DbTransaction<'_>,
    email_id: Uuid,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, |conn| sqlx::query(
        r#"UPDATE entity_emails SET verified_at = now(), updated_at = now() WHERE id = $1"#
    )
    .bind(email_id)
    .execute(&mut *conn)
    .await
    .map(|r| r.rows_affected()))
}

pub(super) async fn unverified_email_owner(
    pool: &Database,
    email: &str,
) -> Result<Option<EmailOwner>, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_as::<_, EmailOwner>(
        r#"SELECT ee.id AS email_id, ee.entity_id
           FROM entity_emails ee
           JOIN entities e ON e.id = ee.entity_id
           LEFT JOIN tenants t ON t.id = e.tenant_id
           WHERE lower(ee.email) = lower($1)
             AND ee.deleted_at IS NULL
             AND ee.verified_at IS NULL
             AND e.kind = 'human'
             AND e.status = 'active'
             AND e.deleted_at IS NULL
             AND (e.tenant_id IS NULL OR (t.status = 'active' AND t.deleted_at IS NULL))"#,
    )
    .bind(email)
    .fetch_optional(pool)
    .await)
}

pub(super) async fn insert_verification_token(
    pool: &Database,
    token_id: Uuid,
    entity_id: Uuid,
    email_id: Uuid,
    token_hash: String,
    expires_at: DateTime<Utc>,
) -> Result<u64, sqlx::Error> {
    on_pool!(
        pool,
        insert_verification_token(token_id, entity_id, email_id, token_hash, expires_at)
    )
}

pub(super) async fn password_reset_email_owner(
    pool: &Database,
    email: &str,
) -> Result<Option<EmailOwner>, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_as::<_, EmailOwner>(
        r#"SELECT ee.id AS email_id, ee.entity_id
           FROM entity_emails ee
           JOIN entities e ON e.id = ee.entity_id
           LEFT JOIN tenants t ON t.id = e.tenant_id
           WHERE lower(ee.email) = lower($1)
             AND ee.deleted_at IS NULL
             AND e.kind = 'human'
             AND e.status = 'active'
             AND e.deleted_at IS NULL
             AND (e.tenant_id IS NULL OR (t.status = 'active' AND t.deleted_at IS NULL))
             AND NOT EXISTS (
                   SELECT 1
                   FROM credentials c
                   WHERE c.entity_id = e.id
                     AND c.kind = 'password'
                     AND c.status = 'active'
                     AND c.managed_by = 'config'
             )"#,
    )
    .bind(email)
    .fetch_optional(pool)
    .await)
}

pub(super) async fn insert_password_reset_token(
    pool: &Database,
    token_id: Uuid,
    entity_id: Uuid,
    email_id: Uuid,
    token_hash: String,
    expires_at: DateTime<Utc>,
) -> Result<u64, sqlx::Error> {
    on_pool!(
        pool,
        insert_password_reset_token(token_id, entity_id, email_id, token_hash, expires_at)
    )
}

pub(super) async fn password_reset_token(
    pool: &Database,
    token_id: Uuid,
) -> Result<EmailToken, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_as::<_, EmailToken>(
        r#"SELECT entity_id, email_id, secret_hash, expires_at, consumed_at
           FROM password_reset_tokens
           WHERE id = $1"#,
    )
    .bind(token_id)
    .fetch_one(pool)
    .await)
}

pub(super) async fn email_address(pool: &Database, email_id: Uuid) -> Result<String, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_scalar::<_, String>(
        r#"SELECT email FROM entity_emails WHERE id = $1"#
    )
    .bind(email_id)
    .fetch_one(pool)
    .await)
}

pub(super) async fn active_session_ids(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
) -> Result<Vec<Uuid>, sqlx::Error> {
    on_tx!(conn, |conn| sqlx::query_scalar::<_, Uuid>(
        r#"SELECT id FROM sessions WHERE entity_id = $1 AND revoked_at IS NULL"#,
    )
    .bind(entity_id)
    .fetch_all(&mut *conn)
    .await)
}

pub(super) async fn consume_password_reset_token(
    conn: &mut DbTransaction<'_>,
    token_id: Uuid,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, |conn| {
        sqlx::query(r#"UPDATE password_reset_tokens SET consumed_at = now() WHERE id = $1 AND consumed_at IS NULL"#).bind(token_id).execute(&mut *conn).await.map(|r|r.rows_affected())
    })
}

pub(super) async fn revoke_passwords(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, |conn| sqlx::query(
        r#"UPDATE credentials
           SET status = 'revoked'
           WHERE entity_id = $1 AND kind = 'password' AND status = 'active'"#,
    )
    .bind(entity_id)
    .execute(&mut *conn)
    .await
    .map(|r| r.rows_affected()))
}

pub(super) async fn insert_replacement_password(
    conn: &mut DbTransaction<'_>,
    credential_id: Uuid,
    entity_id: Uuid,
    kind: CredentialKind,
    email: &str,
    password_hash: String,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, |conn| sqlx::query(
        r#"INSERT INTO credentials (id, entity_id, kind, identifier, secret_hash)
           VALUES ($1, $2, $3, $4, $5)"#,
    )
    .bind(credential_id)
    .bind(entity_id)
    .bind(kind)
    .bind(email)
    .bind(password_hash)
    .execute(&mut *conn)
    .await
    .map(|r| r.rows_affected()))
}

/// End the entity's sessions, all but `keep`.
pub(super) async fn revoke_other_sessions(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
    keep: Option<Uuid>,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, revoke_other_sessions(entity_id, keep))
}

pub(super) async fn revoke_sessions(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, |conn| sqlx::query(
        r#"UPDATE sessions SET revoked_at = now() WHERE entity_id = $1 AND revoked_at IS NULL"#,
    )
    .bind(entity_id)
    .execute(&mut *conn)
    .await
    .map(|r| r.rows_affected()))
}

pub(super) async fn invalidate_email_changes(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, |conn| {
        sqlx::query(r#"UPDATE email_change_tokens SET consumed_at = now() WHERE entity_id = $1 AND consumed_at IS NULL"#).bind(entity_id).execute(&mut *conn).await.map(|r|r.rows_affected())
    })
}

pub(super) async fn session_created_at(
    pool: &Database,
    session_id: Uuid,
) -> Result<DateTime<Utc>, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_scalar::<_, DateTime<Utc>>(
        r#"SELECT created_at FROM sessions WHERE id = $1"#
    )
    .bind(session_id)
    .fetch_one(pool)
    .await)
}

pub(super) async fn current_email(
    pool: &Database,
    entity_id: Uuid,
) -> Result<Option<String>, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_scalar::<_, String>(
        r#"SELECT email FROM entity_emails WHERE entity_id = $1 AND deleted_at IS NULL"#,
    )
    .bind(entity_id)
    .fetch_optional(pool)
    .await)
}

pub(super) async fn email_is_taken(pool: &Database, new_email: &str) -> Result<bool, sqlx::Error> {
    on_pool!(pool, |pool| {
        sqlx::query_scalar::<_, bool>(
        r#"SELECT EXISTS (SELECT 1 FROM entity_emails WHERE lower(email) = lower($1) AND deleted_at IS NULL)"#,
    )
    .bind(new_email)
    .fetch_one(pool)
    .await
    })
}

pub(super) async fn supersede_email_changes(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, |conn| {
        sqlx::query(r#"UPDATE email_change_tokens SET consumed_at = now() WHERE entity_id = $1 AND consumed_at IS NULL"#).bind(entity_id).execute(&mut *conn).await.map(|r|r.rows_affected())
    })
}

pub(super) struct InsertEmailChange<'a> {
    pub(super) token_id: Uuid,
    pub(super) entity_id: Uuid,
    pub(super) session_id: Uuid,
    pub(super) current_email: &'a str,
    pub(super) new_email: &'a str,
    pub(super) token_hash: &'a str,
    pub(super) expires_at: DateTime<Utc>,
}

pub(super) async fn insert_email_change(
    conn: &mut DbTransaction<'_>,
    input: InsertEmailChange<'_>,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, insert_email_change(input))
}

pub(super) async fn email_change_token(
    pool: &Database,
    token_id: Uuid,
) -> Result<EmailChangeToken, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_as::<_, EmailChangeToken>(
        r#"SELECT entity_id, current_email, new_email, secret_hash, expires_at, consumed_at
           FROM email_change_tokens
           WHERE id = $1"#,
    )
    .bind(token_id)
    .fetch_one(pool)
    .await)
}

pub(super) async fn lock_current_email(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
) -> Result<Option<(Uuid, String)>, sqlx::Error> {
    on_tx!(conn, |conn, locking| {
        sqlx::query_as::<_, (Uuid, String)>(&format!(
            r#"SELECT id, email FROM entity_emails WHERE entity_id = $1 AND deleted_at IS NULL {}"#,
            locking("FOR UPDATE")
        ))
        .bind(entity_id)
        .fetch_optional(&mut *conn)
        .await
    })
}

pub(super) async fn consume_email_change(
    conn: &mut DbTransaction<'_>,
    token_id: Uuid,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, |conn| {
        sqlx::query(r#"UPDATE email_change_tokens SET consumed_at = now() WHERE id = $1 AND consumed_at IS NULL"#).bind(token_id).execute(&mut *conn).await.map(|r|r.rows_affected())
    })
}

pub(super) async fn consume_other_email_changes(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, |conn| {
        sqlx::query(r#"UPDATE email_change_tokens SET consumed_at = now() WHERE entity_id = $1 AND consumed_at IS NULL"#).bind(entity_id).execute(&mut *conn).await.map(|r|r.rows_affected())
    })
}

pub(super) async fn entity_email_mirror(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
) -> Result<EntityEmailMirror, sqlx::Error> {
    on_tx!(conn, |conn| sqlx::query_as::<_, EntityEmailMirror>(
        r#"SELECT attributes, external_id FROM entities WHERE id = $1"#,
    )
    .bind(entity_id)
    .fetch_one(&mut *conn)
    .await)
}

pub(super) async fn email_collision(
    conn: &mut DbTransaction<'_>,
    new_email: &str,
    entity_id: Uuid,
) -> Result<bool, sqlx::Error> {
    on_tx!(conn, |conn| sqlx::query_scalar::<_, bool>(
        r#"SELECT EXISTS (
             SELECT 1 FROM entity_emails
             WHERE lower(email) = lower($1) AND deleted_at IS NULL AND entity_id != $2
         )"#,
    )
    .bind(new_email)
    .bind(entity_id)
    .fetch_one(&mut *conn)
    .await)
}

pub(super) async fn change_canonical_email(
    conn: &mut DbTransaction<'_>,
    email_id: Uuid,
    new_email: &str,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, |conn| {
        sqlx::query(r#"UPDATE entity_emails SET email = $2, verified_at = now(), updated_at = now() WHERE id = $1"#).bind(email_id).bind(new_email).execute(&mut *conn).await.map(|r|r.rows_affected())
    })
}

pub(super) async fn change_password_identifier(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
    new_email: &str,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, |conn| {
        sqlx::query(r#"UPDATE credentials SET identifier = $2 WHERE entity_id = $1 AND kind = 'password' AND status = 'active'"#).bind(entity_id).bind(new_email).execute(&mut *conn).await.map(|r|r.rows_affected())
    })
}

pub(super) async fn change_email_mirror(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
    updated: Value,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, change_email_mirror(entity_id, updated))
}

pub(super) async fn email_change_sessions(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
) -> Result<Vec<Uuid>, sqlx::Error> {
    on_tx!(conn, |conn| sqlx::query_scalar::<_, Uuid>(
        r#"SELECT id FROM sessions WHERE entity_id = $1 AND revoked_at IS NULL"#,
    )
    .bind(entity_id)
    .fetch_all(&mut *conn)
    .await)
}

pub(super) async fn revoke_email_change_sessions(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, |conn| sqlx::query(
        r#"UPDATE sessions SET revoked_at = now() WHERE entity_id = $1 AND revoked_at IS NULL"#,
    )
    .bind(entity_id)
    .execute(&mut *conn)
    .await
    .map(|r| r.rows_affected()))
}

pub(super) struct InsertOauthState<'a> {
    pub(super) client_state: Option<&'a str>,
    pub(super) state_id: Uuid,
    pub(super) name: &'a str,
    pub(super) state_hash: String,
    pub(super) pkce_verifier: &'a str,
    pub(super) nonce: &'a str,
    pub(super) return_to: Option<&'a str>,
    pub(super) expires_at: DateTime<Utc>,
}

pub(super) async fn insert_oauth_state(
    pool: &Database,
    input: InsertOauthState<'_>,
) -> Result<u64, sqlx::Error> {
    on_pool!(pool, insert_oauth_state(input))
}

pub(super) async fn exchange_code(
    pool: &Database,
    code_id: Uuid,
) -> Result<ExchangeCode, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_as::<_, ExchangeCode>(
        r#"SELECT entity_id, secret_hash, expires_at, consumed_at, client_state, email
           FROM auth_exchange_codes
           WHERE id = $1"#,
    )
    .bind(code_id)
    .fetch_one(pool)
    .await)
}

pub(super) async fn consume_exchange_code(
    pool: &Database,
    code_id: Uuid,
) -> Result<u64, sqlx::Error> {
    on_pool!(pool, |pool| {
        sqlx::query(r#"UPDATE auth_exchange_codes SET consumed_at = now() WHERE id = $1 AND consumed_at IS NULL"#).bind(code_id).execute(pool).await.map(|r|r.rows_affected())
    })
}

pub(super) async fn email_verification_status(
    pool: &Database,
    entity_id: Uuid,
) -> Result<EmailVerificationStatus, sqlx::Error> {
    on_pool!(pool, email_verification_status(entity_id))
}

pub(super) async fn canonical_login_identity(
    pool: &Database,
    email: &str,
    tenant_id: Option<Uuid>,
) -> Result<Option<CanonicalLoginIdentity>, sqlx::Error> {
    on_pool!(pool, canonical_login_identity(email, tenant_id))
}

pub(super) async fn password_credential(
    pool: &Database,
    entity_id: Uuid,
    kind: CredentialKind,
    status: CredentialStatus,
    identifier: Option<&str>,
) -> Result<Option<SecretCredential>, sqlx::Error> {
    on_pool!(
        pool,
        password_credential(entity_id, kind, status, identifier)
    )
}

pub(super) async fn shared_key_by_id(
    pool: &Database,
    credential_id: Uuid,
    entity_id: Uuid,
    kind: CredentialKind,
    status: CredentialStatus,
) -> Result<Option<SecretCredential>, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_as::<_, SecretCredential>(
        r#"SELECT c.id, c.secret_hash
           FROM credentials c
           JOIN entities e ON e.id = c.entity_id
           WHERE c.id = $1
             AND c.entity_id = $2
             AND c.kind = $3
             AND c.status = $4
             AND e.kind <> 'human'
             AND (c.expires_at IS NULL OR c.expires_at > now())"#,
    )
    .bind(credential_id)
    .bind(entity_id)
    .bind(kind)
    .bind(status)
    .fetch_optional(pool)
    .await)
}

pub(super) async fn shared_keys_by_digest(
    pool: &Database,
    entity_id: Uuid,
    kind: CredentialKind,
    status: CredentialStatus,
    lookup_hash: &[u8],
) -> Result<Vec<SecretCredential>, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_as::<_, SecretCredential>(
        r#"SELECT c.id, c.secret_hash
           FROM credentials c
           JOIN entities e ON e.id = c.entity_id
           WHERE c.entity_id = $1
             AND c.kind = $2
             AND c.status = $3
             AND c.secret_lookup_hash = $4
             AND e.kind <> 'human'
             AND (c.expires_at IS NULL OR c.expires_at > now())
           ORDER BY c.created_at DESC"#,
    )
    .bind(entity_id)
    .bind(kind)
    .bind(status)
    .bind(lookup_hash)
    .fetch_all(pool)
    .await)
}

pub(super) async fn legacy_shared_keys(
    pool: &Database,
    entity_id: Uuid,
    kind: CredentialKind,
    status: CredentialStatus,
) -> Result<Vec<SecretCredential>, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_as::<_, SecretCredential>(
        r#"SELECT c.id, c.secret_hash
           FROM credentials c
           JOIN entities e ON e.id = c.entity_id
           WHERE c.entity_id = $1
             AND c.kind = $2
             AND c.status = $3
             AND c.secret_lookup_hash IS NULL
             AND e.kind <> 'human'
             AND (c.expires_at IS NULL OR c.expires_at > now())
           ORDER BY c.created_at DESC"#,
    )
    .bind(entity_id)
    .bind(kind)
    .bind(status)
    .fetch_all(pool)
    .await)
}

pub(super) async fn login_entity_in_tenant(
    pool: &Database,
    entity_id: Uuid,
    tenant_id: Uuid,
) -> Result<Option<StoredLoginIdentity>, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_as::<_, StoredLoginIdentity>(
        r#"SELECT id, tenant_id, status
                     FROM entities
                     WHERE id = $1 AND tenant_id = $2 AND deleted_at IS NULL"#,
    )
    .bind(entity_id)
    .bind(tenant_id)
    .fetch_optional(pool)
    .await)
}

pub(super) async fn login_entity_by_id(
    pool: &Database,
    entity_id: Uuid,
) -> Result<Option<StoredLoginIdentity>, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_as::<_, StoredLoginIdentity>(
        r#"SELECT id, tenant_id, status
                         FROM entities
                         WHERE id = $1 AND deleted_at IS NULL"#,
    )
    .bind(entity_id)
    .fetch_optional(pool)
    .await)
}

pub(super) async fn login_entities_by_tenant_name(
    pool: &Database,
    identifier: &str,
    tenant_id: Uuid,
) -> Result<Vec<StoredLoginIdentity>, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_as::<_, StoredLoginIdentity>(
        r#"SELECT id, tenant_id, status
                 FROM entities
                 WHERE name = $1 AND tenant_id = $2 AND deleted_at IS NULL"#,
    )
    .bind(identifier)
    .bind(tenant_id)
    .fetch_all(pool)
    .await)
}

pub(super) async fn login_entities_by_name(
    pool: &Database,
    identifier: &str,
) -> Result<Vec<StoredLoginIdentity>, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_as::<_, StoredLoginIdentity>(
        r#"SELECT id, tenant_id, status
                 FROM entities
                 WHERE name = $1 AND deleted_at IS NULL
                 LIMIT 2"#,
    )
    .bind(identifier)
    .fetch_all(pool)
    .await)
}

pub(super) async fn login_entities_by_alias(
    pool: &Database,
    alias: String,
    tenant_id: Uuid,
) -> Result<Vec<StoredLoginIdentity>, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_as::<_, StoredLoginIdentity>(
        r#"SELECT id, tenant_id, status
                 FROM entities
                 WHERE lower(alias) = $1 AND tenant_id = $2 AND deleted_at IS NULL"#,
    )
    .bind(alias)
    .bind(tenant_id)
    .fetch_all(pool)
    .await)
}

pub(super) async fn login_tenant_by_id(
    pool: &Database,
    tenant_id: Uuid,
) -> Result<Option<StoredTenant>, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_as::<_, StoredTenant>(
        r#"SELECT id, status FROM tenants WHERE id = $1 AND deleted_at IS NULL"#,
    )
    .bind(tenant_id)
    .fetch_optional(pool)
    .await)
}

pub(super) async fn login_tenant_by_alias(
    pool: &Database,
    tenant_alias: String,
) -> Result<Option<StoredTenant>, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_as::<_, StoredTenant>(
        r#"SELECT id, status
                 FROM tenants
                 WHERE lower(alias) = $1 AND deleted_at IS NULL"#,
    )
    .bind(tenant_alias)
    .fetch_optional(pool)
    .await)
}

pub(super) async fn insert_email_token(
    conn: &mut DbTransaction<'_>,
    token_id: Uuid,
    entity_id: Uuid,
    email_id: Uuid,
    token_hash: String,
    expires_at: DateTime<Utc>,
) -> Result<u64, sqlx::Error> {
    on_tx!(
        conn,
        insert_email_token(token_id, entity_id, email_id, token_hash, expires_at)
    )
}

pub(super) async fn oauth_state(
    pool: &Database,
    state_id: Uuid,
    provider: &str,
) -> Result<StoredOAuthState, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_as::<_, StoredOAuthState>(
        r#"SELECT state_hash, pkce_verifier, nonce, return_to, expires_at, consumed_at, client_state
           FROM oauth_login_states
           WHERE id = $1 AND provider = $2"#,
    )
    .bind(state_id)
    .bind(provider)
    .fetch_one(pool)
    .await)
}

pub(super) async fn consume_oauth_state(
    pool: &Database,
    state_id: Uuid,
) -> Result<u64, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query(
        r#"UPDATE oauth_login_states SET consumed_at = now() WHERE id = $1 AND consumed_at IS NULL"#
    )
    .bind(state_id)
    .execute(pool)
    .await
    .map(|r| r.rows_affected()))
}

/// The picture the entity's most recently refreshed provider identity offered.
pub(super) async fn latest_oauth_picture(
    pool: &Database,
    entity_id: Uuid,
) -> Result<Option<String>, sqlx::Error> {
    on_pool!(pool, latest_oauth_picture(entity_id))
}

pub(super) async fn linked_oauth_entity(
    conn: &mut DbTransaction<'_>,
    provider: &str,
    subject: &str,
) -> Result<Option<OAuthEntity>, sqlx::Error> {
    on_tx!(conn, |conn| sqlx::query_as::<_, OAuthEntity>(
        r#"SELECT entity_id FROM oauth_identities WHERE provider = $1 AND subject = $2"#,
    )
    .bind(provider)
    .bind(subject)
    .fetch_optional(&mut *conn)
    .await)
}

pub(super) async fn update_oauth_identity(
    conn: &mut DbTransaction<'_>,
    provider: &str,
    subject: &str,
    email: &str,
    profile: Value,
) -> Result<u64, sqlx::Error> {
    on_tx!(
        conn,
        update_oauth_identity(provider, subject, email, profile)
    )
}

pub(super) async fn lock_oauth_email(
    conn: &mut DbTransaction<'_>,
    email: &str,
) -> Result<Option<OAuthEmail>, sqlx::Error> {
    on_tx!(conn, lock_oauth_email(email))
}

pub(super) async fn oauth_entity_name_taken(
    conn: &mut DbTransaction<'_>,
    name: &str,
) -> Result<bool, sqlx::Error> {
    on_tx!(conn, |conn| sqlx::query_scalar::<_, i64>(
        r#"SELECT COUNT(*) FROM entities
           WHERE name = $1 AND tenant_id IS NULL AND deleted_at IS NULL"#,
    )
    .bind(name)
    .fetch_one(&mut *conn)
    .await
    .map(|count| count > 0))
}

pub(super) async fn insert_oauth_entity(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
    kind: EntityKind,
    name: &str,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, insert_oauth_entity(entity_id, kind, name))
}

pub(super) async fn insert_verified_oauth_email(
    conn: &mut DbTransaction<'_>,
    email_id: Uuid,
    entity_id: Uuid,
    email: &str,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, |conn| sqlx::query(
        r#"INSERT INTO entity_emails (id, entity_id, email, verified_at)
                   VALUES ($1, $2, $3, now())"#,
    )
    .bind(email_id)
    .bind(entity_id)
    .bind(email)
    .execute(&mut *conn)
    .await
    .map(|r| r.rows_affected()))
}

pub(super) struct InsertOauthIdentity<'a> {
    pub(super) id: Uuid,
    pub(super) entity_id: Uuid,
    pub(super) provider: &'a str,
    pub(super) subject: &'a str,
    pub(super) email: &'a str,
    pub(super) profile: Value,
}

pub(super) async fn insert_oauth_identity(
    conn: &mut DbTransaction<'_>,
    input: InsertOauthIdentity<'_>,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, insert_oauth_identity(input))
}

pub(super) async fn insert_exchange_code(
    conn: &mut DbTransaction<'_>,
    code_id: Uuid,
    entity_id: Uuid,
    code_hash: String,
    expires_at: DateTime<Utc>,
    client_state: Option<&str>,
    email: Option<&str>,
) -> Result<u64, sqlx::Error> {
    on_tx!(
        conn,
        insert_exchange_code(
            code_id,
            entity_id,
            code_hash,
            expires_at,
            client_state,
            email
        )
    )
}

pub(super) async fn active_password_hashes(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
    kind: CredentialKind,
    status: CredentialStatus,
) -> Result<Vec<PasswordHashRecord>, sqlx::Error> {
    on_tx!(conn, |conn| sqlx::query_as::<_, PasswordHashRecord>(
        r#"SELECT secret_hash
           FROM credentials
           WHERE entity_id = $1
             AND kind = $2
             AND status = $3"#,
    )
    .bind(entity_id)
    .bind(kind)
    .bind(status)
    .fetch_all(&mut *conn)
    .await)
}

pub(super) async fn password_identifier(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
) -> Result<Option<String>, sqlx::Error> {
    on_tx!(conn, |conn| sqlx::query_scalar::<_, String>(
        r#"SELECT email
           FROM entity_emails
           WHERE entity_id = $1 AND deleted_at IS NULL
           ORDER BY verified_at DESC NULLS LAST, created_at DESC
           LIMIT 1"#,
    )
    .bind(entity_id)
    .fetch_optional(&mut *conn)
    .await)
}

pub(super) async fn revoke_unmanaged_passwords(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
    kind: CredentialKind,
    status: CredentialStatus,
    status4: CredentialStatus,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, |conn| sqlx::query(
        r#"UPDATE credentials
           SET status = $3
           WHERE entity_id = $1
             AND kind = $2
             AND status = $4
             AND managed_by IS DISTINCT FROM 'config'"#,
    )
    .bind(entity_id)
    .bind(kind)
    .bind(status)
    .bind(status4)
    .execute(&mut *conn)
    .await
    .map(|r| r.rows_affected()))
}

pub(super) async fn insert_changed_password(
    conn: &mut DbTransaction<'_>,
    id: Uuid,
    entity_id: Uuid,
    kind: CredentialKind,
    identifier: Option<String>,
    hash: String,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, |conn| sqlx::query(
        r#"INSERT INTO credentials (id, entity_id, kind, identifier, secret_hash)
           VALUES ($1, $2, $3, $4, $5)"#,
    )
    .bind(id)
    .bind(entity_id)
    .bind(kind)
    .bind(identifier)
    .bind(hash)
    .execute(&mut *conn)
    .await
    .map(|r| r.rows_affected()))
}

pub(super) struct InsertSharedKey<'a> {
    pub(super) cred_id: Uuid,
    pub(super) entity_id: Uuid,
    pub(super) kind: CredentialKind,
    pub(super) hash: String,
    pub(super) ciphertext: Vec<u8>,
    pub(super) nonce: Vec<u8>,
    pub(super) key_encryption_key_id: &'a str,
    pub(super) encryption_algorithm: &'a str,
    pub(super) lookup_hash: Vec<u8>,
    pub(super) expires_at: Option<DateTime<Utc>>,
    pub(super) metadata: Value,
}

pub(super) async fn insert_shared_key(
    conn: &mut DbTransaction<'_>,
    input: InsertSharedKey<'_>,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, insert_shared_key(input))
}

pub(super) async fn lock_managed_credential(
    conn: &mut DbTransaction<'_>,
    entity_id: Uuid,
    kind: CredentialKind,
) -> Result<Option<Uuid>, sqlx::Error> {
    on_tx!(conn, |conn, locking| {
        sqlx::query_scalar::<_, Uuid>(&format!(
            r#"SELECT id
           FROM credentials
           WHERE entity_id = $1
             AND kind = $2
             AND status = 'active'
             AND managed_by = 'config'
           ORDER BY id
           LIMIT 1
           {}"#,
            locking("FOR UPDATE")
        ))
        .bind(entity_id)
        .bind(kind)
        .fetch_optional(&mut *conn)
        .await
    })
}

pub(super) async fn reveal_shared_key(
    pool: &Database,
    credential_id: Uuid,
    entity_id: Uuid,
    kind: CredentialKind,
) -> Result<RecoverableSharedKey, sqlx::Error> {
    on_pool!(pool, reveal_shared_key(credential_id, entity_id, kind))
}

pub(super) async fn lock_credential_owner(
    conn: &mut DbTransaction<'_>,
    cred_id: Uuid,
    entity_id: Uuid,
) -> Result<Option<(String, Option<String>)>, sqlx::Error> {
    on_tx!(conn, |conn, locking| {
        sqlx::query_as::<_, (String, Option<String>)>(&format!(
            r#"SELECT kind, managed_by FROM credentials
         WHERE id = $1 AND entity_id = $2
         {}"#,
            locking("FOR UPDATE")
        ))
        .bind(cred_id)
        .bind(entity_id)
        .fetch_optional(&mut *conn)
        .await
    })
}

pub(super) async fn revoke_credential(
    conn: &mut DbTransaction<'_>,
    cred_id: Uuid,
    entity_id: Uuid,
) -> Result<u64, sqlx::Error> {
    on_tx!(conn, revoke_credential(cred_id, entity_id))
}

pub(super) async fn credentials(
    pool: &Database,
    entity_id: Uuid,
) -> Result<Vec<CredentialSummary>, sqlx::Error> {
    on_pool!(pool, |pool| sqlx::query_as::<_, CredentialSummary>(
        r#"SELECT id, kind, identifier, status, expires_at, created_at, managed_by
         FROM credentials
         WHERE entity_id = $1
         ORDER BY created_at DESC"#,
    )
    .bind(entity_id)
    .fetch_all(pool)
    .await)
}
