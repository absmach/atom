//! Postgres row-level security from the compiled rules, so the database
//! enforces them on every query, including joins and reports Proton did
//! not write.
//!
//! The application sets who is asking, per transaction or session:
//! `proton.caller` (an id), `proton.caller_kind` (`user` or `device`),
//! `proton.tenant` and optionally `proton.now` (seconds; the clock when
//! unset). Membership and roles are read from the membership table by the
//! database itself, with role inheritance applied, so a client cannot
//! claim a role it does not hold.
//!
//! - Each rule is a `SECURITY DEFINER` function over the row, written from
//!   the same filter as the generated SQL; it runs as the tables' owner, so
//!   the lookups inside it are not filtered again.
//! - Each table gets one policy per action: read is `SELECT USING`, create
//!   `INSERT WITH CHECK`, update `UPDATE USING … WITH CHECK` (the row must
//!   still pass after the change), delete `DELETE USING`.
//! - Field update rules are a trigger, which checks a reference that moves the
//!   row into another record on the new row too; field read rules a view
//!   (`<table>_visible`) that shows NULL where the caller may not read.
//!
//! Policies bind the application's role, not the owner: apply this as the
//! owner (the migration role) and connect the application as another role.
//!
//! That is for a project on Proton alone. For an app on Atom see [`atom`].

use crate::list::substitute;
use crate::policy::{Action, FieldAction, Target};
use crate::schema::{FieldType, Model, Schema, Scope};
use crate::sql::{self, ident, kind_column, Dialect};
use std::fmt::Write as _;

pub mod atom;

fn action_name(a: Action) -> &'static str {
    a.as_str()
}

/// The rule's filter over the row `r`, with what `fact` says about the caller
/// by the name of the filter's parameter (`caller`, `tenant`, `roles`, ...).
fn body(
    schema: &Schema,
    m: &Model,
    target: &Target,
    fact: &dyn Fn(&str) -> Option<String>,
) -> String {
    let f = sql::filter_on(schema, &m.name, target, None, Dialect::Postgres, "r");
    substitute(&f, |name| {
        Some(match name {
            role if role.starts_with("role_") => {
                // The roles that hold this one: itself and every role including it.
                let r = &role[5..];
                let holders: Vec<String> = schema
                    .roles
                    .iter()
                    .filter(|h| schema.role_closure(&[h.to_string()]).contains(r))
                    .map(|h| format!("'{}'", h.replace('\'', "''")))
                    .collect();
                format!(
                    "({} && ARRAY[{}]::text[])",
                    fact("roles")?,
                    holders.join(", ")
                )
            }
            name => return fact(name),
        })
    })
}

/// What the settings of [`preamble`] say about the caller.
fn setting(name: &str) -> Option<String> {
    let known = matches!(name, "caller" | "caller_kind" | "tenant" | "now" | "roles")
        || crate::clock::Part::of_param(name).is_some();
    known.then(|| format!("proton_{name}()"))
}

