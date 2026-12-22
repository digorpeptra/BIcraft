//! The tables of a query's steps kept between its evaluations, and the cancellation of an
//! evaluation (G221; docs/formats/data-sources.md, *Step tables kept between previews*).
//!
//! Role: cache step table
//!
//! An evaluation given a [`StepReuse`] ([`crate::SourceOptions::reuse`]) keeps, once it succeeds,
//! the table each step of its query holds whole: the bindings of its outermost `let` (or of the
//! `let` a one-binding wrapper binds, as `query.preview` wraps a query) whose value was evaluated
//! in full, or read for its first rows when those were all of its rows. A step whose value is not
//! a plain table (a lazy or connector table, a cube, nested tables, records, lists, functions,
//! binary values, column types with facets or fields), a step evaluated only for its first rows,
//! and every step of an evaluation that read something without a stamp (a connector, the clock)
//! is not kept. Each table is kept under a key of everything its value depends on: the step's
//! expression and those of the steps it reads (directly or not), by structure so that a step
//! renamed keeps its key (`step_keys`), the other queries' text, the culture, the folders file
//! functions may read, the connectors allowed, the privacy settings; with the stamps (size and
//! modification time) of the local files and folders the evaluation read. A later evaluation of a
//! query holding the same step starts from the kept table instead of evaluating it, when every
//! stamp is still the same (a file changed on disk drops it), and passes on to the steps that read
//! it what the privacy firewall followed in it.
//!
//! The store ([`StepStore`]) holds the tables within a byte budget, the least recently used
//! dropped first. A [`Cancel`] stops an evaluation where its time budget is checked: it fails
//! with [`CANCELLED`], and keeps nothing.

use std::collections::{HashMap, HashSet};
use std::hash::Hasher as _;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::step_keys::{Outside, may_observe, step_keys};
use super::{Frame, Interp, Slot};
use crate::m::ast::{Bindings, Expr};
use crate::m::cols::{Cells, Col, Flat, Rows};
use crate::m::firewall::Target;
use crate::m::value::{Column, Facet, Kind, MError, MType, Num, Res, Table, Value};
use crate::stamp::SourceKind;

/// The message of an evaluation stopped by its [`Cancel`] (an [`crate::Error::LimitExceeded`]).
pub const CANCELLED: &str = "the M evaluation was cancelled";

/// Most steps of a query whose tables are kept.
const MAX_STEPS: usize = 10_000;
/// The share of the store's budget one table may take at most (1 / this).
const MAX_SHARE: usize = 4;

/// The flags that stop an evaluation: raised by another thread, read where the evaluation checks
/// its time budget. Clones share the flags.
#[derive(Clone, Default)]
pub struct Cancel(Vec<Arc<AtomicBool>>);

impl Cancel {
    /// Stopped when any of `flags` is raised.
    pub fn new(flags: Vec<Arc<AtomicBool>>) -> Self {
        Self(flags)
    }

    /// Whether a flag is raised.
    pub fn is_raised(&self) -> bool {
        self.0.iter().any(|f| f.load(Ordering::Relaxed))
    }
}

impl PartialEq for Cancel {
    fn eq(&self, other: &Self) -> bool {
        self.0.len() == other.0.len() && self.0.iter().zip(&other.0).all(|(a, b)| Arc::ptr_eq(a, b))
    }
}

impl std::fmt::Debug for Cancel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Cancel").field(&self.is_raised()).finish()
    }
}

/// The key of a step's table: two hashes of what its value depends on.
pub(super) type Key = (u64, u64);

/// A kept cell: an M value that holds nothing of the evaluator.
#[derive(Debug)]
enum Cell {
    Null,
    Logical(bool),
    Number(Num),
    Text(Box<str>),
    Date(i64),
    DateTime(i64),
    DateTimeZone(i64, i32),
    Time(i64),
    Duration(i64),
    Error(Box<KeptError>),
}

