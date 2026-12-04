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

use std::collections::HashSet;

use async_graphql::{Request as GqlRequest, Variables};
use atom::{
    appspec::{
        collect_grants_cache_keys_for_spec, compat,
        model::{
            deterministic_action_id, deterministic_api_endpoint_id, deterministic_object_group_id,
            deterministic_permission_block_id, deterministic_profile_id,
            deterministic_profile_version_id, deterministic_role_assignment_id,
            deterministic_role_id, APPSPEC_SCHEMA_VERSION, KERNEL_VERSION,
        },
    },
    auth::AuthContext,
    authz::repo as authz_repo,
    config::{Config, OidcProviderConfig},
    graphql::build_schema,
    identity::{access_tokens, repo as identity_repo, service as identity_service},
    keys,
    models::{
        capability::{CapabilityApplicabilityInput, CreateCapability},
        entity::CreateEntity,
        enums::{CredentialKind, Effect, EntityKind},
        policy::CreatePermissionBlock,
        role::CreateRole,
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

fn gql_with_cache(
    entity_id: Uuid,
    cache: Option<std::sync::Arc<atom::cache::CacheClient>>,
    query: &str,
    vars: Value,
) -> GqlRequest {
    GqlRequest::new(query)
        .variables(Variables::from_json(vars))
        .data(AuthContext {
            entity_id,
            cache,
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
                "actions": ["read", "write", "delete"],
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

#[test]
fn appspec_v1_validation_blocks_missing_required_oidc_provider_when_other_configured() {
    let mut cfg = Config::for_tests();
    cfg.oidc_providers.push(OidcProviderConfig {
        name: "google".into(),
        issuer: "https://accounts.google.com".into(),
        client_id: "google-id".into(),
        client_secret: "google-secret".into(),
        scopes: vec!["openid".into()],
    });

    let mut spec_val = sample_spec(Uuid::new_v4(), Some(Uuid::new_v4()), "oidc-test");
    spec_val["secrets"] = json!([
        {
            "key": "github",
            "kind": "oidc_provider",
            "env_var": "ATOM_M59_UNSET_OIDC_SECRET_999",
            "required": true
        }
    ]);
    let parsed = compat::parse_spec(&spec_val).expect("parses structurally");
    let items = compat::validate_spec(&parsed, &cfg);
    assert!(
        items.iter().any(|i| {
            i.resource_kind == "secret"
                && i.key == "github"
                && i.path.as_deref() == Some("$.secrets[0]")
        }),
        "expected missing required OIDC provider to block even when another OIDC provider exists: {items:?}"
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
        .any(|item| item["action"] == "blocked_incompatible"
            && item["resourceKind"] == "api_endpoint"));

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
    assert!(cfg_conflict.errors[0]
        .message
        .contains("APPSPEC_INCOMPATIBLE"));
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
    assert!(
        commit_create.errors.is_empty(),
        "{:?}",
        commit_create.errors
    );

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

    // Existing runtime resource can still be updated on its bound v1 version, upgraded to v2,
    // and then updated via commitObjectChanges with v2 fields.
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

    let deal_profile_id = deterministic_profile_id(Some(tenant_id), "deal", "deal");
    let deal_v2_id = deterministic_profile_version_id(deal_profile_id, 2);
    let upgrade_res = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($id: ID!, $ver: ID!) {
                updateResource(id: $id, input: {
                    profileVersionId: $ver,
                    attributes: { amount: 400, stage: "won", priority: 2 }
                }) {
                    id revision profileVersionId attributes
                }
            }"#,
            json!({ "id": deal_id, "ver": deal_v2_id }),
        ))
        .await;
    assert!(upgrade_res.errors.is_empty(), "{:?}", upgrade_res.errors);
    let rev_after_upd = upgrade_res.data.into_json().unwrap()["updateResource"]["revision"]
        .as_i64()
        .unwrap();

    let deal_v2_new_id = Uuid::new_v4();
    let commit_upd = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($req: ID!, $changes: [ObjectChangeInput!]!) {
                commitObjectChanges(requestId: $req, changes: $changes)
            }"#,
            json!({
                "req": Uuid::new_v4(),
                "changes": [
                    {
                        "objectKind": "resource",
                        "operation": "update",
                        "id": deal_id,
                        "expectedRevision": rev_after_upd,
                        "attributes": { "amount": 500, "stage": "closed", "priority": 1 }
                    },
                    {
                        "objectKind": "resource",
                        "operation": "create",
                        "id": deal_v2_new_id,
                        "tenantId": tenant_id,
                        "kind": "deal",
                        "name": "runtime-deal-v2",
                        "attributes": { "amount": 750, "stage": "open", "priority": 3 }
                    }
                ]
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
    assert_eq!(
        res_body["errors"][0]["extensions"]["code"],
        json!("FORBIDDEN")
    );
}

#[tokio::test]
#[ignore]
async fn appspec_managed_actions_and_blocks_resist_authz_bypasses() {
    let (pool, _cfg, _state, schema) = fixture().await;
    let tenant_id = make_tenant(&pool, "authz-guard").await;
    let app_id = Uuid::new_v4();
    let app_key = format!("guard-{}", &app_id.to_string()[..8]);
    let spec = sample_spec(app_id, Some(tenant_id), &app_key);

    let apply_resp = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec } }),
        ))
        .await;
    assert!(apply_resp.errors.is_empty(), "{:?}", apply_resp.errors);

    let appspec_action_name = format!("deal.close.{app_key}");
    let appspec_action_id = deterministic_action_id(&appspec_action_name);
    let appspec_block_id = deterministic_permission_block_id(Some(tenant_id), "deal_owner_rw");
    let appspec_role_id = deterministic_role_id(Some(tenant_id), "member");

    // 1. removeActionApplicability on an appspec-managed applicability row -> CONFLICT.
    let rm_app = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: RemoveActionApplicabilityInput!) {
                removeActionApplicability(input: $input)
            }"#,
            json!({
                "input": {
                    "actionId": appspec_action_id,
                    "objectKind": "resource",
                    "objectType": "resource:deal"
                }
            }),
        ))
        .await;
    assert_eq!(error_code(&rm_app).as_deref(), Some("CONFLICT"));

    // 2. addActionApplicability on an appspec-managed action -> CONFLICT.
    let add_app = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: AddActionApplicabilityInput!) {
                addActionApplicability(input: $input) { id }
            }"#,
            json!({
                "input": {
                    "actionId": appspec_action_id,
                    "objectKind": "resource",
                    "objectType": "resource:invoice"
                }
            }),
        ))
        .await;
    assert_eq!(error_code(&add_app).as_deref(), Some("CONFLICT"));

    let app_count: i64 = common::db::query_scalar(
        "SELECT COUNT(*) FROM action_applicability WHERE action_id = $1",
        "SELECT COUNT(*) FROM action_applicability WHERE action_id = $1",
    )
    .bind(appspec_action_id)
    .fetch_one(&pool)
    .await
    .expect("count action_applicability");
    assert_eq!(app_count, 1);

    // 3. updateAction replacing applicability on an API-managed action that has an
    //    appspec-managed applicability row -> CONFLICT, and deleteAction on an
    //    API-managed action linked to an appspec-managed permission_block -> CONFLICT.
    let custom_action = authz_repo::create_capability(
        &pool,
        CreateCapability {
            name: format!("custom.act.{app_key}"),
            description: Some("API action".into()),
            applicability: Some(vec![CapabilityApplicabilityInput {
                object_kind: "resource".into(),
                object_type: None,
            }]),
        },
    )
    .await
    .expect("create API action");
    authz_repo::add_capability_applicability(
        &pool,
        custom_action.id,
        "resource".into(),
        Some("resource:deal".into()),
    )
    .await
    .expect("add deal applicability");
    common::db::query(
        "UPDATE action_applicability SET managed_by = 'appspec' WHERE action_id = $1 AND object_kind = 'resource' AND object_type = 'resource:deal'",
        "UPDATE action_applicability SET managed_by = 'appspec' WHERE action_id = $1 AND object_kind = 'resource' AND object_type = 'resource:deal'",
    )
    .bind(custom_action.id)
    .execute(&pool)
    .await
    .expect("mark applicability appspec-managed");

    let upd_act = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($id: ID!, $input: UpdateActionInput!) {
                updateAction(id: $id, input: $input) { id }
            }"#,
            json!({
                "id": custom_action.id,
                "input": {
                    "applicability": [{ "objectKind": "entity", "objectType": null }]
                }
            }),
        ))
        .await;
    assert_eq!(error_code(&upd_act).as_deref(), Some("CONFLICT"));

    let appspec_app_still_exists: i64 = common::db::query_scalar(
        "SELECT COUNT(*) FROM action_applicability WHERE action_id = $1 AND managed_by = 'appspec'",
        "SELECT COUNT(*) FROM action_applicability WHERE action_id = $1 AND managed_by = 'appspec'",
    )
    .bind(custom_action.id)
    .fetch_one(&pool)
    .await
    .expect("count appspec applicability");
    assert_eq!(appspec_app_still_exists, 1);

    common::db::query(
        "INSERT INTO permission_block_actions (permission_block_id, action_id) VALUES ($1, $2)",
        "INSERT INTO permission_block_actions (permission_block_id, action_id) VALUES ($1, $2)",
    )
    .bind(appspec_block_id)
    .bind(custom_action.id)
    .execute(&pool)
    .await
    .expect("link custom action to appspec block");

    let del_act = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($id: ID!) { deleteAction(id: $id) }"#,
            json!({ "id": custom_action.id }),
        ))
        .await;
    assert_eq!(error_code(&del_act).as_deref(), Some("CONFLICT"));

    let link_count: i64 = common::db::query_scalar(
        "SELECT COUNT(*) FROM permission_block_actions WHERE permission_block_id = $1 AND action_id = $2",
        "SELECT COUNT(*) FROM permission_block_actions WHERE permission_block_id = $1 AND action_id = $2",
    )
    .bind(appspec_block_id)
    .bind(custom_action.id)
    .fetch_one(&pool)
    .await
    .expect("count block action link");
    assert_eq!(link_count, 1);

    // 4. deleteRole on an appspec-managed role -> CONFLICT.
    let del_appspec_role = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($id: ID!) { deleteRole(id: $id) }"#,
            json!({ "id": appspec_role_id }),
        ))
        .await;
    assert_eq!(error_code(&del_appspec_role).as_deref(), Some("CONFLICT"));

    // 5. Unlinking or purging an API-managed role that links a standalone
    //    appspec-managed permission_block must NEVER garbage-collect the block.
    let read_id = action_id_by_name(&pool, "read").await;
    let standalone_block = authz_repo::create_permission_block(
        &pool,
        CreatePermissionBlock {
            tenant_id: Some(tenant_id),
            scope_mode: "tenant".into(),
            object_kind: None,
            object_type: None,
            object_id: None,
            group_id: None,
            effect: Effect::Allow,
            conditions: json!({}),
            action_ids: vec![read_id],
        },
    )
    .await
    .expect("create standalone block");
    common::db::query(
        "UPDATE permission_blocks SET managed_by = 'appspec' WHERE id = $1",
        "UPDATE permission_blocks SET managed_by = 'appspec' WHERE id = $1",
    )
    .bind(standalone_block.id)
    .execute(&pool)
    .await
    .expect("mark standalone block appspec-managed");

    let api_role_1 = authz_repo::create_role(
        &pool,
        CreateRole {
            name: format!("api-role-1-{}", Uuid::new_v4()),
            tenant_id: Some(tenant_id),
            description: None,
        },
    )
    .await
    .expect("create api_role_1");
    common::db::query(
        "INSERT INTO role_permission_blocks (role_id, permission_block_id) VALUES ($1, $2)",
        "INSERT INTO role_permission_blocks (role_id, permission_block_id) VALUES ($1, $2)",
    )
    .bind(api_role_1.id)
    .bind(standalone_block.id)
    .execute(&pool)
    .await
    .expect("link standalone block to api_role_1");

    authz_repo::remove_role_capability(&pool, api_role_1.id, read_id)
        .await
        .expect("unlink capability from API role");

    let api_role_2 = authz_repo::create_role(
        &pool,
        CreateRole {
            name: format!("api-role-2-{}", Uuid::new_v4()),
            tenant_id: Some(tenant_id),
            description: None,
        },
    )
    .await
    .expect("create api_role_2");
    common::db::query(
        "INSERT INTO role_permission_blocks (role_id, permission_block_id) VALUES ($1, $2)",
        "INSERT INTO role_permission_blocks (role_id, permission_block_id) VALUES ($1, $2)",
    )
    .bind(api_role_2.id)
    .bind(standalone_block.id)
    .execute(&pool)
    .await
    .expect("link standalone block to api_role_2");

    let del_api_role = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($id: ID!) { deleteRole(id: $id) }"#,
            json!({ "id": api_role_2.id }),
        ))
        .await;
    assert!(del_api_role.errors.is_empty(), "{:?}", del_api_role.errors);

    let purge_api_role = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($id: ID!) { purgeRole(id: $id) }"#,
            json!({ "id": api_role_2.id }),
        ))
        .await;
    assert!(
        purge_api_role.errors.is_empty(),
        "{:?}",
        purge_api_role.errors
    );

    let block_still_exists: i64 = common::db::query_scalar(
        "SELECT COUNT(*) FROM permission_blocks WHERE id = $1",
        "SELECT COUNT(*) FROM permission_blocks WHERE id = $1",
    )
    .bind(standalone_block.id)
    .fetch_one(&pool)
    .await
    .expect("count standalone block");
    assert_eq!(block_still_exists, 1);
}

