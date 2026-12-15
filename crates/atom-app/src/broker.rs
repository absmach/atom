//! What a broker topic addresses in the app: a record of the model the
//! deployment names, found by its id or by one of its fields, whose
//! `publish` and `subscribe` the app's rules decide.

use proton_core::schema::Scope;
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
        db: &atom_core::db::Database,
        model: &str,
        field: Option<&str>,
        value: &str,
        tenant: Option<Uuid>,
    ) -> Result<Option<(Uuid, Option<Uuid>)>, ListError> {
        self.check_topic_model(model, field)?;
        let m = &self.schema().models[model];
        let column = match field {
            None => "id".to_string(),
            Some(f) => ident(&m.fields[f].column),
        };
        let lite = db.kind() == atom_core::db::DatabaseKind::Sqlite;
        let tenant_of = match &m.scope {
            Scope::Global if lite => "NULL".to_string(),
            Scope::Global => "NULL::uuid".to_string(),
            Scope::TenantRoot => "t.id".to_string(),
            Scope::Tenant { field } => format!("t.{}", ident(&m.fields[field].column)),
        };
        let live = match &m.soft_delete {
            Some(c) => format!(" AND t.{} IS NULL", ident(c)),
            None => String::new(),
        };
        let rows: Vec<(Uuid, Option<Uuid>)> = match db {
            atom_core::db::Database::Postgres(pool) => {
                let sql = format!(
                    "SELECT t.id, {tenant_of} FROM {} t WHERE t.{column}::text = $1 AND ($2::uuid IS NULL OR {tenant_of} = $2){live} LIMIT 2",
                    ident(&m.table)
                );
                sqlx::query_as(&sql)
                    .bind(value)
                    .bind(tenant)
                    .fetch_all(pool)
                    .await?
            }
            atom_core::db::Database::Sqlite(l) => {
                // Ids are blobs: compare them as text, as PostgreSQL does.
                let sql = format!(
                    "SELECT t.id, {tenant_of} FROM {} t WHERE {} = ?1 AND (?2 IS NULL OR {tenant_of} = ?2){live} LIMIT 2",
                    ident(&m.table),
                    match field {
                        None => "atom_text(t.id)".to_string(),
                        Some(_) => format!("t.{column}"),
                    }
                );
                sqlx::query_as(&sql)
                    .bind(value)
                    .bind(tenant)
                    .fetch_all(&l.pool)
                    .await?
            }
        };
        Ok(match rows.as_slice() {
            [one] => Some(*one),
            _ => None,
        })
    }
}
