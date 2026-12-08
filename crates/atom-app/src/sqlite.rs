//! The app's data-model migrations on SQLite.

use sqlx::SqlitePool;

/// Apply the migrations not applied yet, in order, each in a transaction with
/// its row in `app_migrations`. Returns the names applied.
pub(crate) async fn migrate(
    pool: &SqlitePool,
    migrations: &[(String, String)],
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS app_migrations (
           name TEXT PRIMARY KEY,
           applied_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z')
         )",
    )
    .execute(pool)
    .await?;
    let done: Vec<String> = sqlx::query_scalar("SELECT name FROM app_migrations")
        .fetch_all(pool)
        .await?;
    let mut applied = Vec::new();
    for (name, sql) in migrations.iter().filter(|(n, _)| !done.contains(n)) {
        let mut tx = pool.begin().await?;
        sqlx::raw_sql(sql).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO app_migrations (name) VALUES ($1)")
            .bind(name)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        applied.push(name.clone());
    }
    Ok(applied)
}
