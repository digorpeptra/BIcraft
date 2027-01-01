//! The worker pool every parallel scan runs on (`docs/dev/engine.md`, "The worker pool").
//!
//! Starting and joining threads per scan costs about 1.8 ms for 20 threads on Windows (0.2 ms on
//! Linux), more than a whole scan of a million rows takes. The workers are therefore started once
//! per process, on first use, and stay parked between scans; waking them costs tens of
//! microseconds. The pool is `rayon-core`'s (its `unsafe` stays inside that crate; this crate
//! keeps `forbid(unsafe_code)`), and nothing else in the workspace names it: every parallel loop
//! goes through [`run`], [`map`] or [`each`], so the pool can be swapped without touching a
//! kernel.
//!
//! - **Teams**: a loop has a team of workers to itself, one less than the scan threads
//!   (`BICRAFT_SCAN_THREADS`, else the available parallelism), since the thread that starts a scan
//!   works too. Two queries at once have a team each, started when first needed, and the system
//!   shares the processors between them: with one team for all, the tasks of a short query stayed in
//!   the queue until the long scan in front of them ended. The more loops run, the fewer workers
//!   the next one takes ([`helpers`]).
//! - **Tasks by turns**: the threads of a loop take its tasks from a counter, so tasks of unequal
//!   cost are shared as they end, however many there are.
//! - **Awake between loops**: a query is a chain of loops with little between them. A worker that
//!   ends one looks for the next for [`LINGER`] before it parks, and the caller waits for the last
//!   tasks without parking either: a wake-up costs tens of microseconds on a virtual machine.
//! - **Background pool**: a thread marked by [`set_background`] (the aggregation build's) runs
//!   its tasks on a small pool of its own, so a background job never queues work in front of a
//!   query's.
//! - **No waiting under a lock**: a value made once ([`Once`]) by a task of a loop is made without the
//!   workers ([`alone`]). They may all wait for it, and the loop that makes it would wait for them.
//! - A task that panics is caught: the loop reports a failure (`false` / `None`) and the panic
//!   goes no further. The pool's threads never die of it.
//! - **Stopped from outside**: the loops started under a [`Stop`] end when it says so, after the task each
//!   thread is in ([`stoppable`], [`look`]). A loop that is not whole gives nothing to its caller: the stack
//!   unwinds to [`stoppable`], so that no part of a table is taken for the table, nor kept by anybody.
//! - When a pool cannot be started (the system refuses threads), the tasks run on scoped threads
//!   started for the call, as before the pool.

use bicraft_env::seams::{Around, Seam, is_drawn};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

thread_local! {
    /// Threads of the background pool when this thread's loops go there ([`set_background`]).
    static BACKGROUND: Cell<Option<usize>> = const { Cell::new(None) };
    /// The team this thread works for: its nested loops go to the same one.
    static TEAM: Cell<Option<usize>> = const { Cell::new(None) };
    /// Whether this worker is already awake between two loops ([`linger`]).
    static LINGERING: Cell<bool> = const { Cell::new(false) };
    /// The loops this worker is inside of.
    static LOOPS: Cell<u32> = const { Cell::new(0) };
    /// Whether the loops this thread starts stay on it ([`alone`]).
    static ALONE: Cell<bool> = const { Cell::new(false) };
    /// When the question this thread answers began ([`question`]).
    static BEGUN: Cell<Option<Instant>> = const { Cell::new(None) };
    /// What may stop this thread's loops ([`stoppable`]).
    static STOP: RefCell<Option<Stop>> = const { RefCell::new(None) };
}

/// Says when the work done under it is to end: its caller left, its time is over.
#[derive(Clone)]
pub struct Stop(Arc<Told>);

struct Told {
    /// It was: whoever looks next need not ask.
    told: AtomicBool,
    ask: Box<dyn Fn() -> bool + Send + Sync>,
}

impl Stop {
    /// Stops once `ask` says so, whichever thread asks; it is asked between any two tasks, so it answers in some
    /// tens of nanoseconds.
    pub fn when(ask: impl Fn() -> bool + Send + Sync + 'static) -> Stop {
        Stop(Arc::new(Told {
            told: AtomicBool::new(false),
            ask: Box::new(ask),
        }))
    }

    /// Whether it says to stop, for a loop on threads of its own that ends early by itself.
    pub fn is_told(&self) -> bool {
        if self.0.told.load(Ordering::Relaxed) {
            return true;
        }
        let told = (self.0.ask)();
        if told {
            self.0.told.store(true, Ordering::Relaxed);
        }
        told
    }
}

/// The work was stopped before its end ([`stoppable`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stopped;

