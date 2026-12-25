//! Several writes in one transaction: all of them last, or none. Each is
//! checked as if it came alone, after those before it.

use atom_core::db::{Database, DbTransaction};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};
use uuid::Uuid;

use super::plans::{retried, Record};
use crate::{App, ListError};

/// The most writes one group takes.
pub const MAX_WRITES: usize = 100;

/// A record a write names: by its id, or as the one that an earlier write of
/// the group created, counted from 0.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Named {
    Id(Uuid),
    Created { created: usize },
}

/// One write of a group. A value of `values` may be `{"created": 0}` too.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Write {
    Create {
        model: String,
        values: Map<String, Json>,
    },
    Update {
        model: String,
        id: Named,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<i64>,
        values: Map<String, Json>,
    },
    Delete {
        model: String,
        id: Named,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<i64>,
    },
    Members {
        model: String,
        id: Named,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<i64>,
        field: String,
        member: Named,
        #[serde(default)]
        remove: bool,
    },
}

impl Write {
    pub fn model(&self) -> &str {
        match self {
            Self::Create { model, .. }
            | Self::Update { model, .. }
            | Self::Delete { model, .. }
            | Self::Members { model, .. } => model,
        }
    }

    pub fn is_create(&self) -> bool {
        matches!(self, Self::Create { .. })
    }
}

/// The write of a group that was not made, counted from 0, and why: `None`
/// where the caller's rules refused it. Nothing of the group is made.
#[derive(Debug)]
pub struct Unmade {
    pub at: usize,
    pub why: Option<ListError>,
}

/// The records written so far: `Some` for one that was created.
struct Made(Vec<(Uuid, bool)>);

impl Made {
    fn id(&self, named: Named) -> Result<Uuid, ListError> {
        match named {
            Named::Id(id) => Ok(id),
            Named::Created { created } => match self.0.get(created) {
                Some((id, true)) => Ok(*id),
                _ => Err(ListError::Plan(format!(
                    "`created` names write {created}, which is not an earlier create"
                ))),
            },
        }
    }

    fn values(&self, values: &Map<String, Json>) -> Result<proton_core::write::Values, ListError> {
        let mut known = values.clone();
        for value in known.values_mut().filter(|v| v.is_object()) {
            if let Ok(named) = Named::deserialize(&*value) {
                *value = self.id(named)?.to_string().into();
            }
        }
        super::values(&known)
    }
}

impl App {
    /// Make `writes` in order, in one transaction; the id of the record of
    /// each. When others changed the same records first, all are tried again.
    pub async fn write(
        &self,
        db: &Database,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        writes: &[Write],
    ) -> Result<Result<(Vec<Uuid>, DbTransaction<'static>), Unmade>, ListError> {
        let caller = caller.into();
        let at = std::sync::atomic::AtomicUsize::new(0);
        let last = std::sync::atomic::Ordering::Relaxed;
        let done = retried(|| async {
            let mut tx = db.write_snapshot().await?;
            let ctx = crate::context(&mut tx, self.schema(), caller, tenant).await?;
            let mut made = Made(Vec::with_capacity(writes.len()));
            for (n, write) in writes.iter().enumerate() {
                at.store(n, last);
                match self.one(&mut tx, &ctx, tenant, &made, write).await? {
                    Some(id) => made.0.push((id, write.is_create())),
                    None => return Ok(None),
                }
            }
            let ids = made.0.into_iter().map(|(id, _)| id).collect();
            Ok(Some((ids, tx)))
        })
        .await;
        let at = at.load(last);
        match done {
            Ok(Some(done)) => Ok(Ok(done)),
            Ok(None) => Ok(Err(Unmade { at, why: None })),
            // Of the caller, not of a write.
            Err(e @ (ListError::UnknownCaller | ListError::Inactive | ListError::Outsider)) => {
                Err(e)
            }
            Err(e) => Ok(Err(Unmade { at, why: Some(e) })),
        }
    }

    /// The id of the record of `write`, when it was made.
    async fn one(
        &self,
        tx: &mut DbTransaction<'_>,
        ctx: &proton_core::contract::AccessContext,
        tenant: Option<Uuid>,
        made: &Made,
        write: &Write,
    ) -> Result<Option<Uuid>, ListError> {
        let record = |model, id, expected: &Option<i64>| -> Result<Record<'_>, ListError> {
            Ok(Record {
                tenant,
                model,
                id: made.id(id)?,
                expected: *expected,
            })
        };
        let (id, done) = match write {
            Write::Create { model, values } => {
                let values = made.values(values)?;
                return self.create_in(tx, ctx, model, &values).await;
            }
            Write::Update {
                model,
                id,
                expected_revision,
                values,
            } => {
                let of = record(model, *id, expected_revision)?;
                let values = made.values(values)?;
                (of.id, self.update_in(tx, ctx, of, &values).await?)
            }
            Write::Delete {
                model,
                id,
                expected_revision,
            } => {
                let of = record(model, *id, expected_revision)?;
                (of.id, self.delete_in(tx, ctx, of).await?)
            }
            Write::Members {
                model,
                id,
                expected_revision,
                field,
                member,
                remove,
            } => {
                let of = record(model, *id, expected_revision)?;
                let member = made.id(*member)?;
                let done = self.member_in(tx, ctx, of, field, member, !remove);
                (of.id, done.await?)
            }
        };
        Ok(done.then_some(id))
    }
}
