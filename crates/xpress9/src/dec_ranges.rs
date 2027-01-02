//! Ranges of a decompressed `DataModel`, without decompressing the rest: a query that reads two
//! columns of a table decodes the blocks those columns are in. Original bicraft code.
//! Role: decompress xpress9 (incremental)
//!
//! Every block carries its own Huffman tables and match state, so it decodes on its own but for the
//! matches that reach back before it: the deferred first pass of [`crate::dec_fast`] records those
//! ([`Pending`]) instead of copying them. A range is read in three steps:
//!
//! 1. the jobs (runs of blocks) it is in are decoded, in parallel, their history unknown;
//! 2. from the last byte asked for to the first, each recorded match that wrote one of them tells
//!    the bytes it was copied from: earlier in its job, or in earlier jobs, decoded in their turn
//!    and followed in the same way. Bytes nobody asked for are not known;
//! 3. the matches found are copied, in the order of the output.
//!
//! A match always reads earlier bytes than it writes, so one walk back and one walk forth are
//! enough. Whole jobs are kept for the next range ([`KEPT_BYTES`]), with the matches not copied
//! yet. A stream the fast decoder cannot vouch for is refused, as in [`crate::dec_par`]: the caller
//! decompresses it whole.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use crate::datamodel::{CHUNK_HEADER_SIZE, Layout, framing};
use crate::dec_cells::{Cells, List};
use crate::dec_fast::{
    Beside, BlockRef, Job, Pending, PlanState, SIDE_BY_SIDE, Scratch, copy_local, decode_beside, jobs_of,
    mostly_literals,
};
use crate::dec_heads::Heads;
use crate::dec_par::{PieceBlocks, thread_count, zeroed};
use crate::sums;
use crate::{BLOCK_HEADER_SIZE, BlockHeader, Error, WINDOW_SIZE_LOG2_MAX};

/// Bytes of a job, when its blocks are smaller (a writer's chunk of 2 MiB is often one block):
/// small, so that a range decodes little around it.
const JOB_BYTES: usize = 256 << 10;

/// Decoded bytes kept between two ranges: the matches of a column that compresses well go back
/// through those before it.
const KEPT_BYTES: usize = 32 << 20;

/// The same where the matches of some blocks lead back to others, as in the files Power BI Desktop writes: a column leads to the blocks
/// of those before it, and the next column to the same ones, which were decoded again for each. Some 70 MiB for a table of 10 million
/// rows.
const LINKED_BYTES: usize = 128 << 20;

/// Jobs that only the matches of others led to, from which blocks are taken to read one another.
const LINKED_FROM: usize = 8;

/// Bytes of a range decoded at once: a longer one goes piece by piece, whose jobs make room for the
/// next one's, so that a dictionary of 200 MiB does not take as much again, and its matches as much
/// too, beside the bytes it gives.
const PIECE_BYTES: usize = 16 << 20;

/// Decoded bytes kept between two pieces of a range: a match reaches back a few MiB.
const BETWEEN_PIECES: usize = 8 << 20;

/// Bytes of a range from which its blocks are decoded where its bytes go, when they do not read one another.
const IN_PLACE_FROM: usize = if cfg!(test) { 1 << 20 } else { 8 << 20 };

/// Jobs that hardly compress may take one part in so many of them: they are decoded again in a few milliseconds,
/// and matches seldom lead to them.
const PLAIN_PART: usize = 2;

/// Times matches lead to jobs not decoded yet before the ones before these are decoded with them.
const LONG_CHAIN: usize = 2;

/// The compressed bytes of a [`RangedDataModel`]: in memory, or read from a file when a range needs
/// them.
pub trait PartSource: Send + Sync {
    /// How many there are.
    fn size(&self) -> usize;

    /// A reader for the reads of one range, dropped after them.
    fn reader(&self) -> Result<Box<dyn PartReader + '_>, Error>;

    /// Whether a read waits for a disk: several at once then take the time of one.
    fn waits(&self) -> bool {
        false
    }

    /// What [`RangedDataModel::heads`] gave of the same bytes: the list of the blocks then takes no read.
    fn heads(&self) -> Option<Vec<u8>> {
        None
    }
}

/// Reads bytes of a [`PartSource`], from several threads at once.
pub trait PartReader: Sync {
    /// Fills `buf` with the bytes at `at`. An error rather than bytes that are not the part's.
    fn read(&self, at: usize, buf: &mut [u8]) -> Result<(), Error>;
}

impl PartReader for &[u8] {
    fn read(&self, at: usize, buf: &mut [u8]) -> Result<(), Error> {
        let bytes = at.checked_add(buf.len()).and_then(|end| self.get(at..end));
        buf.copy_from_slice(bytes.ok_or(Error::Internal("a read outside the part"))?);
        Ok(())
    }
}

impl PartSource for [u8] {
    fn size(&self) -> usize {
        self.len()
    }

    fn reader(&self) -> Result<Box<dyn PartReader + '_>, Error> {
        Ok(Box::new(self))
    }
}

impl<S: PartSource + ?Sized> PartSource for &S {
    fn size(&self) -> usize {
        (**self).size()
    }

    fn reader(&self) -> Result<Box<dyn PartReader + '_>, Error> {
        (**self).reader()
    }

    fn waits(&self) -> bool {
        (**self).waits()
    }

    fn heads(&self) -> Option<Vec<u8>> {
        (**self).heads()
    }
}

impl PartSource for Vec<u8> {
    fn size(&self) -> usize {
        self.len()
    }

    fn reader(&self) -> Result<Box<dyn PartReader + '_>, Error> {
        Ok(Box::new(self.as_slice()))
    }
}

/// A compressed `DataModel` (or `cache.abf`) whose decompressed bytes are read by ranges.
pub struct RangedDataModel<'s> {
    source: Box<dyn PartSource + 's>,
    list: List,
    len: usize,
    /// [`KEPT_BYTES`]; tests keep less.
    kept: usize,
    /// [`LINKED_BYTES`], or less ([`RangedDataModel::keep_at_most`]).
    kept_linked: usize,
    /// [`PIECE_BYTES`]; tests read by less.
    piece: usize,
    /// Whether blocks were found to lead back to earlier ones ([`RangedDataModel::read_in_place`]).
    lead_back: AtomicBool,
    /// The place of each chunk, its sizes and the header of its first block.
    heads: Vec<u8>,
    /// Whether a block without a checksum was decoded ([`RangedDataModel::said_right`]).
    unsaid: AtomicBool,
    state: Mutex<State>,
    /// Told when jobs that were [`State::coming`] are there, or are not to come.
    came: Condvar,
}

impl std::fmt::Debug for RangedDataModel<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RangedDataModel")
            .field("len", &self.len)
            .finish_non_exhaustive()
    }
}

/// Decompressed bytes of a [`RangedDataModel`], in the pieces they were decoded in.
#[derive(Debug)]
pub struct Pieces {
    parts: Vec<(Arc<Vec<u8>>, Range<usize>)>,
    len: usize,
}

impl Pieces {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The bytes `range` of them, one slice after the other; `None`: there are fewer.
    pub fn slices(&self, range: Range<usize>) -> Option<Vec<&[u8]>> {
        if range.start > range.end || range.end > self.len {
            return None;
        }
        let mut out = Vec::new();
        let mut from = 0usize;
        for (bytes, part) in &self.parts {
            let to = from.saturating_add(part.len());
            let (a, b) = (range.start.max(from), range.end.min(to));
            if a < b {
                let piece = bytes.get(part.clone())?;
                out.push(piece.get(a - from..b - from)?);
            }
            from = to;
        }
        Some(out)
    }
}

/// The jobs decoded ahead for some reads ([`RangedDataModel::decode_ahead`]), kept until it is given back.
#[derive(Debug, Default)]
#[must_use]
pub struct Awaited(Vec<usize>);

/// The jobs decoded so far and kept.
#[derive(Default)]
struct State {
    slots: BTreeMap<usize, Slot>,
    /// Jobs that [`RangedDataModel::decode_ahead`] decodes now, the state left to the others.
    coming: BTreeSet<usize>,
    /// Ranges read.
    clock: u64,
    /// Jobs decoded, over the reader's life, and those of them that only matches led to.
    decoded: usize,
    led: usize,
    /// The most bytes of them held at once (tests).
    #[cfg(test)]
    most: usize,
}

/// A decoded job.
struct Slot {
    /// Shared with the [`Pieces`] that hold some of them.
    bytes: Arc<Vec<u8>>,
    /// Its matches not copied yet, in order: the bytes they write are not known.
    pending: Vec<Pending>,
    /// The last range that used it.
    used: u64,
    /// How many [`Awaited`] keep it.
    awaited: u32,
    /// Its blocks hardly compress ([`PLAIN_PART`]).
    plain: bool,
}