/// Puts back the [`Stop`] it replaced when dropped.
struct Under(Option<Stop>);

impl Under {
    fn enter(stop: Option<Stop>) -> Under {
        Under(STOP.with(|s| s.replace(stop)))
    }
}

impl Drop for Under {
    fn drop(&mut self) {
        STOP.with(|s| s.replace(self.0.take()));
    }
}

/// `f`, whose loops, and whatever else asks [`look`], end when `stop` says so. What `f` holds then is dropped as
/// it is: what it leaves to others is to be whole at each loop. Any other panic goes on.
///
/// Where a panic ends the process (the browser), nothing stops before its end.
pub fn stoppable<R>(stop: Stop, f: impl FnOnce() -> R) -> Result<R, Stopped> {
    if cfg!(not(panic = "unwind")) {
        return Ok(f());
    }
    let made = {
        let _under = Under::enter(Some(stop));
        catch_unwind(AssertUnwindSafe(f))
    };
    made.or_else(|why| match why.downcast::<Stopped>() {
        Ok(stopped) => Err(*stopped),
        Err(other) => resume_unwind(other),
    })
}

/// `f` whole, whatever would stop it: for what leaves something half done if it does not end.
pub fn unstopped<R>(f: impl FnOnce() -> R) -> R {
    let _under = Under::enter(None);
    f()
}

/// What may stop this thread now. (Nothing while it unwinds: what is dropped then ends its own loops.)
fn stop_now() -> Option<Stop> {
    STOP.with(|s| s.borrow().clone())
        .filter(|_| !std::thread::panicking())
}

/// Ends the work here if it is to stop ([`stoppable`]): for a loop on one thread that takes long, every some
/// thousands of its steps.
pub fn look() {
    if stopped() && !std::thread::panicking() {
        // (no message and no hook, as a panic would have)
        resume_unwind(Box::new(Stopped));
    }
}

/// Whether the work here is to stop.
fn stopped() -> bool {
    STOP.with(|s| s.borrow().as_ref().is_some_and(Stop::is_told))
}

/// Teams of workers for the loops of queries running at once. Past them a loop runs on its own
/// thread: the processors have more than enough to do.
const TEAMS: usize = 8;
/// How long a worker looks for the next loop before it parks, and a caller for its workers' end.
const LINGER: Duration = Duration::from_micros(80);

static POOLS: [OnceLock<Option<rayon_core::ThreadPool>>; TEAMS] = [const { OnceLock::new() }; TEAMS];
/// The workers of each team awake between two loops ([`linger`]).
static AWAKE: [AtomicUsize; TEAMS] = [const { AtomicUsize::new(0) }; TEAMS];
/// The teams a loop holds now.
static HELD: [AtomicBool; TEAMS] = [const { AtomicBool::new(false) }; TEAMS];
static BACKGROUND_POOL: OnceLock<Option<rayon_core::ThreadPool>> = OnceLock::new();

/// Sends the parallel loops started from this thread to the background pool, sized for
/// `threads` threads in all (the calling thread included) when this call creates it; `None`
/// sends them back to the foreground pool.
pub fn set_background(threads: Option<usize>) {
    BACKGROUND.with(|b| b.set(threads.map(|n| n.clamp(1, 256))));
}

/// Whether this thread's loops go to the background pool.
pub fn is_background() -> bool {
    BACKGROUND.with(Cell::get).is_some()
}

/// The machine's scan threads for the whole process ([`bicraft_env::threads::processors`]).
pub(crate) fn process_threads() -> usize {
    bicraft_env::threads::processors()
}

fn build(
    name: String,
    workers: usize,
    background: Option<usize>,
    team: Option<usize>,
) -> Option<rayon_core::ThreadPool> {
    bicraft_mem::set_workers_give_back(workers_give_back);
    rayon_core::ThreadPoolBuilder::new()
        .num_threads(workers.max(1))
        .thread_name(move |i| format!("bicraft-{name}-{i}"))
        // a task that starts a loop of its own (nested) stays in the same pool
        .start_handler(move |_| {
            BACKGROUND.with(|b| b.set(background));
            TEAM.with(|t| t.set(team));
        })
        .build()
        .ok()
}

/// The teams whose workers are to give back what they keep once their loop ends ([`workers_give_back`]).
static OWING: [AtomicBool; TEAMS] = [const { AtomicBool::new(false) }; TEAMS];

/// Asks every worker to give back to the system what the allocator keeps of what it freed ([`bicraft_mem::give_back`]):
/// each thread keeps its own, a parked one as long as nothing wakes it (G961). A team at work does it once its loop has
/// ended. Nobody waits for them.
fn workers_give_back() {
    for team in 0..TEAMS {
        let (Some(held), Some(owing)) = (HELD.get(team), OWING.get(team)) else {
            continue;
        };
        owing.store(true, Ordering::Release);
        if !held.load(Ordering::Acquire) {
            pay_back(team);
        }
    }
}

