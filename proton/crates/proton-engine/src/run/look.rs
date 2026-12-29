//! What people see through the app's own API. Seeds go straight into the
//! tables, past the API and its rules; so each time the app starts, a few people
//! with different roles sign in and list every model that has records. After a
//! rule changed, that shows what it did.

use super::database::{Person, PASSWORD};
use super::http;
use crate::db::Conn;
use anyhow::{bail, Result};
use proton_core::schema::{Origin, Schema};
use proton_core::sql::ident;
use serde_json::json;
use std::collections::BTreeSet;

/// The most people to look as.
const PEOPLE: usize = 6;

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Seen {
    /// Who looked, as what, and how many records of each model they saw.
    pub people: Vec<(String, Vec<(String, i64)>)>,
    /// What did not work.
    pub errors: Vec<String>,
    /// Models with records that none of them sees any of.
    pub unseen: Vec<String>,
}

/// The app's own models that have records. A model whose table is still to be
/// made has none.
pub fn filled(schema: &Schema, c: &mut Conn) -> Vec<String> {
    let mut out = Vec::new();
    for m in schema.models.values() {
        let own = m.origin == Origin::Project && m.name != proton_core::atom::PLATFORM_MODEL;
        if !own || m.join || m.external || m.access.is_empty() {
            continue;
        }
        let some = format!("SELECT 1 FROM {} LIMIT 1", ident(&m.table));
        if c.query(&some).is_ok_and(|rows| !rows.1.is_empty()) {
            out.push(m.name.clone());
        }
    }
    out
}

/// Look at `models` through Atom at `port` as `people`: one for each set of
/// roles that someone has in the first of their tenants, and [`PEOPLE`] at
/// most, so a role may be left out.
pub fn look(port: u16, people: &[Person], models: &[String]) -> Seen {
    let mut seen = Seen::default();
    let mut roles = BTreeSet::new();
    let who = people
        .iter()
        .filter_map(|p| Some((p, p.tenants.first()?)))
        .filter(|(_, t)| roles.insert(t.roles.clone()));
    for (p, t) in who.take(PEOPLE) {
        let name = match t.roles.is_empty() {
            true => format!("{} ({})", p.name, t.name),
            false => format!("{} ({}: {})", p.name, t.name, t.roles.join(", ")),
        };
        let token = match sign_in(port, &p.identifier) {
            Ok(token) => token,
            Err(e) => {
                seen.errors.push(format!("{name} cannot sign in: {e:#}"));
                continue;
            }
        };
        let mut counts = Vec::new();
        for m in models {
            match count(port, &token, &t.id, m) {
                Ok(n) => counts.push((m.clone(), n)),
                Err(e) => seen.errors.push(format!("{name} cannot list {m}: {e:#}")),
            }
        }
        seen.people.push((name, counts));
    }
    if !seen.people.is_empty() {
        let any = |m: &String| {
            let mut all = seen.people.iter().flat_map(|p| &p.1);
            all.any(|(of, n)| of == m && *n > 0)
        };
        seen.unseen = models.iter().filter(|m| !any(m)).cloned().collect();
    }
    seen
}

impl Seen {
    /// One line for each person: what they see, and none of what.
    pub fn lines(&self) -> Vec<String> {
        let line = |(who, counts): &(String, Vec<(String, i64)>)| {
            let some: Vec<String> = counts
                .iter()
                .filter(|c| c.1 > 0)
                .map(|(m, n)| format!("{n} {m}"))
                .collect();
            match some.is_empty() {
                true => format!("{who} sees nothing"),
                false => format!("{who} sees {}", some.join(", ")),
            }
        };
        self.people.iter().map(line).collect()
    }

    /// What to look into, if anything.
    pub fn problems(&self) -> Vec<String> {
        let mut out = self.errors.clone();
        if !self.unseen.is_empty() {
            out.push(format!(
                "none of them sees any {}: the rules, or the seeds, may be missing something",
                self.unseen.join(", ")
            ));
        }
        out
    }
}

fn ask(port: u16, path: &str, token: &str, body: serde_json::Value) -> Result<serde_json::Value> {
    let bearer = format!("Bearer {token}");
    let mut headers = vec![("Content-Type", "application/json")];
    if !token.is_empty() {
        headers.push(("Authorization", bearer.as_str()));
    }
    let a = http::ask(port, "POST", path, &headers, &body.to_string())?;
    if a.status != 200 {
        bail!("{} {}", a.status, a.body);
    }
    Ok(a.json())
}

pub(super) fn sign_in(port: u16, who: &str) -> Result<String> {
    let body = json!({ "identifier": who, "secret": PASSWORD });
    let a = ask(port, "/auth/login", "", body)?;
    Ok(a["token"].as_str().unwrap_or_default().to_string())
}

fn count(port: u16, token: &str, tenant: &str, model: &str) -> Result<i64> {
    let body = json!({ "tenant_id": tenant, "model": model, "limit": 1, "total": true });
    let a = ask(port, "/app/list", token, body)?;
    match a["total"].as_i64() {
        Some(n) => Ok(n),
        None => bail!("no total in {a}"),
    }
}

#[cfg(test)]
mod tests {
    use super::super::database::Membership;
    use super::*;
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    /// An API where the clerk's token lists orders, the guest's nothing, and
    /// notes break.
    fn api() -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let mut buf = [0; 4096];
                let mut got = String::new();
                while !got.ends_with('}') {
                    let n = s.read(&mut buf).unwrap();
                    got.push_str(&String::from_utf8_lossy(&buf[..n]));
                }
                let (status, body) = match () {
                    _ if got.contains("/auth/login") && got.contains("\"Cy\"") => (401, "no"),
                    _ if got.contains("/auth/login") && got.contains("\"Ada\"") => {
                        (200, r#"{"token":"clerk"}"#)
                    }
                    _ if got.contains("/auth/login") => (200, r#"{"token":"guest"}"#),
                    _ if got.contains("\"Note\"") => (500, "broken"),
                    _ if got.contains("Bearer clerk") && got.contains("\"Order\"") => {
                        (200, r#"{"items":[{}],"total":12}"#)
                    }
                    _ => (200, r#"{"items":[],"total":0}"#),
                };
                let _ = write!(s, "HTTP/1.0 {status} x\r\n\r\n{body}");
            }
        });
        port
    }

    #[test]
    fn one_person_of_each_role_looks() {
        let person = |name: &str, roles: &[&str]| Person {
            identifier: name.into(),
            name: name.into(),
            tenants: vec![Membership {
                id: "t".into(),
                name: "Acme".into(),
                roles: roles.iter().map(ToString::to_string).collect(),
            }],
        };
        let mut admin = person("admin", &[]);
        admin.tenants.clear();
        let people = [
            admin,
            person("Ada", &["clerk"]),
            person("Bo", &["clerk"]),
            person("Cy", &["owner"]),
            person("Di", &[]),
        ];
        let models = ["Order", "Note", "Bin"].map(String::from);
        let seen = look(api(), &people, &models);
        assert_eq!(
            seen.lines(),
            ["Ada (Acme: clerk) sees 12 Order", "Di (Acme) sees nothing"]
        );
        assert_eq!(
            seen.problems(),
            [
                "Ada (Acme: clerk) cannot list Note: 500 broken",
                "Cy (Acme: owner) cannot sign in: 401 no",
                "Di (Acme) cannot list Note: 500 broken",
                "none of them sees any Note, Bin: the rules, or the seeds, may be missing something",
            ]
        );
    }
}
