//! SMT encoding of the Policy IR.
//!
//! Every record read becomes an integer constant named by its path
//! (`r.project.workspace`); reading the same field of the same record twice
//! must give the same value, which is added as explicit congruence
//! constraints (Ackermann's reduction). Text is coded as integers, one code
//! per literal. The result is quantifier-free linear integer arithmetic with
//! booleans, which solvers decide completely.

use crate::eval::{principal_model, Ent, Record, Request, Val, World};
use crate::policy::Op;
use crate::policy::{FieldAction, Pred, Target, Term};
use crate::schema::{FieldType, Lit, Model, Scalar, Schema, Scope};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A value in a solver model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum SmtVal {
    Int(i64),
    Bool(bool),
}

#[derive(Clone, Debug)]
pub enum SatResult {
    Sat(BTreeMap<String, SmtVal>),
    Unsat,
    Unknown(String),
}

/// A decision procedure for SMT-LIB scripts.
/// Shared by the threads that check scripts side by side; each keeps its
/// own solver state.
pub trait Solver: Sync {
    fn name(&self) -> String;
    /// Check a script of declarations and assertions (without `check-sat`).
    fn check(&self, script: &str) -> SatResult;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sort {
    Int,
    Bool,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
enum Info {
    Var,
    Root {
        model: String,
    },
    Field {
        model: String,
        field: String,
        owner: usize,
        over: bool,
    },
    IsSet {
        model: String,
        field: String,
        owner: usize,
        over: bool,
    },
    Kind {
        model: String,
        field: String,
        owner: usize,
        over: bool,
    },
    In {
        model: String,
        field: String,
        owner: usize,
        elem: usize,
        over: bool,
    },
}

#[derive(Clone, Debug)]
struct Node {
    sym: String,
    sort: Sort,
    func: Option<String>,
    args: Vec<usize>,
    info: Info,
}

/// A record the formula talks about: the root `r`, or `r'` which is `r`
/// with one field replaced, or with one of a record it leads to.
#[derive(Clone, Debug)]
pub struct Root {
    node: usize,
    model: String,
    name: String,
    /// The path to the replaced field; empty for none.
    over: Vec<String>,
}

impl Root {
    /// The record itself.
    pub fn node(&self) -> usize {
        self.node
    }
}

/// A field of a record: its value, whether it has one (always, without), and
/// of which kind the caller it names is.
pub struct Cell {
    pub node: usize,
    pub set: Option<String>,
    pub kind: Option<String>,
}

/// Roles namespace: `role` for the caller's roles, `role2` for a subset of
/// them (used by the self-grant property), or none at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Roles {
    Held,
    Subset,
    None,
}

impl Roles {
    fn prefix(self) -> &'static str {
        match self {
            Roles::Held => "role",
            Roles::Subset => "role2",
            Roles::None => "none",
        }
    }
}

/// Entity-valued term.
#[derive(Clone, Debug)]
struct EntV {
    id: String,
    id_node: usize,
    kind: Option<String>,
}

#[derive(Clone, Debug)]
enum Tv {
    Int(String),
    Bool(String),
    Ent(EntV),
    /// Text or enum code.
    Code(String),
    CallerKind,
    Text(String),
}

pub struct Encoder {
    nodes: Vec<Node>,
    index: HashMap<(String, Vec<usize>), usize>,
    names: BTreeSet<String>,
    axioms: Vec<String>,
    codes: BTreeMap<String, i64>,
    roles: BTreeSet<String>,
    kinds: Vec<i64>,
    /// The kinds' names, by code.
    kind_names: Vec<String>,
    /// Model each node holds an id of, for entity-valued nodes.
    ent_model: HashMap<usize, String>,
    /// Grant variables: template, record node, the path to the parent field a
    /// write replaced (if any), and the variable.
    grants: Vec<(String, usize, Vec<String>, String)>,
    /// Whether the held roles are those given directly, each schema's rules
    /// reading a role through its own `@includes`: to compare two schemas
    /// whose roles include others differently.
    direct: bool,
    /// Whether a rule read the calendar: a counterexample shows it then.
    clock_read: bool,
    /// The record that the write makes (see [`Encoder::made`]).
    made: Option<usize>,
    /// The tests of request attributes so far: whether of a later request,
    /// the name, whether `like`, and the value.
    contexts: BTreeSet<(bool, String, bool, String)>,
}

fn q(s: &str) -> String {
    format!("|{}|", s.replace(['|', '\\'], "_"))
}

fn and(parts: Vec<String>) -> String {
    let parts: Vec<String> = parts.into_iter().filter(|p| p != "true").collect();
    if parts.iter().any(|p| p == "false") {
        return "false".into();
    }
    match parts.len() {
        0 => "true".into(),
        1 => parts.into_iter().next().expect("one"),
        _ => format!("(and {})", parts.join(" ")),
    }
}

fn or(parts: Vec<String>) -> String {
    let parts: Vec<String> = parts.into_iter().filter(|p| p != "false").collect();
    if parts.iter().any(|p| p == "true") {
        return "true".into();
    }
    match parts.len() {
        0 => "false".into(),
        1 => parts.into_iter().next().expect("one"),
        _ => format!("(or {})", parts.join(" ")),
    }
}

/// The solver's name for a test of a request attribute.
fn context_var(ns: Roles, name: &str, like: bool, value: &str) -> String {
    let at = if ns == Roles::Subset {
        "context2"
    } else {
        "context"
    };
    let how = if like { "like" } else { "==" };
    format!("{at}.{name} {how} {value:?}")
}

fn not(p: String) -> String {
    match p.as_str() {
        "true" => "false".into(),
        "false" => "true".into(),
        _ => format!("(not {p})"),
    }
}

fn num(n: i64) -> String {
    if n < 0 {
        format!("(- {})", -n)
    } else {
        n.to_string()
    }
}

impl Encoder {
    pub fn new(schema: &Schema) -> Encoder {
        Self::build(schema, false)
    }

    /// For rules of `schema` and of `old` side by side: the roles a caller
    /// holds are the ones given, and what each includes is as the schema
    /// whose rule asks says.
    pub fn direct(schema: &Schema, old: &Schema) -> Encoder {
        let mut e = Self::build(schema, true);
        for r in old.roles.iter().filter(|r| !schema.roles.contains(*r)) {
            let v = e.role(Roles::Held, r);
            e.axioms.push(format!("(=> {v} {})", q("member")));
        }
        e
    }

