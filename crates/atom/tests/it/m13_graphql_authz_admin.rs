//! GraphQL authorization and admin operation tests.
//!
//! Run with:
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m13_graphql_authz_admin -- --ignored
//! ```

use crate::common;

use async_graphql::Request;
use atom::db::Database;
use atom::{
    auth::AuthContext,
    authz::repo as authz_repo,
    config::Config,
    graphql::build_schema,
    keys::{ActiveKeys, LoadedKey},
    models::{enums::SubjectKind, policy::CreateRoleAssignment},
    state::AppState,
};
use uuid::Uuid;

fn state(pool: Database) -> AppState {
    let config = Config::for_tests();
    let primary = LoadedKey {
        kid: "test".into(),
        public_key_pem: String::new(),
        private_key_pem: String::new(),
        x_b64: String::new(),
        y_b64: String::new(),
    };
    AppState::new(
        pool,
        config,
        ActiveKeys {
            primary,
            standby: None,
        },
        None,
    )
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

async fn latest_entity_audit_details(
    pool: &Database,
    entity_id: Uuid,
    event: &str,
) -> serde_json::Value {
    crate::common::db::query_scalar("SELECT details FROM audit_logs WHERE target_kind = 'entity' AND target_id = $1 AND event = $2 ORDER BY created_at DESC LIMIT 1", r#"SELECT details FROM audit_logs WHERE target_kind = 'entity' AND target_id = $1 AND event = $2 ORDER BY created_at DESC LIMIT 1"#)
    .bind(entity_id)
    .bind(event)
    .fetch_one(pool)
    .await
    .expect("entity audit event")
}

async fn latest_resource_audit_details(
    pool: &Database,
    resource_id: Uuid,
    event: &str,
) -> serde_json::Value {
    crate::common::db::query_scalar("SELECT details FROM audit_logs WHERE target_kind = 'resource' AND target_id = $1 AND event = $2 ORDER BY created_at DESC LIMIT 1", r#"SELECT details FROM audit_logs WHERE target_kind = 'resource' AND target_id = $1 AND event = $2 ORDER BY created_at DESC LIMIT 1"#)
    .bind(resource_id)
    .bind(event)
    .fetch_one(pool)
    .await
    .expect("resource audit event")
}

async fn entity(pool: &Database, kind: &str) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO entities (id, kind, name, status) VALUES ($1, $2, $3, 'active')",
        r#"INSERT INTO entities (id, kind, name, status) VALUES ($1, $2, $3, 'active')"#,
    )
    .bind(id)
    .bind(kind)
    .bind(format!("graphql-authz-{kind}-{id}"))
    .execute(pool)
    .await
    .expect("insert entity");
    id
}

async fn channel(pool: &Database) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO resources (id, kind, name, attributes) VALUES ($1, 'channel', $2, '{}')",
        r#"INSERT INTO resources (id, kind, name, attributes) VALUES ($1, 'channel', $2, '{}')"#,
    )
    .bind(id)
    .bind(format!("graphql-channel-{id}"))
    .execute(pool)
    .await
    .expect("insert channel");
    // `publish`/`subscribe` applicability on `resource:channel` is now
    // product-specific and provisioned via the deployment bootstrap YAML;
    // tests that model a channel need to declare it inline so the guardrail
    // check on `createPermissionBlock` passes.
    crate::common::db::query(
        r#"INSERT INTO action_applicability (action_id, object_kind, object_type)
           SELECT id, 'resource', 'resource:channel'
             FROM actions WHERE name IN ('publish', 'subscribe')
           ON CONFLICT DO NOTHING"#,
        r#"INSERT INTO action_applicability (action_id, object_kind, object_type)
           SELECT id, 'resource', 'resource:channel'
             FROM actions WHERE name IN ('publish', 'subscribe')
           ON CONFLICT DO NOTHING"#,
    )
    .execute(pool)
    .await
    .expect("seed channel applicability");
    id
}

async fn seeded_action(pool: &Database, name: &str) -> Uuid {
    crate::common::db::query_scalar(
        "SELECT id FROM actions WHERE name = $1 LIMIT 1",
        r#"SELECT id FROM actions WHERE name = $1 LIMIT 1"#,
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .expect("seeded action")
}

async fn tenant(pool: &Database) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO tenants (id, name, status) VALUES ($1, $2, 'active')",
        r#"INSERT INTO tenants (id, name, status) VALUES ($1, $2, 'active')"#,
    )
    .bind(id)
    .bind(format!("graphql-tenant-{id}"))
    .execute(pool)
    .await
    .expect("insert tenant");
    id
}

async fn add_tenant_membership(pool: &Database, tenant_id: Uuid, entity_id: Uuid) {
    crate::common::db::query(
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, status)
         SELECT $1, kind, $2, 'active' FROM principals WHERE id = $2",
        r#"INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, status)
         SELECT $1, kind, $2, 'active' FROM principals WHERE id = $2"#,
    )
    .bind(tenant_id)
    .bind(entity_id)
    .execute(pool)
    .await
    .expect("insert tenant membership");
}

async fn tenant_entity(pool: &Database, tenant_id: Uuid, kind: &str) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query("INSERT INTO entities (id, kind, name, tenant_id, status) VALUES ($1, $2, $3, $4, 'active')", r#"INSERT INTO entities (id, kind, name, tenant_id, status) VALUES ($1, $2, $3, $4, 'active')"#)
    .bind(id)
    .bind(kind)
    .bind(format!("graphql-tenant-{kind}-{id}"))
    .bind(tenant_id)
    .execute(pool)
    .await
    .expect("insert tenant entity");
    id
}

async fn tenant_group(pool: &Database, tenant_id: Uuid) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query("INSERT INTO principal_groups (id, name, tenant_id, attributes) VALUES ($1, $2, $3, '{}')", r#"INSERT INTO principal_groups (id, name, tenant_id, attributes) VALUES ($1, $2, $3, '{}')"#)
    .bind(id)
    .bind(format!("graphql-group-{id}"))
    .bind(tenant_id)
    .execute(pool)
    .await
    .expect("insert group");
    id
}

async fn scoped_role(
    pool: &Database,
    tenant_id: Uuid,
    name: &str,
    _scope_kind: &str,
    _scope_ref: &str,
) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO roles (id, name, tenant_id) VALUES ($1, $2, $3)",
        r#"INSERT INTO roles (id, name, tenant_id) VALUES ($1, $2, $3)"#,
    )
    .bind(id)
    .bind(format!("{name}-{id}"))
    .bind(tenant_id)
    .execute(pool)
    .await
    .expect("insert role");
    id
}

