//! The check API in Proton's shape: may a subject do an action on a record
//! of the app's model, in a tenant? The app's Cedar rules answer, for the
//! caller itself or, given `check_access`, on behalf of another.

use crate::common;

use async_graphql::Request;
use atom::db::Database;
use atom::{
    auth::AuthContext,
    config::Config,
    graphql::{build_schema, AtomSchema},
    keys::{ActiveKeys, LoadedKey},
    models::tenant::CreateTenant,
    state::AppState,
    tenants::repo::create_tenant,
};
use serde_json::Value;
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

fn as_caller(entity_id: Uuid, query: impl Into<String>) -> Request {
    Request::new(query).data(AuthContext {
        entity_id,
        ..Default::default()
    })
}

async fn human(pool: &Database, tenant: Option<Uuid>) -> Uuid {
    let id = Uuid::new_v4();
    common::db::query(
        "INSERT INTO entities (id, kind, name, status, tenant_id) VALUES ($1, 'human', $2, 'active', $3)",
    )
    .bind(id)
    .bind(format!("m66-{id}"))
    .bind(tenant)
    .execute(pool)
    .await
    .expect("insert human");
    id
}

/// A tenant `ada` created, and so administers; `bob` is a plain member.
async fn tenant_with_people(pool: &Database) -> (Uuid, Uuid, Uuid) {
    let ada = human(pool, None).await;
    let tenant = create_tenant(
        pool,
        CreateTenant {
            id: None,
            name: format!("m66-{}", Uuid::new_v4()),
            alias: None,
            tags: vec![],
            attributes: Value::Null,
        },
        Some(ada),
    )
    .await
    .expect("create tenant")
    .id;
    let bob = human(pool, Some(tenant)).await;
    common::make_tenant_member(pool, bob, tenant).await;
    (tenant, ada, bob)
}

