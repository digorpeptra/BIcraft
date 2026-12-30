//! The framing of the PBIX `DataModel` part (and of PBIP `.pbi/cache.abf`) around XPress9.
//!
//! This module is original bicraft code (not part of the Microsoft port). The layout follows
//! the CC0-1.0 Kaitai description `abf_xpress9.ksy` from Hugoberry/pbixray
//! (<https://github.com/Hugoberry/pbixray/blob/main/docs/abf_xpress9.ksy>) and
//! `docs/formats/datamodel-abf.md` / `docs/formats/xpress9.md`:
//!
//! ```text
//! banner      102 bytes, UTF-16LE text; "multithreaded" at character 30 marks the
//!             multithreaded layout
//! single:     chunk*  until end of part
//! multi:      u64 main_chunks_per_thread, u64 prefix_chunks_per_thread,
//!             u64 prefix_thread_count, u64 main_thread_count, u64 chunk_uncompressed_size
//!             prefix chunks (prefix_thread_count groups of prefix_chunks_per_thread)
//!             main chunks   (main_thread_count groups of main_chunks_per_thread)
//! chunk:      u32 uncompressed size, u32 compressed size, XPress9 block(s)
//! ```
//!
//! A single-threaded part is one XPress9 session: history carries across chunks. In the
//! multithreaded layout each thread's group of chunks is its own session. The output is the
//! concatenation of all chunks in stored order.
//!
//! A part that is already a bare ABF (it starts with the [MS-XLDM] stream storage signature)
//! is returned unchanged.
//!
//! [`compress_datamodel`] writes the single-threaded layout (see `docs/formats/xpress9.md`,
//! "Writing the DataModel framing"), either with one encoder over the whole part
//! ([`CompressionMode::Exact`]) or with independently primed chunk encoders running in
//! parallel ([`CompressionMode::Balanced`], [`CompressionMode::Fast`], the default).

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::ops::Range;

use bicraft_env::deadline::Ends;

use crate::dec_fast::Unit;
use crate::dec_lz77::{BlockHeader, Decoder};
use crate::dec_par;
use crate::dec_ranges::PartSource;
use crate::enc_lz77::{Encoder, EncoderParams};
use crate::misc::xpress9_crc32;
use crate::sums;
use crate::{Error, WINDOW_SIZE_LOG2_MAX, WINDOW_SIZE_LOG2_MIN};

/// Size of the UTF-16LE banner at the start of an XPress9-framed part.
pub const BANNER_SIZE: usize = 102;
/// Size of the multithreaded thread-distribution header that follows the banner.
pub const MULTITHREADED_HEADER_SIZE: usize = 40;
/// Size of a chunk envelope (uncompressed size, compressed size).
pub const CHUNK_HEADER_SIZE: usize = 8;

/// The UTF-16LE marker that tells the multithreaded banner apart (characters 30..43).
const MULTITHREADED_MARKER: &str = "multithreaded";
const MULTITHREADED_MARKER_CHAR_OFFSET: usize = 30;

/// Interoperability identifier: the text of the single-threaded banner, which Power BI Desktop
/// (2.158.1304.0) writes at the start of every sequentially compressed `DataModel`. Like a
/// file signature it is a format magic, not content: readers tell the layouts apart by it.
/// Stored as UTF-16LE followed by one UTF-16 NUL, which fills exactly [`BANNER_SIZE`] bytes.
pub const SINGLE_THREADED_BANNER_TEXT: &str = "This backup was created using XPress9 compression.";

/// Uncompressed size of each chunk the writer emits when no sample says otherwise: 2 MiB, the
/// size observed in Desktop's chunk envelopes and multithreaded headers
/// (`docs/formats/datamodel-abf.md`).
pub const DEFAULT_CHUNK_SIZE: usize = 2 << 20;

/// Largest chunk the engine loads from a single-threaded part: Desktop 2.158's engine refuses
/// a chunk envelope of more than 2 MiB (2 MiB + 1 byte already fails, G17,
/// `docs/formats/xpress9.md` §6), so [`compress_with_plan`] refuses larger chunk sizes.
pub const MAX_CHUNK_SIZE: usize = 2 << 20;

/// Uncompressed bytes of the chunks that [`FramingPlan::fine`] asks for: the least that Power BI Desktop was seen to
/// open, refresh and save beside chunks of 2 MiB (docs/formats/xpress9.md §6.1.2).
pub const FINE_CHUNK_SIZE: usize = 256 << 10;

/// Uncompressed bytes whose chunks are listed together ([`Appended`]).
pub(crate) const GROUP: usize = 32 << 20;

/// Chunk sizes taken from a sample are accepted in this range; anything else falls back to
/// [`DEFAULT_CHUNK_SIZE`].
const CHUNK_SIZE_RANGE: std::ops::RangeInclusive<u64> = (64 << 10)..=(MAX_CHUNK_SIZE as u64);

/// [MS-XLDM] §2.1.1: an ABF stream starts with a UTF-16LE byte-order mark and this signature.
const ABF_SIGNATURE_PREFIX: &str = "STREAM_STORAGE_SIGNATURE";

/// How a `DataModel` part is framed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// Not XPress9-compressed: the part is an ABF already.
    Uncompressed,
    /// Banner, then a flat sequence of chunks forming one XPress9 session.
    SingleThreaded,
    /// Banner, thread-distribution header, then per-thread chunk groups.
    MultiThreaded,
}

/// The 40-byte thread-distribution header of the multithreaded layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MultiThreadedHeader {
    pub main_chunks_per_thread: u64,
    pub prefix_chunks_per_thread: u64,
    pub prefix_thread_count: u64,
    pub main_thread_count: u64,
    pub chunk_uncompressed_size: u64,
}

/// One chunk envelope and the XPress9 blocks it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkInfo {
    /// Offset of the chunk envelope within the part.
    pub offset: usize,
    /// Index of the XPress9 session (0 for single-threaded parts; one per thread group otherwise).
    pub session: usize,
    pub uncompressed_size: u32,
    pub compressed_size: u32,
    /// Headers of the blocks inside the chunk.
    pub blocks: Vec<BlockHeader>,
}

