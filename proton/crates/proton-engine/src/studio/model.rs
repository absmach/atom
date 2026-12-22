//! Changing the data model: add, change or drop a model's fields and
//! indexes, add or remove a model. Each rewrites the one declaration in its
//! `.cedarschema` file; the project is then read again like after any other
//! change.

use crate::studio::project::Open;
use crate::studio::schema_edit as edit;
use proton_core::schema::{FieldType, Scalar, Schema};

/// Scalar choices: the label, its `@type` and the Cedar type it refines.
const SCALARS: [(&str, Option<&str>, &str); 10] = [
    ("String", None, "String"),
    ("Long", None, "Long"),
    ("Bool", None, "Bool"),
    ("bigint", Some("bigint"), "Long"),
    ("timestamp", Some("timestamp"), "Long"),
    ("date", Some("date"), "Long"),
    ("duration", Some("duration"), "Long"),
    ("money", Some("money"), "Long"),
    ("uuid", Some("uuid"), "String"),
    ("json", Some("json"), "String"),
];

/// The type picker's label for a field, as it was declared.
pub fn type_label(ty: &FieldType) -> String {
    match ty {
        FieldType::Scalar { scalar } => match scalar {
            Scalar::Text => "String",
            Scalar::Int => "Long",
            Scalar::BigInt => "bigint",
            Scalar::Bool => "Bool",
            Scalar::Money => "money",
            Scalar::Uuid => "uuid",
            Scalar::Timestamp => "timestamp",
            Scalar::Date => "date",
            Scalar::Duration => "duration",
            Scalar::Json => "json",
        }
        .to_string(),
        FieldType::Enum { name: Some(n), .. } => n.clone(),
        FieldType::Ref { target } => target.clone(),
        FieldType::Many { target, .. } => format!("Set<{target}>"),
        _ => "String".to_string(),
    }
}

/// The types a field may have: the scalars, the enums and models there are,
/// and lists of these models.
pub fn types(schema: Option<&Schema>) -> Vec<String> {
    let mut types: Vec<String> = SCALARS.iter().map(|s| s.0.into()).collect();
    let Some(s) = schema else { return types };
    let fields = s.models.values().flat_map(|m| m.fields.values());
    let mut enums: Vec<String> = fields
        .filter_map(|f| match &f.ty {
            FieldType::Enum { name: Some(n), .. } => Some(n.clone()),
            _ => None,
        })
        .collect();
    enums.sort();
    enums.dedup();
    let own = s.models.values().filter(|m| !m.join && !m.membership);
    let models: Vec<&String> = own.map(|m| &m.name).collect();
    types.extend(enums);
    types.extend(models.iter().map(|m| m.to_string()));
    types.extend(models.iter().map(|m| format!("Set<{m}>")));
    types
}

fn write(ws: &Open, file: &str, text: Result<String, String>) -> Result<(), String> {
    ws.save(file, &text?).map_err(|e| e.to_string())
}

/// The file that declares `model`, and its text.
fn source(ws: &Open, model: &str) -> Result<(String, String), String> {
    ws.declaring(model)
        .ok_or_else(|| format!("{model} is not declared in the sources"))
}

/// Give `model` a field of a type of [`types`], in place of the field `old`
/// when there is one.
pub fn save_field(
    ws: &Open,
    model: &str,
    old: Option<&str>,
    name: &str,
    ty: &str,
    optional: bool,
) -> Result<(), String> {
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return Err("a field name is letters, digits and _".into());
    }
    let (type_of, base) = (SCALARS.iter().find(|s| s.0 == ty)).map_or((None, ty), |s| (s.1, s.2));
    if let Some(old) = old {
        let (file, text) = source(ws, model)?;
        let text = edit::update_attr(&text, model, old, name, optional, base, type_of);
        return write(ws, &file, text);
    }
    let annotation = type_of
        .map(|t| format!("@type(\"{t}\") "))
        .unwrap_or_default();
    let mark = if optional { "?" } else { "" };
    let decl = format!("{annotation}{name}{mark}: {base}");
    if let Some((file, text)) = ws.declaring(model) {
        return write(ws, &file, edit::add_attr(&text, model, &decl));
    }
    // A built-in model the project does not declare yet.
    add(ws, &format!("entity {model} {{\n  {decl},\n}};"))
}

