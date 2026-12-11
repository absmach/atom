//! M5 integration tests — a tenant's creator administers it.
//!
//! Run with:
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m5_bootstrap -- --ignored
//! ```

use crate::common;

use atom::auth::AuthContext;
use atom::authz::proton::{allowed, Check};
use atom::models::tenant::CreateTenant;
use common::pool;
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

/// Whether `who` is an active member of `tenant` holding `admin`.
async fn is_admin_member(pool: &atom::db::Database, tenant: Uuid, who: Uuid) -> bool {
    atom::tenants::repo::member_roles(pool, tenant, who)
        .await
        .expect("member roles")
        .is_some_and(|roles| roles.iter().any(|r| r == "admin"))
}

#[tokio::test]
#[ignore]
async fn the_creator_is_an_admin_member_whatever_its_kind() {
    let p = pool().await;
    for creator in [human(&p).await, device(&p).await] {
        let tenant_id = create_tenant(&p, creator).await;
        assert!(
            is_admin_member(&p, tenant_id, creator).await,
            "the creator administers its tenant"
        );
    }
}

#[tokio::test]
#[ignore]
async fn creator_can_immediately_manage_own_tenant_but_not_another_tenant() {
    let p = pool().await;
    let creator = human(&p).await;
    let tenant_id = create_tenant(&p, creator).await;
    let other_tenant_id = create_tenant(&p, human(&p).await).await;
    let auth = AuthContext {
        entity_id: creator,
        ..Default::default()
    };

    assert!(
        allowed(&p, &auth, Check::tenant(&auth, tenant_id, "update"))
            .await
            .expect("own tenant"),
        "own tenant should allow"
    );
    assert!(
        !allowed(&p, &auth, Check::tenant(&auth, other_tenant_id, "update"))
            .await
            .expect("other tenant"),
        "administering one tenant must not leak to another"
    );
}
