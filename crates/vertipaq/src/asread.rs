//! The values of a column still being read, by row, whether each has a code yet or not ([`GrowingColumn::as_read`],
//! [`GrowingColumn::texts_as_read`], [`GrowingColumn::blanks_as_read`]): what adds numbers up or compares them, looks for a text
//! in others or for the rows that have none, needs no more, and telling ten million values apart takes longer than reading them.
//!
//! Role: read column value (streaming)

use std::borrow::Cow;

use bicraft_collation::Alike;

use crate::coded::bits_and_kind;
use crate::encode::Runner;
use crate::firsts::Numbers as _;
use crate::growing::gather;
use crate::later::{Entries, Later, Narrow};
use crate::texts::{TextBlock, is_kept_whole};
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

impl Codes<'_> {
    /// The codes of the rows from `from` on.
    fn fill(&self, from: usize, out: &mut [u32]) {
        match self {
            Codes::Of(column) => column.codes().copy_to(from, out),
            Codes::Few(n) => n.fill(from, out, |code| code as u32),
        }
    }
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
        let some = self.some_numbers();
        let different = some.chunk_by(|a, b| a == b).count();
        !some.is_empty() && different >= some.len().saturating_sub(some.len() / 50)
    }

    /// Whether its rows have so many different numbers, by some taken from everywhere, that most rows would wait for their own
    /// in a table of them. A few may be on many rows. `false` too: few rows, or others than numbers kept for later.
    pub fn has_spread_numbers(&self) -> bool {
        const MANY: usize = 1 << 16;
        let some = self.some_numbers();
        let (mut once, mut twice) = (0usize, 0usize);
        for same in some.chunk_by(|a, b| a == b) {
            match same.len() {
                1 => once = once.saturating_add(1),
                2 => twice = twice.saturating_add(1),
                _ => {}
            }
        }
        // (as many rows as those whose number was met once would show one that nobody met: Good and Turing. How many numbers there
        // are, at least, is told by those met once beside those met twice: A. Chao, 1984)
        let least = once.saturating_mul(once.saturating_sub(1)) / twice.saturating_add(1).saturating_mul(2);
        once >= some.len() / 4 * 3 && least >= MANY
    }

    /// The bits of the numbers of some rows taken from everywhere, in order; none when the rows are few or some are numbered.
    fn some_numbers(&self) -> Vec<u64> {
        const SOME: usize = 1 << 13;
        let later = self.kept_for_later();
        let rows = later.iter().map(Later::len).fold(0, usize::saturating_add);
        let step = (rows / SOME).max(1);
        if later.is_empty() || rows != self.len() || rows < SOME.saturating_mul(16) {
            return Vec::new();
        }
        let mut some: Vec<u64> = Vec::with_capacity(SOME.saturating_mul(2));
        // (where the next one is, from the first row of a chunk on)
        let mut next = 0usize;
        for rows in later {
            while next < rows.len() {
                let cell = rows.cell(next);
                some.extend(cell.as_ref().and_then(bits_and_kind).map(|(_, bits)| bits));
                next = next.saturating_add(step);
            }
            next = next.saturating_sub(rows.len());
        }
        some.sort_unstable();
        some
    }

    /// Whether every row has a whole number of its own and none is blank, seen on the rows as they were read;
    /// `false` as well when it is not known: rows that are held otherwise, or numbers too far apart for a bit
    /// for each between them.
    pub fn has_keys_as_read(&self, run: Runner<'_>) -> bool {
        if !self.numbered().is_empty() || !self.unnumbered().is_empty() {
            return false;
        }
        let mut chunks = Vec::with_capacity(self.kept_for_later().len());
        for later in self.kept_for_later() {
            match later {
                Later::Int(n, blank) if !blank.contains(&true) => chunks.push(Cow::Borrowed(n)),
                // (a few, that wait for others)
                Later::Rows(Rows::Int(v, blank)) if !blank.contains(&true) => match Narrow::of(v, &[]) {
                    Some(n) => chunks.push(Cow::Owned(n)),
                    None => return false,
                },
                _ => return false,
            }
        }
        // (ids are given in order, most of the time: the chunks whose numbers are between those of no other are
        // looked at apart)
        chunks.sort_by_key(|n| n.ends());
        let mut shares: Vec<(i64, i64, Vec<&Narrow>)> = Vec::new();
        for n in &chunks {
            let (least, most) = n.ends();
            match shares.last_mut() {
                Some((_, end, share)) if least <= *end => {
                    *end = most.max(*end);
                    share.push(n);
                }
                _ => shares.push((least, most, vec![n])),
            }
        }
        let near = |(least, most, share): &(i64, i64, Vec<&Narrow>)| {
            let rows = share.iter().fold(0usize, |rows, n| rows.saturating_add(n.len()));
            most.abs_diff(*least) / BITS < rows as u64
        };
        if !shares.iter().all(near) {
            return false;
        }
        let apart = gather(shares.len(), run, |i| {
            shares
                .get(i)
                .is_some_and(|(least, most, share)| no_two(share, *least, *most))
        });
        apart.is_ok_and(|all| all.into_iter().all(|apart| apart))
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

/// The places looked at for each row, at most, by [`GrowingColumn::has_keys_as_read`]: eight bytes of bits a row.
const BITS: u64 = 64;

/// Whether no two of the numbers of `share`, all from `least` to `most`, are the same.
fn no_two(share: &[&Narrow], least: i64, most: i64) -> bool {
    let words = usize::try_from(most.abs_diff(least) / 64).unwrap_or(usize::MAX);
    let mut met = vec![0u64; words.saturating_add(1)];
    let mut some = [0i64; SOME];
    for n in share {
        for from in (0..n.len()).step_by(SOME) {
            let some = some
                .get_mut(..n.len().saturating_sub(from).min(SOME))
                .unwrap_or_default();
            n.fill(from, some, |n| n);
            let mut again = 0u64;
            for n in some.iter() {
                let at = n.abs_diff(least);
                if let Some(word) = met.get_mut((at / 64) as usize) {
                    let bit = 1u64 << (at % 64);
                    again |= *word & bit;
                    *word |= bit;
                }
            }
            if again != 0 {
                return false;
            }
        }
    }
    true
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
    /// The different ones of the rows, and the code of each row among them.
    Few(&'a TextRows, &'a Narrow),
}

impl GrowingColumn {
    /// Its rows, when they are texts of which some came with one for nearly each row, all of them ASCII and stored as they
    /// are: of two that a column takes for one, only the case of a letter then differs (whether those as they came are ASCII is
    /// for the reader to look at). `None`: they are something else.
    pub fn texts_as_read(&self) -> Option<Vec<TextsRead<'_>>> {
        let ascii = |rows: &TextsRead<'_>| match rows.0 {
            Texts::Coded(column) => {
                (column.values().skip(1)).all(|v| matches!(v, CellRef::Text(t) if t.is_ascii()))
            }
            Texts::AsTheyCame(_) | Texts::Few(..) => true,
        };
        self.texts_as_stored().filter(|all| all.iter().all(ascii))
    }

    /// The same whatever their letters are.
    pub fn texts_as_stored(&self) -> Option<Vec<TextsRead<'_>>> {
        self.texts_kept(false)
    }

    /// The same, and those whose chunks have their texts told apart: for who reads each different one of a chunk once.
    pub fn texts_or_few(&self) -> Option<Vec<TextsRead<'_>>> {
        self.texts_kept(true)
    }

    fn texts_kept(&self, few: bool) -> Option<Vec<TextsRead<'_>>> {
        fn came(rows: &Rows) -> Option<(&TextRows, Texts<'_>)> {
            match rows {
                Rows::Texts(texts) => Some((texts, Texts::AsTheyCame(texts))),
                _ => None,
            }
        }
        let kept = self.kept_for_later().iter().map(|rows| match rows {
            Later::Rows(rows) => came(rows),
            Later::Texts(texts, codes) if few => Some((texts, Texts::Few(texts, codes))),
            _ => None,
        });
        let mut all = Vec::new();
        for rows in self.unnumbered().iter().map(came).chain(kept) {
            let (texts, read) = rows?;
            if !texts.is_whole() {
                return None;
            }
            all.push(TextsRead(read));
        }
        if all.is_empty() {
            return None;
        }
        let coded = self.numbered();
        if !coded.is_empty() {
            let whole = |v| matches!(v, CellRef::Text(t) if is_kept_whole(t.as_bytes()));
            if !coded.values().skip(1).all(whole) {
                return None;
            }
            all.insert(0, TextsRead(Texts::Coded(coded)));
        }
        Some(all)
    }
}

