//! Regression tests for permission-block ownership (Finding 4 / action #6).
//!
//! Permission blocks are shared and immutable: one block can be linked to many
//! roles. Before the fix, role-scoped operations ran `DELETE FROM
//! permission_blocks` by role, which cascaded through `role_permission_blocks`
//! and so destroyed blocks still linked to *other* roles. The destructive paths
//! now unlink from the role and garbage-collect only blocks left unreferenced,
//! and an explicit block delete refuses a block still in use.
//!
//! Run with:
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m1_block_ownership -- --ignored
//! ```

use crate::common;

use atom::models::enums::{Effect, GrantKind, ScopeKind, SubjectKind};
use atom::models::policy::{CreatePermissionBlock, CreatePolicyBinding};
use atom::models::role::CreateRole;
use common::pool;
use serde_json::json;
use uuid::Uuid;

async fn read_capability_id(pool: &atom::db::Database) -> Uuid {
    crate::common::db::query_scalar(
        "SELECT id FROM actions WHERE name = 'read' LIMIT 1",
        r#"SELECT id FROM actions WHERE name = 'read' LIMIT 1"#,
    )
    .fetch_one(pool)
    .await
    .expect("read cap")
}

async fn make_tenant(pool: &atom::db::Database) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO tenants (id, name, status) VALUES ($1, $2, 'active')",
        r#"INSERT INTO tenants (id, name, status) VALUES ($1, $2, 'active')"#,
    )
    .bind(id)
    .bind(format!("own-tenant-{id}"))
    .execute(pool)
    .await
    .expect("insert tenant");
    id
}

async fn make_role(pool: &atom::db::Database, tenant_id: Uuid) -> Uuid {
    atom::authz::repo::create_role(
        pool,
        CreateRole {
            name: format!("own-role-{}", Uuid::new_v4()),
            tenant_id: Some(tenant_id),
            description: None,
        },
    )
    .await
    .expect("create role")
    .id
}

async fn make_block(pool: &atom::db::Database, tenant_id: Uuid, read_cap: Uuid) -> Uuid {
    atom::authz::repo::create_permission_block(
        pool,
        CreatePermissionBlock {
            tenant_id: Some(tenant_id),
            scope_mode: "object_type".into(),
            object_kind: Some("resource".into()),
            object_type: Some("resource:channel".into()),
            object_id: None,
            group_id: None,
            effect: Effect::Allow,
            conditions: json!({}),
            action_ids: vec![read_cap],
        },
    )
    .await
    .expect("create block")
    .id
}

async fn block_exists(pool: &atom::db::Database, block_id: Uuid) -> bool {
    let count: i64 = crate::common::db::query_scalar(
        "SELECT COUNT(*) FROM permission_blocks WHERE id = $1",
        r#"SELECT COUNT(*) FROM permission_blocks WHERE id = $1"#,
    )
    .bind(block_id)
    .fetch_one(pool)
    .await
    .expect("count blocks");
    count > 0
}

