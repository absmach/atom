//! The GraphQL made for an app: the same records as over REST for each
//! caller, with types, and the same writes and operations. On PostgreSQL and
//! SQLite.

use crate::common::app::World;
use crate::m78_statement_counts::statements;
use atom_app::operations::Operations;
use axum::http::{Method, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

// A size is there to be no name in GraphQL, and News to be its own plural.
const MODELS: &str = r#"
entity Color enum ["red", "blue"];
entity Size enum ["S", "2XL"];
entity Shelf in [Tenant] {
  tenant: Tenant, name: String,
  @reverse("shelf") items: Set<Item>,
};
entity Tag in [Tenant] { tenant: Tenant, name: String };
entity Item in [Tenant] {
  tenant: Tenant, @revision version: Long, @search name: String, owner: Human,
  color?: Color, size?: Size, shelf?: Shelf,
  price?: Long, @type("bigint") left: Long, @type("timestamp") due?: Long,
  @type("json") about?: String, tags: Set<Tag>,
};
entity News in [Tenant] { tenant: Tenant, text: String };
action "take", "handOver" appliesTo { principal: [Human], resource: [Item] };
"#;

// The price is for the owner of an item, who may hand it over too. News is only
// read.
const RULES: &str = r#"
permit (principal, action in [Action::"read", Action::"create", Action::"delete"], resource is Shelf)
when { principal in resource.tenant.member };
permit (principal, action in [Action::"read", Action::"create"], resource is Tag)
when { principal in resource.tenant.member };
permit (principal, action == Action::"read", resource is News)
when { principal in resource.tenant.member };
permit (principal, action in [Action::"read", Action::"create", Action::"update", Action::"take"], resource is Item)
when { principal in resource.tenant.member };
permit (principal, action in [Action::"read.price", Action::"handOver"], resource is Item)
when { resource.owner == principal };
"#;

const SETTINGS: &str = r#"
runtime = "atom"
[operations."Item.take"]
input = { id = "Long", "color?" = "Color" }
result = "Item"
handler = "operations/take.ts#take"
"#;

const TAKE: &str = r#"
import type { Operation } from "./atom"

export const take: Operation<"Item.take"> = async ({ db, target, fail }, input) => {
  if (input.id > 5n) fail("five at most")
  await db.Item.update(target, { left: { add: -input.id }, color: input.color ?? "red" }, (await db.Item.get(target)).version)
  return target
}
"#;

struct Shop {
    w: World,
    id: Uuid,
    tokens: Vec<String>,
    people: Vec<Uuid>,
}

impl Shop {
    async fn new() -> Self {
        let files = [("operations/take.ts", TAKE)];
        let db = crate::common::pool_for("Item", MODELS, RULES, SETTINGS, &files).await;
        let mut w = World::start(db).await;
        let app = atom_app::atom_project().expect("app");
        let code = atom_js::with_scripts(app, Operations::new()).await;
        w.state = w.state.with_operations(code.expect("scripts"));
        let id = w.tenant("Shop").await;
        let mut shop = Self {
            w,
            id,
            tokens: Vec::new(),
            people: Vec::new(),
        };
        for name in ["ana", "ben"] {
            let (person, token) = shop.w.person(name).await;
            shop.w.join(id, person, "member").await;
            shop.tokens.push(token);
            shop.people.push(person);
        }
        shop
    }

    async fn send(&self, token: &str, query: &str, variables: Value) -> Value {
        let body = json!({ "query": query, "variables": variables });
        let sent = self.w.send(Method::POST, "/app/graphql", token, Some(body));
        let (status, said) = sent.await;
        assert_eq!(status, StatusCode::OK, "{said}");
        said
    }

    /// The data of a request that is answered in full.
    async fn ask(&self, by: usize, query: &str, mut variables: Value) -> Value {
        variables["t"] = json!(self.id);
        let said = self.send(&self.tokens[by], query, variables).await;
        assert!(said["errors"].is_null(), "{said}");
        said["data"].clone()
    }

    /// What is wrong with one that is not: its message, and its code.
    async fn refused(&self, by: usize, query: &str, mut variables: Value) -> (String, String) {
        variables["t"] = json!(self.id);
        let said = self.send(&self.tokens[by], query, variables).await;
        let error = &said["errors"][0];
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        assert!(error.is_object(), "{said}");
        (text(&error["message"]), text(&error["extensions"]["code"]))
    }

    async fn rest(&self, by: usize, call: &str, mut body: Value) -> Value {
        body["tenant_id"] = json!(self.id);
        let path = format!("/app/{call}");
        let sent = self
            .w
            .send(Method::POST, &path, &self.tokens[by], Some(body));
        let (status, said) = sent.await;
        assert!(status.is_success(), "{said}");
        said
    }

    /// Two shelves with items of both people, tagged.
    async fn filled() -> (Self, Vec<String>) {
        let shop = Self::new().await;
        let mut items = Vec::new();
        let make = "mutation($t: ID, $name: String!) { createShelf(tenantId: $t, input: { name: $name }) { id } }";
        for shelf in ["top", "low"] {
            let made = shop.ask(0, make, json!({ "name": shelf })).await;
            let shelf_id = &made["createShelf"]["id"];
            for (n, by) in [(1, 0), (2, 1), (3, 0)] {
                let input = json!({ "name": format!("{shelf} {n}"), "owner": shop.people[by], "color": if n == 1 { "red" } else { "blue" },
                    "size": "2XL", "shelf": shelf_id, "price": n * 100, "left": 9007199254740993i64,
                    "due": 1893456000 + n, "about": { "n": [n, null] } });
                let made = shop.ask(by, "mutation($t: ID, $input: ItemInput!) {
                    createItem(tenantId: $t, input: $input) { id revision record { name shelf { name } } }
                }", json!({ "input": input })).await;
                let made = &made["createItem"];
                assert_eq!(
                    made["record"],
                    json!({ "name": format!("{shelf} {n}"), "shelf": { "name": shelf } })
                );
                items.push(made["id"].as_str().unwrap().to_string());
            }
        }
        (shop, items)
    }
}

#[tokio::test]
#[ignore]
async fn a_nested_answer_is_what_rest_says() {
    let (shop, _) = Shop::filled().await;
    for by in [0, 1] {
        let data = shop
            .ask(
                by,
                r#"query($t: ID, $n: Int) {
                  shelves(tenantId: $t, sort: { field: name }) {
                    total next
                    nodes {
                      id name
                      dear: items(filter: { price: { ge: 200 } }, sort: { field: price, desc: true }, first: $n) { ...I }
                      items(sort: { field: name }, first: 2) { ...I shelf { name items(first: 1) { __typename } } }
                    }
                  }
                }
                fragment I on Item { id name color size shelf { id } shelfId owner { id } ownerId price left due about version }"#,
                json!({ "n": 5 }),
            )
            .await;
        let shelves = &data["shelves"];
        assert_eq!(
            (&shelves["total"], &shelves["next"]),
            (&json!(2), &Value::Null)
        );
        assert_eq!(shelves["nodes"][0]["name"], "low");
        for shelf in shelves["nodes"].as_array().unwrap() {
            let own = json!({ "field": "shelf", "op": "eq", "value": shelf["id"] });
            let dear = json!({ "field": "price", "op": "ge", "value": 200 });
            for (field, filters, sort, limit) in [
                (
                    "dear",
                    json!([own, dear]),
                    json!({ "field": "price", "desc": true }),
                    5,
                ),
                ("items", json!([own]), json!({ "field": "name" }), 2),
            ] {
                let list =
                    json!({ "model": "Item", "filters": filters, "sort": sort, "limit": limit });
                let right = shop.rest(by, "list", list).await;
                let (got, right) = (
                    shelf[field].as_array().unwrap(),
                    right["items"].as_array().unwrap(),
                );
                assert_eq!(got.len(), right.len(), "{field}: {shelf}");
                for (got, right) in got.iter().zip(right) {
                    for name in [
                        "id", "name", "color", "size", "price", "left", "due", "about", "version",
                    ] {
                        assert_eq!(got[name], right[name], "{name}");
                    }
                    assert_eq!(got["shelfId"], right["shelf"]);
                    assert_eq!(got["shelf"]["id"], shelf["id"]);
                    assert_eq!(got["ownerId"], right["owner"]);
                }
            }
            // By price there are only one's own: another's is hidden.
            assert_eq!(shelf["dear"].as_array().unwrap().len(), 1);
            assert_eq!(shelf["items"][0]["shelf"]["items"][0]["__typename"], "Item");
        }
    }
}