/// `authzCheck` as `caller`: the answer, or the error code.
async fn check(
    schema: &AtomSchema,
    caller: Uuid,
    subject: Uuid,
    model: &str,
    id: Uuid,
    action: &str,
    tenant: Option<Uuid>,
) -> Result<bool, String> {
    let tenant = tenant
        .map(|t| format!(r#", tenantId: "{t}""#))
        .unwrap_or_default();
    let query = format!(
        r#"mutation {{ authzCheck(input: {{ subjectId: "{subject}", model: "{model}", id: "{id}", action: "{action}"{tenant} }}) {{ allowed reason }} }}"#
    );
    let response = schema.execute(as_caller(caller, query)).await;
    if let Some(error) = response.errors.first() {
        return Err(error
            .extensions
            .as_ref()
            .and_then(|e| e.get("code"))
            .map(|c| c.to_string())
            .unwrap_or_else(|| error.message.clone()));
    }
    let data = response.data.into_json().expect("json");
    Ok(data["authzCheck"]["allowed"].as_bool().expect("allowed"))
}

#[tokio::test]
#[ignore]
async fn the_apps_rules_answer_checks_for_the_caller_and_on_behalf_of_others() {
    let pool = common::pool().await;
    let schema = build_schema(state(pool.clone()));
    let (tenant, ada, bob) = tenant_with_people(&pool).await;
    let outsider = human(&pool, None).await;
    let t = Some(tenant);

    // For itself: a member reads its tenant and may not update it; its admin may.
    assert_eq!(
        check(&schema, bob, bob, "Tenant", tenant, "read", t).await,
        Ok(true)
    );
    assert_eq!(
        check(&schema, bob, bob, "Tenant", tenant, "update", t).await,
        Ok(false)
    );
    assert_eq!(
        check(&schema, ada, ada, "Tenant", tenant, "update", t).await,
        Ok(true)
    );
    // A global caller must name the tenant for a tenant-only model.
    assert!(check(&schema, ada, ada, "Tenant", tenant, "update", None)
        .await
        .is_err_and(|code| code.contains("BAD_REQUEST")));

    // On behalf of another: the tenant's admin may ask about its member;
    // the member may not ask about its admin, nor an outsider about anyone.
    assert_eq!(
        check(&schema, ada, bob, "Tenant", tenant, "update", t).await,
        Ok(false)
    );
    assert_eq!(
        check(&schema, ada, bob, "Tenant", tenant, "read", t).await,
        Ok(true)
    );
    for (caller, subject) in [(bob, ada), (outsider, bob)] {
        let refused = check(&schema, caller, subject, "Tenant", tenant, "read", t).await;
        assert!(
            refused
                .as_ref()
                .is_err_and(|code| code.contains("FORBIDDEN")),
            "{refused:?}"
        );
    }

    // What the app has no model or action of is a bad request.
    for (model, action) in [("Resource", "read"), ("Tenant", "publish")] {
        let refused = check(&schema, ada, ada, model, tenant, action, t).await;
        assert!(
            refused
                .as_ref()
                .is_err_and(|code| code.contains("BAD_REQUEST")),
            "{model} {action}: {refused:?}"
        );
    }

    // In bulk, in order.
    let bulk = format!(
        r#"mutation {{ authzBulkCheck(input: [
            {{ subjectId: "{bob}", model: "Tenant", id: "{tenant}", action: "read", tenantId: "{tenant}" }},
            {{ subjectId: "{bob}", model: "Tenant", id: "{tenant}", action: "update", tenantId: "{tenant}" }}
        ]) {{ allowed }} }}"#
    );
    let response = schema.execute(as_caller(bob, bulk)).await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let data = response.data.into_json().expect("json");
    let answers: Vec<bool> = data["authzBulkCheck"]
        .as_array()
        .expect("list")
        .iter()
        .map(|a| a["allowed"].as_bool().expect("allowed"))
        .collect();
    assert_eq!(answers, [true, false]);

    // Each check of a bulk request is in its own tenant.
    let (other, _, _) = tenant_with_people(&pool).await;
    let bulk = format!(
        r#"mutation {{ authzBulkCheck(input: [
            {{ subjectId: "{ada}", model: "Tenant", id: "{tenant}", action: "update", tenantId: "{tenant}" }},
            {{ subjectId: "{ada}", model: "Tenant", id: "{other}", action: "update", tenantId: "{other}" }}
        ]) {{ allowed }} }}"#
    );
    let response = schema.execute(as_caller(ada, bulk)).await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let data = response.data.into_json().expect("json");
    let answers: Vec<bool> = data["authzBulkCheck"]
        .as_array()
        .expect("list")
        .iter()
        .map(|a| a["allowed"].as_bool().expect("allowed"))
        .collect();
    assert_eq!(answers, [true, false]);

    // Several people in one request, each with their own rights; one that is
    // not there may do nothing.
    let input = |subject: Uuid, action: &str| {
        format!(
            r#"{{ subjectId: "{subject}", model: "Tenant", id: "{tenant}", action: "{action}", tenantId: "{tenant}" }}"#
        )
    };
    let bulk = |inputs: &[String]| {
        format!(
            "mutation {{ authzBulkCheck(input: [{}]) {{ allowed }} }}",
            inputs.join(", ")
        )
    };
    let nobody = Uuid::new_v4();
    let of = [
        input(bob, "update"),
        input(ada, "update"),
        input(nobody, "read"),
        input(bob, "read"),
        input(ada, "read"),
    ];
    let response = schema.execute(as_caller(ada, bulk(&of))).await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let data = response.data.into_json().expect("json");
    let answers: Vec<_> = data["authzBulkCheck"]
        .as_array()
        .expect("list")
        .iter()
        .map(|a| a["allowed"].as_bool().expect("allowed"))
        .collect();
    assert_eq!(answers, [false, true, false, true, true]);

    // One that may not be asked, or that the app has no action for, fails all
    // of them before any is answered: no refusal of the others is audited.
    let audited = || async {
        let n: i64 = common::db::query_scalar(
            "SELECT COUNT(*) FROM audit_logs WHERE event = 'authz.check' AND tenant_id = $1",
        )
        .bind(tenant)
        .fetch_one(&pool)
        .await
        .expect("audit");
        n
    };
    let before = audited().await;
    for last in [input(ada, "read"), input(bob, "publish")] {
        let of = [input(bob, "update"), last];
        let response = schema.execute(as_caller(bob, bulk(&of))).await;
        assert!(!response.errors.is_empty(), "{of:?}");
    }
    assert_eq!(audited().await, before);
}

#[tokio::test]
#[ignore]
async fn explanations_name_each_step_of_the_rule() {
    let pool = common::pool().await;
    let schema = build_schema(state(pool.clone()));
    let (tenant, _ada, bob) = tenant_with_people(&pool).await;
    let explain = format!(
        r#"mutation {{ authzExplain(input: {{ subjectId: "{bob}", model: "Tenant", id: "{tenant}", action: "update", tenantId: "{tenant}" }}) {{ allowed steps {{ kind rule holds }} }} }}"#
    );

    // Only who may run the platform explains.
    let refused = schema.execute(as_caller(bob, explain.clone())).await;
    assert!(!refused.errors.is_empty());

    let response = schema
        .execute(as_caller(atom::config::ADMIN_ENTITY_ID, explain))
        .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let data = response.data.into_json().expect("json");
    let explained = &data["authzExplain"];
    assert_eq!(explained["allowed"], false);
    let steps = explained["steps"].as_array().expect("steps");
    assert!(
        steps
            .iter()
            .any(|s| s["kind"] == "guard" && s["holds"] == true),
        "bob is in the tenant: {steps:?}"
    );
    assert!(
        steps.iter().any(|s| s["kind"] == "allow"),
        "the rule's allows are listed: {steps:?}"
    );
    assert!(
        steps
            .iter()
            .filter(|s| s["kind"] == "allow")
            .all(|s| s["holds"] == false),
        "no allow holds for a plain member: {steps:?}"
    );
}

