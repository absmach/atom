//! `atom mcp`: the Model Context Protocol over stdio, so coding agents
//! check, prove, diff and explain a project while they edit it. Messages are
//! JSON-RPC 2.0, one per line. Every tool reads the project from disk when it
//! is called, so it always sees the agent's latest edits.

mod cloud;
mod studio;

pub use studio::TOUCHED;

use crate::studio::outside;
use crate::{coverage, drift, explain, migrations, seeds, ui};
use anyhow::{bail, Context, Result};
use proton_core::project::Project;
use proton_core::sql::Dialect;
use proton_core::verify::{Status, Verifier};
use proton_core::Schema;
use proton_z3::Z3;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "Before you write an app or a part of one, read its guide with `guide`. Proton compiles a Cedar schema (schema/*.cedarschema) and Cedar \
policies (schema/*.cedar), and proves what the policies allow. After editing either, call \
`check`, then `prove`: a refuted check comes with a counterexample (caller, roles, records, and \
for self-grants the write that keeps access); fix the policies and prove again. Use `diff` \
against the previous version to list access gained or lost, `explain` to see why one request \
is allowed or denied, `test` to run access.tests.toml, and `migrate` for the SQL migrations \
in migrations/<dialect>/ (you may edit those files; row filters stay generated). Sample data goes in seeds/NNNN_name.toml, \
as fixtures: call `seeds` after writing one, and never fill a database with a script. When you build \
the app's own UI in ui/, follow ui/AGENTS.md and call `ui_test` for each screen you finish. Properties live in \
access.props.cedar as permit policies tagged @never(\"...\") or @always(\"...\"). A step that reads and \
decides, or whose writes must all hold or none, is an operation: code in operations/*.ts that Atom runs in one \
transaction under the rules, declared in proton.toml; read operations/atom.d.ts, which `check` writes, before you write it. A value that differs between installations \
is a setting of that code: [settings] in proton.toml, which `check` lists, never a secret. What calls another service, such as a payment, mail or an AI, is a \
function, and what such a service calls is a hook: [functions] and [hooks] there, each with the hosts and secrets it may use. What has to happen later or every night is a job, \
[jobs] in proton.toml, which runs an operation or a function, or waits for a server of the app's own when it takes minutes or a library (guide `backend`). When the person says that something waits in Studio, call \
`tasks`, do what it gives, and call `task_done`. When a piece of work is whole and its checks pass, save it: read the guide \
`cloud`, then `code`, `commit` and `push`.";

pub fn serve(root: PathBuf) -> Result<()> {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    let mut agent = None;
    let mut _here = None;
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => {
                if msg["method"] == "initialize" {
                    let name = msg["params"]["clientInfo"]["name"].as_str();
                    agent = Some(name.unwrap_or_default().to_owned());
                }
                // Asked again until there is a project, which it may make.
                if let (Some(name), None) = (&agent, &_here) {
                    _here = outside::here(&root, name);
                }
                handle(&root, &msg)
            }
            Err(e) => Some(error(Value::Null, -32700, &format!("parse error: {e}"))),
        };
        if let Some(r) = reply {
            writeln!(out, "{r}")?;
            out.flush()?;
        }
    }
    Ok(())
}

fn error(id: Value, code: i64, msg: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": msg } })
}

