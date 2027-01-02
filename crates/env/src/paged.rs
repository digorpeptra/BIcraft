//! The bytes of a file, held whole or read from the disk where they are asked for: what a reader of a large database needs
//! of it is a few pages at a time. The parts read last are kept, and several threads may ask at once.
//!
//! Role: cache memory (streaming)

use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::ops::{Deref, Range};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use crate::aside::read_exact_at;

/// The bytes of parts kept for the next time they are asked for.
pub const KEPT_BYTES: usize = 32 << 20;
/// The bytes read at once, unless [`Paged::in_parts`] says another number.
const PART_BYTES: usize = 64 << 10;
/// The bytes of a length read from the file that are asked of the memory at once: a hostile one ends at the file's end.
pub const AT_ONCE: usize = 1 << 20;

/// A file's bytes; see the module.
#[derive(Debug, Clone)]
pub struct Paged(Inner);

#[derive(Debug, Clone)]
enum Inner {
    Held(Arc<Vec<u8>>),
    Disk(Arc<OnDisk>),
}

#[derive(Debug)]
struct OnDisk {
    file: File,
    len: u64,
    /// When the file was last written, as it was opened.
    written: Option<SystemTime>,
    /// Where the parts start, and the size of each.
    from: u64,
    part: usize,
    kept: Mutex<Kept>,
}

#[derive(Debug, Default)]
struct Kept {
    parts: HashMap<u64, (Arc<Vec<u8>>, u64)>,
    /// How many times a part was asked for: the one asked for longest ago goes first.
    asked: u64,
}

/// Some bytes of the file, which stay while this does.
#[derive(Debug, Clone)]
pub enum Page<'a> {
    Held(&'a [u8]),
    Read(Arc<Vec<u8>>, Range<usize>),
}

impl Deref for Page<'_> {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Page::Held(b) => b,
            Page::Read(b, at) => b.get(at.clone()).unwrap_or_default(),
        }
    }
}

impl<'a> Page<'a> {
    /// The bytes `range` of these; `None` past their end.
    pub fn part(self, range: Range<usize>) -> Option<Page<'a>> {
        match self {
            Page::Held(b) => b.get(range).map(Page::Held),
            Page::Read(b, at) => {
                let from = at.start.checked_add(range.start)?;
                let to = at.start.checked_add(range.end)?;
                (from <= to && to <= at.end).then_some(Page::Read(b, from..to))
            }
        }
    }
}

impl From<Vec<u8>> for Paged {
    fn from(bytes: Vec<u8>) -> Paged {
        Paged(Inner::Held(Arc::new(bytes)))
    }
}

impl Paged {
    /// The file at `path`, nothing of it read yet.
    pub fn open(path: &Path) -> io::Result<Paged> {
        let file = File::open(path)?;
        let meta = file.metadata()?;
        Ok(Paged(Inner::Disk(Arc::new(OnDisk {
            len: meta.len(),
            written: meta.modified().ok(),
            file,
            from: 0,
            part: PART_BYTES,
            kept: Mutex::default(),
        }))))
    }

    /// Reads a file on the disk by parts of `part` bytes that follow one another from `from`: those its format checks or
    /// numbers, so that one is never cut.
    #[must_use]
    pub fn in_parts(self, from: u64, part: usize) -> Paged {
        match self.0 {
            Inner::Held(b) => Paged(Inner::Held(b)),
            Inner::Disk(d) => match Arc::try_unwrap(d) {
                Ok(d) => Paged(Inner::Disk(Arc::new(OnDisk {
                    from,
                    part: part.max(1),
                    kept: Mutex::default(),
                    ..d
                }))),
                // (somebody reads it already)
                Err(d) => Paged(Inner::Disk(d)),
            },
        }
    }

