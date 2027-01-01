//! The code map of a relationship between two columns of texts, or of whole numbers far from one another, held in memory: the
//! texts are told apart by their bytes where they are, and none is copied nor keyed; nor is a number. The texts of the column that has fewer say in a small table of bits which hashes there
//! are; those of the other that have one, and they, are shared out by hash, and each share is looked up in a table that stays in the
//! processor's cache. Relating ten million names to two and a half took seconds, most of them to make a key of each text.
//!
//! Role: index relationship value (fast-path)

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};

use bicraft_scan::pool;
use bicraft_vertipaq::system::TextStorage;
use bicraft_vertipaq::{NumberKind, text_tag};

use super::super::store::{ColData, Values};
use super::NONE;

/// Codes a thread hashes at a time.
const PART: usize = if cfg!(test) { 1 << 10 } else { 1 << 17 };
/// The bits of a hash, its highest, that say its share.
const SHARES: u32 = 7;
/// The bits for each text of the table of those there are.
const BITS: usize = 8;
/// Places gone past for a text, most: a table a third empty has far fewer between two free ones, unless the texts were made to share
/// a hash.
const MOST_PLACES: usize = 1 << 10;

/// Texts by share: in each entry the hash of one in the high half, its code in the low one.
type Shared = Vec<Vec<Vec<u64>>>;

/// The hashes that `tag` gives of the codes `0..n` and these, the blanks (`None`) left out and those that `wanted` does not take, by
/// share; `None`: a thread did not end.
fn shared(
    n: usize,
    tag: &(impl Fn(usize) -> Option<u32> + Sync),
    wanted: impl Fn(u32) -> bool + Sync,
) -> Option<Shared> {
    pool::map(n.div_ceil(PART), |part| {
        let from = part.saturating_mul(PART);
        let mut shares: Vec<Vec<u64>> = vec![Vec::new(); 1 << SHARES];
        for code in from..from.saturating_add(PART).min(n) {
            let Some(tag) = tag(code) else {
                continue;
            };
            if wanted(tag)
                && let Some(share) = shares.get_mut((tag >> (u32::BITS - SHARES)) as usize)
            {
                share.push(u64::from(tag) << 32 | code as u64);
            }
        }
        shares
    })
}

/// A share of the texts of one column by their hash: 0 is free, no text having the blank's code.
struct Slots(Vec<u64>);

impl Slots {
    /// `None`: too many of them share a place.
    fn of<'t>(entries: impl Iterator<Item = &'t u64>, count: usize) -> Option<Slots> {
        // (two thirds are taken at most: some slot is always free)
        let len = count.saturating_add(count / 2).max(4).next_power_of_two();
        let mut slots = Slots(vec![0; len]);
        for entry in entries {
            let (mut at, mut past) = (slots.start(*entry), 0usize);
            while slots.0.get(at).is_some_and(|slot| *slot != 0) {
                at = slots.after(at);
                past = past.saturating_add(1);
                if past > MOST_PLACES {
                    return None;
                }
            }
            if let Some(slot) = slots.0.get_mut(at) {
                *slot = *entry;
            }
        }
        Some(slots)
    }

    /// Where an entry is looked for first: by the bits of its hash below those that say its share.
    fn start(&self, entry: u64) -> usize {
        let bits = self.0.len().trailing_zeros();
        ((entry << SHARES) >> 32u32.saturating_sub(bits) >> 32) as usize & self.0.len().wrapping_sub(1)
    }

    fn after(&self, at: usize) -> usize {
        at.wrapping_add(1) & self.0.len().wrapping_sub(1)
    }

    /// Gives `take` the codes that may have the text of `entry`.
    fn each(&self, entry: u64, mut take: impl FnMut(u32)) {
        let mut at = self.start(entry);
        while let Some(slot) = self.0.get(at).filter(|slot| **slot != 0) {
            if slot >> 32 == entry >> 32 {
                take(*slot as u32);
            }
            at = self.after(at);
        }
    }
}

/// For each code of `src`, the first code of `dst` whose text is the same as `keys` tells them apart, or whose whole number is the same,
/// or [`NONE`]. `None`: they are neither texts in memory that their bytes tell apart nor such numbers, too many share a hash, or a
/// thread did not end.
pub(super) fn map(src: &ColData, dst: &ColData, keys: &TextStorage) -> Option<Vec<u32>> {
    let (src, dst) = (&src.values, &dst.values);
    if [src, dst].iter().any(|v| u32::try_from(v.len()).is_err()) {
        return None;
    }
    if let (Some(a), Some(b)) = (whole_numbers(src), whole_numbers(dst)) {
        // (an amount and a whole number are told equal by their keys)
        if a.1 != b.1 || !are_exact(a.0, a.1)? || !are_exact(b.0, b.1)? {
            return None;
        }
        let at = |all: &[[u8; 8]], code: usize| all.get(code.checked_sub(1)?).copied();
        let tag = |all: &[[u8; 8]], code: usize| at(all, code).map(number_tag);
        return first_of(
            (src.len(), |code: usize| tag(a.0, code)),
            (dst.len(), |code: usize| tag(b.0, code)),
            |of_src, of_dst| at(a.0, of_src as usize) == at(b.0, of_dst as usize),
        );
    }
    if ![src, dst].iter().all(|v| v.in_place()) {
        return None;
    }
    let Some(cased) = keys.by_bytes() else {
        return in_language(src, dst, keys);
    };
    let tag = |texts: &Values, code: usize| texts.text_in_place(code).map(|text| text_tag(text.as_bytes()));
    let same = |of_src: u32, of_dst: u32| {
        let (a, b) = (
            src.text_in_place(of_src as usize),
            dst.text_in_place(of_dst as usize),
        );
        a.zip(b).is_some_and(|(a, b)| match cased {
            true => a.eq_ignore_ascii_case(b),
            false => a == b,
        })
    };
    first_of(
        (src.len(), |code: usize| tag(src, code)),
        (dst.len(), |code: usize| tag(dst, code)),
        same,
    )
}

