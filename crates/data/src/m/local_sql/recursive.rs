//! `WITH RECURSIVE`: the rows of a `WITH` query that names itself. Its first parts are run once, then its last one over
//! the rows the turn before gave, until a turn gives none (SQLite's *The WITH Clause*, DuckDB's *Recursive CTEs*). Each
//! turn that goes on adds a row, so the rows a query may hold bound the turns too.
//!
//! Role: evaluate sql query

use std::rc::Rc;

use super::{CteEnv, Cx, Fam, Rel, known, one_int_type, v};
use crate::m::local_sql::Dialect;
use crate::m::local_sql::ast::{Expr, Item, Query, Select, SetOp};
use crate::m::local_sql::collate::children;
use crate::m::local_sql::parse::query_exprs;
use crate::m::local_sql::store::Different;
use crate::m::local_sql::val::{self, IntTy, Val};
use crate::m::value::Res;

/// Steps of a turn beside those of its rows: its statement is bound again.
const TURN: u64 = 16;

/// How often a query, and those inside it, read a table by this name.
pub(super) fn readings(q: &Query, name: &str) -> usize {
    let mut n = 0usize;
    let mut queries = vec![q];
    let mut exprs: Vec<&Expr> = Vec::new();
    loop {
        if let Some(e) = exprs.pop() {
            if let Expr::Subquery(q) | Expr::Exists(q) | Expr::InQuery { query: q, .. } = e {
                queries.push(q);
            }
            exprs.extend(children(e));
            continue;
        }
        let Some(q) = queries.pop() else { return n };
        // (the expressions of the queries in `FROM` and `WITH` are among these)
        exprs.extend(query_exprs(q));
        let mut inner = vec![q];
        while let Some(q) = inner.pop() {
            inner.extend(q.ctes.iter().map(|c| &*c.query));
            for f in q.parts.iter().filter_map(|p| p.from.as_ref()) {
                for t in std::iter::once(&f.first).chain(f.joins.iter().map(|j| &j.table)) {
                    match &t.query {
                        Some(q) => inner.push(q),
                        None => n += usize::from(t.schema.is_none() && t.name.eq_ignore_ascii_case(name)),
                    }
                }
            }
        }
    }
}

/// Why the last part of such a query is not run, if it is not: it reads the query once, in its own `FROM`, and gives
/// each of the rows it reads its own rows, so that a turn is the same row by row (SQLite) or at once (DuckDB).
fn not_run(part: &Select, name: &str, d: Dialect) -> Option<&'static str> {
    let Some(from) = &part.from else {
        return Some("in a subquery");
    };
    let is = |t: &crate::m::local_sql::ast::TableRef| {
        t.query.is_none() && t.schema.is_none() && t.name.eq_ignore_ascii_case(name)
    };
    let first = is(&from.first);
    if !first && !from.joins.iter().any(|j| is(&j.table)) {
        return Some("in a subquery");
    }
    if from.joins.iter().any(|j| j.right || (j.left && is(&j.table))) {
        return Some("on the side of an outer join that may be empty");
    }
    let grouped = part.distinct
        || !part.group.is_empty()
        || part.group_all
        || part.having.is_some()
        || part.qualify.is_some();
    let several = part.items.iter().any(|i| match i {
        Item::Expr { expr, .. } => super::has_aggregate(expr) || windowed(expr),
        Item::Star { .. } => false,
    });
    match grouped || several {
        true => Some("with DISTINCT, a group, an aggregate or a window"),
        false if d == Dialect::Duckdb && part.filter.as_ref().is_some_and(super::has_aggregate) => {
            Some("with an aggregate")
        }
        false => None,
    }
}

/// Whether a window function is somewhere in `e`.
fn windowed(e: &Expr) -> bool {
    let mut stack = vec![e];
    while let Some(e) = stack.pop() {
        if matches!(e, Expr::Func { over: Some(_), .. }) {
            return true;
        }
        stack.extend(children(e));
    }
    false
}

