//! Moving data from Atom's generic model into an app's own models: Atom's
//! object groups and its resources of a kind become records of the app's
//! models, keeping their ids and tenants, and per-object grants become the
//! app's grants. The generic records stay, so Atom's old APIs keep working
//! while the app's rules take over; moving again changes nothing.
//!
//! A mapping file (YAML) names each move:
//!
//! ```yaml
//! moves:
//!   - from: group                  # Atom's object groups
//!     to: Group
//!     fields: { name: name, parent: parent }
//!     actions: { read: read, manage: update }
//!   - from: resource:channel       # Atom's resources of kind `channel`
//!     to: Channel
//!     fields: { name: name, route: alias, group: group, unit: attributes.unit }
//!     actions: { read: read, publish: publish, subscribe: subscribe }
//!     grants:
//!       - { actions: [publish], template: channel_publisher }
//! ```
//!
//! A field comes from a column of the generic table, from `attributes.<path>`,
//! from `group` (a resource's object group) or from `parent` (a group's parent
//! group). `actions` pairs Atom's actions with the app's, for the parity check
//! ([`crate::app_parity`]). A `grants` entry carries an unconditional allow
//! policy on one moved record whose actions are all among `actions` as a grant
//! of the app's `template`. PostgreSQL only.

use std::collections::BTreeMap;

use anyhow::{bail, Context};
use atom_app::App;
use neutron_core::schema::{FieldType, Scope};
use neutron_core::sql::ident;
use serde::Deserialize;
use sqlx::PgPool;

#[derive(Debug, Deserialize)]
pub struct Mapping {
    pub moves: Vec<Move>,
}

#[derive(Debug, Deserialize)]
pub struct Move {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub fields: BTreeMap<String, String>,
    #[serde(default)]
    pub actions: BTreeMap<String, String>,
    #[serde(default)]
    pub grants: Vec<GrantMove>,
    /// Move only this tenant's records, to move tenants one at a time.
    #[serde(default)]
    pub tenant: Option<uuid::Uuid>,
}

#[derive(Debug, Deserialize)]
pub struct GrantMove {
    pub actions: Vec<String>,
    pub template: String,
}

impl Mapping {
    pub fn read(path: &std::path::Path) -> anyhow::Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        serde_yaml::from_str(&text).with_context(|| format!("parse {}", path.display()))
    }
}

/// Where a move's records come from: the table, aliased `s`, and the
/// condition that picks them: live, in the move's tenant when it names one,
/// and in some tenant when the app's model is in one.
pub(crate) fn source(mv: &Move, app: &App) -> anyhow::Result<(&'static str, String)> {
    let (table, mut which) = match mv.from.split_once(':') {
        None if mv.from == "group" => ("object_groups", "s.deleted_at IS NULL".to_string()),
        Some(("resource", kind)) if !kind.is_empty() => (
            "resources",
            format!(
                "s.deleted_at IS NULL AND s.kind = '{}'",
                kind.replace('\'', "''")
            ),
        ),
        _ => bail!("`from` is `group` or `resource:<kind>`, not `{}`", mv.from),
    };
    let m = app
        .schema()
        .models
        .get(&mv.to)
        .with_context(|| format!("no model `{}`", mv.to))?;
    if matches!(m.scope, Scope::Tenant { .. }) {
        which.push_str(" AND s.tenant_id IS NOT NULL");
    }
    if let Some(t) = mv.tenant {
        which.push_str(&format!(" AND s.tenant_id = '{t}'"));
    }
    Ok((table, which))
}

/// The SQL reading one field's value from a source record `s`.
fn field_source(
    table: &str,
    spec: &str,
    columns: &BTreeMap<String, String>,
) -> anyhow::Result<String> {
    if let Some(path) = spec.strip_prefix("attributes.") {
        let path = path
            .split('.')
            .map(|p| format!("\"{}\"", p.replace('"', "\\\"")))
            .collect::<Vec<_>>();
        return Ok(format!(
            "s.attributes #>> '{{{}}}'",
            path.join(",").replace('\'', "''")
        ));
    }
    match (table, spec) {
        ("resources", "group") => Ok(
            "(SELECT g.group_id FROM object_group_resources g WHERE g.resource_id = s.id ORDER BY g.created_at LIMIT 1)".into(),
        ),
        ("object_groups", "parent") => {
            Ok("(SELECT h.parent_id FROM object_group_hierarchy h WHERE h.child_id = s.id LIMIT 1)".into())
        }
        _ if columns.contains_key(spec) => Ok(format!("s.{}", ident(spec))),
        _ => bail!("`{spec}` is not a column of {table}, `attributes.<path>`, `group` or `parent`"),
    }
}

/// A table's columns and their types.
async fn columns(pool: &PgPool, table: &str) -> anyhow::Result<BTreeMap<String, String>> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT a.attname::text, format_type(a.atttypid, a.atttypmod) FROM pg_attribute a
         WHERE a.attrelid = to_regclass($1) AND a.attnum > 0 AND NOT a.attisdropped",
    )
    .bind(table)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().collect())
}

