//! Grants and custom roles, on the database Atom runs on. A change comes back
//! as the transaction it is in, for the caller to commit with its event.

use atom_core::db::{Database, DbTransaction};
use atom_core::error::is_write_conflict;

/// How often a grant is tried when another write of it comes first.
const ATTEMPTS: usize = 3;
use proton_core::schema::{GRANT, GRANT_ROLE, GRANT_ROLE_TEMPLATE};
use uuid::Uuid;

use super::{table, values, GrantError, NewGrant, RecordRef, MANAGE_ACCESS};
use crate::{App, ListError};

mod postgres;
mod sqlite;
use atom_core::db::on_tx;

/// A grant as it is stored: of a template or a custom role, to a caller or a
/// group of callers.
struct GrantRow<'a> {
    tenant: Uuid,
    template: Option<&'a String>,
    role: Option<Uuid>,
    principal: Option<&'a RecordRef>,
    group: Option<&'a RecordRef>,
    resource: &'a RecordRef,
    expires_at: Option<i64>,
}

impl App {
    /// Refused unless `caller` may do [`MANAGE_ACCESS`] on `r`.
    async fn manages(
        &self,
        tx: &mut DbTransaction<'_>,
        caller: impl Into<crate::Who>,
        tenant: Uuid,
        r: &RecordRef,
    ) -> Result<(), GrantError> {
        let caller: crate::Who = caller.into();
        if !self.schema().models.contains_key(&r.model) {
            return Err(GrantError::Invalid(format!("unknown model `{}`", r.model)));
        }
        if self.target(&r.model, MANAGE_ACCESS).is_err() {
            return Err(GrantError::Invalid(format!(
                "the app declares no `{MANAGE_ACCESS}` on `{}`: nobody manages access to it",
                r.model
            )));
        }
        match self
            .check_in(
                tx,
                caller,
                Some(tenant),
                &r.model,
                r.id,
                MANAGE_ACCESS,
                Default::default(),
            )
            .await?
        {
            true => Ok(()),
            false => Err(GrantError::Forbidden),
        }
    }

    /// Make a grant, as `caller`, in `tenant`. Returns its id. One that gives
    /// the same to the same is that grant, with this one's expiry: also when
    /// both are given at once, which PostgreSQL may undo for one of them and
    /// is then run again, to renew the other's.
    pub async fn grant(
        &self,
        db: &Database,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        g: &NewGrant,
    ) -> Result<(Uuid, DbTransaction<'static>), GrantError> {
        let caller: crate::Who = caller.into();
        for _ in 1..ATTEMPTS {
            match self.grant_once(db, caller, tenant, g).await {
                Err(GrantError::Database(e)) if is_write_conflict(&e) => {}
                Err(GrantError::List(ListError::Database(e))) if is_write_conflict(&e) => {}
                done => return done,
            }
        }
        self.grant_once(db, caller, tenant, g).await
    }

    async fn grant_once(
        &self,
        db: &Database,
        caller: crate::Who,
        tenant: Option<Uuid>,
        g: &NewGrant,
    ) -> Result<(Uuid, DbTransaction<'static>), GrantError> {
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
        match (&g.principal, &g.group) {
            (Some(_), None) => {}
            (None, Some(gr)) if values(self, GRANT, "group_type").contains(&gr.model) => {}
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
        }
        // Validate the recipient in the INSERT snapshot. A global identity
        // must participate in this workspace before receiving a grant.
        let recipient = if let Some(group) = &g.group {
            let schema = self.schema();
            let m = schema
                .models
                .get(&group.model)
                .ok_or(GrantError::NoGrants)?;
            if matches!(m.scope, proton_core::schema::Scope::Global) {
                return Err(GrantError::Invalid(
                    "a recipient group must belong to the tenant".into(),
                ));
            }
            let guard =
                proton_core::sql::guard_on(schema, &group.model, "r").replace(":tenant", "$1");
            format!(
                "SELECT 1 FROM {} r WHERE r.id = $10 AND ({guard})",
                table(self, &group.model)?
            )
        } else {
            "SELECT 1 FROM entities e WHERE e.id = $5 AND e.kind = $4
             AND e.deleted_at IS NULL AND e.status = 'active'
             AND (e.tenant_id = $1 OR (e.tenant_id IS NULL AND EXISTS
                 (SELECT 1 FROM tenant_memberships m WHERE m.tenant_id = $1
                  AND m.principal_id = e.id AND m.status = 'active')))"
                .to_string()
        };
        let with_groups = !values(self, GRANT, "group_type").is_empty();
        let identity = proton_core::sql::grant_identity(
            &self.schema().models[GRANT],
            crate::dialect(db.kind()),
        );
        let row = GrantRow {
            tenant,
            template: g.template.as_ref(),
            role: g.role_id,
            principal: g.principal.as_ref(),
            group: g.group.as_ref(),
            resource: &g.resource,
            expires_at: g.expires_at,
        };
        let mut tx = db.write_snapshot().await?;
        self.manages(&mut tx, caller, tenant, &g.resource).await?;
        let id = insert(&mut tx, &grants, &identity, with_groups, &row, &recipient).await?;
        let id = id
            .ok_or_else(|| GrantError::Invalid("recipient is unavailable in this tenant".into()))?;
        Ok((id, tx))
    }

