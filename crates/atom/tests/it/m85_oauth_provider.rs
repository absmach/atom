//! Atom as an OAuth and OpenID Connect provider: an app asks, the person
//! answers, and the app gets that much and no more. On PostgreSQL and SQLite.

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use atom::{config::ClientHosts, keys, oauth, routes::create_router};
use axum::{
    body::{to_bytes, Body},
    http::{header, HeaderMap, Method, Request, StatusCode},
};
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine as _,
};
use serde_json::{json, Value};
use tower::ServiceExt as _;
use url::{form_urlencoded, Url};
use uuid::Uuid;

use crate::common::{
    app::World,
    db::{query, query_scalar},
    make_platform_admin, pool,
};

const SITE: &str = "https://app.example.com/callback";
const PROGRAM: &str = "http://127.0.0.1/callback";
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
const BASE: &str = "http://localhost:8080";

/// Ada runs the platform. Bob may do everything in Acme and in Umbrella, each
/// with a device, and uses an app that Ada registered.
struct Scene {
    w: World,
    ada: String,
    bob: (Uuid, String, String),
    acme: Uuid,
    umbrella: Uuid,
    /// The device in Acme.
    pump: Uuid,
    app: Value,
}

struct Reply {
    status: u16,
    headers: HeaderMap,
    body: Value,
}

impl Reply {
    fn header(&self, name: header::HeaderName) -> &str {
        let value = self.headers.get(name).expect("header");
        value.to_str().expect("text")
    }

    /// The query of the address the person is sent to.
    fn sent(&self) -> (String, Vec<(String, String)>) {
        split(self.header(header::LOCATION))
    }
}

fn split(address: &str) -> (String, Vec<(String, String)>) {
    let mut url: Url = address.parse().expect("address");
    let query = url.query_pairs().into_owned().collect();
    url.set_query(None);
    (url.into(), query)
}

fn of<'a>(query: &'a [(String, String)], name: &str) -> Option<&'a str> {
    let found = query.iter().find(|(known, _)| known == name);
    found.map(|(_, value)| value.as_str())
}

fn form(pairs: &[(&str, &str)]) -> String {
    form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish()
}

async fn scene() -> Scene {
    scene_with(|_| {}).await
}

async fn scene_with(configure: impl FnOnce(&mut atom::config::Config)) -> Scene {
    let db = pool().await;
    let w = World::start_with(db.clone(), |c| {
        c.oauth_provider.enabled = true;
        configure(c);
    })
    .await;
    let (ada, ada_token) = w.person("ada").await;
    make_platform_admin(&db, ada).await;
    let bob = w.person_and_email("bob").await;
    let (acme, umbrella) = (w.tenant("Acme").await, w.tenant("Umbrella").await);
    for tenant in [acme, umbrella] {
        w.join(tenant, bob.0, "admin").await;
    }
    let pump = w.device(acme, "pump").await;
    w.device(umbrella, "fan").await;
    let mut scene = Scene {
        w,
        ada: ada_token,
        bob,
        acme,
        umbrella,
        pump,
        app: Value::Null,
    };
    scene.app = scene.register(false).await;
    scene
}

impl Scene {
    async fn register(&self, confidential: bool) -> Value {
        let body = json!({
            "name": "Planner",
            "redirect_uris": [SITE, PROGRAM],
            "confidential": confidential,
        });
        let made = (self.w).send(Method::POST, "/oauth-clients", &self.ada, Some(body));
        let (status, made) = made.await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        made
    }

    fn client_id(&self) -> &str {
        self.app["client"]["client_id"].as_str().expect("client_id")
    }

    async fn ask(&self, request: Request<Body>) -> Reply {
        let router = create_router(self.w.state.clone());
        let response = router.oneshot(request).await.expect("response");
        let (parts, body) = response.into_parts();
        let bytes = to_bytes(body, usize::MAX).await.expect("body");
        Reply {
            status: parts.status.as_u16(),
            headers: parts.headers,
            body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        }
    }

    /// The app's request, changed by `with`: a value replaces the usual one,
    /// and an empty one takes it out.
    fn request(&self, with: &[(&str, &str)]) -> String {
        let usual = [
            ("response_type", "code"),
            ("client_id", self.client_id()),
            ("redirect_uri", SITE),
            ("code_challenge", CHALLENGE),
            ("code_challenge_method", "S256"),
            ("state", "a b&c"),
        ];
        let kept = usual
            .into_iter()
            .filter(|(name, _)| !with.iter().any(|(changed, _)| changed == name));
        let all: Vec<_> = kept
            .chain(with.iter().copied())
            .filter(|(_, value)| !value.is_empty())
            .collect();
        form(&all)
    }

    /// The app sends Bob to Atom.
    async fn authorize(&self, token: &str, with: &[(&str, &str)]) -> Reply {
        let path = format!("/oauth/authorize?{}", self.request(with));
        let mut request = Request::get(path);
        if !token.is_empty() {
            request = request.header(header::COOKIE, format!("atom_token={token}"));
        }
        self.ask(request.body(Body::empty()).unwrap()).await
    }

    async fn question(&self, with: &[(&str, &str)]) -> (StatusCode, Value) {
        let path = format!("/oauth/authorization?{}", self.request(with));
        self.w.send(Method::GET, &path, &self.bob.1, None).await
    }

    async fn decide(&self, by: &str, body: Value) -> (StatusCode, Value) {
        let path = "/oauth/authorization";
        self.w.send(Method::POST, path, by, Some(body)).await
    }

    /// Bob says yes to the request changed by `with`; the code.
    async fn code(&self, with: &[(&str, &str)], answer: Value) -> String {
        let mut body = json!({ "query": self.request(with), "allow": true });
        for (key, value) in answer.as_object().expect("answer") {
            body[key] = value.clone();
        }
        let (status, answer) = self.decide(&self.bob.1, body).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let (_, query) = split(answer["redirect_to"].as_str().expect("redirect_to"));
        assert_eq!(of(&query, "state"), Some("a b&c"));
        assert_eq!(of(&query, "iss"), Some(BASE));
        of(&query, "code").expect("code").to_string()
    }

