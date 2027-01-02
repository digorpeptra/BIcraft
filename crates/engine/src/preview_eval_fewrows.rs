//! A few rows of a table, read alone: the codes they give the columns of a grouping, the groups they make
//! and the aggregations of those (`docs/dev/column-store.md`, "Lists of rows").
//!
//! The first groups of a table visual are held by a few thousand rows of ten million. Each scan under the
//! filters that leave them reads every row again to find them, and the combinations of a dimension's columns
//! are those of all its members, with facts or not. Here the rows are found once ([`Engine::rows_left`]),
//! each column is read there alone, and what the evaluator then asks for is ready ([`Engine::lead`]): the
//! list of the groups, and the scans of their values, kept under the keys it looks them up by. A value is so
//! made by the same code as any other.
//!
//! Role: group row table (fast-path)

use bicraft_env::seams::Seam;
use std::collections::HashMap;
use std::sync::Arc;

use super::super::super::store::ColData;
use super::super::held::{ListKey, Of};
use super::super::mem::Charge;
use super::super::{Agg, ColId, Combos, Engine, FCtx, Fail, TabId, as_num, internal};
use super::fan::Through;
use super::numbered::Numbered;
use super::{Acc, Entry, EntryKey, FewCodes, Lut, PredSet, entry_bytes, rel_key, scan, state_of};

/// Some rows of a table, and the codes read there.
pub(in crate::preview::general) struct Left {
    table: TabId,
    set: scan::RowSet,
    /// Of the table's own columns, in the order of the rows.
    codes: HashMap<ColId, Arc<Vec<u32>>>,
    /// Of the grouping columns ([`Engine::codes_left`]).
    given: HashMap<ColId, Arc<Vec<u32>>>,
    /// Their bytes, reserved while they are held.
    _held: Charge,
}

impl Left {
    /// How many there are.
    pub(in crate::preview::general) fn len(&self) -> usize {
        self.set.len()
    }

    /// Whether each row of the table is one of them.
    pub(in crate::preview::general) fn mask(&self) -> Vec<bool> {
        let set = &self.set;
        let mut all = vec![false; set.rows()];
        let fill = |from: usize, part: &mut [bool]| {
            set.fill(from, part);
        };
        if scan::pool::parts(&mut all, 1, fill).is_none() {
            set.fill(0, &mut all);
        }
        all
    }
}

/// The groups that some rows make: how many, their codes one group after the other, their numbers and that of each row.
struct Grouped {
    len: usize,
    codes: Vec<u32>,
    by: Arc<Numbered>,
    ids: Arc<Vec<u32>>,
    _held: Charge,
}

/// The combinations that some rows have, and the one of each row.
type CombosOfRows = (Combos, Arc<Vec<u32>>);

/// Columns whose codes a few rows hold, about.
const COLUMNS: usize = 6;

/// Bytes of the rows `set` and of the codes read there, about.
fn bytes_of(set: &scan::RowSet) -> usize {
    let codes = set.len().saturating_mul(4).saturating_mul(COLUMNS);
    set.bytes().saturating_add(codes)
}

/// Codes looked up by one task: each reads a row somewhere in a dimension.
const LOOKED_UP: Seam = Seam::new("fewrows::LOOKED_UP", 1 << 12);

/// Codes copied by one task.
const SHARED: Seam = Seam::new("fewrows::SHARED", 1 << 16);

/// The groups of some rows, for the evaluation of their grouping alone.
#[derive(Default)]
pub(in crate::preview::general) struct Led {
    /// `None`: no groups are known, but the grouping is of the first values already: it is not cut again.
    key: Option<ListKey>,
    width: usize,
    codes: Arc<Vec<u32>>,
    len: usize,
    by: Option<Arc<Numbered>>,
    each: Arc<Vec<u32>>,
    _held: Charge,
}

