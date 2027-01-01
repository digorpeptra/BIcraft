//! Bytes set aside in a temporary file while a large file is written: what a save has made and does not
//! need yet goes to the disk instead of the memory. The file has no name once it is made on Unix and is
//! deleted by the system when it closes on Windows, so that nothing stays of it, whatever ends the process.
//!
//! What cannot be set aside (a full disk, a folder that cannot be written) stays in memory: a save that
//! went through without this goes through with it.
//!
//! Role: write pages (streaming)

use std::borrow::Cow;
use std::fs::File;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// The smallest bytes worth a place in the file.
const SMALLEST: usize = 256 << 10;

/// The bytes each checksum covers.
const SUMMED: usize = 64 << 10;

/// Where temporary files of any size go: `BICRAFT_SPILL_DIR`, else the system's temporary folder; no folder where the
/// system has none (what goes to one then stays in memory).
pub fn spill_dir() -> PathBuf {
    match crate::var_os("BICRAFT_SPILL_DIR").filter(|v| !v.is_empty()) {
        Some(dir) => dir.into(),
        None if cfg!(target_family = "wasm") => PathBuf::new(),
        None => std::env::temp_dir(),
    }
}

/// Whether the folder `dir` is itself in memory, as `/tmp` is on some Linux systems: what goes there leaves no room.
/// `false` where nothing says so.
pub fn is_in_memory(dir: &Path) -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    std::fs::canonicalize(dir).is_ok_and(|dir| in_memory_by(&mounts, &dir))
}

/// [`is_in_memory`] as `mounts`, the text of `/proc/self/mounts` (proc(5)), says: each line a device, a folder and the kind of
/// its file system, the last line that has a folder being the one in use.
fn in_memory_by(mounts: &str, dir: &Path) -> bool {
    let mut found: Option<(usize, bool)> = None;
    for line in mounts.lines() {
        let mut words = line.split(' ').skip(1);
        let (Some(at), Some(kind)) = (words.next(), words.next()) else {
            continue;
        };
        let at = at
            .replace("\\040", " ")
            .replace("\\011", "\t")
            .replace("\\134", "\\");
        if dir.starts_with(&at) && found.is_none_or(|(len, _)| at.len() >= len) {
            found = Some((at.len(), matches!(kind, "tmpfs" | "ramfs")));
        }
    }
    found.is_some_and(|(_, memory)| memory)
}

/// A new temporary file in `dir`, `<stem>-<pid>-<n><end>`, open to its owner only, with its path: gone from
/// the folder already on Unix, deleted when it closes on Windows (and marked temporary, so that the system
/// keeps it in its cache rather than write it out). Elsewhere the caller removes it.
pub fn unnamed(dir: &Path, stem: &str, end: &str) -> io::Result<(File, PathBuf)> {
    static MADE: AtomicU64 = AtomicU64::new(0);
    let mut o = std::fs::OpenOptions::new();
    o.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        o.mode(0o600);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        // GENERIC_READ | GENERIC_WRITE | DELETE, FILE_FLAG_DELETE_ON_CLOSE,
        // FILE_ATTRIBUTE_TEMPORARY; the other handles may read, write or delete it
        o.access_mode(0x8000_0000 | 0x4000_0000 | 0x0001_0000)
            .custom_flags(0x0400_0000)
            .attributes(0x100)
            .share_mode(0x1 | 0x2 | 0x4);
    }
    let n = MADE.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(format!("{stem}-{}-{n}{end}", std::process::id()));
    let file = o.open(&path)?;
    #[cfg(unix)]
    let _ = std::fs::remove_file(&path);
    Ok((file, path))
}

/// Reads exactly `buf.len()` bytes of `file` at `offset`; the file's cursor is not used, so several threads
/// may read one file at once.
#[cfg(unix)]
pub fn read_exact_at(file: &File, offset: u64, buf: &mut [u8]) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buf, offset)
}

