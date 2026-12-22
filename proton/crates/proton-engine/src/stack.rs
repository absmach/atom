//! The project's containers: PostgreSQL, Atom and the app's UI, one Docker
//! Compose project named after the project's folder. Each service has a file
//! of its own in `.proton/stack/`, so that a change to one leaves the others
//! as they run.

use anyhow::{bail, ensure, Context as _, Result};
use proton_harness::process;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The UI's development server and build run in it.
pub const NODE: &str = "node:24-bookworm-slim";

/// Where the files of the stack are, in the project.
pub const STACK: &str = ".proton/stack";

/// The project's name in Docker: its folder's, in lower case, and a checksum
/// of where that is, since another project's folder may be called the same.
pub fn name(dir: &Path) -> String {
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let name: String = dir
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(40)
        .collect();
    let sum = crate::db::checksum(&dir.display().to_string()).to_lowercase();
    match name.trim_matches('_') {
        "" => format!("app_{}", &sum[..6]),
        n => format!("{n}_{}", &sum[..6]),
    }
}

/// What docker says to `args`.
pub fn docker(args: &[&str]) -> Result<String> {
    let out = Command::new("docker")
        .args(args)
        .output()
        .context("running docker: is it installed and on PATH?")?;
    if !out.status.success() {
        bail!(
            "docker {}: {}",
            args.first().unwrap_or(&""),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Get `image` when it is not here yet; `say` hears that it takes a while.
pub fn pull(image: &str, say: impl Fn(String)) -> Result<()> {
    if docker(&["image", "inspect", "--format", "{{.Id}}", image]).is_err() {
        // Docker that does not run says so here, not as a missing image.
        docker(&["version", "--format", "{{.Server.Version}}"])?;
        say(format!("Downloading {image}"));
        docker(&["pull", "-q", image])?;
    }
    Ok(())
}

/// One service of the project's stack.
pub struct Service {
    dir: PathBuf,
    pub service: &'static str,
}

impl Service {
    pub fn new(dir: &Path, service: &'static str) -> Self {
        Self {
            dir: dir.to_path_buf(),
            service,
        }
    }

    fn file(&self) -> PathBuf {
        self.dir.join(STACK).join(format!("{}.json", self.service))
    }

    /// Say what it is: a service of a Compose file, and the volumes it names.
    /// The values are taken as they are, a `$` too.
    pub fn write(&self, service: Value, volumes: Value) -> Result<()> {
        let mut all = json!({ "services": { self.service: service }, "volumes": volumes });
        plain(&mut all);
        let file = self.file();
        std::fs::create_dir_all(file.parent().context("a folder")?)?;
        std::fs::write(&file, serde_json::to_string_pretty(&all)?)
            .with_context(|| format!("writing {}", file.display()))
    }

    /// `docker compose` with `args`, on this service's file, given to `c`.
    fn compose(&self, mut c: Command, args: &[&str]) -> Command {
        c.args(["compose", "--progress", "quiet", "-p"])
            .arg(format!("proton-{}", name(&self.dir)))
            .arg("-f")
            .arg(self.file())
            .args(args)
            // The others are the project's too, in their own files.
            .env("COMPOSE_IGNORE_ORPHANS", "true")
            .env("COMPOSE_MENU", "false");
        c
    }

    /// The same for a [`Process`](crate::run::process::Process), which is
    /// stopped when this program ends, however it does.
    pub fn attached(&self, args: &[&str]) -> Command {
        self.compose(process::command(Path::new("docker")), args)
    }

    /// Run `docker compose` with `args` to its end.
    pub fn ask(&self, args: &[&str]) -> Result<()> {
        let out = self
            .compose(Command::new("docker"), args)
            .output()
            .context("running docker compose")?;
        ensure!(
            out.status.success(),
            "docker compose {}: {}",
            args.first().unwrap_or(&""),
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Ok(())
    }

    /// Start it anew and stay with it: what it prints comes out here.
    pub fn up(&self) -> Command {
        self.attached(&[
            "up",
            "--no-log-prefix",
            "--no-color",
            "--force-recreate",
            self.service,
        ])
    }

    /// Take its container away, if there is one.
    pub fn remove(&self) {
        if self.file().exists() {
            let _ = self.ask(&["rm", "-sf", self.service]);
        }
    }

    /// Its container and what that does (`running`, `exited`), if there is
    /// one.
    pub fn container(&self) -> Result<Option<(String, String)>> {
        let said = docker(&[
            "ps",
            "-a",
            "--filter",
            &format!(
                "label=com.docker.compose.project=proton-{}",
                name(&self.dir)
            ),
            "--filter",
            &format!("label=com.docker.compose.service={}", self.service),
            "--filter",
            "label=com.docker.compose.oneoff=False",
            "--format",
            "{{.ID}} {{.State}}",
        ])?;
        let first = said.lines().next().and_then(|l| l.split_once(' '));
        Ok(first.map(|(id, state)| (id.into(), state.into())))
    }
}

/// Compose reads `$` in a value as a variable: double each.
fn plain(v: &mut Value) {
    match v {
        Value::String(s) if s.contains('$') => *s = s.replace('$', "$$"),
        Value::Array(all) => all.iter_mut().for_each(plain),
        Value::Object(all) => all.values_mut().for_each(plain),
        _ => {}
    }
}

/// A folder of this machine in a container.
pub fn folder(from: &Path, to: &Path) -> Value {
    json!({ "type": "bind", "source": from, "target": to })
}

/// Who `dir` belongs to: what a container writes there is theirs too.
pub fn owner(dir: &Path) -> Result<Option<String>> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let m = dir.metadata()?;
        Ok(Some(format!("{}:{}", m.uid(), m.gid())))
    }
    #[cfg(not(unix))]
    Ok(None)
}

/// Take the network of the containers away, unless one is still on it: Docker
/// has room for a few dozen.
pub fn tidy(dir: &Path) {
    let _ = docker(&["network", "rm", &format!("proton-{}_default", name(dir))]);
}

/// Remove the project's containers and what its database keeps.
pub fn remove(dir: &Path) -> Result<()> {
    docker(&[
        "compose",
        "-p",
        &format!("proton-{}", name(dir)),
        "down",
        "-v",
    ])
    .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stack_is_named_after_the_project_folder() {
        let name = |p| name(Path::new(p));
        assert!(name("/x/examples/booking").starts_with("booking_"));
        assert!(name("/x/My App-2").starts_with("my_app_2_"));
        assert!(name("/x/-").starts_with("app_"));
        assert_ne!(name("/x/shop"), name("/y/shop"));
    }

    #[test]
    fn values_are_not_read_as_variables() {
        let mut v = json!({ "command": ["sh", "-c", "serve --port $PORT"], "n": 1 });
        plain(&mut v);
        assert_eq!(v["command"][2], "serve --port $$PORT");
    }
}
