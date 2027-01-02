//! How fast Atom answers, in every shape of access of the roadmap.
//!
//! ```text
//! cargo run --release -p atom --example load                         # SQLite
//! DATABASE_URL=postgres://… cargo run --release -p atom --example load
//!   --records 100000   of each large model
//!   --clients 1,16     that ask at once, one after another
//!   --seconds 1.5      for each case and number of clients
//!   --only page,jobs   cases whose name has one of these in it
//!   --json out.json    the figures, to compare with later
//! ```
//!
//! Atom runs in this process and is asked over TCP. The database must be empty:
//! the tool fills it. Statements are counted on one request.

mod backlog;
mod functions;
mod jobs;
mod statements;
mod workers;
mod world;
mod writers;

use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use anyhow::{ensure, Context as _};
use atom::{
    config::{Config, DbPoolConfig, SecretBytes},
    db::Database,
    http_server, keys, metrics, routes,
    state::AppState,
};
use serde_json::{json, Value};
use uuid::Uuid;

struct Args {
    records: usize,
    clients: Vec<usize>,
    time: Duration,
    only: String,
    json: Option<String>,
}

impl Args {
    fn wants(&self, case: &str) -> bool {
        self.only.split(',').any(|part| case.contains(part))
    }
}

fn args() -> anyhow::Result<Args> {
    let mut given: HashMap<String, String> = HashMap::new();
    let mut words = std::env::args().skip(1);
    while let Some(name) = words.next() {
        let value = words
            .next()
            .with_context(|| format!("{name} needs a value"))?;
        given.insert(name, value);
    }
    let mut take = |name: &str, or: &str| given.remove(name).unwrap_or(or.into());
    let args = Args {
        records: take("--records", "100000").parse()?,
        clients: (take("--clients", "1,16").split(','))
            .map(str::parse)
            .collect::<Result<_, _>>()?,
        time: Duration::from_secs_f64(take("--seconds", "1.5").parse()?),
        only: take("--only", ""),
        json: Some(take("--json", "")).filter(|path| !path.is_empty()),
    };
    ensure!(given.is_empty(), "unknown: {:?}", given.keys());
    ensure!(args.records >= 1000, "--records: at least 1000");
    Ok(args)
}

/// A client's own connections to Atom.
#[derive(Clone)]
struct Client {
    http: reqwest::Client,
    base: String,
}

impl Client {
    async fn post(&self, path: &str, token: &str, body: &Value) -> anyhow::Result<(u16, Value)> {
        let mut request = self.http.post(format!("{}{path}", self.base)).json(body);
        if !token.is_empty() {
            request = request.bearer_auth(token);
        }
        let answer = request.send().await?;
        let status = answer.status().as_u16();
        Ok((status, answer.json().await.unwrap_or(Value::Null)))
    }

    async fn person(&self, name: &str) -> anyhow::Result<(Uuid, String)> {
        let (email, secret) = (format!("{name}@example.test"), "Load-Pass-4821!");
        let account = json!({ "name": name, "email": email, "password": secret });
        let (_, made) = self.post("/auth/signup", "", &account).await?;
        let sign_in = json!({ "identifier": email, "secret": secret });
        let (_, session) = self.post("/auth/login", "", &sign_in).await?;
        let id = made["entity_id"].as_str();
        let id = id.with_context(|| made.to_string())?.parse()?;
        Ok((id, session["token"].as_str().context("sign in")?.into()))
    }
}

/// Atom's own times of the stages of an operation: seconds so far, and how
/// often.
fn stages(db: &Database) -> BTreeMap<String, (f64, f64)> {
    let mut stages = BTreeMap::<String, (f64, f64)>::new();
    for line in metrics::render(db).lines() {
        let stage = (line.strip_prefix(metrics::APP_STAGE_DURATION))
            .and_then(|l| Some((l, l.split_once("stage=\"")?.1.split_once('"')?.0)))
            .zip(line.rsplit(' ').next().and_then(|n| n.parse::<f64>().ok()));
        if let Some(((line, stage), value)) = stage {
            let entry = stages.entry(stage.into()).or_default();
            match (line.starts_with("_sum"), line.starts_with("_count")) {
                (true, _) => entry.0 += value,
                (_, true) => entry.1 += value,
                _ => {}
            }
        }
    }
    stages
}

