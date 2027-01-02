//! Functions and hooks: code of an app that calls other services, and that
//! they call. It has no transaction, reads as its caller, and writes through
//! operations. On PostgreSQL and SQLite, with a stand-in for the service.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use atom_api::jobs::pass;
use atom_app::jobs::account;
use atom_app::operations::Operations;
use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{any, post};
use axum::{Json, Router};
use ring::hmac;
use serde_json::{json, Value};
use tower::ServiceExt as _;
use uuid::Uuid;

use crate::common::{
    app::World,
    db::{query, query_scalar},
};

const MODELS: &str = r#"
entity Visit in [Tenant] {
  tenant: Tenant, owner: Human, kind: String, reference: String, state: String, tries: Long,
};
action "settle", "refer", "note", "ask", "remind" appliesTo { principal: [Human, ServiceAccount], resource: [Visit] };
"#;

const RULES: &str = r#"
permit (principal, action in [Action::"read", Action::"create", Action::"update", Action::"refer", Action::"ask"], resource is Visit)
when { resource.owner == principal };
permit (principal, action == Action::"note", resource is Visit)
when { resource.owner == principal && context.function == "Visit.refer" };
permit (principal, action in [Action::"read", Action::"update"], resource is Visit)
when { context.platform_roles.contains("desk") };
permit (principal, action in [Action::"settle", Action::"remind"], resource is Visit)
when { context.platform_roles.contains("desk") };
"#;

/// `HOST` is where the stand-in listens.
const SETTINGS: &str = r#"
runtime = "atom"

[functions."Visit.refer"]
input = { "then?" = "String" }
result = { reference = "String", run = "String" }
handler = "operations/lab.ts#refer"
hosts = ["HOST"]
secrets = ["APP_LAB_KEY"]

[functions."Visit.ask"]
input = { url = "String", "method?" = "String", "header?" = "String", "size?" = "Long" }
result = { said = "String" }
handler = "operations/lab.ts#ask"
hosts = ["HOST"]

[functions."Visit.remind"]
result = "Visit"
handler = "operations/lab.ts#remind"
hosts = ["HOST"]
secrets = ["APP_LAB_KEY"]

[operations."Visit.note"]
input = { reference = "String" }
result = "Visit"
handler = "operations/visit.ts#note"

[operations."Visit.settle"]
input = { state = "String" }
result = "Visit"
handler = "operations/visit.ts#settle"

[jobs.remind]
run = "Visit.remind"
after = "Visit.create"
delay = "1h"
role = "desk"

[hooks.lab]
role = "desk"
handler = "operations/lab.ts#heard"
secrets = ["APP_LAB_SIGNS"]
"#;

const LAB: &str = r#"
import type { AppFunction, Hook } from "./atom"

const LAB = "http://HOST"

// Another service does this once for a key. What came of it is written down.
export const refer: AppFunction<"Visit.refer"> = async ({ db, target, id, secrets, fetch, run, fail }, input) => {
  const visit = await db.Visit.get(target)
  const answer = await fetch(`${LAB}/orders`, {
    headers: { authorization: `Bearer ${secrets.APP_LAB_KEY}`, "idempotency-key": `${id}:order` },
    json: { kind: visit.kind, tries: visit.tries },
  })
  if (!answer.ok) fail(`the lab said ${answer.status}`)
  const reference: string = answer.json().id
  await run("Visit.note", target, { reference }, { key: `${id}:note` })
  if (input.then === "settle") await run("Visit.settle", target, { state: "done" })
  if (input.then === "wait") await fetch(`${LAB}/slow`)
  return { reference, run: id }
}

export const ask: AppFunction<"Visit.ask"> = async ({ fetch, crypto }, { url, method, header, size }) => {
  const sends = {
    method: (method ?? undefined) as "GET" | undefined,
    headers: header ? { [header]: "x" } : {},
    body: size ? "x".repeat(Number(size)) : undefined,
  }
  try {
    const answer = await fetch(url.replace("LAB", LAB), sends)
    const text = answer.text()
    const hash = crypto.hex(crypto.sha256(answer.bytes()))
    return { said: JSON.stringify({ status: answer.status, to: answer.headers.location, text, hash }) }
  } catch (e) {
    return { said: JSON.stringify({ code: (e as { code?: string }).code, why: String(e) }) }
  }
}

