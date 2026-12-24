//! Server-side ordering tests for paginated Atom listings.
//!
//! These tests require a reachable Postgres at `DATABASE_URL` and are ignored
//! by default:
//!
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m44_list_sorting -- --ignored
//! ```

use crate::common;

use atom::models::{
    entity::ListEntities,
    enums::{DeletedFilter, EntityOrderField, SortDir, TenantOrderField},
    tenant::ListTenants,
};
use uuid::Uuid;

async fn make_tenant(pool: &atom::db::Database, name: &str, alias: &str) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO tenants (id, name, alias, status) VALUES ($1, $2, $3, 'active')",
        r#"INSERT INTO tenants (id, name, alias, status) VALUES ($1, $2, $3, 'active')"#,
    )
    .bind(id)
    .bind(name)
    .bind(alias)
    .execute(pool)
    .await
    .expect("insert tenant");
    id
}

async fn make_entity(pool: &atom::db::Database, tenant_id: Uuid, name: &str) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query("INSERT INTO entities (id, kind, name, tenant_id, status) VALUES ($1, 'device', $2, $3, 'active')", r#"INSERT INTO entities (id, kind, name, tenant_id, status) VALUES ($1, 'device', $2, $3, 'active')"#)
    .bind(id)
    .bind(name)
    .bind(tenant_id)
    .execute(pool)
    .await
    .expect("insert entity");
    id
}

#[tokio::test]
#[ignore]
async fn direct_lists_apply_order_before_pagination() {
    let pool = common::pool().await;
    let suffix = Uuid::new_v4();
    let prefix = format!("m44-sort-{suffix}");
    let tenant_id = make_tenant(
        &pool,
        &format!("{prefix}-tenant"),
        &format!("{prefix}-tenant"),
    )
    .await;

    make_entity(&pool, tenant_id, &format!("{prefix}-c-entity")).await;
    make_entity(&pool, tenant_id, &format!("{prefix}-a-entity")).await;
    make_entity(&pool, tenant_id, &format!("{prefix}-b-entity")).await;

    let entities = atom::identity::repo::list_entities(
        &pool,
        ListEntities {
            id: None,
            q: Some(prefix.clone()),
            kind: None,
            external_id: None,
            tenant_id: Some(tenant_id),
            status: None,
            deleted: DeletedFilter::Live,
            limit: 2,
            offset: 0,
            order: EntityOrderField::Name,
            dir: SortDir::Asc,
        },
    )
    .await
    .expect("list entities");
    let entity_names: Vec<_> = entities
        .items
        .into_iter()
        .map(|entity| entity.name)
        .collect();
    assert_eq!(
        entity_names,
        vec![format!("{prefix}-a-entity"), format!("{prefix}-b-entity")]
    );
}

#[tokio::test]
#[ignore]
async fn tenant_lists_apply_order_before_pagination() {
    let pool = common::pool().await;
    let suffix = Uuid::new_v4();
    let prefix = format!("m44-tenant-sort-{suffix}");

    make_tenant(&pool, &format!("{prefix}-c"), &format!("{prefix}-alias-c")).await;
    make_tenant(&pool, &format!("{prefix}-a"), &format!("{prefix}-alias-a")).await;
    make_tenant(&pool, &format!("{prefix}-b"), &format!("{prefix}-alias-b")).await;

    let tenants = atom::tenants::repo::list_tenants(
        &pool,
        ListTenants {
            id: None,
            id_contains: None,
            tags: None,
            q: Some(prefix.clone()),
            name: None,
            alias: None,
            status: None,
            deleted: DeletedFilter::Live,
            limit: 2,
            offset: 0,
            order: TenantOrderField::Name,
            dir: SortDir::Asc,
        },
    )
    .await
    .expect("list tenants");
    let tenant_names: Vec<_> = tenants
        .items
        .into_iter()
        .map(|tenant| tenant.name)
        .collect();
    assert_eq!(
        tenant_names,
        vec![format!("{prefix}-a"), format!("{prefix}-b")]
    );
}
