//! G141: iterators over row expressions the source computes as DAX does are sent to the fake
//! PostgreSQL, MySQL, Snowflake, SQL Server and Databricks servers in the `GROUP BY` query: sums
//! and differences with constants (DAX's blanks), `RELATED` columns of a dimension joined
//! many-to-one, `FILTER` conditions of comparisons, `IN` lists and `&&`. Each visual gets the
//! values of the rows (blanks, negatives, fractions, Currency); a `RELATED` across a relationship
//! the join cannot follow reads the rows.
//!
//! The fakes answer with a small SQL evaluator of their own (`Sql`): it runs the statements the
//! connectors write (`SELECT [TOP (n)] … FROM t [LEFT JOIN (SELECT …) AS j ON …] [WHERE …]
//! [GROUP BY …]` with `CASE`, `COALESCE`, `CAST`, `IN`, `IS NULL`, `SUM`, `MIN`, `MAX`, `COUNT`,
//! `COUNT_BIG`) over the rows below, with SQL's own rules: NULL propagates, whole numbers are
//! exact 64-bit integers, decimals exact; with a narrow dialect (SQL Server, Databricks,
//! PostgreSQL's `integer`), the whole-number columns and constants are 32-bit `int`s whose sums
//! and products fail (SQL Server, PostgreSQL) or wrap (Spark without ANSI mode) past 2^31.

use super::*;

/// Sales: ID, GRP, QTY, PRICE (a double), AMOUNT (a decimal in ten-thousandths) and PK (the
/// product): blanks, negatives, fractions, a product the dimension does not hold (30), one whose
/// price is blank (40), a blank product.
type Sale = (
    i64,
    Option<i64>,
    Option<i64>,
    Option<f64>,
    Option<i64>,
    Option<i64>,
);
const SALES: &[Sale] = &[
    (1, Some(1), Some(4), Some(2.5), Some(123_400), Some(10)),
    (2, Some(1), None, Some(3.0), Some(10_000), Some(20)),
    (3, Some(2), Some(7), Some(-1.25), Some(-55_001), Some(10)),
    (4, None, Some(1), Some(0.125), Some(3), Some(30)),
    (5, Some(2), Some(-2), Some(0.375), None, None),
    (6, Some(3), None, None, Some(7), Some(20)),
    (7, Some(3), Some(5), None, None, Some(10)),
    (8, Some(1), Some(3), Some(0.75), Some(99_999), Some(20)),
    (9, Some(2), Some(2), Some(0.5), Some(32_500), Some(40)),
];
const SALE_COLS: [(&str, Ty); 6] = [
    ("ID", Ty::I),
    ("GRP", Ty::I),
    ("QTY", Ty::I),
    ("PRICE", Ty::F),
    ("AMOUNT", Ty::D),
    ("PK", Ty::I),
];

/// Product: PK, LIST (a decimal in ten-thousandths), WEIGHT (a double), CAT.
type Product = (i64, Option<i64>, Option<f64>, Option<i64>);
const PRODUCTS: &[Product] = &[
    (10, Some(199_900), Some(1.5), Some(1)),
    (20, Some(50_000), Some(0.25), Some(2)),
    (40, None, None, Some(2)),
];
const PRODUCT_COLS: [(&str, Ty); 4] = [("PK", Ty::I), ("LIST", Ty::D), ("WEIGHT", Ty::F), ("CAT", Ty::I)];

/// A column's type: a whole number, a double, a decimal; a 32-bit `int` of a narrow dialect.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Ty {
    I,
    F,
    D,
    N,
}

/// A SQL value of the fakes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum V {
    Null,
    I(i64),
    F(f64),
    /// A decimal in ten-thousandths.
    D(i128),
    B(bool),
    /// A 32-bit `int` of a narrow dialect.
    N(i64),
}

impl V {
    /// A 32-bit `int` as a 64-bit one (the wider type wins in SQL).
    fn wide(self) -> V {
        match self {
            V::N(i) => V::I(i),
            v => v,
        }
    }
    fn f(self) -> Option<f64> {
        match self {
            V::I(i) | V::N(i) => Some(i as f64),
            V::F(x) => Some(x),
            V::D(d) => Some(d as f64 / 10_000.0),
            V::Null | V::B(_) => None,
        }
    }
    fn text(self) -> Option<String> {
        match self {
            V::Null => None,
            V::I(i) | V::N(i) => Some(i.to_string()),
            V::F(x) => Some(format!("{x}")),
            V::D(d) => Some(format!(
                "{}{}.{:04}",
                if d < 0 { "-" } else { "" },
                d.abs() / 10_000,
                d.abs() % 10_000
            )),
            V::B(b) => Some(b.to_string()),
        }
    }
    fn ty(self) -> Option<Ty> {
        match self {
            V::I(_) => Some(Ty::I),
            V::F(_) => Some(Ty::F),
            V::D(_) => Some(Ty::D),
            V::N(_) => Some(Ty::N),
            V::Null | V::B(_) => None,
        }
    }
}

/// `a op b` with SQL's rules: NULL for a NULL, exact whole numbers and decimals, else doubles;
/// two `int`s give an `int`, past 2^31 an error or, with `wrap`, the low 32 bits.
fn arith(op: char, a: V, b: V, wrap: bool) -> Result<V, String> {
    if let (V::N(x), V::N(y)) = (a, b) {
        let r = match op {
            '+' => x + y,
            '-' => x - y,
            _ => x * y,
        };
        return match i32::try_from(r) {
            Ok(r) => Ok(V::N(i64::from(r))),
            // Spark without ANSI mode keeps the low 32 bits
            Err(_) if wrap => Ok(V::N(i64::from(r as i32))),
            Err(_) => Err("Arithmetic overflow error converting expression to data type int.".into()),
        };
    }
    let (a, b) = (a.wide(), b.wide());
    let wide = |v: V| match v {
        V::I(i) => Some(i128::from(i) * 10_000),
        V::D(d) => Some(d),
        _ => None,
    };
    Ok(match (a, b) {
        (V::Null, _) | (_, V::Null) => V::Null,
        (V::I(x), V::I(y)) => V::I(
            match op {
                '+' => x.checked_add(y),
                '-' => x.checked_sub(y),
                _ => x.checked_mul(y),
            }
            .ok_or("bigint out of range")?,
        ),
        (V::F(_), _) | (_, V::F(_)) => {
            let (x, y) = (a.f().ok_or("not a number")?, b.f().ok_or("not a number")?);
            V::F(match op {
                '+' => x + y,
                '-' => x - y,
                _ => x * y,
            })
        }
        // a whole number cast to a decimal by a decimal: exact in ten-thousandths
        (V::D(x), V::D(y)) if op == '*' => {
            let p = x.checked_mul(y).ok_or("decimal overflow")?;
            if p % 10_000 != 0 {
                return Err("the fake multiplies decimals only to 4 places".into());
            }
            V::D(p / 10_000)
        }
        (V::D(d), V::I(i)) | (V::I(i), V::D(d)) if op == '*' => V::D(d * i128::from(i)),
        _ => {
            let (x, y) = (wide(a).ok_or("not a number")?, wide(b).ok_or("not a number")?);
            V::D(if op == '+' { x + y } else { x - y })
        }
    })
}

fn compare(a: V, b: V) -> Option<std::cmp::Ordering> {
    match (a.wide(), b.wide()) {
        (V::Null, _) | (_, V::Null) => None,
        (V::I(x), V::I(y)) => Some(x.cmp(&y)),
        (V::D(x), V::D(y)) => Some(x.cmp(&y)),
        _ => a.f()?.partial_cmp(&b.f()?),
    }
}

