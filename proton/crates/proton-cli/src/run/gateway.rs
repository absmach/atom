//! One address for the app's UI and Atom, as a web server gives them in
//! production: Atom under `/atom/`, everything else from the UI's own server.
//! Sign-in is Atom's cookie, so the UI never holds a token. For development
//! it also signs in anyone in the project's database, at `/__proton/as/<who>`.
//!
//! A second one is for the canvas, at `127.0.0.1`, the same site as Studio so
//! that its frames get their cookies. It renames Atom's, so that signing in
//! there signs nobody out of the console, and gives each page the canvas's
//! half (`packages/canvas/src/page.js`).

use super::database::PASSWORD;
use super::http;
use anyhow::{bail, Context as _, Result};
use serde_json::json;
use std::io::{Read, Write as _};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

const SIGN_IN: &str = "/__proton/as/";
const PAGE: &str = "/__proton/canvas/page.js";
/// What Atom's cookies are called behind the canvas's gateway.
const CANVAS: &str = "canvas_";
const HEAD: usize = 64 * 1024;

pub struct Gateway {
    pub port: u16,
    stop: Arc<AtomicBool>,
    /// For the canvas: what its pages' half answers to.
    pub token: Option<String>,
}

#[derive(Clone)]
struct Ports {
    own: u16,
    atom: u16,
    ui: u16,
    canvas: Option<Arc<Canvas>>,
}

struct Canvas {
    token: String,
    /// The UI's folder, as file names in marks begin.
    root: String,
}

impl Gateway {
    pub fn start(atom: u16, ui: u16) -> Result<Self> {
        Self::listen(atom, ui, None)
    }

    /// The canvas's: `root` is the folder of the UI's source.
    pub fn canvas(atom: u16, ui: u16, root: &std::path::Path) -> Result<Self> {
        let mut token = [0u8; 16];
        getrandom::fill(&mut token).map_err(|e| anyhow::anyhow!("{e}"))?;
        let token: String = token.iter().map(|b| format!("{b:02x}")).collect();
        let root = format!("{}/", root.display());
        Self::listen(atom, ui, Some(Arc::new(Canvas { token, root })))
    }

    fn listen(atom: u16, ui: u16, canvas: Option<Arc<Canvas>>) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let token = canvas.as_ref().map(|c| c.token.clone());
        let ports = Ports {
            own: port,
            atom,
            ui,
            canvas,
        };
        std::thread::spawn(move || {
            for client in listener.incoming() {
                if stopped.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(client) = client else { continue };
                let ports = ports.clone();
                std::thread::spawn(move || serve(client, ports));
            }
        });
        Ok(Self { port, stop, token })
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
        self.stop.store(true, Ordering::Relaxed);
        // Wake the listener, so that it sees.
        let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port));
    }
}

/// The address that signs `who` in and goes on to `to`, a path of the UI.
pub fn sign_in_url(gateway: &str, who: &str, to: &str) -> String {
    let (who, to) = (super::console::escape(who), super::console::escape(to));
    format!("{gateway}{SIGN_IN}{who}?to={to}")
}

/// A request's first part: its method, path and headers.
struct Head {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    /// What came of the body with it.
    rest: Vec<u8>,
}

impl Head {
    fn read(from: &mut TcpStream) -> Result<Self> {
        let mut all = Vec::new();
        let mut part = [0; 8192];
        let end = loop {
            if let Some(i) = all.windows(4).position(|w| w == b"\r\n\r\n") {
                break i;
            }
            let n = from.read(&mut part)?;
            if n == 0 || all.len() + n > HEAD {
                bail!("not a request");
            }
            all.extend_from_slice(&part[..n]);
        };
        let rest = all.split_off(end + 4);
        let text = String::from_utf8(all)?;
        let mut lines = text.trim_end().split("\r\n");
        let mut first = lines.next().unwrap_or_default().split(' ');
        let (Some(method), Some(path)) = (first.next(), first.next()) else {
            bail!("not a request")
        };
        let headers = lines
            .map(|l| {
                let (k, v) = l.split_once(':').context("not a header")?;
                Ok((k.to_string(), v.trim().to_string()))
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            method: method.into(),
            path: path.into(),
            headers,
            rest,
        })
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|h| h.0.eq_ignore_ascii_case(name))
            .map(|h| h.1.as_str())
    }

    /// The request as it goes on, to `path`: one on this connection only, so
    /// that the next may go elsewhere. A web socket keeps its own.
    fn onward(&self, path: &str, canvas: bool) -> String {
        let socket = self.header("upgrade").is_some();
        let mut out = format!("{} {path} HTTP/1.1\r\n", self.method);
        for (k, v) in &self.headers {
            let v = match k.eq_ignore_ascii_case("cookie") && canvas {
                true => own_cookies(v),
                false => v.clone(),
            };
            if socket || !k.eq_ignore_ascii_case("connection") {
                out.push_str(&format!("{k}: {v}\r\n"));
            }
        }
        if !socket {
            out.push_str("Connection: close\r\n");
        }
        out.push_str("\r\n");
        out
    }
}

