//! Access rules: reading them from TOML, type-checking CEL against the schema,
//! and the Policy IR every backend (evaluator, SQL, SMT) is generated from.

use crate::cel::{self, Expr, Op};
use crate::diag::{closest, Diagnostic};
use crate::schema::{FieldType, Lit, Model, Scalar, Schema};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use toml::Table;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Read,
    Create,
    Update,
    Delete,
}

impl Action {
    pub const ALL: [Action; 4] = [Action::Read, Action::Create, Action::Update, Action::Delete];

    pub fn parse(s: &str) -> Option<Action> {
        Some(match s {
            "read" => Action::Read,
            "create" => Action::Create,
            "update" => Action::Update,
            "delete" => Action::Delete,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Action::Read => "read",
            Action::Create => "create",
            Action::Update => "update",
            Action::Delete => "delete",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldAction {
    Read,
    Update,
}

impl FieldAction {
    pub fn as_action(self) -> Action {
        match self {
            FieldAction::Read => Action::Read,
            FieldAction::Update => Action::Update,
        }
    }
}

/// What a rule applies to.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Target {
    Action(Action),
    Field(String, FieldAction),
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Target::Action(a) => write!(f, "{}", a.as_str()),
            Target::Field(name, fa) => write!(f, "{} .{name}", fa.as_action().as_str()),
        }
    }
}

/// A rule as written, before type-checking.
#[derive(Clone, Debug)]
pub struct RawRule {
    pub path: String,
    pub target: Target,
    pub deny: bool,
    pub source: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Rule {
    pub allow: Option<Pred>,
    pub deny: Option<Pred>,
    pub allow_src: Option<String>,
    pub deny_src: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Access {
    pub actions: BTreeMap<Action, Rule>,
    pub fields: BTreeMap<String, BTreeMap<FieldAction, Rule>>,
}

impl Access {
    pub fn action(&self, a: Action) -> Option<&Rule> {
        self.actions.get(&a)
    }

    pub fn field(&self, f: &str, fa: FieldAction) -> Option<&Rule> {
        self.fields.get(f)?.get(&fa)
    }

    pub fn is_empty(&self) -> bool {
        self.actions.is_empty() && self.fields.is_empty()
    }
}

/// Field path from the record a rule is about: `["owner"]`,
/// `["project", "workspace"]`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct Path(pub Vec<String>);

impl fmt::Display for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.join("."))
    }
}

/// Policy IR. Only shapes that can always be evaluated, lowered to SQL and
/// encoded in a decidable logic.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Pred {
    True,
    False,
    And {
        args: Vec<Pred>,
    },
    Or {
        args: Vec<Pred>,
    },
    Not {
        arg: Box<Pred>,
    },
    Cmp {
        lhs: Term,
        cmp: Op,
        rhs: Term,
    },
    /// `elem in path`, where `path` ends at a to-many relation.
    In {
        elem: Term,
        coll: Path,
    },
    InList {
        term: Term,
        values: Vec<Lit>,
    },
    HasRole {
        role: String,
    },
    IsSet {
        path: Path,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "term", rename_all = "snake_case")]
pub enum Term {
    Field {
        path: Path,
    },
    /// The record the rule is about.
    Record,
    Caller,
    CallerKind,
    Lit {
        value: Lit,
    },
    Now,
    Add {
        lhs: Box<Term>,
        rhs: Box<Term>,
    },
    Sub {
        lhs: Box<Term>,
        rhs: Box<Term>,
    },
}

impl Pred {
    pub fn and(args: Vec<Pred>) -> Pred {
        Pred::And { args }
    }

