//! Columns of whole numbers or amounts with nearly as many values as rows, read by row expressions as one small number
//! for each row ([`scan::ByValue`]; `docs/dev/storage-engine.md`, "Row expressions by blocks"): a table of their values is
//! past every cache, and each row would wait for its own place in it. The numbers stand in their order, so a comparison
//! with a constant is a range of them and computes none.
//!
//! Role: read column number (fast-path)

use bicraft_env::seams::Seam;
use std::sync::Arc;

use bicraft_dax::ast::Expr;
use bicraft_model::DataType;
use bicraft_scan as scan;
use bicraft_scan::ByValue;
use bicraft_scan::pool::Once as _;
use bicraft_vertipaq::CellValue;

use super::super::super::super::store::{ByRow, ColData, WaitingColumn};
use super::super::super::{batch, currency, whole};
use super::super::{ColId, Engine, Fail, Scope, TabId};
use super::vectors::Rel;
use super::{P, Table};
use crate::preview::seam;

/// Fewest values of a column held so: their table is past the second-level cache of a core.
const FROM: Seam = seam("blocks_held::FROM", 1 << 17, 2);
/// Most rows for each value: beyond, the table is far smaller than the rows.
const ROWS_A_VALUE: Seam = Seam::new("blocks_held::ROWS_A_VALUE", 32);

/// The numbers of a column, one for each row.
#[derive(Debug, Clone)]
pub(super) struct Held {
    pub(super) of: Arc<ByValue>,
    /// They are units of Currency, not whole numbers.
    pub(super) cur: bool,
}

impl Held {
    fn value(&self, n: i64) -> P {
        match self.cur {
            true => P::Cur(n),
            false => P::Num(n as f64),
        }
    }

    pub(super) fn of_id(&self, id: u32) -> P {
        self.of.number(id).map_or(P::Blank, |n| self.value(n))
    }

    /// The ids of `rows` in `out`.
    pub(super) fn ids(&self, rows: &[u32], out: &mut Vec<u32>) {
        out.clear();
        out.resize(rows.len(), 0);
        // (a row for each value of a column comes in the order of the values: the first and the last do not tell the others)
        if let (Some(first), Some(last)) = (rows.first(), rows.last())
            && last.wrapping_sub(*first) as usize == rows.len().wrapping_sub(1)
            && rows.iter().zip(*first..=*last).all(|(r, i)| *r == i)
        {
            return self.of.fill(*first as usize, out);
        }
        for (o, r) in out.iter_mut().zip(rows) {
            *o = self.of.id(*r as usize);
        }
    }

    /// The largest magnitude of its numbers.
    pub(super) fn most(&self) -> f64 {
        let end = |id: u32| self.of.number(id).map_or(0.0, |n| n.unsigned_abs() as f64);
        end(ByValue::FIRST).max(end(self.of.last()))
    }
}

/// The ids of a column in order (`a + b` times an id is its number, from [`ByValue::FIRST`] to the last) for which a
/// comparison with a constant holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Within {
    from: u32,
    /// How many ids from there on.
    len: u32,
    /// It holds for the others instead.
    not: bool,
    /// Whether it holds for a blank, which compares as 0.
    blank: bool,
}