/// A kept error value; its detail, parameters and code are cells without errors.
#[derive(Debug)]
struct KeptError {
    reason: String,
    message: String,
    detail: Cell,
    parameters: Cell,
    code: Cell,
    view: bool,
}

#[derive(Debug)]
struct KeptColumn {
    name: Box<str>,
    kind: Kind,
    nullable: bool,
    facet: Facet,
}

/// A kept column: its cells, shared with the table it was kept from, and the odd ones.
#[derive(Debug)]
struct KeptCells {
    flat: Arc<Flat>,
    odd: Vec<Cell>,
}

/// A step's table, and what reading it again needs.
#[derive(Debug)]
pub(crate) struct Kept {
    columns: Vec<KeptColumn>,
    len: usize,
    cells: Vec<KeptCells>,
    keys: Vec<(Vec<Box<str>>, bool)>,
    partition: Option<Vec<Box<str>>>,
    bytes: usize,
    /// The local sources the evaluation that kept it read, with their stamps.
    sources: Vec<(SourceKind, PathBuf, u64)>,
    /// The protected sources whose data the privacy firewall followed into it.
    carried: Vec<Target>,
}

struct Entry {
    key: Key,
    kept: Arc<Kept>,
    used: u64,
}

#[derive(Default)]
struct Inner {
    entries: Vec<Entry>,
    bytes: usize,
    clock: u64,
}

/// The step tables kept for later evaluations, within a byte budget (the least recently used
/// dropped first). Shared by the evaluations of a session.
pub struct StepStore {
    budget: usize,
    inner: Mutex<Inner>,
}

impl std::fmt::Debug for StepStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StepStore")
            .field("budget", &self.budget)
            .field("tables", &self.len())
            .finish()
    }
}

impl StepStore {
    /// An empty store of `budget` bytes.
    pub fn new(budget: usize) -> Self {
        Self {
            budget,
            inner: Mutex::new(Inner::default()),
        }
    }

    fn with<R>(&self, f: impl FnOnce(&mut Inner) -> R) -> R {
        let mut g = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        f(&mut g)
    }

    /// Drops every table kept (Home › Refresh preview).
    pub fn clear(&self) {
        self.with(|i| {
            i.entries.clear();
            i.bytes = 0;
        });
    }

    /// The tables kept.
    pub fn len(&self) -> usize {
        self.with(|i| i.entries.len())
    }

    /// Whether no table is kept.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The bytes the tables kept take (estimated).
    pub fn bytes(&self) -> usize {
        self.with(|i| i.bytes)
    }

    fn get(&self, key: Key) -> Option<Arc<Kept>> {
        self.with(|i| {
            i.clock = i.clock.saturating_add(1);
            let now = i.clock;
            let e = i.entries.iter_mut().find(|e| e.key == key)?;
            e.used = now;
            Some(Arc::clone(&e.kept))
        })
    }

    fn contains(&self, key: Key) -> bool {
        self.with(|i| i.entries.iter().any(|e| e.key == key))
    }

    fn remove(&self, key: Key) {
        self.with(|i| {
            if let Some(at) = i.entries.iter().position(|e| e.key == key) {
                let e = i.entries.swap_remove(at);
                i.bytes = i.bytes.saturating_sub(e.kept.bytes);
            }
        });
    }

    fn put(&self, key: Key, kept: Kept) {
        let bytes = kept.bytes;
        if bytes > self.budget / MAX_SHARE {
            return;
        }
        let kept = Arc::new(kept);
        self.with(|i| {
            i.clock = i.clock.saturating_add(1);
            let used = i.clock;
            if let Some(at) = i.entries.iter().position(|e| e.key == key) {
                let e = i.entries.swap_remove(at);
                i.bytes = i.bytes.saturating_sub(e.kept.bytes);
            }
            while i.bytes.saturating_add(bytes) > self.budget {
                let Some((at, _)) = i.entries.iter().enumerate().min_by_key(|(_, e)| e.used) else {
                    break;
                };
                let e = i.entries.swap_remove(at);
                i.bytes = i.bytes.saturating_sub(e.kept.bytes);
            }
            i.bytes = i.bytes.saturating_add(bytes);
            i.entries.push(Entry { key, kept, used });
        });
    }
}

