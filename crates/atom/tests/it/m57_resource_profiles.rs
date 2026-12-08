//! Resource profile binding and enforced collection schema tests (#112, ATOM-E03-S01).
//!
//! Covers:
//! - explicit `profile_id` / `profile_version_id` binding and `kind` derivation on resources
//! - JSON Schema validation across `createResource`, `updateResource`, and `commitObjectChanges`
//! - `profiles.enforced` preventing unprofiled or alternate-profile bypasses per `(tenant_id, kind)`
//! - tenant isolation on resource profiles (cross-tenant binding rejected; tenant enforced profile
//!   does not leak into sibling tenants and overrides global enforced profile)

use crate::common;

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
        profile::{CreateProfile, CreateProfileVersion, UpdateProfile, UpdateProfileVersion},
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

#[tokio::test]
#[ignore]
async fn global_enforced_profile_applies_across_tenants_and_is_overridden_by_tenant_enforced_profile(
) {
    let (pool, schema) = fixture().await;
    let tenant_a = make_tenant(&pool, "global-override-a").await;
    let tenant_b = make_tenant(&pool, "global-override-b").await;
    let kind = format!("global_widget_{}", Uuid::new_v4().simple());

    let (global_profile_id, global_version_id) = make_resource_profile(
        &pool,
        None,
        &kind,
        true,
        json!({
            "type": "object",
            "required": ["region"],
            "properties": {
                "region": { "type": "string", "minLength": 2 }
            },
            "additionalProperties": false
        }),
    )
    .await;

    // Both tenant_a and tenant_b (and platform scope) enforce the global profile.
    for tenant in [Some(tenant_a), Some(tenant_b), None] {
        let invalid = resource_repo::create_resource(
            &pool,
            CreateResource {
                id: None,
                kind: kind.clone(),
                profile_id: None,
                profile_version_id: None,
                name: None,
                alias: None,
                tenant_id: tenant,
                owner_id: None,
                attributes: json!({ "wrong": true }),
            },
        )
        .await
        .expect_err("global enforced profile must reject invalid attributes");
        assert!(matches!(invalid, AppError::BadRequest(msg) if msg.contains("schema validation")));

        let created = resource_repo::create_resource(
            &pool,
            CreateResource {
                id: None,
                kind: kind.clone(),
                profile_id: None,
                profile_version_id: None,
                name: None,
                alias: None,
                tenant_id: tenant,
                owner_id: None,
                attributes: json!({ "region": "us-east" }),
            },
        )
        .await
        .expect("global enforced profile should bind when valid");
        assert_eq!(created.profile_id, Some(global_profile_id));
        assert_eq!(created.profile_version_id, Some(global_version_id));
    }

    // Tenant A adds its own enforced profile for `kind`, overriding the global one for Tenant A only.
    let (tenant_a_profile_id, tenant_a_version_id) = make_resource_profile(
        &pool,
        Some(tenant_a),
        &kind,
        true,
        json!({
            "type": "object",
            "required": ["zone"],
            "properties": {
                "zone": { "type": "string", "minLength": 2 }
            },
            "additionalProperties": false
        }),
    )
    .await;

    // Explicitly passing the global profile in tenant_a is now blocked by tenant_a's override.
    let global_bypass = schema
        .execute(gql(
            r#"mutation($input: CreateResourceInput!) {
                createResource(input: $input) { id }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_a,
                    "profileId": global_profile_id,
                    "attributes": { "region": "us-east" }
                }
            }),
        ))
        .await;
    assert_eq!(global_bypass.errors.len(), 1);
    assert!(global_bypass.errors[0].message.contains("enforced profile"));

    // Tenant A enforces the tenant-scoped schema and binds tenant_a's profile.
    let tenant_a_res = resource_repo::create_resource(
        &pool,
        CreateResource {
            id: None,
            kind: kind.clone(),
            profile_id: None,
            profile_version_id: None,
            name: None,
            alias: None,
            tenant_id: Some(tenant_a),
            owner_id: None,
            attributes: json!({ "zone": "az1" }),
        },
    )
    .await
    .expect("tenant_a should enforce tenant-scoped override");
    assert_eq!(tenant_a_res.profile_id, Some(tenant_a_profile_id));
    assert_eq!(tenant_a_res.profile_version_id, Some(tenant_a_version_id));

    // Tenant B still enforces the global profile.
    let tenant_b_res = resource_repo::create_resource(
        &pool,
        CreateResource {
            id: None,
            kind: kind.clone(),
            profile_id: None,
            profile_version_id: None,
            name: None,
            alias: None,
            tenant_id: Some(tenant_b),
            owner_id: None,
            attributes: json!({ "region": "eu-west" }),
        },
    )
    .await
    .expect("tenant_b should still enforce global profile");
    assert_eq!(tenant_b_res.profile_id, Some(global_profile_id));
    assert_eq!(tenant_b_res.profile_version_id, Some(global_version_id));
}