impl Engine<'_, '_> {
    /// The rows of `t` that `fc` leaves, those alone whose code of the column `c` is one of `codes`
    /// when it is given; `None`: they are not found by one scan.
    pub(in crate::preview::general) fn rows_left(
        &mut self,
        t: TabId,
        fc: &FCtx,
        only: Option<(ColId, &[u32])>,
    ) -> Result<Option<Left>, Fail> {
        let n = self.rows(t)?;
        let bytes = n / 4;
        let Some(_noted) = self.room_for(&|| format!("which of {n} rows are read"), bytes) else {
            return Ok(None);
        };
        let own = self.pred(fc, t)?;
        // (no row is left out: no scan is there to note which are)
        let every = own.is_none() && only.is_none();
        let mut p = own.unwrap_or_else(|| PredSet::all(n));
        if let Some((c, codes)) = only {
            let Some(l) = self.group_lut(fc, t, c)? else {
                return Ok(None);
            };
            let mut asked = vec![false; l.card];
            for code in codes {
                if let Some(a) = asked.get_mut(*code as usize) {
                    *a = true;
                }
            }
            let allowed = match l.map.as_deref() {
                None => asked,
                Some(map) => scan::pool::table(map.len(), |k| {
                    let code = map.get(k).copied().unwrap_or(0);
                    asked.get(code as usize).copied().unwrap_or(false)
                }),
            };
            p.narrow_same(self.col(l.col)?, allowed);
        }
        let set = match every {
            true => Some(scan::RowSet::all(n)),
            false => {
                let found = Arc::new(scan::Found::new(n));
                p.kept = None;
                p.found = Some(Arc::clone(&found));
                self.selected(n, Some(&p))?;
                self.trace_scanned(n);
                found.set()
            }
        };
        let Some(set) = set else {
            return Ok(None);
        };
        let Some(_held) = self.room_for(&|| "the codes of a few rows".into(), bytes_of(&set)) else {
            return Ok(None);
        };
        Ok(Some(Left {
            table: t,
            set,
            codes: HashMap::new(),
            given: HashMap::new(),
            _held,
        }))
    }

    /// Those of `rows` whose code of the column `c` is one of `codes`.
    pub(in crate::preview::general) fn rows_of_codes(
        &mut self,
        rows: &mut Left,
        fc: &FCtx,
        c: ColId,
        codes: &[u32],
    ) -> Result<Option<Left>, Fail> {
        let Some(own) = self.codes_left(rows, fc, c)? else {
            return Ok(None);
        };
        let mut asked = vec![false; self.col(c)?.values.len()];
        for code in codes {
            if let Some(a) = asked.get_mut(*code as usize) {
                *a = true;
            }
        }
        let keep = |code: &u32| asked.get(*code as usize).copied().unwrap_or(false);
        let some = |all: &Arc<Vec<u32>>| -> Result<Arc<Vec<u32>>, Fail> {
            let parts: Vec<_> = all.chunks(SHARED.get()).zip(own.chunks(SHARED.get())).collect();
            let of = |p: usize| -> Vec<u32> {
                let (all, own) = parts.get(p).copied().unwrap_or((&[], &[]));
                let kept = all.iter().zip(own).filter(|(_, code)| keep(code));
                kept.map(|(x, _)| *x).collect()
            };
            match scan::pool::map(parts.len(), of) {
                Some(all) => Ok(Arc::new(scan::pool::joined(all))),
                None => internal(),
            }
        };
        let of = |all: &HashMap<ColId, Arc<Vec<u32>>>| -> Result<HashMap<ColId, Arc<Vec<u32>>>, Fail> {
            all.iter().map(|(c, all)| Ok((*c, some(all)?))).collect()
        };
        let set = rows.set.among(|i| own.get(i).is_some_and(keep));
        let (codes, given) = (of(&rows.codes)?, of(&rows.given)?);
        let Some(_held) = self.room_for(&|| "the codes of a few rows".into(), bytes_of(&set)) else {
            return Ok(None);
        };
        Ok(Some(Left {
            table: rows.table,
            set,
            codes,
            given,
            _held,
        }))
    }