/// What the evaluations given one [`StepReuse`] did with their query's steps.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// The steps read from a kept table instead of being evaluated, in the order read.
    pub kept: Vec<String>,
    /// The steps evaluated (in full or for their first rows), in the order started.
    pub evaluated: Vec<String>,
}

/// An evaluation's access to a [`StepStore`] ([`crate::SourceOptions::reuse`]), and the
/// [`Report`] of what the evaluations given it (clones included) did.
#[derive(Clone)]
pub struct StepReuse {
    store: Arc<StepStore>,
    report: Arc<Mutex<Report>>,
}

impl StepReuse {
    /// Reads and keeps step tables in `store`, with a new report.
    pub fn new(store: Arc<StepStore>) -> Self {
        Self {
            store,
            report: Arc::new(Mutex::new(Report::default())),
        }
    }

    /// What the evaluations did so far.
    pub fn report(&self) -> Report {
        match self.report.lock() {
            Ok(r) => r.clone(),
            Err(p) => p.into_inner().clone(),
        }
    }

    fn note(&self, f: impl FnOnce(&mut Report)) {
        let mut g = match self.report.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        f(&mut g);
    }
}

impl PartialEq for StepReuse {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.store, &other.store) && Arc::ptr_eq(&self.report, &other.report)
    }
}

impl std::fmt::Debug for StepReuse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StepReuse").field("store", &self.store).finish()
    }
}

/// Two hashes of formatted text (FNV-1a and the standard library's), as one key.
pub(super) struct KeyHasher {
    fnv: u64,
    sip: std::collections::hash_map::DefaultHasher,
}

impl KeyHasher {
    pub(super) fn new() -> Self {
        Self {
            fnv: 0xcbf2_9ce4_8422_2325,
            sip: std::collections::hash_map::DefaultHasher::new(),
        }
    }

    fn eat(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.fnv ^= u64::from(*b);
            self.fnv = self.fnv.wrapping_mul(0x0100_0000_01b3);
        }
        self.sip.write(bytes);
    }

    /// A part of the key, its length first (so parts never run together).
    pub(super) fn part(&mut self, s: &str) {
        self.eat(&(s.len() as u64).to_le_bytes());
        self.eat(s.as_bytes());
    }

    pub(super) fn key(&self) -> Key {
        (self.fnv, self.sip.finish())
    }
}

/// The reuse state of one interpreter: the query's steps and their keys.
pub(crate) struct Reusing {
    reuse: StepReuse,
    /// The bindings of the query's `let`.
    target: Bindings,
    /// Each step's key; `None`: never kept (it reads a name of an enclosing scope).
    keys: Vec<Option<Key>>,
    /// The query's frame, once its `let` is evaluated.
    frame: Option<Rc<Frame>>,
    /// The steps already noted as evaluated.
    noted: HashSet<usize>,
}

/// The query's `let` of `main`: its outermost `let`, or the `let` a one-binding `let` binds
/// (through any such wrappers); with the names the wrappers bind.
fn steps_let(main: &Expr) -> Option<(&Bindings, Vec<Rc<str>>)> {
    let mut e = main;
    let mut outer = Vec::new();
    loop {
        let Expr::Let(bindings, _) = e else { return None };
        if let [(name, inner)] = bindings.as_slice() {
            let inner = match &**inner {
                Expr::HidesOwnName(x) => &**x,
                x => x,
            };
            if matches!(inner, Expr::Let(..)) {
                outer.push(Rc::clone(name));
                e = inner;
                continue;
            }
        }
        return Some((bindings, outer));
    }
}

