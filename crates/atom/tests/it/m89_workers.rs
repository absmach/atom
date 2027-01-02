//! Jobs for a server of the app's own: it takes one, does it and says so. Each
//! is done by one at a time, whoever stops half way, and only by who may. On
//! PostgreSQL and SQLite.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use atom::config::DbPoolConfig;
use atom::db::on_tx;
use atom_api::jobs::pass;
use atom_app::jobs::{Asks, ATTEMPTS, STEPS};
use atom_app::operations::{Call, Context, Fault, Input, Operations};
use atom_app::{Group, ListError, Write};
use axum::http::{Method, StatusCode};
use chrono::Utc;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::common::{
    app::World,
    db::{query, query_scalar},
};

const MODELS: &str = r#"
entity Clip in [Tenant] { tenant: Tenant, owner: Human, state: String, cuts: Long };
action "cut", "show" appliesTo { principal: [Human, ServiceAccount], resource: [Clip] };
"#;

const RULES: &str = r#"
permit (principal, action in [Action::"read", Action::"create", Action::"update", Action::"delete", Action::"cut", Action::"show"], resource is Clip)
when { resource.owner == principal };
permit (principal, action in [Action::"read", Action::"create", Action::"update", Action::"cut"], resource is Clip)
when { context.platform_roles.contains("studio") };
permit (principal, action == Action::"read", resource is Clip)
when { context.platform_roles.contains("library") };
"#;

const SETTINGS: &str = r#"
runtime = "atom"
[operations."Clip.cut"]
result = "Clip"
handler = "native:cut"
[operations."Clip.show"]
input = { job = "String", at = "Long" }
result = "Clip"
handler = "native:show"

[jobs.encode]
after = "Clip.create"
on = "Clip"
role = "studio"
[jobs.thumbnail]
after = "Clip.cut"
on = "Clip"
role = "studio"
[jobs.index]
on = "Clip"
role = "library"
[jobs.archive]
every = "1d"
on = "Tenant"
role = "library"
"#;

/// Counts a cut, whoever makes it.
async fn cut(ctx: Context, _: Input) -> Result<Uuid, Fault> {
    let id = ctx.target();
    let change = json!({ "cuts": { "add": 1 } });
    ctx.update("Clip", id, change, None).await?;
    Ok(id)
}

/// Starts a job on the clip at a time of its own.
async fn show(ctx: Context, input: Input) -> Result<Uuid, Fault> {
    let job = input["job"].as_str().unwrap_or_default();
    let at = input["at"].as_i64().unwrap_or_default();
    ctx.schedule(job, ctx.target(), at).await?;
    Ok(ctx.target())
}

/// A tenant with Ada in it, and two servers that cut films.
struct Film {
    w: World,
    id: Uuid,
    ada_id: Uuid,
    ada: String,
    one_id: Uuid,
    one: String,
    two: String,
}

impl Film {
    async fn open() -> Self {
        let db = crate::common::pool_for("Clip", MODELS, RULES, SETTINGS, &[]).await;
        for table in ["jobs", "clip", "tenants"] {
            let all = format!("DELETE FROM {table}");
            query(&all).execute(&db).await.expect("none left");
        }
        // One connection is enough, also while servers wait.
        let of = DbPoolConfig::default();
        let few = db.with_max_connections(1, &of).await;
        let mut w = World::start(few.expect("a pool of one")).await;
        let app = atom_app::atom_project().expect("app");
        let code = Operations::new()
            .operation("cut", cut)
            .operation("show", show);
        w.state = w.state.with_operations(code);
        let keys = &w.state.config.signing_keys;
        (atom::bootstrap::prepare_jobs(w.state.pool(), keys, app).await).expect("prepared");
        let id = w.tenant("Film").await;
        let (ada_id, ada) = w.person("ada").await;
        w.join(id, ada_id, "member").await;
        let (one_id, one) = w.person("one").await;
        let (two_id, two) = w.person("two").await;
        let of = Self {
            w,
            id,
            ada_id,
            ada,
            one_id,
            one,
            two,
        };
        for who in [one_id, two_id] {
            of.holds(who, "studio").await;
        }
        of
    }

    async fn holds(&self, who: Uuid, role: &str) {
        let sql = "INSERT INTO platform_roles (principal_id, role) VALUES ($1, $2)";
        let held = query(sql).bind(who).bind(role);
        held.execute(self.w.state.pool()).await.expect("a role");
    }