/// Framing summary of a `DataModel` part (no decompression involved).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataModelInfo {
    pub layout: Layout,
    /// The [`BANNER_SIZE`] banner bytes as stored (empty for [`Layout::Uncompressed`]).
    pub banner: Vec<u8>,
    pub multithreaded_header: Option<MultiThreadedHeader>,
    pub chunks: Vec<ChunkInfo>,
    /// Number of XPress9 sessions.
    pub sessions: usize,
    /// Sum of the chunks' uncompressed sizes.
    pub total_uncompressed: u64,
    /// Bytes after the last chunk of a multithreaded part (not decoded).
    pub trailing_bytes: usize,
}

fn utf16_units(bytes: &[u8]) -> impl Iterator<Item = u16> + '_ {
    bytes.as_chunks::<2>().0.iter().map(|p| u16::from_le_bytes(*p))
}

fn utf16_matches(bytes: &[u8], char_offset: usize, text: &str) -> bool {
    let Some(start) = char_offset.checked_mul(2) else {
        return false;
    };
    let Some(window) = bytes.get(start..) else {
        return false;
    };
    let mut units = utf16_units(window);
    text.encode_utf16().all(|t| units.next() == Some(t))
}

/// Recognise the framing of a `DataModel` part from its first bytes.
pub fn detect_layout(part: &[u8]) -> Result<Layout, Error> {
    if part.get(..2) == Some(&[0xff, 0xfe])
        && utf16_matches(part.get(2..).unwrap_or(&[]), 0, ABF_SIGNATURE_PREFIX)
    {
        return Ok(Layout::Uncompressed);
    }
    let banner = part
        .get(..BANNER_SIZE)
        .ok_or(Error::Framing("part shorter than the XPress9 banner"))?;
    if utf16_matches(banner, MULTITHREADED_MARKER_CHAR_OFFSET, MULTITHREADED_MARKER) {
        Ok(Layout::MultiThreaded)
    } else {
        Ok(Layout::SingleThreaded)
    }
}

/// Reads the bytes of a part at an offset, all of them inside the part.
pub(crate) type ReadPart<'r> = &'r mut dyn FnMut(usize, &mut [u8]) -> Result<(), Error>;

/// `N` bytes at `at` of a part of `len` bytes; past its end, the framing error `past`.
fn head_at<const N: usize>(
    len: usize,
    read: ReadPart<'_>,
    at: usize,
    past: &'static str,
) -> Result<[u8; N], Error> {
    let mut bytes = [0u8; N];
    if at.checked_add(N).is_none_or(|end| end > len) {
        return Err(Error::Framing(past));
    }
    read(at, &mut bytes)?;
    Ok(bytes)
}

fn read_u64_at(len: usize, read: ReadPart<'_>, at: usize) -> Result<u64, Error> {
    head_at(len, read, at, "truncated multithreaded header").map(u64::from_le_bytes)
}

/// A chunk located in the part, without its bytes.
pub(crate) struct ChunkAt {
    /// Where its envelope is.
    offset: usize,
    pub session: usize,
    pub uncompressed_size: u32,
    pub payload: std::ops::Range<usize>,
}

fn read_chunk(
    len: usize,
    read: ReadPart<'_>,
    offset: usize,
    session: usize,
) -> Result<(ChunkAt, usize), Error> {
    let envelope: [u8; CHUNK_HEADER_SIZE] = head_at(len, read, offset, "truncated chunk header")?;
    let sizes = u64::from_le_bytes(envelope);
    let (uncompressed_size, compressed_size) = (sizes as u32, (sizes >> 32) as u32);
    let start = offset + CHUNK_HEADER_SIZE;
    let end = start
        .checked_add(compressed_size as usize)
        .ok_or(Error::Framing("chunk size overflow"))?;
    if end > len {
        return Err(Error::Framing("chunk extends past the end of the part"));
    }
    let chunk = ChunkAt {
        offset,
        session,
        uncompressed_size,
        payload: start..end,
    };
    Ok((chunk, end))
}

/// The framing of a part: its chunks, located.
pub(crate) struct Framing {
    pub layout: Layout,
    header: Option<MultiThreadedHeader>,
    pub chunks: Vec<ChunkAt>,
    sessions: usize,
    trailing_bytes: usize,
}

/// A chunk located in the part, with its payload.
struct RawChunk<'a> {
    session: usize,
    uncompressed_size: u32,
    payload: &'a [u8],
}

pub(crate) struct Parsed<'a> {
    pub layout: Layout,
    chunks: Vec<RawChunk<'a>>,
}

pub(crate) fn parse(part: &[u8]) -> Result<Parsed<'_>, Error> {
    let outside = || Error::Internal("a read outside the part");
    let f = framing(part.len(), &mut |at, buf| {
        let bytes = at.checked_add(buf.len()).and_then(|end| part.get(at..end));
        buf.copy_from_slice(bytes.ok_or_else(outside)?);
        Ok(())
    })?;
    let chunk = |c: ChunkAt| {
        Ok(RawChunk {
            session: c.session,
            uncompressed_size: c.uncompressed_size,
            payload: part.get(c.payload).ok_or_else(outside)?,
        })
    };
    Ok(Parsed {
        layout: f.layout,
        chunks: f.chunks.into_iter().map(chunk).collect::<Result<_, Error>>()?,
    })
}