    pub fn or(args: Vec<Pred>) -> Pred {
        Pred::Or { args }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn not(p: Pred) -> Pred {
        Pred::Not { arg: Box::new(p) }
    }

    /// Roles a predicate mentions.
    pub fn roles(&self, out: &mut BTreeSet<String>) {
        match self {
            Pred::And { args } | Pred::Or { args } => args.iter().for_each(|a| a.roles(out)),
            Pred::Not { arg } => arg.roles(out),
            Pred::HasRole { role } => {
                out.insert(role.clone());
            }
            _ => {}
        }
    }

    /// First field of every path the predicate reads.
    pub fn fields(&self, out: &mut BTreeSet<String>) {
        fn term(t: &Term, out: &mut BTreeSet<String>) {
            match t {
                Term::Field { path } => {
                    out.insert(path.0[0].clone());
                }
                Term::Add { lhs, rhs } | Term::Sub { lhs, rhs } => {
                    term(lhs, out);
                    term(rhs, out);
                }
                _ => {}
            }
        }
        match self {
            Pred::And { args } | Pred::Or { args } => args.iter().for_each(|a| a.fields(out)),
            Pred::Not { arg } => arg.fields(out),
            Pred::Cmp { lhs, rhs, .. } => {
                term(lhs, out);
                term(rhs, out);
            }
            Pred::In { elem, coll } => {
                term(elem, out);
                out.insert(coll.0[0].clone());
            }
            Pred::InList { term: t, .. } => term(t, out),
            Pred::IsSet { path } => {
                out.insert(path.0[0].clone());
            }
            _ => {}
        }
    }
}

/// Simplify a predicate once the caller's roles are known: `has_role`
/// becomes true or false and constants propagate.
pub fn fold(p: &Pred, roles: &BTreeSet<String>) -> Pred {
    match p {
        Pred::HasRole { role } => {
            if roles.contains(role) {
                Pred::True
            } else {
                Pred::False
            }
        }
        Pred::And { args } => {
            let mut out = Vec::new();
            for a in args {
                match fold(a, roles) {
                    Pred::True => {}
                    Pred::False => return Pred::False,
                    Pred::And { args } => {
                        for a in args {
                            if !out.contains(&a) {
                                out.push(a);
                            }
                        }
                    }
                    other if out.contains(&other) => {}
                    other => out.push(other),
                }
            }
            match out.len() {
                0 => Pred::True,
                1 => out.pop().expect("one element"),
                _ => Pred::And { args: out },
            }
        }
        Pred::Or { args } => {
            let mut out = Vec::new();
            for a in args {
                match fold(a, roles) {
                    Pred::False => {}
                    Pred::True => return Pred::True,
                    Pred::Or { args } => {
                        for a in args {
                            if !out.contains(&a) {
                                out.push(a);
                            }
                        }
                    }
                    other if out.contains(&other) => {}
                    other => out.push(other),
                }
            }
            match out.len() {
                0 => Pred::False,
                1 => out.pop().expect("one element"),
                _ => Pred::Or { args: out },
            }
        }
        Pred::Not { arg } => match fold(arg, roles) {
            Pred::True => Pred::False,
            Pred::False => Pred::True,
            Pred::Not { arg } => *arg,
            other => Pred::not(other),
        },
        other => other.clone(),
    }
}

impl fmt::Display for Term {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Term::Field { path } => write!(f, "{path}"),
            Term::Record => write!(f, "record"),
            Term::Caller => write!(f, "caller"),
            Term::CallerKind => write!(f, "caller.kind"),
            Term::Lit { value } => write!(f, "{value}"),
            Term::Now => write!(f, "now"),
            Term::Add { lhs, rhs } => write!(f, "{lhs} + {rhs}"),
            Term::Sub { lhs, rhs } => write!(f, "{lhs} - {rhs}"),
        }
    }
}

impl fmt::Display for Pred {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn join(f: &mut fmt::Formatter<'_>, args: &[Pred], sep: &str) -> fmt::Result {
            for (i, a) in args.iter().enumerate() {
                if i > 0 {
                    write!(f, " {sep} ")?;
                }
                match a {
                    Pred::And { .. } | Pred::Or { .. } => write!(f, "({a})")?,
                    _ => write!(f, "{a}")?,
                }
            }
            Ok(())
        }
        match self {
            Pred::True => write!(f, "true"),
            Pred::False => write!(f, "false"),
            Pred::And { args } => join(f, args, "&&"),
            Pred::Or { args } => join(f, args, "||"),
            Pred::Not { arg } => match **arg {
                Pred::HasRole { .. } | Pred::IsSet { .. } | Pred::True | Pred::False => {
                    write!(f, "!{arg}")
                }
                _ => write!(f, "!({arg})"),
            },
            Pred::Cmp { lhs, cmp, rhs } => write!(f, "{lhs} {} {rhs}", cmp.symbol()),
            Pred::In { elem, coll } => write!(f, "{elem} in {coll}"),
            Pred::InList { term, values } => {
                let vals: Vec<String> = values.iter().map(ToString::to_string).collect();
                write!(f, "{term} in [{}]", vals.join(", "))
            }
            Pred::HasRole { role } => write!(f, "has_role('{role}')"),
            Pred::IsSet { path } => write!(f, "has({path})"),
        }
    }
}

