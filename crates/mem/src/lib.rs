//! The process-wide memory limit (`docs/dev/memory-and-files.md`, "Memory limits").
//!
//! With `BICRAFT_MEMORY_LIMIT` set (or [`set_limit`]), BIcraft's big allocations reserve their
//! bytes against one limit before they are made: decoded columns and what a session keeps
//! between queries ([`Class::Kept`]), a query's formula-engine tables, scan states and answer
//! ([`Class::Query`]), background aggregation builds ([`Class::Background`]) and decompression
//! buffers ([`Class::Io`]). A reservation that does not fit first asks for memory to be freed
//! (the caller's own session, then every registered [`Evictor`]), then is refused: the caller
//! fails cleanly (a query error naming what needed the memory and the limit), never allocates.
//!
//! - **Without a limit** (the library's default) nothing is counted: a reservation is two words and
//!   no atomic operation.
//! - **The machine's limit.** The programs give the process a limit of three quarters of the memory
//!   it may use ([`follow_system`]), its container's or the machine's, when none was chosen: what
//!   does not fit is refused instead of the process being killed. [`Pool::chosen`] tells it from a
//!   limit someone set, under which a session also leaves its backup in a temporary file.
//!   It follows what the other programs leave: looked at again as reservations are made
//!   ([`Pool::follow`]), it is three quarters of what the process holds and could still take.
//! - **Fair shares.** A query's reservations are admitted while its total stays within its share:
//!   what the limit leaves after the kept data, the background builds and the decompression
//!   buffers, divided by the queries running at that moment ([`QueryTicket`]). A query alone may
//!   use all of it.
//! - **One at a time first.** A query refused while others ran ([`met_others`]) may be asked again as the first
//!   ([`Pool::first`]), one after the other: it may hold what the limit leaves, the others share a quarter of it.
//! - **What is not reserved** ([`Watch`]): the programs look at what their process really holds. What that is beyond what is
//!   reserved, a quarter of the limit apart ([`tolerated`]), takes room too, once for all, after the memory that was freed is given back ([`give_back`]).
//! - **Background work yields.** Background reservations are admitted only while the total stays
//!   under three quarters of the limit, and are never given memory by eviction.
//! - What is not counted (the program, the model's metadata, the package's small parts, thread
//!   stacks, the allocator's overhead, small tables) is the fixed base a deployment adds to the
//!   limit (`docs/dev/memory-and-files.md`, "What a server holds beyond its limit").
//!
//! A foundation crate: no workspace dependency (`cargo xtask layers`); it reads its one variable
//! with `std::env` (a name introduced after the rename, without a pre-rename fallback).

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

mod machine;

use machine::Room;

/// What a reservation is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Class {
    /// What a session keeps between queries: decoded columns, segment and storage caches,
    /// aggregations.
    Kept,
    /// One query's working memory.
    Query,
    /// Background work (aggregation builds): admitted under three quarters of the limit only.
    Background,
    /// Decompression and file buffers.
    Io,
}

impl Class {
    pub const ALL: [Class; 4] = [Class::Kept, Class::Query, Class::Background, Class::Io];

    fn index(self) -> usize {
        match self {
            Class::Kept => 0,
            Class::Query => 1,
            Class::Background => 2,
            Class::Io => 3,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Class::Kept => "kept",
            Class::Query => "query",
            Class::Background => "background",
            Class::Io => "io",
        }
    }
}

/// Bytes with an optional binary `K`, `M`, `G` or `T` suffix (`300M` = 300 MiB, `64KiB`, `1MB`);
/// `0`, `unlimited`, `none` or an empty value: `Ok(None)`.
pub fn parse_bytes(text: &str) -> Result<Option<u64>, String> {
    let t = text.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("unlimited") || t.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let lower = t.to_ascii_lowercase();
    let body = lower
        .strip_suffix("ib")
        .or_else(|| lower.strip_suffix('b'))
        .unwrap_or(&lower);
    let (digits, shift) = [('k', 10u32), ('m', 20), ('g', 30), ('t', 40)]
        .iter()
        .find_map(|(c, s)| body.strip_suffix(*c).map(|d| (d, *s)))
        .unwrap_or((body, 0));
    let digits = digits.trim().replace('_', "");
    let n: u64 = digits
        .parse()
        .map_err(|_| format!("`{text}`: expected bytes, optionally with K, M, G or T"))?;
    let bytes = n
        .checked_mul(1u64 << shift)
        .ok_or_else(|| format!("`{text}` is too large"))?;
    Ok((bytes > 0).then_some(bytes))
}

/// A size for messages: MB, or bytes below one MB.
pub fn size_text(bytes: usize) -> String {
    if bytes < (1 << 20) {
        format!("{bytes} bytes")
    } else {
        format!("{:.1} MB", bytes as f64 / (1u64 << 20) as f64)
    }
}

/// Something that can free memory it keeps when the limit is reached (a session's kept columns
/// and caches). `evict` frees about `want` bytes if it can (without waiting for a lock another
/// thread holds) and returns the bytes it released from its reservations.
pub trait Evictor: Send + Sync {
    fn evict(&self, want: usize) -> usize;
}

/// A refused reservation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub class: Class,
    /// Bytes asked for.
    pub wanted: usize,
    /// Bytes reserved in the process when it was refused.
    pub used: usize,
    pub limit: usize,
    /// Bytes the process held beyond these, which take room of the limit too ([`Watch`]).
    pub beside: usize,
    /// The limit is the machine's ([`Pool::set_fallback`]), not one someone set.
    pub fallback: bool,
    /// For a query over its fair share: the share and the queries sharing the limit.
    pub share: Option<(usize, usize)>,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let from = if self.fallback {
            format!(
                "three quarters of the memory {MACHINE} for BIcraft now; closing other programs gives it more, BICRAFT_MEMORY_LIMIT sets another limit"
            )
        } else {
            "BICRAFT_MEMORY_LIMIT".to_string()
        };
        match self.share {
            Some((share, queries)) => write!(
                f,
                "{SHARE} ({} of {} with {queries} queries running; {from})",
                size_text(share),
                size_text(self.limit)
            ),
            None => {
                let (limit, used) = (size_text(self.limit), size_text(self.used));
                write!(f, "{LIMIT} {limit} ({used} already reserved")?;
                if self.beside > 0 {
                    write!(f, ", {} more held by the program", size_text(self.beside))?;
                }
                write!(f, "; {from})")
            }
        }
    }
}

impl Refused {
    /// Whether `reason`, a message made of others, says that memory was refused.
    pub fn is_said_in(reason: &str) -> bool {
        reason.contains(SHARE) || reason.contains(LIMIT)
    }

    /// Whether `reason` says that memory was refused for what the machine has left ([`follow_system`], [`fits_in_fact`]).
    pub fn is_of_the_machine(reason: &str) -> bool {
        reason.contains(MACHINE)
    }
}

const SHARE: &str = "over this query's share of the memory limit";
const LIMIT: &str = "over the memory limit of";
const MACHINE: &str = "this machine or container has";

/// Counters of a [`Pool`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub limit: Option<usize>,
    pub used: usize,
    pub peak: usize,
    /// Reserved bytes per class, in [`Class::ALL`] order: kept, query, background, io.
    pub by_class: [usize; 4],
    pub refused: u64,
    pub evictions: u64,
    pub active_queries: usize,
    /// What the process holds beyond what is reserved, as last looked at ([`Watch`]).
    pub beside: usize,
}

impl Stats {
    pub fn class(&self, c: Class) -> usize {
        self.by_class.get(c.index()).copied().unwrap_or(0)
    }
}

/// Setting of a pool's limit: follow the environment.
const FOLLOW: usize = 0;
/// Setting of a pool's limit: no limit.
const NONE: usize = usize::MAX;

/// What `BICRAFT_MEMORY_LIMIT` says.
#[derive(Clone, Copy)]
enum EnvLimit {
    /// Nothing, or nothing readable.
    Unset,
    Unlimited,
    Bytes(usize),
}

impl EnvLimit {
    fn read() -> EnvLimit {
        std::env::var("BICRAFT_MEMORY_LIMIT").map_or(EnvLimit::Unset, |v| EnvLimit::parse(&v))
    }

    fn parse(text: &str) -> EnvLimit {
        match parse_bytes(text) {
            _ if text.trim().is_empty() => EnvLimit::Unset,
            Ok(Some(b)) => EnvLimit::Bytes(usize::try_from(b).unwrap_or(usize::MAX - 1)),
            Ok(None) => EnvLimit::Unlimited,
            Err(_) => EnvLimit::Unset,
        }
    }
}

/// How often a limit that follows the machine is looked at again.
const LOOK_EVERY_MS: u64 = 100;

/// What tells a pool the limit of the machine now ([`Pool::follow`]).
struct Follows {
    since: Instant,
    /// The limit now; `None`: not known, it stays as it is.
    now: fn() -> Option<usize>,
}

