//! Writes that two callers make at once, on an app of these tests' own: of two
//! who change what they both read, one is told. On PostgreSQL and SQLite.

use std::path::Path;

use axum::http::{Method, StatusCode};
use proton_core::{migrate::Snapshot, sql};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::common::app::World;

const MODELS: &str = r#"
entity Note in [Tenant] {
  tenant: Tenant, @revision version: Long, title: String, secret: Bool, readers: Set<Human>, @once closedAt?: Long,
};
entity Memo in [Tenant] { tenant: Tenant, title: String, @once doneAt?: Long, @once doneBy?: Human };
@check("startsAt < endsAt && seats > 0")
entity Slot in [Tenant] { tenant: Tenant, startsAt: Long, endsAt: Long, seats: Long };
@check("startsAt < endsAt") @no_overlap("room, startsAt, endsAt unless cancelledAt")
entity Stay in [Tenant] {
  tenant: Tenant, room: String, startsAt: Long, endsAt: Long, @once cancelledAt?: Long,
};
"#;

const RULES: &str = r#"
permit (principal, action in [Action::"read", Action::"create", Action::"update", Action::"delete"], resource is Note)
when { principal in resource.tenant.admin };
permit (principal, action == Action::"read", resource is Note)
when { principal in resource.tenant.member };
permit (principal, action == Action::"read.version", resource is Note)
when { !resource.secret };
permit (principal, action in [Action::"read", Action::"create", Action::"update"], resource is Memo)
when { principal in resource.tenant.admin };
permit (principal, action in [Action::"read", Action::"create", Action::"update"], resource is Slot)
when { principal in resource.tenant.member };
permit (principal, action in [Action::"read", Action::"create", Action::"update"], resource is Stay)
when { principal in resource.tenant.member };
"#;

/// Atom's database with these tests' app: Atom's own project, its migrations,
/// and one more with the models above. The app is the process's: these tests
/// run in one of their own, as `main.rs` says.
async fn pool() -> atom::db::Database {
    static APP: std::sync::Once = std::sync::Once::new();
    APP.call_once(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("m72_safe_writes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let atoms = Path::new(env!("CARGO_MANIFEST_DIR")).join("../atom-app/project");
        crate::common::copy(&atoms, &dir);
        std::fs::write(dir.join("schema/notes.cedarschema"), MODELS).expect("models");
        std::fs::write(dir.join("schema/notes.cedar"), RULES).expect("rules");
        std::env::set_var(atom_app::APP_DIR, &dir);
        let app = atom_app::atom_project().unwrap_or_else(|e| panic!("{e}"));
        assert!(
            app.schema().models.contains_key("Note"),
            "run this module on its own: another app is loaded"
        );
        for folder in ["postgres", "sqlite"] {
            let dir = dir.join("migrations").join(folder);
            let at = dir.join("schema.json");
            let text = std::fs::read_to_string(&at).expect("snapshot");
            let mut snapshot: Snapshot = serde_json::from_str(&text).expect("snapshot");
            let made: Vec<String> = (snapshot.behind(app.schema()).into_iter())
                .map(|change| change.sql)
                .collect();
            std::fs::write(dir.join("0100_notes.sql"), made.join("\n")).expect("migration");
            snapshot.tables = sql::tables(app.schema(), snapshot.dialect);
            snapshot.principal_view = sql::principal_view(app.schema(), snapshot.dialect);
            std::fs::write(at, serde_json::to_string(&snapshot).unwrap()).expect("snapshot");
        }
    });
    crate::common::pool().await
}

async fn post(w: &World, token: &str, path: &str, body: Value) -> (StatusCode, Value) {
    w.send(Method::POST, path, token, Some(body)).await
}

/// Ada, who runs Acme, with a note there; and Ben, who only reads it.
struct Notes {
    w: World,
    acme: Uuid,
    ada: String,
    ben: String,
    ben_id: Uuid,
    note: Value,
}

impl Notes {
    async fn new(secret: bool) -> Self {
        let w = World::start(pool().await).await;
        let acme = w.tenant("Acme").await;
        let (ada_id, ada) = w.person("ada").await;
        let (ben_id, ben) = w.person("ben").await;
        w.join(acme, ada_id, "admin").await;
        w.join(acme, ben_id, "member").await;
        let values = json!({ "title": "a", "secret": secret });
        let body = json!({ "tenant_id": acme, "model": "Note", "values": values });
        let (status, made) = post(&w, &ada, "/app/create", body).await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        assert_eq!(made["revision"], 1, "{made}");
        let note = made["id"].clone();
        Self {
            w,
            acme,
            ada,
            ben,
            ben_id,
            note,
        }
    }

