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
use std::sync::{Mutex, PoisonError};

use super::Collation;
use crate::encode::{on_threads, threads};
use crate::{CellValue, FIRST_DATA_ID, TextPool};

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

#[cfg(test)]
thread_local! {
    /// The whole keys made on this thread by [`by_whole_keys`].
    pub(super) static WHOLE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The order of texts `x` and `y` by their whole keys.
pub(super) fn by_whole_keys(x: &str, y: &str, collation: &Collation) -> Ordering {
    let whole = |t: &str| {
        #[cfg(test)]
        WHOLE.with(|n| n.set(n.get() + 1));
        let mut bytes = Vec::new();
        collation.sort_bytes(t, &mut bytes);
        bytes
    };
    whole(x).cmp(&whole(y))
}

/// A word that orders a value and the value's place.
pub(super) type Placed = (u64, u32);

/// The next bits of a word, and the place: what orders a text among all. No larger than a [`Placed`] is once aligned.
type Among = (u64, u32, u32);

/// Texts looked at for where all start to differ and by which bits, before any is given its word (few in tests).
const SAMPLE: usize = if cfg!(test) { 12 } else { 1 << 14 };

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

/// Some texts, each with its id, and their keys one after the other, at most `most` bytes of each from byte `from`,
/// before which they are all alike.
struct Keys<'a> {
    texts: Vec<(&'a str, u32)>,
    from: usize,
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Bits {
    word: usize,
    shift: u32,
    mask: u64,
}

/// The first bits that differ between some keys, at most 64 or 96, from their most significant on. Keys
/// are in the order of these bits, those that have the same ones being the same for `covered` bytes.
#[derive(Debug, PartialEq, Eq)]
struct Window {
    bits: Vec<Bits>,
    covered: usize,
}

impl Window {
    /// The window, of at most `room` bits, of keys whose words differ in the bits of `differ`.
    fn of(differ: [u64; WORDS], mut room: u32) -> Self {
        let mut bits = Vec::new();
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
        self.wide(words) as u64
    }

    /// The same of more than 64 bits.
    fn wide(&self, words: [u64; WORDS]) -> u128 {
        self.bits.iter().fold(0, |out, b| {
            let bits = words.get(b.word).copied().unwrap_or(0) >> b.shift & b.mask;
            (out << b.mask.count_ones()) | u128::from(bits)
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
            from: 0,
            most: LEAST_KEY,
            collation,
            bytes: Vec::new(),
            ends: Vec::new(),
        }
    }

    /// Holds `texts` and the bytes of their keys from `from` on instead of those it held.
    fn fill(&mut self, texts: impl Iterator<Item = (&'a str, u32)>, from: usize) {
        self.texts.clear();
        self.bytes.clear();
        self.ends.clear();
        self.from = from;
        let (to, mut key) = (from.saturating_add(self.most), Vec::new());
        for (text, id) in texts {
            key.clear();
            self.collation.sort_bytes_start(text, to, &mut key);
            let end = key.len().min(to);
            self.bytes.extend(key.get(from..end).unwrap_or_default());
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

    /// Sorts `run`, whose first is the one at `start` among these and whose keys are the same up to `at`; `depth`: the
    /// times they were told apart before. Those alike in all that is held of their keys go to `alike` instead.
    fn sort(&self, run: &mut [Placed], start: usize, (at, depth): (usize, usize), alike: &mut Vec<Alike>) {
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
        let all_ended = run.iter().all(ended);
        let longer = |(_, i): &Placed| self.key(*i).len() >= self.most;
        if all_ended && depth < DEEPEST && run.iter().any(longer) {
            alike.push(Alike {
                start,
                len: run.len(),
                at: self.from.saturating_add(at.min(self.most)),
                depth: depth.saturating_add(1),
            });
            return;
        }
        if run.len() <= FEW || depth >= DEEPEST || all_ended {
            run.sort_unstable_by(|a, b| self.compare(a.1, b.1, at));
            return;
        }
        let first = words(first, skipped);
        let differ = run.iter().fold([0; WORDS], |differ, (_, i)| {
            differing(differ, words(self.key(*i), at), first)
        });
        let window = Window::of(differ, 64);
        for (next, i) in run.iter_mut() {
            *next = window.word(words(self.key(*i), at));
        }
        sort_on_threads(run);
        let at = at.saturating_add(window.covered);
        let mut next = start;
        for tie in run.chunk_by_mut(|a, b| a.0 == b.0) {
            let start = next;
            next = next.saturating_add(tie.len());
            if tie.len() > 1 {
                self.sort(tie, start, (at, depth.saturating_add(1)), alike);
            }
        }
    }
}

/// Texts side by side whose keys are the same up to byte `at` and go on: more of them is needed for their order.
struct Alike {
    start: usize,
    len: usize,
    at: usize,
    depth: usize,
}

/// Texts by place, each with its id.
pub(super) trait Texts: Sync {
    fn count(&self) -> usize;
    fn at(&self, place: usize) -> (&str, u32);
}

impl Texts for [(&str, u32)] {
    fn count(&self) -> usize {
        self.len()
    }

    fn at(&self, place: usize) -> (&str, u32) {
        self.get(place).copied().unwrap_or_default()
    }
}

/// The texts of a pool, whose ids follow their places from the first of a dictionary on.
impl Texts for TextPool {
    fn count(&self) -> usize {
        self.len()
    }

    fn at(&self, place: usize) -> (&str, u32) {
        let id = u32::try_from(place).unwrap_or(u32::MAX);
        (
            self.get(place).unwrap_or_default(),
            id.saturating_add(FIRST_DATA_ID),
        )
    }
}

/// Some of other texts, `step` places apart.
struct Sampled<'t, T: ?Sized> {
    texts: &'t T,
    step: usize,
}

impl<T: Texts + ?Sized> Texts for Sampled<'_, T> {
    fn count(&self) -> usize {
        self.texts.count().div_ceil(self.step)
    }

    fn at(&self, place: usize) -> (&str, u32) {
        self.texts.at(place.saturating_mul(self.step))
    }
}

/// How many bytes the keys of all of `texts` start with in common with `first`, one of them, and the bits in
/// which their words from byte `at` differ from its own: on several threads. The keys are made up to the end of
/// those words: no more bytes than that are found in common.
fn compared<T: Texts + ?Sized>(
    texts: &T,
    collation: &Collation,
    first: &[u8],
    at: usize,
) -> (usize, [u64; WORDS]) {
    let most = at.saturating_add(8 * WORDS);
    let own = words(first, at);
    let done = on_threads(texts.count().div_ceil(KEYED), |b| {
        let (mut key, mut least, mut differ) = (Vec::new(), first.len(), [0u64; WORDS]);
        for place in block_of(b, texts.count()) {
            key.clear();
            collation.sort_bytes_start(texts.at(place).0, most, &mut key);
            differ = differing(differ, words(&key, at), own);
            least = least.min(common(first, &key));
        }
        (least, differ)
    });
    done.into_iter()
        .fold((first.len(), [0; WORDS]), |(least, mut all), (one, differ)| {
            all.iter_mut().zip(differ).for_each(|(a, d)| *a |= d);
            (least.min(one), all)
        })
}

/// The places of block `b` of the [`KEYED`] a thread looks at together, of `count` in all.
fn block_of(b: usize, count: usize) -> std::ops::Range<usize> {
    let from = b.saturating_mul(KEYED);
    from..from.saturating_add(KEYED).min(count)
}

/// The byte from which the keys of `texts` are to be looked at, all alike before it, and the bits in which their words
/// from there differ from those of `first`, the key of one of them.
fn start_of<T: Texts + ?Sized>(texts: &T, collation: &Collation, first: &[u8]) -> (usize, [u64; WORDS]) {
    let (mut at, differ) = compared(texts, collation, first, 0);
    // (texts that start alike further than the words: how far)
    while at > 0 && at.is_multiple_of(8 * WORDS) && at < first.len() {
        let (further, _) = compared(texts, collation, first, at);
        if further == at {
            break;
        }
        at = further;
    }
    // (a short common start costs no bit of the window)
    if at < 8 * WORDS / 2 {
        (0, differ)
    } else {
        (at, compared(texts, collation, first, at).1)
    }
}

/// Each of `texts` with its bits of `window`, from byte `at` of its key on, and what [`compared`] says of them from there.
fn placed<T: Texts + ?Sized>(
    texts: &T,
    collation: &Collation,
    first: &[u8],
    (at, window): (usize, &Window),
) -> (Vec<Among>, usize, [u64; WORDS]) {
    let mut run: Vec<Among> = vec![(0, 0, 0); texts.count()];
    let parts = run.chunks_mut(KEYED).enumerate().collect();
    let most = at.saturating_add(8 * WORDS);
    let own = words(first, at);
    let all = Mutex::new((first.len(), [0u64; WORDS]));
    share(parts, |(b, run): (usize, &mut [Among])| {
        let (mut key, mut least, mut differ) = (Vec::new(), first.len(), [0u64; WORDS]);
        for (placed, place) in run.iter_mut().zip(block_of(b, texts.count())) {
            key.clear();
            collation.sort_bytes_start(texts.at(place).0, most, &mut key);
            let next = words(&key, at);
            let bits = window.wide(next);
            *placed = (
                (bits >> 32) as u64,
                bits as u32,
                u32::try_from(place).unwrap_or(u32::MAX),
            );
            differ = differing(differ, next, own);
            least = least.min(common(first, &key));
        }
        let mut all = all.lock().unwrap_or_else(PoisonError::into_inner);
        all.0 = all.0.min(least);
        all.1.iter_mut().zip(differ).for_each(|(a, d)| *a |= d);
    });
    let (least, differ) = all.into_inner().unwrap_or_else(PoisonError::into_inner);
    (run, least, differ)
}

/// The places of `texts`, each with its id, in the order of `collation`, then of their UTF-16 units
/// and their ids: the last of each three.
///
/// A key is made from its text, which takes longer than to sort it: some of the texts say where the others are to be looked
/// at, and the keys are made again only when one of them differs elsewhere.
pub(super) fn sorted_texts<T: Texts + ?Sized>(texts: &T, collation: &Collation) -> Vec<Among> {
    const BITS: u32 = 96;
    let mut first = Vec::new();
    if texts.count() > 0 {
        collation.sort_bytes(texts.at(0).0, &mut first);
    }
    let step = (texts.count() / SAMPLE).max(1);
    let (mut at, differ) = start_of(&Sampled { texts, step }, collation, &first);
    let mut window = Window::of(differ, BITS);
    let (mut run, least, differ) = placed(texts, collation, &first, (at, &window));
    let all = Window::of(differ, BITS);
    if least < at || all != window {
        // (their start is as short as `least` says, whatever it is)
        (at, window) = match least < at {
            true => {
                let (at, differ) = start_of(texts, collation, &first);
                (at, Window::of(differ, BITS))
            }
            false => (at, all),
        };
        run = placed(texts, collation, &first, (at, &window)).0;
    }
    sort_on_threads(&mut run);
    let at = at.saturating_add(window.covered);
    // the texts of one word: several ties a part, so that a thread is not asked for each
    let mut parts: Vec<Vec<&mut [Among]>> = Vec::new();
    let mut held = usize::MAX;
    let alike = run.chunk_by_mut(|a, b| (a.0, a.1) == (b.0, b.1));
    for tie in alike.filter(|tie| tie.len() > 1) {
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
        let (mut own, mut sorted, mut alike) = (Vec::<Placed>::new(), Vec::<u32>::new(), Vec::new());
        let mut left: Vec<(&mut [Among], usize, usize)> = part.into_iter().map(|tie| (tie, at, 1)).collect();
        while let Some((tie, at, depth)) = left.pop() {
            let text = |(.., i): &Among| texts.at(*i as usize);
            // (a thread holds the keys of these texts alone)
            keys.most = kept_of(tie.len().saturating_mul(threads()));
            keys.fill(tie.iter().map(text), at);
            own.clear();
            own.extend(tie.iter().zip(0u32..).map(|(_, i)| (0, i)));
            keys.sort(&mut own, 0, (0, depth), &mut alike);
            // places among these texts, then among all
            sorted.clear();
            sorted.extend(
                own.iter()
                    .filter_map(|(_, i)| tie.get(*i as usize))
                    .map(|(.., i)| *i),
            );
            for (placed, i) in tie.iter_mut().zip(&sorted) {
                placed.2 = *i;
            }
            // those alike in what was held of their keys: with what follows
            let (mut rest, mut passed) = (tie, 0usize);
            for a in alike.drain(..) {
                let before = a.start.saturating_sub(passed).min(rest.len());
                let (_, from) = rest.split_at_mut(before);
                let (these, after) = from.split_at_mut(a.len.min(from.len()));
                left.push((these, a.at, a.depth));
                (rest, passed) = (after, a.start.saturating_add(a.len));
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
    let run = sorted_texts(texts.as_slice(), collation);
    order.extend(
        run.iter()
            .filter_map(|(.., i)| places.get(*i as usize))
            .map(|&p| p as usize),
    );
    Some(order)
}
