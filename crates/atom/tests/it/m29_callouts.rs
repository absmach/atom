//! Callout integration tests.
//!
//! These tests spin up in-process mock HTTP and gRPC policy services and
//! drive the [`atom::callout::CalloutService`] runner end-to-end. Except for
//! the ignored ones, which ask Atom's GraphQL API, they do not require the DB,
//! so they run under plain `cargo test`.

use std::{
    collections::BTreeSet,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use atom::callout::{
    config::{
        CalloutsFile, EndpointConfig, EndpointId, GrpcTransportConfig, HttpMethod,
        HttpTransportConfig, OnError, OperationConfig, TransportConfig,
    },
    envelope::Actor,
    CalloutOutcome, CalloutService, CalloutsConfig,
};
use axum::{extract::State, http::Method, routing::post, Json, Router};
use tokio::{net::TcpListener, sync::oneshot};

use crate::common::app::World;

// ─── HTTP mock ────────────────────────────────────────────────────────────

#[derive(Clone)]
struct HttpMockState {
    recorded: Arc<Mutex<Vec<serde_json::Value>>>,
    behaviour: Behaviour,
}

#[derive(Clone)]
enum Behaviour {
    Allow,
    Deny(String),
    /// Sleep for the given duration before responding — used to force a
    /// timeout on the client side.
    Delay(Duration),
    /// Return HTTP 500 with a body.
    Error(String),
}

async fn http_handler(
    State(state): State<HttpMockState>,
    Json(body): Json<serde_json::Value>,
) -> Result<axum::response::Response, (axum::http::StatusCode, String)> {
    state.recorded.lock().unwrap().push(body);
    match &state.behaviour {
        Behaviour::Allow => Ok(Json(serde_json::json!({"decision": "allow"})).into_response()),
        Behaviour::Deny(reason) => Ok(Json(serde_json::json!({
            "decision": "deny",
            "reason": reason,
        }))
        .into_response()),
        Behaviour::Delay(d) => {
            tokio::time::sleep(*d).await;
            Ok(Json(serde_json::json!({"decision": "allow"})).into_response())
        }
        Behaviour::Error(msg) => Err((axum::http::StatusCode::INTERNAL_SERVER_ERROR, msg.clone())),
    }
}

fn axum_response_into<T: axum::response::IntoResponse>() {}

use axum::response::IntoResponse;

async fn spawn_http_mock(behaviour: Behaviour) -> (String, HttpMockState, oneshot::Sender<()>) {
    let state = HttpMockState {
        recorded: Arc::new(Mutex::new(Vec::new())),
        behaviour,
    };
    let app = Router::new()
        .route("/authz", post(http_handler))
        .with_state(state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = oneshot::channel();
    tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = rx.await;
            })
            .await
            .unwrap();
    });
    let _: fn() = axum_response_into::<axum::response::Response>;
    (format!("http://{addr}/authz"), state, tx)
}

// ─── gRPC mock ────────────────────────────────────────────────────────────

use atom_proto::atom::v1 as callout_proto;

use callout_proto::{
    callout_service_check_response::Decision as ProtoDecision,
    callout_service_server::CalloutServiceServer, CalloutServiceCheckResponse,
};

struct GrpcMock {
    recorded: Arc<Mutex<Vec<callout_proto::CalloutServiceCheckRequest>>>,
    behaviour: Behaviour,
}

#[tonic::async_trait]
impl callout_proto::callout_service_server::CalloutService for GrpcMock {
    async fn check(
        &self,
        request: tonic::Request<callout_proto::CalloutServiceCheckRequest>,
    ) -> Result<tonic::Response<CalloutServiceCheckResponse>, tonic::Status> {
        self.recorded.lock().unwrap().push(request.into_inner());
        match &self.behaviour {
            Behaviour::Allow => Ok(tonic::Response::new(CalloutServiceCheckResponse {
                decision: ProtoDecision::Allow as i32,
                reason: String::new(),
            })),
            Behaviour::Deny(reason) => Ok(tonic::Response::new(CalloutServiceCheckResponse {
                decision: ProtoDecision::Deny as i32,
                reason: reason.clone(),
            })),
            Behaviour::Delay(d) => {
                tokio::time::sleep(*d).await;
                Ok(tonic::Response::new(CalloutServiceCheckResponse {
                    decision: ProtoDecision::Allow as i32,
                    reason: String::new(),
                }))
            }
            Behaviour::Error(msg) => Err(tonic::Status::internal(msg.clone())),
        }
    }
}

async fn spawn_grpc_mock(
    behaviour: Behaviour,
) -> (
    String,
    Arc<Mutex<Vec<callout_proto::CalloutServiceCheckRequest>>>,
    oneshot::Sender<()>,
) {
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let svc = GrpcMock {
        recorded: recorded.clone(),
        behaviour,
    };
    let addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let listener = TcpListener::bind(addr).await.unwrap();
    let bound = listener.local_addr().unwrap();
    let incoming = tonic::transport::server::TcpIncoming::from_listener(
        listener,
        true,
        Some(Duration::from_secs(1)),
    )
    .unwrap();
    let (tx, rx) = oneshot::channel();
    tokio::spawn(async move {
        tonic::transport::Server::builder()
            .add_service(CalloutServiceServer::new(svc))
            .serve_with_incoming_shutdown(incoming, async {
                let _ = rx.await;
            })
            .await
            .unwrap();
    });
    (format!("http://{bound}"), recorded, tx)
}

// ─── config helpers ───────────────────────────────────────────────────────

fn http_endpoint(id: &str, url: &str, on_error: OnError, timeout_ms: u64) -> EndpointConfig {
    EndpointConfig {
        id: EndpointId(id.to_string()),
        transport: TransportConfig::Http(HttpTransportConfig {
            url: url.to_string(),
            method: HttpMethod::Post,
            headers: Default::default(),
        }),
        timeout_ms,
        tls: None,
        on_error,
    }
}

fn grpc_endpoint(id: &str, address: &str, on_error: OnError, timeout_ms: u64) -> EndpointConfig {
    EndpointConfig {
        id: EndpointId(id.to_string()),
        transport: TransportConfig::Grpc(GrpcTransportConfig {
            address: address.to_string(),
        }),
        timeout_ms,
        tls: None,
        on_error,
    }
}

fn op(name: &str, endpoints: &[&str], include: &[&str]) -> OperationConfig {
    OperationConfig {
        name: name.to_string(),
        endpoints: endpoints
            .iter()
            .map(|e| EndpointId(e.to_string()))
            .collect(),
        include: include.iter().map(|s| s.to_string()).collect(),
        extra: Default::default(),
    }
}

fn build_service(endpoints: Vec<EndpointConfig>, ops: Vec<OperationConfig>) -> CalloutsFile {
    CalloutsFile {
        callouts: atom::callout::config::CalloutsSection {
            endpoints,
            operations: ops,
        },
    }
}

fn dummy_actor() -> Actor {
    Actor {
        entity_id: "00000000-0000-0000-0000-000000000001".into(),
        tenant_id: "22222222-2222-2222-2222-222222222222".into(),
        scope: "session".into(),
        ..Default::default()
    }
}

// ─── tests ────────────────────────────────────────────────────────────────

