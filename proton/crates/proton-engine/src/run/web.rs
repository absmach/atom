//! The app's own UI beside a run: its development server, as `ui/ui.toml`
//! says to start it, in a container with Node that follows the files of `ui/`,
//! and one address for it and Atom.

use super::gateway::Gateway;
use super::process::{self, Beside, Log, Port, Process};
use super::{Event, Tell};
use crate::deploy;
use crate::stack::{self, Service, STACK};
use crate::ui::settings::Settings;
use anyhow::{Context as _, Result};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

/// Where a run keeps the address of its UI, for checks from elsewhere.
pub const ADDRESS: &str = ".proton/ui-address";
/// What was installed last, to install again only when it changed.
const INSTALLED: &str = ".proton/ui-installed";
/// The port the UI's server is told, in its container, and the one others
/// reach it at.
const PORTS: [u16; 2] = [5173, 5174];
/// Most development servers answer only their own machine, which in a
/// container is no one else: this passes on what comes from outside. Some
/// listen on one of the machine's two addresses and some on the other.
const FORWARD: &str = "const n = require('net');
const go = (a, [host, ...others]) => {
  let up = false;
  const b = n.connect(+process.env.PORT, host, () => { up = true; a.pipe(b).pipe(a); });
  a.on('close', () => b.destroy());
  b.on('error', () => {}).on('close', () => up || !others.length ? a.destroy() : go(a, others));
};
n.createServer((a) => go(a.on('error', () => {}), ['127.0.0.1', '::1']))
  .listen(+process.env.OUTSIDE, '0.0.0.0');";
