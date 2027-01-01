//! The small numbers that the values of an expression have, for each value of the one column it reads
//! (`docs/dev/engine.md`, "One pass over the rows"): what tells the cells of a pass over the rows needs no value,
//! only which
//! are the same. A short text is found by its bytes as one number, a small whole number is its own; of a compressed
//! text only the first characters are decoded while they are enough.
//!
//! Role: group dax-expression value (fast-path)

use bicraft_env::seams::Seam;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};

use super::super::super::super::store::{Held, Kinds};
use super::super::blocks::InRows;
use super::*;
use bicraft_vertipaq::{Beginnings, CellValue, FEW_CHARACTERS};

/// Most different values of a task, and of all of them.
const MOST: Seam = crate::preview::seam("batch::classes::MOST", 1 << 14, 16);

/// Most different values that a column is read through: the hours of a moment are few, its hundredths are not.
const THROUGH: Seam = crate::preview::seam("batch::classes::THROUGH", 1 << 12, 12);

/// Whole numbers below this are their own number, after the blank's.
const SMALL: f64 = 60_000.0;

/// Characters decoded of a text whose start may be enough: so many, then the next, at last all. A first task finds how
/// many are.
const STARTS: [Option<usize>; 8] = [
    Some(limit(6, 1)),
    Some(limit(8, 2)),
    Some(limit(10, 3)),
    Some(limit(12, 4)),
    Some(16),
    Some(24),
    Some(48),
    None,
];

/// Texts decoded at once.
const DECODED: usize = 8 * BLOCK;

/// Most different beginnings of the texts of a task that are looked at in place of the texts.
const BEGINNINGS: Seam = crate::preview::seam("batch::classes::BEGINNINGS", 1 << 10, 12);

/// Places of the table of short texts.
const PLACES: usize = 1 << 10;

/// The numbers of the values of an expression, by code of the column it reads.
pub(in super::super) struct Classes {
    /// Those of a task's values, and what each is among all.
    parts: Vec<(Vec<u16>, Vec<u32>)>,
    /// Values of a task, a power of two ([`task_of`]).
    task: usize,
    pub(in super::super) card: usize,
    /// What the numbers stand for, from 0 on.
    values: Column,
}

impl Classes {
    /// What the numbers stand for.
    pub(in super::super) fn values(&self) -> &Column {
        &self.values
    }

    pub(in super::super) fn get(&self, code: usize) -> u32 {
        let Some((own, all)) = self.parts.get(code.wrapping_shr(self.task.trailing_zeros())) else {
            return 0;
        };
        let k = own.get(code & self.task.wrapping_sub(1)).copied().unwrap_or(0);
        all.get(usize::from(k)).copied().unwrap_or(0)
    }

    /// Makes each of `codes` the number of its value.
    pub(in super::super) fn of_each(&self, codes: &mut [u32]) {
        let (Some(first), Some(last)) = (codes.first().copied(), codes.last().copied()) else {
            return;
        };
        // (codes that follow one another, as they do in most columns of many values)
        let follow = codes
            .iter()
            .zip(first..)
            .fold(true, |all, (c, k)| all & (*c == k));
        let (at, task) = (first as usize, self.task.max(1));
        if let (true, true, Some((own, all))) = (
            follow,
            at / task == last as usize / task,
            self.parts.get(at / task),
        ) && let Some(own) = own.get(at % task..)
            && own.len() >= codes.len()
        {
            for (c, k) in codes.iter_mut().zip(own) {
                *c = all.get(usize::from(*k)).copied().unwrap_or(0);
            }
            return;
        }
        codes.iter_mut().for_each(|c| *c = self.get(*c as usize));
    }
}

/// How many of `n` values a task numbers: a place among them is a shift and a mask, not two divisions for each row.
fn task_of(n: usize) -> usize {
    (n / WAVE).clamp(LEAST.get(), TASK).next_power_of_two()
}

/// What the values of a task are, blanks apart.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Of {
    Blanks,
    Texts,
    /// Small whole ones, each its own number.
    Numbers,
    /// Any, numbered as they are met.
    Doubles,
    Truths,
}

/// The values of a task, numbered: 0 is the blank.
struct Own {
    of: Of,
    numbers: Vec<u16>,
    /// The texts, from the number 1 on, or the numbers.
    texts: Vec<Box<str>>,
    doubles: Vec<f64>,
    /// Those of eight bytes or fewer by these bytes, their length and their number; those that are longer.
    short: Vec<(u64, u8, u16)>,
    long: HashMap<Box<str>, u16>,
    /// The largest number.
    most: u16,
}

