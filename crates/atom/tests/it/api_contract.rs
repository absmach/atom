use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use atom::{
    certs::enrollment::service::EnrollmentResponse,
    config::Config,
    health::{
        AuditRetentionStatus, ComponentCheck, ComponentStatus, DbPoolStatus, SigningKeyStatus,
        SystemStatus,
    },
    keys::{ActiveKeys, LoadedKey},
    models::session::{LoginResponse, OAuthLoginResponse, OAuthVerificationResponse},
    rate_limit::{RateLimitCategory, RateLimitPolicyStatus, RateLimitStatus},
    state::AppState,
};
use axum::{
    body::{to_bytes, Body},
    http::{header, HeaderValue, Method, Request, StatusCode},
};
use chrono::{TimeZone, Utc};
use jsonschema::JSONSchema;
use serde::Serialize;
use serde_json::json;
use serde_yaml::Value;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use tower::ServiceExt;
use uuid::Uuid;

// These are the methods Atom explicitly mounts as application handlers. Axum
// synthesizes HEAD for GET routes, while tower-http answers CORS preflight
// OPTIONS requests. Those protocol/middleware behaviours are tested below but
// intentionally are not represented as distinct OpenAPI operations.
const EXPLICIT_APPLICATION_METHODS: [&str; 5] = ["delete", "get", "patch", "post", "put"];
const OPENAPI_OPERATION_METHODS: [&str; 9] = [
    "delete", "get", "head", "options", "patch", "post", "put", "trace", "connect",
];

#[test]
fn contract_openapi_inventory_matches_explicitly_mounted_application_methods() {
    assert_eq!(
        openapi_operations(),
        mounted_operations(),
        "apidocs/openapi.yaml must describe every explicitly mounted application method on the primary and enrollment HTTP routers"
    );
}

/// Every GraphQL operation on tenants, their members, invitations and entities
/// is a REST route too, documented under the same name.
#[test]
fn contract_every_shared_operation_has_a_rest_route() {
    let document = openapi_document();
    let documented: BTreeSet<_> = openapi_operations()
        .into_iter()
        .flat_map(|(path, methods)| methods.into_iter().map(move |m| (path.clone(), m)))
        .filter_map(|(path, method)| {
            let id = document["paths"][path.as_str()][method.as_str()]["operationId"].as_str()?;
            Some(id.to_string())
        })
        .collect();
    let schema = include_str!("../../../../apidocs/graphql-schema.graphql");
    let operations: Vec<_> = ["type QueryRoot {", "type MutationRoot {"]
        .into_iter()
        .flat_map(|root| {
            let fields = schema.split_once(root).expect("root type").1;
            let fields = fields.split_once("\n}").expect("end of the root type").0;
            fields.lines().filter_map(|line| {
                let field = line.strip_prefix('\t')?;
                let end = field.find(['(', ':'])?;
                let name = &field[..end];
                let is_name = name.chars().all(|c| c.is_ascii_alphanumeric());
                is_name.then(|| name.to_string())
            })
        })
        .filter(|name| {
            let about = name.to_lowercase();
            let shared = [
                "tenant",
                "entit",
                "owne",
                "password",
                "accesstoken",
                "sharedkey",
                "credential",
                "certificate",
                "authorit",
                "apiendpoint",
                "authz",
                "authorized",
                "audit",
                "expiring",
                "platformrole",
                "systemstatus",
                "signingkey",
            ];
            let shared = shared.iter().any(|x| about.contains(x));
            // Those of other parts, which are not shared yet.
            let other = ["reset"];
            shared && !other.iter().any(|x| about.contains(x))
        })
        .collect();
    assert!(operations.len() >= 80, "{operations:?}");
    for name in operations {
        assert!(documented.contains(&name), "{name} has no REST route");
        assert!(
            atom::operation::SHARED.contains(&name.as_str()),
            "{name} does not go through the service the APIs share"
        );
    }
}

#[test]
fn contract_oauth_verification_response_carries_no_session() {
    let response = OAuthVerificationResponse {
        entity_id: Uuid::new_v4(),
        email: "builder@example.test".into(),
    };
    assert_runtime_value_matches_component(
        &openapi_document(),
        "OAuthVerificationResponse",
        &response,
        true,
    );
    let json = serde_json::to_value(response).expect("verification response");
    assert_eq!(json.as_object().expect("object").len(), 2);
}

#[tokio::test]
async fn contract_oauth_verification_requires_browser_binding_and_sets_no_cookie() {
    let response = atom::routes::create_router(runtime_test_state())
        .oneshot(
            Request::post("/auth/oauth/verification")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"code":"untrusted-code"}"#))
                .expect("verification request"),
        )
        .await
        .expect("verification response");
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(!response.headers().contains_key(header::SET_COOKIE));
}

#[tokio::test]
async fn contract_oauth_form_callback_documents_provider_rejection_and_redirect() {
    let document = openapi_document();
    for (provider, expected) in [
        ("google", StatusCode::NOT_FOUND),
        ("apple", StatusCode::SEE_OTHER),
    ] {
        let response = atom::routes::create_router(runtime_test_state())
            .oneshot(
                Request::post(format!("/auth/oauth/{provider}/callback"))
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(Body::from("error=access_denied"))
                    .expect("provider callback"),
            )
            .await
            .expect("callback response");
        assert_eq!(response.status(), expected);
        assert!(
            document["paths"]["/auth/oauth/{provider}/callback"]["post"]["responses"]
                [expected.as_str()]
            .is_mapping()
        );
        if expected == StatusCode::SEE_OTHER {
            assert!(response.headers().contains_key(header::LOCATION));
        }
    }
}

