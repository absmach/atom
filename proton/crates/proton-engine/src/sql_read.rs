//! What a generated condition says, as a formula for the solver.
//!
//! The SQL is read by a parser that shares nothing with what wrote it, and with
//! SQL's own logic: a comparison with `NULL` is neither true nor false. Only
//! what the generator writes is known here; anything else is an error, so that
//! nothing is taken to mean what it may not.

use proton_core::policy::Pred;
use proton_core::schema::{FieldType, Model, Scalar};
use proton_core::smt::{Encoder, Roles, Root};
use proton_core::sql::{kind_column, Dialect};
use proton_core::Schema;
use sqlparser::ast::{BinaryOperator as Bin, Expr, Ident, UnaryOperator, Value};
use sqlparser::dialect::{PostgreSqlDialect, SQLiteDialect};
use sqlparser::parser::Parser;
use sqlparser::tokenizer::Token;

/// A condition on a record, as a formula.
pub struct Meaning {
    /// When it is true.
    pub holds: String,
}

/// What `sql` says of the record `root`, a `m` that it calls `t`. `grants` are
/// the templates each `:granted_n` stands for.
pub fn read(
    schema: &Schema,
    m: &Model,
    root: &Root,
    enc: &mut Encoder,
    sql: &str,
    grants: Vec<Vec<String>>,
    d: Dialect,
) -> Read<Meaning> {
    let expr = parse(sql, d)?;
    let mut r = Reader {
        schema,
        root: root.clone(),
        enc,
        grants,
    };
    let read = r.cond(&expr, &vec![("t".to_string(), m, root.node())])?;
    Ok(Meaning { holds: read.t })
}

fn parse(sql: &str, d: Dialect) -> Read<Expr> {
    let parser = match d {
        Dialect::Postgres => Parser::new(&PostgreSqlDialect {}).try_with_sql(sql),
        Dialect::Sqlite => Parser::new(&SQLiteDialect {}).try_with_sql(sql),
    };
    let mut parser = parser.map_err(|e| e.to_string())?;
    let expr = parser.parse_expr().map_err(|e| e.to_string())?;
    match parser.peek_token().token {
        Token::EOF => Ok(expr),
        more => Err(format!("`{more}` after the condition")),
    }
}

/// A value of the SQL, as the solver has it.
#[derive(Clone, Debug)]
enum V {
    /// A number, or an id.
    Int(String),
    Bool(String),
    /// A text the solver knows by a code.
    Code(String),
    /// A caller's kind.
    Kind(String),
    /// A text as written.
    Text(String),
}

#[derive(Clone, Debug)]
struct Val {
    v: V,
    /// When it is `NULL`.
    null: String,
}

/// A condition: when it is true, and when it is false. `NULL` is neither.
#[derive(Clone, Debug)]
struct Cond {
    t: String,
    f: String,
}

/// The tables a part of the query reads, each a record: by alias.
type Rows<'s> = Vec<(String, &'s Model, usize)>;

type Read<T> = Result<T, String>;

fn all(parts: &[&str]) -> String {
    format!("(and true {})", parts.join(" "))
}

fn any(parts: &[&str]) -> String {
    format!("(or false {})", parts.join(" "))
}

fn not(p: &str) -> String {
    format!("(not {p})")
}

fn known(v: V) -> Val {
    Val {
        v,
        null: "false".into(),
    }
}

impl Cond {
    fn is(p: String) -> Cond {
        Cond { f: not(&p), t: p }
    }
}

struct Reader<'s, 'e> {
    schema: &'s Schema,
    enc: &'e mut Encoder,
    root: Root,
    /// The templates of each `:granted_n`.
    grants: Vec<Vec<String>>,
}

