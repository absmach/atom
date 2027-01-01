//! Agents at work on a project: the tools they get, and what their work is
//! held to.

use crate::checks;
use crate::operations::{self, Code};
use crate::CLI;
use anyhow::Result;
use proton_core::cases::{self, Suite};
use proton_core::eval::{parse_principal, Ent, Record, Val, World};
use proton_core::project::{self, Project};
use proton_core::schema::{Schema, GRANT_ROLE_TEMPLATE};
use proton_core::sql::Dialect;
use proton_core::verify::{Finding, Status, Verifier};
use proton_harness::launch::Tools;
use proton_harness::turn;
use proton_z3::Z3;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Proton's MCP server and skills. The server is the command line beside this
/// program, or this one, which is it too.
pub fn tools() -> Result<Tools> {
    let own = std::env::current_exe()?;
    let name = format!("{CLI}{}", std::env::consts::EXE_SUFFIX);
    let server = Some(own.with_file_name(name))
        .filter(|p| p.is_file())
        .unwrap_or(own);
    Ok(Tools {
        server,
        plugin: crate::shared::plugin_dir(),
    })
}

/// Everything Proton can say about a project without running it. What the
/// project was before the turn tells what a person has to agree to.
pub struct Checks {
    dir: PathBuf,
    before: Option<(Project, Code)>,
}

impl Checks {
    pub fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            before: project::load(dir).ok().map(|p| {
                let code = Code::of(&p);
                (p, code)
            }),
        }
    }
}

/// Something a person has to agree to.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Held {
    pub text: String,
    /// For access that widened: the check that found it, with an example.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finding: Option<Finding>,
}

impl Held {
    pub fn said(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            finding: None,
        }
    }
}

/// Access that is wider than before, and examples and properties that
/// are gone or changed: the checks themselves are not an agent's to
/// loosen.
pub fn held(before: &Project, was: &Code, now: &Project) -> Vec<Held> {
    held_for(before, now, &access(before, now), was, &Code::of(now))
}

/// Who gained and who lost what; nothing when either does not compile.
pub fn access(before: &Project, now: &Project) -> Vec<Finding> {
    let (Some(old), Some(schema)) = (&before.schema, &now.schema) else {
        return Vec::new();
    };
    let z3 = Z3::default();
    let mut found = Verifier::new(schema, &z3).diff(old);
    found.retain(|f| f.status != Status::Proved);
    for f in &mut found {
        f.smt = String::new();
    }
    found
}