#[tokio::test]
async fn contract_axum_head_and_cors_options_are_protocol_generated() {
    let app = atom::routes::create_router(runtime_test_state());

    let head_response = app
        .clone()
        .oneshot(
            Request::head("/health/live")
                .body(Body::empty())
                .expect("HEAD request"),
        )
        .await
        .expect("HEAD response");
    assert_eq!(head_response.status(), StatusCode::OK);
    assert!(
        to_bytes(head_response.into_body(), usize::MAX)
            .await
            .expect("HEAD body")
            .is_empty(),
        "Axum must suppress the GET response body for implicit HEAD"
    );

    let options_response = app
        .oneshot(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/auth/login")
                .header(header::ORIGIN, "http://localhost:8080")
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, Method::POST.as_str())
                .body(Body::empty())
                .expect("OPTIONS request"),
        )
        .await
        .expect("OPTIONS response");
    assert_eq!(options_response.status(), StatusCode::OK);
    assert_eq!(
        options_response
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN),
        Some(&HeaderValue::from_static("http://localhost:8080"))
    );

    let document = openapi_document();
    assert!(document["paths"]["/health/live"]["head"].is_null());
    assert!(document["paths"]["/auth/login"]["options"].is_null());
}

#[test]
fn contract_json_extractor_rejection_statuses_are_documented() {
    let document = openapi_document();

    for path in [
        "/auth/signup",
        "/auth/login",
        "/auth/email/resend",
        "/auth/password/reset/request",
        "/auth/password/reset",
        "/auth/oauth/exchange",
        "/graphql",
        "/pki/enroll",
        "/pki/reenroll",
    ] {
        let responses = response_codes(&document, path, "post");
        assert!(
            responses.contains("400"),
            "{path} must document malformed JSON"
        );
        assert!(
            responses.contains("415"),
            "{path} must document a missing or invalid JSON Content-Type"
        );
        assert!(
            responses.contains("422"),
            "{path} must document DTO deserialization failures"
        );
    }
}

#[test]
fn contract_primary_http_middleware_statuses_are_documented() {
    let document = openapi_document();

    for (path, methods) in openapi_operations() {
        if path.starts_with("/pki/") || path.starts_with("/.well-known/est/") {
            continue;
        }
        for method in methods {
            let responses = response_codes(&document, &path, &method);
            assert!(
                responses.contains("408"),
                "{method} {path} must document the primary listener request timeout"
            );

            let rate_limited = path == "/graphql"
                || path == "/mcp"
                || path.starts_with("/tenants")
                || path.starts_with("/invitations")
                || path.starts_with("/entities")
                || path.starts_with("/access-tokens")
                || path.starts_with("/certificates")
                || path.starts_with("/authorities")
                || path.starts_with("/api-endpoints")
                || path.starts_with("/audit-logs")
                || path.starts_with("/credentials")
                || path.starts_with("/platform-roles")
                || path.starts_with("/system")
                || path.starts_with("/signing-keys")
                || path.starts_with("/authz")
                || path == "/.well-known/jwks.json"
                || path.starts_with("/auth/")
                || path.starts_with("/certs/")
                || path.starts_with("/api/custom/")
                || path.starts_with("/files");
            assert_eq!(
                responses.contains("429"),
                rate_limited,
                "{method} {path} rate-limit response must match the mounted middleware category"
            );
        }
    }
}

#[test]
fn contract_body_limited_primary_operations_document_payload_too_large() {
    let document = openapi_document();
    for (path, method) in [
        ("/auth/signup", "post"),
        ("/auth/login", "post"),
        ("/auth/email/resend", "post"),
        ("/auth/password/reset/request", "post"),
        ("/auth/password/reset", "post"),
        ("/auth/oauth/exchange", "post"),
        ("/graphql", "post"),
        ("/mcp", "post"),
        ("/certs/issuers/{issuer_id}/ocsp", "post"),
        ("/api/custom/{path}", "get"),
        ("/api/custom/{path}", "post"),
        ("/api/custom/{path}", "put"),
        ("/api/custom/{path}", "patch"),
        ("/api/custom/{path}", "delete"),
    ] {
        assert!(
            response_codes(&document, path, method).contains("413"),
            "{method} {path} must document its request body limit"
        );
    }
}

