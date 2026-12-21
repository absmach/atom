//! The app's tables as one caller reads them, for SQL that is to see no more
//! than the caller does.

use atom_core::db::{Database, DbTransaction};
use proton_core::access::{self, Access};
use proton_core::explore::{self, Sight};
use sqlx::Row as _;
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
        // The values are in it, so it is not one to keep prepared.

        let all = 0..survey.columns();
        let held = match &mut tx {
            DbTransaction::Postgres(tx) => {
                let ask = sqlx::query(&survey.sql).persistent(false);
                let row = ask.fetch_one(&mut **tx).await?;
                all.map(|i| Ok(row.try_get::<i32, _>(i)? == 1))
                    .collect::<Result<_, sqlx::Error>>()?
            }
            DbTransaction::Sqlite(tx) => {
                let ask = sqlx::query(&survey.sql).persistent(false);
                let row = ask.fetch_one(&mut **tx).await?;
                all.map(|i| Ok(row.try_get::<i64, _>(i)? == 1))
                    .collect::<Result<_, sqlx::Error>>()?
            }
        };
        Ok(survey.answer(held))
    }
}
