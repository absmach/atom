//! An app's named operations, declared in `proton.toml`:
//!
//! ```toml
//! [operations."Item.reserve"]
//! input = { quantity = "Long", "note?" = "String" }
//! result = "Reservation"
//! handler = "operations/reserve.ts#reserve"
//! ```
//!
//! The name is one of the app's own actions on a model: calling the operation
//! is doing that action on a record. This compiles the declaration; the
//! runtime finds the code behind `handler` and runs it.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Map, Value as Json};
use toml::{Table, Value};

use crate::diag::{closest, Diagnostic};
use crate::policy::OPERATION;
use crate::schema::{FieldType, Schema};

/// The file operations are declared in.
const FILE: &str = "proton.toml";

/// One operation, as its callers and its code know it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Operation {
    /// `Item.reserve`: an action of a model.
    pub name: String,
    pub model: String,
    pub action: String,
    pub input: BTreeMap<String, Input>,
    /// The model of the record it answers with.
    pub result: String,
    pub handler: Handler,
    /// Its event must reach a broker: it is refused where events are off.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub requires_events: bool,
}

/// A value an operation takes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Input {
    #[serde(flatten)]
    pub ty: InputType,
    /// It may be left out, or be null.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type")]
pub enum InputType {
    Long,
    String,
    Bool,
    /// One of the values of an enum of the schema.
    Enum {
        name: String,
        values: Vec<String>,
    },
    /// The id of a record of a model.
    Record {
        model: String,
    },
}

/// Where the code of an operation is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Handler {
    /// `native:<name>`: a function the program that runs Atom registers.
    Native(String),
    /// `operations/reserve.ts#reserve`: an export of a script of the project.
    Script { file: String, export: String },
}

impl Handler {
    fn parse(text: &str) -> Option<Self> {
        if let Some(name) = text.strip_prefix("native:") {
            return (!name.is_empty()).then(|| Self::Native(name.into()));
        }
        let (file, export) = text.split_once('#')?;
        let inside = file.starts_with("operations/")
            && !file.contains('\\')
            && file
                .split('/')
                .all(|p| !p.is_empty() && !p.starts_with('.'));
        let script = file.ends_with(".ts") || file.ends_with(".js");
        let named = !export.is_empty()
            && !export.starts_with(|c: char| c.is_ascii_digit())
            && export
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
        (inside && script && named).then(|| Self::Script {
            file: file.into(),
            export: export.into(),
        })
    }
}

impl std::fmt::Display for Handler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Native(name) => write!(f, "native:{name}"),
            Self::Script { file, export } => write!(f, "{file}#{export}"),
        }
    }
}

/// As `proton.toml` names it.
impl std::fmt::Display for InputType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Long => "Long",
            Self::String => "String",
            Self::Bool => "Bool",
            Self::Enum { name, .. } => name,
            Self::Record { model } => model,
        })
    }
}

impl InputType {
    fn resolve(schema: &Schema, name: &str) -> Option<Self> {
        Some(match name {
            "Long" => Self::Long,
            "String" => Self::String,
            "Bool" => Self::Bool,
            _ if schema.models.contains_key(name) => Self::Record { model: name.into() },
            _ => Self::Enum {
                name: name.into(),
                values: enums(schema).remove(name)?,
            },
        })
    }

    /// What the input takes, in words for who sent something else.
    pub(crate) fn takes(&self) -> String {
        match self {
            Self::Long => "a whole number of 64 bits".into(),
            Self::String => "text".into(),
            Self::Bool => "true or false".into(),
            Self::Enum { values, .. } => format!("one of {}", values.join(", ")),
            Self::Record { model } => format!("the id of a record of {model}"),
        }
    }

    pub(crate) fn holds(&self, value: &Json) -> bool {
        match self {
            Self::Long => value.as_i64().is_some(),
            Self::String => value.is_string(),
            Self::Bool => value.is_boolean(),
            Self::Enum { values, .. } => value
                .as_str()
                .is_some_and(|v| values.iter().any(|x| x == v)),
            Self::Record { .. } => value.as_str().is_some_and(is_id),
        }
    }

    /// A value it takes, to try a handler with before it serves.
    fn sample(&self) -> Json {
        match self {
            Self::Long => 1.into(),
            Self::String => "text".into(),
            Self::Bool => true.into(),
            Self::Enum { values, .. } => values.first().cloned().unwrap_or_default().into(),
            Self::Record { .. } => "00000000-0000-0000-0000-000000000000".into(),
        }
    }
}

