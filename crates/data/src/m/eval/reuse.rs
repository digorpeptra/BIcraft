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

use bicraft_env::deadline::Ends;
use std::collections::{HashMap, HashSet};
use std::hash::Hasher as _;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use bicraft_scan::pool;

use super::carried::Simple;
use super::step_keys::{Outside, may_observe, step_keys};
use super::{Frame, Interp, Slot};
use crate::m::ast::{Bindings, Expr};
use crate::m::cols::{Cells, Col, Flat, Rows};
use crate::m::firewall::{Firewall, Target};
use crate::m::value::{Column, Facet, Kind, MError, MType, Num, Record, Res, Table, Value};
use crate::stamp::SourceKind;

/// The message of an evaluation stopped by its [`Cancel`] (an [`crate::Error::LimitExceeded`]).
pub const CANCELLED: &str = "the M evaluation was cancelled";

/// Most steps of a query whose tables are kept.
const MAX_STEPS: usize = 10_000;
/// The share of the store's budget one table may take at most (1 / this), but for the large tables
/// kept above a small one ([`Interp::keep_steps`]).
const MAX_SHARE: usize = 4;
/// The share of the budget (in quarters) those and the small tables of their query take at most.
const LARGE_QUARTERS: usize = 3;

/// The flags that stop an evaluation: raised by another thread, read where the evaluation checks
/// its time budget. Clones share the flags.
#[derive(Clone, Default)]
pub struct Cancel {
    flags: Vec<Arc<AtomicBool>>,
    /// What ends the command the evaluation is for.
    ends: Ends,
}

impl Cancel {
    /// Stopped when any of `flags` is raised, or when what ends this thread's work comes.
    pub fn new(flags: Vec<Arc<AtomicBool>>) -> Self {
        Self {
            flags,
            ends: bicraft_env::deadline::here(),
        }
    }

    /// Whether a flag is raised or the work is to end.
    pub fn is_raised(&self) -> bool {
        self.flags.iter().any(|f| f.load(Ordering::Relaxed)) || self.ends.passed()
    }
}

impl PartialEq for Cancel {
    fn eq(&self, other: &Self) -> bool {
        self.ends == other.ends
            && self.flags.len() == other.flags.len()
            && self
                .flags
                .iter()
                .zip(&other.flags)
                .all(|(a, b)| Arc::ptr_eq(a, b))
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
    /// A part of an error's detail, as the four below: the row a field is missing from, the
    /// operands of an operator, a type without fields, the table a key was looked for in.
    List(Box<[Cell]>),
    Record(Box<[(Box<str>, Cell)]>),
    Type(Simple),
    /// The table a key matched no row of: every error of a column has the same one.
    Table(Arc<KeptPart>),
}

/// How deep lists and records are kept in an error's detail.
const DETAIL_DEPTH: usize = 4;
/// Most items of a list or fields of a record kept there.
const DETAIL_ITEMS: usize = 1_000;

/// A kept error value.
#[derive(Debug)]
struct KeptError {
    reason: String,
    message: String,
    detail: Cell,
    parameters: Cell,
    code: Cell,
    view: bool,
    described: bool,
}

#[derive(Debug)]
struct KeptColumn {
    name: Box<str>,
    kind: Kind,
    nullable: bool,
    facet: Facet,
}

/// A kept table inside an error's detail.
#[derive(Debug)]
struct KeptPart {
    columns: Vec<KeptColumn>,
    cells: Vec<KeptCells>,
    len: usize,
    keys: Vec<(Vec<Box<str>>, bool)>,
    partition: Option<Vec<Box<str>>>,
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
    /// The bytes it takes beside its columns' cells, which other kept tables may share.
    own: usize,
    /// The local sources the evaluation that kept it read, with their stamps.
    sources: Vec<(SourceKind, PathBuf, u64)>,
    /// The protected sources whose data the privacy firewall followed into it.
    carried: Vec<Target>,
    /// What else it said ([`Firewall::marks`]).
    marks: u64,
}

/// The memory of some columns, each buffer counted once however many columns hold it.
#[derive(Default)]
struct Shared(HashMap<usize, (usize, usize)>);

/// The buffers of a column's cells (where each is, its bytes): its rows', and its texts'.
fn buffers(c: &KeptCells) -> [(usize, usize); 2] {
    let text = c.flat.buffer();
    [
        (Arc::as_ptr(&c.flat).addr(), c.flat.bytes()),
        (Arc::as_ptr(text).addr(), text.capacity()),
    ]
}

impl Shared {
    /// Counts the columns `cells` in; the bytes this adds.
    fn add(&mut self, cells: &[KeptCells]) -> usize {
        let mut more = 0usize;
        for (at, bytes) in cells.iter().flat_map(buffers) {
            let (held, _) = self.0.entry(at).or_insert((0, bytes));
            if *held == 0 {
                more = more.saturating_add(bytes);
            }
            *held += 1;
        }
        more
    }

