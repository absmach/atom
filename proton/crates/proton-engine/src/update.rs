//! A newer release of Studio and its command line: whether there is one, and
//! how this installation gets it. The release brings its own `install.sh`.
//! Everything else follows the program: Atom's image and the skills are those
//! of its version, and [`agents`] brings the plugin of coding agents along.

pub mod agents;
mod progress;
pub mod studios;

pub use progress::Progress;

use crate::studio::recent::setting;
use crate::CLI;
use anyhow::{bail, ensure, Context as _, Result};
use semver::Version;
use serde::Serialize;
use serde_json::Value;
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const RELEASES: &str = "https://api.github.com/repos/absmach/atom/releases?per_page=30";
pub const PAGE: &str = "https://github.com/absmach/atom/releases";

/// How this program was installed, and so how it is replaced.
#[derive(Debug, PartialEq)]
pub enum Installed {
    /// By `install.sh`, into this folder.
    Here(PathBuf),
    /// By something else, which is what a person has to use again.
    Otherwise(&'static str),
}

/// What there is, for a person to decide on.
#[derive(Debug, Serialize)]
pub struct Found {
    pub current: String,
    /// The newest release for this machine, when it is newer than this.
    pub newest: Option<String>,
    /// What to do by hand, where `update` cannot do it.
    pub by_hand: Option<&'static str>,
}

pub fn find() -> Result<Found> {
    let current = env!("CARGO_PKG_VERSION");
    let newest = newer(&releases()?, current, &machine())?;
    Ok(Found {
        current: current.into(),
        newest: newest.map(|v| v.to_string()),
        by_hand: match installed()? {
            Installed::Here(_) => None,
            Installed::Otherwise(how) => Some(how),
        },
    })
}

/// This machine, as the release names its files.
fn machine() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// `curl`, which the installer needs as well, and which knows this machine's
/// proxy and certificates.
fn fetch(url: &str) -> Result<Vec<u8>> {
    let out = Command::new("curl")
        .args(["-fsSL", "--connect-timeout", "5", "--max-time", "30", url])
        .stdin(Stdio::null())
        .output()
        .context("running curl, which `update` needs")?;
    ensure!(
        out.status.success(),
        "{url}: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(out.stdout)
}

fn releases() -> Result<Value> {
    serde_json::from_slice(&fetch(RELEASES)?).context("reading the list of releases")
}

/// The newest of `releases` that is newer than `current` and has files for
/// `machine`: those for macOS can come hours after the others. Who runs a
/// stable version is not offered a pre-release.
fn newer(releases: &Value, current: &str, machine: &str) -> Result<Option<Version>> {
    let current = Version::parse(current)?;
    let all = releases.as_array().context("no list of releases")?;
    Ok(all
        .iter()
        .filter(|r| r["draft"] != true)
        .filter_map(|r| {
            let version = Version::parse(r["tag_name"].as_str()?.strip_prefix('v')?).ok()?;
            let archive = format!("atom-{version}-{machine}.tar.gz");
            let files = r["assets"].as_array()?;
            files
                .iter()
                .any(|f| f["name"] == archive.as_str())
                .then_some(version)
        })
        .filter(|v| *v > current && (v.pre.is_empty() || !current.pre.is_empty()))
        .max())
}

pub fn installed() -> Result<Installed> {
    if std::env::var_os("APPIMAGE").is_some() {
        return Ok(Installed::Otherwise("download the new AppImage"));
    }
    let program = std::env::current_exe()?;
    Ok(of(&program.canonicalize().unwrap_or(program)))
}

fn of(program: &Path) -> Installed {
    let from_source = "pull the newest source, then run `make install`";
    let Some(prefix) = program.parent().and_then(Path::parent) else {
        return Installed::Otherwise(from_source);
    };
    if prefix.ends_with("Contents") {
        return Installed::Otherwise("download the new .dmg");
    }
    if prefix == Path::new("/usr") {
        return Installed::Otherwise("download the new .deb and install it");
    }
    match prefix.join("share/proton/plugin").is_dir() {
        true => Installed::Here(prefix.into()),
        false => Installed::Otherwise(from_source),
    }
}

/// The file that holds the version a person said "not now" to.
const LATER: &str = "studio-update-later";

/// Do not offer `version` again when Studio starts.
pub fn later(version: &str) -> Result<()> {
    let file = setting(LATER).context("no folder for settings")?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    Ok(std::fs::write(file, version)?)
}

/// Whether a person said "not now" to `version`.
pub fn is_later(version: &str) -> bool {
    let said = setting(LATER).and_then(|f| std::fs::read_to_string(f).ok());
    said.is_some_and(|s| s.trim() == version)
}

/// The installer of release `version`, to run on `prefix`. It asks on the
/// terminal, when there is one, before it changes the settings of an agent.
fn installer(version: &str, prefix: &Path) -> Result<(PathBuf, Command)> {
    // It goes into an address and a file name.
    let version = Version::parse(version)?;
    let script = fetch(&format!(
        "https://raw.githubusercontent.com/absmach/atom/v{version}/install.sh"
    ))?;
    let mut name = [0u8; 8];
    getrandom::fill(&mut name).map_err(|e| anyhow::anyhow!("{e}"))?;
    let dir = std::env::temp_dir().join(format!("atom-update-{:016x}", u64::from_ne_bytes(name)));
    // Refused when it is there: nobody else's file is run.
    std::fs::create_dir(&dir).with_context(|| format!("making {}", dir.display()))?;
    let file = dir.join("install.sh");
    std::fs::write(&file, script)?;
    let mut command = Command::new("sh");
    command.arg(&file).arg("--update").arg(prefix);
    Ok((dir, command))
}

/// Where `update` installs, or why it does not.
fn prefix() -> Result<PathBuf> {
    match installed()? {
        Installed::Here(prefix) => Ok(prefix),
        Installed::Otherwise(how) => {
            bail!("`{CLI} update` did not install this one: {how} ({PAGE})")
        }
    }
}

/// This installation, which nobody else updates until this is dropped: each
/// window of Studio and each `serve` has a server of its own, and `update` on
/// the terminal is one more.
pub struct Alone {
    pub prefix: PathBuf,
    held: File,
}

impl Drop for Alone {
    /// Closing the file is not enough: a program that another thread starts at
    /// this moment has a copy of it until it runs, and would keep the lock.
    fn drop(&mut self) {
        let _ = self.held.unlock();
    }
}

pub fn alone() -> Result<Alone> {
    hold(prefix()?)
}

fn hold(prefix: PathBuf) -> Result<Alone> {
    // Beside the plugin, which is there in what the installer wrote.
    let path = prefix.join("share/proton/update.lock");
    let file = File::create(&path).with_context(|| format!("opening {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(Alone { prefix, held: file }),
        Err(TryLockError::WouldBlock) => {
            bail!("it is being updated already, from another Studio or by `{CLI} update`")
        }
        Err(TryLockError::Error(e)) => {
            Err(e).with_context(|| format!("locking {}", path.display()))
        }
    }
}

/// Install release `version` in place of this one, with its output on the
/// terminal. With `yes` it asks nothing.
pub fn install(at: &Alone, version: &str, yes: bool) -> Result<()> {
    let (dir, mut command) = installer(version, &at.prefix)?;
    if yes {
        command.arg("--yes");
    }
    let status = command.status();
    let _ = std::fs::remove_dir_all(&dir);
    ensure!(status?.success(), "the installer of {version} failed");
    Ok(())
}

/// The same without a terminal: what the installer said. `tell` hears how far
/// it is.
pub fn install_quietly(at: &Alone, version: &str, tell: impl FnMut(&Progress)) -> Result<String> {
    let (dir, mut command) = installer(version, &at.prefix)?;
    // Without a session of its own it would ask on the terminal that Studio
    // was started from.
    command.env("ATOM_ASK", "no").stdin(Stdio::null());
    let done = progress::follow(&mut command, tell);
    let _ = std::fs::remove_dir_all(&dir);
    let (status, said, errors) = done?;
    ensure!(
        status.success(),
        "the installer of {version} failed: {errors}"
    );
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release(tag: &str, machines: &[&str]) -> Value {
        let version = tag.trim_start_matches('v');
        let files = machines
            .iter()
            .map(|m| json!({ "name": format!("atom-{version}-{m}.tar.gz") }));
        json!({ "tag_name": tag, "draft": false, "assets": files.collect::<Vec<_>>() })
    }

    fn found(all: &Value, current: &str, machine: &str) -> Option<String> {
        newer(all, current, machine).unwrap().map(|v| v.to_string())
    }

    #[test]
    fn the_newest_release_for_this_machine_is_offered() {
        let linux = "linux-x86_64";
        let both = [linux, "macos-aarch64"];
        let mut draft = release("v3.0.0", &both);
        draft["draft"] = true.into();
        let all = json!([
            draft,
            release("v2.0.0-rc.10", &[linux]),
            release("v2.0.0-rc.9", &both),
            release("v1.0.0", &[]),
        ]);
        let of = |current, machine| found(&all, current, machine);
        assert_eq!(of("2.0.0-rc.4", linux).as_deref(), Some("2.0.0-rc.10"));
        // Its files for a Mac are not there yet.
        assert_eq!(
            of("2.0.0-rc.4", "macos-aarch64").as_deref(),
            Some("2.0.0-rc.9")
        );
        assert_eq!(of("2.0.0-rc.4", "linux-riscv64"), None);
        assert_eq!(of("2.0.0-rc.10", linux), None);
        assert_eq!(of("2.0.0", linux), None);
    }

    #[test]
    fn a_stable_version_is_not_moved_to_a_pre_release() {
        let linux = "linux-x86_64";
        let all = json!([
            release("v2.1.0-rc.1", &[linux]),
            release("v2.0.1", &[linux])
        ]);
        assert_eq!(found(&all, "2.0.0", linux).as_deref(), Some("2.0.1"));
        assert_eq!(
            found(&all, "2.0.0-rc.4", linux).as_deref(),
            Some("2.1.0-rc.1")
        );
    }

    #[test]
    fn an_installation_is_updated_by_one_at_a_time() {
        let base = std::env::temp_dir().join(format!("proton-alone-{}", std::process::id()));
        let [here, other] = ["here", "other"].map(|name| base.join(name));
        for prefix in [&here, &other] {
            std::fs::create_dir_all(prefix.join("share/proton")).unwrap();
        }
        let first = hold(here.clone()).unwrap();
        let second = hold(here.clone()).err().unwrap().to_string();
        assert!(second.contains("being updated already"), "{second}");
        assert!(hold(other).is_ok());
        drop(first);
        assert!(hold(here).is_ok());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn only_what_the_installer_wrote_is_replaced() {
        let dir = std::env::temp_dir().join(format!("proton-update-{}", std::process::id()));
        let program = dir.join("bin/program");
        assert!(matches!(of(&program), Installed::Otherwise(_)));
        std::fs::create_dir_all(dir.join("share/proton/plugin")).unwrap();
        assert_eq!(of(&program), Installed::Here(dir.clone()));
        std::fs::remove_dir_all(&dir).unwrap();
        for other in [
            "/usr/bin/program",
            "/Applications/Atom Studio.app/Contents/MacOS/program",
        ] {
            assert!(matches!(of(Path::new(other)), Installed::Otherwise(_)));
        }
    }
}
