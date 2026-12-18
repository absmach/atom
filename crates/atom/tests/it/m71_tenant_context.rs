//! Every app operation runs in one tenant: the one the request names, or
//! the caller's own when it belongs to one. A person in two marketplaces
//! acts in each with that marketplace's roles only; a request with no tenant
//! for a model inside one is refused, as is one naming a tenant other than
//! the caller's own. On the booking example, PostgreSQL and SQLite.

use std::path::Path;

use axum::http::{Method, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::common::{app::World, db::query};

/// Atom's database, on the booking example. The app is the process's: these
/// tests run in one of their own, as `main.rs` says.
async fn pool() -> atom::db::Database {
    static APP: std::sync::Once = std::sync::Once::new();
    APP.call_once(|| {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/proton-app");
        std::env::set_var(atom_app::APP_DIR, &dir);
        let app = atom_app::atom_project().unwrap_or_else(|e| panic!("{e}"));
        assert!(
            app.schema().models.contains_key("Business"),
            "run this module on its own: another app is loaded"
        );
    });
    crate::common::pool().await
}

async fn post(w: &World, token: &str, path: &str, body: Value) -> (StatusCode, Value) {
    w.send(Method::POST, path, token, Some(body)).await
}

fn business(slug: &str, owner: Uuid) -> Value {
    json!({ "owner": owner, "slug": slug, "name": slug, "category": "hairdresser" })
}

/// The ids listed of `model` in `tenant`.
async fn listed(w: &World, token: &str, tenant: Uuid, model: &str) -> Vec<String> {
    let body = json!({ "tenant_id": tenant, "model": model, "total": true });
    let (status, page) = post(w, token, "/app/list", body).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let ids: Vec<String> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(page["total"], json!(ids.len()), "{page}");
    ids
}

#[tokio::test]
#[ignore]
async fn one_person_acts_in_each_marketplace_with_its_roles_only() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let (a, b) = (w.tenant("A").await, w.tenant("B").await);
    // Mia runs a business in A and is only a guest in B; Ivo runs one in B.
    let (mia, mia_t) = w.person("mia").await;
    let (ivo, ivo_t) = w.person("ivo").await;
    w.join(a, mia, "provider").await;
    w.join(b, mia, "member").await;
    w.join(b, ivo, "provider").await;

    // Created without naming its marketplace: the request's.
    let create = |tenant: Uuid, values: Value| json!({ "tenant_id": tenant, "model": "Business", "values": values });
    let (status, made) = post(&w, &mia_t, "/app/create", create(a, business("mia-a", mia))).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let mia_a = made["id"].as_str().unwrap().to_string();
    // A guest in B may not open a business there.
    let (status, made) = post(&w, &mia_t, "/app/create", create(b, business("mia-b", mia))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{made}");
    let (status, made) = post(&w, &ivo_t, "/app/create", create(b, business("ivo-b", ivo))).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let ivo_b = made["id"].as_str().unwrap().to_string();

    // Each marketplace lists its own, counted alike.
    assert_eq!(listed(&w, &mia_t, a, "Business").await, vec![mia_a.clone()]);
    assert_eq!(listed(&w, &mia_t, b, "Business").await, vec![ivo_b.clone()]);

    // B's record is not reachable through A, by check, explanation or write.
    for (tenant, id, allowed) in [(a, &ivo_b, false), (b, &ivo_b, true), (b, &mia_a, false)] {
        let body = json!({ "tenant_id": tenant, "model": "Business", "id": id, "action": "read" });
        for path in ["/app/check", "/app/explain"] {
            let (status, answer) = post(&w, &mia_t, path, body.clone()).await;
            assert_eq!(status, StatusCode::OK, "{path}: {answer}");
            assert_eq!(answer["allowed"], allowed, "{path} {tenant} {id}: {answer}");
        }
    }
    let rename = |tenant: Uuid, id: &str| json!({ "tenant_id": tenant, "model": "Business", "id": id, "values": { "name": "x" } });
    let (status, answer) = post(&w, &ivo_t, "/app/update", rename(a, &ivo_b)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    let (status, answer) = post(&w, &ivo_t, "/app/update", rename(b, &ivo_b)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    // What happened is recorded in the marketplace it happened in.
    let (in_b,): (i64,) = crate::common::db::query_as(
        "SELECT count(*) FROM audit_logs WHERE tenant_id = $1 AND event = 'app.record.update'",
        "SELECT count(*) FROM audit_logs WHERE tenant_id = ?1 AND event = 'app.record.update'",
    )
    .bind(b)
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(in_b >= 1, "the update in B is audited in B");
}

#[tokio::test]
#[ignore]
async fn a_request_without_its_tenant_or_with_another_is_refused() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let (a, b) = (w.tenant("A").await, w.tenant("B").await);
    let (mia, mia_t) = w.person("mia").await;
    w.join(a, mia, "provider").await;
    w.join(b, mia, "provider").await;

    // Mia belongs to no marketplace of her own: one must be named.
    let body = json!({ "model": "Business" });
    for path in ["/app/list", "/app/create"] {
        let mut body = body.clone();
        if path == "/app/create" {
            body["values"] = business("nowhere", mia);
        }
        let (status, answer) = post(&w, &mia_t, path, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {answer}");
    }

    // Dee belongs to A: she acts there without naming it, and nowhere else.
    let (dee, _, email) = w.person_and_email("dee").await;
    query(
        "UPDATE human SET tenant_id = $1 WHERE id = $2",
        "UPDATE human SET tenant_id = ?1 WHERE id = ?2",
    )
    .bind(a)
    .bind(dee)
    .execute(&db)
    .await
    .unwrap();
    w.join(a, dee, "provider").await;
    w.join(b, dee, "provider").await;
    let (status, dee_t) = w.sign_in(&email, World::PASSWORD).await;
    assert_eq!(status, StatusCode::OK);
    let dee_t = dee_t.expect("token");
    let (status, answer) = post(&w, &dee_t, "/app/list", json!({ "model": "Business" })).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let body = json!({ "tenant_id": b, "model": "Business" });
    let (status, answer) = post(&w, &dee_t, "/app/list", body).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");

    for (tenant, expected) in [
        (None, StatusCode::OK),
        (Some(a), StatusCode::OK),
        (Some(b), StatusCode::FORBIDDEN),
    ] {
        let mut body = json!({"tenant_id":tenant,"model":"Marketplace","action":"read","id":a});
        for path in ["/app/check", "/authz/check"] {
            if path == "/authz/check" {
                body["subject_id"] = json!(dee);
            }
            let (status, answer) = post(&w, &dee_t, path, body.clone()).await;
            assert_eq!(status, expected, "{path} {answer}");
            if status == StatusCode::OK {
                assert_eq!(answer["allowed"], true, "{path} {answer}");
            }
        }
    }
}

/// Whether `token`'s caller may update the booking `id`, asked in `tenant`.
async fn updates(w: &World, token: &str, tenant: Uuid, id: Uuid) -> bool {
    let body = json!({ "tenant_id": tenant, "model": "Booking", "id": id, "action": "update" });
    let (status, answer) = post(w, token, "/app/check", body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    answer["allowed"].as_bool().expect("allowed")
}

/// How many `event` outbox rows of `outcome` `tenant` holds.
async fn events(db: &atom::db::Database, tenant: Uuid, event: &str, outcome: &str) -> i64 {
    let (n,): (i64,) = crate::common::db::query_as(
        "SELECT count(*) FROM event_outbox WHERE tenant_id = $1 AND event = $2 AND payload->>'outcome' = $3",
        "SELECT count(*) FROM event_outbox WHERE tenant_id = ?1 AND event = ?2 AND payload->>'outcome' = ?3",
    )
    .bind(tenant)
    .bind(event)
    .bind(outcome)
    .fetch_one(db)
    .await
    .unwrap();
    n
}

#[tokio::test]
#[ignore]
async fn sharing_events_and_suspension_stay_in_their_marketplace() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let (a, b) = (w.tenant("A").await, w.tenant("B").await);
    let (mia, mia_t) = w.person("mia").await;
    let (ivo, ivo_t) = w.person("ivo").await;
    w.join(a, mia, "provider").await;
    w.join(b, mia, "member").await;
    w.join(a, ivo, "member").await;
    w.join(b, ivo, "provider").await;

    // Mia's business in A takes a booking; Ivo's in B.
    let create = |tenant: Uuid, values: Value| json!({ "tenant_id": tenant, "model": "Business", "values": values });
    let (_, made) = post(&w, &mia_t, "/app/create", create(a, business("mia-a", mia))).await;
    let mia_a: Uuid = made["id"].as_str().unwrap().parse().unwrap();
    let (_, made) = post(&w, &ivo_t, "/app/create", create(b, business("ivo-b", ivo))).await;
    let ivo_b = made["id"].as_str().unwrap().to_string();
    let (service, booking) = (Uuid::new_v4(), Uuid::new_v4());
    query(
        "INSERT INTO service (id, marketplace_id, business_id, name, category, price, duration) VALUES ($1, $2, $3, 'cut', 'barber', 1000, 1800)",
        "INSERT INTO service (id, marketplace_id, business_id, name, category, price, duration) VALUES (?1, ?2, ?3, 'cut', 'barber', 1000, 1800)",
    )
    .bind(service)
    .bind(a)
    .bind(mia_a)
    .execute(&db)
    .await
    .unwrap();
    query(
        "INSERT INTO booking (id, marketplace_id, business_id, service_id, customer_id, starts_at, ends_at, contact_name, contact_email, created_at) VALUES ($1, $2, $3, $4, $5, 10, 20, 'Mia', 'mia@example.org', 1)",
        "INSERT INTO booking (id, marketplace_id, business_id, service_id, customer_id, starts_at, ends_at, contact_name, contact_email, created_at) VALUES (?1, ?2, ?3, ?4, ?5, 10, 20, 'Mia', 'mia@example.org', 1)",
    )
    .bind(booking)
    .bind(a)
    .bind(mia_a)
    .bind(service)
    .bind(mia)
    .execute(&db)
    .await
    .unwrap();

    // Both marketplaces at once, many times over: each answers with its own.
    for _ in 0..10 {
        let (in_a, in_b) = tokio::join!(
            listed(&w, &mia_t, a, "Business"),
            listed(&w, &mia_t, b, "Business")
        );
        assert_eq!((in_a, in_b), (vec![mia_a.to_string()], vec![ivo_b.clone()]));
    }

    // Shared in A, Ivo may update the booking there only. Named from B, the
    // booking is out of reach to share or to take back.
    let staff = |tenant: Uuid| json!({ "tenant_id": tenant, "template": "staff", "principal": { "type": "human", "id": ivo }, "resource": { "type": "Booking", "id": booking } });
    assert!(!updates(&w, &ivo_t, a, booking).await);
    let (status, answer) = w.grant(&mia_t, staff(b)).await;
    assert!(status.is_client_error(), "{status} {answer}");
    let (status, answer) = w.grant(&mia_t, staff(a)).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let grant = answer["id"].as_str().unwrap().to_string();
    assert!(updates(&w, &ivo_t, a, booking).await);
    assert!(!updates(&w, &ivo_t, b, booking).await);
    let revoke = |tenant: Uuid| format!("/app/grants/{grant}?tenant_id={tenant}");
    let (status, answer) = w.send(Method::DELETE, &revoke(b), &mia_t, None).await;
    assert!(status.is_client_error(), "{status} {answer}");
    assert!(updates(&w, &ivo_t, a, booking).await, "revoked from B");
    let (status, answer) = w.send(Method::DELETE, &revoke(a), &mia_t, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
    assert!(!updates(&w, &ivo_t, a, booking).await);

    // The grant and its revocation are A's events; nothing of them went to B.
    for event in ["app.grant", "app.revoke"] {
        assert_eq!(events(&db, a, event, "allow").await, 1, "{event} in A");
        assert_eq!(events(&db, b, event, "allow").await, 0, "{event} in B");
    }

    // Suspended in A, Mia is an outsider there, as one who never joined:
    // her lists and writes are refused. B goes on as before.
    query(
        "UPDATE tenant_memberships SET status = 'suspended' WHERE tenant_id = $1 AND principal_id = $2",
        "UPDATE tenant_memberships SET status = 'suspended' WHERE tenant_id = ?1 AND principal_id = ?2",
    )
    .bind(a)
    .bind(mia)
    .execute(&db)
    .await
    .unwrap();
    for total in [false, true] {
        let body = json!({ "tenant_id": a, "model": "Business", "total": total });
        let (status, answer) = post(&w, &mia_t, "/app/list", body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    }
    let rename =
        json!({ "tenant_id": a, "model": "Business", "id": mia_a, "values": { "name": "x" } });
    let (status, answer) = post(&w, &mia_t, "/app/update", rename).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(listed(&w, &mia_t, b, "Business").await, vec![ivo_b]);
}

#[tokio::test]
#[ignore]
async fn app_snapshots_need_only_one_connection() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let tenant = w.tenant("snapshot").await;
    let (owner, _) = w.person("owner").await;
    w.join(tenant, owner, "provider").await;
    let db = db
        .with_max_connections(1, &atom::config::Config::for_tests().db_pool)
        .await
        .unwrap();
    let app = atom_app::atom_project().unwrap();
    let values =
        atom_app::write_values(business("single-pool", owner).as_object().unwrap()).unwrap();
    let query = serde_json::from_value(json!({"model": "Business"})).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        let (id, tx) = app
            .create(&db, owner, Some(tenant), "Business", &values)
            .await
            .unwrap()
            .unwrap();
        tx.commit().await.unwrap();
        let (rows, total) = app
            .page(&db, owner.into(), Some(tenant), &query, true)
            .await
            .unwrap();
        assert_eq!(total, Some(1));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], json!(id));
        assert!(app
            .check(&db, owner, Some(tenant), "Business", id, "read")
            .await
            .unwrap());
    })
    .await
    .expect("an operation must not borrow a second pool connection");
}

