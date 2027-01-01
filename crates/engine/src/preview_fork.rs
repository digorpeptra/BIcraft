//! Concurrent evaluations on one session (`docs/dev/web-deployment.md`, "Concurrency").
//!
//! The preview state ([`State`]) is one mutex, held for a whole evaluation: its caches (decoded
//! columns, storage-engine caches, aggregations, memory accounting) are updated as the query
//! runs. When `bicraft-cli serve` runs read-only commands side by side on one session
//! (`Session::execute_shared`), a second evaluation would wait for the first. Instead it
//! **forks**:
//!
//! - **Main.** An evaluation that finds the state free takes it, as before: nothing else changes
//!   on that path. Whoever holds it publishes a [`Seed`] when what it holds changed (O(1) check;
//!   the seed is rebuilt only after new columns were read or the session changed).
//! - **Fork.** An evaluation that finds the state busy builds a private state from the seed: the
//!   opened backup, bicraft's own data snapshot, the model's registry and measure facts, its
//!   memory settings. The decoded columns are **weak** references, upgraded only when the fork
//!   reads them: the seed never keeps a column alive, so the memory budget can still evict any
//!   column no query holds. The relationships' code maps are inherited the same way: one costs a
//!   look at every key of a dimension, which each question would pay again. A fork's own memory
//!   accounting is per query, like the main's (the
//!   query budget `BICRAFT_QUERY_BUDGET` caps each evaluation; every reservation goes to the
//!   same pool, so the process limit holds across all of them). It answers from a
//!   read-only snapshot of the report-derived aggregations the main state built (same plans,
//!   same tables; its counters and build wishes go back), and its storage-engine caches start from
//!   what the main state's hold (`preview_eval_lent.rs`).
//! - **Never stale.** A seed is used only for the session revision it was published at, and only
//!   when the data it points to is still alive; otherwise the evaluation waits for the main
//!   state, as before. Under the server's read lock no command can change the session while a
//!   fork runs; the checks are for every other caller.
//! - **Merge-back.** At the end, what the fork made that the main state lacks (decoded columns,
//!   relationships' code maps, what its storage engine keeps, literal tables; the viewer's answers
//!   are shared by all, `preview_answers.rs`) goes back to it: at once when the main state is free, else
//!   in a short list that the next holder applies after synchronizing. An entry is applied only
//!   to the same session revision and data generation it was computed for, and only where the
//!   main state has nothing for that key; anything else is dropped (a reuse lost, never a stale
//!   value).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, TryLockError, Weak};
use std::time::{Duration, Instant};

use super::making::Making;
use super::moment::{At, ReadClock};
use super::rls::{DataKey, Ident, SecuredSlot, SecuredStates, Security};
use super::store::{ColData, LiteralTable, Miss, VertipaqStore};
use super::{PreviewCache, State, general, memory, source_fingerprint};
use crate::{Session, Source};

/// The aggregations' state.
type AggState = general::storage::aggs::AggState;
/// What a snapshot of the aggregations depends on ([`AggState::shape`]).
type AggShape = ((u64, u64, u64), Option<u64>, usize, usize);
/// What a fork hands back of the aggregations ([`AggState::harvest`]).
type AggHarvest = (
    (u64, u64, u64),
    u64,
    u64,
    std::collections::BTreeMap<String, usize>,
);

/// How long an evaluation waits for a busy main state before it forks, whoever holds it.
pub(crate) const FORK_AFTER: Duration = Duration::from_millis(50);
/// How long an evaluation has held the main state when it is taken for a long one, which the
/// others do not wait for. (It was 10 ms while a fork started with nothing kept: 40 questions at once over 100,000 rows
/// then took twice as long, G836.)
const HELD_LONG: Duration = Duration::from_millis(1);
/// Longest wait between two tries for the main state while waiting for it.
const FREED_SLICE: Duration = Duration::from_millis(2);

/// Merge-backs waiting for the main state at most; beyond, the oldest is dropped.
const MAX_HARVESTS: usize = 8;
/// The next generation of a fork whose data are of another time than the main state's: none that this one will have.
static APART: AtomicU64 = AtomicU64::new(1 << 63);
/// Longest wait for the seed of the session's revision between two looks at the state and at whether the caller left.
const SEED_WAIT: Duration = Duration::from_millis(10);