/// An accounting of reserved bytes against a limit. The process has one ([`global`]); tests
/// make their own.
pub struct Pool {
    setting: AtomicUsize,
    /// The environment's limit, read once (only the global pool reads it).
    env: Option<OnceLock<EnvLimit>>,
    /// The limit when neither the setting nor the environment says one (0: none).
    fallback: AtomicUsize,
    /// How the fallback is looked at again.
    follows: OnceLock<Follows>,
    /// When it is next, in milliseconds since [`Follows::since`].
    next_look: AtomicU64,
    used: AtomicUsize,
    peak: AtomicUsize,
    by_class: [AtomicUsize; 4],
    refused: AtomicU64,
    evictions: AtomicU64,
    active: AtomicUsize,
    /// Saves and refreshes under way ([`Pool::enter_write`]).
    writes: AtomicUsize,
    /// Queries that ever entered: who came while another ran.
    entered: AtomicUsize,
    /// What the process holds beyond what is reserved, as last looked at ([`Watch`]).
    beside: AtomicUsize,
    /// Whether a query is the first one, and who waits to be.
    first: Mutex<bool>,
    next_first: Condvar,
    /// The first one was refused room, which it waits for ([`Pool::first_lacks_room`]).
    lacks: AtomicBool,
    evictors: Mutex<Vec<Weak<dyn Evictor>>>,
}

impl Pool {
    /// A pool with no limit that ignores the environment.
    pub const fn new() -> Pool {
        Pool {
            setting: AtomicUsize::new(FOLLOW),
            env: None,
            fallback: AtomicUsize::new(0),
            follows: OnceLock::new(),
            next_look: AtomicU64::new(0),
            used: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
            by_class: [
                AtomicUsize::new(0),
                AtomicUsize::new(0),
                AtomicUsize::new(0),
                AtomicUsize::new(0),
            ],
            refused: AtomicU64::new(0),
            evictions: AtomicU64::new(0),
            active: AtomicUsize::new(0),
            writes: AtomicUsize::new(0),
            entered: AtomicUsize::new(0),
            beside: AtomicUsize::new(0),
            first: Mutex::new(false),
            next_first: Condvar::new(),
            lacks: AtomicBool::new(false),
            evictors: Mutex::new(Vec::new()),
        }
    }

    const fn from_environment() -> Pool {
        Pool {
            setting: AtomicUsize::new(FOLLOW),
            env: Some(OnceLock::new()),
            fallback: AtomicUsize::new(0),
            follows: OnceLock::new(),
            next_look: AtomicU64::new(0),
            used: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
            by_class: [
                AtomicUsize::new(0),
                AtomicUsize::new(0),
                AtomicUsize::new(0),
                AtomicUsize::new(0),
            ],
            refused: AtomicU64::new(0),
            evictions: AtomicU64::new(0),
            active: AtomicUsize::new(0),
            writes: AtomicUsize::new(0),
            entered: AtomicUsize::new(0),
            beside: AtomicUsize::new(0),
            first: Mutex::new(false),
            next_first: Condvar::new(),
            lacks: AtomicBool::new(false),
            evictors: Mutex::new(Vec::new()),
        }
    }

    /// The limit in bytes; `None`: nothing is counted.
    pub fn limit(&self) -> Option<usize> {
        self.limit_from().0
    }

    /// The limit someone set (the setting, or the environment), not the machine's.
    pub fn chosen(&self) -> Option<usize> {
        match self.limit_from() {
            (limit, false) => limit,
            (_, true) => None,
        }
    }

    /// The limit, and whether it is the fallback.
    fn limit_from(&self) -> (Option<usize>, bool) {
        match self.setting.load(Ordering::Relaxed) {
            FOLLOW => match self.env.as_ref().map(|e| *e.get_or_init(EnvLimit::read)) {
                Some(EnvLimit::Bytes(b)) => (Some(b), false),
                Some(EnvLimit::Unlimited) => (None, false),
                Some(EnvLimit::Unset) | None => match self.fallback.load(Ordering::Relaxed) {
                    0 => (None, false),
                    b => (Some(b), true),
                },
            },
            NONE => (None, false),
            b => (Some(b), false),
        }
    }

    /// The limit when none is set (`None`: none): the machine's memory. `BICRAFT_MEMORY_LIMIT`,
    /// `unlimited` included, and [`Pool::set_limit`] win over it.
    pub fn set_fallback(&self, limit: Option<usize>) {
        self.fallback
            .store(limit.map_or(0, |b| b.clamp(1, usize::MAX - 1)), Ordering::Relaxed);
    }

    /// From now on the fallback is what `now` says, asked again at most ten times a second, as
    /// queries start and reservations are made.
    pub fn follow(&self, now: fn() -> Option<usize>) {
        let since = Instant::now();
        let _ = self.follows.set(Follows { since, now });
        self.look();
    }

    /// Asks again what the fallback is, when it follows something and it is time.
    fn look(&self) {
        let Some(f) = self.follows.get() else {
            return;
        };
        let now = u64::try_from(f.since.elapsed().as_millis()).unwrap_or(u64::MAX);
        let due = self.next_look.load(Ordering::Relaxed);
        let next = now.saturating_add(LOOK_EVERY_MS);
        if now < due
            || self
                .next_look
                .compare_exchange(due, next, Ordering::Relaxed, Ordering::Relaxed)
                .is_err()
        {
            return;
        }
        if let (_, true) = self.limit_from()
            && let Some(limit) = (f.now)()
        {
            self.set_fallback(Some(limit));
        }
    }

    /// Sets the limit (`None`: none), overriding the environment. Reservations made before keep
    /// counting as they were made: set it before the work it should bound.
    pub fn set_limit(&self, limit: Option<usize>) {
        let v = match limit {
            Some(0) | None => NONE,
            Some(b) => b.min(usize::MAX - 1),
        };
        self.setting.store(v, Ordering::Relaxed);
    }

    /// Back to the environment's limit.
    pub fn follow_environment(&self) {
        self.setting.store(FOLLOW, Ordering::Relaxed);
    }

    pub fn stats(&self) -> Stats {
        let mut by_class = [0usize; 4];
        for (o, a) in by_class.iter_mut().zip(&self.by_class) {
            *o = a.load(Ordering::Relaxed);
        }
        Stats {
            limit: self.limit(),
            used: self.used.load(Ordering::Relaxed),
            peak: self.peak.load(Ordering::Relaxed),
            by_class,
            refused: self.refused.load(Ordering::Relaxed),
            evictions: self.evictions.load(Ordering::Relaxed),
            active_queries: self.active.load(Ordering::Relaxed),
            beside: self.beside.load(Ordering::Relaxed),
        }
    }

    /// Starts the peak over from what is reserved now.
    pub fn reset_peak(&self) {
        self.peak
            .store(self.used.load(Ordering::Relaxed), Ordering::Relaxed);
    }

    /// Registers something that frees memory under pressure (kept as a weak reference).
    pub fn register(&self, e: Weak<dyn Evictor>) {
        if let Ok(mut g) = self.evictors.lock() {
            g.retain(|w| w.strong_count() > 0);
            g.push(e);
        }
    }

    /// The bytes of the limit not reserved; all there may be without a limit.
    pub fn left(&self) -> usize {
        self.limit().map_or(usize::MAX, |limit| {
            limit
                .saturating_sub(self.used.load(Ordering::Relaxed))
                .saturating_sub(self.beside.load(Ordering::Relaxed))
        })
    }

    /// A query starts: it shares the limit with the others running until the ticket drops.
    pub fn enter_query(&'static self) -> QueryTicket {
        self.look();
        let counted = self.limit().is_some();
        let (mut met, mut entry) = (false, 0);
        if counted {
            OWN.with(|n| n.set(n.get().saturating_add(1)));
            met = self.active.fetch_add(1, Ordering::AcqRel) > 0;
            entry = self.entered.fetch_add(1, Ordering::AcqRel).saturating_add(1);
        }
        QueryTicket {
            pool: self,
            counted,
            entry,
            met,
        }
    }

    /// A save or a refresh begins: it needs the room of what sessions keep, so that nothing is begun in the background over
    /// it, which would hold it, until the ticket drops.
    pub fn enter_write(&'static self) -> WriteTicket {
        self.writes.fetch_add(1, Ordering::AcqRel);
        WriteTicket(self)
    }

    /// Whether a save or a refresh is under way.
    pub fn is_writing(&self) -> bool {
        self.writes.load(Ordering::Acquire) > 0
    }

    /// Waits until nobody is served first, then has what this thread asks be it until the turn drops: it may hold what the
    /// limit leaves, and what the others hold comes back to it, for they are refused in their turn. Whoever waits holds
    /// nothing. `None`: `gone` said to wait no longer, or this thread is inside of a query, which holds what the first one
    /// may wait for.
    pub fn first(&'static self, gone: &mut dyn FnMut() -> bool) -> Option<Turn> {
        if self.limit().is_none() || is_first() || OWN.with(Cell::get) > 0 {
            return None;
        }
        let mut taken = self.first.lock().unwrap_or_else(PoisonError::into_inner);
        while *taken {
            if gone() {
                return None;
            }
            taken = self
                .next_first
                .wait_timeout(taken, WAIT)
                .map_or_else(|e| e.into_inner().0, |(taken, _)| taken);
        }
        *taken = true;
        FIRST.with(|f| f.set(true));
        Some(Turn { pool: self })
    }

    /// Whether queries of other threads run.
    pub fn others_run(&self) -> bool {
        self.active.load(Ordering::Acquire) > OWN.with(Cell::get)
    }