/// Reads exactly `buf.len()` bytes of `file` at `offset`.
#[cfg(windows)]
pub fn read_exact_at(file: &File, offset: u64, buf: &mut [u8]) -> io::Result<()> {
    let mut done = 0usize;
    while done < buf.len() {
        let rest = buf.get_mut(done..).unwrap_or_default();
        let at = offset.saturating_add(u64::try_from(done).unwrap_or(u64::MAX));
        match std::os::windows::fs::FileExt::seek_read(file, rest, at) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
            Ok(n) => done = done.saturating_add(n),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Reads exactly `buf.len()` bytes of `file` at `offset`.
#[cfg(not(any(unix, windows)))]
pub fn read_exact_at(file: &File, offset: u64, buf: &mut [u8]) -> io::Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = file;
    f.seek(SeekFrom::Start(offset))?;
    f.read_exact(buf)
}

/// Writes `bytes` in `file` at `offset`, several threads at once if they like.
#[cfg(unix)]
pub fn write_all_at(file: &File, offset: u64, bytes: &[u8]) -> io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(file, bytes, offset)
}

/// Writes `bytes` in `file` at `offset`.
#[cfg(windows)]
pub fn write_all_at(file: &File, offset: u64, bytes: &[u8]) -> io::Result<()> {
    let mut done = 0usize;
    while done < bytes.len() {
        let rest = bytes.get(done..).unwrap_or_default();
        let at = offset.saturating_add(u64::try_from(done).unwrap_or(u64::MAX));
        match std::os::windows::fs::FileExt::seek_write(file, rest, at) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::WriteZero)),
            Ok(n) => done = done.saturating_add(n),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Writes `bytes` in `file` at `offset`.
#[cfg(not(any(unix, windows)))]
pub fn write_all_at(file: &File, offset: u64, bytes: &[u8]) -> io::Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    let mut f = file;
    f.seek(SeekFrom::Start(offset))?;
    f.write_all(bytes)
}

/// A temporary file, removed when the last that reads it goes.
#[derive(Debug)]
struct Temporary {
    file: File,
    #[cfg(not(any(unix, windows)))]
    path: PathBuf,
}

#[cfg(not(any(unix, windows)))]
impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Temporary {
    fn new(dir: &Path) -> io::Result<Temporary> {
        let (file, _path) = unnamed(dir, "bicraft-aside", ".tmp")?;
        Ok(Temporary {
            file,
            #[cfg(not(any(unix, windows)))]
            path: _path,
        })
    }
}

/// Where the state of the file is: not made yet, there, or given up.
#[derive(Debug, Default)]
enum Place {
    #[default]
    None,
    There(Arc<Temporary>),
    Refused,
}

/// A temporary file that takes the bytes made on several threads, once they are more than what may stay in
/// memory.
#[derive(Debug)]
pub struct SetAside {
    dir: PathBuf,
    /// Bytes that may still stay in memory.
    left: Mutex<usize>,
    place: Mutex<Place>,
    end: AtomicU64,
    /// Bytes that went to files of their own ([`SetAside::growing`]).
    apart: Arc<AtomicU64>,
}

impl SetAside {
    /// Bytes go to a file made in `dir` when it is first needed, but for the first `in_memory` of them.
    pub fn new(dir: PathBuf, in_memory: usize) -> SetAside {
        SetAside {
            dir,
            left: Mutex::new(in_memory),
            place: Mutex::default(),
            end: AtomicU64::new(0),
            apart: Arc::default(),
        }
    }

    /// Whether bytes may go to the file: it was made, or is now.
    pub fn works(&self) -> bool {
        self.file().is_some()
    }

    /// Nothing more goes to the file: its room on the disk is free once nobody holds what it has.
    pub fn close(&self) {
        *self.place.lock().unwrap_or_else(PoisonError::into_inner) = Place::Refused;
    }

    /// What to tell when the bytes put in the file left the memory for a folder that is in memory too.
    pub fn told(&self) -> Option<String> {
        let bytes = self.bytes().saturating_add(self.apart.load(Ordering::Relaxed));
        (bytes > 0 && is_in_memory(&self.dir)).then(|| {
            format!(
                "the temporary folder is in memory: {} MiB that were to leave the memory stayed in it. \
                 BICRAFT_SPILL_DIR names a folder of a disk to use instead",
                bytes.div_ceil(1 << 20)
            )
        })
    }

    /// Bytes in the file.
    pub fn bytes(&self) -> u64 {
        self.end.load(Ordering::Relaxed)
    }

