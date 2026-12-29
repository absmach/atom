//! Who may do what on a screen, read from the matrix: what the solver says
//! of each role, as far as it concerns people.

use crate::atom;
use crate::condition::{self, GIVEN};
use crate::schema::{Field, FieldType, Model, Origin, Scalar, Schema, Scope, Stamp, GRANT};
use crate::verify::{CellKind, Matrix, NO_ROLE};
use std::collections::{BTreeMap, BTreeSet};

/// Everyone in the tenant, with or without a role, as screens name them. The
/// matrix says what they may do in its row [`NO_ROLE`].
pub const MEMBER: &str = "member";
/// The app's own action that sharing a record is, as Atom asks for it.
pub const MANAGE_ACCESS: &str = "manage_access";

/// What a person holding one role may do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Access {
    No,
    Yes,
    /// In any of these ways, each needing all its clauses.
    When(Vec<Vec<String>>),
    Unknown,
}

impl Access {
    /// Whether it surely allows whatever `other` does: each way of that has
    /// all that some way of this one needs.
    fn covers(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Yes, _) => true,
            (Self::When(ours), Self::When(theirs)) => theirs.iter().all(|way| {
                let within = |own: &Vec<String>| own.iter().all(|c| way.contains(c));
                ours.iter().any(within)
            }),
            _ => self == other,
        }
    }
}

const ACTIONS: [&str; 4] = ["read", "create", "update", "delete"];

/// What people may do with one model's records.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Said {
    pub model: String,
    /// Each role, with what it may.
    pub who: Vec<(String, Vec<May>)>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct May {
    /// None is always.
    pub when: Option<String>,
    pub actions: Vec<String>,
    /// Of what everyone may, the roles it does not hold for, as a rule can
    /// forbid them what others may. What they still may is said of them.
    pub except: Vec<String>,
}

/// The ways to be allowed, as words.
pub fn either(ways: &[Vec<String>]) -> String {
    // Those that take a grant and nothing else are said together.
    let grant = |way: &Vec<String>| match &way[..] {
        [one] => one.strip_prefix(GIVEN).map(str::to_string),
        _ => None,
    };
    let grants: Vec<String> = ways.iter().filter_map(grant).collect();
    let others = ways.iter().filter(|w| grant(w).is_none());
    let mut all: Vec<String> = others.map(|w| w.join(" and ")).collect();
    if !grants.is_empty() {
        all.push(format!("{GIVEN}{}", grants.join(" or ")));
    }
    all.join(", or ")
}

/// Who may do what, as far as it concerns people: a UI has no devices.
pub struct Rules<'a> {
    pub schema: &'a Schema,
    /// By model, target and role.
    cells: BTreeMap<&'a str, BTreeMap<&'a str, BTreeMap<&'a str, Access>>>,
    pub roles: Vec<&'a str>,
}

/// `customer` in `customer is the caller`.
fn callers_field(clause: &str) -> Option<&str> {
    clause
        .strip_suffix(" is the caller")
        .or_else(|| clause.strip_prefix("the caller is "))
        .filter(|f| !f.contains(' '))
}

/// Whether a clause ties the record to the caller.
fn personal(clause: &str) -> bool {
    clause.ends_with(" is the caller") || clause.starts_with("the caller is in ")
}

/// A role of the matrix as screens name it.
fn screen_role(role: &str) -> &str {
    match role {
        NO_ROLE => MEMBER,
        role => role,
    }
}

impl<'a> Rules<'a> {
    pub fn new(schema: &'a Schema, matrix: &'a Matrix) -> Self {
        let mut rules = Self {
            schema,
            cells: BTreeMap::new(),
            roles: matrix.roles.iter().map(|r| screen_role(r)).collect(),
        };
        for c in &matrix.cells {
            let access = match c.kind {
                CellKind::Never => Access::No,
                CellKind::Always => Access::Yes,
                CellKind::Unknown => Access::Unknown,
                CellKind::Conditional => {
                    rules.for_people(&c.model, c.condition.as_deref().unwrap_or(""))
                }
            };
            let targets = rules.cells.entry(&c.model).or_default();
            let roles = targets.entry(&c.target).or_default();
            // An app's own `member` role comes before the caller with no role.
            roles.entry(screen_role(&c.role)).or_insert(access);
        }
        rules
    }

