//! A Postgres server for the project, run by Studio with Docker: one
//! container for every project (`proton-studio-postgres-18`), its data in a
//! volume (`proton-studio-pgdata-18`) so it outlives restarts, and a database
//! per project, named after its folder. The names carry the server's major
//! version, since one major cannot read another's data: a container of an
//! earlier version is left as it is.

use anyhow::{bail, Context as _, Result};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

/// The image Proton runs Postgres from, unless `PROTON_PG_IMAGE` names another.
pub const IMAGE: &str = "postgres:18.4-alpine";
const PASSWORD: &str = "proton";

pub fn image() -> String {
    std::env::var("PROTON_PG_IMAGE").unwrap_or_else(|_| IMAGE.into())
}

/// `name` with the major version of `image`'s tag, as `name-18`; `name` alone
/// for a tag without one.
pub(crate) fn versioned(name: &str, image: &str) -> String {
    let tag = image.rsplit_once(':').map_or("", |(_, t)| t);
    let major: String = tag.chars().take_while(char::is_ascii_digit).collect();
    if major.is_empty() {
        name.into()
    } else {
        format!("{name}-{major}")
    }
}

pub fn container() -> String {
    versioned("proton-studio-postgres", &image())
}

pub fn volume() -> String {
    versioned("proton-studio-pgdata", &image())
}

/// The `docker run` Studio uses, to show it.
pub fn run_command() -> String {
    format!(
        "docker run -d --name {} -e POSTGRES_PASSWORD={PASSWORD} -v {}:/var/lib/postgresql -p 127.0.0.1::5432 {}",
        container(),
        volume(),
        image()
    )
}

fn docker(args: &[&str]) -> Result<String> {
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

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// Docker cannot be run; why.
    NoDocker(String),
    Missing,
    Stopped,
    Running {
        port: u16,
    },
}

pub fn state() -> State {
    match docker(&[
        "ps",
        "-a",
        "--filter",
        &format!("name=^{}$", container()),
        "--format",
        "{{.State}}",
    ]) {
        Err(e) => State::NoDocker(format!("{e:#}")),
        Ok(s) if s.is_empty() => State::Missing,
        Ok(s) if s == "running" => port().map_or(State::Stopped, |port| State::Running { port }),
        Ok(_) => State::Stopped,
    }
}

fn port() -> Result<u16> {
    let out = docker(&["port", &container(), "5432/tcp"])?;
    out.lines()
        .find_map(|l| l.rsplit(':').next()?.parse().ok())
        .context("the container publishes no port")
}

/// The project's database name: its folder's, in lower case, and a checksum
/// of where that is, since another project's folder may be called the same.
pub fn database(dir: &Path) -> String {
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

/// What a running Atom calls itself on its connections.
pub const ATOM: &str = "atom";

/// Fail when an Atom runs on `db`; one that is stopping is given a moment.
fn not_in_use(c: &mut postgres::Client, db: &str) -> Result<()> {
    for _ in 0..30 {
        let on = c.query(
            "SELECT 1 FROM pg_stat_activity WHERE datname = $1 AND application_name = $2 LIMIT 1",
            &[&db, &ATOM],
        )?;
        if on.is_empty() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    bail!("{db} is in use by a running app: stop it first, or reset it from Studio's Run tab")
}

pub fn url(port: u16, db: &str) -> String {
    format!("postgres://postgres:{PASSWORD}@127.0.0.1:{port}/{db}")
}

/// Connect, waiting for a server just started to accept connections.
fn admin(port: u16) -> Result<postgres::Client> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match postgres::Client::connect(&url(port, "postgres"), postgres::NoTls) {
            Ok(c) => return Ok(c),
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(300)),
            Err(e) => {
                return Err(e).context("the container's Postgres does not accept connections")
            }
        }
    }
}

