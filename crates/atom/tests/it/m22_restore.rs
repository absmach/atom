//! Restore (soft-delete reversal) integration tests.
//!
//! Require a reachable Postgres at `DATABASE_URL`; `#[ignore]` by default:
//!
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m22_restore -- --ignored
//! ```

use crate::common;

use atom::error::AppError;
use uuid::Uuid;

async fn make_entity(pool: &atom::db::Database, name: &str, tenant_id: Option<Uuid>) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query("INSERT INTO entities (id, kind, name, tenant_id, status) VALUES ($1, 'service', $2, $3, 'active')", r#"INSERT INTO entities (id, kind, name, tenant_id, status) VALUES ($1, 'service', $2, $3, 'active')"#)
        .bind(id)
        .bind(name)
        .bind(tenant_id)
        .execute(pool)
        .await
        .expect("insert entity");
    id
}

async fn make_tenant(pool: &atom::db::Database, name: &str) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO tenants (id, name) VALUES ($1, $2)",
        r#"INSERT INTO tenants (id, name) VALUES ($1, $2)"#,
    )
    .bind(id)
    .bind(name)
    .execute(pool)
    .await
    .expect("insert tenant");
    id
}

#[tokio::test]
#[ignore]
async fn restore_entity_reverses_soft_delete_but_keeps_credentials_revoked() {
    let pool = common::pool().await;
    let id = make_entity(&pool, &format!("rs-entity-{}", Uuid::new_v4()), None).await;
    let cred_id = Uuid::new_v4();
    crate::common::db::query("INSERT INTO credentials (id, entity_id, kind, identifier, status) VALUES ($1, $2, 'access_token', $3, 'active')", r#"INSERT INTO credentials (id, entity_id, kind, identifier, status) VALUES ($1, $2, 'access_token', $3, 'active')"#)
        .bind(cred_id)
        .bind(id)
        .bind(format!("rs-key-{cred_id}"))
        .execute(&pool)
        .await
        .expect("insert credential");
    atom::identity::repo::delete_entity(&pool, id, None)
        .await
        .expect("soft delete entity");
    assert!(atom::identity::repo::get_entity(&pool, id).await.is_err());

    atom::identity::repo::restore_entity(&pool, id, None)
        .await
        .expect("restore entity");

    // Visible and active again, tombstone cleared.
    let entity = atom::identity::repo::get_entity(&pool, id)
        .await
        .expect("entity readable after restore");
    assert_eq!(entity.id, id);
    let (status, deleted_at, deleted_by): (
        String,
        Option<chrono::DateTime<chrono::Utc>>,
        Option<Uuid>,
    ) = crate::common::db::query_as(
        "SELECT status, deleted_at, deleted_by FROM entities WHERE id = $1",
        r#"SELECT status, deleted_at, deleted_by FROM entities WHERE id = $1"#,
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .expect("entity row");
    assert_eq!(status, "active", "restore must reactivate the entity");
    assert!(deleted_at.is_none(), "tombstone must be cleared");
    assert!(deleted_by.is_none(), "deleted_by must be cleared");

    // Credentials revoked on delete are NOT reinstated — re-auth is required.
    let cred_status: String = crate::common::db::query_scalar(
        "SELECT status FROM credentials WHERE id = $1",
        r#"SELECT status FROM credentials WHERE id = $1"#,
    )
    .bind(cred_id)
    .fetch_one(&pool)
    .await
    .expect("credential");
    assert_eq!(
        cred_status, "revoked",
        "restore must not silently reinstate revoked credentials"
    );
}

#[tokio::test]
#[ignore]
async fn restore_entity_is_blocked_when_name_was_re_taken() {
    let pool = common::pool().await;
    let name = format!("rs-collide-{}", Uuid::new_v4());
    let first = make_entity(&pool, &name, None).await;
    atom::identity::repo::delete_entity(&pool, first, None)
        .await
        .expect("delete first");
    // A live entity re-takes the freed name during the retention window.
    let _second = make_entity(&pool, &name, None).await;

    let err = atom::identity::repo::restore_entity(&pool, first, None)
        .await
        .expect_err("restore must fail on name collision");
    assert!(
        matches!(err, AppError::Conflict(_)),
        "expected conflict, got {err:?}"
    );
    // First entity stays tombstoned (atomic rollback).
    assert!(atom::identity::repo::get_entity(&pool, first)
        .await
        .is_err());
}

#[tokio::test]
#[ignore]
async fn restore_entity_is_blocked_while_tenant_is_soft_deleted() {
    let pool = common::pool().await;
    let tenant_id = make_tenant(&pool, &format!("rs-ten-{}", Uuid::new_v4())).await;
    let id = make_entity(
        &pool,
        &format!("rs-child-{}", Uuid::new_v4()),
        Some(tenant_id),
    )
    .await;

    atom::identity::repo::delete_entity(&pool, id, None)
        .await
        .expect("delete entity");
    atom::tenants::repo::soft_delete_tenant(&pool, tenant_id, None)
        .await
        .expect("delete tenant");

    let err = atom::identity::repo::restore_entity(&pool, id, None)
        .await
        .expect_err("restore must fail under a soft-deleted tenant");
    assert!(
        matches!(err, AppError::Conflict(_)),
        "expected conflict, got {err:?}"
    );
}

#[tokio::test]
#[ignore]
async fn restore_missing_entity_is_not_found() {
    let pool = common::pool().await;
    let err = atom::identity::repo::restore_entity(&pool, Uuid::new_v4(), None)
        .await
        .expect_err("restoring an unknown id must fail");
    assert!(
        matches!(err, AppError::NotFound(_)),
        "expected not found, got {err:?}"
    );
}

#[tokio::test]
#[ignore]
async fn restore_already_live_entity_is_not_found() {
    let pool = common::pool().await;
    let id = make_entity(&pool, &format!("rs-live-{}", Uuid::new_v4()), None).await;
    // Never deleted — there is no tombstone to reverse.
    let err = atom::identity::repo::restore_entity(&pool, id, None)
        .await
        .expect_err("restoring a live entity must fail");
    assert!(
        matches!(err, AppError::NotFound(_)),
        "expected not found, got {err:?}"
    );
}

#[tokio::test]
#[ignore]
async fn restore_group_makes_it_readable_again() {
    let pool = common::pool().await;
    let group_id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO principal_groups (id, name) VALUES ($1, $2)",
        r#"INSERT INTO principal_groups (id, name) VALUES ($1, $2)"#,
    )
    .bind(group_id)
    .bind(format!("rs-grp-{group_id}"))
    .execute(&pool)
    .await
    .expect("insert group");

    atom::identity::repo::delete_group(&pool, group_id, None)
        .await
        .expect("delete group");
    assert!(atom::identity::repo::get_group(&pool, group_id)
        .await
        .is_err());

    atom::identity::repo::restore_group(&pool, group_id, None)
        .await
        .expect("restore group");
    assert!(
        atom::identity::repo::get_group(&pool, group_id)
            .await
            .is_ok(),
        "group must be readable after restore"
    );
}

#[tokio::test]
#[ignore]
async fn restore_tenant_reactivates_and_unhides_children() {
    let pool = common::pool().await;
    let tenant_id = make_tenant(&pool, &format!("rs-rt-{}", Uuid::new_v4())).await;
    let child = make_entity(
        &pool,
        &format!("rs-rt-child-{}", Uuid::new_v4()),
        Some(tenant_id),
    )
    .await;
    let api_key_id = Uuid::new_v4();
    crate::common::db::query("INSERT INTO credentials (id, entity_id, kind, identifier, status) VALUES ($1, $2, 'access_token', $3, 'active')", r#"INSERT INTO credentials (id, entity_id, kind, identifier, status) VALUES ($1, $2, 'access_token', $3, 'active')"#)
        .bind(api_key_id)
        .bind(child)
        .bind(format!("rs-rt-key-{api_key_id}"))
        .execute(&pool)
        .await
        .expect("insert api credential");
    let issuer_id = common::pki::insert_bare_tenant_authority(&pool, tenant_id).await;
    let cert_id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO credentials (id, entity_id, kind, identifier, issuer_id, status)
         VALUES ($1, $2, 'certificate', $3, $4, 'active')",
        r#"INSERT INTO credentials (id, entity_id, kind, identifier, issuer_id, status)
         VALUES ($1, $2, 'certificate', $3, $4, 'active')"#,
    )
    .bind(cert_id)
    .bind(child)
    .bind(format!("{:032x}", cert_id.as_u128()))
    .bind(issuer_id)
    .execute(&pool)
    .await
    .expect("insert certificate credential");

    atom::tenants::repo::soft_delete_tenant(&pool, tenant_id, None)
        .await
        .expect("delete tenant");
    // Child was never individually tombstoned, only hidden via the tenant.
    assert!(atom::tenants::repo::get_tenant(&pool, tenant_id)
        .await
        .is_err());

    let restored = atom::tenants::repo::restore_tenant(&pool, tenant_id, None)
        .await
        .expect("restore tenant");
    assert_eq!(restored.id, tenant_id);

    let (status, deleted_at): (String, Option<chrono::DateTime<chrono::Utc>>) =
        crate::common::db::query_as(
            "SELECT status, deleted_at FROM tenants WHERE id = $1",
            r#"SELECT status, deleted_at FROM tenants WHERE id = $1"#,
        )
        .bind(tenant_id)
        .fetch_one(&pool)
        .await
        .expect("tenant row");
    assert_eq!(status, "active", "restore must reactivate the tenant");
    assert!(deleted_at.is_none(), "tombstone must be cleared");

    // Child is visible again now that the tenant is live.
    assert!(
        atom::identity::repo::get_entity(&pool, child).await.is_ok(),
        "child entity must reappear once its tenant is restored"
    );

    // The non-certificate credential is reactivated (existing API key works
    // again) and its revocation marker is cleared, so the tenant is operational.
    let (api_status, api_metadata): (String, serde_json::Value) = crate::common::db::query_as(
        "SELECT status, metadata FROM credentials WHERE id = $1",
        r#"SELECT status, metadata FROM credentials WHERE id = $1"#,
    )
    .bind(api_key_id)
    .fetch_one(&pool)
    .await
    .expect("api credential");
    assert_eq!(
        api_status, "active",
        "restore must reactivate child API keys"
    );
    assert!(
        api_metadata.get("revocation_reason").is_none(),
        "restore must clear the tenant_deleted marker"
    );

    // The certificate stays revoked — its revocation is published via the CRL
    // and must not be silently undone; re-issue is required.
    let cert_status: String = crate::common::db::query_scalar(
        "SELECT status FROM credentials WHERE id = $1",
        r#"SELECT status FROM credentials WHERE id = $1"#,
    )
    .bind(cert_id)
    .fetch_one(&pool)
    .await
    .expect("certificate credential");
    assert_eq!(
        cert_status, "revoked",
        "restore must not reinstate revoked certificates"
    );
}

#[tokio::test]
#[ignore]
async fn purge_entity_physically_removes_a_tombstoned_row_and_cascades() {
    let pool = common::pool().await;
    let id = make_entity(&pool, &format!("pg-entity-{}", Uuid::new_v4()), None).await;
    let cred_id = Uuid::new_v4();
    crate::common::db::query("INSERT INTO credentials (id, entity_id, kind, identifier, status) VALUES ($1, $2, 'access_token', $3, 'active')", r#"INSERT INTO credentials (id, entity_id, kind, identifier, status) VALUES ($1, $2, 'access_token', $3, 'active')"#)
        .bind(cred_id)
        .bind(id)
        .bind(format!("pg-key-{cred_id}"))
        .execute(&pool)
        .await
        .expect("insert credential");
    crate::common::db::query(
        "INSERT INTO pki_enrollment_rate_windows
         (scope_kind, scope_id, window_start, request_count)
         VALUES ('entity', $1, now(), 1)",
        r#"INSERT INTO pki_enrollment_rate_windows
         (scope_kind, scope_id, window_start, request_count)
         VALUES ('entity', $1, now(), 1)"#,
    )
    .bind(id)
    .execute(&pool)
    .await
    .expect("insert enrollment rate window");

    atom::identity::repo::delete_entity(&pool, id, None)
        .await
        .expect("soft delete entity");
    atom::identity::repo::purge_entity(&pool, id)
        .await
        .expect("purge entity");

    // Row and its cascaded credential are physically gone.
    let entity_exists: Option<Uuid> = crate::common::db::query_scalar(
        "SELECT id FROM entities WHERE id = $1",
        r#"SELECT id FROM entities WHERE id = $1"#,
    )
    .bind(id)
    .fetch_optional(&pool)
    .await
    .expect("entity lookup");
    assert!(entity_exists.is_none(), "purged entity row must be removed");
    let cred_exists: Option<Uuid> = crate::common::db::query_scalar(
        "SELECT id FROM credentials WHERE id = $1",
        r#"SELECT id FROM credentials WHERE id = $1"#,
    )
    .bind(cred_id)
    .fetch_optional(&pool)
    .await
    .expect("credential lookup");
    assert!(cred_exists.is_none(), "FK cascade must drop credentials");
    let rate_window_exists: bool = crate::common::db::query_scalar(
        "SELECT EXISTS(
            SELECT 1 FROM pki_enrollment_rate_windows
            WHERE scope_kind = 'entity' AND scope_id = $1
         )",
        r#"SELECT EXISTS(
            SELECT 1 FROM pki_enrollment_rate_windows
            WHERE scope_kind = 'entity' AND scope_id = $1
         )"#,
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .expect("rate window lookup");
    assert!(
        !rate_window_exists,
        "purge must drop the entity's durable enrollment counter"
    );
}

#[tokio::test]
#[ignore]
async fn purge_requires_a_prior_soft_delete() {
    let pool = common::pool().await;
    let id = make_entity(&pool, &format!("pg-live-{}", Uuid::new_v4()), None).await;
    // Live row — no tombstone, so purge must refuse rather than hard-delete.
    let err = atom::identity::repo::purge_entity(&pool, id)
        .await
        .expect_err("purging a live entity must fail");
    assert!(
        matches!(err, AppError::NotFound(_)),
        "expected not found, got {err:?}"
    );
    assert!(
        atom::identity::repo::get_entity(&pool, id).await.is_ok(),
        "the live entity must survive a refused purge"
    );
}

#[tokio::test]
#[ignore]
async fn tenant_restore_does_not_undo_an_explicit_credential_revocation() {
    let pool = common::pool().await;
    let tenant_id = make_tenant(&pool, &format!("tr-expl-{}", Uuid::new_v4())).await;
    let child = make_entity(
        &pool,
        &format!("tr-expl-child-{}", Uuid::new_v4()),
        Some(tenant_id),
    )
    .await;
    let cred_id = Uuid::new_v4();
    crate::common::db::query("INSERT INTO credentials (id, entity_id, kind, identifier, status) VALUES ($1, $2, 'access_token', $3, 'active')", r#"INSERT INTO credentials (id, entity_id, kind, identifier, status) VALUES ($1, $2, 'access_token', $3, 'active')"#)
        .bind(cred_id)
        .bind(child)
        .bind(format!("tr-expl-key-{cred_id}"))
        .execute(&pool)
        .await
        .expect("insert credential");

    // Tenant delete marks the credential tenant_deleted; an admin then explicitly
    // revokes it, which must overwrite that provenance.
    atom::tenants::repo::soft_delete_tenant(&pool, tenant_id, None)
        .await
        .expect("soft delete tenant");
    atom::identity::service::revoke_credential(&pool, child, cred_id)
        .await
        .expect("explicit revoke");

    atom::tenants::repo::restore_tenant(&pool, tenant_id, None)
        .await
        .expect("restore tenant");

    let (status, reason): (String, Option<String>) = crate::common::db::query_as(
        "SELECT status, metadata->>'revocation_reason' FROM credentials WHERE id = $1",
        r#"SELECT status, metadata->>'revocation_reason' FROM credentials WHERE id = $1"#,
    )
    .bind(cred_id)
    .fetch_one(&pool)
    .await
    .expect("credential row");
    assert_eq!(
        status, "revoked",
        "an explicitly revoked credential must stay revoked after tenant restore"
    );
    assert_eq!(reason.as_deref(), Some("manual"));
}

#[tokio::test]
#[ignore]
async fn tenant_restore_does_not_reactivate_credentials_of_a_deleted_child() {
    let pool = common::pool().await;
    let tenant_id = make_tenant(&pool, &format!("tr-del-{}", Uuid::new_v4())).await;
    let child = make_entity(
        &pool,
        &format!("tr-del-child-{}", Uuid::new_v4()),
        Some(tenant_id),
    )
    .await;
    let cred_id = Uuid::new_v4();
    crate::common::db::query("INSERT INTO credentials (id, entity_id, kind, identifier, status) VALUES ($1, $2, 'access_token', $3, 'active')", r#"INSERT INTO credentials (id, entity_id, kind, identifier, status) VALUES ($1, $2, 'access_token', $3, 'active')"#)
        .bind(cred_id)
        .bind(child)
        .bind(format!("tr-del-key-{cred_id}"))
        .execute(&pool)
        .await
        .expect("insert credential");

    // Tenant delete revokes the credential, then the child is individually
    // deleted. Restoring the tenant must NOT reactivate a deleted child's
    // credentials — restoreEntity (with reissue) is required for that.
    atom::tenants::repo::soft_delete_tenant(&pool, tenant_id, None)
        .await
        .expect("soft delete tenant");
    atom::identity::repo::delete_entity(&pool, child, None)
        .await
        .expect("delete child entity");

    atom::tenants::repo::restore_tenant(&pool, tenant_id, None)
        .await
        .expect("restore tenant");

    let status: String = crate::common::db::query_scalar(
        "SELECT status FROM credentials WHERE id = $1",
        r#"SELECT status FROM credentials WHERE id = $1"#,
    )
    .bind(cred_id)
    .fetch_one(&pool)
    .await
    .expect("credential row");
    assert_eq!(
        status, "revoked",
        "a deleted child's credential must not be reactivated by tenant restore"
    );
    let child_deleted: Option<chrono::DateTime<chrono::Utc>> = crate::common::db::query_scalar(
        "SELECT deleted_at FROM entities WHERE id = $1",
        r#"SELECT deleted_at FROM entities WHERE id = $1"#,
    )
    .bind(child)
    .fetch_one(&pool)
    .await
    .expect("child row");
    assert!(
        child_deleted.is_some(),
        "the individually deleted child stays tombstoned"
    );
}
