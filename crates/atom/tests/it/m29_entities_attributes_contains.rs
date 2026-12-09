//! `attributesContains` filtering on the `entities` and `groups` queries.
//!
//! Run with:
//! ```bash
//! DATABASE_URL=postgres://... cargo test --test m29_entities_attributes_contains -- --ignored
//! ```

use crate::common;

use async_graphql::Request;
use atom::db::Database;
use atom::{
    auth::AuthContext, config::Config, graphql::build_schema, keys, models::enums::DeletedFilter,
    state::AppState,
};
use serde_json::{json, Value};
use uuid::Uuid;

async fn state(pool: Database) -> AppState {
    let config = Config::for_tests();
    keys::bootstrap_if_needed(&pool, &config.signing_keys)
        .await
        .expect("bootstrap signing keys");
    let active_keys = keys::load_active_keys(&pool, &config.signing_keys)
        .await
        .expect("load signing keys");
    AppState::new(pool, config, active_keys, None)
}

fn authed(query: impl Into<String>) -> Request {
    authed_as(common::admin_id(), query)
}

fn authed_as(entity_id: Uuid, query: impl Into<String>) -> Request {
    Request::new(query).data(AuthContext {
        entity_id,
        tenant_id: None,
        session_id: None,
        ..Default::default()
    })
}

async fn make_tenant(pool: &Database, name: &str) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        "INSERT INTO tenants (id, name) VALUES ($1, $2)",
        r#"INSERT INTO tenants (id, name) VALUES ($1, $2)"#,
    )
    .bind(id)
    .bind(format!("{name}-{id}"))
    .execute(pool)
    .await
    .expect("insert tenant");
    id
}

async fn make_entity(
    pool: &Database,
    tenant_id: Option<Uuid>,
    kind: &str,
    status: &str,
    attributes: Value,
) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        r#"INSERT INTO entities (id, kind, name, tenant_id, status, attributes)
           VALUES ($1, $2, $3, $4, $5, $6)"#,
        r#"INSERT INTO entities (id, kind, name, tenant_id, status, attributes)
           VALUES ($1, $2, $3, $4, $5, $6)"#,
    )
    .bind(id)
    .bind(kind)
    .bind(format!("m29-entity-{id}"))
    .bind(tenant_id)
    .bind(status)
    .bind(attributes)
    .execute(pool)
    .await
    .expect("insert entity");
    id
}

async fn make_object_group(
    pool: &Database,
    tenant_id: Uuid,
    status: &str,
    attributes: Value,
) -> Uuid {
    let id = Uuid::new_v4();
    crate::common::db::query(
        r#"INSERT INTO object_groups (id, name, tenant_id, status, attributes)
           VALUES ($1, $2, $3, $4, $5)"#,
        r#"INSERT INTO object_groups (id, name, tenant_id, status, attributes)
           VALUES ($1, $2, $3, $4, $5)"#,
    )
    .bind(id)
    .bind(format!("m29-group-{id}"))
    .bind(tenant_id)
    .bind(status)
    .bind(attributes)
    .execute(pool)
    .await
    .expect("insert object group");
    id
}

/// Object-scoped `read` allow for `subject_id` on one object, mirroring how the
/// GraphQL surface grants a subject visibility of a single entity or group.
async fn grant_read(pool: &Database, tenant_id: Uuid, subject_id: Uuid, object_id: Uuid) {
    let block_id: Uuid = crate::common::db::query_scalar(
        r#"INSERT INTO permission_blocks (tenant_id, scope_mode, object_id, effect)
           VALUES ($1, 'object', $2, 'allow') RETURNING id"#,
        r#"INSERT INTO permission_blocks (tenant_id, scope_mode, object_id, effect)
           VALUES ($1, 'object', $2, 'allow') RETURNING id"#,
    )
    .bind(tenant_id)
    .bind(object_id)
    .fetch_one(pool)
    .await
    .expect("insert read block");
    crate::common::db::query(
        r#"INSERT INTO permission_block_actions (permission_block_id, action_id)
           SELECT $1, id FROM actions WHERE name = 'read'"#,
        r#"INSERT INTO permission_block_actions (permission_block_id, action_id)
           SELECT $1, id FROM actions WHERE name = 'read'"#,
    )
    .bind(block_id)
    .execute(pool)
    .await
    .expect("insert read action");
    crate::common::db::query(
        r#"INSERT INTO direct_policies (tenant_id, subject_kind, subject_id, permission_block_id)
           VALUES ($1, 'entity', $2, $3)"#,
        r#"INSERT INTO direct_policies (tenant_id, subject_kind, subject_id, permission_block_id)
           VALUES ($1, 'entity', $2, $3)"#,
    )
    .bind(tenant_id)
    .bind(subject_id)
    .bind(block_id)
    .execute(pool)
    .await
    .expect("assign read policy");
}

