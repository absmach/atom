//! The app's own UI beside a run: its development server, as `ui/ui.toml`
//! says to start it, and one address for it and Atom.

use super::gateway::Gateway;
use super::process::{self, Beside, Log, Process};
use super::Event;
use crate::ui::settings::Settings;
use anyhow::{Context as _, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

type Tell = Arc<dyn Fn(Event) + Send + Sync>;

/// Where a run keeps the address of its UI, for checks from elsewhere.
pub const ADDRESS: &str = ".proton/ui-address";
/// What was installed last, to install again only when it changed.
const INSTALLED: &str = ".proton/ui-installed";

pub struct Web {
    gateway: Gateway,
    canvas: Gateway,
    atom: u16,
    port: u16,
    /// The commands it runs with, and the server they started.
    commands: [String; 2],
    server: Option<Beside>,
    address: PathBuf,
}

impl Web {
    pub fn start(dir: &Path, atom: u16) -> Result<Self> {
        let port = process::free_port()?;
        Ok(Self {
            gateway: Gateway::start(atom, port)?,
            canvas: Gateway::canvas(atom, port, &dir.join("ui"))?,
            atom,
            port,
            commands: Default::default(),
            server: None,
            address: dir.join(ADDRESS),
        })
    }

    pub fn address(&self) -> String {
        self.gateway.address()
    }

    /// Start the UI once its commands are there, and again when they change.
    pub fn follow(&mut self, dir: &Path, tell: &Tell) {
        // Half-written settings are read on the next turn.
        let Ok(s) = Settings::load(dir) else { return };
        let commands = [s.install.trim().to_string(), s.dev.trim().to_string()];
        if commands == self.commands {
            return;
        }
        self.server = None;
        self.commands = commands.clone();
        forget(&self.address, &self.address());
        if commands[1].is_empty() {
            return tell(Event::NoUi("ui/ui.toml has no `dev` command yet".into()));
        }
        tell(Event::UiStarting);
        let (dir, tell, url) = (dir.to_path_buf(), tell.clone(), self.address());
        let canvas = Event::Canvas {
            url: self.canvas.address(),
            token: self.canvas.token.clone().unwrap_or_default(),
        };
        let (atom, port, address) = (self.atom, self.port, self.address.clone());
        self.server = Some(Beside::start(move |stopping| {
            let heard = tell.clone();
            let log: Log = Arc::new(move |line| heard(Event::Log(line)));
            let no = |e: anyhow::Error| tell(Event::NoUi(format!("{e:#}")));
            match serve(&dir, &commands, [atom, port], &log, stopping) {
                Ok(mut p) => {
                    let _ = fs::write(&address, &url);
                    tell(Event::Ui(url.clone()));
                    tell(canvas.clone());
                    if let Some(why) = p.stay(stopping) {
                        forget(&address, &url);
                        tell(Event::NoUi(why));
                    }
                }
                Err(e) => no(e),
            }
        }));
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        self.server = None;
        forget(&self.address, &self.address());
    }
}

/// Take away the file that says the UI is at `url`, unless another run's UI
/// wrote it since.
fn forget(file: &Path, url: &str) {
    if fs::read_to_string(file).is_ok_and(|t| t == url) {
        let _ = fs::remove_file(file);
    }
}

/// A command of `ui/ui.toml`, in `ui/`.
fn shell(dir: &Path, command: &str) -> std::process::Command {
    let mut c = process::command(Path::new("/bin/sh"));
    c.args(["-c", command]).current_dir(dir.join("ui"));
    c
}

fn serve(
    dir: &Path,
    [install, dev]: &[String; 2],
    [atom, port]: [u16; 2],
    log: &Log,
    stopping: &AtomicBool,
) -> Result<Process> {
    if !install.is_empty() {
        let package = dir.join("ui/package.json");
        let wants = format!(
            "{install}\n{}",
            fs::read_to_string(&package).unwrap_or_default()
        );
        let done = dir.join(INSTALLED);
        let there = !package.exists() || dir.join("ui/node_modules").exists();
        if !there || fs::read_to_string(&done).unwrap_or_default() != wants {
            log(format!("Installing the UI: {install}"));
            Process::start(shell(dir, install), log)?
                .finish(stopping)
                .with_context(|| format!("`{install}`"))?;
            fs::write(&done, wants)?;
        }
    }
    let mut c = shell(dir, dev);
    c.env("PORT", port.to_string())
        .env("ATOM_URL", format!("http://127.0.0.1:{atom}"));
    let mut p = Process::start(c, log)?;
    p.ready(port, "/", Duration::from_secs(120), stopping)
        .with_context(|| format!("`{dev}` should serve the UI on $PORT ({port})"))?;
    Ok(p)
}