#[tokio::test]
#[ignore]
async fn explicit_version_binding_and_invalid_profile_references_are_handled_strictly() {
    let (pool, schema) = fixture().await;
    let tenant = make_tenant(&pool, "versions").await;
    let kind = format!("doc_{}", Uuid::new_v4().simple());

    let (profile_id, v1_id) = make_resource_profile(
        &pool,
        Some(tenant),
        &kind,
        false,
        json!({
            "type": "object",
            "required": ["legacy"],
            "properties": { "legacy": { "type": "string" } },
            "additionalProperties": false
        }),
    )
    .await;

    let v2 = profile_repo::create_profile_version(
        &pool,
        profile_id,
        CreateProfileVersion {
            version: 2,
            json_schema: json!({
                "type": "object",
                "required": ["modern"],
                "properties": { "modern": { "type": "integer" } },
                "additionalProperties": false
            }),
            ui_schema: json!({}),
            status: Some("active".into()),
        },
    )
    .await
    .expect("create v2");

    let v3_disabled = profile_repo::create_profile_version(
        &pool,
        profile_id,
        CreateProfileVersion {
            version: 3,
            json_schema: json!({}),
            ui_schema: json!({}),
            status: Some("disabled".into()),
        },
    )
    .await
    .expect("create disabled v3");

    let (_other_profile_id, other_version_id) =
        make_resource_profile(&pool, Some(tenant), &kind, false, json!({})).await;

    let entity_profile = profile_repo::create_profile(
        &pool,
        CreateProfile {
            tenant_id: Some(tenant),
            object_kind: "entity".into(),
            kind: "device".into(),
            key: format!("entity-dev-{}", Uuid::new_v4()),
            display_name: "Device".into(),
            description: None,
            status: None,
            enforced: None,
        },
    )
    .await
    .expect("create entity profile");
    profile_repo::create_profile_version(
        &pool,
        entity_profile.id,
        CreateProfileVersion {
            version: 1,
            json_schema: json!({}),
            ui_schema: json!({}),
            status: None,
        },
    )
    .await
    .expect("create entity profile version");

    // Explicit v1 binding validates against v1 rather than latest active v2.
    let bound_v1 = schema
        .execute(gql(
            r#"mutation($input: CreateResourceInput!) {
                createResource(input: $input) { id profileId profileVersionId }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant,
                    "profileId": profile_id,
                    "profileVersionId": v1_id,
                    "attributes": { "legacy": "ok" }
                }
            }),
        ))
        .await;
    assert!(bound_v1.errors.is_empty(), "{:?}", bound_v1.errors);
    let created_v1 = &bound_v1.data.into_json().expect("json")["createResource"];
    assert_eq!(created_v1["profileId"], profile_id.to_string());
    assert_eq!(created_v1["profileVersionId"], v1_id.to_string());
    assert_ne!(v1_id, v2.id);

    // Disabled profileVersionId is rejected.
    let disabled_res = resource_repo::create_resource(
        &pool,
        CreateResource {
            id: None,
            kind: String::new(),
            profile_id: Some(profile_id),
            profile_version_id: Some(v3_disabled.id),
            name: None,
            alias: None,
            tenant_id: Some(tenant),
            owner_id: None,
            attributes: json!({}),
        },
    )
    .await
    .expect_err("disabled version must be rejected");
    assert!(matches!(disabled_res, AppError::BadRequest(msg) if msg.contains("disabled")));

    // Cross-profile profileVersionId is rejected.
    let cross_version = resource_repo::create_resource(
        &pool,
        CreateResource {
            id: None,
            kind: String::new(),
            profile_id: Some(profile_id),
            profile_version_id: Some(other_version_id),
            name: None,
            alias: None,
            tenant_id: Some(tenant),
            owner_id: None,
            attributes: json!({}),
        },
    )
    .await
    .expect_err("cross-profile version must be rejected");
    assert!(matches!(cross_version, AppError::BadRequest(msg) if msg.contains("does not belong")));

    // profileVersionId without profileId is rejected.
    let orphan_version = resource_repo::create_resource(
        &pool,
        CreateResource {
            id: None,
            kind: kind.clone(),
            profile_id: None,
            profile_version_id: Some(v1_id),
            name: None,
            alias: None,
            tenant_id: Some(tenant),
            owner_id: None,
            attributes: json!({ "legacy": "ok" }),
        },
    )
    .await
    .expect_err("profileVersionId without profileId must be rejected");
    assert!(
        matches!(orphan_version, AppError::BadRequest(msg) if msg.contains("requires profile_id"))
    );

    // Wrong object_kind (`entity`) is rejected.
    let wrong_object_kind = resource_repo::create_resource(
        &pool,
        CreateResource {
            id: None,
            kind: String::new(),
            profile_id: Some(entity_profile.id),
            profile_version_id: None,
            name: None,
            alias: None,
            tenant_id: Some(tenant),
            owner_id: None,
            attributes: json!({}),
        },
    )
    .await
    .expect_err("entity profile must be rejected for resource");
    assert!(matches!(wrong_object_kind, AppError::BadRequest(msg) if msg.contains("object_kind")));

    // Conflicting `kind` is rejected.
    let kind_conflict = resource_repo::create_resource(
        &pool,
        CreateResource {
            id: None,
            kind: "different_kind".into(),
            profile_id: Some(profile_id),
            profile_version_id: None,
            name: None,
            alias: None,
            tenant_id: Some(tenant),
            owner_id: None,
            attributes: json!({ "modern": 1 }),
        },
    )
    .await
    .expect_err("conflicting kind must be rejected");
    assert!(matches!(kind_conflict, AppError::BadRequest(msg) if msg.contains("conflicts")));

    // Overlong kind (>255 bytes) is rejected on unprofiled createResource.
    let overlong_kind = resource_repo::create_resource(
        &pool,
        CreateResource {
            id: None,
            kind: "k".repeat(256),
            profile_id: None,
            profile_version_id: None,
            name: None,
            alias: None,
            tenant_id: Some(tenant),
            owner_id: None,
            attributes: json!({}),
        },
    )
    .await
    .expect_err("overlong kind must be rejected");
    assert!(matches!(overlong_kind, AppError::BadRequest(msg) if msg.contains("invalid kind")));
}

