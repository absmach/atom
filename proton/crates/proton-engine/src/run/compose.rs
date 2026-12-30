//! What the project runs beside Atom and its UI: `compose.yaml` in its folder,
//! as Docker Compose has it. What it says under `atom` or `web` is added to
//! those two; any other service is the project's own. A service can be given
//! any part of this machine, and an agent may write the file: `atom run` runs
//! nothing of it before a person agreed to it as it is. Studio runs it always.

use crate::stack;
use crate::studio::recent;
use anyhow::{ensure, Context as _, Result};
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const FILE: &str = "compose.yaml";

/// Whose word it takes to run the file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Runs {
    /// As a person agreed to it before; a change waits for them.
    #[default]
    Agreed,
    /// They agree to it as it is now.
    Now,
    /// As it is, and as it changes.
    Always,
}

/// What became of the file.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Said {
    /// It runs as it says, or there is none.
    #[default]
    Taken,
    /// It is new or has changed: a person agrees to it first.
    Waits(Offer),
    /// Docker Compose or the run cannot take it, why.
    Wrong(String),
}

/// What a person agrees to.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Offer {
    /// They agreed to it before, as it was then.
    pub changed: bool,
    /// Each service, and what it is made of.
    pub services: Vec<(String, String)>,
}

/// The file, taken apart: each a Compose file of its own.
#[derive(Clone, Default, PartialEq)]
pub struct Compose {
    /// What it adds to the app's own containers, and for Atom the services
    /// that start before it.
    pub atom: Option<Value>,
    pub before: Vec<String>,
    pub web: Option<Value>,
    pub services: Option<Value>,
    /// The whole of it.
    pub all: Value,
}

/// What tells that it may have changed.
pub fn inputs(dir: &Path) -> [Option<String>; 2] {
    [FILE, ".env"].map(|f| fs::read_to_string(dir.join(f)).ok())
}

/// Have Docker Compose read the project's file, if there is one.
pub fn read(dir: &Path) -> Result<Compose> {
    if !dir.join(FILE).exists() {
        return Ok(Compose::default());
    }
    let out = stack::within(dir, Command::new("docker"))
        .args(["compose", "-p", &format!("proton-{}", stack::name(dir))])
        .args(["-f", FILE])
        // `atom` and `web` are not whole here.
        .args(["config", "--no-consistency", "--format", "json"])
        .output()
        .context("running docker compose")?;
    let why = String::from_utf8_lossy(&out.stderr);
    ensure!(out.status.success(), "{FILE}: {}", why.trim());
    apart(serde_json::from_slice(&out.stdout)?)
}

fn apart(all: Value) -> Result<Compose> {
    const OURS: [&str; 3] = ["atom", "web", "postgres"];
    let mut rest = all.clone();
    let mut services: Map<String, Value> = match rest["services"].take() {
        Value::Object(services) => services,
        _ => Map::new(),
    };
    ensure!(
        !services.contains_key("postgres"),
        "{FILE}: `postgres` is the app's own database: give yours another name"
    );
    // With the volumes, networks and the like that it may name.
    let of = |services: Map<String, Value>| {
        let mut file = rest.clone();
        file["services"] = Value::Object(services);
        file
    };
    let mut added = |name: &str| {
        let mut service = services.remove(name)?;
        // Not said, which is not the same as none.
        if let Some(s) = service.as_object_mut() {
            s.retain(|_, said| !said.is_null());
        }
        Some(service)
    };
    let (atom, web) = (added("atom"), added("web"));
    ensure!(
        web.as_ref().is_none_or(|w| w["depends_on"].is_null()),
        "{FILE}: `web` starts before the services here, so it cannot depend on one"
    );
    let before = before(atom.as_ref(), &services)?;
    // The app runs by the time the others start.
    for service in services.values_mut() {
        stack::rotated(service);
        if let Some(Value::Object(on)) = service.get_mut("depends_on") {
            on.retain(|name, _| !OURS.contains(&name.as_str()));
        }
    }
    let atom = atom.map(|atom| {
        let with = before.iter().map(|n| (n.clone(), services[n].clone()));
        of(with.chain([("atom".into(), atom)]).collect())
    });
    let web = web.map(|web| of(Map::from_iter([("web".into(), web)])));
    let services = (!services.is_empty()).then(|| of(services));
    Ok(Compose {
        atom,
        before,
        web,
        services,
        all,
    })
}

/// The services Atom waits for, and those they wait for in turn.
fn before(atom: Option<&Value>, services: &Map<String, Value>) -> Result<Vec<String>> {
    let on = |service: &Value| -> Vec<String> {
        let on = service["depends_on"].as_object();
        on.into_iter().flatten().map(|(n, _)| n.clone()).collect()
    };
    let mut before: Vec<String> = Vec::new();
    let mut next = atom.map(on).unwrap_or_default();
    while let Some(name) = next.pop() {
        if before.contains(&name) {
            continue;
        }
        let service = services.get(&name).with_context(|| {
            format!("{FILE}: Atom waits for `{name}`, which is not a service of this file that can start before it")
        })?;
        next.extend(on(service));
        before.push(name);
    }
    before.sort();
    Ok(before)
}

