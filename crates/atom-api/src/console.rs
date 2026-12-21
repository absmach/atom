//! Atom's console, a static app in `ATOM_UI_DIR`, served under `/console/`
//! beside the API it uses.

use std::path::Path;

use axum::{
    http::{header, HeaderName, HeaderValue},
    response::Redirect,
    routing::get,
    Router,
};
use tower::Layer;
use tower_http::{
    services::{ServeDir, ServeFile},
    set_header::SetResponseHeaderLayer,
};

/// Only the console's own code runs, and it talks to this Atom alone. Styles
/// are also set on elements: by its charts, editors and menus.
const CONTENT_SECURITY_POLICY: &str = "default-src 'none'; script-src 'self'; \
    style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; \
    connect-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

/// Files named after what is in them.
const FOREVER: &str = "public, max-age=31536000, immutable";
/// Files that change with an upgrade of Atom.
const ASK_FIRST: &str = "no-cache";

pub fn router(dir: &Path) -> Router {
    let assets = header(header::CACHE_CONTROL, FOREVER).layer(
        // A page from before an upgrade asks for code that is gone: that is
        // not found, rather than the page again.
        ServeDir::new(dir.join("assets")).precompressed_gzip(),
    );
    // Every other address is one of the app's own pages.
    let index = ServeFile::new(dir.join("index.html"));
    let pages = header(header::CACHE_CONTROL, ASK_FIRST)
        .layer(ServeDir::new(dir).precompressed_gzip().fallback(index));
    Router::new()
        .route("/", get(|| async { Redirect::temporary("/console/") }))
        .route(
            "/console",
            get(|| async { Redirect::permanent("/console/") }),
        )
        .nest_service("/console/assets", assets)
        .nest_service("/console/", pages)
        .route_layer(header(
            header::CONTENT_SECURITY_POLICY,
            CONTENT_SECURITY_POLICY,
        ))
        .route_layer(header(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .route_layer(header(header::REFERRER_POLICY, "same-origin"))
}

fn header(name: HeaderName, value: &'static str) -> SetResponseHeaderLayer<HeaderValue> {
    SetResponseHeaderLayer::overriding(name, HeaderValue::from_static(value))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use axum::{
        body::{to_bytes, Body},
        http::{header, Method, Request, StatusCode},
        response::Response,
    };
    use tower::ServiceExt;

    use crate::{routes::create_router, state::AppState};

    /// A built console in a folder of its own.
    struct Console(PathBuf);

    impl Drop for Console {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Console {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("atom-console-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(dir.join("assets")).unwrap();
            for (file, text) in [
                ("index.html", "the console"),
                ("favicon.ico", "icon"),
                ("assets/app-1a2b.js", "code"),
            ] {
                std::fs::write(dir.join(file), text).unwrap();
            }
            Self(dir)
        }

        async fn ask(&self, method: Method, path: &str) -> Response {
            let mut state = AppState::for_tests_without_database();
            state.config.ui_dir = Some(self.0.clone());
            ask(state, method, path).await
        }
    }

    async fn ask(state: AppState, method: Method, path: &str) -> Response {
        let request = Request::builder().method(method).uri(path);
        create_router(state)
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    async fn text(response: Response) -> String {
        let bytes = to_bytes(response.into_body(), 1024).await.unwrap();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[tokio::test]
    async fn every_page_of_the_console_is_the_app() {
        let console = Console::new();
        for path in [
            "/console/",
            "/console/tenants",
            "/console/pki/certificates/a.b",
        ] {
            let page = console.ask(Method::GET, path).await;
            assert_eq!(page.status(), StatusCode::OK, "{path}");
            assert_eq!(page.headers()[header::CACHE_CONTROL], "no-cache");
            assert_eq!(page.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
            assert!(page.headers()[header::CONTENT_SECURITY_POLICY]
                .to_str()
                .unwrap()
                .contains("script-src 'self';"));
            assert_eq!(text(page).await, "the console", "{path}");
        }
        for path in ["/", "/console"] {
            let there = console.ask(Method::GET, path).await;
            assert!(there.status().is_redirection(), "{path}");
            assert_eq!(there.headers()[header::LOCATION], "/console/");
        }
    }

    #[tokio::test]
    async fn its_files_are_kept_and_nothing_else_is_reached() {
        let console = Console::new();
        let code = console
            .ask(Method::GET, "/console/assets/app-1a2b.js")
            .await;
        assert_eq!(code.headers()[header::CACHE_CONTROL], super::FOREVER);
        assert_eq!(text(code).await, "code");

        let gone = console
            .ask(Method::GET, "/console/assets/app-0000.js")
            .await;
        assert_eq!(gone.status(), StatusCode::NOT_FOUND);

        let secret = console.0.parent().unwrap().join("atom-secret");
        std::fs::write(&secret, "secret").unwrap();
        for path in ["/console/../atom-secret", "/console/%2e%2e/atom-secret"] {
            let away = console.ask(Method::GET, path).await;
            assert_ne!(text(away).await, "secret", "{path}");
        }
        std::fs::remove_file(secret).unwrap();

        let write = console.ask(Method::POST, "/console/tenants").await;
        assert_eq!(write.status(), StatusCode::METHOD_NOT_ALLOWED);
    }

    #[tokio::test]
    async fn the_api_answers_as_it_does_without_a_console() {
        let console = Console::new();
        for path in ["/nothing-here", "/tenants/a/b/c", "/health/live"] {
            let without = ask(AppState::for_tests_without_database(), Method::GET, path).await;
            let with = console.ask(Method::GET, path).await;
            assert_eq!(with.status(), without.status(), "{path}");
            assert!(!with.headers().contains_key(header::CONTENT_SECURITY_POLICY));
        }
        let off = AppState::for_tests_without_database();
        let console = ask(off, Method::GET, "/console/").await;
        assert_eq!(console.status(), StatusCode::NOT_FOUND);
    }
}