// ---------------------------------------------------------------------------
// Reading rules from TOML

pub(crate) fn read_access(base: &str, t: &Table, diags: &mut Vec<Diagnostic>) -> Vec<RawRule> {
    let mut out = Vec::new();
    for (key, v) in t {
        let path = format!("{base}.{key}");
        if let Some(a) = Action::parse(key) {
            match v.as_str() {
                Some(src) => out.push(RawRule {
                    path,
                    target: Target::Action(a),
                    deny: false,
                    source: src.to_string(),
                }),
                None => diags.push(Diagnostic::new("N0201", "a rule is a CEL string").at(path)),
            }
            continue;
        }
        match key.as_str() {
            "deny" => {
                let Some(t) = v.as_table() else {
                    diags.push(Diagnostic::new("N0202", "deny must be a table of rules").at(path));
                    continue;
                };
                for (k, v) in t {
                    match (Action::parse(k), v.as_str()) {
                        (Some(a), Some(src)) => out.push(RawRule {
                            path: format!("{path}.{k}"),
                            target: Target::Action(a),
                            deny: true,
                            source: src.to_string(),
                        }),
                        _ => diags.push(
                            Diagnostic::new("N0203", "deny entries are action = \"rule\"")
                                .at(format!("{path}.{k}")),
                        ),
                    }
                }
            }
            "fields" => {
                let Some(t) = v.as_table() else {
                    diags.push(Diagnostic::new("N0204", "fields must be a table").at(path));
                    continue;
                };
                for (field, rules) in t {
                    let Some(rules) = rules.as_table() else {
                        diags.push(
                            Diagnostic::new("N0204", "field rules are read and update")
                                .at(format!("{path}.{field}")),
                        );
                        continue;
                    };
                    for (k, v) in rules {
                        let fa = match k.as_str() {
                            "read" => FieldAction::Read,
                            "update" => FieldAction::Update,
                            _ => {
                                diags.push(
                                    Diagnostic::new("N0205", "field rules are read and update")
                                        .at(format!("{path}.{field}.{k}")),
                                );
                                continue;
                            }
                        };
                        match v.as_str() {
                            Some(src) => out.push(RawRule {
                                path: format!("{path}.{field}.{k}"),
                                target: Target::Field(field.clone(), fa),
                                deny: false,
                                source: src.to_string(),
                            }),
                            None => diags.push(
                                Diagnostic::new("N0201", "a rule is a CEL string")
                                    .at(format!("{path}.{field}.{k}")),
                            ),
                        }
                    }
                }
            }
            _ => diags.push(
                Diagnostic::new("N0206", format!("unknown access key `{key}`"))
                    .at(path)
                    .help("expected read, create, update, delete, deny or fields"),
            ),
        }
    }
    out
}

/// Type-check one CEL condition about a record of `model`, for properties
/// and tests.
pub fn check_expr(schema: &Schema, model: &str, src: &str) -> Result<Pred, Diagnostic> {
    let Some(m) = schema.models.get(model) else {
        let mut d = Diagnostic::new("N0220", format!("unknown model `{model}`"));
        if let Some(c) = closest(model, schema.models.keys().map(String::as_str)) {
            d = d.help(format!("did you mean `{c}`?"));
        }
        return Err(d);
    };
    let expr = cel::parse(src).map_err(|e| Diagnostic::new("N0211", format!("syntax: {e}")))?;
    Checker { schema, model: m }
        .pred(&expr)
        .map_err(|(msg, help)| {
            let mut d = Diagnostic::new("N0212", msg);
            if let Some(h) = help {
                d = d.help(h);
            }
            d
        })
}