impl Own {
    fn new(n: usize) -> Own {
        Own {
            of: Of::Blanks,
            numbers: Vec::with_capacity(n),
            texts: Vec::new(),
            doubles: Vec::new(),
            short: Vec::new(),
            long: HashMap::new(),
            most: 0,
        }
    }

    /// `None`: values of several kinds.
    #[inline]
    fn is(&mut self, of: Of) -> Option<()> {
        if self.of == Of::Blanks {
            self.of = of;
        }
        (self.of == of).then_some(())
    }

    /// The numbers of a block; `None`: too many different ones.
    fn numbers(&mut self, v: &[f64]) -> Option<()> {
        if self.of != Of::Doubles {
            let from = self.numbers.len();
            if self.small_numbers(v)? {
                return Some(());
            }
            self.numbers.truncate(from);
            self.as_doubles()?;
        }
        v.iter().try_for_each(|x| self.double(*x))
    }

    /// Numbers the small whole numbers there are as any other ones.
    fn as_doubles(&mut self) -> Option<()> {
        self.of = Of::Doubles;
        for k in std::mem::take(&mut self.numbers) {
            self.double(match k.checked_sub(1) {
                None => f64::from_bits(Numbers::BLANK),
                Some(x) => f64::from(x),
            })?;
        }
        Some(())
    }

    #[inline]
    fn double(&mut self, x: f64) -> Option<()> {
        if x.to_bits() == Numbers::BLANK {
            self.numbers.push(0);
            return Some(());
        }
        // (no text is as long)
        self.met(x.to_bits(), 9, |own| {
            if own.doubles.len() >= MOST.get() {
                return None;
            }
            own.doubles.push(x);
            own.most = u16::try_from(own.doubles.len()).ok()?;
            Some(own.most)
        })
    }

    /// The numbers of a block, when each is a small whole one.
    fn small_numbers(&mut self, v: &[f64]) -> Option<bool> {
        self.is(Of::Numbers)?;
        let from = self.numbers.len();
        self.numbers.resize(from.saturating_add(v.len()), 0);
        let out = self.numbers.get_mut(from..)?;
        let (fine, most) = bicraft_scan::wide(
            #[inline(always)]
            || {
                // (added to 2^52, a whole number is the last bits of the sum)
                const HIGH: f64 = 4_503_599_627_370_496.0;
                let (mut fine, mut most) = (true, 0u16);
                for (o, x) in out.iter_mut().zip(v) {
                    let none = x.to_bits() == Numbers::BLANK;
                    let near = x + HIGH;
                    // (a negative zero is written in another way)
                    let whole = (near - HIGH).to_bits() == x.to_bits();
                    fine &= none | (whole & (*x >= 0.0) & (*x < SMALL));
                    let k = if none {
                        0
                    } else {
                        (near.to_bits() as u16).wrapping_add(1)
                    };
                    most = most.max(k);
                    *o = k;
                }
                (fine, most)
            },
        );
        if fine {
            self.most = self.most.max(most);
        }
        Some(fine)
    }

    fn truths(&mut self, v: &[bool]) -> Option<()> {
        self.is(Of::Truths)?;
        self.numbers.extend(v.iter().map(|b| 1 + u16::from(*b)));
        self.most = 2;
        Some(())
    }

    /// `None`: too many different ones.
    #[inline]
    fn text(&mut self, t: &str) -> Option<()> {
        self.is(Of::Texts)?;
        let bytes = t.as_bytes();
        let (Ok(len), true) = (u8::try_from(bytes.len()), bytes.len() <= 8) else {
            let k = match self.long.get(t) {
                Some(k) => *k,
                None => {
                    let k = self.new_text(t)?;
                    self.long.insert(t.into(), k);
                    k
                }
            };
            self.numbers.push(k);
            return Some(());
        };
        let mut own = [0u8; 8];
        if let Some(to) = own.get_mut(..bytes.len()) {
            to.copy_from_slice(bytes);
        }
        self.short_text(u64::from_le_bytes(own), len, || t)
    }

    /// The pieces `at` of a text, `NO_TEXT` among them blanks; `None`: too many different ones.
    fn slices(&mut self, all: &str, at: &[(u32, u32)]) -> Option<()> {
        if at.iter().any(|(a, b)| a <= b) {
            self.is(Of::Texts)?;
        }
        for (a, b) in at {
            if a > b {
                self.numbers.push(0);
                continue;
            }
            let (from, len) = (*a as usize, b.wrapping_sub(*a));
            let eight = all.as_bytes().get(from..).and_then(|t| t.first_chunk::<8>());
            let (Some(eight), 0..=8) = (eight, len) else {
                self.text(all.get(from..*b as usize)?)?;
                continue;
            };
            // (the bytes past its end are zeros)
            let own = match len {
                0 => 0,
                len => u64::from_le_bytes(*eight) & (u64::MAX >> (64 - 8 * len)),
            };
            self.short_text(own, len as u8, || all.get(from..*b as usize).unwrap_or_default())?;
        }
        Some(())
    }

