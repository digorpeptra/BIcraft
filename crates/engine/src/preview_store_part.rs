//! The compressed `DataModel` of a store left in its package file (G263): what a query needs is
//! read there when it needs it, by [`bicraft_xpress9::RangedDataModel`].
//! Role: read xpress9 (incremental)
//!
//! The part's CRC-32 is not taken before the first answer starts, but beside it: every read takes the
//! CRC of the pieces of [`PIECE`] bytes it reads, a thread takes that of the others, and all of them
//! together must give the part's. No value leaves the store before that ([`FilePart::settled`]), and a
//! piece read again must have the CRC it had. So a file that changes while it is open gives an error,
//! even when its size and time are the same, never other values.
//!
//! The thread starts once the blocks are listed ([`FilePart::check_beside`]): reading the whole part
//! takes all the disk gives, and finding the blocks' headers meanwhile took ten times as long. A header
//! is therefore read alone, without its piece, and compared with it at the end.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};

use bicraft_opc::{Deferred, Part, ReadAt};
use bicraft_xpress9::{Error, PartReader, PartSource};

/// Bytes whose CRC-32 is taken together.
const PIECE: usize = 64 << 10;

/// Pieces the checking thread reads at once.
const CHECKED_AT_ONCE: usize = 16;

/// How long the checking thread leaves the disk to a query's read before it looks again.
const AFTER: std::time::Duration = std::time::Duration::from_micros(50);

/// Reads of at most this many bytes are headers.
const HEADER: usize = 64;

/// Bytes read around a header, for the next one.
const AROUND: usize = 4 << 10;

/// A part stored as it is in a package file.
#[derive(Debug, Clone)]
pub(crate) struct FilePart(Arc<Inner>);

/// Bytes read alone, each with its place in the part.
type Headers = Vec<(usize, Vec<u8>)>;

#[derive(Debug)]
struct Inner {
    /// Where the part is: another place in another file, of the same bytes, after a save.
    at: RwLock<Deferred>,
    size: usize,
    /// The CRC-32 each piece had when it was first read.
    pieces: Vec<OnceLock<u32>>,
    /// The next piece to check that nobody took.
    next: AtomicUsize,
    /// Reads of queries going on: the checking thread waits for them.
    asked: AtomicUsize,
    /// Whether the whole part was read and its own CRC-32 found right, or what is wrong.
    whole: OnceLock<Result<(), String>>,
    /// The headers read alone, and where; `None` once they are compared.
    headers: Mutex<Option<Headers>>,
}

impl FilePart {
    /// `part` left in its file; `None` for a part in memory or a deflated one.
    pub fn open(part: &Part) -> Option<FilePart> {
        let at = part.deferred.as_ref().filter(|_| part.stored)?;
        if at.size != at.compressed_size {
            return None;
        }
        let size = usize::try_from(at.size).ok()?;
        Some(FilePart(Arc::new(Inner {
            size,
            at: RwLock::new(at.clone()),
            pieces: (0..size.div_ceil(PIECE)).map(|_| OnceLock::new()).collect(),
            next: AtomicUsize::new(0),
            asked: AtomicUsize::new(0),
            whole: OnceLock::new(),
            headers: Mutex::new(Some(Vec::new())),
        })))
    }

    /// Starts the check on a thread of its own.
    pub fn check_beside(&self) {
        let job = Arc::clone(&self.0);
        let check = move || {
            let _ = job.settle(true);
            bicraft_env::timings::mark("part: checked");
        };
        // (no thread to be had: checked when a value is asked for)
        let _ = std::thread::Builder::new()
            .name("bicraft-part-check".into())
            .spawn(check);
    }

    /// The part is now where `part`, of the same bytes, says: the file was saved.
    pub fn rebind(&self, part: &Part) {
        let Some(now) = &part.deferred else { return };
        let mut at = self.0.at.write().unwrap_or_else(PoisonError::into_inner);
        if !Arc::ptr_eq(&at.source, &now.source) && *at == *now {
            *at = now.clone();
        }
    }

