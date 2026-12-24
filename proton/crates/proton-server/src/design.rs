//! The data model: how its graph is laid out, and changes to it. A change
//! rewrites one declaration in the project's own files.

use crate::api::{compiled, work, Answer, Shared};
use anyhow::Context as _;
use axum::extract::{Query, State};
use axum::Json;
use proton_core::schema::{Model, Origin};
use proton_engine::kept::Stale;
use proton_engine::studio::layout::{layout, Show};
use proton_engine::studio::project::Open;
use proton_engine::studio::{model, model::Change, schema_edit};
use serde::Deserialize;
use serde_json::{json, Map, Value};

#[derive(Deserialize)]
pub struct Shown {
    #[serde(default)]
    built_in: bool,
    #[serde(default)]
    generated: bool,
}

/// Which fields of `m` the project declares, each with its type as it is
/// chosen in a list, and whether the project may drop the model.
fn declared(open: &Open, m: &Model) -> Value {
    let text = open.declaring(&m.name).map(|(_, text)| text);
    let entity = text
        .as_ref()
        .and_then(|t| schema_edit::find_entity(t, &m.name));
    let body = text
        .as_ref()
        .zip(entity.as_ref())
        .and_then(|(t, e)| Some(schema_edit::attributes(t, e.body.as_ref()?)));
    // The declaration as written, which a change is made over: whatever of
    // it changed meanwhile, a type, a `?`, an annotation, says so.
    let source = text
        .as_ref()
        .zip(entity.as_ref())
        .map(|(t, e)| &t[e.span.clone()]);
    let fields: Map<String, Value> = (body.unwrap_or_default().into_iter())
        .filter_map(|a| {
            let ty = model::type_label(&m.fields.get(&a.name)?.ty);
            Some((a.name, json!(ty)))
        })
        .collect();
    json!({
        "fields": fields,
        "deletable": m.origin == Origin::Project && text.is_some(),
        "source": source,
    })
}

pub async fn design(State(app): Shared, Query(show): Query<Shown>) -> Answer {
    work(app, move |app| {
        let open = app.open();
        let s = compiled(&open)?.1;
        let declared: Map<String, Value> = (s.models.values())
            .map(|m| (m.name.clone(), declared(&open, m)))
            .collect();
        let show = Show {
            built_in: show.built_in,
            generated: show.generated,
        };
        Ok(json!({
            "layout": layout(s, show),
            "tenant": s.tenant,
            "roles": s.roles,
            "role_includes": s.role_includes,
            "models": s.models,
            "types": model::types(Some(s)),
            "declared": declared,
        }))
    })
    .await
}

/// A change, with what the page showed of its model's declaration when the
/// change was begun: it is made only while the source still says that.
#[derive(Deserialize)]
pub struct Asked {
    #[serde(flatten)]
    change: Change,
    #[serde(default)]
    seen: Option<Value>,
}

/// Change the model in its source. One that no longer compiles is saved too,
/// and the problems say what is left to do.
pub async fn change(State(app): Shared, Json(asked): Json<Asked>) -> Answer {
    work(app, move |app| {
        let open = app.open();
        open.project.as_ref().context("there is no project")?;
        let Asked { change, seen } = asked;
        if let Some(seen) = seen {
            let name = change.model();
            let now = (open.schema())
                .and_then(|s| s.models.get(name))
                .map(|m| declared(&open, m));
            if now.as_ref() != Some(&seen) {
                return Err(Stale(format!(
                    "{name} changed since you began this change: look at it again"
                ))
                .into());
            }
        }
        change.make(&open)?;
        app.reload();
        Ok(Value::Null)
    })
    .await
}