/// Locates the chunks of a part of `len` bytes, reading its first bytes and the chunks' envelopes.
pub(crate) fn framing(len: usize, read: ReadPart<'_>) -> Result<Framing, Error> {
    let mut head = vec![0u8; len.min(BANNER_SIZE)];
    read(0, &mut head)?;
    let layout = detect_layout(&head)?;
    let mut chunks = Vec::new();
    match layout {
        Layout::Uncompressed => Ok(Framing {
            layout,
            header: None,
            chunks,
            sessions: 0,
            trailing_bytes: 0,
        }),
        Layout::SingleThreaded => {
            let mut offset = BANNER_SIZE;
            while offset < len {
                let (chunk, end) = read_chunk(len, read, offset, 0)?;
                chunks.push(chunk);
                offset = end;
            }
            Ok(Framing {
                layout,
                header: None,
                chunks,
                sessions: 1,
                trailing_bytes: 0,
            })
        }
        Layout::MultiThreaded => {
            let base = BANNER_SIZE;
            let header = MultiThreadedHeader {
                main_chunks_per_thread: read_u64_at(len, read, base)?,
                prefix_chunks_per_thread: read_u64_at(len, read, base + 8)?,
                prefix_thread_count: read_u64_at(len, read, base + 16)?,
                main_thread_count: read_u64_at(len, read, base + 24)?,
                chunk_uncompressed_size: read_u64_at(len, read, base + 32)?,
            };
            let mut offset = base + MULTITHREADED_HEADER_SIZE;
            // every chunk takes at least 8 bytes, which bounds the counts before any loop runs
            let max_chunks = (len / CHUNK_HEADER_SIZE) as u64;
            let groups = [
                (header.prefix_thread_count, header.prefix_chunks_per_thread),
                (header.main_thread_count, header.main_chunks_per_thread),
            ];
            let mut total: u64 = 0;
            for (threads, per_thread) in groups {
                if threads == 0 || per_thread == 0 {
                    continue;
                }
                let n = threads
                    .checked_mul(per_thread)
                    .ok_or(Error::Framing("chunk count overflow"))?;
                total = total
                    .checked_add(n)
                    .ok_or(Error::Framing("chunk count overflow"))?;
                if total > max_chunks {
                    return Err(Error::Framing("more chunks announced than the part can hold"));
                }
            }
            let mut session = 0usize;
            for (threads, per_thread) in groups {
                if threads == 0 || per_thread == 0 {
                    continue;
                }
                for _ in 0..threads {
                    for _ in 0..per_thread {
                        let (chunk, end) = read_chunk(len, read, offset, session)?;
                        chunks.push(chunk);
                        offset = end;
                    }
                    session += 1;
                }
            }
            Ok(Framing {
                layout,
                header: Some(header),
                chunks,
                sessions: session,
                trailing_bytes: len - offset,
            })
        }
    }
}

/// Describe the framing of a `DataModel` part: layout, chunk envelopes and block headers.
pub fn inspect_datamodel(part: &[u8]) -> Result<DataModelInfo, Error> {
    inspect_source(&part)
}

/// [`inspect_datamodel`] of a part read where it is: its envelopes and block headers.
pub fn inspect_source(part: &dyn PartSource) -> Result<DataModelInfo, Error> {
    let size = part.size();
    let reader = part.reader()?;
    let parsed = framing(size, &mut |at, buf| reader.read(at, buf))?;
    let mut chunks = Vec::with_capacity(parsed.chunks.len());
    let mut total_uncompressed: u64 = 0;
    for c in &parsed.chunks {
        let mut blocks = Vec::new();
        let mut at = c.payload.start;
        while at < c.payload.end {
            let mut head = [0u8; crate::BLOCK_HEADER_SIZE];
            let head = head
                .get_mut(..(c.payload.end - at).min(crate::BLOCK_HEADER_SIZE))
                .ok_or(Error::Internal("block header"))?;
            reader.read(at, head)?;
            let h = BlockHeader::parse(head)?;
            at = at
                .checked_add(h.block_size())
                .ok_or(Error::Framing("block size overflow"))?;
            if at > c.payload.end {
                return Err(Error::Truncated("block extends past its chunk"));
            }
            blocks.push(h);
        }
        total_uncompressed += u64::from(c.uncompressed_size);
        chunks.push(ChunkInfo {
            offset: c.offset,
            session: c.session,
            uncompressed_size: c.uncompressed_size,
            compressed_size: c.payload.len() as u32,
            blocks,
        });
    }
    if parsed.layout == Layout::Uncompressed {
        total_uncompressed = size as u64;
    }
    let banner = match parsed.layout {
        Layout::Uncompressed => Vec::new(),
        _ => {
            let mut banner = vec![0u8; size.min(BANNER_SIZE)];
            reader.read(0, &mut banner)?;
            banner
        }
    };
    Ok(DataModelInfo {
        layout: parsed.layout,
        banner,
        multithreaded_header: parsed.header,
        chunks,
        sessions: parsed.sessions,
        total_uncompressed,
        trailing_bytes: parsed.trailing_bytes,
    })
}

/// Decompress a PBIX `DataModel` part (or a PBIP `cache.abf`) to the raw ABF bytes.
///
/// `limit` caps the decompressed size; exceeding it is an error, as is any chunk whose
/// decompressed size differs from its envelope. The sizes the chunk envelopes declare are
/// summed and checked against `limit` before anything is decoded or allocated.
///
/// Decodes on up to [`MAX_DECODE_THREADS`](crate::MAX_DECODE_THREADS) threads
/// (`docs/formats/xpress9.md` §7); the output is allocated in one piece once every block header
/// has been checked. The result, and the error for a malformed part, are the same as
/// [`decompress_datamodel_reference`]'s.
pub fn decompress_datamodel(part: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
    decompress_datamodel_with(part, limit, 0)
}

/// [`decompress_datamodel`] on at most `threads` threads (0 = automatic, at most
/// [`MAX_DECODE_THREADS`](crate::MAX_DECODE_THREADS); 1 = the calling thread only). The output
/// does not depend on it.
pub fn decompress_datamodel_with(part: &[u8], limit: usize, threads: usize) -> Result<Vec<u8>, Error> {
    let parsed = parse(part)?;
    if let Some(early) = check_declared(part, &parsed, limit) {
        return early;
    }
    if let Some(out) = dec_par::decode(&units(&parsed), WINDOW_SIZE_LOG2_MAX, threads) {
        return Ok(out);
    }
    // a malformed (or merely unusual) stream: the reference decoder has the last word
    decompress_parsed_reference(&parsed, limit)
}

/// The reference decoder: one [`Decoder`] on the calling thread, a direct port of upstream's
/// streaming decoder. [`decompress_datamodel`] gives the same bytes and errors, faster.
pub fn decompress_datamodel_reference(part: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
    let parsed = parse(part)?;
    if let Some(early) = check_declared(part, &parsed, limit) {
        return early;
    }
    decompress_parsed_reference(&parsed, limit)
}

/// Checks that `part` decompresses to exactly `expected` (`Ok(false)` if it decodes to other
/// bytes; an error if it does not decode within `expected.len()` bytes). This is what
/// `decompress_datamodel(part, expected.len())? == expected` answers, but without building the
/// output: the blocks are decoded in parallel, each against `expected` as its history, and
/// compared as they come (`docs/formats/xpress9.md` §7).
pub fn verify_datamodel(part: &[u8], expected: &[u8]) -> Result<bool, Error> {
    verify_datamodel_with(part, expected, 0)
}

