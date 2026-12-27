//! A client that goes away in the middle of a request leaves nothing behind
//! for the next one on the same connection.

use crate::common;

use atom::{config::Config, db::DbTransaction};
use std::time::Duration;
use tokio::time::timeout;

/// How long a request waits for its transaction before its client is gone, in
/// steps of 20 µs: some of these end between `BEGIN` and the answer to it.
const STEPS: u64 = 100;

#[tokio::test]
#[ignore]
async fn a_transaction_nobody_waits_for_is_not_left_open() {
    let db = common::pool().await;
    let db = (db
        .with_max_connections(1, &Config::for_tests().db_pool)
        .await)
        .unwrap();
    for kind in 0..3 {
        for wait in (0..STEPS).map(|n| Duration::from_micros(20 * n)) {
            let begin = async {
                match kind {
                    0 => db.begin().await,
                    1 => db.read_snapshot().await,
                    _ => db.write_snapshot().await,
                }
            };
            drop(timeout(wait, begin).await);

            // The connection is the same one: there is no other. Outside a
            // transaction each statement has a time of its own.
            let mut conn = db.acquire().await.unwrap();
            assert!(
                !in_transaction(&mut conn).await,
                "kind {kind} after {wait:?}"
            );
        }
    }
    let mut tx = db.begin().await.expect("the pool still works");
    if let DbTransaction::Postgres(tx) = &mut tx {
        sqlx::query("SELECT 1").execute(&mut **tx).await.unwrap();
    }
    tx.rollback().await.unwrap();
}

/// PostgreSQL does not see that nobody waits for a read any more. It stops the
/// read in time, and gives its connection to the next one.
#[tokio::test]
#[ignore]
async fn a_read_nobody_waits_for_is_stopped() {
    if atom::db::testing::is_sqlite() {
        return;
    }
    let cfg = atom::config::DbPoolConfig {
        max_connections: 1,
        read_timeout_secs: 1,
        ..Config::for_tests().db_pool
    };
    let url = atom::db::testing::database_url();
    let db = atom::db::Database::connect(&url, &cfg).await.unwrap();
    let slow = async {
        let mut tx = db.read_snapshot().await.unwrap();
        run(&mut tx, "SELECT pg_sleep(60)").await
    };
    assert!(timeout(Duration::from_millis(200), slow).await.is_err());

    // One who does wait is told to come back.
    let next = async {
        let mut tx = db.read_snapshot().await.unwrap();
        run(&mut tx, "SELECT pg_sleep(60)").await.unwrap_err()
    };
    let e = (timeout(Duration::from_secs(20), next).await).expect("the connection is free again");
    let said = atom::error::classify_database_error(&e);
    assert_eq!(said, atom::error::DatabaseErrorKind::Busy, "{e}");

    // Only reads have the limit, and a shorter one of the server's stays.
    let limit = "SELECT 1 / (current_setting('statement_timeout') = '0')::int";
    let mut tx = db.begin().await.unwrap();
    run(&mut tx, limit).await.unwrap();
    tx.rollback().await.unwrap();
    let mut conn = db.acquire().await.unwrap();
    if let atom::db::DbConn::Postgres(c) = &mut conn {
        let own = "SET statement_timeout = '300ms'";
        sqlx::query(own).execute(&mut **c).await.unwrap();
    }
    drop(conn);
    let mut tx = db.read_snapshot().await.unwrap();
    let limit = "SELECT 1 / (current_setting('statement_timeout') = '300ms')::int";
    run(&mut tx, limit).await.unwrap();

    // A request that may take for ever leaves a limit PostgreSQL accepts.
    let cfg = atom::config::DbPoolConfig {
        read_timeout_secs: u64::MAX,
        ..cfg
    };
    let db = atom::db::Database::connect(&url, &cfg).await.unwrap();
    let mut tx = db.read_snapshot().await.unwrap();
    run(&mut tx, "SELECT 1").await.unwrap();
}

async fn run(tx: &mut DbTransaction<'_>, sql: &str) -> Result<(), sqlx::Error> {
    let DbTransaction::Postgres(tx) = tx else {
        unreachable!("PostgreSQL only")
    };
    sqlx::query(sql).execute(&mut **tx).await.map(drop)
}

async fn in_transaction(conn: &mut atom::db::DbConn) -> bool {
    match conn {
        atom::db::DbConn::Postgres(c) => {
            let start = "SELECT now()::text";
            let first: String = sqlx::query_scalar(start).fetch_one(&mut **c).await.unwrap();
            let next: String = sqlx::query_scalar(start).fetch_one(&mut **c).await.unwrap();
            first == next
        }
        atom::db::DbConn::Sqlite(c) => {
            let begun = sqlx::query("BEGIN").execute(&mut **c).await;
            if begun.is_ok() {
                sqlx::query("ROLLBACK").execute(&mut **c).await.unwrap();
            }
            begun.is_err()
        }
    }
}
