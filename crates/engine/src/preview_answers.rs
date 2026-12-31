//! The visuals' answers a session keeps for all its callers (`docs/dev/web-deployment.md`, "Many
//! readers"): the readers of one report ask the same questions, and each question is evaluated
//! once.
//!
//! Role: cache visual row (server)
//!
//! - **Whose rows.** An answer is kept under whose rows it was computed from ([`Rows`]: the data as
//!   stored, or one set of model roles) and its key (the data, the model, the visual, its filters,
//!   the day). The two are compared whole: callers under other roles never meet.
//! - **Without the evaluation state.** The evaluation state is held for a whole evaluation; an
//!   answer already here is given while another one runs.
//! - **Once.** An evaluation takes its question's turn ([`Answers::ask`]); another caller with the
//!   same question waits for it ([`Answers::wait`]) and holds no state meanwhile, so nobody waits
//!   for someone who waits for them.
//! - **Bounded.** The answers hold [`MAX_BYTES`] at most (a quarter of the memory budget when there
//!   is one), counted in the process' memory pool under a limit; the least recently used go first.
//!   A server's session never changes, so nothing else would ever empty them.
//! - **A refusal for memory or time is not for ever.** Others let go of what they held, and what the
//!   refused evaluation prepared (its columns, its scans) is there for the next: it is given for
//!   [`REFUSED_FOR`], then the question is evaluated again. One that ran out of time again is given twice as
//!   long each time, since each try takes all the time there is.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::filters::Applied;
use super::fork::StateRef;
use super::rls::{Ident, Share, When};
use super::{PreviewCache, PreviewLimits, Short, State, general, rls};
use crate::Session;
use crate::visual_rows::{Held, Wholes};
use bicraft_report::Visual;

/// Most bytes the answers hold together (estimated, [`weight`]) without a memory budget.
const MAX_BYTES: usize = 256 << 20;
/// How long a refusal for want of memory or time is given: a page read again and again does not try each
/// time.
const REFUSED_FOR: Duration = Duration::from_secs(10);
/// Most times [`REFUSED_FOR`] is doubled.
const MOST_DOUBLED: u32 = 6;
/// Longest wait between two looks at the caller's cancel flag.
const LOOK: Duration = Duration::from_millis(50);

/// Whose rows an answer was computed from: every row (`None`), or those some model roles keep.
pub(super) type Rows = Option<Arc<Ident>>;

type Key = (Rows, u64);

#[derive(Default)]
pub(super) struct Answers {
    kept: Mutex<Kept>,
    /// Notified when an evaluation ends its turn.
    ended: Condvar,
    /// The whole results of the visuals last read in windows (`visual.rows`), cut into windows
    /// without evaluating them again.
    wholes: Mutex<Wholes<Key>>,
    /// How many times the caches of the session were emptied ([`super::emptied`]).
    emptied: AtomicU64,
    /// What the last save of the session left as it was.
    saved: Mutex<Saved>,
}

/// The data and the model of the answers kept, over a save that changed no row ([`super::before_save`]).
#[derive(Default)]
struct Saved {
    /// The fingerprint of the file it wrote.
    file: Option<u64>,
    /// The generation of the data and the hash of the model once they are saved, and those the answers are kept under.
    same: Option<(Version, Version)>,
}

/// A generation of the data, and the hash of a model.
pub(super) type Version = (u64, u64);

#[derive(Default)]
struct Kept {
    /// Each answer, its weight and when it was last given.
    answers: HashMap<Key, (Arc<Value>, usize, u64)>,
    /// The refusals for want of memory or time among them, and those whose time is over.
    refused: HashMap<Key, Refused>,
    bytes: usize,
    tick: u64,
    /// The questions being evaluated now.
    running: HashSet<Key>,
    /// Tests: the turns given.
    #[cfg(test)]
    turns: u64,
    /// The memory budget's share, when there is one.
    cap: Option<usize>,
    res: bicraft_mem::Reservation,
}

/// A refusal that another evaluation may not give.
struct Refused {
    at: Instant,
    given_for: Duration,
    /// How many times in a row there was no time.
    late: u32,
}

/// What [`Answers::ask`] says of a question.
pub(super) enum Ask<'a> {
    Kept(Arc<Value>),
    /// Another caller evaluates it.
    Running,
    /// The caller evaluates it, and gives the answer with [`Turn::keep`].
    Mine(Turn<'a>),
}