/// Has the workers of `team` give back what they keep, when they were asked to.
fn pay_back(team: usize) {
    let owed = OWING.get(team).is_some_and(|o| o.swap(false, Ordering::AcqRel));
    // (a team that never ran keeps nothing)
    if let Some(Some(Some(pool))) = POOLS.get(team).filter(|_| owed).map(OnceLock::get) {
        pool.spawn_broadcast(|_| bicraft_mem::give_back());
    }
}

/// A team held by a loop, given back when it ends.
struct Hold(usize);

impl Hold {
    /// A team no loop holds, the first ones first: their workers may still be awake.
    fn free() -> Option<Hold> {
        let team = HELD.iter().position(|h| !h.swap(true, Ordering::Acquire))?;
        TEAM.with(|t| t.set(Some(team)));
        Some(Hold(team))
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        TEAM.with(|t| t.set(None));
        if let Some(h) = HELD.get(self.0) {
            h.store(false, Ordering::Release);
        }
        if OWING.get(self.0).is_some_and(|o| o.load(Ordering::Relaxed)) {
            pay_back(self.0);
        }
    }
}

/// The workers of a loop beside its caller when `loops` run at once, it included, on `threads`
/// threads: all of them alone, then a share of them, none when each thread has a loop already.
fn helpers(threads: usize, loops: usize) -> usize {
    if loops > threads {
        return 0;
    }
    threads.saturating_sub(1).div_ceil(loops.max(1))
}

/// Whether questions of several people come to this process ([`share`]).
static SHARED: AtomicBool = AtomicBool::new(false);
/// The questions running ([`question`]), and when one last began beside another, in milliseconds since [`EPOCH`].
static ASKING: AtomicUsize = AtomicUsize::new(0);
static BESIDE: AtomicU64 = AtomicU64::new(0);
static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);
/// A question that has run for this long is a long one.
const LONG: Duration = Duration::from_millis(200);
/// How long a long question leaves a processor to the others after one of them came.
const LEAVES_FOR: u64 = 1_000;

/// From now on a long question leaves one processor to the short ones that come beside it: a server's, whose readers
/// would wait for the time the system gives them among its threads. Alone, it has them all.
pub fn share() {
    SHARED.store(true, Ordering::Relaxed);
}

/// Milliseconds since [`EPOCH`], from 1.
fn now_ms() -> u64 {
    u64::try_from(EPOCH.elapsed().as_millis()).map_or(u64::MAX, |n| n.saturating_add(1))
}

/// `f`, one question: its loops know how long it has run. Inside another, it is that one's.
pub fn question<R>(f: impl FnOnce() -> R) -> R {
    struct Asked;
    impl Drop for Asked {
        fn drop(&mut self) {
            BEGUN.with(|b| b.set(None));
            ASKING.fetch_sub(1, Ordering::Relaxed);
        }
    }
    if !SHARED.load(Ordering::Relaxed) || BEGUN.with(Cell::get).is_some() {
        return f();
    }
    if ASKING.fetch_add(1, Ordering::Relaxed) > 0 {
        BESIDE.store(now_ms(), Ordering::Relaxed);
    }
    BEGUN.with(|b| b.set(Some(Instant::now())));
    let _asked = Asked;
    f()
}

/// The workers of the next loop of this thread, of the `few` it would have: one less for a long question others came beside.
fn left_to_others(few: usize) -> usize {
    let long = BEGUN.with(Cell::get).is_some_and(|t| t.elapsed() >= LONG);
    let beside = || {
        let at = BESIDE.load(Ordering::Relaxed);
        at > 0 && now_ms().saturating_sub(at) < LEAVES_FOR
    };
    if few >= 2 && long && beside() {
        few.saturating_sub(1)
    } else {
        few
    }
}

/// Rows read by a loop on one thread: it [`look`]s every some tens of thousands of them.
#[inline]
pub fn read(rows: usize) {
    const EVERY: usize = 1 << 16;
    thread_local! {
        static READ: Cell<usize> = const { Cell::new(0) };
    }
    let n = READ.with(Cell::get).saturating_add(rows);
    READ.with(|r| r.set(if n < EVERY { n } else { 0 }));
    if n >= EVERY {
        look();
    }
}

/// The steps of a loop or of a sort on one thread, some of which [`look`].
#[derive(Default)]
pub struct Looks(Cell<u32>);

