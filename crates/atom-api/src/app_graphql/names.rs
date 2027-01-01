//! What GraphQL calls the app's models and fields, and which of theirs each
//! name means. Two never share a name: the one that comes later gets another.

use std::collections::HashSet;

use indexmap::IndexMap;
use proton_core::api::{shapes, Kind, Shape};
use proton_core::operations::{Answer, Operation};
use proton_core::policy::Action;
use proton_core::schema::{Schema, Scope};

/// Names that GraphQL or this API has for itself.
const OURS: [&str; 18] = [
    "Query",
    "Mutation",
    "Subscription",
    "String",
    "Int",
    "Float",
    "Boolean",
    "ID",
    "Long",
    "Timestamp",
    "JSON",
    "Written",
    "IdFilter",
    "StringFilter",
    "LongFilter",
    "TimestampFilter",
    "BooleanFilter",
    "JSONFilter",
];

/// Names in one place, such as the fields of a type.
#[derive(Default)]
pub struct Names(HashSet<String>);

impl Names {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `wanted` as GraphQL takes it, or the next one that is free.
    pub fn take(&mut self, wanted: &str) -> String {
        let fits = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let mut name = wanted.replace("::", "_").replace(|c| !fits(c), "_");
        if name.starts_with(|c: char| c.is_ascii_digit()) || name.is_empty() {
            name.insert(0, '_');
        }
        // Two underscores in front are GraphQL's own.
        while name.starts_with("__") {
            name.remove(0);
        }
        while !self.0.insert(name.clone()) {
            name.push('_');
        }
        name
    }
}

/// A field of a record, by where it is in the answer of the engine.
pub enum Out {
    Value(String),
    /// The record that a reference leads to.
    One {
        field: String,
        target: String,
    },
    /// The records of a set or a reverse.
    Many {
        field: String,
        target: String,
    },
    /// Which of the actions named the caller may do with it.
    Allowed,
}

/// What a filter may ask.
pub enum By {
    Value(String),
    /// Of the record a reference leads to, or of one in a set or a reverse.
    Has {
        field: String,
        target: String,
    },
}

/// A model, and what its types and fields are called.
pub struct Of<'a> {
    pub shape: Shape<'a>,
    pub ty: String,
    pub page: String,
    pub filter: String,
    pub sort: String,
    pub sort_field: String,
    pub written: String,
    pub input: String,
    pub set: String,
    pub add: String,
    /// `item` and `items`.
    pub one: String,
    pub many: String,
    pub out: IndexMap<String, Out>,
    pub filters: IndexMap<String, By>,
    pub sorts: IndexMap<String, String>,
    /// What one may do with a record, by its name in the enum `action`.
    pub actions: IndexMap<String, String>,
    pub action: String,
    /// Its records are of a tenant, which a request may name.
    pub tenant: bool,
}

impl Of<'_> {
    pub fn model(&self) -> &str {
        &self.shape.model.name
    }

    pub fn searched(&self) -> bool {
        self.shape.model.searched().next().is_some() || !self.shape.model.searches.is_empty()
    }

    pub fn creates(&self) -> bool {
        self.shape.create.is_some() && self.shape.allows(Action::Create)
    }

    pub fn deletes(&self) -> bool {
        deletes(&self.shape)
    }
}

/// An enum: its type, and what a filter asks of it with.
pub struct OneOf<'a> {
    pub ty: String,
    pub filter: String,
    pub values: &'a [String],
}

pub struct Catalog<'a> {
    pub models: IndexMap<String, Of<'a>>,
    /// Each enum, by its name or by the field it is of.
    pub enums: IndexMap<String, OneOf<'a>>,
    pub operations: Vec<Called<'a>>,
}

/// An operation: the mutation it is, and the type of a result with fields.
pub struct Called<'a> {
    pub name: String,
    pub result: String,
    pub of: &'a Operation,
}

