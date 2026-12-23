//! `@check("startsAt < endsAt && seats > 0")`: what holds on every row of a
//! model, whoever writes it. Each part compares a number of the record with
//! another, or with a number; the database keeps it.

use serde::Serialize;

use crate::schema::{FieldType, Model, Scalar};
use crate::sql::ident;

/// One comparison of a `@check`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Condition {
    pub left: String,
    pub op: &'static str,
    pub right: Side,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Field(String),
    Number(i64),
}

/// The longer ones first, as `<=` starts with `<`.
const OPS: [&str; 6] = ["<=", ">=", "==", "!=", "<", ">"];

const TAKES: &str = "`@check` compares two number fields, or a field and a number, as in \
                     `startsAt < endsAt`; join several with `&&`";

impl std::fmt::Display for Condition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {} ", self.left, self.op)?;
        match &self.right {
            Side::Field(r) => write!(f, "{r}"),
            Side::Number(n) => write!(f, "{n}"),
        }
    }
}

/// The parts of `text`, or what it should have been.
pub fn parse(text: &str) -> Result<Vec<Condition>, String> {
    let part = |part: &str| {
        let (at, op) = (part.char_indices())
            .find_map(|(i, _)| Some((i, *OPS.iter().find(|op| part[i..].starts_with(**op))?)))?;
        let (left, right) = (part[..at].trim(), part[at + op.len()..].trim());
        let name = |s: &str| {
            s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        };
        let right = match right.parse() {
            Ok(n) => Side::Number(n),
            Err(_) if name(right) => Side::Field(right.into()),
            Err(_) => return None,
        };
        name(left).then(|| Condition {
            left: left.into(),
            op,
            right,
        })
    };
    (text.split("&&").map(part).collect::<Option<Vec<_>>>()).ok_or_else(|| TAKES.into())
}

impl Condition {
    /// What is wrong with it on `m`, if anything.
    pub fn wrong(&self, m: &Model) -> Option<String> {
        let mut names = vec![&self.left];
        if let Side::Field(r) = &self.right {
            names.push(r);
        }
        names.into_iter().find_map(|n| match m.fields.get(n) {
            None => Some(format!("`@check` names unknown field `{n}`")),
            Some(f) => match &f.ty {
                FieldType::Scalar {
                    scalar: Scalar::Text | Scalar::Bool | Scalar::Uuid | Scalar::Json,
                }
                | FieldType::Enum { .. }
                | FieldType::Ref { .. }
                | FieldType::PrincipalRef
                | FieldType::Roles
                | FieldType::Many { .. } => Some(format!("`{n}` is no number. {TAKES}")),
                FieldType::Scalar { .. } => None,
            },
        })
    }

    fn sql(&self, m: &Model) -> String {
        let column = |f: &str| ident(&m.fields[f].column);
        let op = match self.op {
            "==" => "=",
            "!=" => "<>",
            op => op,
        };
        let right = match &self.right {
            Side::Field(f) => column(f),
            Side::Number(n) => n.to_string(),
        };
        format!("{} {op} {right}", column(&self.left))
    }

    /// `left` and `right` changed so that they satisfy this, for made up data:
    /// in the other order where that is all, else one apart or the same.
    pub fn mend(&self, left: i64, right: i64) -> (i64, i64) {
        let number = matches!(self.right, Side::Number(_));
        let holds = match self.op {
            "<" => left < right,
            "<=" => left <= right,
            ">" => left > right,
            ">=" => left >= right,
            "==" => left == right,
            _ => left != right,
        };
        match (holds, self.op) {
            (true, _) => (left, right),
            (_, "<") if number => (right - 1, right),
            (_, ">" | "!=") if number => (right + 1, right),
            (_, "==" | "<=" | ">=") if number => (right, right),
            (_, "<") if left == right => (left, right + 1),
            (_, ">" | "!=") if left == right => (left + 1, right),
            (_, "==") => (left, left),
            _ => (right, left),
        }
    }
}

