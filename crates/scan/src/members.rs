//! The groups of a fine grouping folded into the cells of a coarser one, none of them kept: the sum
//! of each customer of each day, then their average by day.
//!
//! Role: group row (fast-path)
//!
//! A [`Key`] of days and customers has a place for every pair, most of them empty, and numbering
//! those the rows hold ([`Combined`](crate::Combined)) sorts the rows. What a cell needs of its
//! members is a few numbers (how many, their total, the largest), so the pairs are only met:
//!
//! - the rows are routed to parts by a bijective hash of (cell, member), which leaves 32 bits to
//!   tell the pairs of a part and spreads a member most rows have over the parts of its cells;
//! - a part adds its rows in a small open-addressed table that stays in a core's cache, then gives
//!   each pair to the state of its *lane*, a fixed run of parts.
//!
//! The lanes do not depend on the number of threads, and sums of doubles are added without an error
//! ([`Grid`]), so the bits are the same on any number of them. Routing by hash then aggregating each part is the
//! radix-partitioned aggregation of the literature (Balkesen et al., ICDE 2013; Leis et al., SIGMOD
//! 2014).

use crate::{
    BLOCK, Col, Key, KeyPart, MORSEL, Packed, Plan, Scratch, Selection, configured_threads, exact::Grid,
    pool, too_small,
};
use bicraft_env::seams::Seam;

/// Rows of a part, about: its table then takes half of a second-level cache.
const PART_ROWS: Seam =
    Seam::new("scan::members::PART_ROWS", 1 << 13).among(&[1, 2, 4, 16, 64, 256, 1 << 13]);
/// Most parts: the rows are written to as many places at a time.
const MAX_PART_BITS: u32 = 10;
/// Lanes, as a power of two.
const LANE_BITS: u32 = 4;
/// Most values 32 bits number.
const CODES_32: usize = u32::MAX as usize;
/// Bytes a routed row takes, with the room its list grows by.
const ROW_BYTES: usize = 12;
/// An odd number whose bits are spread (2^64 over the golden ratio).
const SPREAD: u64 = 0x9E37_79B9_7F4A_7C15;

/// Where each row's value is read. A value of no row is told by [`NONE`] or a NaN.
#[derive(Debug, Clone, Copy)]
pub enum MemberValues<'a> {
    /// Rows are counted.
    Rows,
    /// A value-encoded column: `base + step × id`, a blank below `first`.
    Affine {
        col: &'a Packed,
        first: u32,
        base: i64,
        step: i64,
    },
    /// Whole numbers, by the place of the row's data id, or by its code in a column that is not
    /// compressed.
    Whole { col: Col<'a>, values: &'a [i64] },
}

/// No value, among whole numbers.
pub const NONE: i64 = i64::MIN;

/// The rows of `sel` by cell and member (see the module's notes).
pub struct Members<'s, 'a> {
    sel: &'s Selection<'a>,
    cells: Key<'a>,
    members: Key<'a>,
    mix: Mix,
}

/// The hash of a pair, and back.
#[derive(Debug, Clone, Copy)]
struct Mix {
    /// Bits of the cell, below the member's.
    cell: u32,
    /// Bits of a pair, and of a part.
    bits: u32,
    part: u32,
}

impl Mix {
    fn mask(self) -> u64 {
        (1u64 << self.bits) - 1
    }

    /// (at least half of the bits: its own inverse)
    fn fold(self, x: u64) -> u64 {
        x ^ (x >> self.bits.div_ceil(2).max(1))
    }

    /// The part of a pair, and what tells it there.
    #[inline(always)]
    fn split(self, pair: u64) -> (usize, u32) {
        let x = self.fold(self.fold(pair).wrapping_mul(SPREAD) & self.mask());
        let rest = self.bits - self.part;
        // (`rest` is at most 32)
        ((x >> rest) as usize, (x & ((1u64 << rest) - 1)) as u32)
    }