/// What a fork starts from, published by the main state's holder ([`PreviewCache::publish`]).
pub(super) struct Seed {
    revision: u64,
    source_fp: u64,
    source_marks: Option<u64>,
    generation: u64,
    literal_inputs: Option<u64>,
    model_hash: Option<u64>,
    /// The opened backup (`None`: not opened yet).
    store: Option<Result<Weak<VertipaqStore>, String>>,
    /// What unsaved edits changed of what it holds (`preview_stored.rs`).
    view: Option<Arc<super::stored::View>>,
    newest: Option<Arc<crate::newest_rows::Newest>>,
    own: Option<Option<Weak<super::own_rows::OwnRows>>>,
    columns: Arc<HashMap<(String, String), Weak<ColData>>>,
    literal: HashMap<String, (u64, Weak<LiteralTable>)>,
    registry: Option<Arc<general::Registry>>,
    measure_facts: Option<general::rels::MeasureFacts>,
    /// When the evaluation that held the state was asked.
    at: At,
    /// The clock that what the main state computed was computed at.
    read_clock: Arc<ReadClock>,
    /// The relationships' code maps, weakly as the columns: a fork makes only those nobody made.
    rels: general::rels::RelSeed,
    segs: Option<Weak<bicraft_scan::lazy::SegCache>>,
    aggs_config: general::storage::aggs::AggConfig,
    memory_setting: Option<Option<u64>>,
    query_setting: Option<Option<u64>>,
    pool: &'static bicraft_mem::Pool,
    activity: Arc<general::storage::aggs::Activity>,
    /// What the seed was built from: (columns, columns let go under the budget, literal tables,
    /// store opened, own read, aggregations, relationships' code maps).
    shape: (usize, u64, usize, bool, bool, Option<AggShape>, u64),
    /// A read-only snapshot of the report-derived aggregations (plans and built tables, shared).
    aggs: Option<Arc<AggState>>,
    lent: Arc<general::storage::lent::Lent>,
    emptied: u64,
    together: Arc<super::Together>,
    results: super::answers::Results,
    /// Of a state under roles: whose it is, the rows it keeps, and the columns of those rows.
    secured: Option<SecuredSeed>,
}

/// What a state under roles adds to its seed. A fork made of it keeps the same rows.
struct SecuredSeed {
    of: (DataKey, Ident),
    security: Arc<Security>,
    columns: HashMap<(String, String), Weak<ColData>>,
}

/// What the evaluations beside the one that holds a state start from, and what they give back: of the main state, and
/// of each state under roles.
#[derive(Default)]
pub(super) struct Beside {
    seed: Mutex<Option<Arc<Seed>>>,
    seeded: Condvar,
    /// Notified when an evaluation leaves the state ([`FORK_AFTER`]).
    freed: (Mutex<()>, Condvar),
    /// Since when an evaluation holds the state; `None` while none does.
    held_since: Mutex<Option<Instant>>,
    harvests: Mutex<Vec<Harvest>>,
    /// Forks made, harvests merged, harvests dropped as stale.
    forks: AtomicU64,
    merged: AtomicU64,
    stale: AtomicU64,
    /// Tests: the lists of columns written for a seed.
    #[cfg(test)]
    pub(super) listed: AtomicU64,
    /// Tests: an evaluation that finds the state busy forks at once.
    #[cfg(test)]
    hurried: std::sync::atomic::AtomicBool,
}

/// How an evaluation starts ([`Beside::enter`]).
pub(super) enum Entered<'a, T> {
    /// It holds the state (`Err`: one before it panicked there).
    Held(Result<MutexGuard<'a, T>, MutexGuard<'a, T>>),
    Fork(Box<State>),
    /// Its caller left while it waited.
    Left,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `m` when nobody holds it.
fn free<T>(m: &Mutex<T>) -> Option<Result<MutexGuard<'_, T>, MutexGuard<'_, T>>> {
    match m.try_lock() {
        Ok(g) => Some(Ok(g)),
        Err(TryLockError::Poisoned(p)) => Some(Err(p.into_inner())),
        Err(TryLockError::WouldBlock) => None,
    }
}

/// A fork's state: the inherited (weak) columns of its seed, and what it holds of them.
#[derive(Default)]
pub(super) struct Inherited {
    columns: Arc<HashMap<(String, String), Weak<ColData>>>,
    /// Inherited columns this fork read (strong while it runs; not counted as its own).
    held: HashMap<(String, String), Arc<ColData>>,
    /// Literal tables taken from the seed (not merged back).
    literal_keys: HashSet<String>,
}