/// Consecutive rows, of which some may be blank ([`GrowingColumn::blanks_as_read`]).
#[derive(Debug, Clone, Copy)]
pub struct BlanksRead<'a> {
    rows: usize,
    of: Blanks<'a>,
}

#[derive(Debug, Clone, Copy)]
enum Blanks<'a> {
    None,
    Flagged(&'a [bool]),
    /// Those of code 0.
    Coded(&'a CodedColumn),
    Few(&'a Narrow),
    Texts(&'a [u32]),
}

impl GrowingColumn {
    /// Which of its rows are blank, whatever their values are: none of these is read.
    pub fn blanks_as_read(&self) -> Vec<BlanksRead<'_>> {
        fn flagged(blank: &[bool]) -> Blanks<'_> {
            match blank {
                [] => Blanks::None,
                flags => Blanks::Flagged(flags),
            }
        }
        fn of_rows(rows: &Rows) -> Blanks<'_> {
            match rows {
                Rows::Int(_, blank) | Rows::Decimal(_, blank) => flagged(blank),
                Rows::Real(_, blank) | Rows::DateTime(_, blank) => flagged(blank),
                Rows::Texts(t) if t.has_one_each() => Blanks::None,
                Rows::Texts(t) => Blanks::Texts(t.codes()),
            }
        }
        let numbered = self.numbered();
        let first = (!numbered.is_empty()).then_some((numbered.len(), Blanks::Coded(numbered)));
        let waiting = self.unnumbered().iter().map(|rows| (rows.len(), of_rows(rows)));
        let later = self.kept_for_later().iter().map(|later| {
            let of = match later {
                Later::Int(_, blank) | Later::Decimal(_, blank) => flagged(blank),
                Later::Real(.., blank) | Later::DateTime(.., blank) => flagged(blank),
                Later::Texts(_, codes) | Later::Coded(_, codes) => Blanks::Few(codes),
                Later::Rows(rows) => of_rows(rows),
            };
            (later.len(), of)
        });
        let all = first.into_iter().chain(waiting).chain(later);
        all.map(|(rows, of)| BlanksRead { rows, of }).collect()
    }
}

