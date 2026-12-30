//! Config-file bootstrap integration tests (issue #27).
//!
//! Run with:
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m25_config_bootstrap -- --ignored
//! ```

use crate::common;

use atom::bootstrap::{
    apply, BootstrapConfig, BootstrapCredential, BootstrapEntity, BootstrapOauthClient,
    BootstrapTenant,
};
use atom::config::Config;
use atom::models::enums::{EntityKind, EntityStatus, TenantStatus};
use atom::models::token::CreateSharedKey;
use common::pool;
use serde_json::{json, Value};
use uuid::Uuid;

async fn count_active_credentials(pool: &atom::db::Database, entity_id: Uuid, kind: &str) -> i64 {
    crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM credentials WHERE entity_id = $1 AND kind = $2 AND status = 'active'",
    )
    .bind(entity_id)
    .bind(kind)
    .fetch_one(pool)
    .await
    .expect("count credentials")
}

fn credentials_config(human: Uuid, service: Uuid) -> BootstrapConfig {
    BootstrapConfig {
        entities: vec![
            BootstrapEntity {
                id: human,
                kind: EntityKind::Human,
                name: format!("bootstrap-human-{human}"),
                alias: None,
                status: EntityStatus::Active,
                attributes: Some(serde_json::json!({ "system": true })),
                tenant_id: None,
                credentials: vec![BootstrapCredential::Password {
                    secret: "bootstrap-pw-123456".to_string(),
                }],
            },
            BootstrapEntity {
                id: service,
                kind: EntityKind::Service,
                name: format!("bootstrap-service-{service}"),
                alias: None,
                status: EntityStatus::Active,
                attributes: None,
                tenant_id: None,
                credentials: vec![BootstrapCredential::SharedKey {
                    key: "bootstrap-machine-secret".to_string(),
                    description: Some("integration test".to_string()),
                }],
            },
        ],
        ..Default::default()
    }
}

#[tokio::test]
#[ignore]
async fn bootstrap_creates_entities_and_credentials() {
    let p = pool().await;
    let signing_keys = Config::for_tests().signing_keys;
    let human = Uuid::new_v4();
    let service = Uuid::new_v4();
    let cfg = credentials_config(human, service);

    apply(&p, &signing_keys, &cfg)
        .await
        .expect("apply bootstrap");

    let human_kind: String =
        crate::common::db::query_scalar("SELECT kind FROM entities WHERE id = $1")
            .bind(human)
            .fetch_one(&p)
            .await
            .expect("human entity exists");
    assert_eq!(human_kind, "human");

    let service_kind: String =
        crate::common::db::query_scalar("SELECT kind FROM entities WHERE id = $1")
            .bind(service)
            .fetch_one(&p)
            .await
            .expect("service entity exists");
    assert_eq!(service_kind, "service");

    assert_eq!(count_active_credentials(&p, human, "password").await, 1);
    assert_eq!(count_active_credentials(&p, service, "shared_key").await, 1);

    let password_err = atom::identity::service::create_password(&p, human, "another-password-123")
        .await
        .expect_err("API password creation must respect config ownership");
    assert!(matches!(password_err, atom::error::AppError::Conflict(_)));
    let shared_key_err = atom::identity::service::create_shared_key(
        &p,
        &signing_keys,
        service,
        CreateSharedKey {
            expires_at: None,
            description: None,
            key: Some("another-machine-secret".to_string()),
        },
    )
    .await
    .expect_err("API shared-key creation must respect config ownership");
    assert!(matches!(shared_key_err, atom::error::AppError::Conflict(_)));
}

#[tokio::test]
#[ignore]
async fn bootstrap_is_idempotent() {
    let p = pool().await;
    let signing_keys = Config::for_tests().signing_keys;
    let human = Uuid::new_v4();
    let service = Uuid::new_v4();
    let cfg = credentials_config(human, service);

    // Apply twice; the second run must not create duplicate rows.
    apply(&p, &signing_keys, &cfg).await.expect("first apply");
    apply(&p, &signing_keys, &cfg).await.expect("second apply");

    let entity_count: i64 =
        crate::common::db::query_scalar("SELECT COUNT(*) FROM entities WHERE id = $1")
            .bind(human)
            .fetch_one(&p)
            .await
            .expect("count human");
    assert_eq!(entity_count, 1);

    assert_eq!(count_active_credentials(&p, human, "password").await, 1);
    assert_eq!(count_active_credentials(&p, service, "shared_key").await, 1);
}

