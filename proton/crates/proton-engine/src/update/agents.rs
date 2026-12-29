//! The plugin of Atom that coding agents on this machine have, in settings of
//! their own. Only one that a person installed is updated, and nothing is
//! added.

use crate::CLI;
use anyhow::{bail, Result};
use serde_json::Value;
use std::path::Path;
use std::process::{Command, Stdio};

const PLUGIN: &str = "atom@absmach";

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
    claude(&ask).into_iter().chain(codex(&ask)).collect()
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

fn claude(ask: Ask) -> Option<Stale> {
    let plugins = json(ask(&["claude", "plugin", "list", "--json"]));
    let ours = plugins.as_array()?.iter().find(|p| p["id"] == PLUGIN)?;
    let fits = ours["installPath"]
        .as_str()
        .is_some_and(|d| fits(d.as_ref()));
    (!fits).then(|| {
        Stale::new(
            &format!("Claude Code: a newer plugin {PLUGIN}"),
            &[
                &["claude", "plugin", "marketplace", "update", "absmach"],
                &["claude", "plugin", "update", PLUGIN],
            ],
        )
    })
}

fn codex(ask: Ask) -> Option<Stale> {
    let plugins = json(ask(&["codex", "plugin", "list", "--json"]));
    let mut all = plugins["installed"].as_array()?.iter();
    let ours = all.find(|p| p["pluginId"] == PLUGIN)?;
    let from = ours["source"]["path"].as_str();
    (!from.is_some_and(|d| fits(d.as_ref()))).then(|| {
        Stale::new(
            &format!("Codex: a newer plugin {PLUGIN}"),
            &[
                &["codex", "plugin", "marketplace", "upgrade", "absmach"],
                &["codex", "plugin", "add", PLUGIN],
            ],
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// This repository's plugin, which fits, and a folder without one.
    fn plugin() -> String {
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../plugin").into()
    }

    fn said(stale: Option<Stale>) -> Vec<String> {
        let commands = stale.map(|s| s.commands).unwrap_or_default();
        commands.iter().map(|c| c.join(" ")).collect()
    }

    #[test]
    fn an_agent_without_atom_is_left_alone() {
        assert!(claude(&|_| None).is_none() && codex(&|_| None).is_none());
        let others = |_: &[&str]| Some(json!([{ "id": "other@else" }]).to_string());
        assert!(claude(&others).is_none() && codex(&others).is_none());
    }

    #[test]
    fn a_plugin_is_updated_only_when_it_does_not_fit() {
        let at = |path: String| {
            move |_: &[&str]| {
                Some(json!([{ "id": "atom@absmach", "installPath": path }]).to_string())
            }
        };
        assert!(claude(&at(plugin())).is_none());
        assert_eq!(
            said(claude(&at("/nowhere".into()))),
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
        assert!(codex(&of_codex(plugin())).is_none());
        assert_eq!(said(codex(&of_codex("/nowhere".into()))).len(), 2);
    }
}
