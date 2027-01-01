//! Atom's Proton project on PostgreSQL: installing it, the caller's
//! context, and running plans.

/// The session lock an Atom process holds while it migrates ("atomapps").
const MIGRATING: i64 = 0x6174_6f6d_6170_7073;

/// Apply the migrations not applied yet, in order, each in a transaction with
/// its row in `app_migrations`; one marked [`NO_TRANSACTION`] runs statement
/// by statement instead, and again from its start if it did not finish.
/// Processes that start together migrate one at a time. Returns the names
/// applied.
///
/// [`NO_TRANSACTION`]: proton_core::migrate::NO_TRANSACTION
pub(crate) async fn migrate(
    pool: &PgPool,
    migrations: &[(String, String)],
) -> Result<Vec<String>, sqlx::Error> {
    // A connection of its own, closed at the end: that frees the lock
    // however this returns.
    let mut conn = pool.acquire().await?.detach();
    // Asking again, not waiting inside PostgreSQL: a waiting query holds a
    // snapshot, which a concurrent index build waits for in turn.
    while !sqlx::query_scalar::<_, bool>("SELECT pg_try_advisory_lock($1)")
        .bind(MIGRATING)
        .fetch_one(&mut conn)
        .await?
    {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    let applied = apply(&mut conn, migrations).await;
    let closed = conn.close().await;
    let applied = applied?;
    closed?;
    Ok(applied)
}

async fn apply(
    conn: &mut PgConnection,
    migrations: &[(String, String)],
) -> Result<Vec<String>, sqlx::Error> {
    let mut ledger = conn.begin().await?;
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS app_migrations (
           name TEXT PRIMARY KEY,
           checksum BYTEA NOT NULL,
           applied_at TIMESTAMPTZ NOT NULL DEFAULT now()
         )",
    )
    .execute(&mut *ledger)
    .await?;
    let legacy = !sqlx::query_scalar::<_, bool>("SELECT EXISTS (SELECT 1 FROM pg_attribute WHERE attrelid = 'app_migrations'::regclass AND attname = 'checksum' AND NOT attisdropped)")
        .fetch_one(&mut *ledger).await?;
    if legacy {
        sqlx::query("ALTER TABLE app_migrations ADD COLUMN checksum BYTEA")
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
        let outside = proton_core::migrate::statements(sql);
        for statement in outside.iter().flatten() {
            sqlx::raw_sql(statement).execute(&mut *conn).await?;
        }
        let mut tx = conn.begin().await?;
        if outside.is_none() {
            sqlx::raw_sql(sql).execute(&mut *tx).await?;
        }
        sqlx::query("INSERT INTO app_migrations (name, checksum) VALUES ($1, $2)")
            .bind(name)
            .bind(crate::history::checksum(sql))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        applied.push(name.clone());
    }
    Ok(applied)
}

use sqlx::{Connection, PgConnection, PgPool};

/// What Atom reads callers through until every reader moves to the kind
/// tables: `entities`, the rows of each kind's table, one after another, so
/// that filters, sorts and joins reach those tables' indexes. What Proton does
/// not hold (attributes) has its default. The view is dropped and created
/// again, in the same batch as its triggers, so its columns can change.
///
/// `FOR UPDATE` on it locks nothing: use [`crate::LOCK_CALLERS`].
pub(crate) fn entities_view(kinds: &[KindTable<'_>], empty: &str, time: &str, id: &str) -> String {
    let rows: Vec<String> = kinds
        .iter()
        .map(|k| {
            let tenant = k
                .tenant_column
                .map_or(id.to_string(), |t| format!("k.\"{t}\""));
            // In the order of the `entities` table this view replaces.
            format!(
                "SELECT k.id, {kind} AS kind, k.name, {tenant} AS tenant_id, k.status, \
                 {empty} AS attributes, k.created_at, {time} AS updated_at, k.deleted_at, \
                 {id} AS deleted_by, k.alias, k.managed_by, k.external_id, k.revision\n\
                 FROM \"{table}\" k",
                kind = format_args!("CAST('{}' AS text)", k.kind),
                table = k.table,
            )
        })
        .collect();
    format!(
        "DROP VIEW IF EXISTS entities;\nCREATE VIEW entities AS\n{};\n",
        rows.join("\nUNION ALL\n")
    )
}

/// One kind of caller and its table.
pub(crate) struct KindTable<'a> {
    pub kind: &'a str,
    pub table: &'a str,
    pub tenant_column: Option<&'a str>,
}