#[tokio::test]
#[ignore]
async fn pages_filters_and_single_records() {
    let (shop, items) = Shop::filled().await;
    // Every page once, by a sort that has equals.
    let page = "query($t: ID, $after: String) { items(tenantId: $t, sort: { field: color }, first: 4, after: $after) { nodes { id } next } }";
    let (mut seen, mut after) = (Vec::new(), Value::Null);
    loop {
        let data = shop.ask(0, page, json!({ "after": after })).await;
        let nodes = data["items"]["nodes"].as_array().unwrap().clone();
        seen.extend(nodes.iter().map(|n| n["id"].as_str().unwrap().to_string()));
        after = data["items"]["next"].clone();
        if after.is_null() {
            break;
        }
    }
    let mut all = items.clone();
    seen.sort();
    all.sort();
    assert_eq!(seen, all);

    let count = "query($t: ID, $f: ItemFilter) { items(tenantId: $t, filter: $f) { total } }";
    for (filter, total) in [
        (json!({}), 6),
        (json!({ "color": { "eq": "red" } }), 2),
        (
            json!({ "color": { "in": ["red", "blue"] }, "name": { "eq": "top 1" } }),
            1,
        ),
        // One stands for a list of one.
        (
            json!({ "color": { "in": "red" }, "name": { "in": "low 1" } }),
            1,
        ),
        (json!({ "shelf": { "name": { "eq": "low" } } }), 3),
        (
            json!({ "shelf": { "items": { "price": { "eq": 300 }, "name": { "eq": "low 3" } } } }),
            3,
        ),
        (
            json!({ "shelf": { "items": { "price": { "eq": 300 }, "name": { "eq": "low 1" } } } }),
            0,
        ),
        (json!({ "due": { "gt": 1893456001, "le": 1893456002 } }), 2),
        (json!({ "shelfId": { "isNull": false } }), 6),
        (json!({ "price": { "isNull": true } }), 0),
        (json!({ "tags": {} }), 0),
        (json!({ "about": { "isNull": true } }), 0),
    ] {
        let data = shop.ask(0, count, json!({ "f": filter })).await;
        assert_eq!(data["items"]["total"], total, "{filter}");
    }
    // Under two names, each has what it asks for.
    let both = shop.ask(0, "query($t: ID) { items(tenantId: $t, sort: { field: name }, first: 1) { a: nodes { x: name } b: nodes { x: color shelf { name } } } }", json!({})).await;
    assert_eq!(
        both["items"],
        json!({ "a": [{ "x": "low 1" }], "b": [{ "x": "red", "shelf": { "name": "low" } }] })
    );
    let found = shop
        .ask(
            0,
            "query($t: ID) { items(tenantId: $t, search: \"LOW\") { nodes { name } } }",
            json!({}),
        )
        .await;
    assert_eq!(found["items"]["nodes"].as_array().unwrap().len(), 3);

    let one = "query($t: ID, $id: ID!, $more: Boolean!) { item(tenantId: $t, id: $id) { name shelf @include(if: $more) { name } } newsList(tenantId: $t) { nodes { text } } news(tenantId: $t, id: $id) { text } }";
    let data = shop
        .ask(0, one, json!({ "id": items[0], "more": false }))
        .await;
    assert_eq!(
        data,
        json!({ "item": { "name": "top 1" }, "newsList": { "nodes": [] }, "news": null })
    );
    let data = shop
        .ask(0, one, json!({ "id": items[0], "more": true }))
        .await;
    assert_eq!(data["item"]["shelf"]["name"], "top");
}