    /// Counts them out; the bytes this frees.
    fn remove(&mut self, cells: &[KeptCells]) -> usize {
        let mut less = 0usize;
        for (at, _) in cells.iter().flat_map(buffers) {
            if let Some((held, bytes)) = self.0.get_mut(&at) {
                *held = held.saturating_sub(1);
                if *held == 0 {
                    less = less.saturating_add(*bytes);
                    self.0.remove(&at);
                }
            }
        }
        less
    }
}

struct Entry {
    key: Key,
    kept: Arc<Kept>,
    used: u64,
}

#[derive(Default)]
struct Inner {
    entries: Vec<Entry>,
    shared: Shared,
    bytes: usize,
    clock: u64,
}

impl Inner {
    fn remove(&mut self, at: usize) {
        if at >= self.entries.len() {
            return;
        }
        let e = self.entries.swap_remove(at);
        let freed = self.shared.remove(&e.kept.cells).saturating_add(e.kept.own);
        self.bytes = self.bytes.saturating_sub(freed);
    }

    /// Counts again the columns that took more since they were kept: an index of their values, made for an evaluation
    /// that looked rows up in them.
    fn measure(&mut self) {
        for (at, now) in self.entries.iter().flat_map(|e| &e.kept.cells).flat_map(buffers) {
            if let Some((_, bytes)) = self.shared.0.get_mut(&at) {
                self.bytes = self.bytes.saturating_sub(*bytes).saturating_add(now);
                *bytes = now;
            }
        }
    }

    /// Drops the tables read or kept the longest ago while all take more than `budget`.
    fn fit(&mut self, budget: usize) {
        while self.bytes > budget {
            let Some((at, _)) = self.entries.iter().enumerate().min_by_key(|(_, e)| e.used) else {
                break;
            };
            self.remove(at);
        }
    }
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
            i.shared = Shared::default();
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

    /// [`StepStore::bytes`] counted again from the tables.
    #[cfg(test)]
    pub(crate) fn recount(&self) -> usize {
        self.with(|i| {
            let mut shared = Shared::default();
            let entries = i.entries.iter();
            entries.map(|e| shared.add(&e.kept.cells) + e.kept.own).sum()
        })
    }

    /// The bytes the tables kept take, a column several of them share counted once.
    pub fn bytes(&self) -> usize {
        self.with(|i| {
            i.measure();
            i.bytes
        })
    }

    fn get(&self, key: Key) -> Option<Arc<Kept>> {
        self.with(|i| {
            i.clock = i.clock.saturating_add(1);
            let now = i.clock;
            let e = i.entries.iter_mut().find(|e| e.key == key)?;
            e.used = now;
            let kept = Arc::clone(&e.kept);
            i.measure();
            i.fit(self.budget);
            Some(kept)
        })
    }

    fn contains(&self, key: Key) -> bool {
        self.with(|i| i.entries.iter().any(|e| e.key == key))
    }

    fn remove(&self, key: Key) {
        self.with(|i| {
            if let Some(at) = i.entries.iter().position(|e| e.key == key) {
                i.remove(at);
            }
        });
    }

    /// Keeps a table; the tables read or kept the longest ago are dropped while all take more than
    /// the budget.
    fn put(&self, key: Key, kept: Kept) {
        let kept = Arc::new(kept);
        self.with(|i| {
            i.clock = i.clock.saturating_add(1);
            let used = i.clock;
            if let Some(at) = i.entries.iter().position(|e| e.key == key) {
                i.remove(at);
            }
            let more = i.shared.add(&kept.cells).saturating_add(kept.own);
            i.bytes = i.bytes.saturating_add(more);
            i.entries.push(Entry { key, kept, used });
            i.measure();
            i.fit(self.budget);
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
        "bicraft-steps/3 {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}",
        opts.culture,
        opts.file_roots,
        opts.shared,
        opts.connectors,
        opts.privacy,
        (opts.stored_text, opts.wider_text),
        opts.clock_local_offset_minutes,
        opts.local_zone,
        limits,
    )
}

/// A value of a kept cell; `None` when it holds something of the evaluator. `errors`: whether an
/// error value may be kept.
fn cell(v: &Value, errors: bool, to: &mut Keeping) -> Option<Cell> {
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
            detail: part(&e.detail, DETAIL_DEPTH, to)?,
            parameters: part(&e.parameters, DETAIL_DEPTH, to)?,
            code: part(&e.code, DETAIL_DEPTH, to)?,
            view: e.view,
            described: e.described,
        })),
        _ => return None,
    })
}

