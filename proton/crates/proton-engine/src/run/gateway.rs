//! One address for the app's UI and Atom, as a web server gives them in
//! production: Atom under `/atom/`, everything else from the UI's own server.
//! Sign-in is Atom's cookie, so the UI never holds a token. For development
//! it also signs in anyone in the project's database, at `/__proton/as/<who>`.
//!
//! A second one is for the canvas, at `127.0.0.1`, the same site as Studio so
//! that its frames get their cookies. It renames Atom's, so that signing in
//! there signs nobody out of the console, and gives each page the canvas's
//! half (`packages/canvas/src/page/`).
//!
//! Both are HTTP/1.1 on one thread of their own: connections are kept, a
//! connection to each server is kept for the next request, and answers go on
//! as they come, but for the canvas's pages, the UI's own modules and React's
//! runtime, which it changes and so reads whole, up to [`WHOLE`].

use super::database::PASSWORD;
use super::http;
use super::process::Port;
use anyhow::{bail, Context as _, Result};
use base64::Engine as _;
use bytes::Bytes;
use http_body_util::{combinators::BoxBody, BodyExt, Empty, Full, Limited};
use hyper::body::{Body as _, Incoming};
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::{Request, Response, StatusCode, Version};
use hyper_util::client::legacy::{connect::HttpConnector, Client, Error as ClientError};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use serde_json::json;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

const SIGN_IN: &str = "/__proton/as/";
const PAGE: &str = "/__proton/canvas/index.js";
/// The page's half of the canvas, by where it is served.
const HALF: [(&str, &str); 8] = [
    (
        PAGE,
        include_str!("../../../../../packages/canvas/src/page/index.js"),
    ),
    (
        "/__proton/canvas/core.js",
        include_str!("../../../../../packages/canvas/src/page/core.js"),
    ),
    (
        "/__proton/canvas/drafts.js",
        include_str!("../../../../../packages/canvas/src/page/drafts.js"),
    ),
    (
        "/__proton/canvas/hand.js",
        include_str!("../../../../../packages/canvas/src/page/hand.js"),
    ),
    (
        "/__proton/canvas/picture.js",
        include_str!("../../../../../packages/canvas/src/page/picture.js"),
    ),
    (
        "/__proton/canvas/snapshot.js",
        include_str!("../../../../../packages/canvas/src/page/snapshot.js"),
    ),
    (
        "/__proton/canvas/react.js",
        include_str!("../../../../../packages/canvas/src/page/react.js"),
    ),
    (
        "/__proton/canvas/vite.js",
        include_str!("../../../../../packages/canvas/src/page/vite.js"),
    ),
];
/// What Atom's cookies are called behind the canvas's gateway.
const CANVAS: &str = "canvas_";
/// The most of an answer the canvas's gateway reads whole to change it.
const WHOLE: usize = 32 * 1024 * 1024;

type Body = BoxBody<Bytes, hyper::Error>;

pub struct Gateway {
    pub port: u16,
    stop: Option<oneshot::Sender<()>>,
    /// For the canvas: what its pages' half answers to.
    pub token: Option<String>,
}

struct Ports {
    own: u16,
    atom: Port,
    ui: Port,
    canvas: Option<Canvas>,
    client: Client<HttpConnector, Incoming>,
    /// One that keeps no connection, to ask again on a new one.
    again: Client<HttpConnector, Empty<Bytes>>,
}

struct Canvas {
    token: String,
    /// The UI's folder, as file names in marks begin.
    root: String,
}

impl Gateway {
    pub fn start(atom: impl Into<Port>, ui: impl Into<Port>) -> Result<Self> {
        Self::listen(atom.into(), ui.into(), None)
    }

    /// The canvas's: `root` is the folder of the UI's source.
    pub fn canvas(
        atom: impl Into<Port>,
        ui: impl Into<Port>,
        root: &std::path::Path,
    ) -> Result<Self> {
        let mut token = [0u8; 16];
        getrandom::fill(&mut token).map_err(|e| anyhow::anyhow!("{e}"))?;
        let token: String = token.iter().map(|b| format!("{b:02x}")).collect();
        let root = format!("{}/", root.display());
        Self::listen(atom.into(), ui.into(), Some(Canvas { token, root }))
    }