#[tokio::test]
#[ignore]
async fn writes_are_those_of_rest() {
    let (shop, items) = Shop::filled().await;
    let update = "mutation($t: ID, $id: ID!, $v: Long!, $set: ItemSet, $add: ItemAdd, $key: String) {
        updateItem(tenantId: $t, id: $id, revision: $v, set: $set, add: $add, retryKey: $key) { id revision record { name left color } }
    }";
    let change = json!({ "id": items[0], "v": 0, "set": { "name": "new", "color": null }, "add": { "left": -3 }, "key": "once" });
    let first = shop
        .ask(
            0,
            "query($t: ID, $id: ID!) { item(tenantId: $t, id: $id) { version } }",
            json!({ "id": items[0] }),
        )
        .await;
    let mut change = change;
    change["v"] = first["item"]["version"].clone();
    let done = shop.ask(0, update, change.clone()).await["updateItem"].clone();
    assert_eq!(
        done["record"],
        json!({ "name": "new", "left": 9007199254740990i64, "color": null })
    );
    // Sent again under its name it is not made again; under another, someone
    // else wrote the record since.
    let again = shop.ask(0, update, change.clone()).await["updateItem"].clone();
    assert_eq!(
        (&again["revision"], &again["record"]["left"]),
        (&done["revision"], &done["record"]["left"])
    );
    change["key"] = json!("twice");
    let (_, code) = shop.refused(0, update, change.clone()).await;
    assert_eq!(code, "CONFLICT");
    change["v"] = done["revision"].clone();
    change["set"] = json!({ "left": 1 });
    let (says, _) = shop.refused(0, update, change).await;
    assert!(says.contains("not both"), "{says}");

    let tag = shop
        .ask(
            0,
            "mutation($t: ID) { createTag(tenantId: $t, input: { name: \"old\" }) { id } }",
            json!({}),
        )
        .await;
    let set = |what: &str| {
        format!("mutation($t: ID, $id: ID!, $v: Long!, $tag: ID!) {{ {what}ItemTags(tenantId: $t, id: $id, revision: $v, member: $tag) {{ revision record {{ tags {{ name }} }} }} }}")
    };
    let mut vars = json!({ "id": items[0], "v": done["revision"], "tag": tag["createTag"]["id"] });
    let added = shop.ask(0, &set("addTo"), vars.clone()).await["addToItemTags"].clone();
    assert_eq!(added["record"]["tags"], json!([{ "name": "old" }]));
    vars["v"] = added["revision"].clone();
    let taken = shop.ask(0, &set("removeFrom"), vars).await["removeFromItemTags"].clone();
    assert_eq!(taken["record"]["tags"], json!([]));

    // The input of an operation that has the name of an argument gives way.
    let take = "mutation($t: ID, $id: ID!, $n: Long!) { itemTake(tenantId: $t, id: $id, id_: $n, color: blue) { id record { left color } } }";
    let took = shop.ask(1, take, json!({ "id": items[0], "n": 4 })).await["itemTake"].clone();
    assert_eq!(
        took,
        json!({ "id": items[0], "record": { "left": 9007199254740986i64, "color": "blue" } })
    );
    let (says, code) = shop
        .refused(1, take, json!({ "id": items[0], "n": 6 }))
        .await;
    assert!(
        says.contains("five at most") && code == "BAD_REQUEST",
        "{says} {code}"
    );

    let shelf = shop
        .ask(
            0,
            "mutation($t: ID) { createShelf(tenantId: $t, input: { name: \"gone\" }) { id } }",
            json!({}),
        )
        .await;
    let delete = "mutation($t: ID, $id: ID!) { deleteShelf(tenantId: $t, id: $id) { id } }";
    let vars = json!({ "id": shelf["createShelf"]["id"] });
    assert_eq!(
        shop.ask(0, delete, vars.clone()).await["deleteShelf"]["id"],
        vars["id"]
    );
}

