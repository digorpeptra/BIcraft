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
//!    and followed in the same way. Bytes nobody asked for are left as they are;
//! 3. the matches found are copied, in the order of the output.
//!
//! A match always reads earlier bytes than it writes, so one walk back and one walk forth are
//! enough. Whole jobs are kept for the next range ([`KEPT_BYTES`]), with the matches not copied
//! yet. A stream the fast decoder cannot vouch for is refused, as in [`crate::dec_par`]: the caller
//! decompresses it whole.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::datamodel::{Layout, framing};
use crate::dec_fast::{
    Beside, BlockRef, Job, Pending, PlanState, SIDE_BY_SIDE, Scratch, copy_local, decode_beside, jobs_of,
    mostly_literals,
};
use crate::dec_par::{PieceBlocks, thread_count, zeroed};
use crate::{BLOCK_HEADER_SIZE, BlockHeader, Error, WINDOW_SIZE_LOG2_MAX};

/// Bytes of a job, when its blocks are smaller (a writer's chunk of 2 MiB is often one block):
/// small, so that a range decodes little around it.
const JOB_BYTES: usize = 256 << 10;

/// Decoded bytes kept between two ranges: the matches of a column that compresses well go back
/// through those before it.
const KEPT_BYTES: usize = 32 << 20;

/// Bytes of a range decoded at once: a longer one goes piece by piece, whose jobs make room for the
/// next one's, so that a dictionary of 200 MiB does not take as much again, and its matches as much
/// too, beside the bytes it gives.
const PIECE_BYTES: usize = 16 << 20;

/// Decoded bytes kept between two pieces of a range: a match reaches back a few MiB.
const BETWEEN_PIECES: usize = 8 << 20;

/// Jobs that hardly compress may take one part in so many of them: they are decoded again in a few milliseconds,
/// and matches seldom lead to them.
const PLAIN_PART: usize = 2;

/// [`Slot::used`] of a job decoded ahead: it is kept until [`RangedDataModel::read_ahead`].
const AWAITED: u64 = u64::MAX;

/// Times matches lead to jobs not decoded yet before the ones before these are decoded with them.
const LONG_CHAIN: usize = 2;

/// The bytes asked for in a job are noted by this many.
const GRAIN: usize = 64;

/// The compressed bytes of a [`RangedDataModel`]: in memory, or read from a file when a range needs
/// them.
pub trait PartSource: Send + Sync {
    /// How many there are.
    fn size(&self) -> usize;

