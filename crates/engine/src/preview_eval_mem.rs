//! One query's formula-engine memory (`docs/dev/memory-and-files.md`, "One query's memory"): the tables,
//! groupings, value
//! vectors, scan states, sort keys and answer rows an evaluation builds are counted against the
//! query's cap, by bytes, so that a heavy query is refused cleanly instead of exhausting memory.
//!
//! - Without a cap (no memory budget, no query budget: the default) nothing here does any work.
//! - **Reserved before allocating**: where the size of a big allocation is known before it is
//!   made (a grouping's combinations, the value vectors of a `SUMMARIZECOLUMNS`, a scan's per-thread
//!   states, a row mask, the rows of a materialized table, `ORDER BY` keys, the answer's rows), a
//!   [`Charge`] is taken first; over the cap the query fails with an error naming the part and the
//!   cap, before the allocation.
//! - **Counted when built**: every table value of more than [`MIN_HELD`] bytes an expression
//!   returns is held by the meter (by address, through a weak reference) as soon as it is built,
//!   and released when its last reference goes. Nothing big is allocated between building it and
//!   counting it, so the next reservation sees it.
//! - A refused query leaves nothing behind: charges are released when they drop (the engine
//!   drops every one with the evaluation).

#[cfg(test)]
use super::Tab;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Weak};

use super::super::Fail;
use super::super::store::Miss;
use super::V;
use super::tuples::{Inner, Tuples};

/// Tables smaller than this are not counted one by one (their number is bounded by the
/// expression's nesting and the evaluation's own structures).
pub(super) const MIN_HELD: usize = 256 << 10;

#[cfg(test)]
thread_local! {
    /// Tests: the smallest table counted on this thread (instead of [`MIN_HELD`]).
    pub(super) static TEST_MIN_HELD: Cell<Option<usize>> = const { Cell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// The reservations asked for on this thread, and those that find no room: from which one, and how many.
    static ASKED: Cell<usize> = const { Cell::new(0) };
    static REFUSED: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

/// `f`, `count` reservations of this thread from the one numbered `from` on finding no room, as when others hold it for a moment;
/// and how many were asked for.
#[cfg(test)]
pub(in crate::preview::general) fn refusing<R>(
    (from, count): (usize, usize),
    f: impl FnOnce() -> R,
) -> (R, usize) {
    ASKED.with(|a| a.set(0));
    REFUSED.with(|r| r.set((from, count)));
    let made = f();
    REFUSED.with(|r| r.set((0, 0)));
    (made, ASKED.with(Cell::get))
}

#[cfg(test)]
fn is_refused() -> bool {
    let (from, count) = REFUSED.with(Cell::get);
    let at = ASKED.with(|a| a.replace(a.get().saturating_add(1)));
    (from..from.saturating_add(count)).contains(&at)
}

fn min_held() -> usize {
    #[cfg(test)]
    if let Some(m) = TEST_MIN_HELD.with(Cell::get) {
        return m;
    }
    MIN_HELD
}

/// Bytes of one row of `width` values in a table of tuples: the row's vector, its values and the
/// allocator's overhead (text counted apart).
pub(super) fn row_bytes(width: usize) -> usize {
    std::mem::size_of::<Vec<V>>()
        .saturating_add(width.saturating_mul(std::mem::size_of::<V>()))
        .saturating_add(16)
}

/// Bytes of the text one value holds.
pub(super) fn text_bytes(v: &V) -> usize {
    match v {
        V::Text(t) => t.capacity(),
        _ => 0,
    }
}

/// Bytes a table value holds (its rows; the columns' descriptions are small).
#[cfg(test)]
pub(super) fn tab_bytes(t: &Tab) -> usize {
    match t {
        Tab::Rows { rows, ext, .. } => {
            let mut b = rows.capacity().saturating_mul(4);
            if let Some(e) = ext {
                b = b.saturating_add(held_bytes(&e.vals, e.cols.len()));
            }
            b
        }
        Tab::Tuples { cols, rows, .. } => held_bytes(rows, cols.len()),
    }
}

/// Bytes of a table's rows: their vectors and values (estimated from the width), plus their text. Counted as rows
/// even while they are held by column, what reads them may build them, unless some column was made to be read as
/// one ([`Tuples::column_bytes`]).
fn held_bytes(rows: &Tuples, width: usize) -> usize {
    if let Some(bytes) = rows.column_bytes() {
        return bytes;
    }
    values_bytes(rows.len(), width, |i| rows.text_bytes(i))
}

/// Bytes of `len` rows of `width` values, row `i` holding `text_of(i)` bytes of text.
fn values_bytes(len: usize, width: usize, text_of: impl Fn(usize) -> usize) -> usize {
    let fixed = len.saturating_mul(row_bytes(width));
    // text: every row of a small table, else one row in `step`, scaled up
    let text: usize = if len <= 4096 {
        (0..len).map(text_of).sum()
    } else {
        let step = (len / 1024).max(1);
        let (mut sampled, mut n) = (0usize, 0usize);
        for i in (0..len).step_by(step) {
            sampled = sampled.saturating_add(text_of(i));
            n = n.saturating_add(1);
        }
        sampled
            .checked_div(n.max(1))
            .unwrap_or(0)
            .saturating_add(1)
            .saturating_mul(len)
    };
    fixed.saturating_add(text)
}

/// Memory reserved by a query for something it builds; released when dropped.
#[derive(Default)]
pub(super) struct Charge {
    used: Option<Rc<Cell<usize>>>,
    bytes: usize,
    /// The same bytes in the process' pool, under a memory limit (lot 5).
    _res: bicraft_mem::Reservation,
}

impl std::fmt::Debug for Charge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Charge").field("bytes", &self.bytes).finish()
    }
}

