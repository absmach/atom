//! DB-gated tests for rotating refresh tokens (issue #100): issuance at
//! login, rotation, replay detection, lifecycle interaction, concurrency,
//! and cleanup.
//!
//! Run with:
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m51_refresh_tokens -- --ignored
//! ```

use crate::common;

use atom::db::Database;
use atom::{
    auth::{authenticate_token, parse_refresh_token, JwtSigner},
    config::Config,
    identity::{refresh_tokens, repo as identity_repo, service as identity_service},
    keys::{self, ActiveKeys},
    models::{entity::CreateEntity, enums::EntityKind, tenant::CreateTenant},
    state::AppState,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde_json::json;
use uuid::Uuid;

const SECRET: &str = "dev1_key";

fn slug(prefix: &str) -> String {
    let id = Uuid::new_v4().simple().to_string();
    format!("{prefix}-{}", &id[..12])
}

/// Decodes a JWT's `exp` claim without verifying the signature — enough to
/// compare a response's advertised expiry against what the token itself
/// actually carries.
fn jwt_exp(token: &str) -> chrono::DateTime<chrono::Utc> {
    let payload = token.split('.').nth(1).expect("jwt has a payload segment");
    let decoded = URL_SAFE_NO_PAD.decode(payload).expect("decode jwt payload");
    let claims: serde_json::Value = serde_json::from_slice(&decoded).expect("parse jwt claims");
    let exp = claims["exp"].as_i64().expect("exp claim");
    chrono::DateTime::from_timestamp(exp, 0).expect("valid exp timestamp")
}

/// `Config::for_tests()` with refresh tokens enabled and (by default) a
/// short access-token TTL, so tests can cheaply exercise "refresh past JWT
/// expiry" with a short sleep rather than a real 3600s wait.
fn refresh_enabled_config(access_token_expiry_secs: u64, refresh_token_expiry_secs: u64) -> Config {
    let mut cfg = Config::for_tests();
    cfg.refresh_tokens.enabled = true;
    cfg.refresh_tokens.access_token_expiry_secs = access_token_expiry_secs;
    cfg.refresh_tokens.refresh_token_expiry_secs = refresh_token_expiry_secs;
    cfg
}

async fn active_keys(pool: &Database) -> ActiveKeys {
    keys::rotate(pool, &Config::for_tests().signing_keys)
        .await
        .expect("rotate signing key")
}

async fn make_tenant(pool: &Database) -> Uuid {
    atom::tenants::repo::create_tenant(
        pool,
        CreateTenant {
            id: None,
            name: slug("tenant"),
            alias: Some(slug("dom")),
            tags: vec![],
            attributes: json!({}),
        },
        None,
    )
    .await
    .expect("create tenant")
    .id
}

/// A device entity with a password credential — mirrors `tests/m23_authenticate_credential.rs`'s
/// `make_device`, avoiding any email-verification path so login always
/// succeeds regardless of `dev_allow_unverified_email_login`.
async fn make_device(pool: &Database, tenant_id: Uuid) -> (Uuid, String) {
    let name = slug("dev");
    let device = identity_repo::create_entity(
        pool,
        CreateEntity {
            id: None,
            kind: Some(EntityKind::Device),
            name: name.clone(),
            alias: Some(slug("meter")),
            external_id: None,
            tenant_id: Some(tenant_id),
            attributes: json!({}),
        },
    )
    .await
    .expect("create device");
    identity_service::create_password(pool, device.id, SECRET)
        .await
        .expect("create password");
    (device.id, name)
}

async fn login(
    pool: &Database,
    keys: &ActiveKeys,
    cfg: &Config,
    identifier: &str,
) -> atom::models::session::LoginResponse {
    identity_service::login_password(pool, cfg, &keys.primary, identifier, SECRET)
        .await
        .expect("login")
}

async fn active_refresh_token_count(pool: &Database, session_id: Uuid) -> i64 {
    crate::common::db::query_scalar("SELECT COUNT(*) FROM refresh_tokens WHERE session_id = $1 AND consumed_at IS NULL AND revoked_at IS NULL")
    .bind(session_id)
    .fetch_one(pool)
    .await
    .expect("count active refresh tokens")
}

async fn session_revoked(pool: &Database, session_id: Uuid) -> bool {
    let revoked_at: Option<chrono::DateTime<chrono::Utc>> =
        crate::common::db::query_scalar("SELECT revoked_at FROM sessions WHERE id = $1")
            .bind(session_id)
            .fetch_one(pool)
            .await
            .expect("session row");
    revoked_at.is_some()
}

#[tokio::test]
#[ignore]
async fn login_with_refresh_disabled_omits_refresh_fields_and_keeps_token_alias() {
    let pool = common::pool().await;
    let keys = active_keys(&pool).await;
    let cfg = Config::for_tests();
    assert!(!cfg.refresh_tokens.enabled);

    let (_, name) = make_device(&pool, make_tenant(&pool).await).await;
    let response = login(&pool, &keys, &cfg, &name).await;

    assert!(response.refresh_token.is_none());
    assert!(response.refresh_token_expires_at.is_none());
    assert_eq!(response.token, response.access_token);
    assert_eq!(response.expires_at, response.access_token_expires_at);

    assert_eq!(
        active_refresh_token_count(&pool, response.session_id).await,
        0,
        "disabled feature must create no refresh-token rows for this session"
    );
}

#[tokio::test]
#[ignore]
async fn login_with_refresh_enabled_returns_one_active_refresh_token() {
    let pool = common::pool().await;
    let keys = active_keys(&pool).await;
    let cfg = refresh_enabled_config(3600, 2_592_000);

    let (_, name) = make_device(&pool, make_tenant(&pool).await).await;
    let response = login(&pool, &keys, &cfg, &name).await;

    assert_eq!(response.token, response.access_token);
    let refresh_token = response.refresh_token.expect("refresh token issued");
    assert!(refresh_token.starts_with("atom_rt_"));
    // Two independent `Utc::now()` calls (one for the access-token expiry,
    // one — inside `create_session_in_tx` — for the family deadline), so
    // compare with a generous tolerance rather than exact equality.
    let expected_family_deadline =
        response.expires_at + chrono::Duration::seconds(2_592_000 - 3600);
    let actual_family_deadline = response.refresh_token_expires_at.expect("deadline");
    assert!(
        (actual_family_deadline - expected_family_deadline)
            .num_seconds()
            .abs()
            <= 5
    );
    assert_eq!(
        active_refresh_token_count(&pool, response.session_id).await,
        1
    );

    let (_, secret_bytes) = parse_refresh_token(&refresh_token).expect("parse issued token");
    let secret_hash: Vec<u8> = crate::common::db::query_scalar(
        "SELECT secret_hash FROM refresh_tokens WHERE session_id = $1",
    )
    .bind(response.session_id)
    .fetch_one(&pool)
    .await
    .expect("secret_hash column");
    assert_eq!(secret_hash.len(), 32, "HMAC-SHA256 digest length");
    assert_ne!(
        secret_hash,
        secret_bytes.to_vec(),
        "the raw secret must never be stored — only its keyed digest"
    );
}

#[tokio::test]
#[ignore]
async fn exchange_rotates_the_token_and_works_after_access_jwt_expiry() {
    let pool = common::pool().await;
    let keys = active_keys(&pool).await;
    let cfg = refresh_enabled_config(1, 3600);
    let signer = JwtSigner::from_key(&keys.primary).expect("signer");

    let (_, name) = make_device(&pool, make_tenant(&pool).await).await;
    let login_response = login(&pool, &keys, &cfg, &name).await;
    let original_refresh = login_response.refresh_token.clone().expect("refresh token");

    // Let the 1-second access JWT actually expire — the whole point of the
    // feature is that the refresh exchange does not need it to still be valid.
    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;

    let pair =
        identity_service::exchange_refresh_token(&pool, &cfg, &signer, None, &original_refresh)
            .await
            .expect("exchange succeeds after access JWT expiry");

    assert_eq!(pair.entity_id, login_response.entity_id);
    assert_eq!(pair.session_id, login_response.session_id);
    assert_ne!(pair.refresh_token, original_refresh);
    assert_eq!(
        pair.refresh_token_expires_at,
        login_response.refresh_token_expires_at.expect("deadline")
    );

    // Exactly one linked replacement, and the original is gone from the
    // active set (consumed, not deleted — retained for replay detection).
    assert_eq!(
        active_refresh_token_count(&pool, login_response.session_id).await,
        1
    );
    let (original_id, _) = parse_refresh_token(&original_refresh).expect("parse original");
    let (consumed_at, replaced_by): (Option<chrono::DateTime<chrono::Utc>>, Option<Uuid>) =
        crate::common::db::query_as(
            "SELECT consumed_at, replaced_by FROM refresh_tokens WHERE id = $1",
        )
        .bind(original_id)
        .fetch_one(&pool)
        .await
        .expect("original row still present");
    assert!(consumed_at.is_some());
    let (new_id, _) = parse_refresh_token(&pair.refresh_token).expect("parse new token");
    assert_eq!(replaced_by, Some(new_id));

    // The previous refresh token is now unusable.
    let reuse =
        identity_service::exchange_refresh_token(&pool, &cfg, &signer, None, &original_refresh)
            .await
            .expect_err("consumed token must be rejected");
    assert!(reuse.to_string().contains("invalid refresh token"));
}

#[tokio::test]
#[ignore]
async fn reuse_of_a_consumed_token_revokes_the_session_and_its_live_descendant() {
    let pool = common::pool().await;
    let keys = active_keys(&pool).await;
    let cfg = refresh_enabled_config(3600, 7200);
    let signer = JwtSigner::from_key(&keys.primary).expect("signer");

    let (_, name) = make_device(&pool, make_tenant(&pool).await).await;
    let login_response = login(&pool, &keys, &cfg, &name).await;
    let original_refresh = login_response.refresh_token.expect("refresh token");

    let pair =
        identity_service::exchange_refresh_token(&pool, &cfg, &signer, None, &original_refresh)
            .await
            .expect("first exchange succeeds");
    assert!(!session_revoked(&pool, login_response.session_id).await);

    // Replay the already-consumed original: this must revoke the whole
    // family, including the token the exchange above just minted.
    let replay =
        identity_service::exchange_refresh_token(&pool, &cfg, &signer, None, &original_refresh)
            .await
            .expect_err("replay must be rejected");
    assert!(replay.to_string().contains("invalid refresh token"));
    assert!(session_revoked(&pool, login_response.session_id).await);
    assert_eq!(
        active_refresh_token_count(&pool, login_response.session_id).await,
        0
    );

    let descendant_dead =
        identity_service::exchange_refresh_token(&pool, &cfg, &signer, None, &pair.refresh_token)
            .await
            .expect_err("the winner's replacement must also be dead now");
    assert!(descendant_dead
        .to_string()
        .contains("invalid refresh token"));
}

#[tokio::test]
#[ignore]
async fn concurrent_exchange_of_the_same_token_yields_exactly_one_success() {
    let pool = common::pool().await;
    let keys = active_keys(&pool).await;
    let cfg = refresh_enabled_config(3600, 7200);
    let signer_a = JwtSigner::from_key(&keys.primary).expect("signer a");
    let signer_b = JwtSigner::from_key(&keys.primary).expect("signer b");

    let (_, name) = make_device(&pool, make_tenant(&pool).await).await;
    let login_response = login(&pool, &keys, &cfg, &name).await;
    let refresh_token = login_response.refresh_token.expect("refresh token");

    let (first, second) = tokio::join!(
        identity_service::exchange_refresh_token(&pool, &cfg, &signer_a, None, &refresh_token),
        identity_service::exchange_refresh_token(&pool, &cfg, &signer_b, None, &refresh_token),
    );
    let successes = [&first, &second].iter().filter(|r| r.is_ok()).count();
    assert_eq!(
        successes,
        1,
        "exactly one of two concurrent exchanges must succeed; errors: first={:?}, second={:?}",
        first.as_ref().err(),
        second.as_ref().err(),
    );
    let loser = first
        .as_ref()
        .err()
        .or(second.as_ref().err())
        .expect("one loser");
    assert!(
        matches!(loser, atom::error::AppError::Unauthorized(message) if message == "invalid refresh token"),
        "the losing exchange must detect replay, not fail with a database error: {loser:?}"
    );

    // The loser observed replay (it blocked on the row lock, then saw
    // `consumed_at` already set) — this is required, not incidental: it
    // revokes the session and the winner's freshly-minted replacement too,
    // so no two active descendants can ever coexist.
    assert!(session_revoked(&pool, login_response.session_id).await);
    assert_eq!(
        active_refresh_token_count(&pool, login_response.session_id).await,
        0
    );
}

/// PostgreSQL-specific regression: an audit insert checks its actor foreign key
/// before its tenant foreign key. Keep that first KEY SHARE lock held while two
/// exchanges rotate and detect replay; neither may wait on it while holding the
/// tenant guard, or the real audit insert and exchange can deadlock. SQLite's
/// BEGIN IMMEDIATE serializes writers instead of using these row-lock modes.
#[tokio::test]
#[ignore]
async fn postgres_concurrent_refresh_exchanges_allow_audit_foreign_key_locks() {
    if atom::db::testing::is_sqlite() {
        return;
    }
    let pool = common::pool().await;
    let keys = active_keys(&pool).await;
    let cfg = refresh_enabled_config(3600, 7200);
    let signer = JwtSigner::from_key(&keys.primary).expect("signer");
    let (entity_id, name) = make_device(&pool, make_tenant(&pool).await).await;
    let response = login(&pool, &keys, &cfg, &name).await;
    let refresh_token = response.refresh_token.expect("refresh token");

    let Database::Postgres(pg) = &pool else {
        panic!("PostgreSQL-only lock regression");
    };
    let mut audit_fk = pg.begin().await.expect("begin audit foreign-key check");
    sqlx::query("SELECT id FROM principals WHERE id = $1 FOR KEY SHARE")
        .bind(entity_id)
        .fetch_one(&mut *audit_fk)
        .await
        .expect("hold audit actor foreign-key lock");

    let exchange_results = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::join!(
            identity_service::exchange_refresh_token(&pool, &cfg, &signer, None, &refresh_token),
            identity_service::exchange_refresh_token(&pool, &cfg, &signer, None, &refresh_token),
        )
    })
    .await;
    // Release the deliberate blocker even if the timeout catches a regression.
    audit_fk
        .rollback()
        .await
        .expect("release audit foreign-key lock");
    let (first, second) = exchange_results
        .expect("refresh exchanges must not wait for an audit actor foreign-key lock");
    assert_eq!(
        [&first, &second]
            .iter()
            .filter(|result| result.is_ok())
            .count(),
        1,
        "one rotation must succeed; errors: first={:?}, second={:?}",
        first.as_ref().err(),
        second.as_ref().err(),
    );
    let loser = first
        .as_ref()
        .err()
        .or(second.as_ref().err())
        .expect("one loser");
    assert!(
        matches!(loser, atom::error::AppError::Unauthorized(message) if message == "invalid refresh token"),
        "the losing exchange must detect replay: {loser:?}"
    );
    assert!(session_revoked(&pool, response.session_id).await);
    assert_eq!(
        active_refresh_token_count(&pool, response.session_id).await,
        0
    );
}

