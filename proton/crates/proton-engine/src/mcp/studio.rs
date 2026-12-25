//! What Studio's pages do, as tools: the same operations on the same files,
//! so that an open Studio shows at once what an agent did with them. Not
//! here is what only a person may do: accept, undo, and wipe a database.

use crate::studio::{database, model, project::Open, tasks};
use crate::ui::{notes, theme};
use crate::{explore, reset};
use anyhow::{bail, Context as _, Result};
use proton_core::explore::Query;
use serde_json::{json, Value};
use std::path::Path;

/// Written after a tool changed the database: Studio watches it, as it cannot
/// watch the database of an app that runs.
pub const TOUCHED: &str = ".proton/database.touched";

/// How many rows an agent gets at most.
const MOST: usize = 100;

pub fn tools(dir: &Value) -> Vec<Value> {
    let object = |properties: Value, required: Value| json!({ "type": "object", "properties": properties, "required": required });
    let text = json!({ "type": "string" });
    vec![
        json!({ "name": "tasks", "description": "What the person asked for in Studio and left for you: takes the task that waits longest, and says how many wait after it. Call it when they say that something waits in Studio. Do what it asks, call `task_done`, and call this again until none waits.",
            "inputSchema": object(json!({ "dir": dir, "id": { "type": "integer", "description": "A task you took already, to read it again" } }), json!([])) }),
        json!({ "name": "task_done", "description": "Say that a task from Studio is done, by its number, with a line or two on what you did or why it cannot be done. The person reads it in Studio.",
            "inputSchema": object(json!({ "dir": dir, "id": { "type": "integer" }, "report": text }), json!(["id", "report"])) }),
        json!({ "name": "notes", "description": "The notes people left on the canvas that are not done, each with its screen, the element's place in the source and what is asked. Do them, and call `ui_note_done` for each.",
            "inputSchema": object(json!({ "dir": dir }), json!([])) }),
        json!({ "name": "model_change", "description": "Change the data model in its Cedar source, as Studio's Design page does, and compile it. `do`: save_field (model, name, type, optional; `old` to replace a field), remove_field (model, name), add_model (name), remove_model (name), set_index (model, fields, on). Types are String, Long, Bool, bigint, timestamp, date, duration, money, uuid, json, a model's name, or Set<Model>. For anything else edit the files.",
            "inputSchema": object(json!({
                "dir": dir,
                "do": { "type": "string", "enum": ["save_field", "remove_field", "add_model", "remove_model", "set_index"] },
                "model": text, "old": text, "name": text, "type": text,
                "optional": { "type": "boolean" },
                "fields": { "type": "array", "items": text },
                "on": { "type": "boolean" } }), json!(["do"])) }),
        json!({ "name": "theme", "description": "The CSS variables the app's whole UI is drawn with. With `set`, gives some of them other values, by name; a person can undo it on the canvas.",
            "inputSchema": object(json!({ "dir": dir, "set": { "type": "object", "additionalProperties": text } }), json!([])) }),
        json!({ "name": "database", "description": "The project's development database: its tables, and the migrations and seed files it does not have yet. With `apply`, runs those migrations and loads those seeds. It is never wiped here: ask the person to, in Studio.",
            "inputSchema": object(json!({ "dir": dir, "apply": { "type": "boolean" } }), json!([])) }),
        json!({ "name": "query", "description": "Rows of the development database by a SQL statement that changes nothing, at most 100. With `as`, only what that caller may read.",
            "inputSchema": object(json!({
                "dir": dir, "sql": text,
                "offset": { "type": "integer" }, "limit": { "type": "integer" },
                "as": object(json!({ "caller": text, "tenant": text }), json!(["caller"])) }), json!(["sql"])) }),
    ]
}

/// The answer of the tool `name`; none when it is not one of these.
pub fn call(dir: &Path, name: &str, args: &Value) -> Option<Result<Value>> {
    Some(match name {
        "tasks" => next_task(dir, args),
        "task_done" => task_done(dir, args),
        "notes" => open_notes(dir),
        "model_change" => model_change(dir, args),
        "theme" => themed(dir, args),
        "database" => of_database(dir, args),
        "query" => query(dir, args),
        _ => return None,
    })
}

