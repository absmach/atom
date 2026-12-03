//! AppSpec v1 (`ATOM-E01-S02..S04`) unit and PostgreSQL/SQLite integration tests.
//!
//! Covers:
//! - `AppSpecV1` strict validation (`deny_unknown_fields`, unsupported capability,
//!   invalid `app.key` slug, raw secret rejection, missing required secret env var)
//! - Zero-side-effect `planAppSpec` dry-run diffing (`create`, `update`, `noop`,
//!   `remove`, `blocked_incompatible`) with zero DB/audit/outbox writes
//! - Live resource schema compatibility check on `enforced: true`, immutable
//!   `profile_versions`, `managed_by = 'config'` conflicts, and destructive
//!   collection removal guards (`allow_destructive: false` vs `true`)
//! - `applyAppSpec` idempotent replay, `IDEMPOTENCY_CONFLICT`, `REVISION_CONFLICT`,
//!   `managed_by = 'appspec'` write protection (`updateProfile`, `createProfileVersion`,
//!   `updateProfileVersion`, `updateApiEndpoint`, `enableApiEndpoint`,
//!   `disableApiEndpoint`), and runtime `resources` mutability across regeneration
//! - M2 alignment: `ScopeMode::ObjectType` (`resource:<kind>`), `ScopeMode::Owner`,
//!   and `auth.default_member_roles` auto-assigned across `addTenantMember`,
//!   `acceptTenantInvitation`, and `acceptTenantInvitationToken`
//! - Builder bearer & browser credential separation across HTTP `POST /graphql`
//!   and `POST /mcp`, scoped runtime vs scoped builder tokens

mod common;

use async_graphql::{Request as GqlRequest, Variables};
use atom::{
    appspec::{
        compat,
        model::{
            deterministic_api_endpoint_id, deterministic_profile_id,
            deterministic_profile_version_id, deterministic_role_id, APPSPEC_SCHEMA_VERSION,
            KERNEL_VERSION,
        },
    },
    auth::AuthContext,
    config::Config,
    graphql::build_schema,
    identity::{access_tokens, repo as identity_repo, service as identity_service},
    keys,
    models::{
        entity::CreateEntity,
        enums::{CredentialKind, EntityKind},
        tenant::{CreateTenant, CreateTenantInvitation},
        token::{AccessTokenPermission, CreateAccessToken},
    },
    routes,
    state::AppState,
    tenants::repo as tenant_repo,
};
use axum::{
    body::{to_bytes, Body},
    http::{header, Method, Request, StatusCode},
};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

async fn fixture() -> (
    atom::db::Database,
    Config,
    AppState,
    atom::graphql::AtomSchema,
) {
    let db = common::pool().await;
    let config = Config::for_tests();
    keys::bootstrap_if_needed(&db, &config.signing_keys)
        .await
        .expect("keys");
    let active_keys = keys::load_active_keys(&db, &config.signing_keys)
        .await
        .expect("active keys");
    let state = AppState::new(db.clone(), config.clone(), active_keys, None);
    let schema = build_schema(state.clone());
    (db, config, state, schema)
}