    /// The code of the column `c`, which the rows' table reaches by one many-to-one path in `fc`, in each of
    /// `rows`. `None`: another column.
    pub(in crate::preview::general) fn codes_left(
        &mut self,
        rows: &mut Left,
        fc: &FCtx,
        c: ColId,
    ) -> Result<Option<Arc<Vec<u32>>>, Fail> {
        if let Some(codes) = rows.given.get(&c) {
            return Ok(Some(Arc::clone(codes)));
        }
        let of = self.col_table(c)?;
        if !self.reach(fc, rows.table)?.get(of).copied().unwrap_or(false) {
            return Ok(None);
        }
        let Some(l) = self.lut_unmade(fc, rows.table, c)? else {
            return Ok(None);
        };
        let own = self.own_codes(rows, l.col)?;
        self.tick(own.len())?;
        let codes = match &l.map {
            None => own,
            Some(map) => {
                // (as many rows as codes to map: all of them are)
                if own.len() >= map.len() {
                    l.make();
                }
                let parts: Vec<&[u32]> = own.chunks(LOOKED_UP.get()).collect();
                let of = |p: usize| -> Vec<u32> {
                    let part = parts.get(p).copied().unwrap_or(&[]);
                    part.iter().map(|code| map.at(*code)).collect()
                };
                let Some(all) = scan::pool::map(parts.len(), of) else {
                    return internal();
                };
                Arc::new(scan::pool::joined(all))
            }
        };
        rows.given.insert(c, Arc::clone(&codes));
        Ok(Some(codes))
    }

    /// Those of `rows` that `keep` keeps, told their place among them, nothing of them being read; `None`: there is no room for them.
    pub(in crate::preview::general) fn left_among(
        &mut self,
        rows: &Left,
        keep: impl FnMut(usize) -> bool,
    ) -> Option<Left> {
        let set = rows.set.among(keep);
        let _held = self.room_for(&|| "the codes of a few rows".into(), bytes_of(&set))?;
        Some(Left {
            table: rows.table,
            set,
            codes: HashMap::new(),
            given: HashMap::new(),
            _held,
        })
    }

    /// The codes of `c`, a column of the rows' own table.
    pub(in crate::preview::general) fn own_codes(
        &mut self,
        rows: &mut Left,
        c: ColId,
    ) -> Result<Arc<Vec<u32>>, Fail> {
        if let Some(codes) = rows.codes.get(&c) {
            return Ok(Arc::clone(codes));
        }
        let d = self.col(c)?;
        let codes = rows.set.codes_of(d.codes.col());
        let codes = Arc::new(codes.ok_or_else(|| Fail::Unsupported("a storage scan failed".into()))?);
        rows.codes.insert(c, Arc::clone(&codes));
        Ok(codes)
    }

    /// The groups of `rows` by the columns that `through` leads to, `width` of them. `None`: a row leads to several values of one, or there is
    /// no room for them.
    fn groups_of_left(
        &mut self,
        rows: &mut Left,
        fc: &FCtx,
        through: &Through,
        width: usize,
    ) -> Result<Option<Grouped>, Fail> {
        let count = rows.len();
        // (its codes, its number and its combination, twice while they are sorted)
        let bytes = count.saturating_mul(width.saturating_mul(8).saturating_add(48));
        let Some(_held) = self.room_for(&|| format!("the groups of {count} rows"), bytes) else {
            return Ok(None);
        };
        if !through.fanned.is_empty() || through.keys.len() != width {
            return Ok(None);
        }
        let mut held: Vec<(Arc<Vec<u32>>, usize)> = Vec::with_capacity(width);
        for (g, l) in &through.keys {
            match self.codes_left(rows, fc, *g)? {
                Some(codes) => held.push((codes, l.card)),
                None => return Ok(None),
            }
        }
        let columns: Vec<(&[u32], usize)> = held.iter().map(|(c, card)| (c.as_slice(), *card)).collect();
        let Some((by, ids)) = numbered_rows(&columns, count)? else {
            return Ok(None);
        };
        // a row of each group, whose codes are the group's
        let len = by.groups();
        let mut row_of = vec![0u32; len];
        for (row, g) in (0u32..).zip(&ids) {
            if let Some(r) = row_of.get_mut(*g as usize) {
                *r = row;
            }
        }
        let mut codes = vec![0u32; len.saturating_mul(width)];
        for (out, row) in codes.chunks_mut(width.max(1)).zip(&row_of) {
            for (slot, (of, _)) in out.iter_mut().zip(&columns) {
                *slot = of.get(*row as usize).copied().unwrap_or(0);
            }
        }
        Ok(Some(Grouped {
            len,
            codes,
            by: Arc::new(by),
            ids: Arc::new(ids),
            _held,
        }))
    }

