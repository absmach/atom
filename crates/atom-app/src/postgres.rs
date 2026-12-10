//! Atom's Proton project on PostgreSQL: installing it, the caller's
//! context, and running plans.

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
/// caller's own, from its kind's table; what Proton does not hold
/// (attributes, profiles) has its default. It selects from `principals` alone,
/// so `FOR UPDATE` on it locks the caller's registry row.
fn entities_view(kinds: &[KindTable<'_>]) -> String {
    // The caller's own value, from whichever kind table holds it.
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
        format!("COALESCE({})", parts.join(", "))
    };
    // In the order of the `entities` table this view replaces.
    let columns = [
        "p.id".to_string(),
        "p.kind".to_string(),
        format!("{} AS name", own("name")),
        format!("{} AS tenant_id", own("tenant_id")),
        format!("{} AS status", own("status")),
        "'{}'::jsonb AS attributes".to_string(),
        "NULL::uuid AS profile_id".to_string(),
        "NULL::uuid AS profile_version_id".to_string(),
        format!("{} AS created_at", own("created_at")),
        "NULL::timestamptz AS updated_at".to_string(),
        format!("{} AS deleted_at", own("deleted_at")),
        "NULL::uuid AS deleted_by".to_string(),
        format!("{} AS alias", own("alias")),
        format!("{} AS managed_by", own("managed_by")),
        format!("{} AS external_id", own("external_id")),
        format!("{} AS revision", own("revision")),
    ];
    format!(
        "CREATE OR REPLACE VIEW entities AS\nSELECT {}\nFROM principals p;\n",
        columns.join(",\n       ")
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
/// Proton does not hold (attributes, profiles) is not kept.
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
    -- `FOR UPDATE` on this view locks (a session being made, say).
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
    let sql = entities_view(kinds) + &entities_writes(kinds);
    sqlx::raw_sql(&sql).execute(pool).await.map(|_| ())
}

/// The caller's kind; in `tenant` whether they are an active member and the
/// roles they hold there; and which of `platform`, the platform roles the
/// app's rules name, they hold: assigned outside any tenant, to them or to an
/// active group they are in. One round trip.
pub(crate) async fn caller(
    pool: &PgPool,
    caller: uuid::Uuid,
    tenant: Option<uuid::Uuid>,
    platform: &[String],
) -> Result<Option<(String, bool, Vec<String>, Vec<String>)>, sqlx::Error> {
    sqlx::query_as(
        r#"SELECT p.kind,
                  COALESCE(m.status = 'active', false),
                  COALESCE(m.roles, '{}'),
                  CASE WHEN cardinality($3::text[]) = 0 THEN '{}'::text[] ELSE ARRAY(
                      WITH RECURSIVE held(id) AS (
                          SELECT gm.group_id FROM group_members gm
                          JOIN groups g ON g.id = gm.group_id AND g.status = 'active' AND g.deleted_at IS NULL
                          WHERE gm.entity_id = p.id
                          UNION
                          SELECT gh.parent_id FROM group_hierarchy gh
                          JOIN held ON held.id = gh.child_id
                          JOIN groups g ON g.id = gh.parent_id AND g.status = 'active' AND g.deleted_at IS NULL
                      )
                      SELECT DISTINCT r.name
                      FROM role_assignments ra
                      JOIN roles r ON r.id = ra.role_id AND r.deleted_at IS NULL
                      WHERE ra.tenant_id IS NULL
                        AND r.name = ANY($3)
                        AND ((ra.subject_kind = 'entity' AND ra.subject_id = p.id)
                             OR (ra.subject_kind = 'group' AND ra.subject_id IN (SELECT id FROM held)))
                  ) END
           FROM principals p
           LEFT JOIN tenant_memberships m ON m.principal_id = p.id AND m.tenant_id = $2
           WHERE p.id = $1"#,
    )
    .bind(caller)
    .bind(tenant)
    .bind(platform)
    .fetch_optional(pool)
    .await
}

/// A limit's scope mode, tenant, kind, type, object and action name.
pub(crate) type LimitRow = (
    String,
    Option<uuid::Uuid>,
    Option<String>,
    Option<String>,
    Option<uuid::Uuid>,
    String,
);

/// The limits of a scoped token's ceiling, one row per action. A token whose
/// limits are gone has none, and is allowed nothing.
async fn limits(
    pool: &PgPool,
    token: uuid::Uuid,
) -> Result<Vec<crate::scopes::Limit>, crate::ListError> {
    let rows: Vec<LimitRow> = sqlx::query_as(
        r#"SELECT l.scope_mode, l.tenant_id, l.object_kind, l.object_type, l.object_id, a.name
           FROM credential_permission_limits l
           JOIN credential_permission_limit_actions la ON la.limit_id = l.id
           JOIN actions a ON a.id = la.action_id
           WHERE l.credential_id = $1"#,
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

/// The caller's access context in `tenant`: kind, membership, roles, now.
pub(crate) async fn context(
    pool: &PgPool,
    schema: &proton_core::schema::Schema,
    who: crate::Who,
    tenant: Option<uuid::Uuid>,
) -> Result<proton_core::contract::AccessContext, crate::ListError> {
    // Only the platform roles the rules name matter.
    let named: Vec<String> = schema.platform_roles().into_iter().collect();
    let row = self::caller(pool, who.caller, tenant, &named)
        .await?
        .ok_or(crate::ListError::UnknownCaller)?;
    let limits = match who.token {
        Some(token) => Some(limits(pool, token).await?),
        None => None,
    };
    Ok(access_context(schema, who, tenant, row, limits))
}

/// The caller's access context from what the database said: their kind,
/// membership, roles and platform roles, and their token's limits if scoped.
pub(crate) fn access_context(
    schema: &proton_core::schema::Schema,
    who: crate::Who,
    tenant: Option<uuid::Uuid>,
    (kind, member, roles, platform_roles): (String, bool, Vec<String>, Vec<String>),
    limits: Option<Vec<crate::scopes::Limit>>,
) -> proton_core::contract::AccessContext {
    let caller = who.caller;
    let (scopes, scoped_records) = match limits {
        Some(limits) => (
            Some(crate::scopes::scopes(schema, &limits, tenant)),
            crate::scopes::records(&limits),
        ),
        None => (None, Vec::new()),
    };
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
        now: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64),
        platform_roles: platform_roles.into_iter().collect(),
        context: Default::default(),
    }
}

/// A plan's SQL with its values bound by their types: a NULL as its column's
/// type, so an `INSERT ... SELECT` takes it.
fn bound(
    plan: &proton_core::contract::Plan,
) -> Result<sqlx::query::Query<'_, sqlx::Postgres, sqlx::postgres::PgArguments>, crate::ListError> {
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
            (
                ColumnType::Scalar {
                    scalar: Scalar::Json,
                },
                None,
            ) => query.bind(None::<serde_json::Value>),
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
            (
                ColumnType::Scalar {
                    scalar: Scalar::Json,
                },
                Some(Value::Text(s)),
            ) => {
                let v: serde_json::Value = serde_json::from_str(s)
                    .map_err(|e| crate::ListError::Plan(format!("not JSON: {e}")))?;
                query.bind(v)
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
    pool: &PgPool,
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
/// JSON object keyed by the plan's column names.
pub(crate) async fn run(
    pool: &PgPool,
    plan: &proton_core::contract::Plan,
) -> Result<Vec<serde_json::Map<String, serde_json::Value>>, crate::ListError> {
    use proton_core::contract::ColumnType;
    use proton_core::schema::Scalar;
    use serde_json::Value as J;
    use sqlx::Row;

    let query = bound(plan)?;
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
