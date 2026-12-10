//! A tenant's administrators are one fact: the `admin` role on the membership
//! (what Proton apps read) and the tenant's system `tenant-admin` role
//! assignment (what Atom's own engine reads) follow each other, whichever is
//! written. On PostgreSQL and SQLite.

use atom::db::Database;
use atom::models::policy::AuthzRequest;
use atom::models::tenant::CreateTenant;
use atom::tenants::repo::create_tenant;
use serde_json::json;
use uuid::Uuid;

use crate::common::db::{query, query_scalar};

async fn person(pool: &Database) -> Uuid {
    let id = Uuid::new_v4();
    query(
        "INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')",
        "INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')",
    )
    .bind(id)
    .bind(format!("m61-{id}"))
    .execute(pool)
    .await
    .expect("person");
    id
}

async fn channel(pool: &Database, tenant: Uuid) -> Uuid {
    let id = Uuid::new_v4();
    query(
        "INSERT INTO resources (id, kind, name, tenant_id) VALUES ($1, 'channel', $2, $3)",
        "INSERT INTO resources (id, kind, name, tenant_id) VALUES ($1, 'channel', $2, $3)",
    )
    .bind(id)
    .bind(format!("m61-channel-{id}"))
    .bind(tenant)
    .execute(pool)
    .await
    .expect("channel");
    id
}

/// What Atom's own engine says: may `who` delete `what`?
async fn may_delete(pool: &Database, who: Uuid, what: Uuid) -> bool {
    let req = AuthzRequest {
        subject_id: who,
        action: "delete".into(),
        resource_id: Some(what),
        object_kind: None,
        object_id: None,
        context: json!({}),
    };
    atom::authz::engine::evaluate_with_ceiling(pool, &req, None)
        .await
        .expect("evaluate")
        .allowed
}

/// The roles on `who`'s membership of `tenant`, sorted.
async fn roles(pool: &Database, tenant: Uuid, who: Uuid) -> Vec<String> {
    let joined = query_scalar::<Option<String>>(
        "SELECT (SELECT string_agg(r, ',' ORDER BY r) FROM unnest(roles) r) FROM tenant_memberships WHERE tenant_id = $1 AND principal_id = $2",
        "SELECT (SELECT group_concat(value, ',') FROM (SELECT value FROM json_each(roles) ORDER BY value)) FROM tenant_memberships WHERE tenant_id = $1 AND principal_id = $2",
    )
    .bind(tenant)
    .bind(who)
    .fetch_optional(pool)
    .await
    .expect("roles")
    .flatten()
    .unwrap_or_default();
    joined
        .split(',')
        .filter(|r| !r.is_empty())
        .map(String::from)
        .collect()
}

async fn holds_admin_role(pool: &Database, tenant: Uuid, who: Uuid) -> bool {
    query_scalar(
        "SELECT EXISTS (SELECT 1 FROM role_assignments WHERE role_id = tenant_admin_role($1) AND subject_kind = 'entity' AND subject_id = $2)",
        "SELECT EXISTS (SELECT 1 FROM role_assignments WHERE role_id = (SELECT id FROM roles WHERE tenant_id = $1 AND managed_by = 'system:tenant-admin' AND deleted_at IS NULL ORDER BY created_at, id LIMIT 1) AND subject_kind = 'entity' AND subject_id = $2)",
    )
    .bind(tenant)
    .bind(who)
    .fetch_one(pool)
    .await
    .expect("assignment")
}

/// `sql` for SQLite: arrays as JSON, the tenant's admin role inline.
fn on_sqlite(sql: &str) -> String {
    let mut out = sql.replace(
        "tenant_admin_role($1)",
        "(SELECT id FROM roles WHERE tenant_id = $1 AND managed_by = 'system:tenant-admin' \
         AND deleted_at IS NULL ORDER BY created_at, id LIMIT 1)",
    );
    while let Some(start) = out.find("ARRAY[") {
        let end = start + out[start..].find(']').expect("an array ends");
        let items = out[start + 6..end].to_string();
        out.replace_range(start..=end, &format!("json_array({items})"));
    }
    out
}

async fn exec(pool: &Database, sql: &str, tenant: Uuid, who: Uuid) {
    query(sql, &on_sqlite(sql))
        .bind(tenant)
        .bind(who)
        .execute(pool)
        .await
        .expect(sql);
}

#[tokio::test]
#[ignore]
async fn a_tenants_admins_are_one_fact() {
    let pool = crate::common::pool().await;
    let ada = person(&pool).await;
    let tenant = create_tenant(
        &pool,
        CreateTenant {
            id: None,
            name: format!("m61-{}", Uuid::new_v4()),
            alias: None,
            tags: vec![],
            attributes: serde_json::Value::Null,
        },
        Some(ada),
    )
    .await
    .expect("create tenant")
    .id;
    let ch = channel(&pool, tenant).await;

    // Whoever makes the tenant administers it, in both places.
    assert_eq!(roles(&pool, tenant, ada).await, ["admin"]);
    assert!(holds_admin_role(&pool, tenant, ada).await);
    assert!(may_delete(&pool, ada, ch).await);

    // A member made admin on the membership becomes one for Atom's engine.
    let bob = person(&pool).await;
    exec(
        &pool,
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ($1, 'human', $2, ARRAY['member'])",
        tenant,
        bob,
    )
    .await;
    assert!(
        !may_delete(&pool, bob, ch).await,
        "a member does not delete"
    );
    exec(
        &pool,
        "UPDATE tenant_memberships SET roles = ARRAY['admin', 'member'] WHERE tenant_id = $1 AND principal_id = $2",
        tenant,
        bob,
    )
    .await;
    assert!(holds_admin_role(&pool, tenant, bob).await);
    assert!(
        may_delete(&pool, bob, ch).await,
        "made admin on the membership"
    );
    exec(
        &pool,
        "UPDATE tenant_memberships SET roles = ARRAY['member'] WHERE tenant_id = $1 AND principal_id = $2",
        tenant,
        bob,
    )
    .await;
    assert!(!holds_admin_role(&pool, tenant, bob).await);
    assert!(!may_delete(&pool, bob, ch).await, "no longer admin");

    // Atom's role assignment, the other way: the membership follows, and a
    // caller not yet a member becomes one.
    let cy = person(&pool).await;
    exec(
        &pool,
        "INSERT INTO role_assignments (tenant_id, subject_kind, subject_id, role_id) VALUES ($1, 'entity', $2, tenant_admin_role($1))",
        tenant,
        cy,
    )
    .await;
    assert_eq!(roles(&pool, tenant, cy).await, ["admin"]);
    exec(
        &pool,
        "DELETE FROM role_assignments WHERE role_id = tenant_admin_role($1) AND subject_id = $2",
        tenant,
        cy,
    )
    .await;
    assert!(roles(&pool, tenant, cy).await.is_empty());

    // Leaving the tenant takes the role with it.
    exec(
        &pool,
        "DELETE FROM tenant_memberships WHERE tenant_id = $1 AND principal_id = $2",
        tenant,
        ada,
    )
    .await;
    assert!(!holds_admin_role(&pool, tenant, ada).await);
    assert!(!may_delete(&pool, ada, ch).await);
}
