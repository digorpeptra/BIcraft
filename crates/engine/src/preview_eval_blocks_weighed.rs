//! An iterator over the rows of a table from how often the values it reads come together (`docs/dev/engine.md`, "Lists of
//! values"): its expression is computed once for each combination of them, which counts for its rows, in cells that can be
//! added to one another.
//!
//! Role: aggregate row value (fast-path)

use bicraft_dax::ast::Expr;
use bicraft_model::{DataType, NameCase as _};
use bicraft_scan as scan;

use super::super::super::currency;
use super::super::super::tables::alternate;
use super::super::iterx::{KPart, decode};
use super::super::{Agg, Engine, FCtx, Fail, PredSet, Scope, TabId, V, internal};
use super::{Cell, P, Way};

/// The cells of a grouping, each with the values of its rows.
pub(in crate::preview::general) struct Weighed {
    cells: Vec<Cell>,
    way: Way,
}

/// Cells added together.
#[derive(Clone)]
pub(in crate::preview::general) struct Together(Cell);

impl Together {
    pub(in crate::preview::general) const NEW: Together = Together(Cell::NEW);
}

impl Weighed {
    /// Adds the values of the cell `i` to `to`.
    pub(in crate::preview::general) fn add(
        &self,
        to: &mut Together,
        i: usize,
        agg: Agg,
        eng: &Engine<'_, '_>,
    ) {
        if let Some(cell) = self.cells.get(i) {
            to.0.merge(agg, cell, eng.lang);
        }
    }

    /// The aggregation of `of`; `None`: an amount past 128 bits.
    pub(in crate::preview::general) fn value(&self, of: &Together, agg: Agg) -> Option<V> {
        of.0.value(agg, self.way)
    }
}

impl Cell {
    /// Adds the value `p` of `times` rows.
    fn add_times(&mut self, p: P, times: u64) {
        let count = self.count;
        let (size, units, wholes) = (self.size, self.units, self.wholes);
        let n = i128::from(times);
        let x = match p {
            P::Cur(n) => currency::to_f64(n),
            P::Whole(n) => n as f64,
            p => p.number().unwrap_or(0.0),
        };
        // (what one row says of the kinds of the values, then its sums as many times)
        let sum = std::mem::replace(&mut self.sum, scan::RealSum::NEW);
        self.add(p);
        self.sum = sum;
        self.sum.add_times(x, times);
        self.count = count.saturating_add(times);
        self.size = size + (self.size - size) * times as f64;
        self.units = units.saturating_add(self.units.saturating_sub(units).saturating_mul(n));
        self.wholes = wholes.saturating_add(self.wholes.saturating_sub(wholes).saturating_mul(n));
    }
}