/// An expression of the statements the connectors write.
#[derive(Debug, Clone)]
enum E {
    Col(String),
    Lit(V),
    Neg(Box<E>),
    Bin(char, Box<E>, Box<E>),
    Cmp(String, Box<E>, Box<E>),
    And(Vec<E>),
    IsNull(Box<E>, bool),
    In(Box<E>, Vec<E>),
    Case(Vec<(E, E)>, Option<Box<E>>),
    Coalesce(Vec<E>),
    Cast(Box<E>, Ty),
    Agg(String, Option<Box<E>>),
}

/// A statement: its items, table, joins (select of a table, alias, ON left = right), filter,
/// group keys and whether it has `HAVING COUNT(*) > 0`.
struct Select {
    items: Vec<(E, Option<String>)>,
    /// `TOP (n)`.
    top: Option<usize>,
    table: String,
    joins: Vec<(Select, String, String)>,
    filter: Option<E>,
    group: Vec<E>,
}

/// The tokens of a statement.
#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Word(String),
    Num(String),
    Sym(String),
}

struct Sql {
    toks: Vec<Tok>,
    at: usize,
    /// Whole-number literals are 32-bit `int`s (when they fit).
    narrow: bool,
}

impl Sql {
    fn new(q: &str, d: &Dialect) -> Option<Self> {
        let mut toks = Vec::new();
        let cs: Vec<char> = q.chars().collect();
        let mut i = 0;
        while let Some(&c) = cs.get(i) {
            if c.is_whitespace() {
                i += 1;
            } else if c == d.open {
                let mut s = String::new();
                i += 1;
                loop {
                    let c = *cs.get(i)?;
                    if c == d.close {
                        if cs.get(i + 1) == Some(&d.close) {
                            s.push(c);
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    s.push(c);
                    i += 1;
                }
                toks.push(Tok::Ident(s));
            } else if c.is_ascii_digit() {
                let start = i;
                // digits, a fraction and an exponent (`5e-1`)
                while cs.get(i).is_some_and(|c| {
                    c.is_ascii_alphanumeric()
                        || *c == '.'
                        || (matches!(c, '-' | '+') && matches!(cs.get(i - 1), Some('e' | 'E')))
                }) {
                    i += 1;
                }
                toks.push(Tok::Num(cs[start..i].iter().collect()));
            } else if c.is_ascii_alphabetic() || c == '_' {
                let start = i;
                while cs.get(i).is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_') {
                    i += 1;
                }
                toks.push(Tok::Word(cs[start..i].iter().collect::<String>().to_uppercase()));
            } else {
                let two: String = cs[i..(i + 2).min(cs.len())].iter().collect();
                if ["<>", "<=", ">="].contains(&two.as_str()) {
                    toks.push(Tok::Sym(two));
                    i += 2;
                } else {
                    toks.push(Tok::Sym(c.to_string()));
                    i += 1;
                }
            }
        }
        Some(Self {
            toks,
            at: 0,
            narrow: d.narrow.is_some(),
        })
    }

    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at)
    }
    fn word(&mut self, w: &str) -> bool {
        if self.peek() == Some(&Tok::Word(w.into())) {
            self.at += 1;
            return true;
        }
        false
    }
    fn sym(&mut self, s: &str) -> bool {
        if self.peek() == Some(&Tok::Sym(s.into())) {
            self.at += 1;
            return true;
        }
        false
    }
    fn ident(&mut self) -> Option<String> {
        match self.peek()?.clone() {
            Tok::Ident(s) => {
                self.at += 1;
                Some(s)
            }
            _ => None,
        }
    }

    fn select(&mut self) -> Option<Select> {
        if !self.word("SELECT") {
            return None;
        }
        let mut top = None;
        if self.word("TOP") {
            let Some(Tok::Num(n)) = (self.sym("(")).then(|| self.peek().cloned()).flatten() else {
                return None;
            };
            self.at += 1;
            top = Some(n.parse().ok()?);
            if !self.sym(")") {
                return None;
            }
        }
        let mut items = Vec::new();
        if !self.sym("*") {
            loop {
                let e = self.expr()?;
                let alias = if self.word("AS") {
                    Some(self.ident()?)
                } else {
                    None
                };
                items.push((e, alias));
                if !self.sym(",") {
                    break;
                }
            }
        }
        if !self.word("FROM") {
            return None;
        }
        let mut table = self.ident()?;
        while self.sym(".") {
            table = self.ident()?;
        }
        let mut joins = Vec::new();
        while self.word("LEFT") {
            if !(self.word("JOIN") && self.sym("(")) {
                return None;
            }
            let inner = self.select()?;
            if !(self.sym(")") && self.word("AS")) {
                return None;
            }
            self.ident()?;
            if !self.word("ON") {
                return None;
            }
            let left = self.ident()?;
            if !self.sym("=") {
                return None;
            }
            let right = self.ident()?;
            joins.push((inner, left, right));
        }
        let filter = if self.word("WHERE") {
            Some(self.expr()?)
        } else {
            None
        };
        let mut group = Vec::new();
        if self.word("GROUP") {
            if !self.word("BY") {
                return None;
            }
            loop {
                group.push(self.expr()?);
                if !self.sym(",") {
                    break;
                }
            }
        }
        if self.word("HAVING") {
            // `HAVING COUNT(*) > 0`: no group for no rows, as without keys anyway
            self.expr()?;
        }
        Some(Select {
            items,
            top,
            table,
            joins,
            filter,
            group,
        })
    }

    fn expr(&mut self) -> Option<E> {
        let mut parts = vec![self.not_and()?];
        while self.word("AND") {
            parts.push(self.not_and()?);
        }
        Some(if parts.len() == 1 {
            parts.pop()?
        } else {
            E::And(parts)
        })
    }

    fn not_and(&mut self) -> Option<E> {
        let a = self.additive()?;
        if self.word("IS") {
            let not = self.word("NOT");
            return self.word("NULL").then(|| E::IsNull(Box::new(a), !not));
        }
        if self.word("IN") {
            if !self.sym("(") {
                return None;
            }
            let mut list = vec![self.additive()?];
            while self.sym(",") {
                list.push(self.additive()?);
            }
            return self.sym(")").then(|| E::In(Box::new(a), list));
        }
        for op in ["=", "<>", "<=", ">=", "<", ">"] {
            if self.sym(op) {
                return Some(E::Cmp(op.into(), Box::new(a), Box::new(self.additive()?)));
            }
        }
        Some(a)
    }

    fn additive(&mut self) -> Option<E> {
        let mut a = self.term()?;
        loop {
            let op = if self.sym("+") {
                '+'
            } else if self.sym("-") {
                '-'
            } else {
                return Some(a);
            };
            a = E::Bin(op, Box::new(a), Box::new(self.term()?));
        }
    }

    fn term(&mut self) -> Option<E> {
        let mut a = self.unary()?;
        while self.sym("*") {
            a = E::Bin('*', Box::new(a), Box::new(self.unary()?));
        }
        Some(a)
    }

    fn unary(&mut self) -> Option<E> {
        if self.sym("-") {
            return Some(E::Neg(Box::new(self.unary()?)));
        }
        self.primary()
    }

    fn primary(&mut self) -> Option<E> {
        let t = self.peek()?.clone();
        self.at += 1;
        Some(match t {
            Tok::Ident(c) => E::Col(c),
            Tok::Num(n) if n.contains(['.', 'e', 'E']) => E::Lit(V::F(n.parse().ok()?)),
            Tok::Num(n) => {
                let n: i64 = n.parse().ok()?;
                E::Lit(if self.narrow && i32::try_from(n).is_ok() {
                    V::N(n)
                } else {
                    V::I(n)
                })
            }
            Tok::Sym(s) if s == "(" => {
                let e = self.expr()?;
                self.sym(")").then_some(e)?
            }
            Tok::Word(w) if w == "NULL" => E::Lit(V::Null),
            Tok::Word(w) if w == "CASE" => {
                let mut arms = Vec::new();
                while self.word("WHEN") {
                    let c = self.expr()?;
                    if !self.word("THEN") {
                        return None;
                    }
                    arms.push((c, self.expr()?));
                }
                let other = if self.word("ELSE") {
                    Some(Box::new(self.expr()?))
                } else {
                    None
                };
                self.word("END").then_some(E::Case(arms, other))?
            }
            Tok::Word(w) if w == "CAST" => {
                if !self.sym("(") {
                    return None;
                }
                let e = self.expr()?;
                if !self.word("AS") {
                    return None;
                }
                let ty = if self.word("BIGINT") || self.word("SIGNED") {
                    Ty::I
                } else if self.word("DOUBLE") {
                    self.word("PRECISION");
                    Ty::F
                } else if self.word("FLOAT") {
                    Ty::F
                } else if self.word("DECIMAL") {
                    // `DECIMAL(38,0)`: the fake keeps 4 places, enough for whole numbers
                    let (true, Some(Tok::Num(_))) = (self.sym("("), self.peek().cloned()) else {
                        return None;
                    };
                    self.at += 1;
                    let (true, Some(Tok::Num(_))) = (self.sym(","), self.peek().cloned()) else {
                        return None;
                    };
                    self.at += 1;
                    if !self.sym(")") {
                        return None;
                    }
                    Ty::D
                } else {
                    return None;
                };
                self.sym(")").then(|| E::Cast(Box::new(e), ty))?
            }
            Tok::Word(w) if w == "COALESCE" => {
                if !self.sym("(") {
                    return None;
                }
                let mut v = vec![self.expr()?];
                while self.sym(",") {
                    v.push(self.expr()?);
                }
                self.sym(")").then_some(E::Coalesce(v))?
            }
            Tok::Word(w) if ["SUM", "MIN", "MAX", "COUNT", "COUNT_BIG"].contains(&w.as_str()) => {
                if !self.sym("(") {
                    return None;
                }
                let arg = if self.sym("*") {
                    None
                } else {
                    Some(Box::new(self.expr()?))
                };
                self.sym(")").then_some(E::Agg(w, arg))?
            }
            _ => return None,
        })
    }
}

