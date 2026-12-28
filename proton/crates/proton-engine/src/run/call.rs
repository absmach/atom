//! An operation of the app, tried on the app as it runs, as one of its people:
//! what they may do is Atom's to say, as for any call.

use super::http;
use super::look::sign_in;
use anyhow::{bail, Result};
use serde_json::{json, Value};

/// Ask the running app on `port` for `path` as `who`.
fn ask(port: u16, who: &str, path: &str, body: Value) -> Result<Value> {
    let bearer = format!("Bearer {}", sign_in(port, who)?);
    let headers = [
        ("Content-Type", "application/json"),
        ("Authorization", bearer.as_str()),
    ];
    let a = http::ask(port, "POST", path, &headers, &body.to_string())?;
    let said = a.json();
    match (a.status, said["error"].as_str()) {
        (200..=299, _) => Ok(said),
        (500, _) => bail!("500: the code is broken. The app's log says where"),
        (status, Some(why)) => bail!("{status}: {why}"),
        (status, None) => bail!("{status}: {}", a.body),
    }
}

/// Call `operation` on the record `id`, once: what it writes stays.
pub fn call(
    port: u16,
    who: &str,
    tenant: Option<&str>,
    operation: &str,
    id: &str,
    input: &Value,
) -> Result<Value> {
    let body = json!({ "tenant_id": tenant, "operation": operation, "id": id, "input": input });
    ask(port, who, "/app/execute", body)
}

/// The first records of `model` that `who` may read, to choose one.
pub fn records(port: u16, who: &str, tenant: Option<&str>, model: &str) -> Result<Value> {
    let body = json!({ "tenant_id": tenant, "model": model, "limit": 100 });
    ask(port, who, "/app/list", body)
}