/// [`verify_datamodel`] on at most `threads` threads (0 = automatic).
pub fn verify_datamodel_with(part: &[u8], expected: &[u8], threads: usize) -> Result<bool, Error> {
    let parsed = parse(part)?;
    if parsed.layout == Layout::Uncompressed {
        return Ok(part == expected);
    }
    if dec_par::verify(&units(&parsed), expected, WINDOW_SIZE_LOG2_MAX, threads) == Some(true) {
        return Ok(true);
    }
    // not verified: let the reference decoder give the exact answer (a mismatch or an error)
    Ok(decompress_datamodel_reference(part, expected.len())? == expected)
}

/// Whether the fast decoder alone decodes `part` (on the calling thread), without falling back
/// to the reference decoder. A diagnostic for tests and benchmarks.
#[doc(hidden)]
pub fn decodes_on_fast_path(part: &[u8]) -> bool {
    parse(part).is_ok_and(|parsed| {
        parsed.layout != Layout::Uncompressed
            && dec_par::decode(&units(&parsed), WINDOW_SIZE_LOG2_MAX, 1).is_some()
    })
}

/// The chunks as decoder units: (session, payload, expected size).
pub(crate) fn units<'a>(parsed: &Parsed<'a>) -> Vec<Unit<'a>> {
    parsed
        .chunks
        .iter()
        .map(|c| (c.session, c.payload, c.uncompressed_size as usize))
        .collect()
}

/// The checks done before decoding: an uncompressed part is returned as is, and declared
/// sizes beyond `limit` are refused. `None` when decoding should go ahead.
fn check_declared(part: &[u8], parsed: &Parsed<'_>, limit: usize) -> Option<Result<Vec<u8>, Error>> {
    if parsed.layout == Layout::Uncompressed {
        if part.len() > limit {
            return Some(Err(Error::LimitExceeded(limit)));
        }
        return Some(Ok(part.to_vec()));
    }
    let declared = parsed
        .chunks
        .iter()
        .try_fold(0usize, |acc, c| acc.checked_add(c.uncompressed_size as usize));
    if declared.is_none_or(|d| d > limit) {
        return Some(Err(Error::LimitExceeded(limit)));
    }
    None
}

fn decompress_parsed_reference(parsed: &Parsed<'_>, limit: usize) -> Result<Vec<u8>, Error> {
    let mut decoder = Decoder::new(WINDOW_SIZE_LOG2_MAX)?;
    let mut out: Vec<u8> = Vec::new();
    let mut current_session = usize::MAX;
    for chunk in &parsed.chunks {
        if chunk.session != current_session {
            decoder.start_session();
            current_session = chunk.session;
        }
        let expected = chunk.uncompressed_size as usize;
        let room = limit.saturating_sub(out.len());
        if expected > room {
            return Err(Error::LimitExceeded(limit));
        }
        out.try_reserve(expected.min(64 << 20))
            .map_err(|_| Error::LimitExceeded(limit))?;
        let produced = decoder.decode_blocks(chunk.payload, &mut out, expected)?;
        if produced != expected {
            return Err(Error::SizeMismatch {
                expected,
                actual: produced,
            });
        }
    }
    Ok(out)
}

/// The 102-byte single-threaded banner: [`SINGLE_THREADED_BANNER_TEXT`] as UTF-16LE, then NUL.
pub fn single_threaded_banner() -> Vec<u8> {
    let mut out: Vec<u8> = SINGLE_THREADED_BANNER_TEXT
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    out.resize(BANNER_SIZE, 0);
    out
}

/// How [`compress_with_plan`] runs the encoder. Every mode writes the same single-threaded
/// layout (one XPress9 session: one session signature, block indices counting across chunks)
/// with the plan's window, MTF and minimum-match settings, and every mode is deterministic: the
/// same input and plan give the same bytes on every platform and for every thread count.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CompressionMode {
    /// One encoder runs over the whole part, so history and MTF state carry across chunks.
    /// With [`EncoderParams::power_bi_desktop`] this reproduces the stream Desktop writes,
    /// byte for byte apart from the session signature and the header CRC. Single-threaded,
    /// and the slowest mode.
    Exact,
    /// Each chunk is compressed by its own encoder, primed with up to [`PARALLEL_HISTORY`]
    /// bytes of the input that precede the chunk (so matches still reach back into earlier
    /// chunks) and started with a fresh MTF state. The chunks run in parallel and their blocks
    /// are then renumbered into one session. Any XPress9 decoder reads the result as one
    /// session (each block header carries its own MTF state), but it is not Desktop's byte
    /// sequence. Same match search as the plan, so about as small as [`CompressionMode::Exact`].
    Balanced,
    /// [`CompressionMode::Balanced`] with a lookup depth of at most 1, which also selects
    /// upstream's small 2^12-entry hash table: several times faster again per thread, for a
    /// part a few percent larger. A chunk of [`ALONE_FROM`] bytes or more is not primed: it decodes
    /// without those before it. The default.
    #[default]
    Fast,
}

/// [`CompressionMode::Balanced`] and [`CompressionMode::Fast`]: bytes of preceding input each
/// chunk's encoder is primed with (capped at half the window).
pub const PARALLEL_HISTORY: usize = 256 << 10;

/// Bytes from which a chunk of [`CompressionMode::Fast`] is compressed as if it were the first. Reading a column
/// then decodes its own chunks and no other, on every thread at once; primed, each led to the one before it. A chunk
/// of 2 MiB is less than 0.1 % larger for it (docs/formats/xpress9.md §6.1).
pub(crate) const ALONE_FROM: usize = 1 << 20;

/// [`FramingPlan::threads`] = 0 uses the machine's parallelism, capped at this many threads
/// (each worker holds an encoder of about `9 * 2^window` bytes).
pub const MAX_AUTO_THREADS: usize = 8;

/// The writer's settings, derived from the framing of the part being replaced (or defaults).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FramingPlan {
    /// [`BANNER_SIZE`] bytes.
    pub banner: Vec<u8>,
    pub params: EncoderParams,
    /// `Xpress9Flag_*` runtime flags of the encoder.
    pub encoder_flags: u32,
    /// Uncompressed bytes per chunk.
    pub chunk_size: usize,
    /// Exact (Desktop's bytes, sequential), balanced or fast (parallel chunks; fast is the
    /// default).
    pub mode: CompressionMode,
    /// Worker threads of the parallel modes; 0 = automatic (see [`MAX_AUTO_THREADS`]). The
    /// output does not depend on it.
    pub threads: usize,
    /// Ranges of the input read a few bytes at a time: the chunks of [`DEFAULT_CHUNK_SIZE`] that hold some of them are
    /// cut in chunks of [`FINE_CHUNK_SIZE`], and the blocks say where the others are ([`Appended`]). [`CompressionMode::Exact`]
    /// and other chunk sizes know none.
    ///
    /// `None`, the default: no chunk is cut and no block says a length. Power BI Desktop was seen to open such parts, and
    /// not yet one of the others (docs/formats/xpress9.md §6.1.2).
    pub fine: Option<Vec<Range<usize>>>,
}

