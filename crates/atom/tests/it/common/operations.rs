//! Two apps' worth of named operations, and what must hold of them whatever
//! their code is written in: `m80_operations` runs these with functions of
//! Rust. A shop whose customers take from the stock only by reserving, and
//! drafts that a reviewer approves at the revision they read.

use std::{env::VarError, time::Duration};

use atom_app::operations::Operations;
use axum::http::{Method, StatusCode};
use futures_util::future::join_all;
use serde_json::{json, Value};
use uuid::Uuid;

use super::{
    app::World,
    db::{query, query_scalar},
};

pub const MODELS: &str = r#"
@check("stock >= 0")
entity Item in [Tenant] {
  tenant: Tenant, @revision version: Long, name: String, @type("bigint") price: Long, stock: Long, cost?: Long,
  watchers: Set<Human>, barred: Set<Human>,
};
entity Reservation in [Tenant] { tenant: Tenant, item: Item, owner: Human, quantity: Long, @type("bigint") total: Long, note?: String, @type("json") about?: String };
entity Draft in [Tenant] {
  tenant: Tenant, @revision version: Long, author: Human, reviewer: Human, text: String,
  @default("submitted") state: DraftState,
};
entity DraftState enum ["submitted", "approved"];
action "reserve", "misbehave" appliesTo { principal: [Human], resource: [Item] };
action "approve" appliesTo { principal: [Human], resource: [Draft] };
"#;

pub const RULES: &str = r#"
permit (principal, action in [Action::"read", Action::"reserve", Action::"misbehave"], resource is Item)
when { principal in resource.tenant.member };
permit (principal, action in [Action::"create", Action::"update", Action::"update.price"], resource is Item)
when { principal in resource.tenant.admin };
permit (principal, action in [Action::"read.cost", Action::"update.cost", Action::"update.name"], resource is Item)
when { principal in resource.tenant.admin };
permit (principal, action == Action::"update", resource is Item)
when { (context.operation == "Item.reserve" || context.operation == "Item.misbehave") && principal in resource.tenant.member };

forbid (principal, action == Action::"update", resource is Item)
when { principal is Human && resource.barred.contains(principal) };

permit (principal, action == Action::"read", resource is Reservation)
when { resource.owner == principal };
permit (principal, action == Action::"create", resource is Reservation)
when { (context.operation == "Item.reserve" || context.operation == "Item.misbehave")
  && principal in resource.tenant.member && resource.owner == principal };
permit (principal, action == Action::"delete", resource is Reservation)
when { context.operation == "Item.misbehave" && resource.owner == principal && resource.quantity == 1 };

permit (principal, action == Action::"read", resource is Draft)
when { principal in resource.tenant.member };
permit (principal, action in [Action::"create", Action::"update"], resource is Draft)
when { principal in resource.tenant.member && resource.author == principal && resource.state == DraftState::"submitted" };
permit (principal, action == Action::"approve", resource is Draft)
when { resource.reviewer == principal && resource.state == DraftState::"submitted" };
permit (principal, action in [Action::"update", Action::"update.state"], resource is Draft)
when { context.operation == "Draft.approve" && resource.reviewer == principal };
"#;

/// `proton.toml`, with the handler of each operation from `code`.
pub fn settings(code: impl Fn(&str) -> String) -> String {
    let (reserve, approve, misbehave) = (code("reserve"), code("approve"), code("misbehave"));
    format!(
        r#"
runtime = "atom"
[operations."Item.reserve"]
input = {{ quantity = "Long", "note?" = "String" }}
result = {{ reservation = "Reservation", remaining = "Long", "note?" = "String" }}
handler = "{reserve}"
[operations."Draft.approve"]
input = {{ revision = "Long" }}
result = "Draft"
requires_events = true
handler = "{approve}"
[operations."Item.misbehave"]
input = {{ how = "String" }}
result = "Reservation"
handler = "{misbehave}"
[settings]
APP_GREETING = "String"
APP_MOST = {{ type = "Long", default = 9007199254740993 }}
APP_OPEN = {{ type = "Bool", default = false }}
"#
    )
}