/// Regression test: `exchange_refresh_token` locks tenant/entity before the
/// refresh token/session rows, matching the order `refresh_session` (the
/// deprecated legacy renewal mutation) already uses. Run concurrently
/// against the same entity/session, opposite lock orders would let each
/// transaction hold one resource while waiting on the other — a cycle
/// Postgres can only resolve by aborting one side with "deadlock detected".
/// Repeated here across several iterations since the interleaving needed to
/// hit a would-be cycle isn't guaranteed on any single run.
#[tokio::test]
#[ignore]
async fn concurrent_refresh_exchange_and_legacy_renewal_do_not_deadlock() {
    let pool = common::pool().await;
    let keys = active_keys(&pool).await;
    let cfg = refresh_enabled_config(3600, 7200);

    for _ in 0..10 {
        let signer_exchange = JwtSigner::from_key(&keys.primary).expect("signer");
        let signer_renewal = JwtSigner::from_key(&keys.primary).expect("signer");
        let (_, name) = make_device(&pool, make_tenant(&pool).await).await;
        let login_response = login(&pool, &keys, &cfg, &name).await;
        let refresh_token = login_response.refresh_token.expect("refresh token");

        let (exchange, renewal) = tokio::join!(
            identity_service::exchange_refresh_token(
                &pool,
                &cfg,
                &signer_exchange,
                None,
                &refresh_token,
            ),
            identity_service::refresh_session(
                &pool,
                &cfg,
                &signer_renewal,
                login_response.entity_id,
                login_response.session_id,
            ),
        );
        exchange.expect("refresh exchange must succeed during concurrent legacy renewal");
        renewal.expect("legacy renewal must succeed during concurrent refresh exchange");
    }
}