    /// A reader for the reads of one range, dropped after them.
    fn reader(&self) -> Result<Box<dyn PartReader + '_>, Error>;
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
    /// Each block: its range in the part and its header.
    blocks: PieceBlocks,
    jobs: Vec<Job>,
    len: usize,
    /// [`KEPT_BYTES`]; tests keep less.
    kept: usize,
    /// [`PIECE_BYTES`]; tests read by less.
    piece: usize,
    state: Mutex<State>,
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

/// The jobs decoded so far and kept.
#[derive(Default)]
struct State {
    slots: BTreeMap<usize, Slot>,
    /// Ranges read.
    clock: u64,
    /// Jobs decoded, over the reader's life.
    decoded: usize,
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
    /// Its blocks hardly compress ([`PLAIN_PART`]).
    plain: bool,
}

impl Slot {
    fn size(&self) -> usize {
        let pending = self.pending.len().saturating_mul(size_of::<Pending>());
        self.bytes.len().saturating_add(pending)
    }
}

/// Per job, which of its grains are asked for.
type Needs = BTreeMap<usize, Vec<bool>>;

/// Notes the bytes `r` (of a job) in its grains.
fn ask(grains: &mut [bool], r: Range<usize>) {
    if r.start < r.end
        && let Some(g) = grains.get_mut(r.start / GRAIN..=(r.end - 1) / GRAIN)
    {
        g.fill(true);
    }
}

/// Whether one of the bytes `r` (of a job) may be asked for.
fn asked(grains: &[bool], r: Range<usize>) -> bool {
    r.start < r.end
        && grains
            .get(r.start / GRAIN..=(r.end - 1) / GRAIN)
            .is_some_and(|g| g.contains(&true))
}

impl<'s> RangedDataModel<'s> {
    /// Reads and checks every block header of the part. An error: it cannot be read, it is not
    /// compressed, or its framing is not one the fast decoder reads.
    pub fn new(source: impl PartSource + 's) -> Result<RangedDataModel<'s>, Error> {
        let odd = || Error::Framing("not one the fast decoder reads");
        let size = source.size();
        let (blocks, jobs, len) = {
            let reader = source.reader()?;
            let framing = framing(size, &mut |at, buf| reader.read(at, buf))?;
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
                    reader.read(at, &mut head)?;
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
        Ok(RangedDataModel {
            source: Box::new(source),
            blocks,
            jobs,
            len,
            kept: KEPT_BYTES,
            piece: PIECE_BYTES,
            state: Mutex::new(State::default()),
        })
    }

    /// Size of the decompressed data.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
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
        let mut out = Vec::new();
        out.try_reserve_exact(range.len())
            .map_err(|_| Error::LimitExceeded(range.len()))?;
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        for from in range.clone().step_by(self.piece.max(1)) {
            let piece = from..from.saturating_add(self.piece.max(1)).min(range.end);
            state.clock = state.clock.wrapping_add(1);
            self.load(&mut state, &piece)?;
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
            state.trim(if last {
                self.kept
            } else {
                self.kept.min(BETWEEN_PIECES)
            });
        }
        Ok(out)
    }

    /// [`RangedDataModel::read`] without a copy of the bytes: they are where they were decoded.
    pub fn pieces(&self, range: Range<usize>) -> Result<Pieces, Error> {
        if range.start > range.end || range.end > self.len {
            return Err(Error::BadArgument("a range outside the decompressed data"));
        }
        let len = range.len();
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.clock = state.clock.wrapping_add(1);
        self.load(&mut state, &range)?;
        let mut parts = Vec::new();
        self.split(range, |j, _, r| {
            let slot = state.slots.get(&j).filter(|s| r.end <= s.bytes.len());
            let slot = slot.ok_or(Error::Internal("a job not decoded"))?;
            parts.push((Arc::clone(&slot.bytes), r));
            Ok(())
        })?;
        state.trim(self.kept);
        Ok(Pieces { parts, len })
    }

    /// Decodes the blocks `ranges` are in, all at once, for the reads that follow one another
    /// (an error shows when one of them is read). They are kept until [`RangedDataModel::read_ahead`], or
    /// until the next call.
    pub fn decode_ahead(&self, ranges: &[Range<usize>]) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.let_go(self.kept);
        let mut jobs = Vec::new();
        for r in ranges {
            let r = r.start.min(self.len)..r.end.min(self.len);
            let noted = self.split(r, |j, _, _| {
                if !state.slots.contains_key(&j) && !jobs.contains(&j) {
                    jobs.push(j);
                }
                Ok(())
            });
            if noted.is_err() {
                return;
            }
        }
        if self.decode(&mut state, &jobs).is_ok() {
            for j in jobs {
                if let Some(slot) = state.slots.get_mut(&j) {
                    slot.used = AWAITED;
                }
            }
        }
    }

    /// What was decoded ahead is read.
    pub fn read_ahead(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.let_go(self.kept);
    }

    /// Lets go of the jobs kept for the next range: the reads that follow one another are done. A
    /// read under way, on another thread, keeps them.
    pub fn forget(&self) {
        if let Ok(mut state) = self.state.try_lock() {
            state.slots.clear();
        }
    }

    /// Jobs decoded so far, of how many.
    #[doc(hidden)]
    pub fn decoded_jobs(&self) -> (usize, usize) {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        (state.decoded, self.jobs.len())
    }

    /// The job that holds byte `at` of the output.
    fn job_at(&self, at: usize) -> Option<(usize, &Job)> {
        let jobs = &self.jobs;
        let j = jobs.partition_point(|j| j.out_start <= at).checked_sub(1)?;
        jobs.get(j).map(|job| (j, job))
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
            f(j, job, from..to)?;
            at = job.out_start.saturating_add(to);
        }
        Ok(())
    }