fn gql(entity_id: Uuid, query: &str, vars: Value) -> GqlRequest {
    GqlRequest::new(query)
        .variables(Variables::from_json(vars))
        .data(AuthContext {
            entity_id,
            ..Default::default()
        })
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

async fn make_tenant(pool: &atom::db::Database, label: &str) -> Uuid {
    tenant_repo::create_tenant(
        pool,
        CreateTenant {
            id: None,
            name: format!("m59-{label}-{}", Uuid::new_v4()),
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

async fn make_entity(
    pool: &atom::db::Database,
    tenant_id: Option<Uuid>,
    kind: EntityKind,
    label: &str,
    email: Option<&str>,
) -> atom::models::entity::Entity {
    let attributes = match email {
        Some(email) => json!({ "email": email }),
        None => json!({}),
    };
    identity_repo::create_entity(
        pool,
        CreateEntity {
            id: None,
            kind: Some(kind),
            profile_id: None,
            profile_version_id: None,
            name: format!("m59-{label}-{}", Uuid::new_v4()),
            alias: None,
            external_id: None,
            tenant_id,
            attributes,
        },
    )
    .await
    .expect("create entity")
}

async fn count_table(pool: &atom::db::Database, table: &str) -> i64 {
    let sql = format!("SELECT COUNT(*) FROM {table}");
    common::db::query_scalar::<i64>(&sql, &sql)
        .fetch_one(pool)
        .await
        .expect("count rows")
}

async fn action_id_by_name(pool: &atom::db::Database, name: &str) -> Uuid {
    common::db::query_scalar::<Uuid>(
        "SELECT id FROM actions WHERE name = $1",
        "SELECT id FROM actions WHERE name = $1",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .expect("action id")
}

fn sample_spec(app_id: Uuid, tenant_id: Option<Uuid>, app_key: &str) -> Value {
    json!({
        "schema_version": APPSPEC_SCHEMA_VERSION,
        "app": {
            "id": app_id,
            "key": app_key,
            "name": "M59 CRM App",
            "environment": "development",
            "tenant_id": tenant_id,
        },
        "capabilities": {
            "kernel_version": KERNEL_VERSION,
            "required": ["resource_profiles", "collection_authz", "custom_endpoints", "object_groups"],
            "min_object_coordination_version": 1,
        },
        "auth": {
            "default_member_roles": ["member"],
            "required_oauth_providers": [],
        },
        "collections": [
            {
                "kind": "deal",
                "display_name": "Deals",
                "description": "Sales deals",
                "enforced": true,
                "status": "active",
                "schema": {
                    "version": 1,
                    "status": "active",
                    "json_schema": {
                        "type": "object",
                        "required": ["amount"],
                        "properties": {
                            "amount": { "type": "number", "minimum": 0 },
                            "stage": { "type": "string" }
                        },
                        "additionalProperties": false
                    },
                    "ui_schema": {}
                }
            }
        ],
        "actions": [
            {
                "name": format!("deal.close.{app_key}"),
                "description": "Close a deal",
                "applicability": [
                    { "object_kind": "resource", "object_type": "resource:deal" }
                ]
            }
        ],
        "action_assignment_rules": [],
        "object_groups": [
            {
                "key": "sales",
                "name": format!("sales-{app_key}"),
                "description": "Sales object group"
            }
        ],
        "permission_blocks": [
            {
                "key": "deal_create",
                "scope": {
                    "mode": "object_type",
                    "object_kind": "resource",
                    "object_type": "resource:deal"
                },
                "actions": ["create"],
                "effect": "allow"
            },
            {
                "key": "deal_owner_rw",
                "scope": {
                    "mode": "owner",
                    "object_kind": "resource",
                    "object_type": "resource:deal"
                },
                "actions": ["read", "update", "delete"],
                "effect": "allow"
            }
        ],
        "roles": [
            {
                "key": "member",
                "name": format!("member-{app_key}"),
                "description": "Default deal member",
                "permission_blocks": ["deal_create", "deal_owner_rw"]
            }
        ],
        "role_assignments": [],
        "api_endpoints": [
            {
                "key": "list_deals",
                "name": "List Deals",
                "method": "GET",
                "path": format!("/api/custom/{app_key}/deals"),
                "operation_kind": "query",
                "graphql": "query { resources(kind: \"deal\") { total items { id name } } }",
                "status": "active"
            }
        ],
        "secrets": []
    })
}

const PLAN_MUT: &str = r#"
query($input: PlanAppSpecInput!) {
    planAppSpec(input: $input) {
        appId
        appKey
        tenantId
        currentRevision
        targetRevision
        revisionMatches
        compatible
        hasChanges
        creates
        updates
        noops
        removes
        blocked
        specSha256
        items {
            action
            resourceKind
            key
            targetId
            path
            summary
            reason
            affectedCount
            sampleIds
        }
    }
}
"#;

const APPLY_MUT: &str = r#"
mutation($input: ApplyAppSpecInput!) {
    applyAppSpec(input: $input) {
        appId
        appKey
        tenantId
        revision
        requestId
        idempotentReplay
        specSha256
        appliedAt
        plan {
            currentRevision
            targetRevision
            compatible
            hasChanges
            creates
            updates
            noops
            removes
            blocked
        }
    }
}
"#;

const GET_APPSPEC_QUERY: &str = r#"
query($tenantId: ID, $appId: ID) {
    appSpec(tenantId: $tenantId, appId: $appId) {
        appId
        tenantId
        appKey
        environment
        currentRevision
        specSha256
        managedObjects {
            profileIds
            profileVersionIds
            actionIds
            objectGroupIds
            permissionBlockIds
            roleIds
            defaultMemberRoleIds
            apiEndpointIds
        }
    }
}
"#;

async fn http_json(
    app: &axum::Router,
    method: Method,
    uri: &str,
    headers: &[(&str, &str)],
    body: Value,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json");
    for (k, v) in headers {
        builder = builder.header(*k, *v);
    }
    let resp = app
        .clone()
        .oneshot(
            builder
                .body(Body::from(serde_json::to_vec(&body).expect("json body")))
                .expect("http request"),
        )
        .await
        .expect("http response");
    let status = resp.status();
    let bytes = to_bytes(resp.into_body(), usize::MAX)
        .await
        .expect("response bytes");
    let json = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
    (status, json)
}

// ─── Unit Tests (No DB Required) ─────────────────────────────────────────────

#[test]
fn appspec_v1_validation_rejects_unknown_fields_bad_capabilities_slugs_and_secrets() {
    let cfg = Config::for_tests();
    let app_id = Uuid::new_v4();
    let tid = Uuid::new_v4();

    // 1. Unknown field rejected via serde(deny_unknown_fields)
    let mut unknown = sample_spec(app_id, Some(tid), "unit-unknown");
    unknown["unexpected_top_field"] = json!(true);
    let err = compat::parse_spec(&unknown).expect_err("unknown field must fail");
    assert!(
        err.to_string().contains("unknown field"),
        "unexpected error: {err}"
    );

    // 2. Unsupported capability, invalid slug, raw secret prefix, and missing env var
    let mut bad = sample_spec(app_id, Some(tid), "Invalid_Slug!");
    bad["capabilities"]["required"] = json!(["not_a_real_capability"]);
    bad["secrets"] = json!([
        {
            "key": "atom_leaked_token_value",
            "kind": "env",
            "env_var": "ATOM_M59_DEFINITELY_UNSET_ENV_VAR",
            "required": true
        },
        {
            "key": "stripe_key",
            "kind": "env",
            "env_var": "STRIPE_SECRET_KEY",
            "description": "sk_live_should_never_be_here",
            "required": false
        },
        {
            "key": "unset_env",
            "kind": "env",
            "env_var": "ATOM_M59_UNSET_SECRET_999",
            "required": true
        }
    ]);
    let parsed = compat::parse_spec(&bad).expect("parses structurally");
    let items = compat::validate_spec(&parsed, &cfg);
    let paths: Vec<&str> = items.iter().filter_map(|i| i.path.as_deref()).collect();
    assert!(paths.contains(&"$.app.key"), "got paths: {paths:?}");
    assert!(
        paths.contains(&"$.capabilities.required[0]"),
        "got paths: {paths:?}"
    );
    assert!(paths.contains(&"$.secrets[0].key"), "got paths: {paths:?}");
    assert!(
        paths.contains(&"$.secrets[1].description"),
        "got paths: {paths:?}"
    );
    assert!(
        paths.contains(&"$.secrets[2].env_var"),
        "got paths: {paths:?}"
    );
}

// ─── DB-Gated Integration Tests (PostgreSQL & SQLite via common::pool()) ─────

#[tokio::test]
#[ignore]
async fn plan_appspec_is_zero_side_effect_and_reports_create_noop_update_blocked_remove() {
    let (pool, _cfg, _state, schema) = fixture().await;
    let tenant_id = make_tenant(&pool, "plan").await;
    let app_id = Uuid::new_v4();
    let app_key = format!("plan-{}", &app_id.to_string()[..8]);
    let spec = sample_spec(app_id, Some(tenant_id), &app_key);

    let appspecs_before = count_table(&pool, "appspecs").await;
    let revisions_before = count_table(&pool, "appspec_revisions").await;
    let profiles_before = count_table(&pool, "profiles").await;
    let roles_before = count_table(&pool, "roles").await;
    let audits_before = count_table(&pool, "audit_logs").await;
    let outbox_before = count_table(&pool, "event_outbox").await;

    // 1. Dry-run plan on fresh tenant produces creates with ZERO side effects.
    let plan_resp = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": spec } }),
        ))
        .await;
    assert!(plan_resp.errors.is_empty(), "{:?}", plan_resp.errors);
    let plan = &plan_resp.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(plan["compatible"], true);
    assert_eq!(plan["hasChanges"], true);
    assert_eq!(plan["currentRevision"], 0);
    assert_eq!(plan["targetRevision"], 1);
    assert!(plan["creates"].as_u64().unwrap() >= 6);
    assert_eq!(plan["blocked"], 0);

    assert_eq!(count_table(&pool, "appspecs").await, appspecs_before);
    assert_eq!(
        count_table(&pool, "appspec_revisions").await,
        revisions_before
    );
    assert_eq!(count_table(&pool, "profiles").await, profiles_before);
    assert_eq!(count_table(&pool, "roles").await, roles_before);
    assert_eq!(count_table(&pool, "audit_logs").await, audits_before);
    assert_eq!(count_table(&pool, "event_outbox").await, outbox_before);

    // 2. Apply once -> revision 1.
    let apply_resp = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec } }),
        ))
        .await;
    assert!(apply_resp.errors.is_empty(), "{:?}", apply_resp.errors);
    assert_eq!(
        apply_resp.data.into_json().unwrap()["applyAppSpec"]["revision"],
        1
    );

    // 3. Re-plan identical spec -> all noop, hasChanges = false.
    let noop_resp = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": spec, "expectedRevision": 1 } }),
        ))
        .await;
    assert!(noop_resp.errors.is_empty(), "{:?}", noop_resp.errors);
    let noop_plan = &noop_resp.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(noop_plan["compatible"], true);
    assert_eq!(noop_plan["hasChanges"], false);
    assert_eq!(noop_plan["creates"], 0);
    assert_eq!(noop_plan["updates"], 0);
    assert_eq!(noop_plan["removes"], 0);
    assert_eq!(noop_plan["targetRevision"], 1);
    assert!(noop_plan["noops"].as_u64().unwrap() >= 6);

    // 4. Remove api_endpoint + update collection description:
    //    allowDestructive=false -> blocked_incompatible; allowDestructive=true -> remove + update.
    let mut updated_spec = spec.clone();
    updated_spec["collections"][0]["description"] = json!("Updated deals description");
    updated_spec["api_endpoints"] = json!([]);

    let audits_mid = count_table(&pool, "audit_logs").await;
    let revs_mid = count_table(&pool, "appspec_revisions").await;

    let blocked_resp = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": updated_spec, "expectedRevision": 1, "allowDestructive": false } }),
        ))
        .await;
    assert!(blocked_resp.errors.is_empty(), "{:?}", blocked_resp.errors);
    let blocked_plan = &blocked_resp.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(blocked_plan["compatible"], false);
    assert!(blocked_plan["blocked"].as_u64().unwrap() >= 1);
    assert!(blocked_plan["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["action"] == "blocked_incompatible" && item["resourceKind"] == "api_endpoint"));

    let remove_resp = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": updated_spec, "expectedRevision": 1, "allowDestructive": true } }),
        ))
        .await;
    assert!(remove_resp.errors.is_empty(), "{:?}", remove_resp.errors);
    let remove_plan = &remove_resp.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(remove_plan["compatible"], true);
    assert_eq!(remove_plan["updates"], 1);
    assert_eq!(remove_plan["removes"], 1);
    assert_eq!(remove_plan["targetRevision"], 2);

    assert_eq!(count_table(&pool, "audit_logs").await, audits_mid);
    assert_eq!(count_table(&pool, "appspec_revisions").await, revs_mid);
}