#[tokio::test]
#[ignore]
async fn logout_revokes_the_family_and_expired_family_is_rejected() {
    let pool = common::pool().await;
    let keys = active_keys(&pool).await;
    let signer = JwtSigner::from_key(&keys.primary).expect("signer");

    // Logout (session revocation) blocks exchange even though the token
    // itself was never consumed.
    let logout_cfg = refresh_enabled_config(3600, 7200);
    let (_, logout_name) = make_device(&pool, make_tenant(&pool).await).await;
    let logout_login = login(&pool, &keys, &logout_cfg, &logout_name).await;
    let mut tx = pool.begin().await.expect("begin");
    identity_repo::revoke_session_in_tx(&mut tx, logout_login.session_id)
        .await
        .expect("revoke session");
    tx.commit().await.expect("commit revoke");
    let after_logout = identity_service::exchange_refresh_token(
        &pool,
        &logout_cfg,
        &signer,
        None,
        &logout_login.refresh_token.expect("refresh token"),
    )
    .await
    .expect_err("revoked session must reject exchange");
    assert!(after_logout.to_string().contains("invalid refresh token"));

    // A family whose absolute deadline has passed is rejected even though
    // the token itself was never consumed or revoked.
    let expired_cfg = refresh_enabled_config(1, 1);
    let (_, expired_name) = make_device(&pool, make_tenant(&pool).await).await;
    let expired_login = login(&pool, &keys, &expired_cfg, &expired_name).await;
    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
    let expired = identity_service::exchange_refresh_token(
        &pool,
        &expired_cfg,
        &signer,
        None,
        &expired_login.refresh_token.expect("refresh token"),
    )
    .await
    .expect_err("expired family must reject exchange");
    assert!(expired.to_string().contains("invalid refresh token"));

    // An inactive entity blocks exchange too.
    let inactive_cfg = refresh_enabled_config(3600, 7200);
    let (inactive_id, inactive_name) = make_device(&pool, make_tenant(&pool).await).await;
    let inactive_login = login(&pool, &keys, &inactive_cfg, &inactive_name).await;
    crate::common::db::query("UPDATE entities SET status = 'inactive' WHERE id = $1")
        .bind(inactive_id)
        .execute(&pool)
        .await
        .expect("deactivate entity");
    let inactive = identity_service::exchange_refresh_token(
        &pool,
        &inactive_cfg,
        &signer,
        None,
        &inactive_login.refresh_token.expect("refresh token"),
    )
    .await
    .expect_err("inactive entity must reject exchange");
    assert!(inactive.to_string().contains("invalid refresh token"));
}

