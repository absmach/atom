//! Attributes callers and tenants no longer keep.
//!
//! Both are the app's models now, so data of their own goes in fields the app
//! declares. The APIs still take `attributes`; what would be lost is refused
//! rather than silently dropped.

use serde_json::Value;

use crate::error::AppError;

/// The one attribute of a person Atom acts on: their login email.
pub const EMAIL: &str = "email";

/// Refuse `attributes` that hold anything but `kept`. None, `null` and `{}`
/// are no attributes.
pub fn refuse_unkept(
    attributes: Option<&Value>,
    kept: &[&str],
    model: &str,
) -> Result<(), AppError> {
    let lost = match attributes {
        None | Some(Value::Null) => return Ok(()),
        Some(Value::Object(map)) => map
            .keys()
            .filter(|key| !kept.contains(&key.as_str()))
            .map(|key| format!("`{key}`"))
            .collect::<Vec<_>>(),
        Some(_) => return Err(AppError::bad_request("attributes must be a JSON object")),
    };
    if lost.is_empty() {
        return Ok(());
    }
    Err(AppError::bad_request(format!(
        "attributes {} are not kept: declare them as fields of {model} in the app and set them through /app/update",
        lost.join(", ")
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_kept_attributes_pass() {
        let check = |v: Value, kept: &[&str]| refuse_unkept(Some(&v), kept, "Human");
        assert!(refuse_unkept(None, &[], "Human").is_ok());
        assert!(check(Value::Null, &[]).is_ok());
        assert!(check(json!({}), &[]).is_ok());
        assert!(check(json!({"email": "a@example.test"}), &[EMAIL]).is_ok());
        assert!(check(json!({"email": "a@example.test"}), &[]).is_err());
        assert!(check(json!("text"), &[]).is_err());
        let err = check(json!({"email": null, "site": "x"}), &[EMAIL]).expect_err("site is lost");
        assert!(
            matches!(err, AppError::BadRequest(m) if m.contains("`site`") && !m.contains("`email`"))
        );
    }
}
