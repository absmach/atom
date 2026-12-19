//! The app's API as OpenAPI, with the app's own models in place of Atom's
//! generic JSON, so that any language's generator makes a typed client. The
//! operations are the ones a UI needs; Atom's whole API is in its own file.

use proton_core::schema::{Field, FieldType, Model, Scalar, Schema, Scope};
use proton_core::screens::Rules;
use serde_json::{json, Map, Value};

/// The models a UI meets: those with screens, and what they refer to.
fn models<'a>(schema: &'a Schema, rules: &Rules) -> Vec<&'a Model> {
    let own: Vec<&Model> = schema
        .models
        .values()
        .filter(|m| rules.has_screens(m))
        .collect();
    let named = |m: &Model| {
        own.iter().flat_map(|o| o.fields.values()).any(
            |f| matches!(&f.ty, FieldType::Ref { target } | FieldType::Many { target, .. } if *target == m.name),
        )
    };
    schema
        .models
        .values()
        .filter(|m| !m.join && !m.membership && (rules.has_screens(m) || named(m)))
        .collect()
}

pub fn text(schema: &Schema, rules: &Rules) -> String {
    let mut s = serde_json::to_string_pretty(&document(schema, rules)).unwrap_or_default();
    s.push('\n');
    s
}

fn tenant_field(m: &Model) -> Option<&str> {
    match &m.scope {
        Scope::Tenant { field } => Some(field),
        _ => None,
    }
}

/// A field's value. One read may always be null: the reader may not see it.
fn value(f: &Field, read: bool) -> Value {
    let mut v = match &f.ty {
        FieldType::Scalar { scalar } => match scalar {
            Scalar::Text => json!({ "type": "string" }),
            Scalar::Bool => json!({ "type": "boolean" }),
            Scalar::Money => {
                json!({ "type": "integer", "description": "Money, in the smallest unit: 4990 is 49.90" })
            }
            Scalar::Timestamp => {
                json!({ "type": "integer", "description": "Seconds since 1970, UTC" })
            }
            Scalar::Uuid => json!({ "type": "string", "format": "uuid" }),
            Scalar::Json => json!({}),
            _ => json!({ "type": "integer" }),
        },
        FieldType::Enum { values, .. } => json!({ "type": "string", "enum": values }),
        FieldType::Ref { target } => {
            json!({ "type": "string", "format": "uuid", "description": format!("The id of a {target}") })
        }
        FieldType::PrincipalRef if read => json!({ "type": "string", "format": "uuid" }),
        FieldType::PrincipalRef => {
            json!({ "type": "string", "description": "A caller, as \"kind:id\"" })
        }
        FieldType::Roles => json!({ "type": "array", "items": { "type": "string" } }),
        FieldType::Many { .. } => json!({}),
    };
    if !read {
        if let Some((min, max)) = f.length {
            v["minLength"] = json!(min);
            v["maxLength"] = json!(max);
        }
        if let Some(p) = &f.pattern {
            v["pattern"] = json!(p);
        }
    }
    if read || f.optional {
        if let Some(t) = v.get("type").cloned() {
            v["type"] = json!([t, "null"]);
        }
        if let Some(Value::Array(values)) = v.get_mut("enum") {
            values.push(Value::Null);
        }
    }
    v
}

fn object(fields: Map<String, Value>, required: Vec<String>) -> Value {
    let mut o = json!({ "type": "object", "additionalProperties": false, "properties": fields });
    if !required.is_empty() {
        o["required"] = json!(required);
    }
    o
}

fn add_model(m: &Model, out: &mut Map<String, Value>, rules: &Rules) {
    let fields = || {
        m.fields
            .values()
            .filter(|f| f.name != "id" && !matches!(f.ty, FieldType::Many { .. }))
    };
    let mut read = Map::new();
    read.insert("id".into(), json!({ "type": "string", "format": "uuid" }));
    for f in fields().filter(|f| !f.implicit || f.name == "name") {
        read.insert(f.name.clone(), value(f, true));
    }
    let mut seen = object(read, vec!["id".into()]);
    // Joined records come along as `customer.name`.
    seen["additionalProperties"] = json!(true);
    out.insert(m.name.clone(), seen);
    let writes = |action: &str| rules.people().iter().any(|r| rules.can(&m.name, action, r));
    let written: Vec<&Field> = fields()
        .filter(|f| !f.implicit && Some(f.name.as_str()) != tenant_field(m))
        .collect();
    let all = || {
        written
            .iter()
            .map(|f| (f.name.clone(), value(f, false)))
            .collect::<Map<_, _>>()
    };
    if writes("create") {
        let needed = written
            .iter()
            .filter(|f| !f.optional && f.default.is_none());
        let needed = needed.map(|f| f.name.clone()).collect();
        out.insert(format!("{}Create", m.name), object(all(), needed));
    }
    if writes("update") {
        out.insert(format!("{}Update", m.name), object(all(), Vec::new()));
    }
}