impl Inherited {
    /// The main state's decoded columns as weak references, for the View as state
    /// (`preview_rls.rs`): read from there, never copied.
    pub(super) fn of(columns: &HashMap<(String, String), Result<Arc<ColData>, Miss>>) -> Inherited {
        Inherited {
            columns: Arc::new(
                columns
                    .iter()
                    .filter_map(|(k, c)| c.as_ref().ok().map(|c| (k.clone(), Arc::downgrade(c))))
                    .collect(),
            ),
            ..Inherited::default()
        }
    }
}

/// A literal table entry of the state: (fingerprint, data).
type LiteralEntry = (u64, Result<Arc<LiteralTable>, Miss>);

/// What a fork read that the main state may lack, for its revision and data generation.
pub(super) struct Harvest {
    revision: Option<u64>,
    generation: u64,
    source_fp: Option<u64>,
    columns: Vec<((String, String), Arc<ColData>)>,
    literal: Vec<(String, LiteralEntry)>,
    /// What its storage engine kept, when it is more than it was lent.
    storage: Option<general::storage::Store>,
    /// The emptying of the session's caches it was kept after.
    emptied: u64,
    /// The relationships' code maps, those of its seed among them.
    rels: general::rels::RelIndexes,
    /// Whether it made one the seed did not have.
    made_rels: bool,
    /// What it counted on the aggregations' snapshot, and the facts it wished aggregations for.
    aggs: Option<AggHarvest>,
    /// Under roles: the rows it kept, and the columns of those rows it made.
    security: Option<Arc<Security>>,
    secured: Vec<((String, String), Arc<ColData>)>,
}

/// The state an evaluation runs on: the main one, that of some roles (`preview_rls.rs`), or a fork of either, which
/// merges back when dropped.
pub(in crate::preview) enum StateRef<'a> {
    Main(&'a PreviewCache, MutexGuard<'a, State>),
    Fork(&'a PreviewCache, &'a Session, Box<State>),
    Secured(&'a SecuredStates, usize, MutexGuard<'a, SecuredSlot>),
    SecuredFork(&'a PreviewCache, usize, Box<SecuredSlot>),
    /// Of a caller who left while waiting for one: nothing can be read from it, and nothing of it is kept.
    Left(Box<State>),
}

impl std::ops::Deref for StateRef<'_> {
    type Target = State;
    fn deref(&self) -> &State {
        match self {
            StateRef::Main(_, g) => g,
            StateRef::Fork(_, _, st) | StateRef::Left(st) => st,
            StateRef::Secured(_, _, g) => &g.state,
            StateRef::SecuredFork(_, _, slot) => &slot.state,
        }
    }
}

impl std::ops::DerefMut for StateRef<'_> {
    fn deref_mut(&mut self) -> &mut State {
        match self {
            StateRef::Main(_, g) => g,
            StateRef::Fork(_, _, st) | StateRef::Left(st) => st,
            StateRef::Secured(_, _, g) => &mut g.state,
            StateRef::SecuredFork(_, _, slot) => &mut slot.state,
        }
    }
}

impl Drop for StateRef<'_> {
    fn drop(&mut self) {
        match self {
            // what this evaluation read is offered to the forks to come
            StateRef::Main(cache, g) => {
                cache.beside.publish(g, None);
                cache.beside.leaving();
            }
            StateRef::Fork(cache, s, st) => {
                let h = harvest(st);
                // the fork's reservations go before the main state counts what it takes over
                drop(std::mem::take(&mut **st));
                cache.give_back(s, h);
            }
            // what a View as evaluation read stays in its own state, counted against the
            // secured states' share of the budget (unless it read who the caller is)
            StateRef::Secured(states, i, g) => states.settle(*i, g),
            StateRef::SecuredFork(cache, i, slot) => cache.secured.settle_fork(cache, *i, slot),
            StateRef::Left(_) => {}
        }
    }
}

impl<'a> StateRef<'a> {
    /// The state of a caller who left: every read fails with it.
    pub(super) fn left() -> StateRef<'a> {
        StateRef::Left(Box::new(State {
            security: Some(Arc::new(Security::unknown(crate::CANCELLED))),
            ..State::default()
        }))
    }
}

/// How much longer an evaluation that has waited `waited` waits for a main state held for `held`.
fn patience(waited: Duration, held: Option<Duration>) -> Duration {
    let for_this_one = HELD_LONG.saturating_sub(held.unwrap_or_default());
    FORK_AFTER.saturating_sub(waited).min(for_this_one)
}

