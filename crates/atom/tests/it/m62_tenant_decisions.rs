//! Who decides on a tenant (`ATOM_TENANT_DECISIONS`): Atom's engine, Atom's
//! engine with Neutron compared beside it, or Neutron from Atom's Cedar
//! rules. PostgreSQL only, as Neutron apps are.

use atom::authz::neutron::{set_tenant_decisions, tenant_decisions};
use atom::config::TenantDecisions;
use atom::db::{Database, DatabaseKind};
use atom::models::policy::AuthzRequest;
use atom::models::tenant::CreateTenant;
use atom::tenants::repo::create_tenant;
use serde_json::json;
use uuid::Uuid;

use crate::common::db::query;

async fn person(pool: &Database) -> Uuid {
    let id = Uuid::new_v4();
    query(
        "INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')",
        "",
    )
    .bind(id)
    .bind(format!("m62-{id}"))
    .execute(pool)
    .await
    .expect("person");
    id
}

/// May `who` do `action` on `tenant`, as the request path asks.
async fn may(pool: &Database, who: Uuid, action: &str, tenant: Uuid) -> bool {
    let req = AuthzRequest {
        subject_id: who,
        action: action.into(),
        resource_id: None,
        object_kind: Some("tenant".into()),
        object_id: Some(tenant),
        context: json!({}),
    };
    let auth = atom::auth::AuthContext {
        entity_id: who,
        ..Default::default()
    };
    atom::authz::engine::evaluate(pool, &req, &auth)
        .await
        .expect("evaluate")
        .allowed
}

#[tokio::test]
#[ignore]
async fn neutron_decides_on_tenants_when_asked_to() {
    let pool = crate::common::pool().await;
    if pool.kind() != DatabaseKind::Postgres {
        return;
    }
    let ada = person(&pool).await;
    let tenant = create_tenant(
        &pool,
        CreateTenant {
            id: None,
            name: format!("m62-{}", Uuid::new_v4()),
            alias: None,
            tags: vec![],
            attributes: serde_json::Value::Null,
        },
        Some(ada),
    )
    .await
    .expect("create tenant")
    .id;
    let bob = person(&pool).await;
    query(
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ($1, 'human', $2, ARRAY['member'])",
        "",
    )
    .bind(tenant)
    .bind(bob)
    .execute(&pool)
    .await
    .expect("bob joins");
    let outsider = person(&pool).await;
    let admin = atom::config::ADMIN_ENTITY_ID;

    let callers = [
        ("ada", ada),
        ("bob", bob),
        ("outsider", outsider),
        ("atom-admin", admin),
    ];
    let actions = ["read", "manage", "update", "delete"];
    let table = |pool: Database| async move {
        let mut out = Vec::new();
        for (name, who) in callers {
            for action in actions {
                out.push((name, action, may(&pool, who, action, tenant).await));
            }
        }
        out
    };

    assert_eq!(
        tenant_decisions(),
        TenantDecisions::Shadow,
        "shadow by default"
    );
    let shadow = table(pool.clone()).await;
    set_tenant_decisions(TenantDecisions::Atom);
    let atom = table(pool.clone()).await;
    set_tenant_decisions(TenantDecisions::Neutron);
    let neutron = table(pool.clone()).await;
    set_tenant_decisions(TenantDecisions::Shadow);

    assert_eq!(shadow, atom, "in shadow, Atom's engine still decides");
    let got = |t: &[(&str, &str, bool)], who: &str, action: &str| {
        t.iter()
            .find(|(n, a, _)| *n == who && *a == action)
            .expect("row")
            .2
    };
    // Neutron, from Atom's rules: members read their tenant, its admins and
    // Atom's platform admins manage it, an outsider reaches nothing.
    for (who, read, update) in [
        ("ada", true, true),
        ("bob", true, false),
        ("outsider", false, false),
        ("atom-admin", true, true),
    ] {
        assert_eq!(got(&neutron, who, "read"), read, "{who} reads");
        assert_eq!(
            got(&neutron, who, "manage"),
            update,
            "{who} manages, as Neutron's update"
        );
        // What Neutron is not asked stays with Atom's engine.
        for action in ["update", "delete"] {
            assert_eq!(
                got(&neutron, who, action),
                got(&atom, who, action),
                "{who} {action}s as Atom says"
            );
        }
    }
    // And on what both decide, the two engines agree.
    assert_eq!(atom, neutron, "Atom's engine and Neutron agree on tenants");
}
