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

/// Whether the app lets `caller` read `tenant`.
async fn reads_tenant(pool: &atom::db::Database, caller: Uuid, tenant: Uuid) -> bool {
    let auth = actx(caller);
    let check = atom::authz::proton::Check::tenant(&auth, tenant, "read");
    atom::authz::proton::allowed(pool, &auth, check)
        .await
        .expect("tenant read check")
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

    add_membership(&p, target, caller, "active").await;

    assert!(
        visible_tenant_ids(&p, caller).await.contains(&target),
        "an active tenant membership must list the tenant"
    );
    assert!(
        reads_tenant(&p, caller, target).await,
        "an active tenant membership must authorize tenant read"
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
            !reads_tenant(&p, caller, target).await,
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
            !reads_tenant(&p, caller, target).await,
            "a {status} tenant must not be readable through membership"
        );
    }
}

#[tokio::test]
#[ignore]
async fn directory_lists_use_one_connection_and_recheck_revoked_sessions() {
    use atom::identity::repo;
    let db = atom_app::testing::single_connection_database().await;
    let user = make_human(&db, None).await;
    let tenant = make_tenant(&db).await;
    add_membership(&db, tenant, user, "active").await;
    let session = repo::create_session(&db, user, 300).await.unwrap();
    let mut auth = actx(user);
    auth.session_id = Some(session.id);
    let entities = || serde_json::from_value(serde_json::json!({"id":user})).unwrap();
    let tenants = || serde_json::from_value(serde_json::json!({"id":tenant})).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        let page = repo::list_entities_for_caller(&db, &auth, entities())
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].id, user);
        let page = atom::tenants::repo::list_tenants_for_entity(&db, &auth, tenants())
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].id, tenant);
        let mut tx = db.begin().await.unwrap();
        repo::revoke_session_in_tx(&mut tx, session.id)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert!(matches!(
            repo::list_entities_for_caller(&db, &auth, entities()).await,
            Err(atom::error::AppError::Unauthorized(_))
        ));
        assert!(matches!(
            atom::tenants::repo::list_tenants_for_entity(&db, &auth, tenants()).await,
            Err(atom::error::AppError::Unauthorized(_))
        ));
    })
    .await
    .expect("directory listings must not acquire a second connection");
}

#[tokio::test]
#[ignore]
async fn tenant_listing_reloads_scopes_and_rejects_a_revoked_token() {
    use atom::identity::access_tokens;
    use atom::models::token::{AccessTokenScope, CreateAccessToken};
    let db = pool().await;
    let user = make_human(&db, None).await;
    let a = make_tenant(&db).await;
    let b = make_tenant(&db).await;
    for tenant in [a, b] {
        add_membership(&db, tenant, user, "active").await;
    }
    let scope = |id| AccessTokenScope {
        model: "Tenant".into(),
        action: "read".into(),
        tenant_id: Some(id),
        record_id: Some(id),
    };
    let token = access_tokens::create_access_token(
        &db,
        &atom::config::Config::for_tests().signing_keys,
        user,
        CreateAccessToken {
            name: "directory".into(),
            description: None,
            expires_at: None,
            scopes: vec![scope(a)],
        },
        true,
    )
    .await
    .unwrap();
    let mut auth = actx(user);
    auth.scoped = true;
    auth.credential_id = Some(token.credential_id);
    let page = || {
        atom::tenants::repo::list_tenants_for_entity(
            &db,
            &auth,
            serde_json::from_value(serde_json::json!({})).unwrap(),
        )
    };
    let first = page().await.unwrap();
    assert_eq!(first.total, 1);
    assert_eq!(first.items[0].id, a);
    access_tokens::replace_access_token_scopes(&db, user, token.credential_id, vec![scope(b)])
        .await
        .unwrap();
    let next = page().await.unwrap();
    assert_eq!(next.total, 1);
    assert_eq!(next.items[0].id, b);
    access_tokens::revoke_access_token(&db, user, token.credential_id)
        .await
        .unwrap();
    assert!(matches!(
        page().await,
        Err(atom::error::AppError::Unauthorized(_))
    ));
}