    /// The pair [`Mix::split`] was given.
    #[inline(always)]
    fn pair(self, part: usize, rest: u32) -> u64 {
        let x = ((part as u64) << (self.bits - self.part)) | u64::from(rest);
        self.fold(self.fold(x).wrapping_mul(INVERSE) & self.mask())
    }

    /// The cell of a pair.
    #[inline(always)]
    fn cell_of(self, pair: u64) -> usize {
        (pair & ((1u64 << self.cell) - 1)) as usize
    }
}

/// The number that undoes [`SPREAD`], modulo any power of two (Newton's iteration doubles the bits
/// that are right).
const INVERSE: u64 = {
    let mut x = SPREAD;
    let mut i = 0;
    while i < 6 {
        x = x.wrapping_mul(2u64.wrapping_sub(SPREAD.wrapping_mul(x)));
        i += 1;
    }
    x
};

/// Bits that number `n` values.
fn bits_for(n: usize) -> u32 {
    usize::BITS - n.max(1).saturating_sub(1).leading_zeros()
}

/// A sum being made, of one pair.
trait Total: Copy + Default + Send {
    type Value: Copy;
    fn add(&mut self, x: Self::Value);
    fn value(self) -> Self::Value;
}

impl Total for i64 {
    type Value = i64;
    #[inline(always)]
    fn add(&mut self, x: i64) {
        // (the caller has bounded the sums)
        *self = self.wrapping_add(x);
    }
    #[inline(always)]
    fn value(self) -> i64 {
        self
    }
}

/// With what its roundings lost.
/// (doubles as multiples of their column's [`Grid`])
impl Total for i128 {
    type Value = i128;
    #[inline(always)]
    fn add(&mut self, x: i128) {
        *self = self.wrapping_add(x);
    }
    #[inline(always)]
    fn value(self) -> i128 {
        self
    }
}

/// Numbers of which one is the least.
trait Ordered: Copy + Send {
    const LEAST: Self;
    const MOST: Self;
    fn below(self, other: Self) -> bool;
}

impl Ordered for i64 {
    const LEAST: i64 = i64::MIN;
    const MOST: i64 = i64::MAX;
    #[inline(always)]
    fn below(self, other: i64) -> bool {
        self < other
    }
}

/// (no NaN among them)
impl Ordered for f64 {
    const LEAST: f64 = f64::NEG_INFINITY;
    const MOST: f64 = f64::INFINITY;
    #[inline(always)]
    fn below(self, other: f64) -> bool {
        self < other
    }
}

/// The least value of a pair, or the greatest where `GREATEST`.
#[derive(Clone, Copy)]
struct End<T, const GREATEST: bool>(T);

impl<T: Ordered, const GREATEST: bool> Default for End<T, GREATEST> {
    fn default() -> Self {
        End(if GREATEST { T::LEAST } else { T::MOST })
    }
}

impl<T: Ordered, const GREATEST: bool> Total for End<T, GREATEST> {
    type Value = T;
    #[inline(always)]
    fn add(&mut self, x: T) {
        let further = if GREATEST {
            self.0.below(x)
        } else {
            x.below(self.0)
        };
        if further {
            self.0 = x;
        }
    }
    #[inline(always)]
    fn value(self) -> T {
        self.0
    }
}

#[derive(Clone, Copy, Default)]
struct Slot<T> {
    total: T,
    /// Rows added; 0: the slot is free.
    rows: u32,
    key: u32,
}

/// The pairs of a part, kept from one part to the next.
struct Table<T> {
    slots: Vec<Slot<T>>,
    held: usize,
}

impl<T: Total> Table<T> {
    fn new() -> Table<T> {
        Table {
            slots: vec![Slot::default(); 2 * PART_ROWS.get()],
            held: 0,
        }
    }