    /// Makes the bytes `range` of the output known.
    fn load(&self, state: &mut State, range: &Range<usize>) -> Result<(), Error> {
        let mut needs = Needs::new();
        let need = |needs: &mut Needs, range: Range<usize>| {
            self.split(range, |j, job, r| {
                let grains = needs
                    .entry(j)
                    .or_insert_with(|| vec![false; job.out_len.div_ceil(GRAIN)]);
                ask(grains, r);
                Ok(())
            })
        };
        need(&mut needs, range.clone())?;
        // the matches to copy, per job, the last first
        let mut found: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
        let mut rounds = 0usize;
        while let Some(j) = needs.last_key_value().map(|(j, _)| *j) {
            if !state.slots.contains_key(&j) {
                // with every other job known to be needed; once matches led from one job to another before
                // it, and to another again, those before them too, on the threads that would wait
                let away = |k: &usize| !state.slots.contains_key(k);
                let mut missing: Vec<usize> = needs.keys().copied().filter(away).collect();
                let first = missing.first().copied().unwrap_or(0);
                let start = self.jobs.get(first).map_or(0, |job| job.session_start);
                rounds += 1;
                let spare = match rounds > LONG_CHAIN {
                    true => thread_count(0).saturating_sub(missing.len()),
                    false => 0,
                };
                let before = (0..first).rev().take(spare).filter(away);
                let same = |k: &usize| self.jobs.get(*k).is_some_and(|job| job.session_start == start);
                missing.extend(before.take_while(same));
                self.decode(state, &missing)?;
            }
            let (Some(mut grains), Some(job), Some(slot)) =
                (needs.remove(&j), self.jobs.get(j), state.slots.get_mut(&j))
            else {
                return Err(Error::Internal("a job not decoded"));
            };
            if slot.used != AWAITED {
                slot.used = state.clock;
            }
            let mut matches = Vec::new();
            // the job before that the last match led to: most lead to the same one
            let mut before: Option<(usize, Range<usize>, Vec<bool>)> = None;
            for (i, p) in slot.pending.iter().enumerate().rev() {
                let (at, back, len) = (p.at as usize, p.back as usize, p.len as usize);
                if !asked(&grains, at..at.saturating_add(len)) {
                    continue;
                }
                // (a job has fewer matches than bytes, which 32 bits count)
                matches.push(u32::try_from(i).map_err(|_| Error::Internal("too many matches"))?);
                // (a match longer than its distance repeats the bytes it starts with)
                let n = len.min(back);
                let from = (job.out_start.saturating_add(at))
                    .checked_sub(back)
                    .ok_or(Error::Internal("match before the data"))?;
                let to = from.saturating_add(n);
                if to > job.out_start {
                    ask(
                        &mut grains,
                        from.saturating_sub(job.out_start)..to - job.out_start,
                    );
                }
                if from < job.out_start {
                    let r = from..to.min(job.out_start);
                    if !before
                        .as_ref()
                        .is_some_and(|(_, b, _)| b.start <= r.start && r.end <= b.end)
                    {
                        if let Some((k, _, grains)) = before.take() {
                            needs.insert(k, grains);
                        }
                        need(&mut needs, r.clone())?;
                        let (k, job) = self.job_at(from).ok_or(Error::Internal("job of a byte"))?;
                        let bytes = job.out_start..job.out_start.saturating_add(job.out_len);
                        before = needs.remove(&k).map(|grains| (k, bytes, grains));
                    }
                    if let Some((_, b, grains)) = &mut before {
                        ask(grains, r.start - b.start..r.end.min(b.end) - b.start);
                    }
                }
            }
            if let Some((k, _, grains)) = before {
                needs.insert(k, grains);
            }
            if !matches.is_empty() {
                found.insert(j, matches);
            }
        }
        for (j, matches) in &found {
            self.replay(state, *j, matches)?;
        }
        Ok(())
    }

    /// Copies the matches `matches` (the last first) that job `j` recorded, the bytes they read known.
    fn replay(&self, state: &mut State, j: usize, matches: &[u32]) -> Result<(), Error> {
        let start = self.jobs.get(j).map_or(0, |job| job.out_start);
        let mut slot = state
            .slots
            .remove(&j)
            .ok_or(Error::Internal("a job not decoded"))?;
        let bytes = Arc::make_mut(&mut slot.bytes);
        // the job before that was read last, and where it starts
        let mut before: Option<(usize, &Slot)> = None;
        for i in matches.iter().rev() {
            let p = slot
                .pending
                .get(*i as usize)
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
                        let slot = state.slots.get(&k).ok_or(Error::Internal("a job not decoded"))?;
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
        let mut done = matches.iter().rev().copied().peekable();
        let mut i = 0u32;
        slot.pending.retain(|_| {
            let copied = done.next_if_eq(&i).is_some();
            i = i.saturating_add(1);
            !copied
        });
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
        let job = self.jobs.get(j).ok_or_else(missing)?;
        let blocks = self.blocks.get(job.blocks.clone()).ok_or_else(missing)?;
        let from = blocks.first().map_or(0, |(r, _)| r.start);
        let size = blocks.last().map_or(0, |(r, _)| r.end).saturating_sub(from);
        part.clear();
        part.try_reserve(size).map_err(|_| Error::LimitExceeded(size))?;
        part.resize(size, 0);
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
            ..job.clone()
        };
        Ok((blocks, local))
    }

