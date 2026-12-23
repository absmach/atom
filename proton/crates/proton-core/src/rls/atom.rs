//! Row-level security for an app on Atom: what one database login that is
//! not Atom's may read, such as a reporting tool's.
//!
//! The login says who asks in the setting `atom.caller`, and in which tenant
//! in `atom.tenant`. What the caller may see there is decided as Atom decides
//! it: from the caller's own row, membership and platform roles. Without a
//! caller nothing is visible. The setting is the login's to choose, so the
//! login is trusted to name the right caller, as a server of the app would.
//!
//! - Everything the script makes is in the schema [`SCHEMA`], which it drops
//!   first: applied again it leaves nothing of an older rule behind.
//! - A function per model gives the ids the caller may read; it runs as the
//!   tables' owner, and only the login may call it. A policy on the table lets
//!   those rows through. It is asked once per statement, not per row.
//! - Row-level security works on whole rows. A model with fields that some may
//!   not read has a view of the same name in [`SCHEMA`], where they are NULL,
//!   and the login has no right to the table itself. So has a table of Atom's
//!   own, whose other columns the model does not know.
//! - Rights the login has from elsewhere, by another role or by everybody's,
//!   would go around all this: the script is refused while there are any.
//! - It is for reading: a write around Atom would skip its events, revisions
//!   and checks, so no policy lets one through.
//!
//! Neither the policies nor the views depend on a column other than `id`, so
//! a migration that changes one is not held up.
//!
//! Atom passes all of it as the owner of the tables.

use super::{body, membership_columns};
use crate::policy::{Action, FieldAction, Target};
use crate::schema::{FieldType, Model, Schema, Scope, TIME_ZONE};
use crate::sql::{self, ident, text};
use std::fmt::Write as _;

/// The schema of everything the script makes.
pub const SCHEMA: &str = "atom_rls";

/// A function the policies and views call: it reads as the tables' owner.
fn function(name: &str, returns: &str, query: &str) -> String {
    format!(
        "CREATE FUNCTION {SCHEMA}.{name}() RETURNS {returns} LANGUAGE sql STABLE SECURITY DEFINER SET search_path FROM CURRENT AS\n$$ {query} $$;\n"
    )
}

/// A function's answer, asked for once in a query rather than for each row.
fn ask(name: &str) -> String {
    format!("(SELECT {SCHEMA}.{name}())")
}