/// The environment the shop runs in: one setting is set, and one is empty.
pub fn env(name: &str) -> Result<String, VarError> {
    match name {
        "APP_GREETING" => Ok("a $HOME of \"ours\"".into()),
        "APP_OPEN" => Ok(String::new()),
        "APP_MOST" => Err(VarError::NotPresent),
        name => panic!("{name} is not declared"),
    }
}

/// A shop with an admin, Ada, and a customer, Ben, and an item in stock.
pub struct Shop {
    pub w: World,
    pub id: Uuid,
    pub ada_id: Uuid,
    pub ada: String,
    pub ben_id: Uuid,
    pub ben: String,
    pub item: Uuid,
}

impl Shop {
    pub async fn new(mut w: World, code: Operations, stock: i64) -> Self {
        let app = atom_app::atom_project().expect("app");
        let code = code.settings(app, env).expect("the settings of the app");
        code.check(app).expect("the operations of the app");
        w.state = w.state.with_operations(code);
        let id = w.tenant("Shop").await;
        let (ada_id, ada) = w.person("ada").await;
        let (ben_id, ben) = w.person("ben").await;
        w.join(id, ada_id, "admin").await;
        w.join(id, ben_id, "member").await;
        let mut shop = Self {
            w,
            id,
            ada_id,
            ada,
            ben_id,
            ben,
            item: Uuid::nil(),
        };
        shop.item = shop.stocked(stock, 100).await;
        shop
    }

    /// A new item: so many of it, at this price.
    pub async fn stocked(&self, stock: i64, price: i64) -> Uuid {
        let values = json!({ "name": "chair", "price": price, "stock": stock, "cost": 7 });
        let body = json!({ "model": "Item", "values": values });
        let (status, made) = self.post(&self.ada, "create", body).await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        made["id"].as_str().expect("id").parse().expect("uuid")
    }

    pub async fn post(&self, token: &str, call: &str, mut body: Value) -> (StatusCode, Value) {
        body["tenant_id"] = json!(self.id);
        let path = format!("/app/{call}");
        self.w.send(Method::POST, &path, token, Some(body)).await
    }

    pub async fn call(&self, operation: &str, id: Uuid, input: Value) -> (StatusCode, Value) {
        let body = json!({ "operation": operation, "id": id, "input": input });
        self.post(&self.ben, "execute", body).await
    }

    pub async fn reserve(&self, quantity: i64, key: Option<&str>) -> (StatusCode, Value) {
        let mut body = json!({ "operation": "Item.reserve", "id": self.item, "input": { "quantity": quantity } });
        if let Some(key) = key {
            body["retry_key"] = key.into();
        }
        self.post(&self.ben, "execute", body).await
    }

    /// The stock left, the reservations, and the events of the shop.
    pub async fn now(&self) -> (i64, i64, i64) {
        let one = |sql: &str, id| query_scalar::<i64>(sql).bind(id);
        let db = self.w.state.pool();
        let stock = one("SELECT stock FROM item WHERE id = $1", self.item);
        let made = one(
            "SELECT COUNT(*) FROM reservation WHERE tenant_id = $1",
            self.id,
        );
        let events = one(
            "SELECT COUNT(*) FROM event_outbox WHERE tenant_id = $1",
            self.id,
        );
        (
            stock.fetch_one(db).await.expect("stock"),
            made.fetch_one(db).await.expect("reservations"),
            events.fetch_one(db).await.expect("events"),
        )
    }

    async fn leave(&self, who: Uuid) {
        query("DELETE FROM tenant_memberships WHERE principal_id = $1 AND tenant_id = $2")
            .bind(who)
            .bind(self.id)
            .execute(self.w.state.pool())
            .await
            .expect("leave");
    }
}