impl Charge {
    #[cfg(test)]
    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        if let Some(u) = &self.used {
            u.set(u.get().saturating_sub(self.bytes));
        }
    }
}

/// What a held table is: kept alive by others, counted here while it lives.
enum Alive {
    #[cfg(test)]
    Rows(Weak<Vec<u32>>),
    #[cfg(test)]
    Ext(Weak<super::Ext>),
    Tuples(Weak<Inner>),
    Mask(Weak<Vec<bool>>),
}

impl Alive {
    fn alive(&self) -> bool {
        match self {
            #[cfg(test)]
            Alive::Rows(w) => w.strong_count() > 0,
            #[cfg(test)]
            Alive::Ext(w) => w.strong_count() > 0,
            Alive::Tuples(w) => w.strong_count() > 0,
            Alive::Mask(w) => w.strong_count() > 0,
        }
    }
}

/// The meter of one evaluation.
#[derive(Default)]
pub(super) struct QueryMem {
    /// The cap in bytes; `None`: no cap of its own.
    cap: Option<usize>,
    /// The pool of the process' memory limit, when there is one (lot 5): every charge is also
    /// reserved there, within the query's fair share.
    pool: Option<&'static bicraft_mem::Pool>,
    /// What the charges are in the pool (a background job's: background work).
    class: Option<bicraft_mem::Class>,
    /// The query counts among the running ones while it lives (fair shares).
    _ticket: Option<bicraft_mem::QueryTicket>,
    used: Rc<Cell<usize>>,
    peak: usize,
    /// Tables counted by address, each with its charge.
    held: HashMap<usize, (Alive, Charge)>,
    /// Charges kept until the end of the evaluation (the answer's rows).
    kept: Vec<Charge>,
    /// Those of the results of scans, which the storage cache holds: they go with it ([`super::Engine::forget_results`]).
    results: Vec<Charge>,
    /// Refusals of this evaluation.
    pub(super) refused: u64,
    /// The first of them: why an operator that misses what was refused has no answer.
    pub(super) first: Option<Fail>,
    /// What it did without because it did not fit ([`super::Engine::keep_soft`]).
    pub(super) left_out: u64,
    /// What the query would have held with the last reservation refused.
    pub(super) wanted: usize,
    /// The rows whose combinations were refused for being more than are listed at once (0: none were): of these there are no
    /// more, where a crossing of values may have any number.
    pub(super) many: usize,
}