fn listing(data: &Value, query: &str) -> (Vec<String>, i64) {
    let ids = data[query]["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["id"].as_str().expect("item id").to_owned())
        .collect();
    let total = data[query]["total"].as_i64().expect("total");
    (ids, total)
}

/// `groups(attributesContains: …)` behaves like the entity version: it
/// composes with the other filters, is reflected in `total`, and the
/// omitted-argument case is unfiltered.
#[tokio::test]
#[ignore]
async fn groups_query_filters_by_attributes_contains() {
    let pool = common::pool().await;
    let tenant_a = make_tenant(&pool, "m29-group-attrs-a").await;
    let tenant_b = make_tenant(&pool, "m29-group-attrs-b").await;
    let marker = format!("m29-{}", Uuid::new_v4());
    let schema = build_schema(state(pool.clone()).await);

    let site_north = make_object_group(
        &pool,
        tenant_a,
        "active",
        json!({"marker": marker, "site": "north"}),
    )
    .await;
    let site_south = make_object_group(
        &pool,
        tenant_a,
        "active",
        json!({"marker": marker, "site": "south"}),
    )
    .await;
    let site_north_inactive = make_object_group(
        &pool,
        tenant_a,
        "inactive",
        json!({"marker": marker, "site": "north"}),
    )
    .await;
    let site_north_other_tenant = make_object_group(
        &pool,
        tenant_b,
        "active",
        json!({"marker": marker, "site": "north"}),
    )
    .await;

    let filtered = schema
        .execute(authed(format!(
            r#"
            {{
              groups(attributesContains: {{ marker: "{marker}", site: "north" }}) {{
                items {{ id }}
                total
              }}
            }}
            "#
        )))
        .await;
    assert!(filtered.errors.is_empty(), "{:?}", filtered.errors);
    let (ids, total) = listing(&filtered.data.into_json().expect("json data"), "groups");
    assert_eq!(total, 3);
    for expected in [site_north, site_north_inactive, site_north_other_tenant] {
        assert!(
            ids.contains(&expected.to_string()),
            "matching group {expected} missing from {ids:?}"
        );
    }
    assert!(!ids.contains(&site_south.to_string()));

    // Composes with tenantId and status.
    let composed = schema
        .execute(authed(format!(
            r#"
            {{
              groups(
                tenantId: "{tenant_a}",
                status: active,
                attributesContains: {{ marker: "{marker}", site: "north" }}
              ) {{
                items {{ id }}
                total
              }}
            }}
            "#
        )))
        .await;
    assert!(composed.errors.is_empty(), "{:?}", composed.errors);
    let (ids, total) = listing(&composed.data.into_json().expect("json data"), "groups");
    assert_eq!(total, 1);
    assert_eq!(ids, vec![site_north.to_string()]);

    // Omitting the argument filters nothing.
    let unfiltered = schema
        .execute(authed(format!(
            r#"
            {{
              groups(tenantId: "{tenant_a}") {{
                items {{ id }}
                total
              }}
            }}
            "#
        )))
        .await;
    assert!(unfiltered.errors.is_empty(), "{:?}", unfiltered.errors);
    let (ids, total) = listing(&unfiltered.data.into_json().expect("json data"), "groups");
    assert_eq!(total, 3);
    for expected in [site_north, site_south, site_north_inactive] {
        assert!(
            ids.contains(&expected.to_string()),
            "unfiltered listing must contain {expected}, got {ids:?}"
        );
    }
}

/// The group filter composes with authorization on the live branch the same
/// way the entity one does.
#[tokio::test]
#[ignore]
async fn groups_query_attributes_contains_composes_with_authorization() {
    let pool = common::pool().await;
    let tenant_id = make_tenant(&pool, "m29-group-attrs-authz").await;
    let marker = format!("m29-{}", Uuid::new_v4());
    let schema = build_schema(state(pool.clone()).await);

    let subject_id = make_entity(&pool, Some(tenant_id), "human", "active", json!({})).await;
    let authorized_match = make_object_group(
        &pool,
        tenant_id,
        "active",
        json!({"marker": marker, "site": "north"}),
    )
    .await;
    let unauthorized_match = make_object_group(
        &pool,
        tenant_id,
        "active",
        json!({"marker": marker, "site": "north"}),
    )
    .await;
    let authorized_nonmatch = make_object_group(
        &pool,
        tenant_id,
        "active",
        json!({"marker": marker, "site": "south"}),
    )
    .await;
    grant_read(&pool, tenant_id, subject_id, authorized_match).await;
    grant_read(&pool, tenant_id, subject_id, authorized_nonmatch).await;

    let response = schema
        .execute(authed_as(
            subject_id,
            format!(
                r#"
            {{
              groups(attributesContains: {{ marker: "{marker}", site: "north" }}) {{
                items {{ id }}
                total
              }}
            }}
            "#
            ),
        ))
        .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let (ids, total) = listing(&response.data.into_json().expect("json data"), "groups");

    assert_eq!(total, 1);
    assert_eq!(ids, vec![authorized_match.to_string()]);
    assert!(!ids.contains(&unauthorized_match.to_string()));
    assert!(!ids.contains(&authorized_nonmatch.to_string()));
}

/// The repository call the resolver makes on the deleted branch: a `None`
/// filter must leave the listing untouched.
#[tokio::test]
#[ignore]
async fn list_entities_without_attributes_contains_is_unfiltered() {
    let pool = common::pool().await;
    let tenant_id = make_tenant(&pool, "m29-entity-attrs-none").await;
    let marker = format!("m29-{}", Uuid::new_v4());

    let pending = make_entity(
        &pool,
        Some(tenant_id),
        "device",
        "active",
        json!({"marker": marker, "provisioning_state": "pending"}),
    )
    .await;
    let provisioned = make_entity(
        &pool,
        Some(tenant_id),
        "device",
        "active",
        json!({"marker": marker, "provisioning_state": "provisioned"}),
    )
    .await;

    let list = atom::identity::repo::list_entities(
        &pool,
        atom::models::entity::ListEntities {
            id: None,
            q: None,
            kind: None,
            external_id: None,
            profile_id: None,
            tenant_id: Some(tenant_id),
            attributes_contains: None,
            status: None,
            deleted: DeletedFilter::Live,
            parent_group_id: None,
            include_descendants: false,
            limit: 50,
            offset: 0,
            order: Default::default(),
            dir: Default::default(),
        },
    )
    .await
    .expect("list entities");

    assert_eq!(list.total, 2);
    let ids: Vec<Uuid> = list.items.iter().map(|entity| entity.id).collect();
    assert!(ids.contains(&pending));
    assert!(ids.contains(&provisioned));
}
