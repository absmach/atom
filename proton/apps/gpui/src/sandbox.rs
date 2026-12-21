//! The samples that turn a generated filter into a statement to run.

use proton_cli::explore;
use proton_core::list::substitute;
use proton_core::schema::Runtime;
use proton_core::sql::Dialect;

/// A filter as a statement with the person and tenant that seeds begin with,
/// to edit and run.
fn sample(model: &str, target: &str, sql: &str, runtime: Runtime, d: Dialect) -> String {
    let kind = match runtime {
        Runtime::Atom => "human",
        Runtime::Proton => "user",
    };
    let sql = substitute(sql, |name| match name {
        "caller_kind" => Some(format!("'{kind}'")),
        "caller" => Some(explore::seeded(10, runtime, d)),
        "tenant" => Some(explore::seeded(1, runtime, d)),
        "now" => Some("1700000000".into()),
        _ => None,
    });
    format!("-- {model} {target} (edit the parameters)\n{sql}")
}

/// [`sample`], with every `:role_*` parameter false (the statement then
/// runs as written; set the caller's roles to true to try them).
pub fn sample_without_roles(
    model: &str,
    target: &str,
    sql: &str,
    runtime: Runtime,
    d: Dialect,
) -> String {
    let falsy = d.bool_lit(false);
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
    format!("{note}{}", sample(model, target, &out, runtime, d))
}

#[cfg(test)]
mod tests {
    use super::{sample_without_roles, Dialect, Runtime};

    #[test]
    fn samples_take_roles_as_not_held() {
        let s = sample_without_roles(
            "Booking",
            "read",
            "WHERE (t.b = :tenant) AND (:role_customer = 1 OR :role_staff = 1)",
            Runtime::Proton,
            Dialect::Sqlite,
        );
        assert!(
            s.starts_with("-- roles taken as not held: customer, staff\n-- Booking read"),
            "{s}"
        );
        assert!(s.ends_with("WHERE (t.b = 1) AND (0 = 1 OR 0 = 1)"), "{s}");
    }
}
