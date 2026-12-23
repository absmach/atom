//! Postgres sandbox: the generated Postgres tables and the test fixtures in
//! a fresh schema of a real server, and every test case run through the
//! generated Postgres filter with typed parameters, as an application would.
//!
//! The server is `--pg-url`, or a local container that Proton starts with
//! Docker and keeps for the next run (`proton-postgres-18`, image
//! `PROTON_PG_IMAGE`, default [`crate::docker_pg::IMAGE`]; the name carries
//! the image's major version). Remove it with `docker rm -f proton-postgres-18`.

use crate::sandbox::{inserts, map_params, probes, ListCheck, SqlCase, V};
use anyhow::{bail, Context, Result};
use postgres::types::ToSql;
use postgres::{Client, NoTls};
use proton_core::cases::{self, Suite};
use proton_core::schema::FieldType;
use proton_core::sql::{ident, Dialect};
use proton_core::Schema;
use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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
    // One start at a time here; another program's start is told apart by
    // the name it took.
    static STARTING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    let image = crate::docker_pg::image();
    let container = crate::docker_pg::versioned("proton-postgres", &image);
    let container = container.as_str();
    let state = docker(&[
        "ps",
        "-a",
        "--filter",
        &format!("name=^{container}$"),
        "--format",
        "{{.State}}",
    ])?;
    // A stopped one is started again, not taken away: it may be another
    // program's, being started.
    let started =
        state == "running" || (!state.is_empty() && docker(&["start", container]).is_ok());
    if !started {
        eprintln!("starting {image} as {container} ...");
        let run = docker(&[
            "run",
            "-d",
            "--name",
            container,
            "-e",
            "POSTGRES_PASSWORD=proton",
            "-p",
            "127.0.0.1::5432",
            &image,
        ]);
        match run {
            Err(e) if format!("{e:#}").contains("is already in use") => {}
            r => {
                r?;
            }
        }
    }
    // One another program has just made may not have its port yet.
    let deadline = Instant::now() + Duration::from_secs(10);
    let port = loop {
        let port = docker(&["port", container, "5432/tcp"])
            .ok()
            .and_then(|out| {
                out.lines()
                    .find_map(|l| l.rsplit(':').next()?.parse::<u16>().ok())
            });
        match port {
            Some(p) => break p,
            None if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(200)),
            None => bail!("no port published for the sandbox container {container}"),
        }
    };
    let url = format!("postgres://postgres:proton@127.0.0.1:{port}/postgres");
    // A container just started takes connections only once it has made its
    // database, and drops them before; the others wait here meanwhile.
    connect(&url)?;
    Ok(url)
}

pub(crate) fn connect(url: &str) -> Result<Client> {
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
    /// The UUID columns, by table: on Atom ids are UUIDs, and a fixture's
    /// integer id stands for [`uuid_of`] it.
    uuids: std::collections::HashSet<(String, String)>,
    /// The array columns (roles), which fixtures give as JSON.
    arrays: std::collections::HashSet<(String, String)>,
}

/// The UUID an integer fixture id stands for, on a runtime with UUID ids.
fn uuid_of(n: i64) -> String {
    format!(
        "00000000-0000-4000-8000-{:012x}",
        (n as u64) & 0xffff_ffff_ffff
    )
}

impl PgSandbox {
    /// Connect (to `url`, or the local container), create a fresh schema and
    /// the tables of `ddl` in it.
    pub fn new(url: Option<&str>, ddl: &str) -> Result<PgSandbox> {
        let url = match url {
            Some(u) => u.to_string(),
            None => local_url()?,
        };
        let mut client = connect(&url)?;
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        // Two may be made at the same moment.
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("proton_{}_{nanos}_{n}", std::process::id());
        client.batch_execute(&format!("CREATE SCHEMA {name}; SET search_path TO {name};"))?;
        let mut sb = PgSandbox {
            client,
            schema: name,
            uuids: Default::default(),
            arrays: Default::default(),
        };
        sb.client.batch_execute(ddl).context("creating tables")?;
        let columns = |c: &mut Client,
                       ty: &str|
         -> Result<std::collections::HashSet<(String, String)>> {
            Ok(c.query(
                "SELECT table_name::text, column_name::text FROM information_schema.columns WHERE table_schema = current_schema() AND data_type = $1",
                &[&ty],
            )?
            .iter()
            .map(|r| (r.get(0), r.get(1)))
            .collect())
        };
        sb.uuids = columns(&mut sb.client, "uuid")?;
        sb.arrays = columns(&mut sb.client, "ARRAY")?;
        Ok(sb)
    }

