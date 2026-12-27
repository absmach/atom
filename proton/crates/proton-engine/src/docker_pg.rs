//! The project's Postgres: a service of its stack, its data in a volume so it
//! outlives restarts. The volume carries the server's major version, since one
//! major cannot read another's data.

use crate::stack::{self, Service};
use anyhow::{bail, Context as _, Result};
use serde_json::json;
use std::path::Path;
use std::time::{Duration, Instant};

/// The image Proton runs Postgres from, unless `PROTON_PG_IMAGE` names another.
pub const IMAGE: &str = "postgres:18.4-alpine";
/// The most shared memory its processes may use for the queries they work on
/// together. Docker's own 64 MB run out when many ask at once, and those
/// queries fail; what is not used is not taken.
pub const SHARED_MEMORY: &str = "1gb";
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

/// The project's database in the server.
const DATABASE: &str = "app";

fn service(dir: &Path) -> Service {
    Service::new(dir, "postgres")
}

fn port(container: &str) -> Result<u16> {
    let out = stack::docker(&["port", container, "5432/tcp"])?;
    out.lines()
        .find_map(|l| l.rsplit(':').next()?.parse().ok())
        .context("the project's Postgres publishes no port")
}

/// The port of the project's Postgres, when it runs.
fn running(dir: &Path) -> Result<Option<u16>> {
    match service(dir).container()? {
        Some((id, state)) if state == "running" => port(&id).map(Some),
        _ => Ok(None),
    }
}

/// What a running Atom calls itself on its connections.
const ATOM: &str = "atom";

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
    bail!(
        "the database is in use by a running app: stop it first, or reset it from Studio's Run tab"
    )
}

fn url(port: u16, db: &str) -> String {
    format!("postgres://postgres:{PASSWORD}@127.0.0.1:{port}/{db}")
}

/// Connect, waiting for a server just started to accept connections.
fn admin(port: u16) -> Result<postgres::Client> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match postgres::Client::connect(&url(port, "postgres"), postgres::NoTls) {
            Ok(c) => return Ok(c),
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(300)),
            Err(e) => return Err(e).context("the project's Postgres does not accept connections"),
        }
    }
}

/// Start the server, making it the first time; the port it listens on here.
fn serve(dir: &Path) -> Result<u16> {
    let ours = running(dir).context(
        "the project runs on Postgres in Docker; `database = \"sqlite\"` in proton.toml keeps \
         its data in a file",
    )?;
    if let Some(port) = ours {
        return Ok(port);
    }
    let volume = versioned("postgres", &image());
    let s = service(dir);
    s.write(
        json!({
            "image": image(),
            "environment": { "POSTGRES_PASSWORD": PASSWORD },
            "shm_size": SHARED_MEMORY,
            // From 18 the image keeps its data under a folder named after the
            // version, below this one; earlier ones in `data`.
            "volumes": [format!("{volume}:/var/lib/postgresql")],
            "ports": ["127.0.0.1::5432"],
        }),
        json!({ volume.clone(): {} }),
    )?;
    let made = s.ask(&["up", "-d"]);
    // Another program may have started it meanwhile.
    match running(dir)? {
        Some(port) => Ok(port),
        None => made.and_then(|()| bail!("the project's Postgres ended as it started")),
    }
}

/// Start the server, create the project's database when missing, and return
/// its URL.
pub fn start(dir: &Path) -> Result<String> {
    let (port, db) = (serve(dir)?, DATABASE);
    let mut c = admin(port)?;
    if !exists(&mut c, db)? {
        let made = c.batch_execute(&format!("CREATE DATABASE \"{db}\""));
        if made.is_err() && !exists(&mut c, db)? {
            made?;
        }
    }
    Ok(url(port, db))
}

/// Where the project's Atom, in the same stack, finds the database.
pub fn inside() -> String {
    format!("postgres://postgres:{PASSWORD}@postgres:5432/{DATABASE}?application_name={ATOM}")
}

/// The URL of the project's database when the server runs and has it.
pub fn find(dir: &Path) -> Result<Option<String>> {
    // Without Docker nothing runs in it.
    let Ok(Some(port)) = running(dir) else {
        return Ok(None);
    };
    let db = DATABASE;
    Ok(exists(&mut admin(port)?, db)?.then(|| url(port, db)))
}

fn exists(c: &mut postgres::Client, db: &str) -> Result<bool> {
    let found = c.query("SELECT 1 FROM pg_database WHERE datname = $1", &[&db])?;
    Ok(!found.is_empty())
}

/// Put a new database in the place of the project's. `fill` gets the new
/// one's URL, and then `may` the old one's; when either fails, the new one
/// goes and the old one stays.
pub fn replace<T>(
    dir: &Path,
    fill: impl FnOnce(&str) -> Result<T>,
    may: impl FnOnce(&str) -> Result<()>,
) -> Result<(String, T)> {
    let (port, db) = (serve(dir)?, DATABASE);
    let mut c = admin(port)?;
    not_in_use(&mut c, db)?;
    let new = format!("new.{db}");
    // Each on its own: these cannot run inside a transaction.
    c.batch_execute(&drop_sql(&new))?;
    c.batch_execute(&format!("CREATE DATABASE \"{new}\""))?;
    let filled = fill(&url(port, &new)).and_then(|filled| {
        may(&url(port, db))?;
        Ok(filled)
    });
    let filled = filled.inspect_err(|_| {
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
mod tests {
    use super::*;

    #[test]
    fn names_carry_the_major_version() {
        let v = |i| versioned("postgres", i);
        assert_eq!(v("postgres:18.4-alpine"), "postgres-18");
        assert_eq!(v("postgres:17"), "postgres-17");
        assert_eq!(v("localhost:5000/postgres:16-bookworm"), "postgres-16");
        assert_eq!(v("postgres:latest"), "postgres");
        assert_eq!(v("postgres"), "postgres");
    }
}