    fn listen(atom: Port, ui: Port, canvas: Option<Canvas>) -> Result<Self> {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let token = canvas.as_ref().map(|c| c.token.clone());
        let (stop, stopped) = oneshot::channel();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("proton-gateway")
            .build()?;
        std::thread::Builder::new()
            .name("proton-gateway".into())
            .spawn(move || {
                runtime.block_on(async move {
                    let Ok(listener) = TcpListener::from_std(listener) else {
                        return;
                    };
                    let mut connector = HttpConnector::new();
                    connector.set_nodelay(true);
                    let client = Client::builder(TokioExecutor::new())
                        .pool_idle_timeout(Duration::from_secs(30))
                        .build(connector.clone());
                    let again = Client::builder(TokioExecutor::new())
                        .pool_max_idle_per_host(0)
                        .build(connector);
                    let ports = Arc::new(Ports {
                        own: port,
                        atom,
                        ui,
                        canvas,
                        client,
                        again,
                    });
                    tokio::select! {
                        () = accept(listener, ports) => {}
                        _ = stopped => {}
                    }
                });
                // Dropping the runtime ends every connection it still has.
            })?;
        Ok(Self {
            port,
            stop: Some(stop),
            token,
        })
    }

    /// `localhost`, where the console is on `127.0.0.1`: browsers keep their
    /// cookies apart, so signing in to one does not sign out of the other.
    pub fn address(&self) -> String {
        match self.token {
            Some(_) => format!("http://127.0.0.1:{}", self.port),
            None => format!("http://localhost:{}", self.port),
        }
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

async fn accept(listener: TcpListener, ports: Arc<Ports>) {
    loop {
        let Ok((client, _)) = listener.accept().await else {
            continue;
        };
        let _ = client.set_nodelay(true);
        let ports = ports.clone();
        tokio::spawn(async move {
            let serve = hyper::service::service_fn(move |req| {
                let ports = ports.clone();
                async move { Ok::<_, std::convert::Infallible>(answer(req, &ports).await) }
            });
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(30))
                .serve_connection(TokioIo::new(client), serve)
                .with_upgrades()
                .await;
        });
    }
}

/// The address that signs `who` in and goes on to `to`, a path of the UI.
pub fn sign_in_url(gateway: &str, who: &str, to: &str) -> String {
    let (who, to) = (super::console::escape(who), super::console::escape(to));
    format!("{gateway}{SIGN_IN}{who}?to={to}")
}

fn full(bytes: impl Into<Bytes>) -> Body {
    Full::new(bytes.into()).map_err(|n| match n {}).boxed()
}

fn say(status: StatusCode, text: impl Into<String>) -> Response<Body> {
    let mut out = Response::new(full(text.into()));
    *out.status_mut() = status;
    let kind = HeaderValue::from_static("text/plain; charset=utf-8");
    out.headers_mut().insert(header::CONTENT_TYPE, kind);
    out
}

fn text(headers: &HeaderMap, name: HeaderName) -> Option<&str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

async fn answer(mut req: Request<Incoming>, ports: &Ports) -> Response<Body> {
    // Another site's name for this machine must not reach the app.
    let own = [
        format!("localhost:{}", ports.own),
        format!("127.0.0.1:{}", ports.own),
    ];
    let host = text(req.headers(), header::HOST);
    if !host.is_some_and(|h| own.iter().any(|o| o == h)) {
        return say(StatusCode::FORBIDDEN, format!("This is http://{}.", own[0]));
    }
    let at = req
        .uri()
        .path_and_query()
        .map_or("/", |p| p.as_str())
        .to_string();
    let half = HALF
        .iter()
        .find(|(served, _)| at.split('?').next() == Some(*served));
    if let (Some((_, half)), true) = (half, ports.canvas.is_some()) {
        let mut out = Response::new(full(*half));
        let h = out.headers_mut();
        h.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/javascript"),
        );
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        return out;
    }
    if let Some(who) = at.strip_prefix(SIGN_IN) {
        let (who, atom) = (who.to_string(), ports.atom.get());
        let signed = tokio::task::spawn_blocking(move || sign_in(&who, atom)).await;
        return match signed.map_err(anyhow::Error::from).and_then(|s| s) {
            Ok((cookies, to)) => {
                let mut out = say(StatusCode::SEE_OTHER, "");
                let h = out.headers_mut();
                if let Ok(to) = HeaderValue::from_str(&to) {
                    h.insert(header::LOCATION, to);
                }
                for c in cookies {
                    let c = match ports.canvas {
                        Some(_) => format!("{CANVAS}{c}"),
                        None => c,
                    };
                    if let Ok(c) = HeaderValue::from_str(&c) {
                        h.append(header::SET_COOKIE, c);
                    }
                }
                out
            }
            Err(e) => say(StatusCode::BAD_GATEWAY, format!("{e:#}")),
        };
    }
    let (port, path) = match at.strip_prefix("/atom") {
        Some("") => (ports.atom.get(), "/".to_string()),
        Some(p) if p.starts_with('/') => (ports.atom.get(), p.to_string()),
        _ => (ports.ui.get(), at.clone()),
    };
    let Ok(uri) = format!("http://127.0.0.1:{port}{path}").parse() else {
        return say(StatusCode::BAD_REQUEST, "not an address");
    };
    *req.uri_mut() = uri;
    let canvas = ports.canvas.as_ref();
    if canvas.is_some() {
        let h = req.headers_mut();
        let cookies: Vec<_> = h
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .map(own_cookies)
            .filter(|c| !c.is_empty())
            .collect();
        h.remove(header::COOKIE);
        if let Ok(v) = HeaderValue::from_str(&cookies.join("; ")) {
            if !cookies.is_empty() {
                h.insert(header::COOKIE, v);
            }
        }
        // Answers it may change come as they are, not packed.
        h.remove(header::ACCEPT_ENCODING);
    }
    if req.headers().contains_key(header::UPGRADE) {
        return upgrade(req, port, &path, canvas.is_some()).await;
    }
    // How the caller keeps its connection says nothing of the app's.
    *req.version_mut() = Version::HTTP_11;
    req.headers_mut().remove(header::CONNECTION);
    let get = req.method() == hyper::Method::GET;
    let Ok(mut out) = send(ports, req).await else {
        let says = "The app is not up yet. Studio's Run tab, or `proton run`, says why.";
        return say(StatusCode::BAD_GATEWAY, says);
    };
    if let Some(c) = canvas {
        rename(out.headers_mut());
        if get {
            return changed(out, &path, c).await;
        }
    }
    out.map(BodyExt::boxed)
}

