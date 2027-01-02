//! The file layer of a DuckDB database: the main header, the two database headers, the
//! checksummed blocks and the metadata streams that run through 64 sub-blocks of a block
//! (docs/formats/duckdb.md, *File layout*).
//!
//! Role: parse duckdb

use std::collections::HashSet;
use std::sync::atomic::{AtomicU8, Ordering};

use bicraft_env::paged::{AT_ONCE, Page, Paged};

use crate::{Error, Result, corrupt, unsupported};

/// The size of the main header and of each database header.
const HEADER_SIZE: usize = 4096;
/// Where block 0 starts: after the main header and the two database headers.
const BLOCK_START: usize = 3 * HEADER_SIZE;
/// The checksum in front of every header and block.
const CHECKSUM_SIZE: usize = 8;
/// Sub-blocks of a metadata block.
const META_COUNT: u64 = 64;
/// The storage version DuckDB 0.9 to 1.5 write by default (`storage_info.cpp`), the oldest
/// BIcraft reads.
pub const STORAGE_VERSION: u64 = 64;
/// The newest storage version BIcraft reads: 65 to 68 are the versions of DuckDB 1.2 to 1.5,
/// written when a database is attached with their `STORAGE_VERSION`; 69 is the one DuckDB 2.0
/// writes by default.
pub const LATEST_STORAGE_VERSION: u64 = 69;
/// What DuckDB 2.0 and later write in the main header in place of the storage version, which the
/// database headers then hold (`single_file_block_manager.cpp`).
const VERSION_IN_DATABASE_HEADER: u64 = 999;
/// The first storage version the database headers hold.
const FIRST_IN_DATABASE_HEADER: u64 = 69;
/// The smallest and largest block allocation sizes DuckDB accepts.
const MIN_ALLOC: u64 = 16384;
const MAX_ALLOC: u64 = 262_144;
/// The vector size of every DuckDB build in use: rows per vector.
pub(crate) const VECTOR_SIZE: u64 = 2048;

/// What the headers of a DuckDB file say.
#[derive(Debug, Clone)]
pub struct Header {
    /// The storage version: the main header's (64 for the files DuckDB 1.x writes by default), or
    /// from DuckDB 2.0 on the database header's (69).
    pub version: u64,
    /// The DuckDB release that last wrote the file (`v1.5.6`), as it recorded it.
    pub library: String,
    /// The checkpoint count of the active database header.
    pub iteration: u64,
    /// The allocation size of a block, checksum included (262144 by default).
    pub block_alloc_size: u64,
    /// The blocks in use.
    pub block_count: u64,
    /// Rows per vector (2048).
    pub vector_size: u64,
    /// Where the catalog starts (a metadata pointer), `u64::MAX` for an empty database.
    pub meta_block: u64,
    /// The serialization version of the catalog and table data: 1 for storage version 64, then
    /// 4 to 7 for DuckDB 1.2 to 1.5 (`storage_info.cpp`), the storage version itself from 69 on.
    pub serialization: u64,
    /// The database's identifier (storage versions 67 and later; zeros before), which its
    /// `.wal` names.
    pub(crate) identifier: [u8; 16],
}

/// DuckDB's block checksum: 5381 XOR, over each little-endian 64-bit word, the word times
/// 0xbf58476d1ce4e5b9 (`checksum.cpp`). Every checksummed area is a whole number of words.
pub(crate) fn checksum(data: &[u8]) -> u64 {
    let mut h = 5381u64;
    for w in data.as_chunks::<8>().0 {
        h ^= u64::from_le_bytes(*w).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    }
    h
}

pub(crate) fn le_u64(b: &[u8], at: usize) -> Option<u64> {
    let s = b.get(at..at.checked_add(8)?)?;
    let mut a = [0u8; 8];
    a.copy_from_slice(s);
    Some(u64::from_le_bytes(a))
}

pub(crate) fn le_u32(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at.checked_add(4)?)?;
    let mut a = [0u8; 4];
    a.copy_from_slice(s);
    Some(u32::from_le_bytes(a))
}

/// A header's checksummed body: the 4088 bytes after its checksum, when the checksum matches.
fn header_body(bytes: &Paged, at: usize, what: &str) -> Result<Vec<u8>> {
    let area = bytes
        .get(at as u64, HEADER_SIZE)?
        .ok_or_else(|| corrupt(format!("the file ends inside its {what}")))?;
    let (sum, body) = area.split_at(CHECKSUM_SIZE);
    let stored = le_u64(sum, 0).unwrap_or_default();
    if stored != checksum(body) {
        return Err(corrupt(format!("the checksum of the {what} does not match")));
    }
    Ok(body.to_vec())
}

fn text_of(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(b.get(..end).unwrap_or_default()).into_owned()
}