    /// Waits until the whole part was checked, taking part in it; an error when it is not the one the
    /// package was opened with.
    pub fn settled(&self) -> Result<(), String> {
        self.0.settle(false)
    }
}

/// The stored `DataModel` a write copies blocks from: in memory, or left in its file.
pub(crate) enum StoredPart<'p> {
    Memory(&'p [u8]),
    File(FilePart),
    /// Deflated in its file: to be read whole.
    Whole,
}

impl<'p> StoredPart<'p> {
    pub fn of(part: &'p Part) -> Self {
        match FilePart::open(part) {
            Some(file) => {
                file.check_beside();
                StoredPart::File(file)
            }
            None if part.is_deferred() => StoredPart::Whole,
            None => StoredPart::Memory(&part.data),
        }
    }

    pub fn source(&self) -> Option<&dyn PartSource> {
        match self {
            StoredPart::Memory(bytes) => Some(bytes),
            StoredPart::File(file) => Some(file),
            StoredPart::Whole => None,
        }
    }

    /// What was read is the part's: to ask before anything made of it is used.
    pub fn settled(&self) -> Result<(), String> {
        match self {
            StoredPart::File(file) => file.settled(),
            _ => Ok(()),
        }
    }
}

fn changed() -> String {
    "the file changed since it was opened; open it again".to_string()
}

impl Inner {
    fn place(&self) -> Deferred {
        self.at.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// [`FilePart::settled`]; `behind`: by a thread that lets the queries' reads go first.
    fn settle(&self, behind: bool) -> Result<(), String> {
        if let Some(done) = self.whole.get() {
            return done.clone();
        }
        // every thread that waits takes some of the pieces; then those taken and not read yet
        let read = self.read_left(behind).and_then(|()| self.read_missing());
        self.whole
            .get_or_init(|| read.and_then(|()| self.verify()))
            .clone()
    }

    /// Reads the pieces nobody read, a few at a time, until every one is taken.
    fn read_left(&self, behind: bool) -> Result<(), String> {
        let reader = self.open()?;
        let mut buf = Vec::new();
        while self.whole.get().is_none() {
            if behind && self.asked.load(Ordering::Relaxed) > 0 {
                std::thread::sleep(AFTER);
                continue;
            }
            let from = self.next.fetch_add(CHECKED_AT_ONCE, Ordering::Relaxed);
            if from >= self.pieces.len() {
                break;
            }
            self.read_unread(&reader, from..from.saturating_add(CHECKED_AT_ONCE), &mut buf)?;
        }
        Ok(())
    }

    /// Reads the pieces without a CRC: another thread took them and is not done.
    fn read_missing(&self) -> Result<(), String> {
        let mut reader = None;
        let mut buf = Vec::new();
        for i in 0..self.pieces.len() {
            if self.pieces.get(i).is_some_and(|p| p.get().is_none()) {
                let reader = match &reader {
                    Some(r) => r,
                    None => reader.insert(self.open()?),
                };
                self.read_unread(reader, i..i.saturating_add(1), &mut buf)?;
            }
        }
        Ok(())
    }

    /// Reads those of the pieces `range` that have no CRC yet.
    fn read_unread(
        &self,
        reader: &Reader<'_>,
        range: std::ops::Range<usize>,
        buf: &mut Vec<u8>,
    ) -> Result<(), String> {
        let unread = |i: &usize| self.pieces.get(*i).is_some_and(|p| p.get().is_none());
        let mut at = range.start;
        while at < range.end {
            let n = (at..range.end).take_while(unread).count();
            if n > 0 {
                let bytes = self.bytes_of(at, at.saturating_add(n));
                buf.resize(bytes.len(), 0);
                reader.whole_pieces(at, buf)?;
            }
            at = at.saturating_add(n.max(1));
        }
        Ok(())
    }

    /// The bytes of the pieces from `first` to before `end`.
    fn bytes_of(&self, first: usize, end: usize) -> std::ops::Range<usize> {
        let to = end.saturating_mul(PIECE).min(self.size);
        first.saturating_mul(PIECE).min(to)..to
    }

    /// Whether the pieces read together have the part's CRC-32, and the headers read alone are theirs.
    fn verify(&self) -> Result<(), String> {
        let at = self.place();
        let mut whole = crc32fast::Hasher::new();
        for (i, crc) in self.pieces.iter().enumerate() {
            let crc = *crc.get().ok_or("a piece of the part was not read")?;
            let n = self.bytes_of(i, i.saturating_add(1)).len();
            whole.combine(&crc32fast::Hasher::new_with_initial_len(crc, n as u64));
        }
        if whole.finalize() != at.crc32 {
            return Err("part `DataModel`: CRC-32 mismatch: the file is damaged".into());
        }
        let headers = self.headers.lock().unwrap_or_else(PoisonError::into_inner).take();
        let reader = self.open()?;
        for (from, read) in headers.into_iter().flatten() {
            let mut now = vec![0; read.len()];
            reader.checked(from, &mut now)?;
            if now != read {
                return Err(changed());
            }
        }
        Ok(())
    }

    fn open(&self) -> Result<Reader<'_>, String> {
        let at = self.place();
        Ok(Reader {
            part: self,
            file: open(&at)?,
            offset: at.data_offset,
            last: Mutex::new((0, Vec::new())),
        })
    }
}

