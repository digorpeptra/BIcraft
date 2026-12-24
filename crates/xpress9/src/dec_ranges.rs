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
use std::sync::{Mutex, PoisonError};

use crate::datamodel::{Layout, framing};
use crate::dec_fast::{BlockRef, Job, Pending, PlanState, Scratch, Source, decode_job, jobs_of};
use crate::dec_par::{PieceBlocks, thread_count, zeroed};
use crate::{BLOCK_HEADER_SIZE, BlockHeader, Error, WINDOW_SIZE_LOG2_MAX};

/// Bytes of a job, when its blocks are smaller (a writer's chunk of 2 MiB is often one block):
/// small, so that a range decodes little around it.
const JOB_BYTES: usize = 256 << 10;

/// Decoded bytes kept between two ranges.
const KEPT_BYTES: usize = 32 << 20;

/// [`Slot::used`] of a job decoded ahead and not read yet: it is kept.
const AWAITED: u64 = u64::MAX;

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

impl PartSource for &[u8] {
    fn size(&self) -> usize {
        self.len()
    }

    fn reader(&self) -> Result<Box<dyn PartReader + '_>, Error> {
        Ok(Box::new(*self))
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
    state: Mutex<State>,
}

impl std::fmt::Debug for RangedDataModel<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RangedDataModel")
            .field("len", &self.len)
            .finish_non_exhaustive()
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
}

/// A decoded job.
struct Slot {
    bytes: Vec<u8>,
    /// Its matches not copied yet, in order: the bytes they write are not known.
    pending: Vec<Pending>,
    /// The last range that used it.
    used: u64,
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
        if range.start > range.end || range.end > self.len {
            return Err(Error::BadArgument("a range outside the decompressed data"));
        }
        let mut out = Vec::new();
        out.try_reserve_exact(range.len())
            .map_err(|_| Error::LimitExceeded(range.len()))?;
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.clock = state.clock.wrapping_add(1);
        self.load(&mut state, &range)?;
        self.copy(&state, range, &mut out)?;
        state.trim(self.kept);
        Ok(out)
    }

    /// Decodes the blocks `ranges` are in, all at once, for the reads that follow one another
    /// (an error shows when one of them is read). They are kept until read, or until the next call.
    pub fn decode_ahead(&self, ranges: &[Range<usize>]) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        for slot in state.slots.values_mut().filter(|s| s.used == AWAITED) {
            slot.used = 0;
        }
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

    /// Appends the bytes `range` of the output, all known, to `out`.
    fn copy(&self, state: &State, range: Range<usize>, out: &mut Vec<u8>) -> Result<(), Error> {
        self.split(range, |j, _, r| {
            let bytes = state.slots.get(&j).and_then(|s| s.bytes.get(r));
            out.extend_from_slice(bytes.ok_or(Error::Internal("a job not decoded"))?);
            Ok(())
        })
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
        let mut found: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        while let Some(j) = needs.last_key_value().map(|(j, _)| *j) {
            if !state.slots.contains_key(&j) {
                // with every other job known to be needed
                let missing: Vec<usize> = needs
                    .keys()
                    .copied()
                    .filter(|k| !state.slots.contains_key(k))
                    .collect();
                self.decode(state, &missing)?;
            }
            let (Some(mut grains), Some(job), Some(slot)) =
                (needs.remove(&j), self.jobs.get(j), state.slots.get_mut(&j))
            else {
                return Err(Error::Internal("a job not decoded"));
            };
            slot.used = state.clock;
            let mut matches = Vec::new();
            for (i, p) in slot.pending.iter().enumerate().rev() {
                let (at, back, len) = (p.at as usize, p.back as usize, p.len as usize);
                if !asked(&grains, at..at.saturating_add(len)) {
                    continue;
                }
                matches.push(i);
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
                    need(&mut needs, from..to.min(job.out_start))?;
                }
            }
            if !matches.is_empty() {
                found.insert(j, matches);
            }
        }
        let mut source = Vec::new();
        for (j, matches) in &found {
            let start = self.jobs.get(*j).map_or(0, |job| job.out_start);
            for i in matches.iter().rev() {
                let p = state.slots.get(j).and_then(|s| s.pending.get(*i)).copied();
                let p = p.ok_or(Error::Internal("a match not recorded"))?;
                let (at, back, len) = (p.at as usize, p.back as usize, p.len as usize);
                let from = (start.saturating_add(at))
                    .checked_sub(back)
                    .ok_or(Error::Internal("match before the data"))?;
                source.clear();
                self.copy(state, from..from.saturating_add(len.min(back)), &mut source)?;
                let dst = state
                    .slots
                    .get_mut(j)
                    .and_then(|s| s.bytes.get_mut(at..at.saturating_add(len)))
                    .ok_or(Error::Internal("match copy range"))?;
                for part in dst.chunks_mut(source.len().max(1)) {
                    let bytes = source
                        .get(..part.len())
                        .ok_or(Error::Internal("an empty match"))?;
                    part.copy_from_slice(bytes);
                }
            }
            if let Some(slot) = state.slots.get_mut(j) {
                let mut done = matches.iter().rev().copied().peekable();
                let mut i = 0usize;
                slot.pending.retain(|_| {
                    let copied = done.next_if_eq(&i).is_some();
                    i = i.saturating_add(1);
                    !copied
                });
            }
        }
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
        let next = AtomicUsize::new(0);
        let reader = self.source.reader()?;
        let decode_one = |j: usize, scratch: &mut Scratch, part: &mut Vec<u8>| -> Result<Slot, Error> {
            let (blocks, job) = self.job(j, &*reader, part)?;
            let mut bytes = zeroed(job.out_len).ok_or(Error::LimitExceeded(job.out_len))?;
            let mut pending = Vec::new();
            let source = Source::Deferred {
                pending: &mut pending,
                cap: usize::MAX,
            };
            if !decode_job(&blocks, &job, source, &mut bytes, scratch)? {
                return Err(Error::Internal("a job given up"));
            }
            Ok(Slot {
                bytes,
                pending,
                used: 0,
            })
        };
        let work = || {
            let (mut scratch, mut part) = (Scratch::new(), Vec::new());
            let mut done = Vec::new();
            while let Some(j) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                done.push((*j, decode_one(*j, &mut scratch, &mut part)));
            }
            done
        };
        let threads = thread_count(0).min(jobs.len());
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
        for (j, slot) in done {
            state.slots.insert(j, slot?);
            state.decoded = state.decoded.saturating_add(1);
        }
        Ok(())
    }
}

impl State {
    /// Drops the jobs used the longest ago past `kept` bytes.
    fn trim(&mut self, kept: usize) {
        let mut size: usize = self.slots.values().map(Slot::size).sum();
        while size > kept {
            let read = self.slots.iter().filter(|(_, s)| s.used != AWAITED);
            let oldest = read.min_by_key(|(_, s)| s.used).map(|(j, _)| *j);
            let Some(slot) = oldest.and_then(|j| self.slots.remove(&j)) else {
                return;
            };
            size = size.saturating_sub(slot.size());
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
            assert_eq!((ranged.len(), ranged.compressed_len()), (input.len(), part.len()));
            for _ in 0..60 {
                let from = splitmix(&mut r) as usize % (input.len() + 1);
                let most = [40, 5_000, 900_000, 4_000_000][splitmix(&mut r) as usize % 4];
                let to = (from + splitmix(&mut r) as usize % most).min(input.len());
                assert!(
                    ranged.read(from..to).unwrap() == input[from..to],
                    "{mode:?} {from}..{to}"
                );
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
