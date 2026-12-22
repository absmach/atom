//! Whether what an agent was asked to make is there and holds: the app, and
//! its own UI. Studio goes on by this answer alone, and shows why it does
//! not.

use super::database::State;
use super::next::Running;
use super::project::Open;
use crate::checks::{why_no_cases, Run};
use crate::ui::test::{Report, SIGN_IN};
use crate::{db, migrations, seeds};
use proton_core::screens::Screens;
use proton_core::verify::{Finding, Status};

/// How a part stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stands {
    Missing,
    /// It is there, and does not hold.
    Invalid,
    /// It held, and what it is made of changed since.
    Stale,
    Valid,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Part {
    /// What it is; of a UI, the screen's id.
    pub name: String,
    pub stands: Stands,
    /// What is wrong with it.
    pub why: Vec<String>,
}

impl Part {
    /// One that is there, and holds when nothing is wrong with it.
    fn found(name: &str, why: Vec<String>) -> Self {
        let stands = match why.is_empty() {
            true => Stands::Valid,
            false => Stands::Invalid,
        };
        let name = name.into();
        Self { name, stands, why }
    }

    fn missing(name: &str) -> Self {
        Self {
            name: name.into(),
            stands: Stands::Missing,
            why: Vec::new(),
        }
    }
}

const RECORDS: &str = "Records";
const RULES: &str = "Access rules";
const TESTS: &str = "Access tests";
const DATABASE: &str = "Database";
const RUNS: &str = "Runs";
const OLD_SEEDS: &str =
    "Its demo data is older than the seed files. Reset it in the Data tab to have the new";

/// Whether the app runs, which it has to before it counts as built.
pub fn runs(now: &Running) -> Part {
    match now {
        Running::Yes => Part::found(RUNS, Vec::new()),
        Running::Failed(why) => {
            let hint = "The Run tab says more, and starts it again";
            Part::found(RUNS, vec![why.clone(), hint.into()])
        }
        Running::Behind => {
            let why = "An older version runs: the Run tab says why this one does not";
            Part::found(RUNS, vec![why.into()])
        }
        Running::No | Running::Starting => Part::missing(RUNS),
    }
}

/// Whether all of it is there and holds.
pub fn all(parts: &[Part]) -> bool {
    !parts.is_empty() && parts.iter().all(|p| p.stands == Stands::Valid)
}

/// Whether all of it is there and nothing is known to be wrong with it.
pub fn stood(parts: &[Part]) -> bool {
    let stood = |p: &Part| matches!(p.stands, Stands::Valid | Stands::Stale);
    !parts.is_empty() && parts.iter().all(stood)
}

/// Whether only the database is left, which is made from the rest.
pub fn but_the_database(parts: &[Part]) -> bool {
    let of = |p: &Part| (p.name == DATABASE) != (p.stands == Stands::Valid);
    !parts.is_empty() && parts.iter().all(of)
}

/// What the checks gave on sources that compile.
pub struct Checked<'a> {
    pub proofs: &'a [Finding],
    /// `None` without `access.tests.toml`, or when it cannot be read.
    pub tests: Option<&'a Run>,
}