/// Writes through the `entities` view, so Atom's code that still writes
/// `entities` keeps working: an insert registers the caller in `principals`
/// and adds it to its kind's table; an update changes its kind's table; a
/// delete removes it from `principals`, which deletes it everywhere. What
/// Proton does not hold (attributes) is not kept.
fn entities_writes(kinds: &[KindTable<'_>]) -> String {
    let mut insert = String::new();
    let mut update = String::new();
    let mut purge = String::new();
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
            "    IF NEW.kind = '{kind}' THEN\n        INSERT INTO principals (id, kind) VALUES (NEW.id, NEW.kind);\n        INSERT INTO \"{table}\" (id, name, status, managed_by, deleted_at, alias, external_id{tcol})\n        VALUES (NEW.id, NEW.name, NEW.status, NEW.managed_by, NEW.deleted_at, NEW.alias, NEW.external_id{tval});\n        RETURN NEW;\n    END IF;\n",
            kind = k.kind,
            table = k.table,
        ));
        update.push_str(&format!(
            "    IF OLD.kind = '{kind}' THEN\n        UPDATE \"{table}\" SET name = NEW.name, status = NEW.status, managed_by = NEW.managed_by, deleted_at = NEW.deleted_at, alias = NEW.alias, external_id = NEW.external_id{tset}\n        WHERE id = OLD.id;\n        RETURN NEW;\n    END IF;\n",
            kind = k.kind,
            table = k.table,
        ));
        // A caller's row going (with its tenant, say) takes its registry row.
        purge.push_str(&format!(
            "DROP TRIGGER IF EXISTS principal_gone ON \"{table}\";\nCREATE TRIGGER principal_gone AFTER DELETE ON \"{table}\" FOR EACH ROW EXECUTE FUNCTION principal_gone();\n",
            table = k.table,
        ));
        // Every write of a caller counts, through this view or Proton's plans.
        purge.push_str(&format!(
            "DROP TRIGGER IF EXISTS caller_revision ON \"{table}\";\nCREATE TRIGGER caller_revision BEFORE UPDATE ON \"{table}\" FOR EACH ROW EXECUTE FUNCTION caller_revision();\n",
            table = k.table,
        ));
        // A caller holding certificates its tenant's authority issued stays
        // in that tenant.
        if let Some(t) = k.tenant_column {
            purge.push_str(&format!(
                "DROP TRIGGER IF EXISTS issuer_bound_tenant ON \"{table}\";\nCREATE TRIGGER issuer_bound_tenant BEFORE UPDATE OF \"{t}\" ON \"{table}\" FOR EACH ROW EXECUTE FUNCTION prevent_issuer_bound_entity_tenant_change();\n",
                table = k.table,
            ));
        }
    }
    format!(
        r#"CREATE OR REPLACE FUNCTION entities_insert() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.id := COALESCE(NEW.id, gen_random_uuid());
    -- What RETURNING reads back: the view's own values for what it holds.
    NEW.status := COALESCE(NEW.status, 'active');
    NEW.attributes := '{{}}'::jsonb;
    NEW.created_at := COALESCE(NEW.created_at, now());
    NEW.revision := 1;
{insert}    RAISE EXCEPTION 'this app has no callers of kind %', NEW.kind USING ERRCODE = 'AT001';
END;
$$;
CREATE OR REPLACE FUNCTION entities_update() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    -- Writers of a caller serialize on its registry row, which is what
    -- `LOCK_CALLERS` locks (a session being made, say).
    PERFORM 1 FROM principals WHERE id = OLD.id FOR NO KEY UPDATE;
    IF NEW.kind IS DISTINCT FROM OLD.kind THEN
        RAISE EXCEPTION 'a caller''s kind does not change' USING ERRCODE = 'AT001';
    END IF;
    NEW.attributes := '{{}}'::jsonb;
    -- What RETURNING reads back; the caller's table counts the write itself.
    NEW.revision := OLD.revision + 1;
{update}    RETURN NULL;
END;
$$;
CREATE OR REPLACE FUNCTION entities_delete() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM principals WHERE id = OLD.id;
    RETURN OLD;
END;
$$;
DROP TRIGGER IF EXISTS entities_insert ON entities;
DROP TRIGGER IF EXISTS entities_update ON entities;
DROP TRIGGER IF EXISTS entities_delete ON entities;
CREATE TRIGGER entities_insert INSTEAD OF INSERT ON entities FOR EACH ROW EXECUTE FUNCTION entities_insert();
CREATE TRIGGER entities_update INSTEAD OF UPDATE ON entities FOR EACH ROW EXECUTE FUNCTION entities_update();
CREATE TRIGGER entities_delete INSTEAD OF DELETE ON entities FOR EACH ROW EXECUTE FUNCTION entities_delete();
CREATE OR REPLACE FUNCTION caller_revision() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.revision := OLD.revision + 1;
    RETURN NEW;
END;
$$;
CREATE OR REPLACE FUNCTION prevent_issuer_bound_entity_tenant_change() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.tenant_id IS DISTINCT FROM OLD.tenant_id
       AND EXISTS (
           SELECT 1 FROM credentials
           WHERE entity_id = OLD.id AND kind = 'certificate' AND issuer_id IS NOT NULL
       ) THEN
        RAISE EXCEPTION 'entity tenant cannot change while issuer-bound certificates exist'
            USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END;
$$;
CREATE OR REPLACE FUNCTION principal_gone() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM principals WHERE id = OLD.id;
    RETURN NULL;
END;
$$;
{purge}"#
    )
}