/// Everything outside the query's text that its steps' values depend on.
fn context(opts: &crate::SourceOptions) -> String {
    let mut limits = opts.limits;
    // the time budget changes no value
    limits.max_millis = 0;
    format!(
        "bicraft-steps/2 {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}",
        opts.culture,
        opts.file_roots,
        opts.shared,
        opts.connectors,
        opts.privacy,
        opts.stored_text,
        opts.clock_local_offset_minutes,
        limits,
    )
}

/// A value of a kept cell; `None` when it holds something of the evaluator. `errors`: whether an
/// error value may be kept.
fn cell(v: &Value, errors: bool) -> Option<Cell> {
    Some(match v {
        Value::Null => Cell::Null,
        Value::Logical(b) => Cell::Logical(*b),
        Value::Number(n) => Cell::Number(*n),
        Value::Text(t) => Cell::Text(Box::from(&**t)),
        Value::Date(d) => Cell::Date(*d),
        Value::DateTime(d) => Cell::DateTime(*d),
        Value::DateTimeZone(d, z) => Cell::DateTimeZone(*d, *z),
        Value::Time(t) => Cell::Time(*t),
        Value::Duration(d) => Cell::Duration(*d),
        Value::Error(e) if errors => Cell::Error(Box::new(KeptError {
            reason: e.reason.clone(),
            message: e.message.clone(),
            detail: cell(&e.detail, false)?,
            parameters: cell(&e.parameters, false)?,
            code: cell(&e.code, false)?,
            view: e.view,
        })),
        _ => return None,
    })
}

fn value(c: &Cell) -> Value {
    match c {
        Cell::Null => Value::Null,
        Cell::Logical(b) => Value::Logical(*b),
        Cell::Number(n) => Value::Number(*n),
        Cell::Text(t) => Value::Text(Rc::from(&**t)),
        Cell::Date(d) => Value::Date(*d),
        Cell::DateTime(d) => Value::DateTime(*d),
        Cell::DateTimeZone(d, z) => Value::DateTimeZone(*d, *z),
        Cell::Time(t) => Value::Time(*t),
        Cell::Duration(d) => Value::Duration(*d),
        Cell::Error(e) => Value::Error(Rc::new(MError {
            reason: e.reason.clone(),
            message: e.message.clone(),
            detail: value(&e.detail),
            parameters: value(&e.parameters),
            code: value(&e.code),
            view: e.view,
        })),
    }
}

/// The bytes a cell takes beyond its own size.
fn heap(c: &Cell) -> usize {
    match c {
        Cell::Text(t) => t.len(),
        Cell::Error(e) => e
            .reason
            .len()
            .saturating_add(e.message.len())
            .saturating_add(std::mem::size_of::<KeptError>()),
        _ => 0,
    }
}

/// `t` as a kept table, when it is a plain table of at most `max` bytes.
fn keep_table(t: &Table, max: usize) -> Option<(Vec<KeptColumn>, Vec<KeptCells>, usize)> {
    if t.cube.is_some() {
        return None;
    }
    let width = t.columns.len().max(1);
    let row_bytes = width
        .checked_mul(std::mem::size_of::<Cell>())?
        .checked_add(std::mem::size_of::<Vec<Cell>>())?;
    let mut bytes = t.rows.len().checked_mul(row_bytes)?;
    if bytes > max {
        return None;
    }
    let mut columns = Vec::with_capacity(t.columns.len());
    for c in &t.columns {
        if c.ty.fields.is_some() || c.ty.ext.is_some() {
            return None;
        }
        bytes = bytes.saturating_add(c.name.len());
        columns.push(KeptColumn {
            name: Box::from(&*c.name),
            kind: c.ty.kind,
            nullable: c.ty.nullable,
            facet: c.ty.facet,
        });
    }
    let mut kept = Vec::with_capacity(t.columns.len());
    for c in t.rows.cols(t.columns.len())?.iter() {
        let c = c.cells()?;
        let texts = c.flat().text_bytes();
        bytes = bytes.saturating_add(texts);
        let mut odd = Vec::with_capacity(c.odd().len());
        for (v, rows) in c.odd().iter().zip(c.odd_rows()) {
            // the value of a row a step dropped is not looked at
            let v = if rows == 0 { Cell::Null } else { cell(v, true)? };
            bytes = bytes.saturating_add(heap(&v).saturating_mul(rows));
            odd.push(v);
        }
        if bytes > max {
            return None;
        }
        kept.push(KeptCells {
            // its texts alone, when they are a small part of the buffer (a file's whole text) they
            // would keep in memory
            flat: if c.flat().buffer_bytes() / 2 > texts {
                Arc::new(c.flat().compact())
            } else {
                Arc::clone(c.flat())
            },
            odd,
        });
    }
    Some((columns, kept, bytes))
}

