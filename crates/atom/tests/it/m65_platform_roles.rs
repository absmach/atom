//! Platform roles: roles a caller holds outside any tenant (`atom-admin`),
//! granted and revoked over GraphQL by whoever may manage the platform, or
//! provisioned by the bootstrap file, and read by the app's rules.

use crate::common;

use async_graphql::Request;
use atom::db::Database;
use atom::{
    auth::AuthContext,
    config::Config,
    graphql::build_schema,
    keys::{ActiveKeys, LoadedKey},
    state::AppState,
};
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

fn as_caller(entity_id: Uuid, query: impl Into<String>) -> Request {
    Request::new(query).data(AuthContext {
        entity_id,
        ..Default::default()
    })
}

async fn human(pool: &Database) -> Uuid {
    let id = Uuid::new_v4();
    common::db::query_shared(
        "INSERT INTO entities (id, kind, name, status) VALUES ($1, 'human', $2, 'active')",
    )
    .bind(id)
    .bind(format!("platform-role-{id}"))
    .execute(pool)
    .await
    .expect("insert human");
    id
}

#[tokio::test]
#[ignore]
async fn platform_admins_grant_and_revoke_platform_roles() {
    let pool = common::pool().await;
    let schema = build_schema(state(pool.clone()));
    let (ada, bob) = (human(&pool).await, human(&pool).await);
    let grant = |who: Uuid| {
        format!(r#"mutation {{ grantPlatformRole(principalId: "{who}", role: "atom-admin") }}"#)
    };
    let revoke = |who: Uuid| {
        format!(r#"mutation {{ revokePlatformRole(principalId: "{who}", role: "atom-admin") }}"#)
    };
    let mine =
        |who: Uuid| format!(r#"{{ platformRoles(principalId: "{who}") {{ role managedBy }} }}"#);
    // What only a platform admin may do: read the platform's signing keys.
    let keys = "{ signingKeys { kid } }";

    // Bob holds nothing: he may not grant, nor read the platform.
    let refused = schema.execute(as_caller(bob, grant(bob))).await;
    assert!(
        !refused.errors.is_empty(),
        "a caller without the role may not grant it"
    );
    assert!(!schema.execute(as_caller(bob, keys)).await.errors.is_empty());

    // The admin grants Ada `atom-admin`; the app's rules then let her in.
    let granted = schema
        .execute(as_caller(common::admin_id(), grant(ada)))
        .await;
    assert!(granted.errors.is_empty(), "{:?}", granted.errors);
    assert_eq!(granted.data.into_json().unwrap()["grantPlatformRole"], true);
    let again = schema
        .execute(as_caller(common::admin_id(), grant(ada)))
        .await;
    assert_eq!(
        again.data.into_json().unwrap()["grantPlatformRole"],
        false,
        "held already"
    );
    let held = schema.execute(as_caller(ada, mine(ada))).await;
    assert!(
        held.errors.is_empty(),
        "a caller reads its own: {:?}",
        held.errors
    );
    assert_eq!(
        held.data.into_json().unwrap()["platformRoles"][0]["role"],
        "atom-admin"
    );
    let reads = schema.execute(as_caller(ada, keys)).await;
    assert!(reads.errors.is_empty(), "{:?}", reads.errors);
    assert!(
        !schema
            .execute(as_caller(bob, mine(ada)))
            .await
            .errors
            .is_empty(),
        "nor another's"
    );

    // Revoked, she is out again.
    let revoked = schema
        .execute(as_caller(common::admin_id(), revoke(ada)))
        .await;
    assert_eq!(
        revoked.data.into_json().unwrap()["revokePlatformRole"],
        true
    );
    assert!(!schema.execute(as_caller(ada, keys)).await.errors.is_empty());

    // A role the bootstrap file provisions changes only there.
    common::db::query_shared(
        "INSERT INTO platform_roles (principal_id, role, managed_by) VALUES ($1, 'atom-admin', 'config')",
    )
    .bind(bob)
    .execute(&pool)
    .await
    .expect("provision");
    let refused = schema
        .execute(as_caller(common::admin_id(), revoke(bob)))
        .await;
    assert!(
        refused
            .errors
            .iter()
            .any(|e| e.message.contains("bootstrap file")),
        "{:?}",
        refused.errors
    );
}

#[tokio::test]
#[ignore]
async fn the_bootstrap_file_provisions_platform_roles() {
    let pool = common::pool().await;
    let ada = human(&pool).await;
    let provision = |role: &str| atom::bootstrap::BootstrapConfig {
        platform_roles: vec![atom::bootstrap::BootstrapPlatformRole {
            principal_id: ada,
            role: role.into(),
        }],
        ..Default::default()
    };
    let cfg = provision("atom-auditor");
    for _ in 0..2 {
        atom::bootstrap::apply(&pool, &Default::default(), &cfg)
            .await
            .expect("apply, again too");
    }
    let held: Vec<(String, Option<String>)> = common::db::query_as(
        "SELECT role, managed_by FROM platform_roles WHERE principal_id = $1",
        "SELECT role, managed_by FROM platform_roles WHERE principal_id = $1",
    )
    .bind(ada)
    .fetch_all(&pool)
    .await
    .expect("platform roles");
    assert_eq!(
        held,
        [("atom-auditor".to_string(), Some("config".to_string()))]
    );
    let bad = provision("Atom Admin");
    assert!(atom::bootstrap::apply(&pool, &Default::default(), &bad)
        .await
        .is_err());
}
