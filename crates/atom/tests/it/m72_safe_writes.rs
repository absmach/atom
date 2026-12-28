//! Writes that two callers make at once, on an app of these tests' own: of two
//! who change what they both read, one is told. On PostgreSQL and SQLite.

use atom::db::Database;
use axum::http::{Method, StatusCode};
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
entity Paper in [Tenant] {
  tenant: Tenant, @revision version: Long, author: Human, reviewers: Set<Human>, barred: Set<Human>,
};
entity Circle in [Tenant] { tenant: Tenant, people: Set<Human> };
"#;

const RULES: &str = r#"
permit (principal, action in [Action::"read", Action::"create", Action::"update", Action::"delete"], resource is Note)
when { principal in resource.tenant.admin };
permit (principal, action == Action::"read", resource is Note)
when { principal in resource.tenant.member };
permit (principal, action == Action::"read.version", resource is Note)
when { !resource.secret };
permit (principal, action == Action::"read.readers", resource is Note)
when { !resource.secret };
permit (principal, action in [Action::"read", Action::"create", Action::"update"], resource is Memo)
when { principal in resource.tenant.admin };
permit (principal, action in [Action::"read", Action::"create", Action::"update"], resource is Slot)
when { principal in resource.tenant.member };
permit (principal, action in [Action::"read", Action::"create", Action::"update"], resource is Stay)
when { principal in resource.tenant.member };
permit (principal, action in [Action::"read", Action::"create", Action::"update", Action::"update.reviewers"], resource is Paper)
when { principal in resource.tenant.member };
forbid (principal, action == Action::"update", resource is Paper)
when { principal is Human && resource.barred.contains(principal) };
forbid (principal, action == Action::"update.reviewers", resource is Paper)
when { resource.reviewers.contains(resource.author) };
permit (principal, action in [Action::"read", Action::"create"], resource is Circle)
when { principal in resource.tenant.member };
permit (principal, action == Action::"update", resource is Circle)
when { principal in resource.tenant.admin || (principal is Human && resource.people.contains(principal)) };
"#;

