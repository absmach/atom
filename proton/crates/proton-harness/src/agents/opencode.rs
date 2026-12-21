//! OpenCode: `opencode run --format json`.

use super::{about, count, question, say, short, text, Ask, Can, OUTPUT};
use crate::event::Event;
use serde_json::Value;

pub const CAN: Can = Can {
    cost: true,
    held_by: "its own settings: by default it runs any command, and only asks to leave the folder, which is refused",
};

pub fn args(ask: &Ask) -> Vec<String> {
    let mut args = ["run", "--format", "json"].map(String::from).to_vec();
    if let Some(id) = ask.conversation {
        args.extend(["--session".into(), id.into()]);
    }
    args
}

pub fn read(v: &Value, out: &mut Vec<Event>) {
    let part = &v["part"];
    match v["type"].as_str() {
        // Every line names the conversation; one is enough for each step.
        Some("step_start") => out.push(Event::Conversation {
            id: text(&v["sessionID"]),
        }),
        Some("text") => say(&part["text"], out),
        // Told once, when it is over.
        Some("tool_use") => {
            let (id, state) = (text(&part["id"]), &part["state"]);
            question(&state["input"], out);
            out.push(Event::Tool {
                id: id.clone(),
                name: text(&part["tool"]),
                about: about(&state["input"]),
            });
            let left = state["metadata"]["metadata"]["exit"].as_i64().unwrap_or(0);
            let output = [&state["output"], &state["error"]].map(text).concat();
            out.push(Event::ToolEnd {
                id,
                ok: state["status"] == "completed" && left == 0,
                output: short(&output, OUTPUT),
            });
        }
        Some("step_finish") => {
            let used = &part["tokens"];
            out.push(Event::Usage {
                input: count(&used["input"])
                    + count(&used["cache"]["read"])
                    + count(&used["cache"]["write"]),
                output: count(&used["output"]) + count(&used["reasoning"]),
                cost: part["cost"].as_f64(),
            });
        }
        Some("error") => {
            let e = &v["error"];
            let said = [&e["data"]["message"], &e["message"], &e["name"]].map(text);
            out.push(Event::Failure {
                message: said.into_iter().find(|s| !s.is_empty()).unwrap_or_default(),
            });
        }
        _ => {}
    }
}

pub fn ends(v: &Value) -> bool {
    v["type"] == "step_finish" && v["part"]["reason"] != "tool-calls"
}