/// The reply to one message; `None` for notifications.
fn handle(root: &Path, msg: &Value) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let method = msg["method"].as_str().unwrap_or_default();
    let result = match method {
        "initialize" => {
            let asked = msg["params"]["protocolVersion"]
                .as_str()
                .unwrap_or_default();
            let version = VERSIONS
                .iter()
                .find(|v| **v == asked)
                .unwrap_or(&VERSIONS[0]);
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "proton", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS,
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools() }),
        "tools/call" => {
            let name = msg["params"]["name"].as_str().unwrap_or_default();
            let args = msg["params"]["arguments"].clone();
            let (text, is_error) = match call(root, name, &args) {
                // A guide, to be read as it is.
                Ok(Value::String(text)) => (text, false),
                Ok(v) => (brief(v).to_string(), false),
                Err(e) => (format!("{e:#}"), true),
            };
            json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
        }
        _ => return Some(error(id, -32601, &format!("unknown method `{method}`"))),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn tools() -> Value {
    let dir = json!({ "type": "string", "description": "Project folder, relative to the server's project; default: the project itself" });
    let only_dir = json!({ "type": "object", "properties": { "dir": dir } });
    let guides = crate::new::GUIDES.map(|g| g.0);
    let mut all = json!([
        { "name": "guide", "description": "How to write a part of an app, one page for exactly this version. new-app: an app from a sentence. cedar: models, rules, tests, sample data. operations: transactional writes, jobs, functions and incoming hooks. backend: a server of your own beside Atom, including job workers. cloud: when and how to commit the code and push it to Atom Cloud. Read the one for the task before you write.",
          "inputSchema": { "type": "object", "properties": { "name": { "type": "string", "enum": guides } }, "required": ["name"] } },
        { "name": "check", "description": "Compile the Cedar schema and policies, and read the app's operations (proton.toml, operations/*.ts), whose types it writes to operations/atom.d.ts. Returns problems with codes, places and hints, or a summary of models, scopes, rules, operations, `jobs`, `hooks` and `settings` (environment variables the operations read; one without a default must be set, or Atom does not start), with `warnings` where Atom does not do what the rules may suggest. With migrations: also whether the migration files (as edited) still give the tables Cedar describes, each difference with the file that introduced it; indexes and extra nullable columns are free, columns, types, NULL, defaults, foreign keys, unique and check constraints must match.",
          "inputSchema": { "type": "object", "properties": { "dir": dir, "migrations": { "type": "boolean", "description": "Also check the migrations for drift (Postgres needs Docker)" } } } },
        { "name": "new", "description": "Begin an app in an empty folder: proton.toml and the core schema files every app needs, with the tenant's model named in them. The app's own models and rules come next, in schema/app.cedarschema and schema/app.cedar.",
          "inputSchema": { "type": "object", "properties": { "dir": dir, "tenant": { "type": "string", "description": "The model whose data is kept apart: Library, Clinic" } }, "required": ["tenant"] } },
        { "name": "prove", "description": "Prove the built-in properties (tenant isolation, writes imply reads, no self-granted access, no dead rules, no hidden field deciding a read) and the declared ones in access.props.cedar. Returns counts and every check that did not prove, with its counterexample. With keep: write that counterexample to access.tests.toml as a test, which fails until the rules are fixed.",
          "inputSchema": { "type": "object", "properties": { "dir": dir, "all": { "type": "boolean", "description": "Also list proved checks" }, "keep": { "type": "string", "description": "The id of a refuted check" } } } },
        { "name": "diff", "description": "Semantic diff: which requests gain or lose access between an older version of the project and this one. Each change comes with an example request.",
          "inputSchema": { "type": "object", "properties": { "old": { "type": "string", "description": "Folder of the older version" }, "dir": dir, "keep": { "type": "string", "description": "The id of a change to keep as a test in access.tests.toml: it expects the old answer" } }, "required": ["old"] } },
        { "name": "release", "description": "Whether the project may go out, compared with the Git revision that is out: who gained and lost access, changes to tables and to the app's API, every test and proof, and what was not run. `blocked` says what is in the way, `review` what waits for a person: show it to them. Only they agree, with `release --base <revision> --approve`; never run that yourself.",
          "inputSchema": { "type": "object", "properties": { "base": { "type": "string", "description": "A tag, branch or commit" }, "for": { "type": "string", "enum": ["postgres", "sqlite"], "description": "The database it goes out on: postgres for `atom deploy`. Without it, that of proton.toml" }, "dir": dir }, "required": ["base"] } },
        { "name": "matrix", "description": "Who can do what: for each model, action and field, whether each role is always, never or conditionally allowed.", "inputSchema": only_dir },
        { "name": "explain", "description": "Decide one request against the fixtures in access.tests.toml, with the evaluator's trace and the deciding Cedar policies.",
          "inputSchema": { "type": "object", "properties": {
              "dir": dir,
              "caller": { "type": "string", "description": "user:<id> or device:<id>" },
              "tenant": { "type": "integer" },
              "model": { "type": "string" },
              "id": { "type": "integer", "description": "Record id" },
              "action": { "type": "string", "enum": ["read", "create", "update", "delete"] },
              "field": { "type": "string", "description": "For a field decision: read or update this field" } },
            "required": ["caller", "model", "id"] } },
        { "name": "test", "description": "Run access.tests.toml through Cedar and the evaluator: its cases, and its [[list]] cases (what a caller finds listing a model, with search words). Atom makes its [[call]]s to operations, in Docker, on the records of the tests; a non-null calls_not_run means verification is incomplete even when calls_failed is zero. Returns failed cases and counts.", "inputSchema": only_dir },
        { "name": "migrate", "description": "SQL migrations in migrations/<dialect>/. Without write: the files (with `edited` for files changed by hand) and the table changes not yet in a migration. With write: write those changes as the next migration file. With write and draft: write them as a draft, a last migration that each later write, Studio and the running app bring up to date with the model, so one change to the model does not become many files; `draft` in the answer shows the open one. finish makes it a migration like the others, once the person is happy with it; discard removes it. Destructive changes are written as `-- review:` comments for a person. With squash: replace every file with one 0001_init.sql that creates the tables as they stand (refused when a file was edited by hand, unless force; then carry the hand edits over yourself). With concurrent_indexes (PostgreSQL): indexes on tables that exist already go in a migration of their own that builds them while the tables are written to. With database (a running database's address, only read): the migrations it lacks, what each blocks and for about how long; run it before a deploy, and tell the person.",
          "inputSchema": { "type": "object", "properties": {
              "dir": dir,
              "dialect": { "type": "string", "enum": ["postgres", "sqlite"] },
              "write": { "type": "boolean" },
              "name": { "type": "string", "description": "What the migration does, for its file name" },
              "draft": { "type": "boolean", "description": "With write: a draft, that follows the model until it is finished" },
              "finish": { "type": "boolean" },
              "discard": { "type": "boolean" },
              "squash": { "type": "boolean" },
              "database": { "type": "string", "description": "As in DATABASE_URL: postgres://… or sqlite://…" },
              "concurrent_indexes": { "type": "boolean", "description": "With write: build indexes on existing tables without blocking writes (PostgreSQL only)" },
              "force": { "type": "boolean", "description": "With squash or discard: files edited by hand too, losing their edits" } } } },
        { "name": "seeds", "description": "Sample data, in seeds/NNNN_name.toml: [fixtures] and [[grant]] as access.tests.toml has them, for any database, and [[generate]] blocks (model, count, each, fields) for many records at once. Lists the seed files, counts their records by model, checks each file against the schema: unknown fields, references to records no seed holds, required fields left out. `untried` lists what the seeds leave out of a good test: too few people or records, roles nobody holds in a tenant, and access decisions with no record allowed, or none denied. The person loads them with Reset and reseed in Studio.", "inputSchema": only_dir },
        { "name": "list", "description": "The SQL of a list query: the records of a model a caller may read, with filters, a sort, keyset paging and joined references. Fields with read rules of their own come back NULL where the caller may not read them, and filters and sorts on them only see readable values. Returns the SQL, its own parameters and the columns (masked ones flagged); the caller's parameters (:caller, :caller_kind, :tenant, :now, :role_<name>) are bound by the application.",
          "inputSchema": { "type": "object", "properties": {
              "dir": dir,
              "model": { "type": "string" },
              "dialect": { "type": "string", "enum": ["postgres", "sqlite"] },
              "filters": { "type": "array", "items": { "type": "object", "properties": {
                  "field": { "type": "string" },
                  "op": { "type": "string", "enum": ["eq", "ne", "lt", "le", "gt", "ge", "in", "is_null", "not_null"] },
                  "value": {}, "values": { "type": "array" } }, "required": ["field", "op"] } },
              "sort": { "type": "object", "properties": { "field": { "type": "string" }, "desc": { "type": "boolean" } }, "required": ["field"] },
              "search": { "type": "string", "description": "Words to find, each in any field marked @search that the caller may read" },
              "joins": { "type": "array", "items": { "type": "string" }, "description": "Reference fields whose records come along" },
              "fields": { "type": "array", "items": { "type": "string" }, "description": "The fields to return, `customer.name` for a joined record's; all without it" },
              "limit": { "type": "integer" },
              "after": { "type": "object", "description": "The previous page's last row: its sort value and id", "properties": { "sort": {}, "id": { "type": "integer" } }, "required": ["id"] },
              "as": { "type": "string", "description": "Fold roles in, as if the caller held exactly this role" } },
            "required": ["model"] } },
        { "name": "advise", "description": "`indexes`: those the row filters and list queries lean on that the schema does not declare yet, as field lists for @indexes on each model, with the reason for each. `has` names an index already on the compared field alone, which may be enough. `references`: the references no index finds records by, worth one in a model that will have many. `covered`: declared indexes to take out, since the one on `by` does the same. `search`: the models of callers whose names a list's search looks through without an index on PostgreSQL; `@search name: String` in the entity adds it, for those that will have many records. `repeated`: conditions on the record that many permits of a model ask for, with the one `forbid` that could say each; put whoever keeps access without it in its `unless`, and call `diff` after.", "inputSchema": only_dir },
        { "name": "rls", "description": "The Postgres row-level security script for the project. On Atom: what one other database login (a reporting tool's) may read, as the caller and in the tenant it names in atom.caller and atom.tenant. On Proton alone: a policy per table and action, field rules as a trigger and a view; the application sets proton.caller, proton.caller_kind and proton.tenant.",
          "inputSchema": { "type": "object", "properties": { "dir": dir, "to": { "type": "string", "description": "On Atom, and required there: the database login that reads" } } } },
        { "name": "materialize", "description": "The access tables of the @materialize models (who may read each record, kept by triggers on the tables the read rule reads), with a first refresh, for the given dialect.",
          "inputSchema": { "type": "object", "properties": { "dir": dir, "dialect": { "type": "string", "enum": ["postgres", "sqlite"] } } } },
        { "name": "ui_check", "description": "Check ui/screens.toml, the planned screens of the app's own UI, against the models and the access rules.", "inputSchema": only_dir },
        { "name": "ui_prepare", "description": "Give the app a UI that runs, in ui/, where it has none: every planned screen, shown plainly. Where it has one, write again what it is made from (ui/src/plan.json, ui/src/atom.ts and ui/AGENTS.md, which says how to go on), after the models or the screens changed.", "inputSchema": only_dir },
        { "name": "ui_test", "description": "Open the app's UI in a browser as a seeded person of each role and compare each screen with the plan and with what Atom allows: marks, fields, actions, labels, phone width, errors on the page. Starts the app when it does not run. Returns each visit's problems, and the path of a picture to look at. Takes some seconds per screen and role: name the screens you are working on.",
          "inputSchema": { "type": "object", "properties": { "dir": dir, "screens": { "type": "array", "items": { "type": "string" }, "description": "Screen ids; `sign-in` is the sign-in page. Default: all" } } } },
        { "name": "ui_note_done", "description": "Say that a note somebody left on the canvas is done, by its number, so that they see it.",
          "inputSchema": { "type": "object", "properties": { "dir": dir, "id": { "type": "integer" } }, "required": ["id"] } },
        { "name": "cedar", "description": "The effective Cedar schema (with the generated actions, roles and tenant references) and the policy set with ids.", "inputSchema": only_dir }
    ]);
    if let Some(all) = all.as_array_mut() {
        all.extend(studio::tools(&dir));
        all.extend(cloud::tools(&dir));
    }
    all
}