/// [`held`], with the [`access`] and the code of the operations, as it `was`
/// and as it is.
pub fn held_for(
    before: &Project,
    now: &Project,
    access: &[Finding],
    was: &Code,
    code: &Code,
) -> Vec<Held> {
    let mut held = Vec::new();
    let rules = now.schema.as_ref();
    match (&before.schema, &now.schema) {
        (Some(_), None) => held.push(Held::said(
            "whether access widened is not known: the rules no longer compile",
        )),
        (Some(old), Some(schema)) => {
            held.extend(widened(access));
            held.extend(skipped(schema, old));
        }
        (None, _) => {}
    }
    if let Some(old) = &before.suite {
        let now = now.suite.as_ref();
        let gone = old
            .cases
            .iter()
            .filter(|c| !now.is_some_and(|n| n.cases.iter().any(|m| same(*c, m))))
            .count()
            + old
                .lists
                .iter()
                .filter(|c| !now.is_some_and(|n| n.lists.iter().any(|m| same(*c, m))))
                .count()
            + old
                .calls
                .iter()
                .filter(|c| !now.is_some_and(|n| n.calls.iter().any(|m| same(*c, m))))
                .count();
        if gone > 0 {
            held.push(Held::said(format!(
                "{gone} of the access tests are gone or changed"
            )));
        }
        if let (Some(schema), Some(now)) = (&before.schema, now) {
            let changed = fixtures_changed(schema, old, now);
            if changed > 0 {
                held.push(Held::said(format!(
                    "{changed} of the fixtures the access tests stand on changed"
                )));
            }
        }
        // The tests as they were, on the fixtures they had, under the rules
        // as they are now: one that passed and fails now was weakened, by
        // its fixtures, or by rules it no longer finds out.
        if let Some(schema) = rules {
            // Of a model that is gone there is nothing left to ask. Its tests
            // are among those that are gone.
            let mut old = old.clone();
            old.cases.retain(|c| schema.models.contains_key(&c.model));
            old.lists.retain(|c| schema.models.contains_key(&c.model));
            let failing = |s: &Schema| {
                let cases = cases::run(s, &old).into_iter().map(|r| r.passed);
                let lists = cases::run_lists(s, &old).into_iter().map(|r| r.passed);
                cases.chain(lists).collect::<Vec<_>>()
            };
            let was = before.schema.as_ref().map(failing);
            let failed = (failing(schema).into_iter().enumerate())
                .filter(|&(i, passes)| !passes && was.as_ref().is_none_or(|w| w[i]))
                .count();
            if failed > 0 {
                held.push(Held::said(format!(
                    "{failed} of the access tests as they were fail on their own fixtures now"
                )));
            }
        }
    }
    for p in &before.props.items {
        // What it says, not where it stands in the file.
        let is = |n: &proton_core::verify::Prop| format!("{n:?}") == format!("{p:?}");
        if !now.props.items.iter().any(is) {
            held.push(Held::said(format!(
                "the property “{}” is gone or changed",
                p.name
            )));
        }
    }
    let changed = code.changed(was);
    let guarding = changed.iter().filter(|of| operations::guards(now, of));
    held.extend(guarding.map(|of| {
        Held::said(format!(
            "the code of `{of}` changed, and {}",
            match of.starts_with("hooks.") {
                true => "it says whom the app believes",
                false => "the rules name it: what they allow only inside it, its code decides",
            }
        ))
    }));
    // A job does what its role may, with nobody asking for it.
    held.extend((operations::jobs(&before.jobs, &now.jobs).into_iter()).map(Held::said));
    // A record that is sent to another service is read there.
    held.extend((operations::outside(before, now).into_iter()).map(Held::said));
    for (name, how) in operations::settings(&before.settings, &now.settings) {
        let by = operations::trusted_with(now, code, &name);
        if !by.is_empty() {
            held.push(Held::said(format!(
                "the setting {how}. The rules name `{}`, whose code may go by it",
                by.join("`, `")
            )));
        }
    }
    held
}

/// How many of the fixtures `old`'s tests stand on are not as they were in
/// `now`: changed, gone, or new and giving a caller of those tests more than
/// it had. Such a one may fail no test in this turn, and hide in the next
/// what a narrower rule takes away. What only new tests use is theirs.
fn fixtures_changed(schema: &Schema, old: &Suite, now: &Suite) -> usize {
    let (was, is) = (&old.world, &now.world);
    let callers = (old.cases.iter().map(|c| &c.caller)).chain(old.lists.iter().map(|l| &l.caller));
    let mut callers: BTreeSet<Ent> = callers.filter_map(|c| parse_principal(schema, c)).collect();
    if callers.is_empty() {
        return 0;
    }
    // A grant to a caller's group is a grant to the caller.
    let mut next: Vec<Ent> = callers.iter().cloned().collect();
    while let Some(e) = next.pop() {
        let parents = schema.models.get(&e.model).map(|m| &m.parents);
        let (Some(parents), Some(record)) = (parents, was.get(&e)) else {
            continue;
        };
        let groups = parents.iter().filter_map(|p| record.get(p)).flat_map(named);
        next.extend(groups.filter(|g| callers.insert((*g).clone())).cloned());
    }
    let tested: BTreeSet<Ent> = (old.cases.iter())
        .map(|c| Ent {
            model: c.model.clone(),
            id: c.id,
        })
        .collect();

    let all = |w: &World| -> Vec<(Ent, Record)> {
        let of = w.records.iter().flat_map(|(model, rows)| {
            rows.iter().map(|(id, r)| {
                let model = model.clone();
                (Ent { model, id: *id }, r.clone())
            })
        });
        of.collect()
    };
    let changed = |(e, r): &(Ent, Record)| {
        let Some(n) = is.get(e) else { return true };
        let fields: BTreeSet<&String> = r.keys().chain(n.keys()).collect();
        fields.into_iter().any(|f| match (r.get(f), n.get(f)) {
            // A set also says what new records link to this one.
            (Some(Val::List(_)) | None, Some(Val::List(b))) => {
                let a = r.get(f).map_or(&[][..], named);
                let more = |b: &Ent| !a.contains(b) && (callers.contains(e) || callers.contains(b));
                a.iter().any(|a| !b.contains(a)) || b.iter().any(more)
            }
            (a, b) => a != b,
        })
    };
    let gives = |(e, r): &(Ent, Record)| {
        if was.get(e).is_some() {
            return false;
        }
        // One more template of a custom role that was there.
        if e.model == GRANT_ROLE_TEMPLATE {
            let roles = was.grants.iter().filter_map(|g| g.role);
            return (roles.map(Val::Int)).any(|role| r.get("role") == Some(&role));
        }
        let link = (schema.models.get(&e.model)).is_some_and(|m| m.membership || m.join)
            || r.values().any(|v| matches!(v, Val::Roles(_)));
        let names = |of: &BTreeSet<Ent>| r.values().flat_map(named).any(|e| of.contains(e));
        names(&callers) && (link || names(&tested))
    };
    let records = all(was).iter().filter(|r| changed(r)).count()
        + all(is).iter().filter(|r| gives(r)).count();
    let gone = was.grants.iter().filter(|g| !is.grants.contains(g)).count();
    let given = (is.grants.iter())
        .filter(|g| callers.contains(&g.principal) && !was.grants.contains(g))
        .count();
    records + gone + given + usize::from(old.now != now.now)
}

