//! Atom's console beside a run: its development server, with the sign-in form
//! ready to be filled in.

use super::database::PASSWORD;
use super::process::{self, Beside, Log, Process};
use anyhow::{anyhow, Result};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// Start the console for Atom at `atom` beside the run, since its first page
/// takes a while; `ready` hears its address, or why there is none.
pub fn start(atom: String, log: Log, ready: impl Fn(Result<String>) + Send + 'static) -> Beside {
    Beside::start(move |stopping| match serve(&atom, &log, stopping) {
        Ok((mut process, url)) => {
            ready(Ok(url));
            if let Some(why) = process.stay(stopping) {
                ready(Err(anyhow!("{why}")));
            }
        }
        Err(e) => ready(Err(e)),
    })
}

fn serve(atom: &str, log: &Log, stopping: &AtomicBool) -> Result<(Process, String)> {
    let dir = process::console()?;
    let port = process::free_port()?;
    let mut c = process::command(&dir.join("node_modules/.bin/next"));
    c.args(["dev", "-H", "127.0.0.1", "-p", &port.to_string()])
        .current_dir(&dir)
        .env("ATOM_GRAPHQL_URL", format!("{atom}/graphql"))
        .env("ATOM_UI_DEV_PASSWORD", PASSWORD)
        .env("NEXT_TELEMETRY_DISABLED", "1");
    let mut p = Process::start(c, log)?;
    p.ready(port, "/login", Duration::from_secs(120), stopping)?;
    Ok((p, format!("http://127.0.0.1:{port}")))
}

/// The console's sign-in page, filled in for `who`, whoever is signed in now.
pub fn sign_in_url(console: &str, who: &str) -> String {
    format!("{console}/login?reauth=1&as={}", escape(who))
}

/// `text` as part of an address.
pub fn escape(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_escaped_in_the_address() {
        assert_eq!(
            sign_in_url("http://c", "Ana & Žo"),
            "http://c/login?reauth=1&as=Ana%20%26%20%C5%BDo"
        );
    }
}
