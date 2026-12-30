//! The values of a column still being read, by row, whether each has a code yet or not ([`GrowingColumn::as_read`],
//! [`GrowingColumn::texts_as_read`]): what adds numbers up or compares them, or looks for a text in others, needs no more, and
//! telling ten million values apart takes longer than reading them.
//!
//! Role: read column value (streaming)

use crate::coded::bits_and_kind;
use crate::encode::Runner;
use crate::firsts::Numbers as _;
use crate::growing::gather;
use crate::later::{Entries, Later, Narrow};
use crate::texts::is_kept_whole;
use crate::{CellRef, CodedColumn, GrowingColumn, NumberKind, Rows, TextRows};

/// Codes looked up at once.
const SOME: usize = 256;

/// Consecutive rows.
#[derive(Debug)]
enum Piece<'a> {
    /// Whole numbers, or doubles that are whole numbers of a part of one.
    Narrow(&'a Narrow, f64, &'a [bool]),
    Whole(&'a [i64], &'a [bool]),
    Real(&'a [f64], &'a [bool]),
    /// The bits of the number of each code, 0 being a blank's, and the codes.
    Coded(Vec<u64>, Codes<'a>),
}

#[derive(Debug)]
enum Codes<'a> {
    Of(&'a CodedColumn),
    Few(&'a Narrow),
}

/// See [`GrowingColumn::as_read`].
#[derive(Debug)]
pub struct AsRead<'a> {
    kind: NumberKind,
    /// The first row of each piece, and the piece.
    pieces: Vec<(usize, Piece<'a>)>,
    rows: usize,
}

impl GrowingColumn {
    /// What the numbers of its rows are; `None`: they are of several kinds, or no numbers.
    pub fn kind_as_read(&self) -> Option<NumberKind> {
        let mut kind = None;
        if !self.numbered().is_empty() {
            kind_of(self.numbered().value(1), &mut kind)?;
        }
        for rows in self.unnumbered() {
            told(&mut kind, NumberKind::told_by(rows)?)?;
        }
        for later in self.kept_for_later() {
            match later {
                Later::Int(..) => told(&mut kind, NumberKind::Int)?,
                Later::Decimal(..) => told(&mut kind, NumberKind::Decimal)?,
                Later::Real(..) => told(&mut kind, NumberKind::Real)?,
                Later::DateTime(..) => told(&mut kind, NumberKind::DateTime)?,
                Later::Rows(rows) => told(&mut kind, NumberKind::told_by(rows)?)?,
                Later::Texts(..) => return None,
                Later::Coded(Entries::Cells(cells), _) => {
                    kind_of(cells.first().map(CellRef::from), &mut kind)?
                }
                Later::Coded(Entries::Numbers(n), _) => told(&mut kind, n.kind()?)?,
            }
        }
        kind
    }

    /// Whether nearly every row, of some taken from everywhere, has a number of its own: hundreds of thousands of them or more. A
    /// table of its values is then longer than the processor's caches, and adding the rows up by their codes, once they have some, is
    /// no faster than reading them as they are.
    pub fn has_many_numbers(&self) -> bool {
        const SOME: usize = 1 << 13;
        let later = self.kept_for_later();
        let rows = later.iter().map(Later::len).fold(0, usize::saturating_add);
        let step = (rows / SOME).max(1);
        if later.is_empty() || rows != self.len() || rows < SOME.saturating_mul(16) {
            return false;
        }
        let mut some: Vec<u64> = Vec::with_capacity(SOME.saturating_mul(2));
        let mut read = 0usize;
        // (where the next one is, from the first row of a chunk on)
        let mut next = 0usize;
        for rows in later {
            while next < rows.len() {
                read = read.saturating_add(1);
                some.extend(
                    rows.cell(next)
                        .as_ref()
                        .and_then(bits_and_kind)
                        .map(|(_, bits)| bits),
                );
                next = next.saturating_add(step);
            }
            next = next.saturating_sub(rows.len());
        }
        some.sort_unstable();
        some.dedup();
        some.len() >= read.saturating_sub(read / 50)
    }

    /// Its rows by their values, when they are numbers of one kind, the values that chunks have of their own read on the
    /// threads of `run`.
    pub fn as_read(&self, run: Runner<'_>) -> Option<AsRead<'_>> {
        let mut all = AsRead {
            kind: self.kind_as_read()?,
            pieces: Vec::new(),
            rows: 0,
        };
        let kind = all.kind;
        let coded = self.numbered();
        if !coded.is_empty() {
            let all_values = (1u32..).take(coded.distinct_len().saturating_sub(1));
            let of = |code| coded.value(code).and_then(|v| number(v, kind));
            let values = std::iter::once(Some(0)).chain(all_values.map(of));
            all.add(
                coded.len(),
                Piece::Coded(values.collect::<Option<_>>()?, Codes::Of(coded)),
            );
        }
        for rows in self.unnumbered() {
            all.add(rows.len(), piece(rows)?);
        }
        let later = self.kept_for_later();
        let made = gather(later.len(), run, |i| later.get(i).and_then(|l| piece_of(l, kind))).ok()?;
        for (later, made) in later.iter().zip(made) {
            all.add(later.len(), made?);
        }
        Some(all)
    }
}

/// Rows kept for later, their numbers of the kind `kind`.
fn piece_of(later: &Later, kind: NumberKind) -> Option<Piece<'_>> {
    Some(match later {
        Later::Int(n, blank) | Later::Decimal(n, blank) => Piece::Narrow(n, 1.0, blank),
        Later::Real(n, parts, blank) | Later::DateTime(n, parts, blank) => Piece::Narrow(n, *parts, blank),
        Later::Rows(rows) => piece(rows)?,
        Later::Texts(..) => return None,
        Later::Coded(entries, codes) => {
            // (the blank's first)
            let mut values = Vec::with_capacity(entries.len().saturating_add(1));
            values.push(0);
            match entries {
                Entries::Cells(cells) => {
                    for v in cells {
                        values.push(number(v.into(), kind)?);
                    }
                }
                Entries::Numbers(n) => n.each_bits(|bits| values.push(bits.unwrap_or(0))),
            }
            Piece::Coded(values, Codes::Few(codes))
        }
    })
}

/// Consecutive rows of texts, whether each has a code yet or not ([`GrowingColumn::texts_as_read`]).
#[derive(Debug, Clone, Copy)]
pub struct TextsRead<'a>(Texts<'a>);

