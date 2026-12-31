//! More rows for a table, asked for with a click: a new seed file with a
//! `[[generate]]` block that says what the model leaves open, to load as it
//! is or to edit first.

use crate::seeds;
use anyhow::{bail, ensure, Context as _, Result};
use proton_core::schema::{Field, FieldType, Model, Scalar, Schema, Stamp, GRANT, GRANT_ROLE};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// The model whose records `table` holds, when a seed may have more of them.
pub fn model<'a>(schema: &'a Schema, table: &str) -> Option<&'a Model> {
    schema.models.values().find(|m| {
        m.table == table && !m.external && !m.join && m.name != GRANT && m.name != GRANT_ROLE
    })
}

/// Write the seed file for `count` more rows of `table`, and its name. None
/// is left behind when the seeds would be wrong with it.
pub fn add(dir: &Path, schema: &Schema, table: &str, count: usize) -> Result<String> {
    let m = model(schema, table).context("only the tables of the model get rows from seeds")?;
    let before = seeds::problems(dir, schema);
    ensure!(
        before.is_empty(),
        "the seeds need a fix first: {}",
        before[0]
    );
    let last = seeds::files(dir)
        .iter()
        .filter_map(|p| p.file_name()?.to_str()?.split('_').next()?.parse().ok())
        .max()
        .unwrap_or(0u32);
    let name = format!("{:04}_more_{table}.toml", last + 1);
    let path = dir.join("seeds").join(&name);
    std::fs::create_dir_all(dir.join("seeds"))?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    std::fs::write(&path, text(schema, m, count, (now / 86_400) as i64))?;
    let after = seeds::problems(dir, schema);
    if let Some(e) = after.first() {
        let _ = std::fs::remove_file(&path);
        // The file is gone: say what is wrong, not where.
        bail!("{}", e.split_once("): ").map_or(e.as_str(), |e| e.1));
    }
    Ok(name)
}

/// The file, on the day `today` since 1970.
fn text(schema: &Schema, m: &Model, count: usize, today: i64) -> String {
    let mut out = format!(
        "# {count} more of {}, asked for in Studio.\n{}",
        m.name,
        block(schema, m, &format!("count = {count}"), today)
    );
    // A caller is of use as a member, with a role.
    let membership = schema.models.values().find(|x| x.membership);
    if let (Some(_), Some(x)) = (&m.principal, membership) {
        let who = x.fields.values().find(|f| f.ty == FieldType::PrincipalRef);
        if let Some(who) = who {
            let each = format!("each = {:?}\nonly_new = true\ncount = 1", who.name.as_str());
            out.push('\n');
            out.push_str(&block(schema, x, &each, today));
        }
    }
    out
}

fn block(schema: &Schema, m: &Model, head: &str, today: i64) -> String {
    let scope = schema.tenant_field(m);
    let fields: Vec<String> = m
        .fields
        .values()
        .filter(|f| !f.implicit && scope != Some(f.name.as_str()))
        .filter_map(|f| Some(format!("{} = {}\n", f.name, fill(schema, m, f, today)?)))
        .collect();
    let mut out = format!("[[generate]]\nmodel = {:?}\n{head}\n", m.name);
    if !fields.is_empty() {
        out.push_str("[generate.fields]\n");
        out.push_str(&fields.concat());
    }
    out
}

/// What to say of a field, where what fits by itself would not do, or would
/// be the same in every row.
fn fill(schema: &Schema, m: &Model, f: &Field, today: i64) -> Option<String> {
    let any = |of: &[String]| {
        let of: Vec<String> = of.iter().map(|v| format!("{v:?}")).collect();
        format!("[{}]", of.join(", "))
    };
    let needed = !f.optional && f.default.is_none() && f.stamp.is_none();
    let half = |of: String| match f.optional {
        true => format!("{{ of = {of}, share = 0.5 }}"),
        false => of,
    };
    Some(match &f.ty {
        // Someone in a tenant is there, not on the way in or out.
        FieldType::Enum { .. } if m.membership => return None,
        FieldType::Enum { values, .. } => half(any(values)),
        FieldType::Roles => any(&schema.roles),
        FieldType::Many { .. } => "{ from = 0, to = 2 }".into(),
        FieldType::Ref { .. } | FieldType::PrincipalRef if f.optional => "{ share = 0.5 }".into(),
        FieldType::Scalar { scalar } => match scalar {
            Scalar::Timestamp if f.stamp == Some(Stamp::Created) => {
                format!("{{ from = {}, to = {} }}", day(today - 90), day(today))
            }
            Scalar::Timestamp if needed => {
                format!("{{ from = {}, to = {} }}", day(today - 30), day(today + 60))
            }
            Scalar::Date | Scalar::Duration if needed => "{ from = 1, to = 90 }".into(),
            Scalar::Bool if f.stamp.is_none() => match f.optional {
                true => "{ share = 0.5 }".into(),
                false => "[true, false]".into(),
            },
            Scalar::Text if f.optional && f.search.is_some() && f.pattern.is_none() => {
                let long = f.length.is_none_or(|l| l.1 >= 200);
                let of = if long {
                    "{sentence}"
                } else {
                    "{adjective} {noun}"
                };
                half(format!("{of:?}"))
            }
            _ => return None,
        },
        _ => return None,
    })
}

