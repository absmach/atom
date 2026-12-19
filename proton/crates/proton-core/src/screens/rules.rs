//! Who may do what on a screen, read from the matrix: what the solver says
//! of each role, as far as it concerns people.

use crate::condition;
use crate::schema::{Field, FieldType, Model, Origin, Scalar, Schema, Scope};
use crate::verify::{CellKind, Matrix};
use std::collections::{BTreeMap, BTreeSet};

/// A caller in the tenant who holds no role, as the matrix names it.
const MEMBER: &str = "member";

/// What a person holding one role may do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Access {
    No,
    Yes,
    /// In any of these ways, each needing all its clauses.
    When(Vec<Vec<String>>),
    Unknown,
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

impl<'a> Rules<'a> {
    pub fn new(schema: &'a Schema, matrix: &'a Matrix) -> Self {
        let mut rules = Self {
            schema,
            cells: BTreeMap::new(),
            roles: matrix.roles.iter().map(String::as_str).collect(),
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
            roles.entry(&c.role).or_insert(access);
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

    /// A condition without the ways only a device can meet, and without
    /// saying of a person that they are one.
    fn for_people(&self, model: &str, text: &str) -> Access {
        let kinds = self.schema.models.values().filter_map(|m| {
            let kind = m.principal.as_ref()?.as_str();
            Some((format!("the caller is {kind}"), self.person(&m.name)))
        });
        let kinds: BTreeMap<String, bool> = kinds.collect();
        let mut ways = Vec::new();
        for way in condition::ways(text) {
            let machine = way.iter().any(|c| {
                kinds.get(c) == Some(&false)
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

    /// The roles screens are for. Callers with no role get none of their own,
    /// unless the app has no roles.
    pub fn people(&self) -> Vec<String> {
        if self.schema.roles.is_empty() {
            vec![MEMBER.into()]
        } else {
            self.schema.roles.clone()
        }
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
        let ways: Vec<Vec<String>> = self
            .roles
            .iter()
            .filter_map(|r| reads(r))
            .flatten()
            .collect();
        m.fields.values().find_map(|f| {
            let FieldType::Ref { target } = &f.ty else {
                return None;
            };
            let target = self.schema.model(target)?;
            let prefix = format!("{}.", f.name);
            let through = |c: &String| c.split(' ').any(|word| word.starts_with(&prefix));
            (ways.iter().all(|w| w.iter().any(through))
                && ways.iter().flatten().any(|c| personal(c) && through(c))
                && target.name != m.name
                && self.has_screens(target))
            .then_some(target.name.as_str())
        })
    }

    /// Whether the app's own records of this model get screens.
    pub fn has_screens(&self, m: &Model) -> bool {
        matches!(m.origin, Origin::Project | Origin::Extended)
            && !m.join
            && !m.membership
            && m.scope != Scope::TenantRoot
            && !(m.principal.is_some() && m.origin == Origin::Extended)
            && self.people().iter().any(|r| self.can(&m.name, "read", r))
    }
}

/// A field a person reads or fills in: not the tenant's, nor the compiler's.
pub fn shown(m: &Model, f: &Field) -> bool {
    let tenant = matches!(&m.scope, Scope::Tenant { field } if *field == f.name);
    !tenant
        && !f.implicit
        && !matches!(f.ty, FieldType::Roles | FieldType::Many { .. })
        && m.soft_delete.as_ref() != Some(&f.name)
}

pub fn required(f: &Field) -> bool {
    !f.optional && f.default.is_none()
}

/// When the record was made: nobody types it in.
pub fn stamped(f: &Field) -> bool {
    matches!(
        f.ty,
        FieldType::Scalar {
            scalar: Scalar::Timestamp
        }
    ) && matches!(f.name.as_str(), "createdAt" | "created_at")
}