fn document(schema: &Schema, rules: &Rules) -> Value {
    let models = models(schema, rules);
    let mut schemas = Map::new();
    for m in &models {
        add_model(m, &mut schemas, rules);
    }
    let names: Vec<&str> = models.iter().map(|m| m.name.as_str()).collect();
    let uuid = json!({ "type": "string", "format": "uuid" });
    let tenant = json!({ "type": "string", "format": "uuid", "description": "The tenant the person works in" });
    // One shape per model: `model` says which.
    let per_model = |suffix: &str, with_id: bool| {
        let of = names
            .iter()
            .filter(|n| schemas.contains_key(&format!("{n}{suffix}")));
        let shapes: Vec<Value> = of
            .map(|n| {
                let mut p = Map::new();
                p.insert("model".into(), json!({ "const": n }));
                p.insert("tenant_id".into(), tenant.clone());
                let mut needed = vec!["model".to_string(), "values".into()];
                if with_id {
                    p.insert("id".into(), uuid.clone());
                    needed.push("id".into());
                }
                let values = format!("#/components/schemas/{n}{suffix}");
                p.insert("values".into(), json!({ "$ref": values }));
                object(p, needed)
            })
            .collect();
        json!({ "oneOf": shapes })
    };
    let record = |extra: Value| {
        let mut p = Map::new();
        p.insert("model".into(), json!({ "type": "string", "enum": names }));
        p.insert("tenant_id".into(), tenant.clone());
        p.insert("id".into(), uuid.clone());
        let mut needed = vec!["model".to_string(), "id".into()];
        if let Value::Object(extra) = extra {
            needed.extend(extra.keys().cloned());
            p.extend(extra);
        }
        object(p, needed)
    };
    let list = json!({
        "type": "object", "additionalProperties": false, "required": ["model"],
        "properties": {
            "model": { "type": "string", "enum": names },
            "tenant_id": tenant,
            "total": { "type": "boolean", "description": "Also count every record the person may read" },
            "filters": { "type": "array", "items": {
                "type": "object", "required": ["field", "op"], "additionalProperties": false,
                "properties": {
                    "field": { "type": "string" },
                    "op": { "type": "string", "enum": ["eq", "ne", "lt", "le", "gt", "ge", "in", "is_null", "not_null"] },
                    "value": { "type": ["string", "integer", "boolean"] },
                    "values": { "type": "array", "items": {}, "description": "For `in`" } } } },
            "sort": { "type": "object", "required": ["field"], "additionalProperties": false,
                "properties": { "field": { "type": "string" }, "desc": { "type": "boolean" } } },
            "joins": { "type": "array", "items": { "type": "string" },
                "description": "Reference fields whose records come along, as `customer.name`" },
            "limit": { "type": "integer", "minimum": 1 },
            "after": { "type": "object", "required": ["id"], "additionalProperties": false,
                "description": "The last record of the page before: its id, and its value of the sort field",
                "properties": { "id": uuid, "sort": {} } } }
    });
    let any: Vec<Value> = names
        .iter()
        .map(|n| json!({ "$ref": format!("#/components/schemas/{n}") }))
        .collect();
    let page = json!({ "type": "object", "required": ["items"], "properties": {
        "items": { "type": "array", "items": { "anyOf": any }, "description": "Records of the model asked for" },
        "total": { "type": "integer" } } });
    let made = object(
        Map::from_iter([("id".to_string(), uuid.clone())]),
        vec!["id".into()],
    );
    let allowed = json!({ "type": "object", "required": ["allowed"], "properties": { "allowed": { "type": "boolean" } } });
    let credentials = json!({ "type": "object", "additionalProperties": false, "required": ["identifier", "secret"],
        "properties": { "identifier": { "type": "string" }, "secret": { "type": "string", "format": "password" } } });
    let session = json!({ "type": "object", "required": ["authenticated"], "properties": {
        "authenticated": { "type": "boolean" },
        "session": { "type": ["object", "null"], "properties": {
            "entityId": uuid, "tenantId": { "type": ["string", "null"] }, "expiresAt": { "type": "string" } } } } });
    let tenants = json!({ "type": "object", "required": ["items"], "properties": { "items": { "type": "array",
        "items": { "type": "object", "required": ["id", "name"], "properties": { "id": uuid, "name": { "type": "string" } } } } } });
    let roles = json!({ "type": "object", "required": ["roles"], "properties": {
        "roles": { "type": "array", "items": { "type": "string" } } } });
    let mut my_roles = operation(
        "myRoles",
        "The roles the person holds in a tenant",
        None,
        Some(("200", roles)),
    );
    my_roles["parameters"] =
        json!([{ "name": "id", "in": "path", "required": true, "schema": uuid }]);
    json!({
        "openapi": "3.1.0",
        "info": { "title": "The app's API", "version": "1",
            "description": "Written by `proton ui prepare` from the app's models: change those, not this file." },
        "servers": [{ "url": "/atom" }],
        "security": [{ "cookie": [] }],
        "paths": {
            "/auth/login": { "post": operation("signIn", "Sign in; sets the session cookie", Some(credentials), Some(("200", json!({ "type": "object" })))) },
            "/auth/logout": { "post": operation("signOut", "Sign out; clears the session cookie", None, Some(("200", session.clone()))) },
            "/auth/session": { "get": operation("session", "Who is signed in, if anyone", None, Some(("200", session))) },
            "/tenants": { "get": operation("tenants", "The tenants the person may see", None, Some(("200", tenants))) },
            "/tenants/{id}/my-roles": { "get": my_roles },
            "/app/list": { "post": operation("list", "The records the person may read, a page at a time", Some(list), Some(("200", page))) },
            "/app/check": { "post": operation("check", "Whether the person may do an action on a record", Some(record(json!({
                "action": { "type": "string", "description": "`update`, `delete`, `update.<field>` or an action of the app's own" } }))), Some(("200", allowed))) },
            "/app/create": { "post": operation("create", "Create a record", Some(per_model("Create", false)), Some(("201", made))) },
            "/app/update": { "post": operation("update", "Change a record: only the fields given", Some(per_model("Update", true)), None) },
            "/app/delete": { "post": operation("delete", "Delete a record", Some(record(json!({}))), None) }
        },
        "components": {
            "securitySchemes": { "cookie": { "type": "apiKey", "in": "cookie", "name": "atom_token" } },
            "schemas": schemas
        }
    })
}