/// A size for a message.
fn mb(bytes: usize) -> String {
    super::super::memory::size_text(bytes)
}

impl QueryMem {
    /// A meter under `cap`, its charges also reserved in `pool` when it has a limit (`background`:
    /// as background work, which does not count among the running queries).
    pub(super) fn new(cap: Option<usize>, pool: &'static bicraft_mem::Pool, background: bool) -> QueryMem {
        let limited = pool.limit().is_some();
        QueryMem {
            cap,
            pool: limited.then_some(pool),
            class: Some(if background {
                bicraft_mem::Class::Background
            } else {
                bicraft_mem::Class::Query
            }),
            _ticket: (limited && !background).then(|| pool.enter_query()),
            ..QueryMem::default()
        }
    }

    /// Whether anything is counted.
    pub(super) fn on(&self) -> bool {
        self.cap.is_some() || self.pool.is_some()
    }

    #[cfg(test)]
    pub(super) fn used(&self) -> usize {
        self.used.get()
    }

    /// What the last thing without room needed beyond what is still held, as far as what was made with it is let go.
    pub(super) fn needed(&self) -> usize {
        self.wanted.saturating_sub(self.used.get())
    }

    pub(super) fn peak(&self) -> usize {
        self.peak
    }

    /// Whether what others hold is on its way back to this query, the one served first: it waits for it.
    pub(super) fn waits(&self) -> bool {
        bicraft_mem::is_first() && self.pool.is_some_and(bicraft_mem::Pool::others_run)
    }

    /// Bytes still free under the cap and the pool's limit (`usize::MAX` without either).
    pub(super) fn room(&mut self) -> usize {
        if !self.on() {
            return usize::MAX;
        }
        self.prune();
        let mut room = self.cap.map_or(usize::MAX, |c| c.saturating_sub(self.used.get()));
        if let Some(p) = self.pool
            && let Some(limit) = p.limit()
        {
            let s = p.stats();
            let mut free = limit.saturating_sub(s.used).saturating_sub(s.beside);
            if s.active_queries > 1 && !bicraft_mem::is_first() {
                // within its fair share (what the kept data and the others leave, divided)
                let others = s
                    .class(bicraft_mem::Class::Kept)
                    .saturating_add(s.class(bicraft_mem::Class::Background))
                    .saturating_add(s.class(bicraft_mem::Class::Io))
                    .saturating_add(s.beside);
                let share = limit.saturating_sub(others) / s.active_queries;
                free = free.min(share.saturating_sub(self.used.get()));
            }
            room = room.min(free);
        }
        room
    }

    /// Keeps a charge until the evaluation ends.
    pub(super) fn keep(&mut self, c: Charge) {
        self.kept.push(c);
    }

    /// How many charges are kept until the evaluation ends.
    pub(super) fn kept_so_far(&self) -> usize {
        self.kept.len()
    }

    /// Lets go of the charges kept since there were `before`: what they were for is gone.
    pub(super) fn forget_since(&mut self, before: usize) {
        self.kept.truncate(before);
    }

    /// Forgets the tables nobody holds any more.
    fn prune(&mut self) {
        self.held.retain(|_, (a, _)| a.alive());
    }

