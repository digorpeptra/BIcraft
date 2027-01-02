//! An expression of a column that reads only a part of its values is one of that part (`docs/dev/engine.md`,
//! "Columns in parts"): the first letters of a code, the piece between two marks, how
//! many characters it has, the hour of a moment. What it reads is
//! told from its operators, then shown for every length its texts have: where the characters read are the same for all the
//! values that share a part, the expression is computed for one value of each.
//!
//! Role: infer dax-expression column (fast-path)

use bicraft_env::seams::Seam;
use bicraft_locale::vb;

use super::super::super::super::super::store::{CutPart, Cuts, Layout, Which};
use super::super::super::super::pieces;
use super::super::super::super::text::millis_into;
use super::super::super::text::Op;
use super::*;

/// Most parts read together, and most values they may have together.
const TOGETHER: Seam = Seam::new("batch::parts::TOGETHER", 3);
const VALUES: Seam = Seam::new("batch::parts::VALUES", 1 << 17);

/// The first day of which nothing is written otherwise than of the others, and the one after the last there is.
const DAYS: std::ops::Range<f64> = 1.0..2_958_466.0;

#[cfg(test)]
thread_local! {
    /// Expressions computed for the values of a part since they were counted.
    pub(in super::super::super) static PARTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The numbers that tell the rows apart: those of a column, of a part of one, or of several of its parts together.
#[derive(Clone)]
pub(super) enum By {
    Column(Arc<ColData>),
    Part(Arc<Cuts>, Which),
    Together(Arc<Vec<u32>>, usize),
}

impl By {
    pub(super) fn col(&self) -> scan::Col<'_> {
        match self {
            By::Column(d) => d.codes.col(),
            By::Part(cuts, which) => cuts.held(*which).map_or(scan::Col::Plain(&[]), CutPart::col),
            By::Together(codes, _) => scan::Col::Plain(codes),
        }
    }

    /// A value for each number, by its code, where they are those of one part of the column `d`: a blank has its own.
    pub(super) fn part_of(&self, d: &ColData) -> Option<&[u32]> {
        match self {
            By::Part(cuts, which) if Arc::ptr_eq(cuts, &d.derived.get().cuts) => {
                cuts.held(*which).map(CutPart::of)
            }
            _ => None,
        }
    }

    pub(super) fn len(&self) -> usize {
        match self {
            By::Column(d) => d.values.len(),
            By::Part(cuts, which) => cuts.held(*which).map_or(0, |p| p.of().len()),
            By::Together(_, n) => *n,
        }
    }
}

/// The parts of a column that an expression reads.
pub(super) struct Parted {
    pub(super) by: By,
    /// A value of the column, by its code, for each number.
    pub(super) of: Arc<Vec<u32>>,
}

/// The variables around a part of an expression, and the layer they are read in.
type Around<'t> = Vec<(&'t [(Slot, Bound)], usize)>;

/// A part of an expression that is computed of the lengths of the parts of a text.
struct Sized<'t> {
    x: &'t X,
    layer: usize,
    around: Around<'t>,
}

/// What an expression reads of the values of a column.
#[derive(Default)]
struct Reading<'t> {
    day: bool,
    second: bool,
    /// The pieces it takes: `LEFT`, `RIGHT` or `MID`, and their numbers.
    pieces: Vec<(Op, Vec<Sized<'t>>)>,
    /// The lengths and places it reads otherwise.
    lengths: Vec<Sized<'t>>,
    /// The mark it looks for.
    mark: Option<u8>,
    /// Some length or place is read.
    sized: bool,
}

/// The day and the second of the day of a moment, as twice the second that `SECOND` cuts it to, and one more where `FORMAT`
/// writes the next one: all that the functions of a moment read. `None`: it is written with the next day.
fn told(x: f64) -> Option<(u32, u32)> {
    if !DAYS.contains(&x) {
        return None;
    }
    let halves = u32::try_from(millis_into(x) / 500).ok()?;
    (halves < 2 * 86_400 - 1).then_some((x.floor() as u32, halves))
}

/// The one character looked for by `SEARCH` or `FIND`, when it may be a mark.
fn mark_of(x: &X) -> Option<u8> {
    let X::Const(V::Text(t)) = x else { return None };
    match t.as_bytes() {
        [b] if b.is_ascii_graphic() && !b.is_ascii_alphanumeric() && !b"*?~".contains(b) => Some(*b),
        _ => None,
    }
}

/// The characters `from..to` of the text of each length.
type Range = (u32, u32);

