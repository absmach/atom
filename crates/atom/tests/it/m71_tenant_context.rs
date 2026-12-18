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
