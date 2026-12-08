use serde_json::Value;

use crate::error::AppError;

pub fn validate_schema_definition(schema: &Value) -> Result<(), AppError> {
    let Some(object) = schema.as_object() else {
        return Err(AppError::bad_request(
            "invalid profile JSON schema: schema must be a JSON object",
        ));
    };
    if object.is_empty() {
        return Ok(());
    }
    jsonschema::JSONSchema::compile(schema)
        .map(|_| ())
        .map_err(|e| AppError::bad_request(format!("invalid profile JSON schema: {e}")))
}

pub fn validate_json_schema(schema: &Value, value: &Value) -> Result<(), AppError> {
    if schema.as_object().is_some_and(|object| object.is_empty()) {
        return Ok(());
    }

    let compiled = jsonschema::JSONSchema::compile(schema)
        .map_err(|e| AppError::bad_request(format!("invalid profile JSON schema: {e}")))?;

    let result = compiled.validate(value);
    match result {
        Ok(()) => Ok(()),
        Err(errors) => {
            let messages = errors.map(|e| e.to_string()).collect::<Vec<_>>();
            Err(AppError::bad_request(format!(
                "attributes failed profile schema validation: {}",
                messages.join("; ")
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validate_schema_definition_accepts_empty_and_valid_schemas_and_rejects_invalid() {
        assert!(validate_schema_definition(&json!({})).is_ok());
        assert!(validate_schema_definition(&json!({
            "type": "object",
            "required": ["name"],
            "properties": { "name": { "type": "string" } }
        }))
        .is_ok());

        let non_obj = validate_schema_definition(&json!("not-an-object")).unwrap_err();
        assert!(matches!(non_obj, AppError::BadRequest(msg) if msg.contains("JSON object")));

        let bad_type = validate_schema_definition(&json!({ "type": 123 })).unwrap_err();
        assert!(
            matches!(bad_type, AppError::BadRequest(msg) if msg.contains("invalid profile JSON schema"))
        );
    }
}