/// A sequence of parts, and what is read of a text of such lengths.
struct Shape<'s> {
    lens: &'s [u32],
    pieces: Vec<Range>,
    lengths: Vec<String>,
}

/// Where each part starts, and the end of the text; `marked`: whether a mark follows each.
fn starts(lens: &[u32], marked: &[bool]) -> (Vec<u32>, u32) {
    let mut at = 0u32;
    let mut all = Vec::with_capacity(lens.len());
    for (l, m) in lens.iter().zip(marked) {
        all.push(at);
        at = at.saturating_add(*l).saturating_add(u32::from(*m));
    }
    (all, at)
}

/// The parts that have a character in `from..to`.
fn touched(lens: &[u32], marked: &[bool], (from, to): Range) -> impl Iterator<Item = usize> {
    let (starts, _) = starts(lens, marked);
    let inside = move |(s, l): (u32, u32)| s < to && from < s.saturating_add(l) && from < to;
    let all: Vec<bool> = starts.into_iter().zip(lens.iter().copied()).map(inside).collect();
    all.into_iter().enumerate().filter_map(|(p, t)| t.then_some(p))
}

/// Whether what is read of every text is the same for those that have the same values of the parts `of`.
fn told_by(shapes: &[Shape<'_>], marked: &[bool], of: &BTreeSet<usize>) -> bool {
    type Read = (Option<(usize, i64)>, Option<(usize, i64)>, u32);
    let mut met: HashMap<Vec<u32>, (Vec<Read>, &[String])> = HashMap::new();
    for s in shapes {
        let (starts, _) = starts(s.lens, marked);
        let from = |p: Option<usize>, at: u32| {
            let p = p?;
            Some((p, i64::from(at) - i64::from(starts.get(p).copied()?)))
        };
        let mut reads = Vec::with_capacity(s.pieces.len());
        for (a, b) in &s.pieces {
            let all: Vec<usize> = touched(s.lens, marked, (*a, *b)).collect();
            if !all.iter().all(|p| of.contains(p)) {
                return false;
            }
            // (one that has no part has marks alone)
            let len = if all.is_empty() { b.saturating_sub(*a) } else { 0 };
            reads.push((from(all.first().copied(), *a), from(all.last().copied(), *b), len));
        }
        let key: Vec<u32> = of.iter().filter_map(|p| s.lens.get(*p)).copied().collect();
        let own = (reads, s.lengths.as_slice());
        if *met.entry(key).or_insert_with(|| own.clone()) != own {
            return false;
        }
    }
    true
}

/// Whether `one` reads of its column only which of its values are blank: it is the same for all the others.
pub(super) fn reads_blanks_alone(u: &Under<'_>, one: &One<'_>) -> bool {
    let (Read::Own(c), Some(x)) = (one.of, one.x) else {
        return false;
    };
    let mut reading = Reading::default();
    let whole = !reads(u, c, x, one.layer, &Vec::new(), &mut reading, MAX_DEPTH);
    let more = reading.day || reading.second || reading.sized || reading.mark.is_some();
    !whole && !more && reading.pieces.is_empty() && reading.lengths.is_empty()
}

impl Run<'_, '_, '_> {
    /// The part of the column it reads that tells `one`, for the `n` rows of its table. `None`: it reads more, or that
    /// column has no parts.
    pub(super) fn parted(&mut self, u: &Under<'_>, one: &One<'_>, n: usize) -> Out<Option<Parted>> {
        let (Read::Own(c), Some(x)) = (one.of, one.x) else {
            return Ok(None);
        };
        let data = self.eng.col_values(c)?;
        let Some(bytes) = Cuts::making_bytes(&data).filter(|_| data.codes.len() == n) else {
            return Ok(None);
        };
        let mut reading = Reading::default();
        if !reads(u, c, x, one.layer, &Vec::new(), &mut reading, MAX_DEPTH) {
            return Ok(None);
        }
        let (moment, text) = (
            reading.day || reading.second,
            reading.sized || !reading.pieces.is_empty(),
        );
        let which = match (moment, text) {
            (true, false) if reading.day != reading.second => match reading.day {
                true => Which::Day,
                false => Which::Second,
            },
            // (lengths, and no place of a mark)
            (false, true) if reading.pieces.is_empty() && reading.mark.is_none() => Which::Length,
            (false, true) => Which::Piece(false, 0),
            _ => return Ok(None),
        };
        let cuts = Arc::clone(&data.derived.get().cuts);
        // (a sample says whether all the texts are worth cutting)
        let which = match which {
            Which::Piece(..) => {
                let Some((other, seen)) = cuts.seen(&data, reading.mark) else {
                    return Ok(None);
                };
                let which = Which::Piece(other, 0);
                if !cuts.made(which) && self.pieces_read(u, c, &reading, seen)?.is_none() {
                    return Ok(None);
                }
                which
            }
            which => which,
        };
        if !cuts.made(which) && !self.eng.keep_soft(&|| "a column's values in parts".into(), bytes) {
            return Ok(None);
        }
        let (other, parts): (bool, Vec<usize>) = match which {
            Which::Piece(other, _) => {
                let Some(cut) = cuts.texts(&data, other) else {
                    return Ok(None);
                };
                match self.pieces_read(u, c, &reading, &cut.layout)? {
                    Some(parts) => (other, parts),
                    None => return Ok(None),
                }
            }
            Which::Length => {
                return Ok(cuts.lengths(&data, pieces::length).map(|p| Parted {
                    of: Arc::new(p.of().to_vec()),
                    by: By::Part(Arc::clone(&cuts), which),
                }));
            }
            Which::Day | Which::Second => {
                let day = which == Which::Day;
                return Ok(cuts.moments(&data, day, told).map(|p| Parted {
                    of: Arc::new(p.of().to_vec()),
                    by: By::Part(Arc::clone(&cuts), which),
                }));
            }
        };
        let made = match parts.as_slice() {
            [p] => cuts.held(Which::Piece(other, *p)).map(|part| Parted {
                of: Arc::new(part.of().to_vec()),
                by: By::Part(Arc::clone(&cuts), Which::Piece(other, *p)),
            }),
            all => {
                self.step(n, n.saturating_mul(4))?;
                together(&cuts, (other, all), &data)
            }
        };
        Ok(made)
    }

    /// The parts of the texts of `c`, cut as `cut` says, that tell all that `reading` reads of them.
    fn pieces_read(
        &mut self,
        u: &Under<'_>,
        c: ColId,
        reading: &Reading<'_>,
        cut: &Layout,
    ) -> Out<Option<Vec<usize>>> {
        if reading.mark.is_some() && reading.mark != cut.mark {
            return Ok(None);
        }
        // (where the lengths are too many to be looked at one by one, a place told by none of them, in the parts that
        // start at the same place in every text)
        let same: Vec<u32>;
        let all: Vec<&[u32]> = match &cut.shapes {
            Some(all) => all.iter().map(Vec::as_slice).collect(),
            None if reading.sized => return Ok(None),
            None => {
                same = cut.ends.iter().map(|e| e.0).collect();
                vec![&same]
            }
        };
        let text = |lens: &&[u32]| {
            let mark = cut.mark.map_or(' ', char::from);
            let mut text = String::new();
            for (l, marked) in lens.iter().zip(&cut.marked) {
                text.extend(std::iter::repeat_n('x', *l as usize));
                text.extend(marked.then_some(mark));
            }
            V::Text(text)
        };
        let texts = Column::of(Data::Vals(Arc::new(all.iter().map(text).collect())));
        let m = all.len();
        let f = Frame::new(
            m,
            Some((Rc::clone(&u.f), Some(Arc::new(vec![0; m])))),
            Rc::clone(&u.f.ctx),
        );
        let rest = Rest::Codes(Read::Own(c), texts);
        let new = |lens| Shape {
            lens,
            pieces: Vec::new(),
            lengths: Vec::new(),
        };
        let mut shapes: Vec<Shape<'_>> = all.into_iter().map(new).collect();
        for (op, numbers) in &reading.pieces {
            let mut made = Vec::with_capacity(numbers.len());
            for x in numbers {
                let Some(c) = self.of_lengths(u, x, &f, &rest)? else {
                    return Ok(None);
                };
                made.push(c);
            }
            for (i, s) in shapes.iter_mut().enumerate() {
                let number = |k: usize| match made.get(k).map(|c| c.get(i)).as_deref() {
                    Some(V::Num(x)) if (0.0..1.0e9).contains(x) => Some(pieces::nearest(*x) as u32),
                    _ => None,
                };
                let first = if made.is_empty() { Some(1) } else { number(0) };
                let (_, end) = starts(s.lens, &cut.marked);
                let range = match (op, first) {
                    (Op::Left, Some(n)) => Some((0, n)),
                    (Op::Right, Some(n)) => Some((end.saturating_sub(n), end)),
                    (Op::Mid, Some(from)) => from
                        .checked_sub(1)
                        .zip(number(1))
                        .map(|(a, n)| (a, a.saturating_add(n))),
                    _ => None,
                };
                let Some((a, b)) = range else { return Ok(None) };
                s.pieces.push((a.min(end), b.min(end)));
            }
        }
        for x in &reading.lengths {
            let Some(c) = self.of_lengths(u, x, &f, &rest)? else {
                return Ok(None);
            };
            for (i, s) in shapes.iter_mut().enumerate() {
                s.lengths.push(format!("{:?}", c.get(i)));
            }
        }
        if cut.shapes.is_none() {
            // (places are the same up to the end of the first part whose length changes, at its shortest: from the start
            // of the texts, and from their end)
            let far = |all: &mut dyn Iterator<Item = (&Range, &bool)>, first: bool| {
                let mut known = 0u32;
                for ((least, most), marked) in all {
                    let mark = u32::from(*marked);
                    known = known.saturating_add(*least);
                    known = known.saturating_add(if first && least != most { 0 } else { mark });
                    if least != most {
                        break;
                    }
                }
                known.max(1)
            };
            let each = || cut.ends.iter().zip(&cut.marked);
            let known = (far(&mut each(), true), far(&mut each().rev(), false));
            let far = |(op, _): &(Op, _), s: &Shape<'_>, k: usize| match (op, s.pieces.get(k)) {
                (Op::Right, Some((a, b))) => b.saturating_sub(*a) >= known.1,
                (_, Some((_, b))) => *b >= known.0,
                _ => true,
            };
            let s = shapes.first();
            if s.is_none_or(|s| reading.pieces.iter().enumerate().any(|(k, p)| far(p, s, k))) {
                return Ok(None);
            }
        }
        let held = |p: &usize| cut.held.get(*p) == Some(&true);
        let own: BTreeSet<usize> = shapes
            .iter()
            .flat_map(|s| s.pieces.iter().flat_map(|r| touched(s.lens, &cut.marked, *r)))
            .collect();
        if own.len() > TOGETHER.get() || !own.iter().all(held) {
            return Ok(None);
        }
        if !own.is_empty() && told_by(&shapes, &cut.marked, &own) {
            return Ok(Some(own.into_iter().collect()));
        }
        // (the length of another part may tell the rest)
        for p in (0..cut.held.len()).filter(held) {
            let mut more = own.clone();
            if more.insert(p) && more.len() <= TOGETHER.get() && told_by(&shapes, &cut.marked, &more) {
                return Ok(Some(more.into_iter().collect()));
            }
        }
        Ok(None)
    }

    /// A number read of the texts `rest`, in the rows of `f`; `None`: some have none.
    fn of_lengths(
        &mut self,
        u: &Under<'_>,
        x: &Sized<'_>,
        f: &Rc<Frame>,
        rest: &Rest,
    ) -> Out<Option<Column>> {
        for (bound, layer) in &x.around {
            for (s, b) in *bound {
                let Bound::X(b) = b else { return Ok(None) };
                let Some(c) = self.computed_at(u, b, *layer, f, rest, MAX_DEPTH)? else {
                    return Ok(None);
                };
                self.hold(*s, Held::Column(Rc::clone(f), c));
            }
        }
        let made = self.computed_at(u, x.x, x.layer, f, rest, MAX_DEPTH)?;
        Ok(made.filter(|c| !c.fails()))
    }

    /// The value of `one` for each number of its part.
    pub(super) fn by_part(&mut self, u: &Under<'_>, one: &One<'_>, part: &Parted) -> Out<Option<Column>> {
        #[cfg(test)]
        PARTED.with(|p| p.set(p.get().saturating_add(1)));
        let made = self.by_value_of(u, one, Some(part.of.to_vec()))?;
        // (which value is an error is told by another way)
        Ok(made.filter(|c| !c.fails()))
    }
}

