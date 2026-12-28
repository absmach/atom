//! Reference evaluator. Decides one request against concrete records and
//! records why, step by step. Counterexamples from the solver are replayed
//! here, and the SQL sandbox is compared against it.

use crate::policy::Op;
use crate::policy::{Action, FieldAction, Path, Pred, Rule, Target, Term};
use crate::schema::{FieldType, Lit, Model, PrincipalKind, Schema, Scope};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// A value stored in a record.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Val {
    Null,
    Bool(bool),
    Int(i64),
    Str(String),
    Ent(Ent),
    List(Vec<Ent>),
    Roles(Vec<String>),
}

impl From<&Lit> for Val {
    fn from(l: &Lit) -> Self {
        match l {
            Lit::Bool(b) => Self::Bool(*b),
            Lit::Int(i) => Self::Int(*i),
            Lit::Str(s) => Self::Str(s.clone()),
        }
    }
}

/// Reference to a record.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Ent {
    pub model: String,
    pub id: i64,
}

pub type Record = BTreeMap<String, Val>;

/// Records by model and id.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct World {
    pub records: BTreeMap<String, BTreeMap<i64, Record>>,
    /// Grants admins made: rows of the `grants` table.
    #[serde(default)]
    pub grants: Vec<Grant>,
}

/// One grant: template `grant`, or every template of custom role `role` (a
/// `GrantRole` id), links `principal` to `resource` (a record or one of its
/// parents) until `expires`, in seconds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    #[serde(default)]
    pub grant: Option<String>,
    #[serde(default)]
    pub role: Option<i64>,
    pub principal: Ent,
    pub resource: Ent,
    #[serde(default)]
    pub expires: Option<i64>,
}

impl World {
    /// With the record `e` in it.
    pub fn add(&mut self, e: &Ent, record: &Record) {
        let of = self.records.entry(e.model.clone()).or_default();
        of.insert(e.id, record.clone());
    }

    /// Make every set say what its join table holds. Two sets may share one
    /// (`Person.teams` and `Team.members`), and the join model may have records
    /// of its own: each link, wherever it is written, is in both sets.
    pub fn link_sets(&mut self, schema: &Schema) {
        // A link: the join model, and the id in each of its two columns.
        let mut links: BTreeSet<(&str, [(&str, i64); 2])> = BTreeSet::new();
        let link = |through, a: (_, i64), b: (_, i64)| {
            let mut ends = [a, b];
            ends.sort_unstable();
            (through, ends)
        };
        let sets: Vec<_> = schema
            .models
            .values()
            .flat_map(|m| m.fields.values().map(move |f| (m, f)))
            .filter_map(|(m, f)| match &f.ty {
                FieldType::Many {
                    target,
                    through,
                    self_column,
                    target_column,
                } => Some((m, f, target, through, self_column, target_column)),
                _ => None,
            })
            .collect();
        for (m, f, _, through, own, other) in &sets {
            for (id, rec) in self.records.get(&m.name).into_iter().flatten() {
                if let Some(Val::List(items)) = rec.get(&f.name) {
                    links.extend(
                        items
                            .iter()
                            .map(|e| link(through.as_str(), (own.as_str(), *id), (other, e.id))),
                    );
                }
            }
            let Some(join) = schema.models.get(*through) else {
                continue;
            };
            let end = |rec: &Record, column: &str| {
                let f = join.fields.values().find(|f| f.column == column)?;
                match rec.get(&f.name)? {
                    Val::Int(id) => Some(*id),
                    Val::Ent(e) => Some(e.id),
                    _ => None,
                }
            };
            for rec in self
                .records
                .get(*through)
                .into_iter()
                .flat_map(|r| r.values())
            {
                if let (Some(a), Some(b)) = (end(rec, own), end(rec, other)) {
                    links.insert(link(through.as_str(), (own.as_str(), a), (other, b)));
                }
            }
        }
        for (m, f, target, through, own, other) in &sets {
            for (id, rec) in self.records.get_mut(&m.name).into_iter().flatten() {
                let mut items = match rec.get(&f.name) {
                    Some(Val::List(items)) => items.clone(),
                    _ => Vec::new(),
                };
                for (_, ends) in links.iter().filter(|(t, _)| t == through) {
                    let id_in = |c: &str| ends.iter().find(|(e, _)| *e == c).map(|(_, id)| *id);
                    if id_in(own) == Some(*id) {
                        if let Some(id) = id_in(other) {
                            let e = Ent {
                                model: target.to_string(),
                                id,
                            };
                            if !items.contains(&e) {
                                items.push(e);
                            }
                        }
                    }
                }
                if !items.is_empty() {
                    rec.insert(f.name.clone(), Val::List(items));
                }
            }
        }
    }