impl Within {
    /// Where `rel` holds between the number of an id and `k`. `None`: numbers that go down, or `k` is none.
    pub(super) fn of(rel: Rel, (a, b): (i64, i64), last: u32, cur: bool, k: f64) -> Option<Within> {
        if b <= 0 || k.is_nan() || last == u32::MAX {
            return None;
        }
        let number = |id: u32| {
            let n = a.wrapping_add(b.wrapping_mul(i64::from(id)));
            if cur { currency::to_f64(n) } else { n as f64 }
        };
        // (the first id whose number does not pass `below`, which holds for none after it)
        let first = |below: &dyn Fn(f64) -> bool| {
            let (mut from, mut to) = (ByValue::FIRST, last.saturating_add(1));
            while from < to {
                let mid = from.midpoint(to);
                if below(number(mid)) {
                    from = mid.saturating_add(1);
                } else {
                    to = mid;
                }
            }
            from
        };
        let (least, past) = (first(&|x| x < k), first(&|x| x <= k));
        let end = last.saturating_add(1).max(ByValue::FIRST);
        let (from, to, not) = match rel {
            Rel::Eq => (least, past, false),
            Rel::Ne => (least, past, true),
            Rel::Lt => (ByValue::FIRST, least, false),
            Rel::Le => (ByValue::FIRST, past, false),
            Rel::Gt => (past, end, false),
            Rel::Ge => (least, end, false),
        };
        Some(Within {
            from,
            len: to.saturating_sub(from),
            not,
            blank: rel.holds(0.0, k),
        })
    }

    /// The same for every row, when it is.
    pub(super) fn always(&self, last: u32, blanks: bool) -> Option<bool> {
        let all = last.saturating_add(1).saturating_sub(ByValue::FIRST);
        let same = match self.len {
            0 => self.not,
            n if n >= all => !self.not,
            _ => return None,
        };
        (!blanks || self.blank == same).then_some(same)
    }

    /// Whether it holds for each of `ids`, in `out`; `blanks`: some may be those of a blank.
    pub(super) fn judge(&self, ids: &[u32], blanks: bool, out: &mut Vec<u8>) {
        let (from, len, not) = (self.from, self.len, u8::from(self.not));
        let blank = u8::from(self.blank);
        out.resize(ids.len(), 0);
        let out = out.as_mut_slice();
        scan::wide(
            #[inline(always)]
            move || {
                // (known before the loop: a byte written there could be one of them)
                let (from, len, not, blank) = (from, len, not, blank);
                if blanks {
                    for (o, id) in out.iter_mut().zip(ids) {
                        let held = u8::from(id.wrapping_sub(from) < len) ^ not;
                        *o = if *id < ByValue::FIRST { blank } else { held };
                    }
                } else {
                    for (o, id) in out.iter_mut().zip(ids) {
                        *o = u8::from(id.wrapping_sub(from) < len) ^ not;
                    }
                }
            },
        );
    }
}

impl Engine<'_, '_> {
    /// The column `c` of a table just imported, when it waits with a number of its own on nearly each row.
    fn waits_by_row(&mut self, c: ColId) -> Option<Arc<WaitingColumn>> {
        let info = self.cols.get(c)?;
        // (a role may hide a column, or some of its rows: who reads the codes knows)
        if !batch::on() || info.data.is_some() || info.row_number || self.ctx.st.security.is_some() {
            return None;
        }
        let (t, name) = (info.table, info.name.to_lowercase());
        let waiting = Arc::clone(self.waiting(t)?.waiting.get(&name)?);
        waiting.is_by_row().then_some(waiting)
    }

    /// Whether an expression reads the number of each row of `c` without a code of it ([`Engine::numbers_as_read`]).
    pub(in crate::preview::general) fn is_read_by_row(&mut self, c: ColId) -> bool {
        self.waits_by_row(c).is_some_and(|w| match w.by_row_made() {
            Some(made) => made.is_some(),
            None => matches!(
                self.col_type(c),
                Some(DataType::Int64 | DataType::Decimal | DataType::Double)
            ),
        })
    }

    /// Whether the row expression `body` over `t` reads such a column.
    pub(in crate::preview::general) fn reads_rows_as_kept(
        &mut self,
        body: &Expr,
        t: TabId,
        s: &Scope,
    ) -> Result<bool, Fail> {
        let mut deps = Vec::new();
        let told = self.waiting(t).is_some() && self.row_deps(s.fc, body, t, s.env, &mut deps, 0)?;
        Ok(told && self.are_read_by_row(&deps))
    }

