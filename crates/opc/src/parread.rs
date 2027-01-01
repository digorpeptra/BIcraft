//! Reading a large stored part from a package file on several threads (`docs/dev/memory-and-files.md`,
//! "Opening a PBIX"). A PBIX `DataModel` is stored, not deflated: its bytes are a plain
//! range of the file, read by positional reads into one buffer, each thread taking its own piece
//! and computing the CRC-32 of that piece; the pieces' CRCs are combined and checked against the
//! entry's, as the sequential ZIP reader does.

use std::io;
use std::path::Path;

/// Smallest stored part read on several threads.
pub(crate) const PARALLEL_MIN: u64 = 8 << 20;
/// Most threads one read uses.
const MAX_THREADS: usize = 8;
/// Smallest piece per thread.
const MIN_PIECE: usize = 2 << 20;

/// A zeroed buffer of `n` bytes, or `None` when that much memory cannot be had. The size is
/// first reserved fallibly (and released); the buffer itself then comes from the allocator's
/// zeroed allocation, which takes fresh pages from the system without writing them, so the
/// threads that fill it fault its pages in parallel instead of one thread zeroing it first.
pub(crate) fn zeroed(n: usize) -> Option<Vec<u8>> {
    let mut probe: Vec<u8> = Vec::new();
    probe.try_reserve_exact(n).ok()?;
    drop(probe);
    Some(vec![0u8; n])
}

fn threads_for(len: usize) -> usize {
    let cores = bicraft_env::threads::processors();
    (len / MIN_PIECE).clamp(1, MAX_THREADS.min(cores))
}

/// Reads exactly `buf.len()` bytes of `path` at `offset`, on several threads; returns the CRC-32
/// of the bytes read.
pub(crate) fn read_at(path: &Path, offset: u64, buf: &mut [u8]) -> io::Result<u32> {
    let threads = threads_for(buf.len());
    let piece = buf.len().div_ceil(threads).max(1);
    if threads <= 1 {
        let file = std::fs::File::open(path)?;
        return read_piece(&file, offset, buf);
    }
    let results: Vec<io::Result<(crc32fast::Hasher, u64)>> = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        let mut at = offset;
        for chunk in buf.chunks_mut(piece) {
            let start = at;
            let len = u64::try_from(chunk.len()).unwrap_or(u64::MAX);
            at = at.saturating_add(len);
            let job = move || -> io::Result<(crc32fast::Hasher, u64)> {
                let file = std::fs::File::open(path)?;
                fill(&file, start, chunk)?;
                let mut h = crc32fast::Hasher::new();
                h.update(chunk);
                Ok((h, len))
            };
            handles.push(std::thread::Builder::new().spawn_scoped(scope, job));
        }
        handles
            .into_iter()
            .map(|h| match h {
                Ok(h) => h
                    .join()
                    .unwrap_or_else(|_| Err(io::Error::other("a reader thread failed"))),
                Err(e) => Err(e),
            })
            .collect()
    });
    let mut crc = crc32fast::Hasher::new();
    for r in results {
        let (h, _) = r?;
        crc.combine(&h);
    }
    Ok(crc.finalize())
}

fn read_piece(file: &std::fs::File, offset: u64, buf: &mut [u8]) -> io::Result<u32> {
    fill(file, offset, buf)?;
    let mut h = crc32fast::Hasher::new();
    h.update(buf);
    Ok(h.finalize())
}

/// The CRC-32 of `bytes`, on several threads when they are many.
pub(crate) fn crc32(bytes: &[u8]) -> u32 {
    let threads = threads_for(bytes.len());
    if bytes.len() < PARALLEL_MIN as usize || threads <= 1 {
        return crc32fast::hash(bytes);
    }
    let of = |piece: &[u8]| {
        let mut h = crc32fast::Hasher::new();
        h.update(piece);
        h
    };
    std::thread::scope(|scope| {
        let pieces = bytes.chunks(bytes.len().div_ceil(threads).max(1));
        // (a thread that did not start, or ended: its piece is read here)
        let started: Vec<_> = pieces
            .map(|piece| {
                (
                    piece,
                    std::thread::Builder::new().spawn_scoped(scope, move || of(piece)),
                )
            })
            .collect();
        let mut all = crc32fast::Hasher::new();
        for (piece, thread) in started {
            let done = thread.ok().and_then(|t| t.join().ok());
            all.combine(&done.unwrap_or_else(|| of(piece)));
        }
        all.finalize()
    })
}

/// Bytes read at once by a thread of [`read_ahead`], which holds two such pieces.
const AHEAD: usize = if cfg!(test) { 100_000 } else { 4 << 20 };
/// Threads that read ahead: more than keep one that writes busy would wait for it.
const AHEAD_THREADS: usize = 4;