impl FramingPlan {
    /// The settings [`compress_datamodel`] uses for `like`:
    ///
    /// - banner: the sample's own bytes when the sample is single-threaded (Desktop's banner,
    ///   byte for byte), else [`single_threaded_banner`];
    /// - encoder: [`EncoderParams::power_bi_desktop`], with the window size, MTF entry count and
    ///   minimum match lengths of the sample's first block header (the lookup depth and the
    ///   lazy evaluation are not recorded in a stream);
    /// - chunk size: the first chunk's size of a single-threaded sample with several chunks, the
    ///   `chunk_uncompressed_size` of a multithreaded sample, else [`DEFAULT_CHUNK_SIZE`]
    ///   ([`FINE_CHUNK_SIZE`] is that of a chunk of [`FramingPlan::fine`], whose others have the default);
    /// - mode: [`CompressionMode::Fast`], with an automatic thread count.
    pub fn new(like: Option<&DataModelInfo>) -> FramingPlan {
        let (mut params, encoder_flags) = EncoderParams::power_bi_desktop();
        let mut banner = single_threaded_banner();
        let mut chunk_size = DEFAULT_CHUNK_SIZE;
        if let Some(info) = like {
            if info.layout == Layout::SingleThreaded
                && info.banner.len() == BANNER_SIZE
                && detect_layout(&info.banner).ok() == Some(Layout::SingleThreaded)
            {
                banner.clone_from(&info.banner);
            }
            if let Some(b) = info.chunks.first().and_then(|c| c.blocks.first()) {
                let window = b.window_size_log2();
                if (WINDOW_SIZE_LOG2_MIN..=WINDOW_SIZE_LOG2_MAX).contains(&window) {
                    params.window_size_log2 = window;
                }
                if matches!(b.mtf_entry_count(), 0 | 2 | 4) {
                    params.mtf_entry_count = b.mtf_entry_count();
                }
                let (ptr, mtf) = (b.ptr_min_match_length(), b.mtf_min_match_length());
                if (3..=4).contains(&ptr) && (2..=3).contains(&mtf) {
                    params.ptr_min_match_length = ptr;
                    params.mtf_min_match_length = mtf;
                }
            }
            let sampled = match (info.layout, info.multithreaded_header) {
                (Layout::SingleThreaded, _) if info.chunks.len() > 1 => {
                    info.chunks.first().map(|c| u64::from(c.uncompressed_size))
                }
                (Layout::MultiThreaded, Some(h)) => Some(h.chunk_uncompressed_size),
                _ => None,
            };
            let own = |s: &u64| CHUNK_SIZE_RANGE.contains(s) && *s != FINE_CHUNK_SIZE as u64;
            if let Some(size) = sampled.filter(own) {
                chunk_size = usize::try_from(size).unwrap_or(DEFAULT_CHUNK_SIZE);
            }
        }
        FramingPlan {
            banner,
            params,
            encoder_flags,
            chunk_size,
            mode: CompressionMode::default(),
            threads: 0,
            fine: None,
        }
    }

    /// The same plan with these [`FramingPlan::fine`].
    pub fn with_fine(mut self, fine: Option<Vec<Range<usize>>>) -> FramingPlan {
        self.fine = fine;
        self
    }

    /// The numbers of the chunks of [`DEFAULT_CHUNK_SIZE`] that are cut, for `len` bytes: those of [`FramingPlan::fine`], and
    /// the first of each [`GROUP`].
    pub(crate) fn fine_cells(&self, len: usize) -> BTreeSet<usize> {
        let Some(fine) = self
            .fine
            .as_ref()
            .filter(|_| self.chunk_size == DEFAULT_CHUNK_SIZE)
        else {
            return BTreeSet::new();
        };
        let cells = |r: &Range<usize>| {
            r.start.min(len) / DEFAULT_CHUNK_SIZE..r.end.min(len).div_ceil(DEFAULT_CHUNK_SIZE)
        };
        let fine = fine.iter().filter(|r| !r.is_empty()).flat_map(cells);
        // (the first of each group too: a small chunk has no match as far as the distances that say its length, so
        // it always says it)
        let groups = (0..len).step_by(GROUP).filter(|_| len > GROUP);
        fine.chain(groups.map(|at| at / DEFAULT_CHUNK_SIZE)).collect()
    }

    /// Where each chunk of an input of `len` bytes ends, the chunks `fine` ([`FramingPlan::fine_cells`]) being cut.
    pub(crate) fn ends(&self, len: usize, fine: &BTreeSet<usize>) -> Vec<usize> {
        let size = self.chunk_size.max(1);
        let mut ends = Vec::with_capacity(len.div_ceil(size));
        for cell in 0..len.div_ceil(size) {
            let start = cell.saturating_mul(size);
            let end = start.saturating_add(size).min(len);
            if fine.contains(&cell) {
                ends.extend((start..end).step_by(FINE_CHUNK_SIZE).skip(1));
            }
            ends.push(end);
        }
        ends
    }

    /// An error when nothing can be written with these settings.
    pub(crate) fn check(&self) -> Result<(), Error> {
        if self.banner.len() != BANNER_SIZE {
            return Err(Error::BadArgument("the banner must be 102 bytes"));
        }
        if self.chunk_size == 0 || self.chunk_size > MAX_CHUNK_SIZE {
            return Err(Error::BadArgument("chunk size out of range (1 byte to 2 MiB)"));
        }
        Ok(())
    }

    /// The settings the encoders of the parallel modes run with.
    pub(crate) fn parallel(&self) -> FramingPlan {
        let mut plan = self.clone();
        if plan.mode == CompressionMode::Fast {
            plan.params.lookup_depth = plan.params.lookup_depth.min(1);
        }
        plan
    }

