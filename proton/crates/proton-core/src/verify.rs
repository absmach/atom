//! Verification: built-in properties, declared properties, the access
//! matrix and semantic diff. Each check is one SMT query; every refutation is
//! decoded into records and replayed through the evaluator.

use crate::cedar::{CedarDecision, Engine};
use crate::diag::Diagnostic;
use crate::eval::{Decision, Ent, Evaluator, Request, Val, World};
use crate::policy::{self, fold_roles, Action, FieldAction, Op, Path, Pred, Target, Term};
use crate::schema::{FieldType, Model, Schema};
use crate::smt::{
    identity_fields, target_label, Decoded, Encoder, Roles, SatResult, SmtVal, Solver,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;
use std::sync::OnceLock;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Proved,
    Refuted,
    Unknown,
    Skipped,
}

#[derive(Clone, Debug, Serialize)]
pub struct Finding {
    pub id: String,
    /// `builtin`, `property` or `diff`.
    pub group: String,
    pub property: String,
    pub model: String,
    pub title: String,
    pub status: Status,
    pub message: String,
    pub counterexample: Option<Counterexample>,
    pub smt: String,
    pub millis: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Counterexample {
    pub decoded: Decoded,
    pub steps: Vec<Replay>,
    /// True when the evaluator reaches the same decisions as the solver.
    pub replay_agrees: bool,
    /// True when Cedar's authorizer reaches the same decisions as the solver.
    pub cedar_agrees: bool,
    /// True when the generated SQL does, run on the example by a runtime
    /// that can (the CLI's SQLite sandbox); None when not run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sql_agrees: Option<bool>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Replay {
    pub label: String,
    pub expected: bool,
    pub decision: Decision,
    /// The same request decided by Cedar's authorizer.
    pub cedar: Option<CedarDecision>,
    /// The same request decided by the generated SQL, when run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sql: Option<bool>,
    /// What was asked, for replaying it elsewhere: the record and the target,
    /// on the records after the write, with the subset of roles, against the
    /// old schema.
    #[serde(skip)]
    pub record: Ent,
    #[serde(skip)]
    pub target: Target,
    #[serde(skip)]
    pub after: bool,
    #[serde(skip)]
    pub subset: bool,
    #[serde(skip)]
    pub schema_old: bool,
    /// About the record that the write makes, among the records before it.
    #[serde(skip)]
    pub made: bool,
}

/// A record of the app's own that says who is in a set or in a group: the
/// fields that name the one and the other.
struct Link<'a> {
    by: &'a Model,
    who: &'a str,
    of: &'a str,
}

/// A write that may put the caller in a group: its record as it was and as it
/// is left have to pass `was` and `left`, and it is no gain where `had` holds.
struct Joining {
    field: String,
    target: Target,
    was: Option<Pred>,
    left: Option<Pred>,
    had: Vec<Pred>,
    group: String,
    fix: String,
}

/// A decision the solver claims holds in its model; checked by replay.
#[derive(Clone)]
struct Claim {
    label: String,
    after: bool,
    subset: bool,
    target: Target,
    expect: bool,
    schema_old: bool,
    /// The references that lead from the record to the one it is about.
    on: Vec<String>,
    /// About the record that the write makes.
    made: bool,
}

struct Query {
    id: String,
    group: &'static str,
    property: String,
    model: String,
    title: String,
    /// When true the property holds if the goal is unsatisfiable.
    holds_if_unsat: bool,
    pass_msg: String,
    fail_msg: String,
    claims: Vec<Claim>,
    script: String,
    enc: Encoder,
    ns: Roles,
}

pub struct Verifier<'a> {
    pub schema: &'a Schema,
    pub solver: &'a dyn Solver,
    /// Cedar on the schema, which takes longer to set up than to ask.
    cedar: OnceLock<Option<Engine>>,
}

impl<'a> Verifier<'a> {
    pub fn new(schema: &'a Schema, solver: &'a dyn Solver) -> Self {
        Verifier {
            schema,
            solver,
            cedar: OnceLock::new(),
        }
    }

    /// Each query through the solver, a few at once, in their order; a
    /// finding already made (a check skipped) as it is.
    fn run_all(&self, queries: Vec<Result<Query, Finding>>, old: Option<&Schema>) -> Vec<Finding> {
        side_by_side(queries, |q| q.map_or_else(|f| f, |q| self.run(q, old)))
    }

    fn run(&self, q: Query, old: Option<&Schema>) -> Finding {
        let start = Instant::now();
        let res = self.solver.check(&q.script);
        let millis = start.elapsed().as_millis() as u64;
        let (status, message, counterexample) = match res {
            SatResult::Unsat if q.holds_if_unsat => (Status::Proved, q.pass_msg, None),
            SatResult::Unsat => (Status::Refuted, q.fail_msg, None),
            SatResult::Sat(model) => {
                let decoded = q.enc.decode(self.schema, &model, q.ns);
                let cx = self.replay(decoded, &q.claims, old);
                if q.holds_if_unsat {
                    (Status::Refuted, q.fail_msg, Some(cx))
                } else {
                    (Status::Proved, q.pass_msg, Some(cx))
                }
            }
            SatResult::Unknown(why) => (Status::Unknown, format!("solver gave up: {why}"), None),
        };
        Finding {
            id: q.id,
            group: q.group.to_string(),
            property: q.property,
            model: q.model,
            title: q.title,
            status,
            message,
            counterexample,
            smt: q.script,
            millis,
        }
    }

    fn replay(&self, decoded: Decoded, claims: &[Claim], old: Option<&Schema>) -> Counterexample {
        let mut steps = Vec::new();
        let with_made = decoded.made.as_ref().map(|(e, record)| {
            let mut w = decoded.world.clone();
            w.add(e, record);
            w
        });
        for c in claims {
            let made = decoded.made.as_ref().filter(|_| c.made);
            let rec = made.map(|(e, _)| e).or(decoded.record.as_ref()).cloned();
            let world: &World = if let (Some(w), true) = (&with_made, c.made) {
                w
            } else if c.after {
                decoded.after.as_ref().unwrap_or(&decoded.world)
            } else {
                &decoded.world
            };
            let Some(rec) = rec.clone() else { continue };
            let on = c.on.iter().try_fold(rec, |at, f| {
                let to = &self.schema.models.get(&at.model)?.fields.get(f)?.ty;
                match (to, world.get(&at)?.get(f)?) {
                    (FieldType::Ref { target }, Val::Int(id)) => Some(Ent {
                        model: target.clone(),
                        id: *id,
                    }),
                    _ => None,
                }
            });
            let Some(rec) = &on else { continue };
            let req: &Request = if c.subset {
                &decoded.req2
            } else {
                &decoded.req
            };
            let schema = if c.schema_old {
                old.unwrap_or(self.schema)
            } else {
                self.schema
            };
            if !schema.models.contains_key(&rec.model) {
                continue;
            }
            let ev = Evaluator::new(schema, world, req);
            let decision = ev.decide_target(&rec.model, &c.target, rec.id);
            let older;
            let engine = match c.schema_old {
                true => {
                    older = Engine::new(schema).ok();
                    &older
                }
                false => self.cedar.get_or_init(|| Engine::new(schema).ok()),
            };
            let cedar = (engine.as_ref()).map(|e| e.decide(schema, world, req, rec, &c.target));
            steps.push(Replay {
                label: c.label.clone(),
                expected: c.expect,
                decision,
                cedar,
                sql: None,
                record: rec.clone(),
                target: c.target.clone(),
                after: c.after,
                subset: c.subset,
                schema_old: c.schema_old,
                made: c.made,
            });
        }
        let replay_agrees = steps.iter().all(|s| s.decision.allowed == s.expected);
        let cedar_agrees = steps
            .iter()
            .all(|s| s.cedar.as_ref().is_some_and(|c| c.allowed == s.expected));
        Counterexample {
            decoded,
            steps,
            replay_agrees,
            cedar_agrees,
            sql_agrees: None,
        }
    }

