//! The rows of a table by the values of a column, for a `LOOKUPVALUE` asked again and again
//! (`docs/dev/engine.md`, "Relationships and big dimensions"): the first call reads the table, as the reference does
//! for each;
//! from the second on, a search column's rows are listed by value, and a call reads only those of the
//! value it looks for.
//! Role: index column (fast-path)
//!
//! Which values are the same is what the call says: as `==` compares them, or, for a constant, as the
//! column stores its texts. Each has a key ([`V::equal_key`], [`V::stored_key`]) whose equality is that
//! comparison for texts, and for numbers a double holds apart; every other case (a text looked for among
//! numbers, which is an error, NaN, whole numbers past 2^53) is left to the reading of the table.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bicraft_dax::Span;
use bicraft_dax::ast::Expr;
use bicraft_vertipaq::CellValue;

use super::super::Fail;
use super::super::store::{ColData, Key};
use super::{ColId, Dir, Engine, FCtx, TabId, V, mem};

/// The filter argument that is what `LOOKUPVALUE` takes away: a name nobody can write.
pub(super) const LOOKED_UP: &str = "LOOKUPVALUE OF";

/// Rows from which a table's columns are indexed.
const MIN_ROWS: usize = 64;

/// Numbers below this magnitude are apart when their doubles are.
const EXACT: f64 = 9_007_199_254_740_992.0;

/// A column a call searched: once so far, or its rows by value (`None`: not a column that can be).
pub(super) enum Searched {
    Once,
    Rows(Option<Arc<ByValue>>),
}

/// The rows of a column by value.
pub(super) struct ByValue {
    texts: bool,
    /// The number of each value from 1 on, 0 being the blank's; values of one key share it.
    of_key: HashMap<Key, u32>,
    /// The number of each code's value.
    of_code: Vec<u32>,
    /// Where each value's rows start in `rows`, and their end.
    starts: Vec<u32>,
    rows: Vec<u32>,
    _held: mem::Charge,
}

impl ByValue {
    /// The rows of the value `at`.
    fn rows(&self, at: u32) -> &[u32] {
        let at = at as usize;
        match (self.starts.get(at), self.starts.get(at.saturating_add(1))) {
            (Some(from), Some(to)) => self.rows.get(*from as usize..*to as usize).unwrap_or(&[]),
            _ => &[],
        }
    }
}

/// Whether two numbers near `v` are apart when their doubles are, and `v` is one (or a date).
fn is_exact(v: &V) -> bool {
    match v {
        V::Num(x) | V::Date(x) => x.abs() < EXACT,
        V::Whole(n) => (*n as f64).abs() < EXACT,
        // (ten-thousandths: the double of an amount is that of a quotient)
        V::Cur(n) => n.unsigned_abs() < 1 << 50,
        V::Large(_) | V::Blank | V::Text(_) | V::Bool(_) => false,
    }
}

/// Whether the values of `d` are numbers (or dates) apart when their doubles are, blanks aside.
fn exact_numbers(d: &ColData) -> bool {
    let ok = |v: &CellValue| matches!(v, CellValue::Null) || is_exact(&V::of_cell(v));
    d.values.each(ok).into_iter().all(|x| x)
}

/// The code of `LOOKUPVALUE`'s result for each code of a key, by `==`: what each key's value finds.
type Found = Option<Arc<Vec<u32>>>;

/// The columns of a `LOOKUPVALUE`: the key looked for, the one searched, the result's.
pub(super) type Looked = (ColId, ColId, ColId);

impl Engine<'_, '_> {
    /// The columns `cols` without what filters them, as an argument of `CALCULATE`.
    pub(super) fn freed(&self, cols: &HashSet<ColId>, span: Span) -> Expr {
        let mut cols: Vec<ColId> = cols.iter().copied().collect();
        cols.sort_unstable();
        let named = cols.into_iter().filter_map(|c| {
            let info = self.cols.get(c)?;
            Some(Some(Expr::Column {
                table: Some(self.tabs.get(info.table)?.name.clone()),
                name: info.name.clone(),
                variation: None,
                table_span: None,
                span,
            }))
        });
        Expr::Call {
            name: "REMOVEFILTERS".to_string(),
            name_span: span,
            args: named.collect(),
            span,
        }
    }

