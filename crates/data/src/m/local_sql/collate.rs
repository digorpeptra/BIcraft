//! SQLite's collations, the rules its text is compared by: `BINARY` (bytes), `NOCASE` (ASCII
//! letters without their case) and `RTRIM` (spaces at the end left out), a column's own or an
//! expression's `COLLATE` (<https://www.sqlite.org/datatype3.html> §7; docs/formats/local-sql.md,
//! *Collations*).
//!
//! Role: compare text sql

use std::rc::Rc;

use super::ast::{Expr, Query};
use super::parse::query_exprs;
use super::val::Val;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coll {
    Binary,
    NoCase,
    Rtrim,
    /// A collation the application that wrote a SQLite file defined, or one of DuckDB's: a query
    /// comparing by it is refused.
    Unknown,
}

impl Coll {
    /// The collation SQLite itself defines under this name.
    pub fn named(name: &str) -> Option<Coll> {
        [
            ("BINARY", Coll::Binary),
            ("NOCASE", Coll::NoCase),
            ("RTRIM", Coll::Rtrim),
        ]
        .into_iter()
        .find_map(|(n, c)| n.eq_ignore_ascii_case(name).then_some(c))
    }

    /// The text whose bytes compare as `v` does by this collation; other values as they are.
    pub(crate) fn fold(self, v: Val) -> Val {
        match (self, v) {
            (Coll::NoCase, Val::Text(t)) if t.bytes().any(|b| b.is_ascii_uppercase()) => {
                Val::Text(Rc::from(t.to_ascii_lowercase()))
            }
            (Coll::Rtrim, Val::Text(t)) if t.ends_with(' ') => Val::Text(Rc::from(t.trim_end_matches(' '))),
            (_, v) => v,
        }
    }
}

/// The collation an expression's own `COLLATE`, or one inside it, gives the comparisons it is in.
pub(crate) fn explicit(e: &Expr) -> Option<Coll> {
    let mut stack = vec![e];
    while let Some(e) = stack.pop() {
        if let Expr::Collate(_, c) = e {
            return Some(*c);
        }
        // the first one from the left; a subquery's do not count outside it
        let mut inside = children(e);
        inside.reverse();
        stack.extend(inside);
    }
    None
}

/// The expressions right under one, from the left, without those of its subqueries.
pub(super) fn children(e: &Expr) -> Vec<&Expr> {
    match e {
        Expr::Neg(x) | Expr::Pos(x) | Expr::Not(x) | Expr::Cast(x, _) | Expr::Collate(x, _) => vec![x],
        Expr::IsNull { expr, .. } | Expr::InQuery { expr, .. } => vec![expr],
        Expr::Binary(_, a, b) => vec![a, b],
        Expr::InList { expr, list, .. } => std::iter::once(&**expr).chain(list).collect(),
        Expr::Between { expr, low, high, .. } => vec![expr, low, high],
        Expr::Like { expr, pattern, .. } => vec![expr, pattern],
        Expr::Case {
            operand,
            whens,
            otherwise,
        } => operand
            .iter()
            .map(|x| &**x)
            .chain(whens.iter().flat_map(|(w, t)| [w, t]))
            .chain(otherwise.iter().map(|x| &**x))
            .collect(),
        Expr::Func { args, .. } => args.iter().collect(),
        Expr::Interval { amount, .. } => vec![amount],
        Expr::Subquery(_)
        | Expr::Exists(_)
        | Expr::Null
        | Expr::Bool(_)
        | Expr::Number(_)
        | Expr::Str(_)
        | Expr::Column { .. } => Vec::new(),
    }
}

/// Whether a query reads a column named `name`, in its subqueries and windows too.
pub(crate) fn names_column(q: &Query, name: &str) -> bool {
    let mut stack = query_exprs(q);
    while let Some(e) = stack.pop() {
        match e {
            Expr::Column { name: n, .. } if n.eq_ignore_ascii_case(name) => return true,
            Expr::Subquery(q) | Expr::Exists(q) | Expr::InQuery { query: q, .. } => {
                stack.extend(query_exprs(q))
            }
            Expr::Func { over, mods, .. } => {
                if let Some(w) = over {
                    stack.extend(&w.partition);
                    stack.extend(w.order.iter().map(|o| &o.expr));
                }
                stack.extend(mods.iter().flat_map(|m| m.exprs()));
            }
            _ => {}
        }
        stack.extend(children(e));
    }
    false
}