impl Slot {
    fn size(&self) -> usize {
        let pending = self.pending.len().saturating_mul(size_of::<Pending>());
        self.bytes.len().saturating_add(pending)
    }
}

/// Per job, which of its bytes are asked for.
type Needs = BTreeMap<usize, Asked>;

/// The bytes of a job that are asked for, a bit for each. A byte written by a match has one source, so following
/// the matches of these alone never asks for more bytes than it started with: noted by stretches of 64, those of a
/// few packed ids led through a whole dictionary of texts.
struct Asked(Vec<u64>);

/// Bits of a word of [`Asked`].
const WORD: usize = u64::BITS as usize;

/// `n` bits set, from the lowest.
fn ones(n: usize) -> u64 {
    match n {
        0 => 0,
        WORD.. => u64::MAX,
        n => (1u64 << n) - 1,
    }
}

impl Asked {
    fn of(len: usize) -> Asked {
        Asked(vec![0; len.div_ceil(WORD)])
    }

    /// Asks for the bytes `mask` says from `at` on.
    #[inline]
    fn ask(&mut self, at: usize, mask: u64) {
        let (word, shift) = (at / WORD, at % WORD);
        if let Some(w) = self.0.get_mut(word) {
            *w |= mask << shift;
        }
        if shift > 0
            && mask >> (WORD - shift) != 0
            && let Some(w) = self.0.get_mut(word + 1)
        {
            *w |= mask >> (WORD - shift);
        }
    }

    /// Asks for the bytes `r`.
    fn ask_all(&mut self, r: Range<usize>) {
        let mut at = r.start;
        while at < r.end {
            let n = (r.end - at).min(WORD - at % WORD);
            self.ask(at, ones(n));
            at = at.saturating_add(n);
        }
    }

    /// Which of the `n` bytes from `at` on are asked for, 64 at most.
    #[inline]
    fn mask(&self, at: usize, n: usize) -> u64 {
        let (word, shift) = (at / WORD, at % WORD);
        let mut bits = self.0.get(word).copied().unwrap_or(0) >> shift;
        if shift > 0 && shift + n > WORD {
            bits |= self.0.get(word + 1).copied().unwrap_or(0) << (WORD - shift);
        }
        bits & ones(n)
    }
}

/// The matches of a job to copy.
enum Found {
    /// Every one: the whole job is asked for.
    All,
    /// These, the last first ([`IN_PART`]).
    These(Vec<u32>),
}

/// Set in the number of a match found when some of the bytes it writes are not asked for: it stays to be copied, for
/// what it read of them may not be known.
const IN_PART: u32 = 1 << 31;

impl<'s> RangedDataModel<'s> {
    /// Reads and checks every block header of the part. An error: it cannot be read, it is not
    /// compressed, or its framing is not one the fast decoder reads.
    pub fn new(source: impl PartSource + 's) -> Result<RangedDataModel<'s>, Error> {
        if source.heads().is_none()
            && let Some(cells) = Cells::of(&source)
        {
            let len = cells.len();
            return Ok(Self::with(Box::new(source), List::Cells(cells), len, Vec::new()));
        }
        let odd = || Error::Framing("not one the fast decoder reads");
        let size = source.size();
        let mut told = Vec::new();
        let (blocks, jobs, len) = {
            let reader = source.reader()?;
            let heads = Heads::of(&source);
            let framing = framing(size, &mut |at, buf| heads.read(&*reader, at, buf))?;
            if framing.layout == Layout::Uncompressed {
                return Err(Error::Framing("the part is not compressed"));
            }
            let mut state = PlanState::default();
            let (mut blocks, mut places) = (PieceBlocks::new(), Vec::new());
            for chunk in framing.chunks {
                state.unit(chunk.session);
                let from = state.out_pos;
                let (mut at, end) = (chunk.payload.start, chunk.payload.end);
                while at < end {
                    let mut head = [0u8; BLOCK_HEADER_SIZE];
                    if end - at < BLOCK_HEADER_SIZE {
                        return Err(odd());
                    }
                    heads.read(&*reader, at, &mut head)?;
                    if at == chunk.payload.start
                        && let Some(place) = at.checked_sub(CHUNK_HEADER_SIZE)
                    {
                        let compressed = u32::try_from(end - at).map_err(|_| odd())?;
                        told.extend(Heads::told_as(
                            place,
                            [chunk.uncompressed_size, compressed],
                            &head,
                        ));
                    }
                    let header = BlockHeader::parse(&head)?;
                    let next = at
                        .checked_add(header.block_size())
                        .filter(|&n| n > at && n <= end);
                    let next = next.ok_or_else(odd)?;
                    let place = state.block(&header, WINDOW_SIZE_LOG2_MAX).ok_or_else(odd)?;
                    places.push((header.original_size as usize, place));
                    blocks.push((at..next, header));
                    at = next;
                }
                if state.out_pos - from != chunk.uncompressed_size as usize {
                    return Err(odd());
                }
            }
            (blocks, jobs_of(places.into_iter(), JOB_BYTES), state.out_pos)
        };
        Ok(Self::with(
            Box::new(source),
            List::All { blocks, jobs },
            len,
            told,
        ))
    }

    fn with(source: Box<dyn PartSource + 's>, list: List, len: usize, heads: Vec<u8>) -> Self {
        RangedDataModel {
            source,
            list,
            len,
            kept: KEPT_BYTES,
            kept_linked: LINKED_BYTES,
            piece: PIECE_BYTES,
            lead_back: AtomicBool::new(false),
            heads,
            unsaid: AtomicBool::new(false),
            state: Mutex::new(State::default()),
            came: Condvar::new(),
        }
    }

    /// Job `j`; `None`: there is none.
    fn job_of(&self, j: usize) -> Option<Job> {
        self.list.job(j, &*self.source)
    }

    /// Size of the decompressed data.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Where the chunks are and how they start, for a source that keeps it ([`PartSource::heads`]); nothing of a part
    /// that says it itself ([`crate::dec_cells`]).
    pub fn heads(&self) -> &[u8] {
        &self.heads
    }

    /// Size of the compressed part.
    pub fn compressed_len(&self) -> usize {
        self.source.size()
    }

    /// All the decompressed bytes, by [`crate::decompress_datamodel`], whose error says what is wrong
    /// with the data.
    pub fn whole(&self) -> Result<Vec<u8>, Error> {
        let size = self.source.size();
        let mut part = zeroed(size).ok_or(Error::LimitExceeded(size))?;
        self.source.reader()?.read(0, &mut part)?;
        crate::decompress_datamodel(&part, self.len)
    }

    /// The decompressed bytes of `range`: those [`crate::decompress_datamodel`] gives there. An
    /// error says that the data is damaged, or needs the reference decoder.
    pub fn read(&self, range: Range<usize>) -> Result<Vec<u8>, Error> {
        if let Some(out) = self.read_in_place(&range)? {
            return Ok(out);
        }
        self.read_by_pieces(range)
    }

    fn read_by_pieces(&self, range: Range<usize>) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        out.try_reserve_exact(range.len())
            .map_err(|_| Error::LimitExceeded(range.len()))?;
        self.list
            .prepare(std::slice::from_ref(&range), true, &*self.source);
        let mut state = self.arrived(self.lock(), &self.jobs_in(&range));
        for from in range.clone().step_by(self.piece.max(1)) {
            let piece = from..from.saturating_add(self.piece.max(1)).min(range.end);
            state.clock = state.clock.wrapping_add(1);
            self.load(&mut state, std::slice::from_ref(&piece))?;
            let last = piece.end >= range.end;
            self.split(piece, |j, _, r| {
                let bytes = state.slots.get(&j).and_then(|s| s.bytes.get(r));
                out.extend_from_slice(bytes.ok_or(Error::Internal("a job not decoded"))?);
                Ok(())
            })?;
            #[cfg(test)]
            {
                let held = state.slots.values().map(Slot::size).sum();
                state.most = state.most.max(held);
            }
            let kept = match last {
                true => self.most_kept(&state),
                false => self.kept.min(BETWEEN_PIECES),
            };
            state.trim(kept);
        }
        Ok(out)
    }