/// The parts of an app, in the order they are made. `checked` is `None` when
/// the sources do not compile; `database` when there is none yet, or why it
/// cannot be read.
pub fn app(
    open: &Open,
    checked: Option<Checked>,
    database: Result<Option<State>, String>,
) -> Vec<Part> {
    let dir = &open.dir;
    let p = open.project.as_ref();
    let wrong = |part: &str| -> Vec<String> {
        let of = |file: Option<&str>| match file {
            Some("access.tests.toml") => TESTS,
            Some(f) if f.ends_with(".cedar") => RULES,
            _ => RECORDS,
        };
        let error = open.error.iter().filter(|_| part == RECORDS).cloned();
        let all = p.iter().flat_map(|p| &p.diagnostics);
        let own = all.filter(|d| of(d.file.as_deref()) == part);
        error.chain(own.map(|d| d.message.clone())).collect()
    };
    let has = |kind: &str| p.is_some_and(|p| p.sources.iter().any(|s| s.name.ends_with(kind)));
    let waits = || vec!["It waits for the records and rules to compile".to_string()];

    let records = match has(".cedarschema") {
        false if open.error.is_none() => Part::missing(RECORDS),
        _ => Part::found(RECORDS, wrong(RECORDS)),
    };
    let rules = match has(".cedar") {
        false => Part::missing(RULES),
        true => {
            let mut why = wrong(RULES);
            let proofs = checked.iter().flat_map(|c| c.proofs);
            why.extend(proofs.filter_map(|f| match f.status {
                Status::Refuted => Some(format!("Does not hold: {}", f.title)),
                Status::Unknown => Some(format!("Could not be decided: {}", f.title)),
                Status::Proved | Status::Skipped => None,
            }));
            Part::found(RULES, why)
        }
    };
    let tests = match (&checked, p) {
        _ if !dir.join("access.tests.toml").is_file() => Part::missing(TESTS),
        (Some(c), Some(p)) => Part::found(
            TESTS,
            c.tests.map_or_else(|| vec![why_no_cases(p)], failing),
        ),
        _ => Part::found(TESTS, waits()),
    };
    let d = open.database();
    let own = |folder: &str| db::sql_files(&dir.join(folder).join(db::dialect_dir(d)));
    let schema = open.schema().filter(|_| checked.is_some());
    let migrations = match schema {
        _ if own("migrations").is_empty() => Part::missing("Migrations"),
        None => Part::found("Migrations", waits()),
        Some(s) => Part::found(
            "Migrations",
            match migrations::load(dir, s, d) {
                Err(e) => vec![format!("{e:#}")],
                Ok(m) => (m.left_to_review().into_iter())
                    .chain((!m.up_to_date()).then(|| "The model has changes they lack".into()))
                    .collect(),
            },
        ),
    };
    let by_hand = !own("seeds").is_empty();
    let seeds = match schema {
        _ if !by_hand && seeds::files(dir).is_empty() => Part::missing("Demo data"),
        None => Part::found("Demo data", waits()),
        Some(s) => {
            let seeds::Checked {
                mut problems,
                records,
            } = seeds::check(dir, s);
            if problems.is_empty() && records.is_empty() && !by_hand {
                problems.push("It holds no records".into());
            }
            Part::found("Demo data", problems)
        }
    };
    let database = match database {
        Ok(None) => Part::missing(DATABASE),
        Err(why) => Part::found(DATABASE, vec![why]),
        Ok(Some(s)) => {
            let lacks = |what: &str, of: &[String]| {
                (!of.is_empty()).then(|| format!("It lacks the {what} {}", of.join(", ")))
            };
            let why = (s.stuck.into_iter())
                .chain(lacks("migrations", &s.pending))
                .chain(lacks("seeds", &s.seeds))
                .chain((s.old_seeds).then(|| OLD_SEEDS.into()));
            Part::found(DATABASE, why.collect())
        }
    };
    vec![records, rules, tests, migrations, seeds, database]
}

/// What is wrong with the access tests. Tests that did not run have not
/// passed.
fn failing(run: &Run) -> Vec<String> {
    if run.results.is_empty() && run.listed.is_empty() {
        return vec!["There is no test in access.tests.toml".into()];
    }
    if let Some(e) = &run.sql_error {
        return vec![format!("They did not run in SQL: {e}")];
    }
    match run.failing() {
        0 => Vec::new(),
        1 => vec!["1 test fails".into()],
        n => vec![format!("{n} tests fail")],
    }
}

