//! Parts too large to hold in memory (`docs/formats/pbix-package.md` §11, "Packages over
//! 4 GiB"). When a package is read from a source that can be opened again (a file), a part whose
//! declared size is over [`crate::ReadLimits::max_part_bytes`] is not read: the part records where
//! its compressed bytes are ([`Deferred`]) and [`crate::Package::write`] copies them from there,
//! in fixed-size pieces, without decompressing or recompressing them.

use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use bicraft_env::aside::{FileBytes, Growing};

/// A reader that can also seek.
pub trait ReadSeek: Read + Seek + Send {}
impl<T: Read + Seek + Send> ReadSeek for T {}

/// Something that can open the whole archive again, any number of times.
pub trait ArchiveSource: Send + Sync + std::fmt::Debug {
    /// A fresh reader positioned at the start of the archive.
    fn open(&self) -> io::Result<Box<dyn ReadSeek>>;

    /// Reads `buf.len()` bytes of the archive at `offset`, on several threads where the source
    /// allows it, and returns their CRC-32. `None`: this source cannot (the caller reads through
    /// [`ArchiveSource::open`]).
    fn read_at(&self, _offset: u64, _buf: &mut [u8]) -> Option<io::Result<u32>> {
        None
    }

    /// The archive opened once for reads at several places. `None`: this source cannot.
    fn positional(&self) -> Option<io::Result<Box<dyn ReadAt>>> {
        None
    }

    /// The archive in memory, when it was set aside in a temporary file: `None`: it was not.
    fn held(&self) -> Option<io::Result<Arc<dyn ArchiveSource>>> {
        None
    }

    /// The file the archive is in, by its name: what it holds goes when another file takes that name. `None`: it is
    /// in no such file.
    fn named(&self) -> Option<&FileSource> {
        None
    }

    /// Where the archive is, and what says that it is still the one opened: its length, its time and the system's own mark
    /// of it. `None`: nothing says it.
    fn identity(&self) -> Option<(&Path, String)> {
        None
    }

    /// Whether the archive may have been written since it was opened although its length and time say no: a
    /// caller that has not read all of it checks what it has before it relies on it.
    fn touched(&self) -> bool {
        false
    }
}

/// An open archive read at any place, from several threads at once.
pub trait ReadAt: Send + Sync {
    /// Reads exactly `buf.len()` bytes at `offset`; an error when the archive changed.
    fn read_exact_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()>;
}

/// An open file, checked after each read to be the one its [`FileSource`] recorded.
#[derive(Debug)]
struct OpenFile {
    file: std::fs::File,
    source: FileSource,
}

impl ReadAt for OpenFile {
    fn read_exact_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        crate::parread::fill(&self.file, offset, buf).map_err(|e| {
            // another program that writes the file cuts it first: its end is met where it had bytes, and it
            // may have its length again by now
            let had = offset
                .checked_add(buf.len() as u64)
                .is_some_and(|end| end <= self.source.len);
            if had && e.kind() == io::ErrorKind::UnexpectedEof {
                self.source.changed()
            } else {
                e
            }
        })?;
        self.source.check(&self.file)
    }
}

/// A package file on disk. Opening it again fails when the file changed since it was read (its
/// length or modification time differ), so a part is never copied from a different file.
#[derive(Debug, Clone)]
pub struct FileSource {
    path: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
    mark: Mark,
}

/// What the system says of a file that a program which sets its modification time back does not: on Unix the
/// file itself and the time of its last change of any kind, on Windows when it was made.
type Mark = (u64, u64, i64, i64);

#[cfg(unix)]
fn mark(meta: &std::fs::Metadata) -> Mark {
    use std::os::unix::fs::MetadataExt as _;
    (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec())
}

#[cfg(windows)]
fn mark(meta: &std::fs::Metadata) -> Mark {
    use std::os::windows::fs::MetadataExt as _;
    (meta.creation_time(), 0, 0, 0)
}

#[cfg(not(any(unix, windows)))]
fn mark(_: &std::fs::Metadata) -> Mark {
    (0, 0, 0, 0)
}

