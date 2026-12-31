use super::*;

pub(super) async fn recent_failed_logins(
    pool: &sqlx::SqlitePool,
    identifier: &str,
    tenant_id: Option<Uuid>,
    window_seconds: String,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar::<_, i64>(
        r#"SELECT COUNT(*)
           FROM auth_login_attempts
           WHERE identifier = $1
             AND (($2 IS NULL AND tenant_id IS NULL) OR tenant_id = $2)
             AND success = FALSE
             AND created_at >= atom_ts_add(now(), -(CAST($3 AS REAL) * 1))"#,
    )
    .bind(identifier)
    .bind(tenant_id)
    .bind(window_seconds)
    .fetch_one(pool)
    .await
}

pub(super) async fn delete_old_login_attempts(
    pool: &sqlx::SqlitePool,
    window_seconds: String,
    limit: i64,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        r#"DELETE FROM auth_login_attempts
           WHERE id IN (
               SELECT id FROM auth_login_attempts
               WHERE created_at < atom_ts_add(now(), -(CAST($1 AS REAL) * 1))
               ORDER BY created_at LIMIT $2)"#,
    )
    .bind(window_seconds)
    .bind(limit)
    .execute(pool)
    .await
    .map(|r| r.rows_affected())
}

pub(super) async fn delete_old_sign_ins(
    pool: &sqlx::SqlitePool,
    before: DateTime<Utc>,
    limit: i64,
) -> Result<u64, sqlx::Error> {
    let before = before.to_rfc3339_opts(chrono::SecondsFormat::Micros, true);
    let mut most = 0;
    for delete in super::ran_out!("") {
        let done = sqlx::query(delete).bind(&before).bind(limit).execute(pool);
        most = most.max(done.await?.rows_affected());
    }
    Ok(most)
}

pub(super) async fn insert_signup_entity(
    conn: &mut sqlx::SqliteConnection,
    entity_id: Uuid,
    kind: EntityKind,
    name: &str,
    attributes: &Value,
) -> Result<u64, sqlx::Error> {
    // A write through the `entities` view counts no changed rows on SQLite
    // (its triggers do the writing); count what it returns instead.
    sqlx::query(
        r#"INSERT INTO entities (id, kind, name, tenant_id, attributes)
           VALUES ($1, $2, $3, NULL, $4)
           RETURNING id"#,
    )
    .bind(entity_id)
    .bind(kind)
    .bind(name)
    .bind(attributes.to_string())
    .fetch_all(&mut *conn)
    .await
    .map(|rows| rows.len() as u64)
}

pub(super) async fn insert_verification_token(
    pool: &sqlx::SqlitePool,
    token_id: Uuid,
    entity_id: Uuid,
    email_id: Uuid,
    token_hash: String,
    expires_at: DateTime<Utc>,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        r#"INSERT INTO email_verification_tokens
             (id, entity_id, email_id, secret_hash, expires_at)
           VALUES ($1, $2, $3, $4, $5)"#,
    )
    .bind(token_id)
    .bind(entity_id)
    .bind(email_id)
    .bind(token_hash)
    .bind(expires_at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))
    .execute(pool)
    .await
    .map(|r| r.rows_affected())
}

pub(super) async fn insert_password_reset_token(
    pool: &sqlx::SqlitePool,
    token_id: Uuid,
    entity_id: Uuid,
    email_id: Uuid,
    token_hash: String,
    expires_at: DateTime<Utc>,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        r#"INSERT INTO password_reset_tokens
             (id, entity_id, email_id, secret_hash, expires_at)
           VALUES ($1, $2, $3, $4, $5)"#,
    )
    .bind(token_id)
    .bind(entity_id)
    .bind(email_id)
    .bind(token_hash)
    .bind(expires_at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))
    .execute(pool)
    .await
    .map(|r| r.rows_affected())
}

pub(super) async fn revoke_other_sessions(
    conn: &mut sqlx::SqliteConnection,
    entity_id: Uuid,
    keep: Option<Uuid>,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        r#"UPDATE sessions SET revoked_at = now()
           WHERE entity_id = $1 AND revoked_at IS NULL AND ($2 IS NULL OR id <> $2)"#,
    )
    .bind(entity_id)
    .bind(keep)
    .execute(&mut *conn)
    .await
    .map(|r| r.rows_affected())
}