    pub fn get(&self, e: &Ent) -> Option<&Record> {
        self.records.get(&e.model)?.get(&e.id)
    }

    /// Whether grant `g` gives template `grant`: by name, or through its
    /// custom role.
    pub fn gives(&self, g: &Grant, grant: &str) -> bool {
        g.grant.as_deref() == Some(grant)
            || g.role.is_some_and(|r| {
                self.records
                    .get(crate::schema::GRANT_ROLE_TEMPLATE)
                    .is_some_and(|rows| {
                        rows.values().any(|t| {
                            t.get("role") == Some(&Val::Int(r))
                                && t.get("grant") == Some(&Val::Str(grant.into()))
                        })
                    })
            })
    }

    pub fn insert(&mut self, model: &str, id: i64, rec: Record) {
        self.records
            .entry(model.to_string())
            .or_default()
            .insert(id, rec);
    }
}

/// Who is asking, in which tenant, holding which roles.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Request {
    pub caller: Ent,
    pub tenant: Option<i64>,
    /// Roles held directly (closure is applied by the evaluator).
    pub roles: BTreeSet<String>,
    /// Whether the caller is a member of the tenant.
    pub member: bool,
    pub now: i64,
    /// The calendar at `now` in the tenant's time zone. Required: a
    /// default would be a calendar `now` does not show.
    pub clock: crate::clock::Clock,
    /// Roles the caller holds on the platform, outside any tenant (Atom's
    /// `atom-admin`).
    #[serde(default)]
    pub platform_roles: BTreeSet<String>,
    /// The request's attributes, as the app declares them on its actions
    /// (a topic's `subtopic` on `publish`).
    #[serde(default)]
    pub context: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Trace {
    pub label: String,
    pub value: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Trace>,
}

impl Trace {
    fn leaf(label: impl Into<String>, value: bool) -> Trace {
        Trace {
            label: label.into(),
            value,
            children: Vec::new(),
        }
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        self.render_into(&mut out, 0);
        out
    }

    fn render_into(&self, out: &mut String, depth: usize) {
        let mark = if self.value { "✓" } else { "✗" };
        out.push_str(&format!("{}{mark} {}\n", "  ".repeat(depth), self.label));
        for c in &self.children {
            c.render_into(out, depth + 1);
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Decision {
    pub allowed: bool,
    pub trace: Trace,
}

/// The model name used for a principal kind in this schema.
pub fn principal_model(schema: &Schema, kind: &PrincipalKind) -> String {
    schema
        .principal_models()
        .find(|m| m.principal.as_ref() == Some(kind))
        .map(|m| m.name.clone())
        .unwrap_or_else(|| {
            // A built-in not in this schema: `user` is `User`.
            let mut c = kind.as_str().chars();
            c.next().map_or_else(String::new, |f| {
                f.to_ascii_uppercase().to_string() + c.as_str()
            })
        })
}

pub struct Evaluator<'a> {
    pub schema: &'a Schema,
    pub world: &'a World,
    pub req: &'a Request,
    roles: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq)]
enum V {
    Unset,
    Bool(bool),
    Int(i64),
    Str(String),
    Ent(Ent),
}

impl<'a> Evaluator<'a> {
    pub fn new(schema: &'a Schema, world: &'a World, req: &'a Request) -> Self {
        let roles = if req.member {
            schema.role_closure(&req.roles.iter().cloned().collect::<Vec<_>>())
        } else {
            BTreeSet::new()
        };
        Evaluator {
            schema,
            world,
            req,
            roles,
        }
    }

    /// Decide `action` on `record` of `model`.
    pub fn decide(&self, model: &str, action: Action, id: i64) -> Decision {
        let m = &self.schema.models[model];
        let ent = Ent {
            model: model.to_string(),
            id,
        };
        self.decide_rule(
            m,
            &ent,
            action.as_str().to_string(),
            m.access.action(action),
        )
    }

    /// Decide any target: a record action, a field action or one of the
    /// app's own actions.
    pub fn decide_target(&self, model: &str, target: &Target, id: i64) -> Decision {
        match target {
            Target::Action(a) => self.decide(model, *a, id),
            Target::Field(f, fa) => self.decide_field(model, f, *fa, id),
            Target::Custom(n) => {
                let m = &self.schema.models[model];
                let ent = Ent {
                    model: model.to_string(),
                    id,
                };
                self.decide_rule(m, &ent, n.clone(), m.access.custom(n))
            }
        }
    }