/// Atom's cookies, as the canvas's site keeps them.
fn rename(headers: &mut HeaderMap) {
    let set: Vec<HeaderValue> = headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| HeaderValue::from_str(&format!("{CANVAS}{}", v.to_str().ok()?)).ok())
        .collect();
    if set.is_empty() {
        return;
    }
    headers.remove(header::SET_COOKIE);
    for v in set {
        headers.append(header::SET_COOKIE, v);
    }
}

/// Ask the app. A server closes a connection that was idle for a while, maybe
/// as the next request goes out on it. What only reads is then asked once
/// more; anything else may have been done already.
async fn send(ports: &Ports, req: Request<Incoming>) -> Result<Response<Incoming>, ClientError> {
    let reads = req.method().is_safe() && req.body().is_end_stream();
    let copy = reads.then(|| {
        let mut copy = Request::new(Empty::new());
        *copy.method_mut() = req.method().clone();
        *copy.uri_mut() = req.uri().clone();
        *copy.headers_mut() = req.headers().clone();
        copy
    });
    match (ports.client.request(req).await, copy) {
        (Err(e), Some(copy)) if !e.is_connect() => ports.again.request(copy).await,
        (out, _) => out,
    }
}

/// Which text of a file it is: as `versionOf` in the canvas's `jsx/edit.js`,
/// which compares it with what the file says as it is changed.
fn version(text: &str) -> String {
    let hash = (text.bytes()).fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    format!("{}-{hash:x}", text.len())
}