impl Run<'_, '_, '_> {
    /// Whether `x`, which reads the column `c` alone in the rows `own` of `home`, holds in each row, and in the one that
    /// stands for those without a match. `None`: it reads more than a part of the column, or gives something else.
    pub(in super::super) fn kept_by_a_part(
        &mut self,
        (home, own): (TabId, Rows),
        c: ColId,
        x: &X,
        f: &Rc<Frame>,
    ) -> Out<Option<Vec<bool>>> {
        let under = Under {
            t: home,
            cols: self.eng.value_cols(home),
            layers: vec![Layer { own, makes: None }],
            f: Rc::clone(f),
        };
        let one = One {
            of: Read::Own(c),
            x: Some(x),
            layer: 0,
        };
        let n = self.eng.rows(home)?;
        let Some(part) = self.parted(&under, &one, n)? else {
            return Ok(None);
        };
        // (the last one is asked of the blank itself)
        let mut of = part.of.to_vec();
        of.push(0);
        let len = of.len();
        let part = Parted {
            of: Arc::new(of),
            by: part.by,
        };
        let made = self.by_part(&under, &one, &part)?;
        let holds = made.and_then(|c| {
            (0..len)
                .map(|i| truth(&c.get(i)).ok())
                .collect::<Option<Vec<bool>>>()
        });
        let Some(holds) = holds else { return Ok(None) };
        self.step(n, n)?;
        let mut rows = scan::mapped_and(part.by.col(), 1, |k| holds.get(k as usize) == Some(&true));
        rows.push(holds.last() == Some(&true));
        Ok(Some(rows))
    }
}

