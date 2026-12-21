//! Pi: `pi --mode json`.

use super::{about, count, say, short, text, words, Ask, Can, OUTPUT};
use crate::event::Event;
use serde_json::Value;

pub const CAN: Can = Can {
    cost: true,
    held_by: "nothing: it runs any command",
};

pub fn args(ask: &Ask) -> Vec<String> {
    let mut args = ["--mode", "json"].map(String::from).to_vec();
    if let Some(id) = ask.conversation {
        args.extend(["--session".into(), id.into()]);
    }
    args
}

pub fn read(v: &Value, out: &mut Vec<Event>) {
    match v["type"].as_str() {
        Some("session") => out.push(Event::Conversation { id: text(&v["id"]) }),
        Some("message_end") if v["message"]["role"] == "assistant" => {
            let m = &v["message"];
            let parts = m["content"].as_array().into_iter().flatten();
            for part in parts.filter(|p| p["type"] == "text") {
                say(&part["text"], out);
            }
            let used = &m["usage"];
            out.push(Event::Usage {
                input: count(&used["input"])
                    + count(&used["cacheRead"])
                    + count(&used["cacheWrite"]),
                output: count(&used["output"]),
                cost: used["cost"]["total"].as_f64(),
            });
            if m["stopReason"] == "error" {
                out.push(Event::Failure {
                    message: text(&m["errorMessage"]),
                });
            }
        }
        Some("tool_execution_start") => out.push(Event::Tool {
            id: text(&v["toolCallId"]),
            name: text(&v["toolName"]),
            about: about(&v["args"]),
        }),
        Some("tool_execution_end") => out.push(Event::ToolEnd {
            id: text(&v["toolCallId"]),
            ok: v["isError"] != true,
            output: short(&words(&v["result"]["content"]), OUTPUT),
        }),
        _ => {}
    }
}

pub fn ends(v: &Value) -> bool {
    v["type"] == "message_end" && v["message"]["stopReason"] == "stop"
}