/// Type-check every raw rule in the schema and store the Policy IR.
pub(crate) fn compile_rules(schema: &mut Schema) -> Vec<Diagnostic> {
    let mut diags = Vec::new();
    let names: Vec<String> = schema.models.keys().cloned().collect();
    for name in names {
        let raw = std::mem::take(&mut schema.models[&name].raw_rules);
        let mut access = Access::default();
        for r in raw {
            if let Target::Field(f, _) = &r.target {
                if !schema.models[&name].fields.contains_key(f) {
                    let m = &schema.models[&name];
                    let mut d = Diagnostic::new("N0210", format!("`{name}` has no field `{f}`"))
                        .at(r.path.clone());
                    if let Some(c) = closest(f, m.fields.keys().map(String::as_str)) {
                        d = d.help(format!("did you mean `{c}`?"));
                    }
                    diags.push(d);
                    continue;
                }
            }
            let expr = match cel::parse(&r.source) {
                Ok(e) => e,
                Err(e) => {
                    diags.push(Diagnostic::new("N0211", format!("syntax: {e}")).at(r.path.clone()));
                    continue;
                }
            };
            let checker = Checker {
                schema,
                model: &schema.models[&name],
            };
            let pred = match checker.pred(&expr) {
                Ok(p) => p,
                Err(msg) => {
                    let (msg, help) = msg;
                    let mut d = Diagnostic::new("N0212", msg).at(r.path.clone());
                    if let Some(h) = help {
                        d = d.help(h);
                    }
                    diags.push(d);
                    continue;
                }
            };
            let rule = match &r.target {
                Target::Action(a) => access.actions.entry(*a).or_default(),
                Target::Field(f, fa) => access
                    .fields
                    .entry(f.clone())
                    .or_default()
                    .entry(*fa)
                    .or_default(),
            };
            if r.deny {
                rule.deny = Some(pred);
                rule.deny_src = Some(r.source);
            } else {
                rule.allow = Some(pred);
                rule.allow_src = Some(r.source);
            }
        }
        schema.models[&name].access = access;
    }
    diags
}

// ---------------------------------------------------------------------------
// Type-checker: CEL expression -> Policy IR

#[derive(Clone, Debug, PartialEq)]
enum Ty {
    Bool,
    Num,
    Text,
    Enum(Vec<String>),
    /// Record of a model (principal models are also principals).
    Entity(String),
    Principal,
    Kind,
    Many(String),
    Json,
    Null,
}

impl Ty {
    fn name(&self) -> String {
        match self {
            Ty::Bool => "bool".into(),
            Ty::Num => "number".into(),
            Ty::Text => "text".into(),
            Ty::Enum(_) => "enum".into(),
            Ty::Entity(m) => m.clone(),
            Ty::Principal => "principal".into(),
            Ty::Kind => "principal kind".into(),
            Ty::Many(m) => format!("{m}[]"),
            Ty::Json => "json".into(),
            Ty::Null => "null".into(),
        }
    }
}

type CheckError = (String, Option<String>);

struct Checker<'a> {
    schema: &'a Schema,
    model: &'a Model,
}

fn fail<T>(msg: impl Into<String>) -> Result<T, CheckError> {
    Err((msg.into(), None))
}