impl<'s> Reader<'s, '_> {
    fn cond(&mut self, e: &Expr, of: &Rows<'s>) -> Read<Cond> {
        match e {
            Expr::Nested(e) => self.cond(e, of),
            Expr::UnaryOp {
                op: UnaryOperator::Not,
                expr,
            } => {
                let c = self.cond(expr, of)?;
                Ok(Cond { t: c.f, f: c.t })
            }
            Expr::BinaryOp { left, op, right } if matches!(op, Bin::And | Bin::Or) => {
                let (a, b) = (self.cond(left, of)?, self.cond(right, of)?);
                Ok(match op {
                    Bin::And => Cond {
                        t: all(&[&a.t, &b.t]),
                        f: any(&[&a.f, &b.f]),
                    },
                    _ => Cond {
                        t: any(&[&a.t, &b.t]),
                        f: all(&[&a.f, &b.f]),
                    },
                })
            }
            Expr::BinaryOp { left, op, right } => {
                let (a, b) = (self.value(left, of)?, self.value(right, of)?);
                self.compare(&a, op, &b)
            }
            Expr::IsNull(e) => Ok(Cond::is(self.value(e, of)?.null)),
            Expr::IsNotNull(e) => Ok(Cond::is(not(&self.value(e, of)?.null))),
            _ => {
                let v = self.value(e, of)?;
                let V::Bool(b) = v.v else {
                    return Err(format!("`{e}` is no condition"));
                };
                let has = not(&v.null);
                Ok(Cond {
                    t: all(&[&has, &b]),
                    f: all(&[&has, &not(&b)]),
                })
            }
        }
    }

    fn value(&mut self, e: &Expr, of: &Rows<'s>) -> Read<Val> {
        match e {
            Expr::Nested(e) => self.value(e, of),
            Expr::Value(v) => self.literal(&v.value),
            Expr::CompoundIdentifier(c) if c.len() == 2 => {
                let row = of.iter().rev().find(|(a, ..)| *a == c[0].value);
                let (_, m, node) = row.ok_or_else(|| format!("no table is `{}`", c[0]))?;
                self.column(m, *node, &c[1])
            }
            _ => Err(format!("`{e}`")),
        }
    }

    fn column(&mut self, m: &Model, node: usize, column: &Ident) -> Read<Val> {
        let column = column.value.as_str();
        if column == "id" {
            return Ok(known(V::Int(self.enc.sym(node))));
        }
        let kind = |c: &str| kind_column(c) == column;
        for f in m.fields.values() {
            let by_kind = f.ty == FieldType::PrincipalRef && kind(&f.column);
            if (f.column != column && !by_kind) || matches!(f.ty, FieldType::Many { .. }) {
                continue;
            }
            let cell = self.enc.cell(self.schema, &m.name, node, &f.name);
            let sym = self.enc.sym(cell.node);
            let v = match &f.ty {
                _ if by_kind => V::Kind(cell.kind.ok_or("a caller of no kind")?),
                FieldType::Scalar { scalar } => match scalar {
                    Scalar::Bool => V::Bool(sym),
                    Scalar::Text | Scalar::Uuid => V::Code(sym),
                    Scalar::Json => return Err(format!("{}.{} is JSON", m.name, f.name)),
                    _ => V::Int(sym),
                },
                FieldType::Enum { .. } => V::Code(sym),
                FieldType::Ref { .. } | FieldType::PrincipalRef => V::Int(sym),
                FieldType::Many { .. } | FieldType::Roles => {
                    return Err(format!("{}.{} is a list", m.name, f.name))
                }
            };
            return Ok(Val {
                v,
                null: cell.set.map_or("false".into(), |set| not(&set)),
            });
        }
        Err(format!("{} has no column {column}", m.name))
    }

    fn literal(&mut self, v: &Value) -> Read<Val> {
        Ok(known(match v {
            Value::Number(n, _) => V::Int(n.to_string()),
            Value::Boolean(b) => V::Bool(b.to_string()),
            Value::SingleQuotedString(s) => V::Text(s.clone()),
            Value::Placeholder(p) => return self.param(p.trim_start_matches(':')),
            _ => return Err(format!("`{v}`")),
        }))
    }

    fn param(&mut self, name: &str) -> Read<Val> {
        use proton_core::clock::Part;
        if let Some(n) = name.strip_prefix("granted_") {
            let of = n.parse::<usize>().ok().and_then(|n| self.grants.get(n));
            let of = of.ok_or("a grant lookup nobody asked for")?.clone();
            let (s, root) = (self.schema, self.root.clone());
            let any_of: Vec<String> = (of.into_iter())
                .map(|grant| {
                    self.enc
                        .pred(s, &root, &Pred::Granted { grant }, Roles::Held)
                })
                .collect();
            return Ok(known(V::Bool(format!("(or false {})", any_of.join(" ")))));
        }
        Ok(match name {
            "caller" => {
                let n = self.enc.caller();
                known(V::Int(self.enc.sym(n)))
            }
            "caller_kind" => known(V::Kind("|caller.kind|".into())),
            "tenant" => Val {
                v: V::Int("|tenant|".into()),
                null: self.enc.no_tenant().unwrap_or("false".into()),
            },
            "now" => known(V::Int("|now|".into())),
            n if Part::of_param(n).is_some() => known(V::Int(format!("|{n}|"))),
            n => return Err(format!("the parameter :{n}")),
        })
    }

    fn compare(&mut self, a: &Val, op: &Bin, b: &Val) -> Read<Cond> {
        // SQLite keeps a Boolean as 0 or 1.
        let number = |v: &V| match v {
            V::Bool(b) => Some(format!("(ite {b} 1 0)")),
            V::Int(n) => Some(n.clone()),
            _ => None,
        };
        let (x, y) = match (&a.v, &b.v) {
            (V::Kind(k), V::Text(s)) | (V::Text(s), V::Kind(k)) => {
                (k.clone(), format!("(+ 0 {})", self.kind(s)))
            }
            (V::Kind(x), V::Kind(y)) | (V::Code(x), V::Code(y)) => (x.clone(), y.clone()),
            (V::Code(c), V::Text(s)) | (V::Text(s), V::Code(c)) => {
                (c.clone(), self.enc.code(s).to_string())
            }
            (V::Text(x), V::Text(y)) => ((x == y).to_string(), "true".into()),
            (x, y) => match (number(x), number(y)) {
                (Some(x), Some(y)) => (x, y),
                _ => return Err(format!("compares {x:?} with {y:?}")),
            },
        };
        let ordered = matches!((&a.v, &b.v), (V::Int(..), V::Int(..)));
        let is = match op {
            Bin::Eq => format!("(= {x} {y})"),
            Bin::NotEq => format!("(not (= {x} {y}))"),
            Bin::Lt if ordered => format!("(< {x} {y})"),
            Bin::LtEq if ordered => format!("(<= {x} {y})"),
            Bin::Gt if ordered => format!("(> {x} {y})"),
            Bin::GtEq if ordered => format!("(>= {x} {y})"),
            _ => return Err(format!("`{op}` on {:?}", a.v)),
        };
        let has = not(&any(&[&a.null, &b.null]));
        Ok(Cond {
            t: all(&[&has, &is]),
            f: all(&[&has, &not(&is)]),
        })
    }

    fn kind(&self, name: &str) -> String {
        match self.schema.kind_code(name) {
            n if n < 0 => format!("(- {})", -n),
            n => n.to_string(),
        }
    }
}