fn at(root: &Path, args: &Value, key: &str) -> PathBuf {
    match args[key].as_str() {
        Some(d) => root.join(d),
        None => root.to_path_buf(),
    }
}

fn load(root: &Path, args: &Value, key: &str) -> Result<Project> {
    let dir = at(root, args, key);
    crate::operations::load(&dir).with_context(|| format!("reading {}", dir.display()))
}

/// The database named, else the project's own.
fn dialect(p: &Project, args: &Value) -> Result<Dialect> {
    match args["dialect"].as_str() {
        Some(name) => Dialect::parse(name).context("dialect is postgres or sqlite"),
        None => Ok(p.database),
    }
}

fn schema(p: &Project) -> Result<&Schema> {
    if !p.diagnostics.is_empty() {
        let text: Vec<String> = p.diagnostics.iter().map(ToString::to_string).collect();
        bail!("the project does not compile:\n\n{}", text.join("\n\n"));
    }
    p.schema.as_ref().context("no schema")
}

fn call(root: &Path, name: &str, args: &Value) -> Result<Value> {
    let z3 = Z3::default();
    match name {
        "guide" => {
            let guide = args["name"].as_str().context("`name` is a guide's")?;
            Ok(crate::new::guide(guide)?.into())
        }
        "new" => {
            let tenant = args["tenant"]
                .as_str()
                .context("`tenant` is a model's name")?;
            Ok(json!({ "wrote": crate::new::new(&at(root, args, "dir"), Some(tenant))? }))
        }
        "check" => {
            // It alone brings the clients up to date: the others only read.
            let mut p = crate::operations::open(&at(root, args, "dir"))?;
            p.diagnostics.extend(crate::typecheck::problems(&p));
            let drift = match (&p.schema, args["migrations"].as_bool().unwrap_or(false)) {
                (Some(s), true) => [Dialect::Sqlite, Dialect::Postgres]
                    .into_iter()
                    .map(|d| drift::check(&p.root, s, d).map_err(|e| format!("{e:#}")))
                    .filter_map(|r| r.transpose())
                    .map(|r| r.map_or_else(|e| json!({ "error": e }), |r| json!(r)))
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            };
            match &p.schema {
                Some(s) if p.diagnostics.is_empty() => Ok(json!({
                    "drift": drift,
                    "ok": true,
                    "warnings": proton_core::atom::warnings(s),
                    "tenant": s.tenant,
                    "roles": s.roles,
                    "operations": p.operations,
                    "settings": p.settings,
                    "jobs": p.jobs,
                    "hooks": p.hooks,
                    "models": s.models.values().map(|m| json!({
                        "name": m.name,
                        "scope": m.scope,
                        "fields": m.fields.keys().collect::<Vec<_>>(),
                        "rules": m.access.actions.len() + m.access.fields.values().map(|f| f.len()).sum::<usize>(),
                    })).collect::<Vec<_>>(),
                })),
                _ => Ok(json!({ "ok": false, "problems": p.diagnostics })),
            }
        }
        "prove" => {
            let p = load(root, args, "dir")?;
            let v = Verifier::new(schema(&p)?, &z3);
            let mut findings = crate::checks::proofs(&v, &p.props);
            crate::sandbox::replay(schema(&p)?, &mut findings)?;
            if let Some(id) = args["keep"].as_str() {
                return Ok(serde_json::to_value(crate::keep::keep(&p, &findings, id)?)?);
            }
            let count = |s: Status| findings.iter().filter(|f| f.status == s).count();
            let summary = json!({
                "checks": findings.len(),
                "proved": count(Status::Proved),
                "refuted": count(Status::Refuted),
                "unknown": count(Status::Unknown),
                "skipped": count(Status::Skipped),
            });
            let all = args["all"].as_bool().unwrap_or(false);
            let shown: Vec<_> = findings
                .iter()
                .filter(|f| all || !matches!(f.status, Status::Proved | Status::Skipped))
                .collect();
            Ok(json!({ "summary": summary, "findings": shown }))
        }
        "diff" => {
            let old = load(root, args, "old")?;
            let new = load(root, args, "dir")?;
            let findings = Verifier::new(schema(&new)?, &z3).diff(schema(&old)?);
            if let Some(id) = args["keep"].as_str() {
                return Ok(serde_json::to_value(crate::keep::keep(
                    &new, &findings, id,
                )?)?);
            }
            let changes: Vec<_> = findings
                .iter()
                .filter(|f| f.status != Status::Proved)
                .collect();
            Ok(json!({ "unchanged": findings.len() - changes.len(), "changes": changes }))
        }
        "release" => {
            let base = args["base"].as_str();
            let on = match &args["for"] {
                Value::Null => None,
                said => Some(
                    (said.as_str().and_then(Dialect::parse))
                        .with_context(|| format!("`for` is postgres or sqlite, not {said}"))?,
                ),
            };
            let report = crate::release::report(&at(root, args, "dir"), base, false, on)?;
            let mut report = serde_json::to_value(report)?;
            // Each is in `access` too, with its example.
            for held in report["review"].as_array_mut().into_iter().flatten() {
                held["finding"] = held["finding"]["id"].take();
            }
            Ok(report)
        }
        "matrix" => {
            let p = load(root, args, "dir")?;
            let matrix = Verifier::new(schema(&p)?, &z3).matrix();
            // Roles that may do the same are said once.
            let mut rights: BTreeMap<_, BTreeMap<_, BTreeMap<String, Vec<_>>>> = BTreeMap::new();
            for c in &matrix.cells {
                let when = match &c.condition {
                    Some(condition) => condition.clone(),
                    None => serde_json::to_value(c.kind)?
                        .as_str()
                        .unwrap_or_default()
                        .into(),
                };
                let of = rights
                    .entry(&c.model)
                    .or_default()
                    .entry(&c.target)
                    .or_default();
                of.entry(when).or_default().push(&c.role);
            }
            Ok(json!({ "roles": matrix.roles, "rights": rights }))
        }
        "explain" => {
            let p = load(root, args, "dir")?;
            let suite = p.suite.clone().unwrap_or_default();
            let ask: explain::Ask = serde_json::from_value(args.clone()).context(
                "explain takes caller, model and id; tenant, action and field are optional",
            )?;
            Ok(serde_json::to_value(explain::explain(
                schema(&p)?,
                &suite,
                ask,
            )?)?)
        }
        "test" => {
            let p = load(root, args, "dir")?;
            let s = schema(&p)?;
            let suite = p
                .suite
                .as_ref()
                .context("the project has no access.tests.toml")?;
            let results = proton_core::cases::run(s, suite);
            let failed: Vec<_> = results.iter().filter(|r| !r.passed).collect();
            let lists = proton_core::cases::run_lists(s, suite);
            let wrong: Vec<_> = lists.iter().filter(|r| !r.passed).collect();
            let calls = crate::calls::run(&p);
            let not: Vec<_> = calls.results.iter().filter(|r| !r.passed()).collect();
            Ok(
                json!({ "cases": results.len(), "failed": failed.len(), "failures": failed,
                "lists": lists.len(), "lists_failed": wrong.len(), "list_failures": wrong,
                "calls": calls.of, "calls_failed": not.len(), "call_failures": not,
                "calls_not_run": calls.not_run }),
            )
        }
        "migrate" => {
            let p = load(root, args, "dir")?;
            let s = schema(&p)?;
            let d = dialect(&p, args)?;
            if let Some(url) = args["database"].as_str() {
                return Ok(serde_json::to_value(crate::waiting::report(&p.root, url)?)?);
            }
            let is = |k: &str| args[k].as_bool().unwrap_or(false);
            let force = is("force");
            if is("finish") {
                return Ok(json!({ "finished": crate::draft::finish(&p.root, s, d)? }));
            }
            if is("discard") {
                return Ok(json!({ "discarded": crate::draft::discard(&p.root, s, d, force)? }));
            }
            if is("squash") {
                return Ok(json!({ "wrote": migrations::squash(&p.root, s, d, force)? }));
            }
            let m = migrations::load(&p.root, s, d)?;
            if is("write") {
                let name = args["name"].as_str().unwrap_or_default();
                // One file, as before, or a list when the indexes may have
                // a file of their own.
                if is("draft") {
                    return Ok(json!({ "wrote": m.draft(&p.root, s, name)? }));
                }
                if is("concurrent_indexes") {
                    return Ok(json!({ "wrote": m.write_files(&p.root, s, name, true)? }));
                }
                Ok(json!({ "wrote": m.write(&p.root, s, name)? }))
            } else {
                Ok(serde_json::to_value(&m)?)
            }
        }
        "ui_note_done" => {
            let id = args["id"].as_u64().context("which note: its number")?;
            let dir = load(root, args, "dir")?.root;
            ui::notes::mark(&dir, &[id], ui::notes::State::Done)?;
            Ok(json!({ "done": id }))
        }
        "seeds" => {
            let p = load(root, args, "dir")?;
            let s = schema(&p)?;
            let c = seeds::check(&p.root, s);
            Ok(json!({
                "ok": c.problems.is_empty(),
                "problems": c.problems,
                "records": c.records,
                "untried": coverage::of(&p.root, s),
                "seeds": seeds::list(&p.root),
            }))
        }
        "list" => {
            let p = load(root, args, "dir")?;
            let s = schema(&p)?;
            let d = dialect(&p, args)?;
            let q: proton_core::list::ListQuery = serde_json::from_value(args.clone()).context(
                "list takes a model, and optionally filters, sort, joins, fields, limit and after",
            )?;
            let roles = args["as"]
                .as_str()
                .map(|r| s.role_closure(&[r.to_string()]));
            let l =
                proton_core::list::list(s, &q, roles.as_ref(), d).map_err(anyhow::Error::msg)?;
            Ok(serde_json::to_value(l)?)
        }
        "advise" => {
            let p = load(root, args, "dir")?;
            let s = schema(&p)?;
            Ok(json!({
                "indexes": proton_core::advise::advise(s, p.database),
                "references": proton_core::advise::references(s, p.database),
                "covered": proton_core::advise::covered(s),
                "search": proton_core::advise::unindexed_names(s),
                "repeated": proton_core::advise::repeated(s),
            }))
        }
        "rls" => {
            let p = load(root, args, "dir")?;
            let script = proton_core::rls::script_for(schema(&p)?, args["to"].as_str());
            Ok(json!({ "script": script.map_err(anyhow::Error::msg)? }))
        }
        "materialize" => {
            let p = load(root, args, "dir")?;
            let d = dialect(&p, args)?;
            Ok(json!({ "script": proton_core::materialize::script(schema(&p)?, d) }))
        }
        "ui_check" => {
            let p = load(root, args, "dir")?;
            let matrix = ui::plan::matrix(schema(&p)?);
            let rules = proton_core::screens::Rules::new(schema(&p)?, &matrix);
            let found = ui::found(&p.root, &ui::screens(&p.root)?, schema(&p)?, &rules);
            Ok(json!({ "findings": found }))
        }
        "ui_prepare" => {
            let p = load(root, args, "dir")?;
            let matrix = ui::plan::matrix(schema(&p)?);
            Ok(json!({ "wrote": ui::prepare(&p.root, schema(&p)?, &matrix)? }))
        }
        "ui_test" => {
            let dir = root.join(args["dir"].as_str().unwrap_or("."));
            let only: Vec<String> = match &args["screens"] {
                Value::Null => Vec::new(),
                v => serde_json::from_value(v.clone()).context("screens is a list of ids")?,
            };
            Ok(serde_json::to_value(ui::test::test(
                &dir,
                &only,
                Default::default(),
                &|_| {},
            )?)?)
        }
        "cedar" => {
            let p = load(root, args, "dir")?;
            let c = &schema(&p)?.cedar;
            Ok(json!({ "schema": c.schema, "policies": c.policies }))
        }
        other => studio::call(&at(root, args, "dir"), other, args)
            .or_else(|| cloud::call(&at(root, args, "dir"), other, args))
            .unwrap_or_else(|| bail!("unknown tool `{other}`")),
    }
}