    /// What the solver found for a formula of `enc` that is no check of this
    /// module, as an example: the records, and `target` decided on them.
    pub fn example(
        &self,
        enc: &Encoder,
        found: &BTreeMap<String, SmtVal>,
        target: &Target,
        expect: bool,
    ) -> Counterexample {
        let decoded = enc.decode(self.schema, found, Roles::Held);
        let claim = claim(&target_label(target), target.clone(), expect);
        self.replay(decoded, &[claim], None)
    }

    pub fn models(&self) -> impl Iterator<Item = &'a Model> {
        self.schema.models.values().filter(|m| !m.access.is_empty())
    }

    fn actions(m: &Model) -> Vec<Action> {
        Action::ALL
            .into_iter()
            .filter(|a| m.access.action(*a).is_some())
            .collect()
    }

    /// All built-in properties for every model with access rules.
    pub fn builtins(&self) -> Vec<Finding> {
        let mut out = Vec::new();
        for m in self.models() {
            // Skipped for the model, or for the field a check is about
            // (`builtin.no_self_grant.Alarm.assignee.read`: `assignee`).
            let skip = |q: &Query| {
                let field = q.id.split('.').nth(3).unwrap_or_default();
                m.skip
                    .get(&q.property)
                    .or_else(|| m.skip.get(&format!("{}.{field}", q.property)))
                    .cloned()
            };
            let push = |q: Query, out: &mut Vec<Result<Query, Finding>>| {
                if let Some(reason) = skip(&q) {
                    out.push(Err(Finding {
                        id: q.id,
                        group: "builtin".into(),
                        property: q.property,
                        model: q.model,
                        title: q.title,
                        status: Status::Skipped,
                        message: format!("skipped: {reason}"),
                        counterexample: None,
                        smt: String::new(),
                        millis: 0,
                    }));
                } else {
                    out.push(Ok(q));
                }
            };
            for q in self.writes_imply_reads(m) {
                push(q, &mut out);
            }
            for q in self.open_to_members(m) {
                push(q, &mut out);
            }
            for q in self.no_self_grant(m) {
                push(q, &mut out);
            }
            for q in self.no_gain_elsewhere(m) {
                push(q, &mut out);
            }
            for q in self.no_gain_by_linking(m) {
                push(q, &mut out);
            }
            for q in self.no_joining(m) {
                push(q, &mut out);
            }
            for q in self.no_dead_rules(m) {
                push(q, &mut out);
            }
            for q in self.no_hidden_read(m) {
                push(q, &mut out);
            }
        }
        self.run_all(out, None)
    }

    fn writes_imply_reads(&self, m: &Model) -> Vec<Query> {
        let mut out = Vec::new();
        if m.access.action(Action::Read).is_none() {
            return out;
        }
        for a in [Action::Update, Action::Delete] {
            if m.access.action(a).is_none() {
                continue;
            }
            out.extend(self.writes_read_the_revision(m, a));
            let mut enc = Encoder::new(self.schema);
            let r = enc.root(&m.name, "r");
            let w = enc.allowed(self.schema, &r, &Target::Action(a), Roles::Held);
            let rd = enc.allowed(self.schema, &r, &Target::Action(Action::Read), Roles::Held);
            let goal = format!("(and {w} (not {rd}))");
            out.push(Query {
                id: format!("builtin.writes_imply_reads.{}.{}", m.name, a.as_str()),
                group: "builtin",
                property: "writes_imply_reads".into(),
                model: m.name.clone(),
                title: format!("whoever can {} a {} can read it", a.as_str(), m.name),
                holds_if_unsat: true,
                pass_msg: format!("{} implies read", a.as_str()),
                fail_msg: format!("a caller can {} a record they cannot read", a.as_str()),
                claims: vec![
                    claim(a.as_str(), Target::Action(a), true),
                    claim("read", Target::Action(Action::Read), false),
                ],
                script: enc.script(&goal),
                enc,
                ns: Roles::Held,
            });
        }
        out
    }

    /// A write must send the revision that was read: whoever may change a
    /// record but not read its `@revision` could never do so.
    fn writes_read_the_revision(&self, m: &Model, a: Action) -> Option<Query> {
        let f = m.revision()?.name.clone();
        m.access.field(&f, FieldAction::Read)?;
        let read = Target::Field(f.clone(), FieldAction::Read);
        let mut enc = Encoder::new(self.schema);
        let r = enc.root(&m.name, "r");
        let w = enc.allowed(self.schema, &r, &Target::Action(a), Roles::Held);
        let rd = enc.allowed(self.schema, &r, &read, Roles::Held);
        let (id, a) = (
            format!("builtin.writes_imply_reads.{}.{f}.{}", m.name, a.as_str()),
            a.as_str(),
        );
        Some(Query {
            id,
            group: "builtin",
            property: "writes_imply_reads".into(),
            model: m.name.clone(),
            title: format!("whoever can {a} a {} can read its `{f}`", m.name),
            holds_if_unsat: true,
            pass_msg: format!("{a} implies reading the revision"),
            fail_msg: format!(
                "a caller can {a} a record but not read `{f}`, which the write must send: it is always refused"
            ),
            claims: vec![
                claim(a, Target::Action(Action::parse(a)?), true),
                claim(&format!("read .{f}"), read, false),
            ],
            script: enc.script(&format!("(and {w} (not {rd}))")),
            enc,
            ns: Roles::Held,
        })
    }

    /// Whether a plain member, without a role or a grant, may change or delete
    /// every record, or do the app's own action to it. Refuted when no member
    /// and record exist that are refused, so there is no example to show.
    fn open_to_members(&self, m: &Model) -> Vec<Query> {
        let own = m.actions.iter().cloned().map(Target::Custom);
        let targets = [Action::Update, Action::Delete].map(Target::Action);
        let ruled = |t: &Target| m.access.rule(t).is_some();
        let asked = targets.into_iter().chain(own).filter(ruled);
        asked
            .map(|t| {
                let label = target_label(&t);
                let mut enc = Encoder::new(self.schema);
                let r = enc.root(&m.name, "r");
                let allowed = enc.allowed(self.schema, &r, &t, Roles::Held);
                let parts = [
                    enc.exact_roles(&BTreeSet::new(), true),
                    enc.guard(self.schema, &r),
                    enc.no_grants(),
                    format!("(not {allowed})"),
                ];
                Query {
                    id: format!("builtin.open_to_members.{}.{label}", m.name),
                    group: "builtin",
                    property: "open_to_members".into(),
                    model: m.name.clone(),
                    title: format!("not every member can {label} every {}", m.name),
                    holds_if_unsat: false,
                    pass_msg: "a member with no role is refused on some record (example attached)"
                        .into(),
                    fail_msg: format!(
                        "every member can {label} every {}, with no role and no grant",
                        m.name
                    ),
                    claims: vec![claim(&label, t, false)],
                    script: enc.script(&format!("(and {})", parts.join(" "))),
                    enc,
                    ns: Roles::Held,
                }
            })
            .collect()
    }

    fn no_self_grant(&self, m: &Model) -> Vec<Query> {
        let mut out = Vec::new();
        if m.access.action(Action::Update).is_none() {
            return out;
        }
        for f in identity_fields(self.schema, m) {
            for a in Self::actions(m) {
                if a == Action::Create {
                    continue;
                }
                let mut enc = Encoder::new(self.schema);
                enc.enable_subset_roles(self.schema);
                let r = enc.root(&m.name, "r");
                let r2 = enc.overridden(&r, &f);
                let upd = Target::Field(f.clone(), FieldAction::Update);
                let can_write = enc.allowed(self.schema, &r, &upd, Roles::Held);
                let before = enc.allowed(self.schema, &r, &Target::Action(a), Roles::Subset);
                let after = enc.allowed(self.schema, &r2, &Target::Action(a), Roles::Subset);
                let goal = format!("(and {can_write} (not {before}) {after})");
                out.push(Query {
                    id: format!("builtin.no_self_grant.{}.{f}.{}", m.name, a.as_str()),
                    group: "builtin",
                    property: "no_self_grant".into(),
                    model: m.name.clone(),
                    title: format!("writing {}.{f} cannot grant {} to the writer", m.name, a.as_str()),
                    holds_if_unsat: true,
                    pass_msg: format!("no value of `{f}` gives the writer {} they would not otherwise have", a.as_str()),
                    fail_msg: format!(
                        "a caller who may update `{f}` can set it so that they keep `{}` after losing roles",
                        a.as_str()
                    ),
                    claims: vec![
                        Claim { label: format!("update .{f} (held roles)"), after: false, subset: false, target: upd.clone(), expect: true, schema_old: false, on: Vec::new(), made: false },
                        Claim { label: format!("{} before the write (remaining roles)", a.as_str()), after: false, subset: true, target: Target::Action(a), expect: false, schema_old: false, on: Vec::new(), made: false },
                        Claim { label: format!("{} after the write (remaining roles)", a.as_str()), after: true, subset: true, target: Target::Action(a), expect: true, schema_old: false, on: Vec::new(), made: false },
                    ],
                    script: enc.script(&goal),
                    enc,
                    ns: Roles::Subset,
                });
            }
        }
        out
    }

    /// Moving a record, as a task to another project, must not give the mover
    /// access they had not: to the record, or to what is in it. Except by a
    /// role that the rule on the moved field itself asks for, as in
    /// `permit (principal, action == Action::"update.group", …) when { … }`:
    /// whoever holds it is trusted to say what is where.
    ///
    /// Nor may naming callers in a record, as the members of a project, give
    /// the writer access to what is decided by them elsewhere: to its tasks.
    /// No role is trusted with that, as in [`Self::no_self_grant`], which asks
    /// about the record itself.
    fn no_gain_elsewhere(&self, m: &Model) -> Vec<Query> {
        let mut out = Vec::new();
        if m.access.action(Action::Update).is_none() {
            return out;
        }
        for (of, path, t, people) in self.leaning_on(m) {
            let (f, up) = path.split_last().expect("a way ends with the moved field");
            // What callers named in the record itself may do on it is asked
            // by `no_self_grant`.
            if people && up.is_empty() {
                continue;
            }
            let label = target_label(&t);
            let mut enc = Encoder::new(self.schema);
            enc.enable_subset_roles(self.schema);
            let r = enc.root(&of.name, "r");
            let (moved, is_in) = enc.along(self.schema, &r, up);
            let put = enc.overridden(&moved, f);
            let r2 = enc.overridden_at(&r, path.clone());
            let upd = Target::Field(f.clone(), FieldAction::Update);
            let leaves = enc.allowed(self.schema, &moved, &upd, Roles::Held);
            // The write is checked on the record as it is left, too.
            let lands = enc.allowed(self.schema, &put, &upd, Roles::Held);
            let trusted = match m.access.field(f, FieldAction::Update).cloned() {
                Some(own) if !people => enc.rule(self.schema, &moved, &own, Roles::None),
                _ => "true".into(),
            };
            let before = enc.allowed(self.schema, &r, &t, Roles::Subset);
            let after = enc.allowed(self.schema, &r2, &t, Roles::Subset);
            if !up.is_empty() && crate::cedar::is_way_up(self.schema, of, up) {
                enc.grants_reach_down(&moved, &r, up);
            }
            let goal = format!("(and {is_in} {leaves} {lands} {trusted} (not {before}) {after})");
            let field = match up.is_empty() {
                true => format!(".{f}"),
                false => format!("{}.{f}", m.name),
            };
            let (what, whose) = match up.is_empty() {
                true => (m.name.clone(), label.clone()),
                false => (
                    format!("a {}", m.name),
                    format!("{label} on its {}", of.name),
                ),
            };
            let id = match up.is_empty() {
                true => format!("builtin.no_self_grant.{}.{f}.{label}", m.name),
                false => format!("builtin.no_self_grant.{}.{f}.{}.{label}", m.name, of.name),
            };
            let (title, pass_msg, fail_msg) = match people {
                true => (
                    format!("writing {}.{f} cannot grant {whose} to the writer", m.name),
                    format!("no value of `{f}` gives the writer {whose} they would not otherwise have"),
                    format!(
                        "a caller who may update `{f}` can set it so that they keep {whose} after losing roles"
                    ),
                ),
                false => (
                    format!("moving {what} by `{f}` cannot grant {whose} to the mover"),
                    format!("no value of `{f}` gives the mover {whose} they would not otherwise have"),
                    format!(
                        "a caller who may update `{f}` can move the record to where they have `{label}`: \
                         give `update.{f}` a rule that asks for a role"
                    ),
                ),
            };
            let claims = vec![
                Claim {
                    on: up.to_vec(),
                    ..claim(&format!("update {field} (held roles)"), upd.clone(), true)
                },
                Claim {
                    on: up.to_vec(),
                    after: true,
                    ..claim(
                        &format!("update {field} where it goes (held roles)"),
                        upd,
                        true,
                    )
                },
                Claim {
                    subset: true,
                    ..claim(
                        &format!("{label} before the write (remaining roles)"),
                        t.clone(),
                        false,
                    )
                },
                Claim {
                    subset: true,
                    after: true,
                    ..claim(
                        &format!("{label} after the write (remaining roles)"),
                        t,
                        true,
                    )
                },
            ];
            out.push(Query {
                id,
                group: "builtin",
                property: "no_self_grant".into(),
                model: m.name.clone(),
                title,
                holds_if_unsat: true,
                pass_msg,
                fail_msg,
                claims,
                script: enc.script(&goal),
                enc,
                ns: Roles::Subset,
            });
        }
        out
    }

    /// The field of `by` that is kept in `column`.
    fn kept_in(by: &'a Model, column: &str) -> &'a str {
        let f = by.fields.values().find(|f| f.column == column);
        f.map_or("id", |f| f.name.as_str())
    }

    /// The records that keep the set `f`: of callers, or of the groups that a
    /// caller is in (`groups`).
    fn link(&self, f: &FieldType, groups: bool) -> Option<Link<'a>> {
        let FieldType::Many {
            through,
            self_column,
            target_column,
            ..
        } = f
        else {
            return None;
        };
        let by = &self.schema.models[through];
        let (who, of) = match groups {
            true => (self_column, target_column),
            false => (target_column, self_column),
        };
        Some(Link {
            by,
            who: Self::kept_in(by, who),
            of: Self::kept_in(by, of),
        })
    }

    /// The fields that name callers, by the model that has them.
    fn people(&self) -> impl Iterator<Item = (&'a Model, &'a str, &'a FieldType)> + 'a {
        let models = &self.schema.models;
        let all = models
            .values()
            .flat_map(|m| m.fields.values().map(move |f| (m, f)));
        all.filter_map(|(m, f)| match &f.ty {
            FieldType::Many { target, .. } if models[target].principal.is_some() => {
                Some((m, f.name.as_str(), &f.ty))
            }
            _ => None,
        })
    }

    /// The groups callers are in that a grant may be given to: the callers'
    /// model, its field and the group.
    fn groups(&self) -> Vec<(&'a Model, &'a str, &'a Model)> {
        let schema = self.schema;
        if !schema.models.contains_key(crate::schema::GRANT) {
            return Vec::new();
        }
        let callers = schema.models.values().filter(|m| m.principal.is_some());
        let up = callers.flat_map(|c| c.parents.iter().map(move |f| (c, f.as_str())));
        up.filter_map(|(c, f)| match &c.fields[f].ty {
            FieldType::Ref { target } | FieldType::Many { target, .. }
                if schema.tenant.as_ref() != Some(target) =>
            {
                Some((c, f, &schema.models[target]))
            }
            _ => None,
        })
        .collect()
    }

    /// Making a record that puts somebody in a set, as in the members of a
    /// project, must not give its maker access to what the set decides.
    fn no_gain_by_linking(&self, m: &Model) -> Vec<Query> {
        let mut out = Vec::new();
        if m.access.action(Action::Create).is_none() {
            return out;
        }
        for (owner, set, ty) in self.people() {
            let Some(link) = self.link(ty, false).filter(|l| l.by.name == m.name) else {
                continue;
            };
            for (of, path, t, _) in self.leaning_on(owner) {
                let Some((_, up)) = path.split_last().filter(|(f, _)| *f == set) else {
                    continue;
                };
                let label = target_label(&t);
                let mut enc = Encoder::new(self.schema);
                enc.enable_subset_roles(self.schema);
                let r = enc.root(&of.name, "r");
                let (at, is_in) = enc.along(self.schema, &r, up);
                let new = enc.made(&m.name);
                let (to, _) = enc.along(self.schema, &new, &[link.of.to_string()]);
                let who = enc.cell(self.schema, &m.name, new.node(), link.who).node;
                let make = Target::Action(Action::Create);
                let makes = enc.allowed(self.schema, &new, &make, Roles::Held);
                let r2 = enc.overridden_at(&r, path.clone());
                let before = enc.allowed(self.schema, &r, &t, Roles::Subset);
                let after = enc.allowed(self.schema, &r2, &t, Roles::Subset);
                enc.adds_only(who);
                let there = format!("(= {} {})", enc.sym(at.node()), enc.sym(to.node()));
                let goal = format!("(and {is_in} {there} {makes} (not {before}) {after})");
                let whose = format!("{label} on its {}", of.name);
                out.push(Query {
                    id: format!(
                        "builtin.no_self_grant.{}.{}.{}.{label}",
                        m.name, link.who, of.name
                    ),
                    group: "builtin",
                    property: "no_self_grant".into(),
                    model: m.name.clone(),
                    title: format!("making a {} cannot grant {whose} to the maker", m.name),
                    holds_if_unsat: true,
                    pass_msg: format!("no new {} gives its maker {whose} they would not otherwise have", m.name),
                    fail_msg: format!(
                        "a caller can put themselves in `{}.{set}` and keep {whose} after losing roles: \
                         have the rule for `create` ask that `resource.{} != principal`",
                        owner.name, link.who
                    ),
                    claims: vec![
                        Claim { made: true, ..claim("create it (held roles)", make, true) },
                        Claim { subset: true, ..claim(&format!("{label} before the write (remaining roles)"), t.clone(), false) },
                        Claim { subset: true, after: true, ..claim(&format!("{label} after the write (remaining roles)"), t, true) },
                    ],
                    script: enc.script(&goal),
                    enc,
                    ns: Roles::Subset,
                });
            }
        }
        out
    }

    /// The writes to a record of `m` that may put the caller in a group with
    /// grants, or by a change to a link in a set that a rule reads. What is
    /// granted to a group is not for the rules to know: being in one is access.
    fn joinings(&self, m: &Model) -> Vec<Joining> {
        let field = |path: &[&str]| Term::Field {
            path: Path(path.iter().map(|s| s.to_string()).collect()),
        };
        let me = |t: Term| Pred::Cmp {
            lhs: t,
            cmp: Op::Eq,
            rhs: Term::Caller,
        };
        let is_in = |elem: Term, coll: &[&str]| Pred::In {
            elem,
            coll: Path(coll.iter().map(|s| s.to_string()).collect()),
        };
        let update = |f: &str| Target::Field(f.to_string(), FieldAction::Update);
        let mut out = Vec::new();
        let mut links: Vec<(Link, String, Vec<Pred>, bool)> = Vec::new();
        for (c, f, g) in self.groups() {
            let ty = &c.fields[f].ty;
            let of_link = self.link(ty, true);
            if c.name == m.name {
                out.push(Joining {
                    field: f.into(),
                    target: update(f),
                    was: Some(me(Term::Record)),
                    // Out of every group is no gain.
                    left: matches!(ty, FieldType::Ref { .. }).then(|| Pred::IsSet {
                        path: Path(vec![f.into()]),
                    }),
                    had: Vec::new(),
                    group: g.name.clone(),
                    fix: format!("have `update.{f}` ask that `resource != principal`"),
                });
            }
            let Some(link) = of_link else { continue };
            let mut had = vec![is_in(field(&[link.of]), &[link.who, f])];
            for (_, set, ty) in self.people().filter(|(o, ..)| o.name == g.name) {
                if self
                    .link(ty, false)
                    .is_none_or(|l| l.by.name != link.by.name)
                {
                    continue;
                }
                had.push(is_in(Term::Caller, &[link.of, set]));
                if g.name == m.name {
                    out.push(Joining {
                        field: set.into(),
                        target: update(set),
                        was: None,
                        left: Some(is_in(Term::Caller, &[set])),
                        had: vec![is_in(Term::Caller, &[set])],
                        group: g.name.clone(),
                        fix: format!(
                            "a rule on a set does not see who is added: forbid `update.{set}`, \
                             and make each link a record (`@through`)"
                        ),
                    });
                }
            }
            links.push((link, g.name.clone(), had, true));
        }
        for (o, set, ty) in self.people() {
            let read = || {
                self.leaning_on(o)
                    .iter()
                    .any(|w| w.1.last().map(String::as_str) == Some(set))
            };
            if let Some(link) = self
                .link(ty, false)
                .filter(|l| l.by.name == m.name && read())
            {
                let had = vec![is_in(Term::Caller, &[link.of, set])];
                links.push((link, o.name.clone(), had, false));
            }
        }
        for (link, group, had, grants) in links {
            if link.by.name != m.name || out.iter().any(|j| j.field == link.who && j.group == group)
            {
                continue;
            }
            let (who, of) = (link.who, link.of);
            let mut add = |field: &str, target, was, left, fix| {
                out.push(Joining {
                    field: field.into(),
                    target,
                    was,
                    left,
                    had: had.clone(),
                    group: group.clone(),
                    fix,
                })
            };
            let mine = Some(me(field(&[who])));
            // What a new link gives where only rules read the set is asked by
            // `no_gain_by_linking`.
            if grants {
                let fix =
                    format!("have the rule for `create` ask that `resource.{who} != principal`");
                add(who, Target::Action(Action::Create), mine.clone(), None, fix);
            }
            add(
                who,
                update(who),
                None,
                mine.clone(),
                format!("forbid `update.{who}`"),
            );
            add(of, update(of), mine, None, format!("forbid `update.{of}`"));
        }
        out
    }

    /// Nobody puts themselves in a group: whatever is granted to it reaches
    /// them, and stays when their roles are gone.
    fn no_joining(&self, m: &Model) -> Vec<Query> {
        let mut out = Vec::new();
        for j in self.joinings(m) {
            let create = j.target == Target::Action(Action::Create);
            let action = match create {
                true => Action::Create,
                false => Action::Update,
            };
            if m.access.action(action).is_none() {
                continue;
            }
            let mut enc = Encoder::new(self.schema);
            let r = match create {
                true => enc.made(&m.name),
                false => enc.root(&m.name, "r"),
            };
            // A change is checked on the record as it is left, too.
            let left = match create {
                true => r.clone(),
                false => enc.overridden(&r, &j.field),
            };
            let mut goal = vec![enc.allowed(self.schema, &r, &j.target, Roles::Held)];
            if !create {
                goal.push(enc.allowed(self.schema, &left, &j.target, Roles::Held));
            }
            for (at, p) in [(&r, &j.was), (&left, &j.left)] {
                goal.extend(p.iter().map(|p| enc.pred(self.schema, at, p, Roles::Held)));
            }
            // In a set that changes, they were before it did.
            let set = matches!(m.fields[&j.field].ty, FieldType::Many { .. });
            let had = if set { &r } else { &left };
            for p in &j.had {
                goal.push(format!(
                    "(not {})",
                    enc.pred(self.schema, had, p, Roles::Held)
                ));
            }
            let what = match create {
                true => format!("making a {}", m.name),
                false => format!("writing {}.{}", m.name, j.field),
            };
            let label = target_label(&j.target);
            let mut claims = match create {
                true => vec![Claim {
                    made: true,
                    ..claim("create it", j.target.clone(), true)
                }],
                false => vec![claim(&label, j.target.clone(), true)],
            };
            if !create {
                claims.push(Claim {
                    after: true,
                    ..claim(&format!("{label} as it is left"), j.target.clone(), true)
                });
            }
            let how = if create { "new" } else { "update" };
            out.push(Query {
                id: format!("builtin.no_self_grant.{}.{}.{how} in {}", m.name, j.field, j.group),
                group: "builtin",
                property: "no_self_grant".into(),
                model: m.name.clone(),
                title: format!("{what} cannot put the writer in a {}", j.group),
                holds_if_unsat: true,
                pass_msg: format!("nobody puts themselves in a {} this way", j.group),
                fail_msg: format!(
                    "a caller can put themselves in a {}, and keep what that gives after losing roles: {}",
                    j.group, j.fix
                ),
                claims,
                script: enc.script(&format!("(and {})", goal.join(" "))),
                enc,
                ns: Roles::Held,
            });
        }
        out
    }

    /// What is decided by where a record of `m` is, or by the callers named in
    /// it: the model and the target, the path from its record to the field of
    /// the `m` record, and whether that names callers. By the rule reading
    /// through that field, or by a grant on what it holds.
    fn leaning_on(&self, m: &Model) -> Vec<(&'a Model, Vec<String>, Target, bool)> {
        let schema = self.schema;
        let mut out = Vec::new();
        for of in self.models() {
            let targets = Self::actions(of).into_iter().map(Target::Action);
            let targets = targets.chain(of.actions.iter().cloned().map(Target::Custom));
            for t in targets.filter(|t| *t != Target::Action(Action::Create)) {
                let Some(rule) = of.access.rule(&t) else {
                    continue;
                };
                let preds: Vec<_> = rule.allow.iter().chain(&rule.deny).collect();
                let mut read = BTreeSet::new();
                preds.iter().for_each(|p| p.paths(&mut read));
                if preds.iter().any(|p| p.granted()) {
                    crate::cedar::ways_up(schema, of, &mut read);
                }
                let mut found = BTreeSet::new();
                for path in read {
                    let mut at = of;
                    for (i, f) in path.iter().enumerate() {
                        let to = match &at.fields[f].ty {
                            FieldType::Ref { target } | FieldType::Many { target, .. } => {
                                Some(&schema.models[target])
                            }
                            FieldType::PrincipalRef => None,
                            _ => break,
                        };
                        let people = to.is_none_or(|to| to.principal.is_some());
                        // No write changes the tenant.
                        let written = at.name == m.name
                            && !at.fields[f].implicit
                            && schema.tenant_field(at) != Some(f.as_str());
                        if written {
                            found.insert((path[..=i].to_vec(), people));
                        }
                        match (to, &at.fields[f].ty) {
                            (Some(to), FieldType::Ref { .. }) => at = to,
                            _ => break,
                        }
                    }
                }
                out.extend(
                    found
                        .into_iter()
                        .map(|(p, people)| (of, p, t.clone(), people)),
                );
            }
        }
        out
    }

    /// A field the caller may not read must not decide whether they can
    /// read its record: otherwise listing the records, which shows exactly
    /// the readable ones, tells them something about the hidden value.
    /// Refuted by two versions of a record that differ only in the field,
    /// hidden from the caller in both, and readable in only one.
    fn no_hidden_read(&self, m: &Model) -> Vec<Query> {
        let mut out = Vec::new();
        if m.access.action(Action::Read).is_none() {
            return out;
        }
        for (f, rules) in &m.access.fields {
            if !rules.contains_key(&FieldAction::Read) {
                continue;
            }
            let mut enc = Encoder::new(self.schema);
            let r = enc.root(&m.name, "r");
            let r2 = enc.overridden(&r, f);
            let field = Target::Field(f.clone(), FieldAction::Read);
            let read = Target::Action(Action::Read);
            let shown = enc.allowed(self.schema, &r, &field, Roles::Held);
            let shown2 = enc.allowed(self.schema, &r2, &field, Roles::Held);
            let before = enc.allowed(self.schema, &r, &read, Roles::Held);
            let after = enc.allowed(self.schema, &r2, &read, Roles::Held);
            let goal = format!("(and (not {shown}) (not {shown2}) (not (= {before} {after})))");
            out.push(Query {
                id: format!("builtin.no_hidden_read.{}.{f}", m.name),
                group: "builtin",
                property: "no_hidden_read".into(),
                model: m.name.clone(),
                title: format!("whether a {} can be read does not depend on hidden `{f}`", m.name),
                holds_if_unsat: true,
                pass_msg: format!("listing {} reveals nothing about `{f}` to callers who may not read it", m.name),
                fail_msg: format!(
                    "a caller who may not read `{f}` can read the record for some values of it and not others, so listing reveals it"
                ),
                claims: vec![
                    Claim { label: format!("read .{f} (hidden)"), after: false, subset: false, target: field.clone(), expect: false, schema_old: false, on: Vec::new(), made: false },
                    Claim { label: format!("read .{f} after the change (still hidden)"), after: true, subset: false, target: field, expect: false, schema_old: false, on: Vec::new(), made: false },
                ],
                script: enc.script(&goal),
                enc,
                ns: Roles::Held,
            });
        }
        out
    }

    fn no_dead_rules(&self, m: &Model) -> Vec<Query> {
        let mut out = Vec::new();
        let mut targets: Vec<Target> = Self::actions(m).into_iter().map(Target::Action).collect();
        for (f, rules) in &m.access.fields {
            for fa in rules.keys() {
                targets.push(Target::Field(f.clone(), *fa));
            }
        }
        for n in &m.actions {
            targets.push(Target::Custom(n.clone()));
        }
        for t in targets {
            let label = target_label(&t);
            let mut enc = Encoder::new(self.schema);
            let r = enc.root(&m.name, "r");
            let goal = enc.allowed(self.schema, &r, &t, Roles::Held);
            // Locked on purpose, not a dead rule: a field, or an action of the
            // app's own, that is denied whatever the case (`manage_access`, on a
            // record that is not shared on its own). One denied in some cases
            // only lacks its permit: nobody ever has it.
            let only_deny = m.access.rule(&t).filter(|r| r.allow.is_none());
            let own = !matches!(t, Target::Action(_));
            let denied = only_deny.and_then(|r| r.deny.as_ref()).filter(|_| own);
            let locked = denied.is_some_and(always);
            if !locked {
                out.push(Query {
                    id: format!("builtin.no_dead_rules.{}.{label}", m.name),
                    group: "builtin",
                    property: "no_dead_rules".into(),
                    model: m.name.clone(),
                    title: format!("`{label}` on {} can be granted", m.name),
                    holds_if_unsat: false,
                    pass_msg: "some caller and record satisfy the rule (example attached)".into(),
                    fail_msg: match denied {
                        Some(_) => {
                            "nobody may ever do this: a `forbid` only takes from a `permit`, and no `permit` names it"
                        }
                        None => "no caller can ever be granted this: the rule is dead",
                    }
                    .into(),
                    claims: vec![claim(&label, t.clone(), true)],
                    script: enc.script(&goal),
                    enc,
                    ns: Roles::Held,
                });
            }
            let deny = m.access.rule(&t).and_then(|r| r.deny.clone());
            // Nothing else decides an action of the app's own: there is
            // nothing its deny could take away.
            let nothing = only_deny.is_some() && matches!(&t, Target::Custom(_));
            if let Some(deny) = deny.filter(|_| !nothing) {
                let mut enc = Encoder::new(self.schema);
                let r = enc.root(&m.name, "r");
                let rule = m.access.rule(&t);
                // A field with only a deny is locked by it: without the deny
                // the record action's allow would decide the field.
                let inherited = match &t {
                    Target::Field(_, fa) => m
                        .access
                        .action(fa.as_action())
                        .and_then(|r| r.allow.clone()),
                    _ => None,
                };
                let allow = rule
                    .and_then(|r| r.allow.clone())
                    .or(inherited)
                    .unwrap_or(Pred::False);
                let g = enc.guard(self.schema, &r);
                let a = enc.pred(self.schema, &r, &allow, Roles::Held);
                let d = enc.pred(self.schema, &r, &deny, Roles::Held);
                let goal = format!("(and {g} {a} {d})");
                out.push(Query {
                    id: format!("builtin.no_dead_rules.{}.deny {label}", m.name),
                    group: "builtin",
                    property: "no_dead_rules".into(),
                    model: m.name.clone(),
                    title: format!("deny on `{label}` of {} takes effect", m.name),
                    holds_if_unsat: false,
                    pass_msg: "the deny rule removes access in some case (example attached)".into(),
                    fail_msg: "the deny rule never applies where allow does: it has no effect"
                        .into(),
                    claims: vec![claim(&label, t.clone(), false)],
                    script: enc.script(&goal),
                    enc,
                    ns: Roles::Held,
                });
            }
        }
        out
    }

    /// Declared properties from `access.props.cedar`.
    pub fn properties(&self, props: &Props) -> Vec<Finding> {
        let mut out = Vec::new();
        for p in &props.items {
            let m = &self.schema.models[&p.model];
            let mut enc = Encoder::new(self.schema);
            let r = enc.root(&m.name, "r");
            let allowed = enc.allowed(self.schema, &r, &p.target, Roles::Held);
            let mut parts = vec![allowed];
            if let Some(roles) = &p.roles {
                parts.push(enc.exact_roles(roles, true));
            }
            if let Some(w) = &p.when {
                parts.push(enc.pred(self.schema, &r, w, Roles::Held));
            }
            if let Some(n) = &p.needs {
                let needs = enc.pred(self.schema, &r, n, Roles::Held);
                parts.push(format!("(not {needs})"));
            }
            if p.without_grants {
                parts.push(enc.no_grants());
            }
            let goal = format!("(and {})", parts.join(" "));
            let label = target_label(&p.target);
            let (title_kind, fail) = if p.needs.is_some() {
                (
                    "always",
                    format!(
                        "`{label}` is allowed without `{}`",
                        p.needs_src.as_deref().unwrap_or("")
                    ),
                )
            } else {
                ("never", format!("`{label}` is allowed"))
            };
            out.push(Ok(Query {
                id: format!("property.{}", p.name),
                group: "property",
                property: title_kind.into(),
                model: m.name.clone(),
                title: p.name.clone(),
                holds_if_unsat: true,
                pass_msg: "holds for every record and caller".into(),
                fail_msg: fail,
                claims: vec![claim(&label, p.target.clone(), true)],
                script: enc.script(&goal),
                enc,
                ns: Roles::Held,
            }));
        }
        self.run_all(out, None)
    }

    /// Who can do what: one row per role (exactly that role and the roles it
    /// includes) and one for members without roles.
    pub fn matrix(&self) -> Matrix {
        let mut rows: Vec<(String, BTreeSet<String>)> = self
            .schema
            .roles
            .iter()
            .map(|r| (r.clone(), self.schema.role_closure(std::slice::from_ref(r))))
            .collect();
        rows.push((NO_ROLE.into(), BTreeSet::new()));
        let mut asked = Vec::new();
        for m in self.models() {
            let mut targets: Vec<Target> = Action::ALL.into_iter().map(Target::Action).collect();
            for (f, rules) in &m.access.fields {
                for fa in rules.keys() {
                    targets.push(Target::Field(f.clone(), *fa));
                }
            }
            targets.extend(m.actions.iter().cloned().map(Target::Custom));
            for t in targets {
                for (role, closure) in &rows {
                    asked.push((m, t.clone(), role, closure));
                }
            }
        }
        // Two scripts a cell, each cell on its own.
        let cells = side_by_side(asked, |(m, t, role, closure)| {
            let mut enc = Encoder::new(self.schema);
            let r = enc.root(&m.name, "r");
            // What the platform's own staff may do says nothing of a role.
            let none = enc.no_platform_roles(self.schema);
            let fix = format!("(and {} {none})", enc.exact_roles(closure, true));
            let allowed = enc.allowed(self.schema, &r, &t, Roles::Held);
            let never = self
                .solver
                .check(&enc.script(&format!("(and {fix} {allowed})")));
            let guard = enc.guard(self.schema, &r);
            let always = self
                .solver
                .check(&enc.script(&format!("(and {fix} {guard} (not {allowed}))")));
            let kind = match (never, always) {
                (SatResult::Unsat, _) => CellKind::Never,
                (_, SatResult::Unsat) => CellKind::Always,
                (SatResult::Unknown(_), _) | (_, SatResult::Unknown(_)) => CellKind::Unknown,
                _ => CellKind::Conditional,
            };
            let condition = (kind == CellKind::Conditional).then(|| condition(m, &t, closure));
            Cell {
                model: m.name.clone(),
                target: target_label(&t),
                role: role.clone(),
                kind,
                condition,
            }
        });
        Matrix {
            roles: rows.into_iter().map(|(r, _)| r).collect(),
            cells,
        }
    }

    /// Semantic diff from `old` to this schema: for each decision, whether
    /// some request gains or loses access. The app's own actions count as
    /// the four do. What is new, a model or a field with rules of its own,
    /// had no access before: whatever it allows is gained.
    pub fn diff(&self, old: &Schema) -> Vec<Finding> {
        // Each question by its model and target: what is new, or whether access
        // was gained or lost. Putting one to the solver takes longer than its
        // answer, so both are done side by side.
        let mut asked: Vec<(&Model, Target, Result<bool, &str>)> = Vec::new();
        for m in self.schema.models.values() {
            let Some(om) = old.models.get(&m.name) else {
                let mut targets: Vec<Target> =
                    Action::ALL.into_iter().map(Target::Action).collect();
                for (f, rules) in &m.access.fields {
                    targets.extend(rules.keys().map(|fa| Target::Field(f.clone(), *fa)));
                }
                targets.extend(m.actions.iter().map(|n| Target::Custom(n.clone())));
                for t in targets {
                    asked.push((m, t, Err("a new model")));
                }
                continue;
            };
            // A new field shows to whoever its rules let, its own or, without
            // them, the record's.
            for f in m.fields.keys().filter(|f| !om.fields.contains_key(*f)) {
                for fa in [FieldAction::Read, FieldAction::Update] {
                    let t = Target::Field(f.clone(), fa);
                    asked.push((m, t, Err("a new field")));
                }
            }
            if m.access.is_empty() && om.access.is_empty() {
                continue;
            }
            let mut targets: BTreeSet<Target> =
                Action::ALL.into_iter().map(Target::Action).collect();
            for acc in [&m.access, &om.access] {
                for (f, rules) in &acc.fields {
                    if m.fields.contains_key(f) && om.fields.contains_key(f) {
                        for fa in rules.keys() {
                            targets.insert(Target::Field(f.clone(), *fa));
                        }
                    }
                }
            }
            for n in m.actions.iter().chain(&om.actions) {
                targets.insert(Target::Custom(n.clone()));
            }
            for t in targets {
                asked.push((m, t.clone(), Ok(true)));
                asked.push((m, t, Ok(false)));
            }
        }
        side_by_side(asked, |(m, t, what)| match what {
            Ok(gained) => self.run(self.changed_access(old, m, t, gained), Some(old)),
            Err(what) => self.run(self.new_access(m, t, what), None),
        })
    }

    /// Whether some request gained, or lost, `t` on `m` since `old`.
    fn changed_access(&self, old: &Schema, m: &Model, t: Target, gained: bool) -> Query {
        let label = target_label(&t);
        let mut enc = Encoder::direct(self.schema, old);
        let r = enc.root(&m.name, "r");
        let new = enc.allowed(self.schema, &r, &t, Roles::Held);
        let was = enc.allowed(old, &r, &t, Roles::Held);
        let goal = if gained {
            format!("(and {new} (not {was}))")
        } else {
            format!("(and {was} (not {new}))")
        };
        let word = if gained { "gained" } else { "lost" };
        let claim = |label: String, expect: bool, schema_old: bool| Claim {
            label,
            after: false,
            subset: false,
            target: t.clone(),
            expect,
            schema_old,
            on: Vec::new(),
            made: false,
        };
        Query {
            id: format!("diff.{}.{label}.{word}", m.name),
            group: "diff",
            property: word.into(),
            model: m.name.clone(),
            title: format!("{} `{label}`: nobody {word} access", m.name),
            holds_if_unsat: true,
            pass_msg: format!("no request {word} access"),
            fail_msg: format!("some requests {word} `{label}` access"),
            claims: vec![
                claim(format!("{label} (before)"), !gained, true),
                claim(format!("{label} (after)"), gained, false),
            ],
            script: enc.script(&goal),
            enc,
            ns: Roles::Held,
        }
    }

    /// Whether anyone may do `t` on what is new in this schema: had it been
    /// there before, nobody could have.
    fn new_access(&self, m: &Model, t: Target, what: &str) -> Query {
        let label = target_label(&t);
        let mut enc = Encoder::new(self.schema);
        let r = enc.root(&m.name, "r");
        let goal = enc.allowed(self.schema, &r, &t, Roles::Held);
        Query {
            id: format!("diff.{}.{label}.gained", m.name),
            group: "diff",
            property: "gained".into(),
            model: m.name.clone(),
            title: format!("{} `{label}`, {what}: nobody gained access", m.name),
            holds_if_unsat: true,
            pass_msg: "nobody may".into(),
            fail_msg: format!("{what}, and some requests may `{label}`"),
            claims: vec![Claim {
                label: label.clone(),
                after: false,
                subset: false,
                target: t,
                expect: true,
                schema_old: false,
                on: Vec::new(),
                made: false,
            }],
            script: enc.script(&goal),
            enc,
            ns: Roles::Held,
        }
    }
}