fn serve(mut client: TcpStream, ports: Ports) {
    let _ = client.set_read_timeout(Some(Duration::from_secs(30)));
    let Ok(head) = Head::read(&mut client) else {
        return;
    };
    let _ = client.set_read_timeout(None);
    // Another site's name for this machine must not reach the app.
    let own = [
        format!("localhost:{}", ports.own),
        format!("127.0.0.1:{}", ports.own),
    ];
    if !head
        .header("host")
        .is_some_and(|h| own.iter().any(|o| o == h))
    {
        let says = format!("This is http://{}.", own[0]);
        return say(&mut client, "403 Forbidden", &[], &says);
    }
    if ports.canvas.is_some() && head.path.starts_with(PAGE) {
        let page = include_str!("../../../../../packages/canvas/src/page.js");
        let headers = [("Cache-Control", "no-store")];
        return say_as(&mut client, "200 OK", "text/javascript", &headers, page);
    }
    if let Some(who) = head.path.strip_prefix(SIGN_IN) {
        return match sign_in(who, ports.atom) {
            Ok((mut cookies, to)) => {
                if ports.canvas.is_some() {
                    cookies = cookies.iter().map(|c| format!("{CANVAS}{c}")).collect();
                }
                let mut headers = vec![("Location", to.as_str())];
                headers.extend(cookies.iter().map(|c| ("Set-Cookie", c.as_str())));
                say(&mut client, "303 See Other", &headers, "")
            }
            Err(e) => say(&mut client, "502 Bad Gateway", &[], &format!("{e:#}")),
        };
    }
    let (port, path) = match head.path.strip_prefix("/atom") {
        Some("") => (ports.atom, "/"),
        Some(p) if p.starts_with('/') => (ports.atom, p),
        _ => (ports.ui, head.path.as_str()),
    };
    let Ok(server) = http::connect(port) else {
        let says = "The app is not up yet. Studio's Run tab, or `proton run`, says why.";
        return say(&mut client, "502 Bad Gateway", &[], says);
    };
    let onward = head.onward(path, ports.canvas.is_some());
    let _ = match &ports.canvas {
        Some(c) if head.method == "GET" && head.header("upgrade").is_none() => {
            canvas(client, server, &onward, path, c)
        }
        Some(_) => pass_renamed(client, server, onward.as_bytes(), &head.rest),
        None => pass(client, server, onward.as_bytes(), &head.rest),
    };
}

/// The cookies a request has, by the names Atom gave them.
fn own_cookies(header: &str) -> String {
    let all = header.split(';').map(str::trim);
    let own = all.filter_map(|c| c.strip_prefix(CANVAS));
    own.collect::<Vec<_>>().join("; ")
}

/// A Set-Cookie of Atom's, as the canvas's site keeps it.
fn renamed(line: &str) -> String {
    match line.split_once(':') {
        Some((k, v)) if k.eq_ignore_ascii_case("set-cookie") => {
            format!("{k}: {CANVAS}{}", v.trim_start())
        }
        _ => line.to_owned(),
    }
}