/// A row: its columns' values by name.
type Env = Vec<(String, V)>;
/// A table or answer: its columns with their types, and its rows.
type Rows = (Vec<(String, Ty)>, Vec<Env>);

fn get(env: &Env, c: &str) -> Result<V, String> {
    env.iter()
        .find(|(n, _)| n == c)
        .map(|(_, v)| *v)
        .ok_or_else(|| format!("no column {c}"))
}

fn eval(e: &E, env: &Env, group: &[Env], d: &Dialect) -> Result<V, String> {
    let wrap = d.narrow == Some(Overflow::Wrap);
    Ok(match e {
        E::Col(c) => get(env, c)?,
        E::Lit(v) => *v,
        E::Neg(x) => {
            let x = eval(x, env, group, d)?;
            let zero = if matches!(x, V::N(_)) { V::N(0) } else { V::I(0) };
            arith('-', zero, x, wrap)?
        }
        E::Bin(op, a, b) => arith(*op, eval(a, env, group, d)?, eval(b, env, group, d)?, wrap)?,
        E::Cmp(op, a, b) => match compare(eval(a, env, group, d)?, eval(b, env, group, d)?) {
            None => V::Null,
            Some(o) => V::B(match op.as_str() {
                "=" => o.is_eq(),
                "<>" => o.is_ne(),
                "<" => o.is_lt(),
                "<=" => o.is_le(),
                ">" => o.is_gt(),
                _ => o.is_ge(),
            }),
        },
        E::And(v) => {
            let mut out = V::B(true);
            for x in v {
                match eval(x, env, group, d)? {
                    V::B(false) => return Ok(V::B(false)),
                    V::B(true) => {}
                    _ => out = V::Null,
                }
            }
            out
        }
        E::IsNull(x, null) => V::B((eval(x, env, group, d)? == V::Null) == *null),
        E::In(x, list) => {
            let x = eval(x, env, group, d)?;
            if x == V::Null {
                return Ok(V::Null);
            }
            let mut found = false;
            for l in list {
                found |= compare(x, eval(l, env, group, d)?).is_some_and(|o| o.is_eq());
            }
            V::B(found)
        }
        E::Case(arms, other) => {
            for (c, v) in arms {
                if eval(c, env, group, d)? == V::B(true) {
                    return eval(v, env, group, d);
                }
            }
            match other {
                Some(o) => eval(o, env, group, d)?,
                None => V::Null,
            }
        }
        E::Coalesce(v) => {
            for x in v {
                let x = eval(x, env, group, d)?;
                if x != V::Null {
                    return Ok(x);
                }
            }
            V::Null
        }
        E::Cast(x, ty) => match (eval(x, env, group, d)?.wide(), ty) {
            (V::Null, _) => V::Null,
            (v, Ty::F) => V::F(v.f().ok_or("not a number")?),
            (V::I(i), Ty::D) => V::D(i128::from(i) * 10_000),
            (V::D(x), Ty::D) => V::D(x),
            (_, Ty::D) => return Err("the fake casts only numbers without a fraction to a decimal".into()),
            (V::I(i), _) => V::I(i),
            (v, _) => V::I(v.f().ok_or("not a number")?.round() as i64),
        },
        E::Agg(f, arg) => {
            let Some(arg) = arg else {
                return Ok(V::I(group.len() as i64));
            };
            let mut vals = Vec::new();
            for r in group {
                let v = eval(arg, r, &[], d)?;
                if v != V::Null {
                    vals.push(v);
                }
            }
            match f.as_str() {
                "COUNT" | "COUNT_BIG" => V::I(vals.len() as i64),
                "SUM" => {
                    let mut acc = V::Null;
                    for v in vals {
                        acc = if acc == V::Null {
                            v
                        } else {
                            arith('+', acc, v, wrap)?
                        };
                    }
                    acc
                }
                _ => {
                    let mut acc = V::Null;
                    for v in vals {
                        let better =
                            compare(v, acc).is_none_or(|o| if f == "MIN" { o.is_lt() } else { o.is_gt() });
                        if acc == V::Null || better {
                            acc = v;
                        }
                    }
                    acc
                }
            }
        }
    })
}

