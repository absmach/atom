//! The jobs that wait, on a record each: operations that Atom runs later, and
//! work for a server of the app's own, which takes it from here.
//!
//! A job starts in the transaction of what starts it, so it is there when that
//! is, and gone with it. It ends in the transaction of its operation. Between
//! the two stands a row in `jobs`, one for each job and record: starting it
//! again moves it, and a changed date leaves nothing behind.
//!
//! Who runs a job takes it with a claim that ends by itself. Only the claim
//! that is live can end the job, so what two do at once lasts once.

use std::fmt;
use std::str::FromStr;
use std::time::Duration;

use atom_core::db::{on_pool, on_tx, At, Database, DbTransaction};
use chrono::{DateTime, Utc};
use proton_core::contract::{Reach, Scope};
pub use proton_core::jobs::Job;
use proton_core::schema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{App, ListError, Who};

/// How often a job that goes wrong is tried, over about a day.
pub const ATTEMPTS: i32 = 12;
/// How many jobs may start one another, one after the other.
pub const STEPS: i32 = 10;
/// What starts this much later begins a new row of steps: a record may keep a
/// schedule of its own for ever.
const APART: i64 = 60;
/// How long a function may take that a job runs.
pub const FUNCTION_TIME: Duration = Duration::from_secs(60);
/// How long who takes a job has for it: longer than an operation or a function
/// runs. A server asks for more in time.
const CLAIM: Duration = Duration::from_secs(90);
/// The record of a clock, which is on none.
const CLOCK: Uuid = Uuid::nil();
/// What failed this long ago is forgotten.
const KEPT: Duration = Duration::from_secs(30 * 24 * 3600);
/// The most that is forgotten at once.
const FORGOTTEN: i64 = 1000;
/// The most of an error that is kept.
const SAID: usize = 2000;

/// Tenants that are active: in another, a job waits.
const ACTIVE: &str = "t.status = 'active' AND t.deleted_at IS NULL";

/// The service that runs the jobs and hooks of platform role `role`: an account
/// of Atom's own, which nobody signs in to.
pub fn account(role: &str) -> Uuid {
    named(&format!("atom:service:{role}"))
}

/// The id that `name` has: the same for the same, and no other.
pub fn named(name: &str) -> Uuid {
    let digest = ring::digest::digest(&ring::digest::SHA256, name.as_bytes());
    let mut id = [0; 16];
    id.copy_from_slice(&digest.as_ref()[..16]);
    uuid::Builder::from_random_bytes(id).into_uuid()
}

/// A job that was taken, to run now.
#[derive(Clone, Debug, sqlx::FromRow)]
pub struct Taken {
    pub name: String,
    /// The record it is on.
    #[sqlx(rename = "target_id")]
    pub target: Uuid,
    #[sqlx(rename = "tenant_id")]
    pub tenant: Option<Uuid>,
    /// Who made the write or the call that started it.
    #[sqlx(rename = "actor_id")]
    pub actor: Option<Uuid>,
    pub step: i32,
    pub attempts: i32,
    #[sqlx(rename = "claim_id")]
    claim: Uuid,
    /// The id of this run of the job: the same each time it is tried, and
    /// another once it is started again.
    #[sqlx(rename = "run_id")]
    pub run: Uuid,
    /// When the claim ends.
    pub due_at: DateTime<Utc>,
}

/// What a server shows for a job that it took: which, and that it is still the
/// one. It is one text to the server, `render_report/<record>/<key>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claim {
    pub job: String,
    pub target: Uuid,
    key: Uuid,
}

impl Claim {
    /// What the table has of it, for the server `who`: nobody else can use the
    /// claim, and nobody reads it there.
    fn kept(&self, who: Uuid) -> Uuid {
        named(&format!("atom:claim:{who}:{}", self.key))
    }
}

impl fmt::Display for Claim {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}/{}", self.job, self.target, self.key)
    }
}

impl FromStr for Claim {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut parts = text.split('/');
        let mut id = || parts.next_back()?.parse().ok();
        let (key, target) = (id(), id());
        match (parts.next(), parts.next(), target, key) {
            (Some(job), None, Some(target), Some(key)) => Ok(Self {
                job: job.into(),
                target,
                key,
            }),
            _ => Err("this is no claim of a job"),
        }
    }
}