#[tokio::test]
#[ignore]
async fn app_records_share_scope_and_results_across_all_three_apis() {
    let db = pool().await;
    let w = World::start(db).await;
    let tenant = w.tenant("operations").await;
    let (owner, token) = w.person("owner").await;
    w.join(tenant, owner, "provider").await;
    let (outsider, other_token) = w.person("outsider").await;
    w.join(w.tenant("other").await, outsider, "provider").await;

    let create = json!({
        "query": "mutation($input: JSON!) { appCreate(input: $input) }",
        "variables": {"input": {
            "tenant_id": tenant, "model": "Business", "values": business("shared", owner)
        }}
    });
    let (_, created) = post(&w, &token, "/graphql", create).await;
    assert!(created["errors"].is_null(), "{created}");
    let id = created["data"]["appCreate"]["id"].as_str().unwrap();
    let rpc = |tool: &str, input: Value| {
        json!({
            "jsonrpc":"2.0", "id":1, "method":"tools/call",
            "params":{"name":tool,"arguments":input}
        })
    };
    let change = json!({"tenant_id":tenant,"model":"Business","id":id,"values":{"name":"Updated"}});
    let (_, updated) = post(&w, &token, "/mcp", rpc("app_update", change)).await;
    assert_eq!(
        updated["result"]["structuredContent"]["id"], id,
        "{updated}"
    );

    let list = json!({"tenant_id":tenant,"model":"Business","total":true,"limit":1});
    let gql = json!({"query":"query($input: JSON!) { appList(input: $input) }","variables":{"input":list}});
    for (caller, allowed) in [(&token, true), (&other_token, false)] {
        let (status, rest) = post(&w, caller, "/app/list", list.clone()).await;
        let (_, graphql) = post(&w, caller, "/graphql", gql.clone()).await;
        let (_, mcp) = post(&w, caller, "/mcp", rpc("app_list", list.clone())).await;
        if allowed {
            assert_eq!(status, StatusCode::OK);
            assert_eq!(rest["items"][0]["name"], "Updated");
            assert_eq!(rest["total"], 1);
            assert_eq!(graphql["data"]["appList"], rest);
            assert_eq!(mcp["result"]["structuredContent"], rest);
        } else {
            assert_eq!(status, StatusCode::FORBIDDEN);
            assert_eq!(graphql["errors"][0]["extensions"]["code"], "FORBIDDEN");
            assert_eq!(mcp["result"]["isError"], true);
            assert!(mcp["result"]["structuredContent"].is_null());
        }
    }
}
