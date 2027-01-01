//! An app's jobs, declared in `proton.toml`: operations that Atom runs later,
//! with nobody waiting for the answer, and work that it keeps for a server of
//! the app's own.
//!
//! ```toml
//! [jobs.release_hold]
//! after = "Reservation.create"
//! delay = "15m"
//! run = "Reservation.release"
//! role = "shop-jobs"
//!
//! [jobs.mark_overdue]
//! every = "1d"
//! at = "02:00"
//! run = "Company.mark_overdue"
//! role = "lending-jobs"
//!
//! [jobs.render_report]
//! after = "Report.create"
//! on = "Report"
//! role = "report-worker"
//! ```
//!
//! A job follows what its `after` names, comes again at the times of `every`,
//! in each tenant, or is started by the code of an operation. With `run`, Atom
//! runs it as a service that holds the platform role `role`. With `on`, who
//! holds that role takes it from Atom. The rules decide for either as for
//! everyone. This compiles the declaration; the runtime keeps the jobs that
//! wait.

use serde::Serialize;
use toml::{Table, Value};

use crate::diag::{closest, Diagnostic};
use crate::functions::{is_plain, role};
use crate::operations::{Answer, InputType, Operation};
use crate::schema::Schema;
use crate::Runtime;

const FILE: &str = "proton.toml";

const MINUTE: i64 = 60;
const DAY: i64 = 24 * 60 * MINUTE;

/// Monday, 5 January 1970: times come from there, so that what runs every
/// seven days runs on Mondays.
const MONDAY: i64 = 4 * DAY;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Job {
    /// `release_hold`
    pub name: String,
    /// The operation it runs: `Reservation.release`. `None` for a job that a
    /// server of the app's own takes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    /// The model of the records it is on.
    pub on: String,
    /// The platform role of the service it runs as, or of who may take it.
    pub role: String,
    #[serde(flatten)]
    pub starts: Starts,
}

/// What starts a job. Times are in seconds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Starts {
    /// A record is created, or an operation answers with one.
    After { after: String, delay: i64 },
    /// The clock, `at` so long after midnight UTC, in each active tenant.
    Every { every: i64, at: i64 },
    /// The code of an operation alone.
    Called {},
}

impl Job {
    /// What is done, in words: `runs Reservation.release`.
    pub fn does(&self) -> String {
        match &self.run {
            Some(run) => format!("runs `{run}`"),
            None => format!("gives a {} to a server of the app's own", self.on),
        }
    }

    /// When it runs, in words: `15m after Reservation.create`.
    pub fn when(&self) -> String {
        match &self.starts {
            Starts::After { after, delay: 0 } => format!("right after {after}"),
            Starts::After { after, delay } => format!("{} after {after}", length(*delay)),
            Starts::Called {} => "when the code of an operation starts it".into(),
            Starts::Every { every, at } => {
                let (hour, minute) = (at / (60 * MINUTE), at / MINUTE % 60);
                let of = if every % (7 * DAY) == 0 {
                    ", on Mondays"
                } else {
                    ""
                };
                let time = format!("{hour:02}:{minute:02} UTC");
                let time = match *every {
                    day if day >= DAY => format!("at {time}{of}"),
                    _ => format!("from {time}"),
                };
                format!("every {} {time}, in each tenant", length(*every))
            }
        }
    }

    /// How long after `what` it runs, if it follows that.
    pub fn follows(&self, what: &str) -> Option<i64> {
        match &self.starts {
            Starts::After { after, delay } if after == what => Some(*delay),
            _ => None,
        }
    }

    /// The first time after `now` that the clock starts it, if the clock does.
    pub fn next(&self, now: i64) -> Option<i64> {
        match self.starts {
            Starts::Every { every, at } => {
                let first = MONDAY + at;
                Some(first + ((now - first).div_euclid(every) + 1) * every)
            }
            Starts::After { .. } | Starts::Called {} => None,
        }
    }
}

