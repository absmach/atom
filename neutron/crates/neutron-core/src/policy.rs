//! Access rules: reading them from TOML, and the Policy IR every backend
//! (evaluator, SQL, SMT) is generated from. Rules are Cedar; `cedar.rs`
//! validates them and translates them into this IR.

use crate::diag::Diagnostic;
use crate::schema::Lit;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Op {
    pub fn symbol(self) -> &'static str {
        match self {
            Op::Eq => "==",
            Op::Ne => "!=",
            Op::Lt => "<",
            Op::Le => "<=",
            Op::Gt => ">",
            Op::Ge => ">=",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawKind {
    /// A Cedar condition for `target`: `read = "principal == resource.owner"`.
    Cond,
    /// Full Cedar policies: `cedar = '''forbid (...) when { ... };'''`.
    /// `target` is unused; each policy names its action.
    Block,
}

/// A rule as written, before validation.
#[derive(Clone, Debug)]
pub struct RawRule {
    pub path: String,
    pub kind: RawKind,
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
    /// Cedar notation.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Term::Field { path } => write!(f, "resource.{path}"),
            Term::Record => write!(f, "resource"),
            Term::Caller => write!(f, "principal"),
            Term::CallerKind => write!(f, "principal kind"),
            Term::Lit { value: Lit::Str(s) } => write!(f, "\"{s}\""),
            Term::Lit { value } => write!(f, "{value}"),
            Term::Now => write!(f, "context.now"),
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
                Pred::True | Pred::False => write!(f, "!{arg}"),
                _ => write!(f, "!({arg})"),
            },
            Pred::Cmp {
                lhs: Term::CallerKind,
                cmp,
                rhs: Term::Lit { value: Lit::Str(k) },
            } => {
                let not = if *cmp == Op::Ne { "!" } else { "" };
                write!(f, "{not}(principal is {k})")
            }
            Pred::Cmp { lhs, cmp, rhs } => write!(f, "{lhs} {} {rhs}", cmp.symbol()),
            Pred::In { elem, coll } => write!(f, "resource.{coll}.contains({elem})"),
            Pred::InList { term, values } => {
                let vals: Vec<String> = values
                    .iter()
                    .map(|v| Term::Lit { value: v.clone() }.to_string())
                    .collect();
                write!(f, "[{}].contains({term})", vals.join(", "))
            }
            Pred::HasRole { role } => write!(f, "principal in tenant.{role}"),
            Pred::IsSet { path } => match path.0.split_last() {
                Some((last, [])) => write!(f, "resource has {last}"),
                Some((last, prefix)) => write!(f, "resource.{} has {last}", prefix.join(".")),
                None => write!(f, "true"),
            },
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
                    kind: RawKind::Cond,
                    target: Target::Action(a),
                    deny: false,
                    source: src.to_string(),
                }),
                None => diags
                    .push(Diagnostic::new("N0201", "a rule is a Cedar condition string").at(path)),
            }
            continue;
        }
        match key.as_str() {
            "cedar" => match v.as_str() {
                Some(src) => out.push(RawRule {
                    path,
                    kind: RawKind::Block,
                    target: Target::Action(Action::Read),
                    deny: false,
                    source: src.to_string(),
                }),
                None => diags.push(
                    Diagnostic::new("N0201", "`cedar` holds Cedar policies as a string").at(path),
                ),
            },
            "deny" => {
                let Some(t) = v.as_table() else {
                    diags.push(Diagnostic::new("N0202", "deny must be a table of rules").at(path));
                    continue;
                };
                for (k, v) in t {
                    match (Action::parse(k), v.as_str()) {
                        (Some(a), Some(src)) => out.push(RawRule {
                            path: format!("{path}.{k}"),
                            kind: RawKind::Cond,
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
                                kind: RawKind::Cond,
                                target: Target::Field(field.clone(), fa),
                                deny: false,
                                source: src.to_string(),
                            }),
                            None => diags.push(
                                Diagnostic::new("N0201", "a rule is a Cedar condition string")
                                    .at(format!("{path}.{field}.{k}")),
                            ),
                        }
                    }
                }
            }
            _ => diags.push(
                Diagnostic::new("N0206", format!("unknown access key `{key}`"))
                    .at(path)
                    .help("expected read, create, update, delete, deny, fields or cedar"),
            ),
        }
    }
    out
}
