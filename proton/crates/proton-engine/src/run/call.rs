//! An operation of the app, tried on the app as it runs, as one of its people:
//! what they may do is Atom's to say, as for any call.

use super::http;
use super::look::sign_in;
use anyhow::{bail, Context as _, Result};
use proton_core::list::MAX_LIMIT;
use proton_core::operations::{InputType, Operation};
use proton_core::schema::Model;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

/// What a call answers when the code itself failed: why is in the app's log.
pub const BROKEN: &str = "500: the code is broken";

/// Ask the running app on `port` for `path` with the `token` of a person.
fn ask(port: u16, token: &str, path: &str, body: Value) -> Result<Value> {
    let bearer = format!("Bearer {token}");
    let headers = [
        ("Content-Type", "application/json"),
        ("Authorization", bearer.as_str()),
    ];
    let a = http::ask(port, "POST", path, &headers, &body.to_string())
        .context("no answer, so it may have been done. Called again as it is, it is done once")?;
    let said = a.json();
    match (a.status, said["error"].as_str()) {
        (200..=299, _) => Ok(said),
        (500, _) => bail!(BROKEN),
        (status, Some(why)) => bail!("{status}: {why}"),
        (status, None) => bail!("{status}: {}", a.body),
    }
}

/// What `of` takes, from what a person `typed`: what is empty and may be left
/// out is.
pub fn input(of: &Operation, typed: &BTreeMap<String, String>) -> Result<Value> {
    let mut out = Map::new();
    for (name, takes) in &of.input {
        let text = typed.get(name).map_or("", String::as_str);
        let value = match takes.ty {
            InputType::String if !takes.optional => json!(text),
            InputType::Bool if !takes.optional => json!(text == "true"),
            _ if text.is_empty() => continue,
            InputType::Long => {
                let n: Result<i64, _> = text.trim().parse();
                json!(n.with_context(|| format!("{name}: `{text}` is no whole number of 64 bits"))?)
            }
            InputType::Bool => json!(text == "true"),
            InputType::String | InputType::Enum { .. } | InputType::Record { .. } => json!(text),
        };
        out.insert(name.clone(), value);
    }
    Ok(Value::Object(out))
}

/// Someone of the app, in one of their tenants.
#[derive(serde::Deserialize)]
pub struct Caller {
    pub who: String,
    pub tenant: Option<String>,
}

/// Call `operation` on the record `id`. What it writes stays, once for each
/// `retry_key`.
pub fn call(
    port: u16,
    caller: &Caller,
    operation: &str,
    id: &str,
    input: Value,
    retry_key: &str,
) -> Result<Value> {
    let token = sign_in(port, &caller.who)?;
    let body = json!({
        "tenant_id": caller.tenant, "operation": operation, "id": id, "input": input,
        "retry_key": retry_key,
    });
    ask(port, &token, "/app/execute", body)
}

/// Some records of `model` that the caller may read, to choose one; with
/// `search`, those that have its words. Atom looks for them in the fields the
/// model says are searched; without any, this does in the texts of the first
/// thousand.
pub fn records(port: u16, caller: &Caller, model: &Model, search: &str) -> Result<Value> {
    let words = search.to_lowercase();
    let words: Vec<_> = words.split_whitespace().collect();
    let atom = model.searched().next().is_some() || !model.searches.is_empty();
    let own = !atom && !words.is_empty();
    let asked = (atom && !words.is_empty()).then_some(search);
    let body = json!({
        "tenant_id": caller.tenant, "model": model.name, "search": asked,
        "limit": if own { MAX_LIMIT } else { SHOWN as u32 },
    });
    let mut said = ask(port, &sign_in(port, &caller.who)?, "/app/list", body)?;
    if let (true, Some(items)) = (own, said["items"].as_array_mut()) {
        items.retain(|item| has(item, &words));
        items.truncate(SHOWN);
    }
    Ok(said)
}

/// How many records a choice shows.
const SHOWN: usize = 50;

/// Whether each of `words` is in some text of `item`.
fn has(item: &Value, words: &[&str]) -> bool {
    let texts = item.as_object().into_iter().flat_map(Map::values);
    let texts: Vec<_> = (texts.filter_map(Value::as_str))
        .map(str::to_lowercase)
        .collect();
    words.iter().all(|w| texts.iter().any(|t| t.contains(w)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_typed_is_sent_as_it_is() {
        let shop = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../examples/shop");
        let p = crate::operations::load(&shop).unwrap();
        let sent = |n: &str| {
            let typed = BTreeMap::from([("quantity".into(), n.into())]);
            input(&p.operations[0], &typed).map(|v| v.to_string())
        };
        // One more than a page could count to, and the ends.
        for n in [
            "9007199254740993",
            "9223372036854775807",
            "-9223372036854775808",
        ] {
            assert_eq!(sent(n).unwrap(), format!("{{\"quantity\":{n}}}"));
        }
        for n in ["9223372036854775808", "1.5", "two"] {
            assert!(sent(n).unwrap_err().to_string().contains("quantity"), "{n}");
        }
        assert_eq!(sent("").unwrap(), "{}");
    }

    #[test]
    fn a_record_is_found_by_words_in_any_of_its_texts() {
        let lamp = json!({ "id": "1", "name": "Desk Lamp", "note": "red", "stock": 3 });
        assert!(has(&lamp, &["lamp", "red"]));
        assert!(!has(&lamp, &["lamp", "blue"]));
    }
}
