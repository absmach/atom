//! Verification: built-in properties, declared properties, the access
//! matrix and semantic diff. Each check is one SMT query; every refutation is
//! decoded into records and replayed through the evaluator.

use crate::cedar::{CedarDecision, Engine};
use crate::diag::Diagnostic;
use crate::eval::{Decision, Evaluator, Request, World};
use crate::policy::{self, fold, Action, FieldAction, Pred, Target};
use crate::schema::{Model, Schema, Scope};
use crate::smt::{identity_fields, target_label, Decoded, Encoder, Roles, SatResult, Solver};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::time::Instant;
use toml::Value;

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
}

#[derive(Clone, Debug, Serialize)]
pub struct Replay {
    pub label: String,
    pub expected: bool,
    pub decision: Decision,
    /// The same request decided by Cedar's authorizer.
    pub cedar: Option<CedarDecision>,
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
}

impl<'a> Verifier<'a> {
    pub fn new(schema: &'a Schema, solver: &'a dyn Solver) -> Self {
        Verifier { schema, solver }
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
        let rec = decoded.record.clone();
        for c in claims {
            let Some(rec) = &rec else { continue };
            let world: &World = if c.after {
                decoded.after.as_ref().unwrap_or(&decoded.world)
            } else {
                &decoded.world
            };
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
            let decision = match &c.target {
                Target::Action(a) => ev.decide(&rec.model, *a, rec.id),
                Target::Field(f, fa) => ev.decide_field(&rec.model, f, *fa, rec.id),
            };
            let cedar = Engine::new(schema)
                .ok()
                .map(|e| e.decide(schema, world, req, rec, &c.target));
            steps.push(Replay {
                label: c.label.clone(),
                expected: c.expect,
                decision,
                cedar,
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
        }
    }

    fn models(&self) -> impl Iterator<Item = &'a Model> {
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
            let skip = |p: &str| m.skip.get(p).cloned();
            let push = |q: Query, out: &mut Vec<Finding>| {
                if let Some(reason) = skip(&q.property) {
                    out.push(Finding {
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
                    });
                } else {
                    out.push(self.run(q, None));
                }
            };
            for q in self.tenant_isolation(m) {
                push(q, &mut out);
            }
            for q in self.writes_imply_reads(m) {
                push(q, &mut out);
            }
            for q in self.no_self_grant(m) {
                push(q, &mut out);
            }
            for q in self.no_dead_rules(m) {
                push(q, &mut out);
            }
        }
        out
    }

