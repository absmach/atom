//! What an app's models hold, and what may be sent to change them, as its
//! clients and its own code see it. The types of every language are written
//! from this one description.

use crate::atom::templates_on;
use crate::policy::{Action, FieldAction};
use crate::schema::{Field, FieldType, Model, Origin, Scalar, Schema, Scope, EXACT};
use crate::write::{adds, atoms_own, kept};

/// What a value is, whatever a language calls it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind<'a> {
    Text,
    /// A whole number, an amount or a duration. `large`: it may be one that a
    /// JSON number does not hold exactly (see [`crate::schema::EXACT`]).
    Number {
        large: bool,
    },
    /// Seconds since 1970. They have a first and a last, and no sum.
    Time,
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

/// What may be asked of a field. The planners go by it, and every description
/// of the API: none offers what another refuses.
impl Kind<'_> {
    /// Compared in a filter, sorted by, and made groups of. Whether there is a
    /// value may be asked of every field.
    pub fn compares(self) -> bool {
        !matches!(self, Kind::Json | Kind::Roles)
    }

    /// Added up, and taken the average of.
    pub fn sums(self) -> bool {
        matches!(self, Kind::Number { .. })
    }

    /// Found the least and the most of.
    pub fn ranks(self) -> bool {
        self.sums() || self == Kind::Time
    }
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
    /// A change may be an amount to add to it.
    pub adds: bool,
    /// It comes with the field of this name, and is none itself: a filter or a
    /// sort does not name it.
    pub of: Option<&'a str>,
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
    /// Whether a rule lets anyone do `action`, whoever and whenever, without
    /// an operation of the app that does it for them.
    pub fn allows(&self, action: Action) -> bool {
        let rule = self.model.access.action(action);
        let allow = rule.and_then(|r| r.allow.as_ref());
        allow.is_some_and(|p| !p.in_operation())
    }

    /// The same for a change of `field`.
    pub fn changes(&self, field: &str) -> bool {
        let rule = self.model.access.field(field, FieldAction::Update);
        let allow = rule.and_then(|r| r.allow.as_ref());
        self.allows(Action::Update) || allow.is_some_and(|p| !p.in_operation())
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

pub fn shape<'a>(schema: &'a Schema, m: &'a Model) -> Shape<'a> {
    let mut record = Vec::new();
    for f in m.fields.values() {
        let Some(kind) = kind(f, true) else { continue };
        let masked = m.access.field(&f.name, FieldAction::Read).is_some();
        let value = |name: String, kind, of| Value {
            name,
            kind,
            null: f.optional || masked,
            optional: false,
            adds: false,
            of,
        };
        record.push(value(f.name.clone(), kind, None));
        if matches!(f.ty, FieldType::PrincipalRef) {
            let name = format!("{}_kind", f.name);
            record.push(value(name, Kind::Text, Some(f.name.as_str())));
        }
    }
    let written = || {
        m.fields.values().filter(|f| {
            f.stamp.is_none()
                && !kept(schema, m, f)
                && !matches!(&m.scope, Scope::Tenant { field } if *field == f.name)
        })
    };
    let takes = |f: &'a Field, optional, change: bool| {
        Some(Value {
            name: f.name.clone(),
            kind: kind(f, false)?,
            null: f.optional,
            optional,
            adds: change && adds(schema, m, f),
            of: None,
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
            written()
                .filter_map(|f| takes(f, !needed(f), false))
                .collect()
        }),
        update: written().filter_map(|f| takes(f, true, true)).collect(),
        sets: sets.collect(),
        shares: templates_on(schema, &m.name).into_iter().collect(),
    }
}