impl PreviewCache {
    /// The state an evaluation of `s` runs on, synchronized with it: the main state when it is
    /// free, else a fork when the seed fits `s`, else the main state once it is free. The data
    /// as stored: [`PreviewCache::acquire`] applies View as.
    pub(in crate::preview) fn acquire_raw<'a>(&'a self, s: &'a Session) -> StateRef<'a> {
        self.acquire_raw_at(s, At::of(s))
    }

    /// The same for an evaluation asked at `at` ([`State::follow_clock`]).
    pub(super) fn acquire_raw_at<'a>(&'a self, s: &'a Session, at: At) -> StateRef<'a> {
        match self
            .beside
            .enter(&self.state.0, s, at, |seed| seed.secured.is_none())
        {
            Entered::Held(Ok(g)) => self.main(s, self.adopt(g), at),
            Entered::Held(Err(g)) => self.main(s, self.adopt_poisoned(g), at),
            Entered::Fork(st) => StateRef::Fork(self, s, st),
            Entered::Left => StateRef::left(),
        }
    }

    fn main<'a>(&'a self, s: &Session, mut g: MutexGuard<'a, State>, at: At) -> StateRef<'a> {
        self.beside.hold(Some(Instant::now()));
        g.sync(s);
        let next = g.generation.wrapping_add(1);
        g.follow_clock(s, at, next);
        g.follow_emptied();
        self.answers.follow(g.memory.budget(), g.memory.pool());
        self.beside.drain(self, &mut g);
        // forks of this revision may start while this evaluation runs
        self.beside.publish(&g, None);
        StateRef::Main(self, g)
    }

    /// The generation of the data and the hash of the model for the session as it is, without its
    /// evaluation state; `None` when no evaluation of this revision has told them yet.
    pub(super) fn data_now(&self, s: &Session) -> Option<(u64, u64)> {
        let seed = locked(&self.beside.seed);
        let seed = seed
            .as_ref()
            .filter(|x| x.revision == s.revision && x.read_clock.holds(&At::of(s)))?;
        Some((seed.generation, seed.model_hash?))
    }

    /// Whether a column or a table computed in the session reads the time of day.
    pub(crate) fn computed_of_a_moment(&self, s: &Session) -> bool {
        let known = self.of_a_moment.load(Ordering::Relaxed);
        let seed = locked(&self.beside.seed);
        known == s.revision.wrapping_add(1) || seed.as_ref().is_some_and(|x| x.read_clock.of_a_moment())
    }

    /// Hands a fork's harvest to the main state: now when it is free, else to the next holder.
    fn give_back(&self, s: &Session, h: Harvest) {
        if h.is_empty() {
            return;
        }
        let g = free(&self.state.0).map(|g| match g {
            Ok(g) => self.adopt(g),
            Err(g) => self.adopt_poisoned(g),
        });
        match g {
            Some(mut g) => {
                g.sync(s);
                g.follow_emptied();
                self.beside.drain(self, &mut g);
                self.beside.apply(self, &mut g, h);
                self.beside.publish(&g, None);
            }
            None => self.beside.wait_for_holder(h),
        }
    }

    /// Tests: evaluations that find a state busy fork at once, so that small questions run beside one another.
    #[cfg(test)]
    pub(crate) fn never_wait(&self) {
        for beside in self.secured.besides().chain([&self.beside]) {
            beside.hurried.store(true, Ordering::Relaxed);
        }
    }

    /// Tests: forks made, and harvests (applied, dropped as stale).
    #[cfg(test)]
    pub(crate) fn fork_counters(&self) -> (u64, u64, u64) {
        self.beside.counters()
    }
}