async fn attach_role_action(
    pool: &Database,
    role_id: Uuid,
    tenant_id: Uuid,
    object_id: Uuid,
    object_kind: &str,
    action_id: Uuid,
) {
    let block_id: Uuid = crate::common::db::query_scalar(
        "INSERT INTO permission_blocks
           (tenant_id, scope_mode, object_kind, object_id, effect)
         VALUES ($1, 'object', $2, $3, 'allow')
         RETURNING id",
        r#"INSERT INTO permission_blocks
           (tenant_id, scope_mode, object_kind, object_id, effect)
         VALUES ($1, 'object', $2, $3, 'allow')
         RETURNING id"#,
    )
    .bind(tenant_id)
    .bind(object_kind)
    .bind(object_id)
    .fetch_one(pool)
    .await
    .expect("insert permission block");
    crate::common::db::query(
        "INSERT INTO permission_block_actions (permission_block_id, action_id)
         VALUES ($1, $2)",
        r#"INSERT INTO permission_block_actions (permission_block_id, action_id)
         VALUES ($1, $2)"#,
    )
    .bind(block_id)
    .bind(action_id)
    .execute(pool)
    .await
    .expect("insert permission block action");
    crate::common::db::query(
        "INSERT INTO role_permission_blocks (role_id, permission_block_id)
         VALUES ($1, $2)",
        r#"INSERT INTO role_permission_blocks (role_id, permission_block_id)
         VALUES ($1, $2)"#,
    )
    .bind(role_id)
    .bind(block_id)
    .execute(pool)
    .await
    .expect("insert role permission block");
}