    fn build(schema: &Schema, direct: bool) -> Encoder {
        let mut e = Encoder {
            nodes: Vec::new(),
            index: HashMap::new(),
            names: BTreeSet::new(),
            axioms: Vec::new(),
            codes: BTreeMap::new(),
            roles: schema.roles.iter().cloned().collect(),
            kinds: Vec::new(),
            kind_names: Vec::new(),
            ent_model: HashMap::new(),
            grants: Vec::new(),
            direct,
            clock_read: false,
            made: None,
            contexts: BTreeSet::new(),
        };
        e.kind_names = schema
            .principal_kinds()
            .iter()
            .map(|k| k.as_str().to_string())
            .collect();
        e.kinds = (0..e.kind_names.len() as i64).collect();
        e.var("caller", Sort::Int);
        let ck = e.var("caller.kind", Sort::Int);
        let dom = or(e
            .kinds
            .iter()
            .map(|k| format!("(= {} {k})", q(&e.nodes[ck].sym)))
            .collect());
        e.axioms.push(dom);
        e.var("tenant", Sort::Int);
        // A request with no tenant, where some record may be outside any.
        if schema.models.values().any(|m| schema.may_be_outside(m)) {
            e.var("no_tenant", Sort::Bool);
        }
        e.var("member", Sort::Bool);
        e.var("now", Sort::Int);
        // The calendar is the runtime's, from `now` and a time zone: any
        // day and time of day may come with any `now`.
        for part in crate::clock::Part::ALL {
            let (lo, hi) = part.range();
            let v = e.var(&part.param(), Sort::Int);
            let v = q(&e.nodes[v].sym);
            e.axioms.push(format!("(and (<= {lo} {v}) (<= {v} {hi}))"));
        }
        e.role_axioms(schema, Roles::Held);
        e
    }

    fn role_axioms(&mut self, schema: &Schema, ns: Roles) {
        for r in &schema.roles {
            let v = self.role(ns, r);
            self.axioms.push(format!("(=> {v} {})", q("member")));
            if ns == Roles::Subset {
                let held = self.role(Roles::Held, r);
                self.axioms.push(format!("(=> {v} {held})"));
            }
        }
        let direct = self.direct;
        for (r, incs) in schema.role_includes.iter().filter(|_| !direct) {
            let v = self.role(ns, r);
            for i in incs {
                let w = self.role(ns, i);
                self.axioms.push(format!("(=> {v} {w})"));
            }
        }
    }

    /// Enable the `role2` namespace: a subset of the held roles.
    pub fn enable_subset_roles(&mut self, schema: &Schema) {
        self.role_axioms(schema, Roles::Subset);
    }

    /// A platform role the caller may hold: one per request, outside any
    /// tenant, so no membership axiom ties it.
    fn platform_role(&mut self, r: &str) -> String {
        let name = format!("platform.{r}");
        self.var(&name, Sort::Bool);
        q(&name)
    }

    /// The caller holds none of the platform's roles.
    pub fn no_platform_roles(&mut self, schema: &Schema) -> String {
        let roles = schema.platform_roles();
        and(roles.iter().map(|r| not(self.platform_role(r))).collect())
    }

    /// A test of a request attribute. Any request may carry any value, so the
    /// tests are free, but for what one value decides: it is not two values at
    /// once, and matches a pattern or does not. A later request, of the roles
    /// that remain, carries its own: it may run in another operation.
    fn context_test(&mut self, ns: Roles, name: &str, like: bool, value: &str) -> String {
        let var = context_var(ns, name, like, value);
        let key = (
            ns == Roles::Subset,
            name.to_string(),
            like,
            value.to_string(),
        );
        if self.contexts.contains(&key) {
            return q(&var);
        }
        self.var(&var, Sort::Bool);
        for (later, n, l, v) in &self.contexts {
            if (*later, n.as_str()) != (key.0, name) {
                continue;
            }
            let other = q(&context_var(ns, n, *l, v));
            let (is, test, held) = match (like, *l) {
                (false, false) => (q(&var), other, false),
                (false, true) => (q(&var), other, crate::policy::like(value, v)),
                (true, false) => (other, q(&var), crate::policy::like(v, value)),
                (true, true) => continue,
            };
            let test = if held { test } else { not(test) };
            self.axioms.push(format!("(=> {is} {test})"));
        }
        self.contexts.insert(key);
        q(&var)
    }

    /// Who passes a tenant's guard: a member, or a caller holding a platform
    /// role the rules name.
    pub fn admitted(&mut self, schema: &Schema) -> String {
        let mut any = vec![q("member")];
        for r in schema.platform_roles() {
            any.push(self.platform_role(&r));
        }
        if any.len() == 1 {
            return any.pop().expect("member");
        }
        format!("(or {})", any.join(" "))
    }

    fn role(&mut self, ns: Roles, r: &str) -> String {
        let name = format!("{}.{r}", ns.prefix());
        self.var(&name, Sort::Bool);
        q(&name)
    }

    fn var(&mut self, name: &str, sort: Sort) -> usize {
        let key = (format!("var:{name}"), Vec::new());
        if let Some(&i) = self.index.get(&key) {
            return i;
        }
        self.push(key, name.to_string(), sort, None, Vec::new(), Info::Var)
    }

    fn push(
        &mut self,
        key: (String, Vec<usize>),
        mut sym: String,
        sort: Sort,
        func: Option<String>,
        args: Vec<usize>,
        info: Info,
    ) -> usize {
        if self.names.contains(&sym) {
            let mut n = 2;
            while self.names.contains(&format!("{sym}#{n}")) {
                n += 1;
            }
            sym = format!("{sym}#{n}");
        }
        self.names.insert(sym.clone());
        let i = self.nodes.len();
        self.nodes.push(Node {
            sym,
            sort,
            func,
            args,
            info,
        });
        self.index.insert(key, i);
        i
    }

    fn app(
        &mut self,
        func: String,
        args: Vec<usize>,
        sym: String,
        sort: Sort,
        info: Info,
    ) -> usize {
        let key = (func.clone(), args.clone());
        if let Some(&i) = self.index.get(&key) {
            return i;
        }
        self.push(key, sym, sort, Some(func), args, info)
    }

    /// A free truth value of the request or the record, by name.
    pub fn flag(&mut self, name: &str) -> String {
        self.var(name, Sort::Bool);
        q(name)
    }

