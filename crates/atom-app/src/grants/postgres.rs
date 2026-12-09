//! Grants and custom roles on PostgreSQL.

use neutron_core::policy::Action;
use neutron_core::schema::{GRANT, GRANT_ROLE, GRANT_ROLE_TEMPLATE};
use sqlx::PgPool;
use uuid::Uuid;

use super::{table, values, GrantError, NewGrant, RecordRef};
use crate::{App, ListError};

impl App {
    /// Whether `caller` may do `action` on record `id` of `model` in `tenant`.
    pub async fn may(
        &self,
        pool: &PgPool,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        model: &str,
        id: Uuid,
        action: Action,
    ) -> Result<bool, ListError> {
        let caller: crate::Who = caller.into();
        let ctx = crate::postgres::context(pool, self.schema(), caller, tenant).await?;
        let plan = neutron_core::contract::check_plan(
            self.schema(),
            model,
            &neutron_core::list::Value::Text(id.to_string()),
            action,
            &ctx,
            neutron_core::sql::Dialect::Postgres,
        )
        .map_err(ListError::Plan)?;
        Ok(!crate::postgres::run(pool, &plan).await?.is_empty())
    }

    async fn manages(
        &self,
        pool: &PgPool,
        caller: impl Into<crate::Who>,
        tenant: Uuid,
        r: &RecordRef,
    ) -> Result<(), GrantError> {
        let caller: crate::Who = caller.into();
        if !self.schema().models.contains_key(&r.model) {
            return Err(GrantError::Invalid(format!("unknown model `{}`", r.model)));
        }
        if self
            .may(pool, caller, Some(tenant), &r.model, r.id, Action::Update)
            .await?
        {
            Ok(())
        } else {
            Err(GrantError::Forbidden)
        }
    }

    /// Make a grant, as `caller`, in `tenant`. Returns its id.
    pub async fn grant(
        &self,
        pool: &PgPool,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        g: &NewGrant,
    ) -> Result<Uuid, GrantError> {
        let caller: crate::Who = caller.into();
        let tenant = tenant.ok_or(GrantError::NoTenant)?;
        let grants = table(self, GRANT)?;
        if g.template.is_some() == g.role_id.is_some() {
            return Err(GrantError::Invalid(
                "give either a template or a role_id".into(),
            ));
        }
        if let Some(t) = &g.template {
            if !values(self, GRANT, "grant").contains(t) {
                return Err(GrantError::Invalid(format!(
                    "unknown template `{t}`; the app has {:?}",
                    values(self, GRANT, "grant")
                )));
            }
        }
        if !values(self, GRANT, "resource_type").contains(&g.resource.model) {
            return Err(GrantError::Invalid(format!(
                "grants do not point at `{}`",
                g.resource.model
            )));
        }
        let (who_kind, who_id, group_type, group_id) = match (&g.principal, &g.group) {
            (Some(p), None) => (Some(p.model.clone()), Some(p.id), None, None),
            (None, Some(gr)) if values(self, GRANT, "group_type").contains(&gr.model) => {
                (None, None, Some(gr.model.clone()), Some(gr.id))
            }
            (None, Some(gr)) => {
                return Err(GrantError::Invalid(format!(
                    "`{}` is not a group of callers",
                    gr.model
                )))
            }
            _ => {
                return Err(GrantError::Invalid(
                    "give either a principal or a group".into(),
                ))
            }
        };
        self.manages(pool, caller, tenant, &g.resource).await?;
        let with_groups = !values(self, GRANT, "group_type").is_empty();
        let sql = if with_groups {
            format!(
                "INSERT INTO {grants} (tenant_id, \"grant\", role_id, principal_kind, principal_id, group_type, group_id, resource_type, resource_id, expires_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) RETURNING id"
            )
        } else {
            format!(
                "INSERT INTO {grants} (tenant_id, \"grant\", role_id, principal_kind, principal_id, resource_type, resource_id, expires_at)
                 VALUES ($1, $2, $3, $4, $5, $8, $9, $10) RETURNING id"
            )
        };
        let mut q = sqlx::query_scalar::<_, Uuid>(&sql)
            .bind(tenant)
            .bind(&g.template)
            .bind(g.role_id)
            .bind(who_kind)
            .bind(who_id);
        if with_groups {
            q = q.bind(group_type).bind(group_id);
        } else {
            // Placeholders $6 and $7 are unused without groups; bind them anyway.
            q = q.bind(None::<String>).bind(None::<Uuid>);
        }
        Ok(q.bind(&g.resource.model)
            .bind(g.resource.id)
            .bind(g.expires_at)
            .fetch_one(pool)
            .await?)
    }

