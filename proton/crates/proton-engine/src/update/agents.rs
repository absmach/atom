//! What the coding agents on this machine were told of Atom, in settings of
//! their own: the plugin, and the command that is the MCP server. Both name
//! the command line, so they break when it is called something else. Only
//! what a person set up is brought up to date, and nothing is added.

use crate::CLI;
use anyhow::{bail, Result};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What the command line was called before.
const BEFORE: [&str; 2] = ["proton", "studio"];
const PLUGIN: &str = "atom@absmach";
/// The plugin's name up to 2.0.0-rc.3.
const OLD_PLUGIN: &str = "proton@proton";

/// Something of one agent that is out of date, and the commands that change it.
#[derive(Debug, PartialEq)]
pub struct Stale {
    pub what: String,
    pub commands: Vec<Vec<String>>,
}

impl Stale {
    fn new(what: &str, commands: &[&[&str]]) -> Self {
        let owned = |c: &&[&str]| c.iter().map(ToString::to_string).collect();
        Self {
            what: what.into(),
            commands: commands.iter().map(owned).collect(),
        }
    }
}

/// What an agent's program prints, when it is installed and does not fail.
type Ask<'a> = &'a dyn Fn(&[&str]) -> Option<String>;

/// Everything out of date on this machine.
pub fn stale() -> Vec<Stale> {
    let ask = |args: &[&str]| {
        let program = proton_harness::launch::find(args[0])?;
        let out = Command::new(program)
            .args(&args[1..])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        let text = String::from_utf8(out.stdout).ok()?;
        out.status.success().then_some(text)
    };
    let mut all = claude(&ask);
    all.extend(codex(&ask));
    all.extend(opencode_settings().and_then(|f| opencode(&std::fs::read_to_string(f).ok()?)));
    all
}

/// Run the commands of `stale`, and stop at the first that fails.
pub fn refresh(stale: &Stale) -> Result<()> {
    for command in &stale.commands {
        let said = command.join(" ");
        let Some(program) = proton_harness::launch::find(&command[0]) else {
            bail!("{} is gone", command[0]);
        };
        let out = Command::new(program)
            .args(&command[1..])
            .stdin(Stdio::null())
            .output()?;
        if !out.status.success() {
            let why = String::from_utf8_lossy(&out.stderr);
            bail!("`{said}` failed: {}", why.trim());
        }
    }
    Ok(())
}

fn json(text: Option<String>) -> Value {
    text.and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Whether the plugin in `dir` starts this command line, and has a skill for
/// each guide that says to read it there.
fn fits(dir: &Path) -> bool {
    let has = |file: &str, words: &str| {
        std::fs::read_to_string(dir.join(file)).is_ok_and(|text| text.contains(words))
    };
    has(".mcp.json", &format!(":-{CLI}}}"))
        && crate::new::GUIDES.iter().all(|(name, _)| {
            let skill = format!("skills/proton-{name}/SKILL.md");
            has(&skill, &format!("`{CLI} guide {name}`"))
        })
}

fn claude(ask: Ask) -> Vec<Stale> {
    let plugins = json(ask(&["claude", "plugin", "list", "--json"]));
    let find = |id: &str| plugins.as_array()?.iter().find(|p| p["id"] == id);
    let mut all = Vec::new();
    if find(OLD_PLUGIN).is_some() {
        let mut commands: Vec<&[&str]> = vec![
            &["claude", "plugin", "uninstall", OLD_PLUGIN],
            &["claude", "plugin", "marketplace", "remove", "proton"],
        ];
        if find(PLUGIN).is_none() {
            commands.push(&["claude", "plugin", "marketplace", "add", "absmach/atom"]);
            commands.push(&["claude", "plugin", "install", PLUGIN]);
        }
        let what = format!("Claude Code: the plugin {PLUGIN} in place of {OLD_PLUGIN}");
        all.push(Stale::new(&what, &commands));
    }
    if let Some(ours) = find(PLUGIN) {
        if !ours["installPath"]
            .as_str()
            .is_some_and(|d| fits(d.as_ref()))
        {
            all.push(Stale::new(
                &format!("Claude Code: a newer plugin {PLUGIN}"),
                &[
                    &["claude", "plugin", "marketplace", "update", "absmach"],
                    &["claude", "plugin", "update", PLUGIN],
                ],
            ));
        }
    }
    all
}

fn codex(ask: Ask) -> Vec<Stale> {
    let plugins = json(ask(&["codex", "plugin", "list", "--json"]));
    let find = |id: &str| {
        let all = plugins["installed"].as_array()?;
        all.iter().find(|p| p["pluginId"] == id)
    };
    let mut all = Vec::new();
    if find(OLD_PLUGIN).is_some() {
        let mut commands: Vec<&[&str]> = vec![
            &["codex", "plugin", "remove", OLD_PLUGIN],
            &["codex", "plugin", "marketplace", "remove", "proton"],
        ];
        if find(PLUGIN).is_none() {
            commands.push(&["codex", "plugin", "marketplace", "add", "absmach/atom"]);
            commands.push(&["codex", "plugin", "add", PLUGIN]);
        }
        let what = format!("Codex: the plugin {PLUGIN} in place of {OLD_PLUGIN}");
        all.push(Stale::new(&what, &commands));
    }
    if let Some(ours) = find(PLUGIN) {
        let from = ours["source"]["path"].as_str();
        if !from.is_some_and(|d| fits(d.as_ref())) {
            all.push(Stale::new(
                &format!("Codex: a newer plugin {PLUGIN}"),
                &[
                    &["codex", "plugin", "marketplace", "upgrade", "absmach"],
                    &["codex", "plugin", "add", PLUGIN],
                ],
            ));
        }
    }
    let server = json(ask(&["codex", "mcp", "get", "proton", "--json"]));
    let transport = &server["transport"];
    // One with an environment or a folder of its own is more than we would
    // write again.
    let plain = transport["env"].is_null() && transport["cwd"].is_null();
    if plain && transport["command"].as_str().is_some_and(before) {
        if let Some(rest) = words(&transport["args"]) {
            let mut add = vec!["codex", "mcp", "add", "proton", "--", CLI];
            add.extend(rest);
            all.push(Stale::new(
                &format!("Codex: the MCP server proton, started with `{CLI}`"),
                &[&["codex", "mcp", "remove", "proton"], &add],
            ));
        }
    }
    all
}

fn opencode_settings() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("opencode/opencode.json"))
}