/// The numbers of several parts of the texts of `d` as one, and a value that has each.
fn together(cuts: &Cuts, (other, parts): (bool, &[usize]), d: &ColData) -> Option<Parted> {
    use std::sync::atomic::{AtomicU32, Ordering};
    let mut all: Vec<(scan::Col<'_>, u32)> = Vec::with_capacity(parts.len());
    let mut count = 1usize;
    for p in parts {
        let part = cuts.held(Which::Piece(other, *p))?;
        count = count.checked_mul(part.of().len())?;
        all.push((part.col(), u32::try_from(part.of().len()).ok()?));
    }
    if count > VALUES.get() {
        return None;
    }
    let met: Vec<AtomicU32> = (0..count).map(|_| AtomicU32::new(u32::MAX)).collect();
    let codes = pool::filled(d.codes.len(), |from, out: &mut [u32]| {
        const SOME: usize = 1 << 12;
        let mut held = Vec::new();
        for (from, out) in (from..).step_by(SOME).zip(out.chunks_mut(SOME)) {
            let n = out.len();
            for (col, card) in &all {
                for (o, k) in out.iter_mut().zip(col.block(from, n, &mut held)) {
                    *o = o.wrapping_mul(*card).wrapping_add(*k);
                }
            }
            for (k, row) in out.iter().zip(from..) {
                if let Some(slot) = met.get(*k as usize)
                    && slot.load(Ordering::Relaxed) > row_number(row)
                {
                    slot.fetch_min(row_number(row), Ordering::Relaxed);
                }
            }
        }
    });
    let rows = met.iter().map(|m| m.load(Ordering::Relaxed));
    let code = |row: u32| d.codes.get(row as usize).filter(|_| row != u32::MAX);
    let some = rows.clone().find_map(code)?;
    Some(Parted {
        of: Arc::new(rows.map(|r| code(r).unwrap_or(some)).collect()),
        by: By::Together(Arc::new(codes), count),
    })
}

/// Adds what `x`, in the rows of the layer `k`, reads of the column `c`; `false`: its whole value.
fn reads<'t>(
    u: &Under<'t>,
    c: ColId,
    x: &'t X,
    k: usize,
    around: &Around<'t>,
    out: &mut Reading<'t>,
    depth: usize,
) -> bool {
    let Some(d) = depth.checked_sub(1) else {
        return false;
    };
    let own = |x: &'t X| is_column(u, c, x, k, around, d);
    let sized = |x| Sized {
        x,
        layer: k,
        around: around.clone(),
    };
    match x {
        _ if own(x) => false,
        X::Row(_, i) => match u.origin(k, *i) {
            Some(Origin::Made(j, x)) => reads(u, c, x, j, &Vec::new(), out, d),
            Some(Origin::Own(_)) => true,
            None => false,
        },
        X::Blank(a) if own(a) => true,
        X::Text(op, xs) if xs.first().is_some_and(own) => {
            let rest = xs.get(1..).unwrap_or_default();
            match op {
                Op::Left | Op::Right | Op::Mid => {
                    out.pieces.push((*op, rest.iter().map(sized).collect()));
                    rest.iter().all(|x| reads_lengths(u, c, x, k, around, out, d))
                }
                Op::Len => {
                    out.sized = true;
                    out.lengths.push(sized(x));
                    true
                }
                Op::Format => match rest {
                    [X::Const(V::Text(f))] => {
                        let (day, second) = vb::moment_reads(f);
                        out.day |= day;
                        out.second |= second;
                        // (a format that reads neither says nothing of what it is given)
                        day || second
                    }
                    _ => false,
                },
                Op::Week(_) => {
                    out.day = true;
                    rest.iter().all(|x| reads(u, c, x, k, around, out, d))
                }
                Op::Moment(name, _) => {
                    match *name {
                        "HOUR" | "MINUTE" | "SECOND" => out.second = true,
                        _ => out.day = true,
                    }
                    true
                }
                _ => false,
            }
        }
        X::Text(Op::Find(_), xs) if xs.get(1).is_some_and(own) => {
            out.lengths.push(sized(x));
            reads_lengths(u, c, x, k, around, out, d)
        }
        X::Let(bs, last) => {
            let mut inside = around.clone();
            for (at, (_, b)) in bs.iter().enumerate() {
                let Bound::X(b) = b else { return false };
                let mut before = around.clone();
                before.push((bs.get(..at).unwrap_or_default(), k));
                if !is_column(u, c, b, k, &before, d) && !reads(u, c, b, k, &before, out, d) {
                    return false;
                }
            }
            inside.push((bs, k));
            reads(u, c, last, k, &inside, out, d)
        }
        x => match made_of(x) {
            Some(all) => all.into_iter().all(|x| reads(u, c, x, k, around, out, d)),
            // (one value for every row: who found the parts of the expression saw to it)
            None => true,
        },
    }
}

