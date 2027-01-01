//! The compressed `DataModel` of a store left in its package file (G263): what a query needs is
//! read there when it needs it, by [`bicraft_xpress9::RangedDataModel`].
//! Role: read xpress9 (incremental)
//!
//! Nothing in a block tells that its bytes are damaged: XPress9 checks its headers alone, and the package has one
//! CRC-32 for the whole part. Every read takes the CRC of the pieces of [`PIECE`] bytes it reads, a thread
//! takes that of the others, and all of them together must give the part's.
//!
//! - **No value comes from damaged bytes**: what an answer read was checked before it is given. By default it waits for
//!   that alone where the file allows it (`known,read` below), else for the check of the whole part
//!   ([`FilePart::answerable`]), which goes on beside it from the opening ([`FilePart::check`]); every thread that waits
//!   takes part in it. With `BICRAFT_CHECK_LATER=0` it waits for the whole part always.
//! - **With `BICRAFT_CHECK_LATER=1`** an answer reads the blocks it needs and waits for nothing else. The thread reads the others
//!   once nobody has asked for anything for [`QUIET`]. When the part is then found damaged, every question gets the
//!   error from there on, which says that the answers before it may be wrong.
//! - **With `read`** it waits for nothing else when every block it read said its own checksum
//!   ([`bicraft_xpress9::RangedDataModel::said_right`]), as the blocks BIcraft writes do, else for the whole check.
//! - **With `known`** it waits for nothing else when the file was checked whole before and has not
//!   changed since ([`Known`]): the pieces it reads must have the CRC they had then. `known,read` takes either.
//! - **What is written to a file** waits for the whole check, whatever the setting ([`FilePart::settled`]).
//! - **A file changed while it is open** gives an error, never other values: each read compares its size and time, a
//!   piece read again must have the CRC it had, and where only the system's own mark of the file changed
//!   ([`bicraft_opc::ArchiveSource::touched`]) the whole part is checked before the answer.
//!
//! A header is read alone, without its piece, and compared with it at the end.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock, Weak};
use std::time::{Duration, Instant};

use bicraft_opc::{Deferred, Part, ReadAt};
use bicraft_scan::pool::Once as _;
use bicraft_xpress9::{Error, PartReader, PartSource};

use super::known::{Found, Known};
use crate::kept_here::Home;

/// Bytes whose CRC-32 is taken together.
const PIECE: usize = 64 << 10;

/// Pieces a thread that checks reads at once: a disk gives one after the other half as fast by 1 MiB as by 4.
const CHECKED_AT_ONCE: usize = 64;

/// Threads that read what is to be checked beside the questions, and once an answer waits for it alone; and the pieces
/// left from which there are more than one.
const BESIDE: usize = 2;
const WAITING: usize = 4;
const SHARED_FROM: usize = 8 * CHECKED_AT_ONCE;

/// What lets an answer be given before the whole part was checked (`BICRAFT_CHECK_LATER`, [`BY_DEFAULT`] when it says nothing).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Later {
    /// `1`: whatever it read.
    always: bool,
    /// `known`: the file was checked before.
    known: bool,
    /// `read`: the blocks it read say that they are right.
    read: bool,
}

/// The maintainers' choice of 2026-12-28 (G951): sooner, and never from bytes that were not checked.
const BY_DEFAULT: &str = "known,read";

