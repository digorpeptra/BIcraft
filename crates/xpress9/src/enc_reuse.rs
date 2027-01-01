//! Compressing the new version of a `DataModel` by copying the chunks of the stored one that hold
//! the same bytes: a save that changes the metadata of a large model compresses a few megabytes.
//! Original bicraft code.
//! Role: compress xpress9 (incremental)
//!
//! A block carries its own Huffman tables and match state, so what it decodes to depends on its bytes
//! and on those its matches reach back to, at most a window before it. A stored chunk is copied when it
//! starts and ends where a chunk of the new part does and when neither it nor the window before it
//! changed; its blocks take the new part's numbers and session signature. The others are compressed as
//! [`crate::compress_datamodel`] compresses them, each decoded again and compared. So the new version
//! of a part this crate wrote is, byte for byte, the one it would write whole.
//!
//! But for the files that moved: a table given rows of another size moves those after it, though nothing changed in them. A
//! chunk compressed on its own, as [`crate::sums`] tells, decodes to the same bytes wherever it is. It is copied, and
//! starts where its bytes do: the chunks between such ones are shorter than the others.

use std::ops::Range;

use bicraft_env::deadline::Ends;

use crate::datamodel::{
    Appended, BANNER_SIZE, CHUNK_HEADER_SIZE, ChunkInfo, ChunkWork, CompressionMode, DataModelInfo,
    FramingPlan, Input, Layout, PartSink, ReadRange, session_seed,
};
use crate::dec_ranges::{PartReader, PartSource};
use crate::sums;
use crate::{BLOCK_HEADER_SIZE, BlockHeader, Error, xpress9_crc32};

/// Bytes copied at once.
const PIECE: usize = 4 << 20;

/// The new backup [`recompress_datamodel`] writes.
#[derive(Clone, Copy)]
pub enum NewBackup<'a> {
    Whole(&'a [u8]),
    /// Of so many bytes, read a range at a time from several threads.
    Ranges(usize, ReadRange<'a>),
    /// The same, `done` being told the place before which nothing will be read again, as the part is
    /// written.
    Once {
        len: usize,
        read: ReadRange<'a>,
        done: &'a (dyn Fn(usize) + Sync),
    },
}

/// The bytes of the stored backup that the new one has.
#[derive(Debug, Clone, Copy, Default)]
pub struct StoredBytes<'a> {
    /// The ranges, in order, whose bytes are the stored ones at the same place.
    pub same: &'a [Range<usize>],
    /// Others: where each starts in the new backup, and the range of the stored one it is.
    pub moved: &'a [(usize, Range<usize>)],
}

/// The chunks that follow one another from which copying them where the others do not start is worth the short
/// chunk it leaves.
const LEAST_MOVED: usize = 4;

/// The new version of the stored part `old` (`info`: its [`crate::datamodel::inspect_source`]) that
/// holds `new`. `same`: [`StoredBytes::same`]. `fine`: its [`FramingPlan::fine`]; a chunk of the stored part that was not cut and did not change stays as it is. Also returns how many chunks were copied, of how many.
///
/// What is copied is not decoded: it reads back as well as it did. Gives up when `ends`
/// say so ([`Error::OutOfTime`]).
pub fn recompress_datamodel(
    old: &dyn PartSource,
    info: &DataModelInfo,
    new: NewBackup<'_>,
    same: &[Range<usize>],
    fine: Option<Vec<Range<usize>>>,
    ends: &Ends,
) -> Result<(Vec<u8>, (usize, usize)), Error> {
    let mut out = Vec::new();
    let same = &StoredBytes { same, moved: &[] };
    let copied = recompress_datamodel_to(old, info, new, same, fine, ends, &mut out)?;
    // (what was reserved for the chunks compressed again)
    out.shrink_to_fit();
    Ok((out, copied))
}

