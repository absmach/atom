//! Moving Atom's generic records into an app's models (`atom app move`) and
//! checking access stayed the same (`atom app parity`). PostgreSQL only.

use atom::app_move::{Mapping, Move};
use atom::db::{Database, DatabaseKind};
use atom::models::tenant::CreateTenant;
use atom::tenants::repo::create_tenant;
use uuid::Uuid;

use crate::common::db::query;

/// Atom's default app, with zones (from Atom's object groups) and spots in
/// them (from its resources of kind `m64spot`).
fn app() -> &'static atom_app::App {
    let dir = std::env::temp_dir().join(format!("atom-m64-{}", Uuid::new_v4()));
    let project = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../atom-app/project");
    std::fs::create_dir_all(dir.join("schema")).expect("project folder");
    for f in [
        "neutron.toml",
        "schema/atom.cedarschema",
        "schema/atom.cedar",
    ] {
        std::fs::copy(project.join(f), dir.join(f)).expect(f);
    }
    std::fs::write(
        dir.join("schema/spots.cedarschema"),
        r#"entity Zone in [Tenant] { tenant: Tenant, name: String };
entity Spot in [Tenant, Zone] { tenant: Tenant, name: String, code?: String, zone?: Zone };
action "publish" appliesTo { principal: [Human, Device], resource: [Spot] };
"#,
    )
    .expect("schema");
    std::fs::write(
        dir.join("schema/spots.cedar"),
        r#"permit (principal, action == Action::"read", resource is Zone) when { principal in resource.tenant.admin };
permit (principal, action in [Action::"read", Action::"publish"], resource is Spot) when { principal in resource.tenant.admin };
permit (principal, action == Action::"read", resource is Zone) when { context.platform_roles.contains("atom-admin") };
permit (principal, action in [Action::"read", Action::"publish"], resource is Spot) when { context.platform_roles.contains("atom-admin") };
@grant("spot_publisher")
permit (principal in ?principal, action == Action::"publish", resource is Spot in ?resource);
"#,
    )
    .expect("rules");
    let app = atom_app::App::load(&dir).unwrap_or_else(|e| panic!("{e}"));
    std::fs::remove_dir_all(&dir).expect("remove project folder");
    Box::leak(Box::new(app))
}

async fn exec(pool: &Database, sql: &str, binds: &[Uuid]) {
    let mut q = query(sql, "");
    for b in binds {
        q = q.bind(*b);
    }
    q.execute(pool)
        .await
        .unwrap_or_else(|e| panic!("{e}: {sql}"));
}

async fn person(pool: &Database) -> Uuid {
    let id = Uuid::new_v4();
    exec(
        pool,
        "INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $1::text, 'active')",
        &[id],
    )
    .await;
    id
}

/// A policy of `who` on one object: `actions` allowed, under `conditions`.
async fn policy(
    pool: &Database,
    tenant: Uuid,
    who: Uuid,
    object: Uuid,
    actions: &[&str],
    conditions: &str,
) {
    let block = Uuid::new_v4();
    query(
        "INSERT INTO permission_blocks (id, tenant_id, scope_mode, object_kind, object_id, effect, conditions)
         VALUES ($1, $2, 'object', 'resource', $3, 'allow', $4::jsonb)",
        "",
    )
    .bind(block)
    .bind(tenant)
    .bind(object)
    .bind(conditions)
    .execute(pool)
    .await
    .expect("block");
    for a in actions {
        query(
            "INSERT INTO permission_block_actions (permission_block_id, action_id) SELECT $1, id FROM actions WHERE name = $2",
            "",
        )
        .bind(block)
        .bind(*a)
        .execute(pool)
        .await
        .expect("block action");
    }
    exec(
        pool,
        "INSERT INTO direct_policies (tenant_id, subject_kind, subject_id, permission_block_id) VALUES ($1, 'entity', $2, $3)",
        &[tenant, who, block],
    )
    .await;
}

