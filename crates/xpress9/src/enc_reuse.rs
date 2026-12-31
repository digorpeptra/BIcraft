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

/// The new version of the stored part `old` (`info`: its [`crate::datamodel::inspect_source`]) that
/// holds `new`. `same`: ranges of the backup, in order, whose bytes are the stored ones at the same
/// place. `fine`: its [`FramingPlan::fine`]; a chunk of the stored part that was not cut and did not change stays as it is. Also returns how many chunks were copied, of how many.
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
    same: &[Range<usize>],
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
    let mut cells = plan.fine_cells(len);
    for cell in uncut(info, plan.chunk_size, same) {
        cells.remove(&cell);
    }
    let chunk_ends = plan.ends(len, &cells);
    let chunks = chunk_ends.len();
    let work = ChunkWork {
        input,
        chunk_ends,
        plan: plan.parallel(),
        seed,
        ends,
        verified: true,
    };
    let mut kept = kept_chunks(info, &work, chunks, same);
    let reader = old.reader()?;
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

/// The stored chunk to copy for each of the `chunks` of the new part.
fn kept_chunks<'i>(
    info: &'i DataModelInfo,
    work: &ChunkWork<'_>,
    chunks: usize,
    same: &[Range<usize>],
) -> Vec<Option<&'i ChunkInfo>> {
    let mut kept = vec![None; chunks];
    let first = info.chunks.first().and_then(|c| c.blocks.first());
    let params = &work.plan.params;
    // a session has one window and one way to write matches: those of the plan
    let as_planned = |b: &BlockHeader| {
        b.window_size_log2() == params.window_size_log2
            && b.mtf_entry_count() == params.mtf_entry_count
            && b.ptr_min_match_length() == params.ptr_min_match_length
            && b.mtf_min_match_length() == params.mtf_min_match_length
    };
    if !first.is_some_and(as_planned) {
        return kept;
    }
    let window = 1usize << params.window_size_log2;
    let (mut start, mut session, mut session_start) = (0usize, None, 0usize);
    for c in &info.chunks {
        if session != Some(c.session) {
            (session, session_start) = (Some(c.session), start);
        }
        let end = start.saturating_add(c.uncompressed_size as usize);
        let index = work.chunk_ends.partition_point(|e| *e <= start);
        let reach = start.saturating_sub(window).max(session_start);
        let next = same.partition_point(|r| r.end < end);
        let unchanged = same.get(next).is_some_and(|r| r.start <= reach && end <= r.end);
        if unchanged
            && start < end
            && work.chunk(index) == (start..end)
            && c.blocks.iter().all(as_planned)
            && let Some(k) = kept.get_mut(index)
        {
            *k = Some(c);
        }
        start = end;
    }
    kept
}

/// Where no length is to be said, the chunks written to have one are not copied: what they say would be of another part.
fn without_room(reader: &dyn PartReader, kept: &mut [Option<&ChunkInfo>]) -> Result<(), Error> {
    for chunk in kept {
        let Some((c, block)) = chunk.and_then(|c| Some((c, c.blocks.first()?))) else {
            continue;
        };
        let mut start = [0u8; sums::START];
        let size = sums::START.min(c.compressed_size as usize);
        if let Some(bytes) = start.get_mut(..size) {
            reader.read(c.offset.saturating_add(CHUNK_HEADER_SIZE), bytes)?;
        }
        if sums::has_room(block, &start) {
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