/// The type of an expression's values (for a column of NULLs too); `None` for `NULL`.
fn ty_of(e: &E, cols: &[(String, Ty)]) -> Option<Ty> {
    let t = |x: &E| ty_of(x, cols);
    // the widest of the parts that have a type
    let widest = |v: &mut dyn Iterator<Item = Option<Ty>>| {
        v.flatten().reduce(|a, b| match (a, b) {
            (Ty::F, _) | (_, Ty::F) => Ty::F,
            (Ty::D, _) | (_, Ty::D) => Ty::D,
            (Ty::N, Ty::N) => Ty::N,
            _ => Ty::I,
        })
    };
    match e {
        E::Col(c) => cols.iter().find(|(n, _)| n == c).map(|(_, t)| *t),
        E::Lit(v) => v.ty(),
        E::Neg(x) => t(x),
        E::Bin(_, a, b) => widest(&mut [t(a), t(b)].into_iter()),
        E::Case(arms, other) => widest(&mut arms.iter().map(|(_, v)| t(v)).chain(other.iter().map(|o| t(o)))),
        E::Coalesce(v) => widest(&mut v.iter().map(t)),
        E::Cast(_, ty) => Some(*ty),
        E::Agg(f, Some(x)) if f != "COUNT" && f != "COUNT_BIG" => t(x),
        _ => Some(Ty::I),
    }
}

/// A table's rows and columns; with `narrow`, its whole numbers but `ID` are 32-bit `int`s.
fn table(name: &str, narrow: bool) -> Option<Rows> {
    let int = |v: Option<i64>| v.map_or(V::Null, if narrow { V::N } else { V::I });
    let ty = |n: &str, t: Ty| {
        (
            n.to_string(),
            if narrow && t == Ty::I && n != "ID" {
                Ty::N
            } else {
                t
            },
        )
    };
    match name {
        "sales" => Some((
            SALE_COLS.iter().map(|(n, t)| ty(n, *t)).collect(),
            SALES
                .iter()
                .map(|r| {
                    let vals = [
                        V::I(r.0),
                        int(r.1),
                        int(r.2),
                        r.3.map_or(V::Null, V::F),
                        r.4.map_or(V::Null, |d| V::D(i128::from(d))),
                        int(r.5),
                    ];
                    SALE_COLS.iter().map(|(n, _)| n.to_string()).zip(vals).collect()
                })
                .collect(),
        )),
        "product" => Some((
            PRODUCT_COLS.iter().map(|(n, t)| ty(n, *t)).collect(),
            PRODUCTS
                .iter()
                .map(|r| {
                    let vals = [
                        V::I(r.0),
                        r.1.map_or(V::Null, |d| V::D(i128::from(d))),
                        r.2.map_or(V::Null, V::F),
                        int(r.3),
                    ];
                    PRODUCT_COLS
                        .iter()
                        .map(|(n, _)| n.to_string())
                        .zip(vals)
                        .collect()
                })
                .collect(),
        )),
        _ => None,
    }
}

/// The rows and columns of `q` (the joined columns after the table's).
fn rows_of(q: &Select, d: &Dialect) -> Result<Rows, String> {
    let (mut cols, mut rows) = table(&q.table, d.narrow.is_some()).ok_or("no such table")?;
    for (inner, left, right) in &q.joins {
        let (icols, irows) = answer_select(inner, d)?;
        for r in &mut rows {
            let key = get(r, left)?;
            let hit: Vec<&Env> = irows
                .iter()
                .filter(|ir| compare(key, get(ir, right).unwrap_or(V::Null)).is_some_and(|o| o.is_eq()))
                .collect();
            if hit.len() > 1 {
                return Err("the fake joins at most one row".into());
            }
            for (n, _) in &icols {
                let v = hit.first().map_or(Ok(V::Null), |ir| get(ir, n))?;
                r.push((n.clone(), v));
            }
        }
        cols.extend(icols);
    }
    if let Some(f) = &q.filter {
        let mut kept = Vec::new();
        for r in rows {
            if eval(f, &r, &[], d)? == V::B(true) {
                kept.push(r);
            }
        }
        rows = kept;
    }
    Ok((cols, rows))
}

/// The columns and rows `q` returns.
fn answer_select(q: &Select, d: &Dialect) -> Result<Rows, String> {
    let (cols, rows) = rows_of(q, d)?;
    if q.items.is_empty() {
        return Ok((cols, rows));
    }
    let name = |i: usize, e: &E, alias: &Option<String>| match (alias, e) {
        (Some(a), _) => a.clone(),
        (None, E::Col(c)) => c.clone(),
        _ => format!("c{i}"),
    };
    let out_cols: Vec<(String, Ty)> = q
        .items
        .iter()
        .enumerate()
        .map(|(i, (e, a))| (name(i, e, a), ty_of(e, &cols).unwrap_or(Ty::I)))
        .collect();
    let grouped = !q.group.is_empty() || q.items.iter().any(|(e, _)| matches!(e, E::Agg(..)));
    let groups: Vec<Vec<Env>> = if !grouped {
        rows.into_iter().map(|r| vec![r]).collect()
    } else {
        let mut groups: Vec<(Vec<V>, Vec<Env>)> = Vec::new();
        for r in rows {
            let k: Vec<V> = q
                .group
                .iter()
                .map(|g| eval(g, &r, &[], d))
                .collect::<Result<_, _>>()?;
            match groups.iter_mut().find(|(g, _)| *g == k) {
                Some((_, m)) => m.push(r),
                None => groups.push((k, vec![r])),
            }
        }
        groups.into_iter().map(|(_, m)| m).collect()
    };
    let mut out = Vec::new();
    for g in &groups {
        let first = g.first().ok_or("an empty group")?;
        let mut row = Env::new();
        for ((e, _), (n, _)) in q.items.iter().zip(&out_cols) {
            row.push((n.clone(), eval(e, first, g, d)?));
        }
        out.push(row);
    }
    Ok((out_cols, out))
}

/// What a narrow dialect's `int` does past 2^31.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Overflow {
    /// Fails the statement (SQL Server).
    Error,
    /// Keeps the low 32 bits (Spark without ANSI mode).
    Wrap,
}

/// How a fake quotes names (`open` … `close`), and whether its whole numbers are 32-bit `int`s.
struct Dialect {
    open: char,
    close: char,
    narrow: Option<Overflow>,
}

const PG: Dialect = Dialect {
    open: '"',
    close: '"',
    narrow: None,
};
/// PostgreSQL over `integer` columns, whose products and sums fail past 2^31.
const PG_INT: Dialect = Dialect {
    open: '"',
    close: '"',
    narrow: Some(Overflow::Error),
};
const MY: Dialect = Dialect {
    open: '`',
    close: '`',
    narrow: None,
};
const SF: Dialect = PG;
const MS: Dialect = Dialect {
    open: '[',
    close: ']',
    narrow: Some(Overflow::Error),
};
const DBX: Dialect = Dialect {
    open: '`',
    close: '`',
    narrow: Some(Overflow::Wrap),
};

/// A fake's answer: its columns with their types and whether each is a `SUM`, and its rows as
/// text.
type Answer = (Vec<(String, Ty, bool)>, Vec<Vec<Option<String>>>);

/// A fake's answer to statement `q`: the columns and their types, the rows as text.
fn answer(d: &Dialect, q: &str) -> Result<Answer, String> {
    let mut sql = Sql::new(q, d).ok_or("cannot read the statement")?;
    let select = sql.select().ok_or("cannot read the statement")?;
    let limit = if sql.word("LIMIT") {
        match sql.peek() {
            Some(Tok::Num(n)) => Some(n.parse::<usize>().map_err(|e| e.to_string())?),
            _ => return Err("a bad limit".into()),
        }
    } else {
        select.top
    };
    let (cols, rows) = answer_select(&select, d)?;
    let sums = select
        .items
        .iter()
        .map(|(e, _)| matches!(e, E::Agg(f, Some(_)) if f == "SUM"));
    let cols = cols
        .into_iter()
        .zip(sums.chain(std::iter::repeat(false)))
        .map(|((n, t), sum)| (n, t, sum))
        .collect();
    let rows = rows
        .iter()
        .take(limit.unwrap_or(usize::MAX))
        .map(|r| r.iter().map(|(_, v)| v.text()).collect())
        .collect();
    Ok((cols, rows))
}