    /// Who asks.
    pub fn caller(&mut self) -> usize {
        self.var("caller", Sort::Int)
    }

    /// That the request has no tenant, where some record may be outside any.
    pub fn no_tenant(&self) -> Option<String> {
        let key = ("var:no_tenant".to_string(), Vec::new());
        self.index.contains_key(&key).then(|| q("no_tenant"))
    }

    /// The model whose record `n` is.
    pub fn model_of(&self, n: usize) -> Option<&str> {
        self.ent_model.get(&n).map(String::as_str)
    }

    /// Field `field` of the record `owner`, a `model`, for who reads the
    /// record in another way than by a rule.
    pub fn cell(&mut self, schema: &Schema, model: &str, owner: usize, field: &str) -> Cell {
        let name = self.nodes[owner].sym.clone();
        let (node, set, kind) = self.field(schema, model, owner, &name, field, false);
        Cell {
            node,
            set: set.map(|s| self.sym(s)),
            kind: kind.map(|k| self.sym(k)),
        }
    }

    /// Whether `elem` is in the set `field` of the record `owner`, a `model`.
    pub fn holds(&mut self, model: &str, owner: usize, field: &str, elem: usize) -> String {
        let name = self.nodes[owner].sym.clone();
        self.member(model, owner, &name, field, elem, false)
    }

    fn member(
        &mut self,
        model: &str,
        owner: usize,
        owner_name: &str,
        field: &str,
        elem: usize,
        over: bool,
    ) -> String {
        let tick = if over { "'" } else { "" };
        let elem_name = self.nodes[elem].sym.clone();
        let n = self.app(
            format!("{model}.{field}∋{tick}"),
            vec![elem, owner],
            format!("({elem_name} in {owner_name}{tick}.{field})"),
            Sort::Bool,
            Info::In {
                model: model.to_string(),
                field: field.to_string(),
                owner,
                elem,
                over,
            },
        );
        self.sym(n)
    }

    /// The symbol of a value.
    pub fn sym(&self, n: usize) -> String {
        q(&self.nodes[n].sym)
    }

    pub fn code(&mut self, s: &str) -> i64 {
        let next = self.codes.len() as i64;
        *self.codes.entry(s.to_string()).or_insert(next)
    }

    /// That no grant reaches any record encoded so far: for properties about
    /// what roles alone allow.
    pub fn no_grants(&self) -> String {
        and(self
            .grants
            .iter()
            .map(|g| format!("(not {})", q(&g.3)))
            .collect())
    }

    /// The record `r` of `model`.
    pub fn root(&mut self, model: &str, name: &str) -> Root {
        let node = self.var(name, Sort::Int);
        self.nodes[node].info = Info::Root {
            model: model.to_string(),
        };
        self.ent_model.insert(node, model.to_string());
        Root {
            node,
            model: model.to_string(),
            name: name.to_string(),
            over: Vec::new(),
        }
    }

    /// A record of `model` that the write makes: none of the others, and in an
    /// example only there once it is made.
    pub fn made(&mut self, model: &str) -> Root {
        let r = self.root(model, "new");
        self.made = Some(r.node);
        r
    }

    /// That the replaced sets have `who` more than before, and nothing else
    /// new. To call once they are in the formula.
    pub fn adds_only(&mut self, who: usize) {
        let sets: Vec<_> = (self.nodes.iter().enumerate())
            .filter_map(|(i, n)| match &n.info {
                Info::In {
                    model,
                    field,
                    owner,
                    elem,
                    over: true,
                } => Some((i, model.clone(), field.clone(), *owner, *elem)),
                _ => None,
            })
            .collect();
        for (after, model, field, owner, elem) in sets {
            let before = self.holds(&model, owner, &field, elem);
            let (after, elem, who) = (self.sym(after), self.sym(elem), self.sym(who));
            self.axioms
                .push(format!("(= {after} (or {before} (= {elem} {who})))"));
        }
    }

    /// `r` with `field` replaced by an arbitrary value.
    pub fn overridden(&self, r: &Root, field: &str) -> Root {
        self.overridden_at(r, vec![field.to_string()])
    }

    /// `r` with the field at the end of `path` replaced: its own, or one of
    /// the record its references lead to.
    pub fn overridden_at(&self, r: &Root, path: Vec<String>) -> Root {
        Root {
            node: r.node,
            model: r.model.clone(),
            name: format!("{}'", r.name),
            over: path,
        }
    }

    /// The record that the references `path` lead to from `r`, and that they
    /// are all set. `r` itself for none.
    pub fn along(&mut self, schema: &Schema, r: &Root, path: &[String]) -> (Root, String) {
        let (mut at, mut set) = (r.clone(), Vec::new());
        for f in path {
            let FieldType::Ref { target } = &schema.models[&at.model].fields[f].ty else {
                return (at, "false".into());
            };
            let (v, is_set, _) = self.field(schema, &at.model, at.node, &at.name, f, false);
            set.extend(is_set.map(|s| self.sym(s)));
            at = Root {
                node: v,
                model: target.clone(),
                name: self.nodes[v].sym.clone(),
                over: Vec::new(),
            };
        }
        (at, and(set))
    }

    /// A grant that reaches `parent` reaches `r`, which is in it by `path`,
    /// also after a write that moved `parent`. To call once both are in the
    /// formula.
    pub fn grants_reach_down(&mut self, parent: &Root, r: &Root, path: &[String]) {
        let mut found = Vec::new();
        for (grant, node, moved, above) in self.grants.iter().filter(|g| g.1 == parent.node) {
            let through: Vec<String> = match moved.is_empty() {
                true => Vec::new(),
                false => path.iter().chain(moved).cloned().collect(),
            };
            let below = self
                .grants
                .iter()
                .find(|g| g.0 == *grant && g.1 == r.node && g.2 == through && *node != r.node);
            found.extend(below.map(|g| format!("(=> {} {})", q(above), q(&g.3))));
        }
        self.axioms.extend(found);
    }