/// A module of the UI, whose elements say which text of its file they are of.
/// The text is the one Vite made it from, which it keeps in the module's map:
/// the file itself may have changed since. `None` when it says neither.
fn versioned(module: &str) -> Option<String> {
    const FILE: &str = "_jsxFileName = \"";
    const MAP: &str = "sourceMappingURL=data:application/json;base64,";
    let from = module.find(FILE)? + FILE.len();
    let end = from + module[from..].find('"')?;
    let map = &module[module.rfind(MAP)? + MAP.len()..];
    let map = map.split_whitespace().next()?;
    let map = base64::engine::general_purpose::STANDARD.decode(map).ok()?;
    let map: serde_json::Value = serde_json::from_slice(&map).ok()?;
    let text = map["sourcesContent"][0].as_str()?;
    let (start, rest) = module.split_at(end);
    Some(format!("{start}?v={}{rest}", version(text)))
}

/// An answer to the canvas: pages get its half, React's runtime marks what it
/// makes, and the UI's modules say what they were made from. Anything else
/// goes on as it comes.
async fn changed(out: Response<Incoming>, path: &str, c: &Canvas) -> Response<Body> {
    let headers = out.headers();
    let html = text(headers, header::CONTENT_TYPE).is_some_and(|t| t.contains("text/html"));
    let runtime = path.contains("jsx-dev-runtime");
    let file = path.split('?').next().unwrap_or_default();
    let own = file.ends_with(".tsx") || file.ends_with(".jsx");
    let packed = headers.contains_key(header::CONTENT_ENCODING);
    if !(html || runtime || own) || packed {
        return out.map(BodyExt::boxed);
    }
    let (mut parts, body) = out.into_parts();
    let Ok(all) = Limited::new(body, WHOLE).collect().await else {
        return say(
            StatusCode::BAD_GATEWAY,
            "The answer is too big to show on the canvas.",
        );
    };
    let text = String::from_utf8_lossy(&all.to_bytes()).into_owned();
    let body = if html {
        let script = format!(
            "<script type=\"module\" src=\"{PAGE}\" data-atom-canvas data-token=\"{}\" data-root=\"{}\"></script>",
            c.token,
            c.root.replace('"', "&quot;")
        );
        let at = text.find("<head>").map_or(0, |i| i + "<head>".len());
        format!("{}{script}{}", &text[..at], &text[at..])
    } else if own {
        versioned(&text).unwrap_or(text)
    } else if let Some(i) = text.rfind("export default ") {
        // Vite gives the runtime as `export default <the CommonJS module>`.
        let (start, rest) = text.split_at(i);
        let made = rest["export default ".len()..]
            .trim_end()
            .trim_end_matches(';');
        format!(
            "{start}const __atom = {made};\nexport default (globalThis.__atomCanvasMarks?.(__atom) ?? __atom);\n"
        )
    } else {
        text
    };
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.remove(header::TRANSFER_ENCODING);
    Response::from_parts(parts, full(body))
}

/// A web socket, or another protocol the request changes to: once the
/// server agrees, the two connections are joined.
async fn upgrade(
    mut req: Request<Incoming>,
    port: u16,
    path: &str,
    canvas: bool,
) -> Response<Body> {
    let down = "The app is not up yet. Studio's Run tab, or `proton run`, says why.";
    let Ok(path) = path.parse() else {
        return say(StatusCode::BAD_REQUEST, "not an address");
    };
    *req.uri_mut() = path;
    let Ok(server) = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await else {
        return say(StatusCode::BAD_GATEWAY, down);
    };
    let Ok((mut send, conn)) = hyper::client::conn::http1::handshake(TokioIo::new(server)).await
    else {
        return say(StatusCode::BAD_GATEWAY, down);
    };
    tokio::spawn(conn.with_upgrades());
    let client_side = hyper::upgrade::on(&mut req);
    let Ok(mut out) = send.send_request(req).await else {
        return say(StatusCode::BAD_GATEWAY, down);
    };
    if canvas {
        rename(out.headers_mut());
    }
    if out.status() == StatusCode::SWITCHING_PROTOCOLS {
        let server_side = hyper::upgrade::on(&mut out);
        tokio::spawn(async move {
            if let (Ok(a), Ok(b)) = (client_side.await, server_side.await) {
                let (mut a, mut b) = (TokioIo::new(a), TokioIo::new(b));
                let _ = tokio::io::copy_bidirectional(&mut a, &mut b).await;
            }
        });
    }
    out.map(BodyExt::boxed)
}