#[tokio::test]
#[ignore]
async fn what_rest_refuses_is_refused() {
    let (shop, items) = Shop::filled().await;
    let list = "query($t: ID) { items(tenantId: $t) { nodes { name } } }";
    let vars = json!({ "t": shop.id });
    let code = |said: Value| said["errors"][0]["extensions"]["code"].clone();
    assert_eq!(
        code(shop.send("", list, vars.clone()).await),
        "UNAUTHENTICATED"
    );
    let (_, stranger) = shop.w.person("eve").await;
    assert_eq!(
        code(shop.send(&stranger, list, vars.clone()).await),
        "FORBIDDEN"
    );

    // A token for items reads no shelves by them, and writes nothing.
    let scopes = json!([{ "tenant_id": shop.id, "model": "Item", "action": "read" }]);
    let token = shop.w.token(&shop.tokens[0], scopes).await;
    let said = shop.send(&token, list, vars.clone()).await;
    assert!(said["errors"].is_null(), "{said}");
    for query in [
        "query($t: ID) { items(tenantId: $t) { nodes { shelf { name } } } }",
        "query($t: ID) { items(tenantId: $t, filter: { shelf: { name: { eq: \"top\" } } }) { nodes { name } } }",
        "query($t: ID) { shelves(tenantId: $t) { nodes { items { name } } } }",
        "mutation($t: ID) { createShelf(tenantId: $t, input: { name: \"x\" }) { id } }",
    ] {
        let said = shop.send(&token, query, vars.clone()).await;
        let nothing = said["data"]["shelves"]["nodes"] == json!([]);
        assert!(said["errors"].is_array() || nothing, "{query}: {said}");
    }

    for (query, says) in [
        ("query($t: ID) { items(tenantId: $t, first: 1000) { nodes { shelf { items(first: 100) { id } } } } }", "10000 is the most"),
        ("query($t: ID) { items(tenantId: $t, first: 0) { total } }", "1 or more"),
        ("query($t: ID) { items(tenantId: $t, after: \"nonsense\") { total } }", "`next` of a page"),
        ("query($t: ID) { items(tenantId: $t, filter: { name: { eq: null } }) { total } }", "is null"),
        ("query($t: ID) { items(tenantId: $t, filter: { name: null }) { total } }", "is null"),
        ("query($t: ID) { items(tenantId: $t) { nodes { nothing } } }", "nothing"),
        ("query($t: ID) { items(tenantId: $t) { nodes { allowed(actions: [FLY]) } } }", "FLY"),
        ("query($t: ID) { items(tenantId: $t) { nodes { ...A ...B } } } fragment A on Item { allowed(actions: [UPDATE]) } fragment B on Item { allowed(actions: [TAKE]) }", "differing arguments"),
        (&format!("query($t: ID) {{ items(tenantId: $t) {{ nodes {{ allowed(actions: [{}]) }} }} }}", ["UPDATE"; 21].join(" ")), "20 actions"),
        // Nobody may do anything with one but read it.
        ("query($t: ID) { newsList(tenantId: $t) { nodes { allowed(actions: [UPDATE]) } } }", "allowed"),
        ("mutation($t: ID) { createNews(tenantId: $t, input: { text: \"x\" }) { id } }", "createNews"),
        ("{ __schema { types { name } } }", "introspection is off"),
    ] {
        let (said, _) = shop.refused(0, query, json!({})).await;
        assert!(said.contains(says), "{query}: {said}");
    }
    // No record is the same as one that is not theirs to read.
    let (_, code) = shop
        .refused(
            0,
            "mutation($t: ID, $id: ID!) { deleteShelf(tenantId: $t, id: $id) { id } }",
            json!({ "id": items[0] }),
        )
        .await;
    assert!(
        ["NOT_FOUND", "FORBIDDEN"].contains(&code.as_str()),
        "{code}"
    );
}