#[tokio::test]
async fn contract_primary_http_middleware_uses_documented_statuses() {
    let mut body_limit_state = runtime_test_state();
    body_limit_state.config.body_limits.auth_bytes = 1;
    let body_limit_response = atom::routes::create_router(body_limit_state)
        .oneshot(
            Request::post("/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))
                .expect("body-limit request"),
        )
        .await
        .expect("body-limit response");
    assert_eq!(body_limit_response.status(), StatusCode::PAYLOAD_TOO_LARGE);

    let mut rate_limit_state = runtime_test_state();
    rate_limit_state.config.rate_limits.enabled = true;
    rate_limit_state
        .config
        .rate_limits
        .public_routes
        .max_requests = 0;
    let rate_limit_response = atom::routes::create_router(rate_limit_state)
        .oneshot(
            Request::get("/.well-known/jwks.json")
                .body(Body::empty())
                .expect("rate-limit request"),
        )
        .await
        .expect("rate-limit response");
    assert_eq!(rate_limit_response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(rate_limit_response
        .headers()
        .contains_key(header::RETRY_AFTER));

    let mut timeout_state = runtime_test_state();
    timeout_state.config.http_server.request_timeout_secs = 1;
    // Hold the signing-key write lock so the login handler deterministically
    // remains in flight past the configured total request deadline. A zero
    // duration races handlers that can immediately return their own response
    // and therefore does not prove the timeout response contract.
    let key_lock = timeout_state.keys.clone();
    let key_guard = key_lock.write().await;
    let timeout_response = atom::routes::create_router(timeout_state)
        .oneshot(
            Request::post("/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"identifier":"timeout-test","secret":"not-used","kind":"password"}"#,
                ))
                .expect("timeout request"),
        )
        .await
        .expect("timeout response");
    drop(key_guard);
    assert_eq!(timeout_response.status(), StatusCode::REQUEST_TIMEOUT);
}

#[tokio::test]
async fn contract_login_route_uses_documented_axum_json_rejection_statuses() {
    for (content_type, body, expected) in [
        (
            None,
            r#"{"identifier":"alice","secret":"secret"}"#,
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
        ),
        (Some("application/json"), "{", StatusCode::BAD_REQUEST),
        (
            Some("application/json"),
            "{}",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let mut request = Request::post("/auth/login");
        if let Some(content_type) = content_type {
            request = request.header(header::CONTENT_TYPE, content_type);
        }
        let response = atom::routes::create_router(runtime_test_state())
            .oneshot(request.body(Body::from(body)).expect("login request"))
            .await
            .expect("login response");
        assert_eq!(response.status(), expected, "body: {body}");
    }
}

#[tokio::test]
async fn contract_browser_mcp_preflight_allows_protocol_version() {
    let mut state = runtime_test_state();
    state.config.cors_allowed_origins = vec!["https://client.example".into()];
    let app = atom::routes::create_router(state);
    for origin in ["https://client.example", "https://untrusted.example"] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::OPTIONS)
                    .uri("/mcp")
                    .header(header::ORIGIN, origin)
                    .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                    .header(
                        header::ACCESS_CONTROL_REQUEST_HEADERS,
                        "authorization,content-type,mcp-protocol-version",
                    )
                    .body(Body::empty())
                    .expect("preflight request"),
            )
            .await
            .expect("preflight response");
        assert!(response.status().is_success());
        if origin == "https://untrusted.example" {
            assert!(!response
                .headers()
                .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
            continue;
        }
        assert_eq!(
            response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            origin
        );
        let allowed = response.headers()[header::ACCESS_CONTROL_ALLOW_HEADERS]
            .to_str()
            .expect("allowed headers");
        for expected in ["authorization", "content-type", "mcp-protocol-version"] {
            assert!(allowed
                .split(',')
                .any(|name| name.trim().eq_ignore_ascii_case(expected)));
        }
        let methods = response.headers()[header::ACCESS_CONTROL_ALLOW_METHODS]
            .to_str()
            .expect("allowed methods");
        assert!(methods.split(',').any(|method| method.trim() == "POST"));
    }
}

#[tokio::test]
async fn contract_mcp_route_requires_bearer_auth_and_a_trusted_origin() {
    let initialize = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
    for (origin, cookie, expected) in [
        // No credentials at all.
        (None, None, StatusCode::UNAUTHORIZED),
        // Cookie auth is ambient, so MCP refuses it even when present.
        (None, Some("atom_token=session"), StatusCode::UNAUTHORIZED),
        // A browser request from an origin outside ATOM_CORS_ALLOWED_ORIGINS
        // is refused before authentication (DNS-rebinding guard).
        (Some("https://evil.example"), None, StatusCode::FORBIDDEN),
    ] {
        let mut request = Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(origin) = origin {
            request = request.header(header::ORIGIN, origin);
        }
        if let Some(cookie) = cookie {
            request = request.header(header::COOKIE, cookie);
        }
        let response = atom::routes::create_router(runtime_test_state())
            .oneshot(request.body(Body::from(initialize)).expect("request"))
            .await
            .expect("response");
        assert_eq!(
            response.status(),
            expected,
            "origin {origin:?} cookie {cookie:?}"
        );
        if expected == StatusCode::UNAUTHORIZED {
            assert_eq!(
                response.headers().get(header::WWW_AUTHENTICATE),
                Some(&HeaderValue::from_static("Bearer")),
                "a 401 must tell MCP clients to send a Bearer token"
            );
        }
    }

    // A negotiated protocol version the server does not speak is a 400,
    // decided before authentication; a supported one proceeds to auth.
    for (version, expected) in [
        ("1999-01-01", StatusCode::BAD_REQUEST),
        ("2025-03-26", StatusCode::BAD_REQUEST),
        ("2025-06-18", StatusCode::UNAUTHORIZED),
    ] {
        let response = atom::routes::create_router(runtime_test_state())
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/mcp")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("MCP-Protocol-Version", version)
                    .body(Body::from(initialize))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(
            response.status(),
            expected,
            "MCP-Protocol-Version {version}"
        );
    }

    // Stateless transport: no server-initiated SSE stream to open.
    let response = atom::routes::create_router(runtime_test_state())
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/mcp")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn contract_graphql_route_uses_documented_json_request_shape() {
    for (content_type, body, expected) in [
        (
            None,
            r#"{"query":"query Contract { health }"}"#,
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
        ),
        (
            Some("text/plain"),
            r#"{"query":"query Contract { health }"}"#,
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
        ),
        (
            Some("multipart/form-data; boundary=contract"),
            "--contract--",
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
        ),
        (Some("application/json"), "{", StatusCode::BAD_REQUEST),
        (
            Some("application/json"),
            "{}",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            Some("application/json"),
            r#"{"query":null}"#,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            Some("application/json"),
            "[]",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            Some("application/json"),
            r#"{"query":"query Contract { health }","operationName":"Contract","variables":null,"extensions":{"contract":"v1"}}"#,
            StatusCode::OK,
        ),
        (
            Some("application/json"),
            r#"{"query":"query Contract { health }","operationName":"Contract","variables":{},"extensions":null}"#,
            StatusCode::OK,
        ),
    ] {
        let mut request = Request::post("/graphql");
        if let Some(content_type) = content_type {
            request = request.header(header::CONTENT_TYPE, content_type);
        }
        let response = atom::routes::create_router(runtime_test_state())
            .oneshot(request.body(Body::from(body)).expect("GraphQL request"))
            .await
            .expect("GraphQL response");
        assert_eq!(response.status(), expected, "body: {body}");
    }
}

