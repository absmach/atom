//! Atom's console beside a run: its development server, with the sign-in form
//! ready to be filled in.

use super::database::PASSWORD;
use super::process::{self, Log, Process};
use anyhow::Result;
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use std::time::Duration;

/// The console's thread. Dropping it stops the console.
pub struct Console {
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Console {
    /// Start the console for Atom at `atom` on its own thread, since its first
    /// page takes a while; `ready` hears its address, or why there is none.
    pub fn start(
        atom: String,
        log: Log,
        stopping: Arc<AtomicBool>,
        ready: impl FnOnce(Result<String>) + Send + 'static,
    ) -> Self {
        let (stop, stopped) = mpsc::channel::<()>();
        let thread = std::thread::spawn(move || match serve(&atom, &log, &stopping) {
            Ok((_process, url)) => {
                ready(Ok(url));
                let _ = stopped.recv();
            }
            Err(e) => ready(Err(e)),
        });
        Self {
            stop: Some(stop),
            thread: Some(thread),
        }
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        self.stop = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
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
    let mut out = format!("{console}/login?reauth=1&as=");
    for b in who.bytes() {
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