fn names(v: &[Rc<str>]) -> Vec<Box<str>> {
    v.iter().map(|n| Box::from(&**n)).collect()
}

fn rc_names(v: &[Box<str>]) -> Vec<Rc<str>> {
    v.iter().map(|n| Rc::from(&**n)).collect()
}

impl Interp {
    /// Reads and keeps the step tables of `main`'s query when `opts` asks for it.
    pub(crate) fn arm_reuse(&mut self, main: &Expr, opts: &crate::SourceOptions) {
        let Some(reuse) = &opts.reuse else { return };
        let Some((bindings, outer)) = steps_let(main) else {
            return;
        };
        if bindings.len() > MAX_STEPS {
            return;
        }
        // the other queries `#shared` gives as null (`m::unnamed_as_null`)
        let named_queries: String = self
            .globals
            .iter()
            .flat_map(|g| &g.slots)
            .map(|s| match s.try_borrow().as_deref() {
                Ok(Slot::Pending(e)) if matches!(**e, Expr::Const(Value::Null)) => '0',
                _ => '1',
            })
            .collect();
        let outside = Outside {
            context: &context(opts),
            named_queries: &named_queries,
            queries_observe: opts.shared.iter().any(|(_, m)| may_observe(m)),
        };
        let keys = step_keys(bindings, &outer, &outside);
        self.reusing = Some(Box::new(Reusing {
            reuse: reuse.clone(),
            target: Rc::clone(bindings),
            keys,
            frame: None,
            noted: HashSet::new(),
        }));
    }

    /// `frame` was made for `bindings`: when it is the query's, each step whose table is kept
    /// (and whose sources are unchanged) starts from it.
    pub(crate) fn seed_steps(&mut self, bindings: &Bindings, frame: &Rc<Frame>) {
        let Some(r) = self.reusing.as_mut() else { return };
        if !Rc::ptr_eq(&r.target, bindings) {
            return;
        }
        r.frame = Some(Rc::clone(frame));
        let mut fresh: HashMap<(SourceKind, PathBuf), bool> = HashMap::new();
        for (i, key) in r.keys.iter().enumerate() {
            let Some(key) = *key else { continue };
            let Some(kept) = r.reuse.store.get(key) else {
                continue;
            };
            let unchanged = kept.sources.iter().all(|(kind, path, stamp)| {
                *fresh
                    .entry((*kind, path.clone()))
                    .or_insert_with(|| crate::stamp::stamp(*kind, path) == Some(*stamp))
            });
            if !unchanged {
                r.reuse.store.remove(key);
                continue;
            }
            if let Some(cell) = frame.slots.get(i)
                && let Ok(mut slot) = cell.try_borrow_mut()
                && matches!(&*slot, Slot::Pending(_))
            {
                *slot = Slot::Kept(kept);
            }
        }
    }