pub(super) async fn insert_email_change(
    conn: &mut sqlx::SqliteConnection,
    input: InsertEmailChange<'_>,
) -> Result<u64, sqlx::Error> {
    let InsertEmailChange {
        token_id,
        entity_id,
        session_id,
        current_email,
        new_email,
        token_hash,
        expires_at,
    } = input;
    sqlx::query(
        r#"INSERT INTO email_change_tokens
             (id, entity_id, session_id, current_email, new_email, secret_hash, expires_at)
           VALUES ($1, $2, $3, $4, $5, $6, $7)"#,
    )
    .bind(token_id)
    .bind(entity_id)
    .bind(session_id)
    .bind(current_email)
    .bind(new_email)
    .bind(token_hash)
    .bind(expires_at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))
    .execute(&mut *conn)
    .await
    .map(|r| r.rows_affected())
}

pub(super) async fn change_email_mirror(
    conn: &mut sqlx::SqliteConnection,
    entity_id: Uuid,
    updated: Value,
) -> Result<u64, sqlx::Error> {
    // A write through the `entities` view counts no changed rows on SQLite
    // (its triggers do the writing); count what it returns instead.
    sqlx::query(
        r#"UPDATE entities SET attributes = $2, updated_at = now() WHERE id = $1
           RETURNING id"#,
    )
    .bind(entity_id)
    .bind(updated.to_string())
    .fetch_all(&mut *conn)
    .await
    .map(|rows| rows.len() as u64)
}

pub(super) async fn insert_oauth_state(
    pool: &sqlx::SqlitePool,
    input: InsertOauthState<'_>,
) -> Result<u64, sqlx::Error> {
    let InsertOauthState {
        state_id,
        name,
        state_hash,
        pkce_verifier,
        nonce,
        return_to,
        expires_at,
        client_state,
    } = input;
    sqlx::query(
        r#"INSERT INTO oauth_login_states
             (id, provider, state_hash, pkce_verifier, nonce, return_to, expires_at, client_state)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8)"#,
    )
    .bind(state_id)
    .bind(name)
    .bind(state_hash)
    .bind(pkce_verifier)
    .bind(nonce)
    .bind(return_to)
    .bind(expires_at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))
    .bind(client_state)
    .execute(pool)
    .await
    .map(|r| r.rows_affected())
}

pub(super) async fn email_verification_status(
    pool: &sqlx::SqlitePool,
    entity_id: Uuid,
) -> Result<EmailVerificationStatus, sqlx::Error> {
    sqlx::query_as::<_, EmailVerificationStatus>(
        r#"SELECT COUNT(*) AS email_count,
                  COALESCE(max(verified_at IS NOT NULL), false) AS any_verified
           FROM entity_emails
           WHERE entity_id = $1"#,
    )
    .bind(entity_id)
    .fetch_one(pool)
    .await
}

pub(super) async fn canonical_login_identity(
    pool: &sqlx::SqlitePool,
    email: &str,
    tenant_id: Option<Uuid>,
) -> Result<Option<CanonicalLoginIdentity>, sqlx::Error> {
    sqlx::query_as::<_, CanonicalLoginIdentity>(
        r#"SELECT e.id, e.tenant_id, e.status, ee.verified_at
           FROM entity_emails ee
           JOIN entities e ON e.id = ee.entity_id
           WHERE lower(ee.email) = lower($1)
             AND ee.deleted_at IS NULL
             AND e.deleted_at IS NULL
             AND ($2 IS NULL OR e.tenant_id = $2)"#,
    )
    .bind(email)
    .bind(tenant_id)
    .fetch_optional(pool)
    .await
}