/// What [`seconds`] reads: `900` is `15m`.
fn length(seconds: i64) -> String {
    let units = [(DAY, 'd'), (60 * MINUTE, 'h'), (MINUTE, 'm')];
    let fits = units.into_iter().find(|(unit, _)| seconds % unit == 0);
    let (unit, name) = fits.unwrap_or((1, 's'));
    format!("{}{name}", seconds / unit)
}

/// The seconds of `text`: `30s`, `15m`, `6h` or `2d`.
fn seconds(text: &str) -> Option<i64> {
    let (number, unit) = text.split_at_checked(text.len().checked_sub(1)?)?;
    let unit = match unit {
        "s" => 1,
        "m" => MINUTE,
        "h" => 60 * MINUTE,
        "d" => DAY,
        _ => return None,
    };
    let digits = number.chars().all(|c| c.is_ascii_digit());
    let time = number.parse::<i64>().ok().filter(|_| digits)?;
    // A year is more than any of them needs, and far from overflowing.
    Some(time.checked_mul(unit)?).filter(|time| *time <= 366 * DAY)
}

/// The seconds from midnight to `text`: `02:00`.
fn time_of_day(text: &str) -> Option<i64> {
    let (hours, minutes) = text.split_once(':')?;
    let two = |part: &str, below: i64| {
        let digits = part.len() == 2 && part.chars().all(|c| c.is_ascii_digit());
        part.parse::<i64>().ok().filter(|n| digits && *n < below)
    };
    Some(two(hours, 24)? * 60 * MINUTE + two(minutes, 60)? * MINUTE)
}

/// The jobs `text`, a `proton.toml`, declares for `schema` and its
/// `operations`, by name.
pub fn parse(
    schema: &Schema,
    operations: &[Operation],
    text: &str,
) -> Result<Vec<Job>, Vec<Diagnostic>> {
    let all: Table = match text.parse() {
        Ok(all) => all,
        // `operations::parse` says what is wrong with the file.
        Err(_) => return Ok(Vec::new()),
    };
    let bad = |message: &str| vec![Diagnostic::new("P0200", message).in_file(FILE).at("jobs")];
    let all = match all.get("jobs") {
        None => return Ok(Vec::new()),
        Some(_) if schema.runtime != Runtime::Atom => {
            return Err(bad("jobs run on Atom"));
        }
        Some(Value::Table(all)) => all,
        Some(_) => return Err(bad("jobs is a table: [jobs.release_hold]")),
    };
    let (mut out, mut wrong) = (Vec::new(), Vec::new());
    for (name, of) in all {
        match job(schema, operations, name, of) {
            Ok(of) => out.push(of),
            Err(d) => wrong.push(d.in_file(FILE).at(format!("jobs.{name}"))),
        }
    }
    if let (true, Some(names)) = (wrong.is_empty(), circle(&out)) {
        let first = format!("jobs.{}", names[0]);
        let chain = names.join("` starts `");
        wrong.push(
            Diagnostic::new("P0202", format!("these jobs never end: `{chain}`"))
                .in_file(FILE)
                .at(first)
                .help("a record that keeps a schedule of its own starts its next run in the code of the operation: jobs.schedule"),
        );
    }
    match wrong.is_empty() {
        true => Ok(out),
        false => Err(wrong),
    }
}

/// Jobs of which each starts the next, and the last the first, by their names.
/// What an operation writes is in its code: only the operations that a job
/// follows by name are seen here.
fn circle(jobs: &[Job]) -> Option<Vec<&str>> {
    fn from<'a>(jobs: &'a [Job], path: &mut Vec<&'a Job>) -> Option<Vec<&'a str>> {
        let last = *path.last()?;
        // What a server does, nobody follows by its name.
        let run = last.run.as_deref()?;
        for next in jobs.iter().filter(|j| j.follows(run).is_some()) {
            if let Some(at) = path.iter().position(|j| j.name == next.name) {
                let round = path[at..].iter().chain([&next]);
                return Some(round.map(|j| j.name.as_str()).collect());
            }
            path.push(next);
            if let Some(found) = from(jobs, path) {
                return Some(found);
            }
            path.pop();
        }
        None
    }
    jobs.iter().find_map(|first| from(jobs, &mut vec![first]))
}