/// Add a declaration to the first schema file.
fn add(ws: &Open, decl: &str) -> Result<(), String> {
    let first = ws.schema_files().next();
    let (file, text) = first.ok_or("there is no .cedarschema file")?;
    write(ws, &file, Ok(edit::add_entity(&text, decl)))
}

/// Add an empty model, in the tenant when the app has them.
pub fn add_model(ws: &Open, name: &str) -> Result<(), String> {
    if !name.starts_with(|c: char| c.is_ascii_uppercase())
        || !name.chars().all(|c| c.is_alphanumeric())
    {
        return Err("a model name is a capitalised word, like Invoice".into());
    }
    let tenant = ws.schema().and_then(|s| s.tenant.as_ref());
    let within = tenant.map(|t| format!(" in [{t}]")).unwrap_or_default();
    add(ws, &format!("entity {name}{within} {{\n}};"))
}

pub fn remove_model(ws: &Open, model: &str) -> Result<(), String> {
    let (file, text) = source(ws, model)?;
    write(ws, &file, edit::remove_entity(&text, model))
}

/// Change one field in its source with `edit`.
pub fn change_field(
    ws: &Open,
    model: &str,
    field: &str,
    edit: impl FnOnce(&str, &str, &str) -> Result<String, String>,
) -> Result<(), String> {
    let (file, text) = source(ws, model)?;
    write(ws, &file, edit(&text, model, field))
}

/// Declare an index of `model`, or no longer.
pub fn set_index(ws: &Open, model: &str, fields: &[String], on: bool) -> Result<(), String> {
    let (file, text) = source(ws, model)?;
    let edited = match on {
        true => edit::add_index(&text, model, fields),
        false => edit::remove_index(&text, model, fields),
    };
    write(ws, &file, edited)
}

/// `Order (shop, status)` as a model and its fields, when they are there and
/// have no such index yet.
pub fn typed_index(text: &str, s: &Schema) -> Result<(String, Vec<String>), String> {
    let (model, fields) = text
        .split_once('(')
        .ok_or("write an index as Model (field, field)")?;
    let name = model.trim();
    let m = s
        .models
        .get(name)
        .ok_or_else(|| format!("there is no model {name}"))?;
    let fields: Vec<String> = fields
        .trim()
        .trim_end_matches(')')
        .split(',')
        .map(|f| f.trim().to_string())
        .collect();
    for f in &fields {
        match m.fields.get(f).map(|f| &f.ty) {
            None => return Err(format!("{name} has no field {f}")),
            Some(FieldType::Many { .. }) => {
                return Err(format!("{name}.{f} is a list, kept in a table of its own"))
            }
            Some(_) => {}
        }
    }
    if m.indexes.contains(&fields) {
        return Err(format!("{name} has that index already"));
    }
    Ok((name.to_string(), fields))
}

#[cfg(test)]
mod tests {
    use super::typed_index;

    #[test]
    fn an_index_is_typed_as_the_list_shows_it() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects");
        let s = proton_core::project::load(&dir).unwrap().schema.unwrap();
        let (model, fields) = typed_index(" Task ( project,title )", &s).unwrap();
        assert_eq!(
            (model.as_str(), &fields[..]),
            ("Task", &["project".to_string(), "title".into()][..])
        );
        for wrong in ["Task", "Tusk (title)", "Task (tytle)", "Task ()"] {
            assert!(typed_index(wrong, &s).is_err(), "{wrong}");
        }
    }
}