#[tokio::test]
#[ignore]
async fn concurrent_identical_bootstrap_reconciles_each_credential_once() {
    let p = pool().await;
    let signing_keys = Config::for_tests().signing_keys;
    let human = Uuid::new_v4();
    let service = Uuid::new_v4();
    let access_token_id = Uuid::new_v4();
    let access_token = format!("atom_{}_{}", access_token_id.simple(), "a".repeat(64));
    let mut cfg = credentials_config(human, service);
    cfg.entities[1]
        .credentials
        .push(BootstrapCredential::AccessToken {
            token: access_token,
            name: "concurrent-bootstrap-token".to_string(),
            description: Some("concurrent bootstrap test".to_string()),
        });

    let (first, second) = tokio::join!(
        apply(&p, &signing_keys, &cfg),
        apply(&p, &signing_keys, &cfg)
    );
    first.expect("first concurrent apply");
    second.expect("second concurrent apply");

    assert_eq!(count_active_credentials(&p, human, "password").await, 1);
    assert_eq!(count_active_credentials(&p, service, "shared_key").await, 1);
    let access_token_count: i64 = crate::common::db::query_scalar(
        r#"SELECT COUNT(*)
           FROM credentials
           WHERE id = $1 AND entity_id = $2
             AND kind = 'access_token' AND status = 'active'"#,
    )
    .bind(access_token_id)
    .bind(service)
    .fetch_one(&p)
    .await
    .expect("count concurrent bootstrap access token");
    assert_eq!(access_token_count, 1);
}

#[tokio::test]
#[ignore]
async fn bootstrap_human_email_is_canonical_and_semantic_drift_is_rejected() {
    let p = pool().await;
    let signing_keys = Config::for_tests().signing_keys;
    let human = Uuid::new_v4();
    let original_email = format!("Owner-{human}@Example.COM");
    let normalized_email = original_email.to_ascii_lowercase();
    let mut cfg = BootstrapConfig {
        entities: vec![BootstrapEntity {
            id: human,
            kind: EntityKind::Human,
            name: format!("bootstrap-human-{human}"),
            alias: None,
            status: EntityStatus::Active,
            attributes: Some(json!({ "email": original_email })),
            tenant_id: None,
            credentials: vec![],
        }],
        ..Default::default()
    };

    apply(&p, &signing_keys, &cfg).await.expect("first apply");
    let canonical: String =
        crate::common::db::query_scalar("SELECT email FROM entity_emails WHERE entity_id = $1")
            .bind(human)
            .fetch_one(&p)
            .await
            .expect("canonical email");
    assert_eq!(canonical, normalized_email);

    // Reusing an ID with changed stored semantics is not idempotency.
    cfg.entities[0].attributes = Some(json!({ "email": format!("other-{human}@example.com") }));
    let err = apply(&p, &signing_keys, &cfg)
        .await
        .expect_err("semantic drift");
    assert!(err.to_string().contains("different semantics"));
    let after: String =
        crate::common::db::query_scalar("SELECT email FROM entity_emails WHERE entity_id = $1")
            .bind(human)
            .fetch_one(&p)
            .await
            .expect("canonical email after rerun");
    assert_eq!(after, normalized_email);
}

#[tokio::test]
#[ignore]
async fn bootstrap_duplicate_human_email_fails_without_inserting_second_entity() {
    let p = pool().await;
    let signing_keys = Config::for_tests().signing_keys;
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let email = format!("duplicate-{first}@example.com");
    let entity = |id, email: String| BootstrapEntity {
        id,
        kind: EntityKind::Human,
        name: format!("bootstrap-human-{id}"),
        alias: None,
        status: EntityStatus::Active,
        attributes: Some(json!({ "email": email })),
        tenant_id: None,
        credentials: vec![],
    };

    let first_cfg = BootstrapConfig {
        entities: vec![entity(first, email.clone())],
        ..Default::default()
    };
    apply(&p, &signing_keys, &first_cfg)
        .await
        .expect("first owner");

    let duplicate_cfg = BootstrapConfig {
        entities: vec![entity(second, email.to_ascii_uppercase())],
        ..Default::default()
    };
    let err = apply(&p, &signing_keys, &duplicate_cfg)
        .await
        .expect_err("duplicate email must fail");
    assert!(err.to_string().contains("email"));
    let second_exists: bool =
        crate::common::db::query_scalar("SELECT EXISTS (SELECT 1 FROM entities WHERE id = $1)")
            .bind(second)
            .fetch_one(&p)
            .await
            .expect("second entity lookup");
    assert!(!second_exists, "entity and email must roll back together");
}

