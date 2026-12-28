//! The operators of the plan by blocks (`docs/batch-evaluation.md`): a scalar is computed for every row of a
//! frame at once, a table for every row of one that asks, each different thing asked for being done once.
//!
//! Role: evaluate dax-expression row

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use bicraft_dax::ast::Expr;
use bicraft_scan as scan;
use bicraft_scan::pool;
use bicraft_vertipaq::system::TextStorage;

use super::super::once::inside;
use super::super::storage::Lut;
use super::super::storage::cells::CellItem;
use super::super::{
    Agg, Bind, Bounds, ColId, Combos, Engine, Env, FCtx, FKind, Fail, Filter, MAX_EXPR_DEPTH, NONE, Narrowed,
    Scope, TabId, V, currency, truth, whole,
};
use super::cols::{
    BlankAt, Codes, Column, Data, Dict, Errors, TASK, Wrong, built, carried, chosen, combined, compared,
    computed, doubles, either, gathered, grouped, numbered_together, numbers, places, wholes,
};
use super::func::{Kernel, Known, blank, catching, condition, joined, rankable};
use super::plan::windows::Pick;
use super::plan::{Bound, Calc, Keeps, Question, Rows, Slot, T, X, compares};
use super::{Out, Stop, refuse};
use lists::Among;
use order::Order;
use rows::{Origin, Parts, Rowed};

/// Most rows a join makes.
const MAX_PAIRS: usize = 1 << 27;
/// Most rows of a join whose cells can be dealt with a part at a time: some 400 MB with what is made of them.
const MOST_AT_ONCE: usize = crate::preview::limit(1 << 24, 1 << 11);
/// Why a join is not made whole.
const TOO_MANY: &str = "a join of too many rows";

const ACROSS: &str = "a filter on columns of several tables";

/// Lists of rows one after the other: where each starts, and the rows.
type Lists = (Vec<u32>, Vec<u32>);

/// The place each row of a frame has in another; `None`: its own.
type Map = Option<Arc<Vec<u32>>>;

/// A column of the filter context: each row's code of a model column.
#[derive(Clone)]
struct By {
    col: ColId,
    at: Rc<Frame>,
    codes: Arc<Vec<u32>>,
    /// The rows whose value the column does not hold: they see nothing.
    none: Option<Arc<Vec<bool>>>,
    /// The columns the filter is on, when they are more than this one: a row of a table; and which rows.
    cols: Option<Rc<HashSet<ColId>>>,
    from: Option<Origin>,
    parts: MadeOf,
}

/// The filters that one is made of, where they are on other columns: what takes some of these away leaves of each what it would have
/// left of it alone.
type MadeOf = Option<Rc<Vec<Part>>>;

#[derive(Clone)]
enum Part {
    By(By),
    Among(Among),
}

impl By {
    fn on(&self, c: ColId) -> bool {
        self.col == c || self.cols.as_ref().is_some_and(|l| l.contains(&c))
    }

    /// Whether nothing is left of it without the filters on `gone`.
    fn within(&self, gone: &HashSet<ColId>) -> bool {
        match &self.cols {
            None => gone.contains(&self.col),
            Some(cols) => cols.is_subset(gone),
        }
    }
}

/// A condition of the filter context: a model column compared with a value of each row.
#[derive(Clone)]
struct When {
    col: ColId,
    /// The operator.
    op: &'static str,
    at: Rc<Frame>,
    test: Kernel,
    value: Column,
}

/// The filter context of the rows of a frame.
struct Ctx {
    base: FCtx,
    by: Vec<By>,
    when: Vec<When>,
    among: Vec<Among>,
    rowed: Vec<Rowed>,
    /// Where the rows that became filters led, for when another relationship is used ([`FKind::Link`]).
    links: Vec<Filter>,
    /// The columns the cells are told by, those a subtotal leaves out taken away (`ISINSCOPE`).
    scope: Rc<Vec<ColId>>,
}

/// Rows that something is evaluated for at once.
pub(super) struct Frame {
    n: usize,
    /// The frame it comes from, and the row there of each of its rows.
    up: Option<(Rc<Frame>, Map)>,
    ctx: Rc<Ctx>,
    /// The rows of an iterator: the frame around it and its table there, which `ALLSELECTED` goes back to.
    shown: Option<(Rc<Frame>, Tables, Rows)>,
    /// The maps to the frames it comes from, once made.
    maps: RefCell<Vec<(Rc<Frame>, Map)>>,
    /// One row whose filters are all common ones (`preview_eval_batch_single.rs`).
    single: bool,
}

impl Frame {
    fn new(n: usize, up: Option<(Rc<Frame>, Map)>, ctx: Rc<Ctx>) -> Rc<Frame> {
        Frame::showing(n, up, ctx, None)
    }

    fn showing(
        n: usize,
        up: Option<(Rc<Frame>, Map)>,
        ctx: Rc<Ctx>,
        shown: Option<(Rc<Frame>, Tables, Rows)>,
    ) -> Rc<Frame> {
        Rc::new(Frame {
            n,
            up,
            ctx,
            shown,
            maps: RefCell::default(),
            single: false,
        })
    }

    /// A row of `up`, under the filters `ctx`, common ones.
    fn single(up: (Rc<Frame>, Map), ctx: Ctx) -> Rc<Frame> {
        Rc::new(Frame {
            n: 1,
            up: Some(up),
            ctx: Rc::new(ctx),
            shown: None,
            maps: RefCell::default(),
            single: true,
        })
    }

    pub(super) fn rows(&self) -> usize {
        self.n
    }
}

/// Rows of a table. A column of theirs holds no error: that is the table's.
#[derive(Clone)]
pub(super) struct Rel {
    pub(super) n: usize,
    /// Its columns; of rows of a table of the model, those a function added after the table's.
    pub(super) cols: Vec<Column>,
    /// Those of a model table, by row number (`None`: every row); its columns are read when asked for.
    model: Option<(TabId, Map)>,
}

/// A table for each row of a frame, held once for the rows that have the same.
#[derive(Clone)]
struct Tables {
    rel: Rel,
    /// The table each row is in; `None`: there is one.
    cell: Map,
    count: usize,
    /// The table of each row of the frame; `None`: its own place (or the only one, when there is one).
    of: Map,
    /// The tables that are an error instead: their rows are not to be read.
    err: Option<Errors>,
    /// The order the evaluator reads its rows in.
    order: Order,
}

#[derive(Clone)]
enum Held {
    Column(Rc<Frame>, Column),
    Tables(Rc<Frame>, Tables),
    Later(Rc<Frame>, Rc<T>),
}

/// What an expression depends on.
#[derive(Default)]
struct Needs {
    rows: BTreeSet<(Rows, usize)>,
    /// Row contexts read whole: a related column.
    whole: BTreeSet<Rows>,
    slots: BTreeSet<Slot>,
    /// Columns of the filter context it does not replace; every one is read but these.
    context: Option<HashSet<ColId>>,
    /// The tables read under these filters: one that reaches none of them tells nothing apart. `anywhere`: others
    /// too, which are not known here.
    tabs: BTreeSet<TabId>,
    anywhere: bool,
    /// Relationships may be turned on or off beneath it.
    turns: bool,
    /// It goes back to the filters around the iterator it is in: nothing less than the rows tells these.
    shown: bool,
    /// What it defines itself.
    own_rows: HashSet<Rows>,
    own_slots: HashSet<Slot>,
}

pub(super) struct Run<'r, 'c, 'a> {
    eng: &'r mut Engine<'c, 'a>,
    known: Known,
    env: Env,
    rows: Vec<Option<(Rc<Frame>, Rel)>>,
    slots: Vec<Option<Held>>,
    /// The columns of the model read, and their codes by row.
    dicts: HashMap<ColId, Dict>,
    codes: HashMap<ColId, Arc<Vec<u32>>>,
    moved: Vec<(Codes, Codes, Codes)>,
    /// The codes of columns in a few rows, read there alone.
    few: Vec<(ColId, Codes, Codes)>,
    held: Vec<super::super::mem::Charge>,
    /// What was made for a frame, for whoever asks the same of it again: aggregations, the values of columns, and
    /// the frames whose row contexts became filters.
    aggs: Vec<(Rc<Frame>, Agg, ColId, Column)>,
    lists: Vec<(Rc<Frame>, ColId, bool, Tables)>,
    turned: Vec<(Rc<Frame>, Vec<Rows>, Rc<Frame>)>,
    /// The combinations the store listed, and the codes of their columns: whoever groups by these very codes has
    /// their groups already.
    listed: Vec<Combined>,
    /// The iterators whose values are whole numbers by their expression.
    whole: HashSet<Rows>,
    /// The iterators over a table's rows that the store may be asked for whole, and the conditions on them.
    asked: HashMap<Rows, Rc<Expr>>,
    /// The value of each iterator over the rows of a group, by where its expression is, in the frame of the groups.
    folded: Vec<(usize, Rc<Frame>, Column)>,
    /// What a column that rows lead to is, in the rows of a frame that are its values.
    led_to: Option<(Rc<Frame>, ColId, Column)>,
    /// The columns summed, and whether their sums are exact however they are added.
    summed: Vec<(ColId, bool)>,
    orders: Vec<(ColId, lists::Order)>,
    /// The measures and calculation items of a model that has calculation groups, and those being evaluated.
    items: Rc<Vec<super::plan::Referred>>,
    /// The columns of the tables iterated, and whether an expression of a calculation item may go back to them.
    iterated: Vec<(Rows, super::plan::Shape)>,
    items_shown: bool,
    inside: Vec<(usize, super::plan::Which)>,
    origins: usize,
    /// For a table without a key, the rows that are the same as each: which class, and the rows of each class.
    classes: HashMap<TabId, (Arc<Vec<u32>>, Rc<Lists>)>,
    measures: Vec<(Rc<Frame>, usize, Column)>,
    /// Most pairs of a row and a cell that may be made now: fewer where the cells can be taken a part at a time.
    most: usize,
    /// The tables of the variables as they are written, with the frame each is defined in.
    written: Vec<Option<(Rc<Frame>, Rc<T>)>>,
    /// A row alone was refused: no other way is left to try.
    stuck: bool,
    /// The tables that filter the rows asked one by one, made for all of them (`preview_eval_batch_single.rs`).
    given: Vec<single::Given>,
}

/// What there is before something that lets go of what it makes.
struct Holding {
    reserved: usize,
    read: HashSet<ColId>,
    /// The frames that something is remembered for.
    frames: HashSet<*const Frame>,
}

/// Combinations of codes of some columns, as the store lists them, and column by column.
struct Combined {
    cols: Vec<ColId>,
    codes: Vec<Arc<Vec<u32>>>,
    combos: Rc<Combos>,
}

/// Most things remembered of each kind.
const REMEMBERED: usize = 32;

/// Keeps `what`, in the place of the oldest when they are many.
fn remember<R>(of: &mut Vec<R>, what: R) {
    if of.len() >= REMEMBERED {
        of.remove(0);
    }
    of.push(what);
}

/// The rows of `new` whose value is that of `old` too, whose marks are at `map`: the others see nothing.
fn both(new: By, old: &By, map: Map, n: usize) -> By {
    let none = |b: &Option<Arc<Vec<bool>>>, i: usize| b.as_ref().is_some_and(|b| b.get(i) == Some(&true));
    let apart = {
        let (was, own) = (&old.codes, &new.codes);
        let (gone, blind) = (&old.none, &new.none);
        pool::table(n, |i| {
            was.get(i) != own.get(i) || none(gone, place(&map, i)) || none(blind, i)
        })
    };
    By {
        none: Some(Arc::new(apart)),
        ..new
    }
}

/// The values `first` of the first half of `n` rows, then `second` of the others.
fn one_then_other(first: &Column, second: &Column, n: usize) -> Column {
    let half = n / 2;
    built(n, |i| {
        let v = match i.checked_sub(half) {
            None => first.read(i),
            Some(i) => second.read(i),
        };
        v.map(std::borrow::Cow::into_owned)
    })
}

fn row_number(i: usize) -> u32 {
    u32::try_from(i).unwrap_or(u32::MAX)
}

fn place(map: &Map, i: usize) -> usize {
    match map {
        None => i,
        Some(m) => m.get(i).map_or(usize::MAX, |x| *x as usize),
    }
}

/// `outer` after `inner`.
fn through(outer: &Map, inner: &Map) -> Map {
    match (outer, inner) {
        (None, m) | (m, None) => m.clone(),
        (Some(o), Some(i)) => Some(Arc::new(gathered(o, i))),
    }
}

/// Whether the argument `e` of `CALCULATE` turns relationships on or off.
fn changes_relationships(e: &Expr) -> bool {
    matches!(e, Expr::Call { name, .. }
        if name.eq_ignore_ascii_case("USERELATIONSHIP") || name.eq_ignore_ascii_case("CROSSFILTER"))
}

/// The rows of each of `count` cells, one list after the other, and where each begins.
fn lists(cell: &Map, n: usize, count: usize) -> (Vec<u32>, Vec<u32>) {
    let mut from = vec![0u32; count.saturating_add(1)];
    for i in 0..n {
        let c = if count == 1 { 0 } else { place(cell, i) };
        if let Some(k) = from.get_mut(c.saturating_add(1)) {
            *k = k.saturating_add(1);
        }
    }
    let mut sum = 0u32;
    for k in &mut from {
        sum = sum.saturating_add(*k);
        *k = sum;
    }
    let mut next = from.clone();
    let mut rows = vec![0u32; n];
    for i in 0..n {
        let c = if count == 1 { 0 } else { place(cell, i) };
        if let Some(k) = next.get_mut(c) {
            if let Some(slot) = rows.get_mut(*k as usize) {
                *slot = row_number(i);
            }
            *k = k.saturating_add(1);
        }
    }
    (from, rows)
}

