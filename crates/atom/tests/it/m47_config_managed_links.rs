//! Config-managed relationship ownership.
//!
//! Link tables do not carry their own `managed_by` column. Their declarative
//! owner does: groups own member sets, a hierarchy child owns its parent edge,
//! roles own permission-block links, and permission blocks own action links.
//!
//! Run with:
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m47_config_managed_links -- --ignored
//! ```

use crate::common;

use atom::db::Database;
use atom::{error::AppError, identity::repo as identity_repo, tenants::repo as tenant_repo};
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

async fn object_group(pool: &Database, tenant_id: Uuid, managed: bool) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        r#"INSERT INTO object_groups (id, name, tenant_id, managed_by)
           VALUES ($1, $2, $3, $4)"#,
        r#"INSERT INTO object_groups (id, name, tenant_id, managed_by)
           VALUES ($1, $2, $3, $4)"#,
    )
    .bind(id)
    .bind(format!("m47-object-{id}"))
    .bind(tenant_id)
    .bind(managed.then_some("config"))
    .execute(pool)
    .await
    .expect("insert object group");
    id
}

#[tokio::test]
#[ignore]
async fn config_owned_memberships_reject_api_drift_and_clear_is_atomic() {
    let p = pool().await;
    let tenant_id = tenant(&p).await;
    let entity_id = entity(&p, tenant_id).await;
    let config_principal = principal_group(&p, tenant_id, true).await;
    let api_principal = principal_group(&p, tenant_id, false).await;

    assert_config_conflict(
        identity_repo::add_group_member(&p, config_principal, entity_id)
            .await
            .expect_err("API must not add to a config-owned principal member set"),
    );
    identity_repo::add_group_member(&p, api_principal, entity_id)
        .await
        .expect("API-owned principal group remains mutable");
    identity_repo::remove_group_member(&p, api_principal, entity_id)
        .await
        .expect("API-owned principal membership can be removed");

    crate::common::db::query(
        "INSERT INTO principal_group_members (group_id, entity_id) VALUES ($1, $2)",
        r#"INSERT INTO principal_group_members (group_id, entity_id) VALUES ($1, $2)"#,
    )
    .bind(config_principal)
    .bind(entity_id)
    .execute(&p)
    .await
    .expect("seed declarative principal membership");
    assert_config_conflict(
        identity_repo::remove_group_member(&p, config_principal, entity_id)
            .await
            .expect_err("API must not remove a declarative principal membership"),
    );
    identity_repo::add_group_member(&p, api_principal, entity_id)
        .await
        .expect("restore API principal membership for bulk-clear test");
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

    let config_object = object_group(&p, tenant_id, true).await;
    let api_object = object_group(&p, tenant_id, false).await;
    assert_config_conflict(
        identity_repo::add_entity_to_object_group(&p, entity_id, config_object)
            .await
            .expect_err("API must not add an entity to a config-owned object member set"),
    );
    identity_repo::add_entity_to_object_group(&p, entity_id, api_object)
        .await
        .expect("API-owned object membership remains mutable");
    crate::common::db::query(
        r#"INSERT INTO object_group_entities (group_id, entity_id, tenant_id)
           VALUES ($1, $2, $3)"#,
        r#"INSERT INTO object_group_entities (group_id, entity_id, tenant_id)
           VALUES ($1, $2, $3)"#,
    )
    .bind(config_object)
    .bind(entity_id)
    .bind(tenant_id)
    .execute(&p)
    .await
    .expect("seed declarative entity membership");

    assert_config_conflict(
        identity_repo::clear_entity_object_groups(&p, entity_id)
            .await
            .expect_err("clear-all must fail when any owner is config-managed"),
    );
    let entity_groups = identity_repo::get_entity_object_groups(&p, entity_id)
        .await
        .expect("list entity groups");
    assert!(entity_groups.contains(&config_object));
    assert!(
        entity_groups.contains(&api_object),
        "the API-owned edge must not be partially deleted before the conflict"
    );
    identity_repo::remove_entity_from_object_group(&p, entity_id, api_object)
        .await
        .expect("one API-owned edge can be removed without touching config ownership");
}