impl Looks {
    /// Steps between two looks: some tens of microseconds of the shortest.
    const EVERY: u32 = 1 << 13;

    /// One more step.
    #[inline]
    pub fn step(&self) {
        let n = self.0.get().wrapping_add(1);
        self.0.set(n);
        if n.is_multiple_of(Looks::EVERY) {
            look();
        }
    }
}

/// A loop on one thread over the rows of a table, or as many things, that [`look`]s as it goes ([`Looks`]).
pub trait Looking: Iterator + Sized {
    fn looking(self) -> impl Iterator<Item = Self::Item> {
        let looks = Looks::default();
        self.inspect(move |_| looks.step())
    }
}

impl<I: Iterator> Looking for I {}

/// Asks every worker there is for `f`, once it has nothing else to do: what each thread keeps for itself
/// (its allocator's freed memory) it alone can give back. Returns at once.
pub fn on_each_worker(f: fn()) {
    let made = POOLS.iter().chain([&BACKGROUND_POOL]).filter_map(OnceLock::get);
    for pool in made.flatten() {
        pool.spawn_broadcast(move |_| f());
    }
}

/// Runs `task(i)` for every `i` in `0..n`, in parallel: the calling thread runs `task(0)`, then takes
/// the others by turns with the workers. Returns when all are done; `false` when one of them
/// panicked. Told to stop ([`stoppable`]), it does not return.
pub fn run(n: usize, task: impl Fn(usize) + Sync) -> bool {
    run_dyn(n, &task)
}

/// [`run`], compiled once: the scopes, spawns and panic guards below would otherwise be generated
/// again in every crate for each closure given to [`run`], [`map`] and [`each`]. The price is one
/// indirect call per task, against the microseconds it takes to hand a task to a worker.
fn run_dyn(n: usize, task: &(dyn Fn(usize) + Sync)) -> bool {
    let Some(stop) = stop_now() else {
        return run_whole(n, task);
    };
    let made = run_whole(n, &|i| {
        if !stop.is_told() {
            // (a worker's own loops stop as well)
            let _under = Under::enter(Some(stop.clone()));
            task(i);
        }
    });
    // (some of the tasks may not have run)
    look();
    made
}

fn run_whole(n: usize, task: &(dyn Fn(usize) + Sync)) -> bool {
    let failed = AtomicBool::new(false);
    let around = Around::here();
    let one = |i: usize| {
        if catch_unwind(AssertUnwindSafe(|| around.run(|| task(i)))).is_err() {
            failed.store(true, Ordering::Relaxed);
        }
    };
    // (counted work is the calling thread's: one thread is then that one alone, `count.rs`)
    let counted = cfg!(feature = "count-work") && super::configured_threads() <= 1;
    let alone = counted || is_alone();
    if n <= 1 || alone {
        (0..n).for_each(one);
        return !failed.load(Ordering::Relaxed);
    }
    if let Some(threads) = BACKGROUND.with(Cell::get) {
        let pool = BACKGROUND_POOL
            .once(|| build("bg".into(), threads.saturating_sub(1), Some(threads), None))
            .as_ref();
        by_turns(pool, threads.saturating_sub(1).max(1), n, &one);
    } else {
        let nested = TEAM.with(Cell::get);
        let hold = if nested.is_none() { Hold::free() } else { None };
        match nested.or(hold.as_ref().map(|h| h.0)) {
            Some(team) => {
                let threads = process_threads();
                let loops = HELD.iter().filter(|h| h.load(Ordering::Relaxed)).count();
                let workers = threads.saturating_sub(1);
                let start = || build(format!("scan-{team}"), workers, None, Some(team));
                let few = left_to_others(helpers(threads, loops));
                let pool = POOLS.get(team).filter(|_| few > 0);
                by_turns(pool.and_then(|p| p.once(start).as_ref()), few, n, &one);
            }
            None => (0..n).for_each(one),
        }
        drop(hold);
    }
    !failed.load(Ordering::Relaxed)
}