    async fn post(&self, token: &str, path: &str, body: Value) -> (StatusCode, Value) {
        self.w.send(Method::POST, path, token, Some(body)).await
    }

    fn new_clip(&self) -> Value {
        let values = json!({ "owner": self.ada_id, "state": "new", "cuts": 0 });
        json!({ "model": "Clip", "tenant_id": self.id, "values": values })
    }

    async fn clip(&self) -> Uuid {
        let (status, made) = self.post(&self.ada, "/app/create", self.new_clip()).await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        made["id"].as_str().expect("id").parse().expect("uuid")
    }

    /// Ada has `job` start on a clip at `at`.
    async fn show(&self, clip: Uuid, job: &str, at: i64) {
        let show = json!({
            "operation": "Clip.show", "tenant_id": self.id, "id": clip,
            "input": { "job": job, "at": at },
        });
        let (status, said) = self.post(&self.ada, "/app/execute", show).await;
        assert_eq!(status, StatusCode::OK, "{said}");
    }

    /// A job of these names, if there is one now.
    async fn take(&self, token: &str, jobs: &[&str]) -> Value {
        let body = json!({ "jobs": jobs });
        let (status, mut said) = self.post(token, "/app/jobs/take", body).await;
        assert_eq!(status, StatusCode::OK, "{said}");
        said["job"].take()
    }

    /// `keep`, `done` or `fail`, with what else `more` says.
    async fn say(&self, token: &str, what: &str, job: &Value, more: Value) -> (StatusCode, Value) {
        let mut body = json!({ "claim": job["claim"] });
        let all = body.as_object_mut().expect("a table");
        all.extend(more.as_object().cloned().unwrap_or_default());
        self.post(token, &format!("/app/jobs/{what}"), body).await
    }

    async fn done(&self, token: &str, job: &Value) -> StatusCode {
        self.say(token, "done", job, json!({})).await.0
    }

    /// Change the state of a clip for `job`.
    async fn write(&self, token: &str, job: &Value, state: &str) -> (StatusCode, Value) {
        let body = json!({
            "model": "Clip", "tenant_id": job["tenant_id"], "id": job["id"],
            "values": { "state": state },
        });
        let claim = job["claim"].as_str().expect("a claim");
        let sent = (self.w).send_for(claim, Method::POST, "/app/update", token, Some(body));
        sent.await
    }

    /// Have the claim or the pause of `job` be over.
    async fn now(&self, job: &Value) {
        let sql = "UPDATE jobs SET due_at = created_at WHERE name = $1 AND target_id = $2";
        let id: Uuid = job["id"].as_str().expect("id").parse().expect("uuid");
        let set = query(sql).bind(job["job"].as_str().expect("name")).bind(id);
        let set = set.execute(self.w.state.pool()).await.expect("set");
        assert_eq!(set.rows_affected(), 1);
    }

    /// The jobs there are, as one who keeps Atom reads them.
    async fn jobs(&self) -> Vec<Value> {
        let (id, token) = self.w.person("keeper").await;
        self.holds(id, "atom-admin").await;
        let sent = self.w.send(Method::GET, "/app/jobs", &token, None);
        let (status, all) = sent.await;
        assert_eq!(status, StatusCode::OK, "{all}");
        let items = all["items"].as_array().expect("items").clone();
        items.into_iter().filter(|j| !j["id"].is_null()).collect()
    }

    async fn history(&self, event: &str, on: Uuid) -> (Uuid, Value) {
        let sql = "SELECT actor_entity_id FROM audit_logs WHERE event = $1 AND target_id = $2";
        let who = query_scalar::<Uuid>(sql).bind(event).bind(on);
        let sql = "SELECT details FROM audit_logs WHERE event = $1 AND target_id = $2";
        let details = query_scalar::<Value>(sql).bind(event).bind(on);
        let pool = self.w.state.pool();
        (
            who.fetch_one(pool).await.expect(event),
            details.fetch_one(pool).await.expect(event),
        )
    }
}

