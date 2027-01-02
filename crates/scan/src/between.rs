//! The rows whose value lies between two limits of their own group: the sales above the average of
//! their customer.
//!
//! Role: filter row (fast-path)
//!
//! The groups' limits are known before the scan, so a row is read once, whatever the number of
//! different values: no group of a value and a member is made (`docs/dev/column-store.md`, "Ranks and places in a group").

use crate::onepass::Added;
use crate::wide::wide;
use crate::{
    BLOCK, Col, Key, MORSEL, Packed, Plan, RealValues, Scratch, Selection, morsels, pool, threads_for,
};
use bicraft_env::seams::Seam;

/// The numbers compared with the limits.
#[derive(Clone, Copy)]
pub enum Beside<'a> {
    /// By the codes of a column; a NaN is within no limits.
    Codes(Col<'a>, &'a [f64]),
    /// One a row ([`RealValues::in_rows`]); whether a row without one is compared as zero, or is within none.
    Rows(&'a RealValues, bool),
    /// What the ids of a column stand for ([`Even`]).
    Even(Even<'a>),
}

/// The numbers of a column whose ids follow them: `(base + step × id) / scale`, the ids below `first` having none.
#[derive(Clone, Copy)]
pub struct Even<'a> {
    pub ids: &'a Packed,
    pub first: u32,
    pub line: (i64, i64),
    pub scale: f64,
    /// Whether a row without a number is compared as zero, or is within none.
    pub blank: bool,
}

impl Even<'_> {
    /// The numbers of the rows from `from` on, as many as `out` has; `unpacked` is written over.
    fn fill(&self, from: usize, unpacked: &mut Vec<u32>, out: &mut [f64]) {
        unpacked.resize(out.len(), 0);
        self.ids.fill_ids(from, unpacked);
        let ((base, step), scale, first) = (self.line, self.scale, self.first);
        let none = if self.blank { 0.0 } else { f64::NAN };
        wide(
            #[inline(always)]
            || {
                for (o, id) in out.iter_mut().zip(unpacked.iter()) {
                    let x = base.wrapping_add(step.wrapping_mul(i64::from(*id))) as f64 / scale;
                    *o = if *id >= first { x } else { none };
                }
            },
        );
    }
}

/// Whether each of `rows` rows has a value within the limits of its group of `key`, both of them kept: `limits` by group.
/// `None`: a worker failed.
pub fn rows_between(
    rows: usize,
    key: &Key<'_>,
    values: Beside<'_>,
    limits: &[(f64, f64)],
) -> Option<Vec<bool>> {
    let plan = Plan::beside(rows, key);
    let mut out = vec![false; rows];
    let done = pool::each(out.chunks_mut(MORSEL.get()).collect(), |i, out: &mut [bool]| {
        let first = i.saturating_mul(MORSEL.get());
        let (mut scr, mut unpacked) = (Scratch::default(), Vec::new());
        let mut own = Vec::new();
        for (k, out) in out.chunks_mut(BLOCK).enumerate() {
            pool::read(BLOCK);
            let from = first.saturating_add(k.saturating_mul(BLOCK));
            plan.groups(from, out.len(), &mut scr.keys, &mut scr.groups);
            judged(
                values,
                (from, &scr.groups),
                limits,
                (&mut unpacked, &mut own),
                out,
            );
        }
    });
    done.then_some(out)
}

/// Whether each row of a block, the one from `from` on whose groups are `groups`, has a value within the limits of its group.
fn judged(
    values: Beside<'_>,
    (from, groups): (usize, &[u32]),
    limits: &[(f64, f64)],
    (unpacked, own): (&mut Vec<u32>, &mut Vec<f64>),
    out: &mut [bool],
) {
    match values {
        Beside::Codes(codes, values) => {
            let codes = codes.block(from, out.len(), unpacked);
            for ((kept, group), code) in out.iter_mut().zip(groups).zip(codes) {
                if let (Some(x), Some((least, most))) =
                    (values.get(*code as usize), limits.get(*group as usize))
                {
                    *kept = (x >= least) & (x <= most);
                }
            }
        }
        Beside::Rows(values, blank) => {
            let own = values.rows_at(from, out.len(), own);
            for ((kept, group), x) in out.iter_mut().zip(groups).zip(own) {
                if let Some((least, most)) = limits.get(*group as usize) {
                    let some = blank | (x.to_bits() != RealValues::NONE.to_bits());
                    *kept = (x >= least) & (x <= most) & some;
                }
            }
        }
        Beside::Even(even) => {
            own.resize(out.len(), 0.0);
            even.fill(from, unpacked, own);
            for ((kept, group), x) in out.iter_mut().zip(groups).zip(own.iter()) {
                if let Some((least, most)) = limits.get(*group as usize) {
                    *kept = (x >= least) & (x <= most);
                }
            }
        }
    }
}