/// The rows of list `c`.
fn list(lists: &Lists, c: usize) -> &[u32] {
    let at = |i: usize| lists.0.get(i).map_or(0, |x| *x as usize);
    lists.1.get(at(c)..at(c.saturating_add(1))).unwrap_or(&[])
}

impl Needs {
    fn row(&mut self, rows: Rows, i: usize) {
        self.rows.insert((rows, i));
    }

    /// The filter context is read where the filters on `gone` are replaced, by the rows of the table `t` (`None`: of any).
    fn reads(&mut self, t: Option<TabId>, gone: &HashSet<ColId>) {
        match t {
            Some(t) => {
                self.tabs.insert(t);
            }
            None => self.anywhere = true,
        }
        self.context = Some(match self.context.take() {
            None => gone.clone(),
            Some(all) => all.intersection(gone).copied().collect(),
        });
    }

    fn settle(&mut self) {
        let own = std::mem::take(&mut self.own_rows);
        self.rows.retain(|(r, _)| !own.contains(r));
        self.whole.retain(|r| !own.contains(r));
        let own = std::mem::take(&mut self.own_slots);
        self.slots.retain(|s| !own.contains(s));
    }

    fn none(&self) -> bool {
        self.rows.is_empty()
            && self.whole.is_empty()
            && self.slots.is_empty()
            && self.context.is_none()
            && !self.shown
    }
}

impl<'r, 'c, 'a> Run<'r, 'c, 'a> {
    pub(super) fn new(
        eng: &'r mut Engine<'c, 'a>,
        known: Known,
        env: Env,
        (slots, whole, asked): super::plan::Numbered,
        items: Rc<Vec<super::plan::Referred>>,
        (iterated, items_shown): (Vec<(Rows, super::plan::Shape)>, bool),
    ) -> Self {
        Run {
            eng,
            known,
            env,
            rows: vec![None; slots],
            slots: vec![None; slots],
            dicts: HashMap::new(),
            codes: HashMap::new(),
            moved: Vec::new(),
            few: Vec::new(),
            held: Vec::new(),
            aggs: Vec::new(),
            lists: Vec::new(),
            turned: Vec::new(),
            listed: Vec::new(),
            whole,
            asked,
            folded: Vec::new(),
            led_to: None,
            summed: Vec::new(),
            orders: Vec::new(),
            items,
            iterated,
            items_shown,
            inside: Vec::new(),
            origins: 0,
            classes: HashMap::new(),
            measures: Vec::new(),
            most: MAX_PAIRS,
            written: vec![None; slots],
            stuck: false,
            given: Vec::new(),
        }
    }

    /// The frame of a query: one row, no filter.
    pub(super) fn top(&self) -> Rc<Frame> {
        let ctx = Ctx {
            base: FCtx::default(),
            by: Vec::new(),
            when: Vec::new(),
            among: Vec::new(),
            rowed: Vec::new(),
            links: Vec::new(),
            scope: Rc::default(),
        };
        Frame::new(1, None, Rc::new(ctx))
    }

    /// Evaluates a variable of the query; one that `waits` is when it is first read. Its error, when it is one.
    pub(super) fn define(&mut self, slot: Slot, b: Bound, waits: bool, f: &Rc<Frame>) -> Out<Option<Wrong>> {
        if let Bound::T(t) = &b {
            self.write(slot, f, t);
        }
        let (held, err) = match b {
            Bound::X(x) => {
                let c = self.scalar(&x, f)?;
                let err = c.err.clone();
                (Held::Column(Rc::clone(f), c), err)
            }
            Bound::T(t) if waits || self.never_fails(&t, 0) => (Held::Later(Rc::clone(f), t), None),
            Bound::T(t) => {
                let t = self.table(&t, f)?;
                let err = t.err.clone();
                (Held::Tables(Rc::clone(f), t), err)
            }
        };
        self.hold(slot, held);
        Ok(err.and_then(|e| e.get(0).cloned()))
    }

    fn hold(&mut self, slot: Slot, held: Held) {
        if let Some(s) = self.slots.get_mut(slot) {
            *s = Some(held);
        }
    }

    /// Notes how the table of a slot is written.
    fn write(&mut self, slot: Slot, f: &Rc<Frame>, t: &Rc<T>) {
        if let Some(s) = self.written.get_mut(slot) {
            *s = Some((Rc::clone(f), Rc::clone(t)));
        }
    }

    /// The rows of the table `t` of a frame of one row, their columns read; or the error it is.
    pub(super) fn answer(&mut self, t: &T, f: &Rc<Frame>) -> Out<Result<Rel, Wrong>> {
        let t = self.table(t, f)?;
        if let Some(e) = t.err.as_ref().and_then(|e| e.get(0)) {
            return Ok(Err(Arc::clone(e)));
        }
        let width = self.width(&t.rel);
        let cols = (0..width)
            .map(|i| self.rel_column(&t.rel, i))
            .collect::<Out<Vec<_>>>()?;
        Ok(Ok(Rel {
            n: t.rel.n,
            cols,
            model: None,
        }))
    }

    fn width(&self, r: &Rel) -> usize {
        match &r.model {
            Some((t, _)) => self.eng.value_cols(*t).len().saturating_add(r.cols.len()),
            None => r.cols.len(),
        }
    }

    /// Counts `n` rows of an operator as work, and reserves the `bytes` it makes.
    fn step(&mut self, n: usize, bytes: usize) -> Out<()> {
        self.eng.tick_scan(n)?;
        let held = self
            .eng
            .charge_bytes(&move || format!("a step over {n} rows"), bytes)?;
        self.held.push(held);
        Ok(())
    }

    /// [`Run::step`], for the modules beside.
    pub(super) fn step_rows(&mut self, n: usize, bytes: usize) -> Out<()> {
        self.step(n, bytes)
    }

    pub(super) fn known(&self) -> &Known {
        &self.known
    }

    /// Whether `x` reads one of the variables `slots`.
    pub(super) fn reads_slots(&mut self, x: &X, slots: &[Slot]) -> bool {
        let needs = self.needs(|r, n| r.needs_x(x, &HashSet::new(), n));
        slots.iter().any(|s| needs.slots.contains(s))
    }

    fn keys(&self) -> Arc<TextStorage> {
        Arc::clone(&self.known.keys)
    }

    /// `make` for the first half of the rows of `f`, then for the others, each letting go of the rows it joined.
    fn halves<R>(
        &mut self,
        f: &Rc<Frame>,
        mut make: impl FnMut(&mut Self, &Rc<Frame>) -> Out<R>,
    ) -> Out<[R; 2]> {
        let half = f.n / 2;
        let mut one = |run: &mut Self, from: usize, to: usize| -> Out<R> {
            let n = to.saturating_sub(from);
            let rows = pool::table(n, |i| row_number(from.saturating_add(i)));
            let part = Frame::new(n, Some((Rc::clone(f), Some(Arc::new(rows)))), Rc::clone(&f.ctx));
            let before = run.holding();
            let made = make(run, &part)?;
            run.let_go(before)?;
            Ok(made)
        };
        Ok([one(self, 0, half)?, one(self, half, f.n)?])
    }

    /// What is reserved, which columns are read and what is remembered so far, for [`Run::let_go`].
    fn holding(&self) -> Holding {
        let frames = (self.aggs.iter().map(|(f, ..)| f))
            .chain(self.lists.iter().map(|(f, ..)| f))
            .chain(self.turned.iter().map(|(f, ..)| f))
            .chain(self.measures.iter().map(|(f, ..)| f));
        Holding {
            reserved: self.held.len(),
            read: self.codes.keys().copied().collect(),
            frames: frames.map(Rc::as_ptr).collect(),
        }
    }

    /// Lets go of what was made since `before`, but the columns of the model that were read.
    fn let_go(&mut self, before: Holding) -> Out<()> {
        self.moved.clear();
        let there = |f: &Rc<Frame>| before.frames.contains(&Rc::as_ptr(f));
        self.aggs.retain(|(f, ..)| there(f));
        self.lists.retain(|(f, ..)| there(f));
        self.turned.retain(|(f, ..)| there(f));
        self.measures.retain(|(f, ..)| there(f));
        self.held.truncate(before.reserved);
        let read = self.codes.iter().filter(|(c, _)| !before.read.contains(c));
        let bytes = read.fold(0usize, |s, (_, k)| s.saturating_add(k.len().saturating_mul(4)));
        self.step(0, bytes)
    }

    // --- columns -----------------------------------------------------------------------------

    fn dict(&mut self, c: ColId) -> Out<Dict> {
        if let Some(d) = self.dicts.get(&c) {
            return Ok(d.clone());
        }
        let data = self.eng.col_values(c)?;
        let d = Dict::Model(c, data, Arc::new(OnceLock::new()));
        self.dicts.insert(c, d.clone());
        Ok(d)
    }

    /// The code of each row of the model column `c`.
    fn row_codes(&mut self, c: ColId) -> Out<Arc<Vec<u32>>> {
        if let Some(k) = self.codes.get(&c) {
            return Ok(Arc::clone(k));
        }
        let d = self.eng.col(c)?;
        self.step(d.codes.len(), d.codes.len().saturating_mul(4))?;
        let k = Arc::new(scan::mapped(d.codes.col(), |c| c));
        self.codes.insert(c, Arc::clone(&k));
        Ok(k)
    }

    /// `of` at `rows`, once for the same two.
    fn moved(&mut self, of: &Arc<Vec<u32>>, rows: &Map) -> Out<Arc<Vec<u32>>> {
        let Some(rows) = rows else {
            return Ok(Arc::clone(of));
        };
        let same =
            |(a, b, _): &&(Arc<Vec<u32>>, Arc<Vec<u32>>, _)| Arc::ptr_eq(a, of) && Arc::ptr_eq(b, rows);
        if let Some((_, _, made)) = self.moved.iter().find(same) {
            return Ok(Arc::clone(made));
        }
        self.step(rows.len(), rows.len().saturating_mul(4))?;
        let made = Arc::new(gathered(of, rows));
        remember(
            &mut self.moved,
            (Arc::clone(of), Arc::clone(rows), Arc::clone(&made)),
        );
        Ok(made)
    }

    /// The codes of the column `c` of the table `t` in its rows `rows`.
    fn codes_at(&mut self, (t, c): (TabId, ColId), rows: &Map) -> Out<Codes> {
        if let Some(few) = self.few_codes(t, c, rows)? {
            return Ok(few);
        }
        let codes = self.row_codes(c)?;
        self.moved(&codes, rows)
    }

    fn at(&mut self, c: &Column, rows: &Map) -> Out<Column> {
        let Some(map) = rows else {
            return Ok(c.clone());
        };
        if let (Data::Coded(d, codes), None) = (&c.data, &c.err) {
            return Ok(Column::of(Data::Coded(d.clone(), self.moved(codes, rows)?)));
        }
        self.step(map.len(), c.bytes().min(map.len().saturating_mul(32)))?;
        Ok(c.at(map))
    }

    /// Column `i` of the rows `r`.
    fn rel_column(&mut self, r: &Rel, i: usize) -> Out<Column> {
        let Some((t, rows)) = &r.model else {
            return match r.cols.get(i) {
                Some(c) => Ok(c.clone()),
                // (a table that is an error may not know its columns)
                None if r.n == 0 => Ok(Column::constant(V::Blank)),
                None => refuse("a column that is not there"),
            };
        };
        let own = self.eng.value_cols(*t);
        let Some(c) = own.get(i).copied() else {
            return match r.cols.get(i.saturating_sub(own.len())) {
                Some(c) => Ok(c.clone()),
                None => refuse("a column that is not there"),
            };
        };
        let codes = self.codes_at((*t, c), rows)?;
        Ok(Column::of(Data::Coded(self.dict(c)?, codes)))
    }

    /// The rows `picked` of `r`.
    fn rel_at(&mut self, r: &Rel, picked: &Map) -> Out<Rel> {
        let Some(p) = picked else {
            return Ok(r.clone());
        };
        if let Some((t, rows)) = &r.model {
            return Ok(Rel {
                n: p.len(),
                cols: r.cols.iter().map(|c| self.at(c, picked)).collect::<Out<_>>()?,
                model: Some((*t, through(rows, picked))),
            });
        }
        Ok(Rel {
            n: p.len(),
            cols: r.cols.iter().map(|c| self.at(c, picked)).collect::<Out<_>>()?,
            model: None,
        })
    }

    // --- frames ------------------------------------------------------------------------------

    /// The row in `to` of each row of `from`, which comes from it.
    fn map(&self, from: &Rc<Frame>, to: &Rc<Frame>) -> Out<Map> {
        if Rc::ptr_eq(from, to) {
            return Ok(None);
        }
        if let Some((_, m)) = from.maps.borrow().iter().find(|(f, _)| Rc::ptr_eq(f, to)) {
            return Ok(m.clone());
        }
        let Some((up, m)) = &from.up else {
            return refuse("a value of rows it does not come from");
        };
        let map = through(&self.map(up, to)?, m);
        from.maps.borrow_mut().push((Rc::clone(to), map.clone()));
        Ok(map)
    }

    fn row_column(&mut self, rows: Rows, i: usize, f: &Rc<Frame>) -> Out<Column> {
        let Some((at, rel)) = self.rows.get(rows).cloned().flatten() else {
            return refuse("a row that is not there");
        };
        let c = self.rel_column(&rel, i)?;
        let map = self.map(f, &at)?;
        self.at(&c, &map)
    }

    fn set_rows(&mut self, rows: Rows, f: &Rc<Frame>, rel: Rel) {
        if let Some(slot) = self.rows.get_mut(rows) {
            *slot = Some((Rc::clone(f), rel));
        }
    }