#[tokio::test]
async fn contract_axum_query_and_uuid_path_rejections_are_plain_text_bad_requests() {
    for request in [
        Request::get("/auth/email/verify")
            .body(Body::empty())
            .expect("missing-query request"),
        Request::get("/certs/issuers/not-a-uuid/crl")
            .body(Body::empty())
            .expect("invalid CRL issuer request"),
        Request::post("/certs/issuers/not-a-uuid/ocsp")
            .body(Body::empty())
            .expect("invalid OCSP issuer request"),
    ] {
        let response = atom::routes::create_router(runtime_test_state())
            .oneshot(request)
            .await
            .expect("extractor rejection response");

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("text/plain; charset=utf-8")
        );
    }
}

/// Issue #101: sends `request` through a fresh router, returns the parsed
/// JSON body and the response's `X-Request-ID` header value.
async fn graphql_response_json(request: Request<Body>) -> (serde_json::Value, String) {
    let response = atom::routes::create_router(runtime_test_state())
        .oneshot(request)
        .await
        .expect("GraphQL response");
    assert_eq!(response.status(), StatusCode::OK);
    let request_id_header = response
        .headers()
        .get("x-request-id")
        .expect("X-Request-ID response header")
        .to_str()
        .expect("X-Request-ID is ASCII")
        .to_string();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("GraphQL response body");
    let body: serde_json::Value = serde_json::from_slice(&body).expect("GraphQL JSON body");
    (body, request_id_header)
}

/// Every error in `errors` must carry `code`, `retryable`, and a
/// `requestId` equal to `request_id_header` — the contract every
/// Atom-generated and async-graphql-internal error must satisfy (issue
/// #101, `api/v1/graphql-error-contract.md`). Returns the first error's
/// `code` for callers that also want to assert the specific value.
fn assert_every_error_carries_contract_extensions<'a>(
    body: &'a serde_json::Value,
    request_id_header: &str,
) -> &'a str {
    let errors = body["errors"]
        .as_array()
        .filter(|errors| !errors.is_empty())
        .unwrap_or_else(|| panic!("GraphQL errors array must be non-empty: {body}"));
    for error in errors {
        let extensions = &error["extensions"];
        assert!(
            extensions["code"].is_string(),
            "every error must carry extensions.code: {error}"
        );
        assert!(
            extensions["retryable"].is_boolean(),
            "every error must carry extensions.retryable: {error}"
        );
        assert_eq!(
            extensions["requestId"].as_str(),
            Some(request_id_header),
            "extensions.requestId must match the X-Request-ID response header: {error}"
        );
    }
    errors[0]["extensions"]["code"].as_str().unwrap()
}