    /// The text of `len` bytes that `own` holds, which `text` gives.
    #[inline]
    fn short_text<'x>(&mut self, own: u64, len: u8, text: impl FnOnce() -> &'x str) -> Option<()> {
        self.met(own, len, |all| all.new_text(text()))
    }

    /// The value that `own` and `len` tell from any other, which `new` numbers the first time.
    #[inline]
    fn met(&mut self, own: u64, len: u8, new: impl FnOnce(&mut Own) -> Option<u16>) -> Option<()> {
        if self.short.is_empty() {
            self.short = vec![(0, u8::MAX, 0); PLACES];
        }
        let mut at = (own
            .wrapping_add(u64::from(len))
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            >> 40) as usize;
        loop {
            let mask = self.short.len().wrapping_sub(1);
            let slot = *self.short.get(at & mask)?;
            if (slot.0, slot.1) == (own, len) {
                self.numbers.push(slot.2);
                return Some(());
            }
            if slot.1 == u8::MAX {
                break;
            }
            at = at.wrapping_add(1);
        }
        let k = new(self)?;
        self.numbers.push(k);
        if usize::from(k).saturating_mul(2) > self.short.len() {
            let was = std::mem::take(&mut self.short);
            self.short = vec![(0, u8::MAX, 0); was.len().saturating_mul(4)];
            for (own, len, k) in was.into_iter().filter(|s| s.1 != u8::MAX) {
                self.keep(own, len, k);
            }
        }
        self.keep(own, len, k);
        Some(())
    }

    /// Notes a short text in the table, which has room.
    fn keep(&mut self, own: u64, len: u8, k: u16) {
        let mut at = (own
            .wrapping_add(u64::from(len))
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            >> 40) as usize;
        let mask = self.short.len().wrapping_sub(1);
        while let Some(slot) = self.short.get_mut(at & mask) {
            if slot.1 == u8::MAX {
                *slot = (own, len, k);
                return;
            }
            at = at.wrapping_add(1);
        }
    }

    fn new_text(&mut self, t: &str) -> Option<u16> {
        if self.texts.len() >= MOST.get() {
            return None;
        }
        self.texts.push(t.into());
        self.most = u16::try_from(self.texts.len()).ok()?;
        Some(self.most)
    }
}

/// A column that an expression reads, in the one row it is looked at in: the codes it has there and nowhere else.
pub(in super::super) struct Marked {
    pub(in super::super) mark: Codes,
    /// Whose values it has, and the column of the table that tells them in each row.
    pub(in super::super) values: Arc<ColData>,
    pub(in super::super) by: Arc<ColData>,
    pub(in super::super) through: Option<Codes>,
    /// Its whole numbers are held one a row.
    pub(in super::super) even: bool,
}

/// The numbers an expression has in the rows of a table, made a block at a time.
pub(in super::super) struct Rowed {
    whole: Whole,
    /// Whether they are dates.
    pub(in super::super) dates: bool,
}

impl Rowed {
    /// The numbers of the rows from `from` on, [`Numbers::BLANK`] a blank; `false`: some value is something else.
    pub(in super::super) fn fill(&self, from: usize, out: &mut [f64]) -> bool {
        converting(self.whole.known.convert, || {
            for (at, out) in (from..).step_by(BLOCK).zip(out.chunks_mut(BLOCK)) {
                let block = Block {
                    leaves: &self.whole.leaves,
                    known: &self.whole.known,
                    decoded: &[],
                    first: at,
                    from: at,
                    n: out.len(),
                    parts: &self.whole.parts,
                    held: Default::default(),
                    cut: None,
                    short: Default::default(),
                    wrongs: Default::default(),
                };
                let made = block.cells(&self.whole.node, None, &mut Vec::new());
                match made.numbers() {
                    Some((date, v)) if date == self.dates => out.copy_from_slice(v),
                    _ => {
                        let mut to = out.iter_mut();
                        let fine = made.each(block.n, &block.wrongs, |v| {
                            *to.next()? = match v {
                                Cell::Is(V::Blank) => f64::from_bits(Numbers::BLANK),
                                Cell::Is(V::Num(x)) if !self.dates => x,
                                Cell::Is(V::Date(x)) if self.dates => x,
                                _ => return None,
                            };
                            Some(())
                        });
                        if fine.is_none() {
                            return false;
                        }
                    }
                }
            }
            true
        })
    }
}

