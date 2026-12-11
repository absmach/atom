//! Regression coverage for session-bound self-profile updates on global humans.
//!
//! Run with:
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m51_self_profile_update -- --ignored
//! ```

use crate::common;

use async_graphql::{Request, Response};
use atom::db::Database;
use atom::{
    auth::AuthContext,
    config::Config,
    graphql::build_schema,
    keys::{ActiveKeys, LoadedKey},
    state::AppState,
};
use uuid::Uuid;

fn state(pool: Database) -> AppState {
    let primary = LoadedKey {
        kid: "test".into(),
        public_key_pem: String::new(),
        private_key_pem: String::new(),
        x_b64: String::new(),
        y_b64: String::new(),
    };
    AppState::new(
        pool,
        Config::for_tests(),
        ActiveKeys {
            primary,
            standby: None,
        },
        None,
    )
}

fn session_as(entity_id: Uuid, query: impl Into<String>) -> Request {
    session_in_tenant_as(entity_id, None, query)
}

fn session_in_tenant_as(
    entity_id: Uuid,
    tenant_id: Option<Uuid>,
    query: impl Into<String>,
) -> Request {
    request_as(
        AuthContext {
            entity_id,
            tenant_id,
            session_id: Some(Uuid::new_v4()),
            ..Default::default()
        },
        query,
    )
}

fn request_as(auth: AuthContext, query: impl Into<String>) -> Request {
    Request::new(query).data(auth)
}

fn access_token_as(entity_id: Uuid, scoped: bool, query: impl Into<String>) -> Request {
    request_as(
        AuthContext {
            entity_id,
            tenant_id: None,
            credential_id: Some(Uuid::new_v4()),
            scoped,
            ..Default::default()
        },
        query,
    )
}

fn assert_forbidden(response: &Response, context: &str) {
    assert_eq!(
        response.errors.len(),
        1,
        "{context}: expected one authorization error, got {:?}",
        response.errors
    );
    assert_eq!(response.errors[0].message, "forbidden", "{context}");
}

async fn global_human(pool: &Database) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        r#"INSERT INTO entities (id, kind, name, tenant_id, status, attributes)
           VALUES ($1, 'human', $2, NULL, 'active', $3)"#,
        r#"INSERT INTO entities (id, kind, name, tenant_id, status, attributes)
           VALUES ($1, 'human', $2, NULL, 'active', $3)"#,
    )
    .bind(id)
    .bind(format!("self-profile-{id}"))
    .bind(serde_json::json!({
        "first_name": "Old",
        "last_name": "Name",
        "email": format!("old-{id}@example.test"),
        "department": "operations"
    }))
    .execute(pool)
    .await
    .expect("insert global human");
    id
}

#[tokio::test]
#[ignore]
async fn access_tokens_cannot_use_the_session_only_self_profile_path() {
    let pool = common::pool().await;
    let caller = global_human(&pool).await;
    let schema = build_schema(state(pool.clone()));

    for (scoped, context) in [
        (false, "unscoped access token"),
        (true, "scoped access token"),
    ] {
        let response = schema
            .execute(access_token_as(
                caller,
                scoped,
                format!(
                    r#"mutation {{
                        updateEntity(
                            id: "{caller}",
                            input: {{ attributes: {{ picture: "token.png" }} }}
                        ) {{ id }}
                    }}"#
                ),
            ))
            .await;
        assert_forbidden(&response, context);
    }

    let attributes: serde_json::Value = crate::common::db::query_scalar(
        "SELECT attributes FROM entities WHERE id = $1",
        r#"SELECT attributes FROM entities WHERE id = $1"#,
    )
    .bind(caller)
    .fetch_one(&pool)
    .await
    .expect("entity after denied token updates");
    assert!(attributes.get("picture").is_none());
}

