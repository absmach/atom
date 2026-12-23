//! `@no_overlap("business, startsAt, endsAt unless cancelledAt")`: no two
//! records with the same business have times that meet, but for those whose
//! `cancelledAt` is set. The database keeps it, so two that are written at the
//! same moment cannot both be: PostgreSQL with an exclusion constraint, SQLite,
//! where writers take turns, with triggers.

use serde::Serialize;

use crate::row_check::{Condition, Side};
use crate::schema::{FieldType, Model, Scalar};
use crate::sql::{ident, short, Dialect};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NoOverlap {
    /// The fields two records have the same of, beside their tenant.
    pub same: Vec<String>,
    pub start: String,
    pub end: String,
    /// A record that has this field set is out of the way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unless: Option<String>,
}

/// What PostgreSQL needs for an exclusion constraint that compares ids too.
pub(crate) const GIST: &str = " EXCLUDE USING gist ";
pub(crate) const GIST_EXTENSION: &str =
    "CREATE EXTENSION IF NOT EXISTS btree_gist WITH SCHEMA public;";

const TAKES: &str = "`@no_overlap` takes the fields that are the same, then the start and the \
                     end, as in `business, startsAt, endsAt unless cancelledAt`";

pub fn parse(text: &str) -> Result<NoOverlap, String> {
    let (fields, unless) = match text.split_once(" unless ") {
        Some((fields, unless)) => (fields, Some(unless.trim().to_string())),
        None => (text, None),
    };
    let mut same: Vec<String> = fields.split(',').map(|f| f.trim().to_string()).collect();
    let (Some(end), Some(start)) = (same.pop(), same.pop()) else {
        return Err(TAKES.into());
    };
    let of = NoOverlap {
        same,
        start,
        end,
        unless,
    };
    let wrong = of.fields().any(|f| f.is_empty() || f.contains(' '));
    (!wrong).then_some(of).ok_or_else(|| TAKES.into())
}

impl NoOverlap {
    fn fields(&self) -> impl Iterator<Item = &String> {
        (self.same.iter())
            .chain([&self.start, &self.end])
            .chain(&self.unless)
    }

    /// What is wrong with it on `m`, if anything.
    pub fn wrong(&self, m: &Model) -> Option<String> {
        if let Some(f) = self.fields().find(|f| !m.fields.contains_key(*f)) {
            return Some(format!("`@no_overlap` names unknown field `{f}`"));
        }
        let stored = |f: &&String| {
            !matches!(
                m.fields[*f].ty,
                FieldType::Many { .. }
                    | FieldType::Roles
                    | FieldType::Scalar {
                        scalar: Scalar::Json
                    }
            )
        };
        if let Some(f) = self.fields().find(|f| !stored(f)) {
            return Some(format!("`@no_overlap` cannot compare `{f}`"));
        }
        if self.unless.as_ref().is_some_and(|f| !m.fields[f].optional) {
            return Some("`@no_overlap`: the field after `unless` is optional, and frees the time once it is set".into());
        }
        // An empty end has no order; an end before its start is no range.
        let (start, end) = (&self.start, &self.end);
        let ordered = m.checks.iter().any(|c| match c {
            Condition {
                left,
                op: "<",
                right: Side::Field(r),
            } => left == start && r == end,
            Condition {
                left,
                op: ">",
                right: Side::Field(r),
            } => left == end && r == start,
            _ => false,
        });
        let filled = [start, end].iter().all(|f| !m.fields[*f].optional);
        (!ordered || !filled).then(|| {
            format!("`@no_overlap` needs a start and an end that are not optional, and `@check(\"{start} < {end}\")`")
        })
    }

    /// The columns that are the same in two records: the tenant's first.
    fn same_columns(&self, m: &Model, tenant: Option<&str>) -> Vec<String> {
        let column = |f: &String| m.fields[f].column.as_str();
        let mut all: Vec<&str> = tenant.into_iter().collect();
        for c in self.same.iter().map(column) {
            if !all.contains(&c) {
                all.push(c);
            }
        }
        all.into_iter().map(ident).collect()
    }

    /// The columns that are empty in a record that holds its time.
    fn empty_columns(&self, m: &Model) -> Vec<String> {
        let mut all = Vec::new();
        all.extend(self.unless.iter().map(|f| ident(&m.fields[f].column)));
        all.extend(m.soft_delete.iter().map(|c| ident(c)));
        all
    }
}

impl NoOverlap {
    /// Whether a write of field `f` can bring a record to another's time.
    pub(crate) fn reads(&self, f: &str) -> bool {
        self.fields().any(|own| own == f)
    }
}

/// The name of `m`'s rule, which a refused write is known by.
pub fn name(m: &Model) -> String {
    short(format!("{}_no_overlap", m.table))
}

/// PostgreSQL's constraint for `m`'s rule.
pub(crate) fn constraint(m: &Model, tenant: Option<&str>) -> Option<String> {
    let of = m.no_overlap.as_ref()?;
    let column = |f: &str| ident(&m.fields[f].column);
    let same: String = (of.same_columns(m, tenant).iter())
        .map(|c| format!("{c} WITH =, "))
        .collect();
    let empty: Vec<String> = (of.empty_columns(m).iter())
        .map(|c| format!("{c} IS NULL"))
        .collect();
    let only = match empty.is_empty() {
        true => String::new(),
        false => format!(" WHERE ({})", empty.join(" AND ")),
    };
    Some(format!(
        "CONSTRAINT {}{GIST}({same}int8range({}, {}) WITH &&){only}",
        ident(&name(m)),
        column(&of.start),
        column(&of.end)
    ))
}