/// What a task gives.
enum Tried {
    Made(Own),
    /// A text was read past the characters decoded.
    Short,
    /// Its values are not numbered so.
    Not,
}

impl Own {
    /// These, and the values that `node` has in the rows of `block`.
    fn add<'t>(mut self, block: &Block<'t>, node: &'t Node) -> Tried {
        let made = block.cells(node, None, &mut Vec::new());
        if block.short.get() {
            return Tried::Short;
        }
        let kept = match (made.numbers(), made.truths()) {
            (Some((false, v)), _) => self.numbers(v),
            (Some(_), _) => None,
            (_, Some(v)) => self.truths(v),
            _ if let Some((all, at)) = made.slices() => self.slices(all, at),
            _ => made.each(block.n, &block.wrongs, |v| match v {
                Cell::Text(t) => self.text(t),
                Cell::Is(V::Blank) => {
                    self.numbers.push(0);
                    Some(())
                }
                Cell::Is(V::Num(x)) => self.numbers(&[x]),
                Cell::Is(_) | Cell::Err(_) => None,
            }),
        };
        match kept {
            Some(()) => Tried::Made(self),
            None => Tried::Not,
        }
    }

    /// [`Own::of`] by the different beginnings of the texts of the one leaf that has some: the expression is computed for
    /// each of these alone. `None`: too many are different, or they are not told so.
    fn by_beginnings(whole: &Whole, (from, to): (usize, usize), cut: Option<usize>) -> Option<Tried> {
        let mut texts = whole.leaves.iter().zip(&whole.reads);
        let (data, reads) = texts.find_map(|(l, reads)| match (&l.of, &l.by) {
            (Source::Texts(d), None) => Some((d, *reads)),
            _ => None,
        })?;
        let most = reads.or(cut).filter(|n| *n <= FEW_CHARACTERS)?;
        let mut seen = Beginnings::new(most, BEGINNINGS.get());
        let mut each: Vec<u16> = Vec::with_capacity(to.saturating_sub(from));
        data.values.beginnings(from..to, &mut seen, &mut each)?;
        let text = |t: &[u8]| std::str::from_utf8(t).map(|t| V::Text(t.to_string())).ok();
        let some = std::iter::once(Some(V::Blank)).chain(seen.texts().iter().map(|t| text(t)));
        let some = Column::of(Data::Vals(Arc::new(some.collect::<Option<Vec<V>>>()?)));
        let leaves = (whole.leaves.iter()).map(|l| {
            let of = match &l.of {
                Source::Texts(_) => some.clone(),
                Source::Column(c) if matches!(c.data, Data::Const(_)) => c.clone(),
                _ => return None,
            };
            Some(Leaf {
                at: None,
                by: None,
                of: Source::Column(of),
                err: None,
            })
        });
        let leaves = leaves.collect::<Option<Vec<Leaf>>>()?;
        let n = seen.texts().len().saturating_add(1);
        let mut own = Own::new(n);
        for at in (0..n).step_by(BLOCK) {
            let block = Block {
                leaves: &leaves,
                known: &whole.known,
                decoded: &[],
                first: at,
                from: at,
                n: BLOCK.min(n.saturating_sub(at)),
                parts: &whole.parts,
                held: Default::default(),
                // (what is read of them is told by the expression, or as it is computed)
                cut: reads.is_none().then_some(most),
                short: Default::default(),
                wrongs: Default::default(),
            };
            match own.add(&block, &whole.node) {
                Tried::Made(made) => own = made,
                other => return Some(other),
            }
        }
        let of = std::mem::take(&mut own.numbers);
        own.numbers = each
            .iter()
            .map(|k| of.get(usize::from(*k)).copied().unwrap_or(0))
            .collect();
        Some(Tried::Made(own))
    }

    /// The values `from..to` of `whole`, of whose texts the first `cut` characters are decoded.
    fn of(whole: &Whole, (from, to): (usize, usize), cut: Option<usize>) -> Tried {
        let mut own = Own::new(to.saturating_sub(from));
        let mut decoded: Vec<Option<Decoded>> = Vec::new();
        for at in (from..to).step_by(BLOCK) {
            let n = BLOCK.min(to.saturating_sub(at));
            // (decoded some blocks at a time: they stay in a core's own cache)
            let since = at.saturating_sub(from) % DECODED;
            let first = at.saturating_sub(since);
            if since == 0 {
                decoded = whole
                    .leaves
                    .iter()
                    .zip(&whole.reads)
                    .map(|(leaf, most)| match &leaf.of {
                        _ if leaf.by.is_some() => None,
                        Source::Texts(d) => {
                            let some = at..at.saturating_add(DECODED).min(to);
                            d.values.decoded(some, most.or(cut))
                        }
                        _ => None,
                    })
                    .collect();
            }
            let block = Block {
                leaves: &whole.leaves,
                known: &whole.known,
                decoded: &decoded,
                first,
                from: at,
                n,
                parts: &whole.parts,
                held: Default::default(),
                cut,
                short: Default::default(),
                wrongs: Default::default(),
            };
            match own.add(&block, &whole.node) {
                Tried::Made(made) => own = made,
                other => return other,
            }
        }
        Tried::Made(own)
    }
}

