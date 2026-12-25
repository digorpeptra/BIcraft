//! `TOPN` over a grouping with subtotals (`docs/storage-engine.md`, "The first rows of a matrix"):
//! a matrix asks for the first 502 rows of `SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(…), …)`.
//! Role: group table row (fast-path)
//!
//! The rows of a level (the details, the subtotals of each row, the grand total) are those of the
//! same grouping without the columns rolled up. In them those columns are blank and the subtotal
//! columns are constants, so they order no two rows of one level: the first rows of the whole are
//! among the first rows of each level, in the order of the keys that are left. Each level is then a
//! `TOPN` over a plain grouping, which builds the rows it keeps alone, and the caller chooses
//! among what they kept.

use std::rc::Rc;

use bicraft_dax::Span;
use bicraft_dax::ast::Expr;
use bicraft_model::DataType;

use super::super::Fail;
use super::tables::pairs;
use super::{Bind, ColId, Engine, FCtx, Scope, TCol, Tab, V, arg};
use crate::preview::limit;

/// Most levels read one by one.
const MOST_LEVELS: usize = 32;

/// Fewest combinations the grouping columns can make, and for each row asked for: under them the whole
/// table takes less time than the filters and the order of each level.
const MANY_COMBOS: usize = limit(8_192, 4);
const EACH_ROW: f64 = limit(8, 0) as f64;

/// Past it `n` is every row.
const MOST_ROWS: f64 = 1e15;

const GROUPING: &str = "SUMMARIZECOLUMNS";