fn next_task(dir: &Path, args: &Value) -> Result<Value> {
    let id = match &args["id"] {
        Value::Null => None,
        id => Some(id.as_u64().context("`id` is a task's number")?),
    };
    let (Some(task), waiting) = tasks::take(dir, id)? else {
        return Ok(json!({ "task": null, "waiting": 0 }));
    };
    let asked = task.about.with(&Open::new(dir.to_path_buf()), &task.text);
    Ok(json!({ "task": task.id, "asked": asked, "waiting": waiting }))
}

fn task_done(dir: &Path, args: &Value) -> Result<Value> {
    let id = args["id"].as_u64().context("which task: its number")?;
    tasks::done(dir, id, args["report"].as_str().unwrap_or_default())?;
    Ok(json!({ "done": id }))
}

fn open_notes(dir: &Path) -> Result<Value> {
    let all = notes::load(dir)?;
    let open = all.iter().filter(|n| n.state != notes::State::Done);
    let ids: Vec<u64> = open.map(|n| n.id).collect();
    if ids.is_empty() {
        return Ok(json!({ "open": [] }));
    }
    Ok(json!({ "open": ids, "asked": notes::ask(dir, &ids)? }))
}

fn model_change(dir: &Path, args: &Value) -> Result<Value> {
    let mut of = args.clone();
    if let Some(of) = of.as_object_mut() {
        of.remove("dir");
        of.entry("optional").or_insert(json!(false));
        of.entry("on").or_insert(json!(true));
    }
    let change: model::Change =
        serde_json::from_value(of).context("the change lacks what its `do` needs")?;
    let mut open = Open::new(dir.to_path_buf());
    change.make(&open)?;
    open.reload();
    let problems = open.project.as_ref().map(|p| &p.diagnostics);
    Ok(json!({ "ok": open.schema().is_some(), "problems": problems, "error": open.error }))
}

fn themed(dir: &Path, args: &Value) -> Result<Value> {
    if !args["set"].is_null() {
        let set = serde_json::from_value(args["set"].clone())
            .context("`set` is an object of names and values")?;
        theme::write(dir, &set)?;
    }
    Ok(json!(theme::load(dir)?))
}

fn of_database(dir: &Path, args: &Value) -> Result<Value> {
    let d = Open::new(dir.to_path_buf()).database();
    if args["apply"].as_bool().unwrap_or(false) {
        // Makes one, with its migrations and seeds, where there is none.
        let (mut c, _) = reset::open(dir, d)?;
        let done = database::apply(&mut c, dir).and_then(|()| database::load_new(&mut c, dir));
        // Some of them may have gone in before one failed.
        std::fs::write(dir.join(TOUCHED), "")?;
        done?;
    }
    let Some(mut c) = reset::find(dir, d)? else {
        return Ok(json!({ "about": reset::describe(d), "exists": false }));
    };
    let tables: Vec<Value> = (explore::tables(&mut c)?.iter())
        .map(|t| json!({ "name": t.name, "rows": t.rows, "columns": t.columns.iter().map(|c| &c.name).collect::<Vec<_>>() }))
        .collect();
    let state = database::state(&mut c, dir);
    Ok(json!({ "about": reset::describe(d), "exists": true, "state": state, "tables": tables }))
}

fn query(dir: &Path, args: &Value) -> Result<Value> {
    let mut of = args.clone();
    if let Some(of) = of.as_object_mut() {
        of.remove("dir");
        if of.contains_key("write") {
            bail!("a query changes nothing here");
        }
    }
    let mut q: Query = serde_json::from_value(of).context("query takes sql, and optionally as")?;
    q.limit = q.limit.min(MOST);
    let open = Open::new(dir.to_path_buf());
    let mut c = reset::find(dir, open.database())?
        .context("there is no database yet: `database` with `apply` makes one")?;
    let page = explore::ask(&mut c, open.schema(), &q).map_err(anyhow::Error::from)?;
    Ok(json!(page))
}
