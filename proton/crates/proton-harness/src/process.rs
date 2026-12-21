//! Programs that are stopped with all they started.

use anyhow::{Context as _, Result};
use std::collections::{HashMap, HashSet};
use std::ops::{Deref, DerefMut};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Starts the program in this process's place, beside a watcher that stops
/// the group when our end of its input closes: when we end, however we do.
#[cfg(unix)]
const WATCHED: &str =
    "exec 3<&0; { cat <&3; kill -TERM 0; } >/dev/null 2>&1 & exec \"$@\" </dev/null 3<&-";

/// A command that runs `program`, to set up and give to [`Group::start`].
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

/// A program in a group of its own, with its output to read. Dropping it
/// stops it and what it started.
pub struct Group(Child);

impl Group {
    pub fn start(mut command: Command) -> Result<Self> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        Ok(Self(command.spawn().context("starting a program")?))
    }

    pub fn ended(&mut self) -> bool {
        !matches!(self.0.try_wait(), Ok(None))
    }
}

impl Deref for Group {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.0
    }
}

impl DerefMut for Group {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

#[cfg(unix)]
fn signal(signal: &str, whom: impl IntoIterator<Item = String>) {
    let whom: Vec<String> = whom.into_iter().collect();
    if !whom.is_empty() {
        let _ = Command::new("kill")
            .args([signal, "--"])
            .args(whom)
            .stderr(Stdio::null())
            .status();
    }
}

/// Every process that `of` started, and those started in turn: some put
/// theirs in groups of their own.
#[cfg(unix)]
fn started_by(of: u32) -> HashSet<u32> {
    let listed = Command::new("ps").args(["-A", "-o", "pid=,ppid="]).output();
    let text = listed.map(|o| o.stdout).unwrap_or_default();
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for line in String::from_utf8_lossy(&text).lines() {
        let mut ids = line.split_whitespace().map(str::parse);
        if let (Some(Ok(pid)), Some(Ok(parent))) = (ids.next(), ids.next()) {
            children.entry(parent).or_default().push(pid);
        }
    }
    let (mut all, mut next) = (HashSet::new(), vec![of]);
    while let Some(pid) = next.pop() {
        for child in children.remove(&pid).unwrap_or_default() {
            all.insert(child);
            next.push(child);
        }
    }
    all
}

impl Drop for Group {
    /// Ask it to stop, and make it after five seconds.
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            let id = self.0.id();
            let group = || [format!("-{id}")];
            let own = started_by(id);
            signal("-TERM", group());
            let deadline = Instant::now() + Duration::from_secs(5);
            while matches!(self.0.try_wait(), Ok(None)) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            signal("-KILL", group());
            signal("-KILL", own.iter().map(u32::to_string));
        }
        #[cfg(windows)]
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &self.0.id().to_string()])
            .output();
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
