//! The SQL console: who may use it, what it runs, and what it records, on
//! PostgreSQL and SQLite.

use crate::common::{self, app::World};

use atom::{
    auth::AuthContext,
    config::Config,
    database,
    db::Database,
    error::AppError,
    keys::{ActiveKeys, LoadedKey},
    state::AppState,
};
use serde_json::{json, Value};
use uuid::Uuid;

fn state(pool: Database, on: bool) -> AppState {
    let primary = LoadedKey {
        kid: "test".into(),
        public_key_pem: String::new(),
        private_key_pem: String::new(),
        x_b64: String::new(),
        y_b64: String::new(),
    };
    let mut config = Config::for_tests();
    config.sql_console_enabled = on;
    let keys = ActiveKeys {
        primary,
        standby: None,
    };
    AppState::new(pool, config, keys, None)
}

fn admin() -> AuthContext {
    AuthContext {
        entity_id: common::admin_id(),
        ..Default::default()
    }
}

async fn ask(state: &AppState, auth: &AuthContext, q: Value) -> Result<Value, AppError> {
    let q = serde_json::from_value(q).expect("a query");
    let answer = database::query(state, auth, q).await?;
    Ok(serde_json::to_value(answer).expect("an answer"))
}

#[tokio::test]
#[ignore]
async fn only_who_runs_the_platform_uses_the_console_and_only_where_it_is_on() {
    let db = common::pool().await;
    let (on, off) = (state(db.clone(), true), state(db.clone(), false));
    let q = || json!({"sql": "SELECT 1"});
    assert!(ask(&on, &admin(), q()).await.is_ok());
    let e = ask(&off, &admin(), q()).await;
    assert!(matches!(e, Err(AppError::NotFound(_))), "{e:?}");

    let scoped = AuthContext {
        scoped: true,
        credential_id: Some(Uuid::new_v4()),
        ..admin()
    };
    let stranger = AuthContext {
        entity_id: Uuid::new_v4(),
        ..Default::default()
    };
    for who in [scoped, stranger] {
        assert!(ask(&on, &who, q()).await.is_err());
        assert!(database::tables(&on, &who).await.is_err());
    }
}

#[tokio::test]
#[ignore]
async fn the_console_shows_tables_reads_pages_and_writes_when_told() {
    let db = common::pool().await;
    let (state, admin) = (state(db.clone(), true), admin());
    let mark = Uuid::new_v4();

    let tables = database::tables(&state, &admin).await.expect("tables");
    let tables = serde_json::to_value(tables).expect("json");
    let items = tables["items"].as_array().expect("items");
    let table = |name: &str| {
        let found = items.iter().find(|t| t["name"] == name);
        found.unwrap_or_else(|| panic!("no {name}")).clone()
    };
    let members = table("tenant_memberships");
    let columns = members["columns"].as_array().expect("columns");
    let tenant = columns.iter().find(|c| c["name"] == "tenant_id");
    assert_eq!(tenant.expect("tenant_id")["references"], "tenants");
    assert_eq!(members["app"], true);
    assert_eq!(table("audit_logs")["app"], false);
    assert!(table("tenants")["rows"].as_i64().is_some());
    let indexes = members["indexes"].as_array().expect("indexes");
    assert!(!indexes.is_empty());

    // Two tenants, once it is told that it may.
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    let id = |id: Uuid| match db.kind().as_str() {
        "sqlite" => format!("x'{}'", id.simple()),
        _ => format!("'{id}'"),
    };
    let insert = format!(
        "INSERT INTO tenants (id, name) VALUES ({}, 'a {mark}'), ({}, 'b {mark}')",
        id(a),
        id(b)
    );
    let asked = ask(&state, &admin, json!({"sql": insert})).await;
    assert_eq!(asked.expect("asks first"), json!({"writes": true}));
    let read = format!("SELECT id, name FROM tenants WHERE name LIKE '%{mark}' ORDER BY name;");
    let none = ask(&state, &admin, json!({"sql": read}))
        .await
        .expect("none");
    assert_eq!(none["rows"], json!([]));
    assert_eq!(none["columns"], json!(["id", "name"]));
    let done = ask(&state, &admin, json!({"sql": insert, "write": true})).await;
    assert_eq!(done.expect("written")["changed"], 2);

    // A page at a time, with what the records are called.
    let names = json!([{"column": "id", "table": "tenants", "label": "name"}]);
    let first = json!({"sql": read, "limit": 1, "names": names});
    let first = ask(&state, &admin, first).await.expect("a page");
    assert_eq!(first["rows"], json!([[a, format!("a {mark}")]]));
    assert_eq!(first["more"], true);
    assert_eq!(
        first["names"]["id"][a.to_string()],
        json!({"table": "tenants", "label": format!("a {mark}")})
    );
    let second = json!({"sql": read, "limit": 1, "offset": 1});
    let second = ask(&state, &admin, second).await.expect("the next page");
    assert_eq!(second["rows"][0][0], json!(b));
    assert_eq!(second["more"], false);

    // Nothing gets past the read, and a failed write leaves nothing.
    let delete = format!("DELETE FROM tenants WHERE name LIKE '%{mark}'");
    for sql in [
        format!("SELECT 1; {delete}"),
        format!("COMMIT; {delete}"),
        format!("WITH gone AS (SELECT 1) {delete} RETURNING id"),
    ] {
        let r = ask(&state, &admin, json!({"sql": sql})).await;
        assert_eq!(r.expect(&sql), json!({"writes": true}), "{sql}");
    }
    let half = json!({"sql": format!("{delete}; SELECT nope"), "write": true});
    let e = ask(&state, &admin, half).await;
    assert!(
        matches!(&e, Err(AppError::BadRequest(m)) if m.contains("nope")),
        "{e:?}"
    );
    if db.kind().as_str() != "sqlite" {
        // A COMMIT hidden from who reads the batch by its words.
        for hidden in [
            "CREATE FUNCTION begin() RETURNS int LANGUAGE sql AS 'SELECT 1'",
            "CREATE FUNCTION f() RETURNS int BEGIN ATOMIC SELECT 1 AS case; END",
        ] {
            let sql = format!("{hidden}; {delete}; COMMIT; SELECT nope");
            let e = ask(&state, &admin, json!({"sql": sql, "write": true})).await;
            assert!(
                matches!(&e, Err(AppError::BadRequest(m)) if m.contains("COMMIT")),
                "{e:?}"
            );
        }
        let odd = ask(&state, &admin, json!({"sql": "SELECT 1 €", "write": true})).await;
        assert_eq!(odd.expect("a name past ASCII")["columns"], json!(["€"]));
        let sql = "SAVEPOINT a; SELECT 1; ROLLBACK TO a; SELECT 2 AS two; -- last";
        let many = ask(&state, &admin, json!({"sql": sql, "write": true})).await;
        let many = many.expect("a batch");
        assert_eq!(
            (&many["columns"], &many["rows"]),
            (&json!(["two"]), &json!([["2"]]))
        );
    }
    let left = ask(&state, &admin, json!({"sql": read}))
        .await
        .expect("both");
    assert_eq!(left["rows"].as_array().map(Vec::len), Some(2));
    let gone = ask(&state, &admin, json!({"sql": delete, "write": true})).await;
    assert_eq!(gone.expect("deleted")["changed"], 2);

    // Each statement is on record, the refused ones too.
    let trail = format!(
        "SELECT outcome FROM audit_logs WHERE event = 'database.query' AND CAST(details AS TEXT) LIKE '%{}%{mark}%'",
        "INSERT INTO tenants"
    );
    let trail = ask(&state, &admin, json!({"sql": trail}))
        .await
        .expect("audit");
    assert!(
        !trail["rows"].as_array().expect("rows").is_empty(),
        "{trail}"
    );
}