/// Who does a job.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Does {
    /// Atom, running an operation.
    Operation,
    /// Atom, running a function.
    Function,
    /// A server of the app's own.
    Server,
}

/// Which jobs a server asks for.
pub struct Asks<'a> {
    pub who: Uuid,
    pub jobs: &'a [&'a Job],
    /// Only in this tenant.
    pub tenant: Option<Uuid>,
}

/// A job to start on record `target`, in so many seconds.
pub(crate) struct Start<'a> {
    pub job: &'a Job,
    pub target: Uuid,
    pub wait: i64,
}

/// A job that nobody tries again by itself. The transaction in which that came
/// about has to say so too.
#[derive(Clone, Debug)]
pub struct Failed {
    pub name: String,
    pub target: Uuid,
    pub tenant: Option<Uuid>,
    /// Who made the write or the call that started it.
    pub actor: Option<Uuid>,
    pub attempts: i32,
    pub why: String,
}

/// What became of the jobs that a write or a run of an operation starts.
#[derive(Debug, Default)]
pub struct Started {
    /// One can run as soon as the transaction is committed.
    pub soon: bool,
    /// Those at the end of a chain that is too long.
    pub failed: Vec<Failed>,
}

/// What became of a job that went wrong.
#[derive(Debug)]
pub enum Outcome {
    Failed(Failed),
    /// It runs again after a pause.
    Again,
    /// It was not that one's any more: nothing changed.
    Lost,
}

/// What starts jobs: a write, or a run of an operation.
pub(crate) struct Cause<'a> {
    pub tenant: Option<Uuid>,
    pub caller: Uuid,
    /// The job that runs the operation.
    pub job: Option<&'a Taken>,
    /// Whether it wrote anything.
    pub wrote: bool,
}

impl Cause<'_> {
    /// Which step `start` is. A job that started itself on its own record after
    /// it wrote something goes on with its work, and takes no step.
    fn step(&self, start: &Start<'_>) -> i32 {
        match self.job {
            Some(by) if start.wait < APART => {
                let itself = by.name == start.job.name && by.target == start.target;
                by.step + i32::from(!(itself && self.wrote))
            }
            Some(_) | None => 1,
        }
    }
}

/// A job as its keepers see it.
#[derive(Clone, Debug, Serialize)]
pub struct Shown {
    pub job: String,
    /// The app declares it.
    pub declared: bool,
    /// What Atom runs. `None` for the work of a server of the app's own.
    pub operation: Option<String>,
    pub tenant_id: Option<Uuid>,
    /// The record it is on; none for the clock of a job that comes again.
    pub id: Option<Uuid>,
    pub state: State,
    /// When it runs, or is tried again.
    pub due_at: DateTime<Utc>,
    pub attempts: i32,
    /// Who made the write or the call that started it.
    pub started_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub failed_at: Option<DateTime<Utc>>,
    /// What went wrong last.
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Waiting,
    Running,
    /// Nobody tries it again by itself.
    Failed,
}

#[derive(sqlx::FromRow)]
struct Row {
    name: String,
    target_id: Uuid,
    tenant_id: Option<Uuid>,
    actor_id: Option<Uuid>,
    due_at: DateTime<Utc>,
    claim_id: Option<Uuid>,
    attempts: i32,
    error: Option<String>,
    failed_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

/// Which jobs to show.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    /// Only this job.
    #[serde(default)]
    pub job: Option<String>,
    /// Only those that failed, or only those that did not.
    #[serde(default)]
    pub failed: Option<bool>,
    /// Without it, 50, and at most 200.
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub offset: Option<i64>,
}

/// The columns of a [`Taken`].
const TAKEN: &str =
    "name, target_id, tenant_id, actor_id, step, attempts, claim_id, run_id, due_at";

fn now() -> At {
    At(Utc::now())
}

fn later(by: Duration) -> At {
    At(Utc::now() + by)
}

/// The pause after attempt `n`: 10 and 30 seconds, and so on to six hours.
fn pause(n: i32) -> Duration {
    let power = u32::try_from(n - 1).unwrap_or(0).min(10);
    Duration::from_secs((10 * 3_u64.pow(power)).min(6 * 3600))
}

impl App {
    /// The jobs the project declares.
    pub fn jobs(&self) -> &[Job] {
        &self.jobs
    }

    pub fn job(&self, name: &str) -> Option<&Job> {
        self.jobs.iter().find(|job| job.name == name)
    }

