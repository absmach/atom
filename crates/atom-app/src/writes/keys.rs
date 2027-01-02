//! Retry keys: a caller names a group of writes, and may send it again under
//! that name when the answer was lost. It is made once.

use atom_core::db::{on_pool, on_tx, At, Database, DbTransaction};
use chrono::{DateTime, Utc};
use proton_core::contract::AccessContext;
use proton_core::list::Value;
use proton_core::policy::{Action, Target};
use serde::{de::DeserializeOwned, Serialize};
use uuid::Uuid;

use super::group::Write;
use crate::jobs::Taken;
use crate::{App, ListError};

/// The longest key taken.
const LONGEST: usize = 200;

/// Whether `key` can be one.
pub(crate) fn check(key: &str) -> Result<(), ListError> {
    match key.len() {
        1..=LONGEST => Ok(()),
        _ => Err(ListError::Plan(format!(
            "`retry_key` has 1 to {LONGEST} characters"
        ))),
    }
}

/// Whose a key is: that of who sends it, or of the run of the `job` it is sent
/// for. The next server that has the job may sign in as another, and does the
/// same. The keys of a run are kept as long as it can be tried again.
pub(crate) fn owner(caller: Uuid, job: Option<&Taken>) -> Uuid {
    job.map_or(caller, |job| job.run)
}

/// Name the group `request` of `owner` by `key`, in the transaction that
/// makes it: `None` to go on and make it, or what the same group answered with
/// when it was made. Another one under way with this key is waited for.
pub(crate) async fn begin<T: DeserializeOwned>(
    tx: &mut DbTransaction<'_>,
    owner: Uuid,
    key: &str,
    request: &str,
) -> Result<Option<Vec<T>>, ListError> {
    check(key)?;
    let new = on_tx!(&mut *tx, |conn| sqlx::query(
        "INSERT INTO write_keys (owner_id, key, request) VALUES ($1, $2, $3)
         ON CONFLICT DO NOTHING"
    )
    .bind(owner)
    .bind(key)
    .bind(request)
    .execute(conn)
    .await
    .map(|done| done.rows_affected() == 1))?;
    if new {
        return Ok(None);
    }
    let made = on_tx!(tx, |conn| sqlx::query_as(MADE)
        .bind(owner)
        .bind(key)
        .fetch_one(conn)
        .await)?;
    answered(made, request).map(Some)
}

const MADE: &str = "SELECT request, records FROM write_keys WHERE owner_id = $1 AND key = $2";

/// What the same `request` was answered with, if `made` is that.
fn answered<T: DeserializeOwned>(
    (made, records): (String, String),
    request: &str,
) -> Result<Vec<T>, ListError> {
    match made == request {
        true => Ok(serde_json::from_str(&records).unwrap_or_default()),
        false => Err(ListError::KeyUsed),
    }
}

/// What a key stands for when a call that no transaction makes asks for it.
#[derive(Debug)]
pub enum Begun<T> {
    /// It is this call's from now on.
    New,
    /// The same call ended well before, with this.
    Answered(T),
    /// The same call is under way.
    UnderWay,
}

/// What is kept of a call until it is answered.
const NOTHING: &str = "[]";

/// Take `key` for the call `request`, which no transaction makes, before it
/// does anything. One that began before `over` has stopped half way.
pub(crate) async fn take<T: DeserializeOwned>(
    db: &Database,
    owner: Uuid,
    key: &str,
    request: &str,
    over: At,
) -> Result<Begun<T>, ListError> {
    check(key)?;
    let new = on_pool!(db, |pool| sqlx::query(
        "INSERT INTO write_keys (owner_id, key, request, created_at) VALUES ($1, $2, $3, $4)
         ON CONFLICT (owner_id, key) DO UPDATE SET created_at = excluded.created_at
         WHERE write_keys.request = excluded.request AND write_keys.records = $5
           AND write_keys.created_at < $6"
    )
    .bind(owner)
    .bind(key)
    .bind(request)
    .bind(At(Utc::now()))
    .bind(NOTHING)
    .bind(over)
    .execute(pool)
    .await
    .map(|done| done.rows_affected() == 1))?;
    if new {
        return Ok(Begun::New);
    }
    // None, when the other ended just now without an answer.
    Ok(asked(db, owner, key, request, over)
        .await?
        .unwrap_or(Begun::UnderWay))
}

