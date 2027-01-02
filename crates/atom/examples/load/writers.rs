//! How long a write waits beside others that write without a pause: the long
//! waits too, which a mean hides. SQLite has one writer at a time.

use std::time::{Duration, Instant};

use atom::db::{on_pool, on_tx, Database};
use serde_json::{json, Value};
use tokio::task::JoinSet;

const OTHERS: usize = 4;
const TIME: Duration = Duration::from_secs(30);

const WRITE: &str = "UPDATE load_written SET n = n + 1 WHERE id = $1";

async fn in_a_transaction(db: &Database, id: i64) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    on_tx!(&mut tx, |conn| sqlx::query(WRITE)
        .bind(id)
        .execute(conn)
        .await
        .map(drop))?;
    tx.commit().await
}

async fn alone(db: &Database, id: i64) -> Result<(), sqlx::Error> {
    on_pool!(db, |pool| sqlx::query(WRITE)
        .bind(id)
        .execute(pool)
        .await
        .map(drop))
}

async fn read(db: &Database, id: i64) -> Result<(), sqlx::Error> {
    let sql = "SELECT n FROM load_written WHERE id = $1";
    on_pool!(db, |pool| sqlx::query_scalar::<_, i64>(sql)
        .bind(id)
        .fetch_one(pool)
        .await
        .map(drop))
}

fn waits(mut took: Vec<f64>) -> Value {
    took.sort_by(f64::total_cmp);
    let at = |part: f64| took[((took.len() - 1) as f64 * part) as usize];
    json!({ "times": took.len(), "p50": at(0.5), "p95": at(0.95), "p99": at(0.99), "longest": at(1.0) })
}

/// Milliseconds that each kind takes, one of them after another.
pub async fn measure(db: &Database) -> anyhow::Result<Value> {
    on_pool!(db, |pool| {
        let table = "CREATE TABLE load_written (id BIGINT PRIMARY KEY, n BIGINT NOT NULL)";
        sqlx::query(table).execute(pool).await?;
        for id in 0..=OTHERS as i64 {
            let row = sqlx::query("INSERT INTO load_written (id, n) VALUES ($1, 0)").bind(id);
            row.execute(pool).await?;
        }
        Ok::<_, sqlx::Error>(())
    })?;
    // They end with the set.
    let mut others: JoinSet<Result<(), sqlx::Error>> = JoinSet::new();
    for id in 1..=OTHERS as i64 {
        let db = db.clone();
        others.spawn(async move {
            loop {
                in_a_transaction(&db, id).await?;
            }
        });
    }
    let mut took = [const { Vec::new() }; 3];
    let began = Instant::now();
    while began.elapsed() < TIME {
        for (kind, took) in took.iter_mut().enumerate() {
            let began = Instant::now();
            match kind {
                0 => in_a_transaction(db, 0).await?,
                1 => alone(db, 0).await?,
                _ => read(db, 0).await?,
            }
            took.push(began.elapsed().as_secs_f64() * 1e3);
        }
    }
    anyhow::ensure!(others.try_join_next().is_none(), "one of the others ended");
    let [transaction, outside, read] = took.map(waits);
    Ok(
        json!({ "others": OTHERS, "transaction_ms": transaction, "outside_ms": outside, "read_ms": read }),
    )
}