/// Measures the source now computes: sums and differences with constants and blanks, `RELATED`
/// columns (a Currency by a whole number, a double), `FILTER` conditions, a negation.
const MEASURES: &[(&str, &str)] = &[
    ("Plus", "SUMX(Sales, Sales[QTY] + Sales[PRICE])"),
    ("Net", "SUMX(Sales, Sales[AMOUNT] - Sales[QTY])"),
    ("Scaled", "MINX(Sales, Sales[PRICE] * 2 - 1)"),
    ("Fees", "AVERAGEX(Sales, Sales[AMOUNT] * 3 + Sales[AMOUNT])"),
    ("Back", "MAXX(Sales, -Sales[QTY] + 1)"),
    ("Listed", "SUMX(Sales, Sales[QTY] * RELATED(Product[LIST]))"),
    (
        "Heavy",
        "AVERAGEX(Sales, Sales[QTY] * RELATED(Product[WEIGHT]) + 0.5)",
    ),
    (
        "Big",
        "SUMX(FILTER(Sales, Sales[QTY] >= 2 && Sales[GRP] IN {1, 3}), Sales[QTY] * Sales[PRICE])",
    ),
    ("Small", "COUNTX(FILTER(Sales, Sales[QTY] < 5), Sales[PRICE])"),
    ("NotOne", "SUMX(FILTER(Sales, Sales[QTY] <> 1), Sales[AMOUNT])"),
    (
        "Cat2",
        "SUMX(FILTER(Sales, RELATED(Product[CAT]) = 2), Sales[AMOUNT] + 1)",
    ),
];

/// Measures whose values pass 2^31 (a product, a sum, a product in a condition): a 32-bit `int`
/// of the source would fail or wrap.
const WIDE: &[(&str, &str)] = &[
    ("Huge", "SUMX(Sales, Sales[QTY] * 1000000000)"),
    ("Edge", "MAXX(Sales, Sales[QTY] + 2147483647)"),
    (
        "HugeIf",
        "COUNTX(FILTER(Sales, Sales[QTY] * 1000000000 > 3000000000), Sales[ID])",
    ),
];

/// [`MEASURES`] and [`WIDE`].
fn all_measures() -> Vec<(&'static str, &'static str)> {
    MEASURES.iter().chain(WIDE).copied().collect()
}

