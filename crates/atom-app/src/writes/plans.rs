//! Checks and writes, on the database Atom runs on.
//!
//! A write that was made comes back as the transaction it is in, for the
//! caller to commit with what must go with it (its event). Dropped, it is
//! undone.

use std::collections::{hash_map::Entry, BTreeMap, HashMap};
use std::future::Future;

use atom_core::{db::DbTransaction, error::is_write_conflict};
use proton_core::contract::AccessContext;
use proton_core::list::Value;
use proton_core::policy::Target;
use proton_core::write::{Changing, Values};
use uuid::Uuid;

use crate::{App, ListError};

/// How often a write is tried when others change the same record first.
const ATTEMPTS: usize = 10;

/// Whose turn it is to try again.
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Run `write`, again when PostgreSQL undid it for another write of the same
/// rows. Each run takes a new snapshot, so the caller's roles and the rules
/// are read again on what the other write left. When one of many who wait for
/// a row goes on, PostgreSQL undoes all the others: they try again one at a
/// time, or most would be undone until they give up.
pub(super) async fn retried<T, F>(write: impl Fn() -> F) -> Result<T, ListError>
where
    F: Future<Output = Result<T, ListError>>,
{
    let undone =
        |done: &Result<T, _>| matches!(done, Err(ListError::Database(e)) if is_write_conflict(e));
    let mut done = write().await;
    if undone(&done) {
        let _turn = TURN.lock().await;
        for _ in 1..ATTEMPTS {
            done = write().await;
            if !undone(&done) {
                break;
            }
        }
    }
    done
}

/// The record a write is for, as the caller names it.
#[derive(Clone, Copy)]
pub struct Record<'a> {
    pub tenant: Option<Uuid>,
    pub model: &'a str,
    pub id: Uuid,
    /// The revision the caller read, for a model that keeps one.
    pub expected: Option<i64>,
}

/// One question of [`App::check_each`]: may `who` do `action` on record `id`
/// of `model` in `tenant`, in a request with the attributes of `context`?
pub struct Question<'a> {
    pub who: crate::Who,
    pub tenant: Option<Uuid>,
    pub model: &'a str,
    pub id: Uuid,
    pub action: &'a str,
    pub context: BTreeMap<String, String>,
}

impl App {
    /// What a write that changed nothing is answered: [`ListError::Moved`] or
    /// [`ListError::Set`] when the caller may make it, but others came first.
    async fn refused(
        &self,
        tx: &mut DbTransaction<'_>,
        of: Record<'_>,
        what: Changing<'_>,
        ctx: &AccessContext,
    ) -> Result<bool, ListError> {
        let id = Value::Text(of.id.to_string());
        let d = crate::dialect(tx.kind());
        let plan =
            proton_core::write::lost_plan(self.schema(), of.model, &id, &what, of.expected, ctx, d);
        let Some(plan) = plan.map_err(ListError::Plan)? else {
            return Ok(false);
        };
        let rows = crate::run(tx, &plan, "lost_sql").await?;
        let Some(row) = rows.first() else {
            return Ok(false);
        };
        Err(match row.get("held").and_then(serde_json::Value::as_str) {
            Some(field) => ListError::Set(field.into()),
            None => ListError::Moved(row.get("revision").and_then(serde_json::Value::as_i64)),
        })
    }

    /// Wait for others who write a record that may overlap with this one, for
    /// a model that lets none (see [`proton_core::write::queue_plan`]).
    async fn queue(
        &self,
        tx: &mut DbTransaction<'_>,
        model: &str,
        id: Option<&Value>,
        values: &Values,
        ctx: &AccessContext,
    ) -> Result<(), ListError> {
        let d = crate::dialect(tx.kind());
        let plan = proton_core::write::queue_plan(self.schema(), model, id, values, ctx, d);
        if let Some(plan) = plan.map_err(ListError::Plan)? {
            crate::run(tx, &plan, "queue_sql").await?;
        }
        Ok(())
    }

    /// Whether the plan wrote anything.
    async fn written(
        stage: &'static str,
        tx: &mut DbTransaction<'_>,
        plan: Result<proton_core::contract::Plan, String>,
    ) -> Result<bool, ListError> {
        let plan = plan.map_err(ListError::Plan)?;
        Ok(!crate::run(tx, &plan, stage).await?.is_empty())
    }