/// [`reads`] of a number that says where a piece is: it reads only lengths and places of the marks.
fn reads_lengths<'t>(
    u: &Under<'t>,
    c: ColId,
    x: &'t X,
    k: usize,
    around: &Around<'t>,
    out: &mut Reading<'t>,
    depth: usize,
) -> bool {
    let Some(d) = depth.checked_sub(1) else {
        return false;
    };
    let own = |x: &'t X| is_column(u, c, x, k, around, d);
    match x {
        _ if own(x) => false,
        X::Row(_, i) => match u.origin(k, *i) {
            Some(Origin::Made(j, x)) => reads_lengths(u, c, x, j, &Vec::new(), out, d),
            Some(Origin::Own(_)) => true,
            None => false,
        },
        X::Slot(s) => {
            let bound = around
                .iter()
                .rev()
                .flat_map(|(bs, k)| bs.iter().map(move |b| (b, *k)));
            let mut bound = bound.filter(|((own, _), _)| own == s);
            match bound.next() {
                Some(((_, Bound::X(b)), k)) => reads_lengths(u, c, b, k, around, out, d),
                Some(_) => false,
                None => true,
            }
        }
        X::Text(Op::Len, xs) if xs.first().is_some_and(own) => {
            out.sized = true;
            true
        }
        X::Text(Op::Find(_), xs) if xs.get(1).is_some_and(own) => {
            let mark = xs.first().and_then(mark_of);
            out.sized = true;
            if mark.is_none() || out.mark.is_some_and(|m| Some(m) != mark) {
                return false;
            }
            out.mark = mark;
            let rest = xs.get(2..).unwrap_or_default();
            rest.iter().all(|x| reads_lengths(u, c, x, k, around, out, d))
        }
        X::Let(..) => false,
        x => match made_of(x) {
            Some(all) => all.into_iter().all(|x| reads_lengths(u, c, x, k, around, out, d)),
            None => true,
        },
    }
}

/// Whether `x`, in the rows of the layer `k`, is the column `c` itself.
fn is_column<'t>(u: &Under<'t>, c: ColId, x: &'t X, k: usize, around: &Around<'t>, depth: usize) -> bool {
    let Some(d) = depth.checked_sub(1) else {
        return false;
    };
    match x {
        X::Row(_, i) => match u.origin(k, *i) {
            Some(Origin::Own(i)) => u.cols.get(i) == Some(&c),
            Some(Origin::Made(j, x)) => is_column(u, c, x, j, &Vec::new(), d),
            None => false,
        },
        X::Slot(s) => {
            let bound = around
                .iter()
                .rev()
                .flat_map(|(bs, k)| bs.iter().map(move |b| (b, *k)));
            let mut bound = bound.filter(|((own, _), _)| own == s);
            matches!(bound.next(), Some(((_, Bound::X(b)), k)) if is_column(u, c, b, k, around, d))
        }
        _ => false,
    }
}

#[cfg(test)]
#[path = "preview_eval_batch_parts_tests.rs"]
mod tests;
