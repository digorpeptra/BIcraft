//! Columns of a table just imported, read as the import kept them, in the plan by blocks (`docs/batch-evaluation.md`,
//! "Numbers by their values"): the numbers of a column are added up or compared by row, and nobody waits for the code
//! of each. What tells rows apart by a column, counts its different values or leads by it to another table asks for the codes.
//!
//! Role: aggregate column row (import-mode)

use bicraft_env::seams::Seam;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

use bicraft_dax::{Token, TokenKind};
use bicraft_vertipaq::{AsRead, CellValue, GrowingColumn, NumberKind};

use super::super::super::super::store::WaitingColumn;
use super::super::super::trace::Kind;
use super::*;
use scan::{Added, OnePass, Part, Total};

/// Fewest rows of a column read so: the codes of fewer are there sooner than they are missed.
pub(super) const LEAST_READ: Seam = crate::preview::seam("batch::asread::LEAST_READ", 1 << 17, 1);

/// Rows for each cell, fewest: a pass over the codes deals with more cells in less memory.
const ROWS_A_CELL: Seam = crate::preview::seam("batch::asread::ROWS_A_CELL", 16, 1);
const MOST_CELLS: Seam = Seam::new("batch::asread::MOST_CELLS", 1 << 20).of(16);

/// Marks which texts of a buffer hold something, given where each ends; `false`: it cannot tell.
pub(in crate::preview::general) type Holds<'f> = dyn Fn(&[u8], &[u32], &mut [bool]) -> bool + Sync + 'f;

/// Numbers compared at once.
const AT_ONCE: usize = 1 << 10;