    fn tenant_isolation(&self, m: &Model) -> Vec<Query> {
        if m.scope == Scope::Global {
            return Vec::new();
        }
        let mut enc = Encoder::new(self.schema);
        let r = enc.root(&m.name, "r");
        let mut any = Vec::new();
        for a in Self::actions(m) {
            any.push(enc.allowed(self.schema, &r, &Target::Action(a), Roles::Held));
        }
        let inside = enc.guard(self.schema, &r);
        let goal = format!("(and (or false {}) (not {inside}))", any.join(" "));
        vec![Query {
            id: format!("builtin.tenant_isolation.{}", m.name),
            group: "builtin",
            property: "tenant_isolation".into(),
            model: m.name.clone(),
            title: format!("{} is only reachable inside its tenant, by members", m.name),
            holds_if_unsat: true,
            pass_msg: "no action is allowed on a record outside the caller's tenant".into(),
            fail_msg: "an action is allowed outside the caller's tenant".into(),
            claims: vec![],
            script: enc.script(&goal),
            enc,
            ns: Roles::Held,
        }]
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
                        Claim { label: format!("update .{f} (held roles)"), after: false, subset: false, target: upd.clone(), expect: true, schema_old: false },
                        Claim { label: format!("{} before the write (remaining roles)", a.as_str()), after: false, subset: true, target: Target::Action(a), expect: false, schema_old: false },
                        Claim { label: format!("{} after the write (remaining roles)", a.as_str()), after: true, subset: true, target: Target::Action(a), expect: true, schema_old: false },
                    ],
                    script: enc.script(&goal),
                    enc,
                    ns: Roles::Subset,
                });
            }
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
        for t in targets {
            let label = target_label(&t);
            let mut enc = Encoder::new(self.schema);
            let r = enc.root(&m.name, "r");
            let goal = enc.allowed(self.schema, &r, &t, Roles::Held);
            out.push(Query {
                id: format!("builtin.no_dead_rules.{}.{label}", m.name),
                group: "builtin",
                property: "no_dead_rules".into(),
                model: m.name.clone(),
                title: format!("`{label}` on {} can be granted", m.name),
                holds_if_unsat: false,
                pass_msg: "some caller and record satisfy the rule (example attached)".into(),
                fail_msg: "no caller can ever be granted this: the rule is dead".into(),
                claims: vec![claim(&label, t.clone(), true)],
                script: enc.script(&goal),
                enc,
                ns: Roles::Held,
            });
            let deny = match &t {
                Target::Action(a) => m.access.action(*a).and_then(|r| r.deny.clone()),
                Target::Field(f, fa) => m.access.field(f, *fa).and_then(|r| r.deny.clone()),
            };
            if let Some(deny) = deny {
                let mut enc = Encoder::new(self.schema);
                let r = enc.root(&m.name, "r");
                let rule = match &t {
                    Target::Action(a) => m.access.action(*a),
                    Target::Field(f, fa) => m.access.field(f, *fa),
                };
                let allow = rule.and_then(|r| r.allow.clone()).unwrap_or(Pred::False);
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

    /// Declared properties from `access.props.toml`.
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
            out.push(self.run(
                Query {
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
                },
                None,
            ));
        }
        out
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
        rows.push(("member".into(), BTreeSet::new()));
        let mut cells = Vec::new();
        for m in self.models() {
            let mut targets: Vec<Target> = Action::ALL.into_iter().map(Target::Action).collect();
            for (f, rules) in &m.access.fields {
                for fa in rules.keys() {
                    targets.push(Target::Field(f.clone(), *fa));
                }
            }
            for t in &targets {
                for (role, closure) in &rows {
                    let mut enc = Encoder::new(self.schema);
                    let r = enc.root(&m.name, "r");
                    let fix = enc.exact_roles(closure, true);
                    let allowed = enc.allowed(self.schema, &r, t, Roles::Held);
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
                        (SatResult::Unknown(_), _) | (_, SatResult::Unknown(_)) => {
                            CellKind::Unknown
                        }
                        _ => CellKind::Conditional,
                    };
                    let condition =
                        (kind == CellKind::Conditional).then(|| condition(m, t, closure));
                    cells.push(Cell {
                        model: m.name.clone(),
                        target: target_label(t),
                        role: role.clone(),
                        kind,
                        condition,
                    });
                }
            }
        }
        Matrix {
            roles: rows.into_iter().map(|(r, _)| r).collect(),
            cells,
        }
    }

    /// Semantic diff from `old` to this schema: for each decision, whether
    /// some request gains or loses access.
    pub fn diff(&self, old: &Schema) -> Vec<Finding> {
        let mut out = Vec::new();
        for m in self.schema.models.values() {
            let Some(om) = old.models.get(&m.name) else {
                continue;
            };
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
            for t in targets {
                let label = target_label(&t);
                for gained in [true, false] {
                    let mut enc = Encoder::new(self.schema);
                    let r = enc.root(&m.name, "r");
                    let new = enc.allowed(self.schema, &r, &t, Roles::Held);
                    let was = enc.allowed(old, &r, &t, Roles::Held);
                    let goal = if gained {
                        format!("(and {new} (not {was}))")
                    } else {
                        format!("(and {was} (not {new}))")
                    };
                    let word = if gained { "gained" } else { "lost" };
                    out.push(self.run(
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
                                Claim {
                                    label: format!("{label} (before)"),
                                    after: false,
                                    subset: false,
                                    target: t.clone(),
                                    expect: !gained,
                                    schema_old: true,
                                },
                                Claim {
                                    label: format!("{label} (after)"),
                                    after: false,
                                    subset: false,
                                    target: t.clone(),
                                    expect: gained,
                                    schema_old: false,
                                },
                            ],
                            script: enc.script(&goal),
                            enc,
                            ns: Roles::Held,
                        },
                        Some(old),
                    ));
                }
            }
        }
        out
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
    }
}

