//! Listing entities asks the app's `read` rule: a tenant's admin sees the
//! tenant's callers, anyone else only those the rules show it (itself, at
//! least), and whoever may read the platform sees everyone.

use crate::common;

use async_graphql::Request;
use atom::db::Database;
use atom::{
    auth::AuthContext,
    config::Config,
    graphql::build_schema,
    keys::{ActiveKeys, LoadedKey},
    models::tenant::CreateTenant,
    state::AppState,
    tenants::repo::create_tenant,
};
use std::collections::BTreeSet;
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

async fn entity(pool: &Database, kind: &str, tenant: Option<Uuid>) -> Uuid {
    let id = Uuid::new_v4();
    common::db::query_shared(
        "INSERT INTO entities (id, kind, name, status, tenant_id) VALUES ($1, $2, $3, 'active', $4)",
    )
    .bind(id)
    .bind(kind)
    .bind(format!("m67-{id}"))
    .bind(tenant)
    .execute(pool)
    .await
    .expect("insert entity");
    id
}

/// The ids `caller` sees through `entities`, with `args` added.
async fn sees(pool: &Database, caller: Uuid, args: &str) -> BTreeSet<Uuid> {
    let schema = build_schema(state(pool.clone()));
    let query = format!("{{ entities(limit: 100{args}) {{ items {{ id }} total }} }}");
    let response = schema
        .execute(Request::new(query).data(AuthContext {
            entity_id: caller,
            ..Default::default()
        }))
        .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let data = response.data.into_json().expect("json");
    let ids: BTreeSet<Uuid> = data["entities"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["id"].as_str().expect("id").parse().expect("uuid"))
        .collect();
    assert_eq!(
        data["entities"]["total"],
        ids.len(),
        "total counts what is seen"
    );
    ids
}

/// One page of what `caller` sees, and the total.
async fn page(pool: &Database, caller: Uuid, limit: usize, offset: usize) -> (Vec<Uuid>, i64) {
    let schema = build_schema(state(pool.clone()));
    let query = format!(
        "{{ entities(limit: {limit}, offset: {offset}, order: name) {{ items {{ id }} total }} }}"
    );
    let response = schema
        .execute(Request::new(query).data(AuthContext {
            entity_id: caller,
            ..Default::default()
        }))
        .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let data = response.data.into_json().expect("json");
    let ids = data["entities"]["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["id"].as_str().expect("id").parse().expect("uuid"))
        .collect();
    (ids, data["entities"]["total"].as_i64().expect("total"))
}

#[tokio::test]
#[ignore]
async fn callers_list_the_entities_the_app_lets_them_read() {
    let pool = common::pool().await;
    let tenant = create_tenant(
        &pool,
        CreateTenant {
            id: None,
            name: format!("m67-{}", Uuid::new_v4()),
            alias: None,
            tags: vec![],
            attributes: serde_json::Value::Null,
        },
        None,
    )
    .await
    .expect("create tenant")
    .id;
    let admin = entity(&pool, "human", None).await;
    common::make_tenant_admin(&pool, admin, tenant).await;
    let member = entity(&pool, "human", None).await;
    common::make_tenant_member(&pool, member, tenant).await;
    let device = entity(&pool, "device", Some(tenant)).await;
    let other_device = entity(&pool, "device", None).await;
    let outsider = entity(&pool, "human", None).await;

    // The admin reads the tenant's device; nobody else's.
    let by_admin = sees(&pool, admin, "").await;
    assert!(by_admin.contains(&device));
    assert!(by_admin.contains(&admin), "a caller sees itself");
    assert!(!by_admin.contains(&outsider));
    assert!(!by_admin.contains(&other_device));
    assert_eq!(
        sees(
            &pool,
            admin,
            &format!(", tenantId: \"{tenant}\", kind: device")
        )
        .await,
        BTreeSet::from([device]),
        "filters narrow what the rules allow"
    );

    // The database pages what the rules allow: page after page, each record
    // once, and every page counts them all.
    for _ in 0..3 {
        entity(&pool, "device", Some(tenant)).await;
    }
    let all = sees(&pool, admin, "").await;
    assert!(all.len() >= 5, "{all:?}");
    let mut paged = Vec::new();
    for offset in 0..all.len() + 1 {
        let (ids, total) = page(&pool, admin, 1, offset).await;
        assert_eq!(total, all.len() as i64);
        paged.extend(ids);
    }
    assert_eq!(paged.len(), all.len(), "no record twice, none past the end");
    assert_eq!(paged.into_iter().collect::<BTreeSet<_>>(), all);

    // A member without the admin or directory role sees only itself.
    assert_eq!(sees(&pool, member, "").await, BTreeSet::from([member]));
    // So does a caller in no tenant, even when it names one.
    assert_eq!(sees(&pool, outsider, "").await, BTreeSet::from([outsider]));
    assert!(sees(&pool, outsider, &format!(", tenantId: \"{tenant}\""))
        .await
        .is_empty());

    // Once the tenant is suspended, its admin reads nothing in it, and still
    // sees itself.
    common::db::query_shared("UPDATE tenants SET status = 'inactive' WHERE id = $1")
        .bind(tenant)
        .execute(&pool)
        .await
        .expect("suspend tenant");
    assert_eq!(sees(&pool, admin, "").await, BTreeSet::from([admin]));

    // Whoever may read the platform sees every entity.
    let operator = entity(&pool, "human", None).await;
    common::make_platform_admin(&pool, operator).await;
    for id in [device, other_device, outsider] {
        assert_eq!(
            sees(&pool, operator, &format!(", id: \"{id}\"")).await,
            BTreeSet::from([id])
        );
    }
}