/// Regression test: an entity whose *tenant* (not the entity itself) is
/// inactive must get the same generic error as every other rejection
/// reason. `lock_active_entity` returns `Err(NotFound)` for this case
/// specifically, rather than `Ok(None)`, and that must not leak through.
#[tokio::test]
#[ignore]
async fn inactive_tenant_rejects_exchange_with_the_generic_error() {
    let pool = common::pool().await;
    let keys = active_keys(&pool).await;
    let cfg = refresh_enabled_config(3600, 7200);
    let signer = JwtSigner::from_key(&keys.primary).expect("signer");

    let tenant_id = make_tenant(&pool).await;
    let (_, name) = make_device(&pool, tenant_id).await;
    let login_response = login(&pool, &keys, &cfg, &name).await;
    crate::common::db::query("UPDATE tenants SET status = 'inactive' WHERE id = $1")
        .bind(tenant_id)
        .execute(&pool)
        .await
        .expect("deactivate tenant");

    let err = identity_service::exchange_refresh_token(
        &pool,
        &cfg,
        &signer,
        None,
        &login_response.refresh_token.expect("refresh token"),
    )
    .await
    .expect_err("inactive tenant must reject exchange");
    let message = err.to_string();
    assert_eq!(message, "invalid refresh token");
    assert!(!message.to_lowercase().contains("not found"));
    assert!(!message.contains(&tenant_id.to_string()));
}

