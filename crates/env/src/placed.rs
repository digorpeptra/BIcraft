//! What was put in place on the disk while something ran: each file as it was written, noted before it took its
//! place, so that nothing another program does there afterwards is taken for it. The notes belong to the thread.
//!
//! Role: record path

use std::cell::RefCell;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The end of an archive read for its [`print`]: its directory, which holds a sum of each part.
const DIRECTORY: u64 = 1 << 20;
/// Largest other file read whole for its [`print`].
const WHOLE: u64 = 64 << 20;

/// A file as it was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub len: u64,
    pub modified: Option<SystemTime>,
    /// Its [`print`].
    pub print: Option<u64>,
}

impl Stamp {
    /// The file at `path` as it is now.
    pub(crate) fn of(path: &Path) -> io::Result<Stamp> {
        let m = std::fs::metadata(path)?;
        Ok(Stamp {
            len: m.len(),
            modified: m.modified().ok(),
            print: print(path),
        })
    }
}

/// A file a save wrote, or removed (`now` is `None`), by the path the caller gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub path: PathBuf,
    pub now: Option<Stamp>,
}

/// A number that changes with what the file holds, for two files of one size and one time: a disk that counts
/// in steps of two seconds, a program that gives its files the time they have elsewhere. The end of an archive
/// stands for the whole of it. `None`: the file is not there, or too large to be read for this.
pub fn print(path: &Path) -> Option<u64> {
    let file = File::open(path).ok()?;
    let len = file.metadata().ok().filter(std::fs::Metadata::is_file)?.len();
    of_content(file, len).ok()?
}

/// [`print`] of a file that holds `bytes`.
pub(crate) fn print_of(bytes: &[u8]) -> Option<u64> {
    let len = u64::try_from(bytes.len()).ok()?;
    of_content(io::Cursor::new(bytes), len).ok()?
}

fn of_content(mut from: impl Read + Seek, len: u64) -> io::Result<Option<u64>> {
    let mut start = Vec::new();
    from.by_ref().take(4).read_to_end(&mut start)?;
    let at = match start.as_slice() == b"PK\x03\x04" {
        true => len.saturating_sub(DIRECTORY),
        false if len > WHOLE => return Ok(None),
        false => 0,
    };
    from.seek(SeekFrom::Start(at))?;
    let mut bytes = Vec::new();
    from.take(WHOLE).read_to_end(&mut bytes)?;
    Ok(Some(crate::files::fnv(&bytes)))
}

thread_local! {
    static NOTES: RefCell<Option<Vec<Placed>>> = const { RefCell::new(None) };
}

/// Puts back the notes of whoever was taking some, with those taken meanwhile.
struct Outer(Option<Vec<Placed>>);

impl Drop for Outer {
    fn drop(&mut self) {
        let mine = NOTES.with(|n| n.replace(self.0.take()));
        note(mine.unwrap_or_default());
    }
}

/// What `work` answers, and the files it put in place on this thread, the first one first.
pub fn during<T>(work: impl FnOnce() -> T) -> (T, Vec<Placed>) {
    let _outer = Outer(NOTES.with(|n| n.replace(Some(Vec::new()))));
    let answer = work();
    (answer, NOTES.with(|n| n.borrow().clone()).unwrap_or_default())
}

/// Whether [`note`] is listened to.
pub(crate) fn wanted() -> bool {
    NOTES.with(|n| n.borrow().is_some())
}

/// `files` have just been put in place.
pub(crate) fn note(files: impl IntoIterator<Item = Placed>) {
    NOTES.with(|n| {
        if let Some(list) = n.borrow_mut().as_mut() {
            list.extend(files);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tempdir::TempDir;

    #[test]
    fn what_is_noted_is_what_was_written() {
        let dir = TempDir::new("env-placed");
        let path = dir.join("a.bim");
        let ((), outer) = during(|| {
            let ((), inner) = during(|| crate::files::replace(&path, b"mine").unwrap());
            std::fs::write(&path, b"another's").unwrap();
            assert_eq!(inner.len(), 1);
            assert_eq!(inner[0].now.unwrap().len, 4);
            assert_eq!(inner[0].now.unwrap().print, print_of(b"mine"));
        });
        assert_eq!(outer.len(), 1, "{outer:?}");
        assert_eq!(outer[0].path, path);
        assert!(!wanted());
    }

    #[test]
    fn an_archive_is_told_by_its_end_and_another_file_by_all_of_it() {
        let large = usize::try_from(DIRECTORY).unwrap() + 100;
        let mut zip = b"PK\x03\x04".to_vec();
        zip.resize(large, 0);
        let mut other = vec![0; large];
        let (was_zip, was) = (print_of(&zip), print_of(&other));
        other[0] = 1;
        assert_ne!(print_of(&other), was);
        zip[large - 1] = 1;
        assert_ne!(print_of(&zip), was_zip);
    }
}