    pub fn len(&self) -> u64 {
        match &self.0 {
            Inner::Held(b) => b.len() as u64,
            Inner::Disk(d) => d.len,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The `len` bytes from `at`; `None` when the file ends before. An error when the disk cannot be read, or the file
    /// was written since it was opened: its pages would be of two moments.
    pub fn get(&self, at: u64, len: usize) -> io::Result<Option<Page<'_>>> {
        let Some(end) = at.checked_add(len as u64).filter(|end| *end <= self.len()) else {
            return Ok(None);
        };
        match &self.0 {
            Inner::Held(b) => {
                let range = usize::try_from(at).ok().zip(usize::try_from(end).ok());
                Ok(range.and_then(|(at, end)| b.get(at..end)).map(Page::Held))
            }
            Inner::Disk(d) => d.get(at, len).map(Some),
        }
    }
}

impl OnDisk {
    fn get(&self, at: u64, len: usize) -> io::Result<Page<'_>> {
        let part = self.part as u64;
        // a range of one part, or read by itself
        let placed = at.checked_sub(self.from).and_then(|past| {
            let inside = usize::try_from(past % part).ok()?;
            let end = inside.checked_add(len).filter(|end| *end <= self.part)?;
            Some((past / part, inside..end))
        });
        let Some((n, range)) = placed else {
            return Ok(Page::Read(Arc::new(self.read(at, len)?), 0..len));
        };
        if let Some(bytes) = self.kept(n) {
            return Ok(Page::Read(bytes, range));
        }
        let start = self.from.saturating_add(n.saturating_mul(part));
        let left = usize::try_from(self.len.saturating_sub(start)).unwrap_or(usize::MAX);
        let bytes = Arc::new(self.read(start, self.part.min(left))?);
        self.keep(n, &bytes);
        Ok(Page::Read(bytes, range))
    }

    fn read(&self, at: u64, len: usize) -> io::Result<Vec<u8>> {
        let mut out = vec![0; len];
        read_exact_at(&self.file, at, &mut out)?;
        let now = self.file.metadata()?;
        if now.len() != self.len || now.modified().ok() != self.written {
            return Err(io::Error::other("the file was written to while it was read"));
        }
        Ok(out)
    }

    fn kept(&self, n: u64) -> Option<Arc<Vec<u8>>> {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.asked = kept.asked.wrapping_add(1);
        let asked = kept.asked;
        let (bytes, last) = kept.parts.get_mut(&n)?;
        *last = asked;
        Some(Arc::clone(bytes))
    }

    fn keep(&self, n: u64, bytes: &Arc<Vec<u8>>) {
        let most = (KEPT_BYTES / self.part).max(4);
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        if kept.parts.len() >= most {
            let oldest = kept.parts.iter().min_by_key(|(_, (_, last))| *last);
            if let Some(oldest) = oldest.map(|(n, _)| *n) {
                kept.parts.remove(&oldest);
            }
        }
        let asked = kept.asked;
        kept.parts.insert(n, (Arc::clone(bytes), asked));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every range of the file is the same from the disk as held, whatever the parts it is read by.
    #[test]
    fn ranges_from_the_disk_are_those_of_the_file() {
        let dir = crate::scratch::Scratch::new("paged").unwrap();
        let bytes: Vec<u8> = (0..50_000u32).flat_map(|i| (i * i).to_le_bytes()).collect();
        let path = dir.path().join("f");
        std::fs::write(&path, &bytes).unwrap();
        let held = Paged::from(bytes.clone());
        for (from, part) in [(0, 64), (100, 4096), (12_288, 100_000)] {
            let disk = Paged::open(&path).unwrap().in_parts(from, part);
            for i in 0..5_000u64 {
                let (at, len) = (i * 977 % 200_100, (i * 31 % 300) as usize);
                let of = |p: &Paged| p.get(at, len).unwrap().map(|p| p.to_vec());
                assert_eq!(of(&disk), of(&held), "{at} {len}");
            }
        }
    }

    /// A file written while it is read is an error, not pages of two moments.
    #[test]
    fn a_file_written_since_is_an_error() {
        let dir = crate::scratch::Scratch::new("paged").unwrap();
        let path = dir.path().join("f");
        std::fs::write(&path, [1; 1000]).unwrap();
        let disk = Paged::open(&path).unwrap().in_parts(0, 100);
        assert!(disk.get(0, 10).unwrap().is_some());
        std::fs::write(&path, [2; 1001]).unwrap();
        assert!(disk.get(500, 10).is_err());
    }
}
