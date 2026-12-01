//! Collection-scoped resource creation (`ATOM-E04-S02`) and first-class
//! owner-scoped listing/PDP parity tests (`ScopeKind::Owner`).
//!
//! Runs against PostgreSQL (`DATABASE_URL`) and SQLite (`ATOM_TEST_BACKEND=sqlite`)
//! via `common::pool()`.

mod common;

use async_graphql::{Request, Variables};
use atom::{
    auth::{has_capability_in_scope, scope_for_resource_type, AuthContext},
    authz::{repo as authz_repo, resources as resource_repo},
    config::Config,
    graphql::build_schema,
    identity::{access_tokens, profile_repo, repo as identity_repo},
    keys,
    models::{
        entity::CreateEntity,
        enums::{Effect, EntityKind, SubjectKind},
        policy::{CreatePermissionBlock, CreateRoleAssignment},
        profile::{CreateProfile, CreateProfileVersion},
        role::CreateRole,
        tenant::CreateTenant,
        token::{AccessTokenPermission, CreateAccessToken},
    },
    state::AppState,
    tenants::repo as tenant_repo,
};
use serde_json::{json, Value};
use uuid::Uuid;

async fn fixture() -> (atom::db::Database, Config, atom::graphql::AtomSchema) {
    let db = common::pool().await;
    let config = Config::for_tests();
    keys::bootstrap_if_needed(&db, &config.signing_keys)
        .await
        .expect("keys");
    let active_keys = keys::load_active_keys(&db, &config.signing_keys)
        .await
        .expect("active keys");
    let state = AppState::new(db.clone(), config.clone(), active_keys, None);
    let schema = build_schema(state);
    (db, config, schema)
}

fn gql(entity_id: Uuid, query: &str, vars: Value) -> Request {
    gql_with_auth(
        AuthContext {
            entity_id,
            ..Default::default()
        },
        query,
        vars,
    )
}

fn gql_with_auth(auth: AuthContext, query: &str, vars: Value) -> Request {
    Request::new(query)
        .variables(Variables::from_json(vars))
        .data(auth)
}

