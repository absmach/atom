//! M7 integration tests — audit tenanting and hot-path persistence policy.
//!
//! Run with:
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m7_audit -- --ignored
//! ```

use crate::common;

use atom::{
    audit,
    config::AuditPolicyConfig,
    models::{enums::AuditOutcome, tenant::CreateTenant},
};
use common::pool;
use serde_json::json;
use uuid::Uuid;

async fn tenant(pool: &atom::db::Database) -> Uuid {
    atom::tenants::repo::create_tenant(
        pool,
        CreateTenant {
            id: None,
            name: format!("m7-{}", Uuid::new_v4()),
            alias: None,
            tags: vec![],
            attributes: serde_json::Value::Null,
        },
        None,
    )
    .await
    .expect("create tenant")
    .id
}

async fn human(pool: &atom::db::Database, tenant_id: Option<Uuid>) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query("INSERT INTO entities (id, kind, name, tenant_id, status) VALUES ($1, 'human', $2, $3, 'active')", r#"INSERT INTO entities (id, kind, name, tenant_id, status) VALUES ($1, 'human', $2, $3, 'active')"#)
        .bind(id)
        .bind(format!("m7-human-{id}"))
        .bind(tenant_id)
        .execute(pool)
        .await
        .expect("insert human");
    id
}