    /// Whether a query is served first now ([`Pool::first`]).
    pub fn has_first(&self) -> bool {
        *self.first.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the query served first waits for the room it was last refused: whoever waits for something it makes gives back what
    /// it holds, or the two would wait for each other.
    pub fn first_lacks_room(&self) -> bool {
        self.lacks.load(Ordering::Acquire)
    }

    /// An empty reservation of `class` (counts nothing until it grows).
    pub fn empty(&'static self, class: Class) -> Reservation {
        Reservation {
            pool: Some(self),
            class,
            counted: 0,
        }
    }

    /// Reserves `bytes`, without eviction.
    pub fn reserve(&'static self, class: Class, bytes: usize) -> Result<Reservation, Refused> {
        let mut r = self.empty(class);
        r.grow(bytes, None, &mut |_| 0)?;
        Ok(r)
    }

    /// What this thread asks, when it is served first, was refused room or had it.
    fn first_lacks(&self, lacks: bool) {
        if is_first() && self.lacks.load(Ordering::Relaxed) != lacks {
            self.lacks.store(lacks, Ordering::Release);
        }
    }

    /// The share of the limit one query may hold now.
    fn share(&self, limit: usize) -> (usize, usize) {
        let others = [Class::Kept, Class::Background, Class::Io]
            .iter()
            .map(|c| {
                self.by_class
                    .get(c.index())
                    .map_or(0, |a| a.load(Ordering::Relaxed))
            })
            .fold(self.beside.load(Ordering::Relaxed), usize::saturating_add);
        let queries = self.active.load(Ordering::Relaxed).max(1);
        let left = limit.saturating_sub(others);
        let share = match (is_first(), self.has_first()) {
            (true, _) => left,
            (false, true) => left / 4 / queries.saturating_sub(1).max(1),
            (false, false) => left / queries,
        };
        (share, queries)
    }

    /// Adds `bytes` of `class` when they fit (`owner_total`: what the query holds with them).
    fn admit(&self, class: Class, bytes: usize, owner_total: Option<usize>) -> Result<(), Refused> {
        self.look();
        let (Some(limit), fallback) = self.limit_from() else {
            return Ok(());
        };
        // (what a write or a load holds is looked at in fact as it grows ([`fits_in_fact`]), and most of what is beside it is
        // what the allocator keeps of its last table for its next one; a server has others to hold its memory for)
        let beside = match (class, SERVES.load(Ordering::Relaxed)) {
            (Class::Io, false) => 0,
            _ => self.beside.load(Ordering::Relaxed),
        };
        let refuse = |used: usize, share: Option<(usize, usize)>| Refused {
            class,
            wanted: bytes,
            used,
            limit,
            beside,
            fallback,
            share,
        };
        if class == Class::Query
            && let Some(total) = owner_total
        {
            let (share, queries) = self.share(limit);
            if total > share && queries > 1 {
                return Err(refuse(self.used.load(Ordering::Relaxed), Some((share, queries))));
            }
        }
        let cap = match class {
            Class::Background => limit.saturating_sub(limit / 4),
            _ => limit,
        };
        let cap = cap.saturating_sub(beside);
        let mut cur = self.used.load(Ordering::Relaxed);
        loop {
            let new = cur.saturating_add(bytes);
            if new > cap {
                return Err(refuse(cur, None));
            }
            match self
                .used
                .compare_exchange_weak(cur, new, Ordering::AcqRel, Ordering::Relaxed)
            {
                Ok(_) => {
                    if let Some(a) = self.by_class.get(class.index()) {
                        a.fetch_add(bytes, Ordering::Relaxed);
                    }
                    self.peak.fetch_max(new, Ordering::Relaxed);
                    return Ok(());
                }
                Err(now) => cur = now,
            }
        }
    }

    /// Adds `bytes` whether they fit or not (memory already allocated, counted after the fact).
    fn force(&self, class: Class, bytes: usize) {
        let new = self.used.fetch_add(bytes, Ordering::AcqRel).saturating_add(bytes);
        if let Some(a) = self.by_class.get(class.index()) {
            a.fetch_add(bytes, Ordering::Relaxed);
        }
        self.peak.fetch_max(new, Ordering::Relaxed);
    }

    fn release(&self, class: Class, bytes: usize) {
        if bytes == 0 {
            return;
        }
        // never below zero, whatever the order of concurrent releases
        sub_floor(&self.used, bytes);
        if let Some(a) = self.by_class.get(class.index()) {
            sub_floor(a, bytes);
        }
    }

    /// Asks the registered evictors (other sessions) to free about `want` bytes.
    fn evict_others(&self, want: usize) -> usize {
        let live: Vec<Arc<dyn Evictor>> = match self.evictors.lock() {
            Ok(mut g) => {
                g.retain(|w| w.strong_count() > 0);
                g.iter().filter_map(Weak::upgrade).collect()
            }
            Err(_) => Vec::new(),
        };
        let mut freed = 0usize;
        for e in live {
            if freed >= want {
                break;
            }
            freed = freed.saturating_add(e.evict(want.saturating_sub(freed)));
        }
        freed
    }
}

impl Default for Pool {
    fn default() -> Self {
        Pool::new()
    }
}

/// Bytes reserved against a pool, released when dropped.
#[must_use]
pub struct Reservation {
    pool: Option<&'static Pool>,
    class: Class,
    /// Bytes added to the pool (0 while there is no limit).
    counted: usize,
}

impl std::fmt::Debug for Reservation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reservation")
            .field("class", &self.class)
            .field("bytes", &self.counted)
            .finish()
    }
}

impl Default for Reservation {
    fn default() -> Self {
        Reservation {
            pool: None,
            class: Class::Query,
            counted: 0,
        }
    }
}

impl Reservation {
    /// Bytes it holds in its pool (0 without a limit).
    pub fn bytes(&self) -> usize {
        self.counted
    }

    pub fn class(&self) -> Class {
        self.class
    }

    /// Whether it belongs to a pool (a default reservation counts nothing, ever).
    pub fn is_bound(&self) -> bool {
        self.pool.is_some()
    }

    /// Grows by `more` bytes. When they do not fit: what was freed and not given back is ([`give_back`]), `local` frees what it can (the caller's own
    /// kept memory, called with the bytes missing), then the registered evictors (not for
    /// background work), then the reservation is refused (and stays as it was).
    /// `owner_total`: for a query, what it holds with these bytes (its fair share is checked).
    pub fn grow(
        &mut self,
        more: usize,
        owner_total: Option<usize>,
        local: &mut dyn FnMut(usize) -> usize,
    ) -> Result<(), Refused> {
        let Some(pool) = self.pool else {
            return Ok(());
        };
        if more == 0 || pool.limit().is_none() {
            return Ok(());
        }
        if more >= LARGE {
            pool.look_beside();
        }
        let mut last = match pool.admit(self.class, more, owner_total) {
            Ok(()) => {
                pool.first_lacks(false);
                self.counted = self.counted.saturating_add(more);
                return Ok(());
            }
            Err(r) => r,
        };
        if self.class != Class::Background {
            let missing = |r: &Refused| {
                match r.share {
                    Some((share, _)) => owner_total.unwrap_or(r.wanted).saturating_sub(share),
                    None => (r.used.saturating_add(r.wanted))
                        .saturating_add(r.beside)
                        .saturating_sub(r.limit),
                }
                .max(1)
            };
            // (what the caller frees is what is missing: another thread may take it first, and it is asked once more)
            for i in 0..5 {
                let want = missing(&last);
                let freed = match i {
                    0 => pool.settle(want),
                    1 | 2 => local(want),
                    _ => pool.evict_others(want),
                };
                if freed > 0 && i > 0 {
                    pool.evictions.fetch_add(1, Ordering::Relaxed);
                }
                match pool.admit(self.class, more, owner_total) {
                    Ok(()) => {
                        pool.first_lacks(false);
                        self.counted = self.counted.saturating_add(more);
                        return Ok(());
                    }
                    Err(r) => last = r,
                }
            }
        }
        pool.first_lacks(true);
        pool.refused.fetch_add(1, Ordering::Relaxed);
        Err(last)
    }

    /// Grows by `more` bytes when they fit, without asking anything to free memory (for callers
    /// holding locks an evictor may need).
    pub fn try_grow(&mut self, more: usize) -> Result<(), Refused> {
        let Some(pool) = self.pool else {
            return Ok(());
        };
        if more == 0 || pool.limit().is_none() {
            return Ok(());
        }
        match pool.admit(self.class, more, None) {
            Ok(()) => {
                self.counted = self.counted.saturating_add(more);
                Ok(())
            }
            // a soft refusal: the caller keeps less, nothing fails
            Err(r) => Err(r),
        }
    }

    /// The limit of its pool now.
    pub fn limit(&self) -> Option<usize> {
        self.pool.and_then(Pool::limit)
    }

    /// Whether it is counted in `pool`.
    pub fn is_in(&self, pool: &'static Pool) -> bool {
        self.pool.is_some_and(|p| std::ptr::eq(p, pool))
    }

    /// Sets it to `bytes` whether they fit or not: memory already allocated, counted after the
    /// fact (or released).
    pub fn set(&mut self, bytes: usize) {
        let Some(pool) = self.pool else {
            return;
        };
        if bytes < self.counted {
            pool.release(self.class, self.counted.saturating_sub(bytes));
            self.counted = bytes;
        } else if bytes > self.counted && pool.limit().is_some() {
            pool.force(self.class, bytes.saturating_sub(self.counted));
            self.counted = bytes;
        }
    }

