//! The order of many distinct values, on several threads: numbers as pairs of a word and a place,
//! texts by the bytes that order them, eight at a time.
//!
//! Role: sort value (fast-path)
//!
//! Comparing two texts reads two places far apart in memory, and a sort compares each text some
//! twenty times. Here a word of each key is held beside its place, so that a sort reads what it
//! moves. The word is made of the next bits that differ between the keys sorted ([`Window`]): what
//! they all have in common says nothing of their order, be it a long start (codes, links) or most of
//! the bits of each character. Only the first bytes of each key are held for that; the keys of the
//! texts whose words are equal are made again, whole, or their start when the texts are long
//! ([`kept_of`]).

use std::cmp::Ordering;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

use super::Collation;
use crate::CellValue;
use crate::encode::{on_threads, threads};

/// Items sorted apart on a thread, at least (few in tests).
const APART: usize = if cfg!(test) { 16 } else { 1 << 15 };
/// Texts whose keys a thread makes at a time (few in tests).
const KEYED: usize = if cfg!(test) { 8 } else { 1 << 13 };
/// Keys the same so far that are compared whole.
const FEW: usize = 12;
/// Times the keys of a run are told apart by their next bits; then they are compared whole.
const DEEPEST: usize = 32;
/// Words of a key looked at for the bits that differ.
const WORDS: usize = 4;

/// Bytes of all the texts' keys together from which only the start of each is kept: the keys of
/// long texts take several times the texts.
const KEY_BYTES: usize = if cfg!(test) { 256 } else { 256 << 20 };
/// The least of a key's start kept, whatever the number of texts.
const LEAST_KEY: usize = if cfg!(test) { 4 } else { 64 };

/// The most bytes kept of the key of each of `texts` texts. A key of that many may have more: it is
/// made again when two texts start alike.
pub(super) fn kept_of(texts: usize) -> usize {
    (KEY_BYTES / texts.max(1)).max(LEAST_KEY)
}

/// The order of texts `x` and `y` by their whole keys.
pub(super) fn by_whole_keys(x: &str, y: &str, collation: &Collation) -> Ordering {
    let whole = |t: &str| {
        let mut bytes = Vec::new();
        collation.sort_bytes(t, &mut bytes);
        bytes
    };
    whole(x).cmp(&whole(y))
}

/// A word that orders a value and the value's place.
pub(super) type Placed = (u64, u32);

/// Sorts `items` in place, on several threads when they are many.
pub(crate) fn sort_on_threads<T: Ord + Send>(items: &mut [T]) {
    sort_among(items, threads());
}

/// [`sort_on_threads`] on at most `threads`: the lower half of the items apart from the upper half.
fn sort_among<T: Ord + Send>(items: &mut [T], threads: usize) {
    if threads < 2 || items.len() < 2 * APART {
        items.sort_unstable();
        return;
    }
    let half = items.len() / 2;
    let (low, _, high) = items.select_nth_unstable(half);
    let halves = vec![(low, threads / 2), (high, threads - threads / 2)];
    share(halves, |(items, threads): (&mut [T], usize)| {
        sort_among(items, threads)
    });
}

/// Gives each of `parts` to `work`, on several threads. One whose thread stopped is left as it is.
fn share<T: Send>(parts: Vec<T>, work: impl Fn(T) + Sync) {
    let parts: Vec<Mutex<Option<T>>> = parts.into_iter().map(|p| Mutex::new(Some(p))).collect();
    on_threads(parts.len(), |i| {
        let part = parts.get(i).and_then(|p| p.lock().ok()?.take());
        if let Some(part) = part {
            work(part);
        }
    });
}

/// Some texts, each with its id, and their keys one after the other, at most `most` bytes of each.
struct Keys<'a> {
    texts: Vec<(&'a str, u32)>,
    most: usize,
    collation: &'a Collation,
    bytes: Vec<u8>,
    ends: Vec<usize>,
}