    /// The names of `jobs`, as a list of SQL. They are letters, digits and `_`:
    /// the project was refused otherwise.
    fn job_names<'a>(jobs: impl Iterator<Item = &'a Job>) -> String {
        let names: Vec<_> = jobs.map(|j| format!("'{}'", j.name)).collect();
        names.join(", ")
    }

    pub fn does(&self, job: &Job) -> Does {
        let Some(run) = &job.run else {
            return Does::Server;
        };
        let out = (self.operations.iter()).any(|of| of.name == *run && of.outside.is_some());
        match out {
            true => Does::Function,
            false => Does::Operation,
        }
    }

    /// Which of the jobs with these `names` may be taken: due, and not in a
    /// tenant that is not active. `$1` is now, `$2` the record of the clocks,
    /// and `$3` the only tenant to look in, if `one` is.
    fn due(names: &str, one: bool) -> String {
        // Said only where there is one: behind an `OR` no index helps. For one
        // tenant, `IS TRUE` keeps PostgreSQL from the index of what has not
        // failed: with statistics from before a backlog, it takes that and
        // passes by the jobs of all others.
        let (waits, tenant) = match one {
            true => ("(j.failed_at IS NULL) IS TRUE", "j.tenant_id = $3"),
            false => ("j.failed_at IS NULL", "$3 IS NULL"),
        };
        // One tenant looked up for each job. With `OR EXISTS`, PostgreSQL
        // reads all tenants each time.
        format!(
            "{waits} AND j.due_at <= $1 AND j.target_id <> $2 AND j.name IN ({names})
             AND {tenant}
             AND COALESCE((SELECT {ACTIVE} FROM tenants t WHERE t.id = j.tenant_id), j.tenant_id IS NULL)"
        )
    }

    /// The jobs that follow what was `made`: `Hold.create` or `Hold.release`,
    /// and its record.
    pub(crate) fn following(&self, made: impl Iterator<Item = (String, Uuid)>) -> Vec<Start<'_>> {
        let mut starts = Vec::new();
        for (what, target) in made {
            for job in &self.jobs {
                if let Some(wait) = job.follows(&what) {
                    starts.push(Start { job, target, wait });
                }
            }
        }
        starts
    }

    /// Start jobs in the transaction of their `cause`. Of two starts of one job
    /// on one record the last counts, and nothing is told of the other.
    pub(crate) async fn start(
        &self,
        tx: &mut DbTransaction<'_>,
        cause: &Cause<'_>,
        starts: Vec<Start<'_>>,
    ) -> Result<Started, sqlx::Error> {
        let mut started = Started::default();
        for (n, start) in starts.iter().enumerate() {
            let same = |of: &Start<'_>| of.job.name == start.job.name && of.target == start.target;
            if starts[n + 1..].iter().any(same) {
                continue;
            }
            let wait = start.wait.max(0);
            let step = cause.step(start);
            let over = cause.job.filter(|_| step > STEPS).map(|by| {
                format!(
                    "{STEPS} jobs started one another without a pause, the last of them `{}`",
                    by.name
                )
            });
            started.soon |= wait == 0 && over.is_none();
            let actor = cause.job.map_or(Some(cause.caller), |by| by.actor);
            let due = later(Duration::from_secs(wait.unsigned_abs()));
            on_tx!(&mut *tx, |conn| sqlx::query(
                "INSERT INTO jobs
                   (name, target_id, tenant_id, actor_id, step, due_at, error, failed_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                 ON CONFLICT (name, target_id) DO UPDATE SET
                   tenant_id = excluded.tenant_id, actor_id = excluded.actor_id,
                   step = excluded.step, due_at = excluded.due_at, error = excluded.error,
                   failed_at = excluded.failed_at, claim_id = NULL, attempts = 0,
                   run_id = excluded.run_id,
                   created_at = excluded.created_at"
            )
            .bind(&start.job.name)
            .bind(start.target)
            .bind(cause.tenant)
            .bind(actor)
            .bind(step)
            .bind(due)
            .bind(&over)
            .bind(over.as_ref().map(|_| now()))
            .execute(conn)
            .await
            .map(drop))?;
            started.failed.extend(over.map(|why| Failed {
                name: start.job.name.clone(),
                target: start.target,
                tenant: cause.tenant,
                actor,
                attempts: 0,
                why,
            }));
        }
        Ok(started)
    }

    /// Have the clocks of the jobs that come again be those the project
    /// declares. One whose time passed while Atom was not there stays due.
    pub async fn set_clocks(&self, db: &Database) -> Result<(), sqlx::Error> {
        let mut tx = db.begin().await?;
        let clocks: Vec<(String, DateTime<Utc>)> = on_tx!(&mut tx, |conn| sqlx::query_as(
            "SELECT name, due_at FROM jobs WHERE target_id = $1"
        )
        .bind(CLOCK)
        .fetch_all(conn)
        .await)?;
        let now = Utc::now().timestamp();
        let next = |name: &str, from: i64| self.job(name).and_then(|job| job.next(from));
        for (name, due) in &clocks {
            if next(name, due.timestamp() - 1) != Some(due.timestamp()) {
                on_tx!(&mut tx, |conn| sqlx::query(
                    "DELETE FROM jobs WHERE name = $1 AND target_id = $2"
                )
                .bind(name)
                .bind(CLOCK)
                .execute(conn)
                .await
                .map(drop))?;
            }
        }
        for job in &self.jobs {
            let at = next(&job.name, now).and_then(|at| DateTime::from_timestamp(at, 0));
            let Some(at) = at else {
                continue;
            };
            on_tx!(&mut tx, |conn| sqlx::query(
                "INSERT INTO jobs (name, target_id, due_at) VALUES ($1, $2, $3)
                 ON CONFLICT DO NOTHING"
            )
            .bind(&job.name)
            .bind(CLOCK)
            .bind(At(at))
            .execute(conn)
            .await
            .map(drop))?;
        }
        tx.commit().await
    }

    /// Take up to `limit` of the jobs that are due and that Atom does so.
    pub async fn take(
        &self,
        db: &Database,
        does: Does,
        limit: usize,
    ) -> Result<Vec<Taken>, sqlx::Error> {
        let jobs: Vec<&Job> = (self.jobs.iter())
            .filter(|j| self.does(j) == does)
            .collect();
        Self::claim(db, &jobs, None, Uuid::new_v4(), limit).await
    }

    /// The job `name`, if servers of the app's own take it.
    pub fn for_servers(&self, name: &str) -> Option<&Job> {
        self.job(name).filter(|job| job.run.is_none())
    }

    /// Whether `who` may take all of these `jobs`, in `tenant` or in any: it
    /// holds the platform role of each, and a scoped token reads their records.
    pub async fn may_take(
        &self,
        db: &Database,
        who: Who,
        tenant: Option<Uuid>,
        jobs: &[&Job],
    ) -> Result<bool, ListError> {
        let mut tx = db.read_snapshot().await?;
        let ctx = crate::context(&mut tx, &self.schema, who, tenant).await?;
        let read = Scope::target("read");
        Ok(jobs.iter().all(|job| {
            ctx.platform_roles.contains(&job.role) && ctx.reach(&job.on, &read) == Reach::All
        }))
    }

    /// Take the job that a server asked for and that is due longest, with what
    /// the server shows for it.
    pub async fn take_for(
        &self,
        db: &Database,
        asks: &Asks<'_>,
    ) -> Result<Option<(Claim, Taken)>, sqlx::Error> {
        let mut claim = Claim {
            job: String::new(),
            target: CLOCK,
            key: Uuid::new_v4(),
        };
        let taken = Self::claim(db, asks.jobs, asks.tenant, claim.kept(asks.who), 1).await?;
        Ok(taken.into_iter().next().map(|job| {
            claim.job.clone_from(&job.name);
            claim.target = job.target;
            (claim, job)
        }))
    }

    /// Take up to `limit` of `jobs` that are due, in `tenant` or in any. Asking
    /// takes no lock where there are none.
    async fn claim(
        db: &Database,
        jobs: &[&Job],
        tenant: Option<Uuid>,
        key: Uuid,
        limit: usize,
    ) -> Result<Vec<Taken>, sqlx::Error> {
        if jobs.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let due = Self::due(&Self::job_names(jobs.iter().copied()), tenant.is_some());
        // In the order of the index, or the database may read the whole table for
        // the first that matches: PostgreSQL does when many jobs failed since it
        // last counted them.
        let any: Option<i32> = on_pool!(db, |pool| sqlx::query_scalar(&format!(
            "SELECT 1 FROM jobs j WHERE {due} ORDER BY j.name, j.due_at LIMIT 1"
        ))
        .bind(now())
        .bind(CLOCK)
        .bind(tenant)
        // Planned each time: PostgreSQL keeps the plan it makes while the
        // table is empty, and that reads all of it.
        .persistent(false)
        .fetch_optional(pool)
        .await)?;
        if any.is_none() {
            return Ok(Vec::new());
        }
        let mut tx = db.begin().await?;
        if let DbTransaction::Postgres(tx) = &mut tx {
            crate::postgres::claims(tx).await?;
        }
        // The first of each name, and of those the first: the index has each
        // name in the order of its time, and not all of them together.
        let first = |lock: &str| {
            let each = jobs.iter().enumerate().map(|(n, job)| {
                format!(
                    "SELECT * FROM (
                       SELECT j.name AS job, j.target_id AS target, j.due_at AS at FROM jobs j
                       WHERE {} ORDER BY j.due_at LIMIT $6 {lock}) of{n}",
                    Self::due(&format!("'{}'", job.name), tenant.is_some())
                )
            });
            each.collect::<Vec<_>>().join(" UNION ALL ")
        };
        let taken = on_tx!(&mut tx, |conn, locking| sqlx::query_as(&format!(
            "WITH due AS (SELECT job, target FROM ({}) every ORDER BY at LIMIT $6)
             UPDATE jobs SET claim_id = $4, due_at = $5, attempts = attempts + 1
             FROM due WHERE name = due.job AND target_id = due.target
             RETURNING {TAKEN}",
            // What another process takes right now is passed over.
            first(locking("FOR UPDATE OF j SKIP LOCKED"))
        ))
        .bind(now())
        .bind(CLOCK)
        .bind(tenant)
        .bind(key)
        .bind(later(CLAIM))
        .bind(i64::try_from(limit).unwrap_or(i64::MAX))
        .fetch_all(conn)
        .await)?;
        tx.commit().await?;
        Ok(taken)
    }

    /// The job that `who` has the live `claim` of.
    pub async fn held(
        &self,
        db: &Database,
        who: Uuid,
        claim: &Claim,
    ) -> Result<Option<Taken>, sqlx::Error> {
        on_pool!(db, |pool| sqlx::query_as(&format!(
            "SELECT {TAKEN} FROM jobs
             WHERE name = $1 AND target_id = $2 AND claim_id = $3 AND due_at > $4"
        ))
        .bind(&claim.job)
        .bind(claim.target)
        .bind(claim.kept(who))
        .bind(now())
        .fetch_optional(pool)
        .await)
    }

    /// Have the live `claim` of `who` last from now on again: until when.
    pub async fn keep(
        &self,
        db: &Database,
        who: Uuid,
        claim: &Claim,
    ) -> Result<Option<DateTime<Utc>>, sqlx::Error> {
        on_pool!(db, |pool| sqlx::query_scalar(
            "UPDATE jobs SET due_at = $5
             WHERE name = $1 AND target_id = $2 AND claim_id = $3 AND due_at > $4
             RETURNING due_at"
        )
        .bind(&claim.job)
        .bind(claim.target)
        .bind(claim.kept(who))
        .bind(now())
        .bind(later(CLAIM))
        .fetch_optional(pool)
        .await)
    }

    /// For each clock that is due, start its job in each active tenant and set
    /// it to its next time. However many times passed, the job runs once.
    /// Whether any was.
    pub async fn tick(&self, db: &Database) -> Result<bool, sqlx::Error> {
        let now = Utc::now();
        let mut started = false;
        for job in &self.jobs {
            let next = (job.next(now.timestamp())).and_then(|at| DateTime::from_timestamp(at, 0));
            let Some(next) = next else {
                continue;
            };
            let due: Option<i32> = on_pool!(db, |pool| sqlx::query_scalar(
                "SELECT 1 FROM jobs WHERE name = $1 AND target_id = $2 AND due_at <= $3"
            )
            .bind(&job.name)
            .bind(CLOCK)
            .bind(At(now))
            .fetch_optional(pool)
            .await)?;
            if due.is_some() {
                started |= self.strike(db, job, At(now), At(next)).await?;
            }
        }
        Ok(started)
    }

    /// Start `job` in each active tenant, unless another process did.
    async fn strike(
        &self,
        db: &Database,
        job: &Job,
        now: At,
        next: At,
    ) -> Result<bool, sqlx::Error> {
        let mut tx = db.begin().await?;
        let mine = on_tx!(&mut tx, |conn| sqlx::query(
            "UPDATE jobs SET due_at = $4 WHERE name = $1 AND target_id = $2 AND due_at <= $3"
        )
        .bind(&job.name)
        .bind(CLOCK)
        .bind(now)
        .bind(next)
        .execute(conn)
        .await
        .map(|done| done.rows_affected() == 1))?;
        if !mine {
            return Ok(false);
        }
        // One that waits still is the same run. One that failed is tried anew.
        on_tx!(&mut tx, |conn| sqlx::query(&format!(
            "INSERT INTO jobs (name, target_id, tenant_id, due_at)
             SELECT $1, t.id, t.id, $2 FROM tenants t WHERE {ACTIVE}
             ON CONFLICT (name, target_id) DO UPDATE SET
               due_at = excluded.due_at, created_at = excluded.created_at, actor_id = NULL,
               run_id = excluded.run_id,
               step = 1, attempts = 0, claim_id = NULL, error = NULL, failed_at = NULL
             WHERE jobs.failed_at IS NOT NULL"
        ))
        .bind(&job.name)
        .bind(now)
        .execute(conn)
        .await
        .map(drop))?;
        tx.commit().await?;
        Ok(true)
    }

    /// The jobs there are, those that failed last first and then by their
    /// time. One that `proton.toml` no longer declares has failed.
    pub async fn shown(&self, db: &Database, of: &Filter) -> Result<Vec<Shown>, sqlx::Error> {
        let declared = match self.jobs.is_empty() {
            true => "1 = 0".to_string(),
            false => format!("name IN ({})", Self::job_names(self.jobs.iter())),
        };
        let failed = match of.failed {
            None => "1 = 1".to_string(),
            Some(true) => format!("(failed_at IS NOT NULL OR NOT ({declared}))"),
            Some(false) => format!("failed_at IS NULL AND {declared}"),
        };
        let sql = format!(
            "SELECT name, target_id, tenant_id, actor_id, due_at, claim_id, attempts, error,
                    failed_at, created_at
             FROM jobs WHERE {failed} AND ($1 IS NULL OR name = $1)
             ORDER BY failed_at IS NULL, failed_at DESC, due_at, name, target_id
             LIMIT $2 OFFSET $3"
        );
        let rows: Vec<Row> = on_pool!(db, |pool| sqlx::query_as(&sql)
            .bind(&of.job)
            .bind(of.limit.unwrap_or(50).clamp(1, 200))
            .bind(of.offset.unwrap_or(0).max(0))
            .fetch_all(pool)
            .await)?;
        let now = Utc::now();
        let show = |row: Row| {
            let job = self.job(&row.name);
            Shown {
                declared: job.is_some(),
                operation: job.and_then(|job| job.run.clone()),
                state: match (job, row.failed_at, row.claim_id) {
                    (None, _, _) | (_, Some(_), _) => State::Failed,
                    (_, _, Some(_)) if row.due_at > now => State::Running,
                    _ => State::Waiting,
                },
                error: match job {
                    Some(_) => row.error,
                    None => Some("proton.toml declares no such job".into()),
                },
                id: Some(row.target_id).filter(|id| *id != CLOCK),
                job: row.name,
                tenant_id: row.tenant_id,
                due_at: row.due_at,
                attempts: row.attempts,
                started_by: row.actor_id,
                created_at: row.created_at,
                failed_at: row.failed_at,
            }
        };
        Ok(rows.into_iter().map(show).collect())
    }

    /// Have a job that failed run again, in `tx`: the tenant it is in, or
    /// `None` when there is no such job.
    pub async fn run_again(
        &self,
        tx: &mut DbTransaction<'_>,
        job: &str,
        id: Uuid,
    ) -> Result<Option<Option<Uuid>>, sqlx::Error> {
        on_tx!(tx, |conn| sqlx::query_scalar(
            "UPDATE jobs SET due_at = $3, step = 1, attempts = 0, claim_id = NULL, error = NULL,
                    failed_at = NULL
             WHERE name = $1 AND target_id = $2 AND failed_at IS NOT NULL
             RETURNING tenant_id"
        )
        .bind(job)
        .bind(id)
        .bind(now())
        .fetch_optional(conn)
        .await)
    }

    /// Whether the record of `job` is gone, so that there is nothing left to do.
    /// Not where the app declares no such job: that waits for the app. Nor for a
    /// job on a tenant: the tenant can be brought back, and its purge takes its
    /// jobs along.
    pub async fn gone(&self, db: &Database, job: &Taken) -> Result<bool, sqlx::Error> {
        let Some(of) = self.job(&job.name) else {
            return Ok(false);
        };
        let model = self.schema.models.get(&of.on);
        if model.is_none_or(|m| matches!(m.scope, schema::Scope::TenantRoot)) {
            return Ok(false);
        }
        Ok(self.home(db, &of.on, job.target).await?.is_none())
    }

    /// Forget what failed long ago, and what no longer is a job, up to a
    /// number at once. Whether there may be more.
    pub async fn forget(&self, db: &Database) -> Result<bool, sqlx::Error> {
        let old = format!(
            "(failed_at < $1 OR (due_at < $1 AND name NOT IN ({})))",
            Self::job_names(self.jobs.iter())
        );
        // Asked twice: PostgreSQL waits for who starts one of them again right
        // now, and then looks only at the outer condition.
        let sql = format!(
            "DELETE FROM jobs WHERE {old} AND (name, target_id) IN (
               SELECT name, target_id FROM jobs WHERE {old} LIMIT $2)"
        );
        let before = At(Utc::now() - KEPT);
        on_pool!(db, |pool| sqlx::query(&sql)
            .bind(before)
            .bind(FORGOTTEN)
            .execute(pool)
            .await
            .map(|done| done.rows_affected() >= FORGOTTEN.unsigned_abs()))
    }
}

