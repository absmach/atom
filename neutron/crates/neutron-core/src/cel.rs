//! Parser for the CEL fragment Neutron accepts in access rules.
//!
//! Grammar (lowest precedence first):
//!
//! ```text
//! or      = and ( "||" and )*
//! and     = unary ( "&&" unary )*
//! unary   = "!" unary | rel
//! rel     = add ( ( "==" | "!=" | "<" | "<=" | ">" | ">=" | "in" ) add )?
//! add     = primary ( ( "+" | "-" ) primary )*
//! primary = literal | "(" or ")" | "[" list "]" | ident ( "." ident )* | ident "(" args ")"
//! ```
//!
//! Anything outside this grammar is a syntax error; meaning is checked later
//! by the policy type-checker.

use serde::Serialize;
use std::fmt;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum Expr {
    Or(Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
    Cmp(Box<Expr>, Op, Box<Expr>),
    In(Box<Expr>, Box<Expr>),
    Add(Box<Expr>, Box<Expr>),
    Sub(Box<Expr>, Box<Expr>),
    /// Dotted identifier path, for example `owner` or `caller.kind`.
    Path(Vec<String>),
    Call(String, Vec<Expr>),
    List(Vec<Expr>),
    Str(String),
    Int(i64),
    Bool(bool),
    Null,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Op {
    pub fn symbol(self) -> &'static str {
        match self {
            Op::Eq => "==",
            Op::Ne => "!=",
            Op::Lt => "<",
            Op::Le => "<=",
            Op::Gt => ">",
            Op::Ge => ">=",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
    /// Byte offset in the rule text.
    pub at: usize,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at column {}", self.message, self.at + 1)
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Ident(String),
    Str(String),
    Int(i64),
    Sym(&'static str),
}

fn lex(src: &str) -> Result<Vec<(Tok, usize)>, ParseError> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as char;
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        if c.is_ascii_alphabetic() || c == '_' {
            while i < b.len() && ((b[i] as char).is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push((Tok::Ident(src[start..i].to_string()), start));
            continue;
        }
        if c.is_ascii_digit() {
            while i < b.len() && (b[i] as char).is_ascii_digit() {
                i += 1;
            }
            let n = src[start..i].parse().map_err(|_| ParseError {
                message: "number too large".into(),
                at: start,
            })?;
            out.push((Tok::Int(n), start));
            continue;
        }
        if c == '\'' || c == '"' {
            i += 1;
            let mut s = String::new();
            while i < b.len() && b[i] as char != c {
                if b[i] == b'\\' && i + 1 < b.len() {
                    i += 1;
                }
                s.push(b[i] as char);
                i += 1;
            }
            if i >= b.len() {
                return Err(ParseError {
                    message: "unterminated string".into(),
                    at: start,
                });
            }
            i += 1;
            out.push((Tok::Str(s), start));
            continue;
        }
        let two = src.get(i..i + 2).unwrap_or("");
        let sym = match two {
            "||" | "&&" | "==" | "!=" | "<=" | ">=" => Some(two),
            _ => None,
        };
        if let Some(s) = sym {
            let s: &'static str = match s {
                "||" => "||",
                "&&" => "&&",
                "==" => "==",
                "!=" => "!=",
                "<=" => "<=",
                _ => ">=",
            };
            out.push((Tok::Sym(s), start));
            i += 2;
            continue;
        }
        let one: &'static str = match c {
            '!' => "!",
            '<' => "<",
            '>' => ">",
            '+' => "+",
            '-' => "-",
            '(' => "(",
            ')' => ")",
            '[' => "[",
            ']' => "]",
            ',' => ",",
            '.' => ".",
            _ => {
                return Err(ParseError {
                    message: format!("unexpected character `{c}`"),
                    at: start,
                })
            }
        };
        out.push((Tok::Sym(one), start));
        i += 1;
    }
    Ok(out)
}

struct Parser {
    toks: Vec<(Tok, usize)>,
    pos: usize,
    len: usize,
}

pub fn parse(src: &str) -> Result<Expr, ParseError> {
    let toks = lex(src)?;
    let mut p = Parser {
        toks,
        pos: 0,
        len: src.len(),
    };
    let e = p.or()?;
    if p.pos < p.toks.len() {
        return Err(p.error("unexpected input after the end of the expression"));
    }
    Ok(e)
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos).map(|(t, _)| t)
    }

    fn at(&self) -> usize {
        self.toks.get(self.pos).map_or(self.len, |(_, a)| *a)
    }

    fn error(&self, msg: &str) -> ParseError {
        ParseError {
            message: msg.to_string(),
            at: self.at(),
        }
    }

    fn eat(&mut self, sym: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Sym(s)) if *s == sym) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, sym: &str) -> Result<(), ParseError> {
        if self.eat(sym) {
            Ok(())
        } else {
            Err(self.error(&format!("expected `{sym}`")))
        }
    }

    fn or(&mut self) -> Result<Expr, ParseError> {
        let mut e = self.and()?;
        while self.eat("||") {
            e = Expr::Or(Box::new(e), Box::new(self.and()?));
        }
        Ok(e)
    }

    fn and(&mut self) -> Result<Expr, ParseError> {
        let mut e = self.unary()?;
        while self.eat("&&") {
            e = Expr::And(Box::new(e), Box::new(self.unary()?));
        }
        Ok(e)
    }

    fn unary(&mut self) -> Result<Expr, ParseError> {
        if self.eat("!") {
            return Ok(Expr::Not(Box::new(self.unary()?)));
        }
        self.rel()
    }

    fn rel(&mut self) -> Result<Expr, ParseError> {
        let lhs = self.add()?;
        let op = match self.peek() {
            Some(Tok::Sym("==")) => Some(Op::Eq),
            Some(Tok::Sym("!=")) => Some(Op::Ne),
            Some(Tok::Sym("<")) => Some(Op::Lt),
            Some(Tok::Sym("<=")) => Some(Op::Le),
            Some(Tok::Sym(">")) => Some(Op::Gt),
            Some(Tok::Sym(">=")) => Some(Op::Ge),
            Some(Tok::Ident(k)) if k == "in" => {
                self.pos += 1;
                let rhs = self.add()?;
                return Ok(Expr::In(Box::new(lhs), Box::new(rhs)));
            }
            _ => None,
        };
        match op {
            Some(op) => {
                self.pos += 1;
                let rhs = self.add()?;
                Ok(Expr::Cmp(Box::new(lhs), op, Box::new(rhs)))
            }
            None => Ok(lhs),
        }
    }

    fn add(&mut self) -> Result<Expr, ParseError> {
        let mut e = self.primary()?;
        loop {
            if self.eat("+") {
                e = Expr::Add(Box::new(e), Box::new(self.primary()?));
            } else if self.eat("-") {
                e = Expr::Sub(Box::new(e), Box::new(self.primary()?));
            } else {
                return Ok(e);
            }
        }
    }

    fn primary(&mut self) -> Result<Expr, ParseError> {
        let Some(tok) = self.peek().cloned() else {
            return Err(self.error("unexpected end of expression"));
        };
        self.pos += 1;
        match tok {
            Tok::Int(n) => Ok(Expr::Int(n)),
            Tok::Str(s) => Ok(Expr::Str(s)),
            Tok::Sym("(") => {
                let e = self.or()?;
                self.expect(")")?;
                Ok(e)
            }
            Tok::Sym("[") => {
                let mut items = Vec::new();
                if !self.eat("]") {
                    loop {
                        items.push(self.or()?);
                        if self.eat("]") {
                            break;
                        }
                        self.expect(",")?;
                    }
                }
                Ok(Expr::List(items))
            }
            Tok::Ident(id) => match id.as_str() {
                "true" => Ok(Expr::Bool(true)),
                "false" => Ok(Expr::Bool(false)),
                "null" => Ok(Expr::Null),
                _ if self.eat("(") => {
                    let mut args = Vec::new();
                    if !self.eat(")") {
                        loop {
                            args.push(self.or()?);
                            if self.eat(")") {
                                break;
                            }
                            self.expect(",")?;
                        }
                    }
                    Ok(Expr::Call(id, args))
                }
                _ => {
                    let mut path = vec![id];
                    while self.eat(".") {
                        match self.peek().cloned() {
                            Some(Tok::Ident(s)) => {
                                self.pos += 1;
                                path.push(s);
                            }
                            _ => return Err(self.error("expected a name after `.`")),
                        }
                    }
                    Ok(Expr::Path(path))
                }
            },
            Tok::Sym("-") => match self.peek().cloned() {
                Some(Tok::Int(n)) => {
                    self.pos += 1;
                    Ok(Expr::Int(-n))
                }
                _ => Err(self.error("expected a number after `-`")),
            },
            Tok::Sym(s) => {
                self.pos -= 1;
                Err(self.error(&format!("unexpected `{s}`")))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_precedence() {
        let e = parse("caller in members || has_role('viewer') && !x").unwrap();
        match e {
            Expr::Or(l, r) => {
                assert!(matches!(*l, Expr::In(_, _)));
                assert!(matches!(*r, Expr::And(_, _)));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn parses_comparisons_and_lists() {
        let e = parse("status in ['draft', \"active\"] && at > now - 3600").unwrap();
        assert!(matches!(e, Expr::And(_, _)));
    }

    #[test]
    fn reports_position() {
        let err = parse("owner == ").unwrap_err();
        assert_eq!(err.at, 9);
        assert!(parse("a ? b : c").is_err());
    }
}
