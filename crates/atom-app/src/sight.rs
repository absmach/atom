//! The app's tables as one caller reads them, for SQL that is to see no more
//! than the caller does.

use atom_core::db::{Database, DbTransaction};
use proton_core::access::{self, Access};
use proton_core::explore::{self, Sight};
use proton_core::list::Value;
use uuid::Uuid;

use crate::{App, ListError, Who};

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
        explore::sights(self.schema(), &ctx, crate::dialect(db.kind())).map_err(ListError::Plan)
    }
    /// What `who` may do in `tenant` with record `id` of `model`, and why,
    /// by the rules [`App::explain`] goes by.
    pub async fn access(
        &self,
        db: &Database,
        who: Who,
        tenant: Option<Uuid>,
        model: &str,
        id: Uuid,
    ) -> Result<Access, ListError> {
        let mut tx = db.read_snapshot().await?;
        let ctx = crate::context(&mut tx, self.schema(), who, tenant).await?;
        let id = id.to_string();
        let survey = access::survey(self.schema(), model, &id, &ctx, crate::dialect(db.kind()))
            .map_err(ListError::Plan)?;
        let (sql, columns) = (&survey.sql, survey.columns());
        let held = match &mut tx {
            DbTransaction::Postgres(tx) => crate::postgres::survey(tx, sql, columns).await?,
            DbTransaction::Sqlite(tx, _) => crate::sqlite::survey(tx, sql, columns).await?,
        };
        Ok(survey.answer(held))
    }

    /// [`Self::access`] of `subject`, for another who asks: without the steps
    /// of the rules. A subject that is unknown or not active, or may not read
    /// the record, is allowed nothing.
    pub async fn access_of(
        &self,
        db: &Database,
        subject: Uuid,
        tenant: Option<Uuid>,
        model: &str,
        id: Uuid,
    ) -> Result<Access, ListError> {
        match self.access(db, subject.into(), tenant, model, id).await {
            Ok(access) if access.readable() => Ok(access.without_steps()),
            Ok(_) | Err(ListError::UnknownCaller | ListError::Inactive) => {
                access::nothing(self.schema(), model).map_err(ListError::Plan)
            }
            Err(e) => Err(e),
        }
    }

    /// Who is in set `field` of record `id` of `model`, by id, `limit` at
    /// most, after `after`. `None` when `who` may not read the record or the
    /// field, or there is no such record.
    #[allow(clippy::too_many_arguments)]
    pub async fn members(
        &self,
        db: &Database,
        who: Who,
        tenant: Option<Uuid>,
        model: &str,
        id: Uuid,
        field: &str,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<Option<Vec<Uuid>>, ListError> {
        let mut tx = db.read_snapshot().await?;
        let ctx = crate::context(&mut tx, self.schema(), who, tenant).await?;
        let text = |u: Uuid| Value::Text(u.to_string());
        let plan = proton_core::contract::members_plan(
            self.schema(),
            model,
            &text(id),
            field,
            &ctx,
            after.map(text).as_ref(),
            limit,
            crate::dialect(db.kind()),
        )
        .map_err(ListError::Plan)?;
        let rows = crate::run(&mut tx, &plan, "members_sql").await?;
        if rows.is_empty() {
            return Ok(None);
        }
        let ids = rows
            .iter()
            .filter_map(|r| r.get("id")?.as_str()?.parse().ok());
        Ok(Some(ids.collect()))
    }
}
