//! Checks and writes on an app's records, as plans Proton compiles for the
//! caller: whether an action is allowed on a record (`publish` on a channel,
//! as a broker asks), and create, update, delete and set-member changes that
//! happen only where the caller's rules allow them, in one statement.

use std::collections::BTreeSet;

use proton_core::list::Value;
use proton_core::policy::{Action, FieldAction, Target};
use proton_core::schema::{Field, FieldType};
use proton_core::write::Values;

use crate::{App, ListError};

mod group;
pub(crate) mod keys;
mod plans;
pub(crate) use group::Made;
pub use group::{Group, Named, Unmade, Write, Written, MAX_WRITES};
pub(crate) use plans::retried;
pub use plans::{client_context, Question};

/// A write the rules refused, or that found nothing to write.
pub const REFUSED: &str = "not allowed, or no such record";

/// JSON values of a write as Proton's values: ids and text are text,
/// numbers integers, `null` NULL. With them the fields whose value is an
/// amount to add, sent as `{"add": -1}`.
fn values(
    json: &serde_json::Map<String, serde_json::Value>,
) -> Result<(Values, BTreeSet<String>), ListError> {
    let mut added = BTreeSet::new();
    let values: Result<Values, _> = json
        .iter()
        .map(|(k, v)| {
            let amount = (v.as_object()).and_then(|o| o.get("add").filter(|_| o.len() == 1));
            if amount.is_some() {
                added.insert(k.clone());
            }
            let v = amount.unwrap_or(v);
            let v = match v {
                serde_json::Value::Null => None,
                serde_json::Value::Bool(b) => Some(Value::Bool(*b)),
                serde_json::Value::String(s) => Some(Value::Text(s.clone())),
                serde_json::Value::Number(n) => {
                    Some(Value::Int(n.as_i64().ok_or_else(|| {
                        ListError::Plan(format!("`{k}` is not an integer"))
                    })?))
                }
                _ => return Err(ListError::Plan(format!("`{k}` is not a value of a field"))),
            };
            Ok((k.clone(), v))
        })
        .collect();
    Ok((values?, added))
}

/// What `f` takes, in words for who wrote it.
fn takes(f: &Field) -> String {
    let mut rules = Vec::new();
    if let Some((lo, hi)) = f.length {
        rules.push(format!("have {lo} to {hi} characters"));
    }
    if let Some(p) = &f.pattern {
        rules.push(format!("match `{p}`"));
    }
    if f.reject.is_some() {
        rules.push("not look like an id".into());
    }
    if let FieldType::Enum { values, .. } = &f.ty {
        rules.push(format!("be one of {}", values.join(", ")));
    }
    match rules.is_empty() {
        true => format!("`{}` has a value the app does not take", f.name),
        false => format!("`{}` must {}", f.name, rules.join(" and ")),
    }
}

impl App {
    /// A write of `values` to `model` that failed as `e`: where a rule of its
    /// table refused it, what the rule or the field takes.
    pub(crate) fn refused_value(&self, model: &str, values: &Values, e: ListError) -> ListError {
        let ListError::Database(sqlx::Error::Database(db)) = &e else {
            return e;
        };
        let Some(m) = self.schema().models.get(model) else {
            return e;
        };
        // PostgreSQL's exclusion constraint, or SQLite's trigger that says so.
        let overlap = proton_core::overlap::name(m);
        if m.no_overlap.is_some() && (db.constraint() == Some(&overlap) || db.message() == overlap)
        {
            return ListError::Taken;
        }
        if db.kind() != sqlx::error::ErrorKind::CheckViolation {
            return e;
        }
        // PostgreSQL names the constraint (`note_title_check1`), SQLite
        // quotes the condition (`length("title") BETWEEN 1 AND 200`).
        let own = proton_core::row_check::name(m);
        if db.constraint() == Some(&own) || db.message().ends_with(&format!(": {own}")) {
            let all: Vec<String> = m.checks.iter().map(|c| format!("`{c}`")).collect();
            return ListError::Plan(format!("{model} must have {}", all.join(" and ")));
        }
        let name = db.constraint().unwrap_or_default();
        let name = name.trim_end_matches(|c: char| c.is_ascii_digit());
        let field = values.keys().filter_map(|v| m.fields.get(v)).find(|f| {
            name == format!("{}_{}_check", m.table, f.column)
                || db.message().contains(&format!("\"{}\"", f.column))
        });
        match field {
            Some(f) => ListError::Plan(takes(f)),
            None => e,
        }
    }

    /// The target an action names on `model`: `read`, `update.name`, or one
    /// of the app's own (`publish`).
    pub fn target(&self, model: &str, action: &str) -> Result<Target, ListError> {
        let m = self
            .schema()
            .models
            .get(model)
            .ok_or_else(|| ListError::Plan(format!("unknown model `{model}`")))?;
        if m.actions.iter().any(|a| a == action) {
            return Ok(Target::Custom(action.into()));
        }
        let target = match action.split_once('.') {
            None => Action::parse(action).map(Target::Action),
            Some(("read", f)) => Some(Target::Field(f.into(), FieldAction::Read)),
            Some(("update", f)) => Some(Target::Field(f.into(), FieldAction::Update)),
            _ => None,
        }
        .ok_or_else(|| ListError::Plan(format!("`{model}` has no action `{action}`")))?;
        // A field it does not have has no rule of its own: only the
        // record's would decide, and a typo would look allowed.
        proton_core::contract::known(self.schema(), model, &target).map_err(ListError::Plan)?;
        Ok(target)
    }
}
