//! The files BIcraft keeps between sessions in a cache folder, read and written with a running
//! CRC-32: [`Out`] writes numbers and length-prefixed texts then the CRC, [`In`] reads them back
//! as hostile input, every count checked against the bytes left before anything is allocated.
//!
//! Role: parse cache-file

use std::io::{Read, Write};

pub(super) struct Out<W: Write> {
    w: W,
    crc: crc32fast::Hasher,
    /// Bytes the file may still take.
    left: u64,
}

impl<W: Write> Out<W> {
    /// To write at most `max` bytes in `w`, the CRC apart.
    pub(super) fn new(w: W, max: u64) -> Self {
        Self {
            w,
            crc: crc32fast::Hasher::new(),
            left: max,
        }
    }

    pub(super) fn bytes(&mut self, b: &[u8]) -> std::io::Result<()> {
        self.left = self
            .left
            .checked_sub(b.len() as u64)
            .ok_or_else(|| std::io::Error::other("larger than the cache folder"))?;
        self.crc.update(b);
        self.w.write_all(b)
    }

    pub(super) fn u64(&mut self, v: u64) -> std::io::Result<()> {
        self.bytes(&v.to_le_bytes())
    }

    pub(super) fn str(&mut self, s: &str) -> std::io::Result<()> {
        self.u64(s.len() as u64)?;
        self.bytes(s.as_bytes())
    }

    /// Writes the CRC of what was written; the writer, to flush or sync.
    pub(super) fn finish(mut self) -> std::io::Result<W> {
        let crc = self.crc.finalize();
        self.w.write_all(&crc.to_le_bytes())?;
        Ok(self.w)
    }
}

pub(super) struct In<R: Read> {
    r: R,
    crc: crc32fast::Hasher,
    /// Bytes left before the CRC.
    left: u64,
    /// Longest text read.
    longest: usize,
}

impl<R: Read> In<R> {
    /// To read a file of `len` bytes, its CRC included, with texts of `longest` bytes at most.
    pub(super) fn new(r: R, len: u64, longest: usize) -> Self {
        Self {
            r,
            crc: crc32fast::Hasher::new(),
            left: len.saturating_sub(4),
            longest,
        }
    }

    /// Bytes left before the CRC.
    pub(super) fn left(&self) -> u64 {
        self.left
    }

    /// Whether everything was read and the CRC that ends the file is that of what was read.
    pub(super) fn ends_well(mut self) -> bool {
        let mut tail = [0u8; 4];
        self.left == 0
            && self.r.read_exact(&mut tail).is_ok()
            && u32::from_le_bytes(tail) == self.crc.finalize()
    }

    pub(super) fn bytes(&mut self, b: &mut [u8]) -> Option<()> {
        self.left = self.left.checked_sub(b.len() as u64)?;
        self.r.read_exact(b).ok()?;
        self.crc.update(b);
        Some(())
    }

    pub(super) fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut b = [0u8; N];
        self.bytes(&mut b)?;
        Some(b)
    }

    pub(super) fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_le_bytes)
    }

    /// A count of items of at least `size` bytes each, checked against the bytes left.
    pub(super) fn count(&mut self, size: u64) -> Option<usize> {
        let n = self.u64()?;
        if n.checked_mul(size)? > self.left {
            return None;
        }
        usize::try_from(n).ok()
    }

    pub(super) fn str(&mut self) -> Option<String> {
        let n = self.count(1).filter(|n| *n <= self.longest)?;
        let mut b = vec![0u8; n];
        self.bytes(&mut b)?;
        String::from_utf8(b).ok()
    }
}

/// `file` with the CRC-32 of what it holds, whatever that is: what a writer of damaged bytes would give.
pub(super) fn with_its_crc(file: &[u8]) -> Vec<u8> {
    let content = file.get(..file.len().saturating_sub(4)).unwrap_or_default();
    [content, &crc32fast::hash(content).to_le_bytes()].concat()
}
