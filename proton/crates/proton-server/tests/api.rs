//! The server as a program on this machine meets it: who may ask, which files
//! it touches, and a project's database from nothing to rows.

mod common;

use common::{serving, studio, until, Studio};
use serde_json::{json, Value};
use std::io::Write as _;
use std::net::TcpStream;
use std::path::PathBuf;

#[tokio::test(flavor = "multi_thread")]
async fn only_studio_itself_is_answered() {
    let s = studio("guard").await;
    let [host, token] = s.own();
    let get = |headers: &[&str]| {
        let headers: Vec<String> = headers.iter().map(|h| h.to_string()).collect();
        tokio::task::block_in_place(|| s.raw("GET /api/project", &headers, "").0)
    };
    let origin = format!("origin: http://{}", s.addr);
    assert_eq!(get(&[&host, &token]), 200);
    assert_eq!(get(&[&host, &token, &origin]), 200);
    assert_eq!(get(&[&host]), 401);
    assert_eq!(get(&[&host, "authorization: Bearer 00"]), 401);
    assert_eq!(get(&[&host, &token, "origin: https://evil.test"]), 403);
    assert_eq!(get(&[&host, &token, "origin: null"]), 403);
    let port = s.addr.port();
    assert_eq!(get(&[&format!("host: evil.test:{port}"), &token]), 403);
    assert_eq!(get(&[&token]), 403);
    std::fs::remove_dir_all(&s.dir).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_embedded_studio_shows_the_project_and_changes_only_rows() {
    let s = serving("embedded", true, None).await;
    assert_eq!(
        s.good("GET /api/project", Value::Null).await["embedded"],
        true
    );
    s.good("GET /api/matrix", Value::Null).await;
    s.good("GET /api/files?name=schema/app.cedar", Value::Null)
        .await;
    s.good("GET /api/database/state", Value::Null).await;

    let file = json!({ "name": "schema/app.cedar", "text": "", "was": null });
    assert_eq!(s.ask("PUT /api/files", file).await.0, 405);
    let model = json!({ "do": "add_model", "name": "Other" });
    assert_eq!(s.ask("POST /api/design", model).await.0, 405);
    for line in [
        "GET /api/terminals",
        "POST /api/terminals",
        "POST /api/run",
        "POST /api/database/open",
        "POST /api/database/reset",
        "POST /api/migrations",
        "GET /api/projects",
    ] {
        assert_eq!(s.ask(line, Value::Null).await.0, 404, "{line}");
    }
    std::fs::remove_dir_all(&s.dir).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_projects_own_files_are_read_and_written() {
    let s = studio("files").await;
    let outside = s.dir.with_extension("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.toml"), "a = 1").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, s.dir.join("seeds")).unwrap();
        std::os::unix::fs::symlink(outside.join("secret.toml"), s.dir.join("link.toml")).unwrap();
        std::os::unix::fs::symlink(outside.join("new.toml"), s.dir.join("dangling.toml")).unwrap();
    }
    let up = format!(
        "../{}/secret.toml",
        outside.file_name().unwrap().to_string_lossy()
    );
    let absolute = outside.join("secret.toml").display().to_string();
    for name in [
        &up,
        "schema/../../secret.toml",
        &absolute,
        "seeds/secret.toml",
        "seeds/new/deep.toml",
        "link.toml",
        "dangling.toml",
        ".git/config.toml",
        "run.sh",
        "",
    ] {
        let encoded = name.replace('/', "%2F");
        let (status, answer) = s
            .ask(&format!("GET /api/files?name={encoded}"), Value::Null)
            .await;
        assert_eq!(status, 400, "read {name}: {answer}");
        let body = json!({ "name": name, "text": "x" });
        let (status, answer) = s.ask("PUT /api/files", body).await;
        assert_eq!(status, 400, "wrote {name}: {answer}");
    }
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 1);
    let kept = std::fs::read_to_string(outside.join("secret.toml")).unwrap();
    assert_eq!(kept, "a = 1");

    let body = json!({ "name": "schema/more.cedar", "text": "// more" });
    s.good("PUT /api/files", body).await;
    let read = s
        .good("GET /api/files?name=schema%2Fmore.cedar", Value::Null)
        .await;
    assert_eq!(read["text"], "// more");

    // Written only while the file says what was read: else a conflict.
    let body = json!({ "name": "schema/more.cedar", "text": "// two", "was": "// one" });
    let (status, answer) = s.ask("PUT /api/files", body).await;
    assert_eq!(
        (status, &answer["code"]),
        (409, &json!("CONFLICT")),
        "{answer}"
    );
    let body = json!({ "name": "schema/more.cedar", "text": "// two", "was": "// more" });
    s.good("PUT /api/files", body).await;

    // So is a change made on the canvas, worked out from the file it reads.
    std::fs::create_dir_all(s.dir.join("ui/src")).unwrap();
    std::fs::write(s.dir.join("ui/src/a.tsx"), "<p>One</p>\n").unwrap();
    let at = "src%2Fa.tsx%3A1%3A0";
    let read = s
        .good(&format!("GET /api/ui/source?at={at}"), Value::Null)
        .await;
    assert_eq!(
        (&read["file"], &read["text"]),
        (&json!("ui/src/a.tsx"), &json!("<p>One</p>\n"))
    );
    let edit = |before: &str| json!([{ "at": "src/a.tsx:1:0", "before": before, "after": "<p>Two</p>\n" }]);
    let (status, answer) = s.ask("POST /api/ui/edit", edit("<p>Zero</p>\n")).await;
    assert_eq!(status, 409, "{answer}");
    let done = s.good("POST /api/ui/edit", edit("<p>One</p>\n")).await;
    assert_eq!(done["undoable"], 1);
    std::fs::write(s.dir.join("ui/src/a.tsx"), "<p>Mine</p>\n").unwrap();
    let (status, answer) = s.ask("POST /api/ui/edit/undo", Value::Null).await;
    assert_eq!(status, 409, "{answer}");
    // Undone while the file says what was written, and done again.
    std::fs::write(s.dir.join("ui/src/a.tsx"), "<p>Two</p>\n").unwrap();
    let steps = |v: &Value| (v["undoable"].clone(), v["redoable"].clone());
    let undone = s.good("POST /api/ui/edit/undo", Value::Null).await;
    assert_eq!(steps(&undone), (json!(0), json!(1)));
    let again = s.good("POST /api/ui/edit/redo", Value::Null).await;
    assert_eq!(steps(&again), (json!(1), json!(0)));
    // The theme's values are changed by name, among the same steps, and the
    // settings follow.
    assert_eq!(
        s.good("GET /api/ui/theme", Value::Null).await,
        json!({ "file": null, "variables": [] })
    );
    let css = ":root { --look-primary: #111111; --gap: 4px; }";
    std::fs::write(s.dir.join("ui/src/theme.css"), css).unwrap();
    let main = |s: &Studio| {
        let settings = std::fs::read_to_string(s.dir.join("ui/ui.toml")).unwrap();
        settings.contains("color = \"#222222\"")
    };
    let to = json!({ "--look-primary": "#222222" });
    let done = s.good("POST /api/ui/theme", to).await;
    assert_eq!(done["file"], "ui/src/theme.css");
    assert_eq!(steps(&done), (json!(2), json!(0)));
    let theme = s.good("GET /api/ui/theme", Value::Null).await;
    assert_eq!(
        theme["variables"][0],
        json!({ "name": "--look-primary", "value": "#222222", "kind": "colour" })
    );
    assert!(main(&s));
    s.good("POST /api/ui/edit/undo", Value::Null).await;
    assert!(!main(&s));
    let bad = json!({ "--gap": "4px; color: red" });
    let (status, _) = s.ask("POST /api/ui/theme", bad).await;
    assert_eq!(status, 400);
    // How Studio was left is kept with the project, small and an object.
    assert_eq!(s.good("GET /api/studio/view", Value::Null).await, json!({}));
    let left = json!({ "path": "/ui?view=canvas", "role": "admin" });
    s.good("PUT /api/studio/view", left.clone()).await;
    assert_eq!(s.good("GET /api/studio/view", Value::Null).await, left);
    let (status, _) = s.ask("PUT /api/studio/view", json!(["no"])).await;
    assert_eq!(status, 400);
    let big = json!({ "path": "x".repeat(20_000) });
    let (status, _) = s.ask("PUT /api/studio/view", big).await;
    assert_eq!(status, 400);
    std::fs::write(s.dir.join(".proton/studio.json"), "{").unwrap();
    assert_eq!(
        s.good("GET /api/studio/view", Value::Null).await,
        json!({}),
        "broken, none"
    );
    let (status, _) = s
        .ask(
            "GET /api/ui/source?at=..%2Fproton.toml%3A1%3A0",
            Value::Null,
        )
        .await;
    assert_eq!(status, 400);
    std::fs::remove_dir_all(&s.dir).unwrap();
    std::fs::remove_dir_all(&outside).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_goes_from_its_model_to_rows_as_someone_sees_them() {
    let s = studio("rows").await;
    let project = s.good("GET /api/project", Value::Null).await;
    assert_eq!(project["database"], "sqlite");
    assert!(project["schema"]["models"]["Tag"].is_object(), "{project}");
    assert_eq!(s.ask("GET /api/database", Value::Null).await.0, 400);
    let wrote = s.good("POST /api/migrations", Value::Null).await;
    assert_eq!(wrote["wrote"], "migrations/sqlite/0001_init.sql");
    s.good("POST /api/database/open", Value::Null).await;
    // Asked once before, so that what the seeds were is kept.
    s.good("GET /api/database/state", Value::Null).await;
    for (table, count) in [("tenants", 1), ("human", 2), ("tag", 6)] {
        let more = json!({ "table": table, "count": count });
        s.good("POST /api/database/rows", more).await;
        // The seed just written and loaded is told as such at once, before
        // the project is read again.
        let state = s.good("GET /api/database/state", Value::Null).await;
        assert_eq!(state["state"]["old_seeds"], false, "{state}");
        assert_eq!(state["state"]["seeds"], json!([]), "{state}");
    }
    let state = s.good("GET /api/database/state", Value::Null).await;
    assert_eq!(state["state"]["pending"], json!([]));

    let tables = s.good("GET /api/database", Value::Null).await;
    let items = tables["items"].as_array().unwrap();
    let tag = items.iter().find(|t| t["name"] == "tag").unwrap();
    assert_eq!((&tag["app"], &tag["rows"]), (&json!(true), &json!(6)));

    let ask = |q: Value| s.good("POST /api/database/query", q);
    let all = ask(json!({ "sql": "SELECT owner_id, (SELECT id FROM tenants) FROM tag" })).await;
    let who = json!({ "caller": all["rows"][0][0], "tenant": all["rows"][0][1] });
    let seen = json!({ "sql": "SELECT count(*) FROM tag", "as": who });
    let (status, seen) = s.ask("POST /api/database/query", seen).await;
    // Whether made-up people are active members is the seeds' choice.
    assert!(
        status == 200 || seen["error"].to_string().contains("not active"),
        "{seen}"
    );
    if status == 200 {
        assert_ne!(
            seen["rows"],
            json!([["6"]]),
            "the caller sees fewer: {seen}"
        );
        // However the table is named, it is seen through the caller's rules.
        for name in ["'tag'", "\"tag\"", "[tag]", "`tag`"] {
            let sql = format!("SELECT count(*) FROM {name}");
            let other = ask(json!({ "sql": sql, "as": who })).await;
            assert_eq!(other["rows"], seen["rows"], "{name}");
        }
        // Past the veil, as SQLite reads names: refused, by SQLite itself.
        for past in [
            "SELECT count(*) FROM 'main'.tag",
            "SELECT count(*) FROM 'main' /* x */ . tag",
            "SELECT count(*) FROM \"main\"--\n.\"tag\"",
            "SELECT count(*) FROM (SELECT * FROM 'main' . 'tag')",
        ] {
            let past = json!({ "sql": past, "as": who });
            let (status, said) = s.ask("POST /api/database/query", past.clone()).await;
            assert_eq!(status, 400, "{past}: {said}");
        }
    }
    let gone = json!({ "sql": "DELETE FROM tag" });
    assert_eq!(ask(gone).await, json!({ "writes": true }));
    // A batch that commits halfway keeps nothing: SQLite refuses its COMMIT.
    let halfway =
        "CREATE TABLE kept (begin ATOMIC); INSERT INTO kept VALUES (1); COMMIT; SELECT nothing";
    let (status, _) = s
        .ask(
            "POST /api/database/query",
            json!({ "sql": halfway, "write": true }),
        )
        .await;
    assert_eq!(status, 400);
    let kept =
        ask(json!({ "sql": "SELECT count(*) FROM sqlite_master WHERE name = 'kept'" })).await;
    assert_eq!(kept["rows"], json!([["0"]]), "{kept}");
    let gone = json!({ "sql": "DELETE FROM tag", "write": true });
    assert_eq!(ask(gone).await["changed"], 6);
    std::fs::remove_dir_all(&s.dir).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_change_is_not_saved_over_one_made_meanwhile() {
    let s = studio("model").await;
    let seen = s.good("GET /api/design", Value::Null).await["declared"]["Tag"].clone();
    assert_eq!(seen["fields"]["name"], "String", "{seen}");
    // Out of Studio, and read again before the change is saved.
    let file = s.dir.join("schema/app.cedarschema");
    let text = std::fs::read_to_string(&file).unwrap();
    // Only optional now: the type stays, and the change is still seen.
    std::fs::write(&file, text.replace("name: String", "name?: String")).unwrap();
    let mut now = Value::Null;
    for _ in 0..100 {
        now = s.good("GET /api/design", Value::Null).await["declared"]["Tag"].clone();
        if now != seen {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_ne!(now, seen, "{now}");
    let save = |seen: &Value| {
        json!({
            "do": "save_field", "model": "Tag", "old": "name", "name": "name",
            "type": "String", "optional": false, "seen": seen,
        })
    };
    assert_eq!(s.ask("POST /api/design", save(&seen)).await.0, 409);
    assert!(std::fs::read_to_string(&file)
        .unwrap()
        .contains("name?: String"));
    s.good("POST /api/design", save(&now)).await;
    assert!(std::fs::read_to_string(&file)
        .unwrap()
        .contains("name: String"));
    std::fs::remove_dir_all(&s.dir).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_becomes_a_test_when_the_test_data_gives_it() {
    let s = studio("case").await;
    let data = r#"[fixtures]
Shop = [{ id = 1 }]
Human = [{ id = 10 }, { id = 11 }]
Membership = [{ id = 1, shop = 1, principal = "human:10", roles = [] }]
Tag = [{ id = 5, shop = 1, owner = 10, name = "a" }]
"#;
    let file = json!({ "name": "access.tests.toml", "text": data });
    s.good("PUT /api/files", file).await;
    let id = |n: u8| format!("00000000-0000-4000-8000-0000000000{n:02x}");
    // As the database has them, and as the test data does.
    let case = json!({
        "caller": id(10), "tenant": id(1), "model": "Tag", "id": id(5),
        "action": "read", "expect": true,
    });
    s.good("POST /api/tests/case", case.clone()).await;
    let mine = json!({
        "caller": "human:11", "tenant": 1, "model": "Tag", "id": 5,
        "action": "read", "expect": false,
    });
    s.good("POST /api/tests/case", mine).await;
    let tests = s.good("GET /api/tests", Value::Null).await;
    assert_eq!(tests["ok"], json!([true, true]), "{tests}");

    for (field, other) in [
        ("expect", json!(false)),
        ("id", json!(id(6))),
        ("caller", json!(id(12))),
        ("caller", json!("4b0f3b52-7c3e-4e4e-9a57-2a7a6f1f2d11")),
        ("action", json!("sell")),
    ] {
        let mut of = case.clone();
        of["expect"] = json!(true);
        of[field] = other;
        let (status, why) = s.ask("POST /api/tests/case", of).await;
        assert_eq!(status, 400, "{field}: {why}");
    }
    let tests = s.good("GET /api/tests", Value::Null).await;
    assert_eq!(tests["ok"].as_array().map(Vec::len), Some(2));
    std::fs::remove_dir_all(&s.dir).unwrap();
}

/// News as the page hears it: what each says changed, as it comes.
fn listen(s: &Studio) -> std::sync::mpsc::Receiver<String> {
    let mut stream = TcpStream::connect(s.addr).unwrap();
    let [host, auth] = s.own();
    let ask = format!("GET /api/events HTTP/1.1\r\n{host}\r\n{auth}\r\n\r\n");
    stream.write_all(ask.as_bytes()).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let lines = std::io::BufRead::lines(std::io::BufReader::new(stream));
        for line in lines.map_while(Result::ok) {
            let Some(data) = line.strip_prefix("data: ") else {
                continue;
            };
            let news: Value = serde_json::from_str(data).unwrap();
            if tx
                .send(news["what"].as_str().unwrap_or_default().to_string())
                .is_err()
            {
                return;
            }
        }
    });
    rx
}

/// What news comes within a moment after the last.
fn told(rx: &std::sync::mpsc::Receiver<String>) -> Vec<String> {
    let first = rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
    let rest = std::iter::from_fn(|| rx.recv_timeout(std::time::Duration::from_millis(800)).ok());
    std::iter::once(first).chain(rest).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn another_database_named_by_hand_is_told_as_the_database() {
    let s = studio("named").await;
    let news = tokio::task::block_in_place(|| listen(&s));
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let write = |name: &str, text: &str| std::fs::write(s.dir.join(name), text).unwrap();
    let edit = std::fs::read_to_string(s.dir.join("schema/app.cedarschema")).unwrap();
    write("schema/app.cedarschema", &format!("{edit}\n"));
    let heard = tokio::task::block_in_place(|| told(&news));
    assert_eq!(
        heard,
        ["project"],
        "an edit of the model leaves the database"
    );
    write(
        "proton.toml",
        "runtime = \"atom\"\ndatabase = \"postgres\"\n",
    );
    let heard = tokio::task::block_in_place(|| told(&news));
    assert_eq!(heard, ["project", "database"]);
}

/// A file of an example: not one of Atom's own, or it would be run here.
fn example(name: &str) -> String {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects-fixed");
    std::fs::read_to_string(dir.join(name)).unwrap()
}

const WORKSPACES: &str = "[fixtures]
Workspace = [{ id = 1, name = \"Acme\", plan = \"team\" }]
User = [{ id = 10, email = \"ada@acme.test\" }]
Membership = [{ id = 1, workspace = 1, principal = \"user:10\", roles = [\"admin\"] }]
";

/// Put the example's records, rules and migration in a project.
fn workspaces(dir: &std::path::Path) {
    use proton_core::sql::Dialect;
    std::fs::remove_dir_all(dir.join("schema")).unwrap();
    std::fs::create_dir(dir.join("schema")).unwrap();
    let from = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects-fixed");
    for file in std::fs::read_dir(from.join("schema")).unwrap() {
        let name = format!("schema/{}", file.unwrap().file_name().to_str().unwrap());
        std::fs::write(dir.join(&name), example(&name)).unwrap();
    }
    std::fs::write(
        dir.join("access.props.cedar"),
        example("access.props.cedar"),
    )
    .unwrap();
    std::fs::write(dir.join("proton.toml"), "database = \"sqlite\"\n").unwrap();
    let schema = proton_core::project::load(dir).unwrap().schema.unwrap();
    let m = proton_engine::migrations::load(dir, &schema, Dialect::Sqlite).unwrap();
    m.write(dir, &schema, "init").unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_database_with_something_else_in_it_is_the_persons_to_decide_on() {
    let sql = |sql: &str, write: bool| json!({ "sql": sql, "write": write });
    let stage = |v: &Value| v["wizard"]["stage"].as_str().unwrap().to_string();
    let refused = |p: &Value| {
        let why = p[5]["why"][0].as_str();
        why.is_some_and(|w| w.contains("has mine, which no migration"))
    };
    for (decision, kept) in [("apply", true), ("reset", false)] {
        let s = studio(&format!("theirs-{decision}")).await;
        // Someone's own, before there was any migration.
        let file = s.dir.join(proton_engine::reset::SQLITE);
        let mut c = proton_engine::db::open_sqlite(&file).unwrap();
        c.batch("CREATE TABLE mine (word TEXT); INSERT INTO mine VALUES ('kept');")
            .unwrap();
        drop(c);
        workspaces(&s.dir);
        std::fs::create_dir_all(s.dir.join("seeds")).unwrap();
        std::fs::write(s.dir.join("seeds/0001_demo.toml"), WORKSPACES).unwrap();
        let tests = example("access.tests.toml");
        std::fs::write(s.dir.join("access.tests.toml"), tests).unwrap();
        let building = json!({ "stage": "building", "about": "Tags", "questions": [] });
        std::fs::write(s.dir.join(".proton/new-app.json"), building.to_string()).unwrap();

        until(&s, "GET /api/new-app/parts", refused).await;
        assert_eq!(s.ask("POST /api/database/open", Value::Null).await.0, 400);
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        let word = sql("select word from mine", false);
        let rows = s.good("POST /api/database/query", word.clone()).await;
        assert!(rows.to_string().contains("kept"), "{rows}");
        let now = s.good("GET /api/new-app", Value::Null).await;
        assert_eq!(stage(&now), "building");

        // Decided, Studio goes on by itself.
        s.good(&format!("POST /api/database/{decision}"), Value::Null)
            .await;
        until(&s, "GET /api/new-app", |a| stage(a) == "done").await;
        let (_, rows) = s.ask("POST /api/database/query", word).await;
        assert_eq!(rows.to_string().contains("kept"), kept, "{rows}");
        let mut c = proton_engine::db::open_sqlite(&file).unwrap();
        assert_eq!(c.seeded().unwrap().len(), 1);
        std::fs::remove_dir_all(&s.dir).unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn studio_goes_on_once_what_was_asked_for_holds_and_not_when_a_page_says_so() {
    use proton_engine::ui::test::{source, Report, Visit, REPORT};
    let s = studio("made").await;
    let write = |name: &str, text: &str| {
        let path = s.dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let said = |stage: &str| json!({ "stage": stage, "about": "Tags", "questions": [] });
    for stage in ["building", "done"] {
        assert_eq!(s.ask("PUT /api/new-app", said(stage)).await.0, 400);
    }
    s.good("PUT /api/new-app", said("plan")).await;
    let stage = |v: &Value| v["wizard"]["stage"].as_str().unwrap().to_string();
    // An agent that does not start builds nothing.
    let ask = |task: &str| json!({ "task": task, "id": null, "kind": "none", "size": [80, 24] });
    let (status, _) = s.ask("POST /api/terminals/ask", ask("new_app")).await;
    assert_eq!(status, 400);
    assert_eq!(
        stage(&s.good("GET /api/new-app", Value::Null).await),
        "plan"
    );

    workspaces(&s.dir);
    let of = example;
    // The files are there, and neither holds.
    write("access.tests.toml", "");
    write(
        "seeds/0001_demo.toml",
        "[fixtures]\nRocket = [{ id = 1 }]\n",
    );
    write(".proton/new-app.json", &said("building").to_string());
    let stands = |parts: &Value| -> Vec<String> {
        let parts = parts.as_array().unwrap().iter();
        parts
            .map(|p| p["stands"].as_str().unwrap().into())
            .collect()
    };
    let half = ["valid", "valid", "invalid", "valid", "invalid", "missing"];
    until(&s, "GET /api/new-app/parts", |p| stands(p) == half).await;
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    assert_eq!(
        stage(&s.good("GET /api/new-app", Value::Null).await),
        "building"
    );
    assert!(!s.dir.join(".proton/atom.sqlite").exists());

    // Mended, the database is made of them, and Studio goes on by itself.
    let seed = WORKSPACES;
    write("access.tests.toml", &of("access.tests.toml"));
    write("seeds/0001_demo.toml", seed);
    until(&s, "GET /api/new-app", |a| stage(a) == "done").await;
    let parts = s.good("GET /api/new-app/parts", Value::Null).await;
    assert_eq!(stands(&parts), ["valid"; 6], "{parts}");

    // Other demo data, once someone made a row: it is said to be old, nothing
    // is taken away, and Studio goes on once the person has reset it.
    let write_sql = |sql: &str| json!({ "sql": sql, "write": true });
    for sql in [
        "create table mine (word text)",
        "insert into mine values ('kept')",
    ] {
        s.good("POST /api/database/query", write_sql(sql)).await;
    }
    write(".proton/new-app.json", &said("building").to_string());
    write("seeds/0001_demo.toml", &seed.replace("Acme", "Initech"));
    let stale = |p: &Value| p[5]["why"][0].as_str().is_some_and(|w| w.contains("older"));
    until(&s, "GET /api/new-app/parts", stale).await;
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    let rows = s
        .good(
            "POST /api/database/query",
            json!({ "sql": "select word from mine", "write": false }),
        )
        .await;
    assert!(rows.to_string().contains("kept"), "{rows}");
    assert_eq!(
        stage(&s.good("GET /api/new-app", Value::Null).await),
        "building"
    );
    s.good("POST /api/database/reset", Value::Null).await;
    until(&s, "GET /api/new-app", |a| stage(a) == "done").await;

    // The same of its UI: a screen that nobody opened is not made.
    s.good("POST /api/ui/see-tenant", Value::Null).await;
    // Leaving one out keeps the rest, also where nothing was planned yet, and
    // it can be taken again.
    let ui = s.good("GET /api/ui", Value::Null).await;
    assert_eq!(ui["plan"], Value::Null);
    let suggested = ui["suggested"].clone();
    let first = &suggested[0]["id"];
    let n = suggested.as_array().unwrap().len();
    for (change, left) in [("remove", n - 1), ("add", n), ("add", n)] {
        let body = json!({ "do": change, "id": first });
        s.good("POST /api/ui/screens", body).await;
        let ui = s.good("GET /api/ui", Value::Null).await;
        assert_eq!(ui["plan"].as_array().unwrap().len(), left, "{change}");
    }
    // With none left, there is nothing to make.
    for one in suggested.as_array().unwrap() {
        let body = json!({ "do": "remove", "id": one["id"] });
        s.good("POST /api/ui/screens", body).await;
    }
    let (_, no) = s.ask("POST /api/terminals/ask", ask("build_ui")).await;
    assert!(no["error"].as_str().unwrap().contains("left out"), "{no}");
    for one in suggested.as_array().unwrap() {
        let body = json!({ "do": "add", "id": one["id"] });
        s.good("POST /api/ui/screens", body).await;
    }
    // Nor is it being made by an agent that does not start.
    let (status, _) = s.ask("POST /api/terminals/ask", ask("build_ui")).await;
    assert_eq!(status, 400);
    let ui = s.good("GET /api/ui", Value::Null).await;
    assert_eq!(ui["ideas"]["making"], false);
    // While it is made, all but the last can be left out.
    let making = |yes: bool| {
        write(
            ".proton/ui-ideas.json",
            &json!({ "making": yes }).to_string(),
        )
    };
    making(true);
    let (last, rest) = suggested.as_array().unwrap().split_last().unwrap();
    for one in rest {
        let body = json!({ "do": "remove", "id": one["id"] });
        s.good("POST /api/ui/screens", body).await;
    }
    let body = json!({ "do": "remove", "id": last["id"] });
    let (_, no) = s.ask("POST /api/ui/screens", body).await;
    assert!(no["error"].as_str().unwrap().contains("being made"), "{no}");
    let ui = s.good("GET /api/ui", Value::Null).await;
    assert_eq!(ui["plan"].as_array().unwrap().len(), 1);
    making(false);
    for one in rest {
        let body = json!({ "do": "add", "id": one["id"] });
        s.good("POST /api/ui/screens", body).await;
    }
    write("ui/ui.toml", "dev = \"true\"\n");
    write("ui/src/app.tsx", "one");
    let ui = s.good("GET /api/ui", Value::Null).await;
    let found = ui["found"].as_array().unwrap();
    assert!(!found.iter().any(|f| f["level"] == "problem"), "{found:?}");
    let now = source(&s.dir).unwrap();
    let mut report = Report::default();
    for screen in ui["plan"].as_array().unwrap() {
        let id = screen["id"].as_str().unwrap();
        report.sources.insert(id.into(), now.clone());
        for role in screen["roles"].as_array().unwrap() {
            report.visits.push(Visit {
                screen: id.into(),
                role: role.as_str().unwrap().into(),
                ..Visit::default()
            });
        }
    }
    assert!(!report.visits.is_empty());
    let keep = |r: &Report| write(REPORT, &serde_json::to_string(r).unwrap());
    write(".proton/ui-ideas.json", "{ \"making\": true }");
    keep(&report);
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    let ui = s.good("GET /api/ui", Value::Null).await;
    assert_eq!(ui["ideas"]["making"], true);
    assert_eq!(ui["made"][0]["stands"], "invalid", "{}", ui["made"]);
    let next = s.good("GET /api/next", Value::Null).await;
    assert_eq!(next["tones"]["ui"], "wait", "{next}");
    for v in &mut report.visits {
        v.path = "/opened".into();
    }
    keep(&report);
    let ui = until(&s, "GET /api/ui", |ui| ui["ideas"]["making"] == false).await;
    assert_eq!(ui["ideas"]["made"], true);
    let next = s.good("GET /api/next", Value::Null).await;
    assert_eq!(next["tones"]["ui"], "good", "{next}");
    // A change does not make it wrong, only checked before.
    write("ui/src/app.tsx", "two");
    let ui = s.good("GET /api/ui", Value::Null).await;
    assert_eq!(ui["made"][0]["stands"], "stale", "{}", ui["made"]);
    let next = s.good("GET /api/next", Value::Null).await;
    assert_eq!(next["tones"]["ui"], "good", "{next}");
    std::fs::remove_dir_all(&s.dir).unwrap();
}

/// A server of its own, for a machine whose Docker does not answer.
struct NoDocker(std::process::Child);

impl Drop for NoDocker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_that_cannot_start_is_not_built_and_says_why() {
    use proton_core::sql::Dialect;
    use std::io::BufRead as _;
    let dir = std::env::temp_dir().join(format!("proton-server-no-run-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let write = |name: &str, text: &str| {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("proton.toml", "runtime = \"atom\"\ndatabase = \"sqlite\"\n");
    write(
        "schema/app.cedarschema",
        "@tenant entity Shop { admin: Role };\n\
         entity Note in [Shop] { shop: Shop, owner: Human, title: String };",
    );
    write(
        "schema/app.cedar",
        "permit (principal, action == Action::\"read\", resource is Note) \
         when { resource.owner == principal };",
    );
    write(
        "access.tests.toml",
        "[fixtures]\nShop = [{ id = 1 }]\nHuman = [{ id = 10 }]\n\
         Membership = [{ id = 1, shop = 1, principal = \"human:10\", roles = [\"admin\"] }]\n\
         Note = [{ id = 5, shop = 1, owner = 10, title = \"A\" }]\n\
         [[case]]\ncaller = \"human:10\"\ntenant = 1\nmodel = \"Note\"\nid = 5\n\
         action = \"read\"\nexpect = true\n",
    );
    write(
        "seeds/0001_demo.toml",
        "[fixtures]\nShop = [{ id = 1, name = \"Acme\", alias = \"acme\" }]\n",
    );
    let schema = proton_core::project::load(&dir).unwrap().schema.unwrap();
    let m = proton_engine::migrations::load(&dir, &schema, Dialect::Sqlite).unwrap();
    m.write(&dir, &schema, "init").unwrap();
    let building = json!({ "stage": "building", "about": "Notes", "questions": [] });
    write(".proton/new-app.json", &building.to_string());

    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_proton-server"))
        .arg(&dir)
        .env("DOCKER_HOST", "tcp://127.0.0.1:1")
        .env_remove("DOCKER_CONTEXT")
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = String::new();
    let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
    out.read_line(&mut said).unwrap();
    let _child = NoDocker(child);
    let (addr, token) = (said.trim().split_once("http://").unwrap().1)
        .split_once("/#token=")
        .unwrap();
    let s = Studio {
        addr: addr.parse().unwrap(),
        token: token.into(),
        dir: dir.clone(),
    };
    let failed = |p: &Value| p[6]["stands"] == "invalid";
    let parts = until(&s, "GET /api/new-app/parts", failed).await;
    let all = parts.as_array().unwrap();
    assert!(all[..6].iter().all(|p| p["stands"] == "valid"), "{parts}");
    let why = parts[6]["why"][0].as_str().unwrap();
    assert!(why.contains("Docker"), "{why}");
    // It is not tried over and over, and stays to be built.
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    let now = s.good("GET /api/new-app", Value::Null).await;
    assert_eq!(now["wizard"]["stage"], "building");
    let run = s.good("GET /api/run", Value::Null).await;
    assert_eq!(run["on"], false, "{run}");
    assert!(run["heard"]["state"]["failed"].is_string(), "{run}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn wider_access_waits_for_a_person() {
    let s = studio("review").await;
    let held = |a: &Value| a["review"]["held"].as_array().map_or(0, Vec::len);
    // What is there when Studio first opens it is what later changes are
    // compared with.
    s.good("GET /api/next", Value::Null).await;
    let first = s.good("GET /api/review", Value::Null).await;
    assert_eq!((held(&first), &first["working"]), (0, &json!(false)));
    assert!(first["review"]["since"].is_u64(), "{first}");

    let rule = |rest: &str| {
        let text = format!(
            "@id(\"read\") permit (principal, action == Action::\"read\", resource is Tag) {rest};"
        );
        std::fs::write(s.dir.join("schema/app.cedar"), text).unwrap();
    };
    rule("");
    let seen = until(&s, "GET /api/review", |a| held(a) > 0).await;
    let text = seen["review"]["held"][0]["text"].as_str().unwrap();
    assert!(text.contains("access to Tag widened"), "{text}");
    let is_held = |a: &Value| a["step"]["go"][1]["access"] == "changes";
    let next = until(&s, "GET /api/next", is_held).await;
    assert!(next["step"]["text"].as_str().unwrap().contains(text));
    assert_eq!(next["tones"]["access"], "wait");

    // Only what was shown is accepted.
    let other = json!({ "id": "another" });
    let (status, _) = s.ask("POST /api/review/accept", other).await;
    assert_eq!(status, 409);
    let id = json!({ "id": seen["review"]["id"] });
    s.good("POST /api/review/accept", id).await;
    assert_eq!(held(&s.good("GET /api/review", Value::Null).await), 0);
    assert!(!is_held(&s.good("GET /api/next", Value::Null).await));
    std::fs::remove_dir_all(&s.dir).unwrap();
}

/// What an agent does with Proton's tools, from a program of its own.
#[tokio::test(flavor = "multi_thread")]
async fn the_pages_hear_what_an_agent_does_elsewhere() {
    let s = studio("elsewhere").await;
    let note = json!({ "id": 0, "screen": "home", "role": "member", "selector": "h1", "shows": "Hi", "text": "Larger", "at": null });
    let id = s.good("POST /api/ui/notes", note).await["id"].clone();
    let news = tokio::task::block_in_place(|| listen(&s));
    // Past the news of the note itself.
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    while news.try_recv().is_ok() {}
    let id = id.as_u64().unwrap();
    proton_engine::ui::notes::mark(&s.dir, &[id], proton_engine::ui::notes::State::Done).unwrap();
    std::fs::write(s.dir.join(proton_engine::mcp::TOUCHED), "").unwrap();
    let mut heard = tokio::task::block_in_place(|| told(&news));
    heard.sort();
    heard.dedup();
    assert_eq!(heard, ["database", "notes"]);
    std::fs::remove_dir_all(&s.dir).unwrap();
}

/// What Studio's buttons ask for, left for an agent of the person's own.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_waits_for_an_agent_outside_studio() {
    use proton_engine::studio::{outside, tasks};
    let s = studio("tasks").await;
    let note = json!({ "id": 0, "screen": "home", "role": "member", "selector": "h1", "shows": "Hi", "text": "Larger", "at": null });
    let note = s.good("POST /api/ui/notes", note).await["id"].clone();
    let noted = |all: &Value| all[0]["state"].clone();
    let said = json!({ "task": "said", "text": "Add a color to Tag" });
    s.good("POST /api/tasks", said).await;
    let notes = json!({ "task": "notes", "ids": [note] });
    let id = s.good("POST /api/tasks", notes).await["id"].clone();
    // What cannot be asked for is not left either.
    let bad = json!({ "task": "fix_check", "id": "none" });
    assert_eq!(s.ask("POST /api/tasks", bad).await.0, 400);
    let all = s.good("GET /api/tasks", Value::Null).await;
    assert_eq!(all.as_array().unwrap().len(), 2, "{all}");
    assert_eq!(all[0]["said"], "Add a color to Tag");
    let is = s.good("GET /api/ui/notes", Value::Null).await;
    assert_eq!(noted(&is), "taken");

    // The pages hear what the agent does with them.
    let news = tokio::task::block_in_place(|| listen(&s));
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    while news.try_recv().is_ok() {}
    let (first, waiting) = tasks::take(&s.dir, None).unwrap();
    assert_eq!((first.unwrap().id, waiting), (1, 1));
    let heard = tokio::task::block_in_place(|| told(&news));
    assert!(heard.iter().any(|h| h == "tasks"), "{heard:?}");

    // So they do when an agent comes and goes.
    let there = || s.good("GET /api/outside", Value::Null);
    assert_eq!(there().await, json!([]));
    let here = outside::here(&s.dir, "claude-code");
    let heard = tokio::task::block_in_place(|| told(&news));
    assert!(heard.iter().any(|h| h == "outside"), "{heard:?}");
    assert_eq!(there().await, json!(["Claude Code"]));
    drop(here);
    assert_eq!(there().await, json!([]));

    // Taken back, its notes are open again; the other waits again.
    let line = format!("DELETE /api/tasks/{id}");
    s.good(&line, Value::Null).await;
    let is = s.good("GET /api/ui/notes", Value::Null).await;
    assert_eq!(noted(&is), "open");
    s.good("PUT /api/tasks/1", Value::Null).await;
    let all = s.good("GET /api/tasks", Value::Null).await;
    assert_eq!(all.as_array().unwrap().len(), 1, "{all}");
    assert_eq!(all[0]["state"], "open");
    std::fs::remove_dir_all(&s.dir).unwrap();
}