    /// The table of a slot, made the first time it is read.
    fn slot_tables(&mut self, slot: Slot) -> Out<(Rc<Frame>, Tables)> {
        match self.slots.get(slot).cloned().flatten() {
            Some(Held::Tables(f, t)) => Ok((f, t)),
            Some(Held::Later(f, t)) => {
                let made = self.table(&t, &f)?;
                self.hold(slot, Held::Tables(Rc::clone(&f), made.clone()));
                Ok((f, made))
            }
            _ => refuse("a variable that is not a table"),
        }
    }

    // --- what an expression depends on -------------------------------------------------------

    fn needs_x(&mut self, x: &X, gone: &HashSet<ColId>, n: &mut Needs) {
        match x {
            // (what is filtered, and by what the cells are told, is the same for the rows of a frame)
            X::Const(_) | X::Raised(_) | X::Scoped(_) | X::Filtered(_) => {}
            // (it sees the filter context alone)
            X::Referred(_) | X::Format(_) => {
                n.reads(None, gone);
                n.turns = true;
                n.shown |= self.items_shown;
            }
            X::Under(t, xs) => {
                xs.iter().for_each(|x| self.needs_x(x, gone, n));
                let gone = self.needs_calc(&t.at, gone, n);
                n.reads(None, &gone);
                n.turns = true;
                n.shown |= self.items_shown;
            }
            X::Row(r, i) => n.row(*r, *i),
            X::Related(r, _) => {
                n.whole.insert(*r);
            }
            X::Slot(s) => {
                n.slots.insert(*s);
            }
            X::Let(bs, x) => {
                self.needs_bounds(bs, gone, n);
                self.needs_x(x, gone, n);
            }
            X::Fun(_, xs) | X::Text(_, xs) | X::Asked(_, xs) | X::First(xs) => {
                xs.iter().for_each(|x| self.needs_x(x, gone, n));
            }
            X::Cmp(_, _, xs) | X::Both(_, xs) => xs.iter().for_each(|x| self.needs_x(x, gone, n)),
            X::If(xs) => xs.iter().for_each(|x| self.needs_x(x, gone, n)),
            X::Named(_, x) | X::Fails(x) | X::Blank(x) => self.needs_x(x, gone, n),
            X::Caught(a, b) => {
                self.needs_x(a, gone, n);
                self.needs_x(b, gone, n);
            }
            X::Agg(_, c) => n.reads(self.eng.col_table(*c).ok(), gone),
            X::Calc(c, x) => {
                let gone = self.needs_calc(c, gone, n);
                self.needs_x(x, &gone, n);
            }
            X::Count(t) | X::Empty(t) | X::One(t) | X::Sole(t) => self.needs_t(t, gone, n),
            X::In(xs, t) => {
                xs.iter().for_each(|x| self.needs_x(x, gone, n));
                self.needs_t(t, gone, n);
            }
            X::Lone(t, x) => {
                self.needs_x(x, gone, n);
                self.needs_t(t, gone, n);
            }
            X::Iter(_, t, r, x) => {
                n.own_rows.insert(*r);
                self.needs_t(t, gone, n);
                self.needs_x(x, gone, n);
            }
            X::Listed(l) => {
                n.own_rows.insert(l.rows);
                self.needs_t(&l.table, gone, n);
                self.needs_x(&l.body, gone, n);
                l.keys.iter().for_each(|(x, _)| self.needs_x(x, gone, n));
                l.with.iter().for_each(|x| self.needs_x(x, gone, n));
            }
            X::Rank(k) => {
                n.own_rows.insert(k.rows);
                self.needs_t(&k.table, gone, n);
                self.needs_x(&k.body, gone, n);
                self.needs_x(&k.value, gone, n);
            }
            X::Window(w, _) => self.needs_placed(w, gone, n),
        }
    }

    fn needs_bounds(&mut self, bs: &[(Slot, Bound)], gone: &HashSet<ColId>, n: &mut Needs) {
        for (s, b) in bs {
            n.own_slots.insert(*s);
            match b {
                Bound::X(x) => self.needs_x(x, gone, n),
                Bound::T(t) => self.needs_t(t, gone, n),
            }
        }
    }

    /// Whether an argument of `CALCULATE` turns a relationship on or off, itself or by what it computes: a measure, a
    /// variable, a column that is not the model's may.
    fn may_turn(&self, e: &Expr, depth: usize) -> bool {
        let own = match e {
            Expr::Column { table, name, .. } => {
                let known = table.as_ref().and_then(|t| self.eng.col_id(t, name));
                known.is_none()
            }
            Expr::Name { name, .. } => self.eng.table_id(name).is_none(),
            _ => changes_relationships(e),
        };
        let d = depth.saturating_add(1);
        own || depth > MAX_EXPR_DEPTH || inside(e).into_iter().any(|x| self.may_turn(x, d))
    }

    /// The columns whose filters `CALCULATE` replaces, with those already replaced.
    fn needs_calc(&mut self, c: &Calc, gone: &HashSet<ColId>, n: &mut Needs) -> HashSet<ColId> {
        let mut now = gone.clone();
        n.shown |= !c.selected.is_empty();
        // (relationships turned on or off: what reaches the tables read inside is not known here)
        n.anywhere |= c.same.iter().any(changes_relationships);
        n.turns |= c.same.iter().any(|e| self.may_turn(e, 0));
        for e in &c.same {
            now.extend(self.freed_by(e));
        }
        for r in &c.rows {
            match r.model {
                Some(_) => {
                    n.whole.insert(r.rows);
                }
                None => r.cols.iter().for_each(|(i, _)| n.row(r.rows, *i)),
            }
            now.extend(r.cols.iter().map(|(_, c)| *c));
        }
        for (c, _, x, keep) in &c.set {
            self.needs_x(x, gone, n);
            if !keep {
                now.insert(*c);
            }
        }
        for (_, _, x, _) in &c.when {
            self.needs_x(x, gone, n);
        }
        for k in &c.kept {
            self.needs_t(&k.table, gone, n);
            if let (Keeps::Column(_, c), false) = (&k.keeps, k.keep) {
                now.insert(*c);
            }
        }
        now
    }

    /// The columns whose filters the argument `e` of `CALCULATE` takes away, as far as it is plain to see.
    fn freed_by(&self, e: &Expr) -> Vec<ColId> {
        let Expr::Call { name, args, .. } = e else {
            return Vec::new();
        };
        if !["ALL", "REMOVEFILTERS"]
            .iter()
            .any(|n| name.eq_ignore_ascii_case(n))
        {
            return Vec::new();
        }
        let mut out = Vec::new();
        for a in args.iter().flatten() {
            match a {
                Expr::Name { name, .. } => {
                    if let Some(t) = self.eng.table_id(name) {
                        out.extend(self.eng.expanded_cols(t));
                    }
                }
                Expr::Column {
                    table: Some(t), name, ..
                } => out.extend(self.eng.col_id(t, name)),
                _ => {}
            }
        }
        out
    }

    fn needs_t(&mut self, t: &T, gone: &HashSet<ColId>, n: &mut Needs) {
        match t {
            T::Fixed(_) => {}
            T::Model(t, _) => n.reads(Some(*t), gone),
            T::Values(c, _) => n.reads(self.eng.col_table(*c).ok(), gone),
            T::Slot(s) => {
                n.slots.insert(*s);
            }
            T::Let(bs, t) => {
                self.needs_bounds(bs, gone, n);
                self.needs_t(t, gone, n);
            }
            T::Filter(t, r, xs) | T::Select(t, r, _, xs) => {
                n.own_rows.insert(*r);
                self.needs_t(t, gone, n);
                xs.iter().for_each(|x| self.needs_x(x, gone, n));
            }
            T::Distinct(t) | T::First(t, _) | T::Levels(t, _) | T::Leveled(t, ..) => self.needs_t(t, gone, n),
            T::Group(t, _, s, xs) => {
                n.own_slots.insert(*s);
                self.needs_t(t, gone, n);
                xs.iter().for_each(|x| self.needs_x(x, gone, n));
            }
            T::Window(w, pick) => {
                self.needs_placed(w, gone, n);
                match pick.as_ref() {
                    Pick::Shift(x) | Pick::At(x) => self.needs_x(x, gone, n),
                    Pick::Between(xs) => xs.iter().for_each(|(x, _)| self.needs_x(x, gone, n)),
                }
            }
            T::Summed(s) => {
                n.own_rows.extend([s.rows, s.own]);
                n.own_slots.insert(s.slot);
                self.needs_t(&s.source, gone, n);
                let all = s.by.iter().chain(&s.values);
                all.for_each(|x| self.needs_x(x, gone, n));
            }
            T::Top(k, t, r, xs) => {
                n.own_rows.insert(*r);
                self.needs_x(k, gone, n);
                self.needs_t(t, gone, n);
                xs.iter().for_each(|(x, _)| self.needs_x(x, gone, n));
            }
            T::Cross(ts) | T::Set(_, ts) => ts.iter().for_each(|t| self.needs_t(t, gone, n)),
            T::Instead(ts) => ts.iter().for_each(|t| self.needs_t(t, gone, n)),
            T::Each(t, r, u) => {
                n.own_rows.insert(*r);
                self.needs_t(t, gone, n);
                self.needs_t(u, gone, n);
            }
            T::Calc(c, t) => {
                let gone = self.needs_calc(c, gone, n);
                self.needs_t(t, &gone, n);
            }
            T::Cells(c) => {
                n.reads(None, gone);
                n.turns = true;
                c.values.iter().for_each(|x| self.needs_x(x, gone, n));
                for calc in c.local.iter().flat_map(|(base, each)| each.iter().chain([base])) {
                    self.needs_calc(calc, gone, n);
                }
            }
            T::Shown(_) => {
                n.shown = true;
                n.reads(None, &HashSet::new());
            }
            T::Dates(d) => {
                d.of.iter().for_each(|t| self.needs_t(t, gone, n));
                let more = d.count.iter().chain(&d.end);
                d.args.iter().chain(more).for_each(|x| self.needs_x(x, gone, n));
            }
            T::One(xs) => xs.iter().for_each(|x| self.needs_x(x, gone, n)),
        }
    }

    fn needs(&mut self, f: impl FnOnce(&mut Self, &mut Needs)) -> Needs {
        let mut n = Needs::default();
        f(self, &mut n);
        n.settle();
        n
    }

    /// `needs` where a table of a variable that is not made yet, and sees the filters of `f`, is what it is made
    /// of: it need not be made to know which rows of `f` have the same.
    fn needs_written(&mut self, f: &Rc<Frame>, needs: &Needs) -> Needs {
        let mut all = Needs {
            rows: needs.rows.clone(),
            whole: needs.whole.clone(),
            context: needs.context.clone(),
            tabs: needs.tabs.clone(),
            anywhere: needs.anywhere,
            turns: needs.turns,
            shown: needs.shown,
            ..Needs::default()
        };
        let mut left: Vec<Slot> = needs.slots.iter().copied().collect();
        let mut met: HashSet<Slot> = left.iter().copied().collect();
        while let Some(s) = left.pop() {
            let t = match self.slots.get(s).cloned().flatten() {
                Some(Held::Later(at, t)) if Rc::ptr_eq(&at.ctx, &f.ctx) && self.map(f, &at).is_ok() => t,
                _ => {
                    all.slots.insert(s);
                    continue;
                }
            };
            let own = self.needs(|r, n| r.needs_t(&t, &HashSet::new(), n));
            all.rows.extend(own.rows);
            all.whole.extend(own.whole);
            all.shown |= own.shown;
            all.turns |= own.turns;
            if let Some(gone) = &own.context {
                own.tabs.iter().for_each(|t| all.reads(Some(*t), gone));
                if own.anywhere {
                    all.reads(None, gone);
                }
            }
            left.extend(own.slots.into_iter().filter(|s| met.insert(*s)));
        }
        all
    }

    /// Adds what tells the values of `c` apart in `n` rows; `false`: only the rows do.
    fn told_apart(&self, c: &Column, n: usize, parts: &mut Vec<(Arc<Vec<u32>>, usize)>) -> bool {
        if let Some(e) = &c.err {
            parts.push((Arc::clone(&e.of), e.list.len().saturating_add(1)));
        }
        match &c.data {
            // (a text and its other spelling are one to a grouping, not to every function)
            Data::Coded(Dict::Own(..), codes) => parts.push((Arc::clone(codes), 0)),
            Data::Vals(_) | Data::Texts(_) => return false,
            _ => parts.extend(numbers(c, n, &self.known.keys)),
        }
        true
    }

    /// The rows of `f` that differ in what `needs` says, one of each, and the place of each row among them.
    fn narrowed(&mut self, f: &Rc<Frame>, needs: &Needs) -> Out<(Rc<Frame>, Map)> {
        let mut parts = Vec::new();
        if f.n <= 1 || needs.shown || !self.apart_by(f, needs, &mut parts)? {
            return Ok((Rc::clone(f), None));
        }
        self.one_of_each(f, &parts)
    }

