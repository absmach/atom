//! An update must leave a record its update rule still allows, as Proton's
//! row-level security has it (`USING … WITH CHECK`), on the booking example:
//! time off whose end comes before its start is refused, and so is an update
//! that takes the record out of the editor's own reach. On PostgreSQL and
//! SQLite.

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

/// Wait until a write on PostgreSQL waits for another's lock. SQLite queues
/// writers before they begin, where nothing shows it: wait a moment.
async fn a_write_waits(db: &atom::db::Database) {
    let atom::db::Database::Postgres(pool) = db else {
        return tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    };
    for _ in 0..200 {
        let waiting: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pg_stat_activity
             WHERE datname = current_database() AND wait_event_type = 'Lock')",
        )
        .fetch_one(pool)
        .await
        .expect("activity");
        if waiting {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the second write never waited for the first");
}

/// Two writes of one record at once: the second waits for the first, then
/// runs on the record the first left, under the rules as they now are.
#[tokio::test]
#[ignore]
async fn a_write_that_waited_for_another_runs_on_what_it_left() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let market = w.tenant("Market").await;
    let (mia, mia_t) = w.person("mia").await;
    w.join(market, mia, "provider").await;
    let slug = format!("studio-{}", Uuid::new_v4());
    let studio = create(
        &w,
        &mia_t,
        market,
        "Business",
        json!({ "owner": mia, "slug": slug, "name": "Studio", "category": "hairdresser" }),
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
    let app = atom_app::atom_project().expect("app");
    let record = |model, id| atom_app::Record {
        tenant: Some(market),
        model,
        id,
        expected: None,
    };
    let change = |values: Value| atom_app::write_values(values.as_object().unwrap()).unwrap();
    let body = |model: &str, id: Uuid, values: Value| json!({ "tenant_id": market, "model": model, "id": id, "values": values });

    // Each changes its own field; neither is lost.
    let name = change(json!({ "name": "First" }));
    let first = app
        .update(&db, mia, record("Business", studio), &name)
        .await
        .expect("first update")
        .expect("allowed");
    let category = body("Business", studio, json!({ "category": "barber" }));
    let ((status, answer), ()) = tokio::join!(post(&w, &mia_t, "/app/update", category), async {
        a_write_waits(&db).await;
        first.commit().await.expect("commit");
    });
    assert_eq!(status, StatusCode::OK, "{answer}");
    let list = json!({ "tenant_id": market, "model": "Business", "filters": [{ "field": "id", "op": "eq", "value": studio }] });
    let (_, page) = post(&w, &mia_t, "/app/list", list).await;
    assert_eq!(page["items"][0]["name"], "First", "{page}");
    assert_eq!(page["items"][0]["category"], "barber", "{page}");

    // The first leaves nothing the second may update: refused, not an error.
    let gone = app
        .delete(&db, mia, record("TimeOff", off))
        .await
        .expect("delete")
        .expect("allowed");
    let later = body("TimeOff", off, json!({ "endsAt": 300 }));
    let ((status, answer), ()) = tokio::join!(post(&w, &mia_t, "/app/update", later), async {
        a_write_waits(&db).await;
        gone.commit().await.expect("commit");
    });
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
}