/// A DuckDB file, held in memory or read from the disk block by block, with its blocks checked on first use.
pub(crate) struct Image {
    bytes: Paged,
    alloc: usize,
    blocks: u64,
    /// Per block: 0 not checked yet, 1 checksum good (several threads may read one block).
    checked: Vec<AtomicU8>,
}

impl Image {
    /// Reads the headers and keeps the image; the active database header is the one with the
    /// higher iteration count.
    pub(crate) fn open(bytes: Paged) -> Result<(Image, Header)> {
        if bytes.get(8, 4)?.as_deref() != Some(b"DUCK") {
            return Err(Error::NotDuckDb("the magic bytes DUCK are missing at offset 8"));
        }
        let main = &header_body(&bytes, 0, "main header")?;
        let stated = le_u64(main, 4).unwrap_or_default();
        let newest = |version: u64| {
            unsupported(format!(
                "storage version {version} (BIcraft reads versions {STORAGE_VERSION} to {LATEST_STORAGE_VERSION}, which \
                 DuckDB 0.9 to 2.0 write; open the file in DuckDB and EXPORT/IMPORT it, or attach it with \
                 STORAGE_VERSION 'v1.5.0')"
            ))
        };
        if stated != VERSION_IN_DATABASE_HEADER
            && !(STORAGE_VERSION..=LATEST_STORAGE_VERSION).contains(&stated)
        {
            return Err(newest(stated));
        }
        let flags = le_u64(main, 12).unwrap_or_default();
        if flags & 1 != 0 {
            return Err(unsupported("an encrypted database"));
        }
        let library = text_of(main.get(44..76).unwrap_or_default());
        let mut identifier = [0u8; 16];
        if let Some(id) = main.get(116..132) {
            identifier.copy_from_slice(id);
        }
        let mut best: Option<(u64, [u64; 6])> = None;
        for at in [HEADER_SIZE, 2 * HEADER_SIZE] {
            let body = &header_body(&bytes, at, "database header")?;
            let mut f = [0u64; 7];
            for (i, slot) in f.iter_mut().enumerate() {
                *slot = le_u64(body, i * 8).unwrap_or_default();
            }
            let [iteration, meta, _free, count, alloc, vector, compat] = f;
            // Version 64 has no serialization version field: its serialization is version 1.
            let serialization = if stated == STORAGE_VERSION { 1 } else { compat };
            if best.is_none_or(|(it, _)| iteration > it) {
                best = Some((iteration, [meta, count, alloc, vector, serialization, 0]));
            }
        }
        let Some((iteration, [meta_block, block_count, alloc, vector, serialization, _])) = best else {
            return Err(corrupt("no database header"));
        };
        let version = if stated == VERSION_IN_DATABASE_HEADER {
            if serialization > LATEST_STORAGE_VERSION {
                return Err(newest(serialization));
            }
            if serialization < FIRST_IN_DATABASE_HEADER {
                return Err(corrupt(format!(
                    "storage version {serialization} in a database header"
                )));
            }
            serialization
        } else {
            stated
        };
        let alloc = if alloc == 0 { MAX_ALLOC } else { alloc };
        if !(MIN_ALLOC..=MAX_ALLOC).contains(&alloc) || !alloc.is_power_of_two() {
            return Err(corrupt(format!("a block size of {alloc} bytes")));
        }
        let vector = if vector == 0 { VECTOR_SIZE } else { vector };
        if vector != VECTOR_SIZE {
            return Err(unsupported(format!(
                "a vector size of {vector} rows (DuckDB builds use {VECTOR_SIZE})"
            )));
        }
        let alloc_us = usize::try_from(alloc).map_err(|_| corrupt("block size"))?;
        let in_file = bytes.len().saturating_sub(BLOCK_START as u64) / alloc;
        let blocks = block_count.min(in_file);
        let checked = (0..blocks).map(|_| AtomicU8::new(0)).collect();
        let header = Header {
            version,
            library,
            iteration,
            block_alloc_size: alloc,
            block_count,
            vector_size: vector,
            meta_block,
            serialization,
            identifier,
        };
        Ok((
            Image {
                bytes: bytes.in_parts(BLOCK_START as u64, alloc_us),
                alloc: alloc_us,
                blocks,
                checked,
            },
            header,
        ))
    }

