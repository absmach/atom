//! Records of an app's own models over Atom's API, on the Magistrala example:
//! a write and its event last together or not at all, and a decision has the
//! request attributes it was sent. On PostgreSQL and SQLite.

use std::path::Path;

use axum::http::{Method, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::common::{
    app::World,
    db::{query, query_as, query_scalar},
};

/// Atom's database, on Magistrala with an action of these tests' own. The app
/// is the process's: these tests run in one of their own, as `main.rs` says.
async fn pool() -> atom::db::Database {
    static APP: std::sync::Once = std::sync::Once::new();
    APP.call_once(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("m68_app_records");
        let _ = std::fs::remove_dir_all(&dir);
        crate::common::copy(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/magistrala"),
            &dir,
        );
        let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).expect(name);
        write(
            "schema/inspect.cedarschema",
            r#"action "inspect" appliesTo { principal: [Human], resource: [Channel], context: { reason: String } };"#,
        );
        write(
            "schema/inspect.cedar",
            r#"permit (principal, action == Action::"inspect", resource is Channel)
               when { principal in resource.workspace.member && context.reason == "audit" };
               permit (principal, action == Action::"read.route", resource is Channel)
               when { principal in resource.workspace.admin };
               forbid (principal, action == Action::"create", resource is Channel)
               when { resource has group && resource.group.name == "closed" };
               forbid (principal, action == Action::"update.group", resource is Channel)
               when { resource has group && resource.group.name == "closed" };"#,
        );
        std::env::set_var(atom_app::APP_DIR, &dir);
        let app = atom_app::atom_project().unwrap_or_else(|e| panic!("{e}"));
        assert!(
            app.schema().models.contains_key("Channel"),
            "run this module on its own: another app is loaded"
        );
    });
    crate::common::pool().await
}

/// `POST` as `token`.
async fn post(w: &World, token: &str, path: &str, body: Value) -> (StatusCode, Value) {
    w.send(Method::POST, path, token, Some(body)).await
}

async fn create(w: &World, token: &str, tenant: Uuid, model: &str, values: Value) -> Uuid {
    let body = json!({ "tenant_id": tenant, "model": model, "values": values });
    let (status, body) = post(w, token, "/app/create", body).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    body["id"].as_str().expect("id").parse().expect("uuid")
}