/// Runs `one(i)` for `i` in `0..n` on the calling thread and `helpers` workers of `pool`, on threads
/// started for the call when it could not be.
fn by_turns(pool: Option<&rayon_core::ThreadPool>, helpers: usize, n: usize, one: &(dyn Fn(usize) + Sync)) {
    let helpers = helpers.min(n.saturating_sub(1));
    let next = AtomicUsize::new(1);
    let turns = || {
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= n {
                return;
            }
            one(i);
            // (the loops the tasks start hand theirs to this worker too; not while it is inside
            // one of those, whose caller may hold what another task waits for)
            if LOOPS.with(Cell::get) == 1 {
                rayon_core::yield_now();
            }
        }
    };
    let own = || {
        one(0);
        turns();
    };
    if helpers == 0 {
        own();
    } else if let Some(p) = pool {
        let left = AtomicUsize::new(helpers);
        let help = || {
            let outer = LOOPS.with(|l| l.replace(l.get().saturating_add(1)));
            turns();
            LOOPS.with(|l| l.set(outer));
            if outer == 0 {
                stay_awake();
            }
            left.fetch_sub(1, Ordering::Release);
        };
        p.in_place_scope(|sc| {
            let mut hi = helpers;
            while hi > 0 {
                let lo = hi / 2;
                let help = &help;
                sc.spawn(move |sc| fan(sc, lo, hi, help));
                hi = lo;
            }
            own();
            let ended = Instant::now();
            while left.load(Ordering::Acquire) > 0 && ended.elapsed() < LINGER {
                std::thread::yield_now();
            }
        });
    } else {
        std::thread::scope(|sc| {
            for _ in 0..helpers {
                // (the threads that start do all the tasks)
                if bicraft_env::threads::let_go_in(sc, std::thread::Builder::new(), turns).is_err() {
                    break;
                }
            }
            own();
        });
    }
}

/// Runs `help` once for each of `lo..hi`: hands the upper half to another worker, again and again,
/// then runs it itself. Each woken worker wakes the next ones, so starting `n` workers takes about
/// log2(n) wake-ups in a row instead of `n` (a wake-up costs ~70 µs in a WSL 2 VM).
fn fan<'s, F: Fn() + Sync>(sc: &rayon_core::Scope<'s>, lo: usize, mut hi: usize, help: &'s F) {
    while hi.saturating_sub(lo) > 1 {
        let mid = lo + (hi - lo) / 2;
        sc.spawn(move |sc| fan(sc, mid, hi, help));
        hi = mid;
    }
    help();
}

/// Keeps this worker of a team awake once its task ends ([`linger`]).
fn stay_awake() {
    if TEAM.with(Cell::get).is_some() && !LINGERING.with(Cell::get) {
        rayon_core::spawn(linger);
    }
}

/// Runs the tasks of the loops that come until none has for [`LINGER`].
fn linger() {
    // (met by a worker that waits for a nested loop's end, it would hold it up)
    if LOOPS.with(Cell::get) > 0 || LINGERING.with(|l| l.replace(true)) {
        return;
    }
    let awake = TEAM.with(Cell::get).and_then(|t| AWAKE.get(t));
    if let Some(a) = awake {
        a.fetch_add(1, Ordering::Relaxed);
    }
    let mut last = Instant::now();
    while last.elapsed() < LINGER {
        match rayon_core::yield_now() {
            Some(rayon_core::Yield::Executed) => last = Instant::now(),
            _ => std::thread::yield_now(),
        }
    }
    if let Some(a) = awake {
        a.fetch_sub(1, Ordering::Relaxed);
    }
    LINGERING.with(|l| l.set(false));
}

/// Whether a short loop of `steps` steps of a few nanoseconds is worth sharing: when it is as long as
/// waking a worker, or the workers are awake.
fn worth(steps: usize) -> bool {
    if super::configured_threads() <= 1 {
        return false;
    }
    if is_drawn() {
        return true;
    }
    let team = TEAM.with(Cell::get).unwrap_or(0);
    let awake = || AWAKE.get(team).is_some_and(|a| a.load(Ordering::Relaxed) > 0);
    steps >= super::rows_per_thread().saturating_mul(2) || awake()
}

/// Whether this thread runs a task of a loop, or the background's.
pub fn is_inside() -> bool {
    TEAM.with(Cell::get).is_some() || is_background()
}

/// Whether the loops this thread starts stay on it ([`alone`]).
pub(crate) fn is_alone() -> bool {
    ALONE.with(Cell::get)
}

/// A cell filled the first time it is read. The one way to fill a [`OnceLock`] by a closure in this crate and the
/// engine: the `clippy.toml` of each refuses `get_or_init`.
pub trait Once<T> {
    /// The value of the cell, made by `make` when there is none. Whoever comes meanwhile waits.
    ///
    /// When a task of a loop makes it, those who wait may be all the workers a loop of `make` would wait for, and
    /// a worker that waits for its loop takes other tasks, which may ask for the same value: the question would
    /// never end (G863). `make` then runs its loops on this thread ([`alone`]). A thread outside every loop makes
    /// it with a team of its own, whose workers wait for nothing else.
    ///
    /// Whoever waits still [`look`]s: it leaves when its caller does or its time is over, whatever holds the maker. When
    /// the maker leaves or fails, one of those who wait makes it.
    fn once(&self, make: impl FnOnce() -> T) -> &T;
}