#[derive(Debug, Clone, Copy)]
enum Texts<'a> {
    Coded(&'a CodedColumn),
    AsTheyCame(&'a TextRows),
}

impl GrowingColumn {
    /// Its rows, when they are texts of which some came with one for nearly each row, all of them ASCII and stored as they
    /// are: of two that a column takes for one, only the case of a letter then differs (whether those as they came are ASCII is
    /// for the reader to look at). `None`: they are something else.
    pub fn texts_as_read(&self) -> Option<Vec<TextsRead<'_>>> {
        let kept = self.kept_for_later().iter().map(|rows| match rows {
            Later::Rows(rows) => Some(rows),
            _ => None,
        });
        let mut all = Vec::new();
        for rows in self.unnumbered().iter().map(Some).chain(kept) {
            let Rows::Texts(texts) = rows? else { return None };
            if !texts.is_whole() {
                return None;
            }
            all.push(TextsRead(Texts::AsTheyCame(texts)));
        }
        if all.is_empty() {
            return None;
        }
        let coded = self.numbered();
        if !coded.is_empty() {
            let whole = |v| matches!(v, CellRef::Text(t) if t.is_ascii() && is_kept_whole(t.as_bytes()));
            if !coded.values().skip(1).all(whole) {
                return None;
            }
            all.insert(0, TextsRead(Texts::Coded(coded)));
        }
        Some(all)
    }
}