#[tokio::test]
#[ignore]
async fn appspec_object_groups_allow_runtime_membership_but_block_metadata_mutations() {
    let (pool, _cfg, _state, schema) = fixture().await;
    let tenant_id = make_tenant(&pool, "group-mem").await;
    let app_id = Uuid::new_v4();
    let app_key = format!("grp-{}", &app_id.to_string()[..8]);
    let spec = sample_spec(app_id, Some(tenant_id), &app_key);

    let apply_resp = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec } }),
        ))
        .await;
    assert!(apply_resp.errors.is_empty(), "{:?}", apply_resp.errors);

    let appspec_group_id = deterministic_object_group_id(Some(tenant_id), "sales");
    let create_res = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreateResourceInput!) {
                createResource(input: $input) { id }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "kind": "deal",
                    "name": "runtime-deal-for-group",
                    "attributes": { "amount": 50 }
                }
            }),
        ))
        .await;
    assert!(create_res.errors.is_empty(), "{:?}", create_res.errors);
    let res_id: Uuid = create_res.data.into_json().unwrap()["createResource"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let entity = make_entity(&pool, Some(tenant_id), EntityKind::Service, "grp-ent", None).await;

    // 1. Add and remove runtime resource membership on appspec-managed object_group.
    let add_res = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($rid: ID!, $gid: ID!) {
                addResourceToObjectGroup(resourceId: $rid, objectGroupId: $gid) { id }
            }"#,
            json!({ "rid": res_id, "gid": appspec_group_id }),
        ))
        .await;
    assert!(add_res.errors.is_empty(), "{:?}", add_res.errors);

    let res_mem_count: i64 = common::db::query_scalar(
        "SELECT COUNT(*) FROM object_group_resources WHERE group_id = $1 AND resource_id = $2",
        "SELECT COUNT(*) FROM object_group_resources WHERE group_id = $1 AND resource_id = $2",
    )
    .bind(appspec_group_id)
    .bind(res_id)
    .fetch_one(&pool)
    .await
    .expect("count resource memberships");
    assert_eq!(res_mem_count, 1);

    let rm_res = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($rid: ID!, $gid: ID!) {
                removeResourceFromObjectGroup(resourceId: $rid, objectGroupId: $gid) { id }
            }"#,
            json!({ "rid": res_id, "gid": appspec_group_id }),
        ))
        .await;
    assert!(rm_res.errors.is_empty(), "{:?}", rm_res.errors);

    // 2. Add and remove runtime entity membership on appspec-managed object_group.
    let add_ent = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($eid: ID!, $gid: ID!) {
                addEntityToObjectGroup(entityId: $eid, objectGroupId: $gid) { id }
            }"#,
            json!({ "eid": entity.id, "gid": appspec_group_id }),
        ))
        .await;
    assert!(add_ent.errors.is_empty(), "{:?}", add_ent.errors);

    let ent_mem_count: i64 = common::db::query_scalar(
        "SELECT COUNT(*) FROM object_group_entities WHERE group_id = $1 AND entity_id = $2",
        "SELECT COUNT(*) FROM object_group_entities WHERE group_id = $1 AND entity_id = $2",
    )
    .bind(appspec_group_id)
    .bind(entity.id)
    .fetch_one(&pool)
    .await
    .expect("count entity memberships");
    assert_eq!(ent_mem_count, 1);

    let rm_ent = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($eid: ID!, $gid: ID!) {
                removeEntityFromObjectGroup(entityId: $eid, objectGroupId: $gid) { id }
            }"#,
            json!({ "eid": entity.id, "gid": appspec_group_id }),
        ))
        .await;
    assert!(rm_ent.errors.is_empty(), "{:?}", rm_ent.errors);

    // 3. Metadata / delete mutations on appspec-managed object_group remain blocked.
    let upd_grp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($id: ID!) {
                updateGroup(id: $id, input: { description: "Hacked" }) { id }
            }"#,
            json!({ "id": appspec_group_id }),
        ))
        .await;
    assert_eq!(error_code(&upd_grp).as_deref(), Some("CONFLICT"));

    let del_grp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($id: ID!) { deleteGroup(id: $id) }"#,
            json!({ "id": appspec_group_id }),
        ))
        .await;
    assert_eq!(error_code(&del_grp).as_deref(), Some("CONFLICT"));

    // 4. Config-managed object_group still blocks runtime membership mutations.
    let cfg_grp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreateGroupInput!) {
                createGroup(input: $input) { id }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "groupType": "object",
                    "name": format!("cfg-grp-{}", Uuid::new_v4())
                }
            }),
        ))
        .await;
    assert!(cfg_grp.errors.is_empty(), "{:?}", cfg_grp.errors);
    let cfg_grp_id: Uuid = cfg_grp.data.into_json().unwrap()["createGroup"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    common::db::query(
        "UPDATE object_groups SET managed_by = 'config' WHERE id = $1",
        "UPDATE object_groups SET managed_by = 'config' WHERE id = $1",
    )
    .bind(cfg_grp_id)
    .execute(&pool)
    .await
    .expect("mark group config-managed");

    let cfg_add_res = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($rid: ID!, $gid: ID!) {
                addResourceToObjectGroup(resourceId: $rid, objectGroupId: $gid) { id }
            }"#,
            json!({ "rid": res_id, "gid": cfg_grp_id }),
        ))
        .await;
    assert_eq!(error_code(&cfg_add_res).as_deref(), Some("CONFLICT"));

    let cfg_add_ent = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($eid: ID!, $gid: ID!) {
                addEntityToObjectGroup(entityId: $eid, objectGroupId: $gid) { id }
            }"#,
            json!({ "eid": entity.id, "gid": cfg_grp_id }),
        ))
        .await;
    assert_eq!(error_code(&cfg_add_ent).as_deref(), Some("CONFLICT"));
}

#[tokio::test]
#[ignore]
async fn appspec_planner_handles_invalid_updates_and_role_default_removal() {
    let (pool, _cfg, _state, schema) = fixture().await;
    let tenant_id = make_tenant(&pool, "plan-bugs").await;
    let app_id = Uuid::new_v4();
    let app_key = format!("pbg-{}", &app_id.to_string()[..8]);
    let spec_v1 = sample_spec(app_id, Some(tenant_id), &app_key);

    let apply_resp = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_v1 } }),
        ))
        .await;
    assert!(apply_resp.errors.is_empty(), "{:?}", apply_resp.errors);

    // 1. Invalid updates on an existing api_endpoint and action with allowDestructive=true
    //    must report BlockedIncompatible without staging spurious Remove diffs.
    let mut invalid_upd = spec_v1.clone();
    invalid_upd["api_endpoints"][0]["method"] = json!("TRACE");
    invalid_upd["actions"][0]["applicability"] =
        json!([{ "object_kind": "resource", "object_type": "invalid:deal" }]);

    let invalid_plan_resp = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({
                "input": {
                    "spec": invalid_upd,
                    "expectedRevision": 1,
                    "allowDestructive": true
                }
            }),
        ))
        .await;
    assert!(
        invalid_plan_resp.errors.is_empty(),
        "{:?}",
        invalid_plan_resp.errors
    );
    let invalid_plan = &invalid_plan_resp.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(invalid_plan["compatible"], false);
    assert_eq!(invalid_plan["removes"], 0);
    let invalid_items = invalid_plan["items"].as_array().unwrap();
    assert!(
        !invalid_items.iter().any(|i| i["action"] == "remove"),
        "expected no spurious removals for invalid updated items: {invalid_items:?}"
    );
    assert!(invalid_items
        .iter()
        .any(|i| i["action"] == "blocked_incompatible" && i["resourceKind"] == "api_endpoint"));
    assert!(invalid_items
        .iter()
        .any(|i| i["action"] == "blocked_incompatible" && i["resourceKind"] == "action"));

    // 2. Simultaneously removing a role and its default_member_role with allowDestructive=false
    //    must report "removal requires allowDestructive: true" for BOTH (not "live assignments exist").
    let mut remove_role_spec = spec_v1.clone();
    remove_role_spec["auth"]["default_member_roles"] = json!([]);
    remove_role_spec["roles"] = json!([]);

    let rm_blocked_resp = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({
                "input": {
                    "spec": remove_role_spec,
                    "expectedRevision": 1,
                    "allowDestructive": false
                }
            }),
        ))
        .await;
    assert!(
        rm_blocked_resp.errors.is_empty(),
        "{:?}",
        rm_blocked_resp.errors
    );
    let rm_blocked = &rm_blocked_resp.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(rm_blocked["compatible"], false);
    let role_item = rm_blocked["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["resourceKind"] == "role" && i["action"] == "blocked_incompatible")
        .expect("blocked role item");
    assert_eq!(
        role_item["reason"],
        json!("removal requires allowDestructive: true")
    );
    let default_role_item = rm_blocked["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| {
            i["resourceKind"] == "default_member_role" && i["action"] == "blocked_incompatible"
        })
        .expect("blocked default_member_role item");
    assert_eq!(
        default_role_item["reason"],
        json!("removal requires allowDestructive: true")
    );

    // 3. With allowDestructive=true, both remove cleanly.
    let rm_ok_resp = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({
                "input": {
                    "spec": remove_role_spec,
                    "expectedRevision": 1,
                    "allowDestructive": true
                }
            }),
        ))
        .await;
    assert!(rm_ok_resp.errors.is_empty(), "{:?}", rm_ok_resp.errors);
    let rm_ok = &rm_ok_resp.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(rm_ok["compatible"], true);
    assert_eq!(rm_ok["removes"], 2);
}

#[tokio::test]
#[ignore]
async fn service_context_custom_endpoint_validates_service_entity_tenant_and_liveness() {
    let (pool, _cfg, _state, schema) = fixture().await;
    let tenant_a = make_tenant(&pool, "svc-a").await;
    let tenant_b = make_tenant(&pool, "svc-b").await;

    let svc_a = make_entity(&pool, Some(tenant_a), EntityKind::Service, "svc-a", None).await;
    let svc_b = make_entity(&pool, Some(tenant_b), EntityKind::Service, "svc-b", None).await;
    let svc_deleted =
        make_entity(&pool, Some(tenant_a), EntityKind::Service, "svc-del", None).await;
    let del_ent = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($id: ID!) { deleteEntity(id: $id) }"#,
            json!({ "id": svc_deleted.id }),
        ))
        .await;
    assert!(del_ent.errors.is_empty(), "{:?}", del_ent.errors);

    let app_id = Uuid::new_v4();
    let app_key = format!("svc-{}", &app_id.to_string()[..8]);

    let make_ep_spec = |sid: Uuid| {
        let mut spec = sample_spec(app_id, Some(tenant_a), &app_key);
        spec["api_endpoints"] = json!([
            {
                "key": "svc_deals",
                "name": "Service Deals",
                "method": "GET",
                "path": format!("/api/custom/{app_key}/svc-deals"),
                "operation_kind": "query",
                "graphql": "query { resources(kind: \"deal\") { total } }",
                "auth_mode": "service_context",
                "service_entity_id": sid,
                "status": "active"
            }
        ]);
        spec
    };

    for (label, bad_sid) in [
        ("atom-admin", common::admin_id()),
        ("cross-tenant", svc_b.id),
        ("deleted", svc_deleted.id),
        ("unknown", Uuid::new_v4()),
    ] {
        let bad_spec = make_ep_spec(bad_sid);
        let plan_resp = schema
            .execute(gql(
                common::admin_id(),
                PLAN_MUT,
                json!({ "input": { "spec": bad_spec } }),
            ))
            .await;
        assert!(
            plan_resp.errors.is_empty(),
            "{label}: {:?}",
            plan_resp.errors
        );
        let plan = &plan_resp.data.into_json().unwrap()["planAppSpec"];
        assert_eq!(plan["compatible"], false, "{label} should be incompatible");
        assert!(
            plan["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["action"] == "blocked_incompatible"
                    && i["resourceKind"] == "api_endpoint"),
            "{label} missing blocked api_endpoint item: {plan}"
        );

        let apply_resp = schema
            .execute(gql(
                common::admin_id(),
                APPLY_MUT,
                json!({ "input": { "requestId": Uuid::new_v4(), "spec": bad_spec } }),
            ))
            .await;
        assert_eq!(
            error_code(&apply_resp).as_deref(),
            Some("CONFLICT"),
            "{label} apply should fail with CONFLICT"
        );
    }

    // Active service entity in the same tenant succeeds.
    let valid_spec = make_ep_spec(svc_a.id);
    let ok_plan = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": valid_spec } }),
        ))
        .await;
    assert!(ok_plan.errors.is_empty(), "{:?}", ok_plan.errors);
    assert_eq!(
        ok_plan.data.into_json().unwrap()["planAppSpec"]["compatible"],
        true
    );

    let ok_apply = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": valid_spec } }),
        ))
        .await;
    assert!(ok_apply.errors.is_empty(), "{:?}", ok_apply.errors);
}

#[tokio::test]
#[ignore]
async fn cross_tenant_explicit_id_and_object_scope_collisions_are_blocked() {
    let (pool, _cfg, _state, schema) = fixture().await;
    let tenant_a = make_tenant(&pool, "iso-a").await;
    let tenant_b = make_tenant(&pool, "iso-b").await;
    let svc_a = make_entity(&pool, Some(tenant_a), EntityKind::Service, "ent-a", None).await;
    let svc_b = make_entity(&pool, Some(tenant_b), EntityKind::Service, "ent-b", None).await;

    let app_a = Uuid::new_v4();
    let key_a = format!("isoa-{}", &app_a.to_string()[..8]);
    let block_a_id = Uuid::new_v4();
    let role_a_id = Uuid::new_v4();
    let ra_a_id = Uuid::new_v4();

    let mut spec_a = sample_spec(app_a, Some(tenant_a), &key_a);
    spec_a["permission_blocks"][0]["id"] = json!(block_a_id);
    spec_a["roles"][0]["id"] = json!(role_a_id);
    spec_a["role_assignments"] = json!([
        {
            "id": ra_a_id,
            "key": "svc_a_member",
            "subject_kind": "entity",
            "subject_id": svc_a.id,
            "role": "member"
        }
    ]);

    let apply_a = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_a } }),
        ))
        .await;
    assert!(apply_a.errors.is_empty(), "{:?}", apply_a.errors);

    // Create a live resource in Tenant A to test scope.mode = "object" cross-tenant probe.
    let create_res_a = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreateResourceInput!) { createResource(input: $input) { id } }"#,
            json!({
                "input": {
                    "tenantId": tenant_a,
                    "kind": "deal",
                    "name": "tenant-a-deal",
                    "attributes": { "amount": 100 }
                }
            }),
        ))
        .await;
    assert!(create_res_a.errors.is_empty(), "{:?}", create_res_a.errors);
    let res_a_id: Uuid = create_res_a.data.into_json().unwrap()["createResource"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // 1. Cross-tenant explicit permission_block.id + object scope collision.
    let app_b = Uuid::new_v4();
    let key_b = format!("isob-{}", &app_b.to_string()[..8]);
    let mut spec_b_block = sample_spec(app_b, Some(tenant_b), &key_b);
    spec_b_block["permission_blocks"][0]["id"] = json!(block_a_id);
    spec_b_block["permission_blocks"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "key": "cross_tenant_obj",
            "scope": {
                "mode": "object",
                "object_id": res_a_id
            },
            "actions": ["read"],
            "effect": "allow"
        }));

    let plan_b_block = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": spec_b_block } }),
        ))
        .await;
    assert!(plan_b_block.errors.is_empty(), "{:?}", plan_b_block.errors);
    let plan_b_block_data = &plan_b_block.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(plan_b_block_data["compatible"], false);
    let items_b_block = plan_b_block_data["items"].as_array().unwrap();
    assert!(
        items_b_block
            .iter()
            .any(|i| i["action"] == "blocked_incompatible"
                && i["resourceKind"] == "permission_block"
                && i["reason"] == "cross-tenant permission_block ID collision"),
        "expected cross-tenant permission_block ID collision: {items_b_block:?}"
    );
    assert!(
        items_b_block
            .iter()
            .any(|i| i["action"] == "blocked_incompatible"
                && i["resourceKind"] == "permission_block"
                && i["reason"] == "cross-tenant object scope is forbidden"),
        "expected cross-tenant object scope rejection: {items_b_block:?}"
    );

    let apply_b_block = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_b_block } }),
        ))
        .await;
    assert_eq!(error_code(&apply_b_block).as_deref(), Some("CONFLICT"));

    // 2. Cross-tenant explicit role_assignment.id collision (with valid Tenant B role).
    let mut spec_b_ra = sample_spec(app_b, Some(tenant_b), &key_b);
    spec_b_ra["role_assignments"] = json!([
        {
            "id": ra_a_id,
            "key": "hijack_ra",
            "subject_kind": "entity",
            "subject_id": svc_b.id,
            "role": "member"
        }
    ]);

    let plan_b_ra = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": spec_b_ra } }),
        ))
        .await;
    assert!(plan_b_ra.errors.is_empty(), "{:?}", plan_b_ra.errors);
    let plan_b_ra_data = &plan_b_ra.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(plan_b_ra_data["compatible"], false);
    let items_b_ra = plan_b_ra_data["items"].as_array().unwrap();
    assert!(
        items_b_ra
            .iter()
            .any(|i| i["action"] == "blocked_incompatible"
                && i["resourceKind"] == "role_assignment"
                && i["reason"] == "cross-tenant role_assignment ID collision"),
        "expected cross-tenant role_assignment ID collision: {items_b_ra:?}"
    );

    let apply_b_ra = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_b_ra } }),
        ))
        .await;
    assert_eq!(error_code(&apply_b_ra).as_deref(), Some("CONFLICT"));

    // Verify Tenant A's rows remain owned by Tenant A.
    let block_owner: Option<Uuid> = common::db::query_scalar(
        "SELECT tenant_id FROM permission_blocks WHERE id = $1",
        "SELECT tenant_id FROM permission_blocks WHERE id = $1",
    )
    .bind(block_a_id)
    .fetch_one(&pool)
    .await
    .expect("block owner");
    assert_eq!(block_owner, Some(tenant_a));

    let ra_owner: Option<Uuid> = common::db::query_scalar(
        "SELECT tenant_id FROM role_assignments WHERE id = $1",
        "SELECT tenant_id FROM role_assignments WHERE id = $1",
    )
    .bind(ra_a_id)
    .fetch_one(&pool)
    .await
    .expect("ra owner");
    assert_eq!(ra_owner, Some(tenant_a));

    // 3. permission_blocks[].id colliding with a role UUID in protected_object_ids is blocked.
    let mut role_id_collision_spec = sample_spec(app_b, Some(tenant_b), &key_b);
    role_id_collision_spec["permission_blocks"][0]["id"] = json!(role_a_id);
    let collision_plan = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": role_id_collision_spec } }),
        ))
        .await;
    assert!(
        collision_plan.errors.is_empty(),
        "{:?}",
        collision_plan.errors
    );
    let collision_data = &collision_plan.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(collision_data["compatible"], false);
    assert!(
        collision_data["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["action"] == "blocked_incompatible"
                && i["resourceKind"] == "permission_block"
                && i["targetId"] == role_a_id.to_string()),
        "expected role UUID collision on permission_block: {collision_data}"
    );
}