#[tokio::test]
#[ignore]
async fn create_action_and_list_it() {
    let pool = common::pool().await;
    let schema = build_schema(state(pool));
    let name = format!("graphql-cap-{}", Uuid::new_v4());

    let created = schema
        .execute(authed(format!(
            r#"
            mutation {{
              createAction(input: {{
                name: "{name}",
                description: "GraphQL action",
                applicability: [{{ objectKind: "resource", objectType: "resource:channel" }}]
              }}) {{
                id
                name
                description
                applicability {{ objectKind objectType }}
              }}
            }}
            "#
        )))
        .await;
    assert!(created.errors.is_empty(), "{:?}", created.errors);
    let action = &created.data.into_json().expect("json data")["createAction"];
    let action_id = action["id"].as_str().expect("action id").to_owned();
    assert_eq!(action["name"], name);
    assert_eq!(action["applicability"][0]["objectKind"], "resource");
    assert_eq!(action["applicability"][0]["objectType"], "resource:channel");

    let listed = schema
        .execute(authed(format!(
            r#"
            {{
              actions(objectKind: "resource", objectType: "resource:channel") {{
                items {{ id name applicability {{ objectKind objectType }} }}
                total
              }}
              action(id: "{action_id}") {{
                id
                name
              }}
            }}
            "#
        )))
        .await;
    assert!(listed.errors.is_empty(), "{:?}", listed.errors);
    let data = listed.data.into_json().expect("json data");
    assert_eq!(data["action"]["id"], action_id);
    assert!(data["actions"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .any(|item| item["id"] == action_id));
}

#[tokio::test]
#[ignore]
async fn unauthenticated_protected_query_fails() {
    let pool = common::pool().await;
    let schema = build_schema(state(pool));

    let response = schema
        .execute(Request::new(
            r#"
            {
              tenants {
                total
              }
            }
            "#,
        ))
        .await;

    assert!(!response.errors.is_empty());
    assert!(response.errors[0]
        .message
        .contains("missing authentication"));
}

#[tokio::test]
#[ignore]
async fn unauthorized_read_query_fails_and_admin_read_succeeds() {
    let pool = common::pool().await;
    let reader_id = entity(&pool, "human").await;
    let schema = build_schema(state(pool));

    let unauthorized = schema
        .execute(authed_as(
            reader_id,
            r#"
            {
              resources {
                total
              }
            }
            "#,
        ))
        .await;
    assert!(unauthorized.errors.is_empty(), "{:?}", unauthorized.errors);
    assert_eq!(
        unauthorized.data.into_json().expect("json data")["resources"]["total"],
        0
    );

    let authorized = schema
        .execute(authed(
            r#"
            {
              resources(limit: 1) {
                total
              }
            }
            "#,
        ))
        .await;
    assert!(authorized.errors.is_empty(), "{:?}", authorized.errors);
}

#[tokio::test]
#[ignore]
async fn entity_query_allows_self_read_without_policy() {
    let pool = common::pool().await;
    let entity_id = entity(&pool, "human").await;
    let schema = build_schema(state(pool));

    let response = schema
        .execute(authed_as(
            entity_id,
            format!(
                r#"
                {{
                  entity(id: "{entity_id}") {{
                    id
                    name
                  }}
                }}
                "#
            ),
        ))
        .await;

    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let entity = &response.data.into_json().expect("json data")["entity"];
    assert_eq!(entity["id"], entity_id.to_string());
}

#[tokio::test]
#[ignore]
async fn create_role_and_attach_capability() {
    let pool = common::pool().await;
    let publish_id = seeded_action(&pool, "publish").await;
    let channel_id = channel(&pool).await;
    let schema = build_schema(state(pool));
    let name = format!("graphql-role-{}", Uuid::new_v4());

    let created = schema
        .execute(authed(format!(
            r#"
            mutation {{
              createRole(input: {{
                name: "{name}",
                description: "GraphQL role"
              }}) {{
                id
                name
                description
              }}
            }}
            "#
        )))
        .await;
    assert!(created.errors.is_empty(), "{:?}", created.errors);
    let role = &created.data.into_json().expect("json data")["createRole"];
    let role_id = role["id"].as_str().expect("role id").to_owned();
    assert_eq!(role["name"], name);

    let block = schema
        .execute(authed(format!(
            r#"
            mutation {{
              createPermissionBlock(input: {{
                scopeMode: "object",
                objectId: "{channel_id}",
                actionIds: ["{publish_id}"]
              }}) {{
                id
                actions {{ id name }}
              }}
            }}
            "#
        )))
        .await;
    assert!(block.errors.is_empty(), "{:?}", block.errors);
    let block_id = block.data.into_json().expect("json data")["createPermissionBlock"]["id"]
        .as_str()
        .expect("block id")
        .to_owned();

    let linked = schema
        .execute(authed(format!(
            r#"
            mutation {{
              replaceRolePermissionBlocks(roleId: "{role_id}", permissionBlockIds: ["{block_id}"])
            }}
            "#
        )))
        .await;
    assert!(linked.errors.is_empty(), "{:?}", linked.errors);
    assert_eq!(
        linked.data.into_json().expect("json data")["replaceRolePermissionBlocks"],
        true
    );

    let listed = schema
        .execute(authed(format!(
            r#"
            {{
              roles(q: "{name}") {{
                items {{ id name derivedKind }}
              }}
              role(id: "{role_id}") {{ id name }}
              attached: role(id: "{role_id}") {{
                permissionBlocks {{ id actions {{ id name }} }}
              }}
            }}
            "#
        )))
        .await;
    assert!(listed.errors.is_empty(), "{:?}", listed.errors);
    let data = listed.data.into_json().expect("json data");
    assert_eq!(data["role"]["id"], role_id);
    assert!(data["roles"]["items"]
        .as_array()
        .expect("roles")
        .iter()
        .any(|item| item["id"] == role_id));
    assert!(data["attached"]["permissionBlocks"][0]["actions"]
        .as_array()
        .expect("actions")
        .iter()
        .any(|item| item["id"] == publish_id.to_string()));
}

#[tokio::test]
#[ignore]
async fn create_policy_and_authz_check_allow_and_deny() {
    let pool = common::pool().await;
    let device_id = entity(&pool, "device").await;
    let channel_id = channel(&pool).await;
    let publish_id = seeded_action(&pool, "publish").await;
    let schema = build_schema(state(pool));

    let block = schema
        .execute(authed(format!(
            r#"
            mutation {{
              createPermissionBlock(input: {{
                scopeMode: "object",
                objectId: "{channel_id}",
                effect: allow,
                actionIds: ["{publish_id}"]
              }}) {{
                id
                effect
              }}
            }}
            "#
        )))
        .await;
    assert!(block.errors.is_empty(), "{:?}", block.errors);
    let block_id = block.data.into_json().expect("json data")["createPermissionBlock"]["id"]
        .as_str()
        .expect("block id")
        .to_owned();

    let created = schema
        .execute(authed(format!(
            r#"
            mutation {{
              createDirectPolicy(input: {{
                subjectKind: entity,
                subjectId: "{device_id}",
                permissionBlockId: "{block_id}"
              }}) {{
                id
                subjectKind
                subjectId
                permissionBlockId
              }}
            }}
            "#
        )))
        .await;
    assert!(created.errors.is_empty(), "{:?}", created.errors);
    let policy = &created.data.into_json().expect("json data")["createDirectPolicy"];
    let policy_id = policy["id"].as_str().expect("policy id").to_owned();
    assert_eq!(policy["permissionBlockId"], block_id);

    let checked = schema
        .execute(authed(format!(
            r#"
            mutation {{
              allow: authzCheck(input: {{
                subjectId: "{device_id}",
                action: "publish",
                resourceId: "{channel_id}"
              }}) {{
                allowed
                reason
              }}
              deny: authzCheck(input: {{
                subjectId: "{device_id}",
                action: "subscribe",
                resourceId: "{channel_id}"
              }}) {{
                allowed
                reason
              }}
            }}
            "#
        )))
        .await;
    assert!(checked.errors.is_empty(), "{:?}", checked.errors);
    let data = checked.data.into_json().expect("json data");
    assert_eq!(data["allow"]["allowed"], true);
    assert_eq!(data["deny"]["allowed"], false);

    let listed = schema
        .execute(authed(format!(
            r#"
            {{
              directPolicies(subjectId: "{device_id}", subjectKind: entity) {{
                items {{ id subjectId permissionBlockId }}
                total
              }}
            }}
            "#
        )))
        .await;
    assert!(listed.errors.is_empty(), "{:?}", listed.errors);
    let data = listed.data.into_json().expect("json data");
    assert!(data["directPolicies"]["items"]
        .as_array()
        .expect("direct policies")
        .iter()
        .any(|item| item["id"] == policy_id));
}

#[tokio::test]
#[ignore]
async fn deleted_role_listing_accepts_platform_manage_without_role_read() {
    // The engine's own behaviour: goes with the engine.
    let _engine = crate::common::engine_decides();
    let pool = common::pool().await;
    let actor = entity(&pool, "human").await;
    let role_id: Uuid = crate::common::db::query_scalar(
        "INSERT INTO roles (name, deleted_at) VALUES ($1, NOW()) RETURNING id",
        r#"INSERT INTO roles (name, deleted_at) VALUES ($1, NOW()) RETURNING id"#,
    )
    .bind(format!("deleted-role-{role_id}", role_id = Uuid::new_v4()))
    .fetch_one(&pool)
    .await
    .expect("insert deleted role");
    let manage_id = seeded_action(&pool, "manage").await;
    let block_id: Uuid = crate::common::db::query_scalar(
        r#"INSERT INTO permission_blocks (scope_mode, effect, conditions)
           VALUES ('platform', 'allow', '{}'::jsonb)
           RETURNING id"#,
        r#"INSERT INTO permission_blocks (scope_mode, effect, conditions)
           VALUES ('platform', 'allow', '{}')
           RETURNING id"#,
    )
    .fetch_one(&pool)
    .await
    .expect("insert platform manage block");
    crate::common::db::query(
        "INSERT INTO permission_block_actions (permission_block_id, action_id) VALUES ($1, $2)",
        r#"INSERT INTO permission_block_actions (permission_block_id, action_id) VALUES ($1, $2)"#,
    )
    .bind(block_id)
    .bind(manage_id)
    .execute(&pool)
    .await
    .expect("attach manage action");
    crate::common::db::query(
        r#"INSERT INTO direct_policies (subject_kind, subject_id, permission_block_id)
           VALUES ('entity', $1, $2)"#,
        r#"INSERT INTO direct_policies (subject_kind, subject_id, permission_block_id)
           VALUES ('entity', $1, $2)"#,
    )
    .bind(actor)
    .bind(block_id)
    .execute(&pool)
    .await
    .expect("grant platform manage");

    let response = build_schema(state(pool))
        .execute(authed_as(
            actor,
            "{ roles(deleted: deleted) { items { id } total } }",
        ))
        .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let data = response.data.into_json().expect("json data");
    assert!(data["roles"]["items"]
        .as_array()
        .expect("role items")
        .iter()
        .any(|role| role["id"] == serde_json::json!(role_id.to_string())));
}

#[tokio::test]
#[ignore]
async fn role_lookup_masks_existence_but_preserves_admin_not_found() {
    let pool = common::pool().await;
    let outsider = entity(&pool, "human").await;
    let role_id: Uuid = crate::common::db::query_scalar(
        "INSERT INTO roles (name) VALUES ($1) RETURNING id",
        r#"INSERT INTO roles (name) VALUES ($1) RETURNING id"#,
    )
    .bind(format!("role-oracle-{}", Uuid::new_v4()))
    .fetch_one(&pool)
    .await
    .expect("insert role");
    let missing_id = Uuid::new_v4();
    let schema = build_schema(state(pool));

    for id in [role_id, missing_id] {
        let response = schema
            .execute(authed_as(
                outsider,
                format!("{{ role(id: \"{id}\") {{ id }} }}"),
            ))
            .await;
        assert_eq!(response.errors.len(), 1, "{:?}", response.errors);
        assert_eq!(response.errors[0].message, "forbidden");
    }

    let admin_missing = schema
        .execute(authed(format!("{{ role(id: \"{missing_id}\") {{ id }} }}")))
        .await;
    assert_eq!(admin_missing.errors.len(), 1, "{:?}", admin_missing.errors);
    assert_eq!(
        admin_missing.errors[0].message,
        format!("role {missing_id} not found")
    );
}

#[tokio::test]
#[ignore]
async fn role_and_assignment_lists_refuse_callers_without_read_capabilities() {
    let pool = common::pool().await;
    let outsider = entity(&pool, "human").await;
    let schema = build_schema(state(pool));

    for query in ["{ roles { total } }", "{ roleAssignments { total } }"] {
        let response = schema.execute(authed_as(outsider, query)).await;
        assert_eq!(response.errors.len(), 1, "{query}: {:?}", response.errors);
        assert_eq!(response.errors[0].message, "forbidden");
    }
}

#[tokio::test]
#[ignore]
async fn policy_deletion_takes_effect_within_same_graphql_request() {
    // The engine's own behaviour: goes with the engine.
    let _engine = crate::common::engine_decides();
    let pool = common::pool().await;
    let actor = entity(&pool, "human").await;
    let manage_id = seeded_action(&pool, "manage").await;
    let policy_manage_id = seeded_action(&pool, "policy.manage").await;
    let block_id: Uuid = crate::common::db::query_scalar(
        r#"INSERT INTO permission_blocks (scope_mode, effect, conditions)
           VALUES ('platform', 'allow', '{}'::jsonb)
           RETURNING id"#,
        r#"INSERT INTO permission_blocks (scope_mode, effect, conditions)
           VALUES ('platform', 'allow', '{}')
           RETURNING id"#,
    )
    .fetch_one(&pool)
    .await
    .expect("insert permission block");
    for action_id in [manage_id, policy_manage_id] {
        crate::common::db::query("INSERT INTO permission_block_actions (permission_block_id, action_id) VALUES ($1, $2)", r#"INSERT INTO permission_block_actions (permission_block_id, action_id) VALUES ($1, $2)"#)
        .bind(block_id)
        .bind(action_id)
        .execute(&pool)
        .await
        .expect("insert permission block action");
    }
    let policy_id: Uuid = crate::common::db::query_scalar(
        r#"INSERT INTO direct_policies (subject_kind, subject_id, permission_block_id)
           VALUES ('entity', $1, $2)
           RETURNING id"#,
        r#"INSERT INTO direct_policies (subject_kind, subject_id, permission_block_id)
           VALUES ('entity', $1, $2)
           RETURNING id"#,
    )
    .bind(actor)
    .bind(block_id)
    .fetch_one(&pool)
    .await
    .expect("insert direct policy");

    let schema = build_schema(state(pool.clone()));
    let before_name = format!("cache-before-{}", Uuid::new_v4());
    let after_name = format!("cache-after-{}", Uuid::new_v4());
    let response = schema
        .execute(authed_as(
            actor,
            format!(
                r#"
                mutation {{
                  before: createTenant(input: {{
                    name: "{before_name}",
                    alias: "{before_name}"
                  }}) {{ id }}
                  revoke: deleteDirectPolicy(id: "{policy_id}")
                  after: createTenant(input: {{
                    name: "{after_name}",
                    alias: "{after_name}"
                  }}) {{ id }}
                }}
                "#
            ),
        ))
        .await;

    let errors = response.errors;
    let data = response.data.into_json().expect("json data");
    assert!(data["before"]["id"].is_string(), "first mutation must pass");
    assert_eq!(data["revoke"], true, "policy deletion must pass");
    assert!(
        data["after"].is_null(),
        "second tenant creation must not use grants cached before policy deletion"
    );
    assert!(
        !errors.is_empty(),
        "the post-deletion mutation must be denied"
    );
    let after_count: i64 = crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM tenants WHERE name = $1",
        r#"SELECT COUNT(*) FROM tenants WHERE name = $1"#,
    )
    .bind(after_name)
    .fetch_one(&pool)
    .await
    .expect("count after tenant");
    assert_eq!(after_count, 0);
}

#[tokio::test]
#[ignore]
async fn subject_role_assignments_list_group_composites_and_authorize_members() {
    let pool = common::pool().await;
    let tenant_id = tenant(&pool).await;
    let user_id = tenant_entity(&pool, tenant_id, "human").await;
    let group_id = tenant_group(&pool, tenant_id).await;
    crate::common::db::query(
        "INSERT INTO principal_group_members (group_id, entity_id) VALUES ($1, $2)",
        r#"INSERT INTO principal_group_members (group_id, entity_id) VALUES ($1, $2)"#,
    )
    .bind(group_id)
    .bind(user_id)
    .execute(&pool)
    .await
    .expect("insert group member");
    let read_id = seeded_action(&pool, "read").await;
    let role_id = scoped_role(
        &pool,
        tenant_id,
        "group-reader",
        "object",
        &group_id.to_string(),
    )
    .await;
    attach_role_action(&pool, role_id, tenant_id, group_id, "group", read_id).await;
    let schema = build_schema(state(pool));

    let assigned = schema
        .execute(authed(format!(
            r#"
            mutation {{
              createRoleAssignment(input: {{
                tenantId: "{tenant_id}",
                subjectKind: group,
                subjectId: "{group_id}",
                roleId: "{role_id}"
              }}) {{
                id
              }}
            }}
            "#
        )))
        .await;
    assert!(assigned.errors.is_empty(), "{:?}", assigned.errors);

    let listed = schema
        .execute(authed(format!(
            r#"
            {{
                roleAssignments(
                tenantId: "{tenant_id}",
                subjectKind: group,
                subjectId: "{group_id}"
              ) {{
                total
                items {{
                  role {{ id name derivedKind }}
                }}
              }}
            }}
            "#
        )))
        .await;
    assert!(listed.errors.is_empty(), "{:?}", listed.errors);
    let data = listed.data.into_json().expect("json data");
    let assignments = &data["roleAssignments"];
    assert_eq!(assignments["total"], 1);
    assert_eq!(assignments["items"][0]["role"]["id"], role_id.to_string());
    assert_eq!(assignments["items"][0]["role"]["derivedKind"], "simple");

    let checked = schema
        .execute(authed_as(
            user_id,
            format!(
                r#"
                mutation {{
                  authzCheck(input: {{
                    subjectId: "{user_id}",
                    action: "read",
                    objectKind: "group",
                    objectId: "{group_id}"
                  }}) {{
                    allowed
                    reason
                  }}
                }}
                "#
            ),
        ))
        .await;
    assert!(checked.errors.is_empty(), "{:?}", checked.errors);
    let data = checked.data.into_json().expect("json data");
    assert_eq!(data["authzCheck"]["allowed"], true);
}

#[tokio::test]
#[ignore]
async fn create_policy_rejects_cross_tenant_role_assignment() {
    let pool = common::pool().await;
    let tenant_a = tenant(&pool).await;
    let tenant_b = tenant(&pool).await;
    let group_id = tenant_group(&pool, tenant_a).await;
    let foreign_role_id = scoped_role(
        &pool,
        tenant_b,
        "foreign-role",
        "tenant",
        &tenant_b.to_string(),
    )
    .await;
    let schema = build_schema(state(pool));

    let response = schema
        .execute(authed(format!(
            r#"
            mutation {{
              createRoleAssignment(input: {{
                tenantId: "{tenant_a}",
                subjectKind: group,
                subjectId: "{group_id}",
                roleId: "{foreign_role_id}"
              }}) {{
                id
              }}
            }}
            "#
        )))
        .await;

    assert!(!response.errors.is_empty());
    assert!(response.errors[0]
        .message
        .contains("tenantId must match role tenantId"));
}

#[tokio::test]
#[ignore]
async fn authz_explain_returns_decision_details() {
    let pool = common::pool().await;
    let device_id = entity(&pool, "device").await;
    let channel_id = channel(&pool).await;
    let publish_id = seeded_action(&pool, "publish").await;
    let schema = build_schema(state(pool));

    let block = schema
        .execute(authed(format!(
            r#"
            mutation {{
              createPermissionBlock(input: {{
                scopeMode: "object",
                objectId: "{channel_id}",
                actionIds: ["{publish_id}"]
              }}) {{
                id
              }}
            }}
            "#
        )))
        .await;
    assert!(block.errors.is_empty(), "{:?}", block.errors);
    let block_id = block.data.into_json().expect("json data")["createPermissionBlock"]["id"]
        .as_str()
        .expect("block id")
        .to_owned();

    let created = schema
        .execute(authed(format!(
            r#"
            mutation {{
              createDirectPolicy(input: {{
                subjectKind: entity,
                subjectId: "{device_id}",
                permissionBlockId: "{block_id}"
              }}) {{
                id
              }}
            }}
            "#
        )))
        .await;
    assert!(created.errors.is_empty(), "{:?}", created.errors);

    let explained = schema
        .execute(authed(format!(
            r#"
            mutation {{
              authzExplain(input: {{
                subjectId: "{device_id}",
                action: "publish",
                resourceId: "{channel_id}"
              }}) {{
                allowed
                reason
                subject
                resource
                capability
                matchedBinding
                evaluatedBindings
              }}
            }}
            "#
        )))
        .await;
    assert!(explained.errors.is_empty(), "{:?}", explained.errors);
    let explain = &explained.data.into_json().expect("json data")["authzExplain"];
    assert_eq!(explain["allowed"], true);
    assert_eq!(explain["reason"], "allowed");
    assert!(explain["matchedBinding"].is_object());
    assert!(explain["evaluatedBindings"]
        .as_array()
        .is_some_and(|items| !items.is_empty()));
}

#[tokio::test]
#[ignore]
async fn authz_explain_requires_stronger_permission_than_check() {
    let pool = common::pool().await;
    let device_id = entity(&pool, "device").await;
    let channel_id = channel(&pool).await;
    let schema = build_schema(state(pool));

    let check = schema
        .execute(authed_as(
            device_id,
            format!(
                r#"
                mutation {{
                  authzCheck(input: {{
                    subjectId: "{device_id}",
                    action: "publish",
                    resourceId: "{channel_id}"
                  }}) {{
                    allowed
                  }}
                }}
                "#
            ),
        ))
        .await;
    assert!(check.errors.is_empty(), "{:?}", check.errors);

    let explain = schema
        .execute(authed_as(
            device_id,
            format!(
                r#"
                mutation {{
                  authzExplain(input: {{
                    subjectId: "{device_id}",
                    action: "publish",
                    resourceId: "{channel_id}"
                  }}) {{
                    allowed
                  }}
                }}
                "#
            ),
        ))
        .await;
    assert!(!explain.errors.is_empty());
    assert!(explain.errors[0].message.contains("forbidden"));
}

#[tokio::test]
#[ignore]
async fn ownership_mutation_requires_manage_permission() {
    let pool = common::pool().await;
    let owner_id = entity(&pool, "human").await;
    let owned_id = entity(&pool, "device").await;
    let schema = build_schema(state(pool));

    let response = schema
        .execute(authed_as(
            owner_id,
            format!(
                r#"
                mutation {{
                  addOwnership(ownerId: "{owner_id}", ownedId: "{owned_id}") {{
                    ownerId
                    ownedId
                  }}
                }}
                "#
            ),
        ))
        .await;

    assert!(!response.errors.is_empty());
    assert!(response.errors[0].message.contains("forbidden"));
}

#[tokio::test]
#[ignore]
async fn audit_and_admin_queries_smoke() {
    let pool = common::pool().await;
    let device_id = entity(&pool, "device").await;
    let channel_id = channel(&pool).await;
    let schema = build_schema(state(pool));

    let checked = schema
        .execute(authed(format!(
            r#"
            mutation {{
              authzCheck(input: {{
                subjectId: "{device_id}",
                action: "subscribe",
                resourceId: "{channel_id}"
              }}) {{
                allowed
              }}
            }}
            "#
        )))
        .await;
    assert!(checked.errors.is_empty(), "{:?}", checked.errors);

    let queried = schema
        .execute(authed(format!(
            r#"
            {{
              auditLogs(limit: 5) {{
                items {{ id event outcome }}
                total
              }}
              entityAuditLogs(entityId: "{device_id}") {{
                items {{ id event outcome }}
                total
              }}
              orphanPolicies(limit: 1) {{ id }}
              expiringCredentials(limit: 1) {{ id entityId kind status }}
            }}
            "#
        )))
        .await;
    assert!(queried.errors.is_empty(), "{:?}", queried.errors);
    let data = queried.data.into_json().expect("json data");
    assert!(data["auditLogs"]["items"].is_array());
    assert!(data["entityAuditLogs"]["items"].is_array());
    assert!(data["orphanPolicies"].is_array());
    assert!(data["expiringCredentials"].is_array());
}

#[tokio::test]
#[ignore]
async fn entity_create_is_the_entity_targeted_audit_event_when_password_is_created() {
    let pool = common::pool().await;
    let schema = build_schema(state(pool.clone()));
    let entity_id = Uuid::new_v4();
    let name = format!("audit-created-entity-{entity_id}");

    let created = schema
        .execute(authed(format!(
            r#"
            mutation {{
              createEntity(input: {{
                id: "{entity_id}",
                kind: human,
                name: "{name}"
              }}) {{
                id
              }}
            }}
            "#
        )))
        .await;
    assert!(created.errors.is_empty(), "{:?}", created.errors);

    let password = schema
        .execute(authed(format!(
            r#"
            mutation {{
              createPassword(entityId: "{entity_id}", password: "test-password-123")
            }}
            "#
        )))
        .await;
    assert!(password.errors.is_empty(), "{:?}", password.errors);

    let queried = schema
        .execute(authed(format!(
            r#"
            {{
              auditLogs(targetKind: "entity", targetId: "{entity_id}", limit: 10) {{
                items {{ event targetKind targetId }}
                total
              }}
            }}
            "#
        )))
        .await;
    assert!(queried.errors.is_empty(), "{:?}", queried.errors);
    let data = queried.data.into_json().expect("json data");
    let items = data["auditLogs"]["items"].as_array().expect("items");
    assert!(
        items.iter().any(|item| item["event"] == "entity.create"),
        "entity.create must be stored for the entity target: {items:?}"
    );
    assert!(
        !items
            .iter()
            .any(|item| item["event"] == "credential.create"),
        "credential.create should target the credential object, not the entity: {items:?}"
    );
}

#[tokio::test]
#[ignore]
async fn entity_and_resource_lifecycle_mutations_write_audit_events() {
    let pool = common::pool().await;
    let device_id = entity(&pool, "device").await;
    let channel_id = channel(&pool).await;
    let schema = build_schema(state(pool.clone()));

    let response = schema
        .execute(authed(format!(
            r#"
            mutation {{
              updateEntity(id: "{device_id}", input: {{ name: "audited-device-{device_id}" }}) {{
                id
                name
              }}
              enableEntity(id: "{device_id}") {{
                id
                status
              }}
              disableEntity(id: "{device_id}") {{
                id
                status
              }}
              deleteEntity(id: "{device_id}")
              restoreEntity(id: "{device_id}")
              updateResource(id: "{channel_id}", input: {{ name: "audited-channel-{channel_id}" }}) {{
                id
                name
              }}
              deleteResource(id: "{channel_id}")
              restoreResource(id: "{channel_id}")
            }}
            "#
        )))
        .await;

    assert!(response.errors.is_empty(), "{:?}", response.errors);

    let entity_details = latest_entity_audit_details(&pool, device_id, "entity.update").await;
    assert_eq!(
        entity_details["updated_fields"],
        serde_json::json!(["name"])
    );
    let entity_update_count: i64 = crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM audit_logs WHERE target_id = $1 AND event = 'entity.update'",
        r#"SELECT COUNT(*) FROM audit_logs WHERE target_id = $1 AND event = 'entity.update'"#,
    )
    .bind(device_id)
    .fetch_one(&pool)
    .await
    .expect("count entity.update audit rows");
    assert_eq!(
        entity_update_count, 1,
        "status mutations must not emit duplicate generic entity.update rows"
    );

    for event in ["entity.enable", "entity.disable", "entity.restore"] {
        let details = latest_entity_audit_details(&pool, device_id, event).await;
        assert_eq!(details, serde_json::json!({}), "{event}");
    }
    let delete_details = latest_entity_audit_details(&pool, device_id, "entity.delete").await;
    assert_eq!(
        delete_details,
        serde_json::json!({
            "certificate_revocations": {
                "count": 0,
                "credential_ids": [],
                "issuer_ids": [],
                "reason": "entity_deleted",
            }
        }),
        "entity.delete"
    );

    let resource_details =
        latest_resource_audit_details(&pool, channel_id, "resource.update").await;
    assert_eq!(
        resource_details["updated_fields"],
        serde_json::json!(["name"])
    );

    for event in ["resource.delete", "resource.restore"] {
        let details = latest_resource_audit_details(&pool, channel_id, event).await;
        assert_eq!(details, serde_json::json!({}), "{event}");
    }
}