    /// The combinations of `groups` that `rows`, some of those that `fc` leaves of their table, have. `None`: as [`Engine::groups_of_left`]
    /// says it.
    pub(in crate::preview::general) fn combos_of_rows(
        &mut self,
        rows: &mut Left,
        fc: &FCtx,
        groups: &[ColId],
    ) -> Result<Option<Combos>, Fail> {
        Ok(self.combos_and_ids(rows, fc, groups)?.map(|(combos, _)| combos))
    }

    /// [`Engine::combos_of_rows`], with the one of each row.
    pub(in crate::preview::general) fn combos_and_ids(
        &mut self,
        rows: &mut Left,
        fc: &FCtx,
        groups: &[ColId],
    ) -> Result<Option<CombosOfRows>, Fail> {
        let through = self.read_unmade(fc, rows.table, groups)?;
        let Some(made) = self.groups_of_left(rows, fc, &through, groups.len())? else {
            return Ok(None);
        };
        let width = groups.len();
        let at = |i: usize, out: &mut [u32]| {
            let from = i.saturating_mul(width);
            for (o, code) in out.iter_mut().zip(made.codes.iter().skip(from)) {
                *o = *code;
            }
        };
        let combos = Combos::filled(width, made.len, at);
        Ok(Some((combos, made.ids)))
    }

    /// Makes ready what the grouping of `rows`, those `fc` leaves of their table, by `groups` reads: its
    /// groups, for [`Engine::led_combos`], and the aggregations `aggs` of the table's columns. `false`: the
    /// grouping is to be made its own way.
    pub(in crate::preview::general) fn lead(
        &mut self,
        rows: &mut Left,
        fc: &FCtx,
        groups: &[ColId],
        aggs: &[(Agg, ColId)],
    ) -> Result<bool, Fail> {
        let t = rows.table;
        let through = self.read_unmade(fc, t, groups)?;
        let Some(made) = self.groups_of_left(rows, fc, &through, groups.len())? else {
            return Ok(false);
        };
        let (len, width) = (made.len, groups.len());
        let (codes, by, ids, held_bytes) = (made.codes, made.by, made.ids, made._held);
        let base = through.base.filters;
        let mut fps = Vec::with_capacity(base.len());
        for f in &base {
            fps.push(self.filter_fp(f)?);
        }
        fps.sort_unstable();
        let rels = rel_key(fc);
        for (agg, c) in aggs {
            let state = agg.state();
            let key = EntryKey {
                agg: state_of(state, true, !base.is_empty()),
                col: *c,
                groups: groups.to_vec(),
                base: fps.clone(),
                rels: rels.clone(),
                wanted: self.wanted_fps(&through.keys),
                terms: Vec::new(),
            };
            if self.store_mut()?.entries.contains_key(&key) {
                continue;
            }
            let Some(acc) = self.acc_left(rows, (state, *c), &ids, len)? else {
                continue;
            };
            let e = Entry {
                cards: vec![len],
                by: Some(Arc::clone(&by)),
                acc,
            };
            let bytes = entry_bytes(&e);
            if self.keep_soft_result(&|| "a grouped scan's result".into(), bytes) {
                self.store_mut()?.keep_entry(key, Arc::new(e), bytes);
            }
        }
        let key = self.list_key(Of::Rows(t), fc, groups)?;
        self.led = Some(Led {
            key: Some(key),
            width,
            codes: Arc::new(codes),
            len,
            by: Some(by),
            each: Arc::new((0..u32::try_from(len).unwrap_or(u32::MAX)).collect()),
            _held: held_bytes,
        });
        #[cfg(test)]
        LED.with(|n| n.set(n.get().saturating_add(1)));
        Ok(true)
    }