/// [`map`] of texts that a language tells apart; `None` too: the letters of some do not tell it.
fn in_language(src: &Values, dst: &Values, keys: &TextStorage) -> Option<Vec<u32>> {
    let lost = AtomicBool::new(false);
    let tag = |texts: &Values, code: usize| {
        let text = texts.text_in_place(code)?;
        let hash = keys.letters_hash(text);
        if hash.is_none() {
            lost.store(true, Relaxed);
        }
        hash.map(|hash| (hash >> 32) as u32)
    };
    let same = |of_src: u32, of_dst: u32| {
        let (a, b) = (
            src.text_in_place(of_src as usize),
            dst.text_in_place(of_dst as usize),
        );
        a.zip(b).is_some_and(|(a, b)| a == b || keys.equivalent(a, b))
    };
    let made = first_of(
        (src.len(), |code: usize| tag(src, code)),
        (dst.len(), |code: usize| tag(dst, code)),
        same,
    );
    made.filter(|_| !lost.into_inner())
}

/// The numbers of the codes from 1 on, all of them whole numbers or all amounts.
fn whole_numbers(values: &Values) -> Option<(&[[u8; 8]], NumberKind)> {
    let whole = |kind: &NumberKind| matches!(kind, NumberKind::Int | NumberKind::Decimal);
    values.numbers_held().filter(|(_, kind)| whole(kind))
}

/// Whether two of the numbers are the same when their doubles are, which are what a relationship compares; `None`: a thread did not end.
fn are_exact(all: &[[u8; 8]], kind: NumberKind) -> Option<bool> {
    // (as in [`super::rels::build_ints`])
    let most = if kind == NumberKind::Decimal {
        1u64 << 50
    } else {
        1 << 53
    };
    let parts: Vec<&[[u8; 8]]> = all.chunks(PART).collect();
    let exact = pool::map(parts.len(), |i| {
        let some = parts.get(i).copied().unwrap_or_default();
        some.iter().all(|n| i64::from_le_bytes(*n).unsigned_abs() <= most)
    })?;
    Some(exact.into_iter().all(|exact| exact))
}

/// A hash of a number: the high half of a product by an odd constant, its bits brought together first.
fn number_tag(number: [u8; 8]) -> u32 {
    let n = u64::from_le_bytes(number);
    ((n ^ n >> 32).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 32) as u32
}

/// For each code of `src`, the first one of `dst` that is the `same`, or [`NONE`]; of each side, how many codes there are and the hash of
/// one, `None` for a blank. `None`: too many share a hash, or a thread did not end.
fn first_of(
    (src, tag_src): (usize, impl Fn(usize) -> Option<u32> + Sync),
    (dst, tag_dst): (usize, impl Fn(usize) -> Option<u32> + Sync),
    same: impl Fn(u32, u32) -> bool + Sync,
) -> Option<Vec<u32>> {
    let tags: [&(dyn Fn(usize) -> Option<u32> + Sync); 2] = [&tag_src, &tag_dst];
    let first: Vec<AtomicU32> = pool::table(src, |_| NONE)
        .into_iter()
        .map(AtomicU32::new)
        .collect();
    let few_is_src = src <= dst;
    let ((few, tag_few), (many, tag_many)) = match (few_is_src, tags) {
        (true, [a, b]) => ((src, a), (dst, b)),
        (false, [a, b]) => ((dst, b), (src, a)),
    };
    let own = shared(few, &tag_few, |_| true)?;
    // whether some of the few has a hash of these bits
    let room = few.checked_mul(BITS)?.max(64).checked_next_power_of_two()?;
    let held: Vec<AtomicU64> = pool::table(room / 64, |_| 0u64)
        .into_iter()
        .map(AtomicU64::new)
        .collect();
    let word = |tag: u32| held.get((tag as usize & (room - 1)) / 64);
    let noted = pool::run(own.len(), |part| {
        for entry in own.get(part).into_iter().flatten().flatten() {
            let tag = (entry >> 32) as u32;
            if let Some(word) = word(tag) {
                word.fetch_or(1 << (tag % 64), Relaxed);
            }
        }
    });
    if !noted {
        return None;
    }
    let there = |tag: u32| word(tag).is_some_and(|word| word.load(Relaxed) >> (tag % 64) & 1 == 1);
    let others = shared(many, &tag_many, there)?;
    let alike = AtomicBool::new(false);
    let done = pool::run(1 << SHARES, |share| {
        if alike.load(Relaxed) {
            return;
        }
        let entries = |all: &Shared| -> usize {
            let lens = all.iter().filter_map(|part| part.get(share)).map(Vec::len);
            lens.fold(0, usize::saturating_add)
        };
        let some = own.iter().filter_map(|part| part.get(share)).flatten();
        let Some(slots) = Slots::of(some, entries(&own)) else {
            return alike.store(true, Relaxed);
        };
        for part in &others {
            for entry in part.get(share).into_iter().flatten() {
                slots.each(*entry, |a| {
                    let b = *entry as u32;
                    let (from, to) = if few_is_src { (a, b) } else { (b, a) };
                    if !same(from, to) {
                        return;
                    }
                    if let Some(slot) = first.get(from as usize) {
                        slot.fetch_min(to, Relaxed);
                    }
                });
            }
        }
    });
    (done && !alike.into_inner()).then(|| first.into_iter().map(AtomicU32::into_inner).collect())
}