pub(super) async fn password_credential(
    pool: &sqlx::SqlitePool,
    entity_id: Uuid,
    kind: CredentialKind,
    status: CredentialStatus,
    identifier: Option<&str>,
) -> Result<Option<SecretCredential>, sqlx::Error> {
    sqlx::query_as::<_, SecretCredential>(
        r#"SELECT id, secret_hash
           FROM credentials
           WHERE entity_id = $1
             AND kind = $2
             AND status = $3
             AND ($4 IS NULL OR identifier = $4 OR identifier IS NULL)
           ORDER BY
             CASE
               WHEN $4 IS NOT NULL AND identifier = $4 THEN 0
               WHEN identifier IS NULL THEN 1
               ELSE 2
             END,
             created_at DESC
           LIMIT 1"#,
    )
    .bind(entity_id)
    .bind(kind)
    .bind(status)
    .bind(identifier)
    .fetch_optional(pool)
    .await
}

pub(super) async fn insert_email_token(
    conn: &mut sqlx::SqliteConnection,
    token_id: Uuid,
    entity_id: Uuid,
    email_id: Uuid,
    token_hash: String,
    expires_at: DateTime<Utc>,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        r#"INSERT INTO email_verification_tokens
             (id, entity_id, email_id, secret_hash, expires_at)
           VALUES ($1, $2, $3, $4, $5)"#,
    )
    .bind(token_id)
    .bind(entity_id)
    .bind(email_id)
    .bind(token_hash)
    .bind(expires_at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))
    .execute(&mut *conn)
    .await
    .map(|r| r.rows_affected())
}

pub(super) async fn latest_oauth_picture(
    pool: &sqlx::SqlitePool,
    entity_id: Uuid,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar::<_, Option<String>>(
        r#"SELECT json_extract(profile, '$.picture') FROM oauth_identities
           WHERE entity_id = $1
           ORDER BY updated_at DESC
           LIMIT 1"#,
    )
    .bind(entity_id)
    .fetch_optional(pool)
    .await
    .map(Option::flatten)
}

pub(super) async fn update_oauth_identity(
    conn: &mut sqlx::SqliteConnection,
    provider: &str,
    subject: &str,
    email: &str,
    profile: Value,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        r#"UPDATE oauth_identities
               SET email = $3, email_verified = true,
                   profile = CASE WHEN json_extract($4, '$.name') IS NULL
                       THEN json_set($4, '$.name', json_extract(profile, '$.name'))
                       ELSE $4 END,
                   updated_at = now()
               WHERE provider = $1 AND subject = $2"#,
    )
    .bind(provider)
    .bind(subject)
    .bind(email)
    .bind(profile.to_string())
    .execute(&mut *conn)
    .await
    .map(|r| r.rows_affected())
}

pub(super) async fn lock_oauth_email(
    conn: &mut sqlx::SqliteConnection,
    email: &str,
) -> Result<Option<OAuthEmail>, sqlx::Error> {
    sqlx::query_as::<_, OAuthEmail>(
        r#"SELECT ee.entity_id, ee.verified_at
         FROM entity_emails ee
         JOIN entities e ON e.id = ee.entity_id
         WHERE lower(ee.email) = lower($1) AND ee.deleted_at IS NULL"#,
    )
    .bind(email)
    .fetch_optional(&mut *conn)
    .await
}

pub(super) async fn insert_oauth_entity(
    conn: &mut sqlx::SqliteConnection,
    entity_id: Uuid,
    kind: EntityKind,
    name: &str,
) -> Result<u64, sqlx::Error> {
    // A write through the `entities` view counts no changed rows on SQLite
    // (its triggers do the writing); count what it returns instead.
    sqlx::query(
        r#"INSERT INTO entities (id, kind, name, tenant_id, attributes)
                   VALUES ($1, $2, $3, NULL, '{}')
           RETURNING id"#,
    )
    .bind(entity_id)
    .bind(kind)
    .bind(name)
    .fetch_all(&mut *conn)
    .await
    .map(|rows| rows.len() as u64)
}

pub(super) async fn insert_oauth_identity(
    conn: &mut sqlx::SqliteConnection,
    input: InsertOauthIdentity<'_>,
) -> Result<u64, sqlx::Error> {
    let InsertOauthIdentity {
        id,
        entity_id,
        provider,
        subject,
        email,
        profile,
    } = input;
    sqlx::query(
        r#"INSERT INTO oauth_identities
             (id, entity_id, provider, subject, email, email_verified, profile)
           VALUES ($1, $2, $3, $4, $5, true, $6)"#,
    )
    .bind(id)
    .bind(entity_id)
    .bind(provider)
    .bind(subject)
    .bind(email)
    .bind(profile.to_string())
    .execute(&mut *conn)
    .await
    .map(|r| r.rows_affected())
}