#[tokio::test]
#[ignore]
async fn compatibility_immutability_config_conflict_and_destructive_collection_guard() {
    let (pool, _cfg, _state, schema) = fixture().await;
    let tenant_id = make_tenant(&pool, "compat").await;
    let app_id = Uuid::new_v4();
    let app_key = format!("cmp-{}", &app_id.to_string()[..8]);
    let spec_v1 = sample_spec(app_id, Some(tenant_id), &app_key);

    // 1. Apply v1.
    let apply_v1 = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_v1 } }),
        ))
        .await;
    assert!(apply_v1.errors.is_empty(), "{:?}", apply_v1.errors);

    // 2. Create a live `deal` resource valid under v1 (`{ amount: 100 }`).
    let create_res = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreateResourceInput!) {
                createResource(input: $input) { id kind attributes }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "kind": "deal",
                    "name": "deal-1",
                    "attributes": { "amount": 100 }
                }
            }),
        ))
        .await;
    assert!(create_res.errors.is_empty(), "{:?}", create_res.errors);
    let deal_id: Uuid = create_res.data.into_json().unwrap()["createResource"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // 3. Mutating schema without bumping schema.version is blocked (immutable profile_versions).
    let mut same_ver_bad = spec_v1.clone();
    same_ver_bad["collections"][0]["schema"]["json_schema"]["properties"]["note"] =
        json!({ "type": "string" });
    let immut_plan = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": same_ver_bad } }),
        ))
        .await;
    assert!(immut_plan.errors.is_empty(), "{:?}", immut_plan.errors);
    let immut_data = &immut_plan.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(immut_data["compatible"], false);
    assert!(immut_data["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["action"] == "blocked_incompatible" && i["resourceKind"] == "profile_version"));

    // 4. Bumping schema.version=2 with an incompatible required field blocks against live resource.
    let mut v2_incompat = spec_v1.clone();
    v2_incompat["collections"][0]["schema"]["version"] = json!(2);
    v2_incompat["collections"][0]["schema"]["json_schema"] = json!({
        "type": "object",
        "required": ["amount", "currency"],
        "properties": {
            "amount": { "type": "number", "minimum": 0 },
            "currency": { "type": "string" }
        },
        "additionalProperties": false
    });
    let compat_plan = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": v2_incompat } }),
        ))
        .await;
    assert!(compat_plan.errors.is_empty(), "{:?}", compat_plan.errors);
    let compat_data = &compat_plan.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(compat_data["compatible"], false);
    let live_err = compat_data["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["action"] == "blocked_incompatible" && i["affectedCount"] == 1)
        .expect("expected live resource incompatibility item");
    assert_eq!(live_err["sampleIds"], json!([deal_id.to_string()]));

    // 5. Removing collection with a live resource is blocked even with allowDestructive: true.
    let mut removed_col = spec_v1.clone();
    removed_col["collections"] = json!([]);
    let rm_live = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": removed_col, "allowDestructive": true } }),
        ))
        .await;
    assert!(rm_live.errors.is_empty(), "{:?}", rm_live.errors);
    let rm_live_data = &rm_live.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(rm_live_data["compatible"], false);
    assert!(rm_live_data["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["action"] == "blocked_incompatible"
            && i["resourceKind"] == "collection"
            && i["affectedCount"] == 1));

    // 6. Delete + purge the live resource; now allowDestructive=false blocks, true removes!
    let del_res = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($id: ID!) { deleteResource(id: $id) }"#,
            json!({ "id": deal_id }),
        ))
        .await;
    assert!(del_res.errors.is_empty(), "{:?}", del_res.errors);
    let purge_res = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($id: ID!) { purgeResource(id: $id) }"#,
            json!({ "id": deal_id }),
        ))
        .await;
    assert!(purge_res.errors.is_empty(), "{:?}", purge_res.errors);

    let rm_no_flag = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": removed_col, "allowDestructive": false } }),
        ))
        .await;
    assert!(rm_no_flag.errors.is_empty(), "{:?}", rm_no_flag.errors);
    assert_eq!(
        rm_no_flag.data.into_json().unwrap()["planAppSpec"]["compatible"],
        false
    );

    let rm_with_flag = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": removed_col, "allowDestructive": true } }),
        ))
        .await;
    assert!(rm_with_flag.errors.is_empty(), "{:?}", rm_with_flag.errors);
    let rm_with_flag_data = &rm_with_flag.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(rm_with_flag_data["compatible"], true);
    assert!(rm_with_flag_data["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["action"] == "remove" && i["resourceKind"] == "collection"));

    // 7. managed_by = 'config' conflict on an existing role is blocked.
    let role_id = deterministic_role_id(Some(tenant_id), "member");
    common::db::query(
        "UPDATE roles SET managed_by = 'config' WHERE id = $1",
        "UPDATE roles SET managed_by = 'config' WHERE id = $1",
    )
    .bind(role_id)
    .execute(&pool)
    .await
    .expect("mark role config-managed");

    let cfg_conflict = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_v1 } }),
        ))
        .await;
    assert_eq!(error_code(&cfg_conflict).as_deref(), Some("CONFLICT"));
    assert!(cfg_conflict.errors[0].message.contains("APPSPEC_INCOMPATIBLE"));
}