    /// Whether `len` bytes more stay in memory: they are then counted.
    fn stays(&self, len: usize) -> bool {
        let mut left = self.left.lock().unwrap_or_else(PoisonError::into_inner);
        let after = left.checked_sub(len);
        *left = after.unwrap_or(*left);
        after.is_some()
    }

    fn file(&self) -> Option<Arc<Temporary>> {
        let mut place = self.place.lock().unwrap_or_else(PoisonError::into_inner);
        if matches!(*place, Place::None) {
            *place = Temporary::new(&self.dir).map_or(Place::Refused, |t| Place::There(Arc::new(t)));
        }
        match &*place {
            Place::There(t) => Some(Arc::clone(t)),
            _ => None,
        }
    }

    /// Where one file more, of a size not known yet, may be written: in memory up to `in_memory` bytes.
    pub fn growing(&self, in_memory: usize) -> Growing {
        Growing {
            written: Arc::clone(&self.apart),
            ..Growing::new(self.dir.clone(), in_memory)
        }
    }

    /// Where a file to [`keep`](SetAside::keep) is written as it is made.
    pub fn start(&self) -> Growing {
        let left = *self.left.lock().unwrap_or_else(PoisonError::into_inner);
        self.growing(left)
    }

    /// `bytes`, in the file when they are many and those kept in memory are already enough.
    pub fn keep(&self, bytes: impl Into<FileBytes>) -> FileBytes {
        let bytes = bytes.into();
        let Kept::Memory(held) = &bytes.0 else {
            return bytes;
        };
        let len = held.len();
        if len < SMALLEST || self.stays(len) {
            return bytes;
        }
        let Some(file) = self.file() else {
            return bytes;
        };
        let at = self.end.fetch_add(len as u64, Ordering::Relaxed);
        if write_all_at(&file.file, at, held).is_err() {
            // no room: neither this nor what follows
            *self.place.lock().unwrap_or_else(PoisonError::into_inner) = Place::Refused;
            return bytes;
        }
        let sums = held.chunks(SUMMED).map(crc32fast::hash).collect();
        FileBytes(Kept::File(Arc::new(InFile { file, at, len, sums })))
    }
}

/// Bytes that come one after the other, more and more of them: in memory while they are few, then in a file
/// of their own ([`SetAside::growing`]).
#[derive(Debug)]
pub struct Growing {
    dir: PathBuf,
    in_memory: usize,
    /// What is not in the file.
    held: Vec<u8>,
    file: Option<(Arc<Temporary>, usize, Vec<u32>)>,
    /// The file could not be written: they stay in memory.
    refused: bool,
    /// Told the bytes that go to the file.
    written: Arc<AtomicU64>,
}

impl Growing {
    /// Bytes stay in memory up to `in_memory` of them, then go to a file made in `dir`.
    pub fn new(dir: PathBuf, in_memory: usize) -> Growing {
        Growing {
            dir,
            in_memory,
            held: Vec::new(),
            file: None,
            refused: false,
            written: Arc::default(),
        }
    }

    /// Bytes that stay in memory whatever comes.
    pub fn in_memory() -> Growing {
        Growing::new(PathBuf::new(), usize::MAX)
    }

    /// Whether the disk did not take them: they are in memory, and so is what follows.
    pub fn is_refused(&self) -> bool {
        self.refused
    }

    /// Whether `bytes` in all stay in memory.
    pub fn holds(&self, bytes: usize) -> bool {
        self.refused || (self.file.is_none() && bytes <= self.in_memory.max(SMALLEST))
    }

    /// Makes room for `more` bytes, no more than that, when they stay in memory.
    pub fn reserve(&mut self, more: usize) {
        if self.holds(self.held.len().saturating_add(more)) {
            self.held.reserve_exact(more);
        }
    }

    pub fn put(&mut self, bytes: &[u8]) -> io::Result<()> {
        let all = self.held.len().saturating_add(bytes.len());
        let mut rest = bytes;
        if !self.holds(all) && all > SMALLEST {
            // what is held up to a whole number of checksums, then what follows from where it is
            let short = self
                .held
                .len()
                .next_multiple_of(SUMMED)
                .saturating_sub(self.held.len());
            let (head, tail) = rest.split_at(short.min(rest.len()));
            self.hold(head)?;
            rest = tail;
            let mut held = std::mem::take(&mut self.held);
            let last = held.split_off(held.len() / SUMMED * SUMMED);
            let written = self.write_out(&held)?;
            if written && !last.is_empty() {
                self.held = last;
            } else if written {
                let (whole, tail) = rest.split_at(rest.len() / SUMMED * SUMMED);
                if self.write_out(whole)? {
                    rest = tail;
                }
            } else {
                self.hold(&held)?;
                self.hold(&last)?;
            }
        }
        self.hold(rest)
    }

