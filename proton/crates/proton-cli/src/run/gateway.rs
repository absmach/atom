//! One address for the app's UI and Atom, as a web server gives them in
//! production: Atom under `/atom/`, everything else from the UI's own server.
//! Sign-in is Atom's cookie, so the UI never holds a token. For development
//! it also signs in anyone in the project's database, at `/__proton/as/<who>`.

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
const HEAD: usize = 64 * 1024;

pub struct Gateway {
    pub port: u16,
    stop: Arc<AtomicBool>,
}

#[derive(Clone, Copy)]
struct Ports {
    own: u16,
    atom: u16,
    ui: u16,
}

impl Gateway {
    pub fn start(atom: u16, ui: u16) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let ports = Ports {
            own: port,
            atom,
            ui,
        };
        std::thread::spawn(move || {
            for client in listener.incoming() {
                if stopped.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(client) = client else { continue };
                std::thread::spawn(move || serve(client, ports));
            }
        });
        Ok(Self { port, stop })
    }

    /// `localhost`, where the console is on `127.0.0.1`: browsers keep their
    /// cookies apart, so signing in to one does not sign out of the other.
    pub fn address(&self) -> String {
        format!("http://localhost:{}", self.port)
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
    fn onward(&self, path: &str) -> String {
        let socket = self.header("upgrade").is_some();
        let mut out = format!("{} {path} HTTP/1.1\r\n", self.method);
        for (k, v) in &self.headers {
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
    if let Some(who) = head.path.strip_prefix(SIGN_IN) {
        return match sign_in(who, ports.atom) {
            Ok((cookies, to)) => {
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
    let _ = pass(client, server, head.onward(path).as_bytes(), &head.rest);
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
    let mut out = format!("HTTP/1.1 {status}\r\n");
    for (k, v) in headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str(&format!(
        "Content-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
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
