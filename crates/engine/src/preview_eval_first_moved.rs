//! The combinations of a visual whose values read other days than those of their cell ([`super`], G1176): last year's sales
//! of a day, a client and a contract are there where the day has no row of its own. The rows of the facts are listed once with
//! the day of each, then given to every member of the days' table whose values read that day.
//!
//! Role: list visual row (fast-path)
//!
//! - The columns of the days' table come from its members, the others from the rows: a row of day `d` is a combination of each
//!   member whose cell shows `d` or is shifted to it ([`Shift`]).
//! - Only where the days are one table of the grouping, each with a date of its own, and where no filter of the visual is on what a
//!   `CALCULATE` replaces: the rows are those of the cells then. A filter of another table that reaches the days is to be one of each
//!   value's too.
//! - A condition on a column of the facts that is shown (`Sales[Channel] = "Web"`) gives its value to each of the few values of that
//!   column: the rows are listed without it, and each combination is made for all of them, or for those that some row of the facts has
//!   beside the other columns of theirs that are shown.

use std::sync::Arc;

use bicraft_dax::ast::Expr;

use super::super::super::Fail;
use super::super::held::Shift;
use super::super::{ColId, Combos, Engine, Env, FCtx, Narrowed, Scope, TabId, visible};

/// Most members of the days' table, times its rows: each member has its days found among them.
const MOST_DAYS: usize = 50_000_000;
/// Members whose days are told together, for which the question is translated once, and days held for them at most.
const AT_ONCE: (usize, usize) = (256, 4_000_000);
/// Most combinations made at once of the rows of some values: 16 bytes each while they are told apart.
const MOST_MADE: usize = crate::preview::limit(8_000_000, 35_000);

/// Most values of a column shown that a condition of a value replaces.
const MOST_SHOWN: usize = 256;

/// Most combinations of the columns of the facts that are shown, where a condition of a value replaces one of several.
const MOST_BESIDE: usize = crate::preview::limit(2_000_000, 35_000);

/// The column of the facts that conditions of the values replace.
#[derive(Clone)]
struct Shown {
    column: ColId,
    /// Its place in the grouping.
    at: usize,
    /// Those of the other columns of the facts there.
    beside: Vec<usize>,
    /// The combinations of the values of these, then of its own, that the facts have, in order.
    held: Arc<Vec<u32>>,
    /// The codes of its values that are asked for; `None`: every one.
    asked: Option<Vec<u32>>,
}

impl Shown {
    fn new(
        eng: &mut Engine<'_, '_>,
        base: &FCtx,
        groups: &[ColId],
        (facts, column): (TabId, ColId),
    ) -> Result<Option<Shown>, Fail> {
        let Some(at) = groups.iter().position(|g| *g == column) else {
            return Ok(None);
        };
        if eng.col_table(column)? != facts {
            return Ok(None);
        }
        let mut beside = Vec::new();
        for (i, g) in groups.iter().enumerate() {
            if i != at && eng.col_table(*g)? == facts {
                beside.push(i);
            }
        }
        let of: Vec<ColId> = (beside.iter().filter_map(|i| groups.get(*i).copied()))
            .chain([column])
            .collect();
        let most = match beside.is_empty() {
            true => MOST_SHOWN,
            false => MOST_BESIDE,
        };
        let cap = std::mem::replace(&mut eng.max_candidates, most);
        let held = eng.listing(true, |eng| eng.combos(base, &of, Narrowed::Own, None));
        eng.max_candidates = cap;
        let held = match held {
            Ok(held) if held.len() <= most => held,
            Err(Fail::Unsupported(r)) if r == crate::CANCELLED => return Err(Fail::Unsupported(r)),
            Err(e @ Fail::Miss(_)) => return Err(e),
            // (more of them than are made at once)
            _ => return Ok(None),
        };
        let mut all: Vec<&[u32]> = held.iter().collect();
        let own: std::collections::HashSet<u32> = all.iter().filter_map(|c| c.last().copied()).collect();
        if own.len() > MOST_SHOWN {
            return Ok(None);
        }
        all.sort_unstable();
        Ok(Some(Shown {
            column,
            at,
            beside,
            held: Arc::new(all.concat()),
            asked: None,
        }))
    }

