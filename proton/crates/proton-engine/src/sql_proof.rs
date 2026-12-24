//! That the SQL is the rule: for every record and request, the condition Atom
//! puts in its queries is true exactly where the rule allows.
//!
//! The condition is read back as a formula ([`crate::sql_read`]), and the solver
//! looks for a record and a request on which that and the rule's
//! ([`Encoder::allowed`], what the other proofs are about) differ.
//!
//! What it goes by: a caller who is not admitted to the tenant never gets to
//! the SQL (`AccessContext::admitted`), a grant lookup finds what the rule calls
//! a grant, and the keys and limits of the tables hold. The fuzzer tests the
//! lookups, and the faster ways to run a list.

use crate::sql_read::read;
use proton_core::policy::{context_key, platform_key, Action, FieldAction, Pred, Target};
use proton_core::schema::{Model, Scope};
use proton_core::smt::{target_label, Encoder, Roles, SatResult, SmtVal};
use proton_core::sql::{filter_apart, Dialect};
use proton_core::verify::{side_by_side, Counterexample, Finding, Status, Verifier};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

type Read<T> = Result<T, String>;

/// How the SQL and the rule differ.
struct Differ {
    /// The SQL allows what the rule does not, or the other way round.
    allows: bool,
    sql: String,
    script: String,
    example: Option<Counterexample>,
}

/// What a rule reads of the request before the SQL is written.
fn asked(p: &Pred, out: &mut Vec<Pred>) {
    match p {
        Pred::And { args } | Pred::Or { args } => args.iter().for_each(|a| asked(a, out)),
        Pred::Not { arg } => asked(arg, out),
        Pred::HasRole { .. } | Pred::PlatformRole { .. } | Pred::Context { .. }
            if !out.contains(p) =>
        {
            out.push(p.clone())
        }
        _ => {}
    }
}

/// The SQL of one rule in one dialect, against the rule.
struct Check<'v, 'a> {
    v: &'v Verifier<'a>,
    m: &'a Model,
    target: &'v Target,
    d: Dialect,
}

impl Check<'_, '_> {
    /// What the rule reads of the request.
    fn tests(&self) -> Vec<Pred> {
        let m = self.m;
        let own = match self.target {
            Target::Action(a) => m.access.action(*a),
            Target::Custom(n) => m.access.custom(n),
            Target::Field(f, fa) => m.access.field(f, *fa),
        };
        let base = match self.target {
            Target::Field(_, fa) => m.access.action(fa.as_action()),
            _ => None,
        };
        let mut tests = Vec::new();
        for r in own.into_iter().chain(base) {
            (r.allow.iter().chain(&r.deny)).for_each(|p| asked(p, &mut tests));
        }
        tests
    }

    /// Why this rule is left to `proton fuzz`, if it is.
    fn only_tested(&self) -> Option<String> {
        let tests = self.tests();
        let like = |p: &Pred| matches!(p, Pred::Context { like: true, .. });
        if tests.iter().any(like) {
            return Some("it matches a request attribute with a pattern".into());
        }
        // Every set of them is a proof of its own.
        (tests.len() > 10).then(|| format!("it tells {} roles and attributes apart", tests.len()))
    }