    async fn post(&self, path: &str, pairs: &[(&str, &str)], basic: Option<(&str, &str)>) -> Reply {
        let mut request = Request::post(path)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::ORIGIN, "https://elsewhere.example.com");
        if let Some((id, secret)) = basic {
            let said = STANDARD.encode(format!("{id}:{secret}"));
            request = request.header(header::AUTHORIZATION, format!("Basic {said}"));
        }
        self.ask(request.body(Body::from(form(pairs))).unwrap())
            .await
    }

    /// Exchanges `code`, with the usual form changed by `with`.
    async fn exchange(&self, code: &str, with: &[(&str, &str)]) -> Reply {
        let usual = [
            ("grant_type", "authorization_code"),
            ("client_id", self.client_id()),
            ("redirect_uri", SITE),
            ("code_verifier", VERIFIER),
            ("code", code),
        ];
        let pairs: Vec<_> = usual
            .into_iter()
            .filter(|(name, _)| !with.iter().any(|(changed, _)| changed == name))
            .chain(with.iter().copied())
            .filter(|(_, value)| !value.is_empty())
            .collect();
        self.post("/oauth/token", &pairs, None).await
    }

    async fn refresh(&self, token: &str) -> Reply {
        let pairs = [
            ("grant_type", "refresh_token"),
            ("client_id", self.client_id()),
            ("refresh_token", token),
        ];
        self.post("/oauth/token", &pairs, None).await
    }

    /// Bob lets the app have `scope`; the app's tokens.
    async fn connect(&self, scope: &str) -> Value {
        let code = self.code(&[("scope", scope)], json!({})).await;
        let got = self.exchange(&code, &[]).await;
        assert_eq!(got.status, 200, "{}", got.body);
        got.body
    }

    async fn status(&self, method: Method, path: &str, token: &str, body: Option<Value>) -> u16 {
        self.w.send(method, path, token, body).await.0.as_u16()
    }

    /// Whether an access token still opens anything.
    async fn works(&self, tokens: &Value) -> bool {
        let token = tokens["access_token"].as_str().expect("access_token");
        let body = json!({ "model": "Device", "tenant_id": self.acme });
        let status = self
            .status(Method::POST, "/app/list", token, Some(body))
            .await;
        assert!([200, 401].contains(&status), "{status}");
        status == 200
    }
}

fn text<'a>(of: &'a Value, name: &str) -> &'a str {
    of[name].as_str().unwrap_or_else(|| panic!("{name}: {of}"))
}

#[tokio::test]
#[ignore = "requires a test database"]
async fn an_app_gets_what_the_person_agreed_to_and_no_more() {
    let s = scene().await;
    let reading = [("scope", "read")];

    // Nobody is signed in: to the consent page, which has them sign in.
    let sent = s.authorize("", &reading).await;
    assert_eq!(sent.status, 303);
    assert_eq!(sent.header(header::CACHE_CONTROL), "no-store");
    let (page, query) = sent.sent();
    assert_eq!(page, format!("{BASE}/console/oauth/authorize"));
    assert_eq!(of(&query, "client_id"), Some(s.client_id()));
    assert!(of(&query, "asked_at").is_some());
    // Bob is asked too, the first time.
    assert_eq!(s.authorize(&s.bob.1, &reading).await.sent().0, page);
    let (_, asked) = s.question(&reading).await;
    assert_eq!(asked["app"], "Planner");
    assert_eq!(asked["host"], Value::Null, "Ada answers for this one");
    assert_eq!(asked["returns_to"], "app.example.com");
    assert_eq!(asked["scopes"], json!(["read"]));
    assert_eq!(asked["email"], json!(s.bob.2));
    assert_eq!(asked["tenants"].as_array().map(Vec::len), Some(2));

    let code = s.code(&reading, json!({})).await;
    for wrong in [
        ("code_verifier", ""),
        ("code_verifier", CHALLENGE),
        ("redirect_uri", ""),
        ("redirect_uri", PROGRAM),
        ("code", "atom_oc_nonsense"),
    ] {
        let refused = s.exchange(&code, &[wrong]).await;
        let expected = match wrong {
            _ if refused.body["error"] == "invalid_request" => "invalid_request",
            _ => "invalid_grant",
        };
        assert_eq!(
            (refused.status, text(&refused.body, "error")),
            (400, expected),
            "{wrong:?}"
        );
    }
    let other = s.register(false).await;
    let other = text(&other["client"], "client_id");
    let refused = s.exchange(&code, &[("client_id", other)]).await;
    assert_eq!(refused.body["error"], "invalid_grant", "another app's code");
    let refused = s.exchange(&code, &[("client_id", "nobody")]).await;
    assert_eq!(
        (refused.status, text(&refused.body, "error")),
        (401, "invalid_client")
    );

    let got = s.exchange(&code, &[]).await;
    assert_eq!(got.status, 200, "{}", got.body);
    assert_eq!(got.header(header::CACHE_CONTROL), "no-store");
    assert_eq!(got.header(header::ACCESS_CONTROL_ALLOW_ORIGIN), "*");
    assert_eq!(got.body["token_type"], "Bearer");
    assert_eq!(got.body["scope"], "read");
    assert_eq!(got.body["expires_in"], 3600);
    assert!(got.body["id_token"].is_null(), "it did not ask who Bob is");

    // It reads as Bob does, over REST and MCP, and changes nothing.
    let token = text(&got.body, "access_token");
    assert_eq!(s.w.devices(token, s.acme).await, ["pump"]);
    assert_eq!(s.w.devices(token, s.umbrella).await, ["fan"]);
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
    assert_eq!(s.status(Method::POST, "/mcp", token, Some(ping)).await, 200);
    let pump = format!("/entities/{}", s.pump);
    let rename = || Some(json!({ "name": "pump 2" }));
    let status = s.status(Method::PATCH, &pump, token, rename()).await;
    assert_eq!(status, 403);
    // And is not Bob: it signs in nobody, lets nobody in, joins nothing.
    let bob = s.bob.0;
    for (method, path, body) in [
        (Method::POST, "/auth/session/refresh".to_string(), None),
        (
            Method::GET,
            format!("/oauth/authorization?{}", s.request(&reading)),
            None,
        ),
        (
            Method::POST,
            "/oauth/authorization".into(),
            Some(json!({ "query": s.request(&reading), "allow": true })),
        ),
        (
            Method::POST,
            "/access-tokens".into(),
            Some(json!({ "name": "mine", "scopes": [{ "model": "Device", "action": "read" }] })),
        ),
        (
            Method::PUT,
            format!("/entities/{bob}/password"),
            Some(json!({ "password": "Another-Pass-1!" })),
        ),
        (
            Method::POST,
            format!("/tenants/{}/invitations/accept", s.acme),
            None,
        ),
        (
            Method::POST,
            format!("/tenants/{}/invitations/reject", s.acme),
            None,
        ),
        (
            Method::POST,
            "/invitations/accept".into(),
            Some(json!({ "token": "atomi_x" })),
        ),
    ] {
        let status = s.status(method.clone(), &path, token, body).await;
        assert!([401, 403].contains(&status), "{method} {path}: {status}");
    }
    // Neither the code nor the refresh token is one that opens anything.
    for other in [code.as_str(), text(&got.body, "refresh_token")] {
        let status = s.status(Method::GET, "/auth/session", other, None).await;
        assert_eq!(status, 401);
    }

    // With `write` it does change the records, but makes nobody who could sign
    // in: that is not for a scoped token.
    let wrote = s.connect("write").await;
    let token = text(&wrote, "access_token");
    let status = s.status(Method::PATCH, &pump, token, rename()).await;
    assert_eq!(status, 200);
    assert_eq!(s.w.devices(token, s.acme).await, ["pump 2"]);
    let device = json!({ "kind": "device", "tenant_id": s.acme, "name": "new" });
    let status = s
        .status(Method::POST, "/entities", token, Some(device))
        .await;
    assert_eq!(status, 403);
}