#[tokio::test]
#[ignore]
async fn apply_idempotency_revision_conflict_write_protection_and_resource_mutability() {
    let (pool, _cfg, _state, schema) = fixture().await;
    let tenant_id = make_tenant(&pool, "apply").await;
    let app_id = Uuid::new_v4();
    let app_key = format!("app-{}", &app_id.to_string()[..8]);
    let spec_v1 = sample_spec(app_id, Some(tenant_id), &app_key);
    let req1 = Uuid::new_v4();

    // 1. Apply revision 1.
    let first = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": req1, "spec": spec_v1 } }),
        ))
        .await;
    assert!(first.errors.is_empty(), "{:?}", first.errors);
    let first_data = &first.data.into_json().unwrap()["applyAppSpec"];
    assert_eq!(first_data["revision"], 1);
    assert_eq!(first_data["idempotentReplay"], false);

    // 2. Idempotent replay with identical request_id + payload -> idempotentReplay = true.
    let replay = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": req1, "spec": spec_v1 } }),
        ))
        .await;
    assert!(replay.errors.is_empty(), "{:?}", replay.errors);
    let replay_data = &replay.data.into_json().unwrap()["applyAppSpec"];
    assert_eq!(replay_data["revision"], 1);
    assert_eq!(replay_data["idempotentReplay"], true);

    // 3. Same request_id with different payload -> IDEMPOTENCY_CONFLICT.
    let mut modified = spec_v1.clone();
    modified["app"]["name"] = json!("Different Name");
    let conflict = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": req1, "spec": modified } }),
        ))
        .await;
    assert_eq!(error_code(&conflict).as_deref(), Some("CONFLICT"));
    assert_eq!(conflict.errors[0].message, "IDEMPOTENCY_CONFLICT");

    // 4. Stale expectedRevision -> REVISION_CONFLICT.
    let rev_conflict = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({
                "input": {
                    "requestId": Uuid::new_v4(),
                    "spec": spec_v1,
                    "expectedRevision": 99
                }
            }),
        ))
        .await;
    assert_eq!(error_code(&rev_conflict).as_deref(), Some("CONFLICT"));
    assert_eq!(rev_conflict.errors[0].message, "REVISION_CONFLICT");

    // 5. get appSpec returns persisted state & deterministic manifest IDs.
    let state_resp = schema
        .execute(gql(
            common::admin_id(),
            GET_APPSPEC_QUERY,
            json!({ "tenantId": tenant_id }),
        ))
        .await;
    assert!(state_resp.errors.is_empty(), "{:?}", state_resp.errors);
    let spec_state = &state_resp.data.into_json().unwrap()["appSpec"];
    assert_eq!(spec_state["currentRevision"], 1);
    assert_eq!(spec_state["appId"], app_id.to_string());

    let profile_id = deterministic_profile_id(Some(tenant_id), "deal", "deal");
    let version_id = deterministic_profile_version_id(profile_id, 1);
    let endpoint_id = deterministic_api_endpoint_id(Some(tenant_id), "list_deals");

    // 6. managed_by = 'appspec' rejects direct API writes on profiles, versions, and endpoints.
    let upd_prof = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($id: ID!) {
                updateProfile(id: $id, input: { displayName: "Hacked" }) { id }
            }"#,
            json!({ "id": profile_id }),
        ))
        .await;
    assert_eq!(error_code(&upd_prof).as_deref(), Some("CONFLICT"));

    let new_ver = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($pid: ID!) {
                createProfileVersion(profileId: $pid, input: { version: 99, jsonSchema: {} }) { id }
            }"#,
            json!({ "pid": profile_id }),
        ))
        .await;
    assert_eq!(error_code(&new_ver).as_deref(), Some("CONFLICT"));

    let upd_ver = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($id: ID!) {
                updateProfileVersion(id: $id, input: { status: "disabled" }) { id }
            }"#,
            json!({ "id": version_id }),
        ))
        .await;
    assert_eq!(error_code(&upd_ver).as_deref(), Some("CONFLICT"));

    let upd_ep = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($id: ID!) {
                updateApiEndpoint(id: $id, input: { name: "Hacked Endpoint" }) { id }
            }"#,
            json!({ "id": endpoint_id }),
        ))
        .await;
    assert_eq!(error_code(&upd_ep).as_deref(), Some("CONFLICT"));

    let dis_ep = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($id: ID!) { disableApiEndpoint(id: $id) { id } }"#,
            json!({ "id": endpoint_id }),
        ))
        .await;
    assert_eq!(error_code(&dis_ep).as_deref(), Some("CONFLICT"));

    let en_ep = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($id: ID!) { enableApiEndpoint(id: $id) { id } }"#,
            json!({ "id": endpoint_id }),
        ))
        .await;
    assert_eq!(error_code(&en_ep).as_deref(), Some("CONFLICT"));

    // 7. Runtime resources remain user-mutable via updateResource & commitObjectChanges,
    //    and survive compatible AppSpec regeneration (v1 -> v2).
    let deal_id = Uuid::new_v4();
    let commit_create = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($req: ID!, $changes: [ObjectChangeInput!]!) {
                commitObjectChanges(requestId: $req, changes: $changes)
            }"#,
            json!({
                "req": Uuid::new_v4(),
                "changes": [{
                    "objectKind": "resource",
                    "operation": "create",
                    "id": deal_id,
                    "tenantId": tenant_id,
                    "kind": "deal",
                    "name": "runtime-deal",
                    "attributes": { "amount": 250, "stage": "open" }
                }]
            }),
        ))
        .await;
    assert!(commit_create.errors.is_empty(), "{:?}", commit_create.errors);

    // Compatible AppSpec regeneration to schema.version = 2 (optional `priority` added).
    let mut spec_v2 = spec_v1.clone();
    spec_v2["collections"][0]["schema"]["version"] = json!(2);
    spec_v2["collections"][0]["schema"]["json_schema"] = json!({
        "type": "object",
        "required": ["amount"],
        "properties": {
            "amount": { "type": "number", "minimum": 0 },
            "stage": { "type": "string" },
            "priority": { "type": "integer" }
        },
        "additionalProperties": false
    });
    let apply_v2 = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({
                "input": {
                    "requestId": Uuid::new_v4(),
                    "spec": spec_v2,
                    "expectedRevision": 1
                }
            }),
        ))
        .await;
    assert!(apply_v2.errors.is_empty(), "{:?}", apply_v2.errors);
    assert_eq!(
        apply_v2.data.into_json().unwrap()["applyAppSpec"]["revision"],
        2
    );

    // Existing runtime resource can still be updated via updateResource and commitObjectChanges.
    let upd_res = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($id: ID!) {
                updateResource(id: $id, input: { attributes: { amount: 300, stage: "won" } }) {
                    id revision attributes
                }
            }"#,
            json!({ "id": deal_id }),
        ))
        .await;
    assert!(upd_res.errors.is_empty(), "{:?}", upd_res.errors);
    let rev_after_upd = upd_res.data.into_json().unwrap()["updateResource"]["revision"]
        .as_i64()
        .unwrap();

    let commit_upd = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($req: ID!, $changes: [ObjectChangeInput!]!) {
                commitObjectChanges(requestId: $req, changes: $changes)
            }"#,
            json!({
                "req": Uuid::new_v4(),
                "changes": [{
                    "objectKind": "resource",
                    "operation": "update",
                    "id": deal_id,
                    "expectedRevision": rev_after_upd,
                    "attributes": { "amount": 500, "stage": "closed", "priority": 1 }
                }]
            }),
        ))
        .await;
    assert!(commit_upd.errors.is_empty(), "{:?}", commit_upd.errors);
}