    /// `path` on the note as `token`, who read it at `revision`, with `more`.
    async fn write(
        &self,
        token: &str,
        path: &str,
        revision: Option<i64>,
        more: Value,
    ) -> (StatusCode, Value) {
        let mut body = json!({ "tenant_id": self.acme, "model": "Note", "id": self.note });
        let fields = body.as_object_mut().unwrap();
        fields.extend(more.as_object().unwrap().clone());
        if let Some(revision) = revision {
            fields.insert("expected_revision".into(), revision.into());
        }
        post(&self.w, token, path, body).await
    }

    async fn title(&self, token: &str, revision: Option<i64>, title: &str) -> (StatusCode, Value) {
        let values = json!({ "values": { "title": title } });
        self.write(token, "/app/update", revision, values).await
    }

    async fn read(&self) -> Value {
        let body = json!({ "tenant_id": self.acme, "model": "Note" });
        let (status, page) = post(&self.w, &self.ada, "/app/list", body).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        page["items"][0].clone()
    }
}

#[tokio::test]
#[ignore]
async fn of_two_who_change_what_they_both_read_one_is_told() {
    let n = Notes::new(false).await;
    let (one, two) = tokio::join!(n.title(&n.ada, Some(1), "b"), n.title(&n.ada, Some(1), "c"));
    let ((won, title), (lost, _)) = match one.0 {
        StatusCode::OK => ((one, "b"), (two, "c")),
        _ => ((two, "c"), (one, "b")),
    };
    assert_eq!(won.0, StatusCode::OK, "{}", won.1);
    assert_eq!(won.1["revision"], 2, "{}", won.1);
    assert_eq!(lost.0, StatusCode::CONFLICT, "{}", lost.1);
    assert_eq!(lost.1["code"], "CONFLICT");
    assert_eq!(lost.1["revision"], 2, "{}", lost.1);
    let kept = n.read().await;
    assert_eq!(
        (&kept["title"], &kept["version"]),
        (&json!(title), &json!(2))
    );

    // Who may not change it is refused as before, and not told where it is.
    let (status, body) = n.title(&n.ben, Some(1), "d").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.get("revision").is_none(), "{body}");
}

#[tokio::test]
#[ignore]
async fn a_change_of_a_set_and_a_delete_count_too() {
    let n = Notes::new(false).await;
    let reader = |remove: bool| json!({ "field": "readers", "member": n.ben_id, "remove": remove });
    let members = "/app/members";
    let (status, body) = n.write(&n.ada, members, Some(1), reader(false)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, body) = n.write(&n.ada, members, Some(1), reader(true)).await;
    assert_eq!(
        (status, &body["revision"]),
        (StatusCode::CONFLICT, &json!(2))
    );
    // Already a reader: nothing is changed, and nothing counted.
    let (status, body) = n.write(&n.ada, members, Some(2), reader(false)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.get("revision").is_none(), "{body}");
    assert_eq!(n.read().await["version"], 2);

    let gone = |revision| n.write(&n.ada, "/app/delete", Some(revision), json!({}));
    assert_eq!(gone(1).await.0, StatusCode::CONFLICT);
    assert_eq!(gone(2).await.0, StatusCode::NO_CONTENT);
}