/// It is there with the write that starts it, one server has it, and it is
/// gone when that one says so. Atom itself does not run it. The history says
/// who did it, and for whom.
#[tokio::test]
#[ignore]
async fn a_server_does_a_job() {
    let of = Film::open().await;
    assert!(of.take(&of.one, &["encode"]).await.is_null());
    let clip = of.clip().await;
    assert_eq!(pass(&of.w.state).await.expect("a pass"), 0);
    let waits = &of.jobs().await[0];
    assert_eq!(
        (&waits["declared"], &waits["operation"], &waits["state"]),
        (&json!(true), &Value::Null, &json!("waiting"))
    );

    let job = of.take(&of.one, &["thumbnail", "encode"]).await;
    let is = json!([
        job["job"],
        job["id"],
        job["tenant_id"],
        job["attempt"],
        job["started_by"]
    ]);
    assert_eq!(is, json!(["encode", clip, of.id, 1, of.ada_id]));
    assert!(of.take(&of.two, &["encode"]).await.is_null());
    assert_eq!(of.jobs().await[0]["state"], "running");

    let (status, kept) = of.say(&of.one, "keep", &job, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{kept}");
    let time = |at: &Value| -> chrono::DateTime<chrono::Utc> {
        at.as_str().expect("a time").parse().expect("a time")
    };
    assert!(time(&kept["expires_at"]) > time(&job["expires_at"]));

    let (status, said) = of.write(&of.one, &job, "encoded").await;
    assert_eq!(status, StatusCode::OK, "{said}");
    assert_eq!(of.done(&of.one, &job).await, StatusCode::NO_CONTENT);
    assert!(of.jobs().await.is_empty());
    let (who, wrote) = of.history("app.record.update", clip).await;
    let (_, done) = of.history("app.job.done", clip).await;
    for says in [wrote, done] {
        let is = json!([who, says["job"], says["started_by"]]);
        assert_eq!(is, json!([of.one_id, "encode", of.ada_id]));
    }

    // What a clip keeps of its own time starts one later.
    let hour = chrono::Utc::now().timestamp() + 3600;
    of.show(clip, "index", hour).await;
    of.holds(of.one_id, "library").await;
    assert!(of.take(&of.one, &["index"]).await.is_null());
    of.now(&json!({ "job": "index", "id": clip })).await;
    assert_eq!(of.take(&of.one, &["index"]).await["id"], json!(clip));
}

/// A server that stops loses the job when its claim ends. The next gets it
/// with the same `run`, and nothing that the first one still sends counts.
#[tokio::test]
#[ignore]
async fn a_job_goes_on_to_another_server() {
    let of = Film::open().await;
    let clip = of.clip().await;
    let first = of.take(&of.one, &["encode"]).await;
    // A claim is of no use to who it was not given to.
    assert_eq!(of.done(&of.two, &first).await, StatusCode::CONFLICT);
    of.now(&first).await;
    // It has ended, also while nobody else has the job.
    let late = async || {
        let fail = json!({ "error": "no" });
        for (what, more) in [("keep", json!({})), ("done", json!({})), ("fail", fail)] {
            let (status, said) = of.say(&of.one, what, &first, more).await;
            assert_eq!(status, StatusCode::CONFLICT, "{what}: {said}");
        }
        let (status, _) = of.write(&of.one, &first, "late").await;
        assert_eq!(status, StatusCode::CONFLICT);
    };
    late().await;
    let second = of.take(&of.two, &["encode"]).await;
    assert_eq!(
        (&second["run"], &second["attempt"]),
        (&first["run"], &json!(2))
    );
    late().await;
    assert_eq!(of.write(&of.two, &second, "done").await.0, StatusCode::OK);

    // Started again meanwhile, it is another run, and for whoever is next.
    of.show(clip, "encode", 0).await;
    assert_eq!(of.done(&of.two, &second).await, StatusCode::CONFLICT);
    let mut third = of.take(&of.one, &["encode"]).await;
    let mut runs = HashSet::from([first["run"].to_string(), third["run"].to_string()]);
    for _ in 0..30 {
        of.show(clip, "encode", 0).await;
        third = of.take(&of.one, &["encode"]).await;
        runs.insert(third["run"].to_string());
    }
    assert_eq!(runs.len(), 32, "however soon it is started again");

    // It ends with its record.
    of.now(&third).await;
    let gone = json!({ "model": "Clip", "tenant_id": of.id, "id": clip });
    assert_eq!(
        of.post(&of.ada, "/app/delete", gone).await.0,
        StatusCode::NO_CONTENT
    );
    assert!(of.take(&of.one, &["encode", "thumbnail"]).await.is_null());
    assert!(of.jobs().await.is_empty());
}

/// The next server may sign in as another. What the first one wrote under a key
/// of its own for the job counts once all the same, and it is told the answer.
#[tokio::test]
#[ignore]
async fn what_two_servers_write_for_a_job_counts_once() {
    let of = Film::open().await;
    let clip = of.clip().await;
    let wrote = async |token: &str, job: &Value, key: &Value| {
        let claim = job["claim"].as_str().expect("a claim");
        let on = json!({ "tenant_id": of.id, "id": clip, "retry_key": key });
        let with = |more: Value| {
            let mut body = on.clone();
            let all = body.as_object_mut().expect("a table");
            all.extend(more.as_object().cloned().unwrap_or_default());
            Some(body)
        };
        let cut = with(json!({ "operation": "Clip.cut" }));
        let cut = (of.w).send_for(claim, Method::POST, "/app/execute", token, cut);
        let add = json!({ "model": "Clip", "values": { "cuts": { "add": 10 } }, "retry_key": format!("{key} too") });
        let add = (of.w).send_for(claim, Method::POST, "/app/update", token, with(add));
        let (cut, add) = (cut.await, add.await);
        assert_eq!(
            (cut.0, add.0),
            (StatusCode::OK, StatusCode::OK),
            "{} {}",
            cut.1,
            add.1
        );
        (cut.1, add.1)
    };
    let cuts = async || {
        let sql = "SELECT cuts FROM clip WHERE id = $1";
        let cuts = query_scalar::<i64>(sql)
            .bind(clip)
            .fetch_one(of.w.state.pool());
        cuts.await.expect("cuts")
    };
    let first = of.take(&of.one, &["encode"]).await;
    let told = wrote(&of.one, &first, &first["run"]).await;
    // Its attempts take longer than a day, and who keeps Atom may have it run
    // again weeks later.
    let db = of.w.state.pool();
    let old = Utc::now() - Duration::from_secs(2 * 24 * 3600);
    let aged = query("UPDATE write_keys SET created_at = $1").bind(old);
    aged.execute(db).await.expect("old keys");
    (atom::audit::forget_write_keys(db).await).expect("those of nobody are forgotten");
    of.now(&first).await;
    let second = of.take(&of.two, &["encode"]).await;
    assert_eq!(second["run"], first["run"]);
    assert_eq!(wrote(&of.two, &second, &second["run"]).await, told);
    assert_eq!(cuts().await, 11);

    // Started again, it is to be done again.
    of.show(clip, "encode", 0).await;
    let third = of.take(&of.one, &["encode"]).await;
    wrote(&of.one, &third, &third["run"]).await;
    assert_eq!(cuts().await, 22);
}

/// Who has the job of a record that is deleted does nothing more for it. Only
/// what ends the job is heard: to delete the record may have been the job.
#[tokio::test]
#[ignore]
async fn a_claim_ends_with_its_record() {
    let of = Film::open().await;
    for says in ["keep", "a write", "done", "fail"] {
        let clip = of.clip().await;
        let job = of.take(&of.one, &["encode"]).await;
        let gone = json!({ "model": "Clip", "tenant_id": of.id, "id": clip });
        let gone = of.post(&of.ada, "/app/delete", gone).await.0;
        assert_eq!(gone, StatusCode::NO_CONTENT);
        let (status, said) = match says {
            "a write" => {
                let claim = job["claim"].as_str().expect("a claim");
                let new = Some(of.new_clip());
                let sent = (of.w).send_for(claim, Method::POST, "/app/create", &of.one, new);
                sent.await
            }
            "fail" => {
                of.say(&of.one, says, &job, json!({ "error": "no clip" }))
                    .await
            }
            _ => of.say(&of.one, says, &job, json!({})).await,
        };
        let expected = match says {
            "done" | "fail" => StatusCode::NO_CONTENT,
            _ => StatusCode::CONFLICT,
        };
        assert_eq!(status, expected, "{says}: {said}");
        let left = of.jobs().await;
        assert!(left.is_empty(), "{says}: {left:?}");
    }
}

/// A job whose declaration or tenant is gone waits until that is back, also
/// when the server that has it goes on.
#[tokio::test]
#[ignore]
async fn a_job_outlives_its_declaration_and_waits_for_its_tenant() {
    let of = Film::open().await;
    let db = of.w.state.pool();
    of.holds(of.one_id, "library").await;
    of.clip().await;
    let mut job = of.take(&of.one, &["encode"]).await;
    let former = "UPDATE jobs SET name = 'former' WHERE name = 'encode'";
    query(former).execute(db).await.expect("renamed");
    let claim = job["claim"].as_str().expect("a claim");
    job["claim"] = json!(claim.replace("encode/", "former/"));
    for status in [
        of.write(&of.one, &job, "late").await.0,
        of.say(&of.one, "keep", &job, json!({})).await.0,
        of.done(&of.one, &job).await,
    ] {
        assert_eq!(status, StatusCode::CONFLICT);
    }
    let left = of.jobs().await;
    assert!(left.iter().any(|job| job["job"] == "former"), "{left:?}");

    let due = "INSERT INTO jobs (name, target_id, tenant_id, due_at)
               SELECT 'archive', id, id, created_at FROM tenants WHERE id = $1";
    query(due).bind(of.id).execute(db).await.expect("due");
    let job = of.take(&of.one, &["archive"]).await;
    let deleted = "UPDATE tenants SET deleted_at = created_at WHERE id = $1";
    query(deleted).bind(of.id).execute(db).await.expect("gone");
    let (status, _) = of.write(&of.one, &job, "late").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let left = of.jobs().await;
    assert!(left.iter().any(|job| job["job"] == "archive"), "{left:?}");
}

/// Who says that a job failed, while another starts it anew, hears that it is
/// not theirs any more. The new one is not touched.
#[tokio::test]
#[ignore]
async fn a_late_failure_is_refused() {
    let of = Film::open().await;
    of.clip().await;
    let job = of.take(&of.one, &["encode"]).await;
    let few = DbPoolConfig::default();
    let more = of.w.state.pool().with_max_connections(1, &few).await;
    let mut anew = more.expect("a pool").begin().await.expect("begun");
    on_tx!(&mut anew, |conn| sqlx::query(
        "UPDATE jobs SET claim_id = NULL, attempts = 0, due_at = created_at WHERE name = 'encode'"
    )
    .execute(conn)
    .await
    .map(drop))
    .expect("started again");
    let commit = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        anew.commit().await.expect("committed");
    };
    let late = of.say(&of.one, "fail", &job, json!({ "error": "late" }));
    let ((status, said), ()) = tokio::join!(late, commit);
    assert_eq!(status, StatusCode::CONFLICT, "{said}");
    let job = of.take(&of.one, &["encode"]).await;
    assert_eq!(job["attempt"], 1);
}

