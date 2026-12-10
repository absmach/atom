//! Checks and writes on PostgreSQL.

use neutron_core::list::Value;
use neutron_core::write::Values;
use uuid::Uuid;

use crate::{App, ListError};

impl App {
    async fn written(
        &self,
        pool: &sqlx::PgPool,
        plan: Result<neutron_core::contract::Plan, String>,
    ) -> Result<bool, ListError> {
        let plan = plan.map_err(ListError::Plan)?;
        Ok(!crate::postgres::run(pool, &plan).await?.is_empty())
    }

    /// Whether `caller` may do `action` on record `id` of `model` in `tenant`.
    pub async fn check(
        &self,
        pool: &sqlx::PgPool,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        model: &str,
        id: Uuid,
        action: &str,
    ) -> Result<bool, ListError> {
        self.check_in_context(pool, caller, tenant, model, id, action, Default::default())
            .await
    }

    /// [`App::check`], with the request attributes the app declares on its
    /// action (a broker topic's `subtopic` on `publish`).
    #[allow(clippy::too_many_arguments)]
    pub async fn check_in_context(
        &self,
        pool: &sqlx::PgPool,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        model: &str,
        id: Uuid,
        action: &str,
        context: std::collections::BTreeMap<String, String>,
    ) -> Result<bool, ListError> {
        let caller: crate::Who = caller.into();
        let target = self.target(model, action)?;
        let mut ctx = crate::postgres::context(pool, self.schema(), caller, tenant).await?;
        ctx.context = context;
        let plan = neutron_core::contract::check_target_plan(
            self.schema(),
            model,
            &Value::Text(id.to_string()),
            &target,
            &ctx,
            neutron_core::sql::Dialect::Postgres,
        );
        self.written(pool, plan).await
    }

    /// Create a record of `model`; its id when the caller's rules allow it.
    pub async fn create(
        &self,
        pool: &sqlx::PgPool,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        model: &str,
        values: &Values,
    ) -> Result<Option<Uuid>, ListError> {
        let caller: crate::Who = caller.into();
        let ctx = crate::postgres::context(pool, self.schema(), caller, tenant).await?;
        let plan = neutron_core::write::create_plan(
            self.schema(),
            model,
            values,
            &ctx,
            neutron_core::sql::Dialect::Postgres,
        )
        .map_err(ListError::Plan)?;
        let rows = crate::postgres::run_returning_id(pool, &plan).await?;
        Ok(rows.into_iter().next())
    }

    /// Update record `id` of `model` with `values`, where allowed.
    pub async fn update(
        &self,
        pool: &sqlx::PgPool,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        model: &str,
        id: Uuid,
        values: &Values,
    ) -> Result<bool, ListError> {
        let caller: crate::Who = caller.into();
        let ctx = crate::postgres::context(pool, self.schema(), caller, tenant).await?;
        let id = Value::Text(id.to_string());
        let plan = neutron_core::write::update_plan(
            self.schema(),
            model,
            &id,
            values,
            &ctx,
            neutron_core::sql::Dialect::Postgres,
        );
        self.written(pool, plan).await
    }

    /// Delete record `id` of `model`, where allowed.
    pub async fn delete(
        &self,
        pool: &sqlx::PgPool,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        model: &str,
        id: Uuid,
    ) -> Result<bool, ListError> {
        let caller: crate::Who = caller.into();
        let ctx = crate::postgres::context(pool, self.schema(), caller, tenant).await?;
        let id = Value::Text(id.to_string());
        let plan = neutron_core::write::delete_plan(
            self.schema(),
            model,
            &id,
            &ctx,
            neutron_core::sql::Dialect::Postgres,
        );
        self.written(pool, plan).await
    }

    /// Add `member` to set field `field` of record `id`, or remove it.
    #[allow(clippy::too_many_arguments)]
    pub async fn member(
        &self,
        pool: &sqlx::PgPool,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        model: &str,
        id: Uuid,
        field: &str,
        member: Uuid,
        add: bool,
    ) -> Result<bool, ListError> {
        let caller: crate::Who = caller.into();
        let ctx = crate::postgres::context(pool, self.schema(), caller, tenant).await?;
        let plan = neutron_core::write::member_plan(
            self.schema(),
            model,
            &Value::Text(id.to_string()),
            field,
            &Value::Text(member.to_string()),
            add,
            &ctx,
            neutron_core::sql::Dialect::Postgres,
        );
        self.written(pool, plan).await
    }

    /// Why `caller` may or may not do `action` on record `id`: the tenant
    /// guard, and every allow and deny of the rule, each with whether it
    /// holds. Allowed is the guard, some allow, and no deny.
    pub async fn explain(
        &self,
        pool: &sqlx::PgPool,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        model: &str,
        id: Uuid,
        action: &str,
    ) -> Result<serde_json::Value, ListError> {
        let caller: crate::Who = caller.into();
        let target = self.target(model, action)?;
        let ctx = crate::postgres::context(pool, self.schema(), caller, tenant).await?;
        let plans = neutron_core::contract::explain_plans(
            self.schema(),
            model,
            &Value::Text(id.to_string()),
            &target,
            &ctx,
            neutron_core::sql::Dialect::Postgres,
        )
        .map_err(ListError::Plan)?;
        let (mut guard, mut allow, mut deny) = (false, false, false);
        let mut steps = Vec::new();
        for (kind, rule, plan) in plans {
            let holds = !crate::postgres::run(pool, &plan).await?.is_empty();
            match kind.as_str() {
                "guard" => guard = holds,
                "allow" => allow |= holds,
                _ => deny |= holds,
            }
            steps.push(serde_json::json!({ "kind": kind, "rule": rule, "holds": holds }));
        }
        Ok(serde_json::json!({ "allowed": guard && allow && !deny, "steps": steps }))
    }
}