    /// Adds to `parts` what `needs` tells the rows of `f` apart by; `false`: nothing less than the rows does.
    fn apart_by(&mut self, f: &Rc<Frame>, needs: &Needs, parts: &mut Vec<(Codes, usize)>) -> Out<bool> {
        let needs = &self.needs_written(f, needs);
        for (r, i) in &needs.rows {
            let c = self.row_column(*r, *i, f)?;
            if !self.told_apart(&c, f.n, parts) {
                return Ok(false);
            }
        }
        for r in &needs.whole {
            let Some((at, _)) = self.rows.get(*r).cloned().flatten() else {
                return refuse("a row that is not there");
            };
            match self.map(f, &at)? {
                Some(m) => parts.push((m, at.n)),
                None => return Ok(false),
            }
        }
        for s in &needs.slots {
            match self.slots.get(*s).cloned().flatten() {
                Some(Held::Column(at, c)) => {
                    let map = self.map(f, &at)?;
                    let c = self.at(&c, &map)?;
                    if !self.told_apart(&c, f.n, parts) {
                        return Ok(false);
                    }
                }
                _ => {
                    let (at, t) = self.slot_tables(*s)?;
                    if t.count == 1 {
                        continue;
                    }
                    match through(&t.of, &self.map(f, &at)?) {
                        Some(m) => parts.push((m, t.count)),
                        None => return Ok(false),
                    }
                }
            }
        }
        if let Some(gone) = &needs.context {
            let ctx = Rc::clone(&f.ctx);
            let mut reached: Vec<Arc<Vec<bool>>> = Vec::new();
            if !needs.anywhere {
                for t in &needs.tabs {
                    let mut to = self.eng.reach(&ctx.base, *t)?.to_vec();
                    if let Some(own) = to.get_mut(*t) {
                        *own = true;
                    }
                    reached.push(Arc::new(to));
                }
            }
            let told = |t: TabId| needs.anywhere || reached.iter().any(|r| r.get(t) == Some(&true));
            for by in ctx.by.iter().filter(|b| !b.within(gone)) {
                if !told(self.eng.col_table(by.col)?) {
                    continue;
                }
                let map = self.map(f, &by.at)?;
                parts.push((self.moved(&by.codes, &map)?, 0));
                if let Some(none) = &by.none {
                    let of = |i: usize| u32::from(none.get(place(&map, i)) == Some(&true));
                    parts.push((Arc::new(pool::table(f.n, of)), 2));
                }
            }
            for r in ctx.rowed.iter().filter(|r| told(r.table)) {
                let map = self.map(f, &r.at)?;
                parts.push((self.moved(&r.of, &map)?, 0));
            }
            for a in ctx.among.iter().filter(|a| !a.cols.is_subset(gone)) {
                if !told(self.eng.col_table(a.col)?) {
                    continue;
                }
                let map = self.map(f, &a.at)?;
                parts.push((self.moved(&a.of, &map)?, a.lists.len()));
            }
            for w in &ctx.when {
                if !told(self.eng.col_table(w.col)?) {
                    continue;
                }
                match self.map(f, &w.at)? {
                    Some(m) => parts.push((m, w.at.n)),
                    None => return Ok(false),
                }
            }
        }
        Ok(true)
    }

    /// The rows of `f` that `parts` tell apart, one of each, and the place of each row among them.
    pub(super) fn one_of_each(&mut self, f: &Rc<Frame>, parts: &[(Codes, usize)]) -> Out<(Rc<Frame>, Map)> {
        self.step(f.n.saturating_mul(parts.len().max(1)), f.n.saturating_mul(8))?;
        let g = combined(f.n, parts);
        if g.first.len() == f.n {
            return Ok((Rc::clone(f), None));
        }
        let small = Frame::new(
            g.first.len(),
            Some((Rc::clone(f), Some(Arc::new(g.first)))),
            Rc::clone(&f.ctx),
        );
        Ok((small, Some(Arc::new(g.of))))
    }

    // --- the filter context ------------------------------------------------------------------

    /// The frame of the same rows as `f` under what `CALCULATE` does, and the rows where a filter is an error.
    fn calculated(&mut self, c: &Calc, f: &Rc<Frame>) -> Out<(Rc<Frame>, Option<Errors>)> {
        if !(c.same.is_empty()
            && c.set.is_empty()
            && c.when.is_empty()
            && c.kept.is_empty()
            && c.selected.is_empty())
        {
            return self.as_an_argument(f, |run, f| run.filtered_by(c, f));
        }
        let rows: Vec<Rows> = c.rows.iter().map(|r| r.rows).collect();
        let same = |(at, r, _): &&(Rc<Frame>, Vec<Rows>, Rc<Frame>)| Rc::ptr_eq(at, f) && *r == rows;
        if let Some((.., made)) = self.turned.iter().find(same) {
            return Ok((Rc::clone(made), None));
        }
        let (made, err) = self.filtered_by(c, f)?;
        remember(&mut self.turned, (Rc::clone(f), rows, Rc::clone(&made)));
        Ok((made, err))
    }

    /// `ask` for the rows of `f` as `CALCULATE` evaluates its arguments: the blank rows that a role hides are there.
    fn as_an_argument<R>(
        &mut self,
        f: &Rc<Frame>,
        ask: impl FnOnce(&mut Self, &Rc<Frame>) -> Out<R>,
    ) -> Out<R> {
        if self.eng.show_hidden_blank || !self.eng.tabs.iter().any(|t| t.hidden_blank) {
            return ask(self, f);
        }
        // (what was read without them is not read there)
        let inner = match f.single {
            true => Frame::single((Rc::clone(f), None), f.ctx.child()),
            false => Frame::new(f.n, Some((Rc::clone(f), None)), Rc::clone(&f.ctx)),
        };
        self.eng.show_hidden_blank = true;
        let made = ask(self, &inner);
        self.eng.show_hidden_blank = false;
        made
    }

    fn filtered_by(&mut self, c: &Calc, f: &Rc<Frame>) -> Out<(Rc<Frame>, Option<Errors>)> {
        if f.single {
            return self.filtered_alone(c, f);
        }
        // (told before it is made for nothing: the table is another for each of the rows)
        if f.n > 1 {
            for k in c.kept.iter().filter(|k| matches!(k.keeps, Keeps::Across(_))) {
                if !self.needs(|r, n| r.needs_t(&k.table, &HashSet::new(), n)).none() {
                    return refuse(ACROSS);
                }
            }
        }
        // (each argument's errors by its place: the first to fail is told)
        let mut failing: Vec<(usize, Errors)> = Vec::new();
        // what the arguments read is read before
        let mut set = Vec::with_capacity(c.set.len());
        let mut when = Vec::with_capacity(c.when.len());
        for ((col, test, x, keep), at) in c.when.iter().zip(&c.places.when) {
            let v = self.scalar(x, f)?;
            let v = self.comparable(*col, &test.1, v, (*at, &mut failing), f.n)?;
            when.push((*col, test.clone(), v, *keep));
        }
        for ((col, test, x, keep), at) in c.set.iter().zip(&c.places.set) {
            let v = self.scalar(x, f)?;
            let v = self.comparable(*col, test, v, (*at, &mut failing), f.n)?;
            match self.looked_up(*col, &v)? {
                true => set.push((*col, v, *keep)),
                false => when.push((*col, ("==", Arc::clone(test)), v, *keep)),
            }
        }
        let mut kept: Vec<(Among, bool)> = Vec::with_capacity(c.kept.len());
        let mut kept_rows: Vec<(Rowed, bool)> = Vec::new();
        // (one for all the rows, where they are no lists)
        let mut same: Vec<(Vec<Filter>, bool)> = Vec::new();
        for (i, (k, at)) in c.kept.iter().zip(&c.places.kept).enumerate() {
            let t = self.kept_table(c, i, f)?;
            failing.extend(t.failing(f.n).map(|e| (*at, e)));
            let (lists, rows) = match self.listed(&t, &k.keeps, f) {
                Err(Stop::Refused(why)) if t.count == 1 && why != TOO_MANY => {
                    if let Some(tab) = self.tab_of(&t, 0, &k.keeps)? {
                        same.push((self.eng.tab_filters(&f.ctx.base, &tab)?, k.keep));
                    }
                    continue;
                }
                made => made?,
            };
            kept.extend(lists.into_iter().map(|a| (a, k.keep)));
            kept_rows.extend(rows.map(|r| (r, k.keep)));
        }
        let mut base = f.ctx.base.child();
        base.filters.extend(f.ctx.links.iter().cloned());
        let (mut by, mut tests) = (f.ctx.by.clone(), f.ctx.when.clone());
        let (mut among, mut rowed) = (f.ctx.among.clone(), f.ctx.rowed.clone());
        for r in &c.rows {
            let mut cols: HashSet<ColId> = r.cols.iter().map(|(_, c)| *c).collect();
            let mut turned_rows: Option<Rowed> = None;
            let turned: Vec<By> = match r.model {
                // (a row of a table filters the tables it leads to as well)
                Some(t) => {
                    let (by, own) = self.row_filters(r.rows, t, f)?;
                    turned_rows = own;
                    by
                }
                None => {
                    let mut turned: Vec<By> = Vec::with_capacity(r.cols.len());
                    for (i, c) in &r.cols {
                        let v = self.row_column(r.rows, *i, f)?;
                        let mut new = self.by_value(*c, &v, f)?;
                        // (a column of the model twice in a row: both of its values filter)
                        if let Some(i) = turned.iter().position(|b| b.col == *c) {
                            new = both(new, &turned.remove(i), None, f.n);
                        }
                        turned.push(new);
                    }
                    turned
                }
            };
            cols.extend(
                turned
                    .iter()
                    .flat_map(|b| b.cols.iter().flat_map(|l| l.iter().copied())),
            );
            self.eng.reset_groups(&mut base, &mut cols.iter().copied());
            self.eng.remove_cols(&mut base.filters, &cols)?;
            self.without(&cols, (&mut by, &mut tests, &mut among, &mut rowed))?;
            if let Some(t) = r.model {
                base.filters.extend(self.links_of(&f.ctx.base, t)?);
            }
            by.extend(turned);
            rowed.extend(turned_rows);
        }
        // (what any argument replaces goes before one of them is set)
        let replaced = set.iter().map(|(c, _, k)| (*c, *k));
        let replaced = replaced.chain(when.iter().map(|(c, _, _, k)| (*c, *k)));
        let replaced: Vec<(ColId, bool)> = replaced
            .chain(
                kept.iter()
                    .filter(|(a, _)| a.cols.len() == 1)
                    .map(|(a, k)| (a.col, *k)),
            )
            .collect();
        let mut set_on: HashSet<ColId> = replaced.iter().map(|(c, _)| *c).collect();
        let mut gone: HashSet<ColId> = HashSet::new();
        for (a, _) in kept.iter().filter(|(a, keep)| a.cols.len() != 1 && !keep) {
            gone.extend(a.cols.iter().copied());
        }
        for (filters, keep) in &same {
            let cols = || filters.iter().flat_map(|f| f.cols.iter().copied());
            set_on.extend(cols());
            if !keep {
                gone.extend(cols());
            }
        }
        for (r, keep) in &kept_rows {
            set_on.extend(r.cols.iter().copied());
            if !keep {
                gone.extend(r.cols.iter().copied());
            }
        }
        set_on.extend(gone.iter().copied());
        let whole_dates = c.kept.iter().all(|k| k.dates);
        for (c, _) in replaced.into_iter().filter(|(_, keep)| !keep) {
            gone.insert(c);
            if whole_dates && self.eng.is_date_key(c) {
                let t = self.eng.col_table(c)?;
                gone.extend(self.eng.table_cols(t));
            }
        }
        if !gone.is_empty() {
            self.eng.remove_cols(&mut base.filters, &gone)?;
            self.without(&gone, (&mut by, &mut tests, &mut among, &mut rowed))?;
        }
        for cols in &c.selected {
            self.eng.reset_unfiltered(&mut base, cols.as_ref());
            match cols {
                None => {
                    base.filters.clear();
                    by.clear();
                    tests.clear();
                    among.clear();
                    rowed.clear();
                }
                Some(cols) => {
                    let mut own = by.iter().map(|b| b.col).filter(|c| cols.contains(c));
                    self.eng.reset_groups(&mut base, &mut own);
                    self.eng.remove_cols(&mut base.filters, cols)?;
                    self.without(cols, (&mut by, &mut tests, &mut among, &mut rowed))?;
                }
            }
        }
        if !c.same.is_empty()
            && let Some(e) = self.common(&c.same, &mut base, (&mut by, &mut tests, &mut among, &mut rowed))?
        {
            failing.push((c.places.same, Errors::everywhere(e, f.n)));
        }
        for cols in &c.selected {
            self.back_to_shown(
                cols.as_ref(),
                f,
                (&mut base, &mut by, &mut tests, &mut among, &mut rowed),
            )?;
        }
        self.eng.reset_groups(&mut base, &mut set_on.into_iter());
        // (a value that is one for all the rows is a filter of the store)
        let (mut each, mut set_each) = (Vec::with_capacity(when.len()), Vec::with_capacity(set.len()));
        for (col, test, value, keep) in when {
            match self.same_for_all(col, &test.1, &value, f)? {
                Some(filter) => base.filters.push(filter),
                None => each.push((col, test, value, keep)),
            }
        }
        let equal: HashMap<ColId, Kernel> = c.set.iter().map(|(c, k, ..)| (*c, Arc::clone(k))).collect();
        for (col, value, keep) in set {
            let filter = match equal.get(&col) {
                Some(test) => self.same_for_all(col, test, &value, f)?,
                None => None,
            };
            match filter {
                Some(filter) => base.filters.push(filter),
                None => set_each.push((col, value, keep)),
            }
        }
        for (c, v, _) in set_each {
            let mut new = self.by_value(c, &v, f)?;
            // both the value there was and this one
            if let Some(i) = by.iter().position(|b| b.col == c) {
                let old = by.remove(i);
                let map = self.map(f, &old.at)?;
                let was = By {
                    codes: self.moved(&old.codes, &map)?,
                    ..old.clone()
                };
                new = both(new, &was, map, f.n);
                // (a row stays one, or nothing)
                if old.cols.as_ref().is_some_and(|l| l.len() != 1 || !l.contains(&c)) {
                    let mine = Part::By(By {
                        none: None,
                        ..new.clone()
                    });
                    new.parts = rows::made_of(old.parts.as_ref(), Part::By(old.clone()), mine);
                }
                (new.cols, new.from) = (old.cols, old.from);
            }
            by.push(new);
            // (nor what a list on the column leaves out)
            if let Some(i) = among.iter().position(|a| a.col == c) {
                let old = among.remove(i);
                let old = self.among_at(old, f)?;
                self.keep_among(old, f, &mut by, &mut among)?;
            }
        }
        for home in c.kept.iter().filter_map(|k| match &k.keeps {
            Keeps::Rows(home) => Some(*home),
            _ => None,
        }) {
            base.filters.extend(self.links_of(&f.ctx.base, home)?);
        }
        base.filters
            .extend(same.into_iter().flat_map(|(filters, _)| filters));
        let links = self.links_apart(&mut base);
        for (a, _) in kept {
            self.keep_among(a, f, &mut by, &mut among)?;
        }
        rowed.extend(kept_rows.into_iter().map(|(r, _)| r));
        for (col, (op, test), value, _) in each {
            tests.push(When {
                col,
                op,
                at: Rc::clone(f),
                test,
                value,
            });
        }
        let ctx = Ctx {
            base,
            by,
            when: tests,
            among,
            rowed,
            links,
            scope: Rc::clone(&f.ctx.scope),
        };
        failing.sort_by_key(|(at, _)| *at);
        let err = failing
            .into_iter()
            .fold(None, |e, (_, more)| either(e, Some(more)));
        let made = Frame::new(f.n, Some((Rc::clone(f), None)), Rc::new(ctx));
        Ok((made, err))
    }