impl FileSource {
    /// Records the file's current length and modification time.
    pub fn new(path: &Path) -> io::Result<FileSource> {
        let meta = std::fs::metadata(path)?;
        Ok(FileSource {
            path: path.to_path_buf(),
            len: meta.len(),
            modified: meta.modified().ok(),
            mark: mark(&meta),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The file recorded, which has just been renamed to `path`. When another program has replaced it there
    /// since, opening it fails, as it does for any file that changed.
    pub fn renamed(self, path: &Path) -> FileSource {
        match FileSource::new(path) {
            Ok(now) if now.len == self.len && now.modified == self.modified => now,
            _ => FileSource {
                path: path.to_path_buf(),
                ..self
            },
        }
    }

    /// The file, opened again; an error when it changed since it was recorded.
    fn reopen(&self) -> io::Result<std::fs::File> {
        let file = std::fs::File::open(&self.path)?;
        self.check(&file)?;
        Ok(file)
    }

    /// An error when `file` is not as it was recorded.
    fn check(&self, file: &std::fs::File) -> io::Result<()> {
        let meta = file.metadata()?;
        if meta.len() != self.len || meta.modified().ok() != self.modified {
            return Err(self.changed());
        }
        Ok(())
    }

    /// The file, open for as long as the source is there: read as it is now whatever takes its name.
    fn kept_open(&self) -> io::Result<OpenSource> {
        Ok(OpenSource(Arc::new(OpenFile {
            file: self.reopen()?,
            source: self.clone(),
        })))
    }

    fn changed(&self) -> io::Error {
        io::Error::other(format!(
            "{} changed since it was opened; open it again",
            self.path.display()
        ))
    }
}

impl ArchiveSource for FileSource {
    fn open(&self) -> io::Result<Box<dyn ReadSeek>> {
        Ok(Box::new(io::BufReader::with_capacity(1 << 16, self.reopen()?)))
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Option<io::Result<u32>> {
        Some(
            self.reopen()
                .and_then(|_| crate::parread::read_at(&self.path, offset, buf)),
        )
    }

    fn positional(&self) -> Option<io::Result<Box<dyn ReadAt>>> {
        let open = |file| -> Box<dyn ReadAt> {
            Box::new(OpenFile {
                file,
                source: self.clone(),
            })
        };
        Some(self.reopen().map(open))
    }

    fn named(&self) -> Option<&FileSource> {
        Some(self)
    }

    fn identity(&self) -> Option<(&Path, String)> {
        let written = self.modified?.duration_since(SystemTime::UNIX_EPOCH).ok()?;
        let state = format!("{}|{}|{:?}", self.len, written.as_nanos(), self.mark);
        Some((&self.path, state))
    }

    fn touched(&self) -> bool {
        // (a file gone, or of another length or time, is told by the next read of it)
        std::fs::metadata(&self.path).is_ok_and(|now| {
            now.len() == self.len && now.modified().ok() == self.modified && mark(&now) != self.mark
        })
    }
}

/// A file kept open ([`FileSource::kept_open`]).
#[derive(Debug, Clone)]
struct OpenSource(Arc<OpenFile>);

impl ReadAt for OpenSource {
    fn read_exact_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        self.0.read_exact_at(offset, buf)
    }
}

impl ArchiveSource for OpenSource {
    fn open(&self) -> io::Result<Box<dyn ReadSeek>> {
        let read = Cursor {
            len: self.0.source.len,
            source: self.clone(),
            at: 0,
        };
        Ok(Box::new(io::BufReader::with_capacity(1 << 16, read)))
    }

    fn positional(&self) -> Option<io::Result<Box<dyn ReadAt>>> {
        Some(Ok(Box::new(self.clone())))
    }
}

/// A part's bytes held once, whatever the copies of the package ([`crate::Package::put_shared`]), in memory or
/// set aside: the source, for as long as no file holds them.
#[derive(Debug, Clone)]
pub struct MemorySource(FileBytes);

impl MemorySource {
    pub fn new(bytes: impl Into<FileBytes>) -> MemorySource {
        MemorySource(bytes.into())
    }
}

impl ReadAt for MemorySource {
    fn read_exact_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let end = |at: usize| at.checked_add(buf.len());
        let range = usize::try_from(offset).ok().and_then(|at| Some(at..end(at)?));
        let bytes = self.0.read_range(range.ok_or(io::ErrorKind::UnexpectedEof)?)?;
        buf.copy_from_slice(&bytes);
        Ok(())
    }
}

/// `len` bytes of `source` read one piece after the other.
struct Cursor<S> {
    source: S,
    len: u64,
    at: u64,
}

impl<S: ReadAt> Read for Cursor<S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.len.saturating_sub(self.at);
        let n = usize::try_from(left).unwrap_or(usize::MAX).min(buf.len());
        self.source
            .read_exact_at(self.at, buf.get_mut(..n).unwrap_or_default())?;
        self.at = self.at.saturating_add(n as u64);
        Ok(n)
    }
}

impl<S> Seek for Cursor<S> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
            SeekFrom::End(by) => self.len.checked_add_signed(by),
        };
        self.at = at.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

impl ArchiveSource for MemorySource {
    fn open(&self) -> io::Result<Box<dyn ReadSeek>> {
        let read = Cursor {
            len: self.0.len() as u64,
            source: self.clone(),
            at: 0,
        };
        // (each read of what is set aside checks 64 KiB at least)
        Ok(Box::new(io::BufReader::with_capacity(1 << 18, read)))
    }

