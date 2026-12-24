//! Tenants, members, invitations and entities over REST: what each route does and
//! answers, beside GraphQL. On PostgreSQL and SQLite.

use axum::{
    body::Body,
    http::{header, Method, Request, StatusCode},
};
use serde_json::{json, Value};
use tower::ServiceExt as _;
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

    // Who holds which roles: the tenant's, for its admins, and one's own.
    let of_tenant = format!("/memberships?tenant_id={acme}&limit=1");
    let list = ask(&w, &ada_t, 200, Method::GET, &of_tenant, None).await;
    assert_eq!(
        (&list["total"], list["items"].as_array().map(Vec::len)),
        (&json!(2), Some(1))
    );
    let of_bob = format!("/memberships?entity_id={bob}");
    let held = json!({ "items": [{ "tenant_id": acme, "entity_id": bob, "roles": ["admin"] }], "total": 1 });
    assert_eq!(ask(&w, &bob_t, 200, Method::GET, &of_bob, None).await, held);
    let both = format!("{of_bob}&tenant_id={acme}");
    assert_eq!(ask(&w, &ada_t, 200, Method::GET, &both, None).await, held);
    // Another person's across tenants, everyone's, and a stranger's look.
    for (who, path) in [
        (&ada_t, of_bob.as_str()),
        (&ada_t, "/memberships"),
        (&cleo_t, of_tenant.as_str()),
    ] {
        ask(&w, who, 403, Method::GET, path, None).await;
    }
    ask(&w, &ada_t, 204, Method::DELETE, &one, None).await;
    let list = ask(&w, &bob_t, 200, Method::GET, &of_bob, None).await;
    assert_eq!(list["total"], 0);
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
        let rows = query_as::<(String, sqlx::types::Json<Value>)>(sql)
            .on_sqlite(sqlite)
            .bind(acme);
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

#[tokio::test]
#[ignore]
async fn an_entitys_credentials_are_managed_over_rest() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let (ada, ada_t) = w.person("ada").await;
    let (_, bob_t) = w.person("bob").await;
    make_platform_admin(&db, ada).await;
    let name = format!("meter-{}", Uuid::new_v4());
    let body = json!({ "kind": "device", "name": name });
    let device = ask(&w, &ada_t, 201, Method::POST, "/entities", Some(body)).await;
    let id = device["id"].as_str().expect("id");
    let credentials = format!("/entities/{id}/credentials");
    let password = format!("/entities/{id}/password");

    // A password set again replaces the one before: only the last signs in.
    for secret in ["first-secret", "second-secret"] {
        let body = Some(json!({ "password": secret }));
        ask(&w, &ada_t, 204, Method::PUT, &password, body).await;
    }
    assert_eq!(
        w.sign_in(id, "first-secret").await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(w.sign_in(id, "second-secret").await.0, StatusCode::OK);
    let list = ask(&w, &ada_t, 200, Method::GET, &credentials, None).await;
    let state = |item: &Value| (item["kind"].clone(), item["status"].clone());
    let mut states: Vec<_> = list["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(state)
        .collect();
    states.sort_by_key(|s| s.1.to_string());
    let password_in = |status: &str| (json!("password"), json!(status));
    assert_eq!(states, vec![password_in("active"), password_in("revoked")]);
    assert_eq!(list["total"], 2);

    // A shared key is shown, revealed again, and revoked.
    let keys = format!("/entities/{id}/shared-keys");
    let body = Some(json!({ "description": "meter" }));
    let made = ask(&w, &ada_t, 201, Method::POST, &keys, body).await;
    let key_id = made["credential_id"].as_str().expect("credential_id");
    let reveal = format!("{keys}/{key_id}/reveal");
    let again = ask(&w, &ada_t, 200, Method::POST, &reveal, None).await;
    assert_eq!(
        (&again["key"], &again["credential_id"]),
        (&made["key"], &made["credential_id"])
    );

    // A key that would be born expired, and a field there is not, are refused.
    let past = Some(json!({ "expires_at": "2020-01-01T00:00:00Z" }));
    let refused = ask(&w, &ada_t, 400, Method::POST, &keys, past).await;
    assert_eq!(
        refused["error"],
        "shared key expiration must be in the future"
    );
    ask(
        &w,
        &ada_t,
        400,
        Method::POST,
        &keys,
        Some(json!({ "secret": "x" })),
    )
    .await;

    // Bob manages none of it.
    let forbidden = json!({ "error": "forbidden", "code": "FORBIDDEN" });
    for (method, path, body) in [
        (Method::GET, credentials.clone(), None),
        (Method::POST, reveal.clone(), None),
        (
            Method::PUT,
            password.clone(),
            Some(json!({ "password": "bobs" })),
        ),
        (Method::DELETE, format!("{credentials}/{key_id}"), None),
    ] {
        assert_eq!(ask(&w, &bob_t, 403, method, &path, body).await, forbidden);
    }

    ask(
        &w,
        &ada_t,
        204,
        Method::DELETE,
        &format!("{credentials}/{key_id}"),
        None,
    )
    .await;
    let revoked = ask(&w, &ada_t, 401, Method::POST, &reveal, None).await;
    assert_eq!(revoked["error"], "shared key revoked");
}

#[tokio::test]
#[ignore]
async fn access_tokens_are_managed_over_rest() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let (ada, ada_t) = w.person("ada").await;
    let (_, bob_t) = w.person("bob").await;

    let reads = json!([{ "model": "Device", "action": "read" }]);
    let body = Some(json!({ "name": "ci", "scopes": reads }));
    let made = ask(&w, &ada_t, 201, Method::POST, "/access-tokens", body).await;
    let token = made["token"].as_str().expect("token");
    let id = made["credential_id"].as_str().expect("credential_id");
    let one = format!("/access-tokens/{id}");

    let list = ask(
        &w,
        &ada_t,
        200,
        Method::GET,
        "/access-tokens?status=active",
        None,
    )
    .await;
    assert_eq!(list["total"], 1);
    let scope =
        json!({ "model": "Device", "action": "read", "tenant_id": null, "record_id": null });
    assert_eq!(list["items"][0]["scopes"], json!([scope]));
    assert_eq!(list["items"][0]["scoped"], true);

    let updates = json!({ "scopes": [{ "model": "Device", "action": "update" }] });
    let scopes = format!("{one}/scopes");
    ask(&w, &ada_t, 204, Method::PUT, &scopes, Some(updates.clone())).await;
    let list = ask(&w, &ada_t, 200, Method::GET, "/access-tokens", None).await;
    assert_eq!(list["items"][0]["scopes"][0]["action"], "update");

    // The token cannot change itself, and Bob cannot touch it.
    let forbidden = json!({ "error": "forbidden", "code": "FORBIDDEN" });
    let theirs = format!("/access-tokens?subject_id={ada}");
    for (who, method, path, body) in [
        (token, Method::PUT, scopes.clone(), Some(updates.clone())),
        (token, Method::DELETE, one.clone(), None),
        (bob_t.as_str(), Method::GET, theirs, None),
        (bob_t.as_str(), Method::DELETE, one.clone(), None),
    ] {
        assert_eq!(ask(&w, who, 403, method, &path, body).await, forbidden);
    }

    // An unscoped token carries no scopes.
    let body = json!({ "name": "full", "scoped": false, "scopes": [{ "model": "Device", "action": "read" }] });
    let refused = ask(&w, &ada_t, 400, Method::POST, "/access-tokens", Some(body)).await;
    assert_eq!(
        refused["error"],
        "unscoped access token must not carry scopes"
    );
    let paged = "/access-tokens?status=gone";
    ask(&w, &ada_t, 400, Method::GET, paged, None).await;

    ask(&w, &ada_t, 204, Method::DELETE, &one, None).await;
    ask(&w, token, 401, Method::GET, "/access-tokens", None).await;
    let list = ask(
        &w,
        &ada_t,
        200,
        Method::GET,
        "/access-tokens?status=revoked",
        None,
    )
    .await;
    assert_eq!(list["total"], 1);
}

