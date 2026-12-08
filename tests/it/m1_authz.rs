//! M1 functional/end-to-end authz tests.
//!
//! Verifies the PDP authorises correctly with canonical scope_kind variants
//! (`object_type`, `object`, `object_kind`)
//! evaluate as expected against real database state.
//!
//! Run with:
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m1_authz -- --ignored
//! ```

use crate::common;

use atom::models::enums::{Effect, GrantKind, ScopeKind, SubjectKind};
use atom::models::policy::{AuthzRequest, CreatePolicyBinding};
use common::{admin_id, pool};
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
    .bind(format!("m1-tenant-{id}"))
    .execute(pool)
    .await
    .expect("insert tenant");
    id
}

async fn make_resource(pool: &atom::db::Database, tenant_id: Option<Uuid>, kind: &str) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO resources (id, kind, name, tenant_id) VALUES ($1, $2, $3, $4)",
        r#"INSERT INTO resources (id, kind, name, tenant_id) VALUES ($1, $2, $3, $4)"#,
    )
    .bind(id)
    .bind(kind)
    .bind(format!("m1-res-{id}"))
    .bind(tenant_id)
    .execute(pool)
    .await
    .expect("insert resource");
    id
}

async fn make_active_entity(
    pool: &atom::db::Database,
    tenant_id: Option<Uuid>,
    kind: &str,
) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query("INSERT INTO entities (id, kind, name, tenant_id, status) VALUES ($1, $2, $3, $4, 'active')", r#"INSERT INTO entities (id, kind, name, tenant_id, status) VALUES ($1, $2, $3, $4, 'active')"#)
        .bind(id)
        .bind(kind)
        .bind(format!("m1-ent-{id}"))
        .bind(tenant_id)
        .execute(pool)
        .await
        .expect("insert entity");
    id
}

#[tokio::test]
#[ignore]
async fn admin_platform_binding_authorises() {
    let p = pool().await;
    let resource_id = make_resource(&p, None, "channel").await;

    let req = AuthzRequest {
        subject_id: admin_id(),
        action: "read".into(),
        resource_id: Some(resource_id),
        object_kind: None,
        object_id: None,
        context: json!({}),
    };
    let resp = atom::authz::engine::evaluate_with_ceiling(&p, &req, None)
        .await
        .expect("evaluate");
    assert!(
        resp.allowed,
        "admin's platform binding should authorise read on a channel: {}",
        resp.reason
    );

    let _ = crate::common::db::query(
        "DELETE FROM resources WHERE id = $1",
        r#"DELETE FROM resources WHERE id = $1"#,
    )
    .bind(resource_id)
    .execute(&p)
    .await;
}

#[tokio::test]
#[ignore]
async fn object_type_binding_matches_namespaced_resource_subkind() {
    let p = pool().await;
    let tenant_id = make_tenant(&p).await;
    let entity_id = make_active_entity(&p, Some(tenant_id), "service").await;
    let channel_id = make_resource(&p, Some(tenant_id), "channel").await;
    let other_id = make_resource(&p, Some(tenant_id), "device_config").await;
    let read_cap = read_capability_id(&p).await;

    // Grant read on every channel via object_type=resource:channel.
    let binding = atom::authz::repo::create_policy(
        &p,
        CreatePolicyBinding {
            tenant_id: Some(tenant_id),
            subject_kind: SubjectKind::Entity,
            subject_id: entity_id,
            grant_kind: GrantKind::Capability,
            grant_id: read_cap,
            scope_kind: ScopeKind::ObjectType,
            scope_ref: Some("resource:channel".into()),
            effect: Effect::Allow,
            conditions: json!({}),
        },
    )
    .await
    .expect("create policy");

    // Allowed on the channel.
    let allow_req = AuthzRequest {
        subject_id: entity_id,
        action: "read".into(),
        resource_id: Some(channel_id),
        object_kind: None,
        object_id: None,
        context: json!({}),
    };
    let resp = atom::authz::engine::evaluate_with_ceiling(&p, &allow_req, None)
        .await
        .expect("evaluate channel");
    assert!(resp.allowed, "channel must be allowed: {}", resp.reason);

    // Denied on a non-channel.
    let deny_req = AuthzRequest {
        subject_id: entity_id,
        action: "read".into(),
        resource_id: Some(other_id),
        object_kind: None,
        object_id: None,
        context: json!({}),
    };
    let resp = atom::authz::engine::evaluate_with_ceiling(&p, &deny_req, None)
        .await
        .expect("evaluate device_config");
    assert!(
        !resp.allowed,
        "device_config must NOT be matched by resource:channel: {}",
        resp.reason
    );

    // Cleanup
    let _ = crate::common::db::query(
        "DELETE FROM direct_policies WHERE id = $1",
        r#"DELETE FROM direct_policies WHERE id = $1"#,
    )
    .bind(binding.id)
    .execute(&p)
    .await;
    let _ = crate::common::db::query(
        "DELETE FROM resources WHERE id = ANY($1::uuid[])",
        r#"DELETE FROM resources WHERE id IN (SELECT unhex(value) FROM json_each($1))"#,
    )
    .bind(&[channel_id, other_id][..])
    .execute(&p)
    .await;
    let _ = crate::common::db::query(
        "DELETE FROM entities WHERE id = $1",
        r#"DELETE FROM entities WHERE id = $1"#,
    )
    .bind(entity_id)
    .execute(&p)
    .await;
}

