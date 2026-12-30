//! The code map of a relationship between two columns of texts held in memory, matched by their bytes on every thread: a
//! table of the codes of the shorter column, which all the threads fill at once, then the texts of the other one looked
//! up there. No key is written for a text: ten million of them take longer to allocate than to compare.
//!
//! Role: map relationship text (fast-path)

use std::hash::{BuildHasher as _, RandomState};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};

use bicraft_env::seams::Seam;
use bicraft_scan::pool;
use bicraft_vertipaq::ascii_lowered;
use bicraft_vertipaq::system::TextStorage;

use super::super::super::store::ColData;
use super::super::NONE;
use super::RelMap;
use crate::preview::seam;

/// Fewest codes of both columns matched so.
const LEAST: Seam = seam("rels_texts::LEAST", 1 << 14, 8);
/// Codes a thread takes at once.
const PART: Seam = seam("rels_texts::PART", 1 << 14, 16);
/// Texts whose hashes are made before any is looked up: their places in the table are then waited for together.
const TOGETHER: usize = 256;
/// Places looked at for a text, most: a table half empty has far fewer between two free ones, unless the texts were made to
/// share a hash.
const MOST_PLACES: usize = 1 << 10;

/// The places of the table for each word of [`Table::met`]: two bits a place.
const BITS_FOR: usize = 32;

/// Places of a list, a power of two.
const LIST: usize = 1 << 16;

/// Texts by their hash: a place is 0, or 32 bits of the hash above the code.
struct Table<'a> {
    of: &'a ColData,
    /// In lists of [`LIST`], which the threads make: it is new memory, that takes long to touch.
    places: Vec<Vec<AtomicU64>>,
    /// The last place.
    last: usize,
    /// A bit for each of some values of a hash, set for those of the table: a processor's cache holds them, and most texts that
    /// the table has not are told so there.
    met: Vec<AtomicU64>,
    keys: (u64, u64),
    /// The case of ASCII letters is left out.
    fold: bool,
}