impl<T> Once<T> for OnceLock<T> {
    fn once(&self, make: impl FnOnce() -> T) -> &T {
        if let Some(made) = self.get() {
            return made;
        }
        // (its place, for as long as somebody borrows it)
        let cell = std::ptr::from_ref(self).cast::<()>().addr();
        let mut make = Some(make);
        loop {
            {
                let _making = Making::enter(cell, || self.get().is_some());
                if self.get().is_none()
                    && let Some(make) = make.take()
                {
                    // (nobody else fills it meanwhile)
                    let _ = self.set(if is_inside() { alone(make) } else { make() });
                }
            }
            if let Some(made) = self.get() {
                return made;
            }
        }
    }
}

/// How long who waits for a value somebody makes goes without a [`look`].
const LOOK_EVERY: Duration = Duration::from_millis(20);

/// The cells being filled now ([`Once`]), by their place. The standard cell has no wait with a limit.
static CELLS: (Mutex<BTreeSet<usize>>, Condvar) = (Mutex::new(BTreeSet::new()), Condvar::new());

/// The one that fills a cell, until dropped; `None`: it was filled while this one waited.
struct Making(Option<usize>);

impl Making {
    /// Waits for whoever fills `cell`, until it is `filled`, or ends the work here ([`look`]).
    fn enter(cell: usize, filled: impl Fn() -> bool) -> Making {
        let (cells, ended) = &CELLS;
        let mut making = cells.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if filled() {
                return Making(None);
            }
            if making.insert(cell) {
                return Making(Some(cell));
            }
            (making, _) = ended
                .wait_timeout(making, LOOK_EVERY)
                .unwrap_or_else(PoisonError::into_inner);
            if stopped() {
                drop(making);
                look();
                making = cells.lock().unwrap_or_else(PoisonError::into_inner);
            }
        }
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        let Some(cell) = self.0 else { return };
        let (cells, ended) = &CELLS;
        cells.lock().unwrap_or_else(PoisonError::into_inner).remove(&cell);
        ended.notify_all();
    }
}

/// `f`, whose loops run on this thread alone: for what is done while other tasks may wait for this one, such as
/// under a lock they take.
pub fn alone<R>(f: impl FnOnce() -> R) -> R {
    struct Before(bool);
    impl Drop for Before {
        fn drop(&mut self) {
            ALONE.with(|a| a.set(self.0));
        }
    }
    let _before = Before(ALONE.with(|a| a.replace(true)));
    f()
}

/// The shortest of a few loops of two empty tasks, in nanoseconds, measured each time: what
/// handing work to one parked worker and waiting for it costs on this machine (a few µs on
/// Windows, ~120 µs in a WSL 2 VM). The first loop, which may start the pool, is not counted.
pub fn wake_round_trip_ns() -> u64 {
    run(2, |_| {});
    (0..8)
        .map(|_| {
            let t = std::time::Instant::now();
            run(2, |_| {});
            u64::try_from(t.elapsed().as_nanos()).unwrap_or(u64::MAX)
        })
        .min()
        .unwrap_or(0)
}

/// `task(i)` for every `i` in `0..n`, in parallel ([`run`]), the results in order of `i`;
/// `None` when a task panicked.
pub fn map<T: Send>(n: usize, task: impl Fn(usize) -> T + Sync) -> Option<Vec<T>> {
    let slots: Vec<Mutex<Option<T>>> = (0..n).map(|_| Mutex::new(None)).collect();
    let ok = run(n, |i| {
        let v = task(i);
        if let Some(Ok(mut s)) = slots.get(i).map(Mutex::lock) {
            *s = Some(v);
        }
    });
    if !ok {
        return None;
    }
    slots.into_iter().map(|s| s.into_inner().ok().flatten()).collect()
}

/// Entries of a [`table`] one task makes: some tens of microseconds of work.
/// Whole words of bits: [`super::Distinct::groups_of_codes`] reads them so.
const TABLE_PART: Seam = Seam::new("scan::pool::TABLE_PART", 1 << 14).of(64);

/// `f(i)` for every `i` in `0..n`: in parallel when they are many, such as a table over the values
/// of a column of millions, which takes one thread as long as the scan it is made for takes them
/// all.
pub fn table<T: Copy + Default + Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    filled(n, |from, part| {
        for (o, i) in part.iter_mut().zip(from..) {
            *o = f(i);
        }
    })
}

/// [`table`], a part at a time: `fill(from, part)` writes the entries `from..` into `part`.
pub fn filled<T: Copy + Default + Send>(n: usize, fill: impl Fn(usize, &mut [T]) + Sync) -> Vec<T> {
    filled_and(n, 0, fill)
}