#[tokio::test]
#[ignore]
async fn cross_tenant_actions_cannot_be_overwritten_adopted_or_deleted() {
    let (pool, _cfg, _state, schema) = fixture().await;
    let tenant_a = make_tenant(&pool, "act-a").await;
    let tenant_b = make_tenant(&pool, "act-b").await;
    let shared_action_name = format!("deal.export.{}", &Uuid::new_v4().to_string()[..8]);

    let app_a = Uuid::new_v4();
    let key_a = format!("acta-{}", &app_a.to_string()[..8]);
    let mut spec_a = sample_spec(app_a, Some(tenant_a), &key_a);
    spec_a["actions"] = json!([
        {
            "name": shared_action_name,
            "description": "Tenant A action",
            "applicability": [
                { "object_kind": "resource", "object_type": "resource:deal" }
            ]
        }
    ]);

    let apply_a = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_a } }),
        ))
        .await;
    assert!(apply_a.errors.is_empty(), "{:?}", apply_a.errors);

    // Tenant B declaring the same action name is blocked and cannot overwrite or adopt it.
    let app_b = Uuid::new_v4();
    let key_b = format!("actb-{}", &app_b.to_string()[..8]);
    let mut spec_b = sample_spec(app_b, Some(tenant_b), &key_b);
    spec_b["actions"] = json!([
        {
            "name": shared_action_name,
            "description": "Hijacked by Tenant B",
            "applicability": [
                { "object_kind": "entity" }
            ]
        }
    ]);

    let plan_b = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": spec_b } }),
        ))
        .await;
    assert!(plan_b.errors.is_empty(), "{:?}", plan_b.errors);
    let plan_b_data = &plan_b.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(plan_b_data["compatible"], false);
    assert!(plan_b_data["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["action"] == "blocked_incompatible"
            && i["resourceKind"] == "action"
            && i["key"] == shared_action_name));

    let apply_b = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_b } }),
        ))
        .await;
    assert_eq!(error_code(&apply_b).as_deref(), Some("CONFLICT"));

    let desc_in_db: Option<String> = common::db::query_scalar(
        "SELECT description FROM actions WHERE name = $1",
        "SELECT description FROM actions WHERE name = $1",
    )
    .bind(&shared_action_name)
    .fetch_one(&pool)
    .await
    .expect("action description");
    assert_eq!(desc_in_db.as_deref(), Some("Tenant A action"));

    // Tenant B references the global action via an action_assignment_rule; Tenant A
    // cannot delete the action even with allowDestructive = true while that rule exists.
    let mut spec_b_rule = sample_spec(app_b, Some(tenant_b), &key_b);
    spec_b_rule["actions"] = json!([]);
    spec_b_rule["action_assignment_rules"] = json!([
        {
            "key": "allow_export_service",
            "entity_kind": "service",
            "action_name": shared_action_name,
            "object_kind": "resource",
            "object_type": "resource:deal",
            "decision": "allow",
            "is_absolute": false
        }
    ]);
    let apply_b_rule = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_b_rule } }),
        ))
        .await;
    assert!(apply_b_rule.errors.is_empty(), "{:?}", apply_b_rule.errors);

    let mut spec_a_remove = spec_a.clone();
    spec_a_remove["actions"] = json!([]);
    let plan_rm_a = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({
                "input": {
                    "spec": spec_a_remove,
                    "expectedRevision": 1,
                    "allowDestructive": true
                }
            }),
        ))
        .await;
    assert!(plan_rm_a.errors.is_empty(), "{:?}", plan_rm_a.errors);
    let plan_rm_a_data = &plan_rm_a.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(plan_rm_a_data["compatible"], false);
    assert!(plan_rm_a_data["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["action"] == "blocked_incompatible"
            && i["resourceKind"] == "action"
            && i["key"] == shared_action_name));
}

#[tokio::test]
#[ignore]
async fn destructive_replacement_of_enforced_collection_profile_key_succeeds_when_empty() {
    let (pool, _cfg, _state, schema) = fixture().await;
    let tenant_id = make_tenant(&pool, "enf-repl").await;
    let app_id = Uuid::new_v4();
    let app_key = format!("enf-{}", &app_id.to_string()[..8]);

    let mut spec_v1 = sample_spec(app_id, Some(tenant_id), &app_key);
    spec_v1["collections"][0]["profile_key"] = json!("deal_v1");

    let apply_v1 = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_v1 } }),
        ))
        .await;
    assert!(apply_v1.errors.is_empty(), "{:?}", apply_v1.errors);

    let deal_v1_id = deterministic_profile_id(Some(tenant_id), "deal", "deal_v1");
    let deal_v2_id = deterministic_profile_id(Some(tenant_id), "deal", "deal_v2");

    // Replace profile_key "deal_v1" -> "deal_v2" (both enforced: true, status: "active") with 0 live resources.
    let mut spec_v2 = spec_v1.clone();
    spec_v2["collections"][0]["profile_key"] = json!("deal_v2");

    // 1. Without allowDestructive: blocked cleanly.
    let plan_no_flag = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({
                "input": {
                    "spec": spec_v2,
                    "expectedRevision": 1,
                    "allowDestructive": false
                }
            }),
        ))
        .await;
    assert!(plan_no_flag.errors.is_empty(), "{:?}", plan_no_flag.errors);
    assert_eq!(
        plan_no_flag.data.into_json().unwrap()["planAppSpec"]["compatible"],
        false
    );

    // 2. With allowDestructive: true -> plan succeeds with Remove + Create (not CONFLICT: already exists).
    let plan_ok = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({
                "input": {
                    "spec": spec_v2,
                    "expectedRevision": 1,
                    "allowDestructive": true
                }
            }),
        ))
        .await;
    assert!(plan_ok.errors.is_empty(), "{:?}", plan_ok.errors);
    let plan_ok_data = &plan_ok.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(plan_ok_data["compatible"], true, "{plan_ok_data}");
    assert_eq!(plan_ok_data["removes"], 1, "{plan_ok_data}");
    assert!(plan_ok_data["creates"].as_u64().unwrap() >= 2);
    assert!(plan_ok_data["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["action"] == "remove"
            && i["resourceKind"] == "collection"
            && i["targetId"] == deal_v1_id.to_string()));

    // 3. Apply succeeds, old deal_v1 removed, deal_v2 active + enforced.
    let apply_v2 = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({
                "input": {
                    "requestId": Uuid::new_v4(),
                    "spec": spec_v2,
                    "expectedRevision": 1,
                    "allowDestructive": true
                }
            }),
        ))
        .await;
    assert!(apply_v2.errors.is_empty(), "{:?}", apply_v2.errors);
    assert_eq!(
        apply_v2.data.into_json().unwrap()["applyAppSpec"]["revision"],
        2
    );

    let old_count: i64 = common::db::query_scalar(
        "SELECT COUNT(*) FROM profiles WHERE id = $1",
        "SELECT COUNT(*) FROM profiles WHERE id = $1",
    )
    .bind(deal_v1_id)
    .fetch_one(&pool)
    .await
    .expect("count deal_v1");
    assert_eq!(old_count, 0);

    let new_enforced: bool = common::db::query_scalar(
        "SELECT enforced FROM profiles WHERE id = $1 AND status = 'active'",
        "SELECT enforced FROM profiles WHERE id = $1 AND status = 'active'",
    )
    .bind(deal_v2_id)
    .fetch_one(&pool)
    .await
    .expect("deal_v2 enforced");
    assert!(new_enforced);

    // 4. With a live resource present, replacing deal_v2 -> deal_v3 with allowDestructive: true
    //    returns a clean plan with blocked_incompatible (never a DB CONFLICT crash).
    let create_deal = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreateResourceInput!) { createResource(input: $input) { id } }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "kind": "deal",
                    "name": "blocking-deal",
                    "attributes": { "amount": 99 }
                }
            }),
        ))
        .await;
    assert!(create_deal.errors.is_empty(), "{:?}", create_deal.errors);

    let mut spec_v3 = spec_v2.clone();
    spec_v3["collections"][0]["profile_key"] = json!("deal_v3");
    let plan_blocked_live = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({
                "input": {
                    "spec": spec_v3,
                    "expectedRevision": 2,
                    "allowDestructive": true
                }
            }),
        ))
        .await;
    assert!(
        plan_blocked_live.errors.is_empty(),
        "{:?}",
        plan_blocked_live.errors
    );
    let plan_blocked_data = &plan_blocked_live.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(plan_blocked_data["compatible"], false);
    assert!(plan_blocked_data["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["action"] == "blocked_incompatible"
            && i["resourceKind"] == "collection"
            && i["affectedCount"] == 1));
}

#[tokio::test]
#[ignore]
async fn acyclic_object_groups_parent_child_swap_succeeds_in_both_orders() {
    let (pool, _cfg, _state, schema) = fixture().await;
    let tenant_id = make_tenant(&pool, "grp-swap").await;
    let app_id = Uuid::new_v4();
    let app_key = format!("swap-{}", &app_id.to_string()[..8]);

    let mut spec_1 = sample_spec(app_id, Some(tenant_id), &app_key);
    spec_1["object_groups"] = json!([
        { "key": "sales", "name": format!("sales-{app_key}") },
        { "key": "west", "name": format!("west-{app_key}"), "parent_key": "sales" }
    ]);

    let apply_1 = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_1 } }),
        ))
        .await;
    assert!(apply_1.errors.is_empty(), "{:?}", apply_1.errors);

    let sales_id = deterministic_object_group_id(Some(tenant_id), "sales");
    let west_id = deterministic_object_group_id(Some(tenant_id), "west");

    // Swap 1 (array order: old root `sales` before old child `west`): sales -> west, west -> None.
    let mut spec_2 = spec_1.clone();
    spec_2["object_groups"] = json!([
        { "key": "sales", "name": format!("sales-{app_key}"), "parent_key": "west" },
        { "key": "west", "name": format!("west-{app_key}") }
    ]);

    let plan_2 = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": spec_2, "expectedRevision": 1 } }),
        ))
        .await;
    assert!(plan_2.errors.is_empty(), "{:?}", plan_2.errors);
    let plan_2_data = &plan_2.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(plan_2_data["compatible"], true, "{plan_2_data}");
    assert_eq!(plan_2_data["blocked"], 0, "{plan_2_data}");

    let apply_2 = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_2, "expectedRevision": 1 } }),
        ))
        .await;
    assert!(apply_2.errors.is_empty(), "{:?}", apply_2.errors);

    let sales_parent: Option<Uuid> = common::db::query_scalar(
        "SELECT parent_id FROM object_group_hierarchy WHERE child_id = $1",
        "SELECT parent_id FROM object_group_hierarchy WHERE child_id = $1",
    )
    .bind(sales_id)
    .fetch_optional(&pool)
    .await
    .expect("sales parent");
    assert_eq!(sales_parent, Some(west_id));

    let west_parent: Option<Uuid> = common::db::query_scalar(
        "SELECT parent_id FROM object_group_hierarchy WHERE child_id = $1",
        "SELECT parent_id FROM object_group_hierarchy WHERE child_id = $1",
    )
    .bind(west_id)
    .fetch_optional(&pool)
    .await
    .expect("west parent");
    assert_eq!(west_parent, None);

    // Swap 2 (reverse array order: `west` before `sales`): west -> sales, sales -> None.
    let mut spec_3 = spec_1.clone();
    spec_3["object_groups"] = json!([
        { "key": "west", "name": format!("west-{app_key}"), "parent_key": "sales" },
        { "key": "sales", "name": format!("sales-{app_key}") }
    ]);

    let plan_3 = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": spec_3, "expectedRevision": 2 } }),
        ))
        .await;
    assert!(plan_3.errors.is_empty(), "{:?}", plan_3.errors);
    assert_eq!(
        plan_3.data.into_json().unwrap()["planAppSpec"]["compatible"],
        true
    );

    let apply_3 = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_3, "expectedRevision": 2 } }),
        ))
        .await;
    assert!(apply_3.errors.is_empty(), "{:?}", apply_3.errors);

    let west_parent_after: Option<Uuid> = common::db::query_scalar(
        "SELECT parent_id FROM object_group_hierarchy WHERE child_id = $1",
        "SELECT parent_id FROM object_group_hierarchy WHERE child_id = $1",
    )
    .bind(west_id)
    .fetch_optional(&pool)
    .await
    .expect("west parent after");
    assert_eq!(west_parent_after, Some(sales_id));

    let sales_parent_after: Option<Uuid> = common::db::query_scalar(
        "SELECT parent_id FROM object_group_hierarchy WHERE child_id = $1",
        "SELECT parent_id FROM object_group_hierarchy WHERE child_id = $1",
    )
    .bind(sales_id)
    .fetch_optional(&pool)
    .await
    .expect("sales parent after");
    assert_eq!(sales_parent_after, None);
}