impl<'a> TextsRead<'a> {
    /// Rows.
    pub fn len(&self) -> usize {
        match self.0 {
            Texts::Coded(column) => column.len(),
            Texts::AsTheyCame(texts) => texts.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How many texts the rows have among them, each at a place.
    pub fn kept(&self) -> usize {
        match self.0 {
            Texts::Coded(column) => column.distinct_len().saturating_sub(1),
            Texts::AsTheyCame(texts) => texts.kept(),
        }
    }

    /// The text at `place`.
    pub fn text(&self, place: usize) -> Option<&'a str> {
        match self.0 {
            Texts::AsTheyCame(texts) => texts.text(place),
            Texts::Coded(column) => match column.value(u32::try_from(place).ok()?.checked_add(1)?)? {
                CellRef::Text(t) => Some(t),
                _ => None,
            },
        }
    }

    /// The bytes of the texts, one after the other, and where each ends, when they are side by side. Some that are no text's
    /// may come before each: what is found in them is to be looked for in the text itself.
    pub fn bytes(&self) -> Option<(&'a [u8], &'a [u32])> {
        match self.0 {
            Texts::Coded(_) => None,
            Texts::AsTheyCame(texts) => Some(texts.bytes_and_ends()),
        }
    }

    /// Gives `take` the text of each row, some rows at a time: 0 for a blank, else one more than its place.
    pub fn each_codes(&self, mut take: impl FnMut(&[u32])) {
        match self.0 {
            Texts::AsTheyCame(texts) => take(texts.codes()),
            Texts::Coded(column) => {
                let mut some = [0u32; SOME];
                for from in (0..column.len()).step_by(SOME) {
                    let some = some
                        .get_mut(..SOME.min(column.len().saturating_sub(from)))
                        .unwrap_or_default();
                    column.codes().copy_to(from, some);
                    take(some);
                }
            }
        }
    }
}

/// Notes that some numbers are of the kind `new`; `None`: others are of another.
fn told(kind: &mut Option<NumberKind>, new: NumberKind) -> Option<()> {
    (*kind.get_or_insert(new) == new).then_some(())
}

/// Notes the kind of the first value of some, if there is one; `None`: it is no number, or others are of another.
fn kind_of(first: Option<CellRef<'_>>, kind: &mut Option<NumberKind>) -> Option<()> {
    match first {
        Some(v) => told(kind, NumberKind::of(v)?.0),
        None => Some(()),
    }
}

/// The bits of `v`, a number of the kind `kind`.
fn number(v: CellRef<'_>, kind: NumberKind) -> Option<u64> {
    let (own, bytes) = NumberKind::of(v)?;
    (own == kind).then(|| u64::from_le_bytes(bytes))
}

fn piece(rows: &Rows) -> Option<Piece<'_>> {
    Some(match rows {
        Rows::Int(v, blank) | Rows::Decimal(v, blank) => Piece::Whole(v, blank),
        Rows::Real(v, blank) | Rows::DateTime(v, blank) => Piece::Real(v, blank),
        Rows::Texts(_) => return None,
    })
}

impl<'a> AsRead<'a> {
    fn add(&mut self, rows: usize, piece: Piece<'a>) {
        self.pieces.push((self.rows, piece));
        self.rows = self.rows.saturating_add(rows);
    }

    pub fn kind(&self) -> NumberKind {
        self.kind
    }

    /// Rows.
    pub fn len(&self) -> usize {
        self.rows
    }

    pub fn is_empty(&self) -> bool {
        self.rows == 0
    }

    /// Whether its numbers are whole ones: ten-thousandths, those of fixed decimals.
    pub fn is_whole(&self) -> bool {
        matches!(self.kind, NumberKind::Int | NumberKind::Decimal)
    }

    /// Whole numbers that no row is below or above, whatever is blank; `(0, 0)` where there are none.
    pub fn ends(&self) -> (i64, i64) {
        let of = |all: &mut dyn Iterator<Item = i64>| {
            all.fold(None, |ends: Option<(i64, i64)>, v| {
                Some(ends.map_or((v, v), |(lo, hi)| (lo.min(v), hi.max(v))))
            })
        };
        let each = self.pieces.iter().filter_map(|(_, p)| match p {
            Piece::Narrow(n, ..) => Some(n.ends()),
            Piece::Whole(v, _) => of(&mut v.iter().copied()),
            Piece::Real(..) => None,
            Piece::Coded(values, _) => of(&mut values.iter().skip(1).map(|bits| *bits as i64)),
        });
        each.reduce(|(a, b), (c, d)| (a.min(c), b.max(d)))
            .unwrap_or((0, 0))
    }