#[tokio::test]
#[ignore]
async fn self_profile_path_rejects_other_targets_and_non_global_humans() {
    let pool = common::pool().await;
    let caller = global_human(&pool).await;
    let other = global_human(&pool).await;
    let tenant_id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO tenants (id, name, status) VALUES ($1, $2, 'active')",
        r#"INSERT INTO tenants (id, name, status) VALUES ($1, $2, 'active')"#,
    )
    .bind(tenant_id)
    .bind(format!("self-profile-scope-{tenant_id}"))
    .execute(&pool)
    .await
    .expect("insert tenant");

    let tenant_human = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO entities (id, kind, name, tenant_id, status, attributes)
         VALUES ($1, 'human', $2, $3, 'active', '{}')",
        r#"INSERT INTO entities (id, kind, name, tenant_id, status, attributes)
         VALUES ($1, 'human', $2, $3, 'active', '{}')"#,
    )
    .bind(tenant_human)
    .bind(format!("tenant-human-{tenant_human}"))
    .bind(tenant_id)
    .execute(&pool)
    .await
    .expect("insert tenant human");

    let global_device = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO entities (id, kind, name, tenant_id, status, attributes)
         VALUES ($1, 'device', $2, NULL, 'active', '{}')",
        r#"INSERT INTO entities (id, kind, name, tenant_id, status, attributes)
         VALUES ($1, 'device', $2, NULL, 'active', '{}')"#,
    )
    .bind(global_device)
    .bind(format!("global-device-{global_device}"))
    .execute(&pool)
    .await
    .expect("insert global device");

    let schema = build_schema(state(pool));
    for (actor, target, context) in [
        (caller, other, "another global human"),
        (tenant_human, tenant_human, "tenant-scoped human"),
        (global_device, global_device, "non-human entity"),
    ] {
        let response = schema
            .execute(session_as(
                actor,
                format!(
                    r#"mutation {{
                        updateEntity(
                            id: "{target}",
                            input: {{ attributes: {{ picture: "not-allowed.png" }} }}
                        ) {{ id }}
                    }}"#
                ),
            ))
            .await;
        assert_forbidden(&response, context);
    }
}

#[tokio::test]
#[ignore]
async fn self_profile_name_is_normalized_and_cannot_create_login_ambiguity() {
    let pool = common::pool().await;
    let caller = global_human(&pool).await;
    let existing = global_human(&pool).await;
    let existing_name: String = crate::common::db::query_scalar(
        "SELECT name FROM entities WHERE id = $1",
        r#"SELECT name FROM entities WHERE id = $1"#,
    )
    .bind(existing)
    .fetch_one(&pool)
    .await
    .expect("existing name");
    let schema = build_schema(state(pool.clone()));

    let collision = schema
        .execute(session_as(
            caller,
            format!(
                r#"mutation {{
                    updateEntity(id: "{caller}", input: {{ name: "{existing_name}" }}) {{ id }}
                }}"#
            ),
        ))
        .await;
    assert_eq!(collision.errors.len(), 1);
    assert!(collision.errors[0]
        .message
        .contains("name is already in use by another entity"));

    let blank = schema
        .execute(session_as(
            caller,
            format!(
                r#"mutation {{ updateEntity(id: "{caller}", input: {{ name: "   " }}) {{ id }} }}"#
            ),
        ))
        .await;
    assert_eq!(blank.errors.len(), 1);
    assert_eq!(blank.errors[0].message, "name is required");

    let normalized = format!("renamed-{caller}");
    let success = schema
        .execute(session_as(
            caller,
            format!(
                r#"mutation {{
                    updateEntity(id: "{caller}", input: {{ name: "  {normalized}  " }}) {{ name }}
                }}"#
            ),
        ))
        .await;
    assert!(success.errors.is_empty(), "{:?}", success.errors);
    let persisted: String = crate::common::db::query_scalar(
        "SELECT name FROM entities WHERE id = $1",
        r#"SELECT name FROM entities WHERE id = $1"#,
    )
    .bind(caller)
    .fetch_one(&pool)
    .await
    .expect("normalized name");
    assert_eq!(persisted, normalized);
}