    /// Read field `f` of entity node `owner` (of `model`). Returns the value
    /// node, the is-set node for optional fields, and the kind node for
    /// principal references.
    fn field(
        &mut self,
        schema: &Schema,
        model: &str,
        owner: usize,
        owner_name: &str,
        f: &str,
        over: bool,
    ) -> (usize, Option<usize>, Option<usize>) {
        let m = &schema.models[model];
        let fd = &m.fields[f];
        let tick = if over { "'" } else { "" };
        let sort = match &fd.ty {
            FieldType::Scalar {
                scalar: Scalar::Bool,
            } => Sort::Bool,
            _ => Sort::Int,
        };
        let name = format!("{owner_name}.{f}");
        let v = self.app(
            format!("{model}.{f}{tick}"),
            vec![owner],
            name.clone(),
            sort,
            Info::Field {
                model: model.into(),
                field: f.into(),
                owner,
                over,
            },
        );
        let set = fd.optional.then(|| {
            self.app(
                format!("{model}.{f}?{tick}"),
                vec![owner],
                format!("{name}?"),
                Sort::Bool,
                Info::IsSet {
                    model: model.into(),
                    field: f.into(),
                    owner,
                    over,
                },
            )
        });
        let kind = matches!(fd.ty, FieldType::PrincipalRef).then(|| {
            let k = self.app(
                format!("{model}.{f}.kind{tick}"),
                vec![owner],
                format!("{name}.kind"),
                Sort::Int,
                Info::Kind {
                    model: model.into(),
                    field: f.into(),
                    owner,
                    over,
                },
            );
            let dom = or(self
                .kinds
                .iter()
                .map(|c| format!("(= {} {c})", self.sym(k)))
                .collect());
            self.axioms.push(dom);
            k
        });
        if let Some(l) = schema.limits.get(&(model.to_string(), f.to_string())) {
            let v = self.sym(v);
            self.axioms
                .push(format!("(and (<= (- {l}) {v}) (<= {v} {l}))"));
        }
        match &fd.ty {
            FieldType::Enum { values, .. } => {
                let codes: Vec<i64> = values.iter().map(|s| self.code(s)).collect();
                let dom = or(codes
                    .iter()
                    .map(|c| format!("(= {} {c})", self.sym(v)))
                    .collect());
                self.axioms.push(dom);
            }
            FieldType::Ref { target } => {
                self.ent_model.insert(v, target.clone());
                self.tenant_key(schema, model, owner, owner_name, f, v, set);
            }
            _ => {}
        }
        (v, set, kind)
    }

    /// The record that reference `f` names (`v`) is in its owner's tenant,
    /// where the database keeps it so: see [`Schema::tied_by_key`].
    #[allow(clippy::too_many_arguments)]
    fn tenant_key(
        &mut self,
        schema: &Schema,
        model: &str,
        owner: usize,
        owner_name: &str,
        f: &str,
        v: usize,
        set: Option<usize>,
    ) {
        let m = &schema.models[model];
        let (Some(own), Some(theirs), FieldType::Ref { target }) = (
            schema.tenant_field(m),
            schema.tied_by_key(m, &m.fields[f]),
            &m.fields[f].ty,
        ) else {
            return;
        };
        let owner_tenant = self.field(schema, model, owner, owner_name, own, false).0;
        let name = self.nodes[v].sym.clone();
        let target_tenant = self.field(schema, target, v, &name, theirs, false).0;
        let eq = format!("(= {} {})", self.sym(owner_tenant), self.sym(target_tenant));
        let ax = match set {
            Some(s) => format!("(=> {} {eq})", self.sym(s)),
            None => eq,
        };
        self.axioms.push(ax);
    }

    /// Encode a path from a root. Returns the value and the conditions under
    /// which it is defined.
    fn path(
        &mut self,
        schema: &Schema,
        root: &Root,
        path: &[String],
    ) -> (Tv, Vec<String>, Option<String>) {
        let mut model = root.model.clone();
        let mut owner = root.node;
        let mut owner_name = root.name.clone();
        let mut defined = Vec::new();
        for (i, seg) in path.iter().enumerate() {
            let over = root.over == path[..=i];
            let (v, set, kind) = self.field(schema, &model, owner, &owner_name, seg, over);
            if let Some(s) = set {
                defined.push(self.sym(s));
            }
            let fd = &schema.models[&model].fields[seg];
            let last = i + 1 == path.len();
            if last {
                let tv = match &fd.ty {
                    FieldType::Scalar {
                        scalar: Scalar::Bool,
                    } => Tv::Bool(self.sym(v)),
                    FieldType::Scalar {
                        scalar: Scalar::Text | Scalar::Uuid,
                    } => Tv::Code(self.sym(v)),
                    FieldType::Scalar { .. } => Tv::Int(self.sym(v)),
                    FieldType::Enum { .. } => Tv::Code(self.sym(v)),
                    FieldType::Ref { target } => {
                        let kind = schema.models[target]
                            .principal
                            .as_ref()
                            .map(|k| schema.kind_code(k.as_str()).to_string());
                        Tv::Ent(EntV {
                            id: self.sym(v),
                            id_node: v,
                            kind,
                        })
                    }
                    FieldType::PrincipalRef => Tv::Ent(EntV {
                        id: self.sym(v),
                        id_node: v,
                        kind: kind.map(|k| self.sym(k)),
                    }),
                    FieldType::Many { .. } | FieldType::Roles => Tv::Int(self.sym(v)),
                };
                let value_model = match &fd.ty {
                    FieldType::Ref { target } => target.clone(),
                    _ => model,
                };
                return (tv, defined, Some(value_model));
            }
            let FieldType::Ref { target } = &fd.ty else {
                break;
            };
            model = target.clone();
            owner_name = self.nodes[v].sym.clone();
            owner = v;
        }
        (Tv::Bool("false".into()), defined, None)
    }