/// Copy one move's records into the app's model; the number copied.
async fn copy(pool: &PgPool, app: &App, mv: &Move) -> anyhow::Result<u64> {
    let (table, which) = source(mv, app)?;
    let m = app
        .schema()
        .models
        .get(&mv.to)
        .with_context(|| format!("no model `{}`", mv.to))?;
    let tenant = match &m.scope {
        Scope::Tenant { field } => Some(m.fields[field].column.clone()),
        Scope::Global => None,
        Scope::TenantRoot => bail!("`{}` is the tenant; tenants are Atom's already", mv.to),
    };
    let from = columns(pool, table).await?;
    let to = columns(pool, &m.table).await?;
    let mut cols = vec!["id".to_string()];
    let mut exprs = vec!["s.id".to_string()];
    if let Some(t) = &tenant {
        cols.push(t.clone());
        exprs.push("s.tenant_id".into());
    }
    for (field, spec) in &mv.fields {
        let f = m
            .fields
            .get(field)
            .with_context(|| format!("`{}` has no field `{field}`", mv.to))?;
        if matches!(f.ty, FieldType::Many { .. }) {
            bail!("`{}.{field}` is a list; moves fill single fields", mv.to);
        }
        let ty = to
            .get(&f.column)
            .with_context(|| format!("no column {} in {}", f.column, m.table))?;
        cols.push(f.column.clone());
        exprs.push(format!("({})::{ty}", field_source(table, spec, &from)?));
    }
    let sql = format!(
        "INSERT INTO {} ({}) SELECT {} FROM {table} s WHERE {which} ON CONFLICT (id) DO NOTHING",
        ident(&m.table),
        cols.iter().map(|c| ident(c)).collect::<Vec<_>>().join(", "),
        exprs.join(", "),
    );
    let done = sqlx::query(&sql)
        .execute(pool)
        .await
        .with_context(|| format!("move {} to {}", mv.from, mv.to))?;
    Ok(done.rows_affected())
}

/// A caller, its kind, the record, its tenant, and the actions allowed.
type PolicyRow = (
    uuid::Uuid,
    String,
    uuid::Uuid,
    Option<uuid::Uuid>,
    Vec<String>,
);

/// Carry one move's per-object allow policies as the app's grants; the
/// number carried.
async fn carry_grants(pool: &PgPool, app: &App, mv: &Move) -> anyhow::Result<u64> {
    if mv.grants.is_empty() {
        return Ok(0);
    }
    let (table, which) = source(mv, app)?;
    // Unconditional allow policies of one caller on one moved record.
    let rows: Vec<PolicyRow> = sqlx::query_as(&format!(
        "SELECT dp.subject_id, e.kind, s.id, s.tenant_id, array_agg(a.name::text ORDER BY a.name)
         FROM direct_policies dp
         JOIN permission_blocks pb ON pb.id = dp.permission_block_id
         JOIN permission_block_actions pba ON pba.permission_block_id = pb.id
         JOIN actions a ON a.id = pba.action_id
         JOIN entities e ON e.id = dp.subject_id
         JOIN {table} s ON s.id = pb.object_id
         WHERE dp.subject_kind = 'entity' AND pb.scope_mode = 'object' AND pb.effect = 'allow'
           AND pb.conditions = '{{}}'::jsonb AND {which}
         GROUP BY dp.id, dp.subject_id, e.kind, s.id, s.tenant_id"
    ))
    .fetch_all(pool)
    .await?;
    let mut carried = 0;
    for (subject, kind, id, tenant, actions) in rows {
        let Some(g) = mv
            .grants
            .iter()
            .find(|g| actions.iter().all(|a| g.actions.contains(a)))
        else {
            continue;
        };
        carried += sqlx::query(
            r#"INSERT INTO grants (tenant_id, "grant", principal_kind, principal_id, resource_type, resource_id)
               SELECT $1, $2, $3, $4, $5, $6
               WHERE NOT EXISTS (SELECT 1 FROM grants WHERE "grant" = $2 AND principal_id = $4 AND resource_type = $5 AND resource_id = $6)"#,
        )
        .bind(tenant)
        .bind(&g.template)
        .bind(&kind)
        .bind(subject)
        .bind(&mv.to)
        .bind(id)
        .execute(pool)
        .await?
        .rows_affected();
    }
    Ok(carried)
}

/// Run every move in order (groups before what is in them); what each did.
pub async fn run(pool: &PgPool, app: &App, mapping: &Mapping) -> anyhow::Result<Vec<String>> {
    let mut out = Vec::new();
    for mv in &mapping.moves {
        let copied = copy(pool, app, mv).await?;
        let carried = carry_grants(pool, app, mv).await?;
        out.push(format!(
            "{} -> {}: {copied} records, {carried} grants",
            mv.from, mv.to
        ));
    }
    Ok(out)
}
