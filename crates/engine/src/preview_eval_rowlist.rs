//! The rows of a table in the order of its columns, the first ones found without listing the others
//! (`docs/dev/storage-engine.md`, "Lists of rows"): `TOPN(100, Sales, Sales[Amount], DESC)`, the same over
//! `SELECTCOLUMNS`, `ADDCOLUMNS`, `FILTER` or `CALCULATETABLE` of a table, and `TOPNSKIP`.
//!
//! What is made here is **a table of fewer rows that holds every row the selection can keep**, in the
//! order the whole table would list them. The selection then runs on it as on the whole table, so the
//! order, the ties and the columns are its own:
//!
//! - **Where the rows are** ([`Engine::rows_source`]): the filter context whose rows of a table the source
//!   lists, or rows listed already.
//! - **The first rows** ([`Engine::first_rows_in`]), one order key after the other: a key of few values has
//!   its rows counted by value, the values before the last one wanted keep all their rows, and the rows
//!   of that last one alone are ordered by the next key. A key of many values has its first values looked
//!   for among the column's, then their rows; under filters, the first rows among those the filters keep.
//! - **The columns** ([`Engine::fewer_rows`]) `SELECTCOLUMNS` or `ADDCOLUMNS` make are made for these rows
//!   alone, when each is one that no row can refuse: a column, `RELATED` of one, a constant.
//!
//! Role: select table row (fast-path)

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use bicraft_dax::ast::Expr;
use bicraft_scan as scan;
use bicraft_vertipaq::{CellValue, FIRST_DATA_ID, NULL_DATA_ID};

use super::super::super::sort;
use super::super::super::store::{ById, ColData, Held as HeldAs};
use super::super::ranks::in_order;
use super::super::tables::sort_cmp;
use super::super::tuples::{Held, Tuples};
use super::super::{Bind, ColId, Engine, FCtx, Fail, Scope, Tab, TabId, V, arg, currency};
use super::blocks::Program;
use super::{Lut, PredSet, trace};
use super::{pure_function, word_argument};
use crate::preview::limit;
use bicraft_model::DataType;
use page::Part;

#[path = "preview_eval_rowpage.rs"]
pub(in crate::preview::general) mod page;
#[path = "preview_eval_shownrows.rs"]
mod shownrows;

/// Fewest rows of a table whose first ones are looked for here.
const MIN_ROWS: usize = limit(1 << 12, 8);
/// Rows for each one asked for, fewest: past that, ordering them all costs about as much.
const ROWS_PER_KEPT: usize = limit(8, 2);
/// Values of a column ordered all at once.
const FEW_VALUES: usize = limit(1 << 14, 6);
/// Rows left to the selection beside those asked for: it compares each on every key by its value, which takes
/// far longer than one more key read by its codes.
const LEFT: usize = limit(32, 2);
/// Rows whose texts are ordered all at once rather than looked through for the first ones.
const FEW_TEXTS: usize = limit(1 << 11, 8);
/// Rows or values a thread reads at a time.
const BLOCK: usize = limit(1 << 10, 5);
/// Rows or values of a task.
const TASK: usize = limit(1 << 16, 15);
/// Rows to a value, about, past which those that tie with the last row wanted are too many to be listed.
const TIES: usize = limit(1 << 15, 4);
/// Values of a column past which those of rows one after the other are not in the processor's cache: 2 MB of
/// numbers.
const FAR_VALUES: usize = limit(1 << 18, 16);
/// Rows to a value, fewest, for the values not to be about as the rows are.
const ROWS_PER_FAR_VALUE: usize = 2;
/// The variable that holds the rows a wrapper reads: no query can write its name.
pub(in crate::preview::general) const HELD: &str = "\u{1}rows";
/// Rows read for the first groups beside some for each one.
const MORE_ROWS: usize = 64;
/// Most rows a table visual asks for that are looked for so.
const MOST_DETAILS: f64 = 100_000.0;
/// Rows to a value of the first column a table visual is ordered by, most, for its first rows to be looked for
/// one by one: a column of fewer values has its groups made by value.
const ROWS_PER_VALUE: usize = limit(64, 8);
/// Most wrappers in one another.
const MAX_WRAPPERS: usize = 16;

/// The rows a table expression lists.
enum Source {
    /// Those that are visible in the context.
    Seen(FCtx),
    /// These, in this order.
    Listed(Arc<Vec<u32>>),
}

/// An order key: a column of the table, or of one it is related to.
struct OrderKey {
    column: ColId,
    /// The values.
    values: Arc<ColData>,
    /// The table's own column that tells them, and how.
    own: Arc<ColData>,
    lut: Arc<Lut>,
    desc: bool,
}

/// What the rows of a table are ordered by.
enum OrderBy {
    Column(Box<OrderKey>),
    /// An expression of the row alone, from its last value down (`true`).
    Made(Box<Program>, bool),
    /// A column of the table that nobody read yet, never the first key: read among the rows that tie by those before
    /// it (`preview_eval_shownrows.rs`).
    Unread(ColId, bool),
}

/// The places of the values of `p` in `rows`, into `out`; `false`: it fails in one, or one has no place.
fn made_places(p: &Program, desc: bool, rows: &[u32], out: &mut [u64]) -> bool {
    let Some(values) = p.values(rows) else {
        return false;
    };
    let mut told = true;
    for (o, v) in out.iter_mut().zip(&values) {
        let place = match v {
            V::Blank => Some(0),
            V::Num(x) | V::Date(x) => (!x.is_nan()).then(|| place_of_double(*x)),
            V::Cur(n) => currency::is_small(*n).then(|| place_of_double(currency::to_f64(*n))),
            V::Whole(n) => Some(place_of_double(*n as f64)),
            V::Bool(b) => Some(place_of_truth(*b)),
            V::Text(_) | V::Large(_) => None,
        };
        told &= place.is_some();
        let place = place.unwrap_or(0);
        *o = if desc { !place } else { place };
    }
    told && values.len() == out.len()
}

/// Whether each of `programs` has a value in every row of `rows` (none: the `n` rows of the table).
fn all_told(programs: &[Program], n: usize, rows: Option<&[u32]>) -> bool {
    let n = rows.map_or(n, <[u32]>::len);
    let task = |i: usize| {
        let from = i.saturating_mul(TASK);
        let to = from.saturating_add(TASK).min(n);
        (from..to).step_by(BLOCK).all(|from| {
            let to = from.saturating_add(BLOCK).min(to);
            let every: Vec<u32>;
            let some = match rows {
                Some(rows) => rows.get(from..to).unwrap_or(&[]),
                None => {
                    every = (from..to).filter_map(|r| u32::try_from(r).ok()).collect();
                    &every
                }
            };
            programs.iter().all(|p| p.values(some).is_some())
        })
    };
    programs.is_empty()
        || scan::pool::map(n.div_ceil(TASK), task).is_some_and(|all| all.into_iter().all(|t| t))
}

/// A place in an order for each code of a column of values: a value before another has no greater a place.
/// Two values may share one, so that what is kept by places is always enough.
struct Places<'a> {
    of: PlacesOf<'a>,
    desc: bool,
    /// The codes of a blank, when they are read off the value.
    blanks: Vec<usize>,
    /// A value without a place among the others was read.
    odd: AtomicBool,
}

enum PlacesOf<'a> {
    /// Read off the value: whole units (`true`) or doubles.
    Number(&'a ColData, bool),
    /// By code.
    Table(Vec<u64>),
    /// By code, those of some rows alone, in turn.
    Some(Vec<(u32, u64)>),
}

/// The place of a number that is no NaN, after the blank's.
#[inline]
fn place_of_double(x: f64) -> u64 {
    let bits = (x + 0.0).to_bits();
    // (the order of the doubles: the negative ones backwards)
    let backwards = (bits.cast_signed() >> 63).cast_unsigned();
    (bits ^ (backwards | 1 << 63)).max(1)
}

/// The booleans are after the numbers.
#[inline]
fn place_of_truth(b: bool) -> u64 {
    u64::MAX - 1 + u64::from(b)
}

#[inline]
fn place_of_whole(n: i64) -> u64 {
    (n.cast_unsigned() ^ (1 << 63)).max(1)
}

/// Blank before every number, and the booleans after them.
fn place(v: &CellValue, whole: bool) -> Option<u64> {
    let of_double = |x: f64| (!x.is_nan()).then(|| place_of_double(x));
    let of_whole = place_of_whole;
    match v {
        CellValue::Null => Some(0),
        CellValue::Int(n) | CellValue::Decimal(n) if whole => Some(of_whole(*n)),
        CellValue::Int(n) => of_double(*n as f64),
        CellValue::Decimal(n) => of_double(*n as f64 / 10_000.0),
        CellValue::Real(x) | CellValue::DateTime(x) => of_double(*x),
        CellValue::Bool(b) => Some(place_of_truth(*b)),
        CellValue::Text(_) => None,
    }
}

impl<'a> Places<'a> {
    /// `None`: a column of many texts.
    fn of(k: &'a OrderKey, eng: &Engine<'_, '_>) -> Option<Places<'a>> {
        let d = k.values.as_ref();
        let of = if d.values.texts() {
            if d.values.len() > FEW_VALUES {
                return None;
            }
            let mut table = vec![0u64; d.values.len()];
            for (turn, class) in (0u64..).zip(k.classes(eng)) {
                for c in class {
                    if let Some(p) = table.get_mut(c as usize) {
                        *p = turn;
                    }
                }
            }
            // (the classes come in the direction asked for already)
            return Some(Places {
                of: PlacesOf::Table(table),
                desc: false,
                blanks: Vec::new(),
                odd: AtomicBool::new(false),
            });
        } else {
            let (_, currency, whole) = d.kinds();
            PlacesOf::Number(d, currency || whole)
        };
        d.values.ready();
        Some(Places {
            of,
            desc: k.desc,
            blanks: d.blank_codes(),
            odd: AtomicBool::new(false),
        })
    }

    /// Those of no code: each row's is read another way.
    fn unread() -> Places<'a> {
        Places {
            of: PlacesOf::Some(Vec::new()),
            desc: false,
            blanks: Vec::new(),
            odd: AtomicBool::new(false),
        }
    }

