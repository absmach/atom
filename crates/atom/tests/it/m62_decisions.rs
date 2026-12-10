//! Proton decides on tenants, callers, members and credentials from Atom's
//! Cedar rules. On PostgreSQL and SQLite.

use atom::db::Database;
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
        "INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')",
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
async fn proton_decides_on_tenants() {
    let pool = crate::common::pool().await;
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
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ($1, 'human', $2, json_array('member'))",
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
    let actions = ["read", "manage"];
    let table = |pool: Database| async move {
        let mut out = Vec::new();
        for (name, who) in callers {
            for action in actions {
                out.push((name, action, may(&pool, who, action, tenant).await));
            }
        }
        out
    };

    let proton = table(pool.clone()).await;

    let got = |t: &[(&str, &str, bool)], who: &str, action: &str| {
        t.iter()
            .find(|(n, a, _)| *n == who && *a == action)
            .expect("row")
            .2
    };
    // Proton, from Atom's rules: members read their tenant, its admins and
    // Atom's platform admins manage it, an outsider reaches nothing.
    for (who, read, update) in [
        ("ada", true, true),
        ("bob", true, false),
        ("outsider", false, false),
        ("atom-admin", true, true),
    ] {
        assert_eq!(got(&proton, who, "read"), read, "{who} reads");
        assert_eq!(
            got(&proton, who, "manage"),
            update,
            "{who} manages, as Proton's update"
        );
    }
}

async fn caller_in(pool: &Database, kind: &str, tenant: Uuid) -> Uuid {
    let id = Uuid::new_v4();
    query(
        "INSERT INTO entities (id, kind, name, status, tenant_id) VALUES ($1, $2, $3, 'active', $4)",
        "INSERT INTO entities (id, kind, name, status, tenant_id) VALUES ($1, $2, $3, 'active', $4)",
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

/// The answers to every question Atom now also asks Proton, for each caller.
async fn answers(
    pool: &Database,
    callers: &[(&'static str, Uuid)],
    tenant: Uuid,
    targets: &[(&'static str, Uuid)],
) -> Vec<(&'static str, String, bool)> {
    use atom::auth::AuthContext;
    use atom::authz::proton::{allowed, require, Check};
    let mut out = Vec::new();
    for (name, who) in callers {
        let auth = AuthContext {
            entity_id: *who,
            ..Default::default()
        };
        for (target, id) in targets {
            for action in ["read", "manage"] {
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
                let kind: String = crate::common::db::query_scalar(
                    "SELECT kind FROM entities WHERE id = $1",
                    "SELECT kind FROM entities WHERE id = $1",
                )
                .bind(*id)
                .fetch_one(&pool)
                .await
                .expect("kind");
                let model = atom::authz::proton::caller_model(&kind).expect("caller model");
                let check = Check {
                    kind: "credential",
                    subject: *who,
                    model,
                    id: *id,
                    tenant: Some(tenant),
                    action: "manage_credentials",
                };
                let allowed = allowed(pool, &auth, check).await.unwrap();
                out.push((*name, format!("credentials of {target}"), allowed));
            }
        }
        let members = require(pool, &auth, Check::members(&auth, tenant))
            .await
            .is_ok();
        out.push((*name, "manage members".into(), members));
    }
    out
}

/// What callers may do to each other: the tenant's admin (Ada) and Atom's
/// platform admin manage its callers and members; members (Bob, the agent)
/// and an outsider are refused everything else.
const EXPECTED_ALLOWED: &[&str] = &[
    "ada read bob",
    "ada manage bob",
    "ada credentials of bob",
    "ada read device",
    "ada manage device",
    "ada credentials of device",
    "ada read agent",
    "ada manage agent",
    "ada credentials of agent",
    "ada manage ada",
    "ada manage members",
    "atom-admin read bob",
    "atom-admin manage bob",
    "atom-admin credentials of bob",
    "atom-admin read device",
    "atom-admin manage device",
    "atom-admin credentials of device",
    "atom-admin read agent",
    "atom-admin manage agent",
    "atom-admin credentials of agent",
    "atom-admin read ada",
    "atom-admin manage ada",
    "atom-admin credentials of ada",
    "atom-admin manage members",
];

#[tokio::test]
#[ignore]
async fn proton_decides_on_callers_members_and_credentials() {
    let pool = crate::common::pool().await;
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
    query(
        "UPDATE entities SET tenant_id = $1 WHERE id = $2",
        "UPDATE entities SET tenant_id = $1 WHERE id = $2",
    )
    .bind(tenant)
    .bind(ada)
    .execute(&pool)
    .await
    .expect("ada's tenant");
    let bob = caller_in(&pool, "human", tenant).await;
    query(
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ($1, 'human', $2, ARRAY['member'])",
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ($1, 'human', $2, json_array('member'))",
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
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ($1, 'agent', $2, json_array('member'))",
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

    let proton = answers(&pool, &callers, tenant, &targets).await;
    let allowed: Vec<String> = proton
        .iter()
        .filter(|(_, _, allowed)| *allowed)
        .map(|(who, what, _)| format!("{who} {what}"))
        .collect();
    assert_eq!(allowed, EXPECTED_ALLOWED, "everything else is refused");

    // Seeing a tenant's people is a role of its own, `directory`, which only
    // the app's rules know: given it, Bob reads Ada when Proton decides.
    query("UPDATE tenant_memberships SET roles = ARRAY['member', 'directory'] WHERE tenant_id = $1 AND principal_id = $2", "UPDATE tenant_memberships SET roles = json_array('member', 'directory') WHERE tenant_id = $1 AND principal_id = $2")
        .bind(tenant)
        .bind(bob)
        .execute(&pool)
        .await
        .expect("bob looks people up");
    let reads_ada = || {
        let pool = pool.clone();
        async move {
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
            atom::authz::engine::evaluate(&pool, &req, &auth)
                .await
                .expect("evaluate")
                .allowed
        }
    };
    assert!(reads_ada().await);
}

async fn caller_in_tenantless(pool: &Database) -> Uuid {
    person(pool).await
}