/// The numbers of the tasks as those of all; `None`: too many different values, or of several kinds.
fn together(mut all: Vec<Own>, task: usize) -> Option<Classes> {
    if all.iter().any(|o| o.of == Of::Doubles) {
        let small = all.iter_mut().filter(|o| o.of == Of::Numbers);
        small.map(Own::as_doubles).collect::<Option<()>>()?;
    }
    let mut of = Of::Blanks;
    for own in all.iter().filter(|o| o.of != Of::Blanks) {
        if of != Of::Blanks && of != own.of {
            return None;
        }
        of = own.of;
    }
    if of == Of::Doubles {
        let mut met: HashMap<u64, u32> = HashMap::new();
        let mut values = vec![V::Blank];
        let mut parts = Vec::with_capacity(all.len());
        for own in all {
            let mut to = Vec::with_capacity(own.doubles.len().saturating_add(1));
            to.push(0);
            for x in own.doubles {
                let next = u32::try_from(values.len()).ok()?;
                to.push(*met.entry(x.to_bits()).or_insert_with(|| {
                    values.push(V::Num(x));
                    next
                }));
            }
            parts.push((own.numbers, to));
        }
        return Some(Classes {
            parts,
            task,
            card: values.len(),
            values: Column::of(Data::Vals(Arc::new(values))),
        });
    }
    if of != Of::Texts {
        let most = all.iter().map(|o| o.most).max().unwrap_or(0);
        let same: Vec<u32> = (0..=u32::from(most)).collect();
        let card = same.len();
        let value = |k: &u32| match (k.checked_sub(1), of) {
            (None, _) => V::Blank,
            (Some(k), Of::Truths) => V::Bool(k == 1),
            (Some(k), _) => V::Num(f64::from(k)),
        };
        let values = Column::of(Data::Vals(Arc::new(same.iter().map(value).collect())));
        let parts = all.into_iter().map(|o| (o.numbers, same.clone())).collect();
        return Some(Classes {
            parts,
            task,
            card,
            values,
        });
    }
    let mut met: HashMap<Box<str>, u32> = HashMap::new();
    let mut values = vec![V::Blank];
    let mut parts = Vec::with_capacity(all.len());
    for own in all {
        let mut to = Vec::with_capacity(own.texts.len().saturating_add(1));
        to.push(0);
        for t in own.texts {
            let next = u32::try_from(met.len().saturating_add(1)).ok()?;
            to.push(*met.entry(t).or_insert_with_key(|t| {
                values.push(V::Text(t.to_string()));
                next
            }));
        }
        parts.push((own.numbers, to));
    }
    let card = met.len().saturating_add(1);
    let values = Column::of(Data::Vals(Arc::new(values)));
    Some(Classes {
        parts,
        task,
        card,
        values,
    })
}

impl Classes {
    /// Those of the values `made` of the numbers these are; `None`: they are not numbered.
    fn then(self, made: &Column) -> Option<Classes> {
        if made.fails() {
            return None;
        }
        let all: Vec<V> = (0..self.card).map(|k| made.get(k).into_owned()).collect();
        let mut values: Vec<V> = Vec::new();
        let mut met: HashMap<(u8, u64, String), u32> = HashMap::new();
        let (mut to, task) = (Vec::with_capacity(all.len()), self.task);
        for v in all {
            // (what tells it from any other value)
            let key = match &v {
                V::Blank => (0, 0, String::new()),
                V::Num(x) => (1, x.to_bits(), String::new()),
                V::Date(x) => (2, x.to_bits(), String::new()),
                V::Bool(b) => (3, u64::from(*b), String::new()),
                V::Text(t) => (4, 0, t.clone()),
                V::Cur(n) => (5, *n as u64, String::new()),
                V::Whole(n) => (6, *n as u64, String::new()),
                V::Large(n) => (7, 0, n.to_string()),
            };
            let next = u32::try_from(values.len()).ok()?;
            to.push(*met.entry(key).or_insert_with(|| {
                values.push(v);
                next
            }));
        }
        let card = values.len();
        let through = |k: &u32| to.get(*k as usize).copied().unwrap_or(0);
        let parts = self.parts.into_iter();
        let parts = parts
            .map(|(own, all)| (own, all.iter().map(through).collect()))
            .collect();
        let values = Column::of(Data::Vals(Arc::new(values)));
        Some(Classes {
            parts,
            task,
            card,
            values,
        })
    }
}