/// A question the caller evaluates; its turn ends when dropped.
pub(super) struct Turn<'a> {
    answers: &'a Answers,
    key: Key,
}

impl Turn<'_> {
    /// Keeps `answer`, computed from the rows of `rows` (the caller's alone when the evaluation read
    /// who they are).
    pub(super) fn keep(self, rows: &Rows, answer: Arc<Value>) {
        self.answers.insert(rows, self.key.1, answer);
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.answers.lock().running.remove(&self.key);
        self.answers.ended.notify_all();
    }
}

impl Answers {
    fn lock(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn get(&self, rows: &Rows, key: u64) -> Option<Arc<Value>> {
        self.lock().get(&(rows.clone(), key))
    }

    pub(super) fn ask(&self, rows: &Rows, key: u64) -> Ask<'_> {
        let key = (rows.clone(), key);
        let mut g = self.lock();
        if let Some(a) = g.get(&key) {
            return Ask::Kept(a);
        }
        if !g.running.insert(key.clone()) {
            return Ask::Running;
        }
        #[cfg(test)]
        {
            g.turns += 1;
        }
        Ask::Mine(Turn { answers: self, key })
    }

    /// Waits until nobody evaluates the question, or `until`, or `stop`. The caller holds no
    /// evaluation state: the one it waits for may need it.
    pub(super) fn wait(&self, rows: &Rows, key: u64, until: Instant, stop: &dyn Fn() -> bool) {
        let key = (rows.clone(), key);
        let mut g = self.lock();
        while g.running.contains(&key) && !stop() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            g = self
                .ended
                .wait_timeout(g, left.min(LOOK))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    pub(super) fn insert(&self, rows: &Rows, key: u64, answer: Arc<Value>) {
        let size = weight(&answer);
        self.lock().insert((rows.clone(), key), answer, size);
    }

    pub(super) fn wholes(&self) -> MutexGuard<'_, Wholes<Key>> {
        self.wholes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Drops the whole results kept, for a reservation that does not fit under the memory limit: the
    /// bytes given back (none while a caller reads them).
    pub(super) fn release_wholes(&self) -> usize {
        self.wholes.try_lock().map_or(0, |mut w| w.release())
    }

    fn saved(&self) -> MutexGuard<'_, Saved> {
        self.saved.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The version whose answers are those of `now`: itself, or the one that the last save wrote.
    pub(super) fn version_of(&self, now: Version) -> Version {
        self.saved()
            .same
            .filter(|(saved, _)| *saved == now)
            .map_or(now, |(_, kept)| kept)
    }

    /// The file of the fingerprint `file` holds the rows of the answers kept: reading it drops none.
    pub(super) fn expect(&self, file: u64) {
        self.saved().file = Some(file);
    }

    pub(super) fn expects(&self, file: u64) -> bool {
        self.saved().file == Some(file)
    }

    /// `saved` is what `kept` was before the save.
    pub(super) fn saved_as(&self, saved: Version, kept: Version) {
        *self.saved() = Saved {
            file: None,
            same: Some((saved, kept)),
        };
    }

    pub(super) fn clear(&self) {
        *self.saved() = Saved::default();
        self.wholes().clear();
        let mut g = self.lock();
        g.answers.clear();
        g.refused.clear();
        g.bytes = 0;
        g.res.set(0);
    }

    /// How many times the caches of the session were emptied: a state that saw fewer empties its own before it
    /// answers ([`super::State::follow_emptied`]).
    pub(super) fn emptied(&self) -> u64 {
        self.emptied.load(Ordering::Acquire)
    }

    pub(super) fn empty(&self) {
        self.emptied.fetch_add(1, Ordering::AcqRel);
    }

    pub(super) fn len(&self) -> usize {
        self.lock().answers.len()
    }

    /// The memory budget and the pool of the session's evaluations.
    pub(super) fn follow(&self, budget: Option<usize>, pool: &'static bicraft_mem::Pool) {
        let mut g = self.lock();
        g.cap = budget.map(|b| b / 4);
        if !g.res.is_bound() && pool.limit().is_some() {
            g.res = pool.empty(bicraft_mem::Class::Kept);
            let bytes = g.bytes;
            g.res.set(bytes);
        }
        let cap = g.cap();
        g.shrink(cap);
    }

    /// What `dax.memory` says of them: the answers, and the whole results kept for their windows.
    pub(super) fn report(&self) -> Value {
        let (kept, bytes) = {
            let g = self.lock();
            (g.answers.len(), g.bytes)
        };
        json!({"kept": kept, "bytes": bytes, "window_bytes": self.wholes().bytes()})
    }

    /// Has the refusals made `ago` earlier than they were (tests).
    #[cfg(test)]
    pub(super) fn let_pass(&self, ago: Duration) {
        for r in self.lock().refused.values_mut() {
            r.at = r.at.checked_sub(ago).unwrap();
        }
    }

    /// The bytes held (tests).
    #[cfg(test)]
    pub(super) fn bytes(&self) -> usize {
        self.lock().bytes
    }
}

impl bicraft_mem::Evictor for Answers {
    fn evict(&self, want: usize) -> usize {
        // the whole results first: their windows evaluate them again
        let freed = self.release_wholes();
        let Some(left) = want.checked_sub(freed).filter(|left| *left > 0) else {
            return freed;
        };
        let Ok(mut g) = self.kept.try_lock() else {
            return freed;
        };
        let before = g.bytes;
        g.shrink(before.saturating_sub(left));
        freed.saturating_add(before.saturating_sub(g.bytes))
    }
}

impl Kept {
    fn cap(&self) -> usize {
        self.cap.unwrap_or(MAX_BYTES).min(MAX_BYTES)
    }