/// Regression test: the deprecated `refreshSession` mutation must never
/// shorten a refresh-enabled session's long family deadline down to
/// `jwt_expiry_secs` — doing so would silently kill every future refresh
/// exchange for that session once the (much shorter) JWT-based expiry
/// passes, even though the family itself remains days from expiring.
#[tokio::test]
#[ignore]
async fn refresh_session_never_truncates_a_refresh_enabled_session() {
    let pool = common::pool().await;
    let keys = active_keys(&pool).await;
    let cfg = refresh_enabled_config(3600, 7200);
    let signer = JwtSigner::from_key(&keys.primary).expect("signer");

    let (_, name) = make_device(&pool, make_tenant(&pool).await).await;
    let login_response = login(&pool, &keys, &cfg, &name).await;
    let family_deadline = login_response
        .refresh_token_expires_at
        .expect("family deadline");

    // The deprecated mutation only knows `cfg.jwt_expiry_secs` (3600s here),
    // far shorter than the 7200s family deadline just established at login.
    identity_service::refresh_session(
        &pool,
        &cfg,
        &signer,
        login_response.entity_id,
        login_response.session_id,
    )
    .await
    .expect("legacy refresh_session still works");

    let session_expires_at: chrono::DateTime<chrono::Utc> =
        crate::common::db::query_scalar("SELECT expires_at FROM sessions WHERE id = $1")
            .bind(login_response.session_id)
            .fetch_one(&pool)
            .await
            .expect("session row");
    assert!(
        session_expires_at >= family_deadline - chrono::Duration::seconds(1),
        "refresh_session must never shorten the session below the refresh family's deadline"
    );

    // The refresh-token family itself must still work afterward.
    let pair = identity_service::exchange_refresh_token(
        &pool,
        &cfg,
        &signer,
        None,
        &login_response.refresh_token.expect("refresh token"),
    )
    .await
    .expect("refresh exchange must still succeed after a legacy refreshSession call");
    assert_eq!(pair.entity_id, login_response.entity_id);
}