    /// What `LOOKUPVALUE` takes away from the filters, the rows around among them, before it reads the table `t`: as `ALL(t)`,
    /// those of `t` and of the tables it leads to in `fc`, one argument of `CALCULATE` for each. A filter on another table still
    /// reaches `t` by a relationship that filters both ways (<https://learn.microsoft.com/dax/lookupvalue-function-dax>).
    /// Empty where none can: every row is read then.
    pub(super) fn lookup_removes(&self, fc: &FCtx, t: TabId, span: Span) -> Vec<Expr> {
        let own: Vec<TabId> = self.expanded_in(fc, t).into_iter().map(|(x, _)| x).collect();
        let reached = self.rels.iter().enumerate().any(|(i, r)| {
            let (from, to) = (own.contains(&r.from_t), own.contains(&r.to_t));
            let (active, dir) = self.rel_state(fc, i);
            active && dir != Dir::None && ((from && !to) || (to && !from && dir == Dir::Both))
        });
        if !reached {
            return Vec::new();
        }
        let freed = |t: &TabId| self.freed(&self.value_cols(*t).into_iter().collect(), span);
        own.iter().map(freed).collect()
    }

    /// The same as one argument, where a `CALCULATE` that is not known yet may turn relationships: they are looked at when it
    /// is computed ([`Engine::lookup_cols`]). `None`: `t` has none.
    pub(super) fn lookup_removes_later(&self, t: TabId, span: Span) -> Option<Expr> {
        let related = self.rels.iter().any(|r| r.from_t == t || r.to_t == t);
        let table = Expr::Name {
            name: self.tabs.get(t).filter(|_| related)?.name.clone(),
            quoted: true,
            span,
        };
        Some(Expr::Call {
            name: LOOKED_UP.to_string(),
            name_span: span,
            args: vec![Some(table)],
            span,
        })
    }

    /// The columns whose filters `LOOKUPVALUE` takes away: those of `t` and of the tables it leads to in `fc`.
    pub(super) fn lookup_cols(&self, fc: &FCtx, t: TabId) -> HashSet<ColId> {
        let own = self.expanded_in(fc, t);
        own.iter().flat_map(|(x, _)| self.value_cols(*x)).collect()
    }

    /// The columns whose filters reach the rows of `t` by the relationships as `fc` has them: its own, those of the tables it leads to, and those of the tables on the
    /// other side of a relationship that filters both ways or is many to many, however far
    /// (<https://learn.microsoft.com/dax/allcrossfiltered-function-dax>, its example).
    pub(super) fn reaching_cols(&self, fc: &FCtx, t: TabId) -> HashSet<ColId> {
        let mut from: Vec<TabId> = self.expanded_in(fc, t).into_iter().map(|(x, _)| x).collect();
        let mut at = 0usize;
        while let Some(x) = from.get(at).copied() {
            at = at.saturating_add(1);
            for (i, r) in self.rels.iter().enumerate() {
                let (active, dir) = self.rel_state(fc, i);
                if !active || dir == Dir::None {
                    continue;
                }
                let other = match (r.from_t == x, r.to_t == x && dir == Dir::Both) {
                    (true, _) => r.to_t,
                    (_, true) => r.from_t,
                    _ => continue,
                };
                if !from.contains(&other) {
                    from.push(other);
                }
            }
        }
        from.iter().flat_map(|x| self.table_cols(*x)).collect()
    }

    /// The code of `LOOKUPVALUE(result, search, key)` for each code of the column `key` (0: blank, or not
    /// found), computed once per query; `None`: a value finds several, or a comparison the keys do not
    /// settle.
    pub(super) fn looked_up_all(&mut self, of: Looked) -> Result<Found, Fail> {
        if self.store.is_none() {
            return Ok(None);
        }
        if let Some(known) = self.looked.get(&of) {
            return Ok(known.clone());
        }
        let found = self.look_all_up(of)?.map(Arc::new);
        self.looked.insert(of, found.clone());
        Ok(found)
    }

