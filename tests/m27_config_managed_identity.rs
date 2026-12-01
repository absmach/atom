//! Bootstrap-managed entities, credentials and access tokens.
//!
//! Covers migration 006: entities and credentials created from the bootstrap
//! YAML are stamped `managed_by='config'`, blocking API mutation and hiding
//! credentials from list/read responses.
//!
//! Run with:
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m27_config_managed_identity -- --ignored
//! ```

mod common;

use atom::auth::make_api_key;
use atom::bootstrap::{apply, BootstrapConfig, BootstrapCredential, BootstrapEntity};
use atom::config::Config;
use atom::identity::{access_tokens, repo, service};
use atom::models::entity::UpdateEntity;
use atom::models::enums::{EntityKind, EntityStatus};
use common::pool;
use uuid::Uuid;

fn service_entity(id: Uuid, credentials: Vec<BootstrapCredential>) -> BootstrapConfig {
    BootstrapConfig {
        entities: vec![BootstrapEntity {
            id,
            kind: EntityKind::Service,
            name: format!("cfg-service-{id}"),
            alias: None,
            status: EntityStatus::Active,
            attributes: None,
            tenant_id: None,
            credentials,
        }],
        ..Default::default()
    }
}

async fn managed_by_entity(pool: &atom::db::Database, id: Uuid) -> Option<String> {
    crate::common::db::query_scalar(
        "SELECT managed_by FROM entities WHERE id = $1",
        r#"SELECT managed_by FROM entities WHERE id = $1"#,
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .expect("entity managed_by lookup")
}

async fn managed_by_credential(pool: &atom::db::Database, id: Uuid) -> Option<String> {
    crate::common::db::query_scalar(
        "SELECT managed_by FROM credentials WHERE id = $1",
        r#"SELECT managed_by FROM credentials WHERE id = $1"#,
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .expect("credential managed_by lookup")
}

fn bootstrap_token() -> (Uuid, String) {
    let cred_id = Uuid::new_v4();
    let mut secret = [0u8; 32];
    for (i, b) in secret.iter_mut().enumerate() {
        *b = (i as u8).wrapping_mul(37).wrapping_add(1);
    }
    (cred_id, make_api_key(cred_id, &secret))
}

#[tokio::test]
#[ignore]
async fn bootstrap_entity_is_stamped_and_rejects_api_mutations() {
    let p = pool().await;
    let signing_keys = Config::for_tests().signing_keys;
    let entity_id = Uuid::new_v4();
    let cfg = service_entity(entity_id, vec![]);

    apply(&p, &signing_keys, &cfg)
        .await
        .expect("apply bootstrap");

    assert_eq!(
        managed_by_entity(&p, entity_id).await.as_deref(),
        Some("config")
    );

    let err = repo::update_entity(
        &p,
        entity_id,
        UpdateEntity {
            name: Some("hijacked".to_string()),
            kind: None,
            alias: None,
            external_id: None,
            tenant_id: None,
            profile_id: None,
            profile_version_id: None,
            status: None,
            attributes: None,
        },
    )
    .await
    .expect_err("update must be rejected");
    assert!(
        format!("{err:?}").contains("bootstrap config"),
        "unexpected: {err:?}"
    );

    let err = repo::delete_entity(&p, entity_id, None)
        .await
        .expect_err("delete must be rejected");
    assert!(
        format!("{err:?}").contains("bootstrap config"),
        "unexpected: {err:?}"
    );
}

#[tokio::test]
#[ignore]
async fn bootstrap_access_token_is_visible_read_only() {
    let p = pool().await;
    let signing_keys = Config::for_tests().signing_keys;
    let entity_id = Uuid::new_v4();
    let (cred_id, token) = bootstrap_token();
    let cfg = service_entity(
        entity_id,
        vec![BootstrapCredential::AccessToken {
            token: token.clone(),
            name: "journal".to_string(),
            description: Some("bootstrap".to_string()),
            retired: false,
        }],
    );

    apply(&p, &signing_keys, &cfg)
        .await
        .expect("apply bootstrap");

    // The credential row exists and is stamped.
    assert_eq!(
        managed_by_credential(&p, cred_id).await.as_deref(),
        Some("config")
    );

    // list_credentials surfaces it (with managed_by='config') so the UI can
    // render it read-only. This is a deliberate reversal of the earlier
    // "hidden" posture — no secret material leaks through the metadata.
    let creds = service::list_credentials(&p, entity_id)
        .await
        .expect("list");
    let cred = creds
        .iter()
        .find(|c| c.id == cred_id)
        .expect("bootstrap credential must appear in list");
    assert_eq!(cred.managed_by.as_deref(), Some("config"));

    // list_access_tokens surfaces the token with the same marker.
    let (tokens, total) = access_tokens::list_access_tokens(
        &p,
        entity_id,
        access_tokens::ListAccessTokens {
            status: None,
            limit: 100,
            offset: 0,
        },
    )
    .await
    .expect("list access tokens");
    assert_eq!(total, 1);
    assert_eq!(tokens.len(), 1);
    assert_eq!(tokens[0].credential_id, cred_id);
    assert_eq!(tokens[0].managed_by.as_deref(), Some("config"));

    // Revoke must be rejected with 409 conflict — the UI reads the marker
    // and disables the button, but a direct API call still gets a clear
    // "managed by bootstrap config" reason.
    let err = access_tokens::revoke_access_token(&p, entity_id, cred_id)
        .await
        .expect_err("revoke must be rejected");
    assert!(
        format!("{err:?}").contains("bootstrap config"),
        "unexpected: {err:?}"
    );
}

#[tokio::test]
#[ignore]
async fn bootstrap_access_token_is_idempotent() {
    let p = pool().await;
    let signing_keys = Config::for_tests().signing_keys;
    let entity_id = Uuid::new_v4();
    let (cred_id, token) = bootstrap_token();
    let cfg = service_entity(
        entity_id,
        vec![BootstrapCredential::AccessToken {
            token,
            name: "journal".to_string(),
            description: None,
            retired: false,
        }],
    );

    apply(&p, &signing_keys, &cfg).await.expect("first apply");
    apply(&p, &signing_keys, &cfg).await.expect("second apply");

    let count: i64 = crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM credentials WHERE id = $1",
        r#"SELECT COUNT(*) FROM credentials WHERE id = $1"#,
    )
    .bind(cred_id)
    .fetch_one(&p)
    .await
    .expect("count credential");
    assert_eq!(count, 1);
}

#[tokio::test]
#[ignore]
async fn bootstrap_access_token_authenticates_at_runtime() {
    // The whole point of bootstrap tokens is that services authenticate with
    // them at runtime — so the managed_by hide must NOT reach the auth path.
    // Verify the auth lookup ignores managed_by by asking the same query the
    // auth path runs and confirming the row is visible for authentication.
    let p = pool().await;
    let signing_keys = Config::for_tests().signing_keys;
    let entity_id = Uuid::new_v4();
    let (cred_id, _token) = bootstrap_token();
    let cfg = service_entity(
        entity_id,
        vec![BootstrapCredential::AccessToken {
            token: _token,
            name: "journal".to_string(),
            description: None,
            retired: false,
        }],
    );

    apply(&p, &signing_keys, &cfg)
        .await
        .expect("apply bootstrap");

    let entity_ok: Option<Uuid> = crate::common::db::query_scalar(
        r#"SELECT c.entity_id
           FROM credentials c
           JOIN entities e ON e.id = c.entity_id
           WHERE c.id = $1 AND c.kind = 'access_token' AND c.status = 'active'
             AND e.deleted_at IS NULL"#,
        r#"SELECT c.entity_id
           FROM credentials c
           JOIN entities e ON e.id = c.entity_id
           WHERE c.id = $1 AND c.kind = 'access_token' AND c.status = 'active'
             AND e.deleted_at IS NULL"#,
    )
    .bind(cred_id)
    .fetch_optional(&p)
    .await
    .expect("auth-path lookup");
    assert_eq!(entity_ok, Some(entity_id));
}

#[tokio::test]
#[ignore]
async fn api_created_entity_and_credential_are_not_stamped() {
    // Sanity check: only bootstrap-planted rows carry the flag; normal API
    // creations remain fully mutable and visible.
    let p = pool().await;

    let entity_id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO entities (id, kind, name, status) VALUES ($1, 'service', $2, 'active')",
        r#"INSERT INTO entities (id, kind, name, status) VALUES ($1, 'service', $2, 'active')"#,
    )
    .bind(entity_id)
    .bind(format!("runtime-{entity_id}"))
    .execute(&p)
    .await
    .expect("insert entity");
    assert!(managed_by_entity(&p, entity_id).await.is_none());

    let cred_id = Uuid::new_v4();
    crate::common::db::query("INSERT INTO credentials (id, entity_id, kind, secret_hash) VALUES ($1, $2, 'password', 'x')", r#"INSERT INTO credentials (id, entity_id, kind, secret_hash) VALUES ($1, $2, 'password', 'x')"#)
    .bind(cred_id)
    .bind(entity_id)
    .execute(&p)
    .await
    .expect("insert credential");
    assert!(managed_by_credential(&p, cred_id).await.is_none());

    // The API mutation guard lets these through.
    let creds = service::list_credentials(&p, entity_id)
        .await
        .expect("list");
    assert!(creds.iter().any(|c| c.id == cred_id));
}