/// A session over Sales and Product of the fake server (`query(table, database)` gives a
/// table's M), related many-to-one on Sales[PK] → Product[PK], with `measures`, and its visuals:
/// the measures by group, as totals, and by the product's category.
fn session(
    dir: &TempDir,
    connector: &str,
    query: &dyn Fn(&str, &str) -> String,
    product_db: &str,
    measures: &[(&str, &str)],
    setup: impl FnOnce(&mut Session),
) -> (Session, Vec<String>) {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Fold"}));
    setup(&mut s);
    for (name, remote, db, cols) in [
        ("Sales", "sales", "shop", &SALE_COLS[..]),
        ("Product", "product", product_db, &PRODUCT_COLS[..]),
    ] {
        run(
            &mut s,
            "table.add",
            json!({"name": name, "partition": {"source_type": "m", "expression": query(remote, db)}}),
        );
        for (c, ty) in cols {
            let ty = match ty {
                Ty::I | Ty::N => "int64",
                Ty::F => "double",
                Ty::D => "decimal",
            };
            run(
                &mut s,
                "column.add",
                json!({"table": name, "name": c, "data_type": ty, "source_column": c}),
            );
        }
        run(
            &mut s,
            "table.set_storage_mode",
            json!({"table": name, "mode": "directQuery"}),
        );
    }
    for (name, expr) in measures {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": expr}),
        );
    }
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Sales[PK]", "to": "Product[PK]"}),
    );
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    let measures: Vec<Value> = measures
        .iter()
        .map(|(n, _)| json!({"role": "Values", "field": format!("[{n}]")}))
        .collect();
    let by = |field: &str| {
        let mut v = vec![json!({"role": "Values", "field": field})];
        v.extend(measures.iter().cloned());
        Value::Array(v)
    };
    let mut visuals = Vec::new();
    for fields in [
        by("Sales[GRP]"),
        Value::Array(measures.clone()),
        by("Product[CAT]"),
    ] {
        visuals.push(
            run(
                &mut s,
                "visual.add",
                json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300,
                       "height": 300, "fields": fields}),
            )["visual"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Fold"}));
    run(
        &mut s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    (s, visuals)
}

/// Every visual takes the grouped path with the rows' values.
fn check(s: &mut Session, connector: &str, visuals: &[String]) {
    let grouped = compare_paths(s, connector, visuals);
    for d in &grouped {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(path(d), "aggregate", "{d}");
    }
    // groups 1, 2, 3 and the blank group; categories 1, 2 and the blank one
    assert_eq!(grouped[0]["rows"].as_array().unwrap().len(), 4, "{}", grouped[0]);
    assert_eq!(grouped[2]["rows"].as_array().unwrap().len(), 3, "{}", grouped[2]);
}

/// Relationships a join does not follow (bidirectional, many-to-many, inactive): the visual of a
/// `RELATED` measure by group reads the rows, and no grouped joined query is sent.
fn hostile(s: &mut Session, visual: &str, joined: &dyn Fn() -> usize) {
    for change in [
        json!({"cross_filter": "both"}),
        json!({"cross_filter": "single", "to_cardinality": "many"}),
        json!({"to_cardinality": "one", "active": false}),
    ] {
        let mut p = json!({"from": "Sales[PK]", "to": "Product[PK]"});
        for (k, v) in change.as_object().unwrap() {
            p[k] = v.clone();
        }
        run(s, "relationship.set", p);
        let before = joined();
        let d = data(s, visual);
        assert_ne!(path(&d), "aggregate", "{change}: {d}");
        assert_eq!(joined(), before, "{change}");
    }
}

/// Whether a statement is a grouped query with a join.
fn is_joined_group(q: &str) -> bool {
    q.contains(" LEFT JOIN ") && (q.contains(" GROUP BY ") || q.contains(" HAVING "))
}

mod postgres {
    use super::*;
    use bicraft_postgres::fake::{self, Reply, Script};
    use bicraft_postgres::tls;
    use bicraft_postgres::types::oid;

    const USER: &str = "reader";
    const PASSWORD: &str = "fold-pg-s3cret";

    /// The fake's answer in dialect `d`: 32-bit whole numbers are `integer` (`int4`) columns.
    fn reply(d: &'static Dialect) -> impl Fn(&str) -> Reply {
        move |q| reply_in(d, q)
    }

    fn reply_in(d: &Dialect, q: &str) -> Reply {
        if q == bicraft_postgres::sql::OBJECTS {
            return Reply::rows(
                &[
                    ("nspname", oid::NAME),
                    ("relname", oid::NAME),
                    ("relkind", oid::TEXT),
                ],
                &[
                    &[Some("public"), Some("product"), Some("r")],
                    &[Some("public"), Some("sales"), Some("r")],
                ],
            );
        }
        let (cols, out) = match answer(d, q) {
            Ok(a) => a,
            Err(e) => return Reply::Error("42601".into(), format!("the fake cannot run `{q}`: {e}")),
        };
        let cols: Vec<(&str, u32)> = cols
            .iter()
            .map(|(n, t, _)| {
                let o = match t {
                    Ty::I => oid::INT8,
                    Ty::N => oid::INT4,
                    Ty::F => oid::FLOAT8,
                    Ty::D => oid::NUMERIC,
                };
                (n.as_str(), o)
            })
            .collect();
        let cells: Vec<Vec<Option<&str>>> = out
            .iter()
            .map(|r| r.iter().map(Option::as_deref).collect())
            .collect();
        let refs: Vec<&[Option<&str>]> = cells.iter().map(Vec::as_slice).collect();
        Reply::rows(&cols, &refs)
    }

    fn start(
        product_db: &str,
        d: &'static Dialect,
        measures: &[(&str, &str)],
    ) -> (fake::FakeServer, TempDir, Session, Vec<String>) {
        let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(reply(d)))).unwrap();
        let server = srv.server();
        let query = |t: &str, db: &str| {
            format!(
                "let\n    Source = PostgreSQL.Database(\"{server}\", \"{db}\"),\n    \
                 t = Source{{[Schema=\"public\",Item=\"{t}\"]}}[Data]\nin\n    t"
            )
        };
        let dir = TempDir::new("engine-dq-fold-postgres");
        let (s, visuals) = session(&dir, "postgresql", &query, product_db, measures, |s| {
            s.pg_settings = Some(crate::PgSettings {
                extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
                ..crate::PgSettings::default()
            });
            run(
                s,
                "source.credentials",
                json!({"kind": "postgresql", "server": server, "user": USER, "password": PASSWORD}),
            );
        });
        (srv, dir, s, visuals)
    }

    #[test]
    fn postgresql_iterators_of_sums_related_columns_and_filters_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start("shop", &PG, MEASURES);
        check(&mut s, "postgresql", &visuals);
        let queries = srv.seen().prepared;
        for want in [
            // a sum keeps DAX's blanks
            "SUM(CASE WHEN CAST(\"QTY\" AS double precision) IS NULL AND CAST(\"PRICE\" AS double precision) \
             IS NULL THEN NULL ELSE COALESCE(CAST(\"QTY\" AS double precision), 0) + \
             COALESCE(CAST(\"PRICE\" AS double precision), 0) END) AS ",
            // a Currency by a whole number of the joined dimension, exact
            "SUM(CAST(\"QTY\" AS bigint) * \"bicraft_dq_d0_v0\") AS ",
            // a filter's comparisons count a blank as 0
            "COUNT(CASE WHEN COALESCE(CAST(\"QTY\" AS bigint), CAST(0 AS bigint)) < CAST(5 AS bigint) \
             THEN CAST(\"PRICE\" AS double precision) END) AS ",
            // `IN` matches a blank with nothing
            "(COALESCE(CAST(\"QTY\" AS bigint), CAST(0 AS bigint)) >= CAST(2 AS bigint) AND \
             CAST(\"GRP\" AS bigint) IN (1, 3))",
            "\"CAT\" AS \"bicraft_dq_d0_v2\" FROM \"public\".\"product\" WHERE \"PK\" IS NOT NULL) AS \"bicraft_join0\" \
             ON \"PK\" = \"bicraft_join0_key0\"",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        // by group, the dimension only `RELATED` reads is not a group key
        assert!(
            queries
                .iter()
                .any(|q| is_joined_group(q) && q.ends_with(" GROUP BY \"GRP\"")),
            "{queries:#?}"
        );
        let count = || srv.seen().prepared.iter().filter(|q| is_joined_group(q)).count();
        hostile(&mut s, &visuals[0], &count);
    }

    /// Over `integer` columns, measures past 2^31 (a product of two columns in a condition among
    /// them) are answered by the grouped query: no part of a row expression, conditions
    /// included, is computed in `integer`.
    #[test]
    fn postgresql_integer_columns_past_2_31_are_sent_in_the_group_by() {
        let mut measures = all_measures();
        measures.push((
            "PairIf",
            "COUNTX(FILTER(Sales, Sales[QTY] * Sales[GRP] * 1000000000 > 3000000000), Sales[ID])",
        ));
        let (srv, _dir, mut s, visuals) = start("shop", &PG_INT, &measures);
        check(&mut s, "postgresql", &visuals);
        let queries = srv.seen().prepared;
        let want = "COUNT(CASE WHEN COALESCE(CAST(\"QTY\" AS bigint) * CAST(\"GRP\" AS bigint) * \
                    CAST(1000000000 AS bigint), CAST(0 AS bigint)) > CAST(3000000000 AS bigint) \
                    THEN CAST(\"ID\" AS bigint) END) AS ";
        assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
    }

    #[test]
    fn postgresql_related_columns_of_another_connection_read_the_rows() {
        let (srv, _dir, s, visuals) = start("other", &PG, MEASURES);
        let d = data(&s, &visuals[0]);
        assert_eq!(d["status"], "ok", "{d}");
        assert_ne!(path(&d), "aggregate", "{d}");
        assert!(srv.seen().prepared.iter().all(|q| !is_joined_group(q)));
    }
}

mod mysql {
    use super::*;
    use bicraft_mysql::fake::{self, Col, Reply, Script};
    use bicraft_mysql::tls;
    use bicraft_mysql::types::field;

    const USER: &str = "reader";
    const PASSWORD: &str = "fold-my-s3cret";

    fn reply(q: &str) -> Reply {
        if q == bicraft_mysql::sql::OBJECTS {
            return Reply::rows(
                &[
                    Col::new("TABLE_SCHEMA", field::VAR_STRING),
                    Col::new("TABLE_NAME", field::VAR_STRING),
                    Col::new("TABLE_TYPE", field::VAR_STRING),
                ],
                &[
                    &[Some("shop"), Some("product"), Some("BASE TABLE")],
                    &[Some("shop"), Some("sales"), Some("BASE TABLE")],
                ],
            );
        }
        let (cols, out) = match answer(&MY, q) {
            Ok(a) => a,
            Err(e) => return Reply::error(1064, "42000", &format!("the fake cannot run `{q}`: {e}")),
        };
        let cols: Vec<Col> = cols
            .iter()
            .map(|(n, t, _)| {
                let f = match t {
                    Ty::I | Ty::N => field::LONGLONG,
                    Ty::F => field::DOUBLE,
                    Ty::D => field::NEWDECIMAL,
                };
                Col::new(n, f)
            })
            .collect();
        let cells: Vec<Vec<Option<&str>>> = out
            .iter()
            .map(|r| r.iter().map(Option::as_deref).collect())
            .collect();
        let refs: Vec<&[Option<&str>]> = cells.iter().map(Vec::as_slice).collect();
        Reply::rows(&cols, &refs)
    }