    /// Run statements in the sandbox's schema.
    pub fn batch(&mut self, sql: &str) -> Result<()> {
        self.client.batch_execute(sql).context("running SQL")
    }

    pub fn load(&mut self, schema: &Schema, suite: &Suite) -> Result<()> {
        for r in inserts(schema, suite)? {
            let vals: Vec<String> = r
                .vals
                .iter()
                .zip(&r.cols)
                .map(|(v, c)| {
                    let col = (r.table.clone(), c.trim_matches('"').to_string());
                    match v {
                        V::Int(n) if self.uuids.contains(&col) => format!("'{}'", uuid_of(*n)),
                        V::Text(t) if self.arrays.contains(&col) => {
                            let items: Vec<String> = serde_json::from_str(t).unwrap_or_default();
                            let items: Vec<String> =
                                items.iter().map(|i| lit(&V::Text(i.clone()))).collect();
                            format!("ARRAY[{}]::text[]", items.join(", "))
                        }
                        v => lit(v),
                    }
                })
                .collect();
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
                let ids =
                    !self.uuids.is_empty() && matches!(name.as_str(), "id" | "caller" | "tenant");
                let (ty, arg): (&str, Box<dyn ToSql + Sync>) = match v {
                    V::Int(n) if ids => ("text::uuid", Box::new(uuid_of(*n))),
                    V::Null if ids => ("text::uuid", Box::new(None::<String>)),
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

impl PgSandbox {
    /// Run every `[[list]]` case through the generated list query.
    pub fn list_cases(&mut self, schema: &Schema, suite: &Suite) -> Result<Vec<ListCheck>> {
        use proton_core::list::Value;
        let mut out = Vec::new();
        for c in &suite.lists {
            let req = cases::list_request(schema, suite, c);
            let roles = schema.role_closure(&req.roles.iter().cloned().collect::<Vec<_>>());
            let q = proton_core::list::ListQuery {
                model: c.model.clone(),
                search: c.search.clone(),
                filters: c.filters.clone(),
                limit: Some(proton_core::list::MAX_LIMIT),
                ..Default::default()
            };
            let l = proton_core::list::list_as(
                schema,
                &q,
                Some(&roles),
                Some(req.member),
                Dialect::Postgres,
            )
            .map_err(anyhow::Error::msg)?;
            let kind = schema
                .models
                .get(&req.caller.model)
                .and_then(|m| m.principal.as_ref())
                .map_or("user", |k| k.as_str());
            let uuids = !self.uuids.is_empty();
            // An id a filter compares (`folder`, `labels`, `id`) is a UUID
            // where the records' ids are.
            let ids = |name: &str| {
                let i = name
                    .strip_prefix('f')
                    .and_then(|r| r.split('_').next()?.parse::<usize>().ok());
                uuids
                    && i.and_then(|i| c.filters.get(i))
                        .is_some_and(|f| holds_ids(schema, &c.model, &f.field))
            };
            let mut binds: Vec<(String, V)> = vec![
                ("caller".into(), V::Int(req.caller.id)),
                ("caller_kind".into(), V::Text(kind.into())),
                ("tenant".into(), req.tenant.map_or(V::Null, V::Int)),
                ("now".into(), V::Int(suite.now)),
            ];
            binds.extend(req.clock.params().map(|(n, v)| (n, V::Int(v))));
            binds.extend(l.params.iter().map(|(n, v)| {
                let v = match v {
                    Value::Bool(b) => V::Bool(*b),
                    Value::Int(i) => V::Int(*i),
                    Value::Text(t) => V::Text(t.clone()),
                };
                (n.clone(), v)
            }));
            let mut args: Vec<Box<dyn ToSql + Sync>> = Vec::new();
            let mut casts: Vec<(String, String)> = Vec::new();
            for (name, v) in binds {
                let id = uuids && matches!(name.as_str(), "caller" | "tenant") || ids(&name);
                let (ty, arg): (&str, Box<dyn ToSql + Sync>) = match v {
                    V::Int(n) if id => ("text::uuid", Box::new(uuid_of(n))),
                    V::Null if id => ("text::uuid", Box::new(None::<String>)),
                    V::Text(s) => ("text", Box::new(s)),
                    V::Bool(b) => ("boolean", Box::new(b)),
                    V::Int(n) => ("bigint", Box::new(n)),
                    V::Null => ("bigint", Box::new(None::<i64>)),
                };
                casts.push((name, format!("${}::{ty}", args.len() + 1)));
                args.push(arg);
            }
            let sql = map_params(l.sql.trim_end().trim_end_matches(';'), |n| {
                casts.iter().find(|(c, _)| c == n).map(|(_, r)| r.clone())
            });
            // Postgres wants every parameter it is given used: number the
            // ones the statement uses again.
            let mut sql = sql;
            let mut kept = Vec::new();
            for (i, a) in args.into_iter().enumerate() {
                let from = format!("${}::", i + 1);
                if sql.contains(&from) {
                    sql = sql.replace(&from, &format!("$#{}::", kept.len() + 1));
                    kept.push(a);
                }
            }
            self.finish_list(c, &sql.replace("$#", "$"), kept, &l.sql, &mut out)?;
        }
        Ok(out)
    }

    fn finish_list(
        &mut self,
        c: &cases::ListCase,
        sql: &str,
        args: Vec<Box<dyn ToSql + Sync>>,
        shown: &str,
        out: &mut Vec<ListCheck>,
    ) -> Result<()> {
        let q = format!("SELECT id::text FROM ({sql}) listed");
        let refs: Vec<&(dyn ToSql + Sync)> = args.iter().map(|a| a.as_ref()).collect();
        let mut listed: Vec<i64> = self
            .client
            .query(&q, &refs)
            .with_context(|| format!("running\n{q}"))?
            .iter()
            .filter_map(|r| {
                let id: String = r.get(0);
                // A UUID stands for the fixture id in its last group.
                match id.rsplit_once('-') {
                    Some((_, n)) => i64::from_str_radix(n, 16).ok(),
                    None => id.parse().ok(),
                }
            })
            .collect();
        listed.sort();
        let mut expected = c.expect.clone();
        expected.sort();
        out.push(ListCheck {
            passed: listed == expected,
            caller: c.caller.clone(),
            tenant: c.tenant,
            model: c.model.clone(),
            expected,
            listed,
            leaked: Vec::new(),
            sql: shown.to_string(),
            search: c.search.clone(),
        });
        Ok(())
    }
}

/// Whether filter path `path` from `model` ends in ids: a record's id, a
/// reference, a set or a reverse.
fn holds_ids(schema: &Schema, model: &str, path: &str) -> bool {
    let segs: Vec<&str> = path.split('.').collect();
    let mut at = model.to_string();
    for (k, seg) in segs.iter().enumerate() {
        let Some(m) = schema.models.get(&at) else {
            return false;
        };
        let next = match (m.reverses.get(*seg), m.fields.get(*seg).map(|f| &f.ty)) {
            (Some(r), _) => Some(r.target.clone()),
            (_, Some(FieldType::Ref { target } | FieldType::Many { target, .. })) => {
                Some(target.clone())
            }
            (_, Some(FieldType::PrincipalRef)) => return k + 1 == segs.len(),
            _ => None,
        };
        if k + 1 == segs.len() {
            return *seg == "id" || next.is_some();
        }
        match next {
            Some(t) => at = t,
            None => return false,
        }
    }
    false
}

/// How many rows a statement reached through row-level security: the count
/// a `SELECT count(*)` returns, or the rows a write touched. A write a
/// foreign key refuses still got past the policy, so it counts as reached.
fn rows_reached(tx: &mut postgres::Transaction, q: &str) -> Result<u64> {
    if q.starts_with("SELECT") {
        return Ok(tx
            .query_one(q, &[])
            .with_context(|| format!("running\n{q}"))?
            .get::<_, i64>(0) as u64);
    }
    // In a savepoint, so a refused write leaves the transaction usable.
    let mut sp = tx.transaction()?;
    match sp.execute(q, &[]) {
        Ok(n) => Ok(n),
        Err(e) if e.code() == Some(&postgres::error::SqlState::FOREIGN_KEY_VIOLATION) => Ok(1),
        Err(e) => Err(e).with_context(|| format!("running\n{q}")),
    }
}

/// A test case run as the caller against row-level security.
#[derive(serde::Serialize)]
pub struct RlsCase {
    pub index: usize,
    /// None when the case is not run: creates and field updates need a
    /// written row, which a test case does not give.
    pub rls_allowed: Option<bool>,
    pub eval_allowed: bool,
}

impl PgSandbox {
    /// Apply the row-level security script and run every case as the
    /// caller, through an application role the policies bind, with the
    /// caller in the settings. Writes run in a transaction rolled back.
    pub fn rls(&mut self, schema: &Schema, suite: &Suite) -> Result<Vec<RlsCase>> {
        use proton_core::policy::Action;
        use proton_core::schema::FieldType;
        self.client
            .batch_execute(&proton_core::rls::script(schema))
            .context("applying the row-level security script")?;
        let s = &self.schema;
        self.client.batch_execute(&format!(
            "DO $$ BEGIN CREATE ROLE proton_app NOLOGIN; EXCEPTION WHEN duplicate_object THEN NULL; END $$;\n\
             GRANT USAGE ON SCHEMA {s} TO proton_app;\n\
             GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA {s} TO proton_app;"
        ))?;
        let evals = proton_core::cases::run(schema, suite);
        let mut out = Vec::new();
        for (i, (c, ev)) in suite.cases.iter().zip(&evals).enumerate() {
            let m = &schema.models[&c.model];
            let t = ident(&m.table);
            let Some(req) =
                proton_core::cases::request(schema, &suite.world, &c.caller, c.tenant, suite.now)
            else {
                continue;
            };
            let kind = schema
                .models
                .get(&req.caller.model)
                .and_then(|m| m.principal.as_ref())
                .map_or("user", |k| k.as_str());
            let query = match (&c.field, c.action) {
                (None, Action::Read) => {
                    Some(format!("SELECT count(*) FROM {t} WHERE id = {}", c.id))
                }
                (None, Action::Update) => {
                    Some(format!("UPDATE {t} SET id = id WHERE id = {}", c.id))
                }
                (None, Action::Delete) => Some(format!("DELETE FROM {t} WHERE id = {}", c.id)),
                (Some(f), Action::Read)
                    if !matches!(
                        m.fields.get(f).map(|f| &f.ty),
                        Some(FieldType::Many { .. }) | None
                    ) =>
                {
                    let col = &m.fields[f].column;
                    let member = if m.scope == proton_core::schema::Scope::Global {
                        ""
                    } else {
                        "proton_member() AND "
                    };
                    Some(format!(
                        "SELECT count(*) FROM {t} v WHERE v.id = {} AND {member}proton_{}_read_{col}(v)",
                        c.id, m.table
                    ))
                }
                _ => None,
            };
            let rls_allowed = match query {
                None => None,
                Some(q) => {
                    let mut tx = self.client.transaction()?;
                    tx.batch_execute(&format!(
                        "SET LOCAL ROLE proton_app;\n\
                         SELECT set_config('proton.caller', '{}', true), set_config('proton.caller_kind', '{kind}', true),\n\
                         set_config('proton.tenant', '{}', true), set_config('proton.now', '{}', true);",
                        req.caller.id,
                        c.tenant.map(|t| t.to_string()).unwrap_or_default(),
                        suite.now
                    ))?;
                    let n = rows_reached(&mut tx, &q)?;
                    tx.rollback()?;
                    Some(n > 0)
                }
            };
            out.push(RlsCase {
                index: i,
                rls_allowed,
                eval_allowed: ev.decision.allowed,
            });
        }
        Ok(out)
    }

    /// After [`Self::rls`]: every caller and tenant of the cases, on every
    /// record, for read, update and delete, through row-level security and
    /// the evaluator. Returns how many requests ran and the ones where they
    /// disagree.
    pub fn rls_sweep(&mut self, schema: &Schema, suite: &Suite) -> Result<(usize, Vec<String>)> {
        use proton_core::policy::Action;
        let mut who: Vec<(String, Option<i64>)> = suite
            .cases
            .iter()
            .map(|c| (c.caller.clone(), c.tenant))
            .collect();
        who.sort();
        who.dedup();
        let (mut ran, mut wrong) = (0, Vec::new());
        for (caller, tenant) in who {
            let Some(req) =
                proton_core::cases::request(schema, &suite.world, &caller, tenant, suite.now)
            else {
                continue;
            };
            let ev = proton_core::eval::Evaluator::new(schema, &suite.world, &req);
            let kind = schema
                .models
                .get(&req.caller.model)
                .and_then(|m| m.principal.as_ref())
                .map_or("user", |k| k.as_str());
            for (model, recs) in &suite.world.records {
                let t = ident(&schema.models[model].table);
                for id in recs.keys() {
                    for a in [Action::Read, Action::Update, Action::Delete] {
                        let q = match a {
                            Action::Read => format!("SELECT count(*) FROM {t} WHERE id = {id}"),
                            Action::Update => format!("UPDATE {t} SET id = id WHERE id = {id}"),
                            _ => format!("DELETE FROM {t} WHERE id = {id}"),
                        };
                        let mut tx = self.client.transaction()?;
                        tx.batch_execute(&format!(
                            "SET LOCAL ROLE proton_app;\n\
                             SELECT set_config('proton.caller', '{}', true), set_config('proton.caller_kind', '{kind}', true),\n\
                             set_config('proton.tenant', '{}', true), set_config('proton.now', '{}', true);",
                            req.caller.id,
                            tenant.map(|t| t.to_string()).unwrap_or_default(),
                            suite.now
                        ))?;
                        let n = rows_reached(&mut tx, &q)?;
                        tx.rollback()?;
                        ran += 1;
                        let (db, evaluator) = (n > 0, ev.decide(model, a, *id).allowed);
                        if db != evaluator {
                            wrong.push(format!(
                                "{caller} in tenant {tenant:?}: {} {model}#{id}: RLS {}, evaluator {}",
                                a.as_str(),
                                if db { "allows" } else { "denies" },
                                if evaluator { "allows" } else { "denies" }
                            ));
                        }
                    }
                }
            }
        }
        Ok((ran, wrong))
    }
}

impl PgSandbox {
    /// On Atom: what a login of its own reads through the row-level security
    /// script, as every caller in every tenant of the cases and as nobody,
    /// against the evaluator: which records, and which of their fields that
    /// some may not read. Returns how many records were asked about and what
    /// differs.
    pub fn rls_atom(&mut self, schema: &Schema, suite: &Suite) -> Result<(usize, Vec<String>)> {
        use proton_core::policy::{Action, FieldAction};
        use proton_core::rls::atom;
        use proton_core::schema::FieldType;
        // The script's schema is one per database, and sandboxes share one.
        let place = format!("{}_rls", self.schema);
        let login = format!("{}_login", self.schema);
        let script = atom::script(schema, &login).replace(atom::SCHEMA, &place);
        self.client.batch_execute(&format!(
            "CREATE TABLE platform_roles (principal_id UUID, role TEXT); CREATE ROLE {login} NOLOGIN;"
        ))?;
        // Twice: it takes the place of what it made before.
        for _ in 0..2 {
            self.client
                .batch_execute(&script)
                .context("applying the row-level security script")?;
        }
        self.client.batch_execute(&format!(
            "CREATE OR REPLACE FUNCTION {place}.now() RETURNS bigint LANGUAGE sql STABLE AS $$ SELECT {}::bigint $$;",
            suite.now
        ))?;
        let mut who: Vec<_> = (suite.cases.iter())
            .map(|c| {
                let platform = c.platform_roles.iter().cloned().collect::<BTreeSet<_>>();
                (Some(c.caller.clone()), c.tenant, platform)
            })
            .collect();
        // Every caller in every tenant, a member there or not, and nobody.
        let world = &suite.world.records;
        let ids = |m: &str| world.get(m).into_iter().flat_map(|r| r.keys().copied());
        let tenants: Vec<Option<i64>> = (schema.tenant.iter())
            .flat_map(|t| ids(t).map(Some))
            .chain([None])
            .collect();
        for m in schema.principal_models() {
            let prefix = m.principal.as_ref().map_or("user", |k| k.as_str());
            for n in ids(&m.name) {
                let caller = Some(format!("{prefix}:{n}"));
                who.extend(
                    tenants
                        .iter()
                        .map(|t| (caller.clone(), *t, BTreeSet::new())),
                );
            }
        }
        who.extend(tenants.iter().map(|t| (None, *t, BTreeSet::new())));
        who.sort();
        who.dedup();
        let (mut ran, mut wrong) = (0, Vec::new());
        for (caller, tenant, platform) in who {
            let request = caller.as_ref().and_then(|c| {
                let r = proton_core::cases::request(schema, &suite.world, c, tenant, suite.now)?;
                Some(proton_core::eval::Request {
                    platform_roles: platform.iter().cloned().collect(),
                    ..r
                })
            });
            let ev = (request.as_ref())
                .map(|r| proton_core::eval::Evaluator::new(schema, &suite.world, r));
            let id = |n: Option<i64>| n.map(uuid_of).unwrap_or_default();
            let me = id(request.as_ref().map(|r| r.caller.id));
            let roles: String = (platform.iter())
                .map(|r| {
                    format!(
                        "INSERT INTO platform_roles VALUES ('{me}', {});",
                        lit(&V::Text(r.clone()))
                    )
                })
                .collect();
            for (model, records) in &suite.world.records {
                let m = &schema.models[model];
                let t = ident(&m.table);
                let hidden: Vec<_> = (m.access.fields.iter())
                    .filter(|(_, rules)| rules.contains_key(&FieldAction::Read))
                    .map(|(f, _)| &m.fields[f])
                    .filter(|f| !matches!(f.ty, FieldType::Many { .. }))
                    .collect();
                let set: Vec<String> = (hidden.iter())
                    .map(|f| format!("{} IS NOT NULL", ident(&f.column)))
                    .collect();
                let set = format!("ARRAY[{}]::boolean[]", set.join(", "));
                let mut tx = self.client.transaction()?;
                // The table's own policy is tried on every model, also where
                // the login is sent to the view.
                tx.batch_execute(&format!("{roles} GRANT SELECT (id) ON {t} TO {login};"))?;
                let real: BTreeMap<String, Vec<bool>> = (tx
                    .query(&format!("SELECT id::text, {set} FROM {t}"), &[])?
                    .iter())
                .map(|r| (r.get(0), r.get(1)))
                .collect();
                let whole: bool = tx
                    .query_one(
                        "SELECT has_table_privilege($1::text::name, $2::text, 'SELECT')",
                        &[&login, &t],
                    )?
                    .get(0);
                tx.batch_execute(&format!(
                    "SET LOCAL ROLE {login}; SELECT set_config('atom.caller', '{me}', true), set_config('atom.tenant', '{}', true);",
                    id(tenant)
                ))?;
                let from = if whole {
                    t.clone()
                } else {
                    format!("{place}.{t}")
                };
                let by_policy: BTreeSet<String> =
                    (tx.query(&format!("SELECT id::text FROM {t}"), &[])?.iter())
                        .map(|r| r.get(0))
                        .collect();
                let seen: BTreeMap<String, Vec<bool>> = (tx
                    .query(&format!("SELECT id::text, {set} FROM {from}"), &[])
                    .with_context(|| format!("reading {from}"))?
                    .iter())
                .map(|r| (r.get(0), r.get(1)))
                .collect();
                tx.rollback()?;
                for n in records.keys() {
                    ran += 1;
                    let row = uuid_of(*n);
                    let who = caller.as_deref().unwrap_or("nobody");
                    let allowed =
                        (ev.as_ref()).is_some_and(|e| e.decide(model, Action::Read, *n).allowed);
                    if by_policy.contains(&row) != allowed || seen.contains_key(&row) != allowed {
                        wrong.push(format!(
                            "{who} in tenant {tenant:?}: {model}#{n}: the evaluator {}, the table shows it: {}, the login's view: {}",
                            if allowed { "allows" } else { "denies" },
                            by_policy.contains(&row),
                            seen.contains_key(&row),
                        ));
                        continue;
                    }
                    let (Some(got), Some(is), Some(e)) = (seen.get(&row), real.get(&row), &ev)
                    else {
                        continue;
                    };
                    for (i, f) in hidden.iter().enumerate() {
                        let may = e
                            .decide_field(model, &f.name, FieldAction::Read, *n)
                            .allowed;
                        if got[i] != (is[i] && may) {
                            wrong.push(format!(
                                "{who} in tenant {tenant:?}: {model}#{n}.{}: the evaluator {}, the login {} it",
                                f.name,
                                if may { "allows" } else { "denies" },
                                if got[i] { "sees" } else { "does not see" }
                            ));
                        }
                    }
                }
            }
        }
        self.client.batch_execute(&format!(
            "DROP SCHEMA {place} CASCADE; DROP OWNED BY {login}; DROP ROLE {login};"
        ))?;
        Ok((ran, wrong))
    }

    /// Build the access tables of the `@materialize` models and compare
    /// each with the evaluator, for every caller and tenant of the cases.
    /// Returns how many lists were compared and the ones that differ.
    pub fn materialized(&mut self, schema: &Schema, suite: &Suite) -> Result<(usize, Vec<String>)> {
        use proton_core::policy::Action;
        let script = proton_core::materialize::script(schema, Dialect::Postgres);
        if script.is_empty() {
            return Ok((0, Vec::new()));
        }
        self.client
            .batch_execute(&script)
            .context("building the access tables")?;
        let mut who: Vec<(String, Option<i64>)> = suite
            .cases
            .iter()
            .map(|c| (c.caller.clone(), c.tenant))
            .collect();
        who.sort();
        who.dedup();
        let (mut ran, mut wrong) = (0, Vec::new());
        for m in schema.models.values().filter(|m| m.materialize) {
            let proton_core::schema::Scope::Tenant { field } = &m.scope else {
                continue;
            };
            for (caller, tenant) in &who {
                let Some(req) =
                    proton_core::cases::request(schema, &suite.world, caller, *tenant, suite.now)
                else {
                    continue;
                };
                if !req.member {
                    continue;
                }
                let ev = proton_core::eval::Evaluator::new(schema, &suite.world, &req);
                let kind = schema
                    .models
                    .get(&req.caller.model)
                    .and_then(|m| m.principal.as_ref())
                    .map_or("user", |k| k.as_str());
                let mut expected: Vec<i64> = suite
                    .world
                    .records
                    .get(&m.name)
                    .into_iter()
                    .flat_map(|r| r.keys().copied())
                    .filter(|id| ev.decide(&m.name, Action::Read, *id).allowed)
                    .collect();
                expected.sort();
                let q = format!(
                    "SELECT a.record_id FROM {} a JOIN {} t ON t.id = a.record_id WHERE a.principal_kind = '{kind}' AND a.principal_id = {} AND t.{} = {} ORDER BY 1",
                    ident(&proton_core::materialize::access_table(m)),
                    ident(&m.table),
                    req.caller.id,
                    ident(&m.fields[field].column),
                    tenant.unwrap_or(-1)
                );
                let got: Vec<i64> = self
                    .client
                    .query(&q, &[])?
                    .iter()
                    .map(|r| r.get(0))
                    .collect();
                ran += 1;
                if got != expected {
                    wrong.push(format!("{} as {caller} in tenant {tenant:?}: access table {got:?}, evaluator {expected:?}", m.name));
                }
            }
        }
        Ok((ran, wrong))
    }
}

impl crate::equivalence::Db for PgSandbox {
    fn dialect(&self) -> Dialect {
        Dialect::Postgres
    }

    fn id(&self, id: i64) -> V {
        V::Text(match self.uuids.is_empty() {
            true => id.to_string(),
            false => uuid_of(id),
        })
    }

    fn id_type(&self) -> &'static str {
        match self.uuids.is_empty() {
            true => "bigint",
            false => "uuid",
        }
    }

    /// Values go in as literals, which Postgres types from where they stand
    /// (an id read back is a UUID's text); the caller's and the tenant's
    /// integer ids stand for [`uuid_of`] them. Every value comes back as
    /// text.
    fn rows(&mut self, sql: &str, params: &[(String, V)]) -> Result<Vec<Vec<V>>> {
        let uuids = !self.uuids.is_empty();
        let q = map_params(sql, |n| {
            let (_, v) = params.iter().find(|(p, _)| p == n)?;
            Some(match v {
                V::Int(i) if uuids && matches!(n, "caller" | "tenant") => {
                    format!("'{}'::uuid", uuid_of(*i))
                }
                V::Null if uuids && n == "tenant" => "NULL::uuid".into(),
                V::Text(t) => format!("'{}'", t.replace('\'', "''")),
                v => lit(v),
            })
        });
        let mut out = Vec::new();
        for m in self
            .client
            .simple_query(&q)
            .with_context(|| format!("running\n{q}"))?
        {
            if let postgres::SimpleQueryMessage::Row(r) = m {
                out.push(
                    (0..r.len())
                        .map(|i| r.get(i).map_or(V::Null, |s| V::Text(s.to_string())))
                        .collect(),
                );
            }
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