#[tokio::test]
#[ignore]
async fn a_password_is_changed_with_the_current_one() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let (ada, ada_t, email) = w.person_and_email("ada").await;
    let (_, other) = w.sign_in(&email, World::PASSWORD).await;
    let other = other.expect("second session");
    let change = "/auth/password/change";

    let wrong = json!({ "current_password": "not-it", "new_password": "Changed-Pass-1934!" });
    let refused = ask(&w, &ada_t, 401, Method::POST, change, Some(wrong.clone())).await;
    assert_eq!(refused["error"], "current password is incorrect");
    let right =
        json!({ "current_password": World::PASSWORD, "new_password": "Changed-Pass-1934!" });
    ask(&w, &ada_t, 204, Method::POST, change, Some(right)).await;

    // The session it was changed from stays; the other ends.
    ask(&w, &ada_t, 200, Method::GET, "/access-tokens", None).await;
    ask(&w, &other, 401, Method::GET, "/access-tokens", None).await;
    assert_eq!(
        w.sign_in(&email, World::PASSWORD).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        w.sign_in(&email, "Changed-Pass-1934!").await.0,
        StatusCode::OK
    );

    // Who holds a session can neither set the password anew nor revoke it.
    let password = format!("/entities/{ada}/password");
    let body = Some(json!({ "password": "Taken-Over-4471!" }));
    let refused = ask(&w, &ada_t, 409, Method::PUT, &password, body).await;
    assert_eq!(
        refused["error"],
        "a password is already set: change it with the current password"
    );
    let credentials = format!("/entities/{ada}/credentials");
    let list = ask(&w, &ada_t, 200, Method::GET, &credentials, None).await;
    let active = list["items"].as_array().expect("items").iter();
    let mut active = active.filter(|item| item["status"] == "active" && item["kind"] == "password");
    let current = active.next().expect("active password")["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(active.next().is_none());
    let revoke = format!("{credentials}/{current}");
    let refused = ask(&w, &ada_t, 409, Method::DELETE, &revoke, None).await;
    assert_eq!(
        refused["error"],
        "a password is changed with the current one, not revoked"
    );
    assert_eq!(
        w.sign_in(&email, "Changed-Pass-1934!").await.0,
        StatusCode::OK
    );

    // Wrong guesses are throttled like sign-ins: then even the right one waits.
    let limit = w.state.config.login_failure_limit;
    for _ in 1..limit {
        ask(&w, &ada_t, 401, Method::POST, change, Some(wrong.clone())).await;
    }
    let right =
        json!({ "current_password": "Changed-Pass-1934!", "new_password": "Third-Pass-7702!" });
    let throttled = ask(&w, &ada_t, 429, Method::POST, change, Some(right)).await;
    assert_eq!(throttled["code"], "RATE_LIMITED");
}

