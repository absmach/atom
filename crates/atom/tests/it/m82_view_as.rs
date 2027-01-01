//! A superadmin reads as a user: what the token reads, that nothing writes
//! with it, who may have one, and when it ends. On PostgreSQL and SQLite.

use atom::{auth::authenticate_token, routes::create_router, view_as::READS};
use axum::{
    body::{to_bytes, Body},
    http::{header, HeaderMap, Method, Request},
};
use serde_json::{json, Value};
use tower::ServiceExt as _;
use uuid::Uuid;

use crate::common::{
    app::World,
    db::{query, query_scalar},
    make_platform_admin, pool,
};

/// Atom with viewing on: Ada the superadmin, and Bob, who may do everything
/// in Acme, where there is a device.
struct Scene {
    w: World,
    ada: (Uuid, String),
    bob: (Uuid, String),
    acme: Uuid,
    device: Uuid,
}

async fn scene() -> Scene {
    let db = pool().await;
    let mut w = World::start_with(db.clone(), |c| {
        c.view_as_enabled = true;
        c.oauth_provider.enabled = true;
    })
    .await;
    w.state = w.state.with_reader().await.expect("a reader");
    let (ada, bob) = (w.person("ada").await, w.person("bob").await);
    make_platform_admin(&db, ada.0).await;
    let acme = w.tenant("Acme").await;
    w.join(acme, bob.0, "admin").await;
    let device = w.device(acme, "pump").await;
    Scene {
        w,
        ada,
        bob,
        acme,
        device,
    }
}

impl Scene {
    async fn ask(&self, by: &str, whom: Uuid) -> (u16, Value) {
        let body = json!({ "entity_id": whom, "reason": "ticket 7" });
        let sent = self.w.send(Method::POST, "/auth/view-as", by, Some(body));
        let (status, answer) = sent.await;
        (status.as_u16(), answer)
    }

    /// Ada views as Bob: the token.
    async fn view(&self) -> String {
        let (status, answer) = self.ask(&self.ada.1, self.bob.0).await;
        assert_eq!(status, 201, "{answer}");
        answer["token"].as_str().expect("token").to_string()
    }

    async fn status(&self, method: Method, path: &str, token: &str, body: Option<Value>) -> u16 {
        self.w.send(method, path, token, body).await.0.as_u16()
    }

    /// Whether `token` still reads.
    async fn reads(&self, token: &str) -> bool {
        let status = self.status(Method::GET, "/auth/session", token, None).await;
        assert!([200, 401].contains(&status), "{status}");
        status == 200
    }

    /// `method path` with cookies: the status, the answer and its headers.
    async fn browse(
        &self,
        method: Method,
        path: &str,
        cookies: &str,
        body: Option<Value>,
    ) -> (u16, Value, HeaderMap) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::COOKIE, cookies)
            .header("sec-fetch-site", "same-origin");
        if body.is_some() {
            request = request.header(header::CONTENT_TYPE, "application/json");
        }
        let request = request
            .body(body.map_or(Body::empty(), |b| Body::from(b.to_string())))
            .unwrap();
        let app = create_router(self.w.state.clone());
        let answer = app.oneshot(request).await.unwrap();
        let (status, headers) = (answer.status().as_u16(), answer.headers().clone());
        let bytes = to_bytes(answer.into_body(), usize::MAX).await.unwrap();
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, body, headers)
    }
}