    /// Reserves `bytes` for `what`; over the cap or the process' limit (after `local` freed what
    /// it could): the error naming both.
    pub(super) fn charge(
        &mut self,
        what: &dyn Fn() -> String,
        bytes: usize,
        local: &mut dyn FnMut(usize) -> usize,
    ) -> Result<Charge, Fail> {
        if !self.on() || bytes == 0 {
            return Ok(Charge::default());
        }
        if let Some(cap) = self.cap
            && self.used.get().saturating_add(bytes) > cap
        {
            self.prune();
        }
        let used = self.used.get();
        let total = used.saturating_add(bytes);
        if let Some(cap) = self.cap
            && total > cap
        {
            (self.refused, self.wanted) = (self.refused.saturating_add(1), total);
            return Err(self.noted(format!(
                "the query needs more memory than its cap: {} needs {}{}, over the query's cap of {} \
                 (dax.memory query_budget, BICRAFT_QUERY_BUDGET, or the memory budget)",
                what(),
                mb(bytes),
                held_text(used),
                mb(cap)
            )));
        }
        let mut res = bicraft_mem::Reservation::default();
        if let (Some(pool), Some(class)) = (self.pool, self.class) {
            res = pool.empty(class);
            let owner = (class == bicraft_mem::Class::Query).then_some(total);
            if let Err(e) = res.grow(bytes, owner, local) {
                self.prune();
                (self.refused, self.wanted) = (self.refused.saturating_add(1), total);
                return Err(self.noted(format!(
                    "the query needs more memory than the process allows: {} needs {}{}, {e}",
                    what(),
                    mb(bytes),
                    held_text(used),
                )));
            }
        }
        self.used.set(total);
        self.peak = self.peak.max(total);
        Ok(Charge {
            used: Some(Rc::clone(&self.used)),
            bytes,
            _res: res,
        })
    }

    /// The error of `what`, for which there is no room: `bytes` more than what is held.
    pub(super) fn no_room(&mut self, what: &str, bytes: usize) -> Fail {
        let used = self.used.get();
        self.wanted = used.saturating_add(bytes);
        // (the cap where it has not the room itself: else others hold it, and the question is asked again in its turn)
        let cap = self.cap.filter(|cap| self.wanted > *cap || self.pool.is_none());
        let limit = match (cap, self.pool.and_then(bicraft_mem::Pool::limit)) {
            (Some(cap), _) => format!(
                "the query's cap of {} (dax.memory query_budget, BICRAFT_QUERY_BUDGET, or the memory budget)",
                mb(cap)
            ),
            (None, Some(limit)) => format!("the memory limit of {} (BICRAFT_MEMORY_LIMIT)", mb(limit)),
            (None, None) => "what it may hold".to_string(),
        };
        self.noted(format!(
            "the query needs more memory than {}: {what} needs {}{}, over {limit}",
            if cap.is_some() {
                "its cap"
            } else {
                "the process allows"
            },
            mb(bytes),
            held_text(used)
        ))
    }

    /// The refusal `why`, which [`Self::first`] is when none came before it.
    fn noted(&mut self, why: String) -> Fail {
        let fail = Fail::Miss(Miss::Error(why));
        self.first.get_or_insert_with(|| fail.clone());
        fail
    }

    /// Counts a table value an expression built (`what` names it), while it lives.
    #[cfg(test)]
    pub(super) fn hold(
        &mut self,
        t: &Tab,
        what: &dyn Fn() -> String,
        local: &mut dyn FnMut(usize) -> usize,
    ) -> Result<(), Fail> {
        if !self.on() {
            return Ok(());
        }
        let (addr, alive) = match t {
            Tab::Rows { rows, ext: None, .. } => {
                (Arc::as_ptr(rows) as usize, Alive::Rows(Arc::downgrade(rows)))
            }
            // the added columns are the bulk: counted by the extension, with the rows it extends
            Tab::Rows { ext: Some(e), .. } => (Arc::as_ptr(e) as usize, Alive::Ext(Arc::downgrade(e))),
            Tab::Tuples { rows, .. } => (rows.address(), Alive::Tuples(rows.downgrade())),
        };
        self.hold_alive(addr, alive, tab_bytes(t), what, local)
    }

