//! Postgres sandbox: the generated Postgres tables and the test fixtures in
//! a fresh schema of a real server, and every test case run through the
//! generated Postgres filter with typed parameters, as an application would.
//!
//! The server is `--pg-url`, or a local container that Neutron starts with
//! Docker and keeps for the next run (`neutron-postgres`, image
//! `NEUTRON_PG_IMAGE`, default `postgres:17-alpine`). Remove it with
//! `docker rm -f neutron-postgres`.

use crate::sandbox::{inserts, map_params, probes, SqlCase, V};
use anyhow::{bail, Context, Result};
use neutron_core::cases::Suite;
use neutron_core::sql::{self, ident, Dialect};
use neutron_core::Schema;
use postgres::types::ToSql;
use postgres::{Client, NoTls};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const CONTAINER: &str = "neutron-postgres";

fn docker(args: &[&str]) -> Result<String> {
    let out = Command::new("docker")
        .args(args)
        .output()
        .context("running docker; is it installed and on PATH?")?;
    if !out.status.success() {
        bail!(
            "docker {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The URL of the local sandbox container, starting it if needed.
pub fn local_url() -> Result<String> {
    let running = docker(&["ps", "-q", "--filter", &format!("name=^{CONTAINER}$")])?;
    if running.is_empty() {
        let image = std::env::var("NEUTRON_PG_IMAGE").unwrap_or("postgres:17-alpine".into());
        // A stopped container of that name would block `run`.
        let _ = docker(&["rm", "-f", CONTAINER]);
        eprintln!("starting {image} as {CONTAINER} ...");
        docker(&[
            "run",
            "-d",
            "--name",
            CONTAINER,
            "-e",
            "POSTGRES_PASSWORD=neutron",
            "-p",
            "127.0.0.1::5432",
            &image,
        ])?;
    }
    let port = docker(&["port", CONTAINER, "5432/tcp"])?;
    let port = port
        .lines()
        .find_map(|l| l.rsplit(':').next())
        .context("no port published for the sandbox container")?;
    Ok(format!(
        "postgres://postgres:neutron@127.0.0.1:{port}/postgres"
    ))
}

fn connect(url: &str) -> Result<Client> {
    // A container just started takes a few seconds to accept connections.
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match Client::connect(url, NoTls) {
            Ok(c) => return Ok(c),
            Err(e) if Instant::now() < deadline => {
                let _ = e;
                std::thread::sleep(Duration::from_millis(300));
            }
            Err(e) => return Err(e).with_context(|| format!("connecting to {url}")),
        }
    }
}

/// A literal for a fixture value; fixtures are the project's own data.
fn lit(v: &V) -> String {
    match v {
        V::Null => "NULL".into(),
        V::Int(i) => i.to_string(),
        V::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
        V::Text(s) => format!("'{}'", s.replace('\'', "''")),
    }
}

pub struct PgSandbox {
    client: Client,
    schema: String,
}

impl PgSandbox {
    /// Connect (to `url`, or the local container), create a fresh schema and
    /// the project's tables in it.
    pub fn new(url: Option<&str>, schema: &Schema) -> Result<PgSandbox> {
        let url = match url {
            Some(u) => u.to_string(),
            None => local_url()?,
        };
        let mut client = connect(&url)?;
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let name = format!("neutron_{}_{nanos}", std::process::id());
        client.batch_execute(&format!("CREATE SCHEMA {name}; SET search_path TO {name};"))?;
        let sb = PgSandbox {
            client,
            schema: name,
        };
        let mut sb = sb;
        sb.client
            .batch_execute(&sql::ddl(schema, Dialect::Postgres))
            .context("creating tables")?;
        Ok(sb)
    }

    pub fn load(&mut self, schema: &Schema, suite: &Suite) -> Result<()> {
        for r in inserts(schema, suite)? {
            let vals: Vec<String> = r.vals.iter().map(lit).collect();
            let q = format!(
                "INSERT INTO {} ({}) VALUES ({})",
                ident(&r.table),
                r.cols.join(", "),
                vals.join(", ")
            );
            self.client
                .batch_execute(&q)
                .with_context(|| format!("inserting into {}", r.table))?;
        }
        Ok(())
    }

    /// Run every case through the generated Postgres filter.
    pub fn run(&mut self, schema: &Schema, suite: &Suite) -> Result<Vec<SqlCase>> {
        let mut out = Vec::new();
        for p in probes(schema, suite, Dialect::Postgres) {
            // `:name` becomes `$n::type`, so Postgres checks the filter with
            // the parameter types an application would bind.
            let mut args: Vec<Box<dyn ToSql + Sync>> = Vec::new();
            let mut casts: Vec<(String, String)> = Vec::new();
            for (i, (name, v)) in p.params.iter().enumerate() {
                let (ty, arg): (&str, Box<dyn ToSql + Sync>) = match v {
                    V::Text(s) => ("text", Box::new(s.clone())),
                    V::Bool(b) => ("boolean", Box::new(*b)),
                    V::Int(n) => ("bigint", Box::new(*n)),
                    V::Null if name.starts_with("role_") => ("boolean", Box::new(None::<bool>)),
                    V::Null => ("bigint", Box::new(None::<i64>)),
                };
                casts.push((name.clone(), format!("${}::{ty}", i + 1)));
                args.push(arg);
            }
            let q = map_params(&p.query, |n| {
                casts.iter().find(|(c, _)| c == n).map(|(_, r)| r.clone())
            });
            let allowed = !p.refused && {
                let refs: Vec<&(dyn ToSql + Sync)> = args.iter().map(|a| a.as_ref()).collect();
                let row = self
                    .client
                    .query_one(&q, &refs)
                    .with_context(|| format!("running\n{q}"))?;
                row.get::<_, bool>(0)
            };
            out.push(SqlCase {
                index: p.index,
                sql_allowed: allowed,
                eval_allowed: p.eval_allowed,
                expect: p.expect,
                sql: q,
            });
        }
        Ok(out)
    }
}

impl Drop for PgSandbox {
    fn drop(&mut self) {
        let _ = self
            .client
            .batch_execute(&format!("DROP SCHEMA {} CASCADE", self.schema));
    }
}

#[cfg(test)]
mod tests {
    use crate::sandbox::{map_params, param_names};

    #[test]
    fn rewrites_named_parameters() {
        let q = "SELECT 1 WHERE t.k = :caller_kind AND t.c = :caller AND x::text = ':caller' AND :caller > 0";
        assert_eq!(param_names(q), ["caller_kind", "caller"]);
        let q = map_params(q, |n| match n {
            "caller" => Some("$2::bigint".into()),
            "caller_kind" => Some("$1::text".into()),
            _ => None,
        });
        assert_eq!(
            q,
            "SELECT 1 WHERE t.k = $1::text AND t.c = $2::bigint AND x::text = ':caller' AND $2::bigint > 0"
        );
    }
}