    /// The values `v` that the column `c` is compared with, without those that are an error: their own, or that of
    /// comparing them with the column's, which has values of one type.
    fn comparable(
        &mut self,
        c: ColId,
        test: &Kernel,
        v: Column,
        (at, failing): (usize, &mut Vec<(usize, Errors)>),
        n: usize,
    ) -> Out<Column> {
        let (v, own) = v.split();
        let number = |v: &V| matches!(v, V::Num(_) | V::Whole(_) | V::Cur(_) | V::Date(_));
        let numbers = match &v.data {
            Data::Const(v) => number(v),
            Data::Nums(..) | Data::Units(..) | Data::Wholes(..) => true,
            _ => false,
        };
        // (two numbers can always be compared)
        let any = self.dict(c)?.some().filter(|any| !(numbers && number(any)));
        let other = match any {
            None => None,
            Some(any) => self.applied(&[&Column::constant(any), &v], test, n)?.split().1,
        };
        failing.extend(either(own, other).map(|e| (at, e)));
        Ok(v)
    }

    /// The filters that are the same for every row, added to `base`; what they replace of the others is dropped.
    /// Gives the error one of them is.
    fn common(
        &mut self,
        args: &[Expr],
        base: &mut FCtx,
        (by, tests, among, rowed): Parts<'_>,
    ) -> Out<Option<Wrong>> {
        // a filter stands for each column that has a value for each row, to see whether it is replaced
        let mut marks = Vec::new();
        let mut marked: Vec<ColId> = Vec::new();
        for b in by.iter() {
            match &b.cols {
                None => marked.push(b.col),
                Some(l) => marked.extend(l.iter().copied()),
            }
        }
        marked.extend(tests.iter().map(|w| w.col));
        marked.extend(among.iter().flat_map(|a| a.cols.iter().copied()));
        marked.extend(rowed.iter().flat_map(|r| r.cols.iter().copied()));
        for &c in &marked {
            let f = Filter {
                table: self.eng.col_table(c)?,
                cols: Arc::new(vec![c]),
                kind: FKind::Code(0),
            };
            marks.push(Arc::clone(&f.cols));
            base.filters.push(f);
        }
        let of: Vec<&Expr> = args.iter().collect();
        let scope = Scope {
            fc: base,
            rc: &[],
            env: &self.env,
            depth: 0,
            mdepth: 0,
        };
        let made = match self.eng.calc_ctx_with(&of, Vec::new(), &scope) {
            Ok(made) => made,
            Err(f) => {
                base.filters
                    .retain(|f| !marks.iter().any(|m| Arc::ptr_eq(&f.cols, m)));
                return Ok(Some(carried(f)?));
            }
        };
        let left: Vec<bool> = marks
            .iter()
            .map(|m| made.filters.iter().any(|f| Arc::ptr_eq(&f.cols, m)))
            .collect();
        *base = made;
        base.filters
            .retain(|f| !marks.iter().any(|m| Arc::ptr_eq(&f.cols, m)));
        let mut left = left.into_iter();
        let gone: HashSet<ColId> = marked
            .into_iter()
            .filter(|_| !left.next().unwrap_or(false))
            .collect();
        self.without(&gone, (by, tests, among, rowed))?;
        Ok(None)
    }

    /// Whether the values `v` equal (`==`) those of the column `c` that its dictionary finds for them, and no
    /// other: numbers of one kind that doubles hold. Texts that are equal may be several values of a column, and
    /// a whole number of 19 digits equals the double nearest to it.
    fn looked_up(&mut self, c: ColId, v: &Column) -> Out<bool> {
        let small = |v: &Column| match &v.data {
            Data::Nums(date, x, None) => {
                (!x.iter().any(|x| whole::is_past(*x) || x.is_nan())).then_some(*date)
            }
            _ => None,
        };
        let values = match &v.data {
            Data::Const(V::Num(x)) => (!whole::is_past(*x) && !x.is_nan()).then_some(false),
            Data::Coded(d, _) => small(d.all()),
            _ => small(v),
        };
        let own = match &self.dict(c)?.all().data {
            Data::Nums(date, x, _) => (!x.iter().any(|x| whole::is_past(*x) || x.is_nan())).then_some(*date),
            _ => None,
        };
        Ok(values.is_some() && values == own)
    }

    /// Whether a blank is a value of the column `c`: some row has one, or unmatched rows lead to it.
    fn holds_blank(&mut self, c: ColId) -> Out<bool> {
        // (a filter keeps the unmatched rows under a blank that a role hides from the lists)
        let codes = self
            .eng
            .listing(true, |eng| eng.values_codes(&FCtx::default(), c, true))?;
        Ok(codes.contains(&0))
    }

    /// The column `c` filtered by the value `v` of each row of `f`.
    fn by_value(&mut self, c: ColId, v: &Column, f: &Rc<Frame>) -> Out<By> {
        let by = |codes: Arc<Vec<u32>>, none: Option<Arc<Vec<bool>>>| By {
            col: c,
            at: Rc::clone(f),
            codes,
            none,
            cols: None,
            from: None,
            parts: None,
        };
        if let Data::Coded(Dict::Model(of, ..), codes) = &v.data
            && *of == c
        {
            return Ok(by(Arc::clone(codes), None));
        }
        let (values, codes): (Vec<V>, _) = match &v.data {
            Data::Coded(d, codes) => {
                let all = d.values().map(std::borrow::Cow::into_owned);
                (all.collect(), Some(codes))
            }
            Data::Const(x) => (vec![x.clone()], None),
            _ => ((0..f.n).map(|i| v.get(i).into_owned()).collect(), None),
        };
        self.eng.tick(values.len())?;
        let mut found = Vec::with_capacity(values.len());
        let blank = self.holds_blank(c)?;
        for x in &values {
            let code = self.eng.code_of(c, x)?.filter(|k| *k != 0 || blank);
            found.push(code.unwrap_or(NONE));
        }
        let of = match (codes, &v.data) {
            (Some(codes), _) => gathered(&found, codes),
            (None, Data::Const(_)) => vec![found.first().copied().unwrap_or(NONE); f.n],
            (None, _) => found,
        };
        let none = of
            .contains(&NONE)
            .then(|| Arc::new(of.iter().map(|c| *c == NONE).collect()));
        let of = of.into_iter().map(|c| if c == NONE { 0 } else { c }).collect();
        Ok(by(Arc::new(of), none))
    }

    /// The columns of the context of `f` that filter the rows of `t`, with their codes in `f`.
    fn reaching(&mut self, f: &Rc<Frame>, t: TabId) -> Out<Vec<(ColId, Arc<Vec<u32>>)>> {
        let ctx = Rc::clone(&f.ctx);
        let reach = self.eng.reach(&ctx.base, t)?;
        let mut out = Vec::new();
        for b in ctx.telling(self.eng, t, &reach) {
            let home = self.eng.col_table(b.col)?;
            if home == t || reach.get(home) == Some(&true) {
                let map = self.map(f, &b.at)?;
                out.push((b.col, self.moved(&b.codes, &map)?));
            }
        }
        Ok(out)
    }

    /// The rows of `f` that see no row of `t`: the value of a filter that reaches it is not in its column.
    fn blind(&mut self, f: &Rc<Frame>, t: TabId) -> Out<Option<Vec<bool>>> {
        let ctx = Rc::clone(&f.ctx);
        if ctx.by.iter().all(|b| b.none.is_none()) {
            return Ok(None);
        }
        let reach = self.eng.reach(&ctx.base, t)?;
        let mut out: Option<Vec<bool>> = None;
        for b in &ctx.by {
            let Some(none) = &b.none else { continue };
            let home = self.eng.col_table(b.col)?;
            if home != t && reach.get(home) != Some(&true) {
                continue;
            }
            let map = self.map(f, &b.at)?;
            let all = out.get_or_insert_with(|| vec![false; f.n]);
            for (i, o) in all.iter_mut().enumerate() {
                *o |= none.get(place(&map, i)) == Some(&true);
            }
        }
        Ok(out)
    }

    /// How each row of `t` leads to one code of the column `c`; `None`: to several, or to none
    /// (`preview_eval_batch_bridge.rs`).
    fn led(&mut self, base: &FCtx, t: TabId, c: ColId) -> Out<Option<Arc<Lut>>> {
        Ok(self.eng.lut_unmade(base, t, c)?.filter(|l| !l.numbers_rows()))
    }

    /// The code of the column `c` in each of the rows `rows` of a table, which `lut` leads to it.
    fn led_at(&mut self, lut: &Lut, c: ColId, rows: &Map) -> Out<Arc<Vec<u32>>> {
        let t = self.eng.col_table(lut.reads())?;
        // (made whole when it is read for many rows)
        let codes = match self.few_codes(t, lut.reads(), rows)? {
            Some(few) => few,
            None => {
                lut.make();
                self.codes_at((t, lut.reads()), rows)?
            }
        };
        if lut.reads() == c {
            return Ok(codes);
        }
        let mut of = codes.to_vec();
        self.step(of.len(), of.len().saturating_mul(4))?;
        lut.grouped(&mut of);
        Ok(Arc::new(of))
    }

    /// The rows of `t` the common filters of `f` leave.
    fn visible(&mut self, f: &Rc<Frame>, t: TabId) -> Out<(usize, Map)> {
        let n = self.eng.rows(t)?;
        if f.ctx.base.filters.is_empty() {
            return Ok((n, None));
        }
        let rows = self.eng.visible_rows(&f.ctx.base, t)?;
        if rows.len() == n {
            return Ok((n, None));
        }
        self.step(n, rows.len().saturating_mul(4))?;
        Ok((rows.len(), Some(Arc::new(rows))))
    }

    /// The rows on the left with those on the right that have the same numbers, as pairs in the order of the
    /// left ones, then of the right ones.
    fn joined(
        &mut self,
        left: (usize, Vec<Arc<Vec<u32>>>),
        right: (usize, Vec<Arc<Vec<u32>>>),
    ) -> Out<(Vec<u32>, Vec<u32>)> {
        self.joined_to(left, right, self.most)
    }

    /// [`Run::joined`], refused before they are made when the pairs are more than `most`.
    fn joined_to(
        &mut self,
        (n, left): (usize, Vec<Arc<Vec<u32>>>),
        (m, right): (usize, Vec<Arc<Vec<u32>>>),
        most: usize,
    ) -> Out<(Vec<u32>, Vec<u32>)> {
        self.step(n.saturating_add(m), n.saturating_add(m).saturating_mul(8))?;
        // (one number each, and a row on the right alone with its own: the place of each)
        if let ([l], [r]) = (left.as_slice(), right.as_slice())
            && let Some(found) = by_place(l, r)
        {
            return Ok(found);
        }
        let parts: Vec<(Arc<Vec<u32>>, usize)> = right
            .iter()
            .zip(&left)
            .map(|(r, l)| {
                let of = |i: usize| match i.checked_sub(m) {
                    None => r.get(i).copied().unwrap_or(0),
                    Some(i) => l.get(i).copied().unwrap_or(0),
                };
                (Arc::new(pool::table(n.saturating_add(m), of)), 0)
            })
            .collect();
        let g = combined(n.saturating_add(m), &parts);
        let (own, asked) = g.of.split_at(m.min(g.of.len()));
        // (each on the right alone with its numbers, as a key is: a row on the left has one or none)
        let alone = g.first.partition_point(|r| (*r as usize) < m) == m;
        if alone {
            let row = |i: usize| asked.get(i).copied().filter(|g| (*g as usize) < m);
            let parts = n.div_ceil(TASK);
            let part = |t: usize| -> (Vec<u32>, Vec<u32>) {
                let from = t.saturating_mul(TASK);
                (from..from.saturating_add(TASK).min(n))
                    .filter_map(|i| Some((row_number(i), row(i)?)))
                    .unzip()
            };
            let made = pool::map(parts, part).unwrap_or_else(|| (0..parts).map(part).collect());
            let (a, b): (Vec<Vec<u32>>, Vec<Vec<u32>>) = made.into_iter().unzip();
            return Ok((pool::joined(a), pool::joined(b)));
        }
        let of = lists(&Some(Arc::new(own.to_vec())), m, g.first.len());
        let total: usize = asked.iter().map(|g| list(&of, *g as usize).len()).sum();
        if total > most {
            return refuse(TOO_MANY);
        }
        self.step(total, total.saturating_mul(8))?;
        let (mut a, mut b) = (Vec::with_capacity(total), Vec::with_capacity(total));
        for (i, g) in asked.iter().enumerate() {
            let rows = list(&of, *g as usize);
            a.extend(std::iter::repeat_n(row_number(i), rows.len()));
            b.extend_from_slice(rows);
        }
        Ok((a, b))
    }