/// On one connection, so that no write waits for a second while it holds one.
#[tokio::test]
#[ignore]
async fn a_record_write_whose_event_is_not_kept_is_undone() {
    let db = pool().await;
    let config = atom::config::Config::for_tests();
    let db = (db.with_max_connections(1, &config.db_pool).await).unwrap();
    let w = World::start(db.clone()).await;
    let acme = w.tenant("Acme").await;
    let (ada, ada_t) = w.person("ada").await;
    w.join(acme, ada, "admin").await;
    let press = w.device(acme, "press").await;
    let lathe = w.device(acme, "lathe").await;
    let channel = create(&w, &ada_t, acme, "Channel", json!({ "name": "telemetry" })).await;
    let group = create(&w, &ada_t, acme, "Group", json!({ "name": "plant" })).await;
    let connect = |device: Uuid, remove: bool| json!({ "tenant_id": acme, "model": "Channel", "id": channel, "field": "publishers", "member": device, "remove": remove });
    let (status, body) = post(&w, &ada_t, "/app/members", connect(press, false)).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let writes = [
        (
            "/app/create",
            json!({ "tenant_id": acme, "model": "Channel", "values": { "name": "alerts" } }),
        ),
        (
            "/app/update",
            json!({ "tenant_id": acme, "model": "Channel", "id": channel, "values": { "name": "renamed" } }),
        ),
        ("/app/members", connect(lathe, false)),
        ("/app/members", connect(press, true)),
        (
            "/app/delete",
            json!({ "tenant_id": acme, "model": "Group", "id": group }),
        ),
        (
            "/app/write",
            json!({ "tenant_id": acme, "writes": [
                { "op": "update", "model": "Channel", "id": channel, "values": { "name": "twice" } },
                { "op": "create", "model": "Channel", "values": { "name": "third" } } ] }),
        ),
    ];
    // The channels, who publishes on them, the groups, and how many events.
    let state = || async {
        let row = |names: &str, devices: &str| {
            format!(
                "SELECT (SELECT {names} FROM channel WHERE workspace_id = $1),
                        (SELECT {devices} FROM channel_publishers p JOIN device d ON d.id = p.device_id
                          WHERE p.tenant_id = $1),
                        (SELECT count(*) FROM \"group\" WHERE workspace_id = $1),
                        (SELECT count(*) FROM event_outbox WHERE tenant_id = $1 AND event LIKE 'app.%')"
            )
        };
        query_as::<(String, String, i64, i64)>(&row(
            "string_agg(name, ',' ORDER BY name)",
            "string_agg(d.name, ',' ORDER BY d.name)",
        ))
        .on_sqlite(&row(
            "group_concat(name, ',' ORDER BY name)",
            "group_concat(d.name, ',' ORDER BY d.name)",
        ))
        .bind(acme)
        .fetch_one(&db)
        .await
        .unwrap()
    };
    let before = ("telemetry".to_string(), "press".to_string(), 1, 3);
    assert_eq!(state().await, before);

    w.refuse_events(acme).await;
    for (path, body) in writes.clone() {
        let (status, answer) = post(&w, &ada_t, path, body.clone()).await;
        assert!(!status.is_success(), "{path} {body}: {status} {answer}");
        assert_eq!(state().await, before, "{path} {body}");
    }
    w.accept_events(acme).await;
    for (path, body) in writes {
        let (status, answer) = post(&w, &ada_t, path, body.clone()).await;
        assert!(status.is_success(), "{path} {body}: {status} {answer}");
    }
    assert_eq!(
        state().await,
        ("alerts,third,twice".to_string(), "lathe".to_string(), 0, 10)
    );
}

/// `context` reaches the rule on every way to ask, and an explanation says
/// what its check did.
#[tokio::test]
#[ignore]
async fn a_decision_has_the_request_attributes_it_was_sent() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let acme = w.tenant("Acme").await;
    let (ada, ada_t) = w.person("ada").await;
    w.join(acme, ada, "admin").await;
    // Explaining over GraphQL is for who runs the platform.
    crate::common::make_platform_admin(&db, ada).await;
    let channel = create(&w, &ada_t, acme, "Channel", json!({ "name": "telemetry" })).await;

    for (context, allowed) in [
        (Some(json!({ "reason": "audit" })), true),
        (Some(json!({ "reason": "curiosity" })), false),
        (None, false),
    ] {
        let mut rest =
            json!({ "tenant_id": acme, "model": "Channel", "id": channel, "action": "inspect" });
        let mut input = json!({ "subjectId": ada, "tenantId": acme, "model": "Channel", "id": channel, "action": "inspect" });
        if let Some(context) = &context {
            rest["context"] = context.clone();
            input["context"] = context.clone();
        }
        for path in ["/app/check", "/app/explain"] {
            let (status, body) = post(&w, &ada_t, path, rest.clone()).await;
            assert_eq!(status, StatusCode::OK, "{path} {context:?}: {body}");
            assert_eq!(body["allowed"], allowed, "{path} {context:?}: {body}");
        }
        for operation in ["authzCheck", "authzExplain"] {
            let query = format!(
                "mutation($input: AuthzCheckInput!) {{ {operation}(input: $input) {{ allowed }} }}"
            );
            let body = json!({ "query": query, "variables": { "input": input } });
            let (status, body) = post(&w, &ada_t, "/graphql", body).await;
            assert_eq!(status, StatusCode::OK, "{operation} {context:?}: {body}");
            assert_eq!(
                body["data"][operation]["allowed"], allowed,
                "{operation} {context:?}: {body}"
            );
        }
    }
    // A field with a rule of its own needs both rules, in the check and in
    // its explanation alike: an operator reads the channel, not its route.
    let (bob, bob_t) = w.person("bob").await;
    w.join(acme, bob, "operator").await;
    for (token, route) in [(&ada_t, true), (&bob_t, false)] {
        for (action, allowed) in [("read", true), ("read.route", route)] {
            let body =
                json!({ "tenant_id": acme, "model": "Channel", "id": channel, "action": action });
            for path in ["/app/check", "/app/explain"] {
                let (status, answer) = post(&w, token, path, body.clone()).await;
                assert_eq!(status, StatusCode::OK, "{path} {action}: {answer}");
                assert_eq!(answer["allowed"], allowed, "{path} {action}: {answer}");
            }
        }
    }

    // A field the model does not have is refused, not decided by the
    // record's rule alone; one it has is decided.
    for (action, expected) in [
        ("read.nonexistent", StatusCode::BAD_REQUEST),
        ("read.name", StatusCode::OK),
    ] {
        let body =
            json!({ "tenant_id": acme, "model": "Channel", "id": channel, "action": action });
        for path in ["/app/check", "/app/explain"] {
            let (status, answer) = post(&w, &ada_t, path, body.clone()).await;
            assert_eq!(status, expected, "{path} {action}: {answer}");
        }
    }
    let input = json!({ "subjectId": ada, "tenantId": acme, "model": "Channel", "id": channel, "action": "read.nonexistent" });
    let query = "mutation($input: AuthzCheckInput!) { authzCheck(input: $input) { allowed } }";
    let (_, answer) = post(
        &w,
        &ada_t,
        "/graphql",
        json!({ "query": query, "variables": { "input": input } }),
    )
    .await;
    assert!(
        answer["errors"][0]["message"]
            .as_str()
            .is_some_and(|m| m.contains("no field")),
        "{answer}"
    );
}