    #[inline(always)]
    fn add(&mut self, key: u32, x: T::Value) {
        // (the length is a power of two)
        let mask = self.slots.len().wrapping_sub(1);
        // the low bits of a pair are as mixed as the high ones
        let mut at = key as usize & mask;
        while let Some(s) = self.slots.get_mut(at) {
            if s.rows == 0 {
                s.key = key;
                self.held += 1;
            }
            if s.key == key {
                s.rows = s.rows.saturating_add(1);
                s.total.add(x);
                break;
            }
            at = at.wrapping_add(1) & mask;
        }
    }

    /// Makes room for as many more pairs as `rows`, half of the slots staying free.
    fn reserve(&mut self, rows: usize) {
        let wanted = self.held.saturating_add(rows).saturating_mul(2);
        if wanted <= self.slots.len() {
            return;
        }
        let len = wanted.next_power_of_two();
        let old = std::mem::replace(&mut self.slots, vec![Slot::default(); len]);
        for s in old.into_iter().filter(|s| s.rows > 0) {
            let mut at = s.key as usize & (len - 1);
            while let Some(o) = self.slots.get_mut(at) {
                if o.rows == 0 {
                    *o = s;
                    break;
                }
                at = at.wrapping_add(1) & (len - 1);
            }
        }
    }

    /// Gives each pair to `f`, in the order of the slots, and empties the table.
    #[inline(always)]
    fn drain(&mut self, mut f: impl FnMut(u32, T::Value, u64)) {
        for s in &mut self.slots {
            if s.rows > 0 {
                f(s.key, s.total.value(), u64::from(s.rows));
                *s = Slot::default();
            }
        }
        self.held = 0;
    }
}

/// Rows added between two looks at the room of a table.
const STEP: Seam = Seam::new("scan::members::STEP", 1 << 12);

/// A task's rows, by part.
type Routed = Vec<Vec<(u32, u32)>>;

impl<'s, 'a> Members<'s, 'a> {
    /// The rows of `sel` by the groups of `cells` and those of `members`, about `kept` of them. `None`:
    /// the pairs are more than its hash tells apart.
    pub fn new(
        sel: &'s Selection<'a>,
        cells: Vec<KeyPart<'a>>,
        members: Vec<KeyPart<'a>>,
        kept: usize,
    ) -> Option<Members<'s, 'a>> {
        let cells = Key::within(cells, CODES_32)?;
        let members = Key::within(members, CODES_32)?;
        let cell = bits_for(cells.groups());
        let bits = cell.saturating_add(bits_for(members.groups())).max(LANE_BITS + 1);
        let part = bits_for(kept / PART_ROWS.get())
            .clamp(LANE_BITS, MAX_PART_BITS)
            .min(bits - 1);
        (bits - part <= 32).then_some(Members {
            sel,
            cells,
            members,
            mix: Mix { cell, bits, part },
        })
    }

    /// Most bytes it holds at once over `kept` rows, but for the states of the lanes.
    pub fn bytes(kept: usize) -> usize {
        kept.saturating_mul(ROW_BYTES)
    }

    /// How many lanes, each with a state.
    pub fn lanes() -> usize {
        1 << LANE_BITS
    }

    /// For each lane, the state `make` gives after `f(state, cell, sum, rows)` of each of its pairs that
    /// has a value; a sum of whole numbers must fit in 64 bits. `None`: a worker failed.
    pub fn whole<L: Send>(
        &self,
        values: MemberValues<'_>,
        make: impl Fn() -> L + Sync,
        f: impl Fn(&mut L, usize, i64, u64) + Sync,
    ) -> Option<Vec<L>> {
        self.of_whole::<i64, L>(values, make, f)
    }

    /// As [`Members::whole`], with the least value of each pair, or the greatest, in the place of its sum.
    pub fn ends<L: Send>(
        &self,
        values: MemberValues<'_>,
        greatest: bool,
        make: impl Fn() -> L + Sync,
        f: impl Fn(&mut L, usize, i64, u64) + Sync,
    ) -> Option<Vec<L>> {
        match greatest {
            true => self.of_whole::<End<i64, true>, L>(values, make, f),
            false => self.of_whole::<End<i64, false>, L>(values, make, f),
        }
    }