    fn term(&mut self, schema: &Schema, root: &Root, t: &Term) -> (Tv, Vec<String>) {
        match t {
            Term::Field { path } => {
                let (tv, d, _) = self.path(schema, root, &path.0);
                (tv, d)
            }
            Term::Caller => {
                let n = self.var("caller", Sort::Int);
                (
                    Tv::Ent(EntV {
                        id: self.sym(n),
                        id_node: n,
                        kind: Some(q("caller.kind")),
                    }),
                    vec![],
                )
            }
            Term::Record => {
                let kind = schema.models[&root.model]
                    .principal
                    .as_ref()
                    .map(|k| schema.kind_code(k.as_str()).to_string());
                (
                    Tv::Ent(EntV {
                        id: self.sym(root.node),
                        id_node: root.node,
                        kind,
                    }),
                    vec![],
                )
            }
            Term::CallerKind => (Tv::CallerKind, vec![]),
            Term::Now => (Tv::Int(q("now")), vec![]),
            Term::Clock { part } => {
                self.clock_read = true;
                (Tv::Int(q(&part.param())), vec![])
            }
            Term::Lit { value } => match value {
                Lit::Bool(b) => (Tv::Bool(b.to_string()), vec![]),
                Lit::Int(i) => (Tv::Int(num(*i)), vec![]),
                Lit::Str(s) => (Tv::Text(s.clone()), vec![]),
            },
            Term::Add { lhs, rhs } | Term::Sub { lhs, rhs } => {
                let (a, mut da) = self.term(schema, root, lhs);
                let (b, db) = self.term(schema, root, rhs);
                da.extend(db);
                let op = if matches!(t, Term::Add { .. }) {
                    "+"
                } else {
                    "-"
                };
                let (Tv::Int(a), Tv::Int(b)) = (a, b) else {
                    return (Tv::Int("0".into()), da);
                };
                (Tv::Int(format!("({op} {a} {b})")), da)
            }
        }
    }

    fn scalar(&mut self, tv: Tv) -> String {
        match tv {
            Tv::Int(s) | Tv::Bool(s) | Tv::Code(s) => s,
            Tv::Text(s) => self.code(&s).to_string(),
            Tv::CallerKind => q("caller.kind"),
            Tv::Ent(e) => e.id,
        }
    }

    fn eq(&mut self, a: Tv, b: Tv) -> String {
        match (a, b) {
            (Tv::Ent(x), Tv::Ent(y)) => {
                let mut parts = vec![format!("(= {} {})", x.id, y.id)];
                if let (Some(kx), Some(ky)) = (&x.kind, &y.kind) {
                    if kx != ky {
                        parts.push(format!("(= {kx} {ky})"));
                    }
                }
                and(parts)
            }
            (Tv::CallerKind, Tv::Text(s)) | (Tv::Text(s), Tv::CallerKind) => {
                // A name no caller has matches none of them.
                let code = self
                    .kind_names
                    .iter()
                    .position(|k| *k == s)
                    .map_or(-1, |i| i as i64);
                format!("(= {} {code})", q("caller.kind"))
            }
            (a, b) => {
                let a = self.scalar(a);
                let b = self.scalar(b);
                if a == b {
                    "true".into()
                } else {
                    format!("(= {a} {b})")
                }
            }
        }
    }

    /// Encode a predicate about `root`.
    pub fn pred(&mut self, schema: &Schema, root: &Root, p: &Pred, ns: Roles) -> String {
        match p {
            // What is written keeps its limits (see `field`), so sums fit.
            Pred::True | Pred::Fits { .. } => "true".into(),
            Pred::False => "false".into(),
            Pred::And { args } => {
                let parts = args
                    .iter()
                    .map(|a| self.pred(schema, root, a, ns))
                    .collect();
                and(parts)
            }
            Pred::Or { args } => {
                let parts = args
                    .iter()
                    .map(|a| self.pred(schema, root, a, ns))
                    .collect();
                or(parts)
            }
            Pred::Not { arg } => not(self.pred(schema, root, arg, ns)),
            // Grants are data: any row may exist. One free variable per
            // template and record says whether a grant reaches it, the same
            // for every action, and after a write unless the write moved the
            // record to another parent.
            Pred::Granted { grant } => {
                let m = &schema.models[&root.model];
                let moved = match crate::cedar::is_way_up(schema, m, &root.over) {
                    true => root.over.clone(),
                    false => Vec::new(),
                };
                let base = root.name.trim_end_matches('\'');
                let name = match moved.is_empty() {
                    true => format!("granted.{grant}.{base}"),
                    false => format!("granted.{grant}.{base}.after.{}", moved.join(".")),
                };
                self.var(&name, Sort::Bool);
                // Grants live in a tenant: a request with none holds none.
                if self
                    .index
                    .contains_key(&("var:no_tenant".to_string(), Vec::new()))
                {
                    let ax = format!("(=> {} (not {}))", q("no_tenant"), q(&name));
                    if !self.axioms.contains(&ax) {
                        self.axioms.push(ax);
                    }
                }
                if !self.grants.iter().any(|g| g.3 == name) {
                    self.grants
                        .push((grant.clone(), root.node, moved, name.clone()));
                }
                q(&name)
            }
            Pred::HasRole { .. } | Pred::PlatformRole { .. } if ns == Roles::None => "false".into(),
            Pred::HasRole { role } if self.direct && ns == Roles::Held => {
                // Held as given, or through a role that includes it here.
                let mut by = vec![self.role(ns, role)];
                for r in &schema.roles {
                    if r != role && schema.role_closure(std::slice::from_ref(r)).contains(role) {
                        by.push(self.role(ns, r));
                    }
                }
                or(by)
            }
            Pred::HasRole { role } => self.role(ns, role),
            Pred::PlatformRole { role } => self.platform_role(role),
            Pred::Context { name, like, value } => self.context_test(ns, name, *like, value),
            Pred::IsSet { path } => {
                let (_, d, _) = self.path(schema, root, &path.0);
                and(d)
            }
            Pred::Cmp { lhs, cmp, rhs } => {
                let (a, mut d) = self.term(schema, root, lhs);
                let (b, db) = self.term(schema, root, rhs);
                d.extend(db);
                let body = match cmp {
                    Op::Eq => self.eq(a, b),
                    Op::Ne => not(self.eq(a, b)),
                    op => {
                        let a = self.scalar(a);
                        let b = self.scalar(b);
                        let s = match op {
                            Op::Lt => "<",
                            Op::Le => "<=",
                            Op::Gt => ">",
                            _ => ">=",
                        };
                        format!("({s} {a} {b})")
                    }
                };
                d.push(body);
                and(d)
            }
            Pred::InList { term, values } => {
                let (a, mut d) = self.term(schema, root, term);
                let alts = values
                    .iter()
                    .map(|v| {
                        let b = match v {
                            Lit::Bool(b) => Tv::Bool(b.to_string()),
                            Lit::Int(i) => Tv::Int(num(*i)),
                            Lit::Str(s) => Tv::Text(s.clone()),
                        };
                        self.eq(a.clone(), b)
                    })
                    .collect();
                d.push(or(alts));
                and(d)
            }
            Pred::In { elem, coll } => {
                let (e, mut d) = self.term(schema, root, elem);
                let Tv::Ent(e) = e else {
                    return "false".into();
                };
                let (last, prefix) = coll.0.split_last().expect("non-empty path");
                // Owner of the collection.
                let (owner, owner_model, owner_name) = if prefix.is_empty() {
                    (root.node, root.model.clone(), root.name.clone())
                } else {
                    let (tv, dp, m) = self.path(schema, root, prefix);
                    d.extend(dp);
                    let Tv::Ent(o) = tv else {
                        return "false".into();
                    };
                    let name = self.nodes[o.id_node].sym.clone();
                    (o.id_node, m.expect("model"), name)
                };
                let over = root.over == coll.0;
                let FieldType::Many { target, .. } = &schema.models[&owner_model].fields[last].ty
                else {
                    return "false".into();
                };
                if let Some(k) = &schema.models[target].principal {
                    if let Some(ek) = &e.kind {
                        d.push(format!("(= {ek} {})", schema.kind_code(k.as_str())));
                    }
                }
                d.push(self.member(&owner_model, owner, &owner_name, last, e.id_node, over));
                and(d)
            }
        }
    }

