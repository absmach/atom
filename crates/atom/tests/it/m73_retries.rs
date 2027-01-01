//! Writes sent again when the answer was lost, and amounts added to what a
//! record holds, on an app of these tests' own. On PostgreSQL and SQLite.

use crate::common::{
    app::World,
    db::{query, query_scalar},
};
use axum::http::{Method, StatusCode};
use futures_util::future::join_all;
use serde_json::{json, Value};
use uuid::Uuid;

const MODELS: &str = r#"
@check("left >= 0")
entity Stock in [Tenant] { tenant: Tenant, name: String, left: Long, last?: Long };
entity Reservation in [Tenant] { tenant: Tenant, stock: Stock, by: Human, guests: Set<Human> };
"#;

const RULES: &str = r#"
permit (principal, action in [Action::"read", Action::"create", Action::"update"], resource is Stock)
when { principal in resource.tenant.member };
permit (principal, action in [Action::"read", Action::"create", Action::"update", Action::"delete"], resource is Reservation)
when { principal in resource.tenant.member && resource.by == principal };
"#;

/// A shop with `left` chairs, and Ben, who reserves them.
struct Shop {
    w: World,
    id: Uuid,
    ben_id: Uuid,
    ben: String,
    chairs: Value,
}

impl Shop {
    async fn new(left: i64) -> Self {
        let w = World::start(crate::common::pool_with("Stock", MODELS, RULES).await).await;
        let id = w.tenant("Shop").await;
        let (ben_id, ben) = w.person("ben").await;
        w.join(id, ben_id, "member").await;
        let mut shop = Self {
            w,
            id,
            ben_id,
            ben,
            chairs: Value::Null,
        };
        let values = json!({ "name": "chairs", "left": left });
        let (status, made) = shop
            .post("create", json!({ "model": "Stock", "values": values }))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        shop.chairs = made["id"].clone();
        shop
    }

    async fn post(&self, call: &str, mut body: Value) -> (StatusCode, Value) {
        body["tenant_id"] = json!(self.id);
        let path = format!("/app/{call}");
        (self.w.send(Method::POST, &path, &self.ben, Some(body))).await
    }

    /// Take a chair and reserve it, under `key` if it has one.
    async fn reserve(&self, chairs: i64, key: Option<&str>) -> (StatusCode, Value) {
        let mut body = json!({ "writes": [
            { "op": "update", "model": "Stock", "id": self.chairs, "values": { "left": { "add": -chairs } } },
            { "op": "create", "model": "Reservation", "values": { "stock": self.chairs, "by": self.ben_id } },
        ] });
        if let Some(key) = key {
            body["retry_key"] = key.into();
        }
        self.post("write", body).await
    }

    /// The chairs left, the reservations, and the events of both.
    async fn now(&self) -> (i64, i64, i64) {
        let count = |table| format!("SELECT COUNT(*) FROM {table} WHERE tenant_id = $1");
        let db = self.w.state.pool();
        let (_, stock) = self
            .post("get", json!({ "model": "Stock", "id": self.chairs }))
            .await;
        let mut counts = Vec::new();
        for table in ["reservation", "event_outbox"] {
            let n = query_scalar::<i64>(&count(table)).bind(self.id);
            counts.push(n.fetch_one(db).await.expect("count"));
        }
        (stock["left"].as_i64().expect("left"), counts[0], counts[1])
    }
}