/// [`recompress_datamodel`], the part given to `out` as it is made.
pub fn recompress_datamodel_to(
    old: &dyn PartSource,
    info: &DataModelInfo,
    new: NewBackup<'_>,
    stored: &StoredBytes<'_>,
    fine: Option<Vec<Range<usize>>>,
    ends: &Ends,
    out: &mut dyn PartSink,
) -> Result<(usize, usize), Error> {
    if info.layout == Layout::Uncompressed {
        return Err(Error::Framing("the part is not compressed"));
    }
    let plan = FramingPlan::new(Some(info)).with_mode(CompressionMode::Fast);
    let plan = plan.with_fine(fine);
    plan.check()?;
    let input = match new {
        NewBackup::Whole(b) => Input::Whole(b),
        NewBackup::Ranges(len, read) => Input::Ranges {
            len,
            read,
            done: None,
        },
        NewBackup::Once { len, read, done } => Input::Ranges {
            len,
            read,
            done: Some(done),
        },
    };
    let len = input.len();
    let seed = session_seed(&input)?;
    let reader = old.reader()?;
    let (chunk_ends, mut kept) = if plan.fine.is_some() {
        // (their lengths are said by the grid: nothing starts elsewhere)
        let mut cells = plan.fine_cells(len);
        for cell in uncut(info, plan.chunk_size, stored.same) {
            cells.remove(&cell);
        }
        let chunk_ends = plan.ends(len, &cells);
        let kept = kept_chunks(info, &plan, &chunk_ends, stored.same);
        (chunk_ends, kept)
    } else {
        placed_chunks(info, &plan, &*reader, len, stored)?
    };
    let chunks = chunk_ends.len();
    let work = ChunkWork {
        input,
        chunk_ends,
        plan: plan.parallel(),
        seed,
        ends,
        verified: true,
    };
    if !work.plan.says_lengths() {
        without_room(&*reader, &mut kept)?;
    }

    let mut size = BANNER_SIZE;
    for (i, k) in kept.iter().enumerate() {
        // (a chunk that does not compress takes a little more than its bytes: the vector grows)
        let bytes = k.map_or_else(|| work.chunk(i).len(), |c| c.compressed_size as usize);
        size = size.saturating_add(bytes).saturating_add(CHUNK_HEADER_SIZE);
    }
    out.reserve(size)?;
    out.put(&plan.banner)?;
    let mut to = Appended::new(out, &work.plan);
    let mut held = Vec::new();
    let signature = xpress9_crc32(&seed.to_le_bytes(), 0);
    let mut at = 0usize;
    for run in kept.chunk_by(|a, b| a.is_some() == b.is_some()) {
        let end = at.saturating_add(run.len());
        if run.first().is_some_and(Option::is_some) {
            for chunk in run.iter().flatten() {
                if ends.passed() {
                    return Err(Error::OutOfTime);
                }
                copy_chunk(&*reader, chunk, signature, &mut held, &mut to)?;
            }
        } else {
            work.append(at..end, &mut to)?;
        }
        at = end;
        work.done_before(at);
    }
    to.finish()?;
    Ok((kept.iter().flatten().count(), chunks))
}

/// The numbers of the stored chunks of `size` bytes, each at its place, that did not change.
fn uncut(info: &DataModelInfo, size: usize, same: &[Range<usize>]) -> Vec<usize> {
    let (mut found, mut start) = (Vec::new(), 0usize);
    for c in &info.chunks {
        let end = start.saturating_add(c.uncompressed_size as usize);
        let next = same.partition_point(|r| r.end < end);
        let stays = same.get(next).is_some_and(|r| r.start <= start);
        if stays && end - start == size && start.is_multiple_of(size) {
            found.push(start / size);
        }
        start = end;
    }
    found
}

/// A chunk of the stored part written as those of the plan are.
struct StoredChunk<'i> {
    chunk: &'i ChunkInfo,
    /// Its bytes in the stored backup, and the first of those its matches may reach.
    bytes: Range<usize>,
    reach: usize,
}