#[tokio::test]
#[ignore]
async fn graphql_update_resource_and_update_profile_enforced_flow() {
    let (pool, schema) = fixture().await;
    let tenant = make_tenant(&pool, "update-flow").await;
    let kind = format!("invoice_{}", Uuid::new_v4().simple());

    let (p1_id, p1_v1_id) = make_resource_profile(
        &pool,
        Some(tenant),
        &kind,
        false,
        json!({
            "type": "object",
            "required": ["number"],
            "properties": { "number": { "type": "string" } },
            "additionalProperties": false
        }),
    )
    .await;
    let p1_v2 = profile_repo::create_profile_version(
        &pool,
        p1_id,
        CreateProfileVersion {
            version: 2,
            json_schema: json!({
                "type": "object",
                "required": ["number", "paid"],
                "properties": {
                    "number": { "type": "string" },
                    "paid": { "type": "boolean" }
                },
                "additionalProperties": false
            }),
            ui_schema: json!({}),
            status: Some("active".into()),
        },
    )
    .await
    .expect("create p1 v2");

    let (p2_id, p2_v1_id) =
        make_resource_profile(&pool, Some(tenant), &kind, false, json!({})).await;

    // Create resource bound to p1 v1.
    let created = resource_repo::create_resource(
        &pool,
        CreateResource {
            id: None,
            kind: String::new(),
            profile_id: Some(p1_id),
            profile_version_id: Some(p1_v1_id),
            name: Some("inv-1".into()),
            alias: None,
            tenant_id: Some(tenant),
            owner_id: None,
            attributes: json!({ "number": "INV-1" }),
        },
    )
    .await
    .expect("create resource");

    // GraphQL updateResource switches profileVersionId to p1 v2 (and validates against v2).
    let switch_ver_bad = schema
        .execute(gql(
            r#"mutation($id: ID!, $input: UpdateResourceInput!) {
                updateResource(id: $id, input: $input) { id }
            }"#,
            json!({
                "id": created.id,
                "input": {
                    "profileVersionId": p1_v2.id,
                    "attributes": { "number": "INV-1" }
                }
            }),
        ))
        .await;
    assert_eq!(switch_ver_bad.errors.len(), 1);
    assert!(switch_ver_bad.errors[0]
        .message
        .contains("schema validation"));

    let switch_ver_ok = schema
        .execute(gql(
            r#"mutation($id: ID!, $input: UpdateResourceInput!) {
                updateResource(id: $id, input: $input) { id profileId profileVersionId }
            }"#,
            json!({
                "id": created.id,
                "input": {
                    "profileVersionId": p1_v2.id,
                    "attributes": { "number": "INV-1", "paid": true }
                }
            }),
        ))
        .await;
    assert!(
        switch_ver_ok.errors.is_empty(),
        "{:?}",
        switch_ver_ok.errors
    );
    let sw_ver_json = &switch_ver_ok.data.into_json().expect("json")["updateResource"];
    assert_eq!(sw_ver_json["profileVersionId"], p1_v2.id.to_string());

    // While neither profile is enforced, GraphQL updateResource can switch to p2.
    let switch_prof_ok = schema
        .execute(gql(
            r#"mutation($id: ID!, $input: UpdateResourceInput!) {
                updateResource(id: $id, input: $input) { id profileId profileVersionId }
            }"#,
            json!({
                "id": created.id,
                "input": {
                    "profileId": p2_id,
                    "attributes": { "freeform": 1 }
                }
            }),
        ))
        .await;
    assert!(
        switch_prof_ok.errors.is_empty(),
        "{:?}",
        switch_prof_ok.errors
    );
    let sw_prof_json = &switch_prof_ok.data.into_json().expect("json")["updateResource"];
    assert_eq!(sw_prof_json["profileId"], p2_id.to_string());
    assert_eq!(sw_prof_json["profileVersionId"], p2_v1_id.to_string());

    // Promote p1 to enforced: true via updateProfile.
    let promote_p1 = schema
        .execute(gql(
            r#"mutation($id: ID!, $input: UpdateProfileInput!) {
                updateProfile(id: $id, input: $input) { id enforced }
            }"#,
            json!({
                "id": p1_id,
                "input": { "enforced": true }
            }),
        ))
        .await;
    assert!(promote_p1.errors.is_empty(), "{:?}", promote_p1.errors);
    assert_eq!(
        promote_p1.data.into_json().expect("json")["updateProfile"]["enforced"],
        true
    );

    // Promoting p2 to enforced: true for the same (tenant, kind) fails with CONFLICT.
    let promote_p2 = schema
        .execute(gql(
            r#"mutation($id: ID!, $input: UpdateProfileInput!) {
                updateProfile(id: $id, input: $input) { id enforced }
            }"#,
            json!({
                "id": p2_id,
                "input": { "enforced": true }
            }),
        ))
        .await;
    assert_eq!(promote_p2.errors.len(), 1);
    assert_eq!(
        promote_p2.errors[0]
            .extensions
            .as_ref()
            .and_then(|e| e.get("code")),
        Some(&async_graphql::Value::from("CONFLICT"))
    );

    // Updating the p2-bound resource while specifying profileId: p2 is now blocked by enforced p1.
    let update_bypass = schema
        .execute(gql(
            r#"mutation($id: ID!, $input: UpdateResourceInput!) {
                updateResource(id: $id, input: $input) { id }
            }"#,
            json!({
                "id": created.id,
                "input": {
                    "profileId": p2_id,
                    "attributes": { "freeform": 2 }
                }
            }),
        ))
        .await;
    assert_eq!(update_bypass.errors.len(), 1);
    assert!(update_bypass.errors[0].message.contains("enforced profile"));

    // Updating attributes without profileId switches the resource onto enforced p1 and validates against p1 v2.
    let update_rebinds = schema
        .execute(gql(
            r#"mutation($id: ID!, $input: UpdateResourceInput!) {
                updateResource(id: $id, input: $input) { id profileId profileVersionId }
            }"#,
            json!({
                "id": created.id,
                "input": {
                    "attributes": { "number": "INV-1", "paid": false }
                }
            }),
        ))
        .await;
    assert!(
        update_rebinds.errors.is_empty(),
        "{:?}",
        update_rebinds.errors
    );
    let rebound = &update_rebinds.data.into_json().expect("json")["updateResource"];
    assert_eq!(rebound["profileId"], p1_id.to_string());
    assert_eq!(rebound["profileVersionId"], p1_v2.id.to_string());

    // Verify UpdateProfileVersion helper compiles/works in test coverage as well (disabling v1 cleanly).
    let updated_v1 = profile_repo::update_profile_version(
        &pool,
        p1_v1_id,
        UpdateProfileVersion {
            json_schema: None,
            ui_schema: None,
            status: Some("deprecated".into()),
        },
    )
    .await
    .expect("deprecate v1");
    assert_eq!(updated_v1.status, "deprecated");
}

