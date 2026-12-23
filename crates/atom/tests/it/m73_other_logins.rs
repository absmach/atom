//! A database login that is not Atom's, such as a reporting tool's, reads what
//! the caller it names may read through Atom: `proton rls`, on Atom's own
//! tables and an app of these tests' own. On PostgreSQL only.

use atom::db::Database;
use axum::http::{Method, StatusCode};
use serde_json::json;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::common::app::World;

const MODELS: &str = r#"
entity Board in [Tenant] { tenant: Tenant, title: String, secret?: String };
entity Pin in [Tenant] { tenant: Tenant, title: String };
"#;

/// Whoever is in the tenant reads its boards, and only its admins the secret.
const RULES: &str = r#"
permit (principal, action == Action::"read", resource is Board);
permit (principal, action == Action::"read.secret", resource is Board)
when { principal in resource.tenant.admin };
permit (principal, action == Action::"read", resource is Pin)
when { principal in resource.tenant.member };
"#;

const LOGIN: &str = "m73_reporting";

/// Runs `sql` as the login, naming `who` in `tenant`; `before` first.
async fn ask(
    pool: &PgPool,
    who: Option<Uuid>,
    tenant: Option<Uuid>,
    before: &str,
    sql: &str,
) -> Result<Vec<(String, Option<String>)>, String> {
    let mut tx = pool.begin().await.expect("begin");
    sqlx::raw_sql(&format!("SET LOCAL ROLE {LOGIN}; {before}"))
        .execute(&mut *tx)
        .await
        .expect("become the login");
    sqlx::query("SELECT set_config('atom.caller', $1, true), set_config('atom.tenant', $2, true)")
        .bind(who.map(|w| w.to_string()).unwrap_or_default())
        .bind(tenant.map(|t| t.to_string()).unwrap_or_default())
        .execute(&mut *tx)
        .await
        .expect("name the caller");
    match sqlx::query(sql).fetch_all(&mut *tx).await {
        Ok(rows) => Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect()),
        Err(e) => Err(e
            .as_database_error()
            .and_then(|e| e.code())
            .map_or(e.to_string(), |c| c.into_owned())),
    }
}

const BOARDS: &str = "SELECT title, secret FROM atom_rls.board ORDER BY title";
const PINS: &str = "SELECT title, NULL::text FROM pin ORDER BY title";
const DENIED: &str = "42501";

/// The records of `model` Atom lists to `token`, as [`ask`] gives them.
async fn listed(
    w: &World,
    token: &str,
    tenant: Uuid,
    model: &str,
) -> Vec<(String, Option<String>)> {
    let body = json!({ "model": model, "tenant_id": tenant, "sort": { "field": "title" } });
    let (status, body) = (w.send(Method::POST, "/app/list", token, Some(body))).await;
    if status != StatusCode::OK {
        return Vec::new();
    }
    let text = |v: &serde_json::Value| v.as_str().map(str::to_string);
    (body["items"].as_array().expect("items").iter())
        .map(|i| (text(&i["title"]).expect("title"), text(&i["secret"])))
        .collect()
}