    /// Decide reading or updating one field: the action must be allowed and
    /// the field rule, when there is one, must hold.
    pub fn decide_field(&self, model: &str, field: &str, fa: FieldAction, id: i64) -> Decision {
        let m = &self.schema.models[model];
        let base = self.decide(model, fa.as_action(), id);
        let Some(rule) = m.access.field(field, fa) else {
            return base;
        };
        let ent = Ent {
            model: model.to_string(),
            id,
        };
        let fd = self.decide_rule(
            m,
            &ent,
            format!("{} .{field}", fa.as_action().as_str()),
            Some(rule),
        );
        let allowed = base.allowed && fd.allowed;
        Decision {
            allowed,
            trace: Trace {
                label: format!("{} {model}.{field}", fa.as_action().as_str()),
                value: allowed,
                children: vec![base.trace, fd.trace],
            },
        }
    }

    fn decide_rule(&self, m: &Model, ent: &Ent, label: String, rule: Option<&Rule>) -> Decision {
        let mut children = Vec::new();
        let rec_exists = self.world.get(ent).is_some();
        children.push(Trace::leaf(
            format!("record {}#{} exists", ent.model, ent.id),
            rec_exists,
        ));
        let guard = self.guard(m, ent);
        let guard_ok = guard.value;
        children.push(guard);
        let mut allowed = rec_exists && guard_ok;
        match rule {
            None | Some(Rule { allow: None, .. }) => {
                children.push(Trace::leaf("no allow rule: denied by default", false));
                allowed = false;
            }
            Some(r) => {
                if let Some(a) = &r.allow {
                    let t = self.pred(a, ent);
                    allowed &= t.value;
                    children.push(Trace {
                        label: format!("allow: {}", r.allow_src.as_deref().unwrap_or("")),
                        value: t.value,
                        children: vec![t],
                    });
                }
                if let Some(d) = &r.deny {
                    let t = self.pred(d, ent);
                    allowed &= !t.value;
                    children.push(Trace {
                        label: format!("deny: {}", r.deny_src.as_deref().unwrap_or("")),
                        value: !t.value,
                        children: vec![t],
                    });
                }
            }
        }
        Decision {
            allowed,
            trace: Trace {
                label: format!("{label} {}#{}", ent.model, ent.id),
                value: allowed,
                children,
            },
        }
    }

    /// Who passes a tenant's guard: its members, and a caller holding a
    /// platform role the rules name.
    fn admitted(&self) -> Trace {
        if self.req.member {
            return Trace::leaf("caller is a member", true);
        }
        match self
            .schema
            .platform_roles()
            .into_iter()
            .find(|r| self.req.platform_roles.contains(r))
        {
            Some(r) => Trace::leaf(format!("caller holds the platform role {r}"), true),
            None => Trace::leaf("caller is a member", false),
        }
    }

    fn guard(&self, m: &Model, ent: &Ent) -> Trace {
        let mark = m.deleted().map(|f| Path(vec![f.name.clone()]));
        if mark.is_some_and(|f| !matches!(self.path(ent, &f), V::Unset)) {
            return Trace::leaf("record is not deleted", false);
        }
        let admitted = self.admitted();
        match &m.scope {
            Scope::Global => Trace::leaf("global model: no tenant guard", true),
            Scope::TenantRoot => {
                let ok = self.req.tenant == Some(ent.id) && admitted.value;
                Trace {
                    label: "tenant guard".into(),
                    value: ok,
                    children: vec![
                        Trace::leaf(
                            "record is the request tenant",
                            self.req.tenant == Some(ent.id),
                        ),
                        admitted,
                    ],
                }
            }
            Scope::Tenant { field } => {
                let t = match self.path(ent, &Path(vec![field.clone()])) {
                    V::Ent(e) => Some(e.id),
                    _ => None,
                };
                // With no tenant, the request reaches records outside any.
                if self.req.tenant.is_none() {
                    let outside = t.is_none() && self.schema.may_be_outside(m);
                    return Trace::leaf("record is outside any tenant, as the request is", outside);
                }
                let same = t.is_some() && t == self.req.tenant;
                Trace {
                    label: "tenant guard".into(),
                    value: same && admitted.value,
                    children: vec![
                        Trace::leaf(format!("{field} is the request tenant"), same),
                        admitted,
                    ],
                }
            }
        }
    }

