//! Lists of only some fields, and records in groups and added up, on an app
//! of these tests' own. On PostgreSQL and SQLite.

use crate::common::app::World;
use axum::http::{Method, StatusCode};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use uuid::Uuid;

const MODELS: &str = r#"
entity Room in [Tenant] { tenant: Tenant, name: String, open: Bool };
entity Stay in [Tenant] {
  tenant: Tenant,
  room: Room,
  guest: Human,
  count: String,
  nights?: Long,
  price: Long,
  shared: Bool,
  cleaner?: Room,
  @type("json") extra?: String,
};
"#;

// The price and who cleans are for the guest alone, and a closed room for nobody.
const RULES: &str = r#"
permit (principal, action in [Action::"read", Action::"create"], resource is Room)
when { principal in resource.tenant.member && resource.open };
permit (principal, action == Action::"create", resource is Room)
when { principal in resource.tenant.member };
permit (principal, action in [Action::"read", Action::"create"], resource is Stay)
when { principal in resource.tenant.member && (resource.shared || resource.guest == principal) };
permit (principal, action in [Action::"read.price", Action::"read.cleaner"], resource is Stay)
when { resource.guest == principal };
"#;

struct Inn {
    w: World,
    id: Uuid,
    tokens: Vec<String>,
    guests: Vec<Uuid>,
}

impl Inn {
    /// Two rooms, one closed, and the stays of two guests.
    async fn new() -> Self {
        let w = World::start(crate::common::pool_with("Room", MODELS, RULES).await).await;
        let id = w.tenant("Inn").await;
        let mut inn = Self {
            w,
            id,
            tokens: Vec::new(),
            guests: Vec::new(),
        };
        for name in ["ana", "ben"] {
            let (guest, token) = inn.w.person(name).await;
            inn.w.join(id, guest, "member").await;
            inn.tokens.push(token);
            inn.guests.push(guest);
        }
        let mut rooms = Vec::new();
        for (name, open) in [("blue", true), ("cellar", false)] {
            rooms.push(
                inn.make("Room", 0, json!({ "name": name, "open": open }))
                    .await,
            );
        }
        for (room, guest, count, nights, price, shared) in [
            (0, 0, "a", Some(2), 100, true),
            (0, 0, "a", Some(3), 200, false),
            (1, 0, "b", None, 400, true),
            (0, 1, "b", Some(5), 800, true),
            (1, 1, "a", Some(1), 1600, false),
        ] {
            let stay = json!({ "room": rooms[room], "guest": inn.guests[guest], "count": count,
                "nights": nights, "price": price, "shared": shared });
            inn.make("Stay", guest, stay).await;
        }
        inn
    }

    async fn make(&self, model: &str, by: usize, values: Value) -> Value {
        let (status, made) =
            (self.ask(by, "create", json!({ "model": model, "values": values }))).await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        made["id"].clone()
    }

    async fn ask(&self, by: usize, call: &str, mut body: Value) -> (StatusCode, Value) {
        body["tenant_id"] = json!(self.id);
        let path = format!("/app/{call}");
        (self
            .w
            .send(Method::POST, &path, &self.tokens[by], Some(body)))
        .await
    }

    async fn items(&self, by: usize, call: &str, body: Value) -> Vec<Value> {
        let (status, answer) = self.ask(by, call, body).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        answer["items"].as_array().unwrap().clone()
    }
}

#[tokio::test]
#[ignore]
async fn a_summary_says_what_the_list_would_add_up_to() {
    let inn = Inn::new().await;
    for by in [0, 1] {
        let mut expected = BTreeMap::<String, (i64, i64, Vec<i64>)>::new();
        for stay in inn.items(by, "list", json!({ "model": "Stay" })).await {
            let group = expected.entry(stay["count"].to_string()).or_default();
            group.0 += 1;
            // Null where the price is another guest's.
            group.1 += stay["price"].as_i64().unwrap_or(0);
            group.2.extend(stay["nights"].as_i64());
        }
        let ask = json!({ "model": "Stay", "by": ["count"], "sum": ["price"],
            "avg": ["nights"], "min": ["nights"], "max": ["nights"] });
        let groups = inn.items(by, "summary", ask).await;
        assert_eq!(groups.len(), expected.len());
        for g in groups {
            let (count, price, nights) = &expected[&g["by"]["count"].to_string()];
            let all: i64 = nights.iter().sum();
            assert_eq!(g["count"], json!(count));
            assert_eq!(g["sum"]["price"].as_i64().unwrap_or(0), *price, "{g}");
            assert_eq!(g["avg"]["nights"], json!(all as f64 / nights.len() as f64));
            assert_eq!(g["min"]["nights"], json!(nights.iter().min()));
            assert_eq!(g["max"]["nights"], json!(nights.iter().max()));
        }
    }
}

