//! The worker pool every parallel scan runs on (`docs/storage-engine.md`, "Worker pool").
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
//! - When a pool cannot be started (the system refuses threads), the tasks run on scoped threads
//!   started for the call, as before the pool.

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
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

/// The machine's scan threads for the whole process (`BICRAFT_SCAN_THREADS`, else the available
/// parallelism), at most 256.
pub(crate) fn process_threads() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.once(|| {
        bicraft_env::var("BICRAFT_SCAN_THREADS")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .filter(|n| *n >= 1)
            .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()))
            .min(256)
    })
}

fn build(
    name: String,
    workers: usize,
    background: Option<usize>,
    team: Option<usize>,
) -> Option<rayon_core::ThreadPool> {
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

/// Runs `task(i)` for every `i` in `0..n`, in parallel: the calling thread runs `task(0)`, then takes
/// the others by turns with the workers. Returns when all are done; `false` when one of them
/// panicked.
pub fn run(n: usize, task: impl Fn(usize) + Sync) -> bool {
    run_dyn(n, &task)
}

/// [`run`], compiled once: the scopes, spawns and panic guards below would otherwise be generated
/// again in every crate for each closure given to [`run`], [`map`] and [`each`]. The price is one
/// indirect call per task, against the microseconds it takes to hand a task to a worker.
fn run_dyn(n: usize, task: &(dyn Fn(usize) + Sync)) -> bool {
    let failed = AtomicBool::new(false);
    let one = |i: usize| {
        if catch_unwind(AssertUnwindSafe(|| task(i))).is_err() {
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
                let few = helpers(threads, loops);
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
    let team = TEAM.with(Cell::get).unwrap_or(0);
    let awake = || AWAKE.get(team).is_some_and(|a| a.load(Ordering::Relaxed) > 0);
    steps >= super::rows_per_thread().saturating_mul(2) || awake()
}

/// Whether this thread runs a task of a loop, or the background's.
pub(crate) fn is_inside() -> bool {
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
    fn once(&self, make: impl FnOnce() -> T) -> &T;
}

impl<T> Once<T> for OnceLock<T> {
    fn once(&self, make: impl FnOnce() -> T) -> &T {
        if let Some(made) = self.get() {
            return made;
        }
        #[allow(clippy::disallowed_methods)]
        self.get_or_init(|| if is_inside() { alone(make) } else { make() })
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
const TABLE_PART: usize = 1 << 14;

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
    if n >= 2 * TABLE_PART && worth(n) {
        let parts: Vec<Mutex<&mut [T]>> = out.chunks_mut(TABLE_PART).map(Mutex::new).collect();
        let done = map(parts.len(), |p| {
            let mut part = parts.get(p)?.lock().ok()?;
            fill(p.saturating_mul(TABLE_PART), &mut part);
            Some(())
        });
        drop(parts);
        if done.is_some_and(|d| d.iter().all(Option::is_some)) {
            return out;
        }
    }
    for (p, part) in out.chunks_mut(TABLE_PART).enumerate() {
        fill(p.saturating_mul(TABLE_PART), part);
    }
    out
}

/// Slots folded one after the other below which it takes less than waking a worker.
const FOLDED: usize = 1 << 15;
/// Slots of a part of [`parts`].
const PART: usize = 1 << 12;

/// `f(from, part)` over the parts of `v`, each of the slots `from..`: in parallel when `times`
/// passes over them make it long enough. `None`: a task failed.
pub fn parts<T: Send>(v: &mut [T], times: usize, f: impl Fn(usize, &mut [T]) + Sync) -> Option<()> {
    let steps = v.len().saturating_mul(times);
    if steps < FOLDED || v.len() <= PART || !worth(steps) {
        for (i, part) in v.chunks_mut(PART).enumerate() {
            f(i.saturating_mul(PART), part);
        }
        return Some(());
    }
    each(v.chunks_mut(PART).collect(), |i, part| {
        f(i.saturating_mul(PART), part)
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
    let mut both: Vec<_> = a.chunks_mut(PART).zip(b.chunks_mut(PART)).collect();
    let steps = both.len().saturating_mul(PART).saturating_mul(times);
    if steps < FOLDED || both.len() <= 1 || !worth(steps) {
        for (i, two) in both.drain(..).enumerate() {
            f(i.saturating_mul(PART), two);
        }
        return Some(());
    }
    each(both, |i, two| f(i.saturating_mul(PART), two)).then_some(())
}

/// Elements joined below which one thread does it.
const JOINED: usize = 1 << 15;

/// The elements of `parts` one part after the other, copied on the pool when they are many: the pages
/// of the new vector, touched for the first time, cost more than the copy.
pub fn concat<T: Copy + Default + Send + Sync>(parts: &[impl AsRef<[T]> + Sync]) -> Vec<T> {
    let n: usize = parts.iter().map(|p| p.as_ref().len()).sum();
    let serial = || {
        let mut out = Vec::with_capacity(n);
        parts.iter().for_each(|p| out.extend_from_slice(p.as_ref()));
        out
    };
    if n < JOINED || !worth(n) {
        return serial();
    }
    let mut out = vec![T::default(); n];
    let mut rest = out.as_mut_slice();
    let mut pieces = Vec::new();
    for p in parts {
        for from in p.as_ref().chunks(JOINED / 2) {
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
const ROWS: usize = 1 << 12;

/// Fills the rows of `width` elements that make `out`, `f(i, row)` the `i`-th: in parallel when they
/// are many.
pub fn fill_rows<T: Send>(out: &mut [T], width: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let width = width.max(1);
    let rows = |part: usize, out: &mut [T]| {
        for (i, row) in (part.saturating_mul(ROWS)..).zip(out.chunks_mut(width)) {
            f(i, row);
        }
    };
    let part = width.saturating_mul(ROWS);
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
const SORTED: usize = 1 << 14;

/// `v` in ascending order, as `sort_unstable` gives it: on the pool when it is long. The elements
/// are cut by sampled ones into ranges that follow one another, each sorted by one task (a sample
/// sort).
pub fn sort<T: Copy + Ord + Send + Sync>(v: &mut Vec<T>) {
    let threads = super::configured_threads();
    if v.len() < 2 * SORTED || threads <= 1 {
        v.sort_unstable();
        return;
    }
    let ranges = v.len().div_ceil(SORTED).min(threads.saturating_mul(8)).min(256);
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
        let mut out: Vec<Vec<T>> = vec![Vec::new(); cuts.len().saturating_add(1)];
        for x in shares.get(i).copied().unwrap_or(&[]) {
            if let Some(o) = out.get_mut(cuts.partition_point(|c| c <= x)) {
                o.push(*x);
            }
        }
        out
    });
    let done = dealt.and_then(|dealt| {
        let of = |r: usize| dealt.iter().filter_map(move |d| d.get(r));
        let mut out = v.clone();
        let mut rest = out.as_mut_slice();
        let mut places = Vec::with_capacity(cuts.len().saturating_add(1));
        for r in 0..=cuts.len() {
            let n = of(r).map(Vec::len).sum();
            let (place, after) = std::mem::take(&mut rest).split_at_mut_checked(n)?;
            places.push(place);
            rest = after;
        }
        each(places, |r, place| {
            for (o, x) in place.iter_mut().zip(of(r).flatten()) {
                *o = *x;
            }
            place.sort_unstable();
        })
        .then_some(out)
    });
    match done {
        Some(out) => *v = out,
        None => v.sort_unstable(),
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