#[tokio::test]
#[ignore]
async fn a_mutation_that_is_there_twice_is_refused() {
    let shop = Shop::new().await;
    let made = r#"createTag(tenantId: $t, input: { name: "One" })"#;
    let tags = "query($t: ID) { tags(tenantId: $t) { total } }";
    for query in [
        format!("mutation($t: ID) {{ {made} {{ id }} {made} {{ record {{ name }} }} }}"),
        format!("mutation($t: ID) {{ {made} {{ id }} ...More }} fragment More on Mutation {{ {made} {{ id }} }}"),
        format!("mutation($t: ID) {{ {made} {{ id }} ... on Mutation {{ createTag(tenantId: $t, input: {{ name: \"Two\" }}) {{ id }} }} }}"),
    ] {
        let (says, _) = shop.refused(0, &query, json!({})).await;
        assert!(says.contains("`createTag` is there twice"), "{says}");
    }
    assert_eq!(shop.ask(0, tags, json!({})).await["tags"]["total"], 0);
    // Under two names it is two.
    let two = format!("mutation($t: ID) {{ {made} {{ id }} other: {made} {{ id }} }}");
    shop.ask(0, &two, json!({})).await;
    assert_eq!(shop.ask(0, tags, json!({})).await["tags"]["total"], 2);
}

