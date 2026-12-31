//! A member's roles in a tenant live on its membership, by the names the
//! app's tenant declares: the creator holds `admin`, admins add members and
//! set their roles, and an invitation names the roles the invitee will hold.
//! On PostgreSQL and SQLite.

use crate::common;

use async_graphql::Request;
use atom::db::Database;
use atom::{
    auth::AuthContext,
    config::Config,
    graphql::{build_schema, AtomSchema},
    keys::{ActiveKeys, LoadedKey},
    state::AppState,
};
use serde_json::Value;
use uuid::Uuid;

fn state(pool: Database) -> AppState {
    let primary = LoadedKey {
        kid: "test".into(),
        public_key_pem: String::new(),
        private_key_pem: String::new(),
        x_b64: String::new(),
        y_b64: String::new(),
    };
    AppState::new(
        pool,
        Config::for_tests(),
        ActiveKeys {
            primary,
            standby: None,
        },
        None,
    )
}

async fn human(pool: &Database) -> Uuid {
    let id = Uuid::new_v4();
    common::db::query(
        "INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')",
    )
    .bind(id)
    .bind(format!("m61-{id}"))
    .execute(pool)
    .await
    .expect("insert human");
    id
}

/// Run `query` as `caller`: its data, or the first error's code.
async fn run(schema: &AtomSchema, caller: Uuid, query: String) -> Result<Value, String> {
    let response = schema
        .execute(Request::new(query).data(AuthContext {
            entity_id: caller,
            ..Default::default()
        }))
        .await;
    match response.errors.first() {
        Some(error) => Err(error
            .extensions
            .as_ref()
            .and_then(|e| e.get("code"))
            .map(|c| c.to_string())
            .unwrap_or_else(|| error.message.clone())),
        None => Ok(response.data.into_json().expect("json")),
    }
}

async fn roles_of(schema: &AtomSchema, who: Uuid, tenant: Uuid) -> Vec<String> {
    let data = run(
        schema,
        who,
        format!(r#"{{ myTenantRoles(tenantId: "{tenant}") }}"#),
    )
    .await
    .expect("my roles");
    serde_json::from_value(data["myTenantRoles"].clone()).expect("names")
}

#[tokio::test]
#[ignore]
async fn members_hold_the_roles_the_tenant_declares() {
    let pool = common::pool().await;
    let schema = build_schema(state(pool.clone()));
    let (ada, bob, cyd) = (human(&pool).await, human(&pool).await, human(&pool).await);

    // Only platform administrators start tenants; the creator holds `admin`.
    let create = || {
        format!(
            r#"mutation {{ createTenant(input: {{ name: "m61-{}" }}) {{ id }} }}"#,
            Uuid::new_v4()
        )
    };
    let refused = run(&schema, ada, create()).await;
    assert_eq!(refused.unwrap_err(), "\"FORBIDDEN\"");
    common::make_platform_admin(&pool, ada).await;
    let created = run(&schema, ada, create()).await.expect("create tenant");
    let tenant: Uuid = created["createTenant"]["id"]
        .as_str()
        .expect("id")
        .parse()
        .expect("uuid");
    assert_eq!(roles_of(&schema, ada, tenant).await, ["admin"]);

    // The admin adds a member with a role; a role the tenant does not
    // declare is a bad request.
    let add = |who: Uuid, roles: &str| {
        format!(
            r#"mutation {{ addTenantMember(tenantId: "{tenant}", entityId: "{who}", roles: {roles}) }}"#
        )
    };
    run(&schema, ada, add(bob, r#"["member"]"#))
        .await
        .expect("add bob");
    assert_eq!(roles_of(&schema, bob, tenant).await, ["member"]);
    let refused = run(&schema, ada, add(cyd, r#"["owner"]"#)).await;
    assert!(
        refused
            .as_ref()
            .is_err_and(|code| code.contains("BAD_REQUEST")),
        "{refused:?}"
    );

    // A plain member may not set roles; the admin may.
    let set = |who: Uuid, roles: &str| {
        format!(
            r#"mutation {{ setTenantMemberRoles(tenantId: "{tenant}", entityId: "{who}", roles: {roles}) }}"#
        )
    };
    let refused = run(&schema, bob, set(bob, r#"["admin"]"#)).await;
    assert!(
        refused
            .as_ref()
            .is_err_and(|code| code.contains("FORBIDDEN")),
        "{refused:?}"
    );
    run(&schema, ada, set(bob, r#"["admin", "member"]"#))
        .await
        .expect("make bob an admin");
    assert_eq!(roles_of(&schema, bob, tenant).await, ["admin", "member"]);
    // This app does not tell what happens to a member apart: leaving is
    // managing members too.
    let leave = |who: Uuid| {
        format!(r#"mutation {{ removeTenantMember(tenantId: "{tenant}", entityId: "{who}") }}"#)
    };
    run(&schema, ada, add(cyd, r#"["member"]"#))
        .await
        .expect("add cyd");
    let refused = run(&schema, cyd, leave(cyd)).await;
    assert_eq!(refused.unwrap_err(), "\"FORBIDDEN\"");
    run(&schema, ada, leave(cyd)).await.expect("remove cyd");
    // Only a member's roles are set.
    let refused = run(&schema, ada, set(cyd, r#"["member"]"#)).await;
    assert!(
        refused
            .as_ref()
            .is_err_and(|code| code.contains("NOT_FOUND")),
        "{refused:?}"
    );

    // An invitation names the roles the invitee will hold.
    let invited = run(
        &schema,
        ada,
        format!(
            r#"mutation {{ createTenantInvitation(tenantId: "{tenant}", input: {{ inviteeUserId: "{cyd}", roles: ["admin"] }}) {{ roles }} }}"#
        ),
    )
    .await
    .expect("invite cyd");
    assert_eq!(
        invited["createTenantInvitation"]["roles"],
        serde_json::json!(["admin"])
    );
    run(
        &schema,
        cyd,
        format!(r#"mutation {{ acceptTenantInvitation(tenantId: "{tenant}") }}"#),
    )
    .await
    .expect("cyd accepts");
    assert_eq!(roles_of(&schema, cyd, tenant).await, ["admin"]);
}
