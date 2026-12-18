//! Records of an app's own models over Atom's API, on the Magistrala example:
//! a write and its event last together or not at all, and a decision has the
//! request attributes it was sent. On PostgreSQL and SQLite.

use std::path::Path;

use axum::http::{Method, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::common::{app::World, db::query_as};

/// Atom's database, on Magistrala with an action of these tests' own. The app
/// is the process's: these tests run in one of their own, as `main.rs` says.
async fn pool() -> atom::db::Database {
    static APP: std::sync::Once = std::sync::Once::new();
    APP.call_once(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("m68_app_records");
        let _ = std::fs::remove_dir_all(&dir);
        copy(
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
               when { principal in resource.workspace.admin };"#,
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

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("project folder");
    for entry in std::fs::read_dir(from).expect("read the example") {
        let path = entry.expect("entry").path();
        let to = to.join(path.file_name().expect("a name"));
        match path.is_dir() {
            true => copy(&path, &to),
            false => drop(std::fs::copy(&path, &to).expect("copy the example")),
        }
    }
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
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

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
        query_as::<(String, String, i64, i64)>(
            &row(
                "string_agg(name, ',' ORDER BY name)",
                "string_agg(d.name, ',' ORDER BY d.name)",
            ),
            &row(
                "group_concat(name, ',' ORDER BY name)",
                "group_concat(d.name, ',' ORDER BY d.name)",
            ),
        )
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
        ("alerts,renamed".to_string(), "lathe".to_string(), 0, 8)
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
