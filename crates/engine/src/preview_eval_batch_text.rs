//! Expressions of texts and dates in the plan by blocks (`docs/dev/engine.md`, "Texts and dates made in a
//! question"): the whole expression is
//! computed value by value, from the values where they are. A piece of a text is a place in the bytes of the
//! dictionary, compared, joined and numbered there; no text is made of it. What is computed is chosen by what there
//! is: each different value where these are few beside the rows, each different set of values where a sample of the
//! rows says they come again, else each row.
//!
//! Texts are numbered as they are made, as those of a column that is loaded are ([`GrowingColumn`]): what groups or
//! joins them compares numbers. Where nearly all are different a thread stops looking them up, and they are told
//! apart once, by their hashes.
//!
//! Role: evaluate text expression

use bicraft_env::seams::Seam;
use std::collections::BTreeSet;
use std::sync::Arc;

use bicraft_scan::pool;
use bicraft_vertipaq::system::TextStorage;
use bicraft_vertipaq::{GrowingColumn, Rows as Grown, TextPool, TextRows};

use super::super::super::store::{Codes as Held, ColData, Decoded, Key};
use super::super::V;
use super::super::pieces::{Moment, push_cased};
use super::super::stack::{fixed, roomy_in, walk};
use super::super::tuples::BLANK;
use super::blocks::{BLOCK, Block, Cell, Leaf, Node, Source, characters_read, shared};
use super::cols::{
    Codes, Column, Data, Dict, Errors, Failing, Listing, Made, Mixed, gathered, grouped, joined,
    joined_errors, numbers, spelling,
};
use super::func::{Known, converting};
use super::numbers::{NO_UNITS, Program, Values};
use super::plan::{Bound, Rows, Slot, X};
use super::run::kept::{aggregated_in, counted_beside_zero};
use super::run::{Frame, Run};
use super::{Out, refuse};
use crate::preview::{limit, seam};

/// Most values of a task, and fewest.
const TASK: usize = limit(1 << 16, 16);
const LEAST: Seam = Seam::new("batch::text::LEAST", limit(1 << 11, 16)).among(&[1, 3, 8, 16]);

/// Tasks between two looks at the memory and at a cancellation.
const WAVE: usize = 64;

/// The bytes that numbering the texts of a row takes beside them: a hash, a place and a part, then its code.
const NUMBERED: usize = 18;

/// Bytes of texts from which that is counted.
const LOOKED_AT: usize = 64 << 20;

/// Deepest expression computed so: another one goes operator by operator.
const MAX_DEPTH: usize = 2 * bicraft_dax::MAX_DEPTH + 8;

/// Texts whose codes a task remembers, by their few bytes or by where they are.
const MET: usize = 256;

/// Operations that one after the other would each make a column that the next one alone reads.
const ENOUGH: Seam = Seam::new("batch::text::ENOUGH", 2);

/// Rows of a sample that tells whether the values come again together.
const SAMPLE: Seam = seam("batch::text::SAMPLE", 1 << 12, 16);

/// The numbers of a task that has blanks alone.
static BLANKS: [f64; TASK] = [f64::from_bits(BLANK); TASK];

/// Whole numbers so near one another are numbered by where they are.
const NEAR: Seam = Seam::new("batch::text::NEAR", 1 << 16);

/// Values under which numbers are left as they are.
const FEW: Seam = seam("batch::text::FEW", 1 << 12, 16);

