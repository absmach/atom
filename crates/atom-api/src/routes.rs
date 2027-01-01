use axum::{
    extract::{DefaultBodyLimit, State},
    http::{header, HeaderValue, Method},
    middleware,
    response::IntoResponse,
    routing::{delete, get, patch, post, put},
    Extension, Router,
};
use std::time::Duration;
use tower_http::{
    cors::{AllowOrigin, Any, CorsLayer},
    timeout::TimeoutLayer,
    trace::TraceLayer,
};

use crate::{
    auth::CALLER_HEADER, certs, graphql, health, identity::handlers as identity, rate_limit,
    request_id, rest, state::AppState,
};

pub fn create_router(state: AppState) -> Router {
    let graphql_schema = graphql::build_schema(state.clone());
    let cors_origins = state
        .config
        .cors_allowed_origins
        .iter()
        .filter_map(|origin| {
            HeaderValue::from_str(origin).map_or_else(
                |err| {
                    tracing::warn!(origin, error = %err, "skipping invalid CORS origin");
                    None
                },
                Some,
            )
        })
        .collect::<Vec<_>>();
    let mut cors = CorsLayer::new()
        .allow_credentials(true)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            header::ACCEPT,
            axum::http::HeaderName::from_static(crate::mcp::PROTOCOL_VERSION_HEADER),
            axum::http::HeaderName::from_static(request_id::HEADER_NAME),
            CALLER_HEADER,
        ])
        .expose_headers([
            axum::http::HeaderName::from_static(request_id::HEADER_NAME),
            CALLER_HEADER,
        ]);
    if !cors_origins.is_empty() {
        cors = cors.allow_origin(AllowOrigin::list(cors_origins));
    }

    let auth_body_limit = state.config.body_limits.auth_bytes;
    let graphql_body_limit = state.config.body_limits.graphql_bytes;
    let request_timeout = Duration::from_secs(state.config.http_server.request_timeout_secs);
    let rate_limit_state = state.clone();

    let app = Router::new()
        // Health
        .route("/health", get(health::legacy_health))
        .route("/health/live", get(health::live))
        .route("/health/ready", get(health::ready))
        // Public PKI artifacts (v2 managed only — per-issuer)
        .route(
            "/certs/trust-bundle.pem",
            get(certs::authority::http::trust_bundle),
        )
        .route(
            "/certs/issuers/:issuer_id/crl",
            get(certs::http::issuer_crl),
        )
        .route(
            "/certs/issuers/:issuer_id/ocsp",
            post(certs::http::issuer_ocsp).layer(DefaultBodyLimit::max(
                certs::service::OCSP_REQUEST_MAX_BYTES,
            )),
        )
        // GraphQL
        .route(
            "/graphql",
            post(graphql::graphql_handler).layer(DefaultBodyLimit::max(graphql_body_limit)),
        )
        // MCP (Streamable HTTP, stateless) — tools run through the GraphQL schema
        .route(
            "/mcp",
            post(crate::mcp::mcp_handler).layer(DefaultBodyLimit::max(graphql_body_limit)),
        )
        // Apps on Atom: the models of Atom's Proton project
        .route(
            "/app/graphql",
            post(crate::app_graphql::handler).layer(DefaultBodyLimit::max(graphql_body_limit)),
        )
        .route("/app/models", get(crate::rest::app::models))
        .route("/app/list", post(crate::rest::app::list))
        .route("/app/get", post(crate::rest::app::get))
        .route("/app/summary", post(crate::rest::app::summary))
        .route("/app/check", post(crate::rest::app::check))
        .route("/app/explain", post(crate::rest::app::explain))
        .route("/app/access", post(crate::rest::app::access))
        .route("/app/create", post(crate::rest::app::create))
        .route("/app/update", post(crate::rest::app::update))
        .route("/app/delete", post(crate::rest::app::delete))
        .route("/app/write", post(crate::rest::app::write))
        .route("/app/execute", post(crate::rest::app::execute))
        .route("/app/jobs", get(crate::rest::app::jobs))
        .route("/app/jobs/retry", post(crate::rest::app::retry_job))
        .route("/app/jobs/take", post(crate::rest::app::take_job))
        .route("/app/jobs/keep", post(crate::rest::app::keep_job))
        .route("/app/jobs/done", post(crate::rest::app::job_done))
        .route("/app/jobs/fail", post(crate::rest::app::job_failed))
        .route(
            "/app/members",
            get(crate::rest::app::list_members).post(crate::rest::app::members),
        )
        .route(
            "/app/grants",
            get(crate::rest::app::list_grants).post(crate::rest::app::create_grant),
        )
        .route("/app/grants/:id", delete(crate::rest::app::delete_grant))
        .route("/app/holders", get(crate::rest::app::holders))
        .route("/app/roles", post(crate::rest::app::create_role))
        .route("/app/roles/:id", delete(crate::rest::app::delete_role))
        // The database under the app, where the SQL console is on
        .route("/database", get(crate::rest::database::tables))
        .route("/database/query", post(crate::rest::database::query))
        .route("/database/access", post(crate::rest::database::access))
        // Auth
        .route("/auth/public-config", get(identity::public_auth_config))
        .route(
            "/auth/signup",
            post(identity::signup).layer(DefaultBodyLimit::max(auth_body_limit)),
        )
        .route(
            "/auth/login",
            post(identity::login).layer(DefaultBodyLimit::max(auth_body_limit)),
        )
        .route("/auth/email/verify", get(identity::verify_email))
        .route(
            "/auth/email/resend",
            post(identity::resend_verification).layer(DefaultBodyLimit::max(auth_body_limit)),
        )
        .route(
            "/auth/password/reset/request",
            post(identity::request_password_reset).layer(DefaultBodyLimit::max(auth_body_limit)),
        )
        .route(
            "/auth/password/reset",
            post(identity::reset_password).layer(DefaultBodyLimit::max(auth_body_limit)),
        )
        .route(
            "/auth/email/change/request",
            post(identity::request_email_change).layer(DefaultBodyLimit::max(auth_body_limit)),
        )
        .route(
            "/auth/email/change/confirm",
            post(identity::confirm_email_change).layer(DefaultBodyLimit::max(auth_body_limit)),
        )
        .route("/auth/oauth/:provider/start", get(identity::oauth_start))
        .route(
            "/auth/oauth/:provider/callback",
            get(identity::oauth_callback)
                .post(identity::oauth_callback_post)
                .layer(DefaultBodyLimit::max(auth_body_limit)),
        )
        .route(
            "/auth/oauth/exchange",
            post(identity::oauth_exchange).layer(DefaultBodyLimit::max(auth_body_limit)),
        )
        .route(
            "/auth/oauth/verification",
            post(identity::oauth_verification).layer(DefaultBodyLimit::max(auth_body_limit)),
        )
        .route(
            "/auth/logout",
            post(identity::logout).layer(DefaultBodyLimit::max(auth_body_limit)),
        )
        .route(
            "/auth/view-as",
            get(identity::viewings)
                .post(identity::view_as)
                .layer(DefaultBodyLimit::max(auth_body_limit)),
        )
        .route("/auth/introspect", get(identity::introspect))
        .route("/auth/session", get(identity::current_session))
        .route("/auth/sessions/:id", get(identity::get_session))
        .route(
            "/auth/refresh",
            post(identity::refresh).layer(DefaultBodyLimit::max(auth_body_limit)),
        )
        .route(
            "/auth/session/refresh",
            post(identity::refresh_session).layer(DefaultBodyLimit::max(auth_body_limit)),
        );

    // GraphQL's operations over REST, on the same body limit.
    let rest = Router::new()
        .route(
            "/tenants",
            get(rest::tenants::list).post(rest::tenants::create),
        )
        .route(
            "/tenants/:id",
            get(rest::tenants::get)
                .patch(rest::tenants::update)
                .delete(rest::tenants::delete),
        )
        .route("/tenants/:id/enable", post(rest::tenants::enable))
        .route("/tenants/:id/disable", post(rest::tenants::disable))
        .route("/tenants/:id/freeze", post(rest::tenants::freeze))
        .route("/tenants/:id/restore", post(rest::tenants::restore))
        .route("/tenants/:id/purge", post(rest::tenants::purge))
        .route("/tenants/:id/my-roles", get(rest::tenants::my_roles))
        .route("/tenants/:id/members", get(rest::members::list))
        .route(
            "/tenants/:id/assignable-entities",
            get(rest::members::assignable),
        )
        .route(
            "/tenants/:id/members/:entity_id",
            put(rest::members::add)
                .patch(rest::members::set_roles)
                .delete(rest::members::remove),
        )
        .route(
            "/tenants/:id/invitations",
            get(rest::invitations::list).post(rest::invitations::create),
        )
        .route(
            "/tenants/:id/invitations/:invitation_id",
            delete(rest::invitations::revoke),
        )
        .route(
            "/tenants/:id/invitations/accept",
            post(rest::invitations::accept),
        )
        .route(
            "/tenants/:id/invitations/reject",
            post(rest::invitations::reject),
        )
        .route("/invitations", get(rest::invitations::mine))
        .route("/memberships", get(rest::members::memberships))
        .route(
            "/entities",
            get(rest::entities::list).post(rest::entities::create),
        )
        .route(
            "/entities/:id",
            get(rest::entities::get)
                .patch(rest::entities::update)
                .delete(rest::entities::delete),
        )
        .route("/entities/:id/enable", post(rest::entities::enable))
        .route("/entities/:id/disable", post(rest::entities::disable))
        .route("/entities/:id/restore", post(rest::entities::restore))
        .route("/entities/:id/purge", post(rest::entities::purge))
        .route("/entities/:id/credentials", get(rest::credentials::list))
        .route(
            "/entities/:id/credentials/:credential_id",
            delete(rest::credentials::revoke),
        )
        .route(
            "/entities/:id/password",
            put(rest::credentials::set_password),
        )
        .route(
            "/entities/:id/shared-keys",
            post(rest::credentials::create_shared_key),
        )
        .route(
            "/entities/:id/shared-keys/:credential_id/reveal",
            post(rest::credentials::reveal_shared_key),
        )
        .route(
            "/access-tokens",
            get(rest::credentials::access_tokens).post(rest::credentials::create_access_token),
        )
        .route(
            "/access-tokens/:id",
            delete(rest::credentials::revoke_access_token),
        )
        .route(
            "/access-tokens/:id/scopes",
            put(rest::credentials::replace_scopes),
        )
        .route(
            "/auth/password/change",
            post(rest::credentials::change_password),
        )
        .route(
            "/entities/:id/certificates",
            post(rest::certificates::issue_from_csr),
        )
        .route(
            "/entities/:id/certificates/generated",
            post(rest::certificates::issue_generated),
        )
        .route(
            "/entities/:id/certificates/revoke",
            post(rest::certificates::revoke_entity),
        )
        .route("/audit-logs", get(rest::platform::audit_logs))
        .route(
            "/entities/:id/audit-logs",
            get(rest::platform::entity_audit_logs),
        )
        .route(
            "/credentials/expiring",
            get(rest::platform::expiring_credentials),
        )
        .route("/platform-roles", get(rest::platform::platform_roles))
        .route(
            "/platform-roles/:principal_id/:role",
            put(rest::platform::grant_platform_role).delete(rest::platform::revoke_platform_role),
        )
        .route("/system/status", get(rest::platform::system_status))
        .route("/system/health", get(identity::health))
        .route("/signing-keys", get(rest::platform::signing_keys))
        .route(
            "/signing-keys/rotate",
            post(rest::platform::rotate_signing_keys),
        )
        .route("/authz/check", post(rest::platform::check))
        .route("/authz/check/bulk", post(rest::platform::bulk_check))
        .route("/authz/explain", post(rest::platform::explain))
        .route(
            "/authz/authorized-ids",
            post(rest::platform::authorized_ids),
        )
        .route("/certificates", get(rest::certificates::list))
        .route("/certificates/revoke", post(rest::certificates::revoke))
        .route(
            "/certificates/bulk-revoke",
            post(rest::certificates::bulk_revoke),
        )
        .route("/certificates/:id", get(rest::certificates::get))
        .route(
            "/certificates/:id/renew",
            post(rest::certificates::renew_from_csr),
        )
        .route(
            "/certificates/:id/renew/generated",
            post(rest::certificates::renew_generated),
        )
        .route("/authorities", get(rest::certificates::authorities))
        .route("/authorities/:id", get(rest::certificates::authority))
        .route(
            "/authorities/:id/retire",
            post(rest::certificates::begin_retirement),
        )
        .route(
            "/authorities/:id/retire/complete",
            post(rest::certificates::complete_retirement),
        )
        .route(
            "/tenants/:id/authority",
            post(rest::certificates::begin_tenant_provisioning),
        )
        .route(
            "/tenants/:id/authority/automatic",
            post(rest::certificates::provision_tenant_automatically),
        )
        .route("/entities/:id/owned", get(rest::entities::owned))
        .route(
            "/entities/:id/owned/:owned_id",
            put(rest::entities::add_ownership).delete(rest::entities::remove_ownership),
        )
        .route("/invitations/accept", post(rest::invitations::accept_token))
        .route(
            "/oauth-clients",
            get(rest::oauth::list).post(rest::oauth::create),
        )
        .route(
            "/oauth-clients/:id",
            patch(rest::oauth::update).delete(rest::oauth::delete),
        )
        .route(
            "/oauth-clients/:id/secret",
            post(rest::oauth::rotate_secret),
        )
        .layer(DefaultBodyLimit::max(graphql_body_limit));
    // An app sends people here; the consent page asks the last one.
    let consent = Router::new()
        .route(
            "/oauth/authorize",
            get(crate::oauth::authorize).post(crate::oauth::authorize_form),
        )
        .route(
            "/oauth/authorization",
            get(crate::oauth::question).post(crate::oauth::decide),
        )
        .layer(DefaultBodyLimit::max(auth_body_limit));
    // What other programs ask, from any site: none of it reads a cookie.
    let open = Router::new()
        // JWKS — unauthenticated, consumed by external verifiers
        .route("/.well-known/jwks.json", get(identity::jwks))
        .route(
            "/.well-known/oauth-authorization-server",
            get(crate::oauth::metadata),
        )
        .route(
            "/.well-known/openid-configuration",
            get(crate::oauth::metadata),
        )
        .route(
            "/.well-known/oauth-protected-resource",
            get(crate::oauth::resource),
        )
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            get(crate::oauth::mcp_resource),
        )
        // What the app's code hears from other services, and checks itself
        .route(
            "/app/hooks/:name",
            post(crate::rest::app::hook).layer(DefaultBodyLimit::max(crate::functions::HEARD)),
        )
        .route("/oauth/token", post(crate::oauth::token))
        .route("/oauth/revoke", post(crate::oauth::revoke))
        .route(
            "/oauth/userinfo",
            get(crate::oauth::userinfo).post(crate::oauth::userinfo),
        )
        .layer(DefaultBodyLimit::max(auth_body_limit))
        .with_state(state.clone())
        .layer(middleware::from_fn_with_state(
            rate_limit_state.clone(),
            rate_limit::middleware,
        ))
        .layer(TraceLayer::new_for_http())
        .layer(TimeoutLayer::new(request_timeout))
        .layer(
            CorsLayer::new()
                .allow_origin(Any)
                .allow_methods([Method::GET, Method::POST])
                .allow_headers([
                    header::AUTHORIZATION,
                    header::CONTENT_TYPE,
                    header::ACCEPT,
                    axum::http::HeaderName::from_static(crate::mcp::PROTOCOL_VERSION_HEADER),
                ])
                .expose_headers([header::WWW_AUTHENTICATE]),
        );
    let app = app.merge(rest).merge(consent);

    // Prometheus scrape endpoint. Mounted only when the operator enabled metrics
    // (`config.metrics.enabled`) AND the recorder is actually installed
    // (`metrics::enabled()`) — so it is never present under `--no-default-features`
    // or when recorder installation failed, where it would otherwise return an
    // empty 200. It exposes internal operational data and is unauthenticated by
    // design — it must be network-restricted to the scraper (firewall / mesh /
    // private network), see AGENTS.md.
    // File storage. Mounted only when a storage backend is configured; the
    // bodies stream, so the routes carry no buffered body limit of their own
    // (`ATOM_FILE_MAX_BYTES` is enforced while streaming).
    let app = if state.storage.enabled() {
        app.merge(crate::files::handlers::router())
    } else {
        app
    };

    let app = if state.config.metrics.enabled && crate::metrics::enabled() {
        app.route("/metrics", get(metrics_handler))
    } else {
        app
    };

    let console = state.config.ui_dir.as_deref().map(crate::console::router);
    let app = app
        .with_state(state)
        .layer(Extension(graphql_schema))
        .layer(middleware::from_fn_with_state(
            rate_limit_state.clone(),
            crate::view_as::middleware,
        ))
        .layer(middleware::from_fn(crate::caller::middleware))
        .layer(middleware::from_fn_with_state(
            rate_limit_state,
            rate_limit::middleware,
        ));
    let app = match console {
        Some(console) => app.merge(console),
        None => app,
    };
    let app = app
        .layer(TraceLayer::new_for_http())
        .layer(TimeoutLayer::new(request_timeout))
        .layer(cors);
    // The one merged last answers for the paths that nobody has: with every
    // layer above, a rate limit among them.
    open.merge(app)
        // Outermost: every response — including ones CORS, rate limiting, or
        // the timeout reject — carries X-Request-ID. See `request_id.rs`.
        .layer(middleware::from_fn(request_id::middleware))
}

