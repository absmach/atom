//! The app's data-model migrations on SQLite.

use sqlx::{Connection, SqlitePool};

/// Apply the migrations not applied yet, in order, each in a transaction with
/// its row in `app_migrations`. Returns the names applied.
pub(crate) async fn migrate(
    pool: &SqlitePool,
    migrations: &[(String, String)],
) -> Result<Vec<String>, sqlx::Error> {
    let mut ledger = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS app_migrations (
           name TEXT PRIMARY KEY,
           checksum BLOB NOT NULL,
           applied_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f', 'now') || '000Z')
         )",
    )
    .execute(&mut *ledger)
    .await?;
    let legacy = !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM pragma_table_info('app_migrations') WHERE name = 'checksum')",
    )
    .fetch_one(&mut *ledger)
    .await?;
    if legacy {
        sqlx::query("ALTER TABLE app_migrations ADD COLUMN checksum BLOB")
            .execute(&mut *ledger)
            .await?;
    }
    let mut done = sqlx::query_as("SELECT name, checksum FROM app_migrations")
        .fetch_all(&mut *ledger)
        .await?;
    crate::history::verify(migrations, &mut done, legacy)?;
    crate::history::reviewed(&migrations[done.len()..])?;
    if legacy {
        for (name, sql) in &migrations[..done.len()] {
            sqlx::query("UPDATE app_migrations SET checksum = $1 WHERE name = $2")
                .bind(crate::history::checksum(sql))
                .bind(name)
                .execute(&mut *ledger)
                .await?;
        }
    }
    ledger.commit().await?;
    let mut applied = Vec::new();
    for (name, sql) in &migrations[done.len()..] {
        // A table rebuild must disable foreign keys before BEGIN. Otherwise
        // dropping the old table also deletes its dependent rows.
        let rebuild = sql
            .lines()
            .any(|l| l.trim() == "PRAGMA foreign_keys = OFF;");
        let mut conn = pool.acquire().await?;
        // Copying a large table writes its random ids all over their index:
        // with 64 MB at hand, a million rows take half the time.
        let cache: i64 = sqlx::query_scalar("PRAGMA cache_size")
            .fetch_one(&mut *conn)
            .await?;
        sqlx::raw_sql("PRAGMA cache_size = -64000")
            .execute(&mut *conn)
            .await?;
        if rebuild {
            sqlx::query("PRAGMA foreign_keys = OFF")
                .execute(&mut *conn)
                .await?;
        }
        let result = async {
            let mut tx = conn.begin().await?;
            sqlx::raw_sql(sql).execute(&mut *tx).await?;
            if rebuild
                && sqlx::query("PRAGMA foreign_key_check")
                    .fetch_optional(&mut *tx)
                    .await?
                    .is_some()
            {
                return Err(sqlx::Error::Protocol(format!(
                    "foreign key violation after {name}"
                )));
            }
            sqlx::query("INSERT INTO app_migrations (name, checksum) VALUES ($1, $2)")
                .bind(name)
                .bind(crate::history::checksum(sql))
                .execute(&mut *tx)
                .await?;
            tx.commit().await
        }
        .await;
        if rebuild {
            if let Err(e) =
                sqlx::raw_sql("PRAGMA legacy_alter_table = OFF; PRAGMA foreign_keys = ON;")
                    .execute(&mut *conn)
                    .await
            {
                conn.close_on_drop();
                return Err(e);
            }
        }
        sqlx::raw_sql(&format!("PRAGMA cache_size = {cache}"))
            .execute(&mut *conn)
            .await?;
        result?;
        applied.push(name.clone());
    }
    Ok(applied)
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
    let sql =
        crate::postgres::entities_view(kinds, "'{}'", "NULL", "NULL") + &entities_writes(kinds);
    sqlx::raw_sql(&sql).execute(pool).await.map(|_| ())
}

/// Add the platform's one record to `table`, unless it is there.
pub(crate) async fn platform(pool: &SqlitePool, table: &str) -> Result<(), sqlx::Error> {
    sqlx::query(&format!(
        "INSERT INTO {table} (id) SELECT $1 WHERE NOT EXISTS (SELECT 1 FROM {table} WHERE id = $1)"
    ))
    .bind(crate::PLATFORM)
    .execute(pool)
    .await
    .map(|_| ())
}

/// The caller's kind; in `tenant` whether they are an active member and the
/// roles they hold there; which of `platform` they hold; and whether the
/// caller and `tenant` are active. As on PostgreSQL (`postgres::caller`), one
/// round trip.
async fn caller(
    pool: &mut sqlx::SqliteConnection,
    caller: uuid::Uuid,
    tenant: Option<uuid::Uuid>,
    platform: &[String],
) -> Result<Option<(crate::postgres::Caller, bool)>, sqlx::Error> {
    let row: Option<Row> = sqlx::query_as(&caller_sql("(SELECT ?2 AS tenant) a"))
        .bind(caller)
        .bind(tenant)
        .bind(serde_json::to_string(platform).expect("strings serialize"))
        .fetch_optional(pool)
        .await?;
    Ok(row.map(parsed).map(|(_, caller, active)| (caller, active)))
}