/// Start the container, creating it the first time; the port it listens on.
fn serve() -> Result<u16> {
    match state() {
        State::NoDocker(e) => bail!(
            "{e}. The project runs on Postgres in Docker; `database = \"sqlite\"` in proton.toml \
             needs none"
        ),
        State::Missing => {
            let made = docker(&[
                "run",
                "-d",
                "--name",
                &container(),
                "-e",
                &format!("POSTGRES_PASSWORD={PASSWORD}"),
                // From 18 the image keeps its data under a folder named
                // after the version, below this one; earlier ones in `data`.
                "-v",
                &format!("{}:/var/lib/postgresql", volume()),
                "-p",
                "127.0.0.1::5432",
                &image(),
            ]);
            // Another program may have made it meanwhile.
            if made.is_err() && matches!(state(), State::Missing | State::NoDocker(_)) {
                made?;
            }
        }
        State::Stopped => {
            docker(&["start", &container()])?;
        }
        State::Running { .. } => {}
    }
    port()
}

/// Start the container, create the project's database when missing, and
/// return its URL.
pub fn start(db: &str) -> Result<String> {
    let port = serve()?;
    let mut c = admin(port)?;
    if !exists(&mut c, db)? {
        let made = c.batch_execute(&format!("CREATE DATABASE \"{db}\""));
        if made.is_err() && !exists(&mut c, db)? {
            made?;
        }
    }
    Ok(url(port, db))
}

/// The URL of the project's database when the container runs and has it.
pub fn find(db: &str) -> Result<Option<String>> {
    let State::Running { port } = state() else {
        return Ok(None);
    };
    Ok(exists(&mut admin(port)?, db)?.then(|| url(port, db)))
}

fn exists(c: &mut postgres::Client, db: &str) -> Result<bool> {
    let found = c.query("SELECT 1 FROM pg_database WHERE datname = $1", &[&db])?;
    Ok(!found.is_empty())
}

/// Put a new database in the place of the project's. `fill` gets the new
/// one's URL; when it fails, the new one goes and the old one stays.
pub fn replace<T>(db: &str, fill: impl FnOnce(&str) -> Result<T>) -> Result<(String, T)> {
    let port = serve()?;
    let mut c = admin(port)?;
    not_in_use(&mut c, db)?;
    // No project's database has a dot in its name.
    let new = format!("new.{db}");
    // Each on its own: these cannot run inside a transaction.
    c.batch_execute(&drop_sql(&new))?;
    c.batch_execute(&format!("CREATE DATABASE \"{new}\""))?;
    let filled = fill(&url(port, &new)).inspect_err(|_| {
        let _ = c.batch_execute(&drop_sql(&new));
    })?;
    c.batch_execute(&drop_sql(db))?;
    c.batch_execute(&format!("ALTER DATABASE \"{new}\" RENAME TO \"{db}\""))?;
    Ok((url(port, db), filled))
}

fn drop_sql(db: &str) -> String {
    format!("DROP DATABASE IF EXISTS \"{db}\" WITH (FORCE)")
}

#[cfg(test)]
pub fn drop_database(db: &str) -> Result<()> {
    Ok(admin(serve()?)?.batch_execute(&drop_sql(db))?)
}

/// Remove the container and its volume: every project's data in it.
pub fn remove() -> Result<()> {
    docker(&["rm", "-f", &container()])?;
    let _ = docker(&["volume", "rm", &volume()]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_carry_the_major_version() {
        let v = |i| versioned("proton-studio-postgres", i);
        assert_eq!(v("postgres:18.4-alpine"), "proton-studio-postgres-18");
        assert_eq!(v("postgres:17"), "proton-studio-postgres-17");
        assert_eq!(
            v("localhost:5000/postgres:16-bookworm"),
            "proton-studio-postgres-16"
        );
        assert_eq!(v("postgres:latest"), "proton-studio-postgres");
        assert_eq!(v("postgres"), "proton-studio-postgres");
    }

    #[test]
    fn a_database_is_named_after_the_project_folder() {
        let name = |p| database(Path::new(p));
        assert!(name("/x/examples/booking").starts_with("booking_"));
        assert!(name("/x/My App-2").starts_with("my_app_2_"));
        assert!(name("/x/-").starts_with("app_"));
        assert_ne!(name("/x/shop"), name("/y/shop"));
        assert_eq!(
            url(5432, "booking"),
            "postgres://postgres:proton@127.0.0.1:5432/booking"
        );
    }
}