/// The name of `m`'s constraint, which a refused write is known by.
pub fn name(m: &Model) -> String {
    crate::sql::short(format!("{}_check", m.table))
}

/// The table constraint that keeps `m`'s conditions. One on an empty field
/// holds, as SQL has it.
pub fn constraint(m: &Model) -> Option<String> {
    let all: Vec<String> = m.checks.iter().map(|c| c.sql(m)).collect();
    (!all.is_empty()).then(|| {
        format!(
            "CONSTRAINT {} CHECK ({})",
            ident(&name(m)),
            all.join(" AND ")
        )
    })
}

/// The name, quoted, of a constraint the app gives by an annotation.
pub(crate) fn named(constraint: &str) -> Option<&str> {
    let rest = constraint.strip_prefix("CONSTRAINT \"")?;
    Some(&constraint["CONSTRAINT ".len()..][..rest.find('"')? + 2])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::migrate::diff;
    use crate::sql::{tables, Dialect, Table};

    fn slots(check: &str, d: Dialect) -> Vec<Table> {
        let c = crate::compile(&[crate::Source {
            name: "schema/app.cedarschema".into(),
            text: format!("{check} entity Slot {{ startsAt: Long, endsAt?: Long, note: String }};"),
        }]);
        tables(
            &c.schema.unwrap_or_else(|| panic!("{:?}", c.diagnostics)),
            d,
        )
    }

    #[test]
    fn a_check_is_a_constraint_that_comes_and_goes() {
        let check = |of: &str| format!("@check(\"{of}\")");
        for d in [Dialect::Postgres, Dialect::Sqlite] {
            let (none, one) = (
                slots("", d),
                slots(&check("startsAt<endsAt && endsAt != -1"), d),
            );
            let made = one.iter().find(|t| t.name == "slot").unwrap().create();
            let sql =
                r#"CONSTRAINT "slot_check" CHECK ("starts_at" < "ends_at" AND "ends_at" <> -1)"#;
            assert!(made.contains(sql), "{made}");
            let other = slots(&check("startsAt <= endsAt"), d);
            for (from, to) in [(&none, &one), (&one, &other), (&other, &none)] {
                let ch = diff(from, to, d);
                assert!(!ch.is_empty() && ch.iter().all(|c| !c.commented), "{ch:?}");
                if d == Dialect::Postgres && from == &one {
                    assert!(
                        ch[0].sql.contains(r#"DROP CONSTRAINT "slot_check";"#),
                        "{ch:?}"
                    );
                    assert!(
                        ch[1].sql.contains(r#"ADD CONSTRAINT "slot_check""#),
                        "{ch:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_check_compares_numbers_only() {
        for wrong in [
            "startsAt",
            "startsAt < endsAt || endsAt > 1",
            "startsAt < endsAt < 5",
            "startsAt < now()",
            "note == endsAt",
            "startsAt < gone",
            "1 < startsAt",
            "",
        ] {
            let c = crate::compile(&[crate::Source {
                name: "schema/app.cedarschema".into(),
                text: format!(
                    "@check(\"{wrong}\") entity Slot {{ startsAt: Long, endsAt: Long, note: String }};"
                ),
            }]);
            assert!(
                c.diagnostics.iter().any(|d| d.code == "P0185"),
                "{wrong}: {:?}",
                c.diagnostics
            );
        }
    }

    #[test]
    fn made_up_numbers_are_put_right() {
        for op in OPS {
            for right in [Side::Number(5), Side::Field("b".into())] {
                let c = Condition {
                    left: "a".into(),
                    op,
                    right,
                };
                for (l, r) in [(4, 5), (5, 5), (6, 5)] {
                    let (l, r) = c.mend(l, r);
                    assert_eq!(c.mend(l, r), (l, r), "{c}: {l}, {r}");
                    assert!(r == 5 || c.right == Side::Field("b".into()));
                }
            }
        }
    }
}
