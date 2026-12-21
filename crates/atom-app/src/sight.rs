//! The app's tables as one caller reads them, for SQL that is to see no more
//! than the caller does.

use atom_core::db::Database;
use proton_core::access::{self, Survey};
use proton_core::explore::{self, Sight};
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
    /// The question what `who` may do in `tenant` with record `id` of
    /// `model`, by the rules [`App::explain`] goes by.
    pub async fn survey(
        &self,
        db: &Database,
        who: Who,
        tenant: Option<Uuid>,
        model: &str,
        id: &str,
    ) -> Result<Survey, ListError> {
        let mut tx = db.read_snapshot().await?;
        let ctx = crate::context(&mut tx, self.schema(), who, tenant).await?;
        access::survey(self.schema(), model, id, &ctx, crate::dialect(db.kind()))
            .map_err(ListError::Plan)
    }
}