    /// The codes of its values beside the codes `others` of the columns [`Shown::beside`].
    fn values<'s>(&'s self, others: &'s [u32]) -> impl Iterator<Item = u32> + 's {
        let width = others.len().saturating_add(1);
        let all = self.held.len() / width;
        let of = move |i: usize| {
            let from = i.saturating_mul(width);
            self.held
                .get(from..from.saturating_add(others.len()))
                .unwrap_or(&[])
        };
        // (they are in order)
        let (mut from, mut to) = (0usize, all);
        while from < to {
            let half = from.midpoint(to);
            match of(half) < others {
                true => from = half.saturating_add(1),
                false => to = half,
            }
        }
        let own = move |i: &usize| *i < all && of(*i) == others;
        let codes = (from..).take_while(own).filter_map(move |i| {
            let at = i.saturating_mul(width).saturating_add(others.len());
            self.held.get(at).copied()
        });
        codes.filter(|code| self.asked.as_ref().is_none_or(|asked| asked.contains(code)))
    }

    /// How many of its values a combination of the others has, on the whole.
    fn each(&self) -> usize {
        let width = self.beside.len().saturating_add(1);
        let (mut others, mut last) = (0usize, None);
        for combo in self.held.chunks(width) {
            let own = combo.get(..self.beside.len());
            others = others.saturating_add(usize::from(last != Some(own)));
            last = Some(own);
        }
        (self.held.len() / width).div_ceil(others.max(1)).max(1)
    }
}

/// The members of the days' table that read each day.
pub(super) struct Moved {
    facts: TabId,
    days: TabId,
    /// The column of the days' table that tells its rows apart.
    key: ColId,
    /// The places of its columns in the grouping, and its members' codes of them.
    own: Vec<usize>,
    members: Combos,
    /// For each code of the key, the days it is read for: `readers[starts[code]..starts[code + 1]]`, places of members.
    starts: Vec<usize>,
    readers: Vec<u32>,
    /// The filters of the visual but those on the days.
    base: FCtx,
    shown: Option<Shown>,
    /// What tells the filters that reach the days from another table: each value is to keep them.
    through: Vec<u64>,
}

/// The columns of the days that `shift` moves, those of the first argument of each of its functions of days.
fn moves(shift: &Shift) -> impl Iterator<Item = &Expr> {
    shift.args.iter().skip(1).filter_map(|a| match a {
        Some(Expr::Call { args, .. }) => match args.first() {
            Some(Some(days @ Expr::Column { .. })) => Some(days),
            _ => None,
        },
        _ => None,
    })
}