#[tokio::test]
#[ignore = "requires a test database"]
async fn the_person_takes_scopes_out_and_holds_the_app_to_one_tenant() {
    let s = scene().await;
    let both = [("scope", "read write")];
    let answer = json!({ "scopes": ["read"], "tenant_id": s.acme });
    let code = s.code(&both, answer).await;
    let got = s.exchange(&code, &[]).await.body;
    assert_eq!(got["scope"], "read", "the app is told");
    let token = text(&got, "access_token");
    assert_eq!(s.w.devices(token, s.acme).await, ["pump"]);
    let elsewhere = json!({ "model": "Device", "tenant_id": s.umbrella });
    let listed = s.w.send(Method::POST, "/app/list", token, Some(elsewhere));
    let (status, listed) = listed.await;
    let none = listed["items"].as_array().is_none_or(Vec::is_empty);
    assert!(none, "{status} {listed}");

    // What Bob did not say cannot be said for him.
    let more =
        json!({ "query": s.request(&[("scope", "read")]), "allow": true, "scopes": ["write"] });
    let (_, answer) = s.decide(&s.bob.1, more).await;
    let (_, query) = split(text(&answer, "redirect_to"));
    assert_eq!(
        of(&query, "error"),
        Some("access_denied"),
        "nothing is left"
    );
    let stranger = s.w.tenant("Stranger").await;
    let there = json!({ "query": s.request(&both), "allow": true, "tenant_id": stranger });
    assert_eq!(s.decide(&s.bob.1, there).await.0, StatusCode::BAD_REQUEST);

    let no = json!({ "query": s.request(&both), "allow": false });
    let (_, answer) = s.decide(&s.bob.1, no).await;
    let (site, query) = split(text(&answer, "redirect_to"));
    assert_eq!(site, SITE);
    assert_eq!(of(&query, "error"), Some("access_denied"));
    assert_eq!(of(&query, "state"), Some("a b&c"));
    assert!(of(&query, "code").is_none());
}

#[tokio::test]
#[ignore = "requires a test database"]
async fn a_refresh_token_works_once_and_a_copied_one_ends_the_connection() {
    let s = scene().await;
    let (first, kept) = (s.connect("read").await, s.connect("read").await);
    let refresh = text(&first, "refresh_token");

    let second = s.refresh(refresh).await;
    assert_eq!(second.status, 200, "{}", second.body);
    assert_ne!(second.body["refresh_token"], first["refresh_token"]);
    // The answer may have been lost: for a moment the same one comes again.
    let again = s.refresh(refresh).await;
    assert_eq!(again.status, 200, "{}", again.body);
    assert_eq!(again.body["refresh_token"], second.body["refresh_token"]);
    assert!(s.works(&again.body).await);
    assert!(s.works(&second.body).await && s.works(&first).await);
    let more = [
        ("grant_type", "refresh_token"),
        ("client_id", s.client_id()),
        ("refresh_token", text(&second.body, "refresh_token")),
        ("scope", "read write"),
    ];
    let refused = s.post("/oauth/token", &more, None).await;
    assert_eq!(refused.body["error"], "invalid_scope");

    // Later than that, somebody has a copy.
    let db = s.w.state.pool();
    query("UPDATE oauth_refresh_tokens SET consumed_at = now() - interval '1 minute' WHERE consumed_at IS NOT NULL")
        .on_sqlite("UPDATE oauth_refresh_tokens SET consumed_at = atom_ts_add(now(), -60) WHERE consumed_at IS NOT NULL")
        .execute(db)
        .await
        .expect("a minute later");
    assert_eq!(s.refresh(refresh).await.body["error"], "invalid_grant");
    assert!(!s.works(&first).await && !s.works(&second.body).await);
    let latest = s.refresh(text(&second.body, "refresh_token")).await;
    assert_eq!(latest.body["error"], "invalid_grant");
    // Bob's other connection of the same app goes on.
    assert!(s.works(&kept).await);
    let kept = s.refresh(text(&kept, "refresh_token")).await;
    assert_eq!(kept.status, 200, "{}", kept.body);

    // A code that is used again ends what came of it, too.
    let code = s.code(&[("scope", "write")], json!({})).await;
    let got = s.exchange(&code, &[]).await.body;
    assert!(s.works(&got).await);
    assert_eq!(s.exchange(&code, &[]).await.body["error"], "invalid_grant");
    assert!(!s.works(&got).await);
    let seen: i64 = query_scalar(
        "SELECT count(*) FROM audit_logs WHERE event = 'oauth.reuse_detected' AND actor_entity_id = $1",
    )
    .bind(s.bob.0)
    .fetch_one(db)
    .await
    .expect("events");
    assert_eq!(seen, 2);

    // A late code is worth nothing.
    let code = s.code(&[], json!({})).await;
    query("UPDATE oauth_codes SET expires_at = now() WHERE consumed_at IS NULL")
        .execute(db)
        .await
        .expect("late");
    assert_eq!(s.exchange(&code, &[]).await.body["error"], "invalid_grant");
}

/// Bob disconnects the app while it asks for a code without asking him.
#[tokio::test]
#[ignore = "requires a test database"]
async fn disconnecting_wins_over_an_app_that_is_let_in_silently() {
    let s = scene().await;
    s.connect("read").await;
    let silent = [("scope", "read"), ("prompt", "none")];
    let mut tx = s.w.state.begin().await.expect("begin");
    query(
        "UPDATE credentials SET status = 'revoked' WHERE entity_id = $1 AND identifier = 'oauth'",
    )
    .bind(s.bob.0)
    .execute(&mut tx)
    .await
    .expect("disconnect");
    let disconnect = async {
        // The app's request has seen the connection by now, and waits for it.
        tokio::time::sleep(std::time::Duration::from_millis(700)).await;
        tx.commit().await.expect("commit");
    };
    let (sent, ()) = tokio::join!(s.authorize(&s.bob.1, &silent), disconnect);
    let (_, query) = sent.sent();
    assert_eq!(of(&query, "error"), Some("consent_required"), "{query:?}");
    let left = "/access-tokens?status=active&connected=true";
    let (_, left) = s.w.send(Method::GET, left, &s.bob.1, None).await;
    assert_eq!(left["total"], 0, "{left}");
}

/// Two that hold one refresh token never get two lines of them: once the next
/// one was used, the old one is a copy, however soon.
#[tokio::test]
#[ignore = "requires a test database"]
async fn a_connection_has_one_line_of_refresh_tokens() {
    let s = scene().await;
    let first = s.connect("read").await;
    let first = text(&first, "refresh_token");
    let (one, two) = tokio::join!(s.refresh(first), s.refresh(first));
    assert_eq!((one.status, two.status), (200, 200));
    assert_eq!(one.body["refresh_token"], two.body["refresh_token"]);
    let third = s.refresh(text(&one.body, "refresh_token")).await;
    assert_eq!(third.status, 200, "{}", third.body);
    assert_eq!(s.refresh(first).await.body["error"], "invalid_grant");
    assert!(!s.works(&third.body).await, "the whole connection ended");
    let last = s.refresh(text(&third.body, "refresh_token")).await;
    assert_eq!(last.body["error"], "invalid_grant");
}