/// The settings and the caller's membership, read by every rule.
fn preamble(schema: &Schema) -> String {
    let mut s = String::from(
        "-- Who is asking, from the settings the application sets.\n\
         CREATE OR REPLACE FUNCTION proton_caller() RETURNS bigint LANGUAGE sql STABLE AS\n\
         $$ SELECT nullif(current_setting('proton.caller', true), '')::bigint $$;\n\
         CREATE OR REPLACE FUNCTION proton_caller_kind() RETURNS text LANGUAGE sql STABLE AS\n\
         $$ SELECT coalesce(nullif(current_setting('proton.caller_kind', true), ''), 'user') $$;\n\
         CREATE OR REPLACE FUNCTION proton_tenant() RETURNS bigint LANGUAGE sql STABLE AS\n\
         $$ SELECT nullif(current_setting('proton.tenant', true), '')::bigint $$;\n\
         CREATE OR REPLACE FUNCTION proton_now() RETURNS bigint LANGUAGE sql STABLE AS\n\
         $$ SELECT coalesce(nullif(current_setting('proton.now', true), '')::bigint, extract(epoch FROM now())::bigint) $$;\n",
    );
    // The calendar in the tenant's time zone, read from the tenant's own
    // record: UTC without one.
    let zone = match schema.tenant.as_ref().and_then(|t| schema.models.get(t)) {
        Some(t) if t.fields.contains_key(crate::schema::TIME_ZONE) => format!(
            "(SELECT z.{} FROM {} z WHERE z.id = proton_tenant())",
            ident(&t.fields[crate::schema::TIME_ZONE].column),
            ident(&t.table)
        ),
        _ => "NULL".into(),
    };
    let _ = write!(
        s,
        "CREATE OR REPLACE FUNCTION proton_local() RETURNS timestamp LANGUAGE sql STABLE AS\n\
         $$ SELECT to_timestamp(proton_now()) AT TIME ZONE coalesce({zone}, 'UTC') $$;\n\
         CREATE OR REPLACE FUNCTION proton_clock_weekday() RETURNS bigint LANGUAGE sql STABLE AS\n\
         $$ SELECT extract(isodow FROM proton_local())::bigint $$;\n\
         CREATE OR REPLACE FUNCTION proton_clock_hour() RETURNS bigint LANGUAGE sql STABLE AS\n\
         $$ SELECT extract(hour FROM proton_local())::bigint $$;\n\
         CREATE OR REPLACE FUNCTION proton_clock_minute() RETURNS bigint LANGUAGE sql STABLE AS\n\
         $$ SELECT extract(minute FROM proton_local())::bigint $$;\n"
    );
    let mm = schema.models.values().find(|m| m.membership);
    match mm.and_then(|m| membership_columns(m).map(|c| (m, c))) {
        Some((m, (tenant, principal, roles, status))) => {
            let active = status.map(|c| format!(" AND m.{} = 'active'", ident(&c))).unwrap_or_default();
            let wh = format!(
                "m.{} = proton_tenant() AND m.{} = proton_caller_kind() AND m.{} = proton_caller(){active}",
                ident(&tenant),
                ident(&kind_column(&principal)),
                ident(&principal)
            );
            let _ = write!(
                s,
                "-- The caller's membership of the tenant, and the roles it holds there.\n\
                 CREATE OR REPLACE FUNCTION proton_member() RETURNS boolean LANGUAGE sql STABLE SECURITY DEFINER SET search_path FROM CURRENT AS\n\
                 $$ SELECT EXISTS (SELECT 1 FROM {t} m WHERE {wh}) $$;\n\
                 CREATE OR REPLACE FUNCTION proton_roles() RETURNS text[] LANGUAGE sql STABLE SECURITY DEFINER SET search_path FROM CURRENT AS\n\
                 $$ SELECT coalesce(array_agg(DISTINCT x), '{{}}') FROM {t} m, jsonb_array_elements_text(m.{r}::jsonb) x WHERE {wh} $$;\n",
                t = ident(&m.table),
                r = ident(&roles),
            );
        }
        None => s.push_str(
            "CREATE OR REPLACE FUNCTION proton_member() RETURNS boolean LANGUAGE sql STABLE AS $$ SELECT true $$;\n\
             CREATE OR REPLACE FUNCTION proton_roles() RETURNS text[] LANGUAGE sql STABLE AS $$ SELECT '{}'::text[] $$;\n",
        ),
    }
    s
}

/// Tenant, principal, roles and status columns of the membership table.
pub(crate) fn membership_columns(m: &Model) -> Option<(String, String, String, Option<String>)> {
    let Scope::Tenant { field } = &m.scope else {
        return None;
    };
    let col = |pred: &dyn Fn(&FieldType) -> bool| {
        m.fields
            .values()
            .find(|f| pred(&f.ty))
            .map(|f| f.column.clone())
    };
    Some((
        m.fields[field].column.clone(),
        col(&|t| matches!(t, FieldType::PrincipalRef))?,
        col(&|t| matches!(t, FieldType::Roles))?,
        m.fields.get("status").map(|f| f.column.clone()),
    ))
}

