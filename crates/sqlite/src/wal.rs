//! The write-ahead log beside a WAL-mode database (`<file>-wal`): its committed frames applied
//! to the database image, so a reader sees what SQLite sees (fileformat2 §4, "The Write-Ahead
//! Log").
//!
//! Role: merge sqlite
//!
//! A frame is valid when its salts equal the WAL header's and its cumulative checksum matches;
//! reading stops at the first invalid frame, and only frames up to the last valid commit frame
//! (one with a non-zero database size) count. The last copy of each page wins, and the database
//! takes the size of the last commit. A WAL with a bad header or no valid commit changes nothing,
//! as in SQLite.

use std::collections::HashMap;

use crate::changes::Changes;
use crate::{Result, corrupt};

const WAL_HEADER: usize = 32;
const FRAME_HEADER: usize = 24;
const MAGIC_LE: u32 = 0x377f_0682;
const MAGIC_BE: u32 = 0x377f_0683;

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    let s: [u8; 4] = b.get(at..at.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_be_bytes(s))
}

/// SQLite's WAL checksum over `data` (a multiple of 8 bytes), continued from `s`; the words are
/// big-endian when the magic says so, else little-endian.
fn checksum(big_endian: bool, data: &[u8], mut s: (u32, u32)) -> (u32, u32) {
    let word = |w: [u8; 4]| {
        if big_endian {
            u32::from_be_bytes(w)
        } else {
            u32::from_le_bytes(w)
        }
    };
    for &[a0, a1, a2, a3, b0, b1, b2, b3] in data.as_chunks::<8>().0 {
        s.0 = s.0.wrapping_add(word([a0, a1, a2, a3])).wrapping_add(s.1);
        s.1 = s.1.wrapping_add(word([b0, b1, b2, b3])).wrapping_add(s.0);
    }
    s
}

/// The database image `db` with the committed frames of the write-ahead log `wal` applied. An
/// empty `wal`, or one whose header is not valid, returns `db` unchanged. A WAL whose page size
/// is not a power of two from 512 to 65536, or whose commit claims more pages than the database
/// and the log hold together, is [`crate::Error::Corrupt`].
pub fn apply_wal(db: &[u8], wal: &[u8]) -> Result<Vec<u8>> {
    Ok(match committed(db.len() as u64, wal)? {
        Some(c) => c.applied(db, wal),
        None => db.to_vec(),
    })
}

/// The pages the committed frames of `wal` change in a database of `db_len` bytes; `None` when there is no such frame.
pub(crate) fn committed(db_len: u64, wal: &[u8]) -> Result<Option<Changes>> {
    let (Some(magic), Some(page_size), Some(salt1), Some(salt2), Some(c1), Some(c2)) = (
        u32_at(wal, 0),
        u32_at(wal, 8),
        u32_at(wal, 16),
        u32_at(wal, 20),
        u32_at(wal, 24),
        u32_at(wal, 28),
    ) else {
        return Ok(None);
    };
    let big_endian = match magic {
        MAGIC_BE => true,
        MAGIC_LE => false,
        _ => return Ok(None),
    };
    let start = checksum(big_endian, wal.get(..24).unwrap_or_default(), (0, 0));
    if start != (c1, c2) {
        return Ok(None);
    }
    if !(512..=65536).contains(&page_size) || !page_size.is_power_of_two() {
        return Err(corrupt(format!("WAL page size {page_size}")));
    }
    let page = page_size as usize;
    let frame_len = FRAME_HEADER + page;
    // page number -> offset of the page's bytes in the WAL, committed frames only
    let mut committed: HashMap<u32, usize> = HashMap::new();
    let mut pending: Vec<(u32, usize)> = Vec::new();
    let mut size: Option<u32> = None;
    let mut sum = start;
    let mut at = WAL_HEADER;
    while let Some(frame) = at.checked_add(frame_len).and_then(|end| wal.get(at..end)) {
        let (Some(pgno), Some(commit), Some(f1), Some(f2), Some(k1), Some(k2)) = (
            u32_at(frame, 0),
            u32_at(frame, 4),
            u32_at(frame, 8),
            u32_at(frame, 12),
            u32_at(frame, 16),
            u32_at(frame, 20),
        ) else {
            break;
        };
        if pgno == 0 || (f1, f2) != (salt1, salt2) {
            break;
        }
        sum = checksum(big_endian, frame.get(..8).unwrap_or_default(), sum);
        sum = checksum(big_endian, frame.get(FRAME_HEADER..).unwrap_or_default(), sum);
        if sum != (k1, k2) {
            break;
        }
        pending.push((pgno, at + FRAME_HEADER));
        if commit != 0 {
            committed.extend(pending.drain(..));
            size = Some(commit);
        }
        at += frame_len;
    }
    let Some(count) = size else {
        return Ok(None);
    };
    let len = u64::from(count) * u64::from(page_size);
    if len > db_len.saturating_add(wal.len() as u64) {
        return Err(corrupt(format!(
            "the WAL commits {count} pages, more than the files hold"
        )));
    }
    Ok(Some(Changes {
        page,
        pages: committed,
        len,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wal_without_a_valid_header_changes_nothing() {
        let db = vec![7u8; 1024];
        assert_eq!(apply_wal(&db, &[]).unwrap(), db);
        assert_eq!(apply_wal(&db, &[0u8; 64]).unwrap(), db);
    }
}