fn job(
    schema: &Schema,
    operations: &[Operation],
    name: &str,
    of: &Value,
) -> Result<Job, Diagnostic> {
    let bad = |message: String| Diagnostic::new("P0200", message);
    if !is_plain(name) {
        return Err(bad(format!("`{name}` is no name for a job")).help("as in release_hold"));
    }
    let of = of
        .as_table()
        .ok_or_else(|| bad(format!("`{name}` is a table")))?;
    const KEYS: [&str; 7] = ["run", "on", "role", "after", "delay", "every", "at"];
    if let Some(key) = of.keys().find(|k| !KEYS.contains(&k.as_str())) {
        return Err(
            bad(format!("a job has no `{key}`")).help(format!("it has {}", KEYS.join(", ")))
        );
    }
    let text = |key: &str| match of.get(key) {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.as_str())),
        Some(_) => Err(bad(format!("`{key}` is text"))),
    };
    let role = role(of, "P0200")?;
    let run = text("run")?;
    let model = match (run, text("on")?) {
        (Some(run), None) => runs(schema, operations, run, role)?,
        (None, Some(model)) => taken(schema, model, role)?,
        (Some(_), Some(_)) | (None, None) => {
            return Err(bad("a job has `run` or `on`, one of them".into()).help(
                "run = \"Reservation.release\", the operation that Atom runs, or on = \"Reservation\", \
                 the record that a server of yours gets when it takes the job",
            ));
        }
    };
    let time = |key: &str, least: i64| match text(key)? {
        None => Ok(None),
        Some(of) => match seconds(of).filter(|s| *s >= least) {
            Some(s) => Ok(Some(s)),
            None => Err(
                bad(format!("`{key}` is no time such as 30s, 15m, 6h or 2d"))
                    .help("from a minute for `every`, and up to a year"),
            ),
        },
    };
    let (delay, every) = (time("delay", 0)?, time("every", MINUTE)?);
    let at = match text("at")? {
        None => None,
        Some(at) => Some(time_of_day(at).ok_or_else(|| {
            bad("`at` is a time of the day in UTC".into()).help("at = \"02:00\"")
        })?),
    };
    let starts = match (text("after")?, every) {
        (Some(_), Some(_)) => {
            return Err(bad("a job has `after` or `every`, not both".into()));
        }
        (Some(after), None) => {
            follows(schema, operations, after, model)?;
            Starts::After {
                after: after.into(),
                delay: delay.unwrap_or(0),
            }
        }
        (None, Some(every)) => {
            if DAY % every != 0 && every % DAY != 0 {
                return Err(bad("`every` divides a day, or is a number of days".into())
                    .help("as 15m, 6h, 1d or 7d, which is on Mondays"));
            }
            if schema.tenant.as_ref() != Some(model) {
                let d = bad(format!(
                    "a job with `every` runs in each tenant, and this one is on {model}"
                ));
                return Err(match &schema.tenant {
                    Some(tenant) => d.help(format!("put it on {tenant}")),
                    None => d.help("without tenants, keep the time on a record: jobs.schedule"),
                });
            }
            Starts::Every {
                every,
                at: at.unwrap_or(0) % every,
            }
        }
        (None, None) => Starts::Called {},
    };
    if delay.is_some() && !matches!(starts, Starts::After { .. }) {
        return Err(bad("`delay` is of a job with `after`".into()));
    }
    if at.is_some() && !matches!(starts, Starts::Every { .. }) {
        return Err(bad("`at` is of a job with `every`".into()));
    }
    Ok(Job {
        name: name.into(),
        run: run.map(Into::into),
        on: model.clone(),
        role: role.into(),
        starts,
    })
}