/// End a job in the transaction of what it did, or alone when there is nothing
/// to do. `false` when it is not `job`'s any more: it was started again, or its
/// claim ended and another took it.
pub async fn end(tx: &mut DbTransaction<'_>, job: &Taken) -> Result<bool, sqlx::Error> {
    on_tx!(tx, |conn| sqlx::query(
        "DELETE FROM jobs WHERE name = $1 AND target_id = $2 AND claim_id = $3"
    )
    .bind(&job.name)
    .bind(job.target)
    .bind(job.claim)
    .execute(conn)
    .await
    .map(|done| done.rows_affected() == 1))
}

/// Whether `job` is still of who took it, and until `tx` ends nobody else's.
/// What is written for a job asks this last, as [`end`] does: its locks are
/// then in the same order.
pub(crate) async fn holds(tx: &mut DbTransaction<'_>, job: &Taken) -> Result<bool, sqlx::Error> {
    let held: Option<i32> = on_tx!(tx, |conn, locking| sqlx::query_scalar(&format!(
        "SELECT 1 FROM jobs WHERE name = $1 AND target_id = $2 AND claim_id = $3 {}",
        locking("FOR SHARE")
    ))
    .bind(&job.name)
    .bind(job.target)
    .bind(job.claim)
    .fetch_optional(conn)
    .await)?;
    Ok(held.is_some())
}

