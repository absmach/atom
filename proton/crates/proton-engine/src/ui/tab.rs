//! A page in the browser: what loads, and what went wrong.

use serde_json::Value;
use std::collections::HashSet;
use std::time::Instant;

/// A tab with cookies of its own.
pub struct Tab {
    pub(super) session: String,
    pub(super) target: String,
    pub(super) context: String,
    pub(super) loading: HashSet<String>,
    pub(super) quiet: Instant,
    /// What went wrong on the page since it was sent somewhere.
    pub wrong: Vec<String>,
}

impl Tab {
    /// Take in an event of the page's.
    pub(super) fn hear(&mut self, method: &Value, p: &Value) {
        let request = || p["requestId"].as_str().unwrap_or_default().to_string();
        match method.as_str().unwrap_or_default() {
            // A stream stays open: it is not loading.
            "Network.requestWillBeSent" if p["type"] != "EventSource" => {
                self.loading.insert(request());
                self.quiet = Instant::now();
            }
            "Network.loadingFinished" | "Network.loadingFailed" => {
                self.loading.remove(&request());
                self.quiet = Instant::now();
            }
            "Network.responseReceived" => {
                let status = p["response"]["status"].as_u64().unwrap_or(0);
                let url = p["response"]["url"].as_str().unwrap_or_default();
                if p["type"] == "EventSource" {
                    self.loading.remove(&request());
                }
                if status >= 400 && !url.ends_with("/favicon.ico") {
                    let path = url.splitn(4, '/').nth(3).unwrap_or_default();
                    self.add(format!("/{path} answered {status}"));
                }
            }
            "Runtime.exceptionThrown" => self.add(format!("an error was thrown: {}", thrown(p))),
            "Runtime.consoleAPICalled" if p["type"] == "error" => {
                let said: Vec<String> = p["args"].as_array().map_or(Vec::new(), |a| {
                    a.iter()
                        .map(|a| match &a["value"] {
                            Value::String(s) => s.clone(),
                            Value::Null => a["description"].as_str().unwrap_or("").into(),
                            v => v.to_string(),
                        })
                        .collect()
                });
                self.add(format!("the console says: {}", said.join(" ")));
            }
            "Log.entryAdded" if p["entry"]["level"] == "error" => {
                // Failed requests are told above, with their status.
                if p["entry"]["source"] != "network" {
                    let text = p["entry"]["text"].as_str().unwrap_or_default();
                    self.add(format!("the browser says: {text}"));
                }
            }
            _ => {}
        }
    }

    fn add(&mut self, what: String) {
        let what = match what.char_indices().nth(400) {
            Some((i, _)) => format!("{}…", &what[..i]),
            None => what,
        };
        if !self.wrong.contains(&what) {
            self.wrong.push(what);
        }
    }
}

pub(super) fn thrown(p: &Value) -> String {
    let d = &p["exceptionDetails"];
    d["exception"]["description"]
        .as_str()
        .or(d["text"].as_str())
        .unwrap_or("no reason given")
        .to_string()
}
