//! The settings of an app's own code, declared in `proton.toml`:
//!
//! ```toml
//! [settings]
//! APP_MAX_PER_RESERVATION = { type = "Long", default = 5 }
//! APP_CURRENCY = "String"
//! ```
//!
//! Each is an environment variable of that name. The runtime reads them as it
//! starts, and the code of an operation gets these and no other variable.

use serde::Serialize;
use serde_json::Value as Json;
use toml::{Table, Value};

use crate::diag::Diagnostic;
use crate::operations::InputType;
use crate::Runtime;

const FILE: &str = "proton.toml";

/// What the name of each begins with. Nothing of Atom's own does, so an app
/// cannot ask for its keys.
pub const PREFIX: &str = "APP_";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Setting {
    /// `APP_CURRENCY`: also the environment variable.
    pub name: String,
    /// `Long`, `String` or `Bool`.
    #[serde(flatten)]
    pub ty: InputType,
    /// Without one, it must be set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<Json>,
}

impl Setting {
    /// The value, where the environment says `text`. An empty variable is one
    /// that is not set. Why not, without the text: it may be in a log.
    pub fn read(&self, text: Option<&str>) -> Result<Json, String> {
        let Some(text) = text.filter(|text| !text.is_empty()) else {
            return self
                .default
                .clone()
                .ok_or_else(|| format!("{} is not set: it takes {}", self.name, self.ty.takes()));
        };
        let value = match self.ty {
            InputType::Long => text.parse::<i64>().ok().map(Json::from),
            InputType::Bool => text.parse::<bool>().ok().map(Json::from),
            _ => Some(text.into()),
        };
        value.ok_or_else(|| format!("{} must be {}", self.name, self.ty.takes()))
    }
}

/// The settings `text`, a `proton.toml`, declares, by name.
pub fn parse(runtime: Runtime, text: &str) -> Result<Vec<Setting>, Vec<Diagnostic>> {
    let bad = |message: String| Diagnostic::new("P0190", message).in_file(FILE);
    let all: Table = text
        .parse()
        .map_err(|e| vec![bad(format!("{FILE}: {e}"))])?;
    let all = match all.get("settings") {
        None => return Ok(Vec::new()),
        Some(_) if runtime != Runtime::Atom => {
            let d = bad("settings are for operations, which run on Atom".into());
            return Err(vec![d.at("settings").help("set runtime = \"atom\"")]);
        }
        Some(Value::Table(all)) => all,
        Some(_) => {
            let d = bad("settings is a table: [settings]".into());
            return Err(vec![d.at("settings")]);
        }
    };
    let (mut out, mut wrong) = (Vec::new(), Vec::new());
    for (name, of) in all {
        match setting(name, of) {
            Ok(of) => out.push(of),
            Err(d) => wrong.push(d.in_file(FILE).at(format!("settings.{name}"))),
        }
    }
    match wrong.is_empty() {
        true => Ok(out),
        false => Err(wrong),
    }
}

/// Whether `name` is an environment variable that an app may ask for.
pub(crate) fn is_name(name: &str) -> bool {
    let rest = name.strip_prefix(PREFIX).unwrap_or_default();
    let plain = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_';
    !rest.is_empty() && rest.chars().all(plain)
}

fn setting(name: &str, of: &Value) -> Result<Setting, Diagnostic> {
    let bad = |message: String| Diagnostic::new("P0190", message);
    if !is_name(name) {
        return Err(bad(format!("`{name}` is no name for a setting")).help(
            "it is an environment variable that begins with APP_, as APP_MAX_PER_RESERVATION",
        ));
    }
    let (ty, default) = match of {
        Value::Table(of) => {
            if let Some(key) = of.keys().find(|k| *k != "type" && *k != "default") {
                return Err(bad(format!("a setting has no `{key}`")).help("it has type, default"));
            }
            (of.get("type").and_then(Value::as_str), of.get("default"))
        }
        of => (of.as_str(), None),
    };
    let ty = match ty {
        Some("Long") => InputType::Long,
        Some("String") => InputType::String,
        Some("Bool") => InputType::Bool,
        _ => {
            return Err(
                Diagnostic::new("P0192", format!("the setting `{name}` has no type"))
                    .help("\"Long\", \"String\" or \"Bool\", or { type = \"Long\", default = 5 }"),
            )
        }
    };
    let default = match default {
        None => None,
        Some(value) => Some(match value {
            Value::Integer(n) => Json::from(*n),
            Value::String(s) => Json::from(s.as_str()),
            Value::Boolean(b) => Json::from(*b),
            _ => Json::Null,
        })
        .filter(|value| ty.holds(value))
        .map(Some)
        .ok_or_else(|| bad(format!("the default of `{name}` must be {}", ty.takes())))?,
    };
    Ok(Setting {
        name: name.into(),
        ty,
        default,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn one(of: &str) -> Result<Setting, Diagnostic> {
        parse(Runtime::Atom, &format!("[settings]\n{of}"))
            .map(|mut all| all.remove(0))
            .map_err(|mut all| all.remove(0))
    }

    #[test]
    fn a_setting_is_what_the_environment_says_or_its_default() {
        let most = one("APP_MOST = { type = \"Long\", default = 5 }").expect("compiles");
        assert_eq!(most.read(None), Ok(json!(5)));
        assert_eq!(most.read(Some("")), Ok(json!(5)));
        assert_eq!(most.read(Some("9223372036854775807")), Ok(json!(i64::MAX)));
        let open = one("APP_OPEN = \"Bool\"").expect("compiles");
        assert_eq!(open.read(Some("false")), Ok(json!(false)));
        let name = one("APP_NAME = \"String\"").expect("compiles");
        assert_eq!(name.read(Some("5")), Ok(json!("5")));
        // The value is not told: it may be another's, put in the wrong place.
        for (of, text) in [(&most, "hunter2"), (&most, "1.5"), (&open, "yes")] {
            let e = of.read(Some(text)).expect_err("refused");
            assert!(e.contains(&of.name) && !e.contains(text), "{e}");
        }
        for text in [None, Some("")] {
            let e = name.read(text).expect_err("refused");
            assert!(e.contains("APP_NAME is not set"), "{e}");
        }
    }

    #[test]
    fn a_declaration_says_what_is_wrong_with_it() {
        let code = |of: &str| one(of).map_or_else(|d| d.code, |_| "");
        assert_eq!(code("APP_X = { type = \"String\", default = \"\" }"), "");
        for name in [
            "ATOM_KEY_ENCRYPTION_KEY",
            "DATABASE_URL",
            "APP_",
            "app_x",
            "APP_x",
        ] {
            assert_eq!(code(&format!("{name} = \"String\"")), "P0190", "{name}");
        }
        assert_eq!(code("APP_X = \"Int\""), "P0192");
        assert_eq!(code("APP_X = 5"), "P0192");
        assert_eq!(code("APP_X = { default = 5 }"), "P0192");
        assert_eq!(
            code("APP_X = { type = \"Long\", default = \"5\" }"),
            "P0190"
        );
        assert_eq!(code("APP_X = { type = \"Long\", default = 1.5 }"), "P0190");
        assert_eq!(code("APP_X = { type = \"Long\", secret = true }"), "P0190");
        assert_eq!(
            parse(Runtime::Proton, "[settings]").expect_err("refused")[0].code,
            "P0190"
        );
        assert_eq!(parse(Runtime::Proton, ""), Ok(Vec::new()));
        // All that is wrong, at once.
        let all = parse(Runtime::Atom, "[settings]\nX = \"Long\"\nY = \"Long\"");
        assert_eq!(all.expect_err("refused").len(), 2);
    }
}