/// A server may lose its job while a write is under way. The write looks last
/// whose job it is, and then nothing of it lasts.
#[tokio::test]
#[ignore]
async fn a_write_of_who_lost_the_job_does_not_last() {
    let of = Film::open().await;
    let clip = of.clip().await;
    let app = atom_app::atom_project().expect("app");
    let db = of.w.state.pool();
    let jobs = [app.job("encode").expect("the job")];
    let take = async || {
        let asks = Asks {
            who: of.one_id,
            jobs: &jobs,
            tenant: None,
        };
        let taken = app.take_for(db, &asks).await.expect("a look");
        taken.expect("the job").1
    };
    let lost = take().await;
    of.now(&json!({ "job": "encode", "id": clip })).await;
    let held = take().await;

    let writes: Vec<Write> = serde_json::from_value(json!([
        { "op": "update", "model": "Clip", "id": clip, "values": { "state": "written" } },
    ]))
    .expect("a write");
    let input = serde_json::Map::new();
    for (job, lasts) in [(&lost, false), (&held, true)] {
        let group = Group {
            tenant: Some(of.id),
            retry_key: None,
            job: Some(job),
            writes: &writes,
        };
        let wrote = app.write(db, of.one_id, group).await;
        let call = Call {
            operation: "Clip.cut",
            tenant: Some(of.id),
            target: clip,
            input: &input,
            retry_key: None,
            job: Some(job),
            ends: false,
            function: None,
        };
        match wrote {
            Ok(Ok(done)) if lasts => done.tx.expect("made").commit().await.expect("made"),
            Err(ListError::Lost) if !lasts => {}
            other => panic!("{lasts}: {:?}", other.map(|made| made.map(|w| w.ids))),
        }
        let cut = app.execute(db, &of.w.state.operations, of.one_id, &call);
        match cut.await {
            Ok(done) if lasts => done.tx.expect("made").commit().await.expect("made"),
            Err(e) if !lasts => assert_eq!(e.status(), 409, "{e}"),
            other => panic!("{lasts}: {:?}", other.map(|done| done.result)),
        }
    }
}