    /// [`Members::ends`] of doubles, by the place of the row's data id or its code, a NaN where there is none.
    pub fn real_ends<L: Send>(
        &self,
        col: Col<'_>,
        values: &[f64],
        greatest: bool,
        make: impl Fn() -> L + Sync,
        f: impl Fn(&mut L, usize, f64, u64) + Sync,
    ) -> Option<Vec<L>> {
        let routed = self.route(places_of(col), |_| true)?;
        let of = |p: u32| values.get(p as usize).copied().filter(|x| !x.is_nan());
        match greatest {
            true => self.lanes_of::<End<f64, true>, L>(&routed, of, make, f),
            false => self.lanes_of::<End<f64, false>, L>(&routed, of, make, f),
        }
    }

    fn of_whole<T: Total<Value = i64>, L: Send>(
        &self,
        values: MemberValues<'_>,
        make: impl Fn() -> L + Sync,
        f: impl Fn(&mut L, usize, i64, u64) + Sync,
    ) -> Option<Vec<L>> {
        match values {
            MemberValues::Rows => {
                let routed = self.route(|_, _, _| None, |_| true)?;
                self.lanes_of::<T, L>(&routed, |_| Some(0), make, f)
            }
            MemberValues::Affine {
                col,
                first,
                base,
                step,
            } => {
                let routed = self.route(ids_of(col), |id| id >= first)?;
                let of = |id: u32| Some(base.wrapping_add(step.wrapping_mul(i64::from(id))));
                self.lanes_of::<T, L>(&routed, of, make, f)
            }
            MemberValues::Whole { col, values } => {
                let routed = self.route(places_of(col), |_| true)?;
                let of = |p: u32| values.get(p as usize).copied().filter(|x| *x != NONE);
                self.lanes_of::<T, L>(&routed, of, make, f)
            }
        }
    }

    /// The same of doubles, by the place of the row's data id or its code ([`MemberValues::Whole`]), a
    /// NaN where there is none; each sum is rounded once. `grid`: that of the values, which holds the sum of
    /// the rows.
    pub fn real<L: Send>(
        &self,
        col: Col<'_>,
        values: &[f64],
        grid: Grid,
        make: impl Fn() -> L + Sync,
        f: impl Fn(&mut L, usize, f64, u64) + Sync,
    ) -> Option<Vec<L>> {
        let routed = self.route(places_of(col), |_| true)?;
        let of = |p: u32| {
            let x = values.get(p as usize).copied().filter(|x| !x.is_nan());
            x.map(|x| grid.whole(x))
        };
        let each = |l: &mut L, cell: usize, sum: i128, rows: u64| f(l, cell, grid.value(sum), rows);
        self.lanes_of::<i128, L>(&routed, of, make, each)
    }

