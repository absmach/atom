//! The Studios that are open from one installation: windows, and the servers
//! of `serve`. After an update they still are the old version, so they are
//! closed as a person would, which stops the apps and agents in them.

use anyhow::Result;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const WINDOW: &str = "atom-studio";
const SERVER: &str = "proton-server";
/// An app that runs in a container is given time to stop.
const PATIENCE: Duration = Duration::from_secs(30);

/// Those of the installation in `prefix`, by process; not this one.
pub fn open(prefix: &Path) -> Vec<u32> {
    let ours = [WINDOW, SERVER].map(|name| prefix.join("bin").join(name));
    let mut all = running();
    all.retain(|(pid, program)| *pid != std::process::id() && ours.contains(program));
    all.into_iter().map(|(pid, _)| pid).collect()
}

/// This user's processes and their programs. One whose file was replaced
/// meanwhile still has the name it was started by.
#[cfg(target_os = "linux")]
fn running() -> Vec<(u32, PathBuf)> {
    let Ok(all) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    all.flatten()
        .filter_map(|p| {
            let pid = p.file_name().to_str()?.parse().ok()?;
            let program = std::fs::read_link(p.path().join("exe")).ok()?;
            let name = program.to_str()?;
            Some((pid, name.strip_suffix(" (deleted)").unwrap_or(name).into()))
        })
        .collect()
}

#[cfg(not(target_os = "linux"))]
fn running() -> Vec<(u32, PathBuf)> {
    let out = Command::new("ps").args(["-xo", "pid=,comm="]).output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    text.unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let (pid, program) = line.trim().split_once(' ')?;
            Some((pid.parse().ok()?, program.trim().into()))
        })
        .collect()
}

/// Ask a process to end, as the system does when a person signs out.
fn end(pid: u32) {
    let _ = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .stderr(Stdio::null())
        .status();
}

/// Close all that are open but this one, and wait for it. Returns those that
/// are still there: none is killed, as it may be in the middle of something.
pub fn close(prefix: &Path) -> Vec<u32> {
    let mut left = open(prefix);
    left.iter().copied().for_each(end);
    let began = Instant::now();
    while !left.is_empty() && began.elapsed() < PATIENCE {
        std::thread::sleep(Duration::from_millis(200));
        let there = open(prefix);
        left.retain(|pid| there.contains(pid));
    }
    left
}

/// End this Studio too, once its last answer was sent.
pub fn close_this() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(1));
        end(std::process::id());
    });
}

/// Start `program` on `dir` once process `pid` has ended, which this one may
/// be: the shell that waits is not ended with it.
pub fn start_after(pid: u32, program: &Path, dir: &Path) -> Result<()> {
    let mut wait = Command::new("sh");
    wait.arg("-c")
        .arg("while kill -0 \"$1\" 2>/dev/null; do sleep 0.2; done; exec \"$2\" \"$3\"")
        .arg("sh")
        .arg(pid.to_string())
        .args([program, dir])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut wait, 0);
    wait.spawn()?;
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn only_the_studios_of_this_installation_are_closed() {
        let base = std::env::temp_dir().join(format!("proton-studios-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let start = |of: &str, name: &str| {
            let bin = base.join(of).join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            // A program that waits, by the name of ours: a shell, for what it
            // is told. `sleep` runs only by its own name on some systems.
            std::fs::copy("/bin/sh", bin.join(name)).unwrap();
            // Busy while a process that another test forks still has it open.
            (0..100)
                .find_map(|_| {
                    let mut program = Command::new(bin.join(name));
                    let started = program.stdin(Stdio::piped()).spawn();
                    if started.is_err() {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    started.ok()
                })
                .expect("a program that waits")
        };
        let mut window = start("here", WINDOW);
        let mut server = start("here", SERVER);
        let mut other = start("elsewhere", WINDOW);
        let mut tool = start("here", "atom");
        let base = base.canonicalize().unwrap();
        // The update has put new files in their place.
        std::fs::remove_file(base.join("here/bin").join(WINDOW)).unwrap();

        let mut found = open(&base.join("here"));
        found.sort_unstable();
        let mut both = [window.id(), server.id()];
        both.sort_unstable();
        assert_eq!(found, both);
        assert!(close(&base.join("here")).is_empty());
        assert!(window.try_wait().unwrap().is_some() && server.try_wait().unwrap().is_some());
        for still in [&mut other, &mut tool] {
            assert!(still.try_wait().unwrap().is_none());
            still.kill().unwrap();
            still.wait().unwrap();
        }
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn the_new_studio_starts_once_the_old_one_has_ended() {
        let dir = std::env::temp_dir().join(format!("proton-again-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut old = Command::new("sleep").arg("60").spawn().unwrap();
        // It makes this folder: there is no window to look at.
        let made = dir.join("opened");
        start_after(old.id(), Path::new("mkdir"), &made).unwrap();
        std::thread::sleep(Duration::from_millis(600));
        assert!(!made.exists());
        old.kill().unwrap();
        old.wait().unwrap();
        let began = Instant::now();
        while !made.exists() && began.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(made.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