    fn positional(&self) -> Option<io::Result<Box<dyn ReadAt>>> {
        Some(Ok(Box::new(self.clone())))
    }

    fn held(&self) -> Option<io::Result<Arc<dyn ArchiveSource>>> {
        let held = |bytes| Arc::new(MemorySource::new(bytes)) as Arc<dyn ArchiveSource>;
        self.0.is_aside().then(|| self.0.clone().into_vec().map(held))
    }
}

/// Where the bytes of a part that was not read into memory are.
#[derive(Debug, Clone)]
pub struct Deferred {
    pub source: Arc<dyn ArchiveSource>,
    /// Offset of the part's compressed data in the archive.
    pub data_offset: u64,
    pub compressed_size: u64,
    /// Decompressed size.
    pub size: u64,
    pub crc32: u32,
}

/// Two deferred parts are equal when they describe the same bytes (the sources are not
/// compared).
impl PartialEq for Deferred {
    fn eq(&self, other: &Self) -> bool {
        self.compressed_size == other.compressed_size && self.size == other.size && self.crc32 == other.crc32
    }
}

impl Eq for Deferred {}

impl Deferred {
    /// The most bytes the part can decompress to, whatever size its header declares: DEFLATE
    /// makes at most 258 bytes out of 2 bits (RFC 1951, 3.2.5), so 1,032 out of one.
    pub(crate) fn most_bytes(&self) -> usize {
        usize::try_from(self.compressed_size.saturating_mul(1032)).unwrap_or(usize::MAX)
    }

    /// The same bytes where they stay when another file takes the name of the one they are in: in that file, kept
    /// open, where the system leaves one that was replaced to who has it open (Unix), else in a temporary file of the
    /// folder `aside`. Never in the memory: an error when the disk does not take them.
    pub fn outliving(&self, aside: &Path) -> io::Result<Deferred> {
        self.outliving_by(aside, cfg!(unix))
    }

    fn outliving_by(&self, aside: &Path, open: bool) -> io::Result<Deferred> {
        let Some(file) = self.source.named() else {
            return Ok(self.clone());
        };
        if open {
            return Ok(Deferred {
                source: Arc::new(file.kept_open()?),
                ..self.clone()
            });
        }
        if bicraft_env::aside::is_in_memory(aside) {
            return Err(io::Error::other("the temporary folder is in memory"));
        }
        let mut copy = Growing::new(aside.to_path_buf(), 0);
        let mut from = self.raw_reader()?;
        let mut piece = vec![0u8; 1 << 20];
        loop {
            bicraft_env::deadline::check()?;
            let n = from.read(&mut piece)?;
            if n == 0 {
                break;
            }
            copy.put(piece.get(..n).unwrap_or_default())?;
            if copy.is_refused() {
                return Err(io::ErrorKind::StorageFull.into());
            }
        }
        let bytes = copy.finish()?;
        if bytes.len() as u64 != self.compressed_size {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(Deferred {
            source: Arc::new(MemorySource::new(bytes)),
            data_offset: 0,
            ..self.clone()
        })
    }

    /// The compressed bytes as stored in the archive.
    pub fn raw_reader(&self) -> io::Result<Window<Box<dyn ReadSeek>>> {
        Window::new(self.source.open()?, self.data_offset, self.compressed_size)
    }
}

/// A read-only, seekable view of `len` bytes of `inner` starting at `base`.
#[derive(Debug)]
pub struct Window<R> {
    inner: R,
    base: u64,
    len: u64,
    pos: u64,
}

impl<R: Read + Seek> Window<R> {
    pub fn new(mut inner: R, base: u64, len: u64) -> io::Result<Window<R>> {
        base.checked_add(len)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "window past the end"))?;
        inner.seek(SeekFrom::Start(base))?;
        Ok(Window {
            inner,
            base,
            len,
            pos: 0,
        })
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl<R: Read + Seek> Read for Window<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.len.saturating_sub(self.pos);
        let want = usize::try_from(left).unwrap_or(usize::MAX).min(buf.len());
        let Some(dst) = buf.get_mut(..want) else {
            return Ok(0);
        };
        if dst.is_empty() {
            return Ok(0);
        }
        let n = self.inner.read(dst)?;
        self.pos = self.pos.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
        Ok(n)
    }
}

