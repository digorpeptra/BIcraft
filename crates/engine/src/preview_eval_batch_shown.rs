//! The values of a few rows of a column just imported, whose rows wait to be numbered: those a list shows. A column holds one
//! spelling of the texts that only differ by the case of their letters, that of the first row which has one: it is looked for
//! among the texts as they were read, by a hash that does not see the case, and no table of them all is made.
//!
//! Role: read column value (fast-path)

use std::collections::{BTreeSet, HashMap};

use bicraft_scan::pool;
use bicraft_vertipaq::system::TextStorage;
use bicraft_vertipaq::{AsRead, CellValue, NumberKind, TextsRead};

/// The bits of a hash that say whether a text may be one of those shown.
const BITS: u32 = 12;

/// The numbers of `rows`; `None`: a zero is among them that its column may hold under the other sign.
pub(super) fn numbers(read: &AsRead<'_>, rows: &[u32]) -> Option<Vec<CellValue>> {
    let blank = i64::MIN;
    let nothing = f64::from_bits(0x7ff8_0000_5bad_0001);
    let one = |row: &u32| {
        let row = Some(*row as usize).filter(|r| *r < read.len())?;
        let cell = match read.is_whole() {
            true => {
                let mut n = [0i64];
                read.wholes(row, blank, &mut n);
                match (read.kind(), n) {
                    // (the blank row, or the number that stands for one here: the codes tell)
                    (_, [n]) if n == blank => return is_blank(read, row).then_some(CellValue::Null),
                    (NumberKind::Decimal, [n]) => CellValue::Decimal(n),
                    (_, [n]) => CellValue::Int(n),
                }
            }
            false => {
                let mut x = [0f64];
                read.reals(row, nothing, &mut x);
                match (read.kind(), x) {
                    (_, [x]) if x.to_bits() == nothing.to_bits() => return Some(CellValue::Null),
                    (_, [0.0]) => return None,
                    (NumberKind::DateTime, [x]) => CellValue::DateTime(x),
                    (_, [x]) => CellValue::Real(x),
                }
            }
        };
        Some(cell)
    };
    rows.iter().map(one).collect()
}

/// Whether the row `row` of whole numbers has none: it is what stands for a blank, whichever number does.
fn is_blank(read: &AsRead<'_>, row: usize) -> bool {
    let mut n = [0i64];
    read.wholes(row, 0, &mut n);
    n == [0]
}

/// A hash of `text` that is the same whatever the case of its ASCII letters; `None`: it has other characters than ASCII ones.
#[inline]
fn hashed(text: &[u8]) -> Option<u64> {
    const CASE: u64 = 0x2020_2020_2020_2020;
    const BEYOND: u64 = 0x8080_8080_8080_8080;
    let (words, rest) = text.as_chunks::<8>();
    let (mut hash, mut all) = (text.len() as u64, 0u64);
    let mut add = |word: u64| {
        all |= word;
        hash = (hash ^ (word | CASE)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        hash ^= hash >> 32;
    };
    words.iter().for_each(|w| add(u64::from_le_bytes(*w)));
    if !rest.is_empty() {
        add(rest.iter().fold(0, |w, b| w << 8 | u64::from(*b)));
    }
    (all & BEYOND == 0).then_some(hash)
}

/// The place of the hash `hash` among the bits.
#[inline]
fn bit(hash: u64) -> usize {
    (hash >> (u64::BITS - BITS)) as usize
}

/// A text shown, and the last part of the column where a row shown has it.
struct Wanted<'a> {
    text: &'a str,
    last: usize,
    /// Another spelling of it was met.
    other: bool,
}

