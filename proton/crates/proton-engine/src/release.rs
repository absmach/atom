//! `atom release`: whether the project may go out, compared with what is
//! out: a Git revision. One report for the command, a build pipeline, Studio
//! and coding agents.
//!
//! What widens who may do what, or checks it less, waits for a person, who
//! agrees to it in a file of the project. A test that fails or a property
//! that is not proved is nobody's to agree to.

use crate::agent::{self, Held};
use crate::operations::Code;
use crate::review::Files;
use crate::ui::contract;
use crate::CLI;
use crate::{checks, deploy, drift, migrations, operations, sandbox};
use anyhow::{bail, Context as _, Result};
use proton_core::migrate;
use proton_core::project::{self, Project};
use proton_core::sql::{self, Dialect};
use proton_core::verify::{Finding, Status};
use proton_core::Schema;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What a person agreed to, beside the rules, so that it is reviewed with
/// them.
pub const APPROVED: &str = "access.approved.toml";

#[derive(Debug, Default, Serialize)]
pub struct Report {
    /// The commit it was compared with.
    pub base: Option<String>,
    /// The database it goes out on, which `ready` is about.
    pub on: Option<Dialect>,
    /// Nothing below is in the way.
    pub ready: bool,
    pub blocked: Vec<String>,
    /// Who gained and who lost what.
    pub access: Vec<Finding>,
    /// What a person has to agree to, and whether one did, to exactly this.
    pub review: Vec<Held>,
    pub approved: bool,
    /// Changes to tables and indexes since, as SQL, by dialect.
    pub tables: Vec<Tables>,
    /// The operations whose code changed.
    pub operations: Vec<String>,
    /// How the settings of that code changed.
    pub settings: Vec<String>,
    /// Changes to the app's API that its clients see.
    pub contract: Vec<contract::Change>,
    pub checks: Vec<Check>,
    /// What this command leaves to others.
    pub not_run: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Tables {
    pub dialect: Dialect,
    /// The migrations that are new.
    pub migrations: Vec<String>,
    pub changes: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Check {
    pub name: String,
    pub passed: bool,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finding: Option<Finding>,
}

#[derive(Deserialize, Serialize)]
struct Approval {
    /// The files that say and check who may do what, before and after.
    change: String,
    /// The same in words, for whoever reads it.
    agreed: Vec<String>,
}

/// The project as it is in a Git revision, in a folder of its own that goes
/// with this.
struct Base {
    commit: String,
    dir: PathBuf,
}

impl Drop for Base {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn git(dir: &Path, index: Option<&Path>, args: &[&OsStr], input: &[u8]) -> Result<Vec<u8>> {
    let mut run = Command::new("git");
    run.arg("-C").arg(dir).args(args);
    if let Some(index) = index {
        run.env("GIT_INDEX_FILE", index);
    }
    let mut run = run
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("starting git")?;
    // Git reads all of it before it answers, or ends and says why below.
    let _ = run.stdin.take().context("no input")?.write_all(input);
    let out = run.wait_with_output()?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(out.stdout)
}

impl Base {
    /// The project of `dir` as `revision` has it. An empty folder when it has
    /// none there.
    fn of(dir: &Path, revision: &str) -> Result<Self> {
        let line = |args: &[&str]| -> Result<String> {
            let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
            Ok(String::from_utf8(git(dir, None, &args, &[])?)?
                .trim()
                .into())
        };
        let named = format!("{revision}^{{commit}}");
        let commit =
            line(&["rev-parse", "--verify", "--end-of-options", &named]).with_context(|| {
                format!("`{revision}` is no revision here. A shallow clone lacks it")
            })?;
        let (top, inside) = (
            line(&["rev-parse", "--show-toplevel"])?,
            line(&["rev-parse", "--show-prefix"])?,
        );
        let mut random = [0u8; 8];
        getrandom::fill(&mut random).map_err(|e| anyhow::anyhow!("{e}"))?;
        let name = format!("proton-base-{:x}", u64::from_le_bytes(random));
        let base = Self {
            commit,
            dir: std::env::temp_dir().join(name),
        };
        fs::create_dir(&base.dir)?;
        let index = base.dir.join(".index");
        let tree = format!("{}:{}", base.commit, inside.trim_end_matches('/'));
        let there = line(&[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &tree,
        ]);
        if there.is_err() {
            return Ok(base);
        }
        let git = |args: &[&OsStr], input: &[u8]| git(Path::new(&top), Some(&index), args, input);
        git(&[OsStr::new("read-tree"), OsStr::new(&tree)], &[])?;
        // What a project is made of, and not its UI.
        let mut names = Vec::new();
        for name in git(&[OsStr::new("ls-files"), OsStr::new("-z")], &[])?.split(|b| *b == 0) {
            let path = String::from_utf8_lossy(name);
            let kinds = [".cedar", ".cedarschema", ".toml", ".sql", ".json"];
            let script =
                path.starts_with("operations/") && [".ts", ".js"].iter().any(|k| path.ends_with(k));
            if script || !path.starts_with("ui/") && kinds.iter().any(|k| path.ends_with(k)) {
                names.extend(name);
                names.push(0);
            }
        }
        let mut to = std::ffi::OsString::from("--prefix=");
        to.push(&base.dir);
        to.push("/");
        let write = ["checkout-index", "-z", "--stdin"].map(OsStr::new);
        git(&[&write[..], &[&to]].concat(), &names)?;
        Ok(base)
    }
}

/// Compare the project in `dir` with `base`, a Git revision, and check it. A
/// person who agrees to what it finds asks with `approve`. It goes out `on` a
/// database: without one, on that of `proton.toml`.
pub fn report(
    dir: &Path,
    base: Option<&str>,
    approve: bool,
    on: Option<Dialect>,
) -> Result<Report> {
    let mut out = Report::default();
    let base = match base.map(|revision| Base::of(dir, revision)) {
        Some(Ok(base)) => {
            out.base = Some(base.commit.clone());
            Some(base)
        }
        Some(Err(why)) => {
            out.blocked
                .push(format!("nothing to compare with: {why:#}"));
            None
        }
        None => {
            let why = "nothing to compare with: name the revision that is out with --base";
            out.blocked.push(why.into());
            None
        }
    };
    let now = operations::load(dir).with_context(|| format!("reading {}", dir.display()))?;
    let on = on.unwrap_or(now.database);
    out.on = Some(on);
    let schema = match &now.schema {
        Some(schema) if now.diagnostics.is_empty() => schema,
        _ => {
            let problems = now.diagnostics.iter();
            (out.blocked).extend(problems.map(|d| format!("it does not compile: {}", d.message)));
            return Ok(out);
        }
    };
    let compared = std::thread::scope(|side| {
        let checked = side.spawn(|| checked(dir, &now, schema, on));
        let compared = base
            .as_ref()
            .map(|b| compare(dir, b, &now, schema, approve));
        let checked = checked.join().expect("the checks do not panic");
        checked.map(|c| (out.checks, out.not_run) = c)?;
        compared.transpose()
    })?;
    if let Some(c) = compared {
        (out.access, out.review, out.approved) = (c.access, c.review, c.approved);
        (out.tables, out.contract) = (c.tables, c.contract);
        (out.operations, out.settings) = (c.operations, c.settings);
        out.blocked.extend(c.blocked);
        if !out.review.is_empty() && !out.approved {
            let n = out.review.len();
            out.blocked.push(format!(
                "{n} change{} to who may do what, or to what checks it, wait{} for a person to agree",
                if n == 1 { "" } else { "s" },
                if n == 1 { "s" } else { "" },
            ));
        }
    }
    let failed = out.checks.iter().filter(|c| !c.passed);
    out.blocked
        .extend(failed.map(|c| format!("{}: {}", c.name, c.message)));
    out.ready = out.blocked.is_empty();
    Ok(out)
}

#[derive(Default)]
struct Compared {
    access: Vec<Finding>,
    review: Vec<Held>,
    approved: bool,
    tables: Vec<Tables>,
    operations: Vec<String>,
    settings: Vec<String>,
    contract: Vec<contract::Change>,
    blocked: Vec<String>,
}

fn compare(
    dir: &Path,
    base: &Base,
    now: &Project,
    schema: &Schema,
    approve: bool,
) -> Result<Compared> {
    let mut out = Compared::default();
    let is_new = fs::read_dir(&base.dir)?
        .flatten()
        .all(|f| f.file_name() == ".index");
    let before = (!is_new).then(|| project::load(&base.dir)).transpose()?;
    match &before {
        None => {
            let why =
                "the app is not in the revision it is compared with: all of its access is new";
            out.review.push(Held::said(why));
        }
        Some(before) => {
            out.access = agent::access(before, now);
            let code = Code::of(now);
            let was = Code::of(before);
            out.review = agent::held_for(before, now, &out.access, &was, &code);
            let changed = code.changed(&was).into_iter();
            out.operations = changed.map(str::to_string).collect();
            let settings = operations::settings(&before.settings, &now.settings);
            out.settings = settings.into_iter().map(|(_, how)| how).collect();
        }
    }
    let change = {
        let before = match before {
            Some(_) => Files::of(&base.dir)?.id(),
            None => String::new(),
        };
        let both = Sha256::digest(format!("{before} {}", Files::of(dir)?.id()));
        format!("{both:x}")
    };
    if !out.review.is_empty() {
        if approve {
            let agreed = out.review.iter().map(|h| h.text.clone()).collect();
            let said = toml::to_string_pretty(&Approval {
                change: change.clone(),
                agreed,
            })?;
            let text = format!(
                "# Written by `{CLI} release --approve`. A person agreed to these changes, and\n\
                 # to no other: when the rules, tests, properties or seeds change again, they\n\
                 # are to be looked at again.\n{said}"
            );
            crate::kept::replace(&dir.join(APPROVED), text.as_bytes())?;
        }
        out.approved = fs::read_to_string(dir.join(APPROVED))
            .ok()
            .and_then(|text| toml::from_str::<Approval>(&text).ok())
            .is_some_and(|a| a.change == change);
    }
    let old = before.as_ref().and_then(|b| b.schema.as_ref());
    for d in [Dialect::Postgres, Dialect::Sqlite] {
        let new = migrations::load(dir, schema, d)?;
        let was = crate::db::sql_files(&base.dir.join(migrations::folder(d)));
        // Atom ran them, and does not start when one is not as it was.
        for (name, text) in &was {
            let kept = new.files.iter().find(|f| f.name == *name);
            if kept.is_none_or(|f| f.text != *text) {
                let how = kept.map_or("is gone", |_| "changed");
                let what = format!("{}/{name} {how}, and it is out already", new.dir);
                out.blocked
                    .push(format!("{what}: put it back, and write another"));
            }
        }
        let added = new.files.iter().map(|f| f.name.clone());
        let added: Vec<String> = added.filter(|n| !was.iter().any(|(w, _)| w == n)).collect();
        if new.files.is_empty() && was.is_empty() {
            continue;
        }
        let Some(old) = old else { continue };
        let changes = migrate::diff(&sql::tables(old, d), &sql::tables(schema, d), d);
        if !changes.is_empty() || !added.is_empty() {
            out.tables.push(Tables {
                dialect: d,
                migrations: added,
                changes: changes.into_iter().map(|c| c.sql).collect(),
            });
        }
    }
    if let Some(old) = old {
        out.contract = contract::changes(old, schema);
        let was = before.as_ref().map_or(&[][..], |b| &b.operations);
        (out.contract).extend(contract::operations(was, &now.operations));
    }
    Ok(out)
}

/// Everything that has to hold whatever changed, and what was not looked at.
fn checked(
    dir: &Path,
    p: &Project,
    schema: &Schema,
    on: Dialect,
) -> Result<(Vec<Check>, Vec<String>)> {
    let mut all = Vec::new();
    let mut not_run = Vec::new();
    let mut say = |name: &str, wrong: Option<String>, fine: String| {
        all.push(Check {
            name: name.into(),
            passed: wrong.is_none(),
            message: wrong.unwrap_or(fine),
            finding: None,
        });
    };
    match &p.suite {
        None => not_run.push("access tests: there is no access.tests.toml".into()),
        Some(suite) => {
            let run = checks::cases(dir, schema, suite.clone());
            let n = run.results.len() + run.listed.len();
            let wrong = run.wrong();
            say("access tests", wrong, format!("{n} passed, on SQLite too"));
        }
    }
    let calls = crate::calls::run(p);
    if calls.of > 0 {
        let fine = format!("{} made by Atom", calls.of);
        say("calls to operations", calls.wrong(), fine);
    }
    if let Some(types) = crate::operations::types(p) {
        let passed = "as the models are";
        match crate::typecheck::check(p) {
            Ok(None) => not_run.push("types of the code: it is JavaScript".into()),
            Ok(Some(found)) => {
                let wrong = found.first().map(|d| {
                    let place = [&d.file, &d.path].into_iter().flatten().cloned();
                    let place = place.collect::<Vec<_>>().join(", ");
                    format!("{} {place}", d.message)
                });
                say("types of the code", wrong, passed.into());
            }
            Err(why) => {
                let why = format!("not checked: {why:#}");
                say("types of the code", Some(why), String::new());
            }
        }
        let file = proton_script::TYPES_FILE;
        let same = fs::read_to_string(dir.join(file)).is_ok_and(|t| t == types);
        let stale = (!same).then(|| format!("not as the models are: `{CLI} check` writes it"));
        say(file, stale, passed.into());
    }
    let clients = crate::clients::declared(dir).unwrap_or_default();
    if !clients.is_empty() {
        let stale = crate::clients::stale(p);
        let wrong = stale.first().map(|(_, path, _)| {
            let path = path.display();
            format!("{path} is not as the models are: `{CLI} client`")
        });
        say("clients", wrong, "as the models are".into());
    }
    for d in [Dialect::Postgres, Dialect::Sqlite] {
        let m = migrations::load(dir, schema, d)?;
        if m.files.is_empty() {
            if d == on {
                let of = match d {
                    Dialect::Postgres => "postgres",
                    Dialect::Sqlite => "sqlite",
                };
                let none = format!(
                    "there are none, and it goes out on this database: `{CLI} migrate --dialect {of}`"
                );
                say(&m.dir, Some(none), String::new());
            } else if d == Dialect::Postgres {
                not_run.push(
                    format!("PostgreSQL, on which `{CLI} deploy` runs the app: `--for postgres` says what that needs"),
                );
            }
            continue;
        }
        let wrong = m.left_to_review().or_else(|| {
            if !m.up_to_date() {
                return Some(format!("the model has changes they lack: `{CLI} migrate`"));
            }
            let draft = m.draft.as_ref()?;
            Some(format!(
                "{} is a draft: `{CLI} migrate --finish`",
                draft.file
            ))
        });
        let wrong = wrong.or_else(|| match drift::check(dir, schema, d) {
            Ok(r) => (r.iter().flat_map(|r| &r.findings))
                .find(|f| f.error)
                .map(|f| f.message.clone()),
            Err(why) => Some(format!("{why:#}")),
        });
        say(
            &m.dir,
            wrong,
            format!("{} files, up to date", m.files.len()),
        );
        if d == Dialect::Postgres {
            not_run.push(format!("the access tests on PostgreSQL: `{CLI} test --pg`"));
        }
    }
    let (_, mut found) = checks::prove(schema, &p.props);
    sandbox::replay(schema, &mut found)?;
    let of = |s: Status| found.iter().filter(|f| f.status == s).count();
    let proved = (of(Status::Proved), of(Status::Skipped));
    for f in found {
        let differs = f.counterexample.as_ref().and_then(|c| c.sql_agrees) == Some(false);
        let wrong = match f.status {
            Status::Skipped => {
                not_run.push(format!("{}: {}", f.title, f.message));
                differs
            }
            Status::Proved => differs,
            Status::Refuted | Status::Unknown => true,
        };
        if wrong {
            all.push(Check {
                name: f.title.clone(),
                passed: false,
                message: format!("{}. {}", checks::status(f.status), f.message),
                finding: Some(Finding {
                    smt: String::new(),
                    ..f
                }),
            });
        }
    }
    if proved.0 > 0 {
        all.push(Check {
            name: "proofs".into(),
            passed: true,
            message: format!("{} proved, {} skipped", proved.0, proved.1),
            finding: None,
        });
    }
    let calls = p.suite.iter().flat_map(|suite| &suite.calls);
    let called: BTreeSet<&str> = calls.map(|c| c.operation.as_str()).collect();
    // A call of a function would send requests.
    let (functions, rest): (Vec<_>, Vec<_>) =
        (p.operations.iter()).partition(|of| of.outside.is_some());
    let names = rest.iter().map(|of| of.name.as_str());
    let untried: Vec<&str> = names.filter(|name| !called.contains(name)).collect();
    if !untried.is_empty() {
        let untried = untried.join(", ");
        not_run.push(format!(
            "{untried}: no `[[call]]` in access.tests.toml calls it"
        ));
    }
    let hooks = p.hooks.iter().map(|of| format!("the hook {}", of.name));
    let outside: Vec<String> = functions
        .iter()
        .map(|of| of.name.clone())
        .chain(hooks)
        .collect();
    if !outside.is_empty() {
        let outside = outside.join(", ");
        not_run.push(format!(
            "{outside}: what calls other services is for a run of Atom"
        ));
    }
    if !p.settings.is_empty() {
        not_run.push(
            "what the environment gives the settings: a release compares their defaults".into(),
        );
    }
    if deploy::views_as(dir)? {
        not_run.push(
            "what superadmins read: compose.yaml has ATOM_VIEW_AS_ENABLED on, so they may read as any user, whatever the rules say".into(),
        );
    }
    not_run.push(format!("random data against the rules: `{CLI} fuzz`"));
    if dir.join("ui").is_dir() {
        not_run.push(format!("the app's own pages in a browser: `{CLI} ui test`"));
    }
    Ok((all, not_run))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULE: &str = "permit (principal, action == Action::\"read\", resource is Item)";

    /// A project in a folder of a repository, released with one rule.
    struct Shop(PathBuf);

    impl Drop for Shop {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    impl Shop {
        fn new(tag: &str) -> Self {
            let name = format!("proton-release-{tag}-{}", std::process::id());
            let shop = Self(std::env::temp_dir().join(name));
            let _ = fs::remove_dir_all(&shop.0);
            fs::create_dir_all(shop.dir().join("schema")).unwrap();
            shop.git(&["init", "-q"]);
            shop.write("proton.toml", "runtime = \"atom\"\ndatabase = \"sqlite\"\n");
            shop.model("title: String, listed: Bool, shared: Bool");
            shop.rule("resource.listed");
            shop.migrate();
            shop.write(
                "access.props.cedar",
                "@never(\"nobody reads what is neither listed nor shared\")\n\
                 permit (principal, action == Action::\"read\", resource is Item)\n\
                 when { !resource.listed && !resource.shared };\n",
            );
            shop.write("access.tests.toml", &tests(true));
            shop.commit();
            shop
        }

        fn dir(&self) -> PathBuf {
            self.0.join("app")
        }

        fn git(&self, args: &[&str]) {
            let who = ["-c", "user.name=t", "-c", "user.email=t@example.test"];
            let args: Vec<&OsStr> = who.iter().chain(args).map(OsStr::new).collect();
            super::git(&self.0, None, &args, &[]).unwrap();
        }

        fn commit(&self) {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-qm", "released"]);
        }

        fn write(&self, name: &str, text: &str) {
            fs::write(self.dir().join(name), text).unwrap();
        }

        fn model(&self, fields: &str) {
            let text =
                format!("entity Shop {{}};\nentity Item in [Shop] {{ shop: Shop, {fields} }};\n");
            self.write("schema/app.cedarschema", &text);
        }

        fn rule(&self, when: &str) {
            self.write(
                "schema/access.cedar",
                &format!("{RULE} when {{ {when} }};\n"),
            );
        }

        fn migrate(&self) {
            let schema = project::load(&self.dir()).unwrap().schema.unwrap();
            let m = migrations::load(&self.dir(), &schema, Dialect::Sqlite).unwrap();
            m.write(&self.dir(), &schema, "").unwrap();
        }

        fn ask(&self, approve: bool) -> Report {
            // As a person checks what they changed, which writes its types.
            operations::open(&self.dir()).unwrap();
            report(&self.dir(), Some("HEAD"), approve, None).unwrap()
        }
    }

    fn tests(expect: bool) -> String {
        format!(
            "[fixtures]\nShop = [{{ id = 1 }}]\n\
             Human = [{{ id = 10 }}]\n\
             Item = [{{ id = 5, shop = 1, title = \"Cup\", listed = true, shared = false }}]\n\n\
             [[case]]\ncaller = \"human:10\"\ntenant = 1\nmodel = \"Item\"\nid = 5\n\
             action = \"read\"\nexpect = {expect}\n"
        )
    }

    #[test]
    fn wider_access_goes_out_once_a_person_agreed_to_exactly_it() {
        let shop = Shop::new("wider");
        let same = shop.ask(false);
        assert!(same.ready && same.review.is_empty(), "{:?}", same.blocked);

        shop.rule("resource.listed || (resource.shared && principal is Human)");
        let wider = shop.ask(false);
        assert!(!wider.ready && !wider.approved);
        assert_eq!(wider.blocked.len(), 1, "{:?}", wider.blocked);
        assert!(wider.access[0].counterexample.is_some(), "who gained what");
        assert!(shop.ask(true).ready);
        assert!(shop.ask(false).ready, "it is kept");

        // Wider still, which reads the same in words.
        shop.rule("resource.listed || resource.shared");
        let further = shop.ask(false);
        assert!(!further.ready && !further.approved, "{:?}", further.review);

        // The same change to another release is another change.
        shop.commit();
        shop.rule("resource.listed || (resource.shared && principal is Human)");
        assert!(shop.ask(false).ready, "less than what is out");
    }

    #[test]
    fn nobody_agrees_to_what_does_not_hold() {
        let shop = Shop::new("holds");
        shop.rule("true");
        let refuted = shop.ask(true);
        assert!(refuted.approved && !refuted.ready);
        let failed = refuted.checks.iter().find(|c| c.finding.is_some()).unwrap();
        assert!(failed.name.contains("nobody reads what"), "{failed:?}");

        // Without the property nothing is refuted, and that waits.
        shop.write("access.props.cedar", "");
        let dropped = shop.ask(false);
        assert!(!dropped.ready && !dropped.approved);
        assert!((dropped.review.iter()).any(|h| h.text.contains("is gone or changed")));

        shop.rule("resource.listed");
        shop.write("access.tests.toml", &tests(false));
        let failing = shop.ask(true);
        assert!(failing.approved && !failing.ready);
        assert!(
            failing.blocked[0].contains("1 test fails"),
            "{:?}",
            failing.blocked
        );
    }

    #[test]
    fn a_check_switched_off_waits_for_a_person() {
        let shop = Shop::new("skip");
        shop.write(
            "schema/app.cedarschema",
            "entity Shop {};\n@skip_no_self_grant(\"too slow\")\n\
             entity Item in [Shop] { shop: Shop, title: String, listed: Bool, shared: Bool };\n",
        );
        let skipped = shop.ask(false);
        assert!(!skipped.ready);
        assert!(
            skipped.review[0].text.contains("no_self_grant"),
            "{:?}",
            skipped.review
        );
    }

    #[test]
    fn it_needs_the_migrations_of_its_database() {
        let shop = Shop::new("database");
        let ready = shop.ask(false);
        assert!(ready.ready, "{:?}", ready.blocked);
        let left = |r: &Report| r.not_run.iter().any(|n| n.contains("deploy`"));
        assert!(left(&ready), "{:?}", ready.not_run);
        assert_eq!(ready.on, Some(Dialect::Sqlite));
        // Where `atom deploy` runs it, it is not ready.
        let deployed = report(&shop.dir(), Some("HEAD"), false, Some(Dialect::Postgres)).unwrap();
        assert!(!deployed.ready && !left(&deployed));
        assert!(
            deployed.blocked[0].starts_with("migrations/postgres: there are none"),
            "{:?}",
            deployed.blocked
        );
        shop.write(
            "proton.toml",
            "runtime = \"atom\"\ndatabase = \"postgres\"\n",
        );
        let lacks = shop.ask(false);
        assert!(
            lacks.blocked[0].starts_with("migrations/postgres: there are none"),
            "{:?}",
            lacks.blocked
        );
        assert!(!left(&lacks));
    }

    /// The files being there is not enough: they have to run.
    #[test]
    fn it_runs_the_migrations_of_postgres_too() {
        let shop = Shop::new("postgres");
        let schema = project::load(&shop.dir()).unwrap().schema.unwrap();
        let m = migrations::load(&shop.dir(), &schema, Dialect::Postgres).unwrap();
        m.write(&shop.dir(), &schema, "").unwrap();
        let ready = shop.ask(false);
        assert!(ready.ready, "{:?}", ready.blocked);
        let init = fs::read_to_string(shop.dir().join("migrations/postgres/0001_init.sql"));
        let broken = init.unwrap() + "THIS IS NOT SQL;\n";
        shop.write("migrations/postgres/0001_init.sql", &broken);
        let blocked = shop.ask(false).blocked;
        let says = |b: &String| b.contains("running 0001_init.sql");
        assert!(blocked.iter().any(says), "{blocked:?}");
    }

    /// A shop with two operations, of which a rule names `Item.close`.
    fn trusting(tag: &str) -> Shop {
        let shop = Shop::new(tag);
        shop.write("proton.toml", TRUSTING);
        shop.write(
            "schema/app.cedarschema",
            "entity Shop {};\n\
             entity Item in [Shop] { shop: Shop, title: String, listed: Bool, shared: Bool };\n\
             action \"close\", \"look\" appliesTo { principal: [Human], resource: [Item] };\n",
        );
        shop.write(
            "schema/close.cedar",
            "permit (principal, action == Action::\"update\", resource is Item)\n\
             when { resource.listed && context.operation == \"Item.close\" };\n\
             permit (principal, action in [Action::\"close\", Action::\"look\"], resource is Item)\n\
             when { resource.listed };\n",
        );
        fs::create_dir_all(shop.dir().join("operations")).unwrap();
        shop
    }

    const TRUSTING: &str = "runtime = \"atom\"\ndatabase = \"sqlite\"\n\
        [operations.\"Item.close\"]\nresult = \"Item\"\nhandler = \"operations/close.ts#close\"\n\
        [operations.\"Item.look\"]\nresult = \"Item\"\nhandler = \"operations/look.ts#look\"\n";

    /// A default decides as much as the code that reads it.
    #[test]
    fn a_setting_of_code_that_a_rule_trusts_waits_for_a_person() {
        let shop = trusting("settings");
        for (name, setting) in [("close", "APP_MOST"), ("look", "APP_SIZE")] {
            let text = format!("export const {name} = async ({{ target, settings }}: any) => settings.{setting} ? target : \"\"\n");
            shop.write(&format!("operations/{name}.ts"), &text);
        }
        let declare = |settings: &str| {
            shop.write(
                "proton.toml",
                &format!("{TRUSTING}[settings]\n{settings}\n"),
            );
        };
        let long = |default: i64| format!("{{ type = \"Long\", default = {default} }}");
        let both =
            |most: &str, size: &str| declare(&format!("APP_MOST = {most}\nAPP_SIZE = {size}"));
        both(&long(5), &long(1));
        shop.commit();
        let same = shop.ask(false);
        assert!(same.ready && same.settings.is_empty(), "{same:?}");
        let views = |r: &Report| r.not_run.iter().any(|n| n.contains("read as any user"));
        assert!(!views(&same));
        let compose = |is: &str| {
            let atom = format!("{{ environment: {{ ATOM_VIEW_AS_ENABLED: {is} }} }}");
            shop.write("compose.yaml", &format!("services: {{ atom: {atom} }}\n"));
        };
        compose("\"false\"");
        assert!(!views(&shop.ask(false)));
        compose("\"true\"");
        assert!(views(&shop.ask(false)));
        fs::remove_file(shop.dir().join("compose.yaml")).unwrap();
        assert!(same.not_run.iter().any(|n| n.contains("the settings")));

        // No rule names the one that reads it.
        both(&long(5), &long(2));
        let size = shop.ask(false);
        assert!(size.ready, "{:?}", size.blocked);
        let says = "`APP_SIZE` is 2 where nothing sets it, and was 1";
        assert_eq!(size.settings, [says]);

        for (most, says) in [
            (long(50), "is 50 where nothing sets it, and was 5"),
            ("\"Long\"".into(), "has to be set, and had a default"),
            ("\"String\"".into(), "is a String, and was a Long"),
        ] {
            both(&most, &long(1));
            let asked = shop.ask(false);
            assert_eq!(asked.settings, [format!("`APP_MOST` {says}")]);
            assert!(asked.operations.is_empty() && !asked.ready);
            let [held] = &asked.review[..] else {
                panic!("{:?}", asked.review)
            };
            assert!(held.text.contains(says) && held.text.contains("`Item.close`"));
        }
        both(&long(50), &long(1));
        assert!(shop.ask(true).ready);
        both(&long(51), &long(1));
        assert!(!shop.ask(false).ready, "agreed to another default");

        // Gone, while the code still names it, and new.
        declare(&format!("APP_SIZE = {}\nAPP_NEXT = \"Bool\"", long(1)));
        let gone = shop.ask(false);
        let says = ["`APP_NEXT` is new, and has to be set", "`APP_MOST` is gone"];
        assert_eq!(gone.settings, says);
        assert_eq!(gone.review.len(), 1, "{:?}", gone.review);

        // What Rust reads is not in the project.
        let native = |settings: &str| {
            let toml = TRUSTING.replace("operations/close.ts#close", "native:close");
            shop.write("proton.toml", &format!("{toml}[settings]\n{settings}\n"));
        };
        native("APP_ANY = { type = \"Bool\", default = false }");
        shop.commit();
        native("APP_ANY = { type = \"Bool\", default = true }");
        let rust = shop.ask(false);
        assert_eq!(rust.review.len(), 1, "{:?}", rust.review);
    }

    /// What the rules allow only inside an operation is for its code to guard,
    /// so a change of that code waits like one of the rules.
    #[test]
    fn the_code_that_a_rule_trusts_waits_for_a_person() {
        let shop = trusting("code");
        let code = |name: &str, more: &str| {
            let text = format!("import {{ it }} from \"./it\"\nexport const {name} = async ({{ target }}: {{ target: string }}) => {{ {more}return it(target) }}\n");
            shop.write(&format!("operations/{name}.ts"), &text);
        };
        shop.write("operations/it.ts", "export const it = (id: string) => id\n");
        code("close", "");
        code("look", "");
        shop.commit();
        let same = shop.ask(false);
        assert!(same.ready && same.operations.is_empty(), "{same:?}");
        // Others write code against them.
        shop.write(proton_script::TYPES_FILE, "");
        let old = report(&shop.dir(), Some("HEAD"), false, None)
            .unwrap()
            .blocked;
        assert!(old.iter().any(|b| b.contains("writes it")), "{old:?}");

        // A type, a comment: nothing that runs.
        code("close", "const is: string = target; void is; ");
        shop.commit();
        code("close", "const is = target as string; void is; // is it\n");
        let same = shop.ask(false);
        assert!(same.ready && same.operations.is_empty(), "{same:?}");

        // No rule names this one.
        code("look", "void 1; ");
        let looks = shop.ask(false);
        assert!(looks.ready, "{:?}", looks.blocked);
        assert_eq!(looks.operations, ["Item.look"]);

        // What both import is the code of both.
        shop.write(
            "operations/it.ts",
            "export const it = (id: string) => id + \"\"\n",
        );
        let both = shop.ask(false);
        assert_eq!(both.operations, ["Item.close", "Item.look"]);
        assert!(!both.ready && both.review.len() == 1, "{:?}", both.review);
        assert!(both.review[0].text.contains("`Item.close`"));
        assert!(shop.ask(true).ready);
        code("close", "void 2; ");
        assert!(!shop.ask(false).ready, "agreed to other code");

        shop.write("operations/it.ts", "export const it = 1\n");
        shop.write(
            "operations/look.ts",
            "export { it as look } from \"./it\"\n",
        );
        let broken = shop.ask(false);
        assert!(
            broken.blocked[0].contains("`look` is a number"),
            "{:?}",
            broken.blocked
        );
    }

    #[test]
    fn it_needs_a_release_to_compare_with() {
        let shop = Shop::new("base");
        for base in [None, Some("nothing"), Some("--help")] {
            let r = report(&shop.dir(), base, false, None).unwrap();
            assert!(
                r.blocked[0].contains("nothing to compare with"),
                "{:?}",
                r.blocked
            );
            assert!(!r.checks.is_empty(), "the rest is still checked");
        }
        // An app that the release does not have is new, and all its access.
        fs::rename(shop.dir(), shop.0.join("other")).unwrap();
        let new = report(&shop.0.join("other"), Some("HEAD"), false, None).unwrap();
        assert!(!new.ready && new.review.len() == 1, "{:?}", new.review);
    }

    #[test]
    fn it_says_what_changes_for_the_database_and_for_clients() {
        let shop = Shop::new("tables");
        shop.model("label: String, listed: Bool, shared: Bool, left: Long");
        shop.write(
            "access.tests.toml",
            &tests(true).replace(", title = \"Cup\"", ""),
        );
        let behind = shop.ask(false);
        assert!(
            behind.blocked.iter().any(|b| b.contains("they lack")),
            "{:?}",
            behind.blocked
        );
        let said = |text: &str| {
            let change = behind.contract.iter().find(|c| c.text.contains(text));
            change
                .unwrap_or_else(|| panic!("{text}: {:?}", behind.contract))
                .breaks
        };
        assert!(said("Item.title is gone"));
        assert!(said("Item.left has to be given"));
        assert!(!said("Item.label is new"));
        assert!(!behind.tables[0].changes.is_empty());

        // What Atom ran already stays as it was.
        let first = shop.dir().join("migrations/sqlite/0001_init.sql");
        let text = fs::read_to_string(&first).unwrap();
        fs::write(&first, text + "\n-- later\n").unwrap();
        let changed = shop.ask(false);
        assert!(
            changed.blocked.iter().any(|b| b.contains("out already")),
            "{:?}",
            changed.blocked
        );
    }
}