#[tokio::test]
#[ignore]
async fn a_summary_tells_nothing_that_is_hidden() {
    let inn = Inn::new().await;
    // Ben's price is in a group of its own, of those without one.
    let ask =
        json!({ "model": "Stay", "by": ["price"], "sort": { "field": "price", "desc": true } });
    let groups = inn.items(0, "summary", ask).await;
    let prices: Vec<&Value> = groups.iter().map(|g| &g["by"]["price"]).collect();
    assert_eq!(
        prices,
        [&json!(400), &json!(200), &json!(100), &Value::Null]
    );
    // A filter on it finds none, and a room nobody reads has no name.
    let ask =
        json!({ "model": "Stay", "filters": [{ "field": "price", "op": "eq", "value": 800 }] });
    let none = inn.items(0, "summary", ask).await;
    assert_eq!(none, [json!({ "by": {}, "count": 0 })]);
    let ask = json!({ "model": "Stay", "by": ["room.name"], "sort": { "field": "count" } });
    let rooms = inn.items(0, "summary", ask).await;
    let expected = [
        json!({ "by": { "room.name": null }, "count": 1 }),
        json!({ "by": { "room.name": "blue" }, "count": 3 }),
    ];
    assert_eq!(rooms, expected);
    // Someone outside the tenant is refused.
    let (_, stranger) = inn.w.person("eve").await;
    let body = json!({ "tenant_id": inn.id, "model": "Stay" });
    let (status, _) = (inn
        .w
        .send(Method::POST, "/app/summary", &stranger, Some(body)))
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
#[ignore]
async fn a_summary_answers_alike_everywhere_and_says_what_it_cannot_do() {
    let inn = Inn::new().await;
    let input = json!({ "tenant_id": inn.id, "model": "Stay", "by": ["count"], "limit": 1 });
    let one = inn.items(0, "summary", input.clone()).await;
    assert_eq!(one.len(), 1);
    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "app_summary", "arguments": input } });
    let sent = (inn.w).send(Method::POST, "/mcp", &inn.tokens[0], Some(call));
    let (_, answer) = sent.await;
    let same = &answer["result"]["structuredContent"]["items"];
    assert_eq!(*same, json!(one), "{answer}");
    for (wrong, why) in [
        (json!({ "sum": ["count"] }), "no number"),
        (json!({ "by": ["nothing"] }), "no field `nothing`"),
        (
            json!({ "sort": { "field": "sum.price" } }),
            "not in the summary",
        ),
    ] {
        let mut ask = wrong;
        ask["model"] = json!("Stay");
        let (status, answer) = inn.ask(0, "summary", ask).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(answer.to_string().contains(why), "{answer}");
    }
}

#[tokio::test]
#[ignore]
async fn a_list_returns_only_the_fields_asked_for() {
    let inn = Inn::new().await;
    let ask = json!({ "model": "Stay", "joins": ["room"], "fields": ["count", "price", "room.name"],
        "sort": { "field": "nights", "desc": true }, "limit": 2 });
    let mut some = inn.items(0, "list", ask.clone()).await;
    let last = some.last().unwrap().clone();
    let mut next = ask.clone();
    next["after"] = json!({ "id": last["id"], "sort": last["nights"] });
    some.extend(inn.items(0, "list", next).await);
    let mut all = ask;
    all.as_object_mut().unwrap().remove("fields");
    all["limit"] = json!(10);
    let all = inn.items(0, "list", all).await;
    assert_eq!(some.len(), 4);
    for (some, all) in some.iter().zip(&all) {
        let names: Vec<&String> = some.as_object().unwrap().keys().collect();
        assert_eq!(names, ["id", "count", "nights", "price", "room.name"]);
        for name in names {
            assert_eq!(some[name], all[name]);
        }
    }
    let one = json!({ "model": "Stay", "id": some[0]["id"], "fields": ["count"] });
    let (_, got) = inn.ask(0, "get", one).await;
    assert_eq!(
        got,
        json!({ "id": some[0]["id"], "count": some[0]["count"] })
    );
    let (status, _) = (inn.ask(0, "list", json!({ "model": "Stay", "fields": ["nothing"] }))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

/// A record comes along by a reference the caller reads, and not by one that
/// is hidden from them, though they may read the record itself.
#[tokio::test]
#[ignore]
async fn a_hidden_reference_is_not_followed() {
    let inn = Inn::new().await;
    let rooms = json!({ "model": "Room", "fields": ["name"] });
    let blue = inn.items(0, "list", rooms).await[0]["id"].clone();
    let stay = json!({ "room": blue, "guest": inn.guests[1], "count": "c", "price": 5, "shared": true, "cleaner": blue });
    let stay = inn.make("Stay", 1, stay).await;
    let this = json!([{ "field": "id", "op": "eq", "value": stay }]);

    for (by, name, id) in [(1, json!("blue"), &blue), (0, Value::Null, &Value::Null)] {
        for how in [
            json!({ "joins": ["cleaner"] }),
            json!({ "fields": ["cleaner", "cleaner.id", "cleaner.name"] }),
        ] {
            let mut list = how.clone();
            list["model"] = json!("Stay");
            let mut get = list.clone();
            list["filters"] = this.clone();
            get["id"] = stay.clone();
            let (status, one) = inn.ask(by, "get", get).await;
            assert_eq!(status, StatusCode::OK, "{one}");
            for got in [&inn.items(by, "list", list).await[0], &one] {
                assert_eq!(&got["cleaner"], id, "{got}");
                assert_eq!(&got["cleaner.id"], id, "{got}");
                assert_eq!(got["cleaner.name"], name, "{got}");
            }
        }
        let groups = json!({ "model": "Stay", "by": ["cleaner.name"], "filters": this });
        let groups = inn.items(by, "summary", groups).await;
        assert_eq!(
            groups,
            [json!({ "by": { "cleaner.name": name }, "count": 1 })]
        );
    }
}

/// JSON has no order that a page could go on from.
#[tokio::test]
#[ignore]
async fn a_list_is_not_sorted_by_json() {
    let inn = Inn::new().await;
    let ask = json!({ "model": "Stay", "sort": { "field": "extra" }, "limit": 1 });
    let (status, says) = inn.ask(0, "list", ask).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{says}");
    assert!(says.to_string().contains("Stay.extra is JSON"), "{says}");
}