    /// Decodes `jobs`, their history unknown, on as many threads as there are.
    fn decode(&self, state: &mut State, jobs: &[usize]) -> Result<(), Error> {
        if jobs.is_empty() {
            return Ok(());
        }
        let threads = thread_count(0).min(jobs.len());
        let next = AtomicUsize::new(0);
        let reader = self.source.reader()?;
        // `some` jobs side by side on one thread
        let decode_some = |some: &[usize], room: &mut [Room]| -> Result<Vec<Slot>, Error> {
            let mut read = Vec::with_capacity(some.len());
            let mut outs = Vec::with_capacity(some.len());
            let mut scratches = Vec::with_capacity(some.len());
            for (j, room) in some.iter().zip(room) {
                let (blocks, job) = self.job(*j, &*reader, &mut room.part)?;
                let bytes = zeroed(job.out_len).ok_or(Error::LimitExceeded(job.out_len))?;
                let plain = blocks.iter().all(|b| mostly_literals(&b.header));
                outs.push((bytes, Vec::new(), plain));
                read.push((blocks, job));
                scratches.push(&mut room.scratch);
            }
            let beside = read.iter().zip(&mut outs).zip(scratches);
            let beside = beside.map(|(((blocks, job), (dst, pending, _)), scratch)| Beside {
                blocks,
                job,
                dst,
                pending,
                scratch,
            });
            decode_beside(beside.collect())?;
            let slot = |(bytes, pending, plain)| Slot {
                bytes: Arc::new(bytes),
                pending,
                used: 0,
                plain,
            };
            Ok(outs.into_iter().map(slot).collect())
        };
        let work = || {
            let mut room: Vec<Room> = Vec::new();
            let mut done = Vec::new();
            loop {
                // as many as leave the other threads theirs
                let left = jobs.len().saturating_sub(next.load(Ordering::Relaxed));
                let n = left.div_ceil(threads).clamp(1, SIDE_BY_SIDE);
                let from = next.fetch_add(n, Ordering::Relaxed);
                let to = from.saturating_add(n).min(jobs.len());
                let Some(some) = jobs.get(from..to).filter(|s| !s.is_empty()) else {
                    return done;
                };
                room.resize_with(n.max(room.len()), Room::default);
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
        for (some, slots) in done {
            for (j, slot) in some.iter().zip(slots?) {
                state.slots.insert(*j, slot);
                state.decoded = state.decoded.saturating_add(1);
            }
        }
        Ok(())
    }
}

/// What a thread decodes one job with.
#[derive(Default)]
struct Room {
    scratch: Scratch,
    /// The job's compressed bytes.
    part: Vec<u8>,
}

impl State {
    /// The jobs decoded ahead are as the others, and dropped past `kept` bytes.
    fn let_go(&mut self, kept: usize) {
        let clock = self.clock;
        for slot in self.slots.values_mut().filter(|s| s.used == AWAITED) {
            slot.used = clock;
        }
        self.trim(kept);
    }

    /// Drops the jobs used the longest ago past `kept` bytes, those that hardly compress first and past a
    /// part of it.
    fn trim(&mut self, kept: usize) {
        for (plain, most) in [(true, kept / PLAIN_PART), (false, kept)] {
            let counts = |s: &Slot| s.plain || !plain;
            let mut size: usize = self.slots.values().filter(|s| counts(s)).map(Slot::size).sum();
            while size > most {
                let free = |s: &Slot| s.used != AWAITED && counts(s);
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
            (CompressionMode::Fast, 300_000),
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
            for _ in 0..60 {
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

    /// A range far longer than a piece is decoded once, a few pieces of it held at a time.
    #[test]
    fn a_long_range_is_not_held_beside_its_bytes() {
        let mut r = 9u64;
        let texts = (0..700_000).map(|_| format!("Client {:06};", splitmix(&mut r) % 900_000));
        let input: Vec<u8> = texts.collect::<String>().into_bytes();
        let mut ranged = RangedDataModel::new(part(&input, CompressionMode::Fast, 256 << 10)).unwrap();
        (ranged.piece, ranged.kept) = (1 << 20, 2 << 20);
        assert!(ranged.read(0..input.len()).unwrap() == input);
        let (decoded, jobs) = ranged.decoded_jobs();
        assert!(decoded <= jobs + jobs / 8, "{decoded} jobs decoded of {jobs}");
        let whole = RangedDataModel::new(part(&input, CompressionMode::Fast, 256 << 10)).unwrap();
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
                let ranged = RangedDataModel::new(part(&input, CompressionMode::Fast, chunk)).unwrap();
                assert!(ranged.read(0..input.len()).unwrap() == input, "{size} by {chunk}");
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
        ranged.decode_ahead(&[file.clone(), end.clone()]);
        let (decoded, _) = ranged.decoded_jobs();
        assert!(decoded > 2);
        assert!(ranged.read(10_500_000..10_500_010).unwrap() == input[10_500_000..10_500_010]);
        assert!(ranged.read(file.clone()).unwrap() == input[file]);
        let (all, _) = ranged.decoded_jobs();
        assert!(all <= decoded + 2, "{decoded} jobs ahead, {all} in all");
        ranged.read_ahead();
        assert_eq!(ranged.state.lock().unwrap().slots.len(), 0, "read, then dropped");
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