/// Those of `info`, in order.
fn stored_chunks<'i>(info: &'i DataModelInfo, plan: &FramingPlan) -> Vec<StoredChunk<'i>> {
    let first = info.chunks.first().and_then(|c| c.blocks.first());
    let params = &plan.params;
    // a session has one window and one way to write matches: those of the plan
    let as_planned = |b: &BlockHeader| {
        b.window_size_log2() == params.window_size_log2
            && b.mtf_entry_count() == params.mtf_entry_count
            && b.ptr_min_match_length() == params.ptr_min_match_length
            && b.mtf_min_match_length() == params.mtf_min_match_length
    };
    if !first.is_some_and(as_planned) {
        return Vec::new();
    }
    let window = 1usize << params.window_size_log2;
    let (mut start, mut session, mut session_start) = (0usize, None, 0usize);
    let mut all = Vec::with_capacity(info.chunks.len());
    for c in &info.chunks {
        if session != Some(c.session) {
            (session, session_start) = (Some(c.session), start);
        }
        let end = start.saturating_add(c.uncompressed_size as usize);
        if start < end && c.blocks.iter().all(as_planned) {
            all.push(StoredChunk {
                chunk: c,
                bytes: start..end,
                reach: start.saturating_sub(window).max(session_start),
            });
        }
        start = end;
    }
    all
}

impl StoredChunk<'_> {
    /// Whether its bytes, and those its matches may reach, did not change.
    fn is_unchanged(&self, same: &[Range<usize>]) -> bool {
        let next = same.partition_point(|r| r.end < self.bytes.end);
        same.get(next)
            .is_some_and(|r| r.start <= self.reach && self.bytes.end <= r.end)
    }
}

/// The stored chunk to copy for each chunk of the new part, which `chunk_ends` ends.
fn kept_chunks<'i>(
    info: &'i DataModelInfo,
    plan: &FramingPlan,
    chunk_ends: &[usize],
    same: &[Range<usize>],
) -> Vec<Option<&'i ChunkInfo>> {
    let mut kept = vec![None; chunk_ends.len()];
    for s in stored_chunks(info, plan) {
        let index = chunk_ends.partition_point(|e| *e <= s.bytes.start);
        let start = index
            .checked_sub(1)
            .map_or(Some(0), |before| chunk_ends.get(before).copied());
        if s.is_unchanged(same)
            && start == Some(s.bytes.start)
            && chunk_ends.get(index) == Some(&s.bytes.end)
            && let Some(k) = kept.get_mut(index)
        {
            *k = Some(s.chunk);
        }
    }
    kept
}

/// Where the chunks of the new part of `len` bytes end, and the stored chunk to copy for each: those that did not change,
/// and those that moved ([`StoredBytes::moved`]) and are read alone. The others start at each `chunk_size` of the plan, or
/// where one copied ends.
fn placed_chunks<'i>(
    info: &'i DataModelInfo,
    plan: &FramingPlan,
    reader: &dyn PartReader,
    len: usize,
    stored: &StoredBytes<'_>,
) -> Result<(Vec<usize>, Vec<Option<&'i ChunkInfo>>), Error> {
    let size = plan.chunk_size.max(1);
    let mut moved: Vec<&(usize, Range<usize>)> = stored.moved.iter().collect();
    moved.sort_by_key(|(_, r)| r.start);
    let moved_to = |bytes: &Range<usize>| {
        let next = moved.partition_point(|(_, r)| r.end < bytes.end);
        let (to, r) = moved.get(next).filter(|(_, r)| r.start <= bytes.start)?;
        to.checked_add(bytes.start.checked_sub(r.start)?)
    };
    // (where the chunks of a part written whole are)
    let on_grid =
        |r: &Range<usize>| r.start.is_multiple_of(size) && r.end == r.start.saturating_add(size).min(len);
    let mut found: Vec<(Range<usize>, &ChunkInfo)> = Vec::new();
    for s in stored_chunks(info, plan) {
        let unchanged = s.is_unchanged(stored.same);
        let Some(to) = (if unchanged {
            Some(s.bytes.start)
        } else {
            moved_to(&s.bytes)
        }) else {
            continue;
        };
        let now = to..to.saturating_add(s.bytes.len());
        if now.end <= len && (unchanged && on_grid(&now) || is_alone(reader, s.chunk)?) {
            found.push((now, s.chunk));
        }
    }
    found.sort_by_key(|(r, _)| r.start);
    let (mut chunk_ends, mut kept) = (Vec::with_capacity(len.div_ceil(size)), Vec::new());
    let mut at = 0usize;
    for run in found.chunk_by(|(a, _), (b, _)| a.end == b.start) {
        let bytes = run.iter().map(|(r, _)| r.len()).fold(0, usize::saturating_add);
        let worth = bytes >= size.saturating_mul(LEAST_MOVED);
        for (r, chunk) in run {
            if r.start < at || !(worth || on_grid(r)) {
                continue;
            }
            between(&mut chunk_ends, at..r.start, size);
            kept.resize(chunk_ends.len(), None);
            chunk_ends.push(r.end);
            kept.push(Some(*chunk));
            at = r.end;
        }
    }
    between(&mut chunk_ends, at..len, size);
    kept.resize(chunk_ends.len(), None);
    Ok((chunk_ends, kept))
}