    /// [`put`](Self::put) of bytes made for it: not copied when they are the first.
    pub fn put_owned(&mut self, bytes: Vec<u8>) -> io::Result<()> {
        if !self.held.is_empty() || !self.holds(bytes.len()) {
            return self.put(&bytes);
        }
        self.held = bytes;
        Ok(())
    }

    fn hold(&mut self, bytes: &[u8]) -> io::Result<()> {
        let room = self.held.try_reserve(bytes.len());
        room.map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
        self.held.extend_from_slice(bytes);
        Ok(())
    }

    /// Writes `bytes` at the end of the file, made if there is none. `false`: the disk does not take them, and what it
    /// took is held again.
    fn write_out(&mut self, bytes: &[u8]) -> io::Result<bool> {
        if bytes.is_empty() {
            return Ok(!self.refused);
        }
        if self.file.is_none() && !self.refused {
            match Temporary::new(&self.dir) {
                Ok(made) => self.file = Some((Arc::new(made), 0, Vec::new())),
                Err(_) => self.refused = true,
            }
        }
        let Some((file, len, sums)) = &mut self.file else {
            return Ok(false);
        };
        if write_all_at(&file.file, *len as u64, bytes).is_ok() {
            sums.extend(bytes.chunks(SUMMED).map(crc32fast::hash));
            *len = len.saturating_add(bytes.len());
            self.written.fetch_add(bytes.len() as u64, Ordering::Relaxed);
            return Ok(true);
        }
        self.refused = true;
        if let Some((file, len, sums)) = self.file.take() {
            self.held = InFile {
                file,
                at: 0,
                len,
                sums,
            }
            .read(0..len)?;
        }
        Ok(false)
    }

    /// The bytes, all there.
    pub fn finish(mut self) -> io::Result<FileBytes> {
        if self.file.is_some() {
            let held = std::mem::take(&mut self.held);
            if !self.write_out(&held)? {
                self.hold(&held)?;
            }
        }
        Ok(match self.file {
            Some((file, len, sums)) => FileBytes(Kept::File(Arc::new(InFile {
                file,
                at: 0,
                len,
                sums,
            }))),
            None => {
                self.held.shrink_to_fit();
                self.held.into()
            }
        })
    }
}

/// The bytes of a file to write, held once however many copies are made: in memory or set aside
/// ([`SetAside::keep`]).
#[derive(Debug, Clone)]
pub struct FileBytes(Kept);

#[derive(Debug, Clone)]
enum Kept {
    Memory(Arc<Vec<u8>>),
    File(Arc<InFile>),
}

#[derive(Debug)]
struct InFile {
    file: Arc<Temporary>,
    at: u64,
    len: usize,
    /// The CRC-32 of each [`SUMMED`] bytes: a system that finds the disk full once it writes its cache out
    /// says so to nobody who only reads.
    sums: Vec<u32>,
}

