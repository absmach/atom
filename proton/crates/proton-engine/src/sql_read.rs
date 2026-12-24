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
use sqlparser::ast::{
    BinaryOperator as Bin, CastKind, DataType, Expr, FunctionArg, FunctionArgExpr,
    FunctionArguments, Ident, InTarget, SelectItem, SetExpr, TableFactor, UnaryOperator, Value,
};
use sqlparser::dialect::{PostgreSqlDialect, SQLiteDialect};
use sqlparser::parser::Parser;
use sqlparser::tokenizer::Token;

/// A condition on a record, as a formula.
pub struct Meaning {
    /// When it is true.
    pub holds: String,
    /// The mark of a deleted record that no rule can see, if it reads one.
    pub deleted: Option<String>,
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
        deleted: None,
    };
    let read = r.cond(&expr, &vec![("t".to_string(), m, root.node())])?;
    Ok(Meaning {
        holds: read.t,
        deleted: r.deleted,
    })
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
    /// A number, or an id and whose.
    Int(String, Option<usize>),
    Bool(String),
    /// A text the solver knows by a code.
    Code(String),
    /// A caller's kind.
    Kind(String),
    /// A text as written.
    Text(String),
    /// JSON, of which the solver knows only whether it is there.
    Json,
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
    /// The mark of a deleted record that no rule can see, once read.
    deleted: Option<String>,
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
                if let Some(sum) = real(left, op, right) {
                    // SQLite makes a sum past 64 bits a float.
                    let v = self.value(sum, of)?;
                    let fits = fits(&v)?;
                    return Ok(Cond::is(any(&[&v.null, &fits])));
                }
                let (a, b) = (self.value(left, of)?, self.value(right, of)?);
                self.compare(&a, op, &b)
            }
            Expr::IsNull(e) => Ok(Cond::is(self.value(e, of)?.null)),
            Expr::IsNotNull(e) => Ok(Cond::is(not(&self.value(e, of)?.null))),
            Expr::In {
                expr,
                target: InTarget::List(list),
                negated: false,
                global: false,
            } => {
                let a = self.value(expr, of)?;
                let mut out = Cond {
                    t: "false".into(),
                    f: "true".into(),
                };
                for item in list {
                    let b = self.value(item, of)?;
                    let c = self.compare(&a, &Bin::Eq, &b)?;
                    out = Cond {
                        t: any(&[&out.t, &c.t]),
                        f: all(&[&out.f, &c.f]),
                    };
                }
                Ok(out)
            }
            Expr::Between {
                expr,
                negated: false,
                low,
                high,
            } => {
                let v = self.value(expr, of)?;
                let (low, high) = (self.value(low, of)?, self.value(high, of)?);
                let a = self.compare(&low, &Bin::LtEq, &v)?;
                let b = self.compare(&v, &Bin::LtEq, &high)?;
                Ok(Cond {
                    t: all(&[&a.t, &b.t]),
                    f: any(&[&a.f, &b.f]),
                })
            }
            Expr::Function(_) => {
                let args = call(e, "COALESCE").filter(|a| a.len() == 2);
                let args = args.ok_or_else(|| format!("calls {e}"))?;
                let (a, b) = (self.cond(args[0], of)?, self.cond(args[1], of)?);
                let unknown = all(&[&not(&a.t), &not(&a.f)]);
                Ok(Cond {
                    t: any(&[&a.t, &all(&[&unknown, &b.t])]),
                    f: any(&[&a.f, &all(&[&unknown, &b.f])]),
                })
            }
            Expr::Exists {
                subquery,
                negated: false,
            } => self.exists(subquery, of),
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

    /// Whether a row of a join table links two records.
    fn exists(&mut self, q: &sqlparser::ast::Query, of: &Rows<'s>) -> Read<Cond> {
        let (table, alias, _, on) = plain(q)?;
        let mut ends = Vec::new();
        for e in conjuncts(on) {
            let Expr::BinaryOp {
                left,
                op: Bin::Eq,
                right,
            } = e
            else {
                return Err(format!("a link by `{e}`"));
            };
            let column = match &**left {
                Expr::CompoundIdentifier(c) if c.len() == 2 && c[0].value == alias => &c[1].value,
                _ => return Err(format!("a link by `{e}`")),
            };
            ends.push((column.clone(), self.value(right, of)?));
        }
        let [(own, owner), (other, member)] = &ends[..] else {
            return Err(format!("a link of {} columns", ends.len()));
        };
        let (V::Int(_, Some(x)), V::Int(_, Some(y))) = (&owner.v, &member.v) else {
            return Err(format!("a link of no records in {table}"));
        };
        let of_model = self.enc.model_of(*x).map(str::to_string);
        let set = self.schema.models.values().find_map(|m| {
            let f = m.fields.values().find(|f| {
                matches!(&f.ty, FieldType::Many { through, self_column, target_column, .. }
                    if self.schema.models[through].table == table
                        && self_column == own
                        && target_column == other)
            })?;
            (Some(&m.name) == of_model.as_ref()).then(|| (m.name.clone(), f.name.clone()))
        });
        let (model, field) = set.ok_or_else(|| format!("{table} links no set of {of_model:?}"))?;
        let holds = self.enc.holds(&model, *x, &field, *y);
        let p = all(&[&not(&owner.null), &not(&member.null), &holds]);
        Ok(Cond::is(p))
    }

    fn value(&mut self, e: &Expr, of: &Rows<'s>) -> Read<Val> {
        match e {
            Expr::Nested(e) => self.value(e, of),
            Expr::Value(v) => self.literal(&v.value),
            Expr::UnaryOp {
                op: UnaryOperator::Minus,
                expr,
            } => match self.value(expr, of)? {
                Val {
                    v: V::Int(n, None),
                    null,
                } => Ok(Val {
                    v: V::Int(format!("(- {n})"), None),
                    null,
                }),
                _ => Err(format!("`{e}`")),
            },
            // A wider number is the same number.
            Expr::Cast {
                kind: CastKind::DoubleColon,
                expr,
                data_type: DataType::Numeric(_),
                ..
            } => self.value(expr, of),
            Expr::CompoundIdentifier(c) if c.len() == 2 => {
                let row = of.iter().rev().find(|(a, ..)| *a == c[0].value);
                let (_, m, node) = row.ok_or_else(|| format!("no table is `{}`", c[0]))?;
                self.column(m, *node, &c[1])
            }
            Expr::BinaryOp { left, op, right } if matches!(op, Bin::Plus | Bin::Minus) => {
                let (a, b) = (self.value(left, of)?, self.value(right, of)?);
                let (V::Int(x, _), V::Int(y, _)) = (&a.v, &b.v) else {
                    return Err(format!("`{e}` adds no numbers"));
                };
                let op = if *op == Bin::Plus { "+" } else { "-" };
                Ok(Val {
                    v: V::Int(format!("({op} {x} {y})"), None),
                    null: any(&[&a.null, &b.null]),
                })
            }
            // A field of the one record with an id.
            Expr::Subquery(q) => {
                let (table, alias, what, on) = plain(q)?;
                let m = self.schema.models.values().find(|m| m.table == table);
                let m = m.ok_or_else(|| format!("no model is in {table}"))?;
                let Expr::BinaryOp {
                    left,
                    op: Bin::Eq,
                    right,
                } = on
                else {
                    return Err(format!("a record by `{on}`"));
                };
                if left.to_string() != format!("{alias}.id") {
                    return Err(format!("a record by `{on}`"));
                }
                let id = self.value(right, of)?;
                let V::Int(_, Some(node)) = id.v else {
                    return Err(format!("a record by `{on}`"));
                };
                if self.enc.model_of(node) != Some(m.name.as_str()) {
                    return Err(format!("a {} by the id of another model", m.name));
                }
                let out = self.value(what, &vec![(alias, m, node)])?;
                Ok(Val {
                    null: any(&[&id.null, &out.null]),
                    v: out.v,
                })
            }
            _ => Err(format!("`{e}`")),
        }
    }

    fn column(&mut self, m: &Model, node: usize, column: &Ident) -> Read<Val> {
        let column = column.value.as_str();
        if column == "id" {
            return Ok(known(V::Int(self.enc.sym(node), Some(node))));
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
                    Scalar::Json => V::Json,
                    _ => V::Int(sym, None),
                },
                FieldType::Enum { .. } => V::Code(sym),
                FieldType::Ref { .. } | FieldType::PrincipalRef => V::Int(sym, Some(cell.node)),
                FieldType::Many { .. } | FieldType::Roles => {
                    return Err(format!("{}.{} is a list", m.name, f.name))
                }
            };
            return Ok(Val {
                v,
                null: cell.set.map_or("false".into(), |set| not(&set)),
            });
        }
        // Atom marks its own callers and tenants deleted where no rule sees it.
        if m.soft_delete.as_deref() == Some(column) && node == self.root.node() {
            let mark = self.enc.flag("deleted");
            self.deleted = Some(mark.clone());
            return Ok(Val {
                v: V::Int("0".into(), None),
                null: not(&mark),
            });
        }
        Err(format!("{} has no column {column}", m.name))
    }

    fn literal(&mut self, v: &Value) -> Read<Val> {
        Ok(known(match v {
            Value::Number(n, _) => V::Int(n.to_string(), None),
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
                known(V::Int(self.enc.sym(n), Some(n)))
            }
            "caller_kind" => known(V::Kind("|caller.kind|".into())),
            "tenant" => Val {
                v: V::Int("|tenant|".into(), None),
                null: self.enc.no_tenant().unwrap_or("false".into()),
            },
            "now" => known(V::Int("|now|".into(), None)),
            n if Part::of_param(n).is_some() => known(V::Int(format!("|{n}|"), None)),
            n => return Err(format!("the parameter :{n}")),
        })
    }

    fn compare(&mut self, a: &Val, op: &Bin, b: &Val) -> Read<Cond> {
        // SQLite keeps a Boolean as 0 or 1.
        let number = |v: &V| match v {
            V::Bool(b) => Some(format!("(ite {b} 1 0)")),
            V::Int(n, _) => Some(n.clone()),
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

/// `typeof(sum) <> 'real'`: the sum.
fn real<'e>(left: &'e Expr, op: &Bin, right: &Expr) -> Option<&'e Expr> {
    let real = matches!(right, Expr::Value(v)
        if matches!(&v.value, Value::SingleQuotedString(s) if s == "real"));
    match &call(left, "typeof")?[..] {
        [sum] if real && *op == Bin::NotEq => Some(sum),
        _ => None,
    }
}