/// As on PostgreSQL (`postgres::Row`), with roles as JSON.
type Row = (
    Option<uuid::Uuid>,
    String,
    bool,
    String,
    String,
    bool,
    Option<String>,
);

/// A row's tenant, caller, and whether they are active.
fn parsed(row: Row) -> (Option<uuid::Uuid>, crate::postgres::Caller, bool) {
    let strings = |s: &str| serde_json::from_str::<Vec<String>>(s).unwrap_or_default();
    let (tenant, kind, member, roles, platform, active, zone) = row;
    let caller = (kind, member, strings(&roles), strings(&platform), zone);
    (tenant, caller, active)
}

/// The query behind [`caller`], a row for each tenant of `asked`, which is
/// `a (tenant)` made of `?2`.
pub(crate) fn caller_sql(asked: &str) -> String {
    format!(
        r#"SELECT a.tenant, e.kind,
                  COALESCE(m.status = 'active', 0),
                  COALESCE(m.roles, '[]'),
                  (SELECT json_group_array(pr.role) FROM platform_roles pr
                   WHERE pr.principal_id = e.id AND pr.role IN (SELECT value FROM json_each(?3))),
                  COALESCE(e.status = 'active' AND e.deleted_at IS NULL
                      AND (a.tenant IS NULL OR e.tenant_id IS NULL OR e.tenant_id = a.tenant)
                      AND (e.tenant_id IS NULL OR EXISTS (SELECT 1 FROM tenants h
                           WHERE h.id = e.tenant_id AND h.status = 'active' AND h.deleted_at IS NULL))
                      AND (a.tenant IS NULL OR EXISTS (SELECT 1 FROM tenants t
                           WHERE t.id = a.tenant AND t.status = 'active' AND t.deleted_at IS NULL)), 0),
                  (SELECT z.time_zone FROM tenants z WHERE z.id = a.tenant)
           FROM entities e
           CROSS JOIN {asked}
           LEFT JOIN tenant_memberships m ON m.principal_id = e.id AND m.tenant_id = a.tenant
           WHERE e.id = ?1"#
    )
}