impl BlanksRead<'_> {
    /// Rows.
    pub fn len(&self) -> usize {
        self.rows
    }

    pub fn is_empty(&self) -> bool {
        self.rows == 0
    }

    /// Whether no row is surely blank: nothing says that one is.
    pub fn has_none(&self) -> bool {
        matches!(self.of, Blanks::None)
    }

    /// Says in `out` which of the rows from `from` on are blank.
    pub fn fill(&self, from: usize, out: &mut [bool]) {
        out.fill(false);
        match self.of {
            Blanks::None => {}
            // (a row past the flags has none)
            Blanks::Flagged(flags) => {
                let flags = flags.get(from..).unwrap_or_default();
                out.iter_mut().zip(flags).for_each(|(o, flag)| *o = *flag);
            }
            Blanks::Few(codes) => codes.fill(from, out, |code| code == 0),
            Blanks::Texts(codes) => {
                let codes = codes.get(from..).unwrap_or_default();
                out.iter_mut().zip(codes).for_each(|(o, code)| *o = *code == 0);
            }
            Blanks::Coded(column) => {
                for (from, out) in (from..).step_by(SOME).zip(out.chunks_mut(SOME)) {
                    let mut some = [0u32; SOME];
                    let some = some.get_mut(..out.len()).unwrap_or_default();
                    column.codes().copy_to(from, some);
                    out.iter_mut().zip(some).for_each(|(o, code)| *o = *code == 0);
                }
            }
        }
    }
}

/// A text looked for among others, the case of ASCII letters left out or not, or as a language tells texts apart.
#[derive(Debug)]
pub struct TextWanted<'t> {
    text: &'t [u8],
    cased: bool,
    alike: Option<Alike<'t>>,
    /// Its last eight bytes, small letters, and the bits that a capital one of them lacks.
    last: Option<(u64, u64)>,
}

