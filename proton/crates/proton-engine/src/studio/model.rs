//! Changing the data model: add, change or drop a model's fields and
//! indexes, add or remove a model. Each rewrites the one declaration in its
//! `.cedarschema` file; the project is then read again like after any other
//! change.

use crate::studio::project::Open;
use crate::studio::schema_edit as edit;
use anyhow::{anyhow, bail};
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

/// Write the change to `file`, while it says `was`, which the change was
/// worked out from.
fn write(ws: &Open, file: &str, was: &str, text: Result<String, String>) -> anyhow::Result<()> {
    ws.save_over(file, was, &text.map_err(anyhow::Error::msg)?)
}

/// The file that declares `model`, and its text.
fn source(ws: &Open, model: &str) -> anyhow::Result<(String, String)> {
    ws.declaring(model)
        .ok_or_else(|| anyhow!("{model} is not declared in the sources"))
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
) -> anyhow::Result<()> {
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        bail!("a field name is letters, digits and _");
    }
    let (type_of, base) = (SCALARS.iter().find(|s| s.0 == ty)).map_or((None, ty), |s| (s.1, s.2));
    if let Some(old) = old {
        let (file, text) = source(ws, model)?;
        let edited = edit::update_attr(&text, model, old, name, optional, base, type_of);
        return write(ws, &file, &text, edited);
    }
    let annotation = type_of
        .map(|t| format!("@type(\"{t}\") "))
        .unwrap_or_default();
    let mark = if optional { "?" } else { "" };
    let decl = format!("{annotation}{name}{mark}: {base}");
    if let Some((file, text)) = ws.declaring(model) {
        return write(ws, &file, &text, edit::add_attr(&text, model, &decl));
    }
    // A built-in model the project does not declare yet.
    add(ws, &format!("entity {model} {{\n  {decl},\n}};"))
}

/// Add a declaration to the first schema file.
fn add(ws: &Open, decl: &str) -> anyhow::Result<()> {
    let first = ws.schema_files().next();
    let (file, text) = first.ok_or_else(|| anyhow!("there is no .cedarschema file"))?;
    write(ws, &file, &text, Ok(edit::add_entity(&text, decl)))
}

/// Add an empty model, in the tenant when the app has them.
pub fn add_model(ws: &Open, name: &str) -> anyhow::Result<()> {
    if !name.starts_with(|c: char| c.is_ascii_uppercase())
        || !name.chars().all(|c| c.is_alphanumeric())
    {
        bail!("a model name is a capitalised word, like Invoice");
    }
    let tenant = ws.schema().and_then(|s| s.tenant.as_ref());
    let within = tenant.map(|t| format!(" in [{t}]")).unwrap_or_default();
    add(ws, &format!("entity {name}{within} {{\n}};"))
}

pub fn remove_model(ws: &Open, model: &str) -> anyhow::Result<()> {
    let (file, text) = source(ws, model)?;
    write(ws, &file, &text, edit::remove_entity(&text, model))
}

/// Change one field in its source with `edit`.
pub fn change_field(
    ws: &Open,
    model: &str,
    field: &str,
    edit: impl FnOnce(&str, &str, &str) -> Result<String, String>,
) -> anyhow::Result<()> {
    let (file, text) = source(ws, model)?;
    write(ws, &file, &text, edit(&text, model, field))
}

/// Declare an index of `model`, or no longer.
pub fn set_index(ws: &Open, model: &str, fields: &[String], on: bool) -> anyhow::Result<()> {
    let (file, text) = source(ws, model)?;
    let edited = match on {
        true => edit::add_index(&text, model, fields),
        false => edit::remove_index(&text, model, fields),
    };
    write(ws, &file, &text, edited)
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
    use super::*;

    #[test]
    fn a_change_is_not_written_over_one_made_meanwhile() {
        let from = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects");
        let dir = std::env::temp_dir().join(format!("proton-model-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("schema")).unwrap();
        for f in [
            "access.props.cedar",
            "access.tests.toml",
            "schema/access.cedar",
            "schema/app.cedarschema",
        ] {
            std::fs::copy(from.join(f), dir.join(f)).unwrap();
        }
        let ws = Open::new(dir.clone());
        // Out of Studio, after it read the project.
        let file = ws.dir.join("schema/app.cedarschema");
        let outside = std::fs::read_to_string(&file).unwrap().replacen(
            "entity Task",
            "entity Price {\n};\nentity Task",
            1,
        );
        std::fs::write(&file, &outside).unwrap();
        let stale = save_field(&ws, "Task", None, "note", "String", true).unwrap_err();
        assert!(
            stale.downcast_ref::<crate::kept::Stale>().is_some(),
            "{stale}"
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), outside);
        // Read again, it is written.
        let ws = Open::new(dir.clone());
        save_field(&ws, "Task", None, "note", "String", true).unwrap();
        let now = std::fs::read_to_string(&file).unwrap();
        assert!(
            now.contains("entity Price") && now.contains("note?: String"),
            "{now}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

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