#[tokio::test]
#[ignore]
async fn default_member_roles_and_m2_object_type_and_owner_scopes_work_on_all_join_paths() {
    let (pool, cfg, _state, schema) = fixture().await;
    let tenant_id = make_tenant(&pool, "m2-join").await;
    let app_id = Uuid::new_v4();
    let app_key = format!("join-{}", &app_id.to_string()[..8]);
    let spec = sample_spec(app_id, Some(tenant_id), &app_key);

    let apply_resp = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec } }),
        ))
        .await;
    assert!(apply_resp.errors.is_empty(), "{:?}", apply_resp.errors);

    let user1 = make_entity(&pool, None, EntityKind::Human, "u1", None).await;
    let user2 = make_entity(&pool, None, EntityKind::Human, "u2", None).await;
    let user3 = make_entity(
        &pool,
        None,
        EntityKind::Human,
        "u3",
        Some(&format!("u3-{}@example.test", Uuid::new_v4())),
    )
    .await;

    // 1. addTenantMember without role_id -> receives default member role (`ScopeMode::ObjectType` + `ScopeMode::Owner`).
    let add_resp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($tid: ID!, $eid: ID!) {
                addTenantMember(tenantId: $tid, entityId: $eid)
            }"#,
            json!({ "tid": tenant_id, "eid": user1.id }),
        ))
        .await;
    assert!(add_resp.errors.is_empty(), "{:?}", add_resp.errors);

    // 2. acceptTenantInvitation without role_id -> receives default member role.
    tenant_repo::create_invitation(
        &pool,
        tenant_id,
        common::admin_id(),
        CreateTenantInvitation {
            invitee_user_id: Some(user2.id),
            invitee_email: None,
            role_id: None,
            resend: false,
            redirect_url: None,
        },
        cfg.invitation_expiry_secs,
    )
    .await
    .expect("create user2 invitation");

    let accept2 = schema
        .execute(gql(
            user2.id,
            r#"mutation($tid: ID!) { acceptTenantInvitation(tenantId: $tid) }"#,
            json!({ "tid": tenant_id }),
        ))
        .await;
    assert!(accept2.errors.is_empty(), "{:?}", accept2.errors);

    // 3. acceptTenantInvitationToken without role_id -> receives default member role.
    let created3 = tenant_repo::create_invitation(
        &pool,
        tenant_id,
        common::admin_id(),
        CreateTenantInvitation {
            invitee_user_id: Some(user3.id),
            invitee_email: None,
            role_id: None,
            resend: false,
            redirect_url: None,
        },
        cfg.invitation_expiry_secs,
    )
    .await
    .expect("create user3 invitation");
    let token3 = created3.token.expect("invitation token");

    let accept3 = schema
        .execute(gql(
            user3.id,
            r#"mutation($input: InvitationTokenInput!) {
                acceptTenantInvitationToken(input: $input)
            }"#,
            json!({ "input": { "token": token3 } }),
        ))
        .await;
    assert!(accept3.errors.is_empty(), "{:?}", accept3.errors);

    // Each joined member can create their own `deal` (via ScopeMode::ObjectType create)
    // and read their own `deal`, while denied reading another member's `deal` (ScopeMode::Owner).
    let mut created_deals = Vec::new();
    for uid in [user1.id, user2.id, user3.id] {
        let create = schema
            .execute(gql(
                uid,
                r#"mutation($input: CreateResourceInput!) {
                    createResource(input: $input) { id ownerId }
                }"#,
                json!({
                    "input": {
                        "tenantId": tenant_id,
                        "kind": "deal",
                        "name": format!("deal-{uid}"),
                        "attributes": { "amount": 42 }
                    }
                }),
            ))
            .await;
        assert!(create.errors.is_empty(), "uid {uid}: {:?}", create.errors);
        let data = &create.data.into_json().unwrap()["createResource"];
        assert_eq!(data["ownerId"], uid.to_string());
        created_deals.push((uid, data["id"].as_str().unwrap().to_string()));
    }

    let (u1, u1_deal) = &created_deals[0];
    let (_, u2_deal) = &created_deals[1];

    let own_read = schema
        .execute(gql(
            *u1,
            r#"query($id: ID!) { resource(id: $id) { id } }"#,
            json!({ "id": u1_deal }),
        ))
        .await;
    assert!(own_read.errors.is_empty(), "{:?}", own_read.errors);

    let cross_read = schema
        .execute(gql(
            *u1,
            r#"query($id: ID!) { resource(id: $id) { id } }"#,
            json!({ "id": u2_deal }),
        ))
        .await;
    assert_eq!(error_code(&cross_read).as_deref(), Some("FORBIDDEN"));
}