    /// Puts the numbers of the rows from `from` on in `out`, whole ones, `none` for a blank.
    pub fn wholes(&self, from: usize, none: i64, out: &mut [i64]) {
        self.each(from, out, |piece, at, out| match piece {
            Piece::Narrow(n, _, blank) => {
                n.fill(at, out, |x| x);
                blanked(blank, at, none, out);
            }
            Piece::Whole(v, blank) => {
                copy(v, at, out);
                blanked(blank, at, none, out);
            }
            Piece::Real(..) => out.fill(none),
            Piece::Coded(values, codes) => looked_up(values, codes, at, out, none, |n| n as i64),
        });
    }

    /// The same of doubles.
    pub fn reals(&self, from: usize, none: f64, out: &mut [f64]) {
        self.each(from, out, |piece, at, out| match piece {
            Piece::Narrow(n, parts, blank) => {
                // (a loop of its own for whole numbers: most dates are)
                if *parts == 1.0 {
                    n.fill(at, out, |x| x as f64);
                } else {
                    n.fill(at, out, |x| x as f64 / parts);
                }
                blanked(blank, at, none, out);
            }
            Piece::Real(v, blank) => {
                copy(v, at, out);
                blanked(blank, at, none, out);
            }
            Piece::Whole(..) => out.fill(none),
            Piece::Coded(values, codes) => looked_up(values, codes, at, out, none, f64::from_bits),
        });
    }

    /// `fill` of each piece the rows from `from` on are in, from its row `at` on.
    fn each<T>(&self, from: usize, out: &mut [T], fill: impl Fn(&Piece<'_>, usize, &mut [T])) {
        let mut k = self
            .pieces
            .partition_point(|(start, _)| *start <= from)
            .saturating_sub(1);
        let (mut rest, mut row) = (out, from);
        while !rest.is_empty()
            && let Some((start, piece)) = self.pieces.get(k)
        {
            k = k.saturating_add(1);
            let end = self.pieces.get(k).map_or(self.rows, |(next, _)| *next);
            let len = end.saturating_sub(row).min(rest.len());
            let (now, after) = rest.split_at_mut(len);
            if !now.is_empty() {
                fill(piece, row.saturating_sub(*start), now);
            }
            (rest, row) = (after, row.saturating_add(len));
        }
    }
}

fn copy<T: Copy>(v: &[T], at: usize, out: &mut [T]) {
    if let Some(own) = v.get(at..at.saturating_add(out.len())) {
        out.copy_from_slice(own);
    }
}

/// Makes those of `out` that `blank` flags `none`.
fn blanked<T: Copy>(blank: &[bool], at: usize, none: T, out: &mut [T]) {
    // (no flag: none is blank)
    for (o, b) in out.iter_mut().zip(blank.get(at..).unwrap_or_default()) {
        if *b {
            *o = none;
        }
    }
}

/// `of` the number of each row's code, `none` for a blank.
fn looked_up<T: Copy>(
    values: &[u64],
    codes: &Codes<'_>,
    at: usize,
    out: &mut [T],
    none: T,
    of: impl Fn(u64) -> T,
) {
    for (from, out) in (at..).step_by(SOME).zip(out.chunks_mut(SOME)) {
        let mut some = [0u32; SOME];
        let some = some.get_mut(..out.len()).unwrap_or_default();
        match codes {
            Codes::Of(column) => column.codes().copy_to(from, some),
            Codes::Few(n) => n.fill(from, some, |code| code as u32),
        }
        for (o, code) in out.iter_mut().zip(some.iter()) {
            let x = of(values.get(*code as usize).copied().unwrap_or(0));
            *o = if *code == 0 { none } else { x };
        }
    }
}
