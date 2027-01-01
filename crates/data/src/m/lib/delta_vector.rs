//! The deletion vectors of a Delta Lake table: the rows deleted of a data file, which stay in it
//! (`docs/formats/data-sources.md`, *Delta Lake tables*).
//!
//! Role: decode table
//!
//! Written from the Delta Transaction Log Protocol (*Deletion Vectors*) and the serialized form it
//! refers to (RoaringFormatSpec, 32 bits and its 64-bit extension). A vector that contradicts itself or its
//! file is an error: no row is dropped on a guess.

use super::delta_log::{Deleted, Tree, bad, refused};
use super::misc::binary;
use crate::m::eval::Interp;
use crate::m::value::{Res, fatal};

/// Starts the serialized form, whatever it is in.
const MAGIC: u32 = 1_681_511_377;
/// The version of a file of vectors.
const VERSION: u8 = 1;
/// The characters of a UUID in base 85.
const UUID: usize = 20;
/// The digits of Z85 (ZeroMQ RFC 32).
const DIGITS: &[u8; 85] =
    b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ.-:+=^!/*?&<>()[]{}@%$#";

/// The rows of a file that are deleted, a bit each.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Mask {
    bits: Vec<u64>,
    rows: usize,
    set: u64,
}

impl Mask {
    /// `None`: the rows are more than can be held.
    fn new(rows: usize) -> Option<Self> {
        let words = rows.div_ceil(64);
        let mut bits = Vec::new();
        bits.try_reserve_exact(words).ok()?;
        bits.resize(words, 0);
        Some(Self { bits, rows, set: 0 })
    }

    /// Deletes the row `at`; `None` when the file has no such row or it is deleted already.
    fn delete(&mut self, at: u64) -> Option<()> {
        let at = usize::try_from(at).ok().filter(|at| *at < self.rows)?;
        let word = self.bits.get_mut(at / 64)?;
        let bit = 1u64 << (at % 64);
        if *word & bit != 0 {
            return None;
        }
        *word |= bit;
        self.set += 1;
        Some(())
    }

    pub fn is_deleted(&self, at: usize) -> bool {
        self.bits.get(at / 64).is_some_and(|w| w >> (at % 64) & 1 != 0)
    }
}

/// Text in base 85 as bytes, four for each five digits.
fn base85(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 5 * 4);
    let (groups, rest) = text.as_bytes().as_chunks::<5>();
    for five in groups {
        let mut n = 0u32;
        for d in five {
            let d = DIGITS.iter().position(|x| x == d)?;
            n = n.checked_mul(85)?.checked_add(u32::try_from(d).ok()?)?;
        }
        out.extend_from_slice(&n.to_be_bytes());
    }
    rest.is_empty().then_some(out)
}

/// The path, in the table's folder, of the file of vectors `at` names: a folder, maybe, then a UUID.
fn file(at: &str) -> Option<String> {
    let (folder, uuid) = at.split_at_checked(at.len().checked_sub(UUID)?)?;
    let id: [u8; 16] = base85(uuid)?.try_into().ok()?;
    let hex: String = id.iter().map(|b| format!("{b:02x}")).collect();
    let part = |r: std::ops::Range<usize>| hex.get(r).unwrap_or_default();
    let name = format!(
        "deletion_vector_{}-{}-{}-{}-{}.bin",
        part(0..8),
        part(8..12),
        part(12..16),
        part(16..20),
        part(20..32)
    );
    Some(match folder {
        "" => name,
        folder => format!("{folder}/{name}"),
    })
}

/// Bytes read in their order.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(taken)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }
}

/// Deletes the rows of a serialized vector.
fn deleted(bytes: &[u8], mask: &mut Mask) -> Option<()> {
    let mut b = Bytes(bytes);
    if b.u32()? != MAGIC {
        return None;
    }
    let buckets = b.array().map(u64::from_le_bytes)?;
    let mut last = None;
    for _ in 0..buckets {
        let key = b.u32()?;
        // in ascending order, and none a negative number
        if key >> 31 != 0 || last.is_some_and(|last| last >= key) {
            return None;
        }
        last = Some(key);
        bitmap(&mut b, u64::from(key) << 32, mask)?;
    }
    b.0.is_empty().then_some(())
}

/// Deletes the rows of one bitmap of 32 bits, each `from` later.
fn bitmap(b: &mut Bytes<'_>, from: u64, mask: &mut Mask) -> Option<()> {
    /// The cookies, of a bitmap without runs and with some.
    const PLAIN: u32 = 12_346;
    const WITH_RUNS: u32 = 12_347;
    /// The containers from which one with runs says where each is.
    const PLACED: usize = 4;
    /// The most values of a container that lists them.
    const LISTED: usize = 4_096;

    let cookie = b.u32()?;
    let (n, runs): (usize, &[u8]) = if cookie == PLAIN {
        (usize::try_from(b.u32()?).ok().filter(|n| *n <= 1 << 16)?, &[])
    } else if cookie & 0xffff == WITH_RUNS {
        let n = (cookie >> 16) as usize + 1;
        (n, b.take(n.div_ceil(8))?)
    } else {
        return None;
    };
    let mut heads = Bytes(b.take(n.checked_mul(4)?)?);
    if cookie == PLAIN || n >= PLACED {
        // where each container starts: they follow one another
        b.take(n.checked_mul(4)?)?;
    }
    for i in 0..n {
        let from = from | u64::from(heads.u16()?) << 16;
        let count = usize::from(heads.u16()?) + 1;
        let before = mask.set;
        if runs.get(i / 8).is_some_and(|r| r >> (i % 8) & 1 != 0) {
            for _ in 0..b.u16()? {
                let start = u64::from(b.u16()?);
                let last = start + u64::from(b.u16()?);
                if last > 0xffff {
                    return None;
                }
                (start..=last).try_for_each(|v| mask.delete(from | v))?;
            }
        } else if count <= LISTED {
            for _ in 0..count {
                mask.delete(from | u64::from(b.u16()?))?;
            }
        } else {
            for word in 0..1024u64 {
                let mut bits = b.array().map(u64::from_le_bytes)?;
                while bits != 0 {
                    mask.delete(from | (word * 64) | u64::from(bits.trailing_zeros()))?;
                    bits &= bits - 1;
                }
            }
        }
        if mask.set - before != count as u64 {
            return None;
        }
    }
    Some(())
}

/// The vector of a file of vectors that starts at `offset`, its size and checksum compared.
fn stored(file: &[u8], offset: usize, size: usize) -> Option<&[u8]> {
    if file.first() != Some(&VERSION) {
        return None;
    }
    let mut b = Bytes(file.get(offset..)?);
    if u32::from_be_bytes(b.array()?) as usize != size {
        return None;
    }
    let vector = b.take(size)?;
    (u32::from_be_bytes(b.array()?) == crc32fast::hash(vector)).then_some(vector)
}

/// The rows deleted of the data file `of`, which has `rows` rows.
pub(super) fn mask(
    interp: &mut Interp,
    tree: &mut Tree,
    of: &str,
    deleted: &Deleted,
    rows: usize,
) -> Res<Mask> {
    let vector = &deleted.vector;
    let wrong = |what: &str| bad(format!("{what} the deletion vector of the file `{of}`"));
    let Ok(size) = usize::try_from(deleted.bytes) else {
        return wrong("a negative size of");
    };
    interp.check_rows(rows)?;
    interp.check_room(rows / 8)?;
    let Some(mut mask) = Mask::new(rows) else {
        return fatal(crate::Error::LimitExceeded(format!("cannot hold {rows} rows")));
    };
    let read = match vector.storage.as_str() {
        "i" => {
            let bytes = base85(&vector.at);
            // (the digits are those of whole groups of four bytes)
            let bytes = bytes.as_deref().filter(|b| b.len().abs_diff(size) < 4);
            bytes.and_then(|b| self::deleted(b.get(..size)?, &mut mask))
        }
        "u" => {
            let Some(path) = file(&vector.at) else {
                return wrong("a name that is not one of");
            };
            let content = binary(&tree.file(interp, &path)?)?;
            let offset = usize::try_from(vector.offset.unwrap_or(0)).ok();
            let bytes = offset.and_then(|offset| stored(&content, offset, size));
            bytes.and_then(|b| self::deleted(b, &mut mask))
        }
        "p" => {
            return refused(format!(
                "the rows deleted of the file `{of}` are in one named by an absolute path"
            ));
        }
        other => return refused(format!("a deletion vector stored as `{other}`")),
    };
    interp.tick((rows / 64) as u64)?;
    match read {
        Some(()) if i64::try_from(mask.set).is_ok_and(|n| n == deleted.rows) => Ok(mask),
        _ => wrong("what is written is not"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows 3, 4, 7, 11, 18 and 29: the bitmap of the protocol's inline example. (The example puts it under
    /// the head of an older form, numbered before the one the protocol describes; no reader is asked to know it.)
    fn example() -> Vec<u8> {
        let written = base85("wi5b=000010000siXQKl0rr91000f55c8Xg0@@D72lkbi5=-{L").unwrap();
        assert_eq!(deleted(&written, &mut Mask::new(30).unwrap()), None);
        let mut bytes = MAGIC.to_le_bytes().to_vec();
        bytes.extend(1u64.to_le_bytes());
        bytes.extend(0u32.to_le_bytes());
        bytes.extend_from_slice(&written[12..]);
        bytes
    }

    /// The examples of the protocol's own text.
    #[test]
    fn the_protocols_examples_are_read() {
        let path = "ab/deletion_vector_d2c639aa-8816-431a-aaf6-d3fe2512ff61.bin";
        assert_eq!(file("ab^-aqEH.-t@S}K{vb[*k^").as_deref(), Some(path));
        let bytes = example();
        let mut mask = Mask::new(30).unwrap();
        assert_eq!(deleted(&bytes, &mut mask), Some(()));
        let rows: Vec<usize> = (0..30).filter(|r| mask.is_deleted(*r)).collect();
        assert_eq!(rows, [3, 4, 7, 11, 18, 29]);
        // a row past the file's last
        assert_eq!(deleted(&bytes, &mut Mask::new(29).unwrap()), None);
    }

    /// Cut or changed vectors: rows or nothing, never a panic.
    #[test]
    fn mutated_vectors_never_panic() {
        let good = example();
        for at in 0..good.len() {
            for to in [0, 1, 59, 0x7f, 0xff] {
                let mut bytes = good.clone();
                bytes[at] = to;
                let _ = deleted(&bytes, &mut Mask::new(100_000).unwrap());
            }
            assert_eq!(deleted(&good[..at], &mut Mask::new(30).unwrap()), None);
        }
    }
}
