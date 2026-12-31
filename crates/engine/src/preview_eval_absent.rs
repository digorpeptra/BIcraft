//! The members of a dimension with, or without, a row of a fact (`docs/dev/engine.md`, "Measures computed for all
//! the cells"; G833): `FILTER(Customer, ISBLANK(CALCULATE(COUNTROWS(Sales), 'Date'[Year] = 2024)))`.
//!
//! Role: filter table row (fast-path)
//!
//! Each member is a filter context, whose sales are counted to know whether there are any. The rows of
//! the fact say it for all of them at once: one scan marks the keys they hold, under the filters
//! that stay whatever the member, and the condition is a filter on the key.
//!
//! **What is recognised**: `FILTER` of a table told by the key of a relationship, or of `VALUES` of that
//! key, whose condition is one of
//!
//! - `ISBLANK(x)`, `NOT ISBLANK(x)`, `x = BLANK()`, `x == BLANK()`, `x` an aggregation of a column, a count of
//!   rows, a measure that is one, or `CALCULATE` of these;
//! - `x = 0`, `x > 0`, `x < 1`, `x >= 1`, `x` such a count of rows;
//! - `ISEMPTY(Sales)` in `CALCULATE`, of `RELATEDTABLE(Sales)` or `CALCULATETABLE(Sales, …)`.
//!
//! The filters of `CALCULATE` are those that read no row ([`Engine::rowless_filter`]) and name no table the
//! member filters. Anything else is evaluated as before.

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use bicraft_dax::ast::Expr;

use super::super::super::once::inside;
use super::super::super::{Bind, FKind, Fail, Filter, Tab, V, num};
use super::super::{Acc, PredSet, RelKey, by_code, listed};
use super::{Agg, At, Cells, ColId, Done, Engine, Env, FCtx, Halt, Level, Node, Scope, TabId, literal};
use crate::preview::limit;

/// Fewest members worth a scan of the rows for all of them.
const MIN_MEMBERS: usize = limit(256, 2);

/// Conditions whose keys are kept.
const KEPT: usize = 16;

/// Whether a member has a row: what is counted, the filters it is counted under, and whether the members kept
/// are those with one.
struct Presence<'e> {
    what: What<'e>,
    filters: Vec<&'e Expr>,
    with: bool,
}

#[derive(Clone, Copy)]
enum What<'e> {
    /// An expression that is blank without a row, or 0 when it `counts`.
    Value(&'e Expr, bool),
    /// The rows of this table.
    Rows(TabId),
}

/// The keys a condition keeps: the column, and whether each of its codes is kept.
type Keys = Rc<(ColId, Arc<Vec<bool>>)>;

/// What they are kept for: the condition, the source, the filters and the relationships.
#[derive(PartialEq)]
pub(in crate::preview::general) struct Asked(String, Vec<u64>, RelKey);

/// The conditions met last.
pub(in crate::preview::general) type Met = Vec<(Asked, Keys)>;

fn call_of<'e>(e: &'e Expr, f: &str) -> Option<&'e [Option<Expr>]> {
    match e {
        Expr::Call { name, args, .. } if name.eq_ignore_ascii_case(f) => Some(args),
        _ => None,
    }
}