    /// Whether records of `model` are people: callers who sign in themselves.
    pub fn person(&self, model: &str) -> bool {
        self.schema.model(model).is_some_and(|m| {
            m.principal.as_ref().is_some_and(|k| {
                matches!(k.as_str(), "user" | "human")
                    || m.logins.iter().any(|l| l == "password" || l == "oauth")
            })
        })
    }

    /// The model a field path ends at: `order.customer` is a `Human`.
    fn target(&self, model: &str, path: &str) -> Option<&'a str> {
        let mut at: &str = self.schema.model(model)?.name.as_str();
        for part in path.split('.') {
            match &self.schema.model(at)?.fields.get(part)?.ty {
                FieldType::Ref { target } => at = target,
                _ => return None,
            }
        }
        Some(at)
    }

    /// A condition without the ways only a device or the code of an operation
    /// can meet, and without saying of a person that they are one.
    fn for_people(&self, model: &str, text: &str) -> Access {
        let kinds = self.schema.models.values().filter_map(|m| {
            let kind = m.principal.as_ref()?.as_str();
            Some((format!("the caller is {kind}"), self.person(&m.name)))
        });
        let kinds: BTreeMap<String, bool> = kinds.collect();
        let mut ways = Vec::new();
        for way in condition::ways(text) {
            let machine = way.iter().any(|c| {
                c.starts_with(condition::DURING)
                    || kinds.get(c) == Some(&false)
                    || callers_field(c)
                        .and_then(|f| self.target(model, f))
                        .is_some_and(|t| !self.person(t))
            });
            if machine {
                continue;
            }
            let left: Vec<String> = way.into_iter().filter(|c| !kinds.contains_key(c)).collect();
            if left.is_empty() {
                return Access::Yes;
            }
            ways.push(left);
        }
        if ways.is_empty() {
            Access::No
        } else {
            Access::When(ways)
        }
    }

    fn cell(&self, model: &str, target: &str, role: &str) -> Option<&Access> {
        self.cells.get(model)?.get(target)?.get(role)
    }

    pub fn access(&self, model: &str, target: &str, role: &str) -> &Access {
        self.cell(model, target, role).unwrap_or(&Access::No)
    }

    /// The same for one field: the matrix has a cell of its own for a field
    /// with a rule, which counts the record's rule in.
    pub fn field_access(&self, model: &str, action: &str, field: &str, role: &str) -> &Access {
        self.cell(model, &format!("{action} .{field}"), role)
            .unwrap_or_else(|| self.access(model, action, role))
    }

    pub fn can(&self, model: &str, action: &str, role: &str) -> bool {
        *self.access(model, action, role) != Access::No
    }

    /// The roles of `of` that may do `action`.
    pub fn who(&self, model: &str, action: &str, of: &[String]) -> Vec<String> {
        of.iter()
            .filter(|r| self.can(model, action, r))
            .cloned()
            .collect()
    }

    /// Who may do what with the app's own models, as short as it can be said.
    /// Everyone comes first, and a role only with what differs from that.
    pub fn said(&self) -> Vec<Said> {
        let mut out = Vec::new();
        // Not `people`: that leaves everyone out where they read nothing, and
        // what a role shares with them would be said of nobody.
        let everyone = self.has_member().then(|| MEMBER.to_string());
        let people: Vec<String> = everyone
            .into_iter()
            .chain(self.schema.roles.clone())
            .collect();
        let own = |m: &&Model| {
            (self.kept(m) || m.scope == Scope::TenantRoot) && m.name != atom::PLATFORM_MODEL
        };
        for m in self.schema.models.values().filter(own) {
            let Some(targets) = self.cells.get(m.name.as_str()) else {
                continue;
            };
            // As the matrix has them: reading first, the app's own last.
            let mut actions: Vec<&str> = targets.keys().copied().collect();
            let optional = |a: &str| m.scope == Scope::TenantRoot && atom::feature(a).is_some();
            actions.retain(|a| !a.contains(" .") && !optional(a));
            let order = |a: &&str| ACTIONS.iter().position(|b| b == a).unwrap_or(ACTIONS.len());
            actions.sort_by_key(order);
            let mut who = Vec::new();
            for role in people.clone() {
                let mut may: Vec<May> = Vec::new();
                for action in &actions {
                    let access = self.access(&m.name, action, &role);
                    let all = self.has_member() && role != MEMBER;
                    if all && access == self.access(&m.name, action, MEMBER) {
                        continue;
                    }
                    let when = match access {
                        Access::Yes => None,
                        Access::When(ways) => Some(either(ways)),
                        Access::No | Access::Unknown => continue,
                    };
                    let everyone = self.has_member() && role == MEMBER;
                    let less =
                        |r: &&String| everyone && !self.access(&m.name, action, r).covers(access);
                    let except: Vec<String> =
                        self.schema.roles.iter().filter(less).cloned().collect();
                    let action = if *action == MANAGE_ACCESS {
                        "share"
                    } else {
                        action
                    };
                    let action = action.replace('_', " ");
                    match may
                        .iter_mut()
                        .find(|m| m.when == when && m.except == except)
                    {
                        Some(m) => m.actions.push(action),
                        None => may.push(May {
                            when,
                            actions: vec![action],
                            except,
                        }),
                    }
                }
                if !may.is_empty() {
                    let everyone = self.has_member() && role == MEMBER;
                    who.push((if everyone { "Everyone".into() } else { role }, may));
                }
            }
            // One that no person has to do with is for devices and services.
            if self.kept(m) && who.is_empty() {
                continue;
            }
            out.push(Said {
                model: m.name.clone(),
                who,
            });
        }
        out
    }

    /// The roles screens are for. First `member`, everyone in the tenant with
    /// or without a role, where the rules let them read something: most of an
    /// app may be for people who hold no role, as owners of what they made.
    pub fn people(&self) -> Vec<String> {
        let mut people = self.schema.roles.clone();
        let reads = |m: &Model| self.kept(m) && self.can(&m.name, "read", MEMBER);
        if people.is_empty() || self.has_member() && self.schema.models.values().any(reads) {
            people.insert(0, MEMBER.into());
        }
        people
    }

    /// Whether `member` stands for everyone, and is no role of the app's own.
    pub fn has_member(&self) -> bool {
        !self.schema.roles.iter().any(|r| r == MEMBER)
    }

    /// What a record of `model` can be shared as, with what each lets people
    /// do on it and on what it holds: `viewer`, `read Order, OrderLine`. Empty
    /// where records of this model are not shared.
    pub fn shares(&self, model: &str) -> Vec<(String, Vec<String>)> {
        let values = |field: &str| match self.schema.model(GRANT).map(|g| &g.fields[field].ty) {
            Some(FieldType::Enum { values, .. }) => values.clone(),
            _ => Vec::new(),
        };
        let Some(m) = self.schema.model(model) else {
            return Vec::new();
        };
        if m.access.custom(MANAGE_ACCESS).is_none()
            || !values("resource_type").iter().any(|r| r == model)
        {
            return Vec::new();
        }
        let holds = self.holds(model);
        let mut out = Vec::new();
        for share in values("grant") {
            let clause = format!("{GIVEN}{share}");
            let ways = |model: &str, action: &str| -> Vec<&Vec<String>> {
                let of = |r: &&str| match self.access(model, action, r) {
                    Access::When(ways) => ways.as_slice(),
                    _ => &[],
                };
                let all = self.roles.iter().flat_map(of);
                all.filter(|w| w.contains(&clause)).collect()
            };
            let mut what = Vec::new();
            for action in ["read", "create", "update", "delete"] {
                let own = |w: &&Vec<String>| w.iter().any(|c| callers_field(c).is_some());
                let on: Vec<String> = holds
                    .iter()
                    // A grant on a record is there after the record.
                    .filter(|h| !(action == "create" && **h == model))
                    .filter_map(|h| match ways(h, action) {
                        w if w.is_empty() => None,
                        // Whoever makes a record is its author: no news.
                        w if action != "create" && w.iter().all(own) => {
                            Some(format!("their own {h}"))
                        }
                        _ => Some(h.to_string()),
                    })
                    .collect();
                if !on.is_empty() {
                    what.push(format!("{action} {}", on.join(", ")));
                }
            }
            // Of use here only if it opens the record itself.
            if !ways(model, "read").is_empty() {
                out.push((share, what));
            }
        }
        out
    }

    /// The model and those whose records are in its records, at any depth: a
    /// grant on one covers them.
    fn holds(&self, model: &str) -> Vec<&'a str> {
        let mut out: Vec<&str> = Vec::new();
        let mut next: Vec<&str> = self
            .schema
            .model(model)
            .iter()
            .map(|m| m.name.as_str())
            .collect();
        while let Some(at) = next.pop() {
            if out.contains(&at) {
                continue;
            }
            out.push(at);
            let inside = self
                .schema
                .models
                .values()
                .filter(|m| in_of(m, at).is_some());
            next.extend(inside.map(|m| m.name.as_str()));
        }
        out
    }

    /// The sets a person fills on the record, as a project's members: each
    /// field and whose ids it takes, where some role may change it.
    pub fn sets(&self, m: &'a Model) -> Vec<(&'a str, &'a str)> {
        m.fields
            .values()
            .filter_map(|f| match &f.ty {
                FieldType::Many { target, .. } => Some((f.name.as_str(), target.as_str())),
                _ => None,
            })
            .filter(|(f, _)| !self.who_sets(&m.name, f, &self.people()).is_empty())
            .collect()
    }

    /// The roles of `of` that may add to the set and take from it.
    pub fn who_sets(&self, model: &str, field: &str, of: &[String]) -> Vec<String> {
        of.iter()
            .filter(|r| *self.field_access(model, "update", field, r) != Access::No)
            .cloned()
            .collect()
    }

    /// The models listed on this one's page: those that belong to its records
    /// (an order's lines) and are kept there, and those whose records are in
    /// its records (a rack's machines) and have screens of their own.
    pub fn parts(&self, m: &Model) -> Vec<String> {
        self.schema
            .models
            .values()
            .filter(|p| p.name != m.name && self.has_screens(p))
            .filter(|p| {
                self.parent(p) == Some(&m.name)
                    || self.parent(p).is_none() && in_of(p, &m.name).is_some()
            })
            .map(|p| p.name.clone())
            .collect()
    }

    /// Whether records of `m` are made, changed and deleted on the page of the
    /// record they belong to, and need no screens of their own.
    pub fn in_place(&self, m: &Model) -> bool {
        self.parent(m).is_some() && self.parts(m).is_empty()
    }

    /// Whether the role reads only records tied to the caller.
    pub fn reads_own(&self, model: &str, role: &str) -> bool {
        match self.access(model, "read", role) {
            Access::When(ways) => ways.iter().all(|w| w.iter().any(|c| personal(c))),
            _ => false,
        }
    }

    /// Whether `field` is the caller in every way the role may do `action`.
    pub fn is_caller(&self, model: &str, action: &str, role: &str, field: &str) -> bool {
        match self.access(model, action, role) {
            Access::When(ways) => ways
                .iter()
                .all(|w| w.iter().any(|c| callers_field(c) == Some(field))),
            _ => false,
        }
    }

    /// The fields of `model` itself that decide who may read a record.
    pub fn deciding(&self, model: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for role in &self.roles {
            if let Access::When(ways) = self.access(model, "read", role) {
                let fields = ways.iter().flatten().filter_map(|c| callers_field(c));
                out.extend(fields.filter(|f| !f.contains('.')).map(String::from));
            }
        }
        out
    }

    /// The model whose page shows this one's records: the reference every way
    /// to read it goes through, as an order line is read by whoever reads its
    /// order.
    pub fn parent(&self, m: &Model) -> Option<&'a str> {
        let reads = |r: &str| match self.access(&m.name, "read", r) {
            Access::When(ways) => Some(ways.clone()),
            _ => None,
        };
        let all: Vec<Vec<String>> = self
            .roles
            .iter()
            .filter_map(|r| reads(r))
            .flatten()
            .collect();
        m.fields.values().find_map(|f| {
            // A grant on the record it is in covers it too.
            let inside = m.parents.contains(&f.name);
            let granted = |w: &&Vec<String>| w.iter().any(|c| c.starts_with(GIVEN));
            let ways: Vec<_> = all.iter().filter(|w| !(inside && granted(w))).collect();
            let FieldType::Ref { target } = &f.ty else {
                return None;
            };
            let target = self.schema.model(target)?;
            let prefix = format!("{}.", f.name);
            let through = |c: &String| c.split(' ').any(|word| word.starts_with(&prefix));
            (ways.iter().all(|w| w.iter().any(through))
                && ways
                    .iter()
                    .any(|w| w.iter().any(|c| personal(c) && through(c)))
                && target.name != m.name
                && self.has_screens(target))
            .then_some(target.name.as_str())
        })
    }

    /// Whether the app's own records of this model get screens.
    pub fn has_screens(&self, m: &Model) -> bool {
        let reads = |r: &String| self.can(&m.name, "read", r);
        self.kept(m) && (self.can(&m.name, "read", MEMBER) || self.schema.roles.iter().any(reads))
    }

    /// Whether the model is the app's own matter. One of the runtime's, such
    /// as Atom's files, is only where the app's own models refer to it.
    fn kept(&self, m: &Model) -> bool {
        let refers = |o: &&Model| {
            o.origin == Origin::Project
                && !o.external
                && o.fields
                    .values()
                    .any(|f| matches!(&f.ty, FieldType::Ref { target } | FieldType::Many { target, .. } if *target == m.name))
        };
        matches!(m.origin, Origin::Project | Origin::Extended)
            && !m.join
            && !m.membership
            && m.scope != Scope::TenantRoot
            && !(m.principal.is_some() && m.origin == Origin::Extended)
            && (!m.external || self.schema.models.values().any(|o| refers(&o)))
    }

    /// Whether the rules leave a person no choice of `field` in a new record:
    /// every way to create one says what it is, and for each role one says the
    /// caller.
    pub fn decided(&self, model: &str, roles: &[String], field: &str) -> bool {
        let is = format!("{field} is ");
        let caller = |w: &Vec<String>| w.iter().any(|c| callers_field(c) == Some(field));
        roles.iter().all(|r| match self.access(model, "create", r) {
            Access::When(ways) => {
                ways.iter().any(caller)
                    && ways
                        .iter()
                        .all(|w| caller(w) || w.iter().any(|c| c.starts_with(&is)))
            }
            _ => false,
        })
    }
}