#[tokio::test]
async fn http_allow_lets_call_through_and_forwards_payload() {
    let (url, mock, shutdown) = spawn_http_mock(Behaviour::Allow).await;
    let cfg = CalloutsConfig::build(build_service(
        vec![http_endpoint("policy", &url, OnError::Deny, 2000)],
        vec![op(
            "createEntity",
            &["policy"],
            &["actor.entity_id", "args.input.name"],
        )],
    ))
    .unwrap();
    let svc = CalloutService::build(cfg).await.unwrap();

    let outcome = svc
        .check(
            "createEntity",
            dummy_actor(),
            serde_json::json!({"input": {"name": "gadget", "kind": "device"}}),
        )
        .await;
    assert!(matches!(outcome, CalloutOutcome::Allow));

    let recorded = mock.recorded.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0]["operation"], "createEntity");
    assert_eq!(
        recorded[0]["actor"]["entity_id"],
        "00000000-0000-0000-0000-000000000001"
    );
    // Only whitelisted args made it through.
    assert_eq!(recorded[0]["args"]["input"]["name"], "gadget");
    assert!(recorded[0]["args"]["input"].get("kind").is_none());

    let _ = shutdown.send(());
}

#[tokio::test]
async fn http_deny_short_circuits_with_reason_and_endpoint() {
    let (url, _mock, shutdown) =
        spawn_http_mock(Behaviour::Deny("policy blocks new entities".into())).await;
    let cfg = CalloutsConfig::build(build_service(
        vec![http_endpoint("policy", &url, OnError::Deny, 2000)],
        vec![op("createEntity", &["policy"], &[])],
    ))
    .unwrap();
    let svc = CalloutService::build(cfg).await.unwrap();

    let outcome = svc
        .check("createEntity", dummy_actor(), serde_json::json!({}))
        .await;
    match outcome {
        CalloutOutcome::Deny {
            reason,
            endpoint_id,
        } => {
            assert_eq!(endpoint_id, "policy");
            assert!(reason.contains("policy blocks new entities"));
        }
        other => panic!("expected deny, got {other:?}"),
    }
    let _ = shutdown.send(());
}

#[tokio::test]
async fn http_timeout_denies_when_on_error_deny() {
    let (url, _mock, shutdown) =
        spawn_http_mock(Behaviour::Delay(Duration::from_millis(500))).await;
    let cfg = CalloutsConfig::build(build_service(
        vec![http_endpoint("policy", &url, OnError::Deny, 50)],
        vec![op("createEntity", &["policy"], &[])],
    ))
    .unwrap();
    let svc = CalloutService::build(cfg).await.unwrap();

    let outcome = svc
        .check("createEntity", dummy_actor(), serde_json::json!({}))
        .await;
    assert!(
        matches!(outcome, CalloutOutcome::Deny { .. }),
        "expected deny, got {outcome:?}"
    );
    let _ = shutdown.send(());
}

#[tokio::test]
async fn http_transport_error_allows_when_on_error_allow() {
    let (url, _mock, shutdown) = spawn_http_mock(Behaviour::Error("upstream broken".into())).await;
    let cfg = CalloutsConfig::build(build_service(
        vec![http_endpoint("policy", &url, OnError::Allow, 2000)],
        vec![op("createEntity", &["policy"], &[])],
    ))
    .unwrap();
    let svc = CalloutService::build(cfg).await.unwrap();

    let outcome = svc
        .check("createEntity", dummy_actor(), serde_json::json!({}))
        .await;
    assert!(
        matches!(outcome, CalloutOutcome::Allow),
        "expected allow-on-error, got {outcome:?}"
    );
    let _ = shutdown.send(());
}

#[tokio::test]
async fn multi_endpoint_chain_all_must_allow_and_fails_fast() {
    let (allow_url, allow_mock, allow_shutdown) = spawn_http_mock(Behaviour::Allow).await;
    let (deny_url, _deny_mock, deny_shutdown) =
        spawn_http_mock(Behaviour::Deny("second stage denied".into())).await;
    let (never_url, never_mock, never_shutdown) = spawn_http_mock(Behaviour::Allow).await;

    let cfg = CalloutsConfig::build(build_service(
        vec![
            http_endpoint("stage1", &allow_url, OnError::Deny, 2000),
            http_endpoint("stage2", &deny_url, OnError::Deny, 2000),
            http_endpoint("stage3", &never_url, OnError::Deny, 2000),
        ],
        vec![op("createEntity", &["stage1", "stage2", "stage3"], &[])],
    ))
    .unwrap();
    let svc = CalloutService::build(cfg).await.unwrap();

    let outcome = svc
        .check("createEntity", dummy_actor(), serde_json::json!({}))
        .await;
    match outcome {
        CalloutOutcome::Deny { endpoint_id, .. } => assert_eq!(endpoint_id, "stage2"),
        other => panic!("expected deny at stage2, got {other:?}"),
    }
    // stage1 was called, stage3 was not.
    assert_eq!(allow_mock.recorded.lock().unwrap().len(), 1);
    assert_eq!(never_mock.recorded.lock().unwrap().len(), 0);

    let _ = allow_shutdown.send(());
    let _ = deny_shutdown.send(());
    let _ = never_shutdown.send(());
}

#[tokio::test]
async fn grpc_allow_and_deny_end_to_end() {
    let (address, recorded, shutdown) = spawn_grpc_mock(Behaviour::Allow).await;
    // Give the server a beat to be ready.
    tokio::time::sleep(Duration::from_millis(100)).await;

    let cfg = CalloutsConfig::build(build_service(
        vec![grpc_endpoint("policy", &address, OnError::Deny, 3000)],
        vec![op(
            "authzCheck",
            &["policy"],
            &["actor.entity_id", "args.action"],
        )],
    ))
    .unwrap();
    let svc = CalloutService::build(cfg).await.unwrap();

    let outcome = svc
        .check(
            "authzCheck",
            dummy_actor(),
            serde_json::json!({"action": "publish"}),
        )
        .await;
    assert!(matches!(outcome, CalloutOutcome::Allow), "{outcome:?}");
    let entries = recorded.lock().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].operation, "authzCheck");
    assert_eq!(
        entries[0].actor.as_ref().unwrap().entity_id,
        "00000000-0000-0000-0000-000000000001"
    );
    drop(entries);
    let _ = shutdown.send(());
}

#[tokio::test]
async fn grpc_deny_short_circuits() {
    let (address, _recorded, shutdown) =
        spawn_grpc_mock(Behaviour::Deny("grpc says no".into())).await;
    tokio::time::sleep(Duration::from_millis(100)).await;

    let cfg = CalloutsConfig::build(build_service(
        vec![grpc_endpoint("policy", &address, OnError::Deny, 3000)],
        vec![op("createEntity", &["policy"], &[])],
    ))
    .unwrap();
    let svc = CalloutService::build(cfg).await.unwrap();

    let outcome = svc
        .check("createEntity", dummy_actor(), serde_json::json!({}))
        .await;
    match outcome {
        CalloutOutcome::Deny { reason, .. } => assert!(reason.contains("grpc says no")),
        other => panic!("expected deny, got {other:?}"),
    }
    let _ = shutdown.send(());
}

#[tokio::test]
async fn unconfigured_operation_short_circuits_to_not_configured() {
    let cfg = CalloutsConfig::build(build_service(vec![], vec![])).unwrap();
    let svc = CalloutService::build(cfg).await.unwrap();

    let outcome = svc
        .check("somethingElse", dummy_actor(), serde_json::json!({}))
        .await;
    assert!(matches!(outcome, CalloutOutcome::NotConfigured));
}