/// What goes wrong is tried again after a pause, and given up in the end, when
/// the server says so, or when none ever comes back.
#[tokio::test]
#[ignore]
async fn a_job_that_fails_is_kept() {
    let of = Film::open().await;
    of.clip().await;
    let job = of.take(&of.one, &["encode"]).await;
    let why = json!({ "error": "the disk is full" });
    let (status, _) = of.say(&of.one, "fail", &job, why).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let kept = &of.jobs().await[0];
    assert_eq!(
        (&kept["state"], &kept["error"]),
        (&json!("waiting"), &json!("the disk is full"))
    );
    assert!(of.take(&of.one, &["encode"]).await.is_null(), "a pause");

    of.now(&job).await;
    let job = of.take(&of.one, &["encode"]).await;
    // That it failed and the event of it are kept together, or neither is.
    let clip: Uuid = job["id"].as_str().expect("id").parse().expect("uuid");
    let why = json!({ "error": "this is no film", "again": false });
    of.w.refuse_events(of.id).await;
    let (status, _) = of.say(&of.one, "fail", &job, why.clone()).await;
    assert!(!status.is_success(), "{status}");
    assert_eq!(of.jobs().await[0]["state"], "running");
    of.w.accept_events(of.id).await;
    let (status, _) = of.say(&of.one, "fail", &job, why).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(of.jobs().await[0]["state"], "failed");
    let (who, _) = of.history("app.job.fail", clip).await;
    assert_eq!(who, of.one_id);

    of.clip().await;
    for attempt in 1..=ATTEMPTS {
        let job = of.take(&of.one, &["encode"]).await;
        assert_eq!(job["attempt"], attempt);
        of.now(&job).await;
    }
    assert!(of.take(&of.one, &["encode"]).await.is_null());
    let failed = of.jobs().await;
    let said = |job: &&Value| {
        job["error"]
            .as_str()
            .unwrap_or_default()
            .contains("no server")
    };
    assert_eq!(failed.iter().filter(said).count(), 1, "{failed:?}");
}

