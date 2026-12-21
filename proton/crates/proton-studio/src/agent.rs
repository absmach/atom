//! Claude Code and Codex, as installed on this machine: how each is started
//! in the project folder, with Proton's tools configured for that run only
//! (nothing is written to their settings). Claude Code loads Proton's plugin
//! for the run; Codex has no such option, so Proton's skills are linked into
//! the project's `.agents/skills`, where Codex finds them.

use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The agents Studio can start: what each is called, and its program.
pub const AGENTS: [(&str, &str); 2] = [("Claude Code", "claude"), ("Codex", "codex")];

/// A program to run in a terminal.
pub struct Command {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: HashMap<String, String>,
}

/// Find a program on PATH, or where per-user installs usually put it: an
/// app started from the desktop often has a shorter PATH than a shell.
fn find(program: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(h) = &home {
        for d in [".local/bin", ".npm-global/bin", ".bun/bin", ".cargo/bin"] {
            dirs.push(h.join(d));
        }
    }
    dirs.extend(["/usr/local/bin", "/opt/homebrew/bin"].map(PathBuf::from));
    dirs.into_iter()
        .map(|d| d.join(program))
        .find(|p| p.is_file())
}

pub fn installed(program: &str) -> bool {
    find(program).is_some()
}

/// How a session begins: afresh, maybe with a first request, or where the
/// last conversation in the folder left off.
#[derive(Clone, Copy)]
pub enum Begin<'a> {
    New(Option<&'a str>),
    Continue,
}

/// The agent's command line. Claude Code gets Proton's plugin (the Cedar
/// skills and the MCP server, run by this binary); Codex gets the MCP server.
/// A prompt is the first thing the agent is asked.
pub fn command(kind: &str, dir: &Path, begin: Begin) -> Result<Command, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (exe, dir_s) = (exe.display().to_string(), dir.display().to_string());
    let program = find(kind)
        .ok_or_else(|| format!("`{kind}` is not installed, or not on PATH or in ~/.local/bin"))?;
    let plugin = proton_cli::shared::plugin_dir();
    let mut env = HashMap::from([
        ("TERM".to_string(), "xterm-256color".to_string()),
        ("COLORTERM".to_string(), "truecolor".to_string()),
    ]);
    let has_plugin = plugin.join(".claude-plugin/plugin.json").exists();
    if kind == "codex" {
        link_skills(dir, &plugin.join("skills"))
            .map_err(|e| format!("cannot link Proton's skills into {SKILLS}: {e}"))?;
    }
    if kind == "claude" && has_plugin {
        env.insert("PROTON_BIN".into(), exe.clone());
    }
    Ok(Command {
        program: program.display().to_string(),
        args: args(
            kind,
            begin,
            &exe,
            &dir_s,
            has_plugin.then_some(plugin.as_path()),
        ),
        cwd: dir.to_path_buf(),
        env,
    })
}

/// Where Codex looks for a project's own skills.
const SKILLS: &str = ".agents/skills";

/// Link each of Proton's skills into the project's [`SKILLS`], and keep the
/// links out of git: they point into this machine's install. A skill of the
/// project's own by the same name is left alone.
fn link_skills(dir: &Path, skills: &Path) -> std::io::Result<()> {
    let into = dir.join(SKILLS);
    let mut names = Vec::new();
    for entry in std::fs::read_dir(skills)? {
        let from = entry?.path();
        let Some(name) = from.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !from.join("SKILL.md").is_file() {
            continue;
        }
        std::fs::create_dir_all(&into)?;
        let link = into.join(name);
        match std::fs::symlink_metadata(&link) {
            Ok(m) if m.file_type().is_symlink() => std::fs::remove_file(&link)?,
            Ok(_) => continue,
            Err(_) => {}
        }
        link_dir(&from, &link)?;
        names.push(name.to_string());
    }
    if names.is_empty() {
        return Ok(());
    }
    names.sort();
    let ignore = format!(
        "# Proton Studio links its skills here for Codex; they point into this machine's install.\n{}\n",
        names.join("\n")
    );
    let path = into.join(".gitignore");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(&ignore) {
        let kept = std::fs::read_to_string(&path).unwrap_or_default();
        let own = kept
            .lines()
            .filter(|l| !l.starts_with('#') && !names.iter().any(|n| n == l));
        let own: Vec<&str> = own.filter(|l| !l.is_empty()).collect();
        let text = if own.is_empty() {
            ignore
        } else {
            format!("{}\n{ignore}", own.join("\n"))
        };
        std::fs::write(path, text)?;
    }
    Ok(())
}