    /// The rows of each table of `t` for each row of the `n` of a frame: the frame's row, the table's.
    fn spread(&mut self, t: &Tables, n: usize) -> Out<(Map, Map)> {
        if n == 1 && t.count == 1 {
            // (every row is the one row's; a variable may hold the tables of other rows too)
            return Ok((Some(Arc::new(vec![0; t.rel.n])), None));
        }
        if t.of.is_none() && t.count == n {
            return Ok((t.cell.clone(), None));
        }
        let of = lists(&t.cell, t.rel.n, t.count);
        let at = |i: usize| if t.count == 1 { 0 } else { place(&t.of, i) };
        let total = (0..n).fold(0usize, |s, i| s.saturating_add(list(&of, at(i)).len()));
        if total > self.most {
            return refuse(TOO_MANY);
        }
        self.step(total, total.saturating_mul(8))?;
        let (mut a, mut b) = (Vec::with_capacity(total), Vec::with_capacity(total));
        for i in 0..n {
            let rows = list(&of, at(i));
            a.extend(std::iter::repeat_n(row_number(i), rows.len()));
            b.extend_from_slice(rows);
        }
        Ok((Some(Arc::new(a)), Some(Arc::new(b))))
    }

    /// The rows of `t` as a frame, where an expression that reads of `f` what `needs` says is computed: the
    /// tables in it, those of each row of `f` when the expression tells the rows of `f` apart.
    fn opened(&mut self, t: Tables, rows: Rows, f: &Rc<Frame>, needs: &Needs) -> Out<(Rc<Frame>, Tables)> {
        let t = if needs.none() {
            t
        } else {
            let (cell, picked) = self.spread(&t, f.n)?;
            Tables {
                rel: self.rel_at(&t.rel, &picked)?,
                cell,
                count: f.n,
                of: None,
                err: t.failing(f.n),
                order: t.order.at(&picked),
            }
        };
        // a row of `f` for each table
        let one: Map = match (&t.of, t.count == f.n) {
            (None, true) => t.cell.clone(),
            (of, _) => {
                let mut first = vec![0u32; t.count];
                if t.count > 1 {
                    for i in (0..f.n).rev() {
                        if let Some(slot) = first.get_mut(place(of, i)) {
                            *slot = row_number(i);
                        }
                    }
                }
                let at = |i: usize| if t.count == 1 { 0 } else { place(&t.cell, i) };
                Some(Arc::new(pool::table(t.rel.n, |i| {
                    first.get(at(i)).copied().unwrap_or(0)
                })))
            }
        };
        let one = match one {
            None if f.n == 1 => Some(Arc::new(vec![0; t.rel.n])),
            m => m,
        };
        let shown = needs.shown.then(|| (Rc::clone(f), t.clone(), rows));
        let frame = Frame::showing(t.rel.n, Some((Rc::clone(f), one)), Rc::clone(&f.ctx), shown);
        self.set_rows(rows, &frame, t.rel.clone());
        Ok((frame, t))
    }

    // --- scalars -----------------------------------------------------------------------------

    pub(super) fn scalar(&mut self, x: &X, f: &Rc<Frame>) -> Out<Column> {
        let before = self.trying();
        let made = match x {
            // (the tables that are its filters may have too many rows together)
            X::Calc(c, _) if f.n > 1 && !c.kept.is_empty() => {
                let was = std::mem::replace(&mut self.most, MOST_AT_ONCE);
                let had = self.holding();
                let made = self.scalar_at_once(x, f);
                self.most = was;
                if matches!(made, Err(Stop::Refused(TOO_MANY))) {
                    self.goes_one_by_one(TOO_MANY, f, before);
                    self.let_go(had)?;
                    let [first, second] = self.halves(f, |run, part| run.scalar(x, part))?;
                    return Ok(one_then_other(&first, &second, f.n));
                }
                made
            }
            _ => self.scalar_at_once(x, f),
        };
        match made {
            Err(Stop::Refused(why)) if self.goes_one_by_one(why, f, before) => self.scalar_one_by_one(x, f),
            made => made,
        }
    }

    fn scalar_at_once(&mut self, x: &X, f: &Rc<Frame>) -> Out<Column> {
        let n = f.n;
        if !self.folded.is_empty()
            && let Some(made) = self.folded_before(x, f)
        {
            return Ok(made);
        }
        if let X::Empty(t) = x
            && let Some(made) = self.empty_of(t, f)?
        {
            return Ok(made);
        }
        if let Some(made) = self.whole(x, f)? {
            return Ok(made);
        }
        Ok(match x {
            X::Const(v) => Column::constant(v.clone()),
            X::Raised(e) => Column::failed(Arc::clone(e), n),
            X::Row(r, i) => self.row_column(*r, *i, f)?,
            X::Related(_, c)
                if let Some((at, of, made)) = &self.led_to
                    && Rc::ptr_eq(at, f)
                    && of == c =>
            {
                made.clone()
            }
            X::Related(r, c) => {
                let Some((at, rel)) = self.rows.get(*r).cloned().flatten() else {
                    return refuse("a row that is not there");
                };
                let Some((t, rows)) = &rel.model else {
                    return refuse("RELATED of rows that are not a table's");
                };
                let Some(codes) = self.related(&f.ctx.base, *t, *c, rows)? else {
                    let e = Fail::dax(format!(
                        "RELATED({}) needs a row context of a related table",
                        self.eng.col_name(*c)
                    ));
                    return Ok(Column::failed(carried(e)?, n));
                };
                let col = Column::of(Data::Coded(self.dict(*c)?, codes));
                let map = self.map(f, &at)?;
                self.at(&col, &map)?
            }
            X::Slot(s) => match self.slots.get(*s).cloned().flatten() {
                Some(Held::Column(at, c)) => {
                    let map = self.map(f, &at)?;
                    self.at(&c, &map)?
                }
                _ => return refuse("a variable that is not a value"),
            },
            X::Let(bs, x) => {
                let failing = self.bind(bs, f)?;
                self.scalar(x, f)?.after(failing)
            }
            X::Named(name, x) => self.scalar(x, f)?.of_measure(name),
            X::Fun(k, xs) => {
                let xs = xs.iter().map(|x| self.scalar(x, f)).collect::<Out<Vec<_>>>()?;
                self.applied(&xs.iter().collect::<Vec<_>>(), k, n)?
            }
            X::Cmp(op, k, xs) => {
                if let Some(made) = self.beside_zero((op, k), xs, f)? {
                    return Ok(made);
                }
                let xs = xs.iter().map(|x| self.scalar(x, f)).collect::<Out<Vec<_>>>()?;
                if let [a, b] = xs.as_slice()
                    && let Some(made) = compared(op, a, b, n)
                {
                    self.step(n, n)?;
                    return Ok(made);
                }
                self.applied(&xs.iter().collect::<Vec<_>>(), k, n)?
            }
            X::Asked(call, xs) => self.asked(call, xs, f)?,
            X::If(xs) => {
                let [c, a, b] = xs.as_ref();
                let (c, a, b) = (self.scalar(c, f)?, self.scalar(a, f)?, self.scalar(b, f)?);
                self.step(n, n.saturating_mul(16))?;
                chosen(&c, &a, &b, n)
            }
            X::Both(and, xs) => {
                let [a, b] = xs.as_ref();
                let (a, b) = (self.scalar(a, f)?, self.scalar(b, f)?);
                self.applied(&[&a, &b], &joined(*and), n)?
            }
            X::First(xs) => {
                let mut left = xs.iter().rev();
                let mut made = match left.next() {
                    Some(x) => self.scalar(x, f)?,
                    None => Column::constant(V::Blank),
                };
                let blank = blank();
                for x in left {
                    let a = self.scalar(x, f)?;
                    self.step(n, n.saturating_mul(16))?;
                    let c = computed(&[&a], n, blank.as_ref());
                    made = chosen(&c, &made, &a, n);
                }
                made
            }
            X::Caught(a, b) => {
                let (a, b) = (self.scalar(a, f)?, self.scalar(b, f)?);
                self.applied(&[&a, &b], &catching(true), n)?
            }
            X::Fails(a) => {
                let a = self.scalar(a, f)?;
                self.applied(&[&a], &catching(false), n)?
            }
            X::Blank(a) => match self.blank_of(a, f)? {
                Some(made) => made,
                None => {
                    let a = self.scalar(a, f)?;
                    self.applied(&[&a], &blank(), n)?
                }
            },
            X::Agg(agg, c) => self.aggregate(*agg, *c, f)?,
            X::Scoped(c) => Column::constant(V::Bool(f.ctx.scope.contains(c))),
            X::Filtered(cols) => Column::constant(V::Bool(is_filtered(&f.ctx, cols))),
            X::Referred(k) => self.referred(*k, f)?,
            X::Under(t, xs) => {
                let [a, b] = xs.as_ref();
                let (a, b) = (self.scalar(a, f)?, self.scalar(b, f)?);
                self.under_items(t, [&a, &b], f)?
            }
            X::Format(k) => self.format_of(*k, f)?,
            X::Calc(c, x) => {
                // (rows of a table as a filter of what reads that table alone stay conditions)
                if let Some(inner) = self.under_rows(c, x, f)? {
                    return self.scalar(x, &inner);
                }
                let (inner, err) = self.calculated(c, f)?;
                self.scalar(x, &inner)?.after(err)
            }
            _ => {
                // over tables: once for each different thing they depend on
                let needs = self.needs(|r, n| r.needs_x(x, &HashSet::new(), n));
                let (g, map) = self.narrowed(f, &needs)?;
                let made = self.over_in_parts(x, &g)?;
                self.at(&made, &map)?
            }
        })
    }

    /// Evaluates variables; the rows where one is an error, which what follows them is too.
    fn bind(&mut self, bs: &[(Slot, Bound)], f: &Rc<Frame>) -> Out<Option<Errors>> {
        let mut failing = None;
        for (s, b) in bs {
            let held = match b {
                Bound::X(x) => {
                    let c = self.scalar(x, f)?;
                    failing = either(failing, c.err.clone());
                    Held::Column(Rc::clone(f), c)
                }
                Bound::T(t) if self.never_fails(t, 0) => {
                    self.write(*s, f, t);
                    Held::Later(Rc::clone(f), Rc::clone(t))
                }
                // (read or not, its error is there)
                Bound::T(t) => {
                    self.write(*s, f, t);
                    let t = self.table(t, f)?;
                    failing = either(failing, t.failing(f.n));
                    Held::Tables(Rc::clone(f), t)
                }
            };
            self.hold(*s, held);
        }
        Ok(failing)
    }

    fn applied(&mut self, xs: &[&Column], k: &Kernel, n: usize) -> Out<Column> {
        self.step(n, n.saturating_mul(16))?;
        let made = computed(xs, n, k.as_ref());
        // (texts of errors, each different one)
        if let Some(e) = made.err.as_ref().filter(|e| e.list.len() > TASK) {
            self.step(0, e.bytes())?;
        }
        Ok(made)
    }

    /// A function asked of the evaluator, once for each different row of its arguments.
    fn asked(&mut self, of: &Rc<Question>, xs: &[X], f: &Rc<Frame>) -> Out<Column> {
        let xs = xs.iter().map(|x| self.scalar(x, f)).collect::<Out<Vec<_>>>()?;
        let cols: Vec<&Column> = xs.iter().collect();
        // (values one to a grouping may be two to a function: the rows of texts are told by their codes)
        let mut parts: Vec<(Arc<Vec<u32>>, usize)> = Vec::new();
        let mut apart = false;
        for c in &cols {
            match &c.data {
                Data::Const(_) => {}
                Data::Coded(_, codes) => parts.push((Arc::clone(codes), 0)),
                Data::Vals(_) | Data::Texts(_) => apart = true,
                _ => parts.extend(numbers(c, f.n, &self.known.keys)),
            }
            // (a row with a mark is not one with the value beside the mark)
            if let Some(e) = &c.err {
                parts.push((Arc::clone(&e.of), e.list.len().saturating_add(1)));
            }
        }
        let g = match apart {
            true => grouped::<_, super::cols::Mixed>(f.n, |i| i as u64),
            false => combined(f.n, &parts),
        };
        let mut made = Vec::with_capacity(g.first.len());
        self.eng.tick(g.first.len())?;
        // (the types of the arguments' own expressions)
        let noted = self.eng.noted_types();
        let types = of.names.iter().zip(&of.types);
        self.eng
            .type_tables
            .extend(types.map(|(n, t)| (n.clone(), None, *t)));
        for r in &g.first {
            let read: Vec<Result<V, Wrong>> = cols
                .iter()
                .map(|c| c.read(*r as usize).map(std::borrow::Cow::into_owned))
                .collect();
            let value = self.asked_once(of, read);
            if value.is_err() {
                self.eng.forget_types(noted);
            }
            made.push(value?);
        }
        self.eng.forget_types(noted);
        let blank = || Ok(V::Blank);
        let made = built(made.len(), |i| made.get(i).cloned().unwrap_or_else(blank));
        self.at(&made, &Some(Arc::new(g.of)))
    }