fn open(at: &Deferred) -> Result<Box<dyn ReadAt>, String> {
    match at.source.positional() {
        Some(file) => file.map_err(|e| e.to_string()),
        None => Err("the package cannot be read again".into()),
    }
}

impl PartSource for FilePart {
    fn size(&self) -> usize {
        self.0.size
    }

    fn reader(&self) -> Result<Box<dyn PartReader + '_>, Error> {
        Ok(Box::new(self.0.open().map_err(Error::Read)?))
    }
}

/// The file open for a few reads.
struct Reader<'p> {
    part: &'p Inner,
    file: Box<dyn ReadAt>,
    /// Of the part in the file.
    offset: u64,
    /// The bytes around the header read last and where they start, for the next one.
    last: Mutex<(usize, Vec<u8>)>,
}

impl Reader<'_> {
    fn fill(&self, at: usize, buf: &mut [u8]) -> Result<(), String> {
        let offset = self.offset.saturating_add(at as u64);
        self.file.read_exact_at(offset, buf).map_err(|e| e.to_string())
    }

    /// Fills `buf` with whole pieces from `first` on, each compared with what it was, or noted.
    /// (What the check of the whole part found is not said here but by [`FilePart::settled`]: a damaged file would open
    /// or not as the check happens to be done.)
    fn whole_pieces(&self, first: usize, buf: &mut [u8]) -> Result<(), String> {
        self.fill(first.saturating_mul(PIECE), buf)?;
        for (i, piece) in (first..).zip(buf.chunks(PIECE)) {
            let crc = crc32fast::hash(piece);
            let known = self.part.pieces.get(i).ok_or("a piece outside the part")?;
            if *known.get_or_init(|| crc) != crc {
                return Err(changed());
            }
        }
        Ok(())
    }

    /// Fills `buf` with the bytes at `at`, their pieces compared or noted.
    fn checked(&self, at: usize, buf: &mut [u8]) -> Result<(), String> {
        let outside = "a read outside its pieces";
        let end = at.saturating_add(buf.len());
        let (mut from, mut rest) = (at, buf);
        while from < end {
            let i = from / PIECE;
            let piece = self.part.bytes_of(i, i.saturating_add(1));
            // the whole pieces go straight to their place, the two at the ends through a buffer
            let whole = (end - from) / PIECE * PIECE;
            let n = if from == piece.start && whole > 0 {
                let (these, _) = rest.split_at_mut_checked(whole).ok_or(outside)?;
                self.whole_pieces(i, these)?;
                whole
            } else {
                let mut bytes = vec![0; piece.len()];
                self.whole_pieces(i, &mut bytes)?;
                let n = piece.end.min(end).saturating_sub(from);
                let bytes = bytes.get(from - piece.start..).and_then(|b| b.get(..n));
                let (these, _) = rest.split_at_mut_checked(n).ok_or(outside)?;
                these.copy_from_slice(bytes.ok_or(outside)?);
                n
            };
            if n == 0 {
                return Err(outside.into());
            }
            rest = rest.split_at_mut_checked(n).ok_or(outside)?.1;
            from = from.saturating_add(n);
        }
        Ok(())
    }

    /// Fills `buf` with the header at `at`, noted to be compared with its piece.
    fn header(&self, at: usize, buf: &mut [u8]) -> Result<(), String> {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let within = |last: &(usize, Vec<u8>), buf: &mut [u8]| {
            let from = at.checked_sub(last.0);
            let bytes = from.and_then(|f| last.1.get(f..f.checked_add(buf.len())?));
            bytes.map(|b| buf.copy_from_slice(b)).is_some()
        };
        if !within(&last, buf) {
            let from = at / AROUND * AROUND;
            let to = at.saturating_add(AROUND).min(self.part.size);
            let mut bytes = vec![0; to.saturating_sub(from)];
            self.fill(from, &mut bytes)?;
            *last = (from, bytes);
            if !within(&last, buf) {
                return Err("a read outside its pieces".into());
            }
        }
        let mut headers = self.part.headers.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(headers) = &mut *headers {
            headers.push((at, buf.to_vec()));
            return Ok(());
        }
        drop(headers);
        self.checked(at, buf)
    }
}

