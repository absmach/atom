//! Schema IR and the resolver that builds it from Cedar sources (read into
//! an internal table by `cedar_src`) and the built-in prelude.
//!
//! The IR is the single model of the application: every generator (SQL, SMT,
//! evaluator, Studio) reads only this.

use crate::cedar::{self, CedarText};
use crate::cedar_src;
use crate::diag::{closest, Diagnostic};
use crate::overlap::NoOverlap;
use crate::policy::{Access, RawRule};
use crate::row_check::Condition;
use indexmap::IndexMap;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use toml::{Table, Value};

const PRELUDE: &str = include_str!("../prelude/prelude.toml");

#[derive(Clone, Debug, Serialize)]
pub struct Schema {
    pub version: u32,
    /// The runtime the schema is compiled for.
    pub runtime: Runtime,
    /// Name of the model that is the tenant boundary.
    pub tenant: Option<String>,
    pub roles: Vec<String>,
    /// Role inheritance: `admin = ["editor"]` means admin also holds editor.
    pub role_includes: BTreeMap<String, Vec<String>>,
    /// The role of who starts a tenant: the one marked `@creator`, else the one
    /// that no other includes. `None` when that is not one. It names no column,
    /// so it is no part of a migration, as [`Schema::keep_one`].
    #[serde(skip)]
    pub creator: Option<String>,
    /// The roles marked `@keep_one`: a tenant that has a member with one never
    /// loses the last.
    #[serde(skip)]
    pub keep_one: Vec<String>,
    pub models: IndexMap<String, Model>,
    /// The request attributes each of the app's own actions declares
    /// (`publish`: `subtopic`), strings the runtime supplies per request.
    pub context: BTreeMap<String, BTreeSet<String>>,
    /// The largest number, either way, of each `(model, field)` a rule adds up.
    /// It follows from the rules, so it is no part of a migration.
    #[serde(skip)]
    pub limits: BTreeMap<(String, String), i64>,
    /// The generated Cedar schema and policies.
    pub cedar: CedarText,
}

/// Atom's built-in models; see `prelude/atom.toml`.
const ATOM_PRELUDE: &str = include_str!("../prelude/atom.toml");

/// A tenant's alias on Atom: a lowercase slug, as in a URL.
pub(crate) const TENANT_ALIAS: &str = "^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$";

/// The tenant's field naming its time zone.
pub const TIME_ZONE: &str = "time_zone";

/// An identifier with no white space at either end.
pub(crate) const TRIMMED: &str = "(?s)^[^[:space:]](.*[^[:space:]])?$";

/// What an alias on Atom must not look like: a UUID, which Atom reads as an
/// id wherever it takes an id or an alias.
pub(crate) const UUID_SHAPED: &str =
    "^([0-9a-f]{32}|[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$";

/// The first ring in `next`, from a name round to itself.
fn cycle(next: &BTreeMap<String, Vec<String>>) -> Option<Vec<String>> {
    fn visit<'a>(
        r: &'a str,
        next: &'a BTreeMap<String, Vec<String>>,
        stack: &mut Vec<&'a str>,
        done: &mut BTreeSet<&'a str>,
    ) -> Option<Vec<String>> {
        if let Some(pos) = stack.iter().position(|x| *x == r) {
            let mut ring: Vec<String> = stack[pos..].iter().map(|s| s.to_string()).collect();
            ring.push(r.to_string());
            return Some(ring);
        }
        if !done.insert(r) {
            return None;
        }
        stack.push(r);
        for n in next.get(r).into_iter().flatten() {
            if let Some(ring) = visit(n, next, stack, done) {
                return Some(ring);
            }
        }
        stack.pop();
        None
    }
    let mut done = BTreeSet::new();
    next.keys()
        .find_map(|r| visit(r, next, &mut Vec::new(), &mut done))
}

/// A field the compiler adds.
fn implicit_field(name: &str, ty: FieldType, optional: bool) -> Field {
    Field {
        name: name.into(),
        column: name.into(),
        ty,
        optional,
        unique: false,
        default: None,
        length: None,
        pattern: None,
        reject: None,
        search: None,
        implicit: true,
        cascade: false,
        stamp: None,
        once: false,
    }
}

/// Give a model Atom's field `atom`. One the app declares itself keeps its
/// own annotations (`@search`, a default), but not without Atom's
/// constraints, which Atom relies on: unique stays unique, Atom's pattern
/// and what it rejects hold, and a length stays within Atom's.
fn keep_atom_field(fields: &mut IndexMap<String, Field>, atom: Field) {
    let Some(f) = fields.get_mut(&atom.name) else {
        fields.insert(atom.name.clone(), atom);
        return;
    };
    f.unique |= atom.unique;
    if atom.pattern.is_some() {
        f.pattern = atom.pattern;
    }
    if atom.reject.is_some() {
        f.reject = atom.reject;
    }
    f.length = match (f.length, atom.length) {
        (Some((lo, hi)), Some((alo, ahi))) => Some((lo.max(alo), hi.min(ahi))),
        (own, atom) => own.or(atom),
    };
    if f.default.is_none() {
        f.default = atom.default;
    }
}

/// The ways Atom lets a caller sign in, for `@login`.
/// The generated model whose rows are grants (table `grants`).
pub const GRANT: &str = "Grant";
/// Custom roles: a tenant's named bundles of grant templates, made at
/// runtime (tables `grant_roles` and `grant_role_templates`).
pub const GRANT_ROLE: &str = "GrantRole";
pub const GRANT_ROLE_TEMPLATE: &str = "GrantRoleTemplate";

pub const LOGINS: [&str; 5] = [
    "password",
    "oauth",
    "certificate",
    "shared_key",
    "access_token",
];

/// The runtime a schema is compiled for: it decides what ids are and how the
/// generated SQL stores them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Runtime {
    /// Proton's own: integer ids.
    #[default]
    Proton,
    /// Atom: UUID ids, stored the way Atom stores its own (`UUID` on
    /// Postgres, a 16-byte `BLOB` on SQLite).
    Atom,
}

#[derive(Clone, Debug, Serialize)]
pub struct Model {
    pub name: String,
    pub table: String,
    pub origin: Origin,
    /// Set for models whose records are principals (callers).
    pub principal: Option<PrincipalKind>,
    /// True for the built-in tenant membership.
    pub membership: bool,
    /// True for join models generated from `X[]` fields.
    pub join: bool,
    pub scope: Scope,
    pub fields: IndexMap<String, Field>,
    pub indexes: Vec<Vec<String>>,
    /// `@unique("note, name")`: no two records share these fields' values.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub uniques: Vec<Vec<String>>,
    /// `@check("startsAt < endsAt")`: what holds on every row.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<Condition>,
    /// `@no_overlap("business, startsAt, endsAt")`: no two records at once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_overlap: Option<NoOverlap>,
    /// `@reverse("note") tags: Set<NoteTag>`: the records of a model whose
    /// reference names this one. No column: lists follow them.
    #[serde(skip_serializing_if = "IndexMap::is_empty")]
    pub reverses: IndexMap<String, Reverse>,
    /// `@search("tags.name")`: text of related records a search of this
    /// one also looks in.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub searches: Vec<String>,
    /// `@materialize`: who may read each record is kept in an access table.
    pub materialize: bool,
    /// `@global`: its records are in no tenant, and whoever the rules allow
    /// reaches them from every one. A model that is so without saying it is
    /// refused: see [`Resolver::say_global`].
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub global: bool,
    /// `@external`: the table belongs to the runtime (Atom's `entities`,
    /// `tenants`); Proton reads it but never creates or migrates it.
    pub external: bool,
    /// `@soft_delete("deleted_at")`: rows whose column is set are deleted and
    /// left out of every read.
    pub soft_delete: Option<String>,
    /// `@login("password, oauth")`: how Atom lets callers of this kind sign in.
    pub logins: Vec<String>,
    pub access: Access,
    /// The fields that hold the record's parents (`entity Device in
    /// [DeviceGroup]` and a `DeviceGroup` field, or a `Set<DeviceGroup>`): a
    /// grant on a parent covers the record, as Cedar's `resource in
    /// ?resource` does, and a grant to a caller's group covers the caller.
    /// The tenant is a parent too, and not listed here.
    pub parents: Vec<String>,
    /// Actions of the app's own on this model, beyond read, create, update
    /// and delete: `publish` on a Channel.
    pub actions: Vec<String>,
    /// Built-in properties switched off for this model, with the reason.
    pub skip: BTreeMap<String, String>,
    #[serde(skip)]
    pub raw_rules: Vec<RawRule>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Prelude,
    Project,
    Extended,
    Generated,
}

/// The kind of caller a principal model holds: `user` and `device` for
/// Proton's built-ins, or the name a project gives its own (`@principal
/// entity Sensor` holds `sensor`s). A caller's kind names its model.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct PrincipalKind(String);

impl PrincipalKind {
    /// A kind is a lowercase name: `user`, `sensor`, `service_account`.
    pub fn new(name: &str) -> Option<PrincipalKind> {
        let mut chars = name.chars();
        let ok = chars.next().is_some_and(|c| c.is_ascii_lowercase())
            && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        ok.then(|| PrincipalKind(name.to_string()))
    }

    pub fn user() -> PrincipalKind {
        PrincipalKind("user".into())
    }

    pub fn device() -> PrincipalKind {
        PrincipalKind("device".into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Scope {
    /// Not inside any tenant.
    Global,
    /// The tenant model itself.
    TenantRoot,
    /// Belongs to a tenant through the named reference field.
    Tenant { field: String },
}

#[derive(Clone, Debug, Serialize)]
pub struct Field {
    pub name: String,
    pub column: String,
    pub ty: FieldType,
    pub optional: bool,
    pub unique: bool,
    pub default: Option<Lit>,
    pub length: Option<(u32, u32)>,
    /// `@pattern("^[a-z0-9-]+$")`: a regular expression the text must match.
    pub pattern: Option<String>,
    /// A regular expression the text must not match: the compiler's own,
    /// for an alias that must not look like an id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reject: Option<String>,
    /// `@search`: a list's search looks through it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search: Option<Search>,
    /// Added by the compiler (tenant columns, join model references).
    pub implicit: bool,
    /// `@on_delete("cascade")` on a reference: the record goes when the one
    /// it references is deleted.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cascade: bool,
    /// `@created`, `@updated` or the field `@soft_delete` names: a time the
    /// runtime sets, in Unix seconds, never the client.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stamp: Option<Stamp>,
    /// `@once`: it can be filled, and then neither changed nor emptied.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub once: bool,
}

/// What the runtime sets a field to: the time the record is made, each time
/// it is written, or when it is deleted; or how often it was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stamp {
    Created,
    Updated,
    Deleted,
    /// `@revision`: 1 on a new record, and one more with each write.
    Revision,
}

/// The records of `target` whose reference `field` is this record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Reverse {
    pub target: String,
    pub field: String,
}

/// How a field's text is searched.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Search {
    /// `@search("unless encrypted")`: a Bool field of the record; while it is
    /// true, the text is not searched.
    pub unless: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FieldType {
    Scalar {
        scalar: Scalar,
    },
    Enum {
        values: Vec<String>,
        /// The Cedar enum entity type it was declared with, if any.
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// To-one reference to a model.
    Ref {
        target: String,
    },
    /// Reference to any principal (User or Device).
    PrincipalRef,
    /// To-many relation stored in `through`.
    Many {
        target: String,
        through: String,
        /// Column in `through` that points back to this model.
        self_column: String,
        /// Column in `through` that points to the target.
        target_column: String,
    },
    /// Set of role names (tenant membership).
    Roles,
}

/// The largest whole number up to which a double holds each one.
pub const EXACT: i64 = (1 << 53) - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scalar {
    Text,
    Int,
    BigInt,
    Bool,
    Money,
    Uuid,
    Timestamp,
    Date,
    Duration,
    Json,
}

impl Scalar {
    fn parse(s: &str) -> Option<Scalar> {
        Some(match s {
            "text" => Scalar::Text,
            "int" => Scalar::Int,
            "bigint" => Scalar::BigInt,
            "bool" => Scalar::Bool,
            "money" => Scalar::Money,
            "uuid" => Scalar::Uuid,
            "timestamp" => Scalar::Timestamp,
            "date" => Scalar::Date,
            "duration" => Scalar::Duration,
            "json" => Scalar::Json,
            _ => return None,
        })
    }

    /// The largest number it holds, either way. Beyond 2^53 a JSON number is
    /// rounded by JavaScript and by others: only a `bigint` goes there.
    pub fn most(self) -> i64 {
        match self {
            Scalar::BigInt => i64::MAX,
            _ => EXACT,
        }
    }

    /// Integer-like scalars support ordering and arithmetic in rules.
    pub fn is_numeric(self) -> bool {
        matches!(
            self,
            Scalar::Int
                | Scalar::BigInt
                | Scalar::Money
                | Scalar::Timestamp
                | Scalar::Date
                | Scalar::Duration
        )
    }
}

/// A literal value: defaults, rule constants and fixture values.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(untagged)]
pub enum Lit {
    Bool(bool),
    Int(i64),
    Str(String),
}

impl std::fmt::Display for Lit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Lit::Bool(b) => write!(f, "{b}"),
            Lit::Int(i) => write!(f, "{i}"),
            Lit::Str(s) => write!(f, "'{s}'"),
        }
    }
}

impl Schema {
    pub fn model(&self, name: &str) -> Option<&Model> {
        self.models.get(name)
    }