    /// Shrinks to at most `bytes`.
    pub fn shrink_to(&mut self, bytes: usize) {
        if bytes < self.counted {
            self.set(bytes);
        }
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if let Some(p) = self.pool {
            p.release(self.class, self.counted);
        }
    }
}

thread_local! {
    /// The queries that run on this thread, one inside of another.
    static OWN: Cell<usize> = const { Cell::new(0) };
    /// Whether what this thread asks is served first ([`Pool::first`]).
    static FIRST: Cell<bool> = const { Cell::new(false) };
    /// See [`met_others`].
    static MET: Cell<bool> = const { Cell::new(false) };
}

/// Whether what this thread asks is served first ([`Pool::first`]).
pub fn is_first() -> bool {
    FIRST.with(Cell::get)
}

/// Whether a query of this thread that ended since this was last asked ran beside another: refused alone, it would be again.
pub fn met_others() -> bool {
    MET.with(|m| m.replace(false))
}

/// A running query, sharing the limit with the others (see [`Pool::enter_query`]).
pub struct QueryTicket {
    pool: &'static Pool,
    counted: bool,
    /// Its number among those that entered.
    entry: usize,
    /// Another ran when it entered.
    met: bool,
}

impl Drop for QueryTicket {
    fn drop(&mut self) {
        if self.counted {
            sub_floor(&self.pool.active, 1);
            OWN.with(|n| n.set(n.get().saturating_sub(1)));
            if self.met || self.pool.entered.load(Ordering::Acquire) != self.entry {
                MET.with(|m| m.set(true));
            }
        }
    }
}