impl PartReader for Reader<'_> {
    fn read(&self, at: usize, buf: &mut [u8]) -> Result<(), Error> {
        let end = at.checked_add(buf.len()).filter(|&e| e <= self.part.size);
        end.ok_or(Error::Internal("a read outside the part"))?;
        self.part.asked.fetch_add(1, Ordering::Relaxed);
        let read = match buf.len() <= HEADER {
            true => self.header(at, buf),
            false => self.checked(at, buf),
        };
        self.part.asked.fetch_sub(1, Ordering::Relaxed);
        read.map_err(Error::Read)
    }
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::tempdir::TempDir;
    use bicraft_opc::{Package, ReadLimits};

    fn random(x: &mut u64) -> usize {
        *x = x
            .wrapping_mul(0x5851_F42D_4C95_7F2D)
            .wrapping_add(0x14057B7EF767814F);
        (*x >> 33) as usize
    }

    /// A package of a part of `n` bytes, and the part left in its file.
    fn left(path: &std::path::Path, n: usize) -> (Vec<u8>, Part) {
        let mut x = n as u64;
        let bytes: Vec<u8> = (0..n).map(|_| random(&mut x) as u8).collect();
        let mut package = Package::default();
        package.put("Version", b"1.28".to_vec(), true);
        package.put("DataModel", bytes.clone(), true);
        std::fs::write(path, package.to_bytes().unwrap()).unwrap();
        let open = Package::open_deferring_large(path, &ReadLimits::default(), "datamodel", 1).unwrap();
        (bytes, open.get("DataModel").unwrap().clone())
    }

    fn read(file: &FilePart, r: std::ops::Range<usize>) -> Result<Vec<u8>, Error> {
        let mut buf = vec![0; r.len()];
        file.reader()?.read(r.start, &mut buf).map(|()| buf)
    }

    #[test]
    fn reads_are_the_parts_bytes() {
        let dir = TempDir::new("part-reads");
        let path = dir.join("p.pbix");
        let (bytes, part) = left(&path, 3 * CHECKED_AT_ONCE * PIECE + 12_345);
        let file = FilePart::open(&part).unwrap();
        let mut x = 9u64;
        for round in 0..300 {
            let from = random(&mut x) % (bytes.len() + 1);
            let most = [40, PIECE, 5 * PIECE][round % 3];
            let to = (from + random(&mut x) % most).min(bytes.len());
            assert!(read(&file, from..to).unwrap() == bytes[from..to], "{from}..{to}");
            if round % 50 == 20 {
                file.settled().unwrap();
            }
        }
        // the headers one after the other of one reader
        let reader = file.reader().unwrap();
        for at in (0..bytes.len() - 32).step_by(9_001) {
            let mut head = [0; 32];
            reader.read(at, &mut head).unwrap();
            assert_eq!(head, bytes[at..at + 32]);
        }
        assert!(read(&file, bytes.len()..bytes.len() + 1).is_err());
        assert!(
            FilePart::open(&Part::new("DataModel", bytes, true)).is_none(),
            "in memory"
        );
    }

    /// Bytes changed in place, the file's size and time as they were: what was read of them before
    /// the whole was checked, or is read after, is an error.
    #[test]
    fn a_change_that_keeps_size_and_time_is_an_error() {
        let dir = TempDir::new("part-changed");
        let path = dir.join("p.pbix");
        let (bytes, part) = left(&path, 10 * PIECE);
        let time = std::fs::metadata(&path).unwrap().modified().unwrap();
        let sound = std::fs::read(&path).unwrap();
        let place = usize::try_from(part.deferred.as_ref().unwrap().data_offset).unwrap();
        let write = |b: &[u8]| {
            std::fs::write(&path, b).unwrap();
            let f = std::fs::File::options().write(true).open(&path).unwrap();
            f.set_modified(time).unwrap();
        };
        let mut other = sound.clone();
        other[place + 5 * PIECE + 7] ^= 1;

        // changed after the check
        let file = FilePart::open(&part).unwrap();
        file.settled().unwrap();
        write(&other);
        assert!(
            read(&file, 0..5 * PIECE).unwrap() == bytes[..5 * PIECE],
            "not there"
        );
        assert!(read(&file, 5 * PIECE + 100..6 * PIECE).is_err());

        // read changed, before the check of the file put back as it was
        let file = FilePart::open(&part).unwrap();
        assert!(read(&file, 5 * PIECE..6 * PIECE).unwrap() != bytes[5 * PIECE..6 * PIECE]);
        write(&sound);
        assert!(file.settled().is_err());
        assert!(file.settled().is_err(), "still");

        // changed before the check
        write(&other);
        assert!(FilePart::open(&part).unwrap().settled().is_err());
    }

    /// A file saved again, its part elsewhere in it, is read there once the part says so; a part of
    /// other bytes is not taken.
    #[test]
    fn a_part_saved_elsewhere_is_read_there() {
        let dir = TempDir::new("part-moved");
        let path = dir.join("p.pbix");
        let (bytes, part) = left(&path, 3 * PIECE);
        let file = FilePart::open(&part).unwrap();
        file.settled().unwrap();
        let mut package = Package::default();
        package.put("Longer", vec![7; 999], true);
        package.put("DataModel", bytes.clone(), true);
        std::fs::write(&path, package.to_bytes().unwrap()).unwrap();
        assert!(read(&file, 0..9).is_err(), "changed, as far as is known");
        let open = Package::open_deferring_large(&path, &ReadLimits::default(), "DataModel", 1).unwrap();
        file.rebind(open.get("DataModel").unwrap());
        assert!(read(&file, 5..3 * PIECE).unwrap() == bytes[5..]);
        let (_, other) = left(&dir.join("other.pbix"), 3 * PIECE + 1);
        file.rebind(&other);
        assert!(read(&file, 5..99).unwrap() == bytes[5..99]);
    }
}
