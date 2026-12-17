//! What a broker topic addresses in the app: a record of the model the
//! deployment names, found by its id or by one of its fields, whose
//! `publish` and `subscribe` the app's rules decide.

mod postgres;
mod sqlite;

use atom_core::db::Database;
use proton_core::schema::{Model, Scope};
use proton_core::sql::ident;
use uuid::Uuid;

use crate::{App, ListError};

impl App {
    /// Fail unless broker topics can address `model`: it exists, `field`
    /// (when given) is one of its fields and `@unique`, so a topic names one
    /// record in its tenant, and it declares `publish` and `subscribe`.
    pub fn check_topic_model(&self, model: &str, field: Option<&str>) -> Result<(), ListError> {
        let m = self
            .schema()
            .models
            .get(model)
            .ok_or_else(|| ListError::Plan(format!("unknown model `{model}`")))?;
        if let Some(f) = field {
            match m.fields.get(f) {
                None => return Err(ListError::Plan(format!("`{model}` has no field `{f}`"))),
                Some(field) if !field.unique => {
                    return Err(ListError::Plan(format!(
                        "`{model}.{f}` must be @unique, so a topic names one record in its tenant"
                    )))
                }
                Some(_) => {}
            }
        }
        for action in ["publish", "subscribe"] {
            self.target(model, action)?;
        }
        Ok(())
    }

    /// The one record of `model` whose `field` (its id when none) is
    /// `value`, in `tenant` when given: its id and its tenant. None when no
    /// record or more than one matches.
    pub async fn locate(
        &self,
        db: &Database,
        model: &str,
        field: Option<&str>,
        value: &str,
        tenant: Option<Uuid>,
    ) -> Result<Option<(Uuid, Option<Uuid>)>, ListError> {
        self.check_topic_model(model, field)?;
        let m = &self.schema().models[model];
        let column = field.map(|f| ident(&m.fields[f].column));
        let column = column.as_deref();
        let rows = match db {
            Database::Postgres(pool) => postgres::locate(pool, m, column, value, tenant).await?,
            Database::Sqlite(lite) => sqlite::locate(&lite.pool, m, column, value, tenant).await?,
        };
        Ok(match rows.as_slice() {
            [one] => Some(*one),
            _ => None,
        })
    }
}

/// The column of `t`, a record of `m`, its tenant is in; none for a global
/// model.
fn tenant_column(m: &Model) -> Option<String> {
    match &m.scope {
        Scope::Global => None,
        Scope::TenantRoot => Some("t.id".into()),
        Scope::Tenant { field } => Some(format!("t.{}", ident(&m.fields[field].column))),
    }
}

/// The condition that `t`, a record of `m`, is not deleted, to add to others.
fn and_live(m: &Model) -> String {
    match &m.soft_delete {
        Some(c) => format!(" AND t.{} IS NULL", ident(c)),
        None => String::new(),
    }
}