#[tokio::test]
#[ignore]
async fn deleting_role_assignment_works_with_a_single_connection_pool() {
    let pool = atom_app::testing::single_connection_database().await;
    let assignment_id = Uuid::new_v4();
    crate::common::db::query(
        r#"INSERT INTO role_assignments (id, subject_kind, subject_id, role_id)
           VALUES ($1, 'entity', $2, $3)"#,
        r#"INSERT INTO role_assignments (id, subject_kind, subject_id, role_id)
           VALUES ($1, 'entity', $2, $3)"#,
    )
    .bind(assignment_id)
    .bind(common::admin_id())
    .bind(common::admin_role_id())
    .execute(&pool)
    .await
    .expect("insert role assignment");

    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        authz_repo::delete_role_assignment_with_audit(
            &pool,
            false,
            Some(common::admin_id()),
            assignment_id,
        ),
    )
    .await
    .expect("delete must not wait for a second pool connection")
    .expect("delete role assignment");
}

#[tokio::test]
#[ignore]
async fn creating_role_assignment_works_with_a_single_connection_pool() {
    let setup_pool = common::pool().await;
    let tenant_id = tenant(&setup_pool).await;
    let subject_id = tenant_entity(&setup_pool, tenant_id, "human").await;
    let role_id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO roles (id, name, tenant_id) VALUES ($1, $2, $3)",
        r#"INSERT INTO roles (id, name, tenant_id) VALUES ($1, $2, $3)"#,
    )
    .bind(role_id)
    .bind(format!("single-connection-role-{role_id}"))
    .bind(tenant_id)
    .execute(&setup_pool)
    .await
    .expect("insert role");
    drop(setup_pool);

    let pool = atom_app::testing::single_connection_database().await;

    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        authz_repo::create_role_assignment_with_audit(
            &pool,
            false,
            Some(common::admin_id()),
            CreateRoleAssignment {
                tenant_id: Some(tenant_id),
                subject_kind: SubjectKind::Entity,
                subject_id,
                role_id,
            },
        ),
    )
    .await
    .expect("create must not wait for a second pool connection")
    .expect("create role assignment");
}