async fn pool() -> atom::db::Database {
    crate::common::pool_with("Note", MODELS, RULES).await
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
async fn one_record_is_read_by_its_id() {
    let n = Notes::new(false).await;
    let (_, stranger) = n.w.person("sam").await;
    let of = |id: &Value| json!({ "tenant_id": n.acme, "model": "Note", "id": id });
    let get = |token: &str, body: Value| {
        let (w, token) = (&n.w, token.to_string());
        async move { post(w, &token, "/app/get", body).await }
    };
    let listed = n.read().await;
    assert_eq!(
        get(&n.ada, of(&n.note)).await,
        (StatusCode::OK, listed.clone())
    );

    // One that is there but not theirs reads as one that is not.
    let memo = json!({ "tenant_id": n.acme, "model": "Memo", "values": { "title": "a" } });
    let memo = post(&n.w, &n.ada, "/app/create", memo).await.1["id"].clone();
    let of_memo = |id: Value| json!({ "tenant_id": n.acme, "model": "Memo", "id": id });
    assert_eq!(get(&n.ada, of_memo(memo.clone())).await.0, StatusCode::OK);
    let hidden = get(&n.ben, of_memo(memo)).await;
    assert_eq!(hidden.0, StatusCode::NOT_FOUND, "{}", hidden.1);
    assert_eq!(get(&n.ben, of_memo(json!(Uuid::new_v4()))).await, hidden);
    assert_eq!(get(&stranger, of(&n.note)).await.0, StatusCode::FORBIDDEN);
    let mut wrong = of(&n.note);
    wrong["joins"] = json!(["nothing"]);
    assert_eq!(get(&n.ada, wrong).await.0, StatusCode::BAD_REQUEST);

    let query = "query($input: JSON!) { appGet(input: $input) }";
    let gql = json!({ "query": query, "variables": { "input": of(&n.note) } });
    let (_, answer) = post(&n.w, &n.ada, "/graphql", gql).await;
    assert_eq!(answer["data"]["appGet"], listed, "{answer}");
}

#[tokio::test]
#[ignore]
async fn a_change_of_a_set_and_a_delete_count_too() {
    let n = Notes::new(false).await;
    let reader = |remove: bool| json!({ "field": "readers", "member": n.ben_id, "remove": remove });
    let members = "/app/members";
    let (status, body) = n.write(&n.ada, members, Some(1), reader(false)).await;
    assert_eq!((status, &body["revision"]), (StatusCode::OK, &json!(2)));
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
async fn a_group_of_writes_is_made_whole_or_not_at_all() {
    let n = Notes::new(false).await;
    let send = |token: &str, writes: Value| {
        let (w, token) = (&n.w, token.to_string());
        let body = json!({ "tenant_id": n.acme, "writes": writes });
        async move { post(w, &token, "/app/write", body).await }
    };
    let titles = || async {
        let body = json!({ "tenant_id": n.acme, "model": "Note", "sort": { "field": "title" } });
        let page = post(&n.w, &n.ada, "/app/list", body).await.1;
        let title = |i: &Value| i["title"].as_str().unwrap().to_string();
        let items = page["items"].as_array().unwrap();
        items.iter().map(title).collect::<Vec<_>>()
    };
    let create = |title: &str| json!({ "op": "create", "model": "Note", "values": { "title": title, "secret": false } });
    let rename = |id: Value, at: i64, title: &str| json!({ "op": "update", "model": "Note", "id": id, "expected_revision": at, "values": { "title": title } });
    let new = json!({ "created": 0 });
    let join = json!({ "op": "members", "model": "Note", "id": new, "expected_revision": 1, "field": "readers", "member": n.ben_id });
    let made = json!([
        create("b"),
        join,
        rename(new.clone(), 2, "c"),
        rename(n.note.clone(), 1, "z")
    ]);
    let (status, body) = send(&n.ada, made).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let at = |i: usize| body["items"][i]["revision"].clone();
    assert_eq!([at(0), at(1), at(2), at(3)], [1, 2, 3, 2].map(Value::from));
    assert_eq!(body["items"][0]["id"], body["items"][2]["id"]);
    assert_eq!(titles().await, ["c", "z"]);

    // Whatever stops one undoes those before it, and is said to be of it.
    let memo = json!({ "op": "create", "model": "Slot", "values": { "startsAt": 2, "endsAt": 1, "seats": 1 } });
    for (last, status, said) in [
        (
            rename(n.note.clone(), 1, "y"),
            StatusCode::CONFLICT,
            "write 1: ",
        ),
        (memo, StatusCode::BAD_REQUEST, "write 1: Slot must have"),
        (
            rename(json!({ "created": 1 }), 1, "y"),
            StatusCode::BAD_REQUEST,
            "not an earlier create",
        ),
        (
            rename(json!(Uuid::new_v4()), 1, "y"),
            StatusCode::FORBIDDEN,
            "",
        ),
    ] {
        let (answered, body) = send(&n.ada, json!([create("lost"), last])).await;
        assert_eq!(answered, status, "{body}");
        assert!(body.to_string().contains(said), "{body}");
        assert_eq!(titles().await, ["c", "z"], "{body}");
    }
    // Ben may add a slot, but no note: with one, he adds neither.
    let slot = json!({ "op": "create", "model": "Slot", "values": { "startsAt": 1, "endsAt": 2, "seats": 1 } });
    assert_eq!(
        send(&n.ben, json!([slot, create("no")])).await.0,
        StatusCode::FORBIDDEN
    );
    let slots = json!({ "tenant_id": n.acme, "model": "Slot" });
    let slots = post(&n.w, &n.ben, "/app/list", slots).await.1;
    assert_eq!(slots["items"], json!([]));
    assert_eq!(send(&n.ada, json!([])).await.0, StatusCode::BAD_REQUEST);
    let gone = json!({ "op": "delete", "model": "Note", "id": n.note, "expected_revision": 2 });
    assert_eq!(
        send(&n.ada, json!([gone, create("d")])).await.0,
        StatusCode::OK
    );
    assert_eq!(titles().await, ["c", "d"]);
}

#[tokio::test]
#[ignore]
async fn who_is_in_a_set_is_told_to_whoever_reads_it() {
    let n = Notes::new(false).await;
    let (_, stranger) = n.w.person("sam").await;
    let of = |more: &str| {
        let (acme, note) = (n.acme, n.note.as_str().unwrap());
        format!("/app/members?tenant_id={acme}&model=Note&id={note}&field=readers{more}")
    };
    let get = |token: &str, path: String| {
        let token = token.to_string();
        let w = &n.w;
        async move { w.send(Method::GET, &path, &token, None).await }
    };
    let none = json!({ "items": [], "next": null });
    assert_eq!(get(&n.ben, of("")).await, (StatusCode::OK, none.clone()));

    let mut readers = vec![n.ben_id];
    for name in ["eva", "gus"] {
        readers.push(n.w.person(name).await.0);
    }
    for (revision, reader) in (1..).zip(&readers) {
        let add = json!({ "field": "readers", "member": reader });
        let (status, body) = n.write(&n.ada, "/app/members", Some(revision), add).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    readers.sort();
    let items = |ids: &[Uuid]| ids.iter().map(|id| json!({ "id": id })).collect::<Vec<_>>();
    let all = json!({ "items": items(&readers), "next": null });
    assert_eq!(get(&n.ben, of("")).await, (StatusCode::OK, all.clone()));
    let (_, page) = get(&n.ben, of("&limit=2")).await;
    let first = json!({ "items": items(&readers[..2]), "next": readers[1] });
    assert_eq!(page, first);
    let (_, page) = get(&n.ben, of(&format!("&limit=2&after={}", readers[1]))).await;
    assert_eq!(page, json!({ "items": items(&readers[2..]), "next": null }));
    let (_, page) = get(&n.ben, of(&format!("&after={}", readers[2]))).await;
    assert_eq!(page, none);
    let query = "query($input: JSON!) { appListMembers(input: $input) }";
    let input = json!({ "tenant_id": n.acme, "model": "Note", "id": n.note, "field": "readers" });
    let body = json!({ "query": query, "variables": { "input": input } });
    let (_, answer) = post(&n.w, &n.ben, "/graphql", body).await;
    assert_eq!(answer["data"]["appListMembers"], all, "{answer}");

    // Nobody else learns of it, nor whether there is such a note.
    let (status, _) = get(&stranger, of("")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let missing = of("").replace(n.note.as_str().unwrap(), &Uuid::new_v4().to_string());
    assert_eq!(get(&n.ada, missing).await.0, StatusCode::FORBIDDEN);
    let title = of("").replace("readers", "title");
    assert_eq!(get(&n.ada, title).await.0, StatusCode::BAD_REQUEST);
    // A note that is read, with a set that is not.
    let hide = json!({ "values": { "secret": true } });
    let (status, body) = n.write(&n.ada, "/app/update", Some(4), hide).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(n.read().await["title"], "a");
    assert_eq!(get(&n.ada, of("")).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
#[ignore]
async fn a_revision_says_nothing_of_a_deleted_record_or_to_an_ended_session() {
    let n = Notes::new(false).await;
    let (status, _) = post(&n.w, &n.ada, "/auth/logout", json!({})).await;
    assert!(status.is_success(), "{status}");
    let (status, body) = n.title(&n.ada, Some(1), "b").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert!(body.get("revision").is_none(), "{body}");
    let (_, page) = post(
        &n.w,
        &n.ben,
        "/app/list",
        json!({ "tenant_id": n.acme, "model": "Note" }),
    )
    .await;
    assert_eq!(page["items"][0]["title"], "a", "{page}");

    let n = Notes::new(false).await;
    let delete = n.write(&n.ada, "/app/delete", Some(1), json!({}));
    assert_eq!(delete.await.0, StatusCode::NO_CONTENT);
    let reader = json!({ "field": "readers", "member": n.ben_id });
    for revision in [1, 2] {
        for (path, more) in [
            ("/app/update", json!({ "values": { "title": "b" } })),
            ("/app/members", reader.clone()),
            ("/app/delete", json!({})),
        ] {
            let (status, body) = n.write(&n.ada, path, Some(revision), more).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
            assert!(body.get("revision").is_none(), "{path}: {body}");
        }
    }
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

#[tokio::test]
#[ignore]
async fn a_booking_waits_for_its_own_tenant_only() {
    let n = Notes::new(false).await;
    let Database::Postgres(pool) = n.w.state.pool() else {
        return;
    };
    let other = n.w.tenant("Other").await;
    n.w.join(other, n.ben_id, "member").await;
    let (status, made) = book(&n, n.acme, "red", 10, 20).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let later = json!({ "tenant_id": n.acme, "model": "Stay", "id": made["id"], "values": { "endsAt": 25 } });

    // As if somebody were booking Acme's red room, and not done yet.
    let mut busy = pool.begin().await.expect("begin");
    sqlx::query(
        "SELECT pg_advisory_xact_lock(hashtextextended(concat_ws('/', 'stay', $1, 'red'), 0))",
    )
    .bind(n.acme.to_string())
    .execute(&mut *busy)
    .await
    .expect("the lock");
    let soon = std::time::Duration::from_secs(1);
    let waits = tokio::time::timeout(soon, book(&n, n.acme, "red", 30, 40)).await;
    assert!(waits.is_err(), "a new one did not wait: {waits:?}");
    let change = post(&n.w, &n.ben, "/app/update", later.clone());
    let waits = tokio::time::timeout(soon, change).await;
    assert!(waits.is_err(), "a change did not wait: {waits:?}");
    for (tenant, room) in [(other, "red"), (n.acme, "blue")] {
        let booked = tokio::time::timeout(soon * 10, book(&n, tenant, room, 30, 40)).await;
        assert_eq!(booked.expect("no wait").0, StatusCode::CREATED, "{room}");
    }
    busy.commit().await.expect("done");
    let (status, body) = post(&n.w, &n.ben, "/app/update", later).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// The rule of a set holds on the record that a change leaves, as that of a
/// field does: else nothing of the change is kept.
#[tokio::test]
#[ignore]
async fn a_set_is_left_as_its_rule_allows() {
    let n = Notes::new(false).await;
    let (eva_id, _) = n.w.person("eva").await;
    let send = |token: &str, path: &str, mut body: Value| {
        body["tenant_id"] = json!(n.acme);
        let (w, token, path) = (&n.w, token.to_string(), path.to_string());
        async move { post(w, &token, &path, body).await }
    };
    let paper = json!({ "model": "Paper", "values": { "author": eva_id } });
    let paper = send(&n.ben, "/app/create", paper).await.1["id"].clone();
    let left = || async {
        let get = json!({ "model": "Paper", "id": paper });
        let version = send(&n.ben, "/app/get", get).await.1["version"].clone();
        let mut held = Vec::new();
        for field in ["reviewers", "barred"] {
            let (acme, id) = (n.acme, paper.as_str().unwrap());
            let of = format!("/app/members?tenant_id={acme}&model=Paper&id={id}&field={field}");
            held.push(n.w.send(Method::GET, &of, &n.ben, None).await.1["items"].clone());
        }
        (version, held)
    };
    let put = |field: &str, who: Uuid| json!({ "op": "members", "model": "Paper", "id": paper, "expected_revision": 1, "field": field, "member": who });
    let before = left().await;
    // Its author is not to review it, and who is barred does not change it.
    for refused in [put("reviewers", eva_id), put("barred", n.ben_id)] {
        let (status, says) = send(&n.ben, "/app/write", json!({ "writes": [refused] })).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{says}");
        let mut one = refused;
        one.as_object_mut().unwrap().remove("op");
        let (status, says) = send(&n.ben, "/app/members", one).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{says}");
        assert_eq!(left().await, before);
    }
    let (status, says) = send(
        &n.ben,
        "/app/write",
        json!({ "writes": [put("reviewers", n.ben_id)] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{says}");

    // Whose right comes from being in it alone takes out others, not themselves.
    let circle = send(
        &n.ada,
        "/app/create",
        json!({ "model": "Circle", "values": {} }),
    )
    .await;
    let of = |who: Uuid, remove: bool| json!({ "model": "Circle", "id": circle.1["id"], "field": "people", "member": who, "remove": remove });
    for (token, who, remove, expected) in [
        (&n.ada, n.ben_id, false, StatusCode::OK),
        (&n.ben, eva_id, false, StatusCode::OK),
        (&n.ben, eva_id, true, StatusCode::OK),
        (&n.ben, n.ben_id, true, StatusCode::FORBIDDEN),
        (&n.ada, n.ben_id, true, StatusCode::OK),
    ] {
        let (status, says) = send(token, "/app/members", of(who, remove)).await;
        assert_eq!(status, expected, "{says}");
    }
}
