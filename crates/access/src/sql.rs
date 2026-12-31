//! The expressions of saved queries as `MSysQueries` stores them (column references, `WHERE`
//! conditions, join conditions, `ORDER BY` items): a parser of the Access SQL subset BIcraft runs
//! and their evaluation over a row (`docs/formats/access.md`, *Saved queries*).
//!
//! Role: parse sql expression
//!
//! The subset: column references (`Name`, `Table.Name`, `[Name with spaces]`), number, text
//! (`'…'` or `"…"`), date (`#2020-01-31#`, `#1/31/2020#`, an optional `hh:mm[:ss]`), `True`,
//! `False` and `Null` constants, comparisons, `IS [NOT] NULL`, `[NOT] LIKE`, `[NOT] BETWEEN`,
//! `AND`, `OR`, `NOT` and parentheses. Anything else (functions, arithmetic, `&`, `IN`,
//! parameters, subqueries) is refused with the text that is not read.

use std::cmp::Ordering;

use crate::Value;

/// The deepest nesting of parentheses and `NOT` a parser follows.
const MAX_DEPTH: usize = 64;
/// The most `AND`, `OR` and comparisons in one expression.
const MAX_NODES: usize = 256;
/// The longest expression text read.
const MAX_LEN: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Expr {
    /// A column reference, with its table or alias when written `T.C`.
    Column(Option<String>, String),
    Const(Val),
    Not(Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Cmp(CmpOp, Box<Expr>, Box<Expr>),
    IsNull(Box<Expr>, bool),
    Like(Box<Expr>, String, bool),
    Between(Box<Expr>, Box<Expr>, Box<Expr>, bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// A value as a condition sees it. Yes/No values are the numbers -1 and 0, as in Access.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Val {
    Null,
    Num(f64),
    Text(String),
    /// Milliseconds since 1899-12-30, as [`Value::DateTime`].
    Date(i64),
    Bool(bool),
    /// A value conditions do not compare (GUID, binary, a cell's error), named.
    Other(&'static str),
}

const MS_PER_DAY: f64 = 86_400_000.0;

impl Val {
    pub(crate) fn of(v: &Value) -> Val {
        match v {
            Value::Null => Val::Null,
            Value::Bool(b) => Val::Bool(*b),
            Value::Byte(i) => Val::Num(f64::from(*i)),
            Value::Int16(i) => Val::Num(f64::from(*i)),
            Value::Int32(i) => Val::Num(f64::from(*i)),
            Value::Int64(i) => Val::Num(*i as f64),
            Value::Single(x) => Val::Num(f64::from(*x)),
            Value::Double(x) => Val::Num(*x),
            Value::Currency(c) => Val::Num(*c as f64 / 10_000.0),
            Value::Decimal {
                magnitude,
                scale,
                negative,
            } => {
                let x = *magnitude as f64 / 10f64.powi(i32::from(*scale));
                Val::Num(if *negative { -x } else { x })
            }
            Value::DateTime(ms) => Val::Date(*ms),
            Value::Text(t) => Val::Text(t.clone()),
            Value::Guid(_) => Val::Other("a GUID"),
            Value::Binary(_) => Val::Other("a binary value"),
            Value::Error(_) => Val::Other("a value BIcraft does not read"),
        }
    }

    fn number(&self) -> Option<f64> {
        match self {
            Val::Num(x) => Some(*x),
            Val::Bool(b) => Some(if *b { -1.0 } else { 0.0 }),
            Val::Date(ms) => Some(*ms as f64 / MS_PER_DAY),
            _ => None,
        }
    }
}

/// Compares two values: `None` when either is null; an error for values of kinds Access would
/// convert (text and numbers) or that BIcraft does not compare. Text compares ignoring case;
/// its order is read only for letters, digits and spaces, where Access's General sort order is
/// that of the characters ignoring case.
pub(crate) fn compare(a: &Val, b: &Val) -> Result<Option<Ordering>, String> {
    match (a, b) {
        (Val::Null, _) | (_, Val::Null) => Ok(None),
        (Val::Other(what), _) | (_, Val::Other(what)) => {
            Err(format!("compares {what}, which BIcraft does not compare"))
        }
        (Val::Date(x), Val::Date(y)) => Ok(Some(x.cmp(y))),
        (Val::Text(x), Val::Text(y)) => {
            let (lx, ly) = (x.to_lowercase(), y.to_lowercase());
            if lx == ly {
                return Ok(Some(Ordering::Equal));
            }
            let plain = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ');
            if plain(x) && plain(y) {
                Ok(Some(lx.cmp(&ly)))
            } else {
                Err(format!(
                    "orders the texts `{x}` and `{y}`, whose order in Access's sort order BIcraft \
                     reads only for letters, digits and spaces"
                ))
            }
        }
        (Val::Text(_), _) | (_, Val::Text(_)) => {
            Err("compares a text with a number or date, which Access converts".into())
        }
        _ => match (a.number(), b.number()) {
            (Some(x), Some(y)) => Ok(x.partial_cmp(&y)),
            _ => Ok(None),
        },
    }
}

/// The order an `ORDER BY` sorts by: nulls first, then what [`compare`] says of values it compares.
/// It is total whatever the values, as a sort requires (the standard library's panics otherwise):
/// NaN comes before the other numbers, and the values [`compare`] refuses have a place too.
pub(crate) fn order(a: &Val, b: &Val) -> Ordering {
    let kind = |v: &Val| match v {
        Val::Null => 0,
        Val::Num(_) | Val::Bool(_) | Val::Date(_) => 1,
        Val::Text(_) => 2,
        Val::Other(_) => 3,
    };
    match (a, b) {
        (Val::Date(x), Val::Date(y)) => x.cmp(y),
        (Val::Text(x), Val::Text(y)) => x.to_lowercase().cmp(&y.to_lowercase()),
        _ => match (a.number(), b.number()) {
            (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or_else(|| y.is_nan().cmp(&x.is_nan())),
            _ => kind(a).cmp(&kind(b)),
        },
    }
}

/// Whether two values are the same for a join, `DISTINCT` or `TOP`'s ties: nulls are the same as
/// each other here, text ignores case.
pub(crate) fn same(a: &Val, b: &Val) -> bool {
    match (a, b) {
        (Val::Null, Val::Null) => true,
        (Val::Text(x), Val::Text(y)) => x.to_lowercase() == y.to_lowercase(),
        (Val::Other(_), _) | (_, Val::Other(_)) => false,
        _ => matches!((a.number(), b.number()), (Some(x), Some(y)) if x == y),
    }
}

/// A key equal for values that are [`same`] (for hashing).
pub(crate) fn key(v: &Val) -> String {
    match v {
        Val::Null => "n".into(),
        Val::Text(t) => format!("t{}", t.to_lowercase()),
        Val::Other(w) => format!("o{w}"),
        _ => match v.number() {
            // -0 and 0 are the same number
            Some(x) => format!("x{}", if x == 0.0 { 0.0 } else { x }),
            None => "n".into(),
        },
    }
}

// ---- lexer ----

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    /// A bracketed name (never a keyword).
    Quoted(String),
    Num(f64),
    Str(String),
    Date(String),
    Op(&'static str),
    LParen,
    RParen,
    Dot,
}

fn lex(s: &str) -> Result<Vec<Tok>, String> {
    if s.len() > MAX_LEN {
        return Err("is longer than BIcraft reads".into());
    }
    let mut out = Vec::new();
    let mut it = s.char_indices().peekable();
    while let Some((at, c)) = it.next() {
        match c {
            c if c.is_whitespace() => {}
            '(' => out.push(Tok::LParen),
            ')' => out.push(Tok::RParen),
            '.' if !it.peek().is_some_and(|(_, d)| d.is_ascii_digit()) => out.push(Tok::Dot),
            '=' => out.push(Tok::Op("=")),
            ',' => out.push(Tok::Op(",")),
            '<' => match it.peek().map(|(_, d)| *d) {
                Some('>') => {
                    it.next();
                    out.push(Tok::Op("<>"));
                }
                Some('=') => {
                    it.next();
                    out.push(Tok::Op("<="));
                }
                _ => out.push(Tok::Op("<")),
            },
            '>' => match it.peek().map(|(_, d)| *d) {
                Some('=') => {
                    it.next();
                    out.push(Tok::Op(">="));
                }
                _ => out.push(Tok::Op(">")),
            },
            '-' => out.push(Tok::Op("-")),
            '\'' | '"' => {
                let mut text = String::new();
                loop {
                    match it.next() {
                        Some((_, d)) if d == c => {
                            // a doubled quote is one quote
                            if it.peek().is_some_and(|(_, e)| *e == c) {
                                it.next();
                                text.push(c);
                            } else {
                                break;
                            }
                        }
                        Some((_, d)) => text.push(d),
                        None => return Err("has a text that does not end".into()),
                    }
                }
                out.push(Tok::Str(text));
            }
            '#' => {
                let mut text = String::new();
                loop {
                    match it.next() {
                        Some((_, '#')) => break,
                        Some((_, d)) => text.push(d),
                        None => return Err("has a date that does not end".into()),
                    }
                }
                out.push(Tok::Date(text));
            }
            '[' => {
                let mut name = String::new();
                loop {
                    match it.next() {
                        Some((_, ']')) => break,
                        Some((_, d)) => name.push(d),
                        None => return Err("has a bracketed name that does not end".into()),
                    }
                }
                out.push(Tok::Quoted(name));
            }
            c if c.is_ascii_digit() || c == '.' => {
                let mut end = at + c.len_utf8();
                while let Some((i, d)) = it.peek().copied() {
                    let exp_sign = matches!(d, '+' | '-')
                        && matches!(s.get(..i).and_then(|p| p.chars().last()), Some('e' | 'E'));
                    if d.is_ascii_digit() || d == '.' || d == 'e' || d == 'E' || exp_sign {
                        it.next();
                        end = i + d.len_utf8();
                    } else {
                        break;
                    }
                }
                let text = s.get(at..end).unwrap_or_default();
                match text.parse::<f64>() {
                    Ok(x) if x.is_finite() => out.push(Tok::Num(x)),
                    _ => return Err(format!("has the number `{text}`, which BIcraft does not read")),
                }
            }
            c if c.is_alphabetic() || c == '_' => {
                let mut end = at + c.len_utf8();
                while let Some((i, d)) = it.peek().copied() {
                    if d.is_alphanumeric() || d == '_' {
                        it.next();
                        end = i + d.len_utf8();
                    } else {
                        break;
                    }
                }
                out.push(Tok::Ident(s.get(at..end).unwrap_or_default().to_string()));
            }
            other => return Err(format!("uses `{other}`, which BIcraft does not evaluate")),
        }
    }
    Ok(out)
}

// ---- parser ----

struct Parser {
    toks: Vec<Tok>,
    at: usize,
    depth: usize,
    nodes: usize,
}

fn is_kw(t: Option<&Tok>, kw: &str) -> bool {
    matches!(t, Some(Tok::Ident(w)) if w.eq_ignore_ascii_case(kw))
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at)
    }

    fn peek_kw(&self, kw: &str) -> bool {
        is_kw(self.peek(), kw)
    }

    fn eat_kw(&mut self, kw: &str) -> bool {
        let yes = self.peek_kw(kw);
        if yes {
            self.at += 1;
        }
        yes
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.at).cloned();
        self.at += 1;
        t
    }

    fn deeper(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("nests deeper than BIcraft reads".into());
        }
        Ok(())
    }

    fn node(&mut self) -> Result<(), String> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err("has more conditions than BIcraft reads".into());
        }
        Ok(())
    }

    fn or(&mut self) -> Result<Expr, String> {
        let mut left = self.and()?;
        while self.eat_kw("OR") {
            self.node()?;
            left = Expr::Or(Box::new(left), Box::new(self.and()?));
        }
        Ok(left)
    }

    fn and(&mut self) -> Result<Expr, String> {
        let mut left = self.not()?;
        while self.eat_kw("AND") {
            self.node()?;
            left = Expr::And(Box::new(left), Box::new(self.not()?));
        }
        Ok(left)
    }

    fn not(&mut self) -> Result<Expr, String> {
        if self.eat_kw("NOT") {
            self.deeper()?;
            let e = self.not()?;
            self.depth -= 1;
            return Ok(Expr::Not(Box::new(e)));
        }
        self.cmp()
    }

    fn cmp(&mut self) -> Result<Expr, String> {
        let left = self.operand()?;
        let op = match self.peek() {
            Some(Tok::Op("=")) => Some(CmpOp::Eq),
            Some(Tok::Op("<>")) => Some(CmpOp::Ne),
            Some(Tok::Op("<")) => Some(CmpOp::Lt),
            Some(Tok::Op("<=")) => Some(CmpOp::Le),
            Some(Tok::Op(">")) => Some(CmpOp::Gt),
            Some(Tok::Op(">=")) => Some(CmpOp::Ge),
            _ => None,
        };
        if let Some(op) = op {
            self.at += 1;
            self.node()?;
            let right = self.operand()?;
            return Ok(Expr::Cmp(op, Box::new(left), Box::new(right)));
        }
        if self.eat_kw("IS") {
            let negated = self.eat_kw("NOT");
            if !self.eat_kw("NULL") {
                return Err("has `IS` without `NULL`".into());
            }
            return Ok(Expr::IsNull(Box::new(left), negated));
        }
        let negated = self.eat_kw("NOT");
        if self.eat_kw("LIKE") {
            let Some(Tok::Str(pattern)) = self.next() else {
                return Err("has a `LIKE` whose pattern is not a text".into());
            };
            if pattern.contains(['%', '_']) {
                return Err(format!(
                    "has the `LIKE` pattern `{pattern}`, whose `%` or `_` mean wildcards or \
                     themselves depending on the database's SQL mode"
                ));
            }
            return Ok(Expr::Like(Box::new(left), pattern, negated));
        }
        if self.eat_kw("BETWEEN") {
            let low = self.operand()?;
            if !self.eat_kw("AND") {
                return Err("has `BETWEEN` without `AND`".into());
            }
            let high = self.operand()?;
            return Ok(Expr::Between(
                Box::new(left),
                Box::new(low),
                Box::new(high),
                negated,
            ));
        }
        if negated {
            return Err("has `NOT` where BIcraft expects `LIKE` or `BETWEEN`".into());
        }
        Ok(left)
    }

    fn name(&mut self) -> Option<String> {
        match self.peek() {
            Some(Tok::Ident(n) | Tok::Quoted(n)) => {
                let n = n.clone();
                self.at += 1;
                Some(n)
            }
            _ => None,
        }
    }

    fn operand(&mut self) -> Result<Expr, String> {
        match self.peek().cloned() {
            Some(Tok::LParen) => {
                self.at += 1;
                self.deeper()?;
                if self.peek_kw("SELECT") {
                    return Err("has a subquery, which BIcraft does not run".into());
                }
                let e = self.or()?;
                self.depth -= 1;
                if self.next() != Some(Tok::RParen) {
                    return Err("has a parenthesis that does not close".into());
                }
                Ok(e)
            }
            Some(Tok::Num(x)) => {
                self.at += 1;
                Ok(Expr::Const(Val::Num(x)))
            }
            Some(Tok::Op("-")) => {
                self.at += 1;
                match self.next() {
                    Some(Tok::Num(x)) => Ok(Expr::Const(Val::Num(-x))),
                    _ => Err("uses `-` other than before a number, which BIcraft does not evaluate".into()),
                }
            }
            Some(Tok::Str(t)) => {
                self.at += 1;
                Ok(Expr::Const(Val::Text(t)))
            }
            Some(Tok::Date(d)) => {
                self.at += 1;
                match date(&d) {
                    Some(ms) => Ok(Expr::Const(Val::Date(ms))),
                    None => Err(format!("has the date `#{d}#`, which BIcraft does not read")),
                }
            }
            Some(Tok::Ident(w)) if ["TRUE", "YES", "ON"].iter().any(|k| w.eq_ignore_ascii_case(k)) => {
                self.at += 1;
                Ok(Expr::Const(Val::Bool(true)))
            }
            Some(Tok::Ident(w)) if ["FALSE", "NO", "OFF"].iter().any(|k| w.eq_ignore_ascii_case(k)) => {
                self.at += 1;
                Ok(Expr::Const(Val::Bool(false)))
            }
            Some(Tok::Ident(w)) if w.eq_ignore_ascii_case("NULL") => {
                self.at += 1;
                Ok(Expr::Const(Val::Null))
            }
            Some(Tok::Ident(_) | Tok::Quoted(_)) => {
                let first = self.name().unwrap_or_default();
                if self.peek() == Some(&Tok::LParen) {
                    return Err(format!("calls `{first}`, which BIcraft does not evaluate"));
                }
                if self.peek() == Some(&Tok::Dot) {
                    self.at += 1;
                    let Some(second) = self.name() else {
                        return Err("has a `.` not followed by a column name".into());
                    };
                    if self.peek() == Some(&Tok::Dot) {
                        return Err("names a column of another database".into());
                    }
                    return Ok(Expr::Column(Some(first), second));
                }
                Ok(Expr::Column(None, first))
            }
            Some(other) => Err(format!("has `{}` where BIcraft expects a value", show(&other))),
            None => Err("ends where BIcraft expects a value".into()),
        }
    }
}

