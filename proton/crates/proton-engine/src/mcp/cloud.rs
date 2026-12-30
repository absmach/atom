//! A project's code in git and in Atom Cloud, as tools. Signing in, connecting
//! a project and publishing it are for a person.

use crate::cloud::code;
use anyhow::{Context as _, Result};
use serde_json::{json, Value};
use std::path::Path;

pub fn tools(dir: &Value) -> Vec<Value> {
    vec![
        json!({ "name": "code", "description": "The project's code in git: the branch, files changed since the last commit, commits not pushed yet (`ahead`), its app's repository in Atom Cloud (`remote`; null when the project is not connected), and the `cloud` that somebody is signed in to. Call it before a commit.",
            "inputSchema": { "type": "object", "properties": { "dir": dir } } }),
        json!({ "name": "commit", "description": "Commit finished work, once `check`, `test` and `prove` pass: one commit for one matter. Read the guide `cloud` first. Refuses files that look like secrets. When the person wants to be asked before a commit, ask.",
            "inputSchema": { "type": "object", "properties": {
                "dir": dir,
                "message": { "type": "string", "description": "A short first line that says what changed for who uses the app; why, after an empty line, if it is not plain" },
                "files": { "type": "array", "items": { "type": "string" }, "description": "Files or folders in the project; default: every change. Name yours when others changed files too" } }, "required": ["message"] } }),
        json!({ "name": "push", "description": "Push the commits of the branch to the app's repository in Atom Cloud, where the team sees them. Nothing is published by it. Do it after a commit when `code` shows a remote and a cloud. Never forces: when the cloud has changes that are not here, it says how to bring them in.",
            "inputSchema": { "type": "object", "properties": { "dir": dir } } }),
    ]
}

/// The answer of the tool `name`; none when it is not one of these.
pub fn call(dir: &Path, name: &str, args: &Value) -> Option<Result<Value>> {
    let said = |state: Result<code::State>| Ok(serde_json::to_value(state?)?);
    Some(match name {
        "code" => said(code::state(dir)),
        "commit" => commit(dir, args),
        "push" => said(code::push(dir)),
        _ => return None,
    })
}

fn commit(dir: &Path, args: &Value) -> Result<Value> {
    let message = args["message"].as_str().context("a commit has a message")?;
    let files: Vec<String> = match &args["files"] {
        Value::Null => Vec::new(),
        some => serde_json::from_value(some.clone()).context("files is a list of paths")?,
    };
    let done = code::commit(dir, message, &files)?;
    let is = code::state(dir)?;
    Ok(json!({ "commit": done.id, "ahead": is.ahead, "connected": is.remote.is_some() }))
}