#[cfg(test)]
thread_local! {
    /// Columns read so since they were counted.
    pub(in super::super) static READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The times one question reads a column so: as many passes take about what its codes do.
const MOST_TIMES: Seam = Seam::new("batch::asread::MOST_TIMES", 8);

/// The aggregations that need no code.
pub(super) fn by_values(agg: Agg) -> bool {
    matches!(agg, Agg::Sum | Agg::Avg | Agg::Min | Agg::Max | Agg::Count)
}

impl Engine<'_, '_> {
    /// The column `c` while its rows wait to be numbered, with these; `None`: it is ready.
    pub(super) fn as_imported(&mut self, c: ColId) -> Option<(Arc<WaitingColumn>, Arc<GrowingColumn>)> {
        let info = self.cols.get(c)?;
        // (a role may hide a column, or some of its rows: who reads the codes knows)
        if info.data.is_some() || info.row_number || self.ctx.st.security.is_some() {
            return None;
        }
        let (t, name) = (info.table, info.name.to_lowercase());
        let waiting = Arc::clone(self.waiting(t)?.waiting.get(&name)?);
        // (a question that began to read them so goes on, however many it is the last of)
        let rows = match self.served.iter().find(|(of, _)| *of == c) {
            Some((_, times)) if *times >= MOST_TIMES.get() => return None,
            Some(_) => waiting.as_kept()?,
            None => waiting.as_read()?,
        };
        (rows.len() >= LEAST_READ.get() && Some(rows.len()) == self.rows(t).ok()).then_some((waiting, rows))
    }

    /// Notes that the question reads `c`, whose rows are `waiting`, so.
    fn serve(&mut self, c: ColId, waiting: &WaitingColumn) {
        match self.served.iter_mut().find(|(of, _)| *of == c) {
            Some((_, times)) => *times = times.saturating_add(1),
            None => {
                self.served.push((c, 1));
                waiting.serve();
            }
        }
        #[cfg(test)]
        READ.with(|r| r.set(r.get().saturating_add(1)));
    }

    /// The columns that `texts`, a question and its measures, only add up, compare with numbers or look for a text in, by the names they write: each time
    /// they name one, what reads it needs no code. A word missed costs a column made ready before it is asked for.
    pub(in crate::preview) fn only_added(&mut self, texts: &[String]) -> HashSet<ColId> {
        let mut met: HashMap<ColId, bool> = HashMap::new();
        for text in texts {
            let tokens = bicraft_dax::tokenize(text);
            let named = self.columns_named(&tokens);
            let of = |i: usize| Around {
                tokens: &tokens,
                at: i,
            };
            for (i, c) in &named {
                // (compared where the values of the column are filtered, it is compared by row)
                let filtered = || named.iter().any(|(k, of_k)| of_k == c && of(*k).is_filtered());
                let by_value = of(*i).is_added()
                    || of(*i).is_filtered()
                    || (of(*i).is_compared() || of(*i).is_searched()) && filtered();
                *met.entry(*c).or_insert(true) &= by_value;
            }
        }
        let added: Vec<ColId> = met.into_iter().filter(|(_, a)| *a).map(|(c, _)| c).collect();
        let related: HashSet<ColId> = self.rels.iter().flat_map(|r| [r.from, r.to]).collect();
        let mut out = HashSet::new();
        for c in added {
            if !related.contains(&c) && (self.adds_as_read(c) || self.is_text_as_read(c)) {
                out.insert(c);
            }
        }
        out
    }

    /// Whether `c` may be read as the import kept it.
    pub(in crate::preview::general) fn is_waiting(&mut self, c: ColId) -> bool {
        // (what leads by it to another table needs its codes)
        let related = |r: &super::super::super::Rel| r.from == c || r.to == c;
        super::super::on() && !self.rels.iter().any(related) && self.as_imported(c).is_some()
    }

    /// Whether the rows of `c` can be added up as they are.
    pub(super) fn adds_as_read(&mut self, c: ColId) -> bool {
        let Some((_, rows)) = self.as_imported(c) else {
            return false;
        };
        rows.kind_as_read()
            .is_some_and(|kind| self.is_of_its_type(c, kind))
    }

    fn is_text_as_read(&mut self, c: ColId) -> bool {
        self.as_imported(c)
            .is_some_and(|(_, rows)| rows.texts_as_read().is_some())
    }

    /// Whether the sums of any rows of `c`, read as they are, are no error; `None`: it is not read so.
    pub(super) fn adds_exactly_as_read(&mut self, c: ColId) -> Option<bool> {
        let (_, rows) = self.as_imported(c)?;
        let kind = rows.kind_as_read().filter(|kind| self.is_of_its_type(c, *kind))?;
        Some(match kind {
            NumberKind::Decimal => {
                let read = rows.as_read(&crate::pbix_struct::on_pool)?;
                let (least, most) = read.ends();
                let farthest = u128::from(least.unsigned_abs().max(most.unsigned_abs()));
                farthest.saturating_mul(read.len() as u128) <= u128::from(i64::MAX.unsigned_abs())
            }
            _ => true,
        })
    }

    /// Whether the numbers of `c` are of the kind its type says.
    fn is_of_its_type(&self, c: ColId, kind: NumberKind) -> bool {
        use bicraft_model::DataType;
        matches!(
            (self.col_type(c), kind),
            (Some(DataType::Int64), NumberKind::Int)
                | (Some(DataType::Decimal), NumberKind::Decimal)
                | (Some(DataType::Double), NumberKind::Real)
                | (Some(DataType::DateTime), NumberKind::DateTime)
        )
    }

    /// The columns of the model that `tokens` name with their table, each by the place of its own name.
    fn columns_named(&self, tokens: &[Token]) -> Vec<(usize, ColId)> {
        let name = |k: &TokenKind| match k {
            TokenKind::Ident(n) | TokenKind::QuotedTable(n) => Some(n.clone()),
            _ => None,
        };
        let each = tokens.windows(2).zip(1usize..).filter_map(|(two, i)| {
            let [t, c] = two else { return None };
            let TokenKind::Bracket(c) = &c.kind else {
                return None;
            };
            Some((i, self.col_id(&name(&t.kind)?, c)?))
        });
        each.collect()
    }
}

/// A column's name among the words of a text.
#[derive(Clone, Copy)]
struct Around<'t> {
    tokens: &'t [Token],
    at: usize,
}