    #[test]
    fn mysql_iterators_of_sums_related_columns_and_filters_are_sent_in_the_group_by() {
        let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(reply))).unwrap();
        let server = srv.server();
        let query = |t: &str, _: &str| {
            format!(
                "let\n    Source = MySQL.Database(\"{server}\", \"shop\"),\n    \
                 t = Source{{[Schema=\"shop\",Item=\"{t}\"]}}[Data]\nin\n    t"
            )
        };
        let dir = TempDir::new("engine-dq-fold-mysql");
        let (mut s, visuals) = session(&dir, "mysql", &query, "shop", MEASURES, |s| {
            s.mysql_settings = Some(crate::MySqlSettings {
                extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
                ..crate::MySqlSettings::default()
            });
            run(
                s,
                "source.credentials",
                json!({"kind": "mysql", "server": server, "user": USER, "password": PASSWORD}),
            );
        });
        check(&mut s, "mysql", &visuals);
        let queries = srv.seen().queries;
        for want in [
            "SUM(CASE WHEN CAST(`QTY` AS SIGNED) IS NULL AND `PRICE` IS NULL THEN NULL ELSE \
             COALESCE(CAST(`QTY` AS SIGNED), 0) + COALESCE(`PRICE`, 0) END) AS ",
            "SUM(CAST(`QTY` AS SIGNED) * `bicraft_dq_d0_v0`) AS ",
            "1e0 * CAST(`QTY` AS SIGNED) * `bicraft_dq_d0_v1`",
            "0.5e0",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        let count = || srv.seen().queries.iter().filter(|q| is_joined_group(q)).count();
        hostile(&mut s, &visuals[0], &count);
    }
}

mod snowflake {
    use super::*;
    use crate::refresh::snowflake_tests::fake_snowflake::{Col, SqlAnswer};

    /// `sql` with each `?` replaced by its bind value, in order.
    fn bound(sql: &str, binds: &[String]) -> String {
        let mut values = binds.iter();
        sql.chars()
            .map(|c| match c {
                '?' => values.next().cloned().unwrap_or_else(|| "?".into()),
                c => c.to_string(),
            })
            .collect()
    }

    /// The fake's answer with Snowflake's types: whole numbers `NUMBER(18, 0)` (their sums
    /// `NUMBER(38, 0)`), decimals `NUMBER(19, 4)`, doubles `FLOAT`.
    fn reply(sql: &str, binds: &[String]) -> Result<(Vec<Col>, Vec<Vec<Value>>), String> {
        let (cols, rows) = answer(&SF, &bound(sql, binds))?;
        let cols = cols
            .into_iter()
            .map(|(n, t, sum)| {
                let (ty, p, scale) = match (t, sum) {
                    (Ty::F, _) => ("real", None, None),
                    (Ty::D, _) => ("fixed", Some(if sum { 38 } else { 19 }), Some(4)),
                    (_, _) => ("fixed", Some(if sum { 38 } else { 18 }), Some(0)),
                };
                (n, ty.to_string(), p, scale)
            })
            .collect();
        let rows = rows
            .into_iter()
            .map(|r| {
                r.into_iter()
                    .map(|v| v.map_or(Value::Null, Value::String))
                    .collect()
            })
            .collect();
        Ok((cols, rows))
    }

    #[test]
    fn snowflake_iterators_of_sums_related_columns_and_filters_are_sent_in_the_group_by() {
        let mut tables = HashMap::new();
        for t in ["sales", "product"] {
            tables.insert(
                format!("SHOP.PUBLIC.{t}"),
                FakeTable::new(&[("PK", "fixed", Some(18), Some(0))], Vec::new()),
            );
        }
        let server = FakeServer::start(Account {
            token: TOKEN.into(),
            warehouse: "COMPUTE_WH".into(),
            tables,
            answer: Some(SqlAnswer(Arc::new(reply))),
            ..Account::default()
        });
        let query = |t: &str, db: &str| {
            format!(
                "let\n    Source = Snowflake.Databases(\"{HOST}\", \"COMPUTE_WH\", [Implementation = \"2.0\"]),\n    \
                 D = Source{{[Name = \"{db}\", Kind = \"Database\"]}}[Data],\n    \
                 S = D{{[Name = \"PUBLIC\", Kind = \"Schema\"]}}[Data],\n    \
                 T = S{{[Name = \"{t}\", Kind = \"Table\"]}}[Data]\nin\n    T"
            )
        };
        let dir = TempDir::new("engine-dq-fold-snowflake");
        let (mut s, visuals) = session(&dir, "snowflake", &query, "SHOP", &all_measures(), |s| {
            snowflake(s, &server)
        });
        check(&mut s, "snowflake", &visuals);
        let queries = server.statements();
        for want in [
            // exact NUMBER arithmetic, a double as DOUBLE
            "SUM(CASE WHEN CAST(\"QTY\" AS DOUBLE) IS NULL AND CAST(\"PRICE\" AS DOUBLE) IS NULL THEN NULL \
             ELSE COALESCE(CAST(\"QTY\" AS DOUBLE), 0) + COALESCE(CAST(\"PRICE\" AS DOUBLE), 0) END) AS ",
            "SUM(\"QTY\" * \"bicraft_dq_d0_v0\") AS ",
            "SUM(\"QTY\" * (1000000000)) AS ",
            "CAST(5e-1 AS DOUBLE)",
            "COUNT(CASE WHEN COALESCE(\"QTY\", (0)) < (5) THEN CAST(\"PRICE\" AS DOUBLE) END) AS ",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        let count = || server.statements().iter().filter(|q| is_joined_group(q)).count();
        hostile(&mut s, &visuals[0], &count);
    }
}

mod sqlserver {
    use super::*;
    use bicraft_sqlserver::fake::{self, Script, tok};
    use bicraft_sqlserver::tls;

    const USER: &str = "reader";
    const PASSWORD: &str = "fold-ms-s3cret";
    /// `decimal(38, 4)` and `money`.
    const DECIMAL: &[u8] = &[0x6A, 17, 38, 4];
    const MONEY: &[u8] = &[0x6E, 8];

    /// A decimal's text (`-12.3400`, `0`) in ten-thousandths.
    fn units(t: &str) -> i128 {
        let (neg, t) = t.strip_prefix('-').map_or((false, t), |t| (true, t));
        let (whole, frac) = t.split_once('.').unwrap_or((t, ""));
        let frac = format!("{frac:0<4}");
        let v = whole.parse::<i128>().unwrap() * 10_000 + frac[..4].parse::<i128>().unwrap();
        if neg { -v } else { v }
    }

    /// The fake's answer as TDS tokens: `int`, `bigint`, `float`, `decimal(38, 4)`, and `money`
    /// for the Sales column AMOUNT.
    fn reply(q: &str) -> Option<Vec<u8>> {
        if q == bicraft_sqlserver::sql::objects(None) {
            let mut t = tok::columns(&[
                ("name", tok::NVARCHAR),
                ("name", tok::NVARCHAR),
                ("type", tok::NVARCHAR),
            ]);
            for name in ["product", "sales"] {
                t.extend_from_slice(&tok::row(&[
                    &tok::nvarchar(Some("dbo")),
                    &tok::nvarchar(Some(name)),
                    &tok::nvarchar(Some("U ")),
                ]));
            }
            return Some(t);
        }
        let (cols, out) = match answer(&MS, q) {
            Ok(a) => a,
            Err(e) => return Some(tok::error(8115, 16, &format!("the fake cannot run `{q}`: {e}"))),
        };
        let types: Vec<&[u8]> = cols
            .iter()
            .map(|(n, t, _)| match t {
                Ty::N => tok::INT,
                Ty::I => tok::BIGINT,
                Ty::F => tok::FLOAT,
                Ty::D if n == "AMOUNT" => MONEY,
                Ty::D => DECIMAL,
            })
            .collect();
        let names: Vec<(&str, &[u8])> = cols
            .iter()
            .zip(&types)
            .map(|((n, ..), t)| (n.as_str(), *t))
            .collect();
        let mut t = tok::columns(&names);
        for r in &out {
            let vals: Vec<Vec<u8>> = r
                .iter()
                .zip(&types)
                .map(|(v, ty)| match (v, *ty) {
                    (None, _) => vec![0],
                    (Some(v), tok::INT) => tok::int(Some(v.parse().unwrap())),
                    (Some(v), tok::BIGINT) => tok::bigint(v.parse().unwrap()),
                    (Some(v), tok::FLOAT) => tok::float(v.parse().unwrap()),
                    (Some(v), MONEY) => {
                        let u = i64::try_from(units(v)).unwrap();
                        [
                            &[8u8][..],
                            &((u >> 32) as i32).to_le_bytes(),
                            &(u as u32).to_le_bytes(),
                        ]
                        .concat()
                    }
                    (Some(v), _) => {
                        let u = units(v);
                        [&[17u8, u8::from(u >= 0)][..], &u.unsigned_abs().to_le_bytes()].concat()
                    }
                })
                .collect();
            let refs: Vec<&[u8]> = vals.iter().map(Vec::as_slice).collect();
            t.extend_from_slice(&tok::row(&refs));
        }
        Some(t)
    }