#[tokio::test]
#[ignore]
async fn many_race_for_the_last_ones() {
    let shop = Shop::new(5).await;
    let events = shop.now().await.2;
    let answers = join_all((0..30).map(|_| shop.reserve(1, None))).await;
    let how_many = |status| answers.iter().filter(|(s, _)| *s == status).count();
    let counts = (how_many(StatusCode::OK), how_many(StatusCode::BAD_REQUEST));
    assert_eq!(counts, (5, 25), "{answers:?}");
    let says = "write 0: Stock must have `left >= 0`";
    let refused = answers.iter().find(|(s, _)| *s != StatusCode::OK).unwrap();
    assert_eq!(refused.1["error"], says);
    assert_eq!(shop.now().await, (0, 5, events + 10));

    // Adding is for numbers that are there, in a record that is there.
    for (field, status) in [
        ("left", StatusCode::OK),
        ("last", StatusCode::BAD_REQUEST),
        ("name", StatusCode::BAD_REQUEST),
    ] {
        let body =
            json!({ "model": "Stock", "id": shop.chairs, "values": { field: { "add": 2 } } });
        let (is, answer) = shop.post("update", body).await;
        assert_eq!(is, status, "{field}: {answer}");
    }
    // Neither an amount nor a sum may be more than the field holds.
    for (add, status) in [
        (i64::MAX, StatusCode::BAD_REQUEST),
        ((1 << 53) - 1, StatusCode::FORBIDDEN),
    ] {
        let body =
            json!({ "model": "Stock", "id": shop.chairs, "values": { "left": { "add": add } } });
        assert_eq!(shop.post("update", body).await.0, status);
    }
    let new = json!({ "model": "Stock", "values": { "name": "b", "left": { "add": 1 } } });
    assert_eq!(shop.post("create", new).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(shop.now().await.0, 2);
}

#[tokio::test]
#[ignore]
async fn a_request_sent_again_is_made_once() {
    let shop = Shop::new(5).await;
    let events = shop.now().await.2;
    let answers = join_all((0..10).map(|_| shop.reserve(1, Some("a")))).await;
    for (status, answer) in &answers {
        assert_eq!((*status, answer), (StatusCode::OK, &answers[0].1));
    }
    assert_eq!(shop.reserve(1, Some("a")).await, answers[0]);
    assert_eq!(shop.now().await, (4, 1, events + 2));

    // Another request is not taken for it, nor another person's.
    let (status, answer) = shop.reserve(2, Some("a")).await;
    let says = "`retry_key` was used for another request, or with a token for something else";
    assert_eq!(
        (status, &answer["error"]),
        (StatusCode::CONFLICT, &json!(says))
    );
    let (ada_id, ada) = shop.w.person("ada").await;
    shop.w.join(shop.id, ada_id, "member").await;
    let hers = json!({ "tenant_id": shop.id, "model": "Stock", "retry_key": "a", "values": { "name": "b", "left": 1 } });
    let create = || (shop.w).send(Method::POST, "/app/create", &ada, Some(hers.clone()));
    let made = create().await;
    assert_eq!(made.0, StatusCode::CREATED, "{}", made.1);
    assert_eq!(create().await, made);

    // What was refused was not made: the key is free.
    assert_eq!(shop.reserve(9, Some("b")).await.0, StatusCode::BAD_REQUEST);
    let more = json!({ "model": "Stock", "id": shop.chairs, "values": { "left": { "add": 9 } } });
    assert_eq!(shop.post("update", more).await.0, StatusCode::OK);
    assert_eq!(shop.reserve(9, Some("b")).await.0, StatusCode::OK);
    assert_eq!(shop.now().await.0, 4);
    for key in ["", &"k".repeat(201)] {
        assert_eq!(shop.reserve(1, Some(key)).await.0, StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
#[ignore]
async fn every_write_takes_a_key_on_every_interface() {
    let shop = Shop::new(5).await;
    let values = json!({ "stock": shop.chairs, "by": shop.ben_id });
    let (_, made) = shop
        .post(
            "create",
            json!({ "model": "Reservation", "values": values }),
        )
        .await;
    let of = |more: Value| {
        let mut body =
            json!({ "model": "Reservation", "id": made["id"], "retry_key": Uuid::new_v4() });
        body.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        body
    };
    let guest = of(json!({ "field": "guests", "member": shop.ben_id }));
    for (call, body, status) in [
        ("members", guest, StatusCode::OK),
        ("delete", of(json!({})), StatusCode::NO_CONTENT),
    ] {
        for _ in 0..2 {
            let (is, answer) = shop.post(call, body.clone()).await;
            assert_eq!(is, status, "{call}: {answer}");
        }
        // Without it, the second finds it done.
        let mut again = body;
        again.as_object_mut().unwrap().remove("retry_key");
        assert!(shop.post(call, again).await.0.is_client_error(), "{call}");
    }
    let input = json!({ "tenant_id": shop.id, "model": "Stock", "id": shop.chairs, "retry_key": "g", "values": { "left": { "add": -1 } } });
    let graphql = json!({ "query": "mutation($t: ID, $id: ID!) { updateStock(tenantId: $t, id: $id, add: { left: -1 }, retryKey: \"g\") { id } }", "variables": { "t": shop.id, "id": shop.chairs } });
    let mcp = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "app_update", "arguments": input } });
    for (path, body) in [("/app/graphql", graphql), ("/mcp", mcp)] {
        let (status, answer) = shop.w.send(Method::POST, path, &shop.ben, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{path}: {answer}");
        assert!(
            answer.to_string().contains(shop.chairs.as_str().unwrap()),
            "{path}: {answer}"
        );
    }
    assert_eq!(shop.now().await.0, 4);
}

#[tokio::test]
#[ignore]
async fn an_answer_is_given_again_to_who_may_still_ask() {
    let shop = Shop::new(5).await;
    let db = shop.w.state.pool();
    assert_eq!(shop.reserve(1, Some("a")).await.0, StatusCode::OK);
    query("DELETE FROM tenant_memberships WHERE principal_id = $1")
        .bind(shop.ben_id)
        .execute(db)
        .await
        .expect("leave");
    assert_eq!(shop.reserve(1, Some("a")).await.0, StatusCode::FORBIDDEN);
    shop.w.join(shop.id, shop.ben_id, "member").await;
    assert_eq!(shop.reserve(1, Some("a")).await.0, StatusCode::OK);
    assert_eq!(shop.now().await.0, 4);

    // A day later the key is forgotten.
    atom::audit::forget_write_keys(db).await.expect("forget");
    assert_eq!(shop.reserve(1, Some("a")).await.0, StatusCode::OK);
    assert_eq!(shop.now().await.0, 4);
    query("UPDATE write_keys SET created_at = now() - interval '25 hours' WHERE owner_id = $1")
        .on_sqlite("UPDATE write_keys SET created_at = strftime('%Y-%m-%dT%H:%M:%f', 'now', '-25 hours') || '000Z' WHERE owner_id = $1")
        .bind(shop.ben_id)
        .execute(db)
        .await
        .expect("a day");
    atom::audit::forget_write_keys(db).await.expect("forget");
    assert_eq!(shop.reserve(1, Some("a")).await.0, StatusCode::OK);
    assert_eq!(shop.now().await.0, 3);
}

/// A token for one record is not told what was done to another.
#[tokio::test]
#[ignore]
async fn a_token_for_another_record_is_not_told() {
    let shop = Shop::new(5).await;
    let body = |model: &str| match model {
        "Stock" => json!({ "model": model, "values": { "name": "tables", "left": 1 } }),
        _ => json!({ "model": model, "values": { "stock": shop.chairs, "by": shop.ben_id } }),
    };
    let make = |model: &'static str| {
        let made = shop.post("create", body(model));
        async move { made.await.1["id"].clone() }
    };
    let (tables, mine, other) = (
        make("Stock").await,
        make("Reservation").await,
        make("Reservation").await,
    );
    let token = |stock: Value, reservation: Value| {
        let on = |model: &str, action: &str, id: &Value| json!({ "model": model, "action": action, "record_id": id });
        let scopes = json!([
            on("Stock", "update", &stock),
            on("Reservation", "create", &reservation),
            on("Reservation", "update", &reservation),
            on("Reservation", "delete", &reservation),
        ]);
        let (w, ben) = (&shop.w, &shop.ben);
        async move { w.token(ben, scopes).await }
    };
    let these = token(shop.chairs.clone(), mine.clone()).await;
    let others = token(tables, other).await;

    let mut create = body("Reservation");
    create["retry_key"] = "create".into();
    let take = json!({ "model": "Stock", "id": shop.chairs, "retry_key": "update", "values": { "left": { "add": -1 } } });
    let guest = json!({ "model": "Reservation", "id": mine, "retry_key": "members", "field": "guests", "member": shop.ben_id });
    let both = json!({ "retry_key": "write", "writes": [
        { "op": "update", "model": "Stock", "id": shop.chairs, "values": { "left": { "add": -1 } } },
        { "op": "update", "model": "Reservation", "id": mine, "values": { "stock": shop.chairs } },
    ] });
    let gone = json!({ "model": "Reservation", "id": mine, "retry_key": "delete" });
    for (call, body, told) in [
        // A new record is none the token names.
        ("create", create, false),
        ("update", take, true),
        ("members", guest, true),
        ("write", both, true),
        ("delete", gone, true),
    ] {
        let first = shop.post(call, body.clone()).await;
        assert!(first.0.is_success(), "{call}: {}", first.1);
        let now = shop.now().await;
        let again = |token: &str| {
            let (mut body, token) = (body.clone(), token.to_string());
            body["tenant_id"] = json!(shop.id);
            let (w, path) = (&shop.w, format!("/app/{call}"));
            async move { w.send(Method::POST, &path, &token, Some(body)).await }
        };
        let (status, says) = again(&others).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{call}: {says}");
        match told {
            true => assert_eq!(again(&these).await, first, "{call}"),
            false => assert_eq!(again(&these).await.0, StatusCode::FORBIDDEN, "{call}"),
        }
        // A refusal is an event, and the write is not made again.
        let then = shop.now().await;
        assert_eq!((then.0, then.1), (now.0, now.1), "{call}");
    }
}
