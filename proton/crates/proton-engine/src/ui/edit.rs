//! Changes made on the canvas, written where the element is: its text and
//! its classes. `packages/canvas/src/source.js` makes them, in Node, so that
//! any host of the canvas changes source the same way. Each can be undone
//! while the file is as it left it.

use anyhow::{bail, ensure, Context as _, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const SOURCE: &str = include_str!("../../../../../packages/canvas/src/source.js");
const DONE: &str = ".proton/canvas/edits.json";
/// How many are kept to undo.
const KEPT: usize = 50;

#[derive(Debug, Default, Deserialize)]
pub struct Change {
    /// The mark: `src/…:line:column`, under `ui/`.
    pub at: String,
    pub text: Option<String>,
    /// What the element showed, which the source must say too.
    pub was: Option<String>,
    pub classes: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Done {
    file: String,
    before: String,
    after: String,
}

/// The file a mark names, which must be the UI's own source.
fn file(dir: &Path, at: &str) -> Result<(String, PathBuf)> {
    let (rest, _) = at.rsplit_once(':').context("the mark names no place")?;
    let (file, _) = rest.rsplit_once(':').context("the mark names no place")?;
    let root = dir.join("ui").canonicalize()?;
    let path = root.join(file).canonicalize().context("the file is gone")?;
    ensure!(
        path.starts_with(&root) && !path.components().any(|c| c.as_os_str() == "node_modules"),
        "the mark is not of the UI's source"
    );
    Ok((format!("ui/{file}"), path))
}

/// Write the change; the file it went to.
pub fn write(dir: &Path, c: &Change) -> Result<String> {
    let (name, path) = file(dir, &c.at)?;
    let before = std::fs::read_to_string(&path)?;
    // Only what changes: the editor reads a null as no change too.
    let mut change = serde_json::Map::new();
    for (k, v) in [("text", &c.text), ("was", &c.was), ("classes", &c.classes)] {
        if let Some(v) = v {
            change.insert(k.into(), json!(v));
        }
    }
    let ask = json!({ "source": before, "at": c.at, "change": change });
    let answer = node(&ask)?;
    if let Some(why) = answer["refused"].as_str() {
        bail!("{why}");
    }
    let after = answer["text"]
        .as_str()
        .context("the editor said nothing")?
        .to_owned();
    if after == before {
        return Ok(name);
    }
    std::fs::write(&path, &after)?;
    let mut done = load(dir);
    done.push(Done {
        file: name.clone(),
        before,
        after,
    });
    let skip = done.len().saturating_sub(KEPT);
    save(dir, &done[skip..])?;
    Ok(name)
}

/// Undo the last change: the file it went to.
pub fn undo(dir: &Path) -> Result<String> {
    let mut done = load(dir);
    let last = done.pop().context("there is nothing to undo")?;
    let path = dir.join(&last.file);
    let now = std::fs::read_to_string(&path).context("the file is gone")?;
    ensure!(
        now == last.after,
        "{} changed since: undo it there, or with the agent's own undo",
        last.file
    );
    std::fs::write(&path, &last.before)?;
    save(dir, &done)?;
    Ok(last.file)
}

/// How many can be undone.
pub fn undoable(dir: &Path) -> usize {
    load(dir).len()
}

fn load(dir: &Path) -> Vec<Done> {
    let text = std::fs::read_to_string(dir.join(DONE)).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_default()
}

fn save(dir: &Path, done: &[Done]) -> Result<()> {
    let path = dir.join(DONE);
    std::fs::create_dir_all(path.parent().context("no folder")?)?;
    std::fs::write(path, serde_json::to_vec(done)?)?;
    Ok(())
}

/// Ask the editor, in Node, which the UI needs anyway.
fn node(ask: &Value) -> Result<Value> {
    let script = format!(
        "{SOURCE}\nlet input = '';\nprocess.stdin.on('data', (d) => (input += d));\n\
         process.stdin.on('end', () => {{ const a = JSON.parse(input); \
         process.stdout.write(JSON.stringify(change(a.source, a.at, a.change))); }});\n"
    );
    let mut child = Command::new("node")
        .args(["--input-type=module", "-e", &script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Node is not installed")?;
    child
        .stdin
        .take()
        .context("no input")?
        .write_all(ask.to_string().as_bytes())?;
    let out = child.wait_with_output()?;
    ensure!(
        out.status.success(),
        "the editor failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(serde_json::from_slice(&out.stdout)?)
}
