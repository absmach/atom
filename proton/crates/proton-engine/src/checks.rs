//! The checks on the access rules: the proofs, what each role may do, and the
//! cases of `access.tests.toml`.

use crate::sandbox::{ListCheck, Sandbox, SqlCase};
use proton_core::cases::{self, CaseResult, Suite};
use proton_core::eval::World;
use proton_core::project::Project;
use proton_core::schema::Schema;
use proton_core::smt::Solver as _;
use proton_core::sql::Dialect;
use proton_core::verify::{Finding, Matrix, Props, Status, Verifier};
use proton_z3::Z3;
use std::path::Path;

fn rank(s: Status) -> u8 {
    match s {
        Status::Refuted => 0,
        Status::Unknown => 1,
        Status::Skipped => 2,
        Status::Proved => 3,
    }
}

/// A status in a word.
pub fn status(s: Status) -> &'static str {
    match s {
        Status::Proved => "proved",
        Status::Refuted => "refuted",
        Status::Unknown => "unknown",
        Status::Skipped => "skipped",
    }
}

/// Everything there is to prove: the built-in properties, `props`, and that the
/// generated SQL says what the rules say.
pub fn proofs(v: &Verifier, props: &Props) -> Vec<Finding> {
    let mut found = v.builtins();
    found.extend(v.properties(props));
    found.extend(crate::sql_proof::findings(v));
    found
}

/// [`proofs`] of an app: the solver's name, and what it found, refuted ones
/// first.
pub fn prove(schema: &Schema, props: &Props) -> (String, Vec<Finding>) {
    let z3 = Z3::default();
    let v = Verifier::new(schema, &z3);
    let mut found = proofs(&v, props);
    found.sort_by_key(|f| rank(f.status));
    (z3.name(), found)
}

/// What each role may do with each model.
pub fn matrix(schema: &Schema) -> Matrix {
    Verifier::new(schema, &Z3::default()).matrix()
}

#[derive(serde::Serialize)]
pub struct Run {
    pub results: Vec<CaseResult>,
    /// The `[[list]]` cases, by the evaluator.
    pub listed: Vec<cases::ListResult>,
    pub sql: Vec<SqlCase>,
    pub lists: Vec<ListCheck>,
    /// Why the SQL checks could not run; the cases still show.
    pub sql_error: Option<String>,
    pub world: World,
}

impl Run {
    /// Whether case `i` gives what it expects, in SQL too where that ran.
    pub fn ok(&self, i: usize) -> bool {
        let r = &self.results[i];
        r.passed
            && (self.sql_error.is_some()
                || self
                    .sql
                    .get(i)
                    .is_some_and(|s| s.sql_allowed == r.decision.allowed))
    }

    /// What is wrong with the tests, if anything. Tests that did not run have
    /// not passed.
    pub fn wrong(&self) -> Option<String> {
        if self.results.is_empty() && self.listed.is_empty() {
            return Some("There is no test in access.tests.toml".into());
        }
        if let Some(e) = &self.sql_error {
            return Some(format!("They did not run in SQL: {e}"));
        }
        match self.failing() {
            0 => None,
            1 => Some("1 test fails".into()),
            n => Some(format!("{n} tests fail")),
        }
    }

    /// How many cases and lists do not give what they should.
    pub fn failing(&self) -> usize {
        let cases = (0..self.results.len()).filter(|&i| !self.ok(i)).count();
        cases
            + self.listed.iter().filter(|l| !l.passed).count()
            + self.lists.iter().filter(|l| !l.passed).count()
    }
}

/// Run the cases in the evaluator, and in SQL on the tables as the
/// migrations of the project in `dir` make them.
pub fn cases(dir: &Path, schema: &Schema, suite: Suite) -> Run {
    let results = cases::run(schema, &suite);
    let listed = cases::run_lists(schema, &suite);
    let checks = (|| {
        let (ddl, _) = crate::migrations::tables_sql(dir, schema, Dialect::Sqlite)?;
        let sb = Sandbox::with_tables(&ddl)?;
        sb.load(schema, &suite)?;
        let mut lists = sb.lists(schema, &suite)?;
        lists.extend(sb.list_cases(schema, &suite)?);
        Ok::<_, anyhow::Error>((sb.run(schema, &suite)?, lists))
    })()
    .map_err(|e| format!("{e:#}"));
    let (sql, lists, sql_error) = match checks {
        Ok((sql, lists)) => (sql, lists, None),
        Err(e) => (Vec::new(), Vec::new(), Some(e)),
    };
    Run {
        results,
        listed,
        sql,
        lists,
        sql_error,
        world: suite.world,
    }
}

/// Why a project has no cases to run.
pub fn why_no_cases(p: &Project) -> String {
    // Problems in the file keep it from loading: show them.
    let problems: Vec<String> = p
        .diagnostics
        .iter()
        .filter(|d| d.file.as_deref() == Some("access.tests.toml"))
        .map(|d| {
            format!(
                "{} {}{}",
                d.code,
                d.message,
                d.help
                    .as_ref()
                    .map(|h| format!(" ({h})"))
                    .unwrap_or_default()
            )
        })
        .collect();
    if problems.is_empty() {
        "No access.tests.toml in this project.".into()
    } else {
        format!("access.tests.toml has problems:\n{}", problems.join("\n"))
    }
}
