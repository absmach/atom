//! One call of an operation, with inputs left out, null and given, over REST,
//! GraphQL and MCP: the same answer, and the same call to a retry key. On
//! PostgreSQL and SQLite.

use crate::common::{app::World, db::query_scalar};
use atom_app::operations::Operations;
use axum::http::{Method, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

const MODELS: &str = r#"
entity Item in [Tenant] { tenant: Tenant, @revision version: Long, name: String, seen?: String };
action "tell" appliesTo { principal: [Human], resource: [Item] };
"#;

const RULES: &str = r#"
permit (principal, action in [Action::"read", Action::"create", Action::"update", Action::"tell"], resource is Item)
when { principal in resource.tenant.member };
"#;

// An input may have the name that a write has for the record's revision.
const SETTINGS: &str = r#"
runtime = "atom"
[operations."Item.tell"]
input = { "note?" = "String", "revision?" = "String", "count?" = "Long" }
result = "Item"
handler = "operations/tell.ts#tell"
"#;

const TELL: &str = r#"
import type { Operation } from "./atom"

export const tell: Operation<"Item.tell"> = async ({ db, target, fail }, input) => {
  if (input.note === "no") fail("not this one")
  const all = input as Record<string, unknown>
  const seen = ["note", "revision", "count"].map((name) => (name in all ? String(all[name]) : "-"))
  await db.Item.update(target, { seen: seen.join(" ") }, (await db.Item.get(target)).version)
  return target
}
"#;

const WAYS: [&str; 3] = ["REST", "GraphQL", "MCP"];

struct Shop {
    w: World,
    id: Uuid,
    token: String,
    item: String,
}

impl Shop {
    async fn new() -> Self {
        let files = [("operations/tell.ts", TELL)];
        let db = crate::common::pool_for("Item", MODELS, RULES, SETTINGS, &files).await;
        let mut w = World::start(db).await;
        let app = atom_app::atom_project().expect("app");
        let code = atom_js::with_scripts(app, Operations::new()).await;
        w.state = w.state.with_operations(code.expect("scripts"));
        let id = w.tenant("Shop").await;
        let (person, token) = w.person("ana").await;
        w.join(id, person, "member").await;
        let make = json!({ "tenant_id": id, "model": "Item", "values": { "name": "one" } });
        let (_, made) = w
            .send(Method::POST, "/app/create", &token, Some(make))
            .await;
        let item = made["id"].as_str().expect("id").to_string();
        Self { w, id, token, item }
    }

    /// Call it one of the [`WAYS`]: the id it answers, or the code, where there
    /// is one, and the text of why not.
    async fn tell(
        &self,
        way: &str,
        key: &str,
        input: &Value,
    ) -> Result<String, (Option<String>, String)> {
        let call = json!({ "operation": "Item.tell", "tenant_id": self.id, "id": self.item,
            "retry_key": key, "input": input });
        let (path, body) = match way {
            "REST" => ("/app/execute", call),
            "MCP" => (
                "/mcp",
                json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                    "params": { "name": "app_execute", "arguments": call } }),
            ),
            // Every input has its variable, and one that is left out is not sent.
            _ => {
                let mut sent = input.clone();
                sent["t"] = json!(self.id);
                sent["id"] = json!(self.item);
                sent["key"] = json!(key);
                let query = "mutation($t: ID, $id: ID!, $key: String, $note: String, $revision: String, $count: Long) {
                    itemTell(tenantId: $t, id: $id, retryKey: $key, note: $note, revision: $revision, count: $count) { id }
                }";
                ("/app/graphql", json!({ "query": query, "variables": sent }))
            }
        };
        let (_, said) = self
            .w
            .send(Method::POST, path, &self.token, Some(body))
            .await;
        let text = |v: &Value| v.as_str().map(str::to_string);
        let (id, code, why) = match way {
            "REST" => (
                text(&said["result"]),
                text(&said["code"]),
                text(&said["error"]),
            ),
            // An error is a text there, without a code.
            "MCP" => {
                let of = &said["result"];
                let why = text(&of["content"][0]["text"]).filter(|_| of["isError"] == true);
                (text(&of["structuredContent"]["result"]), None, why)
            }
            _ => {
                let error = &said["errors"][0];
                let id = text(&said["data"]["itemTell"]["id"]);
                (
                    id,
                    text(&error["extensions"]["code"]),
                    text(&error["message"]),
                )
            }
        };
        match (id, code, why) {
            (Some(id), ..) => Ok(id),
            (None, code, Some(why)) if code.is_some() || way == "MCP" => Err((code, why)),
            _ => panic!("{way}: {said}"),
        }
    }

    /// What the operation saw of its inputs, how often the item was written,
    /// and the events of the shop.
    async fn now(&self) -> (String, i64, i64) {
        let get = json!({ "tenant_id": self.id, "model": "Item", "id": self.item });
        let sent = self
            .w
            .send(Method::POST, "/app/get", &self.token, Some(get));
        let (status, item) = sent.await;
        assert_eq!(status, StatusCode::OK, "{item}");
        let events = "SELECT COUNT(*) FROM event_outbox WHERE tenant_id = $1";
        let events = query_scalar::<i64>(events).bind(self.id);
        (
            item["seen"].as_str().unwrap_or_default().into(),
            item["version"].as_i64().expect("version"),
            events.fetch_one(self.w.state.pool()).await.expect("events"),
        )
    }
}