async fn role_links_block(pool: &atom::db::Database, role_id: Uuid, block_id: Uuid) -> bool {
    let count: i64 = crate::common::db::query_scalar("SELECT COUNT(*) FROM role_permission_blocks WHERE role_id = $1 AND permission_block_id = $2", r#"SELECT COUNT(*) FROM role_permission_blocks WHERE role_id = $1 AND permission_block_id = $2"#)
    .bind(role_id)
    .bind(block_id)
    .fetch_one(pool)
    .await
    .expect("count links");
    count > 0
}

/// Removing a capability from one role must not destroy a block another role
/// still links. Before the fix the block was deleted outright and cascaded out
/// of every role.
#[tokio::test]
#[ignore]
async fn shared_block_survives_role_capability_removal() {
    let p = pool().await;
    let tenant_id = make_tenant(&p).await;
    let read_cap = read_capability_id(&p).await;
    let block_id = make_block(&p, tenant_id, read_cap).await;
    let role_a = make_role(&p, tenant_id).await;
    let role_b = make_role(&p, tenant_id).await;

    atom::authz::repo::replace_role_permission_block_links(&p, role_a, &[block_id])
        .await
        .expect("link to A");
    atom::authz::repo::replace_role_permission_block_links(&p, role_b, &[block_id])
        .await
        .expect("link to B");

    atom::authz::repo::remove_role_capability(&p, role_a, read_cap)
        .await
        .expect("remove cap from A");

    assert!(
        block_exists(&p, block_id).await,
        "a block still linked to role B must survive removal from role A"
    );
    assert!(
        !role_links_block(&p, role_a, block_id).await,
        "role A must no longer link the block"
    );
    assert!(
        role_links_block(&p, role_b, block_id).await,
        "role B must still link the block"
    );
}

/// A block owned by a single role is garbage-collected when that role drops it,
/// so unlink-and-GC does not leak orphans.
#[tokio::test]
#[ignore]
async fn orphaned_block_is_collected_on_capability_removal() {
    let p = pool().await;
    let tenant_id = make_tenant(&p).await;
    let read_cap = read_capability_id(&p).await;
    let block_id = make_block(&p, tenant_id, read_cap).await;
    let role = make_role(&p, tenant_id).await;

    atom::authz::repo::replace_role_permission_block_links(&p, role, &[block_id])
        .await
        .expect("link");
    atom::authz::repo::remove_role_capability(&p, role, read_cap)
        .await
        .expect("remove cap");

    assert!(
        !block_exists(&p, block_id).await,
        "a block left unreferenced after unlink must be garbage-collected"
    );
}

/// An explicit block delete refuses a block still linked to a role; once
/// unlinked, the delete succeeds.
#[tokio::test]
#[ignore]
async fn delete_permission_block_refuses_referenced_block() {
    let p = pool().await;
    let tenant_id = make_tenant(&p).await;
    let read_cap = read_capability_id(&p).await;
    let block_id = make_block(&p, tenant_id, read_cap).await;
    let role = make_role(&p, tenant_id).await;

    atom::authz::repo::replace_role_permission_block_links(&p, role, &[block_id])
        .await
        .expect("link");

    let err = atom::authz::repo::delete_permission_block(&p, block_id)
        .await
        .expect_err("delete must be refused while referenced");
    assert!(
        err.to_string().contains("still linked"),
        "expected a still-linked refusal, got: {err}"
    );
    assert!(
        block_exists(&p, block_id).await,
        "block must survive refusal"
    );

    // Unlink, then the delete is allowed.
    atom::authz::repo::replace_role_permission_block_links(&p, role, &[])
        .await
        .expect("unlink");
    atom::authz::repo::delete_permission_block(&p, block_id)
        .await
        .expect("delete after unlink");
    assert!(!block_exists(&p, block_id).await, "block must be gone");
}

async fn make_human(pool: &atom::db::Database, tenant_id: Uuid) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query("INSERT INTO entities (id, kind, name, tenant_id, status) VALUES ($1, 'human', $2, $3, 'active')", r#"INSERT INTO entities (id, kind, name, tenant_id, status) VALUES ($1, 'human', $2, $3, 'active')"#)
    .bind(id)
    .bind(format!("own-ent-{id}"))
    .bind(tenant_id)
    .execute(pool)
    .await
    .expect("insert entity");
    id
}

/// Create a direct policy granting `read` on resource:channel to `subject`, and
/// return (policy_id, block_id).
async fn make_direct_policy(
    pool: &atom::db::Database,
    tenant_id: Uuid,
    subject: Uuid,
) -> (Uuid, Uuid) {
    let read_cap = read_capability_id(pool).await;
    let policy = atom::authz::repo::create_policy(
        pool,
        CreatePolicyBinding {
            tenant_id: Some(tenant_id),
            subject_kind: SubjectKind::Entity,
            subject_id: subject,
            grant_kind: GrantKind::Capability,
            grant_id: read_cap,
            scope_kind: ScopeKind::ObjectType,
            scope_ref: Some("resource:channel".into()),
            effect: Effect::Allow,
            conditions: serde_json::json!({}),
        },
    )
    .await
    .expect("create policy");
    let block_id: Uuid = crate::common::db::query_scalar(
        "SELECT permission_block_id FROM direct_policies WHERE id = $1",
        r#"SELECT permission_block_id FROM direct_policies WHERE id = $1"#,
    )
    .bind(policy.id)
    .fetch_one(pool)
    .await
    .expect("policy block id");
    (policy.id, block_id)
}

/// Deleting a direct policy must not destroy its block while a role still links
/// it. Before the fix delete_policy deleted the block outright, cascading the
/// role link away.
#[tokio::test]
#[ignore]
async fn shared_block_survives_direct_policy_delete() {
    let p = pool().await;
    let tenant_id = make_tenant(&p).await;
    let subject = make_human(&p, tenant_id).await;
    let (policy_id, block_id) = make_direct_policy(&p, tenant_id, subject).await;
    let role = make_role(&p, tenant_id).await;

    atom::authz::repo::replace_role_permission_block_links(&p, role, &[block_id])
        .await
        .expect("link policy block to role");

    atom::authz::repo::delete_policy(&p, policy_id)
        .await
        .expect("delete policy");

    assert!(
        block_exists(&p, block_id).await,
        "a block still linked to a role must survive direct-policy deletion"
    );
    assert!(
        role_links_block(&p, role, block_id).await,
        "the role must still link the block"
    );
}

/// A direct policy's block with no other reference is garbage-collected when the
/// policy is deleted, so delete_policy still cleans up owned blocks.
#[tokio::test]
#[ignore]
async fn orphaned_block_is_collected_on_direct_policy_delete() {
    let p = pool().await;
    let tenant_id = make_tenant(&p).await;
    let subject = make_human(&p, tenant_id).await;
    let (policy_id, block_id) = make_direct_policy(&p, tenant_id, subject).await;

    atom::authz::repo::delete_policy(&p, policy_id)
        .await
        .expect("delete policy");

    assert!(
        !block_exists(&p, block_id).await,
        "an unreferenced direct-policy block must be garbage-collected"
    );
}

/// Deleting a tenant must still cascade away its roles' linked blocks. The link
/// FKs stay ON DELETE CASCADE precisely so this works: roles survive tenant
/// deletion (roles.tenant_id is SET NULL), so their role_permission_blocks rows
/// are cleaned only by the block's own cascade when the tenant's blocks go.
/// A RESTRICT link FK would deadlock this cascade.
#[tokio::test]
#[ignore]
async fn tenant_delete_cascades_linked_blocks() {
    let p = pool().await;
    let tenant_id = make_tenant(&p).await;
    let read_cap = read_capability_id(&p).await;
    let block_id = make_block(&p, tenant_id, read_cap).await;
    let role = make_role(&p, tenant_id).await;

    atom::authz::repo::replace_role_permission_block_links(&p, role, &[block_id])
        .await
        .expect("link");

    crate::common::db::query(
        "DELETE FROM tenants WHERE id = $1",
        r#"DELETE FROM tenants WHERE id = $1"#,
    )
    .bind(tenant_id)
    .execute(&p)
    .await
    .expect("tenant delete must cascade through linked blocks");

    assert!(
        !block_exists(&p, block_id).await,
        "the tenant's permission block must be cascade-deleted"
    );
}

/// Soft-deleting a role keeps its linked block (the role is recoverable);
/// physical purge then garbage-collects a block only that role linked, instead
/// of leaking it as an orphan.
#[tokio::test]
#[ignore]
async fn role_purge_collects_orphaned_block() {
    let p = pool().await;
    let tenant_id = make_tenant(&p).await;
    let read_cap = read_capability_id(&p).await;
    let block_id = make_block(&p, tenant_id, read_cap).await;
    let role = make_role(&p, tenant_id).await;

    atom::authz::repo::replace_role_permission_block_links(&p, role, &[block_id])
        .await
        .expect("link");
    atom::authz::repo::delete_role(&p, role, None)
        .await
        .expect("delete role");

    // Soft delete defers block GC: the block survives until the role is purged.
    assert!(
        block_exists(&p, block_id).await,
        "soft-deleting a role must keep its block (role is recoverable)"
    );

    // Age the tombstone past retention and purge; the role is physically removed
    // and its now-orphaned block is collected.
    crate::common::db::query(
        "UPDATE roles SET deleted_at = now() - interval '100 days' WHERE id = $1",
        r#"UPDATE roles SET deleted_at = atom_ts_add(now(), -(8640000)) WHERE id = $1"#,
    )
    .bind(role)
    .execute(&p)
    .await
    .expect("age role tombstone");
    for _ in 0..20 {
        atom::purge::purge_expired(
            &p,
            atom::config::PurgeConfig {
                enabled: true,
                retention_days: 90,
                interval_secs: 1,
                batch_size: 1000,
            },
        )
        .await
        .expect("purge");
        if !block_exists(&p, block_id).await {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    assert!(
        !block_exists(&p, block_id).await,
        "a block only the purged role linked must be garbage-collected"
    );
}

/// Standalone permission blocks are first-class objects. Purging an unrelated
/// role must not collect a block merely because nothing currently references it.
#[tokio::test]
#[ignore]
async fn role_purge_preserves_standalone_block() {
    let p = pool().await;
    let tenant_id = make_tenant(&p).await;
    let read_cap = read_capability_id(&p).await;
    let standalone_block = make_block(&p, tenant_id, read_cap).await;
    let linked_block = make_block(&p, tenant_id, read_cap).await;
    let role = make_role(&p, tenant_id).await;

    atom::authz::repo::replace_role_permission_block_links(&p, role, &[linked_block])
        .await
        .expect("link");
    atom::authz::repo::delete_role(&p, role, None)
        .await
        .expect("delete role");
    crate::common::db::query(
        "UPDATE roles SET deleted_at = now() - interval '100 days' WHERE id = $1",
        r#"UPDATE roles SET deleted_at = atom_ts_add(now(), -(8640000)) WHERE id = $1"#,
    )
    .bind(role)
    .execute(&p)
    .await
    .expect("age role tombstone");

    for _ in 0..20 {
        atom::purge::purge_expired(
            &p,
            atom::config::PurgeConfig {
                enabled: true,
                retention_days: 90,
                interval_secs: 1,
                batch_size: 1000,
            },
        )
        .await
        .expect("purge");
        if !block_exists(&p, linked_block).await {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    assert!(
        block_exists(&p, standalone_block).await,
        "purging a role must not collect unrelated standalone blocks"
    );
    assert!(
        !block_exists(&p, linked_block).await,
        "the block orphaned by the purged role should still be collected"
    );
}

/// Deleting a role must not GC a block another role still links.
#[tokio::test]
#[ignore]
async fn role_delete_keeps_shared_block() {
    let p = pool().await;
    let tenant_id = make_tenant(&p).await;
    let read_cap = read_capability_id(&p).await;
    let block_id = make_block(&p, tenant_id, read_cap).await;
    let role_a = make_role(&p, tenant_id).await;
    let role_b = make_role(&p, tenant_id).await;

    atom::authz::repo::replace_role_permission_block_links(&p, role_a, &[block_id])
        .await
        .expect("link a");
    atom::authz::repo::replace_role_permission_block_links(&p, role_b, &[block_id])
        .await
        .expect("link b");
    atom::authz::repo::delete_role(&p, role_a, None)
        .await
        .expect("delete role a");

    assert!(
        block_exists(&p, block_id).await,
        "a block still linked to role B must survive role A's deletion"
    );
    assert!(
        role_links_block(&p, role_b, block_id).await,
        "role B must still link the block"
    );
}

/// The live GraphQL deleteDirectPolicy path (delete_direct_policy) must GC an
/// orphaned block, like delete_policy.
#[tokio::test]
#[ignore]
async fn direct_policy_delete_collects_orphaned_block() {
    let p = pool().await;
    let tenant_id = make_tenant(&p).await;
    let subject = make_human(&p, tenant_id).await;
    let (policy_id, block_id) = make_direct_policy(&p, tenant_id, subject).await;

    atom::authz::repo::delete_direct_policy(&p, policy_id)
        .await
        .expect("delete direct policy");

    assert!(
        !block_exists(&p, block_id).await,
        "delete_direct_policy must garbage-collect the now-unreferenced block"
    );
}

/// delete_direct_policy must not destroy a block another role still links.
#[tokio::test]
#[ignore]
async fn direct_policy_delete_keeps_shared_block() {
    let p = pool().await;
    let tenant_id = make_tenant(&p).await;
    let subject = make_human(&p, tenant_id).await;
    let (policy_id, block_id) = make_direct_policy(&p, tenant_id, subject).await;
    let role = make_role(&p, tenant_id).await;

    atom::authz::repo::replace_role_permission_block_links(&p, role, &[block_id])
        .await
        .expect("link block to role");
    atom::authz::repo::delete_direct_policy(&p, policy_id)
        .await
        .expect("delete direct policy");

    assert!(
        block_exists(&p, block_id).await,
        "a block still linked to a role must survive direct-policy deletion"
    );
    assert!(
        role_links_block(&p, role, block_id).await,
        "the role must still link the block"
    );
}