/// Takes out of `node` the innermost expression through which it reads its leaves, `parts` being what it has several
/// times: the hour of a moment, whatever is made of it. It is read as the leaf `new` then. `None`: it reads them in
/// several ways, or is that expression itself.
fn innermost(node: &mut Node, parts: &mut Vec<Node>, new: usize) -> Option<Node> {
    fn reads(n: &mut Node) -> bool {
        match n {
            Node::Leaf(_) | Node::Shared(_) => true,
            n => n.made_of().into_iter().any(reads),
        }
    }
    fn renamed(n: &mut Node, new: usize) {
        match n {
            Node::Shared(_) => *n = Node::Leaf(new),
            n => n.made_of().into_iter().for_each(|n| renamed(n, new)),
        }
    }
    if parts.len() == 1 {
        let mut leaves = Vec::new();
        node.leaves(0, &mut leaves);
        if !leaves.is_empty() || matches!(node, Node::Shared(_)) {
            return None;
        }
        renamed(node, new);
        return parts.pop();
    }
    if !parts.is_empty() {
        return None;
    }
    let mut at = node;
    let mut deep = 0usize;
    loop {
        let reading: Vec<usize> = (at.made_of().into_iter().enumerate())
            .filter_map(|(k, n)| reads(n).then_some(k))
            .collect();
        let [one] = reading.as_slice() else {
            break;
        };
        if matches!(at.made_of().into_iter().nth(*one), Some(Node::Leaf(_)) | None) {
            break;
        }
        at = at.made_of().into_iter().nth(*one)?;
        deep = deep.saturating_add(1);
    }
    // (a variable read inside is defined outside)
    let own = at.leaves(usize::MAX, &mut Vec::new());
    (deep > 0 && own).then(|| std::mem::replace(at, Node::Leaf(new)))
}

