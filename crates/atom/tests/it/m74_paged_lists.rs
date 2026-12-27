//! Every row of Atom's paged lists is on one page, also when many were made
//! at the same moment, as by an import.

use crate::common::{self, db::query};

use atom::admin;
use atom::api_endpoints::repo::list_api_endpoint_executions;
use atom::db::Database;
use atom::identity::access_tokens::{list_access_tokens, ListAccessTokens};
use atom::models::{
    access::{AuditQuery, ExpiringCredentialsQuery},
    api_endpoint::ListApiEndpointExecutions,
    tenant::ListTenantInvitations,
};
use atom::tenants::repo;
use std::future::Future;
use uuid::Uuid;

const ROWS: usize = 25;
const PAGE: i64 = 7;

async fn run(pool: &Database, sql: &str, ids: &[Uuid]) {
    let q = ids.iter().fold(query(sql), |q, id| q.bind(*id));
    q.execute(pool)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
}

async fn tenant(pool: &Database) -> Uuid {
    let id = Uuid::new_v4();
    let sql = "INSERT INTO tenants (id, name) VALUES ($1, $2)";
    let q = query(sql).bind(id).bind(format!("m74-{id}"));
    q.execute(pool).await.expect("insert tenant");
    id
}

async fn human(pool: &Database, home: Uuid) -> Uuid {
    let id = Uuid::new_v4();
    query("INSERT INTO entities (id, kind, name, tenant_id, status) VALUES ($1, 'human', $2, $3, 'active')")
        .bind(id)
        .bind(format!("m74-{home}-{id}"))
        .bind(home)
        .execute(pool)
        .await
        .expect("insert human");
    id
}

/// The rows of `table` that `column` ties to `id` were all made at once.
async fn at_once(pool: &Database, table: &str, column: &str, id: Uuid) {
    let first = format!("SELECT min(created_at) FROM {table} WHERE {column} = $1");
    let sql = format!("UPDATE {table} SET created_at = ({first}) WHERE {column} = $1");
    run(pool, &sql, &[id]).await;
}

/// All pages of a list, put together, hold each row once, in the order of ids.
async fn whole<F: Future<Output = Vec<Uuid>>>(what: &str, page: impl Fn(i64) -> F) {
    let mut found = Vec::new();
    for offset in (0..).step_by(PAGE as usize) {
        let rows = page(offset).await;
        if rows.is_empty() {
            break;
        }
        found.extend(rows);
    }
    let mut each = found.clone();
    each.sort();
    each.dedup();
    assert_eq!(each.len(), ROWS, "{what}");
    assert_eq!(found, each, "{what}");
}

#[tokio::test]
#[ignore]
async fn a_row_is_on_one_page_whatever_was_made_with_it() {
    let pool = &common::pool().await;
    let (home, other) = (tenant(pool).await, tenant(pool).await);
    let mut people = Vec::new();
    for _ in 0..ROWS {
        people.push(human(pool, home).await);
    }
    at_once(pool, "human", "tenant_id", home).await;
    let one = people[0];

    let member = "INSERT INTO tenant_memberships (tenant_id, principal_kind, principal_id, status)
                  VALUES ($1, 'human', $2, 'active')";
    let invitation = "INSERT INTO tenant_invitations (id, tenant_id, invitee_user_id, invited_by)
                      VALUES ($1, $2, $3, $4)";
    for p in &people {
        run(pool, member, &[home, *p]).await;
        run(pool, invitation, &[Uuid::new_v4(), other, *p, one]).await;
    }
    at_once(pool, "tenant_invitations", "tenant_id", other).await;
    whole("members", |offset| async move {
        let list = repo::list_tenant_members(pool, home, None, None, None, PAGE, offset).await;
        list.unwrap().items.iter().map(|e| e.id).collect()
    })
    .await;
    whole("people to add", |offset| async move {
        let q = format!("m74-{home}");
        let list = repo::list_tenant_assignable_entities(pool, other, q, PAGE, offset).await;
        list.unwrap().items.iter().map(|e| e.id).collect()
    })
    .await;
    let invitations = |offset| ListTenantInvitations {
        state: None,
        limit: PAGE,
        offset,
    };
    whole("a tenant's invitations", |offset| async move {
        let list = repo::list_tenant_invitations(pool, other, invitations(offset)).await;
        list.unwrap().items.iter().map(|i| i.id).collect()
    })
    .await;

    let guest = human(pool, other).await;
    for _ in 0..ROWS {
        let to = tenant(pool).await;
        run(pool, invitation, &[Uuid::new_v4(), to, guest, one]).await;
    }
    at_once(pool, "tenant_invitations", "invitee_user_id", guest).await;
    whole("a person's invitations", |offset| async move {
        let list = repo::list_user_invitations(pool, guest, invitations(offset)).await;
        list.unwrap().items.iter().map(|i| i.id).collect()
    })
    .await;

    let token = "INSERT INTO credentials (id, entity_id, kind, expires_at)
                 SELECT $1, $2, 'access_token', created_at FROM tenants WHERE id = $3";
    let audit = "INSERT INTO audit_logs (id, tenant_id, event, outcome)
                 VALUES ($1, $2, 'm74.test', 'allow')";
    let ran = "INSERT INTO api_endpoint_executions (id, endpoint_id, status)
               VALUES ($1, $2, 'success')";
    let endpoint = Uuid::new_v4();
    let sql = "INSERT INTO api_endpoints (id, tenant_id, key, name, method, path, operation_kind, graphql)
               VALUES ($1, $2, 'm74', 'm74', 'GET', '/m74', 'query', '{ health }')";
    run(pool, sql, &[endpoint, home]).await;
    for _ in 0..ROWS {
        run(pool, token, &[Uuid::new_v4(), one, home]).await;
        run(pool, audit, &[Uuid::new_v4(), home]).await;
        run(pool, ran, &[Uuid::new_v4(), endpoint]).await;
    }
    at_once(pool, "credentials", "entity_id", one).await;
    at_once(pool, "audit_logs", "tenant_id", home).await;
    at_once(pool, "api_endpoint_executions", "endpoint_id", endpoint).await;
    whole("access tokens", |offset| async move {
        let params = ListAccessTokens {
            status: None,
            limit: PAGE,
            offset,
        };
        let list = list_access_tokens(pool, one, params).await;
        list.unwrap().0.iter().map(|t| t.credential_id).collect()
    })
    .await;
    whole("expiring credentials", |offset| async move {
        let params = ExpiringCredentialsQuery {
            days: 1,
            entity_id: Some(one),
            kind: None,
            limit: PAGE,
            offset,
        };
        let list = admin::expiring_credentials(pool, params).await;
        list.unwrap().items.iter().map(|c| c.id).collect()
    })
    .await;
    whole("the audit log", |offset| async move {
        let params = AuditQuery {
            actor_entity_id: None,
            tenant_id: Some(home),
            target_kind: None,
            target_id: None,
            event: Some("m74.test".into()),
            outcome: None,
            from: None,
            to: None,
            limit: PAGE,
            offset,
        };
        let list = admin::audit_logs(pool, params, None).await;
        list.unwrap().items.iter().map(|a| a.id).collect()
    })
    .await;
    whole("runs of an endpoint", |offset| async move {
        let params = ListApiEndpointExecutions {
            endpoint_id: endpoint,
            limit: PAGE,
            offset,
        };
        let list = list_api_endpoint_executions(pool, params).await;
        list.unwrap().items.iter().map(|x| x.id).collect()
    })
    .await;
}
