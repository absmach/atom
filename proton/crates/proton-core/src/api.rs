//! What an app's models hold, and what may be sent to change them, as its
//! clients and its own code see it. The types of every language are written
//! from this one description.

use crate::atom::templates_on;
use crate::policy::{Action, FieldAction};
use crate::schema::{Field, FieldType, Model, Origin, Scalar, Schema, Scope};
use crate::write::{atoms_own, kept};

/// What a value is, whatever a language calls it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind<'a> {
    Text,
    /// A whole number: an amount, seconds since 1970, or a duration.
    Number,
    Bool,
    /// One of these, with the name the schema gives them, if any.
    OneOf(Option<&'a str>, &'a [String]),
    /// The id of a record: of this model, if of one alone.
    Id(Option<&'a str>),
    /// Any caller, as `kind:id`.
    Caller,
    Json,
    Roles,
}

/// A value of a record, by name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Value<'a> {
    pub name: String,
    pub kind: Kind<'a>,
    /// It may be null: there is none, or the caller may not read it.
    pub null: bool,
    /// It may be left out.
    pub optional: bool,
}

/// A model as its records are read and written.
#[derive(Clone, Debug)]
pub struct Shape<'a> {
    pub model: &'a Model,
    /// What a record holds, beside its id.
    pub record: Vec<Value<'a>>,
    /// What a new one takes; none for those Atom's own API makes.
    pub create: Option<Vec<Value<'a>>>,
    /// What a change takes: all may be left out.
    pub update: Vec<Value<'a>>,
    /// Its sets, each with the model of its members.
    pub sets: Vec<(&'a str, &'a str)>,
    /// What a record may be shared as.
    pub shares: Vec<String>,
}

impl Shape<'_> {
    /// Whether a rule lets anyone do `action`, whoever and whenever.
    pub fn allows(&self, action: Action) -> bool {
        let rule = self.model.access.action(action);
        rule.is_some_and(|r| r.allow.is_some())
    }
}

/// The app's models that have records of their own to read, with Atom's
/// callers and tenants.
pub fn shapes(schema: &Schema) -> Vec<Shape<'_>> {
    let own = |m: &&Model| {
        !m.join && !m.membership && m.origin != Origin::Generated && m.name != "Platform"
    };
    let models = schema.models.values().filter(own);
    models.map(|m| shape(schema, m)).collect()
}

fn shape<'a>(schema: &'a Schema, m: &'a Model) -> Shape<'a> {
    let mut record = Vec::new();
    for f in m.fields.values() {
        let Some(kind) = kind(f, true) else { continue };
        let masked = m.access.field(&f.name, FieldAction::Read).is_some();
        let value = |name: String, kind| Value {
            name,
            kind,
            null: f.optional || masked,
            optional: false,
        };
        record.push(value(f.name.clone(), kind));
        if matches!(f.ty, FieldType::PrincipalRef) {
            record.push(value(format!("{}_kind", f.name), Kind::Text));
        }
    }
    let written = || {
        m.fields.values().filter(|f| {
            f.stamp.is_none()
                && !kept(schema, m, f)
                && !matches!(&m.scope, Scope::Tenant { field } if *field == f.name)
        })
    };
    let takes = |f: &'a Field, optional| {
        Some(Value {
            name: f.name.clone(),
            kind: kind(f, false)?,
            null: f.optional,
            optional,
        })
    };
    let sets = m.fields.values().filter_map(|f| match &f.ty {
        FieldType::Many { target, .. } => Some((f.name.as_str(), target.as_str())),
        _ => None,
    });
    Shape {
        model: m,
        record,
        create: (!atoms_own(schema, m)).then(|| {
            let needed = |f: &Field| !(f.optional || f.implicit || f.default.is_some());
            written().filter_map(|f| takes(f, !needed(f))).collect()
        }),
        update: written().filter_map(|f| takes(f, true)).collect(),
        sets: sets.collect(),
        shares: templates_on(schema, &m.name).into_iter().collect(),
    }
}

/// What `f` holds; none for a set, which is no value of the record.
fn kind(f: &Field, read: bool) -> Option<Kind<'_>> {
    Some(match &f.ty {
        FieldType::Scalar { scalar } => match scalar {
            Scalar::Text => Kind::Text,
            Scalar::Bool => Kind::Bool,
            Scalar::Uuid => Kind::Id(None),
            Scalar::Json => Kind::Json,
            Scalar::Int
            | Scalar::BigInt
            | Scalar::Money
            | Scalar::Timestamp
            | Scalar::Date
            | Scalar::Duration => Kind::Number,
        },
        FieldType::Enum { values, name } => Kind::OneOf(name.as_deref(), values),
        FieldType::Ref { target } => Kind::Id(Some(target)),
        FieldType::PrincipalRef if read => Kind::Id(None),
        FieldType::PrincipalRef => Kind::Caller,
        FieldType::Roles => Kind::Roles,
        FieldType::Many { .. } => return None,
    })
}