    fn get(&mut self, key: &Key) -> Option<Arc<Value>> {
        if self
            .refused
            .get(key)
            .is_some_and(|r| r.at.elapsed() >= r.given_for)
        {
            // (that it was refused stays known until it is answered)
            self.forget(key);
        }
        self.tick = self.tick.saturating_add(1);
        let (answer, _, used) = self.answers.get_mut(key)?;
        *used = self.tick;
        Some(Arc::clone(answer))
    }

    fn insert(&mut self, key: Key, answer: Arc<Value>, size: usize) {
        let late = self.refused.get(&key).map_or(0, |r| r.late);
        self.remove(&key);
        let cap = self.cap();
        if size > cap / 4 {
            return;
        }
        if self.bytes.saturating_add(size) > cap {
            // a quarter at once: the next answers then need no other look at them all
            self.shrink((cap - cap / 4).saturating_sub(size));
        }
        if self.res.try_grow(size).is_err() {
            return;
        }
        self.tick = self.tick.saturating_add(1);
        self.bytes = self.bytes.saturating_add(size);
        if let Some(short) = super::short_for_now(&answer) {
            let late = match short {
                Short::Time => late.saturating_add(1),
                Short::Memory => 0,
            };
            let doubled = 1u32 << late.saturating_sub(1).min(MOST_DOUBLED);
            let refused = Refused {
                at: Instant::now(),
                given_for: REFUSED_FOR.saturating_mul(doubled),
                late,
            };
            self.refused.insert(key.clone(), refused);
        }
        self.answers.insert(key, (answer, size, self.tick));
    }

    fn remove(&mut self, key: &Key) {
        self.refused.remove(key);
        self.forget(key);
    }

    /// Drops the answer kept under `key`.
    fn forget(&mut self, key: &Key) {
        if let Some((_, size, _)) = self.answers.remove(key) {
            self.bytes = self.bytes.saturating_sub(size);
            self.res.shrink_to(self.bytes);
        }
    }

    /// Drops the least recently used answers until at most `bytes` are held.
    fn shrink(&mut self, bytes: usize) {
        if self.bytes <= bytes {
            return;
        }
        let mut oldest: Vec<(u64, Key)> = self.answers.iter().map(|(k, a)| (a.2, k.clone())).collect();
        oldest.sort_unstable_by_key(|(used, _)| *used);
        for (_, key) in oldest {
            if self.bytes <= bytes {
                break;
            }
            self.remove(&key);
        }
    }
}

/// About how many bytes `v` holds.
fn weight(v: &Value) -> usize {
    let own = std::mem::size_of::<Value>();
    let inside = match v {
        Value::String(s) => s.capacity(),
        Value::Array(a) => a.iter().map(weight).fold(0, usize::saturating_add),
        Value::Object(o) => o
            .iter()
            .map(|(k, v)| k.capacity().saturating_add(48).saturating_add(weight(v)))
            .fold(0, usize::saturating_add),
        _ => 0,
    };
    own.saturating_add(inside)
}

/// An evaluation state's access to the answers: those of the rows it reads.
#[derive(Clone, Default)]
pub(super) struct Results {
    pub(super) answers: Arc<Answers>,
    pub(super) rows: Rows,
}

impl Results {
    pub(super) fn get(&self, key: u64) -> Option<Arc<Value>> {
        self.answers.get(&self.rows, key)
    }