/// A grouping with subtotals, its arguments read.
struct Matrix<'e> {
    /// The grouping columns, in the order of the rows' columns.
    groups: Vec<(&'e Expr, ColId)>,
    /// Each `ROLLUPADDISSUBTOTAL`: its groups (positions in `groups`) and their subtotal columns.
    rollups: Vec<Vec<(Vec<usize>, &'e str)>>,
    /// The filter tables, then the names and the values.
    rest: &'e [Option<Expr>],
    items: Vec<(String, &'e Expr)>,
}

fn call(name: &str, args: Vec<Option<Expr>>) -> Expr {
    Expr::Call {
        name: name.to_string(),
        name_span: Span::default(),
        args,
        span: Span::default(),
    }
}

impl Matrix<'_> {
    /// The columns rolled up in each level, in the order `SUMMARIZECOLUMNS` lists the levels.
    fn levels(&self) -> Option<Vec<Vec<usize>>> {
        let mut levels: Vec<Vec<usize>> = vec![Vec::new()];
        for r in &self.rollups {
            let mut next = Vec::new();
            for rolled in &levels {
                for keep in (0..=r.len()).rev() {
                    let mut l = rolled.clone();
                    l.extend(r.iter().skip(keep).flat_map(|(at, _)| at.iter().copied()));
                    next.push(l);
                }
            }
            if next.len() > MOST_LEVELS {
                return None;
            }
            levels = next;
        }
        Some(levels)
    }
}

impl Engine<'_, '_> {
    /// Rows of the grouping `source` among which are the `n` first in the order of `keys_of`, with those
    /// that tie with the last, ties in the order of the whole grouping. `None`: `source` has no
    /// subtotals, another shape, or is already kept.
    pub(super) fn first_of_levels(
        &mut self,
        n: f64,
        source: &Expr,
        keys_of: &[(&Expr, bool)],
        s: &Scope,
    ) -> Result<Option<Tab>, Fail> {
        if self.store.is_none() || keys_of.is_empty() {
            return Ok(None);
        }
        let Expr::Name { name, .. } = source else {
            return self.levels_of(n, source, keys_of, s);
        };
        // a variable of the query not evaluated yet: where it is defined, the query's top level
        let lower = name.to_lowercase();
        let l = match s.env.iter().rev().find(|(x, _)| *x == lower) {
            Some((_, Bind::L(l))) if l.cell.get().is_none() && l.fact.is_none() => Rc::clone(l),
            _ => return Ok(None),
        };
        let fc = FCtx::default();
        let scope = Scope {
            fc: &fc,
            rc: &[],
            env: &l.env,
            depth: 0,
            mdepth: 0,
        };
        let saved = self.take_dynamic();
        let r = self.levels_of(n, &l.expr, keys_of, &scope);
        self.restore_dynamic(saved);
        r
    }

    fn levels_of(
        &mut self,
        n: f64,
        source: &Expr,
        keys_of: &[(&Expr, bool)],
        s: &Scope,
    ) -> Result<Option<Tab>, Fail> {
        let args = match source {
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case(GROUPING) => args,
            _ => return Ok(None),
        };
        let Some(m) = self.matrix(args, s) else {
            return Ok(None);
        };
        let mut combos = 1usize;
        for (_, c) in &m.groups {
            combos = combos.saturating_mul(self.col(*c)?.values.len());
        }
        if combos < MANY_COMBOS || (combos as f64) < n * EACH_ROW {
            return Ok(None);
        }
        if let Some(k) = self.table_cache_key(GROUPING, args, s)?
            && self.cached_table(&k)?.is_some()
        {
            return Ok(None);
        }
        let flags: Vec<&str> = m.rollups.iter().flatten().map(|(_, name)| *name).collect();
        let mut cols: Vec<TCol> = m.groups.iter().map(|(_, c)| TCol::of(*c)).collect();
        cols.extend(
            flags
                .iter()
                .map(|f| TCol::named((*f).to_string(), Some(DataType::Boolean))),
        );
        for (name, e) in &m.items {
            cols.push(TCol::named(name.clone(), self.static_type(e, 0)));
        }
        if self.check_names(&cols, GROUPING).is_err() {
            return Ok(None);
        }
        let Some(keys) = self.column_keys(&cols, m.groups.len(), keys_of) else {
            return Ok(None);
        };
        let Some(levels) = m.levels() else {
            return Ok(None);
        };
        let first_item = m.groups.len().saturating_add(flags.len());
        let mut rows: Vec<Vec<V>> = Vec::new();
        let mut held_rows = Vec::new();
        let width = cols.len();
        for rolled in levels {
            let shown = |at: &usize| !rolled.contains(at);
            let columns = m.groups.iter().enumerate().filter(|(gi, _)| shown(gi));
            let mut level: Vec<Option<Expr>> = columns.map(|(_, (e, _))| Some((*e).clone())).collect();
            let held = level.len();
            level.extend(m.rest.iter().cloned());
            let level = call(GROUPING, level);
            // the keys that are not the same in every row of the level
            let left = keys_of.iter().zip(&keys);
            let left = left.filter(|(_, at)| **at >= first_item || **at < m.groups.len() && shown(at));
            let mut top: Vec<Option<Expr>> = Vec::new();
            for ((e, desc), _) in left {
                let way = if *desc { "DESC" } else { "ASC" };
                top.push(Some((*e).clone()));
                top.push(Some(Expr::Name {
                    name: way.to_string(),
                    quoted: false,
                    span: Span::default(),
                }));
            }
            let t = if held == 0 || top.is_empty() {
                self.table(&level, s)?
            } else {
                let n = Expr::Number {
                    text: n.min(MOST_ROWS).to_string(),
                    span: Span::default(),
                };
                let mut all = vec![Some(n), Some(level)];
                all.append(&mut top);
                self.top_n_table(&all, s)?
            };
            let Tab::Tuples { rows: found, .. } = &t else {
                return super::internal();
            };
            let kept = found.len();
            held_rows.push(self.charge_bytes(
                &move || format!("the first {kept} rows of a level of subtotals"),
                kept.saturating_mul(super::mem::row_bytes(width)),
            )?);
            for r in found.iter() {
                let mut values = r.iter().cloned();
                let mut row = Vec::with_capacity(cols.len());
                for gi in 0..m.groups.len() {
                    row.push(if shown(&gi) {
                        values.next().unwrap_or(V::Blank)
                    } else {
                        V::Blank
                    });
                }
                for (at, _) in m.rollups.iter().flatten() {
                    row.push(V::Bool(at.first().is_some_and(|gi| rolled.contains(gi))));
                }
                row.extend(values);
                rows.push(row);
            }
        }
        #[cfg(test)]
        LEVEL_TOPS.with(|c| c.set(c.get().saturating_add(1)));
        Ok(Some(Tab::tuples(cols, rows)))
    }

    /// The arguments of a grouping with subtotals whose levels differ by their columns alone.
    fn matrix<'e>(&mut self, args: &'e [Option<Expr>], s: &Scope) -> Option<Matrix<'e>> {
        let mut m = Matrix {
            groups: Vec::new(),
            rollups: Vec::new(),
            rest: &[],
            items: Vec::new(),
        };
        let mut i = 0usize;
        while let Some(a) = arg(args, i) {
            match a {
                Expr::Column { .. } => self.group_of(a, &mut m.groups).map(drop)?,
                Expr::Call { name, args: ra, .. } if name.eq_ignore_ascii_case("ROLLUPADDISSUBTOTAL") => {
                    let mut pairs = Vec::new();
                    for pair in ra.chunks(2) {
                        // (a level with a filter of its own is no plain grouping)
                        let [Some(g), Some(Expr::Str { value, .. })] = pair else {
                            return None;
                        };
                        let of: Vec<&Expr> = match g {
                            Expr::Call { name, args: ga, .. } if name.eq_ignore_ascii_case("ROLLUPGROUP") => {
                                ga.iter().flatten().collect()
                            }
                            other => vec![other],
                        };
                        let at = of.into_iter().map(|c| self.group_of(c, &mut m.groups));
                        let at = at.collect::<Option<Vec<usize>>>()?;
                        if at.is_empty() {
                            return None;
                        }
                        pairs.push((at, value.as_str()));
                    }
                    if pairs.is_empty() {
                        return None;
                    }
                    m.rollups.push(pairs);
                }
                _ => break,
            }
            i = i.saturating_add(1);
        }
        m.rest = args.get(i..)?;
        // then filter tables, the same in every level
        while let Some(a) = arg(args, i) {
            match a {
                Expr::Str { .. } => break,
                Expr::Column { .. } => return None,
                Expr::Call { name, .. }
                    if ["ROLLUPADDISSUBTOTAL", "ROLLUPGROUP", "ROLLUP", "NONVISUAL"]
                        .iter()
                        .any(|f| name.eq_ignore_ascii_case(f)) =>
                {
                    return None;
                }
                other if self.is_table_expr(other, s.env) => {}
                _ => return None,
            }
            i = i.saturating_add(1);
        }
        m.items = pairs(args, i, GROUPING).ok()?;
        let read = !m.rollups.is_empty() && !m.items.is_empty() && self.pure_args(m.rest);
        read.then_some(m)
    }

    /// The place of the grouping column `e`, added to `groups`.
    fn group_of<'e>(&mut self, e: &'e Expr, groups: &mut Vec<(&'e Expr, ColId)>) -> Option<usize> {
        let Expr::Column { table, name, .. } = e else {
            return None;
        };
        if self.measure_def(table.as_deref(), name).is_some() {
            return None;
        }
        let c = self.col_arg(e, &[], GROUPING).ok()?;
        if groups.iter().any(|(_, g)| *g == c) {
            return None;
        }
        groups.push((e, c));
        groups.len().checked_sub(1)
    }

    /// The column of the rows each key reads: a grouping column by its table and name, another by its
    /// name alone; `None` when some key is anything else.
    fn column_keys(&mut self, cols: &[TCol], groups: usize, keys_of: &[(&Expr, bool)]) -> Option<Vec<usize>> {
        let mut at = Vec::with_capacity(keys_of.len());
        for (e, _) in keys_of {
            let Expr::Column {
                table,
                name,
                variation: None,
                ..
            } = e
            else {
                return None;
            };
            at.push(match table {
                Some(t) => {
                    if self.measure_def(Some(t), name).is_some() {
                        return None;
                    }
                    let c = self.col_id(t, name)?;
                    cols.iter().position(|x| x.lin == Some(c))?
                }
                None => {
                    let mut named = cols.iter();
                    let at = named.position(|c| self.tcol_name(c).eq_ignore_ascii_case(name))?;
                    (at >= groups).then_some(at)?
                }
            });
        }
        Some(at)
    }
}

#[cfg(test)]
thread_local! {
    /// How many `TOPN`s were read level by level on this thread.
    pub(super) static LEVEL_TOPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