/// A booking ends at its start plus the service's duration. A duration with
/// which that sum can leave 64 bits is refused, naming the field. One put in
/// around Atom lets nobody book the service, and fails nothing.
#[tokio::test]
#[ignore]
async fn a_duration_too_long_to_add_up_is_refused() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let market = w.tenant("Market").await;
    let (mia, mia_t) = w.person("mia").await;
    let (ana, ana_t) = w.person("ana").await;
    w.join(market, mia, "provider").await;
    w.join(market, ana, "member").await;
    let slug = format!("studio-{}", Uuid::new_v4());
    let studio = create(
        &w,
        &mia_t,
        market,
        "Business",
        json!({ "owner": mia, "slug": slug, "name": "Studio", "category": "hairdresser", "active": true }),
    )
    .await;
    let service = |duration: i64| json!({ "business": studio, "name": "Haircut", "category": "hairdresser", "price": 3000, "duration": duration });

    let body = json!({ "tenant_id": market, "model": "Service", "values": service(i64::MAX) });
    let (status, body) = post(&w, &mia_t, "/app/create", body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("duration"), "{body}");
    let cut = create(&w, &mia_t, market, "Service", service(1800)).await;
    let body = json!({ "tenant_id": market, "model": "Service", "id": cut, "values": { "duration": i64::MAX } });
    let (status, body) = post(&w, &mia_t, "/app/update", body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let now = chrono::Utc::now().timestamp();
    let book = |starts: i64| {
        json!({ "tenant_id": market, "model": "Booking", "values": {
            "business": studio, "service": cut, "customer": ana, "startsAt": starts, "endsAt": starts + 1800,
            "contactName": "Ana", "contactEmail": "ana@mail.test", "createdAt": now } })
    };
    let (status, body) = post(&w, &ana_t, "/app/create", book(now + 86_400)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let longest = "UPDATE service SET duration = 9223372036854775807 WHERE id = $1";
    query(longest, longest)
        .bind(cut)
        .execute(&db)
        .await
        .expect("a duration no write accepts");
    let (status, body) = post(&w, &ana_t, "/app/create", book(now + 172_800)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    for model in ["Service", "Booking"] {
        let body = json!({ "tenant_id": market, "model": model });
        let (status, page) = post(&w, &ana_t, "/app/list", body).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(page["items"].as_array().map(Vec::len), Some(1), "{page}");
    }
}

/// A slot goes to one guest, until they cancel. They cancel in their own name,
/// and it stays cancelled. The table keeps to it for a row put in around Atom.
#[tokio::test]
#[ignore]
async fn a_slot_is_one_guests_until_they_cancel() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let market = w.tenant("Market").await;
    let (mia, mia_t) = w.person("mia").await;
    let (ana, ana_t) = w.person("ana").await;
    let (ben, ben_t) = w.person("ben").await;
    w.join(market, mia, "provider").await;
    w.join(market, ana, "member").await;
    w.join(market, ben, "member").await;
    let slug = format!("studio-{}", Uuid::new_v4());
    let studio = json!({ "owner": mia, "slug": slug, "name": "Studio", "category": "hairdresser", "active": true });
    let studio = create(&w, &mia_t, market, "Business", studio).await;
    let cut = json!({ "business": studio, "name": "Haircut", "category": "hairdresser", "price": 3000, "duration": 1800 });
    let cut = create(&w, &mia_t, market, "Service", cut).await;

    let now = chrono::Utc::now().timestamp();
    let book = |guest: Uuid, starts: i64| {
        json!({ "business": studio, "service": cut, "customer": guest, "startsAt": starts, "endsAt": starts + 1800,
            "contactName": "A guest", "contactEmail": "guest@mail.test", "createdAt": now })
    };
    let slot = now + 86_400;
    let anas = create(&w, &ana_t, market, "Booking", book(ana, slot)).await;
    let bens = json!({ "tenant_id": market, "model": "Booking", "values": book(ben, slot + 900) });
    let (status, body) = post(&w, &ben_t, "/app/create", bens.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "this time is taken", "{body}");
    let around = "INSERT INTO booking (business_id, contact_email, contact_name, created_at, customer_id, ends_at, marketplace_id, service_id, starts_at)
                  SELECT business_id, contact_email, contact_name, created_at, customer_id, ends_at + 60, marketplace_id, service_id, starts_at + 60 FROM booking WHERE id = $1";
    let around = query(around, around).bind(anas).execute(&db).await;
    assert!(around
        .unwrap_err()
        .to_string()
        .contains("booking_no_overlap"));

    let update = |token: String, id: Uuid, values: Value| {
        let body = json!({ "tenant_id": market, "model": "Booking", "id": id, "values": values });
        let w = &w;
        async move { post(w, &token, "/app/update", body).await }
    };
    for (token, values) in [
        (&ben_t, json!({ "cancelledAt": now, "cancelledBy": ben })),
        (&ana_t, json!({ "cancelledAt": now })),
        (&ana_t, json!({ "cancelledAt": now, "cancelledBy": ben })),
        (
            &ana_t,
            json!({ "startsAt": slot + 60, "endsAt": slot + 1860 }),
        ),
    ] {
        let (status, body) = update(token.clone(), anas, values.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{values}: {body}");
    }
    let values = json!({ "cancelledAt": now, "cancelledBy": ana, "cancelReason": "Sick" });
    let (status, body) = update(ana_t.clone(), anas, values).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = update(ana_t.clone(), anas, json!({ "cancelledAt": null })).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let (status, body) = post(&w, &ben_t, "/app/create", bens).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    // One in 20 minutes is too close for its guest to cancel, not for the owner.
    let soon = create(&w, &ana_t, market, "Booking", book(ana, now + 1200)).await;
    for (token, who, expected) in [
        (&ana_t, ana, StatusCode::FORBIDDEN),
        (&mia_t, mia, StatusCode::OK),
    ] {
        let values = json!({ "cancelledAt": now, "cancelledBy": who });
        let (status, body) = update(token.clone(), soon, values).await;
        assert_eq!(status, expected, "{body}");
    }
}

/// The app's `File` is in the tenant that another of its files declares.
#[tokio::test]
#[ignore]
async fn a_file_is_its_tenants_only() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let (market, other) = (w.tenant("Market").await, w.tenant("Other").await);
    let (mia, mia_t) = w.person("mia").await;
    let (eve, eve_t) = w.person("eve").await;
    w.join(market, mia, "member").await;
    w.join(other, eve, "admin").await;
    let file = Uuid::new_v4();
    query(
        "INSERT INTO file_objects (id, tenant_id, name, storage_key, size_bytes, content_type, sha256) VALUES ($1, $2, 'plan', $3, 1, 'text/plain', 'x')",
        "INSERT INTO file_objects (id, tenant_id, name, storage_key, size_bytes, content_type, sha256) VALUES ($1, $2, 'plan', $3, 1, 'text/plain', 'x')",
    )
    .bind(file)
    .bind(market)
    .bind(file.to_string())
    .execute(&db)
    .await
    .expect("file");
    let listed = |token: String, tenant: Uuid| {
        let w = &w;
        async move {
            let body = json!({ "tenant_id": tenant, "model": "File" });
            let (_, page) = post(w, &token, "/app/list", body).await;
            page["items"].to_string().contains(&file.to_string())
        }
    };
    assert!(listed(mia_t.clone(), market).await);
    for tenant in [market, other] {
        assert!(!listed(eve_t.clone(), tenant).await, "a stranger lists it");
    }
    let path = format!("/files/{file}");
    let (status, _) = w.send(Method::GET, &path, &eve_t, None).await;
    assert!(
        [StatusCode::FORBIDDEN, StatusCode::NOT_FOUND].contains(&status),
        "a stranger reads it: {status}"
    );
}