    /// The text fields some model's `@search("tags.name")` path ends in.
    pub fn searched_from_afar(&self) -> Vec<(&Model, &Field)> {
        let mut out: Vec<(&Model, &Field)> = Vec::new();
        for m in self.models.values() {
            for p in &m.searches {
                let segs: Vec<&str> = p.split('.').collect();
                let (last, hops) = segs.split_last().expect("split gives one at least");
                let mut at = Some(m);
                for seg in hops {
                    let next = at.and_then(|a| match (a.reverses.get(*seg), a.fields.get(*seg)) {
                        (Some(r), _) => Some(&r.target),
                        (_, Some(f)) => match &f.ty {
                            FieldType::Ref { target } | FieldType::Many { target, .. } => {
                                Some(target)
                            }
                            _ => None,
                        },
                        _ => None,
                    });
                    at = next.and_then(|t| self.models.get(t));
                }
                if let Some((n, f)) = at.and_then(|n| n.fields.get(*last).map(|f| (n, f))) {
                    if !out
                        .iter()
                        .any(|(o, g)| o.name == n.name && g.name == f.name)
                    {
                        out.push((n, f));
                    }
                }
            }
        }
        out
    }

    /// The records the database deletes with one of `model`: each model
    /// and the column of its reference to `model` that is
    /// `@on_delete("cascade")`, or that joins it to another.
    pub fn cascades(&self, model: &str) -> Vec<(&Model, &Field)> {
        self.models
            .values()
            .flat_map(|m| m.fields.values().map(move |f| (m, f)))
            .filter(|(m, f)| {
                (f.cascade || m.join)
                    && matches!(&f.ty, FieldType::Ref { target } if target == model)
            })
            .collect()
    }

    /// Whether a record of `model` may be outside any tenant: its tenant field
    /// is optional (Atom's callers who signed up on their own). A request
    /// with no tenant reaches those records, as the rules allow; a request in
    /// a tenant never does.
    pub fn may_be_outside(&self, model: &Model) -> bool {
        match &model.scope {
            Scope::Tenant { field } => model.fields[field].optional,
            _ => false,
        }
    }

    /// The field that holds a model's tenant, or `None` for global models.
    pub fn tenant_field<'a>(&self, model: &'a Model) -> Option<&'a str> {
        match &model.scope {
            Scope::Tenant { field } => Some(field),
            _ => None,
        }
    }

    /// The tenant field of the record that reference `f` of `m` names, where
    /// one foreign key holds both, so that the database keeps the two records
    /// in one tenant. There is no such key to a record that may be in no tenant
    /// (a person on Atom, who may also belong to several), to one of the
    /// runtime's own tables, or to a tenant that is not the record's own.
    pub fn tied_by_key<'a>(&'a self, m: &Model, f: &Field) -> Option<&'a str> {
        let (Scope::Tenant { field: own }, FieldType::Ref { target }) = (&m.scope, &f.ty) else {
            return None;
        };
        let target = &self.models[target];
        let theirs = self.tenant_field(target)?;
        let keyed = !m.external && !target.external && !target.fields[theirs].optional;
        (keyed && *own != f.name).then_some(theirs)
    }

    /// Roles implied by `role`, including itself.
    pub fn role_closure(&self, roles: &[String]) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut stack: Vec<String> = roles.to_vec();
        while let Some(r) = stack.pop() {
            if out.insert(r.clone()) {
                if let Some(inc) = self.role_includes.get(&r) {
                    stack.extend(inc.iter().cloned());
                }
            }
        }
        out
    }

    /// The roles that hold `role`: itself, and those that include it.
    pub fn role_holders(&self, role: &str) -> Vec<String> {
        let holds = |r: &&String| self.role_closure(std::slice::from_ref(*r)).contains(role);
        self.roles.iter().filter(holds).cloned().collect()
    }

    /// The platform roles the rules name. Holding one of them lets a caller
    /// past a tenant's guard without being a member: the rules then decide.
    pub fn platform_roles(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        self.each_pred(|p| p.platform_roles(&mut out));
        out
    }

    /// Every request-attribute test in the rules: name, `like`, value.
    pub fn context_tests(&self) -> BTreeSet<(String, bool, String)> {
        let mut out = BTreeSet::new();
        self.each_pred(|p| p.contexts(&mut out));
        out
    }

    fn each_pred(&self, mut f: impl FnMut(&crate::policy::Pred)) {
        for m in self.models.values() {
            let a = &m.access;
            let rules = a
                .actions
                .values()
                .chain(a.custom.values())
                .chain(a.fields.values().flat_map(|r| r.values()));
            for r in rules {
                for p in r.allow.iter().chain(r.deny.iter()) {
                    f(p);
                }
            }
        }
    }

    pub fn principal_models(&self) -> impl Iterator<Item = &Model> {
        self.models.values().filter(|m| m.principal.is_some())
    }

    /// Every kind of caller, in a fixed order (a kind's code in proofs is its
    /// place here). A schema without principal models of its own has users
    /// and devices.
    pub fn principal_kinds(&self) -> Vec<PrincipalKind> {
        let mut kinds: Vec<PrincipalKind> = self
            .principal_models()
            .filter_map(|m| m.principal.clone())
            .collect();
        if kinds.is_empty() {
            kinds = vec![PrincipalKind::user(), PrincipalKind::device()];
        }
        kinds.sort();
        kinds.dedup();
        kinds
    }

    /// The code of a kind in proofs, or -1 for a name no caller has.
    pub fn kind_code(&self, kind: &str) -> i64 {
        self.principal_kinds()
            .iter()
            .position(|k| k.as_str() == kind)
            .map_or(-1, |i| i as i64)
    }

    /// The kind with a code, or the first kind for a code out of range.
    pub fn kind_at(&self, code: i64) -> PrincipalKind {
        let kinds = self.principal_kinds();
        usize::try_from(code)
            .ok()
            .and_then(|i| kinds.get(i).cloned())
            .unwrap_or_else(|| kinds[0].clone())
    }
}

impl Model {
    /// Whether the app brought it: the tenant, and what is not of every app,
    /// as a caller to which the app adds nothing, Atom's files, its platform.
    pub fn own(&self) -> bool {
        let every_apps = self.external
            || self.fields.is_empty()
            || self.principal.is_some() && self.fields.values().all(|f| f.implicit);
        matches!(self.origin, Origin::Project | Origin::Extended)
            && (self.scope == Scope::TenantRoot || !every_apps)
    }

    /// The field that marks a row deleted, where rules can read it.
    pub fn deleted(&self) -> Option<&Field> {
        self.fields
            .values()
            .find(|f| f.stamp == Some(Stamp::Deleted))
    }

    /// The field that counts the writes to a record, where it has one.
    pub fn revision(&self) -> Option<&Field> {
        self.fields
            .values()
            .find(|f| f.stamp == Some(Stamp::Revision))
    }

    /// The fields a search looks through: those marked `@search`, and a
    /// caller's name, which Atom gives every caller, so that people can be
    /// found to choose from.
    pub fn searched(&self) -> impl Iterator<Item = &Field> {
        let caller = self.principal.is_some();
        self.fields
            .values()
            .filter(move |f| f.search.is_some() || (caller && f.implicit && f.name == "name"))
    }

    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields.get(name)
    }

    /// Give it actions of the app's own, each once.
    fn add_actions(&mut self, actions: Vec<String>) {
        for a in actions {
            if !self.actions.contains(&a) {
                self.actions.push(a);
            }
        }
    }
}

/// Snake-case a model or field name: `ProjectMember` -> `project_member`.
pub fn snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// One source file: name and contents.
#[derive(Clone)]
pub struct Source {
    pub name: String,
    pub text: String,
}