fn operation(id: &str, says: &str, body: Option<Value>, answer: Option<(&str, Value)>) -> Value {
    let refused = |why: &str| {
        json!({ "description": why, "content": { "application/json": { "schema": {
            "type": "object", "properties": { "error": { "type": "string" }, "code": { "type": "string" } } } } } })
    };
    let mut responses = Map::new();
    match answer {
        Some((status, schema)) => responses.insert(
            status.into(),
            json!({ "description": "Done", "content": { "application/json": { "schema": schema } } }),
        ),
        None => responses.insert("2XX".into(), json!({ "description": "Done" })),
    };
    responses.insert("400".into(), refused("The request is wrong, and why"));
    responses.insert("401".into(), refused("Nobody is signed in"));
    responses.insert("403".into(), refused("The rules do not allow it"));
    let mut o = json!({ "operationId": id, "summary": says, "responses": responses });
    if let Some(schema) = body {
        o["requestBody"] =
            json!({ "required": true, "content": { "application/json": { "schema": schema } } });
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use proton_core::Source;

    #[test]
    fn forms_ask_for_what_a_record_needs() {
        let source = |name: &str, text: &str| Source {
            name: name.into(),
            text: text.into(),
        };
        let c = proton_core::schema::compile(&[
            source(
                "schema/app.cedarschema",
                r#"@tenant entity Shop { name: String, admin: Role };
                   entity Order { shop: Shop, owner: User, title: String, note?: String };"#,
            ),
            source(
                "schema/app.cedar",
                r#"permit (principal, action in [Action::"read", Action::"create"], resource is Order)
                   when { principal in resource.shop.admin };"#,
            ),
        ]);
        let schema = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        let matrix = crate::ui::plan::matrix(&schema);
        let d = document(&schema, &Rules::new(&schema, &matrix));
        let of = |name: &str| &d["components"]["schemas"][name];
        assert_eq!(of("OrderCreate")["required"], json!(["owner", "title"]));
        // The request names the tenant; nobody may update.
        assert!(of("OrderCreate")["properties"].get("shop").is_none());
        assert!(of("OrderUpdate").is_null());
        // What is read may be hidden.
        let title = &of("Order")["properties"]["title"]["type"];
        assert_eq!(*title, json!(["string", "null"]));
        // Every reference leads somewhere.
        let text = d.to_string();
        for r in text.split("#/components/schemas/").skip(1) {
            let name = r.split('"').next().unwrap_or_default();
            assert!(!of(name).is_null(), "{name}");
        }
    }
}
