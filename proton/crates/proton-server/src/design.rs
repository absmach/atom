//! The data model: how its graph is laid out, and changes to it. A change
//! rewrites one declaration in the project's own files.

use crate::api::{compiled, work, Answer, Shared};
use anyhow::{anyhow, Context as _, Result};
use axum::extract::{Query, State};
use axum::Json;
use proton_core::schema::{Model, Origin};
use proton_engine::studio::layout::{layout, Show};
use proton_engine::studio::project::Open;
use proton_engine::studio::{model, schema_edit};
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
    let body = text.as_ref().and_then(|t| {
        let body = schema_edit::find_entity(t, &m.name)?.body?;
        Some(schema_edit::attributes(t, &body))
    });
    let fields: Map<String, Value> = (body.unwrap_or_default().into_iter())
        .filter_map(|a| {
            let ty = model::type_label(&m.fields.get(&a.name)?.ty);
            Some((a.name, json!(ty)))
        })
        .collect();
    json!({
        "fields": fields,
        "deletable": m.origin == Origin::Project && text.is_some(),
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

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Change {
    SaveField {
        model: String,
        /// The field it replaces.
        old: Option<String>,
        name: String,
        #[serde(rename = "type")]
        ty: String,
        optional: bool,
    },
    RemoveField {
        model: String,
        name: String,
    },
    AddModel {
        name: String,
    },
    RemoveModel {
        name: String,
    },
    SetIndex {
        model: String,
        fields: Vec<String>,
        on: bool,
    },
}

impl Change {
    fn make(&self, open: &Open) -> Result<()> {
        match self {
            Self::SaveField {
                model,
                old,
                name,
                ty,
                optional,
            } => model::save_field(open, model, old.as_deref(), name, ty, *optional),
            Self::RemoveField { model, name } => {
                model::change_field(open, model, name, schema_edit::remove_attr)
            }
            Self::AddModel { name } => model::add_model(open, name),
            Self::RemoveModel { name } => model::remove_model(open, name),
            Self::SetIndex { model, fields, on } => model::set_index(open, model, fields, *on),
        }
        .map_err(|e| anyhow!(e))
    }
}

/// Change the model in its source. One that no longer compiles is saved too,
/// and the problems say what is left to do.
pub async fn change(State(app): Shared, Json(change): Json<Change>) -> Answer {
    work(app, move |app| {
        let open = app.open();
        open.project.as_ref().context("there is no project")?;
        change.make(&open)?;
        app.reload();
        Ok(Value::Null)
    })
    .await
}