#[tokio::test]
#[ignore]
async fn authorized_object_ids_lists_the_records_a_subject_may_act_on() {
    let pool = common::pool().await;
    let schema = build_schema(state(pool.clone()));
    let (tenant, ada, bob) = tenant_with_people(&pool).await;
    let list = |subject: Uuid, action: &str| {
        format!(
            r#"{{ authorizedObjectIds(input: {{ subjectId: "{subject}", model: "Human", action: "{action}", tenantId: "{tenant}", limit: 100 }}) {{ ids nextAfter }} }}"#
        )
    };
    let ids = |data: Value| -> Vec<String> {
        data["authorizedObjectIds"]["ids"]
            .as_array()
            .expect("ids")
            .iter()
            .map(|id| id.as_str().expect("id").to_string())
            .collect()
    };

    // The tenant's admin reads and updates its member.
    for action in ["read", "update"] {
        let response = schema.execute(as_caller(ada, list(ada, action))).await;
        assert!(response.errors.is_empty(), "{:?}", response.errors);
        let found = ids(response.data.into_json().expect("json"));
        assert!(found.contains(&bob.to_string()), "{action}: {found:?}");
    }

    // A plain member may not update the admin, nor ask on the admin's behalf.
    let response = schema.execute(as_caller(bob, list(bob, "update"))).await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let found = ids(response.data.into_json().expect("json"));
    assert!(!found.contains(&ada.to_string()), "{found:?}");
    let refused = schema.execute(as_caller(bob, list(ada, "read"))).await;
    assert!(!refused.errors.is_empty());

    // However many records the subject reads before the ones it may act on,
    // pages are full until the last. Bob sees every device, and operates three.
    let mut devices = Vec::new();
    for _ in 0..40 {
        let id = Uuid::new_v4();
        common::db::query(
            "INSERT INTO entities (id, kind, name, status, tenant_id) VALUES ($1, 'device', $2, 'active', $3)",
        )
        .bind(id)
        .bind(format!("m66-{id}"))
        .bind(tenant)
        .execute(&pool)
        .await
        .expect("insert device");
        devices.push(id);
    }
    devices.sort();
    let operated = [devices[1], devices[38], devices[39]];
    let mut grants = vec![("device_viewer", "Tenant", tenant)];
    grants.extend(operated.map(|id| ("device_operator", "Device", id)));
    for (template, model, id) in grants {
        common::db::query(
            r#"INSERT INTO grants (tenant_id, "grant", principal_kind, principal_id, resource_type, resource_id)
               VALUES ($1, $2, 'human', $3, $4, $5)"#,
        )
        .bind(tenant)
        .bind(template)
        .bind(bob)
        .bind(model)
        .bind(id)
        .execute(&pool)
        .await
        .expect("grant");
    }
    let walk = |action: &'static str| {
        let schema = &schema;
        async move {
            let (mut pages, mut after) = (Vec::new(), String::new());
            loop {
                let query = format!(
                    r#"{{ authorizedObjectIds(input: {{ subjectId: "{bob}", model: "Device", action: "{action}", tenantId: "{tenant}", limit: 2{after} }}) {{ ids nextAfter }} }}"#
                );
                let response = schema.execute(as_caller(bob, query)).await;
                assert!(response.errors.is_empty(), "{:?}", response.errors);
                let data = response.data.into_json().expect("json");
                let next = data["authorizedObjectIds"]["nextAfter"].clone();
                let page: Vec<Uuid> =
                    serde_json::from_value(data["authorizedObjectIds"]["ids"].clone())
                        .expect("ids");
                pages.push(page);
                match next.as_str() {
                    Some(next) => after = format!(r#", after: "{next}""#),
                    None => return pages,
                }
            }
        }
    };
    assert_eq!(
        walk("update").await,
        [operated[..2].to_vec(), operated[2..].to_vec()]
    );
    assert_eq!(walk("read").await.concat(), devices);
}
