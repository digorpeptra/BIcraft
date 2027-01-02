//! A database's pages as SQLite reads them: those of the file, and over them those a log beside it changes (a WAL's committed
//! frames, a rollback journal's pages), each found by its number. A file left on the disk is read by pages.
//!
//! Role: read sqlite page

use std::collections::HashMap;

use bicraft_env::paged::{Page, Paged};

use crate::{Result, corrupt, journal, wal};

/// The smallest part of a file read at once: several pages that follow one another.
const PART_BYTES: u32 = 64 << 10;

/// The pages a log changes, by number: where each starts in the log.
#[derive(Debug, Clone)]
pub(crate) struct Changes {
    /// The size of a page.
    pub page: usize,
    pub pages: HashMap<u32, usize>,
    /// The size of the database with them, in bytes.
    pub len: u64,
}

impl Changes {
    /// The image `db` with the pages of `log`.
    pub(crate) fn applied(&self, db: &[u8], log: &[u8]) -> Vec<u8> {
        let len = usize::try_from(self.len).unwrap_or(usize::MAX);
        let mut out = db.get(..len.min(db.len())).unwrap_or_default().to_vec();
        out.resize(len, 0);
        for (no, from) in &self.pages {
            let to = (*no as usize).saturating_sub(1).saturating_mul(self.page);
            let (to, from) = (
                to..to.saturating_add(self.page),
                *from..from.saturating_add(self.page),
            );
            if let (Some(dst), Some(src)) = (out.get_mut(to), log.get(from)) {
                dst.copy_from_slice(src);
            }
        }
        out
    }
}

/// A log beside a database that changes it, held in memory.
#[derive(Debug, Clone)]
pub struct Log {
    bytes: Vec<u8>,
    changes: Changes,
}

impl Log {
    /// The write-ahead log `bytes` beside a database of `db_len` bytes, by the rules of [`crate::apply_wal`]; `None` when it
    /// changes nothing.
    pub fn wal(db_len: u64, bytes: Vec<u8>) -> Result<Option<Log>> {
        Ok(wal::committed(db_len, &bytes)?.map(|changes| Log { bytes, changes }))
    }

    /// The rollback journal `bytes` beside a database of `db_len` bytes, by the rules of [`crate::apply_journal`]; `None`
    /// when it changes nothing.
    pub fn journal(db_len: u64, bytes: Vec<u8>) -> Result<Option<Log>> {
        Ok(journal::undone(db_len, &bytes)?.map(|changes| Log { bytes, changes }))
    }
}

/// See the module.
#[derive(Debug, Clone)]
pub(crate) struct Image {
    file: Paged,
    log: Option<Log>,
}

impl Image {
    pub(crate) fn new(file: Paged, log: Option<Log>) -> Image {
        Image { file, log }
    }

    /// The size of the database, in bytes.
    pub(crate) fn len(&self) -> u64 {
        self.log.as_ref().map_or(self.file.len(), |l| l.changes.len)
    }

    /// The first `n` bytes, or all there are: those of the first page, whose size they say.
    pub(crate) fn start(&self, n: usize) -> Result<Vec<u8>> {
        if let Some(log) = &self.log
            && let Some(from) = log.changes.pages.get(&1)
        {
            let bytes = log.bytes.get(*from..from.saturating_add(n));
            return Ok(bytes.unwrap_or_default().to_vec());
        }
        let n = usize::try_from(self.len()).map_or(n, |len| n.min(len));
        Ok(self.file.get(0, n)?.map(|b| b.to_vec()).unwrap_or_default())
    }

    /// The image of pages of this size.
    pub(crate) fn of_pages(self, page_size: u32) -> Result<Image> {
        if let Some(log) = self.log.as_ref().filter(|l| l.changes.page != page_size as usize) {
            return Err(corrupt(format!(
                "pages of {page_size} bytes, and of {} in the log beside it",
                log.changes.page
            )));
        }
        Ok(Image {
            file: self.file.in_parts(0, page_size.max(PART_BYTES) as usize),
            log: self.log,
        })
    }

    /// The first `usable` bytes of page `no` (from 1); `None` past the end.
    pub(crate) fn page(&self, no: u32, page_size: u32, usable: u32) -> Result<Option<Page<'_>>> {
        let at = u64::from(no.saturating_sub(1)) * u64::from(page_size);
        if let Some(log) = &self.log {
            if let Some(from) = log.changes.pages.get(&no) {
                let bytes = log.bytes.get(*from..from.saturating_add(usable as usize));
                return Ok(bytes.map(Page::Held));
            }
            if at.saturating_add(u64::from(usable)) > log.changes.len {
                return Ok(None);
            }
        }
        Ok(self.file.get(at, usable as usize)?)
    }
}
