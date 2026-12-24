//! The compressed `DataModel` of a store left in its package file (G263): what a query needs is
//! read there when it needs it, by [`bicraft_xpress9::RangedDataModel`].
//! Role: read xpress9 (incremental)
//!
//! The part's CRC-32 is not taken before the first answer starts, but beside it: a thread reads the
//! part from the moment it is opened, taking the CRC of each piece of [`PIECE`] bytes and of the
//! whole, and no value leaves the store before the whole was found right ([`FilePart::settled`]).
//! Every read takes the CRC of its pieces too: those read before the thread was done are compared
//! when it is, the later ones at once. So a file that changes while it is open gives an error, even
//! when its size and time are the same, never other values.

use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};

use bicraft_opc::{Deferred, Part, ReadAt};
use bicraft_xpress9::{Error, PartReader, PartSource};

/// Bytes whose CRC-32 is taken together.
const PIECE: usize = 64 << 10;

/// Bytes the checking thread reads at once.
const CHECKED_AT_ONCE: usize = 16 * PIECE;

/// A part stored as it is in a package file.
#[derive(Debug, Clone)]
pub(super) struct FilePart(Arc<Inner>);

#[derive(Debug)]
struct Inner {
    /// Where the part is: another place in another file, of the same bytes, after a save.
    at: RwLock<Deferred>,
    size: usize,
    /// The CRC-32 of each piece once the whole part was read and its own CRC-32 found right, or
    /// what is wrong.
    pieces: OnceLock<Result<Vec<u32>, String>>,
    /// The pieces read before that, with the CRC-32 they had.
    unchecked: Mutex<Vec<(usize, u32)>>,
}

impl FilePart {
    /// `part` left in its file; `None` for a part in memory or a deflated one. Its check starts.
    pub fn open(part: &Part) -> Option<FilePart> {
        let at = part.deferred.as_ref().filter(|_| part.stored)?;
        if at.size != at.compressed_size {
            return None;
        }
        let file = FilePart(Arc::new(Inner {
            size: usize::try_from(at.size).ok()?,
            at: RwLock::new(at.clone()),
            pieces: OnceLock::new(),
            unchecked: Mutex::new(Vec::new()),
        }));
        let (job, at) = (Arc::clone(&file.0), at.clone());
        let check = move || {
            let _ = job.pieces.set(piece_crcs(&at, job.size));
        };
        // (no thread to be had: checked when a value is asked for)
        let _ = std::thread::Builder::new()
            .name("bicraft-part-check".into())
            .spawn(check);
        Some(file)
    }

    /// The part is now where `part`, of the same bytes, says: the file was saved.
    pub fn rebind(&self, part: &Part) {
        let Some(now) = &part.deferred else { return };
        let mut at = self.0.at.write().unwrap_or_else(PoisonError::into_inner);
        if !Arc::ptr_eq(&at.source, &now.source) && *at == *now {
            *at = now.clone();
        }
    }