#[tokio::test]
#[ignore]
async fn hierarchy_links_honor_their_config_owner() {
    let p = pool().await;
    let tenant_id = tenant(&p).await;
    let config_child = object_group(&p, tenant_id, true).await;
    let api_parent = object_group(&p, tenant_id, false).await;

    assert_config_conflict(
        identity_repo::set_group_parent(&p, config_child, api_parent)
            .await
            .expect_err("a config-owned child parent edge is read-only"),
    );
    crate::common::db::query(
        r#"INSERT INTO object_group_hierarchy (parent_id, child_id, tenant_id)
           VALUES ($1, $2, $3)"#,
        r#"INSERT INTO object_group_hierarchy (parent_id, child_id, tenant_id)
           VALUES ($1, $2, $3)"#,
    )
    .bind(api_parent)
    .bind(config_child)
    .bind(tenant_id)
    .execute(&p)
    .await
    .expect("seed declarative hierarchy edge");
    assert_config_conflict(
        identity_repo::remove_group_parent(&p, config_child)
            .await
            .expect_err("a declarative child parent edge cannot be removed"),
    );

    let api_child = object_group(&p, tenant_id, false).await;
    let config_parent = object_group(&p, tenant_id, true).await;
    identity_repo::set_group_parent(&p, api_child, config_parent)
        .await
        .expect("the child owns the edge, so an API child may use a config parent");
    identity_repo::remove_group_parent(&p, api_child)
        .await
        .expect("API-owned child edge remains mutable");
}

#[tokio::test]
#[ignore]
async fn api_membership_waits_for_concurrent_bootstrap_stamp_and_then_conflicts() {
    let p = pool().await;
    let tenant_id = tenant(&p).await;
    let group_id = principal_group(&p, tenant_id, false).await;
    let entity_id = entity(&p, tenant_id).await;

    // Model the final bootstrap ownership step while holding the canonical
    // tenant -> group order. The marker is uncommitted when the API starts.
    let mut bootstrap_tx = p.begin().await.expect("begin bootstrap-like tx");
    crate::common::db::query(
        "SELECT id FROM tenants WHERE id = $1 FOR UPDATE",
        r#"SELECT id FROM tenants WHERE id = $1"#,
    )
    .locked()
    .bind(tenant_id)
    .fetch_one(&mut bootstrap_tx)
    .await
    .expect("lock tenant");
    crate::common::db::query(
        "SELECT id FROM principal_groups WHERE id = $1 FOR UPDATE",
        r#"SELECT id FROM principal_groups WHERE id = $1"#,
    )
    .locked()
    .bind(group_id)
    .fetch_one(&mut bootstrap_tx)
    .await
    .expect("lock group");
    crate::common::db::query(
        "UPDATE principal_groups SET managed_by = 'config' WHERE id = $1",
        r#"UPDATE principal_groups SET managed_by = 'config' WHERE id = $1"#,
    )
    .bind(group_id)
    .execute(&mut bootstrap_tx)
    .await
    .expect("stage config ownership stamp");

    let p2 = p.clone();
    let handle =
        tokio::spawn(
            async move { identity_repo::add_group_member(&p2, group_id, entity_id).await },
        );
    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    assert!(
        !handle.is_finished(),
        "API mutation must wait behind bootstrap's tenant/owner locks"
    );

    bootstrap_tx.commit().await.expect("commit config stamp");
    assert_config_conflict(
        handle
            .await
            .expect("join API mutation")
            .expect_err("API must re-read ownership after waiting"),
    );
    let linked: bool = crate::common::db::query_scalar("SELECT EXISTS (SELECT 1 FROM principal_group_members WHERE group_id = $1 AND entity_id = $2)", r#"SELECT EXISTS (SELECT 1 FROM principal_group_members WHERE group_id = $1 AND entity_id = $2)"#)
    .bind(group_id)
    .bind(entity_id)
    .fetch_one(&p)
    .await
    .expect("inspect membership");
    assert!(!linked, "the rejected API mutation must not leave an edge");
}