/// Who is asking: Atom's own query for a caller (`atom-app`), as functions.
fn caller(schema: &Schema) -> String {
    let setting = |name: &str| format!("SELECT nullif(current_setting('{name}', true), '')::uuid");
    let zone = match schema.tenant.as_ref().and_then(|t| schema.models.get(t)) {
        Some(t) if t.fields.contains_key(TIME_ZONE) => format!(
            "(SELECT z.{} FROM {} z WHERE z.id = {SCHEMA}.tenant())",
            ident(&t.fields[TIME_ZONE].column),
            ident(&t.table)
        ),
        _ => "NULL".into(),
    };
    let clock = |part: &str| format!("SELECT extract({part} FROM {SCHEMA}.local())::bigint");
    let named: Vec<String> = schema.platform_roles().iter().map(|r| text(r)).collect();
    let mut functions = vec![
        ("caller", "uuid", setting("atom.caller")),
        ("tenant", "uuid", setting("atom.tenant")),
        ("now", "bigint", "SELECT extract(epoch FROM now())::bigint".into()),
        (
            "local",
            "timestamp",
            format!("SELECT to_timestamp({SCHEMA}.now()) AT TIME ZONE coalesce({zone}, 'UTC')"),
        ),
        ("clock_weekday", "bigint", clock("isodow")),
        ("clock_hour", "bigint", clock("hour")),
        ("clock_minute", "bigint", clock("minute")),
        (
            "caller_kind",
            "text",
            format!("SELECT p.kind FROM principals p WHERE p.id = {SCHEMA}.caller()"),
        ),
        (
            "platform_roles",
            "text[]",
            format!(
                "SELECT ARRAY(SELECT p.role FROM platform_roles p WHERE p.principal_id = {SCHEMA}.caller() AND p.role = ANY(ARRAY[{}]::text[]))",
                named.join(", ")
            ),
        ),
        // The caller, the tenant it belongs to and the tenant asked about are
        // active.
        (
            "live",
            "boolean",
            format!(
                "SELECT EXISTS (SELECT 1 FROM principal_info e\n  \
                 WHERE e.id = {SCHEMA}.caller() AND e.status = 'active' AND e.deleted_at IS NULL\n    \
                 AND ({SCHEMA}.tenant() IS NULL OR e.tenant_id IS NULL OR e.tenant_id = {SCHEMA}.tenant())\n    \
                 AND (e.tenant_id IS NULL OR EXISTS (SELECT 1 FROM tenants h WHERE h.id = e.tenant_id AND h.status = 'active' AND h.deleted_at IS NULL))\n    \
                 AND ({SCHEMA}.tenant() IS NULL OR EXISTS (SELECT 1 FROM tenants t WHERE t.id = {SCHEMA}.tenant() AND t.status = 'active' AND t.deleted_at IS NULL)))"
            ),
        ),
    ];
    let membership = (schema.models.values().find(|m| m.membership))
        .and_then(|m| membership_columns(m).map(|c| (m, c)));
    let roles = match membership {
        Some((m, (tenant, principal, roles, status))) => {
            let active = status.map(|c| format!(" AND m.{} = 'active'", ident(&c)));
            format!(
                "SELECT (SELECT m.{} FROM {} m WHERE m.{} = {SCHEMA}.tenant() AND m.{} = {SCHEMA}.caller(){})",
                ident(&roles),
                ident(&m.table),
                ident(&tenant),
                ident(&principal),
                active.unwrap_or_default()
            )
        }
        None => "SELECT NULL::text[]".into(),
    };
    // NULL when the caller is no member; a member may hold no role.
    functions.push(("membership", "text[]", roles));
    functions.push((
        "roles",
        "text[]",
        format!("SELECT coalesce({SCHEMA}.membership(), '{{}}')"),
    ));
    // Who passes a tenant's guard: its members, and a caller with a platform
    // role the rules name. Without a tenant only records outside any are left.
    functions.push((
        "admitted",
        "boolean",
        format!(
            "SELECT {SCHEMA}.tenant() IS NULL OR {SCHEMA}.membership() IS NOT NULL OR cardinality({SCHEMA}.platform_roles()) > 0"
        ),
    ));
    functions
        .iter()
        .map(|(name, returns, query)| function(name, returns, query))
        .collect()
}

/// A rule's filter over the row `r`, about the caller.
fn rule(schema: &Schema, m: &Model, target: &Target) -> String {
    body(schema, m, target, &|name| {
        let platform = name.strip_prefix("platform_");
        Some(match (name, platform) {
            // A request's own attributes: here there is no request.
            _ if name.starts_with("context_") => "NULL::text".into(),
            (_, Some(role)) => {
                let named = schema.platform_roles();
                let role = named.iter().find(|r| sql::param_name(r) == role)?;
                format!(
                    "({} @> ARRAY[{}]::text[])",
                    ask("platform_roles"),
                    text(role)
                )
            }
            _ => ask(name),
        })
    })
}

/// Which rows of a model the caller may read.
fn readable(schema: &Schema, m: &Model) -> String {
    let admitted = match m.scope {
        Scope::Global => String::new(),
        _ => format!(" AND {}", ask("admitted")),
    };
    format!(
        "{}{admitted}\n  AND {}",
        ask("live"),
        rule(schema, m, &Target::Action(Action::Read))
    )
}