/// A save or a refresh under way ([`Pool::enter_write`]).
#[must_use]
pub struct WriteTicket(&'static Pool);

impl Drop for WriteTicket {
    fn drop(&mut self) {
        sub_floor(&self.0.writes, 1);
    }
}

/// How long who waits to be served first does before it looks whether its caller is still there.
const WAIT: Duration = Duration::from_millis(5);

/// The turn of the query served first (see [`Pool::first`]), on the thread it was given to.
pub struct Turn {
    pool: &'static Pool,
}

impl Drop for Turn {
    fn drop(&mut self) {
        FIRST.with(|f| f.set(false));
        self.pool.lacks.store(false, Ordering::Release);
        *self.pool.first.lock().unwrap_or_else(PoisonError::into_inner) = false;
        self.pool.next_first.notify_one();
    }
}

/// `a -= n`, never below zero.
fn sub_floor(a: &AtomicUsize, n: usize) {
    let mut cur = a.load(Ordering::Relaxed);
    loop {
        match a.compare_exchange_weak(cur, cur.saturating_sub(n), Ordering::AcqRel, Ordering::Relaxed) {
            Ok(_) => return,
            Err(now) => cur = now,
        }
    }
}

static GLOBAL: Pool = Pool::from_environment();

/// See [`give_back`].
static GIVE_BACK: OnceLock<fn()> = OnceLock::new();

/// Says how the program's allocator gives back to the system the memory it keeps once freed (the
/// first one said is used).
pub fn set_give_back(how: fn()) {
    let _ = GIVE_BACK.set(how);
}

/// Gives back to the system what the allocator keeps, when the program said how
/// ([`set_give_back`]): once a long piece of work has freed what it held, which the allocator would
/// keep beside what the next one asks for. The allocator keeps it by thread: the calling one's.
pub fn give_back() {
    if let Some(how) = GIVE_BACK.get() {
        how();
    }
}

/// See [`set_workers_give_back`].
static WORKERS_GIVE_BACK: OnceLock<fn()> = OnceLock::new();

/// Says how the threads that work for others are asked to [`give_back`] what each keeps, without waiting for them.
pub fn set_workers_give_back(how: fn()) {
    let _ = WORKERS_GIVE_BACK.set(how);
}

/// [`give_back`], here and on every thread that works for others.
pub fn give_back_everywhere() {
    if let Some(how) = WORKERS_GIVE_BACK.get() {
        how();
    }
    give_back();
}

/// Memory taken for a moment by what is done whether there is room or not ([`passing`]).
#[must_use]
pub struct Passing {
    _held: Reservation,
    alone: Option<std::sync::MutexGuard<'static, ()>>,
}

impl Drop for Passing {
    fn drop(&mut self) {
        if self.alone.is_some() {
            PASSING.with(|p| p.set(false));
        }
    }
}

thread_local! {
    /// Whether this thread is the one that goes on without room.
    static PASSING: Cell<bool> = const { Cell::new(false) };
}

/// The longest wait for whoever goes on without room.
const PASSING_WAIT: Duration = Duration::from_secs(5);

/// Reserves `bytes` for a moment. Where they do not fit it waits for them, or for being the only one that goes on without
/// room: a column has to be read, but four at once take four times that. Not where the caller may not wait (`may_wait`: a task of a
/// loop, for which others wait).
pub fn passing(bytes: usize, may_wait: bool) -> Passing {
    static ONE: Mutex<()> = Mutex::new(());
    let mut held = GLOBAL.empty(Class::Io);
    let mut alone = None;
    let start = Instant::now();
    while held.grow(bytes, None, &mut |_| 0).is_err() {
        if !may_wait || PASSING.with(Cell::get) || start.elapsed() > PASSING_WAIT {
            break;
        }
        alone = match ONE.try_lock() {
            Ok(one) => Some(one),
            Err(std::sync::TryLockError::Poisoned(one)) => Some(one.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => None,
        };
        if alone.is_some() {
            PASSING.with(|p| p.set(true));
            break;
        }
        std::thread::sleep(WAIT);
    }
    Passing { _held: held, alone }
}

/// The process' pool (its limit: `BICRAFT_MEMORY_LIMIT`, or [`set_limit`]).
pub fn global() -> &'static Pool {
    &GLOBAL
}

/// The process' limit (`None`: nothing is counted).
pub fn limit() -> Option<usize> {
    GLOBAL.limit()
}

/// Sets the process' limit (`None`: none), overriding `BICRAFT_MEMORY_LIMIT` (hosts embedding
/// BIcraft, tests).
pub fn set_limit(limit: Option<usize>) {
    GLOBAL.set_limit(limit);
}

/// Whether the evaluations of this process are watched ([`Watch`]).
static WATCHED: AtomicBool = AtomicBool::new(false);

/// Whether this process answers others than its own user ([`watch_evaluations`]).
static SERVES: AtomicBool = AtomicBool::new(false);

/// What the process held before the first evaluation it is watched for: the program itself, no part of the limit.
static IDLE: AtomicU64 = AtomicU64::new(0);

/// Whether [`IDLE`] is known.
static IDLE_SEEN: AtomicBool = AtomicBool::new(false);

/// From now on what the evaluations allocate without a reservation (a list, a text, a table in the
/// making) counts against the limit too: a server's start, whose callers are not its own user. The programs of one user are
/// watched since [`follow_system`].
pub fn watch_evaluations() {
    WATCHED.store(true, Ordering::Relaxed);
    if !SERVES.swap(true, Ordering::Relaxed) {
        IDLE_SEEN.store(true, Ordering::Relaxed);
        IDLE.store(allocated_bytes().unwrap_or(0), Ordering::Relaxed);
    }
}

/// The limit of a server: what it sizes the files it reads by.
pub fn served_limit() -> Option<usize> {
    SERVES.load(Ordering::Relaxed).then(limit).flatten()
}

/// The limit when the evaluations are watched.
fn watched_limit() -> Option<usize> {
    WATCHED.load(Ordering::Relaxed).then(limit).flatten()
}

/// What a process may hold beyond `limit` without being refused anything: what the allocator keeps to serve the next
/// question, which costs time to give back and to ask for again. The margin of a deployment holds it
/// (docs/dev/memory-and-files.md, "What a server holds beyond its limit").
fn tolerated(limit: usize) -> usize {
    limit / 4
}

/// Whether the evaluations are watched and the process holds as much as the limit, reserved or not: what is
/// freed is then given back at once, however short the work was.
pub fn is_pressed() -> bool {
    watched_limit().is_some_and(|limit| GLOBAL.look_beside().is_some_and(|held| held >= limit))
}

/// How often a [`Watch`] looks at the process' memory, and how long the threads asked to give back what they keep are
/// waited for.
const WATCH_EVERY: Duration = Duration::from_millis(5);
const SETTLES: u32 = 4;
/// Bytes asked for at once before which the process' memory is looked at: some tens of microseconds.
const LARGE: usize = 8 << 20;
/// The least time between two such askings.
const ASKED_EVERY: Duration = Duration::from_millis(20);

impl Pool {
    /// The limit that what the process really holds counts against, if any: the one that follows the machine, there so that
    /// the system does not end the process, or the one its evaluations are watched under.
    fn held_against(&self) -> Option<usize> {
        match self.limit_from() {
            (limit, true) => limit,
            _ => watched_limit(),
        }
    }

    /// Looks at what the process holds, the program itself apart, and at what of it is neither reserved nor [`tolerated`]. `None`: neither watched nor under a
    /// limit that follows the machine, or the system does not tell.
    fn look_beside(&self) -> Option<usize> {
        // (the process' memory is the global pool's: those of tests hold none)
        if !std::ptr::eq(self, &GLOBAL) {
            return None;
        }
        let limit = self.held_against()?;
        let held = allocated_bytes()?.saturating_sub(IDLE.load(Ordering::Relaxed));
        let held = usize::try_from(held).unwrap_or(usize::MAX);
        let beside = held
            .saturating_sub(self.used.load(Ordering::Relaxed))
            .saturating_sub(tolerated(limit));
        self.beside.store(beside, Ordering::Relaxed);
        Some(held)
    }

    /// Has what was freed given back to the system until `want` bytes less are held beside what is reserved, as long as that
    /// brings something: how many less there are.
    fn settle(&self, want: usize) -> usize {
        let before = self.beside.load(Ordering::Relaxed);
        if before == 0 || self.look_beside().is_none() {
            return 0;
        }
        // (asked a moment ago, there is no more to give back: whoever is refused again and again does not have the pages of
        // everybody cleared again and again)
        static ASKED: Mutex<Option<Instant>> = Mutex::new(None);
        let now = Instant::now();
        let asked = ASKED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .replace(now)
            .is_some_and(|last| now.duration_since(last) < ASKED_EVERY);
        if asked {
            return before.saturating_sub(self.beside.load(Ordering::Relaxed));
        }
        give_back_everywhere();
        let mut gone = 0;
        for _ in 0..SETTLES {
            self.look_beside();
            gone = before.saturating_sub(self.beside.load(Ordering::Relaxed));
            if gone >= want {
                break;
            }
            std::thread::sleep(WATCH_EVERY / SETTLES);
        }
        gone
    }
}

/// What the evaluations of a process hold beyond what is reserved, looked at as they go: it takes room of the limit, once for
/// all of them. Counts nothing in a library ([`follow_system`], [`watch_evaluations`]), without a limit, or where the system does not tell the process'
/// memory.
#[must_use]
pub struct Watch {
    class: Class,
    next: Instant,
}

/// The [`Watch`]es there are.
static WATCHES: AtomicUsize = AtomicUsize::new(0);

impl Drop for Watch {
    fn drop(&mut self) {
        WATCHES.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Where nothing says how the allocator gives back ([`set_give_back`]: Windows, macOS), what it keeps of the evaluations that
/// ended is no part of the limit for the next one: it cannot be asked for, and everything after a large question would be
/// refused, with nothing reserved. So it is under the limit of a server and under one that follows the machine, whose window
/// and graphics driver hold memory too. Called as the first of the evaluations running begins.
fn begin_from_what_stays() {
    if GIVE_BACK.get().is_some() || GLOBAL.held_against().is_none() {
        return;
    }
    idle_now();
}

/// What the process holds now without a reservation is the program itself.
fn idle_now() {
    if let Some(held) = allocated_bytes() {
        let reserved = GLOBAL.used.load(Ordering::Relaxed) as u64;
        IDLE.store(held.saturating_sub(reserved), Ordering::Relaxed);
        GLOBAL.beside.store(0, Ordering::Relaxed);
    }
}

/// Under a limit that someone chose for a program of their own, the window, the fonts and the model it opened before its first
/// evaluation take no room of it: the limit is that of the questions. (The limit that follows the machine is that of all the process holds.)
fn begin_from_the_program() {
    if let (Some(_), false) = GLOBAL.limit_from()
        && WATCHED.load(Ordering::Relaxed)
        && !IDLE_SEEN.swap(true, Ordering::Relaxed)
    {
        idle_now();
    }
}

impl Watch {
    pub fn start(class: Class) -> Watch {
        if WATCHES.fetch_add(1, Ordering::Relaxed) == 0 {
            begin_from_what_stays();
            begin_from_the_program();
        }
        Watch {
            class,
            next: Instant::now(),
        }
    }

    /// Looks at what the process holds; refused when it is over the limit once what was freed is given back.
    pub fn check(&mut self) -> Result<(), Refused> {
        let Some(limit) = watched_limit() else {
            return Ok(());
        };
        let now = Instant::now();
        if now < self.next {
            return Ok(());
        }
        self.next = now.checked_add(WATCH_EVERY).unwrap_or(now);
        let most = limit.saturating_add(tolerated(limit));
        let over = |held: usize| held.checked_sub(most).filter(|over| *over > 0);
        let Some(want) = GLOBAL.look_beside().and_then(over) else {
            return Ok(());
        };
        GLOBAL.settle(want);
        if GLOBAL.look_beside().and_then(over).is_none() {
            return Ok(());
        }
        // (what is kept for later gives way to what is asked now)
        GLOBAL.empty(self.class).grow(want, None, &mut |_| 0)
    }

    /// Whether `bytes` about to be allocated at once fit, beside what was allocated so far.
    pub fn room(&mut self, bytes: usize) -> Result<(), Refused> {
        if watched_limit().is_none() {
            return Ok(());
        }
        self.next = Instant::now();
        self.check()?;
        GLOBAL.empty(self.class).grow(bytes, None, &mut |_| 0)
    }
}

/// Gives the process the machine's limit when none is chosen: three quarters of
/// [`holdable_bytes`], the rest for what is not counted, looked at again as the process works, so that
/// what other programs take and give back counts. No limit where the system does not say
/// what the process may use. What the evaluations really hold is looked at from now on, under this limit or one that
/// someone chose ([`Watch`]). Called once by the programs as they start.
pub fn follow_system() {
    WATCHED.store(true, Ordering::Relaxed);
    GLOBAL.set_fallback(system_memory_bytes().map(three_quarters));
    GLOBAL.follow(|| holdable_bytes().map(three_quarters));
}

fn three_quarters(b: u64) -> usize {
    usize::try_from(b / 4 * 3).unwrap_or(usize::MAX)
}

/// The process' counters.
pub fn stats() -> Stats {
    GLOBAL.stats()
}

/// The process' peak resident memory in bytes, where the system reports it without `unsafe`
/// code (Linux: `VmHWM` in `/proc/self/status`); `None` elsewhere.
pub fn process_peak_bytes() -> Option<u64> {
    status_kib("VmHWM:").map(|k| k.saturating_mul(1024))
}

/// The process' resident memory in bytes now (Linux: `VmRSS`; Windows and macOS: what the
/// `memory-stats` crate reads); `None` elsewhere.
pub fn process_resident_bytes() -> Option<u64> {
    #[cfg(any(windows, target_os = "macos"))]
    let bytes = memory_stats::memory_stats().map(|m| m.physical_mem as u64);
    #[cfg(not(any(windows, target_os = "macos")))]
    let bytes = status_kib("VmRSS:").map(|k| k.saturating_mul(1024));
    bytes
}

/// What a [`Watch`] looks at: the resident memory, on Windows the memory committed, which an allocation
/// takes before it is written and which runs out first.
fn allocated_bytes() -> Option<u64> {
    #[cfg(windows)]
    let bytes = memory_stats::memory_stats().map(|m| m.virtual_mem as u64);
    // (the pages of files, the program's own, are the system's to take back)
    #[cfg(not(windows))]
    let bytes = status_kib("RssAnon:")
        .map(|k| k.saturating_mul(1024))
        .or_else(process_resident_bytes);
    bytes
}

/// The memory this process may use, where the system says it: the least of the
/// machine's physical memory (`MemTotal` in `/proc/meminfo`), of the limits of the process' own
/// cgroup and of those above it (cgroup v2 `memory.max`, cgroup v1 `memory.limit_in_bytes`), and of the
/// address space it may have (`ulimit -v`). On Windows the physical memory, or what the process may commit when that is
/// less; on macOS the physical memory. `None` elsewhere.
pub fn system_memory_bytes() -> Option<u64> {
    memory_now().0
}

/// The memory this process holds, and what it could take now beside the other programs: what the
/// machine has available, its swap space included (`/proc/meminfo`), and what its cgroup and those
/// above it have left, the pages of files they would give back included. On Windows the memory available and the page
/// files, up to what may still be committed; on macOS what is neither used, wired nor compressed, and part of what can be
/// (`machine.rs`). At most
/// [`system_memory_bytes`], at least a sixteenth of it, for the questions that need little; `None` where
/// the system does not say.
pub fn holdable_bytes() -> Option<u64> {
    memory_now().1
}

/// [`system_memory_bytes`] and [`holdable_bytes`], as this system says them.
fn memory_now() -> (Option<u64>, Option<u64>) {
    #[cfg(any(windows, target_os = "macos"))]
    let now = {
        let held = allocated_bytes();
        #[cfg(windows)]
        let room = machine::read().map(machine::Windows::room);
        #[cfg(target_os = "macos")]
        let room = machine::read().map(|m| m.room(held.unwrap_or(0)));
        (room.map(|r| r.all), holdable(room, held))
    };
    #[cfg(not(any(windows, target_os = "macos")))]
    let now = memory_seen(&|p| std::fs::read_to_string(p).ok());
    now
}

/// What a process that holds `held` may hold in `room`: never so little that a small question is refused.
fn holdable(room: Option<Room>, held: Option<u64>) -> Option<u64> {
    room.zip(held)
        .map(|(r, held)| held.saturating_add(r.left).clamp(r.all / 16, r.all))
}

/// What the system says of the memory, by the name of each number and where it is read, then what follows from it: for
/// who looks at them on a machine (`examples/memory_seen.rs`).
pub fn numbers_seen() -> Vec<(&'static str, Option<u64>)> {
    let mut seen = Vec::new();
    #[cfg(windows)]
    {
        let m = machine::read();
        seen.extend([
            ("physical memory (ullTotalPhys)", m.map(|m| m.physical)),
            ("available (ullAvailPhys)", m.map(|m| m.physical_left)),
            ("may be committed (ullTotalPageFile)", m.map(|m| m.commit)),
            ("left to commit (ullAvailPageFile)", m.map(|m| m.commit_left)),
        ]);
    }
    #[cfg(target_os = "macos")]
    {
        let m = machine::read();
        seen.extend([
            ("physical memory (hw.memsize)", m.map(|m| m.physical)),
            (
                "used: internal - purgeable + wired + compressor",
                m.map(|m| m.used),
            ),
            ("pageable: active + inactive + free", m.map(|m| m.pageable)),
            ("free swap space (vm.swapusage)", m.map(|m| m.swap_left)),
        ]);
    }
    seen.extend([
        ("resident memory of the process", process_resident_bytes()),
        ("held by the process, as counted", allocated_bytes()),
        ("the process may use", system_memory_bytes()),
        ("the process may hold now", holdable_bytes()),
    ]);
    seen
}

/// Refuses `bytes` more that would take the process past what it may hold now ([`holdable_bytes`]) but for a
/// thirty-second, whatever is reserved: for what grows beside memory that is not counted. Nothing is refused under no limit,
/// nor where the system does not say.
pub fn fits_in_fact(bytes: usize) -> Result<(), String> {
    if limit().is_none() {
        return Ok(());
    }
    match (holdable_bytes(), allocated_bytes()) {
        (Some(may), Some(held)) if is_past(may, held, bytes) => {
            let text = |n: u64| size_text(usize::try_from(n).unwrap_or(usize::MAX));
            Err(format!(
                "{MACHINE} {} for BIcraft now, which holds {} of it and needs {} more",
                text(may),
                text(held),
                size_text(bytes)
            ))
        }
        _ => Ok(()),
    }
}

/// Whether a process that holds `held` bytes of the `may` it could has no room for `bytes` more, a thirty-second left
/// for the system's own accounts.
fn is_past(may: u64, held: u64, bytes: usize) -> bool {
    held.saturating_add(bytes as u64) > may.saturating_sub(may / 32)
}

/// The number after `name` on a line of `text`.
#[cfg(any(test, not(any(windows, target_os = "macos"))))]
fn field(text: &str, name: &str) -> Option<u64> {
    text.lines()
        .find_map(|l| l.strip_prefix(name))
        .and_then(|rest| rest.split_whitespace().next()?.parse().ok())
}

/// [`system_memory_bytes`] and [`holdable_bytes`] from the files `read` gives.
#[cfg(any(test, not(any(windows, target_os = "macos"))))]
fn memory_seen(read: &dyn Fn(&str) -> Option<String>) -> (Option<u64>, Option<u64>) {
    let kib = |text: &str, name: &str| field(text, name).map(|k| k.saturating_mul(1024));
    let machine = read("/proc/meminfo").unwrap_or_default();
    let mut all = kib(&machine, "MemTotal:");
    let mut left = kib(&machine, "MemAvailable:")
        .map(|there| there.saturating_add(kib(&machine, "SwapFree:").unwrap_or(0)));
    let least = |of: &mut Option<u64>, n: u64| *of = Some(of.map_or(n, |o| o.min(n)));
    // `0::/a/b` (v2), `4:memory:/a/b` (v1). In a container the path may be the host's, absent from
    // the files seen here: the root's, always looked at, are then the container's own.
    let own = read("/proc/self/cgroup").unwrap_or_default();
    let path_of = |v2: bool| {
        own.lines()
            .filter_map(|l| {
                let (_, rest) = l.split_once(':')?;
                rest.split_once(':')
            })
            .find(|(names, _)| {
                if v2 {
                    names.is_empty()
                } else {
                    names.split(',').any(|n| n == "memory")
                }
            })
            .map_or("", |(_, path)| path)
    };
    // the limit, what is used, and the names of the pages of files in it that would be given back
    let versions = [
        (
            "/sys/fs/cgroup",
            ["memory.max", "memory.current"],
            ["inactive_file ", "active_file "],
            path_of(true),
        ),
        (
            "/sys/fs/cgroup/memory",
            ["memory.limit_in_bytes", "memory.usage_in_bytes"],
            ["total_inactive_file ", "total_active_file "],
            path_of(false),
        ),
    ];
    for (mount, [max, current], files, path) in versions {
        let mut at = path.trim_end_matches('/');
        loop {
            let number =
                |file: &str| -> Option<u64> { read(&format!("{mount}{at}/{file}"))?.trim().parse().ok() };
            // an "unlimited" v1 limit is a huge number near i64::MAX
            if let Some(limit) = number(max).filter(|b| *b > 0 && *b < (1u64 << 60)) {
                least(&mut all, limit);
                if let Some(used) = number(current) {
                    let stat = read(&format!("{mount}{at}/memory.stat")).unwrap_or_default();
                    let given_back = files
                        .iter()
                        .filter_map(|n| field(&stat, n))
                        .fold(0, u64::saturating_add);
                    least(&mut left, limit.saturating_sub(used.saturating_sub(given_back)));
                }
            }
            match at.rfind('/') {
                Some(i) => at = at.get(..i).unwrap_or_default(),
                None => break,
            }
        }
    }
    if let Some(space) = read("/proc/self/limits").and_then(|t| field(&t, "Max address space")) {
        least(&mut all, space);
    }
    let held = read("/proc/self/status").and_then(|t| kib(&t, "RssAnon:"));
    let room = all.zip(left).map(|(all, left)| Room { all, left });
    (all, holdable(room, held))
}

fn status_kib(field: &str) -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/status").ok()?;
    text.lines()
        .find_map(|l| l.strip_prefix(field))
        .and_then(|rest| rest.trim().trim_end_matches("kB").trim().parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn pool(limit: Option<usize>) -> &'static Pool {
        let p: &'static Pool = Box::leak(Box::new(Pool::new()));
        p.set_limit(limit);
        p
    }

    #[test]
    fn a_refused_query_is_served_first_with_what_the_others_leave() {
        let p = pool(Some(1000));
        met_others();
        drop(p.enter_query());
        assert!(!met_others(), "alone: asked again it would be refused again");
        // two queries of other threads, which hold nothing yet
        let elsewhere = || std::thread::spawn(move || p.enter_query()).join().unwrap();
        let others = [elsewhere(), elsewhere()];
        let one = p.enter_query();
        let mut held = p.empty(Class::Query);
        assert!(held.grow(800, Some(800), &mut |_| 0).is_err());
        drop(one);
        assert!(met_others() && !met_others());
        let turn = p.first(&mut || false).unwrap();
        let one = p.enter_query();
        assert!(is_first() && p.has_first() && p.others_run());
        held.grow(800, Some(800), &mut |_| 0).unwrap();
        assert!(p.first(&mut || false).is_none(), "it is already");
        // the others share a quarter, whatever is free: they do not take what it waits for; the next one waits until its
        // caller leaves, or the first has ended
        let (gone, caller_gone) = std::sync::mpsc::channel();
        let waits = std::thread::spawn(move || {
            let mut other = p.empty(Class::Query);
            let more = other.grow(150, Some(150), &mut |_| 0).is_err();
            let less = other.grow(50, Some(50), &mut |_| 0).is_ok();
            drop(other);
            let mut looks = 0;
            let left = p.first(&mut || {
                looks += 1;
                looks > 2
            });
            gone.send(()).unwrap();
            (
                more,
                less,
                left.is_none(),
                looks,
                p.first(&mut || false).is_some(),
            )
        });
        // (however slow this machine is to give that thread its looks)
        caller_gone.recv().unwrap();
        std::thread::sleep(WAIT * 3);
        assert!(!waits.is_finished());
        drop((held, one, turn));
        assert_eq!(waits.join().unwrap(), (true, true, true, 3, true));
        drop(others);
        assert_eq!((p.stats().active_queries, p.stats().used), (0, 0));
        assert!(!p.has_first() && !is_first());
    }

    #[test]
    fn a_query_inside_of_another_does_not_wait_to_be_first() {
        let p = pool(Some(1000));
        let _outer = p.enter_query();
        assert!(p.first(&mut || false).is_none());
        assert!(!p.has_first());
    }

    /// Without room for it, what has to be done all the same is done by one thread at a time (G961).
    #[test]
    fn one_at_a_time_goes_on_without_room() {
        set_limit(Some(100));
        let first = passing(1000, true);
        // (inside of itself, or in a task others wait for, it waits for nobody)
        drop(passing(1000, true));
        assert_eq!(
            std::thread::spawn(|| passing(1000, false).alone.is_none())
                .join()
                .ok(),
            Some(true)
        );
        let (tell, told) = std::sync::mpsc::channel();
        let next = std::thread::spawn(move || {
            let one = passing(1000, true);
            let _ = tell.send(());
            one.alone.is_some()
        });
        assert!(told.recv_timeout(WAIT * 20).is_err(), "two at once");
        drop(first);
        assert!(next.join().unwrap());
        // what fits waits for nobody and is counted
        let fits = passing(60, true);
        assert_eq!((stats().used, fits.alone.is_none()), (60, true));
        drop(fits);
        assert_eq!(stats().used, 0);
        set_limit(None);
    }

    #[test]
    fn bytes_parse_with_binary_suffixes() {
        assert_eq!(parse_bytes("300M"), Ok(Some(300 << 20)));
        assert_eq!(parse_bytes(" 2g "), Ok(Some(2 << 30)));
        assert_eq!(parse_bytes("1_000"), Ok(Some(1000)));
        assert_eq!(parse_bytes("64KiB"), Ok(Some(64 << 10)));
        assert_eq!(parse_bytes("1MB"), Ok(Some(1 << 20)));
        assert_eq!(parse_bytes("0"), Ok(None));
        assert_eq!(parse_bytes("unlimited"), Ok(None));
        assert_eq!(parse_bytes(""), Ok(None));
        assert!(parse_bytes("lots").is_err());
        assert!(parse_bytes("-5M").is_err());
        assert!(parse_bytes("99999999999T").is_err());
        assert!(parse_bytes("M").is_err());
    }

    #[test]
    fn without_a_limit_nothing_is_counted() {
        let p = pool(None);
        let r = p.reserve(Class::Query, usize::MAX).unwrap();
        assert_eq!(r.bytes(), 0);
        assert_eq!(p.stats().used, 0);
        let mut k = p.empty(Class::Kept);
        k.set(1 << 30);
        assert_eq!(k.bytes(), 0);
        let _t = p.enter_query();
        assert_eq!(p.stats().active_queries, 0);
    }

    #[test]
    fn reservations_count_until_dropped_and_refusals_change_nothing() {
        let p = pool(Some(1000));
        let a = p.reserve(Class::Kept, 600).unwrap();
        let e = p.reserve(Class::Query, 500).unwrap_err();
        assert_eq!(e.used, 600);
        assert_eq!(e.limit, 1000);
        assert!(e.to_string().contains("memory limit of 1000 bytes"), "{e}");
        assert_eq!(p.stats().used, 600);
        assert_eq!(p.stats().refused, 1);
        let mut b = p.reserve(Class::Query, 400).unwrap();
        assert_eq!(p.stats().used, 1000);
        assert_eq!(p.stats().peak, 1000);
        assert!(b.grow(1, None, &mut |_| 0).is_err());
        b.shrink_to(100);
        assert_eq!(p.stats().used, 700);
        assert_eq!(p.stats().class(Class::Query), 100);
        drop(a);
        drop(b);
        let s = p.stats();
        assert_eq!((s.used, s.by_class), (0, [0; 4]));
    }

    #[test]
    fn forced_bytes_count_beyond_the_limit_and_block_until_released() {
        let p = pool(Some(100));
        let mut k = p.empty(Class::Kept);
        k.set(150);
        assert_eq!(p.stats().used, 150);
        assert!(p.reserve(Class::Io, 1).is_err());
        k.set(50);
        assert!(p.reserve(Class::Io, 50).is_ok());
    }

    struct Freer {
        held: Mutex<Option<Reservation>>,
        calls: AtomicUsize,
    }

    impl Evictor for Freer {
        fn evict(&self, _want: usize) -> usize {
            self.calls.fetch_add(1, Ordering::Relaxed);
            match self.held.lock().unwrap().take() {
                Some(r) => r.bytes(),
                None => 0,
            }
        }
    }

    /// What sessions keep gives way to all that is missing, what the process holds beside what is reserved included: asked for less,
    /// they let go of a part and what was asked was refused.
    #[test]
    fn what_is_held_beside_is_asked_of_the_others_too() {
        /// Lets go of what it is asked for and no more.
        struct Exact(Mutex<Reservation>);
        impl Evictor for Exact {
            fn evict(&self, want: usize) -> usize {
                let mut held = self.0.lock().unwrap();
                let before = held.bytes();
                held.shrink_to(before.saturating_sub(want));
                before - held.bytes()
            }
        }
        let p = pool(Some(1_000));
        let kept: Arc<dyn Evictor> = Arc::new(Exact(Mutex::new(p.reserve(Class::Kept, 600).unwrap())));
        p.register(Arc::downgrade(&kept));
        p.beside.store(300, Ordering::Relaxed);
        let own = p.reserve(Class::Query, 500).unwrap();
        assert_eq!(
            p.stats().used,
            700,
            "all the room there is, and no more given up than that"
        );
        let e = p.reserve(Class::Query, 900).unwrap_err().to_string();
        assert!(e.contains("300 bytes more held by the program"), "{e}");
        drop(own);
    }

    #[test]
    fn eviction_comes_first_local_then_others_and_background_gets_none() {
        let p = pool(Some(1000));
        let other = Arc::new(Freer {
            held: Mutex::new(Some(p.reserve(Class::Kept, 500).unwrap())),
            calls: AtomicUsize::new(0),
        });
        let weak: Weak<dyn Evictor> = Arc::downgrade(&(other.clone() as Arc<dyn Evictor>));
        p.register(weak);
        let mut mine = Some(p.reserve(Class::Kept, 300).unwrap());
        // background: refused without eviction (500 + 300 + 100 > 750)
        assert!(p.reserve(Class::Background, 100).is_err());
        assert_eq!(other.calls.load(Ordering::Relaxed), 0);
        // a query of 400: the local step frees 300, enough
        let mut q = p.empty(Class::Query);
        let local_called = AtomicBool::new(false);
        q.grow(400, Some(400), &mut |_| {
            local_called.store(true, Ordering::Relaxed);
            mine.take().map_or(0, |r| r.bytes())
        })
        .unwrap();
        assert!(local_called.load(Ordering::Relaxed));
        assert_eq!(other.calls.load(Ordering::Relaxed), 0);
        // 300 more: nothing local, the other session frees its 500
        q.grow(300, Some(700), &mut |_| 0).unwrap();
        assert_eq!(other.calls.load(Ordering::Relaxed), 1);
        assert_eq!(p.stats().used, 700);
        // nothing left to free: refused, nothing changed
        assert!(q.grow(400, Some(1100), &mut |_| 0).is_err());
        assert_eq!(p.stats().used, 700);
        assert!(p.stats().evictions >= 2);
        drop(q);
        assert_eq!(p.stats().used, 0);
    }

    #[test]
    fn queries_share_what_the_kept_data_leaves() {
        let p = pool(Some(1000));
        let _kept = p.reserve(Class::Kept, 200).unwrap();
        let t1 = p.enter_query();
        let mut a = p.empty(Class::Query);
        // alone: all of what is left
        a.grow(700, Some(700), &mut |_| 0).unwrap();
        a.shrink_to(300);
        let t2 = p.enter_query();
        assert_eq!(p.stats().active_queries, 2);
        // two queries: 400 each
        let mut b = p.empty(Class::Query);
        let e = b.grow(450, Some(450), &mut |_| 0).unwrap_err();
        assert_eq!(e.share, Some((400, 2)));
        assert!(e.to_string().contains("share"), "{e}");
        b.grow(400, Some(400), &mut |_| 0).unwrap();
        assert!(a.grow(150, Some(450), &mut |_| 0).is_err());
        a.grow(100, Some(400), &mut |_| 0).unwrap();
        drop(t2);
        drop(b);
        assert_eq!(p.stats().active_queries, 1);
        a.grow(400, Some(800), &mut |_| 0).unwrap();
        drop(t1);
        drop(a);
        assert_eq!(p.stats().class(Class::Query), 0);
        assert_eq!(p.stats().active_queries, 0);
    }

    #[test]
    fn concurrent_reservations_never_pass_the_limit() {
        let p = pool(Some(10_000));
        let over = AtomicBool::new(false);
        std::thread::scope(|s| {
            for t in 0..8usize {
                let over = &over;
                s.spawn(move || {
                    let mut held = Vec::new();
                    for i in 0..2000usize {
                        if let Ok(r) = p.reserve(Class::Query, 1 + (i * 7 + t) % 300) {
                            held.push(r);
                        }
                        if p.stats().used > 10_000 {
                            over.store(true, Ordering::Relaxed);
                        }
                        if held.len() > 5 {
                            drop(held.remove(0));
                        }
                    }
                });
            }
        });
        assert!(!over.load(Ordering::Relaxed));
        assert!(p.stats().peak <= 10_000);
        assert_eq!(p.stats().used, 0);
    }

    #[test]
    fn the_limit_can_be_lifted_and_set_again() {
        let p = pool(Some(10));
        assert_eq!(p.limit(), Some(10));
        p.set_limit(None);
        assert_eq!(p.limit(), None);
        p.set_limit(Some(0));
        assert_eq!(p.limit(), None);
        p.follow_environment();
        assert_eq!(p.limit(), None, "a test pool ignores the environment");
    }

    #[test]
    fn the_process_memory_reads_where_the_system_has_it() {
        assert_eq!(process_peak_bytes().is_some(), cfg!(target_os = "linux"));
        if cfg!(any(target_os = "linux", target_os = "macos", windows)) {
            assert!(process_resident_bytes().unwrap() > 0);
            let before = allocated_bytes().unwrap();
            let kept = std::hint::black_box(vec![1u8; 200 << 20]);
            assert!(allocated_bytes().unwrap() > before + (100 << 20));
            drop(kept);
        }
    }

    /// What this system says holds together: the numbers a maintainer looks at with `examples/memory_seen.rs`.
    #[test]
    fn the_system_says_what_the_process_may_hold() {
        let known = cfg!(any(target_os = "linux", target_os = "macos", windows));
        assert_eq!(holdable_bytes().is_some(), known, "{:?}", numbers_seen());
        if let (Some(all), Some(may)) = memory_now() {
            assert!(
                all > (64 << 20) && may <= all && may >= all / 16,
                "{:?}",
                numbers_seen()
            );
        }
    }

    /// A computer of 8 GB of which other programs hold 5, whatever its system: BIcraft still has most of the 3 GB there are,
    /// and never less than a small question needs when they hold everything.
    #[test]
    fn a_computer_of_8_gb_with_5_taken_leaves_room_to_work_on_each_system() {
        const GB: u64 = 1 << 30;
        let held = GB / 4;
        let windows = |left: u64| {
            machine::Windows {
                physical: 8 * GB,
                physical_left: left,
                commit: 9 * GB,
                commit_left: left + GB / 2,
            }
            .room()
        };
        let mac = |left: u64| {
            machine::Mac {
                physical: 8 * GB,
                used: 8 * GB - left,
                pageable: left,
                swap_left: 0,
            }
            .room(held)
        };
        let linux = |left: u64| Room { all: 8 * GB, left };
        let systems: [&dyn Fn(u64) -> Room; 3] = [&windows, &mac, &linux];
        for (i, room) in systems.iter().enumerate() {
            let limit = |left: u64| three_quarters(holdable(Some(room(left)), Some(held)).unwrap()) as u64;
            assert!(limit(3 * GB) > 2 * GB, "{i}: {}", limit(3 * GB));
            assert!(limit(3 * GB) < 3 * GB + held, "{i}: {}", limit(3 * GB));
            assert!(limit(0) >= 8 * GB / 16 / 4 * 3, "{i}: {}", limit(0));
            assert!(limit(GB) < limit(3 * GB), "{i}: what the others take counts");
        }
    }

    #[test]
    fn the_machines_limit_gives_way_to_a_chosen_one() {
        let p = pool(None);
        p.follow_environment();
        p.set_fallback(Some(1000));
        assert_eq!((p.limit(), p.chosen()), (Some(1000), None));
        let e = p.reserve(Class::Io, 1001).unwrap_err();
        assert!(Refused::is_of_the_machine(&e.to_string()), "{e}");
        p.set_limit(Some(10));
        assert_eq!((p.limit(), p.chosen()), (Some(10), Some(10)));
        let e = p.reserve(Class::Io, 11).unwrap_err();
        assert!(!Refused::is_of_the_machine(&e.to_string()), "{e}");
        // no limit asked for: none, whatever the machine
        p.set_limit(None);
        assert_eq!((p.limit(), p.chosen()), (None, None));
        assert!(matches!(EnvLimit::parse("unlimited"), EnvLimit::Unlimited));
        assert!(matches!(EnvLimit::parse("0"), EnvLimit::Unlimited));
        assert!(matches!(EnvLimit::parse(" "), EnvLimit::Unset));
        assert!(matches!(EnvLimit::parse("lots"), EnvLimit::Unset));
        assert!(matches!(EnvLimit::parse("1K"), EnvLimit::Bytes(1024)));
    }

    /// What the system gives, from the files of a machine, of a container and of nested groups.
    #[test]
    fn the_least_limit_above_the_process_counts() {
        let gives = |files: &[(&str, &str)]| {
            memory_seen(&|p: &str| files.iter().find(|(n, _)| *n == p).map(|(_, t)| (*t).to_string())).0
        };
        let machine = ("/proc/meminfo", "MemTotal:       8 kB\nMemFree: 1 kB\n");
        assert_eq!(gives(&[]), None);
        assert_eq!(gives(&[machine]), Some(8192));
        // v2: its own group has no limit, the one above has
        let v2 = ("/proc/self/cgroup", "0::/user/app\n");
        assert_eq!(
            gives(&[
                machine,
                v2,
                ("/sys/fs/cgroup/user/app/memory.max", "max\n"),
                ("/sys/fs/cgroup/user/memory.max", "4096\n"),
            ]),
            Some(4096)
        );
        // v1, the group's own limit under a looser one, and one above the machine's memory
        let v1 = ("/proc/self/cgroup", "5:cpu:/x\n4:memory:/a/b\n0::/\n");
        let of = |file: &'static str, n: &'static str| (file, n);
        let own = of("/sys/fs/cgroup/memory/a/b/memory.limit_in_bytes", "2048");
        let above = of("/sys/fs/cgroup/memory/a/memory.limit_in_bytes", "3000");
        let root = of(
            "/sys/fs/cgroup/memory/memory.limit_in_bytes",
            "9223372036854771712",
        );
        assert_eq!(gives(&[machine, v1, own, above, root]), Some(2048));
        assert_eq!(gives(&[machine, v1, root]), Some(8192));
        // a container that sees its group at the root, its path being the host's
        let inside = of("/sys/fs/cgroup/memory/memory.limit_in_bytes", "1024");
        assert_eq!(gives(&[machine, v1, inside]), Some(1024));
    }

    /// What the process could still take: what the other programs leave of the machine, of its container
    /// and of its address space, the pages of files that would be given back counted as free.
    #[test]
    fn what_other_programs_take_is_not_the_process_to_hold() {
        let gives = |files: &[(&str, &str)]| {
            memory_seen(&|p: &str| files.iter().find(|(n, _)| *n == p).map(|(_, t)| (*t).to_string()))
        };
        let held = ("/proc/self/status", "VmRSS:  300 kB\nRssAnon:  200 kB\n");
        let free = (
            "/proc/meminfo",
            "MemTotal: 8000 kB\nMemAvailable: 7000 kB\nSwapFree: 0 kB\n",
        );
        let taken = (
            "/proc/meminfo",
            "MemTotal: 8000 kB\nMemAvailable: 1000 kB\nSwapFree: 0 kB\n",
        );
        let swap = (
            "/proc/meminfo",
            "MemTotal: 8000 kB\nMemAvailable: 1000 kB\nSwapFree: 500 kB\n",
        );
        let kb = |n: u64| Some(n * 1024);
        assert_eq!(gives(&[held, free]), (kb(8000), kb(7200)));
        assert_eq!(gives(&[held, taken]), (kb(8000), kb(1200)));
        assert_eq!(gives(&[held, swap]), (kb(8000), kb(1700)));
        // never so little that a small question is refused
        let nothing = ("/proc/meminfo", "MemTotal: 8000 kB\nMemAvailable: 0 kB\n");
        assert_eq!(gives(&[held, nothing]), (kb(8000), kb(500)));
        // a container of 4 MB where others hold 3 MB, half of it pages of files
        let groups: [&[(&str, &str)]; 2] = [
            &[
                ("/proc/self/cgroup", "0::/app\n"),
                ("/sys/fs/cgroup/app/memory.max", "4096000\n"),
                ("/sys/fs/cgroup/app/memory.current", "3072000\n"),
                (
                    "/sys/fs/cgroup/app/memory.stat",
                    "anon 1536000\ninactive_file 1024000\nactive_file 512000\n",
                ),
            ],
            &[
                ("/proc/self/cgroup", "4:memory:/app\n"),
                ("/sys/fs/cgroup/memory/app/memory.limit_in_bytes", "4096000\n"),
                ("/sys/fs/cgroup/memory/app/memory.usage_in_bytes", "3072000\n"),
                (
                    "/sys/fs/cgroup/memory/app/memory.stat",
                    "inactive_file 1\ntotal_inactive_file 1024000\ntotal_active_file 512000\n",
                ),
            ],
        ];
        for group in groups {
            let files = [&[held, free], group].concat();
            assert_eq!(gives(&files), (Some(4_096_000), Some(200 * 1024 + 2_560_000)));
        }
        // `ulimit -v`
        let space = (
            "/proc/self/limits",
            "Limit  Soft  Hard\nMax address space  2048000  unlimited  bytes\n",
        );
        assert_eq!(gives(&[held, free, space]), (Some(2_048_000), Some(2_048_000)));
        let none = (
            "/proc/self/limits",
            "Max address space  unlimited  unlimited  bytes\n",
        );
        assert_eq!(gives(&[held, free, none]), (kb(8000), kb(7200)));
    }

    /// A limit that follows the machine is looked at again as reservations are made; one that someone sets
    /// stays.
    #[test]
    fn a_limit_that_follows_the_machine_changes_with_it() {
        static NOW: AtomicUsize = AtomicUsize::new(1000);
        let p = pool(None);
        p.follow_environment();
        p.set_fallback(Some(5000));
        p.follow(|| Some(NOW.load(Ordering::Relaxed)));
        assert_eq!(p.limit(), Some(1000));
        let held = p.reserve(Class::Io, 600).unwrap();
        NOW.store(500, Ordering::Relaxed);
        let again = || p.next_look.store(0, Ordering::Relaxed);
        again();
        let e = p.reserve(Class::Io, 100).unwrap_err();
        assert_eq!((e.limit, e.used), (500, 600));
        NOW.store(2000, Ordering::Relaxed);
        again();
        drop(p.reserve(Class::Io, 1000).unwrap());
        drop(held);
        p.set_limit(Some(700));
        NOW.store(100, Ordering::Relaxed);
        again();
        drop(p.reserve(Class::Io, 700).unwrap());
    }

    #[test]
    fn a_part_past_the_memory_there_is_does_not_fit() {
        let mib = |n: u64| n << 20;
        assert!(!is_past(mib(1024), mib(640), 340 << 20));
        assert!(is_past(mib(1024), mib(700), 340 << 20));
        assert!(is_past(mib(1024), mib(10), usize::MAX));
    }
}