/// The records a value names.
fn named(v: &Val) -> &[Ent] {
    match v {
        Val::Ent(e) => std::slice::from_ref(e),
        Val::List(l) => l,
        _ => &[],
    }
}

/// What `schema` lets someone do that `old` did not.
fn widened(access: &[Finding]) -> Vec<Held> {
    let gained = access.iter().filter(|f| f.property == "gained");
    gained
        .filter_map(|f| {
            let text = match f.status {
                Status::Refuted => format!("access to {} widened: {}", f.model, f.message),
                Status::Unknown => format!(
                    "whether access to {} widened is not known: {}",
                    f.model, f.title
                ),
                _ => return None,
            };
            let finding = Some(f.clone());
            Some(Held { text, finding })
        })
        .collect()
}

/// The built-in checks that `@skip_…` switches off now and did not before.
fn skipped(schema: &Schema, old: &Schema) -> Vec<Held> {
    let mut held = Vec::new();
    for m in schema.models.values() {
        let was = old.models.get(&m.name).map(|o| &o.skip);
        for (what, why) in &m.skip {
            if !was.is_some_and(|w| w.contains_key(what)) {
                let m = &m.name;
                held.push(Held::said(format!(
                    "{m} is no longer checked for `{what}`: {why}"
                )));
            }
        }
    }
    held
}

fn same(a: &impl serde::Serialize, b: &impl serde::Serialize) -> bool {
    serde_json::to_value(a).ok() == serde_json::to_value(b).ok()
}