/// Result of compiling a schema: the IR if resolution succeeded, and every
/// diagnostic found.
pub struct Compiled {
    pub schema: Option<Schema>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Compile schema sources (the `.cedarschema` and `.cedar` files of
/// `schema/`) into the Schema IR, with every policy validated and translated.
pub fn compile(sources: &[Source]) -> Compiled {
    compile_for(sources, Runtime::Proton)
}

/// [`compile`] for a given runtime.
pub fn compile_for(sources: &[Source], runtime: Runtime) -> Compiled {
    let mut r = Resolver {
        runtime,
        ..Resolver::default()
    };
    r.run(sources);
    if !r.diags.is_empty() {
        for d in &mut r.diags {
            d.path = d.path.as_deref().map(cedar_src::user_path);
            if d.file.is_none() {
                let model = d.path.as_deref().and_then(|p| p.split('.').next());
                d.file = model.and_then(|m| r.files.get(m)).cloned();
            }
        }
        return Compiled {
            schema: None,
            diagnostics: r.diags,
        };
    }
    let mut schema = r.finish();
    schema.runtime = runtime;
    let mut diagnostics = cedar::compile_rules(&mut schema);
    if diagnostics.is_empty() {
        diagnostics = crate::materialize::problems(&schema);
    }
    diagnostics.extend(crate::sql::same_columns(&schema));
    if runtime == Runtime::Atom {
        diagnostics.extend(schema.models.values().filter(|m| m.materialize).map(|m| {
            Diagnostic::new(
                "P0170",
                format!("@materialize on {} is not available on Atom yet", m.name),
            )
            .at(m.name.clone())
        }));
        // Atom makes who starts a tenant its first member.
        if let Some(t) = schema.tenant.clone().filter(|_| schema.creator.is_none()) {
            diagnostics.push(
                Diagnostic::new("P0175", format!("nothing says which role of {t} its creator gets"))
                    .at(t)
                    .help("mark one with @creator, such as `@creator admin: Role`; only the one role that no other includes needs no mark"),
            );
        }
        diagnostics.extend(crate::atom::wrong_member_rules(&schema));
    }
    Compiled {
        schema: diagnostics.is_empty().then_some(schema),
        diagnostics,
    }
}

struct RawModel {
    file: String,
    table: Table,
    origin: Origin,
}

#[derive(Default)]
struct Resolver {
    runtime: Runtime,
    diags: Vec<Diagnostic>,
    tenant: Option<String>,
    roles: Vec<String>,
    role_includes: BTreeMap<String, Vec<String>>,
    creators: Vec<String>,
    keep_one: Vec<String>,
    context: BTreeMap<String, BTreeSet<String>>,
    uses: Vec<String>,
    project: IndexMap<String, RawModel>,
    prelude: IndexMap<String, RawModel>,
    extends: Vec<(String, String, Table)>,
    /// Actions a file declares on models of other files: the file, the model
    /// and the actions.
    actions: Vec<(String, String, Vec<String>)>,
    /// The file each model was declared in, for diagnostics.
    files: BTreeMap<String, String>,
    /// Policies by model, from `.cedar` files.
    policies: Vec<(String, RawRule)>,
    models: IndexMap<String, Model>,
}

fn err(code: &'static str, msg: impl Into<String>) -> Diagnostic {
    Diagnostic::new(code, msg)
}

impl Resolver {
    fn run(&mut self, sources: &[Source]) {
        // Each runtime has its own built-in models.
        let (prelude, builtins): (&str, &[&str]) = match self.runtime {
            Runtime::Proton => (PRELUDE, &cedar_src::BUILTINS),
            Runtime::Atom => (ATOM_PRELUDE, &cedar_src::ATOM_BUILTINS),
        };
        match prelude.parse::<Table>() {
            Ok(t) => self.read_models("prelude.toml", &t, Origin::Prelude),
            Err(e) => self.diags.push(err("P0001", format!("prelude: {e}"))),
        }
        for src in sources {
            let result = if src.name.ends_with(".cedarschema") {
                cedar_src::schema_table(&src.name, &src.text, builtins)
                    .map(|t| self.read_file(&src.name, t))
            } else if src.name.ends_with(".cedar") {
                cedar_src::policies(&src.name, &src.text).map(|ps| self.policies.extend(ps))
            } else {
                Err(vec![err(
                    "P0002",
                    "sources are .cedarschema and .cedar files",
                )
                .in_file(&src.name)])
            };
            if let Err(ds) = result {
                self.diags.extend(ds);
            }
        }
        if !self.diags.is_empty() {
            return;
        }
        self.include_prelude();
        self.build_models();
        if !self.diags.is_empty() {
            return;
        }
        self.apply_extends();
        self.attach_actions();
        self.tenant_time_zone();
        if self.runtime == Runtime::Atom {
            self.atom_principals();
        }
        self.check_refs();
        self.check_revisions();
        self.check_patterns();
        self.check_search();
        self.check_cascades();
        self.mark_deletions();
        self.check_reverses();
        self.check_searches();
        if !self.diags.is_empty() {
            return;
        }
        self.resolve_many();
        self.resolve_scopes();
        self.say_global();
        self.resolve_parents();
        self.add_grants();
        self.check_roles();
        self.attach_policies();
    }

    /// Give every policy to the model it names.
    fn attach_policies(&mut self) {
        for (model, rule) in std::mem::take(&mut self.policies) {
            match self.models.get_mut(&model) {
                Some(m) => m.raw_rules.push(rule),
                None => {
                    let mut d =
                        err("P0215", format!("unknown model `{model}`")).at(rule.path.clone());
                    if let Some(c) = closest(&model, self.models.keys().map(String::as_str)) {
                        d = d.help(format!("did you mean `{c}`?"));
                    }
                    self.diags.push(d);
                }
            }
        }
    }

    fn read_file(&mut self, file: &str, mut t: Table) {
        if let Some(v) = t.remove("tenant") {
            match v.as_str() {
                Some(s) if self.tenant.is_none() => self.tenant = Some(s.to_string()),
                Some(_) => self.diags.push(
                    err("P0101", "tenant is declared twice")
                        .in_file(file)
                        .at("tenant"),
                ),
                None => self.diags.push(
                    err("P0102", "tenant must be a model name")
                        .in_file(file)
                        .at("tenant"),
                ),
            }
        }
        if let Some(v) = t.remove("roles") {
            match string_list(&v) {
                Some(list) => self.roles.extend(list),
                None => self.diags.push(
                    err("P0103", "roles must be a list of names")
                        .in_file(file)
                        .at("roles"),
                ),
            }
        }
        for (key, roles) in [
            ("creator", &mut self.creators),
            ("keep_one", &mut self.keep_one),
        ] {
            roles.extend(
                t.remove(key)
                    .as_ref()
                    .and_then(string_list)
                    .unwrap_or_default(),
            );
        }
        if let Some(v) = t.remove("use") {
            match string_list(&v) {
                Some(list) => self.uses.extend(list),
                None => self.diags.push(
                    err("P0104", "use must be a list of built-in model names")
                        .in_file(file)
                        .at("use"),
                ),
            }
        }
        if let Some(Value::Table(inc)) = t.remove("role_includes") {
            for (role, v) in inc {
                match string_list(&v) {
                    Some(list) => {
                        self.role_includes.entry(role).or_default().extend(list);
                    }
                    None => self.diags.push(
                        err("P0105", "role_includes values must be lists of roles")
                            .in_file(file)
                            .at(format!("role_includes.{role}")),
                    ),
                }
            }
        }
        if let Some(Value::Table(ctx)) = t.remove("context") {
            for (action, v) in ctx {
                match string_list(&v) {
                    Some(names) => self.context.entry(action).or_default().extend(names),
                    None => self.diags.push(
                        err("P0115", "context values must be lists of attribute names")
                            .in_file(file)
                            .at(format!("context.{action}")),
                    ),
                }
            }
        }
        if let Some(Value::Table(on)) = t.remove("actions") {
            for (model, v) in on {
                let actions = string_list(&v).unwrap_or_default();
                self.actions.push((file.to_string(), model, actions));
            }
        }
        if let Some(Value::Table(ext)) = t.remove("extend") {
            for (name, v) in ext {
                match v {
                    Value::Table(body) => self.extends.push((file.to_string(), name, body)),
                    _ => self.diags.push(
                        err("P0106", "extend entries must be tables")
                            .in_file(file)
                            .at(format!("extend.{name}")),
                    ),
                }
            }
        }
        self.read_models(file, &t, Origin::Project);
        for key in t.keys() {
            if key != "model" {
                self.diags.push(
                    err("P0107", format!("unknown top-level key `{key}`"))
                        .in_file(file)
                        .at(key.clone())
                        .help(
                            "expected tenant, roles, role_includes, context, use, model or extend",
                        ),
                );
            }
        }
    }

    fn read_models(&mut self, file: &str, t: &Table, origin: Origin) {
        let Some(models) = t.get("model") else { return };
        let Some(models) = models.as_table() else {
            self.diags.push(
                err("P0108", "`model` must be a table")
                    .in_file(file)
                    .at("model"),
            );
            return;
        };
        for (name, body) in models {
            let Some(body) = body.as_table() else {
                self.diags.push(
                    err("P0108", "a model must be a table")
                        .in_file(file)
                        .at(format!("model.{name}")),
                );
                continue;
            };
            let target = if origin == Origin::Prelude {
                &mut self.prelude
            } else {
                &mut self.project
            };
            if target.contains_key(name) {
                self.diags.push(
                    err("P0109", format!("model `{name}` is defined twice"))
                        .in_file(file)
                        .at(format!("model.{name}")),
                );
                continue;
            }
            target.insert(
                name.clone(),
                RawModel {
                    file: file.to_string(),
                    table: body.clone(),
                    origin,
                },
            );
        }
    }

    /// Pull in the built-in models the project uses, transitively.
    fn include_prelude(&mut self) {
        let mut wanted: BTreeSet<String> = BTreeSet::new();
        wanted.extend(self.uses.iter().cloned());
        wanted.extend(self.tenant.iter().cloned());
        wanted.extend(self.extends.iter().map(|(_, n, _)| n.clone()));
        if self.tenant.is_some() && !self.roles.is_empty() {
            wanted.insert("Membership".into());
        }
        // Atom signs its callers in whether the project names them or not.
        if self.runtime == Runtime::Atom {
            wanted.extend(
                [
                    "Human",
                    "Device",
                    "ServiceAccount",
                    "Workload",
                    "Application",
                    "Agent",
                ]
                .map(String::from),
            );
        }
        for raw in self.project.values() {
            wanted.extend(referenced_models(&raw.table));
        }
        let mut included: BTreeSet<String> = BTreeSet::new();
        let mut stack: Vec<String> = wanted.into_iter().collect();
        while let Some(name) = stack.pop() {
            if self.project.contains_key(&name) || !self.prelude.contains_key(&name) {
                continue;
            }
            if included.insert(name.clone()) {
                stack.extend(referenced_models(&self.prelude[&name].table));
            }
        }
        for name in &self.uses {
            if !self.prelude.contains_key(name) && !self.project.contains_key(name) {
                let names: Vec<&str> = self.prelude.keys().map(String::as_str).collect();
                let mut d = err("P0110", format!("`{name}` is not a built-in model")).at("use");
                if let Some(c) = closest(name, names) {
                    d = d.help(format!("did you mean `{c}`?"));
                }
                self.diags.push(d);
            }
        }
        self.prelude.retain(|name, _| included.contains(name));
    }

    fn build_models(&mut self) {
        let raws: Vec<(String, RawModel)> = self
            .prelude
            .drain(..)
            .chain(self.project.drain(..))
            .collect();
        for (name, raw) in raws {
            self.files.insert(name.clone(), raw.file.clone());
            if let Some(m) = self.build_model(&name, &raw) {
                self.models.insert(name, m);
            }
        }
    }

    fn build_model(&mut self, name: &str, raw: &RawModel) -> Option<Model> {
        let base = format!("model.{name}");
        let mut model = Model {
            name: name.to_string(),
            table: snake(name),
            origin: raw.origin,
            principal: None,
            membership: false,
            join: false,
            scope: Scope::Global,
            fields: IndexMap::new(),
            indexes: Vec::new(),
            uniques: Vec::new(),
            checks: Vec::new(),
            no_overlap: None,
            reverses: IndexMap::new(),
            searches: Vec::new(),
            materialize: false,
            global: false,
            external: false,
            soft_delete: None,
            logins: Vec::new(),
            access: Access::default(),
            parents: Vec::new(),
            actions: Vec::new(),
            skip: BTreeMap::new(),
            raw_rules: Vec::new(),
        };
        let mut scoped = false;
        for (key, v) in &raw.table {
            let path = format!("{base}.{key}");
            match key.as_str() {
                "table" => match v.as_str() {
                    Some(s) => model.table = s.to_string(),
                    None => self
                        .diags
                        .push(err("P0111", "table must be a string").at(path)),
                },
                "principal" => match v.as_str().and_then(PrincipalKind::new) {
                    Some(k) => model.principal = Some(k),
                    None => self.diags.push(
                        err(
                            "P0112",
                            "principal names a kind of caller: a lowercase name",
                        )
                        .at(path),
                    ),
                },
                "membership" => model.membership = v.as_bool().unwrap_or(false),
                "materialize" => model.materialize = v.as_bool().unwrap_or(false),
                "external" => model.external = v.as_bool().unwrap_or(false),
                "logins" => {
                    for way in v.as_array().into_iter().flatten().filter_map(Value::as_str) {
                        if LOGINS.contains(&way) {
                            model.logins.push(way.to_string());
                        } else {
                            let mut d = err("P0172", format!("unknown way to log in `{way}`"))
                                .at(path.clone());
                            if let Some(c) = closest(way, LOGINS) {
                                d = d.help(format!("did you mean `{c}`?"));
                            }
                            self.diags.push(d);
                        }
                    }
                }
                "soft_delete" => match v.as_str() {
                    Some(c) if !c.is_empty() => model.soft_delete = Some(c.to_string()),
                    _ => self.diags.push(
                        err(
                            "P0117",
                            "soft_delete names the column that marks a row deleted",
                        )
                        .at(path),
                    ),
                },
                "scoped" => scoped = v.as_bool().unwrap_or(false),
                "global" => model.global = v.as_bool().unwrap_or(false),
                // Parent types for now; `resolve_parents` turns them into the
                // fields that hold them.
                "parents" => model.parents = string_list(v).unwrap_or_default(),
                "searches" => model.searches = string_list(v).unwrap_or_default(),
                "reverses" => {
                    for (name, r) in v.as_table().into_iter().flatten() {
                        let get = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or_default();
                        model.reverses.insert(
                            name.clone(),
                            Reverse {
                                target: get("target").into(),
                                field: get("field").into(),
                            },
                        );
                    }
                }
                "actions" => model.actions = string_list(v).unwrap_or_default(),
                "check" => match crate::row_check::parse(v.as_str().unwrap_or_default()) {
                    Ok(all) => model.checks = all,
                    Err(e) => self.diags.push(err("P0185", e).at(format!("{path}.check"))),
                },
                "no_overlap" => match crate::overlap::parse(v.as_str().unwrap_or_default()) {
                    Ok(of) => model.no_overlap = Some(of),
                    Err(e) => self
                        .diags
                        .push(err("P0187", e).at(format!("{path}.no_overlap"))),
                },
                k @ ("indexes" | "uniques") => match v.as_array() {
                    Some(list) => {
                        for ix in list {
                            match string_list(ix) {
                                Some(cols) if k == "uniques" => model.uniques.push(cols),
                                Some(cols) => model.indexes.push(cols),
                                None => self.diags.push(
                                    err("P0113", "an index is a list of field names")
                                        .at(path.clone()),
                                ),
                            }
                        }
                    }
                    None => self
                        .diags
                        .push(err("P0113", "indexes must be a list of lists").at(path)),
                },
                "fields" => match v.as_table() {
                    Some(fields) => {
                        for (fname, fv) in fields {
                            if let Some(f) = self.parse_field(&format!("{path}.{fname}"), fname, fv)
                            {
                                model.fields.insert(fname.clone(), f);
                            }
                        }
                    }
                    None => self
                        .diags
                        .push(err("P0114", "fields must be a table").at(path)),
                },
                "verify" => {
                    if let Some(skip) = v.get("skip").and_then(Value::as_table) {
                        for (prop, reason) in skip {
                            model.skip.insert(
                                prop.clone(),
                                reason.as_str().unwrap_or("no reason given").to_string(),
                            );
                        }
                    }
                }
                other => self.diags.push(
                    err("P0116", format!("unknown model key `{other}`"))
                        .at(path)
                        .help("expected table, fields, indexes, materialize, verify, scoped or global"),
                ),
            }
        }
        if scoped {
            model.scope = Scope::Tenant {
                field: String::new(),
            };
        }
        for d in self.diags.iter_mut().filter(|d| d.file.is_none()) {
            d.file = Some(raw.file.clone());
        }
        Some(model)
    }

    fn parse_field(&mut self, path: &str, name: &str, v: &Value) -> Option<Field> {
        let mut field = Field {
            name: name.to_string(),
            column: snake(name),
            ty: FieldType::Scalar {
                scalar: Scalar::Text,
            },
            optional: false,
            unique: false,
            default: None,
            length: None,
            pattern: None,
            reject: None,
            search: None,
            implicit: false,
            cascade: false,
            stamp: None,
            once: false,
        };
        match v {
            Value::String(s) => {
                let (ty, opt) = self.parse_type(path, s)?;
                field.ty = ty;
                field.optional = opt;
            }
            Value::Table(t) => {
                if let Some(values) = t.get("enum") {
                    match string_list(values) {
                        Some(vals) if !vals.is_empty() => {
                            field.ty = FieldType::Enum {
                                values: vals,
                                name: t.get("enum_type").and_then(Value::as_str).map(String::from),
                            }
                        }
                        _ => {
                            self.diags.push(
                                err("P0120", "enum must be a non-empty list of strings").at(path),
                            );
                            return None;
                        }
                    }
                } else if let Some(ty) = t.get("type").and_then(Value::as_str) {
                    let (ty, opt) = self.parse_type(path, ty)?;
                    field.ty = ty;
                    field.optional = opt;
                } else {
                    self.diags
                        .push(err("P0121", "a field table needs `type` or `enum`").at(path));
                    return None;
                }
                for (k, val) in t {
                    match k.as_str() {
                        "type" | "enum" | "enum_type" => {}
                        "optional" => field.optional = val.as_bool().unwrap_or(false),
                        "unique" => field.unique = val.as_bool().unwrap_or(false),
                        "column" => {
                            if let Some(c) = val.as_str() {
                                field.column = c.to_string();
                            }
                        }
                        "default" => field.default = toml_lit(val),
                        "pattern" => match val.as_str() {
                            Some(p) if !p.is_empty() && !p.contains('\'') => {
                                field.pattern = Some(p.to_string())
                            }
                            _ => self.diags.push(
                                err("P0128", "@pattern requires a nonempty regular expression without single quotes")
                                    .at(format!("{path}.pattern")),
                            ),
                        },
                        "created" | "updated" => match &field.ty {
                            FieldType::Scalar { scalar: Scalar::Int | Scalar::BigInt | Scalar::Timestamp } => {
                                field.ty = FieldType::Scalar { scalar: Scalar::Timestamp };
                                field.stamp = Some(if k == "created" { Stamp::Created } else { Stamp::Updated });
                            }
                            _ => self.diags.push(
                                err("P0181", format!("`@{k}` is for a Long: the time, in Unix seconds"))
                                    .at(format!("{path}.{k}")),
                            ),
                        },
                        "revision" => match &field.ty {
                            FieldType::Scalar { scalar: Scalar::Int | Scalar::BigInt } if !field.optional && field.default.is_none() => {
                                field.ty = FieldType::Scalar { scalar: Scalar::BigInt };
                                field.stamp = Some(Stamp::Revision);
                                field.default = Some(Lit::Int(1));
                            }
                            _ => self.diags.push(
                                err("P0184", "`@revision` is for a Long that is not optional and has no default: the runtime counts the writes in it")
                                    .at(format!("{path}.{k}")),
                            ),
                        },
                        "once" => field.once = true,
                        "on_delete" => match val.as_str() {
                            Some("cascade") => field.cascade = true,
                            _ => self.diags.push(
                                err("P0177", "`@on_delete` takes \"cascade\"")
                                    .at(format!("{path}.on_delete")),
                            ),
                        },
                        "search" => {
                            let text = val.as_str().unwrap_or_default().trim();
                            let unless = text.strip_prefix("unless ").map(|u| u.trim().into());
                            if unless.is_none() && !text.is_empty() {
                                self.diags.push(
                                    err("P0176", "`@search` takes nothing, or \"unless <field>\"")
                                        .at(format!("{path}.search")),
                                );
                            }
                            field.search = Some(Search { unless });
                        }
                        "length" => match val.as_array().map(|a| a.as_slice()) {
                            Some([Value::Integer(lo), Value::Integer(hi)]) if lo <= hi => {
                                field.length = Some((*lo as u32, *hi as u32));
                            }
                            _ => self.diags.push(
                                err("P0122", "length must be [min, max]")
                                    .at(format!("{path}.length")),
                            ),
                        },
                        "through" => {
                            if let (FieldType::Many { through, .. }, Some(s)) =
                                (&mut field.ty, val.as_str())
                            {
                                *through = s.to_string();
                            } else {
                                self.diags.push(
                                    err(
                                        "P0123",
                                        "through applies only to list fields such as \"User[]\"",
                                    )
                                    .at(format!("{path}.through")),
                                );
                            }
                        }
                        other => self.diags.push(
                            err("P0124", format!("unknown field option `{other}`"))
                                .at(format!("{path}.{other}")),
                        ),
                    }
                }
            }
            _ => {
                self.diags
                    .push(err("P0125", "a field is a type string or a table").at(path));
                return None;
            }
        }
        if let (FieldType::Enum { values, .. }, Some(Lit::Str(d))) = (&field.ty, &field.default) {
            if !values.contains(d) {
                self.diags.push(
                    err(
                        "P0126",
                        format!("default `{d}` is not one of the enum values"),
                    )
                    .at(format!("{path}.default")),
                );
            }
        }
        if let (FieldType::Scalar { scalar }, Some(Lit::Int(d))) = (&field.ty, &field.default) {
            let most = scalar.most();
            if d.unsigned_abs() > most as u64 {
                self.diags.push(
                    err(
                        "P0126",
                        format!("default {d} must be between -{most} and {most}"),
                    )
                    .at(format!("{path}.default"))
                    .help("a field of @type(\"bigint\") holds more"),
                );
            }
        }
        if matches!(field.ty, FieldType::Ref { .. } | FieldType::PrincipalRef) {
            field.column = format!("{}_id", field.column);
        }
        Some(field)
    }

    /// Parse `"text"`, `"text?"`, `"User"`, `"User[]"`, `"principal"`, `"roles"`.
    fn parse_type(&mut self, path: &str, s: &str) -> Option<(FieldType, bool)> {
        let (s, optional) = match s.strip_suffix('?') {
            Some(rest) => (rest, true),
            None => (s, false),
        };
        if let Some(target) = s.strip_suffix("[]") {
            return Some((
                FieldType::Many {
                    target: target.to_string(),
                    through: String::new(),
                    self_column: String::new(),
                    target_column: String::new(),
                },
                false,
            ));
        }
        if let Some(sc) = Scalar::parse(s) {
            return Some((FieldType::Scalar { scalar: sc }, optional));
        }
        match s {
            "principal" => return Some((FieldType::PrincipalRef, optional)),
            "roles" => return Some((FieldType::Roles, false)),
            _ => {}
        }
        if s.chars().next().is_some_and(char::is_uppercase) {
            return Some((
                FieldType::Ref {
                    target: s.to_string(),
                },
                optional,
            ));
        }
        let scalars = [
            "text",
            "int",
            "bigint",
            "bool",
            "money",
            "uuid",
            "timestamp",
            "date",
            "duration",
            "json",
        ];
        let mut d = err("P0127", format!("unknown type `{s}`")).at(path);
        if let Some(c) = closest(s, scalars) {
            d = d.help(format!("did you mean `{c}`?"));
        } else {
            d = d.help("model names start with a capital letter");
        }
        self.diags.push(d);
        None
    }

    fn apply_extends(&mut self) {
        for (file, name, body) in std::mem::take(&mut self.extends) {
            let path = format!("extend.{name}");
            let Some(existing) = self
                .models
                .get(&name)
                .map(|m| m.fields.keys().cloned().collect::<BTreeSet<String>>())
            else {
                self.diags.push(
                    err("P0130", format!("cannot extend unknown model `{name}`"))
                        .in_file(&file)
                        .at(path),
                );
                continue;
            };
            let mut new_fields = Vec::new();
            if let Some(fields) = body.get("fields").and_then(Value::as_table) {
                for (fname, fv) in fields {
                    let fpath = format!("{path}.fields.{fname}");
                    if existing.contains(fname) {
                        self.diags.push(
                            err("P0131", format!("`{name}` already has a field `{fname}`"))
                                .in_file(&file)
                                .at(fpath),
                        );
                        continue;
                    }
                    if let Some(f) = self.parse_field(&fpath, fname, fv) {
                        new_fields.push(f);
                    }
                }
            }
            let model = self.models.get_mut(&name).expect("checked above");
            if model.origin == Origin::Prelude {
                model.origin = Origin::Extended;
            }
            for f in new_fields {
                model.fields.insert(f.name.clone(), f);
            }
            // A built-in may be put in groups: `entity Device in [Fleet]`,
            // and given actions of the app's own.
            model.parents.extend(
                body.get("parents")
                    .and_then(string_list)
                    .unwrap_or_default(),
            );
            model.add_actions(
                body.get("actions")
                    .and_then(string_list)
                    .unwrap_or_default(),
            );
        }
    }

    /// Give every action to the models it names, whichever file declares them.
    fn attach_actions(&mut self) {
        for (file, name, actions) in std::mem::take(&mut self.actions) {
            if let Some(m) = self.models.get_mut(&name) {
                m.add_actions(actions);
                continue;
            }
            let mut d = err("P0132", format!("action on unknown model `{name}`"))
                .in_file(&file)
                .at(format!("action {}", actions.join(", ")));
            if let Some(c) = closest(&name, self.models.keys().map(String::as_str)) {
                d = d.help(format!("did you mean `{c}`?"));
            }
            self.diags.push(d);
        }
    }

    fn check_patterns(&mut self) {
        for m in self.models.values() {
            for f in m.fields.values() {
                let Some(pattern) = &f.pattern else { continue };
                let path = format!("{}.{}", m.name, f.name);
                let re = match regex::Regex::new(pattern) {
                    Ok(re) => re,
                    Err(e) => {
                        self.diags.push(
                            err("P0128", format!("invalid @pattern: {e}"))
                                .at(format!("{path}.pattern")),
                        );
                        continue;
                    }
                };
                if let Some(Lit::Str(value)) = &f.default {
                    if !re.is_match(value) {
                        self.diags.push(
                            err("P0126", format!("@default must match @pattern `{pattern}`"))
                                .at(format!("{path}.default")),
                        );
                    }
                }
            }
        }
    }

    /// `@search` is on text, and `unless` names a Bool of the same model.
    fn check_search(&mut self) {
        for m in self.models.values() {
            for f in m.fields.values() {
                let Some(search) = &f.search else { continue };
                let is = |f: &Field, s: Scalar| matches!(f.ty, FieldType::Scalar { scalar } if scalar == s);
                let at = format!("{}.{}", m.name, f.name);
                if !is(f, Scalar::Text) {
                    self.diags
                        .push(err("P0176", "`@search` is for text (a String)").at(at.clone()));
                }
                if let Some(u) = &search.unless {
                    if !m.fields.get(u).is_some_and(|f| is(f, Scalar::Bool)) {
                        self.diags.push(
                            err("P0176", format!("{} has no Bool field `{u}`", m.name)).at(at),
                        );
                    }
                }
            }
        }
    }

    /// A search path leads through references, sets and reverses to text.
    fn check_searches(&mut self) {
        for m in self.models.values() {
            for p in &m.searches {
                let segs: Vec<&str> = p.split('.').collect();
                let (last, hops) = segs.split_last().expect("split gives one at least");
                let mut at = m;
                let mut bad = None;
                for seg in hops {
                    let next = match (at.reverses.get(*seg), at.fields.get(*seg).map(|f| &f.ty)) {
                        (Some(r), _) => Some(&r.target),
                        (_, Some(FieldType::Ref { target } | FieldType::Many { target, .. })) => {
                            Some(target)
                        }
                        _ => None,
                    };
                    match next.and_then(|t| self.models.get(t)) {
                        Some(n) => at = n,
                        None => {
                            bad = Some(format!("{}.{seg} is no reference to follow", at.name));
                            break;
                        }
                    }
                }
                let text = matches!(
                    at.fields.get(*last).map(|f| &f.ty),
                    Some(FieldType::Scalar {
                        scalar: Scalar::Text
                    })
                );
                let bad = bad.or_else(|| {
                    (hops.is_empty() || !text)
                        .then(|| format!("`{p}` leads to no text of a related record"))
                });
                if let Some(msg) = bad {
                    self.diags.push(
                        err("P0179", msg)
                            .at(format!("{}.@search", m.name))
                            .help("name a path to a text field, such as `tags.name`; mark the model's own text with `@search` on the field"),
                    );
                }
            }
        }
    }

    /// A reverse names a model whose reference `field` points at this one.
    fn check_reverses(&mut self) {
        for m in self.models.values() {
            for (name, r) in &m.reverses {
                let at = format!("{}.{name}", m.name);
                let back = self
                    .models
                    .get(&r.target)
                    .and_then(|t| t.fields.get(&r.field));
                if m.fields.contains_key(name) {
                    self.diags.push(
                        err("P0178", format!("{} already has a field `{name}`", m.name)).at(at),
                    );
                } else if !matches!(back.map(|f| &f.ty), Some(FieldType::Ref { target }) if *target == m.name)
                {
                    self.diags.push(
                        err(
                            "P0178",
                            format!("{}.{} is no reference to {}", r.target, r.field, m.name),
                        )
                        .at(at)
                        .help(format!(
                            "`@reverse(\"<field>\")` names the field of {} that points here",
                            r.target
                        )),
                    );
                }
            }
        }
    }

    /// A record that goes with another is a reference to it, and the other
    /// is truly deleted: a soft delete only marks it, so nothing would go.
    /// Only the app's own records go: a principal, the tenant and the
    /// runtime's built-ins have lives of their own, which a deleted record
    /// must not end. A chain of cascades deletes only the models that hold
    /// one, so checking each holder covers the chain.
    fn check_cascades(&mut self) {
        for m in self.models.values() {
            for f in m.fields.values().filter(|f| f.cascade) {
                let at = format!("{}.{}", m.name, f.name);
                let kept = if m.principal.is_some() {
                    Some("a principal")
                } else if self.tenant.as_deref() == Some(m.name.as_str()) {
                    Some("the tenant")
                } else if m.origin != Origin::Project {
                    Some("built in")
                } else {
                    None
                };
                if let Some(what) = kept {
                    self.diags.push(
                        err(
                            "P0177",
                            format!("{} is {what}: deleting another record must not delete one", m.name),
                        )
                        .at(at)
                        .help("leave out `@on_delete(\"cascade\")`: then a record that one points at is kept from being deleted"),
                    );
                    continue;
                }
                match &f.ty {
                    FieldType::Ref { target } => {
                        if self
                            .models
                            .get(target)
                            .is_some_and(|t| t.soft_delete.is_some())
                        {
                            self.diags.push(
                                err("P0177", format!("{target} is soft-deleted: deleting one only marks it, so nothing goes with it"))
                                    .at(at),
                            );
                        }
                    }
                    _ => self.diags.push(
                        err("P0177", "`@on_delete` is for a reference to another record").at(at),
                    ),
                }
            }
        }
    }

    /// A field `@soft_delete` names is the column that marks a row deleted,
    /// so rules can read it: a time only the runtime sets.
    fn mark_deletions(&mut self) {
        for m in self.models.values_mut().filter(|m| !m.external) {
            let Some(c) = &m.soft_delete else { continue };
            let Some(f) = m
                .fields
                .values_mut()
                .find(|f| f.name == *c || f.column == *c)
            else {
                continue;
            };
            let time = matches!(
                f.ty,
                FieldType::Scalar {
                    scalar: Scalar::Int | Scalar::BigInt | Scalar::Timestamp
                }
            );
            if !time || !f.optional || f.default.is_some() || f.stamp.is_some() {
                self.diags.push(
                    err(
                        "P0117",
                        format!(
                            "{}.{} marks a row deleted, so it is a time, and optional",
                            m.name, f.name
                        ),
                    )
                    .at(format!("model.{}.fields.{}", m.name, f.name))
                    .help(format!("declare it `{}?: Long`, or leave it out", f.name)),
                );
                continue;
            }
            f.column = c.clone();
            f.ty = FieldType::Scalar {
                scalar: Scalar::Timestamp,
            };
            f.stamp = Some(Stamp::Deleted);
        }
    }

    fn check_revisions(&mut self) {
        for m in self.models.values() {
            for f in m.fields.values().filter(|f| f.once) {
                let set = matches!(f.ty, FieldType::Many { .. } | FieldType::Roles);
                if !f.optional || set || f.stamp.is_some() || f.default.is_some() {
                    let says = "`@once` is for an optional field with no default: it is empty until someone fills it";
                    self.diags
                        .push(err("P0186", says).at(format!("model.{}.fields.{}", m.name, f.name)));
                }
            }
            let of = |f: &&Field| f.stamp == Some(Stamp::Revision);
            let mut all = m.fields.values().filter(of);
            let Some(first) = all.next() else { continue };
            let own = m.principal.is_some() || self.tenant.as_ref() == Some(&m.name);
            let why = match all.next() {
                Some(_) => "keeps one revision, not two",
                // Atom's own API writes these too, and would not count.
                None if own && self.runtime == Runtime::Atom => {
                    "is also written by Atom, which does not count its writes here"
                }
                None => continue,
            };
            self.diags.push(
                err(
                    "P0184",
                    format!("`{}` {why}: leave out `@revision`", m.name),
                )
                .at(format!("model.{}.fields.{}", m.name, first.name)),
            );
        }
    }

    fn check_refs(&mut self) {
        let names: Vec<String> = self.models.keys().cloned().collect();
        if let Some(t) = &self.tenant {
            if !self.models.contains_key(t) {
                let mut d = err("P0140", format!("tenant model `{t}` is not defined")).at("tenant");
                if let Some(c) = closest(t, names.iter().map(String::as_str)) {
                    d = d.help(format!("did you mean `{c}`?"));
                }
                self.diags.push(d);
            }
        }
        for m in self.models.values() {
            for f in m.fields.values() {
                let target = match &f.ty {
                    FieldType::Ref { target } | FieldType::Many { target, .. } => target,
                    _ => continue,
                };
                if !self.models.contains_key(target) {
                    let mut d = err("P0141", format!("unknown model `{target}`"))
                        .at(format!("model.{}.fields.{}", m.name, f.name));
                    let known = names.iter().map(String::as_str).chain(cedar_src::BUILTINS);
                    if let Some(c) = closest(target, known) {
                        d = d.help(format!("did you mean `{c}`?"));
                    }
                    self.diags.push(d);
                }
            }
            for ix in &m.indexes {
                for col in ix {
                    if !m.fields.contains_key(col) {
                        self.diags.push(
                            err("P0142", format!("index names unknown field `{col}`"))
                                .at(format!("model.{}.indexes", m.name)),
                        );
                    }
                }
            }
            for wrong in m.checks.iter().filter_map(|c| c.wrong(m)) {
                self.diags
                    .push(err("P0185", wrong).at(format!("model.{}.check", m.name)));
            }
            if let Some(wrong) = m.no_overlap.as_ref().and_then(|o| o.wrong(m)) {
                self.diags
                    .push(err("P0187", wrong).at(format!("model.{}.no_overlap", m.name)));
            }
            for set in &m.uniques {
                for col in set {
                    let stored = m.fields.get(col).is_some_and(|f| {
                        !matches!(f.ty, FieldType::Many { .. } | FieldType::Roles)
                    });
                    if !stored {
                        self.diags.push(
                            err(
                                "P0142",
                                format!("`@unique` names `{col}`, which is no field with a column"),
                            )
                            .at(format!("model.{}.unique", m.name)),
                        );
                    }
                }
            }
        }
    }

    /// Resolve `X[]` fields to a join model: the named `through` model, or one
    /// generated for the relation.
    fn resolve_many(&mut self) {
        let mut generated: Vec<Model> = Vec::new();
        let mut updates: Vec<(String, String, FieldType)> = Vec::new();
        for m in self.models.values() {
            for f in m.fields.values() {
                let FieldType::Many {
                    target, through, ..
                } = &f.ty
                else {
                    continue;
                };
                let path = format!("model.{}.fields.{}", m.name, f.name);
                let through_name = if through.is_empty() {
                    format!("{}{}", m.name, capitalize(&f.name))
                } else {
                    through.clone()
                };
                let (self_col, target_col) = match self.models.get(&through_name) {
                    Some(tm) if tm.membership => {
                        self.diags.push(
                            err("P0150", "`Membership` is the built-in tenant membership")
                                .at(path)
                                .help(format!(
                                    "name the join model differently, for example through = \"{}{}\"",
                                    m.name,
                                    capitalize(&f.name)
                                )),
                        );
                        continue;
                    }
                    Some(tm) => {
                        let s = tm.fields.values().find(
                            |x| matches!(&x.ty, FieldType::Ref { target: t } if *t == m.name),
                        );
                        let t = tm.fields.values().find(|x| {
                            matches!(&x.ty, FieldType::Ref { target: t } if t == target)
                                && s.is_none_or(|s| s.name != x.name)
                        });
                        match (s, t) {
                            (Some(s), Some(t)) => (s.column.clone(), t.column.clone()),
                            _ => {
                                self.diags.push(
                                    err(
                                        "P0151",
                                        format!(
                                            "join model `{through_name}` needs a reference to `{}` and one to `{target}`",
                                            m.name
                                        ),
                                    )
                                    .at(path),
                                );
                                continue;
                            }
                        }
                    }
                    None => {
                        let src = snake(&m.name);
                        let dst = if *target == m.name {
                            format!("{}_{}", snake(target), snake(&f.name))
                        } else {
                            snake(target)
                        };
                        let mut jm = generated_join(&through_name, &m.name, &src, target, &dst);
                        if generated.iter().any(|g| g.name == jm.name) {
                            jm.name.clear();
                        } else {
                            generated.push(jm);
                        }
                        (format!("{src}_id"), format!("{dst}_id"))
                    }
                };
                updates.push((
                    m.name.clone(),
                    f.name.clone(),
                    FieldType::Many {
                        target: target.clone(),
                        through: through_name,
                        self_column: self_col,
                        target_column: target_col,
                    },
                ));
            }
        }
        for (model, field, ty) in updates {
            self.models[&model].fields[&field].ty = ty;
        }
        for g in generated {
            self.models.insert(g.name.clone(), g);
        }
    }

    /// Decide which models live inside the tenant and give each one a tenant
    /// reference field.
    /// Each parent type of a model is held by exactly one of its reference
    /// fields, which then gives a record's parent.
    fn resolve_parents(&mut self) {
        for m in self.models.values_mut() {
            let mut fields = Vec::new();
            for p in std::mem::take(&mut m.parents) {
                let holders: Vec<&Field> = m
                    .fields
                    .values()
                    .filter(|f| matches!(&f.ty, FieldType::Ref { target } | FieldType::Many { target, .. } if *target == p))
                    .collect();
                match holders.as_slice() {
                    [f] => fields.push(f.name.clone()),
                    [] => self.diags.push(
                        err(
                            "P0118",
                            format!("`{}` is in `{p}` but has no field of type `{p}`", m.name),
                        )
                        .at(m.name.clone())
                        .help(format!(
                            "add the field that holds the parent, such as `{}: {p}`",
                            snake(&p)
                        )),
                    ),
                    _ => self.diags.push(
                        err(
                            "P0118",
                            format!(
                                "`{}` has more than one field of type `{p}`: which is its parent?",
                                m.name
                            ),
                        )
                        .at(m.name.clone()),
                    ),
                }
            }
            m.parents = fields;
        }
        // A record may be in others of its own model, to any depth. Between
        // models a grant is followed one model at a time, so that must end.
        let above = self
            .models
            .values()
            .map(|m| {
                let up = m.parents.iter().filter_map(|f| match &m.fields[f].ty {
                    FieldType::Ref { target } | FieldType::Many { target, .. } => {
                        (*target != m.name).then(|| target.clone())
                    }
                    _ => None,
                });
                (m.name.clone(), up.collect())
            })
            .collect();
        if let Some(ring) = cycle(&above) {
            self.diags.push(
                err(
                    "P0183",
                    format!("models are in each other: {}", ring.join(" in ")),
                )
                .at(ring[0].clone())
                .help("keep one direction as a plain reference, without `in`"),
            );
        }
    }

    /// With grant templates, the `grants` table their grants are rows of:
    /// which template, the caller it gives to, the record (or parent of
    /// records) it gives on, in which tenant, until when.
    fn add_grants(&mut self) {
        let names: BTreeSet<String> = self
            .policies
            .iter()
            .filter_map(|(_, r)| r.grant.clone())
            .collect();
        if names.is_empty() {
            return;
        }
        let Some(tenant) = self.tenant.clone() else {
            self.diags.push(err(
                "P0218",
                "grants need a @tenant: a grant gives access inside one tenant",
            ));
            return;
        };
        for reserved in [GRANT, GRANT_ROLE, GRANT_ROLE_TEMPLATE] {
            if self.models.contains_key(reserved) {
                self.diags.push(
                    err("P0219", format!("`{reserved}` is reserved for grants")).at(reserved),
                );
                return;
            }
        }
        // What a grant may point at: a template's model, and everything its
        // records are in.
        let mut on: BTreeSet<String> = BTreeSet::from([tenant.clone()]);
        let mut stack: Vec<String> = self
            .policies
            .iter()
            .filter(|(_, r)| r.grant.is_some())
            .map(|(m, _)| m.clone())
            .collect();
        while let Some(name) = stack.pop() {
            let Some(m) = self.models.get(&name) else {
                continue;
            };
            if on.insert(name) {
                for f in &m.parents {
                    if let FieldType::Ref { target } | FieldType::Many { target, .. } =
                        &m.fields[f].ty
                    {
                        stack.push(target.clone());
                    }
                }
            }
        }
        let id = if self.runtime == Runtime::Atom {
            Scalar::Uuid
        } else {
            Scalar::BigInt
        };
        // Groups callers are in: a grant may name one in place of a caller.
        let groups: BTreeSet<String> = self
            .models
            .values()
            .filter(|m| m.principal.is_some())
            .flat_map(|m| m.parents.iter().map(move |f| &m.fields[f].ty))
            .filter_map(|ty| match ty {
                FieldType::Ref { target } | FieldType::Many { target, .. } => Some(target.clone()),
                _ => None,
            })
            .collect();
        let enumeration = |values: BTreeSet<String>| FieldType::Enum {
            values: values.into_iter().collect(),
            name: None,
        };
        let generated =
            |name: &str, table: &str, fields: Vec<(&str, &str, FieldType, bool)>, scope: &str| {
                let mut m = generated_join(name, "", "", "", "");
                m.join = false;
                m.table = table.into();
                m.fields = fields
                    .into_iter()
                    .map(|(name, column, ty, optional)| {
                        (
                            name.to_string(),
                            Field {
                                column: column.into(),
                                ..implicit_field(name, ty, optional)
                            },
                        )
                    })
                    .collect();
                m.scope = Scope::Tenant {
                    field: scope.into(),
                };
                m.indexes = Vec::new();
                m
            };
        let mut role = generated(
            GRANT_ROLE,
            "grant_roles",
            vec![
                (
                    "tenant",
                    "tenant_id",
                    FieldType::Ref {
                        target: tenant.clone(),
                    },
                    false,
                ),
                (
                    "name",
                    "name",
                    FieldType::Scalar {
                        scalar: Scalar::Text,
                    },
                    false,
                ),
            ],
            "tenant",
        );
        role.fields["name"].unique = true;
        let bundles = generated(
            GRANT_ROLE_TEMPLATE,
            "grant_role_templates",
            vec![
                (
                    "role",
                    "role_id",
                    FieldType::Ref {
                        target: GRANT_ROLE.into(),
                    },
                    false,
                ),
                ("grant", "grant", enumeration(names.clone()), false),
            ],
            "role",
        );
        self.models.insert(GRANT_ROLE.into(), role);
        self.models.insert(GRANT_ROLE_TEMPLATE.into(), bundles);
        // A grant gives one template, or a custom role and every template in it.
        let mut m = generated(
            GRANT,
            "grants",
            vec![
                (
                    "tenant",
                    "tenant_id",
                    FieldType::Ref { target: tenant },
                    false,
                ),
                ("grant", "grant", enumeration(names), true),
                (
                    "role",
                    "role_id",
                    FieldType::Ref {
                        target: GRANT_ROLE.into(),
                    },
                    true,
                ),
                (
                    "principal",
                    "principal_id",
                    FieldType::PrincipalRef,
                    !groups.is_empty(),
                ),
                ("resource_type", "resource_type", enumeration(on), false),
                (
                    "resource_id",
                    "resource_id",
                    FieldType::Scalar { scalar: id },
                    false,
                ),
                (
                    "expires_at",
                    "expires_at",
                    FieldType::Scalar {
                        scalar: Scalar::BigInt,
                    },
                    true,
                ),
            ],
            "tenant",
        );
        m.indexes = vec![
            vec!["principal".into(), "grant".into()],
            vec!["resource_type".into(), "resource_id".into()],
        ];
        if !groups.is_empty() {
            for (name, ty) in [
                ("group_type", enumeration(groups)),
                ("group_id", FieldType::Scalar { scalar: id }),
            ] {
                m.fields.insert(name.into(), implicit_field(name, ty, true));
            }
            m.indexes.push(vec!["group_type".into(), "group_id".into()]);
        }
        self.models.insert(GRANT.into(), m);
    }

    fn resolve_scopes(&mut self) {
        let Some(tenant) = self.tenant.clone() else {
            for m in self.models.values_mut() {
                m.scope = Scope::Global;
            }
            return;
        };
        let tenant_field_name = snake(&tenant);
        // `in [Tenant]` marks a model as inside the tenant, whichever file
        // declares the tenant: read on its own, a file knows only its own.
        let builtins: &[&str] = match self.runtime {
            Runtime::Proton => &cedar_src::BUILTINS,
            Runtime::Atom => &cedar_src::ATOM_BUILTINS,
        };
        for m in self.models.values_mut() {
            let before = m.parents.len();
            m.parents.retain(|p| *p != tenant);
            if m.parents.len() < before && !builtins.contains(&m.name.as_str()) {
                m.scope = Scope::Tenant {
                    field: String::new(),
                };
            }
        }
        // Fixpoint: a model is scoped if it references the tenant, is marked
        // scoped, or has a required reference to a scoped model.
        let mut scoped: BTreeMap<String, Option<String>> = BTreeMap::new();
        loop {
            let mut changed = false;
            for m in self.models.values() {
                if m.name == tenant || scoped.contains_key(&m.name) {
                    continue;
                }
                let to_tenant =
                    |f: &&Field| matches!(&f.ty, FieldType::Ref { target } if *target == tenant);
                let marked = matches!(m.scope, Scope::Tenant { .. });
                // A model marked as inside the tenant may hold it in an
                // optional reference (Atom's entities: `tenant_id` is NULL for
                // global ones). A record without a tenant is then never inside
                // one.
                let direct = m
                    .fields
                    .values()
                    .find(|f| !f.optional && to_tenant(f))
                    .or_else(|| {
                        marked
                            .then(|| m.fields.values().find(|f| to_tenant(f)))
                            .flatten()
                    });
                let via = m.fields.values().any(|f| {
                    !f.optional
                        && matches!(&f.ty, FieldType::Ref { target }
                            if scoped.contains_key(target) || *target == tenant)
                });
                if let Some(d) = direct {
                    scoped.insert(m.name.clone(), Some(d.name.clone()));
                    changed = true;
                } else if marked || via {
                    scoped.insert(m.name.clone(), None);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        // On Atom every table names its tenant `tenant_id`, as Atom's own do.
        let atom = self.runtime == Runtime::Atom;
        for m in self.models.values_mut() {
            if m.name == tenant {
                m.scope = Scope::TenantRoot;
                continue;
            }
            match scoped.get(&m.name) {
                Some(Some(field)) => {
                    m.scope = Scope::Tenant {
                        field: field.clone(),
                    }
                }
                Some(None) => {
                    let name = if m.fields.contains_key(&tenant_field_name) {
                        format!("{tenant_field_name}_tenant")
                    } else {
                        tenant_field_name.clone()
                    };
                    m.fields.shift_insert(
                        0,
                        name.clone(),
                        Field {
                            name: name.clone(),
                            column: if atom {
                                "tenant_id".into()
                            } else {
                                format!("{name}_id")
                            },
                            ty: FieldType::Ref {
                                target: tenant.clone(),
                            },
                            optional: false,
                            unique: false,
                            default: None,
                            length: None,
                            pattern: None,
                            reject: None,
                            search: None,
                            implicit: true,
                            cascade: false,
                            stamp: None,
                            once: false,
                        },
                    );
                    m.scope = Scope::Tenant { field: name };
                }
                None => m.scope = Scope::Global,
            }
        }
    }

    /// A model of the project that is in no tenant says `@global`, and no other
    /// does: nothing keeps its records from the people of any tenant but its
    /// rules, and a reference left optional is enough to get there.
    fn say_global(&mut self) {
        let Some(tenant) = self.tenant.clone() else {
            return;
        };
        for m in self.models.values() {
            let own = m.origin == Origin::Project && m.name != crate::atom::PLATFORM_MODEL;
            let global = m.scope == Scope::Global;
            if !own || global == m.global {
                continue;
            }
            let (says, help) = match global {
                true => (
                    format!("{} is in no {tenant}: its rules alone keep it from other tenants", m.name),
                    format!("write `entity {} in [{tenant}]`, or `@global` above it if every tenant shares it", m.name),
                ),
                false => (
                    format!("{} is `@global`, but its records are in a {tenant}", m.name),
                    "take `@global` off, or take out what puts it in a tenant: `in`, or a reference that is not optional".into(),
                ),
            };
            self.diags
                .push(err("P0188", says).at(m.name.clone()).help(help));
        }
    }

    /// The tenant's time zone, an IANA name such as `Europe/Belgrade`: what
    /// `context.weekday`, `hour` and `minute` are in. Without one, UTC.
    fn tenant_time_zone(&mut self) {
        let tenant = self.tenant.clone();
        if let Some(tm) = tenant.as_ref().and_then(|t| self.models.get_mut(t)) {
            if let Some(f) = tm.fields.get(TIME_ZONE) {
                if !matches!(
                    f.ty,
                    FieldType::Scalar {
                        scalar: Scalar::Text
                    }
                ) {
                    let at = format!("{}.{TIME_ZONE}", tm.name);
                    self.diags.push(
                        err("P0182", format!("`{at}` is the tenant's time zone: a String, such as \"Europe/Belgrade\""))
                            .at(at),
                    );
                    return;
                }
            }
            let mut tz = implicit_field(
                TIME_ZONE,
                FieldType::Scalar {
                    scalar: Scalar::Text,
                },
                true,
            );
            // The tenant's admins set it, as they set its other fields.
            tz.implicit = false;
            tz.length = Some((1, 64));
            keep_atom_field(&mut tm.fields, tz);
        }
    }

    /// On Atom every principal model holds what Atom's sign-in needs of a
    /// caller: a name, a status and who manages it, and it is deleted softly.
    /// It may belong to the tenant, and its id is registered in Atom's
    /// `principals` table (see `sql`). The tenant model is Atom's `tenants`.
    fn atom_principals(&mut self) {
        let tenant = self.tenant.clone();
        if let Some(tm) = tenant.as_ref().and_then(|t| self.models.get_mut(t)) {
            tm.table = "tenants".into();
            tm.soft_delete.get_or_insert_with(|| "deleted_at".into());
            let mut alias = implicit_field(
                "alias",
                FieldType::Scalar {
                    scalar: Scalar::Text,
                },
                true,
            );
            alias.unique = true;
            alias.pattern = Some(TENANT_ALIAS.into());
            alias.reject = Some(UUID_SHAPED.into());
            let mut status = implicit_field(
                "status",
                FieldType::Enum {
                    values: ["active", "inactive", "frozen", "deleted"]
                        .map(String::from)
                        .to_vec(),
                    name: None,
                },
                false,
            );
            status.default = Some(Lit::Str("active".into()));
            // Unique among live tenants: Atom finds a tenant by its name.
            let mut name = implicit_field(
                "name",
                FieldType::Scalar {
                    scalar: Scalar::Text,
                },
                false,
            );
            name.unique = true;
            let managed_by = implicit_field(
                "managed_by",
                FieldType::Scalar {
                    scalar: Scalar::Text,
                },
                true,
            );
            for f in [name, alias, status, managed_by] {
                keep_atom_field(&mut tm.fields, f);
            }
        }
        if let Some(m) = self.models.get("User").filter(|m| m.principal.is_none()) {
            self.diags.push(
                err("P0174", "on Atom, callers are `Human` and `Device`").at(m.name.clone()).help(
                    "write `Human` for people; a model of your own that signs in is marked @principal",
                ),
            );
        }
        for m in self.models.values_mut() {
            if m.principal.is_none() {
                if !m.logins.is_empty() {
                    self.diags.push(
                        err("P0173", format!("@login on {} needs @principal", m.name))
                            .at(m.name.clone()),
                    );
                }
                continue;
            }
            let implicit = [
                (
                    "name",
                    FieldType::Scalar {
                        scalar: Scalar::Text,
                    },
                    false,
                    None,
                ),
                (
                    "status",
                    FieldType::Enum {
                        values: ["active", "inactive", "suspended"]
                            .map(String::from)
                            .to_vec(),
                        name: None,
                    },
                    false,
                    Some(Lit::Str("active".into())),
                ),
                (
                    "managed_by",
                    FieldType::Scalar {
                        scalar: Scalar::Text,
                    },
                    true,
                    None,
                ),
            ];
            for (name, ty, optional, default) in implicit {
                let mut f = implicit_field(name, ty, optional);
                f.default = default;
                // A caller's name is its username: one per tenant, or among
                // the global callers.
                f.unique = name == "name";
                keep_atom_field(&mut m.fields, f);
            }
            // A slug the caller is known by, and the id another system gives
            // it (a device's serial): each unique among the live callers of a
            // tenant, or of the global ones.
            let mut alias = implicit_field(
                "alias",
                FieldType::Scalar {
                    scalar: Scalar::Text,
                },
                true,
            );
            alias.unique = true;
            alias.pattern = Some(TENANT_ALIAS.into());
            alias.reject = Some(UUID_SHAPED.into());
            let mut external_id = implicit_field(
                "external_id",
                FieldType::Scalar {
                    scalar: Scalar::Text,
                },
                true,
            );
            external_id.unique = true;
            external_id.length = Some((1, 255));
            // Opaque, but neither starting nor ending with white space.
            external_id.pattern = Some(TRIMMED.into());
            // How many times the caller was written: Atom's optimistic
            // concurrency compares it, and its triggers count each write.
            let mut revision = implicit_field(
                "revision",
                FieldType::Scalar {
                    scalar: Scalar::Int,
                },
                false,
            );
            revision.default = Some(Lit::Int(1));
            for f in [alias, external_id, revision] {
                keep_atom_field(&mut m.fields, f);
            }
            m.soft_delete.get_or_insert_with(|| "deleted_at".into());
            // A caller may belong to the tenant; one without is global.
            if let Some(t) = &tenant {
                let holds = m
                    .fields
                    .values()
                    .any(|f| matches!(&f.ty, FieldType::Ref { target } if target == t));
                if !holds {
                    m.fields.insert(
                        "tenant".into(),
                        Field {
                            name: "tenant".into(),
                            column: "tenant_id".into(),
                            ty: FieldType::Ref { target: t.clone() },
                            optional: true,
                            unique: false,
                            default: None,
                            length: None,
                            pattern: None,
                            reject: None,
                            search: None,
                            implicit: true,
                            cascade: false,
                            stamp: None,
                            once: false,
                        },
                    );
                }
                m.scope = Scope::Tenant {
                    field: String::new(),
                };
            }
        }
    }

    fn check_roles(&mut self) {
        let declared: BTreeSet<&str> = self.roles.iter().map(String::as_str).collect();
        for (role, inc) in &self.role_includes {
            for r in std::iter::once(role).chain(inc) {
                if !declared.contains(r.as_str()) {
                    let mut d = err("P0160", format!("unknown role `{r}`")).at("role_includes");
                    if let Some(c) = closest(r, declared.iter().copied()) {
                        d = d.help(format!("did you mean `{c}`?"));
                    }
                    self.diags.push(d);
                }
            }
        }
        if let Some(cycle) = cycle(&self.role_includes) {
            self.diags.push(
                err(
                    "P0161",
                    format!("role inheritance cycle: {}", cycle.join(" -> ")),
                )
                .at("role_includes"),
            );
        }
        if self.creators.len() > 1 {
            let message = format!("@creator is on {}", self.creators.join(" and "));
            self.diags
                .push(err("P0175", message).help("a tenant's creator gets one role"));
        }
        if self.tenant.is_none() && !self.roles.is_empty() {
            self.diags.push(
                err(
                    "P0162",
                    "roles are held in a tenant, but no tenant is declared",
                )
                .at("roles")
                .help("add tenant = \"YourTenantModel\""),
            );
        }
    }

    fn finish(mut self) -> Schema {
        let creator = self.creators.pop().or_else(|| {
            let included: BTreeSet<&String> = self.role_includes.values().flatten().collect();
            let mut top = self.roles.iter().filter(|r| !included.contains(r));
            top.next().filter(|_| top.next().is_none()).cloned()
        });
        Schema {
            version: 1,
            runtime: Runtime::Proton,
            tenant: self.tenant,
            roles: self.roles,
            role_includes: self.role_includes,
            creator,
            keep_one: self.keep_one,
            models: self.models,
            context: self.context,
            limits: BTreeMap::new(),
            cedar: CedarText::default(),
        }
    }
}

fn generated_join(name: &str, src_model: &str, src: &str, dst_model: &str, dst: &str) -> Model {
    let mut fields = IndexMap::new();
    for (fname, target) in [(src, src_model), (dst, dst_model)] {
        fields.insert(
            fname.to_string(),
            Field {
                name: fname.to_string(),
                column: format!("{fname}_id"),
                ty: FieldType::Ref {
                    target: target.to_string(),
                },
                optional: false,
                unique: false,
                default: None,
                length: None,
                pattern: None,
                reject: None,
                search: None,
                implicit: true,
                cascade: false,
                stamp: None,
                once: false,
            },
        );
    }
    Model {
        name: name.to_string(),
        table: snake(name),
        origin: Origin::Generated,
        principal: None,
        membership: false,
        join: true,
        scope: Scope::Global,
        fields,
        indexes: vec![vec![src.to_string(), dst.to_string()]],
        uniques: Vec::new(),
        checks: Vec::new(),
        no_overlap: None,
        reverses: IndexMap::new(),
        searches: Vec::new(),
        materialize: false,
        global: false,
        external: false,
        soft_delete: None,
        logins: Vec::new(),
        access: Access::default(),
        parents: Vec::new(),
        actions: Vec::new(),
        skip: BTreeMap::new(),
        raw_rules: Vec::new(),
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn string_list(v: &Value) -> Option<Vec<String>> {
    v.as_array()?
        .iter()
        .map(|x| x.as_str().map(str::to_string))
        .collect()
}

fn toml_lit(v: &Value) -> Option<Lit> {
    match v {
        Value::String(s) => Some(Lit::Str(s.clone())),
        Value::Integer(i) => Some(Lit::Int(*i)),
        Value::Boolean(b) => Some(Lit::Bool(*b)),
        _ => None,
    }
}

/// Model names a raw model refers to in its field types.
fn referenced_models(t: &Table) -> Vec<String> {
    let mut out = Vec::new();
    let Some(fields) = t.get("fields").and_then(Value::as_table) else {
        return out;
    };
    for v in fields.values() {
        let ty = match v {
            Value::String(s) => Some(s.as_str()),
            Value::Table(t) => t.get("type").and_then(Value::as_str),
            _ => None,
        };
        if let Some(ty) = ty {
            let ty = ty.trim_end_matches('?').trim_end_matches("[]");
            if ty.chars().next().is_some_and(char::is_uppercase) {
                out.push(ty.to_string());
            }
        }
        if let Some(th) = v.get("through").and_then(Value::as_str) {
            out.push(th.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn src(text: &str) -> Vec<Source> {
        vec![Source {
            name: "app.cedarschema".into(),
            text: text.into(),
        }]
    }

    #[test]
    fn a_model_is_in_the_tenant_whichever_file_declares_it() {
        let source = |name: &str, text: &str| crate::Source {
            name: name.into(),
            text: text.into(),
        };
        let tenant = "@tenant entity Shop { name: String, admin: Role };";
        let models = "entity Paper in [Shop] { shop?: Shop, title: String };
                      entity Bin in [Shop] { title: String };
                      @global entity Notice { shop?: Shop, title: String };";
        let rules = r#"permit (principal, action == Action::"read", resource is Paper);"#;
        for runtime in [Runtime::Proton, Runtime::Atom] {
            let one = [
                source("a.cedarschema", &format!("{tenant}\n{models}")),
                source("a.cedar", rules),
            ];
            let two = [
                source("a.cedarschema", tenant),
                source("b.cedarschema", models),
                source("a.cedar", rules),
            ];
            let scopes = [&one[..], &two[..]].map(|sources| {
                let c = compile_for(sources, runtime);
                let s = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
                ["Paper", "Bin", "Notice"]
                    .map(|m| (s.models[m].scope.clone(), s.models[m].parents.clone()))
            });
            assert_eq!(scopes[0], scopes[1]);
            assert!(matches!(&scopes[1][0].0, Scope::Tenant { field } if field == "shop"));
            assert!(matches!(&scopes[1][1].0, Scope::Tenant { .. }));
            // Only a reference, and an optional one: not inside the tenant.
            assert_eq!(scopes[1][2].0, Scope::Global);
        }
    }

    /// What is in no tenant is so because someone wrote it.
    #[test]
    fn a_model_in_no_tenant_says_so() {
        let found = |models: &str| -> Vec<(&str, String)> {
            let text = format!("@tenant entity Shop {{ name: String, admin: Role }};\n{models}");
            let c = compile(&src(&text));
            let of = |d: &Diagnostic| (d.code, d.path.clone().unwrap_or_default());
            c.diagnostics.iter().map(of).collect()
        };
        let notice = [("P0188", "Notice".to_string())];
        assert_eq!(found("entity Notice { title: String };"), notice);
        // An optional reference does not put it in the tenant.
        assert_eq!(found("entity Notice { shop?: Shop };"), notice);
        assert_eq!(found("@global entity Notice { shop?: Shop };"), []);
        assert_eq!(found("@global entity Notice { shop: Shop };"), notice);
        assert_eq!(found("@global entity Notice in [Shop];"), notice);
        // Built-in people are in no tenant, and so is what joins them.
        assert_eq!(
            found("entity User; entity Page { shop: Shop, by: User };"),
            []
        );
        // Without a tenant there is none to be outside of.
        let c = compile(&src("entity Notice { title: String };"));
        assert!(c.diagnostics.is_empty(), "{:?}", c.diagnostics);
    }

    #[test]
    fn resolves_tenant_scope_and_join_models() {
        let c = compile(&src(r#"
            @tenant
            entity Workspace {
                name: String,
                @includes("viewer") admin: Role,
                viewer: Role,
            };
            entity Project in [Workspace] {
                workspace: Workspace,
                owner: User,
                members: Set<User>,
            };
            entity Task {
                project: Project,
                title: String,
            };
        "#));
        assert!(c.diagnostics.is_empty(), "{:?}", c.diagnostics);
        let s = c.schema.unwrap();
        assert_eq!(s.roles, ["admin", "viewer"]);
        assert_eq!(s.models["Workspace"].scope, Scope::TenantRoot);
        assert_eq!(
            s.models["Project"].scope,
            Scope::Tenant {
                field: "workspace".into()
            }
        );
        // Task reaches the tenant through Project, so it gets its own column.
        assert_eq!(
            s.models["Task"].scope,
            Scope::Tenant {
                field: "workspace".into()
            }
        );
        assert!(s.models["Task"].fields["workspace"].implicit);
        assert!(s.models.contains_key("ProjectMembers"));
        assert!(s.models.contains_key("User"));
        assert!(s.models.contains_key("Membership"));
        assert!(!s.models.contains_key("Device"));
        assert_eq!(s.models["User"].scope, Scope::Global);
    }

    #[test]
    fn reads_annotations_and_enums() {
        let c = compile(&src(r#"
            entity Status enum ["draft", "active"];
            @table("projects") @indexes("status; name, status")
            entity Project {
                @length("1,120") @unique name: String,
                @default("draft") status: Status,
                @type("money") budget?: Long,
                @column("is_done") @default("false") done: Bool,
            };
        "#));
        assert!(c.diagnostics.is_empty(), "{:?}", c.diagnostics);
        let m = &c.schema.unwrap().models["Project"];
        assert_eq!(m.table, "projects");
        assert_eq!(
            m.indexes,
            [
                vec!["status".to_string()],
                vec!["name".into(), "status".into()]
            ]
        );
        let f = &m.fields;
        assert_eq!(f["name"].length, Some((1, 120)));
        assert!(f["name"].unique);
        assert!(matches!(&f["status"].ty, FieldType::Enum { name: Some(n), .. } if n == "Status"));
        assert_eq!(f["status"].default, Some(Lit::Str("draft".into())));
        assert!(f["budget"].optional);
        assert!(matches!(
            f["budget"].ty,
            FieldType::Scalar {
                scalar: Scalar::Money
            }
        ));
        assert_eq!(f["done"].column, "is_done");
    }

    /// The clients read a number as the type of its field says, so a default is
    /// held to that as a write is.
    #[test]
    fn a_default_is_a_number_its_field_holds() {
        let codes = |field: &str| -> Vec<&str> {
            let c = compile(&src(&format!("@global entity A {{ {field} }};")));
            c.diagnostics.iter().map(|d| d.code).collect()
        };
        for (ty, most) in [("int", EXACT), ("money", EXACT), ("bigint", i64::MAX)] {
            for d in [most, -most] {
                let field = format!("@type(\"{ty}\") @default(\"{d}\") n: Long");
                assert!(codes(&field).is_empty(), "{field}");
            }
        }
        for d in [EXACT + 1, -EXACT - 1, i64::MIN] {
            assert_eq!(codes(&format!("@default(\"{d}\") n: Long")), ["P0126"]);
        }
    }

    #[test]
    fn reports_unknown_types_with_hints() {
        let c = compile(&src(r#"
            entity Project {
                owner: Usr,
            };
        "#));
        let codes: Vec<_> = c.diagnostics.iter().map(|d| d.code).collect();
        assert!(codes.contains(&"P0141"), "{:?}", c.diagnostics);
        assert_eq!(
            c.diagnostics[0].help.as_deref(),
            Some("did you mean `User`?")
        );
        assert_eq!(c.diagnostics[0].path.as_deref(), Some("Project.owner"));
    }

    #[test]
    fn rejects_what_cedar_schemas_say_that_proton_does_not_store() {
        for (text, code) in [
            ("entity A { d: decimal };", "P0121"),
            ("entity A { r: { x: Long } };", "P0121"),
            ("entity A { @type(\"money\") s: String };", "P0121"),
            ("entity A { @colour(\"red\") s: String };", "P0121"),
            (
                "entity A; action \"read\" appliesTo { principal: A, resource: A };",
                "P0108",
            ),
            ("entity A {", "P0001"),
        ] {
            let c = compile(&src(text));
            assert!(
                c.diagnostics.iter().any(|d| d.code == code),
                "{text}: {:?}",
                c.diagnostics
            );
        }
    }

    /// `core` declares models, `more` another, and one action for all of them.
    fn two_files(resource: &str, policy: &str) -> Compiled {
        let file = |name: &str, text: &str| Source {
            name: name.into(),
            text: text.into(),
        };
        compile(&[
            file(
                "core.cedarschema",
                "entity Channel { name: String, owner: User };
                 entity Rule { name: String };
                 action \"publish\" appliesTo { principal: [User], resource: [Channel] };",
            ),
            file(
                "more.cedarschema",
                &format!(
                    "entity Dashboard {{ name: String }};
                     action \"share\" appliesTo {{ principal: [User], resource: [{resource}] }};"
                ),
            ),
            file("rules.cedar", policy),
        ])
    }

    #[test]
    fn an_action_applies_to_models_of_any_file() {
        let policy = |model: &str, action: &str| {
            format!(
                "permit (principal is User, action == Action::\"{action}\", resource is {model});"
            )
        };
        let c = two_files("Channel, Dashboard, Device", &policy("Channel", "share"));
        assert!(c.diagnostics.is_empty(), "{:?}", c.diagnostics);
        let models = c.schema.unwrap().models;
        assert_eq!(models["Channel"].actions, ["publish", "share"]);
        assert_eq!(models["Dashboard"].actions, ["share"]);
        assert_eq!(models["Device"].actions, ["share"]);
        assert!(models["Rule"].actions.is_empty());

        // What cannot be meant is said where it is written.
        for (resource, model, action, file, message, help) in [
            (
                "Chanel",
                "Dashboard",
                "read",
                "more.cedarschema",
                "action on unknown model `Chanel`",
                "did you mean `Channel`?",
            ),
            (
                "Channel, Dashboard",
                "Rule",
                "share",
                "rules.cedar",
                "`Rule` has no action `share`, only Channel, Dashboard",
                "add `Rule` to the resource of `share` in the schema",
            ),
            (
                "Channel",
                "Channel",
                "shrae",
                "rules.cedar",
                "Cedar: unrecognized action `Action::\"shrae\"`",
                "did you mean `share`?",
            ),
            (
                "Channel",
                "Channel",
                "archive",
                "rules.cedar",
                "Cedar: unrecognized action `Action::\"archive\"`",
                "declare an action of your own in the schema: `action \"archive\" appliesTo { ... }`",
            ),
        ] {
            let c = two_files(resource, &policy(model, action));
            let [d] = &c.diagnostics[..] else {
                panic!("{:?}", c.diagnostics)
            };
            assert_eq!(d.message, message);
            assert_eq!(d.help.as_deref(), Some(help));
            let at = format!("{:?} {:?}", d.file, d.path);
            assert!(at.contains(file), "{at}");
        }
    }

    #[test]
    fn rejects_role_cycles() {
        let c = compile(&src(r#"
            @tenant
            entity Workspace {
                name: String,
                @includes("b") a: Role,
                @includes("a") b: Role,
            };
        "#));
        assert!(c.diagnostics.iter().any(|d| d.code == "P0161"));
    }

    /// The one that no other includes, or the one that is marked: nobody has to
    /// call it `admin`.
    #[test]
    fn a_tenant_says_which_role_its_creator_gets() {
        let of = |roles: &str| {
            let source = Source {
                name: "schema/app.cedarschema".into(),
                text: format!("@tenant entity Shop {{ name: String, {roles} }};"),
            };
            compile_for(&[source], Runtime::Atom)
        };
        let shop = |roles: &str| {
            let c = of(roles);
            c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics))
        };
        let plain = shop(r#"@includes("clerk") owner: Role, clerk: Role"#);
        assert_eq!(plain.creator.as_deref(), Some("owner"));
        assert_eq!(plain.keep_one, [""; 0]);
        let marked = shop(
            r#"@includes("admin") @keep_one owner: Role, robot: Role,
               @includes("clerk") @creator admin: Role, clerk: Role"#,
        );
        assert_eq!(marked.creator.as_deref(), Some("admin"));
        assert_eq!(marked.keep_one, ["owner"]);
        let mut holders = marked.role_holders("clerk");
        holders.sort();
        assert_eq!(holders, ["admin", "clerk", "owner"]);
        assert_eq!(marked.role_holders("owner"), ["owner"]);
        for wrong in [
            "",
            "owner: Role, clerk: Role",
            "@creator owner: Role, @creator clerk: Role",
        ] {
            let codes: Vec<_> = of(wrong).diagnostics.iter().map(|d| d.code).collect();
            assert_eq!(codes, ["P0175"], "{wrong}");
        }
    }

    /// Records may nest in their own model. Two models in each other have no
    /// top from which a grant could be followed.
    #[test]
    fn rejects_models_in_each_other() {
        let app = |above: &str| {
            compile(&src(&format!(
                r#"
                @tenant entity Org {{ name: String, admin: Role }};
                entity Shelf{above} {{ org: Org, box?: Box }};
                entity Box in [Shelf, Box] {{ org: Org, shelf: Shelf, outer?: Box }};
                "#
            )))
        };
        let c = app("");
        assert!(c.schema.is_some(), "{:?}", c.diagnostics);
        let c = app(" in [Box]");
        let d = c.diagnostics.iter().find(|d| d.code == "P0183");
        let message = d.map(|d| d.message.as_str());
        assert_eq!(
            message,
            Some("models are in each other: Box in Shelf in Box")
        );
    }

    #[test]
    fn rejects_membership_as_join_model() {
        let c = compile(&src(r#"
            @tenant
            entity Workspace { name: String, viewer: Role };
            entity Project {
                workspace: Workspace,
                @through("Membership") members: Set<User>,
            };
        "#));
        assert!(c.diagnostics.iter().any(|d| d.code == "P0150"));
    }

    #[test]
    fn a_field_of_atom_s_the_app_declares_keeps_atom_s_constraints() {
        let sources = [Source {
            name: "schema/app.cedarschema".into(),
            text: r#"
                @tenant entity Shop { @length("1,120") name: String, admin: Role };
                entity Human {
                  @search name: String,
                  @length("1,500") external_id?: String,
                  alias?: String,
                };
            "#
            .into(),
        }];
        let s = compile_for(&sources, Runtime::Atom).schema.unwrap();
        // Atom finds a tenant and a caller by name.
        let shop = &s.models["Shop"].fields["name"];
        assert!(shop.unique && shop.length == Some((1, 120)));
        let human = &s.models["Human"].fields;
        assert!(human["name"].unique && human["name"].search.is_some());
        // A length stays within Atom's; Atom's pattern holds.
        assert_eq!(human["external_id"].length, Some((1, 255)));
        assert!(human["external_id"].pattern.is_some());
        assert!(human["alias"].unique && human["alias"].reject.is_some());
    }

    #[test]
    fn a_reference_may_take_its_record_with_the_one_it_references() {
        let compile = |text: &str| {
            compile_for(
                &[Source {
                    name: "schema/app.cedarschema".into(),
                    text: text.into(),
                }],
                Runtime::Atom,
            )
        };
        let app = r#"
            @tenant entity Shop { admin: Role };
            entity Note in [Shop] { shop: Shop, title: String };
            entity Tag in [Shop] { shop: Shop, @on_delete("cascade") note: Note, name: String };
            entity Pin in [Shop] { shop: Shop, note: Note };
        "#;
        let s = compile(app).schema.unwrap();
        let goes: Vec<(&str, &str)> = s
            .cascades("Note")
            .iter()
            .map(|(m, f)| (m.name.as_str(), f.column.as_str()))
            .collect();
        assert_eq!(goes, [("Tag", "note_id")]);
        // Pin's reference keeps the note while it is pinned.
        let sql = crate::sql::ddl(&s, crate::sql::Dialect::Sqlite);
        let refs: Vec<&str> = sql
            .lines()
            .filter(|l| l.contains(r#"REFERENCES "note""#))
            .collect();
        assert_eq!(refs.len(), 2, "{sql}");
        assert_eq!(
            refs.iter()
                .filter(|l| l.ends_with("ON DELETE CASCADE,"))
                .count(),
            1,
            "{sql}"
        );
        // Deleting a note finds its tags by an index, not a scan.
        assert!(
            sql.contains(r#"CREATE INDEX "tag_note_id_cascade" ON "tag" ("note_id");"#),
            "{sql}"
        );

        let bad = |text: &str| compile(text).diagnostics.iter().any(|d| d.code == "P0177");
        assert!(bad(r#"@tenant entity Shop { admin: Role };
            entity Note in [Shop] { shop: Shop, @on_delete("cascade") title: String };"#));
        assert!(bad(r#"@tenant entity Shop { admin: Role };
            entity Note in [Shop] { shop: Shop, @on_delete("restrict") n: Shop };"#));
        assert!(bad(r#"@tenant entity Shop { admin: Role };
            @soft_delete("deleted_at") entity Note in [Shop] { shop: Shop, title: String };
            entity Tag in [Shop] { shop: Shop, @on_delete("cascade") note: Note };"#));
        // A person, the tenant and Atom's built-ins outlive the app's records.
        let kept = |text: &str| {
            compile(text)
                .diagnostics
                .iter()
                .find(|d| d.code == "P0177")
                .map(|d| d.message.clone())
                .unwrap_or_default()
        };
        assert_eq!(
            kept(
                r#"@tenant entity Shop { admin: Role };
            entity Folder in [Shop] { shop: Shop, name: String };
            entity Human { @on_delete("cascade") folder?: Folder };"#
            ),
            "Human is a principal: deleting another record must not delete one"
        );
        assert_eq!(
            kept(
                r#"@tenant entity Shop { admin: Role, @on_delete("cascade") folder?: Folder };
            entity Folder in [Shop] { shop: Shop, name: String };"#
            ),
            "Shop is the tenant: deleting another record must not delete one"
        );
    }

    /// The field `@soft_delete` names is an optional time, on both runtimes.
    #[test]
    fn a_deletion_mark_is_an_optional_time() {
        for (field, fine) in [
            ("", true),
            (", gone?: Long", true),
            (", gone: Long", false),
            (", gone?: String", false),
            (", @updated gone?: Long", false),
        ] {
            let text = format!(
                r#"@tenant entity Shop {{ admin: Role }};
                   @soft_delete("gone") entity Note in [Shop] {{ shop: Shop{field} }};"#
            );
            let c = compile(&[Source {
                name: "schema/app.cedarschema".into(),
                text,
            }]);
            let refused = c.diagnostics.iter().any(|d| d.code == "P0117");
            assert_eq!(refused, !fine, "{field}: {:?}", c.diagnostics);
        }
    }

    #[test]
    fn a_record_may_be_unique_by_several_fields() {
        let compile = |text: &str| {
            compile_for(
                &[Source {
                    name: "schema/app.cedarschema".into(),
                    text: text.into(),
                }],
                Runtime::Atom,
            )
        };
        let s = compile(
            r#"
            @tenant entity Shop { admin: Role };
            entity Note in [Shop] { shop: Shop, title: String };
            @unique("note, name; name, rank")
            entity Tag in [Shop] { shop: Shop, note: Note, name: String, rank: Long };
        "#,
        )
        .schema
        .unwrap();
        let sql = crate::sql::ddl(&s, crate::sql::Dialect::Sqlite);
        // Within the tenant, as a unique field is.
        assert!(sql.contains(r#"CREATE UNIQUE INDEX "tag_note_name_unique" ON "tag" ("note_id", "name", "shop_id");"#), "{sql}");
        assert!(sql.contains(r#"CREATE UNIQUE INDEX "tag_name_rank_unique" ON "tag" ("name", "rank", "shop_id");"#), "{sql}");

        let bad = |text: &str| compile(text).diagnostics.iter().any(|d| d.code == "P0142");
        assert!(bad(r#"@tenant entity Shop { admin: Role };
            @unique("nme") entity Tag in [Shop] { shop: Shop, name: String };"#));
        assert!(bad(r#"@tenant entity Shop { admin: Role };
            @unique("people") entity Team in [Shop] { shop: Shop, people: Set<Human> };"#));
    }

    #[test]
    fn a_reverse_names_the_reference_that_points_here() {
        let compile = |schema: &str, policy: &str| {
            compile_for(
                &[
                    Source {
                        name: "schema/app.cedarschema".into(),
                        text: schema.into(),
                    },
                    Source {
                        name: "schema/app.cedar".into(),
                        text: policy.into(),
                    },
                ],
                Runtime::Atom,
            )
        };
        let app = |note: &str| {
            format!(
                r#"@tenant entity Shop {{ admin: Role }};
                entity Note in [Shop] {{ shop: Shop, title: String, {note} }};
                entity Tag in [Shop] {{ shop: Shop, note: Note, name: String }};"#
            )
        };
        let c = compile(&app(r#"@reverse("note") tags: Set<Tag>"#), "");
        let s = c.schema.expect("compiles");
        let r = &s.models["Note"].reverses["tags"];
        assert_eq!((r.target.as_str(), r.field.as_str()), ("Tag", "note"));
        // No column, no field: tables and writes never see it.
        assert!(!s.models["Note"].fields.contains_key("tags"));
        assert!(!crate::sql::ddl(&s, crate::sql::Dialect::Sqlite).contains("tags"));

        let code = |schema: &str, policy: &str| -> Vec<&'static str> {
            compile(schema, policy)
                .diagnostics
                .iter()
                .map(|d| d.code)
                .collect()
        };
        assert!(code(&app(r#"@reverse("shop") tags: Set<Tag>"#), "").contains(&"P0178"));
        assert!(code(&app(r#"@reverse("note") tags: Tag"#), "").contains(&"P0178"));
        // `@search("tags.name")` leads through relations to text.
        let searched = |path: &str| {
            format!(
                r#"@tenant entity Shop {{ admin: Role }};
                @search("{path}")
                entity Note in [Shop] {{ shop: Shop, title: String, @reverse("note") tags: Set<Tag> }};
                entity Tag in [Shop] {{ shop: Shop, note: Note, name: String, rank: Long }};"#
            )
        };
        let c = compile(&searched("tags.name"), "");
        let s = c.schema.expect("compiles");
        assert_eq!(s.models["Note"].searches, ["tags.name"]);
        // The child's reference and the text reached get indexes.
        let pg = crate::sql::ddl(&s, crate::sql::Dialect::Postgres);
        assert!(
            pg.contains(r#"CREATE INDEX "tag_note_id_reverse" ON "tag" ("note_id");"#),
            "{pg}"
        );
        assert!(pg.contains(
            r#"CREATE INDEX "tag_name_search" ON "tag" USING gin ("name" public.gin_trgm_ops);"#
        ));
        let lite = crate::sql::ddl(&s, crate::sql::Dialect::Sqlite);
        assert!(lite.contains("tag_note_id_reverse") && !lite.contains("_search"));
        for bad in ["title", "tags.rank", "tags.nope", "title.name", "tags"] {
            assert!(code(&searched(bad), "").contains(&"P0179"), "{bad}");
        }
        // Policies cannot read it yet.
        let read = r#"permit (principal, action == Action::"read", resource is Note) when { resource.tags.isEmpty() };"#;
        assert!(!code(&app(r#"@reverse("note") tags: Set<Tag>"#), read).is_empty());
    }

    #[test]
    fn two_fields_never_want_one_column() {
        let wrong = |fields: &str| -> Vec<String> {
            let text = format!(
                "@tenant entity Shop {{ admin: Role }};\n\
                 entity Note in [Shop] {{ shop: Shop, {fields} }};"
            );
            let source = Source {
                name: "schema/app.cedarschema".into(),
                text,
            };
            let all = compile_for(&[source], Runtime::Atom).diagnostics;
            assert!(all.iter().all(|d| d.code == "P0180"), "{all:?}");
            all.into_iter().map(|d| d.message).collect()
        };
        for (fields, of) in [
            ("author: Human, authorId: String", "`author` and `authorId`"),
            (
                "noteText: String, note_text: String",
                "`noteText` and `note_text`",
            ),
            ("a: String, @column(\"A\") b: String", "`a` and `b`"),
            (
                "@column(\"id\") name: String",
                "the record's own `id` and `name`",
            ),
        ] {
            let got = wrong(fields);
            assert_eq!(got.len(), 1, "{fields}: {got:?}");
            let says = format!("{of} in Note both want the column");
            assert!(got[0].starts_with(&says), "{got:?}");
        }
        assert!(wrong("author: Human, authorName: String").is_empty());
        // PostgreSQL reads 63 bytes of a name.
        let long = |same: usize| {
            let same = "c".repeat(same);
            wrong(&format!(
                "@column(\"{same}a\") a: String, @column(\"{same}b\") b: String"
            ))
        };
        assert_eq!((long(62).len(), long(63).len()), (0, 1));
    }

    #[test]
    fn a_name_given_twice_is_a_problem() {
        let codes = |schema: &str| -> Vec<(&'static str, String)> {
            compile_for(
                &[Source {
                    name: "schema/app.cedarschema".into(),
                    text: schema.into(),
                }],
                Runtime::Atom,
            )
            .diagnostics
            .iter()
            .map(|d| (d.code, d.path.clone().unwrap_or_default()))
            .collect()
        };
        let twice = codes(
            "@tenant entity Shop { admin: Role };\n\
             entity Note in [Shop] {\n  shop: Shop,\n  title: String,\n  \"title\"?: Long,\n};",
        );
        assert_eq!(twice, [("P0180", "line 5".to_string())]);
        // Annotations, nested types, namespaced names and comments are no names.
        let fine = codes(
            "@tenant entity Shop { admin: Role }; // title: one\n\
             entity Note in [Shop] { shop: Shop, @search(\"title: x\") title: String, body?: String };\n\
             entity Tag in [Shop] { shop: Shop, title: String };",
        );
        assert!(fine.iter().all(|(c, _)| *c != "P0180"), "{fine:?}");
    }
}