    /// Counts rows of values (a materialized table) while they live.
    pub(super) fn hold_tuples(
        &mut self,
        rows: &Tuples,
        width: usize,
        what: &dyn Fn() -> String,
        local: &mut dyn FnMut(usize) -> usize,
    ) -> Result<(), Fail> {
        if !self.on() {
            return Ok(());
        }
        let bytes = held_bytes(rows, width);
        self.hold_alive(
            rows.address(),
            Alive::Tuples(rows.downgrade()),
            bytes,
            what,
            local,
        )
    }

    /// Counts a row mask while it lives.
    pub(super) fn hold_mask(
        &mut self,
        m: &Arc<Vec<bool>>,
        what: &dyn Fn() -> String,
        local: &mut dyn FnMut(usize) -> usize,
    ) -> Result<(), Fail> {
        if !self.on() {
            return Ok(());
        }
        self.hold_alive(
            Arc::as_ptr(m) as usize,
            Alive::Mask(Arc::downgrade(m)),
            m.capacity(),
            what,
            local,
        )
    }

    fn hold_alive(
        &mut self,
        addr: usize,
        alive: Alive,
        bytes: usize,
        what: &dyn Fn() -> String,
        local: &mut dyn FnMut(usize) -> usize,
    ) -> Result<(), Fail> {
        if bytes < min_held() {
            return Ok(());
        }
        if let Some((a, _)) = self.held.get(&addr)
            && a.alive()
        {
            return Ok(());
        }
        self.held.remove(&addr);
        self.prune();
        let c = self.charge(what, bytes, local)?;
        self.held.insert(addr, (alive, c));
        Ok(())
    }
}

/// Whether the memory of the process, not a cap of the query's own, was refused.
fn of_the_process(e: &Fail) -> bool {
    matches!(e, Fail::Miss(Miss::Error(why)) if bicraft_mem::Refused::is_said_in(why))
}

/// " with N already held by its other tables", or nothing.
fn held_text(used: usize) -> String {
    if used > 0 {
        format!(" with {} already held by its other tables", mb(used))
    } else {
        String::new()
    }
}

/// Frees what the evaluation's session keeps, for a reservation that did not fit under the
/// memory limit: the storage caches the evaluation holds, then what the session keeps (its least
/// recently used columns no query holds, its segment cache). Returns the bytes released.
fn evict_own(store: &mut Option<super::storage::Store>, st: &mut super::super::State, want: usize) -> usize {
    let mut freed = 0usize;
    if let Some(s) = store {
        freed = s.give_way(want);
    }
    if freed < want {
        freed = freed.saturating_add(st.evict_kept(want.saturating_sub(freed)));
    }
    freed
}