impl<'t> TextWanted<'t> {
    /// `cased`: a small letter and its capital are two.
    pub fn new(text: &'t str, cased: bool) -> Self {
        const SMALL: u8 = b'a' - b'A';
        let text = text.as_bytes();
        let last = text.last_chunk::<8>().map(|last| {
            let bits = last.map(|c| {
                if !cased && c.is_ascii_alphabetic() {
                    SMALL
                } else {
                    0
                }
            });
            let bits = u64::from_le_bytes(bits);
            (u64::from_le_bytes(*last) | bits, bits)
        });
        TextWanted {
            text,
            cased,
            alike: None,
            last,
        }
    }

    /// As `alike` says.
    pub fn in_language(text: &'t str, alike: Alike<'t>) -> Self {
        TextWanted {
            text: text.as_bytes(),
            cased: false,
            alike: Some(alike),
            last: None,
        }
    }

    /// What tells it from others in a language, given as `alike`.
    pub fn into_alike(self) -> Option<Alike<'t>> {
        self.alike
    }

    /// Whether the bytes of `other` are it.
    #[inline]
    pub fn is(&self, other: &[u8]) -> bool {
        if let Some(alike) = &self.alike {
            return alike.is(other);
        }
        // (the end of an id is what tells it from others most often)
        if other.len() != self.text.len()
            || self.last.is_some_and(|(last, bits)| {
                other
                    .last_chunk::<8>()
                    .is_none_or(|own| u64::from_le_bytes(*own) | bits != last)
            })
        {
            return false;
        }
        match self.cased {
            true => other == self.text,
            false => other.eq_ignore_ascii_case(self.text),
        }
    }
}

impl TextsRead<'_> {
    /// The rows that have one of `wanted`, by their number among these.
    pub fn rows_of(&self, wanted: &[TextWanted<'_>]) -> Vec<usize> {
        let is = |text: &[u8]| wanted.iter().any(|w| w.is(text));
        let mut places: Vec<u32> = Vec::new();
        match self.0 {
            Texts::AsTheyCame(texts) | Texts::Few(texts, _) => places.extend(texts.places_where(is)),
            Texts::Coded(column) => {
                let met = (0u32..).zip(column.values().skip(1));
                let met = met.filter(|(_, v)| matches!(v, CellRef::Text(t) if is(t.as_bytes())));
                places.extend(met.map(|(place, _)| place));
            }
        }
        if places.is_empty() {
            return Vec::new();
        }
        if matches!(self.0, Texts::AsTheyCame(texts) if texts.has_one_each()) {
            return places.into_iter().map(|place| place as usize).collect();
        }
        // (they are in order)
        let mut rows = Vec::new();
        let mut from = 0usize;
        self.each_codes(|codes| {
            for (row, code) in (from..).zip(codes) {
                if code
                    .checked_sub(1)
                    .is_some_and(|place| places.binary_search(&place).is_ok())
                {
                    rows.push(row);
                }
            }
            from = from.saturating_add(codes.len());
        });
        rows
    }
}

impl<'a> TextsRead<'a> {
    /// Rows.
    pub fn len(&self) -> usize {
        match self.0 {
            Texts::Coded(column) => column.len(),
            Texts::AsTheyCame(texts) => texts.len(),
            Texts::Few(_, codes) => codes.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How many texts the rows have among them, each at a place.
    pub fn kept(&self) -> usize {
        match self.0 {
            Texts::Coded(column) => column.distinct_len().saturating_sub(1),
            Texts::AsTheyCame(texts) | Texts::Few(texts, _) => texts.kept(),
        }
    }

    /// The text at `place`.
    pub fn text(&self, place: usize) -> Option<&'a str> {
        match self.0 {
            Texts::AsTheyCame(texts) | Texts::Few(texts, _) => texts.text(place),
            Texts::Coded(column) => match column.value(u32::try_from(place).ok()?.checked_add(1)?)? {
                CellRef::Text(t) => Some(t),
                _ => None,
            },
        }
    }

    /// The texts where they are, when they are side by side.
    pub fn block(&self) -> Option<TextBlock<'a>> {
        match self.0 {
            Texts::Coded(_) => None,
            Texts::AsTheyCame(texts) | Texts::Few(texts, _) => Some(texts.block()),
        }
    }