/// An app that only signs people in ends one sign-in, not the others.
#[tokio::test]
#[ignore = "requires a test database"]
async fn one_sign_in_ends_alone() {
    let s = scene().await;
    let (done, kept) = (s.connect("openid").await, s.connect("openid").await);
    let knows = |tokens| s.userinfo(tokens);
    assert_eq!((knows(&done).await, knows(&kept).await), (200, 200));
    for _ in 0..2 {
        let token = text(&done, "access_token");
        assert_eq!(s.post_revoke(s.client_id(), token).await, 200);
        assert_eq!((knows(&done).await, knows(&kept).await), (401, 200));
    }
    // So does one whose code came back.
    let code = s.code(&[("scope", "openid")], json!({})).await;
    let copied = s.exchange(&code, &[]).await.body;
    assert_eq!(s.exchange(&code, &[]).await.status, 400);
    assert_eq!((knows(&copied).await, knows(&kept).await), (401, 200));

    // Ending one connection leaves a code that is on its way.
    let done = s.connect("read").await;
    let code = s.code(&[], json!({})).await;
    let token = text(&done, "refresh_token");
    assert_eq!(s.post_revoke(s.client_id(), token).await, 200);
    let got = s.exchange(&code, &[]).await;
    assert_eq!(got.status, 200, "{}", got.body);
    assert!(s.works(&got.body).await && !s.works(&done).await);
}

/// What was ended stays ended: neither the cleanup nor a shorter lifetime
/// brings an access token back while its own time lasts.
#[tokio::test]
#[ignore = "requires a test database"]
async fn cleaning_up_revives_no_access_token() {
    let mut s = scene().await;
    let signed_in = s.connect("openid").await;
    let kept = s.connect("openid").await;
    let stays = s.connect("openid offline_access").await;
    let copied = s.code(&[("scope", "openid")], json!({})).await;
    let reused = s.exchange(&copied, &[]).await.body;

    // Whoever runs Atom has tokens last a second from now on.
    s.w.state.config.oauth_provider.access_token_secs = 1;
    for ended in [&signed_in, &stays] {
        let token = text(ended, "access_token");
        assert_eq!(s.post_revoke(s.client_id(), token).await, 200);
    }
    assert_eq!(s.exchange(&copied, &[]).await.status, 400);

    // Even if every row of theirs were gone.
    for all in [false, true] {
        if all {
            query("DELETE FROM oauth_refresh_tokens WHERE revoked_at IS NOT NULL")
                .execute(s.w.state.pool())
                .await
                .expect("gone");
        }
        tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
        oauth::tokens::purge(&s.w.state, 100_000)
            .await
            .expect("purge");
        for ended in [&signed_in, &stays, &reused] {
            assert_eq!(s.userinfo(ended).await, 401, "rows gone: {all}");
        }
        assert_eq!(s.userinfo(&kept).await, 200, "it lasts as it was given");
    }
}

/// Every route that reads, asked with the token of an app that may only know
/// who Bob is.
#[tokio::test]
#[ignore = "requires a test database"]
async fn knowing_who_somebody_is_reads_nothing_else() {
    let s = scene().await;
    let invited = json!({ "invitee_user_id": s.bob.0, "roles": ["admin"] });
    let other = s.w.tenant("Secretly").await;
    let path = format!("/tenants/{other}/invitations");
    let (status, made) = s.w.send(Method::POST, &path, &s.ada, Some(invited)).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let (_, mine) = s.w.send(Method::GET, "/invitations", &s.bob.1, None).await;
    assert_eq!(mine["total"], 1, "Bob sees it himself: {mine}");

    let tokens = s.connect("openid").await;
    let token = text(&tokens, "access_token");
    let (_, session) = s.w.send(Method::GET, "/auth/session", &s.bob.1, None).await;
    let session = text(&session["session"], "sessionId").to_string();
    let its_own = format!("/auth/sessions/{session}");
    assert_eq!(s.status(Method::GET, &its_own, &s.bob.1, None).await, 200);
    let mut asked = 0;
    for (method, path) in crate::m82_view_as::operations() {
        let public = path.contains("well-known") || path.starts_with("/health");
        if method != Method::GET || public {
            continue;
        }
        // Bob's own, or what there is none of: a new path has to be put here.
        let whom = match path.split("/{").next().unwrap_or_default() {
            "/entities" => s.bob.0.to_string(),
            "/tenants" => s.acme.to_string(),
            "/auth/sessions" => session.clone(),
            "/certificates" | "/authorities" | "/certs/issuers" | "/files" | "/auth/oauth" => {
                Uuid::new_v4().to_string()
            }
            _ => {
                assert!(!path.contains('{'), "{path}: whose is it?");
                String::new()
            }
        };
        let of: Vec<_> = (path.split('/'))
            .map(|part| match part.starts_with('{') {
                true => whom.clone(),
                false => part.to_string(),
            })
            .collect();
        for query in ["".to_string(), format!("?principal_id={}", s.bob.0)] {
            let path = of.join("/") + &query;
            let (status, said) = s.w.send(Method::GET, &path, token, None).await;
            asked += 1;
            let said = said.to_string();
            let known = ["Acme", "Umbrella", "Secretly", "pump", "fan", "Planner"];
            let leaks = known.iter().any(|name| said.contains(name))
                || (said.contains("bob") || said.contains("admin")) && path != "/oauth/userinfo";
            assert!(!leaks, "{path}: {status} {said}");
            let one = of.contains(&whom) && !whom.is_empty() && status.is_success();
            assert!(!one, "{path}: {status} {said}");
        }
    }
    assert!(asked > 80, "{asked}");
    let mine = format!("/platform-roles?principal_id={}", s.bob.0);
    for path in ["/invitations", "/access-tokens", &mine, &its_own] {
        assert_eq!(
            s.status(Method::GET, path, token, None).await,
            403,
            "{path}"
        );
    }
}

#[tokio::test]
#[ignore = "requires a test database"]
async fn both_the_person_and_the_app_end_a_connection() {
    let s = scene().await;
    let tokens = s.connect("read").await;
    let listed =
        s.w.send(Method::GET, "/access-tokens?status=active", &s.bob.1, None);
    let listed = listed.await.1;
    let row = &listed["items"][0];
    assert_eq!(row["name"], "Planner", "{listed}");
    let made = json!({ "name": "laptop", "scopes": [{ "model": "Device", "action": "read" }] });
    let status = s.status(Method::POST, "/access-tokens", &s.bob.1, Some(made));
    assert_eq!(status.await, 201);
    for (connected, name) in [(true, "Planner"), (false, "laptop")] {
        let path = format!("/access-tokens?connected={connected}");
        let (_, some) = s.w.send(Method::GET, &path, &s.bob.1, None).await;
        assert_eq!(
            (&some["total"], &some["items"][0]["name"]),
            (&json!(1), &json!(name))
        );
    }
    let path = format!("/access-tokens/{}", text(row, "credential_id"));

    // What it may do was agreed on with the app.
    let scopes = json!({ "scopes": [{ "model": "Device", "action": "delete" }] });
    let its_scopes = format!("{path}/scopes");
    let changed = s.status(Method::PUT, &its_scopes, &s.bob.1, Some(scopes));
    assert_eq!(changed.await, 409);
    assert_eq!(s.status(Method::DELETE, &path, &s.bob.1, None).await, 204);
    assert!(!s.works(&tokens).await);
    let late = s.refresh(text(&tokens, "refresh_token")).await;
    assert_eq!(late.body["error"], "invalid_grant");

    for kind in ["refresh_token", "access_token"] {
        let (done, kept) = (s.connect("read").await, s.connect("read").await);
        let token = text(&done, kind);
        let other = s.register(false).await;
        let other = text(&other["client"], "client_id");
        let by = |client| s.post_revoke(client, token);
        assert_eq!(by(other).await, 200, "says nothing");
        assert!(s.works(&done).await, "but it is not that app's");
        assert_eq!(by(s.client_id()).await, 200);
        assert!(!s.works(&done).await && s.works(&kept).await, "{kind}");
        assert_eq!(by(s.client_id()).await, 200, "again");
    }

    // Bob leaves; what he let in goes with him.
    let tokens = s.connect("read").await;
    let bob = format!("/entities/{}/disable", s.bob.0);
    assert_eq!(s.status(Method::POST, &bob, &s.ada, None).await, 200);
    assert!(!s.works(&tokens).await);
    let late = s.refresh(text(&tokens, "refresh_token")).await;
    assert_eq!(late.body["error"], "invalid_grant");
}