    /// [`Run::asked`] of the arguments `read`.
    fn asked_once(&mut self, of: &Question, read: Vec<Result<V, Wrong>>) -> Out<Result<V, Wrong>> {
        let mut env: Env = Env::new();
        // an argument that is an error stands as one the evaluator tells apart, and may not read
        let mut failed: Vec<(String, String, Wrong)> = Vec::new();
        for (name, v) in of.names.iter().zip(read) {
            match v {
                Ok(v) => env.push((name.clone(), Bind::S(v))),
                Err(e) => failed.push((name.clone(), format!("{name} is an error"), e)),
            }
        }
        let fc = FCtx::default();
        let scope = Scope {
            fc: &fc,
            rc: &[],
            env: &env,
            depth: 0,
            mdepth: 0,
        };
        let with_errors;
        let call = match failed.is_empty() {
            true => &of.call,
            false => {
                with_errors = failing_call(&of.call, &failed);
                &with_errors
            }
        };
        match self.eng.scalar(call, &scope) {
            Ok(v) => Ok(Ok(v)),
            Err(Fail::Dax(e)) if failed.iter().any(|(_, why, _)| *why == e.why) => {
                let own = failed.into_iter().find(|(_, why, _)| *why == e.why);
                Ok(Err(own.map_or_else(|| Wrong::new(Fail::Dax(e)), |(.., e)| e)))
            }
            Err(f) => Ok(Err(carried(f)?)),
        }
    }

    /// [`Run::over`], half of the rows of `f` after the other where their tables have too many rows together, each half
    /// letting go of them.
    fn over_in_parts(&mut self, x: &X, f: &Rc<Frame>) -> Out<Column> {
        let most = if f.n > 1 { MOST_AT_ONCE } else { MAX_PAIRS };
        let was = std::mem::replace(&mut self.most, most);
        let before = self.holding();
        let made = self.over(x, f);
        self.most = was;
        match made {
            Err(Stop::Refused(TOO_MANY)) if f.n > 1 => self.let_go(before)?,
            made => return made,
        }
        let [first, second] = self.halves(f, |run, part| run.over_in_parts(x, part))?;
        Ok(one_then_other(&first, &second, f.n))
    }

    /// The scalars made of tables, in each row of `f`.
    fn over(&mut self, x: &X, f: &Rc<Frame>) -> Out<Column> {
        Ok(match x {
            X::Count(t) => {
                // (the values of a column, where no blank is added to them, are counted by the store)
                if let T::Values(c, blank) = t.as_ref() {
                    let home = self.eng.col_table(*c)?;
                    if !(*blank && self.eng.has_blank_row(home)?) && !self.eng.hides_blank(home) {
                        return self.aggregate(Agg::Distinct, *c, f);
                    }
                }
                if let Some(made) = self.counted_rows(t, f)? {
                    return Ok(made);
                }
                if let Some(made) = self.counted_members(t, f)? {
                    return Ok(made);
                }
                if let Some(made) = self.folds("COUNTROWS", t, None, f)? {
                    return Ok(made);
                }
                if let Some(made) = self.of_conditions("COUNTROWS", t, None, f)? {
                    return Ok(made);
                }
                let one = X::Const(V::Num(1.0));
                if let Some(made) = self.running(("COUNTX", false), t, usize::MAX, &one, f)? {
                    return Ok(made);
                }
                let t = self.table(t, f)?;
                let k = self.counts(&t);
                let count = |i: usize| k.get(i).copied().unwrap_or(0);
                let made = built(t.count, |i| {
                    Ok(match count(i) {
                        0 => V::Blank,
                        k => V::Num(f64::from(k)),
                    })
                });
                self.told(&made, &t, f)?
            }
            X::Empty(t) | X::One(t) => {
                let one = matches!(x, X::One(_));
                let t = self.table(t, f)?;
                let k = self.counts(&t);
                let count = |i: usize| k.get(i).copied().unwrap_or(0);
                let made = built(t.count, |i| Ok(V::Bool(count(i) == u32::from(one))));
                self.told(&made, &t, f)?
            }
            X::Listed(l) => self.listed_values(l, f)?,
            X::Sole(t) => {
                let t = self.table(t, f)?;
                let c = self.rel_column(&t.rel, 0)?;
                let of = lists(&t.cell, t.rel.n, t.count);
                let err = t.failing(f.n);
                built(f.n, |i| {
                    match list(&of, if t.count == 1 { 0 } else { place(&t.of, i) }) {
                        [] => Ok(V::Blank),
                        [r] => c.read(*r as usize).map(std::borrow::Cow::into_owned),
                        _ => Err(Wrong::new(Fail::dax(
                            "a table of multiple values was supplied where a single value was expected",
                        ))),
                    }
                })
                .after(err)
            }
            X::Lone(t, other) => {
                let t = self.table(t, f)?;
                let other = self.scalar(other, f)?;
                let c = self.rel_column(&t.rel, 0)?;
                let of = lists(&t.cell, t.rel.n, t.count);
                let err = t.failing(f.n);
                built(f.n, |i| {
                    match list(&of, if t.count == 1 { 0 } else { place(&t.of, i) }) {
                        [r] => c.read(*r as usize),
                        _ => other.read(i),
                    }
                    .map(std::borrow::Cow::into_owned)
                })
                .after(err)
            }
            X::In(xs, t) if xs.len() != 1 => {
                let t = self.table(t, f)?;
                let (mut left, mut right) = (Vec::new(), Vec::new());
                let mut err = None;
                for (i, x) in xs.iter().enumerate() {
                    let (v, own) = self.scalar(x, f)?.split();
                    err = either(err, own);
                    let c = self.rel_column(&t.rel, i)?;
                    let (a, b) = self.equal_values(&v, f.n, &c, t.rel.n)?;
                    left.push(a);
                    right.push(b);
                }
                if t.count > 1 {
                    left.push(self.table_of_rows(&t, f.n));
                    right.extend(t.cell.clone());
                }
                let (met, _) = self.joined((f.n, left), (t.rel.n, right))?;
                let mut there = vec![false; f.n];
                for i in met {
                    if let Some(t) = there.get_mut(i as usize) {
                        *t = true;
                    }
                }
                let err = either(err, t.failing(f.n));
                Column::of(Data::Flags(Arc::new(there))).after(err)
            }
            X::In(xs, t) => {
                let t = self.table(t, f)?;
                let c = self.rel_column(&t.rel, 0)?;
                let v = match xs.first() {
                    Some(x) => self.scalar(x, f)?,
                    None => Column::constant(V::Blank),
                };
                let (v, err) = v.split();
                let err = either(err, t.failing(f.n));
                let mut met: HashSet<(u32, _)> = HashSet::with_capacity(t.rel.n);
                self.eng.tick(t.rel.n)?;
                for i in 0..t.rel.n {
                    let cell = if t.count == 1 {
                        0
                    } else {
                        row_number(place(&t.cell, i))
                    };
                    met.insert((cell, c.get(i).equal_key()));
                }
                built(f.n, |i| {
                    let cell = if t.count == 1 {
                        0
                    } else {
                        row_number(place(&t.of, i))
                    };
                    Ok(V::Bool(met.contains(&(cell, v.get(i).equal_key()))))
                })
                .after(err)
            }
            X::Iter(of, t, rows, body) => {
                if let Some(made) = self.expression(*rows, t, f)? {
                    return Ok(made);
                }
                if let Some(made) = self.folds(of, t, Some((*rows, body)), f)? {
                    return Ok(made);
                }
                if let Some(made) = self.of_conditions(of, t, Some((*rows, body)), f)? {
                    return Ok(made);
                }
                let whole = self.whole.contains(rows);
                if let Some(made) = self.running((*of, whole), t, *rows, body, f)? {
                    return Ok(made);
                }
                if let Some(made) = self.folded_at_once(x, f)? {
                    return Ok(made);
                }
                if let Some(made) = self.expressed_in_a_pass((*of, whole), t, (*rows, body), f)? {
                    return Ok(made);
                }
                // (an iterator passes over blanks: the members without a row of the facts give one)
                let blank = self.without_rows(body, *rows);
                let t = match blank {
                    Some((V::Blank, facts)) => self.met(t, &facts, f)?,
                    _ => None,
                }
                .map_or_else(|| self.table(t, f), Ok)?;
                let needs = self.outer(*rows, |r, n| r.needs_x(body, &HashSet::new(), n));
                let (inner, t) = self.opened(t, *rows, f, &needs)?;
                let c = self.scalar(body, &inner)?;
                let whole = self.whole.contains(rows);
                let made = self.gathered_by((*of, whole), &c, (t.rel.n, &t.order), &t.cell, t.count)?;
                self.told(&made, &t, f)?
            }
            X::Rank(k) => {
                let value = self.scalar(&k.value, f)?;
                // (what is ranked among may be the same for rows whose own values differ)
                let both = self.outer(k.rows, |r, n| {
                    r.needs_t(&k.table, &HashSet::new(), n);
                    r.needs_x(&k.body, &HashSet::new(), n);
                });
                let (g, map) = self.narrowed(f, &both)?;
                let t = self.table(&k.table, &g)?;
                let needs = self.outer(k.rows, |r, n| r.needs_x(&k.body, &HashSet::new(), n));
                let (inner, t) = self.opened(t, k.rows, &g, &needs)?;
                let c = self.scalar(&k.body, &inner)?;
                let of = match t.count {
                    1 => None,
                    _ => through(&t.of, &map),
                };
                let t = Tables { of, ..t };
                self.rank_among(&t, &c, &value, (k.asc, k.dense), f)?
            }
            X::Window(w, rank) => self.window(w, *rank, f)?,
            _ => return refuse("an expression the plan does not run"),
        })
    }

    /// What the body of an iterator over `rows` reads of the frame around it.
    fn outer(&mut self, rows: Rows, f: impl FnOnce(&mut Self, &mut Needs)) -> Needs {
        self.needs(|r, n| {
            n.own_rows.insert(rows);
            f(r, n);
        })
    }

    /// The values `made` of each table of `t`, in the rows of `f`.
    fn told(&mut self, made: &Column, t: &Tables, f: &Rc<Frame>) -> Out<Column> {
        let failing;
        let made = match &t.err {
            None => made,
            Some(e) => {
                failing = made.clone().after(Some(e.clone()));
                &failing
            }
        };
        if t.count == 1 && f.n != 1 {
            return self.at(made, &Some(Arc::new(vec![0; f.n])));
        }
        self.at(made, &t.of)
    }

    fn counts(&self, t: &Tables) -> Vec<u32> {
        if t.count == 1 {
            return vec![row_number(t.rel.n)];
        }
        let mut k = vec![0u32; t.count];
        for i in 0..t.rel.n {
            if let Some(k) = k.get_mut(place(&t.cell, i)) {
                *k = k.saturating_add(1);
            }
        }
        k
    }

    /// `RANKX`: where `value` is among the values `c` of the rows of its table.
    fn rank_among(
        &mut self,
        t: &Tables,
        c: &Column,
        value: &Column,
        (asc, dense): (bool, bool),
        f: &Rc<Frame>,
    ) -> Out<Column> {
        // the table, its values, the value ranked; then what is no number, that value first
        let cells = |i: usize| if t.count == 1 { 0 } else { place(&t.cell, i) };
        let by_table = |e: Option<Errors>| e.and_then(|e| t.order.firsts(&e, t.count, cells));
        let rank = rankable();
        let (c, own) = c.clone().split();
        let (c, not) = self.applied(&[&c], &rank, t.rel.n)?.split();
        let (value, own_value) = value.clone().split();
        let (value, not_value) = self.applied(&[&value], &rank, f.n)?.split();
        let of_tables = |e: Option<Errors>| {
            let t = Tables { err: e, ..t.clone() };
            t.failing(f.n)
        };
        let err = either(t.failing(f.n), of_tables(by_table(own)));
        let err = either(either(err, own_value), not_value);
        let err = either(err, of_tables(by_table(not)));
        let keys = ranked_keys(&c, t.rel.n, &value, f.n);
        let nan = |c: &Column, i: usize| matches!(*c.get(i), V::Num(x) if x.is_nan());
        // (what is not a number is before nothing, and nothing before it)
        let apart = (0..t.rel.n).any(|i| nan(&c, i)) || (0..f.n).any(|i| nan(&value, i));
        let turned = |k: u64| if asc { k } else { !k };
        let mut order: Vec<(u32, u64)> = pool::table(t.rel.n, |i| {
            let cell = if t.count == 1 {
                0
            } else {
                row_number(place(&t.cell, i))
            };
            (cell, turned(keys.get(i).copied().unwrap_or(0)))
        });
        if apart {
            let mut rows = 0..t.rel.n;
            order.retain(|_| rows.next().is_some_and(|i| !nan(&c, i)));
        }
        self.step(t.rel.n.saturating_mul(4), t.rel.n.saturating_mul(16))?;
        pool::sort(&mut order);
        if dense {
            order.dedup();
        }
        let n = t.rel.n;
        Ok(built(f.n, |i| {
            if apart && nan(&value, i) {
                return Ok(V::Num(1.0));
            }
            let cell = if t.count == 1 {
                0
            } else {
                row_number(place(&t.of, i))
            };
            let k = turned(keys.get(n.saturating_add(i)).copied().unwrap_or(0));
            let from = order.partition_point(|x| x.0 < cell);
            let to = order.partition_point(|x| *x < (cell, k));
            Ok(V::Num(to.saturating_sub(from) as f64 + 1.0))
        })
        .after(err))
    }

    /// The places of the values of `c`, from the largest when `desc`.
    fn order(&mut self, c: &Column, n: usize, desc: bool, blank: BlankAt) -> Out<Vec<u64>> {
        self.step(n, n.saturating_mul(8))?;
        let Some(mut k) = places(c, n, self.known.lang, blank) else {
            return refuse("values without an order");
        };
        if desc {
            k.iter_mut().for_each(|k| *k = !*k);
        }
        Ok(k)
    }