    /// [`Places::of`] the texts of the few codes `codes`.
    fn of_texts(k: &'a OrderKey, eng: &Engine<'_, '_>, mut codes: Vec<u32>) -> Places<'a> {
        codes.sort_unstable();
        codes.dedup();
        let classes = (0u64..).zip(k.classes_of(eng, &codes));
        let mut of: Vec<(u32, u64)> = classes
            .flat_map(|(turn, class)| class.into_iter().map(move |c| (c, turn)))
            .collect();
        of.sort_unstable();
        Places {
            of: PlacesOf::Some(of),
            // (the classes come in the direction asked for already)
            desc: false,
            blanks: Vec::new(),
            odd: AtomicBool::new(false),
        }
    }

    /// The places of the codes from `from` on, into `out`.
    fn fill(&self, from: usize, out: &mut [u64]) {
        if let PlacesOf::Number(d, whole) = &self.of {
            let v = &d.values;
            let told = match whole {
                true => {
                    let mut read = [0i64; BLOCK];
                    let read = read.get_mut(..out.len()).unwrap_or(&mut []);
                    let told = v.numbers(from, read);
                    for (o, x) in out.iter_mut().zip(read) {
                        *o = place_of_whole(*x);
                    }
                    told
                }
                false => {
                    let mut read = [0f64; BLOCK];
                    let read = read.get_mut(..out.len()).unwrap_or(&mut []);
                    let told = v.numbers(from, read);
                    for (o, x) in out.iter_mut().zip(read.iter()) {
                        *o = place_of_double(*x);
                    }
                    told && !read.iter().any(|x| x.is_nan())
                }
            };
            if told {
                if self.desc {
                    out.iter_mut().for_each(|o| *o = !*o);
                }
                for c in self.blanks.iter().filter_map(|c| c.checked_sub(from)) {
                    if let Some(o) = out.get_mut(c) {
                        *o = if self.desc { u64::MAX } else { 0 };
                    }
                }
                return;
            }
        }
        for (o, c) in out.iter_mut().zip(from..) {
            *o = u32::try_from(c).map_or(u64::MAX, |c| self.at(c));
        }
    }

    #[inline]
    fn at(&self, code: u32) -> u64 {
        let p = match &self.of {
            PlacesOf::Number(d, whole) => d.values.with(code as usize, |v| place(v, *whole)),
            PlacesOf::Table(t) => t.get(code as usize).copied(),
            PlacesOf::Some(t) => {
                let at = t.binary_search_by_key(&code, |(c, _)| *c).ok();
                at.and_then(|at| t.get(at)).map(|(_, turn)| *turn)
            }
        };
        let p = p.unwrap_or_else(|| {
            self.odd.store(true, Relaxed);
            0
        });
        if self.desc { !p } else { p }
    }
}

impl OrderKey {
    /// The code of the value a code of the table's own column tells.
    #[inline]
    fn value_code(&self, own: u32) -> u32 {
        let mut c = [own];
        self.lut.grouped(&mut c);
        let [c] = c;
        c
    }

    /// The codes of the values in the order asked for, those that sort as equal together.
    fn classes(&self, eng: &Engine<'_, '_>) -> Vec<Vec<u32>> {
        let codes: Vec<u32> = (0u32..).take(self.values.values.len()).collect();
        self.classes_of(eng, &codes)
    }

    /// [`OrderKey::classes`] of these codes alone.
    fn classes_of(&self, eng: &Engine<'_, '_>, codes: &[u32]) -> Vec<Vec<u32>> {
        let value = |c: &u32| V::of_cell(&self.values.values.cell(*c as usize));
        let vals: Vec<V> = codes.iter().map(value).collect();
        let all: Vec<usize> = (0..vals.len()).collect();
        let at = |i: usize| vals.get(i).unwrap_or(&V::Blank);
        let mut out: Vec<Vec<u32>> = Vec::new();
        for (i, other) in in_order(eng.lang, &all, self.desc, at) {
            let Some(code) = codes.get(i).copied() else {
                continue;
            };
            match out.last_mut().filter(|_| !other) {
                Some(class) => class.push(code),
                None => out.push(vec![code]),
            }
        }
        out
    }

    /// The positions of `0..n`, whose values have the codes `code`, that are not after the `take`-th in the
    /// order of their texts. `None`: too many for the rows there are, or some value is no text.
    fn first_texts(
        &self,
        eng: &Engine<'_, '_>,
        n: usize,
        take: usize,
        code: impl Fn(usize) -> u32 + Sync,
    ) -> Option<Vec<u32>> {
        let (lang, d) = (eng.lang, &self.values);
        d.values.ready_for((0..n).map(|i| code(i) as usize));
        let odd = AtomicBool::new(false);
        let key = |i: usize| {
            d.values.with(code(i) as usize, |v| match v {
                CellValue::Text(t) => Some(lang.sort_key_without_case(t)),
                CellValue::Null => None,
                _ => {
                    odd.store(true, Relaxed);
                    None
                }
            })
        };
        let by = |a: &Option<Vec<u8>>, b: &Option<Vec<u8>>| match self.desc {
            true => b.cmp(a),
            false => a.cmp(b),
        };
        let first = sort::first(n, take, key, by)?;
        let first: Option<Vec<u32>> = first.into_iter().map(|i| u32::try_from(i).ok()).collect();
        first.filter(|_| !odd.load(Relaxed))
    }

    /// The rows `p` keeps whose value has one of the codes `codes`.
    fn narrow(&self, p: &PredSet, codes: &[u32]) -> PredSet {
        let mut wanted = vec![false; self.values.values.len()];
        for c in codes {
            if let Some(w) = wanted.get_mut(*c as usize) {
                *w = true;
            }
        }
        let is = |c: u32| wanted.get(c as usize).copied().unwrap_or(false);
        let allowed = match self.lut.reads_itself() {
            true => wanted,
            false => (0u32..)
                .take(self.own.values.len())
                .map(|c| is(self.value_code(c)))
                .collect(),
        };
        let mut p = p.clone();
        p.narrow(Arc::clone(&self.own), Arc::new(allowed));
        p
    }
}

/// The first `take` places among those several threads read, and those equal to the last one.
struct Firsts {
    take: usize,
    /// No place after this one is wanted: some thread met `take` that are not after it.
    last: AtomicU64,
}

/// What one thread has kept so far.
#[derive(Default)]
struct Kept {
    of: Vec<(u64, u32)>,
    /// How many are held before those that are not wanted are left out.
    room: usize,
}

impl Firsts {
    fn new(take: usize) -> Firsts {
        Firsts {
            take,
            last: AtomicU64::new(u64::MAX),
        }
    }

    fn trim(&self, kept: &mut Vec<(u64, u32)>) {
        let take = self.take;
        let Some(at) = take.checked_sub(1).filter(|_| kept.len() > take) else {
            return;
        };
        // (blanks: many rows at the first place, and no order to look for)
        let best = kept.iter().map(|(p, _)| *p).min().unwrap_or(0);
        if kept.iter().filter(|(p, _)| *p == best).count() >= take {
            kept.retain(|(p, _)| *p == best);
            self.last.fetch_min(best, Relaxed);
            return;
        }
        kept.select_nth_unstable(at);
        if let Some((p, _)) = kept.get(at).copied() {
            kept.retain(|(x, _)| *x <= p);
            self.last.fetch_min(p, Relaxed);
        }
    }

    /// Keeps the rows of a block that may be among the first ones: `row` of the position of each of `places`.
    #[inline]
    fn offer(&self, kept: &mut Kept, places: &[u64], row: impl Fn(usize) -> u32) {
        let most = self.last.load(Relaxed);
        if places.iter().fold(true, |none, p| none & (*p > most)) {
            return;
        }
        for (j, p) in places.iter().enumerate() {
            if *p <= most {
                kept.of.push((*p, row(j)));
            }
        }
        if kept.of.len() >= kept.room.max(self.take.saturating_mul(2)).max(BLOCK) {
            self.trim(&mut kept.of);
            // (many equal places: they all stay)
            kept.room = kept.of.len().saturating_mul(2);
        }
    }

    /// Those of every thread, `parts` in the order of the rows.
    fn joined(&self, parts: impl Iterator<Item = Kept>) -> Vec<(u64, u32)> {
        let most = self.last.load(Relaxed);
        let all = parts.flat_map(|k| k.of).filter(|(p, _)| *p <= most);
        let mut all: Vec<(u64, u32)> = all.collect();
        self.trim(&mut all);
        all
    }
}

/// The positions of `0..n` whose place is not after the `take`-th's, each with its place, in no order.
/// `fill(from, out)` gives the places from `from` on, `first(from, to)` one that none of `from..to` is before
/// (0: not known): the tasks that may have the first ones are read first, and those that have none of them
/// are not. `None`: a worker failed.
fn first_places(
    n: usize,
    take: usize,
    threads: usize,
    fill: impl Fn(usize, &mut [u64]) + Sync,
    first: impl Fn(usize, usize) -> u64,
) -> Option<Vec<(u64, u32)>> {
    if take == 0 {
        return None;
    }
    let firsts = Firsts::new(take);
    let mut turns: Vec<(u64, usize)> = (0..n)
        .step_by(TASK)
        .map(|from| (first(from, from.saturating_add(TASK).min(n)), from))
        .collect();
    turns.sort_unstable();
    let task = |i: usize| {
        let (best, from) = turns.get(i).copied().unwrap_or((0, n));
        let to = from.saturating_add(TASK).min(n);
        let mut kept = Kept::default();
        if best > firsts.last.load(Relaxed) {
            return kept;
        }
        let mut places = [0u64; BLOCK];
        for start in (from..to).step_by(BLOCK) {
            let len = BLOCK.min(to - start);
            let Some(places) = places.get_mut(..len) else {
                break;
            };
            fill(start, places);
            // (the rows of a table are numbered in 32 bits)
            firsts.offer(&mut kept, places, |j| {
                u32::try_from(start.saturating_add(j)).unwrap_or(u32::MAX)
            });
        }
        firsts.trim(&mut kept.of);
        kept
    };
    let tasks = turns.len();
    let parts = match threads {
        0 | 1 => (0..tasks).map(task).collect(),
        _ => scan::pool::map(tasks, task)?,
    };
    // (in the order of the rows, not of the turns)
    let mut parts: Vec<(usize, Kept)> = turns.iter().map(|(_, from)| *from).zip(parts).collect();
    parts.sort_unstable_by_key(|(from, _)| *from);
    Some(firsts.joined(parts.into_iter().map(|(_, k)| k)))
}

/// What `near(ids, first, out)` reads of the rows one after the other, or `alone` of one row, for the rows
/// `rows` from `from` on that `out` has room for: rows close to one another are unpacked together.
#[inline]
fn read_listed<C: Copy>(
    rows: &[u32],
    from: usize,
    out: &mut [u32],
    col: C,
    near: impl Fn(C, usize, &mut [u32]),
    alone: impl Fn(C, usize) -> u32,
) {
    let some = rows.get(from..from.saturating_add(out.len())).unwrap_or(&[]);
    let (Some(first), Some(last)) = (some.first(), some.last()) else {
        return;
    };
    let (first, span) = (*first as usize, last.wrapping_sub(*first) as usize);
    if span < some.len().saturating_mul(4) && some.is_sorted() {
        let mut all = [0u32; 4 * BLOCK];
        if let Some(all) = all.get_mut(..span.saturating_add(1)) {
            near(col, first, all);
            for (o, r) in out.iter_mut().zip(some) {
                *o = all.get((*r as usize).wrapping_sub(first)).copied().unwrap_or(0);
            }
            return;
        }
    }
    for (o, r) in out.iter_mut().zip(some) {
        *o = alone(col, *r as usize);
    }
}

/// The rows `rows` from `from` on that `out` has room for: `read` of the code of `own` in each.
#[inline]
fn read_rows<T>(own: &ColData, rows: &[u32], from: usize, out: &mut [T], read: impl Fn(u32) -> T) {
    let col = own.codes.col();
    let some = rows.get(from..from.saturating_add(out.len())).unwrap_or(&[]);
    let (Some(first), Some(last)) = (some.first(), some.last()) else {
        return;
    };
    let (first, span) = (*first as usize, last.wrapping_sub(*first) as usize);
    if span < some.len().saturating_mul(4) && some.is_sorted() {
        // (rows close to one another are unpacked together)
        let mut buf = Vec::new();
        let near = col.block(first, span.saturating_add(1), &mut buf);
        for (o, r) in out.iter_mut().zip(some) {
            *o = read(near.get((*r as usize).wrapping_sub(first)).copied().unwrap_or(0));
        }
        return;
    }
    for (o, r) in out.iter_mut().zip(some) {
        *o = read(col.get(*r as usize));
    }
}

/// The places of the rows of a table by a compressed column of numbers, told by the data id of each row: no
/// code is looked up, and a column whose ids rise with its values has their order in them.
struct RowPlaces<'a> {
    ids: &'a scan::Packed,
    of: NumberPlaces<'a>,
}