    fn pred(&self, p: &Pred, ent: &Ent) -> Trace {
        match p {
            Pred::True => Trace::leaf("true", true),
            Pred::False => Trace::leaf("false", false),
            Pred::And { args } => {
                let children: Vec<Trace> = args.iter().map(|a| self.pred(a, ent)).collect();
                Trace {
                    label: p.to_string(),
                    value: children.iter().all(|c| c.value),
                    children,
                }
            }
            Pred::Or { args } => {
                let children: Vec<Trace> = args.iter().map(|a| self.pred(a, ent)).collect();
                Trace {
                    label: p.to_string(),
                    value: children.iter().any(|c| c.value),
                    children,
                }
            }
            Pred::Not { arg } => {
                let c = self.pred(arg, ent);
                Trace {
                    label: p.to_string(),
                    value: !c.value,
                    children: vec![c],
                }
            }
            Pred::HasRole { role } => Trace::leaf(p.to_string(), self.roles.contains(role)),
            Pred::PlatformRole { role } => {
                Trace::leaf(p.to_string(), self.req.platform_roles.contains(role))
            }
            Pred::Context { name, like, value } => Trace::leaf(
                p.to_string(),
                Pred::context_holds(name, *like, value, &self.req.context),
            ),
            Pred::Fits { sums } => Trace::leaf(
                p.to_string(),
                sums.iter().all(|t| match t {
                    Term::Add { lhs, rhs } | Term::Sub { lhs, rhs } => {
                        match (self.term(lhs, ent), self.term(rhs, ent)) {
                            (V::Int(a), V::Int(b)) => sum(t, a, b).is_some(),
                            // A field without a value adds nothing up.
                            _ => true,
                        }
                    }
                    _ => true,
                }),
            ),
            Pred::Granted { grant } => {
                let within = self.ancestors(ent);
                let caller = self.ancestors(&self.req.caller);
                // Grants live in a tenant: a request with none holds none.
                let held = self.req.tenant.is_some()
                    && self.world.grants.iter().any(|g| {
                        self.world.gives(g, grant)
                            && caller.contains(&g.principal)
                            && within.contains(&g.resource)
                            && g.expires.is_none_or(|t| t > self.req.now)
                    });
                Trace::leaf(p.to_string(), held)
            }
            Pred::IsSet { path } => Trace::leaf(p.to_string(), self.path(ent, path) != V::Unset),
            Pred::Cmp { lhs, cmp, rhs } => {
                let l = self.term(lhs, ent);
                let r = self.term(rhs, ent);
                let v = compare(&l, *cmp, &r);
                Trace::leaf(
                    format!("{p}   [{} {} {}]", show(&l), cmp.symbol(), show(&r)),
                    v,
                )
            }
            Pred::InList { term, values } => {
                let t = self.term(term, ent);
                let v = values.iter().any(|lit| compare(&t, Op::Eq, &lit_v(lit)));
                Trace::leaf(format!("{p}   [{}]", show(&t)), v)
            }
            Pred::In { elem, coll } => {
                let e = self.term(elem, ent);
                let list = self.list(ent, coll);
                let v = match (&e, &list) {
                    (V::Ent(x), Some(items)) => items.iter().any(|i| i == x),
                    _ => false,
                };
                let shown = list
                    .map(|l| {
                        l.iter()
                            .map(|e| format!("{}#{}", e.model, e.id))
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_else(|| "unset".into());
                Trace::leaf(format!("{p}   [{} in {{{shown}}}]", show(&e)), v)
            }
        }
    }

    fn term(&self, t: &Term, ent: &Ent) -> V {
        match t {
            Term::Field { path } => self.path(ent, path),
            Term::Record => V::Ent(ent.clone()),
            Term::Caller => V::Ent(self.req.caller.clone()),
            Term::CallerKind => {
                let kind = self
                    .schema
                    .model(&self.req.caller.model)
                    .and_then(|m| m.principal.as_ref());
                V::Str(kind.map_or("user", PrincipalKind::as_str).to_string())
            }
            Term::Lit { value } => lit_v(value),
            Term::Now => V::Int(self.req.now),
            Term::Clock { part } => V::Int(self.req.clock.get(*part)),
            Term::Add { lhs, rhs } | Term::Sub { lhs, rhs } => {
                match (self.term(lhs, ent), self.term(rhs, ent)) {
                    (V::Int(a), V::Int(b)) => sum(t, a, b).map_or(V::Unset, V::Int),
                    _ => V::Unset,
                }
            }
        }
    }

    /// The record and everything it is in: its parents, theirs, and so on up
    /// to the tenant.
    fn ancestors(&self, ent: &Ent) -> BTreeSet<Ent> {
        let mut out = BTreeSet::new();
        let mut stack = vec![ent.clone()];
        while let Some(e) = stack.pop() {
            if !out.insert(e.clone()) {
                continue;
            }
            let Some(m) = self.schema.models.get(&e.model) else {
                continue;
            };
            for f in crate::cedar::parent_fields(self.schema, m) {
                let path = Path(vec![f.to_string()]);
                match &m.fields[f].ty {
                    FieldType::Many { .. } => {
                        stack.extend(self.list(&e, &path).unwrap_or_default())
                    }
                    _ => {
                        if let V::Ent(p) = self.path(&e, &path) {
                            stack.push(p);
                        }
                    }
                }
            }
        }
        out
    }

    fn path(&self, ent: &Ent, path: &Path) -> V {
        let mut cur = ent.clone();
        for (i, seg) in path.0.iter().enumerate() {
            let Some(rec) = self.world.get(&cur) else {
                return V::Unset;
            };
            let model = &self.schema.models[&cur.model];
            let v = rec.get(seg).cloned().unwrap_or(Val::Null);
            let last = i + 1 == path.0.len();
            let field = model.field(seg);
            let v = match (v, field.map(|f| &f.ty)) {
                (Val::Null, _) => return V::Unset,
                (Val::Int(id), Some(FieldType::Ref { target })) => V::Ent(Ent {
                    model: target.clone(),
                    id,
                }),
                (Val::Ent(e), _) => V::Ent(e),
                (Val::Bool(b), _) => V::Bool(b),
                (Val::Int(n), _) => V::Int(n),
                (Val::Str(s), _) => V::Str(s),
                (Val::List(_) | Val::Roles(_), _) => return V::Unset,
            };
            if last {
                return v;
            }
            match v {
                V::Ent(e) => cur = e,
                _ => return V::Unset,
            }
        }
        V::Unset
    }

    fn list(&self, ent: &Ent, path: &Path) -> Option<Vec<Ent>> {
        let (last, prefix) = path.0.split_last()?;
        let owner = if prefix.is_empty() {
            ent.clone()
        } else {
            match self.path(ent, &Path(prefix.to_vec())) {
                V::Ent(e) => e,
                _ => return None,
            }
        };
        match self.world.get(&owner)?.get(last) {
            Some(Val::List(items)) => Some(items.clone()),
            _ => Some(Vec::new()),
        }
    }
}

fn lit_v(l: &Lit) -> V {
    match l {
        Lit::Bool(b) => V::Bool(*b),
        Lit::Int(i) => V::Int(*i),
        Lit::Str(s) => V::Str(s.clone()),
    }
}

fn compare(l: &V, op: Op, r: &V) -> bool {
    if *l == V::Unset || *r == V::Unset {
        return false;
    }
    match op {
        Op::Eq => l == r,
        Op::Ne => l != r,
        _ => match (l, r) {
            (V::Int(a), V::Int(b)) => match op {
                Op::Lt => a < b,
                Op::Le => a <= b,
                Op::Gt => a > b,
                _ => a >= b,
            },
            _ => false,
        },
    }
}

fn show(v: &V) -> String {
    match v {
        V::Unset => "unset".into(),
        V::Bool(b) => b.to_string(),
        V::Int(i) => i.to_string(),
        V::Str(s) => format!("'{s}'"),
        V::Ent(e) => format!("{}#{}", e.model, e.id),
    }
}

/// Parse `"user:1"` / `"device:7"` into a caller reference.
pub fn parse_principal(schema: &Schema, s: &str) -> Option<Ent> {
    let (kind, id) = s.split_once(':')?;
    let kind = schema
        .principal_kinds()
        .into_iter()
        .find(|k| k.as_str() == kind)?;
    Some(Ent {
        model: principal_model(schema, &kind),
        id: id.parse().ok()?,
    })
}

/// `a` and `b` added or subtracted, as `t` says; none past 64 bits.
fn sum(t: &Term, a: i64, b: i64) -> Option<i64> {
    match t {
        Term::Sub { .. } => a.checked_sub(b),
        _ => a.checked_add(b),
    }
}