/// A value of an error's detail, whose lists and records go `depth` deep at most.
fn part(v: &Value, depth: usize, to: &mut Keeping) -> Option<Cell> {
    let deeper = depth.checked_sub(1);
    Some(match v {
        Value::List(l) if l.len() <= DETAIL_ITEMS => {
            Cell::List(l.iter().map(|v| part(v, deeper?, to)).collect::<Option<_>>()?)
        }
        Value::Record(r) if r.values.len() <= DETAIL_ITEMS && !r.view_error && r.ty.is_none() => {
            let fields = r.names.iter().zip(&r.values);
            let fields = fields.map(|(n, v)| Some((Box::from(&**n), part(v, deeper?, to)?)));
            Cell::Record(fields.collect::<Option<_>>()?)
        }
        Value::Type(t) => Cell::Type(Simple::of(t)?),
        Value::Table(t) => {
            let at = Rc::as_ptr(t);
            if let Some(kept) = to.tables.get(&at) {
                return Some(Cell::Table(Arc::clone(kept)));
            }
            // (its own errors hold no table: one level is what a key gives)
            deeper?;
            let within = to.within_table;
            if within {
                return None;
            }
            to.within_table = true;
            let kept = keep_table(t, to.max, to);
            to.within_table = within;
            let (columns, cells, own) = kept?;
            let flat = |c: &KeptCells| c.flat.text_bytes().saturating_add(t.rows.len().saturating_mul(8));
            let bytes = cells.iter().map(flat).fold(own, usize::saturating_add);
            to.beside = to.beside.saturating_add(bytes);
            if to.beside > to.max {
                return None;
            }
            let kept = Arc::new(KeptPart {
                columns,
                cells,
                len: t.rows.len(),
                keys: t.keys.iter().map(|(k, p)| (names(k), *p)).collect(),
                partition: t.partition.as_deref().map(names),
            });
            to.tables.insert(at, Arc::clone(&kept));
            Cell::Table(kept)
        }
        v => cell(v, false, to)?,
    })
}

fn value(c: &Cell, made: &mut Made) -> Value {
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
            detail: value(&e.detail, made),
            parameters: value(&e.parameters, made),
            code: value(&e.code, made),
            view: e.view,
            file: None,
            described: e.described,
        })),
        Cell::List(l) => Value::list(l.iter().map(|v| value(v, made)).collect()),
        Cell::Record(r) => Value::Record(Rc::new(Record::new(
            r.iter().map(|(n, v)| (Rc::from(&**n), value(v, made))).collect(),
        ))),
        Cell::Type(t) => Value::ty(t.make()),
        Cell::Table(t) => {
            let at = Arc::as_ptr(t);
            if let Some(v) = made.get(&at) {
                return v.clone();
            }
            let v = Value::Table(Rc::new(Table {
                columns: columns_of(&t.columns),
                rows: rows_of(t.len, &t.cells, made),
                keys: t.keys.iter().map(|(k, p)| (rc_names(k), *p)).collect(),
                partition: t.partition.as_deref().map(rc_names),
                cube: None,
            }));
            made.insert(at, v.clone());
            v
        }
    }
}

/// The tables of details made again, by the kept ones: the errors of a column share theirs.
type Made = HashMap<*const KeptPart, Value>;

fn columns_of(kept: &[KeptColumn]) -> Vec<Column> {
    let one = |c: &KeptColumn| Column {
        name: Rc::from(&*c.name),
        ty: MType {
            nullable: c.nullable,
            ..MType::facet(c.kind, c.facet)
        },
    };
    kept.iter().map(one).collect()
}

fn rows_of(len: usize, kept: &[KeptCells], made: &mut Made) -> Rows {
    let mut cols = Vec::with_capacity(kept.len());
    for c in kept {
        let odd = c.odd.iter().map(|v| value(v, made)).collect();
        cols.push(Rc::new(Col::Cells(Cells::new(Arc::clone(&c.flat), odd))));
    }
    Rows::of_cols(len, cols)
}