/// Regression test: with refresh tokens enabled, the deprecated
/// `refreshSession` mutation's response must report the JWT's own expiry —
/// not the long refresh-token family deadline `refresh_session_in_tx`
/// preserves via `GREATEST`. Reporting the family deadline made clients
/// (which schedule their next renewal from `expiresAt`) believe the access
/// token stayed valid for days when it actually expired after
/// `jwt_expiry_secs`, so their next request failed authentication.
#[tokio::test]
#[ignore]
async fn refresh_session_response_expiry_matches_the_jwt_not_the_family_deadline() {
    let pool = common::pool().await;
    let keys = active_keys(&pool).await;
    let cfg = refresh_enabled_config(3600, 7200);
    let signer = JwtSigner::from_key(&keys.primary).expect("signer");

    let (_, name) = make_device(&pool, make_tenant(&pool).await).await;
    let login_response = login(&pool, &keys, &cfg, &name).await;
    let family_deadline = login_response
        .refresh_token_expires_at
        .expect("family deadline");

    let renewed = identity_service::refresh_session(
        &pool,
        &cfg,
        &signer,
        login_response.entity_id,
        login_response.session_id,
    )
    .await
    .expect("legacy refresh_session");

    let jwt_exp = jwt_exp(&renewed.access_token);
    let diff_secs = (renewed.access_token_expires_at - jwt_exp)
        .num_seconds()
        .abs();
    assert!(
        diff_secs <= 2,
        "access_token_expires_at ({}) must match the JWT's own exp claim ({jwt_exp})",
        renewed.access_token_expires_at,
    );
    assert_eq!(
        renewed.expires_at, renewed.access_token_expires_at,
        "expires_at and access_token_expires_at must agree"
    );
    assert!(
        renewed.access_token_expires_at < family_deadline - chrono::Duration::seconds(60),
        "the reported JWT expiry ({}) must be far shorter than the family deadline \
         ({family_deadline}) refresh_session_in_tx preserves internally",
        renewed.access_token_expires_at,
    );
}

