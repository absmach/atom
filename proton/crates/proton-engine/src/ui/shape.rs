//! `ui/src/plan.json`: the planned screens, and of the models they show what
//! a page has to know to show any of them.

use super::contract;
use proton_core::operations::{Input, InputType, Operation};
use proton_core::schema::{Field, FieldType, Model, Scalar, Schema, Stamp};
use proton_core::screens::{forms, Rules, Screen, Screens};
use serde_json::{json, Map, Value};

/// The names of fields that say what a record is called, the best first.
const LABELS: [&str; 6] = ["name", "title", "subject", "email", "serial", "sku"];

pub fn text(plan: &Screens, schema: &Schema, rules: &Rules, operations: &[Operation]) -> String {
    let models: Map<String, Value> = contract::models(schema, rules)
        .into_iter()
        .map(|m| (m.name.clone(), model(m, rules, operations)))
        .collect();
    let all = json!({
        "tenant": schema.tenant,
        "everyone": rules.has_member(),
        "screens": plan.screens.iter().map(screen).collect::<Vec<_>>(),
        "models": models,
    });
    format!("{all:#}\n")
}

/// A screen with all its parts, those too that `screens.toml` leaves out.
fn screen(s: &Screen) -> Value {
    json!({
        "id": s.id, "title": s.title, "kind": s.kind, "model": s.model, "roles": s.roles,
        "fields": s.fields, "only": s.only, "actions": s.actions, "preset": s.preset,
        "parts": s.parts,
    })
}

fn model(m: &Model, rules: &Rules, operations: &[Operation]) -> Value {
    let fields: Map<String, Value> = (m.fields.values())
        .filter_map(|f| Some((f.name.clone(), field(f)?)))
        .collect();
    let sets: Map<String, Value> = (m.fields.values())
        .filter_map(|f| match &f.ty {
            FieldType::Many {
                target, through, ..
            } => Some((
                f.name.clone(),
                json!({ "model": target, "through": through }),
            )),
            _ => None,
        })
        .collect();
    let own: Map<String, Value> = (operations.iter())
        .filter(|o| o.model == m.name)
        .map(|o| {
            let input: Map<String, Value> = (o.input.iter())
                .map(|(name, i)| (name.clone(), input(i)))
                .collect();
            (
                o.action.clone(),
                json!({ "result": o.result, "input": input }),
            )
        })
        .collect();
    let kept = if rules.in_place(m) {
        forms(rules, &m.name).screens
    } else {
        Vec::new()
    };
    let shares: Vec<String> = rules
        .shares(&m.name)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    let counts = |f: &&Field| f.stamp == Some(Stamp::Revision);
    json!({
        "name": m.name.chars().fold(String::new(), |mut out, c| {
            if c.is_uppercase() && !out.is_empty() {
                out.push(' ');
            }
            out.extend(c.to_lowercase());
            out
        }),
        "label": label(m),
        "revision": m.fields.values().find(counts).map(|f| &f.name),
        "fields": fields,
        "sets": sets,
        "shares": shares,
        "forms": kept.iter().map(screen).collect::<Vec<_>>(),
        "operations": own,
    })
}

/// The field that says what a record is called.
fn label(m: &Model) -> Option<&str> {
    let text = |f: &&Field| {
        matches!(
            &f.ty,
            FieldType::Scalar {
                scalar: Scalar::Text
            }
        )
    };
    let named = LABELS.iter().filter_map(|l| m.fields.get(*l)).find(text);
    let field = named.or_else(|| m.fields.values().filter(|f| !f.optional).find(text))?;
    Some(&field.name)
}

fn field(f: &Field) -> Option<Value> {
    let mut v = match &f.ty {
        FieldType::Scalar { scalar } => json!({ "type": match scalar {
            Scalar::Text | Scalar::Uuid => "text",
            Scalar::Int | Scalar::BigInt => "number",
            Scalar::Bool => "yes_no",
            Scalar::Money => "money",
            Scalar::Timestamp => "time",
            Scalar::Date => "date",
            Scalar::Duration => "duration",
            Scalar::Json => "json",
        }}),
        FieldType::Enum { values, .. } => json!({ "type": "one_of", "values": values }),
        FieldType::Ref { target } => json!({ "type": "record", "model": target }),
        FieldType::PrincipalRef => json!({ "type": "person" }),
        FieldType::Many { .. } | FieldType::Roles => return None,
    };
    v["required"] = json!(!f.optional && f.default.is_none());
    Some(v)
}

fn input(i: &Input) -> Value {
    let mut v = match &i.ty {
        InputType::Long => json!({ "type": "number" }),
        InputType::String => json!({ "type": "text" }),
        InputType::Bool => json!({ "type": "yes_no" }),
        InputType::Enum { values, .. } => json!({ "type": "one_of", "values": values }),
        InputType::Record { model } => json!({ "type": "record", "model": model }),
    };
    v["required"] = json!(!i.optional);
    v
}