/// Runs a command of `ui/ui.toml` with the package managers Node knows.
const SHELL: &str = "mkdir -p /tmp/bin && corepack enable --install-directory /tmp/bin
PATH=/tmp/bin:$PATH
[ -z \"$OUTSIDE\" ] || node -e \"$FORWARD\" &
exec sh -c \"$1\"";

pub struct Web {
    gateway: Gateway,
    canvas: Gateway,
    port: Port,
    /// The commands it runs with and what they install, and the server they
    /// started.
    runs: [String; 3],
    /// What the project's `compose.yaml` adds to its container.
    added: Option<Value>,
    /// Shown as it is built for production, not live.
    built: bool,
    server: Option<Beside>,
    address: PathBuf,
}

impl Web {
    pub fn start(dir: &Path, atom: &Port, built: bool) -> Result<Self> {
        let port = Port::free()?;
        Ok(Self {
            gateway: Gateway::start(atom.clone(), port.clone())?,
            canvas: Gateway::canvas(atom.clone(), port.clone(), &dir.join("ui"))?,
            port,
            runs: Default::default(),
            added: None,
            built,
            server: None,
            address: dir.join(ADDRESS),
        })
    }

    pub fn address(&self) -> String {
        self.gateway.address()
    }

    /// Show it built or live, from the start.
    pub fn show(&mut self, built: bool) {
        self.stop();
        self.built = built;
        self.runs = Default::default();
    }

    pub fn stop(&mut self) {
        self.server = None;
        forget(&self.address, &self.address());
    }

    /// Start the UI once its commands are there, and again when they or the
    /// packages it wants change, or what is `added` to its container.
    pub fn follow(&mut self, dir: &Path, added: Option<&Value>, tell: &Tell) {
        // Half-written settings are read on the next turn.
        let Ok(s) = Settings::load(dir) else { return };
        let package = fs::read_to_string(dir.join("ui/package.json")).unwrap_or_default();
        let built = self.built;
        let runs = match built {
            // It is built when asked for, not at each change.
            true => [String::new(), s.build.trim().into(), "built".into()],
            false => [s.install.trim().into(), s.dev.trim().into(), package],
        };
        if runs == self.runs && added == self.added.as_ref() {
            return;
        }
        self.server = None;
        self.runs = runs.clone();
        self.added = added.cloned();
        forget(&self.address, &self.address());
        if runs[1].is_empty() {
            let command = if built { "build" } else { "dev" };
            return tell(Event::NoUi(format!(
                "ui/ui.toml has no `{command}` command yet"
            )));
        }
        tell(Event::UiStarting(built));
        let (dir, tell, url) = (dir.to_path_buf(), tell.clone(), self.address());
        let canvas = Event::Canvas {
            url: self.canvas.address(),
            token: self.canvas.token.clone().unwrap_or_default(),
        };
        let (port, address) = (self.port.clone(), self.address.clone());
        let added = self.added.clone();
        self.server = Some(Beside::start(move |stopping| {
            let heard = tell.clone();
            let log: Log = Arc::new(move |line| heard(Event::Log(line)));
            let no = |e: anyhow::Error| tell(Event::NoUi(format!("{e:#}")));
            let service = Service::new(&dir, "web");
            let up = service.add(added.as_ref()).and_then(|()| match built {
                true => build(&dir, &service, &port, &log, stopping),
                false => serve(&dir, &service, &runs, &port, &log, stopping),
            });
            match up {
                Ok(mut p) => {
                    let _ = fs::write(&address, &url);
                    tell(Event::Ui(url.clone()));
                    // What is built has no marks for the canvas.
                    if !built {
                        tell(canvas.clone());
                    }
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
        self.stop();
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

/// Where npm keeps what it fetched, for every project of this person: a new
/// one then installs without fetching it all again. What a lockfile names is
/// checked against it. `None` where the container's user could not write there.
fn fetched(dir: &Path) -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    let all = base.join("proton/npm");
    fs::create_dir_all(&all).ok()?;
    let same = stack::owner(&all).ok()? == stack::owner(dir).ok()?;
    same.then_some(all)
}

/// Build the UI with the files of a deployment, and serve it on `port`.
fn build(
    dir: &Path,
    service: &Service,
    port: &Port,
    log: &Log,
    stopping: &AtomicBool,
) -> Result<Process> {
    let file = deploy::write_web(dir, STACK)?;
    let describe = || {
        service.write(
            json!({
                "build": { "context": dir, "dockerfile": file },
                "stop_grace_period": "2s",
                "ports": [format!("127.0.0.1:{}:80", port.get())],
            }),
            json!({}),
        )
    };
    describe()?;
    log("Building the UI".into());
    Process::start(service.attached(&["build", service.service]), log)?
        .finish(stopping)
        .context("the UI's build failed")?;
    process::on_free(std::slice::from_ref(port), log, || {
        describe()?;
        let mut p = Process::start(service.up(None), log)?;
        p.ready(port.get(), "/", Duration::from_secs(30), stopping)?;
        Ok(p)
    })
}

fn serve(
    dir: &Path,
    service: &Service,
    [install, dev, package]: &[String; 3],
    port: &Port,
    log: &Log,
    stopping: &AtomicBool,
) -> Result<Process> {
    stack::pull(stack::NODE, |say| log(say))?;
    describe(dir, service, dev, port.get())?;
    if !install.is_empty() {
        let wants = format!("{install}\n{package}");
        let done = dir.join(INSTALLED);
        let there = package.is_empty() || dir.join("ui/node_modules").exists();
        if !there || fs::read_to_string(&done).unwrap_or_default() != wants {
            log(format!("Installing the UI: {install}"));
            let mut c = service.attached(&["run", "--rm", "-T", "-e", "OUTSIDE="]);
            if let Some(all) = fetched(dir) {
                c.arg("-v").arg(format!("{}:/tmp/.npm", all.display()));
            }
            c.args([service.service, install.as_str()]);
            Process::start(c, log)?
                .finish(stopping)
                .with_context(|| format!("`{install}`"))?;
            // Not what it was: installing may write the file anew.
            let package = fs::read_to_string(dir.join("ui/package.json")).unwrap_or_default();
            fs::write(&done, format!("{install}\n{package}"))?;
        }
    }
    process::on_free(std::slice::from_ref(port), log, || {
        describe(dir, service, dev, port.get())?;
        let mut p = Process::start(service.up(None), log)?;
        p.ready(port.get(), "/", Duration::from_secs(120), stopping)
            .with_context(|| format!("`{dev}` should serve the UI on $PORT"))?;
        Ok(p)
    })
}