    /// Each SQL that the sets of roles the rule tells apart give, with those
    /// sets: how many there are, and where one and the rule differ. `edit` is
    /// what a test does to the SQL.
    fn run(&self, edit: &dyn Fn(String) -> String) -> Read<(usize, Option<Differ>)> {
        let tests = self.tests();
        let mut of: BTreeMap<_, Vec<u32>> = BTreeMap::new();
        'sets: for bits in 0..1u32 << tests.len() {
            let mut held = BTreeSet::new();
            for p in
                (tests.iter().enumerate()).filter_map(|(i, p)| (bits >> i & 1 == 1).then_some(p))
            {
                let key = match p {
                    Pred::HasRole { role } => role.clone(),
                    Pred::PlatformRole { role } => platform_key(role),
                    Pred::Context { name, value, .. } => {
                        let others = context_key(name, "");
                        // No request gives an attribute two values.
                        if held.iter().any(|k: &String| k.starts_with(&others)) {
                            continue 'sets;
                        }
                        context_key(name, value)
                    }
                    _ => continue,
                };
                held.insert(key);
            }
            let (schema, m) = (self.v.schema, self.m);
            let made = filter_apart(schema, &m.name, self.target, &held, self.d);
            of.entry(made.ok_or("no rule")?).or_default().push(bits);
        }
        let mut compared = 0;
        for ((sql, grants), sets) in of {
            match self.with(edit(sql), grants, &tests, &sets)? {
                None => {}
                Some(None) => compared += 1,
                Some(Some(differ)) => return Ok((compared, Some(differ))),
            }
        }
        Ok((compared, None))
    }

    /// The SQL that each of `sets` of the `tests` gives: `None` where no
    /// request has one of them, else how it and the rule differ, if they do.
    fn with(
        &self,
        sql: String,
        grants: Vec<Vec<String>>,
        tests: &[Pred],
        sets: &[u32],
    ) -> Read<Option<Option<Differ>>> {
        let (schema, m) = (self.v.schema, self.m);
        let mut enc = Encoder::new(schema);
        let root = enc.root(&m.name, "r");
        let read = read(schema, m, &root, &mut enc, &sql, grants, self.d)?;
        let mut rule = match self.target {
            // Only what is read is masked: the record's own rule came first.
            Target::Field(f, fa @ FieldAction::Read) => {
                let rule = m.access.field(f, *fa).ok_or("no rule")?;
                enc.rule(schema, &root, rule, Roles::Held)
            }
            target => enc.allowed(schema, &root, target, Roles::Held),
        };
        if let Some(mark) = &read.deleted {
            rule = format!("(and {rule} (not {mark}))");
        }
        // A time is in seconds: past this no year has a name.
        let mut given = vec!["(<= (- 9007199254740992) |now| 9007199254740992)".to_string()];
        if m.scope != Scope::Global {
            given.push(enc.admitted(schema));
        }
        let tests: Vec<String> = (tests.iter())
            .map(|p| enc.pred(schema, &root, p, Roles::Held))
            .collect();
        let one = |bits: &u32| {
            let says = tests.iter().enumerate().map(|(i, p)| match bits >> i & 1 {
                1 => p.clone(),
                _ => format!("(not {p})"),
            });
            format!("(and true {})", says.collect::<Vec<_>>().join(" "))
        };
        let any: Vec<String> = sets.iter().map(one).collect();
        given.push(format!("(or false {})", any.join(" ")));
        let says = enc.flag("the SQL allows");
        given.push(format!("(= {says} {})", read.holds));
        let given = format!("(and {})", given.join(" "));
        // What no request can be proves nothing: a role without one it includes.
        let gave_up = |why| format!("the solver gave up: {why}");
        match self.v.solver.check(&enc.script(&given)) {
            SatResult::Unsat => return Ok(None),
            SatResult::Unknown(why) => return Err(gave_up(why)),
            SatResult::Sat(_) => {}
        }
        let script = enc.script(&format!("(and {given} (not (= {says} {rule})))"));
        let found = match self.v.solver.check(&script) {
            SatResult::Unsat => return Ok(Some(None)),
            SatResult::Unknown(why) => return Err(gave_up(why)),
            SatResult::Sat(found) => found,
        };
        let allows = matches!(found.get("the SQL allows"), Some(SmtVal::Bool(true)));
        let masks = matches!(self.target, Target::Field(_, FieldAction::Read));
        Ok(Some(Some(Differ {
            allows,
            sql,
            script,
            example: (!masks).then(|| self.v.example(&enc, &found, self.target, !allows)),
        })))
    }
}

/// What the rules of `m` say something about.
fn targets(m: &Model) -> Vec<Target> {
    let mut out: Vec<Target> = (Action::ALL.into_iter())
        .filter(|a| m.access.action(*a).is_some())
        .map(Target::Action)
        .collect();
    out.extend(m.actions.iter().cloned().map(Target::Custom));
    for (f, rules) in &m.access.fields {
        out.extend(rules.keys().map(|fa| Target::Field(f.clone(), *fa)));
    }
    out
}

