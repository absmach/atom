//! One question to an agent, answered in words: it has no part of a project
//! before it and changes nothing.

use crate::agents::{self, Reader};
use crate::event::Event;
use crate::process::{self, Group};
use crate::{launch, turn};
use anyhow::{anyhow, bail, Result};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

/// The most a question may be: an argument of a program has a limit.
pub const MOST: usize = 120_000;

/// What `agent` says to `prompt`. `fast` for a small question, which a small
/// model answers well.
pub fn ask(agent: &str, prompt: &str, fast: bool, within: Duration) -> Result<String> {
    if prompt.len() > MOST {
        bail!("the question is too long: {} bytes", prompt.len());
    }
    let program = launch::program(agent).map_err(|e| anyhow!(e))?;
    // An empty folder, so that nothing near it finds its way into the answer.
    let folder = Folder::new()?;
    let mut command = process::command(&program);
    command
        .args(agents::quick(agent, prompt, fast))
        .current_dir(&folder.0);
    let mut group = Group::start(command)?;
    let (send, lines) = channel();
    let said = send.clone();
    let (out, err) = (group.stdout.take(), group.stderr.take());
    std::thread::spawn(move || turn::each_line(out, |l| drop(said.send(Ok(l)))));
    std::thread::spawn(move || turn::each_line(err, |l| drop(send.send(Err(l)))));
    let deadline = Instant::now() + within;
    let mut reader = Reader::of(agent);
    let (mut answer, mut complained, mut failed) = (Vec::new(), String::new(), None);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match lines.recv_timeout(left) {
            Ok(Ok(line)) => {
                for e in reader.line(&line) {
                    match e {
                        Event::Text { text } => answer.push(text),
                        Event::Failure { message } => failed = Some(message),
                        _ => {}
                    }
                }
                if reader.finished {
                    break;
                }
            }
            Ok(Err(line)) if !line.trim().is_empty() => complained = line,
            Ok(Err(_)) => {}
            Err(RecvTimeoutError::Timeout) => {
                bail!("{agent} gave no answer in {} seconds", within.as_secs())
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    if let Some(why) = failed {
        bail!("{agent}: {why}");
    }
    if answer.is_empty() {
        bail!("{agent} said nothing. {complained}");
    }
    Ok(answer.join("\n"))
}

struct Folder(std::path::PathBuf);

impl Folder {
    fn new() -> Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("proton-question-{}-{n}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