/// Through an actual GraphQL resolver, an exact-object read deny must override a
/// tenant-wide read allow. The `entity(id)` resolver falls back to the
/// control-plane gate when the PDP denies, so the gate must apply cross-scope
/// deny-override (the GraphQL gate previously used a sequential-OR copy that let
/// the tenant allow win).
#[tokio::test]
#[ignore]
async fn graphql_entity_read_object_deny_overrides_tenant_allow() {
    let pool = common::pool().await;
    let tenant_id = tenant(&pool).await;
    let subject = tenant_entity(&pool, tenant_id, "human").await;
    let target = tenant_entity(&pool, tenant_id, "human").await;
    let read = seeded_action(&pool, "read").await;

    // Tenant-wide read allow + exact-object read deny on the target, both to the subject.
    let allow_block: Uuid = crate::common::db::query_scalar("INSERT INTO permission_blocks (scope_mode, tenant_id, effect, conditions) VALUES ('tenant', $1, 'allow', '{}') RETURNING id", r#"INSERT INTO permission_blocks (scope_mode, tenant_id, effect, conditions) VALUES ('tenant', $1, 'allow', '{}') RETURNING id"#)
    .bind(tenant_id)
    .fetch_one(&pool)
    .await
    .expect("allow block");
    let deny_block: Uuid = crate::common::db::query_scalar("INSERT INTO permission_blocks (scope_mode, object_id, effect, conditions) VALUES ('object', $1, 'deny', '{}') RETURNING id", r#"INSERT INTO permission_blocks (scope_mode, object_id, effect, conditions) VALUES ('object', $1, 'deny', '{}') RETURNING id"#)
    .bind(target)
    .fetch_one(&pool)
    .await
    .expect("deny block");
    for block in [allow_block, deny_block] {
        crate::common::db::query("INSERT INTO permission_block_actions (permission_block_id, action_id) VALUES ($1, $2)", r#"INSERT INTO permission_block_actions (permission_block_id, action_id) VALUES ($1, $2)"#)
        .bind(block)
        .bind(read)
        .execute(&pool)
        .await
        .expect("block action");
        crate::common::db::query("INSERT INTO direct_policies (tenant_id, subject_kind, subject_id, permission_block_id) VALUES ($1, 'entity', $2, $3)", r#"INSERT INTO direct_policies (tenant_id, subject_kind, subject_id, permission_block_id) VALUES ($1, 'entity', $2, $3)"#)
            .bind(tenant_id)
            .bind(subject)
            .bind(block)
            .execute(&pool)
            .await
            .expect("direct policy");
    }

    let schema = build_schema(state(pool.clone()));
    let resp = schema
        .execute(authed_as(
            subject,
            format!("{{ entity(id: \"{target}\") {{ id }} }}"),
        ))
        .await;
    assert!(
        !resp.errors.is_empty(),
        "object read deny must override tenant read allow through the GraphQL gate, got: {:?}",
        resp.data
    );
}

/// manage implies read, evaluated through the PDP (not the old coarse gate
/// fallback). A caller with an object_type-scoped `manage` allow — a scope the
/// gate fallback did not match — can now read the entity.
#[tokio::test]
#[ignore]
async fn graphql_entity_read_allowed_via_object_type_manage() {
    // The engine's own behaviour: goes with the engine.
    let _engine = crate::common::engine_decides();
    let pool = common::pool().await;
    let tenant_id = tenant(&pool).await;
    let subject = tenant_entity(&pool, tenant_id, "human").await;
    let target = tenant_entity(&pool, tenant_id, "human").await;
    let manage = seeded_action(&pool, "manage").await;

    let block: Uuid = crate::common::db::query_scalar("INSERT INTO permission_blocks (scope_mode, object_kind, object_type, tenant_id, effect, conditions) VALUES ('object_type', 'entity', 'entity:human', $1, 'allow', '{}') RETURNING id", r#"INSERT INTO permission_blocks (scope_mode, object_kind, object_type, tenant_id, effect, conditions) VALUES ('object_type', 'entity', 'entity:human', $1, 'allow', '{}') RETURNING id"#)
    .bind(tenant_id)
    .fetch_one(&pool)
    .await
    .expect("manage block");
    crate::common::db::query(
        "INSERT INTO permission_block_actions (permission_block_id, action_id) VALUES ($1, $2)",
        r#"INSERT INTO permission_block_actions (permission_block_id, action_id) VALUES ($1, $2)"#,
    )
    .bind(block)
    .bind(manage)
    .execute(&pool)
    .await
    .expect("block action");
    crate::common::db::query("INSERT INTO direct_policies (tenant_id, subject_kind, subject_id, permission_block_id) VALUES ($1, 'entity', $2, $3)", r#"INSERT INTO direct_policies (tenant_id, subject_kind, subject_id, permission_block_id) VALUES ($1, 'entity', $2, $3)"#)
        .bind(tenant_id)
        .bind(subject)
        .bind(block)
        .execute(&pool)
        .await
        .expect("direct policy");

    let schema = build_schema(state(pool.clone()));
    let resp = schema
        .execute(authed_as(
            subject,
            format!("{{ entity(id: \"{target}\") {{ id }} }}"),
        ))
        .await;
    assert!(
        resp.errors.is_empty(),
        "object_type manage must grant read through the PDP: {:?}",
        resp.errors
    );
    let data = resp.data.into_json().expect("json");
    assert_eq!(data["entity"]["id"], serde_json::json!(target.to_string()));
}

/// A tenant visible through an object-kind scoped tenant grant must also be
/// readable through `tenant(id)`. Listing already accepted this grant shape;
/// the point lookup used the coarser control-plane gate and rejected it.
#[tokio::test]
#[ignore]
async fn graphql_tenant_read_matches_listing_object_kind_grant() {
    // The engine's own behaviour: goes with the engine.
    let _engine = crate::common::engine_decides();
    let pool = common::pool().await;
    let tenant_id = tenant(&pool).await;
    let subject = tenant_entity(&pool, tenant_id, "human").await;
    let read = seeded_action(&pool, "read").await;

    let block: Uuid = crate::common::db::query_scalar(
        "INSERT INTO permission_blocks
           (scope_mode, tenant_id, object_kind, effect, conditions)
         VALUES ('object_kind', $1, 'tenant', 'allow', '{}')
         RETURNING id",
        r#"INSERT INTO permission_blocks
           (scope_mode, tenant_id, object_kind, effect, conditions)
         VALUES ('object_kind', $1, 'tenant', 'allow', '{}')
         RETURNING id"#,
    )
    .bind(tenant_id)
    .fetch_one(&pool)
    .await
    .expect("tenant object-kind read block");
    crate::common::db::query(
        "INSERT INTO permission_block_actions (permission_block_id, action_id) VALUES ($1, $2)",
        r#"INSERT INTO permission_block_actions (permission_block_id, action_id) VALUES ($1, $2)"#,
    )
    .bind(block)
    .bind(read)
    .execute(&pool)
    .await
    .expect("block action");
    crate::common::db::query(
        "INSERT INTO direct_policies
           (tenant_id, subject_kind, subject_id, permission_block_id)
         VALUES ($1, 'entity', $2, $3)",
        r#"INSERT INTO direct_policies
           (tenant_id, subject_kind, subject_id, permission_block_id)
         VALUES ($1, 'entity', $2, $3)"#,
    )
    .bind(tenant_id)
    .bind(subject)
    .bind(block)
    .execute(&pool)
    .await
    .expect("direct policy");

    let schema = build_schema(state(pool.clone()));
    let listed = schema
        .execute(authed_as(subject, "{ tenants { items { id } total } }"))
        .await;
    assert!(
        listed.errors.is_empty(),
        "tenant list should accept object-kind tenant grants: {:?}",
        listed.errors
    );
    let listed_data = listed.data.into_json().expect("json");
    assert!(listed_data["tenants"]["items"]
        .as_array()
        .expect("tenant items")
        .iter()
        .any(|item| item["id"] == serde_json::json!(tenant_id.to_string())));

    let fetched = schema
        .execute(authed_as(
            subject,
            format!("{{ tenant(id: \"{tenant_id}\") {{ id }} }}"),
        ))
        .await;
    assert!(
        fetched.errors.is_empty(),
        "tenant(id) should use the same object-level PDP semantics as listing: {:?}",
        fetched.errors
    );
    let fetched_data = fetched.data.into_json().expect("json");
    assert_eq!(
        fetched_data["tenant"]["id"],
        serde_json::json!(tenant_id.to_string())
    );
}

/// A plain active tenant member can see and read the tenant, but membership does
/// not expose tenant administration surfaces such as member or invitation lists.
#[tokio::test]
#[ignore]
async fn graphql_membership_reads_tenant_without_admin_lists() {
    let pool = common::pool().await;
    let tenant_id = tenant(&pool).await;
    let member = entity(&pool, "human").await;
    add_tenant_membership(&pool, tenant_id, member).await;
    let schema = build_schema(state(pool));

    let listed = schema
        .execute(authed_as(
            member,
            r#"
            {
              tenants {
                items { id }
                total
              }
            }
            "#,
        ))
        .await;
    assert!(listed.errors.is_empty(), "{:?}", listed.errors);
    let listed_data = listed.data.into_json().expect("json");
    assert!(listed_data["tenants"]["items"]
        .as_array()
        .expect("tenant items")
        .iter()
        .any(|item| item["id"] == serde_json::json!(tenant_id.to_string())));

    let fetched = schema
        .execute(authed_as(
            member,
            format!("{{ tenant(id: \"{tenant_id}\") {{ id }} }}"),
        ))
        .await;
    assert!(fetched.errors.is_empty(), "{:?}", fetched.errors);
    assert_eq!(
        fetched.data.into_json().expect("json")["tenant"]["id"],
        serde_json::json!(tenant_id.to_string())
    );

    let checked = schema
        .execute(authed_as(
            member,
            format!(
                r#"
                mutation {{
                  authzCheck(input: {{
                    subjectId: "{member}",
                    action: "read",
                    objectKind: "tenant",
                    objectId: "{tenant_id}"
                  }}) {{
                    allowed
                    reason
                  }}
                }}
                "#
            ),
        ))
        .await;
    assert!(checked.errors.is_empty(), "{:?}", checked.errors);
    assert_eq!(
        checked.data.into_json().expect("json")["authzCheck"]["allowed"],
        true
    );

    let members = schema
        .execute(authed_as(
            member,
            format!("{{ tenantMembers(tenantId: \"{tenant_id}\") {{ total }} }}"),
        ))
        .await;
    assert!(
        !members.errors.is_empty(),
        "plain membership must not allow tenantMembers"
    );
    assert!(members.errors[0].message.contains("forbidden"));

    let invitations = schema
        .execute(authed_as(
            member,
            format!("{{ tenantInvitations(tenantId: \"{tenant_id}\") {{ total }} }}"),
        ))
        .await;
    assert!(
        !invitations.errors.is_empty(),
        "plain membership must not allow tenantInvitations"
    );
    assert!(invitations.errors[0].message.contains("forbidden"));
}