#[tokio::test]
#[ignore]
async fn it_reads_what_the_user_reads_and_no_more() {
    let s = scene().await;
    let token = s.view().await;
    // The app's records, as Bob has them, over REST and GraphQL.
    assert_eq!(s.w.devices(&token, s.acme).await.len(), 1);
    let app = async |query: &str| {
        let body = json!({ "query": query, "variables": { "t": s.acme, "id": s.device } });
        let sent = (s.w).send(Method::POST, "/app/graphql", &token, Some(body));
        sent.await.1
    };
    let seen = app("query($t: ID) { devices(tenantId: $t) { nodes { id } } }").await;
    assert_eq!(
        seen["data"]["devices"]["nodes"][0]["id"],
        json!(s.device),
        "{seen}"
    );
    for write in [
        "mutation($t: ID, $id: ID!) { deleteDevice(tenantId: $t, id: $id) { id } }",
        "query A { devices { total } } mutation B { __typename }",
    ] {
        let said = app(write).await["errors"][0]["message"].to_string();
        assert!(said.contains("only reads"), "{said}");
    }
    let q = json!({ "query": format!(r#"query Look {{ tenant(id: "{}") {{ id }} entity(id: "{}") {{ name }} }}"#, s.acme, s.device) });
    let mine = (s.w).send(Method::POST, "/graphql", &s.bob.1, Some(q.clone()));
    let mine = mine.await.1;
    assert_eq!(mine["errors"], Value::Null, "{mine}");
    let seen = s.w.send(Method::POST, "/graphql", &token, Some(q)).await.1;
    assert_eq!(seen, mine);

    // Not what Ada may read herself: another tenant.
    let other = s.w.tenant("Other").await;
    let path = format!("/tenants/{other}");
    assert_eq!(s.status(Method::GET, &path, &s.ada.1, None).await, 200);
    assert_eq!(s.status(Method::GET, &path, &token, None).await, 403);

    // It says who is looking, and the record names both.
    let (_, session) = s.w.send(Method::GET, "/auth/session", &token, None).await;
    let viewer = &session["session"]["viewer"];
    assert_eq!(viewer["entityId"], json!(s.ada.0));
    assert!(viewer["as"].as_str().unwrap().contains("bob"), "{viewer}");
    let told: i64 = query_scalar(
        "SELECT count(*) FROM audit_logs WHERE actor_entity_id = $1 AND target_id = $2
         AND event IN ('view_as.start', 'view_as.request')",
    )
    .bind(s.ada.0)
    .bind(s.bob.0)
    .fetch_one(&s.w.state.db)
    .await
    .unwrap();
    assert!(told >= 4, "{told}");

    // Bob sees that it happened, and why; whoever views as him cannot ask.
    let (_, past) = s.w.send(Method::GET, "/auth/view-as", &s.bob.1, None).await;
    assert_eq!(past["items"][0]["reason"], "ticket 7", "{past}");
    assert_eq!(past["items"][0]["viewer_id"], json!(s.ada.0));
    assert_eq!(
        s.status(Method::GET, "/auth/view-as", &token, None).await,
        403
    );
}

/// Every operation Atom's API document has, which another test holds to the
/// routes that are mounted.
pub(crate) fn operations() -> Vec<(Method, String)> {
    let document = include_str!("../../../../apidocs/openapi.yaml");
    let document: serde_yaml::Value = serde_yaml::from_str(document).unwrap();
    let mut all = Vec::new();
    for (path, methods) in document["paths"].as_mapping().unwrap() {
        for method in methods.as_mapping().unwrap().keys() {
            let method = method.as_str().unwrap().to_uppercase();
            if ["GET", "POST", "PUT", "PATCH", "DELETE"].contains(&method.as_str()) {
                let method = Method::from_bytes(method.as_bytes()).unwrap();
                all.push((method, path.as_str().unwrap().to_string()));
            }
        }
    }
    all
}

/// What other programs ask from any site: the same for everyone, or for what is
/// in the request. None of it takes a session, so a viewing has no part in it.
const OPEN: [&str; 8] = [
    "/.well-known/jwks.json",
    "/.well-known/oauth-authorization-server",
    "/.well-known/openid-configuration",
    "/.well-known/oauth-protected-resource",
    "/.well-known/oauth-protected-resource/mcp",
    "/oauth/token",
    "/oauth/revoke",
    "/app/hooks/{name}",
];

/// `/a/{b}` and `/a/:b`, both as `/a/*`.
fn shape(path: &str) -> String {
    let part = |p: &str| match p.starts_with([':', '{', '*']) {
        true => "*".to_string(),
        false => p.to_string(),
    };
    path.split('/').map(part).collect::<Vec<_>>().join("/")
}

#[tokio::test]
#[ignore]
async fn every_route_that_is_not_listed_is_refused() {
    let s = scene().await;
    let token = s.view().await;
    let listed: Vec<_> = READS.iter().map(|(m, p)| (m.clone(), shape(p))).collect();
    let all = operations();
    assert!(all.len() > 100, "{}", all.len());
    let mut refused = 0;
    for (method, path) in &all {
        let at = (method.clone(), shape(path));
        if listed.contains(&at) || path == "/auth/logout" || OPEN.contains(&path.as_str()) {
            continue;
        }
        if path == "/oauth/userinfo" {
            // It knows the tokens of apps alone.
            assert_eq!(s.status(method.clone(), path, &token, None).await, 401);
            continue;
        }
        let path = at.1.replace('*', &s.device.to_string());
        let sent = (s.w).send(method.clone(), &path, &token, Some(json!({})));
        let (status, answer) = sent.await;
        assert_eq!(status.as_u16(), 403, "{method} {path}: {answer}");
        let said = answer["error"].as_str().unwrap_or_default();
        assert!(said.contains("only reads"), "{method} {path}: {answer}");
        refused += 1;
    }
    assert!(refused > 90, "{refused}");
    // Of the listed ones that can change something elsewhere, only GraphQL.
    for (method, path) in &READS {
        let app = path.starts_with("/app/");
        assert!(method == Method::GET || app || *path == "/graphql");
    }
    let body = json!({ "query": "mutation { logout }" });
    let (_, answer) = (s.w.send(Method::POST, "/graphql", &token, Some(body))).await;
    assert_eq!(answer["errors"][0]["extensions"]["code"], "FORBIDDEN");
    assert!(s.reads(&token).await);
    // gRPC, MCP and an app's own endpoints ask who the caller is like this.
    assert!(authenticate_token(&s.w.state, &token).await.is_err());
}

#[tokio::test]
#[ignore]
async fn a_write_that_gets_past_the_list_fails_in_the_database() {
    let s = scene().await;
    let state = &s.w.state;
    let count = || async {
        let sql = "SELECT count(*) FROM tenants WHERE id = $1 AND name = 'changed'";
        let n: i64 = (query_scalar(sql).bind(s.acme).fetch_one(&state.db).await).unwrap();
        n
    };
    let change = || query("UPDATE tenants SET name = 'changed' WHERE id = $1").bind(s.acme);
    state
        .reading_only(async {
            assert!(change().execute(state.pool()).await.is_err(), "by itself");
            for write in [false, true] {
                let began = match write {
                    true => state.pool().write_snapshot().await,
                    false => state.begin().await,
                };
                // Some databases refuse the transaction already.
                if let Ok(mut tx) = began {
                    assert!(change().execute(&mut tx).await.is_err(), "{write}");
                }
            }
        })
        .await
        .expect("a reader");
    assert_eq!(count().await, 0);
    change().execute(state.pool()).await.expect("afterwards");
    assert_eq!(count().await, 1);
}

#[tokio::test]
#[ignore]
async fn only_a_superadmin_who_is_signed_in_may() {
    let s = scene().await;
    let db = &s.w.state.db;
    // Bob runs his tenant, and holds another platform role.
    query("INSERT INTO platform_roles (principal_id, role) VALUES ($1, 'support')")
        .bind(s.bob.0)
        .execute(db)
        .await
        .unwrap();
    let (cleo, _) = s.w.person("cleo").await;
    assert_eq!(s.ask(&s.bob.1, cleo).await.0, 403);
    assert_eq!(s.ask("", cleo).await.0, 401);
    // Ada's access token is not Ada.
    let body = json!({ "name": "script", "scoped": false, "scopes": [] });
    let made = (s.w).send(Method::POST, "/access-tokens", &s.ada.1, Some(body));
    let key = made.await.1["token"].as_str().expect("token").to_string();
    assert_eq!(s.status(Method::GET, "/tenants", &key, None).await, 200);
    assert_eq!(s.ask(&key, cleo).await.0, 403);
    // One viewing does not lead to another.
    let token = s.view().await;
    assert_eq!(s.ask(&token, cleo).await.0, 403);

    // Nor as a superadmin, a device, or nobody; and never without a reason.
    make_platform_admin(db, cleo).await;
    assert_eq!(s.ask(&s.ada.1, cleo).await.0, 403);
    assert_eq!(s.ask(&s.ada.1, s.device).await.0, 404);
    assert_eq!(s.ask(&s.ada.1, Uuid::new_v4()).await.0, 404);
    let body = json!({ "entity_id": s.bob.0, "reason": "  " });
    let sent = s.status(Method::POST, "/auth/view-as", &s.ada.1, Some(body));
    assert_eq!(sent.await, 400);

    // Off, as it is unless the deployment turns it on: also what goes on.
    let mut off = s;
    off.w.state.config.view_as_enabled = false;
    assert_eq!(off.ask(&off.ada.1, off.bob.0).await.0, 404);
    assert!(!off.reads(&token).await);
}

#[tokio::test]
#[ignore]
async fn it_ends_with_what_it_rests_on() {
    let s = scene().await;
    let db = &s.w.state.db;
    // Ended by whoever views; Ada goes on, and may view again.
    let token = s.view().await;
    let out = |t: String| {
        let s = &s;
        async move { s.status(Method::POST, "/auth/logout", &t, None).await }
    };
    assert_eq!(out(token.clone()).await, 200);
    assert!(!s.reads(&token).await && s.reads(&s.ada.1).await && s.reads(&s.bob.1).await);

    // The time is over.
    let token = s.view().await;
    let sid = s.w.send(Method::GET, "/auth/session", &token, None).await;
    let sid = sid.1["session"]["sessionId"].as_str().unwrap().to_string();
    query("UPDATE sessions SET expires_at = $2 WHERE id = $1")
        .bind(sid.parse::<Uuid>().unwrap())
        .bind(chrono::Utc::now() - chrono::Duration::minutes(1))
        .execute(db)
        .await
        .unwrap();
    assert!(!s.reads(&token).await);

    // The user is not active.
    let token = s.view().await;
    let path = |verb: &str| format!("/entities/{}/{verb}", s.bob.0);
    let set = |verb| {
        let path = path(verb);
        let s = &s;
        async move { s.status(Method::POST, &path, &s.ada.1, None).await }
    };
    assert_eq!(set("disable").await, 200);
    assert!(!s.reads(&token).await);
    assert_eq!(set("enable").await, 200);

    // The superadmin is none any more, or signed out.
    let token = s.view().await;
    query("DELETE FROM platform_roles WHERE principal_id = $1")
        .bind(s.ada.0)
        .execute(db)
        .await
        .unwrap();
    assert!(!s.reads(&token).await);
    make_platform_admin(db, s.ada.0).await;
    let token = s.view().await;
    assert!(s.reads(&token).await);
    assert_eq!(out(s.ada.1.clone()).await, 200);
    assert!(!s.reads(&token).await);

    // Sessions that ran out are deleted, and Bob still sees who looked.
    query("UPDATE sessions SET expires_at = $1 WHERE entity_id = $2")
        .bind(chrono::Utc::now() - chrono::Duration::days(2))
        .bind(s.ada.0)
        .execute(db)
        .await
        .unwrap();
    let past = async || {
        let (_, past) = (s.w.send(Method::GET, "/auth/view-as", &s.bob.1, None)).await;
        past["items"].as_array().unwrap().len()
    };
    let before = past().await;
    assert!(before > 1);
    atom::identity::service::delete_old_sign_ins(db, 1000)
        .await
        .unwrap();
    assert_eq!(past().await, before);
}

#[tokio::test]
#[ignore]
async fn a_browser_views_beside_its_own_session() {
    let s = scene().await;
    let own = format!("atom_token={}", s.ada.1);
    let body = json!({ "entity_id": s.bob.0, "reason": "ticket 7" });
    let (status, answer, headers) =
        (s.browse(Method::POST, "/auth/view-as", &own, Some(body))).await;
    assert_eq!(status, 201, "{answer}");
    let set = headers[header::SET_COOKIE].to_str().unwrap();
    assert!(
        set.starts_with("atom_view=") && set.contains("HttpOnly"),
        "{set}"
    );
    let both = format!("{own}; {}", set.split(';').next().unwrap());

    let who = |cookies: String| {
        let s = &s;
        async move {
            let (status, answer, headers) =
                s.browse(Method::GET, "/auth/session", &cookies, None).await;
            let who = answer["session"]["entityId"].as_str().unwrap_or_default();
            (status, who.to_string(), headers)
        }
    };
    assert_eq!(who(both.clone()).await.1, s.bob.0.to_string());
    // Signing out ends the viewing alone.
    let (status, _, headers) = s.browse(Method::POST, "/auth/logout", &both, None).await;
    let cleared: Vec<_> = headers.get_all(header::SET_COOKIE).iter().collect();
    assert_eq!((status, cleared.len()), (200, 1));
    assert!(cleared[0].to_str().unwrap().starts_with("atom_view=;"));
    assert_eq!(who(own).await.1, s.ada.0.to_string());
}

/// A page of the app that is still open when a viewing ends, by time or by the
/// superadmin's sign-out elsewhere, is nobody's until Ada says otherwise.
#[tokio::test]
#[ignore]
async fn an_ended_viewing_does_not_make_the_browser_the_superadmins() {
    let s = scene().await;
    let own = format!("atom_token={}; theme=dark", s.ada.1);
    let body = json!({ "entity_id": s.bob.0, "reason": "ticket 7" });
    let sent = s.browse(Method::POST, "/auth/view-as", &own, Some(body));
    let headers = sent.await.2;
    let set = headers[header::SET_COOKIE].to_str().unwrap();
    // It would be gone with the viewing, and leave Ada's.
    assert!(
        !set.contains("Max-Age") && !set.contains("Expires"),
        "{set}"
    );
    let both = format!("{own}; {}", set.split(';').next().unwrap());
    let ask = |method, path, body| s.browse(method, path, &both, body);
    let (_, answer, _) = ask(Method::GET, "/auth/session", None).await;
    let sid = answer["session"]["sessionId"].as_str().unwrap();
    query("UPDATE sessions SET expires_at = $2 WHERE id = $1")
        .bind(sid.parse::<Uuid>().unwrap())
        .bind(chrono::Utc::now() - chrono::Duration::minutes(1))
        .execute(&s.w.state.db)
        .await
        .unwrap();

    let delete = json!({ "tenant_id": s.acme, "model": "Device", "id": s.device });
    let list = json!({ "tenant_id": s.acme, "model": "Device" });
    for (method, path, body) in [
        (Method::POST, "/app/delete", Some(delete)),
        (Method::POST, "/app/list", Some(list)),
        (Method::POST, "/auth/refresh", None),
        (Method::GET, "/tenants", None),
    ] {
        // However often: nothing takes the cookie away.
        for _ in 0..2 {
            let (status, answer, headers) = ask(method.clone(), path, body.clone()).await;
            assert_eq!(status, 401, "{path}: {answer}");
            assert!(!headers.contains_key(header::SET_COOKIE), "{path}");
        }
    }
    assert_eq!(s.w.devices(&s.bob.1, s.acme).await.len(), 1);
    // What asks for no one goes on, and the console learns why it is nobody's.
    let (status, ..) = ask(Method::GET, "/auth/public-config", None).await;
    assert_eq!(status, 200);
    let (status, answer, _) = ask(Method::GET, "/auth/session", None).await;
    let ended = json!({ "authenticated": false, "viewingEnded": true });
    assert_eq!((status, answer), (200, ended));

    // Ada goes on as herself, or signs in.
    let cleared = |headers: &HeaderMap| {
        let all = headers.get_all(header::SET_COOKIE).iter();
        all.filter(|c| c.to_str().unwrap().starts_with("atom_view=;"))
            .count()
    };
    let (status, _, headers) = ask(Method::POST, "/auth/logout", None).await;
    assert_eq!((status, cleared(&headers)), (200, 1));
    assert!(s.reads(&s.ada.1).await);
    let wrong = json!({ "identifier": "nobody", "secret": "wrong-password" });
    let (status, _, headers) = ask(Method::POST, "/auth/login", Some(wrong)).await;
    assert_eq!((status, cleared(&headers)), (401, 0));
}

/// A page says whom it was opened for, and is refused once the browser is
/// somebody else's: after **Stop**, or a sign-in in another tab.
#[tokio::test]
#[ignore]
async fn a_page_opened_for_another_person_is_refused() {
    let s = scene().await;
    let ask = |path: &'static str, cookies: String, page: Option<Uuid>| {
        // Each path takes what it knows of this.
        let body = match path.ends_with("graphql") {
            true => json!({ "query": "{ __typename }" }),
            false => json!({ "tenant_id": s.acme, "model": "Device", "id": s.device }),
        };
        let mut request = Request::post(path)
            .header(header::COOKIE, cookies)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(page) = page {
            request = request.header("atom-caller", page.to_string());
        }
        let request = request.body(Body::from(body.to_string())).unwrap();
        let app = create_router(s.w.state.clone());
        async move {
            let answer = app.oneshot(request).await.unwrap();
            let now = answer.headers().get("atom-caller");
            let now = now.map(|v| v.to_str().unwrap().parse::<Uuid>().unwrap());
            let status = answer.status().as_u16();
            // GraphQL refuses in a 200.
            let bytes = to_bytes(answer.into_body(), usize::MAX).await.unwrap();
            let refused = String::from_utf8_lossy(&bytes).contains("CONFLICT");
            (if refused { 409 } else { status }, now)
        }
    };
    let (ada, bob) = (s.ada.0, s.bob.0);
    let (of_ada, of_bob) = (
        format!("atom_token={}", s.ada.1),
        format!("atom_token={}", s.bob.1),
    );
    let (get, delete) = ("/app/get", "/app/delete");
    // The page learns whom it is for, and goes on as them.
    for page in [None, Some(bob)] {
        assert_eq!(ask(get, of_bob.clone(), page).await, (200, Some(bob)));
    }
    for path in ["/graphql", "/app/graphql"] {
        let answer = ask(path, of_bob.clone(), Some(bob)).await;
        assert_eq!(answer, (200, Some(bob)), "{path}");
    }
    // The browser is Ada's now: Bob's page neither writes nor reads as her.
    for path in [delete, get, "/graphql", "/app/graphql"] {
        let answer = ask(path, of_ada.clone(), Some(bob)).await;
        assert_eq!(answer, (409, Some(ada)), "{path}");
    }
    assert_eq!(s.w.devices(&s.bob.1, s.acme).await.len(), 1);
    assert_eq!(ask(get, String::new(), None).await, (401, None));
    // While Ada views, the browser is Bob's, and a page of her own is refused.
    let view = format!("{of_ada}; atom_view={}", s.view().await);
    assert_eq!(ask(get, view.clone(), Some(ada)).await, (409, Some(bob)));
    assert_eq!(ask(get, view, Some(bob)).await, (200, Some(bob)));
}
