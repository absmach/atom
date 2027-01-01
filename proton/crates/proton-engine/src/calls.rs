//! The `[[call]]`s of `access.tests.toml`, made by Atom itself: its image in
//! Docker, on a SQLite database that has the tables of the app and the records
//! of the tests, and is gone afterwards.

use crate::run::process;
use crate::{db, migrations, seeds, stack};
use anyhow::{bail, Context as _, Result};
use proton_core::calls::{Call, CallResult};
use proton_core::project::Project;
use proton_core::sql::Dialect;
use proton_harness::process::Group;
use serde::Serialize;
use serde_json::json;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// How long Atom gets to start, beside the time of the calls.
const START: Duration = Duration::from_secs(60);
/// The most one call takes: the limit that Atom gives an operation, and some.
const CALL: Duration = Duration::from_secs(6);

/// What became of the calls.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Calls {
    pub results: Vec<CallResult>,
    /// Why they were not made.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_run: Option<String>,
    /// How many there are.
    pub of: usize,
}

impl Calls {
    pub fn failing(&self) -> usize {
        self.results.iter().filter(|r| !r.passed()).count()
    }

    /// What is wrong, if anything. Calls that were not made have not passed.
    pub fn wrong(&self) -> Option<String> {
        if let Some(why) = &self.not_run {
            return Some(format!("{} not made: {why}", self.of));
        }
        match self.failing() {
            0 => None,
            n => Some(format!("{n} of {} are not as the tests say", self.of)),
        }
    }
}

/// Make the calls of the project's tests. Nothing starts where it has none.
pub fn run(p: &Project) -> Calls {
    let asked = p.suite.as_ref().map_or(&[][..], |suite| &suite.calls);
    let of = asked.len();
    if of == 0 {
        return Calls::default();
    }
    let (results, not_run) = match made(p, of).and_then(|made| all(asked, made)) {
        Ok(results) => (results, None),
        Err(why) => (Vec::new(), Some(format!("{why:#}"))),
    };
    Calls {
        results,
        not_run,
        of,
    }
}

/// What was made, if it is every call that was asked for, in order. One that
/// nobody made has not passed.
fn all(asked: &[Call], made: Vec<CallResult>) -> Result<Vec<CallResult>> {
    let other = |(of, made): (&Call, &CallResult)| json!(of) != json!(made.call);
    match asked.iter().zip(&made).position(other) {
        Some(n) => bail!("Atom made another call than number {} of the tests", n + 1),
        None if made.len() != asked.len() => bail!("Atom told of {} calls", made.len()),
        None => Ok(made),
    }
}

fn made(p: &Project, of: usize) -> Result<Vec<CallResult>> {
    let dir = p.root.canonicalize()?;
    let image = process::image();
    stack::pull(&image, |_| ())?;
    let filled = Filled::new(p, &dir)?;
    let mut docker = Command::new("docker");
    docker.args(["run", "--rm", "--network", "none", "--name", &filled.name]);
    if let Some(owner) = stack::owner(&dir)? {
        docker.args(["--user", &owner]);
    }
    // The project where it is here, so that its paths hold there.
    let mount = format!("type=bind,source={0},target={0}", dir.display());
    docker.args(["--mount", &mount]);
    docker.args(["-e", &format!("ATOM_APP_DIR={}", dir.display())]);
    // A setting without a default has to come from somewhere.
    let env = dir.join(".env");
    if p.settings.iter().any(|of| of.default.is_none()) && env.exists() {
        docker.arg("--env-file").arg(&env);
    }
    // The program that the image starts, which may be the app's own.
    let command = [
        "image",
        "inspect",
        "--format",
        "{{json .Config.Cmd}}",
        &image,
    ];
    let command: Option<Vec<String>> = serde_json::from_str(&stack::docker(&command)?)?;
    docker.arg(&image).args(command.unwrap_or_default());
    docker.arg("test").arg(&filled.path);
    let said = output(docker, START + CALL * of as u32);
    if said.is_err() {
        let _ = stack::docker(&["rm", "-f", &filled.name]);
    }
    let said = said.with_context(|| format!("{image}, which has to be of this version"))?;
    let line = said.lines().last().unwrap_or_default();
    serde_json::from_str(line).with_context(|| format!("{image} does not say what came of them"))
}

/// What `command` prints, unless it fails or takes longer than `time`.
fn output(command: Command, time: Duration) -> Result<String> {
    let mut program = Group::start(command)?;
    let (out, err) = (program.stdout.take(), program.stderr.take());
    let read = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_string(&mut text);
            }
            text
        })
    };
    let out = read(out.map(|p| Box::new(p) as _));
    let err = read(err.map(|p| Box::new(p) as _));
    let deadline = Instant::now() + time;
    while !program.ended() {
        if Instant::now() > deadline {
            bail!("no answer after {} seconds", time.as_secs());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let done = program.wait()?.success();
    let (out, err) = (
        out.join().unwrap_or_default(),
        err.join().unwrap_or_default(),
    );
    if !done {
        // What Atom ends with, or Docker.
        let why = err.rsplit("Error: ").next().unwrap_or(&err);
        let why: Vec<&str> = why.split_whitespace().collect();
        bail!("{}", why.join(" "));
    }
    Ok(out)
}

/// The database of the calls, which goes when it is dropped, and the name of the
/// container that has it open.
struct Filled {
    path: PathBuf,
    name: String,
}

impl Filled {
    fn new(p: &Project, dir: &Path) -> Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let schema = p.schema.as_ref().context("the project does not compile")?;
        let suite = p.suite.as_ref().context("there are no tests")?;
        let folder = dir.join(".proton");
        std::fs::create_dir_all(&folder)?;
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("calls-{}-{n}", std::process::id());
        let filled = Self {
            path: folder.join(format!("{name}.db")),
            name: format!("proton-{}-{name}", stack::name(dir)),
        };
        let mut c = db::open_sqlite(&filled.path)?;
        c.batch(&migrations::app_tables(dir, schema, Dialect::Sqlite)?)?;
        for part in seeds::render(schema, suite, Dialect::Sqlite)? {
            c.batch(&part)?;
        }
        Ok(filled)
    }
}

impl Drop for Filled {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm", "-journal", ".atom-lock"] {
            let mut path = self.path.clone().into_os_string();
            path.push(suffix);
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A release asks whether the calls passed, and none of them is no answer.
    #[test]
    fn a_call_that_nobody_made_has_not_passed() {
        let call = |id: i64| -> Call {
            let call = json!({
                "caller": "ann", "operation": "Item.reserve", "id": id, "expect": "done",
                "input": { "quantity": 2 },
            });
            serde_json::from_value(call).expect("a call")
        };
        let passed = |id: i64| CallResult {
            call: call(id),
            answer: "done".into(),
            wrong: Vec::new(),
        };
        let asked = [call(1), call(2)];
        let why = |made: Vec<CallResult>| all(&asked, made).err().map(|e| e.to_string());
        assert_eq!(why(vec![passed(1), passed(2)]), None);
        for (made, says) in [
            (vec![], "told of 0 calls"),
            (vec![passed(1)], "told of 1 calls"),
            (vec![passed(1), passed(2), passed(2)], "told of 3 calls"),
            (vec![passed(2), passed(1)], "than number 1"),
            (vec![passed(1), passed(3)], "than number 2"),
        ] {
            let said = why(made).expect(says);
            assert!(said.contains(says), "{said}");
        }
    }
}