#[tokio::test]
#[ignore]
async fn grant_recipients_belong_to_the_workspace() {
    let w = World::start(pool().await).await;
    let a = w.tenant("A").await;
    let b = w.tenant("B").await;
    let (user, token) = w.person("operator").await;
    w.join(a, user, "admin").await;
    w.join(b, user, "admin").await;
    let device = w.device(a, "meter").await;
    for (tenant, expected) in [(b, StatusCode::BAD_REQUEST), (a, StatusCode::CREATED)] {
        let group = create(&w, &token, tenant, "Group", json!({"name":"street"})).await;
        let body = json!({"tenant_id":a,"group":{"type":"Group","id":group},"resource":{"type":"Device","id":device},"template":"device_viewer"});
        let (status, answer) = w.grant(&token, body).await;
        assert_eq!(status, expected, "{answer}");
    }
}

/// A record does not get by an update where its create rule keeps it out: the
/// rule of the field that moves it holds where it was and where it goes.
#[tokio::test]
#[ignore]
async fn a_move_needs_its_rule_where_it_ends() {
    let w = World::start(pool().await).await;
    let acme = w.tenant("Acme").await;
    let (ada, ada_t) = w.person("ada").await;
    w.join(acme, ada, "operator").await;
    let open = create(&w, &ada_t, acme, "Group", json!({ "name": "open" })).await;
    let closed = create(&w, &ada_t, acme, "Group", json!({ "name": "closed" })).await;

    let body = json!({ "tenant_id": acme, "model": "Channel", "values": { "name": "in", "group": closed } });
    let (status, answer) = post(&w, &ada_t, "/app/create", body).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    // In no group, which the create rule reads and the request leaves out.
    let channel = create(&w, &ada_t, acme, "Channel", json!({ "name": "in" })).await;
    let into = |values: Value| json!({ "tenant_id": acme, "model": "Channel", "id": channel, "values": values });
    for (values, expected) in [
        (json!({ "group": closed }), StatusCode::FORBIDDEN),
        (json!({ "group": open, "name": "moved" }), StatusCode::OK),
        (
            json!({ "group": closed, "name": "lost" }),
            StatusCode::FORBIDDEN,
        ),
    ] {
        let (status, answer) = post(&w, &ada_t, "/app/update", into(values.clone())).await;
        assert_eq!(status, expected, "{values}: {answer}");
    }
    // What was refused changed nothing.
    let list = json!({ "tenant_id": acme, "model": "Channel" });
    let (_, page) = post(&w, &ada_t, "/app/list", list).await;
    let item = &page["items"][0];
    assert_eq!(
        (&item["name"], &item["group"]),
        (&json!("moved"), &json!(open)),
        "{page}"
    );
    let (status, answer) = post(&w, &ada_t, "/app/update", into(json!({ "group": null }))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}

/// Grants end with the record they are on, and with the group they are to; a
/// new record cannot take the id of a deleted one.
#[tokio::test]
#[ignore]
async fn a_deleted_record_leaves_no_grants_and_no_id_to_take() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let acme = w.tenant("Acme").await;
    let (ada, ada_t) = w.person("ada").await;
    let (ben, _) = w.person("ben").await;
    w.join(acme, ada, "operator").await;
    w.join(acme, ben, "member").await;
    let group = create(&w, &ada_t, acme, "Group", json!({ "name": "street" })).await;
    let channel = create(&w, &ada_t, acme, "Channel", json!({ "name": "one" })).await;
    let kept = create(&w, &ada_t, acme, "Channel", json!({ "name": "two" })).await;
    let ben = json!({ "type": "human", "id": ben });
    let street = json!({ "type": "Group", "id": group });
    for (to, whom, on) in [
        ("principal", &ben, channel),
        ("principal", &ben, kept),
        ("group", &street, kept),
    ] {
        let mut body = json!({ "tenant_id": acme, "template": "channel_viewer", "resource": { "type": "Channel", "id": on } });
        body[to] = whom.clone();
        let (status, answer) = w.grant(&ada_t, body).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    let grants = || async {
        let sql = "SELECT count(*) FROM grants WHERE tenant_id = $1";
        let (n,): (i64,) = query_as(sql)
            .bind(acme)
            .fetch_one(&db)
            .await
            .expect("grants");
        n
    };
    assert_eq!(grants().await, 3);
    for (model, id, left) in [("Channel", channel, 2), ("Group", group, 1)] {
        let body = json!({ "tenant_id": acme, "model": model, "id": id });
        let (status, answer) = post(&w, &ada_t, "/app/delete", body).await;
        assert!(status.is_success(), "{answer}");
        assert_eq!(grants().await, left, "after the {model}");
    }

    let body = json!({ "tenant_id": acme, "model": "Channel", "values": { "id": channel, "name": "again" } });
    let (status, answer) = post(&w, &ada_t, "/app/create", body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
}

/// What a screen needs to say why nothing happened: a member added twice is
/// no refusal, and a value the database does not take names its field.
#[tokio::test]
#[ignore]
async fn a_write_that_fails_says_why() {
    let w = World::start(pool().await).await;
    let acme = w.tenant("Acme").await;
    let (ada, ada_t) = w.person("ada").await;
    let (bob, bob_t) = w.person("bob").await;
    w.join(acme, ada, "admin").await;
    w.join(acme, bob, "member").await;
    let press = w.device(acme, "press").await;
    let channel = create(&w, &ada_t, acme, "Channel", json!({ "name": "telemetry" })).await;
    let connect = json!({ "tenant_id": acme, "model": "Channel", "id": channel, "field": "publishers", "member": press });
    for (token, expected) in [
        (&ada_t, StatusCode::OK),
        (&ada_t, StatusCode::CONFLICT),
        // Who may not add it is not told that it is there.
        (&bob_t, StatusCode::FORBIDDEN),
    ] {
        let (status, body) = post(&w, token, "/app/members", connect.clone()).await;
        assert_eq!(status, expected, "{body}");
    }
    // Asking twice did not take it out.
    let mut remove = connect;
    remove["remove"] = json!(true);
    let (status, body) = post(&w, &ada_t, "/app/members", remove).await;
    assert_eq!((status, body), (StatusCode::OK, json!({ "id": channel })));

    let group = create(&w, &ada_t, acme, "Group", json!({ "name": "plant" })).await;
    for (path, mut body) in [
        ("/app/create", json!({})),
        ("/app/update", json!({ "id": group })),
    ] {
        body["tenant_id"] = json!(acme);
        body["model"] = json!("Group");
        body["values"] = json!({ "name": "", "description": "ok" });
        let (status, answer) = post(&w, &ada_t, path, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {answer}");
        assert_eq!(
            answer["error"], "`name` must have 1 to 256 characters",
            "{path}"
        );
    }
}

/// A record the caller may not read is not there for it: what it may do with
/// it reads as for a record that is not, over REST, GraphQL and MCP alike.
#[tokio::test]
#[ignore]
async fn access_to_a_hidden_record_reads_as_to_a_missing_one() {
    let w = World::start(pool().await).await;
    let acme = w.tenant("Acme").await;
    let (ada, ada_t) = w.person("ada").await;
    let (bob, bob_t) = w.person("bob").await;
    w.join(acme, ada, "admin").await;
    w.join(acme, bob, "member").await;
    let channel = create(&w, &ada_t, acme, "Channel", json!({ "name": "telemetry" })).await;
    let missing = Uuid::new_v4();
    let asked = |id: Uuid| json!({ "tenant_id": acme, "model": "Channel", "id": id });
    let rest = |token: &str, id: Uuid| {
        let (w, token) = (&w, token.to_string());
        async move {
            let (status, body) = post(w, &token, "/app/access", asked(id)).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body
        }
    };
    let graphql = |token: &str, id: Uuid| {
        let (w, token) = (&w, token.to_string());
        async move {
            let query = "query($input: JSON!) { appAccess(input: $input) }";
            let body = json!({ "query": query, "variables": { "input": asked(id) } });
            let (status, body) = post(w, &token, "/graphql", body).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body["data"]["appAccess"].clone()
        }
    };
    let mcp = |token: &str, id: Uuid| {
        let (w, token) = (&w, token.to_string());
        async move {
            let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "app_access", "arguments": asked(id) } });
            let (status, answer) = post(w, &token, "/mcp", call).await;
            assert_eq!(status, StatusCode::OK, "{answer}");
            assert_eq!(answer["result"]["isError"], false, "{answer}");
            let text = answer["result"]["content"][0]["text"]
                .as_str()
                .expect("text");
            serde_json::from_str::<Value>(text).expect("JSON")
        }
    };

    let seen = rest(&ada_t, channel).await;
    assert_eq!(seen["found"], true, "{seen}");
    let read = |a: &Value| {
        a["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["action"] == "read" && a["allowed"] == true)
    };
    assert!(read(&seen), "{seen}");

    let hidden = rest(&bob_t, channel).await;
    assert_eq!(hidden["found"], false, "{hidden}");
    assert!(!read(&hidden), "{hidden}");
    assert_eq!(hidden, rest(&bob_t, missing).await, "REST");
    assert_eq!(
        graphql(&bob_t, channel).await,
        graphql(&bob_t, missing).await,
        "GraphQL"
    );
    assert_eq!(graphql(&bob_t, channel).await, hidden, "GraphQL as REST");
    assert_eq!(
        mcp(&bob_t, channel).await,
        mcp(&bob_t, missing).await,
        "MCP"
    );
    // Missing for whoever may read it, too.
    let gone = rest(&ada_t, missing).await;
    assert_eq!(gone["found"], false, "{gone}");
}

/// A server that draws a page asks what the person it draws it for may do,
/// where it may ask about others: without the steps, which tell what the
/// record holds. Over REST, GraphQL and MCP alike, and with nothing audited.
#[tokio::test]
#[ignore]
async fn a_server_asks_what_a_person_may_do_with_a_record() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let acme = w.tenant("Acme").await;
    let (ada, ada_t) = w.person("ada").await;
    let (bob, bob_t) = w.person("bob").await;
    let (_, eve_t) = w.person("eve").await;
    w.join(acme, ada, "admin").await;
    w.join(acme, bob, "member").await;
    let channel = create(&w, &ada_t, acme, "Channel", json!({ "name": "telemetry" })).await;
    let asked = |who: Uuid, id: Uuid| json!({ "tenant_id": acme, "model": "Channel", "id": id, "subject_id": who });
    let ask = |token: &str, body: Value| {
        let (w, token) = (&w, token.to_string());
        async move { post(w, &token, "/app/access", body).await }
    };
    let audited = || async {
        let n: i64 = query_scalar("SELECT COUNT(*) FROM audit_logs")
            .fetch_one(&db)
            .await
            .expect("audit");
        n
    };
    let allowed = |a: &Value| -> Vec<String> {
        let actions = a["actions"].as_array().expect("actions").iter();
        actions
            .filter(|a| a["allowed"] == true)
            .map(|a| a["action"].as_str().expect("action").to_string())
            .collect()
    };

    // Bob may not read it: as for a record that is not there.
    let before = audited().await;
    let (status, hidden) = ask(&ada_t, asked(bob, channel)).await;
    assert_eq!(status, StatusCode::OK, "{hidden}");
    assert_eq!(hidden["found"], false, "{hidden}");
    assert_eq!(allowed(&hidden), [""; 0], "{hidden}");
    let (_, missing) = ask(&ada_t, asked(bob, Uuid::new_v4())).await;
    assert_eq!(hidden, missing);
    assert_eq!(audited().await, before, "a page's question is no refusal");

    let share = json!({ "tenant_id": acme, "template": "channel_viewer", "principal": { "type": "human", "id": bob }, "resource": { "type": "Channel", "id": channel } });
    let (status, body) = w.grant(&ada_t, share).await;
    assert!(status.is_success(), "{body}");
    let (_, shared) = ask(&ada_t, asked(bob, channel)).await;
    assert_eq!(
        (&shared["found"], allowed(&shared)),
        (&json!(true), vec!["read".to_string()])
    );
    // What Bob is told himself, but for the steps.
    let (_, mut own) = ask(
        &bob_t,
        json!({ "tenant_id": acme, "model": "Channel", "id": channel }),
    )
    .await;
    for action in own["actions"].as_array_mut().expect("actions") {
        assert_ne!(action["steps"], json!([]), "{action}");
        action["steps"] = json!([]);
    }
    assert_eq!(shared, own);
    // To name oneself is to ask for oneself.
    let (_, named) = ask(&bob_t, asked(bob, channel)).await;
    assert_ne!(named["actions"][0]["steps"], json!([]), "{named}");

    let document = "query($input: JSON!) { appAccess(input: $input) }";
    let body = json!({ "query": document, "variables": { "input": asked(bob, channel) } });
    let (_, body) = post(&w, &ada_t, "/graphql", body).await;
    assert_eq!(body["data"]["appAccess"], shared, "GraphQL: {body}");
    let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "app_access", "arguments": asked(bob, channel) } });
    let (_, answer) = post(&w, &ada_t, "/mcp", call).await;
    let text = answer["result"]["content"][0]["text"].as_str();
    let text = text.unwrap_or_else(|| panic!("{answer}"));
    assert_eq!(
        serde_json::from_str::<Value>(text).expect("JSON"),
        shared,
        "MCP"
    );

    // Neither a member nor an outsider asks about someone else, whatever they
    // may do; an unknown model is said to be one.
    for token in [&bob_t, &eve_t] {
        let (status, body) = ask(token, asked(ada, channel)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    }
    let mut unknown = asked(bob, channel);
    unknown["model"] = json!("Chanel");
    let (status, body) = ask(&ada_t, unknown).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    // One who is not there, or no longer active, may do nothing. It is not
    // the server that is refused.
    query("UPDATE entities SET status = 'inactive' WHERE id = $1")
        .bind(bob)
        .execute(&db)
        .await
        .expect("disable");
    for who in [bob, Uuid::new_v4()] {
        let (status, body) = ask(&ada_t, asked(who, channel)).await;
        assert_eq!((status, &body), (StatusCode::OK, &missing), "{who}");
    }
}

