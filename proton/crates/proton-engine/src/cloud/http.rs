//! Requests to the cloud, by `curl`: it knows this machine's proxy and
//! certificates, and `update` needs it as well.

use anyhow::{bail, ensure, Context as _, Result};
use serde_json::Value;
use std::io::Write as _;
use std::process::{Command, Stdio};

pub enum Body<'a> {
    None,
    Json(Value),
    Form(&'a [(&'a str, &'a str)]),
}

/// Refuses an address that a token would travel to in the open.
pub fn safe(url: &str) -> Result<()> {
    let host = |rest: &str| {
        let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
        (!host.is_empty() && !host.contains('@')).then(|| host.to_string())
    };
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        bail!("`{url}` is not an address");
    }
    if url.strip_prefix("https://").and_then(host).is_some() {
        return Ok(());
    }
    let here = url.strip_prefix("http://").and_then(host);
    let name = here.as_deref().map(|h| match h.rfind(':') {
        Some(at) if !h.ends_with(']') => &h[..at],
        _ => h,
    });
    ensure!(
        matches!(name, Some("localhost" | "127.0.0.1" | "[::1]")),
        "`{url}` has to be an https address, or http on this machine"
    );
    Ok(())
}

/// `text` as a part of an address or a form.
pub fn escaped(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn form(fields: &[(&str, &str)]) -> String {
    let pair = |(k, v): &(&str, &str)| format!("{}={}", escaped(k), escaped(v));
    fields.iter().map(pair).collect::<Vec<_>>().join("&")
}

/// The status and the answer; null when that is not JSON.
pub fn ask(method: &str, url: &str, token: Option<&str>, body: Body) -> Result<(u16, Value)> {
    safe(url)?;
    let mut said = vec![
        ("url", url.to_string()),
        ("request", method.to_string()),
        ("proto", "=http,https".to_string()),
        ("connect-timeout", "10".to_string()),
        ("max-time", "60".to_string()),
        ("header", "Accept: application/json".to_string()),
        ("write-out", "\n%{http_code}".to_string()),
    ];
    if let Some(token) = token {
        said.push(("header", format!("Authorization: Bearer {token}")));
    }
    match body {
        Body::None => {}
        Body::Json(v) => {
            said.push(("header", "Content-Type: application/json".into()));
            said.push(("data-raw", v.to_string()));
        }
        Body::Form(fields) => said.push(("data-raw", form(fields))),
    }
    // Given as a file of settings on its input: every program on this machine
    // may see a command's arguments, and there are secrets among these.
    let settings: String = said.iter().map(|(k, v)| line(k, v)).collect();
    let mut child = Command::new("curl")
        .args(["--disable", "--silent", "--show-error", "--config", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("running curl, which Atom Cloud needs")?;
    let _ = (child.stdin.take().context("no input")?).write_all(settings.as_bytes());
    let out = child.wait_with_output()?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        bail!("Atom Cloud does not answer: {}", why.trim());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let (body, status) = text.rsplit_once('\n').context("no answer")?;
    Ok((
        status.parse().context("no status")?,
        serde_json::from_str(body).unwrap_or_default(),
    ))
}

fn line(name: &str, value: &str) -> String {
    let mut quoted = String::new();
    for c in value.chars() {
        match c {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            c => quoted.push(c),
        }
    }
    format!("{name} = \"{quoted}\"\n")
}

/// Why the cloud said no, in its own words when it has some.
pub fn why(status: u16, said: &Value, url: &str) -> String {
    let words = ["error_description", "error"]
        .iter()
        .find_map(|k| said[k].as_str());
    match (words, status) {
        (Some(words), _) => words.into(),
        (None, 502..=504) => format!("{url} is not up yet: try again in a moment"),
        (None, _) => format!("{url} answered {status}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_travels_only_where_nobody_listens() {
        for good in [
            "https://cloud.example.com",
            "http://localhost:9000/x",
            "http://127.0.0.1",
            "http://[::1]:9000",
        ] {
            assert!(safe(good).is_ok(), "{good}");
        }
        for bad in [
            "http://cloud.example.com",
            "http://localhost.example.com",
            "http://localhost@example.com",
            "https://",
            "ftp://localhost",
            "http://localhost:9000\nurl = x",
        ] {
            assert!(safe(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn what_is_said_to_curl_stays_one_value() {
        assert_eq!(line("data-raw", "a\"\n\\"), "data-raw = \"a\\\"\\n\\\\\"\n");
        assert_eq!(form(&[("a b", "c&d=é")]), "a%20b=c%26d%3D%C3%A9");
    }
}