/// The most records that a request may bring is of all it asks for.
#[tokio::test]
#[ignore]
async fn a_request_is_counted_as_a_whole() {
    let (shop, _) = Shop::filled().await;
    let of = |name: &str, first: usize, inner: usize| {
        format!("{name}: shelves(tenantId: $t, first: {first}) {{ nodes {{ items(first: {inner}) {{ name }} }} }}")
    };
    let query = |of: &[String]| format!("query($t: ID) {{ {} }}", of.join(" "));
    // 50 and 50 times 98 are 4,950 records, and so are the others.
    let two = [of("a", 50, 98), of("b", 50, 98)];
    let said = shop.ask(0, &query(&two), json!({})).await;
    assert_eq!(said["a"], said["b"]);
    let three = [&two[..], &[of("c", 50, 98)]].concat();
    let (says, _) = shop.refused(0, &query(&three), json!({})).await;
    assert!(says.contains("10000 is the most records"), "{says}");
    // What is asked for counts, also where there is nothing.
    let none = "x: tags(tenantId: $t, first: 200) { nodes { name } }".to_string();
    let (says, _) = shop
        .refused(0, &query(&[&two[..], &[none]].concat()), json!({}))
        .await;
    assert!(says.contains("10000 is the most records"), "{says}");
}

#[tokio::test]
#[ignore]
async fn a_variable_that_was_not_sent_changes_nothing() {
    let (shop, items) = Shop::filled().await;
    let read =
        "query($t: ID, $id: ID!) { item(tenantId: $t, id: $id) { version name price about } }";
    let update = "mutation($t: ID, $id: ID!, $v: Long!, $name: String!, $price: Long, $color: Color = blue, $n: Long) {
        updateItem(tenantId: $t, id: $id, revision: $v, set: { name: $name, price: $price, color: $color, about: { n: $n, all: [$n] } }) { record { name price color about } }
    }";
    let now = shop.ask(0, read, json!({ "id": items[0] })).await["item"].clone();
    let mut vars = json!({ "id": items[0], "v": now["version"], "name": "changed" });
    let done = shop.ask(0, update, vars.clone()).await["updateItem"]["record"].clone();
    assert_eq!(
        done,
        json!({ "name": "changed", "price": 100, "color": "blue", "about": { "all": [null] } })
    );
    // A null that was sent is one.
    let now = shop.ask(0, read, json!({ "id": items[0] })).await["item"].clone();
    vars["v"] = now["version"].clone();
    vars["price"] = Value::Null;
    let done = shop.ask(0, update, vars.clone()).await["updateItem"]["record"].clone();
    assert_eq!(done["price"], Value::Null);
    // Nor does it matter what else is in the document, and shares a fragment.
    vars["v"] = shop.ask(0, read, json!({ "id": items[0] })).await["item"]["version"].clone();
    let shared = "query Look($t: ID, $id: ID!, $n: Int = 1, $color: Color) { item(tenantId: $t, id: $id) { ...More } items(tenantId: $t, filter: { color: { eq: $color } }) { total } }
        mutation Change($t: ID, $id: ID!, $v: Long!, $name: String!, $price: Long, $n: Int) {
            updateItem(tenantId: $t, id: $id, revision: $v, set: { name: $name, price: $price }) { record { ...More } }
        }
        fragment More on Item { name price shelf { items(first: $n) { name } } }";
    vars["price"] = json!(7);
    let mut body = json!({ "query": shared, "operationName": "Change", "variables": vars });
    body["variables"]["t"] = json!(shop.id);
    let send = |body: Value| {
        shop.w
            .send(Method::POST, "/app/graphql", &shop.tokens[0], Some(body))
    };
    let (_, said) = send(body.clone()).await;
    let record = &said["data"]["updateItem"]["record"];
    assert_eq!(record["price"], 7, "{said}");
    assert_eq!(record["shelf"]["items"].as_array().map(Vec::len), Some(3));
    // Its own of the same document has what it says.
    body["operationName"] = json!("Look");
    body["variables"]["color"] = json!("blue");
    let (_, said) = send(body.clone()).await;
    let shelf = &said["data"]["item"]["shelf"];
    assert_eq!(shelf["items"].as_array().map(Vec::len), Some(1), "{said}");
    for (name, says) in [
        (json!("Nope"), "Unknown operation"),
        (Value::Null, "Operation name"),
    ] {
        body["operationName"] = name;
        let (_, said) = send(body.clone()).await;
        assert!(said["errors"][0].to_string().contains(says), "{said}");
    }
    // One that is needed is still missed.
    vars.as_object_mut().unwrap().remove("name");
    shop.refused(0, update, vars).await;
}

