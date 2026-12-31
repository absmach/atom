//! Atom's API as one of the seeded people, to know what they may see and do.

use crate::run::database::PASSWORD;
use crate::run::http;
use anyhow::{ensure, Context as _, Result};
use proton_core::screens::{Kind, Screen};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// How long the app may take to start again after a change.
const AGAIN: Duration = Duration::from_secs(60);

/// Someone as they use the app: in one tenant, with their roles there.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Visitor {
    pub identifier: String,
    pub name: String,
    pub tenant: Option<String>,
    pub roles: Vec<String>,
}

/// Atom's API as someone.
pub struct Api {
    pub port: u16,
    pub origin: String,
    pub cookie: String,
    pub tenant: Option<String>,
}

impl Api {
    pub fn sign_in(url: &str, v: &Visitor) -> Result<Self> {
        let port = http::port(url)?;
        let body = json!({ "identifier": v.identifier, "secret": PASSWORD }).to_string();
        let headers = [("Content-Type", "application/json")];
        let a = ask(port, "POST", "/atom/auth/login", &headers, &body)?;
        let cookie = a
            .header("set-cookie")
            .next()
            .and_then(|c| c.split(';').next());
        Ok(Self {
            port,
            origin: url.into(),
            cookie: cookie
                .with_context(|| format!("{} cannot sign in: {}", v.name, a.body))?
                .into(),
            tenant: v.tenant.clone(),
        })
    }

    pub fn ask(&self, path: &str, mut body: Value) -> Result<Value> {
        if let Some(t) = &self.tenant {
            body["tenant_id"] = json!(t);
        }
        let headers = [
            ("Content-Type", "application/json"),
            ("Cookie", self.cookie.as_str()),
            ("Origin", self.origin.as_str()),
        ];
        let path = format!("/atom/app/{path}");
        let a = ask(self.port, "POST", &path, &headers, &body.to_string())?;
        ensure!(a.status == 200, "{path} answered {}: {}", a.status, a.body);
        Ok(a.json())
    }

    /// The first records of `s`'s model that they see, and one of them that it
    /// opens with, where it takes one: a form, one that they may change.
    pub fn opens(&self, s: &Screen) -> Result<(Vec<Value>, Option<Value>)> {
        let mut ask = json!({ "model": s.model, "limit": 20 });
        if s.kind == Kind::Edit {
            ask["actions"] = json!(["update"]);
        }
        let a = self.ask("list", ask)?;
        let records = a["items"].as_array().cloned().unwrap_or_default();
        let changes = |r: &&Value| {
            let its = id(r).and_then(|id| a["allowed"][id].as_array());
            its.is_some_and(|its| !its.is_empty())
        };
        let one = match s.kind {
            Kind::List | Kind::Create => None,
            Kind::Detail => records.first(),
            Kind::Edit => records.iter().find(changes),
        };
        let one = one.cloned();
        Ok((records, one))
    }

    pub fn may(&self, model: &str, record: &Value, action: &str) -> Result<bool> {
        let ask = json!({ "model": model, "id": record["id"], "action": action });
        Ok(self.ask("check", ask)?["allowed"] == json!(true))
    }
}

/// Atom's answer. A change of the project starts Atom again, and until it is
/// up the app's address says 502: that is waited for.
pub fn ask(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Result<http::Answer> {
    let since = Instant::now();
    loop {
        let a = http::ask(port, method, path, headers, body)?;
        if a.status != 502 || since.elapsed() > AGAIN {
            return Ok(a);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

pub fn id(record: &Value) -> Option<String> {
    record["id"].as_str().map(str::to_string)
}

pub fn path(s: &Screen, record: Option<&str>, v: &Visitor) -> String {
    let p = crate::ui::guide::path(s).replace("<id>", record.unwrap_or_default());
    in_tenant(p, v)
}

/// The path `p` of the UI, in the tenant that `v` is seen in.
pub fn in_tenant(mut p: String, v: &Visitor) -> String {
    if let Some(t) = &v.tenant {
        p.push_str(&format!("?tenant={t}"));
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn an_app_that_starts_again_is_waited_for() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let app = std::thread::spawn(move || {
            for says in ["502 Bad Gateway", "200 OK"] {
                let (mut c, _) = l.accept().unwrap();
                let _ = c.read(&mut [0; 1024]).unwrap();
                write!(c, "HTTP/1.0 {says}\r\n\r\n").unwrap();
            }
        });
        assert_eq!(ask(port, "GET", "/", &[], "").unwrap().status, 200);
        app.join().unwrap();
    }
}