#[tokio::test]
#[ignore]
async fn appspec_permission_block_update_revalidates_direct_policy_and_external_role_guardrails() {
    let (pool, _cfg, _state, schema) = fixture().await;
    let tenant_id = make_tenant(&pool, "pb-guard").await;
    let app_id = Uuid::new_v4();
    let app_key = format!("pbg-{}", &app_id.to_string()[..8]);

    let dev_direct = make_entity(
        &pool,
        Some(tenant_id),
        EntityKind::Device,
        "dev-direct",
        None,
    )
    .await;
    let dev_nested = make_entity(
        &pool,
        Some(tenant_id),
        EntityKind::Device,
        "dev-nested",
        None,
    )
    .await;
    let human_ent = make_entity(&pool, Some(tenant_id), EntityKind::Human, "human-ent", None).await;

    let mut spec_v1 = sample_spec(app_id, Some(tenant_id), &app_key);
    spec_v1["permission_blocks"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "key": "deal_read_block",
            "scope": {
                "mode": "object_type",
                "object_kind": "resource",
                "object_type": "resource:deal"
            },
            "actions": ["read"],
            "effect": "allow"
        }));
    spec_v1["roles"].as_array_mut().unwrap().extend([
        json!({
            "key": "device_role",
            "name": format!("device-role-{app_key}"),
            "permission_blocks": ["deal_read_block"]
        }),
        json!({
            "key": "human_role",
            "name": format!("human-role-{app_key}"),
            "permission_blocks": []
        }),
    ]);
    spec_v1["role_assignments"] = json!([
        {
            "key": "dev_role_assign",
            "subject_kind": "entity",
            "subject_id": dev_direct.id,
            "role": "device_role"
        },
        {
            "key": "human_role_assign",
            "subject_kind": "entity",
            "subject_id": human_ent.id,
            "role": "human_role"
        }
    ]);

    let apply_v1 = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_v1 } }),
        ))
        .await;
    assert!(apply_v1.errors.is_empty(), "{:?}", apply_v1.errors);

    let block_id = deterministic_permission_block_id(Some(tenant_id), "deal_read_block");
    let read_id = action_id_by_name(&pool, "read").await;

    // 1. Attach an API direct_policy for dev_direct on the appspec-managed block.
    let dp_resp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreateDirectPolicyInput!) {
                createDirectPolicy(input: $input) { id }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "subjectKind": "entity",
                    "subjectId": dev_direct.id,
                    "permissionBlockId": block_id
                }
            }),
        ))
        .await;
    assert!(dp_resp.errors.is_empty(), "{:?}", dp_resp.errors);
    let dp_id: Uuid = dp_resp.data.into_json().unwrap()["createDirectPolicy"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // 2. Attach an API role + nested principal_group (parent_grp -> child_grp -> dev_nested)
    //    pointing to the same appspec-managed block.
    let parent_grp_resp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreateGroupInput!) { createGroup(input: $input) { id } }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "groupType": "principal",
                    "name": format!("pg-parent-{app_key}")
                }
            }),
        ))
        .await;
    assert!(
        parent_grp_resp.errors.is_empty(),
        "{:?}",
        parent_grp_resp.errors
    );
    let parent_grp_id: Uuid = parent_grp_resp.data.into_json().unwrap()["createGroup"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let child_grp_resp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreateGroupInput!) { createGroup(input: $input) { id } }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "groupType": "principal",
                    "name": format!("pg-child-{app_key}")
                }
            }),
        ))
        .await;
    assert!(
        child_grp_resp.errors.is_empty(),
        "{:?}",
        child_grp_resp.errors
    );
    let child_grp_id: Uuid = child_grp_resp.data.into_json().unwrap()["createGroup"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let reparent_resp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($id: ID!, $pid: ID!) { setGroupParent(id: $id, parentId: $pid) { id } }"#,
            json!({ "id": child_grp_id, "pid": parent_grp_id }),
        ))
        .await;
    assert!(
        reparent_resp.errors.is_empty(),
        "{:?}",
        reparent_resp.errors
    );

    let add_member_resp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($gid: ID!, $eid: ID!) { addGroupMember(groupId: $gid, entityId: $eid) }"#,
            json!({ "gid": child_grp_id, "eid": dev_nested.id }),
        ))
        .await;
    assert!(
        add_member_resp.errors.is_empty(),
        "{:?}",
        add_member_resp.errors
    );

    let ext_role_resp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreateRoleInput!) { createRole(input: $input) { id } }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "name": format!("ext-role-{app_key}")
                }
            }),
        ))
        .await;
    assert!(
        ext_role_resp.errors.is_empty(),
        "{:?}",
        ext_role_resp.errors
    );
    let ext_role_id: Uuid = ext_role_resp.data.into_json().unwrap()["createRole"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let link_ext_resp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($rid: ID!, $bids: [ID!]!) {
                replaceRolePermissionBlocks(roleId: $rid, permissionBlockIds: $bids)
            }"#,
            json!({ "rid": ext_role_id, "bids": [block_id] }),
        ))
        .await;
    assert!(
        link_ext_resp.errors.is_empty(),
        "{:?}",
        link_ext_resp.errors
    );

    let assign_ext_resp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreateRoleAssignmentInput!) {
                createRoleAssignment(input: $input) { id }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "subjectKind": "group",
                    "subjectId": parent_grp_id,
                    "roleId": ext_role_id
                }
            }),
        ))
        .await;
    assert!(
        assign_ext_resp.errors.is_empty(),
        "{:?}",
        assign_ext_resp.errors
    );

    // 3. Updating deal_read_block to ["manage"] (while moving AppSpec role links off
    //    device_role onto human_role) must STILL be blocked by the direct_policy and
    //    external role recipients, and must NEVER mutate permission_block_actions.
    let mut spec_v2 = spec_v1.clone();
    let pb_idx = spec_v2["permission_blocks"]
        .as_array()
        .unwrap()
        .iter()
        .position(|b| b["key"] == "deal_read_block")
        .unwrap();
    spec_v2["permission_blocks"][pb_idx]["actions"] = json!(["manage"]);
    for role in spec_v2["roles"].as_array_mut().unwrap() {
        if role["key"] == "device_role" {
            role["permission_blocks"] = json!([]);
        } else if role["key"] == "human_role" {
            role["permission_blocks"] = json!(["deal_read_block"]);
        }
    }

    let blocked_plan_resp = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": spec_v2, "expectedRevision": 1 } }),
        ))
        .await;
    assert!(
        blocked_plan_resp.errors.is_empty(),
        "{:?}",
        blocked_plan_resp.errors
    );
    let blocked_plan = &blocked_plan_resp.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(blocked_plan["compatible"], false);
    assert!(blocked_plan["items"].as_array().unwrap().iter().any(|i| {
        i["action"] == "blocked_incompatible"
            && i["resourceKind"] == "permission_block"
            && i["targetId"] == block_id.to_string()
            && i["path"]
                .as_str()
                .is_some_and(|p| p.starts_with("$.permission_blocks["))
    }));

    let blocked_apply = schema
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
    assert_eq!(error_code(&blocked_apply).as_deref(), Some("CONFLICT"));
    assert!(blocked_apply.errors[0]
        .message
        .contains("APPSPEC_INCOMPATIBLE"));

    let actions_after_blocked: Vec<Uuid> = common::db::query_scalar(
        "SELECT action_id FROM permission_block_actions WHERE permission_block_id = $1",
        "SELECT action_id FROM permission_block_actions WHERE permission_block_id = $1",
    )
    .bind(block_id)
    .fetch_all(&pool)
    .await
    .expect("block actions after blocked apply");
    assert_eq!(actions_after_blocked, vec![read_id]);

    // 4. Removing the direct_policy alone still leaves the nested-group external role
    //    blocking the block update.
    let del_dp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($id: ID!) { deleteDirectPolicy(id: $id) }"#,
            json!({ "id": dp_id }),
        ))
        .await;
    assert!(del_dp.errors.is_empty(), "{:?}", del_dp.errors);

    let still_blocked_resp = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": spec_v2, "expectedRevision": 1 } }),
        ))
        .await;
    assert!(
        still_blocked_resp.errors.is_empty(),
        "{:?}",
        still_blocked_resp.errors
    );
    assert_eq!(
        still_blocked_resp.data.into_json().unwrap()["planAppSpec"]["compatible"],
        false
    );

    // 5. Once the external role unlinks the block, moving the block off the AppSpec
    //    device_role onto human_role in a single apply succeeds cleanly.
    let unlink_ext_resp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($rid: ID!, $bids: [ID!]!) {
                replaceRolePermissionBlocks(roleId: $rid, permissionBlockIds: $bids)
            }"#,
            json!({ "rid": ext_role_id, "bids": [] }),
        ))
        .await;
    assert!(
        unlink_ext_resp.errors.is_empty(),
        "{:?}",
        unlink_ext_resp.errors
    );

    let ok_plan_resp = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": spec_v2, "expectedRevision": 1 } }),
        ))
        .await;
    assert!(ok_plan_resp.errors.is_empty(), "{:?}", ok_plan_resp.errors);
    assert_eq!(
        ok_plan_resp.data.into_json().unwrap()["planAppSpec"]["compatible"],
        true
    );

    let ok_apply_resp = schema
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
    assert!(
        ok_apply_resp.errors.is_empty(),
        "{:?}",
        ok_apply_resp.errors
    );
    assert_eq!(
        ok_apply_resp.data.into_json().unwrap()["applyAppSpec"]["revision"],
        2
    );

    let manage_id = action_id_by_name(&pool, "manage").await;
    let actions_after_ok: Vec<Uuid> = common::db::query_scalar(
        "SELECT action_id FROM permission_block_actions WHERE permission_block_id = $1",
        "SELECT action_id FROM permission_block_actions WHERE permission_block_id = $1",
    )
    .bind(block_id)
    .fetch_all(&pool)
    .await
    .expect("block actions after valid move");
    assert_eq!(actions_after_ok, vec![manage_id]);
}

#[tokio::test]
#[ignore]
async fn appspec_destructive_removal_purges_object_scoped_grants_on_roles_groups_and_endpoints() {
    let (pool, _cfg, _state, schema) = fixture().await;
    let tenant_id = make_tenant(&pool, "purge-refs").await;
    let app_id = Uuid::new_v4();
    let app_key = format!("prg-{}", &app_id.to_string()[..8]);

    let mut spec_v1 = sample_spec(app_id, Some(tenant_id), &app_key);
    spec_v1["object_groups"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "key": "temp_group",
            "name": format!("temp-group-{app_key}")
        }));
    spec_v1["roles"].as_array_mut().unwrap().push(json!({
        "key": "temp_role",
        "name": format!("temp-role-{app_key}"),
        "permission_blocks": ["deal_create"]
    }));
    spec_v1["api_endpoints"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "key": "temp_ep",
            "name": "Temp Endpoint",
            "method": "GET",
            "path": format!("/api/custom/{app_key}/temp"),
            "operation_kind": "query",
            "graphql": "query { resources(kind: \"deal\") { total } }",
            "status": "active"
        }));

    let apply_v1 = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_v1 } }),
        ))
        .await;
    assert!(apply_v1.errors.is_empty(), "{:?}", apply_v1.errors);

    let temp_role_id = deterministic_role_id(Some(tenant_id), "temp_role");
    let temp_group_id = deterministic_object_group_id(Some(tenant_id), "temp_group");
    let temp_ep_id = deterministic_api_endpoint_id(Some(tenant_id), "temp_ep");

    let subject = make_entity(&pool, Some(tenant_id), EntityKind::Human, "subj", None).await;
    let read_id = action_id_by_name(&pool, "read").await;

    // Attach API object-scoped permission_blocks + direct_policies on all three objects.
    let mut created_block_ids = Vec::new();
    for (object_kind, target_id) in [
        ("role", temp_role_id),
        ("group", temp_group_id),
        ("api_endpoint", temp_ep_id),
    ] {
        let pb_resp = schema
            .execute(gql(
                common::admin_id(),
                r#"mutation($input: CreatePermissionBlockInput!) {
                    createPermissionBlock(input: $input) { id }
                }"#,
                json!({
                    "input": {
                        "tenantId": tenant_id,
                        "scopeMode": "object",
                        "objectId": target_id,
                        "effect": "allow",
                        "actionIds": [read_id]
                    }
                }),
            ))
            .await;
        assert!(pb_resp.errors.is_empty(), "{:?}", pb_resp.errors);
        let pb_id: Uuid = pb_resp.data.into_json().unwrap()["createPermissionBlock"]["id"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        created_block_ids.push(pb_id);

        let dp_resp = schema
            .execute(gql(
                common::admin_id(),
                r#"mutation($input: CreateDirectPolicyInput!) {
                    createDirectPolicy(input: $input) { id }
                }"#,
                json!({
                    "input": {
                        "tenantId": tenant_id,
                        "subjectKind": "entity",
                        "subjectId": subject.id,
                        "permissionBlockId": pb_id
                    }
                }),
            ))
            .await;
        assert!(dp_resp.errors.is_empty(), "{:?}", dp_resp.errors);

        let check_resp = schema
            .execute(gql(
                common::admin_id(),
                r#"mutation($input: AuthzCheckInput!) { authzCheck(input: $input) { allowed } }"#,
                json!({
                    "input": {
                        "subjectId": subject.id,
                        "action": "read",
                        "objectKind": object_kind,
                        "objectId": target_id
                    }
                }),
            ))
            .await;
        assert!(check_resp.errors.is_empty(), "{:?}", check_resp.errors);
        assert_eq!(
            check_resp.data.into_json().unwrap()["authzCheck"]["allowed"],
            true
        );
    }

    // Keeping an object-scoped permission_block in the same spec that targets a removed
    // role must block removal cleanly instead of creating an inconsistent manifest.
    let base_spec = sample_spec(app_id, Some(tenant_id), &app_key);
    let mut contradictory_spec = base_spec.clone();
    contradictory_spec["permission_blocks"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "key": "dangling_role_grant",
            "scope": {
                "mode": "object",
                "object_id": temp_role_id
            },
            "actions": ["read"],
            "effect": "allow"
        }));
    let contradictory_plan = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({
                "input": {
                    "spec": contradictory_spec,
                    "expectedRevision": 1,
                    "allowDestructive": true
                }
            }),
        ))
        .await;
    assert!(
        contradictory_plan.errors.is_empty(),
        "{:?}",
        contradictory_plan.errors
    );
    let contradictory_data = &contradictory_plan.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(contradictory_data["compatible"], false);
    assert!(contradictory_data["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["action"] == "blocked_incompatible"
            && i["resourceKind"] == "role"
            && i["targetId"] == temp_role_id.to_string()));

    // Destructively remove temp_role, temp_group, and temp_ep.
    let remove_apply = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({
                "input": {
                    "requestId": Uuid::new_v4(),
                    "spec": base_spec,
                    "expectedRevision": 1,
                    "allowDestructive": true
                }
            }),
        ))
        .await;
    assert!(remove_apply.errors.is_empty(), "{:?}", remove_apply.errors);
    assert_eq!(
        remove_apply.data.into_json().unwrap()["applyAppSpec"]["revision"],
        2
    );

    let remaining_blocks: i64 = common::db::query_scalar(
        "SELECT COUNT(*) FROM permission_blocks WHERE object_id = $1 OR object_id = $2 OR object_id = $3",
        "SELECT COUNT(*) FROM permission_blocks WHERE object_id = $1 OR object_id = $2 OR object_id = $3",
    )
    .bind(temp_role_id)
    .bind(temp_group_id)
    .bind(temp_ep_id)
    .fetch_one(&pool)
    .await
    .expect("count remaining object-scoped blocks");
    assert_eq!(remaining_blocks, 0);

    let remaining_policies: i64 = common::db::query_scalar(
        "SELECT COUNT(*) FROM direct_policies WHERE permission_block_id = $1 OR permission_block_id = $2 OR permission_block_id = $3",
        "SELECT COUNT(*) FROM direct_policies WHERE permission_block_id = $1 OR permission_block_id = $2 OR permission_block_id = $3",
    )
    .bind(created_block_ids[0])
    .bind(created_block_ids[1])
    .bind(created_block_ids[2])
    .fetch_one(&pool)
    .await
    .expect("count remaining direct policies");
    assert_eq!(remaining_policies, 0);

    // Re-introducing the same keys (deriving the exact same UUIDs) must NOT revive old grants.
    let reintroduce_apply = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({
                "input": {
                    "requestId": Uuid::new_v4(),
                    "spec": spec_v1,
                    "expectedRevision": 2
                }
            }),
        ))
        .await;
    assert!(
        reintroduce_apply.errors.is_empty(),
        "{:?}",
        reintroduce_apply.errors
    );

    for (object_kind, target_id) in [
        ("role", temp_role_id),
        ("group", temp_group_id),
        ("api_endpoint", temp_ep_id),
    ] {
        let check_after = schema
            .execute(gql(
                common::admin_id(),
                r#"mutation($input: AuthzCheckInput!) { authzCheck(input: $input) { allowed } }"#,
                json!({
                    "input": {
                        "subjectId": subject.id,
                        "action": "read",
                        "objectKind": object_kind,
                        "objectId": target_id
                    }
                }),
            ))
            .await;
        assert!(check_after.errors.is_empty(), "{:?}", check_after.errors);
        assert_eq!(
            check_after.data.into_json().unwrap()["authzCheck"]["allowed"],
            false,
            "old grant resurrected for {object_kind} {target_id}"
        );
    }

    let subject_policy_count: i64 = common::db::query_scalar(
        "SELECT COUNT(*) FROM direct_policies WHERE subject_id = $1",
        "SELECT COUNT(*) FROM direct_policies WHERE subject_id = $1",
    )
    .bind(subject.id)
    .fetch_one(&pool)
    .await
    .expect("count subject direct policies");
    assert_eq!(subject_policy_count, 0);
}

