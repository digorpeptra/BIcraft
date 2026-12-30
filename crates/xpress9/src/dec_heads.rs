//! The headers of a part's blocks read ahead of the walk that lists them. Each says where the next one is, so
//! one walk waits for the disk at every chunk, a hundred microseconds each: here several walks start at places
//! spread over the part. Original bicraft code.
//! Role: read xpress9 (incremental)
//!
//! Where a walk starts is a guess: the first bytes after its place that look like a chunk. Nothing is decided here.
//! The walk that lists the blocks starts at the first one as always, takes the headers found here where it comes to one
//! ([`Heads::read`]) and reads the others: a wrong guess costs its reads.

use std::collections::HashMap;

use crate::datamodel::{BANNER_SIZE, CHUNK_HEADER_SIZE, MAX_CHUNK_SIZE};
use crate::dec_ranges::{PartReader, PartSource};
use crate::{BLOCK_HEADER_SIZE, BlockHeader, Error, XPRESS9_MAGIC};

/// Bytes of a part each walk goes over, about: some thirty chunks.
const SHARE: usize = 64 << 20;

/// Walks at once, at most: they wait for the disk, not for a processor.
const WALKS: usize = 16;

/// Bytes read at once to look for a chunk.
const LOOKED_AT: usize = 256 << 10;

/// An envelope and the header of its first block.
const HEAD: usize = CHUNK_HEADER_SIZE + BLOCK_HEADER_SIZE;

/// A head and its place.
const TOLD: usize = 8 + HEAD;

/// Headers by their place in the part.
#[derive(Default)]
pub(crate) struct Heads(HashMap<usize, [u8; HEAD]>);

impl Heads {
    /// Those of `source`, or some of them: none of a small part, or one in memory.
    pub fn of(source: &dyn PartSource) -> Heads {
        match source.heads() {
            Some(known) => Self::told(&known),
            None => Self::by(source, SHARE),
        }
    }

    /// Those [`Heads::told_as`] gave.
    fn told(known: &[u8]) -> Heads {
        let one = |b: &[u8; TOLD]| {
            let (at, head) = b.split_first_chunk::<8>()?;
            let at = usize::try_from(u64::from_le_bytes(*at)).ok()?;
            Some((at, *head.first_chunk::<HEAD>()?))
        };
        Heads(known.as_chunks::<TOLD>().0.iter().filter_map(one).collect())
    }

    /// The place and the bytes of a head, to be told by a source that keeps them ([`PartSource::heads`]).
    pub fn told_as(at: usize, sizes: [u32; 2], header: &[u8; BLOCK_HEADER_SIZE]) -> Vec<u8> {
        let place = (at as u64).to_le_bytes();
        let sizes = sizes.map(u32::to_le_bytes);
        [place.as_slice(), sizes.as_flattened(), header].concat()
    }

    fn by(source: &dyn PartSource, share: usize) -> Heads {
        let size = source.size();
        let walks = (size / share.max(1)).min(WALKS);
        if !source.waits() || walks < 2 {
            return Heads::default();
        }
        // the first chunk is known to be near the start, whatever the layout
        let from = |i: usize| (size / walks).saturating_mul(i).max(BANNER_SIZE);
        let found = each(walks, |i| first_chunk(source, from(i)));
        let starts: Vec<usize> = found.into_iter().flatten().collect();
        let walked = each(starts.len(), |i| {
            let to = starts.get(i.saturating_add(1)).copied().unwrap_or(size);
            starts.get(i).map(|&at| walk(source, at, to))
        });
        Heads(walked.into_iter().flatten().flatten().collect())
    }

    /// Fills `buf` with the bytes at `at`: from a header found, else read by `reader`.
    pub fn read(&self, reader: &dyn PartReader, at: usize, buf: &mut [u8]) -> Result<(), Error> {
        let whole = self.0.get(&at).map(|h| h.as_slice());
        // (a block's header, that of its chunk being known)
        let first = || {
            self.0
                .get(&at.checked_sub(CHUNK_HEADER_SIZE)?)?
                .get(CHUNK_HEADER_SIZE..)
        };
        match whole.or_else(first).and_then(|h| h.get(..buf.len())) {
            Some(known) => {
                buf.copy_from_slice(known);
                Ok(())
            }
            None => reader.read(at, buf),
        }
    }
}