#[tokio::test]
#[ignore]
async fn refresh_token_is_rejected_as_a_bearer_credential() {
    let pool = common::pool().await;
    let keys = active_keys(&pool).await;
    let cfg = refresh_enabled_config(3600, 7200);

    let (_, name) = make_device(&pool, make_tenant(&pool).await).await;
    let login_response = login(&pool, &keys, &cfg, &name).await;
    let refresh_token = login_response.refresh_token.expect("refresh token");

    let state = AppState::new(pool.clone(), cfg, keys, None);
    let err = authenticate_token(&state, &refresh_token)
        .await
        .expect_err("refresh token must not authenticate as a Bearer token");
    assert!(err.to_string().contains("invalid credential"));
}

#[tokio::test]
#[ignore]
async fn purge_expired_only_removes_rows_past_the_family_deadline() {
    let pool = common::pool().await;
    let keys = active_keys(&pool).await;

    let expired_cfg = refresh_enabled_config(1, 1);
    let (_, expired_name) = make_device(&pool, make_tenant(&pool).await).await;
    let expired_login = login(&pool, &keys, &expired_cfg, &expired_name).await;

    let live_cfg = refresh_enabled_config(3600, 7200);
    let (_, live_name) = make_device(&pool, make_tenant(&pool).await).await;
    let live_login = login(&pool, &keys, &live_cfg, &live_name).await;

    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;

    let deleted = refresh_tokens::purge_expired(&pool, 1000)
        .await
        .expect("purge expired refresh tokens");
    assert!(deleted >= 1);

    assert_eq!(
        active_refresh_token_count(&pool, expired_login.session_id).await,
        0,
        "expired family's row must be gone"
    );
    assert_eq!(
        active_refresh_token_count(&pool, live_login.session_id).await,
        1,
        "live family's row must survive"
    );
}