    /// Tenant and membership guard for a record of `model`, which is not
    /// deleted.
    pub fn guard(&mut self, schema: &Schema, root: &Root) -> String {
        let inside = self.tenant_guard(schema, root);
        let Some(f) = schema.models[&root.model].deleted() else {
            return inside;
        };
        let (_, defined, _) = self.path(schema, root, std::slice::from_ref(&f.name));
        format!("(and {inside} (not (and true {})))", defined.join(" "))
    }

    fn tenant_guard(&mut self, schema: &Schema, root: &Root) -> String {
        let m = &schema.models[&root.model];
        // In a tenant unless the request has none (see `Schema::may_be_outside`).
        let in_tenant = match self
            .index
            .contains_key(&("var:no_tenant".to_string(), Vec::new()))
        {
            true => format!("(not {})", q("no_tenant")),
            false => "true".into(),
        };
        match &m.scope {
            Scope::Global => "true".into(),
            Scope::TenantRoot => {
                let admitted = self.admitted(schema);
                format!(
                    "(and {in_tenant} {admitted} (= {} {}))",
                    self.sym(root.node),
                    q("tenant")
                )
            }
            Scope::Tenant { field } => {
                let admitted = self.admitted(schema);
                let (tv, defined, _) = self.path(schema, root, std::slice::from_ref(field));
                let id = self.scalar(tv);
                let set = defined.join(" ");
                let inside = format!(
                    "(and {in_tenant} {admitted} {set} (= {id} {}))",
                    q("tenant")
                );
                match schema.may_be_outside(m) {
                    true => format!(
                        "(or {inside} (and {} (not (and true {set}))))",
                        q("no_tenant")
                    ),
                    false => inside,
                }
            }
        }
    }

    /// The full decision for `target` on `root`.
    pub fn allowed(&mut self, schema: &Schema, root: &Root, target: &Target, ns: Roles) -> String {
        let m: &Model = &schema.models[&root.model];
        let (rule, base) = match target {
            Target::Action(a) => (m.access.action(*a), None),
            Target::Custom(n) => (m.access.custom(n), None),
            Target::Field(f, fa) => (m.access.field(f, *fa), Some(Target::Action(fa.as_action()))),
        };
        let rule = rule.cloned();
        let mut parts = vec![self.guard(schema, root)];
        if let Some(b) = base {
            let base_rule = m.access.action(match b {
                Target::Action(a) => a,
                _ => unreachable!(),
            });
            let ok = match base_rule.cloned() {
                Some(r) => self.rule(schema, root, &r, ns),
                None => "false".into(),
            };
            parts.push(ok);
            // A field with rules of its own needs one of them to allow it, as
            // the evaluator, the SQL and Cedar decide: a deny alone locks it.
            if let Some(r) = rule {
                parts.push(self.rule(schema, root, &r, ns));
            }
        } else {
            parts.push(match rule {
                Some(r) => self.rule(schema, root, &r, ns),
                None => "false".into(),
            });
        }
        and(parts)
    }

    pub fn rule(
        &mut self,
        schema: &Schema,
        root: &Root,
        r: &crate::policy::Rule,
        ns: Roles,
    ) -> String {
        let allow = match &r.allow {
            Some(p) => self.pred(schema, root, p, ns),
            None => "false".into(),
        };
        let deny = match &r.deny {
            Some(p) => not(self.pred(schema, root, p, ns)),
            None => "true".into(),
        };
        and(vec![allow, deny])
    }

    /// Fix the held roles to exactly `roles` (already closed) and membership.
    pub fn exact_roles(&mut self, roles: &BTreeSet<String>, member: bool) -> String {
        let mut parts = vec![if member {
            q("member")
        } else {
            not(q("member"))
        }];
        for r in self.roles.clone() {
            let v = self.role(Roles::Held, &r);
            parts.push(if roles.contains(&r) { v } else { not(v) });
        }
        and(parts)
    }

    /// Congruence constraints over all nodes created so far.
    fn congruence(&self) -> Vec<String> {
        let mut by_func: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (i, n) in self.nodes.iter().enumerate() {
            if let Some(f) = &n.func {
                by_func.entry(f).or_default().push(i);
            }
        }
        let mut out = Vec::new();
        for ids in by_func.values() {
            for (x, &a) in ids.iter().enumerate() {
                for &b in &ids[x + 1..] {
                    let na = &self.nodes[a];
                    let nb = &self.nodes[b];
                    let eqs: Vec<String> = na
                        .args
                        .iter()
                        .zip(&nb.args)
                        .map(|(p, r)| format!("(= {} {})", self.sym(*p), self.sym(*r)))
                        .collect();
                    out.push(format!(
                        "(=> {} (= {} {}))",
                        and(eqs),
                        self.sym(a),
                        self.sym(b)
                    ));
                }
            }
        }
        out
    }

    /// The script asserting `goal` with every declaration and axiom.
    pub fn script(&self, goal: &str) -> String {
        let mut s = String::new();
        for n in &self.nodes {
            let sort = match n.sort {
                Sort::Int => "Int",
                Sort::Bool => "Bool",
            };
            s.push_str(&format!("(declare-const {} {sort})\n", self.sym_of(n)));
        }
        let made = self.made.iter().flat_map(|&made| {
            let of = self.model_of(made);
            let others = (0..self.nodes.len()).filter(move |&n| n != made);
            others
                .filter(move |&n| self.model_of(n) == of)
                .map(move |n| not(format!("(= {} {})", self.sym(n), self.sym(made))))
        });
        let made: Vec<String> = made.collect();
        for a in self.axioms.iter().chain(&self.congruence()).chain(&made) {
            s.push_str(&format!("(assert {a})\n"));
        }
        s.push_str(&format!("(assert {goal})\n"));
        s
    }