/// Where it is kept what a person agreed to: not in the project, which an
/// agent writes.
fn agreed(dir: &Path) -> Option<PathBuf> {
    Some(recent::setting("run-services")?.join(stack::name(dir)))
}

impl Compose {
    fn id(&self) -> String {
        crate::db::checksum(&self.all.to_string())
    }

    /// Whether a person agreed to all it says; nothing needs no one to.
    pub fn accepted(&self, dir: &Path) -> bool {
        let kept = || fs::read_to_string(agreed(dir)?).ok();
        self.all.is_null() || kept().is_some_and(|id| id == self.id())
    }

    pub fn accept(&self, dir: &Path) -> Result<()> {
        let at = agreed(dir).context("there is no folder for settings: HOME is not set")?;
        fs::create_dir_all(at.parent().context("a folder")?)?;
        fs::write(&at, self.id()).with_context(|| format!("writing {}", at.display()))
    }

    pub fn offer(&self, dir: &Path) -> Offer {
        let made_of = |name: &str, s: &Value| match (&s["image"], &s["build"]["context"]) {
            _ if name == "atom" => "added to Atom".into(),
            _ if name == "web" => "added to the app's UI".into(),
            (_, Value::String(from)) => format!("built from {from}"),
            (Value::String(image), _) => image.clone(),
            _ => String::new(),
        };
        let services = self.all["services"].as_object().into_iter().flatten();
        Offer {
            changed: agreed(dir).is_some_and(|at| at.exists()),
            services: services
                .map(|(name, s)| (name.clone(), made_of(name, s)))
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_apps_own_containers_are_added_to_and_the_rest_is_its_own() {
        let c = apart(json!({
            "services": {
                "atom": { "command": null, "environment": { "A": "1", "UNSET": null } },
                "bus": { "image": "bus", "depends_on": { "atom": {}, "redis": {} } },
                "redis": { "image": "redis" },
            },
            "volumes": { "data": { "name": "app_data" } },
        }))
        .unwrap();
        let atom = c.atom.as_ref().unwrap();
        assert_eq!(
            atom["services"],
            json!({ "atom": { "environment": { "A": "1", "UNSET": null } } })
        );
        assert_eq!(atom["volumes"]["data"]["name"], "app_data");
        assert_eq!(c.web, None);
        let own = &c.services.as_ref().unwrap()["services"];
        assert_eq!(own["bus"]["depends_on"], json!({ "redis": {} }));
        assert_eq!(own["redis"]["image"], "redis");
        assert_eq!(own["redis"]["logging"]["options"]["max-file"], "3");
        assert!(own.get("atom").is_none());
        let offer = c.offer(Path::new("/nowhere"));
        let said = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            offer.services,
            [
                said("atom", "added to Atom"),
                said("bus", "bus"),
                said("redis", "redis")
            ]
        );
    }

    #[test]
    fn it_is_read_in_the_projects_folder() {
        let dir = std::env::temp_dir().join(format!("proton_compose_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let text = "services: { bus: { image: bus, volumes: [\"${PWD}/a:/a\", \"./b:/b\"] } }";
        fs::write(dir.join(FILE), text).unwrap();
        let c = read(&dir);
        fs::remove_dir_all(&dir).unwrap();
        let bus = &c.unwrap().services.unwrap()["services"]["bus"];
        let from = |n: usize| bus["volumes"][n]["source"].as_str().map(PathBuf::from);
        assert_eq!(from(0), Some(dir.join("a")));
        assert_eq!(from(1), Some(dir.join("b")));
    }

    #[test]
    fn what_atom_waits_for_starts_with_it() {
        let c = apart(json!({ "services": {
            "atom": { "depends_on": { "certs": { "condition": "service_completed_successfully" } } },
            "bus": { "depends_on": { "atom": {}, "certs": {} } },
            "certs": { "image": "certs", "depends_on": { "files": {} } },
            "files": { "image": "files" },
        } }))
        .unwrap();
        assert_eq!(c.before, ["certs", "files"]);
        let (atom, own) = (c.atom.unwrap(), c.services.unwrap());
        assert!(atom["services"].get("bus").is_none());
        assert!(!atom["services"]["atom"]["depends_on"]["certs"].is_null());
        // The same there and here, or Compose would make it anew.
        for name in ["certs", "files"] {
            assert_eq!(atom["services"][name], own["services"][name]);
        }
    }

    #[test]
    fn what_cannot_hold_is_refused() {
        let why = |services: Value| {
            let c = apart(json!({ "services": services }));
            c.err().map(|e| e.to_string()).unwrap_or_default()
        };
        assert!(why(json!({ "postgres": {} })).contains("another name"));
        assert!(why(json!({ "web": { "depends_on": { "x": {} } } })).contains("starts before"));
        let circle = json!({
            "atom": { "depends_on": { "x": {} } },
            "x": { "depends_on": { "atom": {} } },
        });
        assert!(why(circle).contains("waits for `atom`"));
        assert_eq!(why(json!({ "web": {}, "db": {} })), "");
    }
}