    /// The combinations [`Engine::lead`] made ready, when `groups` are asked for under the filters of `fc` for
    /// values that need a row of `behind`.
    pub(in crate::preview::general) fn led_combos(
        &mut self,
        fc: &FCtx,
        groups: &[ColId],
        behind: &[TabId],
    ) -> Result<Option<Combos>, Fail> {
        let (Some(_), [t]) = (&self.led, behind) else {
            return Ok(None);
        };
        let key = self.list_key(Of::Rows(*t), fc, groups)?;
        let led = self.led.as_ref().filter(|l| l.key.as_ref() == Some(&key));
        Ok(led.and_then(|l| {
            let numbers = (Arc::clone(l.by.as_ref()?), Arc::clone(&l.each));
            Some(Combos::shared(l.width, l.len, &l.codes, numbers))
        }))
    }

    /// The states of `agg(c)` in the `groups` groups that `ids` gives each of `rows`; `None`: a scan is to
    /// make them.
    fn acc_left(
        &mut self,
        rows: &mut Left,
        (agg, c): (Agg, ColId),
        ids: &Arc<Vec<u32>>,
        groups: usize,
    ) -> Result<Option<Acc>, Fail> {
        let d = self.col(c)?;
        let codes = self.own_codes(rows, c)?;
        let n = codes.len();
        let sums = matches!(agg, Agg::Sum | Agg::Avg);
        let exact = !sums || self.adds_up(c, &d)?;
        match agg {
            Agg::CountRows | Agg::Count | Agg::CountBlank | Agg::Distinct | Agg::DistinctNoBlank => {}
            Agg::Sum | Agg::Avg | Agg::Min | Agg::Max => {}
            _ => return Ok(None),
        }
        let key_part = |codes| scan::KeyPart {
            codes: scan::Col::Plain(codes),
            lut: None,
            card: groups,
        };
        if !exact {
            return self.reals_left(&d, &codes, key_part(ids));
        }
        if matches!(agg, Agg::Min | Agg::Max) {
            // the ranks of the values these rows hold among them, each by its place there (0: a blank)
            let mut held = codes.to_vec();
            scan::pool::sort(&mut held);
            held.dedup();
            held.retain(|code| *code != 0);
            let at = |code: u32| held.binary_search(&code).map_or(0, |i| i.saturating_add(1));
            let order = self.codes_in_order(&d, &held);
            let mut ranks = vec![0u32; held.len().saturating_add(1)];
            for (rank, code) in (0u32..).zip(&order) {
                if let Some(r) = ranks.get_mut(at(*code)) {
                    *r = rank;
                }
            }
            let place = |i: usize| u32::try_from(codes.get(i).map_or(0, |code| at(*code))).unwrap_or(0);
            let places: Vec<u32> = scan::pool::table(n, place);
            let Some(key) = scan::Key::new(vec![key_part(ids)]) else {
                return Ok(None);
            };
            let (sel, values) = (scan::Selection::all(n), scan::Col::Plain(&places));
            let make = |len| scan::Ranks::new(len, &ranks);
            let r = scan::scan_groups(&sel, &key, Some(values), 9, make);
            return Ok(r.map(|r| Acc::Ranks {
                min: r.min,
                max: r.max,
                seen: r.seen,
                order: Some(Arc::new(order)),
            }));
        }
        let few = FewCodes {
            keys: vec![Arc::clone(ids)],
            values: Arc::clone(&codes),
        };
        // (its column is not read: `few` has its codes)
        let own = Lut {
            col: c,
            map: None,
            card: groups,
            ids: None,
            fp: 1,
            one_each: Default::default(),
        };
        let keys = [(c, Arc::new(own))];
        let e = self.scan_entry_of(agg, c, &d, n, &PredSet::all(n), &keys, None, Some(few))?;
        Ok(e.map(|e| e.acc))
    }