    /// The grants on one record, for whoever may update it.
    pub async fn grants_on(
        &self,
        pool: &PgPool,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        r: &RecordRef,
    ) -> Result<Vec<serde_json::Value>, GrantError> {
        let caller: crate::Who = caller.into();
        let tenant = tenant.ok_or(GrantError::NoTenant)?;
        let grants = table(self, GRANT)?;
        self.manages(pool, caller, tenant, r).await?;
        let rows = sqlx::query_scalar::<_, serde_json::Value>(&format!(
            "SELECT to_jsonb(g) FROM {grants} g WHERE g.tenant_id = $1 AND g.resource_type = $2 AND g.resource_id = $3 ORDER BY g.id"
        ))
        .bind(tenant)
        .bind(&r.model)
        .bind(r.id)
        .fetch_all(pool)
        .await?;
        Ok(rows)
    }

    /// Take a grant back, for whoever may update what it points at.
    pub async fn revoke(
        &self,
        pool: &PgPool,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        id: Uuid,
    ) -> Result<(), GrantError> {
        let caller: crate::Who = caller.into();
        let tenant = tenant.ok_or(GrantError::NoTenant)?;
        let grants = table(self, GRANT)?;
        let (model, rid): (String, Uuid) = sqlx::query_as(&format!(
            "SELECT resource_type, resource_id FROM {grants} WHERE id = $1 AND tenant_id = $2"
        ))
        .bind(id)
        .bind(tenant)
        .fetch_optional(pool)
        .await?
        .ok_or(GrantError::NotFound)?;
        self.manages(pool, caller, tenant, &RecordRef { model, id: rid })
            .await?;
        sqlx::query(&format!(
            "DELETE FROM {grants} WHERE id = $1 AND tenant_id = $2"
        ))
        .bind(id)
        .bind(tenant)
        .execute(pool)
        .await?;
        Ok(())
    }

    /// Make a custom role of `templates` in `tenant`, for whoever may update
    /// the tenant record. Returns its id.
    pub async fn create_role(
        &self,
        pool: &PgPool,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        name: &str,
        templates: &[String],
    ) -> Result<Uuid, GrantError> {
        let caller: crate::Who = caller.into();
        let tenant = tenant.ok_or(GrantError::NoTenant)?;
        let (roles, bundles) = (table(self, GRANT_ROLE)?, table(self, GRANT_ROLE_TEMPLATE)?);
        if templates.is_empty() {
            return Err(GrantError::Invalid(
                "a role bundles at least one template".into(),
            ));
        }
        if let Some(t) = templates
            .iter()
            .find(|t| !values(self, GRANT_ROLE_TEMPLATE, "grant").contains(t))
        {
            return Err(GrantError::Invalid(format!("unknown template `{t}`")));
        }
        self.manages_tenant(pool, caller, tenant).await?;
        let mut tx = pool.begin().await?;
        let id: Uuid = sqlx::query_scalar(&format!(
            "INSERT INTO {roles} (tenant_id, name) VALUES ($1, $2) RETURNING id"
        ))
        .bind(tenant)
        .bind(name)
        .fetch_one(&mut *tx)
        .await?;
        for t in templates {
            sqlx::query(&format!(
                "INSERT INTO {bundles} (role_id, \"grant\") VALUES ($1, $2)"
            ))
            .bind(id)
            .bind(t)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(id)
    }

    /// Remove a custom role, and every grant of it.
    pub async fn delete_role(
        &self,
        pool: &PgPool,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        id: Uuid,
    ) -> Result<(), GrantError> {
        let caller: crate::Who = caller.into();
        let tenant = tenant.ok_or(GrantError::NoTenant)?;
        let (roles, bundles, grants) = (
            table(self, GRANT_ROLE)?,
            table(self, GRANT_ROLE_TEMPLATE)?,
            table(self, GRANT)?,
        );
        self.manages_tenant(pool, caller, tenant).await?;
        let mut tx = pool.begin().await?;
        sqlx::query(&format!(
            "DELETE FROM {grants} WHERE role_id = $1 AND tenant_id = $2"
        ))
        .bind(id)
        .bind(tenant)
        .execute(&mut *tx)
        .await?;
        sqlx::query(&format!("DELETE FROM {bundles} WHERE role_id = $1"))
            .bind(id)
            .execute(&mut *tx)
            .await?;
        let gone = sqlx::query(&format!(
            "DELETE FROM {roles} WHERE id = $1 AND tenant_id = $2"
        ))
        .bind(id)
        .bind(tenant)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if gone == 0 {
            return Err(GrantError::NotFound);
        }
        tx.commit().await?;
        Ok(())
    }

    async fn manages_tenant(
        &self,
        pool: &PgPool,
        caller: impl Into<crate::Who>,
        tenant: Uuid,
    ) -> Result<(), GrantError> {
        let caller: crate::Who = caller.into();
        let model = self.schema().tenant.clone().ok_or(GrantError::NoGrants)?;
        self.manages(pool, caller, tenant, &RecordRef { model, id: tenant })
            .await
    }
}