impl Engine<'_, '_> {
    /// The iterator `agg` of `body` over `src`, the rows of `t` that `p` shows (or those of them that a `FILTER` keeps), for
    /// each of the `count` combinations of the codes of `parts`. `None`: more than `most` combinations of these with the values
    /// that the expression reads, something else read than the row, an error, or texts.
    pub(in crate::preview::general) fn weighed_cells(
        &mut self,
        agg: Agg,
        (src, body, t): (&Expr, &Expr, TabId),
        (s, fc): (&Scope, &FCtx),
        (parts, count): (&[KPart], usize),
        (p, most): (Option<&PredSet>, usize),
    ) -> Result<Option<Weighed>, Fail> {
        let kept = match src {
            Expr::Call { args, .. } => args.get(1).and_then(Option::as_ref),
            _ => None,
        };
        let mut all = parts.to_vec();
        for e in kept.into_iter().chain([body]) {
            let mut deps = Vec::new();
            if !self.row_deps(fc, e, t, s.env, &mut deps, 0)? || self.are_read_by_row(&deps) {
                return Ok(None);
            }
            for (c, _, l) in self.body_parts(fc, t, e, s.env, &deps)? {
                let l = match l {
                    Some(l) => l,
                    None => match self.group_lut(fc, t, c)? {
                        Some(l) => l,
                        None => return Ok(None),
                    },
                };
                all.push((c, l));
            }
        }
        // (one that reads nothing is the product of a count)
        if all.len() == parts.len() {
            return Ok(None);
        }
        let Some(fused) = self.fuse(fc, t, &all)? else {
            return Ok(None);
        };
        let Some(groups) = fused.groups().filter(|g| *g <= most) else {
            return Ok(None);
        };
        let mut datas = Vec::with_capacity(fused.keys.len());
        for (_, l) in &fused.keys {
            datas.push(self.col(l.col)?);
        }
        let n = self.rows(t)?;
        let every;
        let p = match p {
            Some(p) => p,
            None => {
                every = PredSet::all(n);
                &every
            }
        };
        let tally = {
            let keys = fused
                .keys
                .iter()
                .zip(&datas)
                .map(|((_, l), d)| l.part(d))
                .collect();
            let Some(key) = scan::Key::new(keys) else {
                return Ok(None);
            };
            self.tick_scan(n)?;
            self.trace_scanned(n);
            let sel = p.selection();
            let (_states, routed) =
                self.grouped_scan_charge("a tally of cells and combinations", sel.rows, groups, 12)?;
            scan::scan_groups_within(&sel, &key, None, 12, routed, scan::Tally::new)
        };
        let Some(tally) = tally else {
            return internal();
        };
        // the cell of each combination that rows hold, its first row, and how many
        let cards: Vec<usize> = fused.keys.iter().map(|(_, l)| l.card).collect();
        let mut codes = vec![0u32; cards.len()];
        let mut held = (Vec::new(), Vec::new());
        for (g, (rows, first)) in tally.counts.iter().zip(&tally.first).enumerate() {
            if *rows == 0 {
                continue;
            }
            decode(&cards, g, &mut codes);
            let cell = parts.iter().enumerate().fold(0usize, |cell, (i, (_, l))| {
                let code = fused.code(i, &codes) as usize;
                cell.saturating_mul(l.card.max(1)).saturating_add(code)
            });
            held.0.push((cell, *rows));
            held.1.push(*first);
        }
        let (mut of, mut firsts) = held;
        self.tick(of.len())?;
        // (an error is told, or not, by the general path)
        let inner = Scope { fc, rc: &[], ..*s };
        if let Some(kept) = kept {
            let Ok(holds) = self.values_there(t, firsts.clone(), kept, &inner) else {
                return Ok(None);
            };
            let Ok(holds) = holds
                .iter()
                .map(super::super::super::truth)
                .collect::<Result<Vec<bool>, Fail>>()
            else {
                return Ok(None);
            };
            let mut keep = holds.iter();
            of.retain(|_| keep.next() == Some(&true));
            let mut keep = holds.iter();
            firsts.retain(|_| keep.next() == Some(&true));
        }
        let Ok(vals) = self.values_there(t, firsts, body, &inner) else {
            return Ok(None);
        };
        let what = || format!("the values of an expression in {count} cells");
        let _cells = self.charge_bytes(&what, count.saturating_mul(size_of::<Cell>()))?;
        let mut cells = vec![Cell::NEW; count];
        for ((cell, rows), v) in of.into_iter().zip(&vals) {
            let p = match v {
                V::Blank => continue,
                V::Bool(_) => return Ok(None),
                V::Text(_) if agg == Agg::Count => P::Num(0.0),
                v => match P::held(v) {
                    Some(p) => p,
                    None => return Ok(None),
                },
            };
            let Some(to) = cells.get_mut(cell) else {
                return internal();
            };
            match agg {
                Agg::Min | Agg::Max => to.keep(p, agg == Agg::Min, self.lang),
                _ => to.add_times(p, rows),
            }
        }
        let (_, way, currency) = self.added_way(agg, (src, body), s);
        let way = if currency { Way::Units } else { way };
        Ok(Some(Weighed { cells, way }))
    }

    /// The type of the values of `body` over `src`, how they are likely to add up, and whether they are amounts, their whole
    /// numbers too.
    pub(super) fn added_way(
        &mut self,
        agg: Agg,
        (src, body): (&Expr, &Expr),
        s: &Scope,
    ) -> (Option<DataType>, Way, bool) {
        let told = self.iterated_type(src, body);
        let mut ty = told;
        // (a quotient with an alternate result has its type by both)
        if matches!(ty, Some(DataType::Decimal) | None) || alternate(body).is_some() {
            ty = match self.iterated_amount(src, body, s.env) {
                true => Some(DataType::Decimal),
                false => ty.and(Some(DataType::Double)),
            };
        }
        (told, Way::likely(agg, ty), ty == Some(DataType::Decimal))
    }

    /// The table whose rows `src` iterates (`T`, or `FILTER(T, p)`), and the condition.
    pub(in crate::preview::general) fn rows_and_condition<'e>(
        &mut self,
        src: &'e Expr,
        s: &Scope,
    ) -> Option<(TabId, Option<&'e Expr>)> {
        let (name, kept) = match src {
            Expr::Name { name, .. } => (name, None),
            Expr::Call { name: f, args, .. } if f.eq_ignore_ascii_case("FILTER") => match args.as_slice() {
                [Some(Expr::Name { name, .. }), Some(p)] => (name, Some(p)),
                _ => return None,
            },
            _ => return None,
        };
        if s.env.iter().any(|(n, _)| n.same_name(name)) {
            return None;
        }
        Some((self.table_id(name)?, kept))
    }
}
