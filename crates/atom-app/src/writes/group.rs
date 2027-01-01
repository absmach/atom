//! Several writes in one transaction: all of them last, or none. Each is
//! checked as if it came alone, after those before it.

use std::collections::BTreeSet;

use atom_core::db::{Database, DbTransaction};
use proton_core::schema::{FieldType, Model, Scalar};
use proton_core::write::Values;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};
use uuid::Uuid;

use super::keys;
use super::plans::{retried, Record};
use crate::jobs::{self, Cause, Taken};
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

/// One write of a group. A value of `values` may be `{"created": 0}` too, and
/// in an update `{"add": -1}`: to add to the number the record holds.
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

/// Writes to make in one transaction.
pub struct Group<'a> {
    pub tenant: Option<Uuid>,
    /// The caller's own name for them. Sent again under it, they are not made
    /// again.
    pub retry_key: Option<&'a str>,
    /// The job of a server of the app's own that they are made for.
    pub job: Option<&'a Taken>,
    pub writes: &'a [Write],
}

/// A group that was made: the id of the record of each write, and the
/// transaction it is in. `None` when it was made before, under its key.
pub struct Written {
    pub ids: Vec<Uuid>,
    /// They started a job that can run as soon as this is committed.
    pub starts: bool,
    pub tx: Option<DbTransaction<'static>>,
}

/// Whether field `name` of `model` holds JSON.
fn json(model: Option<&Model>, name: &str) -> bool {
    let field = model.and_then(|m| m.fields.get(name));
    let scalar = Scalar::Json;
    field.is_some_and(|f| f.ty == FieldType::Scalar { scalar })
}

/// The records written so far, and whether each was created.
#[derive(Default)]
pub(crate) struct Made(Vec<(Uuid, bool)>);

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

    fn values(
        &self,
        model: Option<&Model>,
        values: &Map<String, Json>,
    ) -> Result<(Values, BTreeSet<String>), ListError> {
        let mut known = values.clone();
        for (name, value) in &mut known {
            if json(model, name) {
                // Whatever it is, and as it is read: `{"add": 1}` too.
                if !value.is_null() {
                    *value = value.to_string().into();
                }
            } else if let (true, Ok(named)) = (value.is_object(), Named::deserialize(&*value)) {
                *value = self.id(named)?.to_string().into();
            }
        }
        super::values(&known)
    }
}

impl App {
    /// Make the writes of `group` in order, in one transaction. When others
    /// changed the same records first, all are tried again.
    pub async fn write(
        &self,
        db: &Database,
        caller: impl Into<crate::Who>,
        group: Group<'_>,
    ) -> Result<Result<Written, Unmade>, ListError> {
        let (caller, tenant, writes) = (caller.into(), group.tenant, group.writes);
        let named = (group.retry_key).map(|key| (key, keys::request(tenant, writes)));
        let owner = keys::owner(caller.caller, group.job);
        let at = std::sync::atomic::AtomicUsize::new(0);
        let last = std::sync::atomic::Ordering::Relaxed;
        let done = retried(|| async {
            let mut tx = db.write_snapshot().await?;
            let ctx = crate::context(&mut tx, self.schema(), caller, tenant).await?;
            if let Some((key, request)) = &named {
                if let Some(ids) = keys::begin(&mut tx, owner, key, request).await? {
                    let may = self.may_ask_again(&ctx, writes, &ids);
                    let starts = false;
                    return Ok(may.then_some(Written {
                        ids,
                        starts,
                        tx: None,
                    }));
                }
            }
            let mut made = Made(Vec::with_capacity(writes.len()));
            for (n, write) in writes.iter().enumerate() {
                at.store(n, last);
                match self.one(&mut tx, &ctx, &made, write).await? {
                    Some(id) => made.0.push((id, write.is_create())),
                    None => return Ok(None),
                }
            }
            let ids: Vec<Uuid> = made.0.into_iter().map(|(id, _)| id).collect();
            if let Some((key, _)) = &named {
                keys::keep(&mut tx, owner, key, &ids).await?;
            }
            if let Some(job) = group.job {
                if !jobs::holds(&mut tx, job).await? {
                    return Err(ListError::Lost);
                }
            }
            let created = (writes.iter().zip(&ids))
                .filter(|(write, _)| write.is_create() && !self.jobs().is_empty())
                .map(|(write, id)| (format!("{}.create", write.model()), *id));
            let cause = Cause {
                tenant,
                caller: caller.caller,
                job: group.job,
                wrote: true,
            };
            let starts = self.following(created);
            let starts = self.start(&mut tx, &cause, starts).await?;
            Ok(Some(Written {
                ids,
                starts,
                tx: Some(tx),
            }))
        })
        .await;
        let at = at.load(last);
        match done {
            Ok(Some(done)) => Ok(Ok(done)),
            Ok(None) => Ok(Err(Unmade { at, why: None })),
            // Of the caller, not of a write.
            Err(
                e @ (ListError::UnknownCaller
                | ListError::Inactive
                | ListError::Outsider
                | ListError::KeyUsed
                | ListError::Lost),
            ) => Err(e),
            Err(e) => Ok(Err(Unmade { at, why: Some(e) })),
        }
    }

    /// The id of the record of `write`, when it was made.
    pub(crate) async fn one(
        &self,
        tx: &mut DbTransaction<'_>,
        ctx: &proton_core::contract::AccessContext,
        made: &Made,
        write: &Write,
    ) -> Result<Option<Uuid>, ListError> {
        let record = |model, id, expected: &Option<i64>| -> Result<Record<'_>, ListError> {
            Ok(Record {
                model,
                id: made.id(id)?,
                expected: *expected,
            })
        };
        let (id, done) = match write {
            Write::Create { model, values } => {
                let (values, added) = made.values(self.schema().models.get(model), values)?;
                if let Some(field) = added.first() {
                    let says = format!("`{field}`: a new record has nothing to add to");
                    return Err(ListError::Plan(says));
                }
                return self.create_in(tx, ctx, model, &values).await;
            }
            Write::Update {
                model,
                id,
                expected_revision,
                values,
            } => {
                let of = record(model, *id, expected_revision)?;
                let (values, added) = made.values(self.schema().models.get(model), values)?;
                let done = self.update_in(tx, ctx, of, &values, &added);
                (of.id, done.await?)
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