impl Scene {
    async fn userinfo(&self, tokens: &Value) -> u16 {
        let token = text(tokens, "access_token");
        let request = Request::get("/oauth/userinfo")
            .header(header::AUTHORIZATION, format!("Bearer {token}"));
        self.ask(request.body(Body::empty()).unwrap()).await.status
    }

    async fn post_revoke(&self, client: &str, token: &str) -> u16 {
        let pairs = [("client_id", client), ("token", token)];
        self.post("/oauth/revoke", &pairs, None).await.status
    }
}

#[tokio::test]
#[ignore = "requires a test database"]
async fn a_site_is_asked_about_once_and_a_program_every_time() {
    let s = scene().await;
    let silent = [("scope", "read"), ("prompt", "none")];
    let back = |reply: &Reply| {
        let (to, query) = reply.sent();
        (
            to,
            of(&query, "error").map(str::to_string),
            of(&query, "code").is_some(),
        )
    };
    let refused = |why: &str| (SITE.to_string(), Some(why.to_string()), false);
    assert_eq!(
        back(&s.authorize("", &silent).await),
        refused("login_required")
    );
    assert_eq!(
        back(&s.authorize(&s.bob.1, &silent).await),
        refused("consent_required")
    );

    s.connect("read").await;
    let went_on = (SITE.to_string(), None, true);
    assert_eq!(back(&s.authorize(&s.bob.1, &silent).await), went_on);
    assert_eq!(back(&s.authorize(&s.bob.1, &[]).await), went_on);
    let (_, answer) = s.question(&[]).await;
    assert!(
        text(&answer, "redirect_to").starts_with(SITE),
        "the page is told too"
    );
    let page = format!("{BASE}/console/oauth/authorize");
    // Less than that is another connection, so Bob is asked for it too.
    s.connect("read write").await;
    let less = [("scope", "write"), ("prompt", "none")];
    assert_eq!(
        back(&s.authorize(&s.bob.1, &less).await),
        refused("consent_required")
    );
    for asked in [
        [("scope", "write"), ("prompt", "")],
        [("scope", "read"), ("prompt", "consent")],
        [
            ("scope", "read"),
            ("redirect_uri", "http://127.0.0.1:4711/callback"),
        ],
    ] {
        assert_eq!(
            s.authorize(&s.bob.1, &asked).await.sent().0,
            page,
            "{asked:?}"
        );
    }

    // Signing in again: Bob's session is from before the app asked.
    let ago = "UPDATE sessions SET created_at = now() - interval '1 hour' WHERE entity_id = $1";
    query(ago)
        .on_sqlite(
            "UPDATE sessions SET created_at = atom_ts_add(now(), -3600) WHERE entity_id = $1",
        )
        .bind(s.bob.0)
        .execute(s.w.state.pool())
        .await
        .expect("an hour ago");
    let stale = [("prompt", "none"), ("max_age", "60")];
    assert_eq!(
        back(&s.authorize(&s.bob.1, &stale).await),
        refused("login_required")
    );
    let sent = s
        .authorize(&s.bob.1, &[("prompt", "login"), ("asked_at", "1")])
        .await;
    let (to, query) = sent.sent();
    assert_eq!(to, page);
    assert_ne!(of(&query, "asked_at"), Some("1"), "not for the app to say");
    let (_, asked) = s.question(&[("max_age", "60")]).await;
    assert_eq!(asked["sign_in_again"], true);
    let now = json!({ "query": s.request(&[("prompt", "login")]), "allow": true });
    assert_eq!(s.decide(&s.bob.1, now).await.0, StatusCode::CONFLICT);
    // When the app asked is Atom's word: nobody else can say it, and it is
    // worth nothing with another request.
    let marked = of(&query, "asked_at").expect("asked_at").to_string();
    let long_ago = (chrono::Utc::now().timestamp() - 7200).to_string();
    let forged = marked.replacen(|c: char| c.is_ascii_digit(), "0", 1);
    let login = ("prompt", "login");
    let since = [login, ("asked_at", marked.as_str())];
    for with in [
        vec![login, ("asked_at", long_ago.as_str())],
        vec![("max_age", "60"), ("asked_at", long_ago.as_str())],
        vec![login, ("asked_at", forged.as_str())],
        since.to_vec(),
    ] {
        let (_, asked) = s.question(&with).await;
        assert_eq!(asked["sign_in_again"], true, "{with:?}: {asked}");
        let yes = json!({ "query": s.request(&with), "allow": true });
        let (status, _) = s.decide(&s.bob.1, yes).await;
        assert_eq!(status, StatusCode::CONFLICT, "{with:?}");
    }
    crate::common::db::query("UPDATE sessions SET created_at = now() WHERE entity_id = $1")
        .bind(s.bob.0)
        .execute(s.w.state.pool())
        .await
        .expect("signs in again");
    let (_, answer) = s.question(&since).await;
    assert!(
        answer["redirect_to"].is_string(),
        "Bob did, since: {answer}"
    );
    let other = [login, ("nonce", "n"), ("asked_at", marked.as_str())];
    let (_, asked) = s.question(&other).await;
    assert_eq!(asked["sign_in_again"], true, "another request: {asked}");
}