    /// Bytes of the input before a chunk that its encoder of the parallel modes is primed with.
    fn history(&self) -> usize {
        if self.mode == CompressionMode::Fast && self.chunk_size >= ALONE_FROM {
            0
        } else {
            PARALLEL_HISTORY
        }
    }

    /// Whether the chunks say the checksum of what they decode to ([`crate::sums`]): those compressed on their own, of
    /// one block each.
    fn says_sums(&self) -> bool {
        self.history() == 0
            && self.params.mtf_entry_count == 4
            && self.params.window_size_log2 == WINDOW_SIZE_LOG2_MAX
    }

    /// Whether some of them also say how many bytes the next ones take ([`Appended`]).
    pub(crate) fn says_lengths(&self) -> bool {
        self.fine.is_some() && self.says_sums() && self.chunk_size == DEFAULT_CHUNK_SIZE
    }

    /// The same plan with another [`CompressionMode`].
    pub fn with_mode(mut self, mode: CompressionMode) -> FramingPlan {
        self.mode = mode;
        self
    }
}

/// A session seed derived from the content (FNV-1a over the length and the first and last
/// 64 KiB, mixed with their CRC), so the output is reproducible for a given input. The decoder
/// only checks that the signature is constant within a session (docs/formats/xpress9.md §6.2).
pub(crate) fn session_seed(abf: &Input<'_>) -> Result<u64, Error> {
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let len = abf.len();
    let head = abf.get(0..len.min(1 << 16))?;
    let tail = abf.get(len.saturating_sub(1 << 16)..len)?;
    let size = (len as u64).to_le_bytes();
    for b in size.iter().chain(head.iter()).chain(tail.iter()) {
        h ^= u64::from(*b);
        h = h.wrapping_mul(PRIME);
    }
    Ok(h ^ u64::from(xpress9_crc32(&tail, xpress9_crc32(&head, 0))))
}

/// The bytes to compress: all in memory, or read a range at a time.
pub(crate) enum Input<'a> {
    Whole(&'a [u8]),
    Ranges {
        len: usize,
        read: ReadRange<'a>,
        done: Option<Done<'a>>,
    },
}

/// Told a place in the bytes to compress, those before it being asked for no more.
pub(crate) type Done<'a> = &'a (dyn Fn(usize) + Sync);

/// Reads a range of the bytes to compress, from several threads at once.
pub(crate) type ReadRange<'a> = &'a (dyn Fn(Range<usize>) -> Result<Vec<u8>, Error> + Sync);

impl Input<'_> {
    pub(crate) fn len(&self) -> usize {
        match self {
            Input::Whole(b) => b.len(),
            Input::Ranges { len, .. } => *len,
        }
    }

    pub(crate) fn get(&self, range: Range<usize>) -> Result<Cow<'_, [u8]>, Error> {
        let bad = Error::Internal("range of the input");
        match self {
            Input::Whole(b) => b.get(range).map(Cow::Borrowed).ok_or(bad),
            Input::Ranges { read, .. } => {
                let size = range.len();
                let bytes = read(range)?;
                if bytes.len() == size {
                    Ok(Cow::Owned(bytes))
                } else {
                    Err(bad)
                }
            }
        }
    }
}

/// Compresses an ABF into a PBIX `DataModel` part (or a PBIP `cache.abf`) in the
/// single-threaded layout Desktop writes: the 102-byte banner, then for every
/// [`FramingPlan::chunk_size`] bytes of input one chunk envelope (u32 uncompressed size, u32
/// compressed size) holding the XPress9 blocks of that chunk. All chunks belong to one
/// decoder session (one session signature, block indices counting across chunks); each chunk
/// is flushed, so it decodes to exactly its envelope size.
///
/// With `like` (the [`inspect_datamodel`] of the part being replaced) the banner, encoder
/// parameters and chunk size follow that part (see [`FramingPlan::new`]). The chunks are
/// compressed in parallel with a shallow match search ([`CompressionMode::Fast`]); through
/// [`compress_with_plan`] with [`CompressionMode::Exact`], re-compressing the ABF a Desktop
/// part decodes to gives Desktop's bytes back apart from each block's session signature and
/// header CRC.
///
/// Round trip: `decompress_datamodel(&compress_datamodel(abf, like)?, abf.len()) == abf`.
pub fn compress_datamodel(abf: &[u8], like: Option<&DataModelInfo>) -> Result<Vec<u8>, Error> {
    compress_with_plan(abf, &FramingPlan::new(like))
}

/// [`compress_datamodel`] with [`FramingPlan::fine`], that gives up when `ends` say so ([`Error::OutOfTime`]).
pub fn compress_datamodel_until(
    abf: &[u8],
    like: Option<&DataModelInfo>,
    fine: Option<Vec<Range<usize>>>,
    ends: &Ends,
) -> Result<Vec<u8>, Error> {
    compress_until(abf, &FramingPlan::new(like).with_fine(fine), ends)
}

/// [`compress_datamodel`] with explicit settings.
pub fn compress_with_plan(abf: &[u8], plan: &FramingPlan) -> Result<Vec<u8>, Error> {
    compress_until(abf, plan, &Ends::default())
}

fn compress_until(abf: &[u8], plan: &FramingPlan, ends: &Ends) -> Result<Vec<u8>, Error> {
    plan.check()?;
    let mut out = Vec::new();
    out.extend_from_slice(&plan.banner);
    if abf.is_empty() {
        return Ok(out);
    }
    let input = Input::Whole(abf);
    let seed = session_seed(&input)?;
    match plan.mode {
        CompressionMode::Exact => {
            let mut encoder = Encoder::with_flags(plan.params.window_size_log2, plan.encoder_flags)?;
            encoder.start_session(&plan.params, seed)?;
            for chunk in abf.chunks(plan.chunk_size) {
                if ends.passed() {
                    return Err(Error::OutOfTime);
                }
                let payload = encoder.compress(chunk, true)?;
                push_chunk(&mut out, chunk.len(), &payload)?;
            }
        }
        CompressionMode::Balanced | CompressionMode::Fast => {
            let work = ChunkWork {
                input,
                chunk_ends: plan.ends(abf.len(), &plan.fine_cells(abf.len())),
                plan: plan.parallel(),
                seed,
                ends,
                verified: false,
            };
            let mut to = Appended::new(&mut out, &work.plan);
            work.append(0..work.chunk_ends.len(), &mut to)?;
            to.finish()?;
        }
    }
    Ok(out)
}