    /// [`RangedDataModel::read`] of a long range of blocks that do not read one another, each decoded where its bytes
    /// go: a dictionary of hundreds of MiB is not held twice, nor do the threads wait for one another at each piece
    /// of it. `None`: a short range, blocks that lead back to others,
    /// or many decoded already.
    fn read_in_place(&self, range: &Range<usize>) -> Result<Option<Vec<u8>>, Error> {
        if range.len() < IN_PLACE_FROM || self.lead_back.load(Ordering::Relaxed) {
            return Ok(None);
        }
        self.list
            .prepare(std::slice::from_ref(range), true, &*self.source);
        // the jobs whole in the range
        let mut jobs: Vec<(usize, Job)> = Vec::new();
        self.split(range.clone(), |j, job, r| {
            if r.len() == job.out_len {
                jobs.push((j, job.clone()));
            }
            Ok(())
        })?;
        let (Some((first, head)), Some((end, last))) = (jobs.first(), jobs.last()) else {
            return Ok(None);
        };
        if jobs.len() < 2 {
            return Ok(None);
        }
        // (blocks decoded ahead for this read are not decoded again, but for one or two of many)
        let these = *first..end.saturating_add(1);
        let state = self.arrived(self.lock(), &these);
        if state.slots.range(these).count().saturating_mul(4) >= jobs.len() {
            return Ok(None);
        }
        drop(state);
        let mut out = zeroed(range.len()).ok_or(Error::LimitExceeded(range.len()))?;
        let (start, end) = (head.out_start, last.out_start.saturating_add(last.out_len));
        let outside = || Error::Internal("a job outside its range");
        let (before, rest) = out
            .split_at_mut_checked(start - range.start)
            .ok_or_else(outside)?;
        let (mut left, after) = rest.split_at_mut_checked(end - start).ok_or_else(outside)?;
        let mut places = Vec::with_capacity(jobs.len());
        for (_, job) in &jobs {
            let (dst, others) = left.split_at_mut_checked(job.out_len).ok_or_else(outside)?;
            places.push(Mutex::new(dst));
            left = others;
        }
        let next = AtomicUsize::new(0);
        let threads = thread_count(0).min(places.len());
        let reader = self.source.reader()?;
        // whether every job a thread took is known once it is decoded
        let work = || -> Result<bool, Error> {
            let mut room = Vec::new();
            loop {
                let (from, to) = share_of(&next, places.len(), threads);
                let Some(some) = places.get(from..to).filter(|s| !s.is_empty()) else {
                    return Ok(true);
                };
                let mut held: Vec<_> = some
                    .iter()
                    .map(|p| p.lock().unwrap_or_else(PoisonError::into_inner))
                    .collect();
                let to_fill = held.iter_mut().map(|dst| &mut ***dst).collect();
                let these = jobs.get(from..to).unwrap_or_default();
                let these: Vec<usize> = these.iter().map(|(j, _)| *j).collect();
                let left = self.decode_into(&these, &*reader, to_fill, &mut room)?;
                if left.iter().any(|(pending, _)| !pending.is_empty()) {
                    // (the others stop too)
                    next.store(places.len(), Ordering::Relaxed);
                    return Ok(false);
                }
            }
        };
        let known = std::thread::scope(|scope| {
            let others: Vec<_> = (1..threads)
                .filter_map(|_| std::thread::Builder::new().spawn_scoped(scope, work).ok())
                .collect();
            let mut known = work()?;
            for h in others {
                known &= h
                    .join()
                    .map_err(|_| Error::Internal("a decoding thread stopped"))??;
            }
            Ok::<_, Error>(known)
        })?;
        let decoded = places.len();
        drop(places);
        if !known {
            self.lead_back.store(true, Ordering::Relaxed);
            return Ok(None);
        }
        let mut state = self.lock();
        state.decoded = state.decoded.saturating_add(decoded);
        drop(state);
        // the ends of the range, parts of a job
        for (dst, at) in [(before, range.start), (after, end)] {
            if !dst.is_empty() {
                dst.copy_from_slice(&self.read_by_pieces(at..at.saturating_add(dst.len()))?);
            }
        }
        Ok(Some(out))
    }

    /// [`RangedDataModel::read`] without a copy of the bytes: they are where they were decoded.
    pub fn pieces(&self, range: Range<usize>) -> Result<Pieces, Error> {
        if range.start > range.end || range.end > self.len {
            return Err(Error::BadArgument("a range outside the decompressed data"));
        }
        let len = range.len();
        self.list
            .prepare(std::slice::from_ref(&range), true, &*self.source);
        let mut state = self.arrived(self.lock(), &self.jobs_in(&range));
        state.clock = state.clock.wrapping_add(1);
        self.load(&mut state, std::slice::from_ref(&range))?;
        let mut parts = Vec::new();
        self.split(range, |j, _, r| {
            let slot = state.slots.get(&j).filter(|s| r.end <= s.bytes.len());
            let slot = slot.ok_or(Error::Internal("a job not decoded"))?;
            parts.push((Arc::clone(&slot.bytes), r));
            Ok(())
        })?;
        let kept = self.most_kept(&state);
        state.trim(kept);
        Ok(Pieces { parts, len })
    }

    /// [`RangedDataModel::read`] of each of `ranges`, short ones: the matches that lead from them to the blocks before
    /// are followed once for all of them. One after the other, each read of a file whose blocks read one another
    /// decodes much the same blocks again, for they are more than are kept.
    pub fn read_each(&self, ranges: &[Range<usize>]) -> Result<Vec<Vec<u8>>, Error> {
        if ranges.iter().any(|r| r.start > r.end || r.end > self.len) {
            return Err(Error::BadArgument("a range outside the decompressed data"));
        }
        let start = ranges.iter().map(|r| r.start).min().unwrap_or(0);
        let end = ranges.iter().map(|r| r.end).max().unwrap_or(0);
        self.list.prepare(ranges, true, &*self.source);
        let mut state = self.arrived(self.lock(), &self.jobs_in(&(start..end)));
        state.clock = state.clock.wrapping_add(1);
        self.load(&mut state, ranges)?;
        let mut out = Vec::with_capacity(ranges.len());
        for range in ranges {
            let mut bytes = Vec::new();
            bytes
                .try_reserve_exact(range.len())
                .map_err(|_| Error::LimitExceeded(range.len()))?;
            self.split(range.clone(), |j, _, r| {
                let of = state.slots.get(&j).and_then(|s| s.bytes.get(r));
                bytes.extend_from_slice(of.ok_or(Error::Internal("a job not decoded"))?);
                Ok(())
            })?;
            out.push(bytes);
        }
        let kept = self.most_kept(&state);
        state.trim(kept);
        Ok(out)
    }

    /// Decodes the blocks `ranges` are in, all at once, for the reads that follow one another
    /// (an error shows when one of them is read). They are kept until [`RangedDataModel::read_ahead`] is given
    /// what this gives. Other reads go on meanwhile, but those of these blocks, which wait for them.
    pub fn decode_ahead(&self, ranges: &[Range<usize>]) -> Awaited {
        self.list.prepare(ranges, true, &*self.source);
        let mut jobs = BTreeSet::new();
        for r in ranges {
            let r = r.start.min(self.len)..r.end.min(self.len);
            let noted = self.split(r, |j, _, _| {
                jobs.insert(j);
                Ok(())
            });
            if noted.is_err() {
                return Awaited(Vec::new());
            }
        }
        let mut state = self.lock();
        let kept = self.most_kept(&state);
        state.trim(kept);
        let clock = state.clock;
        let mut kept = Vec::with_capacity(jobs.len());
        let keep = |state: &mut State, kept: &mut Vec<usize>, j: usize| {
            if let Some(slot) = state.slots.get_mut(&j) {
                slot.awaited = slot.awaited.saturating_add(1);
                slot.used = clock;
                kept.push(j);
            }
        };
        let (mut missing, mut others) = (Vec::new(), Vec::new());
        for j in jobs {
            match (state.slots.contains_key(&j), state.coming.contains(&j)) {
                (true, _) => keep(&mut state, &mut kept, j),
                (_, true) => others.push(j),
                _ => missing.push(j),
            }
        }
        state.coming.extend(&missing);
        drop(state);
        let coming = Coming(self, missing);
        let decoded = self.decode_jobs(&coming.1);
        let mut state = self.lock();
        for (j, slot) in decoded.unwrap_or_default() {
            state.decoded = state.decoded.saturating_add(1);
            state.slots.entry(j).or_insert(slot);
            keep(&mut state, &mut kept, j);
        }
        drop(state);
        drop(coming);
        let mut state = self.lock();
        for j in others {
            state = self.arrived(state, &(j..j.saturating_add(1)));
            keep(&mut state, &mut kept, j);
        }
        Awaited(kept)
    }

    /// Keeps `most` bytes at most of the blocks that others lead back to: for who has little memory for them.
    pub fn keep_at_most(&mut self, most: usize) {
        self.kept_linked = most.clamp(self.kept, LINKED_BYTES);
    }