#[tokio::test]
#[ignore]
async fn a_call_is_the_same_over_every_interface() {
    let shop = Shop::new().await;
    let cases = [
        (json!({}), "- - -"),
        (json!({ "note": null }), "null - -"),
        (json!({ "note": "a" }), "a - -"),
        (json!({ "revision": "b", "count": null }), "- b null"),
        (
            json!({ "note": "a", "revision": null, "count": 3 }),
            "a null 3",
        ),
    ];
    for first in WAYS {
        let mut events_of_one = None;
        for (n, (input, seen)) in cases.iter().enumerate() {
            let key = format!("{first}-{n}");
            let (_, version, events) = shop.now().await;
            let made = shop.tell(first, &key, input).await;
            assert_eq!(made, Ok(shop.item.clone()), "{first} {input}");
            let now = shop.now().await;
            assert_eq!((now.0.as_str(), now.1), (*seen, version + 1), "{first}");
            let of_one = now.2 - events;
            assert!(of_one > 0 && *events_of_one.get_or_insert(of_one) == of_one);
            // Again, over each: the same call, which was made.
            for way in WAYS {
                let again = shop.tell(way, &key, input).await;
                assert_eq!(again, made, "{first}, then {way}: {input}");
                // Another under its key is refused.
                let (other, _) = &cases[(n + 1) % cases.len()];
                let (code, why) = shop.tell(way, &key, other).await.expect_err("another");
                assert!(why.contains("retry_key"), "{first}, then {way}: {why}");
                if way != "MCP" {
                    assert_eq!(code.as_deref(), Some("CONFLICT"), "{way}: {other}");
                }
            }
            assert_eq!(shop.now().await, now, "{first}: made once");
        }
    }
}

#[tokio::test]
#[ignore]
async fn a_refusal_is_the_same_over_every_interface() {
    let shop = Shop::new().await;
    let before = shop.now().await;
    let input = json!({ "note": "no" });
    let refused = shop.tell("REST", "k", &input).await.expect_err("refused");
    assert!(refused.1.contains("not this one"), "{refused:?}");
    for way in WAYS {
        let (code, why) = shop.tell(way, "k", &input).await.expect_err("refused");
        assert_eq!(why, refused.1, "{way}");
        assert!(way == "MCP" || code == refused.0, "{way}: {code:?}");
    }
    assert_eq!(shop.now().await, before);
}