#[tokio::test]
#[ignore = "requires a test database"]
async fn what_is_wrong_goes_to_the_app_unless_the_address_is_not_its_own() {
    let s = scene().await;
    for (with, error) in [
        (
            vec![("response_type", "token")],
            "unsupported_response_type",
        ),
        (vec![("response_type", "")], "invalid_request"),
        (vec![("code_challenge", "")], "invalid_request"),
        (vec![("code_challenge_method", "plain")], "invalid_request"),
        (vec![("code_challenge_method", "")], "invalid_request"),
        (vec![("code_challenge", "short")], "invalid_request"),
        (vec![("scope", "phone")], "invalid_scope"),
        (vec![("scope", "Device:fly")], "invalid_scope"),
        (vec![("scope", "Tenant:manage_members")], "invalid_scope"),
        (
            vec![("resource", "https://other.example.com/mcp")],
            "invalid_target",
        ),
        (vec![("prompt", "none login")], "invalid_request"),
        (vec![("request", "e30.e30.")], "request_not_supported"),
        (
            vec![("request_uri", "https://a.b/c")],
            "request_uri_not_supported",
        ),
    ] {
        let sent = s.authorize(&s.bob.1, &with).await;
        let (to, query) = sent.sent();
        assert_eq!(
            (to.as_str(), of(&query, "error")),
            (SITE, Some(error)),
            "{with:?}"
        );
        assert_eq!(of(&query, "state"), Some("a b&c"));
        assert_eq!(of(&query, "iss"), Some(BASE));
    }
    let page = format!("{BASE}/console/oauth/authorize");
    for with in [
        ("redirect_uri", "https://evil.example.com/callback"),
        ("redirect_uri", "https://app.example.com/callback/.."),
        ("redirect_uri", ""),
        ("client_id", "nobody"),
        ("client_id", ""),
    ] {
        assert_eq!(
            s.authorize(&s.bob.1, &[with]).await.sent().0,
            page,
            "{with:?}"
        );
        assert_eq!(
            s.authorize("", &[with, ("prompt", "none")]).await.sent().0,
            page
        );
        let (status, said) = s.question(&[with]).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{said}");
        let yes = json!({ "query": s.request(&[with]), "allow": true });
        assert_eq!(s.decide(&s.bob.1, yes).await.0, StatusCode::BAD_REQUEST);
    }
    // A form comes without cookies, so it asks again.
    let mut again = Request::post("/oauth/authorize");
    again = again.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    let again = again.body(Body::from(s.request(&[]))).unwrap();
    let again = s.ask(again).await;
    assert_eq!(
        (again.status, again.sent().0),
        (303, format!("{BASE}/oauth/authorize"))
    );
}

#[tokio::test]
#[ignore = "requires a test database"]
async fn an_app_with_a_secret_shows_it_and_who_runs_the_platform_manages_apps() {
    let mut s = scene().await;
    let app = s.register(true).await;
    let (id, secret) = (
        text(&app["client"], "client_id").to_string(),
        text(&app, "client_secret").to_string(),
    );
    s.app = app;
    let with = |code: String, extra: Vec<(&'static str, String)>| {
        let mut pairs = vec![
            ("grant_type", "authorization_code".to_string()),
            ("redirect_uri", SITE.to_string()),
            ("code_verifier", VERIFIER.to_string()),
            ("code", code),
        ];
        pairs.extend(extra);
        pairs
    };
    fn lend<'a>(pairs: &'a [(&'static str, String)]) -> Vec<(&'a str, &'a str)> {
        pairs.iter().map(|(k, v)| (*k, v.as_str())).collect()
    }
    let code = s.code(&[], json!({})).await;
    for (extra, basic) in [
        (vec![("client_id", id.clone())], None),
        (
            vec![("client_id", id.clone()), ("client_secret", "wrong".into())],
            None,
        ),
        (vec![], Some((id.as_str(), "wrong"))),
    ] {
        let pairs = with(code.clone(), extra);
        let refused = s.post("/oauth/token", &lend(&pairs), basic).await;
        assert_eq!(
            (refused.status, text(&refused.body, "error")),
            (401, "invalid_client")
        );
        assert_eq!(refused.header(header::WWW_AUTHENTICATE), "Basic");
    }
    let pairs = with(code, vec![]);
    let got = s
        .post("/oauth/token", &lend(&pairs), Some((&id, &secret)))
        .await;
    assert_eq!(got.status, 200, "{}", got.body);
    let posted = vec![("client_id", id.clone()), ("client_secret", secret.clone())];
    let pairs = with(s.code(&[], json!({})).await, posted);
    assert_eq!(
        s.post("/oauth/token", &lend(&pairs), None).await.status,
        200
    );

    let row = text(&s.app["client"], "id").to_string();
    let path = format!("/oauth-clients/{row}");
    for by in [&s.bob.1, text(&got.body, "access_token")] {
        for (method, path, body) in [
            (Method::GET, "/oauth-clients", None),
            (
                Method::POST,
                "/oauth-clients",
                Some(json!({ "name": "Mine", "redirect_uris": [SITE] })),
            ),
            (
                Method::PATCH,
                path.as_str(),
                Some(json!({ "name": "Mine" })),
            ),
            (Method::DELETE, path.as_str(), None),
        ] {
            let status = s.status(method.clone(), path, by, body).await;
            assert_eq!(status, 403, "{method} {path}");
        }
    }
    let bad = json!({ "name": "Bad", "redirect_uris": ["javascript:alert(1)"] });
    let status = s
        .status(Method::POST, "/oauth-clients", &s.ada, Some(bad))
        .await;
    assert_eq!(status, 400);

    let rename = Some(json!({ "name": "Planner 2" }));
    let (_, renamed) = s.w.send(Method::PATCH, &path, &s.ada, rename).await;
    assert_eq!(renamed["name"], "Planner 2");
    assert_eq!(renamed["redirect_uris"], json!([SITE, PROGRAM]));
    assert_eq!(renamed["people"], 1);

    let secret_path = format!("{path}/secret");
    let (_, rotated) = s.w.send(Method::POST, &secret_path, &s.ada, None).await;
    let fresh = text(&rotated, "client_secret");
    let again = [
        ("grant_type", "refresh_token"),
        ("refresh_token", text(&got.body, "refresh_token")),
    ];
    let old = s.post("/oauth/token", &again, Some((&id, &secret))).await;
    assert_eq!(old.status, 401);
    let new = s.post("/oauth/token", &again, Some((&id, fresh))).await;
    assert_eq!(new.status, 200, "Bob stays connected: {}", new.body);

    let (_, page) =
        s.w.send(Method::GET, "/oauth-clients?limit=1&offset=1", &s.ada, None)
            .await;
    let shown = page["items"].as_array().map(Vec::len);
    let more = page["total"].as_i64().is_some_and(|total| total > 1);
    assert_eq!((shown, more), (Some(1), true), "{page}");

    assert!(s.works(&new.body).await);
    assert_eq!(s.status(Method::DELETE, &path, &s.ada, None).await, 204);
    assert!(!s.works(&new.body).await);
    let (_, all) = s.w.send(Method::GET, "/oauth-clients", &s.ada, None).await;
    let left = all["items"]
        .as_array()
        .expect("apps")
        .iter()
        .any(|c| c["id"] == *row);
    assert!(!left);
}

#[tokio::test]
#[ignore = "requires a test database"]
async fn an_app_learns_who_signed_in() {
    let s = scene().await;
    let who = [("scope", "openid email profile"), ("nonce", "n-1")];
    let (_, asked) = s.question(&who).await;
    assert_eq!(asked["fixed"], json!(["openid"]));
    assert_eq!(
        asked["tenants"],
        json!([]),
        "nothing of theirs is asked for"
    );
    let code = s.code(&who, json!({ "scopes": ["email"] })).await;
    let got = s.exchange(&code, &[]).await.body;
    assert_eq!(got["scope"], "email openid");
    assert!(got["refresh_token"].is_null(), "signing in needs no more");

    let db = s.w.state.pool();
    let jwks = Request::get("/.well-known/jwks.json");
    let jwks = s.ask(jwks.body(Body::empty()).unwrap()).await;
    assert_eq!(jwks.header(header::ACCESS_CONTROL_ALLOW_ORIGIN), "*");
    let id_token = text(&got, "id_token");
    let claims = verified(id_token, &jwks.body, s.client_id());
    assert_eq!(claims["iss"], BASE);
    assert_eq!(claims["sub"], json!(s.bob.0));
    assert_eq!(claims["nonce"], "n-1");
    assert_eq!(claims["email"], json!(s.bob.2));
    assert_eq!(
        claims["email_verified"], false,
        "Bob never showed it is his"
    );
    assert!(claims["name"].is_null(), "Bob took this out");
    let signed_in = claims["auth_time"].as_i64().expect("auth_time");
    assert!((chrono::Utc::now().timestamp() - signed_in).abs() < 60);

    let info = |token: String| {
        let request = Request::get("/oauth/userinfo")
            .header(header::AUTHORIZATION, format!("Bearer {token}"));
        s.ask(request.body(Body::empty()).unwrap())
    };
    let access = text(&got, "access_token").to_string();
    let told = info(access.clone()).await;
    assert_eq!(
        told.body,
        json!({ "sub": s.bob.0, "email": s.bob.2, "email_verified": false })
    );
    // Knowing who Bob is opens nothing of his.
    let devices = json!({ "model": "Device", "tenant_id": s.acme });
    let listed = s.w.send(Method::POST, "/app/list", &access, Some(devices));
    let listed = listed.await.1;
    assert!(
        listed["items"].as_array().is_none_or(Vec::is_empty),
        "{listed}"
    );
    // An ID token, Bob's own session and an app that did not ask are refused.
    for (token, status) in [
        (id_token.to_string(), 401),
        (s.bob.1.clone(), 401),
        (
            text(&s.connect("read").await, "access_token").to_string(),
            403,
        ),
    ] {
        let refused = info(token).await;
        assert_eq!(refused.status, status);
        assert!(refused
            .header(header::WWW_AUTHENTICATE)
            .starts_with("Bearer error="));
    }
    assert_eq!(
        s.status(Method::GET, "/auth/session", id_token, None).await,
        401
    );

    // Staying connected, and a fresh ID token with each refresh.
    query("UPDATE entity_emails SET verified_at = now() WHERE entity_id = $1")
        .bind(s.bob.0)
        .execute(db)
        .await
        .expect("verify");
    let stays = s.connect("openid profile email offline_access").await;
    let again = s.refresh(text(&stays, "refresh_token")).await.body;
    let claims = verified(text(&again, "id_token"), &jwks.body, s.client_id());
    assert!(text(&claims, "name").starts_with("bob"));
    assert_eq!(claims["email_verified"], true);
    assert_eq!(claims["auth_time"], signed_in);
    assert!(claims["nonce"].is_null());
}

/// The claims of an ID token, as an app checks them: by the public keys alone.
fn verified(token: &str, jwks: &Value, client_id: &str) -> Value {
    let head = URL_SAFE_NO_PAD
        .decode(token.split('.').next().unwrap())
        .unwrap();
    let head: Value = serde_json::from_slice(&head).unwrap();
    let mut keys = jwks["keys"].as_array().expect("keys").iter();
    let key = keys.find(|key| key["kid"] == head["kid"]).expect("key");
    let key = jsonwebtoken::DecodingKey::from_ec_components(text(key, "x"), text(key, "y"));
    let mut rules = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::ES256);
    rules.set_audience(&[client_id]);
    rules.set_issuer(&[BASE]);
    let decoded = jsonwebtoken::decode::<Value>(token, &key.expect("key"), &rules);
    decoded.expect("an ID token").claims
}