/// A scoped token's scopes. A token whose scopes are gone has none, and is
/// allowed nothing.
async fn scopes(
    pool: impl sqlx::SqliteExecutor<'_>,
    token: uuid::Uuid,
) -> Result<Vec<crate::scopes::ScopeRow>, sqlx::Error> {
    let rows: Vec<crate::scopes::Row> = sqlx::query_as(
        "SELECT model, action, tenant_id, record_id FROM access_token_scopes WHERE credential_id = ?1",
    )
    .bind(token)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// The caller's access context in `tenant`, as on PostgreSQL.
pub(crate) async fn context(
    pool: &mut sqlx::SqliteConnection,
    schema: &proton_core::schema::Schema,
    who: crate::Who,
    tenant: Option<uuid::Uuid>,
) -> Result<proton_core::contract::AccessContext, crate::ListError> {
    let named: Vec<String> = schema.platform_roles().into_iter().collect();
    let row = crate::postgres::live(caller(pool, who.caller, tenant, &named).await?)?;
    let scopes = match who.token {
        Some(token) => Some(scopes(pool, token).await?),
        None => None,
    };
    let scopes = scopes.as_deref();
    Ok(crate::postgres::access_context(who, tenant, row, scopes))
}

/// [`context`] in each of `tenants` where the caller is allowed anything.
pub(crate) async fn contexts(
    conn: &mut sqlx::SqliteConnection,
    schema: &proton_core::schema::Schema,
    who: crate::Who,
    tenants: &[Option<uuid::Uuid>],
) -> Result<Vec<proton_core::contract::AccessContext>, crate::ListError> {
    let json = |v: serde_json::Value| v.to_string();
    let hex: Vec<Option<String>> = tenants
        .iter()
        .map(|t| t.map(|t| t.simple().to_string()))
        .collect();
    let rows: Vec<Row> = sqlx::query_as(&caller_sql(
        "(SELECT unhex(value) AS tenant FROM json_each(?2)) a",
    ))
    .bind(who.caller)
    .bind(json(hex.into()))
    .bind(json(schema.platform_roles().into_iter().collect()))
    .fetch_all(&mut *conn)
    .await?;
    let scopes = match who.token {
        Some(token) => Some(scopes(conn, token).await?),
        None => None,
    };
    Ok(rows
        .into_iter()
        .map(parsed)
        .filter(|(_, _, active)| *active)
        .map(|(tenant, row, _)| {
            crate::postgres::access_context(who, tenant, row, scopes.as_deref())
        })
        .collect())
}

/// A plan's SQL with its values bound by their types ([`crate::Param`]).
fn bound(
    plan: &proton_core::contract::Plan,
) -> Result<sqlx::query::Query<'_, sqlx::Sqlite, sqlx::sqlite::SqliteArguments<'_>>, crate::ListError>
{
    use crate::Param;
    let mut query = sqlx::query(&plan.sql);
    for p in crate::readable::params(&plan.binds, atom_core::db::DatabaseKind::Sqlite)? {
        query = match p {
            Param::Uuid(v) => query.bind(v),
            Param::Bool(v) => query.bind(v),
            Param::Int(v) => query.bind(v),
            Param::Text(v) => query.bind(v),
            Param::Json(v) => query.bind(v),
        };
    }
    Ok(query)
}

/// Run a write plan; the ids it returns (one when it wrote).
pub(crate) async fn run_returning_id(
    on: impl sqlx::SqliteExecutor<'_>,
    plan: &proton_core::contract::Plan,
) -> Result<Vec<uuid::Uuid>, crate::ListError> {
    use sqlx::Row;
    let rows = bound(plan)?.fetch_all(on).await?;
    Ok(rows
        .iter()
        .filter_map(|r| r.try_get::<uuid::Uuid, _>(0).ok())
        .collect())
}

/// Bind a plan's values by their types and run it; each row comes back as a
/// JSON object keyed by the plan's column names, as on PostgreSQL.
pub(crate) async fn run(
    on: impl sqlx::SqliteExecutor<'_>,
    plan: &proton_core::contract::Plan,
) -> Result<Vec<serde_json::Map<String, serde_json::Value>>, crate::ListError> {
    use proton_core::contract::ColumnType;
    use proton_core::schema::Scalar;
    use serde_json::Value as J;
    use sqlx::Row;

    let rows = bound(plan)?.fetch_all(on).await?;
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
                } => row.try_get::<Option<String>, _>(i)?.map_or(J::Null, |s| {
                    serde_json::from_str(&s).unwrap_or(J::String(s))
                }),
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

/// Whether each of the `columns` of the one row of an access survey is 1.
pub(crate) async fn survey(
    c: &mut sqlx::SqliteConnection,
    sql: &str,
    columns: usize,
) -> Result<Vec<bool>, sqlx::Error> {
    use sqlx::Row as _;
    // The values are in it, so it is not one to keep prepared.
    let row = sqlx::query(sql).persistent(false).fetch_one(c).await?;
    (0..columns)
        .map(|i| Ok(row.try_get::<i64, _>(i)? == 1))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn rebuild_preserves_children_and_rolls_back_invalid_foreign_keys() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        let mut files = vec![
            (
                "001.sql".into(),
                "CREATE TABLE parent (id INTEGER PRIMARY KEY);
                 CREATE TABLE child (p INTEGER REFERENCES parent ON DELETE CASCADE);
                 INSERT INTO parent VALUES (1);
                 INSERT INTO child VALUES (1);"
                    .into(),
            ),
            (
                "002.sql".into(),
                "PRAGMA foreign_keys = OFF;
                 CREATE TABLE replacement (id INTEGER PRIMARY KEY);
                 INSERT INTO replacement SELECT * FROM parent;
                 DROP TABLE parent;
                 ALTER TABLE replacement RENAME TO parent;"
                    .into(),
            ),
        ];
        migrate(&pool, &files).await.unwrap();
        files.push((
            "003.sql".into(),
            "PRAGMA foreign_keys = OFF;
             DELETE FROM parent;"
                .into(),
        ));
        assert!(migrate(&pool, &files)
            .await
            .unwrap_err()
            .to_string()
            .contains("foreign key violation"));
        for sql in [
            "PRAGMA foreign_keys",
            "SELECT count(*) FROM child JOIN parent ON child.p = parent.id",
        ] {
            assert_eq!(
                sqlx::query_scalar::<_, i64>(sql)
                    .fetch_one(&pool)
                    .await
                    .unwrap(),
                1
            );
        }
    }

    #[tokio::test]
    async fn legacy_history_is_baselined_once_before_new_migrations() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::raw_sql(
            "CREATE TABLE app_migrations (name TEXT PRIMARY KEY);
             INSERT INTO app_migrations VALUES ('001.sql');
             CREATE TABLE original (id INTEGER);",
        )
        .execute(&pool)
        .await
        .unwrap();
        let mut files = vec![
            (
                "001.sql".into(),
                "CREATE TABLE original (id INTEGER);".into(),
            ),
            ("002.sql".into(), "CREATE TABLE second (id INTEGER);".into()),
        ];
        assert_eq!(migrate(&pool, &files).await.unwrap(), ["002.sql"]);
        assert!(migrate(&pool, &files).await.unwrap().is_empty());
        files[0].1.push_str(" -- edited");
        files.push(("003.sql".into(), "DROP TABLE original;".into()));
        assert!(migrate(&pool, &files)
            .await
            .unwrap_err()
            .to_string()
            .contains("001.sql"));
        sqlx::query("SELECT id FROM original")
            .execute(&pool)
            .await
            .unwrap();
    }
}