    /// The grants on one record, for whoever manages access to it.
    pub async fn grants_on(
        &self,
        db: &Database,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        r: &RecordRef,
    ) -> Result<Vec<serde_json::Value>, GrantError> {
        let caller: crate::Who = caller.into();
        let tenant = tenant.ok_or(GrantError::NoTenant)?;
        let grants = table(self, GRANT)?;
        let mut tx = db.read_snapshot().await?;
        self.manages(&mut tx, caller, tenant, r).await?;
        let mut found = match &mut tx {
            DbTransaction::Postgres(conn) => postgres::on_record(conn, &grants, tenant, r).await?,
            DbTransaction::Sqlite(conn, _) => {
                let grant = &self.schema().models[GRANT];
                sqlite::on_record(conn, grant, tenant, r).await?
            }
        };
        let to = |g: &serde_json::Value| g["principal_id"].as_str()?.parse::<Uuid>().ok();
        let ids: Vec<Uuid> = found.iter().filter_map(to).collect();
        let names = on_tx!(&mut tx, names(&ids))?;
        for g in &mut found {
            let name = to(g).and_then(|id| names.get(&id));
            g["principal_name"] = serde_json::json!(name);
        }
        Ok(found)
    }

    /// Who may do `action` on a record: the tenant's members whose rules
    /// allow it, by id, `limit` at most, after `after`; for whoever
    /// manages access to it. Each is `{kind, id, name}`.
    #[allow(clippy::too_many_arguments)]
    pub async fn holders(
        &self,
        db: &Database,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        r: &RecordRef,
        action: &str,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<Vec<serde_json::Value>, GrantError> {
        let caller: crate::Who = caller.into();
        let tenant = tenant.ok_or(GrantError::NoTenant)?;
        let target = self.target(&r.model, action)?;
        let mut tx = db.read_snapshot().await?;
        self.manages(&mut tx, caller, tenant, r).await?;
        let memberships = self
            .schema()
            .models
            .values()
            .find(|m| m.membership)
            .map(|m| proton_core::sql::ident(&m.table))
            .ok_or_else(|| GrantError::Invalid("the app has no memberships".into()))?;
        let sets = on_tx!(&mut tx, role_sets(&memberships, tenant))?;
        let sets: Vec<std::collections::BTreeSet<String>> = sets
            .into_iter()
            .map(|s| s.into_iter().collect())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        // The time, and the calendar in the tenant's time zone, as the
        // caller's own requests have them.
        let at = crate::context(&mut tx, self.schema(), caller, Some(tenant)).await?;
        let text = |u: Uuid| proton_core::list::Value::Text(u.to_string());
        let plan = proton_core::contract::holders_plan(
            self.schema(),
            &r.model,
            &text(r.id),
            &target,
            &text(tenant),
            &sets,
            after.map(text).as_ref(),
            limit,
            at.now,
            &at.clock,
            crate::dialect(db.kind()),
        )
        .map_err(ListError::Plan)?;
        let rows = crate::run(&mut tx, &plan, "holders_sql").await?;
        let ids: Vec<Uuid> = rows
            .iter()
            .filter_map(|r| r.get("id")?.as_str()?.parse().ok())
            .collect();
        let names = on_tx!(&mut tx, names(&ids))?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let id = r.get("id").and_then(|v| v.as_str()).unwrap_or_default();
                let name = id.parse().ok().and_then(|u: Uuid| names.get(&u).cloned());
                serde_json::json!({ "kind": r.get("kind"), "id": id, "name": name })
            })
            .collect())
    }

    /// Take a grant back, for whoever manages access to what it
    /// points at.
    pub async fn revoke(
        &self,
        db: &Database,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        id: Uuid,
    ) -> Result<DbTransaction<'static>, GrantError> {
        let caller: crate::Who = caller.into();
        let tenant = tenant.ok_or(GrantError::NoTenant)?;
        let grants = table(self, GRANT)?;
        let mut tx = db.write_snapshot().await?;
        let found = on_tx!(&mut tx, |conn| {
            let grants: &str = &grants;
            sqlx::query_as(&format!(
                "SELECT resource_type, resource_id FROM {grants} WHERE id = $1 AND tenant_id = $2"
            ))
            .bind(id)
            .bind(tenant)
            .fetch_optional(conn)
            .await
        })?;
        let (model, rid) = found.ok_or(GrantError::NotFound)?;
        self.manages(&mut tx, caller, tenant, &RecordRef { model, id: rid })
            .await?;
        let gone = on_tx!(&mut tx, |conn| {
            let grants: &str = &grants;
            sqlx::query(&format!(
                "DELETE FROM {grants} WHERE id = $1 AND tenant_id = $2"
            ))
            .bind(id)
            .bind(tenant)
            .execute(conn)
            .await
            .map(|done| done.rows_affected() > 0)
        })?;
        // Someone else took it back first.
        if !gone {
            return Err(GrantError::NotFound);
        }
        Ok(tx)
    }

    /// Delete the grants that name record `id` of `model`, which is being
    /// deleted in `tx`: those on it, and those to it as a group of callers.
    /// The records the database deletes with record `id` of `model`, by
    /// the references that go with what they reference, however deep.
    pub(crate) async fn cascaded(
        &self,
        tx: &mut DbTransaction<'_>,
        model: &str,
        id: Uuid,
    ) -> Result<Vec<(String, Uuid)>, ListError> {
        let mut found: Vec<(String, Uuid)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut next = vec![(model.to_string(), id)];
        while let Some((model, id)) = next.pop() {
            for (child, f) in self.schema().cascades(&model) {
                let sql = format!(
                    "SELECT id FROM {} WHERE {} = $1",
                    proton_core::sql::ident(&child.table),
                    proton_core::sql::ident(&f.column)
                );
                let ids = on_tx!(tx, |conn| {
                    let sql: &str = &sql;
                    sqlx::query_scalar(sql).bind(id).fetch_all(conn).await
                })?;
                for id in ids {
                    let record = (child.name.clone(), id);
                    if seen.insert(record.clone()) {
                        found.push(record.clone());
                        next.push(record);
                    }
                }
            }
        }
        Ok(found)
    }

    pub(crate) async fn forget_grants(
        &self,
        tx: &mut DbTransaction<'_>,
        model: &str,
        id: Uuid,
    ) -> Result<(), ListError> {
        let Some(grants) = self.schema().models.get(GRANT) else {
            return Ok(());
        };
        let grants = proton_core::sql::ident(&grants.table);
        for (field, column) in [("resource_type", "resource_id"), ("group_type", "group_id")] {
            if !values(self, GRANT, field).iter().any(|m| m == model) {
                continue;
            }
            let sql = format!("DELETE FROM {grants} WHERE {field} = $1 AND {column} = $2");
            forget(tx, &sql, model, id).await?;
        }
        Ok(())
    }

    /// Make a custom role of `templates` in `tenant`, for whoever manages
    /// access to the tenant. Returns its id.
    pub async fn create_role(
        &self,
        db: &Database,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        name: &str,
        templates: &[String],
    ) -> Result<(Uuid, DbTransaction<'static>), GrantError> {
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
        let mut tx = db.write_snapshot().await?;
        self.manages_tenant(&mut tx, caller, tenant).await?;
        let id = insert_role(&mut tx, &roles, &bundles, tenant, name, templates).await?;
        Ok((id, tx))
    }

    /// Remove a custom role, and every grant of it.
    pub async fn delete_role(
        &self,
        db: &Database,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        id: Uuid,
    ) -> Result<DbTransaction<'static>, GrantError> {
        let caller: crate::Who = caller.into();
        let tenant = tenant.ok_or(GrantError::NoTenant)?;
        let (roles, bundles, grants) = (
            table(self, GRANT_ROLE)?,
            table(self, GRANT_ROLE_TEMPLATE)?,
            table(self, GRANT)?,
        );
        let mut tx = db.write_snapshot().await?;
        self.manages_tenant(&mut tx, caller, tenant).await?;
        empty_role(&mut tx, &grants, &bundles, tenant, id).await?;
        if !delete(&mut tx, &roles, tenant, id).await? {
            return Err(GrantError::NotFound);
        }
        Ok(tx)
    }

    async fn manages_tenant(
        &self,
        tx: &mut DbTransaction<'_>,
        caller: impl Into<crate::Who>,
        tenant: Uuid,
    ) -> Result<(), GrantError> {
        let caller: crate::Who = caller.into();
        let model = self.schema().tenant.clone().ok_or(GrantError::NoGrants)?;
        self.manages(tx, caller, tenant, &RecordRef { model, id: tenant })
            .await
    }
}