    /// Whether `caller` may do `action` on record `id` of `model` in `tenant`.
    pub async fn check(
        &self,
        db: &atom_core::db::Database,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        model: &str,
        id: Uuid,
        action: &str,
    ) -> Result<bool, ListError> {
        self.check_in_context(db, caller, tenant, model, id, action, Default::default())
            .await
    }

    /// [`App::check`], with the request attributes the app declares on its
    /// action (a broker topic's `subtopic` on `publish`).
    #[allow(clippy::too_many_arguments)]
    pub async fn check_in_context(
        &self,
        db: &atom_core::db::Database,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        model: &str,
        id: Uuid,
        action: &str,
        context: BTreeMap<String, String>,
    ) -> Result<bool, ListError> {
        let mut tx = db.read_snapshot().await?;
        self.check_in(&mut tx, caller.into(), tenant, model, id, action, context)
            .await
    }

    /// Check inside the transaction that will consume the decision.
    #[allow(clippy::too_many_arguments)]
    pub async fn check_in(
        &self,
        tx: &mut DbTransaction<'_>,
        caller: crate::Who,
        tenant: Option<Uuid>,
        model: &str,
        id: Uuid,
        action: &str,
        context: BTreeMap<String, String>,
    ) -> Result<bool, ListError> {
        let target = self.target(model, action)?;
        let mut ctx = crate::context(tx, self.schema(), caller, tenant).await?;
        ctx.context = context;
        self.holds(tx, &ctx, model, id, &target).await
    }

    /// [`Self::check`] for several questions, answered in order and all about
    /// one moment. What a caller holds in a tenant is read once. One that is
    /// unknown or not active is allowed nothing.
    pub async fn check_each(
        &self,
        db: &atom_core::db::Database,
        asked: Vec<Question<'_>>,
    ) -> Result<Vec<bool>, ListError> {
        let mut tx = db.read_snapshot().await?;
        let mut contexts = HashMap::new();
        let mut answers = Vec::with_capacity(asked.len());
        for of in asked {
            let target = self.target(of.model, of.action)?;
            let ctx = match contexts.entry((of.who, of.tenant)) {
                Entry::Occupied(known) => known.into_mut(),
                Entry::Vacant(new) => {
                    match crate::context(&mut tx, self.schema(), of.who, of.tenant).await {
                        Ok(ctx) => new.insert(Some(ctx)),
                        Err(ListError::UnknownCaller | ListError::Inactive) => new.insert(None),
                        Err(e) => return Err(e),
                    }
                }
            };
            answers.push(match ctx {
                Some(ctx) => {
                    ctx.context = of.context;
                    self.holds(&mut tx, ctx, of.model, of.id, &target).await?
                }
                None => false,
            });
        }
        Ok(answers)
    }

    /// Whether the rule for `target` holds on record `id` of `model`.
    async fn holds(
        &self,
        tx: &mut DbTransaction<'_>,
        ctx: &AccessContext,
        model: &str,
        id: Uuid,
        target: &Target,
    ) -> Result<bool, ListError> {
        let plan = proton_core::contract::check_target_plan(
            self.schema(),
            model,
            &Value::Text(id.to_string()),
            target,
            ctx,
            crate::dialect(tx.kind()),
        )
        .map_err(ListError::Plan)?;
        Ok(!crate::run(tx, &plan, "check_sql").await?.is_empty())
    }

