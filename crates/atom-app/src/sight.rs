//! The app's tables as one caller reads them, for SQL that is to see no more
//! than the caller does.

use atom_core::db::{explore::Sight, Database, DatabaseKind};
use proton_core::contract;
use uuid::Uuid;

use crate::{readable, App, ListError, Param, Who};

impl App {
    /// The tables of the app's models as `who` reads them in `tenant`: the
    /// records and fields [`App::list`] gives it there.
    pub async fn sight(
        &self,
        db: &Database,
        who: Who,
        tenant: Option<Uuid>,
    ) -> Result<Vec<Sight>, ListError> {
        let mut tx = db.read_snapshot().await?;
        let ctx = crate::context(&mut tx, self.schema(), who, tenant).await?;
        let (kind, dialect) = (db.kind(), crate::dialect(db.kind()));
        // The table behind a set is Proton's own: no rule is about it.
        let models = self.schema().models.values().filter(|m| !m.join);
        models
            .map(|m| {
                let plan = contract::table_plan(self.schema(), &m.name, &ctx, dialect)
                    .map_err(ListError::Plan)?;
                let values = readable::params(&plan.binds, kind)?;
                let sql =
                    contract::placeholders(&plan.sql, dialect, |n| literal(&values[n - 1], kind));
                Ok(Sight {
                    table: m.table.clone(),
                    columns: plan.columns.into_iter().map(|c| c.name).collect(),
                    sql,
                })
            })
            .collect()
    }
}

/// `value` as SQL, of the type it would be bound as.
fn literal(value: &Param, db: DatabaseKind) -> String {
    let pg = db == DatabaseKind::Postgres;
    let (text, ty) = match value {
        Param::Uuid(v) => (
            v.map(|id| match pg {
                true => format!("'{id}'"),
                false => format!("x'{}'", id.simple()),
            }),
            "uuid",
        ),
        Param::Bool(v) => (
            v.map(|b| match pg {
                true => b.to_string(),
                false => u8::from(b).to_string(),
            }),
            "boolean",
        ),
        Param::Int(v) => (v.map(|i| format!("({i})")), "bigint"),
        Param::Text(v) => (v.as_deref().map(|s| quoted(s, pg)), "text"),
        Param::Json(v) => (v.as_ref().map(|j| quoted(&j.to_string(), pg)), "jsonb"),
    };
    let text = text.unwrap_or_else(|| "NULL".into());
    match pg {
        true => format!("{text}::{ty}"),
        false => text,
    }
}

fn quoted(text: &str, pg: bool) -> String {
    let text = text.replace('\'', "''");
    match pg {
        // What a backslash means then does not depend on a setting.
        true => format!("E'{}'", text.replace('\\', "\\\\")),
        false => format!("'{text}'"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_written_as_it_would_be_bound() {
        let text = Param::Text(Some("it's \\ a".into()));
        assert_eq!(
            literal(&text, DatabaseKind::Postgres),
            "E'it''s \\\\ a'::text"
        );
        assert_eq!(literal(&text, DatabaseKind::Sqlite), "'it''s \\ a'");
        let id = Param::Uuid(Some(Uuid::nil()));
        let nil = "00000000000000000000000000000000";
        assert_eq!(literal(&id, DatabaseKind::Sqlite), format!("x'{nil}'"));
        let none = Param::Uuid(None);
        assert_eq!(literal(&none, DatabaseKind::Postgres), "NULL::uuid");
        assert_eq!(
            literal(&Param::Int(Some(-1)), DatabaseKind::Postgres),
            "(-1)::bigint"
        );
    }
}
