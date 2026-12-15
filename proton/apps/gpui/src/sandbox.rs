//! The SQLite sandbox: a query against the project's tables (from
//! migrations/sqlite when there are any) and the fixtures of
//! access.tests.toml, in a fresh database each time; and the samples that
//! turn a generated filter into a statement to run.

use crate::db::Rows;
use proton_cli::sandbox::Sandbox;
use proton_core::project::Project;
use proton_core::sql::Dialect;
use std::path::Path;

/// Run a query in a fresh SQLite database with the project's tables (from
/// migrations/sqlite when there are any) and the test fixtures.
pub fn run(root: &Path, project: &Project, q: &str) -> Result<Rows, String> {
    let s = project
        .schema
        .as_ref()
        .ok_or("the sources do not compile")?;
    let run = || -> anyhow::Result<Rows> {
        let (ddl, _) = proton_cli::migrations::tables_sql(root, s, Dialect::Sqlite)?;
        let sb = Sandbox::with_tables(&ddl)?;
        if let Some(suite) = &project.suite {
            sb.load(s, suite)?;
        }
        sb.query(q)
    };
    run().map_err(|e| format!("{e:#}"))
}

/// A filter as a SQLite statement with sample parameters, to edit and run.
pub fn sample(model: &str, target: &str, sql: &str) -> String {
    format!(
        "-- {model} {target} (edit the parameters)\n{}",
        sql.replace(":caller_kind", "'user'")
            .replace(":caller", "10")
            .replace(":tenant", "1")
            .replace(":now", "1700000000")
    )
}

/// [`sample`], with every `:role_*` parameter false (the statement then
/// runs as written; set the caller's roles to true to try them).
pub fn sample_without_roles(model: &str, target: &str, sql: &str, falsy: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let mut rest = sql;
    let mut roles = Vec::new();
    while let Some(i) = rest.find(":role_") {
        out.push_str(&rest[..i]);
        let name_len = rest[i + 6..]
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(rest.len() - i - 6);
        roles.push(rest[i + 6..i + 6 + name_len].to_string());
        out.push_str(falsy);
        rest = &rest[i + 6 + name_len..];
    }
    out.push_str(rest);
    roles.sort();
    roles.dedup();
    let note = if roles.is_empty() {
        String::new()
    } else {
        format!("-- roles taken as not held: {}\n", roles.join(", "))
    };
    format!("{note}{}", sample(model, target, &out))
}

#[cfg(test)]
mod tests {
    use super::sample_without_roles;

    #[test]
    fn samples_take_roles_as_not_held() {
        let s = sample_without_roles(
            "Booking",
            "read",
            "WHERE (t.b = :tenant) AND (:role_customer = 1 OR :role_staff = 1)",
            "0",
        );
        assert!(
            s.starts_with("-- roles taken as not held: customer, staff\n-- Booking read"),
            "{s}"
        );
        assert!(s.ends_with("WHERE (t.b = 1) AND (0 = 1 OR 0 = 1)"), "{s}");
    }
}
