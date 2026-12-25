//! Safe extraction of an uploaded ZIP archive (a zipped PBIP project, `bicraft-cli serve`).
//!
//! The archive is hostile. [`for_each_entry`] walks its entries and hands each plain file's
//! decompressed bytes to the caller as a stream, never as a whole buffer, after these checks:
//!
//! - at most [`ZipLimits::max_entries`] entries, and a central directory of at most 512 bytes per
//!   allowed entry (plus 1 MiB to find its end records), refused while it is read: the zip crate
//!   holds the whole directory in memory before the entries can be counted, and reserves room
//!   for the count a zip64 end record declares, so that count is checked before it opens;
//! - only plain files and folders: symbolic links and every other special entry (devices, FIFOs,
//!   sockets, by their Unix mode) are refused, and so are encrypted entries;
//! - names: relative, no `..`, no root or drive, no control character, no empty component (the zip crate's
//!   `enclosed_name` plus our own component check); two entries whose names differ only in
//!   ASCII case are refused (they would collide on Windows and macOS);
//! - sizes are counted on the bytes actually decompressed, never trusted from the headers: each
//!   entry at most [`ZipLimits::max_entry_bytes`], all of them at most
//!   [`ZipLimits::max_total_bytes`], and an entry past 1 MiB may not expand more than
//!   [`ZipLimits::max_ratio`] times its compressed size (ZIP bombs stop early);
//! - CRC-32 mismatches fail (the zip crate checks them at the end of each entry).
//!
//! Where the bytes go is the caller's business: `bicraft-cli serve` resolves every name with the
//! engine's workspace sandbox and writes plain files only (never links).

use std::collections::{BTreeMap, HashSet};
use std::io::{self, Read, Seek};

use zip::ZipArchive;

/// Caps of one extraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZipLimits {
    pub max_entries: usize,
    /// Largest decompressed entry.
    pub max_entry_bytes: u64,
    /// Largest sum of decompressed entries.
    pub max_total_bytes: u64,
    /// Largest expansion (decompressed / compressed) of an entry past 1 MiB.
    pub max_ratio: u64,
}

impl Default for ZipLimits {
    /// 50 000 entries, 4 GiB per entry, 8 GiB in total, ratio 1000.
    fn default() -> Self {
        Self {
            max_entries: 50_000,
            max_entry_bytes: 4 * 1024 * 1024 * 1024,
            max_total_bytes: 8 * 1024 * 1024 * 1024,
            max_ratio: 1000,
        }
    }
}

/// Entries smaller than this are not ratio-checked (tiny files compress very well).
const RATIO_FLOOR: u64 = 1024 * 1024;

/// One entry handed to the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The entry's name: `/`-separated, relative, without a trailing `/`.
    pub name: String,
    pub is_dir: bool,
}

/// What an extraction did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Extracted {
    pub files: usize,
    pub dirs: usize,
    pub bytes: u64,
}

/// Why an archive was refused.
#[derive(Debug)]
pub enum ExtractError {
    /// Not a ZIP archive, or a damaged one.
    Invalid(String),
    /// A rule of the module docs (the message says which).
    Refused(String),
    /// A cap: entries, bytes or expansion ratio.
    TooLarge(String),
    /// The caller's sink failed.
    Sink(String),
}

impl std::fmt::Display for ExtractError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(m) => write!(f, "not a valid ZIP archive: {m}"),
            Self::Refused(m) | Self::TooLarge(m) | Self::Sink(m) => f.write_str(m),
        }
    }
}

/// File-type bits of a Unix mode.
const S_IFMT: u32 = 0o170000;
const S_IFREG: u32 = 0o100000;
const S_IFDIR: u32 = 0o040000;

