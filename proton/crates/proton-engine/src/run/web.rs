//! The app's own UI beside a run: its development server, as `ui/ui.toml`
//! says to start it, in a container with Node that follows the files of `ui/`,
//! and one address for it and Atom.

use super::gateway::Gateway;
use super::process::{self, Beside, Log, Process};
use super::Event;
use crate::stack::{self, Service};
use crate::ui::settings::Settings;
use anyhow::{Context as _, Result};
use serde_json::json;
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
/// The port the UI's server is told, in its container, and the one others
/// reach it at.
const PORTS: [u16; 2] = [5173, 5174];
/// Most development servers answer only their own machine, which in a
/// container is no one else: this passes on what comes from outside.
const FORWARD: &str = "const n = require('net');
n.createServer((a) => {
  const b = n.connect({ port: +process.env.PORT, host: 'localhost', autoSelectFamily: true });
  const end = () => { a.destroy(); b.destroy(); };
  a.on('error', end).on('close', end).pipe(b).on('error', end).on('close', end).pipe(a);
}).listen(+process.env.OUTSIDE, '0.0.0.0');";
/// Runs a command of `ui/ui.toml` with the package managers Node knows.
const SHELL: &str = "mkdir -p /tmp/bin && corepack enable --install-directory /tmp/bin
PATH=/tmp/bin:$PATH
[ -z \"$OUTSIDE\" ] || node -e \"$FORWARD\" &
exec sh -c \"$1\"";

pub struct Web {
    gateway: Gateway,
    canvas: Gateway,
    port: u16,
    /// The commands it runs with and what they install, and the server they
    /// started.
    runs: [String; 3],
    server: Option<Beside>,
    address: PathBuf,
}

impl Web {
    pub fn start(dir: &Path, atom: u16) -> Result<Self> {
        let port = process::free_port()?;
        Ok(Self {
            gateway: Gateway::start(atom, port)?,
            canvas: Gateway::canvas(atom, port, &dir.join("ui"))?,
            port,
            runs: Default::default(),
            server: None,
            address: dir.join(ADDRESS),
        })
    }

    pub fn address(&self) -> String {
        self.gateway.address()
    }

    /// Start the UI once its commands are there, and again when they or the
    /// packages it wants change.
    pub fn follow(&mut self, dir: &Path, tell: &Tell) {
        // Half-written settings are read on the next turn.
        let Ok(s) = Settings::load(dir) else { return };
        let package = fs::read_to_string(dir.join("ui/package.json")).unwrap_or_default();
        let runs = [s.install.trim().into(), s.dev.trim().into(), package];
        if runs == self.runs {
            return;
        }
        self.server = None;
        self.runs = runs.clone();
        forget(&self.address, &self.address());
        if runs[1].is_empty() {
            return tell(Event::NoUi("ui/ui.toml has no `dev` command yet".into()));
        }
        tell(Event::UiStarting);
        let (dir, tell, url) = (dir.to_path_buf(), tell.clone(), self.address());
        let canvas = Event::Canvas {
            url: self.canvas.address(),
            token: self.canvas.token.clone().unwrap_or_default(),
        };
        let (port, address) = (self.port, self.address.clone());
        self.server = Some(Beside::start(move |stopping| {
            let heard = tell.clone();
            let log: Log = Arc::new(move |line| heard(Event::Log(line)));
            let no = |e: anyhow::Error| tell(Event::NoUi(format!("{e:#}")));
            let service = Service::new(&dir, "web");
            match serve(&dir, &service, &runs, port, &log, stopping) {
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
            service.remove();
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

/// Say what the UI runs in, on `port` here.
fn describe(dir: &Path, service: &Service, dev: &str, port: u16) -> Result<()> {
    // Where it is here, as the canvas's marks name the files.
    let ui = dir.join("ui");
    let mut volumes = vec![stack::folder(&ui, &ui)];
    if !cfg!(target_os = "linux") {
        // Packages with programs of another system than the container's.
        let (own, there) = (dir.join(".proton/ui-modules"), ui.join("node_modules"));
        fs::create_dir_all(&own)?;
        fs::create_dir_all(&there)?;
        volumes.push(stack::folder(&own, &there));
    }
    service.write(
        json!({
            "image": stack::NODE,
            "user": stack::owner(dir)?,
            "init": true,
            "stop_grace_period": "2s",
            "working_dir": ui,
            "volumes": volumes,
            "ports": [format!("127.0.0.1:{port}:{}", PORTS[1])],
            "environment": {
                "HOME": "/tmp",
                "PORT": PORTS[0].to_string(),
                "OUTSIDE": PORTS[1].to_string(),
                "FORWARD": FORWARD,
                "ATOM_URL": "http://atom:8080",
                "COREPACK_ENABLE_DOWNLOAD_PROMPT": "0",
            },
            "entrypoint": ["sh", "-c", SHELL, "sh"],
            "command": [dev],
        }),
        json!({}),
    )
}

fn serve(
    dir: &Path,
    service: &Service,
    [install, dev, package]: &[String; 3],
    port: u16,
    log: &Log,
    stopping: &AtomicBool,
) -> Result<Process> {
    stack::pull(stack::NODE, |say| log(say))?;
    describe(dir, service, dev, port)?;
    if !install.is_empty() {
        let wants = format!("{install}\n{package}");
        let done = dir.join(INSTALLED);
        let there = package.is_empty() || dir.join("ui/node_modules").exists();
        if !there || fs::read_to_string(&done).unwrap_or_default() != wants {
            log(format!("Installing the UI: {install}"));
            let run = ["run", "--rm", "-T", "-e", "OUTSIDE=", service.service];
            let mut c = service.attached(&run);
            c.arg(install);
            Process::start(c, log)?
                .finish(stopping)
                .with_context(|| format!("`{install}`"))?;
            // Not what it was: installing may write the file anew.
            let package = fs::read_to_string(dir.join("ui/package.json")).unwrap_or_default();
            fs::write(&done, format!("{install}\n{package}"))?;
        }
    }
    let mut p = Process::start(service.up(), log)?;
    p.ready(port, "/", Duration::from_secs(120), stopping)
        .with_context(|| format!("`{dev}` should serve the UI on $PORT"))?;
    Ok(p)
}