    /// The selected rows by part, each with what `read` gives of its value when `keep` holds, tasks of
    /// consecutive rows in order.
    fn route(
        &self,
        read: impl Fn(usize, usize, &mut Vec<u32>) -> Option<()> + Sync,
        keep: impl Fn(u32) -> bool + Sync,
    ) -> Option<Vec<Routed>> {
        let rows = self.sel.rows;
        let by_cell = Plan::new(self.sel, &self.cells);
        if by_cell.none {
            return Some(Vec::new());
        }
        let by_member = Plan::new(&Selection::all(rows), &self.members);
        let morsels = rows.div_ceil(MORSEL.get());
        let tasks = match too_small(rows) {
            true => 1,
            false => configured_threads().saturating_mul(4).clamp(1, morsels.max(1)),
        };
        let share = morsels.div_ceil(tasks).max(1);
        let mix = self.mix;
        pool::map(tasks, |task| {
            let parts = 1usize << mix.part;
            let first = task.saturating_mul(share).saturating_mul(MORSEL.get()).min(rows);
            let end = first.saturating_add(share.saturating_mul(MORSEL.get())).min(rows);
            let room = match self.sel.filtered() {
                true => 0,
                false => (end - first) / parts + (end - first) / parts / 4,
            };
            let mut out: Routed = (0..parts).map(|_| Vec::with_capacity(room)).collect();
            let (mut scr, mut other, mut values) = (Scratch::default(), Scratch::default(), Vec::new());
            for at in (first..end).step_by(BLOCK) {
                pool::read(BLOCK);
                let len = BLOCK.min(end - at);
                scr.ok.clear();
                scr.ok.resize(len, false);
                let kept = by_cell.block(at, &mut scr.ok, &mut scr.preds);
                if kept == 0 {
                    continue;
                }
                let all = kept == len;
                by_cell.groups(at, len, &mut scr.keys, &mut scr.groups);
                by_member.groups(at, len, &mut other.keys, &mut other.groups);
                let valued = read(at, len, &mut values).is_some();
                if !valued {
                    values.clear();
                    values.resize(len, 0);
                }
                let pairs = scr.groups.iter().zip(&other.groups).zip(&values);
                for (((c, m), v), ok) in pairs.zip(&scr.ok) {
                    if (all || *ok) && (!valued || keep(*v)) {
                        let (part, rest) = mix.split(u64::from(*m) << mix.cell | u64::from(*c));
                        if let Some(o) = out.get_mut(part) {
                            o.push((rest, *v));
                        }
                    }
                }
            }
            out
        })
    }

    /// The states of the lanes over the rows `routed`, `of` giving a row's value.
    fn lanes_of<T: Total, L: Send>(
        &self,
        routed: &[Routed],
        of: impl Fn(u32) -> Option<T::Value> + Sync,
        make: impl Fn() -> L + Sync,
        f: impl Fn(&mut L, usize, T::Value, u64) + Sync,
    ) -> Option<Vec<L>> {
        let mix = self.mix;
        let each = 1usize << (mix.part - LANE_BITS.min(mix.part));
        let lane = |l: usize| {
            let mut state = make();
            let mut table = Table::<T>::new();
            for part in l * each..(l + 1) * each {
                for rows in routed.iter().filter_map(|t| t.get(part)) {
                    for some in rows.chunks(STEP.get()) {
                        pool::read(STEP.get());
                        table.reserve(some.len());
                        for (key, v) in some {
                            if let Some(x) = of(*v) {
                                table.add(*key, x);
                            }
                        }
                    }
                }
                table.drain(|key, sum, rows| {
                    f(&mut state, mix.cell_of(mix.pair(part, key)), sum, rows);
                });
            }
            state
        };
        let lanes = Self::lanes();
        match too_small(self.sel.rows) || configured_threads() <= 1 {
            true => Some((0..lanes).map(lane).collect()),
            false => pool::map(lanes, lane),
        }
    }
}

/// The rows of `sel` by cell where no two of them have the same member (its column has a value for each row):
/// a member is its row, met without being looked for.
pub struct Alone<'s, 'a> {
    sel: &'s Selection<'a>,
    cells: Key<'a>,
}

impl<'s, 'a> Alone<'s, 'a> {
    /// `None`: too many cells.
    pub fn new(sel: &'s Selection<'a>, cells: Vec<KeyPart<'a>>) -> Option<Alone<'s, 'a>> {
        Key::within(cells, CODES_32).map(|cells| Alone { sel, cells })
    }