#[tokio::test]
async fn mixed_http_and_grpc_chain_stops_at_first_deny() {
    let (grpc_addr, _grpc_recorded, grpc_shutdown) =
        spawn_grpc_mock(Behaviour::Deny("grpc block".into())).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let (http_url, http_state, http_shutdown) = spawn_http_mock(Behaviour::Allow).await;

    let cfg = CalloutsConfig::build(build_service(
        vec![
            http_endpoint("http-stage", &http_url, OnError::Deny, 2000),
            grpc_endpoint("grpc-stage", &grpc_addr, OnError::Deny, 3000),
        ],
        vec![op("createEntity", &["http-stage", "grpc-stage"], &[])],
    ))
    .unwrap();
    let svc = CalloutService::build(cfg).await.unwrap();

    let outcome = svc
        .check("createEntity", dummy_actor(), serde_json::json!({}))
        .await;
    match outcome {
        CalloutOutcome::Deny { endpoint_id, .. } => assert_eq!(endpoint_id, "grpc-stage"),
        other => panic!("expected deny at grpc-stage, got {other:?}"),
    }
    // http stage recorded one call before grpc denied.
    assert_eq!(http_state.recorded.lock().unwrap().len(), 1);
    let _ = grpc_shutdown.send(());
    let _ = http_shutdown.send(());
}

/// Atom on the tests' database with Ada signed in, then asking the callouts
/// of `cfg`: signing in asks callouts too.
async fn world(cfg: CalloutsConfig) -> (World, uuid::Uuid, String) {
    let mut w = World::start(crate::common::pool().await).await;
    let (ada, token) = w.person("ada").await;
    w.state.callouts = CalloutService::build(cfg).await.unwrap();
    (w, ada, token)
}