/// The model that the operation `run` is on, which the rules let `role` run.
fn runs<'a>(
    schema: &Schema,
    operations: &'a [Operation],
    run: &str,
    role: &str,
) -> Result<&'a String, Diagnostic> {
    let names = || operations.iter().map(|of| of.name.as_str());
    let Some(operation) = operations.iter().find(|of| of.name == run) else {
        let d = Diagnostic::new("P0201", format!("`{run}` is no operation of this app"));
        return Err(match closest(run, names()) {
            Some(near) => d.help(format!("did you mean `{near}`?")),
            None => d.help(format!("declare it: [operations.{run:?}]")),
        });
    };
    if let Some((needs, _)) = operation.input.iter().find(|(_, of)| !of.optional) {
        let says =
            format!("`{run}` needs `{needs}`, and a job gives an operation its record alone");
        return Err(Diagnostic::new("P0200", says).help("read what it needs from the record"));
    }
    let model = &operation.model;
    let mut named = Default::default();
    let rules = (schema.models.get(model)).and_then(|m| m.access.custom.get(&operation.action));
    for of in rules.iter().flat_map(|r| &r.allow) {
        of.platform_roles(&mut named);
    }
    if !named.contains(role) {
        return Err(Diagnostic::new(
            "P0203",
            format!("no rule lets the platform role `{role}` do `{run}`"),
        )
        .help(format!(
            "permit (principal, action == Action::{:?}, resource is {model}) when {{ context.platform_roles.contains({role:?}) }};",
            operation.action
        )));
    }
    Ok(model)
}

/// The `model` that a server gets a record of, which some rule is for.
fn taken<'a>(schema: &'a Schema, model: &str, role: &str) -> Result<&'a String, Diagnostic> {
    let Some(of) = schema.models.get(model) else {
        let d = Diagnostic::new("P0201", format!("`{model}` is no model of this app"));
        let near = closest(model, schema.models.keys().map(String::as_str));
        return Err(match near {
            Some(near) => d.help(format!("did you mean `{near}`?")),
            None => d,
        });
    };
    if !schema.platform_roles().contains(role) {
        return Err(
            Diagnostic::new("P0203", format!("no rule names the platform role `{role}`")).help(
                format!("permit (principal, action == Action::\"read\", resource is {model}) when {{ context.platform_roles.contains({role:?}) }};"),
            ),
        );
    }
    Ok(&of.name)
}

