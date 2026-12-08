//! Installing Atom's Neutron project on PostgreSQL.

/// Apply the migrations not applied yet, in order, each in a transaction with
/// its row in `app_migrations`. Returns the names applied.
pub(crate) async fn migrate(
    pool: &PgPool,
    migrations: &[(String, String)],
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS app_migrations (
           name TEXT PRIMARY KEY,
           applied_at TIMESTAMPTZ NOT NULL DEFAULT now()
         )",
    )
    .execute(pool)
    .await?;
    let done: Vec<String> = sqlx::query_scalar("SELECT name FROM app_migrations")
        .fetch_all(pool)
        .await?;
    let mut applied = Vec::new();
    for (name, sql) in migrations.iter().filter(|(n, _)| !done.contains(n)) {
        let mut tx = pool.begin().await?;
        sqlx::raw_sql(sql).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO app_migrations (name) VALUES ($1)")
            .bind(name)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        applied.push(name.clone());
    }
    Ok(applied)
}

use sqlx::PgPool;

/// What Atom reads callers through until every reader moves to the kind
/// tables: `entities`, as a view over `principals`. Each column is the
/// caller's own, from its kind's table, or from `legacy_entities` for what
/// Neutron does not hold (alias, attributes, ...) and for kinds without a
/// table yet. It selects from `principals` alone, so `FOR UPDATE` on it locks
/// the caller's registry row.
fn entities_view(kinds: &[KindTable<'_>]) -> String {
    let legacy = |col: &str| format!("(SELECT l.{col} FROM legacy_entities l WHERE l.id = p.id)");
    // The caller's own value from its kind's table, else the legacy one.
    let own = |col: &str| {
        let mut parts: Vec<String> = kinds
            .iter()
            .map(|k| {
                let c = match (col, k.tenant_column) {
                    ("tenant_id", Some(t)) => format!("k.\"{t}\""),
                    ("tenant_id", None) => "NULL".into(),
                    _ => format!("k.\"{col}\""),
                };
                format!("(SELECT {c} FROM \"{}\" k WHERE k.id = p.id)", k.table)
            })
            .collect();
        parts.push(legacy(col));
        format!("COALESCE({})", parts.join(", "))
    };
    // In `legacy_entities`' column order.
    let columns = [
        "p.id".to_string(),
        "p.kind".to_string(),
        format!("{} AS name", own("name")),
        format!("{} AS tenant_id", own("tenant_id")),
        format!("{} AS status", own("status")),
        format!(
            "COALESCE({}, '{{}}'::jsonb) AS attributes",
            legacy("attributes")
        ),
        format!("{} AS profile_id", legacy("profile_id")),
        format!("{} AS profile_version_id", legacy("profile_version_id")),
        format!("{} AS created_at", own("created_at")),
        format!("{} AS updated_at", legacy("updated_at")),
        format!("{} AS deleted_at", own("deleted_at")),
        format!("{} AS deleted_by", legacy("deleted_by")),
        format!("{} AS alias", legacy("alias")),
        format!("{} AS managed_by", own("managed_by")),
        format!("{} AS external_id", legacy("external_id")),
        format!("COALESCE({}, 1) AS revision", legacy("revision")),
    ];
    format!(
        "CREATE OR REPLACE VIEW entities AS\nSELECT {}\nFROM principals p;\n",
        columns.join(",\n       ")
    )
}

/// One kind table to fill from `legacy_entities`.
pub(crate) struct KindTable<'a> {
    pub kind: &'a str,
    pub table: &'a str,
    pub tenant_column: Option<&'a str>,
}

