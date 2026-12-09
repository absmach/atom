//! M5 integration tests — tenant-admin bootstrap.
//!
//! Run with:
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m5_bootstrap -- --ignored
//! ```

use crate::common;

use atom::models::{policy::AuthzRequest, tenant::CreateTenant};
use common::pool;
use serde_json::json;
use uuid::Uuid;

async fn human(pool: &atom::db::Database) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')",
        r#"INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')"#,
    )
    .bind(id)
    .bind(format!("m5-human-{id}"))
    .execute(pool)
    .await
    .expect("insert human");
    id
}

async fn device(pool: &atom::db::Database) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO entities (id, kind, name, status) VALUES ($1, 'device', $2, 'active')",
        r#"INSERT INTO entities (id, kind, name, status) VALUES ($1, 'device', $2, 'active')"#,
    )
    .bind(id)
    .bind(format!("m5-device-{id}"))
    .execute(pool)
    .await
    .expect("insert device");
    id
}

async fn create_tenant(pool: &atom::db::Database, creator_id: Uuid) -> Uuid {
    atom::tenants::repo::create_tenant(
        pool,
        CreateTenant {
            id: None,
            name: format!("m5-{}", Uuid::new_v4()),
            alias: None,
            tags: vec![],
            attributes: serde_json::Value::Null,
        },
        Some(creator_id),
    )
    .await
    .expect("create tenant")
    .id
}

#[tokio::test]
#[ignore]
async fn tenant_creation_bootstraps_admin_role_capabilities_binding_and_membership() {
    let p = pool().await;
    let creator = human(&p).await;
    let tenant_id = create_tenant(&p, creator).await;

    let role_id: Uuid = crate::common::db::query_scalar(
        "SELECT id FROM roles WHERE tenant_id = $1 AND name = 'tenant-admin'",
        r#"SELECT id FROM roles WHERE tenant_id = $1 AND name = 'tenant-admin'"#,
    )
    .bind(tenant_id)
    .fetch_one(&p)
    .await
    .expect("tenant-admin role");

    let capabilities: Vec<String> = crate::common::db::query_scalar(
        r#"SELECT DISTINCT c.name
           FROM role_permission_blocks rpb
           JOIN permission_block_actions pba ON pba.permission_block_id = rpb.permission_block_id
           JOIN actions c ON c.id = pba.action_id
           WHERE rpb.role_id = $1
           ORDER BY c.name"#,
        r#"SELECT DISTINCT c.name
           FROM role_permission_blocks rpb
           JOIN permission_block_actions pba ON pba.permission_block_id = rpb.permission_block_id
           JOIN actions c ON c.id = pba.action_id
           WHERE rpb.role_id = $1
           ORDER BY c.name"#,
    )
    .bind(role_id)
    .fetch_all(&p)
    .await
    .expect("role capabilities");
    assert_eq!(
        capabilities,
        vec![
            "delete",
            "execute",
            "manage",
            "policy.manage",
            "publish",
            "read",
            "role.manage",
            "subscribe",
            "write",
        ]
    );
    assert!(!capabilities.iter().any(|c| c == "tenant.manage"));

    let binding_count: i64 = crate::common::db::query_scalar(
        r#"SELECT COUNT(*)
           FROM role_assignments
           WHERE tenant_id = $1
             AND subject_kind = 'entity'
             AND subject_id = $2
             AND role_id = $3"#,
        r#"SELECT COUNT(*)
           FROM role_assignments
           WHERE tenant_id = $1
             AND subject_kind = 'entity'
             AND subject_id = $2
             AND role_id = $3"#,
    )
    .bind(tenant_id)
    .bind(creator)
    .bind(role_id)
    .fetch_one(&p)
    .await
    .expect("binding count");
    assert_eq!(binding_count, 1);

    let membership_count: i64 = crate::common::db::query_scalar("SELECT COUNT(*) FROM tenant_memberships WHERE tenant_id = $1 AND principal_id = $2 AND status = 'active'", r#"SELECT COUNT(*) FROM tenant_memberships WHERE tenant_id = $1 AND principal_id = $2 AND status = 'active'"#)
    .bind(tenant_id)
    .bind(creator)
    .fetch_one(&p)
    .await
    .expect("membership count");
    assert_eq!(membership_count, 1);
}

#[tokio::test]
#[ignore]
async fn non_human_creator_administers_the_tenant() {
    let p = pool().await;
    let creator = device(&p).await;
    let tenant_id = create_tenant(&p, creator).await;

    let binding_count: i64 = crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM role_assignments WHERE tenant_id = $1 AND subject_id = $2",
        r#"SELECT COUNT(*) FROM role_assignments WHERE tenant_id = $1 AND subject_id = $2"#,
    )
    .bind(tenant_id)
    .bind(creator)
    .fetch_one(&p)
    .await
    .expect("binding count");
    assert_eq!(binding_count, 1);

    let membership_count: i64 = crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM tenant_memberships WHERE tenant_id = $1 AND principal_id = $2",
        r#"SELECT COUNT(*) FROM tenant_memberships WHERE tenant_id = $1 AND principal_id = $2"#,
    )
    .bind(tenant_id)
    .bind(creator)
    .fetch_one(&p)
    .await
    .expect("membership count");
    // On PostgreSQL a tenant's administrators are one fact: holding the
    // tenant-admin role makes the creator, a device here, an `admin` member,
    // which is what Neutron apps read. SQLite has no app memberships yet.
    if p.kind() == atom::db::DatabaseKind::Postgres {
        assert_eq!(membership_count, 1);
        let admin: bool = crate::common::db::query_scalar(
            "SELECT 'admin' = ANY (roles) FROM tenant_memberships WHERE tenant_id = $1 AND principal_id = $2",
            "",
        )
        .bind(tenant_id)
        .bind(creator)
        .fetch_one(&p)
        .await
        .expect("roles");
        assert!(admin, "the creating device is an admin member");
    } else {
        assert_eq!(membership_count, 0);
    }
}

#[tokio::test]
#[ignore]
async fn creator_can_immediately_manage_own_tenant_but_not_another_tenant() {
    let p = pool().await;
    let creator = human(&p).await;
    let tenant_id = create_tenant(&p, creator).await;
    let other_tenant_id = create_tenant(&p, human(&p).await).await;

    let own = atom::authz::engine::evaluate_with_ceiling(
        &p,
        &AuthzRequest {
            subject_id: creator,
            action: "manage".into(),
            resource_id: None,
            object_kind: Some("tenant".into()),
            object_id: Some(tenant_id),
            context: json!({}),
        },
        None,
    )
    .await
    .expect("own tenant authz");
    assert!(own.allowed, "own tenant should allow: {}", own.reason);

    let other = atom::authz::engine::evaluate_with_ceiling(
        &p,
        &AuthzRequest {
            subject_id: creator,
            action: "manage".into(),
            resource_id: None,
            object_kind: Some("tenant".into()),
            object_id: Some(other_tenant_id),
            context: json!({}),
        },
        None,
    )
    .await
    .expect("other tenant authz");
    assert!(
        !other.allowed,
        "tenant-admin bootstrap must not leak to another tenant"
    );
}