/// Refuse a job on records of `model` that follows `after`, where that gives
/// it none.
fn follows(
    schema: &Schema,
    operations: &[Operation],
    after: &str,
    model: &str,
) -> Result<(), Diagnostic> {
    let bad = |message: String| Diagnostic::new("P0201", message);
    if let Some(of) = operations.iter().find(|of| of.name == after) {
        if of.outside.is_some() {
            return Err(bad(format!("a job follows no function, as `{after}`"))
                .help("a function has no transaction to start it in: follow an operation that it calls"));
        }
        return match &of.result {
            Answer::One(InputType::Record { model: gives }) if gives == model => Ok(()),
            _ => Err(bad(format!(
                "`{after}` does not answer with one record of {model}"
            ))
            .help("start the job in the code of the operation: jobs.enqueue")),
        };
    }
    let creates = after
        .strip_suffix(".create")
        .and_then(|name| schema.models.get(name));
    match creates {
        Some(of) if of.name != model => {
            Err(bad(format!("`{after}` makes no record of {model}"))
                .help("a job runs on the record it follows"))
        }
        // Atom itself makes these, outside the app's writes.
        Some(of) if of.principal.is_some() || schema.tenant.as_ref() == Some(&of.name) => {
            Err(bad(format!("no job follows `{after}`"))
                .help("callers and tenants are made by Atom, and not by a write of the app"))
        }
        Some(_) => Ok(()),
        None => Err(
            bad(format!("a job follows no `{after}`"))
                .help("it follows an operation of the app, or the creation of a record: \"Reservation.create\""),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operations;
    use crate::schema::{compile_for, Source};

    fn schema() -> Schema {
        let source = |name: &str, text: &str| Source {
            name: name.into(),
            text: text.into(),
        };
        let model = r#"
            @tenant entity Shop { name: String, @creator admin: Role };
            entity Hold in [Shop] { shop: Shop, paid: Bool };
            entity Post in [Shop] { shop: Shop, title: String };
            action "release", "pay", "refuse" appliesTo { principal: [Human, Service], resource: [Hold] };
            action "publish" appliesTo { principal: [Human, Service], resource: [Post] };
            action "tidy" appliesTo { principal: [Service], resource: [Shop] };
        "#;
        let policies = r#"
            permit (principal, action in [Action::"release", Action::"pay"], resource is Hold)
            when { context.platform_roles.contains("jobs") };
            permit (principal, action == Action::"refuse", resource is Hold)
            when { principal in resource.shop.admin };
            permit (principal, action == Action::"publish", resource is Post)
            when { context.platform_roles.contains("jobs") };
            permit (principal, action == Action::"tidy", resource is Shop)
            when { context.platform_roles.contains("jobs") };
        "#;
        let sources = [source("a.cedarschema", model), source("a.cedar", policies)];
        let made = compile_for(&sources, Runtime::Atom);
        made.schema
            .unwrap_or_else(|| panic!("{:?}", made.diagnostics))
    }

    const OPERATIONS: &str = r#"
        runtime = "atom"
        [operations."Hold.release"]
        result = "Hold"
        handler = "native:release"
        [operations."Hold.pay"]
        input = { "note?" = "String" }
        result = "Hold"
        handler = "native:pay"
        [operations."Hold.refuse"]
        input = { why = "String" }
        result = { hold = "Hold" }
        handler = "native:refuse"
        [operations."Post.publish"]
        result = "Post"
        handler = "native:publish"
        [operations."Shop.tidy"]
        result = "Shop"
        handler = "native:tidy"
    "#;

    fn compile(jobs: &str) -> Result<Vec<Job>, Vec<Diagnostic>> {
        let (schema, text) = (schema(), format!("{OPERATIONS}\n{jobs}"));
        let operations = operations::parse(&schema, &text).expect("the operations compile");
        parse(&schema, &operations, &text)
    }

    #[test]
    fn a_job_starts_after_something_by_the_clock_or_in_code() {
        let jobs = compile(
            r#"
            [jobs.release_hold]
            after = "Hold.create"
            delay = "15m"
            run = "Hold.release"
            role = "jobs"
            [jobs.thank]
            after = "Hold.release"
            run = "Hold.pay"
            role = "jobs"
            [jobs.publish]
            run = "Post.publish"
            role = "jobs"
            [jobs.print]
            after = "Hold.release"
            on = "Hold"
            role = "jobs"
            [jobs.tidy]
            every = "1d"
            at = "02:30"
            run = "Shop.tidy"
            role = "jobs"
            "#,
        )
        .expect("compiles");
        let of = |name: &str| jobs.iter().find(|j| j.name == name).expect(name);
        assert_eq!(of("release_hold").on, "Hold");
        assert_eq!(of("release_hold").follows("Hold.create"), Some(15 * 60));
        assert_eq!(of("release_hold").follows("Hold.pay"), None);
        assert_eq!(of("thank").follows("Hold.release"), Some(0));
        assert_eq!(of("publish").starts, Starts::Called {});
        // A server of the app's own does this one.
        assert_eq!(
            (of("print").run.as_deref(), &*of("print").on),
            (None, "Hold")
        );
        assert_eq!(of("publish").next(0), None);
    }

    #[test]
    fn the_clock_keeps_to_its_times() {
        let every = |every, at| Job {
            name: "tidy".into(),
            run: Some("Shop.tidy".into()),
            on: "Shop".into(),
            role: "jobs".into(),
            starts: Starts::Every { every, at },
        };
        // Thursday, 1 January 2026, 01:00 UTC.
        let now = 1_767_229_200;
        let daily = every(DAY, 2 * 3600);
        assert_eq!(daily.next(now), Some(now + 3600));
        // At the time itself, the next one: never the same twice.
        assert_eq!(daily.next(now + 3600), Some(now + 3600 + DAY));
        assert_eq!(every(3600, 900).next(now), Some(now + 900));
        // Monday, 5 January, 02:00.
        let monday = now + 3600 + 4 * DAY;
        assert_eq!(every(7 * DAY, 2 * 3600).next(now), Some(monday));
    }

    #[test]
    fn what_could_not_run_is_refused() {
        let job = |more: &str| format!("[jobs.a]\nrole = \"jobs\"\n{more}");
        for (code, jobs) in [
            ("P0200", "[[jobs]]\nrun = 1".to_string()),
            ("P0200", "[jobs.Release]\nrun = \"Hold.release\"".into()),
            ("P0200", job("")),
            ("P0200", job("run = \"Hold.release\"\nwhen = \"later\"")),
            ("P0200", job("run = \"Hold.release\"\ndelay = \"15m\"")),
            ("P0200", job("run = \"Hold.release\"\nat = \"02:00\"")),
            ("P0201", job("run = \"Hold.relaese\"")),
            ("P0200", job("run = \"Hold.release\"\non = \"Hold\"")),
            ("P0201", job("on = \"Hodl\"")),
            ("P0201", job("on = \"Hold\"\nafter = \"Post.create\"")),
            ("P0200", job("on = \"Hold\"\nevery = \"1d\"")),
            ("P0203", "[jobs.a]\non = \"Hold\"\nrole = \"other\"".into()),
            (
                "P0201",
                job("run = \"Hold.release\"\nafter = \"Hold.delete\""),
            ),
            (
                "P0201",
                job("run = \"Hold.release\"\nafter = \"Post.create\""),
            ),
            (
                "P0201",
                job("run = \"Hold.release\"\nafter = \"Hold.refuse\""),
            ),
            ("P0201", job("run = \"Shop.tidy\"\nafter = \"Shop.create\"")),
            (
                "P0200",
                job("run = \"Hold.release\"\nafter = \"Hold.create\"\ndelay = \"soon\""),
            ),
            (
                "P0200",
                job("run = \"Hold.release\"\nafter = \"Hold.create\"\nevery = \"1d\""),
            ),
            ("P0200", job("run = \"Hold.release\"\nevery = \"1d\"")),
            ("P0200", job("run = \"Shop.tidy\"\nevery = \"30s\"")),
            ("P0200", job("run = \"Shop.tidy\"\nevery = \"7h\"")),
            (
                "P0200",
                job("run = \"Shop.tidy\"\nevery = \"1d\"\nat = \"24:00\""),
            ),
            // It needs an input, and no service may do it.
            ("P0200", job("run = \"Hold.refuse\"")),
            (
                "P0203",
                "[jobs.a]\nrun = \"Hold.release\"\nrole = \"other\"".into(),
            ),
            (
                "P0200",
                "[jobs.a]\nrun = \"Hold.release\"\nrole = \"atom-admin\"".into(),
            ),
        ] {
            let found = compile(&jobs).expect_err(&jobs);
            let codes: Vec<_> = found.iter().map(|d| d.code.to_string()).collect();
            assert_eq!(codes, [code], "{jobs}: {found:?}");
        }
    }

    #[test]
    fn a_circle_is_refused_however_long() {
        let job = |name: &str, run: &str, after: &str| {
            format!("[jobs.{name}]\nrun = {run:?}\nafter = {after:?}\nrole = \"jobs\"\n")
        };
        let itself = job("a", "Hold.release", "Hold.release");
        let two = job("a", "Hold.release", "Hold.pay") + &job("b", "Hold.pay", "Hold.release");
        for (jobs, says) in [
            (itself, "`a` starts `a`"),
            (two, "`a` starts `b` starts `a`"),
        ] {
            let found = compile(&jobs).expect_err("a circle");
            assert_eq!(found[0].code, "P0202");
            assert!(found[0].message.contains(says), "{}", found[0].message);
        }
        let ends = job("a", "Hold.release", "Hold.create") + &job("b", "Hold.pay", "Hold.release");
        assert_eq!(compile(&ends).expect("ends").len(), 2);
    }
}
