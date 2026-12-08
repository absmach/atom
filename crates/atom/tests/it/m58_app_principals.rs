//! Atom's Neutron project on Atom's own database: the caller tables it
//! generates apply on top of Atom's migrations, and the `principals` registry
//! keeps them whole — a caller exists only once registered with its kind, and
//! deleting it there deletes it everywhere.

use atom::db::Database;
use atom_app::App;
use uuid::Uuid;

use crate::common::db::{query, query_scalar};

/// The project's tables, made fresh on the migrated test database.
async fn database_with_app_tables() -> Database {
    let db = crate::common::pool().await;
    let ddl = App::atom().expect("Atom's project compiles").ddl(db.kind());
    let script = format!(
        "DROP VIEW IF EXISTS entities;\nDROP VIEW IF EXISTS principal_info;\nDROP TABLE IF EXISTS \"human\";\nDROP TABLE IF EXISTS \"device\";\n{ddl}"
    );
    match &db {
        Database::Postgres(pool) => sqlx::raw_sql(&script).execute(pool).await.map(|_| ()),
        Database::Sqlite(lite) => sqlx::raw_sql(&script).execute(&lite.pool).await.map(|_| ()),
    }
    .expect("the generated tables apply on Atom's schema");
    db
}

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
    .bind("Ada")
    .execute(db)
    .await
    .map(|_| ())
}

#[tokio::test]
#[ignore]
async fn callers_live_in_their_own_tables_registered_in_principals() {
    let db = database_with_app_tables().await;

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