/// The bytes a cell takes beyond its own size (a detail's table is counted once, where it is kept).
fn heap(c: &Cell) -> usize {
    match c {
        Cell::Text(t) => t.len(),
        Cell::Error(e) => e
            .reason
            .len()
            .saturating_add(e.message.len())
            .saturating_add([&e.detail, &e.parameters, &e.code].map(heap).iter().sum())
            .saturating_add(std::mem::size_of::<KeptError>()),
        Cell::List(l) => l
            .iter()
            .map(|v| heap(v).saturating_add(std::mem::size_of::<Cell>()))
            .sum(),
        Cell::Record(r) => r
            .iter()
            .map(|(n, v)| {
                heap(v)
                    .saturating_add(n.len())
                    .saturating_add(std::mem::size_of::<(Box<str>, Cell)>())
            })
            .sum(),
        _ => 0,
    }
}

/// A table's columns as they are kept: their names and types, their cells, and the bytes they take
/// beside those cells' buffers.
type KeptParts = (Vec<KeptColumn>, Vec<KeptCells>, usize);

/// The columns made to be kept, by the ones they were made from: steps share columns. Each holds the one
/// it was made from, whose address is its own while it is held.
type Compacted = HashMap<*const Flat, (Arc<Flat>, Arc<Flat>)>;

/// What the tables of one evaluation share as they are kept.
#[derive(Default)]
struct Keeping {
    compacted: Compacted,
    /// The tables of details kept, by the ones they were made from.
    tables: HashMap<*const Table, Arc<KeptPart>>,
    /// The bytes of those of the table being kept, and the most it may take.
    beside: usize,
    max: usize,
    /// A table of a detail is being kept: its errors keep none.
    within_table: bool,
}

/// The table `t` of a step as it is kept, the tables of its errors' details counted in its bytes.
fn keep_step(t: &Table, max: usize, to: &mut Keeping) -> Option<KeptParts> {
    to.tables.clear();
    (to.beside, to.max, to.within_table) = (0, max, false);
    let (columns, cells, own) = keep_table(t, max, to)?;
    Some((columns, cells, own.saturating_add(to.beside)))
}