    /// The ids of the records of `model` that `caller` may do `action` on in
    /// `tenant`, among those it may read: in order, after `after`, `limit` at
    /// most. Fewer than `limit` are the last.
    #[allow(clippy::too_many_arguments)]
    pub async fn allowed_ids(
        &self,
        db: &atom_core::db::Database,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        model: &str,
        action: &str,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<Vec<Uuid>, ListError> {
        let target = self.target(model, action)?;
        let mut tx = db.read_snapshot().await?;
        let ctx = crate::context(&mut tx, self.schema(), caller.into(), tenant).await?;
        let plan = proton_core::contract::allowed_plan(
            self.schema(),
            model,
            &target,
            &ctx,
            after.map(|id| Value::Text(id.to_string())).as_ref(),
            limit,
            crate::dialect(db.kind()),
        )
        .map_err(ListError::Plan)?;
        let rows = crate::run(&mut tx, &plan, "allowed_ids_sql").await?;
        Ok(rows
            .iter()
            .filter_map(|r| r.get("id")?.as_str()?.parse().ok())
            .collect())
    }

    /// Create a record of `model`; its id when the caller's rules allow it.
    pub async fn create(
        &self,
        db: &atom_core::db::Database,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        model: &str,
        values: &Values,
    ) -> Result<Option<(Uuid, DbTransaction<'static>)>, ListError> {
        let mut tx = db.write_snapshot().await?;
        let ctx = crate::context(&mut tx, self.schema(), caller.into(), tenant).await?;
        let id = self.create_in(&mut tx, &ctx, model, values).await?;
        Ok(id.map(|id| (id, tx)))
    }

    pub(super) async fn create_in(
        &self,
        tx: &mut DbTransaction<'_>,
        ctx: &AccessContext,
        model: &str,
        values: &Values,
    ) -> Result<Option<Uuid>, ListError> {
        let (s, d) = (self.schema(), crate::dialect(tx.kind()));
        let plan = proton_core::write::create_plan(s, model, values, ctx, d);
        let plan = plan.map_err(ListError::Plan)?;
        self.queue(tx, model, None, values, ctx).await?;
        let rows = crate::run_returning_id(tx, &plan)
            .await
            .map_err(|e| self.refused_value(model, values, e))?;
        Ok(rows.into_iter().next())
    }

    /// Update a record with `values`, where allowed: the
    /// update rule holds on the record before the change and after it, as
    /// Proton's row-level security has it (`USING … WITH CHECK`). So does the
    /// rule of each field that moves it into another record. A change the
    /// rules would not allow on the result is undone.
    pub async fn update(
        &self,
        db: &atom_core::db::Database,
        caller: impl Into<crate::Who>,
        of: Record<'_>,
        values: &Values,
    ) -> Result<Option<DbTransaction<'static>>, ListError> {
        let caller = caller.into();
        retried(|| async move {
            let mut tx = db.write_snapshot().await?;
            let ctx = crate::context(&mut tx, self.schema(), caller, of.tenant).await?;
            // Dropped, the transaction is undone.
            let made = self.update_in(&mut tx, &ctx, of, values).await?;
            Ok(made.then_some(tx))
        })
        .await
    }

    pub(super) async fn update_in(
        &self,
        tx: &mut DbTransaction<'_>,
        ctx: &AccessContext,
        of: Record<'_>,
        values: &Values,
    ) -> Result<bool, ListError> {
        use proton_core::write::{update_plan, update_result_plan};
        let refused = |e| self.refused_value(of.model, values, e);
        let id = Value::Text(of.id.to_string());
        let (s, d) = (self.schema(), crate::dialect(tx.kind()));
        let plan =
            update_plan(s, of.model, &id, values, of.expected, ctx, d).map_err(ListError::Plan)?;
        self.queue(tx, of.model, Some(&id), values, ctx).await?;
        let made = Self::written("update_sql", tx, Ok(plan)).await;
        if !made.map_err(refused)? {
            let what = Changing::Fields(values);
            return self.refused(tx, of, what, ctx).await;
        }
        let after = update_result_plan(s, of.model, &id, values, ctx, d);
        Self::written("update_check_sql", tx, after).await
    }

