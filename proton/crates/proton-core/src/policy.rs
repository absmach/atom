//! The Policy IR every backend (evaluator, SQL, SMT) is generated from.
//! Rules are Cedar policies; `cedar.rs` validates them and translates them
//! into this IR.

use crate::schema::Lit;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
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
    /// An action of the app's own, declared in its schema: `publish`.
    Custom(String),
}

impl Target {
    /// Its action as a policy names it: `update.budget`.
    pub fn id(&self) -> String {
        match self {
            Target::Action(a) => a.as_str().into(),
            Target::Field(name, fa) => format!("{}.{name}", fa.as_action().as_str()),
            Target::Custom(name) => name.clone(),
        }
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Target::Action(a) => write!(f, "{}", a.as_str()),
            Target::Field(name, fa) => write!(f, "{} .{name}", fa.as_action().as_str()),
            Target::Custom(name) => write!(f, "{name}"),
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

/// A Cedar policy as written, before validation, with where it came from.
#[derive(Clone, Debug)]
pub struct RawRule {
    /// File and policy, for diagnostics: `schema/access.cedar policy 2`.
    pub path: String,
    pub source: String,
    /// For a grant template (`@grant("viewer")`), its name: the rule holds
    /// where a grant of it links the caller to the record.
    pub grant: Option<String>,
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
    /// Rules of the app's own actions, by name.
    pub custom: BTreeMap<String, Rule>,
}

impl Access {
    pub fn action(&self, a: Action) -> Option<&Rule> {
        self.actions.get(&a)
    }

    pub fn field(&self, f: &str, fa: FieldAction) -> Option<&Rule> {
        self.fields.get(f)?.get(&fa)
    }

    pub fn custom(&self, name: &str) -> Option<&Rule> {
        self.custom.get(name)
    }

    /// The target's own rule (a field's, without its record action's).
    pub fn rule(&self, t: &Target) -> Option<&Rule> {
        match t {
            Target::Action(a) => self.action(*a),
            Target::Field(f, fa) => self.field(f, *fa),
            Target::Custom(n) => self.custom(n),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.actions.is_empty() && self.fields.is_empty() && self.custom.is_empty()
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
    /// The caller holds this role of the platform, held outside any tenant
    /// (Atom's `atom-admin`): `context.platform_roles.contains("atom-admin")`.
    PlatformRole {
        role: String,
    },
    /// A request attribute the app declares on its action (`subtopic` on
    /// `publish`) equals `value`, or with `like`, matches it as a Cedar
    /// pattern (`*` any text, `\*` a star): `context.subtopic like "telemetry/*"`.
    Context {
        name: String,
        like: bool,
        value: String,
    },
    /// Every sum here stays inside 64 bits. The compiler puts one beside each
    /// policy that adds fields (see [`Pred::kept_in_range`]).
    Fits {
        sums: Vec<Term>,
    },
    /// A live grant of template `grant` gives the caller this record: on the
    /// record itself, a parent of it, or its tenant. Grants are data (rows
    /// admins add at runtime); the template that gives them meaning is code.
    Granted {
        grant: String,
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
    /// `context.weekday`, `context.hour` or `context.minute`: the calendar
    /// at `now` in the tenant's time zone.
    Clock {
        part: crate::clock::Part,
    },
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

    /// Whether it holds only while one of the app's operations runs.
    pub fn in_operation(&self) -> bool {
        match self {
            Pred::Context { name, value, like } => is_atoms(name) && !like && !value.is_empty(),
            Pred::And { args } => args.iter().any(Pred::in_operation),
            Pred::Or { args } => !args.is_empty() && args.iter().all(Pred::in_operation),
            _ => false,
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn not(p: Pred) -> Pred {
        Pred::Not { arg: Box::new(p) }
    }

    /// A policy's condition, made safe for sums: a permit needs its sums to
    /// fit, a forbid holds when they do not. So a sum past 64 bits never gives
    /// access. It is about the whole policy, not one comparison: under a `!` a
    /// comparison that fails would allow. Cedar reports an error and skips the
    /// policy, forbids too, and so may only allow more.
    pub fn kept_in_range(self, deny: bool) -> Pred {
        let mut sums = Vec::new();
        self.sums(&mut sums);
        if sums.is_empty() {
            return self;
        }
        let fits = Pred::Fits { sums };
        match deny {
            true => Pred::or(vec![Pred::not(fits), self]),
            false => Pred::and(vec![fits, self]),
        }
    }

    /// Every sum the predicate makes with a field in it, inner ones too: an
    /// inner one may leave the range where the whole does not.
    pub fn sums(&self, out: &mut Vec<Term>) {
        fn term(t: &Term, out: &mut Vec<Term>) {
            if let Term::Add { lhs, rhs } | Term::Sub { lhs, rhs } = t {
                if t.reads_row() && !out.contains(t) {
                    out.push(t.clone());
                }
                term(lhs, out);
                term(rhs, out);
            }
        }
        match self {
            Pred::And { args } | Pred::Or { args } => args.iter().for_each(|a| a.sums(out)),
            Pred::Not { arg } => arg.sums(out),
            Pred::Cmp { lhs, rhs, .. } => {
                term(lhs, out);
                term(rhs, out);
            }
            Pred::InList { term: t, .. } => term(t, out),
            _ => {}
        }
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

    /// The request-attribute tests a predicate makes: name, `like`, value.
    pub fn contexts(&self, out: &mut BTreeSet<(String, bool, String)>) {
        match self {
            Pred::And { args } | Pred::Or { args } => args.iter().for_each(|a| a.contexts(out)),
            Pred::Not { arg } => arg.contexts(out),
            Pred::Context { name, like, value } => {
                out.insert((name.clone(), *like, value.clone()));
            }
            _ => {}
        }
    }

    /// Platform roles a predicate names.
    pub fn platform_roles(&self, out: &mut BTreeSet<String>) {
        match self {
            Pred::And { args } | Pred::Or { args } => {
                args.iter().for_each(|a| a.platform_roles(out))
            }
            Pred::Not { arg } => arg.platform_roles(out),
            Pred::PlatformRole { role } => {
                out.insert(role.clone());
            }
            _ => {}
        }
    }

    /// First field of every path the predicate reads.
    pub fn fields(&self, out: &mut BTreeSet<String>) {
        let mut paths = BTreeSet::new();
        self.paths(&mut paths);
        out.extend(paths.into_iter().map(|p| p[0].clone()));
    }

    /// Every path from the record that it reads, in full.
    pub fn paths(&self, out: &mut BTreeSet<Vec<String>>) {
        fn term(t: &Term, out: &mut BTreeSet<Vec<String>>) {
            match t {
                Term::Field { path } => {
                    out.insert(path.0.clone());
                }
                Term::Add { lhs, rhs } | Term::Sub { lhs, rhs } => {
                    term(lhs, out);
                    term(rhs, out);
                }
                _ => {}
            }
        }
        match self {
            Pred::And { args } | Pred::Or { args } => args.iter().for_each(|a| a.paths(out)),
            Pred::Not { arg } => arg.paths(out),
            Pred::Cmp { lhs, rhs, .. } => {
                term(lhs, out);
                term(rhs, out);
            }
            Pred::In { elem, coll } => {
                term(elem, out);
                out.insert(coll.0.clone());
            }
            Pred::InList { term: t, .. } => term(t, out),
            Pred::Fits { sums } => sums.iter().for_each(|t| term(t, out)),
            Pred::IsSet { path } => {
                out.insert(path.0.clone());
            }
            _ => {}
        }
    }

    /// Whether a grant can decide it.
    pub fn granted(&self) -> bool {
        let mut any = BTreeSet::new();
        self.templates(&mut any);
        !any.is_empty()
    }

    /// The grant templates it asks about.
    pub fn templates(&self, out: &mut BTreeSet<String>) {
        match self {
            Pred::And { args } | Pred::Or { args } => args.iter().for_each(|a| a.templates(out)),
            Pred::Not { arg } => arg.templates(out),
            Pred::Granted { grant } => {
                out.insert(grant.clone());
            }
            _ => {}
        }
    }
}

impl Term {
    /// Whether the term depends on the record.
    pub fn reads_row(&self) -> bool {
        match self {
            Term::Field { .. } | Term::Record => true,
            Term::Add { lhs, rhs } | Term::Sub { lhs, rhs } => lhs.reads_row() || rhs.reads_row(),
            _ => false,
        }
    }

    /// What a sum adds up.
    pub fn parts(&self) -> Vec<&Term> {
        match self {
            Term::Add { lhs, rhs } | Term::Sub { lhs, rhs } => {
                let mut out = lhs.parts();
                out.extend(rhs.parts());
                out
            }
            t => vec![t],
        }
    }
}

/// How a platform role is named in a set of roles a plan is folded with.
pub fn platform_key(role: &str) -> String {
    format!("platform:{role}")
}

/// The request attribute that names the operation a request runs in
/// (`Item.reserve`), empty outside one: `context.operation == "Item.reserve"`.
/// The runtime sets it, on every action. It never comes from a client.
pub const OPERATION: &str = "operation";

/// The one that names the function which called that operation
/// (`Order.checkout`), empty where none did.
pub const FUNCTION: &str = "function";

/// Whether the runtime alone sets the request attribute `name`.
pub fn is_atoms(name: &str) -> bool {
    matches!(name, OPERATION | FUNCTION)
}

/// How a request attribute rides in a set of roles a plan is folded with.
pub fn context_key(name: &str, value: &str) -> String {
    format!("context:{name}={value}")
}

/// Whether `text` matches the Cedar `like` pattern `pattern`: `*` is any
/// text, `\*` a star.
pub fn like(text: &str, pattern: &str) -> bool {
    // The pattern's pieces between unescaped stars, unescaped.
    let mut parts = vec![String::new()];
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => parts
                .last_mut()
                .expect("one part")
                .push(chars.next().unwrap_or('\\')),
            '*' => parts.push(String::new()),
            c => parts.last_mut().expect("one part").push(c),
        }
    }
    let (first, rest) = parts.split_first().expect("one part");
    let Some(mut left) = text.strip_prefix(first.as_str()) else {
        return false;
    };
    let Some((last, middle)) = rest.split_last() else {
        return left.is_empty();
    };
    for part in middle {
        match left.find(part.as_str()) {
            Some(i) => left = &left[i + part.len()..],
            None => return false,
        }
    }
    left.len() >= last.len() && left.ends_with(last.as_str())
}

impl Pred {
    /// Whether a request with the attributes `context` satisfies a
    /// [`Pred::Context`]; an attribute the request lacks is empty.
    pub fn context_holds(
        name: &str,
        like_: bool,
        value: &str,
        context: &std::collections::BTreeMap<String, String>,
    ) -> bool {
        let v = context.get(name).map_or("", String::as_str);
        match like_ {
            true => like(v, value),
            false => v == value,
        }
    }
}

/// Simplify a predicate once the caller's roles are known: `has_role`
/// becomes true or false and constants propagate.
pub fn fold(p: &Pred, roles: &BTreeSet<String>) -> Pred {
    simplify(p, roles, true)
}

/// [`fold`] for any request of a caller with these roles: what the rules ask
/// of the request itself stays.
pub fn fold_roles(p: &Pred, roles: &BTreeSet<String>) -> Pred {
    simplify(p, roles, false)
}

fn simplify(p: &Pred, roles: &BTreeSet<String>, request: bool) -> Pred {
    match p {
        // A caller's platform roles ride in the same set, as `platform:<role>`.
        Pred::PlatformRole { role } => {
            if roles.contains(&platform_key(role)) {
                Pred::True
            } else {
                Pred::False
            }
        }
        Pred::HasRole { role } => {
            if roles.contains(role) {
                Pred::True
            } else {
                Pred::False
            }
        }
        // And the request's attributes, as `context:<name>=<value>`.
        Pred::Context { name, like, value } if request => {
            let prefix = context_key(name, "");
            let context: std::collections::BTreeMap<String, String> = roles
                .iter()
                .filter_map(|k| Some((name.clone(), k.strip_prefix(&prefix)?.to_string())))
                .collect();
            if Pred::context_holds(name, *like, value, &context) {
                Pred::True
            } else {
                Pred::False
            }
        }
        Pred::And { args } => {
            let mut out = Vec::new();
            for a in args {
                match simplify(a, roles, request) {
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
                match simplify(a, roles, request) {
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
        Pred::Not { arg } => match simplify(arg, roles, request) {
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
            Term::Lit { value: Lit::Str(s) } => write!(f, "{s:?}"),
            Term::Lit { value } => write!(f, "{value}"),
            Term::Now => write!(f, "context.now"),
            Term::Clock { part } => write!(f, "context.{}", part.name()),
            Term::Add { lhs, rhs } => write!(f, "{lhs} + {rhs}"),
            Term::Sub { lhs, rhs } => match **rhs {
                Term::Add { .. } | Term::Sub { .. } => write!(f, "{lhs} - ({rhs})"),
                _ => write!(f, "{lhs} - {rhs}"),
            },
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
            Pred::PlatformRole { role } => write!(f, "context.platform_roles.contains({role:?})"),
            Pred::Context {
                name,
                like: false,
                value,
            } => write!(f, "context.{name} == {value:?}"),
            Pred::Context {
                name,
                like: true,
                value,
            } => write!(f, "context.{name} like {value:?}"),
            Pred::Granted { grant } => write!(f, "granted({grant:?})"),
            Pred::Fits { sums } => {
                let sums: Vec<String> = sums.iter().map(|s| s.to_string()).collect();
                write!(f, "fits({})", sums.join(", "))
            }
            Pred::IsSet { path } => match path.0.split_last() {
                Some((last, [])) => write!(f, "resource has {last}"),
                Some((last, prefix)) => write!(f, "resource.{} has {last}", prefix.join(".")),
                None => write!(f, "true"),
            },
        }
    }
}

#[cfg(test)]
mod like_tests {
    #[test]
    fn like_matches_cedar_patterns() {
        use super::like;
        assert!(like("telemetry/temp", "telemetry/*"));
        assert!(like("telemetry", "telemetry*"));
        assert!(!like("control/x", "telemetry/*"));
        assert!(like("a/b/c", "*/b/*"));
        assert!(like("ab", "a*b"));
        assert!(!like("a", "a*a"));
        assert!(like("x*y", "x\\*y"));
        assert!(!like("xzy", "x\\*y"));
        assert!(like("exact", "exact") && !like("exactly", "exact"));
    }
}