    #[test]
    fn sql_server_iterators_of_sums_related_columns_and_filters_are_sent_in_the_group_by() {
        let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(reply))).unwrap();
        let server = srv.server();
        let query = |t: &str, db: &str| {
            format!(
                "let\n    Source = Sql.Database(\"{server}\", \"{db}\"),\n    \
                 t = Source{{[Schema=\"dbo\",Item=\"{t}\"]}}[Data]\nin\n    t"
            )
        };
        let dir = TempDir::new("engine-dq-fold-sqlserver");
        let (mut s, visuals) = session(&dir, "sqlserver", &query, "shop", &all_measures(), |s| {
            s.sql_settings = Some(crate::SqlSettings {
                extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
                ..crate::SqlSettings::default()
            });
            run(
                s,
                "source.credentials",
                json!({"server": server, "user": USER, "password": PASSWORD}),
            );
        });
        check(&mut s, "sqlserver", &visuals);
        let queries = srv.seen().batches;
        for want in [
            // never an `int` product or sum: past 2^31 it fails
            "SUM(CAST([QTY] AS bigint) * CAST(1000000000 AS bigint)) AS ",
            "MAX(CASE WHEN CAST([QTY] AS bigint) IS NULL AND CAST(2147483647 AS bigint) IS NULL THEN NULL ",
            "COUNT_BIG(CASE WHEN COALESCE(CAST([QTY] AS bigint) * CAST(1000000000 AS bigint), \
             CAST(0 AS bigint)) > CAST(3000000000 AS bigint) THEN CAST([ID] AS bigint) END) AS ",
            // a Currency (money, decimal) by a whole number, exact
            "SUM(CAST([QTY] AS bigint) * [bicraft_dq_d0_v0]) AS ",
            "CAST(5e-1 AS float)",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        let count = || srv.seen().batches.iter().filter(|q| is_joined_group(q)).count();
        hostile(&mut s, &visuals[0], &count);
    }
}

mod databricks {
    use super::*;
    use crate::refresh::tests::fake_databricks::{FakeServer, FakeTable, SqlAnswer, Warehouse};

    const DB_HOST: &str = "dbc-fold.cloud.databricks.com";
    const DB_TOKEN: &str = "fold-databricks-token-0000";

    /// `sql` with each `:pN` replaced by its parameter's value.
    fn bound(sql: &str, params: &[String]) -> String {
        let mut out = sql.to_string();
        for (i, v) in params.iter().enumerate().rev() {
            out = out.replace(&format!(":p{i}"), v);
        }
        out
    }

    /// A statement's columns `(name, type_name, type_text)` and rows.
    type Answered = (Vec<(String, String, String)>, Vec<Vec<Value>>);

    /// The fake's answer with Spark's types: `INT`, `BIGINT`, `DOUBLE`, `DECIMAL(38,4)`.
    fn reply(sql: &str, params: &[String]) -> Result<Answered, String> {
        let (cols, rows) = answer(&DBX, &bound(sql, params))?;
        let cols = cols
            .into_iter()
            .map(|(n, t, _)| {
                let (ty, text) = match t {
                    Ty::N => ("INT", "int"),
                    Ty::I => ("LONG", "bigint"),
                    Ty::F => ("DOUBLE", "double"),
                    Ty::D => ("DECIMAL", "decimal(38,4)"),
                };
                (n, ty.to_string(), text.to_string())
            })
            .collect();
        let rows = rows
            .into_iter()
            .map(|r| {
                r.into_iter()
                    .map(|v| v.map_or(Value::Null, Value::String))
                    .collect()
            })
            .collect();
        Ok((cols, rows))
    }

    #[test]
    fn databricks_iterators_of_sums_related_columns_and_filters_are_sent_in_the_group_by() {
        let mut tables = HashMap::new();
        for t in ["sales", "product"] {
            tables.insert(
                format!("main.shop.{t}"),
                FakeTable::new(&[("PK", "INT", "int")], Vec::new()),
            );
        }
        let server = FakeServer::start(Warehouse {
            token: DB_TOKEN.into(),
            warehouse_id: "0123abcd".into(),
            tables,
            answer: Some(SqlAnswer(Arc::new(reply))),
            ..Warehouse::default()
        });
        let query = |t: &str, db: &str| {
            format!(
                "let\n    Source = DatabricksMultiCloud.Catalogs(\"{DB_HOST}\", \"/sql/1.0/warehouses/0123abcd\", \
                 [Catalog = null, Database = null, EnableAutomaticProxyDiscovery = null]),\n    \
                 main_Database = Source{{[Name = \"main\", Kind = \"Database\"]}}[Data],\n    \
                 S = main_Database{{[Name = \"{db}\", Kind = \"Schema\"]}}[Data],\n    \
                 T = Table.SelectRows(S, each [Name] = \"{t}\"){{0}}[Data]\nin\n    T"
            )
        };
        let dir = TempDir::new("engine-dq-fold-databricks");
        let (mut s, visuals) = session(&dir, "databricks", &query, "shop", &all_measures(), |s| {
            s.test_endpoint = Some(TestEndpoint {
                host: DB_HOST.into(),
                base: server.base.clone(),
                settings: bicraft_databricks::Settings {
                    poll_initial: Duration::from_millis(5),
                    poll_max: Duration::from_millis(20),
                    retry_delay: Duration::from_millis(1),
                    ..bicraft_databricks::Settings::default()
                },
            });
            s.token_source = Some(TokenSource(Arc::new(|| {
                bicraft_databricks::Token::new(DB_TOKEN).ok_or_else(|| "no token".to_string())
            })));
        });
        check(&mut s, "databricks", &visuals);
        let queries = server.statements();
        for want in [
            // never Spark's `INT` or `BIGINT` arithmetic, which wraps without ANSI mode
            "SUM(CAST(`QTY` AS DECIMAL(38,0)) * CAST(1000000000 AS DECIMAL(38,0))) AS ",
            "SUM(CAST(`QTY` AS DECIMAL(38,0)) * `bicraft_dq_d0_v0`) AS ",
            "COALESCE(CAST(`QTY` AS DECIMAL(38,0)) * CAST(1000000000 AS DECIMAL(38,0)), CAST(0 AS DECIMAL(38,0))) \
             > CAST(3000000000 AS DECIMAL(38,0))",
            "CAST(5e-1 AS DOUBLE)",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        let count = || server.statements().iter().filter(|q| is_joined_group(q)).count();
        hostile(&mut s, &visuals[0], &count);
    }
}