/// The planned screens, each valid once a browser opened it as every role it
/// is for and found nothing wrong, on the UI's source as it is `now`. One
/// that was fine on an earlier source is stale.
pub fn screens(plan: &Screens, report: &Report, now: Option<&str>) -> Vec<Part> {
    let part = |id: &str, roles: &[String]| {
        let visits: Vec<_> = report.visits.iter().filter(|v| v.screen == id).collect();
        if visits.is_empty() {
            return Part::missing(id);
        }
        let mut why: Vec<String> = (visits.iter())
            .flat_map(|v| v.problems.iter().map(|p| format!("As {}: {p}", v.role)))
            .collect();
        for role in roles {
            let mut of = visits.iter().filter(|v| v.role == *role).peekable();
            if of.peek().is_some() && of.clone().any(|v| !v.path.is_empty()) {
                continue;
            }
            let notes: Vec<&str> = of.flat_map(|v| &v.notes).map(String::as_str).collect();
            why.push(match notes.is_empty() {
                true => format!("Not opened as {role}"),
                false => format!("Not opened as {role}: {}", notes.join("; ")),
            });
        }
        if now.is_none() || report.sources.get(id).map(String::as_str) != now {
            if why.is_empty() {
                let stands = Stands::Stale;
                return Part {
                    stands,
                    ..Part::found(id, why)
                };
            }
            why.push("The UI changed since it was opened".into());
        }
        Part::found(id, why)
    };
    // Whether there is anyone to sign in with is not the UI's to mend.
    let sign_in = report.visits.iter().any(|v| v.screen == SIGN_IN);
    (sign_in.then(|| part(SIGN_IN, &[])).into_iter())
        .chain(plan.screens.iter().map(|s| part(&s.id, &s.roles)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checks;
    use crate::ui::test::Visit;
    use proton_core::sql::Dialect;
    use std::path::{Path, PathBuf};

    fn write(dir: &Path, name: &str, text: &str) {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// The parts of the project in `dir`, as Studio works them out.
    fn parts(dir: &Path, database: Result<Option<State>, String>) -> Vec<Part> {
        let open = Open::new(dir.to_path_buf());
        let p = open.project.as_ref().unwrap();
        let Some(s) = &p.schema else {
            return app(&open, None, database);
        };
        let proofs = checks::prove(s, &p.props).1;
        let tests = (p.suite.clone()).map(|suite| checks::cases(dir, s, suite));
        let checked = Checked {
            proofs: &proofs,
            tests: tests.as_ref(),
        };
        app(&open, Some(checked), database)
    }

    fn stands(parts: &[Part]) -> Vec<Stands> {
        parts.iter().map(|p| p.stands).collect()
    }

    const READ: &str = "permit (principal, action == Action::\"read\", resource is Note) \
        when { resource.owner == principal };";
    const TESTED: &str = "[fixtures]\nShop = [{ id = 1 }]\nHuman = [{ id = 10 }]\n\
        Membership = [{ id = 1, shop = 1, principal = \"human:10\", roles = [\"admin\"] }]\n\
        Note = [{ id = 5, shop = 1, owner = 10, title = \"A\" }]\n\
        [[case]]\ncaller = \"human:10\"\ntenant = 1\nmodel = \"Note\"\nid = 5\naction = \"read\"\n\
        expect = true\n";

    /// A small app with all its parts, but for a database.
    fn whole(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("proton-ready-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let toml = "runtime = \"atom\"\ndatabase = \"sqlite\"\n";
        write(&dir, "proton.toml", toml);
        write(
            &dir,
            "schema/app.cedarschema",
            "@tenant entity Shop { admin: Role };\n\
             entity Note in [Shop] { shop: Shop, owner: Human, title: String };",
        );
        write(&dir, "schema/app.cedar", READ);
        write(&dir, "access.tests.toml", TESTED);
        let schema = proton_core::project::load(&dir).unwrap().schema.unwrap();
        let m = migrations::load(&dir, &schema, Dialect::Sqlite).unwrap();
        m.write(&dir, &schema, "init").unwrap();
        let seed = "[fixtures]\nShop = [{ id = 1, name = \"Acme\", alias = \"acme\" }]\n";
        write(&dir, "seeds/0001_demo.toml", seed);
        dir
    }

    #[test]
    fn an_app_is_ready_once_each_part_is_there_and_holds() {
        use Stands::{Invalid, Missing, Valid};
        let dir = whole("app");
        let all_of = |database| parts(&dir, database);
        let there = || Ok(Some(State::default()));
        let made = all_of(there());
        assert!(all(&made), "{made:?}");
        assert!(!but_the_database(&made));

        // No database, one that lacks something, and one that cannot be read.
        let lacks = State {
            pending: vec!["0002_more.sql".into()],
            ..State::default()
        };
        let old = State {
            old_seeds: true,
            ..State::default()
        };
        for (database, is) in [
            (Ok(None), Missing),
            (Ok(Some(lacks)), Invalid),
            (Ok(Some(old)), Invalid),
            (Err("no Docker".to_string()), Invalid),
        ] {
            let now = all_of(database);
            assert_eq!(now[5].stands, is, "{now:?}");
            assert!(!all(&now) && but_the_database(&now));
        }

        // Each of these breaks one part, and leaves the others.
        let rule = READ.replace("owner == principal", "title == \"A\"");
        let leaks =
            "@never(\"only the owner reads\") permit (principal, action == Action::\"read\", \
             resource is Note) when { resource.owner != principal };";
        for (file, text, part, why) in [
            ("access.tests.toml", "", 2, "There is no test"),
            (
                "access.tests.toml",
                &TESTED.replace("true", "false"),
                2,
                "1 test fails",
            ),
            (
                "access.tests.toml",
                &TESTED.replace("Note = [", "Nothing = ["),
                2,
                "Nothing",
            ),
            ("seeds/0001_demo.toml", "# Nothing yet.\n", 4, "no records"),
            (
                "seeds/0001_demo.toml",
                "[fixtures]\nRocket = [{ id = 1 }]\n",
                4,
                "Rocket",
            ),
        ] {
            let was = std::fs::read_to_string(dir.join(file)).unwrap();
            write(&dir, file, text);
            let now = all_of(there());
            let mut wanted = [Valid; 6];
            wanted[part] = Invalid;
            assert_eq!(stands(&now), wanted, "{text}: {now:?}");
            assert!(now[part].why[0].contains(why), "{:?}", now[part]);
            assert!(!but_the_database(&now));
            write(&dir, file, &was);
        }
        write(&dir, "schema/app.cedar", &rule);
        write(&dir, "access.props.cedar", leaks);
        let now = all_of(there());
        assert_eq!(now[1].stands, Invalid, "{now:?}");
        assert!(now[1].why[0].contains("only the owner reads"), "{now:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_app_that_does_not_run_says_why() {
        let of = |now| {
            let part = runs(&now);
            (part.stands, part.why.join("; "))
        };
        assert_eq!(of(Running::Yes), (Stands::Valid, String::new()));
        assert_eq!(of(Running::Starting).0, Stands::Missing);
        assert_eq!(of(Running::Behind).0, Stands::Invalid);
        let (is, why) = of(Running::Failed("no Docker".into()));
        assert_eq!(is, Stands::Invalid);
        assert!(why.starts_with("no Docker"), "{why}");
    }

    #[test]
    fn migrations_behind_the_model_and_sources_that_do_not_compile_are_not_ready() {
        use Stands::{Invalid, Missing, Valid};
        let dir = whole("behind");
        let schema = std::fs::read_to_string(dir.join("schema/app.cedarschema")).unwrap();
        let more = schema.replace("title: String", "title: String, body?: String");
        write(&dir, "schema/app.cedarschema", &more);
        let now = parts(&dir, Ok(None));
        // The tests run on the tables, which are behind as well.
        assert_eq!(
            stands(&now),
            [Valid, Valid, Invalid, Invalid, Valid, Missing],
            "{now:?}"
        );
        write(&dir, "schema/app.cedarschema", "entity Note {");
        let now = parts(&dir, Ok(None));
        assert_eq!(now[0].stands, Invalid, "{now:?}");
        assert!(now[2..5].iter().all(|p| p.stands == Invalid), "{now:?}");
        for folder in ["schema", "migrations", "seeds"] {
            std::fs::remove_dir_all(dir.join(folder)).unwrap();
        }
        std::fs::remove_file(dir.join("access.tests.toml")).unwrap();
        assert_eq!(stands(&parts(&dir, Ok(None))), [Missing; 6]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_screen_is_ready_once_each_role_opened_it_as_it_is_now() {
        let plan = Screens::parse(
            "[[screen]]\nid = \"notes\"\ntitle = \"Notes\"\nkind = \"list\"\nmodel = \"Note\"\n\
             roles = [\"admin\", \"clerk\"]\n",
        )
        .unwrap();
        let visit = |role: &str| Visit {
            screen: "notes".into(),
            role: role.into(),
            path: "/notes".into(),
            ..Visit::default()
        };
        let report = |visits: Vec<Visit>| Report {
            visits,
            sources: [("notes".to_string(), "one".to_string())].into(),
        };
        let stands = |r: &Report, now| {
            let mut all = screens(&plan, r, now);
            assert_eq!(all.len(), 1);
            let part = all.remove(0);
            (part.stands, part.why.join("; "))
        };
        let both = report(vec![visit("admin"), visit("clerk")]);
        assert_eq!(stands(&both, Some("one")).0, Stands::Valid);
        // The UI changed since, or cannot be read.
        let stale = (Stands::Stale, String::new());
        assert_eq!(stands(&both, Some("two")), stale);
        assert_eq!(stands(&both, None), stale);
        let of = |r: &Report, now| {
            let parts = screens(&plan, r, Some(now));
            (all(&parts), stood(&parts))
        };
        assert_eq!(of(&both, "one"), (true, true));
        assert_eq!(of(&both, "two"), (false, true));
        // Never opened at all.
        let none = Report::default();
        assert_eq!(stands(&none, Some("one")).0, Stands::Missing);
        assert_eq!(of(&none, "one"), (false, false));
        // One role never came, or nobody has it.
        let one = report(vec![visit("admin")]);
        assert_eq!(stands(&one, Some("one")).1, "Not opened as clerk");
        assert_eq!(of(&one, "two"), (false, false));
        let unopened = Visit {
            path: String::new(),
            notes: vec!["no one has the role".into()],
            ..visit("clerk")
        };
        let nobody = report(vec![visit("admin"), unopened]);
        let (is, why) = stands(&nobody, Some("one"));
        assert_eq!(is, Stands::Invalid);
        assert_eq!(why, "Not opened as clerk: no one has the role");
        // Something wrong, for someone it is not for too.
        let leaks = Visit {
            problems: vec!["opens".into()],
            ..visit("guest")
        };
        let wrong = report(vec![visit("admin"), visit("clerk"), leaks]);
        assert_eq!(stands(&wrong, Some("one")).1, "As guest: opens");
        // It stays wrong until it is opened again.
        let (is, why) = stands(&wrong, Some("two"));
        assert_eq!(is, Stands::Invalid);
        assert_eq!(why, "As guest: opens; The UI changed since it was opened");
        assert!(!all(&screens(&Screens::default(), &both, Some("one"))));
    }
}