impl Engine<'_, '_> {
    /// The condition `e` of a `FILTER`, as whether a member has a row.
    fn presence<'e>(&mut self, e: &'e Expr, env: &Env, depth: usize) -> Option<Presence<'e>> {
        if depth > 8 {
            return None;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Unary { op, operand, .. } if op.eq_ignore_ascii_case("NOT") => {
                let p = self.presence(operand, env, d)?;
                Some(Presence { with: !p.with, ..p })
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let (x, k, op) = match (literal(lhs), literal(rhs)) {
                    (None, _) => (lhs, rhs, op.as_str()),
                    (Some(_), None) => (
                        rhs,
                        lhs,
                        match op.as_str() {
                            "<" => ">",
                            "<=" => ">=",
                            ">" => "<",
                            ">=" => "<=",
                            other => other,
                        },
                    ),
                    _ => return None,
                };
                let blank = call_of(k, "BLANK").is_some_and(<[_]>::is_empty);
                let n = literal(k).and_then(|v| match v {
                    V::Num(_) => num(&v).ok().flatten(),
                    _ => None,
                });
                let mut p = self.value_there(x, env)?;
                let counts = matches!(p.what, What::Value(_, true));
                p.with = match (op, n) {
                    ("==", None) if blank => false,
                    // (a sum may be 0 with rows)
                    ("=", None) if blank && counts => false,
                    ("=", Some(0.0)) | ("<", Some(1.0)) | ("<=", Some(0.0)) if counts => false,
                    (">", Some(0.0)) | (">=", Some(1.0)) | ("<>", Some(0.0)) if counts => true,
                    _ => return None,
                };
                Some(p)
            }
            Expr::Call { name, args, .. } => match (name.to_ascii_uppercase().as_str(), args.as_slice()) {
                ("NOT", [Some(x)]) => {
                    let p = self.presence(x, env, d)?;
                    Some(Presence { with: !p.with, ..p })
                }
                ("ISBLANK", [Some(x)]) => self.value_there(x, env),
                ("ISEMPTY", [Some(t)]) => {
                    let (t, filters) = match t {
                        Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("CALCULATETABLE") => {
                            let (t, filters) = args.split_first()?;
                            (t.as_ref()?, filters.iter().flatten().collect())
                        }
                        t => (call_of(t, "RELATEDTABLE")?.first()?.as_ref()?, Vec::new()),
                    };
                    Some(Presence {
                        what: What::Rows(self.fact_named(t, env)?),
                        filters,
                        with: false,
                    })
                }
                ("CALCULATE", [Some(x), filters @ ..]) => {
                    let t = call_of(x, "ISEMPTY")?.first()?.as_ref()?;
                    Some(Presence {
                        what: What::Rows(self.fact_named(t, env)?),
                        filters: filters.iter().flatten().collect(),
                        with: false,
                    })
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn fact_named(&self, e: &Expr, env: &Env) -> Option<TabId> {
        match e {
            Expr::Name { name, .. } if !env.iter().any(|(n, _)| *n == name.to_lowercase()) => {
                self.table_id(name)
            }
            _ => None,
        }
    }

    /// `x` as a value that is blank for a member without a row.
    fn value_there<'e>(&mut self, x: &'e Expr, env: &Env) -> Option<Presence<'e>> {
        let of = |what, filters| Presence {
            what,
            filters,
            with: false,
        };
        // (without a measure or `CALCULATE`, the row is no filter)
        if let Some([Some(body), filters @ ..]) = call_of(x, "CALCULATE") {
            let (agg, _) = self.direct_agg(body, env, 0)?;
            let what = What::Value(body, agg == Agg::CountRows);
            return Some(of(what, filters.iter().flatten().collect()));
        }
        if let Some([Some(rows)]) = call_of(x, "COUNTROWS")
            && let Some([Some(t)]) = call_of(rows, "RELATEDTABLE")
        {
            return Some(of(What::Rows(self.fact_named(t, env)?), Vec::new()));
        }
        let Expr::Column { table, name, .. } = x else {
            return None;
        };
        self.measure_def(table.as_deref(), name)?;
        let (agg, _) = self.direct_agg(x, env, 0)?;
        Some(of(What::Value(x, agg == Agg::CountRows), Vec::new()))
    }

    /// Whether `e` names a column of `cols` or one of their tables.
    fn names_any(&mut self, e: &Expr, cols: &HashSet<ColId>) -> bool {
        let own = match e {
            Expr::Column { .. } => self.col_ref(e).is_none_or(|c| cols.contains(&c)),
            Expr::Name { name, .. } => self
                .table_id(name)
                .is_some_and(|t| self.table_cols(t).iter().any(|c| cols.contains(c))),
            // (`ALL()` removes every filter, the member's too)
            Expr::Call { args, .. } => args.is_empty(),
            _ => false,
        };
        own || inside(e).into_iter().any(|x| self.names_any(x, cols))
    }

    /// The keys `FILTER(src, pred)` keeps in `fc`, when its condition is whether a member has a row.
    pub(in crate::preview::general) fn keys_with_rows(
        &mut self,
        src: &Expr,
        pred: &Expr,
        fc: &FCtx,
        env: &Env,
    ) -> Result<Option<Keys>, Fail> {
        if super::off() || self.store.is_none() || !self.groups.is_empty() || self.reads_a_source() {
            return Ok(None);
        }
        let Some(p) = self.presence(pred, env, 0) else {
            return Ok(None);
        };
        // the members: the rows of a table, or the values of a key
        let (dim, of_key) = match src {
            Expr::Name { .. } => match self.fact_named(src, env) {
                Some(t) => (t, None),
                None => return Ok(None),
            },
            _ => {
                let args = call_of(src, "VALUES").or_else(|| call_of(src, "DISTINCT"));
                let c = match args {
                    Some([Some(c)]) => self.col_ref(c),
                    _ => None,
                };
                match c {
                    Some(c) => (self.col_table(c)?, Some(c)),
                    None => return Ok(None),
                }
            }
        };
        let (agg, counted, fact) = match p.what {
            What::Rows(t) => (Agg::CountRows, None, t),
            What::Value(x, _) => match self.direct_agg(x, env, 0) {
                Some((agg, c)) => (agg, Some(c), self.col_table(c)?),
                None => return Ok(None),
            },
        };
        // (a count of blanks is one of rows without a value)
        if fact == dim || agg == Agg::CountBlank || self.rows(dim)? < MIN_MEMBERS {
            return Ok(None);
        }
        let Some((rel, _)) = self.only_way(fc, fact, dim)? else {
            return Ok(None);
        };
        let Some(key) = self.rels.get(rel).filter(|r| r.to_one).map(|r| r.to) else {
            return Ok(None);
        };
        let dk = self.col(key)?;
        let told = dk.values.len() == self.rows(dim)?.saturating_add(1) && !self.blank_code_kept(&dk)?;
        if of_key.is_some_and(|c| c != key) || !told || !self.keyed(fc, dim)? {
            return Ok(None);
        }
        let replaced = match of_key {
            Some(c) => HashSet::from([c]),
            None => self.expanded_cols(dim),
        };
        let every = self.expanded_cols(dim);
        for f in &p.filters {
            if !self.rowless_filter(f, env) || self.names_any(f, &every) {
                return Ok(None);
            }
        }
        if !self.pure_exprs(&[pred]) {
            return Ok(None);
        }
        let mut inner = fc.child();
        self.remove_cols(&mut inner.filters, &replaced)?;
        if !p.filters.is_empty() {
            let s = Scope {
                fc: &inner,
                rc: &[],
                env,
                depth: 0,
                mdepth: 0,
            };
            inner = self.calc_ctx_with(&p.filters, Vec::new(), &s)?;
        }
        let values: Vec<String> = (env.iter())
            .filter(|(n, _)| super::super::super::once::names_variable(pred, n, 0))
            .map(|(n, b)| match b {
                Bind::S(v) | Bind::C(v) | Bind::D(v) => format!("{n}={v:?}"),
                _ => String::new(),
            })
            .collect();
        let (fps, rels) = self.context_fps(&inner)?;
        let tag = self.cache_tag(&[src, pred], &inner)?;
        let asked = Asked(
            format!("{tag}\u{0}{src:?}\u{0}{pred:?}\u{0}{values:?}"),
            fps,
            rels,
        );
        if let Some((_, k)) = self.with_rows.iter().find(|(a, _)| *a == asked) {
            return Ok(Some(Rc::clone(k)));
        }
        let Some(l) = self.group_lut(&inner, fact, key)? else {
            return Ok(None);
        };
        // the codes of the fact's own column its rows hold
        let n = self.rows(fact)?;
        let d = self.col(l.reads())?;
        let mut rows = self.pred(&inner, fact)?.unwrap_or_else(|| PredSet::all(n));
        // (a distinct count counts the blank: any row gives it a value)
        if let (Some(c), false) = (counted, matches!(agg, Agg::CountRows | Agg::Distinct)) {
            let v = self.col(c)?;
            let held: Vec<bool> = (0..v.values.len()).map(|k| !v.values.is_blank(k)).collect();
            rows.narrow(v, Arc::new(held));
        }
        let entry = self.compute_with(Agg::Distinct, l.reads(), &d, n, Some(rows), &[])?;
        let mut with = vec![false; dk.values.len()];
        let mut mark = |code: usize| {
            let key = match l.map_codes() {
                Some(m) => m.get(code).copied().unwrap_or(0) as usize,
                None => code,
            };
            if let Some(w) = with.get_mut(key) {
                *w = true;
            }
        };
        match entry.map(|e| e.acc) {
            Some(Acc::Distinct(s)) => {
                let s = by_code(&d, s);
                for (i, word) in s.bits.iter().enumerate() {
                    let mut left = *word;
                    while left != 0 {
                        mark(
                            i.saturating_mul(64)
                                .saturating_add(left.trailing_zeros() as usize),
                        );
                        left &= left.wrapping_sub(1);
                    }
                }
            }
            Some(Acc::Sparse(s)) => listed(&d, &s, 0).into_iter().for_each(|k| mark(k as usize)),
            _ => return Ok(None),
        }
        if !p.with {
            with.iter_mut().for_each(|w| *w = !*w);
        }
        // (a table's rows are iterated without its blank one)
        if of_key.is_none()
            && let Some(blank) = with.first_mut()
        {
            *blank = false;
        }
        hit();
        let keys = Rc::new((key, Arc::new(with)));
        if self.with_rows.len() >= KEPT {
            self.with_rows.remove(0);
        }
        self.with_rows.push((asked, Rc::clone(&keys)));
        Ok(Some(keys))
    }

    /// The rows of `t`, what `src` gives, that such a condition keeps.
    pub(in crate::preview::general) fn rows_with_rows(
        &mut self,
        t: &Tab,
        src: &Expr,
        pred: &Expr,
        s: &Scope,
    ) -> Result<Option<Tab>, Fail> {
        if !s.rc.is_empty() || t.len() < MIN_MEMBERS {
            return Ok(None);
        }
        let Some(keys) = self.keys_with_rows(src, pred, s.fc, s.env)? else {
            return Ok(None);
        };
        let (key, kept) = &*keys;
        let holds = |code: u32| kept.get(code as usize).copied().unwrap_or(false);
        self.tick(t.len())?;
        Ok(match t {
            Tab::Rows {
                table,
                rows,
                ext: None,
            } => {
                let d = self.col(*key)?;
                let n = d.codes.len();
                let codes = d.codes.plain();
                let of = |r: &u32| (*r as usize) < n && codes.get(*r as usize).is_some_and(|c| holds(*c));
                Some(Tab::rows_of(*table, rows.iter().copied().filter(of).collect()))
            }
            Tab::Tuples { .. } => match self.tuple_codes(t, *key)? {
                Some(codes) => {
                    let of = codes.iter().copied().filter(|c| holds(*c)).collect();
                    Some(Tab::of_codes(*key, self.col(*key)?, of))
                }
                None => None,
            },
            Tab::Rows { .. } => None,
        })
    }

    /// `COUNTROWS(FILTER(…))` with such a condition: the count of the members in each cell, under a filter
    /// on their key that every cell shares.
    pub(super) fn absent_node(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Node> {
        let ("COUNTROWS", [Some(f)]) = (up, args) else {
            return Err(Halt::Leave);
        };
        let Some([Some(src), Some(pred)]) = call_of(f, "FILTER") else {
            return Err(Halt::Leave);
        };
        if at.row.is_some() || at.names.in_expr(pred) {
            return Err(Halt::Leave);
        }
        let level = &at.level;
        let of = match src {
            Expr::Name { .. } => self.fact_named(src, &at.names.env),
            Expr::Call { args, .. } => match args.first() {
                Some(Some(c)) => match self.col_ref(c) {
                    Some(c) => Some(self.col_table(c)?),
                    None => None,
                },
                _ => None,
            },
            _ => None,
        };
        // (the filters of the cell are the member's own: they say no more of its rows)
        let own = self.expanded_cols(of.ok_or(Halt::Leave)?);
        if !level.axes.iter().all(|(c, _)| own.contains(c)) {
            return Err(Halt::Leave);
        }
        let keys = self.keys_with_rows(src, pred, &level.fc, &at.names.env)?;
        let keys = keys.ok_or(Halt::Leave)?;
        let mut fc = level.fc.child();
        fc.filters.push(Filter {
            table: self.col_table(keys.0)?,
            cols: Arc::new(vec![keys.0]),
            kind: FKind::Codes(Arc::clone(&keys.1)),
        });
        let inner = At {
            level: Rc::new(Level {
                fc,
                axes: level.axes.clone(),
                rows: level.rows.clone(),
                parts: level.parts,
            }),
            ..at.deeper()
        };
        let count = Expr::Call {
            name: "COUNTROWS".to_string(),
            name_span: f.span(),
            args: vec![Some(src.clone())],
            span: f.span(),
        };
        self.node(&count, &inner, cells)
    }
}

#[cfg(test)]
thread_local! {
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Conditions read from the rows of the fact so far on this thread.
#[cfg(test)]
pub(in crate::preview::general) fn absent_hits() -> usize {
    HITS.with(std::cell::Cell::get)
}

/// One more condition.
fn hit() {
    #[cfg(test)]
    HITS.with(|h| h.set(h.get() + 1));
}