/// SQL run as someone sees, of every model of the app, the records and fields
/// the app API lists for them.
#[tokio::test]
#[ignore]
async fn as_someone_else_sql_sees_what_the_app_lists_for_them() {
    let db = common::pool().await;
    let world = World::start_with(db.clone(), |c| c.sql_console_enabled = true).await;
    let (state, admin) = (&world.state, admin());
    let (home, away) = (world.tenant("home").await, world.tenant("away").await);
    let (ada, _) = world.person("ada").await;
    let (bo, _) = world.person("bo").await;
    world.join(home, ada, "admin").await;
    world.join(home, bo, "member").await;
    let lamp = world.device(home, "lamp").await;
    let far = world.device(away, "far").await;

    let app = atom_app::atom_project().expect("Atom's app");
    let mut seen = 0;
    for (caller, tenant) in [
        (ada, Some(home)),
        (bo, Some(home)),
        (bo, Some(away)),
        (bo, None),
        (lamp, Some(home)),
        (common::admin_id(), Some(away)),
    ] {
        for model in app.models() {
            let q = atom_app::ListQuery {
                model: model.name.clone(),
                limit: Some(100),
                ..Default::default()
            };
            let mut listed: Vec<_> = match app.list(&db, caller, tenant, &q).await {
                Ok(rows) => rows.iter().map(|r| r["id"].clone()).collect(),
                // Refused as a whole: there is nothing to see.
                Err(atom_app::ListError::Outsider) => vec![],
                Err(e) => panic!("{}: {e}", model.name),
            };
            let table = &app.schema().models[&model.name].table;
            let sql = format!("SELECT * FROM \"{table}\" ORDER BY id LIMIT 100");
            let who = json!({"caller": caller, "tenant": tenant});
            let page = ask(state, &admin, json!({"sql": sql, "as": who})).await;
            let page = page.unwrap_or_else(|e| panic!("{}: {e:?}", model.name));
            let columns = page["columns"].as_array().expect("columns");
            let id = columns.iter().position(|c| c == "id").expect("id");
            let rows = page["rows"].as_array().expect("rows");
            let mut ran: Vec<_> = rows.iter().map(|r| r[id].clone()).collect();
            for ids in [&mut listed, &mut ran] {
                ids.sort_by_key(Value::to_string);
            }
            assert_eq!(ran, listed, "{caller} in {tenant:?}: {}", model.name);
            // Asked about one record, read among them or not, the rules say
            // the same, and of changing it what Atom's own explanation says.
            let sql = format!("SELECT id FROM \"{table}\" ORDER BY id DESC LIMIT 3");
            let some = ask(state, &admin, json!({"sql": sql})).await.expect("ids");
            for row in some["rows"].as_array().expect("rows") {
                let id = &row[0];
                let about =
                    json!({"caller": caller, "tenant": tenant, "model": model.name, "id": id});
                let about = serde_json::from_value(about).expect("a question");
                let access = atom::database::access(state, &admin, about).await;
                let access = access.unwrap_or_else(|e| panic!("{}: {e:?}", model.name));
                assert!(access.found);
                let read = &access.actions[0];
                assert_eq!(
                    read.allowed,
                    listed.contains(id),
                    "{caller}: {} {id}",
                    model.name
                );
                let id = id.as_str().and_then(|i| i.parse().ok()).expect("an id");
                let own = app.explain(
                    &db,
                    caller,
                    tenant,
                    &model.name,
                    id,
                    "update",
                    Default::default(),
                );
                let own = own.await.expect("an explanation");
                assert_eq!(
                    json!(access.actions[1].allowed),
                    own["allowed"],
                    "{}",
                    model.name
                );
                assert_eq!(
                    access.actions[1].steps.len(),
                    own["steps"].as_array().map_or(0, Vec::len)
                );
            }
            seen += ran.len();
        }
    }
    assert!(seen > 0);

    // A join sees each table so, and the names of records come so too.
    let who = json!({"caller": bo, "tenant": home});
    let sql = "SELECT t.id, d.id AS device FROM tenants t LEFT JOIN device d ON d.tenant_id = t.id";
    let names = json!([{"column": "id", "table": "tenants", "label": "name"}]);
    let page = ask(
        state,
        &admin,
        json!({"sql": sql, "names": names, "as": who}),
    );
    let page = page.await.expect("a join");
    let rows = page["rows"].as_array().expect("rows");
    assert!(rows.iter().all(|r| r[1] != json!(far)), "{page}");
    assert!(page.get("unruled").is_none(), "{page}");

    // Atom's own tables have no rule, and nothing goes around or writes.
    let run = |sql: &str, write: bool| {
        let q = json!({"sql": sql, "write": write, "as": who});
        ask(state, &admin, q)
    };
    let own = run("SELECT count(*) FROM credentials", false).await;
    let own = own.expect("empty");
    assert_eq!(
        (&own["rows"], &own["unruled"]),
        (&json!([["0"]]), &json!(["credentials"]))
    );
    let schema = match db.kind().as_str() {
        "sqlite" => "main",
        _ => "public",
    };
    let around = run(&format!("SELECT * FROM {schema}.device"), false).await;
    assert!(matches!(around, Err(AppError::BadRequest(_))), "{around:?}");
    if schema == "public" {
        // PostgreSQL says what a statement reads, however it is written.
        for past in [
            "SELECT id FROM public /* /* */ */ . device",
            "SELECT id FROM U&\"pub\\006Cic\".device",
            "EXPLAIN SELECT id FROM U&\"pub\\006Cic\".device",
            "SELECT query_to_xml('SELECT id FROM public.device', true, true, '')",
        ] {
            let r = run(past, false).await;
            assert!(
                matches!(&r, Err(AppError::BadRequest(m)) if m.contains("their rules")),
                "{past}: {r:?}"
            );
        }
        let sql = "SELECT a.id, b.id, ROW(1, 2) FROM device a JOIN device b USING (id); -- all";
        assert!(run(sql, false).await.is_ok());
    }
    for (sql, write) in [
        ("DELETE FROM device", false),
        ("DELETE FROM device", true),
        ("DROP TABLE device", false),
    ] {
        let r = run(sql, write).await;
        assert!(
            matches!(&r, Err(AppError::BadRequest(m)) if m.contains("only reads")),
            "{r:?}"
        );
    }
    let nobody = json!({"sql": "SELECT 1", "as": {"caller": Uuid::new_v4(), "tenant": null}});
    let nobody = ask(state, &admin, nobody).await;
    assert!(matches!(nobody, Err(AppError::BadRequest(_))), "{nobody:?}");

    let trail = format!(
        "SELECT count(*) FROM audit_logs WHERE event = 'database.query' AND CAST(details AS TEXT) LIKE '%\"caller\"%{bo}%'"
    );
    let trail = ask(state, &admin, json!({"sql": trail})).await;
    assert_ne!(trail.expect("audit")["rows"], json!([["0"]]));
}

#[tokio::test]
#[ignore]
async fn a_statement_that_takes_too_long_is_stopped() {
    let db = common::pool().await;
    let state = state(db.clone(), true);
    let sql = match db.kind().as_str() {
        "sqlite" => {
            "WITH RECURSIVE n (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT max(i) FROM n"
        }
        _ => "SELECT pg_sleep(60)",
    };
    let e = ask(&state, &admin(), json!({"sql": sql})).await;
    assert!(
        matches!(&e, Err(AppError::BadRequest(m)) if m.starts_with("stopped after")),
        "{e:?}"
    );
}