impl Around<'_> {
    fn before(&self, k: usize) -> Option<&TokenKind> {
        Some(&self.tokens.get(self.at.checked_sub(k)?)?.kind)
    }

    fn after(&self, k: usize) -> Option<&TokenKind> {
        Some(&self.tokens.get(self.at.checked_add(k)?)?.kind)
    }

    /// Whether it is all that one of the functions `of` is given.
    fn is_given_to(&self, of: &[&str]) -> bool {
        let given = matches!(
            (self.before(2), self.after(1)),
            (Some(TokenKind::LParen), Some(TokenKind::RParen))
        );
        given && self.calls(3, of)
    }

    /// Whether one of the functions `of` is named `k` words before.
    fn calls(&self, k: usize, of: &[&str]) -> bool {
        matches!(self.before(k), Some(TokenKind::Ident(f)) if of.iter().any(|n| f.eq_ignore_ascii_case(n)))
    }

    /// Whether a text written out is looked for in it.
    fn is_searched(&self) -> bool {
        let text = |k: Option<&TokenKind>| matches!(k, Some(TokenKind::Str(_)));
        let comma = |k: Option<&TokenKind>| matches!(k, Some(TokenKind::Comma));
        comma(self.before(2)) && text(self.before(3)) && self.calls(5, &["SEARCH"])
            || self.calls(3, &["CONTAINSSTRING"]) && comma(self.after(1)) && text(self.after(2))
    }

    fn is_added(&self) -> bool {
        self.is_given_to(&["SUM", "AVERAGE", "MIN", "MAX", "COUNT"])
    }

    /// Whether its values are what a `FILTER` goes through.
    fn is_filtered(&self) -> bool {
        self.is_given_to(&["VALUES"])
            && (self.calls(5, &["FILTER"]) || self.calls(5, &["KEEPFILTERS"]) && self.calls(7, &["FILTER"]))
    }

    /// Whether it is compared with a number.
    fn is_compared(&self) -> bool {
        let order = |k: Option<&TokenKind>| matches!(k, Some(TokenKind::Op("<" | "<=" | ">" | ">=" | "=")));
        let number = |k: Option<&TokenKind>| matches!(k, Some(TokenKind::Number(_)));
        let sign = |k: Option<&TokenKind>| matches!(k, Some(TokenKind::Op("-")));
        order(self.after(1)) && (number(self.after(2)) || sign(self.after(2)) && number(self.after(3)))
            || order(self.before(2)) && number(self.before(3))
    }
}

impl Engine<'_, '_> {
    /// The filter on `c` that keeps its values from the first of `between` to the last, and the blank if `blank`, compared by
    /// row; `with_row`: the blank row that unmatched rows of other tables lead to is among the values. `None`: its codes are there,
    /// or tell.
    pub(in crate::preview::general) fn between_as_read(
        &mut self,
        c: ColId,
        between: (f64, f64),
        (blank, with_row): (bool, bool),
    ) -> Result<Option<Filter>, Fail> {
        // (what removes a filter on a date key looks for one on its values)
        if self.is_date_key(c) {
            return Ok(None);
        }
        let Some((waiting, rows)) = self.as_imported(c) else {
            return Ok(None);
        };
        let Some(read) = rows
            .as_read(&crate::pbix_struct::on_pool)
            .filter(|r| self.is_of_its_type(c, r.kind()))
        else {
            return Ok(None);
        };
        let n = read.len();
        let (low, high) = between;
        let (blanks, strange) = (AtomicBool::new(false), AtomicBool::new(false));
        let mut kept = match read.kind() {
            NumberKind::Real => {
                // (what stands for a blank is no number, and compares with none; another that is no number is a value,
                // which its comparisons tell)
                pool::filled(n, |from, out: &mut [bool]| {
                    let mut some = [0f64; AT_ONCE];
                    for (from, out) in (from..).step_by(AT_ONCE).zip(out.chunks_mut(AT_ONCE)) {
                        let some = some.get_mut(..out.len()).unwrap_or_default();
                        read.reals(from, f64::from_bits(Added::NO_REAL), some);
                        for (o, x) in out.iter_mut().zip(some.iter()) {
                            *o = *x >= low && *x <= high;
                        }
                        if some.iter().any(|x| x.is_nan()) {
                            for (o, x) in out.iter_mut().zip(some.iter()) {
                                if x.to_bits() == Added::NO_REAL {
                                    blanks.store(true, Ordering::Relaxed);
                                    *o = blank;
                                } else if x.is_nan() {
                                    strange.store(true, Ordering::Relaxed);
                                }
                            }
                        }
                    }
                })
            }
            NumberKind::Int => {
                let (least, most) = read.ends();
                if !whole::is_small(least) || !whole::is_small(most) {
                    return Ok(None);
                }
                pool::filled(n, |from, out: &mut [bool]| {
                    let mut some = [0i64; AT_ONCE];
                    for (from, out) in (from..).step_by(AT_ONCE).zip(out.chunks_mut(AT_ONCE)) {
                        let some = some.get_mut(..out.len()).unwrap_or_default();
                        read.wholes(from, Added::NO_WHOLE, some);
                        for (o, x) in out.iter_mut().zip(some.iter()) {
                            *o = *x as f64 >= low && *x as f64 <= high;
                        }
                        if some.contains(&Added::NO_WHOLE) {
                            blanks.store(true, Ordering::Relaxed);
                            for (o, x) in out.iter_mut().zip(some.iter()) {
                                if *x == Added::NO_WHOLE {
                                    *o = blank;
                                }
                            }
                        }
                    }
                })
            }
            _ => return Ok(None),
        };
        self.tick_scan(n)?;
        if strange.into_inner() {
            return Ok(None);
        }
        let t = self.col_table(c)?;
        let held = blanks.into_inner() || with_row && self.has_blank_row(t)?;
        kept.push(blank && held);
        self.kept_as_read(c, kept, &waiting).map(Some)
    }

