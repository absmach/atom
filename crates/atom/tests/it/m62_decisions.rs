//! Who decides on a tenant (`ATOM_DECISIONS`): Atom's engine, Atom's
//! engine with Neutron compared beside it, or Neutron from Atom's Cedar
//! rules. PostgreSQL only, as Neutron apps are.

use atom::authz::neutron::{decisions, set_decisions};
use atom::config::Decisions;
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

    assert_eq!(decisions(), Decisions::Shadow, "shadow by default");
    let shadow = table(pool.clone()).await;
    set_decisions(Decisions::Atom);
    let atom = table(pool.clone()).await;
    set_decisions(Decisions::Neutron);
    let neutron = table(pool.clone()).await;
    set_decisions(Decisions::Shadow);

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

async fn caller_in(pool: &Database, kind: &str, tenant: Uuid) -> Uuid {
    let id = Uuid::new_v4();
    query(
        "INSERT INTO entities (id, kind, name, status, tenant_id) VALUES ($1, $2, $3, 'active', $4)",
        "",
    )
    .bind(id)
    .bind(kind)
    .bind(format!("m62-{kind}-{id}"))
    .bind(tenant)
    .execute(pool)
    .await
    .expect("caller");
    id
}

/// The answers to every question Atom now also asks Neutron, for each caller.
async fn answers(
    pool: &Database,
    callers: &[(&'static str, Uuid)],
    tenant: Uuid,
    targets: &[(&'static str, Uuid)],
) -> Vec<(&'static str, String, bool)> {
    use atom::auth::{has_capability_in_scope, AuthContext, Scope};
    use atom::authz::neutron::{gate, require, Check};
    let mut out = Vec::new();
    for (name, who) in callers {
        let auth = AuthContext {
            entity_id: *who,
            ..Default::default()
        };
        for (target, id) in targets {
            for action in ["read", "manage"] {
                // Atom's API lets a caller read itself before asking its
                // engine, which says no; Neutron's rules say yes. Same answer.
                if who == id && action == "read" {
                    continue;
                }
                let req = AuthzRequest {
                    subject_id: *who,
                    action: action.into(),
                    resource_id: None,
                    object_kind: Some("entity".into()),
                    object_id: Some(*id),
                    context: json!({}),
                };
                let allowed = atom::authz::engine::evaluate(pool, &req, &auth)
                    .await
                    .expect("evaluate")
                    .allowed;
                out.push((*name, format!("{action} {target}"), allowed));
            }
            // As credential management asks, for another caller's credentials.
            if who != id {
                let atom = has_capability_in_scope(pool, &auth, "manage", Scope::Object(*id))
                    .await
                    .unwrap()
                    || has_capability_in_scope(pool, &auth, "manage", Scope::Tenant(tenant))
                        .await
                        .unwrap();
                let kind: String = sqlx::query_scalar("SELECT kind FROM entities WHERE id = $1")
                    .bind(*id)
                    .fetch_one(pool.as_postgres())
                    .await
                    .expect("kind");
                let model = atom::authz::neutron::caller_model(&kind).expect("caller model");
                let check = Check {
                    kind: "credential",
                    subject: *who,
                    model,
                    id: *id,
                    tenant: Some(tenant),
                    action: "manage_credentials",
                };
                let allowed = gate(pool, &auth, check, atom).await.unwrap();
                out.push((*name, format!("credentials of {target}"), allowed));
            }
        }
        let members = require(
            pool,
            &auth,
            &[
                ("manage", Scope::Tenant(tenant)),
                ("policy.manage", Scope::Tenant(tenant)),
            ],
            Check::members(&auth, tenant),
        )
        .await
        .is_ok();
        out.push((*name, "manage members".into(), members));
    }
    out
}

#[tokio::test]
#[ignore]
async fn neutron_decides_on_callers_members_and_credentials() {
    let pool = crate::common::pool().await;
    if pool.kind() != DatabaseKind::Postgres {
        return;
    }
    let ada = caller_in_tenantless(&pool).await;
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
    query("UPDATE entities SET tenant_id = $1 WHERE id = $2", "")
        .bind(tenant)
        .bind(ada)
        .execute(&pool)
        .await
        .expect("ada's tenant");
    let bob = caller_in(&pool, "human", tenant).await;
    query(
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ($1, 'human', $2, ARRAY['member'])",
        "",
    )
    .bind(tenant)
    .bind(bob)
    .execute(&pool)
    .await
    .expect("bob joins");
    let device = caller_in(&pool, "device", tenant).await;
    // An agent, a member of the tenant like bob.
    let agent = caller_in(&pool, "agent", tenant).await;
    query(
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ($1, 'agent', $2, ARRAY['member'])",
        "",
    )
    .bind(tenant)
    .bind(agent)
    .execute(&pool)
    .await
    .expect("agent joins");
    let outsider = person(&pool).await;
    let callers = [
        ("ada", ada),
        ("bob", bob),
        ("agent", agent),
        ("outsider", outsider),
        ("atom-admin", atom::config::ADMIN_ENTITY_ID),
    ];
    let ada_target = ("ada", ada);
    let targets = [
        ("bob", bob),
        ("device", device),
        ("agent", agent),
        ada_target,
    ];

    set_decisions(Decisions::Atom);
    let atom = answers(&pool, &callers, tenant, &targets).await;
    set_decisions(Decisions::Neutron);
    let neutron = answers(&pool, &callers, tenant, &targets).await;
    set_decisions(Decisions::Shadow);
    let shadow = answers(&pool, &callers, tenant, &targets).await;

    assert_eq!(shadow, atom, "in shadow, Atom's engine still decides");
    let differ: Vec<_> = atom
        .iter()
        .zip(&neutron)
        .filter(|(a, n)| a.2 != n.2)
        .map(|(a, n)| format!("{} {}: atom {}, neutron {}", a.0, a.1, a.2, n.2))
        .collect();
    assert!(
        differ.is_empty(),
        "the engines disagree:\n{}",
        differ.join("\n")
    );

    // Seeing a tenant's people is a role of its own, `directory`, which only
    // the app's rules know: given it, Bob reads Ada when Neutron decides.
    query("UPDATE tenant_memberships SET roles = ARRAY['member', 'directory'] WHERE tenant_id = $1 AND principal_id = $2", "")
        .bind(tenant)
        .bind(bob)
        .execute(&pool)
        .await
        .expect("bob looks people up");
    let reads_ada = |mode| {
        let pool = pool.clone();
        async move {
            set_decisions(mode);
            let req = AuthzRequest {
                subject_id: bob,
                action: "read".into(),
                resource_id: None,
                object_kind: Some("entity".into()),
                object_id: Some(ada),
                context: json!({}),
            };
            let auth = atom::auth::AuthContext {
                entity_id: bob,
                ..Default::default()
            };
            let allowed = atom::authz::engine::evaluate(&pool, &req, &auth)
                .await
                .expect("evaluate")
                .allowed;
            set_decisions(Decisions::Shadow);
            allowed
        }
    };
    assert!(reads_ada(Decisions::Neutron).await);
    assert!(
        !reads_ada(Decisions::Atom).await,
        "Atom's engine has no such role"
    );
}

async fn caller_in_tenantless(pool: &Database) -> Uuid {
    person(pool).await
}