#[tokio::test]
#[ignore]
async fn appspec_document_only_changes_advance_revision_and_history_while_identical_spec_is_noop() {
    let pool = common::pool().await;
    let mut cfg = Config::for_tests();
    cfg.oidc_providers.push(OidcProviderConfig {
        name: "github".into(),
        issuer: "https://github.com/login/oauth".into(),
        client_id: "gh-id".into(),
        client_secret: "gh-secret".into(),
        scopes: vec!["read:user".into()],
    });
    keys::bootstrap_if_needed(&pool, &cfg.signing_keys)
        .await
        .expect("keys");
    let active_keys = keys::load_active_keys(&pool, &cfg.signing_keys)
        .await
        .expect("active keys");
    let state = AppState::new(pool.clone(), cfg, active_keys, None);
    let schema = build_schema(state);

    let tenant_id = make_tenant(&pool, "doc-rev").await;
    let app_id = Uuid::new_v4();
    let app_key = format!("rev-{}", &app_id.to_string()[..8]);
    let spec_v1 = sample_spec(app_id, Some(tenant_id), &app_key);

    // 1. Initial apply -> revision 1.
    let apply_1 = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_v1 } }),
        ))
        .await;
    assert!(apply_1.errors.is_empty(), "{:?}", apply_1.errors);
    assert_eq!(
        apply_1.data.into_json().unwrap()["applyAppSpec"]["revision"],
        1
    );

    // 2. Identical spec stays a true no-op with targetRevision == 1 and 1 revision row.
    let noop_plan = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": spec_v1, "expectedRevision": 1 } }),
        ))
        .await;
    assert!(noop_plan.errors.is_empty(), "{:?}", noop_plan.errors);
    let noop_plan_data = &noop_plan.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(noop_plan_data["hasChanges"], false);
    assert_eq!(noop_plan_data["targetRevision"], 1);
    assert_eq!(noop_plan_data["updates"], 0);

    let noop_apply = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({
                "input": {
                    "requestId": Uuid::new_v4(),
                    "spec": spec_v1,
                    "expectedRevision": 1
                }
            }),
        ))
        .await;
    assert!(noop_apply.errors.is_empty(), "{:?}", noop_apply.errors);
    assert_eq!(
        noop_apply.data.into_json().unwrap()["applyAppSpec"]["revision"],
        1
    );

    let rev_count_1: i64 = common::db::query_scalar(
        "SELECT COUNT(*) FROM appspec_revisions WHERE app_id = $1",
        "SELECT COUNT(*) FROM appspec_revisions WHERE app_id = $1",
    )
    .bind(app_id)
    .fetch_one(&pool)
    .await
    .expect("count revisions after noop");
    assert_eq!(rev_count_1, 1);

    // 3. Edit only app.name and app.environment -> advances revision to 2 and inserts history.
    let mut spec_v2 = spec_v1.clone();
    spec_v2["app"]["name"] = json!("Renamed App");
    spec_v2["app"]["environment"] = json!("staging");

    let plan_2 = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": spec_v2, "expectedRevision": 1 } }),
        ))
        .await;
    assert!(plan_2.errors.is_empty(), "{:?}", plan_2.errors);
    let plan_2_data = &plan_2.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(plan_2_data["compatible"], true);
    assert_eq!(plan_2_data["hasChanges"], true);
    assert_eq!(plan_2_data["updates"], 1);
    assert_eq!(plan_2_data["targetRevision"], 2);
    assert!(plan_2_data["items"].as_array().unwrap().iter().any(|i| {
        i["action"] == "update" && i["resourceKind"] == "appspec" && i["path"] == "$"
    }));

    let apply_2 = schema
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
    assert!(apply_2.errors.is_empty(), "{:?}", apply_2.errors);
    assert_eq!(
        apply_2.data.into_json().unwrap()["applyAppSpec"]["revision"],
        2
    );

    // 4. Edit only auth.required_oauth_providers and secrets -> advances revision to 3.
    let mut spec_v3 = spec_v2.clone();
    spec_v3["auth"]["required_oauth_providers"] = json!(["github"]);
    spec_v3["secrets"] = json!([
        {
            "key": "optional_webhook",
            "kind": "env",
            "env_var": "OPTIONAL_WEBHOOK_SECRET",
            "required": false
        }
    ]);

    let apply_3 = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({
                "input": {
                    "requestId": Uuid::new_v4(),
                    "spec": spec_v3,
                    "expectedRevision": 2
                }
            }),
        ))
        .await;
    assert!(apply_3.errors.is_empty(), "{:?}", apply_3.errors);
    assert_eq!(
        apply_3.data.into_json().unwrap()["applyAppSpec"]["revision"],
        3
    );

    let state_resp = schema
        .execute(gql(
            common::admin_id(),
            GET_APPSPEC_QUERY,
            json!({ "tenantId": tenant_id }),
        ))
        .await;
    assert!(state_resp.errors.is_empty(), "{:?}", state_resp.errors);
    let state_data = &state_resp.data.into_json().unwrap()["appSpec"];
    assert_eq!(state_data["currentRevision"], 3);
    assert_eq!(state_data["environment"], "staging");

    let rev_count_3: i64 = common::db::query_scalar(
        "SELECT COUNT(*) FROM appspec_revisions WHERE app_id = $1",
        "SELECT COUNT(*) FROM appspec_revisions WHERE app_id = $1",
    )
    .bind(app_id)
    .fetch_one(&pool)
    .await
    .expect("count revisions after doc updates");
    assert_eq!(rev_count_3, 3);

    // 5. Re-applying with stale expectedRevision: 1 fails with REVISION_CONFLICT.
    let stale_apply = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({
                "input": {
                    "requestId": Uuid::new_v4(),
                    "spec": spec_v3,
                    "expectedRevision": 1
                }
            }),
        ))
        .await;
    assert_eq!(error_code(&stale_apply).as_deref(), Some("CONFLICT"));
    assert_eq!(stale_apply.errors[0].message, "REVISION_CONFLICT");
}

#[tokio::test]
#[ignore]
async fn appspec_grants_cache_keys_include_external_group_policies_roles_and_purged_blocks() {
    let pool = common::pool().await;
    let cfg = Config::for_tests();
    keys::bootstrap_if_needed(&pool, &cfg.signing_keys)
        .await
        .expect("keys");
    let active_keys = keys::load_active_keys(&pool, &cfg.signing_keys)
        .await
        .expect("active keys");
    let cache = if std::env::var_os("ATOM_TEST_REDIS_URL").is_some() {
        Some(common::cache_client().await)
    } else {
        None
    };
    let state = AppState::new(pool.clone(), cfg, active_keys, cache);
    let cache = state.cache.clone();
    let schema = build_schema(state);

    let tenant_id = make_tenant(&pool, "cache-ext").await;
    let other_tenant_id = make_tenant(&pool, "cache-other").await;
    let app_id = Uuid::new_v4();
    let app_key = format!("cext-{}", &app_id.to_string()[..8]);

    // None of these external entities are tenant-owned or tenant members of `tenant_id`.
    let ext_dp_ent = make_entity(&pool, None, EntityKind::Service, "ext-dp", None).await;
    let ext_ra_ent = make_entity(
        &pool,
        Some(other_tenant_id),
        EntityKind::Service,
        "ext-ra",
        None,
    )
    .await;
    let ext_role_ent = make_entity(&pool, None, EntityKind::Service, "ext-role", None).await;
    let ext_purged_ent = make_entity(&pool, None, EntityKind::Service, "ext-purged", None).await;
    let ext_prev_ra_ent = make_entity(&pool, None, EntityKind::Service, "ext-prev-ra", None).await;

    let create_group = |name: String| {
        let schema = &schema;
        async move {
            let resp = schema
                .execute(gql(
                    common::admin_id(),
                    r#"mutation($input: CreateGroupInput!) { createGroup(input: $input) { id } }"#,
                    json!({
                        "input": {
                            "tenantId": tenant_id,
                            "groupType": "principal",
                            "name": name
                        }
                    }),
                ))
                .await;
            assert!(resp.errors.is_empty(), "{:?}", resp.errors);
            resp.data.into_json().unwrap()["createGroup"]["id"]
                .as_str()
                .unwrap()
                .parse::<Uuid>()
                .unwrap()
        }
    };
    let set_parent = |child_id: Uuid, parent_id: Uuid| {
        let schema = &schema;
        async move {
            let resp = schema
                .execute(gql(
                    common::admin_id(),
                    r#"mutation($id: ID!, $pid: ID!) {
                        setGroupParent(id: $id, parentId: $pid) { id }
                    }"#,
                    json!({ "id": child_id, "pid": parent_id }),
                ))
                .await;
            assert!(resp.errors.is_empty(), "{:?}", resp.errors);
        }
    };
    let add_member = |group_id: Uuid, entity_id: Uuid| {
        let schema = &schema;
        async move {
            let resp = schema
                .execute(gql(
                    common::admin_id(),
                    r#"mutation($gid: ID!, $eid: ID!) {
                        addGroupMember(groupId: $gid, entityId: $eid)
                    }"#,
                    json!({ "gid": group_id, "eid": entity_id }),
                ))
                .await;
            assert!(resp.errors.is_empty(), "{:?}", resp.errors);
        }
    };

    let prev_ra_grp_id = create_group(format!("pg-prev-ra-{app_key}")).await;
    add_member(prev_ra_grp_id, ext_prev_ra_ent.id).await;

    let mut spec_v1 = sample_spec(app_id, Some(tenant_id), &app_key);
    spec_v1["permission_blocks"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "key": "shared_block",
            "scope": {
                "mode": "object_type",
                "object_kind": "resource",
                "object_type": "resource:deal"
            },
            "actions": ["read", "write"],
            "effect": "allow"
        }));
    spec_v1["roles"].as_array_mut().unwrap().extend([
        json!({
            "key": "shared_role",
            "name": format!("shared-role-{app_key}"),
            "permission_blocks": ["shared_block"]
        }),
        json!({
            "key": "removable_role",
            "name": format!("removable-role-{app_key}"),
            "permission_blocks": ["deal_create"]
        }),
    ]);
    spec_v1["role_assignments"] = json!([
        {
            "key": "ext_prev_assign",
            "subject_kind": "group",
            "subject_id": prev_ra_grp_id,
            "role": "shared_role"
        }
    ]);

    let apply_v1 = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_v1 } }),
        ))
        .await;
    assert!(apply_v1.errors.is_empty(), "{:?}", apply_v1.errors);

    let create_deal = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreateResourceInput!) { createResource(input: $input) { id } }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "kind": "deal",
                    "name": "cache-deal",
                    "attributes": { "amount": 100 }
                }
            }),
        ))
        .await;
    assert!(create_deal.errors.is_empty(), "{:?}", create_deal.errors);
    let deal_id: Uuid = create_deal.data.into_json().unwrap()["createResource"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let shared_block_id = deterministic_permission_block_id(Some(tenant_id), "shared_block");
    let shared_role_id = deterministic_role_id(Some(tenant_id), "shared_role");
    let removable_role_id = deterministic_role_id(Some(tenant_id), "removable_role");
    let read_id = action_id_by_name(&pool, "read").await;

    // 1. Nested principal_group direct_policy referencing AppSpec-managed shared_block.
    let dp_parent_grp_id = create_group(format!("pg-dp-parent-{app_key}")).await;
    let dp_child_grp_id = create_group(format!("pg-dp-child-{app_key}")).await;
    set_parent(dp_child_grp_id, dp_parent_grp_id).await;
    add_member(dp_child_grp_id, ext_dp_ent.id).await;
    let dp_resp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreateDirectPolicyInput!) {
                createDirectPolicy(input: $input) { id }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "subjectKind": "group",
                    "subjectId": dp_parent_grp_id,
                    "permissionBlockId": shared_block_id
                }
            }),
        ))
        .await;
    assert!(dp_resp.errors.is_empty(), "{:?}", dp_resp.errors);

    // 2. Nested principal_group role_assignment referencing AppSpec-managed shared_role.
    let ra_parent_grp_id = create_group(format!("pg-ra-parent-{app_key}")).await;
    let ra_child_grp_id = create_group(format!("pg-ra-child-{app_key}")).await;
    set_parent(ra_child_grp_id, ra_parent_grp_id).await;
    add_member(ra_child_grp_id, ext_ra_ent.id).await;
    let ra_resp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreateRoleAssignmentInput!) {
                createRoleAssignment(input: $input) { id }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "subjectKind": "group",
                    "subjectId": ra_parent_grp_id,
                    "roleId": shared_role_id
                }
            }),
        ))
        .await;
    assert!(ra_resp.errors.is_empty(), "{:?}", ra_resp.errors);

    // 3. API-created role linking AppSpec shared_block + group role_assignment.
    let ext_role_grp_id = create_group(format!("pg-ext-role-{app_key}")).await;
    add_member(ext_role_grp_id, ext_role_ent.id).await;
    let ext_role_resp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreateRoleInput!) { createRole(input: $input) { id } }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "name": format!("ext-role-{app_key}")
                }
            }),
        ))
        .await;
    assert!(
        ext_role_resp.errors.is_empty(),
        "{:?}",
        ext_role_resp.errors
    );
    let ext_role_id: Uuid = ext_role_resp.data.into_json().unwrap()["createRole"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let link_resp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($rid: ID!, $bids: [ID!]!) {
                replaceRolePermissionBlocks(roleId: $rid, permissionBlockIds: $bids)
            }"#,
            json!({ "rid": ext_role_id, "bids": [shared_block_id] }),
        ))
        .await;
    assert!(link_resp.errors.is_empty(), "{:?}", link_resp.errors);
    let ext_ra_resp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreateRoleAssignmentInput!) {
                createRoleAssignment(input: $input) { id }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "subjectKind": "group",
                    "subjectId": ext_role_grp_id,
                    "roleId": ext_role_id
                }
            }),
        ))
        .await;
    assert!(ext_ra_resp.errors.is_empty(), "{:?}", ext_ra_resp.errors);

    // 4. API-created object-scoped block targeting removable_role + group direct_policy.
    let purged_grp_id = create_group(format!("pg-purged-{app_key}")).await;
    add_member(purged_grp_id, ext_purged_ent.id).await;
    let purged_pb_resp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreatePermissionBlockInput!) {
                createPermissionBlock(input: $input) { id }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "scopeMode": "object",
                    "objectId": removable_role_id,
                    "effect": "allow",
                    "actionIds": [read_id]
                }
            }),
        ))
        .await;
    assert!(
        purged_pb_resp.errors.is_empty(),
        "{:?}",
        purged_pb_resp.errors
    );
    let purged_pb_id: Uuid = purged_pb_resp.data.into_json().unwrap()["createPermissionBlock"]
        ["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let purged_dp_resp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreateDirectPolicyInput!) {
                createDirectPolicy(input: $input) { id }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "subjectKind": "group",
                    "subjectId": purged_grp_id,
                    "permissionBlockId": purged_pb_id
                }
            }),
        ))
        .await;
    assert!(
        purged_dp_resp.errors.is_empty(),
        "{:?}",
        purged_dp_resp.errors
    );

    // Spec v2 removes `read` from `shared_block`, removes `removable_role`, and drops
    // `ext_prev_assign` (no longer mentioning `prev_ra_grp_id` at all).
    let mut spec_v2 = spec_v1.clone();
    let pb_idx = spec_v2["permission_blocks"]
        .as_array()
        .unwrap()
        .iter()
        .position(|b| b["key"] == "shared_block")
        .unwrap();
    spec_v2["permission_blocks"][pb_idx]["actions"] = json!(["write"]);
    spec_v2["roles"]
        .as_array_mut()
        .unwrap()
        .retain(|r| r["key"] != "removable_role");
    spec_v2["role_assignments"] = json!([]);

    let collected_keys: HashSet<String> = collect_grants_cache_keys_for_spec(&pool, &spec_v2)
        .await
        .expect("collect grants cache keys")
        .into_iter()
        .collect();
    for (label, entity_id) in [
        ("ext_dp_ent", ext_dp_ent.id),
        ("ext_ra_ent", ext_ra_ent.id),
        ("ext_role_ent", ext_role_ent.id),
        ("ext_purged_ent", ext_purged_ent.id),
        ("ext_prev_ra_ent", ext_prev_ra_ent.id),
    ] {
        assert!(
            collected_keys.contains(&atom::cache::keys::grants(entity_id)),
            "missing grants cache key for {label} ({entity_id})"
        );
    }

    if let Some(cache) = cache {
        let check_deal = |subject_id: Uuid| {
            let schema = &schema;
            let cache = cache.clone();
            async move {
                let resp = schema
                    .execute(gql_with_cache(
                        common::admin_id(),
                        Some(cache),
                        r#"mutation($input: AuthzCheckInput!) {
                            authzCheck(input: $input) { allowed }
                        }"#,
                        json!({
                            "input": {
                                "subjectId": subject_id,
                                "action": "read",
                                "resourceId": deal_id
                            }
                        }),
                    ))
                    .await;
                assert!(resp.errors.is_empty(), "{:?}", resp.errors);
                resp.data.into_json().unwrap()["authzCheck"]["allowed"]
                    .as_bool()
                    .unwrap()
            }
        };
        let check_role = |subject_id: Uuid| {
            let schema = &schema;
            let cache = cache.clone();
            async move {
                let resp = schema
                    .execute(gql_with_cache(
                        common::admin_id(),
                        Some(cache),
                        r#"mutation($input: AuthzCheckInput!) {
                            authzCheck(input: $input) { allowed }
                        }"#,
                        json!({
                            "input": {
                                "subjectId": subject_id,
                                "action": "read",
                                "objectKind": "role",
                                "objectId": removable_role_id
                            }
                        }),
                    ))
                    .await;
                assert!(resp.errors.is_empty(), "{:?}", resp.errors);
                resp.data.into_json().unwrap()["authzCheck"]["allowed"]
                    .as_bool()
                    .unwrap()
            }
        };

        // Warm Redis grants cache before mutating.
        assert!(check_deal(ext_dp_ent.id).await);
        assert!(check_deal(ext_ra_ent.id).await);
        assert!(check_deal(ext_role_ent.id).await);
        assert!(check_deal(ext_prev_ra_ent.id).await);
        assert!(check_role(ext_purged_ent.id).await);

        let apply_v2 = schema
            .execute(gql(
                common::admin_id(),
                APPLY_MUT,
                json!({
                    "input": {
                        "requestId": Uuid::new_v4(),
                        "spec": spec_v2,
                        "expectedRevision": 1,
                        "allowDestructive": true
                    }
                }),
            ))
            .await;
        assert!(apply_v2.errors.is_empty(), "{:?}", apply_v2.errors);

        // Immediately verify every external recipient's cached grant was invalidated.
        assert!(!check_deal(ext_dp_ent.id).await);
        assert!(!check_deal(ext_ra_ent.id).await);
        assert!(!check_deal(ext_role_ent.id).await);
        assert!(!check_deal(ext_prev_ra_ent.id).await);
        assert!(!check_role(ext_purged_ent.id).await);
    }
}

