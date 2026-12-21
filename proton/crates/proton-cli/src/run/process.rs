//! The programs a run starts: where they are, how they start, and how they
//! are stopped together with whatever they started themselves.

use anyhow::{bail, Context as _, Result};
use std::collections::VecDeque;
use std::io::{BufRead as _, BufReader, Read};
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Told each line a program prints.
pub type Log = Arc<dyn Fn(String) + Send + Sync>;

/// Atom's own folder, when this was built from it.
fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

/// The Atom server: `ATOM_BIN`, else the newest one built in the repository.
pub fn atom() -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("ATOM_BIN").map(PathBuf::from) {
        return p
            .canonicalize()
            .with_context(|| format!("ATOM_BIN is {}", p.display()));
    }
    ["debug", "release"]
        .iter()
        .filter_map(|b| repository().join("target").join(b).join("atom").canonicalize().ok())
        .max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok())
        .context("no Atom server found: run `cargo build` in Atom's repository, or set ATOM_BIN to its program")
}

/// Atom's console, built: `ATOM_UI_DIR`, else what the repository's `ui` was
/// built to.
pub fn console() -> Result<PathBuf> {
    let dir =
        std::env::var_os("ATOM_UI_DIR").map_or_else(|| repository().join("ui/dist"), PathBuf::from);
    if !dir.join("index.html").exists() {
        bail!(
            "no console at {}: run `pnpm install` and `pnpm build` in Atom's repository, or set \
             ATOM_UI_DIR to a built console",
            dir.display()
        );
    }
    Ok(dir.canonicalize()?)
}

/// A port nobody listens on now.
pub fn free_port() -> Result<u16> {
    Ok(TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
        .local_addr()?
        .port())
}

/// Starts the program in this process's place, beside a watcher that stops
/// the group when our end of its input closes: when we end, however we do.
#[cfg(unix)]
const WATCHED: &str =
    "exec 3<&0; { cat <&3; kill -TERM 0; } >/dev/null 2>&1 & exec \"$@\" </dev/null 3<&-";

/// A command that runs `program`, to set up and give to [`Process::start`].
pub fn command(program: &Path) -> Command {
    #[cfg(unix)]
    {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", WATCHED, "sh"]).arg(program);
        c
    }
    #[cfg(not(unix))]
    Command::new(program)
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
    child: Child,
    last: Arc<Mutex<VecDeque<String>>>,
}

impl Process {
    pub fn start(mut command: Command, log: &Log) -> Result<Self> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // A group of its own, to stop what it starts with it.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command.spawn().context("starting a program")?;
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
                    if line.trim().is_empty() {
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
        !matches!(self.child.try_wait(), Ok(None))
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

    #[cfg(unix)]
    fn signal(&self, signal: &str) {
        let _ = Command::new("kill")
            .args([signal, "--", &format!("-{}", self.child.id())])
            .stderr(Stdio::null())
            .status();
    }
}

fn answers(port: u16, path: &str) -> bool {
    super::http::ask(port, "GET", path, &[], "").is_ok_and(|a| a.status == 200)
}

impl Drop for Process {
    /// Ask it to stop, and make it after five seconds.
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            self.signal("-TERM");
            let deadline = Instant::now() + Duration::from_secs(5);
            while !self.ended() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            self.signal("-KILL");
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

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