export const remind: AppFunction<"Visit.remind"> = async ({ db, target, tenant, id, attempt, secrets, fetch, run, fail }) => {
  if ((await db.Visit.get(target)).kind === "private") fail("no reminders of this one")
  const answer = await fetch(`${LAB}/remind`, { form: { target, tenant: tenant ?? "", id, attempt } })
  if (!answer.ok) throw new Error(`no reminder with ${secrets.APP_LAB_KEY}: ${answer.status}`)
  await run("Visit.settle", target, { state: "reminded" })
  return target
}

export const heard: Hook<"lab"> = async ({ db, secrets, crypto, run, fail }, { body, headers, query }) => {
  const signed = crypto.hex(crypto.hmac(secrets.APP_LAB_SIGNS, body))
  if (!crypto.same(signed, headers["x-signature"] ?? "")) fail("not from the lab")
  if (query.hello) return query.hello
  const event = JSON.parse(body)
  const visit = await db.Visit.find("reference", event.reference)
  if (!visit) return { known: false }
  await run("Visit.settle", visit.id, { state: event.state })
  return { known: true }
}
"#;

const VISIT: &str = r#"
import type { Operation } from "./atom"

export const note: Operation<"Visit.note"> = async ({ db, target }, { reference }) => {
  await db.Visit.update(target, { reference, tries: { add: 1 } })
  return target
}

export const settle: Operation<"Visit.settle"> = async ({ db, target }, { state }) => {
  const visit = await db.Visit.get(target)
  if (visit.state !== state) await db.Visit.update(target, { state })
  return target
}
"#;

/// The other service, which counts what it did.
#[derive(Default)]
struct Lab {
    /// What was ordered, by its key.
    orders: Mutex<HashMap<String, String>>,
    asked: Mutex<Vec<(String, Value)>>,
    /// How many requests it fails first.
    broken: Mutex<usize>,
}

static LAB_AT: LazyLock<(Arc<Lab>, String)> = LazyLock::new(|| {
    let lab = Arc::new(Lab::default());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    listener.set_nonblocking(true).expect("nonblocking");
    let host = format!(
        "localhost:{}",
        listener.local_addr().expect("address").port()
    );
    let app = Router::new()
        .route("/orders", post(order))
        .route("/remind", post(remind))
        .route("/redirect", any(|| async { Redirect::temporary("/echo") }))
        .route(
            "/status/:status",
            any(|Path(s): Path<u16>| async move { status(s) }),
        )
        .route(
            "/echo",
            any(|method: Method| async move { method.to_string() }),
        )
        .route("/large", any(|| async { vec![b'x'; 9 << 20] }))
        .route(
            "/slow",
            any(|| async {
                tokio::time::sleep(Duration::from_secs(20)).await;
            }),
        )
        .with_state(lab.clone());
    // Each test has a runtime of its own, and this outlives them.
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().expect("a runtime");
        runtime.block_on(async {
            let listener = tokio::net::TcpListener::from_std(listener).expect("a listener");
            axum::serve(listener, app).await.expect("the lab");
        });
    });
    (lab, host)
});

fn status(status: u16) -> StatusCode {
    StatusCode::from_u16(status).expect("a status")
}

