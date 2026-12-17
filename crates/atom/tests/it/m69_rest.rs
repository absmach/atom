//! Tenants, members, invitations and entities over REST: what each route does and
//! answers, beside GraphQL. On PostgreSQL and SQLite.

use axum::http::{Method, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::common::{app::World, db::query_as, make_platform_admin, pool};

/// The answer to a request that must come back with `status`.
async fn ask(
    w: &World,
    token: &str,
    status: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> Value {
    let (got, answer) = w.send(method.clone(), path, token, body).await;
    assert_eq!(got.as_u16(), status, "{method} {path}: {answer}");
    answer
}

fn ids(list: &Value) -> Vec<&str> {
    let items = list["items"].as_array().expect("items").iter();
    items.map(|item| item["id"].as_str().expect("id")).collect()
}

#[tokio::test]
#[ignore]
async fn a_tenant_is_managed_over_rest() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let (ada, ada_t) = w.person("ada").await;
    let (_, bob_t) = w.person("bob").await;
    make_platform_admin(&db, ada).await;
    let name = format!("Acme {}", Uuid::new_v4());

    let body = json!({ "name": name, "alias": null });
    let made = ask(&w, &ada_t, 201, Method::POST, "/tenants", Some(body)).await;
    let id = made["id"].as_str().expect("id");
    assert_eq!(made["name"], name.as_str());
    assert_eq!(made["status"], "active");
    let tenant = format!("/tenants/{id}");

    // GraphQL has the same tenant.
    let query = json!({ "query": format!(r#"{{ tenant(id: "{id}") {{ name status }} }}"#) });
    let same = ask(&w, &ada_t, 200, Method::POST, "/graphql", Some(query)).await;
    let expected = json!({ "name": name, "status": "active" });
    assert_eq!(same["data"]["tenant"], expected);

    let found = format!("/tenants?id={id}&limit=1&order=name&dir=asc");
    let list = ask(&w, &ada_t, 200, Method::GET, &found, None).await;
    assert_eq!((ids(&list), &list["total"]), (vec![id], &json!(1)));
    let roles = format!("{tenant}/my-roles");
    let roles = ask(&w, &ada_t, 200, Method::GET, &roles, None).await;
    assert_eq!(roles, json!({ "roles": ["admin"] }));

    // Only what is given changes; a null alias clears it.
    let alias = format!("a-{}", &id[..8]);
    let body = Some(json!({ "alias": alias }));
    let changed = ask(&w, &ada_t, 200, Method::PATCH, &tenant, body).await;
    assert_eq!(
        (&changed["name"], &changed["alias"]),
        (&json!(name), &json!(alias))
    );
    let body = Some(json!({ "alias": null }));
    let changed = ask(&w, &ada_t, 200, Method::PATCH, &tenant, body).await;
    assert_eq!(changed["alias"], Value::Null);

    // Bob is no member: to him the tenant is not listed and not readable.
    let list = ask(&w, &bob_t, 200, Method::GET, &found, None).await;
    assert_eq!(ids(&list), Vec::<&str>::new());
    let refused = json!({ "error": "forbidden", "code": "FORBIDDEN" });
    for (method, path, body) in [
        (Method::GET, tenant.clone(), None),
        (
            Method::PATCH,
            tenant.clone(),
            Some(json!({ "name": "Mine" })),
        ),
        (Method::DELETE, tenant.clone(), None),
        (Method::POST, format!("{tenant}/purge"), None),
    ] {
        assert_eq!(ask(&w, &bob_t, 403, method, &path, body).await, refused);
    }

    for (verb, status) in [
        ("disable", "inactive"),
        ("freeze", "frozen"),
        ("enable", "active"),
    ] {
        let path = format!("{tenant}/{verb}");
        let changed = ask(&w, &ada_t, 200, Method::POST, &path, None).await;
        assert_eq!(changed["status"], status, "{verb}");
    }
    let restore = format!("{tenant}/restore");
    let purge = format!("{tenant}/purge");
    ask(&w, &ada_t, 204, Method::DELETE, &tenant, None).await;
    ask(&w, &ada_t, 404, Method::GET, &tenant, None).await;
    let back = ask(&w, &ada_t, 200, Method::POST, &restore, None).await;
    assert_eq!(back["status"], "active");
    ask(&w, &ada_t, 204, Method::DELETE, &tenant, None).await;
    ask(&w, &ada_t, 204, Method::POST, &purge, None).await;
    let gone = ask(&w, &ada_t, 404, Method::POST, &restore, None).await;
    assert_eq!(gone["code"], "NOT_FOUND");
}

#[tokio::test]
#[ignore]
async fn members_and_invitations_are_managed_over_rest() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let acme = w.tenant("Acme").await;
    let (ada, ada_t) = w.person("ada").await;
    w.join(acme, ada, "admin").await;
    let (bob, bob_t) = w.person("bob").await;
    let (cleo, cleo_t) = w.person("cleo").await;
    let members = format!("/tenants/{acme}/members");
    let one = format!("{members}/{bob}");
    let mine = format!("/tenants/{acme}/my-roles");

    let found = format!("/tenants/{acme}/assignable-entities?q=bob-&limit=20");
    let found = ask(&w, &ada_t, 200, Method::GET, &found, None).await;
    assert!(found["total"].as_i64() >= Some(1), "{found}");
    ask(&w, &ada_t, 204, Method::PUT, &one, Some(json!({}))).await;
    let roles = ask(&w, &bob_t, 200, Method::GET, &mine, None).await;
    assert_eq!(roles, json!({ "roles": [] }));
    let body = Some(json!({ "roles": ["admin"] }));
    ask(&w, &ada_t, 204, Method::PATCH, &one, body).await;
    let roles = ask(&w, &bob_t, 200, Method::GET, &mine, None).await;
    assert_eq!(roles, json!({ "roles": ["admin"] }));
    let list = ask(&w, &ada_t, 200, Method::GET, &members, None).await;
    assert_eq!(list["total"], 2);
    ask(&w, &ada_t, 204, Method::DELETE, &one, None).await;
    ask(&w, &ada_t, 404, Method::DELETE, &one, None).await;
    ask(&w, &bob_t, 403, Method::GET, &members, None).await;

    let invitations = format!("/tenants/{acme}/invitations");
    let invite = |who: Uuid| Some(json!({ "invitee_user_id": who, "roles": ["admin"] }));
    ask(&w, &bob_t, 403, Method::POST, &invitations, invite(cleo)).await;
    let made = ask(&w, &ada_t, 201, Method::POST, &invitations, invite(bob)).await;
    assert_eq!(made["invitee_user_id"], json!(bob));
    assert_eq!(made["roles"], json!(["admin"]));
    let id = made["id"].as_str().expect("id");
    let pending = format!("{invitations}?state=pending");
    let list = ask(&w, &ada_t, 200, Method::GET, &pending, None).await;
    assert_eq!(ids(&list), [id]);
    let list = ask(&w, &bob_t, 200, Method::GET, "/invitations", None).await;
    assert_eq!(ids(&list), [id]);

    let accept = format!("{invitations}/accept");
    let reject = format!("{invitations}/reject");
    let revoke = format!("{invitations}/{id}");
    ask(&w, &bob_t, 204, Method::POST, &reject, None).await;
    let late = ask(&w, &bob_t, 400, Method::POST, &accept, None).await;
    let rejected = json!({ "error": "invitation already rejected", "code": "BAD_REQUEST" });
    assert_eq!(late, rejected);
    ask(&w, &ada_t, 201, Method::POST, &invitations, invite(bob)).await;
    ask(&w, &ada_t, 204, Method::DELETE, &revoke, None).await;
    ask(&w, &ada_t, 201, Method::POST, &invitations, invite(bob)).await;
    ask(&w, &bob_t, 204, Method::POST, &accept, None).await;
    let roles = ask(&w, &bob_t, 200, Method::GET, &mine, None).await;
    assert_eq!(roles, json!({ "roles": ["admin"] }));

    // By the token of the email, which only the invitee gets.
    let invited = atom::tenants::repo::create_invitation(
        &db,
        false,
        acme,
        ada,
        atom::models::tenant::CreateTenantInvitation {
            invitee_user_id: Some(cleo),
            invitee_email: None,
            roles: vec![],
        },
        3600,
    );
    let token = json!({ "token": invited.await.expect("invitation").token });
    let path = "/invitations/accept";
    ask(&w, &bob_t, 400, Method::POST, path, Some(token.clone())).await;
    let joined = ask(&w, &cleo_t, 200, Method::POST, path, Some(token)).await;
    assert_eq!(joined, json!({ "tenant_id": acme }));
}

#[tokio::test]
#[ignore]
async fn entities_are_managed_over_rest() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let (ada, ada_t) = w.person("ada").await;
    let (_, bob_t) = w.person("bob").await;
    make_platform_admin(&db, ada).await;
    let acme = w.tenant("Acme").await;

    let serial = format!("SN-{acme}");
    let body =
        json!({ "kind": "device", "name": "Pump", "tenant_id": acme, "external_id": serial });
    let made = ask(
        &w,
        &ada_t,
        201,
        Method::POST,
        "/entities",
        Some(body.clone()),
    )
    .await;
    let id = made["id"].as_str().expect("id");
    assert_eq!(
        (&made["kind"], &made["status"]),
        (&json!("device"), &json!("active"))
    );
    let twice = ask(&w, &ada_t, 409, Method::POST, "/entities", Some(body)).await;
    assert_eq!(twice["code"], "CONFLICT");
    let pump = format!("/entities/{id}");

    for filter in [
        format!("tenant_id={acme}&kind=device&status=active&order=name&dir=asc"),
        format!("external_id={serial}"),
        format!("id={id}&q=pum&limit=1"),
    ] {
        let found = format!("/entities?{filter}");
        let list = ask(&w, &ada_t, 200, Method::GET, &found, None).await;
        assert_eq!(
            (ids(&list), &list["total"]),
            (vec![id], &json!(1)),
            "{filter}"
        );
    }
    let other = format!("/entities?tenant_id={acme}&kind=human");
    let list = ask(&w, &ada_t, 200, Method::GET, &other, None).await;
    assert_eq!(list["total"], 0);

    // Only what is given changes; a null external id clears it.
    let body = Some(json!({ "external_id": null }));
    let changed = ask(&w, &ada_t, 200, Method::PATCH, &pump, body).await;
    assert_eq!(
        (&changed["name"], &changed["external_id"]),
        (&json!("Pump"), &Value::Null)
    );

    // Bob is not in the tenant.
    let list = ask(
        &w,
        &bob_t,
        200,
        Method::GET,
        &format!("/entities?id={id}"),
        None,
    )
    .await;
    assert_eq!(list["total"], 0);
    let refused = json!({ "error": "forbidden", "code": "FORBIDDEN" });
    for (method, path, body) in [
        (Method::GET, pump.clone(), None),
        (Method::PATCH, pump.clone(), Some(json!({ "name": "Mine" }))),
        (Method::DELETE, pump.clone(), None),
        (Method::POST, format!("{pump}/disable"), None),
        (Method::POST, format!("{pump}/restore"), None),
        (Method::GET, format!("{pump}/owned"), None),
    ] {
        assert_eq!(
            ask(&w, &bob_t, 403, method, &path, body).await,
            refused,
            "{path}"
        );
    }

    for (verb, status) in [("disable", "inactive"), ("enable", "active")] {
        let path = format!("{pump}/{verb}");
        let changed = ask(&w, &ada_t, 200, Method::POST, &path, None).await;
        assert_eq!(changed["status"], status);
    }
    ask(&w, &ada_t, 204, Method::DELETE, &pump, None).await;
    ask(&w, &ada_t, 404, Method::GET, &pump, None).await;
    let restore = format!("{pump}/restore");
    let back = ask(&w, &ada_t, 200, Method::POST, &restore, None).await;
    assert_eq!(
        (&back["id"], &back["status"]),
        (&json!(id), &json!("active"))
    );
    ask(&w, &ada_t, 204, Method::DELETE, &pump, None).await;
    let purge = format!("{pump}/purge");
    ask(&w, &ada_t, 204, Method::POST, &purge, None).await;
    ask(&w, &ada_t, 404, Method::POST, &restore, None).await;
}

/// Who answers for an entity is recorded with each change, in the audit log
/// and as an event; a change that did nothing is not.
#[tokio::test]
#[ignore]
async fn ownership_is_managed_and_recorded() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let (ada, ada_t) = w.person("ada").await;
    let (_, bob_t) = w.person("bob").await;
    make_platform_admin(&db, ada).await;
    let acme = w.tenant("Acme").await;
    let pump = w.device(acme, "Pump").await;
    let owned = format!("/entities/{ada}/owned");
    let one = format!("{owned}/{pump}");

    ask(&w, &bob_t, 403, Method::PUT, &one, Some(json!({}))).await;
    let added = ask(&w, &ada_t, 200, Method::PUT, &one, Some(json!({}))).await;
    assert_eq!(added["relation"], "owner");
    let body = Some(json!({ "relation": "maintainer" }));
    let added = ask(&w, &ada_t, 200, Method::PUT, &one, body).await;
    assert_eq!(added["relation"], "maintainer");
    let list = ask(&w, &ada_t, 200, Method::GET, &owned, None).await;
    assert_eq!(
        (ids(&list), &list["total"]),
        (vec![pump.to_string().as_str()], &json!(1))
    );
    ask(&w, &ada_t, 204, Method::DELETE, &one, None).await;
    ask(&w, &ada_t, 204, Method::DELETE, &one, None).await;

    let done = [
        ("entity_ownership.add", "owner"),
        ("entity_ownership.add", "maintainer"),
        ("entity_ownership.remove", "maintainer"),
    ]
    .map(|(event, relation)| {
        let details = json!({ "owner_id": ada, "relation": relation });
        (event.to_string(), details)
    });
    for (table, sql, sqlite) in [
        (
            "events",
            "SELECT event, payload->'details' FROM event_outbox
              WHERE tenant_id = $1 AND payload->>'outcome' = 'allow' ORDER BY created_at",
            "SELECT event, payload->'details' FROM event_outbox
              WHERE tenant_id = $1 AND payload->>'outcome' = 'allow' ORDER BY rowid",
        ),
        (
            "audit",
            "SELECT event, details FROM audit_logs
              WHERE tenant_id = $1 AND outcome = 'allow' ORDER BY created_at",
            "SELECT event, details FROM audit_logs
              WHERE tenant_id = $1 AND outcome = 'allow' ORDER BY rowid",
        ),
    ] {
        let rows = query_as::<(String, sqlx::types::Json<Value>)>(sql, sqlite).bind(acme);
        let rows = rows.fetch_all(&db).await.expect(table);
        let rows: Vec<_> = rows
            .into_iter()
            .map(|(e, details)| (e, details.0))
            .collect();
        assert_eq!(rows, done, "{table}");
    }
}

/// A request that cannot be read, or comes from nobody, is refused in JSON
/// with a code, like any other.
#[tokio::test]
#[ignore]
async fn a_bad_request_is_refused_in_json() {
    let w = World::start(pool().await).await;
    let (_, ada_t) = w.person("ada").await;
    for (method, path, body) in [
        (Method::GET, "/tenants/not-an-id", None),
        (Method::GET, "/tenants?limit=many", None),
        (Method::GET, "/tenants?nmae=acme", None),
        (Method::GET, "/entities?kind=robot", None),
        (Method::POST, "/tenants", Some(json!({}))),
        (
            Method::POST,
            "/tenants",
            Some(json!({ "name": "Acme", "lias": "acme" })),
        ),
        (Method::POST, "/invitations/accept", Some(json!([]))),
    ] {
        let (status, answer) = w.send(method, path, &ada_t, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {answer}");
        assert_eq!(answer["code"], "BAD_REQUEST", "{path}");
        assert!(answer["error"].is_string(), "{path}");
    }
    let (status, answer) = w.send(Method::GET, "/tenants", "not-a-token", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{answer}");
    assert_eq!(answer["code"], "UNAUTHENTICATED");
}