fn claim(label: &str, target: Target, expect: bool) -> Claim {
    Claim {
        label: label.to_string(),
        after: false,
        subset: false,
        target,
        expect,
        schema_old: false,
        on: Vec::new(),
        made: false,
    }
}

fn condition(m: &Model, t: &Target, roles: &BTreeSet<String>) -> String {
    let rule_of = |t: &Target| m.access.rule(t);
    let mut parts = Vec::new();
    let mut add = |rule: Option<&policy::Rule>| {
        if let Some(r) = rule {
            if let Some(a) = &r.allow {
                parts.push(fold_roles(a, roles));
            }
            if let Some(d) = &r.deny {
                parts.push(fold_roles(&Pred::not(d.clone()), roles));
            }
        }
    };
    if let Target::Field(_, fa) = t {
        add(m.access.action(fa.as_action()));
    }
    add(rule_of(t));
    fold_roles(&Pred::and(parts), roles).to_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CellKind {
    Always,
    Never,
    Conditional,
    Unknown,
}

#[derive(Clone, Debug, Serialize)]
pub struct Cell {
    pub model: String,
    pub target: String,
    pub role: String,
    pub kind: CellKind,
    pub condition: Option<String>,
}

/// The matrix's row for a member of the tenant who holds no role. No role of
/// an app can have this name: it has a space.
pub const NO_ROLE: &str = "no role";

#[derive(Clone, Debug, Serialize)]
pub struct Matrix {
    pub roles: Vec<String>,
    pub cells: Vec<Cell>,
}

/// Declared properties.
#[derive(Clone, Debug, Default)]
pub struct Props {
    pub items: Vec<Prop>,
}

#[derive(Clone, Debug)]
pub struct Prop {
    pub name: String,
    pub model: String,
    pub target: Target,
    /// Exact (closed) roles, when the property names `as`.
    pub roles: Option<BTreeSet<String>>,
    pub when: Option<Pred>,
    pub needs: Option<Pred>,
    pub needs_src: Option<String>,
    /// `@without_grants`: about what the rules allow without any grant (a
    /// grant an admin makes at runtime may widen it).
    pub without_grants: bool,
}

/// Parse `access.props.cedar`: permit policies tagged `@never("name")` or
/// `@always("name")`, optionally with `@as("viewer")` (a role, or "member"
/// for a member without roles) and `@without_grants` (about the rules alone,
/// with no grant made at runtime).
///
/// - never: no allowed request matches the policy;
/// - always: every allowed request on the policy's actions meets its
///   condition.
pub fn parse_props(schema: &Schema, file: &str, text: &str) -> Result<Props, Vec<Diagnostic>> {
    let ps = cedar_policy::PolicySet::from_str(text).map_err(|e| {
        let at = crate::cedar_src::error_line(text, &e).unwrap_or_default();
        vec![Diagnostic::new("P0301", format!("Cedar: {e}"))
            .in_file(file)
            .at(at)]
    })?;
    let mut list: Vec<&cedar_policy::Policy> = ps.policies().collect();
    list.sort_by_key(|p| {
        p.id()
            .to_string()
            .trim_start_matches("policy")
            .parse::<usize>()
            .unwrap_or(usize::MAX)
    });
    let mut items = Vec::new();
    let mut diags = Vec::new();
    for (i, p) in list.into_iter().enumerate() {
        match prop(schema, p) {
            Ok(each) => items.extend(each),
            Err(d) => diags.push(d.in_file(file).at(format!("policy {}", i + 1))),
        }
    }
    if diags.is_empty() {
        Ok(Props { items })
    } else {
        Err(diags)
    }
}

/// Whether a rule's condition holds for every caller and record: one of its
/// policies has none.
fn always(p: &Pred) -> bool {
    match p {
        Pred::True => true,
        Pred::Or { args } => args.iter().any(always),
        _ => false,
    }
}

/// A property, once for each action it names: a counterexample is then about
/// one of them.
fn prop(schema: &Schema, p: &cedar_policy::Policy) -> Result<Vec<Prop>, Diagnostic> {
    let (kind, name) = match (p.annotation("never"), p.annotation("always")) {
        (Some(n), None) => ("never", n),
        (None, Some(n)) => ("always", n),
        _ => {
            return Err(Diagnostic::new(
                "P0302",
                "tag a property with either @never(\"...\") or @always(\"...\")",
            ))
        }
    };
    if p.effect() != cedar_policy::Effect::Permit {
        return Err(Diagnostic::new(
            "P0308",
            "write a property as a permit policy describing the requests it is about",
        ));
    }
    let (model, targets, pred) = crate::cedar::property(schema, p)?;
    let as_role = p.annotation("as");
    let roles = match as_role {
        None => None,
        Some("member") => Some(BTreeSet::new()),
        Some(r) if schema.roles.iter().any(|x| x == r) => {
            Some(schema.role_closure(&[r.to_string()]))
        }
        Some(r) => return Err(Diagnostic::new("P0305", format!("unknown role `{r}`"))),
    };
    let cond = (pred != Pred::True).then_some(pred);
    let (when, needs) = if kind == "never" {
        (cond, None)
    } else {
        let needs = cond.ok_or_else(|| {
            Diagnostic::new(
                "P0306",
                "an @always property states its condition in `when { ... }`",
            )
        })?;
        (None, Some(needs))
    };
    let several = targets.len() > 1;
    let named = |target: &Target| match (name, several) {
        ("", _) => format!(
            "{} {kind} {} {model}",
            as_role.unwrap_or("anyone"),
            target_label(target)
        ),
        (name, true) => format!("{name} ({})", target_label(target)),
        (name, false) => name.to_string(),
    };
    Ok(targets
        .into_iter()
        .map(|target| Prop {
            name: named(&target),
            model: model.clone(),
            target,
            roles: roles.clone(),
            when: when.clone(),
            needs_src: needs.as_ref().map(ToString::to_string),
            needs: needs.clone(),
            without_grants: p.annotation("without_grants").is_some(),
        })
        .collect())
}

/// `f` of each item, in their order, on a few threads at once: for solver
/// scripts, which need nothing of one another and each of which a thread's
/// own solver checks.
pub fn side_by_side<T: Send, R: Send>(items: Vec<T>, f: impl Fn(T) -> R + Sync) -> Vec<R> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(4)
        .min(items.len());
    if threads <= 1 {
        return items.into_iter().map(f).collect();
    }
    let slots: Vec<Mutex<Option<T>>> = items.into_iter().map(|i| Mutex::new(Some(i))).collect();
    let next = AtomicUsize::new(0);
    let mut out: Vec<Option<R>> = (0..slots.len()).map(|_| None).collect();
    std::thread::scope(|side| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                side.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(slot) = slots.get(i) else { break };
                        let item = slot.lock().unwrap_or_else(|e| e.into_inner()).take();
                        if let Some(item) = item {
                            done.push((i, f(item)));
                        }
                    }
                    done
                })
            })
            .collect();
        for w in workers {
            for (i, r) in w.join().unwrap_or_else(|e| std::panic::resume_unwind(e)) {
                out[i] = Some(r);
            }
        }
    });
    out.into_iter().flatten().collect()
}