/// Refuses a login that may still read or write one of the tables or views
/// beside Atom's in another way than by the script, which lets it read the
/// tables `open`. A role it can become counts too, whether or not it has that
/// role's rights as it is. An extension's own tables hold nothing of the app.
fn nothing_else(to: &str, open: &[String]) -> String {
    let login = text(to);
    let open: Vec<String> = open.iter().map(|t| text(t)).collect();
    format!(
        "-- No right from elsewhere goes around it.\n\
         DO $$ DECLARE more text; BEGIN\n  \
         SELECT array_to_string((array_agg(DISTINCT c.relname::text))[1:5], ', ') INTO more\n  \
         FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace\n    \
         JOIN pg_roles r ON pg_has_role({login}, r.oid, 'MEMBER')\n  \
         WHERE n.nspname = current_schema() AND c.relkind IN ('r', 'p', 'v', 'm')\n    \
         AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.classid = 'pg_class'::regclass AND d.objid = c.oid AND d.deptype = 'e')\n    \
         AND (c.relname <> ALL(ARRAY[{}]::text[]) AND has_any_column_privilege(r.oid, c.oid, 'SELECT')\n      \
         OR has_any_column_privilege(r.oid, c.oid, 'INSERT, UPDATE')\n      \
         OR has_table_privilege(r.oid, c.oid, 'DELETE, TRUNCATE'));\n  \
         IF more IS NOT NULL THEN\n    \
         RAISE EXCEPTION 'this login has other rights to: %', more\n      \
         USING HINT = 'They come from a GRANT to it, to a role it is in, or to PUBLIC, and would show it hidden fields. Take them away, then apply this again.';\n  \
         END IF;\n\
         END $$;\n",
        open.join(", ")
    )
}