#[tokio::test]
#[ignore]
async fn certificates_and_authorities_are_managed_over_rest() {
    use crate::common::pki;
    let db = pool().await;
    let w = World::start_with(db.clone(), |config| {
        config.pki_generated_key_issuance_enabled = true;
    })
    .await;
    let (ada, ada_t) = w.person("ada").await;
    let (_, bob_t) = w.person("bob").await;
    make_platform_admin(&db, ada).await;
    let tenant = pki::create_tenant(&db, "rest-pki").await;
    let device = pki::create_entity(&db, tenant, "rest-pki-device").await;
    let root = pki::test_root("REST Root");
    let issuer = pki::provision_tenant_issuer(&db, &w.state.config, &root, tenant).await;

    // Authorities show what GraphQL shows, never their keys.
    let path = format!("/authorities?tenant_id={tenant}");
    let list = ask(&w, &ada_t, 200, Method::GET, &path, None).await;
    let listed = list.as_array().expect("authorities");
    assert!(listed.iter().any(|a| a["id"] == json!(issuer.id)), "{list}");
    let one = format!("/authorities/{}", issuer.id);
    let authority = ask(&w, &ada_t, 200, Method::GET, &one, None).await;
    assert_eq!(
        (&authority["kind"], &authority["status"]),
        (&json!("tenant_intermediate"), &json!("active"))
    );
    for secret in ["encrypted_private_key", "wrapped_dek", "key_reference"] {
        assert!(authority.get(secret).is_none(), "{secret} shown");
    }
    ask(&w, &bob_t, 403, Method::GET, &one, None).await;

    // A certificate with a one-time key: the key is shown once.
    let generated = format!("/entities/{device}/certificates/generated");
    let body = Some(json!({ "ttl_secs": 3600 }));
    let issued = ask(&w, &ada_t, 201, Method::POST, &generated, body).await;
    assert!(issued["private_key_pem"]
        .as_str()
        .is_some_and(|k| k.contains("PRIVATE KEY")));
    let first = issued["certificate"]["credential_id"]
        .as_str()
        .unwrap()
        .to_string();
    let cert = ask(
        &w,
        &ada_t,
        200,
        Method::GET,
        &format!("/certificates/{first}"),
        None,
    )
    .await;
    assert_eq!(cert["status"], "active");
    assert!(cert["renewal_due_at"].is_string(), "{cert}");
    assert!(cert.get("private_key_pem").is_none());
    let listed = format!("/certificates?entity_id={device}");
    let list = ask(&w, &ada_t, 200, Method::GET, &listed, None).await;
    assert_eq!(list["total"], 1);
    ask(
        &w,
        &bob_t,
        403,
        Method::GET,
        &format!("/certificates/{first}"),
        None,
    )
    .await;
    ask(
        &w,
        &ada_t,
        400,
        Method::GET,
        "/certificates?expires_from=soon",
        None,
    )
    .await;

    // From a CSR: the same idempotency key answers the same certificate.
    let key = rcgen::KeyPair::generate().unwrap();
    let csr = rcgen::CertificateParams::default()
        .serialize_request(&key)
        .unwrap()
        .pem()
        .unwrap();
    let from_csr = format!("/entities/{device}/certificates");
    let body = json!({ "csr_pem": csr, "idempotency_key": "rest-1" });
    let made = ask(&w, &ada_t, 201, Method::POST, &from_csr, Some(body.clone())).await;
    let again = ask(&w, &ada_t, 200, Method::POST, &from_csr, Some(body)).await;
    assert_eq!(
        made["certificate"]["credential_id"],
        again["certificate"]["credential_id"]
    );
    assert_eq!(again["idempotent_replay"], true);
    assert!(made["private_key_pem"].is_null());

    // Renewal with a new key, revoking the old certificate.
    let renew = format!("/certificates/{first}/renew/generated");
    let body = Some(json!({ "idempotency_key": "rest-renew", "revoke_old": true }));
    let renewed = ask(&w, &ada_t, 201, Method::POST, &renew, body).await;
    let second = renewed["certificate"]["credential_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(second, first);
    let old = ask(
        &w,
        &ada_t,
        200,
        Method::GET,
        &format!("/certificates/{first}"),
        None,
    )
    .await;
    assert_eq!(old["status"], "revoked");

    // A scoped token never renews or revokes, even the admin's own.
    let scopes = json!([{ "model": "Device", "action": "update" }]);
    let body = Some(json!({ "name": "pki", "scopes": scopes }));
    let made = ask(&w, &ada_t, 201, Method::POST, "/access-tokens", body).await;
    let scoped = made["token"].as_str().expect("token").to_string();
    let by_id = Some(json!({ "credential_id": second }));
    ask(
        &w,
        &scoped,
        403,
        Method::POST,
        "/certificates/revoke",
        by_id,
    )
    .await;
    let again = format!("/certificates/{second}/renew/generated");
    let body = Some(json!({ "idempotency_key": "scoped" }));
    ask(&w, &scoped, 403, Method::POST, &again, body).await;
    let body = Some(json!({ "tenant_id": tenant }));
    ask(
        &w,
        &scoped,
        403,
        Method::POST,
        "/certificates/bulk-revoke",
        body,
    )
    .await;
    ask(
        &w,
        &scoped,
        403,
        Method::POST,
        &format!("{one}/retire"),
        None,
    )
    .await;

    // Revocation takes exactly one selector; Bob may not revoke.
    let bad = ask(
        &w,
        &ada_t,
        400,
        Method::POST,
        "/certificates/revoke",
        Some(json!({})),
    )
    .await;
    assert_eq!(bad["code"], "BAD_REQUEST");
    let by_id = Some(json!({ "credential_id": second }));
    ask(
        &w,
        &bob_t,
        403,
        Method::POST,
        "/certificates/revoke",
        by_id.clone(),
    )
    .await;
    let revoked = ask(&w, &ada_t, 200, Method::POST, "/certificates/revoke", by_id).await;
    assert_eq!(revoked["certificate"]["status"], "revoked");
    assert_eq!(revoked["idempotent_replay"], false);

    // What the entity still holds goes at once.
    let entity_revoke = format!("/entities/{device}/certificates/revoke");
    let count = ask(
        &w,
        &ada_t,
        200,
        Method::POST,
        &entity_revoke,
        Some(json!({})),
    )
    .await;
    assert_eq!(count, json!({ "count": 1 }));
    let body = Some(json!({ "tenant_id": tenant }));
    let batch = ask(
        &w,
        &ada_t,
        200,
        Method::POST,
        "/certificates/bulk-revoke",
        body,
    )
    .await;
    assert_eq!(batch["complete"], true);

    // Retiring an authority.
    let retire = format!("{one}/retire");
    ask(&w, &bob_t, 403, Method::POST, &retire, None).await;
    let retiring = ask(&w, &ada_t, 200, Method::POST, &retire, None).await;
    assert_eq!(retiring["status"], "retiring");
}

#[tokio::test]
#[ignore]
async fn api_endpoints_are_managed_over_rest() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let (ada, ada_t) = w.person("ada").await;
    let (_, bob_t) = w.person("bob").await;
    make_platform_admin(&db, ada).await;

    let path = format!("/api/custom/rest-{}", Uuid::new_v4().simple());
    let body = json!({
        "key": format!("rest-{}", Uuid::new_v4().simple()),
        "name": "Health",
        "method": "get",
        "path": path,
        "operation_kind": "query",
        "graphql": "{ health }",
    });
    ask(
        &w,
        &bob_t,
        403,
        Method::POST,
        "/api-endpoints",
        Some(body.clone()),
    )
    .await;
    let mut odd = body.clone();
    odd["owner"] = json!("me");
    ask(&w, &ada_t, 400, Method::POST, "/api-endpoints", Some(odd)).await;
    let made = ask(&w, &ada_t, 201, Method::POST, "/api-endpoints", Some(body)).await;
    assert_eq!(
        (&made["method"], &made["status"], &made["auth_mode"]),
        (&json!("GET"), &json!("draft"), &json!("caller_context"))
    );
    assert_eq!(made["variables_mapping"], json!({}));
    let id = made["id"].as_str().expect("id").to_string();
    let one = format!("/api-endpoints/{id}");

    // Platform-wide endpoints are for who reads the platform.
    assert_eq!(
        ask(&w, &ada_t, 200, Method::GET, &one, None).await["path"],
        json!(path)
    );
    ask(&w, &bob_t, 403, Method::GET, &one, None).await;
    let list = ask(
        &w,
        &ada_t,
        200,
        Method::GET,
        "/api-endpoints?status=draft&limit=200",
        None,
    )
    .await;
    assert!(list["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["id"] == json!(id)));
    let theirs = ask(&w, &bob_t, 200, Method::GET, "/api-endpoints", None).await;
    assert_eq!(theirs["total"], 0, "{theirs}");
    ask(
        &w,
        &ada_t,
        400,
        Method::GET,
        "/api-endpoints?status=gone",
        None,
    )
    .await;

    // A service-context endpoint needs its service.
    let change = Some(json!({ "auth_mode": "service_context" }));
    ask(&w, &ada_t, 400, Method::PATCH, &one, change).await;
    let renamed = ask(
        &w,
        &ada_t,
        200,
        Method::PATCH,
        &one,
        Some(json!({ "name": "Up" })),
    )
    .await;
    assert_eq!(renamed["name"], "Up");
    ask(
        &w,
        &bob_t,
        403,
        Method::PATCH,
        &one,
        Some(json!({ "name": "Mine" })),
    )
    .await;

    // Enabled, it answers callers, and what it ran is listed.
    ask(
        &w,
        &bob_t,
        403,
        Method::POST,
        &format!("{one}/enable"),
        None,
    )
    .await;
    let enabled = ask(
        &w,
        &ada_t,
        200,
        Method::POST,
        &format!("{one}/enable"),
        None,
    )
    .await;
    assert_eq!(enabled["status"], "active");
    ask(&w, &ada_t, 200, Method::GET, &path, None).await;
    let runs = format!("{one}/executions?limit=5");
    let ran = ask(&w, &ada_t, 200, Method::GET, &runs, None).await;
    assert_eq!(ran["total"], 1, "{ran}");
    assert_eq!(ran["items"][0]["status"], "success");
    ask(&w, &bob_t, 403, Method::GET, &runs, None).await;
    let disabled = ask(
        &w,
        &ada_t,
        200,
        Method::POST,
        &format!("{one}/disable"),
        None,
    )
    .await;
    assert_eq!(disabled["status"], "disabled");

    // Activating by an update checks what enabling checks: a query stored
    // before a rule was added does not go live.
    crate::common::db::query("UPDATE api_endpoints SET graphql = $1 WHERE id = $2")
        .bind("{ __schema { types { name } } }")
        .bind(Uuid::parse_str(&id).unwrap())
        .execute(&db)
        .await
        .unwrap();
    let live = Some(json!({ "status": "active" }));
    ask(&w, &ada_t, 400, Method::PATCH, &one, live).await;
    ask(
        &w,
        &ada_t,
        400,
        Method::POST,
        &format!("{one}/enable"),
        None,
    )
    .await;
    ask(
        &w,
        &ada_t,
        404,
        Method::GET,
        &format!("/api-endpoints/{}", Uuid::new_v4()),
        None,
    )
    .await;
}

#[tokio::test]
#[ignore]
async fn the_platform_is_run_over_rest() {
    let db = pool().await;
    let w = World::start(db.clone()).await;
    let (ada, ada_t) = w.person("ada").await;
    let (bob, bob_t) = w.person("bob").await;
    make_platform_admin(&db, ada).await;

    // Bob administers a tenant, which only a platform admin makes: he reads
    // its audit, and no other.
    let name = format!("Audit {}", Uuid::new_v4());
    let made = ask(
        &w,
        &ada_t,
        201,
        Method::POST,
        "/tenants",
        Some(json!({ "name": name })),
    )
    .await;
    let tenant = made["id"].as_str().expect("id").to_string();
    w.join(Uuid::parse_str(&tenant).unwrap(), bob, "admin")
        .await;
    ask(
        &w,
        &bob_t,
        403,
        Method::POST,
        "/tenants",
        Some(json!({ "name": "Bob's" })),
    )
    .await;
    let other = format!("Other {}", Uuid::new_v4());
    let made = ask(
        &w,
        &ada_t,
        201,
        Method::POST,
        "/tenants",
        Some(json!({ "name": other })),
    )
    .await;
    let theirs = made["id"].as_str().expect("id").to_string();
    let event = format!("rest.audit.{}", Uuid::new_v4().simple());
    for (tenant, outcome) in [(&tenant, "allow"), (&theirs, "deny")] {
        crate::common::db::query(
            "INSERT INTO audit_logs (tenant_id, event, outcome) VALUES ($1, $2, $3)",
        )
        .bind(Uuid::parse_str(tenant).unwrap())
        .bind(&event)
        .bind(outcome)
        .execute(&db)
        .await
        .unwrap();
    }
    let mine = format!("/audit-logs?event={event}");
    let logs = ask(&w, &bob_t, 200, Method::GET, &mine, None).await;
    assert_eq!(logs["total"], 1, "{logs}");
    assert_eq!(logs["items"][0]["tenant_id"], json!(tenant));
    let all = ask(&w, &ada_t, 200, Method::GET, &mine, None).await;
    assert_eq!(all["total"], 2, "{all}");
    let denied = format!("{mine}&outcome=deny");
    let denied = ask(&w, &ada_t, 200, Method::GET, &denied, None).await;
    assert_eq!(denied["items"][0]["tenant_id"], json!(theirs));
    let not_mine = format!("/audit-logs?tenant_id={theirs}");
    ask(&w, &bob_t, 403, Method::GET, &not_mine, None).await;
    ask(
        &w,
        &ada_t,
        400,
        Method::GET,
        "/audit-logs?outcome=maybe",
        None,
    )
    .await;
    ask(&w, &ada_t, 400, Method::GET, "/audit-logs?actor=me", None).await;
    let entity = format!("/entities/{bob}/audit-logs");
    ask(&w, &ada_t, 200, Method::GET, &entity, None).await;

    // Credentials nearing expiry are the platform's to see.
    let expiring = ask(
        &w,
        &ada_t,
        200,
        Method::GET,
        "/credentials/expiring?days=7",
        None,
    )
    .await;
    assert!(
        expiring["items"].is_array() && expiring["total"].is_i64(),
        "{expiring}"
    );
    ask(&w, &bob_t, 403, Method::GET, "/credentials/expiring", None).await;

    // Platform roles: a caller sees its own; changing them is the platform's.
    let own = format!("/platform-roles?principal_id={bob}");
    assert_eq!(
        ask(&w, &bob_t, 200, Method::GET, &own, None).await,
        json!([])
    );
    ask(&w, &bob_t, 403, Method::GET, "/platform-roles", None).await;
    let role = format!("/platform-roles/{bob}/auditor");
    let grant = ask(&w, &ada_t, 200, Method::PUT, &role, None).await;
    assert_eq!(grant, json!({ "changed": true }));
    let again = ask(&w, &ada_t, 200, Method::PUT, &role, None).await;
    assert_eq!(again, json!({ "changed": false }));
    let held = ask(&w, &bob_t, 200, Method::GET, &own, None).await;
    assert_eq!(held[0]["role"], "auditor");
    ask(
        &w,
        &ada_t,
        400,
        Method::PUT,
        &format!("/platform-roles/{bob}/Auditor"),
        None,
    )
    .await;
    let self_grant = format!("/platform-roles/{bob}/atom-admin");
    ask(&w, &bob_t, 403, Method::PUT, &self_grant, None).await;
    let revoked = ask(&w, &ada_t, 200, Method::DELETE, &role, None).await;
    assert_eq!(revoked, json!({ "changed": true }));
    let gone = ask(&w, &ada_t, 200, Method::DELETE, &role, None).await;
    assert_eq!(gone, json!({ "changed": false }));

    // A refused change is recorded, as a granted one is.
    let refused: i64 = crate::common::db::query_scalar(
        r#"SELECT COUNT(*) FROM event_outbox
           WHERE event = 'platform_role.grant' AND actor_entity_id = $1
             AND payload->>'outcome' = 'deny'"#,
    )
    .on_sqlite(
        r#"SELECT COUNT(*) FROM event_outbox
           WHERE event = 'platform_role.grant' AND actor_entity_id = $1
             AND json_extract(payload, '$.outcome') = 'deny'"#,
    )
    .bind(bob)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(refused, 1);

    // Status and keys.
    let status = ask(&w, &ada_t, 200, Method::GET, "/system/status", None).await;
    assert!(
        status["version"].is_string() && status["database"]["status"].is_string(),
        "{status}"
    );
    ask(&w, &bob_t, 403, Method::GET, "/system/status", None).await;
    let keys = ask(&w, &ada_t, 200, Method::GET, "/signing-keys", None).await;
    let before = keys.as_array().expect("keys").len();
    assert!(
        keys[0]["kid"].is_string() && keys[0]["storage_mode"].is_string(),
        "{keys}"
    );
    assert!(keys[0].get("private_key_pem").is_none());
    ask(&w, &bob_t, 403, Method::POST, "/signing-keys/rotate", None).await;
    ask(&w, &ada_t, 204, Method::POST, "/signing-keys/rotate", None).await;
    let keys = ask(&w, &ada_t, 200, Method::GET, "/signing-keys", None).await;
    assert!(keys.as_array().unwrap().len() > before.min(1), "{keys}");

    // Checks: who may ask about whom, and how many at once.
    let record = Uuid::new_v4();
    let about_bob = json!({ "subject_id": bob, "model": "Device", "id": record, "action": "read" });
    let decision = ask(
        &w,
        &ada_t,
        200,
        Method::POST,
        "/authz/check",
        Some(about_bob.clone()),
    )
    .await;
    assert_eq!(decision["allowed"], false);
    assert!(decision["reason"].is_string());
    let about_ada = json!({ "subject_id": ada, "model": "Device", "id": record, "action": "read" });
    ask(
        &w,
        &bob_t,
        403,
        Method::POST,
        "/authz/check",
        Some(about_ada),
    )
    .await;
    let mut unknown = about_bob.clone();
    unknown["model"] = json!("Nothing");
    ask(&w, &ada_t, 400, Method::POST, "/authz/check", Some(unknown)).await;
    let mut odd = about_bob.clone();
    odd["context"] = json!({ "ip": 4 });
    ask(&w, &ada_t, 400, Method::POST, "/authz/check", Some(odd)).await;
    let three = json!([about_bob, about_bob, about_bob]);
    let answers = ask(
        &w,
        &ada_t,
        200,
        Method::POST,
        "/authz/check/bulk",
        Some(three),
    )
    .await;
    assert_eq!(answers.as_array().unwrap().len(), 3);
    let many = Value::Array(vec![about_bob.clone(); 21]);
    ask(
        &w,
        &ada_t,
        400,
        Method::POST,
        "/authz/check/bulk",
        Some(many),
    )
    .await;
    let explained = ask(
        &w,
        &ada_t,
        200,
        Method::POST,
        "/authz/explain",
        Some(about_bob.clone()),
    )
    .await;
    assert_eq!(explained["allowed"], false);
    assert!(explained["steps"].is_array(), "{explained}");
    ask(
        &w,
        &bob_t,
        403,
        Method::POST,
        "/authz/explain",
        Some(about_bob),
    )
    .await;
    let ids = json!({ "subject_id": bob, "model": "Device", "action": "read" });
    let page = ask(
        &w,
        &ada_t,
        200,
        Method::POST,
        "/authz/authorized-ids",
        Some(ids),
    )
    .await;
    assert_eq!(page, json!({ "ids": [], "next_after": null }));

    // Ada still signs in after the rotation: the old key still validates.
    ask(&w, &ada_t, 200, Method::GET, "/platform-roles", None).await;
}

#[tokio::test]
#[ignore]
async fn signing_in_and_out_works_over_rest() {
    let db = pool().await;
    let w = World::start_with(db.clone(), |config| {
        config.refresh_tokens.enabled = true;
    })
    .await;
    let (ada, _, email) = w.person_and_email("ada").await;
    let (_, bob_t) = w.person("bob").await;

    let ok = json!({ "status": "ok" });
    assert_eq!(
        ask(&w, "", 200, Method::GET, "/system/health", None).await,
        ok
    );
    assert_eq!(
        ask(&w, "", 200, Method::GET, "/health/live", None).await,
        ok
    );
    // The old key rotation route is gone: /signing-keys/rotate audits it.
    ask(&w, &bob_t, 404, Method::POST, "/auth/keys/rotate", None).await;

    let body = json!({ "identifier": email, "secret": World::PASSWORD });
    let mut odd = body.clone();
    odd["remember"] = json!(true);
    ask(&w, "", 422, Method::POST, "/auth/login", Some(odd)).await;
    let mut wrong = body.clone();
    wrong["secret"] = json!("not-it");
    ask(&w, "", 401, Method::POST, "/auth/login", Some(wrong)).await;
    let signed = ask(&w, "", 200, Method::POST, "/auth/login", Some(body.clone())).await;
    let token = signed["token"].as_str().expect("token").to_string();
    let session = signed["session_id"].as_str().expect("session").to_string();
    let refresh = signed["refresh_token"]
        .as_str()
        .expect("refresh token")
        .to_string();
    assert_eq!(signed["entity_id"], json!(ada));

    // Sessions: one's own, or one of an entity the caller reads.
    let one = format!("/auth/sessions/{session}");
    let seen = ask(&w, &token, 200, Method::GET, &one, None).await;
    assert_eq!(seen["entity_id"], json!(ada));
    ask(&w, &bob_t, 403, Method::GET, &one, None).await;

    // A refresh token works once; sent again, it ends its session.
    let pair = json!({ "refresh_token": refresh });
    let fresh = ask(
        &w,
        "",
        200,
        Method::POST,
        "/auth/refresh",
        Some(pair.clone()),
    )
    .await;
    assert_ne!(fresh["refresh_token"], json!(refresh));
    assert_eq!(fresh["session_id"], json!(session));
    ask(
        &w,
        "",
        422,
        Method::POST,
        "/auth/refresh",
        Some(json!({ "token": refresh })),
    )
    .await;
    ask(&w, "", 401, Method::POST, "/auth/refresh", Some(pair)).await;
    let ended = fresh["access_token"].as_str().unwrap();
    ask(&w, ended, 401, Method::GET, &one, None).await;

    // The deprecated session refresh, then logout.
    let signed = ask(&w, "", 200, Method::POST, "/auth/login", Some(body)).await;
    let token = signed["token"].as_str().expect("token").to_string();
    let extended = ask(&w, &token, 200, Method::POST, "/auth/session/refresh", None).await;
    assert_eq!(extended["session_id"], signed["session_id"]);
    ask(&w, "", 401, Method::POST, "/auth/session/refresh", None).await;
    let token = extended["token"].as_str().unwrap().to_string();
    let out = ask(&w, &token, 200, Method::POST, "/auth/logout", None).await;
    assert_eq!(out, json!({ "authenticated": false }));
    let mine = format!("/auth/sessions/{}", signed["session_id"].as_str().unwrap());
    ask(&w, &token, 401, Method::GET, &mine, None).await;

    // Unknown fields are refused before anything runs.
    for (path, body) in [
        (
            "/auth/email/resend",
            json!({ "email": "a@example.test", "x": 1 }),
        ),
        (
            "/auth/password/reset",
            json!({ "token": "t", "password": "p", "x": 1 }),
        ),
        ("/auth/oauth/exchange", json!({ "code": "c", "x": 1 })),
    ] {
        ask(&w, "", 422, Method::POST, path, Some(body)).await;
    }

    // Signing up is the operator's choice.
    let off = World::start_with(db.clone(), |config| {
        config.self_registration_enabled = false;
    })
    .await;
    let new = json!({ "name": "Cy", "email": "cy@example.test", "password": World::PASSWORD });
    ask(&off, "", 403, Method::POST, "/auth/signup", Some(new)).await;
}

/// A browser on the UI's page: it keeps the cookies it is given.
struct Browser<'w> {
    w: &'w World,
    jar: std::collections::BTreeMap<String, String>,
}

impl Browser<'_> {
    /// A request from a page of `origin`; its status, the cookies it set, and
    /// its answer.
    async fn from(
        &mut self,
        origin: &str,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Vec<String>, Value) {
        let jar: Vec<String> = self.jar.iter().map(|(k, v)| format!("{k}={v}")).collect();
        let mut request = Request::post(path).header(header::ORIGIN, origin);
        if !jar.is_empty() {
            request = request.header(header::COOKIE, jar.join("; "));
        }
        if body.is_some() {
            request = request.header(header::CONTENT_TYPE, "application/json");
        }
        let body = body.map_or(Body::empty(), |b| Body::from(b.to_string()));
        let answer = atom::routes::create_router(self.w.state.clone())
            .oneshot(request.body(body).unwrap())
            .await
            .expect("request");
        let status = answer.status();
        let set: Vec<String> = answer
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|c| c.to_str().unwrap().to_string())
            .collect();
        for c in &set {
            let (name, value) = c.split(';').next().unwrap().split_once('=').unwrap();
            match value {
                "" => self.jar.remove(name),
                v => self.jar.insert(name.into(), v.into()),
            };
        }
        let bytes = axum::body::to_bytes(answer.into_body(), usize::MAX)
            .await
            .expect("body");
        let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, set, json)
    }

    async fn post(&mut self, path: &str) -> (StatusCode, Vec<String>, Value) {
        self.from(HOME, path, None).await
    }
}