/// [`end`], for a job whose record is gone.
pub async fn drop_it(db: &Database, job: &Taken) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    end(&mut tx, job).await?;
    tx.commit().await
}

/// A job went wrong, `why`. It runs again after a pause, if it is to run
/// `again` and has an attempt left.
pub async fn went_wrong(
    tx: &mut DbTransaction<'_>,
    job: &Taken,
    why: &str,
    again: bool,
) -> Result<Outcome, sqlx::Error> {
    let over = !again || job.attempts >= ATTEMPTS;
    let why: String = why.chars().take(SAID).collect();
    let mine = on_tx!(tx, |conn| sqlx::query(
        "UPDATE jobs SET claim_id = NULL, due_at = $4, error = $5, failed_at = $6
         WHERE name = $1 AND target_id = $2 AND claim_id = $3"
    )
    .bind(&job.name)
    .bind(job.target)
    .bind(job.claim)
    .bind(later(pause(job.attempts)))
    .bind(&why)
    .bind(over.then(now))
    .execute(conn)
    .await
    .map(|done| done.rows_affected() == 1))?;
    Ok(match (mine, over) {
        (false, _) => Outcome::Lost,
        (true, false) => Outcome::Again,
        (true, true) => Outcome::Failed(Failed {
            name: job.name.clone(),
            target: job.target,
            tenant: job.tenant,
            actor: job.actor,
            attempts: job.attempts,
            why,
        }),
    })
}
