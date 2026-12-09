//! GraphQL generic Atom primitive tests.
//!
//! Run with:
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m11_graphql_primitives -- --ignored
//! ```

use crate::common;

use async_graphql::Request;
use atom::db::Database;
use atom::{
    auth::AuthContext,
    config::Config,
    graphql::build_schema,
    identity::{profile_repo, repo, service},
    keys,
    models::{
        profile::{CreateProfile, CreateProfileVersion},
        tenant::Tenant,
    },
    state::AppState,
};
use serde_json::{json, Value};
use uuid::Uuid;

async fn state(pool: Database) -> AppState {
    let config = Config::for_tests();
    keys::bootstrap_if_needed(&pool, &config.signing_keys)
        .await
        .expect("bootstrap signing keys");
    let active_keys = keys::load_active_keys(&pool, &config.signing_keys)
        .await
        .expect("load signing keys");
    AppState::new(pool, config, active_keys, None)
}

fn authed(query: impl Into<String>) -> Request {
    Request::new(query).data(AuthContext {
        entity_id: common::admin_id(),
        tenant_id: None,
        session_id: None,
        ..Default::default()
    })
}

fn authed_as(entity_id: Uuid, query: impl Into<String>) -> Request {
    Request::new(query).data(AuthContext {
        entity_id,
        tenant_id: None,
        session_id: None,
        ..Default::default()
    })
}

async fn create_human(pool: &Database) -> (Uuid, String) {
    let id = Uuid::new_v4();
    let name = format!("graphql-human-{id}");
    crate::common::db::query(
        "INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')",
        r#"INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')"#,
    )
    .bind(id)
    .bind(&name)
    .execute(pool)
    .await
    .expect("insert human");
    (id, name)
}

async fn create_device(pool: &Database) -> Uuid {
    let id = Uuid::new_v4();
    let name = format!("graphql-device-{id}");
    crate::common::db::query(
        "INSERT INTO entities (id, kind, name, status) VALUES ($1, 'device', $2, 'active')",
        r#"INSERT INTO entities (id, kind, name, status) VALUES ($1, 'device', $2, 'active')"#,
    )
    .bind(id)
    .bind(name)
    .execute(pool)
    .await
    .expect("insert device");
    id
}

