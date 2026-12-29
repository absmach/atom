//! Claude Code: `claude --print --output-format stream-json`.

use super::{about, count, question, say, short, text, words, Ask, Can, OUTPUT};
use crate::event::Event;
use serde_json::Value;

pub const CAN: Can = Can {
    cost: true,
    held_by: "edits and Proton's tools are allowed; a command that would need a yes is refused",
};

/// The plugin's tools, or those of the server by itself, and the commands that
/// do the same. Not those that a person decides on: `release --approve`,
/// `agent accept`, `deploy`, or `run --fresh`, which empties the database.
pub const ALLOWED: &str = "--allowedTools=mcp__plugin_atom_proton,mcp__proton,\
    Bash(atom guide:*),Bash(atom check:*),Bash(atom test:*),Bash(atom prove:*),\
    Bash(atom diff:*),Bash(atom matrix:*),Bash(atom explain:*),Bash(atom migrate:*),\
    Bash(atom seeds:*),Bash(atom ui:*)";

pub fn args(ask: &Ask) -> Vec<String> {
    let mut args: Vec<String> = [
        "--print",
        "--verbose",
        "--output-format",
        "stream-json",
        "--permission-mode",
        "acceptEdits",
        ALLOWED,
    ]
    .map(String::from)
    .to_vec();
    if let Some(id) = ask.conversation {
        args.extend(["--resume".into(), id.into()]);
    }
    args
}

pub fn read(v: &Value, out: &mut Vec<Event>) {
    let parts = || v["message"]["content"].as_array().into_iter().flatten();
    match v["type"].as_str() {
        Some("system") if v["subtype"] == "init" => out.push(Event::Conversation {
            id: text(&v["session_id"]),
        }),
        Some("assistant") => {
            for part in parts() {
                match part["type"].as_str() {
                    Some("text") => say(&part["text"], out),
                    Some("tool_use") => {
                        question(&part["input"], out);
                        out.push(Event::Tool {
                            id: text(&part["id"]),
                            name: text(&part["name"]),
                            about: about(&part["input"]),
                        });
                    }
                    _ => {}
                }
            }
        }
        Some("user") => {
            for part in parts().filter(|p| p["type"] == "tool_result") {
                out.push(Event::ToolEnd {
                    id: text(&part["tool_use_id"]),
                    ok: part["is_error"] != true,
                    output: short(&words(&part["content"]), OUTPUT),
                });
            }
        }
        Some("result") => {
            let used = &v["usage"];
            out.push(Event::Usage {
                input: count(&used["input_tokens"])
                    + count(&used["cache_read_input_tokens"])
                    + count(&used["cache_creation_input_tokens"]),
                output: count(&used["output_tokens"]),
                cost: v["total_cost_usd"].as_f64(),
            });
            if v["is_error"] == true {
                let why = [&v["result"], &v["subtype"]].map(text);
                out.push(Event::Failure {
                    message: why.into_iter().find(|w| !w.is_empty()).unwrap_or_default(),
                });
            }
        }
        _ => {}
    }
}

pub fn ends(v: &Value) -> bool {
    v["type"] == "result" && v["is_error"] != true
}