#[tokio::test]
#[ignore]
async fn appspec_blocks_role_assignment_removal_when_targeted_by_object_permission_block() {
    let (pool, _cfg, _state, schema) = fixture().await;
    let tenant_id = make_tenant(&pool, "ra-target-guard").await;
    let svc = make_entity(&pool, Some(tenant_id), EntityKind::Service, "svc", None).await;
    let app_id = Uuid::new_v4();
    let app_key = format!("ratg-{}", &app_id.to_string()[..8]);
    let ra_id = deterministic_role_assignment_id(Some(tenant_id), "svc_member");
    let block_id = deterministic_permission_block_id(Some(tenant_id), "ra_read_block");

    let mut spec_v1 = sample_spec(app_id, Some(tenant_id), &app_key);
    spec_v1["role_assignments"] = json!([
        {
            "key": "svc_member",
            "subject_kind": "entity",
            "subject_id": svc.id,
            "role": "member"
        }
    ]);
    let apply_v1 = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_v1 } }),
        ))
        .await;
    assert!(apply_v1.errors.is_empty(), "{:?}", apply_v1.errors);

    let mut spec_v2 = spec_v1.clone();
    spec_v2["permission_blocks"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "key": "ra_read_block",
            "scope": {
                "mode": "object",
                "object_id": ra_id
            },
            "actions": ["read"],
            "effect": "allow"
        }));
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

    // Removing the role_assignment while retaining the permission_block targeting it must
    // be blocked even when allowDestructive: true.
    let mut spec_v3 = spec_v2.clone();
    spec_v3["role_assignments"] = json!([]);

    let blocked_plan = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({
                "input": {
                    "spec": spec_v3,
                    "expectedRevision": 2,
                    "allowDestructive": true
                }
            }),
        ))
        .await;
    assert!(blocked_plan.errors.is_empty(), "{:?}", blocked_plan.errors);
    let plan_data = &blocked_plan.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(plan_data["compatible"], false);
    let expected_reason =
        "remove any permission_block targeting this role_assignment before removing it";
    assert!(plan_data["items"].as_array().unwrap().iter().any(|i| {
        i["action"] == "blocked_incompatible"
            && i["resourceKind"] == "role_assignment"
            && i["targetId"] == ra_id.to_string()
            && i["reason"] == expected_reason
    }));

    let blocked_apply = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({
                "input": {
                    "requestId": Uuid::new_v4(),
                    "spec": spec_v3,
                    "expectedRevision": 2,
                    "allowDestructive": true
                }
            }),
        ))
        .await;
    assert_eq!(error_code(&blocked_apply).as_deref(), Some("CONFLICT"));
    assert!(blocked_apply.errors[0]
        .message
        .contains("APPSPEC_INCOMPATIBLE"));

    let ra_count: i64 = common::db::query_scalar(
        "SELECT COUNT(*) FROM role_assignments WHERE id = $1",
        "SELECT COUNT(*) FROM role_assignments WHERE id = $1",
    )
    .bind(ra_id)
    .fetch_one(&pool)
    .await
    .expect("count role_assignments");
    assert_eq!(ra_count, 1);

    let block_count: i64 = common::db::query_scalar(
        "SELECT COUNT(*) FROM permission_blocks WHERE id = $1",
        "SELECT COUNT(*) FROM permission_blocks WHERE id = $1",
    )
    .bind(block_id)
    .fetch_one(&pool)
    .await
    .expect("count permission_blocks");
    assert_eq!(block_count, 1);
}

#[tokio::test]
#[ignore]
async fn appspec_blocks_role_assignment_removal_on_transitive_policy_cascade() {
    let (pool, _cfg, _state, schema) = fixture().await;
    let tenant_id = make_tenant(&pool, "ra-trans-cascade").await;
    let svc = make_entity(&pool, Some(tenant_id), EntityKind::Service, "svc", None).await;
    let read_id = action_id_by_name(&pool, "read").await;
    let app_id = Uuid::new_v4();
    let app_key = format!("ratc-{}", &app_id.to_string()[..8]);
    let ra_id = deterministic_role_assignment_id(Some(tenant_id), "svc_member");
    let block_b_id = deterministic_permission_block_id(Some(tenant_id), "policy_read_block");

    // 1. Apply spec_v1 declaring AppSpec-managed role_assignment A (`svc_member`).
    let mut spec_v1 = sample_spec(app_id, Some(tenant_id), &app_key);
    spec_v1["role_assignments"] = json!([
        {
            "key": "svc_member",
            "subject_kind": "entity",
            "subject_id": svc.id,
            "role": "member"
        }
    ]);
    let apply_v1 = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_v1 } }),
        ))
        .await;
    assert!(apply_v1.errors.is_empty(), "{:?}", apply_v1.errors);

    // 2. Create API-managed permission_block X targeting A (`scopeMode: "object"`, `objectId: A`)
    //    and API-managed direct_policy P referencing X.
    let create_x = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreatePermissionBlockInput!) {
                createPermissionBlock(input: $input) { id }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "scopeMode": "object",
                    "objectId": ra_id,
                    "effect": "allow",
                    "actionIds": [read_id]
                }
            }),
        ))
        .await;
    assert!(create_x.errors.is_empty(), "{:?}", create_x.errors);
    let block_x_id: Uuid = create_x.data.into_json().unwrap()["createPermissionBlock"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let create_p = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreateDirectPolicyInput!) {
                createDirectPolicy(input: $input) { id }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "subjectKind": "entity",
                    "subjectId": svc.id,
                    "permissionBlockId": block_x_id
                }
            }),
        ))
        .await;
    assert!(create_p.errors.is_empty(), "{:?}", create_p.errors);
    let policy_p_id: Uuid = create_p.data.into_json().unwrap()["createDirectPolicy"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // 3. Apply spec_v2 adding AppSpec-managed permission_block B targeting P (`object_id: P`).
    let mut spec_v2 = spec_v1.clone();
    spec_v2["permission_blocks"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "key": "policy_read_block",
            "scope": {
                "mode": "object",
                "object_id": policy_p_id
            },
            "actions": ["read"],
            "effect": "allow"
        }));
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

    // 4. Plan and apply spec_v3 removing A while retaining B, even with allowDestructive: true.
    let mut spec_v3 = spec_v2.clone();
    spec_v3["role_assignments"] = json!([]);

    let blocked_plan = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({
                "input": {
                    "spec": spec_v3,
                    "expectedRevision": 2,
                    "allowDestructive": true
                }
            }),
        ))
        .await;
    assert!(blocked_plan.errors.is_empty(), "{:?}", blocked_plan.errors);
    let plan_data = &blocked_plan.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(plan_data["compatible"], false);
    assert!(
        plan_data["items"].as_array().unwrap().iter().any(|i| {
            i["action"] == "blocked_incompatible"
                && i["resourceKind"] == "role_assignment"
                && i["targetId"] == ra_id.to_string()
                && i["sampleIds"]
                    .as_array()
                    .is_some_and(|s| s.iter().any(|v| v == &block_b_id.to_string()))
        }),
        "expected transitive cascade block on role_assignment {ra_id} referencing {block_b_id}: {plan_data}"
    );

    let blocked_apply = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({
                "input": {
                    "requestId": Uuid::new_v4(),
                    "spec": spec_v3,
                    "expectedRevision": 2,
                    "allowDestructive": true
                }
            }),
        ))
        .await;
    assert_eq!(error_code(&blocked_apply).as_deref(), Some("CONFLICT"));
    assert!(blocked_apply.errors[0]
        .message
        .contains("APPSPEC_INCOMPATIBLE"));

    // All 4 rows (A, X, P, B) must still exist intact.
    for (label, table, id) in [
        ("A", "role_assignments", ra_id),
        ("X", "permission_blocks", block_x_id),
        ("P", "direct_policies", policy_p_id),
        ("B", "permission_blocks", block_b_id),
    ] {
        let sql = format!("SELECT COUNT(*) FROM {table} WHERE id = $1");
        let count: i64 = common::db::query_scalar(&sql, &sql)
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("count row");
        assert_eq!(count, 1, "expected row {label} ({table}:{id}) to remain");
    }

    // Persisted AppSpec state and manifest must still be at revision 2.
    let get_state = schema
        .execute(gql(
            common::admin_id(),
            GET_APPSPEC_QUERY,
            json!({ "tenantId": tenant_id, "appId": app_id }),
        ))
        .await;
    assert!(get_state.errors.is_empty(), "{:?}", get_state.errors);
    let app_spec_data = &get_state.data.into_json().unwrap()["appSpec"];
    assert_eq!(app_spec_data["currentRevision"], 2);
    assert!(app_spec_data["managedObjects"]["permissionBlockIds"]
        .as_array()
        .unwrap()
        .iter()
        .any(|id| id == &block_b_id.to_string()));
}