/// [`filled`], with room for `more` entries after them: one more would double a list of millions.
pub fn filled_and<T: Copy + Default + Send>(
    n: usize,
    more: usize,
    fill: impl Fn(usize, &mut [T]) + Sync,
) -> Vec<T> {
    let mut out = vec![T::default(); n.saturating_add(more)];
    out.truncate(n);
    if n >= 2 * TABLE_PART.get() && worth(n) {
        let parts: Vec<Mutex<&mut [T]>> = out.chunks_mut(TABLE_PART.get()).map(Mutex::new).collect();
        let done = map(parts.len(), |p| {
            let mut part = parts.get(p)?.lock().ok()?;
            fill(p.saturating_mul(TABLE_PART.get()), &mut part);
            Some(())
        });
        drop(parts);
        if done.is_some_and(|d| d.iter().all(Option::is_some)) {
            return out;
        }
    }
    for (p, part) in out.chunks_mut(TABLE_PART.get()).enumerate() {
        look();
        fill(p.saturating_mul(TABLE_PART.get()), part);
    }
    out
}

/// Slots folded one after the other below which it takes less than waking a worker.
const FOLDED: Seam = Seam::new("scan::pool::FOLDED", 1 << 15);
/// Slots of a part of [`parts`].
const PART: Seam = Seam::new("scan::pool::PART", 1 << 12);

/// `f(from, part)` over the parts of `v`, each of the slots `from..`: in parallel when `times`
/// passes over them make it long enough. `None`: a task failed.
pub fn parts<T: Send>(v: &mut [T], times: usize, f: impl Fn(usize, &mut [T]) + Sync) -> Option<()> {
    let steps = v.len().saturating_mul(times);
    if steps < FOLDED.get() || v.len() <= PART.get() || !worth(steps) {
        for (i, part) in v.chunks_mut(PART.get()).enumerate() {
            look();
            f(i.saturating_mul(PART.get()), part);
        }
        return Some(());
    }
    each(v.chunks_mut(PART.get()).collect(), |i, part| {
        f(i.saturating_mul(PART.get()), part)
    })
    .then_some(())
}

/// [`parts`] of two vectors at once, cut alike.
pub(crate) fn parts_of_two<A: Send, B: Send>(
    a: &mut [A],
    b: &mut [B],
    times: usize,
    f: impl Fn(usize, (&mut [A], &mut [B])) + Sync,
) -> Option<()> {
    let mut both: Vec<_> = a.chunks_mut(PART.get()).zip(b.chunks_mut(PART.get())).collect();
    let steps = both.len().saturating_mul(PART.get()).saturating_mul(times);
    if steps < FOLDED.get() || both.len() <= 1 || !worth(steps) {
        for (i, two) in both.drain(..).enumerate() {
            look();
            f(i.saturating_mul(PART.get()), two);
        }
        return Some(());
    }
    each(both, |i, two| f(i.saturating_mul(PART.get()), two)).then_some(())
}

/// Elements joined below which one thread does it.
const JOINED: Seam = Seam::new("scan::pool::JOINED", 1 << 15).of(2);

/// The elements of `parts` one part after the other, copied on the pool when they are many: the pages
/// of the new vector, touched for the first time, cost more than the copy.
pub fn concat<T: Copy + Default + Send + Sync>(parts: &[impl AsRef<[T]> + Sync]) -> Vec<T> {
    let n: usize = parts.iter().map(|p| p.as_ref().len()).sum();
    let serial = || {
        let mut out = Vec::with_capacity(n);
        parts.iter().for_each(|p| out.extend_from_slice(p.as_ref()));
        out
    };
    if n < JOINED.get() || !worth(n) {
        return serial();
    }
    let mut out = vec![T::default(); n];
    let mut rest = out.as_mut_slice();
    let mut pieces = Vec::new();
    for p in parts {
        for from in p.as_ref().chunks(JOINED.get() / 2) {
            let (to, after) = std::mem::take(&mut rest).split_at_mut(from.len());
            pieces.push((to, from));
            rest = after;
        }
    }
    match each(pieces, |_, (to, from)| to.copy_from_slice(from)) {
        true => out,
        // a failed worker (never a partial answer)
        false => serial(),
    }
}

/// [`concat`] of lists that are given: one alone is given back, not copied.
pub fn joined<T: Copy + Default + Send + Sync>(mut parts: Vec<Vec<T>>) -> Vec<T> {
    match parts.len() {
        1 => parts.pop().unwrap_or_default(),
        _ => concat(&parts),
    }
}

/// Rows of a part of [`fill_rows`].
const ROWS: Seam = Seam::new("scan::pool::ROWS", 1 << 12);

