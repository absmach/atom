//! The programs a run starts, and stops together with whatever they started
//! themselves.

use anyhow::{bail, Result};
use proton_harness::process::Group;
use std::collections::VecDeque;
use std::io::{BufRead as _, BufReader, Read};
use std::net::{Ipv4Addr, TcpListener};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Told each line a program prints.
pub type Log = Arc<dyn Fn(String) + Send + Sync>;

/// The image of Atom a run starts, unless `ATOM_IMAGE` names another: the one
/// tagged with Proton's version, which `make release` pushes. `:latest`
/// is main's, older than Proton apps.
pub const IMAGE: &str = concat!("ghcr.io/absmach/atom:", env!("CARGO_PKG_VERSION"));

pub fn image() -> String {
    std::env::var("ATOM_IMAGE")
        .ok()
        .filter(|i| !i.trim().is_empty())
        .unwrap_or_else(|| IMAGE.into())
}

/// A port nobody listens on now.
fn free_port() -> Result<u16> {
    Ok(TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
        .local_addr()?
        .port())
}

/// The port a container is reached at. Another program can take it before
/// Docker does: it then becomes another, for all who hold it.
#[derive(Clone)]
pub struct Port(Arc<AtomicU16>);

impl Port {
    pub fn free() -> Result<Self> {
        Ok(free_port()?.into())
    }

    pub fn get(&self) -> u16 {
        self.0.load(Ordering::Relaxed)
    }
}

impl From<u16> for Port {
    fn from(port: u16) -> Self {
        Self(Arc::new(port.into()))
    }
}

/// Start what listens on `ports`, again on others while one of them is taken.
pub fn on_free<T>(ports: &[Port], log: &Log, mut start: impl FnMut() -> Result<T>) -> Result<T> {
    for _ in 0..3 {
        match start() {
            Err(e) if taken(&e) => {
                log("Another program took the port: trying another".into());
                for p in ports {
                    p.0.store(free_port()?, Ordering::Relaxed);
                }
            }
            done => return done,
        }
    }
    start()
}

/// Whether Docker, not what runs in it, says why something did not start.
pub fn from_docker(e: &anyhow::Error) -> bool {
    e.root_cause()
        .to_string()
        .starts_with("Error response from daemon")
}

fn taken(e: &anyhow::Error) -> bool {
    let why = e.root_cause().to_string();
    from_docker(e)
        && (why.contains("address already in use") || why.contains("port is already allocated"))
}

/// Work on a thread of its own beside the run, which ends when this is
/// dropped: it watches the flag it gets.
pub struct Beside {
    stopping: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Beside {
    pub fn start(work: impl FnOnce(&AtomicBool) + Send + 'static) -> Self {
        let stopping = Arc::new(AtomicBool::new(false));
        let flag = stopping.clone();
        Self {
            stopping,
            thread: Some(std::thread::spawn(move || work(&flag))),
        }
    }
}

impl Drop for Beside {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

pub struct Process {
    child: Group,
    last: Arc<Mutex<VecDeque<String>>>,
}

impl Process {
    pub fn start(command: Command, log: &Log) -> Result<Self> {
        let mut child = Group::start(command)?;
        let last = Arc::new(Mutex::new(VecDeque::new()));
        let pipes: [Option<Box<dyn Read + Send>>; 2] = [
            child.stdout.take().map(|p| Box::new(p) as _),
            child.stderr.take().map(|p| Box::new(p) as _),
        ];
        for pipe in pipes.into_iter().flatten() {
            let (log, last) = (log.clone(), last.clone());
            std::thread::spawn(move || {
                let codes = regex::Regex::new("\x1b\\[[0-9;?]*[A-Za-z]").expect("a valid pattern");
                for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                    let line = codes.replace_all(&line, "").into_owned();
                    // The end of a container, which it has said the reason of.
                    let end = line.starts_with("Aborting on container exit")
                        || line.contains(" exited with code ");
                    if end || line.trim().is_empty() {
                        continue;
                    }
                    if let Ok(mut l) = last.lock() {
                        l.push_back(line.clone());
                        if l.len() > 30 {
                            l.pop_front();
                        }
                    }
                    log(line);
                }
            });
        }
        Ok(Self { child, last })
    }

    pub fn ended(&mut self) -> bool {
        self.child.ended()
    }