/// One finding for each model with rules: that the SQL of all of them, on
/// PostgreSQL and SQLite, is the rule.
pub fn findings(v: &Verifier) -> Vec<Finding> {
    side_by_side(v.models().collect(), |m| {
        let start = Instant::now();
        let mut finding = Finding {
            id: format!("builtin.sql_is_the_rule.{}", m.name),
            group: "builtin".into(),
            property: "sql_is_the_rule".into(),
            model: m.name.clone(),
            title: format!("the SQL for {} allows what its rules allow", m.name),
            status: Status::Proved,
            message: String::new(),
            counterexample: None,
            smt: String::new(),
            millis: 0,
        };
        if let Some(reason) = m.skip.get(&finding.property) {
            finding.status = Status::Skipped;
            finding.message = format!("skipped: {reason}");
            return finding;
        }
        let (targets, mut compared) = (targets(m), 0);
        let mut tested = Vec::new();
        for (target, d) in
            (targets.iter()).flat_map(|t| [Dialect::Postgres, Dialect::Sqlite].map(|d| (t, d)))
        {
            let on = format!("{} on {d:?}", target_label(target));
            let check = Check { v, m, target, d };
            if let Some(why) = check.only_tested() {
                let what = format!("{}: {why}", target_label(target));
                if !tested.contains(&what) {
                    tested.push(what);
                }
                continue;
            }
            match check.run(&|sql| sql) {
                Ok((n, None)) if n > 0 => compared += n,
                Ok((_, None)) => {
                    finding.status = Status::Unknown;
                    finding.message = format!("{on}: no request was compared");
                }
                Ok((_, Some(differ))) => {
                    finding.status = Status::Refuted;
                    let (sql, rule) = match differ.allows {
                        true => ("allows", "does not"),
                        false => ("does not allow", "does"),
                    };
                    finding.message =
                        format!("{on}: the SQL {sql} what the rule {rule}\n{}", differ.sql);
                    (finding.smt, finding.counterexample) = (differ.script, differ.example);
                    break;
                }
                Err(why) => {
                    finding.status = Status::Unknown;
                    finding.message = format!("{on}: not proved, {why}");
                }
            }
        }
        if finding.status == Status::Proved {
            let proved = targets.len() - tested.len();
            finding.message = format!("{proved} rules, {compared} statements");
            if !tested.is_empty() {
                finding.status = Status::Skipped;
                finding.message += &format!(
                    " proved; left to the tests of `proton fuzz`: {}",
                    tested.join("; ")
                );
            }
        }
        finding.millis = start.elapsed().as_millis() as u64;
        finding
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODELS: &str = r#"
        @tenant entity Org { name: String, admin: Role, editor: Role };
        entity User;
        entity Folder in [Org] { org: Org, owner?: User };
        entity State enum ["draft", "done"];
        entity Doc in [Folder] {
          org: Org, folder?: Folder, owner: User, size: Long, room?: Long,
          open: Bool, state: State, name: String, readers: Set<User>,
        };"#;
    const RULES: &str = r#"
        permit (principal, action == Action::"read", resource is Doc)
        when { principal in resource.org.editor || resource.readers.contains(principal) ||
          (resource has folder && resource.folder has owner && resource.folder.owner == principal) };
        forbid (principal, action == Action::"read", resource is Doc)
        when { resource has room && resource.room < 10 && resource.state == State::"draft" }
        unless { resource.owner == principal };
        permit (principal, action == Action::"update", resource is Doc)
        when { resource has room && resource.size + 5 <= resource.room && (resource.open || resource.name == "a") };
        permit (principal, action == Action::"read.name", resource is Doc)
        when { principal in resource.org.admin };"#;

    /// The SQL of `Doc`'s rules after `edit`: the rules it differs from, and
    /// whether it allows more than they do.
    fn differs(edit: &dyn Fn(String) -> String) -> Read<Vec<(String, bool)>> {
        let of = |name: &str, text: &str| proton_core::Source {
            name: name.into(),
            text: text.into(),
        };
        let c = proton_core::schema::compile(&[
            of("schema/app.cedarschema", MODELS),
            of("schema/app.cedar", RULES),
        ]);
        let schema = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        let z = proton_z3::Z3::default();
        let v = Verifier::new(&schema, &z);
        let m = &schema.models["Doc"];
        let mut out = Vec::new();
        for target in targets(m) {
            for d in [Dialect::Postgres, Dialect::Sqlite] {
                let check = Check {
                    v: &v,
                    m,
                    target: &target,
                    d,
                };
                let (compared, differ) = check.run(edit)?;
                assert!(compared > 0 || differ.is_some());
                if let Some(differ) = differ {
                    // The evaluator and Cedar say of the example what the
                    // solver said of the rule.
                    let example = differ.example.expect("no field is masked wrongly");
                    assert!(example.replay_agrees && example.cedar_agrees);
                    out.push((target_label(&target), differ.allows));
                }
            }
        }
        out.dedup();
        Ok(out)
    }

    #[test]
    fn the_sql_is_the_rule() {
        assert_eq!(differs(&|sql| sql), Ok(vec![]));
    }

    /// The finding for a `Line` whose `publish` rule holds `when` this.
    fn publishing(when: &str) -> Finding {
        publishing_on("", when)
    }

    fn publishing_on(annotation: &str, when: &str) -> Finding {
        let roles: String = (0..10).map(|i| format!(", r{i}: Role")).collect();
        let models = r#"
            @tenant entity Org { name: String ROLES };
            entity User;
            NOTE entity Line in [Org] { org: Org, a: Bool, b: Bool, @type("json") more?: String };
            action "publish" appliesTo { principal: [User], resource: [Line], context: { topic: String } };"#
            .replace(" ROLES", &roles)
            .replace("NOTE", annotation);
        let rules = format!(
            "permit (principal, action == Action::\"publish\", resource is Line) when {{ {when} }};"
        );
        let of = |name: &str, text: &str| proton_core::Source {
            name: name.into(),
            text: text.into(),
        };
        let c = proton_core::schema::compile(&[
            of("schema/app.cedarschema", &models),
            of("schema/app.cedar", &rules),
        ]);
        let schema = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        let z = proton_z3::Z3::default();
        let mut found = findings(&Verifier::new(&schema, &z));
        found.retain(|f| f.model == "Line");
        found.remove(0)
    }

    /// An attribute of a request has one value.
    #[test]
    fn a_request_attribute_is_not_two_things_at_once() {
        let f = publishing(
            r#"(context.topic == "x" && resource.a) || (context.topic == "y" && resource.b)"#,
        );
        assert_eq!(f.status, Status::Proved, "{}", f.message);
    }

    /// Sets of roles that give the same SQL are one question: here two of
    /// 1,024, in each dialect.
    #[test]
    fn many_roles_that_give_the_same_are_one_question() {
        let roles: Vec<String> = (0..10)
            .map(|i| format!("principal in resource.org.r{i}"))
            .collect();
        let f = publishing(&roles.join(" || "));
        assert_eq!(f.status, Status::Proved, "{}", f.message);
        assert_eq!(f.message, "1 rules, 4 statements");
    }

    /// Whether there is JSON is known, and nothing more of it.
    #[test]
    fn json_may_be_there() {
        let f = publishing("resource has more");
        assert_eq!(f.status, Status::Proved, "{}", f.message);
        let f = publishing(r#"resource has more && resource.more == "x""#);
        assert_eq!(f.status, Status::Unknown, "{}", f.message);
    }

    #[test]
    fn a_model_may_leave_it_out() {
        let f = publishing_on(
            r#"@skip_sql_is_the_rule("why")"#,
            r#"resource has more && resource.more == "x""#,
        );
        assert_eq!(
            (f.status, f.message.as_str()),
            (Status::Skipped, "skipped: why")
        );
    }

    /// What is only tested is said so, and is no fault of the app's.
    #[test]
    fn what_is_only_tested_is_skipped() {
        let f = publishing(r#"context.topic like "x/*" && resource.a"#);
        assert_eq!(f.status, Status::Skipped, "{}", f.message);
        assert!(f.message.contains("proton fuzz"), "{}", f.message);
    }

    /// What a mistake in the generator would write is found, and whether it
    /// gives access or takes it.
    #[test]
    fn broken_sql_is_found() {
        let both = [("read", true), ("update", true)];
        type Broken<'a> = (&'a [(&'a str, &'a str)], &'a [(&'a str, bool)]);
        let broken: [Broken; 5] = [
            // No tenant guard.
            (&[(r#"t."org_id" = :tenant"#, "1 = 1")], &both),
            // No test for a value: `NOT (NULL)` is not true.
            (
                &[
                    (r#"(t."room" IS NOT NULL) AND "#, ""),
                    (r#"t."room" IS NOT NULL AND "#, ""),
                ],
                &[("read", false)],
            ),
            // No parentheses around an `OR`.
            (
                &[
                    (r#" AND ((t."open""#, r#" AND (t."open""#),
                    ("'a')))", "'a'))"),
                ],
                &[("update", true)],
            ),
            // One off at the limit.
            (&[(" <= ", " < ")], &[("update", false)]),
            // An `unless` left out.
            (
                &[(
                    r#" AND (NOT ('user' = :caller_kind AND t."owner_id" = :caller))"#,
                    "",
                )],
                &[("read", false)],
            ),
        ];
        for (edits, want) in broken {
            let edit = |sql: String| edits.iter().fold(sql, |sql, (a, b)| sql.replace(a, b));
            let found = differs(&edit).unwrap();
            let found: Vec<_> = found.iter().map(|(t, more)| (t.as_str(), *more)).collect();
            assert_eq!(found, want, "{edits:?}");
        }
    }

    /// What the reader does not know is not taken for proved.
    #[test]
    fn sql_it_cannot_read_is_not_proved() {
        for (a, b) in [
            (r#"t."size""#, r#"abs(t."size")"#),
            (
                r#"a1."user_id" = :caller)"#,
                r#"a1."user_id" = :caller LIMIT 0)"#,
            ),
            (
                r#"FROM "folder" a3"#,
                r#"FROM "folder" a3 JOIN "org" o ON true"#,
            ),
            (r#"t."room" < 10"#, r#"t."room" < 10 COLLATE x"#),
        ] {
            let why = differs(&|sql| sql.replace(a, b)).unwrap_err();
            assert!(!why.is_empty(), "{b}");
        }
        let why = differs(&|sql| format!("{sql} OR 1 = 1) OR (1 = 1")).unwrap_err();
        assert!(why.contains("after the condition"), "{why}");
    }
}