/// Megabytes of the tables the tool filled, and of the indexes on them.
async fn sizes(db: &Database) -> anyhow::Result<Value> {
    let tables = "('note', 'document', 'folder', 'page', 'ticket', 'grants')";
    let sql = match db {
        Database::Postgres(_) => format!(
            "SELECT sum(pg_table_size(oid))::float8, sum(pg_indexes_size(oid))::float8
             FROM pg_class WHERE relkind = 'r' AND relname IN {tables}"
        ),
        Database::Sqlite(_) => format!(
            "SELECT total(pgsize) FILTER (WHERE type = 'table'),
                    total(pgsize) FILTER (WHERE type = 'index')
             FROM dbstat s JOIN sqlite_schema m ON m.name = s.name
             WHERE s.aggregate = 1 AND m.tbl_name IN {tables}"
        ),
    };
    let (rows, indexes): (f64, f64) =
        atom::db::on_pool!(db, |conn| sqlx::query_as(&sql).fetch_one(conn).await)?;
    let mb = |bytes: f64| (bytes / 1e6).round();
    Ok(json!({ "tables_mb": mb(rows), "indexes_mb": mb(indexes) }))
}

fn machine() -> Value {
    let read = |path, key: &str| {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let line = text
            .lines()
            .find(|l| l.starts_with(key))
            .unwrap_or_default();
        line.split_once(':').map(|(_, v)| v.trim().to_string())
    };
    json!({
        "cpu": read("/proc/cpuinfo", "model name"),
        "threads": std::thread::available_parallelism().map_or(0, usize::from),
        "memory": read("/proc/meminfo", "MemTotal"),
        "os": std::env::consts::OS,
        "optimized": !cfg!(debug_assertions),
    })
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = args()?;
    statements::watch();
    let dir = std::env::temp_dir().join(format!("atom-load-{}", Uuid::new_v4()));
    let result = run(&args, &dir).await;
    std::fs::remove_dir_all(&dir).ok();
    result
}

