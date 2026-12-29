//! How far an update is, read from what the installer writes on standard error:
//! its steps, the percentage of curl's bar and the layers Docker names.

use anyhow::{Context as _, Result};
use serde::Serialize;
use std::collections::BTreeMap;
use std::io::Read;
use std::process::{Command, ExitStatus, Stdio};

/// How many lines of what went wrong are kept.
const ERRORS: usize = 10;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Progress {
    /// What is done now.
    pub step: String,
    /// How much of the step is done, in percent, where that is known.
    pub percent: Option<u8>,
}

impl Progress {
    pub fn step(name: &str) -> Self {
        Self {
            step: name.into(),
            percent: None,
        }
    }
}

#[derive(Default)]
struct Heard {
    now: Progress,
    /// The layers of an image: named, downloaded, unpacked.
    layers: BTreeMap<String, u8>,
    /// The last lines that say nothing of the progress.
    other: Vec<String>,
}

impl Heard {
    /// Take in a line; whether the progress is another now.
    fn hear(&mut self, line: &str) -> bool {
        let line = line.trim();
        let was = self.now.clone();
        if let Some(step) = line.strip_prefix("==> ") {
            self.now = Progress::step(step);
            self.layers.clear();
        } else if let Some((id, stage)) = layer(line) {
            if let Some(stage) = stage {
                let now = self.layers.entry(id.into()).or_default();
                *now = stage.max(*now);
            }
            let done: usize = self.layers.values().map(|s| usize::from(*s)).sum();
            self.now.percent = (done * 50)
                .checked_div(self.layers.len())
                .and_then(|p| u8::try_from(p).ok());
        } else if let Some(percent) = bar(line) {
            self.now.percent = Some(percent);
        } else if !line.is_empty() {
            self.other.push(line.into());
            if self.other.len() > ERRORS {
                self.other.remove(0);
            }
        }
        self.now != was
    }
}

/// `####    43.2%`, as `curl -#` draws it.
fn bar(line: &str) -> Option<u8> {
    let number = line.trim_start_matches('#').trim_start();
    let percent: f64 = number.strip_suffix('%')?.parse().ok()?;
    // Whole, and never more than there is.
    (0. ..=100.).contains(&percent).then_some(percent as u8)
}

/// `d1a2b3c4e5f6: Pull complete`, as `docker pull` says it without a
/// terminal: the layer, and how far it is when the line says so.
fn layer(line: &str) -> Option<(&str, Option<u8>)> {
    let (id, said) = line.split_once(": ")?;
    let ours = id.len() == 12 && id.chars().all(|c| c.is_ascii_hexdigit());
    ours.then_some((
        id,
        match said {
            "Pulling fs layer" => Some(0),
            "Download complete" => Some(1),
            "Pull complete" | "Already exists" => Some(2),
            _ => None,
        },
    ))
}

/// Run the installer: how it ended, what it said, and what went wrong. `tell`
/// hears each step, and each percent of it.
pub fn follow(
    command: &mut Command,
    mut tell: impl FnMut(&Progress),
) -> Result<(ExitStatus, String, String)> {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdout = child.stdout.take().context("no output")?;
    let mut stderr = child.stderr.take().context("no output")?;
    // Both at once: one that is not read holds the installer up.
    let said = std::thread::spawn(move || {
        let mut said = Vec::new();
        stdout.read_to_end(&mut said).map(|_| said)
    });
    let mut heard = Heard::default();
    let (mut line, mut some) = (Vec::new(), [0; 4096]);
    loop {
        let n = match stderr.read(&mut some) {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            // It ends all the same, which says how it went.
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        for b in &some[..n] {
            // curl draws its bar over the last one.
            if !matches!(b, b'\n' | b'\r') {
                line.push(*b);
            } else if heard.hear(&String::from_utf8_lossy(&std::mem::take(&mut line))) {
                tell(&heard.now);
            }
        }
    }
    heard.hear(&String::from_utf8_lossy(&line));
    let status = child.wait()?;
    let said = said.join().ok().context("reading what it said")??;
    let said = String::from_utf8_lossy(&said).trim().to_owned();
    Ok((status, said, heard.other.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(script: &str) -> (bool, String, String, Vec<(String, Option<u8>)>) {
        let mut told = Vec::new();
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        let (status, said, errors) =
            follow(&mut command, |p| told.push((p.step.clone(), p.percent))).unwrap();
        (status.success(), said, errors, told)
    }

    #[test]
    fn each_step_says_how_far_it_is() {
        let (ok, said, errors, told) = run(r"
            echo '==> Downloading Studio' >&2
            printf '\r#=#=#\r##   1.2%%\r##   1.9%%\r#### 100.0%%\n' >&2
            echo 'studio.tar.gz: OK'
            echo '==> Installing' >&2
            echo '==> Downloading atom' >&2
            echo '2.0.0: Pulling from absmach/atom' >&2
            echo 'aaaaaaaaaaaa: Already exists' >&2
            echo 'bbbbbbbbbbbb: Pulling fs layer' >&2
            echo 'bbbbbbbbbbbb: Verifying Checksum' >&2
            echo 'bbbbbbbbbbbb: Download complete' >&2
            echo 'bbbbbbbbbbbb: Pull complete' >&2
            echo installed");
        assert!(ok);
        assert_eq!(said, "studio.tar.gz: OK\ninstalled");
        assert_eq!(errors, "#=#=#\n2.0.0: Pulling from absmach/atom");
        let all = [
            ("Downloading Studio", None),
            ("Downloading Studio", Some(1)),
            ("Downloading Studio", Some(100)),
            ("Installing", None),
            ("Downloading atom", None),
            ("Downloading atom", Some(100)),
            ("Downloading atom", Some(50)),
            ("Downloading atom", Some(75)),
            ("Downloading atom", Some(100)),
        ];
        assert_eq!(told, all.map(|(s, p)| (s.to_string(), p)));
    }

    #[test]
    fn what_went_wrong_is_kept_without_the_progress() {
        let (ok, said, errors, _) = run(r"
            echo '==> Downloading Studio' >&2
            printf '\r##   1.2%%\r' >&2
            printf 'curl: (28) timed out\nerror: no files here' >&2
            exit 1");
        assert!(!ok);
        assert_eq!(said, "");
        assert_eq!(errors, "curl: (28) timed out\nerror: no files here");
        let (_, _, errors, _) = run("for i in $(seq 30); do echo line $i >&2; done");
        assert_eq!(errors.lines().count(), ERRORS);
        assert!(errors.ends_with("line 30"));
    }
}