impl Checker<'_> {
    fn is_principal(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Principal => true,
            Ty::Entity(m) => self
                .schema
                .models
                .get(m)
                .is_some_and(|m| m.principal.is_some()),
            _ => false,
        }
    }

    fn pred(&self, e: &Expr) -> Result<Pred, CheckError> {
        match e {
            Expr::Or(a, b) => Ok(Pred::or(vec![self.pred(a)?, self.pred(b)?])),
            Expr::And(a, b) => Ok(Pred::and(vec![self.pred(a)?, self.pred(b)?])),
            Expr::Not(a) => Ok(Pred::not(self.pred(a)?)),
            Expr::Bool(true) => Ok(Pred::True),
            Expr::Bool(false) => Ok(Pred::False),
            Expr::Call(name, args) => self.call(name, args),
            Expr::Cmp(l, op, r) => self.cmp(l, *op, r),
            Expr::In(l, r) => self.in_(l, r),
            Expr::Path(_) => {
                let (t, ty) = self.term(e)?;
                if ty != Ty::Bool {
                    return fail(format!("`{t}` is {}, not a condition", ty.name()));
                }
                Ok(Pred::Cmp {
                    lhs: t,
                    cmp: Op::Eq,
                    rhs: Term::Lit {
                        value: Lit::Bool(true),
                    },
                })
            }
            _ => fail("expected a condition"),
        }
    }

    fn call(&self, name: &str, args: &[Expr]) -> Result<Pred, CheckError> {
        match (name, args) {
            ("has_role", [Expr::Str(role)]) => {
                if !self.schema.roles.contains(role) {
                    let help = closest(role, self.schema.roles.iter().map(String::as_str))
                        .map(|c| format!("did you mean `{c}`?"))
                        .or_else(|| Some("declare it in roles = [...]".into()));
                    return Err((format!("unknown role `{role}`"), help));
                }
                Ok(Pred::HasRole { role: role.clone() })
            }
            ("has_role", _) => fail("has_role takes one role name, for example has_role('editor')"),
            ("has", [Expr::Path(p)]) => {
                let (path, _, optional) = self.path(p)?;
                if !optional {
                    return fail(format!(
                        "`{path}` is never empty, so has({path}) is always true"
                    ));
                }
                Ok(Pred::IsSet { path })
            }
            ("has", _) => fail("has takes a field path, for example has(manager)"),
            (other, _) => Err((
                format!("`{other}` is not supported in access rules"),
                Some(
                    "supported: has_role(name), has(field); other logic needs a policy function"
                        .into(),
                ),
            )),
        }
    }

    fn cmp(&self, l: &Expr, op: Op, r: &Expr) -> Result<Pred, CheckError> {
        let (lt, lty) = self.term(l)?;
        let (rt, rty) = self.term(r)?;
        let (lt, rt) = self.coerce(lt, &lty, rt, &rty, op)?;
        Ok(Pred::Cmp {
            lhs: lt,
            cmp: op,
            rhs: rt,
        })
    }

    /// Check two sides are comparable and turn enum and kind literals into
    /// checked values.
    fn coerce(
        &self,
        lt: Term,
        lty: &Ty,
        rt: Term,
        rty: &Ty,
        op: Op,
    ) -> Result<(Term, Term), CheckError> {
        let ordering = !matches!(op, Op::Eq | Op::Ne);
        let ok = match (lty, rty) {
            (Ty::Num, Ty::Num) => true,
            (Ty::Null, _) | (_, Ty::Null) => {
                return Err((
                    "comparing with null is not supported".into(),
                    Some("use has(field) or !has(field)".into()),
                ))
            }
            _ if ordering => {
                return fail(format!(
                    "`{}` only applies to numbers and times, not {} and {}",
                    op.symbol(),
                    lty.name(),
                    rty.name()
                ))
            }
            (Ty::Bool, Ty::Bool) | (Ty::Text, Ty::Text) => true,
            (Ty::Enum(vals), Ty::Text) | (Ty::Text, Ty::Enum(vals)) => {
                for t in [&lt, &rt] {
                    if let Term::Lit { value: Lit::Str(s) } = t {
                        if !vals.contains(s) {
                            return Err((
                                format!("`{s}` is not a value of this enum"),
                                Some(format!("values: {}", vals.join(", "))),
                            ));
                        }
                    }
                }
                matches!(lt, Term::Lit { .. }) || matches!(rt, Term::Lit { .. })
            }
            (Ty::Enum(a), Ty::Enum(b)) => a == b,
            (Ty::Kind, Ty::Text) | (Ty::Text, Ty::Kind) => {
                for t in [&lt, &rt] {
                    if let Term::Lit { value: Lit::Str(s) } = t {
                        if s != "user" && s != "device" {
                            return fail(format!("caller.kind is 'user' or 'device', not '{s}'"));
                        }
                    }
                }
                true
            }
            (a, b) if self.is_principal(a) && self.is_principal(b) => true,
            (Ty::Entity(a), Ty::Entity(b)) => a == b,
            _ => false,
        };
        if !ok {
            return fail(format!("cannot compare {} with {}", lty.name(), rty.name()));
        }
        Ok((lt, rt))
    }

    fn in_(&self, l: &Expr, r: &Expr) -> Result<Pred, CheckError> {
        let (lt, lty) = self.term(l)?;
        match r {
            Expr::List(items) => {
                let mut values = Vec::new();
                for it in items {
                    let v = match it {
                        Expr::Str(s) => Lit::Str(s.clone()),
                        Expr::Int(i) => Lit::Int(*i),
                        Expr::Bool(b) => Lit::Bool(*b),
                        _ => return fail("list items must be literals"),
                    };
                    let vty = match &v {
                        Lit::Str(_) => Ty::Text,
                        Lit::Int(_) => Ty::Num,
                        Lit::Bool(_) => Ty::Bool,
                    };
                    self.coerce(
                        lt.clone(),
                        &lty,
                        Term::Lit { value: v.clone() },
                        &vty,
                        Op::Eq,
                    )?;
                    values.push(v);
                }
                Ok(Pred::InList { term: lt, values })
            }
            Expr::Path(p) => {
                let (coll, ty, _) = self.path(p)?;
                let Ty::Many(target) = ty else {
                    return fail(format!("`{coll}` is not a list relation"));
                };
                let target_principal = self.is_principal(&Ty::Entity(target.clone()));
                let ok = match &lty {
                    Ty::Entity(m) => *m == target || (target_principal && self.is_principal(&lty)),
                    Ty::Principal => target_principal,
                    _ => false,
                };
                if !ok {
                    return fail(format!("{} cannot be in a list of {target}", lty.name()));
                }
                Ok(Pred::In { elem: lt, coll })
            }
            _ => fail("`in` needs a list relation or a list of literals"),
        }
    }

    fn term(&self, e: &Expr) -> Result<(Term, Ty), CheckError> {
        match e {
            Expr::Str(s) => Ok((
                Term::Lit {
                    value: Lit::Str(s.clone()),
                },
                Ty::Text,
            )),
            Expr::Int(i) => Ok((
                Term::Lit {
                    value: Lit::Int(*i),
                },
                Ty::Num,
            )),
            Expr::Bool(b) => Ok((
                Term::Lit {
                    value: Lit::Bool(*b),
                },
                Ty::Bool,
            )),
            Expr::Null => Ok((
                Term::Lit {
                    value: Lit::Bool(false),
                },
                Ty::Null,
            )),
            Expr::Add(a, b) | Expr::Sub(a, b) => {
                let (at, aty) = self.term(a)?;
                let (bt, bty) = self.term(b)?;
                if aty != Ty::Num || bty != Ty::Num {
                    return fail("+ and - apply to numbers, times and durations");
                }
                let t = if matches!(e, Expr::Add(..)) {
                    Term::Add {
                        lhs: Box::new(at),
                        rhs: Box::new(bt),
                    }
                } else {
                    Term::Sub {
                        lhs: Box::new(at),
                        rhs: Box::new(bt),
                    }
                };
                Ok((t, Ty::Num))
            }
            Expr::Call(name, args) if name == "duration" => match args.as_slice() {
                [Expr::Str(s)] => match parse_duration(s) {
                    Some(secs) => Ok((
                        Term::Lit {
                            value: Lit::Int(secs),
                        },
                        Ty::Num,
                    )),
                    None => fail(format!("bad duration `{s}`; use 30s, 15m, 24h or 7d")),
                },
                _ => fail("duration takes a string such as '24h'"),
            },
            Expr::Call(name, _) => Err((
                format!("`{name}` is not supported in access rules"),
                Some("supported: has_role(name), has(field), duration('24h')".into()),
            )),
            Expr::Path(p) => match p.first().map(String::as_str) {
                Some("caller") => match p.as_slice() {
                    [_] => Ok((Term::Caller, Ty::Principal)),
                    [_, k] if k == "kind" => Ok((Term::CallerKind, Ty::Kind)),
                    [_, k] if k == "id" => Ok((Term::Caller, Ty::Principal)),
                    _ => Err((
                        "caller exposes id and kind in this version".into(),
                        Some("attributes of the caller's record are planned".into()),
                    )),
                },
                Some("now") if p.len() == 1 => Ok((Term::Now, Ty::Num)),
                Some("record" | "id") if p.len() == 1 => {
                    Ok((Term::Record, Ty::Entity(self.model.name.clone())))
                }
                _ => {
                    let (path, ty, _) = self.path(p)?;
                    if matches!(ty, Ty::Many(_)) {
                        return fail(format!("`{path}` is a list; use `x in {path}`"));
                    }
                    if ty == Ty::Json {
                        return Err((
                            format!("`{path}` is json, which rules cannot read"),
                            Some("json values are outside the verified fragment".into()),
                        ));
                    }
                    Ok((Term::Field { path }, ty))
                }
            },
            _ => fail("expected a value"),
        }
    }

    /// Resolve a field path from the record. Returns the path, its type and
    /// whether any step is optional.
    fn path(&self, p: &[String]) -> Result<(Path, Ty, bool), CheckError> {
        let p: Vec<String> = match p.first().map(String::as_str) {
            Some("resource" | "record") if p.len() > 1 => p[1..].to_vec(),
            _ => p.to_vec(),
        };
        let mut model = self.model;
        let mut optional = false;
        for (i, seg) in p.iter().enumerate() {
            let Some(f) = model.fields.get(seg) else {
                let help = closest(seg, model.fields.keys().map(String::as_str))
                    .map(|c| format!("did you mean `{c}`?"));
                return Err((format!("`{}` has no field `{seg}`", model.name), help));
            };
            optional |= f.optional;
            let last = i + 1 == p.len();
            let ty = match &f.ty {
                FieldType::Scalar { scalar } => match scalar {
                    Scalar::Bool => Ty::Bool,
                    Scalar::Text | Scalar::Uuid => Ty::Text,
                    Scalar::Json => Ty::Json,
                    s if s.is_numeric() => Ty::Num,
                    _ => Ty::Text,
                },
                FieldType::Enum { values } => Ty::Enum(values.clone()),
                FieldType::Ref { target } => {
                    if !last {
                        model = &self.schema.models[target];
                        continue;
                    }
                    Ty::Entity(target.clone())
                }
                FieldType::PrincipalRef => Ty::Principal,
                FieldType::Many { target, .. } => Ty::Many(target.clone()),
                FieldType::Roles => return fail("roles are read with has_role(name)"),
            };
            if !last {
                return fail(format!("`{seg}` is not a reference, so it has no fields"));
            }
            return Ok((Path(p.clone()), ty, optional));
        }
        fail("empty path")
    }
}