#[tokio::test]
#[ignore]
async fn generic_records_move_into_app_models_with_the_same_access() {
    let pool = crate::common::pool().await;
    if pool.kind() != DatabaseKind::Postgres {
        return;
    }
    let app = app();
    for t in ["spot", "zone"] {
        exec(&pool, &format!("DROP TABLE IF EXISTS {t} CASCADE"), &[]).await;
    }
    for statement in app
        .ddl(DatabaseKind::Postgres)
        .split(";\n")
        .filter(|s| s.contains("\"zone\"") || s.contains("\"spot\""))
    {
        exec(&pool, statement, &[]).await;
    }

    // What the fixture app's own migrations would allow in `grants`.
    let checks = |grants: &str, types: &str| {
        format!(
            "ALTER TABLE grants DROP CONSTRAINT grants_grant_check, DROP CONSTRAINT grants_resource_type_check,
             ADD CONSTRAINT grants_grant_check CHECK (\"grant\" = ANY (ARRAY[{grants}])),
             ADD CONSTRAINT grants_resource_type_check CHECK (resource_type = ANY (ARRAY[{types}]))"
        )
    };
    exec(
        &pool,
        &checks(
            "'device_operator', 'device_viewer', 'spot_publisher'",
            "'Device', 'Tenant', 'Spot'",
        ),
        &[],
    )
    .await;

    let ada = person(&pool).await;
    let tenant = create_tenant(
        &pool,
        CreateTenant {
            id: None,
            name: format!("m64-{}", Uuid::new_v4()),
            alias: None,
            tags: vec![],
            attributes: serde_json::Value::Null,
        },
        Some(ada),
    )
    .await
    .expect("tenant")
    .id;
    let (bob, carol, dave) = (
        person(&pool).await,
        person(&pool).await,
        person(&pool).await,
    );
    for who in [bob, carol, dave] {
        exec(&pool, "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ($1, 'human', $2, ARRAY['member'])", &[tenant, who]).await;
    }

    // Atom's generic model: a group with two resources in it.
    let (zone, spot1, spot2) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    exec(
        &pool,
        "INSERT INTO object_groups (id, name, tenant_id) VALUES ($1, 'north', $2)",
        &[zone, tenant],
    )
    .await;
    for (spot, code) in [(spot1, "A1"), (spot2, "B2")] {
        query("INSERT INTO resources (id, kind, name, tenant_id, attributes) VALUES ($1, 'm64spot', $2, $3, $4::jsonb)", "")
            .bind(spot)
            .bind(format!("spot-{code}"))
            .bind(tenant)
            .bind(format!(r#"{{"code": "{code}"}}"#))
            .execute(&pool)
            .await
            .expect("resource");
        exec(&pool, "INSERT INTO object_group_resources (group_id, resource_id, tenant_id) VALUES ($1, $2, $3)", &[zone, spot, tenant]).await;
    }
    // Bob may publish on spot 1: carried as a grant. Carol may read it: no
    // template carries a read. Dave may publish under a condition: left
    // behind.
    // Atom lets a policy allow only actions declared for the kind.
    exec(
        &pool,
        "INSERT INTO action_applicability (action_id, object_kind, object_type)
         SELECT id, 'resource', 'resource:m64spot' FROM actions WHERE name = 'publish' ON CONFLICT DO NOTHING",
        &[],
    )
    .await;
    policy(&pool, tenant, bob, spot1, &["publish"], "{}").await;
    policy(&pool, tenant, carol, spot1, &["read"], "{}").await;
    policy(
        &pool,
        tenant,
        dave,
        spot2,
        &["publish"],
        r#"{"==": [{"var": "context.mfa"}, true]}"#,
    )
    .await;

    let mapping: Mapping = serde_yaml::from_str(
        &r#"
moves:
  - from: group
    to: Zone
    tenant: TENANT
    fields: { name: name }
    actions: { read: read }
  - from: resource:m64spot
    to: Spot
    tenant: TENANT
    fields: { name: name, code: attributes.code, zone: group }
    actions: { read: read, publish: publish }
    grants:
      - { actions: [publish], template: spot_publisher }
"#
        .replace("TENANT", &tenant.to_string()),
    )
    .expect("mapping");
    let _: &Move = &mapping.moves[0];

    let first = atom::app_move::run(pool.as_postgres(), app, &mapping)
        .await
        .expect("move");
    assert!(first[1].contains("2 records, 1 grants"), "{first:?}");
    let again = atom::app_move::run(pool.as_postgres(), app, &mapping)
        .await
        .expect("move again");
    assert!(
        again.iter().all(|l| l.contains(" 0 records, 0 grants")),
        "moving again changes nothing: {again:?}"
    );
    let (code, in_zone): (String, Uuid) =
        sqlx::query_as("SELECT code, zone_id FROM spot WHERE id = $1")
            .bind(spot1)
            .fetch_one(pool.as_postgres())
            .await
            .expect("moved spot");
    assert_eq!((code.as_str(), in_zone), ("A1", zone));

    let report = atom::app_parity::check(&pool, app, &mapping)
        .await
        .expect("parity");
    // Callers other tests left with platform-wide policies differ too, as
    // they would in a deployment; this test's own callers are what it checks.
    let ours = [ada, bob, carol, dave, atom::config::ADMIN_ENTITY_ID];
    let differences: Vec<_> = report
        .differences
        .iter()
        .filter(|d| ours.contains(&d.caller))
        .collect();
    let differ: Vec<String> = differences.iter().map(ToString::to_string).collect();
    eprintln!(
        "{} compared\n{}\n{:?}",
        report.checked,
        differ.join("\n"),
        report.not_carried
    );
    // Only Carol's read, which no template carries, differs.
    assert_eq!(differences.len(), 1, "{differ:#?}");
    assert_eq!((differences[0].caller, differences[0].id), (carol, spot1));
    assert!(differences[0].atom && !differences[0].app);
    assert!(
        report
            .not_carried
            .iter()
            .any(|l| l == "resource:m64spot: 1 conditional grants (scope object) not carried"),
        "{:?}",
        report.not_carried
    );

    for t in ["spot", "zone"] {
        exec(&pool, &format!("DROP TABLE {t} CASCADE"), &[]).await;
    }
    exec(
        &pool,
        "DELETE FROM grants WHERE resource_type = 'Spot'",
        &[],
    )
    .await;
    exec(
        &pool,
        &checks("'device_operator', 'device_viewer'", "'Device', 'Tenant'"),
        &[],
    )
    .await;
}
