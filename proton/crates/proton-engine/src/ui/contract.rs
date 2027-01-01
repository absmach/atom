//! The app's API as OpenAPI, with the app's own models in place of Atom's
//! generic JSON, so that any language's generator makes a typed client. The
//! operations are the ones a UI needs; Atom's whole API is in its own file.

use proton_core::api;
use proton_core::jobs::Job;
use proton_core::operations::{Answer, Input, InputType, Operation};
use proton_core::schema::{Field, FieldType, Model, Scalar, Schema, GRANT};
use proton_core::screens::Rules;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The models a UI meets: those with screens, and what they refer to.
pub(super) fn models<'a>(schema: &'a Schema, rules: &Rules) -> Vec<&'a Model> {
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

/// A change to the API that a client sees.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Change {
    pub text: String,
    /// A client made for the API as it was may stop working.
    pub breaks: bool,
}

/// How the API's models changed from `old` to `new`, whoever may use them.
pub fn changes(old: &Schema, new: &Schema) -> Vec<Change> {
    let seen = |s: &Schema| -> BTreeMap<String, Map<String, Value>> {
        let models = s.models.values();
        let models = models.filter(|m| !m.join && !m.membership && !m.access.is_empty());
        let shapes = models.map(|m| {
            let mut shapes = Map::new();
            add_model(s, m, &mut shapes, &|_| true);
            (m.name.clone(), shapes)
        });
        shapes.collect()
    };
    let (old, new) = (seen(old), seen(new));
    // Once each: a field is in up to three shapes.
    let mut out = BTreeSet::new();
    for (model, shapes) in &new {
        let Some(was) = old.get(model) else {
            out.insert((false, format!("{model} is new")));
            continue;
        };
        for (shape, is) in shapes {
            let was = &was[shape];
            let needs = |v: &Value, f: &str| {
                shape.ends_with("Create")
                    && (v["required"].as_array()).is_some_and(|all| all.iter().any(|r| r == f))
            };
            let empty = Map::new();
            let before = was["properties"].as_object().unwrap_or(&empty);
            let after = is["properties"].as_object().unwrap_or(&empty);
            for (f, now) in after {
                match before.get(f) {
                    None => out.insert((false, format!("{model}.{f} is new"))),
                    Some(then) if undescribed(then) != undescribed(now) => {
                        out.insert((true, format!("{model}.{f} takes or gives other values")))
                    }
                    Some(_) => false,
                };
                if needs(is, f) && !needs(was, f) {
                    out.insert((true, format!("{model}.{f} has to be given to create one")));
                }
            }
            for f in before.keys().filter(|f| !after.contains_key(*f)) {
                out.insert((true, format!("{model}.{f} is gone")));
            }
        }
    }
    for model in old.keys().filter(|m| !new.contains_key(*m)) {
        out.insert((true, format!("{model} is gone")));
    }
    let changes = out.into_iter().rev();
    changes
        .map(|(breaks, text)| Change { text, breaks })
        .collect()
}

/// A field without its words, which no client depends on.
fn undescribed(field: &Value) -> Value {
    let mut field = field.clone();
    if let Some(of) = field.as_object_mut() {
        of.remove("description");
    }
    field
}

/// The same API for a server between the app's people and Atom, which answers
/// at `url`. It calls with a token, a person's or its own, and may ask what
/// someone else may do.
pub fn for_server(
    schema: &Schema,
    rules: &Rules,
    operations: &[Operation],
    jobs: &[Job],
    url: &str,
) -> String {
    let mut d = document(schema, rules, operations);
    d["info"]["description"] = json!(
        "Written from the app's models. `The person` is whoever's token is \
         sent: their rules decide. With a service account's token, the rules for that account do."
    );
    d["servers"] = json!([{ "url": url }]);
    d["security"] = json!([{ "bearer": [] }]);
    d["components"]["securitySchemes"] =
        json!({ "bearer": { "type": "http", "scheme": "bearer" } });
    let models: Vec<&str> = schema
        .models
        .values()
        .filter(|m| !m.join && !m.access.is_empty())
        .map(|m| m.name.as_str())
        .collect();
    if let Some(paths) = d["paths"].as_object_mut() {
        // Signing in with a cookie is for a browser.
        paths.retain(|path, _| !path.starts_with("/auth/"));
        paths.extend(about_others(&models));
        let jobs = jobs.iter().filter(|job| job.run.is_none());
        let jobs: Vec<&str> = jobs.map(|job| job.name.as_str()).collect();
        if !jobs.is_empty() {
            paths.extend(work(&jobs));
        }
    }
    let mut s = serde_json::to_string_pretty(&d).unwrap_or_default();
    s.push('\n');
    s
}

