//! Whether a move ([`crate::app_move`]) kept access the same: for each moved
//! record, each caller who could reach it and each pair of actions in the
//! mapping, Atom's engine and the app's rules answer alike. And what the move
//! could not carry: deny policies and conditional grants, which Cedar rules
//! do not have; the differences show their effect.

use atom_app::App;
use uuid::Uuid;

use crate::app_move::{source, Mapping};
use crate::db::Database;
use crate::models::policy::AuthzRequest;

/// One answer the engines give differently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    pub caller: Uuid,
    pub model: String,
    pub id: Uuid,
    pub action: String,
    pub atom: bool,
    pub app: bool,
}

impl std::fmt::Display for Difference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let says = |b: bool| if b { "allows" } else { "denies" };
        write!(
            f,
            "{} {} on {} {}: Atom {}, the app {}",
            self.caller,
            self.action,
            self.model,
            self.id,
            says(self.atom),
            says(self.app)
        )
    }
}

#[derive(Debug, Default)]
pub struct Report {
    /// Answers compared.
    pub checked: usize,
    pub differences: Vec<Difference>,
    /// Policies the move does not carry, one line each kind.
    pub not_carried: Vec<String>,
}

/// Who could reach a record of `tenant`: its active members, holders of
/// platform roles, and callers with policies of their own there.
async fn callers(db: &Database, tenant: Option<Uuid>) -> anyhow::Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT principal_id FROM tenant_memberships WHERE tenant_id = $1 AND status = 'active'
         UNION SELECT subject_id FROM role_assignments WHERE tenant_id IS NULL AND subject_kind = 'entity'
         UNION SELECT subject_id FROM direct_policies
               WHERE subject_kind = 'entity' AND (tenant_id = $1 OR tenant_id IS NULL)",
    )
    .bind(tenant)
    .fetch_all(db.as_postgres())
    .await?)
}

/// Compare the engines on everything `mapping` moved.
pub async fn check(db: &Database, app: &App, mapping: &Mapping) -> anyhow::Result<Report> {
    let pool = db.as_postgres();
    let mut report = Report::default();
    let mut reach: std::collections::HashMap<Option<Uuid>, Vec<Uuid>> = Default::default();
    for mv in &mapping.moves {
        let (table, which) = source(mv, app)?;
        let kind = if table == "resources" {
            "resource"
        } else {
            "group"
        };
        let records: Vec<(Uuid, Option<Uuid>)> = sqlx::query_as(&format!(
            "SELECT s.id, s.tenant_id FROM {table} s WHERE {which} ORDER BY s.id"
        ))
        .fetch_all(pool)
        .await?;
        for (id, tenant) in records {
            if let std::collections::hash_map::Entry::Vacant(e) = reach.entry(tenant) {
                e.insert(callers(db, tenant).await?);
            }
            for caller in &reach[&tenant] {
                for (atom_action, app_action) in &mv.actions {
                    let req = AuthzRequest {
                        subject_id: *caller,
                        action: atom_action.clone(),
                        resource_id: None,
                        object_kind: Some(kind.into()),
                        object_id: Some(id),
                        context: serde_json::json!({}),
                    };
                    let atom = crate::authz::engine::evaluate_with_ceiling(db, &req, None)
                        .await?
                        .allowed;
                    let who = atom_app::Who {
                        caller: *caller,
                        token: None,
                    };
                    let ours = match app.check(pool, who, tenant, &mv.to, id, app_action).await {
                        Ok(allowed) => allowed,
                        Err(atom_app::ListError::UnknownCaller) => false,
                        Err(e) => anyhow::bail!("{} {app_action} on {id}: {e}", mv.to),
                    };
                    report.checked += 1;
                    if atom != ours {
                        report.differences.push(Difference {
                            caller: *caller,
                            model: mv.to.clone(),
                            id,
                            action: format!("{atom_action} ({app_action})"),
                            atom,
                            app: ours,
                        });
                    }
                }
            }
        }
        // Denies and conditions that reach these records: Cedar rules have
        // neither at runtime, so the move leaves them behind.
        let object_type = mv
            .from
            .strip_prefix("resource:")
            .map(|k| format!("resource:{k}"));
        // Only those that can reach a moved record: in its tenant or the
        // platform's, and on it when they name one record.
        let left: Vec<(String, String, i64)> = sqlx::query_as(&format!(
            "SELECT CASE WHEN pb.effect = 'deny' THEN 'deny policies' ELSE 'conditional grants' END,
                    pb.scope_mode, count(*)
             FROM permission_blocks pb
             WHERE (pb.effect = 'deny' OR pb.conditions <> '{{}}'::jsonb)
               AND (pb.object_kind IS NULL OR pb.object_kind = $1)
               AND (pb.object_type IS NULL OR pb.object_type = $2)
               AND (pb.object_id IS NULL OR pb.object_id IN (SELECT s.id FROM {table} s WHERE {which}))
               AND (pb.tenant_id IS NULL OR pb.tenant_id IN (SELECT s.tenant_id FROM {table} s WHERE {which}))
             GROUP BY 1, 2 ORDER BY 1, 2"
        ))
        .bind(kind)
        .bind(&object_type)
        .fetch_all(pool)
        .await?;
        for (what, scope, n) in left {
            report.not_carried.push(format!(
                "{}: {n} {what} (scope {scope}) not carried",
                mv.from
            ));
        }
    }
    Ok(report)
}