impl Moved {
    /// The members of the days in `base`, and the days each reads by `shifts`. `None`: the rows of `facts` do not tell the combinations of `groups` in `base`.
    pub(super) fn new(
        eng: &mut Engine<'_, '_>,
        base: &FCtx,
        groups: &[ColId],
        (facts, shifts, of_cell): (TabId, Vec<Shift>, bool),
    ) -> Result<Option<Moved>, Fail> {
        // the days: one table, one column with a value of its own on each row
        let (mut key, mut replaced) = (None, None);
        for shift in &shifts {
            for days in moves(shift) {
                let Some(c) = eng.plain_column_id(days) else {
                    return Ok(None);
                };
                // (`REMOVEFILTERS(T[c])` moves no day)
                if shift.replaced.contains(&c) {
                    continue;
                }
                if key.is_some_and(|k| k != c) {
                    return Ok(None);
                }
                key = Some(c);
            }
            let filtered = |c: &ColId| base.filters.iter().any(|f| f.cols.contains(c));
            if shift.replaced.iter().any(filtered) {
                return Ok(None);
            }
            for c in shift.replaced.iter().filter(|c| groups.contains(c)) {
                if replaced.is_some_and(|r| r != *c) {
                    return Ok(None);
                }
                replaced = Some(*c);
            }
        }
        let Some(key) = key else {
            return Ok(None);
        };
        let days = eng.col_table(key)?;
        let rows = eng.rows(days)?;
        if days == facts || eng.col(key)?.values.present() != rows {
            return Ok(None);
        }
        let shown = match replaced {
            Some(c) => match Shown::new(eng, base, groups, (facts, c))? {
                Some(shown) => Some(shown),
                None => return Ok(None),
            },
            None => None,
        };
        let reach = eng.reach(base, days)?;
        let mut through = Vec::new();
        let mut others = FCtx {
            filters: Vec::with_capacity(base.filters.len()),
            ..base.child()
        };
        for f in &base.filters {
            if f.table == days {
                continue;
            }
            if reach.get(f.table).copied().unwrap_or(true) {
                through.push(eng.filter_fp(f)?);
            }
            others.filters.push(f.clone());
        }
        let mut own = Vec::new();
        // (the rows of a member that View as hides are shown under no name, or not at all)
        let mut hidden = eng.hides_blank(facts) || eng.loses_blank(facts)?;
        for (i, g) in groups.iter().enumerate() {
            let t = eng.col_table(*g)?;
            hidden = hidden || eng.hides_blank(t) || eng.loses_blank(t)?;
            // (days that filter the members of another table through the rows: those of its own rows alone)
            if t != days && t != facts && eng.reach(base, t)?.get(days).copied().unwrap_or(true) {
                hidden = true;
            }
            if t == days {
                own.push(i);
            }
        }
        if hidden {
            return Ok(None);
        }
        // (each row has one day, and one member of each other table)
        if own.is_empty() || eng.read_from(facts, base, &[groups, &[key]].concat())?.is_none() {
            return Ok(None);
        }
        let columns: Vec<ColId> = own.iter().filter_map(|i| groups.get(*i).copied()).collect();
        let most = std::mem::replace(&mut eng.max_candidates, MOST_DAYS);
        let under = eng.listed_under(base, groups)?;
        let listed = under.as_ref().unwrap_or(base);
        let members = eng.listing(true, |eng| eng.combos(listed, &columns, Narrowed::Own, None));
        eng.max_candidates = most;
        let members = members?;
        if members.len().saturating_mul(rows) > MOST_DAYS {
            return Ok(None);
        }
        let mut moved = Moved {
            facts,
            days,
            key,
            own,
            members,
            starts: Vec::new(),
            readers: Vec::new(),
            base: others,
            shown,
            through,
        };
        Ok(moved
            .read(eng, base, (&columns, &shifts, of_cell))?
            .then_some(moved))
    }

    /// Finds the days that each member reads, its own where `of_cell`; `false`: some days are not known.
    fn read(
        &mut self,
        eng: &mut Engine<'_, '_>,
        base: &FCtx,
        (columns, shifts, of_cell): (&[ColId], &[Shift], bool),
    ) -> Result<bool, Fail> {
        let rows = eng.rows(self.days)?;
        let data = eng.col(self.key)?;
        let mut pairs: Vec<(u32, u32)> = Vec::new();
        let env = Env::new();
        let scope = Scope {
            fc: base,
            rc: &[],
            env: &env,
        };
        let at_once = AT_ONCE.0.min(AT_ONCE.1 / rows.max(1)).max(1);
        let mut block = Vec::new();
        for i in 0..self.members.len() {
            let codes = codes_of(&self.members, i).to_vec();
            let mut fc = base.child();
            for (c, code) in columns.iter().zip(&codes) {
                fc.filters.push(eng.codes_filter(*c, &[*code])?);
            }
            block.push((u32::try_from(i).unwrap_or(u32::MAX), fc));
            if block.len() < at_once && i.saturating_add(1) < self.members.len() {
                continue;
            }
            let (members, cells): (Vec<u32>, Vec<FCtx>) = std::mem::take(&mut block).into_iter().unzip();
            let mut read: Vec<(u32, FCtx)> = Vec::new();
            for shift in shifts {
                match eng.contexts_by_plan(&shift.args, self.days, &scope, &cells) {
                    Ok(Some(made)) => read.extend(members.iter().copied().zip(made)),
                    // (a branch that is not taken may hide the error: the cells tell)
                    Ok(None) | Err(Fail::Dax(_)) => return Ok(false),
                    Err(e) => return Err(e),
                }
            }
            read.extend(members.into_iter().zip(cells).filter(|_| of_cell));
            for (member, fc) in &read {
                let member = *member;
                for fp in &self.through {
                    let mut kept = false;
                    for f in &fc.filters {
                        kept = kept || eng.filter_fp(f)? == *fp;
                    }
                    if !kept {
                        return Ok(false);
                    }
                }
                let mask = eng.mask(fc, self.days)?;
                eng.tick(rows)?;
                pairs.extend(
                    (0..rows)
                        .filter(|row| visible(mask.as_ref(), *row))
                        .filter_map(|row| data.codes.get(row))
                        .map(|code| (code, member)),
                );
                // (the rows of no day)
                if visible(mask.as_ref(), rows) {
                    pairs.push((0, member));
                }
                if pairs.len() > MOST_DAYS / 10 {
                    return Ok(false);
                }
            }
        }
        pairs.sort_unstable();
        pairs.dedup();
        let mut starts = vec![0usize; data.values.len().saturating_add(1)];
        for (code, _) in &pairs {
            if let Some(n) = starts.get_mut((*code as usize).saturating_add(1)) {
                *n = n.saturating_add(1);
            }
        }
        let mut all = 0usize;
        for n in &mut starts {
            all = all.saturating_add(*n);
            *n = all;
        }
        self.starts = starts;
        self.readers = pairs.into_iter().map(|(_, member)| member).collect();
        Ok(true)
    }