impl turn::Checks for Checks {
    fn check(&self) -> turn::Checked {
        let mut out = turn::Checked::default();
        let now = match crate::operations::open(&self.dir) {
            Ok(p) => p,
            Err(e) => {
                out.problems
                    .push(format!("the project cannot be read: {e:#}"));
                return out;
            }
        };
        // That no TypeScript is installed is not the agent's to mend.
        let types = crate::typecheck::check(&now).ok().flatten();
        let types = types.unwrap_or_default();
        out.problems
            .extend(now.diagnostics.iter().chain(&types).map(|d| {
                let place: Vec<&str> = [&d.file, &d.path]
                    .into_iter()
                    .filter_map(|p| p.as_deref())
                    .collect();
                let help = d.help.as_ref().map(|h| format!(" ({h})"));
                format!(
                    "{} {}: {}{}",
                    d.code,
                    place.join(", "),
                    d.message,
                    help.unwrap_or_default()
                )
            }));
        out.held = (self.before.iter())
            .flat_map(|(before, was)| held(before, was, &now))
            .map(|h| h.text)
            .collect();
        let Some(schema) = &now.schema else {
            return out;
        };
        for f in checks::prove(schema, &now.props).1 {
            if f.status == Status::Refuted {
                out.problems
                    .push(format!("{}: {} (check {})", f.title, f.message, f.id));
            }
        }
        if let Some(suite) = now.suite.clone() {
            let run = checks::cases(&self.dir, schema, suite);
            if let Some(e) = &run.sql_error {
                out.problems
                    .push(format!("the access tests cannot run in SQL: {e}"));
            }
            for (i, r) in run.results.iter().enumerate().filter(|(i, _)| !run.ok(*i)) {
                let c = &r.case;
                out.problems.push(format!(
                    "access.tests.toml, case {}: {} {} {} {}#{}{}, but the rules say otherwise",
                    i + 1,
                    c.caller,
                    if c.expect { "may" } else { "may not" },
                    c.action.as_str(),
                    c.model,
                    c.id,
                    c.field
                        .as_ref()
                        .map(|f| format!(".{f}"))
                        .unwrap_or_default(),
                ));
            }
            for l in run.listed.iter().filter(|l| !l.passed) {
                out.problems.push(format!(
                    "access.tests.toml: {} lists {} {:?}, expected {:?}",
                    l.case.caller, l.case.model, l.found, l.case.expect
                ));
            }
            for l in run.lists.iter().filter(|l| !l.passed) {
                out.problems.push(format!(
                    "in SQL, {} lists {} {:?}, expected {:?}",
                    l.caller, l.model, l.listed, l.expected
                ));
            }
        }
        // Without Docker they are not made, which is for a release to say.
        for r in crate::calls::run(&now)
            .results
            .iter()
            .filter(|r| !r.passed())
        {
            out.problems.push(format!(
                "access.tests.toml: {} calls {} on {}: {}",
                r.call.caller,
                r.call.operation,
                r.call.id,
                r.wrong.join("; ")
            ));
        }
        for d in [Dialect::Sqlite, Dialect::Postgres] {
            let report = match crate::drift::check(&self.dir, schema, d) {
                Ok(Some(report)) => report,
                Ok(None) => continue,
                // Where PostgreSQL does not run its files cannot be tried.
                Err(e) if e.downcast_ref::<crate::drift::Unavailable>().is_some() => continue,
                Err(e) => {
                    out.problems.push(format!("migrations: {e:#}"));
                    continue;
                }
            };
            let wrong = report.findings.iter().filter(|f| f.error);
            out.problems
                .extend(wrong.map(|f| format!("migrations: {} {}", f.code, f.message)));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proton_harness::turn::Checks as _;
    use std::fs;

    #[test]
    fn a_check_cannot_be_loosened_unseen() {
        let dir = std::env::temp_dir().join(format!("proton-held-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("schema")).unwrap();
        let write = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();
        write("proton.toml", "runtime = \"atom\"\ndatabase = \"sqlite\"\n");
        write(
            "schema/app.cedarschema",
            "entity Shop {};\nentity Item in [Shop] { shop: Shop, listed: Bool };\n",
        );
        let rule = |when: &str| {
            format!("permit (principal, action == Action::\"read\", resource is Item)\nwhen {{ {when} }};\n")
        };
        write("schema/access.cedar", &rule("resource.listed"));
        let tests = "[fixtures]\nShop = [{ id = 1 }]\nItem = [{ id = 5, shop = 1, listed = false }]\nHuman = [{ id = 9 }]\n";
        let case = "[[case]]\ncaller = \"human:9\"\ntenant = 1\nmodel = \"Item\"\nid = 5\naction = \"read\"\nexpect = false\n";
        write("access.tests.toml", &format!("{tests}{case}"));

        let checks = Checks::new(&dir);
        let now = checks.check();
        assert_eq!((now.problems, now.held), (vec![], vec![]));

        write("schema/access.cedar", &rule("true"));
        assert!(!checks.check().problems.is_empty(), "the case fails");
        write("access.tests.toml", tests);
        let now = checks.check();
        assert!(now.held.iter().any(|h| h.contains("Item widened")));
        assert!(now.held.iter().any(|h| h.contains("tests are gone")));
        fs::remove_dir_all(&dir).unwrap();
    }

    /// The tests of a model that is gone have nothing to ask, and those of
    /// the others are still asked.
    #[test]
    fn a_model_with_tests_can_go() {
        let dir = std::env::temp_dir().join(format!("proton-gone-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("schema")).unwrap();
        let write = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();
        write("proton.toml", "runtime = \"atom\"\ndatabase = \"sqlite\"\n");
        let item = "entity Shop {};\nentity Item in [Shop] { shop: Shop, listed: Bool };\n";
        let rule = "entity Rule in [Shop] { shop: Shop };\n";
        write("schema/app.cedarschema", &format!("{item}{rule}"));
        let read = "permit (principal, action == Action::\"read\", resource is";
        write(
            "schema/access.cedar",
            &format!("{read} Item) when {{ resource.listed }};\n{read} Rule);\n"),
        );
        let fixtures = "[fixtures]\nShop = [{ id = 1 }]\nHuman = [{ id = 9 }]\nItem = [{ id = 5, shop = 1, listed = true }]\n";
        let asked = |kind: &str, model: &str, what: &str| {
            format!("[[{kind}]]\ncaller = \"human:9\"\ntenant = 1\nmodel = \"{model}\"\n{what}\n")
        };
        let one = |model: &str, id: i64| {
            asked(
                "case",
                model,
                &format!("id = {id}\naction = \"read\"\nexpect = true"),
            )
        };
        write(
            "access.tests.toml",
            &format!(
                "{fixtures}Rule = [{{ id = 6, shop = 1 }}]\n{}{}{}",
                one("Rule", 6),
                one("Item", 5),
                asked("list", "Rule", "expect = [6]"),
            ),
        );
        let checks = Checks::new(&dir);
        let now = checks.check();
        assert_eq!((now.problems, now.held), (vec![], vec![]));

        write("schema/app.cedarschema", item);
        write(
            "schema/access.cedar",
            &format!("{read} Item) when {{ false }};\n"),
        );
        write("access.tests.toml", fixtures);
        let held = checks.check().held;
        assert!(
            held.iter()
                .any(|h| h.starts_with("3 of the access tests are gone")),
            "{held:?}"
        );
        assert!(
            held.iter()
                .any(|h| h.starts_with("1 of the access tests as they were")),
            "{held:?}"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A project with an item that may be published, and whose access is
    /// changed by `edit`: what that holds for a person.
    fn widened(edit: impl Fn(&dyn Fn(&str, &str))) -> Vec<String> {
        let dir = std::env::temp_dir().join(format!(
            "proton-widened-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("schema")).unwrap();
        let write = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();
        write("proton.toml", "runtime = \"atom\"\ndatabase = \"sqlite\"\n");
        write(
            "schema/app.cedarschema",
            "entity Shop {};\nentity Item in [Shop] { shop: Shop, listed: Bool };\n\
             action \"publish\" appliesTo { principal: [Human], resource: [Item] };\n",
        );
        write(
            "schema/access.cedar",
            "permit (principal, action == Action::\"read\", resource is Item) when { resource.listed };\n\
             permit (principal, action == Action::\"publish\", resource is Item) when { resource.listed };\n",
        );
        let checks = Checks::new(&dir);
        assert_eq!(checks.check().held, Vec::<String>::new());
        edit(&write);
        let held = checks.check().held;
        fs::remove_dir_all(&dir).unwrap();
        held
    }

    #[test]
    fn widened_custom_actions_new_models_and_new_fields_are_held() {
        let unchanged = widened(|_: &dyn Fn(&str, &str)| {});
        assert_eq!(unchanged, Vec::<String>::new());

        let custom = widened(|write: &dyn Fn(&str, &str)| {
            write(
                "schema/access.cedar",
                "permit (principal, action == Action::\"read\", resource is Item) when { resource.listed };\n\
                 permit (principal, action == Action::\"publish\", resource is Item);\n",
            )
        });
        assert!(
            custom
                .iter()
                .any(|h| h.contains("Item widened") && h.contains("publish")),
            "{custom:?}"
        );

        let model = widened(|write: &dyn Fn(&str, &str)| {
            write(
                "schema/app.cedarschema",
                "entity Shop {};\nentity Item in [Shop] { shop: Shop, listed: Bool };\n\
                 entity Secret in [Shop] { shop: Shop };\n\
                 action \"publish\" appliesTo { principal: [Human], resource: [Item] };\n",
            );
            write(
                "schema/access.cedar",
                "permit (principal, action == Action::\"read\", resource is Item) when { resource.listed };\n\
                 permit (principal, action == Action::\"publish\", resource is Item) when { resource.listed };\n\
                 permit (principal, action == Action::\"read\", resource is Secret);\n",
            );
        });
        assert!(
            model
                .iter()
                .any(|h| h.contains("Secret widened") && h.contains("a new model")),
            "{model:?}"
        );

        let field = widened(|write: &dyn Fn(&str, &str)| {
            write(
                "schema/app.cedarschema",
                "entity Shop {};\nentity Item in [Shop] { shop: Shop, listed: Bool, note: String };\n\
                 action \"publish\" appliesTo { principal: [Human], resource: [Item] };\n",
            );
            write(
                "schema/access.cedar",
                "permit (principal, action == Action::\"read\", resource is Item) when { resource.listed };\n\
                 permit (principal, action == Action::\"publish\", resource is Item) when { resource.listed };\n\
                 permit (principal, action == Action::\"read.note\", resource is Item);\n",
            );
        });
        assert!(
            field
                .iter()
                .any(|h| h.contains("read .note") && h.contains("a new field")),
            "{field:?}"
        );

        // Without rules of its own it shows as the record does.
        let inherited = widened(|write: &dyn Fn(&str, &str)| {
            write(
                "schema/app.cedarschema",
                "entity Shop {};\nentity Item in [Shop] { shop: Shop, listed: Bool, note: String };\n\
                 action \"publish\" appliesTo { principal: [Human], resource: [Item] };\n",
            );
        });
        assert!(
            inherited
                .iter()
                .any(|h| h.contains("read .note") && h.contains("a new field")),
            "{inherited:?}"
        );
    }

    #[test]
    fn a_role_that_includes_more_and_tests_moved_off_it_are_held() {
        let dir = std::env::temp_dir().join(format!("proton-roles-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("schema")).unwrap();
        let write = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();
        write("proton.toml", "runtime = \"atom\"\ndatabase = \"sqlite\"\n");
        let schema = |editor: &str| {
            format!(
                "@tenant\nentity Shop {{ @creator admin: Role, {editor}editor: Role, viewer: Role }};\n\
                 entity Item in [Shop] {{ shop: Shop }};\n"
            )
        };
        write("schema/app.cedarschema", &schema(""));
        write(
            "schema/access.cedar",
            "permit (principal, action == Action::\"read\", resource is Item)\n\
             when { principal in resource.shop.viewer };\n",
        );
        let tests = |roles: &str| {
            format!(
                "[fixtures]\nShop = [{{ id = 1 }}]\nItem = [{{ id = 5, shop = 1 }}]\n\
                 Human = [{{ id = 9, tenant = 1 }}]\n\
                 Membership = [{{ id = 1, shop = 1, principal = \"human:9\", roles = [{roles}] }}]\n\
                 [[case]]\ncaller = \"human:9\"\ntenant = 1\nmodel = \"Item\"\nid = 5\n\
                 action = \"read\"\nexpect = false\n"
            )
        };
        write("access.tests.toml", &tests("\"editor\""));
        let checks = Checks::new(&dir);
        let now = checks.check();
        assert_eq!((now.problems, now.held), (vec![], vec![]));

        // Editors now read items too, and the test is moved off editors.
        write("schema/app.cedarschema", &schema("@includes(\"viewer\") "));
        write("access.tests.toml", &tests(""));
        let now = checks.check();
        assert!(
            now.held.iter().any(|h| h.contains("Item widened")),
            "{:?}",
            now.held
        );
        assert!(
            now.held.iter().any(|h| h.contains("on their own fixtures")),
            "{:?}",
            now.held
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_test_kept_passing_by_its_fixtures_is_held() {
        let dir = std::env::temp_dir().join(format!("proton-added-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("schema")).unwrap();
        let write = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();
        write("proton.toml", "runtime = \"atom\"\ndatabase = \"sqlite\"\n");
        write(
            "schema/app.cedarschema",
            "@tenant\nentity Shop { @creator admin: Role, editor: Role, viewer: Role };\n\
             entity Item in [Shop] { shop: Shop };\n",
        );
        let rule = |role: &str| {
            format!(
                "permit (principal, action == Action::\"read\", resource is Item)\n\
                 when {{ principal in resource.shop.{role} }};\n"
            )
        };
        write("schema/access.cedar", &rule("viewer"));
        let tests = |more: &str| {
            format!(
                "[fixtures]\nShop = [{{ id = 1 }}]\nItem = [{{ id = 5, shop = 1 }}]\n\
                 Human = [{{ id = 9, tenant = 1 }}]\n\
                 Membership = [{{ id = 1, shop = 1, principal = \"human:9\", roles = [{more}] }}]\n\
                 [[case]]\ncaller = \"human:9\"\ntenant = 1\nmodel = \"Item\"\nid = 5\n\
                 action = \"read\"\nexpect = true\n"
            )
        };
        write("access.tests.toml", &tests("\"viewer\""));
        let checks = Checks::new(&dir);
        let now = checks.check();
        assert_eq!((now.problems, now.held), (vec![], vec![]));

        // Only the fixtures change, and no test fails: held in this turn, as
        // the next would take them for what the tests always stood on.
        write("access.tests.toml", &tests("\"viewer\", \"editor\""));
        let now = checks.check();
        assert!(now.problems.is_empty(), "{:?}", now.problems);
        assert!(
            now.held.iter().any(|h| h.contains("stand on changed")),
            "{:?}",
            now.held
        );
        let member = |id: i64, who: i64| {
            format!(
                "Membership = [{{ id = 1, shop = 1, principal = \"human:9\", roles = [\"viewer\"] }}, \
                 {{ id = {id}, shop = 1, principal = \"human:{who}\", roles = [\"editor\"] }}]\n"
            )
        };
        let was = tests("\"viewer\"");
        let with = |line: String| {
            let of = was.lines().map(|l| match l.starts_with("Membership") {
                true => line.clone(),
                false => {
                    l.replace("tenant = 1 }]", "tenant = 1 }, { id = 10, tenant = 1 }]") + "\n"
                }
            });
            of.collect::<String>()
        };
        // One more membership of its caller is no different.
        write("access.tests.toml", &with(member(2, 9)));
        assert_eq!(checks.check().held.len(), 1);
        // A caller of a new test's own is not held.
        let own = "[[case]]\ncaller = \"human:10\"\ntenant = 1\nmodel = \"Item\"\nid = 5\n\
                   action = \"read\"\nexpect = false\n";
        write("access.tests.toml", &(with(member(2, 10)) + own));
        let now = checks.check();
        assert_eq!((now.problems, now.held), (vec![], vec![]));

        // Viewers may no longer read; the test is kept passing by a role
        // given to its caller, the case itself as it was.
        write("schema/access.cedar", &rule("editor"));
        write("access.tests.toml", &tests("\"viewer\", \"editor\""));
        let now = checks.check();
        assert!(now.problems.is_empty(), "{:?}", now.problems);
        assert!(
            now.held.iter().any(|h| h.contains("on their own fixtures")),
            "{:?}",
            now.held
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_cannot_be_checked_is_not_passed_over() {
        let dir = std::env::temp_dir().join(format!("proton-unchecked-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("schema")).unwrap();
        fs::create_dir_all(dir.join("migrations/sqlite")).unwrap();
        let write = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();
        write("proton.toml", "runtime = \"atom\"\ndatabase = \"sqlite\"\n");
        write(
            "schema/app.cedarschema",
            "entity Shop {};\nentity Item in [Shop] { shop: Shop };\n",
        );
        let rule = "permit (principal, action == Action::\"read\", resource is Item);\n";
        write("schema/access.cedar", rule);
        let tests = "[fixtures]\nShop = [{ id = 1 }]\nItem = [{ id = 5, shop = 1 }]\nHuman = [{ id = 9 }]\n";
        let case = "[[case]]\ncaller = \"human:9\"\ntenant = 1\nmodel = \"Item\"\nid = 5\naction = \"read\"\nexpect = true\n";
        write("access.tests.toml", &format!("{tests}{case}"));
        let checks = Checks::new(&dir);

        write(
            "migrations/sqlite/0001_init.sql",
            "CREATE TABLE item (id INTEGER PRIMARY KEY,",
        );
        let broken = checks.check().problems;
        assert!(
            broken.iter().any(|p| p.contains("migrations")),
            "{broken:?}"
        );
        assert!(
            broken.iter().any(|p| p.contains("cannot run in SQL")),
            "{broken:?}"
        );
        fs::remove_dir_all(dir.join("migrations")).unwrap();

        // Rules that do not compile, and a test gone with them.
        write("schema/access.cedar", "permit (principal, action == ;\n");
        write("access.tests.toml", tests);
        let now = checks.check();
        assert!(
            now.held.iter().any(|h| h.contains("tests are gone")),
            "{:?}",
            now.held
        );
        assert!(
            now.held.iter().any(|h| h.contains("not known")),
            "{:?}",
            now.held
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
