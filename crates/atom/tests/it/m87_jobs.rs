//! Jobs: operations that Atom runs later, as a service of its own. They start
//! with the write that causes them and end with what they do, whatever goes
//! wrong between. On PostgreSQL and SQLite.

use std::io::{BufRead as _, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use atom::config::DbPoolConfig;
use atom::db::{testing, Database};
use atom_api::jobs::pass;
use atom_app::jobs::{account, Does, ATTEMPTS, STEPS};
use atom_app::operations::{Context, Fault, Input, Operations};
use axum::http::{Method, StatusCode};
use chrono::Utc;
use serde_json::{json, Value};
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::common::{
    app::World,
    db::{query, query_scalar},
};

const MODELS: &str = r#"
entity Task in [Tenant] { tenant: Tenant, owner: Human, how: String, runs: Long, open: Bool };
action "work", "close", "plan", "postpone" appliesTo { principal: [Human, ServiceAccount], resource: [Task] };
action "sweep" appliesTo { principal: [Human, ServiceAccount], resource: [Tenant] };
"#;

const RULES: &str = r#"
permit (principal, action in [Action::"read", Action::"create", Action::"update", Action::"delete", Action::"plan", Action::"postpone"], resource is Task)
when { resource.owner == principal };
permit (principal, action in [Action::"work", Action::"close"], resource is Task)
when { context.platform_roles.contains("workers") && resource.how != "forbidden" };
permit (principal, action in [Action::"read", Action::"update"], resource is Task)
when { context.platform_roles.contains("workers") };
permit (principal, action == Action::"sweep", resource is Tenant)
when { context.platform_roles.contains("workers") };
permit (principal, action == Action::"read", resource is Tenant)
when { context.platform_roles.contains("workers") };
"#;

const SETTINGS: &str = r#"
runtime = "atom"
[operations."Task.plan"]
input = { job = "String", on = "String", "at?" = "Long" }
result = "Task"
handler = "native:plan"
[operations."Task.postpone"]
input = { on = "String", soon = "Bool" }
result = "Task"
handler = "operations/postpone.ts#postpone"
[operations."Task.work"]
result = "Task"
handler = "native:work"
[operations."Task.close"]
result = "Task"
handler = "native:close"
[operations."Tenant.sweep"]
result = "Tenant"
handler = "native:sweep"

[jobs.expire]
after = "Task.create"
delay = "15m"
run = "Task.work"
role = "workers"
[jobs.work]
run = "Task.work"
role = "workers"
[jobs.close]
run = "Task.close"
role = "workers"
[jobs.sweep]
every = "1d"
at = "02:00"
run = "Tenant.sweep"
role = "workers"
"#;

const SCRIPT: &str = r#"
import type { Operation } from "./atom"

export const postpone: Operation<"Task.postpone"> = async ({ jobs, target, now }, { on, soon }) => {
  if (soon) await jobs.enqueue("work", on)
  else await jobs.schedule("work", on, now + 60n)
  return target
}
"#;

/// What a slow run says once it has written, and before it ends.
const WORKED: &str = "worked";

/// Lets go of the runs that wait in `work`, where a test holds them.
static GATE: Semaphore = Semaphore::const_new(0);

/// A person plans a job on a task of theirs, or on another record.
async fn plan(ctx: Context, input: Input) -> Result<Uuid, Fault> {
    ctx.get("Task", ctx.target()).await?;
    let text = |name: &str| input[name].as_str().unwrap_or_default();
    let on = match text("on") {
        "itself" => ctx.target(),
        other => other.parse().map_err(|_| Fault::invalid("no id"))?,
    };
    match input.get("at").and_then(Value::as_i64) {
        Some(at) => ctx.schedule(text("job"), on, at).await?,
        None => ctx.enqueue(text("job"), on).await?,
    }
    Ok(ctx.target())
}

/// What the jobs do with a task, by what it says.
async fn work(ctx: Context, _: Input) -> Result<Uuid, Fault> {
    let id = ctx.target();
    let task = ctx.get("Task", id).await?;
    let change = json!({ "runs": { "add": 1 } });
    ctx.update("Task", id, change, None).await?;
    match task.text("how")? {
        "broken" => return Err(Fault::broken("a mistake in the code")),
        "no" => return Err(Fault::invalid("not this one")),
        "held" => GATE.acquire().await.expect("the gate").forget(),
        // Long enough to be killed between its write and its end.
        "slow" => {
            println!("{WORKED}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // Started again at once by what it starts, without end.
        "circle" => ctx.enqueue("close", id).await?,
        // Does not look whether the job was started.
        "careless" => drop(ctx.schedule("close", id, ctx.now() * 1000).await),
        // Thinks better of it.
        "patient" => {
            ctx.enqueue("close", id).await?;
            ctx.schedule("close", id, ctx.now() + 3600).await?;
        }
        // Every hour, without end.
        "hourly" => ctx.schedule("work", id, ctx.now() + 3600).await?,
        _ => {}
    }
    Ok(id)
}

async fn close(ctx: Context, _: Input) -> Result<Uuid, Fault> {
    ctx.enqueue("work", ctx.target()).await?;
    Ok(ctx.target())
}

/// Close the open tasks of the tenant, forty at a time.
async fn sweep(ctx: Context, _: Input) -> Result<Uuid, Fault> {
    let open = json!({ "filters": [{ "field": "open", "op": "eq", "value": true }], "limit": 40 });
    let found = ctx.list("Task", open).await?;
    for task in &found {
        let closed = json!({ "open": false, "runs": { "add": 1 } });
        ctx.update("Task", task.id()?, closed, None).await?;
    }
    if found.len() == 40 {
        ctx.enqueue("sweep", ctx.target()).await?;
    }
    Ok(ctx.target())
}

/// The app of this module.
fn load() {
    let files = [("operations/postpone.ts", SCRIPT)];
    crate::common::load("Task", MODELS, RULES, SETTINGS, &files);
}

/// Atom with the app, on what `db` has.
async fn atom_on(db: Database) -> World {
    let mut w = World::start(db).await;
    let code = Operations::new()
        .operation("plan", plan)
        .operation("work", work)
        .operation("close", close)
        .operation("sweep", sweep);
    let code = atom_js::with_scripts(app(), code).await;
    let code = code.expect("the scripts");
    code.check(app()).expect("the operations of the app");
    w.state = w.state.with_operations(code);
    let keys = &w.state.config.signing_keys;
    (atom::bootstrap::prepare_jobs(w.state.pool(), keys, app()).await).expect("prepared");
    w
}

/// A tenant with Ada in it, and the jobs of its app.
struct Office {
    w: World,
    id: Uuid,
    ada_id: Uuid,
    ada: String,
}

impl Office {
    async fn open() -> Self {
        load();
        Self::on(crate::common::pool().await).await
    }

    async fn on(db: Database) -> Self {
        // Another test's tenants would be swept too, and their jobs run.
        for table in ["jobs", "task", "tenants"] {
            let all = format!("DELETE FROM {table}");
            query(&all).execute(&db).await.expect("none left");
        }
        let w = atom_on(db).await;
        let id = w.tenant("Office").await;
        let (ada_id, ada) = w.person("ada").await;
        w.join(id, ada_id, "member").await;
        Self { w, id, ada_id, ada }
    }

    async fn post(&self, token: &str, path: &str, body: Value) -> (StatusCode, Value) {
        self.w.send(Method::POST, path, token, Some(body)).await
    }

    fn task(&self, how: &str) -> Value {
        json!({ "owner": self.ada_id, "how": how, "runs": 0, "open": true })
    }

    async fn add(&self, how: &str) -> Uuid {
        let body = json!({ "model": "Task", "tenant_id": self.id, "values": self.task(how) });
        let (status, made) = self.post(&self.ada, "/app/create", body).await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        made["id"].as_str().expect("id").parse().expect("uuid")
    }

    async fn plan(&self, task: Uuid, job: &str, on: &str, at: Option<i64>) -> (StatusCode, Value) {
        let body = json!({
            "operation": "Task.plan", "tenant_id": self.id, "id": task,
            "input": { "job": job, "on": on, "at": at },
        });
        self.post(&self.ada, "/app/execute", body).await
    }

    /// A task with `how`, on which `work` is to run now.
    async fn working(&self, how: &str) -> Uuid {
        let task = self.add(how).await;
        let (status, says) = self.plan(task, "work", "itself", None).await;
        assert_eq!(status, StatusCode::OK, "{says}");
        task
    }

    /// Run what is due until nothing is: how many jobs that were.
    async fn run(&self) -> usize {
        let mut all = 0;
        loop {
            match pass(&self.w.state).await.expect("a pass") {
                0 => return all,
                some => all += some,
            }
        }
    }

    async fn runs(&self, task: Uuid) -> i64 {
        let runs = query_scalar::<i64>("SELECT runs FROM task WHERE id = $1").bind(task);
        runs.fetch_one(self.w.state.pool()).await.expect("runs")
    }

    async fn count(&self, sql: &str) -> i64 {
        let count = query_scalar::<i64>(sql).fetch_one(self.w.state.pool());
        count.await.expect("count")
    }

    /// `set` of the job `name` on `id`, from behind.
    async fn set(&self, set: &str, name: &str, id: Uuid) {
        let sql = format!("UPDATE jobs SET {set} WHERE name = $1 AND target_id = $2");
        let done = query(&sql).bind(name).bind(id).execute(self.w.state.pool());
        assert_eq!(done.await.expect("set").rows_affected(), 1, "{name}");
    }

    /// Have the job `name` on `id` be due, as if its time had passed.
    async fn now(&self, name: &str, id: Uuid) {
        self.set("due_at = created_at", name, id).await;
    }

    /// The jobs there are, as one who keeps Atom reads them.
    async fn jobs(&self, of: &str) -> Vec<Value> {
        let keeper = self.keeper().await;
        let path = format!("/app/jobs{of}");
        let (status, all) = self.w.send(Method::GET, &path, &keeper, None).await;
        assert_eq!(status, StatusCode::OK, "{all}");
        let items = all["items"].as_array().expect("items").clone();
        // The clock of the sweep is always there.
        items.into_iter().filter(|j| !j["id"].is_null()).collect()
    }

    async fn keeper(&self) -> String {
        let (id, token) = self.w.person("keeper").await;
        query("INSERT INTO platform_roles (principal_id, role) VALUES ($1, 'atom-admin')")
            .bind(id)
            .execute(self.w.state.pool())
            .await
            .expect("a keeper");
        token
    }
}

fn app() -> &'static atom_app::App {
    atom_app::atom_project().expect("app")
}

/// The job is there when the write is, once, and gone when its work is done.
/// The history says which service did it, and for whom.
#[tokio::test]
#[ignore]
async fn a_job_starts_with_its_write_and_ends_with_its_work() {
    let of = Office::open().await;
    // The second write is refused, so the first makes no job.
    let other = json!({ "owner": Uuid::new_v4(), "how": "", "runs": 0, "open": true });
    let create = |values| json!({ "op": "create", "model": "Task", "values": values });
    let both = json!({ "tenant_id": of.id, "writes": [create(of.task("")), create(other)] });
    let (status, _) = of.post(&of.ada, "/app/write", both).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(of.jobs("").await.is_empty());
    // Sent again under its key, a write starts no second one.
    let one = json!({ "tenant_id": of.id, "writes": [create(of.task(""))], "retry_key": "a" });
    let (_, first) = of.post(&of.ada, "/app/write", one.clone()).await;
    assert_eq!(of.post(&of.ada, "/app/write", one.clone()).await.1, first);
    let task: Uuid = (first["items"][0]["id"].as_str().expect("id"))
        .parse()
        .expect("uuid");
    let jobs = of.jobs("").await;
    let [job] = jobs.as_slice() else {
        panic!("{jobs:?}");
    };
    let is = (
        &job["job"],
        &job["operation"],
        &job["id"],
        &job["state"],
        &job["started_by"],
    );
    let expected = json!(["expire", "Task.work", task, "waiting", of.ada_id]);
    assert_eq!(json!([is.0, is.1, is.2, is.3, is.4]), expected);

    assert_eq!(of.run().await, 0, "not for fifteen minutes");
    of.now("expire", task).await;
    assert_eq!(of.run().await, 1);
    assert_eq!(of.runs(task).await, 1);
    assert!(of.jobs("").await.is_empty());
    // Nor does it come back when the request does.
    assert_eq!(of.post(&of.ada, "/app/write", one).await.1, first);
    assert_eq!(of.run().await, 0);

    let sql = "SELECT details FROM audit_logs WHERE event = 'app.operation.execute' AND actor_entity_id = $1 AND target_id = $2";
    let done = query_scalar::<Value>(sql)
        .bind(account("workers"))
        .bind(task);
    let done = done
        .fetch_one(of.w.state.pool())
        .await
        .expect("its history");
    assert_eq!(
        (&done["job"], &done["started_by"]),
        (&json!("expire"), &json!(of.ada_id))
    );
}

/// A record has one job of a name: starting it again moves it. It starts on a
/// record its caller had to do with, and on no other.
#[tokio::test]
#[ignore]
async fn a_job_is_moved_and_not_doubled() {
    let of = Office::open().await;
    let task = of.add("").await;
    let now = chrono::Utc::now().timestamp();
    for at in [now + 7200, now + 3600] {
        assert_eq!(
            of.plan(task, "work", "itself", Some(at)).await.0,
            StatusCode::OK
        );
        let jobs = of.jobs("?job=work").await;
        assert_eq!(jobs.len(), 1, "{jobs:?}");
        let due: chrono::DateTime<chrono::Utc> = jobs[0]["due_at"]
            .as_str()
            .expect("due")
            .parse()
            .expect("a time");
        assert!((due.timestamp() - at).abs() < 5, "{due}");
    }
    assert_eq!(of.run().await, 0);
    // One whose time has passed runs at once.
    assert_eq!(
        of.plan(task, "work", "itself", Some(now - 60)).await.0,
        StatusCode::OK
    );
    assert_eq!((of.run().await, of.runs(task).await), (1, 1));

    let unread = of.add("").await;
    for (job, on) in [
        ("work", unread),
        ("work", of.id),
        ("sweep", of.id),
        ("none", task),
    ] {
        let (status, _) = of.plan(task, job, &on.to_string(), None).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{job} on {on}");
    }
    assert!(of.jobs("?job=work").await.is_empty());
}

/// It waits for its tenant, without using an attempt, and ends with its record.
#[tokio::test]
#[ignore]
async fn a_job_waits_for_its_tenant_and_ends_with_its_record() {
    let of = Office::open().await;
    let task = of.working("").await;
    let tenant = |status: &str| {
        let sql = format!("UPDATE tenants SET status = '{status}' WHERE id = $1");
        query(&sql).bind(of.id).execute(of.w.state.pool())
    };
    for status in ["frozen", "inactive"] {
        tenant(status).await.expect(status);
        assert_eq!(of.run().await, 0, "{status}");
        assert_eq!(of.jobs("?job=work").await[0]["attempts"], 0, "{status}");
    }
    tenant("active").await.expect("active");
    assert_eq!((of.run().await, of.runs(task).await), (1, 1));

    // Who keeps Atom deletes the tenant, and may bring it back for a while.
    let task = of.working("").await;
    let keeper = of.keeper().await;
    let at = format!("/tenants/{}", of.id);
    let (status, said) = of.w.send(Method::DELETE, &at, &keeper, None).await;
    assert!(status.is_success(), "{said}");
    assert_eq!(of.run().await, 0);
    assert_eq!(of.jobs("?job=work").await[0]["attempts"], 0);
    let back = format!("{at}/restore");
    let (status, said) = of.w.send(Method::POST, &back, &keeper, None).await;
    assert!(status.is_success(), "{said}");
    assert_eq!((of.run().await, of.runs(task).await), (1, 1));

    let task = of.working("").await;
    let gone = json!({ "model": "Task", "tenant_id": of.id, "id": task });
    assert_eq!(
        of.post(&of.ada, "/app/delete", gone).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(of.run().await, 1);
    assert!(of.jobs("?job=work").await.is_empty());

    of.working("").await;
    query("DELETE FROM task")
        .execute(of.w.state.pool())
        .await
        .expect("no tasks");
    query("DELETE FROM tenants")
        .execute(of.w.state.pool())
        .await
        .expect("no tenants");
    assert!(of.jobs("").await.is_empty(), "they went with the tenant");
}

/// A refusal is kept at once, and a mistake is tried for a day first. Who
/// keeps Atom sees why, and has it run again.
#[tokio::test]
#[ignore]
async fn a_job_that_fails_is_kept_and_can_run_again() {
    let of = Office::open().await;
    let (forbidden, no) = (of.working("forbidden").await, of.working("no").await);
    of.run().await;
    for (task, why) in [(forbidden, "not allowed"), (no, "not this one")] {
        let all = of.jobs("?job=work&failed=true").await;
        let job = all.iter().find(|j| j["id"] == json!(task)).expect("kept");
        assert_eq!(
            (&job["state"], &job["attempts"]),
            (&json!("failed"), &json!(1))
        );
        assert!(job["error"].as_str().expect("why").contains(why), "{job}");
        assert_eq!(of.runs(task).await, 0);
    }
    let told = "SELECT COUNT(*) FROM event_outbox WHERE event = 'app.job.fail'";
    assert!(of.count(told).await >= 2);

    let again = json!({ "job": "work", "id": forbidden });
    for path in ["/app/jobs/retry", "/app/jobs"] {
        let method = if path == "/app/jobs" {
            Method::GET
        } else {
            Method::POST
        };
        let body = (method == Method::POST).then(|| again.clone());
        let (status, _) = of.w.send(method, path, &of.ada, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
    query("UPDATE task SET how = '' WHERE id = $1")
        .bind(forbidden)
        .execute(of.w.state.pool())
        .await
        .expect("allowed now");
    let keeper = of.keeper().await;
    let (status, says) = of.post(&keeper, "/app/jobs/retry", again.clone()).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{says}");
    assert_eq!((of.run().await, of.runs(forbidden).await), (1, 1));
    let (status, _) = of.post(&keeper, "/app/jobs/retry", again).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let broken = of.working("broken").await;
    assert_eq!(of.run().await, 1, "the next attempt is later");
    let job = &of.jobs("?job=work&failed=false").await[0];
    assert_eq!(
        (&job["state"], &job["attempts"]),
        (&json!("waiting"), &json!(1))
    );
    of.now("work", broken).await;
    of.set(&format!("attempts = {}", ATTEMPTS - 1), "work", broken)
        .await;
    assert_eq!(of.run().await, 1);
    let job = (of.jobs("?failed=true").await.into_iter()).find(|j| j["id"] == json!(broken));
    let job = job.expect("given up");
    assert!(
        job["error"].as_str().expect("why").contains("a mistake"),
        "{job}"
    );
    assert_eq!(of.runs(broken).await, 0, "nothing of it lasts");
}

/// Jobs that start one another come to an end, and one that keeps an hour
/// between its runs goes on.
#[tokio::test]
#[ignore]
async fn a_circle_in_the_code_ends() {
    let of = Office::open().await;
    let task = of.working("circle").await;
    let ran = of.run().await;
    assert_eq!(ran as i32, STEPS);
    let failed = of.jobs("?failed=true").await;
    let why = failed[0]["error"].as_str().expect("why");
    assert!(why.contains("started one another"), "{why}");
    assert_eq!(of.runs(task).await, i64::from(STEPS) / 2);
    let said = "SELECT COUNT(*) FROM audit_logs WHERE event = 'app.job.fail' AND target_id = $1";
    let said = query_scalar::<i64>(said).bind(task);
    assert_eq!(said.fetch_one(of.w.state.pool()).await.expect("said"), 1);

    let task = of.working("hourly").await;
    for n in 1..=i64::from(STEPS) + 2 {
        assert_eq!((of.run().await, of.runs(task).await), (1, n));
        of.now("work", task).await;
    }
}

/// A job that failed long ago is forgotten, but not when somebody starts it
/// again at that moment.
#[tokio::test]
#[ignore]
async fn an_old_failure_that_runs_again_is_not_forgotten() {
    let of = Office::open().await;
    let task = of.working("").await;
    let db = of.w.state.pool();
    let old = Utc::now() - Duration::from_secs(31 * 24 * 3600);
    let failed = "UPDATE jobs SET failed_at = $1, due_at = $1 WHERE name = 'work'";
    query(failed).bind(old).execute(db).await.expect("failed");
    let more = (db.with_max_connections(1, &DbPoolConfig::default()).await).expect("a pool");
    let mut again = more.begin().await.expect("begun");
    let found = app().run_again(&mut again, "work", task).await;
    assert!(found.expect("started").is_some());
    let commit = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        again.commit().await.expect("committed");
    };
    let (forgotten, ()) = tokio::join!(app().forget(db), commit);
    forgotten.expect("forgotten");
    assert_eq!((of.run().await, of.runs(task).await), (1, 1));
}

/// A time in milliseconds is refused, and not taken for one long ago or never.
#[tokio::test]
#[ignore]
async fn a_time_is_in_seconds() {
    let of = Office::open().await;
    let task = of.add("").await;
    for at in [Utc::now().timestamp_millis(), i64::MAX] {
        let (status, _) = of.plan(task, "work", "itself", Some(at)).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    }
    assert_eq!((of.run().await, of.runs(task).await), (0, 0));

    // As any refusal, it ends the whole, also where the code goes on.
    let task = of.working("careless").await;
    assert_eq!((of.run().await, of.runs(task).await), (1, 0));
}

/// Of two starts of one job the last counts, and the history tells of no other.
#[tokio::test]
#[ignore]
async fn a_start_that_is_moved_has_not_failed() {
    let of = Office::open().await;
    let task = of.working("patient").await;
    of.set("step = 10", "work", task).await;
    assert_eq!(of.run().await, 1);
    let all = of.jobs("?job=close").await;
    assert_eq!((all.len(), &all[0]["state"]), (1, &json!("waiting")));
    let said = "SELECT COUNT(*) FROM audit_logs WHERE event = 'app.job.fail' AND target_id = $1";
    let said = query_scalar::<i64>(said).bind(task);
    assert_eq!(said.fetch_one(of.w.state.pool()).await.expect("said"), 0);
}

/// However many look for jobs, each job runs once.
#[tokio::test]
#[ignore]
async fn many_share_the_jobs() {
    let of = Office::open().await;
    let one = json!({ "op": "create", "model": "Task", "values": of.task("") });
    let all = json!({ "tenant_id": of.id, "writes": vec![one; 100] });
    let (status, says) = of.post(&of.ada, "/app/write", all).await;
    assert_eq!(status, StatusCode::OK, "{says}");
    query("UPDATE jobs SET due_at = created_at WHERE name = 'expire'")
        .execute(of.w.state.pool())
        .await
        .expect("due");
    let (a, b, c) = tokio::join!(of.run(), of.run(), of.run());
    assert_eq!(a + b + c, 100);
    let once = "SELECT COUNT(*) FROM task WHERE runs = 1";
    assert_eq!(of.count(once).await, 100);
}

/// The clock starts a job once in each active tenant, however many watch it and
/// however long nobody did. It goes on until nothing is left to do, and does
/// each thing once.
#[tokio::test]
#[ignore]
async fn the_clock_starts_a_job_in_each_tenant() {
    let of = Office::open().await;
    let (idle, frozen) = (of.w.tenant("Idle").await, of.w.tenant("Frozen").await);
    query("UPDATE tenants SET status = 'frozen' WHERE id = $1")
        .bind(frozen)
        .execute(of.w.state.pool())
        .await
        .expect("frozen");
    let writes: Vec<_> = (0..100)
        .map(|_| json!({ "op": "create", "model": "Task", "values": of.task("") }))
        .collect();
    for _ in 0..5 {
        let all = json!({ "tenant_id": of.id, "writes": writes });
        let (status, says) = of.post(&of.ada, "/app/write", all).await;
        assert_eq!(status, StatusCode::OK, "{says}");
    }
    assert_eq!(of.run().await, 0);
    let clock = "SELECT due_at FROM jobs WHERE name = 'sweep' AND target_id = $1";
    let clock = || async {
        let due = query_scalar::<chrono::DateTime<chrono::Utc>>(clock).bind(Uuid::nil());
        due.fetch_one(of.w.state.pool()).await.expect("the clock")
    };
    let next = clock().await;
    // Three days ago, at its time: Atom was not there since.
    let missed = next - chrono::Duration::days(3);
    query("UPDATE jobs SET due_at = $1 WHERE target_id = $2")
        .bind(missed)
        .bind(Uuid::nil())
        .execute(of.w.state.pool())
        .await
        .expect("missed");
    // Atom starts again, and keeps what it missed.
    app().set_clocks(of.w.state.pool()).await.expect("clocks");
    let (a, b) = tokio::join!(app().tick(of.w.state.pool()), app().tick(of.w.state.pool()));
    assert_eq!(i32::from(a.expect("a")) + i32::from(b.expect("b")), 1);
    assert_eq!(clock().await, next);
    let started = of.jobs("?job=sweep").await;
    let mut tenants: Vec<_> = started.iter().map(|j| j["tenant_id"].clone()).collect();
    tenants.sort_by_key(Value::to_string);
    let mut active = [json!(of.id), json!(idle)];
    active.sort_by_key(Value::to_string);
    assert_eq!(tenants, active);

    // Thirteen times forty, which is more than the steps of a circle.
    assert_eq!(of.run().await, 1 + 13);
    let once = "SELECT COUNT(*) FROM task WHERE runs = 1";
    assert_eq!(of.count(once).await, 500);
    assert!(of.jobs("?job=sweep").await.is_empty());
}

/// Who took a job and did not come back loses it. What two do at once lasts
/// once: the late one finds that the job is not its own any more.
#[tokio::test]
#[ignore]
async fn a_late_result_is_undone() {
    let of = Office::open().await;
    // Atom stops after it took the job.
    let task = of.working("").await;
    let taken = app()
        .take(of.w.state.pool(), Does::Operation, 1)
        .await
        .expect("taken");
    assert_eq!(taken.len(), 1);
    assert_eq!(of.jobs("?job=work").await[0]["state"], "running");
    assert_eq!(of.run().await, 0);
    of.now("work", task).await;
    assert_eq!((of.run().await, of.runs(task).await), (1, 1));

    // SQLite has one writer: there nobody takes a job while another runs.
    if atom::db::testing::is_sqlite() {
        return;
    }
    let task = of.working("held").await;
    let of = Arc::new(of);
    let slow = tokio::spawn({
        let of = of.clone();
        async move { pass(&of.w.state).await.expect("a pass") }
    });
    while of.jobs("?job=work").await[0]["state"] != "running" {
        tokio::task::yield_now().await;
    }
    // Its claim ends while it runs, and another takes the job and ends it.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    of.now("work", task).await;
    let second = tokio::spawn({
        let of = of.clone();
        async move { pass(&of.w.state).await.expect("a pass") }
    });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    GATE.add_permits(4);
    assert_eq!(
        (slow.await.expect("slow"), second.await.expect("second")),
        (1, 1)
    );
    of.run().await;
    assert_eq!(of.runs(task).await, 1);
    assert!(of.jobs("?job=work").await.is_empty());
}

/// A script starts jobs as a function of Rust does, and one on a record it had
/// nothing to do with fails it.
#[tokio::test]
#[ignore]
async fn a_script_starts_jobs() {
    let of = Office::open().await;
    let (task, other) = (of.add("").await, of.add("").await);
    let later = |on: Uuid, soon: bool| {
        let body = json!({
            "operation": "Task.postpone", "tenant_id": of.id, "id": task,
            "input": { "on": on, "soon": soon },
        });
        of.post(&of.ada, "/app/execute", body)
    };
    let (status, _) = later(other, true).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    for (soon, ran) in [(false, 0), (true, 1)] {
        let (status, says) = later(task, soon).await;
        assert_eq!(status, StatusCode::OK, "{says}");
        assert_eq!((of.run().await, of.runs(task).await), (ran, ran as i64));
    }
}

/// Names the database to a process that this test starts: it is the worker.
const WORKER: &str = "ATOM_TEST_WORKER_ON";

/// A process with Atom's worker, which ends when no work is left.
struct Worker {
    process: Child,
    says: BufReader<std::process::ChildStdout>,
}

impl Worker {
    fn start(url: &str) -> Self {
        let test = "m87_jobs::a_process_that_is_killed_does_each_job_once";
        let mut process = Command::new(std::env::current_exe().expect("this program"))
            .args([test, "--exact", "--include-ignored", "--nocapture"])
            .env(WORKER, url)
            .stdout(Stdio::piped())
            .spawn()
            .expect("another process");
        let says = BufReader::new(process.stdout.take().expect("what it says"));
        Self { process, says }
    }

    /// Kill it, with no time to clean up, in the middle of its `n`th run.
    fn kill_at(mut self, n: usize) {
        let runs = ((&mut self.says).lines().map_while(Result::ok))
            .filter(|line| line.contains(WORKED))
            .take(n);
        assert_eq!(runs.count(), n, "it ended too soon");
        self.process.kill().expect("killed");
        let ended = self.process.wait().expect("its end");
        assert_eq!(ended.code(), None, "by the signal: {ended}");
    }

    fn end(mut self) {
        let _ = std::io::copy(&mut self.says, &mut std::io::sink());
        let ended = self.process.wait().expect("its end");
        assert!(ended.success(), "{ended}");
    }
}

/// The process that runs the jobs is killed again and again between what a job
/// writes and its end. In the end each one counts once: none is lost, and none
/// is done twice. At each kill the database has whole jobs alone.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn a_process_that_is_killed_does_each_job_once() {
    const JOBS: i64 = 60;
    const LEFT: &str = "SELECT COUNT(*) FROM jobs WHERE name = 'work'";
    load();
    let open = async |url: &str| {
        let db = Database::connect(url, &testing::pool_config()).await;
        let db = db.expect("the database");
        atom_app::migrate(&db).await.expect("migrated");
        db
    };
    let count = async |db: &Database, sql: &str| {
        let count = query_scalar::<i64>(sql).fetch_one(db).await;
        count.expect("a count")
    };
    if let Ok(url) = std::env::var(WORKER) {
        let w = atom_on(open(&url).await).await;
        let stop = tokio_util::sync::CancellationToken::new();
        let worker = atom_api::jobs::spawn_with_shutdown(w.state.clone(), stop.clone());
        while count(w.state.pool(), LEFT).await > 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        stop.cancel();
        return worker.expect("a worker").await.expect("its end");
    }
    // One process alone has a file of SQLite, and this one has the others'.
    let url = match testing::is_sqlite() {
        true => format!("{}-killed", testing::database_url()),
        false => testing::database_url(),
    };
    if let Some(file) = url.strip_prefix("sqlite://") {
        for of in ["", "-wal", "-shm", ".atom-lock"] {
            let _ = std::fs::remove_file(format!("{file}{of}"));
        }
    }
    let of = Office::on(open(&url).await).await;
    for _ in 0..JOBS {
        of.working("slow").await;
    }
    let office = of.id;
    drop(of);
    let (mut before, mut cut_short) = (0, 0);
    for _ in 0..3 {
        Worker::start(&url).kill_at(12);
        let db = open(&url).await;
        // In one look: what it sent last may still be under way.
        let all = format!("SELECT (SELECT COUNT(*) FROM task WHERE runs = 1) + ({LEFT})");
        assert_eq!(count(&db, &all).await, JOBS);
        let done = count(&db, "SELECT COUNT(*) FROM task WHERE runs = 1").await;
        assert_eq!(
            count(&db, "SELECT COUNT(*) FROM task WHERE runs > 1").await,
            0
        );
        assert!(done > before, "some are done each time");
        before = done;
        // What it had is free once its claim ends.
        let over = "UPDATE jobs SET due_at = created_at WHERE claim_id IS NOT NULL";
        let over = query(over).execute(&db).await.expect("over");
        cut_short += over.rows_affected();
    }
    assert!(cut_short >= 3, "one at least was under way each time");
    Worker::start(&url).end();
    let db = open(&url).await;
    assert_eq!(count(&db, LEFT).await, 0);
    let once = count(&db, "SELECT COUNT(*) FROM task WHERE runs = 1").await;
    assert_eq!(once, JOBS, "each has run once");
    for (table, tells) in [
        ("audit_logs", "COUNT(*)"),
        ("audit_logs", "COUNT(DISTINCT target_id)"),
        ("event_outbox", "COUNT(*)"),
    ] {
        let sql = format!(
            "SELECT {tells} FROM {table} WHERE event = 'app.operation.execute'
             AND tenant_id = $1 AND actor_entity_id = $2"
        );
        let told = query_scalar::<i64>(&sql)
            .bind(office)
            .bind(account("workers"));
        let told = told.fetch_one(&db).await.expect("a count");
        assert_eq!(told, JOBS, "{tells} in {table}");
    }
}