impl<'a> Catalog<'a> {
    pub fn new(schema: &'a Schema, operations: &'a [Operation]) -> Self {
        let mut types = Names::default();
        for name in OURS {
            types.take(name);
        }
        let shapes = shapes(schema);
        // The models first: their names are the ones people know.
        let named: Vec<String> = (shapes.iter()).map(|s| types.take(&s.model.name)).collect();
        let mut roots = Names::default();
        let ones: Vec<String> = named.iter().map(|n| roots.take(&lower(n))).collect();
        let known: HashSet<&str> = shapes.iter().map(|s| s.model.name.as_str()).collect();
        let mut enums = IndexMap::new();
        let mut models = IndexMap::new();
        for ((shape, ty), one) in shapes.iter().cloned().zip(named).zip(ones) {
            let m = shape.model;
            for v in shape.record.iter() {
                if let Kind::OneOf(name, values) = v.kind {
                    let own = enum_key(name, &m.name, &v.name);
                    if values.iter().all(|v| is_enum_value(v)) && !enums.contains_key(&own) {
                        let wanted = match name {
                            Some(name) => name.to_string(),
                            None => format!("{ty}{}", upper(&v.name)),
                        };
                        let ty = types.take(&wanted);
                        let filter = types.take(&format!("{ty}Filter"));
                        enums.insert(own, OneOf { ty, filter, values });
                    }
                }
            }
            // Those of the schema keep their names; what is added gives way.
            let mut fields = Names::default();
            fields.take("id");
            let refers = |kind: &Kind| match kind {
                Kind::Id(Some(to)) if known.contains(to) => Some(to.to_string()),
                _ => None,
            };
            let (mut out, mut filters, mut sorts) =
                (IndexMap::new(), IndexMap::new(), IndexMap::new());
            out.insert("id".to_string(), Out::Value("id".into()));
            filters.insert("id".to_string(), By::Value("id".into()));
            sorts.insert("id".to_string(), "id".to_string());
            let own: Vec<String> = (shape.record.iter())
                .map(|v| fields.take(&v.name))
                .collect();
            for (v, name) in shape.record.iter().zip(own) {
                let field = v.name.clone();
                let name = match refers(&v.kind) {
                    Some(target) => {
                        let one = || (field.clone(), target.clone());
                        let (field, target) = one();
                        out.insert(name.clone(), Out::One { field, target });
                        let (field, target) = one();
                        filters.insert(name.clone(), By::Has { field, target });
                        fields.take(&format!("{name}Id"))
                    }
                    None => name,
                };
                out.insert(name.clone(), Out::Value(field.clone()));
                // The kind of a caller comes with it, and is not asked for.
                if v.of.is_none() {
                    filters.insert(name.clone(), By::Value(field.clone()));
                    if v.kind.compares() {
                        sorts.insert(name, field);
                    }
                }
            }
            let sets = shape.sets.iter().map(|(f, to)| (*f, *to));
            let reverses = (m.reverses.iter()).map(|(f, r)| (f.as_str(), r.target.as_str()));
            for (field, target) in sets.chain(reverses).filter(|(_, to)| known.contains(to)) {
                let name = fields.take(field);
                let of = || (field.to_string(), target.to_string());
                let (field, target) = of();
                out.insert(name.clone(), Out::Many { field, target });
                let (field, target) = of();
                filters.insert(name, By::Has { field, target });
            }
            let mut called = Names::default();
            let actions: IndexMap<String, String> = (actions(&shape).into_iter())
                .map(|action| (called.take(&loud(&action)), action))
                .collect();
            if !actions.is_empty() {
                out.insert(fields.take("allowed"), Out::Allowed);
            }
            let mut of = |suffix: &str| types.take(&format!("{ty}{suffix}"));
            let plural = proton_core::screens::plural(&one);
            let of = Of {
                page: of("Page"),
                filter: of("Filter"),
                sort: of("Sort"),
                sort_field: of("SortField"),
                written: of("Written"),
                input: of("Input"),
                set: of("Set"),
                add: of("Add"),
                action: of("Action"),
                actions,
                many: match plural == one {
                    true => roots.take(&format!("{one}List")),
                    false => roots.take(&plural),
                },
                tenant: m.scope != Scope::Global,
                shape,
                ty,
                one,
                out,
                filters,
                sorts,
            };
            models.insert(m.name.clone(), of);
        }
        let operations = (operations.iter())
            .filter(|o| models.contains_key(&o.model))
            .map(|o| {
                let action = upper(&o.action);
                let result = format!("{}{action}Result", models[&o.model].ty);
                Called {
                    name: format!("{}{action}", models[&o.model].one),
                    result: match o.result {
                        Answer::Fields(_) => types.take(&result),
                        Answer::One(_) => result,
                    },
                    of: o,
                }
            })
            .collect();
        Self {
            models,
            enums,
            operations,
        }
    }