impl InFile {
    fn read(&self, range: Range<usize>) -> io::Result<Vec<u8>> {
        let first = range.start / SUMMED;
        let from = first.saturating_mul(SUMMED);
        let to = range.end.div_ceil(SUMMED).saturating_mul(SUMMED).min(self.len);
        if range.start > range.end || range.end > self.len {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let mut bytes = Vec::new();
        let size = to.saturating_sub(from);
        bytes
            .try_reserve_exact(size)
            .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
        bytes.resize(size, 0);
        read_exact_at(&self.file.file, self.at.saturating_add(from as u64), &mut bytes)?;
        let sums = self.sums.iter().skip(first);
        if !bytes
            .chunks(SUMMED)
            .zip(sums)
            .all(|(b, sum)| crc32fast::hash(b) == *sum)
        {
            return Err(io::Error::other(
                "a temporary file does not hold what was written in it (is its disk full?)",
            ));
        }
        bytes.truncate(range.end.saturating_sub(from));
        bytes.drain(..range.start.saturating_sub(from));
        Ok(bytes)
    }
}

impl From<Vec<u8>> for FileBytes {
    fn from(bytes: Vec<u8>) -> FileBytes {
        FileBytes(Kept::Memory(Arc::new(bytes)))
    }
}

impl FileBytes {
    pub fn len(&self) -> usize {
        match &self.0 {
            Kept::Memory(b) => b.len(),
            Kept::File(f) => f.len,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether they are in a file ([`SetAside`]).
    pub fn is_aside(&self) -> bool {
        matches!(self.0, Kept::File(_))
    }

    /// What they take in memory.
    pub fn held(&self) -> usize {
        match &self.0 {
            Kept::Memory(b) => b.len(),
            Kept::File(f) => f.sums.len().saturating_mul(size_of::<u32>()),
        }
    }

    /// Their CRC-32.
    pub fn crc32(&self) -> u32 {
        match &self.0 {
            Kept::Memory(b) => crc32fast::hash(b),
            Kept::File(f) => {
                let mut whole = crc32fast::Hasher::new();
                let mut left = f.len;
                for sum in &f.sums {
                    let n = left.min(SUMMED);
                    whole.combine(&crc32fast::Hasher::new_with_initial_len(*sum, n as u64));
                    left = left.saturating_sub(n);
                }
                whole.finalize()
            }
        }
    }

    /// The bytes in memory, not copied when nothing else holds them.
    pub fn into_vec(self) -> io::Result<Vec<u8>> {
        match self.0 {
            Kept::Memory(b) => Ok(Arc::unwrap_or_clone(b)),
            Kept::File(f) => f.read(0..f.len),
        }
    }

    pub fn read(&self) -> io::Result<Cow<'_, [u8]>> {
        self.read_range(0..self.len())
    }

    /// The bytes `range` of them.
    pub fn read_range(&self, range: Range<usize>) -> io::Result<Cow<'_, [u8]>> {
        match &self.0 {
            Kept::Memory(b) => b
                .get(range)
                .map(Cow::Borrowed)
                .ok_or_else(|| io::ErrorKind::UnexpectedEof.into()),
            Kept::File(f) => f.read(range).map(Cow::Owned),
        }
    }
}

impl PartialEq for FileBytes {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && matches!((self.read(), other.read()), (Ok(a), Ok(b)) if a == b)
    }
}