impl<'a> Table<'a> {
    fn new(of: &'a ColData, fold: bool) -> Option<Table<'a>> {
        let places = of.values.len().checked_mul(2)?.checked_next_power_of_two()?;
        let by = RandomState::new();
        Some(Table {
            of,
            places: pool::map(places.div_ceil(LIST), |_| {
                (0..LIST.min(places)).map(|_| AtomicU64::new(0)).collect()
            })?,
            last: places.wrapping_sub(1),
            met: (0..places.div_ceil(BITS_FOR))
                .map(|_| AtomicU64::new(0))
                .collect(),
            keys: (by.hash_one(0u8), by.hash_one(1u8) | 1),
            fold,
        })
    }

    #[inline]
    fn hash(&self, text: &str) -> u64 {
        let word = |w: u64| if self.fold { ascii_lowered(w) } else { w };
        let mix = |h: u64, w: u64| {
            let wide = u128::from(h ^ word(w)).wrapping_mul(u128::from(self.keys.1));
            (wide as u64) ^ ((wide >> 64) as u64)
        };
        let (words, rest) = text.as_bytes().as_chunks::<8>();
        let first = self.keys.0 ^ text.len() as u64;
        let h = words.iter().fold(first, |h, w| mix(h, u64::from_le_bytes(*w)));
        let last = rest.iter().fold(0u64, |w, b| (w << 8) | u64::from(*b));
        // (the lowest bits say the place)
        let h = mix(h, last);
        h ^ (h >> 29)
    }

    /// The word and the bit of [`Table::met`] for a hash (as many words as a power of two).
    #[inline]
    fn bit(&self, hash: u64) -> (Option<&AtomicU64>, u64) {
        let word = (hash >> 23) as usize & self.met.len().wrapping_sub(1);
        (self.met.get(word), 1 << ((hash >> 17) & 63))
    }

    fn same(&self, a: &str, b: &str) -> bool {
        match self.fold {
            true => a.eq_ignore_ascii_case(b),
            false => a == b,
        }
    }

    /// The code of the table that has `text`, whose hash is `hash`; `own`: that code is put there when none has. `Err`: too
    /// many places were looked at.
    #[inline]
    fn code(&self, text: &str, hash: u64, own: Option<u32>) -> Result<Option<u32>, ()> {
        const HIGH: u64 = !(u32::MAX as u64);
        if let (Some(word), bit) = self.bit(hash) {
            match own {
                Some(_) => drop(word.fetch_or(bit, Relaxed)),
                None if word.load(Relaxed) & bit == 0 => return Ok(None),
                None => {}
            }
        }
        let mut at = hash as usize & self.last;
        for _ in 0..MOST_PLACES {
            let Some(place) = self.places.get(at / LIST).and_then(|list| list.get(at % LIST)) else {
                return Err(());
            };
            let mut held = place.load(Relaxed);
            if held == 0 {
                let Some(own) = own else { return Ok(None) };
                match place.compare_exchange(0, (hash & HIGH) | u64::from(own), Relaxed, Relaxed) {
                    Ok(_) => return Ok(Some(own)),
                    Err(other) => held = other,
                }
            }
            let code = held as u32;
            if held & HIGH == hash & HIGH
                && (self.of.values.text_in_place(code as usize)).is_some_and(|t| self.same(t, text))
            {
                return Ok(Some(code));
            }
            at = at.wrapping_add(1) & self.last;
        }
        Err(())
    }

    /// `take` of each code of `of` that has a text and the code of the table with the same one; `put`: `of` is the table's own
    /// column, and each text is put there. `None`: too many texts share a place, or a worker failed.
    fn each(&self, of: &ColData, put: bool, take: impl Fn(usize, u32) + Sync) -> Option<()> {
        let codes = of.values.len();
        let failed = AtomicBool::new(false);
        let done = pool::run(codes.div_ceil(PART.get()), |part| {
            let from = part.saturating_mul(PART.get());
            let to = from.saturating_add(PART.get()).min(codes);
            let mut some: Vec<(usize, &str, u64)> = Vec::with_capacity(TOGETHER);
            for at in (from..to).step_by(TOGETHER) {
                if failed.load(Relaxed) {
                    return;
                }
                some.clear();
                let texts = (at..at.saturating_add(TOGETHER).min(to))
                    .filter_map(|code| Some((code, of.values.text_in_place(code)?)));
                some.extend(texts.map(|(code, text)| (code, text, self.hash(text))));
                for (code, text, hash) in &some {
                    match self.code(text, *hash, put.then_some(*code as u32)) {
                        Ok(Some(found)) => take(*code, found),
                        Ok(None) => {}
                        Err(()) => return failed.store(true, Relaxed),
                    }
                }
            }
        });
        (done && !failed.into_inner()).then_some(())
    }
}

/// The code map from `src`'s codes to `dst`'s: of codes of `dst` that share a key, the first. `None`: few texts, texts that are not
/// all in memory, or that a language tells apart.
pub(super) fn build(src: &ColData, dst: &ColData, keys: &TextStorage) -> Option<RelMap> {
    let fold = keys.by_bytes()?;
    let codes = src.values.len().checked_add(dst.values.len())?;
    let there = |d: &ColData| d.values.in_place() && d.values.texts();
    if codes < LEAST.get() || u32::try_from(codes).is_err() || !there(src) || !there(dst) {
        return None;
    }
    let none = |n: usize| -> Vec<AtomicU32> { (0..n).map(|_| AtomicU32::new(NONE)).collect() };
    // (the column whose texts the table has; the code there of each of its texts)
    let (held, other) = match src.values.len() <= dst.values.len() {
        true => (src, dst),
        false => (dst, src),
    };
    let table = Table::new(held, fold)?;
    let own = none(held.values.len());
    table.each(held, true, |code, found| {
        if let Some(own) = own.get(code) {
            own.store(found, Relaxed);
        }
    })?;
    let at = |of: &[AtomicU32], i: usize| of.get(i).map_or(NONE, |c| c.load(Relaxed));
    let least = |of: &[AtomicU32], i: u32, code: usize| {
        if let Some(slot) = of.get(i as usize) {
            slot.fetch_min(code as u32, Relaxed);
        }
    };
    // the first code of `dst` that has the text of each code of the table
    let first = none(held.values.len());
    let map: Vec<u32> = if std::ptr::eq(held, src) {
        table.each(other, false, |code, found| least(&first, found, code))?;
        pool::table(src.values.len(), |code| match at(&own, code) {
            NONE => NONE,
            found => at(&first, found as usize),
        })
    } else {
        pool::run(own.len().div_ceil(PART.get()), |part| {
            let from = part.saturating_mul(PART.get());
            for code in from..from.saturating_add(PART.get()).min(own.len()) {
                least(&first, at(&own, code), code);
            }
        })
        .then_some(())?;
        let map = none(src.values.len());
        table.each(other, false, |code, found| {
            if let Some(slot) = map.get(code) {
                slot.store(at(&first, found as usize), Relaxed);
            }
        })?;
        map.into_iter().map(AtomicU32::into_inner).collect()
    };
    bicraft_env::timings::mark("relationship: texts matched");
    let unmatched = map.iter().skip(1).any(|m| *m == NONE);
    Some(RelMap {
        map: Arc::new(map),
        unmatched,
    })
}