    /// The filter on `c` that keeps the texts `holds` marks among some, one after the other in a buffer, each ending where
    /// told, where it says so of the text alone, and the blank as [`Engine::between_as_read`] does. `None`: its codes are there, or tell.
    pub(in crate::preview::general) fn holding_as_read(
        &mut self,
        c: ColId,
        (holds, alone): (&Holds<'_>, &(dyn Fn(&str) -> bool + Sync)),
        (blank, with_row): (bool, bool),
    ) -> Result<Option<Filter>, Fail> {
        let Some((waiting, rows)) = self.as_imported(c) else {
            return Ok(None);
        };
        let Some(read) = rows.texts_as_read() else {
            return Ok(None);
        };
        let n = rows.len();
        self.tick_scan(n)?;
        let (blanks, other) = (AtomicBool::new(false), AtomicBool::new(false));
        let mut kept = Vec::with_capacity(n.saturating_add(1));
        kept.resize(n, false);
        let mut rest = kept.as_mut_slice();
        let mut parts = Vec::with_capacity(read.len());
        for piece in &read {
            let (now, after) = rest.split_at_mut(piece.len().min(rest.len()));
            parts.push(now);
            rest = after;
        }
        let done = pool::each(parts, |i, out: &mut [bool]| {
            let Some(piece) = read.get(i) else { return };
            // (whichever spelling of a text its column keeps, the text looked for is in it or not)
            let mut held = vec![false; piece.kept().saturating_add(1)];
            let Some((first, texts)) = held.split_first_mut() else {
                return;
            };
            match piece.bytes() {
                None => texts.fill(true),
                Some((all, ends)) if all.is_ascii() && holds(all, ends, texts) => {}
                Some(_) => return other.store(true, Ordering::Relaxed),
            }
            // (what is found may be among the bytes between two texts)
            for (i, t) in texts.iter_mut().enumerate().filter(|(_, t)| **t) {
                *t = piece.text(i).is_some_and(alone);
            }
            *first = blank;
            let mut out = out.iter_mut();
            piece.each_codes(|codes| {
                if codes.contains(&0) {
                    blanks.store(true, Ordering::Relaxed);
                }
                for (code, o) in codes.iter().zip(&mut out) {
                    *o = held.get(*code as usize).copied().unwrap_or(false);
                }
            });
        });
        if !done || other.into_inner() {
            return Ok(None);
        }
        let held = blanks.into_inner() || with_row && self.has_blank_row(self.col_table(c)?)?;
        kept.push(blank && held);
        self.kept_as_read(c, kept, &waiting).map(Some)
    }

    /// The filter on `c` that keeps the rows `kept`.
    fn kept_as_read(&mut self, c: ColId, kept: Vec<bool>, waiting: &WaitingColumn) -> Result<Filter, Fail> {
        bicraft_env::timings::mark("imported column: compared as it was read");
        let (n, kept) = (kept.len(), Arc::new(kept));
        self.hold_mask(&kept, &move || format!("a row mask of {n} rows"))?;
        self.serve(c, waiting);
        Ok(Filter {
            table: self.col_table(c)?,
            cols: Arc::new(vec![c]),
            kind: FKind::Rows(kept),
        })
    }
}

impl Run<'_, '_, '_> {
    /// The rows of the table of `c`, while `c` waits, for each of `count` groups of `cols` under `base`, when neither reaches the
    /// table: they are known without a column. `None`: counted by codes.
    fn rows_as_read(&mut self, c: ColId, base: &FCtx, cols: &[ColId], count: usize) -> Out<Option<Column>> {
        if self.eng.as_imported(c).is_none() {
            return Ok(None);
        }
        let t = self.eng.col_table(c)?;
        let reach = self.eng.reach(base, t)?;
        let reaches = |t: TabId| reach.get(t).copied().unwrap_or(true);
        if base.filters.iter().any(|f| reaches(f.table)) {
            return Ok(None);
        }
        for g in cols {
            if reaches(self.eng.col_table(*g)?) {
                return Ok(None);
            }
        }
        let rows = match self.eng.rows(t)? {
            0 => V::Blank,
            n => V::Num(n as f64),
        };
        Ok(Some(built(count, |_| Ok(rows.clone()))))
    }