fn show(t: &Tok) -> String {
    match t {
        Tok::Ident(w) => w.clone(),
        Tok::Quoted(w) => format!("[{w}]"),
        Tok::Num(x) => x.to_string(),
        Tok::Str(s) => format!("'{s}'"),
        Tok::Date(d) => format!("#{d}#"),
        Tok::Op(o) => (*o).to_string(),
        Tok::LParen => "(".into(),
        Tok::RParen => ")".into(),
        Tok::Dot => ".".into(),
    }
}

/// Parses an expression; the error says what is not read.
pub(crate) fn parse(text: &str) -> Result<Expr, String> {
    let toks = lex(text)?;
    let mut p = Parser {
        toks,
        at: 0,
        depth: 0,
        nodes: 0,
    };
    let e = p.or()?;
    match p.peek() {
        None => Ok(e),
        Some(t) => Err(format!("has `{}` where BIcraft expects the end", show(t))),
    }
}

/// A date constant: `yyyy-mm-dd` or `m/d/yyyy` (Access SQL's order), then an optional
/// `hh:mm[:ss]` (24 hours), as milliseconds since 1899-12-30.
fn date(text: &str) -> Option<i64> {
    let mut parts = text.split_whitespace();
    let day = parts.next()?;
    let time = parts.next();
    if parts.next().is_some() {
        return None;
    }
    let nums =
        |s: &str, sep: char| -> Option<Vec<i16>> { s.split(sep).map(|p| p.parse::<i16>().ok()).collect() };
    let (y, m, d) = match (nums(day, '-'), nums(day, '/')) {
        (Some(v), _) if v.len() == 3 => (*v.first()?, *v.get(1)?, *v.get(2)?),
        (_, Some(v)) if v.len() == 3 => (*v.get(2)?, *v.first()?, *v.get(1)?),
        _ => return None,
    };
    let (h, mi, s): (i16, i16, i16) = match time {
        None => (0, 0, 0),
        Some(t) => match nums(t, ':')?.as_slice() {
            [h, mi] => (*h, *mi, 0),
            [h, mi, s] => (*h, *mi, *s),
            _ => return None,
        },
    };
    let at = jiff::civil::DateTime::new(
        y,
        i8::try_from(m).ok()?,
        i8::try_from(d).ok()?,
        i8::try_from(h).ok()?,
        i8::try_from(mi).ok()?,
        i8::try_from(s).ok()?,
        0,
    )
    .ok()?;
    let base = jiff::civil::DateTime::new(1899, 12, 30, 0, 0, 0, 0).ok()?;
    let span = at.since((jiff::Unit::Millisecond, base)).ok()?.get_milliseconds();
    Some(span)
}