/// A callout runs once for its operation however a GraphQL request selects
/// it, through fragments or variables, and is sent the arguments the
/// operation runs with: nulls left out, as REST would send them.
#[tokio::test]
#[ignore]
async fn graphql_callouts_run_however_the_operation_is_selected() {
    let (url, mock, shutdown) = spawn_http_mock(Behaviour::Deny("no".into())).await;
    let cfg = CalloutsConfig::build(build_service(
        vec![http_endpoint("policy", &url, OnError::Deny, 2000)],
        vec![
            op("session", &["policy"], &["args.id"]),
            op(
                "login",
                &["policy"],
                &["args.input.identifier", "args.input.tenantAlias"],
            ),
        ],
    ))
    .unwrap();
    let (w, ada, token) = world(cfg).await;

    let asked = serde_json::json!({ "id": ada });
    let unset = serde_json::json!({ "input": { "identifier": "ada" } });
    let login = |alias: &str| {
        format!(
            r#"login(input: {{ identifier: "ada", secret: "s", tenantAlias: {alias} }}) {{ accessToken }}"#
        )
    };
    for (query, args) in [
        (format!(r#"{{ session(id: "{ada}") {{ id }} }}"#), &asked),
        (
            format!(r#"{{ ... {{ session(id: "{ada}") {{ id }} }} }}"#),
            &asked,
        ),
        (
            format!(r#"{{ ... on QueryRoot {{ ... {{ session(id: "{ada}") {{ id }} }} }} }}"#),
            &asked,
        ),
        (
            format!(
                r#"{{ ...A }} fragment A on QueryRoot {{ ...B }} fragment B on QueryRoot {{ session(id: "{ada}") {{ id }} }}"#
            ),
            &asked,
        ),
        (
            format!(r#"query A($q: ID! = "{ada}") {{ session(id: $q) {{ id }} }}"#),
            &asked,
        ),
        (
            format!("mutation {{ ... {{ {} }} }}", login("null")),
            &unset,
        ),
        (
            format!("mutation A($t: String) {{ {} }}", login("$t")),
            &unset,
        ),
    ] {
        let body = Some(serde_json::json!({ "query": query }));
        let (_, answer) = w.send(Method::POST, "/graphql", &token, body).await;
        assert_eq!(
            answer["errors"][0]["message"], "callout denied (policy): no",
            "{query}: {answer}"
        );
        let sent = std::mem::take(&mut *mock.recorded.lock().unwrap());
        assert_eq!(sent.len(), 1, "{query}: {sent:?}");
        assert_eq!(&sent[0]["args"], args, "{query}");
    }

    // A fragment that contains itself is refused, not followed forever.
    let body = serde_json::json!({ "query": "{ ...A } fragment A on QueryRoot { ...A }" });
    let (_, answer) = w.send(Method::POST, "/graphql", &token, Some(body)).await;
    assert!(answer["errors"][0]["message"].is_string(), "{answer}");
    let _ = shutdown.send(());
}

/// The REST request for the GraphQL operation `name` on `id`.
fn rest(name: &str, id: uuid::Uuid) -> (Method, String, Option<serde_json::Value>) {
    use serde_json::json;
    let tenant = format!("/tenants/{id}");
    let entity = format!("/entities/{id}");
    let (method, path, body) = match name {
        "tenants" => (Method::GET, "/tenants?q=acme".to_string(), None),
        "tenant" => (Method::GET, tenant, None),
        "myTenantRoles" => (Method::GET, tenant + "/my-roles", None),
        "createTenant" => {
            let body = json!({ "name": "Acme", "tags": ["a"] });
            (Method::POST, "/tenants".to_string(), Some(body))
        }
        "updateTenant" => {
            let body = json!({ "name": "Acme", "alias": null });
            (Method::PATCH, tenant, Some(body))
        }
        "deleteTenant" => (Method::DELETE, tenant, None),
        "restoreTenant" => (Method::POST, tenant + "/restore", None),
        "purgeTenant" => (Method::POST, tenant + "/purge", None),
        "enableTenant" => (Method::POST, tenant + "/enable", None),
        "disableTenant" => (Method::POST, tenant + "/disable", None),
        "freezeTenant" => (Method::POST, tenant + "/freeze", None),
        "tenantMembers" => (Method::GET, tenant + "/members?q=ada", None),
        "memberships" => (Method::GET, format!("/memberships?tenant_id={id}"), None),
        "tenantAssignableEntities" => (Method::GET, tenant + "/assignable-entities?q=ada", None),
        "addTenantMember" | "setTenantMemberRoles" => {
            let method = match name {
                "addTenantMember" => Method::PUT,
                _ => Method::PATCH,
            };
            let body = json!({ "roles": ["admin"] });
            (method, format!("{tenant}/members/{id}"), Some(body))
        }
        "removeTenantMember" => (Method::DELETE, format!("{tenant}/members/{id}"), None),
        "tenantInvitations" => (Method::GET, tenant + "/invitations?state=pending", None),
        "myTenantInvitations" => (Method::GET, "/invitations".to_string(), None),
        "createTenantInvitation" => {
            let body = json!({ "invitee_user_id": id, "roles": ["admin"] });
            (Method::POST, tenant + "/invitations", Some(body))
        }
        "revokeTenantInvitation" => (Method::DELETE, format!("{tenant}/invitations/{id}"), None),
        "acceptTenantInvitation" => (Method::POST, tenant + "/invitations/accept", None),
        "rejectTenantInvitation" => (Method::POST, tenant + "/invitations/reject", None),
        "acceptTenantInvitationToken" => {
            let body = json!({ "token": "atomi_secret" });
            (Method::POST, "/invitations/accept".to_string(), Some(body))
        }
        "entities" => (Method::GET, "/entities?kind=device".to_string(), None),
        "entity" => (Method::GET, entity, None),
        "createEntity" => {
            let body = json!({ "kind": "device", "name": "Pump", "external_id": "SN-1" });
            (Method::POST, "/entities".to_string(), Some(body))
        }
        "updateEntity" => {
            let body = json!({ "name": "Pump", "external_id": null });
            (Method::PATCH, entity, Some(body))
        }
        "deleteEntity" => (Method::DELETE, entity, None),
        "restoreEntity" => (Method::POST, entity + "/restore", None),
        "purgeEntity" => (Method::POST, entity + "/purge", None),
        "enableEntity" => (Method::POST, entity + "/enable", None),
        "disableEntity" => (Method::POST, entity + "/disable", None),
        "ownedEntities" => (Method::GET, entity + "/owned", None),
        "addOwnership" => (Method::PUT, format!("{entity}/owned/{id}"), Some(json!({}))),
        "removeOwnership" => (Method::DELETE, format!("{entity}/owned/{id}"), None),
        "credentials" => (Method::GET, entity + "/credentials", None),
        "accessTokens" => (
            Method::GET,
            "/access-tokens?status=active&limit=5".into(),
            None,
        ),
        "changeOwnPassword" => {
            let body = json!({ "current_password": "old-one", "new_password": "new-one" });
            (Method::POST, "/auth/password/change".into(), Some(body))
        }
        "createPassword" => {
            let body = json!({ "password": "new-one" });
            (Method::PUT, entity + "/password", Some(body))
        }
        "createAccessToken" => {
            let scopes = json!([{ "model": "device", "action": "read" }]);
            let body = json!({ "name": "ci", "scopes": scopes, "subject_id": id });
            (Method::POST, "/access-tokens".into(), Some(body))
        }
        "replaceAccessTokenScopes" => {
            let body =
                json!({ "scopes": [{ "model": "device", "action": "read", "tenant_id": id }] });
            (
                Method::PUT,
                format!("/access-tokens/{id}/scopes"),
                Some(body),
            )
        }
        "revokeAccessToken" => (Method::DELETE, format!("/access-tokens/{id}"), None),
        "createSharedKey" => {
            let body = json!({ "description": "pump", "key": "the-key" });
            (Method::POST, entity + "/shared-keys", Some(body))
        }
        "revealSharedKey" => (
            Method::POST,
            format!("{entity}/shared-keys/{id}/reveal"),
            None,
        ),
        "revokeCredential" => (Method::DELETE, format!("{entity}/credentials/{id}"), None),
        "certificates" => (
            Method::GET,
            "/certificates?status=active&limit=5".into(),
            None,
        ),
        "certificate" => (Method::GET, format!("/certificates/{id}"), None),
        "issueGeneratedCertificateV2" => {
            let body = json!({ "ttl_secs": 60 });
            (Method::POST, entity + "/certificates/generated", Some(body))
        }
        "issueCertificateFromCsrV2" => {
            let body = json!({ "csr_pem": "csr", "idempotency_key": "k" });
            (Method::POST, entity + "/certificates", Some(body))
        }
        "renewCertificateFromCsrV2" => {
            let body = json!({ "csr_pem": "csr", "idempotency_key": "k" });
            (
                Method::POST,
                format!("/certificates/{id}/renew"),
                Some(body),
            )
        }
        "renewGeneratedCertificateV2" => {
            let body = json!({ "idempotency_key": "k", "revoke_old": true });
            (
                Method::POST,
                format!("/certificates/{id}/renew/generated"),
                Some(body),
            )
        }
        "revokeCertificateV2" => {
            let body = json!({ "credential_id": id, "reason": "superseded" });
            (Method::POST, "/certificates/revoke".into(), Some(body))
        }
        "revokeEntityCertificates" => (
            Method::POST,
            entity + "/certificates/revoke",
            Some(json!({})),
        ),
        "bulkRevokeCertificates" => {
            let body = json!({ "tenant_id": id, "limit": 10 });
            (Method::POST, "/certificates/bulk-revoke".into(), Some(body))
        }
        "pkiAuthority" => (Method::GET, format!("/authorities/{id}"), None),
        "pkiAuthorities" => (Method::GET, format!("/authorities?tenant_id={id}"), None),
        "beginTenantAuthorityProvisioning" => (Method::POST, tenant + "/authority", None),
        "provisionTenantAuthorityAutomatically" => {
            (Method::POST, tenant + "/authority/automatic", None)
        }
        "beginAuthorityRetirement" => (Method::POST, format!("/authorities/{id}/retire"), None),
        "completeAuthorityRetirement" => (
            Method::POST,
            format!("/authorities/{id}/retire/complete"),
            None,
        ),
        "apiEndpoints" => (
            Method::GET,
            "/api-endpoints?status=active&limit=5".into(),
            None,
        ),
        "apiEndpoint" => (Method::GET, format!("/api-endpoints/{id}"), None),
        "apiEndpointExecutions" => (
            Method::GET,
            format!("/api-endpoints/{id}/executions?limit=5"),
            None,
        ),
        "createApiEndpoint" => {
            let body = json!({
                "key": "k",
                "name": "Acme",
                "method": "GET",
                "path": "/api/custom/acme",
                "operation_kind": "query",
                "graphql": "{ health }",
                "variables_mapping": { "a": "b" },
            });
            (Method::POST, "/api-endpoints".into(), Some(body))
        }
        "updateApiEndpoint" => {
            let body = json!({ "name": "Acme", "service_entity_id": id });
            (Method::PATCH, format!("/api-endpoints/{id}"), Some(body))
        }
        "enableApiEndpoint" => (Method::POST, format!("/api-endpoints/{id}/enable"), None),
        "disableApiEndpoint" => (Method::POST, format!("/api-endpoints/{id}/disable"), None),
        "authorizedObjectIds" => {
            let body = json!({ "subject_id": id, "model": "Device", "action": "read", "limit": 5 });
            (Method::POST, "/authz/authorized-ids".into(), Some(body))
        }
        "authzCheck" | "authzExplain" => {
            let body = json!({ "subject_id": id, "model": "Device", "id": id, "action": "read" });
            let path = match name {
                "authzCheck" => "/authz/check",
                _ => "/authz/explain",
            };
            (Method::POST, path.into(), Some(body))
        }
        "authzBulkCheck" => {
            let body = json!([{ "subject_id": id, "model": "Device", "id": id, "action": "read" }]);
            (Method::POST, "/authz/check/bulk".into(), Some(body))
        }
        "auditLogs" => (Method::GET, "/audit-logs?event=acme&limit=5".into(), None),
        "entityAuditLogs" => (Method::GET, entity + "/audit-logs", None),
        "expiringCredentials" => (Method::GET, "/credentials/expiring?days=7".into(), None),
        "platformRoles" => (
            Method::GET,
            format!("/platform-roles?principal_id={id}"),
            None,
        ),
        "grantPlatformRole" => (Method::PUT, format!("/platform-roles/{id}/auditor"), None),
        "revokePlatformRole" => (
            Method::DELETE,
            format!("/platform-roles/{id}/auditor"),
            None,
        ),
        "systemStatus" => (Method::GET, "/system/status".into(), None),
        "signingKeys" => (Method::GET, "/signing-keys".into(), None),
        "rotateSigningKeys" => (Method::POST, "/signing-keys/rotate".into(), None),
        "health" => (Method::GET, "/system/health".into(), None),
        "session" => (Method::GET, format!("/auth/sessions/{id}"), None),
        "login" => {
            let body = json!({ "identifier": "ada", "secret": "s" });
            (Method::POST, "/auth/login".into(), Some(body))
        }
        "signup" => {
            let body = json!({ "name": "Ada", "email": "ada@example.test", "password": "p" });
            (Method::POST, "/auth/signup".into(), Some(body))
        }
        "logout" => (Method::POST, "/auth/logout".into(), None),
        "refreshToken" => {
            let body = json!({ "refresh_token": "atom_rt_secret" });
            (Method::POST, "/auth/refresh".into(), Some(body))
        }
        "refreshSession" => (Method::POST, "/auth/session/refresh".into(), None),
        other => panic!("no REST request for {other}"),
    };
    (method, path, body)
}

/// Every operation the APIs share asks its callout, once, with the same
/// arguments whichever API it is asked over, before it does anything.
/// Who guards an operation guards it in a group of writes too.
#[tokio::test]
#[ignore]
async fn a_write_in_a_group_asks_the_callout_of_its_operation() {
    use serde_json::json;
    let (url, mock, _stop) = spawn_http_mock(Behaviour::Deny("no".into())).await;
    let cfg = CalloutsConfig::build(build_service(
        vec![http_endpoint("policy", &url, OnError::Deny, 2000)],
        vec![op("appDelete", &["policy"], &["args"])],
    ))
    .unwrap();
    let (w, _, token) = world(cfg).await;
    let id = uuid::Uuid::nil();
    let writes = json!([
        {"op":"create","model":"Tenant","values":{}},
        {"op":"delete","model":"Tenant","id":{"created":0}}
    ]);
    let body = json!({"tenant_id":id,"writes":writes});
    let (status, answer) = w.send(Method::POST, "/app/write", &token, Some(body)).await;
    assert_eq!(status, 403, "{answer}");
    let sent = mock.recorded.lock().unwrap();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["operation"], "appDelete");
    let input = json!({"tenant_id":id,"model":"Tenant","id":{"created":0}});
    assert_eq!(sent[0]["args"], json!({"input":input}));
}

#[tokio::test]
#[ignore]
async fn shared_operations_ask_their_callout_once() {
    let (url, mock, shutdown) = spawn_http_mock(Behaviour::Deny("no".into())).await;
    let id = uuid::Uuid::new_v4();
    let operations = [
        (
            "tenants",
            r#"{ tenants(q: "acme", deleted: live) { total } }"#.to_string(),
            serde_json::json!({ "q": "acme", "deleted": "live", "order": "created_at", "dir": "desc", "limit": 20, "offset": 0 }),
        ),
        (
            "tenant",
            format!(r#"{{ tenant(id: "{id}") {{ id }} }}"#),
            serde_json::json!({ "id": id }),
        ),
        (
            "myTenantRoles",
            format!(r#"{{ myTenantRoles(tenantId: "{id}") }}"#),
            serde_json::json!({ "tenantId": id }),
        ),
        (
            "createTenant",
            r#"mutation { createTenant(input: { name: "Acme", tags: ["a"] }) { id } }"#.to_string(),
            serde_json::json!({ "input": { "id": null, "name": "Acme", "alias": null, "tags": ["a"], "attributes": null } }),
        ),
        (
            "updateTenant",
            format!(
                r#"mutation {{ updateTenant(id: "{id}", input: {{ name: "Acme", alias: null }}) {{ id }} }}"#
            ),
            serde_json::json!({ "id": id, "input": { "name": "Acme", "alias": null } }),
        ),
    ];
    let by_id = [
        ("deleteTenant", ""),
        ("restoreTenant", "{ id }"),
        ("purgeTenant", ""),
        ("enableTenant", "{ id }"),
        ("disableTenant", "{ id }"),
        ("freezeTenant", "{ id }"),
    ]
    .map(|(name, fields)| {
        let query = format!(r#"mutation {{ {name}(id: "{id}") {fields} }}"#);
        (name, query, serde_json::json!({ "id": id }))
    });
    let with_roles = serde_json::json!({ "tenantId": id, "entityId": id, "roles": ["admin"] });
    let on_members = [
        (
            "memberships",
            format!(r#"{{ memberships(tenantId: "{id}") {{ total }} }}"#),
            serde_json::json!({ "tenantId": id, "entityId": null, "limit": 20, "offset": 0 }),
        ),
        (
            "tenantMembers",
            format!(r#"{{ tenantMembers(tenantId: "{id}", q: "ada") {{ total }} }}"#),
            serde_json::json!({ "tenantId": id, "q": "ada", "id": null, "status": null, "limit": 20, "offset": 0 }),
        ),
        (
            "tenantAssignableEntities",
            format!(r#"{{ tenantAssignableEntities(tenantId: "{id}", q: "ada") {{ total }} }}"#),
            serde_json::json!({ "tenantId": id, "q": "ada", "limit": 20, "offset": 0 }),
        ),
        (
            "addTenantMember",
            format!(
                r#"mutation {{ addTenantMember(tenantId: "{id}", entityId: "{id}", roles: ["admin"]) }}"#
            ),
            with_roles.clone(),
        ),
        (
            "setTenantMemberRoles",
            format!(
                r#"mutation {{ setTenantMemberRoles(tenantId: "{id}", entityId: "{id}", roles: ["admin"]) }}"#
            ),
            with_roles,
        ),
        (
            "removeTenantMember",
            format!(r#"mutation {{ removeTenantMember(tenantId: "{id}", entityId: "{id}") }}"#),
            serde_json::json!({ "tenantId": id, "entityId": id }),
        ),
    ];
    let on_invitations = [
        (
            "tenantInvitations",
            format!(r#"{{ tenantInvitations(tenantId: "{id}", state: pending) {{ total }} }}"#),
            serde_json::json!({ "tenantId": id, "state": "pending", "limit": 20, "offset": 0 }),
        ),
        (
            "myTenantInvitations",
            "{ myTenantInvitations { total } }".to_string(),
            serde_json::json!({ "state": null, "limit": 20, "offset": 0 }),
        ),
        (
            "createTenantInvitation",
            format!(
                r#"mutation {{ createTenantInvitation(tenantId: "{id}", input: {{ inviteeUserId: "{id}", roles: ["admin"] }}) {{ id }} }}"#
            ),
            serde_json::json!({ "tenantId": id, "input": { "inviteeUserId": id, "inviteeEmail": null, "roles": ["admin"] } }),
        ),
        (
            "revokeTenantInvitation",
            format!(
                r#"mutation {{ revokeTenantInvitation(tenantId: "{id}", invitationId: "{id}") }}"#
            ),
            serde_json::json!({ "tenantId": id, "invitationId": id }),
        ),
        (
            "acceptTenantInvitation",
            format!(r#"mutation {{ acceptTenantInvitation(tenantId: "{id}") }}"#),
            serde_json::json!({ "tenantId": id }),
        ),
        (
            "rejectTenantInvitation",
            format!(r#"mutation {{ rejectTenantInvitation(tenantId: "{id}") }}"#),
            serde_json::json!({ "tenantId": id }),
        ),
        // Whoever holds the token can join, so the policy is not sent it.
        (
            "acceptTenantInvitationToken",
            r#"mutation { acceptTenantInvitationToken(input: { token: "atomi_secret" }) }"#
                .to_string(),
            serde_json::json!({}),
        ),
    ];
    let entity_by_id = [
        ("entity", "query", "{ id }"),
        ("deleteEntity", "mutation", ""),
        ("restoreEntity", "mutation", ""),
        ("purgeEntity", "mutation", ""),
        ("enableEntity", "mutation", "{ id }"),
        ("disableEntity", "mutation", "{ id }"),
    ]
    .map(|(name, kind, fields)| {
        let query = format!(r#"{kind} {{ {name}(id: "{id}") {fields} }}"#);
        (name, query, serde_json::json!({ "id": id }))
    });
    let on_entities = [
        (
            "entities",
            "{ entities(kind: device) { total } }".to_string(),
            serde_json::json!({ "kind": "device", "deleted": "live", "order": "created_at", "dir": "desc", "limit": 20, "offset": 0 }),
        ),
        (
            "createEntity",
            r#"mutation { createEntity(input: { kind: device, name: "Pump", externalId: "SN-1" }) { id } }"#
                .to_string(),
            serde_json::json!({ "input": { "id": null, "kind": "device", "name": "Pump", "alias": null, "externalId": "SN-1", "tenantId": null, "attributes": null } }),
        ),
        (
            "updateEntity",
            format!(
                r#"mutation {{ updateEntity(id: "{id}", input: {{ name: "Pump", externalId: null }}) {{ id }} }}"#
            ),
            serde_json::json!({ "id": id, "input": { "name": "Pump", "externalId": null } }),
        ),
        (
            "ownedEntities",
            format!(r#"{{ ownedEntities(ownerId: "{id}") {{ id }} }}"#),
            serde_json::json!({ "ownerId": id }),
        ),
        (
            "addOwnership",
            format!(
                r#"mutation {{ addOwnership(ownerId: "{id}", ownedId: "{id}") {{ relation }} }}"#
            ),
            serde_json::json!({ "ownerId": id, "ownedId": id, "relation": "owner" }),
        ),
        (
            "removeOwnership",
            format!(r#"mutation {{ removeOwnership(ownerId: "{id}", ownedId: "{id}") }}"#),
            serde_json::json!({ "ownerId": id, "ownedId": id }),
        ),
    ];
    // A password or a key is never sent, whichever API it came over.
    let both = serde_json::json!({ "entityId": id, "credentialId": id });
    let on_credentials = [
        (
            "credentials",
            format!(r#"{{ credentials(entityId: "{id}") {{ total }} }}"#),
            serde_json::json!({ "entityId": id }),
        ),
        (
            "accessTokens",
            r#"{ accessTokens(status: "active", limit: 5) { total } }"#.to_string(),
            serde_json::json!({ "status": "active", "limit": 5 }),
        ),
        (
            "changeOwnPassword",
            r#"mutation { changeOwnPassword(currentPassword: "old-one", newPassword: "new-one") }"#
                .to_string(),
            serde_json::json!({}),
        ),
        (
            "createPassword",
            format!(r#"mutation {{ createPassword(entityId: "{id}", password: "new-one") }}"#),
            serde_json::json!({ "entityId": id }),
        ),
        (
            "createAccessToken",
            format!(
                r#"mutation {{ createAccessToken(input: {{ name: "ci", scopes: [{{ model: "device", action: "read" }}], subjectId: "{id}" }}) {{ token }} }}"#
            ),
            serde_json::json!({ "input": { "name": "ci", "scopes": [{ "model": "device", "action": "read" }], "subjectId": id, "scoped": true } }),
        ),
        (
            "replaceAccessTokenScopes",
            format!(
                r#"mutation {{ replaceAccessTokenScopes(credentialId: "{id}", scopes: [{{ model: "device", action: "read", tenantId: "{id}" }}]) }}"#
            ),
            serde_json::json!({ "credentialId": id, "scopes": [{ "model": "device", "action": "read", "tenantId": id }] }),
        ),
        (
            "revokeAccessToken",
            format!(r#"mutation {{ revokeAccessToken(credentialId: "{id}") }}"#),
            serde_json::json!({ "credentialId": id }),
        ),
        (
            "createSharedKey",
            format!(
                r#"mutation {{ createSharedKey(entityId: "{id}", input: {{ description: "pump", key: "the-key" }}) {{ key }} }}"#
            ),
            serde_json::json!({ "entityId": id, "input": { "description": "pump" } }),
        ),
        (
            "revealSharedKey",
            format!(
                r#"mutation {{ revealSharedKey(entityId: "{id}", credentialId: "{id}") {{ key }} }}"#
            ),
            both.clone(),
        ),
        (
            "revokeCredential",
            format!(r#"mutation {{ revokeCredential(entityId: "{id}", credentialId: "{id}") }}"#),
            both,
        ),
    ];
    let on_id = |name: &str| serde_json::json!({ name: id });
    let on_certificates = [
        (
            "certificates",
            r#"{ certificates(status: "active", limit: 5) { total } }"#.to_string(),
            serde_json::json!({ "status": "active", "limit": 5 }),
        ),
        (
            "certificate",
            format!(r#"{{ certificate(credentialId: "{id}") {{ serialNumber }} }}"#),
            on_id("credentialId"),
        ),
        (
            "issueGeneratedCertificateV2",
            format!(
                r#"mutation {{ issueGeneratedCertificateV2(input: {{ entityId: "{id}", ttlSecs: 60 }}) {{ idempotentReplay }} }}"#
            ),
            serde_json::json!({ "input": { "entityId": id, "ttlSecs": 60 } }),
        ),
        (
            "issueCertificateFromCsrV2",
            format!(
                r#"mutation {{ issueCertificateFromCsrV2(input: {{ entityId: "{id}", csrPem: "csr", idempotencyKey: "k" }}) {{ idempotentReplay }} }}"#
            ),
            serde_json::json!({ "input": { "entityId": id, "csrPem": "csr", "idempotencyKey": "k" } }),
        ),
        (
            "renewCertificateFromCsrV2",
            format!(
                r#"mutation {{ renewCertificateFromCsrV2(input: {{ credentialId: "{id}", csrPem: "csr", idempotencyKey: "k" }}) {{ idempotentReplay }} }}"#
            ),
            serde_json::json!({ "input": { "credentialId": id, "csrPem": "csr", "revokeOld": false, "idempotencyKey": "k" } }),
        ),
        (
            "renewGeneratedCertificateV2",
            format!(
                r#"mutation {{ renewGeneratedCertificateV2(input: {{ credentialId: "{id}", revokeOld: true, idempotencyKey: "k" }}) {{ idempotentReplay }} }}"#
            ),
            serde_json::json!({ "input": { "credentialId": id, "revokeOld": true, "idempotencyKey": "k" } }),
        ),
        (
            "revokeCertificateV2",
            format!(
                r#"mutation {{ revokeCertificateV2(input: {{ credentialId: "{id}", reason: "superseded" }}) {{ reason }} }}"#
            ),
            serde_json::json!({ "input": { "credentialId": id, "reason": "superseded" } }),
        ),
        (
            "revokeEntityCertificates",
            format!(r#"mutation {{ revokeEntityCertificates(entityId: "{id}") }}"#),
            on_id("entityId"),
        ),
        (
            "bulkRevokeCertificates",
            format!(
                r#"mutation {{ bulkRevokeCertificates(input: {{ tenantId: "{id}", limit: 10 }}) {{ complete }} }}"#
            ),
            serde_json::json!({ "input": { "tenantId": id, "limit": 10 } }),
        ),
        (
            "pkiAuthority",
            format!(r#"{{ pkiAuthority(id: "{id}") {{ id }} }}"#),
            on_id("id"),
        ),
        (
            "pkiAuthorities",
            format!(r#"{{ pkiAuthorities(tenantId: "{id}") {{ id }} }}"#),
            on_id("tenantId"),
        ),
        (
            "beginTenantAuthorityProvisioning",
            format!(
                r#"mutation {{ beginTenantAuthorityProvisioning(tenantId: "{id}") {{ id }} }}"#
            ),
            on_id("tenantId"),
        ),
        (
            "provisionTenantAuthorityAutomatically",
            format!(
                r#"mutation {{ provisionTenantAuthorityAutomatically(tenantId: "{id}") {{ succeeded }} }}"#
            ),
            on_id("tenantId"),
        ),
        (
            "beginAuthorityRetirement",
            format!(r#"mutation {{ beginAuthorityRetirement(authorityId: "{id}") {{ id }} }}"#),
            on_id("authorityId"),
        ),
        (
            "completeAuthorityRetirement",
            format!(r#"mutation {{ completeAuthorityRetirement(authorityId: "{id}") {{ id }} }}"#),
            on_id("authorityId"),
        ),
    ];
    let on_endpoints = [
        (
            "apiEndpoints",
            r#"{ apiEndpoints(status: "active", limit: 5) { total } }"#.to_string(),
            serde_json::json!({ "status": "active", "limit": 5 }),
        ),
        (
            "apiEndpoint",
            format!(r#"{{ apiEndpoint(id: "{id}") {{ key }} }}"#),
            on_id("id"),
        ),
        (
            "apiEndpointExecutions",
            format!(r#"{{ apiEndpointExecutions(endpointId: "{id}", limit: 5) {{ total }} }}"#),
            serde_json::json!({ "endpointId": id, "limit": 5 }),
        ),
        (
            "createApiEndpoint",
            r#"mutation { createApiEndpoint(input: { key: "k", name: "Acme", method: "GET", path: "/api/custom/acme", operationKind: "query", graphql: "{ health }", variablesMapping: { a: "b" } }) { id } }"#.to_string(),
            // A field named `key` never leaves: it may be a secret.
            serde_json::json!({ "input": {
                "name": "Acme",
                "method": "GET",
                "path": "/api/custom/acme",
                "operationKind": "query",
                "graphql": "{ health }",
                "variablesMapping": { "a": "b" },
            } }),
        ),
        (
            "updateApiEndpoint",
            format!(
                r#"mutation {{ updateApiEndpoint(id: "{id}", input: {{ name: "Acme", serviceEntityId: "{id}" }}) {{ id }} }}"#
            ),
            serde_json::json!({ "id": id, "input": { "name": "Acme", "serviceEntityId": id } }),
        ),
        (
            "enableApiEndpoint",
            format!(r#"mutation {{ enableApiEndpoint(id: "{id}") {{ id }} }}"#),
            on_id("id"),
        ),
        (
            "disableApiEndpoint",
            format!(r#"mutation {{ disableApiEndpoint(id: "{id}") {{ id }} }}"#),
            on_id("id"),
        ),
    ];
    let check =
        serde_json::json!({ "subjectId": id, "model": "Device", "id": id, "action": "read" });
    let check_gql =
        format!(r#"{{ subjectId: "{id}", model: "Device", id: "{id}", action: "read" }}"#);
    let on_platform = [
        (
            "authorizedObjectIds",
            format!(
                r#"{{ authorizedObjectIds(input: {{ subjectId: "{id}", model: "Device", action: "read", limit: 5 }}) {{ ids }} }}"#
            ),
            serde_json::json!({ "input": { "subjectId": id, "model": "Device", "action": "read", "limit": 5 } }),
        ),
        (
            "authzCheck",
            format!("mutation {{ authzCheck(input: {check_gql}) {{ allowed }} }}"),
            serde_json::json!({ "input": check }),
        ),
        (
            "authzExplain",
            format!("mutation {{ authzExplain(input: {check_gql}) {{ allowed }} }}"),
            serde_json::json!({ "input": check }),
        ),
        (
            "authzBulkCheck",
            format!("mutation {{ authzBulkCheck(input: [{check_gql}]) {{ allowed }} }}"),
            serde_json::json!({ "input": [check] }),
        ),
        (
            "auditLogs",
            r#"{ auditLogs(event: "acme", limit: 5) { total } }"#.to_string(),
            serde_json::json!({ "event": "acme", "limit": 5 }),
        ),
        (
            "entityAuditLogs",
            format!(r#"{{ entityAuditLogs(entityId: "{id}") {{ total }} }}"#),
            on_id("entityId"),
        ),
        (
            "expiringCredentials",
            "{ expiringCredentials(days: 7) { id } }".to_string(),
            serde_json::json!({ "days": 7 }),
        ),
        (
            "platformRoles",
            format!(r#"{{ platformRoles(principalId: "{id}") {{ role }} }}"#),
            on_id("principalId"),
        ),
        (
            "grantPlatformRole",
            format!(r#"mutation {{ grantPlatformRole(principalId: "{id}", role: "auditor") }}"#),
            serde_json::json!({ "principalId": id, "role": "auditor" }),
        ),
        (
            "revokePlatformRole",
            format!(r#"mutation {{ revokePlatformRole(principalId: "{id}", role: "auditor") }}"#),
            serde_json::json!({ "principalId": id, "role": "auditor" }),
        ),
        (
            "systemStatus",
            "{ systemStatus { version } }".to_string(),
            serde_json::json!({}),
        ),
        (
            "signingKeys",
            "{ signingKeys { kid } }".to_string(),
            serde_json::json!({}),
        ),
        (
            "rotateSigningKeys",
            "mutation { rotateSigningKeys }".to_string(),
            serde_json::json!({}),
        ),
    ];
    let on_sign_in = [
        ("health", "{ health }".to_string(), serde_json::json!({})),
        (
            "session",
            format!(r#"{{ session(id: "{id}") {{ id }} }}"#),
            on_id("id"),
        ),
        (
            "login",
            r#"mutation { login(input: { identifier: "ada", secret: "s" }) { accessToken } }"#.to_string(),
            serde_json::json!({ "input": { "identifier": "ada", "kind": "password" } }),
        ),
        (
            "signup",
            r#"mutation { signup(input: { name: "Ada", email: "ada@example.test", password: "p" }) { entityId } }"#.to_string(),
            serde_json::json!({ "input": { "name": "Ada", "email": "ada@example.test" } }),
        ),
        ("logout", "mutation { logout }".to_string(), serde_json::json!({})),
        (
            "refreshToken",
            r#"mutation { refreshToken(input: { refreshToken: "atom_rt_secret" }) { accessToken } }"#.to_string(),
            // The refresh token is a secret: never sent.
            serde_json::json!({ "input": {} }),
        ),
        (
            "refreshSession",
            "mutation { refreshSession { accessToken } }".to_string(),
            serde_json::json!({}),
        ),
    ];
    // App payloads are JSON. Each tool sends the same fields as REST,
    // including model-specific keys and the caller's chosen tenant.
    use serde_json::json;
    let record = json!({"type":"Project","id":id});
    let app_cases = [
        (
            "appModels",
            "app_models",
            Method::GET,
            "/app/models".into(),
            json!({}),
        ),
        (
            "appList",
            "app_list",
            Method::POST,
            "/app/list".into(),
            json!({"tenant_id":id,"model":"Project","total":true,"filters":[],"search":null,"joins":[],"sort":null,"after":null,"limit":10}),
        ),
        (
            "appGet",
            "app_get",
            Method::POST,
            "/app/get".into(),
            json!({"tenant_id":id,"model":"Project","id":id,"joins":["owner"]}),
        ),
        (
            "appSummary",
            "app_summary",
            Method::POST,
            "/app/summary".into(),
            json!({"tenant_id":id,"model":"Project","filters":[],"search":null,"by":["owner"],"sum":[],"avg":[],"min":[],"max":[],"sort":null,"limit":10}),
        ),
        (
            "appCheck",
            "app_check",
            Method::POST,
            "/app/check".into(),
            json!({"tenant_id":id,"model":"Project","id":id,"action":"read","context":{}}),
        ),
        (
            "appExplain",
            "app_explain",
            Method::POST,
            "/app/explain".into(),
            json!({"tenant_id":id,"model":"Project","id":id,"action":"read","context":{}}),
        ),
        (
            "appAccess",
            "app_access",
            Method::POST,
            "/app/access".into(),
            json!({"tenant_id":id,"model":"Project","id":id}),
        ),
        (
            "appCreate",
            "app_create",
            Method::POST,
            "/app/create".into(),
            json!({"tenant_id":id,"model":"Project","values":{"my_field":"a"}}),
        ),
        (
            "appUpdate",
            "app_update",
            Method::POST,
            "/app/update".into(),
            json!({"tenant_id":id,"model":"Project","id":id,"values":{"my_field":null}}),
        ),
        (
            "appDelete",
            "app_delete",
            Method::POST,
            "/app/delete".into(),
            json!({"tenant_id":id,"model":"Project","id":id}),
        ),
        (
            "appMembers",
            "app_members",
            Method::POST,
            "/app/members".into(),
            json!({"tenant_id":id,"model":"Project","id":id,"field":"staff","member":id,"remove":false}),
        ),
        (
            "appWrite",
            "app_write",
            Method::POST,
            "/app/write".into(),
            json!({"tenant_id":id,"writes":[{"op":"create","model":"Project","values":{"my_field":"a"}}]}),
        ),
        (
            "appExecute",
            "app_execute",
            Method::POST,
            "/app/execute".into(),
            json!({"operation":"Project.close","tenant_id":id,"id":id,"input":{"my_field":"a"}}),
        ),
        (
            "appListMembers",
            "app_list_members",
            Method::GET,
            format!("/app/members?tenant_id={id}&model=Project&id={id}&field=staff&limit=5"),
            json!({"tenant_id":id,"model":"Project","id":id,"field":"staff","limit":5,"after":null}),
        ),
        (
            "appCreateGrant",
            "app_create_grant",
            Method::POST,
            "/app/grants".into(),
            json!({"tenant_id":id,"template":"edit","role_id":null,"group":null,"expires_at":null,"principal":{"type":"human","id":id},"resource":record}),
        ),
        (
            "appListGrants",
            "app_list_grants",
            Method::GET,
            format!("/app/grants?tenant_id={id}&resource_type=Project&resource_id={id}"),
            json!({"tenant_id":id,"resource_type":"Project","resource_id":id}),
        ),
        (
            "appDeleteGrant",
            "app_delete_grant",
            Method::DELETE,
            format!("/app/grants/{id}?tenant_id={id}"),
            json!({"tenant_id":id,"id":id}),
        ),
        (
            "appHolders",
            "app_holders",
            Method::GET,
            format!("/app/holders?tenant_id={id}&model=Project&id={id}&action=read&limit=5"),
            json!({"tenant_id":id,"model":"Project","id":id,"action":"read","limit":5,"after":null}),
        ),
        (
            "appCreateRole",
            "app_create_role",
            Method::POST,
            "/app/roles".into(),
            json!({"tenant_id":id,"name":"staff","templates":["edit"]}),
        ),
        (
            "appDeleteRole",
            "app_delete_role",
            Method::DELETE,
            format!("/app/roles/{id}?tenant_id={id}"),
            json!({"tenant_id":id,"id":id}),
        ),
    ];
    let operations: Vec<_> = (operations.into_iter().chain(by_id))
        .chain(on_members)
        .chain(on_invitations)
        .chain(entity_by_id)
        .chain(on_entities)
        .chain(on_credentials)
        .chain(on_certificates)
        .chain(on_endpoints)
        .chain(on_platform)
        .chain(on_sign_in)
        .collect();
    let asked = operations
        .iter()
        .map(|(name, ..)| name)
        .chain(app_cases.iter().map(|(name, ..)| name))
        .map(|name| op(name, &["policy"], &["args"]));
    let cfg = CalloutsConfig::build(build_service(
        vec![http_endpoint("policy", &url, OnError::Deny, 2000)],
        asked.collect(),
    ))
    .unwrap();
    let (w, ada, token) = world(cfg).await;
    crate::common::make_platform_admin(w.state.pool(), ada).await;

    let tested: BTreeSet<_> = operations
        .iter()
        .map(|(name, ..)| *name)
        .chain(app_cases.iter().map(|(name, ..)| *name))
        .collect();
    assert_eq!(tested, BTreeSet::from(atom::operation::SHARED));
    for (name, query, args) in operations {
        let body = Some(serde_json::json!({ "query": query }));
        let (_, answer) = w.send(Method::POST, "/graphql", &token, body).await;
        let error = &answer["errors"][0];
        assert_eq!(
            error["message"], "callout denied (policy): no",
            "{name}: {answer}"
        );
        assert_eq!(error["extensions"]["code"], "FORBIDDEN", "{name}: {answer}");
        let sent = std::mem::take(&mut *mock.recorded.lock().unwrap());
        assert_eq!(sent.len(), 1, "{name}: {sent:?}");
        assert_eq!(sent[0]["operation"], name);
        assert_eq!(sent[0]["args"], args, "{name}");

        let (method, path, body) = rest(name, id);
        let (status, answer) = w.send(method, &path, &token, body).await;
        assert_eq!(status, 403, "{name}: {answer}");
        let refused =
            serde_json::json!({ "error": "callout denied (policy): no", "code": "FORBIDDEN" });
        assert_eq!(answer, refused, "{name}");
        let sent = std::mem::take(&mut *mock.recorded.lock().unwrap());
        assert_eq!(sent.len(), 1, "{name}: {sent:?}");
        assert_eq!(sent[0]["operation"], name);
        assert_eq!(sent[0]["args"], args, "{name}");
    }
    for (name, tool, method, path, expected) in app_cases {
        let mut input = expected.clone();
        input.as_object_mut().unwrap().retain(|_, v| !v.is_null());
        let args = if name == "appModels" {
            json!({})
        } else {
            json!({"input":expected})
        };
        let once = || {
            let sent = std::mem::take(&mut *mock.recorded.lock().unwrap());
            assert_eq!(sent.len(), 1, "{name}: {sent:?}");
            assert_eq!(sent[0]["operation"], name);
            assert_eq!(sent[0]["args"], args, "{name}");
        };
        let body = (method == Method::POST).then(|| input.clone());
        let (status, _) = w.send(method, &path, &token, body).await;
        assert_eq!(status, 403, "{name}");
        once();
        let rpc = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":tool,"arguments":input}});
        let (_, reply) = w.send(Method::POST, "/mcp", &token, Some(rpc)).await;
        assert_eq!(reply["result"]["isError"], true, "{name}: {reply}");
        once();
    }
    // The app's own GraphQL makes the same calls.
    for (query, name) in [
        ("{ tenants { total } }", "appList"),
        ("query($id: ID!) { tenant(id: $id) { id } }", "appGet"),
        (
            "mutation($id: ID!) { updateTenant(id: $id, set: {}) { id } }",
            "appUpdate",
        ),
    ] {
        let body = json!({ "query": query, "variables": { "id": id } });
        let sent = w.send(Method::POST, "/app/graphql", &token, Some(body));
        let (_, reply) = sent.await;
        let error = &reply["errors"][0];
        assert_eq!(error["extensions"]["code"], "FORBIDDEN", "{name}: {reply}");
        let sent = std::mem::take(&mut *mock.recorded.lock().unwrap());
        assert_eq!(sent.len(), 1, "{name}: {sent:?}");
        assert_eq!(sent[0]["operation"], name);
        assert_eq!(sent[0]["args"]["input"]["model"], "Tenant");
    }
    // Probes ask nothing: a refused `health` leaves liveness alone.
    let (status, _) = w.send(Method::GET, "/health/live", "", None).await;
    assert_eq!(status, 200);
    assert!(mock.recorded.lock().unwrap().is_empty());
    let _ = shutdown.send(());
}