    /// Waits until the whole part was checked; an error when it, or a piece read so far, is not the
    /// one the package was opened with.
    pub fn settled(&self) -> Result<(), String> {
        let pieces = self.0.pieces()?;
        let read = std::mem::take(&mut *self.0.unchecked.lock().unwrap_or_else(PoisonError::into_inner));
        match read.iter().all(|(i, crc)| pieces.get(*i) == Some(crc)) {
            true => Ok(()),
            false => {
                // (what was decoded from it stays wrong)
                *self.0.unchecked.lock().unwrap_or_else(PoisonError::into_inner) = read;
                Err(changed())
            }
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

    fn pieces(&self) -> Result<&Vec<u32>, String> {
        self.pieces
            .get_or_init(|| piece_crcs(&self.place(), self.size))
            .as_ref()
            .map_err(Clone::clone)
    }
}

/// The CRC-32 of each piece of the part at `at`, its own checked.
fn piece_crcs(at: &Deferred, size: usize) -> Result<Vec<u32>, String> {
    let file = open(at)?;
    let mut buf = vec![0u8; CHECKED_AT_ONCE.min(size)];
    let mut whole = crc32fast::Hasher::new();
    let mut pieces = Vec::with_capacity(size.div_ceil(PIECE));
    let mut done = 0usize;
    while done < size {
        let n = (size - done).min(CHECKED_AT_ONCE);
        let some = buf.get_mut(..n).ok_or("a piece outside the part")?;
        let offset = at.data_offset.saturating_add(done as u64);
        file.read_exact_at(offset, some).map_err(|e| e.to_string())?;
        for piece in some.chunks(PIECE) {
            let mut h = crc32fast::Hasher::new();
            h.update(piece);
            whole.combine(&h);
            pieces.push(h.finalize());
        }
        done += n;
    }
    if whole.finalize() != at.crc32 {
        return Err("part `DataModel`: CRC-32 mismatch: the file is damaged".into());
    }
    Ok(pieces)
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
        let at = self.0.place();
        Ok(Box::new(Reader {
            part: &self.0,
            file: open(&at).map_err(Error::Read)?,
            offset: at.data_offset,
            last: Mutex::new(None),
        }))
    }
}

/// The file open for a few reads.
struct Reader<'p> {
    part: &'p Inner,
    file: Box<dyn ReadAt>,
    /// Of the part in the file.
    offset: u64,
    /// The piece read last, for the headers one after the other in it.
    last: Mutex<Option<(usize, Vec<u8>)>>,
}

impl Reader<'_> {
    /// The bytes of the pieces from `first` to before `end`, each compared or noted.
    fn pieces(&self, first: usize, end: usize) -> Result<Vec<u8>, String> {
        let from = first.saturating_mul(PIECE);
        let to = end.saturating_mul(PIECE).min(self.part.size);
        let mut bytes = vec![0u8; to.saturating_sub(from)];
        let offset = self.offset.saturating_add(from as u64);
        self.file
            .read_exact_at(offset, &mut bytes)
            .map_err(|e| e.to_string())?;
        let crcs = (first..).zip(bytes.chunks(PIECE).map(crc32fast::hash));
        match self.part.pieces.get() {
            Some(Ok(right)) => {
                if !crcs.into_iter().all(|(i, crc)| right.get(i) == Some(&crc)) {
                    return Err(changed());
                }
            }
            Some(Err(e)) => return Err(e.clone()),
            None => self
                .part
                .unchecked
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend(crcs),
        }
        Ok(bytes)
    }
}

impl PartReader for Reader<'_> {
    fn read(&self, at: usize, buf: &mut [u8]) -> Result<(), Error> {
        let end = at.checked_add(buf.len()).filter(|&e| e <= self.part.size);
        let end = end.ok_or(Error::Internal("a read outside the part"))?;
        if buf.is_empty() {
            return Ok(());
        }
        let first = at / PIECE;
        let last = end.div_ceil(PIECE);
        let copy = |bytes: &[u8], buf: &mut [u8]| {
            let from = at - first * PIECE;
            let bytes = bytes.get(from..from + buf.len());
            buf.copy_from_slice(bytes.ok_or(Error::Internal("a read outside its pieces"))?);
            Ok(())
        };
        if last - first > 1 {
            return copy(&self.pieces(first, last).map_err(Error::Read)?, buf);
        }
        let mut kept = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        match &*kept {
            Some((i, bytes)) if *i == first => copy(bytes, buf),
            _ => {
                let bytes = self.pieces(first, last).map_err(Error::Read)?;
                let copied = copy(&bytes, buf);
                *kept = Some((first, bytes));
                copied
            }
        }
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
        let (bytes, part) = left(&path, 3 * CHECKED_AT_ONCE + 12_345);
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
        let file = FilePart(Arc::new(Inner {
            at: RwLock::new(part.deferred.clone().unwrap()),
            size: bytes.len(),
            pieces: OnceLock::new(),
            unchecked: Mutex::new(Vec::new()),
        }));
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
