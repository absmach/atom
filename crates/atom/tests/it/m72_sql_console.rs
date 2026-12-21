//! The SQL console: who may use it, what it runs, and what it records, on
//! PostgreSQL and SQLite.

use crate::common;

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