async fn metrics_handler(State(state): State<AppState>) -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/plain; version=0.0.4")],
        crate::metrics::render(state.pool()),
    )
}

#[cfg(test)]
mod tests {
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use sqlx::postgres::PgPoolOptions;
    use tower::ServiceExt;

    use crate::{
        config::{Config, OidcProviderConfig},
        keys::{ActiveKeys, LoadedKey},
        state::AppState,
    };

    use super::create_router;

    #[tokio::test]
    async fn catalog_authz_audit_admin_rest_routes_are_not_registered() {
        let app = create_router(test_state());

        for (method, uri) in [
            ("GET", "/groups"),
            ("GET", "/resources"),
            ("GET", "/roles"),
            ("GET", "/capabilities"),
            ("GET", "/policies"),
            ("GET", "/profiles"),
            ("GET", "/audit"),
            ("GET", "/admin/orphan-policies"),
            ("GET", "/admin/unprotected-resources"),
            ("GET", "/admin/expiring-credentials"),
            ("GET", "/graphql/console"),
            ("GET", "/graphql/console/groups"),
            ("GET", "/graphql/playground"),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(uri)
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");

            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {uri}");
        }
    }

    #[tokio::test]
    async fn one_limit_covers_every_interface_and_signing_in_has_its_own() {
        let mut state = test_state();
        state.config.rate_limits.enabled = true;
        state.config.rate_limits.graphql.max_requests = 4;
        state.config.rate_limits.auth_routes.max_requests = 1;
        let app = create_router(state);
        let send = |uri: &'static str, body: &'static str| {
            let request = Request::builder()
                .method("POST")
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body))
                .expect("request");
            let app = app.clone();
            async move {
                let response = app.oneshot(request).await.expect("response");
                let status = response.status();
                let body = to_bytes(response.into_body(), 1 << 16).await.expect("body");
                (status, String::from_utf8_lossy(&body).into_owned())
            }
        };

        // Two sign-ins in one document count twice under the strict limit. The
        // kind of the first is refused before any database is asked.
        let sign_in = r#"{"query":"mutation { a: refreshToken(input: {refreshToken: \"x\"}) { token } b: refreshToken(input: {refreshToken: \"x\"}) { token } }"}"#;
        let (_, body) = send("/graphql", sign_in).await;
        assert!(body.contains("RATE_LIMITED"), "{body}");
        for uri in ["/app/list", "/mcp", "/authz/check"] {
            let (status, _) = send(uri, "{}").await;
            assert_ne!(status, StatusCode::TOO_MANY_REQUESTS, "{uri}");
        }
        for uri in ["/app/list", "/graphql", "/mcp", "/tenants"] {
            let (status, _) = send(uri, "{}").await;
            assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{uri}");
        }
    }

    #[tokio::test]
    async fn legacy_graphql_playground_route_is_not_registered() {
        let app = create_router(test_state());

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/graphql/playground")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn password_reset_request_rejects_a_caller_controlled_redirect() {
        let app = create_router(test_state());

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/auth/password/reset/request")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"email":"alice@example.test","redirect_url":"https://attacker.example/reset"}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn apple_form_callback_redirects_with_get_and_other_post_callbacks_are_refused() {
        for (provider, expected) in [
            ("apple", StatusCode::SEE_OTHER),
            ("github", StatusCode::NOT_FOUND),
        ] {
            let response = create_router(test_state())
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!("/auth/oauth/{provider}/callback"))
                        .header("content-type", "application/x-www-form-urlencoded")
                        .body(Body::from("error=access_denied&state=unused"))
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(response.status(), expected);
            if provider == "apple" {
                assert!(response
                    .headers()
                    .get("location")
                    .expect("location")
                    .to_str()
                    .expect("UTF-8")
                    .contains("error="));
            }
        }
    }

    #[tokio::test]
    async fn signup_route_respects_disabled_self_registration() {
        let app = create_router(test_state());

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/auth/signup")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"name":"alice","email":"alice@example.test","password":"test-password-123"}"#,
                    ))
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn public_auth_config_reports_enabled_signup_and_providers() {
        let mut state = test_state();
        state.config.self_registration_enabled = true;
        state.config.dev_allow_unverified_email_login = true;
        state.config.oidc_providers = vec![OidcProviderConfig {
            name: "google".into(),
            issuer: "https://accounts.google.com".into(),
            client_id: "client".into(),
            client_secret: "secret".into(),
            scopes: vec!["openid".into(), "email".into()],
        }];
        let app = create_router(state);

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/auth/public-config")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let body: serde_json::Value = serde_json::from_slice(&body).expect("json body");
        assert_eq!(
            body,
            serde_json::json!({
                "signup_enabled": true,
                "self_registration_enabled": true,
                "oauth_providers": ["google"],
                "email_verification_required": true,
                "dev_allow_unverified_email_login": true
            })
        );
    }

    #[tokio::test]
    async fn metrics_route_absent_when_disabled() {
        let mut state = test_state();
        state.config.metrics.enabled = false;
        let app = create_router(state);

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/metrics")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[cfg(not(feature = "metrics"))]
    #[tokio::test]
    async fn metrics_route_absent_without_feature_even_when_configured() {
        // Operator enabled metrics in config, but the crate was built without the
        // `metrics` feature: the recorder cannot exist, so the route must not
        // mount (otherwise it would serve an empty 200).
        let mut state = test_state();
        state.config.metrics.enabled = true;
        let app = create_router(state);

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/metrics")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[cfg(feature = "metrics")]
    #[tokio::test]
    async fn metrics_route_renders_series_when_enabled() {
        // Process-global recorder install; idempotent across the test binary.
        crate::metrics::init(true);
        crate::metrics::record_decision(std::time::Duration::from_millis(1), true);

        let state = test_state(); // for_tests() has metrics enabled
        let app = create_router(state);

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/metrics")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let body = String::from_utf8(body.to_vec()).expect("utf8 body");
        assert!(
            body.contains("atom_authz_decision_duration_seconds"),
            "decision histogram missing from /metrics: {body}"
        );
        assert!(
            body.contains("atom_db_pool_connections"),
            "db pool gauge missing from /metrics: {body}"
        );
    }

    fn test_state() -> AppState {
        let pool = PgPoolOptions::new()
            .connect_lazy("postgres://atom:atom@localhost/atom_test")
            .expect("create lazy test pool");
        let config = Config::for_tests();
        let primary = LoadedKey {
            kid: "test".into(),
            public_key_pem: String::new(),
            private_key_pem: String::new(),
            x_b64: String::new(),
            y_b64: String::new(),
        };
        AppState::new(
            pool,
            config,
            ActiveKeys {
                primary,
                standby: None,
            },
            None,
        )
    }
}