#[cfg(test)]
thread_local! {
    /// Tests: what `BICRAFT_CHECK_LATER` says to this thread's sessions, which read the variable once per process.
    static SAID: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// Tests: `BICRAFT_CHECK_LATER` is `said` for the files this thread opens (`None`: what the process has).
#[cfg(test)]
pub(crate) fn set_check_later(said: Option<&'static str>) {
    SAID.with(|s| s.set(said));
}

impl Later {
    fn of(value: &str) -> Later {
        let named = |name: &str| value.split(',').any(|v| v.trim().eq_ignore_ascii_case(name));
        Later {
            always: value.trim() == "1",
            known: named("known"),
            read: named("read"),
        }
    }

    fn set() -> Later {
        #[cfg(test)]
        if let Some(said) = SAID.with(std::cell::Cell::get) {
            return Later::of(said);
        }
        static LATER: OnceLock<Later> = OnceLock::new();
        let said = || bicraft_env::var("BICRAFT_CHECK_LATER").ok();
        *LATER.once(|| Later::of(said().as_deref().unwrap_or(BY_DEFAULT)))
    }
}

/// How long the checking thread leaves the disk to a query's read before it looks again.
const AFTER: Duration = Duration::from_micros(50);

/// How long nobody asks for anything before the rest of a part is read to check it.
const QUIET: Duration = Duration::from_secs(2);

/// How long the check waits for such a pause: from then on it goes on beside the questions, half of the time.
const AT_THE_LATEST: Duration = Duration::from_secs(60);

/// Pieces a check that waits reads before it looks whether the store is still there.
const BURST: usize = 4 * CHECKED_AT_ONCE;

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
    later: Later,
    /// What an earlier check found, when the file has not changed since.
    known: Option<Found>,
    /// Where the chunks of the part are, once they were listed.
    heads: OnceLock<Vec<u8>>,
    /// Set when a piece read was not what it had found.
    other: OnceLock<()>,
    /// Where to keep what this one finds.
    record: Option<Known>,
    opened: Instant,
    /// Milliseconds from `opened` to the last question or read.
    last: AtomicU64,
}

impl FilePart {
    /// `part` left in its file; `None` for a part in memory or a deflated one. `home`: where it is kept that the file was
    /// checked; `None`: nothing of before is asked, nor kept.
    pub fn open(part: &Part, home: Option<&Home>) -> Option<FilePart> {
        Self::open_as(part, Later::set(), home)
    }

    fn open_as(part: &Part, later: Later, home: Option<&Home>) -> Option<FilePart> {
        let at = part.deferred.as_ref().filter(|_| part.stored)?;
        if at.size != at.compressed_size {
            return None;
        }
        let size = usize::try_from(at.size).ok()?;
        let record = home.filter(|_| later.known).and_then(|h| Known::of(at, h));
        let known = record.as_ref().and_then(|r| r.read(size.div_ceil(PIECE)));
        Some(FilePart(Arc::new(Inner {
            size,
            at: RwLock::new(at.clone()),
            pieces: (0..size.div_ceil(PIECE)).map(|_| OnceLock::new()).collect(),
            next: AtomicUsize::new(0),
            asked: AtomicUsize::new(0),
            whole: OnceLock::new(),
            headers: Mutex::new(Some(Vec::new())),
            later,
            known,
            heads: OnceLock::new(),
            other: OnceLock::new(),
            record,
            opened: Instant::now(),
            last: AtomicU64::new(0),
        })))
    }

    /// Starts the check answers wait for, or the one that waits until nobody asks for anything. `said_right`: as for
    /// [`FilePart::answerable`].
    pub fn check(&self, said_right: bool) {
        if !self.0.first(said_right) {
            return self.check_beside();
        }
        let part = Arc::downgrade(&self.0);
        // (no thread to be had: checked when the file is written)
        let _ = bicraft_env::threads::let_go(
            std::thread::Builder::new().name("bicraft-part-check".into()),
            move || check_when_quiet(&part, QUIET, AT_THE_LATEST),
        );
    }

    /// The chunks of the part were listed: kept with what the check finds.
    pub fn listed(&self, heads: &[u8]) {
        if self.0.record.is_some() && self.0.known.is_none() {
            let _ = self.0.heads.set(heads.to_vec());
        }
    }

    /// Somebody asks something: the check waits.
    pub fn asked(&self) {
        self.0.note_asked();
    }

    /// Whether what was read of the part may be given as an answer: the whole of it was checked. When answers do not wait
    /// for that, nothing says yet that it is damaged, or that the file changed: nothing is read to tell,
    /// unless the file may have changed without its size and time saying so. `said_right`: every block decoded had the
    /// checksum it says.
    pub fn answerable(&self, said_right: bool) -> Result<(), String> {
        if !self.0.first(said_right) {
            return self.settled();
        }
        self.0.note_asked();
        if self.0.other.get().is_some() {
            return Err(damaged());
        }
        match self.0.whole.get() {
            Some(done) => done.clone(),
            None if self.0.place().source.touched() => self.0.settle(false),
            None => Ok(()),
        }
    }

    /// What the check of the whole part found: whether it is right; `None` before it ends.
    pub fn found(&self) -> Option<bool> {
        if self.0.other.get().is_some() {
            return Some(false);
        }
        self.0.whole.get().map(Result::is_ok)
    }