/// Counts the bytes read from an entry and fails as soon as a cap is passed.
struct Counted<'a, R> {
    inner: R,
    read: u64,
    cap: u64,
    compressed: u64,
    ratio: u64,
    tripped: &'a mut Option<String>,
    name: &'a str,
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read = self.read.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
        let why = if self.read > self.cap {
            Some(format!(
                "`{}` decompresses past the {}-byte limit",
                self.name, self.cap
            ))
        } else if self.read > RATIO_FLOOR && self.read / self.compressed.max(1) > self.ratio {
            Some(format!(
                "`{}` expands more than {} times (a ZIP bomb?)",
                self.name, self.ratio
            ))
        } else {
            None
        };
        if let Some(why) = why {
            *self.tripped = Some(why.clone());
            return Err(io::Error::new(io::ErrorKind::InvalidData, why));
        }
        Ok(n)
    }
}

/// Bytes the archive's central directory may take, per allowed entry, while the archive is
/// opened (a project file's directory record is ~100–200 bytes), plus [`DIRECTORY_SEARCH`] for
/// finding the end records (a comment can be 64 KiB).
const DIRECTORY_BYTES_PER_ENTRY: u64 = 512;
const DIRECTORY_SEARCH: u64 = 1 << 20;

/// While the archive is opened, the zip crate keeps what it reads of the central directory in
/// memory, before the entry count can be checked; this reader fails past `budget` bytes, until
/// the budget is lifted (`u64::MAX`) for the entries' streams.
struct Budgeted<R> {
    inner: R,
    left: std::sync::Arc<std::sync::atomic::AtomicU64>,
    tripped: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl<R: Read> Read for Budgeted<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        use std::sync::atomic::Ordering;
        let left = self.left.load(Ordering::SeqCst);
        if left == u64::MAX {
            return self.inner.read(buf);
        }
        let want = usize::try_from(left).unwrap_or(usize::MAX).min(buf.len());
        if want == 0 && !buf.is_empty() {
            self.tripped.store(true, Ordering::SeqCst);
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the archive's directory is too large",
            ));
        }
        let n = self.inner.read(buf.get_mut(..want).unwrap_or_default())?;
        self.left.store(
            left.saturating_sub(u64::try_from(n).unwrap_or(u64::MAX)),
            Ordering::SeqCst,
        );
        Ok(n)
    }
}

impl<R: Seek> Seek for Budgeted<R> {
    fn seek(&mut self, pos: io::SeekFrom) -> io::Result<u64> {
        self.inner.seek(pos)
    }
}

/// The little-endian `u64` at `at`, if `b` holds it.
fn le64(b: &[u8], at: usize) -> Option<u64> {
    let bytes = b.get(at..at.checked_add(8)?)?;
    Some(u64::from_le_bytes(bytes.try_into().ok()?))
}

/// Reads `len` bytes at `start`.
fn read_at<R: Read + Seek>(reader: &mut R, start: u64, len: u64) -> io::Result<Vec<u8>> {
    reader.seek(io::SeekFrom::Start(start))?;
    let mut buf = Vec::new();
    reader.by_ref().take(len).read_to_end(&mut buf)?;
    Ok(buf)
}