    /// Why it ended: its error, or the last it said.
    pub fn why(&self) -> String {
        std::thread::sleep(Duration::from_millis(100));
        let last = self.last.lock().map(|l| l.clone()).unwrap_or_default();
        // Next.js marks its errors with a cross.
        let error = last
            .iter()
            .map(|l| l.trim_start().trim_start_matches("⨯ "))
            .zip(&last)
            .rfind(|(text, l)| text.starts_with("Error") || l.contains('⨯'));
        error
            .map(|(text, _)| text)
            .or(last.back().map(String::as_str))
            .map(str::to_owned)
            .unwrap_or_else(|| "it ended without a word".into())
    }

    /// Wait until `path` on `port` answers 200, or `stopping` is set.
    pub fn ready(
        &mut self,
        port: u16,
        path: &str,
        within: Duration,
        stopping: &AtomicBool,
    ) -> Result<()> {
        let deadline = Instant::now() + within;
        while Instant::now() < deadline {
            if stopping.load(Ordering::Relaxed) {
                bail!("stopped");
            }
            if self.ended() {
                bail!("{}", self.why());
            }
            if answers(port, path) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        bail!("not ready after {} seconds", within.as_secs())
    }

    /// Wait until it ends by itself, and well.
    pub fn finish(&mut self, stopping: &AtomicBool) -> Result<()> {
        loop {
            if stopping.load(Ordering::Relaxed) {
                bail!("stopped");
            }
            match self.child.try_wait()? {
                Some(s) if s.success() => return Ok(()),
                Some(_) => bail!("{}", self.why()),
                None => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    }

    /// Stay with it until `stopping` is set; why, when it ends before.
    pub fn stay(&mut self, stopping: &AtomicBool) -> Option<String> {
        while !stopping.load(Ordering::Relaxed) {
            if self.ended() {
                return Some(self.why());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        None
    }
}

fn answers(port: u16, path: &str) -> bool {
    super::http::ask(port, "GET", path, &[], "").is_ok_and(|a| a.status == 200)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use proton_harness::process::command;
    use std::path::Path;
    use std::process::Stdio;

    fn sh(script: &str) -> Process {
        let mut c = command(Path::new("/bin/sh"));
        c.args(["-c", script]);
        Process::start(c, &(Arc::new(|_| {}) as Log)).unwrap()
    }

    #[test]
    fn an_early_end_says_why() {
        let mut p =
            sh("echo starting; printf '\\033[31mError\\033[0m: no database\\n' >&2; echo bye");
        let e = p
            .ready(
                free_port().unwrap(),
                "/",
                Duration::from_secs(5),
                &AtomicBool::new(false),
            )
            .unwrap_err();
        assert_eq!(e.to_string(), "Error: no database");
    }

    #[test]
    fn a_taken_port_becomes_another() {
        let log: Log = Arc::new(|_| {});
        let port = Port::free().unwrap();
        let (held, first) = (port.clone(), port.get());
        let mut tries = Vec::new();
        // Held, or the next free port may be the same.
        let _other = TcpListener::bind((Ipv4Addr::LOCALHOST, first));
        on_free(std::slice::from_ref(&port), &log, || {
            tries.push(port.get());
            match tries.len() {
                1 => bail!(
                    "Error response from daemon: failed to bind host port \
                     127.0.0.1:{first}/tcp: address already in use"
                ),
                _ => Ok(()),
            }
        })
        .unwrap();
        assert_eq!(tries.len(), 2);
        assert_ne!(tries[1], first);
        assert_eq!(held.get(), tries[1]);

        let mut tries = 0;
        let e = on_free(&[port], &log, || -> Result<()> {
            tries += 1;
            bail!("Error: P0109 unknown annotation")
        });
        assert!(e.is_err());
        assert_eq!(tries, 1);
    }

    #[test]
    fn our_end_stops_what_it_started() {
        let file = std::env::temp_dir().join(format!("proton_group_{}", std::process::id()));
        let p = sh(&format!("sleep 60 & echo $! > {}; wait", file.display()));
        let pid = loop {
            match std::fs::read_to_string(&file) {
                Ok(t) if t.ends_with('\n') => break t.trim().to_string(),
                _ => std::thread::sleep(Duration::from_millis(10)),
            }
        };
        // As when this program dies: nothing but its end of the pipe closes.
        let mut p = std::mem::ManuallyDrop::new(p);
        drop(p.child.stdin.take());
        let _ = p.child.wait();
        std::fs::remove_file(&file).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let alive = Command::new("kill")
            .args(["-0", &pid])
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(!alive.success());
    }
}