#[tokio::test]
#[ignore]
async fn commit_object_changes_supports_explicit_profile_on_create_and_rejects_on_update() {
    let (pool, schema) = fixture().await;
    let tenant = make_tenant(&pool, "batch-explicit").await;
    let kind = format!("batch_item_{}", Uuid::new_v4().simple());

    let (profile_id, v1_id) = make_resource_profile(
        &pool,
        Some(tenant),
        &kind,
        false,
        json!({
            "type": "object",
            "required": ["tag"],
            "properties": { "tag": { "type": "string" } },
            "additionalProperties": false
        }),
    )
    .await;
    let _v2 = profile_repo::create_profile_version(
        &pool,
        profile_id,
        CreateProfileVersion {
            version: 2,
            json_schema: json!({
                "type": "object",
                "required": ["tag", "v2_only"],
                "properties": {
                    "tag": { "type": "string" },
                    "v2_only": { "type": "boolean" }
                },
                "additionalProperties": false
            }),
            ui_schema: json!({}),
            status: Some("active".into()),
        },
    )
    .await
    .expect("create v2");

    let commit_mutation = r#"mutation($req: ID!, $changes: [ObjectChangeInput!]!) {
        commitObjectChanges(requestId: $req, changes: $changes)
    }"#;
    let item_id = Uuid::new_v4();

    // Create with explicit profileId + profileVersionId (v1) succeeds with v1's schema.
    let ok = schema
        .execute(gql(
            commit_mutation,
            json!({
                "req": Uuid::new_v4(),
                "changes": [
                    {
                        "objectKind": "resource",
                        "operation": "create",
                        "id": item_id,
                        "tenantId": tenant,
                        "profileId": profile_id,
                        "profileVersionId": v1_id,
                        "attributes": { "tag": "alpha" }
                    }
                ]
            }),
        ))
        .await;
    assert!(ok.errors.is_empty(), "{:?}", ok.errors);
    let persisted = resource_repo::get_resource(&pool, item_id)
        .await
        .expect("get batch created resource");
    assert_eq!(persisted.kind, kind);
    assert_eq!(persisted.profile_id, Some(profile_id));
    assert_eq!(persisted.profile_version_id, Some(v1_id));

    // Update rejecting profileId / profileVersionId.
    for extra_field in ["profileId", "profileVersionId"] {
        let mut change = serde_json::Map::new();
        change.insert("objectKind".into(), json!("resource"));
        change.insert("operation".into(), json!("update"));
        change.insert("id".into(), json!(item_id));
        change.insert("expectedRevision".into(), json!(1));
        change.insert("attributes".into(), json!({ "tag": "beta" }));
        change.insert(
            extra_field.into(),
            json!(if extra_field == "profileId" {
                profile_id
            } else {
                v1_id
            }),
        );
        let rejected = schema
            .execute(gql(
                commit_mutation,
                json!({
                    "req": Uuid::new_v4(),
                    "changes": [Value::Object(change)]
                }),
            ))
            .await;
        assert_eq!(rejected.errors.len(), 1);
        assert!(rejected.errors[0]
            .message
            .contains("batch updates change attributes only"));
    }
}