#[cfg(unix)]
fn link_dir(from: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(from, link)
}

#[cfg(windows)]
fn link_dir(from: &Path, link: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_dir(from, link)
}

/// The agent's arguments: Proton's tools for this run (Claude Code's plugin
/// when there is one), and how the session begins.
fn args(kind: &str, begin: Begin, exe: &str, dir: &str, plugin: Option<&Path>) -> Vec<String> {
    // Codex resumes with a command of its own, which takes the options too.
    let mut args = match (kind, begin) {
        ("codex", Begin::Continue) => vec!["resume".to_string(), "--last".to_string()],
        ("claude", Begin::Continue) => vec!["--continue".to_string()],
        _ => Vec::new(),
    };
    args.extend(if let (Some(plugin), "claude") = (plugin, kind) {
        vec!["--plugin-dir".to_string(), plugin.display().to_string()]
    } else if kind == "claude" {
        let config =
            json!({ "mcpServers": { "proton": { "command": exe, "args": ["mcp", dir] } } });
        vec!["--mcp-config".to_string(), config.to_string()]
    } else {
        // `-c key=value` takes TOML values; JSON strings and arrays of
        // strings are valid TOML.
        vec![
            "-c".to_string(),
            format!("mcp_servers.proton.command={}", json!(exe)),
            "-c".to_string(),
            format!("mcp_servers.proton.args={}", json!(["mcp", dir])),
        ]
    });
    // After `--`, so that no option before it takes the prompt as its value.
    if let Begin::New(Some(p)) = begin {
        args.extend(["--".into(), p.into()]);
    }
    args
}

/// Whether an agent that names its window `title` is at work: Claude Code and
/// Codex both begin the name with a spinner then, and only then.
pub fn at_work(title: &str) -> bool {
    title
        .chars()
        .next()
        .is_some_and(|c| matches!(c, '\u{2800}'..='\u{28ff}' | '◐'..='◓'))
}

#[cfg(test)]
mod tests {
    use super::{args, at_work, link_skills, Begin, SKILLS};
    use std::path::Path;

    #[test]
    fn codex_finds_proton_skills_in_the_project() {
        let plugin = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugin/skills");
        let dir = std::env::temp_dir().join(format!("proton-skills-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let own = dir.join(SKILLS).join("proton-cedar");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(dir.join(SKILLS).join(".gitignore"), "mine\n").unwrap();
        for _ in 0..2 {
            link_skills(&dir, &plugin).unwrap();
        }
        let linked = dir.join(SKILLS).join("proton-new-app");
        assert!(std::fs::symlink_metadata(&linked).unwrap().is_symlink());
        assert!(linked.join("SKILL.md").is_file());
        assert!(
            !std::fs::symlink_metadata(&own).unwrap().is_symlink(),
            "its own stays"
        );
        let ignore = std::fs::read_to_string(dir.join(SKILLS).join(".gitignore")).unwrap();
        assert!(ignore.starts_with("mine\n# Proton"), "{ignore}");
        assert!(ignore.contains("\nproton-new-app\n"), "{ignore}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_agent_continues_or_begins_with_a_request() {
        let plugin = Some(Path::new("/p"));
        let claude = |b| args("claude", b, "/bin/ps", "/app", plugin);
        assert_eq!(
            claude(Begin::Continue),
            ["--continue", "--plugin-dir", "/p"]
        );
        assert_eq!(
            claude(Begin::New(Some("hi"))),
            ["--plugin-dir", "/p", "--", "hi"]
        );
        let codex = args("codex", Begin::Continue, "/bin/ps", "/app", None);
        assert_eq!(&codex[..3], ["resume", "--last", "-c"]);
        assert!(codex[5].ends_with(r#"["mcp","/app"]"#), "{codex:?}");
        let bare = args("claude", Begin::New(None), "/bin/ps", "/app", None);
        assert_eq!(bare[0], "--mcp-config");
    }

    #[test]
    fn the_window_name_tells_an_agent_at_work() {
        for name in ["◐ Claude Code", "◑ Claude Code", "⠋ app", "⠂ Build the UI"] {
            assert!(at_work(name), "{name}");
        }
        for name in ["✳ Claude Code", "Claude Code", "app", ""] {
            assert!(!at_work(name), "{name}");
        }
    }
}
