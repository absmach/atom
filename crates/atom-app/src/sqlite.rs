//! The app's data-model migrations on SQLite.

use sqlx::SqlitePool;

/// Apply the migrations not applied yet, in order, each in a transaction with
/// its row in `app_migrations`. Returns the names applied.
pub(crate) async fn migrate(
    pool: &SqlitePool,
    migrations: &[(String, String)],
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS app_migrations (
           name TEXT PRIMARY KEY,
           applied_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z')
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

/// What Atom reads callers through on SQLite, as on PostgreSQL (see
/// `postgres::entities_view`): `entities`, a view over `principals`, each
/// column the caller's own from its kind's table; what Proton does not hold
/// (attributes, profiles) has its default.
fn entities_view(kinds: &[crate::postgres::KindTable<'_>]) -> String {
    let own = |col: &str| {
        let parts: Vec<String> = kinds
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
        // COALESCE needs two arguments; one kind is its own value.
        match parts.len() {
            1 => parts[0].clone(),
            _ => format!("COALESCE({})", parts.join(", ")),
        }
    };
    let columns = [
        "p.id".to_string(),
        "p.kind".to_string(),
        format!("{} AS name", own("name")),
        format!("{} AS tenant_id", own("tenant_id")),
        format!("{} AS status", own("status")),
        "'{}' AS attributes".to_string(),
        "NULL AS profile_id".to_string(),
        "NULL AS profile_version_id".to_string(),
        format!("{} AS created_at", own("created_at")),
        "NULL AS updated_at".to_string(),
        format!("{} AS deleted_at", own("deleted_at")),
        "NULL AS deleted_by".to_string(),
        format!("{} AS alias", own("alias")),
        format!("{} AS managed_by", own("managed_by")),
        format!("{} AS external_id", own("external_id")),
        format!("{} AS revision", own("revision")),
    ];
    format!(
        "DROP VIEW IF EXISTS entities;\nCREATE VIEW entities AS\nSELECT {}\nFROM principals p;\n",
        columns.join(",\n       ")
    )
}

/// Writes through the `entities` view, as on PostgreSQL: an insert registers
/// the caller in `principals` and adds it to its kind's table, an update
/// changes its kind's table, a delete removes it from `principals`. SQLite
/// triggers cannot assign to NEW, so the defaults PostgreSQL fills in are the
/// kind table's, and `INSERT ... RETURNING` on the view gives back only what
/// was written: read the caller back instead.
fn entities_writes(kinds: &[crate::postgres::KindTable<'_>]) -> String {
    let known: Vec<String> = kinds.iter().map(|k| format!("'{}'", k.kind)).collect();
    let mut insert = String::new();
    let mut update = String::new();
    let mut tables = String::new();
    for k in kinds {
        let (tcol, tval, tset) = match k.tenant_column {
            Some(t) => (
                format!(", \"{t}\""),
                ", NEW.tenant_id",
                format!(", \"{t}\" = NEW.tenant_id"),
            ),
            None => (String::new(), "", String::new()),
        };
        insert.push_str(&format!(
            "    INSERT INTO \"{table}\" (id, name, status, managed_by, deleted_at, alias, external_id{tcol})\n    SELECT p.id, NEW.name, COALESCE(NEW.status, 'active'), NEW.managed_by, NEW.deleted_at, NEW.alias, NEW.external_id{tval}\n    FROM principals p WHERE NEW.kind = '{kind}' AND p.rowid = last_insert_rowid();\n",
            kind = k.kind,
            table = k.table,
        ));
        update.push_str(&format!(
            "    UPDATE \"{table}\" SET name = NEW.name, status = NEW.status, managed_by = NEW.managed_by, deleted_at = NEW.deleted_at, alias = NEW.alias, external_id = NEW.external_id{tset}\n    WHERE id = OLD.id AND OLD.kind = '{kind}';\n",
            kind = k.kind,
            table = k.table,
        ));
        let table = k.table;
        // A caller's row going (with its tenant, say) takes its registry row;
        // every write of a caller counts, through this view or Proton's plans.
        tables.push_str(&format!(
            "DROP TRIGGER IF EXISTS \"{table}_principal_gone\";\nCREATE TRIGGER \"{table}_principal_gone\" AFTER DELETE ON \"{table}\" FOR EACH ROW\nBEGIN\n    DELETE FROM principals WHERE id = OLD.id;\nEND;\nDROP TRIGGER IF EXISTS \"{table}_revision\";\nCREATE TRIGGER \"{table}_revision\" AFTER UPDATE ON \"{table}\" FOR EACH ROW WHEN NEW.revision = OLD.revision\nBEGIN\n    UPDATE \"{table}\" SET revision = OLD.revision + 1 WHERE id = NEW.id;\nEND;\n"
        ));
        // A caller holding certificates its tenant's authority issued stays
        // in that tenant.
        if let Some(t) = k.tenant_column {
            tables.push_str(&format!(
                "DROP TRIGGER IF EXISTS \"{table}_issuer_bound_tenant\";\nCREATE TRIGGER \"{table}_issuer_bound_tenant\" BEFORE UPDATE OF \"{t}\" ON \"{table}\" FOR EACH ROW WHEN NEW.\"{t}\" IS NOT OLD.\"{t}\"\nBEGIN\n    SELECT RAISE(ABORT, 'entity tenant cannot change while issuer-bound certificates exist')\n    WHERE EXISTS (SELECT 1 FROM credentials WHERE entity_id = OLD.id AND kind = 'certificate' AND issuer_id IS NOT NULL);\nEND;\n"
            ));
        }
    }
    format!(
        r#"CREATE TRIGGER entities_insert INSTEAD OF INSERT ON entities FOR EACH ROW
BEGIN
    SELECT RAISE(ABORT, 'this app has no callers of this kind') WHERE NEW.kind NOT IN ({known});
    INSERT INTO principals (id, kind)
    VALUES (COALESCE(NEW.id, unhex(hex(randomblob(6)) || '4' || substr(hex(randomblob(2)), 2) || substr('89AB', 1 + (random() & 3), 1) || substr(hex(randomblob(2)), 2) || hex(randomblob(6)))), NEW.kind);
{insert}END;
CREATE TRIGGER entities_update INSTEAD OF UPDATE ON entities FOR EACH ROW
BEGIN
    SELECT RAISE(ABORT, 'a caller''s kind does not change') WHERE NEW.kind IS NOT OLD.kind;
{update}END;
CREATE TRIGGER entities_delete INSTEAD OF DELETE ON entities FOR EACH ROW
BEGIN
    DELETE FROM principals WHERE id = OLD.id;
END;
{tables}"#,
        known = known.join(", ")
    )
}

/// Put the `entities` view in place over the callers' tables, writable.
pub(crate) async fn entities(
    pool: &SqlitePool,
    kinds: &[crate::postgres::KindTable<'_>],
) -> Result<(), sqlx::Error> {
    let sql = entities_view(kinds) + &entities_writes(kinds);
    sqlx::raw_sql(&sql).execute(pool).await.map(|_| ())
}

/// The caller's kind; in `tenant` whether they are an active member and the
/// roles they hold there; and which of `platform` they hold, assigned outside
/// any tenant to them or to an active group they are in. As on PostgreSQL
/// (`postgres::caller`), one round trip.
async fn caller(
    pool: &SqlitePool,
    caller: uuid::Uuid,
    tenant: Option<uuid::Uuid>,
    platform: &[String],
) -> Result<Option<(String, bool, Vec<String>, Vec<String>)>, sqlx::Error> {
    let row: Option<(String, bool, String, String)> = sqlx::query_as(
        r#"SELECT p.kind,
                  COALESCE(m.status = 'active', 0),
                  COALESCE(m.roles, '[]'),
                  (WITH RECURSIVE held(id) AS (
                       SELECT gm.group_id FROM group_members gm
                       JOIN groups g ON g.id = gm.group_id AND g.status = 'active' AND g.deleted_at IS NULL
                       WHERE gm.entity_id = p.id
                       UNION
                       SELECT gh.parent_id FROM group_hierarchy gh
                       JOIN held ON held.id = gh.child_id
                       JOIN groups g ON g.id = gh.parent_id AND g.status = 'active' AND g.deleted_at IS NULL
                   )
                   SELECT json_group_array(DISTINCT r.name)
                   FROM role_assignments ra
                   JOIN roles r ON r.id = ra.role_id AND r.deleted_at IS NULL
                   WHERE ra.tenant_id IS NULL
                     AND r.name IN (SELECT value FROM json_each(?3))
                     AND ((ra.subject_kind = 'entity' AND ra.subject_id = p.id)
                          OR (ra.subject_kind = 'group' AND ra.subject_id IN (SELECT id FROM held))))
           FROM principals p
           LEFT JOIN tenant_memberships m ON m.principal_id = p.id AND m.tenant_id = ?2
           WHERE p.id = ?1"#,
    )
    .bind(caller)
    .bind(tenant)
    .bind(serde_json::to_string(platform).expect("strings serialize"))
    .fetch_optional(pool)
    .await?;
    let strings = |s: &str| serde_json::from_str::<Vec<String>>(s).unwrap_or_default();
    Ok(row.map(|(kind, member, roles, platform)| (kind, member, strings(&roles), strings(&platform))))
}

/// The limits of a scoped token's ceiling, one row per action.
async fn limits(
    pool: &SqlitePool,
    token: uuid::Uuid,
) -> Result<Vec<crate::scopes::Limit>, sqlx::Error> {
    let rows: Vec<crate::postgres::LimitRow> = sqlx::query_as(
        r#"SELECT l.scope_mode, l.tenant_id, l.object_kind, l.object_type, l.object_id, a.name
           FROM credential_permission_limits l
           JOIN credential_permission_limit_actions la ON la.limit_id = l.id
           JOIN actions a ON a.id = la.action_id
           WHERE l.credential_id = ?1"#,
    )
    .bind(token)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(mode, tenant, kind, object_type, object, action)| crate::scopes::Limit {
                mode,
                tenant,
                kind,
                object_type,
                object,
                action,
            },
        )
        .collect())
}

/// The caller's access context in `tenant`, as on PostgreSQL.
pub(crate) async fn context(
    pool: &SqlitePool,
    schema: &proton_core::schema::Schema,
    who: crate::Who,
    tenant: Option<uuid::Uuid>,
) -> Result<proton_core::contract::AccessContext, crate::ListError> {
    let named: Vec<String> = schema.platform_roles().into_iter().collect();
    let row = caller(pool, who.caller, tenant, &named)
        .await?
        .ok_or(crate::ListError::UnknownCaller)?;
    let limits = match who.token {
        Some(token) => Some(limits(pool, token).await?),
        None => None,
    };
    Ok(crate::postgres::access_context(
        schema, who, tenant, row, limits,
    ))
}

/// A plan's SQL with its values bound by their types: ids as SQLite keeps
/// them (16-byte blobs), JSON as text, booleans as integers.
fn bound(
    plan: &proton_core::contract::Plan,
) -> Result<sqlx::query::Query<'_, sqlx::Sqlite, sqlx::sqlite::SqliteArguments<'_>>, crate::ListError>
{
    use proton_core::contract::ColumnType;
    use proton_core::list::Value;
    use proton_core::schema::Scalar;

    let uuid =
        |s: &String| uuid::Uuid::parse_str(s).map_err(|_| crate::ListError::NotAnId(s.clone()));
    let mut query = sqlx::query(&plan.sql);
    for b in &plan.binds {
        query = match (b.ty, &b.value) {
            (
                ColumnType::Id
                | ColumnType::Scalar {
                    scalar: Scalar::Uuid,
                },
                None,
            ) => query.bind(None::<uuid::Uuid>),
            (
                ColumnType::Scalar {
                    scalar: Scalar::Bool,
                },
                None,
            ) => query.bind(None::<bool>),
            (ColumnType::Scalar { scalar }, None) if scalar.is_numeric() => query.bind(None::<i64>),
            (_, None) => query.bind(None::<String>),
            (
                ColumnType::Id
                | ColumnType::Scalar {
                    scalar: Scalar::Uuid,
                },
                Some(Value::Text(s)),
            ) => query.bind(uuid(s)?),
            (ColumnType::Id, Some(other)) => {
                return Err(crate::ListError::NotAnId(format!("{other:?}")))
            }
            (_, Some(Value::Text(s))) => query.bind(s.clone()),
            (_, Some(Value::Int(i))) => query.bind(*i),
            (_, Some(Value::Bool(v))) => query.bind(*v),
        };
    }
    Ok(query)
}

/// Run a write plan; the ids it returns (one when it wrote).
pub(crate) async fn run_returning_id(
    pool: &SqlitePool,
    plan: &proton_core::contract::Plan,
) -> Result<Vec<uuid::Uuid>, crate::ListError> {
    use sqlx::Row;
    let rows = bound(plan)?.fetch_all(pool).await?;
    Ok(rows
        .iter()
        .filter_map(|r| r.try_get::<uuid::Uuid, _>(0).ok())
        .collect())
}

/// Bind a plan's values by their types and run it; each row comes back as a
/// JSON object keyed by the plan's column names, as on PostgreSQL.
pub(crate) async fn run(
    pool: &SqlitePool,
    plan: &proton_core::contract::Plan,
) -> Result<Vec<serde_json::Map<String, serde_json::Value>>, crate::ListError> {
    use proton_core::contract::ColumnType;
    use proton_core::schema::Scalar;
    use serde_json::Value as J;
    use sqlx::Row;

    let rows = bound(plan)?.fetch_all(pool).await?;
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
                } => row
                    .try_get::<Option<String>, _>(i)?
                    .map_or(J::Null, |s| serde_json::from_str(&s).unwrap_or(J::String(s))),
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