    pub(super) fn insert(&self, key: u64, answer: &Value) {
        self.answers.insert(&self.rows, key, Arc::new(answer.clone()));
    }
}

/// A caller asking for answers: the evaluation state is taken at the first question that has none.
pub(super) struct Asker<'a> {
    s: &'a Session,
    pub(super) results: Results,
    st: Option<StateRef<'a>>,
    data: Option<(u64, u64)>,
}

impl<'a> Asker<'a> {
    pub(super) fn new(s: &'a Session) -> Self {
        let mut asker = Asker {
            s,
            results: Results {
                answers: Arc::clone(&s.preview.answers),
                rows: s.preview.rows_now(s),
            },
            st: None,
            data: None,
        };
        // the caller's own until its state says whose rows it shares
        let own = |rows: &Rows| rows.as_ref().is_some_and(|r| r.share == Share::Own);
        // (the sources may answer without it)
        if own(&asker.results.rows) && !rls::groups::may(s) {
            asker.state();
        }
        asker
    }

    pub(super) fn state(&mut self) -> &mut State {
        let st = self.st.get_or_insert_with(|| self.s.preview.acquire(self.s));
        self.results.rows.clone_from(&st.results.rows);
        st
    }

    /// What `run` gives of visual `v` under `applied`, the question `key`: over the groups a source sends of the rows the
    /// caller's roles keep, else on the evaluation state.
    pub(super) fn evaluate(
        &mut self,
        key: Option<u64>,
        v: &Visual,
        applied: &Applied,
        mut run: impl FnMut(&mut State) -> Value,
    ) -> Value {
        if let Some(d) = rls::groups::answer(self.s, v, applied, &mut run) {
            return d;
        }
        // (the caller may share the rows of another, who asked before)
        let before = self.results.rows.clone();
        self.state();
        if self.results.rows != before
            && let Some(d) = key.and_then(|k| self.results.get(k))
        {
            return Value::clone(&d);
        }
        run(self.state())
    }

    /// Adds the formats of the values of `d` (`general::formats::add`).
    pub(super) fn formats(&mut self, v: &Visual, applied: &Applied, limits: &PreviewLimits, d: &mut Value) {
        let s = self.s;
        *d = self.evaluate(None, v, applied, |st| {
            let mut d = d.clone();
            general::formats::add(s, st, v, applied, limits, &mut d);
            d
        });
    }

