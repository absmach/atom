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

/// Atom did not say whether it did what it was asked, so it may have. Called
/// again under the same retry key, it is done once.
#[derive(Debug)]
pub struct Unanswered(String);

impl std::fmt::Display for Unanswered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}, so it may have been done", self.0)
    }
}

impl std::error::Error for Unanswered {}

/// Ask the running app on `port` for `path` with the `token` of a person.
fn ask(port: u16, token: &str, path: &str, body: Value) -> Result<Value> {
    let bearer = format!("Bearer {token}");
    let headers = [
        ("Content-Type", "application/json"),
        ("Authorization", bearer.as_str()),
    ];
    let a = http::ask(port, "POST", path, &headers, &body.to_string())
        .map_err(|e| Unanswered(format!("no answer ({e:#})")))?;
    let said = a.json();
    match (a.status, said["error"].as_str()) {
        // An answer that broke off is none.
        (200..=299, _) if said.is_null() => bail!(Unanswered("no whole answer".into())),
        (200..=299, _) => Ok(said),
        // It ran out of time, or lost its database, maybe as it wrote.
        (408 | 502..=504, why) => {
            bail!(Unanswered(format!(
                "{}: {}",
                a.status,
                why.unwrap_or(&a.body)
            )))
        }
        (500, Some(why @ "database error")) => bail!(Unanswered(format!("500: {why}"))),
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
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};

    #[test]
    fn a_call_without_an_answer_is_told_from_one_that_was_refused() {
        let to = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = to.local_addr().unwrap().port();
        let answers = [
            ("200 OK", r#"{"id":"1"}"#, None),
            ("200 OK", r#"{"id":"#, Some(true)),
            ("", "", Some(true)),
            (
                "504 Gateway Timeout",
                r#"{"error":"took too long"}"#,
                Some(true),
            ),
            ("500 Internal", r#"{"error":"database error"}"#, Some(true)),
            ("500 Internal", r#"{"error":"internal error"}"#, Some(false)),
            ("422 No", r#"{"error":"not enough"}"#, Some(false)),
        ];
        let sent = answers.map(|(status, body, _)| (status, body));
        let atom = std::thread::spawn(move || {
            for (status, body) in sent {
                let mut s = BufReader::new(to.accept().unwrap().0);
                let mut line = String::new();
                while s.read_line(&mut line).unwrap() > 2 {
                    line.clear();
                }
                s.read_exact(&mut [0; 2]).unwrap();
                if !status.is_empty() {
                    write!(s.get_mut(), "HTTP/1.0 {status}\r\n\r\n{body}").unwrap();
                }
            }
        });
        for (status, body, unanswered) in answers {
            let said = ask(port, "t", "/app/execute", json!({}));
            let was = said.err().map(|e| e.is::<Unanswered>());
            assert_eq!(was, unanswered, "{status} {body}");
        }
        atom.join().unwrap();
    }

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