/// Reserving takes from the stock and makes the reservation, as the caller,
/// with an event of the call and of each write. Outside of it neither may be
/// done, and no client can say it is inside.
pub async fn only_the_operation_changes_the_stock(shop: Shop) {
    let (_, _, events) = shop.now().await;
    let (status, made) = shop
        .call(
            "Item.reserve",
            shop.item,
            json!({ "quantity": 2, "note": "by the window" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(shop.now().await, (3, 1, events + 3));
    let made = &made["result"];
    let said = (&made["remaining"], &made["note"]);
    assert_eq!(said, (&json!(3), &json!("by the window")));
    let get = json!({ "model": "Reservation", "id": made["reservation"] });
    let (_, held) = shop.post(&shop.ben, "get", get).await;
    assert_eq!(
        (
            &held["owner"],
            &held["quantity"],
            &held["total"],
            &held["note"]
        ),
        (
            &json!(shop.ben_id),
            &json!(2),
            &json!(200),
            &json!("by the window")
        ),
    );

    // The history says who called what.
    let audit = "SELECT COUNT(*) FROM audit_logs WHERE tenant_id = $1 AND actor_entity_id = $2 AND event = $3";
    for (event, count) in [("app.operation.execute", 1), ("app.record.update", 1)] {
        let logged = query_scalar::<i64>(audit).bind(shop.id).bind(shop.ben_id);
        let logged = logged.bind(event).fetch_one(shop.w.state.pool()).await;
        assert_eq!(logged.expect("audit"), count, "{event}");
    }

    let take = json!({ "model": "Item", "id": shop.item, "expected_revision": 2, "values": { "stock": 0 } });
    let make = json!({ "model": "Reservation", "values": { "item": shop.item, "owner": shop.ben_id, "quantity": 1, "total": 0 } });
    let mut both = Vec::new();
    for (op, mut write) in [("update", take), ("create", make)] {
        let (status, says) = shop.post(&shop.ben, op, write.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{op}: {says}");
        write["op"] = op.into();
        both.push(write);
    }
    let (status, _) = shop
        .post(&shop.ben, "write", json!({ "writes": both }))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let inside = json!({ "model": "Item", "id": shop.item, "action": "update", "context": { "operation": "Item.reserve" } });
    for call in ["check", "explain"] {
        let (status, says) = shop.post(&shop.ben, call, inside.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{call}: {says}");
    }
    let mut body = inside.clone();
    body["subject_id"] = json!(shop.ben_id);
    body["tenant_id"] = json!(shop.id);
    let (status, says) = (shop.w)
        .send(Method::POST, "/authz/check", &shop.ben, Some(body))
        .await;
    assert_ne!(says["allowed"], json!(true), "{status}: {says}");

    // Not a customer of the shop, and another shop's item.
    let (_, eve) = shop.w.person("eve").await;
    let body = json!({ "operation": "Item.reserve", "id": shop.item, "input": { "quantity": 1 } });
    assert_eq!(
        shop.post(&eve, "execute", body).await.0,
        StatusCode::FORBIDDEN
    );
    let (status, _) = shop
        .call("Item.reserve", Uuid::new_v4(), json!({ "quantity": 1 }))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(shop.now().await.0, 3);
}

/// What the client sends is held to the contract, and the operation's own
/// words come back.
pub async fn input_is_what_the_contract_says(shop: Shop) {
    for (input, says) in [
        (json!({}), "`quantity` is needed: a whole number of 64 bits"),
        (
            json!({ "quantity": "1" }),
            "`quantity` must be a whole number of 64 bits",
        ),
        (
            json!({ "quantity": 1, "price": 0 }),
            "`Item.reserve` takes no `price`",
        ),
        (json!({ "quantity": 0 }), "quantity must be more than 0"),
        (json!({ "quantity": 6 }), "Item must have `stock >= 0`"),
    ] {
        let (status, answer) = shop.call("Item.reserve", shop.item, input).await;
        assert_eq!(
            (status, &answer["error"]),
            (StatusCode::BAD_REQUEST, &json!(says))
        );
    }
    let (status, _) = shop.call("Item.steal", shop.item, json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // Whole numbers of 64 bits, and none that is rounded.
    let dear = i64::MAX / 2;
    let of = shop.stocked(5, dear).await;
    let (status, made) = shop
        .call("Item.reserve", of, json!({ "quantity": 2 }))
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let get = json!({ "model": "Reservation", "id": made["result"]["reservation"] });
    let (_, held) = shop.post(&shop.ben, "get", get).await;
    assert_eq!(held["total"], json!(dear * 2));
    let (status, says) = shop
        .call("Item.reserve", of, json!({ "quantity": 3 }))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{says}");
    assert_eq!(shop.now().await.1, 1);

    let (_, models) = shop
        .w
        .send(Method::GET, "/app/models", &shop.ben, None)
        .await;
    let known = models["operations"].as_array().expect("operations");
    let reserve = known
        .iter()
        .find(|o| o["name"] == "Item.reserve")
        .expect("reserve");
    assert_eq!(reserve["input"]["quantity"], json!({ "type": "Long" }));
    assert_eq!(
        reserve["input"]["note"],
        json!({ "type": "String", "optional": true })
    );
    assert_eq!(reserve.get("handler"), None);
    let result = &reserve["result"];
    assert_eq!(result["type"], "Fields");
    assert_eq!(result["fields"]["remaining"], json!({ "type": "Long" }));
}

/// What code is told of many records at once is what their list says: with
/// what it wrote itself, without what its caller may not read.
pub async fn sums_are_those_of_the_records_read(shop: Shop) {
    // Hers, which Ben does not see.
    let hers = json!({ "operation": "Item.reserve", "id": shop.item, "input": { "quantity": 1 } });
    assert_eq!(shop.post(&shop.ada, "execute", hers).await.0, 200);
    let (status, mine) = shop.reserve(2, None).await;
    assert_eq!(status, StatusCode::OK, "{mine}");
    // There are two of his, one of them made as the code runs.
    let (status, says) = shop
        .call("Item.misbehave", shop.item, json!({ "how": "sums" }))
        .await;
    let expected = "2 2, in all 201 of 1 to 2, in 2 groups, large false 0, cost none";
    assert_eq!((status.as_u16(), &says["error"]), (400, &json!(expected)));
}

/// Many call for the last ones: as many get one as there are.
pub async fn many_race_for_the_last_ones(shop: Shop) {
    let events = shop.now().await.2;
    let answers = join_all((0..30).map(|_| shop.reserve(1, None))).await;
    let how_many = |status| answers.iter().filter(|(s, _)| *s == status).count();
    let counts = (how_many(StatusCode::OK), how_many(StatusCode::BAD_REQUEST));
    assert_eq!(counts, (5, 25), "{answers:?}");
    assert_eq!(shop.now().await, (0, 5, events + 15));
}

/// A call sent again under its key is made once, and answered to who may
/// still ask.
pub async fn a_call_sent_again_is_made_once(shop: Shop) {
    let events = shop.now().await.2;
    let answers = join_all((0..10).map(|_| shop.reserve(1, Some("a")))).await;
    for (status, answer) in &answers {
        assert_eq!((*status, answer), (StatusCode::OK, &answers[0].1));
    }
    assert_eq!(shop.now().await, (4, 1, events + 3));
    assert_eq!(shop.reserve(2, Some("a")).await.0, StatusCode::CONFLICT);
    // Nor is null what was left out: the code can tell them apart.
    let input = json!({ "quantity": 1, "note": null });
    let null =
        json!({ "operation": "Item.reserve", "id": shop.item, "input": input, "retry_key": "a" });
    assert_eq!(
        shop.post(&shop.ben, "execute", null).await.0,
        StatusCode::CONFLICT
    );
    // A refusal leaves the key free.
    assert_eq!(shop.reserve(5, Some("b")).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(shop.reserve(4, Some("b")).await.0, StatusCode::OK);
    // Now there are none left, and the first is answered still.
    assert_eq!(shop.reserve(1, Some("a")).await, answers[0]);
    shop.leave(shop.ben_id).await;
    assert_eq!(shop.reserve(1, Some("a")).await.0, StatusCode::FORBIDDEN);
    assert_eq!(shop.now().await.0, 0);
}

/// The code gets what the environment says, or the default, and no more than
/// the project declares.
pub async fn the_code_reads_its_settings(shop: Shop) {
    let input = json!({ "how": "settings" });
    let (status, says) = shop.call("Item.misbehave", shop.item, input).await;
    let expected = "a $HOME of \"ours\" 9007199254740993 false";
    assert_eq!((status.as_u16(), &says["error"]), (400, &json!(expected)));
}

/// `Item.misbehave` ends with `status`, and nothing it did is left.
pub async fn leaves_nothing(shop: &Shop, how: &str, status: StatusCode) {
    let before = shop.now().await;
    let input = json!({ "how": how });
    let (is, says) = shop.call("Item.misbehave", shop.item, input).await;
    assert_eq!(is, status, "{how}: {says}");
    assert_eq!(shop.now().await, before, "{how}");
}

/// Code that catches its own mistake and answers as if all were well has made
/// a reservation before: that does not last either.
pub async fn a_caught_mistake_undoes_all(shop: Shop) {
    for how in ["no_values", "no_change", "no_query", "no_count"] {
        leaves_nothing(&shop, how, StatusCode::INTERNAL_SERVER_ERROR).await;
    }
    // A record that is not there is an answer, and no mistake.
    let input = json!({ "how": "not_there" });
    let (status, made) = shop.call("Item.misbehave", shop.item, input).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(shop.now().await.1, 1);
}

/// A set of a record that counts its changes is changed at the revision that
/// was read, as its fields are.
pub async fn a_set_changes_at_the_revision_read(shop: Shop) {
    leaves_nothing(&shop, "watch_late", StatusCode::CONFLICT).await;
    let input = json!({ "how": "watch" });
    let (status, made) = shop.call("Item.misbehave", shop.item, input).await;
    assert_eq!(status, StatusCode::OK, "{made}");
}

/// Code deletes what the rules let it, and nobody does outside of it. It makes
/// a hundred writes, and `nothing_lasts_of_what_failed` one more.
pub async fn code_deletes_and_makes_a_hundred_writes(shop: Shop) {
    let input = json!({ "how": "take_back" });
    let (status, made) = shop.call("Item.misbehave", shop.item, input).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(shop.now().await.1, 1, "the first one is gone");
    let left = json!({ "model": "Reservation", "id": made["result"] });
    let (status, _) = shop.post(&shop.ben, "delete", left).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(shop.now().await.1, 1);

    let input = json!({ "how": "a_hundred" });
    let (status, made) = shop.call("Item.misbehave", shop.item, input).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(shop.now().await.1, 101);
}

/// One for each customer, however many calls count at once: they hold a record,
/// whichever it is that they all know. It stays as it was, revision and all.
pub async fn a_limit_over_records_holds(shop: Shop) {
    let ben = "SELECT revision FROM entities WHERE id = $1";
    let ben = || async {
        let revision = query_scalar::<i64>(ben).bind(shop.ben_id);
        revision.fetch_one(shop.w.state.pool()).await.expect("ben")
    };
    let item = "SELECT version FROM item WHERE id = $1";
    let item = || async {
        let version = query_scalar::<i64>(item).bind(shop.item);
        version
            .fetch_one(shop.w.state.pool())
            .await
            .expect("version")
    };
    let sqlite = atom::db::testing::is_sqlite();
    for held in ["nothing", "Item", "Human", "Tenant"] {
        let before = (shop.now().await, ben().await, item().await);
        let how = json!({ "how": format!("one_each {held}") });
        let calls = (0..8).map(|_| shop.call("Item.misbehave", shop.item, how.clone()));
        let answers = join_all(calls).await;
        let made = answers.iter().filter(|(s, _)| s.is_success()).count();
        // Without it the calls do meet, or this shows nothing.
        match held == "nothing" && !sqlite {
            true => assert!(made > 1, "{answers:?}"),
            false => assert_eq!(made, 1, "{held}: {answers:?}"),
        }
        let refused = answers.iter().filter(|(s, _)| !s.is_success());
        for (status, says) in refused {
            let is = (*status, &says["error"]);
            assert_eq!(is, (StatusCode::BAD_REQUEST, &json!("one each")), "{held}");
        }
        let now = shop.now().await;
        let (was, made) = (before.0, made as i64);
        // An event of the call and one of the reservation, and none of what is held.
        assert_eq!(now, (was.0, made, was.2 + 2 * made), "{held}");
        assert_eq!((ben().await, item().await), (before.1, before.2), "{held}");
        query("DELETE FROM reservation WHERE tenant_id = $1")
            .bind(shop.id)
            .execute(shop.w.state.pool())
            .await
            .expect("none left");
    }

    // What the caller may not read is not there, which is an answer.
    let ada = json!({ "operation": "Item.reserve", "id": shop.item, "input": { "quantity": 1 } });
    let (status, hers) = shop.post(&shop.ada, "execute", ada).await;
    assert_eq!(status, StatusCode::OK, "{hers}");
    let how =
        json!({ "how": format!("hold {}", hers["result"]["reservation"].as_str().expect("id")) });
    let (status, made) = shop.call("Item.misbehave", shop.item, how).await;
    assert_eq!(status, StatusCode::OK, "{made}");
}

/// Who calls can be read by name, though they belong to no tenant, as most
/// people do. Nobody else can.
pub async fn a_caller_reads_their_own_record(shop: Shop) {
    let how = json!({ "how": format!("who {}", shop.ada_id) });
    let (status, made) = shop.call("Item.misbehave", shop.item, how).await;
    assert_eq!(status, StatusCode::OK, "{made}");
}

/// Whatever goes wrong, and whatever the code makes of it, nothing lasts.
pub async fn nothing_lasts_of_what_failed(shop: Shop) {
    let mut before = shop.now().await;
    for (how, status) in [
        // The rules refuse the second write, and it carries on.
        ("swallow", StatusCode::FORBIDDEN),
        // They refuse the record that a change to its set leaves.
        ("bar", StatusCode::FORBIDDEN),
        // They refuse to delete this one.
        ("take_back_two", StatusCode::FORBIDDEN),
        ("a_hundred_and_one", StatusCode::INTERNAL_SERVER_ERROR),
        // The database refuses the second write.
        ("second_fails", StatusCode::BAD_REQUEST),
        // It answers with a record it never saw.
        ("stranger", StatusCode::INTERNAL_SERVER_ERROR),
        ("broken", StatusCode::INTERNAL_SERVER_ERROR),
        ("panic", StatusCode::INTERNAL_SERVER_ERROR),
        // It would read what the caller may not.
        ("hidden", StatusCode::IM_A_TEAPOT),
        ("missing", StatusCode::NOT_FOUND),
        ("endless", StatusCode::INTERNAL_SERVER_ERROR),
        ("stall", StatusCode::SERVICE_UNAVAILABLE),
    ] {
        let (is, says) = shop
            .call("Item.misbehave", shop.item, json!({ "how": how }))
            .await;
        if how == "hidden" {
            assert_eq!(
                (is, &says["error"]),
                (StatusCode::BAD_REQUEST, &json!("hidden"))
            );
        } else {
            assert_eq!(is, status, "{how}: {says}");
        }
        if is == StatusCode::INTERNAL_SERVER_ERROR {
            assert_eq!(says["error"], json!("internal error"), "{how}");
        }
        let now = shop.now().await;
        // A refusal is told, as every other.
        let told = i64::from(["swallow", "bar", "take_back_two"].contains(&how));
        assert_eq!((now.0, now.1), (before.0, before.1), "{how}");
        assert!(
            now.2 - before.2 <= 1 && now.2 >= before.2 + told,
            "{how}: {now:?}"
        );
        before = now;
    }
    // The next one runs.
    assert_eq!(shop.reserve(1, None).await.0, StatusCode::OK);

    // Its event cannot be kept: nothing of it is.
    let before = shop.now().await;
    shop.w.refuse_events(shop.id).await;
    let (status, _) = shop.reserve(1, None).await;
    shop.w.accept_events(shop.id).await;
    assert!(
        status.is_server_error() || status.is_client_error(),
        "{status}"
    );
    assert_eq!(shop.now().await, before);
}

/// The reviewer approves the revision they read, once, and by no other way.
pub async fn a_draft_is_approved_as_it_was_read(shop: Shop) {
    let values = json!({ "author": shop.ada_id, "reviewer": shop.ben_id, "text": "one" });
    let body = json!({ "model": "Draft", "values": values });
    let (status, made) = shop.post(&shop.ada, "create", body).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let id: Uuid = made["id"].as_str().unwrap().parse().unwrap();
    let approve = |revision: i64| shop.call("Draft.approve", id, json!({ "revision": revision }));
    let state = || async {
        let (_, draft) = (shop.post(&shop.ben, "get", json!({ "model": "Draft", "id": id }))).await;
        draft["state"].as_str().expect("state").to_string()
    };
    for (token, revision) in [(&shop.ben, 1), (&shop.ada, 1)] {
        let set = json!({ "model": "Draft", "id": id, "expected_revision": revision, "values": { "state": "approved" } });
        assert_eq!(
            shop.post(token, "update", set).await.0,
            StatusCode::FORBIDDEN
        );
    }
    // Ada writes on; Ben's approval is of what he read.
    let edit =
        json!({ "model": "Draft", "id": id, "expected_revision": 1, "values": { "text": "two" } });
    let (status, says) = shop.post(&shop.ada, "update", edit).await;
    assert_eq!(status, StatusCode::OK, "{says}");
    let (status, says) = approve(1).await;
    assert_eq!(
        (status, &says["revision"]),
        (StatusCode::CONFLICT, &json!(2)),
        "{says}"
    );
    assert_eq!(state().await, "submitted");
    // Ada is not the reviewer.
    let body = json!({ "operation": "Draft.approve", "id": id, "input": { "revision": 2 } });
    assert_eq!(
        shop.post(&shop.ada, "execute", body).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(approve(2).await, (StatusCode::OK, json!({ "result": id })));
    assert_eq!(state().await, "approved");
    assert_eq!(approve(3).await.0, StatusCode::FORBIDDEN);
    let edit = json!({ "model": "Draft", "id": id, "expected_revision": 3, "values": { "text": "three" } });
    assert_eq!(
        shop.post(&shop.ada, "update", edit).await.0,
        StatusCode::FORBIDDEN
    );
}

/// A token does through an operation no more than it may do itself.
pub async fn a_token_gains_nothing_from_an_operation(shop: Shop) {
    let all = [
        ("Item", "reserve"),
        ("Item", "read"),
        ("Item", "update"),
        ("Reservation", "create"),
    ];
    let body = json!({ "operation": "Item.reserve", "id": shop.item, "input": { "quantity": 1 } });
    for left_out in [None, Some(0), Some(1), Some(2), Some(3)] {
        let scopes: Vec<_> = (all.iter().enumerate())
            .filter(|(n, _)| Some(*n) != left_out)
            .map(|(_, (model, action))| json!({ "model": model, "action": action }))
            .collect();
        let input = json!({ "name": format!("t-{}", Uuid::new_v4()), "scopes": scopes });
        let make = json!({ "query": "mutation($input: CreateAccessTokenInput!) { createAccessToken(input: $input) { token } }", "variables": { "input": input } });
        let (_, made) = shop
            .w
            .send(Method::POST, "/graphql", &shop.ben, Some(make))
            .await;
        let token = made["data"]["createAccessToken"]["token"].as_str();
        let token = token.unwrap_or_else(|| panic!("{made}"));
        let (status, says) = shop.post(token, "execute", body.clone()).await;
        assert_eq!(
            status.is_success(),
            left_out.is_none(),
            "{left_out:?}: {says}"
        );
    }
    assert_eq!(shop.now().await.1, 1);

    // What it did for its caller without the token is not told to the token:
    // the code may have read more then. Nor is it done again.
    let (status, made) = shop.reserve(1, Some("a")).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let now = shop.now().await;
    let on = |action| json!({ "model": "Item", "action": action });
    let token = shop.w.token(&shop.ben, json!([on("reserve")])).await;
    let mut again = body.clone();
    again["retry_key"] = "a".into();
    let (status, says) = shop.post(&token, "execute", again).await;
    assert_eq!(status, StatusCode::CONFLICT, "{says}");
    assert_eq!(shop.now().await, now);

    // Another one that is for the same is told.
    let other = shop.stocked(5, 100).await;
    for record in [shop.item, other] {
        let on = |action| json!({ "model": "Item", "action": action, "record_id": record });
        let make = json!({ "model": "Reservation", "action": "create" });
        let scopes = json!([on("reserve"), on("read"), on("update"), make]);
        let mut new = body.clone();
        new["id"] = json!(record);
        new["retry_key"] = json!(format!("of {record}"));
        let token = shop.w.token(&shop.ben, scopes.clone()).await;
        let made = shop.post(&token, "execute", new.clone()).await;
        assert_eq!(made.0, StatusCode::OK, "{}", made.1);
        let token = shop.w.token(&shop.ben, scopes).await;
        assert_eq!(shop.post(&token, "execute", new).await, made);
    }
}

/// REST, GraphQL and MCP run the same thing, and tell the same of it.
pub async fn every_interface_runs_it(shop: Shop) {
    let draft = json!({ "author": shop.ada_id, "reviewer": shop.ben_id, "text": "one" });
    let body = json!({ "model": "Draft", "values": draft });
    let (_, draft) = shop.post(&shop.ada, "create", body).await;
    for (name, id, input, graphql) in [
        (
            "Item.reserve",
            json!(shop.item),
            json!({ "quantity": 1 }),
            "itemReserve(tenantId: $t, id: $id, quantity: 1, retryKey: \"k\") {
                reservation { id record { id total } } remaining note }",
        ),
        (
            "Draft.approve",
            draft["id"].clone(),
            json!({ "revision": 1 }),
            "draftApprove(tenantId: $t, id: $id, revision: 1, retryKey: \"l\") { id record { id state } }",
        ),
    ] {
        let key = if name == "Item.reserve" { "k" } else { "l" };
        let call = json!({ "operation": name, "tenant_id": shop.id, "id": id, "retry_key": key, "input": input });
        let (status, made) = shop.post(&shop.ben, "execute", call.clone()).await;
        assert_eq!(status, StatusCode::OK, "{name}: {made}");

        let mcp = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "app_execute", "arguments": call } });
        let (_, said) = (shop.w)
            .send(Method::POST, "/mcp", &shop.ben, Some(mcp))
            .await;
        assert_eq!(said["result"]["structuredContent"], made, "{said}");

        let query = format!("mutation($t: ID, $id: ID!) {{ done: {graphql} }}");
        let body = json!({ "query": query, "variables": { "t": shop.id, "id": id } });
        let (_, said) = (shop.w)
            .send(Method::POST, "/app/graphql", &shop.ben, Some(body))
            .await;
        let (done, made) = (&said["data"]["done"], &made["result"]);
        // The record comes along, read as the caller may.
        let read = |one: &Value, id: &Value, field: &str, value: Value| {
            let record = json!({ "id": id, field: value });
            assert_eq!(*one, json!({ "id": id, "record": record }), "{said}");
        };
        match made.is_string() {
            true => read(done, made, "state", json!("approved")),
            false => {
                read(
                    &done["reservation"],
                    &made["reservation"],
                    "total",
                    json!(100),
                );
                let rest = (&done["remaining"], &done["note"]);
                assert_eq!(rest, (&json!(4), &Value::Null), "{said}");
            }
        }
    }
    assert_eq!(shop.now().await.0, 4);
}

/// How long the operations of these tests may take.
pub const TIME: Duration = Duration::from_millis(1500);