#[tokio::test]
#[ignore]
async fn object_binding_matches_specific_resource_uuid() {
    let p = pool().await;
    let entity_id = make_active_entity(&p, None, "service").await;
    let resource_id = make_resource(&p, None, "channel").await;
    let other_id = make_resource(&p, None, "channel").await;
    let read_cap = read_capability_id(&p).await;

    let binding = atom::authz::repo::create_policy(
        &p,
        CreatePolicyBinding {
            tenant_id: None,
            subject_kind: SubjectKind::Entity,
            subject_id: entity_id,
            grant_kind: GrantKind::Capability,
            grant_id: read_cap,
            scope_kind: ScopeKind::Object,
            scope_ref: Some(resource_id.to_string()),
            effect: Effect::Allow,
            conditions: json!({}),
        },
    )
    .await
    .expect("create policy");

    let allow = AuthzRequest {
        subject_id: entity_id,
        action: "read".into(),
        resource_id: Some(resource_id),
        object_kind: None,
        object_id: None,
        context: json!({}),
    };
    assert!(
        atom::authz::engine::evaluate_with_ceiling(&p, &allow, None)
            .await
            .expect("evaluate")
            .allowed
    );

    let deny = AuthzRequest {
        subject_id: entity_id,
        action: "read".into(),
        resource_id: Some(other_id),
        object_kind: None,
        object_id: None,
        context: json!({}),
    };
    assert!(
        !atom::authz::engine::evaluate_with_ceiling(&p, &deny, None)
            .await
            .expect("evaluate")
            .allowed
    );

    let _ = crate::common::db::query(
        "DELETE FROM direct_policies WHERE id = $1",
        r#"DELETE FROM direct_policies WHERE id = $1"#,
    )
    .bind(binding.id)
    .execute(&p)
    .await;
    let _ = crate::common::db::query(
        "DELETE FROM resources WHERE id = ANY($1::uuid[])",
        r#"DELETE FROM resources WHERE id IN (SELECT unhex(value) FROM json_each($1))"#,
    )
    .bind(&[resource_id, other_id][..])
    .execute(&p)
    .await;
    let _ = crate::common::db::query(
        "DELETE FROM entities WHERE id = $1",
        r#"DELETE FROM entities WHERE id = $1"#,
    )
    .bind(entity_id)
    .execute(&p)
    .await;
}

#[tokio::test]
#[ignore]
async fn object_kind_binding_matches_every_resource_kind() {
    let p = pool().await;
    let tenant_id = make_tenant(&p).await;
    let entity_id = make_active_entity(&p, Some(tenant_id), "service").await;
    let chan = make_resource(&p, Some(tenant_id), "channel").await;
    let cfg = make_resource(&p, Some(tenant_id), "rule").await;
    let read_cap = read_capability_id(&p).await;

    let binding = atom::authz::repo::create_policy(
        &p,
        CreatePolicyBinding {
            tenant_id: Some(tenant_id),
            subject_kind: SubjectKind::Entity,
            subject_id: entity_id,
            grant_kind: GrantKind::Capability,
            grant_id: read_cap,
            scope_kind: ScopeKind::ObjectKind,
            scope_ref: Some("resource".into()),
            effect: Effect::Allow,
            conditions: json!({}),
        },
    )
    .await
    .expect("create policy");

    for r in [chan, cfg] {
        let req = AuthzRequest {
            subject_id: entity_id,
            action: "read".into(),
            resource_id: Some(r),
            object_kind: None,
            object_id: None,
            context: json!({}),
        };
        let resp = atom::authz::engine::evaluate_with_ceiling(&p, &req, None)
            .await
            .expect("evaluate");
        assert!(
            resp.allowed,
            "object_kind=resource should match every resource kind, got {}",
            resp.reason
        );
    }

    let _ = crate::common::db::query(
        "DELETE FROM direct_policies WHERE id = $1",
        r#"DELETE FROM direct_policies WHERE id = $1"#,
    )
    .bind(binding.id)
    .execute(&p)
    .await;
    let _ = crate::common::db::query(
        "DELETE FROM resources WHERE id = ANY($1::uuid[])",
        r#"DELETE FROM resources WHERE id IN (SELECT unhex(value) FROM json_each($1))"#,
    )
    .bind(&[chan, cfg][..])
    .execute(&p)
    .await;
    let _ = crate::common::db::query(
        "DELETE FROM entities WHERE id = $1",
        r#"DELETE FROM entities WHERE id = $1"#,
    )
    .bind(entity_id)
    .execute(&p)
    .await;
}
