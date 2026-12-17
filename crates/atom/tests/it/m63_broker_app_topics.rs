//! Broker topics that address an app model (`ATOM_BROKER_TOPIC_MODEL`): the
//! topic names a record, by id or by one of its fields, and the app's Cedar
//! rules decide `publish` and `subscribe` on it. On PostgreSQL and SQLite.

use atom::broker_auth::service::proto::{auth_service_server::AuthService, Action, AuthzReq};
use atom::broker_auth::BrokerAuth;
use atom::config::{BrokerAuthConfig, BrokerTopicModel, Config};
use atom::db::Database;
use atom::state::AppState;
use tonic::Request;
use uuid::Uuid;

use crate::common::db::query;

/// Atom's default app, and a `Line` model of its tenants whose members
/// publish and whose admins subscribe.
fn app() -> &'static atom_app::App {
    let dir = std::env::temp_dir().join(format!("atom-m63-{}", Uuid::new_v4()));
    let project = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../atom-app/project");
    std::fs::create_dir_all(dir.join("schema")).expect("project folder");
    for f in [
        "proton.toml",
        "schema/atom.cedarschema",
        "schema/atom.cedar",
    ] {
        std::fs::copy(project.join(f), dir.join(f)).expect(f);
    }
    std::fs::write(
        dir.join("schema/lines.cedarschema"),
        r#"@indexes("tenant, route")
entity Line in [Tenant] { tenant: Tenant, @unique route: String };
action "publish", "subscribe" appliesTo { principal: [Human, Device], resource: [Line], context: { subtopic: String } };
"#,
    )
    .expect("schema");
    std::fs::write(
        dir.join("schema/lines.cedar"),
        r#"permit (principal, action == Action::"publish", resource is Line) when { principal in resource.tenant.member && context.subtopic != "control" };
permit (principal, action == Action::"subscribe", resource is Line) when { principal in resource.tenant.admin };
"#,
    )
    .expect("rules");
    let app = atom_app::App::load(&dir).unwrap_or_else(|e| panic!("{e}"));
    std::fs::remove_dir_all(&dir).expect("remove project folder");
    Box::leak(Box::new(app))
}

async fn person(pool: &Database) -> Uuid {
    let id = Uuid::new_v4();
    query(
        "INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')",
        "INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')",
    )
    .bind(id)
    .bind(format!("m63-{id}"))
    .execute(pool)
    .await
    .expect("person");
    id
}

async fn tenant(pool: &Database, alias: &str) -> Uuid {
    let id = Uuid::new_v4();
    query(
        "INSERT INTO tenants (id, name, alias) VALUES ($1, $2, $3)",
        "INSERT INTO tenants (id, name, alias) VALUES ($1, $2, $3)",
    )
    .bind(id)
    .bind(format!("m63-{id}"))
    .bind(alias)
    .execute(pool)
    .await
    .expect("tenant");
    id
}

async fn join(pool: &Database, tenant: Uuid, who: Uuid, role: &str) {
    query(
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ($1, 'human', $2, ARRAY[$3])",
        "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, roles) VALUES ($1, 'human', $2, json_array($3))",
    )
    .bind(tenant)
    .bind(who)
    .bind(role)
    .execute(pool)
    .await
    .expect("join");
}

async fn line(pool: &Database, tenant: Uuid, route: &str) -> Uuid {
    let id = Uuid::new_v4();
    query(
        "INSERT INTO line (id, tenant_id, route) VALUES ($1, $2, $3)",
        "INSERT INTO line (id, tenant_id, route) VALUES ($1, $2, $3)",
    )
    .bind(id)
    .bind(tenant)
    .bind(route)
    .execute(pool)
    .await
    .expect("line");
    id
}

async fn broker(
    pool: &Database,
    app: &'static atom_app::App,
    template: &str,
    model: &str,
) -> BrokerAuth {
    let config = Config {
        broker_auth: BrokerAuthConfig {
            enabled: true,
            topic_templates: atom::broker_auth::TopicTemplateSet::parse_list(&[
                template.to_string()
            ])
            .expect("template"),
            topic_model: BrokerTopicModel::from_env_value(model).expect("model"),
            ..BrokerAuthConfig::default()
        },
        ..Config::for_tests()
    };
    let keys = atom::keys::rotate(pool, &config.signing_keys)
        .await
        .expect("signing key");
    BrokerAuth::with_app(AppState::new(pool.clone(), config, keys, None), app)
}

async fn may(b: &BrokerAuth, who: Uuid, action: Action, topic: &str) -> bool {
    b.authorize(Request::new(AuthzReq {
        external_id: who.to_string(),
        topic: topic.into(),
        action: action as i32,
    }))
    .await
    .expect("authorize")
    .into_inner()
    .authorized
}