    /// Delete a record, where allowed, with the grants on it
    /// and, when it is a group of callers, those made to it; and so for the
    /// records the database deletes with it.
    pub async fn delete(
        &self,
        db: &atom_core::db::Database,
        caller: impl Into<crate::Who>,
        of: Record<'_>,
    ) -> Result<Option<DbTransaction<'static>>, ListError> {
        let caller = caller.into();
        retried(|| async move {
            let mut tx = db.write_snapshot().await?;
            let ctx = crate::context(&mut tx, self.schema(), caller, of.tenant).await?;
            Ok(self.delete_in(&mut tx, &ctx, of).await?.then_some(tx))
        })
        .await
    }

    pub(super) async fn delete_in(
        &self,
        tx: &mut DbTransaction<'_>,
        ctx: &AccessContext,
        of: Record<'_>,
    ) -> Result<bool, ListError> {
        let Record { model, id, .. } = of;
        let d = crate::dialect(tx.kind());
        let plan = proton_core::write::delete_plan(
            self.schema(),
            model,
            &Value::Text(id.to_string()),
            of.expected,
            ctx,
            d,
        )
        .map_err(ListError::Plan)?;
        // Only a cascade needs to discover rows before the guarded DELETE.
        let mut gone = if self.schema().cascades(model).is_empty() {
            Vec::new()
        } else {
            let check = proton_core::contract::check_plan(
                self.schema(),
                model,
                &Value::Text(id.to_string()),
                proton_core::policy::Action::Delete,
                ctx,
                d,
            )
            .map_err(ListError::Plan)?;
            if crate::run(tx, &check, "check_sql").await?.is_empty() {
                return Ok(false);
            }
            self.cascaded(tx, model, id).await?
        };
        if !Self::written("delete_sql", tx, Ok(plan)).await? {
            return self.refused(tx, of, Changing::Gone, ctx).await;
        }
        gone.push((model.to_string(), id));
        for (model, id) in gone {
            self.forget_grants(tx, &model, id).await?;
        }
        Ok(true)
    }

    /// Add `member` to set field `field` of a record, or remove it.
    /// Adding one it has is [`ListError::Member`], to whoever may add it.
    pub async fn member(
        &self,
        db: &atom_core::db::Database,
        caller: impl Into<crate::Who>,
        of: Record<'_>,
        field: &str,
        member: Uuid,
        add: bool,
    ) -> Result<Option<DbTransaction<'static>>, ListError> {
        let caller = caller.into();
        retried(|| async move {
            let mut tx = db.write_snapshot().await?;
            let ctx = crate::context(&mut tx, self.schema(), caller, of.tenant).await?;
            let made = self.member_in(&mut tx, &ctx, of, field, member, add);
            Ok(made.await?.then_some(tx))
        })
        .await
    }

    pub(super) async fn member_in(
        &self,
        tx: &mut DbTransaction<'_>,
        ctx: &AccessContext,
        of: Record<'_>,
        field: &str,
        member: Uuid,
        add: bool,
    ) -> Result<bool, ListError> {
        use proton_core::write::{count_plan, member_plan};
        let (s, d) = (self.schema(), crate::dialect(tx.kind()));
        let id = Value::Text(of.id.to_string());
        let member = Value::Text(member.to_string());
        let plan = |add| member_plan(s, of.model, &id, field, &member, add, ctx, d);
        // What changes nothing is dropped, and with it the count.
        let count = count_plan(s, of.model, &id, field, of.expected, ctx, d);
        if let Some(count) = count.map_err(ListError::Plan)? {
            if !Self::written("member_sql", tx, Ok(count)).await? {
                let what = Changing::Set(field);
                return self.refused(tx, of, what, ctx).await;
            }
        }
        let change = plan(add).map_err(ListError::Plan)?;
        if !crate::run(tx, &change, "member_sql").await?.is_empty() {
            return Ok(true);
        }
        // Not added: refused, or a member already. Removing it says which,
        // by the same rule; the transaction, dropped, undoes that.
        if add {
            let remove = plan(false).map_err(ListError::Plan)?;
            if !crate::run(tx, &remove, "member_sql").await?.is_empty() {
                return Err(ListError::Member);
            }
        }
        Ok(false)
    }

    /// Why `caller` may or may not do `action` on record `id`: the tenant
    /// guard, and every allow and deny of the rules that apply (the record's,
    /// and a field's own), each with whether it holds. Allowed is the guard,
    /// an allow of each rule, and no deny: what [`App::check_in_context`]
    /// answers with the same request attributes.
    #[allow(clippy::too_many_arguments)]
    pub async fn explain(
        &self,
        db: &atom_core::db::Database,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        model: &str,
        id: Uuid,
        action: &str,
        context: BTreeMap<String, String>,
    ) -> Result<serde_json::Value, ListError> {
        let caller: crate::Who = caller.into();
        let target = self.target(model, action)?;
        let mut tx = db.read_snapshot().await?;
        let mut ctx = crate::context(&mut tx, self.schema(), caller, tenant).await?;
        ctx.context = context;
        let plans = proton_core::contract::explain_plans(
            self.schema(),
            model,
            &Value::Text(id.to_string()),
            &target,
            &ctx,
            crate::dialect(db.kind()),
        )
        .map_err(ListError::Plan)?;
        let mut held = Vec::new();
        for step in &plans {
            held.push(
                !crate::run(&mut tx, &step.plan, "explain_sql")
                    .await?
                    .is_empty(),
            );
        }
        let allowed = proton_core::contract::verdict(plans.iter().zip(held.iter().copied()));
        let steps: Vec<_> = plans
            .iter()
            .zip(&held)
            .map(|(s, holds)| {
                serde_json::json!({ "kind": s.kind, "part": s.part, "rule": s.rule, "holds": holds })
            })
            .collect();
        Ok(serde_json::json!({ "allowed": allowed, "steps": steps }))
    }
}