#[tokio::test]
#[ignore]
async fn another_login_reads_what_the_caller_it_names_may_read() {
    let db = crate::common::pool_with("Board", MODELS, RULES).await;
    let Database::Postgres(pool) = &db else {
        return;
    };
    let w = World::start(db.clone()).await;
    let (acme, other) = (w.tenant("acme").await, w.tenant("other").await);
    let (ada, ada_token) = w.person("ada").await;
    let (ben, ben_token) = w.person("ben").await;
    let (eve, eve_token) = w.person("eve").await;
    w.join(acme, ada, "admin").await;
    w.join(acme, ben, "member").await;
    w.join(other, eve, "admin").await;
    for (tenant, title) in [(acme, "one"), (acme, "two"), (other, "three")] {
        for sql in [
            "INSERT INTO board (tenant_id, title, secret) VALUES ($1, $2, 'hush')",
            "INSERT INTO pin (tenant_id, title) VALUES ($1, $2)",
        ] {
            let row = sqlx::query(sql).bind(tenant).bind(title);
            row.execute(pool).await.expect("record");
        }
    }

    let app = atom_app::atom_project().expect("the app");
    let run = |sql: String| async move { sqlx::raw_sql(&sql).execute(pool).await };
    run(format!(
        "DO $$ BEGIN CREATE ROLE {LOGIN}; EXCEPTION WHEN duplicate_object THEN NULL; END $$;
         DO $$ BEGIN CREATE ROLE {LOGIN}_other; EXCEPTION WHEN duplicate_object THEN NULL; END $$;"
    ))
    .await
    .expect("logins");
    let script = proton_core::rls::atom::script(app.schema(), LOGIN);
    run(script.clone()).await.expect("the script");
    run(script).await.expect("the script again");

    // As Atom answers, for an admin, a member and a stranger in each tenant.
    for (who, token) in [(ada, &ada_token), (ben, &ben_token), (eve, &eve_token)] {
        for tenant in [acme, other] {
            for (model, sql) in [("Board", BOARDS), ("Pin", PINS)] {
                assert_eq!(
                    ask(pool, Some(who), Some(tenant), "", sql).await,
                    Ok(listed(&w, token, tenant, model).await),
                    "{model}"
                );
            }
        }
    }
    let row = |title: &str, secret: Option<&str>| (title.to_string(), secret.map(str::to_string));
    let ada_sees = Ok(vec![row("one", Some("hush")), row("two", Some("hush"))]);
    let ben_sees = Ok(vec![row("one", None), row("two", None)]);
    assert_eq!(ask(pool, Some(ada), Some(acme), "", BOARDS).await, ada_sees);
    assert_eq!(ask(pool, Some(ben), Some(acme), "", BOARDS).await, ben_sees);

    // Nobody named, no tenant, or somebody who is not there: nothing.
    let nothing = Ok(Vec::new());
    for (who, tenant) in [
        (None, Some(acme)),
        (Some(ada), None),
        (Some(eve), Some(acme)),
        (Some(Uuid::new_v4()), Some(acme)),
    ] {
        assert_eq!(ask(pool, who, tenant, "", BOARDS).await, nothing);
        assert_eq!(ask(pool, who, tenant, "", PINS).await, nothing);
    }

    // A table of the login's own does not stand in for Atom's.
    let planted = format!(
        "CREATE TEMP TABLE tenant_memberships AS SELECT '{acme}'::uuid AS tenant_id, '{eve}'::uuid AS principal_id, ARRAY['admin'] AS roles, 'active' AS status;"
    );
    assert_eq!(
        ask(pool, Some(eve), Some(acme), &planted, BOARDS).await,
        nothing
    );

    // Neither the table with the secret, nor Atom's own, nor any write.
    for sql in [
        "SELECT title, secret FROM board",
        "SELECT id::text, NULL::text FROM credentials",
        "SELECT storage_key, NULL::text FROM file_objects",
        "UPDATE pin SET title = 'x' RETURNING title, NULL::text",
        "DELETE FROM pin RETURNING title, NULL::text",
    ] {
        let answer = ask(pool, Some(ada), Some(acme), "", sql).await;
        assert_eq!(answer, Err(DENIED.into()), "{sql}");
    }
    // Nor does a login the script does not name get in by its functions.
    let other_login = format!("SET LOCAL ROLE NONE; SET LOCAL ROLE {LOGIN}_other;");
    let rows = "SELECT title, secret FROM atom_rls.board_rows()";
    let answer = ask(pool, Some(ada), Some(acme), &other_login, rows).await;
    assert_eq!(answer, Err(DENIED.into()));

    // Whom Atom refuses, it refuses here.
    let set = |table: &str, status: &str, id: Uuid| {
        run(format!(
            "UPDATE {table} SET status = '{status}' WHERE id = '{id}'"
        ))
    };
    set("human", "suspended", ben).await.expect("suspend");
    assert_eq!(ask(pool, Some(ben), Some(acme), "", BOARDS).await, nothing);
    set("tenants", "inactive", acme).await.expect("deactivate");
    assert_eq!(ask(pool, Some(ada), Some(acme), "", BOARDS).await, nothing);
    set("tenants", "active", acme).await.expect("activate");
    assert_eq!(ask(pool, Some(ada), Some(acme), "", BOARDS).await, ada_sees);

    // A migration that changes the columns is not held up.
    run("BEGIN; ALTER TABLE board DROP COLUMN secret; ALTER TABLE pin ALTER COLUMN title TYPE varchar(90); ROLLBACK;".into())
        .await
        .expect("migrate");

    // On a connection of its own: a refused script leaves its transaction open.
    let refused = |login: String| async move {
        let mut conn = pool.acquire().await.expect("a connection");
        let script = proton_core::rls::atom::script(app.schema(), &login);
        let answer = sqlx::raw_sql(&script).execute(&mut *conn).await;
        conn.close().await.expect("close it");
        answer.err().map(|e| e.to_string()).unwrap_or_default()
    };

    // Rights it has from elsewhere would show it the secret, or Atom's own.
    let group = format!("{LOGIN}_other");
    for (right, to, on) in [
        ("SELECT", &group, "board"),
        ("SELECT (secret)", &group, "board"),
        ("SELECT", &group, "credentials"),
        ("SELECT", &group, "principal_info"),
        ("TRUNCATE", &group, "pin"),
        ("SELECT", &"PUBLIC".to_string(), "board"),
        ("SELECT", &LOGIN.to_string(), "credentials"),
    ] {
        for how in ["INHERIT TRUE", "INHERIT FALSE"] {
            run(format!(
                "GRANT {group} TO {LOGIN} WITH {how}; GRANT {right} ON {on} TO {to};"
            ))
            .await
            .expect("grant");
            let said = refused(LOGIN.into()).await;
            assert!(
                said.contains(&format!("other rights to: {on}")),
                "{right} on {on} to {to}, {how}: {said}"
            );
            run(format!("REVOKE {right} ON {on} FROM {to};"))
                .await
                .expect("revoke");
        }
    }
    // What it may read anyway is no matter, and a refusal changed nothing.
    assert_eq!(ask(pool, Some(ada), Some(acme), "", BOARDS).await, ada_sees);
    run(format!("GRANT SELECT ON pin TO {group};"))
        .await
        .expect("grant");
    assert_eq!(refused(LOGIN.into()).await, "");

    // The tables' owner would pass all of it.
    let owner: String = sqlx::query_scalar("SELECT current_user::text")
        .fetch_one(pool)
        .await
        .expect("user");
    let said = refused(owner).await;
    assert!(said.contains("passes row-level security"), "{said}");

    run(format!(
        "DROP SCHEMA atom_rls CASCADE; DROP OWNED BY {LOGIN}; DROP OWNED BY {LOGIN}_other; DROP ROLE {LOGIN}; DROP ROLE {LOGIN}_other;"
    ))
    .await
    .expect("undo");
    assert_eq!(listed(&w, &ada_token, acme, "Board").await.len(), 2);
}