/// Doing the `jobs` that the app leaves to a server.
fn work(jobs: &[&str]) -> Map<String, Value> {
    let uuid = json!({ "type": "string", "format": "uuid" });
    let time = json!({ "type": "string", "format": "date-time" });
    let maybe = json!({ "type": ["string", "null"], "format": "uuid" });
    let claim = json!({ "type": "string", "description": "The `claim` that came with the job" });
    let take = json!({ "type": "object", "additionalProperties": false, "required": ["jobs"], "properties": {
        "jobs": { "type": "array", "minItems": 1, "items": { "type": "string", "enum": jobs } },
        "wait": { "type": "integer", "minimum": 0, "maximum": 20, "default": 0,
            "description": "How many seconds to wait for a job when there is none" },
        "tenant_id": uuid } });
    let job = json!({ "type": ["object", "null"],
        "required": ["job", "id", "tenant_id", "run", "attempt", "started_by", "claim", "expires_at"],
        "properties": {
            "job": { "type": "string", "enum": jobs },
            "id": { "type": "string", "format": "uuid", "description": "The record it is for" },
            "tenant_id": maybe,
            "run": { "type": "string", "description": "The same each time this job is tried, and another once it is started anew: a `retry_key` for what must happen once" },
            "attempt": { "type": "integer", "minimum": 1 },
            "started_by": maybe,
            "claim": { "type": "string", "description": "Shows that the job is yours, until `expires_at`. Send it as the header `atom-job` with each write that the job makes" },
            "expires_at": time } });
    let taken = json!({ "type": "object", "required": ["job"], "properties": { "job": job } });
    let of = |more: Value| {
        let mut body = json!({ "type": "object", "additionalProperties": false,
            "required": ["claim"], "properties": { "claim": claim } });
        for (name, of) in more.as_object().into_iter().flatten() {
            body["properties"][name] = of.clone();
        }
        body
    };
    let kept = json!({ "type": "object", "required": ["expires_at"], "properties": { "expires_at": time } });
    let mut fail = of(json!({
        "error": { "type": "string", "description": "What went wrong, for who keeps the app" },
        "again": { "type": "boolean", "default": true, "description": "`false`: another attempt is of no use" } }));
    fail["required"] = json!(["claim", "error"]);
    let says =
        "Take a job to do, if there is one. It is yours for 90 seconds, and another's then, \
        unless you keep it";
    let calls = [
        ("take", says, take, Some(("200", taken))),
        (
            "keep",
            "Have a job for another 90 seconds",
            of(json!({})),
            Some(("200", kept)),
        ),
        ("done", "Say that a job is done", of(json!({})), None),
        (
            "fail",
            "Say that a job went wrong. It is tried again after a pause",
            fail,
            None,
        ),
    ];
    let paths = calls.into_iter().map(|(name, says, body, answer)| {
        let mut call = operation(&format!("{name}Job"), says, Some(body), answer);
        if name != "take" {
            call["responses"]["409"] =
                refused("The job is not yours any more: its claim ended, or it was started again");
        }
        (format!("/app/jobs/{name}"), json!({ "post": call }))
    });
    paths.collect()
}

/// What a check may say of the request, for a rule that asks for it.
fn attributes() -> Value {
    json!({ "type": "object", "additionalProperties": { "type": "string" },
        "description": "The request attributes the app declares on the action. One not given is empty to the rules" })
}

