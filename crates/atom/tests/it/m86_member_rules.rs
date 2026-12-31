//! What an app's rules say of its tenants and of who is in them: a field's own
//! rule holds in Atom's tenant API too. On an app of its own, PostgreSQL and
//! SQLite.

use atom::db::Database;
use axum::http::{Method, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::common::app::World;

/// Atom's own app, where a tenant keeps its name.
const RULES: &str = r#"
forbid (principal, action == Action::"update.name", resource is Tenant);
"#;

const MODELS: &str = "entity Note in [Tenant] { tenant: Tenant, @length(\"1,80\") title: String };";

async fn world() -> (World, Database) {
    let db = crate::common::pool_with("Note", MODELS, RULES).await;
    (World::start(db.clone()).await, db)
}

/// What Atom answers `query` of `token`: the data, or the first error's code.
async fn graphql(w: &World, token: &str, query: String) -> Result<Value, Value> {
    let body = Some(json!({ "query": query }));
    let (_, said) = w.send(Method::POST, "/graphql", token, body).await;
    match said["errors"][0]["extensions"]["code"].clone() {
        Value::Null => Ok(said["data"].clone()),
        code => Err(code),
    }
}

#[tokio::test]
#[ignore]
async fn a_tenant_changes_as_the_rules_of_its_fields_say() {
    let (w, db) = world().await;
    let acme = w.tenant("acme").await;
    let (ada, ada_t) = w.person("ada").await;
    w.join(acme, ada, "admin").await;
    let at = format!("/tenants/{acme}");
    let free = |what: &str| format!("{what}-{}", Uuid::new_v4());

    // The alias is anybody's who may update the tenant.
    let (alias, name) = (free("a"), free("b"));
    let change = json!({ "alias": alias });
    let (status, said) = w.send(Method::PATCH, &at, &ada_t, Some(change)).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    for change in [
        json!({ "name": name }),
        json!({ "name": name, "alias": free("c") }),
    ] {
        let (status, said) = w.send(Method::PATCH, &at, &ada_t, Some(change)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{said}");
    }
    let rename = format!(
        r#"mutation {{ updateTenant(id: "{acme}", input: {{ name: "{name}" }}) {{ name alias }} }}"#
    );
    let refused = graphql(&w, &ada_t, rename.clone()).await;
    assert_eq!(refused, Err(json!("FORBIDDEN")));

    // Who runs the platform still may, and the refused changes left nothing.
    let (boss, boss_t) = w.person("boss").await;
    crate::common::make_platform_admin(&db, boss).await;
    let renamed = graphql(&w, &boss_t, rename).await.expect("renamed");
    assert_eq!(
        renamed["updateTenant"],
        json!({ "name": name, "alias": alias })
    );
}