    /// The text of the row `row`: 0 for a blank, else one more than its place.
    pub fn code(&self, row: usize) -> Option<u32> {
        match self.0 {
            Texts::AsTheyCame(texts) => texts.codes().get(row).copied(),
            Texts::Coded(column) => column.codes().get(row),
            Texts::Few(_, codes) => {
                let mut one = [0u32];
                codes.fill(row, &mut one, |code| code as u32);
                (row < codes.len()).then_some(one[0])
            }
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
            Texts::Few(_, codes) => {
                let mut some = [0u32; SOME];
                for from in (0..codes.len()).step_by(SOME) {
                    let some = some
                        .get_mut(..SOME.min(codes.len().saturating_sub(from)))
                        .unwrap_or_default();
                    codes.fill(from, some, |code| code as u32);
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

    /// Says in `out` whether the number of each of the rows from `from` on is from `low` to `high`, amounts as the numbers of their
    /// units, and `blank` of a blank. What it met: a blank, and a double that is no number.
    pub fn within(
        &self,
        from: usize,
        (low, high): (f64, f64),
        blank: bool,
        out: &mut [bool],
    ) -> (bool, bool) {
        let parts_of_whole = match self.kind {
            NumberKind::Decimal => 10_000.0,
            _ => 1.0,
        };
        let is = |x: f64| x >= low && x <= high;
        let met = std::cell::Cell::new((false, false));
        let blanks = |flags: &[bool], at: usize, out: &mut [bool]| {
            let flags = flags.get(at..).unwrap_or_default();
            let mut any = false;
            for (o, flag) in out.iter_mut().zip(flags) {
                any |= *flag;
                *o = if *flag { blank } else { *o };
            }
            met.set((met.get().0 | any, met.get().1));
        };
        self.each(from, out, |piece, at, out| match piece {
            Piece::Narrow(n, parts, flags) => {
                let parts = parts * parts_of_whole;
                n.within(at, out, (low, high), |n| n as f64 / parts);
                blanks(flags, at, out);
            }
            Piece::Whole(v, flags) => {
                let v = v.get(at..).unwrap_or_default();
                (out.iter_mut().zip(v)).for_each(|(o, v)| *o = is(*v as f64 / parts_of_whole));
                blanks(flags, at, out);
            }
            Piece::Real(v, flags) => {
                let v = v.get(at..).unwrap_or_default();
                let mut odd = false;
                for (row, (o, v)) in out.iter_mut().zip(v).enumerate() {
                    odd |= v.is_nan() && !flags.get(at.saturating_add(row)).copied().unwrap_or(false);
                    *o = is(*v);
                }
                blanks(flags, at, out);
                met.set((met.get().0, met.get().1 | odd));
            }
            Piece::Coded(values, codes) => {
                let whole = matches!(self.kind, NumberKind::Int | NumberKind::Decimal);
                let number = |bits: &u64| match whole {
                    true => *bits as i64 as f64 / parts_of_whole,
                    false => f64::from_bits(*bits),
                };
                let numbers = || values.iter().skip(1).map(number);
                let mut held: Vec<bool> = vec![blank];
                held.extend(numbers().map(is));
                let odd = !whole && numbers().any(f64::is_nan);
                let mut none = false;
                for (from, out) in (at..).step_by(SOME).zip(out.chunks_mut(SOME)) {
                    let mut some = [0u32; SOME];
                    let some = some.get_mut(..out.len()).unwrap_or_default();
                    codes.fill(from, some);
                    for (o, code) in out.iter_mut().zip(some.iter()) {
                        none |= *code == 0;
                        *o = held.get(*code as usize).copied().unwrap_or(false);
                    }
                }
                met.set((met.get().0 | none, met.get().1 | odd));
            }
        });
        met.get()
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
        codes.fill(from, some);
        for (o, code) in out.iter_mut().zip(some.iter()) {
            let x = of(values.get(*code as usize).copied().unwrap_or(0));
            *o = if *code == 0 { none } else { x };
        }
    }
}