/// The largest entry count declared by a zip64 end record the zip crate could pick: for each
/// end-of-directory record of the archive's last 64 KiB with a zip64 locator just before it, each
/// zip64 record between the locator's offset and the locator that ends at the locator. The crate
/// reserves memory for that count before it reads an entry (bounded only by the file's size);
/// a zip32 count is at most 65 535 and needs no check. Leaves the reader at the start.
fn declared_zip64_entries<R: Read + Seek>(reader: &mut R) -> io::Result<u64> {
    const EOCD: &[u8] = b"PK\x05\x06";
    const LOCATOR: &[u8] = b"PK\x06\x07";
    const EOCD64: &[u8] = b"PK\x06\x06";
    /// Bytes of a zip64 end record up to its entry counts (they are at +24 and +32).
    const COUNTS_END: usize = 40;
    const CHUNK: u64 = 1 << 20;
    let len = reader.seek(io::SeekFrom::End(0))?;
    let tail_start = len.saturating_sub(22 + 0xffff + 20);
    let tail = read_at(reader, tail_start, len - tail_start)?;
    // each locator's place, and the offset it gives; the tail has room for thousands, so the
    // archive is read once for all of them
    let mut locators: BTreeMap<u64, u64> = BTreeMap::new();
    for e in 20..tail.len() {
        if tail.get(e..e + 4) != Some(EOCD) || tail.get(e - 20..e - 16) != Some(LOCATOR) {
            continue;
        }
        let Some(offset) = le64(&tail, e - 20 + 8) else {
            continue;
        };
        let locator = tail_start.saturating_add(u64::try_from(e - 20).unwrap_or(u64::MAX));
        locators.insert(locator, offset);
    }
    let mut most = 0u64;
    let last = locators.keys().next_back().copied().unwrap_or(0);
    let mut start = locators.values().min().copied().unwrap_or(0);
    while start < last {
        let end = start.saturating_add(CHUNK).min(last);
        let chunk = read_at(
            reader,
            start,
            end.saturating_add(COUNTS_END as u64).min(last) - start,
        )?;
        let candidates = usize::try_from(end - start)
            .unwrap_or(usize::MAX)
            .min(chunk.len());
        for i in 0..candidates {
            if chunk.get(i..i + 4) != Some(EOCD64) {
                continue;
            }
            let at = start.saturating_add(u64::try_from(i).unwrap_or(u64::MAX));
            let ends_at_locator = le64(&chunk, i + 4)
                .and_then(|size| size.checked_add(12)?.checked_add(at))
                .and_then(|end| locators.get(&end))
                .is_some_and(|offset| *offset <= at);
            if ends_at_locator {
                for field in [i + 24, i + 32] {
                    most = most.max(le64(&chunk, field).unwrap_or(0));
                }
            }
        }
        start = end;
    }
    reader.seek(io::SeekFrom::Start(0))?;
    Ok(most)
}

/// Checks an entry name (see the module docs); returns it without a trailing `/`.
fn clean_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.strip_suffix('/').unwrap_or(raw);
    let bad = || format!("entry name `{}` is not a plain relative path", raw.escape_debug());
    if trimmed.is_empty()
        || trimmed.contains(char::is_control)
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
    {
        return Err(bad());
    }
    for part in trimmed.split(['/', '\\']) {
        if part.is_empty() || part == "." || part == ".." || part.contains(':') {
            return Err(bad());
        }
    }
    Ok(trimmed.to_string())
}