    /// The place of the column `c` among those of the days, when it is one.
    pub(super) fn place_of(&self, groups: &[ColId], c: ColId) -> Option<usize> {
        self.own.iter().position(|i| groups.get(*i) == Some(&c))
    }

    /// How many combinations a row makes, on the whole.
    pub(super) fn each(&self) -> usize {
        let values = self.shown.as_ref().map_or(1, Shown::each);
        (self.readers.len() / self.starts.len().max(1)).saturating_mul(values)
    }

    /// The rows that each value of the column `c` of the days reads, by its code: the first year has none of the year before it.
    /// `None`: it is a column of another table, or they are not known.
    pub(super) fn rows_of(
        &self,
        eng: &mut Engine<'_, '_>,
        groups: &[ColId],
        c: ColId,
    ) -> Result<Option<Vec<(u32, u64)>>, Fail> {
        let Some(at) = self.place_of(groups, c) else {
            return Ok(None);
        };
        let Some(days) = eng.rows_behind_codes(&[self.facts], self.key, &self.base)? else {
            return Ok(None);
        };
        let mut read = vec![0u64; eng.col(c)?.values.len()];
        for (day, n) in days {
            for member in self.readers(day) {
                let code = codes_of(&self.members, *member as usize).get(at);
                if let Some(slot) = code.and_then(|code| read.get_mut(*code as usize)) {
                    *slot = slot.saturating_add(n);
                }
            }
        }
        Ok(Some((0u32..).zip(read).filter(|(_, n)| *n > 0).collect()))
    }

    /// The members that read the day of code `code`.
    fn readers(&self, code: u32) -> &[u32] {
        let at = |i: usize| self.starts.get(i).copied();
        let (from, to) = (at(code as usize), at((code as usize).saturating_add(1)));
        from.zip(to)
            .and_then(|(from, to)| self.readers.get(from..to))
            .unwrap_or(&[])
    }