#[tokio::test]
#[ignore]
async fn profile_enforced_object_kind_schema_definition_and_kind_validation_guards() {
    let (pool, schema) = fixture().await;

    // 1. Reject enforced: true on non-resource object_kind at createProfile and updateProfile.
    let non_resource_create = schema
        .execute(gql(
            r#"mutation($input: CreateProfileInput!) {
                createProfile(input: $input) { id }
            }"#,
            json!({
                "input": {
                    "objectKind": "entity",
                    "kind": "device",
                    "key": format!("enforced-entity-{}", Uuid::new_v4()),
                    "displayName": "Enforced Entity",
                    "enforced": true
                }
            }),
        ))
        .await;
    assert_eq!(non_resource_create.errors.len(), 1);
    assert!(non_resource_create.errors[0]
        .message
        .contains("object_kind 'resource'"));

    let entity_profile = profile_repo::create_profile(
        &pool,
        CreateProfile {
            tenant_id: None,
            object_kind: "entity".into(),
            kind: "device".into(),
            key: format!("non-enforced-entity-{}", Uuid::new_v4()),
            display_name: "Non-Enforced Entity".into(),
            description: None,
            status: None,
            enforced: Some(false),
        },
    )
    .await
    .expect("create non-enforced entity profile");

    let non_resource_update = profile_repo::update_profile(
        &pool,
        entity_profile.id,
        UpdateProfile {
            display_name: None,
            description: None,
            status: None,
            enforced: Some(true),
        },
    )
    .await
    .expect_err("updateProfile must reject enforced=true for entity profile");
    assert!(matches!(
        non_resource_update,
        AppError::BadRequest(msg) if msg.contains("object_kind 'resource'")
    ));

    // 2. Reject invalid json_schema on createProfileVersion.
    let resource_profile = profile_repo::create_profile(
        &pool,
        CreateProfile {
            tenant_id: None,
            object_kind: "resource".into(),
            kind: format!("guarded_{}", Uuid::new_v4().simple()),
            key: format!("guarded-{}", Uuid::new_v4()),
            display_name: "Guarded".into(),
            description: None,
            status: None,
            enforced: Some(false),
        },
    )
    .await
    .expect("create resource profile");

    for bad_schema in [json!({ "type": 123 }), json!("not-an-object")] {
        let bad_ver = schema
            .execute(gql(
                r#"mutation($profileId: ID!, $input: CreateProfileVersionInput!) {
                    createProfileVersion(profileId: $profileId, input: $input) { id }
                }"#,
                json!({
                    "profileId": resource_profile.id,
                    "input": {
                        "version": 1,
                        "jsonSchema": bad_schema
                    }
                }),
            ))
            .await;
        assert_eq!(bad_ver.errors.len(), 1);
        assert!(bad_ver.errors[0]
            .message
            .contains("invalid profile JSON schema"));
    }

    // 3. Reject empty, whitespace-padded, or >255-char kind on resource profile creation.
    let overlong = "a".repeat(256);
    for bad_kind in ["", "   ", " padded ", overlong.as_str()] {
        let err = profile_repo::create_profile(
            &pool,
            CreateProfile {
                tenant_id: None,
                object_kind: "resource".into(),
                kind: bad_kind.into(),
                key: format!("bad-kind-{}", Uuid::new_v4()),
                display_name: "Bad Kind".into(),
                description: None,
                status: None,
                enforced: None,
            },
        )
        .await
        .expect_err("invalid resource profile kind must be rejected");
        assert!(matches!(err, AppError::BadRequest(_)));
    }
}