/// The script for the project's runtime: on Atom, for the login `to`.
pub fn script_for(schema: &Schema, to: Option<&str>) -> Result<String, String> {
    use crate::schema::Runtime;
    match (schema.runtime, to) {
        (Runtime::Atom, Some(to)) => Ok(atom::script(schema, to)),
        (Runtime::Atom, None) => {
            Err("name the database login that reads: proton rls --to <login>".into())
        }
        (Runtime::Proton, None) => Ok(script(schema)),
        (Runtime::Proton, Some(_)) => {
            Err("only the script for an app on Atom names a login: leave `to` out".into())
        }
    }
}

/// The whole script: functions, policies, triggers and views.
pub fn script(schema: &Schema) -> String {
    let mut s =
        String::from("-- Row-level security generated by Proton from the access rules.\n\nBEGIN;\n-- A temporary table of a caller's must not stand in for one of these.\nSELECT set_config('search_path', current_setting('search_path') || ', pg_temp', true);\n");
    s.push_str(&preamble(schema));
    for m in sql::table_order(schema) {
        let t = ident(&m.table);
        let member = if m.scope == Scope::Global {
            ""
        } else {
            "proton_member() AND "
        };
        let _ = writeln!(
            s,
            "\n-- {}\nALTER TABLE {t} ENABLE ROW LEVEL SECURITY;",
            m.name
        );
        for a in Action::ALL {
            let f = format!("proton_{}_{}", m.table, action_name(a));
            let _ = writeln!(
                s,
                "CREATE OR REPLACE FUNCTION {f}(r {t}) RETURNS boolean LANGUAGE sql STABLE SECURITY DEFINER SET search_path FROM CURRENT AS\n$$ SELECT {} $$;",
                body(schema, m, &Target::Action(a), &setting)
            );
            let (cmd, clause) = match a {
                Action::Read => ("SELECT", format!("USING ({member}{f}({t}))")),
                Action::Create => ("INSERT", format!("WITH CHECK ({member}{f}({t}))")),
                Action::Update => (
                    "UPDATE",
                    format!("USING ({member}{f}({t})) WITH CHECK ({member}{f}({t}))"),
                ),
                Action::Delete => ("DELETE", format!("USING ({member}{f}({t}))")),
            };
            let p = format!("proton_{}", action_name(a));
            let _ = writeln!(
                s,
                "DROP POLICY IF EXISTS {p} ON {t};\nCREATE POLICY {p} ON {t} FOR {cmd} {clause};"
            );
        }
        field_rules(schema, m, member, &mut s);
    }
    s.push_str("COMMIT;\n");
    s
}