async fn run(args: &Args, dir: &std::path::Path) -> anyhow::Result<()> {
    let project = dir.join("app");
    for (name, text) in world::FILES
        .iter()
        .chain([&("proton.toml", world::SETTINGS)])
    {
        let at = project.join(name);
        std::fs::create_dir_all(at.parent().context("a folder")?)?;
        std::fs::write(at, text)?;
    }
    atom_app::testing::project_with(&project, world::MODELS, world::RULES)?;
    std::env::set_var(atom_app::APP_DIR, project);
    metrics::init(true);

    let url = match std::env::var("DATABASE_URL") {
        Ok(url) => url,
        Err(_) => format!("sqlite://{}", dir.join("load.db").display()),
    };
    let db = Database::connect(&url, &DbPoolConfig::default()).await?;
    atom_app::migrate(&db).await?;
    let mut config = Config::for_tests();
    config.self_registration_enabled = true;
    config.dev_allow_unverified_email_login = true;
    config.app_local_hosts = vec![functions::HOST.into()];
    functions::serve().await?;
    config.signing_keys.key_encryption_key = Some(SecretBytes::new(vec![7; 32])?);
    let active = keys::rotate(&db, &config.signing_keys).await?;
    let served = config.http_server;
    let state = AppState::new(db.clone(), config, active, None);
    let state = state.with_operations(world::operations().await);
    let app = routes::create_router(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let client = Client {
        http: reqwest::Client::new(),
        base: format!("http://{}", listener.local_addr()?),
    };
    let stop = std::future::pending();
    tokio::spawn(http_server::serve_with_shutdown(
        listener, app, served, 64, stop,
    ));

    let (member, member_token) = client.person("load-member").await?;
    let (admin, admin_token) = client.person("load-admin").await?;
    let began = Instant::now();
    let world = Arc::new(world::fill(&db, member, admin, args.records).await);
    let sizes = sizes(&db).await?;
    println!(
        "{} with {} of each, filled in {:.1?}\n{sizes}\n{}\n",
        db.kind(),
        args.records,
        began.elapsed(),
        machine()
    );
    println!(
        "{:<26}{:>8}{:>10}{:>10}{:>10}{:>12}{:>10}",
        "", "clients", "p50 ms", "p95 ms", "a second", "statements", "plan ms"
    );

    let mut figures = Vec::new();
    for ask in world::asks().into_iter().chain([functions::ask()]) {
        if !args.wants(ask.name) {
            continue;
        }
        let ask = Arc::new(ask);
        let token = if ask.admin {
            &admin_token
        } else {
            &member_token
        };
        // The fewest: a new connection asks PostgreSQL about its types.
        let mut statements = usize::MAX;
        for n in 0..12 {
            let counting = statements::Count::start();
            let (status, answer) = client.post(ask.path, token, &(ask.body)(&world, n)).await?;
            statements = statements.min(counting.end());
            // GraphQL says with a 200 what went wrong.
            ensure!(
                status == ask.status && answer.get("errors").is_none(),
                "{}: {status} {answer}",
                ask.name
            );
        }
        for &clients in &args.clients {
            let next = Arc::new(AtomicUsize::new(12));
            let before = stages(&db);
            let began = Instant::now();
            let mut tasks = tokio::task::JoinSet::new();
            for _ in 0..clients {
                let (client, ask, world) = (client.clone(), ask.clone(), world.clone());
                let (token, next, time) = (token.clone(), next.clone(), args.time);
                tasks.spawn(async move {
                    let mut took = Vec::new();
                    while began.elapsed() < time {
                        let n = next.fetch_add(1, Ordering::Relaxed);
                        let body = (ask.body)(&world, n);
                        let asked = Instant::now();
                        let (status, answer) = client.post(ask.path, &token, &body).await?;
                        took.push(asked.elapsed());
                        ensure!(status == ask.status, "{}: {status} {answer}", ask.name);
                    }
                    Ok(took)
                });
            }
            let mut took = Vec::new();
            while let Some(client) = tasks.join_next().await {
                took.extend(client??);
            }
            let elapsed = began.elapsed().as_secs_f64();
            took.sort_unstable();
            let ms =
                |part: f64| took[((took.len() - 1) as f64 * part) as usize].as_secs_f64() * 1e3;
            let stage_ms: BTreeMap<String, f64> = (stages(&db).into_iter())
                .filter_map(|(stage, (seconds, times))| {
                    let was = before.get(&stage).copied().unwrap_or_default();
                    let times = times - was.1;
                    (times > 0.0).then(|| (stage, (seconds - was.0) / times * 1e3))
                })
                .collect();
            let plan = stage_ms.get("list_plan");
            let rate = took.len() as f64 / elapsed;
            println!(
                "{:<26}{clients:>8}{:>10.2}{:>10.2}{rate:>10.0}{statements:>12}{:>10}",
                ask.name,
                ms(0.5),
                ms(0.95),
                plan.map_or(String::new(), |ms| format!("{ms:.3}")),
            );
            figures.push(json!({
                "case": ask.name, "clients": clients, "p50_ms": ms(0.5), "p95_ms": ms(0.95),
                "per_second": rate, "statements": statements, "stages_ms": stage_ms,
            }));
        }
    }
    // Last: they write to the same records.
    let record = json!({ "tenant_id": world.tenant, "model": "Ticket",
        "id": world.tickets[0], "values": { "title": "changed" } });
    let functions = match args.wants("functions") {
        true => {
            let record = record.clone();
            functions::measure(&world, &client, &member_token, &admin_token, record).await?
        }
        false => Value::Null,
    };
    println!("\nfunctions {functions:#}");
    let jobs = match args.wants("jobs") {
        true => jobs::measure(&state, &client, &admin_token, record.clone()).await?,
        false => Value::Null,
    };
    println!("\njobs {jobs:#}");
    let backlog = match args.wants("backlog") {
        true => backlog::measure(&state, &world, &client, &admin_token, &record).await?,
        false => Value::Null,
    };
    println!("\nbacklog {backlog:#}");
    let workers = match args.wants("workers") {
        true => workers::measure(&state, &client).await?,
        false => Value::Null,
    };
    println!("\nworkers {workers:#}");
    let writers = match args.wants("writers") {
        true => writers::measure(state.pool()).await?,
        false => Value::Null,
    };
    println!("\nwriters {writers:#}");
    if let Some(path) = &args.json {
        let text = serde_json::to_string_pretty(&json!({
            "database": db.kind().as_str(), "records": args.records,
            "seconds": args.time.as_secs_f64(), "machine": machine(), "sizes": sizes, "figures": figures, "functions": functions, "jobs": jobs, "backlog": backlog, "workers": workers, "writers": writers,
        }))?;
        std::fs::write(path, text + "\n")?;
    }
    Ok(())
}
