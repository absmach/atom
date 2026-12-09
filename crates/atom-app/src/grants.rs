//! Access an app's admins give at runtime: grants of the app's `@grant`
//! templates (or of custom roles that bundle them), to a caller or a group of
//! callers, on a record or on something records are in.
//!
//! Who may manage access on a record is one rule: whoever may update it.
//! Custom roles are managed on the tenant record. Every check is a plan
//! Neutron compiles, so it is the rule the app's tests and proofs are about.

use neutron_core::schema::FieldType;
use serde::Deserialize;
use uuid::Uuid;

use crate::{App, ListError};

mod postgres;

/// A record, by model and id: `{ "type": "Rack", "id": "…" }`.
#[derive(Clone, Debug, Deserialize)]
pub struct RecordRef {
    #[serde(rename = "type")]
    pub model: String,
    pub id: Uuid,
}

/// A grant to make: one template or one custom role, to one caller or one
/// group of callers, on one record (or a parent of records).
#[derive(Clone, Debug, Deserialize)]
pub struct NewGrant {
    pub template: Option<String>,
    pub role_id: Option<Uuid>,
    /// A caller: `{ "type": "human", "id": "…" }`, the type being its kind.
    pub principal: Option<RecordRef>,
    /// A group of callers: `{ "type": "Team", "id": "…" }`.
    pub group: Option<RecordRef>,
    pub resource: RecordRef,
    /// Seconds since the Unix epoch.
    pub expires_at: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum GrantError {
    #[error("this app has no grant templates")]
    NoGrants,
    #[error("{0}")]
    Invalid(String),
    #[error("grants are made inside a tenant: name one")]
    NoTenant,
    #[error("only whoever may update a record manages access to it")]
    Forbidden,
    #[error("no such grant or role in this tenant")]
    NotFound,
    #[error(transparent)]
    List(#[from] ListError),
    #[error("{0}")]
    Database(#[from] sqlx::Error),
}

/// The values an enum field of a generated grant model takes.
pub(crate) fn values<'a>(app: &'a App, model: &str, field: &str) -> &'a [String] {
    match app
        .schema()
        .models
        .get(model)
        .and_then(|m| m.fields.get(field))
        .map(|f| &f.ty)
    {
        Some(FieldType::Enum { values, .. }) => values,
        _ => &[],
    }
}

pub(crate) fn table(app: &App, model: &str) -> Result<String, GrantError> {
    app.schema()
        .models
        .get(model)
        .map(|m| format!("\"{}\"", m.table))
        .ok_or(GrantError::NoGrants)
}