impl Beside {
    /// `state` when it is free, or soon; else a fork of it, when the seed is one `fits` and is of `s` as it is; else
    /// `state` once it is free. The wait ends when the caller leaves.
    pub(super) fn enter<'a, T>(
        &self,
        state: &'a Mutex<T>,
        s: &Session,
        at: At,
        fits: impl Fn(&Seed) -> bool,
    ) -> Entered<'a, T> {
        // a short evaluation on the state ends soon: waiting for it a little costs less than a
        // fork (a warm query takes a few ms); a long one is not waited for
        let asked = Instant::now();
        loop {
            if let Some(g) = free(state) {
                return Entered::Held(g);
            }
            let left = patience(asked.elapsed(), self.held_for());
            #[cfg(test)]
            let left = if self.hurried.load(Ordering::Relaxed) {
                Duration::ZERO
            } else {
                left
            };
            if left.is_zero() {
                break;
            }
            // woken when an evaluation leaves the state (it may not have unlocked yet: a
            // short slice, then try again)
            let g = locked(&self.freed.0);
            drop(self.freed.1.wait_timeout(g, left.min(FREED_SLICE)));
        }
        // the holder may not have published the seed of this revision yet (it synchronizes first), or what a fork
        // needs is not open: it is waited for, and the state too
        loop {
            if let Some(st) = self.fork(s, at, &fits) {
                self.forks.fetch_add(1, Ordering::Relaxed);
                return Entered::Fork(Box::new(st));
            }
            if s.is_cancelled() {
                return Entered::Left;
            }
            let seed = locked(&self.seed);
            drop(self.seeded.wait_timeout(seed, SEED_WAIT));
            if let Some(g) = free(state) {
                return Entered::Held(g);
            }
        }
    }

    /// How long the evaluation that holds the state has held it (`None`: nobody said).
    fn held_for(&self) -> Option<Duration> {
        locked(&self.held_since).map(|t| t.elapsed())
    }

    /// Says since when an evaluation holds the state, for those that would wait for it.
    pub(super) fn hold(&self, since: Option<Instant>) {
        *locked(&self.held_since) = since;
    }

    /// The evaluation that holds the state is about to let it go: those waiting a little for it try again.
    pub(super) fn leaving(&self) {
        self.hold(None);
        self.freed.1.notify_all();
        self.seeded.notify_all();
    }

    /// Forgets what the state offered and what was given back to it: it starts over.
    pub(super) fn forget(&self) {
        *locked(&self.seed) = None;
        locked(&self.harvests).clear();
    }

    /// Publishes the seed when what `st` holds changed since the last one (`of`: whose it is, under roles).
    pub(super) fn publish(&self, st: &State, of: Option<&(DataKey, Ident)>) {
        let Some(revision) = st.revision else { return };
        // (a session whose evaluations never met lends nothing, and pays nothing for it)
        if self.forks.load(Ordering::Relaxed) > 0 {
            // (what was kept before the caches were emptied is lent to nobody)
            let now = st.emptied == st.results.answers.emptied();
            st.lent.lend(st.storage.as_ref().filter(|_| now));
        }
        let shape = (
            st.columns.len().saturating_add(st.secured_columns.len()),
            st.memory.let_go(),
            st.literal.len(),
            st.store.is_some(),
            st.own.is_some(),
            st.aggs.as_ref().map(AggState::shape),
            st.rel_indexes.version(),
        );
        let mut seed = locked(&self.seed);
        if seed.as_ref().is_some_and(|x| {
            x.revision == revision
                && Arc::ptr_eq(&x.together, &st.together)
                && x.at.same(&st.at, true)
                && x.generation == st.generation
                && x.shape == shape
                && x.model_hash == st.model_hash
                && x.emptied == st.emptied
                && x.registry.as_ref().map(Arc::as_ptr) == st.registry.as_ref().map(Arc::as_ptr)
        }) {
            return;
        }
        let weakly = |all: &HashMap<(String, String), Result<Arc<ColData>, Miss>>| {
            let of = |(k, c): (&(String, String), &Result<Arc<ColData>, Miss>)| {
                Some((k.clone(), Arc::downgrade(c.as_ref().ok()?)))
            };
            all.iter().filter_map(of).collect::<HashMap<_, _>>()
        };
        // (an edit that leaves the columns leaves their list, which a model of many columns makes long to write)
        let listed = seed
            .as_ref()
            .filter(|x| x.generation == st.generation && (x.shape.0, x.shape.1) == (shape.0, shape.1))
            .filter(|x| x.secured.is_none() && of.is_none() && st.inherited.is_none())
            .map(|x| Arc::clone(&x.columns));
        let columns = listed.unwrap_or_else(|| {
            #[cfg(test)]
            self.listed.fetch_add(1, Ordering::Relaxed);
            // (a state under roles reads the columns of the main one too)
            let inherited = st.inherited.as_ref();
            let mut columns = inherited.map(|i| (*i.columns).clone()).unwrap_or_default();
            columns.extend(weakly(&st.columns));
            Arc::new(columns)
        });
        let secured = of.zip(st.security.as_ref()).map(|(of, security)| SecuredSeed {
            of: of.clone(),
            security: Arc::clone(security),
            columns: weakly(&st.secured_columns),
        });
        *seed = Some(Arc::new(Seed {
            revision,
            source_fp: st.source_fp.unwrap_or(0),
            source_marks: st.source_marks,
            generation: st.generation,
            literal_inputs: st.literal_inputs,
            model_hash: st.model_hash,
            store: st
                .store
                .as_ref()
                .map(|r| r.as_ref().map(Arc::downgrade).map_err(Clone::clone)),
            view: st.view.clone(),
            newest: st.newest.clone(),
            own: st.own.as_ref().map(|o| o.as_ref().map(Arc::downgrade)),
            columns,
            literal: st
                .literal
                .iter()
                .filter_map(|(k, (fp, t))| t.as_ref().ok().map(|t| (k.clone(), (*fp, Arc::downgrade(t)))))
                .collect(),
            registry: st.registry.clone(),
            measure_facts: st.measure_facts,
            at: st.at,
            read_clock: Arc::clone(&st.read_clock),
            rels: st.rel_indexes.seed(),
            segs: st.segs.as_ref().map(Arc::downgrade),
            aggs_config: st.aggs_config,
            memory_setting: st.memory.setting,
            query_setting: st.memory.query_setting,
            pool: st.memory.pool(),
            activity: Arc::clone(&st.activity),
            aggs: st.aggs.as_ref().map(|a| Arc::new(a.snapshot())),
            shape,
            lent: Arc::clone(&st.lent),
            emptied: st.emptied,
            together: Arc::clone(&st.together),
            results: st.results.clone(),
            secured,
        }));
        self.seeded.notify_all();
    }

    /// A fork for an evaluation of `s` asked at `at`, when the seed fits it (`None`: wait for the state).
    fn fork(&self, s: &Session, at: At, fits: &impl Fn(&Seed) -> bool) -> Option<State> {
        let seed = locked(&self.seed).clone().filter(|x| fits(x))?;
        if seed.revision != s.revision || seed.source_fp != source_fingerprint(s) {
            return None;
        }
        // the stored data must be open in the main state: a fork never opens a backup or reads
        // bicraft's own snapshot (that would duplicate them)
        let store = match &seed.store {
            Some(Ok(w)) => Some(Ok(w.upgrade()?)),
            Some(Err(e)) => Some(Err(e.clone())),
            // (a refreshed project is read from bicraft's own snapshot: its backup is never opened)
            None if seed.source_fp != 0 && !matches!(seed.own, Some(Some(_))) => return None,
            None => None,
        };
        let own = match &seed.own {
            Some(Some(w)) => Some(Some(w.upgrade()?)),
            Some(None) => Some(None),
            None if matches!(s.source, Some(Source::Project { .. })) => return None,
            None => None,
        };
        let segs = match &seed.segs {
            Some(w) => Some(w.upgrade()?),
            None => None,
        };
        let literal: HashMap<String, LiteralEntry> = seed
            .literal
            .iter()
            .filter_map(|(k, (fp, w))| w.upgrade().map(|t| (k.clone(), (*fp, Ok(t)))))
            .collect();
        let mut memory = memory::Memory::background(seed.memory_setting, seed.pool);
        memory.background = false;
        memory.query_setting = seed.query_setting;
        let storage = seed.lent.borrow(memory.pool().empty(memory.kept_class()));
        let secured = seed.secured.as_ref();
        let mut st = State {
            storage,
            revision: Some(seed.revision),
            source_fp: Some(seed.source_fp),
            source_marks: seed.source_marks,
            generation: seed.generation,
            store,
            view: seed.view.clone(),
            newest: seed.newest.clone(),
            own,
            inherited: Some(Inherited {
                columns: Arc::clone(&seed.columns),
                literal_keys: literal.keys().cloned().collect(),
                ..Inherited::default()
            }),
            literal,
            literal_inputs: seed.literal_inputs,
            model_hash: seed.model_hash,
            registry: seed.registry.clone(),
            measure_facts: seed.measure_facts,
            at,
            read_clock: Arc::clone(&seed.read_clock),
            rel_indexes: seed.rels.start(),
            segs,
            // the aggregations the main state built answer here too: the same plans and
            // tables, for the same revision and data (`AggState` follows both); a fork never
            // starts a background build (its wishes go back to the main state)
            aggs: seed.aggs.as_ref().map(|a| a.snapshot()),
            aggs_config: seed.aggs_config,
            activity: Arc::clone(&seed.activity),
            lent: Arc::clone(&seed.lent),
            emptied: seed.emptied,
            // (those asked at another minute may compute other columns: they make theirs)
            together: match at.same(&seed.at, true) {
                true => Arc::clone(&seed.together),
                false => Arc::default(),
            },
            results: seed.results.clone(),
            // (the same rows, never more: a state under roles has forks under these roles alone)
            security: secured.map(|x| Arc::clone(&x.security)),
            secured_columns: secured
                .iter()
                .flat_map(|x| &x.columns)
                .filter_map(|(k, w)| Some((k.clone(), Ok(w.upgrade()?))))
                .collect(),
            memory,
            ..State::default()
        };
        st.follow_emptied();
        // (under roles the state is built again: the rows they keep may be of another time too)
        if secured.is_some() && !st.read_clock.holds(&at) {
            return None;
        }
        // at another time than what the main state computed, the fork computes its own, which nobody shares
        st.follow_clock(s, at, APART.fetch_add(1, Ordering::Relaxed));
        Some(st)
    }

    /// Keeps `h` for the next evaluation that holds the state.
    pub(super) fn wait_for_holder(&self, h: Harvest) {
        let mut list = locked(&self.harvests);
        if list.len() >= MAX_HARVESTS {
            list.remove(0);
        }
        list.push(h);
    }

    /// Applies the waiting harvests to the state (synchronized by the caller).
    pub(super) fn drain(&self, cache: &PreviewCache, st: &mut State) {
        let list = std::mem::take(&mut *locked(&self.harvests));
        for h in list {
            self.apply(cache, st, h);
        }
    }

    /// Drops what was computed from the rows of each column of the state that an evaluation holds: how many there are.
    pub(super) fn clear_derived(&self) -> usize {
        let Some(seed) = locked(&self.seed).clone() else {
            return 0;
        };
        seed.lent.end();
        seed.together.scans.clear();
        let own = seed.secured.iter().flat_map(|x| x.columns.values());
        let columns = own.chain(seed.columns.values()).filter_map(Weak::upgrade);
        let mut n = 0usize;
        for c in columns {
            c.derived.clear();
            n = n.saturating_add(1);
        }
        for t in seed.literal.values().filter_map(|(_, t)| t.upgrade()) {
            for c in t.ready() {
                c.derived.clear();
                n = n.saturating_add(1);
            }
        }
        n
    }

    /// Forks made, and harvests (applied, dropped as stale).
    #[cfg(test)]
    pub(super) fn counters(&self) -> (u64, u64, u64) {
        let o = Ordering::Relaxed;
        (self.forks.load(o), self.merged.load(o), self.stale.load(o))
    }
}

