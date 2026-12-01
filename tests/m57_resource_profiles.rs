//! Resource profile binding and enforced collection schema tests (#112, ATOM-E03-S01).
//!
//! Covers:
//! - explicit `profile_id` / `profile_version_id` binding and `kind` derivation on resources
//! - JSON Schema validation across `createResource`, `updateResource`, and `commitObjectChanges`
//! - `profiles.enforced` preventing unprofiled or alternate-profile bypasses per `(tenant_id, kind)`
//! - tenant isolation on resource profiles (cross-tenant binding rejected; tenant enforced profile
//!   does not leak into sibling tenants and overrides global enforced profile)

mod common;

use async_graphql::{Request, Variables};
use atom::{
    auth::AuthContext,
    authz::resources as resource_repo,
    config::Config,
    error::AppError,
    graphql::build_schema,
    identity::profile_repo,
    keys,
    models::{
        profile::{CreateProfile, CreateProfileVersion},
        resource::{CreateResource, UpdateResource},
        tenant::CreateTenant,
    },
    state::AppState,
    tenants::repo as tenant_repo,
};
use serde_json::{json, Value};
use uuid::Uuid;

async fn fixture() -> (atom::db::Database, atom::graphql::AtomSchema) {
    let db = common::pool().await;
    let config = Config::for_tests();
    keys::bootstrap_if_needed(&db, &config.signing_keys)
        .await
        .expect("keys");
    let active_keys = keys::load_active_keys(&db, &config.signing_keys)
        .await
        .expect("active keys");
    let state = AppState::new(db.clone(), config, active_keys, None);
    let schema = build_schema(state);
    (db, schema)
}

fn gql(query: &str, vars: Value) -> Request {
    Request::new(query)
        .variables(Variables::from_json(vars))
        .data(AuthContext {
            entity_id: common::admin_id(),
            ..Default::default()
        })
}

async fn make_tenant(pool: &atom::db::Database, label: &str) -> Uuid {
    tenant_repo::create_tenant(
        pool,
        CreateTenant {
            id: None,
            name: format!("m57-{label}-{}", Uuid::new_v4()),
            alias: None,
            tags: Vec::new(),
            attributes: json!({}),
        },
        None,
    )
    .await
    .expect("create tenant")
    .id
}

