//! How many statements each operation takes, in every shape of access: a
//! constant, however long the page is, and no list reads a whole table. The
//! figures of the load tool (`examples/load`) are for the same records.

use crate::common::app::World as Atom;
use axum::http::Method;
use proton_core::{
    contract::{AccessContext, Caller},
    list::Value as Id,
};
use serde_json::{json, Value};
use uuid::Uuid;

#[path = "../../examples/load/statements.rs"]
pub mod statements;
#[path = "../../examples/load/world.rs"]
mod world;

/// Each case of `world::asks` and its statements: the session, what the caller
/// may do, and the operation, its check and its audit row. A change here is a change of
/// what every request costs: say why.
const STATEMENTS: [(&str, usize); 32] = [
    ("owned: a page", 3),
    ("owned: a search", 3),
    ("owned: a page and actions", 4),
    ("shared: a page", 3),
    ("shared: a page and total", 4),
    ("nested: a page", 3),
    ("broad: a page", 3),
    ("broad: a page and total", 4),
    ("uneven: a small tenant", 4),
    ("owned: a summary", 3),
    ("broad: a summary", 3),
    ("one record", 3),
    ("GraphQL: owned, a page", 3),
    ("GraphQL: broad, and total", 4),
    ("GraphQL: one record", 3),
    ("decision: allowed", 3),
    ("decision: denied", 3),
    ("create", 3),
    ("update: apart", 5),
    ("update: broad", 5),
    ("contended: one record", 5),
    // An operation has three more: whether the caller may run it, the read it
    // makes, and its own event beside those of its writes.
    ("writes: apart", 6),
    ("operation: Rust", 9),
    ("operation: script", 9),
    ("operation: starts a job", 10),
    ("operation: exists", 5),
    ("operation: count", 5),
    ("writes: one record", 6),
    ("Rust: one record", 9),
    // To hold a record is one statement.
    ("Rust: hold, apart", 7),
    ("Rust: hold, one record", 7),
    ("script: one record", 9),
];

#[tokio::test]
#[ignore]
async fn every_operation_takes_a_known_number_of_statements() {
    statements::watch();
    let (models, rules) = (world::MODELS, world::RULES);
    let db = crate::common::pool_for("Note", models, rules, world::SETTINGS, world::FILES).await;
    let mut atom = Atom::start_with(db.clone(), |config| config.events = Default::default()).await;
    atom.state = atom.state.with_operations(world::operations().await);
    let (member, member_token) = atom.person("member").await;
    let (admin, admin_token) = atom.person("admin").await;
    let world = world::fill(&db, member, admin, 2000).await;

    // The fewest of several: a new connection asks PostgreSQL about its types.
    let ask = async |ask: &world::Ask, body: Value| {
        let token = if ask.admin {
            &admin_token
        } else {
            &member_token
        };
        let (mut fewest, mut answer) = (usize::MAX, Value::Null);
        for _ in 0..12 {
            let count = statements::Count::start();
            let (status, said) =
                (atom.send(Method::POST, ask.path, token, Some(body.clone()))).await;
            fewest = fewest.min(count.end());
            assert_eq!(status.as_u16(), ask.status, "{}: {said}", ask.name);
            answer = said;
        }
        (fewest, answer)
    };
    let mut counts = Vec::new();
    for case in world::asks() {
        let (took, answer) = ask(&case, (case.body)(&world, 1)).await;
        counts.push((case.name, took));
        if case.path != "/app/list" {
            continue;
        }
        let rows = answer["items"].as_array().expect("items").len();
        assert!(rows >= 10, "{}: {rows} rows show little", case.name);
        for limit in [1, 100] {
            let mut body = (case.body)(&world, 1);
            body["limit"] = json!(limit);
            assert_eq!(ask(&case, body).await.0, took, "{}: {limit}", case.name);
        }
    }
    assert_eq!(counts, STATEMENTS);

    // What each list reads. The tables are small, so PostgreSQL is told that
    // reading all of one is dear: it still does where no index helps.
    let app = atom_app::atom_project().expect("the app");
    for case in world::asks().iter().filter(|c| c.path == "/app/list") {
        let mut body = (case.body)(&world, 1);
        let tenant: Uuid = body["tenant_id"].as_str().unwrap().parse().unwrap();
        for field in ["tenant_id", "total", "actions"] {
            body.as_object_mut().unwrap().remove(field);
        }
        let list: atom_app::ListQuery = serde_json::from_value(body).expect("a list");
        let who = if case.admin { admin } else { member };
        let ctx = AccessContext {
            caller: Caller {
                kind: "human".into(),
                id: Id::Text(who.to_string()),
            },
            tenant: Some(Id::Text(tenant.to_string())),
            member: true,
            roles: [if case.admin { "admin" } else { "member" }.to_string()].into(),
            scopes: None,
            scoped_records: Vec::new(),
            now: 1_800_000_000,
            clock: Default::default(),
            platform_roles: Default::default(),
            context: Default::default(),
        };
        let plan = app.list_plan(&list, &ctx, db.kind()).expect("a plan");
        let steps: Vec<String> = match &db {
            atom::db::Database::Postgres(pool) => {
                let mut conn = pool.acquire().await.unwrap();
                sqlx::raw_sql("SET enable_seqscan = off")
                    .execute(&mut *conn)
                    .await
                    .unwrap();
                let explain = format!("EXPLAIN (GENERIC_PLAN) {}", plan.sql);
                let rows = sqlx::raw_sql(&explain).fetch_all(&mut *conn).await.unwrap();
                sqlx::raw_sql("RESET enable_seqscan")
                    .execute(&mut *conn)
                    .await
                    .unwrap();
                rows.iter().map(|r| sqlx::Row::get(r, 0)).collect()
            }
            atom::db::Database::Sqlite(lite) => {
                let explain = format!("EXPLAIN QUERY PLAN {}", plan.sql);
                let rows = sqlx::raw_sql(&explain).fetch_all(&lite.pool).await.unwrap();
                rows.iter().map(|r| sqlx::Row::get(r, 3)).collect()
            }
        };
        let whole = format!("Seq Scan on {} ", list.model.to_lowercase());
        let scan = |step: &&String| step.contains(&whole) || step.trim() == "SCAN t";
        assert!(
            !steps.iter().any(|step| scan(&step)),
            "{}:\n{}\n{}",
            case.name,
            plan.sql,
            steps.join("\n")
        );
    }
}