/// Make the grant `g`; its id. An app without groups of callers has no columns
/// for one.
async fn insert(
    tx: &mut DbTransaction<'_>,
    grants: &str,
    identity: &str,
    with_groups: bool,
    g: &GrantRow<'_>,
    recipient: &str,
) -> Result<Option<Uuid>, sqlx::Error> {
    on_tx!(tx, |conn| {
        let (columns, values) = match with_groups {
            true => (", group_type, group_id", ", $9, $10"),
            false => ("", ""),
        };
        // One statement: a grant given again is renewed, also when another
        // transaction gives it at the same time.
        let sql = format!(
        "INSERT INTO {grants} (tenant_id, \"grant\", role_id, principal_kind, principal_id, resource_type, resource_id, expires_at{columns})
         SELECT $1, $2, $3, $4, $5, $6, $7, $8{values} WHERE EXISTS ({recipient})
         ON CONFLICT ({identity}) DO UPDATE SET expires_at = excluded.expires_at
         RETURNING id"
    );
        let write = sqlx::query_scalar(&sql)
            .bind(g.tenant)
            .bind(g.template)
            .bind(g.role)
            .bind(g.principal.map(|p| &p.model))
            .bind(g.principal.map(|p| p.id))
            .bind(&g.resource.model)
            .bind(g.resource.id)
            .bind(g.expires_at);
        let write = match with_groups {
            true => write
                .bind(g.group.map(|r| &r.model))
                .bind(g.group.map(|r| r.id)),
            false => write,
        };
        write.fetch_optional(conn).await
    })
}