pub(super) async fn insert_exchange_code(
    conn: &mut sqlx::SqliteConnection,
    code_id: Uuid,
    entity_id: Uuid,
    code_hash: String,
    expires_at: DateTime<Utc>,
    client_state: Option<&str>,
    email: Option<&str>,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        r#"INSERT INTO auth_exchange_codes (id, entity_id, secret_hash, expires_at, client_state, email)
           VALUES ($1, $2, $3, $4, $5, $6)"#,
    )
    .bind(code_id)
    .bind(entity_id)
    .bind(code_hash)
    .bind(expires_at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))
    .bind(client_state)
    .bind(email)
    .execute(&mut *conn)
    .await
    .map(|r| r.rows_affected())
}

pub(super) async fn insert_shared_key(
    conn: &mut sqlx::SqliteConnection,
    input: InsertSharedKey<'_>,
) -> Result<u64, sqlx::Error> {
    let InsertSharedKey {
        cred_id,
        entity_id,
        kind,
        hash,
        ciphertext,
        nonce,
        key_encryption_key_id,
        encryption_algorithm,
        lookup_hash,
        expires_at,
        metadata,
    } = input;
    sqlx::query(
        r#"INSERT INTO credentials
             (id, entity_id, kind, secret_hash,
              secret_ciphertext, secret_nonce, secret_key_id, secret_enc_alg,
              secret_lookup_hash, expires_at, metadata)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)"#,
    )
    .bind(cred_id)
    .bind(entity_id)
    .bind(kind)
    .bind(hash)
    .bind(ciphertext)
    .bind(nonce)
    .bind(key_encryption_key_id)
    .bind(encryption_algorithm)
    .bind(lookup_hash)
    .bind(expires_at.map(|v| v.to_rfc3339_opts(chrono::SecondsFormat::Micros, true)))
    .bind(metadata.to_string())
    .execute(&mut *conn)
    .await
    .map(|r| r.rows_affected())
}

pub(super) async fn reveal_shared_key(
    pool: &sqlx::SqlitePool,
    credential_id: Uuid,
    entity_id: Uuid,
    kind: CredentialKind,
) -> Result<RecoverableSharedKey, sqlx::Error> {
    // Match PostgreSQL's FOR SHARE: wait for an in-flight bootstrap stamp
    // before checking ownership and reading the encrypted secret. A plain
    // WAL snapshot could otherwise reveal the pre-stamp credential.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let row = sqlx::query_as::<_, RecoverableSharedKey>(
        r#"SELECT c.expires_at,
                  c.status,
                  c.secret_hash,
                  c.secret_ciphertext,
                  c.secret_nonce,
                  e.status AS entity_status,
                  t.status AS tenant_status
           FROM credentials c
           JOIN entities e ON e.id = c.entity_id
           LEFT JOIN tenants t ON t.id = e.tenant_id
           WHERE c.id = $1
             AND c.entity_id = $2
             AND c.kind = $3
             AND c.managed_by IS NULL
             AND e.kind <> 'human'
             AND e.deleted_at IS NULL
             AND (t.id IS NULL OR t.deleted_at IS NULL)"#,
    )
    .bind(credential_id)
    .bind(entity_id)
    .bind(kind)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(row)
}

pub(super) async fn revoke_credential(
    conn: &mut sqlx::SqliteConnection,
    cred_id: Uuid,
    entity_id: Uuid,
) -> Result<u64, sqlx::Error> {
    sqlx::query(r#"UPDATE credentials
           SET status = 'revoked',
               metadata = atom_json_merge(atom_json_remove(atom_json_remove(metadata, 'revoked_at'), 'revocation_reason'), json_object(
                              'revoked_at', now(),
                              'revocation_reason', 'manual'
                          ))
           WHERE id = $1 AND entity_id = $2"#).bind(cred_id).bind(entity_id).execute(&mut *conn).await.map(|r|r.rows_affected())
}