async fn make_tenant(pool: &atom::db::Database, label: &str) -> Uuid {
    tenant_repo::create_tenant(
        pool,
        CreateTenant {
            id: None,
            name: format!("m58-{label}-{}", Uuid::new_v4()),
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

async fn make_human(pool: &atom::db::Database, tenant_id: Option<Uuid>, label: &str) -> Uuid {
    let entity = identity_repo::create_entity(
        pool,
        CreateEntity {
            id: None,
            kind: Some(EntityKind::Human),
            profile_id: None,
            profile_version_id: None,
            name: format!("m58-{label}-{}", Uuid::new_v4()),
            alias: None,
            external_id: None,
            tenant_id,
            attributes: json!({}),
        },
    )
    .await
    .expect("create human entity");

    if let Some(tid) = tenant_id {
        tenant_repo::add_tenant_member(pool, tid, entity.id, None)
            .await
            .expect("add tenant member");
    }
    entity.id
}

async fn action_id(pool: &atom::db::Database, name: &str) -> Uuid {
    common::db::query_scalar(
        "SELECT id FROM actions WHERE name = $1",
        "SELECT id FROM actions WHERE name = $1",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .expect("action id")
}

async fn make_resource_profile(
    pool: &atom::db::Database,
    tenant_id: Option<Uuid>,
    kind: &str,
    status: Option<&str>,
) -> Uuid {
    let profile = profile_repo::create_profile(
        pool,
        CreateProfile {
            tenant_id,
            object_kind: "resource".into(),
            kind: kind.into(),
            key: format!("{kind}-{}", Uuid::new_v4()),
            display_name: format!("{kind} profile"),
            description: None,
            status: status.map(str::to_string),
            enforced: Some(false),
        },
    )
    .await
    .expect("create profile");

    profile_repo::create_profile_version(
        pool,
        profile.id,
        CreateProfileVersion {
            version: 1,
            json_schema: json!({}),
            ui_schema: json!({}),
            status: None,
        },
    )
    .await
    .expect("create profile version");

    profile.id
}

async fn grant_block_via_role(
    pool: &atom::db::Database,
    tenant_id: Option<Uuid>,
    subject_id: Uuid,
    block: CreatePermissionBlock,
) {
    let block = authz_repo::create_permission_block(pool, block)
        .await
        .expect("create permission block");
    let role = authz_repo::create_role(
        pool,
        CreateRole {
            name: format!("m58-role-{}", Uuid::new_v4()),
            tenant_id,
            description: None,
        },
    )
    .await
    .expect("create role");
    common::db::query(
        "INSERT INTO role_permission_blocks (role_id, permission_block_id) VALUES ($1, $2)",
        "INSERT INTO role_permission_blocks (role_id, permission_block_id) VALUES ($1, $2)",
    )
    .bind(role.id)
    .bind(block.id)
    .execute(pool)
    .await
    .expect("link block to role");
    authz_repo::create_role_assignment(
        pool,
        CreateRoleAssignment {
            tenant_id,
            subject_kind: SubjectKind::Entity,
            subject_id,
            role_id: role.id,
        },
    )
    .await
    .expect("assign role");
}

fn error_code(resp: &async_graphql::Response) -> Option<String> {
    resp.errors.first().and_then(|err| {
        err.extensions
            .as_ref()
            .and_then(|ext| ext.get("code"))
            .and_then(|val| match val {
                async_graphql::Value::String(s) => Some(s.clone()),
                _ => None,
            })
    })
}

#[tokio::test]
#[ignore]
async fn collection_scoped_create_pdp_owner_defaulting_and_anti_spoofing() {
    let (pool, _config, schema) = fixture().await;
    let tenant_a = make_tenant(&pool, "create-a").await;
    let tenant_b = make_tenant(&pool, "create-b").await;
    let creator = make_human(&pool, Some(tenant_a), "creator").await;
    let other_user = make_human(&pool, Some(tenant_a), "other").await;
    let create_act = action_id(&pool, "create").await;

    // Grant `create` strictly on `resource:posts` in tenant_a.
    grant_block_via_role(
        &pool,
        Some(tenant_a),
        creator,
        CreatePermissionBlock {
            tenant_id: Some(tenant_a),
            scope_mode: "object_type".into(),
            object_kind: Some("resource".into()),
            object_type: Some("resource:posts".into()),
            object_id: None,
            group_id: None,
            effect: Effect::Allow,
            conditions: json!({}),
            action_ids: vec![create_act],
        },
    )
    .await;

    // Scope::ObjectType gate unit check.
    let creator_auth = AuthContext {
        entity_id: creator,
        ..Default::default()
    };
    assert!(has_capability_in_scope(
        &pool,
        &creator_auth,
        "create",
        scope_for_resource_type(Some(tenant_a), "posts"),
    )
    .await
    .unwrap());
    assert!(!has_capability_in_scope(
        &pool,
        &creator_auth,
        "create",
        scope_for_resource_type(Some(tenant_a), "orders"),
    )
    .await
    .unwrap());
    assert!(!has_capability_in_scope(
        &pool,
        &creator_auth,
        "create",
        scope_for_resource_type(Some(tenant_b), "posts"),
    )
    .await
    .unwrap());

    // 1. Non-admin creator succeeds on `posts` via createResource and defaults owner_id = creator.
    let create_mut = r#"mutation($input: CreateResourceInput!) {
        createResource(input: $input) { id kind ownerId tenantId }
    }"#;
    let post_resp = schema
        .execute(gql(
            creator,
            create_mut,
            json!({
                "input": {
                    "tenantId": tenant_a,
                    "kind": "posts",
                    "name": "first-post",
                    "attributes": { "visibility": "public" }
                }
            }),
        ))
        .await;
    assert!(post_resp.errors.is_empty(), "{:?}", post_resp.errors);
    let post = &post_resp.data.into_json().unwrap()["createResource"];
    assert_eq!(post["kind"], "posts");
    assert_eq!(post["ownerId"], creator.to_string());

    // 2. Non-admin creator is denied on `orders` (different collection).
    let order_resp = schema
        .execute(gql(
            creator,
            create_mut,
            json!({
                "input": {
                    "tenantId": tenant_a,
                    "kind": "orders",
                    "name": "denied-order"
                }
            }),
        ))
        .await;
    assert_eq!(error_code(&order_resp).as_deref(), Some("FORBIDDEN"));

    // 3. Anti-spoofing: non-admin with only `create` cannot specify another ownerId.
    let spoof_resp = schema
        .execute(gql(
            creator,
            create_mut,
            json!({
                "input": {
                    "tenantId": tenant_a,
                    "kind": "posts",
                    "name": "spoofed",
                    "ownerId": other_user
                }
            }),
        ))
        .await;
    assert_eq!(error_code(&spoof_resp).as_deref(), Some("FORBIDDEN"));

    // 4. Admin omitting ownerId keeps owner_id = None, and can set explicit ownerId.
    let admin_post = schema
        .execute(gql(
            common::admin_id(),
            create_mut,
            json!({
                "input": {
                    "tenantId": tenant_a,
                    "kind": "posts",
                    "name": "unowned-post"
                }
            }),
        ))
        .await;
    assert!(admin_post.errors.is_empty(), "{:?}", admin_post.errors);
    assert!(admin_post.data.into_json().unwrap()["createResource"]["ownerId"].is_null());

    // 5. profileId-derived `kind` works for non-admin creator; inactive/cross-tenant profile
    //    returns FORBIDDEN for unprivileged caller (no profile existence leak) and BAD_REQUEST for admin.
    let posts_profile = make_resource_profile(&pool, Some(tenant_a), "posts", None).await;
    let inactive_profile =
        make_resource_profile(&pool, Some(tenant_a), "posts", Some("disabled")).await;
    let tenant_b_profile = make_resource_profile(&pool, Some(tenant_b), "posts", None).await;

    let derived_resp = schema
        .execute(gql(
            creator,
            create_mut,
            json!({
                "input": {
                    "tenantId": tenant_a,
                    "profileId": posts_profile,
                    "name": "profile-derived-post"
                }
            }),
        ))
        .await;
    assert!(derived_resp.errors.is_empty(), "{:?}", derived_resp.errors);
    let derived = &derived_resp.data.into_json().unwrap()["createResource"];
    assert_eq!(derived["kind"], "posts");
    assert_eq!(derived["ownerId"], creator.to_string());

    for bad_profile in [inactive_profile, tenant_b_profile, Uuid::new_v4()] {
        let unpriv = schema
            .execute(gql(
                creator,
                create_mut,
                json!({
                    "input": {
                        "tenantId": tenant_a,
                        "profileId": bad_profile,
                        "name": "leak-probe"
                    }
                }),
            ))
            .await;
        assert_eq!(error_code(&unpriv).as_deref(), Some("FORBIDDEN"));
    }
    let admin_cross = schema
        .execute(gql(
            common::admin_id(),
            create_mut,
            json!({
                "input": {
                    "tenantId": tenant_a,
                    "profileId": tenant_b_profile,
                    "name": "admin-cross"
                }
            }),
        ))
        .await;
    assert_eq!(error_code(&admin_cross).as_deref(), Some("BAD_REQUEST"));

    // 6. commitObjectChanges parity: profileId-derived kind, ownerId defaulting, anti-spoofing,
    //    validation on non-Create / Entity, and idempotency replay compatibility.
    let commit_mut = r#"mutation($req: ID!, $changes: [ObjectChangeInput!]!) {
        commitObjectChanges(requestId: $req, changes: $changes)
    }"#;
    let batch_post_id = Uuid::new_v4();
    let batch_req_id = Uuid::new_v4();
    let batch_changes = json!([
        {
            "objectKind": "resource",
            "operation": "create",
            "id": batch_post_id,
            "tenantId": tenant_a,
            "profileId": posts_profile,
            "name": "batch-post"
        }
    ]);
    let batch_ok = schema
        .execute(gql(
            creator,
            commit_mut,
            json!({ "req": batch_req_id, "changes": batch_changes }),
        ))
        .await;
    assert!(batch_ok.errors.is_empty(), "{:?}", batch_ok.errors);
    let persisted = resource_repo::get_resource(&pool, batch_post_id)
        .await
        .expect("batch post persisted");
    assert_eq!(persisted.kind, "posts");
    assert_eq!(persisted.owner_id, Some(creator));

    // Replaying exact same request succeeds (idempotency receipt preserved).
    let replay_ok = schema
        .execute(gql(
            creator,
            commit_mut,
            json!({ "req": batch_req_id, "changes": batch_changes }),
        ))
        .await;
    assert!(replay_ok.errors.is_empty(), "{:?}", replay_ok.errors);
    assert_eq!(replay_ok.data, batch_ok.data);

    // Changing ownerId with same requestId triggers IDEMPOTENCY_CONFLICT.
    let replay_conflict = schema
        .execute(gql(
            creator,
            commit_mut,
            json!({
                "req": batch_req_id,
                "changes": [
                    {
                        "objectKind": "resource",
                        "operation": "create",
                        "id": batch_post_id,
                        "tenantId": tenant_a,
                        "profileId": posts_profile,
                        "ownerId": creator,
                        "name": "batch-post"
                    }
                ]
            }),
        ))
        .await;
    assert_eq!(
        error_code(&replay_conflict).as_deref(),
        Some("IDEMPOTENCY_CONFLICT")
    );

    // Batch anti-spoofing and entity/non-create ownerId rejection.
    let batch_spoof = schema
        .execute(gql(
            creator,
            commit_mut,
            json!({
                "req": Uuid::new_v4(),
                "changes": [
                    {
                        "objectKind": "resource",
                        "operation": "create",
                        "id": Uuid::new_v4(),
                        "tenantId": tenant_a,
                        "kind": "posts",
                        "ownerId": other_user
                    }
                ]
            }),
        ))
        .await;
    assert_eq!(error_code(&batch_spoof).as_deref(), Some("FORBIDDEN"));

    let entity_owner = schema
        .execute(gql(
            common::admin_id(),
            commit_mut,
            json!({
                "req": Uuid::new_v4(),
                "changes": [
                    {
                        "objectKind": "entity",
                        "operation": "create",
                        "id": Uuid::new_v4(),
                        "tenantId": tenant_a,
                        "kind": "application",
                        "name": "app-1",
                        "ownerId": creator
                    }
                ]
            }),
        ))
        .await;
    assert_eq!(error_code(&entity_owner).as_deref(), Some("BAD_REQUEST"));

    let update_owner = schema
        .execute(gql(
            common::admin_id(),
            commit_mut,
            json!({
                "req": Uuid::new_v4(),
                "changes": [
                    {
                        "objectKind": "resource",
                        "operation": "update",
                        "id": batch_post_id,
                        "expectedRevision": 1,
                        "ownerId": other_user,
                        "attributes": { "k": "v" }
                    }
                ]
            }),
        ))
        .await;
    assert_eq!(error_code(&update_owner).as_deref(), Some("BAD_REQUEST"));

    // 7. ABAC candidate condition + deny-override on Scope::ObjectType.
    let abac_user = make_human(&pool, Some(tenant_a), "abac-user").await;
    grant_block_via_role(
        &pool,
        Some(tenant_a),
        abac_user,
        CreatePermissionBlock {
            tenant_id: Some(tenant_a),
            scope_mode: "object_type".into(),
            object_kind: Some("resource".into()),
            object_type: Some("resource:notes".into()),
            object_id: None,
            group_id: None,
            effect: Effect::Allow,
            conditions: json!({
                "resource.attributes.tier": "free",
                "resource.owner_id": abac_user.to_string(),
            }),
            action_ids: vec![create_act],
        },
    )
    .await;

    let abac_ok = schema
        .execute(gql(
            abac_user,
            create_mut,
            json!({
                "input": {
                    "tenantId": tenant_a,
                    "kind": "notes",
                    "name": "my-free-note",
                    "attributes": { "tier": "free" }
                }
            }),
        ))
        .await;
    assert!(abac_ok.errors.is_empty(), "{:?}", abac_ok.errors);

    let abac_denied = schema
        .execute(gql(
            abac_user,
            create_mut,
            json!({
                "input": {
                    "tenantId": tenant_a,
                    "kind": "notes",
                    "name": "pro-note",
                    "attributes": { "tier": "pro" }
                }
            }),
        ))
        .await;
    assert_eq!(error_code(&abac_denied).as_deref(), Some("FORBIDDEN"));

    // ObjectType deny overrides tenant-level allow on Scope::ObjectType gate + create.
    grant_block_via_role(
        &pool,
        Some(tenant_a),
        creator,
        CreatePermissionBlock {
            tenant_id: Some(tenant_a),
            scope_mode: "object_type".into(),
            object_kind: Some("resource".into()),
            object_type: Some("resource:posts".into()),
            object_id: None,
            group_id: None,
            effect: Effect::Deny,
            conditions: json!({}),
            action_ids: vec![create_act],
        },
    )
    .await;
    assert!(!has_capability_in_scope(
        &pool,
        &creator_auth,
        "create",
        scope_for_resource_type(Some(tenant_a), "posts"),
    )
    .await
    .unwrap());
    let denied_after_override = schema
        .execute(gql(
            creator,
            create_mut,
            json!({
                "input": {
                    "tenantId": tenant_a,
                    "kind": "posts",
                    "name": "blocked-post"
                }
            }),
        ))
        .await;
    assert_eq!(
        error_code(&denied_after_override).as_deref(),
        Some("FORBIDDEN")
    );
}

#[tokio::test]
#[ignore]
async fn owner_scope_listing_and_pdp_parity_across_backends() {
    let (pool, config, schema) = fixture().await;
    let t1 = make_tenant(&pool, "owner-t1").await;
    let t2 = make_tenant(&pool, "owner-t2").await;
    let user_a = make_human(&pool, Some(t1), "user-a").await;
    let user_b = make_human(&pool, Some(t1), "user-b").await;

    let act_create = action_id(&pool, "create").await;
    let act_read = action_id(&pool, "read").await;
    let act_write = action_id(&pool, "write").await;
    let act_delete = action_id(&pool, "delete").await;

    for user in [user_a, user_b] {
        grant_block_via_role(
            &pool,
            Some(t1),
            user,
            CreatePermissionBlock {
                tenant_id: Some(t1),
                scope_mode: "owner".into(),
                object_kind: Some("resource".into()),
                object_type: Some("resource:posts".into()),
                object_id: None,
                group_id: None,
                effect: Effect::Allow,
                conditions: json!({}),
                action_ids: vec![act_create, act_read, act_write, act_delete],
            },
        )
        .await;
    }

    let create_mut = r#"mutation($input: CreateResourceInput!) {
        createResource(input: $input) { id ownerId }
    }"#;
    let p1_resp = schema
        .execute(gql(
            user_a,
            create_mut,
            json!({ "input": { "tenantId": t1, "kind": "posts", "name": "p1" } }),
        ))
        .await;
    assert!(p1_resp.errors.is_empty(), "{:?}", p1_resp.errors);
    let p1: Uuid = p1_resp.data.into_json().unwrap()["createResource"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let p2_resp = schema
        .execute(gql(
            user_b,
            create_mut,
            json!({ "input": { "tenantId": t1, "kind": "posts", "name": "p2" } }),
        ))
        .await;
    assert!(p2_resp.errors.is_empty(), "{:?}", p2_resp.errors);
    let p2: Uuid = p2_resp.data.into_json().unwrap()["createResource"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // Admin creates unowned post P3 in T1, owned order O1 in T1, and owned post P_t2 in T2.
    let p3_resp = schema
        .execute(gql(
            common::admin_id(),
            create_mut,
            json!({ "input": { "tenantId": t1, "kind": "posts", "name": "p3-unowned" } }),
        ))
        .await;
    let p3: Uuid = p3_resp.data.into_json().unwrap()["createResource"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let o1_resp = schema
        .execute(gql(
            common::admin_id(),
            create_mut,
            json!({
                "input": { "tenantId": t1, "kind": "orders", "name": "o1-owned-by-a", "ownerId": user_a }
            }),
        ))
        .await;
    let o1: Uuid = o1_resp.data.into_json().unwrap()["createResource"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let p_t2_resp = schema
        .execute(gql(
            common::admin_id(),
            create_mut,
            json!({
                "input": { "tenantId": t2, "kind": "posts", "name": "p-t2", "ownerId": user_a }
            }),
        ))
        .await;
    let p_t2: Uuid = p_t2_resp.data.into_json().unwrap()["createResource"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let list_q = r#"query($tenantId: ID, $kind: String) {
        resources(tenantId: $tenantId, kind: $kind) {
            total
            items { id kind ownerId }
        }
        resourceKinds(tenantId: $tenantId)
    }"#;

    let list_a = schema
        .execute(gql(
            user_a,
            list_q,
            json!({ "tenantId": t1, "kind": "posts" }),
        ))
        .await;
    assert!(list_a.errors.is_empty(), "{:?}", list_a.errors);
    let data_a = list_a.data.into_json().unwrap();
    assert_eq!(data_a["resources"]["total"], 1);
    assert_eq!(data_a["resources"]["items"][0]["id"], p1.to_string());
    assert_eq!(data_a["resourceKinds"], json!(["posts"]));

    // Unfiltered by kind also excludes O1 (orders) and P_t2 (tenant t2).
    let list_a_all = schema
        .execute(gql(user_a, list_q, json!({ "tenantId": t1 })))
        .await;
    let data_a_all = list_a_all.data.into_json().unwrap();
    assert_eq!(data_a_all["resources"]["total"], 1);
    assert_eq!(data_a_all["resources"]["items"][0]["id"], p1.to_string());

    let list_b = schema
        .execute(gql(
            user_b,
            list_q,
            json!({ "tenantId": t1, "kind": "posts" }),
        ))
        .await;
    let data_b = list_b.data.into_json().unwrap();
    assert_eq!(data_b["resources"]["total"], 1);
    assert_eq!(data_b["resources"]["items"][0]["id"], p2.to_string());

    // PDP `authzCheck` parity for user_a across P1, P2, P3, O1, P_t2.
    let check_mut = r#"mutation($input: AuthzCheckInput!) {
        authzCheck(input: $input) { allowed reason }
    }"#;
    for action in ["read", "write", "delete"] {
        for (resource_id, expected) in [
            (p1, true),
            (p2, false),
            (p3, false),
            (o1, false),
            (p_t2, false),
        ] {
            let res = schema
                .execute(gql(
                    user_a,
                    check_mut,
                    json!({
                        "input": {
                            "subjectId": user_a,
                            "action": action,
                            "resourceId": resource_id
                        }
                    }),
                ))
                .await;
            assert!(res.errors.is_empty(), "{:?}", res.errors);
            let allowed = res.data.into_json().unwrap()["authzCheck"]["allowed"]
                .as_bool()
                .unwrap();
            assert_eq!(
                allowed, expected,
                "parity mismatch for action={action} resource={resource_id}"
            );
        }
    }

    // authzExplain surfaces scope_kind = "owner".
    let explain_mut = r#"mutation($input: AuthzCheckInput!) {
        authzExplain(input: $input) { allowed matchedBinding }
    }"#;
    let explain_res = schema
        .execute(gql(
            common::admin_id(),
            explain_mut,
            json!({
                "input": {
                    "subjectId": user_a,
                    "action": "read",
                    "resourceId": p1
                }
            }),
        ))
        .await;
    assert!(explain_res.errors.is_empty(), "{:?}", explain_res.errors);
    let explain_json = explain_res.data.into_json().unwrap()["authzExplain"].clone();
    assert_eq!(explain_json["allowed"], true);
    assert_eq!(explain_json["matchedBinding"]["scope_kind"], "owner");
    assert_eq!(
        explain_json["matchedBinding"]["scope_ref"],
        "resource:posts"
    );

    // Scoped access token ceiling interaction: matching ceiling permits P1 in both listing & authzCheck,
    // mismatching ceiling (`resource:orders`) denies P1 in both listing & authzCheck.
    let posts_token = access_tokens::create_access_token(
        &pool,
        &config.signing_keys,
        user_a,
        CreateAccessToken {
            name: "posts-only".into(),
            description: None,
            expires_at: None,
            permissions: vec![AccessTokenPermission {
                actions: vec!["read".into()],
                scope_mode: "object_type".into(),
                tenant_id: Some(t1),
                object_kind: Some("resource".into()),
                object_type: Some("resource:posts".into()),
                object_id: None,
                conditions: None,
            }],
        },
        true,
    )
    .await
    .expect("create posts ceiling token");
    let posts_ceiling = authz_repo::load_credential_ceiling(&pool, posts_token.credential_id)
        .await
        .expect("load ceiling");
    let posts_auth = AuthContext {
        entity_id: user_a,
        tenant_id: Some(t1),
        credential_id: Some(posts_token.credential_id),
        scoped: true,
        ceiling: Some(std::sync::Arc::new(posts_ceiling)),
        ..Default::default()
    };

    let orders_token = access_tokens::create_access_token(
        &pool,
        &config.signing_keys,
        user_a,
        CreateAccessToken {
            name: "orders-only".into(),
            description: None,
            expires_at: None,
            permissions: vec![AccessTokenPermission {
                actions: vec!["read".into()],
                scope_mode: "object_type".into(),
                tenant_id: Some(t1),
                object_kind: Some("resource".into()),
                object_type: Some("resource:orders".into()),
                object_id: None,
                conditions: None,
            }],
        },
        true,
    )
    .await
    .expect("create orders ceiling token");
    let orders_ceiling = authz_repo::load_credential_ceiling(&pool, orders_token.credential_id)
        .await
        .expect("load ceiling");
    let orders_auth = AuthContext {
        entity_id: user_a,
        tenant_id: Some(t1),
        credential_id: Some(orders_token.credential_id),
        scoped: true,
        ceiling: Some(std::sync::Arc::new(orders_ceiling)),
        ..Default::default()
    };

    let scoped_list_ok = schema
        .execute(gql_with_auth(
            posts_auth.clone(),
            list_q,
            json!({ "tenantId": t1 }),
        ))
        .await;
    assert_eq!(
        scoped_list_ok.data.into_json().unwrap()["resources"]["total"],
        1
    );
    let scoped_check_ok = schema
        .execute(gql_with_auth(
            posts_auth,
            check_mut,
            json!({ "input": { "subjectId": user_a, "action": "read", "resourceId": p1 } }),
        ))
        .await;
    assert_eq!(
        scoped_check_ok.data.into_json().unwrap()["authzCheck"]["allowed"],
        true
    );

    let scoped_list_denied = schema
        .execute(gql_with_auth(
            orders_auth.clone(),
            list_q,
            json!({ "tenantId": t1 }),
        ))
        .await;
    assert_eq!(
        scoped_list_denied.data.into_json().unwrap()["resources"]["total"],
        0
    );
    let scoped_check_denied = schema
        .execute(gql_with_auth(
            orders_auth,
            check_mut,
            json!({ "input": { "subjectId": user_a, "action": "read", "resourceId": p1 } }),
        ))
        .await;
    assert_eq!(
        scoped_check_denied.data.into_json().unwrap()["authzCheck"]["allowed"],
        false
    );

    // Explicit `owner` deny overrides `owner` allow identically in listing and PDP.
    grant_block_via_role(
        &pool,
        Some(t1),
        user_a,
        CreatePermissionBlock {
            tenant_id: Some(t1),
            scope_mode: "owner".into(),
            object_kind: Some("resource".into()),
            object_type: Some("resource:posts".into()),
            object_id: None,
            group_id: None,
            effect: Effect::Deny,
            conditions: json!({}),
            action_ids: vec![act_read],
        },
    )
    .await;

    let denied_list = schema
        .execute(gql(user_a, list_q, json!({ "tenantId": t1 })))
        .await;
    let denied_data = denied_list.data.into_json().unwrap();
    assert_eq!(denied_data["resources"]["total"], 0);
    assert_eq!(denied_data["resourceKinds"], json!([]));

    let denied_check = schema
        .execute(gql(
            user_a,
            check_mut,
            json!({ "input": { "subjectId": user_a, "action": "read", "resourceId": p1 } }),
        ))
        .await;
    assert_eq!(
        denied_check.data.into_json().unwrap()["authzCheck"]["allowed"],
        false
    );
}