/// Sharing again is the same share, and stopping it leaves no access behind.
#[tokio::test]
#[ignore]
async fn a_grant_made_twice_is_one_grant() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let acme = w.tenant("Acme").await;
    let (ada, ada_t) = w.person("ada").await;
    let (bob, _) = w.person("bob").await;
    w.join(acme, ada, "admin").await;
    w.join(acme, bob, "member").await;
    let press = w.device(acme, "press").await;
    let crew = create(&w, &ada_t, acme, "Group", json!({ "name": "crew" })).await;
    let path = format!("/app/grants?tenant_id={acme}&resource_type=Device&resource_id={press}");
    let grants = || async {
        let (status, body) = w.send(Method::GET, &path, &ada_t, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["items"].as_array().expect("items").clone()
    };
    for to in [
        json!({ "principal": { "type": "human", "id": bob } }),
        json!({ "group": { "type": "Group", "id": crew } }),
    ] {
        let share = |template: &str, expires_at: Value| {
            let mut g = to.clone();
            g["tenant_id"] = json!(acme);
            g["template"] = json!(template);
            g["resource"] = json!({ "type": "Device", "id": press });
            g["expires_at"] = expires_at;
            g
        };
        let mut ids = Vec::new();
        for expires_at in [json!(null), json!(4_000_000_000_i64)] {
            let body = share("device_viewer", expires_at);
            let (status, body) = w.grant(&ada_t, body).await;
            assert_eq!(status, StatusCode::CREATED, "{body}");
            ids.push(body["id"].clone());
        }
        assert_eq!(ids[0], ids[1], "the same grant");
        // Given at the same time, still one: neither sees the other's row
        // before writing, and the database holds it once.
        let (one, two) = tokio::join!(
            w.grant(&ada_t, share("device_viewer", json!(4_000_000_000_i64))),
            w.grant(&ada_t, share("device_viewer", json!(4_000_000_000_i64))),
        );
        for (status, body) in [&one, &two] {
            assert_eq!(*status, StatusCode::CREATED, "{body}");
            assert_eq!(body["id"], ids[0], "{body}");
        }
        let held = grants().await;
        assert_eq!(held.len(), 1, "{held:?}");
        assert_eq!(held[0]["expires_at"], 4_000_000_000_i64, "the last asked");
        // Another template is another grant.
        let (status, body) = w.grant(&ada_t, share("device_manager", json!(null))).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");

        // The database holds it once, whoever writes: a copy is refused.
        let id: Uuid = ids[0].as_str().unwrap().parse().unwrap();
        let copy = "INSERT INTO grants (tenant_id, \"grant\", principal_kind, principal_id, group_type, group_id, resource_type, resource_id)
                    SELECT tenant_id, \"grant\", principal_kind, principal_id, group_type, group_id, resource_type, resource_id FROM grants WHERE id = $1";
        let refused = query(copy).bind(id).execute(&db).await.unwrap_err();
        assert!(refused.to_string().contains("grants_once"), "{refused}");
        assert_eq!(grants().await.len(), 2);
        for (id, left) in [(json!(id), 1), (body["id"].clone(), 0)] {
            let path = format!(
                "/app/grants/{}?tenant_id={acme}",
                id.as_str().expect("an id")
            );
            let (status, body) = w.send(Method::DELETE, &path, &ada_t, None).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
            assert_eq!(grants().await.len(), left);
        }
    }
}