/// The cookies a request has, by the names Atom gave them.
fn own_cookies(header: &str) -> String {
    let all = header.split(';').map(str::trim);
    let own = all.filter_map(|c| c.strip_prefix(CANVAS));
    own.collect::<Vec<_>>().join("; ")
}

/// Sign in to Atom as `rest` of the address says: the cookies, and where
/// to go.
fn sign_in(rest: &str, atom: u16) -> Result<(Vec<String>, String)> {
    let (who, to) = rest.split_once("?to=").unwrap_or((rest, "/"));
    let (who, to) = (unescape(who)?, unescape(to)?);
    // Only to the UI itself.
    let to = if to.starts_with('/') && !to.starts_with("//") && !to.contains(['\r', '\n', '\\']) {
        to
    } else {
        "/".into()
    };
    let body = json!({ "identifier": who, "secret": PASSWORD }).to_string();
    let json = [("Content-Type", "application/json")];
    let a = http::ask(atom, "POST", "/auth/login", &json, &body)?;
    let cookies: Vec<String> = a.header("set-cookie").map(str::to_string).collect();
    if cookies.is_empty() {
        bail!("{who} cannot sign in: {}", a.body);
    }
    Ok((cookies, to))
}

fn unescape(s: &str) -> Result<String> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = s.get(i + 1..i + 3).context("a broken address")?;
            out.push(u8::from_str_radix(hex, 16)?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    Ok(String::from_utf8(out)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};

    /// A request's method, path and headers, or none at the end. For an
    /// answer, its version and status.
    fn head(from: &mut BufReader<TcpStream>) -> Option<(String, String, Vec<String>)> {
        let mut first = String::new();
        from.read_line(&mut first).ok().filter(|n| *n > 0)?;
        let mut parts = first.split(' ');
        let (method, path) = (parts.next()?.to_string(), parts.next()?.to_string());
        let version = parts.next().unwrap_or_default().trim();
        let mut headers = vec![format!("version: {version}")];
        loop {
            let mut line = String::new();
            from.read_line(&mut line).ok()?;
            let line = line.trim_end().to_string();
            if line.is_empty() {
                return Some((method, path, headers));
            }
            headers.push(line);
        }
    }

    /// A server that keeps each connection and runs `answer` on each request
    /// it has, with the connection to write to.
    fn server(
        answer: impl Fn(&str, &str, &[String], &mut TcpStream) + Send + Sync + 'static,
    ) -> u16 {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        let answer = Arc::new(answer);
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let answer = answer.clone();
                std::thread::spawn(move || {
                    let mut out = s.try_clone().unwrap();
                    let mut from = BufReader::new(s);
                    while let Some((m, p, h)) = head(&mut from) {
                        let length = h.iter().find_map(|h| {
                            let h = h.to_lowercase();
                            h.strip_prefix("content-length:")?.trim().parse().ok()
                        });
                        let mut body = vec![0; length.unwrap_or(0)];
                        if from.read_exact(&mut body).is_err() {
                            break;
                        }
                        answer(&m, &p, &h, &mut out);
                        // HTTP/1.0 ends its connection.
                        let close = ["connection: close", "version: HTTP/1.0"];
                        if h.iter()
                            .any(|h| close.iter().any(|c| h.eq_ignore_ascii_case(c)))
                        {
                            break;
                        }
                    }
                });
            }
        });
        port
    }

    /// One that answers every request with its own name, the request and the
    /// cookies it was sent.
    fn echo(name: &'static str, headers: &'static str) -> u16 {
        server(move |m, p, h, s| {
            let cookie = h.iter().find(|h| h.to_lowercase().starts_with("cookie:"));
            let cookie = cookie.map_or(String::new(), |c| format!(" [{}]", c[7..].trim()));
            let body = format!("{name} {m} {p}{cookie}");
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\n{headers}Content-Length: {}\r\n\r\n{body}",
                body.len()
            );
        })
    }

    fn connect(port: u16) -> TcpStream {
        let s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s
    }

    #[test]
    fn one_address_for_the_ui_and_atom() {
        let atom = echo(
            "atom",
            "Set-Cookie: atom_token=t; HttpOnly\r\nSet-Cookie: atom_refresh=r; HttpOnly\r\n",
        );
        let g = Gateway::start(atom, echo("ui", "")).unwrap();
        let get = |path: &str| http::ask(g.port, "GET", path, &[], "").unwrap();
        assert_eq!(get("/orders?x=1").body, "ui GET /orders?x=1");
        assert_eq!(get("/atom/app/list").body, "atom GET /app/list");
        assert_eq!(get("/atom").body, "atom GET /");
        assert_eq!(get("/atomic").body, "ui GET /atomic");

        let url = sign_in_url("", "Ana & Žo", "/orders?tenant=1");
        let a = get(&url);
        assert_eq!(a.status, 303, "{}", a.body);
        assert_eq!(a.header("location").next(), Some("/orders?tenant=1"));
        let cookies: Vec<_> = a.header("set-cookie").collect();
        assert_eq!(
            cookies,
            ["atom_token=t; HttpOnly", "atom_refresh=r; HttpOnly"]
        );
        for away in ["//evil.test", "https://evil.test", "/\\evil.test"] {
            let a = get(&sign_in_url("", "Ana", away));
            assert_eq!(a.header("location").next(), Some("/"), "{away}");
        }
    }

    #[test]
    fn another_name_for_this_machine_is_refused() {
        let g = Gateway::start(echo("atom", ""), echo("ui", "")).unwrap();
        let mut s = connect(g.port);
        write!(
            s,
            "GET / HTTP/1.1\r\nHost: evil.test:{}\r\nConnection: close\r\n\r\n",
            g.port
        )
        .unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
        let mut s = connect(g.port);
        write!(s, "GET / HTTP/1.1\r\nConnection: close\r\n\r\n").unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 403"), "no host: {answer}");
    }

    #[test]
    fn a_server_that_is_down_is_said() {
        let closed = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = closed.local_addr().unwrap().port();
        drop(closed);
        let g = Gateway::start(port, port).unwrap();
        let a = http::ask(g.port, "GET", "/", &[], "").unwrap();
        assert_eq!(a.status, 502);
        assert!(a.body.contains("not up yet"), "{}", a.body);
    }

    #[test]
    fn requests_share_a_connection() {
        let g = Gateway::start(echo("atom", ""), echo("ui", "")).unwrap();
        let mut s = connect(g.port);
        let mut from = BufReader::new(s.try_clone().unwrap());
        for path in ["/a", "/atom/b", "/c"] {
            write!(
                s,
                "GET {path} HTTP/1.1\r\nHost: localhost:{}\r\n\r\n",
                g.port
            )
            .unwrap();
            let (status, _, headers) = head(&mut from).unwrap();
            assert_eq!(status, "HTTP/1.1");
            let length = headers
                .iter()
                .find_map(|h| {
                    h.to_lowercase()
                        .strip_prefix("content-length: ")
                        .map(str::to_string)
                })
                .unwrap();
            let mut body = vec![0; length.parse().unwrap()];
            from.read_exact(&mut body).unwrap();
            assert!(String::from_utf8(body)
                .unwrap()
                .ends_with(&format!("GET {}", path.trim_start_matches("/atom"))));
        }
    }

    /// An answer that never ends, as an event stream: what came goes on.
    #[test]
    fn an_endless_answer_goes_on_as_it_comes() {
        let ui = server(|_, _, _, s| {
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n");
            let _ = write!(s, "6\r\nfirst\n\r\n");
            let _ = s.flush();
            std::thread::sleep(Duration::from_secs(30));
        });
        for g in [
            Gateway::start(ui, ui).unwrap(),
            Gateway::canvas(ui, ui, std::path::Path::new("/app/ui")).unwrap(),
        ] {
            let mut s = connect(g.port);
            write!(
                s,
                "GET /events HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n",
                g.port
            )
            .unwrap();
            let mut seen = String::new();
            let mut part = [0; 1024];
            while !seen.contains("first") {
                let n = s.read(&mut part).expect("the first event, before the end");
                assert!(n > 0, "ended: {seen}");
                seen.push_str(&String::from_utf8_lossy(&part[..n]));
            }
        }
    }

    #[test]
    fn what_only_reads_is_asked_again_when_a_kept_connection_closed() {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let ui = l.local_addr().unwrap().port();
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let heard = asked.clone();
        // Each connection answers once, and closes on the next request.
        std::thread::spawn(move || {
            for (n, mut s) in l.incoming().flatten().enumerate() {
                let heard = heard.clone();
                std::thread::spawn(move || {
                    let mut from = BufReader::new(s.try_clone().unwrap());
                    for answers in [true, false] {
                        let Some((m, _, _)) = head(&mut from) else {
                            return;
                        };
                        heard.lock().unwrap().push(format!("{m} {n}"));
                        if answers {
                            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
                        }
                    }
                });
            }
        });
        let g = Gateway::start(ui, ui).unwrap();
        let ask = |m: &str| http::ask(g.port, m, "/", &[], "").unwrap().body;
        assert_eq!(ask("GET"), "ok");
        assert_eq!(ask("GET"), "ok");
        assert_eq!(*asked.lock().unwrap(), ["GET 0", "GET 0", "GET 1"]);
        // What may change something is not sent twice.
        assert_eq!(ask("POST"), "ok");
        assert!(ask("POST").contains("not up yet"));
        let all = asked.lock().unwrap().join(", ");
        assert_eq!(all, "GET 0, GET 0, GET 1, POST 2, POST 2");
    }

    #[test]
    fn a_web_socket_joins_both_sides() {
        let ui = server(|_, _, h, s| {
            assert!(
                h.iter()
                    .any(|h| h.eq_ignore_ascii_case("upgrade: websocket")),
                "{h:?}"
            );
            let _ = write!(s, "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n");
            let mut part = [0; 64];
            while let Ok(n) = s.read(&mut part) {
                if n == 0 || s.write_all(&part[..n]).is_err() {
                    break;
                }
            }
        });
        let g = Gateway::canvas(ui, ui, std::path::Path::new("/app/ui")).unwrap();
        let mut s = connect(g.port);
        write!(s, "GET /hmr HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n", g.port).unwrap();
        let mut from = BufReader::new(s.try_clone().unwrap());
        let (_, status, _) = head(&mut from).unwrap();
        assert_eq!(status, "101");
        s.write_all(b"ping").unwrap();
        let mut back = [0; 4];
        from.read_exact(&mut back).unwrap();
        assert_eq!(&back, b"ping");
    }

    #[test]
    fn the_canvas_marks_its_pages_and_renames_atoms_cookies() {
        let ui = server(|_, p, h, s| {
            let packed = h
                .iter()
                .any(|h| h.to_lowercase().starts_with("accept-encoding"));
            assert!(!packed, "the canvas asks for answers it can change");
            let (kind, body) = match p {
                "/" => (
                    "text/html",
                    "<html><head><title>x</title></head></html>".to_string(),
                ),
                _ => (
                    "text/javascript",
                    "var m = {};\nexport default m;\n".to_string(),
                ),
            };
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
        });
        let atom = echo("atom", "Set-Cookie: atom_token=t; HttpOnly\r\n");
        let g = Gateway::canvas(atom, ui, std::path::Path::new("/app/\"ui")).unwrap();
        let token = g.token.clone().unwrap();
        let gzip = [("Accept-Encoding", "gzip")];
        let page = http::ask(g.port, "GET", "/", &gzip, "").unwrap();
        assert!(page.body.starts_with(&format!(
            "<html><head><script type=\"module\" src=\"{PAGE}\" data-atom-canvas data-token=\"{token}\" data-root=\"/app/&quot;ui/\"></script><title>"
        )), "{}", page.body);
        assert_eq!(
            page.header("content-length").next(),
            Some(page.body.len().to_string().as_str())
        );
        let runtime = http::ask(
            g.port,
            "GET",
            "/node_modules/.vite/deps/react_jsx-dev-runtime.js",
            &[],
            "",
        )
        .unwrap();
        assert!(runtime.body.ends_with("const __atom = m;\nexport default (globalThis.__atomCanvasMarks?.(__atom) ?? __atom);\n"), "{}", runtime.body);
        let other = http::ask(g.port, "GET", "/src/app.js", &[], "").unwrap();
        assert_eq!(other.body, "var m = {};\nexport default m;\n");
        let half = http::ask(g.port, "GET", PAGE, &[], "").unwrap();
        assert!(half.body.contains("start("));
        // Each file it asks for beside it is served too.
        for (at, file) in HALF {
            for line in file.lines().filter(|l| l.starts_with("import ")) {
                let name = line.split("\"./").nth(1).unwrap().trim_end_matches("\";");
                let at = format!("{}{name}", &at[..at.rfind('/').unwrap() + 1]);
                let beside = http::ask(g.port, "GET", &at, &[], "").unwrap();
                assert!(beside.body.contains("export "), "{at}");
            }
        }

        // Atom sees its own names, and only its own; the canvas keeps others.
        let cookie = [("Cookie", "atom_token=console; canvas_atom_token=c; theme=x")];
        let a = http::ask(g.port, "GET", "/atom/me", &cookie, "").unwrap();
        assert_eq!(a.body, "atom GET /me [atom_token=c]");
        assert_eq!(
            a.header("set-cookie").collect::<Vec<_>>(),
            ["canvas_atom_token=t; HttpOnly"]
        );
        let a = http::ask(g.port, "POST", "/atom/me", &cookie, "{}").unwrap();
        assert_eq!(
            a.header("set-cookie").collect::<Vec<_>>(),
            ["canvas_atom_token=t; HttpOnly"]
        );
        let none = http::ask(g.port, "GET", "/atom/me", &[("Cookie", "theme=x")], "").unwrap();
        assert_eq!(none.body, "atom GET /me");
    }

    #[test]
    fn a_module_says_which_text_of_its_file_it_was_made_from() {
        // As `versionOf` in the canvas's `jsx/edit.test.ts`.
        assert_eq!(version("caf\u{e9}\n"), "6-ff2f5979");
        let map = json!({ "sources": ["app.tsx"], "sourcesContent": ["caf\u{e9}\n"] });
        let map = base64::engine::general_purpose::STANDARD.encode(map.to_string());
        let made = |file: &str, map: &str| {
            format!(
                "import x from \"y\";\nvar _jsxFileName = \"{file}\";\n_jsxDEV(\"p\");\n\
                 //# sourceMappingURL=data:application/json;base64,{map}\n"
            )
        };
        let file = "/app/ui/src/app.tsx";
        assert_eq!(
            versioned(&made(file, &map)),
            Some(made(&format!("{file}?v=6-ff2f5979"), &map))
        );
        // One that draws nothing, or whose map does not say, is as it was.
        assert_eq!(versioned("export const a = 1;\n"), None);
        assert_eq!(versioned(&made(file, "e30=")), None);
        assert_eq!(versioned(&made(file, "?")), None);
    }

    /// How long 400 small answers take through the canvas's gateway, one
    /// after another and 12 at a time, as a board's cold load asks.
    #[test]
    #[ignore = "a measure, not a check"]
    fn bench_small_answers() {
        let ui = echo("ui", "Content-Type: text/javascript\r\n");
        let g = Gateway::canvas(echo("atom", ""), ui, std::path::Path::new("/x")).unwrap();
        let port = g.port;
        let t = std::time::Instant::now();
        for i in 0..400 {
            http::ask(port, "GET", &format!("/m{i}.js"), &[], "").unwrap();
        }
        let one = t.elapsed();
        let t = std::time::Instant::now();
        let all: Vec<_> = (0..12)
            .map(|k| {
                std::thread::spawn(move || {
                    for i in 0..400 / 12 {
                        http::ask(port, "GET", &format!("/m{k}-{i}.js"), &[], "").unwrap();
                    }
                })
            })
            .collect();
        all.into_iter().for_each(|t| t.join().unwrap());
        eprintln!(
            "BENCH one at a time {one:?}, 12 at a time {:?}",
            t.elapsed()
        );
    }
}