/// How many bytes `a` and `b` start with in common.
fn common(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

/// The eight bytes of `key` from `at`, zeros past its end.
fn word(key: &[u8], at: usize) -> u64 {
    let rest = key.get(at..).unwrap_or_default();
    if let Some(bytes) = rest.first_chunk::<8>() {
        return u64::from_be_bytes(*bytes);
    }
    let mut bytes = [0u8; 8];
    for (to, from) in bytes.iter_mut().zip(rest) {
        *to = *from;
    }
    u64::from_be_bytes(bytes)
}

/// The words of `key` from byte `at`.
fn words(key: &[u8], at: usize) -> [u64; WORDS] {
    std::array::from_fn(|w| word(key, at.saturating_add(8 * w)))
}

/// Bits of a key's words: `mask` once the word at `word` is shifted by `shift`.
struct Bits {
    word: usize,
    shift: u32,
    mask: u64,
}

/// The first bits that differ between some keys, at most 64, from their most significant on. Keys
/// are in the order of these bits, those that have the same ones being the same for `covered` bytes.
struct Window {
    bits: Vec<Bits>,
    covered: usize,
}

impl Window {
    /// The window of keys whose words differ in the bits of `differ`.
    fn of(differ: [u64; WORDS]) -> Self {
        let mut bits = Vec::new();
        let mut room = 64u32;
        for (word, mut left) in differ.into_iter().enumerate() {
            while left != 0 {
                // the highest bits that differ side by side
                let before = left.leading_zeros();
                let count = (!(left << before)).leading_zeros();
                let taken = count.min(room);
                if taken == 0 {
                    let covered = 8 * word + before as usize / 8;
                    return Self { bits, covered };
                }
                let mask = u64::MAX >> (64 - taken);
                let shift = 64 - before - taken;
                bits.push(Bits { word, shift, mask });
                left &= !(mask << shift);
                room -= taken;
            }
        }
        let covered = 8 * WORDS;
        Self { bits, covered }
    }

    /// These bits of a key, given its words.
    fn word(&self, words: [u64; WORDS]) -> u64 {
        self.bits.iter().fold(0, |out, b| {
            let bits = words.get(b.word).copied().unwrap_or(0) >> b.shift & b.mask;
            // (all 64 of them can be side by side)
            out.checked_shl(b.mask.count_ones()).unwrap_or(0) | bits
        })
    }
}

/// `differ` with the bits in which `words` is not `first`.
fn differing(mut differ: [u64; WORDS], words: [u64; WORDS], first: [u64; WORDS]) -> [u64; WORDS] {
    for ((d, w), f) in differ.iter_mut().zip(words).zip(first) {
        *d |= w ^ f;
    }
    differ
}

impl<'a> Keys<'a> {
    /// None.
    fn new(collation: &'a Collation) -> Self {
        Self {
            texts: Vec::new(),
            most: LEAST_KEY,
            collation,
            bytes: Vec::new(),
            ends: Vec::new(),
        }
    }

    /// Holds `texts` and their keys instead of those it held.
    fn fill(&mut self, texts: impl Iterator<Item = (&'a str, u32)>) {
        self.texts.clear();
        self.bytes.clear();
        self.ends.clear();
        for (text, id) in texts {
            self.collation.sort_bytes_start(text, self.most, &mut self.bytes);
            self.ends.push(self.bytes.len());
            self.texts.push((text, id));
        }
    }

    fn key(&self, i: u32) -> &[u8] {
        let i = i as usize;
        let from = i.checked_sub(1).and_then(|p| self.ends.get(p)).copied();
        let to = self.ends.get(i).copied().unwrap_or(0);
        self.bytes.get(from.unwrap_or(0)..to).unwrap_or_default()
    }

    /// The order of texts `a` and `b`, whose keys are the same up to `at`: by their keys, their
    /// UTF-16 units, their ids.
    fn compare(&self, a: u32, b: u32, at: usize) -> Ordering {
        let rest = |i: u32| self.key(i).get(at..).unwrap_or_default();
        let text = |i: u32| self.texts.get(i as usize).copied().unwrap_or_default();
        rest(a).cmp(rest(b)).then_with(|| {
            let ((x, id), (y, other)) = (text(a), text(b));
            // (the two keys are the same here: both are whole or both may have more)
            let whole = if self.key(a).len() < self.most {
                Ordering::Equal
            } else {
                by_whole_keys(x, y, self.collation)
            };
            whole
                .then_with(|| x.encode_utf16().cmp(y.encode_utf16()))
                .then(id.cmp(&other))
        })
    }

    /// Sorts `run`, whose keys are the same up to `at`; `depth`: the times they were told apart before.
    fn sort(&self, run: &mut [Placed], at: usize, depth: usize) {
        let Some((_, first)) = run.first().copied() else {
            return;
        };
        let rest = |i: u32| self.key(i).get(at..).unwrap_or_default();
        let first = rest(first);
        let skipped = run
            .iter()
            .map(|(_, i)| common(first, rest(*i)))
            .min()
            .unwrap_or(0);
        let at = at.saturating_add(skipped);
        let ended = |(_, i): &Placed| self.key(*i).len() <= at;
        if run.len() <= FEW || depth >= DEEPEST || run.iter().all(ended) {
            run.sort_unstable_by(|a, b| self.compare(a.1, b.1, at));
            return;
        }
        let first = words(first, skipped);
        let differ = run.iter().fold([0; WORDS], |differ, (_, i)| {
            differing(differ, words(self.key(*i), at), first)
        });
        let window = Window::of(differ);
        for (next, i) in run.iter_mut() {
            *next = window.word(words(self.key(*i), at));
        }
        sort_on_threads(run);
        let at = at.saturating_add(window.covered);
        for tie in ties(run) {
            self.sort(tie, at, depth.saturating_add(1));
        }
    }
}

/// The parts of `run`, sorted, whose words are the same.
fn ties(run: &mut [Placed]) -> impl Iterator<Item = &mut [Placed]> {
    run.chunk_by_mut(|a, b| a.0 == b.0).filter(|tie| tie.len() > 1)
}

/// The words from byte `at` of the keys of `texts`, on several threads, and how many bytes all the keys
/// start with in common with `first`, one of them. The keys are made up to the end of those words:
/// no more bytes than that are found in common.
fn heads(
    texts: &[(&str, u32)],
    collation: &Collation,
    first: &[u8],
    at: usize,
    heads: &mut [[u64; WORDS]],
) -> usize {
    let most = at.saturating_add(8 * WORDS);
    let alike = AtomicUsize::new(first.len());
    let parts = heads.chunks_mut(KEYED).zip(texts.chunks(KEYED)).collect();
    share(parts, |(heads, texts): (&mut [_], &[(&str, u32)])| {
        let (mut key, mut least) = (Vec::new(), first.len());
        for (head, (text, _)) in heads.iter_mut().zip(texts) {
            key.clear();
            collation.sort_bytes_start(text, most, &mut key);
            *head = words(&key, at);
            least = least.min(common(first, &key));
        }
        alike.fetch_min(least, AtomicOrdering::Relaxed);
    });
    alike.into_inner()
}

/// The places of `texts`, each with its id, in the order of `collation`, then of their UTF-16 units
/// and their ids.
fn sorted_texts(texts: &[(&str, u32)], collation: &Collation) -> Vec<Placed> {
    let mut first = Vec::new();
    if let Some((text, _)) = texts.first() {
        collation.sort_bytes(text, &mut first);
    }
    // one buffer for all: a thread's own would stay with it once freed
    let mut head = vec![[0u64; WORDS]; texts.len()];
    let mut at = heads(texts, collation, &first, 0, &mut head);
    // (texts that start alike further than the words: how far)
    while at > 0 && at.is_multiple_of(8 * WORDS) && at < first.len() {
        let further = heads(texts, collation, &first, at, &mut head);
        if further == at {
            break;
        }
        at = further;
    }
    // (a short common start costs no bit of the window)
    if at < 8 * WORDS / 2 {
        at = 0;
    } else {
        heads(texts, collation, &first, at, &mut head);
    }
    let first = words(&first, at);
    let differ = head.iter().fold([0; WORDS], |all, h| differing(all, *h, first));
    let window = Window::of(differ);
    let mut run: Vec<Placed> = vec![(0, 0); texts.len()];
    let starts = (0u32..).step_by(KEYED);
    let parts = run
        .chunks_mut(KEYED)
        .zip(head.chunks(KEYED))
        .zip(starts)
        .collect();
    share(parts, |((run, head), start): ((&mut [Placed], &[_]), u32)| {
        for ((placed, head), i) in run.iter_mut().zip(head).zip(start..) {
            *placed = (window.word(*head), i);
        }
    });
    drop(head);
    sort_on_threads(&mut run);
    let at = at.saturating_add(window.covered);
    // the texts of one word: several ties a part, so that a thread is not asked for each
    let mut parts: Vec<Vec<&mut [Placed]>> = Vec::new();
    let mut held = usize::MAX;
    for tie in ties(&mut run) {
        if held >= APART / 4 {
            parts.push(Vec::new());
            held = 0;
        }
        held = held.saturating_add(tie.len());
        if let Some(part) = parts.last_mut() {
            part.push(tie);
        }
    }
    share(parts, |part| {
        let mut keys = Keys::new(collation);
        let (mut own, mut sorted) = (Vec::<Placed>::new(), Vec::<u32>::new());
        for tie in part {
            let text = |(_, i): &Placed| texts.get(*i as usize).copied().unwrap_or_default();
            // (a thread holds the keys of these texts alone)
            keys.most = kept_of(tie.len().saturating_mul(threads()));
            keys.fill(tie.iter().map(text));
            own.clear();
            own.extend(tie.iter().zip(0u32..).map(|(_, i)| (0, i)));
            keys.sort(&mut own, at, 1);
            // places among these texts, then among all
            sorted.clear();
            sorted.extend(
                own.iter()
                    .filter_map(|(_, i)| tie.get(*i as usize))
                    .map(|(_, i)| *i),
            );
            for (placed, i) in tie.iter_mut().zip(&sorted) {
                placed.1 = *i;
            }
        }
    });
    run
}

/// The places of `entries`, blanks and texts, in the order of the blank, then of the texts by
/// `collation`, their UTF-16 units and their ids. `None` when a value is of another kind.
pub(super) fn text_order(entries: &[(u32, CellValue)], collation: &Collation) -> Option<Vec<usize>> {
    let mut order: Vec<usize> = Vec::with_capacity(entries.len());
    let mut texts: Vec<(&str, u32)> = Vec::with_capacity(entries.len());
    let mut places: Vec<u32> = Vec::with_capacity(entries.len());
    for (place, (id, v)) in entries.iter().enumerate() {
        match v {
            CellValue::Null => order.push(place),
            CellValue::Text(s) => {
                texts.push((s, *id));
                places.push(u32::try_from(place).ok()?);
            }
            _ => return None,
        }
    }
    if order.len() > 1 || texts.is_empty() {
        return None;
    }
    let run = sorted_texts(&texts, collation);
    order.extend(
        run.iter()
            .filter_map(|(_, i)| places.get(*i as usize))
            .map(|&p| p as usize),
    );
    Some(order)
}
