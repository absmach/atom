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
    identity::service::create_access_token,
    keys::{ActiveKeys, LoadedKey},
    models::{
        tenant::CreateTenant,
        token::{AccessTokenScope, CreateAccessToken},
    },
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
    let auth = AuthContext {
        entity_id: caller,
        ..Default::default()
    };
    page_as(pool, auth, limit, offset).await
}

/// [`page`], for any session or token.
async fn page_as(
    pool: &Database,
    auth: AuthContext,
    limit: usize,
    offset: usize,
) -> (Vec<Uuid>, i64) {
    let schema = build_schema(state(pool.clone()));
    let query = format!(
        "{{ entities(limit: {limit}, offset: {offset}, order: name) {{ items {{ id }} total }} }}"
    );
    let response = schema.execute(Request::new(query).data(auth)).await;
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

/// A caller in many tenants lists what it may read in each, and no more:
/// where it is an admin every device, where a device was shared with it that
/// one, where it is only a member none. So does a token, even one whose
/// scopes differ from tenant to tenant.
#[tokio::test]
#[ignore]
async fn a_caller_in_many_tenants_lists_what_it_may_read_in_each() {
    let pool = common::pool().await;
    let caller = entity(&pool, "human", None).await;
    let run = Uuid::new_v4();
    let mut devices = Vec::new();
    for i in 0..160 {
        let tenant = Uuid::new_v4();
        common::db::query_shared("INSERT INTO tenants (id, name) VALUES ($1, $2)")
            .bind(tenant)
            .bind(format!("m67-{run}-{i}"))
            .execute(&pool)
            .await
            .expect("tenant");
        match i % 4 {
            0 => common::make_tenant_admin(&pool, caller, tenant).await,
            3 => {}
            _ => common::make_tenant_member(&pool, caller, tenant).await,
        }
        let (one, two) = (
            entity(&pool, "device", Some(tenant)).await,
            entity(&pool, "device", Some(tenant)).await,
        );
        if i % 4 == 1 {
            common::db::query_shared(
                r#"INSERT INTO grants (tenant_id, "grant", principal_kind, principal_id, resource_type, resource_id)
                   VALUES ($1, 'device_viewer', 'human', $2, 'Device', $3)"#,
            )
            .bind(tenant)
            .bind(caller)
            .bind(one)
            .execute(&pool)
            .await
            .expect("grant");
        }
        // An admin of a tenant that is suspended reads nothing in it.
        if i % 8 == 4 {
            common::db::query_shared("UPDATE tenants SET status = 'inactive' WHERE id = $1")
                .bind(tenant)
                .execute(&pool)
                .await
                .expect("suspend");
        }
        devices.push((tenant, one, two));
    }
    let seen_in = |i: usize| {
        let (_, one, two) = devices[i];
        match i % 8 {
            0 => vec![one, two],
            1 | 5 => vec![one],
            _ => vec![],
        }
    };
    let all = |auth: AuthContext| {
        let pool = &pool;
        async move {
            let (mut ids, total) = page_as(pool, auth.clone(), 100, 0).await;
            ids.extend(page_as(pool, auth, 100, 100).await.0);
            assert_eq!(ids.len() as i64, total);
            ids.into_iter().collect::<BTreeSet<_>>()
        }
    };
    let session = AuthContext {
        entity_id: caller,
        ..Default::default()
    };
    let mut expected: BTreeSet<Uuid> = (0..devices.len()).flat_map(seen_in).collect();
    expected.insert(caller);
    assert_eq!(all(session).await, expected);

    let token = |scopes: Vec<AccessTokenScope>| {
        let pool = &pool;
        async move {
            let token = create_access_token(
                pool,
                &Default::default(),
                caller,
                CreateAccessToken {
                    name: format!("m67-{}", Uuid::new_v4()),
                    description: None,
                    expires_at: None,
                    scopes,
                },
                true,
            )
            .await
            .expect("token");
            AuthContext {
                entity_id: caller,
                credential_id: Some(token.credential_id),
                scoped: true,
                ..Default::default()
            }
        }
    };
    let scope_on = |model: &str, tenant, record| AccessTokenScope {
        model: model.into(),
        action: "read".into(),
        tenant_id: tenant,
        record_id: record,
    };
    let scope = |tenant, record| scope_on("Device", tenant, record);
    // One record in each tenant; where the caller reads none, neither does
    // the token. The last names a record of another tenant than its own.
    let mut scopes: Vec<_> = (0..99)
        .map(|i| scope(Some(devices[i].0), Some(devices[i].1)))
        .collect();
    scopes.push(scope(Some(devices[0].0), Some(devices[104].1)));
    let one_each: BTreeSet<Uuid> = (0..99)
        .filter_map(|i| seen_in(i).first().copied())
        .collect();
    assert_eq!(all(token(scopes).await).await, one_each);
    // A record of the model the scope names, not of any that has the id.
    let scopes = vec![
        scope_on("Human", None, Some(caller)),
        scope_on("Human", None, Some(devices[0].1)),
        scope(None, Some(devices[0].2)),
    ];
    let named = BTreeSet::from([caller, devices[0].2]);
    assert_eq!(all(token(scopes).await).await, named);
    // Every device, in two tenants only.
    let scopes = vec![
        scope(Some(devices[8].0), None),
        scope(Some(devices[9].0), None),
    ];
    let two_tenants: BTreeSet<Uuid> = [seen_in(8), seen_in(9)].concat().into_iter().collect();
    assert_eq!(all(token(scopes).await).await, two_tenants);
}