#[tokio::test]
#[ignore]
async fn app_rules_decide_on_topics_that_address_their_model() {
    let pool = crate::common::pool().await;
    let app = app();
    crate::common::db::query_shared("DROP TABLE IF EXISTS line")
        .execute(&pool)
        .await
        .expect("drop");
    for statement in app
        .ddl(pool.kind())
        .split(";\n")
        .filter(|s| s.contains("\"line\""))
    {
        crate::common::db::query_shared(statement)
            .execute(&pool)
            .await
            .unwrap_or_else(|e| panic!("{e}: {statement}"));
    }
    let acme = tenant(&pool, &format!("acme-{}", &Uuid::new_v4().to_string()[..8])).await;
    let other = tenant(
        &pool,
        &format!("other-{}", &Uuid::new_v4().to_string()[..8]),
    )
    .await;
    let (ada, bob, eve) = (
        person(&pool).await,
        person(&pool).await,
        person(&pool).await,
    );
    join(&pool, acme, ada, "admin").await;
    join(&pool, acme, bob, "member").await;
    join(&pool, other, eve, "admin").await;
    let press = line(&pool, acme, "press").await;
    line(&pool, other, "press").await;
    let acme_alias: String = crate::common::db::query_scalar(
        "SELECT alias FROM tenants WHERE id = $1",
        "SELECT alias FROM tenants WHERE id = $1",
    )
    .bind(acme)
    .fetch_one(&pool)
    .await
    .expect("alias");

    // By id: members publish, admins subscribe, outsiders do neither.
    let by_id = broker(&pool, app, "{resource}/{subtopic}", "Line").await;
    let t = format!("{press}/telemetry");
    assert!(may(&by_id, bob, Action::Publish, &t).await);
    assert!(!may(&by_id, bob, Action::Subscribe, &t).await);
    assert!(may(&by_id, ada, Action::Subscribe, &t).await);
    assert!(
        !may(&by_id, eve, Action::Publish, &t).await,
        "another tenant's admin"
    );
    assert!(
        !may(
            &by_id,
            bob,
            Action::Publish,
            &format!("{}/x", Uuid::new_v4())
        )
        .await,
        "no such record"
    );

    // By field, in the tenant the topic names by alias or id: two tenants
    // both have a `press` line, and each topic reaches its own.
    let by_route = broker(&pool, app, "m/{tenant}/c/{resource}/#", "Line.route").await;
    assert!(
        may(
            &by_route,
            bob,
            Action::Publish,
            &format!("m/{acme_alias}/c/press")
        )
        .await
    );
    assert!(
        may(
            &by_route,
            bob,
            Action::Publish,
            &format!("m/{acme}/c/press/x")
        )
        .await
    );
    assert!(
        !may(
            &by_route,
            bob,
            Action::Publish,
            &format!("m/{other}/c/press")
        )
        .await
    );
    assert!(
        may(
            &by_route,
            eve,
            Action::Subscribe,
            &format!("m/{other}/c/press")
        )
        .await
    );
    assert!(
        !may(
            &by_route,
            eve,
            Action::Subscribe,
            &format!("m/{acme_alias}/c/press")
        )
        .await
    );
    assert!(
        !may(&by_route, bob, Action::Publish, "m/nowhere/c/press").await,
        "no such tenant"
    );

    // The rules see the topic's subtopic: members publish anything but
    // `control`.
    assert!(!may(&by_id, bob, Action::Publish, &format!("{press}/control")).await);
    assert!(may(&by_id, bob, Action::Publish, &format!("{press}/controls")).await);

    // An explanation given the same attributes comes out as the check does;
    // an attribute not given is empty.
    for (subtopic, expected) in [(Some("control"), false), (Some("temp"), true), (None, true)] {
        let context: std::collections::BTreeMap<String, String> = subtopic
            .map(|s| ("subtopic".to_string(), s.to_string()))
            .into_iter()
            .collect();
        let allowed = app
            .check_in_context(
                &pool,
                bob,
                Some(acme),
                "Line",
                press,
                "publish",
                context.clone(),
            )
            .await
            .expect("check");
        let why = app
            .explain(&pool, bob, Some(acme), "Line", press, "publish", context)
            .await
            .expect("explain");
        assert_eq!(allowed, expected, "{subtopic:?}");
        assert_eq!(why["allowed"], expected, "{subtopic:?}: {why}");
    }

    // A route that is not one record, with no tenant to narrow it, is refused.
    let ambiguous = broker(&pool, app, "{resource}/#", "Line.route").await;
    assert!(!may(&ambiguous, bob, Action::Publish, "press/x").await);

    // A field topics look records up by must be unique in its tenant.
    assert!(app.check_topic_model("Line", Some("route")).is_ok());
    let not_unique = app.check_topic_model("Line", Some("tenant")).unwrap_err();
    assert!(not_unique.to_string().contains("@unique"), "{not_unique}");

    // Lifecycle is checked on every publish, not only when the client
    // connects: a suspended person, or a suspended tenant, is allowed nothing.
    let status = |table: &'static str, status: &'static str, id: Uuid| {
        let sql = format!("UPDATE {table} SET status = '{status}' WHERE id = $1");
        let pool = pool.clone();
        async move {
            query(&sql, &sql)
                .bind(id)
                .execute(&pool)
                .await
                .expect("status");
        }
    };
    status("entities", "suspended", bob).await;
    assert!(
        !may(&by_id, bob, Action::Publish, &t).await,
        "suspended person"
    );
    status("entities", "active", bob).await;
    assert!(may(&by_id, bob, Action::Publish, &t).await);
    status("tenants", "inactive", acme).await;
    assert!(
        !may(&by_id, bob, Action::Publish, &t).await,
        "suspended tenant"
    );
    assert!(
        !may(&by_id, ada, Action::Subscribe, &t).await,
        "suspended tenant"
    );

    query("DROP TABLE line", "DROP TABLE line")
        .execute(&pool)
        .await
        .expect("drop");
}