#[tokio::test]
#[ignore]
async fn builder_bearer_and_browser_cookie_and_scoped_token_separation() {
    let (pool, cfg, state, _schema) = fixture().await;
    let app = routes::create_router(state.clone());
    let tenant_id = make_tenant(&pool, "sec").await;

    // 1. Human session JWT via Cookie is rejected on builder GraphQL ops & MCP.
    let human = make_entity(&pool, None, EntityKind::Human, "browser", None).await;
    let secret_pw = "Correct-Horse-Battery-Staple-59!";
    identity_service::create_password(&pool, human.id, secret_pw)
        .await
        .expect("create password");
    let keys_guard = state.keys.read().await;
    let login = identity_service::login_credential_with_tenant(
        &pool,
        &cfg,
        &keys_guard.primary,
        identity_service::CredentialLoginRequest {
            identifier: &human.name,
            secret: secret_pw,
            tenant_id: None,
            tenant_alias: None,
            kind: CredentialKind::Password,
        },
    )
    .await
    .expect("human login");
    drop(keys_guard);

    let cookie_header = format!("atom_token={}", login.token);
    let (gql_status, gql_body) = http_json(
        &app,
        Method::POST,
        "/graphql",
        &[
            ("origin", "http://localhost:8080"),
            ("cookie", &cookie_header),
        ],
        json!({ "query": "{ atomCapabilities { schemaVersion } }" }),
    )
    .await;
    assert_eq!(gql_status, StatusCode::OK);
    assert_eq!(
        gql_body["errors"][0]["extensions"]["code"],
        json!("FORBIDDEN")
    );

    let (mcp_cookie_status, _) = http_json(
        &app,
        Method::POST,
        "/mcp",
        &[
            ("origin", "http://localhost:8080"),
            ("cookie", &cookie_header),
        ],
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .await;
    assert_eq!(mcp_cookie_status, StatusCode::UNAUTHORIZED);

    // 2. Provision builder service entity with appspec.{read,plan,apply} + create on tenant.
    let builder = make_entity(&pool, Some(tenant_id), EntityKind::Service, "builder", None).await;
    let read_id = action_id_by_name(&pool, "appspec.read").await;
    let plan_id = action_id_by_name(&pool, "appspec.plan").await;
    let apply_id = action_id_by_name(&pool, "appspec.apply").await;
    let create_id = action_id_by_name(&pool, "create").await;

    let block = atom::authz::repo::create_permission_block(
        &pool,
        atom::models::policy::CreatePermissionBlock {
            tenant_id: Some(tenant_id),
            scope_mode: "tenant".into(),
            object_kind: None,
            object_type: None,
            object_id: None,
            group_id: None,
            effect: atom::models::enums::Effect::Allow,
            conditions: json!({}),
            action_ids: vec![read_id, plan_id, apply_id, create_id],
        },
    )
    .await
    .expect("create builder block");
    let role = atom::authz::repo::create_role(
        &pool,
        atom::models::role::CreateRole {
            name: format!("m59-builder-role-{}", Uuid::new_v4()),
            tenant_id: Some(tenant_id),
            description: None,
        },
    )
    .await
    .expect("create builder role");
    common::db::query(
        "INSERT INTO role_permission_blocks (role_id, permission_block_id) VALUES ($1, $2)",
        "INSERT INTO role_permission_blocks (role_id, permission_block_id) VALUES ($1, $2)",
    )
    .bind(role.id)
    .bind(block.id)
    .execute(&pool)
    .await
    .expect("link block");
    atom::authz::repo::create_role_assignment(
        &pool,
        atom::models::policy::CreateRoleAssignment {
            tenant_id: Some(tenant_id),
            subject_kind: atom::models::enums::SubjectKind::Entity,
            subject_id: builder.id,
            role_id: role.id,
        },
    )
    .await
    .expect("assign builder role");

    // Mint a runtime-only scoped token (resource:deal create, NO appspec.*).
    let runtime_tok = access_tokens::create_access_token(
        &pool,
        &cfg.signing_keys,
        builder.id,
        CreateAccessToken {
            name: "runtime-only".into(),
            description: None,
            expires_at: None,
            permissions: vec![AccessTokenPermission {
                actions: vec!["create".into()],
                scope_mode: "object_type".into(),
                tenant_id: Some(tenant_id),
                object_kind: Some("resource".into()),
                object_type: Some("resource:deal".into()),
                object_id: None,
                conditions: None,
            }],
        },
        true,
    )
    .await
    .expect("runtime token");

    let app_id = Uuid::new_v4();
    let app_key = format!("mcp-{}", &app_id.to_string()[..8]);
    let spec = sample_spec(app_id, Some(tenant_id), &app_key);

    let runtime_bearer = format!("Bearer {}", runtime_tok.token);
    for (tool, args) in [
        ("get_capabilities", json!({})),
        ("get_appspec", json!({ "tenantId": tenant_id })),
        ("plan_appspec", json!({ "spec": spec })),
        (
            "apply_appspec",
            json!({ "requestId": Uuid::new_v4(), "spec": spec }),
        ),
    ] {
        let (status, body) = http_json(
            &app,
            Method::POST,
            "/mcp",
            &[("authorization", &runtime_bearer)],
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": tool, "arguments": args }
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body["result"]["isError"],
            json!(true),
            "runtime token must fail closed on {tool}: {body}"
        );
    }

    // Mint a builder scoped token (appspec.{read,plan,apply} on tenant scope).
    let builder_tok = access_tokens::create_access_token(
        &pool,
        &cfg.signing_keys,
        builder.id,
        CreateAccessToken {
            name: "builder-only".into(),
            description: None,
            expires_at: None,
            permissions: vec![AccessTokenPermission {
                actions: vec![
                    "appspec.read".into(),
                    "appspec.plan".into(),
                    "appspec.apply".into(),
                ],
                scope_mode: "tenant".into(),
                tenant_id: Some(tenant_id),
                object_kind: None,
                object_type: None,
                object_id: None,
                conditions: None,
            }],
        },
        true,
    )
    .await
    .expect("builder token");
    let builder_bearer = format!("Bearer {}", builder_tok.token);

    // Builder token succeeds on all 4 MCP builder tools.
    for (tool, args) in [
        ("get_capabilities", json!({})),
        ("plan_appspec", json!({ "spec": spec })),
        (
            "apply_appspec",
            json!({ "requestId": Uuid::new_v4(), "spec": spec }),
        ),
        ("get_appspec", json!({ "tenantId": tenant_id })),
    ] {
        let (status, body) = http_json(
            &app,
            Method::POST,
            "/mcp",
            &[("authorization", &builder_bearer)],
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": { "name": tool, "arguments": args }
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body["result"]["isError"],
            json!(false),
            "builder token failed on {tool}: {body}"
        );
    }

    // Builder token fails closed on runtime createResource.
    let (res_status, res_body) = http_json(
        &app,
        Method::POST,
        "/graphql",
        &[("authorization", &builder_bearer)],
        json!({
            "query": r#"mutation($input: CreateResourceInput!) { createResource(input: $input) { id } }"#,
            "variables": {
                "input": {
                    "tenantId": tenant_id,
                    "kind": "deal",
                    "name": "should-fail",
                    "attributes": { "amount": 10 }
                }
            }
        }),
    )
    .await;
    assert_eq!(res_status, StatusCode::OK);
    assert_eq!(res_body["errors"][0]["extensions"]["code"], json!("FORBIDDEN"));
}