impl Eq for FileBytes {}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i * 31 % 251) as u8).collect()
    }

    #[test]
    fn a_folder_in_memory_is_told_from_the_mounts() {
        let mounts = "/dev/sda1 / ext4 rw 0 0\ntmpfs /tmp tmpfs rw 0 0\n/dev/sdb1 /tmp/a\\040disk xfs rw 0 0\n\
                      tmpfs /run ramfs rw 0 0\n/dev/sdc1 /run ext4 rw 0 0\nshort\n";
        for (dir, memory) in [
            ("/tmp", true),
            ("/tmp/x/y", true),
            ("/tmpfile", false),
            ("/tmp/a disk/x", false),
            ("/home", false),
            ("/run", false),
        ] {
            assert_eq!(in_memory_by(mounts, Path::new(dir)), memory, "{dir}");
        }
        assert!(!in_memory_by("", Path::new("/tmp")));
    }

    #[test]
    fn what_is_set_aside_reads_back_by_ranges_and_leaves_no_file() {
        let dir = crate::tempdir::TempDir::new("aside");
        let aside = SetAside::new(dir.to_path_buf(), SMALLEST);
        let whole = bytes(3 * SMALLEST + 17);
        let first = aside.keep(bytes(SMALLEST));
        assert_eq!(first.held(), SMALLEST, "the first stay in memory");
        let kept = aside.keep(whole.clone());
        assert!(kept.held() < SMALLEST, "{}", kept.held());
        assert_eq!(kept.read().unwrap(), whole);
        for r in [
            0..1,
            SUMMED - 1..SUMMED + 1,
            5..5,
            whole.len() - 9..whole.len(),
            70_001..300_000,
        ] {
            assert_eq!(kept.read_range(r.clone()).unwrap(), &whole[r]);
        }
        assert!(kept.read_range(0..whole.len() + 1).is_err());
        #[cfg(unix)]
        assert_eq!(std::fs::read_dir(&*dir).unwrap().count(), 0);
        aside.close();
        assert!(!aside.keep(whole.clone()).is_aside(), "nothing more goes to it");
        drop(aside);
        assert_eq!(kept.read().unwrap(), whole, "read after its writer went");
    }

    #[test]
    fn bytes_that_grow_past_memory_are_the_same_in_the_file() {
        let dir = crate::tempdir::TempDir::new("aside-grow");
        let whole = bytes(5 * SMALLEST + 4321);
        for (in_memory, there) in [(0, true), (2 * SMALLEST, true), (whole.len(), false)] {
            let mut g = Growing::new(dir.to_path_buf(), in_memory);
            for piece in whole.chunks(100_003) {
                g.put(piece).unwrap();
            }
            let kept = g.finish().unwrap();
            assert_eq!(kept.held() < SMALLEST, there);
            assert_eq!(kept.read().unwrap(), whole);
            assert_eq!(kept.crc32(), crc32fast::hash(&whole));
            assert_eq!(kept.into_vec().unwrap(), whole);
        }
        // (pieces of every size, the first ones held up to an odd one)
        for (first, piece) in [
            (300_001, 7),
            (299_999, 70_001),
            (SMALLEST - 1, 2 * SUMMED + 1),
            (1, whole.len()),
        ] {
            let mut g = Growing::new(dir.to_path_buf(), 300_010);
            let (head, tail) = whole.split_at(first);
            g.put_owned(head.to_vec()).unwrap();
            for piece in tail.chunks(piece) {
                g.put(piece).unwrap();
            }
            let kept = g.finish().unwrap();
            assert!(kept.is_aside());
            assert!(kept.read().unwrap() == whole, "{first} then {piece}");
        }
        let mut g = Growing::new(dir.join("not there"), 0);
        g.put(&whole).unwrap();
        g.put(&whole).unwrap();
        assert_eq!(g.finish().unwrap().read().unwrap(), [&whole[..], &whole].concat());
    }

    /// A disk that takes no file, or no more of one, loses nothing.
    #[test]
    fn a_disk_that_fails_leaves_every_byte_in_memory() {
        let dir = crate::tempdir::TempDir::new("aside-full");
        let whole = bytes(5 * SMALLEST + 4321);
        for (there, after) in [(false, 0), (true, 3)] {
            let place = if there {
                dir.to_path_buf()
            } else {
                dir.join("not there")
            };
            let mut g = Growing::new(place, 0);
            for (i, piece) in whole.chunks(200_003).enumerate() {
                if there && i == after {
                    // (the same file, open to be read only: it takes no more)
                    let path = dir.join("read only");
                    let (file, _, _) = g.file.as_mut().unwrap();
                    let mut taken = vec![0; file.file.metadata().unwrap().len() as usize];
                    read_exact_at(&file.file, 0, &mut taken).unwrap();
                    std::fs::write(&path, taken).unwrap();
                    *file = Arc::new(Temporary {
                        file: File::open(&path).unwrap(),
                        #[cfg(not(any(unix, windows)))]
                        path,
                    });
                }
                g.put(piece).unwrap();
            }
            let kept = g.finish().unwrap();
            assert!(!kept.is_aside());
            assert!(kept.read().unwrap() == whole, "there {there}");
        }
    }

    #[test]
    fn what_cannot_be_set_aside_stays_in_memory() {
        let dir = crate::tempdir::TempDir::new("aside-none");
        let aside = SetAside::new(dir.join("not there"), 0);
        let whole = bytes(2 * SMALLEST);
        let kept = aside.keep(whole.clone());
        assert_eq!(kept.held(), whole.len());
        assert_eq!(kept.read().unwrap(), whole);
    }

    #[test]
    fn bytes_lost_by_the_disk_are_an_error() {
        let dir = crate::tempdir::TempDir::new("aside-lost");
        let aside = SetAside::new(dir.to_path_buf(), 0);
        let kept = aside.keep(bytes(2 * SMALLEST));
        let Kept::File(f) = &kept.0 else {
            panic!("in memory");
        };
        write_all_at(&f.file.file, SMALLEST as u64, &[0; 100]).unwrap();
        assert!(kept.read().is_err());
        assert!(kept.read_range(0..SUMMED).is_ok());
    }
}