impl<R: Read + Seek> Seek for Window<R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let bad = || io::Error::new(io::ErrorKind::InvalidInput, "seek outside the window");
        let target = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(d) => self.len.checked_add_signed(d),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
        }
        .ok_or_else(bad)?;
        let absolute = self.base.checked_add(target).ok_or_else(bad)?;
        self.inner.seek(SeekFrom::Start(absolute))?;
        self.pos = target;
        Ok(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn window_reads_and_seeks_inside_its_range() {
        let data: Vec<u8> = (0u8..100).collect();
        let mut w = Window::new(Cursor::new(data), 10, 20).unwrap();
        let mut out = Vec::new();
        w.read_to_end(&mut out).unwrap();
        assert_eq!(out, (10u8..30).collect::<Vec<_>>());
        assert_eq!(w.seek(SeekFrom::End(-5)).unwrap(), 15);
        let mut b = [0u8; 10];
        assert_eq!(w.read(&mut b).unwrap(), 5);
        assert_eq!(b[..5], [25, 26, 27, 28, 29]);
        assert!(w.seek(SeekFrom::Current(-100)).is_err());
        assert!(Window::new(Cursor::new(vec![]), u64::MAX, 2).is_err());
    }

    /// Another program writes the file: cut for a moment, it is a file that changed, not a system's error.
    #[test]
    fn a_file_cut_while_it_is_read_has_changed() {
        let dir = crate::tempdir::TempDir::new("opc-cut");
        let path = dir.join("p.pbix");
        std::fs::write(&path, [7u8; 100]).unwrap();
        let file = FileSource::new(&path).unwrap().positional().unwrap().unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(10)
            .unwrap();
        let said = |at| file.read_exact_at(at, &mut [0; 50]).unwrap_err();
        assert!(
            said(20).to_string().contains("changed since it was opened"),
            "{}",
            said(20)
        );
        // a place the file never had
        assert_eq!(said(90).kind(), io::ErrorKind::UnexpectedEof);
    }

    /// The parts of a file just saved are in the file that was written, not in the one another program put in its
    /// place at once.
    #[test]
    fn a_file_renamed_is_the_one_recorded() {
        let dir = crate::tempdir::TempDir::new("opc-renamed");
        let (tmp, path) = (dir.join("a.tmp"), dir.join("a.bin"));
        for theirs in [None, Some(b"theirs")] {
            std::fs::write(&tmp, b"ours").unwrap();
            let written = FileSource::new(&tmp).unwrap();
            std::fs::rename(&tmp, &path).unwrap();
            theirs.iter().for_each(|b| std::fs::write(&path, b).unwrap());
            let now = written.renamed(&path);
            assert_eq!(now.path(), path);
            assert_eq!(now.open().is_ok(), theirs.is_none());
        }
    }

    /// A part left in its file is read after another file took its name, from the file kept open or from a copy on the
    /// disk; what was written over in place is told.
    #[test]
    fn a_part_outlives_the_file_it_is_in() {
        let dir = crate::tempdir::TempDir::new("opc-outliving");
        let bytes: Vec<u8> = (0..3_000_000u32)
            .map(|i| (i.wrapping_mul(0x9E37_79B9) >> 24) as u8)
            .collect();
        for open in [cfg!(unix), false] {
            let (path, tmp) = (dir.join("p.pbix"), dir.join("p.tmp"));
            std::fs::write(&path, &bytes).unwrap();
            let at = Deferred {
                source: Arc::new(FileSource::new(&path).unwrap()),
                data_offset: 1_000,
                compressed_size: 2_900_000,
                size: 2_900_000,
                crc32: crc32fast::hash(&bytes[1_000..2_901_000]),
            };
            let stays = at.outliving_by(&dir, open).unwrap();
            assert!(
                at.outliving_by(&dir.join("none"), false).is_err(),
                "never in the memory"
            );
            std::fs::write(&tmp, b"another").unwrap();
            std::fs::rename(&tmp, &path).unwrap();
            assert!(at.raw_reader().is_err());
            let mut got = Vec::new();
            stays.raw_reader().unwrap().read_to_end(&mut got).unwrap();
            assert!(got == bytes[1_000..2_901_000]);
            let mut some = [0; 7];
            let file = stays.source.positional().unwrap().unwrap();
            file.read_exact_at(stays.data_offset + 5, &mut some).unwrap();
            assert_eq!(some, bytes[1_005..1_012]);
            // (and again, which copies nothing)
            assert!(Arc::ptr_eq(
                &stays.outliving_by(&dir, open).unwrap().source,
                &stays.source
            ));
        }
    }

    #[test]
    fn a_changed_file_is_refused() {
        let dir = crate::tempdir::TempDir::new("opc-src");
        let path = dir.join("a.bin");
        std::fs::write(&path, b"abc").unwrap();
        let src = FileSource::new(&path).unwrap();
        assert!(src.open().is_ok());
        std::fs::write(&path, b"abcd").unwrap();
        assert!(src.open().is_err());
    }
}