    /// As [`Members::whole`], for shares of consecutive rows in place of the lanes and as many of them at most.
    pub fn whole<L: Send>(
        &self,
        values: MemberValues<'_>,
        make: impl Fn() -> L + Sync,
        f: impl Fn(&mut L, usize, i64, u64) + Sync,
    ) -> Option<Vec<L>> {
        match values {
            MemberValues::Rows => self.each(|_, _, _| None, make, |l, cell, _| f(l, cell, 0, 1)),
            MemberValues::Affine {
                col,
                first,
                base,
                step,
            } => self.each(ids_of(col), make, |l, cell, id| {
                if id >= first {
                    f(l, cell, base.wrapping_add(step.wrapping_mul(i64::from(id))), 1);
                }
            }),
            MemberValues::Whole { col, values } => self.each(places_of(col), make, |l, cell, p| {
                if let Some(x) = values.get(p as usize).filter(|x| **x != NONE) {
                    f(l, cell, *x, 1);
                }
            }),
        }
    }

    /// As [`Members::real`]: a member's value is its row's, nothing is added up.
    pub fn real<L: Send>(
        &self,
        col: Col<'_>,
        values: &[f64],
        make: impl Fn() -> L + Sync,
        f: impl Fn(&mut L, usize, f64, u64) + Sync,
    ) -> Option<Vec<L>> {
        self.each(places_of(col), make, |l, cell, p| {
            if let Some(x) = values.get(p as usize).filter(|x| !x.is_nan()) {
                f(l, cell, *x, 1);
            }
        })
    }

    /// `f(state, cell, what read gives)` of each selected row.
    fn each<L: Send>(
        &self,
        read: impl Fn(usize, usize, &mut Vec<u32>) -> Option<()> + Sync,
        make: impl Fn() -> L + Sync,
        f: impl Fn(&mut L, usize, u32) + Sync,
    ) -> Option<Vec<L>> {
        let rows = self.sel.rows;
        let by_cell = Plan::new(self.sel, &self.cells);
        if by_cell.none {
            return Some(Vec::new());
        }
        let tasks = match too_small(rows) {
            true => 1,
            false => Members::lanes(),
        };
        let share = rows
            .div_ceil(MORSEL.get())
            .div_ceil(tasks)
            .max(1)
            .saturating_mul(MORSEL.get());
        pool::map(tasks, |task| {
            let mut state = make();
            let first = task.saturating_mul(share).min(rows);
            let end = first.saturating_add(share).min(rows);
            let (mut scr, mut values) = (Scratch::default(), Vec::new());
            for at in (first..end).step_by(BLOCK) {
                pool::read(BLOCK);
                let len = BLOCK.min(end - at);
                scr.ok.clear();
                scr.ok.resize(len, false);
                if by_cell.block(at, &mut scr.ok, &mut scr.preds) == 0 {
                    continue;
                }
                by_cell.groups(at, len, &mut scr.keys, &mut scr.groups);
                if read(at, len, &mut values).is_none() {
                    values.clear();
                    values.resize(len, 0);
                }
                for ((c, v), ok) in scr.groups.iter().zip(&values).zip(&scr.ok) {
                    if *ok {
                        f(&mut state, *c as usize, *v);
                    }
                }
            }
            state
        })
    }
}

/// Reads the data ids of a compressed column.
fn ids_of(col: &Packed) -> impl Fn(usize, usize, &mut Vec<u32>) -> Option<()> + Sync + '_ {
    |start, len, out| {
        out.resize(len, 0);
        col.fill_ids(start, out);
        Some(())
    }
}

/// Reads the places of the data ids of a compressed column, or the codes of another.
fn places_of(col: Col<'_>) -> impl Fn(usize, usize, &mut Vec<u32>) -> Option<()> + Sync + '_ {
    if let Col::Packed(p) = col {
        // (ids far apart are looked for once, not by each reader)
        p.number();
    }
    move |start, len, out| {
        match col {
            Col::Packed(p) => {
                out.resize(len, 0);
                p.fill_places(start, out);
            }
            Col::Plain(c) => {
                out.clear();
                out.extend((start..start.saturating_add(len)).map(|r| c.get(r).copied().unwrap_or(0)));
            }
        }
        Some(())
    }
}

#[cfg(test)]
#[path = "members_tests.rs"]
mod tests;