fn fits(v: &Val) -> Read<String> {
    let V::Int(n, _) = &v.v else {
        return Err("a sum of no numbers".into());
    };
    Ok(format!(
        "(and (<= (- {}) {n}) (<= {n} {}))",
        i64::MIN.unsigned_abs(),
        i64::MAX
    ))
}

/// The arguments of a call of `name`, and nothing else in it.
fn call<'e>(e: &'e Expr, name: &str) -> Option<Vec<&'e Expr>> {
    let Expr::Function(f) = e else { return None };
    let FunctionArguments::List(l) = &f.args else {
        return None;
    };
    let args: Option<Vec<&Expr>> = (l.args.iter())
        .map(|a| match a {
            FunctionArg::Unnamed(FunctionArgExpr::Expr(e)) => Some(e),
            _ => None,
        })
        .collect();
    let args = args?;
    let list: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    (e.to_string() == format!("{name}({})", list.join(", "))).then_some(args)
}

/// The parts of `a AND b AND …`.
fn conjuncts(e: &Expr) -> Vec<&Expr> {
    match e {
        Expr::BinaryOp {
            left,
            op: Bin::And,
            right,
        } => [conjuncts(left), conjuncts(right)].concat(),
        Expr::Nested(e) => conjuncts(e),
        e => vec![e],
    }
}

/// `SELECT what FROM table alias WHERE on`, and nothing more: the table, the
/// alias, what is selected and the condition.
fn plain(q: &sqlparser::ast::Query) -> Read<(String, String, &Expr, &Expr)> {
    let no = || format!("the query `{q}`");
    let SetExpr::Select(s) = &*q.body else {
        return Err(no());
    };
    let ([SelectItem::UnnamedExpr(what)], [from], Some(on)) =
        (&s.projection[..], &s.from[..], &s.selection)
    else {
        return Err(no());
    };
    let TableFactor::Table {
        name,
        alias: Some(alias),
        ..
    } = &from.relation
    else {
        return Err(no());
    };
    // Whatever else the query says would show in its text.
    let texts = ["", "AS "]
        .map(|with| format!("SELECT {what} FROM {name} {with}{} WHERE {on}", alias.name));
    if !texts.contains(&q.to_string()) {
        return Err(no());
    }
    let table = name.0.first().and_then(|n| n.as_ident()).ok_or_else(no)?;
    Ok((table.value.clone(), alias.name.value.clone(), what, on))
}