// ---- evaluation ----

/// Evaluates an expression over a row; `column` gives the value of a resolved column reference.
pub(crate) fn eval(e: &Expr, column: &dyn Fn(&Expr) -> Result<Val, String>) -> Result<Val, String> {
    let truth = |v: Val| -> Result<Option<bool>, String> {
        match v {
            Val::Null => Ok(None),
            Val::Bool(b) => Ok(Some(b)),
            Val::Num(x) => Ok(Some(x != 0.0)),
            _ => Err("uses a text or date as a condition".into()),
        }
    };
    let tri = |b: Option<bool>| b.map_or(Val::Null, Val::Bool);
    Ok(match e {
        Expr::Column(..) => column(e)?,
        Expr::Const(v) => v.clone(),
        Expr::Not(x) => tri(truth(eval(x, column)?)?.map(|b| !b)),
        Expr::And(a, b) => {
            let (a, b) = (truth(eval(a, column)?)?, truth(eval(b, column)?)?);
            tri(match (a, b) {
                (Some(false), _) | (_, Some(false)) => Some(false),
                (Some(true), Some(true)) => Some(true),
                _ => None,
            })
        }
        Expr::Or(a, b) => {
            let (a, b) = (truth(eval(a, column)?)?, truth(eval(b, column)?)?);
            tri(match (a, b) {
                (Some(true), _) | (_, Some(true)) => Some(true),
                (Some(false), Some(false)) => Some(false),
                _ => None,
            })
        }
        Expr::Cmp(op, a, b) => {
            let (a, b) = (eval(a, column)?, eval(b, column)?);
            let ord = if matches!(op, CmpOp::Eq | CmpOp::Ne) {
                match (&a, &b) {
                    (Val::Null, _) | (_, Val::Null) => None,
                    (Val::Text(_), Val::Text(_)) => Some(if same(&a, &b) {
                        Ordering::Equal
                    } else {
                        Ordering::Less
                    }),
                    _ => compare(&a, &b)?,
                }
            } else {
                compare(&a, &b)?
            };
            tri(ord.map(|o| match op {
                CmpOp::Eq => o == Ordering::Equal,
                CmpOp::Ne => o != Ordering::Equal,
                CmpOp::Lt => o == Ordering::Less,
                CmpOp::Le => o != Ordering::Greater,
                CmpOp::Gt => o == Ordering::Greater,
                CmpOp::Ge => o != Ordering::Less,
            }))
        }
        Expr::IsNull(x, negated) => Val::Bool((eval(x, column)? == Val::Null) != *negated),
        Expr::Like(x, pattern, negated) => match eval(x, column)? {
            Val::Null => Val::Null,
            Val::Text(t) => Val::Bool(like(&t, pattern)? != *negated),
            _ => return Err("applies `LIKE` to a value that is not a text".into()),
        },
        Expr::Between(x, low, high, negated) => {
            let (v, l, h) = (eval(x, column)?, eval(low, column)?, eval(high, column)?);
            let inside = match (compare(&v, &l)?, compare(&v, &h)?) {
                (Some(a), Some(b)) => Some(a != Ordering::Less && b != Ordering::Greater),
                _ => None,
            };
            tri(inside.map(|b| b != *negated))
        }
    })
}