    fn look_all_up(&mut self, (key, search, result): Looked) -> Result<Option<Vec<u32>>, Fail> {
        let (key, search, result) = (self.col_values(key)?, self.col_values(search)?, self.col(result)?);
        // the number each value has: its code in the search column, or that of the first equal to it
        let same: Option<Arc<Vec<u32>>>;
        let there: Arc<Vec<u32>>;
        if key.values.texts() && search.values.texts() {
            let (Some(found), Some(first)) = (
                self.equal_texts(&key, &search)?,
                self.equal_texts(&search, &search)?,
            ) else {
                return Ok(None);
            };
            (there, same) = (found, Some(first));
        } else if exact_numbers(&key) && exact_numbers(&search) {
            same = None;
            there = self.rel_map_of(&key, &search)?.map;
        } else {
            return Ok(None);
        }
        // what the rows of each number give: nothing yet, one result, or several
        const SEVERAL: u32 = super::NONE - 1;
        let rows = search.codes.len();
        self.tick_scan(rows)?;
        let mut given = vec![super::NONE; search.values.len()];
        for (code, found) in search.codes.iter().zip(result.codes.iter()) {
            let at = match &same {
                Some(_) if *code == 0 => 0,
                Some(same) => same.get(*code as usize).copied().unwrap_or(super::NONE),
                None => *code,
            };
            if let Some(slot) = given.get_mut(at as usize)
                && *slot != *found
            {
                *slot = if *slot == super::NONE { *found } else { SEVERAL };
            }
        }
        let given = |at: u32| given.get(at as usize).copied().unwrap_or(super::NONE);
        let mut out: Vec<u32> = there.iter().map(|at| given(*at)).collect();
        // (a blank finds the rows without a value)
        if let Some(blank) = out.first_mut() {
            *blank = given(0);
        }
        if out.contains(&SEVERAL) {
            return Ok(None);
        }
        for code in &mut out {
            if *code == super::NONE {
                *code = 0;
            }
        }
        Ok(Some(out))
    }

    /// The key a value has among those of a column, compared as a column `stored` its texts or by `==`.
    fn searched_key(&self, v: &V, stored: bool) -> Option<Key> {
        match stored {
            true => v.stored_key(&self.text_keys()),
            false => v.equal_key(),
        }
    }

    /// The rows of `t` where each column of `search` holds its value (a constant when `true` stands beside
    /// it), ascending; `None`: the table is to be read.
    pub(super) fn looked_up(
        &mut self,
        t: TabId,
        search: &[(ColId, V, bool)],
    ) -> Result<Option<Vec<u32>>, Fail> {
        if self.store.is_none() || search.is_empty() || self.rows(t)? < MIN_ROWS {
            return Ok(None);
        }
        // (every column is known to be searched, whatever the first is)
        let asked = search.iter().map(|(c, _, stored)| self.by_value(*c, *stored));
        let lists = asked.collect::<Result<Vec<_>, Fail>>()?;
        let Some(lists) = lists.into_iter().collect::<Option<Vec<_>>>() else {
            return Ok(None);
        };
        let mut parts = Vec::with_capacity(search.len());
        for ((c, v, stored), by) in search.iter().zip(lists) {
            let fits = match v {
                V::Blank => true,
                V::Text(_) => by.texts,
                _ => !by.texts && is_exact(v),
            };
            if !fits {
                return Ok(None);
            }
            let at = match self.searched_key(v, *stored) {
                None => Some(0),
                Some(k) => by.of_key.get(&k).copied(),
            };
            let Some(at) = at else {
                return Ok(Some(Vec::new()));
            };
            parts.push((self.col(*c)?, by, at));
        }
        // the column whose value has the fewest rows gives them, the others are looked at there
        parts.sort_by_key(|(_, by, at)| by.rows(*at).len());
        let Some(((_, by, at), others)) = parts.split_first() else {
            return Ok(None);
        };
        let rows = by.rows(*at);
        self.tick(rows.len().saturating_mul(search.len()).saturating_add(1))?;
        let holds = |row: &u32| {
            others.iter().all(|(d, by, at)| {
                let code = d.codes.get(*row as usize).unwrap_or(0);
                by.of_code.get(code as usize) == Some(at)
            })
        };
        Ok(Some(rows.iter().copied().filter(holds).collect()))
    }