    /// The bytes of decoded jobs kept for the next range.
    fn most_kept(&self, state: &State) -> usize {
        match state.led > LINKED_FROM {
            true => self.kept_linked.max(self.kept),
            false => self.kept,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The state once none of `jobs` is being decoded by [`RangedDataModel::decode_ahead`].
    fn arrived<'g>(&'g self, state: MutexGuard<'g, State>, jobs: &Range<usize>) -> MutexGuard<'g, State> {
        self.came
            .wait_while(state, |s| s.coming.range(jobs.clone()).next().is_some())
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The jobs that the bytes `range` are in.
    fn jobs_in(&self, range: &Range<usize>) -> Range<usize> {
        let at = |at: usize| self.list.at(at, &*self.source);
        match (at(range.start), at(range.end.saturating_sub(1))) {
            (Some(first), Some(last)) if !range.is_empty() => first..last.saturating_add(1),
            _ => 0..0,
        }
    }

    /// What was decoded ahead is read.
    pub fn read_ahead(&self, awaited: Awaited) {
        let mut state = self.lock();
        for j in awaited.0 {
            if let Some(slot) = state.slots.get_mut(&j) {
                slot.awaited = slot.awaited.saturating_sub(1);
            }
        }
        let kept = self.most_kept(&state);
        state.trim(kept);
    }

    /// Whether every block decoded so far said the checksum of its bytes, and they had it ([`crate::sums`]): what was
    /// read is what was written, wherever else the part may be damaged.
    pub fn said_right(&self) -> bool {
        !self.unsaid.load(Ordering::Acquire)
    }

    /// Bytes of the blocks that `range` is in: what reading it decodes, matches aside.
    pub fn decoded_with(&self, ranges: &[Range<usize>]) -> usize {
        self.list.prepare(ranges, false, &*self.source);
        let mut jobs = BTreeMap::new();
        for r in ranges {
            let r = r.start.min(self.len)..r.end.min(self.len);
            // (a range that cannot be cut is read, and refused, as any other)
            let _ = self.split(r, |j, job, _| {
                jobs.insert(j, job.out_len);
                Ok(())
            });
        }
        jobs.values().sum()
    }

    /// Lets go of the jobs kept for the next range: the reads that follow one another are done. A
    /// read under way, on another thread, keeps them. Where blocks lead back to others, those are kept: the next columns lead to them
    /// too ([`RangedDataModel::held_bytes`], [`RangedDataModel::let_go`]).
    pub fn forget(&self) {
        if let Ok(mut state) = self.state.try_lock() {
            if state.led > LINKED_FROM {
                let kept = self.most_kept(&state);
                state.trim(kept);
                return;
            }
            state.slots.retain(|_, s| s.awaited > 0);
        }
    }

    /// Lets go of every job kept, but those that a read waits for.
    pub fn let_go(&self) {
        if let Ok(mut state) = self.state.try_lock() {
            state.slots.retain(|_, s| s.awaited > 0);
        }
    }

    /// Bytes of the jobs kept; 0 while they are read.
    pub fn held_bytes(&self) -> usize {
        let state = self.state.try_lock();
        state.map_or(0, |s| s.slots.values().map(Slot::size).sum())
    }

    /// Jobs decoded so far, of how many.
    #[doc(hidden)]
    pub fn decoded_jobs(&self) -> (usize, usize) {
        let state = self.lock();
        (state.decoded, self.list.count(&*self.source))
    }

    /// The job that holds byte `at` of the output.
    fn job_at(&self, at: usize) -> Option<(usize, Job)> {
        let j = self.list.at(at, &*self.source)?;
        self.job_of(j).map(|job| (j, job))
    }

    /// Runs `f(job, its bytes)` over the bytes `range` of the output, in order.
    fn split(
        &self,
        range: Range<usize>,
        mut f: impl FnMut(usize, &Job, Range<usize>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut at = range.start;
        while at < range.end {
            let (j, job) = self.job_at(at).ok_or(Error::Internal("job of a byte"))?;
            let from = at.saturating_sub(job.out_start);
            let to = (range.end - job.out_start).min(job.out_len);
            if to <= from {
                return Err(Error::Internal("job of a byte"));
            }
            f(j, &job, from..to)?;
            at = job.out_start.saturating_add(to);
        }
        Ok(())
    }

    /// Makes the bytes `ranges` of the output known.
    fn load(&self, state: &mut State, ranges: &[Range<usize>]) -> Result<(), Error> {
        let mut needs = Needs::new();
        let need = |needs: &mut Needs, range: Range<usize>| {
            self.split(range, |j, job, r| {
                let asked = needs.entry(j).or_insert_with(|| Asked::of(job.out_len));
                asked.ask_all(r);
                Ok(())
            })
        };
        for range in ranges {
            need(&mut needs, range.clone())?;
        }
        // (of several, which are short, no job is looked for that is asked for whole)
        let range = match ranges {
            [one] => one.clone(),
            _ => 0..0,
        };
        // the jobs that are asked for whole, and the bytes they give: what leads there is known already
        let full = |j: usize| {
            let job = self.job_of(j);
            job.is_some_and(|j| {
                range.start <= j.out_start && j.out_start.saturating_add(j.out_len) <= range.end
            })
        };
        let known = match self.job_at(range.start) {
            Some((_, job)) if job.out_start < range.start => job.out_start.saturating_add(job.out_len),
            _ => range.start,
        };
        // the matches to copy, per job
        let mut found: BTreeMap<usize, Found> = BTreeMap::new();
        let mut rounds = 0usize;
        while let Some(j) = needs.last_key_value().map(|(j, _)| *j) {
            if !state.slots.contains_key(&j) {
                // with every other job known to be needed; once matches led from one job to another before
                // it, and to another again, those before them too, on the threads that would wait
                let away = |k: &usize| !state.slots.contains_key(k);
                let mut missing: Vec<usize> = needs.keys().copied().filter(away).collect();
                let first = missing.first().copied().unwrap_or(0);
                let start = self.job_of(first).map_or(0, |job| job.session_start);
                rounds += 1;
                let spare = match rounds > LONG_CHAIN {
                    true => thread_count(0).saturating_sub(missing.len()),
                    false => 0,
                };
                let earlier = std::iter::successors(Some(first), |j| self.list.before(*j, &*self.source));
                let before = earlier.skip(1).take(spare).filter(away);
                let same = |k: &usize| self.job_of(*k).is_some_and(|job| job.session_start == start);
                missing.extend(before.take_while(same));
                self.decode(state, &missing)?;
                if rounds > 1 {
                    state.led = state.led.saturating_add(missing.len());
                }
            }
            let (Some(mut asked), Some(job), Some(slot)) =
                (needs.remove(&j), self.job_of(j), state.slots.get_mut(&j))
            else {
                return Err(Error::Internal("a job not decoded"));
            };
            slot.used = state.clock;
            let mut matches = Vec::new();
            // the job before that the last match led to: most lead to the same one
            let mut before: Option<(usize, Range<usize>, Asked)> = None;
            // asks for the bytes `mask` says from `from` on, of the output
            let mut ask = |needs: &mut Needs, own: &mut Asked, from: usize, mask: u64| -> Result<(), Error> {
                let to = from.saturating_add(WORD - mask.leading_zeros() as usize);
                if from >= job.out_start {
                    own.ask(from - job.out_start, mask);
                    return Ok(());
                }
                if let Some((_, b, asked)) = &mut before
                    && b.start <= from
                    && to <= b.end
                {
                    asked.ask(from - b.start, mask);
                    return Ok(());
                }
                if let Some((k, _, asked)) = before.take() {
                    needs.insert(k, asked);
                }
                // (in two jobs, maybe)
                for bit in (0..WORD).filter(|bit| mask >> bit & 1 == 1) {
                    let at = from.saturating_add(bit);
                    match at.checked_sub(job.out_start) {
                        Some(at) => own.ask(at, 1),
                        None => need(needs, at..at.saturating_add(1))?,
                    }
                }
                let (k, job) = self.job_at(from).ok_or(Error::Internal("job of a byte"))?;
                let bytes = job.out_start..job.out_start.saturating_add(job.out_len);
                before = needs.remove(&k).map(|asked| (k, bytes, asked));
                Ok(())
            };
            let whole = full(j);
            for (i, p) in slot.pending.iter().enumerate().rev() {
                // (a match of a job asked for whole that reads another such job, or its own)
                if whole
                    && (job.out_start.saturating_add(p.at as usize)).saturating_sub(p.back as usize) >= known
                {
                    continue;
                }
                let (at, back, len) = (p.at as usize, p.back as usize, p.len as usize);
                let from = (job.out_start.saturating_add(at)).checked_sub(back);
                let source = || from.ok_or(Error::Internal("match before the data"));
                let (mut any, mut all) = (false, true);
                // (from the end: a match longer than its distance reads what it wrote)
                let mut end = len;
                while end > 0 {
                    let start = end.saturating_sub(WORD.min(back.max(1)));
                    let n = end - start;
                    let mask = asked.mask(at.saturating_add(start), n);
                    all &= mask == ones(n);
                    if mask != 0 {
                        any = true;
                        ask(&mut needs, &mut asked, source()?.saturating_add(start), mask)?;
                    }
                    end = start;
                }
                if any && !whole {
                    // (a job has fewer matches than bytes, which 31 bits count)
                    let i = u32::try_from(i).ok().filter(|i| i & IN_PART == 0);
                    let i = i.ok_or(Error::Internal("too many matches"))?;
                    matches.push(if all { i } else { i | IN_PART });
                }
            }
            if let Some((k, _, asked)) = before {
                needs.insert(k, asked);
            }
            if whole {
                found.insert(j, Found::All);
            } else if !matches.is_empty() {
                found.insert(j, Found::These(matches));
            }
        }
        for (j, matches) in &found {
            self.replay(state, *j, matches)?;
        }
        Ok(())
    }

    /// Copies the matches `matches` (the last first) that job `j` recorded, the bytes they read known, or those asked
    /// for of a match [`IN_PART`].
    fn replay(&self, state: &mut State, j: usize, matches: &Found) -> Result<(), Error> {
        let start = self.job_of(j).map_or(0, |job| job.out_start);
        let mut slot = state
            .slots
            .remove(&j)
            .ok_or(Error::Internal("a job not decoded"))?;
        let bytes = Arc::make_mut(&mut slot.bytes);
        // the job before that was read last, and where it starts
        let mut before: Option<(usize, &Slot)> = None;
        let every = match matches {
            Found::All => slot.pending.len(),
            Found::These(these) => these.len(),
        };
        for n in 0..every {
            let i = match matches {
                Found::All => n,
                Found::These(these) => {
                    let i = these.get(every - 1 - n).copied();
                    i.ok_or(Error::Internal("a match not recorded"))? as usize
                }
            };
            let in_part = matches!(matches, Found::These(_)) && i & IN_PART as usize != 0;
            let i = if in_part { i & !(IN_PART as usize) } else { i };
            let p = slot
                .pending
                .get(i)
                .ok_or(Error::Internal("a match not recorded"))?;
            let (mut at, back, mut len) = (p.at as usize, p.back as usize, p.len as usize);
            // what the jobs before wrote, then what this one did
            while len > 0 && back > at {
                let from = (start.saturating_add(at))
                    .checked_sub(back)
                    .ok_or(Error::Internal("match before the data"))?;
                let held = before.filter(|(s, b)| *s <= from && from - s < b.bytes.len());
                let (from_job, earlier) = match held {
                    Some(b) => b,
                    None => {
                        let (k, job) = self.job_at(from).ok_or(Error::Internal("job of a byte"))?;
                        let Some(slot) = state.slots.get(&k) else {
                            if !in_part {
                                return Err(Error::Internal("a job not decoded"));
                            }
                            // (nobody asks for what the match reads there)
                            let end = job.out_start.saturating_add(job.out_len);
                            let n = len.min(back - at).min(end.saturating_sub(from)).max(1);
                            (at, len) = (at.saturating_add(n), len.saturating_sub(n));
                            continue;
                        };
                        (job.out_start, slot)
                    }
                };
                before = Some((from_job, earlier));
                let source = earlier.bytes.get(from - from_job..).unwrap_or_default();
                let n = len.min(back - at).min(source.len());
                let (Some(source), Some(dst)) = (
                    source.get(..n).filter(|s| !s.is_empty()),
                    bytes.get_mut(at..at.saturating_add(n)),
                ) else {
                    return Err(Error::Internal("match copy range"));
                };
                dst.copy_from_slice(source);
                (at, len) = (at.saturating_add(n), len.saturating_sub(n));
            }
            if len > 0 {
                copy_local(bytes, at.saturating_sub(back), at, len, false)?;
            }
        }
        match matches {
            Found::All => slot.pending = Vec::new(),
            Found::These(these) => {
                let whole = these.iter().rev().copied().filter(|i| i & IN_PART == 0);
                let mut done = whole.peekable();
                let mut i = 0u32;
                slot.pending.retain(|_| {
                    let copied = done.next_if_eq(&i).is_some();
                    i = i.saturating_add(1);
                    !copied
                });
            }
        }
        state.slots.insert(j, slot);
        Ok(())
    }

    /// Job `j`'s blocks as the decoder takes them, their bytes read into `part`, and the job
    /// renumbered over them.
    fn job<'p>(
        &self,
        j: usize,
        reader: &dyn PartReader,
        part: &'p mut Vec<u8>,
    ) -> Result<(Vec<BlockRef<'p>>, Job), Error> {
        let missing = || Error::Internal("job blocks");
        let job = self.job_of(j).ok_or_else(missing)?;
        let blocks = self.list.blocks(j, &job, &*self.source).ok_or_else(missing)?;
        let from = blocks.first().map_or(0, |(r, _)| r.start);
        let size = blocks.last().map_or(0, |(r, _)| r.end).saturating_sub(from);
        // (the bytes of the job before are written over)
        if let Some(more) = size.checked_sub(part.len()) {
            part.try_reserve(more).map_err(|_| Error::LimitExceeded(size))?;
            part.resize(size, 0);
        }
        let part = part.get_mut(..size).ok_or_else(missing)?;
        reader.read(from, part)?;
        let part = &*part;
        let one = |(r, header): &(Range<usize>, BlockHeader)| {
            let bytes = part.get(r.start.checked_sub(from)?..r.end.checked_sub(from)?)?;
            // the header checked when the part was opened
            (BlockHeader::parse(bytes).ok()? == *header).then_some(BlockRef {
                bytes,
                header: *header,
            })
        };
        let blocks: Option<Vec<BlockRef<'p>>> = blocks.iter().map(one).collect();
        let blocks = blocks.ok_or(Error::Framing("a block changed since the part was opened"))?;
        let local = Job {
            blocks: 0..blocks.len(),
            ..job
        };
        Ok((blocks, local))
    }

    /// Decodes `jobs` side by side, their history unknown, into `outs`: the matches each left, and whether its
    /// blocks hardly compress.
    fn decode_into(
        &self,
        jobs: &[usize],
        reader: &dyn PartReader,
        mut outs: Vec<&mut [u8]>,
        room: &mut Vec<Room>,
    ) -> Result<Vec<(Vec<Pending>, bool)>, Error> {
        room.resize_with(jobs.len().max(room.len()), Room::default);
        let mut read = Vec::with_capacity(jobs.len());
        let mut left = Vec::with_capacity(jobs.len());
        let mut scratches = Vec::with_capacity(jobs.len());
        for (j, room) in jobs.iter().zip(room) {
            let (blocks, job) = self.job(*j, reader, &mut room.part)?;
            left.push((Vec::new(), blocks.iter().all(|b| mostly_literals(&b.header))));
            read.push((blocks, job));
            scratches.push(&mut room.scratch);
        }
        let beside = read.iter().zip(&mut outs).zip(&mut left).zip(scratches);
        let beside = beside.map(|((((blocks, job), dst), (pending, _)), scratch)| Beside {
            blocks,
            job,
            dst,
            pending,
            scratch,
        });
        decode_beside(beside.collect())?;
        for (((blocks, _), out), (pending, _)) in read.iter().zip(&outs).zip(&left) {
            self.check_sums(blocks, out, !pending.is_empty())?;
        }
        Ok(left)
    }

    /// Compares the bytes `out` of `blocks` with the checksums these say; `later`: some of them are not known yet.
    fn check_sums(&self, blocks: &[BlockRef<'_>], out: &[u8], later: bool) -> Result<(), Error> {
        let mut rest = out;
        for block in blocks {
            let len = (block.header.original_size as usize).min(rest.len());
            let (bytes, after) = rest.split_at_checked(len).ok_or(Error::Internal("job size"))?;
            rest = after;
            match sums::of_block(block).filter(|_| !later) {
                Some(sum) if sum == sums::of(bytes) => {}
                Some(_) => return Err(Error::CorruptedData("a block has not the checksum it says")),
                None => self.unsaid.store(true, Ordering::Release),
            }
        }
        Ok(())
    }

    /// Decodes `jobs`, their history unknown, into `state`.
    fn decode(&self, state: &mut State, jobs: &[usize]) -> Result<(), Error> {
        for (j, slot) in self.decode_jobs(jobs)? {
            state.slots.insert(j, slot);
            state.decoded = state.decoded.saturating_add(1);
        }
        Ok(())
    }

    /// `jobs` decoded, their history unknown, on as many threads as there are.
    fn decode_jobs(&self, jobs: &[usize]) -> Result<Vec<(usize, Slot)>, Error> {
        if jobs.is_empty() {
            return Ok(Vec::new());
        }
        // (those that take the longest first, for the threads to end together: a block that takes as much room as its
        // bytes is read in a quarter of the time of another)
        let quick = |j: &usize| {
            let job = self.job_of(*j);
            let blocks = job.and_then(|job| self.list.blocks(*j, &job, &*self.source));
            let blocks = blocks.unwrap_or_default();
            blocks
                .iter()
                .all(|(_, h)| h.block_size() >= h.original_size as usize)
        };
        let mut jobs = jobs.to_vec();
        jobs.sort_by_cached_key(quick);
        let threads = thread_count(0).min(jobs.len());
        let next = AtomicUsize::new(0);
        let reader = self.source.reader()?;
        // `some` jobs side by side on one thread
        let decode_some = |some: &[usize], room: &mut Vec<Room>| -> Result<Vec<Slot>, Error> {
            let mut outs = Vec::with_capacity(some.len());
            for j in some {
                let size = self.job_of(*j).map_or(0, |job| job.out_len);
                outs.push(zeroed(size).ok_or(Error::LimitExceeded(size))?);
            }
            let to_fill = outs.iter_mut().map(Vec::as_mut_slice).collect();
            let left = self.decode_into(some, &*reader, to_fill, room)?;
            let slot = |(bytes, (pending, plain))| Slot {
                bytes: Arc::new(bytes),
                pending,
                used: 0,
                awaited: 0,
                plain,
            };
            Ok(outs.into_iter().zip(left).map(slot).collect())
        };
        let work = || {
            let mut room: Vec<Room> = Vec::new();
            let mut done = Vec::new();
            loop {
                let (from, to) = share_of(&next, jobs.len(), threads);
                let Some(some) = jobs.get(from..to).filter(|s| !s.is_empty()) else {
                    return done;
                };
                done.push((some, decode_some(some, &mut room)));
            }
        };
        let done = std::thread::scope(|scope| {
            let others: Vec<_> = (1..threads)
                .filter_map(|_| std::thread::Builder::new().spawn_scoped(scope, work).ok())
                .collect();
            let mut done = work();
            for h in others {
                done.extend(
                    h.join()
                        .map_err(|_| Error::Internal("a decoding thread stopped"))?,
                );
            }
            Ok::<_, Error>(done)
        })?;
        let mut decoded = Vec::with_capacity(jobs.len());
        for (some, slots) in done {
            decoded.extend(some.iter().copied().zip(slots?));
        }
        Ok(decoded)
    }
}

/// The jobs [`State::coming`] from a call: they are no more when it ends, however it does.
struct Coming<'d, 's>(&'d RangedDataModel<'s>, Vec<usize>);

impl Drop for Coming<'_, '_> {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        for j in &self.1 {
            state.coming.remove(j);
        }
        drop(state);
        self.0.came.notify_all();
    }
}

/// The next jobs of `n` for a thread to decode side by side, from the first nobody took: as many as leave the other
/// threads theirs.
fn share_of(next: &AtomicUsize, n: usize, threads: usize) -> (usize, usize) {
    let left = n.saturating_sub(next.load(Ordering::Relaxed));
    let some = left.div_ceil(threads.max(1)).clamp(1, SIDE_BY_SIDE);
    let from = next.fetch_add(some, Ordering::Relaxed);
    (from, from.saturating_add(some).min(n))
}

/// What a thread decodes one job with.
#[derive(Default)]
struct Room {
    scratch: Scratch,
    /// The job's compressed bytes.
    part: Vec<u8>,
}

impl State {
    /// Drops the jobs used the longest ago past `kept` bytes, those that hardly compress first and past a
    /// part of it.
    fn trim(&mut self, kept: usize) {
        for (plain, most) in [(true, kept / PLAIN_PART), (false, kept)] {
            let counts = |s: &Slot| s.plain || !plain;
            let mut size: usize = self.slots.values().filter(|s| counts(s)).map(Slot::size).sum();
            while size > most {
                let free = |s: &Slot| s.awaited == 0 && counts(s);
                let read = self.slots.iter().filter(|(_, s)| free(s));
                let oldest = read.min_by_key(|(_, s)| s.used).map(|(j, _)| *j);
                let Some(slot) = oldest.and_then(|j| self.slots.remove(&j)) else {
                    break;
                };
                size = size.saturating_sub(slot.size());
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::{CompressionMode, FramingPlan, decompress_datamodel};

    fn splitmix(x: &mut u64) -> u64 {
        *x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = *x;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// `n` bytes made of stretches that do not compress, texts repeated near and far, and runs.
    fn mixed(n: usize, seed: u64) -> Vec<u8> {
        let mut r = seed;
        let mut out: Vec<u8> = Vec::with_capacity(n + 70_000);
        while out.len() < n {
            let len = 1 + splitmix(&mut r) as usize % 60_000;
            match splitmix(&mut r) % 5 {
                0 => out.extend((0..len).map(|_| splitmix(&mut r) as u8)),
                1 => out.extend((0..len).map(|i| b"Produit 0123456789;"[i % 19])),
                2 => out.extend(std::iter::repeat_n(splitmix(&mut r) as u8, len)),
                _ if out.is_empty() => {}
                _ => {
                    let back = 1 + splitmix(&mut r) as usize % out.len();
                    let from = out.len() - back;
                    let again: Vec<u8> = out[from..].iter().copied().take(len).collect();
                    out.extend(again);
                }
            }
        }
        out.truncate(n);
        out
    }

    /// The chunks compressed on their own say the checksum of their bytes: whatever bit of a part is changed, a range
    /// gives an error or the bytes that were written. Without the checksums most of these changes give other bytes.
    #[test]
    fn a_changed_bit_never_gives_other_bytes() {
        let (mut r, mut refused) = (7u64, 0);
        // (texts, and a long stretch that does not compress)
        let mut input = mixed(1_500_000, 5);
        input.extend((0..2_700_000).map(|_| splitmix(&mut r) as u8));
        let whole = crate::compress_datamodel(&input, None).unwrap();
        let sound = RangedDataModel::new(&whole[..]).unwrap();
        assert!(sound.read(0..input.len()).unwrap() == input);
        assert!(sound.said_right());
        for _ in 0..40 {
            let mut other = whole.clone();
            let at = splitmix(&mut r) as usize % whole.len();
            other[at] ^= 1 << (splitmix(&mut r) % 8);
            let Ok(ranged) = RangedDataModel::new(&other[..]) else {
                continue;
            };
            for from in (0..input.len()).step_by(700_001) {
                let to = (from + 700_001).min(input.len());
                match ranged.read(from..to) {
                    Ok(bytes) => assert!(bytes == input[from..to], "byte {at}, {from}..{to}"),
                    Err(_) => refused += 1,
                }
            }
        }
        assert!(refused > 20, "{refused}");
        // the blocks of other writers say nothing
        for mode in [CompressionMode::Exact, CompressionMode::Balanced] {
            let other = part(&input[..300_000], mode, 1 << 20);
            let ranged = RangedDataModel::new(&other[..]).unwrap();
            ranged.read(0..10).unwrap();
            assert!(!ranged.said_right());
        }
    }

    /// Blocks written in codewords of eight bits decode to their bytes by both decoders, wherever their bits start.
    #[test]
    fn even_literals_are_read_by_both_decoders() {
        for seed in 0..8u64 {
            let mut r = seed;
            let n = (64 << 10) + splitmix(&mut r) as usize % 900_000;
            let input: Vec<u8> = (0..n).map(|_| splitmix(&mut r) as u8).collect();
            let part = crate::compress_datamodel(&input, None).unwrap();
            assert!(part.len() < n + n / 1000 + 500);
            assert!(crate::decompress_datamodel_reference(&part, n).unwrap() == input);
            assert!(crate::decompress_datamodel(&part, n).unwrap() == input);
            assert!(crate::datamodel::decodes_on_fast_path(&part));
        }
    }

    fn part(input: &[u8], mode: CompressionMode, chunk_size: usize) -> Vec<u8> {
        let plan = FramingPlan {
            mode,
            chunk_size,
            ..FramingPlan::new(None)
        };
        crate::datamodel::compress_with_plan(input, &plan).unwrap()
    }

    #[test]
    fn ranges_are_those_of_the_whole() {
        let mut r = 7u64;
        // (small chunks: more jobs than one, matches that go back through several)
        for (case, (mode, chunk)) in [
            (CompressionMode::Fast, 2 << 20),
            (CompressionMode::Exact, 2 << 20),
            (CompressionMode::Exact, 100_000),
            (CompressionMode::Balanced, 300_000),
            (CompressionMode::Fast, 200_000),
        ]
        .into_iter()
        .enumerate()
        {
            let input = mixed(5_000_000 + case * 377_777, case as u64 + 1);
            let part = part(&input, mode, chunk);
            assert_eq!(decompress_datamodel(&part, input.len()).unwrap(), input);
            let mut ranged = RangedDataModel::new(part.clone()).unwrap();
            // (jobs dropped between two reads, some of their matches copied)
            ranged.kept = [KEPT_BYTES, 1 << 20][case % 2];
            ranged.piece = [PIECE_BYTES, 300_000, 70_001][case % 3];
            assert_eq!((ranged.len(), ranged.compressed_len()), (input.len(), part.len()));
            for _ in 0..40 {
                let from = splitmix(&mut r) as usize % (input.len() + 1);
                let most = [40, 5_000, 900_000, 4_000_000][splitmix(&mut r) as usize % 4];
                let to = (from + splitmix(&mut r) as usize % most).min(input.len());
                assert!(
                    ranged.read(from..to).unwrap() == input[from..to],
                    "{mode:?} {from}..{to}"
                );
                let pieces = ranged.pieces(from..to).unwrap();
                let (a, b) = ((to - from) / 3, (to - from) / 2);
                assert!(pieces.slices(a..b).unwrap().concat() == input[from + a..from + b]);
                assert!(pieces.slices(b..to - from + 1).is_none());
            }
            assert!(ranged.read(0..input.len()).unwrap() == input, "{mode:?}");
            assert!(ranged.whole().unwrap() == input, "{mode:?}");
            assert!(ranged.read(5..input.len() + 1).is_err());
        }
    }

    #[test]
    fn a_range_decodes_the_blocks_it_needs() {
        let mut r = 3u64;
        let input: Vec<u8> = (0..12_000_000).map(|_| splitmix(&mut r) as u8 & 0x7F).collect();
        let ranged = RangedDataModel::new(part(&input, CompressionMode::Fast, 2 << 20)).unwrap();
        let at = 6_000_000..7_000_000;
        assert!(ranged.read(at.clone()).unwrap() == input[at.clone()]);
        let (decoded, jobs) = ranged.decoded_jobs();
        assert!(decoded * 2 < jobs, "{decoded} jobs of {jobs}");
        // kept for the next range
        assert!(ranged.read(at.start + 10..at.end - 10).unwrap() == input[at.start + 10..at.end - 10]);
        assert_eq!(ranged.decoded_jobs().0, decoded);
    }

    /// A column stored after a dictionary of texts copies a few of its bytes from there: they are followed back
    /// one by one, not with those around them, which led through the whole dictionary.
    #[test]
    fn a_few_bytes_do_not_lead_through_a_dictionary() {
        let mut r = 21u64;
        let words = [
            "Scène", "de", "la", "capture", "du", "matin", "au", "bord", "rivière", "n°",
        ];
        let mut input: Vec<u8> = Vec::new();
        while input.len() < 16_000_000 {
            for _ in 0..4 {
                input.extend(words[splitmix(&mut r) as usize % words.len()].bytes());
                input.push(b' ');
            }
            input.extend(format!("{:07}/", splitmix(&mut r) % 10_000_000).bytes());
        }
        let end = input.len();
        // (packed ids, five digits of a text among them now and then)
        let digits: Vec<Vec<u8>> = (0..100)
            .map(|_| {
                let from = end - 1 - splitmix(&mut r) as usize % 50_000;
                let slash = (from..end).find(|&i| input[i] == b'/').unwrap_or(end - 1);
                input[slash - 7..slash - 2].to_vec()
            })
            .collect();
        for d in digits {
            input.extend((0..900).map(|_| splitmix(&mut r) as u8));
            input.extend(d);
        }
        input.extend((0..3_000_000).map(|_| splitmix(&mut r) as u8));
        // (the shallow search that finds few matches, over chunks that reach back)
        let mut plan = FramingPlan::new(None).with_mode(CompressionMode::Balanced);
        (plan.chunk_size, plan.params.lookup_depth) = (512 << 10, 1);
        let part = crate::datamodel::compress_with_plan(&input, &plan).unwrap();
        let ranged = RangedDataModel::new(part).unwrap();
        assert!(ranged.read(end..input.len()).unwrap() == input[end..]);
        let (decoded, jobs) = ranged.decoded_jobs();
        assert!(decoded * 2 < jobs, "{decoded} jobs of {jobs}");
        // the bytes copied in part are copied whole when they are asked for
        assert!(ranged.read(end - 90_000..end).unwrap() == input[end - 90_000..end]);
        assert!(ranged.read(0..input.len()).unwrap() == input);
    }

    /// Short ranges far apart, in blocks that read one another, are read together: the same bytes as one after the other,
    /// each block decoded once though few are kept.
    #[test]
    fn short_ranges_read_together_decode_each_block_once() {
        let mut r = 25u64;
        let input = mixed(9_000_000, 25);
        let part = part(&input, CompressionMode::Exact, 300_000);
        let mut ranged = RangedDataModel::new(part).unwrap();
        ranged.kept = 1 << 20;
        let mut ranges: Vec<Range<usize>> = (0..200)
            .map(|_| {
                let from = splitmix(&mut r) as usize % (input.len() - 100);
                from..from + splitmix(&mut r) as usize % 100
            })
            .collect();
        ranges.push(0..0);
        let read = ranged.read_each(&ranges).unwrap();
        for (range, bytes) in ranges.iter().zip(&read) {
            assert!(*bytes == input[range.clone()], "{range:?}");
        }
        assert_eq!(read.len(), ranges.len());
        let (decoded, jobs) = ranged.decoded_jobs();
        assert!(decoded <= jobs, "{decoded} jobs decoded of {jobs}");
        assert!(ranged.read_each(&[]).unwrap().is_empty());
        ranges.push(5..input.len() + 1);
        assert!(ranged.read_each(&ranges).is_err());
    }

    /// Columns whose blocks read those of the columns before them lead to the same ones, which are kept from one column to the next: they
    /// were decoded again for each (G852).
    #[test]
    fn blocks_that_columns_lead_back_to_are_decoded_once_for_all_of_them() {
        let mut r = 31u64;
        // (stretches of one text, each row of a column a few of them: matches go back a long way)
        let words: Vec<Vec<u8>> = (0..40_000)
            .map(|_| (0..90).map(|_| splitmix(&mut r) as u8).collect())
            .collect();
        let mut input: Vec<u8> = Vec::new();
        while input.len() < 24_000_000 {
            input.extend(&words[splitmix(&mut r) as usize % words.len()]);
        }
        let part = part(&input, CompressionMode::Exact, 300_000);
        let decoded = |most: usize| {
            let mut ranged = RangedDataModel::new(part.clone()).unwrap();
            (ranged.kept, ranged.kept_linked) = (1 << 20, 1 << 20);
            ranged.keep_at_most(most);
            for from in (8_000_000..24_000_000).step_by(2_000_000) {
                let column = from..from + 1_500_000;
                assert!(ranged.read(column.clone()).unwrap() == input[column]);
            }
            ranged.decoded_jobs()
        };
        let ((few, jobs), (many, _)) = (decoded(0), decoded(usize::MAX));
        println!("{few} decoded of {jobs}, {many} with more kept");
        assert!(many <= jobs * 5 / 4, "{many} decoded of {jobs}");
        assert!(few > many * 3 / 2, "{few} decoded, {many} with more kept");
    }

    /// The chunks of the default mode do not read one another: texts in the last of many are read from theirs alone.
    #[test]
    fn a_chunk_is_read_without_those_before_it() {
        let mut r = 13u64;
        let texts = (0..700_000).map(|_| format!("Client {:06};", splitmix(&mut r) % 900_000));
        let input: Vec<u8> = texts.collect::<String>().into_bytes();
        let ranged = RangedDataModel::new(part(&input, CompressionMode::Fast, 2 << 20)).unwrap();
        let last = input.len() / (2 << 20) * (2 << 20);
        assert!(ranged.read(last..input.len()).unwrap() == input[last..]);
        assert_eq!(ranged.decoded_jobs().0, 1);
    }

    /// A long range of blocks that do not read one another is decoded where its bytes go, whatever its ends; one block
    /// that does, among others, and the range is read as the others are.
    #[test]
    fn a_long_range_in_place_is_that_of_the_whole() {
        let input = mixed(9_000_000, 31);
        let alone = part(&input, CompressionMode::Fast, 1 << 20);
        let primed = part(&input, CompressionMode::Balanced, 256 << 10);
        let mut r = 17u64;
        for (part, in_place) in [(alone, true), (primed, false)] {
            let ranged = RangedDataModel::new(part).unwrap();
            for _ in 0..12 {
                let from = splitmix(&mut r) as usize % 3_000_000;
                let to = input.len() - splitmix(&mut r) as usize % 3_000_000;
                ranged.forget();
                let read = ranged.read_in_place(&(from..to)).unwrap();
                assert_eq!(read.is_some(), in_place);
                assert!(read.is_none_or(|bytes| bytes == input[from..to]), "{from}..{to}");
                assert!(ranged.read(from..to).unwrap() == input[from..to], "{from}..{to}");
            }
            assert_eq!(ranged.lead_back.load(Ordering::Relaxed), !in_place);
        }
    }

    /// The bytes asked for by a mask are those of a list of them, across the words and at the ends.
    #[test]
    fn the_bytes_asked_for_are_those_noted() {
        let mut r = 4u64;
        for _ in 0..200 {
            let len = 1 + splitmix(&mut r) as usize % 400;
            let (mut asked, mut list) = (Asked::of(len), vec![false; len]);
            for _ in 0..4 {
                let from = splitmix(&mut r) as usize % len;
                let n = 1 + splitmix(&mut r) as usize % (len - from);
                if splitmix(&mut r).is_multiple_of(3) {
                    asked.ask_all(from..from + n);
                    list[from..from + n].fill(true);
                } else {
                    let mask = splitmix(&mut r) & splitmix(&mut r) & ones(n.min(WORD));
                    asked.ask(from, mask);
                    (0..n.min(WORD))
                        .filter(|b| mask >> b & 1 == 1)
                        .for_each(|b| list[from + b] = true);
                }
            }
            for from in 0..len {
                let n = (len - from).min(1 + splitmix(&mut r) as usize % WORD);
                let bits = (0..n).map(|b| u64::from(list[from + b]) << b).sum::<u64>();
                assert_eq!(asked.mask(from, n), bits);
            }
        }
    }

    /// A range far longer than a piece is decoded once, a few pieces of it held at a time.
    #[test]
    fn a_long_range_is_not_held_beside_its_bytes() {
        let mut r = 9u64;
        let texts = (0..700_000).map(|_| format!("Client {:06};", splitmix(&mut r) % 900_000));
        let input: Vec<u8> = texts.collect::<String>().into_bytes();
        let mut ranged = RangedDataModel::new(part(&input, CompressionMode::Balanced, 256 << 10)).unwrap();
        (ranged.piece, ranged.kept) = (1 << 20, 2 << 20);
        assert!(ranged.read(0..input.len()).unwrap() == input);
        let (decoded, jobs) = ranged.decoded_jobs();
        assert!(decoded <= jobs + jobs / 8, "{decoded} jobs decoded of {jobs}");
        let whole = RangedDataModel::new(part(&input, CompressionMode::Balanced, 256 << 10)).unwrap();
        assert!(whole.read(0..input.len()).unwrap() == input);
        let most = |m: &RangedDataModel<'_>| m.state.lock().unwrap().most;
        assert!(
            most(&ranged) * 3 < most(&whole),
            "{} {}",
            most(&ranged),
            most(&whole)
        );
        ranged.forget();
        assert_eq!(ranged.state.lock().unwrap().slots.len(), 0);
    }

    /// Blocks of literals only, of literals with a few matches between them, of codewords of every
    /// length, and the short ones of the end, decoded beside one another.
    #[test]
    fn blocks_decoded_side_by_side_are_the_blocks() {
        for (size, seed) in [(900_000, 1u64), (2_500_003, 2), (4_000_000, 3), (5_300_001, 4)] {
            let mut r = seed;
            let mut input: Vec<u8> = Vec::new();
            while input.len() < size {
                let kind = splitmix(&mut r) % 4;
                let len = 40_000 + splitmix(&mut r) as usize % 400_000;
                match kind {
                    0 => input.extend((0..len).map(|_| splitmix(&mut r) as u8)),
                    1 => input.extend((0..len).map(|_| splitmix(&mut r) as u8 & 0x7F)),
                    // (half of the bytes are 0, a quarter 1...: codewords from 1 bit to the longest)
                    2 => input.extend((0..len).map(|i| match i % 3 {
                        0 => splitmix(&mut r).trailing_zeros() as u8,
                        _ => splitmix(&mut r) as u8,
                    })),
                    _ if input.len() < 100 => {}
                    _ => {
                        for _ in 0..len / 3_000 {
                            let from = splitmix(&mut r) as usize % (input.len() - 50);
                            let again = input[from..from + 5 + splitmix(&mut r) as usize % 40].to_vec();
                            input.extend(again);
                            input.extend((0..2_900).map(|_| splitmix(&mut r) as u8));
                        }
                    }
                }
            }
            for chunk in [2 << 20, 300_000, 70_001] {
                for mode in [CompressionMode::Fast, CompressionMode::Balanced] {
                    let ranged = RangedDataModel::new(part(&input, mode, chunk)).unwrap();
                    assert!(ranged.read(0..input.len()).unwrap() == input, "{size} by {chunk}");
                }
            }
        }
    }

    /// A column's files are decoded together, then read one by one: once each, whatever is kept.
    #[test]
    fn blocks_decoded_ahead_wait_to_be_read() {
        let mut r = 5u64;
        let input: Vec<u8> = (0..12_000_000).map(|_| splitmix(&mut r) as u8 & 0x7F).collect();
        let mut ranged = RangedDataModel::new(part(&input, CompressionMode::Fast, 2 << 20)).unwrap();
        ranged.kept = 0;
        let (file, end) = (1_000_000..9_000_000, 9_000_000..9_000_100);
        let ahead = ranged.decode_ahead(&[file.clone(), end.clone()]);
        let (decoded, _) = ranged.decoded_jobs();
        assert!(decoded > 2);
        assert!(ranged.read(10_500_000..10_500_010).unwrap() == input[10_500_000..10_500_010]);
        assert!(ranged.read(file.clone()).unwrap() == input[file]);
        let (all, _) = ranged.decoded_jobs();
        assert!(all <= decoded + 2, "{decoded} jobs ahead, {all} in all");
        ranged.read_ahead(ahead);
        assert_eq!(ranged.state.lock().unwrap().slots.len(), 0, "read, then dropped");
    }

    /// Blocks asked for while another thread decodes them ahead are waited for, by a read and by who decodes ahead too:
    /// each is decoded once, and what is read is right.
    #[test]
    fn blocks_being_decoded_ahead_are_waited_for() {
        let mut r = 8u64;
        let input: Vec<u8> = (0..12_000_000).map(|_| splitmix(&mut r) as u8 & 0x7F).collect();
        let bytes = part(&input, CompressionMode::Fast, 2 << 20);
        let file = 1_000_000..11_000_000;
        for round in 0..4 {
            let ranged = RangedDataModel::new(bytes.clone()).unwrap();
            let (_, jobs) = ranged.decoded_jobs();
            // (each starts once the first has said what it decodes)
            let started = || {
                while ranged.lock().coming.is_empty() && ranged.lock().slots.is_empty() {
                    std::thread::yield_now();
                }
            };
            std::thread::scope(|s| {
                s.spawn(|| ranged.read_ahead(ranged.decode_ahead(std::slice::from_ref(&file))));
                for from in (0..8).map(|i| 1_000_000 + i * 1_200_000) {
                    let (ranged, input) = (&ranged, &input);
                    s.spawn(move || {
                        started();
                        let some = from..from + 900_000;
                        match (from / 1_200_000 + round) % 2 {
                            0 => assert!(ranged.pieces(some.clone()).unwrap().slices(0..9).is_some()),
                            _ => ranged.read_ahead(ranged.decode_ahead(std::slice::from_ref(&some))),
                        }
                        assert!(ranged.read(some.clone()).unwrap() == input[some]);
                    });
                }
            });
            assert!(ranged.decoded_jobs().0 <= jobs, "{:?}", ranged.decoded_jobs());
            assert!(ranged.lock().coming.is_empty());
        }
    }

    #[test]
    fn damaged_data_is_an_error_or_bytes_never_a_panic() {
        let input = mixed(1_200_000, 9);
        let good = part(&input, CompressionMode::Fast, 2 << 20);
        let mut r = 11u64;
        for _ in 0..150 {
            let mut bad = good.clone();
            for _ in 0..1 + splitmix(&mut r) % 3 {
                let at = splitmix(&mut r) as usize % bad.len();
                bad[at] ^= 1 << (splitmix(&mut r) % 8);
            }
            bad.truncate(bad.len() - splitmix(&mut r) as usize % 2);
            let Ok(ranged) = RangedDataModel::new(bad.clone()) else {
                continue;
            };
            let whole = decompress_datamodel(&bad, input.len());
            let read = ranged.read(0..ranged.len());
            // what is read is what the whole decode gives
            if let Ok(bytes) = read {
                assert!(whole.is_ok_and(|w| w == bytes));
            }
        }
    }
}