    /// The pool of the session's evaluations.
    pub(super) fn pool(&mut self) -> &'static bicraft_mem::Pool {
        match &self.st {
            Some(st) => st.memory.pool(),
            None => self.s.preview.acquire_raw(self.s).memory.pool(),
        }
    }

    /// The evaluation state, when it is taken.
    pub(super) fn held(&mut self) -> Option<&mut State> {
        self.st.as_deref_mut()
    }

    /// Gives the evaluation state back: before waiting for another caller, who may need it.
    pub(super) fn release(&mut self) {
        self.st = None;
    }

    /// The generation of the data and the hash of the model, parts of every key.
    pub(super) fn data(&mut self) -> (u64, u64) {
        let known = || {
            let now = self.s.preview.data_now(self.s)?;
            Some(self.s.preview.answers.version_of(now))
        };
        if let Some(d) = self.data.or_else(known) {
            self.data = Some(d);
            return d;
        }
        let s = self.s;
        // (the sources may answer without the state of the caller's roles, which is of the same data)
        let now = if rls::groups::may(s) {
            let mut st = s.preview.acquire_raw(s);
            (st.generation, st.model_hash(s))
        } else {
            let st = self.state();
            (st.generation, st.model_hash(s))
        };
        let d = s.preview.answers.version_of(now);
        self.data = Some(d);
        d
    }

    /// Whose answers this caller's evaluation gives: the caller's alone once it read who they are.
    pub(super) fn rows(&self) -> Rows {
        match &self.st {
            Some(st) if st.asked_who() => self.s.preview.own_rows(self.s),
            _ => self.results.rows.clone(),
        }
    }

    /// Keeps `answer`, unless its evaluation was stopped.
    pub(super) fn keep(&self, key: u64, answer: &Value) {
        if !self.s.is_cancelled() {
            self.results
                .answers
                .insert(&self.rows(), key, Arc::new(answer.clone()));
        }
    }

    /// Whether the answer of `key` is kept.
    pub(super) fn kept(&self, key: u64) -> bool {
        self.results.answers.get(&self.rows(), key).is_some()
    }

    /// The answer kept under `key`; else the caller's turn to evaluate it (`None`: another caller's
    /// evaluation went on past `until`).
    pub(super) fn turn(&mut self, key: u64, until: Instant) -> Result<Arc<Value>, Option<Turn<'a>>> {
        loop {
            match self.s.preview.answers.ask(&self.results.rows, key) {
                Ask::Kept(d) => return Ok(d),
                Ask::Mine(turn) => return Err(Some(turn)),
                Ask::Running => {
                    if Instant::now() >= until || self.s.is_cancelled() {
                        return Err(None);
                    }
                    self.release();
                    let stop = || self.s.is_cancelled();
                    self.results.answers.wait(&self.results.rows, key, until, &stop);
                }
            }
        }
    }

    /// The answer kept under `key`, else what `evaluate` gives.
    pub(super) fn answer(
        &mut self,
        key: u64,
        v: &Visual,
        applied: &Applied,
        run: impl FnMut(&mut State) -> Value,
    ) -> Arc<Value> {
        let turn = match self.turn(key, Instant::now() + TURN) {
            Ok(d) => return d,
            Err(turn) => turn,
        };
        let d = Arc::new(self.evaluate(Some(key), v, applied, run));
        if let Some(turn) = turn.filter(|_| !self.s.is_cancelled()) {
            turn.keep(&self.rows(), Arc::clone(&d));
        }
        d
    }

    /// The whole result kept under `key` for its windows.
    pub(super) fn whole(&self, key: u64) -> Option<Arc<Held>> {
        self.results
            .answers
            .wholes()
            .get((self.results.rows.clone(), key))
    }
}

/// Longest wait for another caller's evaluation of a small question.
const TURN: Duration = Duration::from_secs(5);

impl PreviewCache {
    /// Tests: the answers kept now.
    #[cfg(test)]
    pub(crate) fn answers_kept(&self) -> usize {
        self.answers.len()
    }

    /// Tests: the questions evaluated so far.
    #[cfg(test)]
    pub(crate) fn turns(&self) -> u64 {
        self.answers.lock().turns
    }

    /// Whose rows the current call reads.
    fn rows_now(&self, s: &Session) -> Rows {
        let served = crate::call_scope::served_now().is_some();
        s.security_now()
            .map(|v| Arc::new(self.secured.ident(s, &v, served)))
    }

