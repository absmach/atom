//! Run on a fresh test database, once per backend, as in rust.yml.
use atom::{
    config::Config,
    db::{self, Database},
};
use sqlx::migrate::Migrator;

#[tokio::test]
#[ignore]
async fn upgrade_before_agents_preserves_existing_tenant_and_stays_disabled() {
    let config = Config::for_tests();
    assert!(!config.agents.enabled);
    let db = Database::connect(&db::testing::database_url(), &config.db_pool)
        .await
        .unwrap();
    let mut before: Migrator = match &db {
        Database::Postgres(_) => sqlx::migrate!("./migrations"),
        Database::Sqlite(_) => sqlx::migrate!("./migrations/sqlite"),
    };
    before
        .migrations
        .to_mut()
        .retain(|migration| migration.version < 10);
    let id = uuid::Uuid::new_v4();
    macro_rules! install {
        ($pool:expr) => {{
            before.run($pool).await.unwrap();
            sqlx::query("INSERT INTO tenants(id,name) VALUES ($1, 'pre-digest')")
                .bind(id)
                .execute($pool)
                .await
                .unwrap();
            db.run_migrations().await.unwrap();
            db.run_migrations().await.unwrap();
            let preserved: String = sqlx::query_scalar("SELECT name FROM tenants WHERE id=$1")
                .bind(id)
                .fetch_one($pool)
                .await
                .unwrap();
            assert_eq!(preserved, "pre-digest");
            let jobs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM agent_runs")
                .fetch_one($pool)
                .await
                .unwrap();
            assert_eq!(jobs, 0);
        }};
    }
    match &db {
        Database::Postgres(pool) => install!(pool),
        Database::Sqlite(db_lite) => install!(&db_lite.pool),
    }
    db.close().await;
}
