//! A query over one table that keeps or drops each row by itself, run row by row from the file into
//! columns (docs/formats/local-sql.md, *Evaluation*): neither the table nor the result is held as rows.
//!
//! Role: evaluate sql query (streaming)
//!
//! Taken: one `SELECT` of columns, `*` and expressions of the row, with a `WHERE`, over a table of
//! the file. A query with a join, a group, an aggregate, a window function, a subquery, `WITH`,
//! `DISTINCT`, `QUALIFY`, `ORDER BY`, `LIMIT` or a set operator, or over a view, is run by [`super`],
//! and so is one that fails here, for its error.

use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;

use super::super::ast::{Expr, Item, Query, Select};
use super::super::{Dialect, collate, parse_view};
use super::{B, Catalog, Cx, Fam, Found, Inferred, Mode, Rel, Source, ViewDef, has_aggregate, m_value};
use super::{ColMeta, run_query, run_view, scope_of, to_table};
use crate::m::cols::{Cell, Joined, Rows};
use crate::m::eval::Interp;
use crate::m::lib::table::{col, make_rows};
use crate::m::local_sql::store::Store;
use crate::m::local_sql::val::Val;
use crate::m::value::{Num, Res, Table, Value};

/// The rows of a view as an M table: [`run_view`]'s.
pub(crate) fn view_table(interp: &mut Interp, cat: &dyn Catalog, view: &ViewDef) -> Res<Rc<Table>> {
    if let Some(t) = streamed_view(interp, cat, view) {
        return Ok(t);
    }
    let rel = run_view(interp, cat, view)?;
    to_table(interp, rel)
}

/// A statement's rows as an M table: [`run_query`]'s.
pub(crate) fn query_table(interp: &mut Interp, cat: &dyn Catalog, q: &Query) -> Res<Rc<Table>> {
    if let Some(t) = streamed(interp, cat, q, None, &[]) {
        return Ok(t);
    }
    let rel = run_query(interp, cat, q)?;
    to_table(interp, rel)
}

fn streamed_view(interp: &mut Interp, cat: &dyn Catalog, view: &ViewDef) -> Option<Rc<Table>> {
    let d = cat.dialect();
    let (listed, q) = parse_view(&view.sql, d).ok()?;
    let own = !listed.is_empty() && (d == Dialect::Sqlite || view.columns.is_empty());
    let names = if own { &listed } else { &view.columns };
    streamed(interp, cat, &q, Some(&view.schema), names)
}

/// The one `SELECT` of a query of the form taken.
fn plain(q: &Query) -> Option<&Select> {
    let [s] = q.parts.as_slice() else { return None };
    let whole = q.ctes.is_empty() && q.order.is_empty() && q.limit.is_none() && q.offset.is_none();
    let by_row =
        !s.distinct && s.group.is_empty() && !s.group_all && s.having.is_none() && s.qualify.is_none();
    let mut exprs: Vec<&Expr> = s.filter.iter().collect();
    exprs.extend(s.items.iter().filter_map(|i| match i {
        Item::Expr { expr, .. } => Some(expr),
        Item::Star { .. } => None,
    }));
    if !whole || !by_row || exprs.iter().any(|e| has_aggregate(e)) {
        return None;
    }
    while let Some(e) = exprs.pop() {
        match e {
            Expr::Subquery(_) | Expr::Exists(_) | Expr::InQuery { .. } => return None,
            Expr::Func { over: Some(_), .. } => return None,
            e => exprs.extend(collate::children(e)),
        }
    }
    Some(s)
}