    /// The same, the caller told apart from the others who hold the same roles.
    fn own_rows(&self, s: &Session) -> Rows {
        let served = crate::call_scope::served_now().is_some();
        s.security_now().map(|who| {
            Arc::new(Ident {
                who,
                served,
                share: Share::Own,
                when: When::of(s),
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interact::ViewAs;

    fn role(name: &str) -> Rows {
        let v = ViewAs {
            roles: vec![name.into()],
            ..ViewAs::default()
        };
        Some(Arc::new(Ident {
            who: Ok(v),
            served: true,
            share: Share::Roles,
            when: When::default(),
        }))
    }

    #[test]
    fn an_answer_is_given_under_the_rows_it_was_computed_from_only() {
        let a = Answers::default();
        a.insert(&role("East"), 1, Arc::new(json!("east")));
        assert_eq!(a.get(&role("East"), 1).as_deref(), Some(&json!("east")));
        assert!(a.get(&role("West"), 1).is_none());
        assert!(a.get(&None, 1).is_none());
        assert!(matches!(a.ask(&role("West"), 1), Ask::Mine(_)));
    }

    #[test]
    fn a_question_is_evaluated_once_at_a_time() {
        let a = Answers::default();
        let Ask::Mine(turn) = a.ask(&None, 7) else {
            panic!("the first caller evaluates it");
        };
        assert!(matches!(a.ask(&None, 7), Ask::Running));
        std::thread::scope(|s| {
            let waiting = s.spawn(|| {
                a.wait(&None, 7, Instant::now() + Duration::from_secs(60), &|| false);
                a.get(&None, 7)
            });
            turn.keep(&None, Arc::new(json!([1])));
            assert_eq!(waiting.join().unwrap().as_deref(), Some(&json!([1])));
        });
        // a turn that gave nothing leaves the question to the next caller
        drop(a.ask(&None, 8));
        assert!(matches!(a.ask(&None, 8), Ask::Mine(_)));
    }

    #[test]
    fn a_caller_who_left_stops_waiting() {
        let a = Answers::default();
        let _turn = a.ask(&None, 1);
        let start = Instant::now();
        a.wait(&None, 1, start + Duration::from_secs(600), &|| true);
        assert!(start.elapsed() < Duration::from_secs(300));
    }

    #[test]
    fn a_refusal_for_memory_is_asked_again_after_a_while() {
        let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
        pool.set_limit(Some(1000));
        let e = pool.reserve(bicraft_mem::Class::Query, 2000).unwrap_err();
        let a = Answers::default();
        let refused = json!({"status": "error", "reason": format!("a column needs 2 KB: {e}")});
        a.insert(&None, 1, Arc::new(refused));
        a.insert(
            &None,
            2,
            Arc::new(json!({"status": "error", "reason": "unknown column"})),
        );
        assert!(a.get(&None, 1).is_some(), "not at each read");
        // as if both were made a while ago
        a.let_pass(REFUSED_FOR);
        assert!(matches!(a.ask(&None, 1), Ask::Mine(_)));
        assert!(a.get(&None, 2).is_some(), "the memory changes nothing to it");
    }

    #[test]
    fn a_refusal_for_time_is_asked_again_later_each_time() {
        let late = json!({"status": "unsupported", "reason": super::super::general::TIME_CAP});
        // (a table shown without the total that there was no time for is not one to keep either)
        let cut = json!({"status": "ok", "cut_short": [{"what": "totals", "why": super::super::general::TIME_CAP}]});
        for refused in [late, cut] {
            let a = Answers::default();
            let again = |a: &Answers| matches!(a.ask(&None, 1), Ask::Mine(_));
            a.insert(&None, 1, Arc::new(refused.clone()));
            assert!(!again(&a), "not at each read");
            a.let_pass(REFUSED_FOR);
            assert!(again(&a), "{refused}");
            a.insert(&None, 1, Arc::new(refused.clone()));
            a.let_pass(REFUSED_FOR);
            assert!(!again(&a), "each try takes all the time there is");
            a.let_pass(REFUSED_FOR);
            assert!(again(&a));
            // an answer is kept, and the refusals before it are forgotten
            a.insert(&None, 1, Arc::new(json!({"status": "ok"})));
            a.let_pass(REFUSED_FOR * 100);
            assert!(!again(&a));
            a.insert(&None, 1, Arc::new(refused));
            a.let_pass(REFUSED_FOR);
            assert!(again(&a));
        }
    }

    #[test]
    fn the_least_recently_used_answers_make_room() {
        let a = Answers::default();
        let big = Arc::new(json!("x".repeat(1 << 20)));
        a.follow(Some(40 << 20), bicraft_mem::global());
        for k in 0..100 {
            a.insert(&None, k, Arc::clone(&big));
            assert!(a.get(&None, 0).is_some(), "used all the time, at {k}");
            assert!(a.bytes() <= 10 << 20, "{}", a.bytes());
        }
        assert!(a.get(&None, 1).is_none() && a.get(&None, 99).is_some());
        // an answer too large to keep takes nothing away
        let kept = a.len();
        a.insert(&None, 200, Arc::new(json!("x".repeat(9 << 20))));
        assert_eq!(a.len(), kept);
        a.clear();
        assert_eq!((a.len(), a.bytes()), (0, 0));
    }
}