    /// The combinations of `groups` whose column `first` has one of some codes, where it is told; `None`: more than are made at
    /// once.
    pub(super) fn listed(
        &self,
        eng: &mut Engine<'_, '_>,
        groups: &[ColId],
        first: Option<(ColId, &[u32])>,
    ) -> Result<Option<Combos>, Fail> {
        // the members asked for, and the days they read
        let mut wanted = vec![true; self.members.len()];
        let mut fc = self.base.child();
        // (each combination of the others is made for each of these)
        let mut shown = self.shown.clone();
        if let Some((c, codes)) = first {
            match self.place_of(groups, c) {
                None if shown.as_ref().is_some_and(|x| x.column == c) => {
                    if let Some(shown) = &mut shown {
                        shown.asked = Some(codes.to_vec());
                    }
                }
                Some(at) => {
                    let asked: std::collections::HashSet<u32> = codes.iter().copied().collect();
                    for (i, wanted) in wanted.iter_mut().enumerate() {
                        *wanted = codes_of(&self.members, i)
                            .get(at)
                            .is_some_and(|c| asked.contains(c));
                    }
                }
                None => fc.filters.push(eng.codes_filter(c, codes)?),
            }
        }
        let is_wanted = |m: &u32| wanted.get(*m as usize).copied().unwrap_or(false);
        let codes = u32::try_from(self.starts.len().saturating_sub(1)).unwrap_or(u32::MAX);
        // (of the members asked for alone: the first day of a year is read by each of its days, to date)
        let each: Vec<usize> = (0..codes)
            .map(|code| self.readers(code).iter().filter(|m| is_wanted(m)).count())
            .collect();
        let read: Vec<u32> = (0..codes)
            .zip(&each)
            .filter(|(_, n)| **n > 0)
            .map(|(code, _)| code)
            .collect();
        let width = groups.len();
        if read.is_empty() {
            return Ok(Some(Combos::new(width)));
        }
        fc.filters.push(eng.codes_filter(self.key, &read)?);
        // the other columns of the rows, with the day of each
        let at_shown = shown.as_ref().map(|shown| shown.at);
        let places: Vec<usize> = (0..width)
            .filter(|i| !self.own.contains(i) && Some(*i) != at_shown)
            .collect();
        let mut columns: Vec<ColId> = places.iter().filter_map(|i| groups.get(*i).copied()).collect();
        columns.push(self.key);
        // (each member that the rows lead to is one of the visual's: what filters its table filters them)
        let rows = eng.listing(true, |eng| eng.rows_combos(self.facts, &fc, &columns))?;
        let Some(rows) = rows else {
            return Ok(None);
        };
        // (where the other columns of the facts are among them)
        let beside: Vec<usize> = match &shown {
            Some(shown) => (shown.beside.iter())
                .filter_map(|i| places.iter().position(|p| p == i))
                .collect(),
            None => Vec::new(),
        };
        let beside = |row: usize| -> Vec<u32> {
            let codes = codes_of(&rows, row);
            let code = |at: &usize| codes.get(*at).copied().unwrap_or(0);
            beside.iter().map(code).collect()
        };
        // each row for each member that reads its day, once, and for each value of the column that is replaced
        let (mut made, mut all) = (0usize, 0usize);
        for i in 0..rows.len() {
            let day = codes_of(&rows, i).last().copied().unwrap_or(0);
            let each = each.get(day as usize).copied().unwrap_or(0);
            let times = shown.as_ref().map_or(1, |shown| shown.values(&beside(i)).count());
            made = made.saturating_add(each);
            all = all.saturating_add(each.saturating_mul(times));
        }
        if made.max(all) > MOST_MADE || rows.len() > MOST_MADE {
            return Ok(None);
        }
        eng.tick(made)?;
        let what = || "the combinations of the days that are read".to_string();
        let _held = eng.charge_bytes(&what, made.saturating_mul(16))?;
        // (rows of one combination of the others are told by the first of them)
        let mut same: Vec<u32> = (0..u32::try_from(rows.len()).unwrap_or(u32::MAX)).collect();
        let others = |i: u32| {
            let codes = codes_of(&rows, i as usize);
            codes.get(..places.len()).unwrap_or(&[])
        };
        same.sort_unstable_by(|a, b| others(*a).cmp(others(*b)).then(a.cmp(b)));
        let mut cells: Vec<(u32, u32)> = Vec::with_capacity(made);
        let mut first: Option<u32> = None;
        for i in same {
            let one = match first {
                Some(one) if others(one) == others(i) => one,
                _ => i,
            };
            first = Some(one);
            let day = codes_of(&rows, i as usize).last().copied().unwrap_or(0);
            cells.extend(
                self.readers(day)
                    .iter()
                    .filter(|m| is_wanted(m))
                    .map(|m| (one, *m)),
            );
        }
        cells.sort_unstable();
        cells.dedup();
        let bytes = Combos::bytes_for(width, all);
        let held = eng.charge_bytes(&what, bytes)?;
        let mut out = Combos::with_capacity(width, all);
        let mut codes = vec![0u32; width];
        for (row, member) in cells {
            for (at, code) in places.iter().zip(others(row)) {
                if let Some(slot) = codes.get_mut(*at) {
                    *slot = *code;
                }
            }
            for (at, code) in self.own.iter().zip(codes_of(&self.members, member as usize)) {
                if let Some(slot) = codes.get_mut(*at) {
                    *slot = *code;
                }
            }
            let Some(shown) = &shown else {
                out.push(&codes);
                continue;
            };
            for value in shown.values(&beside(row as usize)) {
                if let Some(slot) = codes.get_mut(shown.at) {
                    *slot = value;
                }
                out.push(&codes);
            }
        }
        Ok(Some(out.charged(held)))
    }
}

/// The codes of combination `i` of `c`.
fn codes_of(c: &Combos, i: usize) -> &[u32] {
    let from = i.saturating_mul(c.width);
    c.codes.get(from..from.saturating_add(c.width)).unwrap_or(&[])
}
