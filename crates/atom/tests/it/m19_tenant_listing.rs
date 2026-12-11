//! The tenant listing for a caller who may not list every tenant
//! (`list_tenants_for_entity`): the tenants it is an active member of whose
//! `read` the app's rules allow.
//!
//! Run with:
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m19_tenant_listing -- --ignored
//! ```

use crate::common;

use atom::models::enums::{DeletedFilter, SortDir, TenantOrderField};
use atom::models::tenant::ListTenants;
use common::pool;
use uuid::Uuid;

fn actx(id: Uuid) -> atom::auth::AuthContext {
    atom::auth::AuthContext {
        entity_id: id,
        ..Default::default()
    }
}

async fn make_tenant(pool: &atom::db::Database) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO tenants (id, name, status) VALUES ($1, $2, 'active')",
        r#"INSERT INTO tenants (id, name, status) VALUES ($1, $2, 'active')"#,
    )
    .bind(id)
    .bind(format!("m19-{id}"))
    .execute(pool)
    .await
    .expect("insert tenant");
    id
}

async fn make_human(pool: &atom::db::Database, tenant_id: Option<Uuid>) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query("INSERT INTO entities (id, kind, name, tenant_id, status) VALUES ($1, 'human', $2, $3, 'active')", r#"INSERT INTO entities (id, kind, name, tenant_id, status) VALUES ($1, 'human', $2, $3, 'active')"#)
        .bind(id)
        .bind(format!("m19-ent-{id}"))
        .bind(tenant_id)
        .execute(pool)
        .await
        .expect("insert entity");
    id
}

async fn make_channel(pool: &atom::db::Database, tenant_id: Uuid) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO resources (id, kind, name, tenant_id) VALUES ($1, 'channel', $2, $3)",
        r#"INSERT INTO resources (id, kind, name, tenant_id) VALUES ($1, 'channel', $2, $3)"#,
    )
    .bind(id)
    .bind(format!("m19-channel-{id}"))
    .bind(tenant_id)
    .execute(pool)
    .await
    .expect("insert channel");
    id
}

async fn visible_tenant_ids(pool: &atom::db::Database, entity_id: Uuid) -> Vec<Uuid> {
    visible_tenant_ids_with_filters(pool, entity_id, None, None).await
}

async fn visible_tenant_ids_with_filters(
    pool: &atom::db::Database,
    entity_id: Uuid,
    id: Option<Uuid>,
    id_contains: Option<String>,
) -> Vec<Uuid> {
    atom::tenants::repo::list_tenants_for_entity(
        pool,
        &actx(entity_id),
        ListTenants {
            id,
            id_contains,
            tags: None,
            q: None,
            name: None,
            alias: None,
            status: None,
            deleted: DeletedFilter::Live,
            limit: 100,
            offset: 0,
            order: TenantOrderField::CreatedAt,
            dir: SortDir::Desc,
        },
    )
    .await
    .expect("list tenants")
    .items
    .into_iter()
    .map(|t| t.id)
    .collect()
}

async fn add_membership(pool: &atom::db::Database, tenant_id: Uuid, entity_id: Uuid, status: &str) {
    crate::common::db::query(
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, status)
         SELECT $1, kind, $2, $3 FROM principals WHERE id = $2
         ON CONFLICT (tenant_id, principal_id) DO UPDATE SET status = EXCLUDED.status",
        r#"INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, status)
         SELECT $1, kind, $2, $3 FROM principals WHERE id = $2
         ON CONFLICT (tenant_id, principal_id) DO UPDATE SET status = EXCLUDED.status"#,
    )
    .bind(tenant_id)
    .bind(entity_id)
    .bind(status)
    .execute(pool)
    .await
    .expect("upsert tenant membership");
}

/// Active tenant membership alone grants the minimal right to see and read the
/// tenant object. It must not require a role/policy block because tenant
/// membership is itself the domain-entry signal used by UI callers.
#[tokio::test]
#[ignore]
async fn active_membership_lists_and_reads_tenant() {
    let p = pool().await;
    let target = make_tenant(&p).await;
    let caller = make_human(&p, None).await;
    let channel = make_channel(&p, target).await;

    add_membership(&p, target, caller, "active").await;

    assert!(
        visible_tenant_ids(&p, caller).await.contains(&target),
        "an active tenant membership must list the tenant"
    );
    assert!(
        atom::authz::engine::allows_any(&p, &actx(caller), caller, "tenant", target, &["read"])
            .await
            .expect("tenant read check"),
        "an active tenant membership must authorize tenant read"
    );
    assert!(
        !atom::authz::engine::allows_any(&p, &actx(caller), caller, "resource", channel, &["read"])
            .await
            .expect("resource read check"),
        "tenant membership read must not authorize reading resources inside the tenant"
    );
}

#[tokio::test]
#[ignore]
async fn authorized_listing_distinguishes_exact_and_substring_id_filters() {
    let p = pool().await;
    let exact_target = make_tenant(&p).await;
    let substring_target = make_tenant(&p).await;
    let caller = make_human(&p, None).await;
    add_membership(&p, exact_target, caller, "active").await;
    add_membership(&p, substring_target, caller, "active").await;

    assert_eq!(
        visible_tenant_ids_with_filters(&p, caller, Some(exact_target), None).await,
        vec![exact_target]
    );

    let id_fragment = substring_target
        .to_string()
        .rsplit('-')
        .next()
        .expect("uuid suffix")
        .to_owned();
    assert_eq!(
        visible_tenant_ids_with_filters(&p, caller, None, Some(id_fragment)).await,
        vec![substring_target]
    );
}

/// Only active memberships should produce the implicit tenant-read grant.
#[tokio::test]
#[ignore]
async fn inactive_membership_statuses_do_not_list_tenant() {
    let p = pool().await;
    let caller = make_human(&p, None).await;

    for status in ["invited", "suspended", "left"] {
        let target = make_tenant(&p).await;
        add_membership(&p, target, caller, status).await;

        assert!(
            !visible_tenant_ids(&p, caller).await.contains(&target),
            "a {status} tenant membership must not list the tenant"
        );
        assert!(
            !atom::authz::engine::allows_any(
                &p,
                &actx(caller),
                caller,
                "tenant",
                target,
                &["read"]
            )
            .await
            .expect("tenant read check"),
            "a {status} tenant membership must not authorize tenant read"
        );
    }
}

/// A membership-derived grant must also disappear when the tenant lifecycle no
/// longer permits reads.
#[tokio::test]
#[ignore]
async fn membership_does_not_list_non_active_tenant() {
    let p = pool().await;
    let caller = make_human(&p, None).await;

    for status in ["frozen", "inactive", "deleted"] {
        let target = make_tenant(&p).await;
        add_membership(&p, target, caller, "active").await;

        assert!(
            visible_tenant_ids(&p, caller).await.contains(&target),
            "an active tenant with active membership must be listed"
        );

        crate::common::db::query(
            "UPDATE tenants SET status = $2 WHERE id = $1",
            r#"UPDATE tenants SET status = $2 WHERE id = $1"#,
        )
        .bind(target)
        .bind(status)
        .execute(&p)
        .await
        .expect("set tenant status");

        assert!(
            !visible_tenant_ids(&p, caller).await.contains(&target),
            "a {status} tenant must not appear through membership"
        );
        assert!(
            !atom::authz::engine::allows_any(
                &p,
                &actx(caller),
                caller,
                "tenant",
                target,
                &["read"]
            )
            .await
            .expect("tenant read check"),
            "a {status} tenant must not be readable through membership"
        );
    }
}