/// Appends one chunk envelope and its payload.
fn push_chunk(out: &mut dyn PartSink, uncompressed: usize, payload: &[u8]) -> Result<(), Error> {
    out.reserve(CHUNK_HEADER_SIZE.saturating_add(payload.len()))?;
    out.put(&envelope(uncompressed, payload.len())?)?;
    out.put(payload)
}

fn envelope(uncompressed: usize, compressed: usize) -> Result<[u8; CHUNK_HEADER_SIZE], Error> {
    let uncompressed = u32::try_from(uncompressed).map_err(|_| Error::Internal("chunk size"))?;
    let compressed =
        u32::try_from(compressed).map_err(|_| Error::Framing("a compressed chunk exceeds 4 GiB"))?;
    Ok((u64::from(compressed) << 32 | u64::from(uncompressed)).to_le_bytes())
}

/// Rewrites the block index (header word 6) of every block in `payload` so they continue the
/// session's count from `*next`, and recomputes each header CRC (word 7). Blocks of another session
/// take this one's `signature` (word 5).
pub(crate) fn renumber_blocks(
    payload: &mut [u8],
    next: &mut u32,
    signature: Option<u32>,
) -> Result<(), Error> {
    let mut at = 0usize;
    while at < payload.len() {
        let block = payload.get_mut(at..).ok_or(Error::Internal("block range"))?;
        let size = BlockHeader::parse(block)?.block_size();
        let header = block
            .get_mut(..crate::BLOCK_HEADER_SIZE)
            .ok_or(Error::Internal("block header"))?;
        if let Some(s) = signature {
            header
                .get_mut(20..24)
                .ok_or(Error::Internal("block header"))?
                .copy_from_slice(&s.to_le_bytes());
        }
        header
            .get_mut(24..28)
            .ok_or(Error::Internal("block header"))?
            .copy_from_slice(&next.to_le_bytes());
        let crc = xpress9_crc32(header.get(..28).ok_or(Error::Internal("block header"))?, 0);
        header
            .get_mut(28..32)
            .ok_or(Error::Internal("block header"))?
            .copy_from_slice(&crc.to_le_bytes());
        *next = next
            .checked_add(1)
            .ok_or(Error::Framing("too many XPress9 blocks"))?;
        at = at
            .checked_add(size)
            .filter(|&a| a <= payload.len() && size > 0)
            .ok_or(Error::Internal("block size"))?;
    }
    Ok(())
}

/// The worker count for `chunks` chunks.
fn worker_count(plan: &FramingPlan, chunks: usize) -> usize {
    let wanted = if plan.threads == 0 {
        std::thread::available_parallelism()
            .map_or(1, std::num::NonZero::get)
            .min(MAX_AUTO_THREADS)
    } else {
        plan.threads
    };
    wanted.clamp(1, chunks.max(1))
}

/// Chunks compressed on their own, each by an encoder primed with the bytes before it
/// ([`CompressionMode::Balanced`], [`CompressionMode::Fast`]).
pub(crate) struct ChunkWork<'a> {
    pub input: Input<'a>,
    /// [`FramingPlan::parallel`].
    pub plan: FramingPlan,
    /// Where each chunk ends in the input.
    pub chunk_ends: Vec<usize>,
    pub seed: u64,
    pub ends: &'a Ends,
    /// Each chunk is decoded again and compared before it is kept.
    pub verified: bool,
}

/// Takes the bytes of a part as they are compressed, in order.
pub trait PartSink: Send {
    fn put(&mut self, bytes: &[u8]) -> Result<(), Error>;

    /// Told that `bytes` more come at most.
    fn reserve(&mut self, _bytes: usize) -> Result<(), Error> {
        Ok(())
    }
}

impl PartSink for Vec<u8> {
    fn put(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.extend_from_slice(bytes);
        Ok(())
    }

    fn reserve(&mut self, bytes: usize) -> Result<(), Error> {
        self.try_reserve(bytes).map_err(|_| Error::LimitExceeded(bytes))
    }
}

/// A part being written: where its bytes go, and how many blocks they hold.
///
/// Where the plan says lengths ([`FramingPlan::fine`]), the chunks of [`GROUP`] bytes of input are held
/// until the last of them is there: the first says how many bytes they all take, for a reader to go from one group to the next
/// ([`crate::dec_cells`]), and the first of a chunk that was cut says how many that one takes.
pub(crate) struct Appended<'o> {
    out: &'o mut dyn PartSink,
    blocks: u32,
    says: bool,
    /// Bytes of input appended.
    at: usize,
    held: Vec<u8>,
    /// Where the chunks of [`DEFAULT_CHUNK_SIZE`] start in `held`, and whether each was cut.
    cells: Vec<(usize, bool)>,
}

impl<'o> Appended<'o> {
    pub fn new(out: &'o mut dyn PartSink, plan: &FramingPlan) -> Self {
        Appended {
            out,
            blocks: 0,
            says: plan.says_lengths(),
            at: 0,
            held: Vec::new(),
            cells: Vec::new(),
        }
    }

    /// Appends the chunk of `payload`, which decodes to `len` bytes, its blocks numbered on; of another session, they
    /// take this one's `signature`.
    pub fn chunk(&mut self, len: usize, payload: &mut [u8], signature: Option<u32>) -> Result<(), Error> {
        renumber_blocks(payload, &mut self.blocks, signature)?;
        if !self.says {
            return push_chunk(self.out, len, payload);
        }
        if self.at.is_multiple_of(GROUP) {
            self.finish()?;
        }
        if self.at.is_multiple_of(DEFAULT_CHUNK_SIZE) {
            self.cells.push((self.held.len(), len <= FINE_CHUNK_SIZE));
        }
        let more = CHUNK_HEADER_SIZE.saturating_add(payload.len());
        let failed = |_| Error::LimitExceeded(more);
        self.held.try_reserve(more).map_err(failed)?;
        self.held.extend_from_slice(&envelope(len, payload.len())?);
        self.held.extend_from_slice(payload);
        self.at = self.at.saturating_add(len);
        Ok(())
    }

