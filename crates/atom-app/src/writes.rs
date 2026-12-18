//! Checks and writes on an app's records, as plans Proton compiles for the
//! caller: whether an action is allowed on a record (`publish` on a channel,
//! as a broker asks), and create, update, delete and set-member changes that
//! happen only where the caller's rules allow them, in one statement.

use proton_core::list::Value;
use proton_core::policy::{Action, FieldAction, Target};
use proton_core::write::Values;

use crate::{App, ListError};

mod plans;

/// A write the rules refused, or that found nothing to write.
pub const REFUSED: &str = "not allowed, or no such record";

/// JSON values of a write as Proton's values: ids and text are text,
/// numbers integers, `null` NULL.
pub fn values(json: &serde_json::Map<String, serde_json::Value>) -> Result<Values, ListError> {
    json.iter()
        .map(|(k, v)| {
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
        .collect()
}

impl App {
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