/// What became of the call `request` under `key`, if it was made: [`take`]
/// without making it.
pub(crate) async fn asked<T: DeserializeOwned>(
    db: &Database,
    owner: Uuid,
    key: &str,
    request: &str,
    over: At,
) -> Result<Option<Begun<T>>, ListError> {
    let made: Option<(String, String, DateTime<Utc>)> = on_pool!(db, |pool| sqlx::query_as(
        "SELECT request, records, created_at FROM write_keys WHERE owner_id = $1 AND key = $2"
    )
    .bind(owner)
    .bind(key)
    .fetch_optional(pool)
    .await)?;
    let Some((made, records, began)) = made else {
        return Ok(None);
    };
    // Another request first: that is refused, also where this one stopped.
    let all = answered::<T>((made, records), request)?;
    Ok(match all.into_iter().next() {
        Some(answer) => Some(Begun::Answered(answer)),
        None => (began >= over.0).then_some(Begun::UnderWay),
    })
}

/// Give back a key that [`take`] took: nothing was answered.
pub(crate) async fn free(
    db: &Database,
    owner: Uuid,
    key: &str,
    request: &str,
) -> Result<(), sqlx::Error> {
    on_pool!(db, |pool| sqlx::query(
        "DELETE FROM write_keys
         WHERE owner_id = $1 AND key = $2 AND request = $3 AND records = $4"
    )
    .bind(owner)
    .bind(key)
    .bind(request)
    .bind(NOTHING)
    .execute(pool)
    .await
    .map(drop))
}

/// Keep what the group answered with, for who asks again: the ids of the
/// records it wrote, or the one result of an operation.
pub(crate) async fn keep<T: Serialize>(
    tx: &mut DbTransaction<'_>,
    owner: Uuid,
    key: &str,
    answer: &[T],
) -> Result<(), ListError> {
    let records = serde_json::to_string(answer).expect("ids and JSON serialize");
    on_tx!(tx, |conn| sqlx::query(
        "UPDATE write_keys SET records = $3 WHERE owner_id = $1 AND key = $2"
    )
    .bind(owner)
    .bind(key)
    .bind(records)
    .execute(conn)
    .await
    .map(drop))?;
    Ok(())
}

/// The digest of what is asked, however its fields are ordered.
pub(super) fn request(tenant: Option<Uuid>, writes: &[Write]) -> String {
    digest(serde_json::json!([tenant, writes]))
}

/// The digest of `asked`, however its fields are ordered.
pub(crate) fn digest(mut asked: serde_json::Value) -> String {
    asked.sort_all_objects();
    let digest = ring::digest::digest(&ring::digest::SHA256, asked.to_string().as_bytes());
    digest.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

impl App {
    /// Whether the tenant still admits the caller, and its token still allows
    /// what `writes` do to the records they were made to, `ids`: else they
    /// are not told what they once wrote.
    pub(super) fn may_ask_again(
        &self,
        ctx: &AccessContext,
        writes: &[Write],
        ids: &[Uuid],
    ) -> bool {
        writes.len() == ids.len()
            && writes.iter().zip(ids).all(|(write, id)| {
                let action = Target::Action(match write {
                    Write::Create { .. } => Action::Create,
                    Write::Update { .. } | Write::Members { .. } => Action::Update,
                    Write::Delete { .. } => Action::Delete,
                });
                self.admit(ctx, write.model()).is_ok()
                    && ctx.covers(write.model(), &action, &Value::Text(id.to_string()))
            })
    }
}