    fn sym_of(&self, n: &Node) -> String {
        q(&n.sym)
    }

    fn text(&self, code: i64) -> String {
        self.codes
            .iter()
            .find(|(_, c)| **c == code)
            .map(|(s, _)| s.clone())
            .unwrap_or_else(|| format!("text#{code}"))
    }

    /// Turn a solver model into records and a request.
    pub fn decode(&self, schema: &Schema, model: &BTreeMap<String, SmtVal>, ns: Roles) -> Decoded {
        let int = |n: usize| match model.get(&self.nodes[n].sym) {
            Some(SmtVal::Int(i)) => *i,
            _ => 0,
        };
        let boolean = |n: usize| matches!(model.get(&self.nodes[n].sym), Some(SmtVal::Bool(true)));
        let named_int = |s: &str| match model.get(s) {
            Some(SmtVal::Int(i)) => *i,
            _ => 0,
        };
        let named_bool = |s: &str| matches!(model.get(s), Some(SmtVal::Bool(true)));
        let kind_of = |c: i64| schema.kind_at(c);

        // Whether an entity node denotes an existing record.
        let defined = |n: usize| -> bool {
            let mut cur = n;
            loop {
                match &self.nodes[cur].info {
                    Info::Field {
                        model: m,
                        field,
                        owner,
                        over,
                    } => {
                        let tick = if *over { "'" } else { "" };
                        if let Some(&s) = self
                            .index
                            .get(&(format!("{m}.{field}?{tick}"), vec![*owner]))
                        {
                            if !boolean(s) {
                                return false;
                            }
                        }
                        cur = *owner;
                    }
                    _ => return true,
                }
            }
        };

        let mut world = World::default();
        let mut overrides: Vec<(Ent, String, Val)> = Vec::new();
        let mut root_ent = None;
        for (i, n) in self.nodes.iter().enumerate() {
            if let Info::Root { model: m } = &n.info {
                let e = Ent {
                    model: m.clone(),
                    id: int(i),
                };
                world
                    .records
                    .entry(m.clone())
                    .or_default()
                    .entry(e.id)
                    .or_default();
                if self.made != Some(i) {
                    root_ent.get_or_insert(e);
                }
            }
        }
        let ent_of = |n: usize| -> Option<Ent> {
            Some(Ent {
                model: self.ent_model.get(&n)?.clone(),
                id: int(n),
            })
        };
        let mut lists: BTreeMap<(Ent, String, bool), Vec<Ent>> = BTreeMap::new();
        for (i, n) in self.nodes.iter().enumerate() {
            match &n.info {
                Info::Field {
                    model: m,
                    field,
                    owner,
                    over,
                } => {
                    if !defined(*owner) {
                        continue;
                    }
                    let owner_ent = Ent {
                        model: m.clone(),
                        id: int(*owner),
                    };
                    let tick = if *over { "'" } else { "" };
                    let set = self
                        .index
                        .get(&(format!("{m}.{field}?{tick}"), vec![*owner]))
                        .is_none_or(|&s| boolean(s));
                    let fd = &schema.models[m].fields[field];
                    let val = if !set {
                        Val::Null
                    } else {
                        match &fd.ty {
                            FieldType::Scalar {
                                scalar: Scalar::Bool,
                            } => Val::Bool(boolean(i)),
                            FieldType::Scalar {
                                scalar: Scalar::Text | Scalar::Uuid,
                            }
                            | FieldType::Enum { .. } => Val::Str(self.text(int(i))),
                            FieldType::Ref { target } => {
                                let id = int(i);
                                world
                                    .records
                                    .entry(target.clone())
                                    .or_default()
                                    .entry(id)
                                    .or_default();
                                Val::Int(id)
                            }
                            FieldType::PrincipalRef => {
                                let k = self
                                    .index
                                    .get(&(format!("{m}.{field}.kind{tick}"), vec![*owner]))
                                    .map_or(0, |&k| int(k));
                                Val::Ent(Ent {
                                    model: principal_model(schema, &kind_of(k)),
                                    id: int(i),
                                })
                            }
                            _ => Val::Int(int(i)),
                        }
                    };
                    if *over {
                        overrides.push((owner_ent, field.clone(), val));
                    } else {
                        world
                            .records
                            .entry(m.clone())
                            .or_default()
                            .entry(owner_ent.id)
                            .or_default()
                            .insert(field.clone(), val);
                    }
                }
                Info::In {
                    model: m,
                    field,
                    owner,
                    elem,
                    over,
                } => {
                    if !defined(*owner) || !defined(*elem) {
                        continue;
                    }
                    let owner_ent = Ent {
                        model: m.clone(),
                        id: int(*owner),
                    };
                    let FieldType::Many { target, .. } = &schema.models[m].fields[field].ty else {
                        continue;
                    };
                    let list = lists.entry((owner_ent, field.clone(), *over)).or_default();
                    if boolean(i) {
                        let e = if self.nodes[*elem].sym == "caller" {
                            Ent {
                                model: target.clone(),
                                id: named_int("caller"),
                            }
                        } else {
                            ent_of(*elem)
                                .map(|e| Ent {
                                    model: target.clone(),
                                    id: e.id,
                                })
                                .unwrap_or(Ent {
                                    model: target.clone(),
                                    id: int(*elem),
                                })
                        };
                        if !list.contains(&e) {
                            list.push(e);
                        }
                    }
                }
                _ => {}
            }
        }
        for ((owner, field, over), items) in lists {
            let v = Val::List(items);
            if over {
                overrides.push((owner, field, v));
            } else {
                world
                    .records
                    .entry(owner.model.clone())
                    .or_default()
                    .entry(owner.id)
                    .or_default()
                    .insert(field, v);
            }
        }
        let made = self.made.and_then(|n| {
            let e = ent_of(n)?;
            let rec = world.records.get_mut(&e.model)?.remove(&e.id)?;
            Some((e, rec))
        });
        let after = (!overrides.is_empty() || made.is_some()).then(|| {
            let mut w = world.clone();
            if let Some((e, rec)) = &made {
                w.add(e, rec);
            }
            for (e, f, v) in &overrides {
                let rec: &mut Record = w
                    .records
                    .entry(e.model.clone())
                    .or_default()
                    .entry(e.id)
                    .or_default();
                rec.insert(f.clone(), v.clone());
            }
            w
        });
        let caller_kind = kind_of(named_int("caller.kind"));
        let roles = |ns: Roles| -> BTreeSet<String> {
            self.roles
                .iter()
                .filter(|r| named_bool(&format!("{}.{r}", ns.prefix())))
                .cloned()
                .collect()
        };
        // A test the solver made true, given a value that passes it. A value
        // named in full comes last, and stays: it passes the patterns too.
        let context = |ns: Roles| -> BTreeMap<String, String> {
            let tests = schema.context_tests().into_iter().rev();
            tests
                .filter(|(name, like, value)| named_bool(&context_var(ns, name, *like, value)))
                .map(|(name, like, value)| match like {
                    false => (name, value),
                    true => {
                        let v = value.replace("\\*", "\u{0}").replace('*', "");
                        (name, v.replace('\u{0}', "*"))
                    }
                })
                .collect()
        };
        let req = Request {
            caller: Ent {
                model: principal_model(schema, &caller_kind),
                id: named_int("caller"),
            },
            tenant: (!named_bool("no_tenant")).then(|| named_int("tenant")),
            roles: roles(Roles::Held),
            member: named_bool("member"),
            now: named_int("now"),
            clock: if self.clock_read {
                crate::clock::Clock {
                    weekday: named_int("clock_weekday"),
                    hour: named_int("clock_hour"),
                    minute: named_int("clock_minute"),
                }
            } else {
                Default::default()
            },
            platform_roles: schema
                .platform_roles()
                .into_iter()
                .filter(|r| named_bool(&format!("platform.{r}")))
                .collect(),
            context: context(Roles::Held),
        };
        let mut req2 = req.clone();
        if ns == Roles::Subset {
            req2.roles = roles(Roles::Subset);
            req2.context = context(Roles::Subset);
        }
        // A grant the solver needed: on the record itself, or on the parent
        // a write moved it to. Grants are the same rows before and after.
        let mut after = after;
        for (grant, node, moved, var) in &self.grants {
            if !named_bool(var) {
                continue;
            }
            let Some(model) = self.ent_model.get(node) else {
                continue;
            };
            let record = Ent {
                model: model.clone(),
                id: int(*node),
            };
            let resource = match moved.split_last() {
                None => Some(record),
                Some((f, up)) => {
                    let w = after.get_or_insert_with(|| world.clone());
                    // The record that moved: this one, or one it is in.
                    let mut record = record;
                    for step in up {
                        let of = schema.models[&record.model].fields.get(step).map(|f| &f.ty);
                        if let (Some(FieldType::Ref { target }), Some(Val::Int(id))) =
                            (of, w.get(&record).and_then(|r| r.get(step)))
                        {
                            record = Ent {
                                model: target.clone(),
                                id: *id,
                            };
                        }
                    }
                    let (target, set) = match &schema.models[&record.model].fields[f].ty {
                        FieldType::Ref { target } => (target, false),
                        FieldType::Many { target, .. } => (target, true),
                        _ => continue,
                    };
                    // Rules that never read the field leave its new value
                    // open: any parent other than those in the example.
                    let parents = w.records.entry(target.clone()).or_default();
                    let fresh = parents.keys().max().map_or(0, |id| id + 1);
                    let moved_to = w
                        .records
                        .entry(record.model.clone())
                        .or_default()
                        .entry(record.id)
                        .or_default()
                        .entry(f.clone())
                        .or_insert(match set {
                            true => Val::List(Vec::new()),
                            false => Val::Int(fresh),
                        });
                    let id = match moved_to {
                        Val::Int(id) => Some(*id),
                        // Into one more.
                        Val::List(all) => {
                            all.push(Ent {
                                model: target.clone(),
                                id: fresh,
                            });
                            Some(fresh)
                        }
                        _ => None,
                    };
                    id.map(|id| {
                        let parents = w.records.entry(target.clone()).or_default();
                        let parent = parents.entry(id).or_default();
                        // A grant is kept in its record's tenant, and counts
                        // in that one alone.
                        if let (Some(field), Some(tenant)) =
                            (schema.tenant_field(&schema.models[target]), req.tenant)
                        {
                            parent.entry(field.into()).or_insert(Val::Int(tenant));
                        }
                        Ent {
                            model: target.clone(),
                            id,
                        }
                    })
                }
            };
            if let Some(resource) = resource {
                let g = crate::eval::Grant {
                    grant: Some(grant.clone()),
                    role: None,
                    principal: req.caller.clone(),
                    resource,
                    expires: None,
                };
                world.grants.push(g.clone());
                if let Some(w) = after.as_mut() {
                    w.grants.push(g);
                }
            }
        }
        Decoded {
            world,
            after,
            req,
            req2,
            record: root_ent,
            made,
        }
    }
}