/// The texts of `rows`, as `storage` has them in a column; `None`: a language tells them apart, or some are not of ASCII
/// characters alone.
pub(super) fn texts(read: &[TextsRead<'_>], rows: &[u32], storage: &TextStorage) -> Option<Vec<CellValue>> {
    let any_case = storage.by_bytes()?;
    let mut starts = Vec::with_capacity(read.len());
    let mut n = 0usize;
    for part in read {
        starts.push(n);
        n = n.checked_add(part.len())?;
    }
    // the different texts shown, by their hash
    let mut wanted: Vec<Wanted<'_>> = Vec::new();
    let mut by_hash: HashMap<u64, Vec<usize>> = HashMap::new();
    let mut of = Vec::with_capacity(rows.len());
    for row in rows {
        let row = Some(*row as usize).filter(|r| *r < n)?;
        let k = starts.partition_point(|s| *s <= row).checked_sub(1)?;
        let (part, from) = (read.get(k)?, starts.get(k)?);
        let Some(place) = part.code(row.checked_sub(*from)?)?.checked_sub(1) else {
            of.push(None);
            continue;
        };
        let text = part.text(place as usize)?;
        let same = by_hash.entry(hashed(text.as_bytes())?).or_default();
        let is = |w: &&usize| (wanted.get(**w)).is_some_and(|w| like(w.text, text, any_case));
        match same.iter().find(is).copied() {
            Some(w) => {
                let had = wanted.get_mut(w)?;
                had.other |= had.text != text;
                had.last = had.last.max(k);
                of.push(Some(w));
            }
            None => {
                same.push(wanted.len());
                of.push(Some(wanted.len()));
                wanted.push(Wanted {
                    text,
                    last: k,
                    other: false,
                });
            }
        }
    }
    if any_case && !wanted.is_empty() {
        spelled_first(read, &mut wanted, &by_hash)?;
    }
    let value = |w: &Option<usize>| match w {
        None => Some(CellValue::Null),
        Some(w) => Some(CellValue::Text(wanted.get(*w)?.text.to_string())),
    };
    of.iter().map(value).collect()
}

fn like(a: &str, b: &str, any_case: bool) -> bool {
    if any_case {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// Gives each text of `wanted` the spelling of the first row that has it.
fn spelled_first<'a>(
    read: &[TextsRead<'a>],
    wanted: &mut [Wanted<'a>],
    by_hash: &HashMap<u64, Vec<usize>>,
) -> Option<()> {
    let mut there = vec![false; 1 << BITS];
    for hash in by_hash.keys() {
        *there.get_mut(bit(*hash))? = true;
    }
    let parts = wanted.iter().map(|w| w.last).max()?.saturating_add(1);
    // the texts of each part that are one of those wanted: which, and their place; all of them are looked at, since one with
    // other characters may be the same as one of ASCII ones
    let found = pool::map(parts, |k| {
        let part = read.get(k)?;
        let mut found: Vec<(usize, usize)> = Vec::new();
        for place in 0..part.kept() {
            let text = part.text(place)?;
            let hash = hashed(text.as_bytes())?;
            if there.get(bit(hash)) == Some(&true)
                && let Some(same) = by_hash.get(&hash)
            {
                let is = |w: &&usize| wanted.get(**w).is_some_and(|w| like(w.text, text, true));
                found.extend(same.iter().find(is).map(|w| (*w, place)));
            }
        }
        Some(found)
    })?;
    let found: Vec<Vec<(usize, usize)>> = found.into_iter().collect::<Option<_>>()?;
    for (part, found) in read.iter().zip(&found) {
        for (w, place) in found {
            let w = wanted.get_mut(*w)?;
            w.other |= part.text(*place)? != w.text;
        }
    }
    // (the rows say which spelling comes first, and that some row has it)
    let mut left: BTreeSet<usize> = (0..wanted.len())
        .filter(|w| wanted.get(*w).is_some_and(|w| w.other))
        .collect();
    for (part, found) in read.iter().zip(&found) {
        let own: HashMap<u32, usize> = (found.iter())
            .filter(|(w, _)| left.contains(w))
            .filter_map(|(w, place)| Some((u32::try_from(*place).ok()?.checked_add(1)?, *w)))
            .collect();
        if own.is_empty() {
            continue;
        }
        part.each_codes(|codes| {
            for (code, w) in codes.iter().filter_map(|c| Some((*c, *own.get(c)?))) {
                if left.contains(&w)
                    && let (Some(w), Some(text)) =
                        (wanted.get_mut(w), part.text((code as usize).saturating_sub(1)))
                {
                    w.text = text;
                    left.remove(&own.get(&code).copied().unwrap_or(usize::MAX));
                }
            }
        });
    }
    left.is_empty().then_some(())
}
