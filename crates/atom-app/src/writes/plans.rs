//! Checks and writes, on the database Atom runs on.
//!
//! A write that was made comes back as the transaction it is in, for the
//! caller to commit with what must go with it (its event). Dropped, it is
//! undone.

use std::future::Future;

use atom_core::{db::DbTransaction, error::is_write_conflict};
use proton_core::list::Value;
use proton_core::write::Values;
use uuid::Uuid;

use crate::{App, ListError};

/// How often a write is tried when others change the same record first.
const ATTEMPTS: usize = 3;

/// Run `write`, again when PostgreSQL undid it for another write of the same
/// rows. Each run takes a new snapshot, so the caller's roles and the rules
/// are read again on what the other write left.
async fn retried<T, F>(write: impl Fn() -> F) -> Result<T, ListError>
where
    F: Future<Output = Result<T, ListError>>,
{
    for _ in 1..ATTEMPTS {
        match write().await {
            Err(ListError::Database(e)) if is_write_conflict(&e) => {}
            done => return done,
        }
    }
    write().await
}

impl App {
    /// Return the authorized write transaction for the caller's outbox commit.
    async fn written(
        stage: &'static str,
        mut tx: DbTransaction<'static>,
        plan: Result<proton_core::contract::Plan, String>,
    ) -> Result<Option<DbTransaction<'static>>, ListError> {
        let plan = plan.map_err(ListError::Plan)?;
        let rows = crate::run(&mut tx, &plan, stage).await?;
        Ok((!rows.is_empty()).then_some(tx))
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
        context: std::collections::BTreeMap<String, String>,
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
        context: std::collections::BTreeMap<String, String>,
    ) -> Result<bool, ListError> {
        let target = self.target(model, action)?;
        let mut ctx = crate::context(tx, self.schema(), caller, tenant).await?;
        ctx.context = context;
        let plan = proton_core::contract::check_target_plan(
            self.schema(),
            model,
            &Value::Text(id.to_string()),
            &target,
            &ctx,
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
        let caller: crate::Who = caller.into();
        let mut tx = db.write_snapshot().await?;
        let ctx = crate::context(&mut tx, self.schema(), caller, tenant).await?;
        let plan = proton_core::write::create_plan(
            self.schema(),
            model,
            values,
            &ctx,
            crate::dialect(db.kind()),
        )
        .map_err(ListError::Plan)?;
        let rows = crate::run_returning_id(&mut tx, &plan)
            .await
            .map_err(|e| self.refused_value(model, values, e))?;
        Ok(rows.into_iter().next().map(|id| (id, tx)))
    }

    /// Update record `id` of `model` with `values`, where allowed: the
    /// update rule holds on the record before the change and after it, as
    /// Proton's row-level security has it (`USING … WITH CHECK`). So does the
    /// rule of each field that moves it into another record. A change the
    /// rules would not allow on the result is undone.
    pub async fn update(
        &self,
        db: &atom_core::db::Database,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        model: &str,
        id: Uuid,
        values: &Values,
    ) -> Result<Option<DbTransaction<'static>>, ListError> {
        let caller = caller.into();
        retried(|| self.update_once(db, caller, tenant, model, id, values))
            .await
            .map_err(|e| self.refused_value(model, values, e))
    }

    async fn update_once(
        &self,
        db: &atom_core::db::Database,
        caller: crate::Who,
        tenant: Option<Uuid>,
        model: &str,
        id: Uuid,
        values: &Values,
    ) -> Result<Option<DbTransaction<'static>>, ListError> {
        let mut tx = db.write_snapshot().await?;
        let ctx = crate::context(&mut tx, self.schema(), caller, tenant).await?;
        let id = Value::Text(id.to_string());
        let d = crate::dialect(db.kind());
        let plan =
            proton_core::write::update_plan(self.schema(), model, &id, values, None, &ctx, d);
        let Some(mut tx) = Self::written("update_sql", tx, plan).await? else {
            return Ok(None);
        };
        let after =
            proton_core::write::update_result_plan(self.schema(), model, &id, values, &ctx, d)
                .map_err(ListError::Plan)?;
        // Dropped, the transaction is undone.
        Ok((!crate::run(&mut tx, &after, "update_check_sql")
            .await?
            .is_empty())
        .then_some(tx))
    }

    /// Delete record `id` of `model`, where allowed, with the grants on it
    /// and, when it is a group of callers, those made to it; and so for the
    /// records the database deletes with it.
    pub async fn delete(
        &self,
        db: &atom_core::db::Database,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        model: &str,
        id: Uuid,
    ) -> Result<Option<DbTransaction<'static>>, ListError> {
        let caller = caller.into();
        retried(|| self.delete_once(db, caller, tenant, model, id)).await
    }

    async fn delete_once(
        &self,
        db: &atom_core::db::Database,
        caller: crate::Who,
        tenant: Option<Uuid>,
        model: &str,
        id: Uuid,
    ) -> Result<Option<DbTransaction<'static>>, ListError> {
        let mut tx = db.write_snapshot().await?;
        let ctx = crate::context(&mut tx, self.schema(), caller, tenant).await?;
        let plan = proton_core::write::delete_plan(
            self.schema(),
            model,
            &Value::Text(id.to_string()),
            None,
            &ctx,
            crate::dialect(db.kind()),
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
                &ctx,
                crate::dialect(db.kind()),
            )
            .map_err(ListError::Plan)?;
            if crate::run(&mut tx, &check, "check_sql").await?.is_empty() {
                return Ok(None);
            }
            self.cascaded(&mut tx, model, id).await?
        };
        let Some(mut tx) = Self::written("delete_sql", tx, Ok(plan)).await? else {
            return Ok(None);
        };
        gone.push((model.to_string(), id));
        for (model, id) in gone {
            self.forget_grants(&mut tx, &model, id).await?;
        }
        Ok(Some(tx))
    }

    /// Add `member` to set field `field` of record `id`, or remove it.
    /// Adding one it has is [`ListError::Member`], to whoever may add it.
    #[allow(clippy::too_many_arguments)]
    pub async fn member(
        &self,
        db: &atom_core::db::Database,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        model: &str,
        id: Uuid,
        field: &str,
        member: Uuid,
        add: bool,
    ) -> Result<Option<DbTransaction<'static>>, ListError> {
        let caller = caller.into();
        retried(|| self.member_once(db, caller, tenant, model, id, field, member, add)).await
    }

    #[allow(clippy::too_many_arguments)]
    async fn member_once(
        &self,
        db: &atom_core::db::Database,
        caller: crate::Who,
        tenant: Option<Uuid>,
        model: &str,
        id: Uuid,
        field: &str,
        member: Uuid,
        add: bool,
    ) -> Result<Option<DbTransaction<'static>>, ListError> {
        let mut tx = db.write_snapshot().await?;
        let ctx = crate::context(&mut tx, self.schema(), caller, tenant).await?;
        let plan = |add| {
            proton_core::write::member_plan(
                self.schema(),
                model,
                &Value::Text(id.to_string()),
                field,
                &Value::Text(member.to_string()),
                add,
                &ctx,
                crate::dialect(db.kind()),
            )
        };
        let change = plan(add).map_err(ListError::Plan)?;
        if !crate::run(&mut tx, &change, "member_sql").await?.is_empty() {
            return Ok(Some(tx));
        }
        // Not added: refused, or a member already. Removing it says which,
        // by the same rule; the transaction, dropped, undoes that.
        if add {
            let remove = plan(false).map_err(ListError::Plan)?;
            if !crate::run(&mut tx, &remove, "member_sql").await?.is_empty() {
                return Err(ListError::Member);
            }
        }
        Ok(None)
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
        context: std::collections::BTreeMap<String, String>,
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