/// Adds the ends of the chunks of the bytes `of`: one, or those that start at each `size`.
fn between(ends: &mut Vec<usize>, of: Range<usize>, size: usize) {
    if of.is_empty() {
        return;
    }
    if of.len() > size {
        let first = (of.start / size).saturating_add(1).saturating_mul(size);
        ends.extend((first..of.end).step_by(size));
    }
    ends.push(of.end);
}

/// Whether a stored chunk says that it was compressed on its own ([`sums`]), and has no room for a length: one that does starts
/// where [`FramingPlan::fine`] has it.
fn is_alone(reader: &dyn PartReader, chunk: &ChunkInfo) -> Result<bool, Error> {
    let [block] = chunk.blocks.as_slice() else {
        return Ok(false);
    };
    let start = start_of(reader, chunk)?;
    Ok(sums::of_start(block, &start).is_some() && !sums::has_room(block, &start))
}

/// The first bytes of a stored chunk's block, zeros after a short one.
fn start_of(reader: &dyn PartReader, chunk: &ChunkInfo) -> Result<[u8; sums::START], Error> {
    let mut start = [0u8; sums::START];
    let size = sums::START.min(chunk.compressed_size as usize);
    if let Some(bytes) = start.get_mut(..size) {
        reader.read(chunk.offset.saturating_add(CHUNK_HEADER_SIZE), bytes)?;
    }
    Ok(start)
}

/// Where no length is to be said, the chunks written to have one are not copied: what they say would be of another part.
fn without_room(reader: &dyn PartReader, kept: &mut [Option<&ChunkInfo>]) -> Result<(), Error> {
    for chunk in kept {
        let Some((c, block)) = chunk.and_then(|c| Some((c, c.blocks.first()?))) else {
            continue;
        };
        if sums::has_room(block, &start_of(reader, c)?) {
            *chunk = None;
        }
    }
    Ok(())
}

/// Appends a stored chunk, its blocks numbered on in the session of `signature`; `bytes`: room to read it in.
fn copy_chunk(
    reader: &dyn PartReader,
    chunk: &ChunkInfo,
    signature: u32,
    bytes: &mut Vec<u8>,
    to: &mut Appended<'_>,
) -> Result<(), Error> {
    let size = CHUNK_HEADER_SIZE.saturating_add(chunk.compressed_size as usize);
    bytes
        .try_reserve(size.saturating_sub(bytes.len()))
        .map_err(|_| Error::LimitExceeded(size))?;
    bytes.resize(size, 0);
    let mut at = chunk.offset;
    for piece in bytes.chunks_mut(PIECE) {
        reader.read(at, piece)?;
        at = at.saturating_add(piece.len());
    }
    let changed = Error::Framing("a block changed since the part was opened");
    let (envelope, payload) = bytes
        .split_at_mut_checked(CHUNK_HEADER_SIZE)
        .ok_or(changed.clone())?;
    let sizes = [chunk.uncompressed_size, chunk.compressed_size].map(u32::to_le_bytes);
    let mut next = 0usize;
    for block in &chunk.blocks {
        let end = next.saturating_add(BLOCK_HEADER_SIZE);
        if payload.get(next..end).and_then(|h| BlockHeader::parse(h).ok()) != Some(*block) {
            return Err(changed);
        }
        next = next.saturating_add(block.block_size());
    }
    if envelope != sizes.concat() || next != payload.len() {
        return Err(changed);
    }
    to.chunk(chunk.uncompressed_size as usize, payload, Some(signature))
}