impl Seed {
    /// Whose state under roles it is of.
    pub(super) fn whose(&self) -> Option<&(DataKey, Ident)> {
        self.secured.as_ref().map(|x| &x.of)
    }
}

impl Harvest {
    /// Whether the fork made nothing that the state it came from lacks.
    pub(super) fn is_empty(&self) -> bool {
        let aggs = self
            .aggs
            .as_ref()
            .is_none_or(|(_, hits, misses, wanted)| *hits == 0 && *misses == 0 && wanted.is_empty());
        self.columns.is_empty()
            && self.literal.is_empty()
            && self.storage.is_none()
            && !self.made_rels
            && self.secured.is_empty()
            && aggs
    }
}

/// What fork `st` read that its seed did not have.
pub(super) fn harvest(st: &mut State) -> Harvest {
    let inherited = st.inherited.take().unwrap_or_default();
    Harvest {
        revision: st.revision,
        generation: st.generation,
        source_fp: st.source_fp,
        columns: st
            .columns
            .drain()
            .filter_map(|(k, c)| c.ok().map(|c| (k, c)))
            .collect(),
        literal: st
            .literal
            .drain()
            .filter(|(k, (_, t))| t.is_ok() && !inherited.literal_keys.contains(k))
            .collect(),
        // (counted by its own reservation until the main state takes it)
        storage: st.storage.take().filter(general::storage::Store::has_more),
        emptied: st.emptied,
        // (a fork's indexes start at version 0)
        made_rels: st.rel_indexes.version() != 0,
        rels: std::mem::take(&mut st.rel_indexes),
        aggs: st.aggs.as_mut().map(AggState::harvest),
        security: st.security.take(),
        secured: st
            .secured_columns
            .drain()
            .filter_map(|(k, c)| c.ok().map(|c| (k, c)))
            .collect(),
    }
}