    /// The usable bytes of a block (after its checksum), checked on first use.
    pub(crate) fn block(&self, id: i64) -> Result<Page<'_>> {
        let n = u64::try_from(id).map_err(|_| corrupt(format!("block {id}")))?;
        if n >= self.blocks {
            return Err(corrupt(format!("block {id} is past the end of the file")));
        }
        let i = usize::try_from(n).map_err(|_| corrupt(format!("block {id}")))?;
        let start = n
            .checked_mul(self.alloc as u64)
            .and_then(|o| o.checked_add(BLOCK_START as u64))
            .ok_or_else(|| corrupt(format!("block {id}")))?;
        let area = self
            .bytes
            .get(start, self.alloc)?
            .ok_or_else(|| corrupt(format!("block {id} is past the end of the file")))?;
        let (sum, body) = area.split_at(CHECKSUM_SIZE);
        let state = self
            .checked
            .get(i)
            .ok_or_else(|| corrupt(format!("block {id}")))?;
        if state.load(Ordering::Relaxed) == 0 {
            if le_u64(sum, 0).unwrap_or_default() != checksum(body) {
                return Err(corrupt(format!("the checksum of block {id} does not match")));
            }
            state.store(1, Ordering::Relaxed);
        }
        area.part(CHECKSUM_SIZE..self.alloc)
            .ok_or_else(|| corrupt(format!("block {id}")))
    }

    /// Makes every block the file holds readable, past the block count of its header: the
    /// blocks DuckDB wrote for rows its `.wal` names but no checkpoint recorded.
    pub(crate) fn extend_to_file(&mut self) {
        let in_file = self.bytes.len().saturating_sub(BLOCK_START as u64) / self.alloc as u64;
        if in_file > self.blocks {
            self.blocks = in_file;
            self.checked.resize_with(in_file as usize, || AtomicU8::new(0));
        }
    }

    /// The size of a block's usable part.
    pub(crate) fn block_size(&self) -> usize {
        self.alloc - CHECKSUM_SIZE
    }

    /// The size of a metadata sub-block: a 64th of a block, rounded down to 8 bytes.
    fn meta_size(&self) -> usize {
        (self.block_size() / META_COUNT as usize) & !7
    }

    /// The sub-block a metadata pointer names: the block in its low 56 bits, the sub-block index
    /// in its high 8.
    fn meta_sub(&self, pointer: u64) -> Result<Page<'_>> {
        let block = (pointer & ((1u64 << 56) - 1)) as i64;
        let index = pointer >> 56;
        if index >= META_COUNT {
            return Err(corrupt(format!("metadata sub-block {index}")));
        }
        let size = self.meta_size();
        let at = (index as usize) * size;
        self.block(block)?
            .part(at..at + size)
            .ok_or_else(|| corrupt("a metadata sub-block past its block"))
    }

    /// The length of the whole file.
    pub(crate) fn len(&self) -> usize {
        usize::try_from(self.bytes.len()).unwrap_or(usize::MAX)
    }
}

/// A metadata stream: bytes that start in a sub-block at an offset and continue in the
/// sub-block each one names in its first 8 bytes (`u64::MAX` ends the chain).
pub(crate) struct MetaReader<'a> {
    img: &'a Image,
    cur: Page<'a>,
    pos: usize,
    next: Option<u64>,
    visited: HashSet<u64>,
    /// The longest string or blob a read may claim: the file's size, or a plain buffer's.
    limit: usize,
}

