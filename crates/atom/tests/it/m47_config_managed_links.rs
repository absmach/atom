//! Config-managed relationship ownership.
//!
//! Link tables do not carry their own `managed_by` column. Their declarative
//! owner does: groups own member sets.
//!
//! Run with:
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m47_config_managed_links -- --ignored
//! ```

use crate::common;

use atom::db::Database;
use atom::{error::AppError, tenants::repo as tenant_repo};
use common::pool;
use uuid::Uuid;

fn assert_config_conflict(err: AppError) {
    match err {
        AppError::Conflict(message) => assert!(
            message.contains("bootstrap config"),
            "unexpected conflict: {message}"
        ),
        other => panic!("expected config ownership conflict, got {other:?}"),
    }
}

async fn tenant(pool: &Database) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO tenants (id, name, status) VALUES ($1, $2, 'active')",
        r#"INSERT INTO tenants (id, name, status) VALUES ($1, $2, 'active')"#,
    )
    .bind(id)
    .bind(format!("m47-tenant-{id}"))
    .execute(pool)
    .await
    .expect("insert tenant");
    id
}

async fn entity(pool: &Database, tenant_id: Uuid) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query("INSERT INTO entities (id, kind, name, tenant_id, status) \
         VALUES ($1, 'service', $2, $3, 'active')", r#"INSERT INTO entities (id, kind, name, tenant_id, status) VALUES ($1, 'service', $2, $3, 'active')"#)
    .bind(id)
    .bind(format!("m47-entity-{id}"))
    .bind(tenant_id)
    .execute(pool)
    .await
    .expect("insert entity");
    id
}

async fn principal_group(pool: &Database, tenant_id: Uuid, managed: bool) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        r#"INSERT INTO principal_groups (id, name, tenant_id, managed_by)
           VALUES ($1, $2, $3, $4)"#,
        r#"INSERT INTO principal_groups (id, name, tenant_id, managed_by)
           VALUES ($1, $2, $3, $4)"#,
    )
    .bind(id)
    .bind(format!("m47-principal-{id}"))
    .bind(tenant_id)
    .bind(managed.then_some("config"))
    .execute(pool)
    .await
    .expect("insert principal group");
    id
}

#[tokio::test]
#[ignore]
async fn removing_a_tenant_member_keeps_config_owned_memberships() {
    let p = pool().await;
    let tenant_id = tenant(&p).await;
    let entity_id = entity(&p, tenant_id).await;
    let config_principal = principal_group(&p, tenant_id, true).await;
    let api_principal = principal_group(&p, tenant_id, false).await;

    for group in [config_principal, api_principal] {
        crate::common::db::query(
            "INSERT INTO principal_group_members (group_id, entity_id) VALUES ($1, $2)",
            "INSERT INTO principal_group_members (group_id, entity_id) VALUES ($1, $2)",
        )
        .bind(group)
        .bind(entity_id)
        .execute(&p)
        .await
        .expect("seed principal membership");
    }
    crate::common::db::query("INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, status) SELECT $1, kind, $2, 'active' FROM principals WHERE id = $2", r#"INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, status) SELECT $1, kind, $2, 'active' FROM principals WHERE id = $2"#)
    .bind(tenant_id)
    .bind(entity_id)
    .execute(&p)
    .await
    .expect("seed tenant membership");
    assert_config_conflict(
        tenant_repo::remove_tenant_member(&p, tenant_id, entity_id)
            .await
            .expect_err("tenant-member bulk clear must honor config group ownership"),
    );
    let principal_links: Vec<Uuid> = crate::common::db::query_scalar(
        "SELECT group_id FROM principal_group_members WHERE entity_id = $1 ORDER BY group_id",
        r#"SELECT group_id FROM principal_group_members WHERE entity_id = $1 ORDER BY group_id"#,
    )
    .bind(entity_id)
    .fetch_all(&p)
    .await
    .expect("read principal memberships after rejected bulk clear");
    assert!(principal_links.contains(&config_principal));
    assert!(
        principal_links.contains(&api_principal),
        "bulk clear must not partially delete API-owned memberships"
    );
}