impl Beside {
    /// Applies `h` to the state `st` when it is for the same revision and data, and the same rows; only keys the
    /// state has no entry for are filled (two forks reading one column give the same data).
    pub(super) fn apply(&self, cache: &PreviewCache, st: &mut State, h: Harvest) {
        let o = Ordering::Relaxed;
        let rows = match (&st.security, &h.security) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        };
        if !rows || st.revision != h.revision || st.generation != h.generation || st.source_fp != h.source_fp
        {
            self.stale.fetch_add(1, o);
            return;
        }
        for (k, c) in h.secured {
            st.secured_columns.entry(k).or_insert(Ok(c));
        }
        let mut columns = false;
        for (k, c) in h.columns {
            if !st.columns.contains_key(&k) {
                st.memory.touch(&k);
                st.columns.insert(k, Ok(c));
                columns = true;
            }
        }
        for (k, t) in h.literal {
            st.literal.entry(k).or_insert(t);
        }
        if let (Some((key, hits, misses, wanted)), Some(a)) = (h.aggs, st.aggs.as_mut())
            && a.absorb(key, hits, misses, wanted)
        {
            // the main state's caller starts the builds the fork wished for
            cache.set_pending();
        }
        // (what it kept before the caches were emptied goes)
        if let Some(made) = h.storage.filter(|_| h.emptied == st.emptied) {
            st.take_storage(made);
        }
        if h.made_rels {
            // (those of tables loaded in the session too: a project refreshed here, a model not saved yet)
            let loaded = st.literal.values().filter_map(|(_, t)| t.as_ref().ok());
            let own = st
                .columns
                .values()
                .flatten()
                .chain(loaded.flat_map(|t| t.ready()));
            let kept = own.map(|c| Arc::as_ptr(c) as usize).collect();
            columns |= st.rel_indexes.absorb(h.rels, &kept);
        }
        if columns {
            // what the main state keeps follows the memory budget and the process limit again
            st.enforce_budget();
            st.sync_kept();
        }
        self.merged.fetch_add(1, o);
    }
}