    /// `agg(c)` for each combination of codes, the numbers of `c` read as the import kept them; `None`: its codes are there or
    /// are needed.
    pub(super) fn of_combos_as_read(
        &mut self,
        (agg, c): (Agg, ColId),
        base: &FCtx,
        cols: &[ColId],
        combos: &Combos,
    ) -> Out<Option<Column>> {
        if agg == Agg::CountRows {
            return self.rows_as_read(c, base, cols, combos.len());
        }
        if !by_values(agg) {
            return Ok(None);
        }
        let Some((waiting, rows)) = self.eng.as_imported(c) else {
            return Ok(None);
        };
        let Some(read) = rows.as_read(&crate::pbix_struct::on_pool) else {
            return Ok(None);
        };
        let dates = read.kind() == NumberKind::DateTime;
        if !self.eng.is_of_its_type(c, read.kind()) || dates && matches!(agg, Agg::Sum | Agg::Avg) {
            return Ok(None);
        }
        let (t, n) = (self.eng.col_table(c)?, read.len());
        // (values of the column itself that a filter keeps are told by their codes)
        let by_code = |f: &Filter| {
            matches!(f.kind, FKind::Codes(_) | FKind::Code(_) | FKind::Limits(_)) && f.cols.contains(&c)
        };
        if base.filters.iter().any(by_code) {
            return Ok(None);
        }
        let by = self.eng.read_unmade(base, t, cols)?;
        if !by.fanned.is_empty() || by.keys.iter().any(|(_, l)| l.numbers_rows()) {
            return Ok(None);
        }
        let cells = by
            .keys
            .iter()
            .try_fold(1usize, |n, (_, l)| n.checked_mul(l.card.max(1)));
        let Some(cells) =
            cells.filter(|n| *n <= (read.len() / ROWS_A_CELL.get()).clamp(16, MOST_CELLS.get()))
        else {
            return Ok(None);
        };
        if self.eng.tracing() {
            let groups: Vec<ColId> = by.keys.iter().map(|(g, _)| *g).collect();
            self.eng
                .trace_begin(Kind::Aggregate(agg), t, &[c], &groups, &by.base.filters);
        }
        let made = self.added_as_read(agg, &read, &by.keys, (&by.base, t, cells), dates);
        let answered = matches!(&made, Ok(Some(_)));
        self.eng.trace_end(answered, answered.then_some(cells));
        let Some(made) = made? else { return Ok(None) };
        self.eng.serve(c, &waiting);
        let mut totals: Vec<Total> = vec![Total::None; cells];
        for cell in made {
            if let (Some(slot), Some(total)) = (totals.get_mut(cell.cell), cell.totals.into_iter().next()) {
                *slot = total;
            }
        }
        let count = combos.len();
        self.step(count.saturating_add(n / TASK.get()), count.saturating_mul(16))?;
        let kind = read.kind();
        let digits: Vec<(usize, usize)> = (by.keys.iter().zip(&by.pos))
            .map(|((_, l), at)| (*at, l.card.max(1)))
            .collect();
        let cells = (0..count).map(|i| {
            let codes = combos.get(i).unwrap_or(&[]);
            digits.iter().try_fold(0usize, |cell, (at, card)| {
                // (a value that no row leads to)
                let code = codes.get(*at).map(|c| *c as usize).filter(|c| c < card)?;
                cell.checked_mul(*card)?.checked_add(code)
            })
        });
        let cells: Vec<Option<usize>> = cells.collect();
        Ok(Some(built(count, |i| {
            match cells.get(i).copied().flatten().and_then(|c| totals.get(c)) {
                Some(total) => value(agg, total, kind),
                None => Ok(V::Blank),
            }
        })))
    }