/// Questions a server asks about the person it works for, as `subject_id`.
fn about_others(models: &[&str]) -> Map<String, Value> {
    let uuid = json!({ "type": "string", "format": "uuid" });
    let subject = json!({ "type": "string", "format": "uuid",
        "description": "Who it is about. About another than the caller takes `check_access`" });
    let model = json!({ "type": "string", "enum": models });
    let action = json!({ "type": "string",
        "description": "`read`, `update`, `delete`, `update.<field>` or an action of the app's own" });
    let asks = |fields: Value, needed: &[&str]| {
        let mut p = Map::from_iter([
            ("tenant_id".to_string(), uuid.clone()),
            ("subject_id".to_string(), subject.clone()),
            ("model".to_string(), model.clone()),
        ]);
        p.extend(fields.as_object().cloned().unwrap_or_default());
        object(p, needed.iter().map(ToString::to_string).collect())
    };
    let check = asks(
        json!({ "id": uuid, "action": action, "context": attributes() }),
        &["subject_id", "model", "id", "action"],
    );
    let decision = json!({ "type": "object", "required": ["allowed", "reason"], "properties": {
        "allowed": { "type": "boolean" }, "reason": { "type": "string" } } });
    let access = json!({ "type": "object", "required": ["found", "actions", "fields"], "properties": {
        "found": { "type": "boolean", "description": "Whether they may read such a record" },
        "actions": { "type": "array", "items": { "type": "object", "required": ["action", "allowed"], "properties": {
            "action": { "type": "string" }, "allowed": { "type": "boolean" } } } },
        "fields": { "type": "array", "items": { "type": "object", "required": ["name", "read", "update"], "properties": {
            "name": { "type": "string" }, "read": { "type": "boolean" }, "update": { "type": "boolean" } } } } } });
    let ids = json!({ "type": "object", "required": ["ids"], "properties": {
        "ids": { "type": "array", "items": uuid },
        "next_after": { "type": ["string", "null"], "description": "Send as `after` for the next page" } } });
    let post = |id: &str, says: &str, body: Value, answer: Value| json!({ "post": operation(id, says, Some(body), Some(("200", answer))) });
    Map::from_iter([
        (
            "/app/access".to_string(),
            post(
                "access",
                "Everything someone may do with a record, in one answer: for a page's buttons",
                asks(json!({ "id": uuid }), &["model", "id"]),
                access,
            ),
        ),
        (
            "/authz/check".to_string(),
            post(
                "checkFor",
                "Whether someone may do an action on a record: before the server does it for them. A refusal is audited",
                check.clone(),
                decision.clone(),
            ),
        ),
        (
            "/authz/check/bulk".to_string(),
            post(
                "checkEach",
                "Several of these, answered in order and about one moment",
                json!({ "type": "array", "minItems": 1, "maxItems": 20, "items": check }),
                json!({ "type": "array", "items": decision }),
            ),
        ),
        (
            "/authz/authorized-ids".to_string(),
            post(
                "idsFor",
                "The records someone may do an action on, by id, a page at a time",
                asks(
                    json!({ "action": action, "after": uuid,
                        "limit": { "type": "integer", "minimum": 1, "maximum": 1000 } }),
                    &["subject_id", "model", "action"],
                ),
                ids,
            ),
        ),
    ])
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
            Scalar::BigInt => json!({ "type": "integer", "format": "int64" }),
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
    if f.once && !read {
        let says = v["description"]
            .as_str()
            .map_or(String::new(), |d| format!("{d}. "));
        v["description"] = json!(says + "Set once: 409 when it has a value already");
    }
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

fn described(value: &Value, says: &str) -> Value {
    let mut value = value.clone();
    value["description"] = json!(says);
    value
}

fn object(fields: Map<String, Value>, required: Vec<String>) -> Value {
    let mut o = json!({ "type": "object", "additionalProperties": false, "properties": fields });
    if !required.is_empty() {
        o["required"] = json!(required);
    }
    o
}

fn add_model(
    schema: &Schema,
    m: &Model,
    out: &mut Map<String, Value>,
    writes: &dyn Fn(&str) -> bool,
) {
    let shape = api::shape(schema, m);
    let mut read = Map::new();
    read.insert("id".into(), json!({ "type": "string", "format": "uuid" }));
    for v in &shape.record {
        let is = match v.of {
            // The kind of the caller that field names.
            Some(_) => json!({ "type": ["string", "null"] }),
            None => value(&m.fields[&v.name], true),
        };
        read.insert(v.name.clone(), is);
    }
    let mut seen = object(read, vec!["id".into()]);
    // Joined records come along as `customer.name`.
    seen["additionalProperties"] = json!(true);
    out.insert(m.name.clone(), seen);
    let takes = |v: &api::Value| {
        let to = value(&m.fields[&v.name], false);
        if !v.adds {
            return to;
        }
        let amount = object(
            Map::from_iter([("add".into(), json!({ "type": "integer" }))]),
            vec!["add".into()],
        );
        json!({ "anyOf": [to, amount], "description": "A new number, or an amount to add to the one the record holds" })
    };
    let all = |of: &[api::Value]| {
        let fields = of.iter().map(|v| (v.name.clone(), takes(v)));
        fields.collect::<Map<_, _>>()
    };
    if let Some(create) = shape.create.as_ref().filter(|_| writes("create")) {
        let needed = create.iter().filter(|v| !v.optional);
        let needed = needed.map(|v| v.name.clone()).collect();
        out.insert(format!("{}Create", m.name), object(all(create), needed));
    }
    if writes("update") {
        let name = format!("{}Update", m.name);
        out.insert(name, object(all(&shape.update), Vec::new()));
    }
}

fn document(schema: &Schema, rules: &Rules, operations: &[Operation]) -> Value {
    let models = models(schema, rules);
    let mut schemas = Map::new();
    for m in &models {
        let writes = |action: &str| (rules.people().iter()).any(|r| rules.can(&m.name, action, r));
        add_model(schema, m, &mut schemas, &writes);
    }
    let names: Vec<&str> = models.iter().map(|m| m.name.as_str()).collect();
    let uuid = json!({ "type": "string", "format": "uuid" });
    let tenant = json!({ "type": "string", "format": "uuid", "description": "The tenant the person works in" });
    // What a change of a record must send along, where its model counts them.
    let counted: Vec<String> = (names.iter())
        .filter_map(|n| Some(format!("{n} ({})", schema.models[*n].revision()?.name)))
        .collect();
    let read = json!({ "type": "integer", "description": format!(
        "The revision that was read, so that nobody's change is lost: 409 when the record moved on. For {}",
        counted.join(", ")) });
    let retry_key = json!({ "type": "string", "minLength": 1, "maxLength": 200,
        "description": "The app's own name for the request, a new UUID: sent again under it when no answer came, it is made once" });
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
                p.insert("retry_key".into(), retry_key.clone());
                let mut needed = vec!["model".to_string(), "values".into()];
                if with_id {
                    p.insert("id".into(), uuid.clone());
                    needed.push("id".into());
                }
                let values = format!("#/components/schemas/{n}{suffix}");
                p.insert("values".into(), json!({ "$ref": values }));
                if with_id && schema.models[*n].revision().is_some() {
                    p.insert("expected_revision".into(), read.clone());
                    needed.push("expected_revision".into());
                }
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
    let searched: Vec<String> = names
        .iter()
        .filter_map(|n| {
            let fields: Vec<_> = schema.models[*n].searched().map(|f| &*f.name).collect();
            (!fields.is_empty()).then(|| format!("{n} ({})", fields.join(", ")))
        })
        .collect();
    let searches = match searched.is_empty() {
        true => "No model is searched".to_string(),
        false => format!(
            "Words to find, ten at most: each must be in some searched field the person may read. Searched: {}",
            searched.join("; ")
        ),
    };
    let filters = json!({ "type": "array", "items": {
        "type": "object", "required": ["field", "op"], "additionalProperties": false,
        "properties": {
            "field": { "type": "string" },
            "op": { "type": "string", "enum": ["eq", "ne", "lt", "le", "gt", "ge", "in", "is_null", "not_null", "has"] },
            "value": { "type": ["string", "integer", "boolean"] },
            "values": { "type": "array", "items": {}, "description": "For `in`" },
            "filters": { "type": "array", "items": { "type": "object" }, "description": "For `has`: what one and the same record of a set or a reverse must be, all of it" } } } });
    let some =
        |says: &str| json!({ "type": "array", "items": { "type": "string" }, "description": says });
    let returned = "The fields to return, `customer.name` for a joined record's; all without it. The id always comes, and in a list the field of the sort";
    let after = json!({ "type": ["object", "null"], "required": ["id"], "additionalProperties": false,
        "properties": { "id": uuid, "sort": {} } });
    // Those of a set or a reverse, by the models that have one.
    let has: Vec<String> = (names.iter())
        .filter_map(|n| {
            let m = &schema.models[*n];
            let sets = m
                .fields
                .values()
                .filter(|f| matches!(f.ty, FieldType::Many { .. }));
            let all: Vec<&str> = (sets.map(|f| f.name.as_str()))
                .chain(m.reverses.keys().map(|r| r.as_str()))
                .collect();
            (!all.is_empty()).then(|| format!("{n} ({})", all.join(", ")))
        })
        .collect();
    let has = match has.is_empty() {
        true => "No model has any".to_string(),
        false => format!("There are: {}", has.join("; ")),
    };
    let members = some("Sets whose members come along, by id: 100 at most of each, and `/app/members` pages through more. Null for one the person may not read");
    let related = json!({ "type": "array", "description": format!("Records that belong to each record, a few of each, under their name. {has}"),
        "items": {
            "type": "object", "required": ["field"], "additionalProperties": false,
            "properties": {
                "field": { "type": "string", "description": "`tags`, or `service.staff` through a reference" },
                "as": { "type": "string", "description": "Its name in the answer; `field` without it" },
                "filters": filters,
                "search": { "type": "string" },
                "sort": { "type": "object", "required": ["field"], "additionalProperties": false,
                    "properties": { "field": { "type": "string" }, "desc": { "type": "boolean" } } },
                "joins": some("Reference fields whose records come along"),
                "fields": some("The fields to return. The id always comes"),
                "related": { "type": "array", "items": { "type": "object" }, "description": "Records that belong to these, asked for in the same way" },
                "sets": members,
                "limit": { "type": "integer", "minimum": 1, "default": 10, "description": "How many for each record" } } } });
    let list = json!({
        "type": "object", "additionalProperties": false, "required": ["model"],
        "properties": {
            "model": { "type": "string", "enum": names },
            "tenant_id": tenant,
            "search": { "type": "string", "description": searches },
            "total": { "type": "boolean", "description": "Also count every record the person may read" },
            "filters": filters,
            "sort": { "type": "object", "required": ["field"], "additionalProperties": false,
                "properties": { "field": { "type": "string", "description": "A field of the model, or `id`" }, "desc": { "type": "boolean" } } },
            "joins": some("Reference fields whose records come along, as `customer.name`"),
            "fields": some(returned),
            "related": related,
            "sets": members,
            "actions": some("Also say which of these the person may do with each record, as a check of each would: `update`, `delete`, `update.<field>` or an action of the app's own. For the buttons of a list"),
            "limit": { "type": "integer", "minimum": 1 },
            "after": described(&after, "The `next` of the page before") }
    });
    let any: Vec<Value> = names
        .iter()
        .map(|n| json!({ "$ref": format!("#/components/schemas/{n}") }))
        .collect();
    let page = json!({ "type": "object", "required": ["items", "next"], "properties": {
        "items": { "type": "array", "items": { "anyOf": any }, "description": "Records of the model asked for" },
        "next": described(&after, "Send it as `after` for the page that follows; null on the last page"),
        "total": { "type": "integer" },
        "allowed": { "type": "object", "additionalProperties": { "type": "array", "items": { "type": "string" } },
            "description": "With `actions`: those of them that the person may do with each record, by its id" } } });
    let mut made = Map::from_iter([("id".to_string(), uuid.clone())]);
    let mut gone = json!({});
    if !counted.is_empty() {
        let now = json!({ "type": "integer", "description": "What the record is at now, where its model counts" });
        made.insert("revision".into(), now);
        gone["expected_revision"] = read.clone();
    }
    let made = object(made, vec!["id".into()]);
    gone["retry_key"] = retry_key.clone();
    let mut gone = record(gone);
    // Only some models take it.
    gone["required"] = json!(["model", "id"]);
    let mut one = record(json!({
        "joins": some("Reference fields whose records come along, as `customer.name`"),
        "fields": some(returned),
        "related": related,
        "sets": members }));
    let summary = json!({
        "type": "object", "additionalProperties": false, "required": ["model"],
        "properties": {
            "model": { "type": "string", "enum": names },
            "tenant_id": tenant,
            "filters": filters,
            "search": { "type": "string", "description": searches },
            "by": some("One group for each value of these fields, `customer.region` through a reference. One group of all without it"),
            "sum": some("Numbers to add up"),
            "avg": some("Numbers to take the average of"),
            "min": some("Numbers or times to find the least of"),
            "max": some("Numbers or times to find the most of"),
            "sort": { "type": "object", "required": ["field"], "additionalProperties": false,
                "properties": { "field": { "type": "string", "description": "`count`, `sum.price`, or a field of `by`" }, "desc": { "type": "boolean" } } },
            "limit": { "type": "integer", "minimum": 1 } }
    });
    let numbers =
        json!({ "type": "object", "additionalProperties": { "type": ["number", "null"] } });
    let groups = json!({ "type": "object", "required": ["items"], "properties": { "items": { "type": "array", "items": {
        "type": "object", "required": ["by", "count"], "properties": {
            "by": { "type": "object", "additionalProperties": true },
            "count": { "type": "integer" },
            "sum": numbers, "avg": numbers, "min": numbers, "max": numbers } } } } });
    one["required"] = json!(["model", "id"]);
    let named = json!({ "anyOf": [uuid, { "type": "object", "additionalProperties": false, "required": ["created"],
        "properties": { "created": { "type": "integer", "minimum": 0 } } }] });
    let group = json!({ "type": "object", "additionalProperties": false, "required": ["writes"], "properties": {
        "tenant_id": tenant,
        "retry_key": retry_key,
        "writes": { "type": "array", "minItems": 1, "maxItems": 100, "items": {
            "type": "object", "additionalProperties": false, "required": ["op", "model"], "properties": {
                "op": { "type": "string", "enum": ["create", "update", "delete", "members"], "description": "Takes what the call of that name takes" },
                "model": { "type": "string", "enum": names },
                "id": named,
                "expected_revision": { "type": "integer" },
                "values": { "type": "object", "additionalProperties": true },
                "field": { "type": "string" }, "member": named, "remove": { "type": "boolean" } } } } } });
    let mut check = record(
        json!({ "context": attributes(), "action": { "type": "string",
        "description": "`update`, `delete`, `update.<field>`, `manage_access` (may they share it) or an action of the app's own" } }),
    );
    check["required"] = json!(["model", "id", "action"]);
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
    let mut d = json!({
        "openapi": "3.1.0",
        "info": { "title": "The app's API", "version": "1",
            "description": "Written from the app's models: change those, not this file. An answer to a request with the session cookie names its person in the header `atom-caller`. Send it back with every later request except signing in and out: Atom answers 409 once the browser is somebody else's, and the page has to be loaded again." },
        "servers": [{ "url": "/atom" }],
        "security": [{ "cookie": [] }],
        "paths": {
            "/auth/login": { "post": operation("signIn", "Sign in; sets the session cookie", Some(credentials), Some(("200", json!({ "type": "object" })))) },
            "/auth/logout": { "post": operation("signOut", "Sign out; clears the session cookie", None, Some(("200", session.clone()))) },
            "/auth/refresh": { "post": operation("renew", "Renew a session that ran out, by its cookie: send no body. 401: sign in again", None, Some(("200", json!({ "type": "object", "properties": {
                "access_token_expires_at": { "type": "string", "format": "date-time" },
                "refresh_token_expires_at": { "type": "string", "format": "date-time" } } })))) },
            "/auth/session": { "get": operation("session", "Who is signed in, if anyone", None, Some(("200", session))) },
            "/tenants": { "get": operation("tenants", "The tenants the person may see", None, Some(("200", tenants))) },
            "/tenants/{id}/my-roles": { "get": my_roles },
            "/app/list": { "post": operation("list", "The records the person may read, a page at a time", Some(list), Some(("200", page))) },
            "/app/summary": { "post": operation("summary", "The records the person may read, in groups and added up, for a total or a report. Values they may not read are in no sum", Some(summary), Some(("200", groups))) },
            "/app/get": { "post": operation("get", "One record by its id; 404 when it is not there or not theirs to read", Some(one), Some(("200", json!({ "anyOf": any })))) },
            "/app/check": { "post": operation("check", "Whether the person may do an action on a record", Some(check), Some(("200", allowed))) },
            "/app/create": { "post": operation("create", "Create a record", Some(per_model("Create", false)), Some(("201", made.clone()))) },
            "/app/update": { "post": operation("update", "Change a record: only the fields given", Some(per_model("Update", true)), Some(("200", made.clone()))) },
            "/app/delete": { "post": operation("delete", "Delete a record", Some(gone), None) },
            "/app/write": { "post": operation("write", "Make several writes, all of them or none, in order: a record and its parts. A record an earlier write created is `{ created: 0 }`, by that write's place, in `id`, `member` or a value", Some(group), Some(("200", json!({ "type": "object", "required": ["items"], "properties": { "items": { "type": "array", "items": made } } })))) }
        },
        "components": {
            "securitySchemes": { "cookie": { "type": "apiKey", "in": "cookie", "name": "atom_token" } },
            "schemas": schemas
        }
    });
    if let Some(paths) = d["paths"].as_object_mut() {
        paths.extend(sets(schema, rules, &made, &read));
        paths.extend(sharing(schema, rules));
        if !operations.is_empty() {
            paths.insert(
                "/app/execute".into(),
                execute(operations, &tenant, &retry_key),
            );
        }
    }
    d
}

/// Adding to a record's sets and taking from them, as a project's members.
/// Answered as an update is, with `made`.
fn sets(schema: &Schema, rules: &Rules, made: &Value, revision: &Value) -> Map<String, Value> {
    let mut shapes = Vec::new();
    let mut of = BTreeMap::<&str, BTreeSet<&str>>::new();
    for m in schema.models.values().filter(|m| rules.has_screens(m)) {
        for (field, target) in rules.sets(m) {
            let uuid =
                |says: String| json!({ "type": "string", "format": "uuid", "description": says });
            of.entry(&m.name).or_default().insert(field);
            let mut p = Map::new();
            p.insert(
                "tenant_id".into(),
                uuid("The tenant the person works in".into()),
            );
            p.insert("model".into(), json!({ "const": m.name }));
            p.insert("id".into(), uuid(format!("The {}", m.name)));
            p.insert("field".into(), json!({ "const": field }));
            p.insert(
                "member".into(),
                uuid(format!("The {target} to add or take out")),
            );
            p.insert(
                "remove".into(),
                json!({ "type": "boolean", "default": false }),
            );
            let mut needed = ["model", "id", "field", "member"]
                .map(String::from)
                .to_vec();
            if m.revision().is_some() {
                p.insert("expected_revision".into(), revision.clone());
                needed.push("expected_revision".into());
            }
            shapes.push(object(p, needed));
        }
    }
    let mut out = Map::new();
    if !shapes.is_empty() {
        let says = "Add to a set of a record, or with `remove` take out of it";
        let mut change = operation(
            "setMember",
            says,
            Some(json!({ "oneOf": shapes })),
            Some(("200", made.clone())),
        );
        change["responses"]["409"] =
            refused("It is in the set already, or the record moved on from `expected_revision`");
        let uuid = json!({ "type": "string", "format": "uuid" });
        let page = json!({ "type": "object", "required": ["items"], "properties": {
            "items": { "type": "array", "items": { "type": "object", "required": ["id"], "properties": { "id": uuid } } },
            "next": { "type": ["string", "null"], "format": "uuid" } } });
        let says = "The ids in a set of a record, a page at a time. For their names, \
            list the model the set holds with a filter on `id`, `in` these";
        let mut members = operation("members", says, None, Some(("200", page)));
        let query = |name: &str, required: bool, schema: Value| json!({ "name": name, "in": "query", "required": required, "schema": schema });
        let fields: BTreeSet<_> = of.values().flatten().collect();
        members["parameters"] = json!([
            query("tenant_id", false, uuid.clone()),
            query(
                "model",
                true,
                json!({ "type": "string", "enum": of.keys().collect::<Vec<_>>() })
            ),
            query("id", true, uuid.clone()),
            query("field", true, json!({ "type": "string", "enum": fields })),
            query("after", false, uuid),
            query(
                "limit",
                false,
                json!({ "type": "integer", "minimum": 1, "maximum": 500 })
            ),
        ]);
        out.insert(
            "/app/members".into(),
            json!({ "get": members, "post": change }),
        );
    }
    out
}

/// Sharing a record: who it is shared with, and as what.
fn sharing(schema: &Schema, rules: &Rules) -> Map<String, Value> {
    let mut out = Map::new();
    let shared: Vec<(&str, Vec<String>)> = schema
        .models
        .values()
        .filter(|m| rules.has_screens(m))
        .map(|m| {
            let shares = rules.shares(&m.name).into_iter().map(|s| s.0);
            (m.name.as_str(), shares.collect::<Vec<_>>())
        })
        .filter(|(_, shares)| !shares.is_empty())
        .collect();
    if shared.is_empty() {
        return out;
    }
    let uuid = json!({ "type": "string", "format": "uuid" });
    let one = |types: Value| {
        json!({ "type": "object", "additionalProperties": false, "required": ["type", "id"],
            "properties": { "type": types, "id": uuid } })
    };
    let kinds: Vec<&str> = schema
        .models
        .values()
        .filter(|m| rules.person(&m.name))
        .filter_map(|m| Some(m.principal.as_ref()?.as_str()))
        .collect();
    let groups = match schema.model(GRANT).and_then(|g| g.fields.get("group_type")) {
        Some(Field {
            ty: FieldType::Enum { values, .. },
            ..
        }) => values.clone(),
        _ => Vec::new(),
    };
    let shapes: Vec<Value> = shared
        .iter()
        .map(|(model, shares)| {
            let mut p = Map::new();
            p.insert("tenant_id".into(), uuid.clone());
            p.insert(
                "template".into(),
                json!({ "type": "string", "enum": shares }),
            );
            p.insert("resource".into(), one(json!({ "const": model })));
            p.insert(
                "principal".into(),
                one(json!({ "type": "string", "enum": kinds })),
            );
            if !groups.is_empty() {
                p.insert(
                    "group".into(),
                    one(json!({ "type": "string", "enum": groups })),
                );
            }
            p.insert(
                "expires_at".into(),
                json!({ "type": "integer", "description": "Seconds since 1970, UTC" }),
            );
            object(p, vec!["template".into(), "resource".into()])
        })
        .collect();
    let grant = json!({ "type": "object", "required": ["id"], "properties": {
        "id": uuid,
        "grant": { "type": ["string", "null"], "description": "What it is shared as, the `template`" },
        "principal_id": { "type": ["string", "null"], "description": "The person it is shared with" },
        "group_type": { "type": ["string", "null"] },
        "group_id": { "type": ["string", "null"], "description": "The group it is shared with, in place of a person" },
        "expires_at": { "type": ["integer", "null"] } } });
    let param = |name: &str, place: &str, required: bool, schema: Value| json!({ "name": name, "in": place, "required": required, "schema": schema });
    let models: Vec<&str> = shared.iter().map(|s| s.0).collect();
    let tenant = param("tenant_id", "query", false, uuid.clone());
    let mut list = operation(
        "shares",
        "Who a record is shared with, for whoever may share it",
        None,
        Some((
            "200",
            json!({ "type": "object", "required": ["items"], "properties": { "items": { "type": "array", "items": grant } } }),
        )),
    );
    list["parameters"] = json!([
        param(
            "resource_type",
            "query",
            true,
            json!({ "type": "string", "enum": models })
        ),
        param("resource_id", "query", true, uuid.clone()),
        tenant
    ]);
    let made = json!({ "type": "object", "required": ["id"], "properties": { "id": uuid } });
    let says = "Share a record with one person (`principal`) or one group (`group`). The same share again only changes when it ends";
    let share = operation(
        "share",
        says,
        Some(json!({ "oneOf": shapes })),
        Some(("201", made)),
    );
    let mut unshare = operation(
        "unshare",
        "Stop sharing: take one of the `shares` back",
        None,
        None,
    );
    unshare["parameters"] = json!([param("id", "path", true, uuid.clone()), tenant]);
    out.insert("/app/grants".into(), json!({ "get": list, "post": share }));
    out.insert("/app/grants/{id}".into(), json!({ "delete": unshare }));
    out
}

/// The app's own operations: one shape for each, that `operation` names.
fn execute(operations: &[Operation], tenant: &Value, retry_key: &Value) -> Value {
    let uuid = json!({ "type": "string", "format": "uuid" });
    let value = |input: &Input| {
        let mut takes = match &input.ty {
            InputType::Long => json!({ "type": "integer" }),
            InputType::String => json!({ "type": "string" }),
            InputType::Bool => json!({ "type": "boolean" }),
            InputType::Enum { values, .. } => json!({ "type": "string", "enum": values }),
            InputType::Record { model } => {
                json!({ "type": "string", "format": "uuid", "description": format!("A {model}") })
            }
        };
        if input.optional {
            takes["type"] = json!([takes["type"], "null"]);
            if let Some(values) = takes["enum"].as_array_mut() {
                values.push(Value::Null);
            }
        }
        takes
    };
    let values = |all: &BTreeMap<String, Input>| {
        let fields = all.iter().map(|(name, i)| (name.clone(), value(i)));
        let needed = all.iter().filter(|(_, i)| !i.optional);
        let needed: Vec<String> = needed.map(|(name, _)| name.clone()).collect();
        (object(fields.collect(), needed.clone()), needed)
    };
    let shapes: Vec<Value> = (operations.iter())
        .map(|of| {
            let (input, needed) = values(&of.input);
            let mut asked = vec!["operation".to_string(), "id".into()];
            if !needed.is_empty() {
                asked.push("input".into());
            }
            let mut id = uuid.clone();
            id["description"] = json!(format!("The {} it is called on", of.model));
            let shape = Map::from_iter([
                ("operation".into(), json!({ "const": of.name })),
                ("tenant_id".into(), tenant.clone()),
                ("id".into(), id),
                ("input".into(), input),
                ("retry_key".into(), retry_key.clone()),
            ]);
            let mut shape = object(shape, asked);
            shape["description"] = json!(format!("Its result: {}", of.result));
            shape
        })
        .collect();
    let results: Vec<Value> = (operations.iter())
        .map(|of| {
            let mut result = match &of.result {
                Answer::One(ty) => value(&Input {
                    ty: ty.clone(),
                    optional: false,
                }),
                Answer::Fields(fields) => values(fields).0,
            };
            result["title"] = json!(of.name);
            result
        })
        .collect();
    let results = Map::from_iter([("result".into(), json!({ "anyOf": results }))]);
    let answer = object(results, vec!["result".into()]);
    let says =
        "Run one of the app's own operations on a record: all of what it does lasts, or none";
    let body = json!({ "oneOf": shapes });
    json!({ "post": operation("execute", says, Some(body), Some(("200", answer))) })
}

/// Whether who reads the result `was` can read `is` too: it has more fields.
fn wider(was: &Answer, is: &Answer) -> bool {
    match (was, is) {
        (Answer::Fields(was), Answer::Fields(is)) => {
            (was.iter()).all(|(name, then)| is.get(name) == Some(then))
        }
        _ => false,
    }
}

/// How the operations changed for who calls them.
pub fn operations(old: &[Operation], new: &[Operation]) -> Vec<Change> {
    let mut out = Vec::new();
    let mut say = |breaks, text| out.push(Change { text, breaks });
    for was in old {
        let Some(is) = new.iter().find(|n| n.name == was.name) else {
            say(true, format!("the operation {} is gone", was.name));
            continue;
        };
        if is.result != was.result {
            let text = format!("{} answers with {}, not {}", is.name, is.result, was.result);
            say(!wider(&was.result, &is.result), text);
        }
        for (name, now) in &is.input {
            match was.input.get(name) {
                None if now.optional => say(false, format!("{} takes {name}", is.name)),
                None => say(true, format!("{} needs {name}", is.name)),
                Some(then) if then.ty != now.ty => {
                    say(true, format!("{} takes another kind of {name}", is.name));
                }
                Some(then) if then.optional && !now.optional => {
                    say(true, format!("{} needs {name}", is.name));
                }
                Some(_) => {}
            }
        }
        for name in was.input.keys().filter(|n| !is.input.contains_key(*n)) {
            say(true, format!("{} takes no {name} any more", is.name));
        }
    }
    for of in new.iter().filter(|n| !old.iter().any(|o| o.name == n.name)) {
        say(false, format!("the operation {} is new", of.name));
    }
    out
}

fn refused(why: &str) -> Value {
    json!({ "description": why, "content": { "application/json": { "schema": {
        "type": "object", "properties": { "error": { "type": "string" }, "code": { "type": "string" } } } } } })
}

fn operation(id: &str, says: &str, body: Option<Value>, answer: Option<(&str, Value)>) -> Value {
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
    if ["create", "update", "delete", "execute"].contains(&id) {
        let says = "It clashes with another record, or someone changed this one since it was read";
        responses.insert("409".into(), refused(says));
    }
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
    fn an_operation_has_its_own_shape_and_its_changes_are_told() {
        let c = proton_core::schema::compile_for(
            &[Source {
                name: "schema/app.cedarschema".into(),
                text: r#"@tenant entity Shop { name: String, admin: Role };
                     entity Item in [Shop] { shop: Shop, stock: Long, size: Size };
                     entity Size enum ["small", "large"];
                     action "reserve", "sell" appliesTo { principal: [Human], resource: [Item] };"#
                    .into(),
            }],
            proton_core::schema::Runtime::Atom,
        );
        let schema = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        let of = |name: &str, input: &str| {
            let text = format!(
                "[operations.\"{name}\"]\ninput = {{ {input} }}\nresult = \"Item\"\nhandler = \"native:x\""
            );
            proton_core::operations::parse(&schema, &text).unwrap_or_else(|d| panic!("{d:?}"))
        };
        let old = of("Item.reserve", r#"quantity = "Long", "size?" = "Size""#);
        let matrix = crate::ui::plan::matrix(&schema);
        let d = document(&schema, &Rules::new(&schema, &matrix), &old);
        let body = &d["paths"]["/app/execute"]["post"]["requestBody"]["content"];
        let shape = &body["application/json"]["schema"]["oneOf"][0];
        assert_eq!(shape["properties"]["operation"]["const"], "Item.reserve");
        assert_eq!(shape["required"], json!(["operation", "id", "input"]));
        let input = &shape["properties"]["input"];
        assert_eq!(input["required"], json!(["quantity"]));
        let size = &input["properties"]["size"];
        assert_eq!(size["enum"], json!(["small", "large", null]));

        let said = |old: &[Operation], new: &[Operation]| -> Vec<(bool, String)> {
            let all = operations(old, new).into_iter();
            all.map(|c| (c.breaks, c.text)).collect()
        };
        assert!(said(&old, &old).is_empty());
        let new = of(
            "Item.reserve",
            r#"quantity = "String", "note?" = "String", at = "Long""#,
        );
        assert_eq!(
            said(&old, &new),
            [
                (true, "Item.reserve needs at".into()),
                (false, "Item.reserve takes note".into()),
                (true, "Item.reserve takes another kind of quantity".into()),
                (true, "Item.reserve takes no size any more".into()),
            ]
        );
        let sell = of("Item.sell", "");
        assert_eq!(
            said(&old, &sell),
            [
                (true, "the operation Item.reserve is gone".into()),
                (false, "the operation Item.sell is new".into()),
            ]
        );
    }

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
                   entity Order { shop: Shop, owner: User, title: String, note?: String };
                   entity Page { shop: Shop, @revision version: Long, title: String, readers: Set<User> };"#,
            ),
            source(
                "schema/app.cedar",
                r#"permit (principal, action in [Action::"read", Action::"create"], resource is Order)
                   when { principal in resource.shop.admin };
                   permit (principal, action in [Action::"read", Action::"update"], resource is Page)
                   when { principal in resource.shop.admin };"#,
            ),
        ]);
        let schema = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        let matrix = crate::ui::plan::matrix(&schema);
        let d = document(&schema, &Rules::new(&schema, &matrix), &[]);
        let of = |name: &str| &d["components"]["schemas"][name];
        assert_eq!(of("OrderCreate")["required"], json!(["owner", "title"]));
        // The request names the tenant; nobody may update.
        assert!(of("OrderCreate")["properties"].get("shop").is_none());
        assert!(of("OrderUpdate").is_null());
        // A change says which revision it is of, and does not set it.
        let body = |path: &str| {
            d["paths"][path]["post"]["requestBody"]["content"]["application/json"]["schema"].clone()
        };
        let update = &body("/app/update")["oneOf"][0];
        assert_eq!(
            update["required"],
            json!(["model", "values", "id", "expected_revision"])
        );
        assert!(of("PageUpdate")["properties"].get("version").is_none());
        // A set is read by its field, and changed one at a time.
        let change = &body("/app/members")["oneOf"][0];
        assert_eq!(
            change["required"],
            json!(["model", "id", "field", "member", "expected_revision"])
        );
        let asked = &d["paths"]["/app/members"]["get"]["parameters"];
        assert_eq!(asked[1]["schema"]["enum"], json!(["Page"]));
        assert_eq!(asked[3]["schema"]["enum"], json!(["readers"]));
        assert_eq!(body("/app/delete")["required"], json!(["model", "id"]));
        // What is read may be hidden.
        let title = &of("Order")["properties"]["title"]["type"];
        assert_eq!(*title, json!(["string", "null"]));
        // For a server: with a token, no signing in, and asking about others.
        let served = for_server(
            &schema,
            &Rules::new(&schema, &matrix),
            &[],
            &[],
            "https://atom.test",
        );
        let served: Value = serde_json::from_str(&served).expect("JSON");
        assert_eq!(served["security"], json!([{ "bearer": [] }]));
        assert_eq!(served["servers"][0]["url"], "https://atom.test");
        let paths = served["paths"].as_object().expect("paths");
        assert!(paths.keys().all(|p| !p.starts_with("/auth/")));
        assert_eq!(paths["/app/create"], d["paths"]["/app/create"]);
        let asked = &paths["/app/access"]["post"]["requestBody"]["content"]["application/json"];
        assert_eq!(asked["schema"]["required"], json!(["model", "id"]));
        let of_models = &asked["schema"]["properties"]["model"]["enum"];
        assert_eq!(*of_models, json!(["Order", "Page"]));
        // What the app declares on the request goes with a check, as Atom takes it.
        let body = |path: &str| {
            paths[path]["post"]["requestBody"]["content"]["application/json"]["schema"].clone()
        };
        let one = body("/authz/check");
        for check in [&one, &body("/app/check")] {
            assert_eq!(
                check["properties"]["context"]["additionalProperties"],
                json!({ "type": "string" })
            );
            let needed = check["required"].to_string();
            assert!(needed.contains("action") && !needed.contains("context"));
        }
        assert_eq!(body("/authz/check/bulk")["items"], one);
        for path in ["/app/access", "/authz/authorized-ids"] {
            assert!(body(path)["properties"]["context"].is_null(), "{path}");
        }
        // Every reference leads somewhere.
        let text = d.to_string();
        for r in text.split("#/components/schemas/").skip(1) {
            let name = r.split('"').next().unwrap_or_default();
            assert!(!of(name).is_null(), "{name}");
        }
    }
}