/// What `f` holds; none for a set, which is no value of the record.
pub fn kind(f: &Field, read: bool) -> Option<Kind<'_>> {
    Some(match &f.ty {
        FieldType::Scalar { scalar } => match scalar {
            Scalar::Text => Kind::Text,
            Scalar::Bool => Kind::Bool,
            Scalar::Uuid => Kind::Id(None),
            Scalar::Json => Kind::Json,
            Scalar::Timestamp | Scalar::Date => Kind::Time,
            Scalar::Int | Scalar::BigInt | Scalar::Money | Scalar::Duration => Kind::Number {
                // A revision counts writes, one by one.
                large: f.stamp.is_none() && scalar.most() > EXACT,
            },
        },
        FieldType::Enum { values, name } => Kind::OneOf(name.as_deref(), values),
        FieldType::Ref { target } => Kind::Id(Some(target)),
        FieldType::PrincipalRef if read => Kind::Id(None),
        FieldType::PrincipalRef => Kind::Caller,
        FieldType::Roles => Kind::Roles,
        FieldType::Many { .. } => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{AccessContext, Caller};
    use crate::list::{self, ListQuery, Summary};
    use crate::sql::Dialect;
    use crate::write::{update_plan_adding, Values};
    use crate::{schema, Source};
    use serde_json::json;
    use std::collections::BTreeSet;

    fn every_kind() -> Schema {
        let source = |name: &str, text: &str| Source {
            name: name.into(),
            text: text.into(),
        };
        let sources = [
            source(
                "schema/app.cedarschema",
                r#"
                @tenant entity Shop { name: String, admin: Role };
                entity Size enum ["s", "m"];
                entity Tag in [Shop] { shop: Shop, name: String };
                @check("from < until")
                @no_overlap("tag, from, until unless ended")
                entity Stay in [Shop] {
                  shop: Shop, tag: Tag, note?: String, done: Bool, size: Size, sure?: Size,
                  @type("timestamp") from: Long, @type("timestamp") until: Long,
                  @type("timestamp") ended?: Long, @type("timestamp") seen: Long,
                  @type("date") day: Long, @type("duration") lasts: Long,
                  @type("money") price: Long, @type("bigint") bytes: Long, guests: Long, beds?: Long,
                  @type("json") extra?: String, @type("uuid") outside: String,
                  @created at: Long, @revision version: Long, watchers: Set<Human>,
                };"#,
            ),
            source(
                "schema/app.cedar",
                r#"permit (principal, action, resource is Stay) when { principal in resource.shop.admin };
                   permit (principal, action, resource is Tag) when { principal in resource.shop.admin };"#,
            ),
        ];
        let c = schema::compile_for(&sources, schema::Runtime::Atom);
        c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics))
    }

    /// What the descriptions of the API offer is what the planners take.
    #[test]
    fn nothing_is_offered_that_is_refused() {
        let magistrala = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../examples/magistrala");
        let magistrala = crate::project::load(std::path::Path::new(magistrala)).unwrap();
        for s in [every_kind(), magistrala.schema.unwrap()] {
            let ctx = AccessContext {
                caller: Caller {
                    kind: "human".into(),
                    id: list::Value::Text("ada".into()),
                },
                tenant: Some(list::Value::Text("t".into())),
                member: true,
                roles: BTreeSet::from(["admin".to_string()]),
                scopes: None,
                scoped_records: Vec::new(),
                now: 0,
                clock: Default::default(),
                platform_roles: Default::default(),
                context: Default::default(),
            };
            for shape in shapes(&s) {
                let model = &shape.model.name;
                let list = |more: serde_json::Value| {
                    let mut q = json!({ "model": model });
                    q.as_object_mut()
                        .unwrap()
                        .extend(more.as_object().unwrap().clone());
                    let q: ListQuery = serde_json::from_value(q).unwrap();
                    list::list(&s, &q, None, Dialect::Postgres).is_ok()
                };
                let summary = |key: &str, field: &str| {
                    let q: Summary =
                        serde_json::from_value(json!({ "model": model, key: [field] })).unwrap();
                    list::summary_using(&s, &q, None, None, Dialect::Postgres, Default::default())
                        .is_ok()
                };
                for v in &shape.record {
                    let (name, own) = (v.name.as_str(), v.of.is_none());
                    let at = format!("{model}.{name}");
                    let filter = |op: &str| {
                        list(json!({ "filters": [{ "field": name, "op": op, "value": "1" }] }))
                    };
                    assert_eq!(filter("is_null"), own, "{at} is_null");
                    assert_eq!(filter("eq"), own && v.kind.compares(), "{at} eq");
                    let sort = list(json!({ "sort": { "field": name } }));
                    assert_eq!(sort, own && v.kind.compares(), "{at} sort");
                    assert_eq!(summary("by", name), v.kind.compares(), "{at} by");
                    for (key, may) in [
                        ("sum", v.kind.sums()),
                        ("avg", v.kind.sums()),
                        ("min", v.kind.ranks()),
                        ("max", v.kind.ranks()),
                    ] {
                        assert_eq!(summary(key, name), may, "{at} {key}");
                    }
                    let change = |n: i64, add: bool| {
                        let values = Values::from([(v.name.clone(), Some(list::Value::Int(n)))]);
                        let added = add.then(|| v.name.clone()).into_iter().collect();
                        let id = list::Value::Text("r".into());
                        let revision = shape.model.revision().map(|_| 1);
                        update_plan_adding(
                            &s,
                            model,
                            &id,
                            &values,
                            &added,
                            revision,
                            &ctx,
                            Dialect::Sqlite,
                        )
                    };
                    let taken = shape.update.iter().find(|u| u.name == v.name);
                    let adds = taken.is_some_and(|u| u.adds);
                    assert_eq!(change(1, true).is_ok(), adds, "{at} add");
                    if let (Some(_), true) = (taken, v.kind.ranks()) {
                        let large = v.kind == Kind::Number { large: true };
                        assert!(change(EXACT, false).is_ok(), "{at}");
                        assert_eq!(change(EXACT + 1, false).is_ok(), large, "{at} beyond 2^53");
                    }
                }
            }
        }
    }
}