/// The trigger for field update rules and the view for field read rules.
fn field_rules(schema: &Schema, m: &Model, member: &str, s: &mut String) {
    let t = ident(&m.table);
    let mut updates = Vec::new();
    let mut reads = Vec::new();
    for (f, rules) in &m.access.fields {
        for fa in rules.keys() {
            let name = format!(
                "proton_{}_{}_{}",
                m.table,
                action_name(fa.as_action()),
                m.fields[f].column
            );
            let _ = writeln!(
                s,
                "CREATE OR REPLACE FUNCTION {name}(r {t}) RETURNS boolean LANGUAGE sql STABLE SECURITY DEFINER SET search_path FROM CURRENT AS\n$$ SELECT {} $$;",
                body(schema, m, &Target::Field(f.clone(), *fa), &setting)
            );
            match fa {
                FieldAction::Update => updates.push((f.clone(), name)),
                FieldAction::Read => reads.push((f.clone(), name)),
            }
        }
    }
    if !updates.is_empty() {
        let checks: Vec<String> = updates
            .iter()
            .filter(|(f, _)| !matches!(m.fields[f].ty, FieldType::Many { .. }))
            .map(|(f, func)| {
                let c = ident(&m.fields[f].column);
                // A move is checked where it ends too.
                let entered = if crate::write::moves(schema, &m.fields[f]) {
                    format!(" AND (NEW.{c} IS NULL OR {func}(NEW))")
                } else {
                    String::new()
                };
                format!(
                    "  IF NEW.{c} IS DISTINCT FROM OLD.{c} AND NOT ({member}{func}(OLD){entered}) THEN\n    RAISE EXCEPTION 'not allowed to update {}.{f}' USING ERRCODE = '42501';\n  END IF;",
                    m.name
                )
            })
            .collect();
        if !checks.is_empty() {
            let _ = writeln!(
                s,
                "CREATE OR REPLACE FUNCTION proton_{tb}_fields() RETURNS trigger LANGUAGE plpgsql AS $$\nBEGIN\n{}\n  RETURN NEW;\nEND $$;\nDROP TRIGGER IF EXISTS proton_fields ON {t};\nCREATE TRIGGER proton_fields BEFORE UPDATE ON {t} FOR EACH ROW EXECUTE FUNCTION proton_{tb}_fields();",
                checks.join("\n"),
                tb = m.table
            );
        }
    }
    if !reads.is_empty() {
        let mut cols = vec!["v.id".to_string()];
        for f in m
            .fields
            .values()
            .filter(|f| !matches!(f.ty, FieldType::Many { .. }))
        {
            let mut names = vec![f.column.clone()];
            if matches!(f.ty, FieldType::PrincipalRef) {
                names.push(kind_column(&f.column));
            }
            for c in names {
                match reads.iter().find(|(name, _)| *name == f.name) {
                    Some((_, func)) => cols.push(format!(
                        "CASE WHEN {member}{func}(v) THEN v.{} END AS {}",
                        ident(&c),
                        ident(&c)
                    )),
                    None => cols.push(format!("v.{}", ident(&c))),
                }
            }
        }
        let _ = writeln!(
            s,
            "CREATE OR REPLACE VIEW {} WITH (security_invoker = true) AS\nSELECT {}\nFROM {t} v;",
            ident(&format!("{}_visible", m.table)),
            cols.join(",\n  ")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_policies_from_the_rules() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects");
        let s = crate::project::load(&dir).unwrap().schema.unwrap();
        let sql = script(&s);
        assert!(sql.contains("ALTER TABLE \"project\" ENABLE ROW LEVEL SECURITY;"));
        assert!(sql.contains("CREATE POLICY proton_read ON \"project\" FOR SELECT USING (proton_member() AND proton_project_read(\"project\"));"), "{sql}");
        // Roles come from the membership, with inheritance: viewer is held by
        // viewers, editors and admins.
        assert!(
            sql.contains("(proton_roles() && ARRAY['admin', 'editor', 'viewer']::text[])"),
            "{sql}"
        );
        assert!(!sql.contains(":caller") && !sql.contains(":tenant") && !sql.contains(":role_"));
        assert!(sql
            .contains("CREATE OR REPLACE VIEW \"project_visible\" WITH (security_invoker = true)"));
        assert!(sql.contains("BEFORE UPDATE ON \"project\""));
    }

    #[test]
    fn a_move_is_checked_on_the_new_row_too() {
        let source = |name: &str, text: &str| crate::Source {
            name: name.into(),
            text: text.into(),
        };
        let c = crate::schema::compile(&[
            source(
                "schema/app.cedarschema",
                r#"@tenant entity Org { name: String, admin: Role };
                   entity Folder { org: Org, owner: User };
                   entity Page { org: Org, owner: User, folder?: Folder };"#,
            ),
            source(
                "schema/app.cedar",
                r#"permit (principal, action in [Action::"update", Action::"update.owner"], resource is Page)
                   when { resource.owner == principal };
                   permit (principal, action == Action::"update.folder", resource is Page)
                   when { resource has folder && resource.folder.owner == principal };"#,
            ),
        ]);
        let sql = script(&c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics)));
        assert!(
            sql.contains("(NEW.\"folder_id\" IS NULL OR proton_page_update_folder_id(NEW))"),
            "{sql}"
        );
        assert!(!sql.contains("proton_page_update_owner_id(NEW)"), "{sql}");
    }
}