/// A solver model turned back into application data.
#[derive(Clone, Debug, Serialize)]
pub struct Decoded {
    pub world: World,
    /// The records after the write, for properties about writes.
    pub after: Option<World>,
    pub req: Request,
    /// The request with the subset of roles, for the self-grant property.
    pub req2: Request,
    pub record: Option<Ent>,
    /// The record that the write makes: in `after`, and not in `world`.
    #[serde(skip)]
    pub made: Option<(Ent, Record)>,
}

/// Fields a caller could point at themselves: references to principals and
/// lists of principals.
pub fn identity_fields(schema: &Schema, m: &Model) -> Vec<String> {
    m.fields
        .values()
        .filter(|f| !f.implicit)
        .filter(|f| match &f.ty {
            FieldType::PrincipalRef => true,
            FieldType::Ref { target } | FieldType::Many { target, .. } => {
                schema.models[target].principal.is_some()
            }
            _ => false,
        })
        .map(|f| f.name.clone())
        .collect()
}

pub fn target_label(t: &Target) -> String {
    match t {
        Target::Action(a) => a.as_str().to_string(),
        Target::Field(f, FieldAction::Read) => format!("read .{f}"),
        Target::Field(f, FieldAction::Update) => format!("update .{f}"),
        Target::Custom(n) => n.clone(),
    }
}
