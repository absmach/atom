//! The coding agents installed on this machine: how each is started in the
//! project folder, with Proton's tools configured for that run only (nothing
//! is written to their settings). Claude Code loads Proton's plugin and Pi its
//! skills for the run; Codex and OpenCode have no such option, so the skills
//! are linked into the project's `.agents/skills`, where both find them.

use crate::agents::{self, Ask};
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The agents Studio can start: what each is called, and its program.
pub const AGENTS: [(&str, &str); 4] = [
    ("Claude Code", "claude"),
    ("Codex", "codex"),
    ("OpenCode", "opencode"),
    ("Pi", "pi"),
];

/// Set for the agents that Proton starts, and so for the `mcp` of
/// each: one without it is the person's own.
pub const INSIDE: &str = "PROTON_INSIDE";

/// A program to run in a terminal.
pub struct Command {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: HashMap<String, String>,
}

/// Find a program on PATH, or where per-user installs usually put it: an
/// app started from the desktop often has a shorter PATH than a shell.
pub fn find(program: &str) -> Option<PathBuf> {
    all(program).next()
}

/// [`find`], but for one that is in `dir`: whose files name programs, but do
/// not bring them.
pub fn find_outside(program: &str, dir: &Path) -> Option<PathBuf> {
    let dir = dir.canonicalize().ok()?;
    all(program).find(|p| p.canonicalize().is_ok_and(|p| !p.starts_with(&dir)))
}

fn all(program: &str) -> impl Iterator<Item = PathBuf> + '_ {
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
        .map(move |d| d.join(program))
        .filter(|p| p.is_file())
}

/// The program of an agent.
pub(crate) fn program(kind: &str) -> Result<PathBuf, String> {
    find(kind)
        .ok_or_else(|| format!("`{kind}` is not installed, or not on PATH or in ~/.local/bin"))
}

pub fn installed(program: &str) -> bool {
    find(program).is_some()
}

/// What the agent gets for a run, beside its own tools.
pub struct Tools {
    /// The program whose `mcp <folder>` is the MCP server.
    pub server: PathBuf,
    /// The folder with the skills, and what each agent loads them with.
    pub plugin: PathBuf,
}