/// `f(i)` for each `i` below `n`, on as many threads.
fn each<T: Send>(n: usize, f: impl Fn(usize) -> Option<T> + Sync) -> Vec<Option<T>> {
    let f = &f;
    std::thread::scope(|scope| {
        let one = |i| std::thread::Builder::new().spawn_scoped(scope, move || f(i)).ok();
        let all: Vec<_> = (0..n).map(one).collect();
        all.into_iter().map(|h| h?.join().ok()?).collect()
    })
}

/// The sizes an envelope gives when `head` may be one with the header of its first block.
fn chunk_of(head: &[u8]) -> Option<usize> {
    let (sizes, block) = head.split_first_chunk::<CHUNK_HEADER_SIZE>()?;
    let sizes = u64::from_le_bytes(*sizes);
    let compressed = usize::try_from(sizes >> 32).ok()?;
    let header = BlockHeader::parse(block).ok()?;
    (header.block_size() <= compressed && header.original_size <= sizes as u32).then_some(compressed)
}

/// The place of the first bytes from `from` on that look like a chunk.
fn first_chunk(source: &dyn PartSource, from: usize) -> Option<usize> {
    let reader = source.reader().ok()?;
    let magic = XPRESS9_MAGIC.to_le_bytes();
    // a chunk starts within the length of one, as it is without compression
    let end = from.saturating_add(MAX_CHUNK_SIZE + LOOKED_AT).min(source.size());
    let (mut at, mut bytes) = (from, Vec::new());
    while at.saturating_add(HEAD) <= end {
        let n = LOOKED_AT.min(end - at);
        bytes.resize(n, 0);
        reader.read(at, &mut bytes).ok()?;
        // (the first byte of the header, then the others: most places are not one)
        let (first, rest) = (magic.first().copied()?, magic.get(1..)?);
        let mut from = CHUNK_HEADER_SIZE;
        while let Some(i) = bytes.get(from..).and_then(|b| b.iter().position(|&b| b == first)) {
            let header = from.saturating_add(i);
            from = header.saturating_add(1);
            let head = bytes.get(header - CHUNK_HEADER_SIZE..).unwrap_or_default();
            if bytes.get(from..).is_some_and(|b| b.starts_with(rest)) && chunk_of(head).is_some() {
                return at.checked_add(header - CHUNK_HEADER_SIZE);
            }
        }
        at = at.saturating_add(n.saturating_sub(HEAD - 1).max(1));
    }
    None
}