    /// Starts the check on a thread of its own.
    pub fn check_beside(&self) {
        let job = Arc::clone(&self.0);
        let check = move || {
            let _ = job.settle(true);
            bicraft_env::timings::mark("part: checked");
        };
        // (no thread to be had: checked when a value is asked for)
        let _ = bicraft_env::threads::let_go(
            std::thread::Builder::new().name("bicraft-part-check".into()),
            check,
        );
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
        match FilePart::open(part, None) {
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

/// The thread of a check that waits ([`FilePart::check`]): ends when the part was checked, cannot be read, or is no longer used.
fn check_when_quiet(part: &Weak<Inner>, quiet: Duration, at_the_latest: Duration) {
    let (mut pause, mut failed) = (quiet, quiet);
    loop {
        std::thread::sleep(pause);
        let Some(part) = part.upgrade() else { return };
        if part.whole.get().is_some() || part.other.get().is_some() {
            return;
        }
        let late = part.opened.elapsed() >= at_the_latest;
        let left = quiet.saturating_sub(part.quiet_for());
        if !left.is_zero() && !late {
            pause = left;
            continue;
        }
        let begun = Instant::now();
        let read = part.read_some(quiet, late);
        pause = match read.and_then(|all| if all { part.end_later() } else { Ok(()) }) {
            Ok(()) if late => begun.elapsed(),
            Ok(()) => Duration::ZERO,
            // the file is being saved, or is another one, which the next read says: tried again later, each time
            // after a longer pause
            Err(_) => {
                failed = failed.saturating_mul(2);
                failed
            }
        };
    }
}

fn damaged() -> String {
    "part `DataModel`: a piece is not what it was when the file was checked: the file is damaged".to_string()
}

fn changed() -> String {
    "the file changed since it was opened; open it again".to_string()
}

impl Inner {
    fn place(&self) -> Deferred {
        self.at.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Whether answers go before the check.
    fn first(&self, said_right: bool) -> bool {
        self.later.always || self.known.is_some() || (self.later.read && said_right)
    }

    /// An error when piece `i`, of CRC-32 `crc`, is not what it was when the file was checked before: no answer is
    /// given from there on, and the next opening checks the file first.
    fn as_known(&self, i: usize, crc: u32) -> Result<(), String> {
        let before = self.known.as_ref().map(|k| k.pieces.get(i).copied());
        if before.is_none_or(|before| before == Some(crc)) {
            return Ok(());
        }
        if let Some(record) = &self.record {
            record.forget();
        }
        let _ = self.other.set(());
        Err(damaged())
    }

    /// Notes what the check of the whole part found, for the next opening.
    fn keep(&self, found: &Result<(), String>) {
        let Some(record) = &self.record else { return };
        match found {
            Err(_) => record.forget(),
            // (a file written meanwhile, its length and time put back, is not the one the record names)
            Ok(()) if self.known.is_none() && !self.place().source.touched() => {
                let heads = self.heads.get().map_or(&[][..], Vec::as_slice);
                let _ = record.write(self.pieces.iter().filter_map(|p| p.get().copied()), heads);
            }
            Ok(()) => {}
        }
    }

    fn note_asked(&self) {
        let now = u64::try_from(self.opened.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.last.fetch_max(now, Ordering::Relaxed);
    }

    /// How long ago somebody asked something.
    fn quiet_for(&self) -> Duration {
        let last = Duration::from_millis(self.last.load(Ordering::Relaxed));
        self.opened.elapsed().saturating_sub(last)
    }

    /// Reads some of the pieces nobody read, until somebody asks something (`late`: whether or not they do); whether
    /// there are none left.
    fn read_some(&self, quiet: Duration, late: bool) -> Result<bool, String> {
        let reader = self.open()?;
        let mut buf = Vec::new();
        for _ in 0..BURST / CHECKED_AT_ONCE {
            if self.quiet_for() < quiet && !late {
                return Ok(false);
            }
            let from = self.next.fetch_add(CHECKED_AT_ONCE, Ordering::Relaxed);
            if from >= self.pieces.len() {
                // (those another thread took, or that a read which failed left)
                drop(reader);
                return self.read_missing().map(|()| true);
            }
            self.read_unread(&reader, from..from.saturating_add(CHECKED_AT_ONCE), &mut buf)?;
        }
        Ok(false)
    }

    /// Says what the check found once every piece was read, answers having been given meanwhile. An error: the
    /// file cannot be read (a save is replacing it, say), which is not a finding.
    fn end_later(&self) -> Result<(), String> {
        let found = self.verify()?;
        let before = match self.later.always {
            true => "may be wrong",
            false => "did not read what is damaged",
        };
        let said = |e| format!("{e}; the answers given since it was opened {before}");
        self.whole.once(|| {
            self.keep(&found);
            found.map_err(said)
        });
        bicraft_env::timings::mark("part: checked");
        Ok(())
    }

    /// [`FilePart::settled`]; `behind`: by a thread that lets the queries' reads go first.
    fn settle(&self, behind: bool) -> Result<(), String> {
        if let Some(done) = self.whole.get() {
            return done.clone();
        }
        // every thread that waits takes some of the pieces; then those taken and not read yet
        let left = self
            .pieces
            .len()
            .saturating_sub(self.next.load(Ordering::Relaxed));
        let threads = match (left < SHARED_FROM, behind) {
            (true, _) => 1,
            (_, true) => BESIDE,
            (_, false) => WAITING,
        };
        let read = std::thread::scope(|scope| {
            for _ in 1..threads {
                // (what one of them does not read is read below, or its error found again)
                let help = || drop(self.read_left(behind));
                let _ = bicraft_env::threads::let_go_in(scope, std::thread::Builder::new(), help);
            }
            self.read_left(behind)
        });
        let read = read.and_then(|()| self.read_missing());
        self.whole
            .once(|| {
                let found = read.and_then(|()| self.verify().and_then(|found| found));
                self.keep(&found);
                found
            })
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

    /// Whether the pieces read together have the part's CRC-32, and the headers read alone are theirs. The outer
    /// error: the file could not be read to tell.
    fn verify(&self) -> Result<Result<(), String>, String> {
        let at = self.place();
        let mut whole = crc32fast::Hasher::new();
        for (i, crc) in self.pieces.iter().enumerate() {
            let crc = *crc.get().ok_or("a piece of the part was not read")?;
            let n = self.bytes_of(i, i.saturating_add(1)).len();
            whole.combine(&crc32fast::Hasher::new_with_initial_len(crc, n as u64));
        }
        if whole.finalize() != at.crc32 {
            return Ok(Err(
                "part `DataModel`: CRC-32 mismatch: the file is damaged".into()
            ));
        }
        let reader = self.open()?;
        let headers = self.headers.lock().unwrap_or_else(PoisonError::into_inner).take();
        let mut left = headers.iter().flatten();
        let same = loop {
            let Some((from, read)) = left.next() else {
                break Ok(true);
            };
            let mut now = vec![0; read.len()];
            match reader.checked(*from, &mut now) {
                Ok(()) if now == *read => {}
                Ok(()) => break Ok(false),
                Err(e) => break Err(e),
            }
        };
        if same.is_err() {
            // (compared another time; those read meanwhile were compared with their piece)
            *self.headers.lock().unwrap_or_else(PoisonError::into_inner) = headers;
        }
        same.map(|same| if same { Ok(()) } else { Err(changed()) })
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

    fn waits(&self) -> bool {
        true
    }

    fn heads(&self) -> Option<Vec<u8>> {
        let known = self.0.known.as_ref()?;
        (!known.heads.is_empty()).then(|| known.heads.clone())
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
        self.file.read_exact_at(offset, buf).map_err(|e| match e.kind() {
            // (it held the whole part when it was opened: another program is writing it)
            std::io::ErrorKind::UnexpectedEof => changed(),
            _ => e.to_string(),
        })
    }

    /// Fills `buf` with whole pieces from `first` on, each compared with what it was, or noted.
    /// (What the check of the whole part found is not said here but by [`FilePart::settled`]: a damaged file would open
    /// or not as the check happens to be done.)
    fn whole_pieces(&self, first: usize, buf: &mut [u8]) -> Result<(), String> {
        self.fill(first.saturating_mul(PIECE), buf)?;
        for (i, piece) in (first..).zip(buf.chunks(PIECE)) {
            let crc = crc32fast::hash(piece);
            let known = self.part.pieces.get(i).ok_or("a piece outside the part")?;
            if *known.once(|| crc) != crc {
                return Err(changed());
            }
            self.part.as_known(i, crc)?;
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
        self.part.note_asked();
        // (the headers are read when the file is opened, a few KiB each: the check goes on beside them)
        if buf.len() <= HEADER {
            return self.header(at, buf).map_err(Error::Read);
        }
        self.part.asked.fetch_add(1, Ordering::Relaxed);
        let read = self.checked(at, buf);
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

    /// `BICRAFT_CHECK_LATER=1`.
    const ALWAYS: Later = Later {
        always: true,
        known: false,
        read: false,
    };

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
        let file = FilePart::open(&part, None).unwrap();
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
            FilePart::open(&Part::new("DataModel", bytes, true), None).is_none(),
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
        let file = FilePart::open(&part, None).unwrap();
        file.settled().unwrap();
        write(&other);
        assert!(
            read(&file, 0..5 * PIECE).unwrap() == bytes[..5 * PIECE],
            "not there"
        );
        assert!(read(&file, 5 * PIECE + 100..6 * PIECE).is_err());

        // read changed, before the check of the file put back as it was
        let file = FilePart::open(&part, None).unwrap();
        assert!(read(&file, 5 * PIECE..6 * PIECE).unwrap() != bytes[5 * PIECE..6 * PIECE]);
        write(&sound);
        assert!(file.settled().is_err());
        assert!(file.settled().is_err(), "still");

        // changed before the check
        write(&other);
        assert!(FilePart::open(&part, None).unwrap().settled().is_err());
    }

    fn unread(file: &FilePart) -> usize {
        file.0.pieces.iter().filter(|p| p.get().is_none()).count()
    }

    /// An answer reads its own pieces; the others are read once nobody asks, and only then.
    #[test]
    fn an_answer_does_not_wait_for_the_whole_part() {
        let dir = TempDir::new("part-answer");
        let (_, part) = left(&dir.join("p.pbix"), 40 * PIECE);
        let file = FilePart::open_as(&part, ALWAYS, None).unwrap();
        read(&file, 3 * PIECE..5 * PIECE).unwrap();
        file.answerable(false).unwrap();
        assert_eq!(unread(&file), 38);
        // somebody just asked
        assert!(!file.0.read_some(Duration::from_secs(3600), false).unwrap());
        assert_eq!(unread(&file), 38);
        // they never stop: beside them
        while !file.0.read_some(Duration::from_secs(3600), true).unwrap() {}
        assert_eq!(unread(&file), 0);
        // the thread ends with the store, or with the check
        let file = FilePart::open_as(&part, ALWAYS, None).unwrap();
        check_when_quiet(&Arc::downgrade(&file.0), Duration::ZERO, AT_THE_LATEST);
        assert_eq!(file.0.whole.get(), Some(&Ok(())));
        file.answerable(false).unwrap();
        let gone = Arc::downgrade(&file.0);
        drop(file);
        check_when_quiet(&gone, Duration::ZERO, AT_THE_LATEST);
    }

    /// Damage where no answer read is said once the rest was read, and every answer after it is refused.
    #[test]
    fn damage_found_after_an_answer_is_said() {
        let dir = TempDir::new("part-damaged");
        let path = dir.join("p.pbix");
        let (bytes, part) = left(&path, 40 * PIECE);
        let place = usize::try_from(part.deferred.as_ref().unwrap().data_offset).unwrap();
        let mut damaged = std::fs::read(&path).unwrap();
        damaged[place + 30 * PIECE + 7] ^= 1;
        std::fs::write(&path, damaged).unwrap();
        let open = Package::open_deferring_large(&path, &ReadLimits::default(), "datamodel", 1).unwrap();
        let file = FilePart::open_as(open.get("DataModel").unwrap(), ALWAYS, None).unwrap();
        assert!(read(&file, 0..PIECE).unwrap() == bytes[..PIECE]);
        file.answerable(false).unwrap();
        check_when_quiet(&Arc::downgrade(&file.0), Duration::ZERO, AT_THE_LATEST);
        let said = file.answerable(false).unwrap_err();
        assert!(
            said.contains("damaged") && said.contains("may be wrong"),
            "{said}"
        );
        assert!(file.settled().is_err());
        // an answer that waits for the check
        let file = FilePart::open_as(open.get("DataModel").unwrap(), Later::default(), None).unwrap();
        read(&file, 0..PIECE).unwrap();
        assert!(file.answerable(false).unwrap_err().contains("CRC-32"));
    }

    /// `BICRAFT_CHECK_LATER=known`.
    const KNOWN: Later = Later {
        always: false,
        known: true,
        read: false,
    };

    /// A file checked before answers at once while it is the same, and what is damaged of it since is never given.
    #[test]
    fn a_file_checked_before_answers_at_once_and_never_wrong() {
        let dir = TempDir::new("part-known");
        let home = Home::in_folder(dir.join("kept"));
        let path = dir.join("p.pbix");
        let (bytes, part) = left(&path, 40 * PIECE);
        let first = |part: &Part| {
            let file = FilePart::open_as(part, KNOWN, Some(&home)).unwrap();
            read(&file, 3 * PIECE..5 * PIECE).unwrap();
            file.answerable(false).unwrap();
            unread(&file)
        };
        assert_eq!(first(&part), 0, "never seen: checked first");
        assert_eq!(first(&part), 38, "known");

        // one bit changed below the file system: length, time and mark are the same
        let sound = std::fs::read(&path).unwrap();
        let place = usize::try_from(part.deferred.as_ref().unwrap().data_offset).unwrap();
        let mut other = sound.clone();
        other[place + 30 * PIECE + 7] ^= 1;
        let known = |bytes: &[u8]| {
            let file = FilePart::open_as(&part, KNOWN, Some(&home)).unwrap();
            let time = std::fs::metadata(&path).unwrap().modified().unwrap();
            std::fs::write(&path, bytes).unwrap();
            let f = std::fs::File::options().write(true).open(&path).unwrap();
            f.set_modified(time).unwrap();
            assert!(file.0.known.is_some());
            file
        };
        let file = known(&other);
        assert!(read(&file, 0..PIECE).unwrap() == bytes[..PIECE]);
        assert!(read(&file, 30 * PIECE + 100..30 * PIECE + 200).is_err());
        assert!(file.answerable(false).unwrap_err().contains("damaged"));
        // the record went with it
        assert!(
            FilePart::open_as(&part, KNOWN, Some(&home))
                .unwrap()
                .0
                .known
                .is_none()
        );

        // the damage met by the check behind alone
        std::fs::write(&path, &sound).unwrap();
        let open = Package::open_deferring_large(&path, &ReadLimits::default(), "datamodel", 1).unwrap();
        let part = open.get("DataModel").unwrap().clone();
        assert_eq!(first(&part), 0, "written again: checked first");
        let file = FilePart::open_as(&part, KNOWN, Some(&home)).unwrap();
        std::fs::write(&path, &other).unwrap();
        let time = part.deferred.as_ref().unwrap().source.identity().unwrap().1;
        let nanos: u64 = time.split('|').nth(1).unwrap().parse().unwrap();
        let f = std::fs::File::options().write(true).open(&path).unwrap();
        f.set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_nanos(nanos))
            .unwrap();
        check_when_quiet(&Arc::downgrade(&file.0), Duration::ZERO, AT_THE_LATEST);
        assert!(file.answerable(false).is_err());

        // a record cut or of another build says nothing
        std::fs::write(&path, &sound).unwrap();
        let open = Package::open_deferring_large(&path, &ReadLimits::default(), "datamodel", 1).unwrap();
        let part = open.get("DataModel").unwrap().clone();
        first(&part);
        let kept = std::fs::read_dir(dir.join("kept/checked-files"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let whole = std::fs::read(&kept).unwrap();
        for wrong in [&whole[..whole.len() - 4], &whole[..50], &[]] {
            std::fs::write(&kept, wrong).unwrap();
            assert_eq!(first(&part), 0, "{} bytes", wrong.len());
        }
    }

    /// Answers go first where every block read said its checksum, and only there.
    #[test]
    fn blocks_that_say_they_are_right_are_answered_first() {
        let dir = TempDir::new("part-said");
        let (_, part) = left(&dir.join("p.pbix"), 40 * PIECE);
        let file = FilePart::open_as(&part, Later::of("read"), None).unwrap();
        read(&file, 3 * PIECE..5 * PIECE).unwrap();
        file.answerable(true).unwrap();
        assert_eq!(unread(&file), 38);
        file.answerable(false).unwrap();
        assert_eq!(unread(&file), 0);
        let both = Later::of(" known, READ");
        assert!(both.known && both.read && !both.always);
        assert!(Later::of("1").always);
        assert_eq!(Later::of(BY_DEFAULT), both);
        for off in ["", "0", "yes", "11"] {
            assert_eq!(Later::of(off), Later::default(), "{off}");
        }
    }

    /// Other bytes of the same length and time, read for the first time after they were written: the system's
    /// mark of the file has the whole of it checked before the answer.
    #[cfg(unix)]
    #[test]
    fn a_change_that_hides_its_time_is_an_error_before_the_answer() {
        let dir = TempDir::new("part-hidden");
        let path = dir.join("p.pbix");
        let (_, part) = left(&path, 10 * PIECE);
        let time = std::fs::metadata(&path).unwrap().modified().unwrap();
        let place = usize::try_from(part.deferred.as_ref().unwrap().data_offset).unwrap();
        let sound = std::fs::read(&path).unwrap();
        // (the system's clock of files goes by a few milliseconds)
        let write = |b: &[u8]| {
            std::thread::sleep(Duration::from_millis(30));
            std::fs::write(&path, b).unwrap();
            let f = std::fs::File::options().write(true).open(&path).unwrap();
            f.set_modified(time).unwrap();
        };
        // the same bytes again: checked, and right
        let same = FilePart::open_as(&part, ALWAYS, None).unwrap();
        write(&sound);
        read(&same, 0..PIECE).unwrap();
        same.answerable(false).unwrap();
        assert_eq!(unread(&same), 0);
        let file = FilePart::open_as(&part, ALWAYS, None).unwrap();
        let mut other = sound.clone();
        other[place + 5 * PIECE + 7] ^= 1;
        write(&other);
        read(&file, 5 * PIECE..6 * PIECE).unwrap();
        assert!(file.answerable(false).is_err());
    }

    /// Another program that writes the file empties it first: a read then says that it changed.
    #[test]
    fn a_file_cut_while_it_is_read_is_one_that_changed() {
        let dir = TempDir::new("part-cut");
        let path = dir.join("p.pbix");
        let (_, part) = left(&path, 5 * PIECE);
        let file = FilePart::open_as(&part, ALWAYS, None).unwrap();
        let reader = file.0.open().unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(PIECE as u64)
            .unwrap();
        let mut buf = vec![0; PIECE];
        // (by its path, where the system tells it)
        let why = reader.checked(3 * PIECE, &mut buf).unwrap_err();
        assert!(why.contains("changed since it was opened"), "{why}");
        drop(reader);
    }

    /// The file is not there while a save replaces it: that is no finding, and the check goes on after it.
    #[test]
    fn a_check_that_cannot_read_finds_nothing() {
        let dir = TempDir::new("part-away");
        let path = dir.join("p.pbix");
        let (_, part) = left(&path, 40 * PIECE);
        let file = FilePart::open_as(&part, ALWAYS, None).unwrap();
        let away = dir.join("away.pbix");
        std::fs::rename(&path, &away).unwrap();
        assert!(file.0.read_some(Duration::ZERO, false).is_err());
        assert!(file.0.end_later().is_err());
        assert_eq!(file.0.whole.get(), None);
        std::fs::rename(&away, &path).unwrap();
        while !file.0.read_some(Duration::ZERO, false).unwrap() {}
        file.0.end_later().unwrap();
        assert_eq!(file.0.whole.get(), Some(&Ok(())));
    }

    /// A long part that an answer waits for is read by several threads, each piece once.
    #[test]
    fn the_threads_that_wait_read_the_whole_part() {
        let dir = TempDir::new("part-shared");
        let (bytes, part) = left(&dir.join("p.pbix"), (SHARED_FROM + 40) * PIECE + 77);
        let file = FilePart::open_as(&part, Later::default(), None).unwrap();
        file.answerable(false).unwrap();
        assert_eq!(unread(&file), 0);
        assert!(read(&file, 0..bytes.len()).unwrap() == bytes);
    }

    /// A file saved again, its part elsewhere in it, is read there once the part says so; a part of
    /// other bytes is not taken.
    #[test]
    fn a_part_saved_elsewhere_is_read_there() {
        let dir = TempDir::new("part-moved");
        let path = dir.join("p.pbix");
        let (bytes, part) = left(&path, 3 * PIECE);
        let file = FilePart::open(&part, None).unwrap();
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
