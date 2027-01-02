//! The rollback journal beside a database (`<file>-journal`) whose transaction never committed: the
//! pages it kept put back into the database image, so a reader sees what SQLite sees once it has
//! recovered the file (fileformat2 §3, "The Rollback Journal").
//!
//! Role: apply sqlite
//!
//! The journal is a run of segments, each a header (magic, record count, checksum nonce, the
//! database's size in pages before the transaction, sector size, page size) at a sector boundary
//! then its records (page number, the page as it was, a checksum). Playback stops at the first
//! record that is not whole or whose checksum does not match: its page was not yet overwritten.
//! A journal without a header (emptied or zeroed when the transaction ended) changes nothing.

use std::collections::HashMap;

use crate::changes::Changes;
use crate::{Error, Result, corrupt};

const MAGIC: [u8; 8] = [0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7];

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    let s: [u8; 4] = b.get(at..at.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_be_bytes(s))
}

/// The checksum of a page: the nonce plus every 200th byte, counted back from the page's end.
fn checksum(nonce: u32, page: &[u8]) -> u32 {
    let mut sum = nonce;
    let mut at = page.len();
    while let Some(next) = at.checked_sub(200).filter(|n| *n > 0) {
        sum = sum.wrapping_add(page.get(next).copied().map_or(0, u32::from));
        at = next;
    }
    sum
}

/// The database image `db` with the transaction the rollback journal `journal` belongs to undone;
/// `None` when the journal undoes nothing. A journal of a transaction over several files, which
/// names another file that decides, is [`Error::Unsupported`].
pub fn apply_journal(db: &[u8], journal: &[u8]) -> Result<Option<Vec<u8>>> {
    let undone = undone(db.len() as u64, journal)?;
    Ok(undone.map(|c| c.applied(db, journal)))
}

/// The pages the journal puts back in a database of `db_len` bytes; `None` when it undoes nothing.
pub(crate) fn undone(db_len: u64, journal: &[u8]) -> Result<Option<Changes>> {
    let header = |at: usize| -> Option<[u32; 5]> {
        (journal.get(at..at.checked_add(8)?)? == MAGIC).then_some(())?;
        let mut f = [0u32; 5];
        for (i, slot) in f.iter_mut().enumerate() {
            *slot = u32_at(journal, at.checked_add(8 + 4 * i)?)?;
        }
        Some(f)
    };
    let Some([first, _, pages, sector, page_size]) = header(0) else {
        return Ok(None);
    };
    if !(512..=65536).contains(&page_size) || !page_size.is_power_of_two() {
        return Err(corrupt(format!("rollback journal page size {page_size}")));
    }
    if !(32..=65536).contains(&sector) || !sector.is_power_of_two() {
        return Err(corrupt(format!("rollback journal sector size {sector}")));
    }
    // a crash before the first sync: no page of the database was written yet
    if first == 0 {
        return Ok(None);
    }
    if journal.ends_with(&MAGIC) {
        return Err(Error::Unsupported(
            "a rollback journal of a transaction over several database files".into(),
        ));
    }
    let (page, sector) = (page_size as usize, sector as usize);
    let record = page + 8;
    let mut restored: HashMap<u32, usize> = HashMap::new();
    // how far the pages reach
    let mut len = db_len;
    let mut at = 0usize;
    'segments: while let Some([count, nonce, ..]) = header(at) {
        at = at.saturating_add(sector);
        // u32::MAX: every record to the end of the file
        for _ in 0..count {
            let Some(bytes) = journal.get(at..at.saturating_add(record)) else {
                break 'segments;
            };
            let (no, rest) = bytes.split_at(4);
            let (content, sum) = rest.split_at(page);
            let no = u32_at(no, 0).unwrap_or(0);
            if no == 0 || u32_at(sum, 0) != Some(checksum(nonce, content)) {
                break 'segments;
            }
            let from = at.saturating_add(4);
            at += record;
            // the first copy of a page is the one before the transaction; a page past the
            // database's old end is cut off below
            if no > pages || restored.contains_key(&no) {
                continue;
            }
            let end = u64::from(no) * u64::from(page_size);
            // no page lies further than the image and the journal hold together
            if end > db_len.saturating_add(journal.len() as u64) {
                return Err(corrupt(format!("rollback journal page {no}")));
            }
            len = len.max(end);
            restored.insert(no, from);
        }
        at = at.next_multiple_of(sector);
    }
    Ok(Some(Changes {
        page,
        pages: restored,
        len: len.min(u64::from(pages) * u64::from(page_size)),
    }))
}