#[tokio::test]
#[ignore]
async fn a_list_is_read_page_by_page_either_way() {
    let w = World::start(pool().await).await;
    let acme = w.tenant("Acme").await;
    let (ada, ada_t) = w.person("ada").await;
    w.join(acme, ada, "admin").await;
    let mut ids = Vec::new();
    for name in ["a", "b", "c", "d", "e"] {
        ids.push(
            create(&w, &ada_t, acme, "Channel", json!({ "name": name }))
                .await
                .to_string(),
        );
    }
    let by_name = ids.clone();
    ids.sort();
    for (field, mut ids) in [("id", ids), ("name", by_name)] {
        for desc in [false, true] {
            let (mut seen, mut after) = (Vec::new(), Value::Null);
            loop {
                let list = json!({ "tenant_id": acme, "model": "Channel", "limit": 2, "after": after,
                                   "sort": { "field": field, "desc": desc } });
                let (status, body) = post(&w, &ada_t, "/app/list", list).await;
                assert_eq!(status, StatusCode::OK, "{body}");
                let page = body["items"].as_array().unwrap().iter();
                seen.extend(page.map(|r| r["id"].as_str().unwrap().to_string()));
                after = body["next"].clone();
                if after.is_null() {
                    break;
                }
            }
            assert_eq!(seen, ids, "by {field}, desc: {desc}");
            ids.reverse();
        }
    }
}