impl State {
    /// Keeps what the storage engine of a fork made, beside what this state keeps.
    fn take_storage(&mut self, made: general::storage::Store) {
        if self.storage.is_none() {
            let res = self.memory.pool().empty(self.memory.kept_class());
            self.storage = Some(made.like(res));
        }
        if let Some(s) = &mut self.storage {
            // (its reservation goes before this state counts what it took)
            s.take_from(made);
            s.sync_res();
        }
    }

    /// A fork's inherited column `key` (upgraded and held on first read); `None` elsewhere.
    pub(super) fn inherited_column(&mut self, key: &(String, String)) -> Option<Arc<ColData>> {
        let inh = self.inherited.as_mut()?;
        if let Some(c) = inh.held.get(key) {
            return Some(Arc::clone(c));
        }
        let c = inh.columns.get(key)?.upgrade()?;
        inh.held.insert(key.clone(), Arc::clone(&c));
        Some(c)
    }

    /// Whether a stored column is in memory, read before.
    pub(super) fn has_read(&self, table: &str, column: &str) -> bool {
        let key = (table.to_lowercase(), column.to_lowercase());
        let inherited = self.inherited.as_ref();
        self.columns.get(&key).is_some_and(Result::is_ok)
            || inherited.is_some_and(|i| i.columns.get(&key).is_some_and(|c| c.strong_count() > 0))
    }
}

// ---------------------------------------------------------------------------------------------
// One read per stored column: concurrent evaluations that miss the same column wait for the one
// reading it instead of each decoding a copy of it (`preview_making.rs`).

/// The stored columns being read, or read and still held, by (data generation, table, column).
pub(super) type Reads = Making<(u64, String, String), ColData, 0>;

impl PreviewCache {
    /// Tests: column reads taken from another evaluation instead of read again.
    #[cfg(test)]
    pub(crate) fn dedup_count(&self) -> u64 {
        self.loading.taken()
    }
}

impl State {
    /// Takes column `key` another evaluation just read: a fork holds it (it is the main state's
    /// or another fork's), the main state keeps it.
    pub(super) fn adopt_column(&mut self, key: (String, String), c: Arc<ColData>) {
        match self.inherited.as_mut() {
            Some(inh) => {
                inh.held.insert(key, c);
            }
            None => {
                self.memory.touch(&key);
                self.columns.insert(key, Ok(c));
                self.enforce_budget();
            }
        }
    }
}