fn parse_duration(s: &str) -> Option<i64> {
    let (num, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit())?);
    let n: i64 = num.parse().ok()?;
    let mul = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86400,
        _ => return None,
    };
    Some(n * mul)
}

#[cfg(test)]
mod tests {
    use crate::schema::{compile, Source};

    fn compile_err(text: &str) -> Vec<String> {
        let c = compile(&[Source {
            name: "a.toml".into(),
            text: text.into(),
        }]);
        c.diagnostics.into_iter().map(|d| d.to_string()).collect()
    }

    const BASE: &str = r#"
        tenant = "Workspace"
        roles = ["admin", "editor", "viewer"]
        [model.Workspace.fields]
        name = "text"
        [model.Project.fields]
        workspace = "Workspace"
        owner = "User"
        members = "User[]"
        status = { enum = ["draft", "active"] }
        budget = "money?"
    "#;

    #[test]
    fn accepts_the_fragment() {
        let text = format!(
            "{BASE}\n[model.Project.access]\nread = \"caller in members || has_role('viewer')\"\nupdate = \"caller == owner && status != 'active' && budget > 10\"\n"
        );
        assert!(compile_err(&text).is_empty(), "{:?}", compile_err(&text));
    }

    #[test]
    fn rejects_outside_the_fragment() {
        for (rule, needle) in [
            ("has_role('auditor')", "unknown role"),
            ("status == 'gone'", "not a value of this enum"),
            ("ownr == caller", "did you mean `owner`"),
            ("size(members) > 2", "not supported"),
            ("owner > caller", "only applies to numbers"),
            ("members == caller", "is a list"),
        ] {
            let text = format!("{BASE}\n[model.Project.access]\nread = \"{rule}\"\n");
            let errs = compile_err(&text);
            assert!(errs.iter().any(|e| e.contains(needle)), "{rule}: {errs:?}");
        }
    }
}