/// Whether `text` is a UUID as Atom writes it.
fn is_id(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// The named enums of the schema's fields, with their values.
fn enums(schema: &Schema) -> BTreeMap<String, Vec<String>> {
    (schema.models.values().flat_map(|m| m.fields.values()))
        .filter_map(|f| match &f.ty {
            FieldType::Enum {
                values,
                name: Some(name),
            } => Some((name.clone(), values.clone())),
            _ => None,
        })
        .collect()
}

impl Operation {
    /// Why `input` is not what the operation takes.
    pub fn check(&self, input: &Map<String, Json>) -> Result<(), String> {
        if let Some(name) = input.keys().find(|k| !self.input.contains_key(*k)) {
            return Err(format!("`{}` takes no `{name}`", self.name));
        }
        for (name, of) in &self.input {
            match input.get(name) {
                None | Some(Json::Null) if of.optional => {}
                None | Some(Json::Null) => {
                    return Err(format!("`{name}` is needed: {}", of.ty.takes()))
                }
                Some(value) if of.ty.holds(value) => {}
                Some(_) => return Err(format!("`{name}` must be {}", of.ty.takes())),
            }
        }
        Ok(())
    }

    /// An input it takes: with all it may have, or with no more than it must.
    pub fn sample(&self, all: bool) -> Map<String, Json> {
        (self.input.iter())
            .filter(|(_, of)| all || !of.optional)
            .map(|(name, of)| (name.clone(), of.ty.sample()))
            .collect()
    }
}

/// The operations `settings`, the text of `proton.toml`, declares for
/// `schema`, by name.
pub fn parse(schema: &Schema, settings: &str) -> Result<Vec<Operation>, Vec<Diagnostic>> {
    let bad = |message: String| Diagnostic::new("P0190", message).in_file(FILE);
    let settings: Table = settings
        .parse()
        .map_err(|e| vec![bad(format!("{FILE}: {e}"))])?;
    let mut diags = Vec::new();
    let mut out = Vec::new();
    match settings.get("operations") {
        None => {}
        Some(_) if schema.runtime != crate::Runtime::Atom => diags.push(
            bad("operations run on Atom".into())
                .at("operations")
                .help("set runtime = \"atom\""),
        ),
        Some(Value::Table(all)) => {
            for (name, of) in all {
                match operation(schema, name, of) {
                    Ok(of) => out.push(of),
                    Err(d) => diags.push(d.in_file(FILE).at(format!("operations.{name:?}"))),
                }
            }
        }
        Some(_) => diags.push(bad(
            "operations is a table: [operations.\"Item.reserve\"]".into()
        )),
    }
    // A rule for an operation nobody can run would never hold.
    if diags.is_empty() {
        for (name, like, value) in schema.context_tests() {
            if name == OPERATION
                && !like
                && !value.is_empty()
                && !out.iter().any(|o| o.name == value)
            {
                diags.push(
                    Diagnostic::new(
                        "P0193",
                        format!("a rule asks for the operation `{value}`, which is not declared"),
                    )
                    .in_file(FILE)
                    .help(
                        match closest(&value, out.iter().map(|o| o.name.as_str())) {
                            Some(near) => format!("did you mean `{near}`?"),
                            None => format!("declare it: [operations.{value:?}]"),
                        },
                    ),
                );
            }
        }
    }
    match diags.is_empty() {
        true => Ok(out),
        false => Err(diags),
    }
}

fn operation(schema: &Schema, name: &str, of: &Value) -> Result<Operation, Diagnostic> {
    let bad = |message: String| Diagnostic::new("P0190", message);
    let of = of
        .as_table()
        .ok_or_else(|| bad(format!("`{name}` is a table")))?;
    const KEYS: [&str; 4] = ["input", "result", "handler", "requires_events"];
    if let Some(key) = of.keys().find(|k| !KEYS.contains(&k.as_str())) {
        return Err(
            bad(format!("an operation has no `{key}`")).help(format!("it has {}", KEYS.join(", ")))
        );
    }
    let models = || schema.models.keys().map(String::as_str);
    let Some((model, action)) = name.split_once('.') else {
        return Err(
            bad(format!("`{name}` names no action of a model")).help("as in \"Item.reserve\"")
        );
    };
    let Some(m) = schema.models.get(model) else {
        let d = Diagnostic::new("P0191", format!("there is no model `{model}`"));
        return Err(match closest(model, models()) {
            Some(near) => d.help(format!("did you mean `{near}`?")),
            None => d,
        });
    };
    if !m.actions.iter().any(|a| a == action) {
        let help = format!(
            "declare it in the Cedar schema: action \"{action}\" appliesTo {{ principal: [Human], resource: [{model}] }};"
        );
        return Err(Diagnostic::new(
            "P0191",
            format!("`{model}` has no action `{action}` of its own"),
        )
        .help(help));
    }
    let mut input = BTreeMap::new();
    let types = match of.get("input") {
        None => Table::new(),
        Some(Value::Table(types)) => types.clone(),
        Some(_) => return Err(bad("input is a table: { quantity = \"Long\" }".into())),
    };
    for (field, ty) in types {
        let ty = ty.as_str().unwrap_or_default();
        let known = InputType::resolve(schema, ty).ok_or_else(|| {
            Diagnostic::new("P0192", format!("the input `{field}` has no type `{ty}`"))
                .help("a type is Long, String, Bool, an enum that a model uses, or a model, for the id of a record")
        })?;
        let (field, optional) = match field.strip_suffix('?') {
            Some(field) => (field.to_string(), true),
            None => (field, false),
        };
        let plain = field.starts_with(|c: char| c.is_ascii_alphabetic())
            && field.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !plain
            || input
                .insert(
                    field.clone(),
                    Input {
                        ty: known,
                        optional,
                    },
                )
                .is_some()
        {
            return Err(bad(format!(
                "`{field}` is no name for an input, or is there twice"
            )));
        }
    }
    let text = |key: &str| of.get(key).and_then(Value::as_str);
    let result = text("result").ok_or_else(|| {
        bad("result names the model of the record it answers with".into())
            .help(format!("result = {model:?}"))
    })?;
    if !schema.models.contains_key(result) {
        return Err(Diagnostic::new(
            "P0191",
            format!("there is no model `{result}`"),
        ));
    }
    let handler = text("handler").and_then(Handler::parse).ok_or_else(|| {
        bad("handler says where the code is".into()).help(format!(
            "\"operations/{action}.ts#{action}\", or \"native:{name}\" for a function of your own binary"
        ))
    })?;
    let requires_events = match of.get("requires_events") {
        None => false,
        Some(Value::Boolean(b)) => *b,
        Some(_) => return Err(bad("requires_events is true or false".into())),
    };
    Ok(Operation {
        name: name.into(),
        model: model.into(),
        action: action.into(),
        input,
        result: result.into(),
        handler,
        requires_events,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{compile_for, Runtime, Source};
    use serde_json::json;

    fn schema() -> Schema {
        let source = |name: &str, text: &str| Source {
            name: name.into(),
            text: text.into(),
        };
        let model = r#"
            @tenant entity Shop { name: String, @creator admin: Role, customer: Role };
            entity Item in [Shop] { shop: Shop, stock: Long, size: Size };
            entity Size enum ["small", "large"];
            action "reserve" appliesTo { principal: [Human], resource: [Item] };
        "#;
        let policies = r#"
            permit (principal, action == Action::"reserve", resource is Item)
            when { principal in resource.shop.customer };
            permit (principal, action == Action::"update", resource is Item)
            when { context.operation == "Item.reserve" && principal in resource.shop.customer };
        "#;
        let made = compile_for(
            &[source("a.cedarschema", model), source("a.cedar", policies)],
            Runtime::Atom,
        );
        made.schema
            .unwrap_or_else(|| panic!("{:?}", made.diagnostics))
    }

    const GOOD: &str = r#"
        runtime = "atom"
        [operations."Item.reserve"]
        input = { quantity = "Long", size = "Size", of = "Item", "note?" = "String" }
        result = "Item"
        handler = "operations/reserve.ts#reserve"
    "#;

    #[test]
    fn an_operation_takes_what_it_declares() {
        let of = parse(&schema(), GOOD).expect("compiles").remove(0);
        assert_eq!((of.model.as_str(), of.action.as_str()), ("Item", "reserve"));
        assert_eq!(of.handler.to_string(), "operations/reserve.ts#reserve");
        assert_eq!(of.check(&of.sample(true)), Ok(()));
        assert_eq!(of.check(&of.sample(false)), Ok(()));
        let with = |name: &str, value: Json| {
            let mut input = of.sample(true);
            input.insert(name.into(), value);
            of.check(&input)
        };
        assert_eq!(with("quantity", json!(i64::MIN)), Ok(()));
        assert_eq!(with("note", Json::Null), Ok(()));
        for (name, value) in [
            ("quantity", json!(1.5)),
            ("quantity", json!("1")),
            ("quantity", json!(9223372036854775808u64)),
            ("quantity", Json::Null),
            ("size", json!("medium")),
            ("of", json!("chairs")),
            ("tenant", json!("x")),
        ] {
            assert!(with(name, value.clone()).is_err(), "{name} = {value}");
        }
    }

    #[test]
    fn a_declaration_that_cannot_run_says_why() {
        let code = |from: &str, to: &str| {
            let text = GOOD.replace(from, to);
            assert_ne!(text, GOOD, "{from}");
            match parse(&schema(), &text) {
                Ok(_) => "",
                Err(d) => d[0].code,
            }
        };
        assert_eq!(code("Item.reserve", "Item"), "P0190");
        assert_eq!(code("Item.reserve", "Itm.reserve"), "P0191");
        assert_eq!(code("Item.reserve", "Item.update"), "P0191");
        assert_eq!(code("\"Long\"", "\"Int\""), "P0192");
        assert_eq!(code("result = \"Item\"", "result = \"Order\""), "P0191");
        assert_eq!(code("result = \"Item\"", ""), "P0190");
        assert_eq!(code("operations/reserve.ts", "../reserve.ts"), "P0190");
        assert_eq!(code("operations/reserve.ts", "operations/../a.ts"), "P0190");
        assert_eq!(code("#reserve", ""), "P0190");
        assert_eq!(
            code("operations/reserve.ts#reserve", "native:Item.reserve"),
            ""
        );
        assert_eq!(code("result =", "output = 1\nresult ="), "P0190");
        // A rule names the operation: without it, the rule never holds.
        let none = parse(&schema(), "runtime = \"atom\"").expect_err("not declared");
        assert_eq!(none[0].code, "P0193");
    }
}