    /// The sums of a column of doubles of codes `codes` by the groups of `key`: each row's number is read, not
    /// that of each value of the column.
    fn reals_left(
        &mut self,
        d: &ColData,
        codes: &[u32],
        key: scan::KeyPart<'_>,
    ) -> Result<Option<Acc>, Fail> {
        let n = codes.len();
        if !d.values.ready() {
            return Ok(None);
        }
        let number = |i: usize| {
            let code = codes.get(i).copied().unwrap_or(0);
            d.values.with(code as usize, as_num)
        };
        let numbers: Vec<Option<f64>> = scan::pool::table(n, number);
        let Some(grid) = scan::RealValues::grid(&numbers, n) else {
            return Ok(None);
        };
        let values = scan::RealValues::of_codes(grid, &numbers);
        let each: Vec<u32> = (0..u32::try_from(n).unwrap_or(u32::MAX)).collect();
        let Some(key) = scan::Key::new(vec![key]) else {
            return Ok(None);
        };
        let (sel, column) = (scan::Selection::all(n), scan::Col::Plain(&each));
        let sums = scan::real_sums(&sel, &key, column, &values, usize::MAX, None);
        Ok(sums.map(|sums| Acc::Real(grid, sums)))
    }
}

/// [`Numbered::of_list`] of the `count` rows of `columns`. When the codes they hold make fewer combinations than
/// there are rows (a member a sixth of the facts are of), one row of each is numbered, and no row is sorted.
fn numbered_rows(columns: &[(&[u32], usize)], count: usize) -> Result<Option<(Numbered, Vec<u32>)>, Fail> {
    const NONE: u32 = u32::MAX;
    let mut places: Vec<(Vec<u32>, usize)> = Vec::with_capacity(columns.len());
    let mut most = 1usize;
    for (codes, card) in columns {
        if *card > count {
            return Numbered::of_list(columns, count);
        }
        let mut place = vec![NONE; *card];
        let mut met = 0u32;
        for code in *codes {
            if let Some(p) = place.get_mut(*code as usize)
                && *p == NONE
            {
                (*p, met) = (met, met.saturating_add(1));
            }
        }
        most = most.saturating_mul(met as usize);
        if most.saturating_mul(2) > count {
            return Numbered::of_list(columns, count);
        }
        places.push((place, met as usize));
    }
    let slots: Vec<u32> = scan::pool::table(count, |row| {
        let slot = columns
            .iter()
            .zip(&places)
            .fold(0usize, |slot, ((codes, _), (place, met))| {
                let code = codes.get(row).copied().unwrap_or(0) as usize;
                let own = place.get(code).copied().unwrap_or(0) as usize;
                slot.saturating_mul(*met).saturating_add(own)
            });
        u32::try_from(slot).unwrap_or(NONE)
    });
    let mut row_of = vec![NONE; most];
    for (row, slot) in (0u32..).zip(&slots) {
        if let Some(r) = row_of.get_mut(*slot as usize)
            && *r == NONE
        {
            *r = row;
        }
    }
    let rows: Vec<u32> = row_of.iter().copied().filter(|r| *r != NONE).collect();
    let of = |codes: &[u32]| -> Vec<u32> {
        let code = |r: &u32| codes.get(*r as usize).copied().unwrap_or(0);
        rows.iter().map(code).collect()
    };
    let some: Vec<(Vec<u32>, usize)> = columns.iter().map(|(c, card)| (of(c), *card)).collect();
    let some: Vec<(&[u32], usize)> = some.iter().map(|(c, card)| (c.as_slice(), *card)).collect();
    let Some((by, own)) = Numbered::of_list(&some, rows.len())? else {
        return Ok(None);
    };
    let mut own = own.into_iter();
    for r in row_of.iter_mut().filter(|r| **r != NONE) {
        *r = own.next().unwrap_or(0);
    }
    let group = |row: usize| slots.get(row).and_then(|s| row_of.get(*s as usize)).copied();
    let ids = scan::pool::table(count, |row| group(row).unwrap_or(0));
    Ok(Some((by, ids)))
}

#[cfg(test)]
thread_local! {
    /// How many groupings were made ready on this thread.
    pub(in crate::preview) static LED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