    /// Binding `i` of `frame` is being evaluated (in full or for its first rows): noted when it
    /// is a step of the query.
    pub(crate) fn note_step(&mut self, frame: &Rc<Frame>, i: usize) {
        let Some(r) = self.reusing.as_mut() else { return };
        if !r.frame.as_ref().is_some_and(|f| Rc::ptr_eq(f, frame)) || !r.noted.insert(i) {
            return;
        }
        if let Some(name) = frame.names.get(i) {
            r.reuse.note(|rep| rep.evaluated.push(name.to_string()));
        }
    }

    /// The value of binding `i` of `frame`, from its kept table: the sources it read count as
    /// read, and what the privacy firewall followed in it is passed on.
    pub(crate) fn unkeep(&mut self, frame: &Rc<Frame>, i: usize, kept: &Kept) -> Res<Value> {
        self.tick(u64::try_from(kept.len).unwrap_or(u64::MAX))?;
        let columns = kept
            .columns
            .iter()
            .map(|c| Column {
                name: Rc::from(&*c.name),
                ty: MType {
                    nullable: c.nullable,
                    ..MType::facet(c.kind, c.facet)
                },
            })
            .collect();
        let cells = |c: &KeptCells| Cells::new(Arc::clone(&c.flat), c.odd.iter().map(value).collect());
        let cols = kept.cells.iter().map(|c| Rc::new(Col::Cells(cells(c)))).collect();
        let v = Value::Table(Rc::new(Table {
            columns,
            rows: Rows::of_cols(kept.len, cols),
            keys: kept.keys.iter().map(|(k, p)| (rc_names(k), *p)).collect(),
            partition: kept.partition.as_deref().map(rc_names),
            cube: None,
        }));
        for (kind, path, _) in &kept.sources {
            self.mark_source(*kind, path);
        }
        let mut carried = 0u64;
        if let Some(fw) = self.firewall.as_mut() {
            for t in &kept.carried {
                carried |= fw.track(t).or_else(crate::m::value::fatal)?;
            }
            fw.inherit(carried);
        }
        if let Some(cell) = frame.slots.get(i)
            && let Ok(mut slot) = cell.try_borrow_mut()
        {
            *slot = Slot::Done(v.clone(), carried);
        }
        if let Some(r) = &self.reusing
            && let Some(name) = frame.names.get(i)
        {
            r.reuse.note(|rep| rep.kept.push(name.to_string()));
        }
        Ok(v)
    }

    /// After a successful evaluation: keeps the table of each step of the query held whole,
    /// unless the evaluation read something without a stamp.
    pub(crate) fn keep_steps(&mut self) {
        let Some(r) = self.reusing.as_ref() else { return };
        let Some(frame) = r.frame.as_ref() else { return };
        let Some(trace) = self.trace.as_ref() else { return };
        if trace.is_volatile() {
            return;
        }
        let mut sources = Vec::new();
        for (kind, path, stamp) in trace.sources() {
            let Some(stamp) = stamp else { return };
            sources.push((kind, path, stamp));
        }
        let store = &r.reuse.store;
        let max = store.budget / MAX_SHARE;
        for (i, key) in r.keys.iter().enumerate() {
            let Some(key) = *key else { continue };
            let Some(Ok(slot)) = frame.slots.get(i).map(|s| s.try_borrow()) else {
                continue;
            };
            let Slot::Done(Value::Table(t), carried) = &*slot else {
                continue;
            };
            if store.contains(key) {
                continue;
            }
            let Some((columns, cells, bytes)) = keep_table(t, max) else {
                continue;
            };
            let carried = self
                .firewall
                .as_ref()
                .map(|f| f.targets(*carried))
                .unwrap_or_default();
            store.put(
                key,
                Kept {
                    columns,
                    len: t.rows.len(),
                    cells,
                    keys: t.keys.iter().map(|(k, p)| (names(k), *p)).collect(),
                    partition: t.partition.as_deref().map(names),
                    bytes,
                    sources: sources.clone(),
                    carried,
                },
            );
        }
    }
}