impl Cx<'_> {
    /// The rows of `c`, whose query names itself `n` times; its columns alone with `probe`.
    pub(super) fn recursive(&self, c: &Rc<CteEnv>, n: usize, probe: bool) -> Res<Rel> {
        let q = &*c.query;
        let refuse =
            |what: &str| super::refuse(format!("the WITH query `{}`, which names itself {what}", c.name));
        let (Some((last, before)), Some((op, _))) = (q.parts.split_last(), q.ops.split_last()) else {
            return refuse("without a UNION");
        };
        let (SetOp::Union, all) = *op else {
            return refuse("after a set operator other than UNION");
        };
        if n != 1 {
            return refuse("more than once");
        }
        if let Some(why) = not_run(last, &c.name, self.d) {
            return refuse(why);
        }
        if !q.order.is_empty() || !q.ctes.is_empty() || q.by_name.iter().any(|b| *b) {
            return refuse("with ORDER BY, a WITH of its own or UNION BY NAME");
        }
        // SQLite stops at the rows of its LIMIT, which may be the only end it has
        let bound = |e: &Option<Expr>| match e.as_ref().map(super::literal_int) {
            None => Ok(None),
            Some(Some(n)) if self.d == Dialect::Sqlite => Ok(usize::try_from(n).ok()),
            Some(_) => refuse("with this LIMIT or OFFSET").map(|_: Rel| None),
        };
        let (limit, offset) = (bound(&q.limit)?, bound(&q.offset)?.unwrap_or(0));
        let most = limit.map_or(usize::MAX, |n| n.saturating_add(offset));

        let mut first = Query {
            ctes: Vec::new(),
            parts: before.to_vec(),
            ops: q.ops.clone(),
            by_name: q.by_name.clone(),
            order: Vec::new(),
            limit: None,
            offset: None,
        };
        first.ops.pop();
        first.by_name.truncate(first.ops.len());
        let mut out = self.query(&first, c.view.as_deref(), c.depth, probe)?;
        c.name_columns(&mut out)?;
        let mut int = None;
        if self.d == Dialect::Duckdb {
            one_int_type(&mut out);
            int = Some(declared(&out));
        }
        let colls = out.cols.iter().map(|c| known(c.coll)).collect::<Res<Vec<_>>>()?;
        if !all {
            let kept = self.different(&out.rows, colls.clone())?;
            out.rows.keep(&kept);
        }
        let mut seen = Different::new(colls, self.d);
        for (i, r) in out.rows.iter().enumerate().filter(|_| !all) {
            if let Err(hash) = v(seen.find(&out.rows, &r))? {
                seen.add(i, hash);
            }
        }
        let mut from = 0;
        loop {
            self.tick(TURN)?;
            let turn = Rel {
                cols: out.cols.clone(),
                rows: out.rows.part(from..out.rows.len()),
            };
            let done = turn.rows.is_empty();
            from = out.rows.len();
            // (its columns are bound once, even when there is no row to go on from)
            if (done && from > 0) || from >= most {
                break;
            }
            if let Ok(mut t) = c.turn.try_borrow_mut() {
                *t = Some(Rc::new(turn));
            }
            let made = self.select(last, c.view.as_deref(), c.depth, &[], None, probe);
            if let Ok(mut t) = c.turn.try_borrow_mut() {
                *t = None;
            }
            let mut made = made?;
            self.fits(&out, &mut made, int.as_deref())?;
            self.check_rows(out.rows.len().saturating_add(made.rows.len()))?;
            for r in made.rows.iter() {
                if !all {
                    match v(seen.find(&out.rows, &r))? {
                        Ok(_) => continue,
                        Err(hash) => seen.add(out.rows.len(), hash),
                    }
                }
                out.rows.push(&r);
            }
            if done || probe {
                break;
            }
        }
        for (i, c) in out.cols.iter_mut().enumerate() {
            // (SQLite's columns hold what each row gives)
            if self.d == Dialect::Sqlite || !c.typed {
                c.typed = false;
                c.ty = super::infer_type(&out.rows, i, self.d);
            }
        }
        if offset > 0 || limit.is_some() {
            out.rows = out.rows.part(offset..most);
        }
        Ok(out)
    }

    /// Checks the rows of a turn against the columns of the first parts, whose types DuckDB casts them to.
    fn fits(&self, out: &Rel, made: &mut Rel, int: Option<&[Option<IntTy>]>) -> Res<()> {
        if out.cols.len() != made.cols.len() {
            return super::fail(
                "The parts of a recursive WITH query have different numbers of columns.".into(),
            );
        }
        let Some(int) = int else { return Ok(()) };
        for (i, (a, b)) in out.cols.iter().zip(&made.cols).enumerate() {
            let same = a.fam == b.fam || (a.fam.text() && (b.fam.text() || b.fam == Fam::Null));
            if !same || matches!(a.fam, Fam::Dec | Fam::Null) {
                return super::refuse(format!(
                    "a recursive WITH query whose column `{}` is {} then {} in DuckDB",
                    a.name,
                    a.fam.name(),
                    b.fam.name()
                ));
            }
            let Some(Some(ty)) = int.get(i) else { continue };
            let mut error = None;
            if let Some(c) = made.rows.column_mut(i) {
                *c = c.map(|x| match x {
                    Val::Int(..) => val::cast(&x, ty.name(), &[], self.d).unwrap_or_else(|e| {
                        error.get_or_insert(e);
                        x
                    }),
                    x => x,
                });
            }
            v(error.map_or(Ok(()), Err))?;
        }
        Ok(())
    }
}

/// The integer type of each column that has one, in DuckDB.
fn declared(rel: &Rel) -> Vec<Option<IntTy>> {
    let of = |i: usize| {
        let held = rel.rows.column(i).map(|c| c.samples()).unwrap_or_default();
        let held = held.iter().find_map(|v| match v {
            Val::Int(_, t, _) => Some(*t),
            _ => None,
        });
        rel.cols.get(i).and_then(|c| c.int).or(held)
    };
    (0..rel.cols.len()).map(of).collect()
}
