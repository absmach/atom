//! A Postgres server for the project, run by Studio with Docker: one
//! container for every project (`proton-studio-postgres`), its data in a
//! volume (`proton-studio-pgdata`) so it outlives restarts, and a database
//! per project, named after its folder.

use anyhow::{bail, Context as _, Result};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

pub const CONTAINER: &str = "proton-studio-postgres";
pub const VOLUME: &str = "proton-studio-pgdata";
const PASSWORD: &str = "proton";

pub fn image() -> String {
    std::env::var("PROTON_PG_IMAGE").unwrap_or_else(|_| "postgres:17-alpine".into())
}

/// The `docker run` Studio uses, to show it.
pub fn run_command() -> String {
    format!(
        "docker run -d --name {CONTAINER} -e POSTGRES_PASSWORD={PASSWORD} -v {VOLUME}:/var/lib/postgresql/data -p 127.0.0.1::5432 {}",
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
        &format!("name=^{CONTAINER}$"),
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
    let out = docker(&["port", CONTAINER, "5432/tcp"])?;
    out.lines()
        .find_map(|l| l.rsplit(':').next()?.parse().ok())
        .context("the container publishes no port")
}

/// The project's database name: its folder's, in lower case.
pub fn database(dir: &Path) -> String {
    let name: String = dir
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    match name.trim_matches('_') {
        "" | "postgres" | "template0" | "template1" => "app".into(),
        n => n.to_string(),
    }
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
        State::NoDocker(e) => bail!("{e}"),
        State::Missing => {
            docker(&[
                "run",
                "-d",
                "--name",
                CONTAINER,
                "-e",
                &format!("POSTGRES_PASSWORD={PASSWORD}"),
                "-v",
                &format!("{VOLUME}:/var/lib/postgresql/data"),
                "-p",
                "127.0.0.1::5432",
                &image(),
            ])?;
        }
        State::Stopped => {
            docker(&["start", CONTAINER])?;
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
    let exists = !c
        .query("SELECT 1 FROM pg_database WHERE datname = $1", &[&db])?
        .is_empty();
    if !exists {
        c.batch_execute(&format!("CREATE DATABASE \"{db}\""))?;
    }
    Ok(url(port, db))
}

/// Put a new database in the place of the project's. `fill` gets the new
/// one's URL; when it fails, the new one goes and the old one stays.
pub fn replace<T>(db: &str, fill: impl FnOnce(&str) -> Result<T>) -> Result<(String, T)> {
    let port = serve()?;
    let mut c = admin(port)?;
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

/// Drop the project's database and create it empty again.
pub fn purge(db: &str) -> Result<String> {
    let State::Running { port } = state() else {
        bail!("the container is not running")
    };
    let mut c = admin(port)?;
    // Each on its own: DROP DATABASE cannot run inside a transaction.
    c.batch_execute(&format!("DROP DATABASE IF EXISTS \"{db}\" WITH (FORCE)"))?;
    c.batch_execute(&format!("CREATE DATABASE \"{db}\""))?;
    Ok(url(port, db))
}

/// Remove the container and its volume: every project's data in it.
pub fn remove() -> Result<()> {
    docker(&["rm", "-f", CONTAINER])?;
    let _ = docker(&["volume", "rm", VOLUME]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_database_is_named_after_the_project_folder() {
        assert_eq!(database(Path::new("/x/examples/booking")), "booking");
        assert_eq!(database(Path::new("/x/My App-2")), "my_app_2");
        assert_eq!(database(Path::new("/x/postgres")), "app");
        assert_eq!(
            url(5432, "booking"),
            "postgres://postgres:proton@127.0.0.1:5432/booking"
        );
    }
}