/// A function of texts, or of the parts of a date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Left,
    Right,
    Mid,
    Len,
    /// `UPPER` (`true`) or `LOWER`.
    Case(bool),
    Trim,
    Substitute,
    Replace,
    Rept,
    /// `SEARCH` (`true`) or `FIND`.
    Find(bool),
    /// `CONTAINSSTRING` (`true`) or `CONTAINSSTRINGEXACT`.
    Holds(bool),
    /// `CONCATENATE` and `&`.
    Join,
    Exact,
    Format,
    Moment(&'static str, Moment),
    /// `WEEKDAY` or `WEEKNUM`.
    Week(&'static str),
}

impl Op {
    /// The function `up` of `n` arguments.
    pub(super) fn of(up: &str, n: usize) -> Option<Op> {
        let named = |all: &[&'static str]| all.iter().copied().find(|f| *f == up);
        Some(match (up, n) {
            ("LEFT", 1 | 2) => Op::Left,
            ("RIGHT", 1 | 2) => Op::Right,
            ("MID", 3) => Op::Mid,
            ("LEN", 1) => Op::Len,
            ("UPPER" | "LOWER", 1) => Op::Case(up == "UPPER"),
            ("TRIM", 1) => Op::Trim,
            ("SUBSTITUTE", 3 | 4) => Op::Substitute,
            ("REPLACE", 4) => Op::Replace,
            ("REPT", 2) => Op::Rept,
            ("SEARCH" | "FIND", 2..=4) => Op::Find(up == "SEARCH"),
            ("CONTAINSSTRING" | "CONTAINSSTRINGEXACT", 2) => Op::Holds(up == "CONTAINSSTRING"),
            ("CONCATENATE", 2) => Op::Join,
            ("EXACT", 2) => Op::Exact,
            ("FORMAT", 2) => Op::Format,
            ("WEEKDAY" | "WEEKNUM", 1 | 2) => Op::Week(named(&["WEEKDAY", "WEEKNUM"])?),
            (_, 1) => {
                let all = ["HOUR", "MINUTE", "SECOND", "YEAR", "QUARTER", "MONTH", "DAY"];
                Op::Moment(named(&all)?, Moment::of(up)?)
            }
            _ => return None,
        })
    }

    /// Its value for the values `args`; `None`: an error, or a value the plan does not know.
    pub(super) fn of_values(self, args: Vec<V>, known: &Known) -> Option<V> {
        let node = Node::op(self, args.into_iter().map(Node::Const).collect());
        let one = Block {
            leaves: &[],
            known,
            decoded: &[],
            first: 0,
            from: 0,
            n: 1,
            parts: &[],
            held: Default::default(),
            cut: None,
            short: Default::default(),
            wrongs: Default::default(),
        };
        let mut made = None;
        converting(known.convert, || {
            one.cells(&node, None, &mut Vec::new()).each(1, &one.wrongs, |v| {
                made = match v {
                    Cell::Text(t) => Some(V::Text(t.to_string())),
                    Cell::Is(v) => Some(v),
                    Cell::Err(_) => None,
                };
                Some(())
            });
        });
        made
    }

    /// Whether its value is a blank where its first argument is one, whatever the others are.
    pub(super) fn keeps_blanks(self) -> bool {
        !matches!(
            self,
            Op::Replace | Op::Find(_) | Op::Holds(_) | Op::Join | Op::Exact | Op::Format
        )
    }
}

#[path = "preview_eval_batch_classes.rs"]
pub(super) mod classes;

/// An expression whose leaves are read.
struct Whole {
    node: Node,
    leaves: Vec<Leaf>,
    known: Known,
    /// The parts that the expression has several times.
    parts: Vec<Node>,
    /// The most characters read of the texts of each leaf.
    reads: Vec<Option<usize>>,
    /// The same expression, when it is one of decimal numbers alone.
    numbers: Option<Program>,
}

/// The values a task makes, held as what they are.
enum Kept {
    /// So many blanks.
    Blank(usize),
    /// Numbers, or dates (`true`); [`BLANK`]: a blank.
    Nums(bool, Vec<f64>),
    Texts(TextRows),
    Made(Made, usize),
}

struct Part {
    of: Kept,
    /// The errors of its rows, by their number in the list (none: no row has one).
    err: Vec<u32>,
    list: Listing,
    len: usize,
    /// What tells some of the texts met, how long they are and the codes they have: the same one again is not hashed
    /// nor looked up.
    met: [(u64, usize, u32); MET],
}

impl Part {
    /// The values `from..to` of `whole`; `None`: texts that take too much room.
    fn of(whole: &Whole, from: usize, to: usize) -> Option<Part> {
        let len = to.saturating_sub(from);
        let mut out = Part {
            of: Kept::Blank(0),
            err: Vec::new(),
            list: Listing::from(from),
            len,
            met: [(0, 0, 0); MET],
        };
        // (the texts of a file, decoded together: those of codes that follow one another)
        let decoded: Vec<Option<Decoded>> = whole
            .leaves
            .iter()
            .zip(&whole.reads)
            .map(|(leaf, most)| match (&leaf.at, &leaf.of) {
                (None, Source::Texts(d)) => d.values.decoded(from..to, *most),
                _ => None,
            })
            .collect();
        let mut registers = whole.numbers.as_ref().map(Program::registers);
        let mut at = from;
        while at < to {
            if let (Some(program), Some(registers)) = (&whole.numbers, &mut registers) {
                let n = BLOCK.min(to.saturating_sub(at));
                let made = program.run(&whole.leaves, (at, n), registers);
                if let Some(made) = made {
                    match made {
                        Values::Nums(v) => out.numbers(false, v),
                        Values::Units(v) => out.units(v),
                        Values::Truths(v) => out.truths(v),
                    }
                    at = at.saturating_add(n);
                    continue;
                }
            }
            let block = Block {
                leaves: &whole.leaves,
                known: &whole.known,
                decoded: &decoded,
                first: from,
                from: at,
                n: BLOCK.min(to.saturating_sub(at)),
                parts: &whole.parts,
                held: Default::default(),
                cut: None,
                short: Default::default(),
                wrongs: Default::default(),
            };
            let made = block.cells(&whole.node, None, &mut Vec::new());
            let first = at.saturating_sub(from);
            match (made.numbers(), made.truths()) {
                (Some((date, v)), _) => out.numbers(date, v),
                (None, Some(v)) => out.truths(v),
                (None, None) => {
                    let (mut k, stays) = (first, made.stays());
                    made.each(block.n, &block.wrongs, |v| {
                        match v {
                            Cell::Text(t) => out.text(t, stays)?,
                            Cell::Is(v) => out.push(v),
                            Cell::Err(e) => {
                                out.err.resize(len, 0);
                                if let Some(m) = out.err.get_mut(k) {
                                    *m = out.list.number(&e);
                                }
                                out.push(V::Blank);
                            }
                        }
                        k = k.saturating_add(1);
                        Some(())
                    })?;
                }
            }
            at = at.saturating_add(block.n);
        }
        Some(out)
    }

    /// Bytes it holds, about.
    fn bytes(&self) -> usize {
        let errors = self.err.len().saturating_mul(4).saturating_add(self.list.bytes());
        errors.saturating_add(match &self.of {
            Kept::Blank(_) => 0,
            Kept::Nums(_, v) => v.len().saturating_mul(8),
            Kept::Texts(t) => t
                .text_bytes()
                .saturating_add(t.texts().len().saturating_mul(8))
                .saturating_add(t.len().saturating_mul(4)),
            Kept::Made(_, n) => n.saturating_mul(size_of::<V>()),
        })
    }

    fn numbers(&mut self, date: bool, v: &[f64]) {
        if let Kept::Blank(k) = self.of {
            let mut all = Vec::with_capacity(self.len);
            all.resize(k, f64::from_bits(BLANK));
            self.of = Kept::Nums(date, all);
        }
        match &mut self.of {
            Kept::Nums(d, all) if *d == date => all.extend_from_slice(v),
            _ => v.iter().for_each(|x| self.push(number(date, *x))),
        }
    }

    fn units(&mut self, v: &[i64]) {
        if let Kept::Blank(0) = self.of {
            let room = (Vec::with_capacity(self.len), Vec::with_capacity(self.len));
            self.of = Kept::Made(Made::Units(room.0, room.1, false), 0);
        }
        match &mut self.of {
            Kept::Made(Made::Units(all, blank, any), k) => {
                all.extend(v.iter().map(|n| if *n == NO_UNITS { 0 } else { *n }));
                blank.extend(v.iter().map(|n| *n == NO_UNITS));
                *any |= v.contains(&NO_UNITS);
                *k = k.saturating_add(v.len());
            }
            _ => v.iter().for_each(|n| {
                self.push(if *n == NO_UNITS { V::Blank } else { V::Cur(*n) });
            }),
        }
    }

    fn truths(&mut self, v: &[bool]) {
        if let Kept::Blank(0) = self.of {
            self.of = Kept::Made(Made::Flags(Vec::with_capacity(self.len)), 0);
        }
        match &mut self.of {
            Kept::Made(Made::Flags(all), k) => {
                all.extend_from_slice(v);
                *k = k.saturating_add(v.len());
            }
            _ => v.iter().for_each(|b| self.push(V::Bool(*b))),
        }
    }

    /// `again`: what is at the place of a text stays there for as long as the task runs.
    fn text(&mut self, t: &str, again: bool) -> Option<()> {
        if let Kept::Blank(k) = self.of {
            let mut texts = TextRows::with_capacity(self.len);
            (0..k).for_each(|_| texts.push_blank());
            self.of = Kept::Texts(texts);
        }
        match &mut self.of {
            Kept::Texts(texts) => {
                let own = match t.as_bytes() {
                    short if short.len() <= 8 => word(short),
                    _ if again => t.as_ptr().addr() as u64,
                    _ => return texts.push(t).then_some(()),
                };
                let place = own.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56;
                let slot = self.met.get_mut(place as usize)?;
                if slot.0 == own && slot.1 == t.len() && slot.2 != 0 {
                    texts.push_again(slot.2);
                    return Some(());
                }
                if !texts.push(t) {
                    return None;
                }
                *slot = (own, t.len(), texts.codes().last().copied().unwrap_or(0));
                Some(())
            }
            _ => {
                self.push(V::Text(t.to_string()));
                Some(())
            }
        }
    }

    fn push(&mut self, v: V) {
        match (&mut self.of, &v) {
            (Kept::Blank(k), V::Blank) => *k = k.saturating_add(1),
            (Kept::Texts(t), V::Blank) => t.push_blank(),
            (Kept::Nums(_, all), V::Blank) => all.push(f64::from_bits(BLANK)),
            (Kept::Nums(false, all), V::Num(x)) | (Kept::Nums(true, all), V::Date(x)) => all.push(*x),
            _ => {
                self.loosen();
                if let Kept::Made(made, k) = &mut self.of {
                    made.push(*k, v);
                    *k = k.saturating_add(1);
                }
            }
        }
    }

    /// Holds its values as the plan holds any.
    fn loosen(&mut self) {
        let (made, k) = match std::mem::replace(&mut self.of, Kept::Blank(0)) {
            Kept::Made(made, k) => (made, k),
            Kept::Blank(k) => (Made::Empty, k),
            Kept::Texts(t) => (Made::Vals(t.to_vec().iter().map(V::of_cell).collect()), t.len()),
            Kept::Nums(date, v) => {
                let mut made = Made::Empty;
                for (i, x) in v.iter().enumerate() {
                    made.push(i, number(date, *x));
                }
                (made, v.len())
            }
        };
        self.of = Kept::Made(made, k);
    }
}

/// The bytes of a text of eight or fewer, as a number that is another for each other text as long.
#[inline]
fn word(t: &[u8]) -> u64 {
    if let (Some(a), Some(b)) = (t.first_chunk::<4>(), t.last_chunk::<4>()) {
        return u64::from(u32::from_le_bytes(*a)) | u64::from(u32::from_le_bytes(*b)) << 32;
    }
    match t {
        [] => 0,
        [a] => u64::from(*a),
        [a, .., b] => {
            let middle = t.get(1).copied().unwrap_or(0);
            u64::from(*a) | u64::from(middle) << 8 | u64::from(*b) << 16
        }
    }
}

/// The value of a number held beside blanks.
fn number(date: bool, x: f64) -> V {
    match x.to_bits() {
        BLANK => V::Blank,
        _ if date => V::Date(x),
        _ => V::Num(x),
    }
}

/// The column the `parts` of `n` values make together; `None`: texts that cannot be numbered.
fn column(n: usize, mut parts: Vec<Part>, known: &Known) -> Option<Column> {
    let some = |of: &dyn Fn(&Kept) -> bool| parts.iter().any(|p| of(&p.of));
    let texts = some(&|k| matches!(k, Kept::Texts(_)));
    let (nums, dates) = (
        some(&|k| matches!(k, Kept::Nums(false, _))),
        some(&|k| matches!(k, Kept::Nums(true, _))),
    );
    let made = some(&|k| matches!(k, Kept::Made(..)));
    let failing =
        |p: &mut Part| -> Failing { (std::mem::take(&mut p.err), std::mem::take(&mut p.list), p.len) };
    let err: Vec<Failing> = parts.iter_mut().map(failing).collect();
    match (texts, nums, dates, made) {
        (true, false, false, false) => texts_of(parts, known).map(|data| Column {
            data,
            err: joined_errors(n, err),
        }),
        (false, a, b, false) if a != b => Some(Column {
            data: numbers_of(n, b, &parts),
            err: joined_errors(n, err),
        }),
        _ => {
            parts.iter_mut().for_each(Part::loosen);
            let all = parts.into_iter().map(|p| match p.of {
                Kept::Made(made, _) => made,
                _ => Made::Empty,
            });
            Some(joined(n, all.zip(err).collect()))
        }
    }
}

/// The texts of `parts`, numbered; `None`: they cannot be.
fn texts_of(parts: Vec<Part>, known: &Known) -> Option<Data> {
    let run = |n: usize, task: &(dyn Fn(usize) + Sync)| pool::run(n, task);
    let mut all = GrowingColumn::default();
    for p in parts {
        let texts = match p.of {
            Kept::Texts(texts) => texts,
            _ => {
                let mut blanks = TextRows::with_capacity(p.len);
                (0..p.len).for_each(|_| blanks.push_blank());
                blanks
            }
        };
        all.append(Grown::Texts(texts), &run).ok()?;
    }
    let made = all.finish(&run).ok()?;
    let texts = made.pool().cloned();
    let made = ColData::of_made(made).ok()?;
    let Held::Plain(codes) = made.codes else {
        return None;
    };
    let len = made.values.len();
    let values = match texts.filter(|t| t.len().saturating_add(1) == len && len > FEW.get()) {
        Some(texts) => Data::Texts(texts),
        None => Data::Vals(Arc::new(made.values.cells().map(|v| V::of_cell(&v)).collect())),
    };
    let alone = match &values {
        Data::Texts(texts) => known.keys.by_bytes().is_some() && known.keys.tells_apart(texts),
        _ => false,
    };
    let values = Dict::Own(Arc::new(Column::of(values)), len, alone);
    Some(Data::Coded(values, Arc::new(codes)))
}

/// The `n` numbers, or dates, of `parts`: held once for each different one when they are whole and near one another
/// (the hours of a day, the lengths of texts), else as they are.
fn numbers_of(n: usize, date: bool, parts: &[Part]) -> Data {
    let blank = |x: f64| x.to_bits() == BLANK;
    let of = |k: usize| match parts.get(k).map(|p| &p.of) {
        Some(Kept::Nums(_, v)) => v.as_slice(),
        _ => &[],
    };
    let whole = |x: f64| x.trunc() == x && x.abs() < 1.0e9 && (x != 0.0 || x.is_sign_positive());
    let mut near = None;
    if n >= FEW.get() {
        let ends = pool::map(parts.len(), |k| {
            let mut ends = (f64::INFINITY, f64::NEG_INFINITY);
            for x in of(k).iter().copied().filter(|x| !blank(*x)) {
                if !whole(x) {
                    return None;
                }
                ends = (ends.0.min(x), ends.1.max(x));
            }
            Some(ends)
        });
        near = ends
            .and_then(|e| e.into_iter().collect::<Option<Vec<_>>>())
            .map(|e| {
                let low = e.iter().map(|e| e.0).fold(f64::INFINITY, f64::min);
                (low, e.iter().map(|e| e.1).fold(f64::NEG_INFINITY, f64::max))
            })
            .filter(|(low, high)| high >= low && high - low < NEAR.get().min(n / 4) as f64);
    }
    if let Some((low, high)) = near {
        let code = |x: &f64| match blank(*x) {
            true => 0,
            false => ((*x - low) as u32).saturating_add(1),
        };
        let codes = |k: usize| -> Vec<u32> {
            let mut out: Vec<u32> = of(k).iter().map(code).collect();
            out.resize(parts.get(k).map_or(0, |p| p.len), 0);
            out
        };
        let made = pool::map(parts.len(), codes).unwrap_or_else(|| (0..parts.len()).map(codes).collect());
        let len = ((high - low) as usize).saturating_add(2);
        let mut none = vec![false; len];
        if let Some(first) = none.first_mut() {
            *first = true;
        }
        let values = (0..len).map(|k| low + k as f64 - 1.0).collect();
        let values = Column::of(Data::Nums(date, Arc::new(values), Some(Arc::new(none))));
        let values = Dict::Own(Arc::new(values), len, false);
        return Data::Coded(values, Arc::new(pool::joined(made)));
    }
    let slices: Vec<&[f64]> = parts
        .iter()
        .map(|p| match &p.of {
            Kept::Nums(_, v) => v.as_slice(),
            _ => BLANKS.get(..p.len).unwrap_or(&[]),
        })
        .collect();
    let mut all = pool::concat(&slices);
    let none = pool::table(n, |i| all.get(i).is_none_or(|x| blank(*x)));
    let some = none.contains(&true);
    if some {
        // (what stands for a blank is no number to who adds the others)
        for (x, _) in all.iter_mut().zip(&none).filter(|(_, b)| **b) {
            *x = 0.0;
        }
    }
    Data::Nums(date, Arc::new(all), some.then(|| Arc::new(none)))
}

/// `made`, by the values computed, in the rows whose places among them are `at`.
fn in_rows(made: Column, at: &Codes, len: usize) -> Column {
    let err = made.err.as_ref().and_then(|e| e.at(at));
    let data = match made.data {
        Data::Coded(d, codes) => {
            // (each value its own: the rows have these numbers already)
            let same = (0u32..).zip(codes.iter()).all(|(i, c)| i == *c);
            let codes = if same {
                Arc::clone(at)
            } else {
                Arc::new(gathered(&codes, at))
            };
            Data::Coded(d, codes)
        }
        Data::Const(v) => Data::Const(v),
        // (nearly as many numbers as rows are read sooner by row)
        data if len.saturating_mul(4) > at.len() => Column::of(data).at(at).data,
        data => Data::Coded(Dict::Own(Arc::new(Column::of(data)), len, false), Arc::clone(at)),
    };
    Column { data, err }
}

/// What is known of an expression while its leaves are found.
#[derive(Default)]
struct Found {
    leaves: Vec<Column>,
    /// The leaves that are a column of a row context, or a variable, met before.
    known: Vec<(What, usize)>,
    /// The variables around, innermost last.
    names: Vec<Slot>,
    /// What the leaves that are neither read of the rows there are, where one row stands for many ([`Run::told_once`]).
    reads: BTreeSet<(Rows, usize)>,
    whole: bool,
}

/// What a leaf is, to read the same one once.
#[derive(PartialEq)]
enum What {
    Row(usize, usize),
    Slot(Slot),
}

/// How many operations of values `x` is made of, not those under a table or a filter; a function of texts counts for
/// all it takes to be computed whole.
fn operations(x: &X, depth: usize) -> usize {
    let Some(d) = depth.checked_sub(1) else {
        return 0;
    };
    let of = |xs: &[X]| xs.iter().map(|x| operations(x, d)).sum::<usize>();
    match x {
        X::Text(..) => ENOUGH.get(),
        X::Fun(_, xs) | X::First(xs) => of(xs).saturating_add(1),
        // (what the store answers by itself is not taken apart)
        X::Cmp(op, _, xs) if counted_beside_zero(op, xs).is_some() => 0,
        X::Blank(x) if aggregated_in(x).is_some() => 0,
        X::Cmp(_, _, xs) | X::Both(_, xs) => of(xs.as_slice()).saturating_add(1),
        X::Blank(a) => operations(a, d).saturating_add(1),
        X::If(xs) => of(xs.as_slice()).saturating_add(1),
        X::Caught(a, b) => operations(a, d)
            .saturating_add(operations(b, d))
            .saturating_add(1),
        X::Fails(a) => operations(a, d).saturating_add(1),
        X::Named(_, a) => operations(a, d),
        // (a variable that is a table is made before: the rest of it is then looked at by itself)
        X::Let(bs, _) if bs.iter().any(|(_, b)| matches!(b, Bound::T(_))) => 0,
        X::Let(bs, x) => {
            let bound = |b: &(Slot, Bound)| match &b.1 {
                Bound::X(x) => operations(x, d),
                Bound::T(_) => 0,
            };
            bs.iter()
                .map(bound)
                .sum::<usize>()
                .saturating_add(operations(x, d))
        }
        _ => 0,
    }
}

/// Why a function of texts is left to the evaluator.
const TOO_DEEP: &str = "an expression of texts nested too deeply";

impl Run<'_, '_, '_> {
    /// Refuses `x`, a function of texts, where [`Run::whole`] will.
    pub(super) fn foresee_whole(&mut self, x: &X) -> Out<()> {
        match self.fits(x, &mut Vec::new(), MAX_DEPTH) {
            true => Ok(()),
            false => refuse(TOO_DEEP),
        }
    }

    /// `x` in each row of `f`, computed whole, when it is made of functions of texts or of several operations; `None`:
    /// it is not.
    pub(super) fn whole(&mut self, x: &X, f: &std::rc::Rc<Frame>) -> Out<Option<Column>> {
        if operations(x, MAX_DEPTH) < ENOUGH.get() || self.may_spare(x) {
            return Ok(None);
        }
        // (its variables are made first, then what reads them is looked at)
        if let X::Let(bs, inside) = x
            && !self.names_fit(bs, inside, &mut Vec::new(), MAX_DEPTH)
        {
            return Ok(None);
        }
        // (told before any leaf is computed)
        if !self.fits(x, &mut Vec::new(), MAX_DEPTH) {
            return match x {
                X::Text(..) => refuse(TOO_DEEP),
                _ => Ok(None),
            };
        }
        let mut found = Found::default();
        match self.node(x, f, &mut found, MAX_DEPTH)? {
            Some(node) => self.computed_whole(node, found.leaves, f.rows()).map(Some),
            None => refuse("an expression that is not computed whole"),
        }
    }

    /// Whether `x` can be computed whole: it is not too deep, and none of the variables `names` that it defines is read
    /// from inside a table.
    fn fits(&mut self, x: &X, names: &mut Vec<Slot>, depth: usize) -> bool {
        walk(|| self.fits_of(x, names, depth))
    }

    fn fits_of(&mut self, x: &X, names: &mut Vec<Slot>, depth: usize) -> bool {
        let Some(d) = depth.checked_sub(1) else {
            return false;
        };
        if self.may_spare(x) {
            return names.is_empty() || !self.reads_slots(x, names);
        }
        let mut all = |xs: &[X]| xs.iter().all(|x| self.fits(x, names, d));
        match x {
            X::Text(_, xs) | X::Fun(_, xs) | X::First(xs) => all(xs),
            X::Cmp(_, _, xs) | X::Both(_, xs) => all(xs.as_slice()),
            X::Blank(a) if aggregated_in(a).is_none() => self.fits(a, names, d),
            X::If(xs) => all(xs.as_slice()),
            X::Caught(a, b) => self.fits(a, names, d) && self.fits(b, names, d),
            X::Fails(a) | X::Named(_, a) => self.fits(a, names, d),
            // (one whose variables are read from inside a table is a leaf)
            X::Let(bs, inside) if self.names_fit(bs, inside, names, d) => true,
            X::Const(_) | X::Row(..) | X::Slot(_) => true,
            leaf => names.is_empty() || !self.reads_slots(leaf, names),
        }
    }

    /// Whether the leaves of `found`, read in the one row of `f` that stands for those the codes `marks` are of, say the
    /// same for each of them: a function of a row's value that is a leaf was asked of the value of that one row.
    fn told_once(&mut self, found: &Found, f: &std::rc::Rc<Frame>, marks: &[&Codes]) -> Out<bool> {
        for (r, i) in &found.reads {
            let c = self.scalar(&X::Row(*r, *i), f)?;
            if matches!(&c.data, Data::Coded(_, codes) if marks.iter().any(|m| Arc::ptr_eq(m, codes))) {
                return Ok(false);
            }
        }
        Ok(!found.whole)
    }

    /// Whether the variables `bs` and what reads them, `x`, are computed together.
    fn names_fit(&mut self, bs: &[(Slot, Bound)], x: &X, names: &mut Vec<Slot>, depth: usize) -> bool {
        let around = names.len();
        let bound = bs.iter().all(|(s, b)| {
            let fits = matches!(b, Bound::X(x) if self.fits(x, names, depth));
            names.push(*s);
            fits
        });
        let fits = bound && self.fits(x, names, depth);
        names.truncate(around);
        fits
    }

    /// `x`, which [`Run::fits`], as a part of an expression, its leaves computed.
    fn node(&mut self, x: &X, f: &std::rc::Rc<Frame>, found: &mut Found, depth: usize) -> Out<Option<Node>> {
        // (where levels are counted instead, those of one expression are not: `depth` bounds them)
        match fixed() {
            true => self.node_of(x, f, found, depth),
            false => roomy_in(self, |r| &mut *r.eng, |r| r.node_of(x, f, found, depth)),
        }
    }

    fn node_of(
        &mut self,
        x: &X,
        f: &std::rc::Rc<Frame>,
        found: &mut Found,
        depth: usize,
    ) -> Out<Option<Node>> {
        let Some(d) = depth.checked_sub(1) else {
            return Ok(None);
        };
        macro_rules! at {
            ($x:expr) => {
                match self.node($x, f, found, d)? {
                    Some(n) => n,
                    None => return Ok(None),
                }
            };
        }
        macro_rules! all {
            ($xs:expr) => {{
                let mut all = Vec::with_capacity($xs.len());
                for x in $xs {
                    all.push(at!(x));
                }
                all
            }};
        }
        let known = match x {
            X::Row(r, i) => Some(What::Row(*r, *i)),
            X::Slot(s) => {
                if let Some(k) = found.names.iter().rposition(|n| n == s) {
                    return Ok(Some(Node::Name(k)));
                }
                Some(What::Slot(*s))
            }
            _ => None,
        };
        if let Some(known) = &known
            && let Some((_, k)) = found.known.iter().find(|(l, _)| l == known)
        {
            return Ok(Some(Node::Leaf(*k)));
        }
        let apart = self.may_spare(x);
        Ok(Some(match x {
            X::Const(v) => Node::Const(v.clone()),
            X::Text(op, xs) => Node::op(*op, all!(xs)),
            X::Fun(k, xs) => Node::Fun(Arc::clone(k), all!(xs)),
            X::Cmp(op, k, xs) if counted_beside_zero(op, xs).is_none() => {
                let [a, b] = xs.as_ref();
                Node::Cmp(op, Arc::clone(k), Box::new([at!(a), at!(b)]))
            }
            X::If(xs) if !apart => {
                let [c, a, b] = xs.as_ref();
                Node::If(Box::new([at!(c), at!(a), at!(b)]))
            }
            X::Both(and, xs) if !apart => {
                let [a, b] = xs.as_ref();
                Node::Both(*and, Box::new([at!(a), at!(b)]))
            }
            X::First(xs) if !apart => Node::First(all!(xs)),
            X::Caught(a, b) => Node::Caught(Box::new(at!(a)), Box::new(at!(b))),
            X::Fails(a) => Node::Fails(Box::new(at!(a))),
            X::Named(name, a) => Node::Named(Arc::from(name.as_ref()), Box::new(at!(a))),
            X::Blank(a) if aggregated_in(a).is_none() => Node::Blank(Box::new(at!(a))),
            X::Let(bs, x) if self.names_fit(bs, x, &mut found.names.clone(), d) => {
                let around = found.names.len();
                let mut bound = Vec::with_capacity(bs.len());
                for (s, b) in bs {
                    let Bound::X(b) = b else { return Ok(None) };
                    bound.push(at!(b));
                    found.names.push(*s);
                }
                let last = at!(x);
                found.names.truncate(around);
                Node::Names(bound, Box::new(last))
            }
            leaf => {
                let k = found.leaves.len();
                let c = self.scalar(leaf, f)?;
                if known.is_none() && f.rows() == 1 {
                    let (reads, whole) = self.reads_of_rows(leaf);
                    found.whole |= whole;
                    found.reads.extend(reads);
                }
                found.leaves.push(c);
                found.known.extend(known.map(|l| (l, k)));
                Node::Leaf(k)
            }
        }))
    }

    /// Takes out of an expression of several columns the parts that read one alone, of far fewer values than there are
    /// rows: each is computed by value first, and what it gives has fewer still (the first letters of a page's address,
    /// beside a kind of event).
    fn reduced(&mut self, node: &mut Node, leaves: &mut Vec<Column>, n: usize) -> Out<()> {
        let codes = |c: &Column| match (&c.data, &c.err) {
            (Data::Coded(d, codes), None) if d.len() <= n / 4 => Some(Arc::clone(codes)),
            _ => None,
        };
        let one = |c: &Column| matches!((&c.data, &c.err), (Data::Const(_), None));
        // (an expression of one column is computed so already)
        let mut of: Vec<Codes> = Vec::new();
        for c in leaves.iter() {
            if let (Data::Coded(_, codes), None) = (&c.data, &c.err) {
                of.push(Arc::clone(codes));
            }
        }
        let alone = |of: &[Codes]| of.iter().zip(of.iter().skip(1)).all(|(a, b)| Arc::ptr_eq(a, b));
        let plain = of.len() == leaves.iter().filter(|c| !one(c)).count();
        if leaves.len() < 2 || (plain && alone(&of)) {
            return Ok(());
        }
        // the parts not looked at yet, by the way to each from the whole
        let first = leaves.len();
        let mut left: Vec<Vec<usize>> = vec![Vec::new()];
        while let Some(way) = left.pop() {
            let mut at = &mut *node;
            for k in &way {
                match at.made_of().into_iter().nth(*k) {
                    Some(next) => at = next,
                    None => return Ok(()),
                }
            }
            let mut read = Vec::new();
            // (a variable's place is told from the whole: a part that has some is left)
            let own = at.leaves(usize::MAX, &mut read);
            let kept: Option<Vec<Codes>> = read
                .iter()
                .filter_map(|k| leaves.get(*k))
                .filter(|c| !one(c))
                .map(codes)
                .collect();
            let more = at.made_of().len();
            if more == 0 {
                continue;
            }
            match kept {
                Some(kept) if own && !kept.is_empty() && alone(&kept) => {
                    let new = leaves.len();
                    let mut part = std::mem::replace(at, Node::Leaf(new));
                    let used: Vec<Column> = read.iter().filter_map(|k| leaves.get(*k)).cloned().collect();
                    part.renumber(&|k| read.iter().position(|r| *r == k).unwrap_or(usize::MAX));
                    leaves.push(self.computed_whole(part, used, n)?);
                }
                _ => left.extend((0..more).map(|k| {
                    let mut way = way.clone();
                    way.push(k);
                    way
                })),
            }
        }
        if leaves.len() > first {
            // (the leaves that nothing reads any more tell no row apart)
            let mut read = Vec::new();
            node.leaves(0, &mut read);
            read.sort_unstable();
            read.dedup();
            node.renumber(&|k| read.binary_search(&k).unwrap_or(usize::MAX));
            *leaves = read.iter().filter_map(|k| leaves.get(*k)).cloned().collect();
        }
        Ok(())
    }

    /// The expression `node` of the columns `leaves`, in `n` rows.
    fn computed_whole(&mut self, mut node: Node, mut leaves: Vec<Column>, n: usize) -> Out<Column> {
        self.reduced(&mut node, &mut leaves, n)?;
        let keys = Arc::clone(&self.known().keys);
        // what tells the rows apart: the codes of each leaf, and how many there are
        let mut parts: Vec<(Codes, usize)> = Vec::new();
        let mut by_code = true;
        for c in &leaves {
            match &c.data {
                Data::Const(_) => {}
                Data::Coded(d, codes) => {
                    if !parts.iter().any(|(k, _)| Arc::ptr_eq(k, codes)) {
                        parts.push((Arc::clone(codes), d.len()));
                    }
                }
                // (a text held by row has no number yet)
                _ => by_code = false,
            }
            if let Some(e) = &c.err {
                parts.push((Arc::clone(&e.of), e.list.len().saturating_add(1)));
            }
        }
        if by_code && parts.is_empty() {
            let leaves = leaves.into_iter().map(|c| self.leaf(c, None, 1));
            let leaves = leaves.collect::<Out<_>>()?;
            let made = self.made_whole(node, leaves, 1)?;
            return Ok(match made.read(0) {
                Err(e) => Column::failed(e, n),
                Ok(v) => Column::constant(v.into_owned()),
            });
        }
        // each different value of the one column read (one a row and the blank, or little more, too: those of a
        // dictionary are read in turn); marks are those of rows, not of values
        if by_code
            && leaves.iter().all(|c| c.err.is_none())
            && let [(codes, len)] = parts.as_slice()
            && *len <= n.saturating_add(n / 8).saturating_add(1)
        {
            let (codes, len) = (Arc::clone(codes), *len);
            if let Some((values, bytes)) = recased(&node, &leaves, &keys) {
                self.step_rows(len, bytes.saturating_add(len.saturating_mul(8)))?;
                #[cfg(test)]
                RECASED.with(|k| k.set(k.get().saturating_add(1)));
                let values = Dict::Own(Arc::new(Column::of(Data::Texts(Arc::new(values)))), len, true);
                return Ok(Column::of(Data::Coded(values, codes)));
            }
            let leaves = leaves.into_iter().map(|c| self.leaf(c, None, len));
            let leaves = leaves.collect::<Out<_>>()?;
            let made = self.made_whole(node, leaves, len)?;
            self.step_rows(n, n.saturating_mul(4))?;
            return Ok(in_rows(made, &codes, len));
        }
        // each different set of values, where they come again
        let few = by_code && product(&parts) <= n;
        let again = || n > SAMPLE.get().saturating_mul(4) && come_again(&leaves, n);
        if few || (again() && !self.is_arithmetic(&node, &leaves, n)?) {
            for c in leaves.iter().filter(|c| !matches!(c.data, Data::Coded(..))) {
                let bytes = super::cols::numbering_bytes(c, n);
                let _meanwhile =
                    self.meanwhile(&move || format!("the different values of {n} rows"), bytes)?;
                // (an amount is not the number it equals, nor a zero the negative one: what is made of it is another value)
                parts.extend(match &c.data {
                    Data::Vals(_) => {
                        let less = |v: &V| matches!(v, V::Num(x) if *x == 0.0 && x.is_sign_negative());
                        let told = |i: usize| {
                            let v = c.get(i);
                            (less(&v), spelling(&v, &keys))
                        };
                        let g = grouped::<_, std::hash::DefaultHasher>(n, told);
                        Some((Arc::new(g.of), g.first.len()))
                    }
                    Data::Nums(_, v, b) => {
                        let g = grouped::<_, Mixed>(n, |i| match b.as_ref().and_then(|b| b.get(i)) {
                            Some(true) => BLANK,
                            _ => v.get(i).map_or(BLANK, |x| x.to_bits()),
                        });
                        Some((Arc::new(g.of), g.first.len()))
                    }
                    _ => numbers(c, n, &keys),
                });
            }
            self.step_rows(n.saturating_mul(parts.len()), n.saturating_mul(8))?;
            let g = self.combined(n, &parts)?;
            if g.first.len() <= n / 2 {
                let len = g.first.len();
                let first = Arc::new(g.first);
                let leaves = leaves.into_iter().map(|c| self.leaf(c, Some(&first), len));
                let leaves = leaves.collect::<Out<_>>()?;
                let made = self.made_whole(node, leaves, len)?;
                return Ok(in_rows(made, &Arc::new(g.of), len));
            }
        }
        let rows = leaves
            .into_iter()
            .map(|c| self.leaf_by_row(c, n))
            .collect::<Out<_>>()?;
        self.made_whole(node, rows, n)
    }

    /// Whether `node` is made of numbers and amounts held by row, by operations on arrays alone ([`Program`]): telling which rows have
    /// the same ones would cost more than these.
    fn is_arithmetic(&mut self, node: &Node, leaves: &[Column], n: usize) -> Out<bool> {
        let held = |c: &Column| {
            matches!(
                c.data,
                Data::Nums(..) | Data::Units(..) | Data::Flags(_) | Data::Const(_)
            )
        };
        if !leaves.iter().all(|c| held(c) && c.err.is_none()) {
            return Ok(false);
        }
        let rows = leaves.iter().map(|c| self.leaf_by_row(c.clone(), n));
        let rows: Vec<Leaf> = rows.collect::<Out<_>>()?;
        Ok(Program::of(node, &rows, &[], self.known()).is_some())
    }

    /// The leaf of the values `d` at the places `at`, of which `n` will be read (`None`: every one in turn).
    fn leaf_of(d: &Dict, at: Option<Codes>, n: usize, err: Option<Errors>) -> Leaf {
        let of = match (d, &at) {
            (Dict::Model(_, data, _), _) if data.values.texts() => Source::Texts(Arc::clone(data)),
            // (a few of a large dictionary are decoded one by one)
            (Dict::Model(..), Some(at)) if d.len() / 4 > n => {
                let few = Column::of(Data::Coded(d.clone(), Arc::clone(at)));
                return Leaf {
                    at: None,
                    by: None,
                    of: Source::Column(few),
                    err,
                };
            }
            _ => Source::Column(d.all().clone()),
        };
        Leaf {
            at,
            by: None,
            of,
            err,
        }
    }

    /// The leaf `c` where one value is computed for each of its codes, or for each of the rows `first`, `len` of them.
    fn leaf(&mut self, c: Column, first: Option<&Codes>, len: usize) -> Out<Leaf> {
        let err = match (&c.err, first) {
            (Some(e), Some(first)) => e.at(first),
            (e, _) => e.clone(),
        };
        Ok(match (&c.data, first) {
            (Data::Coded(d, codes), first) => {
                let at = first.map(|first| Arc::new(gathered(codes, first)));
                Self::leaf_of(d, at, len, err)
            }
            (_, None) => Leaf {
                at: None,
                by: None,
                of: Source::Column(Column::of(c.data)),
                err,
            },
            (_, Some(first)) => Leaf {
                at: Some(Arc::clone(first)),
                by: None,
                of: Source::Column(Column::of(c.data)),
                err,
            },
        })
    }

    /// The leaf `c` where one value is computed for each of the `n` rows.
    fn leaf_by_row(&mut self, c: Column, n: usize) -> Out<Leaf> {
        Ok(match &c.data {
            Data::Coded(d, codes) => Self::leaf_of(d, Some(Arc::clone(codes)), n, c.err),
            _ => Leaf {
                at: None,
                by: None,
                of: Source::Column(Column::of(c.data)),
                err: c.err,
            },
        })
    }

    /// The `n` values of `node`.
    fn made_whole(&mut self, node: Node, leaves: Vec<Leaf>, n: usize) -> Out<Column> {
        let mut node = node;
        let parts = shared(&mut node);
        let whole = Whole {
            numbers: Program::of(&node, &leaves, &parts, self.known()),
            reads: characters_read(parts.iter().chain([&node]), leaves.len()),
            parts,
            node,
            leaves,
            known: self.known().clone(),
        };
        let task = (n / WAVE).clamp(LEAST.get(), TASK);
        let tasks = n.div_ceil(task);
        let mut parts = Vec::with_capacity(tasks);
        let one = |t: usize| {
            let from = t.saturating_mul(task);
            converting(whole.known.convert, || {
                Part::of(&whole, from, from.saturating_add(task).min(n))
            })
        };
        // (what the last ones took is about what the next ones do)
        let (mut last, mut all) = (0usize, 0usize);
        for wave in (0..tasks).step_by(WAVE) {
            let some = WAVE.min(tasks.saturating_sub(wave));
            self.fits_in_fact(last)?;
            let made = pool::map(some, |t| one(wave.saturating_add(t)))
                .unwrap_or_else(|| (0..some).map(|t| one(wave.saturating_add(t))).collect());
            let Some(made) = made.into_iter().collect::<Option<Vec<Part>>>() else {
                return refuse("texts too long to be numbered");
            };
            last = made.iter().map(Part::bytes).sum();
            all = all.saturating_add(last);
            self.step_rows(some.saturating_mul(task), last)?;
            parts.extend(made);
        }
        // (the texts stay where they are, beside what tells them apart and the code of each row)
        if all >= LOOKED_AT && parts.iter().any(|p| matches!(p.of, Kept::Texts(_))) {
            self.fits_in_fact(n.saturating_mul(NUMBERED))?;
        }
        match column(n, parts, &whole.known) {
            Some(c) => Ok(c),
            None => refuse("texts that cannot be numbered"),
        }
    }
}

#[cfg(test)]
thread_local! {
    /// How many columns [`recased`] made on this thread.
    pub(super) static RECASED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many times the rows of a grouping were each its own cell.
    pub(super) static ONE_EACH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The different texts of the one column `node` puts in capital letters, or in small ones, each at the place of the one it is made
/// of, and their bytes, when they are many and no two become one: the rows then keep their codes, and no text is looked up. Those
/// of a column that differ by more than the case of ASCII letters still do.
fn recased(node: &Node, leaves: &[Column], keys: &TextStorage) -> Option<(TextPool, usize)> {
    let Node::Op(Op::Case(upper), args) = node else {
        return None;
    };
    let [Node::Leaf(at)] = args.as_slice() else {
        return None;
    };
    let Data::Coded(d, _) = &leaves.get(*at)?.data else {
        return None;
    };
    if d.len() <= FEW.get() {
        return None;
    }
    let texts = match d {
        Dict::Model(_, d, _) => d.values.as_pool()?,
        Dict::Own(v, ..) => match &v.data {
            Data::Texts(texts) if v.err.is_none() => Arc::clone(texts),
            _ => return None,
        },
    };
    let ascii = |t: &mut [u8]| match upper {
        true => t.make_ascii_uppercase(),
        false => t.make_ascii_lowercase(),
    };
    let made = texts.recased(ascii, |t, out| push_cased(*upper, t, out))?;
    let bytes = made.heap_bytes();
    keys.tells_apart(&made).then_some((made, bytes))
}

/// Whether the values the leaves have together come again, four times or more: a sample of the rows says it by those
/// that are the same in it.
fn come_again(leaves: &[Column], n: usize) -> bool {
    let mut met = std::collections::HashSet::with_capacity(SAMPLE.get());
    let mut twice = 0usize;
    let bits = |v: std::borrow::Cow<'_, V>| match v.as_ref() {
        V::Num(x) | V::Date(x) => Some(Key::Num(x.to_bits())),
        v => Key::of(&v.to_cell()),
    };
    for k in 0..SAMPLE.get() {
        // (rows with no step between them that the data could have too)
        let i = k.wrapping_mul(0x9E37_79B1).checked_rem(n).unwrap_or(0);
        let one: Vec<Option<Key>> = leaves
            .iter()
            .map(|c| match &c.data {
                Data::Const(_) => None,
                Data::Coded(_, codes) => Some(Key::Num(u64::from(codes.get(i).copied().unwrap_or(0)))),
                _ => bits(c.get(i)),
            })
            .collect();
        twice = twice.saturating_add(usize::from(!met.insert(one)));
    }
    // (of `d` different sets, a sample of `s` rows has about `s² / 2d` met before)
    let about = SAMPLE
        .get()
        .saturating_mul(SAMPLE.get())
        .checked_div(twice.saturating_mul(2));
    twice >= 8 && about.is_some_and(|d| d <= n / 4)
}

/// How many sets of values there may be.
fn product(parts: &[(Codes, usize)]) -> usize {
    parts
        .iter()
        .fold(1, |k, (_, len)| k.saturating_mul((*len).max(1)))
}

#[cfg(test)]
#[path = "preview_eval_batch_text_tests.rs"]
mod tests;