#[tokio::test]
async fn contract_graphql_authentication_failures_use_graphql_errors_with_http_200() {
    let bad_bearer = Request::post("/graphql")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, "Bearer not-a-token")
        .body(Body::from(r#"{"query":"{ health }"}"#))
        .expect("invalid bearer request");
    let (body, request_id_header) = graphql_response_json(bad_bearer).await;
    assert_eq!(
        assert_every_error_carries_contract_extensions(&body, &request_id_header),
        "UNAUTHENTICATED"
    );

    let untrusted_origin = Request::post("/graphql")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::COOKIE, "atom_token=not-a-token")
        .body(Body::from(r#"{"query":"{ health }"}"#))
        .expect("untrusted cookie-origin request");
    let (body, request_id_header) = graphql_response_json(untrusted_origin).await;
    assert_eq!(
        assert_every_error_carries_contract_extensions(&body, &request_id_header),
        "FORBIDDEN"
    );
}

#[tokio::test]
async fn contract_graphql_malformed_syntax_is_bad_request_with_extensions() {
    let malformed = Request::post("/graphql")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"query":"{ health "}"#))
        .expect("malformed GraphQL syntax request");
    let (body, request_id_header) = graphql_response_json(malformed).await;
    assert_eq!(
        assert_every_error_carries_contract_extensions(&body, &request_id_header),
        "BAD_REQUEST",
        "async-graphql's own parse failure must default to BAD_REQUEST: {body}"
    );
}

#[tokio::test]
async fn contract_x_request_id_is_echoed_when_valid_and_replaced_when_invalid() {
    let with_valid_id = Request::post("/graphql")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-request-id", "client-supplied-id-123")
        .body(Body::from(r#"{"query":"{ health }"}"#))
        .expect("valid client request id");
    let response = atom::routes::create_router(runtime_test_state())
        .oneshot(with_valid_id)
        .await
        .expect("response");
    assert_eq!(
        response.headers().get("x-request-id").unwrap(),
        "client-supplied-id-123",
        "a valid client-supplied X-Request-ID must be echoed back unchanged"
    );

    let with_invalid_id = Request::post("/graphql")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-request-id", "has a space and therefore is invalid")
        .body(Body::from(r#"{"query":"{ health }"}"#))
        .expect("invalid client request id");
    let response = atom::routes::create_router(runtime_test_state())
        .oneshot(with_invalid_id)
        .await
        .expect("response");
    let generated = response
        .headers()
        .get("x-request-id")
        .expect("a generated X-Request-ID must still be present")
        .to_str()
        .expect("ASCII header");
    assert_ne!(
        generated, "has a space and therefore is invalid",
        "an invalid client-supplied X-Request-ID must never be echoed back"
    );
    assert!(!generated.is_empty());
}

#[tokio::test]
async fn contract_browser_can_send_and_read_request_id() {
    let mut state = runtime_test_state();
    state.config.cors_allowed_origins = vec!["https://client.example".into()];
    let app = atom::routes::create_router(state);
    let preflight = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/graphql")
                .header(header::ORIGIN, "https://client.example")
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                .header(
                    header::ACCESS_CONTROL_REQUEST_HEADERS,
                    "content-type,x-request-id",
                )
                .body(Body::empty())
                .expect("preflight"),
        )
        .await
        .expect("preflight response");
    assert!(preflight.status().is_success());
    assert_eq!(
        preflight.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
        "https://client.example"
    );
    let allowed = preflight.headers()[header::ACCESS_CONTROL_ALLOW_HEADERS]
        .to_str()
        .expect("allowed headers");
    assert!(allowed
        .split(',')
        .any(|name| name.trim().eq_ignore_ascii_case("x-request-id")));

    let response = app
        .oneshot(
            Request::post("/graphql")
                .header(header::ORIGIN, "https://client.example")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-request-id", "browser-correlation")
                .body(Body::from(r#"{"query":"{ invalidField }"}"#))
                .expect("GraphQL request"),
        )
        .await
        .expect("GraphQL response");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["x-request-id"], "browser-correlation");
    let exposed = response.headers()[header::ACCESS_CONTROL_EXPOSE_HEADERS]
        .to_str()
        .expect("exposed headers");
    assert!(exposed
        .split(',')
        .any(|name| name.trim().eq_ignore_ascii_case("x-request-id")));
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    let payload: serde_json::Value = serde_json::from_slice(&body).expect("JSON response");
    assert_eq!(
        assert_every_error_carries_contract_extensions(&payload, "browser-correlation"),
        "BAD_REQUEST"
    );
}

#[tokio::test]
async fn contract_graphql_extensions_receive_request_id_in_context() {
    use async_graphql::extensions::{ExtensionContext, ExtensionFactory, NextExecute};
    use std::sync::{Arc, Mutex};

    struct CaptureId(Arc<Mutex<Option<String>>>);

    impl ExtensionFactory for CaptureId {
        fn create(&self) -> Arc<dyn async_graphql::extensions::Extension> {
            Arc::new(CaptureId(self.0.clone()))
        }
    }

    #[async_trait::async_trait]
    impl async_graphql::extensions::Extension for CaptureId {
        async fn execute(
            &self,
            ctx: &ExtensionContext<'_>,
            operation_name: Option<&str>,
            next: NextExecute<'_>,
        ) -> async_graphql::Response {
            let id = ctx
                .data::<atom::request_id::RequestId>()
                .expect("request ID in GraphQL context");
            *self.0.lock().expect("captured ID") = Some(id.as_str().to_owned());
            next.run(ctx, operation_name).await
        }
    }

    let captured = Arc::new(Mutex::new(None));
    let state = runtime_test_state();
    let schema = async_graphql::Schema::build(
        atom::graphql::query::QueryRoot::default(),
        atom::graphql::mutation::mutation_root(),
        async_graphql::EmptySubscription,
    )
    .data(state.clone())
    .extension(CaptureId(captured.clone()))
    .finish();
    let app = axum::Router::new()
        .route(
            "/graphql",
            axum::routing::post(atom::graphql::graphql_handler),
        )
        .layer(axum::Extension(schema))
        .layer(axum::middleware::from_fn(atom::request_id::middleware))
        .with_state(state);
    let response = app
        .oneshot(
            Request::post("/graphql")
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-request-id", "graphql-context")
                .body(Body::from(r#"{"query":"{ health }"}"#))
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        captured.lock().expect("captured ID").as_deref(),
        Some("graphql-context")
    );
}

#[tokio::test]
async fn contract_custom_endpoint_error_shape_is_unchanged_by_the_graphql_error_contract() {
    // Issue #101 is explicitly scoped to the base /graphql endpoint; custom
    // REST-shaped endpoints keep their own status/body mapping. A 404 here
    // (no such endpoint configured) must stay a plain REST-shaped error,
    // never a GraphQL {errors: [...]} envelope.
    let response = atom::routes::create_router(runtime_test_state())
        .oneshot(
            Request::get("/api/custom/does-not-exist")
                .body(Body::empty())
                .expect("custom endpoint request"),
        )
        .await
        .expect("custom endpoint response");
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("custom endpoint body");
    let body: serde_json::Value = serde_json::from_slice(&body).expect("JSON body");
    assert_ne!(
        status,
        StatusCode::OK,
        "an unconfigured endpoint must not return 200"
    );
    assert!(
        body.get("errors").is_none(),
        "a custom endpoint response must not gain a GraphQL-shaped errors array: {body}"
    );
}

/// A sole `refreshToken` call reaches the resolver even with an expired/
/// invalid bearer token attached, since many clients attach a stored token
/// to every request via a global interceptor. Anything else — a second
/// field alongside it — keeps the existing strict behavior.
#[tokio::test]
async fn contract_refresh_token_mutation_tolerates_an_invalid_bearer_token_when_solo() {
    let solo = Request::post("/graphql")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, "Bearer not-a-token")
        .body(Body::from(
            r#"{"query":"mutation { refreshToken(input: {refreshToken: \"atom_rt_garbage\"}) { accessToken } }"}"#,
        ))
        .expect("solo refreshToken request");
    let response = atom::routes::create_router(runtime_test_state())
        .oneshot(solo)
        .await
        .expect("solo refreshToken response");
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("solo refreshToken body");
    let body: serde_json::Value = serde_json::from_slice(&body).expect("solo refreshToken JSON");
    let message = body["errors"][0]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("invalid refresh token"),
        "expected the resolver's own generic error, got: {body}"
    );

    let batched = Request::post("/graphql")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, "Bearer not-a-token")
        .body(Body::from(
            r#"{"query":"mutation { refreshToken(input: {refreshToken: \"atom_rt_garbage\"}) { accessToken } health: __typename }"}"#,
        ))
        .expect("batched refreshToken request");
    let response = atom::routes::create_router(runtime_test_state())
        .oneshot(batched)
        .await
        .expect("batched refreshToken response");
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("batched refreshToken body");
    let body: serde_json::Value = serde_json::from_slice(&body).expect("batched refreshToken JSON");
    let message = body["errors"][0]["message"].as_str().unwrap_or_default();
    assert!(
        !message.contains("invalid refresh token"),
        "a refreshToken call batched with another field must keep the strict \
         transport-level rejection, got: {body}"
    );
}

#[test]
fn contract_openapi_documents_enrollment_authentication_modes() {
    let document = openapi_document();

    assert_eq!(
        security_schemes(&document, "/pki/enroll", "post"),
        BTreeSet::from(["bearerAuth", "cookieAuth"])
    );
    assert_client_certificate_required(&document, "/pki/reenroll", "post");

    for path in [
        "/.well-known/est/simpleenroll",
        "/.well-known/est/serverkeygen",
        "/.well-known/est/csrattrs",
    ] {
        assert_eq!(
            security_schemes(&document, path, operation_method(path)),
            BTreeSet::from(["basicAuth", "bearerAuth"]),
            "{path} must document exactly HTTP Basic or Bearer authentication"
        );
    }
    assert_client_certificate_required(&document, "/.well-known/est/simplereenroll", "post");
    assert!(
        security_schemes(&document, "/.well-known/est/cacerts", "get").is_empty(),
        "EST cacerts is public"
    );
}

#[test]
fn contract_public_runtime_dtos_validate_against_openapi_components() {
    let document = openapi_document();
    let instant = Utc
        .with_ymd_and_hms(2026, 8, 28, 12, 34, 56)
        .single()
        .expect("valid timestamp");
    let entity_id = Uuid::parse_str("11111111-1111-4111-8111-111111111111").expect("UUID");
    let session_id = Uuid::parse_str("22222222-2222-4222-8222-222222222222").expect("UUID");
    let credential_id = Uuid::parse_str("33333333-3333-4333-8333-333333333333").expect("UUID");
    let tenant_id = Uuid::parse_str("44444444-4444-4444-8444-444444444444").expect("UUID");
    let issuer_id = Uuid::parse_str("55555555-5555-4555-8555-555555555555").expect("UUID");
    let profile_id = Uuid::parse_str("66666666-6666-4666-8666-666666666666").expect("UUID");

    let login = LoginResponse {
        token: "signed-token".into(),
        entity_id,
        session_id,
        expires_at: instant,
        email_verified: Some(true),
        verification_required: true,
        access_token: "signed-token".into(),
        access_token_expires_at: instant,
        refresh_token: Some("atom_rt_refresh-token".into()),
        refresh_token_expires_at: Some(instant),
    };
    assert_runtime_value_matches_component(&document, "LoginResponse", &login, true);
    let mut oauth_login = OAuthLoginResponse {
        login,
        email: Some("verified@example.test".into()),
        picture: Some("https://avatars.githubusercontent.com/u/42?v=4".into()),
    };
    assert_runtime_value_matches_component(&document, "OAuthLoginResponse", &oauth_login, true);
    oauth_login.email = None;
    oauth_login.picture = None;
    assert_runtime_value_matches_component(&document, "OAuthLoginResponse", &oauth_login, true);
    assert_eq!(
        document["paths"]["/auth/oauth/exchange"]["post"]["responses"]["200"]["content"]
            ["application/json"]["schema"]["$ref"]
            .as_str(),
        Some("#/components/schemas/OAuthLoginResponse")
    );

    let omitted_login_fields = serde_json::to_value(LoginResponse {
        token: "signed-token".into(),
        entity_id,
        session_id,
        expires_at: instant,
        email_verified: None,
        verification_required: false,
        access_token: "signed-token".into(),
        access_token_expires_at: instant,
        refresh_token: None,
        refresh_token_expires_at: None,
    })
    .expect("LoginResponse serializes");
    assert!(omitted_login_fields.get("email_verified").is_none());
    assert!(omitted_login_fields.get("verification_required").is_none());
    assert!(omitted_login_fields.get("refresh_token").is_none());
    assert!(omitted_login_fields
        .get("refresh_token_expires_at")
        .is_none());
    let login_required =
        string_set(&document["components"]["schemas"]["LoginResponse"]["required"]);
    assert!(!login_required.contains("email_verified"));
    assert!(!login_required.contains("verification_required"));
    assert!(!login_required.contains("refresh_token"));
    assert!(!login_required.contains("refresh_token_expires_at"));
    assert_runtime_value_matches_component_value(
        &document,
        "LoginResponse",
        &omitted_login_fields,
        false,
    );

    let system_status = SystemStatus {
        version: "1.0.0",
        revision: "runtime-only-build-identity",
        status: ComponentStatus::Ok,
        http_ready: component_check(ComponentStatus::Ok),
        grpc_ready: component_check(ComponentStatus::Ok),
        database: component_check(ComponentStatus::Ok),
        migrations: component_check(ComponentStatus::Ok),
        signing_keys: component_check(ComponentStatus::Ok),
        certificate_issuer: component_check(ComponentStatus::Ok),
        cache: component_check(ComponentStatus::Disabled),
        db_pool: DbPoolStatus {
            max_connections: 16,
            min_connections: 1,
            acquire_timeout_secs: 5,
            connect_timeout_secs: 5,
            idle_timeout_secs: 600,
            max_lifetime_secs: 1_800,
            size: 2,
            idle: 1,
        },
        signing_key_state: Some(SigningKeyStatus {
            configured_key_id: "primary".into(),
            encrypted_count: 2,
            plaintext_count: 0,
            total_count: 2,
            plaintext_allowed: false,
        }),
        audit_retention: AuditRetentionStatus {
            enabled: true,
            days: 90,
            cleanup_interval_secs: 3_600,
            cleanup_batch_size: 1_000,
            last_cleanup: Some(json!({"deleted": 4})),
        },
        rate_limits: RateLimitStatus {
            enabled: true,
            policies: vec![RateLimitPolicyStatus {
                category: RateLimitCategory::AuthRoutes,
                max_requests: 100,
                window_secs: 60,
            }],
            trusted_proxy_cidrs: vec!["10.0.0.0/8".into()],
        },
    };
    assert_runtime_value_matches_component(&document, "SystemStatus", &system_status, true);
    let serialized_status = serde_json::to_value(&system_status).expect("SystemStatus serializes");
    assert!(serialized_status.get("version").is_none());
    assert!(serialized_status.get("revision").is_none());

    let enrollment = EnrollmentResponse {
        credential_id,
        entity_id,
        tenant_id: Some(tenant_id),
        issuer_id,
        profile_id,
        profile_name: "device".into(),
        identity_uri: "spiffe://atom.example/tenant/device".into(),
        serial_number: "01ab".into(),
        certificate_pem: "-----BEGIN CERTIFICATE-----\n...\n-----END CERTIFICATE-----\n".into(),
        chain_pem: "-----BEGIN CERTIFICATE-----\n...\n-----END CERTIFICATE-----\n".into(),
        not_after: instant,
        renewal_threshold_seconds: 86_400,
        renewal_due_at: instant,
        idempotent_replay: false,
    };
    assert_runtime_value_matches_component(&document, "EnrollmentResponse", &enrollment, true);
}

#[test]
fn contract_every_openapi_operation_has_a_stable_id_and_success_response() {
    let document = openapi_document();
    for (path, path_item) in document["paths"].as_mapping().expect("OpenAPI paths map") {
        let path = path.as_str().expect("string path");
        let path_item = path_item.as_mapping().expect("path item map");
        for (method, operation) in path_item {
            let Some(method) = method.as_str() else {
                continue;
            };
            if !OPENAPI_OPERATION_METHODS.contains(&method) {
                continue;
            }
            assert!(
                operation["operationId"]
                    .as_str()
                    .is_some_and(|id| !id.is_empty()),
                "{method} {path} must have an operationId"
            );
            let responses = operation["responses"]
                .as_mapping()
                .unwrap_or_else(|| panic!("{method} {path} must have responses"));
            assert!(
                responses
                    .keys()
                    .filter_map(Value::as_str)
                    .any(|status| status.starts_with('2') || status.starts_with('3')),
                "{method} {path} must document a success or redirect status"
            );
        }
    }
}

fn openapi_document() -> Value {
    serde_yaml::from_str(include_str!("../../../../apidocs/openapi.yaml"))
        .expect("valid OpenAPI YAML")
}

fn openapi_operations() -> BTreeMap<String, BTreeSet<String>> {
    let document = openapi_document();
    document["paths"]
        .as_mapping()
        .expect("OpenAPI paths map")
        .iter()
        .map(|(path, path_item)| {
            let methods = path_item
                .as_mapping()
                .expect("path item map")
                .keys()
                .filter_map(Value::as_str)
                .filter(|key| EXPLICIT_APPLICATION_METHODS.contains(key))
                .map(ToOwned::to_owned)
                .collect();
            (
                path.as_str().expect("string OpenAPI path").to_string(),
                methods,
            )
        })
        .collect()
}

fn mounted_operations() -> BTreeMap<String, BTreeSet<String>> {
    let mut operations = BTreeMap::new();
    for source in [
        include_str!("../../../atom-api/src/routes.rs"),
        include_str!("../../../atom-pki/src/enrollment/http.rs"),
        include_str!("../../../atom-pki/src/enrollment/est.rs"),
        include_str!("../../../atom-files/src/handlers.rs"),
    ] {
        for (path, methods) in routes_from_source(source) {
            let previous = operations.insert(path.clone(), methods);
            assert!(previous.is_none(), "route {path} is mounted more than once");
        }
    }
    operations
}

fn routes_from_source(source: &str) -> BTreeMap<String, BTreeSet<String>> {
    let production = source.split("#[cfg(test)]").next().expect("source prefix");
    production
        .split(".route(")
        .skip(1)
        .map(|tail| {
            let start = tail.find('"').expect("route path starts with a quote") + 1;
            let end = tail[start..]
                .find('"')
                .map(|offset| start + offset)
                .expect("route path ends with a quote");
            let methods = EXPLICIT_APPLICATION_METHODS
                .iter()
                .filter(|method| tail.contains(&format!("{method}(")))
                .map(|method| (*method).to_string())
                .collect::<BTreeSet<_>>();
            assert!(
                !methods.is_empty(),
                "route {} has no parsed application method",
                &tail[start..end]
            );
            (openapi_path(&tail[start..end]), methods)
        })
        .collect()
}

fn response_codes(document: &Value, path: &str, method: &str) -> BTreeSet<String> {
    document["paths"][path][method]["responses"]
        .as_mapping()
        .unwrap_or_else(|| panic!("responses for {method} {path}"))
        .keys()
        .map(|status| status.as_str().expect("string response status").to_string())
        .collect()
}

fn security_schemes<'a>(document: &'a Value, path: &str, method: &str) -> BTreeSet<&'a str> {
    document["paths"][path][method]["security"]
        .as_sequence()
        .into_iter()
        .flatten()
        .flat_map(|requirement| {
            requirement
                .as_mapping()
                .expect("security requirement map")
                .keys()
                .map(|scheme| scheme.as_str().expect("string security scheme"))
        })
        .collect()
}

fn assert_client_certificate_required(document: &Value, path: &str, method: &str) {
    assert!(security_schemes(document, path, method).is_empty());
    assert_eq!(
        document["paths"][path][method]["x-atom-client-certificate-required"].as_bool(),
        Some(true),
        "{method} {path} must authenticate the certificate at the TLS transport"
    );
}

fn assert_runtime_value_matches_component(
    document: &Value,
    component: &str,
    value: &impl Serialize,
    expect_every_property: bool,
) {
    let value = serde_json::to_value(value)
        .unwrap_or_else(|error| panic!("{component} runtime value serializes: {error}"));
    assert_runtime_value_matches_component_value(
        document,
        component,
        &value,
        expect_every_property,
    );
}

fn assert_runtime_value_matches_component_value(
    document: &Value,
    component: &str,
    value: &serde_json::Value,
    expect_every_property: bool,
) {
    let component_schema = &document["components"]["schemas"][component];
    let documented_properties = component_schema["properties"]
        .as_mapping()
        .unwrap_or_else(|| panic!("{component} properties"))
        .keys()
        .map(|key| key.as_str().expect("string property"))
        .collect::<BTreeSet<_>>();
    let runtime_properties = value
        .as_object()
        .unwrap_or_else(|| panic!("{component} must serialize as an object"))
        .keys()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let required = string_set(&component_schema["required"]);

    assert!(
        required.is_subset(&runtime_properties),
        "{component} serialization omitted required fields: {:?}",
        required.difference(&runtime_properties).collect::<Vec<_>>()
    );
    assert!(
        runtime_properties.is_subset(&documented_properties),
        "{component} serialized undocumented fields: {:?}",
        runtime_properties
            .difference(&documented_properties)
            .collect::<Vec<_>>()
    );
    if expect_every_property {
        assert_eq!(runtime_properties, documented_properties);
    }

    let mut schemas = serde_json::to_value(&document["components"]["schemas"])
        .expect("OpenAPI component schemas convert to JSON");
    normalize_openapi_nullable(&mut schemas);
    let schema = json!({
        "$ref": format!("#/components/schemas/{component}"),
        "components": { "schemas": schemas },
    });
    let compiled = JSONSchema::compile(&schema)
        .unwrap_or_else(|error| panic!("compile {component} OpenAPI schema: {error}"));
    if let Err(errors) = compiled.validate(value) {
        let errors = errors.map(|error| error.to_string()).collect::<Vec<_>>();
        panic!("{component} runtime serialization violates OpenAPI: {errors:?}");
    };
}

// OpenAPI 3.0 uses `nullable`; the JSON Schema validator expects a null type.
fn normalize_openapi_nullable(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(object) => {
            if object.get("nullable") == Some(&json!(true)) {
                if let Some(serde_json::Value::String(kind)) = object.get("type") {
                    object.insert("type".into(), json!([kind, "null"]));
                }
            }
            for child in object.values_mut() {
                normalize_openapi_nullable(child);
            }
        }
        serde_json::Value::Array(items) => {
            for child in items {
                normalize_openapi_nullable(child);
            }
        }
        _ => {}
    }
}

#[test]
fn contract_nullable_schema_preserves_non_null_type_checks() {
    let mut schema = json!({
        "type": "object",
        "properties": { "email": { "type": "string", "nullable": true } },
        "required": ["email"]
    });
    normalize_openapi_nullable(&mut schema);
    let validator = JSONSchema::compile(&schema).expect("nullable schema");
    assert!(validator.is_valid(&json!({ "email": null })));
    assert!(validator.is_valid(&json!({ "email": "verified@example.test" })));
    assert!(!validator.is_valid(&json!({ "email": 42 })));
    assert!(!validator.is_valid(&json!({})));
}

fn component_check(status: ComponentStatus) -> ComponentCheck {
    ComponentCheck {
        status,
        message: "contract specimen".into(),
    }
}

fn operation_method(path: &str) -> &str {
    if path.ends_with("csrattrs") {
        "get"
    } else {
        "post"
    }
}

fn string_set(value: &Value) -> BTreeSet<&str> {
    value
        .as_sequence()
        .expect("string sequence")
        .iter()
        .map(|item| item.as_str().expect("string item"))
        .collect()
}

fn openapi_path(axum_path: &str) -> String {
    axum_path
        .split('/')
        .map(|segment| match segment.as_bytes().first() {
            Some(b':') | Some(b'*') => format!("{{{}}}", &segment[1..]),
            _ => segment.to_string(),
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn runtime_test_state() -> AppState {
    let pool = PgPoolOptions::new()
        .acquire_timeout(Duration::from_millis(10))
        .connect_lazy_with(
            PgConnectOptions::new()
                .host("127.0.0.1")
                .port(9)
                .username("atom")
                .password("atom")
                .database("atom_contract_test"),
        );
    let primary = LoadedKey {
        kid: "contract-test".into(),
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