#[tokio::test]
#[ignore]
async fn appspec_blocks_role_and_group_and_endpoint_transitive_policy_cascades() {
    let (pool, _cfg, _state, schema) = fixture().await;
    let tenant_id = make_tenant(&pool, "multi-trans-cascade").await;
    let svc = make_entity(&pool, Some(tenant_id), EntityKind::Service, "svc", None).await;
    let read_id = action_id_by_name(&pool, "read").await;
    let app_id = Uuid::new_v4();
    let app_key = format!("mtc-{}", &app_id.to_string()[..8]);

    let removable_role_id = deterministic_role_id(Some(tenant_id), "removable_role");
    let removable_group_id = deterministic_object_group_id(Some(tenant_id), "removable_group");
    let removable_ep_id = deterministic_api_endpoint_id(Some(tenant_id), "removable_ep");
    let ext_link_ra_id = deterministic_role_assignment_id(Some(tenant_id), "ext_link_ra");

    let block_b_role_id = deterministic_permission_block_id(Some(tenant_id), "b_role");
    let block_b_group_id = deterministic_permission_block_id(Some(tenant_id), "b_group");
    let block_b_ep_id = deterministic_permission_block_id(Some(tenant_id), "b_ep");

    let mut spec_v1 = sample_spec(app_id, Some(tenant_id), &app_key);
    spec_v1["object_groups"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "key": "removable_group",
            "name": format!("removable-group-{app_key}"),
            "description": "Group to remove"
        }));
    spec_v1["roles"].as_array_mut().unwrap().push(json!({
        "key": "removable_role",
        "name": format!("removable-role-{app_key}"),
        "permission_blocks": ["deal_create"]
    }));
    spec_v1["role_assignments"] = json!([
        {
            "key": "ext_link_ra",
            "subject_kind": "entity",
            "subject_id": svc.id,
            "role": "member"
        }
    ]);
    spec_v1["api_endpoints"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "key": "removable_ep",
            "name": "Removable EP",
            "method": "GET",
            "path": format!("/api/custom/{app_key}/removable"),
            "operation_kind": "query",
            "graphql": "query { resources(kind: \"deal\") { total } }",
            "status": "active"
        }));

    let apply_v1 = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_v1 } }),
        ))
        .await;
    assert!(apply_v1.errors.is_empty(), "{:?}", apply_v1.errors);

    let create_obj_block = |target_id: Uuid| {
        let schema = &schema;
        async move {
            let resp = schema
                .execute(gql(
                    common::admin_id(),
                    r#"mutation($input: CreatePermissionBlockInput!) {
                        createPermissionBlock(input: $input) { id }
                    }"#,
                    json!({
                        "input": {
                            "tenantId": tenant_id,
                            "scopeMode": "object",
                            "objectId": target_id,
                            "effect": "allow",
                            "actionIds": [read_id]
                        }
                    }),
                ))
                .await;
            assert!(resp.errors.is_empty(), "{:?}", resp.errors);
            resp.data.into_json().unwrap()["createPermissionBlock"]["id"]
                .as_str()
                .unwrap()
                .parse::<Uuid>()
                .unwrap()
        }
    };
    let create_dp = |block_id: Uuid| {
        let schema = &schema;
        async move {
            let resp = schema
                .execute(gql(
                    common::admin_id(),
                    r#"mutation($input: CreateDirectPolicyInput!) {
                        createDirectPolicy(input: $input) { id }
                    }"#,
                    json!({
                        "input": {
                            "tenantId": tenant_id,
                            "subjectKind": "entity",
                            "subjectId": svc.id,
                            "permissionBlockId": block_id
                        }
                    }),
                ))
                .await;
            assert!(resp.errors.is_empty(), "{:?}", resp.errors);
            resp.data.into_json().unwrap()["createDirectPolicy"]["id"]
                .as_str()
                .unwrap()
                .parse::<Uuid>()
                .unwrap()
        }
    };

    // 3+ hop chains: target -> X1 -> P1 -> X2 -> P2 -> retained AppSpec block B_*
    let rx1 = create_obj_block(removable_role_id).await;
    let rp1 = create_dp(rx1).await;
    let rx2 = create_obj_block(rp1).await;
    let rp2 = create_dp(rx2).await;

    let gx1 = create_obj_block(removable_group_id).await;
    let gp1 = create_dp(gx1).await;
    let gx2 = create_obj_block(gp1).await;
    let gp2 = create_dp(gx2).await;

    let ex1 = create_obj_block(removable_ep_id).await;
    let ep1 = create_dp(ex1).await;
    let ex2 = create_obj_block(ep1).await;
    let ep2 = create_dp(ex2).await;

    // External API-managed block X_ext targeting ext_link_ra -> linked by UUID into retained `member` role.
    let x_ext = create_obj_block(ext_link_ra_id).await;

    let mut spec_v2 = spec_v1.clone();
    spec_v2["permission_blocks"]
        .as_array_mut()
        .unwrap()
        .extend([
            json!({
                "key": "b_role",
                "scope": { "mode": "object", "object_id": rp2 },
                "actions": ["read"],
                "effect": "allow"
            }),
            json!({
                "key": "b_group",
                "scope": { "mode": "object", "object_id": gp2 },
                "actions": ["read"],
                "effect": "allow"
            }),
            json!({
                "key": "b_ep",
                "scope": { "mode": "object", "object_id": ep2 },
                "actions": ["read"],
                "effect": "allow"
            }),
        ]);
    spec_v2["roles"][0]["permission_blocks"] =
        json!(["deal_create", "deal_owner_rw", x_ext.to_string()]);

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

    // Try removing removable_role, removable_group, removable_ep, and ext_link_ra all at once.
    let mut spec_v3 = spec_v2.clone();
    spec_v3["roles"]
        .as_array_mut()
        .unwrap()
        .retain(|r| r["key"] != "removable_role");
    spec_v3["object_groups"]
        .as_array_mut()
        .unwrap()
        .retain(|g| g["key"] != "removable_group");
    spec_v3["api_endpoints"]
        .as_array_mut()
        .unwrap()
        .retain(|e| e["key"] != "removable_ep");
    spec_v3["role_assignments"] = json!([]);

    let blocked_plan = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({
                "input": {
                    "spec": spec_v3,
                    "expectedRevision": 2,
                    "allowDestructive": true
                }
            }),
        ))
        .await;
    assert!(blocked_plan.errors.is_empty(), "{:?}", blocked_plan.errors);
    let plan_data = &blocked_plan.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(plan_data["compatible"], false);
    let items = plan_data["items"].as_array().unwrap();

    for (kind, target_id, retained_block_id) in [
        ("role", removable_role_id, block_b_role_id),
        ("object_group", removable_group_id, block_b_group_id),
        ("api_endpoint", removable_ep_id, block_b_ep_id),
        ("role_assignment", ext_link_ra_id, x_ext),
    ] {
        assert!(
            items.iter().any(|i| {
                i["action"] == "blocked_incompatible"
                    && i["resourceKind"] == kind
                    && i["targetId"] == target_id.to_string()
                    && i["sampleIds"]
                        .as_array()
                        .is_some_and(|s| s.iter().any(|v| v == &retained_block_id.to_string()))
            }),
            "expected blocked_incompatible for {kind} {target_id} referencing {retained_block_id}: {items:?}"
        );
    }

    let blocked_apply = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({
                "input": {
                    "requestId": Uuid::new_v4(),
                    "spec": spec_v3,
                    "expectedRevision": 2,
                    "allowDestructive": true
                }
            }),
        ))
        .await;
    assert_eq!(error_code(&blocked_apply).as_deref(), Some("CONFLICT"));
    assert!(blocked_apply.errors[0]
        .message
        .contains("APPSPEC_INCOMPATIBLE"));

    for (table, id) in [
        ("roles", removable_role_id),
        ("object_groups", removable_group_id),
        ("api_endpoints", removable_ep_id),
        ("role_assignments", ext_link_ra_id),
        ("permission_blocks", block_b_role_id),
        ("permission_blocks", block_b_group_id),
        ("permission_blocks", block_b_ep_id),
        ("permission_blocks", x_ext),
        ("direct_policies", rp2),
        ("direct_policies", gp2),
        ("direct_policies", ep2),
    ] {
        let sql = format!("SELECT COUNT(*) FROM {table} WHERE id = $1");
        let count: i64 = common::db::query_scalar(&sql, &sql)
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("count row");
        assert_eq!(count, 1, "expected {table}:{id} to remain intact");
    }
}

#[tokio::test]
#[ignore]
async fn appspec_grants_cache_keys_include_transitive_cascaded_policy_recipients() {
    let pool = common::pool().await;
    let cfg = Config::for_tests();
    keys::bootstrap_if_needed(&pool, &cfg.signing_keys)
        .await
        .expect("keys");
    let active_keys = keys::load_active_keys(&pool, &cfg.signing_keys)
        .await
        .expect("active keys");
    let cache = if std::env::var_os("ATOM_TEST_REDIS_URL").is_some() {
        Some(common::cache_client().await)
    } else {
        None
    };
    let state = AppState::new(pool.clone(), cfg, active_keys, cache);
    let cache = state.cache.clone();
    let schema = build_schema(state);

    let tenant_id = make_tenant(&pool, "cache-trans-cascade").await;
    let svc_mid = make_entity(&pool, Some(tenant_id), EntityKind::Service, "svc-mid", None).await;
    let ext_entity = make_entity(&pool, None, EntityKind::Service, "ext-trans", None).await;
    let read_id = action_id_by_name(&pool, "read").await;
    let app_id = Uuid::new_v4();
    let app_key = format!("ctc-{}", &app_id.to_string()[..8]);
    let ra_id = deterministic_role_assignment_id(Some(tenant_id), "svc_member");

    let mut spec_v1 = sample_spec(app_id, Some(tenant_id), &app_key);
    spec_v1["role_assignments"] = json!([
        {
            "key": "svc_member",
            "subject_kind": "entity",
            "subject_id": svc_mid.id,
            "role": "member"
        }
    ]);
    let apply_v1 = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_v1 } }),
        ))
        .await;
    assert!(apply_v1.errors.is_empty(), "{:?}", apply_v1.errors);

    // Build A -> X -> P -> Y -> P2 (ext_grp -> ext_entity) where no retained AppSpec block is affected.
    let create_x = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreatePermissionBlockInput!) {
                createPermissionBlock(input: $input) { id }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "scopeMode": "object",
                    "objectId": ra_id,
                    "effect": "allow",
                    "actionIds": [read_id]
                }
            }),
        ))
        .await;
    assert!(create_x.errors.is_empty(), "{:?}", create_x.errors);
    let x_id: Uuid = create_x.data.into_json().unwrap()["createPermissionBlock"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let create_p = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreateDirectPolicyInput!) {
                createDirectPolicy(input: $input) { id }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "subjectKind": "entity",
                    "subjectId": svc_mid.id,
                    "permissionBlockId": x_id
                }
            }),
        ))
        .await;
    assert!(create_p.errors.is_empty(), "{:?}", create_p.errors);
    let p_id: Uuid = create_p.data.into_json().unwrap()["createDirectPolicy"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let create_y = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreatePermissionBlockInput!) {
                createPermissionBlock(input: $input) { id }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "scopeMode": "object",
                    "objectId": p_id,
                    "effect": "allow",
                    "actionIds": [read_id]
                }
            }),
        ))
        .await;
    assert!(create_y.errors.is_empty(), "{:?}", create_y.errors);
    let y_id: Uuid = create_y.data.into_json().unwrap()["createPermissionBlock"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let ext_grp_resp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreateGroupInput!) { createGroup(input: $input) { id } }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "groupType": "principal",
                    "name": format!("pg-trans-{app_key}")
                }
            }),
        ))
        .await;
    assert!(ext_grp_resp.errors.is_empty(), "{:?}", ext_grp_resp.errors);
    let ext_grp_id: Uuid = ext_grp_resp.data.into_json().unwrap()["createGroup"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let add_member = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($gid: ID!, $eid: ID!) {
                addGroupMember(groupId: $gid, entityId: $eid)
            }"#,
            json!({ "gid": ext_grp_id, "eid": ext_entity.id }),
        ))
        .await;
    assert!(add_member.errors.is_empty(), "{:?}", add_member.errors);

    let create_p2 = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreateDirectPolicyInput!) {
                createDirectPolicy(input: $input) { id }
            }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "subjectKind": "group",
                    "subjectId": ext_grp_id,
                    "permissionBlockId": y_id
                }
            }),
        ))
        .await;
    assert!(create_p2.errors.is_empty(), "{:?}", create_p2.errors);

    // Spec v2 removes `svc_member` (A).
    let mut spec_v2 = spec_v1.clone();
    spec_v2["role_assignments"] = json!([]);

    let collected_keys: HashSet<String> = collect_grants_cache_keys_for_spec(&pool, &spec_v2)
        .await
        .expect("collect grants cache keys")
        .into_iter()
        .collect();
    assert!(
        collected_keys.contains(&atom::cache::keys::grants(ext_entity.id)),
        "missing grants cache key for transitive recipient {} in {:?}",
        ext_entity.id,
        collected_keys
    );

    if let Some(cache) = cache {
        let check_p = |subject_id: Uuid| {
            let schema = &schema;
            let cache = cache.clone();
            async move {
                let resp = schema
                    .execute(gql_with_cache(
                        common::admin_id(),
                        Some(cache),
                        r#"mutation($input: AuthzCheckInput!) {
                            authzCheck(input: $input) { allowed }
                        }"#,
                        json!({
                            "input": {
                                "subjectId": subject_id,
                                "action": "read",
                                "objectKind": "policy",
                                "objectId": p_id
                            }
                        }),
                    ))
                    .await;
                assert!(resp.errors.is_empty(), "{:?}", resp.errors);
                resp.data.into_json().unwrap()["authzCheck"]["allowed"]
                    .as_bool()
                    .unwrap()
            }
        };

        assert!(check_p(ext_entity.id).await);

        let apply_v2 = schema
            .execute(gql(
                common::admin_id(),
                APPLY_MUT,
                json!({
                    "input": {
                        "requestId": Uuid::new_v4(),
                        "spec": spec_v2,
                        "expectedRevision": 1,
                        "allowDestructive": true
                    }
                }),
            ))
            .await;
        assert!(apply_v2.errors.is_empty(), "{:?}", apply_v2.errors);

        assert!(!check_p(ext_entity.id).await);
    }
}

#[tokio::test]
#[ignore]
async fn single_apply_object_scope_targets_same_spec_objects_atomically() {
    let (pool, _cfg, _state, schema) = fixture().await;
    let tenant_id = make_tenant(&pool, "obj-scope-atomic").await;
    let svc = make_entity(&pool, Some(tenant_id), EntityKind::Service, "svc-obj", None).await;

    let app_id = Uuid::new_v4();
    let app_key = format!("obj-{}", &app_id.to_string()[..8]);

    let group_id = deterministic_object_group_id(Some(tenant_id), "sales");
    let ep_explicit_id = Uuid::new_v4();
    let ep_det_id = deterministic_api_endpoint_id(Some(tenant_id), "orders_ep");
    let role_id = deterministic_role_id(Some(tenant_id), "self_target_role");
    let ra_id = deterministic_role_assignment_id(Some(tenant_id), "svc_self_ra");
    let read_ra_block_id = deterministic_permission_block_id(Some(tenant_id), "read_ra_obj");

    let mut spec = sample_spec(app_id, Some(tenant_id), &app_key);
    spec["api_endpoints"] = json!([
        {
            "id": ep_explicit_id,
            "key": "explicit_ep",
            "name": "Explicit Endpoint",
            "method": "GET",
            "path": format!("/api/custom/{app_key}/explicit"),
            "operation_kind": "query",
            "graphql": "query { resources(kind: \"deal\") { total } }",
            "status": "active"
        },
        {
            "key": "orders_ep",
            "name": "Deterministic Endpoint",
            "method": "POST",
            "path": format!("/api/custom/{app_key}/orders"),
            "operation_kind": "mutation",
            "graphql": "query { resources(kind: \"deal\") { total } }",
            "status": "active"
        }
    ]);
    spec["permission_blocks"] = json!([
        {
            "key": "read_group_obj",
            "scope": { "mode": "object", "object_id": group_id },
            "actions": ["read"],
            "effect": "allow"
        },
        {
            "key": "ep_explicit_obj",
            "scope": { "mode": "object", "object_id": ep_explicit_id },
            "actions": ["read", "execute"],
            "effect": "allow"
        },
        {
            "key": "ep_det_obj",
            "scope": { "mode": "object", "object_id": ep_det_id },
            "actions": ["read", "execute"],
            "effect": "allow"
        },
        {
            "key": "read_role_obj",
            "scope": { "mode": "object", "object_id": role_id },
            "actions": ["read"],
            "effect": "allow"
        },
        {
            "key": "read_ra_obj",
            "scope": { "mode": "object", "object_id": ra_id },
            "actions": ["read"],
            "effect": "allow"
        }
    ]);
    spec["roles"] = json!([
        {
            "key": "member",
            "name": format!("member-{app_key}"),
            "description": "Default member",
            "permission_blocks": ["read_group_obj"]
        },
        {
            "key": "self_target_role",
            "name": format!("self-target-{app_key}"),
            "description": "Role referencing blocks targeting itself and its own assignment",
            "permission_blocks": [
                "read_group_obj",
                "ep_explicit_obj",
                "ep_det_obj",
                "read_role_obj",
                read_ra_block_id.to_string()
            ]
        }
    ]);
    spec["role_assignments"] = json!([
        {
            "key": "svc_self_ra",
            "subject_kind": "entity",
            "subject_id": svc.id,
            "role": "self_target_role"
        }
    ]);

    let plan_resp = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": spec } }),
        ))
        .await;
    assert!(plan_resp.errors.is_empty(), "{:?}", plan_resp.errors);
    let plan_data = &plan_resp.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(plan_data["compatible"], true, "{plan_data}");
    assert_eq!(plan_data["blocked"], 0, "{plan_data}");
    assert!(plan_data["creates"].as_i64().unwrap() >= 10, "{plan_data}");

    let apply_resp = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec } }),
        ))
        .await;
    assert!(apply_resp.errors.is_empty(), "{:?}", apply_resp.errors);
    let apply_data = &apply_resp.data.into_json().unwrap()["applyAppSpec"];
    assert_eq!(apply_data["revision"], 1);
    assert_eq!(apply_data["plan"]["compatible"], true);

    let check_authz = |action: &'static str, object_kind: &'static str, object_id: Uuid| {
        let schema = &schema;
        let subject_id = svc.id;
        async move {
            let resp = schema
                .execute(gql(
                    common::admin_id(),
                    r#"mutation($input: AuthzCheckInput!) {
                        authzCheck(input: $input) { allowed }
                    }"#,
                    json!({
                        "input": {
                            "subjectId": subject_id,
                            "action": action,
                            "objectKind": object_kind,
                            "objectId": object_id
                        }
                    }),
                ))
                .await;
            assert!(resp.errors.is_empty(), "{:?}", resp.errors);
            resp.data.into_json().unwrap()["authzCheck"]["allowed"]
                .as_bool()
                .unwrap()
        }
    };

    assert!(check_authz("read", "group", group_id).await);
    assert!(check_authz("read", "api_endpoint", ep_explicit_id).await);
    assert!(check_authz("execute", "api_endpoint", ep_explicit_id).await);
    assert!(check_authz("read", "api_endpoint", ep_det_id).await);
    assert!(check_authz("execute", "api_endpoint", ep_det_id).await);
    assert!(check_authz("read", "role", role_id).await);
    assert!(check_authz("read", "policy", ra_id).await);
    assert!(!check_authz("manage", "api_endpoint", ep_explicit_id).await);
    assert!(!check_authz("manage", "policy", ra_id).await);

    // Rev 1 -> Rev 2: update deferred block + role block list referencing block by UUID string.
    let mut spec_v2 = spec.clone();
    spec_v2["permission_blocks"][4]["actions"] = json!(["read", "manage"]);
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
    assert!(check_authz("manage", "policy", ra_id).await);
}