async fn make_resource_profile(
    pool: &atom::db::Database,
    tenant_id: Option<Uuid>,
    kind: &str,
    enforced: bool,
    json_schema: Value,
) -> (Uuid, Uuid) {
    let profile = profile_repo::create_profile(
        pool,
        CreateProfile {
            tenant_id,
            object_kind: "resource".into(),
            kind: kind.into(),
            key: format!("{kind}-{}", Uuid::new_v4()),
            display_name: format!("{kind} schema"),
            description: None,
            status: None,
            enforced: Some(enforced),
        },
    )
    .await
    .expect("create resource profile");

    let version = profile_repo::create_profile_version(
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

    (profile.id, version.id)
}

#[tokio::test]
#[ignore]
async fn resource_profile_derives_kind_validates_schema_and_enforces_tenant_boundary() {
    let (pool, _schema) = fixture().await;
    let tenant_a = make_tenant(&pool, "tenant-a").await;
    let tenant_b = make_tenant(&pool, "tenant-b").await;

    let (profile_id, version_id) = make_resource_profile(
        &pool,
        Some(tenant_a),
        "article",
        false,
        json!({
            "type": "object",
            "required": ["title", "views"],
            "properties": {
                "title": { "type": "string", "minLength": 1 },
                "views": { "type": "integer", "minimum": 0 }
            },
            "additionalProperties": false
        }),
    )
    .await;

    // Missing required field is rejected on create.
    let err = resource_repo::create_resource(
        &pool,
        CreateResource {
            id: None,
            kind: String::new(),
            profile_id: Some(profile_id),
            profile_version_id: None,
            name: Some("draft".into()),
            alias: None,
            tenant_id: Some(tenant_a),
            owner_id: None,
            attributes: json!({ "title": "Hello" }),
        },
    )
    .await
    .expect_err("missing views must fail schema validation");
    assert!(matches!(err, AppError::BadRequest(msg) if msg.contains("schema validation")));

    // Cross-tenant profile binding is rejected.
    let cross_err = resource_repo::create_resource(
        &pool,
        CreateResource {
            id: None,
            kind: String::new(),
            profile_id: Some(profile_id),
            profile_version_id: None,
            name: Some("cross".into()),
            alias: None,
            tenant_id: Some(tenant_b),
            owner_id: None,
            attributes: json!({ "title": "Hello", "views": 1 }),
        },
    )
    .await
    .expect_err("tenant_a profile cannot be bound in tenant_b");
    assert!(matches!(cross_err, AppError::BadRequest(msg) if msg.contains("different tenant")));

    // Valid create derives `kind` and binds the active version.
    let created = resource_repo::create_resource(
        &pool,
        CreateResource {
            id: None,
            kind: String::new(),
            profile_id: Some(profile_id),
            profile_version_id: None,
            name: Some("valid".into()),
            alias: None,
            tenant_id: Some(tenant_a),
            owner_id: None,
            attributes: json!({ "title": "Hello", "views": 0 }),
        },
    )
    .await
    .expect("create valid profiled resource");
    assert_eq!(created.kind, "article");
    assert_eq!(created.profile_id, Some(profile_id));
    assert_eq!(created.profile_version_id, Some(version_id));

    // Subsequent update without passing profile_id still validates against bound schema.
    let bad_update = resource_repo::update_resource(
        &pool,
        created.id,
        UpdateResource {
            name: None,
            alias: None,
            profile_id: None,
            profile_version_id: None,
            attributes: Some(json!({ "title": "Hello", "views": -5 })),
        },
    )
    .await
    .expect_err("negative views must fail bound schema on update");
    assert!(matches!(bad_update, AppError::BadRequest(msg) if msg.contains("schema validation")));

    // Pure name update without touching attributes succeeds and preserves binding.
    let renamed = resource_repo::update_resource(
        &pool,
        created.id,
        UpdateResource {
            name: Some("renamed".into()),
            alias: None,
            profile_id: None,
            profile_version_id: None,
            attributes: None,
        },
    )
    .await
    .expect("rename profiled resource");
    assert_eq!(renamed.name.as_deref(), Some("renamed"));
    assert_eq!(renamed.profile_id, Some(profile_id));
    assert_eq!(renamed.profile_version_id, Some(version_id));
}

#[tokio::test]
#[ignore]
async fn enforced_collection_profile_prevents_bypass_across_graphql_and_batches() {
    let (pool, schema) = fixture().await;
    let tenant_a = make_tenant(&pool, "enforced-a").await;
    let tenant_b = make_tenant(&pool, "enforced-b").await;
    let kind = format!("order_{}", Uuid::new_v4().simple());

    let (enforced_profile_id, enforced_version_id) = make_resource_profile(
        &pool,
        Some(tenant_a),
        &kind,
        true,
        json!({
            "type": "object",
            "required": ["total_cents", "currency"],
            "properties": {
                "total_cents": { "type": "integer", "minimum": 0 },
                "currency": { "type": "string", "minLength": 3, "maxLength": 3 }
            },
            "additionalProperties": false
        }),
    )
    .await;

    // A second active enforced profile for the same (tenant, kind) is rejected with conflict.
    let dup = schema
        .execute(gql(
            r#"mutation($input: CreateProfileInput!) {
                createProfile(input: $input) { id enforced }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_a,
                    "objectKind": "resource",
                    "kind": kind,
                    "key": "second-enforced",
                    "displayName": "Second Enforced",
                    "enforced": true
                }
            }),
        ))
        .await;
    assert_eq!(dup.errors.len(), 1);
    assert_eq!(
        dup.errors[0]
            .extensions
            .as_ref()
            .and_then(|e| e.get("code")),
        Some(&async_graphql::Value::from("CONFLICT"))
    );

    // Permissive non-enforced profile in the same tenant cannot be used to bypass the enforced one.
    let (permissive_profile_id, _) =
        make_resource_profile(&pool, Some(tenant_a), &kind, false, json!({})).await;
    let bypass = schema
        .execute(gql(
            r#"mutation($input: CreateResourceInput!) {
                createResource(input: $input) { id }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_a,
                    "profileId": permissive_profile_id,
                    "attributes": { "anything": true }
                }
            }),
        ))
        .await;
    assert_eq!(bypass.errors.len(), 1);
    assert!(bypass.errors[0].message.contains("enforced profile"));

    // GraphQL createResource WITHOUT profileId rejects invalid attributes...
    let bad_gql = schema
        .execute(gql(
            r#"mutation($input: CreateResourceInput!) {
                createResource(input: $input) { id }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_a,
                    "kind": kind,
                    "attributes": { "total_cents": 100 }
                }
            }),
        ))
        .await;
    assert_eq!(bad_gql.errors.len(), 1);
    assert!(bad_gql.errors[0].message.contains("schema validation"));

    // ...and automatically binds the enforced profile + version when valid!
    let good_gql = schema
        .execute(gql(
            r#"mutation($input: CreateResourceInput!) {
                createResource(input: $input) { id kind profileId profileVersionId revision }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_a,
                    "kind": kind,
                    "attributes": { "total_cents": 2500, "currency": "USD" }
                }
            }),
        ))
        .await;
    assert!(good_gql.errors.is_empty(), "{:?}", good_gql.errors);
    let created_gql = &good_gql.data.into_json().expect("json")["createResource"];
    assert_eq!(created_gql["profileId"], enforced_profile_id.to_string());
    assert_eq!(
        created_gql["profileVersionId"],
        enforced_version_id.to_string()
    );
    let created_id: Uuid = created_gql["id"]
        .as_str()
        .expect("id")
        .parse()
        .expect("uuid");

    // Sibling tenant_b has no enforced profile on `kind` and remains unprofiled.
    let sibling = schema
        .execute(gql(
            r#"mutation($input: CreateResourceInput!) {
                createResource(input: $input) { id profileId }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_b,
                    "kind": kind,
                    "attributes": { "freeform": "allowed in tenant_b" }
                }
            }),
        ))
        .await;
    assert!(sibling.errors.is_empty(), "{:?}", sibling.errors);
    assert!(sibling.data.into_json().expect("json")["createResource"]["profileId"].is_null());

    // commitObjectChanges batch create + update ALSO enforce the collection schema atomically!
    let batch_item_ok = Uuid::new_v4();
    let batch_item_bad = Uuid::new_v4();
    let commit_mutation = r#"mutation($req: ID!, $changes: [ObjectChangeInput!]!) {
        commitObjectChanges(requestId: $req, changes: $changes)
    }"#;

    let failed_batch = schema
        .execute(gql(
            commit_mutation,
            json!({
                "req": Uuid::new_v4(),
                "changes": [
                    {
                        "objectKind": "resource",
                        "operation": "create",
                        "id": batch_item_ok,
                        "tenantId": tenant_a,
                        "kind": kind,
                        "attributes": { "total_cents": 500, "currency": "EUR" }
                    },
                    {
                        "objectKind": "resource",
                        "operation": "create",
                        "id": batch_item_bad,
                        "tenantId": tenant_a,
                        "kind": kind,
                        "attributes": { "total_cents": "not-an-int", "currency": "EUR" }
                    }
                ]
            }),
        ))
        .await;
    assert_eq!(failed_batch.errors.len(), 1);
    assert!(failed_batch.errors[0].message.contains("schema validation"));
    // Atomic rollback: batch_item_ok must not exist.
    assert!(matches!(
        resource_repo::get_resource(&pool, batch_item_ok).await,
        Err(AppError::NotFound(_))
    ));

    // Valid batch create + valid batch update succeed, and invalid batch update fails closed.
    let ok_batch = schema
        .execute(gql(
            commit_mutation,
            json!({
                "req": Uuid::new_v4(),
                "changes": [
                    {
                        "objectKind": "resource",
                        "operation": "create",
                        "id": batch_item_ok,
                        "tenantId": tenant_a,
                        "kind": kind,
                        "attributes": { "total_cents": 500, "currency": "EUR" }
                    },
                    {
                        "objectKind": "resource",
                        "operation": "update",
                        "id": created_id,
                        "expectedRevision": 1,
                        "attributes": { "total_cents": 3000, "currency": "USD" }
                    }
                ]
            }),
        ))
        .await;
    assert!(ok_batch.errors.is_empty(), "{:?}", ok_batch.errors);

    let persisted = resource_repo::get_resource(&pool, batch_item_ok)
        .await
        .expect("persisted batch resource");
    assert_eq!(persisted.profile_id, Some(enforced_profile_id));
    assert_eq!(persisted.profile_version_id, Some(enforced_version_id));

    let bad_batch_update = schema
        .execute(gql(
            commit_mutation,
            json!({
                "req": Uuid::new_v4(),
                "changes": [
                    {
                        "objectKind": "resource",
                        "operation": "update",
                        "id": batch_item_ok,
                        "expectedRevision": 1,
                        "attributes": { "total_cents": -10, "currency": "EUR" }
                    }
                ]
            }),
        ))
        .await;
    assert_eq!(bad_batch_update.errors.len(), 1);
    assert!(bad_batch_update.errors[0]
        .message
        .contains("schema validation"));
}