/// `t` as a kept table, when it is a plain table whose rows take at most `max` bytes, without their
/// texts.
fn keep_table(t: &Table, max: usize, to: &mut Keeping) -> Option<KeptParts> {
    if t.cube.is_some() {
        return None;
    }
    let row = t.columns.len().max(1).checked_mul(size_of::<u64>())?;
    if t.rows.len().checked_mul(row)? > max {
        return None;
    }
    let mut own = 0usize;
    let mut columns = Vec::with_capacity(t.columns.len());
    for c in &t.columns {
        if c.ty.fields.is_some() || c.ty.ext.is_some() {
            return None;
        }
        own = own
            .saturating_add(c.name.len())
            .saturating_add(size_of::<KeptColumn>());
        columns.push(KeptColumn {
            name: Box::from(&*c.name),
            kind: c.ty.kind,
            nullable: c.ty.nullable,
            facet: c.ty.facet,
        });
    }
    let mut odds = Vec::with_capacity(t.columns.len());
    let mut flats = Vec::with_capacity(t.columns.len());
    t.rows.read_whole();
    for c in t.rows.cols(t.columns.len())?.iter() {
        let c = c.cells()?;
        let mut odd = Vec::with_capacity(c.odd().len());
        for (v, rows) in c.odd().iter().zip(c.odd_rows()) {
            // the value of a row a step dropped is not looked at
            let v = if rows == 0 { Cell::Null } else { cell(v, true, to)? };
            own = own.saturating_add(size_of::<Cell>()).saturating_add(heap(&v));
            odd.push(v);
        }
        if own.saturating_add(to.beside) > max {
            return None;
        }
        odds.push(odd);
        flats.push(Arc::clone(c.flat()));
    }
    // a column's texts alone, when they are a small part of the buffer (a file's whole text) they
    // would keep in memory
    let mut seen = HashSet::new();
    let wide: Vec<&Arc<Flat>> = flats
        .iter()
        .filter(|f| !to.compacted.contains_key(&Arc::as_ptr(f)) && seen.insert(Arc::as_ptr(f)))
        .filter(|f| f.buffer().capacity() / 2 > f.text_bytes())
        .collect();
    let one = |i: usize| wide.get(i).map(|f| Arc::new(f.compact()));
    let made = if t.rows.len() < super::blocks::BLOCK {
        (0..wide.len()).map(one).collect()
    } else {
        pool::map(wide.len(), one)?
    };
    for (from, small) in wide.iter().zip(made) {
        to.compacted.insert(Arc::as_ptr(from), (Arc::clone(from), small?));
    }
    let cells = flats.into_iter().zip(odds).map(|(flat, odd)| KeptCells {
        flat: match to.compacted.get(&Arc::as_ptr(&flat)) {
            Some((_, small)) => Arc::clone(small),
            None => flat,
        },
        odd,
    });
    let cells = cells.collect();
    // one made for this table alone serves no other step
    to.compacted.retain(|_, (from, _)| Arc::strong_count(from) > 1);
    Some((columns, cells, own))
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

    /// The bytes the tables of the query's steps may take, kept for the next evaluations; `None`: none is.
    pub(crate) fn kept_bytes(&self) -> Option<u64> {
        let r = self.reusing.as_ref()?;
        u64::try_from(r.reuse.store.budget).ok()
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
        let v = Value::Table(Rc::new(Table {
            columns: columns_of(&kept.columns),
            rows: rows_of(kept.len, &kept.cells, &mut Made::new()),
            keys: kept.keys.iter().map(|(k, p)| (rc_names(k), *p)).collect(),
            partition: kept.partition.as_deref().map(rc_names),
            cube: None,
        }));
        for (kind, path, _) in &kept.sources {
            self.mark_source(*kind, path);
        }
        let mut carried = 0u64;
        if let Some(fw) = self.firewall.as_mut() {
            carried = kept.marks;
            for t in &kept.carried {
                carried |= fw.track(t).or_else(crate::m::value::fatal)?;
            }
            fw.regroup(carried);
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
    /// unless the evaluation read something without a stamp. A table over the share of the budget
    /// one may take is kept only above a small one (the rows a group by read, for the group by's
    /// few): the last such, and those before it while all fit.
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
        let mut keeping = Keeping::default();
        let mut shared = Shared::default();
        let mut bytes = 0usize;
        // the tables to keep, by step; the large ones' steps
        let mut keep: Vec<(usize, Rc<Table>, u64, KeptParts)> = Vec::new();
        let mut large: Vec<(usize, Rc<Table>, u64)> = Vec::new();
        let mut above = 0usize;
        for (i, _) in r.keys.iter().enumerate().filter(|(_, k)| k.is_some()) {
            let Some(Ok(slot)) = frame.slots.get(i).map(|s| s.try_borrow()) else {
                continue;
            };
            let Slot::Done(Value::Table(t), carried) = &*slot else {
                continue;
            };
            let small = keep_step(t, store.budget / MAX_SHARE, &mut keeping).filter(|(_, cells, own)| {
                let alone = Shared::default().add(cells).saturating_add(*own);
                alone <= store.budget / MAX_SHARE
            });
            match small {
                Some(parts) => {
                    bytes = bytes.saturating_add(shared.add(&parts.1)).saturating_add(parts.2);
                    keep.push((i, Rc::clone(t), *carried, parts));
                    above = large.len();
                }
                // (rows held as values are not made into columns only to be kept)
                None if t.rows.held_cols().is_some() => large.push((i, Rc::clone(t), *carried)),
                None => {}
            }
        }
        large.truncate(above);
        let most = store.budget / 4 * LARGE_QUARTERS;
        for (i, t, carried) in large.into_iter().rev() {
            let Some(parts) = keep_step(&t, most, &mut keeping) else {
                continue;
            };
            bytes = bytes.saturating_add(shared.add(&parts.1)).saturating_add(parts.2);
            if bytes > most {
                break;
            }
            keep.push((i, t, carried, parts));
        }
        // the last steps last: the first ones are dropped before them
        keep.sort_by_key(|(i, ..)| *i);
        for (i, t, carried, (columns, cells, own)) in keep {
            let Some(key) = r.keys.get(i).copied().flatten() else {
                continue;
            };
            if store.contains(key) {
                continue;
            }
            let marks = Firewall::marks(carried);
            let carried = self
                .firewall
                .as_ref()
                .map(|f| f.targets(carried))
                .unwrap_or_default();
            store.put(
                key,
                Kept {
                    columns,
                    len: t.rows.len(),
                    cells,
                    keys: t.keys.iter().map(|(k, p)| (names(k), *p)).collect(),
                    partition: t.partition.as_deref().map(names),
                    own,
                    sources: sources.clone(),
                    carried,
                    marks,
                },
            );
        }
    }
}