const HOME: &str = "http://localhost:8080";

#[tokio::test]
#[ignore]
async fn a_browser_stays_signed_in_by_its_cookies() {
    let db = pool().await;
    let w = World::start_with(db.clone(), |config| {
        config.refresh_tokens.enabled = true;
    })
    .await;
    let (ada, _, email) = w.person_and_email("ada").await;
    let login = json!({ "identifier": email, "secret": World::PASSWORD });
    let mut b = Browser {
        w: &w,
        jar: Default::default(),
    };

    let (status, set, _) = b.from(HOME, "/auth/login", Some(login.clone())).await;
    assert_eq!(status, 200);
    assert_eq!(set.len(), 2, "{set:?}");
    assert!(set.iter().all(|c| c.contains("; HttpOnly;")), "{set:?}");
    assert!(set[1].starts_with("atom_refresh=atom_rt_") && set[1].contains("SameSite=Strict"));

    // The session's token has run out, and its cookie with it.
    b.jar.remove("atom_token");
    let before = b.jar["atom_refresh"].clone();
    let (status, set, _) = b.from("https://evil.example", "/auth/refresh", None).await;
    assert_eq!((status, set.len()), (StatusCode::FORBIDDEN, 0));
    let (status, _, body) = b.post("/auth/refresh").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["entity_id"], json!(ada));
    for secret in ["token", "access_token", "refresh_token"] {
        assert!(body.get(secret).is_none(), "a script could take {secret}");
    }
    assert_ne!(b.jar["atom_refresh"], before);

    // The new pair works, and signing out takes both cookies away.
    let last = b.jar["atom_refresh"].clone();
    let (status, _, _) = b.post("/auth/logout").await;
    assert_eq!(status, 200);
    assert!(b.jar.is_empty(), "{:?}", b.jar);

    // What is refused once is not kept to be refused again.
    b.jar.insert("atom_refresh".into(), last);
    let (status, _, _) = b.post("/auth/refresh").await;
    assert_eq!(status, 401);
    assert!(b.jar.is_empty(), "{:?}", b.jar);
    assert_eq!(
        b.post("/auth/refresh").await.0,
        401,
        "neither body nor cookie"
    );

    // A refresh token in the body is another client's: no cookies.
    let signed = b.from(HOME, "/auth/login", Some(login.clone())).await.2;
    let pair = json!({ "refresh_token": signed["refresh_token"] });
    let (status, set, body) = b.from(HOME, "/auth/refresh", Some(pair)).await;
    assert_eq!((status, set.len()), (StatusCode::OK, 0));
    assert!(body["refresh_token"].is_string());

    let w = World::start(db).await;
    let mut b = Browser {
        w: &w,
        jar: Default::default(),
    };
    let (_, set, _) = b.from(HOME, "/auth/login", Some(login)).await;
    assert_eq!(set.len(), 1, "refresh tokens are off: {set:?}");
}
