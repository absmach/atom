//! The server as a program on this machine meets it: who may ask, which files
//! it touches, and a project's database from nothing to rows.

use proton_server::Server;
use serde_json::{json, Value};
use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;

struct Studio {
    addr: SocketAddr,
    token: String,
    dir: PathBuf,
}

/// Serve a small app in a folder of its own.
async fn studio(name: &str) -> Studio {
    let dir = std::env::temp_dir().join(format!("proton-server-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("schema")).unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    write("proton.toml", "runtime = \"atom\"\ndatabase = \"sqlite\"\n");
    write(
        "schema/app.cedarschema",
        "@tenant entity Shop { admin: Role };\nentity Tag in [Shop] { shop: Shop, owner: Human, name: String };",
    );
    write(
        "schema/app.cedar",
        "@id(\"read\") permit (principal, action == Action::\"read\", resource is Tag) when { resource.owner == principal };",
    );
    let server = Server::bind(dir.clone(), 0).await.unwrap();
    let studio = Studio {
        addr: server.addr(),
        token: server.token().to_string(),
        dir: server.dir().to_path_buf(),
    };
    tokio::spawn(server.run(std::future::pending()));
    studio
}

impl Studio {
    /// Send a request as it is written here, with nothing added to it.
    fn raw(&self, line: &str, headers: &[String], body: &str) -> (u16, Value) {
        let mut stream = TcpStream::connect(self.addr).unwrap();
        let mut text = format!("{line} HTTP/1.1\r\nconnection: close\r\n");
        for h in headers {
            text.push_str(&format!("{h}\r\n"));
        }
        text.push_str(&format!(
            "content-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        ));
        stream.write_all(text.as_bytes()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        let status = answer[9..12].parse().unwrap();
        let body = answer.split_once("\r\n\r\n").map_or("", |a| a.1);
        // Chunked, or not.
        let json = body.find(['{', '[', 'n']).map_or("", |i| &body[i..]);
        let mut each = serde_json::Deserializer::from_str(json).into_iter();
        (status, each.next().and_then(Result::ok).unwrap_or_default())
    }

    fn own(&self) -> [String; 2] {
        [
            format!("host: {}", self.addr),
            format!("authorization: Bearer {}", self.token),
        ]
    }

    async fn ask(&self, line: &str, body: Value) -> (u16, Value) {
        let body = match body.is_null() {
            true => String::new(),
            false => body.to_string(),
        };
        tokio::task::block_in_place(|| self.raw(line, &self.own(), &body))
    }

    async fn good(&self, line: &str, body: Value) -> Value {
        let (status, answer) = self.ask(line, body).await;
        assert_eq!(status, 200, "{line}: {answer}");
        answer
    }
}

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
    let edit =
        |before: &str| json!({ "at": "src/a.tsx:1:0", "before": before, "after": "<p>Two</p>\n" });
    let (status, answer) = s.ask("POST /api/ui/edit", edit("<p>Zero</p>\n")).await;
    assert_eq!(status, 409, "{answer}");
    let done = s.good("POST /api/ui/edit", edit("<p>One</p>\n")).await;
    assert_eq!(done["undoable"], 1);
    std::fs::write(s.dir.join("ui/src/a.tsx"), "<p>Mine</p>\n").unwrap();
    let (status, answer) = s.ask("POST /api/ui/edit/undo", Value::Null).await;
    assert_eq!(status, 409, "{answer}");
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
