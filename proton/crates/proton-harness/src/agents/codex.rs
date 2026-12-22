//! Codex: `codex exec --json`.

use super::{count, say, short, text, words, Ask, Can, OUTPUT};
use crate::event::Event;
use serde_json::Value;

pub const CAN: Can = Can {
    cost: false,
    held_by: "a sandbox: it can write only in the project, and has no network",
};

/// Proton's own tools need no yes.
pub const APPROVED: &str = "mcp_servers.proton.default_tools_approval_mode=\"approve\"";

pub fn args(ask: &Ask) -> Vec<String> {
    let mut args = vec!["exec".to_string()];
    if let Some(id) = ask.conversation {
        args.extend(["resume".into(), id.into()]);
    }
    args.extend(
        [
            "--json",
            "--skip-git-repo-check",
            // `exec resume` has no `--sandbox`.
            "-c",
            "sandbox_mode=\"workspace-write\"",
            "-c",
            APPROVED,
        ]
        .map(String::from),
    );
    args
}

pub fn read(v: &Value, out: &mut Vec<Event>) {
    let item = &v["item"];
    let kind = item["type"].as_str().unwrap_or_default();
    match v["type"].as_str() {
        Some("thread.started") => out.push(Event::Conversation {
            id: text(&v["thread_id"]),
        }),
        Some("item.started") => tool(kind, item, out),
        Some("item.completed") => match kind {
            "agent_message" => say(&item["text"], out),
            "error" if item["severity"] != "warning" => out.push(Event::Failure {
                message: text(&item["message"]),
            }),
            "command_execution" | "file_change" | "mcp_tool_call" | "web_search" => {
                // A change of files is told only once it is made.
                if kind == "file_change" {
                    tool(kind, item, out);
                }
                let failed = matches!(item["status"].as_str(), Some("failed" | "declined"));
                let output = match kind {
                    "command_execution" => text(&item["aggregated_output"]),
                    "mcp_tool_call" if !item["error"].is_null() => text(&item["error"]["message"]),
                    "mcp_tool_call" => words(&item["result"]["content"]),
                    _ => String::new(),
                };
                out.push(Event::ToolEnd {
                    id: text(&item["id"]),
                    ok: !failed,
                    output: short(&output, OUTPUT),
                });
            }
            _ => {}
        },
        Some("turn.completed") => out.push(Event::Usage {
            input: count(&v["usage"]["input_tokens"]),
            output: count(&v["usage"]["output_tokens"]),
            cost: None,
        }),
        Some("turn.failed") => out.push(Event::Failure {
            message: text(&v["error"]["message"]),
        }),
        Some("error") => out.push(Event::Failure {
            message: text(&v["message"]),
        }),
        _ => {}
    }
}

fn tool(kind: &str, item: &Value, out: &mut Vec<Event>) {
    let (name, about) = match kind {
        "command_execution" => ("shell".into(), text(&item["command"])),
        "mcp_tool_call" => (text(&item["tool"]), super::about(&item["arguments"])),
        "web_search" => ("web search".into(), text(&item["query"])),
        "file_change" => {
            let files = item["changes"].as_array().into_iter().flatten();
            let files: Vec<&str> = files.filter_map(|c| c["path"].as_str()).collect();
            ("edit".into(), files.join(", "))
        }
        _ => return,
    };
    out.push(Event::Tool {
        id: text(&item["id"]),
        name,
        about: short(&about, 300),
    });
}

pub fn ends(v: &Value) -> bool {
    v["type"] == "turn.completed"
}
