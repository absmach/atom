//! What a caller may read, as one subquery another query filters by: the
//! ids of the records of some models, in some tenants, that the app's rules
//! let the caller read. The other query keeps its own filters, order, page
//! and count, so the database does the paging over what may be read.

use atom_core::db::{DatabaseKind, DbTransaction};
use proton_core::contract::{self, Bind, ColumnType};
use proton_core::list::Value;
use proton_core::policy::{Action, Target};
use proton_core::schema::Scalar;
use proton_core::sql::Dialect;
use uuid::Uuid;

use crate::{App, ListError, Who};

const READ: Target = Target::Action(Action::Read);

/// A value of a plan, typed as the database Atom runs on binds it: an id as
/// a UUID, JSON as JSON on PostgreSQL and as text on SQLite, a NULL as its
/// column's type.
#[derive(Clone, Debug)]
pub enum Param {
    Uuid(Option<Uuid>),
    Bool(Option<bool>),
    Int(Option<i64>),
    Text(Option<String>),
    Json(Option<serde_json::Value>),
}

/// The values of `binds`, typed for `db`.
pub(crate) fn params(binds: &[Bind], db: DatabaseKind) -> Result<Vec<Param>, ListError> {
    let pg = db == DatabaseKind::Postgres;
    let uuid = |s: &String| Uuid::parse_str(s).map_err(|_| ListError::NotAnId(s.clone()));
    let json = |s: Scalar| pg && s == Scalar::Json;
    binds
        .iter()
        .map(|b| {
            Ok(match (b.ty, &b.value) {
                (
                    ColumnType::Id
                    | ColumnType::Scalar {
                        scalar: Scalar::Uuid,
                    },
                    None,
                ) => Param::Uuid(None),
                (
                    ColumnType::Scalar {
                        scalar: Scalar::Bool,
                    },
                    None,
                ) => Param::Bool(None),
                (ColumnType::Scalar { scalar }, None) if json(scalar) => Param::Json(None),
                (ColumnType::Scalar { scalar }, None) if scalar.is_numeric() => Param::Int(None),
                (_, None) => Param::Text(None),
                (
                    ColumnType::Id
                    | ColumnType::Scalar {
                        scalar: Scalar::Uuid,
                    },
                    Some(Value::Text(s)),
                ) => Param::Uuid(Some(uuid(s)?)),
                (ColumnType::Id, Some(other)) => {
                    return Err(ListError::NotAnId(format!("{other:?}")))
                }
                (ColumnType::Scalar { scalar }, Some(Value::Text(s))) if json(scalar) => {
                    Param::Json(Some(
                        serde_json::from_str(s)
                            .map_err(|e| ListError::Plan(format!("not JSON: {e}")))?,
                    ))
                }
                (_, Some(Value::Text(s))) => Param::Text(Some(s.clone())),
                (_, Some(Value::Int(i))) => Param::Int(Some(*i)),
                (_, Some(Value::Bool(v))) => Param::Bool(Some(*v)),
            })
        })
        .collect()
}

/// The ids a caller may read, as a subquery with its values.
pub struct Readable {
    dialect: Dialect,
    /// The subquery, placeholders from 1; none when nothing may be read.
    sql: Option<String>,
    params: Vec<Param>,
}

impl Readable {
    /// `column IN (the subquery)`, its placeholders after the `before`
    /// values of the query it goes in, or `1 = 0` when nothing may be read.
    /// Bind [`Readable::params`] after those values.
    pub fn filter(&self, column: &str, before: usize) -> String {
        match &self.sql {
            Some(sql) => format!(
                "{column} IN ({})",
                contract::shift(sql, self.dialect, before)
            ),
            None => "1 = 0".to_string(),
        }
    }

    pub fn params(&self) -> &[Param] {
        &self.params
    }
}

impl App {
    /// The records of each of `models` that `who` may read, in each of
    /// `tenants` (`None`: outside any tenant), as one subquery of ids. A
    /// tenant or caller that is not active, or a caller not registered,
    /// adds nothing.
    pub async fn readable_in(
        &self,
        tx: &mut DbTransaction<'_>,
        who: Who,
        tenants: &[Option<Uuid>],
        models: &[&str],
    ) -> Result<Readable, ListError> {
        let dialect = crate::dialect(tx.kind());
        let ctxs = crate::contexts(tx, self.schema(), who, tenants).await?;
        let plan = contract::ids_plan(self.schema(), models, &READ, &ctxs, dialect)
            .map_err(ListError::Plan)?;
        let params = match &plan {
            Some(plan) => params(&plan.binds, tx.kind())?,
            None => Vec::new(),
        };
        Ok(Readable {
            dialect,
            sql: plan.map(|p| p.sql),
            params,
        })
    }

    /// The ones of `tenants`, by their record of `model`, that `who` may do
    /// `action` on: one query, however many there are.
    pub async fn tenants_allowing(
        &self,
        tx: &mut DbTransaction<'_>,
        who: Who,
        tenants: &[Option<Uuid>],
        model: &str,
        action: &str,
    ) -> Result<Vec<Uuid>, ListError> {
        let target = self.target(model, action)?;
        let dialect = crate::dialect(tx.kind());
        let ctxs = crate::contexts(tx, self.schema(), who, tenants).await?;
        let plan = contract::ids_plan(self.schema(), &[model], &target, &ctxs, dialect)
            .map_err(ListError::Plan)?;
        let Some(plan) = plan else {
            return Ok(Vec::new());
        };
        let rows = crate::run(tx, &plan, "tenants_allowing").await?;
        Ok(rows
            .iter()
            .filter_map(|r| r.get("id")?.as_str()?.parse().ok())
            .collect())
    }
}