async fn order(State(lab): State<Arc<Lab>>, headers: HeaderMap, Json(of): Json<Value>) -> Response {
    let header = |name: &str| headers[name].to_str().expect("text").to_string();
    if header("authorization") != "Bearer lab-key-123" {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let waits = of["kind"].as_str().is_some_and(|k| k.starts_with("slow"));
    lab.asked.lock().unwrap().push(("order".into(), of));
    if waits {
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    let mut orders = lab.orders.lock().unwrap();
    let id =
        (orders.entry(header("idempotency-key"))).or_insert_with(|| Uuid::new_v4().to_string());
    Json(json!({ "id": id })).into_response()
}

async fn remind(State(lab): State<Arc<Lab>>, body: String) -> StatusCode {
    let form: HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes())
        .into_owned()
        .collect();
    (lab.asked.lock().unwrap()).push(("remind".into(), json!(form)));
    let mut broken = lab.broken.lock().unwrap();
    match *broken {
        0 => StatusCode::OK,
        _ => {
            *broken -= 1;
            StatusCode::BAD_GATEWAY
        }
    }
}

struct Clinic {
    w: World,
    lab: Arc<Lab>,
    id: Uuid,
    ada_id: Uuid,
    ada: String,
}

impl Clinic {
    async fn open() -> Self {
        let (lab, host) = &*LAB_AT;
        let of = |text: &str| text.replace("HOST", host);
        let (lab_ts, settings) = (of(LAB), of(SETTINGS));
        let files = [
            ("operations/lab.ts", lab_ts.as_str()),
            ("operations/visit.ts", VISIT),
        ];
        let db = crate::common::pool_for("Visit", MODELS, RULES, &settings, &files).await;
        // Another test's jobs would run too.
        for table in ["jobs", "visit"] {
            let all = format!("DELETE FROM {table}");
            query(&all).execute(&db).await.expect("none left");
        }
        let mut w = World::start_with(db, |config| {
            config.app_local_hosts = vec![host.clone()];
            config.http_server.request_timeout_secs = 5;
        })
        .await;
        let code = code("lab-key-123").await.expect("the secrets");
        code.check(app()).expect("the code of the app");
        w.state = w.state.with_operations(code);
        let keys = &w.state.config.signing_keys;
        (atom::bootstrap::prepare_jobs(w.state.pool(), keys, app()).await).expect("prepared");
        let id = w.tenant("Clinic").await;
        let (ada_id, ada) = w.person("ada").await;
        w.join(id, ada_id, "member").await;
        Self {
            w,
            lab: lab.clone(),
            id,
            ada_id,
            ada,
        }
    }

    async fn post(&self, token: &str, path: &str, body: Value) -> (StatusCode, Value) {
        self.w.send(Method::POST, path, token, Some(body)).await
    }

    async fn visit(&self, kind: &str) -> Uuid {
        let values = json!({
            "owner": self.ada_id, "kind": kind, "reference": "", "state": "open", "tries": 0,
        });
        let body = json!({ "model": "Visit", "tenant_id": self.id, "values": values });
        let (status, made) = self.post(&self.ada, "/app/create", body).await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        made["id"].as_str().expect("id").parse().expect("uuid")
    }

    async fn call(&self, token: &str, of: &str, id: Uuid, input: Value) -> (StatusCode, Value) {
        let body = json!({ "operation": of, "tenant_id": self.id, "id": id, "input": input });
        self.post(token, "/app/execute", body).await
    }

    async fn ask(&self, visit: Uuid, input: Value) -> Value {
        let (status, said) = self.call(&self.ada, "Visit.ask", visit, input).await;
        assert_eq!(status, StatusCode::OK, "{said}");
        let said = said["result"]["said"].as_str().expect("text");
        serde_json::from_str(said).expect("json")
    }

    /// `reference`, `state` and `tries` of the visit.
    async fn is(&self, visit: Uuid) -> (String, String, i64) {
        let of = json!({ "model": "Visit", "tenant_id": self.id, "id": visit });
        let (status, of) = self.post(&self.ada, "/app/get", of).await;
        assert_eq!(status, StatusCode::OK, "{of}");
        let text = |name: &str| of[name].as_str().unwrap_or_default().to_string();
        (
            text("reference"),
            text("state"),
            of["tries"].as_i64().expect("tries"),
        )
    }

    fn orders(&self, kind: &str) -> usize {
        let asked = self.lab.asked.lock().unwrap();
        asked.iter().filter(|(_, of)| of["kind"] == kind).count()
    }

    /// Until the lab has an order of this kind.
    async fn ordered(&self, kind: &str) {
        while self.orders(kind) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn events(&self, visit: Uuid) -> Vec<Value> {
        let sql = "SELECT details FROM audit_logs WHERE event = 'app.operation.execute' AND target_id = $1 ORDER BY created_at, id";
        let all = query_scalar::<Value>(sql).bind(visit);
        all.fetch_all(self.w.state.pool()).await.expect("history")
    }

    /// What the lab sends, signed with `key`.
    async fn hears(&self, query: &str, key: &str, body: Vec<u8>) -> (StatusCode, String) {
        let key = hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes());
        let signature = hmac::sign(&key, &body);
        let signature: String = (signature.as_ref().iter())
            .map(|b| format!("{b:02x}"))
            .collect();
        let request = Request::post(format!("/app/hooks/lab{query}"))
            .header(header::CONTENT_TYPE, "application/json")
            .header("X-Signature", signature)
            .body(Body::from(body))
            .expect("request");
        self.answers(request).await
    }

    async fn answers(&self, request: Request<Body>) -> (StatusCode, String) {
        let router = atom::routes::create_router(self.w.state.clone());
        let answer = router.oneshot(request).await.expect("answer");
        let status = answer.status();
        let body: Bytes = axum::body::to_bytes(answer.into_body(), usize::MAX)
            .await
            .expect("body");
        (status, String::from_utf8_lossy(&body).into_owned())
    }
}

fn app() -> &'static atom_app::App {
    atom_app::atom_project().expect("app")
}