impl Run<'_, '_, '_> {
    /// `x`, read in the one row of `f` where the columns it reads are `marked`, for the rows of their table; `None`: it
    /// reads something else, or is not computed whole.
    fn in_rows(&mut self, x: &X, f: &std::rc::Rc<Frame>, marked: &[Marked]) -> Out<Option<Whole>> {
        if operations(x, MAX_DEPTH) == 0 || !self.fits(x, &mut Vec::new(), MAX_DEPTH) {
            return Ok(None);
        }
        let mut found = Found::default();
        let Some(mut node) = self.node(x, f, &mut found, MAX_DEPTH)? else {
            return Ok(None);
        };
        let marks: Vec<&Codes> = marked.iter().map(|m| &m.mark).collect();
        if !self.told_once(&found, f, &marks)? {
            return Ok(None);
        }
        let mut leaves = Vec::with_capacity(found.leaves.len());
        for c in found.leaves {
            let mut by = None;
            let of = match &c.data {
                _ if c.err.is_some() => return Ok(None),
                Data::Const(_) => Source::Column(c),
                Data::Coded(d, codes) => {
                    let Some(m) = marked.iter().find(|m| Arc::ptr_eq(&m.mark, codes)) else {
                        return Ok(None);
                    };
                    if m.even {
                        Source::Even(Arc::clone(&m.values), m.values.derived.get())
                    } else {
                        by = Some(InRows {
                            data: Arc::clone(&m.by),
                            through: m.through.clone(),
                        });
                        match d.of_texts() {
                            true => Source::Texts(Arc::clone(&m.values)),
                            false => Source::Column(d.all().clone()),
                        }
                    }
                }
                _ => return Ok(None),
            };
            leaves.push(Leaf {
                at: None,
                by,
                of,
                err: None,
            });
        }
        let parts = shared(&mut node);
        let reads = vec![None; leaves.len()];
        Ok(Some(Whole {
            node,
            leaves,
            known: self.known().clone(),
            parts,
            reads,
            // (blocks are read here one at a time)
            numbers: None,
        }))
    }

    /// The small numbers of the values of `x` in each of the `n` rows of the table whose columns are `marked` in `f`;
    /// `None`: as [`Run::classes`].
    pub(in super::super) fn classes_in_rows(
        &mut self,
        x: &X,
        f: &std::rc::Rc<Frame>,
        marked: &[Marked],
        n: usize,
    ) -> Out<Option<Classes>> {
        match self.in_rows(x, f, marked)? {
            // (half as many values as rows in the first task: they are too many, and the last one would say so)
            Some(whole) => {
                let most = task_of(n) / 2;
                self.classes_whole(whole, (n, most), STARTS.len().saturating_sub(1))
            }
            None => Ok(None),
        }
    }

    /// The numbers of `x` in the rows of the table whose columns are `marked` in `f`; `None`: they are something else.
    pub(in super::super) fn numbers_in_rows_of(
        &mut self,
        x: &X,
        f: &std::rc::Rc<Frame>,
        marked: &[Marked],
        n: usize,
    ) -> Out<Option<Rowed>> {
        let Some(whole) = self.in_rows(x, f, marked)? else {
            return Ok(None);
        };
        // (the first rows say whether they are dates)
        let some = n.min(BLOCK);
        let mut rowed = Rowed { whole, dates: false };
        for dates in [false, true] {
            rowed.dates = dates;
            if rowed.fill(0, &mut vec![0.0; some]) {
                return Ok(Some(rowed));
            }
        }
        Ok(None)
    }

    /// The numbers of the values of `x` for each value of the column whose data are `data`: in the one row of `f` that
    /// column has the codes `one`. `None`: they are not told so, or too many are different.
    pub(in super::super) fn classes(
        &mut self,
        x: &X,
        f: &std::rc::Rc<Frame>,
        (data, one): (&Arc<ColData>, &Codes),
    ) -> Out<Option<Classes>> {
        if operations(x, MAX_DEPTH) == 0 || !self.fits(x, &mut Vec::new(), MAX_DEPTH) {
            return Ok(None);
        }
        if let Some(told) = self.bands(x, f, (data, one))? {
            return Ok(Some(told));
        }
        // (first by what the column is read through, then by the whole when that has many values itself)
        for inner in [true, false] {
            if let Some(told) = self.classes_by(x, f, (data, one), inner)? {
                return Ok(told);
            }
        }
        Ok(None)
    }

    /// [`Run::classes`], by the values of what is innermost in `x` (`inner`) or of `x`; `None`: not so.
    fn classes_by(
        &mut self,
        x: &X,
        f: &std::rc::Rc<Frame>,
        (data, one): (&Arc<ColData>, &Codes),
        inner: bool,
    ) -> Out<Option<Option<Classes>>> {
        let mut found = Found::default();
        let Some(mut node) = self.node(x, f, &mut found, MAX_DEPTH)? else {
            return Ok(Some(None));
        };
        if !self.told_once(&found, f, &[one])? {
            return Ok(Some(None));
        }
        let n = data.values.len();
        let mut leaves = Vec::with_capacity(found.leaves.len());
        for c in found.leaves {
            let of = match &c.data {
                _ if c.err.is_some() => return Ok(Some(None)),
                Data::Const(_) => Source::Column(c),
                Data::Coded(d @ Dict::Model(..), codes) if Arc::ptr_eq(codes, one) => {
                    match numbers_as_doubles(data) {
                        _ if d.of_texts() => Source::Texts(Arc::clone(data)),
                        Some(date) => Source::Numbers(Arc::clone(data), date, data.values.blank_codes()),
                        None => Source::Column(d.all().clone()),
                    }
                }
                _ => return Ok(Some(None)),
            };
            leaves.push(Leaf {
                at: None,
                by: None,
                of,
                err: None,
            });
        }
        let mut parts = shared(&mut node);
        // (first what the column is read through, then what is made of its few values)
        let read: Vec<usize> = (0..leaves.len())
            .filter(|k| !matches!(leaves.get(*k).map(|l| &l.of), Some(Source::Column(c)) if matches!(c.data, Data::Const(_))))
            .collect();
        if inner
            && read.len() == leaves.len()
            && let Some(inner) = innermost(&mut node, &mut parts, leaves.len())
        {
            let new = leaves.len();
            let Some(made) = self.classes_made(inner, Vec::new(), leaves, (n, THROUGH.get()))? else {
                return Ok(None);
            };
            let card = made.card;
            node.renumber(&|k| if k == new { 0 } else { usize::MAX });
            let values = Leaf {
                at: None,
                by: None,
                of: Source::Column(made.values.clone()),
                err: None,
            };
            let outer = self.made_whole(node, vec![values], card)?;
            return Ok(Some(made.then(&outer)));
        }
        Ok(match inner {
            // (it is read through nothing)
            true => None,
            false => {
                // (many values, each of half a task or more its own: they are no small numbers, and one thread puts together
                // those of the tasks)
                let most = match n > MOST.get() {
                    true => (n / WAVE).clamp(LEAST.get(), TASK) / 2,
                    false => usize::MAX,
                };
                Some(self.classes_made(node, parts, leaves, (n, most))?)
            }
        })
    }

    /// [`Run::classes`] of `node`, whose leaves are read and whose repeated parts are `parts`, for `n` values, of which
    /// `most` are different in a task.
    fn classes_made(
        &mut self,
        node: Node,
        parts: Vec<Node>,
        leaves: Vec<Leaf>,
        (n, most): (usize, usize),
    ) -> Out<Option<Classes>> {
        let every = || parts.iter().chain([&node]);
        let reads = super::super::blocks::characters_read(every(), leaves.len());
        let starts = (0..leaves.len()).all(|k| {
            !matches!(leaves.get(k).map(|l| &l.of), Some(Source::Texts(_))) || every().all(|n| n.starts(k))
        });
        // (a text whose characters read are told is decoded that far, and is not one cut short)
        let first = match starts && reads.iter().any(Option::is_none) {
            true => 0,
            false => STARTS.len().saturating_sub(1),
        };
        let whole = Whole {
            node,
            leaves,
            known: self.known().clone(),
            parts,
            numbers: None,
            reads: match first {
                0 => vec![None; reads.len()],
                _ => reads,
            },
        };
        self.classes_whole(whole, (n, most), first)
    }

    /// The numbers of the `n` values of `whole`, of whose texts [`STARTS`] from `first` on are decoded.
    fn classes_whole(
        &mut self,
        whole: Whole,
        (n, most): (usize, usize),
        first: usize,
    ) -> Out<Option<Classes>> {
        let task = task_of(n);
        let beginnings = std::sync::atomic::AtomicBool::new(true);
        let level = AtomicU8::new(u8::try_from(first).unwrap_or(0));
        let one = |t: usize| -> Option<Own> {
            let from = t.saturating_mul(task);
            let rows = (from, from.saturating_add(task).min(n));
            converting(whole.known.convert, || {
                loop {
                    let own = level.load(Ordering::Relaxed);
                    let cut = STARTS.get(usize::from(own)).copied().flatten();
                    let made = match beginnings.load(Ordering::Relaxed) {
                        true => Own::by_beginnings(&whole, rows, cut),
                        false => None,
                    };
                    let made = made.unwrap_or_else(|| {
                        beginnings.store(false, Ordering::Relaxed);
                        Own::of(&whole, rows, cut)
                    });
                    match made {
                        Tried::Made(made) => return Some(made),
                        Tried::Not => return None,
                        // (the tasks after this one decode more at once)
                        Tried::Short => {
                            level.fetch_max(own.saturating_add(1), Ordering::Relaxed);
                        }
                    }
                }
            })
        };
        let tasks = n.div_ceil(task);
        // (a first task alone says whether the values are few)
        let mut made = Vec::with_capacity(tasks);
        for wave in [0..tasks.min(1), 1..tasks.max(1)] {
            let from = wave.start;
            for from in (from..wave.end).step_by(WAVE) {
                let some = WAVE.min(wave.end.saturating_sub(from));
                let all = pool::map(some, |t| one(from.saturating_add(t)))
                    .unwrap_or_else(|| (0..some).map(|t| one(from.saturating_add(t))).collect());
                let few = |o: &Own| o.of == Of::Numbers || usize::from(o.most) <= most;
                let all = all.into_iter().collect::<Option<Vec<Own>>>();
                let Some(all) = all.filter(|all| all.iter().all(few)) else {
                    return Ok(None);
                };
                self.step_rows(
                    some.saturating_mul(task),
                    some.saturating_mul(task).saturating_mul(2),
                )?;
                made.extend(all);
            }
        }
        Ok(together(made, task))
    }
}

/// Whether the values of `d` are read as doubles a block at a time, and are dates; `None`: they are not, or some alone are (a
/// column that a question makes may hold numbers beside texts).
fn numbers_as_doubles(d: &ColData) -> Option<bool> {
    let kinds = d.values.kinds();
    if kinds.none() || d.values.texts() || kinds.any(Kinds::INT) || kinds.any(Kinds::CURRENCY) {
        return None;
    }
    if !d.values.numbers(0, &mut [0.0]) {
        return None;
    }
    if kinds.any(Kinds::REAL) {
        return kinds.all(Kinds::REAL).then_some(false);
    }
    // (those of a file are of one type; those held one by one are looked at)
    let date = |v: &CellValue| matches!(v, CellValue::Null | CellValue::DateTime(_));
    let one_type = !matches!(d.values.held(), Held::Cells) || d.values.doubles(0, &mut [0.0]).is_some();
    (one_type || d.values.cells().all(|v| date(&v))).then_some(true)
}

#[path = "preview_eval_batch_bands.rs"]
pub(in super::super) mod bands;

#[cfg(test)]
#[path = "preview_eval_batch_classes_tests.rs"]
mod tests;