    /// The rows of column `c` by value, from the second time they are asked for.
    fn by_value(&mut self, c: ColId, stored: bool) -> Result<Option<Arc<ByValue>>, Fail> {
        match self.searched.get(&(c, stored)) {
            None => {
                self.searched.insert((c, stored), Searched::Once);
                return Ok(None);
            }
            Some(Searched::Rows(by)) => return Ok(by.clone()),
            Some(Searched::Once) => {}
        }
        let d = self.col_values(c)?;
        let by = self.index_rows(&d, stored)?.map(Arc::new);
        self.searched.insert((c, stored), Searched::Rows(by.clone()));
        Ok(by)
    }

    fn index_rows(&mut self, d: &Arc<ColData>, stored: bool) -> Result<Option<ByValue>, Fail> {
        let (n, cells) = (d.codes.len(), d.values.len());
        if u32::try_from(n).is_err() || cells < 2 {
            return Ok(None);
        }
        // (the keys as in a value index, a number for each code, then the rows and their starts)
        let bytes = super::super::memory::index_bytes(cells, d.values.texts())
            .saturating_add(cells.saturating_mul(8))
            .saturating_add(n.saturating_mul(4));
        let held = self.charge_bytes(&|| "a column's rows by value".into(), bytes)?;
        self.tick(n.saturating_add(cells))?;
        let mut texts = None;
        let mut of_key: HashMap<Key, u32> = HashMap::with_capacity(cells);
        let mut of_code = vec![0u32; cells];
        for (code, number) in (0u32..).zip(&mut of_code).skip(1) {
            let v = V::of_code(&d.values, code);
            if v.is_blank() {
                continue;
            }
            let text = matches!(v, V::Text(_));
            if *texts.get_or_insert(text) != text || !(text || is_exact(&v)) {
                return Ok(None);
            }
            let Some(key) = self.searched_key(&v, stored) else {
                return Ok(None);
            };
            let next = (of_key.len() as u32).saturating_add(1);
            *number = *of_key.entry(key).or_insert(next);
        }
        let number = |code: u32| of_code.get(code as usize).copied().unwrap_or(0) as usize;
        let mut starts = vec![0u32; of_key.len().saturating_add(2)];
        for code in d.codes.iter() {
            if let Some(s) = starts.get_mut(number(*code).saturating_add(1)) {
                *s = s.saturating_add(1);
            }
        }
        let mut sum = 0u32;
        for s in &mut starts {
            sum = sum.saturating_add(*s);
            *s = sum;
        }
        let mut next = starts.clone();
        let mut rows = vec![0u32; n];
        for (row, code) in (0u32..).zip(d.codes.iter()) {
            if let Some(at) = next.get_mut(number(*code)) {
                if let Some(to) = rows.get_mut(*at as usize) {
                    *to = row;
                }
                *at = at.saturating_add(1);
            }
        }
        Ok(Some(ByValue {
            texts: texts == Some(true),
            of_key,
            of_code,
            starts,
            rows,
            _held: held,
        }))
    }
}

#[cfg(test)]
thread_local! {
    /// Tables read whole for a `LOOKUPVALUE`, and filters of `TREATAS` matched by codes (tests).
    static MADE: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// Counts a table read whole (`true`) or a filter matched by codes.
#[cfg(test)]
pub(super) fn count(read: bool) {
    MADE.with(|m| {
        let (reads, filters) = m.get();
        m.set((reads + usize::from(read), filters + usize::from(!read)));
    });
}

#[cfg(test)]
pub(super) fn made() -> (usize, usize) {
    MADE.with(std::cell::Cell::take)
}