/// The script that lets the login `to` read what the caller it names may read.
/// Apply it with the address Atom connects with.
pub fn script(schema: &Schema, to: &str) -> String {
    let login = ident(to);
    let mut s = format!(
        "-- What {login} may read, from the access rules. Generated by Proton.\n\
         -- Apply it as the user Atom connects as, and again after every deploy that\n\
         -- changes a model or a rule. To undo it: DROP SCHEMA {SCHEMA} CASCADE;\n\
         -- A database has one such login: for another, this takes the first one's place.\n\n\
         BEGIN;\n\
         -- A temporary table of the login's must not stand in for one of these.\n\
         SELECT set_config('search_path', current_setting('search_path') || ', pg_temp', true);\n\
         DO $$ BEGIN\n  \
         IF EXISTS (SELECT 1 FROM pg_roles r WHERE r.rolname = {name} AND (r.rolbypassrls OR pg_has_role(r.oid, current_user, 'MEMBER'))) THEN\n    \
         RAISE EXCEPTION 'this login passes row-level security: it is a superuser, has BYPASSRLS, or has the rights of the tables'' owner';\n  \
         END IF;\n\
         END $$;\n\
         DROP SCHEMA IF EXISTS {SCHEMA} CASCADE;\n\
         CREATE SCHEMA {SCHEMA};\n\n\
         -- Who is asking\n{caller}",
        name = text(to),
        caller = caller(schema)
    );
    let mut grants = String::new();
    let mut open = Vec::new();
    for m in sql::table_order(schema) {
        let t = ident(&m.table);
        let hidden = |f: &str| {
            let rules = m.access.fields.get(f);
            rules.is_some_and(|r| r.contains_key(&FieldAction::Read))
        };
        let _ = write!(
            s,
            "\n-- {}\n{}ALTER TABLE {t} ENABLE ROW LEVEL SECURITY;\n\
             CREATE POLICY {SCHEMA} ON {t} FOR SELECT USING (id IN (SELECT {SCHEMA}.{}()));\n",
            m.name,
            function(
                &ident(&format!("{}_ids", m.table)),
                "SETOF uuid",
                &format!("SELECT r.id FROM {t} r WHERE {}", readable(schema, m))
            ),
            ident(&format!("{}_ids", m.table)),
        );
        // What an earlier run or somebody's hand gave on the table.
        let _ = writeln!(grants, "REVOKE ALL ON {t} FROM {login};");
        if !m.external && !m.fields.keys().any(|f| hidden(f)) {
            let _ = writeln!(grants, "GRANT SELECT ON {t} TO {login};");
            open.push(m.table.clone());
            continue;
        }
        let shown = |f: &str, column: &str| match hidden(f) {
            true => format!(
                "CASE WHEN {} THEN r.{} END",
                rule(schema, m, &Target::Field(f.into(), FieldAction::Read)),
                ident(column)
            ),
            false => format!("r.{}", ident(column)),
        };
        let columns = sql::typed_columns(schema, m);
        let field = |column: &str| {
            (m.fields.values())
                .filter(|f| !matches!(f.ty, FieldType::Many { .. }))
                .find(|f| {
                    f.column == column
                        || matches!(f.ty, FieldType::PrincipalRef)
                            && sql::kind_column(&f.column) == column
                })
                .map_or("", |f| f.name.as_str())
        };
        let returns: Vec<String> = (columns.iter())
            .map(|(c, ty)| format!("{} {ty}", ident(c)))
            .collect();
        let values: Vec<String> = (columns.iter()).map(|(c, _)| shown(field(c), c)).collect();
        let rows = ident(&format!("{}_rows", m.table));
        let _ = writeln!(
            s,
            "{}CREATE VIEW {SCHEMA}.{t} AS SELECT * FROM {SCHEMA}.{rows}();",
            function(
                &rows,
                &format!("TABLE ({})", returns.join(", ")),
                &format!(
                    "SELECT {}\nFROM {t} r WHERE {}",
                    values.join(",\n  "),
                    readable(schema, m)
                )
            )
        );
        let _ = writeln!(grants, "GRANT SELECT ON {SCHEMA}.{t} TO {login};");
    }
    let _ = write!(
        s,
        "\n-- PostgreSQL lets everybody call a new function: only {login} may call these.\n\
         REVOKE ALL ON ALL FUNCTIONS IN SCHEMA {SCHEMA} FROM PUBLIC;\n\
         GRANT USAGE ON SCHEMA {SCHEMA} TO {login};\n\
         GRANT EXECUTE ON ALL FUNCTIONS IN SCHEMA {SCHEMA} TO {login};\n\
         DO $$ BEGIN EXECUTE format('GRANT USAGE ON SCHEMA %I TO %I', current_schema(), {}); END $$;\n\
         {grants}\n{}COMMIT;\n",
        text(to),
        nothing_else(to, &open)
    );
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_fields_behind_a_view_and_names_one_login() {
        let source = |name: &str, text: &str| crate::Source {
            name: name.into(),
            text: text.into(),
        };
        let c = crate::compile_for(
            &[
                source(
                    "schema/app.cedarschema",
                    r#"@tenant entity Org { name: String, admin: Role };
                       entity Human;
                       entity Note { org: Org, title: String };
                       entity Page { org: Org, title: String, secret?: String };"#,
                ),
                source(
                    "schema/app.cedar",
                    r#"permit (principal, action == Action::"read", resource is Note)
                       when { context.platform_roles.contains("atom-admin") };
                       permit (principal, action == Action::"read", resource is Page);
                       permit (principal, action == Action::"read.secret", resource is Page)
                       when { principal in resource.org.admin };"#,
                ),
            ],
            crate::schema::Runtime::Atom,
        );
        let schema = c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics));
        let sql = script(&schema, "it's");
        // The table with a hidden field is not the login's to read.
        assert!(
            sql.contains("GRANT SELECT ON \"note\" TO \"it's\";"),
            "{sql}"
        );
        assert!(sql.contains("GRANT SELECT ON atom_rls.\"page\" TO \"it's\";"));
        assert!(!sql.contains("GRANT SELECT ON \"page\""));
        assert!(sql.contains("CASE WHEN"));
        assert!(sql.contains("r.rolname = 'it''s'"));
        assert!(sql.contains("(SELECT atom_rls.platform_roles()) @> ARRAY['atom-admin']"));
        // Every parameter of the rules has its value.
        for left in [":caller", ":tenant", ":role_", ":platform_", ":now"] {
            assert!(!sql.contains(left), "{left}");
        }
    }
}