#[tokio::test]
#[ignore]
async fn bootstrap_does_not_clobber_existing_credentials() {
    let p = pool().await;
    let signing_keys = Config::for_tests().signing_keys;
    let human = Uuid::new_v4();
    let service = Uuid::new_v4();

    apply(&p, &signing_keys, &credentials_config(human, service))
        .await
        .expect("first apply");

    let original_hash: String =
        crate::common::db::query_scalar("SELECT secret_hash FROM credentials WHERE entity_id = $1")
            .bind(human)
            .fetch_one(&p)
            .await
            .expect("password hash");

    // A second run declaring a different secret for the same entity must fail
    // closed and leave the config-managed credential unchanged.
    let mut changed = credentials_config(human, service);
    changed.entities[0].credentials = vec![BootstrapCredential::Password {
        secret: "a-totally-different-secret".to_string(),
    }];
    apply(&p, &signing_keys, &changed)
        .await
        .expect_err("credential drift must reject bootstrap");

    let after_hash: String =
        crate::common::db::query_scalar("SELECT secret_hash FROM credentials WHERE entity_id = $1")
            .bind(human)
            .fetch_one(&p)
            .await
            .expect("password hash after");
    assert_eq!(
        original_hash, after_hash,
        "existing password must be preserved"
    );
    assert_eq!(count_active_credentials(&p, human, "password").await, 1);
}

