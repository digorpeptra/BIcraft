//! Compound files ([MS-CFB]): the streams at the root of one, by name.
//!
//! Role: parse zip (legacy)

use super::{Wrong, u16_at, u32_at, utf16};

const SIGNATURE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
/// The end of a chain, and no entry ([MS-CFB] 2.1, 2.6.1).
const END: u32 = 0xFFFF_FFFE;
const NONE: u32 = 0xFFFF_FFFF;
/// The sectors of a stream this short are in the mini stream (2.2).
const MINI_CUTOFF: u64 = 4096;
const MINI: usize = 64;

pub(super) fn is_compound(bytes: &[u8]) -> bool {
    bytes.starts_with(&SIGNATURE)
}

struct Entry {
    name: String,
    /// 1 storage, 2 stream, 5 root.
    kind: u8,
    left: u32,
    right: u32,
    child: u32,
    start: u32,
    size: u64,
}

/// An open compound file.
pub(super) struct Compound<'a> {
    bytes: &'a [u8],
    /// log2 of a sector's size.
    shift: u32,
    fat: Vec<u32>,
    entries: Vec<Entry>,
}

const CUT: Wrong = Wrong::Damaged("its compound file is cut short");
const LOOPS: Wrong = Wrong::Damaged("a chain of its compound file does not end");

impl<'a> Compound<'a> {
    pub(super) fn open(bytes: &'a [u8]) -> Result<Self, Wrong> {
        let shift = u32::from(u16_at(bytes, 30).ok_or(CUT)?);
        if !matches!(shift, 9 | 12) {
            return Err(Wrong::Damaged(
                "the sectors of its compound file have an unknown size",
            ));
        }
        let mut c = Compound {
            bytes,
            shift,
            fat: Vec::new(),
            entries: Vec::new(),
        };
        // the sectors of the allocation table: 109 in the header, the others in a chain of
        // sectors whose last number is the next one (2.5)
        let mut tables: Vec<u32> = (0..109).filter_map(|i| u32_at(bytes, 76 + 4 * i)).collect();
        let mut next = u32_at(bytes, 68).ok_or(CUT)?;
        let mut seen = 0;
        while next < END {
            seen += 1;
            if seen > c.sectors() {
                return Err(LOOPS);
            }
            let s = c.sector(next)?;
            let n = (s.len() / 4).checked_sub(1).ok_or(CUT)?;
            tables.extend((0..n).filter_map(|i| u32_at(s, 4 * i)));
            next = u32_at(s, 4 * n).ok_or(CUT)?;
        }
        tables.retain(|t| *t < END);
        if tables.len() > c.sectors() {
            return Err(Wrong::Damaged("its compound file has more tables than sectors"));
        }
        for t in tables {
            let s = c.sector(t)?;
            let part: Vec<u32> = (0..s.len() / 4).filter_map(|i| u32_at(s, 4 * i)).collect();
            c.fat.extend(part);
        }
        let dir = c.chain(u32_at(bytes, 48).ok_or(CUT)?, u64::MAX)?;
        c.entries = dir.as_chunks::<128>().0.iter().filter_map(|e| entry(e)).collect();
        Ok(c)
    }

    fn sectors(&self) -> usize {
        self.bytes.len() >> self.shift
    }

    fn sector(&self, n: u32) -> Result<&'a [u8], Wrong> {
        let from = (n as usize)
            .checked_add(1)
            .and_then(|n| n.checked_mul(1 << self.shift))
            .ok_or(CUT)?;
        let rest = self.bytes.get(from..).filter(|r| !r.is_empty()).ok_or(CUT)?;
        // (some writers leave the last sector short)
        Ok(rest.get(..1 << self.shift).unwrap_or(rest))
    }

    /// The bytes of a chain of sectors, at most `size`.
    fn chain(&self, start: u32, size: u64) -> Result<Vec<u8>, Wrong> {
        let mut out = Vec::new();
        let (mut at, mut seen) = (start, 0);
        while at < END && (out.len() as u64) < size {
            seen += 1;
            if seen > self.sectors() {
                return Err(LOOPS);
            }
            out.extend_from_slice(self.sector(at)?);
            at = *self.fat.get(at as usize).ok_or(CUT)?;
        }
        out.truncate(usize::try_from(size).unwrap_or(usize::MAX));
        Ok(out)
    }

    /// The stream at the root whose name is `name`, in any case (2.6.4: the entries of a storage
    /// are a tree, its root the storage's child).
    fn find(&self, name: &str) -> Option<&Entry> {
        let mut todo = vec![self.entries.first()?.child];
        // each entry is looked at once
        let mut left = self.entries.len();
        while let Some(at) = todo.pop() {
            let Some(e) = self.entries.get(at as usize).filter(|_| at != NONE) else {
                continue;
            };
            left = left.checked_sub(1)?;
            if e.kind == 2 && e.name.eq_ignore_ascii_case(name) {
                return Some(e);
            }
            todo.extend([e.left, e.right]);
        }
        None
    }

    pub(super) fn has(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    /// The bytes of the stream at the root named `name`.
    pub(super) fn stream(&self, name: &str) -> Result<Option<Vec<u8>>, Wrong> {
        let Some(e) = self.find(name) else { return Ok(None) };
        if e.size >= MINI_CUTOFF {
            let data = self.chain(e.start, e.size)?;
            return if (data.len() as u64) < e.size {
                Err(CUT)
            } else {
                Ok(Some(data))
            };
        }
        let root = self.entries.first().ok_or(CUT)?;
        let mini = self.chain(root.start, root.size)?;
        let table = self.chain(u32_at(self.bytes, 60).ok_or(CUT)?, u64::MAX)?;
        let size = usize::try_from(e.size).unwrap_or(0);
        let mut out = Vec::new();
        let mut at = e.start;
        // (at most 64 sectors: the size is under the cutoff)
        while out.len() < size {
            let from = (at as usize).checked_mul(MINI).ok_or(CUT)?;
            let rest = mini.get(from..).filter(|r| !r.is_empty()).ok_or(CUT)?;
            out.extend_from_slice(rest.get(..MINI).unwrap_or(rest));
            at = u32_at(&table, (at as usize).checked_mul(4).ok_or(CUT)?).unwrap_or(END);
        }
        out.truncate(size);
        Ok(Some(out))
    }
}

fn entry(b: &[u8]) -> Option<Entry> {
    // (the length counts the closing zero)
    let len = usize::from(u16_at(b, 64)?).saturating_sub(2).min(62);
    Some(Entry {
        name: utf16(b.get(..len)?),
        kind: *b.get(66)?,
        left: u32_at(b, 68)?,
        right: u32_at(b, 72)?,
        child: u32_at(b, 76)?,
        start: u32_at(b, 116)?,
        // (the upper half is not reliable in a file of 512-byte sectors, 2.6.1)
        size: u64::from(u32_at(b, 120)?),
    })
}