    /// Gives the chunks held to the part.
    pub fn finish(&mut self) -> Result<(), Error> {
        let end = self.held.len();
        let ends: Vec<usize> = (self.cells.iter().skip(1).map(|c| c.0)).chain([end]).collect();
        for (i, ((start, cut), next)) in self.cells.iter().zip(ends).enumerate() {
            let takes = match (i, cut) {
                (0, _) => end,
                (_, true) => next.saturating_sub(*start),
                (_, false) => continue,
            };
            let chunk = self
                .held
                .get_mut(*start..)
                .and_then(|c| c.split_at_mut_checked(CHUNK_HEADER_SIZE));
            let (sizes, blocks) = chunk.ok_or(Error::Internal("chunk range"))?;
            let sizes = sizes.first_chunk().ok_or(Error::Internal("chunk range"))?;
            let sizes = u64::from_le_bytes(*sizes);
            let payload = blocks.get_mut(..(sizes >> 32) as usize);
            sums::say_length(
                payload.ok_or(Error::Internal("chunk range"))?,
                sizes as u32,
                takes,
            );
        }
        self.cells.clear();
        self.out.put(&self.held)?;
        self.held.clear();
        Ok(())
    }
}

impl ChunkWork<'_> {
    /// The bytes of chunk `index` in the input.
    pub(crate) fn chunk(&self, index: usize) -> Range<usize> {
        let len = self.input.len();
        let end = |i: usize| self.chunk_ends.get(i).copied().unwrap_or(len);
        index.checked_sub(1).map_or(0, end)..end(index)
    }

    /// The chunks before `next` are compressed: tells the input so.
    pub(crate) fn done_before(&self, next: usize) {
        if let Input::Ranges { done: Some(done), .. } = self.input {
            // (the next chunk is primed with what precedes it)
            done(
                self.chunk(next)
                    .start
                    .min(self.input.len())
                    .saturating_sub(self.plan.history()),
            );
        }
    }

    /// One chunk: a fresh session (block indices from 0), primed with the input that precedes it.
    fn compress(&self, encoder: &mut Encoder, index: usize) -> Result<Vec<u8>, Error> {
        let Range { start, end } = self.chunk(index);
        let from = start.saturating_sub(self.plan.history());
        let bytes = self.input.get(from..end)?;
        let (history, chunk) = bytes
            .split_at_checked(start.saturating_sub(from))
            .ok_or(Error::Internal("chunk range"))?;
        encoder.start_session(&self.plan.params, self.seed)?;
        if !history.is_empty() {
            encoder.prime(history)?;
        }
        if self.plan.says_sums() {
            encoder.start_with(sums::distances(sums::of(chunk), self.plan.says_lengths()))?;
        }
        let payload = encoder.compress(chunk, true)?;
        if self.verified && !dec_par::verify_after(&payload, &bytes, history.len(), WINDOW_SIZE_LOG2_MAX) {
            return Err(Error::Internal("a compressed chunk does not read back"));
        }
        Ok(payload)
    }

    /// Appends the chunks `run` to `to`, in order, compressed independently on up to
    /// [`worker_count`] threads. Workers take chunk indices from a shared counter and hand their
    /// results to one [`Ordered`], so the output does not depend on scheduling.
    pub(crate) fn append(&self, run: Range<usize>, to: &mut Appended<'_>) -> Result<(), Error> {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::sync::{Mutex, PoisonError};

        let workers = worker_count(&self.plan, run.len());
        let ordered = Mutex::new(Ordered {
            work: self,
            to,
            next: run.start,
            ahead: std::collections::BTreeMap::new(),
            failed: None,
        });
        let next = AtomicUsize::new(run.start);
        let failed = AtomicBool::new(false);
        let put = |i: usize, r: Result<Vec<u8>, Error>| {
            let mut o = ordered.lock().unwrap_or_else(PoisonError::into_inner);
            o.put(i, r);
            if o.failed.is_some() {
                failed.store(true, Ordering::Relaxed);
            }
        };
        let worker = || {
            let mut encoder =
                match Encoder::with_flags(self.plan.params.window_size_log2, self.plan.encoder_flags) {
                    Ok(e) => e,
                    Err(e) => return put(usize::MAX, Err(e)),
                };
            if self.plan.mode == CompressionMode::Fast {
                encoder.skip_where_matches_are_few();
            }
            while !failed.load(Ordering::Relaxed) {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= run.end {
                    break;
                }
                if self.ends.passed() {
                    return put(i, Err(Error::OutOfTime));
                }
                put(i, self.compress(&mut encoder, i));
            }
        };
        std::thread::scope(|scope| {
            // the calling thread is one of the workers; a thread that cannot be spawned only
            // leaves more chunks to the others
            let handles: Vec<_> = (1..workers)
                .filter_map(|_| std::thread::Builder::new().spawn_scoped(scope, worker).ok())
                .collect();
            worker();
            for handle in handles {
                if handle.join().is_err() {
                    put(usize::MAX, Err(Error::Internal("encoder thread panicked")));
                }
            }
        });
        let done = ordered.into_inner().unwrap_or_else(PoisonError::into_inner);
        match done.failed {
            Some((_, e)) => Err(e),
            None if done.next == run.end => Ok(()),
            None => Err(Error::Internal("a chunk was not compressed")),
        }
    }
}

/// The part being written by the parallel modes: chunks end in any order and are appended in
/// theirs, so only those ahead of a chunk still being compressed are held beside the part.
struct Ordered<'w, 'a, 'o> {
    work: &'w ChunkWork<'a>,
    to: &'w mut Appended<'o>,
    /// The next chunk to append.
    next: usize,
    ahead: std::collections::BTreeMap<usize, Vec<u8>>,
    /// The error of the lowest chunk, independently of scheduling.
    failed: Option<(usize, Error)>,
}

impl Ordered<'_, '_, '_> {
    fn put(&mut self, index: usize, payload: Result<Vec<u8>, Error>) {
        match payload {
            Ok(p) => {
                self.ahead.insert(index, p);
            }
            Err(e) => self.fail(index, e),
        }
        while self.failed.is_none()
            && let Some(mut payload) = self.ahead.remove(&self.next)
        {
            let at = self.next;
            let len = self.work.chunk(at).len();
            let done = self.to.chunk(len, &mut payload, None);
            if let Err(e) = done {
                self.fail(at, e);
            }
            self.next = at.saturating_add(1);
            self.work.done_before(self.next);
        }
    }

    fn fail(&mut self, index: usize, e: Error) {
        if self.failed.as_ref().is_none_or(|(j, _)| index < *j) {
            self.failed = Some((index, e));
        }
    }
}