/// Delete the row `id` of `tenant` from `table`: whether there was one.
async fn delete(
    tx: &mut DbTransaction<'_>,
    table: &str,
    tenant: Uuid,
    id: Uuid,
) -> Result<bool, sqlx::Error> {
    on_tx!(tx, |conn| {
        sqlx::query(&format!(
            "DELETE FROM {table} WHERE id = $1 AND tenant_id = $2"
        ))
        .bind(id)
        .bind(tenant)
        .execute(conn)
        .await
        .map(|r| r.rows_affected() > 0)
    })
}

/// Run `sql`, which deletes the grants that name record `id` of `model`.
async fn forget(
    tx: &mut DbTransaction<'_>,
    sql: &str,
    model: &str,
    id: Uuid,
) -> Result<(), sqlx::Error> {
    on_tx!(tx, |conn| {
        sqlx::query(sql)
            .bind(model)
            .bind(id)
            .execute(conn)
            .await
            .map(drop)
    })
}

/// Make a custom role of `templates`; its id.
async fn insert_role(
    tx: &mut DbTransaction<'_>,
    roles: &str,
    bundles: &str,
    tenant: Uuid,
    name: &str,
    templates: &[String],
) -> Result<Uuid, sqlx::Error> {
    on_tx!(tx, |conn| {
        let id = sqlx::query_scalar(&format!(
            "INSERT INTO {roles} (tenant_id, name) VALUES ($1, $2) RETURNING id"
        ))
        .bind(tenant)
        .bind(name)
        .fetch_one(&mut *conn)
        .await?;
        let bundle = format!("INSERT INTO {bundles} (role_id, \"grant\") VALUES ($1, $2)");
        for template in templates {
            sqlx::query(&bundle)
                .bind(id)
                .bind(template)
                .execute(&mut *conn)
                .await?;
        }
        Ok(id)
    })
}

/// Delete what hangs on the custom role `id` of `tenant`: the grants of it,
/// and the templates it bundles.
async fn empty_role(
    tx: &mut DbTransaction<'_>,
    grants: &str,
    bundles: &str,
    tenant: Uuid,
    id: Uuid,
) -> Result<(), sqlx::Error> {
    on_tx!(tx, |conn| {
        sqlx::query(&format!(
            "DELETE FROM {grants} WHERE role_id = $1 AND tenant_id = $2"
        ))
        .bind(id)
        .bind(tenant)
        .execute(&mut *conn)
        .await?;
        sqlx::query(&format!("DELETE FROM {bundles} WHERE role_id = $1"))
            .bind(id)
            .execute(conn)
            .await?;
        Ok(())
    })
}