#[tokio::test]
#[ignore]
async fn what_is_under_two_aliases_is_asked_for_twice() {
    let (shop, _) = Shop::filled().await;
    let query = r#"query($t: ID) { items(tenantId: $t, sort: { field: name }, first: 1) {
        x: nodes { a: shelf { items(sort: { field: name }, first: 1) { name } } b: shelf { items(sort: { field: name }, first: 2) { name } } }
        y: nodes { a: shelf { items(sort: { field: name, desc: true }, first: 1) { name } } }
    } }"#;
    let said = shop.ask(0, query, json!({})).await;
    let named = |names: &[&str]| json!({ "items": names.iter().map(|n| json!({ "name": n })).collect::<Vec<_>>() });
    assert_eq!(
        said["items"],
        json!({
            "x": [{ "a": named(&["low 1"]), "b": named(&["low 1", "low 2"]) }],
            "y": [{ "a": named(&["low 3"]) }],
        })
    );
}

/// What GraphQL calls the actions of an item, and what `/app/check` does.
const ACTIONS: [(&str, &str); 4] = [
    ("HAND_OVER", "handOver"),
    ("UPDATE_PRICE", "update.price"),
    ("UPDATE", "update"),
    ("TAKE", "take"),
];

/// The records of an answer that say what is allowed, wherever they are in it.
fn said(of: &Value, out: &mut Vec<(String, String, Value)>) {
    match of {
        Value::Array(of) => of.iter().for_each(|v| said(v, out)),
        Value::Object(record) => {
            if let Some(may) = record.get("may") {
                let text = |name: &str| record[name].as_str().unwrap().to_string();
                out.push((text("__typename"), text("id"), may.clone()));
            }
            record.values().for_each(|v| said(v, out));
        }
        _ => {}
    }
}