/// How a session begins: afresh, maybe with a first request, or where the
/// last conversation in the folder left off.
#[derive(Clone, Copy)]
pub enum Begin<'a> {
    New(Option<&'a str>),
    /// Afresh, with a plan a person agreed to: it writes the project's files
    /// and uses Proton's tools without asking for each.
    Build(&'a str),
    Continue,
    /// Without a window: it answers and ends.
    Ask(&'a Ask<'a>),
}

/// The agent's command line, with Proton's MCP server and skills. A prompt is
/// the first thing the agent is asked.
pub fn command(kind: &str, dir: &Path, tools: &Tools, begin: Begin) -> Result<Command, String> {
    let (exe, dir_s) = (
        tools.server.display().to_string(),
        dir.display().to_string(),
    );
    let program = program(kind)?;
    let plugin = &tools.plugin;
    let mut env = HashMap::from([
        ("TERM".to_string(), "xterm-256color".to_string()),
        ("COLORTERM".to_string(), "truecolor".to_string()),
        (INSIDE.to_string(), "1".to_string()),
        // With `cwd`, or it would be the folder Studio was started in.
        ("PWD".to_string(), dir_s.clone()),
    ]);
    let has_plugin = plugin.join(".claude-plugin/plugin.json").exists();
    if matches!(kind, "codex" | "opencode") {
        link_skills(dir, &plugin.join("skills"))
            .map_err(|e| format!("cannot link Proton's skills into {SKILLS}: {e}"))?;
    }
    match kind {
        "claude" if has_plugin => {
            env.insert("PROTON_BIN".into(), exe.clone());
        }
        "opencode" => {
            let server = json!({ "type": "local", "command": [exe, "mcp", dir_s] });
            let config = json!({ "mcp": { "servers": { "proton": server } } });
            env.insert("OPENCODE_CONFIG_CONTENT".into(), config.to_string());
        }
        "pi" => {
            env.insert("PROTON_BIN".into(), exe.clone());
            env.insert("PROTON_PROJECT".into(), dir_s.clone());
        }
        _ => {}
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

/// Where Codex and OpenCode look for a project's own skills.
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
        "# Atom Studio links its skills here for Codex and OpenCode; they point into this machine's install.\n{}\n",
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
    let resume: &[&str] = match (begin, kind) {
        (Begin::New(_) | Begin::Build(_) | Begin::Ask(_), _) => &[],
        // Codex resumes with a command of its own, which takes the options too.
        (Begin::Continue, "codex") => &["resume", "--last"],
        (Begin::Continue, _) => &["--continue"],
    };
    let mut args: Vec<String> = resume.iter().map(|a| a.to_string()).collect();
    let mut last = Vec::new();
    if let Begin::Ask(ask) = begin {
        (args, last) = agents::args(kind, ask);
    }
    let within = |p: &Path, name: &str| p.join(name).display().to_string();
    args.extend(match (kind, plugin) {
        // A skill names files beside it, which are outside the project: they
        // are read without asking only where the folder is added.
        ("claude", Some(plugin)) => {
            let plugin = plugin.display().to_string();
            vec![
                "--plugin-dir".into(),
                plugin.clone(),
                "--add-dir".into(),
                plugin,
            ]
        }
        ("claude", None) => {
            let config =
                json!({ "mcpServers": { "proton": { "command": exe, "args": ["mcp", dir] } } });
            vec!["--mcp-config".into(), config.to_string()]
        }
        // Its background service keeps the settings it was started with; a
        // server of its own takes this run's.
        ("opencode", _) => vec!["--standalone".into()],
        ("pi", Some(plugin)) => vec![
            "--extension".into(),
            within(plugin, "pi/proton.ts"),
            "--skill".into(),
            within(plugin, "skills"),
        ],
        ("pi", None) => Vec::new(),
        // `-c key=value` takes TOML values; JSON strings and arrays of
        // strings are valid TOML.
        _ => vec![
            "-c".into(),
            format!("mcp_servers.proton.command={}", json!(exe)),
            "-c".into(),
            format!("mcp_servers.proton.args={}", json!(["mcp", dir])),
            // It gives its servers few of its own variables.
            "-c".into(),
            format!("mcp_servers.proton.env.{INSIDE}=\"1\""),
        ],
    });
    if let Begin::Build(_) = begin {
        args.extend(agents::agreed(kind).iter().map(|a| a.to_string()));
    }
    if let Begin::New(Some(p)) | Begin::Build(p) = begin {
        // After `--`, so that no option before it takes the prompt as its
        // value.
        let how = if kind == "opencode" { "--prompt" } else { "--" };
        args.extend([how.into(), p.into()]);
    }
    args.extend(last);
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
        assert!(ignore.starts_with("mine\n# Atom Studio"), "{ignore}");
        assert!(ignore.contains("\nproton-new-app\n"), "{ignore}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_agent_continues_or_begins_with_a_request() {
        let plugin = Some(Path::new("/p"));
        let claude = |b| args("claude", b, "/bin/ps", "/app", plugin);
        assert_eq!(
            claude(Begin::Continue),
            ["--continue", "--plugin-dir", "/p", "--add-dir", "/p"]
        );
        assert_eq!(
            claude(Begin::New(Some("hi"))),
            ["--plugin-dir", "/p", "--add-dir", "/p", "--", "hi"]
        );
        // What was agreed to is not asked again; other commands still are.
        let build = claude(Begin::Build("hi"));
        assert_eq!(build[4..6], ["--permission-mode", "acceptEdits"]);
        assert!(!build.iter().any(|a| a.contains("dangerously")));
        assert_eq!(build[build.len() - 2..], ["--", "hi"]);
        let codex = args("codex", Begin::Continue, "/bin/ps", "/app", None);
        assert_eq!(&codex[..3], ["resume", "--last", "-c"]);
        assert!(codex[5].ends_with(r#"["mcp","/app"]"#), "{codex:?}");
        let bare = args("claude", Begin::New(None), "/bin/ps", "/app", None);
        assert_eq!(bare[0], "--mcp-config");
        let of = |kind, b| args(kind, b, "/bin/ps", "/app", plugin);
        assert_eq!(
            of("opencode", Begin::New(Some("hi"))),
            ["--standalone", "--prompt", "hi"]
        );
        assert_eq!(
            of("pi", Begin::Continue),
            [
                "--continue",
                "--extension",
                "/p/pi/proton.ts",
                "--skill",
                "/p/skills"
            ]
        );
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