#[tokio::test]
#[ignore]
async fn audit_write_persists_tenant_id() {
    let p = pool().await;
    let t = tenant(&p).await;
    let e = human(&p, Some(t)).await;

    audit::write(
        &p,
        false,
        audit::AuditEvent {
            actor_entity_id: Some(e),
            tenant_id: Some(t),
            target_kind: Some("entity"),
            target_id: Some(e),
            event: "m7.test",
            outcome: AuditOutcome::Allow,
            details: json!({"ok": true}),
        },
    )
    .await;

    let stored: Uuid = crate::common::db::query_scalar("SELECT tenant_id FROM audit_logs WHERE target_kind = 'entity' AND target_id = $1 AND event = 'm7.test' ORDER BY created_at DESC LIMIT 1", r#"SELECT tenant_id FROM audit_logs WHERE target_kind = 'entity' AND target_id = $1 AND event = 'm7.test' ORDER BY created_at DESC LIMIT 1"#)
    .bind(e)
    .fetch_one(&p)
    .await
    .expect("audit tenant id");
    assert_eq!(stored, t);
}

#[tokio::test]
#[ignore]
async fn hot_path_allow_skips_db_audit_by_default() {
    let p = pool().await;
    let entity_id = human(&p, None).await;

    audit::write_hot_path(
        &p,
        AuditPolicyConfig::default(),
        false,
        audit::HotPathAuditKind::AuthLogin,
        audit::AuditEvent {
            actor_entity_id: Some(entity_id),
            tenant_id: None,
            target_kind: Some("entity"),
            target_id: Some(entity_id),
            event: "auth.login",
            outcome: AuditOutcome::Allow,
            details: json!({"identifier": format!("m7-human-{entity_id}")}),
        },
    )
    .await;

    let details: Option<serde_json::Value> = crate::common::db::query_scalar("SELECT details FROM audit_logs WHERE actor_entity_id = $1 AND target_kind = 'entity' AND target_id = $1 AND event = 'auth.login' AND outcome = 'allow' ORDER BY created_at DESC LIMIT 1", r#"SELECT details FROM audit_logs WHERE actor_entity_id = $1 AND target_kind = 'entity' AND target_id = $1 AND event = 'auth.login' AND outcome = 'allow' ORDER BY created_at DESC LIMIT 1"#)
    .bind(entity_id)
    .fetch_optional(&p)
    .await
    .expect("login audit lookup");
    assert!(details.is_none());
}

#[tokio::test]
#[ignore]
async fn hot_path_deny_keeps_db_audit_by_default() {
    let p = pool().await;
    let entity_id = human(&p, None).await;

    audit::write_hot_path(
        &p,
        AuditPolicyConfig::default(),
        false,
        audit::HotPathAuditKind::AuthzCheck,
        audit::AuditEvent {
            actor_entity_id: Some(entity_id),
            tenant_id: None,
            target_kind: Some("resource"),
            target_id: None,
            event: "authz.check",
            outcome: AuditOutcome::Deny,
            details: json!({"action": "publish", "reason": "no matching allow policy"}),
        },
    )
    .await;

    let details: serde_json::Value = crate::common::db::query_scalar("SELECT details FROM audit_logs WHERE actor_entity_id = $1 AND target_kind = 'resource' AND event = 'authz.check' AND outcome = 'deny' ORDER BY created_at DESC LIMIT 1", r#"SELECT details FROM audit_logs WHERE actor_entity_id = $1 AND target_kind = 'resource' AND event = 'authz.check' AND outcome = 'deny' ORDER BY created_at DESC LIMIT 1"#)
    .bind(entity_id)
    .fetch_one(&p)
    .await
    .expect("deny audit");
    assert_eq!(details["reason"], json!("no matching allow policy"));
}

#[tokio::test]
#[ignore]
async fn hot_path_allow_db_audit_can_be_enabled() {
    let p = pool().await;
    let entity_id = human(&p, None).await;

    audit::write_hot_path(
        &p,
        AuditPolicyConfig {
            hot_path_allow_db_enabled: true,
        },
        false,
        audit::HotPathAuditKind::AuthLogin,
        audit::AuditEvent {
            actor_entity_id: Some(entity_id),
            tenant_id: None,
            target_kind: Some("entity"),
            target_id: Some(entity_id),
            event: "auth.login",
            outcome: AuditOutcome::Allow,
            details: json!({"identifier": format!("m7-human-{entity_id}")}),
        },
    )
    .await;

    let details: serde_json::Value = crate::common::db::query_scalar("SELECT details FROM audit_logs WHERE actor_entity_id = $1 AND target_kind = 'entity' AND target_id = $1 AND event = 'auth.login' AND outcome = 'allow' ORDER BY created_at DESC LIMIT 1", r#"SELECT details FROM audit_logs WHERE actor_entity_id = $1 AND target_kind = 'entity' AND target_id = $1 AND event = 'auth.login' AND outcome = 'allow' ORDER BY created_at DESC LIMIT 1"#)
    .bind(entity_id)
    .fetch_one(&p)
    .await
    .expect("login audit");
    assert_eq!(
        details["identifier"],
        json!(format!("m7-human-{entity_id}"))
    );
}

/// A tenant's audit is for whoever may update the tenant (its admins), asked
/// of the app's rules: a member holding no role is refused, and an admin
/// reads only the tenants it administers.
#[tokio::test]
#[ignore]
async fn tenant_admins_read_their_tenants_audit() {
    use async_graphql::Request;
    use atom::{auth::AuthContext, graphql::build_schema};

    let pool = pool().await;
    let schema = build_schema(common::pki::graphql_state(
        pool.clone(),
        atom::config::Config::for_tests(),
    ));
    let mine = tenant(&pool).await;
    let theirs = tenant(&pool).await;
    let person = |name: &'static str| {
        let pool = pool.clone();
        async move {
            let id = Uuid::new_v4();
            common::db::query_shared(
                "INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')",
            )
            .bind(id)
            .bind(format!("m7-{name}-{id}"))
            .execute(&pool)
            .await
            .expect("insert person");
            id
        }
    };
    let admin = person("admin").await;
    common::make_tenant_admin(&pool, admin, mine).await;
    let member = person("member").await;
    common::make_tenant_member(&pool, member, mine).await;

    let audit = |caller: Uuid, tenant: Uuid| {
        let schema = schema.clone();
        async move {
            schema
                .execute(
                    Request::new(format!(
                        "{{ auditLogs(tenantId: \"{tenant}\") {{ total }} }}"
                    ))
                    .data(AuthContext {
                        entity_id: caller,
                        ..Default::default()
                    }),
                )
                .await
        }
    };
    assert!(audit(admin, mine).await.errors.is_empty());
    assert!(!audit(admin, theirs).await.errors.is_empty());
    assert!(!audit(member, mine).await.errors.is_empty());
}