/// Create the project's tables once, copy the callers `entities` held into
/// them, and put the `entities` view in place. Returns whether it installed.
pub(crate) async fn install(
    pool: &PgPool,
    ddl: &str,
    kinds: &[KindTable<'_>],
) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let installed: bool = sqlx::query_scalar("SELECT to_regclass('principal_info') IS NOT NULL")
        .fetch_one(&mut *tx)
        .await?;
    if installed {
        return Ok(false);
    }
    sqlx::raw_sql(ddl).execute(&mut *tx).await?;
    for k in kinds {
        let (tenant_col, tenant_val) = match k.tenant_column {
            Some(c) => (format!(", \"{c}\""), ", tenant_id"),
            None => (String::new(), ""),
        };
        let copy = format!(
            r#"INSERT INTO "{}" (id, name, status, managed_by, created_at, deleted_at{tenant_col})
               SELECT id, name, status, managed_by, created_at, deleted_at{tenant_val}
               FROM legacy_entities WHERE kind = $1"#,
            k.table
        );
        sqlx::query(&copy).bind(k.kind).execute(&mut *tx).await?;
    }
    sqlx::raw_sql(&entities_view(kinds))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(true)
}

/// The caller's kind, and in `tenant` whether they are an active member and
/// the roles they hold there.
pub(crate) async fn caller(
    pool: &PgPool,
    caller: uuid::Uuid,
    tenant: Option<uuid::Uuid>,
) -> Result<Option<(String, bool, Vec<String>)>, sqlx::Error> {
    sqlx::query_as(
        r#"SELECT p.kind,
                  COALESCE(m.status = 'active', false),
                  COALESCE(m.roles, '{}')
           FROM principals p
           LEFT JOIN tenant_memberships m ON m.entity_id = p.id AND m.tenant_id = $2
           WHERE p.id = $1"#,
    )
    .bind(caller)
    .bind(tenant)
    .fetch_optional(pool)
    .await
}

/// Bind a plan's values by their types and run it; each row comes back as a
/// JSON object keyed by the plan's column names.
pub(crate) async fn run(
    pool: &PgPool,
    plan: &neutron_core::contract::Plan,
) -> Result<Vec<serde_json::Map<String, serde_json::Value>>, crate::ListError> {
    use neutron_core::contract::ColumnType;
    use neutron_core::list::Value;
    use neutron_core::schema::Scalar;
    use serde_json::Value as J;
    use sqlx::Row;

    let mut query = sqlx::query(&plan.sql);
    for b in &plan.binds {
        query = match (b.ty, &b.value) {
            (ColumnType::Id, None) => query.bind(None::<uuid::Uuid>),
            (_, None) => query.bind(None::<String>),
            (ColumnType::Id, Some(Value::Text(s))) => {
                let id =
                    uuid::Uuid::parse_str(s).map_err(|_| crate::ListError::NotAnId(s.clone()))?;
                query.bind(id)
            }
            (ColumnType::Id, Some(other)) => {
                return Err(crate::ListError::NotAnId(format!("{other:?}")))
            }
            (
                ColumnType::Scalar {
                    scalar: Scalar::Uuid,
                },
                Some(Value::Text(s)),
            ) => {
                let id =
                    uuid::Uuid::parse_str(s).map_err(|_| crate::ListError::NotAnId(s.clone()))?;
                query.bind(id)
            }
            (_, Some(Value::Text(s))) => query.bind(s.clone()),
            (_, Some(Value::Int(i))) => query.bind(*i),
            (_, Some(Value::Bool(v))) => query.bind(*v),
        };
    }
    let rows = query.fetch_all(pool).await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let mut obj = serde_json::Map::new();
        for (i, c) in plan.columns.iter().enumerate() {
            let v = match c.ty {
                ColumnType::Id
                | ColumnType::Scalar {
                    scalar: Scalar::Uuid,
                } => row
                    .try_get::<Option<uuid::Uuid>, _>(i)?
                    .map_or(J::Null, |u| J::String(u.to_string())),
                ColumnType::Scalar {
                    scalar: Scalar::Bool,
                } => row.try_get::<Option<bool>, _>(i)?.map_or(J::Null, J::Bool),
                ColumnType::Scalar {
                    scalar: Scalar::Json,
                } => row.try_get::<Option<J>, _>(i)?.unwrap_or(J::Null),
                ColumnType::Scalar { scalar } if scalar.is_numeric() => {
                    row.try_get::<Option<i64>, _>(i)?.map_or(J::Null, J::from)
                }
                _ => row
                    .try_get::<Option<String>, _>(i)?
                    .map_or(J::Null, J::String),
            };
            obj.insert(c.name.clone(), v);
        }
        out.push(obj);
    }
    Ok(out)
}
