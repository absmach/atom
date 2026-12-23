//! Studio's pages: built into the program with `embed`, as release builds
//! are, or read from a folder: `ATOM_STUDIO_DIR`, which wins, next to an
//! installed program, or this repository's build. Pages of another Proton
//! than this server are not served: half of a page that expects other answers
//! is worse than a page that says why there is none.

use axum::http::{header, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Router;
use std::path::{Path, PathBuf};
use tower_http::services::{ServeDir, ServeFile};

static EMBEDDED: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/pages.rs"));

/// This server's version, which its pages must have too.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What answers every address outside `/api`.
pub fn router() -> Router {
    if std::env::var_os("ATOM_STUDIO_DIR").is_none() && !EMBEDDED.is_empty() {
        return Router::new().fallback(embedded);
    }
    let dir = folder();
    match check(&dir) {
        Ok(()) => {
            let index = ServeFile::new(dir.join("index.html"));
            Router::new().fallback_service(ServeDir::new(&dir).fallback(index))
        }
        Err(why) => Router::new().fallback(move || async move { refused(&why) }),
    }
}

fn folder() -> PathBuf {
    proton_engine::shared::folder(
        "ATOM_STUDIO_DIR",
        "studio",
        "apps/studio/dist",
        "index.html",
    )
}

/// The version a page says it is, from the tag its build put in.
pub fn version_of(index: &str) -> Option<&str> {
    let rest = index.split("name=\"proton-version\" content=\"").nth(1)?;
    rest.split('"').next()
}

/// Whether the pages in `dir` are this server's.
pub fn check(dir: &Path) -> Result<(), String> {
    let Ok(index) = std::fs::read_to_string(dir.join("index.html")) else {
        return Err(format!(
            "There are no Studio pages in {}. Build them with `pnpm --filter atom-studio-web build`, \
             or name their folder in ATOM_STUDIO_DIR.",
            dir.display()
        ));
    };
    match version_of(&index) {
        Some(v) if v == VERSION => Ok(()),
        theirs => Err(format!(
            "Studio's pages in {} are of Proton {}, and this is Proton {VERSION}. \
             Install Proton again, or build the pages with `pnpm --filter atom-studio-web build`.",
            dir.display(),
            theirs.unwrap_or("of no known version")
        )),
    }
}

fn refused(why: &str) -> Response {
    let text = why.replace('&', "&amp;").replace('<', "&lt;");
    let page = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>Atom Studio</title>\
         <body style=\"font:15px system-ui;margin:3rem;max-width:40rem\">\
         <h1>Studio cannot open</h1><p>{text}</p>"
    );
    let html = [(header::CONTENT_TYPE, "text/html; charset=utf-8")];
    (StatusCode::SERVICE_UNAVAILABLE, html, page).into_response()
}

async fn embedded(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let found = EMBEDDED.iter().find(|(name, _)| *name == path);
    let (name, bytes) = match found {
        Some(page) => *page,
        // What has no file of its own is a route of the page: the page.
        None if path.starts_with("assets/") => return StatusCode::NOT_FOUND.into_response(),
        None => *EMBEDDED
            .iter()
            .find(|(name, _)| *name == "index.html")
            .expect("the pages have an index"),
    };
    // The build names its assets by their hash: they never change.
    let cache = if name.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let headers = [
        (header::CONTENT_TYPE, HeaderValue::from_static(kind(name))),
        (header::CACHE_CONTROL, HeaderValue::from_static(cache)),
    ];
    (headers, bytes).into_response()
}

fn kind(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_of_another_proton_or_none_are_refused() {
        let dir = std::env::temp_dir().join(format!("proton-pages-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let none = check(&dir).unwrap_err();
        assert!(none.contains("no Studio pages"), "{none}");

        let page = |v: &str| {
            format!("<html><head>\n<meta name=\"proton-version\" content=\"{v}\" /></head></html>")
        };
        std::fs::write(dir.join("index.html"), page("0.0.1")).unwrap();
        let other = check(&dir).unwrap_err();
        assert!(
            other.contains("0.0.1") && other.contains(VERSION),
            "{other}"
        );

        std::fs::write(dir.join("index.html"), "<html><head></head></html>").unwrap();
        assert!(check(&dir).unwrap_err().contains("of no known version"));

        std::fs::write(dir.join("index.html"), page(VERSION)).unwrap();
        assert_eq!(check(&dir), Ok(()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_refusal_is_a_page_that_says_why() {
        let r = refused("pages <old> & gone");
        assert_eq!(r.status(), StatusCode::SERVICE_UNAVAILABLE);
    }
}