/// The role and the token both have to allow it, each time. Who may not learns
/// nothing, not even whether there is such a job.
#[tokio::test]
#[ignore]
async fn only_who_may_takes_a_job() {
    let of = Film::open().await;
    let clip = of.clip().await;
    let take = async |token: &str, body: Value| of.post(token, "/app/jobs/take", body).await;
    for jobs in [json!(["encode"]), json!(["nothing"])] {
        let (status, said) = take(&of.ada, json!({ "jobs": jobs })).await;
        assert_eq!(
            (status, &said["code"]),
            (StatusCode::FORBIDDEN, &json!("FORBIDDEN"))
        );
    }
    // Another role is not enough, nor is it for one of two.
    for jobs in [json!(["index"]), json!(["encode", "index"])] {
        let (status, _) = take(&of.one, json!({ "jobs": jobs })).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{jobs}");
    }

    let scope = |action: &str, tenant: Option<Uuid>| json!([{ "model": "Clip", "action": action, "tenant_id": tenant }]);
    let writes = of.w.token(&of.one, scope("update", None)).await;
    let (status, _) = take(&writes, json!({ "jobs": ["encode"] })).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let other = of.w.tenant("Other").await;
    let reads = of.w.token(&of.one, scope("read", Some(other))).await;
    let (status, _) = take(&reads, json!({ "jobs": ["encode"] })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a token of one tenant");
    let there = json!({ "jobs": ["encode"], "tenant_id": other });
    assert_eq!(
        take(&reads, there).await,
        (StatusCode::OK, json!({ "job": null }))
    );
    let reads = of.w.token(&of.one, scope("read", None)).await;
    let here = json!({ "jobs": ["encode"], "tenant_id": of.id });
    let (_, said) = take(&reads, here).await;
    let job = &said["job"];
    assert_eq!(job["id"], json!(clip));
    // It reads alone, also for a job.
    assert_eq!(of.write(&reads, job, "x").await.0, StatusCode::FORBIDDEN);

    // Without the role, it has nothing more to say.
    let gone = query("DELETE FROM platform_roles WHERE principal_id = $1").bind(of.one_id);
    gone.execute(of.w.state.pool()).await.expect("no role");
    for what in ["keep", "done"] {
        let (status, _) = of.say(&of.one, what, job, json!({})).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{what}");
    }
    let claim = json!({ "claim": "encode" });
    let (status, _) = of.post(&of.two, "/app/jobs/keep", claim).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

/// Servers wait for work without asking over and over. Each job goes to one of
/// them, at once.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn servers_wait_for_work() {
    let of = Arc::new(Film::open().await);
    let waits = |n: usize, seconds: u64| {
        let of = of.clone();
        tokio::spawn(async move {
            let token = [&of.one, &of.two][n % 2];
            let body = json!({ "jobs": ["encode"], "wait": seconds });
            let (status, said) = of.post(token, "/app/jobs/take", body).await;
            assert_eq!(status, StatusCode::OK, "{said}");
            (said["job"]["id"].clone(), Instant::now())
        })
    };
    let all: Vec<_> = (0..8).map(|n| waits(n, 15)).collect();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let began = Instant::now();
    let mut made = Vec::new();
    for _ in 0..8 {
        made.push(json!(of.clip().await));
    }
    let mut got = Vec::new();
    for one in all {
        let (id, at) = one.await.expect("taken");
        assert!(at - began < Duration::from_secs(5), "{:?}", at - began);
        got.push(id);
    }
    let by = |id: &Value| id.to_string();
    made.sort_by_key(by);
    got.sort_by_key(by);
    assert_eq!(got, made);

    // Who does not wait is not behind those who do.
    let first = waits(0, 2);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let began = Instant::now();
    assert!(waits(1, 0).await.expect("none").0.is_null());
    assert!(began.elapsed() < Duration::from_secs(1));
    assert!(first.await.expect("none").0.is_null());

    let began = Instant::now();
    assert!(waits(0, 1).await.expect("none").0.is_null());
    assert!(began.elapsed() < Duration::from_secs(4));
    // It says so at once when Atom stops.
    let last = waits(0, 15);
    tokio::time::sleep(Duration::from_millis(200)).await;
    of.w.state.jobs.send_replace(true);
    assert!(last.await.expect("none").0.is_null());
    assert!(began.elapsed() < Duration::from_secs(8));
}

/// Jobs that start one another through servers end too, where each names the
/// job that it works for. The clock starts one in each tenant.
#[tokio::test]
#[ignore]
async fn a_chain_through_servers_ends() {
    let of = Film::open().await;
    of.clip().await;
    let mut steps = 0;
    loop {
        let job = of.take(&of.one, &["encode", "thumbnail"]).await;
        if job.is_null() {
            break;
        }
        steps += 1;
        assert!(steps <= STEPS, "without end");
        // A new clip is encoded, which cuts it, and a cut makes a new clip.
        let (path, body) = match job["job"].as_str() {
            Some("encode") => (
                "/app/execute",
                json!({ "operation": "Clip.cut", "tenant_id": of.id, "id": job["id"] }),
            ),
            _ => ("/app/create", of.new_clip()),
        };
        let claim = job["claim"].as_str().expect("a claim");
        let sent = (of.w).send_for(claim, Method::POST, path, &of.one, Some(body));
        let (status, said) = sent.await;
        assert!(status.is_success(), "{said}");
        assert_eq!(of.done(&of.one, &job).await, StatusCode::NO_CONTENT);
    }
    assert_eq!(steps, STEPS);
    let failed = of.jobs().await;
    assert!(
        failed.iter().any(|job| job["state"] == "failed"
            && (job["error"].as_str().unwrap_or_default()).contains("started one another")),
        "{failed:?}"
    );

    let (who, library) = of.w.person("library").await;
    of.holds(who, "library").await;
    let due = "UPDATE jobs SET due_at = created_at WHERE name = 'archive'";
    query(due).execute(of.w.state.pool()).await.expect("due");
    assert_eq!(pass(&of.w.state).await.expect("a pass"), 0);
    let job = of.take(&library, &["archive"]).await;
    assert_eq!(job["id"], json!(of.id));
    assert_eq!(of.done(&library, &job).await, StatusCode::NO_CONTENT);
}