#[tokio::test]
#[ignore]
async fn bootstrap_rejects_one_matching_and_one_drifted_active_singleton_credential() {
    let p = pool().await;
    let signing_keys = Config::for_tests().signing_keys;
    let human = Uuid::new_v4();
    let service = Uuid::new_v4();
    let mut base = credentials_config(human, service);
    base.entities
        .iter_mut()
        .for_each(|entity| entity.credentials.clear());
    apply(&p, &signing_keys, &base)
        .await
        .expect("create bootstrap entities");

    let drift_password_id = Uuid::new_v4();
    for (id, secret) in [
        (Uuid::new_v4(), "bootstrap-pw-123456"),
        (drift_password_id, "different-password-123"),
    ] {
        let hash = atom::identity::service::hash_secret(secret.as_bytes()).expect("hash password");
        crate::common::db::query("INSERT INTO credentials (id, entity_id, kind, secret_hash) VALUES ($1, $2, 'password', $3)")
        .bind(id)
        .bind(human)
        .bind(hash)
        .execute(&p)
        .await
        .expect("insert password");
    }
    for (secret, description) in [
        ("bootstrap-machine-secret", Some("integration test")),
        ("different-machine-secret", Some("drift")),
    ] {
        let hash =
            atom::identity::service::hash_secret(secret.as_bytes()).expect("hash shared key");
        crate::common::db::query(
            r#"INSERT INTO credentials
                 (id, entity_id, kind, secret_hash, metadata)
               VALUES ($1, $2, 'shared_key', $3, $4)"#,
        )
        .bind(Uuid::new_v4())
        .bind(service)
        .bind(hash)
        .bind(json!({ "description": description }))
        .execute(&p)
        .await
        .expect("insert shared key");
    }

    let cfg = credentials_config(human, service);
    let err = apply(&p, &signing_keys, &cfg)
        .await
        .expect_err("multiple active password rows must fail");
    assert!(err.to_string().contains("password"));
    let managed: i64 = crate::common::db::query_scalar("SELECT COUNT(*) FROM credentials WHERE entity_id = ANY($1) AND managed_by = 'config'").on_sqlite(r#"SELECT COUNT(*) FROM credentials WHERE entity_id IN (SELECT unhex(value) FROM json_each($1)) AND managed_by = 'config'"#)
    .bind(vec![human, service])
    .fetch_one(&p)
    .await
    .expect("managed credential count");
    assert_eq!(managed, 0, "failed reconciliation must stamp no credential");

    crate::common::db::query("UPDATE credentials SET status = 'revoked' WHERE id = $1")
        .bind(drift_password_id)
        .execute(&p)
        .await
        .expect("revoke drifted password");
    let err = apply(&p, &signing_keys, &cfg)
        .await
        .expect_err("multiple active shared-key rows must fail");
    assert!(err.to_string().contains("shared key"));
    crate::common::db::query("UPDATE credentials SET status = 'revoked' WHERE entity_id = $1 AND kind = 'shared_key' AND metadata->>'description' = 'drift'")
    .bind(service)
    .execute(&p)
    .await
    .expect("revoke drifted shared key");
    apply(&p, &signing_keys, &cfg)
        .await
        .expect("revoked history must not violate active singleton cardinality");
}

#[tokio::test]
#[ignore]
async fn bootstrap_access_token_same_id_with_changed_secret_fails_closed() {
    let p = pool().await;
    let signing_keys = Config::for_tests().signing_keys;
    let entity_id = Uuid::new_v4();
    let credential_id = Uuid::new_v4();
    let token =
        |secret_byte: &str| format!("atom_{}_{}", credential_id.simple(), secret_byte.repeat(64));
    let config = |token: String| BootstrapConfig {
        entities: vec![BootstrapEntity {
            id: entity_id,
            kind: EntityKind::Service,
            name: format!("bootstrap-service-{entity_id}"),
            alias: None,
            status: EntityStatus::Active,
            attributes: None,
            tenant_id: None,
            credentials: vec![BootstrapCredential::AccessToken {
                token,
                name: "stable-token".to_string(),
                description: Some("bootstrap test".to_string()),
            }],
        }],
        ..Default::default()
    };
    apply(&p, &signing_keys, &config(token("1")))
        .await
        .expect("first token apply");
    let err = apply(&p, &signing_keys, &config(token("2")))
        .await
        .expect_err("same id with changed secret");
    assert!(err.to_string().contains("different owner, kind, status"));
}

/// SQLite stores JSON text; reconciliation must compare JSON values rather than
/// textual key order or whitespace, just as PostgreSQL's jsonb comparison does.
#[tokio::test]
#[ignore]
async fn bootstrap_refuses_tenant_attributes_it_cannot_keep() {
    // Tenants are the app's tenant model and keep no tags or attributes; a
    // configuration that sets them fails rather than losing them.
    let p = pool().await;
    let signing_keys = Config::for_tests().signing_keys;
    let tenant_id = Uuid::new_v4();
    let tenant = |tags: Vec<String>, attributes: Option<Value>| BootstrapConfig {
        tenants: vec![BootstrapTenant {
            id: tenant_id,
            name: format!("bootstrap-json-{tenant_id}"),
            alias: None,
            tags,
            attributes,
            status: TenantStatus::Active,
        }],
        ..Default::default()
    };
    let err = apply(
        &p,
        &signing_keys,
        &tenant(vec![], Some(json!({ "alpha": 1 }))),
    )
    .await
    .expect_err("attributes refused");
    assert!(err.to_string().contains("no longer keep"), "{err:#}");
    apply(&p, &signing_keys, &tenant(vec!["pilot".into()], None))
        .await
        .expect_err("tags refused");
    apply(&p, &signing_keys, &tenant(vec![], Some(json!({}))))
        .await
        .expect("an empty object is no attributes");
    apply(&p, &signing_keys, &tenant(vec![], None))
        .await
        .expect("and replaying it is idempotent");
}

/// The app of the file is there under its own name, once, and one registered
/// otherwise is not taken over.
#[tokio::test]
#[ignore = "requires a database"]
async fn an_app_that_people_sign_in_to() {
    let pool = pool().await;
    let keys = Config::for_tests().signing_keys;
    let id = format!("cli-{}", Uuid::new_v4().simple());
    let file = |name: &str, to: &str| BootstrapConfig {
        oauth_clients: vec![BootstrapOauthClient {
            client_id: id.clone(),
            name: name.into(),
            redirect_uris: vec![to.into()],
        }],
        ..Default::default()
    };
    let here = "http://127.0.0.1/callback";
    for _ in 0..2 {
        apply(&pool, &keys, &file("CLI", here)).await.unwrap();
    }
    let kept: i64 = crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM oauth_clients WHERE client_id = $1 AND secret_hash IS NULL",
    )
    .bind(&id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(kept, 1);
    for wrong in [
        file("Other", here),
        file("CLI", "http://127.0.0.1/other"),
        file("CLI", "http://example.com/"),
    ] {
        let why = apply(&pool, &keys, &wrong).await.unwrap_err().to_string();
        assert!(why.contains(&id), "{why}");
    }
}