    /// Whether an expression over the columns `cols` is to read some of them by row. One of whole numbers or amounts alone, beside
    /// columns of few values, is added up by the codes of the others several times faster, once and for all its codes are there.
    pub(in crate::preview::general) fn are_read_by_row(&mut self, cols: &[ColId]) -> bool {
        let by_row: Vec<ColId> = cols.iter().copied().filter(|c| self.is_read_by_row(*c)).collect();
        let exact = |c: &ColId| self.col_type(*c) != Some(DataType::Double);
        by_row.len() > 1 || !by_row.iter().all(exact)
    }

    /// The numbers of a column just imported, one for each row, made from its rows as they were read: it has one of its own on
    /// nearly each, and their codes would take several times longer to make and tell an expression nothing. `None`: another column.
    pub(super) fn numbers_as_read(&mut self, c: ColId) -> Option<Table> {
        let waiting = self.waits_by_row(c)?;
        let ty = self.col_type(c)?;
        if waiting.by_row_made().is_none() {
            let n = waiting.as_kept()?.len();
            if !self.keep_soft(&|| "a column's numbers by row".into(), n.saturating_mul(8)) {
                return None;
            }
        }
        let made = match (waiting.by_row()?, ty) {
            // (a whole number under 2^52 is one a double holds)
            (ByRow::Reals(v, blank), DataType::Double) if v.keeps_every_row() => Table::Rows(v, blank),
            (ByRow::Wholes(of, cur), DataType::Int64 | DataType::Decimal) => {
                let held = Held { of, cur };
                let own = cur == (ty == DataType::Decimal);
                let exact = own && (cur || held.most() < whole::FROM as f64);
                Table::Held(exact.then_some(held)?)
            }
            _ => return None,
        };
        #[cfg(test)]
        AS_READ.with(|h| h.set(h.get().saturating_add(1)));
        Some(made)
    }

    /// The numbers of `d` one for each row, made once and kept with it while there is room. `None`: another column than one
    /// of whole numbers or amounts with nearly as many values as rows, numbers too far apart, or ones a double may
    /// not hold; or its stored ids say its values already.
    pub(super) fn held_by_row(&mut self, d: &ColData) -> Option<Held> {
        let (n, values) = (d.codes.len(), d.values.len());
        let (_, all_cur, all_int) = d.kinds();
        if values <= FROM.get().max(n / ROWS_A_VALUE.get()) || all_cur == all_int {
            return None;
        }
        // (segments that are read on demand are so to spare the memory)
        if d.codes.affine().is_some() || d.codes.col_packed().is_some_and(scan::Packed::is_lazy) {
            return None;
        }
        let derived = d.derived.get();
        if derived.by_value.get().is_none() {
            if !self.keep_soft(&|| "a column's numbers by row".into(), ByValue::bytes_for(n)) {
                return None;
            }
            derived.by_value.once(|| {
                let of = |v: &CellValue| match v {
                    CellValue::Decimal(x) | CellValue::Int(x) => Some(*x),
                    _ => None,
                };
                ByValue::new(d.codes.col(), &d.values.each(of)).map(Arc::new)
            });
        }
        let held = Held {
            of: Arc::clone(derived.by_value.get()?.as_ref()?),
            cur: all_cur,
        };
        // (each as it is in a double, as the evaluator has whole numbers)
        let exact = all_cur || held.most() < whole::FROM as f64;
        #[cfg(test)]
        HITS.with(|h| h.set(h.get().saturating_add(usize::from(exact))));
        exact.then_some(held)
    }
}

#[cfg(test)]
thread_local! {
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Columns given to expressions as they were read.
    pub(in crate::preview::general) static AS_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many times an expression was given a column so.
#[cfg(test)]
pub(in crate::preview::general) fn held_hits() -> usize {
    HITS.with(std::cell::Cell::get)
}

#[cfg(test)]
#[path = "preview_eval_blocks_held_tests.rs"]
mod tests;
