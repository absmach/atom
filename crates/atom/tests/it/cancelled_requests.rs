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
