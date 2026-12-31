//! Records that come with the ones they belong to, on an app of these tests'
//! own: each caller gets what lists of them would give. On PostgreSQL and
//! SQLite.

use crate::common::app::World;
use crate::m78_statement_counts::statements;
use axum::http::{Method, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

const MODELS: &str = r#"
entity Room in [Tenant] { tenant: Tenant, name: String };
entity Tag in [Tenant] { tenant: Tenant, name: String };
entity Shelf in [Tenant] {
  tenant: Tenant, name: String, room: Room,
  @reverse("shelf") items: Set<Item>,
};
entity Item in [Tenant] {
  tenant: Tenant, name: String, shelf?: Shelf, owner: Human, tags: Set<Tag>,
  @reverse("item") loans: Set<Loan>,
};
entity Loan in [Tenant] {
  tenant: Tenant, item: Item, who: Human, days?: Long, note?: String, open: Bool, secret: Bool,
};
"#;

// A loan is for who has it unless it is open, its note is theirs alone, and
// what a secret one is of is for nobody. An item's tags are for its owner.
const RULES: &str = r#"
permit (principal, action in [Action::"read", Action::"create"], resource is Room)
when { principal in resource.tenant.member };
permit (principal, action in [Action::"read", Action::"create"], resource is Tag)
when { principal in resource.tenant.member };
permit (principal, action in [Action::"read", Action::"create"], resource is Shelf)
when { principal in resource.tenant.member };
permit (principal, action in [Action::"read", Action::"create", Action::"update"], resource is Item)
when { principal in resource.tenant.member };
permit (principal, action == Action::"read.tags", resource is Item)
when { resource.owner == principal };
permit (principal, action == Action::"create", resource is Loan)
when { principal in resource.tenant.member };
permit (principal, action == Action::"read", resource is Loan)
when { principal in resource.tenant.member && (resource.open || resource.who == principal) };
permit (principal, action == Action::"read.note", resource is Loan)
when { resource.who == principal };
permit (principal, action == Action::"read.item", resource is Loan)
unless { resource.secret };
"#;

struct House {
    w: World,
    id: Uuid,
    tokens: Vec<String>,
    items: Vec<Value>,
}

impl House {
    /// Three items on two shelves in two rooms, and the loans of two people.
    async fn new() -> Self {
        let w = World::start(crate::common::pool_with("Room", MODELS, RULES).await).await;
        let id = w.tenant("House").await;
        let mut house = Self {
            w,
            id,
            tokens: Vec::new(),
            items: Vec::new(),
        };
        let mut people = Vec::new();
        for name in ["ana", "ben"] {
            let (person, token) = house.w.person(name).await;
            house.w.join(id, person, "member").await;
            house.tokens.push(token);
            people.push(person);
        }
        let mut shelves = Vec::new();
        for (room, shelf) in [("attic", "top"), ("cellar", "low")] {
            let room = house.make(0, "Room", json!({ "name": room })).await;
            let shelf = json!({ "name": shelf, "room": room });
            shelves.push(house.make(0, "Shelf", shelf).await);
        }
        let mut tags = Vec::new();
        for name in ["old", "red", "big"] {
            tags.push(house.make(0, "Tag", json!({ "name": name })).await);
        }
        for (name, shelf, owner, its) in [
            ("drill", Some(0), 0, vec![0, 1, 2]),
            ("lamp", Some(1), 1, vec![1]),
            ("rope", None, 0, vec![]),
        ] {
            let of = json!({ "name": name, "shelf": shelf.map(|s: usize| &shelves[s]), "owner": people[owner] });
            let item = house.make(0, "Item", of).await;
            for tag in its {
                let add =
                    json!({ "model": "Item", "id": item, "field": "tags", "member": tags[tag] });
                let (status, said) = house.ask(owner, "members", add).await;
                assert_eq!(status, StatusCode::OK, "{said}");
            }
            house.items.push(item);
        }
        for (item, who, days, open, secret) in [
            (0, 0, Some(3), true, false),
            (0, 1, Some(9), true, false),
            (0, 1, Some(5), false, false),
            (0, 0, None, true, false),
            (0, 0, Some(20), true, true),
            (1, 1, Some(1), false, false),
        ] {
            let loan = json!({ "item": house.items[item], "who": people[who], "days": days,
                "note": "mine", "open": open, "secret": secret });
            house.make(who, "Loan", loan).await;
        }
        house
    }

    async fn make(&self, by: usize, model: &str, values: Value) -> Value {
        let made = json!({ "model": model, "values": values });
        let (status, made) = self.ask(by, "create", made).await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        made["id"].clone()
    }

    async fn ask(&self, by: usize, call: &str, body: Value) -> (StatusCode, Value) {
        self.ask_as(&self.tokens[by], call, body).await
    }

    async fn ask_as(&self, token: &str, call: &str, mut body: Value) -> (StatusCode, Value) {
        body["tenant_id"] = json!(self.id);
        let path = format!("/app/{call}");
        self.w.send(Method::POST, &path, token, Some(body)).await
    }

    async fn items(&self, by: usize, body: Value) -> Vec<Value> {
        let (status, page) = self.ask(by, "list", body).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        page["items"].as_array().unwrap().clone()
    }

    /// What a list or a get that may not be asked says.
    async fn refused(&self, body: Value) -> String {
        let (status, said) = self.ask(0, "list", body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{said}");
        said.to_string()
    }
}

#[tokio::test]
#[ignore]
async fn related_records_are_what_a_list_of_them_gives() {
    let h = House::new().await;
    for by in [0, 1] {
        for sort in [None, Some(("days", false)), Some(("days", true))] {
            for limit in [1, 2, 10] {
                let sort = sort.map(|(field, desc)| json!({ "field": field, "desc": desc }));
                let items = (h.items(
                    by,
                    json!({ "model": "Item", "fields": ["name"], "related": [
                    { "field": "loans", "sort": sort, "limit": limit } ] }),
                ))
                .await;
                assert_eq!(items.len(), 3);
                for item in items {
                    let own = json!([{ "field": "item", "op": "eq", "value": item["id"] }]);
                    let ask =
                        json!({ "model": "Loan", "filters": own, "sort": sort, "limit": limit });
                    assert_eq!(
                        item["loans"],
                        json!(h.items(by, ask).await),
                        "{by} {sort:?} {limit}"
                    );
                }
            }
        }
    }
    // One of another's that is not open is not there, nor is a secret one; a
    // note is there for who has the loan.
    let loans = json!({ "model": "Item", "id": h.items[0], "related": [
        { "field": "loans", "as": "last", "fields": ["days", "note"], "sort": { "field": "days", "desc": true } } ] });
    for (by, days) in [(0, json!([9, 3, null])), (1, json!([9, 5, 3, null]))] {
        let (_, item) = h.ask(by, "get", loans.clone()).await;
        let found: Vec<&Value> = (item["last"].as_array().unwrap().iter())
            .map(|l| &l["days"])
            .collect();
        assert_eq!(json!(found), days);
        for loan in item["last"].as_array().unwrap() {
            let own = [json!(3), Value::Null].contains(&loan["days"]) == (by == 0);
            assert_eq!(loan["note"].is_string(), own, "{by}: {loan}");
            assert!(loan.as_object().unwrap().keys().all(|k| k != "#parent"));
        }
    }
}

#[tokio::test]
#[ignore]
async fn sets_nest_and_references_are_followed_over_several_steps() {
    let h = House::new().await;
    // The tags of an item are for its owner.
    let ask = json!({ "model": "Item", "fields": ["name", "shelf.room.name"], "sort": { "field": "name" },
        "related": [{ "field": "tags", "fields": ["name"], "sort": { "field": "name" }, "limit": 2 }] });
    let short = |items: Vec<Value>| -> Value {
        let tags = |i: &Value| -> Vec<Value> {
            (i["tags"].as_array().unwrap().iter())
                .map(|t| t["name"].clone())
                .collect()
        };
        (items.iter())
            .map(|i| json!([i["name"], i["shelf.room.name"], tags(i)]))
            .collect()
    };
    assert_eq!(
        short(h.items(0, ask.clone()).await),
        json!([
            ["drill", "attic", ["big", "old"]],
            ["lamp", "cellar", []],
            ["rope", null, []]
        ])
    );
    assert_eq!(
        short(h.items(1, ask).await),
        json!([
            ["drill", "attic", []],
            ["lamp", "cellar", ["red"]],
            ["rope", null, []]
        ])
    );
    // Down from a loan to the other items of its item's shelf, and their
    // loans: two loans of one item have the same ones.
    let deep = json!({ "model": "Loan", "fields": ["days"], "filters": [{ "field": "days", "op": "ge", "value": 3 }],
        "related": [{ "field": "item.shelf.items", "as": "near", "fields": ["name"],
            "related": [{ "field": "loans", "fields": ["item.shelf.name"], "limit": 1 }] }] });
    let loans = h.items(1, deep).await;
    assert_eq!(loans.len(), 4);
    for loan in loans {
        // Of a secret loan the item is hidden, and so what is near it.
        let near = loan["near"].as_array().unwrap();
        assert_eq!(near.len(), usize::from(loan["days"] != 20), "{loan}");
        for item in near {
            assert_eq!(item["name"], "drill");
            assert_eq!(item["loans"].as_array().unwrap().len(), 1);
            assert_eq!(item["loans"][0]["item.shelf.name"], "top");
        }
    }
}

#[tokio::test]
#[ignore]
async fn one_record_meets_every_condition_of_has() {
    let h = House::new().await;
    let long_and_open = [
        json!({ "field": "days", "op": "ge", "value": 5 }),
        json!({ "field": "open", "op": "eq", "value": true }),
    ];
    let has = |filters: Value| json!({ "model": "Item", "filters": [{ "field": "loans", "op": "has", "filters": filters }] });
    // Ben's loan of 9 days is open. To Ana his of 5 is not there.
    assert_eq!(h.items(1, has(json!(long_and_open))).await.len(), 1);
    let closed = json!([{ "field": "open", "op": "eq", "value": false }]);
    assert_eq!(h.items(0, has(closed.clone())).await.len(), 0);
    assert_eq!(h.items(1, has(closed)).await.len(), 2);
    let whose = json!([{ "field": "item", "op": "has", "filters": [{ "field": "name", "op": "eq", "value": "lamp" }] }]);
    assert_eq!(h.items(1, has(whose)).await.len(), 1);
    // Each of two conditions apart may be met by a loan of its own.
    let apart = |op: &str, days: i64| json!({ "field": "days", "op": op, "value": days });
    assert_eq!(
        h.items(1, has(json!([apart("ge", 9), apart("le", 3)])))
            .await
            .len(),
        0
    );
}

#[tokio::test]
#[ignore]
async fn what_may_not_be_asked_is_refused_before_anything_is_read() {
    let h = House::new().await;
    // Refused where there is no record as well.
    let none = json!([{ "field": "name", "op": "eq", "value": "no such item" }]);
    let ask = |related: Value| json!({ "model": "Item", "filters": none, "related": related });
    for (related, says) in [
        (json!([{ "field": "name" }]), "no set and no reverse"),
        (json!([{ "field": "nothing" }]), "no field `nothing`"),
        (
            json!([{ "field": "loans", "fields": ["nothing"] }]),
            "no field `nothing`",
        ),
        (
            json!([{ "field": "loans" }, { "field": "loans", "limit": 1 }]),
            "another name",
        ),
        (json!([{ "field": "loans", "as": "name" }]), "another name"),
        (
            json!([{ "field": "loans", "limit": 500 }]),
            "10000 is the most",
        ),
        (
            json!([{ "field": "loans", "related": [{ "field": "item.loans", "related": [{ "field": "item.loans",
                "related": [{ "field": "item.loans", "related": [{ "field": "item.loans" }] }] }] }] }]),
            "4 deep",
        ),
    ] {
        let said = h.refused(ask(related)).await;
        assert!(said.contains(says), "{said}");
    }
    let far = json!({ "model": "Loan", "fields": ["item.shelf.room.tenant.name.more"] });
    assert!(h.refused(far).await.contains("more than 4"));

    // A token for items reads their loans only if it is for those too.
    let related = json!({ "model": "Item", "related": [{ "field": "loans" }] });
    let of = |model: &str| json!({ "tenant_id": h.id, "model": model, "action": "read" });
    let one = h.w.token(&h.tokens[0], json!([of("Item")])).await;
    let (status, said) = h.ask_as(&one, "list", related.clone()).await;
    assert_ne!(status, StatusCode::OK, "{said}");
    let both =
        h.w.token(&h.tokens[0], json!([of("Item"), of("Loan")]))
            .await;
    let (status, said) = h.ask_as(&both, "list", related.clone()).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    // Nor does one from outside get any.
    let (_, stranger) = h.w.person("eve").await;
    let (status, _) = h.ask_as(&stranger, "list", related).await;
    assert_ne!(status, StatusCode::OK);
}

/// The members of a set, and what may be done with each record: a list says
/// what `/app/members` and `/app/check` say of each.
#[tokio::test]
#[ignore]
async fn a_list_says_who_is_in_a_set_and_what_may_be_done() {
    let h = House::new().await;
    let actions = ["update", "delete", "read.tags"];
    let ask = json!({ "model": "Item", "fields": ["name"], "sets": ["tags"], "actions": actions });
    let mut seen = std::collections::BTreeSet::new();
    for by in [0, 1] {
        let (status, page) = h.ask(by, "list", ask.clone()).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let items = page["items"].as_array().unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(page["allowed"].as_object().unwrap().len(), 3);
        for item in items {
            let id = item["id"].as_str().unwrap();
            let path = format!(
                "/app/members?tenant_id={}&model=Item&id={id}&field=tags",
                h.id
            );
            let (status, its) = h.w.send(Method::GET, &path, &h.tokens[by], None).await;
            let its = match status {
                StatusCode::OK => (its["items"].as_array().unwrap().iter())
                    .map(|m| m["id"].clone())
                    .collect(),
                _ => Value::Null,
            };
            assert_eq!(item["tags"], its, "{by} {item}");
            seen.insert(its.as_array().map(Vec::len));
            let mut may = Vec::new();
            for action in actions {
                let check = json!({ "model": "Item", "id": id, "action": action });
                if h.ask(by, "check", check).await.1["allowed"] == true {
                    may.push(action);
                }
            }
            assert_eq!(page["allowed"][id], json!(may), "{by} {item}");
            // One record has them too, and so have related ones.
            let one = json!({ "model": "Item", "id": id, "sets": ["tags"] });
            assert_eq!(h.ask(by, "get", one).await.1["tags"], its);
        }
        let near = json!({ "model": "Shelf", "related": [{ "field": "items", "fields": ["name"], "sets": ["tags"] }] });
        for shelf in h.items(by, near).await {
            for item in shelf["items"].as_array().unwrap() {
                assert!(items.contains(item), "{by} {item}");
            }
        }
    }
    // Sets of no member, of some, and of those the caller may not see.
    assert_eq!(seen, [None, Some(0), Some(1), Some(3)].into());

    // An empty question has an empty answer, and one asked twice has one.
    for (actions, may) in [
        (json!([]), json!([])),
        (json!(["read", "read"]), json!(["read"])),
    ] {
        let (_, page) = h
            .ask(0, "list", json!({ "model": "Item", "actions": actions }))
            .await;
        let said = page["allowed"].as_object().unwrap();
        assert_eq!(said.len(), 3, "{page}");
        assert!(said.values().all(|v| *v == may), "{page}");
    }
    // A long one is refused before it is read.
    let many: Vec<String> = (0..60_000).map(|i| format!("a{i}")).collect();
    let started = std::time::Instant::now();
    let said = h.refused(json!({ "model": "Item", "actions": many })).await;
    assert!(said.contains("20 actions"), "{said}");
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());

    // Nothing is asked for: nothing is said.
    let (_, page) = h.ask(0, "list", json!({ "model": "Item" })).await;
    assert!(page.get("allowed").is_none(), "{page}");
    assert!(page["items"][0].get("tags").is_none(), "{page}");

    // A set with more than come along: the first of them.
    for i in 0..99 {
        let tag = h.make(0, "Tag", json!({ "name": format!("t{i}") })).await;
        let add = json!({ "model": "Item", "id": h.items[0], "field": "tags", "member": tag });
        assert_eq!(h.ask(0, "members", add).await.0, StatusCode::OK);
    }
    let path = format!(
        "/app/members?tenant_id={}&model=Item&id={}&field=tags&limit=100",
        h.id,
        h.items[0].as_str().unwrap()
    );
    let (_, first) = h.w.send(Method::GET, &path, &h.tokens[0], None).await;
    let first: Vec<Value> = (first["items"].as_array().unwrap().iter())
        .map(|m| m["id"].clone())
        .collect();
    let one = json!({ "model": "Item", "id": h.items[0], "sets": ["tags"] });
    let (_, item) = h.ask(0, "get", one).await;
    assert_eq!(first.len(), 100);
    assert_eq!(item["tags"], json!(first));

    // What may not be asked is refused, whether or not there are records.
    let none = json!([{ "field": "name", "op": "eq", "value": "no such item" }]);
    for (more, says) in [
        (json!({ "sets": ["name"] }), "is not a set"),
        (json!({ "sets": ["loans"] }), "has no field"),
        (json!({ "actions": ["fly"] }), "no action"),
        (json!({ "actions": vec!["update"; 21] }), "20 actions"),
        // What GraphQL asks for within an answer is not a field of REST.
        (json!({ "asked": [] }), "asked"),
        (
            json!({ "sets": ["tags"], "related": [{ "field": "tags" }] }),
            "another name",
        ),
        (
            json!({ "sets": ["tags", "tags"], "limit": 1000 }),
            "ids of sets",
        ),
    ] {
        let mut ask = json!({ "model": "Item", "filters": none });
        ask.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let said = h.refused(ask).await;
        assert!(said.contains(says), "{said}");
    }

    // A token that only reads is allowed to change nothing.
    let read = json!([{ "tenant_id": h.id, "model": "Item", "action": "read" }]);
    let token = h.w.token(&h.tokens[0], read).await;
    let ask = json!({ "model": "Item", "actions": ["read", "update"] });
    let (status, page) = h.ask_as(&token, "list", ask).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    for (id, may) in page["allowed"].as_object().unwrap() {
        assert_eq!(*may, json!(["read"]), "{id}");
    }
}

/// Three for a list, one for each time related records or a set are asked
/// for, and one for the actions, however many records there are.
#[tokio::test]
#[ignore = "counts the statements of the whole process: run it alone"]
async fn a_level_is_one_statement() {
    statements::watch();
    let h = House::new().await;
    for limit in [1, 3] {
        for (asked, more) in [
            (json!({}), 0),
            (json!({ "related": [{ "field": "loans" }] }), 1),
            (
                json!({ "related": [{ "field": "loans" }, { "field": "tags" }] }),
                2,
            ),
            (
                json!({ "related": [{ "field": "shelf.items", "related": [{ "field": "loans" }] }] }),
                2,
            ),
            (json!({ "sets": ["tags"] }), 1),
            (json!({ "actions": ["update", "delete"] }), 1),
            (json!({ "actions": [] }), 0),
        ] {
            let mut ask = json!({ "model": "Item", "sort": { "field": "name" }, "limit": limit });
            ask.as_object_mut()
                .unwrap()
                .extend(asked.as_object().unwrap().clone());
            let mut fewest = usize::MAX;
            for _ in 0..12 {
                let count = statements::Count::start();
                h.items(0, ask.clone()).await;
                fewest = fewest.min(count.end());
            }
            assert_eq!(fewest, 3 + more, "{limit} {asked}");
        }
    }
}