/// A field a person reads or fills in: not the tenant's, nor the compiler's.
pub fn shown(m: &Model, f: &Field) -> bool {
    let tenant = matches!(&m.scope, Scope::Tenant { field } if *field == f.name);
    !tenant
        && !f.implicit
        && !matches!(f.ty, FieldType::Roles | FieldType::Many { .. })
        && !matches!(f.stamp, Some(Stamp::Deleted | Stamp::Revision))
}

/// Whether a new record needs a value for it, which the runtime does not set.
pub fn required(f: &Field) -> bool {
    !f.optional && f.default.is_none() && f.stamp.is_none()
}

fn time(f: &Field) -> bool {
    matches!(
        f.ty,
        FieldType::Scalar {
            scalar: Scalar::Timestamp
        }
    )
}

/// When the record was made: nobody types it in.
pub fn stamped(f: &Field) -> bool {
    f.stamp.is_some() || (time(f) && matches!(f.name.as_str(), "createdAt" | "created_at"))
}

/// When the record last changed: nobody types that in either.
pub fn touched(f: &Field) -> bool {
    let name = f.name.to_lowercase().replace('_', "");
    time(f)
        && matches!(
            name.as_str(),
            "updatedat" | "modifiedat" | "changedat" | "editedat"
        )
}

/// The field by which a record of `m` is in one of `parent`, so that a grant
/// on that one covers it.
pub fn in_of<'m>(m: &'m Model, parent: &str) -> Option<&'m Field> {
    m.parents
        .iter()
        .filter_map(|f| m.fields.get(f))
        .find(|f| matches!(&f.ty, FieldType::Ref { target } if target == parent))
}

/// Whether a list of it can be searched.
pub fn searchable(m: &Model) -> bool {
    m.searched().next().is_some()
}