/// A day since 1970 as `2026-01-31`.
fn day(n: i64) -> String {
    let z = n + 719_468;
    let era = z.div_euclid(146_097);
    let of = z.rem_euclid(146_097);
    let year = (of - of / 1460 + of / 36_524 - of / 146_096) / 365;
    let doy = of - (365 * year + year / 4 - year / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, (mp + 2) % 12 + 1);
    let y = year + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_asked_for_by_table() {
        let dir = std::env::temp_dir().join(format!("proton_more_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("schema")).unwrap();
        std::fs::create_dir_all(dir.join("seeds")).unwrap();
        std::fs::write(dir.join("proton.toml"), "runtime = \"atom\"\n").unwrap();
        std::fs::write(
            dir.join("schema/app.cedarschema"),
            r#"@tenant entity Shop { @creator admin: Role, clerk: Role };
               entity Status enum ["open", "paid"];
               entity Order in [Shop] {
                 shop: Shop, customer: Human, helper?: Human, @default("open") status: Status,
                 @type("timestamp") due: Long, @type("timestamp") gone?: Long,
                 @search note?: String, @default("true") listed: Bool, @created created_at: Long,
               };"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("seeds/0004_demo.toml"),
            r#"[fixtures]
            Shop = [{ id = 1, name = "Acme" }]
            Human = [{ id = 7, name = "ada" }]"#,
        )
        .unwrap();
        let schema = proton_core::project::load(&dir).unwrap().schema.unwrap();
        // Nobody is in the shop yet, so nobody could order.
        let e = add(&dir, &schema, "order", 5).unwrap_err().to_string();
        assert!(e.contains("`customer` needs a Human in tenant 1"), "{e}");
        assert_eq!(seeds::files(&dir).len(), 1);

        assert_eq!(
            add(&dir, &schema, "human", 20).unwrap(),
            "0005_more_human.toml"
        );
        assert_eq!(
            add(&dir, &schema, "order", 60).unwrap(),
            "0006_more_order.toml"
        );
        let records = seeds::check(&dir, &schema).records;
        // Those who were there stay as they were.
        assert_eq!(
            (records["Human"], records["Membership"], records["Order"]),
            (21, 20, 60)
        );
        let last = seeds::sql(&dir, proton_core::sql::Dialect::Sqlite).unwrap();
        assert!({
            let sql = last[2].parts.concat();
            sql.contains("'paid'") && sql.contains("'open'")
        });
        assert!(add(&dir, &schema, "grants", 5).is_err());
        let m = model(&schema, "order").unwrap();
        let written = text(&schema, m, 9, 20_454);
        std::fs::remove_dir_all(&dir).unwrap();
        for line in [
            "count = 9",
            "status = [\"open\", \"paid\"]",
            "helper = { share = 0.5 }",
            "due = { from = 2025-12-02, to = 2026-03-02 }",
            "created_at = { from = 2025-10-03, to = 2026-01-01 }",
            "note = { of = \"{sentence}\", share = 0.5 }",
            "listed = [true, false]",
        ] {
            assert!(
                written.contains(&format!("{line}\n")),
                "{line} in {written}"
            );
        }
        assert!(!written.contains("gone") && !written.contains("shop"));
        assert_eq!(
            (day(0), day(19_782), day(-1)),
            (
                "1970-01-01".into(),
                "2024-02-29".into(),
                "1969-12-31".into()
            )
        );
    }
}