/// The heads of the chunks from `at` to before `to`, up to the first bytes that are none.
fn walk(source: &dyn PartSource, mut at: usize, to: usize) -> Vec<(usize, [u8; HEAD])> {
    let mut found = Vec::new();
    let Ok(reader) = source.reader() else {
        return found;
    };
    while at < to && at.saturating_add(HEAD) <= source.size() {
        let mut head = [0; HEAD];
        let Some(size) = reader.read(at, &mut head).ok().and_then(|()| chunk_of(&head)) else {
            break;
        };
        found.push((at, head));
        at = at.saturating_add(CHUNK_HEADER_SIZE).saturating_add(size);
    }
    found
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::datamodel::{CompressionMode, FramingPlan, compress_with_plan, framing};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A part whose reads are counted, as one left in its file.
    struct Counted(Vec<u8>, AtomicUsize);

    impl PartSource for Counted {
        fn size(&self) -> usize {
            self.0.len()
        }

        fn reader(&self) -> Result<Box<dyn PartReader + '_>, Error> {
            Ok(Box::new(self))
        }

        fn waits(&self) -> bool {
            true
        }
    }

    impl PartReader for &Counted {
        fn read(&self, at: usize, buf: &mut [u8]) -> Result<(), Error> {
            self.1.fetch_add(1, Ordering::Relaxed);
            self.0.as_slice().read(at, buf)
        }
    }

    fn next(x: &mut u64) -> u64 {
        *x = x
            .wrapping_mul(0x5851_F42D_4C95_7F2D)
            .wrapping_add(0x1405_7B7E_F767_814F);
        *x >> 33
    }

    fn part(n: usize, chunk_size: usize) -> Vec<u8> {
        let mut x = n as u64;
        let input: Vec<u8> = (0..n).map(|_| next(&mut x) as u8 & 0x3F).collect();
        let plan = FramingPlan {
            mode: CompressionMode::Fast,
            chunk_size,
            ..FramingPlan::new(None)
        };
        compress_with_plan(&input, &plan).unwrap()
    }

    /// The places and sizes of the chunks, the heads found ahead or not; an error as its text.
    fn chunks(source: &Counted, heads: &Heads) -> Result<Vec<std::ops::Range<usize>>, String> {
        let reader = source.reader().unwrap();
        let f = framing(source.size(), &mut |at, buf| heads.read(&*reader, at, buf));
        let f = f.map_err(|e| e.to_string())?;
        Ok(f.chunks.into_iter().map(|c| c.payload).collect())
    }

    #[test]
    fn the_walk_finds_every_head_read_ahead() {
        let source = Counted(part(3_000_000, 20_000), AtomicUsize::new(0));
        let alone = chunks(&source, &Heads::default()).unwrap();
        let heads = Heads::by(&source, 200_000);
        source.1.store(0, Ordering::Relaxed);
        assert_eq!(chunks(&source, &heads).unwrap(), alone);
        // (the banner is read, and no envelope)
        assert_eq!(source.1.load(Ordering::Relaxed), 1);
        // a small part is not walked ahead, nor one in memory
        assert!(Heads::of(&source).0.is_empty());
        assert!(Heads::by(&source.0, 200_000).0.is_empty());
    }

    /// The heads a reader gives, told by the next source of the same bytes: no head is read again, and what is read
    /// is the same.
    #[test]
    fn heads_kept_are_not_read_again() {
        struct Told(Counted, Vec<u8>);
        impl PartSource for Told {
            fn size(&self) -> usize {
                self.0.size()
            }
            fn reader(&self) -> Result<Box<dyn PartReader + '_>, Error> {
                self.0.reader()
            }
            fn heads(&self) -> Option<Vec<u8>> {
                Some(self.1.clone())
            }
        }
        let bytes = part(3_000_000, 70_000);
        let first = crate::RangedDataModel::new(bytes.as_slice()).unwrap();
        let told = Told(
            Counted(bytes.clone(), AtomicUsize::new(0)),
            first.heads().to_vec(),
        );
        assert_eq!(first.heads().len(), 43 * TOLD);
        let again = crate::RangedDataModel::new(&told).unwrap();
        assert!(told.0.1.load(Ordering::Relaxed) <= 2);
        assert!(again.read(1_000_000..1_200_000).unwrap() == first.read(1_000_000..1_200_000).unwrap());
    }

    /// Bytes that look like a chunk where there is none, and damaged parts: the list is the one the walk alone
    /// gives, or its error.
    #[test]
    fn a_wrong_guess_changes_nothing() {
        let good = part(1_500_000, 20_000);
        let mut x = 77u64;
        for round in 0..200 {
            let mut bytes = good.clone();
            if round % 2 == 0 {
                // a head of the part, copied elsewhere in it
                for _ in 0..3 {
                    let to = next(&mut x) as usize % (bytes.len() - HEAD);
                    bytes.copy_within(BANNER_SIZE..BANNER_SIZE + HEAD, to);
                }
            } else {
                for _ in 0..40 {
                    let at = next(&mut x) as usize % bytes.len();
                    bytes[at] ^= 1 << (next(&mut x) % 8);
                }
                bytes.truncate(bytes.len() - next(&mut x) as usize % 50_000);
            }
            let source = Counted(bytes, AtomicUsize::new(0));
            let heads = Heads::by(&source, 150_000);
            assert_eq!(
                chunks(&source, &heads),
                chunks(&source, &Heads::default()),
                "{round}"
            );
        }
    }
}