#[tokio::test]
#[ignore = "requires a test database"]
async fn an_app_describes_itself_at_its_own_address() {
    let asked = Arc::new(AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let site = {
        let (asked, base) = (asked.clone(), base.clone());
        axum::Router::new().fallback(move |uri: axum::http::Uri| {
            asked.fetch_add(1, Ordering::SeqCst);
            let base = base.clone();
            async move {
                use axum::response::{IntoResponse, Redirect};
                let id = format!("{base}{}", uri.path());
                match uri.path() {
                    "/moved.json" => Redirect::temporary("/client.json").into_response(),
                    "/large.json" => "x".repeat(100_000).into_response(),
                    "/other.json" => axum::Json(json!({
                        "client_id": format!("{base}/client.json"), "redirect_uris": [SITE],
                    }))
                    .into_response(),
                    _ => axum::Json(json!({
                        "client_id": id, "client_name": "Agent",
                        "redirect_uris": [SITE, PROGRAM], "token_endpoint_auth_method": "none",
                    }))
                    .into_response(),
                }
            }
        })
    };
    tokio::spawn(async move { axum::serve(listener, site).await });

    let mut s = scene_with(|c| c.oauth_provider.insecure_documents = true).await;
    // Unique to this run: documents are remembered by address.
    let id = format!("{base}/{}.json", Uuid::new_v4());
    s.app = json!({ "client": { "client_id": id } });

    // Nobody has Atom fetch anything without signing in.
    s.authorize("", &[]).await;
    s.authorize("", &[("prompt", "none")]).await;
    assert_eq!(asked.load(Ordering::SeqCst), 0);

    let (status, question) = s.question(&[]).await;
    assert_eq!(status, StatusCode::OK, "{question}");
    assert_eq!(
        (text(&question, "app"), text(&question, "host")),
        ("Agent", "127.0.0.1")
    );
    let port = [("redirect_uri", "http://127.0.0.1:51234/callback")];
    let code = s.code(&port, json!({})).await;
    let got = s.exchange(&code, &port).await;
    assert_eq!(got.status, 200, "{}", got.body);
    assert!(s.works(&got.body).await);
    assert_eq!(asked.load(Ordering::SeqCst), 1, "read once");

    let (_, all) = s.w.send(Method::GET, "/oauth-clients", &s.ada, None).await;
    let all = all["items"].as_array().expect("apps").clone();
    let kept = all.iter().find(|c| c["client_id"] == *id).expect("kept");
    assert_eq!(
        (&kept["from_document"], &kept["people"]),
        (&json!(true), &json!(1))
    );
    let path = format!("/oauth-clients/{}", text(kept, "id"));
    let rename = Some(json!({ "name": "Mine" }));
    assert_eq!(s.status(Method::PATCH, &path, &s.ada, rename).await, 409);

    for bad in ["moved", "large", "other"] {
        let id = format!("{base}/{bad}.json");
        let (status, said) = s.question(&[("client_id", &id)]).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {said}");
    }
    // The deployment stops taking apps from there.
    s.w.state.config.oauth_provider.client_hosts = ClientHosts::Only(vec!["claude.ai".into()]);
    assert_eq!(s.question(&[]).await.0, StatusCode::BAD_REQUEST);
    let late = s.refresh(text(&got.body, "refresh_token")).await;
    assert_eq!(late.status, 401);
}

#[tokio::test]
#[ignore = "requires a test database"]
async fn an_mcp_client_finds_its_way_from_a_refusal() {
    let mut s = scene().await;
    let mcp = || {
        let request = Request::post("/mcp").header(header::CONTENT_TYPE, "application/json");
        request.body(Body::from("{}")).unwrap()
    };
    let refused = s.ask(mcp()).await;
    assert_eq!(refused.status, 401);
    let says = refused.header(header::WWW_AUTHENTICATE);
    let (_, at) = says.split_once("resource_metadata=\"").expect("pointer");
    let path = at.trim_end_matches('"').strip_prefix(BASE).expect("here");
    let get = |path: &str| Request::get(path).body(Body::empty()).unwrap();
    let resource = s.ask(get(path)).await.body;
    assert_eq!(resource["resource"], format!("{BASE}/mcp"));
    assert_eq!(resource["authorization_servers"], json!([BASE]));
    for path in ["oauth-authorization-server", "openid-configuration"] {
        let server = s.ask(get(&format!("/.well-known/{path}"))).await;
        assert_eq!(server.header(header::CONTENT_TYPE), "application/json");
        assert_eq!(server.body["issuer"], BASE);
        assert_eq!(server.body["client_id_metadata_document_supported"], true);
        assert_eq!(
            server.body["userinfo_endpoint"],
            format!("{BASE}/oauth/userinfo")
        );
    }
    let preflight = Request::options("/oauth/token")
        .header(header::ORIGIN, "https://spa.example.com")
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST");
    let preflight = s.ask(preflight.body(Body::empty()).unwrap()).await;
    assert_eq!(preflight.header(header::ACCESS_CONTROL_ALLOW_ORIGIN), "*");

    // Off, there is nothing to find, and what was given out stops working.
    let tokens = s.connect("read").await;
    s.w.state.config.oauth_provider.enabled = false;
    assert_eq!(
        s.ask(mcp()).await.header(header::WWW_AUTHENTICATE),
        "Bearer"
    );
    for path in [
        "/.well-known/oauth-authorization-server",
        "/.well-known/openid-configuration",
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-protected-resource/mcp",
        "/oauth/authorize",
    ] {
        assert_eq!(s.ask(get(path)).await.status, 404, "{path}");
    }
    assert!(!s.works(&tokens).await);
    let late = s.refresh(text(&tokens, "refresh_token")).await;
    assert_eq!(late.status, 400);
}

#[tokio::test]
#[ignore = "requires a test database"]
async fn only_the_person_in_person_lets_an_app_in() {
    let mut s = scene_with(|c| c.view_as_enabled = true).await;
    s.w.state = s.w.state.clone().with_reader().await.expect("a reader");
    let yes = json!({ "query": s.request(&[]), "allow": true });
    let own = json!({ "name": "all", "scoped": false, "scopes": [] });
    let scoped = json!([{ "model": "Device", "action": "read" }]);
    let mut tokens = vec![s.w.token(&s.bob.1, scoped).await];
    let (_, made) =
        s.w.send(Method::POST, "/access-tokens", &s.bob.1, Some(own))
            .await;
    tokens.extend(made["token"].as_str().map(str::to_string));
    let ada = s.w.sign_in(&s.bob.2, World::PASSWORD).await;
    assert!(ada.1.is_some());
    let look = json!({ "entity_id": s.bob.0, "reason": "ticket 7" });
    let (_, viewing) =
        s.w.send(Method::POST, "/auth/view-as", &s.ada, Some(look))
            .await;
    tokens.push(text(&viewing, "token").to_string());
    for token in &tokens {
        let (status, said) = s.decide(token, yes.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{said}");
    }
    // Another site's page has the browser send Bob's cookie.
    let forged = Request::post("/oauth/authorization")
        .header(header::COOKIE, format!("atom_token={}", s.bob.1))
        .header(header::ORIGIN, "https://evil.example.com")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(yes.to_string()))
        .unwrap();
    assert_eq!(s.ask(forged).await.status, 403);
}

#[tokio::test]
#[ignore = "requires a test database"]
async fn what_no_longer_works_is_deleted() {
    let s = scene().await;
    let db = s.w.state.pool();
    let (idle, used) = (s.connect("read").await, s.connect("write").await);
    let count = |table: &'static str| {
        let sql = format!(
            "SELECT count(*) FROM {table} t JOIN oauth_grants g ON g.credential_id = t.credential_id WHERE g.entity_id = $1"
        );
        async move {
            let count: i64 = query_scalar(&sql)
                .bind(s.bob.0)
                .fetch_one(db)
                .await
                .unwrap();
            count
        }
    };
    oauth::tokens::purge(&s.w.state, 100_000)
        .await
        .expect("purge");
    assert_eq!(count("oauth_refresh_tokens").await, 2);
    assert!(s.works(&idle).await && s.works(&used).await);

    // Two months pass; `write` was used yesterday.
    for (sql, lite) in [
        (
            "UPDATE oauth_codes SET expires_at = expires_at - interval '60 days'",
            "UPDATE oauth_codes SET expires_at = atom_ts_add(expires_at, -5184000)",
        ),
        (
            "UPDATE oauth_refresh_tokens SET expires_at = expires_at - interval '60 days'
             WHERE credential_id IN (SELECT credential_id FROM oauth_grants WHERE scope = 'read')",
            "UPDATE oauth_refresh_tokens SET expires_at = atom_ts_add(expires_at, -5184000)
             WHERE credential_id IN (SELECT credential_id FROM oauth_grants WHERE scope = 'read')",
        ),
        (
            "UPDATE credentials SET last_used_at = now() - interval '60 days'
             WHERE id IN (SELECT credential_id FROM oauth_grants WHERE scope = 'read')",
            "UPDATE credentials SET last_used_at = atom_ts_add(now(), -5184000)
             WHERE id IN (SELECT credential_id FROM oauth_grants WHERE scope = 'read')",
        ),
    ] {
        query(sql)
            .on_sqlite(lite)
            .execute(db)
            .await
            .expect("two months");
    }
    oauth::tokens::purge(&s.w.state, 100_000)
        .await
        .expect("purge");
    assert_eq!(count("oauth_codes").await, 0);
    assert_eq!(count("oauth_refresh_tokens").await, 1);
    assert_eq!(count("oauth_grants").await, 1);
    assert!(!s.works(&idle).await && s.works(&used).await);
    // The app Ada registered stays.
    let (_, all) = s.w.send(Method::GET, "/oauth-clients", &s.ada, None).await;
    let mut all = all["items"].as_array().expect("apps").iter();
    assert!(all.any(|c| c["client_id"] == *s.client_id()));
}

/// Signing keys turn over; tokens of the key before still work.
#[tokio::test]
#[ignore = "requires a test database"]
async fn tokens_outlive_a_key_rotation() {
    let s = scene().await;
    let tokens = s.connect("read").await;
    let fresh = keys::rotate(s.w.state.pool(), &s.w.state.config.signing_keys);
    *s.w.state.keys.write().await = fresh.await.expect("rotate");
    assert!(s.works(&tokens).await);
}