async fn seeded_client_profile(pool: &Database) -> Uuid {
    crate::common::db::query_scalar("SELECT id FROM profiles WHERE object_kind = 'entity' AND kind = 'device' AND key = 'client' AND tenant_id IS NULL", r#"SELECT id FROM profiles WHERE object_kind = 'entity' AND kind = 'device' AND key = 'client' AND tenant_id IS NULL"#)
    .fetch_one(pool)
    .await
    .expect("seeded client profile")
}

async fn profile_with_schema(pool: &Database, json_schema: Value) -> Uuid {
    let suffix = Uuid::new_v4();
    let profile = profile_repo::create_profile(
        pool,
        CreateProfile {
            tenant_id: None,
            object_kind: "entity".into(),
            kind: "device".into(),
            key: format!("graphql-primitive-device-{suffix}"),
            display_name: "GraphQL Primitive Device".into(),
            description: None,
            status: None,
            enforced: None,
        },
    )
    .await
    .expect("create profile");

    profile_repo::create_profile_version(
        pool,
        profile.id,
        CreateProfileVersion {
            version: 1,
            json_schema,
            ui_schema: json!({}),
            status: None,
        },
    )
    .await
    .expect("create profile version");

    profile.id
}

async fn delete_tenant_row(pool: &Database, tenant_id: Uuid) {
    let _ = crate::common::db::query_as::<Tenant>("DELETE FROM tenants WHERE id = $1 RETURNING id, name, alias, status, tags, attributes, created_by, updated_by, deleted_at, deleted_by, created_at, updated_at", r#"DELETE FROM tenants WHERE id = $1 RETURNING id, name, alias, status, tags, attributes, created_by, updated_by, deleted_at, deleted_by, created_at, updated_at"#)
        .bind(tenant_id)
        .fetch_optional(pool)
        .await;
}

#[tokio::test]
#[ignore]
async fn login_mutation_returns_token() {
    let pool = common::pool().await;
    let (entity_id, name) = create_human(&pool).await;
    service::create_password(&pool, entity_id, "test-password-123")
        .await
        .expect("create password");
    let schema = build_schema(state(pool).await);

    let response = schema
        .execute(Request::new(format!(
            r#"
            mutation {{
              login(input: {{
                identifier: "{name}",
                secret: "test-password-123"
              }}) {{
                token
                entityId
                sessionId
                expiresAt
              }}
            }}
            "#
        )))
        .await;

    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let login = &response.data.into_json().expect("json data")["login"];
    assert_eq!(login["entityId"], entity_id.to_string());
    assert!(login["token"]
        .as_str()
        .is_some_and(|token| !token.is_empty()));
    assert!(login["sessionId"].as_str().is_some());
    assert!(login["expiresAt"].as_str().is_some());
}

#[tokio::test]
#[ignore]
async fn session_query_requires_ownership_or_read_access() {
    let pool = common::pool().await;
    let (owner_id, _) = create_human(&pool).await;
    let (unrelated_id, _) = create_human(&pool).await;
    let session = repo::create_session(&pool, owner_id, 3600)
        .await
        .expect("create owner session");
    let schema = build_schema(state(pool).await);
    let query = format!(
        "query {{ session(id: \"{}\") {{ id entityId }} }}",
        session.id
    );

    let owner_response = schema.execute(authed_as(owner_id, query.clone())).await;
    assert!(
        owner_response.errors.is_empty(),
        "owner must read its session: {:?}",
        owner_response.errors
    );
    assert_eq!(
        owner_response.data.into_json().expect("owner response")["session"]["entityId"],
        owner_id.to_string()
    );

    let unrelated_response = schema.execute(authed_as(unrelated_id, query)).await;
    assert!(
        !unrelated_response.errors.is_empty(),
        "an unrelated authenticated caller must not read another entity's session"
    );
}

#[tokio::test]
#[ignore]
async fn change_own_password_requires_current_password() {
    let pool = common::pool().await;
    let (entity_id, name) = create_human(&pool).await;
    service::create_password(&pool, entity_id, "test-password-123")
        .await
        .expect("create password");
    let mut app_state = state(pool.clone()).await;
    app_state.config.events.amqp_url = Some("amqp://test.invalid".into());
    let schema = build_schema(app_state);

    let scoped = schema
        .execute(
            Request::new(
                r#"
                mutation {
                  changeOwnPassword(
                    currentPassword: "test-password-123",
                    newPassword: "new-password-123"
                  )
                }
                "#,
            )
            .data(AuthContext {
                entity_id,
                scoped: true,
                ..Default::default()
            }),
        )
        .await;
    assert!(scoped.errors.iter().any(|err| err.message == "forbidden"));

    let wrong_current = schema
        .execute(authed_as(
            entity_id,
            r#"
            mutation {
              changeOwnPassword(
                currentPassword: "wrong-password-123",
                newPassword: "new-password-123"
              )
            }
            "#,
        ))
        .await;
    assert!(!wrong_current.errors.is_empty());
    assert!(
        wrong_current.errors[0]
            .message
            .contains("current password is incorrect"),
        "{:?}",
        wrong_current.errors
    );
    let failure_count: i64 = crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM event_outbox
         WHERE event = 'credential.create'
           AND payload->>'outcome' = 'deny'
           AND payload->'details'->>'entity_id' = $1",
        r#"SELECT COUNT(*) FROM event_outbox
         WHERE event = 'credential.create'
           AND payload->>'outcome' = 'deny'
           AND payload->'details'->>'entity_id' = $1"#,
    )
    .bind(entity_id.to_string())
    .fetch_one(&pool)
    .await
    .expect("password failure outbox event");
    assert!(
        failure_count >= 1,
        "wrong password failure must be observed"
    );

    let changed = schema
        .execute(authed_as(
            entity_id,
            r#"
            mutation {
              changeOwnPassword(
                currentPassword: "test-password-123",
                newPassword: "new-password-123"
              )
            }
            "#,
        ))
        .await;
    assert!(changed.errors.is_empty(), "{:?}", changed.errors);

    let old_login = schema
        .execute(Request::new(format!(
            r#"
            mutation {{
              login(input: {{
                identifier: "{name}",
                secret: "test-password-123"
              }}) {{
                token
              }}
            }}
            "#
        )))
        .await;
    assert!(
        !old_login.errors.is_empty(),
        "old password must not remain usable"
    );

    let new_login = schema
        .execute(Request::new(format!(
            r#"
            mutation {{
              login(input: {{
                identifier: "{name}",
                secret: "new-password-123"
              }}) {{
                token
              }}
            }}
            "#
        )))
        .await;
    assert!(new_login.errors.is_empty(), "{:?}", new_login.errors);
}

#[tokio::test]
#[ignore]
async fn change_own_password_rejects_config_managed_password() {
    let pool = common::pool().await;
    let (entity_id, _) = create_human(&pool).await;
    let managed_password = "managed-password-123";
    let managed_hash = service::hash_secret(managed_password.as_bytes()).expect("hash password");
    let managed_id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO credentials (id, entity_id, kind, secret_hash, managed_by)
         VALUES ($1, $2, 'password', $3, 'config')",
        r#"INSERT INTO credentials (id, entity_id, kind, secret_hash, managed_by)
         VALUES ($1, $2, 'password', $3, 'config')"#,
    )
    .bind(managed_id)
    .bind(entity_id)
    .bind(managed_hash)
    .execute(&pool)
    .await
    .expect("insert managed password");

    let mut tx = pool.clone().begin().await.expect("begin transaction");
    let err = service::change_own_password_in_tx(
        &mut tx,
        entity_id,
        managed_password,
        "replacement-password-123",
    )
    .await
    .expect_err("config-managed password must reject API replacement");
    assert!(matches!(err, atom::error::AppError::Conflict(_)));
    tx.rollback().await.expect("roll back password change");

    let status: String = crate::common::db::query_scalar(
        "SELECT status FROM credentials WHERE id = $1",
        r#"SELECT status FROM credentials WHERE id = $1"#,
    )
    .bind(managed_id)
    .fetch_one(&pool)
    .await
    .expect("managed password status");
    assert_eq!(status, "active");
    let active_count: i64 = crate::common::db::query_scalar("SELECT COUNT(*) FROM credentials WHERE entity_id = $1 AND kind = 'password' AND status = 'active'", r#"SELECT COUNT(*) FROM credentials WHERE entity_id = $1 AND kind = 'password' AND status = 'active'"#)
    .bind(entity_id)
    .fetch_one(&pool)
    .await
    .expect("active password count");
    assert_eq!(active_count, 1);
}

#[tokio::test]
#[ignore]
async fn refresh_session_mutation_extends_current_session() {
    let pool = common::pool().await;
    let (entity_id, _) = create_human(&pool).await;
    let session = repo::create_session(&pool, entity_id, 60)
        .await
        .expect("create session");
    let schema = build_schema(state(pool.clone()).await);

    let response = schema
        .execute(
            Request::new(
                r#"
                mutation {
                  refreshSession {
                    token
                    entityId
                    sessionId
                    expiresAt
                  }
                }
                "#,
            )
            .data(AuthContext {
                entity_id,
                tenant_id: None,
                session_id: Some(session.id),
                ..Default::default()
            }),
        )
        .await;

    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let refresh = &response.data.into_json().expect("json data")["refreshSession"];
    assert_eq!(refresh["entityId"], entity_id.to_string());
    assert_eq!(refresh["sessionId"], session.id.to_string());
    assert!(refresh["token"]
        .as_str()
        .is_some_and(|token| !token.is_empty()));
    assert!(refresh["expiresAt"].as_str().is_some());

    let refreshed_expires_at: chrono::DateTime<chrono::Utc> = crate::common::db::query_scalar(
        "SELECT expires_at FROM sessions WHERE id = $1",
        r#"SELECT expires_at FROM sessions WHERE id = $1"#,
    )
    .bind(session.id)
    .fetch_one(&pool)
    .await
    .expect("refreshed session expiry");
    assert!(refreshed_expires_at > session.expires_at);
}

#[tokio::test]
#[ignore]
async fn refresh_session_mutation_requires_session_token() {
    let pool = common::pool().await;
    let (entity_id, _) = create_human(&pool).await;
    let schema = build_schema(state(pool).await);

    let response = schema
        .execute(
            Request::new(
                r#"
                mutation {
                  refreshSession {
                    token
                  }
                }
                "#,
            )
            .data(AuthContext {
                entity_id,
                tenant_id: None,
                session_id: None,
                ..Default::default()
            }),
        )
        .await;

    assert!(response.errors.iter().any(|err| {
        err.message
            .contains("session refresh requires a session token")
    }));
}

#[tokio::test]
#[ignore]
async fn login_mutation_accepts_entity_uuid_identifier() {
    let pool = common::pool().await;
    let (entity_id, _) = create_human(&pool).await;
    service::create_password(&pool, entity_id, "test-password-123")
        .await
        .expect("create password");
    let schema = build_schema(state(pool).await);

    let response = schema
        .execute(Request::new(format!(
            r#"
            mutation {{
              login(input: {{
                identifier: "{entity_id}",
                secret: "test-password-123"
              }}) {{
                token
                entityId
                sessionId
              }}
            }}
            "#
        )))
        .await;

    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let login = &response.data.into_json().expect("json data")["login"];
    assert_eq!(login["entityId"], entity_id.to_string());
    assert!(login["token"]
        .as_str()
        .is_some_and(|token| !token.is_empty()));
    assert!(login["sessionId"].as_str().is_some());
}

#[tokio::test]
#[ignore]
async fn login_mutation_accepts_email_attribute_for_admin_created_password() {
    let pool = common::pool().await;
    let tenant_id: Uuid = crate::common::db::query_scalar(
        "INSERT INTO tenants (name, alias) VALUES ($1, $2) RETURNING id",
        r#"INSERT INTO tenants (name, alias) VALUES ($1, $2) RETURNING id"#,
    )
    .bind(format!("graphql-login-tenant-{}", Uuid::new_v4()))
    .bind(format!("login-{}", Uuid::new_v4().simple()))
    .fetch_one(&pool)
    .await
    .expect("insert tenant");
    let entity_id = Uuid::new_v4();
    let name = format!("graphql-human-{entity_id}");
    let email = format!("{name}@example.test");
    crate::common::db::query(
        r#"INSERT INTO entities (id, kind, name, tenant_id, status, attributes)
           VALUES ($1, 'human', $2, $3, 'active', $4)"#,
        r#"INSERT INTO entities (id, kind, name, tenant_id, status, attributes)
           VALUES ($1, 'human', $2, $3, 'active', $4)"#,
    )
    .bind(entity_id)
    .bind(&name)
    .bind(tenant_id)
    .bind(json!({"email": email}))
    .execute(&pool)
    .await
    .expect("insert human");
    // A login email is kept in entity_emails (callers keep no attributes).
    crate::common::db::query(
        "INSERT INTO entity_emails (entity_id, email, verified_at) VALUES ($1, $2, now())",
        "INSERT INTO entity_emails (id, entity_id, email, verified_at) VALUES (lower(hex(randomblob(16))), $1, $2, CURRENT_TIMESTAMP)",
    )
    .bind(entity_id)
    .bind(email.to_ascii_lowercase())
    .execute(&pool)
    .await
    .expect("email identity");
    service::create_password(&pool, entity_id, "test-password-123")
        .await
        .expect("create password");
    let schema = build_schema(state(pool).await);

    let response = schema
        .execute(Request::new(format!(
            r#"
            mutation {{
              login(input: {{
                identifier: "{email}",
                secret: "test-password-123"
              }}) {{
                token
                entityId
                sessionId
              }}
            }}
            "#
        )))
        .await;

    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let login = &response.data.into_json().expect("json data")["login"];
    assert_eq!(login["entityId"], entity_id.to_string());
    assert!(login["token"]
        .as_str()
        .is_some_and(|token| !token.is_empty()));
    assert!(login["sessionId"].as_str().is_some());
}

#[tokio::test]
#[ignore]
async fn login_mutation_accepts_canonical_email_with_unqualified_password() {
    let pool = common::pool().await;
    let (entity_id, name) = create_human(&pool).await;
    let email = format!("{name}@example.test");
    crate::common::db::query("INSERT INTO entity_emails (id, entity_id, email, verified_at) VALUES ($1, $2, $3, now())", r#"INSERT INTO entity_emails (id, entity_id, email, verified_at) VALUES ($1, $2, $3, now())"#)
    .bind(Uuid::new_v4())
    .bind(entity_id)
    .bind(&email)
    .execute(&pool)
    .await
    .expect("insert email");
    service::create_password(&pool, entity_id, "test-password-123")
        .await
        .expect("create password");
    let schema = build_schema(state(pool).await);

    let response = schema
        .execute(Request::new(format!(
            r#"
            mutation {{
              login(input: {{
                identifier: "{email}",
                secret: "test-password-123"
              }}) {{
                token
                entityId
                sessionId
              }}
            }}
            "#
        )))
        .await;

    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let login = &response.data.into_json().expect("json data")["login"];
    assert_eq!(login["entityId"], entity_id.to_string());
    assert!(login["token"]
        .as_str()
        .is_some_and(|token| !token.is_empty()));
    assert!(login["sessionId"].as_str().is_some());
}

#[tokio::test]
#[ignore]
async fn create_password_allows_legacy_device_secret_and_login_by_uuid() {
    let pool = common::pool().await;
    let entity_id = create_device(&pool).await;
    service::create_password(&pool, entity_id, "device1")
        .await
        .expect("create device password");
    let schema = build_schema(state(pool).await);

    let response = schema
        .execute(Request::new(format!(
            r#"
            mutation {{
              login(input: {{
                identifier: "{entity_id}",
                secret: "device1"
              }}) {{
                token
                entityId
              }}
            }}
            "#
        )))
        .await;

    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let login = &response.data.into_json().expect("json data")["login"];
    assert_eq!(login["entityId"], entity_id.to_string());
    assert!(login["token"]
        .as_str()
        .is_some_and(|token| !token.is_empty()));
}

#[tokio::test]
#[ignore]
async fn create_list_and_get_tenant() {
    let pool = common::pool().await;
    let schema = build_schema(state(pool.clone()).await);
    let name = format!("graphql-tenant-{}", Uuid::new_v4());
    let alias = format!("graphql-alias-{}", Uuid::new_v4());

    let created = schema
        .execute(authed(format!(
            r#"
            mutation {{
              createTenant(input: {{
                name: "{name}",
                alias: "{alias}",
                tags: ["graphql"],
                attributes: {{ source: "graphql" }}
              }}) {{
                id
                name
                alias
                status
                tags
                attributes
              }}
            }}
            "#
        )))
        .await;
    assert!(created.errors.is_empty(), "{:?}", created.errors);
    let tenant = &created.data.into_json().expect("json data")["createTenant"];
    let tenant_id = tenant["id"].as_str().expect("tenant id").to_owned();
    assert_eq!(tenant["name"], name);
    assert_eq!(tenant["status"], "active");

    let listed = schema
        .execute(authed(format!(
            r#"
            {{
              tenants(name: "{name}") {{
                items {{ id name alias }}
                total
              }}
            }}
            "#
        )))
        .await;
    assert!(listed.errors.is_empty(), "{:?}", listed.errors);
    let data = listed.data.into_json().expect("json data");
    assert!(data["tenants"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .any(|item| item["id"] == tenant_id));

    let fetched = schema
        .execute(authed(format!(
            r#"
            {{
              tenant(id: "{tenant_id}") {{
                id
                name
                alias
              }}
            }}
            "#
        )))
        .await;
    assert!(fetched.errors.is_empty(), "{:?}", fetched.errors);
    assert_eq!(
        fetched.data.into_json().expect("json data")["tenant"]["id"],
        tenant_id
    );

    let cleared = schema
        .execute(authed(format!(
            r#"
            mutation {{
              updateTenant(id: "{tenant_id}", input: {{ alias: null }}) {{
                id
                alias
              }}
            }}
            "#
        )))
        .await;
    assert!(cleared.errors.is_empty(), "{:?}", cleared.errors);
    assert!(
        cleared.data.into_json().expect("json data")["updateTenant"]["alias"].is_null(),
        "explicit GraphQL null must clear an existing alias"
    );

    delete_tenant_row(&pool, tenant_id.parse().expect("tenant uuid")).await;
}

#[tokio::test]
#[ignore]
async fn create_list_and_get_resource_channel() {
    let pool = common::pool().await;
    let schema = build_schema(state(pool).await);
    let name = format!("graphql-channel-{}", Uuid::new_v4());

    let created = schema
        .execute(authed(format!(
            r#"
            mutation {{
              createResource(input: {{
                kind: "channel",
                name: "{name}",
                attributes: {{ source: "graphql" }}
              }}) {{
                id
                kind
                name
                attributes
              }}
            }}
            "#
        )))
        .await;
    assert!(created.errors.is_empty(), "{:?}", created.errors);
    let resource = &created.data.into_json().expect("json data")["createResource"];
    let resource_id = resource["id"].as_str().expect("resource id").to_owned();
    assert_eq!(resource["kind"], "channel");
    assert_eq!(resource["name"], name);

    let listed = schema
        .execute(authed(
            r#"
            {
              resources(kind: "channel") {
                items { id kind name }
                total
              }
            }
            "#,
        ))
        .await;
    assert!(listed.errors.is_empty(), "{:?}", listed.errors);
    let data = listed.data.into_json().expect("json data");
    assert!(data["resources"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .any(|item| item["id"] == resource_id));

    let fetched = schema
        .execute(authed(format!(
            r#"
            {{
              resource(id: "{resource_id}") {{
                id
                kind
                name
              }}
            }}
            "#
        )))
        .await;
    assert!(fetched.errors.is_empty(), "{:?}", fetched.errors);
    assert_eq!(
        fetched.data.into_json().expect("json data")["resource"]["id"],
        resource_id
    );
}

#[tokio::test]
#[ignore]
async fn resources_query_filters_by_attributes_contains() {
    let pool = common::pool().await;
    let schema = build_schema(state(pool).await);
    let marker = format!("graphql-attrs-{}", Uuid::new_v4());

    let active = schema
        .execute(authed(format!(
            r#"
            mutation {{
              createResource(input: {{
                kind: "alarm",
                name: "active-alarm-{marker}",
                attributes: {{ marker: "{marker}", status: "active", severity: 90 }}
              }}) {{
                id
              }}
            }}
            "#
        )))
        .await;
    assert!(active.errors.is_empty(), "{:?}", active.errors);
    let active_id = active.data.into_json().expect("json data")["createResource"]["id"]
        .as_str()
        .expect("active id")
        .to_owned();

    let cleared = schema
        .execute(authed(format!(
            r#"
            mutation {{
              createResource(input: {{
                kind: "alarm",
                name: "cleared-alarm-{marker}",
                attributes: {{ marker: "{marker}", status: "cleared", severity: 90 }}
              }}) {{
                id
              }}
            }}
            "#
        )))
        .await;
    assert!(cleared.errors.is_empty(), "{:?}", cleared.errors);
    let cleared_id = cleared.data.into_json().expect("json data")["createResource"]["id"]
        .as_str()
        .expect("cleared id")
        .to_owned();

    let listed = schema
        .execute(authed(format!(
            r#"
            {{
              resources(
                kind: "alarm",
                attributesContains: {{ marker: "{marker}", status: "active", severity: 90 }}
              ) {{
                items {{ id kind attributes }}
                total
              }}
            }}
            "#
        )))
        .await;
    assert!(listed.errors.is_empty(), "{:?}", listed.errors);
    let data = listed.data.into_json().expect("json data");
    let items = data["resources"]["items"].as_array().expect("items");
    assert_eq!(data["resources"]["total"], 1);
    assert!(items.iter().any(|item| item["id"] == active_id));
    assert!(!items.iter().any(|item| item["id"] == cleared_id));
}

#[tokio::test]
#[ignore]
async fn create_entity_with_profile_still_derives_kind() {
    let pool = common::pool().await;
    let profile_id = seeded_client_profile(&pool).await;
    let schema = build_schema(state(pool).await);
    let name = format!("graphql-client-{}", Uuid::new_v4());

    let response = schema
        .execute(authed(format!(
            r#"
            mutation {{
              createEntity(input: {{
                profileId: "{profile_id}",
                name: "{name}",
                attributes: {{ serial_no: "WM-001" }}
              }}) {{
                id
                kind
                profileId
                profileVersionId
                attributes
              }}
            }}
            "#
        )))
        .await;

    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let entity = &response.data.into_json().expect("json data")["createEntity"];
    assert_eq!(entity["kind"], "device");
    assert_eq!(entity["profileId"], profile_id.to_string());
    assert!(entity["profileVersionId"].as_str().is_some());
    // Callers keep no attributes now: an app declares fields instead.
}

#[tokio::test]
#[ignore]
async fn create_entity_with_kind_enum_still_works() {
    let pool = common::pool().await;
    let schema = build_schema(state(pool).await);
    let name = format!("graphql-service-{}", Uuid::new_v4());

    let response = schema
        .execute(authed(format!(
            r#"
            mutation {{
              createEntity(input: {{
                kind: service,
                name: "{name}",
                attributes: {{ role: "worker" }}
              }}) {{
                id
                kind
                name
                attributes
              }}
            }}
            "#
        )))
        .await;

    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let entity = &response.data.into_json().expect("json data")["createEntity"];
    assert_eq!(entity["kind"], "service");
    assert_eq!(entity["name"], name);
}

#[tokio::test]
#[ignore]
async fn create_entity_schema_validation_failure_still_errors() {
    let pool = common::pool().await;
    let profile_id = profile_with_schema(
        &pool,
        json!({
            "type": "object",
            "required": ["serial_no"],
            "properties": {
                "serial_no": { "type": "string" }
            }
        }),
    )
    .await;
    let schema = build_schema(state(pool).await);
    let name = format!("graphql-schema-fail-{}", Uuid::new_v4());

    let response = schema
        .execute(authed(format!(
            r#"
            mutation {{
              createEntity(input: {{
                profileId: "{profile_id}",
                name: "{name}",
                attributes: {{}}
              }}) {{
                id
              }}
            }}
            "#
        )))
        .await;

    assert!(!response.errors.is_empty());
    assert!(response.errors[0].message.contains("schema validation"));
}