#[tokio::test]
#[ignore]
async fn the_revision_is_asked_for_where_it_is_kept() {
    let n = Notes::new(true).await;
    let (status, body) = n.title(&n.ada, None, "b").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"]
        .as_str()
        .unwrap()
        .contains("expected_revision"));
    // Told that it moved on, without a number they may not read.
    assert_eq!(n.title(&n.ada, Some(1), "b").await.0, StatusCode::OK);
    let (status, body) = n.title(&n.ada, Some(1), "c").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body.get("revision").is_none(), "{body}");

    // GraphQL and MCP carry the same.
    let input = json!({ "tenant_id": n.acme, "model": "Note", "id": n.note, "expected_revision": 1, "values": { "title": "c" } });
    let query = "mutation($input: JSON!) { appUpdate(input: $input) }";
    let body = json!({ "query": query, "variables": { "input": input } });
    let (_, answer) = post(&n.w, &n.ada, "/graphql", body.clone()).await;
    let error = &answer["errors"][0]["extensions"];
    assert_eq!(error["code"], "CONFLICT", "{answer}");
    assert!(error.get("revision").is_none(), "{answer}");
    let open = json!({ "values": { "secret": false } });
    let (status, answer) = n.write(&n.ada, "/app/update", Some(2), open).await;
    assert_eq!((status, &answer["revision"]), (StatusCode::OK, &json!(3)));
    let (_, answer) = post(&n.w, &n.ada, "/graphql", body).await;
    assert_eq!(answer["errors"][0]["extensions"]["revision"], 3, "{answer}");

    let memo = json!({ "tenant_id": n.acme, "model": "Memo", "values": { "title": "a" } });
    let (_, made) = post(&n.w, &n.ada, "/app/create", memo).await;
    assert!(made.get("revision").is_none(), "{made}");
    let update = |revision: Option<i64>| {
        let mut body = json!({ "tenant_id": n.acme, "model": "Memo", "id": made["id"], "values": { "title": "b" } });
        if let Some(revision) = revision {
            body["expected_revision"] = revision.into();
        }
        body
    };
    let (status, body) = post(&n.w, &n.ada, "/app/update", update(Some(1))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = post(&n.w, &n.ada, "/app/update", update(None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
#[ignore]
async fn a_row_that_breaks_a_check_is_refused_in_words() {
    let n = Notes::new(false).await;
    let slot = |values: Value| json!({ "tenant_id": n.acme, "model": "Slot", "values": values });
    let says = "Slot must have `startsAt < endsAt` and `seats > 0`";
    for wrong in [
        json!({ "startsAt": 5, "endsAt": 5, "seats": 1 }),
        json!({ "startsAt": 1, "endsAt": 5, "seats": 0 }),
    ] {
        let (status, body) = post(&n.w, &n.ben, "/app/create", slot(wrong)).await;
        assert_eq!(
            (status, &body["error"]),
            (StatusCode::BAD_REQUEST, &json!(says))
        );
    }
    let right = slot(json!({ "startsAt": 1, "endsAt": 5, "seats": 1 }));
    let (status, made) = post(&n.w, &n.ben, "/app/create", right).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let mut later = slot(json!({ "startsAt": 6 }));
    later["id"] = made["id"].clone();
    let (status, body) = post(&n.w, &n.ben, "/app/update", later).await;
    assert_eq!(
        (status, &body["error"]),
        (StatusCode::BAD_REQUEST, &json!(says))
    );
}

#[tokio::test]
#[ignore]
async fn a_field_that_is_set_once_keeps_its_first_value() {
    let n = Notes::new(false).await;
    let memo = json!({ "tenant_id": n.acme, "model": "Memo", "values": { "title": "a" } });
    let (_, made) = post(&n.w, &n.ada, "/app/create", memo).await;
    let update = |values: Value| {
        let body =
            json!({ "tenant_id": n.acme, "model": "Memo", "id": made["id"], "values": values });
        post(&n.w, &n.ada, "/app/update", body)
    };
    // Empty stays empty until someone fills it; of two at once, one does.
    assert_eq!(update(json!({ "doneAt": null })).await.0, StatusCode::OK);
    let (one, two) = tokio::join!(
        update(json!({ "doneAt": 1 })),
        update(json!({ "doneAt": 2 }))
    );
    let (won, lost) = if one.0 == StatusCode::OK {
        (one, two)
    } else {
        (two, one)
    };
    assert_eq!(
        (won.0, lost.0),
        (StatusCode::OK, StatusCode::CONFLICT),
        "{}",
        lost.1
    );
    let says = "`doneAt` is set once, and it is set already";
    assert_eq!(lost.1["error"], says);
    let (status, body) = update(json!({ "doneAt": null, "doneBy": n.ben_id })).await;
    assert_eq!(
        (status, &body["error"]),
        (StatusCode::CONFLICT, &json!(says))
    );
    assert_eq!(
        update(json!({ "title": "b", "doneBy": n.ben_id })).await.0,
        StatusCode::OK
    );
    // Who may not change the record is not told that it is set.
    let body = json!({ "tenant_id": n.acme, "model": "Memo", "id": made["id"], "values": { "doneAt": 3 } });
    assert_eq!(
        post(&n.w, &n.ben, "/app/update", body).await.0,
        StatusCode::FORBIDDEN
    );

    // With a revision, an old one is said first: the new record shows the value.
    let close = |revision| {
        let values = json!({ "values": { "closedAt": revision } });
        n.write(&n.ada, "/app/update", Some(revision), values)
    };
    assert_eq!(close(1).await.0, StatusCode::OK);
    let (status, body) = close(1).await;
    assert_eq!(
        (status, &body["revision"]),
        (StatusCode::CONFLICT, &json!(2))
    );
    let (status, body) = close(2).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(
        body["error"].as_str().unwrap().contains("set once"),
        "{body}"
    );
}

/// A stay in `room` from `start` to `end`, as Ben books it.
async fn book(n: &Notes, tenant: Uuid, room: &str, start: i64, end: i64) -> (StatusCode, Value) {
    let values = json!({ "room": room, "startsAt": start, "endsAt": end });
    let body = json!({ "tenant_id": tenant, "model": "Stay", "values": values });
    post(&n.w, &n.ben, "/app/create", body).await
}

#[tokio::test]
#[ignore]
async fn no_two_hold_the_same_time() {
    let n = Notes::new(false).await;
    let (status, first) = book(&n, n.acme, "red", 10, 20).await;
    assert_eq!(status, StatusCode::CREATED, "{first}");
    let taken = json!({ "error": "this time is taken", "code": "CONFLICT" });
    for (start, end) in [(10, 20), (5, 11), (19, 30), (12, 13), (1, 99)] {
        let answer = book(&n, n.acme, "red", start, end).await;
        assert_eq!(
            answer,
            (StatusCode::CONFLICT, taken.clone()),
            "{start} to {end}"
        );
    }
    // One that begins as another ends, another room, and another tenant.
    let (status, second) = book(&n, n.acme, "red", 20, 30).await;
    assert_eq!(status, StatusCode::CREATED, "{second}");
    assert_eq!(
        book(&n, n.acme, "blue", 10, 20).await.0,
        StatusCode::CREATED
    );
    let other = n.w.tenant("Other").await;
    n.w.join(other, n.ben_id, "member").await;
    assert_eq!(book(&n, other, "red", 10, 20).await.0, StatusCode::CREATED);

    // Nor can one be moved there, until the other gives it up.
    let update = |id: &Value, values: Value| {
        let body = json!({ "tenant_id": n.acme, "model": "Stay", "id": id, "values": values });
        post(&n.w, &n.ben, "/app/update", body)
    };
    let answer = update(&second["id"], json!({ "startsAt": 15 })).await;
    assert_eq!(answer, (StatusCode::CONFLICT, taken));
    assert_eq!(
        update(&second["id"], json!({ "endsAt": 40 })).await.0,
        StatusCode::OK
    );
    assert_eq!(
        update(&first["id"], json!({ "cancelledAt": 1 })).await.0,
        StatusCode::OK
    );
    assert_eq!(
        update(&second["id"], json!({ "startsAt": 15 })).await.0,
        StatusCode::OK
    );
    assert_eq!(book(&n, n.acme, "red", 10, 15).await.0, StatusCode::CREATED);
}

#[tokio::test]
#[ignore]
async fn of_fifty_who_want_the_same_time_one_has_it() {
    let n = Notes::new(false).await;
    let all = (0..50).map(|i| book(&n, n.acme, "green", 100 + i % 7, 200 + i % 5));
    let answers = futures_util::future::join_all(all).await;
    let how_many = |status| answers.iter().filter(|(s, _)| *s == status).count();
    let counts = (
        how_many(StatusCode::CREATED),
        how_many(StatusCode::CONFLICT),
    );
    assert_eq!(counts, (1, 49), "{answers:?}");

    // So for those who move there at once, from rooms of their own.
    let mut moved = Vec::new();
    for i in 0..20 {
        let (status, made) = book(&n, n.acme, &format!("own {i}"), 100, 200).await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        moved.push(json!({ "tenant_id": n.acme, "model": "Stay", "id": made["id"], "values": { "room": "grey" } }));
    }
    let all = moved
        .into_iter()
        .map(|body| post(&n.w, &n.ben, "/app/update", body));
    let answers = futures_util::future::join_all(all).await;
    let how_many = |status| answers.iter().filter(|(s, _)| *s == status).count();
    let counts = (how_many(StatusCode::OK), how_many(StatusCode::CONFLICT));
    assert_eq!(counts, (1, 19), "{answers:?}");
}
