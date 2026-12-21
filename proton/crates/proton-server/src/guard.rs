//! Who may call: this machine's own Studio. Any page in a browser can send a
//! request to 127.0.0.1, so every call says a token that only the address
//! Studio was opened with holds, and names this server as its host and, where
//! it comes from a page, as the page's origin.

use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use std::net::SocketAddr;
use std::sync::Arc;

/// The WebSocket subprotocol a token is said in, as a browser cannot give a
/// socket headers.
pub const PROTOCOL: &str = "proton.token.";

pub struct Guard {
    pub token: String,
    pub addr: SocketAddr,
}

pub fn token() -> anyhow::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

impl Guard {
    /// Whether a request asks for this server by its own name: another site's
    /// name may lead here too.
    fn local(&self, headers: &HeaderMap) -> bool {
        let port = self.addr.port();
        let hosts = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
        let text = |name| headers.get(name).map(|v| v.to_str().unwrap_or("?"));
        let host = text(header::HOST).is_some_and(|h| hosts.iter().any(|x| x == h));
        let origin = text(header::ORIGIN).is_none_or(|o| {
            o.strip_prefix("http://")
                .is_some_and(|h| hosts.iter().any(|x| x == h))
        });
        host && origin
    }

    fn known(&self, headers: &HeaderMap) -> bool {
        let text = |name| headers.get(name).and_then(|v| v.to_str().ok());
        let said = text(header::AUTHORIZATION).and_then(|v| v.strip_prefix("Bearer "));
        let said = said.or_else(|| {
            let of = text(header::SEC_WEBSOCKET_PROTOCOL)?;
            of.split(',').find_map(|p| p.trim().strip_prefix(PROTOCOL))
        });
        said.is_some_and(|s| same(s.as_bytes(), self.token.as_bytes()))
    }
}

/// Whether two texts are the same, in a time that does not say how much is.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |d, (a, b)| d | (a ^ b)) == 0
}

pub async fn local(
    State(guard): State<Arc<Guard>>,
    request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    match guard.local(request.headers()) {
        true => Ok(next.run(request).await),
        false => Err(StatusCode::FORBIDDEN),
    }
}

pub async fn known(
    State(guard): State<Arc<Guard>>,
    request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    match guard.known(request.headers()) {
        true => Ok(next.run(request).await),
        false => Err(StatusCode::UNAUTHORIZED),
    }
}