    /// Numbers for the values of two columns, the same for those that `==` finds equal.
    fn equal_values(&mut self, a: &Column, n: usize, b: &Column, m: usize) -> Out<(Codes, Codes)> {
        let all = n.saturating_add(m);
        self.step(all, all.saturating_mul(8))?;
        let g = grouped::<_, std::hash::DefaultHasher>(all, |i| match i.checked_sub(n) {
            None => a.get(i).equal_key(),
            Some(i) => b.get(i).equal_key(),
        });
        let (p, q) = g.of.split_at(n.min(g.of.len()));
        Ok((Arc::new(p.to_vec()), Arc::new(q.to_vec())))
    }

    /// Numbers for the values of two columns, the same for those that are one to a grouping.
    fn same_numbers(&mut self, a: &Column, n: usize, b: &Column, m: usize) -> Out<(Codes, Codes)> {
        if let (Data::Coded(Dict::Model(x, ..), _), Data::Coded(Dict::Model(y, ..), _)) = (&a.data, &b.data)
            && x == y
        {
            // (the blanks of a file are one, whatever their code)
            let of = |c: &Column, n: usize| numbers(c, n, &self.known.keys).map(|(k, _)| k);
            if let (Some(a), Some(b)) = (of(a, n), of(b, m)) {
                return Ok((a, b));
            }
        }
        self.step(n.saturating_add(m), n.saturating_add(m).saturating_mul(8))?;
        let keys = self.keys();
        // (by value where both are held so: a text is read once, not in each row)
        if let (Data::Coded(x, xs), Data::Coded(y, ys)) = (&a.data, &b.data)
            && x.len().saturating_add(y.len()) < n.saturating_add(m)
        {
            let (of_x, of_y) = (x.by_code(), y.by_code());
            let g = numbered_together((&of_x, x.len()), (&of_y, y.len()), &keys);
            let (p, q) = g.of.split_at(x.len().min(g.of.len()));
            return Ok((Arc::new(gathered(p, xs)), Arc::new(gathered(q, ys))));
        }
        let g = numbered_together((a, n), (b, m), &keys);
        let (a, b) = g.of.split_at(n.min(g.of.len()));
        Ok((Arc::new(a.to_vec()), Arc::new(b.to_vec())))
    }
}

/// [`Run::joined`] by one number each, where no two rows on the right have the same; `None`: some have, or the
/// numbers are far apart.
fn by_place(left: &[u32], right: &[u32]) -> Option<(Vec<u32>, Vec<u32>)> {
    let most = right.iter().copied().max().unwrap_or(0) as usize;
    if most > left.len().saturating_add(right.len()).saturating_mul(4) {
        return None;
    }
    let mut places = vec![u32::MAX; most.saturating_add(1)];
    for (i, k) in right.iter().enumerate() {
        let slot = places.get_mut(*k as usize)?;
        if *slot != u32::MAX {
            return None;
        }
        *slot = row_number(i);
    }
    let place = |k: &u32| places.get(*k as usize).copied().filter(|p| *p != u32::MAX);
    let part = |t: usize| -> (Vec<u32>, Vec<u32>) {
        let from = t.saturating_mul(TASK);
        let rows = left.get(from..from.saturating_add(TASK).min(left.len()));
        let rows = (from..).zip(rows.unwrap_or(&[]));
        rows.filter_map(|(i, k)| Some((row_number(i), place(k)?))).unzip()
    };
    let parts = left.len().div_ceil(TASK);
    let made = pool::map(parts, part).unwrap_or_else(|| (0..parts).map(part).collect());
    let (a, b): (Vec<Vec<u32>>, Vec<Vec<u32>>) = made.into_iter().unzip();
    Some((pool::joined(a), pool::joined(b)))
}

/// The numbers of two columns one after the other, a blank as zero: doubles, or whole numbers a double may not
/// hold; `None`: some value is not a number, or is one of the other kind.
fn join_numbers(a: &Column, n: usize, b: &Column, m: usize) -> Option<Column> {
    fn joined<N: Copy + Default>(
        (mut x, blank): (Vec<N>, Option<Vec<bool>>),
        (mut y, more): (Vec<N>, Option<Vec<bool>>),
    ) -> Vec<N> {
        let zero = |x: &mut Vec<N>, blank: Option<Vec<bool>>| {
            let blank = blank.unwrap_or_default();
            let blanks = x.iter_mut().zip(blank).filter(|(_, b)| *b);
            blanks.for_each(|(x, _)| *x = N::default());
        };
        zero(&mut x, blank);
        zero(&mut y, more);
        x.append(&mut y);
        x
    }
    if let (Some(a), Some(b)) = (doubles(a, n), doubles(b, m)) {
        return Some(Column::of(Data::Nums(false, Arc::new(joined(a, b)), None)));
    }
    let x = joined(wholes(a, n)?, wholes(b, m)?);
    Some(Column::of(Data::Wholes(Arc::new(x), None)))
}

/// Keys that order the numbers of two columns, one after the other, as the evaluator ranks them: by their nearest
/// double, then whole numbers by themselves.
fn ranked_keys(a: &Column, n: usize, b: &Column, m: usize) -> Vec<u64> {
    let all = n.saturating_add(m);
    let key = |x: f64| {
        let bits = (x + 0.0).to_bits();
        if bits >> 63 == 1 { !bits } else { bits | 1 << 63 }
    };
    match join_numbers(a, n, b, m).map(|c| c.data) {
        Some(Data::Nums(_, x, _)) => pool::table(all, |i| key(x.get(i).copied().unwrap_or(0.0))),
        Some(Data::Wholes(x, _)) => pool::table(all, |i| x.get(i).copied().unwrap_or(0) as u64 ^ 1 << 63),
        // (whole numbers beside doubles as large: rare)
        _ => {
            let place = |i: usize| match i.checked_sub(n).map_or_else(|| a.get(i), |i| b.get(i)).as_ref() {
                V::Whole(n) => (key(whole::place(*n).0), whole::place(*n).1),
                V::Num(x) => (key(*x), whole::place_f64(*x).1),
                _ => (key(0.0), 0),
            };
            let mut order: Vec<((u64, i64), u32)> = pool::table(all, |i| (place(i), row_number(i)));
            pool::sort(&mut order);
            let mut keys = vec![0u64; all];
            let (mut at, mut last) = (0u64, None);
            for (p, i) in order {
                if last.is_some_and(|l| l != p) {
                    at = at.saturating_add(1);
                }
                last = Some(p);
                if let Some(k) = keys.get_mut(i as usize) {
                    *k = at;
                }
            }
            keys
        }
    }
}

/// `call` with an `ERROR` in the place of each variable that `failed`: its name, and the text it is told by.
fn failing_call(call: &Expr, failed: &[(String, String, Wrong)]) -> Expr {
    let mut call = call.clone();
    let Expr::Call { args, .. } = &mut call else {
        return call;
    };
    for a in args.iter_mut().flatten() {
        let Expr::Name { name, span, .. } = &*a else {
            continue;
        };
        if let Some((_, why, _)) = failed.iter().find(|(n, ..)| n == name) {
            let span = *span;
            let text = Expr::Str {
                value: why.clone(),
                span,
            };
            *a = Expr::Call {
                name: "ERROR".into(),
                name_span: span,
                args: vec![Some(text)],
                span,
            };
        }
    }
    call
}

impl Tables {
    /// The one table of `rel`, for every row.
    fn one(rel: Rel) -> Tables {
        Tables {
            rel,
            cell: None,
            count: 1,
            of: None,
            err: None,
            order: Order::Same,
        }
    }

    /// The rows of a frame of `n` whose table is an error.
    fn failing(&self, n: usize) -> Option<Errors> {
        let e = self.err.as_ref()?;
        if self.count == 1 {
            return e.get(0).map(|e| Errors::everywhere(Arc::clone(e), n));
        }
        match &self.of {
            None => e.clone().some(),
            Some(of) => e.at(of),
        }
    }

    /// The same tables for the rows of a frame of `n`, but where `before` has an error, met first: each different
    /// one is a table without a row.
    fn after(self, before: Option<Errors>, n: usize) -> Tables {
        let Some(e) = before else {
            return self;
        };
        if n == 1 && self.count == 1 {
            return Tables {
                err: either(Some(e), self.err),
                ..self
            };
        }
        let of = pool::table(n, |i| {
            let own = if self.count == 1 { 0 } else { place(&self.of, i) };
            match e.of.get(i).copied().unwrap_or(0) {
                0 => row_number(own),
                k => row_number(self.count).saturating_add(k.saturating_sub(1)),
            }
        });
        let count = self.count.saturating_add(e.list.len());
        let own = match &self.err {
            Some(own) => own.of.to_vec(),
            None => vec![0; self.count],
        };
        let own = Errors {
            of: Arc::new(own),
            list: self.err.map_or_else(Default::default, |e| e.list),
        };
        let mut ids = vec![0u32; self.count];
        ids.extend((1..=e.list.len()).map(row_number));
        let new = Errors {
            of: Arc::new(ids),
            list: e.list,
        };
        let cell = match self.cell {
            Some(c) if self.count > 1 => c,
            _ => Arc::new(vec![0; self.rel.n]),
        };
        Tables {
            rel: self.rel,
            cell: Some(cell),
            count,
            of: Some(Arc::new(of)),
            err: either(own.some(), Some(new)),
            order: self.order,
        }
    }
}

/// The place of each row in its part by the keys `order`: `RANK` (`Some(true)`: `DENSE`) or its number.
fn ranks(part: &[u32], order: &[Vec<u64>], n: usize, rank: Option<bool>) -> Vec<u32> {
    let key = |i: usize, k: usize| order.get(k).and_then(|o| o.get(i)).copied().unwrap_or(0);
    let of = |i: usize| part.get(i).copied().unwrap_or(0);
    let mut rows: Vec<(u32, u64, u32)> = pool::table(n, |i| (of(i), key(i, 0), row_number(i)));
    let same = |a: u32, b: u32| (0..order.len()).all(|k| key(a as usize, k) == key(b as usize, k));
    match order.len() {
        0 | 1 => pool::sort(&mut rows),
        2 => {
            let mut wide: Vec<(u32, u64, u64, u32)> =
                pool::table(n, |i| (of(i), key(i, 0), key(i, 1), row_number(i)));
            pool::sort(&mut wide);
            rows = wide.into_iter().map(|(p, k, _, r)| (p, k, r)).collect();
        }
        _ => {
            let rest = |r: u32| (1..order.len()).map(move |k| key(r as usize, k));
            rows.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)).then_with(|| rest(a.2).cmp(rest(b.2))));
        }
    }
    let mut out = vec![0u32; n];
    let (mut last, mut number, mut place) = (None, 0u32, 0u32);
    for (p, _, r) in rows {
        let ties = match last {
            Some((q, s)) if q == p => {
                number = number.saturating_add(1);
                rank.is_some() && same(s, r)
            }
            _ => {
                (number, place) = (1, 0);
                false
            }
        };
        if !ties {
            place = match rank {
                Some(true) => place.saturating_add(1),
                _ => number,
            };
        }
        last = Some((p, r));
        if let Some(slot) = out.get_mut(r as usize) {
            *slot = place;
        }
    }
    out
}

#[path = "preview_eval_batch_asread.rs"]
pub(super) mod asread;

#[path = "preview_eval_batch_bridge.rs"]
pub(super) mod bridge;

/// Whether a filter is on one of `cols`.
fn is_filtered(ctx: &Ctx, cols: &HashSet<ColId>) -> bool {
    let on = |c: &ColId| cols.contains(c);
    ctx.base.filters.iter().any(|f| f.cols.iter().any(on))
        || ctx.by.iter().any(|b| cols.iter().any(|c| b.on(*c)))
        || ctx.rowed.iter().any(|r| r.cols.iter().any(on))
        || ctx.when.iter().any(|w| on(&w.col))
        || ctx.among.iter().any(|a| a.cols.iter().any(on))
}

#[path = "preview_eval_batch_cells.rs"]
mod cells;

#[path = "preview_eval_batch_filters.rs"]
mod filters;

#[cfg(test)]
pub(super) use filters::way_hits;

#[path = "preview_eval_batch_dates.rs"]
mod dates;

#[path = "preview_eval_batch_early.rs"]
mod early;

#[path = "preview_eval_batch_expressions.rs"]
pub(super) mod expressions;
#[path = "preview_eval_batch_fold.rs"]
mod fold;
#[cfg(test)]
pub(super) use fold::{folded_hits, left_at};

#[path = "preview_eval_batch_group.rs"]
mod group;

#[path = "preview_eval_batch_items.rs"]
mod items;

#[path = "preview_eval_batch_kept.rs"]
pub(super) mod kept;

#[path = "preview_eval_batch_lists.rs"]
mod lists;

#[path = "preview_eval_batch_pages.rs"]
mod pages;

#[path = "preview_eval_batch_places.rs"]
mod places_of;

#[path = "preview_eval_batch_rows.rs"]
mod rows;

#[path = "preview_eval_batch_sets.rs"]
mod sets;

#[path = "preview_eval_batch_single.rs"]
mod single;
#[cfg(test)]
pub(super) use single::single_hits;

#[path = "preview_eval_batch_stream.rs"]
mod stream;

#[path = "preview_eval_batch_met.rs"]
mod met;

#[path = "preview_eval_batch_window.rs"]
mod window;

#[path = "preview_eval_batch_onepass.rs"]
pub(super) mod onepass;

#[path = "preview_eval_batch_order.rs"]
mod order;
#[path = "preview_eval_batch_tables.rs"]
mod tables;