/// Put the `entities` view in place over the callers' tables, writable.
pub(crate) async fn entities(pool: &PgPool, kinds: &[KindTable<'_>]) -> Result<(), sqlx::Error> {
    let sql = entities_view(kinds, "'{}'::jsonb", "NULL::timestamptz", "NULL::uuid")
        + &entities_writes(kinds);
    sqlx::raw_sql(&sql).execute(pool).await.map(|_| ())
}

/// Add the platform's one record to `table`, unless it is there.
pub(crate) async fn platform(pool: &PgPool, table: &str) -> Result<(), sqlx::Error> {
    sqlx::query(&format!(
        "INSERT INTO {table} (id) SELECT $1 WHERE NOT EXISTS (SELECT 1 FROM {table} WHERE id = $1)"
    ))
    .bind(crate::PLATFORM)
    .execute(pool)
    .await
    .map(|_| ())
}

/// The caller's kind; in `tenant` whether they are an active member and the
/// roles they hold there; which of `platform`, the platform roles the app's
/// rules name, they hold; and whether the caller (with its own tenant) and
/// `tenant` are active. One round trip.
pub(crate) async fn caller(
    pool: &mut sqlx::PgConnection,
    caller: uuid::Uuid,
    tenant: Option<uuid::Uuid>,
    platform: &[String],
) -> Result<Option<(Caller, bool)>, sqlx::Error> {
    let row: Option<Row> = sqlx::query_as(&caller_sql("(SELECT $2::uuid AS tenant) a"))
        .bind(caller)
        .bind(tenant)
        .bind(platform)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|(_, kind, member, roles, platform, active, zone)| {
        ((kind, member, roles, platform, zone), active)
    }))
}

/// The query behind [`caller`], a row for each tenant of `asked`, which is
/// `a (tenant)` made of `$2`.
fn caller_sql(asked: &str) -> String {
    format!(
        r#"SELECT a.tenant, e.kind,
                  COALESCE(m.status = 'active', false),
                  COALESCE(m.roles, '{{}}'),
                  ARRAY(SELECT pr.role FROM platform_roles pr WHERE pr.principal_id = e.id AND pr.role = ANY($3)),
                  COALESCE(e.status = 'active' AND e.deleted_at IS NULL
                      AND (a.tenant IS NULL OR e.tenant_id IS NULL OR e.tenant_id = a.tenant)
                      AND (e.tenant_id IS NULL OR EXISTS (SELECT 1 FROM tenants h
                           WHERE h.id = e.tenant_id AND h.status = 'active' AND h.deleted_at IS NULL))
                      AND (a.tenant IS NULL OR EXISTS (SELECT 1 FROM tenants t
                           WHERE t.id = a.tenant AND t.status = 'active' AND t.deleted_at IS NULL)), false),
                  (SELECT z.time_zone FROM tenants z WHERE z.id = a.tenant)
           FROM entities e
           CROSS JOIN {asked}
           LEFT JOIN tenant_memberships m ON m.principal_id = e.id AND m.tenant_id = a.tenant
           WHERE e.id = $1"#
    )
}

/// The caller's kind, membership, roles and platform roles, and the time
/// zone of the tenant asked about.
pub(crate) type Caller = (String, bool, Vec<String>, Vec<String>, Option<String>);

/// The tenant asked about, the caller's kind, membership, roles and platform
/// roles, whether the caller, its own tenant, and the tenant asked about are
/// active, and that tenant's time zone.
type Row = (
    Option<uuid::Uuid>,
    String,
    bool,
    Vec<String>,
    Vec<String>,
    bool,
    Option<String>,
);

/// The caller's row, or why the caller is allowed nothing: not registered,
/// or (it, its own tenant, or `tenant`) not active. Lifecycle is Atom's, so
/// every decision of the app, whatever its model, starts here.
pub(crate) fn live(row: Option<(Caller, bool)>) -> Result<Caller, crate::ListError> {
    match row {
        None => Err(crate::ListError::UnknownCaller),
        Some((_, false)) => Err(crate::ListError::Inactive),
        Some((caller, true)) => Ok(caller),
    }
}