#[tokio::test]
#[ignore]
async fn every_record_of_an_answer_says_what_may_be_done_with_it() {
    let (mut shop, items) = Shop::filled().await;
    // One who may only read, by its token.
    let scopes = json!(["Item", "Shelf"]
        .map(|model| json!({ "tenant_id": shop.id, "model": model, "action": "read" })));
    let token = shop.w.token(&shop.tokens[0], scopes).await;
    shop.tokens.push(token);

    let list = r#"query($t: ID, $id: ID!, $a: [ItemAction!]!) {
        items(tenantId: $t, sort: { field: name }) { nodes { ...I
            shelf { ...S items(sort: { field: name }, first: 2) { ...I shelf { ...S } } }
        } }
        shelves(tenantId: $t) { nodes { ...S mine: items(sort: { field: name, desc: true }, first: 1) { ...I } } }
        item(tenantId: $t, id: $id) { ...I shelf { ...S items { ...I } } }
    }
    fragment I on Item { __typename id may: allowed(actions: $a) }
    fragment S on Shelf { __typename id may: allowed(actions: DELETE) }"#;
    let asked = json!({ "id": items[0], "a": ACTIONS.map(|(name, _)| name) });
    let mut kinds = std::collections::BTreeSet::new();
    for by in 0..3 {
        let data = shop.ask(by, list, asked.clone()).await;
        let mut found = Vec::new();
        said(&data, &mut found);
        // 6 items, each with its shelf, 2 items of that and their shelf again;
        // 2 shelves with an item; an item, its shelf and the 3 items there.
        assert_eq!(found.len(), 6 * 6 + 2 * 2 + 5, "{data}");
        let mut checked = std::collections::HashMap::new();
        for (model, id, may) in found {
            let right = match checked.get(&id) {
                Some(right) => right,
                None => {
                    let actions = match model.as_str() {
                        "Item" => &ACTIONS[..],
                        _ => &[("DELETE", "delete")],
                    };
                    let mut right = Vec::new();
                    for (name, action) in actions {
                        let check = json!({ "model": model, "id": id, "action": action });
                        if shop.rest(by, "check", check).await["allowed"] == true {
                            right.push(*name);
                        }
                    }
                    checked.entry(id.clone()).or_insert(json!(right))
                }
            };
            assert_eq!(may, *right, "{by} {model} {id}");
            kinds.insert((by, model, may.as_array().unwrap().len()));
        }
    }
    // The owner of an item may do all of it, another but not hand it over, and
    // who only reads nothing.
    let kinds: Vec<_> = kinds
        .iter()
        .map(|(by, m, n)| (*by, m.as_str(), *n))
        .collect();
    assert_eq!(
        kinds,
        [
            (0, "Item", 3),
            (0, "Item", 4),
            (0, "Shelf", 1),
            (1, "Item", 3),
            (1, "Item", 4),
            (1, "Shelf", 1),
            (2, "Item", 0),
            (2, "Shelf", 0),
        ]
    );

    // Two questions about one record are two answers, and a write answers too.
    let write = "mutation($t: ID, $id: ID!) { itemTake(tenantId: $t, id: $id, id_: 1) { record {
        a: allowed(actions: [HAND_OVER]) b: allowed(actions: [TAKE, HAND_OVER, TAKE]) c: allowed(actions: [])
    } } }";
    for (by, a, b) in [
        (0, json!(["HAND_OVER"]), json!(["TAKE", "HAND_OVER"])),
        (1, json!([]), json!(["TAKE"])),
    ] {
        let data = shop.ask(by, write, json!({ "id": items[0] })).await;
        let right = json!({ "a": a, "b": b, "c": [] });
        assert_eq!(data["itemTake"]["record"], right, "{by}");
    }
}

/// One more for each model asked about, wherever its records are and however
/// many.
#[tokio::test]
#[ignore = "counts the statements of the whole process: run it alone"]
async fn what_is_allowed_is_one_statement_for_a_model() {
    statements::watch();
    let (shop, _) = Shop::filled().await;
    for first in [1, 6] {
        let mut took = Vec::new();
        for (item, shelf) in [
            ("name", "name"),
            ("allowed(actions: [UPDATE])", "name"),
            ("allowed(actions: [UPDATE])", "allowed(actions: [DELETE])"),
        ] {
            let query = format!(
                "query($t: ID) {{ items(tenantId: $t, first: {first}) {{ nodes {{ {item}
                    shelf {{ {shelf} items {{ {item} shelf {{ {shelf} }} }} }}
                }} }} }}"
            );
            let mut fewest = usize::MAX;
            for _ in 0..12 {
                let count = statements::Count::start();
                shop.ask(0, &query, json!({})).await;
                fewest = fewest.min(count.end());
            }
            took.push(fewest);
        }
        assert_eq!(took, [4, 5, 6], "{first}");
    }
}