/// The query's table, its columns named by `names` when there are any; `None` for another form or on
/// an error.
pub(crate) fn streamed(
    interp: &mut Interp,
    cat: &dyn Catalog,
    q: &Query,
    view: Option<&str>,
    names: &[String],
) -> Option<Rc<Table>> {
    if interp.by_rows {
        return None;
    }
    let s = plain(q)?;
    let from = s.from.as_ref().filter(|f| f.joins.is_empty())?;
    if from.first.query.is_some() {
        return None;
    }
    let Ok(Found::Table(key)) = cat.find(&from.first, view) else {
        return None;
    };
    let source = Rc::new(Rel {
        cols: cat.columns(&key)?,
        rows: Store::default(),
    });
    let depth = usize::from(view.is_some());
    // the result's columns, as the query over the table without its rows gives them
    let mut cols: Vec<ColMeta> = {
        let cx = Cx::new(interp, cat);
        cx.cache
            .try_borrow_mut()
            .ok()?
            .insert(key.clone(), Rc::clone(&source));
        cx.query(q, view, depth, true).ok()?.cols
    };
    if !names.is_empty() {
        if names.len() != cols.len() {
            return None;
        }
        for (c, n) in cols.iter_mut().zip(names) {
            c.name = Rc::from(n.as_str());
        }
    } else if view.is_none() && cols.iter().any(|c| c.unnamed.is_some()) {
        return None;
    }
    let cx = Cx::new(interp, cat);
    let rels = [Source::new(&from.first, Rc::clone(&source))];
    let sc = scope_of(&rels, view, depth);
    let filter = match &s.filter {
        Some(w) => Some(cx.bind(w, &sc, &mut Vec::new(), &Mode::Row("WHERE")).ok()?.b),
        None => None,
    };
    let width = sc.width();
    let wins = RefCell::new(Vec::new());
    let mode = Mode::Items {
        wins: &wins,
        width,
        aliases: &[],
    };
    let mut items: Vec<B> = Vec::with_capacity(cols.len());
    for i in &s.items {
        match i {
            Item::Star {
                exclude,
                replace,
                rename,
                ..
            } => {
                if !(replace.is_empty() && rename.is_empty()) {
                    return None;
                }
                let named = |c: &ColMeta| exclude.iter().any(|x| x.eq_ignore_ascii_case(&c.name));
                let kept = source.cols.iter().enumerate().filter(|(_, c)| !named(c));
                items.extend(kept.map(|(i, _)| B::Col(i)));
            }
            Item::Expr { expr, .. } => items.push(cx.bind(expr, &sc, &mut Vec::new(), &mode).ok()?.b),
        }
    }
    // DuckDB's decimals take the largest scale of their column, known after every row
    let scaled = |(c, b): (&ColMeta, &B)| c.fam == Fam::Dec && !matches!(b, B::Col(_));
    if items.len() != cols.len() || cols.iter().zip(&items).any(scaled) {
        return None;
    }
    let computed = items.iter().filter(|b| !matches!(b, B::Col(_))).count() as u64;
    let mut out: Vec<(Joined, Inferred)> = items.iter().map(|_| Default::default()).collect();
    let (mut read, mut kept) = (0usize, 0usize);
    for row in cat.rows(&key)? {
        let row = row.ok()?;
        read += 1;
        cx.check_rows(read).ok()?;
        // a step for the row, one for its filter and one for each value computed; the cells are bounded by the file, and go
        // to packed columns, as those of a table loaded whole (`fastdb`)
        cx.tick(1 + width as u64 / 64).ok()?;
        if let Some(w) = &filter {
            cx.tick(1).ok()?;
            if cx.truth(&cx.eval(w, &row, None).ok()?).ok()? != Some(true) {
                continue;
            }
        }
        kept += 1;
        cx.tick(computed).ok()?;
        for ((b, c), (col, inferred)) in items.iter().zip(&cols).zip(&mut out) {
            let made;
            let v = match b {
                B::Col(i) => row.get(*i).unwrap_or(&Val::Null),
                b => {
                    made = cx.eval(b, &row, None).ok()?;
                    &made
                }
            };
            if !c.typed {
                inferred.add(v);
            }
            push(col, v).ok()?;
        }
    }
    drop(cx);
    let (made, types): (Vec<Joined>, Vec<Inferred>) = out.into_iter().unzip();
    let columns = cols
        .into_iter()
        .zip(types)
        .map(|(c, t)| col(c.name, if c.typed { c.ty } else { t.finish(cat.dialect()) }))
        .collect();
    match make_rows(interp, columns, Rows::of_joined(kept, made)) {
        Ok(Value::Table(t)) => Some(t),
        _ => None,
    }
}

/// Appends a value to a column, as [`m_value`] makes it.
pub(super) fn push(column: &mut Joined, v: &Val) -> Res<()> {
    match v {
        Val::Null => column.push_cell(&Cell::Null),
        Val::Int(i, ..) => match i64::try_from(*i) {
            Ok(i) => column.push_int(i),
            Err(_) => column.push(&Value::Number(Num::int(*i))),
        },
        Val::Real(x) => column.push_cell(&Cell::Double(*x)),
        Val::Text(t) => column.push_cell(&Cell::Text(Cow::Borrowed(t))),
        v => column.push(&m_value(v.clone())?),
    }
    Ok(())
}
