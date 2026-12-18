//! Schema integration tests.
//!
//! Verifies the initial schema ships the right columns, tables, capability
//! seeds, and CHECK constraints. All tests are `#[ignore]`; run with:
//!
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m1_schema -- --ignored
//! ```

use crate::common;

use common::pool;

#[tokio::test]
#[ignore]
async fn migrations_are_idempotent() {
    // pool() runs migrations once; running again should be a no-op.
    let p = pool().await;
    p.run_migrations()
        .await
        .expect("re-applying migrations must be idempotent");
}

#[tokio::test]
#[ignore]
async fn audit_logs_has_tenant_id_column() {
    let p = pool().await;
    let row = crate::common::db::query("SELECT column_name FROM information_schema.columns
         WHERE table_name = 'audit_logs' AND column_name = 'tenant_id'", r#"SELECT column_name FROM (SELECT m.name AS table_name, p.name AS column_name FROM sqlite_master m, pragma_table_info(m.name) p WHERE m.type = 'table')
         WHERE table_name = 'audit_logs' AND column_name = 'tenant_id'"#)
    .fetch_optional(&p)
    .await
    .expect("query column");
    assert!(row.is_some(), "audit_logs.tenant_id missing");
}

#[tokio::test]
#[ignore]
async fn tenant_memberships_table_exists_and_supports_insert() {
    let p = pool().await;

    // Create a throwaway tenant + entity so we have something to link.
    let t_id = uuid::Uuid::new_v4();
    let e_id = uuid::Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO tenants (id, name, status) VALUES ($1, $2, 'active')",
        r#"INSERT INTO tenants (id, name, status) VALUES ($1, $2, 'active')"#,
    )
    .bind(t_id)
    .bind(format!("m1-mem-{t_id}"))
    .execute(&p)
    .await
    .expect("insert tenant");
    crate::common::db::query(
        "INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')",
        r#"INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')"#,
    )
    .bind(e_id)
    .bind(format!("m1-mem-{e_id}"))
    .execute(&p)
    .await
    .expect("insert entity");

    crate::common::db::query(
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, status)
         VALUES ($1, 'human', $2, 'active')",
        r#"INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, status)
         VALUES ($1, 'human', $2, 'active')"#,
    )
    .bind(t_id)
    .bind(e_id)
    .execute(&p)
    .await
    .expect("insert membership");

    let count: i64 = crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM tenant_memberships WHERE tenant_id = $1 AND principal_id = $2",
        r#"SELECT COUNT(*) FROM tenant_memberships WHERE tenant_id = $1 AND principal_id = $2"#,
    )
    .bind(t_id)
    .bind(e_id)
    .fetch_one(&p)
    .await
    .expect("count");
    assert_eq!(count, 1);

    // Idempotency: PRIMARY KEY rejects duplicate.
    let dup = crate::common::db::query(
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id) SELECT $1, kind, $2 FROM principals WHERE id = $2
         ON CONFLICT DO NOTHING",
        r#"INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id) SELECT $1, kind, $2 FROM principals WHERE id = $2
         ON CONFLICT DO NOTHING"#,
    )
    .bind(t_id)
    .bind(e_id)
    .execute(&p)
    .await
    .expect("insert with on-conflict");
    assert_eq!(dup.rows_affected(), 0, "PK should reject duplicate");

    let _ = crate::common::db::query(
        "DELETE FROM tenants WHERE id = $1",
        r#"DELETE FROM tenants WHERE id = $1"#,
    )
    .bind(t_id)
    .execute(&p)
    .await;
    let _ = crate::common::db::query(
        "DELETE FROM entities WHERE id = $1",
        r#"DELETE FROM entities WHERE id = $1"#,
    )
    .bind(e_id)
    .execute(&p)
    .await;
}

/// Atom's PostgreSQL connections run without JIT (`ATOM_DB_JIT`): compiling a
/// short query costs more than it saves.
#[tokio::test]
#[ignore]
async fn postgres_connections_run_without_jit() {
    let p = pool().await;
    let atom::db::Database::Postgres(pg) = &p else {
        return;
    };
    let jit: String = sqlx::query_scalar("SHOW jit")
        .fetch_one(pg)
        .await
        .expect("show jit");
    assert_eq!(jit, "off");
}