/// A scoped token's scopes. A token whose scopes are gone has none, and is
/// allowed nothing.
async fn scopes(
    pool: impl sqlx::PgExecutor<'_>,
    token: uuid::Uuid,
) -> Result<Vec<crate::scopes::ScopeRow>, crate::ListError> {
    let rows: Vec<crate::scopes::Row> = sqlx::query_as(
        "SELECT model, action, tenant_id, record_id FROM access_token_scopes WHERE credential_id = $1",
    )
    .bind(token)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// The caller's access context in `tenant`: kind, membership, roles, now.
pub(crate) async fn context(
    pool: &mut sqlx::PgConnection,
    schema: &proton_core::schema::Schema,
    who: crate::Who,
    tenant: Option<uuid::Uuid>,
) -> Result<proton_core::contract::AccessContext, crate::ListError> {
    // Only the platform roles the rules name matter.
    let named: Vec<String> = schema.platform_roles().into_iter().collect();
    let row = live(self::caller(pool, who.caller, tenant, &named).await?)?;
    let scopes = match who.token {
        Some(token) => Some(scopes(pool, token).await?),
        None => None,
    };
    Ok(access_context(who, tenant, row, scopes.as_deref()))
}

/// [`context`] in each of `tenants` where the caller is allowed anything.
pub(crate) async fn contexts(
    conn: &mut sqlx::PgConnection,
    schema: &proton_core::schema::Schema,
    who: crate::Who,
    tenants: &[Option<uuid::Uuid>],
) -> Result<Vec<proton_core::contract::AccessContext>, crate::ListError> {
    let named: Vec<String> = schema.platform_roles().into_iter().collect();
    let rows: Vec<Row> = sqlx::query_as(&caller_sql("unnest($2::uuid[]) a(tenant)"))
        .bind(who.caller)
        .bind(tenants)
        .bind(named)
        .fetch_all(&mut *conn)
        .await?;
    let scopes = match who.token {
        Some(token) => Some(scopes(conn, token).await?),
        None => None,
    };
    Ok(rows
        .into_iter()
        .filter(|row| row.5)
        .map(|(tenant, kind, member, roles, platform, _, zone)| {
            let row = (kind, member, roles, platform, zone);
            access_context(who, tenant, row, scopes.as_deref())
        })
        .collect())
}

/// The caller's access context from what the database said: their kind,
/// membership, roles and platform roles, and their token's scopes if scoped.
pub(crate) fn access_context(
    who: crate::Who,
    tenant: Option<uuid::Uuid>,
    (kind, member, roles, platform_roles, zone): Caller,
    scopes: Option<&[crate::scopes::ScopeRow]>,
) -> proton_core::contract::AccessContext {
    let caller = who.caller;
    let (scopes, scoped_records) = match scopes {
        Some(rows) => (
            Some(crate::scopes::scopes(rows, tenant)),
            crate::scopes::records(rows, tenant),
        ),
        None => (None, Vec::new()),
    };
    let now = crate::calls::now();
    proton_core::contract::AccessContext {
        caller: proton_core::contract::Caller {
            kind,
            id: proton_core::list::Value::Text(caller.to_string()),
        },
        tenant: tenant.map(|t| proton_core::list::Value::Text(t.to_string())),
        member,
        roles: roles.into_iter().collect(),
        scopes,
        scoped_records,
        now,
        clock: proton_core::clock::Clock::at(now, zone.as_deref()),
        platform_roles: platform_roles.into_iter().collect(),
        context: Default::default(),
    }
}

/// A plan's SQL with its values bound by their types ([`crate::Param`]).
fn bound(
    plan: &proton_core::contract::Plan,
) -> Result<sqlx::query::Query<'_, sqlx::Postgres, sqlx::postgres::PgArguments>, crate::ListError> {
    use crate::Param;
    let mut query = sqlx::query(&plan.sql);
    for p in crate::readable::params(&plan.binds, atom_core::db::DatabaseKind::Postgres)? {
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
    on: impl sqlx::PgExecutor<'_>,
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
/// JSON object keyed by the plan's column names.
pub(crate) async fn run(
    on: impl sqlx::PgExecutor<'_>,
    plan: &proton_core::contract::Plan,
) -> Result<Vec<serde_json::Map<String, serde_json::Value>>, crate::ListError> {
    use proton_core::contract::ColumnType;
    use proton_core::schema::Scalar;
    use serde_json::Value as J;
    use sqlx::Row;

    // PostgreSQL keeps one way for all values of a prepared statement. Planning
    // again takes less than running it the wrong way.
    let query = bound(plan)?.persistent(!plan.depends_on_values());
    let rows = query.fetch_all(on).await?;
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

/// Have `tx` take jobs: read those that are due in the order of the index, and
/// stop. A plan made while few are due reads and sorts all of them, for each
/// claim. And do not wait for the disk: when a crash of the database loses a claim,
/// the job is free again.
pub(crate) async fn claims(tx: &mut PgConnection) -> Result<(), sqlx::Error> {
    let sql = "SELECT set_config('enable_sort', 'off', true),
                      set_config('synchronous_commit', 'off', true)";
    sqlx::query(sql).execute(tx).await.map(drop)
}

/// Whether each of the `columns` of the one row of an access survey is 1.
pub(crate) async fn survey(
    c: &mut sqlx::PgConnection,
    sql: &str,
    columns: usize,
) -> Result<Vec<bool>, sqlx::Error> {
    use sqlx::Row as _;
    // The values are in it, so it is not one to keep prepared.
    let row = sqlx::query(sql).persistent(false).fetch_one(c).await?;
    (0..columns)
        .map(|i| Ok(row.try_get::<i32, _>(i)? == 1))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rules read the calendar in the tenant's time zone.
    #[test]
    fn the_clock_is_the_tenant_time_zones() {
        let who = crate::Who {
            caller: uuid::Uuid::nil(),
            token: None,
        };
        let row = |zone: Option<&str>| {
            (
                "human".to_string(),
                true,
                vec![],
                vec![],
                zone.map(String::from),
            )
        };
        let utc = access_context(who, None, row(None), None);
        assert_eq!(utc.clock, proton_core::clock::Clock::at(utc.now, None));
        let there = access_context(who, None, row(Some("Asia/Kathmandu")), None);
        assert_eq!(
            there.clock,
            proton_core::clock::Clock::at(there.now, Some("Asia/Kathmandu"))
        );
        // Kathmandu is 5:45 ahead: the minute differs from UTC's.
        assert_ne!(there.clock.minute, utc.clock.minute);
    }

    /// Several processes start at once on a migration that builds an index
    /// concurrently, after one was interrupted half way: one of them
    /// finishes it, the others find it done.
    #[tokio::test]
    #[ignore]
    async fn a_concurrent_index_builds_once_and_again_after_an_interruption() {
        if atom_core::db::testing::is_sqlite() {
            return;
        }
        let db = crate::testing::database().await;
        let pool = db.as_postgres();
        let tag = uuid::Uuid::new_v4().simple().to_string();
        let (table, index) = (format!("t_{tag}"), format!("ix_{tag}"));
        // Two equal rows: a unique build fails and leaves its index invalid.
        sqlx::raw_sql(&format!(
            "CREATE TABLE {table} (n INT); INSERT INTO {table} VALUES (1), (1);"
        ))
        .execute(pool)
        .await
        .unwrap();
        let file = |unique: &str| {
            let text = format!(
                "-- proton: no transaction\n-- index\n\nDROP INDEX CONCURRENTLY IF EXISTS {index};\n\nCREATE {unique}INDEX CONCURRENTLY {index}\n  ON {table} (n);\n"
            );
            let mut files = crate::atom_project()
                .unwrap()
                .migrations(db.kind())
                .unwrap();
            files.push((format!("zz_{tag}.sql"), text));
            files
        };
        let valid = || {
            sqlx::query_scalar::<_, bool>(
                "SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass($1)",
            )
            .bind(&index)
            .fetch_optional(pool)
        };
        migrate(pool, &file("UNIQUE ")).await.unwrap_err();
        assert_eq!(valid().await.unwrap(), Some(false));

        // The failure freed the lock; now several at once, each with one
        // connection.
        let files = file("");
        let start = || async {
            let db = db
                .with_max_connections(1, &atom_core::db::testing::pool_config())
                .await
                .unwrap();
            migrate(db.as_postgres(), &files).await.unwrap().len()
        };
        let (a, b, c) = tokio::join!(start(), start(), start());
        let applied = a + b + c;
        assert_eq!(applied, 1, "one of them applied it");
        assert_eq!(valid().await.unwrap(), Some(true));
        sqlx::query("DELETE FROM app_migrations WHERE name = $1")
            .bind(format!("zz_{tag}.sql"))
            .execute(pool)
            .await
            .unwrap();
        sqlx::raw_sql(&format!("DROP TABLE {table};"))
            .execute(pool)
            .await
            .unwrap();
    }
}