/// An answer to the canvas, read whole: pages get its half, React's runtime
/// marks what it makes, and cookies are renamed.
fn canvas(
    mut client: TcpStream,
    mut server: TcpStream,
    onward: &str,
    path: &str,
    c: &Canvas,
) -> Result<()> {
    // Whole, not in chunks, and not packed, so that it can be changed.
    let onward = onward
        .replacen(" HTTP/1.1\r\n", " HTTP/1.0\r\n", 1)
        .replace("\r\nAccept-Encoding:", "\r\nX-Was-Accept-Encoding:");
    server.write_all(onward.as_bytes())?;
    let mut all = Vec::new();
    server.read_to_end(&mut all)?;
    let Some(end) = all.windows(4).position(|w| w == b"\r\n\r\n") else {
        client.write_all(&all)?;
        return Ok(());
    };
    let head = String::from_utf8_lossy(&all[..end]).into_owned();
    let mut body = all[end + 4..].to_vec();
    let html = head.lines().any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("content-type:") && l.contains("text/html")
    });
    if html {
        let script = format!(
            "<script type=\"module\" src=\"{PAGE}\" data-atom-canvas data-token=\"{}\" data-root=\"{}\"></script>",
            c.token,
            c.root.replace('"', "&quot;")
        );
        let text = String::from_utf8_lossy(&body);
        let at = text.find("<head>").map_or(0, |i| i + "<head>".len());
        body = format!("{}{script}{}", &text[..at], &text[at..]).into_bytes();
    } else if path.contains("jsx-dev-runtime") {
        // Vite gives the runtime as `export default <the CommonJS module>`.
        let text = String::from_utf8_lossy(&body);
        if let Some(i) = text.rfind("export default ") {
            let (start, rest) = text.split_at(i);
            let made = rest["export default ".len()..]
                .trim_end()
                .trim_end_matches(';');
            body = format!(
                "{start}const __atom = {made};\nexport default (globalThis.__atomCanvasMarks?.(__atom) ?? __atom);\n"
            )
            .into_bytes();
        }
    }
    let mut out = String::new();
    for line in head.split("\r\n") {
        if line.to_ascii_lowercase().starts_with("content-length:") {
            continue;
        }
        out.push_str(&renamed(line));
        out.push_str("\r\n");
    }
    out.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    client.write_all(out.as_bytes())?;
    client.write_all(&body)?;
    Ok(())
}

/// [`pass`], with the cookies Atom sets renamed on their way back.
fn pass_renamed(
    mut client: TcpStream,
    mut server: TcpStream,
    head: &[u8],
    rest: &[u8],
) -> Result<()> {
    server.write_all(head)?;
    server.write_all(rest)?;
    let (mut from, mut to) = (client.try_clone()?, server.try_clone()?);
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut from, &mut to);
        let _ = to.shutdown(Shutdown::Write);
    });
    // The answer's head, then the rest as it comes.
    let mut seen = Vec::new();
    let mut part = [0; 8192];
    let end = loop {
        let n = server.read(&mut part)?;
        if n == 0 {
            break None;
        }
        seen.extend_from_slice(&part[..n]);
        if let Some(i) = seen.windows(4).position(|w| w == b"\r\n\r\n") {
            break Some(i);
        }
    };
    if let Some(end) = end {
        let head = String::from_utf8_lossy(&seen[..end]);
        let head: Vec<String> = head.split("\r\n").map(renamed).collect();
        client.write_all(format!("{}\r\n\r\n", head.join("\r\n")).as_bytes())?;
        client.write_all(&seen[end + 4..])?;
    } else {
        client.write_all(&seen)?;
    }
    let _ = std::io::copy(&mut server, &mut client);
    let _ = client.shutdown(Shutdown::Both);
    let _ = server.shutdown(Shutdown::Both);
    Ok(())
}

fn pass(mut client: TcpStream, mut server: TcpStream, head: &[u8], rest: &[u8]) -> Result<()> {
    server.write_all(head)?;
    server.write_all(rest)?;
    let (mut from, mut to) = (client.try_clone()?, server.try_clone()?);
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut from, &mut to);
        let _ = to.shutdown(Shutdown::Write);
    });
    let _ = std::io::copy(&mut server, &mut client);
    let _ = client.shutdown(Shutdown::Both);
    let _ = server.shutdown(Shutdown::Both);
    Ok(())
}

fn say(client: &mut TcpStream, status: &str, headers: &[(&str, &str)], text: &str) {
    say_as(client, status, "text/plain; charset=utf-8", headers, text);
}

fn say_as(client: &mut TcpStream, status: &str, kind: &str, headers: &[(&str, &str)], text: &str) {
    let mut out = format!("HTTP/1.1 {status}\r\n");
    for (k, v) in headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str(&format!(
        "Content-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    ));
    let _ = client.write_all(out.as_bytes());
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

    /// A server that answers every request with its own name and the request.
    fn echo(name: &'static str, headers: &'static str) -> u16 {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let Ok(h) = Head::read(&mut s) else { continue };
                let body = format!("{name} {} {}", h.method, h.path);
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\n{headers}Content-Length: {}\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        port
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
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, g.port)).unwrap();
        write!(s, "GET / HTTP/1.1\r\nHost: evil.test:{}\r\n\r\n", g.port).unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
    }
}
