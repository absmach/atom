//! The project's containers: PostgreSQL, Atom, the app's UI and the services
//! the project names itself, one Docker Compose project named after the
//! project's folder. Each service has a file of its own in `.proton/stack/`,
//! and the project's own ones have one together, so that a change to one
//! leaves the others as they run.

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

/// Have `c` run in the project's folder, wherever this program was started:
/// Studio's own folder says nothing of the project. `$PWD` goes with it, as
/// Compose files and scripts read that.
pub fn within(dir: &Path, mut c: Command) -> Command {
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    c.env("PWD", &dir).current_dir(dir);
    c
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
/// Its id, another once it is built or pulled again.
pub fn pull(image: &str, say: impl Fn(String)) -> Result<String> {
    let id = || docker(&["image", "inspect", "--format", "{{.Id}}", image]);
    id().or_else(|_| {
        // Docker that does not run says so here, not as a missing image.
        docker(&["version", "--format", "{{.Server.Version}}"])?;
        say(format!("Downloading {image}"));
        docker(&["pull", "-q", image])?;
        id()
    })
}

/// The commit `image` was built from, as its label says.
pub fn revision(image: &str) -> Option<String> {
    let label = r#"{{index .Config.Labels "org.opencontainers.image.revision"}}"#;
    let said = docker(&["image", "inspect", "--format", label, image]).ok()?;
    (said.len() >= 12 && said.chars().all(|c| c.is_ascii_hexdigit())).then_some(said)
}

/// One service of the project's stack.
pub struct Service {
    dir: PathBuf,
    pub service: &'static str,
}

impl Service {
    pub fn new(dir: &Path, service: &'static str) -> Self {
        Self {
            // Its files are named to programs that run in the folder itself.
            dir: dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf()),
            service,
        }
    }

    fn file(&self) -> PathBuf {
        self.dir.join(STACK).join(format!("{}.json", self.service))
    }

    /// What the project adds to it, in a file read after its own.
    fn added(&self) -> PathBuf {
        self.file().with_extension("added.json")
    }

    /// The name of the Compose project it is in.
    pub fn stack(&self) -> String {
        format!("proton-{}", name(&self.dir))
    }

    /// Say what it is: a service of a Compose file, and the volumes it names.
    /// The values are taken as they are, a `$` too.
    pub fn write(&self, service: Value, volumes: Value) -> Result<()> {
        self.write_with(service, volumes, &[])
    }

    /// The same, with the variables it takes from the shell, or from the file
    /// given to [`Self::up`]. One that neither has is empty.
    pub fn write_with(&self, service: Value, volumes: Value, from: &[&str]) -> Result<()> {
        let mut all = json!({ "services": { self.service: service }, "volumes": volumes });
        plain(&mut all);
        rotated(&mut all["services"][self.service]);
        for name in from {
            all["services"][self.service]["environment"][name] = format!("${{{name}:-}}").into();
        }
        self.put(&all)
    }

    /// Its Compose file, whole.
    pub fn put(&self, file: &Value) -> Result<()> {
        put(&self.file(), file)
    }

    /// Add to it what the Compose file `more` says of it, or nothing.
    pub fn add(&self, more: Option<&Value>) -> Result<()> {
        match more {
            Some(more) => put(&self.added(), more),
            None => {
                let _ = std::fs::remove_file(self.added());
                Ok(())
            }
        }
    }

    /// `docker compose` with `args`, on this service's files, given to `c`.
    fn compose(&self, c: Command, args: &[&str]) -> Command {
        let mut c = within(&self.dir, c);
        c.args(["compose", "--progress", "quiet", "-p", &self.stack()])
            .arg("-f")
            .arg(self.file());
        let added = self.added();
        if added.exists() {
            c.arg("-f").arg(added);
        }
        c.args(args)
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

    /// Start it anew and stay with it: what it prints comes out here. `env`
    /// is a file of variables, for those it takes.
    pub fn up(&self, env: Option<&Path>) -> Command {
        let env = env.and_then(Path::to_str).filter(|f| Path::new(f).exists());
        let mut args: Vec<&str> = env.into_iter().flat_map(|f| ["--env-file", f]).collect();
        args.extend([
            "up",
            "--no-log-prefix",
            "--no-color",
            "--force-recreate",
            self.service,
        ]);
        self.attached(&args)
    }

    /// The text of its files: the same, and it is made in the same way.
    pub fn text(&self) -> String {
        let read = |file| std::fs::read_to_string(file).unwrap_or_default();
        read(self.file()) + &read(self.added())
    }

    /// Start the container that [`Self::up`] made, as it was, and stay with
    /// it: in a third of the time. `None` when there is none that is stopped.
    pub fn again(&self) -> Option<Command> {
        let (id, state) = self.container().ok().flatten()?;
        let mut c = process::command(Path::new("docker"));
        c.args(["start", "--attach", &id]);
        (state == "exited").then_some(c)
    }

    /// Take its container away, if there is one.
    pub fn remove(&self) {
        if self.file().exists() {
            let _ = self.ask(&["rm", "-sf", self.service]);
        }
    }

    /// Take away the containers of all that its file names, the volumes
    /// without a name, and the file.
    pub fn remove_all(&self) {
        if self.file().exists() && self.ask(&["rm", "-sfv"]).is_ok() {
            let _ = std::fs::remove_file(self.file());
        }
    }

    /// Its container and what that does (`running`, `exited`), if there is
    /// one.
    pub fn container(&self) -> Result<Option<(String, String)>> {
        let said = docker(&[
            "ps",
            "-a",
            "--filter",
            &format!("label=com.docker.compose.project={}", self.stack()),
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

fn put(file: &Path, all: &Value) -> Result<()> {
    std::fs::create_dir_all(file.parent().context("a folder")?)?;
    std::fs::write(file, serde_json::to_string_pretty(all)?)
        .with_context(|| format!("writing {}", file.display()))
}

/// Docker keeps all that a container prints, for as long as there is the
/// container: keep the last 30 MB, unless the service says how its log is kept.
pub fn rotated(service: &mut Value) {
    if service["logging"].is_null() {
        service["logging"] = json!({
            "driver": "json-file",
            "options": { "max-size": "10m", "max-file": "3" },
        });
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

/// Take the networks of the containers away, but for one that something is
/// still on: Docker has room for a few dozen.
pub fn tidy(dir: &Path) {
    let of = format!("label=com.docker.compose.project=proton-{}", name(dir));
    let all = docker(&["network", "ls", "-q", "--filter", &of]).unwrap_or_default();
    for network in all.lines() {
        let _ = docker(&["network", "rm", network]);
    }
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

    #[test]
    fn a_log_does_not_grow_for_ever() {
        let mut v = json!({ "image": "a" });
        rotated(&mut v);
        assert_eq!(v["logging"]["options"]["max-size"], "10m");
        let mut own = json!({ "logging": { "driver": "none" } });
        rotated(&mut own);
        assert_eq!(own, json!({ "logging": { "driver": "none" } }));
    }
}
