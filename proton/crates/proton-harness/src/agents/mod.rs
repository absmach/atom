//! The agents that can be run without a window: how each is asked, and what
//! its output means.

mod claude;
mod codex;
mod opencode;
mod pi;

use crate::event::Event;
use serde::Serialize;
use serde_json::Value;

/// What is asked of an agent.
pub struct Ask<'a> {
    pub prompt: &'a str,
    /// A conversation to go on with, by the agent's own name for it.
    pub conversation: Option<&'a str>,
    /// As the agent names it; none for the one it is set to.
    pub model: Option<&'a str>,
}

/// What differs between agents, so that nobody has to guess.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Can {
    /// Says what a turn costs.
    pub cost: bool,
    /// What keeps it from doing more than work on the project.
    pub held_by: &'static str,
}

pub fn can(kind: &str) -> Can {
    match kind {
        "claude" => claude::CAN,
        "codex" => codex::CAN,
        "opencode" => opencode::CAN,
        _ => pi::CAN,
    }
}

/// The arguments that ask, without a window: those before its tools', and
/// those after.
pub fn args(kind: &str, ask: &Ask) -> (Vec<String>, Vec<String>) {
    let mut before = match kind {
        "claude" => claude::args(ask),
        "codex" => codex::args(ask),
        "opencode" => opencode::args(ask),
        _ => pi::args(ask),
    };
    if let Some(model) = ask.model {
        before.extend(["--model".into(), model.into()]);
    }
    // After `--`, so that no option takes the prompt as its value.
    (before, vec!["--".into(), ask.prompt.into()])
}

/// The arguments with which an agent in a terminal may write in the project
/// and use Proton's tools without a yes for each. OpenCode and Pi ask for
/// neither as they are.
pub fn agreed(kind: &str) -> &'static [&'static str] {
    match kind {
        "claude" => &["--permission-mode", "acceptEdits", claude::ALLOWED],
        "codex" => &[
            "--sandbox=workspace-write",
            "--ask-for-approval=on-request",
            "-c",
            codex::APPROVED,
        ],
        _ => &[],
    }
}

/// The arguments that ask one thing, to be answered in words alone: no tools
/// where the agent can go without, else only those that read. `fast` is for a
/// small question, where the agent has a small model known by name.
pub fn quick(kind: &str, prompt: &str, fast: bool) -> Vec<String> {
    let args: &[&str] = match kind {
        "claude" => &[
            "--print",
            "--verbose",
            "--output-format",
            "stream-json",
            "--tools=",
            "--strict-mcp-config",
            // How the person signs in may be in their settings; their hooks
            // would put words into the answer.
            "--setting-sources=user",
            "--settings={\"disableAllHooks\":true}",
            "--no-session-persistence",
        ],
        "codex" => &[
            "exec",
            "--json",
            "--skip-git-repo-check",
            "--ephemeral",
            "--sandbox=read-only",
        ],
        "opencode" => &["run", "--format", "json", "--agent", "plan"],
        _ => &["--mode", "json", "--no-tools", "--no-session"],
    };
    let mut args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    if fast && kind == "claude" {
        args.push("--model=haiku".into());
    }
    args.extend(["--".into(), prompt.into()]);
    args
}

/// What a line of output means.
type Read = fn(&Value, &mut Vec<Event>);
/// Whether a line says that all is done.
type Ends = fn(&Value) -> bool;

/// Reads one agent's output, a line at a time.
pub struct Reader {
    read: Read,
    /// Whether it said that it finished.
    pub finished: bool,
    ends: Ends,
}

impl Reader {
    pub fn of(kind: &str) -> Self {
        let (read, ends): (Read, Ends) = match kind {
            "claude" => (claude::read, claude::ends),
            "codex" => (codex::read, codex::ends),
            "opencode" => (opencode::read, opencode::ends),
            _ => (pi::read, pi::ends),
        };
        Self {
            read,
            ends,
            finished: false,
        }
    }

    /// What a line says. One that is not JSON is somebody else's, such as a
    /// warning of a library.
    pub fn line(&mut self, line: &str) -> Vec<Event> {
        let mut out = Vec::new();
        if let Ok(v) = serde_json::from_str::<Value>(line) {
            (self.read)(&v, &mut out);
            self.finished |= (self.ends)(&v);
        }
        out
    }
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

fn count(v: &Value) -> u64 {
    v.as_u64().unwrap_or_default()
}

/// Said, unless it is nothing.
fn say(v: &Value, out: &mut Vec<Event>) {
    let text = text(v);
    if !text.trim().is_empty() {
        out.push(Event::Text { text });
    }
}

/// The one argument that tells what a tool is used for.
fn about(input: &Value) -> String {
    const TELLING: [&str; 11] = [
        "file_path",
        "filePath",
        "path",
        "command",
        "cmd",
        "pattern",
        "query",
        "url",
        "name",
        "description",
        "prompt",
    ];
    let told = TELLING.iter().find_map(|k| input[k].as_str());
    told.map(|t| short(t, 300)).unwrap_or_default()
}

/// The words in `[{type: "text", text}]`, or in a plain string.
fn words(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => {
            let parts: Vec<&str> = parts.iter().filter_map(|p| p["text"].as_str()).collect();
            parts.join("\n")
        }
        _ => String::new(),
    }
}

/// The begin of a long text. The agent has all of it.
fn short(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_owned(),
    }
}

const OUTPUT: usize = 4000;

/// Its questions, where a tool asks them.
fn question(input: &Value, out: &mut Vec<Event>) {
    let asked = input["questions"].as_array().into_iter().flatten();
    let asked: Vec<&str> = asked.filter_map(|q| q["question"].as_str()).collect();
    if !asked.is_empty() {
        out.push(Event::Question {
            text: asked.join("\n"),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What each program itself printed for one script: a text, a file
    /// written, a command that fails, and "Done.", asked of a stand-in for a
    /// model.
    fn recorded(kind: &str, output: &str) -> Vec<Event> {
        let mut reader = Reader::of(kind);
        let events = output.lines().flat_map(|l| reader.line(l)).collect();
        assert!(reader.finished, "{kind} did not say that it finished");
        events
    }

    #[test]
    fn every_agent_says_the_same() {
        for (kind, output) in [
            ("opencode", include_str!("recorded/opencode.jsonl")),
            ("pi", include_str!("recorded/pi.jsonl")),
            ("claude", include_str!("recorded/claude.jsonl")),
            ("codex", include_str!("recorded/codex.jsonl")),
        ] {
            let events = recorded(kind, output);
            let said: Vec<&str> = events
                .iter()
                .filter_map(|e| match e {
                    Event::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(said, ["I write a file.", "Done."], "{kind}");
            let named = |e: &Event| matches!(e, Event::Conversation { id } if !id.is_empty());
            assert!(events.iter().any(named), "{kind}: {events:?}");
            let mut open = Vec::new();
            let mut ends = Vec::new();
            for e in &events {
                match e {
                    Event::Tool { id, about, .. } => {
                        assert!(!about.is_empty(), "{kind}: {e:?}");
                        open.push(id);
                    }
                    Event::ToolEnd { id, ok, .. } => {
                        assert!(open.contains(&id), "{kind}: {e:?}");
                        ends.push(*ok);
                    }
                    _ => {}
                }
            }
            assert_eq!(ends, [true, false], "{kind}: {events:?}");
            let used: u64 = events
                .iter()
                .map(|e| match e {
                    Event::Usage { output, .. } => *output,
                    _ => 0,
                })
                .sum();
            assert_eq!(used, 60, "{kind}");
        }
    }
}
