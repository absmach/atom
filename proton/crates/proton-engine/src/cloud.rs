//! Atom Cloud: signing in to it, and keeping a project's code there. The
//! command, Studio and coding agents all do it here.

pub mod code;
mod http;
pub mod login;

use anyhow::{bail, Result};
use http::Body;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The cloud that `atom login` opens unless it is told another. There is none
/// on the internet yet: this is the one of Atom Cloud's own project, as it runs.
const DEFAULT: &str = "http://localhost:9000";

/// Where to sign in when nobody said: the variable `ATOM_CLOUD_URL`, else the
/// cloud signed in to last.
pub fn address() -> String {
    let set = std::env::var("ATOM_CLOUD_URL").ok();
    set.filter(|url| !url.is_empty())
        .or_else(|| login::kept().map(|k| k.url))
        .unwrap_or_else(|| DEFAULT.into())
}

/// What the person may open in the cloud.
#[derive(Debug, Serialize, Deserialize)]
pub struct Workspace {
    pub name: String,
    /// They may add an app to it.
    pub may_add: bool,
    pub apps: Vec<App>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct App {
    pub name: String,
    /// Its own part of its addresses.
    pub slug: String,
    pub may_push: bool,
}

pub fn workspaces() -> Result<Vec<Workspace>> {
    Ok(serde_json::from_value(ask(
        "GET",
        "/api/workspaces",
        None,
    )?)?)
}

/// Add an app to a workspace.
fn add_app(workspace: &str, slug: &str, name: &str) -> Result<()> {
    let path = format!("/api/workspaces/{}/apps", http::escaped(workspace));
    ask("POST", &path, Some(json!({ "name": name, "slug": slug })))?;
    Ok(())
}

/// Ask the cloud's own server as the person who is signed in.
fn ask(method: &str, path: &str, body: Option<Value>) -> Result<Value> {
    let (url, token) = login::token()?;
    let body = body.map_or(Body::None, Body::Json);
    let (status, said) = http::ask(method, &format!("{url}{path}"), Some(&token), body)?;
    match status {
        200..=299 => Ok(said),
        _ => bail!("{}", http::why(status, &said, &url)),
    }
}
