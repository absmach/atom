//! An update must leave a record its update rule still allows, as Proton's
//! row-level security has it (`USING … WITH CHECK`), on the booking example:
//! time off whose end comes before its start is refused, and so is an update
//! that takes the record out of the editor's own reach. On PostgreSQL and
//! SQLite.

use std::path::Path;

use axum::http::{Method, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::common::app::World;

/// Atom's database, on the booking example. The app is the process's: these
/// tests run in one of their own, as `main.rs` says.
async fn pool() -> atom::db::Database {
    static APP: std::sync::Once = std::sync::Once::new();
    APP.call_once(|| {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/proton-app");
        std::env::set_var(atom_app::APP_DIR, &dir);
        let app = atom_app::atom_project().unwrap_or_else(|e| panic!("{e}"));
        assert!(
            app.schema().models.contains_key("TimeOff"),
            "run this module on its own: another app is loaded"
        );
    });
    crate::common::pool().await
}

async fn post(w: &World, token: &str, path: &str, body: Value) -> (StatusCode, Value) {
    w.send(Method::POST, path, token, Some(body)).await
}

async fn create(w: &World, token: &str, tenant: Uuid, model: &str, values: Value) -> Uuid {
    let body = json!({ "tenant_id": tenant, "model": model, "values": values });
    let (status, body) = post(w, token, "/app/create", body).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    body["id"].as_str().expect("id").parse().expect("uuid")
}

#[tokio::test]
#[ignore]
async fn an_update_leaves_a_record_its_rule_still_allows() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let market = w.tenant("Market").await;
    let (mia, mia_t) = w.person("mia").await;
    let (ivo, _) = w.person("ivo").await;
    w.join(market, mia, "provider").await;
    w.join(market, ivo, "provider").await;
    let studio = create(
        &w,
        &mia_t,
        market,
        "Business",
        json!({ "owner": mia, "slug": "studio-mia", "name": "Studio Mia", "category": "hairdresser" }),
    )
    .await;
    let off = create(
        &w,
        &mia_t,
        market,
        "TimeOff",
        json!({ "business": studio, "startsAt": 100, "endsAt": 200 }),
    )
    .await;
    let update = |model: &str, id: Uuid, values: Value| json!({ "tenant_id": market, "model": model, "id": id, "values": values });
    let ends = || async {
        let body = json!({ "tenant_id": market, "model": "TimeOff", "limit": 1 });
        let (_, page) = post(&w, &mia_t, "/app/list", body).await;
        page["items"][0]["endsAt"].clone()
    };

    // The rule allows the time off as it is, not as the update would leave
    // it: refused, and nothing changes.
    let (status, body) = post(
        &w,
        &mia_t,
        "/app/update",
        update("TimeOff", off, json!({ "endsAt": 50 })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(ends().await, json!(200));
    // The same record, left valid: allowed.
    let (status, body) = post(
        &w,
        &mia_t,
        "/app/update",
        update("TimeOff", off, json!({ "endsAt": 300 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(ends().await, json!(300));

    // The owner may update the business, but not into one only Ivo may
    // update: a hand-over needs a rule that allows the result.
    let (status, body) = post(
        &w,
        &mia_t,
        "/app/update",
        update("Business", studio, json!({ "owner": ivo })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = post(
        &w,
        &mia_t,
        "/app/update",
        update("Business", studio, json!({ "name": "Studio M" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}