/// The places of numbers by their data ids.
struct NumberPlaces<'a> {
    by: ById<'a>,
    desc: bool,
    /// A NaN was read.
    odd: AtomicBool,
}

impl<'a> NumberPlaces<'a> {
    fn new(by: ById<'a>, desc: bool) -> NumberPlaces<'a> {
        NumberPlaces {
            by,
            desc,
            odd: AtomicBool::new(false),
        }
    }

    /// Those of the values of a loaded column, whose ids follow the codes ([`NumberPlaces::of_codes`]). `None`: another column.
    fn loaded(k: &'a OrderKey) -> Option<NumberPlaces<'a>> {
        let values = &k.values.values;
        let by = values
            .numbers_by_id()
            .filter(|_| matches!(values.held(), HeldAs::Numbers(_)))?;
        let by = if k.values.rises() { ById::Rising } else { by };
        Some(NumberPlaces::new(by, k.desc))
    }

    /// The places of the values of `codes`, which are read over.
    #[inline]
    fn of_codes(&self, codes: &mut [u32], out: &mut [u64]) {
        codes.iter_mut().for_each(|c| *c = c.wrapping_add(NULL_DATA_ID));
        self.of_ids(codes, out);
    }

    /// The places of the ids `ids`.
    #[inline]
    fn of_ids(&self, ids: &[u32], out: &mut [u64]) {
        let blank = |id: u32| id < FIRST_DATA_ID;
        match self.by {
            ById::Rising => {
                for (o, id) in out.iter_mut().zip(ids) {
                    *o = if blank(*id) { 0 } else { u64::from(*id) };
                }
            }
            ById::Reals(all) => {
                let mut odd = false;
                for (o, id) in out.iter_mut().zip(ids) {
                    *o = match all.get(id.wrapping_sub(FIRST_DATA_ID) as usize) {
                        Some(b) => {
                            let x = f64::from_le_bytes(*b);
                            odd |= x.is_nan();
                            place_of_double(x)
                        }
                        None => 0,
                    };
                }
                if odd {
                    self.odd.store(true, Relaxed);
                }
            }
            ById::Shorts(all) => {
                for (o, id) in out.iter_mut().zip(ids) {
                    *o = match all.get(id.wrapping_sub(FIRST_DATA_ID) as usize) {
                        Some(b) => place_of_whole(i64::from(i32::from_le_bytes(*b))),
                        None => 0,
                    };
                }
            }
            ById::Wholes(all) => {
                for (o, id) in out.iter_mut().zip(ids) {
                    *o = match all.get(id.wrapping_sub(FIRST_DATA_ID) as usize) {
                        Some(b) => place_of_whole(i64::from_le_bytes(*b)),
                        None => 0,
                    };
                }
            }
        }
        if self.desc {
            out.iter_mut().for_each(|o| *o = !*o);
        }
    }
}

impl<'a> RowPlaces<'a> {
    fn of(k: &'a OrderKey) -> Option<RowPlaces<'a>> {
        let ids = k.values.codes.col_packed().filter(|_| k.lut.reads_itself())?;
        k.values.values.ready().then_some(())?;
        let by = k.values.values.numbers_by_id()?;
        // (numbers that rise as they are met do with their ids; no value is numbered to know how many there are)
        let many = || k.values.values.len_at_most() > ids.rows() / ROWS_PER_KEPT;
        let rising = matches!(by, ById::Rising) || many() && k.values.rising_ids().is_some();
        let by = if rising { ById::Rising } else { by };
        Some(RowPlaces {
            ids,
            of: NumberPlaces::new(by, k.desc),
        })
    }

    /// The places of the rows from `from` on, into `out` ([`BLOCK`] at most).
    fn fill(&self, from: usize, out: &mut [u64]) {
        let mut ids = [0u32; BLOCK];
        let ids = ids.get_mut(..out.len()).unwrap_or(&mut []);
        self.ids.fill_ids(from, ids);
        self.of.of_ids(ids, out);
    }

    /// The first place a row of `from..to`, rows of one task, may have, by the ids of its zones.
    fn first(&self, from: usize, to: usize) -> u64 {
        self.ends(from, to).map_or(0, |(least, _)| least)
    }

    /// The first and the last place rows of `from..to` may have, by the ids of their zones; `None`: not known.
    fn ends(&self, from: usize, to: usize) -> Option<(u64, u64)> {
        if !matches!(self.of.by, ById::Rising) {
            return None;
        }
        let place = |id: u32| {
            let own = if id < FIRST_DATA_ID { 0 } else { u64::from(id) };
            if self.of.desc { !own } else { own }
        };
        let (mut best, mut last) = (u64::MAX, 0u64);
        let mut at = from;
        while at < to {
            let (si, first, rows) = self.ids.segment_at(at)?;
            let zones = self.ids.zones(si);
            let end = first.saturating_add(rows).min(to);
            let (a, b) = (at.saturating_sub(first), end.saturating_sub(first));
            let some = zones.get(a / scan::ZONE_ROWS..b.div_ceil(scan::ZONE_ROWS))?;
            if some.is_empty() || end <= at {
                return None;
            }
            for (lo, hi) in some {
                let (a, b) = (place(*lo), place(*hi));
                (best, last) = (best.min(a.min(b)), last.max(a.max(b)));
            }
            at = end;
        }
        Some((best, last))
    }
}

/// The rows held, in the place of the table `of`.
fn held(of: &Expr) -> Expr {
    Expr::Name {
        name: HELD.into(),
        quoted: false,
        span: of.span(),
    }
}

/// Whether `e` reads a variable, or may.
fn reads_name(e: &Expr) -> bool {
    match e {
        Expr::Number { .. }
        | Expr::Str { .. }
        | Expr::Bool { .. }
        | Expr::Date { .. }
        | Expr::Column { .. } => false,
        Expr::Unary { operand, .. } => reads_name(operand),
        Expr::Binary { lhs, rhs, .. } => reads_name(lhs) || reads_name(rhs),
        Expr::Call { args, .. } => args.iter().flatten().any(reads_name),
        _ => true,
    }
}

/// `RELATED(e)`.
fn related(e: &Expr) -> Expr {
    Expr::Call {
        name: "RELATED".into(),
        name_span: e.span(),
        args: vec![Some(e.clone())],
        span: e.span(),
    }
}

/// `TOPN`'s and `TOPNSKIP`'s source, one wrapper at a time: `SELECTCOLUMNS` or `ADDCOLUMNS`, the table it
/// reads and its columns by name.
struct Wrapper<'e> {
    name: &'static str,
    args: &'e [Option<Expr>],
    of: &'e Expr,
    items: Vec<(&'e str, &'e Expr)>,
}

impl<'e> Wrapper<'e> {
    fn of(e: &'e Expr) -> Option<Wrapper<'e>> {
        let Expr::Call { name, args, .. } = e else {
            return None;
        };
        let name = ["SELECTCOLUMNS", "ADDCOLUMNS"]
            .into_iter()
            .find(|f| name.eq_ignore_ascii_case(f))?;
        let of = arg(args, 0)?;
        let mut items = Vec::new();
        let mut rest = args.iter().skip(1);
        while let Some(a) = rest.next() {
            match a.as_ref()? {
                Expr::Str { value, .. } => items.push((value.as_str(), rest.next()?.as_ref()?)),
                e @ Expr::Column { name: c, .. } if name == "SELECTCOLUMNS" => items.push((c.as_str(), e)),
                _ => return None,
            }
        }
        (!items.is_empty()).then_some(Wrapper {
            name,
            args,
            of,
            items,
        })
    }
}

impl Engine<'_, '_> {
    /// `source` without rows that are not among its first `n` in the order of `keys` (the rows that tie with
    /// the last included), in the order it lists them. `None`: another source or order, or too few rows
    /// for it to matter.
    pub(in crate::preview::general) fn first_listed(
        &mut self,
        n: f64,
        source: &Expr,
        keys: &[(&Expr, bool)],
        s: &Scope,
    ) -> Result<Option<Tab>, Fail> {
        if off() || self.store.is_none() || keys.is_empty() || n >= u32::MAX as f64 {
            return Ok(None);
        }
        let keys: Vec<(Expr, bool)> = keys.iter().map(|(e, d)| ((*e).clone(), *d)).collect();
        let t = self.fewer_rows(
            &mut Part::first((n as usize).max(1)),
            source,
            &keys,
            Vec::new(),
            s,
            0,
        )?;
        if t.is_some() {
            hit();
        }
        Ok(t)
    }

    /// [`Engine::first_listed`] for the rows `part` wants. `checked`: expressions of the rows of `source` that must
    /// have a value in each of them, for what is made of the first ones alone to be what the whole list gives.
    fn fewer_rows(
        &mut self,
        part: &mut Part,
        source: &Expr,
        keys: &[(Expr, bool)],
        checked: Vec<Expr>,
        s: &Scope,
        depth: usize,
    ) -> Result<Option<Tab>, Fail> {
        if depth >= MAX_WRAPPERS {
            return Ok(None);
        }
        let deeper = depth.saturating_add(1);
        let Some(w) = Wrapper::of(source) else {
            return match source {
                // (what the keys read of variables may be another one where the source is defined)
                Expr::Name { .. }
                    if !keys.iter().any(|(e, _)| reads_name(e)) && !checked.iter().any(reads_name) =>
                {
                    let mut later = Some(checked);
                    self.where_defined(source, s, |eng, of, s| {
                        let checked = later.take().unwrap_or_default();
                        match of {
                            Expr::Name { .. } => eng.fewer_of_table(part, of, keys, &checked, s),
                            _ => eng.fewer_rows(part, of, keys, checked, s, deeper),
                        }
                    })
                }
                Expr::Call { name, args, .. }
                    if name.eq_ignore_ascii_case("SUMMARIZE") && checked.is_empty() && part.plain() =>
                {
                    self.fewer_groups(part.upto(), args, keys, s, deeper)
                }
                _ => self.fewer_of_table(part, source, keys, &checked, s),
            };
        };
        let mut within = Vec::with_capacity(checked.len());
        for e in &checked {
            let Some(e) = self.of_wrapped(e, &w, 0) else {
                return Ok(None);
            };
            within.push(e);
        }
        for (_, e) in &w.items {
            if self.never_fails(e) {
                continue;
            }
            // (a text made has the spelling of the first row that has it)
            match self.type_in(e, &[]) {
                None | Some(DataType::String) => return Ok(None),
                Some(_) => within.push((*e).clone()),
            }
        }
        let mut inner = Vec::with_capacity(keys.len());
        for (e, desc) in keys {
            let Some(e) = self.of_wrapped(e, &w, 0) else {
                return Ok(None);
            };
            inner.push((e, *desc));
        }
        let Some(t) = self.fewer_rows(part, w.of, &inner, within, s, deeper)? else {
            return Ok(None);
        };
        self.over_held(w.name, w.args, t, s)
    }

    /// The table function `name` of `args`, its first argument the table `t`.
    fn over_held(
        &mut self,
        name: &str,
        args: &[Option<Expr>],
        t: Tab,
        s: &Scope,
    ) -> Result<Option<Tab>, Fail> {
        let mut env = s.env.clone();
        env.push((HELD.into(), Bind::T(t)));
        let mut args = args.to_vec();
        if let Some(Some(a)) = args.first_mut() {
            *a = held(a);
        }
        self.table_function(name, &args, &Scope { env: &env, ..*s })
    }

    /// [`Engine::fewer_rows`] of `SUMMARIZE(table, columns…)`: the groups of the first rows, as many rows as it
    /// takes for `take` groups.
    fn fewer_groups(
        &mut self,
        take: usize,
        args: &[Option<Expr>],
        keys: &[(Expr, bool)],
        s: &Scope,
        depth: usize,
    ) -> Result<Option<Tab>, Fail> {
        let Some(of) = arg(args, 0) else {
            return Ok(None);
        };
        let Some(t) = self.table_named(of, s, 0) else {
            return Ok(None);
        };
        let mut groups = Vec::new();
        for a in args.iter().skip(1) {
            match a.as_ref().and_then(|a| self.col_ref(a)) {
                Some(c) => groups.push(c),
                None => return Ok(None),
            }
        }
        // (a column of the groups, or of a table the rows are related to)
        let mut inner = Vec::with_capacity(keys.len());
        for (e, desc) in keys {
            let Some(c) = self.col_ref(e).filter(|c| groups.contains(c)) else {
                return Ok(None);
            };
            let e = match self.col_table(c)? == t {
                true => e.clone(),
                false => related(e),
            };
            inner.push((e, *desc));
        }
        for times in [2usize, 32] {
            let rows = take.saturating_mul(times).saturating_add(MORE_ROWS);
            let Some(first) = self.fewer_rows(&mut Part::first(rows), of, &inner, Vec::new(), s, depth)?
            else {
                return Ok(None);
            };
            // (the first rows and no other: a group of another may come before some that are not there)
            let env = [&s.env[..], &[(HELD.into(), Bind::T(first))]].concat();
            let order: Vec<(&Expr, bool)> = inner.iter().map(|(e, d)| (e, *d)).collect();
            let first = self.top_n_of(rows as f64, &held(of), &order, &Scope { env: &env, ..*s })?;
            let all = first.len() < rows;
            let Some(found) = self.over_held("SUMMARIZE", args, first, s)? else {
                return Ok(None);
            };
            if all || found.len() >= take {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    /// [`Engine::fewer_groups`] of a `SUMMARIZE` ordered by a column of many values: before its groups are made
    /// by value.
    fn first_summarized(
        &mut self,
        take: usize,
        args: &[Option<Expr>],
        keys: &[(&Expr, bool)],
        s: &Scope,
    ) -> Result<Option<Tab>, Fail> {
        let t = arg(args, 0).and_then(|of| self.table_named(of, s, 0));
        let first = keys.first().and_then(|(e, _)| self.col_ref(e));
        let (Some(t), Some(first)) = (t, first) else {
            return Ok(None);
        };
        let rows = self.rows(t)?;
        if rows < MIN_ROWS || self.col(first)?.values.len() < rows / ROWS_PER_VALUE {
            return Ok(None);
        }
        let keys: Vec<(Expr, bool)> = keys.iter().map(|(e, d)| ((*e).clone(), *d)).collect();
        let found = self.fewer_groups(take, args, &keys, s, 0)?;
        if found.is_some() {
            hit();
        }
        Ok(found)
    }

    /// `TOPN(n, SUMMARIZECOLUMNS(columns of one table…, filters…), keys…)`, a table visual of the rows of a
    /// fact: by its first rows ([`Engine::fewer_groups`]). `None`: another source, or groups that tie on every
    /// key, whose order is that of the whole grouping.
    pub(in crate::preview::general) fn first_details(
        &mut self,
        n: f64,
        source: &Expr,
        keys: &[(&Expr, bool)],
        s: &Scope,
    ) -> Result<Option<Tab>, Fail> {
        if off() || self.store.is_none() || !(1.0..=MOST_DETAILS).contains(&n) {
            return Ok(None);
        }
        let Expr::Call { name, args, span, .. } = source else {
            return Ok(None);
        };
        if name.eq_ignore_ascii_case("SUMMARIZE") {
            return self.first_summarized(n as usize, args, keys, s);
        }
        if !s.fc.filters.is_empty() {
            return Ok(None);
        }
        if !name.eq_ignore_ascii_case("SUMMARIZECOLUMNS") || !self.groups.is_empty() || !s.rc.is_empty() {
            return Ok(None);
        }
        let (mut columns, mut filters, mut table) = (Vec::new(), Vec::new(), None);
        for a in args {
            match a {
                Some(e @ Expr::Column { .. }) if filters.is_empty() => {
                    let Some(c) = self.col_ref(e) else {
                        return Ok(None);
                    };
                    let t = self.col_table(c)?;
                    if *table.get_or_insert(t) != t {
                        return Ok(None);
                    }
                    columns.push(a.clone());
                }
                Some(Expr::Call { name, .. })
                    if ["FILTER", "TREATAS", "KEEPFILTERS"]
                        .iter()
                        .any(|f| name.eq_ignore_ascii_case(f)) =>
                {
                    filters.push(a.clone());
                }
                _ => return Ok(None),
            }
        }
        let Some(t) = table else {
            return Ok(None);
        };
        // (many groups: the others are made as fast whole)
        let rows = self.rows(t)?;
        let first = keys.first().and_then(|(e, _)| self.col_ref(e));
        let Some(first) = first.filter(|_| rows >= MIN_ROWS && !self.hides_blank(t)) else {
            return Ok(None);
        };
        if self.has_blank_row(t)? || self.col(first)?.values.len() < rows / ROWS_PER_VALUE {
            return Ok(None);
        }
        let Some(of) = self.tabs.get(t).map(|t| t.name.clone()) else {
            return Ok(None);
        };
        let mut of = Expr::Name {
            name: of,
            quoted: true,
            span: *span,
        };
        if !filters.is_empty() {
            of = Expr::Call {
                name: "CALCULATETABLE".into(),
                name_span: *span,
                args: std::iter::once(Some(of)).chain(filters).collect(),
                span: *span,
            };
            // (without a value, the groups of a table are not those a filter of another one leaves)
            let Expr::Call { args, .. } = &of else {
                return Ok(None);
            };
            if self.calc_ctx(args, s)?.filters.iter().any(|f| f.table != t) {
                return Ok(None);
            }
        }
        let args: Vec<Option<Expr>> = std::iter::once(Some(of)).chain(columns).collect();
        let owned: Vec<(Expr, bool)> = keys.iter().map(|(e, d)| ((*e).clone(), *d)).collect();
        let Some(found) = self.fewer_groups(n as usize, &args, &owned, s, 0)? else {
            return Ok(None);
        };
        let Tab::Tuples { cols, rows, .. } = &found else {
            return Ok(None);
        };
        let mut at = Vec::with_capacity(keys.len());
        for (e, _) in keys {
            let c = self.col_ref(e);
            match cols.iter().position(|x| x.lin.is_some() && x.lin == c) {
                Some(p) => at.push(p),
                None => return Ok(None),
            }
        }
        let env = [&s.env[..], &[(HELD.into(), Bind::T(found.clone()))]].concat();
        let top = self.top_n_of(n, &held(source), keys, &Scope { env: &env, ..*s })?;
        let (Tab::Tuples { rows: top, .. }, _) = (&top, rows) else {
            return Ok(None);
        };
        let lang = self.lang;
        let tie = |a: &Vec<V>, b: &Vec<V>| {
            at.iter().all(|p| match (a.get(*p), b.get(*p)) {
                (Some(a), Some(b)) => sort_cmp(lang, a, b).is_eq(),
                _ => true,
            })
        };
        if top.windows(2).any(|w| matches!(w, [a, b] if tie(a, b))) {
            return Ok(None);
        }
        hit();
        Ok(Some(found))
    }

    /// The table and the body an iterator over `src`, `SELECTCOLUMNS` or `ADDCOLUMNS` of the rows of a table
    /// of the model, may read instead: the body written over the rows themselves.
    pub(in crate::preview::general) fn behind_columns(
        &mut self,
        src: &Expr,
        body: Option<&Expr>,
        s: &Scope,
    ) -> Option<(Expr, Option<Expr>)> {
        if off() || self.store.is_none() {
            return None;
        }
        let w = Wrapper::of(src)?;
        if w.name == "SELECTCOLUMNS" && !self.names_once(&w) {
            return None;
        }
        let t = self.table_named(w.of, s, 0)?;
        if self.rows(t).ok()? < MIN_ROWS || !w.items.iter().all(|(_, e)| self.never_fails(e)) {
            return None;
        }
        // (a name twice is an error the function tells)
        if w.name == "ADDCOLUMNS" {
            let own = self.tabs.get(t).map(|t| t.cols.clone()).unwrap_or_default();
            let taken = |n: &str| {
                let mut own = own.iter().filter_map(|c| self.cols.get(*c));
                own.any(|c| c.name.eq_ignore_ascii_case(n))
            };
            if !self.names_once(&w) || w.items.iter().any(|(n, _)| taken(n)) {
                return None;
            }
        }
        let body = match body {
            Some(b) => {
                let b = self.of_wrapped(b, &w, 0)?;
                // (an iterator refuses other values of a table's columns as it does not a model's)
                let ty = self.type_in(&b, &[]);
                let number = matches!(ty, Some(DataType::Int64 | DataType::Double | DataType::Decimal));
                Some(number.then_some(b)?)
            }
            None => None,
        };
        hit();
        Some((w.of.clone(), body))
    }

    fn names_once(&self, w: &Wrapper<'_>) -> bool {
        let mut names: Vec<String> = w.items.iter().map(|(n, _)| n.to_lowercase()).collect();
        names.sort_unstable();
        names.windows(2).all(|w| !matches!(w, [a, b] if a == b))
    }

    /// Whether `e` gives every row of a table a value, or none of them: a column, `RELATED` of one, a
    /// constant, and sums and products of numbers.
    fn never_fails(&mut self, e: &Expr) -> bool {
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Bool { .. } | Expr::Date { .. } => true,
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => self.measure_def(table.as_deref(), name).is_none(),
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("RELATED") => {
                matches!(args.as_slice(), [Some(c @ Expr::Column { .. })] if self.never_fails(c))
            }
            _ => self.only_numbers(e, 0),
        }
    }

    /// Whether `e` adds and multiplies decimal and whole numbers alone. (Currency may be too large.)
    fn only_numbers(&mut self, e: &Expr, depth: usize) -> bool {
        if depth > 64 {
            return false;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Number { .. } => true,
            Expr::Column { table: Some(_), .. } => {
                let c = self.col_ref(e);
                let ty = c.and_then(|c| self.col_type(c));
                matches!(ty, Some(DataType::Int64 | DataType::Double))
            }
            Expr::Unary { op, operand, .. } => op == "-" && self.only_numbers(operand, d),
            Expr::Binary { op, lhs, rhs, .. } => {
                matches!(op.as_str(), "+" | "-" | "*")
                    && self.only_numbers(lhs, d)
                    && self.only_numbers(rhs, d)
            }
            Expr::Call { name, args, .. } => {
                let divides = name.eq_ignore_ascii_case("DIVIDE") && args.len() == 2;
                let related = name.eq_ignore_ascii_case("RELATED") && args.len() == 1;
                (divides || related)
                    && args
                        .iter()
                        .all(|a| a.as_ref().is_some_and(|a| self.only_numbers(a, d)))
            }
            _ => false,
        }
    }

    /// The expression `e` of the rows of `w` as one of the rows it reads; `None`: it reads something else.
    fn of_wrapped(&mut self, e: &Expr, w: &Wrapper<'_>, depth: usize) -> Option<Expr> {
        if depth > 64 {
            return None;
        }
        let d = depth.saturating_add(1);
        let mut out = e.clone();
        match &mut out {
            Expr::Column { .. } => return self.key_within(e, w),
            Expr::Number { .. }
            | Expr::Str { .. }
            | Expr::Bool { .. }
            | Expr::Date { .. }
            | Expr::Name { .. } => {}
            Expr::Unary { operand, .. } => **operand = self.of_wrapped(operand, w, d)?,
            Expr::Binary { lhs, rhs, .. } => {
                **lhs = self.of_wrapped(lhs, w, d)?;
                **rhs = self.of_wrapped(rhs, w, d)?;
            }
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                let related = up == "RELATED" && w.name == "ADDCOLUMNS";
                if !related && !pure_function(&up, args.len()) {
                    return None;
                }
                for (i, a) in args.iter_mut().enumerate() {
                    if let Some(a) = a
                        && !word_argument(&up, i)
                        && !related
                    {
                        *a = self.of_wrapped(a, w, d)?;
                    }
                }
            }
            _ => return None,
        }
        Some(out)
    }

    /// The order key `e` of the rows of `w` as one of the rows it reads.
    fn key_within(&mut self, e: &Expr, w: &Wrapper<'_>) -> Option<Expr> {
        let Expr::Column {
            table,
            name,
            variation: None,
            ..
        } = e
        else {
            return None;
        };
        if self.measure_def(table.as_deref(), name).is_some() {
            return None;
        }
        match table {
            None => match w.items.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
                Some((_, item)) => Some((*item).clone()),
                None => (w.name == "ADDCOLUMNS").then(|| e.clone()),
            },
            Some(t) => {
                let c = self.col_id(t, name)?;
                let same = |x: &Expr| match x {
                    Expr::Column {
                        table: Some(t),
                        name,
                        variation: None,
                        ..
                    } => self.col_id(t, name) == Some(c),
                    _ => false,
                };
                (w.name == "ADDCOLUMNS" || w.items.iter().any(|(_, x)| same(x))).then(|| e.clone())
            }
        }
    }

    /// [`Engine::fewer_rows`] of the rows of a table of the model.
    fn fewer_of_table(
        &mut self,
        part: &mut Part,
        source: &Expr,
        keys: &[(Expr, bool)],
        checked: &[Expr],
        s: &Scope,
    ) -> Result<Option<Tab>, Fail> {
        // (what the order names first: a source read for nothing is read twice)
        let Some(t) = self.table_named(source, s, 0) else {
            return Ok(None);
        };
        let n = self.rows(t)?;
        if n < MIN_ROWS || !part.worth(n) {
            return Ok(None);
        }
        // (their relationships are those of the context around the list, not of its source's)
        let mut order = Vec::with_capacity(keys.len());
        for (e, desc) in keys {
            if !order.is_empty()
                && part.plain()
                && !part.deep()
                && let Some(k) = self.later_key(e, *desc, t)
            {
                order.push(k);
                continue;
            }
            match self.order_by(e, *desc, t, s)? {
                Some(k) => order.push(k),
                None => return Ok(None),
            }
        }
        if !self.ordered_as_first(part, &order, t)? {
            return Ok(None);
        }
        // (a key that fails in a row left out is the list's error all the same)
        let mut told = Vec::with_capacity(checked.len());
        for ((e, _), k) in keys.iter().zip(&order) {
            if matches!(k, OrderBy::Made(..)) && !self.only_numbers(e, 0) {
                told.push(e);
            }
        }
        let mut programs = Vec::with_capacity(checked.len());
        for e in checked.iter().chain(told) {
            match self.row_program(e, t, s)? {
                Some(p) => programs.push(p),
                None => return Ok(None),
            }
        }
        let Some(source) = self.rows_source(source, s, 0)? else {
            return Ok(None);
        };
        let found = match &source {
            Source::Seen(fc) => {
                let traced = self.tracing();
                if traced {
                    self.trace_begin(trace::Kind::Rows, t, &[], &[], &fc.filters);
                }
                let r = self.part_in(t, fc, &order, part, &programs);
                if traced {
                    let found = r.as_ref().ok().and_then(Option::as_ref);
                    self.trace_end(found.is_some(), found.map(Vec::len));
                }
                r?
            }
            Source::Listed(rows) if !all_told(&programs, n, Some(rows)) => None,
            Source::Listed(rows) => match self.part_among(rows, &order, part)? {
                Some(first) => Some(first),
                None => {
                    return Ok(Some(Tab::Rows {
                        table: t,
                        rows: Arc::clone(rows),
                        ext: None,
                    }));
                }
            },
        };
        Ok(found.map(|rows| Tab::rows_of(t, rows)))
    }

    /// The rows of `t`, those of `rows` or (none) those visible in `fc`, that hold the `take` after the first `skip`
    /// by `keys`, columns of the table or of those it leads to (`true`: from the last value), with every row that
    /// ties with one of them, in the order of the table; how many rows are before all of these; and whether some that tie were
    /// left out, which `ties` allows: rows that tie are then wanted in the order of the table, or the other way round (`true`).
    /// `None`: they are not found so, or are most of the rows.
    pub(in crate::preview::general) fn rows_in_order(
        &mut self,
        t: TabId,
        (fc, rows): (&FCtx, Option<&[u32]>),
        keys: &[(ColId, bool)],
        (skip, take, ties): (usize, usize, Option<bool>),
    ) -> Result<Option<(Vec<u32>, usize, bool)>, Fail> {
        let mut part = Part::page(skip, take).with_ties(ties);
        let n = rows.map_or(self.rows(t)?, <[u32]>::len);
        if off() || self.store.is_none() || n < MIN_ROWS || !part.worth(n) {
            return Ok(None);
        }
        // (what orders the rows of a table just imported is read as it came; the other keys decide among those that tie)
        if let (Some(key), None, 0) = (keys.first(), rows, skip)
            && self.col_table(key.0)? == t
            && self.pred(fc, t)?.is_none()
            && let Some(found) = self.first_as_read(*key, take)?
        {
            hit();
            return Ok(Some((found, 0, false)));
        }
        let mut order = Vec::with_capacity(keys.len());
        for (c, desc) in keys {
            let related = self.col_table(*c)? != t;
            // (nobody read it yet: in the rows that tie alone)
            let few = !order.is_empty() && !related && part.plain() && !part.deep();
            if few && (self.unread_column(*c) || self.may_be_shown_as_read(*c)) {
                order.push(OrderBy::Unread(*c, *desc));
                continue;
            }
            match self.column_key(*c, related, *desc, t, fc)? {
                Some(k) if !k.lut.numbers_rows() => order.push(OrderBy::Column(Box::new(k))),
                _ => return Ok(None),
            }
        }
        let found = match rows {
            Some(rows) => self.part_among(rows, &order, &mut part)?,
            None => self.part_in(t, fc, &order, &mut part, &[])?,
        };
        if found.is_some() {
            hit();
            part.found();
        }
        Ok(found.map(|rows| (rows, part.before(), part.leaves_some())))
    }

    /// The rows of `t` visible in `fc` that hold those `part` wants, in the order of the table.
    fn part_in(
        &mut self,
        t: TabId,
        fc: &FCtx,
        keys: &[OrderBy],
        part: &mut Part,
        checked: &[Program],
    ) -> Result<Option<Vec<u32>>, Fail> {
        let n = self.rows(t)?;
        if !part.is_cut_out(keys, n) {
            return self.first_rows_in(t, fc, keys, part.upto(), checked);
        }
        let rows = match self.pred(fc, t)? {
            Some(p) => Some(self.rows_of(&p)?),
            None => None,
        };
        if !all_told(checked, n, rows.as_deref()) {
            return Ok(None);
        }
        let Some(rows) = rows else {
            return Ok(match self.page_of_rows(n, None, keys, part)? {
                None if !part.deep() => self.first_rows_in(t, fc, keys, part.upto(), checked)?,
                found => found,
            });
        };
        Ok(Some(self.part_among(&rows, keys, part)?.unwrap_or(rows)))
    }

    /// The rows of `rows` that hold those `part` wants, in their order. `None`: all of them.
    fn part_among(
        &mut self,
        rows: &[u32],
        keys: &[OrderBy],
        part: &mut Part,
    ) -> Result<Option<Vec<u32>>, Fail> {
        match part.is_cut_out(keys, rows.len()) {
            true => match self.page_of_rows(rows.len(), Some(rows), keys, part)? {
                None if !part.deep() => self.first_among(rows, keys, part.upto()),
                found => Ok(found),
            },
            false => self.first_among(rows, keys, part.upto()),
        }
    }

    /// The table of the model whose rows `e` lists, if any, told without reading a row.
    fn table_named(&mut self, e: &Expr, s: &Scope, depth: usize) -> Option<TabId> {
        match e {
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                match s.env.iter().rev().find(|(n, _)| *n == lower) {
                    Some((_, Bind::T(Tab::Rows { table, ext: None, .. }))) => Some(*table),
                    Some((_, Bind::L(l))) => l.fact_table(),
                    Some(_) => None,
                    None => self.table_id(name),
                }
            }
            Expr::Call { name, args, .. } if depth < MAX_WRAPPERS => {
                let of = ["FILTER", "CALCULATETABLE", "ALL"];
                match of.iter().any(|f| name.eq_ignore_ascii_case(f)) {
                    true => self.table_named(arg(args, 0)?, s, depth.saturating_add(1)),
                    false => None,
                }
            }
            _ => None,
        }
    }

    /// The rows the table expression `e` lists, as what selects them; `None`: another expression.
    fn rows_source(&mut self, e: &Expr, s: &Scope, depth: usize) -> Result<Option<Source>, Fail> {
        if depth >= MAX_WRAPPERS {
            return Ok(None);
        }
        let deeper = depth.saturating_add(1);
        match e {
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                let bound = s.env.iter().rev().find(|(n, _)| *n == lower);
                Ok(match bound.map(|(_, b)| b) {
                    None => self.table_id(name).map(|_| Source::Seen(s.fc.child())),
                    Some(Bind::T(Tab::Rows { rows, ext: None, .. })) => {
                        Some(Source::Listed(Arc::clone(rows)))
                    }
                    Some(Bind::L(l)) => {
                        let l = std::rc::Rc::clone(l);
                        match self.force_lazy(&l)? {
                            Tab::Rows { rows, ext: None, .. } => Some(Source::Listed(rows)),
                            _ => None,
                        }
                    }
                    Some(_) => None,
                })
            }
            Expr::Call { name, args, .. } => {
                let Some(of) = arg(args, 0) else {
                    return Ok(None);
                };
                match name.to_ascii_uppercase().as_str() {
                    "CALCULATETABLE" => {
                        let fc = self.calc_ctx(args, s)?;
                        let inner = Scope {
                            fc: &fc,
                            rc: &[],
                            ..*s
                        };
                        self.rows_source(of, &inner, deeper)
                    }
                    "FILTER" => match self.filtered_rows(e, s)? {
                        Some((_, fc)) => Ok(Some(Source::Seen(fc))),
                        // (the general path lists them)
                        None => match self.table(e, s)? {
                            Tab::Rows { rows, ext: None, .. } => Ok(Some(Source::Listed(rows))),
                            _ => Ok(None),
                        },
                    },
                    // (`ALL` lists the blank row too, which no selection here does)
                    "ALL" if args.len() == 1 => match of {
                        Expr::Name { name, .. } => match self.table_id(name) {
                            Some(t) if !self.has_blank_row(t)? => Ok(Some(Source::Seen(FCtx {
                                rels: s.fc.rels.clone(),
                                ..FCtx::default()
                            }))),
                            _ => Ok(None),
                        },
                        _ => Ok(None),
                    },
                    _ => Ok(None),
                }
            }
            _ => Ok(None),
        }
    }

    /// The table and the filter context whose rows are those of `e`, a `FILTER` over the rows of a large
    /// table, or over a `CALCULATETABLE` of one where its condition reads the row alone. `None`: another
    /// expression, or a condition that is no filter.
    fn filtered_rows(&mut self, e: &Expr, s: &Scope) -> Result<Option<(TabId, FCtx)>, Fail> {
        let Some(t) = self.table_named(e, s, 0) else {
            return Ok(None);
        };
        if self.rows(t)? < MIN_ROWS {
            return Ok(None);
        }
        if let Some(kept) = self.kept_context(e, s)? {
            return Ok(Some(kept));
        }
        Ok(None)
    }

    /// The rows of a `FILTER` over a large table, read by the store ([`Engine::filtered_rows`]).
    pub(in crate::preview::general) fn listed_filtered(
        &mut self,
        e: &Expr,
        s: &Scope,
    ) -> Result<Option<Tab>, Fail> {
        if off() || self.store.is_none() {
            return Ok(None);
        }
        let Some((t, fc)) = self.filtered_rows(e, s)? else {
            return Ok(None);
        };
        hit();
        Ok(Some(Tab::rows_of(t, self.visible_rows(&fc, t)?)))
    }

    /// The expression `e` of a row of `t` alone, by blocks.
    fn row_program(&mut self, e: &Expr, t: TabId, s: &Scope) -> Result<Option<Program>, Fail> {
        match self.row_deps(s.fc, e, t, s.env, &mut Vec::new(), 0)? {
            true => self.block_program(e, t, s),
            false => Ok(None),
        }
    }

    /// The order key `e` of the rows of `t`.
    fn order_by(&mut self, e: &Expr, desc: bool, t: TabId, s: &Scope) -> Result<Option<OrderBy>, Fail> {
        if let Some(k) = self.order_key(e, desc, t, s.fc)? {
            return Ok(Some(OrderBy::Column(Box::new(k))));
        }
        let p = self.row_program(e, t, s)?;
        Ok(p.map(|p| OrderBy::Made(Box::new(p), desc)))
    }

    /// The columns `items` of the rows `t` of a table of the model, held by the codes of their values;
    /// `None`: some item is no column of theirs, or the rows are few.
    pub(in crate::preview::general) fn columns_of_rows(
        &mut self,
        t: &Tab,
        items: &[&Expr],
        s: &Scope,
    ) -> Result<Option<Tuples>, Fail> {
        let Tab::Rows {
            table,
            rows,
            ext: None,
        } = t
        else {
            return Ok(None);
        };
        if off() || self.store.is_none() || items.is_empty() {
            return Ok(None);
        }
        if let Some(held) = self.few_of_rows((*table, rows), items, s)? {
            return Ok(Some(Tuples::of_cols(held)));
        }
        if rows.len() < MIN_ROWS {
            return Ok(None);
        }
        let mut found = Vec::with_capacity(items.len());
        for e in items {
            match self.order_key(e, false, *table, s.fc)? {
                Some(k) => found.push(k),
                None => return Ok(None),
            }
        }
        self.tick(rows.len().saturating_mul(items.len()).div_ceil(BLOCK))?;
        let _codes = self.charge_bytes(
            &|| format!("the columns of {} rows", rows.len()),
            rows.len().saturating_mul(4).saturating_mul(items.len()),
        )?;
        hit();
        Ok(Some(Tuples::of_cols(
            found.iter().map(|k| codes_at(k, rows)).collect(),
        )))
    }

    /// The column `c` of the rows `rows` of the table `t` (`related`: of a table they lead to), held by the codes
    /// of its values.
    pub(in crate::preview::general) fn codes_of_rows(
        &mut self,
        (t, rows): (TabId, &[u32]),
        c: ColId,
        related: bool,
        fc: &FCtx,
    ) -> Result<Option<Held>, Fail> {
        if off() || self.store.is_none() {
            return Ok(None);
        }
        let Some(k) = self.column_key(c, related, false, t, fc)? else {
            return Ok(None);
        };
        self.tick(rows.len().div_ceil(BLOCK))?;
        let what = || format!("a column of {} rows", rows.len());
        let _codes = self.charge_bytes(&what, rows.len().saturating_mul(4))?;
        Ok(Some(codes_at(&k, rows)))
    }

    /// The order key `e` of the rows of `t`; `None`: not a column of theirs.
    fn order_key(&mut self, e: &Expr, desc: bool, t: TabId, fc: &FCtx) -> Result<Option<OrderKey>, Fail> {
        match self.column_named(e) {
            Some((c, related)) => self.column_key(c, related, desc, t, fc),
            None => Ok(None),
        }
    }

    /// The column of the model that `e` is, and whether it is `RELATED` of one.
    fn column_named(&mut self, e: &Expr) -> Option<(ColId, bool)> {
        let (e, related) = match e {
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("RELATED") => match args.as_slice() {
                [Some(e)] => (e, true),
                _ => return None,
            },
            e => (e, false),
        };
        let Expr::Column {
            table: Some(tn),
            name,
            variation: None,
            ..
        } = e
        else {
            return None;
        };
        if self.measure_def(Some(tn), name).is_some() {
            return None;
        }
        Some((self.col_id(tn, name)?, related))
    }

    /// The order key that the column `c` is.
    fn column_key(
        &mut self,
        c: ColId,
        related: bool,
        desc: bool,
        t: TabId,
        fc: &FCtx,
    ) -> Result<Option<OrderKey>, Fail> {
        if (self.col_table(c)? == t) == related {
            return Ok(None);
        }
        let values = self.col(c)?;
        let lut = match self.col_table(c)? == t {
            // (its own codes: how many there are is not asked of it)
            true => Some(Arc::new(Lut::own(c, values.values.len_at_most()))),
            false => self.group_lut(fc, t, c)?,
        };
        let Some(lut) = lut else {
            return Ok(None);
        };
        Ok(Some(OrderKey {
            column: c,
            values,
            own: self.col(lut.reads())?,
            lut,
            desc,
        }))
    }

    /// The rows of `t` visible in `fc` that are among the first `take` in the order of `keys`, with others
    /// it may be, in the order of the table.
    fn first_rows_in(
        &mut self,
        t: TabId,
        fc: &FCtx,
        keys: &[OrderBy],
        take: usize,
        checked: &[Program],
    ) -> Result<Option<Vec<u32>>, Fail> {
        let n = self.rows(t)?;
        if let Some(p) = self.pred(fc, t)? {
            if checked.is_empty()
                && let Some((OrderBy::Column(k), rest)) = keys.split_first()
                && let Some((rows, tied)) = self.first_kept(&p, k, take)?
            {
                // (rows at one place are in the order of the other keys)
                let keys = if tied { rest } else { keys };
                return Ok(Some(self.first_among(&rows, keys, take)?.unwrap_or(rows)));
            }
            // (one pass over the filters' columns, whatever the keys)
            let rows = self.rows_of(&p)?;
            if !all_told(checked, n, Some(&rows)) {
                return Ok(None);
            }
            return Ok(Some(self.first_among(&rows, keys, take)?.unwrap_or(rows)));
        }
        let Some((k, rest)) = keys.split_first() else {
            return Ok(None);
        };
        if !all_told(checked, n, None) {
            return Ok(None);
        }
        let k = match k {
            OrderBy::Column(k) => k.as_ref(),
            OrderBy::Unread(..) => return Ok(None),
            OrderBy::Made(p, desc) => {
                self.tick(n.div_ceil(BLOCK))?;
                self.trace_scanned(n);
                let odd = AtomicBool::new(false);
                let fill = |from: usize, out: &mut [u64]| {
                    let rows: Vec<u32> = (from..)
                        .map_while(|r| u32::try_from(r).ok())
                        .take(out.len())
                        .collect();
                    if !made_places(p, *desc, &rows, out) {
                        odd.store(true, Relaxed);
                    }
                };
                let found = first_places(n, take, scan::threads_for(n, 0), fill, |_, _| 0);
                let Some(found) = found.filter(|_| !odd.load(Relaxed)) else {
                    return Ok(None);
                };
                let mut rows: Vec<u32> = found.into_iter().map(|(_, r)| r).collect();
                rows.sort_unstable();
                return Ok(Some(self.first_among(&rows, keys, take)?.unwrap_or(rows)));
            }
        };
        let p = PredSet::all(n);
        // (as many as the rows, about, where they are not numbered yet)
        let many = k.values.values.len_at_most();
        // (as many rows to a value, about, tie with the last one wanted)
        // (values far apart in memory: the first ones are told from the values, one after the other)
        if (FAR_VALUES..=n / ROWS_PER_FAR_VALUE).contains(&many)
            && RowPlaces::of(k).is_some_and(|p| !matches!(p.of.by, ById::Rising))
            && let Some(rows) = self.first_by_values(&p, k, keys, take)?
        {
            return Ok(Some(rows));
        }
        if many.saturating_mul(TIES) >= n
            && let Some((rows, tied)) = self.first_by_ids(n, k, take)?
        {
            let first = match rest {
                [] => None,
                // (rows at one place are in the order of the other keys)
                _ => self.first_among(&rows, if tied { rest } else { keys }, take)?,
            };
            return Ok(Some(first.unwrap_or(rows)));
        }
        if many > FEW_VALUES {
            if let Some(rows) = self.first_by_values(&p, k, keys, take)? {
                return Ok(Some(rows));
            }
            let rows = self.rows_of(&p)?;
            return Ok(Some(self.first_among(&rows, keys, take)?.unwrap_or(rows)));
        }
        // the rows of each value
        self.tick_scan(n)?;
        self.trace_scanned(n);
        let Some(key) = scan::Key::new(vec![k.lut.part(&k.own)]) else {
            return Ok(None);
        };
        let threads = scan::threads_for(n, many.saturating_mul(8));
        let Some(counts) = scan::scan(&p.selection(), &key, None, threads, || scan::Counts::new(many)) else {
            return Ok(None);
        };
        let of = |c: &u32| counts.0.get(*c as usize).copied().unwrap_or(0);
        let count = |codes: &[u32]| usize::try_from(codes.iter().map(of).sum::<u64>()).unwrap_or(usize::MAX);
        // the values before the last one wanted, all of whose rows are kept, and that one
        let (mut before, mut last, mut left) = (Vec::new(), Vec::new(), take);
        for class in k.classes(self) {
            let rows = count(&class);
            if rows >= left {
                last = class;
                break;
            }
            left -= rows;
            before.extend(class);
        }
        if rest.is_empty() || count(&last) / ROWS_PER_KEPT <= left.saturating_add(LEFT) {
            before.append(&mut last);
            let rows = self.rows_of(&k.narrow(&p, &before))?;
            return Ok(Some(self.first_among(&rows, keys, take)?.unwrap_or(rows)));
        }
        let mut out = match count(&before) {
            0 => Vec::new(),
            _ => self.rows_of(&k.narrow(&p, &before))?,
        };
        let tied = self.rows_of(&k.narrow(&p, &last))?;
        out.extend(self.first_among(&tied, rest, left)?.unwrap_or(tied));
        out.sort_unstable();
        Ok(Some(out))
    }

    /// The rows `p` keeps, in the order of the table.
    fn rows_of(&mut self, p: &PredSet) -> Result<Vec<u32>, Fail> {
        let n = p.rows;
        self.tick_scan(n)?;
        self.trace_scanned(n);
        let _rows = self.charge_bytes(
            &move || format!("the rows of a list of a table of {n} rows"),
            n.saturating_mul(4),
        )?;
        Ok(scan::rows(&p.selection(), scan::threads_for(n, 0)))
    }

    /// The first rows of a whole table of `n` rows by `k`, read off the data ids of the rows
    /// ([`RowPlaces`]), those that tie with the last included, and whether all of them tie; `None`: not
    /// read so.
    fn first_by_ids(
        &mut self,
        n: usize,
        k: &OrderKey,
        take: usize,
    ) -> Result<Option<(Vec<u32>, bool)>, Fail> {
        let Some(places) = RowPlaces::of(k) else {
            return Ok(None);
        };
        self.tick_scan(n)?;
        self.trace_scanned(n);
        let threads = scan::threads_for(n, 0);
        let found = first_places(
            n,
            take,
            threads,
            |from, out: &mut [u64]| places.fill(from, out),
            |from, to| places.first(from, to),
        );
        let Some(found) = found.filter(|_| !places.of.odd.load(Relaxed)) else {
            return Ok(None);
        };
        let one = found.first().map(|(p, _)| *p);
        let tied = found.iter().all(|(p, _)| Some(*p) == one);
        let mut rows: Vec<u32> = found.into_iter().map(|(_, r)| r).collect();
        rows.sort_unstable();
        Ok(Some((rows, tied)))
    }

    /// The first `take` rows by `k` among those `p` keeps, with those that tie with the last, in the order of
    /// the table, and whether all of them tie: the rows are filtered and ordered in one pass, none listed
    /// but those kept so far. `None`: not told so.
    fn first_kept(
        &mut self,
        p: &PredSet,
        k: &OrderKey,
        take: usize,
    ) -> Result<Option<(Vec<u32>, bool)>, Fail> {
        let n = p.rows;
        let by_row = RowPlaces::of(k);
        let mut table = Vec::new();
        let places = match by_row {
            Some(_) => None,
            None => match Places::of(k, self) {
                Some(places) => Some(places),
                None => return Ok(None),
            },
        };
        let card = k.values.values.len_at_most();
        // (read off the values once each, where the rows are many more)
        let _table = match &places {
            Some(places) if card <= n / ROWS_PER_KEPT => {
                let held = self.charge_bytes(
                    &move || format!("the order of {card} values"),
                    card.saturating_mul(8),
                )?;
                table = scan::pool::filled(card, |from, out: &mut [u64]| {
                    for (at, out) in (from..).step_by(BLOCK).zip(out.chunks_mut(BLOCK)) {
                        places.fill(at, out);
                    }
                });
                Some(held)
            }
            _ => None,
        };
        self.tick_scan(n)?;
        self.trace_scanned(n);
        let firsts = Firsts::new(take.max(1));
        let own = k.own.codes.col();
        let block = |state: &mut (Kept, Vec<u32>, Vec<u64>), start: usize, rows: &[u32], len: usize| {
            let (kept, read, at) = state;
            at.resize(rows.len(), 0);
            match (&by_row, &places) {
                (Some(by), _) => {
                    by.ids.gather_ids(start, len, rows, read);
                    by.of.of_ids(read, at);
                }
                (None, Some(places)) => {
                    own.gather(start, len, rows, read);
                    k.lut.grouped(read);
                    match table.is_empty() {
                        true => at
                            .iter_mut()
                            .zip(read.iter())
                            .for_each(|(o, c)| *o = places.at(*c)),
                        false => at
                            .iter_mut()
                            .zip(read.iter())
                            .for_each(|(o, c)| *o = table.get(*c as usize).copied().unwrap_or(0)),
                    }
                }
                (None, None) => {}
            }
            firsts.offer(kept, at, |j| {
                let r = rows.get(j).map_or(start, |r| start.saturating_add(*r as usize));
                u32::try_from(r).unwrap_or(u32::MAX)
            });
        };
        let found = scan::kept_blocks(&p.selection(), scan::threads_for(n, 0), block);
        let odd = by_row
            .as_ref()
            .map(|p| &p.of.odd)
            .or(places.as_ref().map(|p| &p.odd));
        let Some(found) = found.filter(|_| !odd.is_some_and(|o| o.load(Relaxed))) else {
            return Ok(None);
        };
        let found = firsts.joined(found.into_iter().map(|(k, ..)| k));
        let one = found.first().map(|(p, _)| *p);
        let tied = found.iter().all(|(p, _)| Some(*p) == one);
        let mut rows: Vec<u32> = found.into_iter().map(|(_, r)| r).collect();
        rows.sort_unstable();
        Ok(Some((rows, tied)))
    }

    /// The first rows of a whole table by `k`, a column of many values: the rows of the first `take` values,
    /// each of which has one. `None`: not told so.
    fn first_by_values(
        &mut self,
        p: &PredSet,
        k: &OrderKey,
        rest: &[OrderBy],
        take: usize,
    ) -> Result<Option<Vec<u32>>, Fail> {
        let card = k.values.values.len();
        if !k.lut.reads_itself() || card / ROWS_PER_KEPT <= take {
            return Ok(None);
        }
        self.tick(card.div_ceil(BLOCK))?;
        let mut codes: Vec<u32> = match Places::of(k, self) {
            Some(places) => {
                let fill = |from: usize, out: &mut [u64]| places.fill(from, out);
                // (a code whose value is blank counts for none: one more is asked for each)
                let blanks = card.saturating_sub(k.values.nonblank());
                let wanted = take.saturating_add(blanks);
                let found = first_places(card, wanted, scan::threads_for(card, 0), fill, |_, _| 0);
                match found.filter(|_| !places.odd.load(Relaxed)) {
                    Some(found) => found.into_iter().map(|(_, c)| c).collect(),
                    None => return Ok(None),
                }
            }
            None => {
                let blanks = card.saturating_sub(k.values.nonblank());
                let code = |c: usize| u32::try_from(c).unwrap_or(0);
                match k.first_texts(self, card, take.saturating_add(blanks), code) {
                    Some(found) => found,
                    None => return Ok(None),
                }
            }
        };
        if !k.desc {
            codes.push(0);
        }
        let rows = self.rows_of(&k.narrow(p, &codes))?;
        if rows.len() < take {
            return Ok(None);
        }
        match self.first_among(&rows, rest, take)? {
            Some(first) => Ok(Some(first)),
            None => Ok(Some(rows)),
        }
    }

    /// The rows of `rows` that are among the first `take` in the order of `keys`, with others it may be, in
    /// the order `rows` has them. `None`: all of them, or an order that is not told so.
    fn first_among(&mut self, rows: &[u32], keys: &[OrderBy], take: usize) -> Result<Option<Vec<u32>>, Fail> {
        let few = take.saturating_add(LEFT);
        // (rows that tie on every key all stay)
        if rows.len() <= few || keys.is_empty() {
            return Ok(None);
        }
        // the positions in `rows`: those kept, and those that tie so far (none yet: all)
        let mut out: Vec<u32> = Vec::new();
        let mut tied: Option<Vec<u32>> = None;
        let mut left = take;
        for k in keys {
            let of_tied: Option<Vec<u32>> = tied
                .as_ref()
                .map(|t| t.iter().filter_map(|i| rows.get(*i as usize).copied()).collect());
            let some = of_tied.as_deref().unwrap_or(rows);
            self.tick_scan(some.len())?;
            let position = |j: u32| match &tied {
                Some(t) => t.get(j as usize).copied().unwrap_or(0),
                None => j,
            };
            let threads = scan::threads_for(some.len(), 0);
            // (a column read in these rows alone has them one after the other)
            let (held, own_rows): (OrderKey, Vec<u32>);
            let mut read_at = some;
            let k = match k {
                OrderBy::Column(k) => k.as_ref(),
                OrderBy::Unread(c, desc) => match self.key_among((*c, *desc), some)? {
                    Some((k, few)) => {
                        if few {
                            own_rows = (0u32..).take(some.len()).collect();
                            read_at = &own_rows;
                        }
                        held = k;
                        &held
                    }
                    None if tied.is_none() => return Ok(None),
                    None => break,
                },
                OrderBy::Made(p, desc) => {
                    let odd = AtomicBool::new(false);
                    let fill = |from: usize, out: &mut [u64]| {
                        let rows = some.get(from..from.saturating_add(out.len())).unwrap_or(&[]);
                        if !made_places(p, *desc, rows, out) {
                            odd.store(true, Relaxed);
                        }
                    };
                    let found = first_places(some.len(), left, threads, fill, |_, _| 0);
                    match found.filter(|_| !odd.load(Relaxed)) {
                        Some(found) => {
                            // (the rows that tie with the last are left to the selection)
                            out.extend(found.into_iter().map(|(_, j)| position(j)));
                            tied = Some(Vec::new());
                        }
                        None if tied.is_none() => return Ok(None),
                        None => {}
                    }
                    break;
                }
            };
            let own = k.own.codes.col();
            let code = |j: usize| k.value_code(read_at.get(j).map_or(0, |row| own.get(*row as usize)));
            let by_row = RowPlaces::of(k);
            let places = match k.values.values.texts() {
                // (read by data id: the values, and which codes are blanks, are not asked)
                false if by_row.is_some() => Some(Places::unread()),
                // (their texts alone)
                true if some.len() <= FEW_TEXTS => {
                    Some(Places::of_texts(k, self, (0..some.len()).map(code).collect()))
                }
                _ => Places::of(k, self),
            };
            let Some(places) = places else {
                // many texts: the first of them, whatever the keys after
                let Some(first) = k.first_texts(self, some.len(), left, code) else {
                    if tied.is_none() {
                        return Ok(None);
                    }
                    break;
                };
                let mut codes: Vec<u32> = first.iter().map(|j| code(*j as usize)).collect();
                codes.sort_unstable();
                codes.dedup();
                if first.len() <= few || codes.len() > FEW_VALUES {
                    out.extend(first.into_iter().map(position));
                    tied = Some(Vec::new());
                    break;
                }
                // (the blanks, say, of a column of comments: the keys after decide among them)
                let turns: HashMap<u32, u64> = (0u64..)
                    .zip(k.classes_of(self, &codes))
                    .flat_map(|(turn, class)| class.into_iter().map(move |c| (c, turn)))
                    .collect();
                let turn = |j: &u32| turns.get(&code(*j as usize)).copied().unwrap_or(0);
                let last = first.iter().map(turn).max().unwrap_or(0);
                let (ties, before): (Vec<u32>, Vec<u32>) = first.iter().partition(|j| turn(j) == last);
                out.extend(before.iter().map(|j| position(*j)));
                left = left.saturating_sub(before.len());
                let ties: Vec<u32> = ties.into_iter().map(position).collect();
                let done = ties.len() <= few || left == 0;
                tied = Some(ties);
                if done {
                    break;
                }
                continue;
            };
            let fill = |from: usize, out: &mut [u64]| match &by_row {
                Some(p) => {
                    let mut ids = [0u32; BLOCK];
                    let ids = ids.get_mut(..out.len()).unwrap_or(&mut []);
                    read_listed(
                        read_at,
                        from,
                        ids,
                        p.ids,
                        |p, at, out| p.fill_ids(at, out),
                        |p, r| p.get_id(r),
                    );
                    p.of.of_ids(ids, out);
                    if p.of.odd.load(Relaxed) {
                        places.odd.store(true, Relaxed);
                    }
                }
                None => read_rows(&k.own, read_at, from, out, |c| places.at(k.value_code(c))),
            };
            let found = first_places(some.len(), left, threads, fill, |_, _| 0);
            let Some(mut found) = found.filter(|_| !places.odd.load(Relaxed)) else {
                if tied.is_none() {
                    return Ok(None);
                }
                break;
            };
            let last = found.iter().map(|(p, _)| *p).max().unwrap_or(0);
            found.sort_unstable();
            let ties_from = found.partition_point(|(p, _)| *p < last);
            let (before, ties) = found.split_at(ties_from);
            out.extend(before.iter().map(|(_, j)| position(*j)));
            left = left.saturating_sub(before.len());
            let ties: Vec<u32> = ties.iter().map(|(_, j)| position(*j)).collect();
            let done = ties.len() <= few || left == 0;
            tied = Some(ties);
            if done {
                break;
            }
        }
        out.extend(tied.unwrap_or_default());
        out.sort_unstable();
        Ok(Some(
            out.into_iter()
                .filter_map(|i| rows.get(i as usize).copied())
                .collect(),
        ))
    }
}

#[cfg(test)]
thread_local! {
    static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Lists the rows as the general evaluator does (tests).
#[cfg(test)]
pub(in crate::preview::general) fn set_rowlist_off(off: bool) {
    OFF.with(|c| c.set(off));
}

/// How many lists were made here on this thread (tests).
#[cfg(test)]
pub(in crate::preview::general) fn rowlist_hits() -> usize {
    HITS.with(std::cell::Cell::get)
}

#[cfg(test)]
fn off() -> bool {
    OFF.with(std::cell::Cell::get)
}

#[cfg(not(test))]
fn off() -> bool {
    false
}

/// The column `k` of the rows `rows`, by the codes of its values.
fn codes_at(k: &OrderKey, rows: &[u32]) -> Held {
    let codes = scan::pool::filled(rows.len(), |from, out: &mut [u32]| {
        for (at, out) in (from..).step_by(BLOCK).zip(out.chunks_mut(BLOCK)) {
            read_rows(&k.own, rows, at, out, |c| c);
            k.lut.grouped(out);
        }
    });
    Held::Codes {
        col: k.column,
        data: Arc::clone(&k.values),
        codes: Arc::new(codes),
    }
}

fn hit() {
    #[cfg(test)]
    HITS.with(|c| c.set(c.get().saturating_add(1)));
}

#[cfg(test)]
mod tests {
    use super::super::super::storage_fuzz::{col, packed};
    use super::*;

    #[test]
    fn two_bounds_of_a_column_are_one_filter() {
        let d = Arc::new(packed(col((0..100).map(CellValue::Int).collect()), 50));
        let other = Arc::new(col((0..100).map(CellValue::Int).collect()));
        // (code 0 is the blank)
        let of = |from: usize, to: usize| {
            Arc::new(
                (0..d.values.len())
                    .map(|c| from <= c && c < to)
                    .collect::<Vec<_>>(),
            )
        };
        let mut p = PredSet::all(100);
        p.narrow(Arc::clone(&d), of(20, 101));
        p.narrow(Arc::clone(&other), of(0, 60));
        p.narrow(Arc::clone(&d), of(0, 50));
        let sel = p.selection();
        assert_eq!(sel.preds.len(), 2);
        let kept: Vec<u32> = (19..49).collect();
        assert_eq!(scan::rows(&sel, 1), kept);
    }
}