    /// An enum whose values GraphQL can name.
    pub fn enum_of(&self, name: Option<&str>, model: &str, field: &str) -> Option<&OneOf<'a>> {
        self.enums.get(&enum_key(name, model, field))
    }
}

fn deletes(shape: &Shape) -> bool {
    shape.create.is_some() && shape.allows(Action::Delete)
}

/// What one may ask to do with a record of `shape`: what a rule lets someone
/// do, the app's own actions, and a change of one field.
fn actions(shape: &Shape) -> Vec<String> {
    let mut out = Vec::new();
    if shape.allows(Action::Update) {
        out.push("update".to_string());
    }
    if deletes(shape) {
        out.push("delete".to_string());
    }
    out.extend(shape.model.actions.iter().cloned());
    let values = shape.update.iter().filter(|v| v.of.is_none());
    let sets = shape.sets.iter().map(|(field, _)| *field);
    let fields = values.map(|v| v.name.as_str()).chain(sets);
    out.extend(
        fields
            .filter(|f| shape.changes(f))
            .map(|f| format!("update.{f}")),
    );
    out
}

/// `markPaid` as `MARK_PAID`.
fn loud(name: &str) -> String {
    let mut out = String::new();
    let mut small = false;
    for c in name.chars() {
        if small && c.is_ascii_uppercase() {
            out.push('_');
        }
        small = c.is_ascii_lowercase() || c.is_ascii_digit();
        out.push(c.to_ascii_uppercase());
    }
    out
}

fn enum_key(name: Option<&str>, model: &str, field: &str) -> String {
    match name {
        Some(name) => name.to_string(),
        None => format!("{model}.{field}"),
    }
}

fn is_enum_value(v: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    !v.is_empty()
        && v.chars().all(word)
        && !v.starts_with(|c: char| c.is_ascii_digit())
        && !v.starts_with("__")
        && !["true", "false", "null"].contains(&v)
}

/// `HTTPServer` as `httpServer`.
fn lower(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let run = chars.iter().take_while(|c| c.is_uppercase()).count();
    let small = match run {
        0 | 1 => run,
        n if n == chars.len() => n,
        n => n - 1,
    };
    (chars.iter().enumerate())
        .map(|(i, c)| {
            if i < small {
                c.to_ascii_lowercase()
            } else {
                *c
            }
        })
        .collect()
}

pub fn upper(name: &str) -> String {
    let mut chars = name.chars();
    (chars.next().map(|c| c.to_ascii_uppercase()).into_iter())
        .chain(chars)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_what_graphql_takes_and_never_the_same() {
        let mut names = Names::default();
        for (wanted, got) in [
            ("Item", "Item"),
            ("Item", "Item_"),
            ("Shop::Item", "Shop_Item"),
            ("2fa", "_2fa"),
            ("__schema", "_schema"),
            ("on-call", "on_call"),
        ] {
            assert_eq!(names.take(wanted), got);
        }
        for (name, small) in [("Item", "item"), ("HTTPServer", "httpServer"), ("ID", "id")] {
            assert_eq!(lower(name), small);
        }
        for (name, big) in [
            ("reserve", "RESERVE"),
            ("markPaid", "MARK_PAID"),
            ("update.dueAt", "UPDATE.DUE_AT"),
        ] {
            assert_eq!(loud(name), big);
        }
    }
}