/// Walks the archive's entries under `limits` (module docs) and calls `sink` for each folder and
/// plain file, in archive order, with a stream of its decompressed bytes (empty for a folder).
/// The sink must read the stream to its end; an error from it stops the walk.
pub fn for_each_entry<R, F>(reader: R, limits: &ZipLimits, mut sink: F) -> Result<Extracted, ExtractError>
where
    R: Read + Seek,
    F: FnMut(&Entry, &mut dyn Read) -> Result<(), String>,
{
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    let mut reader = reader;
    let declared = declared_zip64_entries(&mut reader).map_err(|e| ExtractError::Invalid(e.to_string()))?;
    if declared > u64::try_from(limits.max_entries).unwrap_or(u64::MAX) {
        return Err(ExtractError::TooLarge(format!(
            "the archive declares {declared} entries, more than the {} allowed",
            limits.max_entries
        )));
    }
    let budget = u64::try_from(limits.max_entries)
        .unwrap_or(u64::MAX)
        .saturating_mul(DIRECTORY_BYTES_PER_ENTRY)
        .saturating_add(DIRECTORY_SEARCH)
        .min(u64::MAX - 1);
    let left = std::sync::Arc::new(AtomicU64::new(budget));
    let tripped = std::sync::Arc::new(AtomicBool::new(false));
    let reader = Budgeted {
        inner: reader,
        left: std::sync::Arc::clone(&left),
        tripped: std::sync::Arc::clone(&tripped),
    };
    let mut archive = ZipArchive::new(reader).map_err(|e| {
        if tripped.load(Ordering::SeqCst) {
            ExtractError::TooLarge(format!(
                "the archive's directory is larger than {budget} bytes (for at most {} entries)",
                limits.max_entries
            ))
        } else {
            ExtractError::Invalid(crate::zip_words(&e))
        }
    })?;
    // the directory is read: the entries stream without a budget (their own caps apply)
    left.store(u64::MAX, Ordering::SeqCst);
    let count = archive.len();
    if count > limits.max_entries {
        return Err(ExtractError::TooLarge(format!(
            "the archive holds {count} entries, more than the {} allowed",
            limits.max_entries
        )));
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Extracted::default();
    for i in 0..count {
        // metadata first, without decompressing (an encrypted entry is refused, not an error)
        let (name, is_dir, compressed) = {
            let f = archive
                .by_index_raw(i)
                .map_err(|e| ExtractError::Invalid(e.to_string()))?;
            let fname = f.name().map_err(|e| ExtractError::Invalid(e.to_string()))?;
            if f.encrypted() {
                return Err(ExtractError::Refused(format!(
                    "`{}` is encrypted",
                    fname.escape_debug()
                )));
            }
            let special = f.is_symlink()
                || f.unix_mode().is_some_and(|mode| {
                    let kind = mode & S_IFMT;
                    kind != 0 && kind != S_IFREG && kind != S_IFDIR
                });
            {
                if special {
                    return Err(ExtractError::Refused(format!(
                        "`{}` is a symbolic link or a special file: only plain files and folders \
                         are extracted",
                        fname.escape_debug()
                    )));
                }
            }
            if f.enclosed_name().is_none() {
                return Err(ExtractError::Refused(format!(
                    "entry name `{}` leaves the destination",
                    fname.escape_debug()
                )));
            }
            let name = clean_name(&fname).map_err(ExtractError::Refused)?;
            (name, f.is_dir(), f.compressed_size())
        };
        if !seen.insert(name.to_ascii_lowercase()) {
            return Err(ExtractError::Refused(format!(
                "`{}` appears twice (names are compared ignoring ASCII case)",
                name.escape_debug()
            )));
        }
        let entry = Entry {
            name: name.clone(),
            is_dir,
        };
        if is_dir {
            sink(&entry, &mut io::empty()).map_err(ExtractError::Sink)?;
            out.dirs = out.dirs.saturating_add(1);
            continue;
        }
        let file = archive
            .by_index(i)
            .map_err(|e| ExtractError::Invalid(e.to_string()))?;
        let remaining = limits.max_total_bytes.saturating_sub(out.bytes);
        let mut tripped = None;
        let mut counted = Counted {
            inner: file,
            read: 0,
            cap: limits.max_entry_bytes.min(remaining),
            compressed,
            ratio: limits.max_ratio,
            tripped: &mut tripped,
            name: &name,
        };
        let result = sink(&entry, &mut counted);
        let read = counted.read;
        drop(counted);
        if let Some(why) = tripped {
            return Err(ExtractError::TooLarge(why));
        }
        result.map_err(ExtractError::Sink)?;
        out.bytes = out.bytes.saturating_add(read);
        out.files = out.files.saturating_add(1);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in entries {
            if name.ends_with('/') {
                w.add_directory(*name, SimpleFileOptions::default()).unwrap();
            } else {
                w.start_file(*name, SimpleFileOptions::default()).unwrap();
                w.write_all(data).unwrap();
            }
        }
        w.finish().unwrap().into_inner()
    }

    fn walk(bytes: &[u8], limits: &ZipLimits) -> Result<Vec<(String, Vec<u8>)>, ExtractError> {
        let mut got = Vec::new();
        for_each_entry(Cursor::new(bytes), limits, |e, r| {
            let mut data = Vec::new();
            r.read_to_end(&mut data).map_err(|e| e.to_string())?;
            got.push((e.name.clone(), data));
            Ok(())
        })?;
        Ok(got)
    }

    #[test]
    fn plain_files_and_folders_stream_through() {
        let z = zip_of(&[("p/", b""), ("p/a.json", b"{}"), ("p/b/c.tmdl", b"table x")]);
        let got = walk(&z, &ZipLimits::default()).unwrap();
        assert_eq!(got.len(), 3);
        assert_eq!(got[1], ("p/a.json".into(), b"{}".to_vec()));
        assert_eq!(got[0].0, "p");
    }

    #[test]
    fn hostile_names_are_refused() {
        for name in [
            "../x",
            "a/../../x",
            "/etc/x",
            "a//b",
            "./a",
            "c:/x",
            "a\\..\\b",
            "a/b:c",
            "a\nb",
            "a\r\nSet-Cookie: x=1",
            "a\u{1b}[2J",
            "a\u{85}b",
        ] {
            let z = zip_of(&[(name, b"x")]);
            let e = walk(&z, &ZipLimits::default());
            assert!(matches!(e, Err(ExtractError::Refused(_))), "{name}: {e:?}");
        }
        let z = zip_of(&[("A.txt", b"1"), ("a.TXT", b"2")]);
        assert!(matches!(
            walk(&z, &ZipLimits::default()),
            Err(ExtractError::Refused(_))
        ));
    }

    #[test]
    fn symlink_entries_are_refused() {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        w.add_symlink("link", "/etc/passwd", SimpleFileOptions::default())
            .unwrap();
        let z = w.finish().unwrap().into_inner();
        let e = walk(&z, &ZipLimits::default()).unwrap_err();
        assert!(e.to_string().contains("symbolic link"), "{e}");
    }

    #[test]
    fn caps_count_real_bytes() {
        let big = vec![0u8; 3 * 1024 * 1024];
        let z = zip_of(&[("zeros.bin", &big)]);
        // ratio: 3 MiB of zeros deflate to a few KiB
        let e = walk(&z, &ZipLimits::default()).unwrap_err();
        assert!(e.to_string().contains("expands"), "{e}");
        let loose = ZipLimits {
            max_ratio: u64::MAX,
            ..ZipLimits::default()
        };
        assert_eq!(walk(&z, &loose).unwrap()[0].1.len(), big.len());
        let small = ZipLimits {
            max_entry_bytes: 1000,
            ..loose
        };
        assert!(walk(&z, &small).unwrap_err().to_string().contains("limit"));
        let total = ZipLimits {
            max_total_bytes: 5,
            ..loose
        };
        let z2 = zip_of(&[("a", b"123"), ("b", b"456")]);
        assert!(walk(&z2, &total).unwrap_err().to_string().contains("limit"));
        let few = ZipLimits {
            max_entries: 1,
            ..loose
        };
        assert!(walk(&z2, &few).unwrap_err().to_string().contains("entries"));
    }

    #[test]
    fn a_huge_directory_is_refused_before_it_is_read_whole() {
        // within the entry cap, but names so long that the directory alone is megabytes: the zip
        // crate would hold all of it in memory before any entry is checked (folders of 200
        // characters, a name every platform takes)
        let folders = vec!["x".repeat(200); 299].join("/");
        let long: Vec<String> = (0..20).map(|i| format!("{i}/{folders}")).collect();
        let entries: Vec<(&str, &[u8])> = long.iter().map(|n| (n.as_str(), &b"1"[..])).collect();
        let z = zip_of(&entries);
        let limits = ZipLimits {
            max_entries: 30,
            ..ZipLimits::default()
        };
        let e = walk(&z, &limits).unwrap_err();
        assert!(matches!(e, ExtractError::TooLarge(_)), "{e:?}");
        assert!(e.to_string().contains("directory"), "{e}");
        // the same names fit when the cap allows that many entries' worth of directory
        let roomy = ZipLimits {
            max_entries: 30_000,
            ..ZipLimits::default()
        };
        assert_eq!(walk(&z, &roomy).unwrap().len(), 20);
    }

    /// Junk, then a zip64 directory end declaring `count` entries of a directory that starts
    /// with one real header record, its locator and the classic end record.
    fn zip64_declaring(count: u64) -> Vec<u8> {
        let mut z = vec![0u8; 64];
        let cd = z.len() as u64;
        z.extend_from_slice(b"PK\x01\x02");
        z.resize(z.len() + 42 + 46 * count as usize, 0);
        let eocd64 = z.len() as u64;
        z.extend_from_slice(b"PK\x06\x06");
        z.extend_from_slice(&44u64.to_le_bytes());
        z.extend_from_slice(&[45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        z.extend_from_slice(&count.to_le_bytes());
        z.extend_from_slice(&count.to_le_bytes());
        z.extend_from_slice(&(eocd64 - cd).to_le_bytes());
        z.extend_from_slice(&cd.to_le_bytes());
        z.extend_from_slice(b"PK\x06\x07");
        z.extend_from_slice(&0u32.to_le_bytes());
        z.extend_from_slice(&eocd64.to_le_bytes());
        z.extend_from_slice(&1u32.to_le_bytes());
        z.extend_from_slice(b"PK\x05\x06");
        z.extend_from_slice(&[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
        z.extend_from_slice(&[0xff; 8]);
        z.extend_from_slice(&[0, 0]);
        z
    }

    #[test]
    fn a_declared_count_past_the_cap_is_refused_before_the_archive_is_opened() {
        // the zip crate reserves memory for every entry a zip64 end record declares (bounded
        // only by the file's size) before it reads one: the count is checked first
        let limits = ZipLimits {
            max_entries: 10,
            ..ZipLimits::default()
        };
        let e = walk(&zip64_declaring(100), &limits).unwrap_err();
        assert!(matches!(e, ExtractError::TooLarge(_)), "{e:?}");
        assert!(e.to_string().contains("declares 100 entries"), "{e}");
        // within the cap, the same damaged archive is merely invalid
        let e = walk(&zip64_declaring(5), &limits).unwrap_err();
        assert!(matches!(e, ExtractError::Invalid(_)), "{e:?}");
    }

    /// Counts the bytes read through it.
    struct Metered<R> {
        inner: R,
        read: u64,
    }

    impl<R: Read> Read for Metered<R> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.inner.read(buf)?;
            self.read += n as u64;
            Ok(n)
        }
    }

    impl<R: Seek> Seek for Metered<R> {
        fn seek(&mut self, pos: io::SeekFrom) -> io::Result<u64> {
            self.inner.seek(pos)
        }
    }

    #[test]
    fn an_archive_with_many_directory_ends_is_read_once_for_all() {
        // each pair names the start of the file: read again for each, a small upload would be
        // hours of reading
        let mut z = vec![0u8; 1 << 20];
        for _ in 0..1000 {
            z.extend_from_slice(b"PK\x06\x07");
            z.extend_from_slice(&[0; 16]);
            z.extend_from_slice(b"PK\x05\x06");
            z.extend_from_slice(&[0; 18]);
        }
        let len = z.len() as u64;
        let mut r = Metered {
            inner: Cursor::new(z),
            read: 0,
        };
        assert_eq!(declared_zip64_entries(&mut r).unwrap(), 0);
        assert!(r.read < 4 * len, "{} bytes read of {len}", r.read);
    }

    #[test]
    fn garbage_is_invalid_not_a_crash() {
        assert!(matches!(
            walk(b"not a zip at all", &ZipLimits::default()),
            Err(ExtractError::Invalid(_))
        ));
        let mut z = zip_of(&[("a.txt", b"hello world hello world")]);
        // flip bytes everywhere: never a panic
        for i in 0..z.len() {
            let mut m = z.clone();
            m[i] ^= 0xff;
            let _ = walk(&m, &ZipLimits::default());
        }
        z.truncate(z.len() / 2);
        assert!(walk(&z, &ZipLimits::default()).is_err());
    }
}