/// Only what ran out a day ago goes: a session that was ended stays until
/// then, so that using its refresh token again is still found out.
#[tokio::test]
#[ignore]
async fn sign_ins_that_ran_out_go_and_ended_ones_stay_until_then() {
    let pool = common::pool().await;
    let keys = active_keys(&pool).await;
    let cfg = refresh_enabled_config(3600, 7200);
    let signer = JwtSigner::from_key(&keys.primary).expect("signer");
    let (entity, name) = make_device(&pool, make_tenant(&pool).await).await;
    let mut sessions = Vec::new();
    for _ in 0..5 {
        sessions.push(login(&pool, &keys, &cfg, &name).await);
    }
    let use_again = async |of: &str| {
        identity_service::exchange_refresh_token(&pool, &cfg, &signer, None, of)
            .await
            .map(drop)
    };
    let ended = sessions[0].refresh_token.clone().expect("refresh token");
    use_again(&ended).await.expect("the first time");
    use_again(&ended).await.expect_err("the second time");

    let ago = |hours| chrono::Utc::now() - chrono::Duration::hours(hours);
    let there = async |table: &str, id: Uuid| {
        common::db::query_scalar::<i64>(&format!("SELECT COUNT(*) FROM {table} WHERE id = $1"))
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("count")
            == 1
    };
    // One ran out an hour ago, three two days ago.
    for (i, hours) in [(1, 1), (2, 48), (3, 48), (4, 48)] {
        common::db::query("UPDATE sessions SET expires_at = $2 WHERE id = $1")
            .bind(sessions[i].session_id)
            .bind(ago(hours))
            .execute(&pool)
            .await
            .expect("run out");
    }
    let email = Uuid::new_v4();
    common::db::query("INSERT INTO entity_emails (id, entity_id, email) VALUES ($1, $2, $3)")
        .bind(email)
        .bind(entity)
        .bind(format!("{name}@example.test"))
        .execute(&pool)
        .await
        .expect("email");
    let mut others = Vec::new();
    for (table, columns, values) in [
        ("auth_exchange_codes", "entity_id", "$4"),
        (
            "oauth_login_states",
            "provider, state_hash, pkce_verifier, nonce",
            "'p', 's', 'v', 'n'",
        ),
        ("email_verification_tokens", "entity_id, email_id", "$4, $5"),
        ("password_reset_tokens", "entity_id, email_id", "$4, $5"),
        (
            "email_change_tokens",
            "entity_id, current_email, new_email",
            "$4, 'a@example.test', 'b@example.test'",
        ),
    ] {
        let secret = !columns.contains("state_hash");
        let (more, its) = if secret {
            (", secret_hash", ", $3")
        } else {
            ("", "")
        };
        for hours in [48, 1] {
            let id = Uuid::new_v4();
            let insert = format!(
                "INSERT INTO {table} (id, expires_at{more}, {columns}) VALUES ($1, $2{its}, {values})"
            );
            let mut insert = common::db::query(&insert).bind(id).bind(ago(hours));
            if secret {
                insert = insert.bind("x").bind(entity);
            }
            if columns.contains("email_id") {
                insert = insert.bind(email);
            }
            insert.execute(&pool).await.expect(table);
            others.push((table, id, hours == 1));
        }
    }

    // Two at a time, until none is left.
    let delete = || identity_service::delete_old_sign_ins(&pool, 2);
    assert_eq!(delete().await.expect("delete"), 2);
    assert!(delete().await.expect("delete") < 2);
    assert_eq!(delete().await.expect("delete"), 0);

    let mut left = Vec::new();
    for session in &sessions {
        left.push(there("sessions", session.session_id).await);
    }
    assert_eq!(left, [true, true, false, false, false]);
    for (table, id, stays) in others {
        assert_eq!(there(table, id).await, stays, "{table}");
    }
    use_again(&ended).await.expect_err("still ended");
    let live = sessions[1].refresh_token.as_ref().expect("refresh token");
    use_again(live).await.expect_err("it ran out");
}