fn condition(m: &Model, t: &Target, roles: &BTreeSet<String>) -> String {
    let rule_of = |t: &Target| match t {
        Target::Action(a) => m.access.action(*a),
        Target::Field(f, fa) => m.access.field(f, *fa),
    };
    let mut parts = Vec::new();
    let mut add = |rule: Option<&policy::Rule>| {
        if let Some(r) = rule {
            if let Some(a) = &r.allow {
                parts.push(fold(a, roles));
            }
            if let Some(d) = &r.deny {
                parts.push(fold(&Pred::not(d.clone()), roles));
            }
        }
    };
    if let Target::Field(_, fa) = t {
        add(m.access.action(fa.as_action()));
    }
    add(rule_of(t));
    fold(&Pred::and(parts), roles).to_string()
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
}

#[derive(Deserialize)]
struct RawProp {
    name: Option<String>,
    model: String,
    action: String,
    field: Option<String>,
    #[serde(rename = "as")]
    as_role: Option<String>,
    when: Option<String>,
    needs: Option<String>,
}

/// Parse `access.props.toml`.
pub fn parse_props(schema: &Schema, file: &str, text: &str) -> Result<Props, Vec<Diagnostic>> {
    let t: toml::Table = text.parse().map_err(|e: toml::de::Error| {
        vec![Diagnostic::new("N0301", format!("invalid TOML: {}", e.message())).in_file(file)]
    })?;
    let mut items = Vec::new();
    let mut diags = Vec::new();
    for kind in ["never", "always"] {
        let Some(list) = t.get(kind).and_then(Value::as_array) else {
            continue;
        };
        for (i, v) in list.iter().enumerate() {
            let path = format!("{kind}[{i}]");
            let raw: RawProp = match v.clone().try_into() {
                Ok(r) => r,
                Err(e) => {
                    diags.push(
                        Diagnostic::new("N0302", e.to_string())
                            .in_file(file)
                            .at(path),
                    );
                    continue;
                }
            };
            match prop(schema, kind, raw) {
                Ok(p) => items.push(p),
                Err(d) => diags.push(d.in_file(file).at(path)),
            }
        }
    }
    if diags.is_empty() {
        Ok(Props { items })
    } else {
        Err(diags)
    }
}

fn prop(schema: &Schema, kind: &str, raw: RawProp) -> Result<Prop, Diagnostic> {
    let action = Action::parse(&raw.action)
        .ok_or_else(|| Diagnostic::new("N0303", format!("unknown action `{}`", raw.action)))?;
    let target = match &raw.field {
        None => Target::Action(action),
        Some(f) => {
            let fa = match action {
                Action::Read => FieldAction::Read,
                Action::Update => FieldAction::Update,
                _ => {
                    return Err(Diagnostic::new(
                        "N0304",
                        "field properties are about read or update",
                    ))
                }
            };
            Target::Field(f.clone(), fa)
        }
    };
    if !schema.models.contains_key(&raw.model) {
        crate::cedar::check_expr(schema, &raw.model, "true")?;
    }
    let roles = match raw.as_role.as_deref() {
        None => None,
        Some("member") => Some(BTreeSet::new()),
        Some(r) if schema.roles.iter().any(|x| x == r) => {
            Some(schema.role_closure(&[r.to_string()]))
        }
        Some(r) => return Err(Diagnostic::new("N0305", format!("unknown role `{r}`"))),
    };
    let when = raw
        .when
        .as_deref()
        .map(|w| crate::cedar::check_expr(schema, &raw.model, w))
        .transpose()?;
    let needs = raw
        .needs
        .as_deref()
        .map(|n| crate::cedar::check_expr(schema, &raw.model, n))
        .transpose()?;
    if kind == "always" && needs.is_none() {
        return Err(Diagnostic::new(
            "N0306",
            "an always property needs `needs = \"...\"`",
        ));
    }
    let name = raw.name.unwrap_or_else(|| {
        format!(
            "{} {} {} {}",
            raw.as_role.as_deref().unwrap_or("anyone"),
            kind,
            target_label(&target),
            raw.model
        )
    });
    Ok(Prop {
        name,
        model: raw.model,
        target,
        roles,
        when,
        needs,
        needs_src: raw.needs,
    })
}