impl<'a> MetaReader<'a> {
    pub(crate) fn new(img: &'a Image, pointer: u64, offset: u64) -> Result<MetaReader<'a>> {
        let mut r = MetaReader {
            img,
            cur: Page::Held(&[]),
            pos: 0,
            next: None,
            visited: HashSet::new(),
            limit: img.len(),
        };
        r.enter(pointer)?;
        let offset = usize::try_from(offset).map_err(|_| corrupt("metadata offset"))?;
        if offset > r.cur.len() {
            return Err(corrupt(format!("metadata offset {offset} past its sub-block")));
        }
        r.pos = r.pos.max(offset);
        Ok(r)
    }

    /// A stream with nothing in it.
    pub(crate) fn empty(img: &'a Image) -> MetaReader<'a> {
        MetaReader::flat(img, &[])
    }

    /// A stream over plain bytes (a `.wal` entry), whose segments are still the file's.
    pub(crate) fn flat(img: &'a Image, bytes: &'a [u8]) -> MetaReader<'a> {
        MetaReader {
            img,
            cur: Page::Held(bytes),
            pos: 0,
            next: None,
            visited: HashSet::new(),
            limit: bytes.len(),
        }
    }

    /// How far a plain buffer has been read.
    pub(crate) fn position(&self) -> usize {
        self.pos
    }

    fn enter(&mut self, pointer: u64) -> Result<()> {
        if !self.visited.insert(pointer) {
            return Err(corrupt("a metadata chain loops"));
        }
        let sub = self.img.meta_sub(pointer)?;
        let next = le_u64(&sub, 0).ok_or_else(|| corrupt("metadata sub-block"))?;
        self.next = (next != u64::MAX).then_some(next);
        self.cur = sub;
        self.pos = 8;
        Ok(())
    }

    /// Fills `out` from the stream, moving to the next sub-blocks as needed.
    pub(crate) fn read(&mut self, out: &mut [u8]) -> Result<()> {
        let mut done = 0;
        while done < out.len() {
            if self.pos >= self.cur.len() {
                let next = self.next.ok_or_else(|| corrupt("the metadata ends early"))?;
                self.enter(next)?;
            }
            let avail = self.cur.get(self.pos..).unwrap_or_default();
            let n = avail.len().min(out.len() - done);
            if let (Some(dst), Some(src)) = (out.get_mut(done..done + n), avail.get(..n)) {
                dst.copy_from_slice(src);
            }
            done += n;
            self.pos += n;
        }
        Ok(())
    }

    pub(crate) fn u8(&mut self) -> Result<u8> {
        let mut b = [0u8; 1];
        self.read(&mut b)?;
        Ok(b[0])
    }

    pub(crate) fn u16(&mut self) -> Result<u16> {
        let mut b = [0u8; 2];
        self.read(&mut b)?;
        Ok(u16::from_le_bytes(b))
    }

    pub(crate) fn u32(&mut self) -> Result<u32> {
        let mut b = [0u8; 4];
        self.read(&mut b)?;
        Ok(u32::from_le_bytes(b))
    }

    pub(crate) fn u64(&mut self) -> Result<u64> {
        let mut b = [0u8; 8];
        self.read(&mut b)?;
        Ok(u64::from_le_bytes(b))
    }

    /// `n` bytes, refused when more than the file holds (a hostile length).
    pub(crate) fn bytes(&mut self, n: u64) -> Result<Vec<u8>> {
        let n = usize::try_from(n).map_err(|_| corrupt("a length"))?;
        if n > self.limit {
            return Err(corrupt(format!(
                "a length of {n} bytes, more than the file holds"
            )));
        }
        let mut v = Vec::new();
        while v.len() < n {
            let from = v.len();
            v.resize(n.min(from.saturating_add(AT_ONCE)), 0);
            self.read(v.get_mut(from..).unwrap_or_default())?;
        }
        Ok(v)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn put_header(file: &mut [u8], at: usize, body: &[u8]) {
        file[at + 8..at + 8 + body.len()].copy_from_slice(body);
        let sum = checksum(&file[at + 8..at + HEADER_SIZE]);
        file[at..at + 8].copy_from_slice(&sum.to_le_bytes());
    }

    /// A file of one 16 KiB block whose first metadata sub-block holds `stream` (after its
    /// end-of-chain pointer).
    pub(crate) fn image_with_meta(stream: &[u8]) -> Vec<u8> {
        let alloc = MIN_ALLOC as usize;
        let mut file = vec![0u8; BLOCK_START + alloc];
        let mut main = Vec::new();
        main.extend_from_slice(b"DUCK");
        main.extend_from_slice(&STORAGE_VERSION.to_le_bytes());
        put_header(&mut file, 0, &main);
        for (i, at) in [HEADER_SIZE, 2 * HEADER_SIZE].into_iter().enumerate() {
            let mut db = Vec::new();
            for v in [i as u64, 0, u64::MAX, 1, MIN_ALLOC, VECTOR_SIZE, 1] {
                db.extend_from_slice(&v.to_le_bytes());
            }
            put_header(&mut file, at, &db);
        }
        let block = &mut file[BLOCK_START..];
        block[8..16].copy_from_slice(&u64::MAX.to_le_bytes());
        block[16..16 + stream.len()].copy_from_slice(stream);
        let sum = checksum(&block[8..alloc]);
        block[..8].copy_from_slice(&sum.to_le_bytes());
        file
    }

    #[test]
    fn a_flipped_byte_in_a_block_is_refused() {
        let mut file = image_with_meta(&[1, 2, 3]);
        let (img, _) = Image::open(file.clone().into()).unwrap();
        assert!(img.block(0).is_ok());
        file[BLOCK_START + 100] ^= 1;
        let (img, _) = Image::open(file.into()).unwrap();
        assert!(matches!(img.block(0), Err(Error::Corrupt(_))));
    }

    #[test]
    fn a_metadata_chain_that_loops_is_refused() {
        let mut file = image_with_meta(&[]);
        // sub-block 0 names itself as its next sub-block
        file[BLOCK_START + 8..BLOCK_START + 16].copy_from_slice(&0u64.to_le_bytes());
        let alloc = MIN_ALLOC as usize;
        let sum = checksum(&file[BLOCK_START + 8..BLOCK_START + alloc]);
        file[BLOCK_START..BLOCK_START + 8].copy_from_slice(&sum.to_le_bytes());
        let (img, _) = Image::open(file.into()).unwrap();
        let mut r = MetaReader::new(&img, 0, 0).unwrap();
        let mut buf = vec![0u8; 10_000];
        assert!(matches!(r.read(&mut buf), Err(Error::Corrupt(_))));
    }
}