/// Gives the `len` bytes at `offset` of `from` to `put`, a piece after the other, in order, read and summed ahead by several
/// threads; returns their CRC-32. Ends with the first error of a read or of `put`.
pub(crate) fn read_ahead<E: From<io::Error>>(
    from: &dyn crate::deferred::ReadAt,
    offset: u64,
    len: u64,
    mut put: impl FnMut(&[u8]) -> Result<(), E>,
) -> Result<u32, E> {
    type Piece = io::Result<(Vec<u8>, crc32fast::Hasher)>;
    let step = AHEAD as u64;
    let pieces = len.div_ceil(step);
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let threads = cores.clamp(1, AHEAD_THREADS) as u64;
    let lost = || io::Error::other("a reader thread failed");
    std::thread::scope(|scope| {
        let mut lanes = Vec::new();
        for first in 0..threads {
            let (give, take) = std::sync::mpsc::sync_channel::<Piece>(1);
            let read = move || {
                let mut i = first;
                while i < pieces {
                    let at = i.saturating_mul(step);
                    let n = len.saturating_sub(at).min(step) as usize;
                    let mut bytes = vec![0u8; n];
                    let done = from
                        .read_exact_at(offset.saturating_add(at), &mut bytes)
                        .map(|()| {
                            let mut h = crc32fast::Hasher::new();
                            h.update(&bytes);
                            (bytes, h)
                        });
                    let failed = done.is_err();
                    // (nobody takes it: what came before it ended the copy)
                    if give.send(done).is_err() || failed {
                        return;
                    }
                    i = i.saturating_add(threads);
                }
            };
            std::thread::Builder::new().spawn_scoped(scope, read)?;
            lanes.push(take);
        }
        let mut crc = crc32fast::Hasher::new();
        for i in 0..pieces {
            let lane = lanes.get((i % threads) as usize).ok_or_else(lost)?;
            let (bytes, sum) = lane.recv().map_err(|_| lost())??;
            put(&bytes)?;
            crc.combine(&sum);
        }
        Ok(crc.finalize())
    })
}

/// Positional read of exactly `buf.len()` bytes at `offset`.
pub use bicraft_env::aside::read_exact_at as fill;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_range_on_several_threads_with_its_crc() {
        let dir = crate::tempdir::TempDir::new("opc-par");
        let path = dir.join("a.bin");
        let data: Vec<u8> = (0..(40usize << 20)).map(|i| (i * 31 % 251) as u8).collect();
        std::fs::write(&path, &data).unwrap();
        let (offset, len) = (12_345usize, (40usize << 20) - 20_000);
        let mut buf = zeroed(len).unwrap();
        let crc = read_at(&path, offset as u64, &mut buf).unwrap();
        assert!(threads_for(len) > 1 || bicraft_env::threads::processors() == 1);
        assert_eq!(buf, data[offset..offset + len]);
        assert_eq!(crc, crc32fast::hash(&data[offset..offset + len]));
        // past the end of the file: an error, never a short buffer
        let mut long = zeroed(len + 20_000).unwrap();
        assert!(read_at(&path, offset as u64, &mut long).is_err());
    }

    /// What is read ahead comes in order, whatever its length beside a piece's, with the sum of all of it; an error of
    /// either end stops it.
    #[test]
    fn what_is_read_ahead_comes_in_order() {
        use crate::deferred::{ArchiveSource as _, FileSource};
        let dir = crate::tempdir::TempDir::new("opc-ahead");
        let path = dir.join("a.bin");
        let data: Vec<u8> = (0..1_000_000u32).map(|i| (i * 31 % 251) as u8).collect();
        std::fs::write(&path, &data).unwrap();
        let open = FileSource::new(&path).unwrap().positional().unwrap().unwrap();
        for len in [0, 1, AHEAD - 1, AHEAD, AHEAD + 1, 9 * AHEAD + 77] {
            let mut out = Vec::new();
            let crc = read_ahead::<io::Error>(&*open, 321, len as u64, |piece| {
                out.extend_from_slice(piece);
                Ok(())
            });
            assert_eq!(crc.unwrap(), crc32fast::hash(&data[321..321 + len]), "{len}");
            assert!(out == data[321..321 + len], "{len}");
        }
        assert!(
            read_ahead::<io::Error>(&*open, 321, 1_000_000, |_| Ok(())).is_err(),
            "past the end"
        );
        let mut left = 3;
        let stopped = read_ahead(&*open, 0, 1_000_000, |_| {
            left -= 1;
            if left == 0 {
                Err(io::Error::other("full"))
            } else {
                Ok(())
            }
        });
        assert_eq!((stopped.unwrap_err().to_string(), left), ("full".into(), 0));
        let long: Vec<u8> = data
            .iter()
            .copied()
            .cycle()
            .take(PARALLEL_MIN as usize + 12_345)
            .collect();
        assert_eq!(crc32(&long), crc32fast::hash(&long));
    }

    /// A large stored part of a package file is read on several threads, byte for byte, and a
    /// corrupted byte in it fails the CRC check instead of being returned.
    #[test]
    fn a_large_stored_part_is_read_and_checked() {
        let dir = crate::tempdir::TempDir::new("opc-par-pkg");
        let path = dir.join("p.pbix");
        let big: Vec<u8> = (0..(PARALLEL_MIN as usize + 3_000_001))
            .map(|i| (i * 7 % 253) as u8)
            .collect();
        let mut pkg = crate::Package::default();
        pkg.put("Version", b"1.28".to_vec(), true);
        pkg.put("DataModel", big.clone(), true);
        pkg.put("Report/Layout", vec![7u8; 1000], false);
        let bytes = pkg.to_bytes().unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let back = crate::Package::open(&path).unwrap();
        assert_eq!(back, pkg);
        assert_eq!(back.get("DataModel").unwrap().data, big);
        // one byte flipped in the middle of the part
        let at = bytes
            .windows(64)
            .position(|w| w == &big[1_000_000..1_000_064])
            .unwrap()
            + 5_000_000;
        let mut bad = bytes.clone();
        bad[at] ^= 0x55;
        std::fs::write(&path, &bad).unwrap();
        let err = crate::Package::open(&path).unwrap_err().to_string();
        assert!(err.contains("CRC"), "{err}");
    }
}