/// What the data ids of a column, or its codes where it is not compressed, add to a sum.
#[derive(Clone, Copy)]
pub enum Summed<'a> {
    /// `base + step × id`, the ids below `first` nothing.
    Line { first: u32, base: i64, step: i64 },
    /// The number of each id, [`Added::NO_WHOLE`] for none.
    Table(&'a [i64]),
}

/// The sum of the numbers of a column, and how many there are, over the rows of `sel` that have a value within the limits of their
/// group of `key`, in each of the `cells` cells: a group of `key` is in the cell of its number divided by `per`. What
/// [`rows_between`] keeps, added up as it is judged. `None`: a worker failed, or the numbers `added` are not told by ids near one another.
pub fn sums_between(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: Beside<'_>,
    limits: &[(f64, f64)],
    (ids, added): (Col<'_>, Summed<'_>),
    (cells, per): (usize, usize),
) -> Option<Vec<(i128, u64)>> {
    /// Rows a sum of ids or numbers takes before it is emptied.
    const ROWS: Seam = Seam::new("scan::between::ROWS", 1 << 20);
    // (a number that so many rows of could pass 64 bits is added elsewhere)
    const LARGE: u64 = 1 << 42;
    let (first, base, step, table) = match added {
        Summed::Line { first, base, step } => (first, base, step, None),
        Summed::Table(all) => (0, 0, 1, Some(all)),
    };
    let large = |x: &i64| *x != Added::NO_WHOLE && x.unsigned_abs() >= LARGE;
    if matches!(ids, Col::Packed(p) if p.is_far()) || table.is_some_and(|all| all.iter().any(large)) {
        return None;
    }
    let per = u32::try_from(per.max(1)).ok()?;
    let (plan, by) = (Plan::new(sel, &Key::single()), Plan::beside(sel.rows, key));
    let filtered = sel.filtered() || sel.none;
    #[derive(Default)]
    struct Own {
        scr: Scratch,
        unpacked: Vec<u32>,
        numbers: Vec<f64>,
        kept: Vec<bool>,
        ids: Vec<u32>,
        words: Vec<(i64, u64)>,
        used: usize,
        wide: Vec<(i128, u64)>,
    }
    impl Own {
        fn empty(&mut self) {
            self.used = 0;
            for ((sum, n), (s, k)) in self.wide.iter_mut().zip(&mut self.words) {
                *sum = sum.saturating_add(i128::from(*s));
                *n = n.saturating_add(*k);
                (*s, *k) = (0, 0);
            }
        }
    }
    let make = || Own {
        words: vec![(0, 0); cells],
        wide: vec![(0, 0); cells],
        ..Own::default()
    };
    let work = |own: &mut Own, start: usize, end: usize| {
        for from in (start..end).step_by(BLOCK) {
            let len = BLOCK.min(end.saturating_sub(from));
            if own.used.saturating_add(len) > ROWS.get() {
                own.empty();
            }
            if filtered {
                own.scr.ok.resize(len, false);
                if plan.block(from, &mut own.scr.ok, &mut own.scr.preds) == 0 {
                    continue;
                }
            }
            by.groups(from, len, &mut own.scr.keys, &mut own.scr.groups);
            own.kept.clear();
            own.kept.resize(len, false);
            let reads = (&mut own.unpacked, &mut own.numbers);
            judged(values, (from, &own.scr.groups), limits, reads, &mut own.kept);
            if filtered {
                own.kept.iter_mut().zip(&own.scr.ok).for_each(|(k, ok)| *k &= *ok);
            }
            // (the same ids are read once)
            let same = matches!((values, ids), (Beside::Even(e), Col::Packed(p)) if std::ptr::eq(e.ids, p));
            let read = match ids {
                _ if same => own.unpacked.as_slice(),
                Col::Packed(p) => {
                    own.ids.resize(len, 0);
                    p.fill_ids(from, &mut own.ids);
                    own.ids.as_slice()
                }
                Col::Plain(codes) => codes.get(from..from.saturating_add(len)).unwrap_or(&[]),
            };
            own.used = own.used.saturating_add(len);
            let rows = read.iter().zip(&own.kept);
            let number = |id: u32| match table {
                None => (i64::from(id), id >= first),
                Some(all) => {
                    let x = all.get(id as usize).copied().unwrap_or(Added::NO_WHOLE);
                    (x, x != Added::NO_WHOLE)
                }
            };
            if let ([(sum, n)], None) = (own.words.as_mut_slice(), table) {
                let (mut s, mut k) = (0u64, 0u64);
                wide(
                    #[inline(always)]
                    || {
                        for (id, kept) in rows {
                            let some = kept & (*id >= first);
                            s = s.wrapping_add(if some { u64::from(*id) } else { 0 });
                            k = k.wrapping_add(u64::from(some));
                        }
                    },
                );
                *sum = sum.wrapping_add_unsigned(s);
                *n = n.wrapping_add(k);
                continue;
            }
            for ((id, kept), group) in rows.zip(&own.scr.groups) {
                let (x, some) = number(*id);
                let some = some & kept;
                if let Some((sum, n)) = own.words.get_mut((group / per) as usize) {
                    *sum = sum.wrapping_add(if some { x } else { 0 });
                    *n = n.wrapping_add(u64::from(some));
                }
            }
        }
    };
    let mut all = vec![(0i128, 0u64); cells];
    for mut own in morsels(
        sel.rows,
        threads_for(sel.rows, cells.saturating_mul(48)),
        make,
        work,
    )? {
        own.empty();
        for ((sum, n), (s, k)) in all.iter_mut().zip(own.wide) {
            *sum = sum.saturating_add(s);
            *n = n.saturating_add(k);
        }
    }
    // (what the ids stand for)
    for (sum, n) in &mut all {
        *sum = i128::from(base)
            .saturating_mul(i128::from(*n))
            .saturating_add(i128::from(step).saturating_mul(*sum));
    }
    Some(all)
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::sums::IdValues;
    use crate::{ByValue, KeyPart, RowForm, Span};

    /// Rows over several morsels, each beside the limits of its group: what reading them one by one gives.
    #[test]
    fn a_row_is_kept_by_the_limits_of_its_own_group() {
        let rows = MORSEL.get() + BLOCK + 7;
        let groups: Vec<u32> = (0..rows as u32).map(|r| r.wrapping_mul(7) % 5).collect();
        let codes: Vec<u32> = (0..rows as u32).map(|r| r.wrapping_mul(31) % 11).collect();
        let mut values: Vec<f64> = (0..11).map(|x| f64::from(x) - 4.0).collect();
        values.splice(3..4, [f64::NAN]);
        let limits = [
            (0.0, 3.0),
            (f64::INFINITY, f64::NEG_INFINITY),
            (-9.0, 9.0),
            (2.0, 2.0),
            (-4.0, 0.0),
        ];
        let part = KeyPart {
            codes: Col::Plain(&groups),
            lut: None,
            card: 5,
        };
        let key = Key::new(vec![part]).unwrap();
        let kept = rows_between(rows, &key, Beside::Codes(Col::Plain(&codes), &values), &limits).unwrap();
        // (the same one a row, the value that is none as a row without one)
        let none = |x: f64| if x.is_nan() { RealValues::NONE } else { x };
        let by_code: Vec<Option<f64>> = values.iter().map(|x| RealValues::present(none(*x))).collect();
        let grid = RealValues::grid(&by_code, rows).unwrap();
        let forms = [RealValues::row_form(&by_code), RowForm::WHOLE].into_iter();
        let each = [4, 8].into_iter().zip(forms).map(|(bytes, form)| {
            let made = RealValues::beside(grid, &by_code, Col::Plain(&codes), form).unwrap();
            assert_eq!(made.bytes(), rows * bytes);
            let by_row = rows_between(rows, &key, Beside::Rows(&made, false), &limits).unwrap();
            assert_eq!(by_row, kept);
            rows_between(rows, &key, Beside::Rows(&made, true), &limits).unwrap()
        });
        let each: Vec<Vec<bool>> = each.collect();
        assert_eq!(each[0], each[1]);
        let as_zero = &each[0];
        for ((k, code), group) in as_zero.iter().zip(&codes).zip(&groups) {
            let (x, (least, most)) = (values[*code as usize], limits[*group as usize]);
            let x = if x.is_nan() { 0.0 } else { x };
            assert_eq!(*k, x >= least && x <= most, "code {code} of group {group}");
        }
        for ((k, code), group) in kept.iter().zip(&codes).zip(&groups) {
            let (x, limits) = (values.get(*code as usize), limits.get(*group as usize));
            let (x, (least, most)) = (*x.unwrap(), limits.unwrap());
            assert_eq!(*k, x >= *least && x <= *most, "code {code} of group {group}");
        }
        assert!(kept.iter().any(|k| *k) && kept.iter().any(|k| !*k));
    }

    /// Rows, each with a number or none, and the column that holds them one a row.
    fn numbers(rows: usize, most: i64) -> (Vec<Option<i64>>, ByValue) {
        let mut x = 7u64;
        let mut next = || {
            x = x
                .wrapping_mul(0x5851_F42D_4C95_7F2D)
                .wrapping_add(0x1405_7B7E_F767_814F);
            x >> 33
        };
        let of_row: Vec<Option<i64>> = (0..rows)
            .map(|_| (next() % 11 != 0).then(|| (next() as i64 % (2 * most) - most) * 100))
            .collect();
        let mut by_code: Vec<Option<i64>> = vec![None];
        by_code.extend(of_row.iter().flatten().map(|x| Some(*x)));
        by_code.sort_unstable();
        by_code.dedup();
        let codes: Vec<u32> = of_row
            .iter()
            .map(|x| by_code.binary_search(x).unwrap() as u32)
            .collect();
        let held = ByValue::new(Col::Plain(&codes), &by_code).unwrap();
        (of_row, held)
    }

    /// The rows whose ids lie between two, with and without those that have no number, are those whose number does: alone, and
    /// beside a predicate and a mask.
    #[test]
    fn a_span_of_ids_keeps_the_rows_whose_numbers_lie_there() {
        let rows = MORSEL.get() + 3 * BLOCK + 77;
        let (of_row, held) = numbers(rows, 40_000);
        let (ids, IdValues::Affine { first, base, step }) = held.summed() else {
            panic!("ids that follow the numbers");
        };
        let codes: Vec<u32> = (0..rows as u32).map(|r| r / 512 % 9).collect();
        let allowed: Vec<bool> = (0..9).map(|c| c % 4 != 1).collect();
        let mask: Vec<bool> = (0..rows).map(|r| r % 5 != 2).collect();
        let last = ids.max_id();
        let ends = [
            (first, last),
            (last / 2, last),
            (first, last / 3),
            (last / 2, last / 2 + 40),
            (last + 1, last + 9),
            (1, 0),
        ];
        for (lo, hi) in ends {
            for (below, others) in [(0, false), (first, false), (0, true), (first, true)] {
                let ends = (lo, hi);
                let mut sel = Selection {
                    spans: vec![Span { ids, ends, below }],
                    ..Selection::all(rows)
                };
                if others {
                    sel.masks.push(&mask);
                    sel.preds.push(crate::Pred {
                        codes: Col::Plain(&codes),
                        allowed: &allowed,
                    });
                }
                let kept = crate::mask(&sel, 3);
                for (r, x) in of_row.iter().enumerate() {
                    let own = match x {
                        None => below > 0,
                        Some(x) => (i64::from(lo)..=i64::from(hi)).contains(&((x - base) / step)),
                    };
                    let want = own && (!others || mask[r] && allowed[codes[r] as usize]);
                    assert_eq!(kept[r], want, "row {r} of {ends:?}, {below}, {others}");
                }
            }
        }
    }

    /// Rows judged by the limits of their group and added up in the same pass give what adding the rows one by one does.
    #[test]
    fn rows_within_the_limits_of_their_group_are_added_as_they_are_judged() {
        let rows = MORSEL.get() + 2 * BLOCK + 5;
        let (of_row, held) = numbers(rows, 3_000);
        let (ids, IdValues::Affine { first, base, step }) = held.summed() else {
            panic!("ids that follow the numbers");
        };
        let groups: Vec<u32> = (0..rows as u32)
            .map(|r| r.wrapping_mul(2_654_435_761) >> 20)
            .collect();
        let card = 1 << 12;
        let limits: Vec<(f64, f64)> = (0..card)
            .map(|g| {
                (
                    f64::from(g % 41) - 20.0,
                    if g % 3 == 0 { 9.5 } else { f64::INFINITY },
                )
            })
            .collect();
        let part = |codes| KeyPart {
            codes: Col::Plain(codes),
            lut: None,
            card: card as usize,
        };
        let key = Key::new(vec![part(&groups)]).unwrap();
        let mask: Vec<bool> = (0..rows).map(|r| r % 7 != 3 && r / BLOCK != 1).collect();
        // (another column of few numbers, a table by id)
        let few: Vec<u32> = (0..rows as u32).map(|r| r % 5).collect();
        let by_code = [None, Some(-7), Some(11), Some(0), Some(3)];
        let table = by_code.map(|x| x.unwrap_or(Added::NO_WHOLE));
        let small = ByValue::new(Col::Plain(&few), &[Some(0), Some(1), Some(2), Some(3), Some(4)]).unwrap();
        let shifted: Vec<i64> = [Added::NO_WHOLE; 3].into_iter().chain(table).collect();
        let line = Summed::Line { first, base, step };
        for blank in [false, true] {
            for masked in [false, true] {
                for per in [card as usize, 64] {
                    let cells = card as usize / per;
                    let values = Beside::Even(Even {
                        ids,
                        first,
                        line: (base, step),
                        scale: 10_000.0,
                        blank,
                    });
                    let mut sel = Selection::all(rows);
                    if masked {
                        sel.masks.push(&mask);
                    }
                    let kept = |r: usize| {
                        let x = of_row[r].map(|x| x as f64 / 10_000.0).or(blank.then_some(0.0));
                        let (least, most) = limits[groups[r] as usize];
                        (!masked || mask[r]) && x.is_some_and(|x| x >= least && x <= most)
                    };
                    let sums = |of: &dyn Fn(usize) -> Option<i64>| {
                        let mut all = vec![(0i128, 0u64); cells];
                        for r in (0..rows).filter(|r| kept(*r)) {
                            if let Some(x) = of(r) {
                                let cell = &mut all[groups[r] as usize / per];
                                *cell = (cell.0 + i128::from(x), cell.1 + 1);
                            }
                        }
                        all
                    };
                    let made =
                        |added| sums_between(&sel, &key, values, &limits, added, (cells, per)).unwrap();
                    let same = made((Col::Packed(ids), line));
                    assert_eq!(same, sums(&|r| of_row[r]));
                    assert!(same.iter().any(|(_, n)| *n > 0));
                    let other = made((Col::Packed(small.summed().0), Summed::Table(&shifted)));
                    assert_eq!(other, sums(&|r| by_code[few[r] as usize]));
                    let codes = made((Col::Plain(&few), Summed::Table(&table)));
                    assert_eq!(codes, other);
                    let by_row = rows_between(rows, &key, values, &limits).unwrap();
                    for (r, k) in by_row.iter().enumerate() {
                        assert_eq!(*k && (!masked || mask[r]), kept(r), "row {r}");
                    }
                }
            }
        }
    }
}