/// A token's scope may name an action of the app's own, on one record: the
/// token does that there and nothing else. The actions Atom checks for itself
/// it never has, whatever its owner may do.
#[tokio::test]
#[ignore]
async fn a_token_does_the_one_action_its_scope_names() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let acme = w.tenant("Acme").await;
    let (ada, ada_t) = w.person("ada").await;
    w.join(acme, ada, "admin").await;
    let one = create(&w, &ada_t, acme, "Channel", json!({ "name": "one" })).await;
    let two = create(&w, &ada_t, acme, "Channel", json!({ "name": "two" })).await;
    let token = |scopes: Value| {
        let body = json!({ "name": format!("t-{}", Uuid::new_v4()), "scopes": scopes });
        let (w, ada_t) = (&w, &ada_t);
        async move { post(w, ada_t, "/access-tokens", body).await }
    };
    let may = |token: String, id: Uuid, action: &str| {
        let body = json!({ "tenant_id": acme, "model": "Channel", "id": id, "action": action, "context": { "reason": "audit" } });
        let w = &w;
        async move {
            let (status, answer) = post(w, &token, "/app/check", body).await;
            assert_eq!(status, StatusCode::OK, "{answer}");
            answer["allowed"].as_bool().expect("an answer")
        }
    };

    let (status, made) =
        token(json!([{ "model": "Channel", "action": "inspect", "record_id": one }])).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let narrow = made["token"].as_str().expect("token").to_string();
    for (id, action, allowed) in [
        (one, "inspect", true),
        (two, "inspect", false),
        (one, "read", false),
        (one, "update", false),
        (one, "publish", false),
    ] {
        assert_eq!(may(narrow.clone(), id, action).await, allowed, "{action}");
    }
    assert!(may(ada_t.clone(), two, "inspect").await);

    for (model, action, why) in [
        ("Channel", "manage_access", "never has"),
        ("Human", "manage_credentials", "never has"),
        ("Workspace", "manage_members", "never has"),
        ("Channel", "read.route", "not on a field"),
        ("Channel", "inspecr", "has no action"),
    ] {
        let (status, body) = token(json!([{ "model": model, "action": action }])).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{action}: {body}");
        assert!(body.to_string().contains(why), "{action}: {body}");
    }
}
