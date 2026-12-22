//! Atom's API as one of the seeded people, to know what they may see and do.

use crate::run::database::PASSWORD;
use crate::run::http;
use anyhow::{ensure, Context as _, Result};
use proton_core::screens::Screen;
use serde_json::{json, Value};

/// Someone as they use the app: in one tenant, with their roles there.
#[derive(Clone, Debug)]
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
        let port = port(url)?;
        let body = json!({ "identifier": v.identifier, "secret": PASSWORD }).to_string();
        let headers = [("Content-Type", "application/json")];
        let a = http::ask(port, "POST", "/atom/auth/login", &headers, &body)?;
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
        let a = http::ask(self.port, "POST", &path, &headers, &body.to_string())?;
        ensure!(a.status == 200, "{path} answered {}: {}", a.status, a.body);
        Ok(a.json())
    }

    pub fn records(&self, model: &str) -> Result<Vec<Value>> {
        let a = self.ask("list", json!({ "model": model, "limit": 20 }))?;
        Ok(a["items"].as_array().cloned().unwrap_or_default())
    }

    pub fn may(&self, model: &str, record: &Value, action: &str) -> Result<bool> {
        let ask = json!({ "model": model, "id": record["id"], "action": action });
        Ok(self.ask("check", ask)?["allowed"] == json!(true))
    }
}

/// The port in an address of this machine.
pub fn port(url: &str) -> Result<u16> {
    let port = url.trim().rsplit(':').next().unwrap_or_default();
    port.parse().with_context(|| format!("{url} has no port"))
}

pub fn id(record: &Value) -> Option<String> {
    record["id"].as_str().map(str::to_string)
}

pub fn path(s: &Screen, record: Option<&str>, v: &Visitor) -> String {
    let mut p = crate::ui::guide::path(s).replace("<id>", record.unwrap_or_default());
    if let Some(t) = &v.tenant {
        p.push_str(&format!("?tenant={t}"));
    }
    p
}