#[tokio::test]
#[ignore]
async fn single_apply_object_scope_negative_and_guardrail_cases() {
    let (pool, _cfg, _state, schema) = fixture().await;
    let tenant_id = make_tenant(&pool, "obj-scope-neg").await;
    let svc = make_entity(&pool, Some(tenant_id), EntityKind::Service, "svc-neg", None).await;

    // Pre-create an API-managed role to collide by name in Case 2b.
    let pre_role_resp = schema
        .execute(gql(
            common::admin_id(),
            r#"mutation($input: CreateRoleInput!) { createRole(input: $input) { id } }"#,
            json!({
                "input": {
                    "tenantId": tenant_id,
                    "name": "existing-api-role",
                    "description": "blocks same-name appspec role"
                }
            }),
        ))
        .await;
    assert!(
        pre_role_resp.errors.is_empty(),
        "{:?}",
        pre_role_resp.errors
    );

    let roles_before = count_table(&pool, "roles").await;
    let blocks_before = count_table(&pool, "permission_blocks").await;
    let ras_before = count_table(&pool, "role_assignments").await;
    let eps_before = count_table(&pool, "api_endpoints").await;

    // 1. Inapplicable action (`execute`) on forward-declared role and role_assignment.
    let app_a = Uuid::new_v4();
    let key_a = format!("nega-{}", &app_a.to_string()[..8]);
    let role_a_id = deterministic_role_id(Some(tenant_id), "target_role");
    let ra_a_id = deterministic_role_assignment_id(Some(tenant_id), "target_ra");

    let mut spec_inapplicable = sample_spec(app_a, Some(tenant_id), &key_a);
    spec_inapplicable["permission_blocks"] = json!([
        {
            "key": "exec_role",
            "scope": { "mode": "object", "object_id": role_a_id },
            "actions": ["execute"],
            "effect": "allow"
        },
        {
            "key": "exec_ra",
            "scope": { "mode": "object", "object_id": ra_a_id },
            "actions": ["execute"],
            "effect": "allow"
        }
    ]);
    spec_inapplicable["roles"] = json!([
        {
            "key": "member",
            "name": format!("member-{key_a}"),
            "permission_blocks": []
        },
        {
            "key": "target_role",
            "name": format!("target-role-{key_a}"),
            "permission_blocks": ["exec_role", "exec_ra"]
        }
    ]);
    spec_inapplicable["role_assignments"] = json!([
        {
            "key": "target_ra",
            "subject_kind": "entity",
            "subject_id": svc.id,
            "role": "target_role"
        }
    ]);

    let plan_inapp = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": spec_inapplicable } }),
        ))
        .await;
    assert!(plan_inapp.errors.is_empty(), "{:?}", plan_inapp.errors);
    let plan_inapp_data = &plan_inapp.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(plan_inapp_data["compatible"], false, "{plan_inapp_data}");
    let items_inapp = plan_inapp_data["items"].as_array().unwrap();
    for bad_key in ["exec_role", "exec_ra"] {
        let matching: Vec<&Value> = items_inapp
            .iter()
            .filter(|i| i["resourceKind"] == "permission_block" && i["key"] == bad_key)
            .collect();
        assert_eq!(
            matching.len(),
            1,
            "expected single diff item (no duplicate create) for {bad_key}: {items_inapp:?}"
        );
        assert_eq!(matching[0]["action"], "blocked_incompatible");
    }

    let apply_inapp = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_inapplicable } }),
        ))
        .await;
    assert_eq!(error_code(&apply_inapp).as_deref(), Some("CONFLICT"));
    assert_eq!(count_table(&pool, "roles").await, roles_before);
    assert_eq!(count_table(&pool, "permission_blocks").await, blocks_before);
    assert_eq!(count_table(&pool, "role_assignments").await, ras_before);
    assert_eq!(count_table(&pool, "api_endpoints").await, eps_before);

    // 2. Blocked forward targets (`api_endpoint` with invalid method, `role` colliding by name).
    let app_b = Uuid::new_v4();
    let key_b = format!("negb-{}", &app_b.to_string()[..8]);
    let blocked_ep_id = deterministic_api_endpoint_id(Some(tenant_id), "bad_ep");
    let blocked_role_id = deterministic_role_id(Some(tenant_id), "colliding_role");
    let mut spec_blocked_target = sample_spec(app_b, Some(tenant_id), &key_b);
    spec_blocked_target["api_endpoints"] = json!([
        {
            "key": "bad_ep",
            "name": "Bad Method Endpoint",
            "method": "TRACE",
            "path": format!("/api/custom/{key_b}/bad"),
            "operation_kind": "query",
            "graphql": "query { resources(kind: \"deal\") { total } }",
            "status": "active"
        }
    ]);
    spec_blocked_target["permission_blocks"] = json!([
        {
            "key": "block_for_bad_ep",
            "scope": { "mode": "object", "object_id": blocked_ep_id },
            "actions": ["read"],
            "effect": "allow"
        },
        {
            "key": "block_for_bad_role",
            "scope": { "mode": "object", "object_id": blocked_role_id },
            "actions": ["read"],
            "effect": "allow"
        }
    ]);
    spec_blocked_target["roles"] = json!([
        {
            "key": "member",
            "name": format!("member-{key_b}"),
            "permission_blocks": []
        },
        {
            "key": "colliding_role",
            "name": "existing-api-role",
            "permission_blocks": []
        }
    ]);

    let plan_blocked = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": spec_blocked_target } }),
        ))
        .await;
    assert!(plan_blocked.errors.is_empty(), "{:?}", plan_blocked.errors);
    let plan_blocked_data = &plan_blocked.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(
        plan_blocked_data["compatible"], false,
        "{plan_blocked_data}"
    );
    let items_blocked = plan_blocked_data["items"].as_array().unwrap();
    for bad_key in ["block_for_bad_ep", "block_for_bad_role"] {
        let matching: Vec<&Value> = items_blocked
            .iter()
            .filter(|i| i["resourceKind"] == "permission_block" && i["key"] == bad_key)
            .collect();
        assert_eq!(
            matching.len(),
            1,
            "expected single blocked item for {bad_key}: {items_blocked:?}"
        );
        assert_eq!(matching[0]["action"], "blocked_incompatible");
    }

    let apply_blocked = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_blocked_target } }),
        ))
        .await;
    assert_eq!(error_code(&apply_blocked).as_deref(), Some("CONFLICT"));
    assert_eq!(count_table(&pool, "roles").await, roles_before);
    assert_eq!(count_table(&pool, "permission_blocks").await, blocks_before);

    // 3. Guardrail enforcement (`action_assignment_rules`) on deferred RA/block cycle.
    let app_c = Uuid::new_v4();
    let key_c = format!("negc-{}", &app_c.to_string()[..8]);
    let ra_c_id = deterministic_role_assignment_id(Some(tenant_id), "svc_ra_c");
    let ep_c_id = deterministic_api_endpoint_id(Some(tenant_id), "ep_c");

    let mut spec_guardrail = sample_spec(app_c, Some(tenant_id), &key_c);
    spec_guardrail["action_assignment_rules"] = json!([
        {
            "key": "deny_svc_read_policy",
            "entity_kind": "service",
            "action_name": "read",
            "object_kind": "policy",
            "decision": "deny",
            "is_absolute": true
        },
        {
            "key": "deny_svc_exec_ep",
            "entity_kind": "service",
            "action_name": "execute",
            "object_kind": "api_endpoint",
            "decision": "deny",
            "is_absolute": true
        }
    ]);
    spec_guardrail["api_endpoints"] = json!([
        {
            "key": "ep_c",
            "name": "Endpoint C",
            "method": "GET",
            "path": format!("/api/custom/{key_c}/ep"),
            "operation_kind": "query",
            "graphql": "query { resources(kind: \"deal\") { total } }",
            "status": "active"
        }
    ]);
    spec_guardrail["permission_blocks"] = json!([
        {
            "key": "b_ra_c",
            "scope": { "mode": "object", "object_id": ra_c_id },
            "actions": ["read"],
            "effect": "allow"
        },
        {
            "key": "b_ep_c",
            "scope": { "mode": "object", "object_id": ep_c_id },
            "actions": ["execute"],
            "effect": "allow"
        }
    ]);
    spec_guardrail["roles"] = json!([
        {
            "key": "member",
            "name": format!("member-{key_c}"),
            "permission_blocks": []
        },
        {
            "key": "guard_role",
            "name": format!("guard-role-{key_c}"),
            "permission_blocks": ["b_ra_c", "b_ep_c"]
        }
    ]);
    spec_guardrail["role_assignments"] = json!([
        {
            "key": "svc_ra_c",
            "subject_kind": "entity",
            "subject_id": svc.id,
            "role": "guard_role"
        }
    ]);

    let plan_guard = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": spec_guardrail } }),
        ))
        .await;
    assert!(plan_guard.errors.is_empty(), "{:?}", plan_guard.errors);
    let plan_guard_data = &plan_guard.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(plan_guard_data["compatible"], false, "{plan_guard_data}");
    let items_guard = plan_guard_data["items"].as_array().unwrap();
    let ra_items: Vec<&Value> = items_guard
        .iter()
        .filter(|i| i["resourceKind"] == "role_assignment" && i["key"] == "svc_ra_c")
        .collect();
    assert_eq!(
        ra_items.len(),
        1,
        "expected single blocked role_assignment item (no duplicate create): {items_guard:?}"
    );
    assert_eq!(ra_items[0]["action"], "blocked_incompatible");

    let apply_guard = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_guardrail } }),
        ))
        .await;
    assert_eq!(error_code(&apply_guard).as_deref(), Some("CONFLICT"));
    assert_eq!(count_table(&pool, "roles").await, roles_before);
    assert_eq!(count_table(&pool, "permission_blocks").await, blocks_before);
    assert_eq!(count_table(&pool, "role_assignments").await, ras_before);
    assert_eq!(count_table(&pool, "api_endpoints").await, eps_before);

    // 4. Update-path guardrail enforcement (`deferred_role_guardrails`):
    //    Apply rev 1 without deny rule, then rev 2 updates existing AppSpec-managed role
    //    to link a forward-declared block targeting a newly declared role_assignment while
    //    adding a deny rule on `policy`.
    let mut spec_v1 = sample_spec(app_c, Some(tenant_id), &key_c);
    spec_v1["permission_blocks"] = json!([
        {
            "key": "deal_create",
            "scope": {
                "mode": "object_type",
                "object_kind": "resource",
                "object_type": "resource:deal"
            },
            "actions": ["create"],
            "effect": "allow"
        }
    ]);
    spec_v1["roles"] = json!([
        {
            "key": "member",
            "name": format!("member-{key_c}"),
            "permission_blocks": ["deal_create"]
        },
        {
            "key": "upd_guard_role",
            "name": format!("upd-guard-role-{key_c}"),
            "permission_blocks": ["deal_create"]
        }
    ]);
    spec_v1["role_assignments"] = json!([
        {
            "key": "svc_ra_existing",
            "subject_kind": "entity",
            "subject_id": svc.id,
            "role": "upd_guard_role"
        }
    ]);
    let apply_v1 = schema
        .execute(gql(
            common::admin_id(),
            APPLY_MUT,
            json!({ "input": { "requestId": Uuid::new_v4(), "spec": spec_v1 } }),
        ))
        .await;
    assert!(apply_v1.errors.is_empty(), "{:?}", apply_v1.errors);

    let ra_new_id = deterministic_role_assignment_id(Some(tenant_id), "svc_ra_new");
    let mut spec_v2 = spec_v1.clone();
    spec_v2["action_assignment_rules"] = json!([
        {
            "key": "deny_svc_read_policy_v2",
            "entity_kind": "service",
            "action_name": "read",
            "object_kind": "policy",
            "decision": "deny",
            "is_absolute": true
        }
    ]);
    spec_v2["permission_blocks"] = json!([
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
            "key": "b_ra_new",
            "scope": { "mode": "object", "object_id": ra_new_id },
            "actions": ["read"],
            "effect": "allow"
        }
    ]);
    spec_v2["roles"] = json!([
        {
            "key": "member",
            "name": format!("member-{key_c}"),
            "permission_blocks": ["deal_create"]
        },
        {
            "key": "upd_guard_role",
            "name": format!("upd-guard-role-{key_c}"),
            "permission_blocks": ["deal_create", "b_ra_new"]
        }
    ]);
    spec_v2["role_assignments"] = json!([
        {
            "key": "svc_ra_existing",
            "subject_kind": "entity",
            "subject_id": svc.id,
            "role": "upd_guard_role"
        },
        {
            "key": "svc_ra_new",
            "subject_kind": "entity",
            "subject_id": svc.id,
            "role": "upd_guard_role"
        }
    ]);

    let plan_v2 = schema
        .execute(gql(
            common::admin_id(),
            PLAN_MUT,
            json!({ "input": { "spec": spec_v2, "expectedRevision": 1 } }),
        ))
        .await;
    assert!(plan_v2.errors.is_empty(), "{:?}", plan_v2.errors);
    let plan_v2_data = &plan_v2.data.into_json().unwrap()["planAppSpec"];
    assert_eq!(plan_v2_data["compatible"], false, "{plan_v2_data}");
    let items_v2 = plan_v2_data["items"].as_array().unwrap();
    let role_v2_items: Vec<&Value> = items_v2
        .iter()
        .filter(|i| i["resourceKind"] == "role" && i["key"] == "upd_guard_role")
        .collect();
    assert_eq!(
        role_v2_items.len(),
        1,
        "expected single blocked role item on update guardrail: {items_v2:?}"
    );
    assert_eq!(role_v2_items[0]["action"], "blocked_incompatible");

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
    assert_eq!(error_code(&apply_v2).as_deref(), Some("CONFLICT"));
}