    /// The cells of the rows of `read` that `base` shows, by the columns `keys`, and what they add up to.
    fn added_as_read(
        &mut self,
        agg: Agg,
        read: &AsRead<'_>,
        keys: &[(ColId, Arc<Lut>)],
        (base, t, cells): (&FCtx, TabId, usize),
        dates: bool,
    ) -> Out<Option<Vec<scan::Cell>>> {
        let n = read.len();
        let mask = self.eng.mask(base, t)?;
        if mask.as_ref().is_some_and(|m| m.len() < n) {
            return Ok(None);
        }
        let mut data = Vec::with_capacity(keys.len());
        for (_, l) in keys {
            l.make();
            data.push(self.eng.col(l.reads())?);
        }
        // (adding by code reads a zero as the first zero of the column, whichever sign this one has: it tells in what is a zero)
        let odd = AtomicBool::new(false);
        let whole = |from: usize, out: &mut [i64]| read.wholes(from, Added::NO_WHOLE, out);
        let real = |from: usize, out: &mut [f64]| {
            read.reals(from, f64::from_bits(Added::NO_REAL), out);
            if out.iter().any(|x| x.to_bits() == (-0.0f64).to_bits()) {
                odd.store(true, Ordering::Relaxed);
            }
        };
        let added = match read.is_whole() && !dates {
            true => Added::MadeWhole(&whole, read.ends()),
            false => Added::Made(&real),
        };
        let pass = OnePass {
            rows: n,
            parts: (keys.iter().zip(&data))
                .map(|((_, l), d)| Part::new(d.codes.col(), d.values.len(), l.card, |codes| l.grouped(codes)))
                .collect(),
            masks: mask.iter().filter_map(|m| m.get(..n)).collect(),
            added: vec![added],
            ..OnePass::default()
        };
        self.step(n, cells.saturating_mul(pass.cell_bytes()))?;
        let made = pass.run();
        bicraft_env::timings::mark("imported column: added up as it was read");
        drop(pass);
        let zero = |t: &Total| match t {
            Total::Real { sum, ends, .. } => match agg {
                Agg::Count => false,
                Agg::Min => ends.0 == 0.0,
                Agg::Max => ends.1 == 0.0,
                _ => sum.value() == 0.0,
            },
            _ => false,
        };
        let odd = odd.into_inner();
        Ok(made.filter(|cells| !(odd && cells.iter().any(|c| c.totals.iter().any(zero)))))
    }
}

/// What the numbers of a cell give, as the store's sums by code do.
fn value(agg: Agg, t: &Total, kind: NumberKind) -> Result<V, Wrong> {
    let blank_or = |n: u64| if n == 0 { V::Blank } else { V::Num(n as f64) };
    Ok(match t {
        Total::None => V::Blank,
        Total::Whole { sum, ends, rows, .. } => {
            let of = |x: i64| match kind {
                NumberKind::Decimal => V::Cur(x),
                _ => V::of_cell(&CellValue::Int(x)),
            };
            let units = |x: Option<i128>| V::amount_of(x).map_err(Fail::from);
            match agg {
                Agg::Count => blank_or(*rows),
                Agg::Min => of(ends.0),
                Agg::Max => of(ends.1),
                Agg::Avg if kind == NumberKind::Decimal => {
                    units(currency::div_wide(*sum, i128::from(*rows)))?
                }
                Agg::Avg => V::Num(*sum as f64 / *rows as f64),
                _ if kind == NumberKind::Decimal => units(Some(*sum))?,
                _ => V::whole_result(*sum),
            }
        }
        Total::Real { sum, ends, rows } => {
            let of = |x: f64| match kind {
                NumberKind::DateTime => V::Date(x),
                _ => V::Num(x),
            };
            match agg {
                Agg::Count => blank_or(*rows),
                Agg::Min => of(ends.0),
                Agg::Max => of(ends.1),
                Agg::Avg => V::Num(sum.value() / *rows as f64),
                _ => V::Num(sum.value()),
            }
        }
    })
}