/// SQLite's: an index to look by, and a trigger for each way to write a row.
/// They run after the write, so the table's own conditions speak first.
fn triggers(m: &Model, tenant: Option<&str>) -> Vec<(String, String)> {
    let Some(of) = &m.no_overlap else {
        return Vec::new();
    };
    let column = |f: &str| ident(&m.fields[f].column);
    let (table, start, end) = (ident(&m.table), column(&of.start), column(&of.end));
    let (same, empty) = (of.same_columns(m, tenant), of.empty_columns(m));
    let each = |row: &str| -> Vec<String> {
        (empty.iter())
            .map(|c| format!("{row}.{c} IS NULL"))
            .collect()
    };
    let mut found = vec!["o.id <> NEW.id".to_string()];
    found.extend(same.iter().map(|c| format!("o.{c} = NEW.{c}")));
    found.push(format!("o.{start} < NEW.{end} AND NEW.{start} < o.{end}"));
    found.extend(each("o"));
    let mut when = each("NEW");
    when.push(format!(
        "EXISTS (SELECT 1 FROM {table} o WHERE {})",
        found.join(" AND ")
    ));
    let name = name(m);
    let trigger = |suffix: &str, on: &str| {
        let own = short(format!("{name}_{suffix}"));
        let sql = format!(
            "CREATE TRIGGER {} AFTER {on} ON {table} WHEN {} BEGIN SELECT RAISE(ABORT, '{name}'); END;",
            ident(&own),
            when.join(" AND ")
        );
        (own, sql)
    };
    let mut by = same.clone();
    by.push(start.clone());
    let index = short(format!("{name}_ix"));
    let written = [same, vec![start, end], empty.clone()].concat().join(", ");
    vec![
        (
            index.clone(),
            format!(
                "CREATE INDEX {} ON {table} ({});",
                ident(&index),
                by.join(", ")
            ),
        ),
        trigger("insert", "INSERT"),
        trigger("update", &format!("UPDATE OF {written}")),
    ]
}

/// What a dialect keeps beside the indexes for `m`'s rule.
pub(crate) fn beside(m: &Model, tenant: Option<&str>, d: Dialect) -> Vec<(String, String)> {
    match d {
        Dialect::Postgres => Vec::new(),
        Dialect::Sqlite => triggers(m, tenant),
    }
}

#[cfg(test)]
mod tests {
    use crate::migrate::diff;
    use crate::sql::{tables, Dialect};

    fn compile(rule: &str) -> crate::Compiled {
        crate::compile(&[crate::Source {
            name: "schema/app.cedarschema".into(),
            text: format!(
                "@tenant entity Shop {{ name: String }};
                 {rule} entity Slot {{ shop: Shop, owner: User, a: Long, b: Long, c?: Long, gone?: Long }};"
            ),
        }])
    }

    #[test]
    fn a_rule_that_cannot_hold_is_refused() {
        let ordered = "@check(\"a < b\")";
        for (check, rule) in [
            (ordered, "a"),
            (ordered, "owner, a, z"),
            (ordered, "owner, a, b unless b"),
            (ordered, "owner a, a, b"),
            (ordered, "owner, b, a"),
            ("", "owner, a, b"),
            ("@check(\"a <= b\")", "owner, a, b"),
            ("@check(\"a < c\")", "owner, a, c"),
        ] {
            let c = compile(&format!("{check} @no_overlap(\"{rule}\")"));
            let said = c.diagnostics.iter().any(|d| d.code == "P0187");
            assert!(said, "{check} {rule}: {:?}", c.diagnostics);
        }
        for check in [ordered, "@check(\"b > a\")"] {
            let c = compile(&format!("{check} @no_overlap(\"a, b\")"));
            assert!(c.schema.is_some(), "{:?}", c.diagnostics);
        }
    }

    #[test]
    fn it_is_kept_within_the_tenant_and_comes_and_goes_in_migrations() {
        let rule = "@check(\"a < b\") @no_overlap(\"owner, a, b unless gone\")";
        let of = |rule: &str, d| {
            let c = compile(rule);
            tables(
                &c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics)),
                d,
            )
        };
        let run = |from: &str, to: &str, d| {
            let ch = diff(&of(from, d), &of(to, d), d);
            assert!(ch.iter().all(|c| !c.commented), "{ch:?}");
            ch.into_iter().map(|c| c.sql).collect::<Vec<_>>().join("\n")
        };
        let plain = "@check(\"a < b\")";
        let (d, made) = (Dialect::Postgres, run(plain, rule, Dialect::Postgres));
        assert!(
            made.starts_with("CREATE EXTENSION IF NOT EXISTS btree_gist"),
            "{made}"
        );
        let sql = r#"ADD CONSTRAINT "slot_no_overlap" EXCLUDE USING gist ("shop_id" WITH =, "owner_id" WITH =, int8range("a", "b") WITH &&) WHERE ("gone" IS NULL);"#;
        assert!(made.contains(sql), "{made}");
        let gone = run(rule, plain, d);
        assert_eq!(
            gone,
            r#"ALTER TABLE "slot" DROP CONSTRAINT "slot_no_overlap";"#
        );

        let d = Dialect::Sqlite;
        assert_eq!(run(plain, rule, d).matches("CREATE TRIGGER").count(), 2);
        assert_eq!(run(rule, plain, d).matches("DROP TRIGGER").count(), 2);
        // A table made anew has its triggers again.
        let wider = "@check(\"a < b && a > 0\") @no_overlap(\"owner, a, b unless gone\")";
        let anew = run(rule, wider, d);
        assert!(
            anew.contains("RENAME TO") && anew.matches("CREATE TRIGGER").count() == 2,
            "{anew}"
        );
    }
}
