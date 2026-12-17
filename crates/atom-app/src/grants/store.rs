//! Grants and custom roles, on the database Atom runs on. A change comes back
//! as the transaction it is in, for the caller to commit with its event.

use atom_core::db::{Database, DbTransaction};
use proton_core::schema::{GRANT, GRANT_ROLE, GRANT_ROLE_TEMPLATE};
use uuid::Uuid;

use super::{table, values, GrantError, NewGrant, RecordRef, MANAGE_ACCESS};
use crate::{App, ListError};

mod postgres;
mod sqlite;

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
        db: &Database,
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
            .check(db, caller, Some(tenant), &r.model, r.id, MANAGE_ACCESS)
            .await?
        {
            true => Ok(()),
            false => Err(GrantError::Forbidden),
        }
    }

    /// Make a grant, as `caller`, in `tenant`. Returns its id.
    pub async fn grant(
        &self,
        db: &Database,
        caller: impl Into<crate::Who>,
        tenant: Option<Uuid>,
        g: &NewGrant,
    ) -> Result<(Uuid, DbTransaction<'static>), GrantError> {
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
        self.manages(db, caller, tenant, &g.resource).await?;
        let with_groups = !values(self, GRANT, "group_type").is_empty();
        let row = GrantRow {
            tenant,
            template: g.template.as_ref(),
            role: g.role_id,
            principal: g.principal.as_ref(),
            group: g.group.as_ref(),
            resource: &g.resource,
            expires_at: g.expires_at,
        };
        let mut tx = db.begin().await?;
        let id = match &mut tx {
            DbTransaction::Postgres(tx) => postgres::insert(tx, &grants, with_groups, &row).await?,
            DbTransaction::Sqlite(tx) => sqlite::insert(tx, &grants, with_groups, &row).await?,
        };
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
        self.manages(db, caller, tenant, r).await?;
        let filter =
            "g.tenant_id = $1 AND g.resource_type = $2 AND g.resource_id = $3 ORDER BY g.id";
        Ok(match db {
            Database::Postgres(pool) => {
                sqlx::query_scalar::<_, serde_json::Value>(&format!(
                    "SELECT to_jsonb(g) FROM {grants} g WHERE {filter}"
                ))
                .bind(tenant)
                .bind(&r.model)
                .bind(r.id)
                .fetch_all(pool)
                .await?
            }
            Database::Sqlite(lite) => {
                // Each column as PostgreSQL's to_jsonb gives it: ids as text.
                let model = &self.schema().models[GRANT];
                use proton_core::schema::{FieldType, Scalar};
                let pairs: Vec<String> = std::iter::once("'id', atom_text(g.id)".to_string())
                    .chain(
                        model
                            .fields
                            .values()
                            .filter(|f| !matches!(f.ty, FieldType::Many { .. }))
                            .map(|f| {
                                let c = proton_core::sql::ident(&f.column);
                                match f.ty {
                                    FieldType::Ref { .. }
                                    | FieldType::PrincipalRef
                                    | FieldType::Scalar {
                                        scalar: Scalar::Uuid,
                                    } => format!("'{}', atom_text(g.{c})", f.column),
                                    _ => format!("'{}', g.{c}", f.column),
                                }
                            }),
                    )
                    .collect();
                let rows: Vec<String> = sqlx::query_scalar(&placeholders(
                    db,
                    &format!(
                        "SELECT json_object({}) FROM {grants} g WHERE {filter}",
                        pairs.join(", ")
                    ),
                ))
                .bind(tenant)
                .bind(&r.model)
                .bind(r.id)
                .fetch_all(&lite.pool)
                .await?;
                rows.iter()
                    .filter_map(|s| serde_json::from_str(s).ok())
                    .collect()
            }
        })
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
        self.manages(db, caller, tenant, r).await?;
        let memberships = self
            .schema()
            .models
            .values()
            .find(|m| m.membership)
            .map(|m| proton_core::sql::ident(&m.table))
            .ok_or_else(|| GrantError::Invalid("the app has no memberships".into()))?;
        let roles_sql = format!(
            "SELECT DISTINCT roles FROM {memberships} WHERE tenant_id = $1 AND status = 'active'"
        );
        let sets: Vec<Vec<String>> = match db {
            Database::Postgres(pool) => {
                sqlx::query_scalar(&roles_sql)
                    .bind(tenant)
                    .fetch_all(pool)
                    .await?
            }
            Database::Sqlite(lite) => {
                let sets: Vec<String> = sqlx::query_scalar(&placeholders(db, &roles_sql))
                    .bind(tenant)
                    .fetch_all(&lite.pool)
                    .await?;
                sets.iter()
                    .map(|s| serde_json::from_str(s).unwrap_or_default())
                    .collect()
            }
        };
        let sets: Vec<std::collections::BTreeSet<String>> = sets
            .into_iter()
            .map(|s| s.into_iter().collect())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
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
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64),
            crate::dialect(db.kind()),
        )
        .map_err(ListError::Plan)?;
        let rows = crate::run(db, &plan).await?;
        let ids: Vec<Uuid> = rows
            .iter()
            .filter_map(|r| r.get("id")?.as_str()?.parse().ok())
            .collect();
        let names: std::collections::HashMap<Uuid, String> = match db {
            Database::Postgres(pool) => {
                sqlx::query_as("SELECT id, name FROM principal_info WHERE id = ANY($1)")
                    .bind(&ids)
                    .fetch_all(pool)
                    .await?
                    .into_iter()
                    .collect()
            }
            Database::Sqlite(lite) => {
                let mut names = std::collections::HashMap::new();
                for id in &ids {
                    let name: Option<String> =
                        sqlx::query_scalar("SELECT name FROM principal_info WHERE id = ?1")
                            .bind(id)
                            .fetch_optional(&lite.pool)
                            .await?;
                    if let Some(n) = name {
                        names.insert(*id, n);
                    }
                }
                names
            }
        };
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
        let found = match db {
            Database::Postgres(pool) => postgres::resource(pool, &grants, tenant, id).await?,
            Database::Sqlite(lite) => sqlite::resource(&lite.pool, &grants, tenant, id).await?,
        };
        let (model, rid) = found.ok_or(GrantError::NotFound)?;
        self.manages(db, caller, tenant, &RecordRef { model, id: rid })
            .await?;
        let mut tx = db.begin().await?;
        let gone = match &mut tx {
            DbTransaction::Postgres(tx) => postgres::delete(tx, &grants, tenant, id).await?,
            DbTransaction::Sqlite(tx) => sqlite::delete(tx, &grants, tenant, id).await?,
        };
        // Someone else took it back first.
        if !gone {
            return Err(GrantError::NotFound);
        }
        Ok(tx)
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
        self.manages_tenant(db, caller, tenant).await?;
        let mut tx = db.begin().await?;
        let id = match &mut tx {
            DbTransaction::Postgres(tx) => {
                postgres::insert_role(tx, &roles, &bundles, tenant, name, templates).await?
            }
            DbTransaction::Sqlite(tx) => {
                sqlite::insert_role(tx, &roles, &bundles, tenant, name, templates).await?
            }
        };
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
        self.manages_tenant(db, caller, tenant).await?;
        let mut tx = db.begin().await?;
        let gone = match &mut tx {
            DbTransaction::Postgres(tx) => {
                postgres::empty_role(tx, &grants, &bundles, tenant, id).await?;
                postgres::delete(tx, &roles, tenant, id).await?
            }
            DbTransaction::Sqlite(tx) => {
                sqlite::empty_role(tx, &grants, &bundles, tenant, id).await?;
                sqlite::delete(tx, &roles, tenant, id).await?
            }
        };
        if !gone {
            return Err(GrantError::NotFound);
        }
        Ok(tx)
    }

    async fn manages_tenant(
        &self,
        db: &Database,
        caller: impl Into<crate::Who>,
        tenant: Uuid,
    ) -> Result<(), GrantError> {
        let caller: crate::Who = caller.into();
        let model = self.schema().tenant.clone().ok_or(GrantError::NoGrants)?;
        self.manages(db, caller, tenant, &RecordRef { model, id: tenant })
            .await
    }
}

/// Hand-written SQL for `db`: PostgreSQL's `$1` placeholders, SQLite's `?1`.
fn placeholders(db: &Database, sql: &str) -> String {
    match db {
        Database::Postgres(_) => sql.to_string(),
        Database::Sqlite(_) => sql.replace('$', "?"),
    }
}