/// Fills the rows of `width` elements that make `out`, `f(i, row)` the `i`-th: in parallel when they
/// are many.
pub fn fill_rows<T: Send>(out: &mut [T], width: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let width = width.max(1);
    let rows = |part: usize, out: &mut [T]| {
        for (i, row) in (part.saturating_mul(ROWS.get())..).zip(out.chunks_mut(width)) {
            if i.is_multiple_of(ROWS.get()) {
                look();
            }
            f(i, row);
        }
    };
    let part = width.saturating_mul(ROWS.get());
    if out.len() < part.saturating_mul(2) || !worth(out.len()) {
        rows(0, out);
        return;
    }
    if !each(out.chunks_mut(part).collect(), rows) {
        // a failed worker: every row again on this thread (never a partial answer)
        rows(0, out);
    }
}

/// Elements sorted by one task.
const SORTED: Seam = Seam::new("scan::pool::SORTED", 1 << 14);

/// Bytes [`sort`] takes beside a list of `n` elements while it sorts it.
pub fn sort_bytes<T>(n: usize) -> usize {
    if n < 2 * SORTED.get() {
        return 0;
    }
    // (the ranges hold it once more, with some room each)
    n.saturating_add(n / 4).saturating_mul(std::mem::size_of::<T>())
}

/// `v` in ascending order, as `sort_unstable` gives it: on the pool when it is long. The elements
/// are cut by sampled ones into ranges that follow one another, each sorted by one task (a sample
/// sort).
pub fn sort<T: Copy + Ord + Send + Sync>(v: &mut Vec<T>) {
    let threads = super::configured_threads();
    // (on one thread too it goes by ranges where something may stop it: between two of them)
    if v.len() < 2 * SORTED.get() || (threads <= 1 && stop_now().is_none()) {
        v.sort_unstable();
        return;
    }
    let ranges = v
        .len()
        .div_ceil(SORTED.get())
        .min(threads.saturating_mul(8))
        .min(256);
    let mut sample: Vec<T> = v
        .iter()
        .step_by((v.len() / (ranges * 16)).max(1))
        .copied()
        .collect();
    sample.sort_unstable();
    let step = sample.len().div_ceil(ranges).max(1);
    let cuts: Vec<T> = sample.into_iter().skip(step).step_by(step).collect();
    let share = v.len().div_ceil(threads.saturating_mul(4)).max(1);
    let shares: Vec<&[T]> = v.chunks(share).collect();
    let dealt = map(shares.len(), |i| {
        let own = shares.get(i).copied().unwrap_or(&[]);
        let each = own.len() / cuts.len().saturating_add(1);
        let mut out: Vec<Vec<T>> = Vec::new();
        out.resize_with(cuts.len().saturating_add(1), || {
            Vec::with_capacity(each + each / 8)
        });
        for x in own {
            if let Some(o) = out.get_mut(cuts.partition_point(|c| c <= x)) {
                o.push(*x);
            }
        }
        out
    });
    let Some(dealt) = dealt else {
        v.sort_unstable();
        return;
    };
    // (back where they were: the ranges hold them all)
    let of = |r: usize| dealt.iter().filter_map(move |d| d.get(r));
    let mut rest = v.as_mut_slice();
    let mut places = Vec::with_capacity(cuts.len().saturating_add(1));
    for r in 0..=cuts.len() {
        let n = of(r).map(Vec::len).sum::<usize>().min(rest.len());
        let (place, after) = std::mem::take(&mut rest).split_at_mut(n);
        places.push(place);
        rest = after;
    }
    let done = each(places, |r, place| {
        for (o, x) in place.iter_mut().zip(of(r).flatten()) {
            *o = *x;
        }
        place.sort_unstable();
    });
    if !done {
        // a failed worker: all of them again on this thread (never a part)
        for (o, x) in v.iter_mut().zip(dealt.iter().flatten().flatten()) {
            *o = *x;
        }
        v.sort_unstable();
    }
}

/// `task(i, item)` for every item of `items`, each moved to its task, in parallel ([`run`]);
/// `false` when a task panicked.
pub fn each<T: Send>(items: Vec<T>, task: impl Fn(usize, T) + Sync) -> bool {
    let slots: Vec<Mutex<Option<T>>> = items.into_iter().map(|t| Mutex::new(Some(t))).collect();
    run(slots.len(), |i| {
        let item = slots
            .get(i)
            .and_then(|s| s.lock().ok().and_then(|mut g| g.take()));
        if let Some(item) = item {
            task(i, item);
        }
    })
}

#[cfg(test)]
#[path = "pool_tests.rs"]
mod tests;