/// Access's `LIKE` (its default wildcards): `*` any characters, `?` one, `#` one digit, `[…]` one
/// of a list or range, `[!…]` one not in it; letters compare ignoring case.
pub(crate) fn like(text: &str, pattern: &str) -> Result<bool, String> {
    #[derive(Debug)]
    enum P {
        Any,
        One,
        Digit,
        Set(Vec<(char, char)>, bool),
        Char(char),
    }
    let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
    let mut parts = Vec::new();
    let mut it = pattern.chars().peekable();
    while let Some(c) = it.next() {
        parts.push(match c {
            '*' => P::Any,
            '?' => P::One,
            '#' => P::Digit,
            '[' => {
                let negated = it.next_if_eq(&'!').is_some();
                let mut ranges = Vec::new();
                loop {
                    match it.next() {
                        Some(']') => break,
                        Some(a) => {
                            if it.next_if_eq(&'-').is_some() {
                                match it.next() {
                                    Some(']') => {
                                        ranges.push((lower(a), lower(a)));
                                        ranges.push(('-', '-'));
                                        break;
                                    }
                                    Some(b) => ranges.push((lower(a), lower(b))),
                                    None => {
                                        return Err("has a `LIKE` pattern whose `[` does not close".into());
                                    }
                                }
                            } else {
                                ranges.push((lower(a), lower(a)));
                            }
                        }
                        None => return Err("has a `LIKE` pattern whose `[` does not close".into()),
                    }
                }
                P::Set(ranges, negated)
            }
            c => P::Char(lower(c)),
        });
    }
    let chars: Vec<char> = text.chars().map(lower).collect();
    // the classic two-pointer match with one backtrack point per `*`
    let (mut t, mut p) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while t < chars.len() {
        let c = chars.get(t).copied().unwrap_or_default();
        let ok = match parts.get(p) {
            Some(P::Any) => {
                star = Some((p, t));
                p += 1;
                continue;
            }
            Some(P::One) => true,
            Some(P::Digit) => c.is_ascii_digit(),
            Some(P::Set(ranges, negated)) => ranges.iter().any(|(a, b)| (*a..=*b).contains(&c)) != *negated,
            Some(P::Char(x)) => *x == c,
            None => false,
        };
        if ok {
            t += 1;
            p += 1;
        } else if let Some((sp, st)) = star {
            p = sp + 1;
            t = st + 1;
            star = Some((sp, st + 1));
        } else {
            return Ok(false);
        }
    }
    Ok(parts
        .get(p..)
        .unwrap_or_default()
        .iter()
        .all(|x| matches!(x, P::Any)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn like_reads_access_wildcards() {
        assert!(like("Item 105 alpha", "Item 1[0-2]5*").unwrap());
        assert!(!like("Item 135 alpha", "Item 1[0-2]5*").unwrap());
        assert!(like("item 1x5", "ITEM 1?5").unwrap());
        assert!(like("a7b", "a#b").unwrap() && !like("axb", "a#b").unwrap());
        assert!(like("abc", "[!x]*").unwrap() && !like("xbc", "[!x]*").unwrap());
        assert!(like("Mixed été Ωmega end", "*mega*").unwrap());
        assert!(like("", "*").unwrap() && !like("", "?").unwrap());
    }

    /// Texts whose order is refused were equal to every other, and so was NaN: a sort of more than
    /// 20 such rows panicked.
    #[test]
    fn the_order_of_a_sort_is_total() {
        let text = |s: &str| Val::Text(s.into());
        let all = [
            Val::Null,
            Val::Num(f64::NAN),
            Val::Num(-1.0),
            Val::Num(2.0),
            Val::Bool(true),
            Val::Date(3),
            text("a"),
            text("B"),
            text("b"),
            text("a-b"),
            text("\u{e9}t\u{e9}"),
            Val::Other("a GUID"),
        ];
        for a in &all {
            for b in &all {
                let o = order(a, b);
                assert_eq!(o, order(b, a).reverse(), "{a:?} {b:?}");
                if let Ok(Some(c)) = compare(a, b) {
                    assert_eq!(o, c, "{a:?} {b:?}");
                }
                for c in &all {
                    if o == order(b, c) {
                        assert_eq!(order(a, c), o, "{a:?} {b:?} {c:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn conditions_keep_access_three_valued_logic() {
        let e = parse("NOT Code IS NULL AND (Big > 10 OR Label LIKE 'x*')").unwrap();
        let row = |code: Val, big: Val| {
            move |c: &Expr| match c {
                Expr::Column(_, n) if n == "Code" => Ok(code.clone()),
                Expr::Column(_, n) if n == "Big" => Ok(big.clone()),
                _ => Ok(Val::Null),
            }
        };
        assert_eq!(
            eval(&e, &row(Val::Text("a".into()), Val::Num(11.0))),
            Ok(Val::Bool(true))
        );
        assert_eq!(eval(&e, &row(Val::Null, Val::Num(11.0))), Ok(Val::Bool(false)));
        // a null compared is unknown, not false: OR with an unknown LIKE stays unknown
        assert_eq!(eval(&e, &row(Val::Text("a".into()), Val::Null)), Ok(Val::Null));
    }

    #[test]
    fn unsupported_expressions_are_named() {
        for (text, says) in [
            ("Len(Label) > 3", "calls `Len`"),
            ("Big + 1 > 3", "`+`"),
            ("Label & 'x' = 'y'", "`&`"),
            ("ID IN (1, 2)", "`IN`"),
            ("Code LIKE 'C_1'", "SQL mode"),
        ] {
            let e = parse(text).unwrap_err();
            assert!(e.contains(says), "{text}: {e}");
        }
        assert_eq!(parse("Stamp > #1/31/2020 06:30#").map(|_| ()), Ok(()));
        assert!(parse(&"(".repeat(200)).unwrap_err().contains("nests"));
    }
}