/// What an agent reads of an answer: how each decision came about as lines of
/// text, and no SMT-LIB script of a finding, which is long.
fn brief(v: Value) -> Value {
    match v {
        Value::Object(o)
            if o.contains_key("label") && o.get("value").is_some_and(Value::is_boolean) =>
        {
            let mut lines = Vec::new();
            trace(&o, 0, &mut lines);
            lines.join("\n").into()
        }
        Value::Object(mut o) => {
            o.remove("smt");
            Value::Object(o.into_iter().map(|(k, v)| (k, brief(v))).collect())
        }
        Value::Array(all) => all.into_iter().map(brief).collect(),
        v => v,
    }
}

/// A line for a step of a decision, and for those it is made of. What `&&` and
/// `||` put together was said by the line above.
fn trace(step: &Map<String, Value>, depth: usize, lines: &mut Vec<String>) {
    let label = step["label"].as_str().unwrap_or_default();
    let parts = step.get("children").and_then(Value::as_array);
    let whole = depth > 0 && parts.is_some() && !label.contains(": ");
    let joined = whole && [" && ", " || "].iter().any(|by| label.contains(by));
    if !joined {
        let mark = if step["value"] == true { '✓' } else { '✗' };
        lines.push(format!("{}{mark} {label}", "  ".repeat(depth)));
    }
    for part in parts.into_iter().flatten().filter_map(Value::as_object) {
        trace(part, depth + usize::from(!joined), lines);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::brief::About;

    fn example() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects")
    }

    fn call_tool(name: &str, args: Value) -> Value {
        let msg = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call",
                          "params": { "name": name, "arguments": args } });
        let r = handle(&example(), &msg).expect("a reply");
        assert_eq!(r["id"], 7);
        r["result"].clone()
    }

    #[test]
    fn speaks_mcp() {
        let init = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
                           "params": { "protocolVersion": "2025-06-18" } });
        let r = handle(&example(), &init).unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
        let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert!(handle(&example(), &note).is_none());
        let list = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" });
        let tools = handle(&example(), &list).unwrap()["result"]["tools"].clone();
        assert_eq!(tools.as_array().unwrap().len(), 30);
        let bad = json!({ "jsonrpc": "2.0", "id": 3, "method": "nope" });
        assert_eq!(handle(&example(), &bad).unwrap()["error"]["code"], -32601);
    }

    #[test]
    fn a_release_for_no_database_is_refused() {
        for wrong in [json!("postgresql"), json!(1)] {
            let r = call_tool("release", json!({ "base": "HEAD", "for": wrong }));
            assert_eq!(r["isError"], true, "{r}");
            let says = r["content"][0]["text"].as_str().unwrap();
            assert!(says.contains("postgres or sqlite"), "{says}");
        }
    }

    #[test]
    fn a_guide_is_read_as_it_is() {
        let r = call_tool("guide", json!({ "name": "cedar" }));
        let text = r["content"][0]["text"].as_str().unwrap();
        assert!(text.starts_with("# Writing Proton projects in Cedar\n"));
        let r = call_tool("guide", json!({ "name": "nope" }));
        assert_eq!(r["isError"], true);
    }

    #[test]
    fn tools_report_findings_and_errors() {
        let r = call_tool("prove", json!({}));
        assert_eq!(r["isError"], false);
        let v: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(v["summary"]["refuted"], 14);
        assert!(v["findings"][0]["counterexample"].is_object());
        assert!(v["findings"][0].get("smt").is_none());
        let step = &v["findings"][0]["counterexample"]["steps"][0];
        let trace = step["decision"]["trace"].as_str().unwrap();
        assert!(trace.lines().count() > 1, "{trace}");

        let r = call_tool("matrix", json!({}));
        let v: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
        let read = v["rights"]["Project"]["read"].as_object().unwrap();
        let roles: usize = read.values().map(|r| r.as_array().unwrap().len()).sum();
        assert_eq!(
            roles,
            v["roles"].as_array().unwrap().len(),
            "each role once"
        );

        let r = call_tool("diff", json!({ "old": "../projects-fixed" }));
        let v: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(!v["changes"].as_array().unwrap().is_empty());

        let r = call_tool("explain", json!({ "caller": "user:1" }));
        assert_eq!(r["isError"], true);

        let r = call_tool(
            "list",
            json!({ "model": "Project", "sort": { "field": "budget", "desc": true }, "joins": ["workspace"] }),
        );
        assert_eq!(r["isError"], false);
        let v: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(v["sql"].as_str().unwrap().contains("CASE WHEN"));
        assert!(v["columns"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "budget" && c["masked"] == true));
    }

    /// The answer of a tool on the project in `dir`, or why there is none.
    fn on(dir: &Path, name: &str, args: Value) -> Result<Value, String> {
        call(dir, name, &args).map_err(|e| format!("{e:#}"))
    }

    #[test]
    fn a_decision_is_told_in_lines() {
        let leaf = |label: &str, value| json!({ "label": label, "value": value });
        let both = json!({ "label": "a && b", "value": false, "children": [leaf("a", true), leaf("b", false)] });
        let step = json!({ "label": "read", "expected": true, "smt": "", "trace":
            { "label": "allow: (a && b) || c", "value": false, "children": [both, leaf("c", false)] } });
        let lines = "✗ allow: (a && b) || c\n  ✓ a\n  ✗ b\n  ✗ c";
        let said = json!({ "label": "read", "expected": true, "trace": lines });
        assert_eq!(brief(step), said);
    }

    #[test]
    fn an_agent_does_what_studios_pages_do() {
        let dir = std::env::temp_dir().join(format!("proton-mcp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("schema")).unwrap();
        let write = |file: &str, text: &str| std::fs::write(dir.join(file), text).unwrap();
        write("proton.toml", "runtime = \"atom\"\ndatabase = \"sqlite\"\n");
        write(
            "schema/app.cedarschema",
            "@tenant entity Shop { admin: Role };\nentity Tag in [Shop] { shop: Shop };",
        );
        write(
            "schema/app.cedar",
            "@id(\"read\") permit (principal, action == Action::\"read\", resource is Tag);",
        );

        let change =
            json!({ "do": "save_field", "model": "Tag", "name": "title", "type": "String" });
        assert_eq!(on(&dir, "model_change", change).unwrap()["ok"], true);
        let text = std::fs::read_to_string(dir.join("schema/app.cedarschema")).unwrap();
        assert!(text.contains("title: String"), "{text}");
        let lacking = json!({ "do": "save_field", "model": "Tag" });
        assert!(on(&dir, "model_change", lacking).is_err());

        // There is a database once it is asked for, never before.
        let sql = json!({ "sql": "select title from tag" });
        assert!(on(&dir, "query", sql.clone())
            .unwrap_err()
            .contains("no database"));
        assert_eq!(on(&dir, "database", json!({})).unwrap()["exists"], false);
        on(
            &dir,
            "migrate",
            json!({ "dialect": "sqlite", "write": true, "name": "init" }),
        )
        .unwrap();
        let made = on(&dir, "database", json!({ "apply": true })).unwrap();
        assert_eq!(made["state"]["pending"], json!([]), "{made}");
        assert!(dir.join(TOUCHED).exists());
        assert_eq!(on(&dir, "query", sql).unwrap()["columns"], json!(["title"]));
        for sql in ["delete from tag", "drop table tag"] {
            assert!(on(&dir, "query", json!({ "sql": sql })).is_err());
        }
        let write = json!({ "sql": "delete from tag", "write": true });
        assert!(on(&dir, "query", write).is_err());

        assert_eq!(on(&dir, "notes", json!({})).unwrap()["open"], json!([]));

        // What was asked for in Studio comes with the project as it is now.
        assert_eq!(on(&dir, "tasks", json!({})).unwrap()["task"], json!(null));
        let (said, text) = ("Shorter".to_owned(), "Make titles shorter".to_owned());
        crate::studio::tasks::add(&dir, said, About::Project, text, vec![]).unwrap();
        let task = on(&dir, "tasks", json!({})).unwrap();
        let asked = task["asked"].as_str().unwrap();
        assert!(asked.contains("title text"), "{asked}");
        assert!(asked.ends_with("Task: Make titles shorter"), "{asked}");
        let done = json!({ "id": task["task"], "report": "Done" });
        on(&dir, "task_done", done).unwrap();
        assert!(on(&dir, "task_done", json!({ "id": 9 })).is_err());
        assert!(on(&dir, "theme", json!({ "set": { "--x": "1" } })).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
