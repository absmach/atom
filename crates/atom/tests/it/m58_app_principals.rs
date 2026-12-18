//! Atom's Proton project on Atom's database: the caller tables it generates
//! come first, Atom's own migrations reference them, and the `principals`
//! registry keeps them whole — a caller exists only once registered with its kind, and
//! deleting it there deletes it everywhere.

use atom::db::Database;
use uuid::Uuid;

use crate::common::db::{query, query_scalar};

async fn register(db: &Database, id: Uuid, kind: &str) {
    query(
        "INSERT INTO principals (id, kind) VALUES ($1, $2)",
        "INSERT INTO principals (id, kind) VALUES ($1, $2)",
    )
    .bind(id)
    .bind(kind)
    .execute(db)
    .await
    .expect("register a principal");
}

async fn insert_user(db: &Database, id: Uuid) -> Result<(), sqlx::Error> {
    query(
        r#"INSERT INTO "human" (id, name) VALUES ($1, $2)"#,
        r#"INSERT INTO "human" (id, name) VALUES ($1, $2)"#,
    )
    .bind(id)
    .bind(format!("Ada {id}"))
    .execute(db)
    .await
    .map(|_| ())
}

#[tokio::test]
#[ignore]
async fn callers_live_in_their_own_tables_registered_in_principals() {
    let db = crate::common::pool().await;

    let ada = Uuid::new_v4();
    register(&db, ada, "human").await;
    insert_user(&db, ada).await.expect("a registered user");

    assert!(
        insert_user(&db, Uuid::new_v4()).await.is_err(),
        "a caller must be registered first"
    );
    let sensor = Uuid::new_v4();
    register(&db, sensor, "device").await;
    assert!(
        insert_user(&db, sensor).await.is_err(),
        "an id registered as a device cannot be a person"
    );

    let seen: String = query_scalar(
        "SELECT kind || ':' || status FROM principal_info WHERE id = $1",
        "SELECT kind || ':' || status FROM principal_info WHERE id = $1",
    )
    .bind(ada)
    .fetch_one(&db)
    .await
    .expect("the user is among Atom's callers");
    assert_eq!(seen, "human:active");

    query(
        "DELETE FROM principals WHERE id = $1",
        "DELETE FROM principals WHERE id = $1",
    )
    .bind(ada)
    .execute(&db)
    .await
    .expect("delete the principal");
    let left: i64 = query_scalar(
        r#"SELECT COUNT(*) FROM "human" WHERE id = $1"#,
        r#"SELECT COUNT(*) FROM "human" WHERE id = $1"#,
    )
    .bind(ada)
    .fetch_one(&db)
    .await
    .expect("count users");
    assert_eq!(left, 0, "deleting the principal deletes the user");
}

/// Reading `entities` `FOR UPDATE` locks nothing, so what must hold a caller
/// still locks its registry row: a write of the caller then waits.
#[tokio::test]
#[ignore]
async fn a_locked_caller_is_not_written() {
    let db = crate::common::pool().await;
    let Database::Postgres(pool) = &db else {
        return; // SQLite has one writer at a time.
    };
    let ada = Uuid::new_v4();
    register(&db, ada, "human").await;
    insert_user(&db, ada).await.expect("a registered user");

    let mut held = pool.begin().await.unwrap();
    sqlx::query(atom_app::LOCK_CALLERS)
        .bind([ada].as_slice())
        .execute(&mut *held)
        .await
        .unwrap();

    let mut other = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL lock_timeout = '200ms'")
        .execute(&mut *other)
        .await
        .unwrap();
    let refused = sqlx::query("UPDATE entities SET status = 'inactive' WHERE id = $1")
        .bind(ada)
        .execute(&mut *other)
        .await
        .expect_err("the caller is locked");
    let code = refused.as_database_error().and_then(|e| e.code());
    assert_eq!(code.as_deref(), Some("55P03"), "{refused}");
    other.rollback().await.unwrap();

    held.rollback().await.unwrap();
    sqlx::query("UPDATE entities SET status = 'inactive' WHERE id = $1")
        .bind(ada)
        .execute(pool)
        .await
        .expect("the caller is free again");
}