/// From its settings, as it has no command that prints them. Adding a server
/// again takes the place of the one by that name.
fn opencode(settings: &str) -> Option<Stale> {
    let all: Value = serde_json::from_str(settings).ok()?;
    let server = &all["mcp"]["servers"]["proton"];
    let command = words(&server["command"])?;
    let (program, rest) = command.split_first()?;
    if !before(program) || server.get("environment").is_some() {
        return None;
    }
    let mut add = vec!["opencode", "mcp", "add", "--global", "proton", "--", CLI];
    add.extend(rest);
    let what = format!("OpenCode: the MCP server proton, started with `{CLI}`");
    Some(Stale::new(&what, &[&add]))
}

fn words(all: &Value) -> Option<Vec<&str>> {
    all.as_array()?.iter().map(Value::as_str).collect()
}

/// Whether `program` is the command line by a name it had, wherever it is.
fn before(program: &str) -> bool {
    let name = Path::new(program).file_name().and_then(|n| n.to_str());
    name.is_some_and(|n| BEFORE.contains(&n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// This repository's plugin, which fits, and a folder without one.
    fn plugin() -> String {
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../plugin").into()
    }

    fn said(stale: &[Stale]) -> Vec<String> {
        let commands = stale.iter().flat_map(|s| &s.commands);
        commands.map(|c| c.join(" ")).collect()
    }

    #[test]
    fn an_agent_without_atom_is_left_alone() {
        assert!(claude(&|_| None).is_empty() && codex(&|_| None).is_empty());
        let others = |_: &[&str]| Some(json!([{ "id": "other@else" }]).to_string());
        assert!(claude(&others).is_empty() && codex(&others).is_empty());
        assert_eq!(opencode("{}"), None);
        assert_eq!(opencode("// a comment\n{}"), None);
    }

    #[test]
    fn claude_gets_the_plugin_by_its_new_name() {
        let old = |_: &[&str]| Some(json!([{ "id": "proton@proton" }]).to_string());
        assert_eq!(
            said(&claude(&old)),
            [
                "claude plugin uninstall proton@proton",
                "claude plugin marketplace remove proton",
                "claude plugin marketplace add absmach/atom",
                "claude plugin install atom@absmach",
            ]
        );
    }

    #[test]
    fn a_plugin_is_updated_only_when_it_does_not_fit() {
        let at = |path: String| {
            move |_: &[&str]| {
                Some(json!([{ "id": "atom@absmach", "installPath": path }]).to_string())
            }
        };
        assert!(claude(&at(plugin())).is_empty());
        assert_eq!(
            said(&claude(&at("/nowhere".into()))),
            [
                "claude plugin marketplace update absmach",
                "claude plugin update atom@absmach"
            ]
        );
        let of_codex = |path: String| {
            move |args: &[&str]| {
                let plugin = json!({ "pluginId": "atom@absmach", "source": { "path": path } });
                (args[1] == "plugin").then(|| json!({ "installed": [plugin] }).to_string())
            }
        };
        assert!(codex(&of_codex(plugin())).is_empty());
        assert_eq!(codex(&of_codex("/nowhere".into())).len(), 1);
    }

    #[test]
    fn a_server_started_by_an_old_name_is_started_by_the_new_one() {
        let with = |command: &str, env: Value| {
            let transport = json!({ "command": command, "args": ["mcp", "."], "env": env });
            let server = json!({ "transport": transport }).to_string();
            codex(&move |args: &[&str]| (args[1] == "mcp").then(|| server.clone()))
        };
        let renamed = [
            "codex mcp remove proton".to_string(),
            format!("codex mcp add proton -- {CLI} mcp ."),
        ];
        assert_eq!(said(&with("proton", Value::Null)), renamed);
        assert_eq!(said(&with("studio", Value::Null)), renamed);
        assert_eq!(
            said(&with("/home/a/.local/bin/proton", Value::Null)),
            renamed
        );
        assert!(with(CLI, Value::Null).is_empty());
        assert!(with("proton", json!({ "A": "b" })).is_empty());

        let of = |program: &str| {
            let server = json!({ "type": "local", "command": [program, "mcp", "."] });
            opencode(&json!({ "mcp": { "servers": { "proton": server } } }).to_string())
        };
        assert_eq!(
            said(&[of("proton").unwrap()]),
            [format!("opencode mcp add --global proton -- {CLI} mcp .")]
        );
        assert_eq!(of(CLI), None);
    }
}