impl super::Engine<'_, '_> {
    /// Reserves `bytes` of this evaluation's memory for `what` (see the module's notes).
    pub(super) fn charge_bytes(&mut self, what: &dyn Fn() -> String, bytes: usize) -> Result<Charge, Fail> {
        if !self.mem.on() {
            return Ok(Charge::default());
        }
        #[cfg(test)]
        if is_refused() {
            return Err(self.mem.no_room(&what(), bytes));
        }
        loop {
            // (looked at before: the last of the others may end between the refusal and a look after it)
            let waits = self.mem.waits();
            let store = &mut self.store;
            let st = &mut *self.ctx.st;
            let made = self
                .mem
                .charge(what, bytes, &mut |want| evict_own(store, st, want));
            match &made {
                Err(e) if of_the_process(e) && waits => {
                    self.tick(0)?;
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                _ => return made,
            }
        }
    }

    /// Reserves `bytes` for `what` until the evaluation ends (results kept in the storage cache:
    /// counted with the query, then with what the session keeps).
    pub(super) fn keep_charge(&mut self, what: &dyn Fn() -> String, bytes: usize) -> Result<(), Fail> {
        if !self.mem.on() {
            return Ok(());
        }
        let c = self.charge_bytes(what, bytes)?;
        self.mem.keep(c);
        Ok(())
    }

    /// [`Engine::keep_charge`] for the result of a scan that the storage cache holds.
    pub(super) fn keep_result(&mut self, bytes: usize) -> Result<(), Fail> {
        let c = self.charge_bytes(&|| "a grouped scan's result".into(), bytes)?;
        if self.mem.on() {
            self.mem.results.push(c);
        }
        Ok(())
    }

    /// Lets go of the results of scans, what the storage cache holds of them too: what comes next has other groups.
    pub(super) fn forget_results(&mut self) {
        if !self.mem.on() {
            return;
        }
        if let Some(s) = &mut self.store {
            s.drop_results();
        }
        self.mem.results.clear();
    }

    /// [`Engine::forget_results`] where there is less room than they take.
    pub(super) fn forget_results_for_room(&mut self) {
        let held = self
            .mem
            .results
            .iter()
            .fold(0usize, |b, c| b.saturating_add(c.bytes));
        if held > 0 && self.mem.room() < held {
            self.forget_results();
        }
    }

    /// [`Engine::keep_charge`] that does not fail the query: `false` when the bytes do not fit (the
    /// caller then drops what they are for).
    pub(super) fn keep_soft(&mut self, what: &dyn Fn() -> String, bytes: usize) -> bool {
        if !self.mem.on() {
            return true;
        }
        let (refused, wanted) = (self.mem.refused, self.mem.wanted);
        match self.charge_bytes(what, bytes) {
            Ok(c) => {
                self.mem.keep(c);
                true
            }
            Err(_) => {
                (self.mem.refused, self.mem.wanted) = (refused, wanted);
                self.mem.left_out = self.mem.left_out.saturating_add(1);
                false
            }
        }
    }

    /// [`Engine::keep_soft`] for the numbers of a grouping's combinations, which the storage cache holds with the results of scans.
    pub(super) fn keep_soft_result(&mut self, what: &dyn Fn() -> String, bytes: usize) -> bool {
        if !self.mem.on() {
            return true;
        }
        let (refused, wanted) = (self.mem.refused, self.mem.wanted);
        match self.charge_bytes(what, bytes) {
            Ok(c) => {
                self.mem.results.push(c);
                true
            }
            Err(_) => {
                (self.mem.refused, self.mem.wanted) = (refused, wanted);
                self.mem.left_out = self.mem.left_out.saturating_add(1);
                false
            }
        }
    }

    /// Counts a table an expression built while it lives ([`QueryMem::hold`]).
    #[cfg(test)]
    pub(super) fn hold_tab(&mut self, t: &Tab, what: &dyn Fn() -> String) -> Result<(), Fail> {
        if !self.mem.on() {
            return Ok(());
        }
        let store = &mut self.store;
        let st = &mut *self.ctx.st;
        self.mem.hold(t, what, &mut |want| evict_own(store, st, want))
    }

    /// Counts materialized rows while they live ([`QueryMem::hold_tuples`]).
    pub(super) fn hold_rows(
        &mut self,
        rows: &Tuples,
        width: usize,
        what: &dyn Fn() -> String,
    ) -> Result<(), Fail> {
        if !self.mem.on() {
            return Ok(());
        }
        let store = &mut self.store;
        let st = &mut *self.ctx.st;
        self.mem
            .hold_tuples(rows, width, what, &mut |want| evict_own(store, st, want))
    }

    /// Counts a row mask while it lives ([`QueryMem::hold_mask`]).
    pub(super) fn hold_mask(&mut self, m: &Arc<Vec<bool>>, what: &dyn Fn() -> String) -> Result<(), Fail> {
        if !self.mem.on() {
            return Ok(());
        }
        let store = &mut self.store;
        let st = &mut *self.ctx.st;
        self.mem
            .hold_mask(m, what, &mut |want| evict_own(store, st, want))
    }

    /// Reserves the states of a grouped scan (`what` over `rows` rows into `groups` groups of
    /// `group_bytes`) and returns the most bytes its routed rows may hold: three quarters of what
    /// the query's cap leaves beside the states (no cap: no bound), so that a high-cardinality scan routes its rows by
    /// windows instead of all at once (`bicraft_scan::scan_groups_within`).
    pub(super) fn grouped_scan_charge(
        &mut self,
        what: &str,
        rows: usize,
        groups: usize,
        group_bytes: usize,
    ) -> Result<(Charge, usize), Fail> {
        self.grouped_scan_charge_in(what, rows, groups, group_bytes, usize::MAX)
    }

    /// [`Engine::grouped_scan_charge`] for a scan whose workers' states are held to `max_states`
    /// bytes together (`bicraft_scan::scan_groups_range`).
    pub(super) fn grouped_scan_charge_in(
        &mut self,
        what: &str,
        rows: usize,
        groups: usize,
        group_bytes: usize,
        max_states: usize,
    ) -> Result<(Charge, usize), Fail> {
        if !self.mem.on() {
            return Ok((Charge::default(), usize::MAX));
        }
        // the routed rows take what the states (and their join) leave, with some margin
        let states = groups.saturating_mul(group_bytes).saturating_mul(2);
        let routed = (self.mem.room().saturating_sub(states) / 4)
            .saturating_mul(3)
            .max(1 << 20);
        let c = self.charge_bytes(
            &|| format!("the grouped scan of {what} ({groups} groups)"),
            bicraft_scan::scan_groups_range_bytes(rows, groups, group_bytes, routed, max_states),
        )?;
        Ok((c, routed))
    }

    /// The threads of a scan of `rows` rows whose workers each hold `sink_bytes` of state, fewer
    /// when their states would not fit in what the query's cap leaves, with the reservation of
    /// those states (the first worker's becomes the result).
    pub(super) fn scan_threads(
        &mut self,
        rows: usize,
        sink_bytes: usize,
        what: &dyn Fn() -> String,
    ) -> Result<(usize, Charge), Fail> {
        let threads = bicraft_scan::threads_for(rows, sink_bytes);
        if !self.mem.on() || sink_bytes == 0 {
            return Ok((threads, Charge::default()));
        }
        let fit = (self.mem.room() / sink_bytes).max(1);
        let threads = threads.min(fit).max(1);
        let c = self.charge_bytes(what, sink_bytes.saturating_mul(threads))?;
        Ok((threads, c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(s: &'static str) -> impl Fn() -> String {
        move || s.to_string()
    }

    /// A pool of its own, without a limit (the process' may have one in other tests).
    fn free_pool() -> &'static bicraft_mem::Pool {
        Box::leak(Box::new(bicraft_mem::Pool::new()))
    }

    #[test]
    fn charges_go_to_the_pool_under_a_limit_and_refusals_say_so() {
        let pool = free_pool();
        pool.set_limit(Some(10_000));
        let mut m = QueryMem::new(None, pool, false);
        assert!(m.on());
        assert_eq!(pool.stats().active_queries, 1);
        let a = m.charge(&named("a"), 6_000, &mut |_| 0).unwrap();
        assert_eq!(pool.stats().class(bicraft_mem::Class::Query), 6_000);
        assert_eq!(m.room(), 4_000);
        let mut asked = 0;
        let e = m.charge(&named("the scan"), 5_000, &mut |w| {
            asked = w;
            0
        });
        let Err(Fail::Miss(Miss::Error(t))) = e else {
            panic!("refused")
        };
        assert!(
            t.contains("more memory than the process allows: the scan needs 5000 bytes"),
            "{t}"
        );
        assert!(t.contains("memory limit of 10000 bytes"), "{t}");
        assert_eq!(asked, 1_000, "the session was asked for what was missing");
        drop(a);
        drop(m);
        let s = pool.stats();
        assert_eq!((s.used, s.active_queries), (0, 0));
        // room told to lack before it is asked for, under a cap of the query's own that has it: the others hold it, and the
        // question is asked again in its turn (G1154)
        let mut m = QueryMem::new(Some(9_000), pool, false);
        let beside = pool.reserve(bicraft_mem::Class::Query, 7_000).unwrap();
        for (bytes, others) in [(5_000, true), (9_500, false)] {
            let Fail::Miss(Miss::Error(t)) = m.no_room("the parts", bytes) else {
                panic!("an error")
            };
            assert_eq!(bicraft_mem::Refused::is_said_in(&t), others, "{t}");
        }
        drop((beside, m));
        // background work: no ticket, its own class
        let mut b = QueryMem::new(None, pool, true);
        let c = b.charge(&named("b"), 100, &mut |_| 0).unwrap();
        assert_eq!(pool.stats().class(bicraft_mem::Class::Background), 100);
        assert_eq!(pool.stats().active_queries, 0);
        drop(c);
        assert_eq!(pool.stats().used, 0);
    }

    #[test]
    fn charges_are_released_when_dropped_and_refusals_name_the_part() {
        let mut m = QueryMem::new(Some(1000), free_pool(), false);
        let a = m.charge(&named("a"), 600, &mut |_| 0).unwrap();
        assert_eq!(m.used(), 600);
        let e = m.charge(&named("the grouping"), 500, &mut |_| 0).unwrap_err();
        let Fail::Miss(Miss::Error(t)) = e else {
            panic!("an error")
        };
        assert!(t.contains("the grouping needs 500 bytes"), "{t}");
        assert!(t.contains("600 bytes already held"), "{t}");
        assert!(t.contains("cap of 1000 bytes"), "{t}");
        assert_eq!(m.refused, 1);
        drop(a);
        assert_eq!(m.used(), 0);
        let b = m.charge(&named("b"), 1000, &mut |_| 0).unwrap();
        assert_eq!(m.peak(), 1000);
        drop(b);
        assert_eq!(m.used(), 0);
    }

    #[test]
    fn without_a_cap_nothing_is_counted() {
        let mut m = QueryMem::new(None, free_pool(), false);
        let c = m.charge(&named("x"), usize::MAX, &mut |_| 0).unwrap();
        assert_eq!(c.bytes(), 0);
        assert_eq!(m.used(), 0);
        assert_eq!(m.room(), usize::MAX);
    }

    #[test]
    fn held_tables_count_while_they_live() {
        let mut m = QueryMem::new(Some(64 << 20), free_pool(), false);
        let rows: Vec<u32> = (0..1_000_000).collect();
        let t = Tab::rows_of(0, rows);
        m.hold(&t, &named("t"), &mut |_| 0).unwrap();
        let held = m.used();
        assert!(held >= 4_000_000, "{held}");
        // the same table again: counted once
        let t2 = t.clone();
        m.hold(&t2, &named("t"), &mut |_| 0).unwrap();
        assert_eq!(m.used(), held);
        drop(t);
        drop(t2);
        assert_eq!(m.room(), 64 << 20, "released with its last reference");
        assert_eq!(m.used(), 0);
        // a small table is not counted
        let small = Tab::rows_of(0, vec![1, 2, 3]);
        m.hold(&small, &named("s"), &mut |_| 0).unwrap();
        assert_eq!(m.used(), 0);
    }

    #[test]
    fn a_table_over_the_cap_is_refused() {
        let mut m = QueryMem::new(Some(1 << 20), free_pool(), false);
        let rows: Vec<Vec<V>> = (0..100_000)
            .map(|i| vec![V::Num(f64::from(i)), V::Blank])
            .collect();
        let t = Tab::tuples(Vec::new(), rows);
        assert!(m.hold(&t, &named("FILTER"), &mut |_| 0).is_err());
        assert_eq!(m.used(), 0);
    }
}