/// The code of the app, with `key` for the lab.
async fn code(key: &str) -> Result<Operations, String> {
    let code = atom_js::with_scripts(app(), Operations::new()).await?;
    code.settings(app(), |name| match name {
        "APP_LAB_KEY" => Ok(key.into()),
        "APP_LAB_SIGNS" => Ok("lab-signs-456".into()),
        _ => Err(std::env::VarError::NotPresent),
    })
}

/// It reads, asks the other service, and writes through an operation that
/// nobody may call but it. Sent again under its key it does nothing twice.
#[tokio::test]
#[ignore]
async fn a_function_calls_a_service_and_writes_what_came_of_it() {
    let of = Clinic::open().await;
    let visit = of.visit("blood").await;
    let (status, _) = (of.call(&of.ada, "Visit.note", visit, json!({ "reference": "mine" }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "only the function may");
    // Nor is who asks with its name told that it may.
    let asks = json!({
        "model": "Visit", "tenant_id": of.id, "id": visit, "action": "note",
        "context": { "function": "Visit.refer" },
    });
    for ask in ["check", "explain"] {
        let (status, said) = of.post(&of.ada, &format!("/app/{ask}"), asks.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{ask}: {said}");
    }

    let body = json!({
        "operation": "Visit.refer", "tenant_id": of.id, "id": visit, "input": {}, "retry_key": "a",
    });
    let (status, first) = of.post(&of.ada, "/app/execute", body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let result = &first["result"];
    let reference = result["reference"]
        .as_str()
        .expect("a reference")
        .to_string();
    assert_eq!(of.is(visit).await, (reference.clone(), "open".into(), 1));
    let (_, again) = of.post(&of.ada, "/app/execute", body).await;
    assert_eq!(again, first);
    assert_eq!((of.orders("blood"), of.is(visit).await.2), (1, 1));
    // What the function was answered is not for who calls it, under any key.
    let noted = json!({
        "operation": "Visit.note", "tenant_id": of.id, "id": visit,
        "input": { "reference": reference },
        "retry_key": format!("{}:note", result["run"].as_str().expect("its id")),
    });
    let (status, said) = of.post(&of.ada, "/app/execute", noted).await;
    assert_eq!(status, StatusCode::CONFLICT, "{said}");
    // Another call under that key.
    let other = json!({
        "operation": "Visit.refer", "tenant_id": of.id, "id": visit, "input": { "then": "wait" },
        "retry_key": "a",
    });
    let (status, _) = of.post(&of.ada, "/app/execute", other).await;
    assert_eq!(status, StatusCode::CONFLICT);
    // Without a key it is another run, and another order.
    let (_, other) = of.call(&of.ada, "Visit.refer", visit, json!({})).await;
    assert_ne!(other["result"]["run"], result["run"]);
    assert_eq!(of.is(visit).await.2, 2);

    let events = of.events(visit).await;
    let noted = |e: &&Value| e["operation"] == "Visit.note" && e["function"] == "Visit.refer";
    assert_eq!(events.iter().filter(noted).count(), 2, "{events:?}");
    let ran = |e: &&Value| e["operation"] == "Visit.refer" && e["run"] == result["run"];
    assert_eq!(events.iter().filter(ran).count(), 1, "{events:?}");
}

/// The rules say who calls it, and hold for all that it does: what an
/// operation wrote before one that is refused stays.
#[tokio::test]
#[ignore]
async fn a_function_may_what_its_caller_may() {
    let of = Clinic::open().await;
    let visit = of.visit("xray").await;
    let (bob_id, bob) = of.w.person("bob").await;
    of.w.join(of.id, bob_id, "member").await;
    let scope = |actions: Value| json!([{ "action": actions, "model": "Visit" }]);
    let reads = of.w.token(&of.ada, scope(json!("read"))).await;
    for token in [&bob, &reads] {
        let (status, _) = of.call(token, "Visit.refer", visit, json!({})).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    assert_eq!(of.orders("xray"), 0, "the lab heard nothing");
    // One for the call alone reads no visit, and is not told what the function
    // once answered to its caller without it.
    let calls = of.w.token(&of.ada, scope(json!("refer"))).await;
    let sent = |token: String, visit: Uuid| {
        let body = json!({ "operation": "Visit.refer", "tenant_id": of.id, "id": visit,
            "input": {}, "retry_key": visit });
        let of = &of;
        async move { of.post(&token, "/app/execute", body).await }
    };
    assert_eq!(sent(calls.clone(), visit).await.0, StatusCode::NOT_FOUND);
    let told = of.visit("told once").await;
    assert_eq!(sent(of.ada.clone(), told).await.0, StatusCode::OK);
    let (status, said) = sent(calls, told).await;
    assert_eq!(status, StatusCode::CONFLICT, "{said}");
    assert_eq!(of.orders("told once"), 1);

    let (status, _) = of.call("", "Visit.refer", visit, json!({})).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let settles = json!({ "then": "settle" });
    let (status, said) = of.call(&of.ada, "Visit.refer", visit, settles).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{said}");
    assert_eq!(of.orders("xray"), 1);
    let (_, state, tries) = of.is(visit).await;
    assert_eq!((state.as_str(), tries), ("open", 1));
}

/// A request goes where proton.toml says, and no further.
#[tokio::test]
#[ignore]
async fn a_request_ends_where_it_was_sent() {
    let of = Clinic::open().await;
    let visit = of.visit("").await;
    let said = of.ask(visit, json!({ "url": "LAB/echo" })).await;
    assert_eq!(
        (&said["status"], &said["text"]),
        (&json!(200), &json!("GET"))
    );
    let said = of
        .ask(visit, json!({ "url": "LAB/echo", "method": "PUT" }))
        .await;
    assert_eq!(said["text"], "PUT");
    let said = of.ask(visit, json!({ "url": "LAB/redirect" })).await;
    assert_eq!(
        (&said["status"], &said["to"]),
        (&json!(307), &json!("/echo"))
    );
    let said = of.ask(visit, json!({ "url": "LAB/status/500" })).await;
    assert_eq!(said["status"], 500, "an answer as any");
    for (input, why) in [
        (json!({ "url": "https://other.example/" }), "is not among"),
        (json!({ "url": "https://localhost/" }), "is not among"),
        (json!({ "url": "LAB/echo", "method": "TRACE" }), "no TRACE"),
        (
            json!({ "url": "LAB/echo", "header": "Host" }),
            "not the code's",
        ),
        (json!({ "url": "LAB/large" }), "answered more"),
        (
            json!({ "url": "LAB/echo", "method": "POST", "size": 9 << 20 }),
            "at most",
        ),
    ] {
        let said = of.ask(visit, input.clone()).await;
        let told = said["why"].as_str().unwrap_or_default();
        assert!(told.contains(why), "{input}: {said}");
    }
}

/// A service that does not answer leaves the code time to say so, and holds
/// nobody else up: no connection to the database waits with it.
#[tokio::test]
#[ignore]
async fn a_service_that_does_not_answer_holds_up_nobody() {
    let of = Arc::new(Clinic::open().await);
    let visit = of.visit("").await;
    let slow: Vec<_> = (0..30)
        .map(|_| {
            let of = of.clone();
            tokio::spawn(async move { of.ask(visit, json!({ "url": "LAB/slow" })).await })
        })
        .collect();
    tokio::time::sleep(Duration::from_millis(500)).await;
    for _ in 0..10 {
        of.visit("").await;
    }
    // However slow the machine is.
    assert!(
        slow.iter().all(|one| !one.is_finished()),
        "the writes waited"
    );
    for said in slow {
        assert_eq!(said.await.expect("ended")["code"], "unreachable");
    }
}

/// What was begun is finished, whether or not its caller waits for it.
#[tokio::test]
#[ignore]
async fn a_function_ends_without_its_caller() {
    let of = Clinic::open().await;
    let visit = of.visit("slow, and gone").await;
    let body = json!({
        "operation": "Visit.refer", "tenant_id": of.id, "id": visit, "input": {}, "retry_key": "b",
    });
    // The lab has the order, and did not answer yet.
    tokio::select! {
        _ = of.post(&of.ada, "/app/execute", body.clone()) => panic!("it waits for the lab"),
        _ = of.ordered("slow, and gone") => {}
    }
    // Who asks again gets what comes of it, and there is no other run.
    let (status, said) = of.post(&of.ada, "/app/execute", body).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    assert_eq!((of.orders("slow, and gone"), of.is(visit).await.2), (1, 1));
    let events = of.events(visit).await;
    let ran = |e: &&Value| e["operation"] == "Visit.refer" && e["run"] == said["result"]["run"];
    assert_eq!(events.iter().filter(ran).count(), 1, "{events:?}");
}

/// A key is taken from when its call begins: another request under it is
/// refused before it does anything. One that failed leaves it free.
#[tokio::test]
#[ignore]
async fn a_key_is_of_one_call_while_it_is_under_way() {
    let of = Clinic::open().await;
    let visit = of.visit("slow, and twice").await;
    let call = |input: Value| {
        let body = json!({
            "operation": "Visit.refer", "tenant_id": of.id, "id": visit, "input": input,
            "retry_key": "c",
        });
        of.post(&of.ada, "/app/execute", body)
    };
    let other = async {
        of.ordered("slow, and twice").await;
        call(json!({ "then": "settle" })).await
    };
    let ((status, said), (refused, why)) = tokio::join!(call(json!({})), other);
    assert_eq!(status, StatusCode::OK, "{said}");
    assert_eq!(refused, StatusCode::CONFLICT, "{why}");
    assert_eq!((of.orders("slow, and twice"), of.is(visit).await.2), (1, 1));

    // Ada may not settle it, so it ends there. The same call is another try.
    let failing = json!({
        "operation": "Visit.refer", "tenant_id": of.id, "id": visit,
        "input": { "then": "settle" }, "retry_key": "d",
    });
    for _ in 0..2 {
        let (status, said) = of.post(&of.ada, "/app/execute", failing.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{said}");
    }
}

/// What a function did may have changed what allowed it. The same call is still
/// told what came of it, and another one is refused.
#[tokio::test]
#[ignore]
async fn an_answer_is_kept_for_who_may_no_longer_ask() {
    let of = Clinic::open().await;
    let visit = of.visit("quick").await;
    let call = |key: &str| {
        let body = json!({
            "operation": "Visit.refer", "tenant_id": of.id, "id": visit,
            "input": {}, "retry_key": key,
        });
        of.post(&of.ada, "/app/execute", body)
    };
    let first = call("a").await;
    assert_eq!(first.0, StatusCode::OK, "{}", first.1);

    // Another call had this key, and Atom stopped while it was under way.
    let stopped = "INSERT INTO write_keys (owner_id, key, request, records, created_at)
                   SELECT $1, 'c', 'another', '[]', created_at FROM tenants WHERE id = $2";
    let stopped = query(stopped).bind(of.ada_id).bind(of.id);
    stopped.execute(of.w.state.pool()).await.expect("stopped");
    let long_ago = "UPDATE write_keys SET created_at = $1 WHERE key = 'c'";
    let long_ago = query(long_ago).bind(chrono::Utc::now() - Duration::from_secs(3600));
    long_ago.execute(of.w.state.pool()).await.expect("long ago");
    assert_eq!(call("c").await.0, StatusCode::CONFLICT);

    let (cleo, _) = of.w.person("cleo").await;
    of.w.join(of.id, cleo, "member").await;
    let given = query("UPDATE visit SET owner_id = $1 WHERE id = $2").bind(cleo);
    (given.bind(visit).execute(of.w.state.pool()).await).expect("given away");
    assert_eq!(call("a").await, first);
    assert_eq!(call("b").await.0, StatusCode::FORBIDDEN);
    assert_eq!(of.orders("quick"), 1);
}

/// Without a secret that its code needs, Atom does not start.
#[tokio::test]
#[ignore]
async fn a_secret_has_to_be_set() {
    let _of = Clinic::open().await;
    let Err(says) = code("").await else {
        panic!("it starts without the key");
    };
    assert!(
        says.contains("the secret APP_LAB_KEY of `Visit.refer` is not set"),
        "{says}"
    );
}

/// A hook checks who it is from. Then it finds the record, in whichever
/// tenant, and writes through an operation as the service of its role.
#[tokio::test]
#[ignore]
async fn a_hook_hears_the_service_and_nobody_else() {
    let of = Clinic::open().await;
    let visit = of.visit("").await;
    let (_, done) = of.call(&of.ada, "Visit.refer", visit, json!({})).await;
    let event = json!({ "reference": done["result"]["reference"], "state": "done" });
    let body = || event.to_string().into_bytes();

    let (status, said) = of.hears("", "a guess", body()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{said}");
    assert!(said.contains("not from the lab"), "{said}");
    assert_eq!(of.is(visit).await.1, "open");

    // Services send an event more than once.
    for _ in 0..2 {
        let (status, said) = of.hears("", "lab-signs-456", body()).await;
        assert_eq!(
            (status, said.as_str()),
            (StatusCode::OK, r#"{"known":true}"#)
        );
    }
    assert_eq!(of.is(visit).await.1, "done");
    let sql = "SELECT COUNT(*) FROM audit_logs WHERE target_id = $1 AND actor_entity_id = $2 AND event = 'app.operation.execute'";
    let by = query_scalar::<i64>(sql).bind(visit).bind(account("desk"));
    let by = by.fetch_one(of.w.state.pool()).await.expect("history");
    assert_eq!(by, 2, "as the service of its role");

    let other = json!({ "reference": "none", "state": "done" }).to_string();
    let (_, said) = of.hears("", "lab-signs-456", other.into_bytes()).await;
    assert_eq!(said, r#"{"known":false}"#);
    let (_, said) = of.hears("?hello=word", "lab-signs-456", Vec::new()).await;
    assert_eq!(said, "word", "text as it is");
    let (status, _) = of.hears("", "lab-signs-456", vec![0xff, 0xfe]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let none = Request::post("/app/hooks/none")
        .body(Body::empty())
        .expect("request");
    assert_eq!(of.answers(none).await.0, StatusCode::NOT_FOUND);
}

/// A job runs a function as it does an operation: again when it fails, and
/// then with the same id. Why it failed says nothing of a secret.
#[tokio::test]
#[ignore]
async fn a_job_tries_a_function_again() {
    let of = Clinic::open().await;
    let visit = of.visit("").await;
    *of.lab.broken.lock().unwrap() = 1;
    let due = || async {
        let due = query("UPDATE jobs SET due_at = created_at WHERE target_id = $1").bind(visit);
        due.execute(of.w.state.pool())
            .await
            .expect("due")
            .rows_affected()
    };
    assert_eq!(due().await, 1);
    assert_eq!(pass(&of.w.state).await.expect("a pass"), 1);
    assert_eq!(of.is(visit).await.1, "open");
    let error = query_scalar::<String>("SELECT error FROM jobs WHERE target_id = $1").bind(visit);
    let error = error.fetch_one(of.w.state.pool()).await.expect("kept");
    assert!(!error.contains("lab-key-123"), "{error}");

    assert_eq!(due().await, 1);
    assert_eq!(pass(&of.w.state).await.expect("a pass"), 1);
    assert_eq!(of.is(visit).await.1, "reminded");
    assert_eq!(due().await, 0, "the job is done");

    let asked = of.lab.asked.lock().unwrap().clone();
    let mine: Vec<_> = (asked.iter())
        .filter(|(what, form)| what == "remind" && form["target"] == json!(visit))
        .map(|(_, form)| form)
        .collect();
    assert_eq!(mine.len(), 2);
    assert_eq!(mine[0]["id"], mine[1]["id"]);
    assert_eq!(
        (&mine[0]["attempt"], &mine[1]["attempt"]),
        (&json!("1"), &json!("2"))
    );
    assert_eq!(mine[0]["tenant"], json!(of.id));

    // What it says no to is not tried again.
    let private = of.visit("private").await;
    let due = query("UPDATE jobs SET due_at = created_at WHERE target_id = $1").bind(private);
    due.execute(of.w.state.pool()).await.expect("due");
    assert_eq!(pass(&of.w.state).await.expect("a pass"), 1);
    let sql = "SELECT error FROM jobs WHERE target_id = $1 AND failed_at IS NOT NULL";
    let failed = query_scalar::<String>(sql).bind(private);
    let why = failed.fetch_one(of.w.state.pool()).await.expect("failed");
    assert_eq!(why, "no reminders of this one");
}
