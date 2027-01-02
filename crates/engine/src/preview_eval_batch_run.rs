//! The operators of the plan by blocks (`docs/dev/engine.md`, "Planning, then running"): a scalar is computed for
//! every row of a
//! frame at once, a table for every row of one that asks, each different thing asked for being done once.
//!
//! Role: evaluate dax-expression row

use bicraft_env::seams::Seam;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::mem::take;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use bicraft_data::m::let_go;
use bicraft_dax::ast::Expr;
use bicraft_scan as scan;
use bicraft_scan::pool::{self, Looking as _};
use bicraft_vertipaq::system::TextStorage;

use super::super::once::inside;
use super::super::stack::{roomy_in, walk};
use super::super::storage::cells::CellItem;
use super::super::storage::{Lut, RelKey, rel_key};
use super::super::values::of_given;
use super::super::{
    Agg, ArgEff, Bounds, ColId, Combos, Engine, Env, FCtx, FKind, Fail, Filter, MAX_EXPR_DEPTH, NONE,
    Narrowed, RelOverride, Scope, TCol, Tab, TabId, V, currency, mean, strictly_equal, truth, whole,
};
use super::cols::{
    BlankAt, Codes, Column, Data, Dict, Errors, TASK, Wrong, all_whole, built, carried, chosen, combined,
    compared, computed, doubles, doubles_held, either, gathered, grouped, holds_nan, numbered_together,
    numbers, one_sided, places, small_amounts, wholes,
};
use super::func::{Kernel, Known, blank, catching, condition, joined, rankable};
use super::plan::windows::Pick;
use super::plan::{Bound, Calc, Keeps, Question, Rows, Same, Slot, T, X, compares};
use super::{Out, Stop, refuse};
use lists::Among;
use order::Order;
use rows::{Origin, Parts, Rowed};

/// Most rows a join makes.
const MAX_PAIRS: Seam = Seam::new("batch::run::MAX_PAIRS", 1 << 27).among(&[1 << 27]);
/// Most rows of an answer that are put in the order the evaluator gives them.
const IN_ORDER: Seam = Seam::new("batch::run::IN_ORDER", 1 << 12);
/// Most rows of a join whose cells can be dealt with a part at a time: some 400 MB with what is made of them.
const MOST_AT_ONCE: Seam = crate::preview::seam("batch::run::MOST_AT_ONCE", 1 << 24, 1 << 11);
/// Times that each row of a table is seen, on average, from which what is computed for it is computed once.
const SEEN: Seam = crate::preview::seam("batch::run::SEEN", 2, 1);
/// Most rows read again because the memory of the query holds the cells of a question in parts only, some seconds of
/// scans, or [`READS_AGAIN`] of the whole table. Hundreds of thousands of cells asked one by one would take hours to say
/// what one refusal does.
const MOST_READ_AGAIN: usize = crate::preview::limit(1 << 29, 1 << 23);
const READS_AGAIN: usize = 64;
/// Times that the rows of one side of a join are more than the other's from which they are looked for among these.
const FEW_AMONG: Seam = crate::preview::seam("batch::run::FEW_AMONG", 8, 2);
/// Rows that a table read again counts for, at least: a question about a short one takes as long to ask, whatever it reads, and levels
/// of measures that each ask those under them by halves again ask thousands of times more.
const LEAST_READ_AGAIN: usize = crate::preview::limit(1 << 14, 1 << 8);
/// Most times that a row alone is refused memory before what holds it is no longer asked again: each level of measures
/// nested in one another would ask all those under it again.
const ALONE_REFUSED: usize = 64;
/// Most rows that those of `f` see together: a row alone is in no smaller parts.
fn most_seen(f: &Frame) -> usize {
    if f.n > 1 {
        MOST_AT_ONCE.get()
    } else {
        MAX_PAIRS.get()
    }
}
/// Combinations of the values of a filter's columns that one number tells apart: past them the filter looks each row's up by its
/// values, and what it keeps is added up from a scan by its columns.
const NUMBERED: Seam = crate::preview::seam("batch::run::NUMBERED", usize::MAX >> 1, 1 << 9);
/// Rows of such a filter from which that is worth a scan.
const PAIRED: Seam = crate::preview::seam("batch::run::PAIRED", 1 << 10, 1);
/// Why a join is not made whole.
const TOO_MANY: &str = "more than 134217728 rows made by the query itself (CROSSJOIN, GENERATE, a join): \
                         filter its tables before they are put together";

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
#[derive(Default)]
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
    /// What a `CALCULATE` made of the frame it comes from, for what `ALLSELECTED` goes back to (`preview_eval_batch_back.rs`).
    after: Option<Rc<back::Applied>>,
    /// The cells of a `SUMMARIZECOLUMNS`, or a question asked under filters: `ALLSELECTED` goes back to `Engine::outer`, or to
    /// these filters where no visual is, whatever is around.
    root: bool,
    /// The maps to the frames it comes from, once made.
    maps: RefCell<Vec<(Rc<Frame>, Map)>>,
    /// One row whose filters are all common ones (`preview_eval_batch_single.rs`).
    single: bool,
    /// The moment ([`Run::moment`]) from which something is remembered for it; 0: nothing is.
    remembered: Cell<u64>,
}

impl Ctx {
    /// Whether some of its filters may hold the frame they are of.
    fn holds_frames(&self) -> bool {
        let Ctx {
            base: _,
            by,
            when,
            among,
            rowed,
            links,
            scope: _,
        } = self;
        !(by.is_empty() && when.is_empty() && among.is_empty() && rowed.is_empty() && links.is_empty())
    }
}

impl Drop for Frame {
    /// Lets go by turns of the frames around: each may be the last to hold the one it comes from, or the one its filters are of,
    /// thousands of times over. No part of the stack is taken for it, for a stopped question does it while it unwinds (G1195).
    fn drop(&mut self) {
        if self.up.is_some() || self.shown.is_some() || self.after.is_some() {
            let around = (self.up.take(), self.shown.take(), self.after.take());
            let_go((self.maps.take(), around));
        }
        // (the filters, where no other frame is under them; only now, for the ones around may be under the same: asked before
        // them, each left the filters to the other, and they went by calls, one frame in another, past the end of the stack)
        if let Some(ctx) = Rc::get_mut(&mut self.ctx).filter(|c| c.holds_frames()) {
            let Ctx {
                base: _,
                by,
                when,
                among,
                rowed,
                links,
                scope: _,
            } = ctx;
            let_go((take(by), take(when), take(among), take(rowed), take(links)));
        }
    }
}

impl Frame {
    /// The row in `to` of each row of `from`, which comes from it.
    fn map(from: &Rc<Frame>, to: &Rc<Frame>) -> Out<Map> {
        // (a calculation item applied within itself makes thousands of frames, one in another: gone up one by one, not by calls)
        let (mut at, mut between) = (from, Vec::new());
        let mut map = loop {
            if Rc::ptr_eq(at, to) {
                break None;
            }
            if let Some((_, m)) = at.maps.borrow().iter().find(|(f, _)| Rc::ptr_eq(f, to)) {
                break m.clone();
            }
            let Some((up, m)) = &at.up else {
                return refuse("a value of rows it does not come from");
            };
            between.push((at, m));
            at = up;
        };
        for (f, m) in between.into_iter().rev() {
            map = through(&map, m);
            f.maps.borrow_mut().push((Rc::clone(to), map.clone()));
        }
        Ok(map)
    }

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
            after: None,
            root: false,
            maps: RefCell::default(),
            single: false,
            remembered: Cell::new(0),
        })
    }

    /// Rows that `ALLSELECTED` goes back no further than.
    fn rooted(n: usize, up: Option<(Rc<Frame>, Map)>, ctx: Rc<Ctx>) -> Rc<Frame> {
        let mut made = Frame::showing(n, up, ctx, None);
        if let Some(f) = Rc::get_mut(&mut made) {
            f.root = true;
        }
        made
    }

    /// `made`, which a `CALCULATE` made by `after`.
    fn after(mut made: Rc<Frame>, after: Option<back::Applied>) -> Rc<Frame> {
        if let Some(f) = Rc::get_mut(&mut made) {
            f.after = after.map(Rc::new);
        }
        made
    }

    /// A row of `up`, under the filters `ctx`, common ones.
    fn single(up: (Rc<Frame>, Map), ctx: Ctx) -> Rc<Frame> {
        Rc::new(Frame {
            n: 1,
            up: Some(up),
            ctx: Rc::new(ctx),
            shown: None,
            after: None,
            root: false,
            maps: RefCell::default(),
            single: true,
            remembered: Cell::new(0),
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
    pub(super) model: Option<(TabId, Map)>,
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
    /// Not made yet.
    Later(Rc<Frame>, Rc<T>, Rc<Defined>),
}

/// What the evaluator holds where a variable is defined, which may be another thing where it is read.
struct Defined {
    /// Whether the blank rows that roles hide are there (`Engine::show_hidden_blank`).
    hidden: bool,
    /// The filters `ALLSELECTED` goes back to (`Engine::outer`), in a question that reads them.
    outer: Option<FCtx>,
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
    /// It goes back to the filters around the iterator it is in ([`Run::back_apart`]). `drawn`: or it is another value at each call,
    /// that nothing less than the rows tells.
    shown: bool,
    drawn: bool,
    /// The columns whose filters it may take away beneath it, all of them and more; `loose`: which is not known, or it asks what is
    /// filtered.
    freed: HashSet<ColId>,
    loose: bool,
    /// It asks which filters there are, or by what the cells are told: one answer for the rows of a frame, another for those
    /// of another level.
    framed: bool,
    /// Whether it asks what is filtered: those of the cell too, which no value it reads tells.
    filtered: bool,
    /// What it defines itself.
    own_rows: HashSet<Rows>,
    own_slots: HashSet<Slot>,
}

/// The filters that a table is, under relationships turned on.
type Filtering = (Rc<(T, Vec<TCol>)>, RelKey, Vec<Filter>);

pub(super) struct Run<'r, 'c, 'a> {
    pub(super) eng: &'r mut Engine<'c, 'a>,
    known: Known,
    env: Env,
    /// The frame of the question itself, and the filters that are one for all of it, under the relationships turned on.
    top: Rc<Frame>,
    filters: Vec<Filtering>,
    rows: Vec<Option<(Rc<Frame>, Rel)>>,
    slots: Vec<Option<Held>>,
    /// From when each slot is of its frame, and from when it is made ([`Run::moment`]).
    since: Vec<(u64, u64)>,
    /// How many things were remembered or defined so far: what is there before something is told by it alone, whatever
    /// there is ([`Run::holding`]).
    moment: u64,
    /// Table variables as a filter reads them where roles hide a blank member ([`Run::listed_in_a_filter`]).
    filled: Vec<(Slot, Rc<Frame>, Tables)>,
    /// The columns of the model read, and their codes by row.
    dicts: HashMap<ColId, Dict>,
    /// Those whose values were decoded, each with what it takes until the end of the question ([`Run::step`]).
    decoded: HashMap<ColId, super::super::mem::Charge>,
    codes: HashMap<ColId, Arc<Vec<u32>>>,
    moved: Vec<(Codes, Codes, Codes)>,
    /// The codes of columns in a few rows, read there alone.
    few: Vec<(ColId, Codes, Codes)>,
    /// The values of columns of a file that nobody read whole, in the rows of a table a list shows, with these rows.
    shown: Vec<(ColId, Codes, Column)>,
    held: Vec<super::super::mem::Charge>,
    /// What was made for a frame, for whoever asks the same of it again: aggregations, the values of columns, and
    /// the frames whose row contexts became filters.
    aggs: Vec<(Rc<Frame>, Agg, ColId, Column)>,
    lists: Vec<(Rc<Frame>, ColId, bool, Tables)>,
    turned: Vec<(Rc<Frame>, Vec<Rows>, Rc<Frame>)>,
    /// The combinations the store listed, and the codes of their columns: whoever groups by these very codes has
    /// their groups already.
    listed: Vec<Combined>,
    /// The cells of a grouping that are listed now, where not all of them are (`preview_eval_batch_ranges.rs`).
    part: Option<ranges::Part>,
    /// A list of cells may be cut in ranges: its values are not asked for half of the cells after the other.
    in_ranges: bool,
    /// The iterators whose values are whole numbers by their expression.
    whole: HashSet<Rows>,
    /// The iterators over a table's rows that the store may be asked for whole, and the conditions on them.
    asked: HashMap<Rows, Rc<Expr>>,
    /// Relationships may be turned on or off: which tables a row leads to is not one thing for the whole question.
    turns: bool,
    /// The value of each iterator over the rows of a group, by where its expression is, in the frame of the groups.
    folded: Vec<(usize, Rc<Frame>, Column)>,
    /// What a column that rows lead to is, in the rows of a frame that are its values.
    led_to: Option<(Rc<Frame>, ColId, Column)>,
    /// What leaves out cells of the grouping that is about to be made, as their values are.
    sieve: Option<plain::Sieve>,
    /// Whether the place of a row among those that tie is seen: a list is then in the order the store gives it.
    in_turn: bool,
    /// The columns summed, and whether their sums are exact however they are added.
    summed: Vec<(ColId, bool)>,
    orders: Vec<(ColId, lists::Order)>,
    /// The measures and calculation items of a model that has calculation groups, and those being evaluated.
    items: Rc<Vec<super::plan::Referred>>,
    /// The columns of the tables iterated, and whether an expression of a calculation item may go back to them.
    iterated: Vec<(Rows, super::plan::Shape)>,
    items_shown: bool,
    /// The filters that `ALLSELECTED` goes back to in the last frames asked.
    backs: Vec<(Rc<Frame>, Rc<Ctx>)>,
    /// Frames whose cells are each a row of the filters across a bridge, without these ([`Run::met_by_cells`]); `None`: they are not.
    met: Vec<(Rc<Frame>, Option<Rc<Frame>>)>,
    /// The filters that the rows iterated last are, for a row alone.
    gone_through: Vec<back::GoneThrough>,
    inside: Vec<(usize, super::plan::Which)>,
    origins: usize,
    /// For a table without a key, the rows that are the same as each: which class, and the rows of each class.
    classes: HashMap<TabId, (Arc<Vec<u32>>, Rc<Lists>)>,
    measures: Vec<(Rc<Frame>, usize, Column)>,
    /// Those that the measures deep in others gave, by what their frame holds: the same filters come back by many paths.
    deep: HashMap<Deep, Column>,
    /// The bytes of these, and in how many rows they are together.
    deep_bytes: usize,
    deep_rows: usize,
    /// The filters that `ALLSELECTED` goes back to, each a number, and that of each row of the last frames it was asked in.
    back_numbers: HashMap<(Vec<u64>, RelKey), u32>,
    back_at: Vec<(Rc<Frame>, Codes)>,
    named: Vec<NamedBefore>,
    /// Most pairs of a row and a cell that may be made now: fewer where the cells can be taken a part at a time.
    most: usize,
    /// The tables of the variables as they are written, with the frame each is defined in.
    written: Vec<Option<(Rc<Frame>, Rc<T>)>>,
    /// A row alone was refused: no other way is left to try.
    stuck: bool,
    /// The rows read again so far by halves for want of memory ([`MOST_READ_AGAIN`]).
    read_again: usize,
    /// Whether something around goes by parts of the groups for want of memory (`preview_eval_batch_regions.rs`, or ranges of its
    /// first cells): none beneath goes by regions, and the cells are not halved.
    in_regions: bool,
    /// Whether they are after all, for parts of the groups take no less room.
    halves_beneath: bool,
    /// Whether the cells asked for are some of those of a question: a part of its groups, or half of its cells.
    in_part: bool,
    /// The values of the columns of the next grouping made that it is asked for alone.
    within: regions::Region,
    /// How many times a row alone was refused memory ([`ALONE_REFUSED`]).
    alone_refused: usize,
    /// The tables that filter the rows asked one by one, made for all of them (`preview_eval_batch_single.rs`).
    given: Vec<single::Given>,
    /// What the cells being made are of a grouping's: the filters that list them (`preview_eval_batch_leading.rs`).
    some: Vec<Filter>,
    /// While the levels of a grouping are made one after the other: what the finer ones gave (`preview_eval_batch_finer.rs`).
    finer: Option<finer::Finer>,
    /// The rows whose own filters say more than their columns, while what an expression reads is looked for.
    goes_within: Option<finer::Within>,
    /// What the aggregation made last added up in each cell, before it was rounded, where levels are to come.
    partial: Option<finer::Partial>,
    /// The body of the iterator over these rows in each row of its table, while the question is halved.
    in_rows: Option<(Rows, Column)>,
    /// The iterator whose rows are not added in a pass by their own values, while the question is halved.
    no_pass: Option<Rows>,
    /// Whether half of a question is being asked.
    halved: bool,
}

/// The value of a measure in the rows of a frame, the row contexts around it being filters.
struct NamedBefore {
    at: Rc<Frame>,
    name: Rc<str>,
    rows: Vec<Rows>,
    made: Column,
}

/// What there is before something that lets go of what it makes.
struct Holding {
    reserved: usize,
    read: HashSet<ColId>,
    /// What was remembered for a frame, and the variables that had a value: those of this moment and before. (One is taken for
    /// each expression inside of another: a copy of them all would cost the square of how deep measures are nested.)
    moment: u64,
    /// The combinations listed, and the tables whose equal rows are numbered.
    listed: HashSet<*const Combos>,
    classes: HashSet<TabId>,
    /// The rows that some columns were read in alone.
    few: HashSet<*const Vec<u32>>,
    /// How many variables were filled as a filter reads them, and the bytes of the values of deep measures.
    filled: usize,
    deep: usize,
}

impl Held {
    /// The frame it is made for, and whether it is made.
    fn made_for(&self) -> (*const Frame, bool) {
        match self {
            Held::Column(f, _) | Held::Tables(f, _) => (Rc::as_ptr(f), true),
            Held::Later(f, ..) => (Rc::as_ptr(f), false),
        }
    }

    /// The bytes of its values, but for the texts.
    fn bytes(&self) -> usize {
        match self {
            Held::Column(_, c) => c.bytes(),
            Held::Tables(_, t) => t.bytes(),
            Held::Later(..) => 0,
        }
    }
}

impl Tables {
    /// The bytes of its rows, but for the texts.
    fn bytes(&self) -> usize {
        let codes = |m: &Map| m.as_ref().map_or(0, |m| m.len().saturating_mul(4));
        let rel = self
            .rel
            .cols
            .iter()
            .fold(0usize, |s, c| s.saturating_add(c.bytes()));
        rel.saturating_add(self.rel.model.as_ref().map_or(0, |(_, m)| codes(m)))
            .saturating_add(codes(&self.cell))
            .saturating_add(codes(&self.of))
    }
}

/// Combinations of codes of some columns, as the store lists them, and column by column.
struct Combined {
    cols: Vec<ColId>,
    codes: Vec<Arc<Vec<u32>>>,
    combos: Rc<Combos>,
}

/// Most things remembered of each kind.
const REMEMBERED: Seam = Seam::new("batch::run::REMEMBERED", 32);
/// In how many rows together what the deep measures gave is still held once the rows of a part are done with.
const DEEP_LEFT: Seam = Seam::new("batch::run::DEEP_LEFT", 1 << 16);

/// A measure, and all that its values in a frame depend on: the filters common to its rows, and the codes each has in the
/// columns that tell them apart.
#[derive(PartialEq, Eq, Hash)]
struct Deep {
    /// Its place among those referred to: it is written once for the rows of an iterator, once for the others.
    at: usize,
    of: super::super::shared::Met,
    rows: usize,
    by: Vec<(ColId, RowsOf)>,
    /// What `ALLSELECTED` goes back to in each row, where it is read among filters of rows or groups ([`Run::back_numbers`]).
    back: Option<RowsOf>,
}

/// A number for each row, hashed by one pass over them.
#[derive(PartialEq, Eq)]
struct RowsOf(Arc<Vec<u32>>);

impl std::hash::Hash for RowsOf {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        const ODD: u64 = 0x9E37_79B9_7F4A_7C15;
        let of = |h: u64, x: &u32| (h.rotate_left(5) ^ u64::from(*x)).wrapping_mul(ODD);
        state.write_u64(self.0.iter().fold(ODD, of));
    }
}

/// Keeps `what`, in the place of the oldest when they are many.
fn remember<R>(of: &mut Vec<R>, what: R) {
    if of.len() >= REMEMBERED.get() {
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

/// Bytes of the key that a text is sorted by, and where it is: what most take.
const TEXT_KEY: usize = 64;
/// Bytes of a text written out for a row of its own, from where it is to the list of them all.
const TEXT_ROW: usize = 256;

#[cfg(test)]
thread_local! {
    /// The bytes of decoded values that questions of this thread reserved.
    pub(super) static DECODED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The things noted one by one of what was held ([`Run::holding`]) on this thread.
    pub(super) static NOTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Bytes of a set such as `_of` that has room for `n` values: its places are a power of two, an eighth of them free at least, each
/// with a byte that tells what is there.
fn set_bytes<T>(_of: &HashSet<T>, n: usize) -> usize {
    let places = n.saturating_mul(8).div_ceil(7).checked_next_power_of_two();
    places
        .unwrap_or(usize::MAX)
        .saturating_mul(size_of::<T>().saturating_add(1))
}

/// `bytes`, or none where they are less than a table is counted from: a query of a very small cap is answered in parts,
/// which what puts them together does not refuse.
fn worth_counting(bytes: usize) -> usize {
    if bytes < super::super::mem::MIN_HELD {
        0
    } else {
        bytes
    }
}

/// The most values of two dictionaries that are compared one by one.
const COMPARED: usize = 1 << 16;

/// Whether a code is the same value in `a` and in `b`, to the last bit.
fn one_dictionary(a: &Dict, b: &Dict) -> bool {
    match (a, b) {
        (Dict::Model(a, x, _), Dict::Model(b, y, _)) => a == b && Arc::ptr_eq(x, y),
        (Dict::Own(x, n, texts), Dict::Own(y, m, others)) => {
            let same = |i: usize| match (&*x.get(i), &*y.get(i)) {
                (V::Num(a), V::Num(b)) | (V::Date(a), V::Date(b)) => a.to_bits() == b.to_bits(),
                (a, b) => a == b,
            };
            n == m && texts == others && (Arc::ptr_eq(x, y) || *n <= COMPARED && (0..*n).all(same))
        }
        _ => false,
    }
}

/// Whether both hold codes of the same few values, and no error.
fn of_one_dictionary(first: &Column, second: &Column) -> bool {
    match (&first.data, &second.data) {
        (Data::Coded(a, _), Data::Coded(b, _)) => {
            first.err.is_none() && second.err.is_none() && one_dictionary(a, b)
        }
        _ => false,
    }
}

/// Rows that a text is to have, on average, for the halves of a column to be joined by the numbers of their texts.
const ROWS_OF_A_TEXT: usize = 4;

/// New texts between two looks at the memory while halves are joined.
const HALVES_LOOKED_AT: usize = if cfg!(test) { 2 } else { 1 << 16 };

/// Bytes that a text takes in the list and in the map of [`texts_of_halves`] when both grow: its place there, twice.
const TEXT_KEPT_TWICE: usize = 128;

/// The different texts of `first`, for the first half of `n` rows, and of `second`, for the others, to the last letter, and the
/// number of each row's; `None`: some row has no text nor a blank, or too few rows share one. `fits` is asked for what they
/// take as they grow.
fn texts_of_halves(
    first: &Column,
    second: &Column,
    n: usize,
    fits: &dyn Fn(usize) -> Out<()>,
) -> Out<Option<(Vec<V>, Vec<u32>)>> {
    let most = n / ROWS_OF_A_TEXT;
    // (the texts an expression made are each some row's)
    let too_many = |of: &Column| match &of.data {
        Data::Coded(Dict::Own(v, ..), _) => matches!(&v.data, Data::Texts(texts) if texts.len() > most),
        _ => false,
    };
    if first.err.is_some() || second.err.is_some() || too_many(first) || too_many(second) {
        return Ok(None);
    }
    let half = n / 2;
    let mut texts: Vec<V> = Vec::new();
    let mut codes: Vec<u32> = Vec::with_capacity(n);
    let mut known: HashMap<Option<String>, u32> = HashMap::new();
    for (of, rows) in [(first, half), (second, n.saturating_sub(half))] {
        // (a code of a dictionary is looked up once)
        let own = match &of.data {
            Data::Coded(_, codes) => Some(codes),
            _ => None,
        };
        let mut met: HashMap<u32, u32> = HashMap::new();
        for i in (0..rows).looking() {
            let code = own.map(|c| c.get(i).copied().unwrap_or(0));
            if let Some(k) = code.and_then(|c| met.get(&c)) {
                codes.push(*k);
                continue;
            }
            let text = match &*of.get(i) {
                V::Blank => None,
                V::Text(t) => Some(t.clone()),
                _ => return Ok(None),
            };
            let k = match known.get(&text) {
                Some(k) => *k,
                None if texts.len() >= most => return Ok(None),
                None => {
                    if texts.len() % HALVES_LOOKED_AT == HALVES_LOOKED_AT - 1 {
                        fits(texts.len().saturating_mul(TEXT_KEPT_TWICE))?;
                    }
                    let Ok(k) = u32::try_from(texts.len()) else {
                        return Ok(None);
                    };
                    texts.push(text.clone().map_or(V::Blank, V::Text));
                    known.insert(text, k);
                    k
                }
            };
            if let Some(c) = code {
                met.insert(c, k);
            }
            codes.push(k);
        }
    }
    Ok(Some((texts, codes)))
}

/// The values `first` of the first half of `n` rows, then `second` of the others.
fn one_then_other(first: &Column, second: &Column, n: usize) -> Column {
    let half = n / 2;
    // (codes of the same few values stay codes: a value for each row takes twice their room, and what reads it more)
    if let (Data::Coded(a, x), Data::Coded(_, y)) = (&first.data, &second.data)
        && of_one_dictionary(first, second)
    {
        let code = |i: usize| match i.checked_sub(half) {
            None => x.get(i).copied().unwrap_or(0),
            Some(i) => y.get(i).copied().unwrap_or(0),
        };
        return Column::of(Data::Coded(a.clone(), Arc::new(pool::table(n, code))));
    }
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
pub(super) fn changes_relationships(e: &Expr) -> bool {
    matches!(e, Expr::Call { name, .. }
        if name.eq_ignore_ascii_case("USERELATIONSHIP") || name.eq_ignore_ascii_case("CROSSFILTER"))
}

/// The rows of each of `count` cells, one list after the other, and where each begins.
fn lists(cell: &Map, n: usize, count: usize) -> (Vec<u32>, Vec<u32>) {
    if count == 1 {
        return (vec![0, row_number(n)], pool::table(n, row_number));
    }
    if let Some(made) = standing::lists_at_once(cell, n, count) {
        return made;
    }
    let mut from = vec![0u32; count.saturating_add(1)];
    for i in (0..n).looking() {
        let c = place(cell, i);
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
    for i in (0..n).looking() {
        let c = place(cell, i);
        if let Some(k) = next.get_mut(c) {
            if let Some(slot) = rows.get_mut(*k as usize) {
                *slot = row_number(i);
            }
            *k = k.saturating_add(1);
        }
    }
    (from, rows)
}

/// The rows of the one cell `which`, of `count`.
fn rows_of(cell: &Map, n: usize, count: usize, which: usize) -> Vec<u32> {
    if count == 1 {
        return pool::table(n, row_number);
    }
    let there = (0..n).looking().filter(|i| place(cell, *i) == which);
    there.map(row_number).collect()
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
        (slots, whole, asked, turns): super::plan::Numbered,
        items: Rc<Vec<super::plan::Referred>>,
        (iterated, items_shown): (Vec<(Rows, super::plan::Shape)>, bool),
    ) -> Self {
        Run {
            eng,
            known,
            env,
            rows: vec![None; slots],
            slots: vec![None; slots],
            since: vec![(0, 0); slots],
            moment: 0,
            filled: Vec::new(),
            dicts: HashMap::new(),
            decoded: HashMap::new(),
            codes: HashMap::new(),
            moved: Vec::new(),
            few: Vec::new(),
            shown: Vec::new(),
            held: Vec::new(),
            aggs: Vec::new(),
            lists: Vec::new(),
            turned: Vec::new(),
            listed: Vec::new(),
            part: None,
            in_ranges: false,
            whole,
            asked,
            turns,
            folded: Vec::new(),
            led_to: None,
            sieve: None,
            in_turn: false,
            summed: Vec::new(),
            orders: Vec::new(),
            items,
            iterated,
            items_shown,
            backs: Vec::new(),
            met: Vec::new(),
            gone_through: Vec::new(),
            inside: Vec::new(),
            origins: 0,
            classes: HashMap::new(),
            measures: Vec::new(),
            deep: HashMap::new(),
            deep_bytes: 0,
            deep_rows: 0,
            back_numbers: HashMap::new(),
            back_at: Vec::new(),
            named: Vec::new(),
            most: MAX_PAIRS.get(),
            written: vec![None; slots],
            stuck: false,
            read_again: 0,
            in_regions: false,
            halves_beneath: false,
            in_part: false,
            within: Vec::new(),
            alone_refused: 0,
            given: Vec::new(),
            finer: None,
            goes_within: None,
            partial: None,
            in_rows: None,
            no_pass: None,
            halved: false,
            top: Self::outermost(),
            filters: Vec::new(),
            some: Vec::new(),
        }
    }

    /// The frame of a query: one row, no filter.
    pub(super) fn top(&self) -> Rc<Frame> {
        Rc::clone(&self.top)
    }

    fn outermost() -> Rc<Frame> {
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
            Bound::T(t) if waits || self.never_fails(&t, 0) => {
                (Held::Later(Rc::clone(f), t, self.defined()), None)
            }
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
        self.moment = self.moment.saturating_add(1);
        let now = self.moment;
        if let (Some(s), Some((from, made))) = (self.slots.get_mut(slot), self.since.get_mut(slot)) {
            let (at, is_made) = held.made_for();
            let (same, was_made) = match s.as_ref().map(Held::made_for) {
                Some((was, was_made)) => (was == at, was_made),
                None => (false, false),
            };
            if !same {
                *from = now;
            }
            if !same || (is_made && !was_made) {
                *made = now;
            }
            *s = Some(held);
        }
    }

    /// Something is remembered for `f` from now on.
    fn remembers(&mut self, f: &Frame) {
        self.moment = self.moment.saturating_add(1);
        if f.remembered.get() == 0 {
            f.remembered.set(self.moment);
        }
    }

    /// Notes how the table of a slot is written.
    fn write(&mut self, slot: Slot, f: &Rc<Frame>, t: &Rc<T>) {
        if let Some(s) = self.written.get_mut(slot) {
            *s = Some((Rc::clone(f), Rc::clone(t)));
        }
    }

    /// Notes that a question is asked where `fc` turns relationships on or off, when it does.
    pub(super) fn under_relationships(&mut self, fc: &FCtx) {
        self.turns |= !fc.rels.is_empty();
    }

    /// The frame of a question asked under the filters `fc`.
    pub(super) fn under_filters(&self, fc: &FCtx) -> Rc<Frame> {
        if fc.filters.is_empty() && fc.rels.is_empty() && fc.applied.is_empty() {
            return self.top();
        }
        let ctx = Ctx {
            base: FCtx {
                back: None,
                ..fc.child()
            },
            ..self.top.ctx.child()
        };
        Frame::rooted(1, Some((self.top(), None)), Rc::new(ctx))
    }

    pub(super) fn column_of(&mut self, x: &X, f: &Rc<Frame>) -> Out<Column> {
        self.scalar(x, f)
    }

    /// The value of `x` in a frame of one row.
    pub(super) fn value(&mut self, x: &X, f: &Rc<Frame>) -> Out<Result<V, Wrong>> {
        Ok(self.scalar(x, f)?.read(0).map(std::borrow::Cow::into_owned))
    }

    /// The rows of the table `t` of a frame of one row, their columns read; or the error it is.
    pub(super) fn answer(&mut self, t: &T, f: &Rc<Frame>) -> Out<Result<Rel, Wrong>> {
        let t = self.table(t, f)?;
        if let Some(e) = t.err.as_ref().and_then(|e| e.get(0)) {
            return Ok(Err(Arc::clone(e)));
        }
        // (DAX promises no order without `ORDER BY`, but a short answer comes in the evaluator's: the first ones first)
        let n = t.rel.n;
        let picked = match &t.order {
            Order::Same => None,
            _ if n > IN_ORDER.get() => None,
            order => {
                let mut rows: Vec<u32> = (0..n).map(row_number).collect();
                order.sort(&mut rows);
                Some(Arc::new(rows))
            }
        };
        let rel = self.rel_at(&t.rel, &picked)?;
        let width = self.width(&rel);
        let cols = (0..width)
            .map(|i| self.rel_column(&rel, i))
            .collect::<Out<Vec<_>>>()?;
        Ok(Ok(Rel { n, cols, model: None }))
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
        if self.eng.mem.on() && self.decoded.len() < self.dicts.len() {
            self.count_decoded()?;
        }
        let held = self
            .eng
            .charge_bytes(&move || format!("a step over {n} rows"), bytes)?;
        self.held.push(held);
        Ok(())
    }

    /// Reserves the values that were decoded since the last step: whoever reads one of a column has them all made, and they stay.
    fn count_decoded(&mut self) -> Out<()> {
        for (c, d) in &self.dicts {
            if let std::collections::hash_map::Entry::Vacant(e) = self.decoded.entry(*c)
                && let Some(bytes) = d.decoded_bytes()
            {
                let what = || format!("the {} values of a column", d.len());
                #[cfg(test)]
                DECODED.with(|n| n.set(n.get().saturating_add(bytes)));
                e.insert(self.eng.charge_bytes(&what, worth_counting(bytes))?);
            }
        }
        Ok(())
    }

    /// Refuses `bytes` more than there really is memory for ([`bicraft_mem::fits_in_fact`]): for what grows beside what is not counted.
    pub(super) fn fits_in_fact(&self, bytes: usize) -> Out<()> {
        bicraft_mem::fits_in_fact(bytes).map_err(|e| {
            let why = format!("{}: {e}", super::super::MORE_MEMORY);
            Stop::Failed(Fail::Miss(super::super::super::store::Miss::Error(why)))
        })
    }

    /// Reserves `bytes` for `what` while it is made ([`counted`]).
    pub(super) fn meanwhile(
        &mut self,
        what: &dyn Fn() -> String,
        bytes: usize,
    ) -> Out<super::super::mem::Charge> {
        Ok(self.eng.charge_bytes(what, worth_counting(bytes))?)
    }

    /// [`combined`], what it takes meanwhile reserved.
    pub(super) fn combined(
        &mut self,
        n: usize,
        parts: &[(Arc<Vec<u32>>, usize)],
    ) -> Out<super::cols::Groups> {
        let bytes = super::cols::combined_bytes(n, parts);
        let _meanwhile = self.meanwhile(&move || format!("the groups of {n} rows"), bytes)?;
        Ok(combined(n, parts))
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
            run.eng.forget_results_for_room();
            Ok(made)
        };
        let first = one(self, 0, half)?;
        Ok([first, one(self, half, f.n)?])
    }

    /// [`Run::halves`] for want of room (`no_room`): each scans for its own cells alone. Of a join of too many rows they read the
    /// same scan.
    fn halves_for_room<R>(
        &mut self,
        f: &Rc<Frame>,
        no_room: bool,
        make: impl FnMut(&mut Self, &Rc<Frame>) -> Out<R>,
    ) -> Out<[R; 2]> {
        let was = self.in_part;
        self.in_part |= no_room;
        let made = self.halves(f, make);
        self.in_part = was;
        made
    }

    /// Whether what has no room is asked next for fewer groups, by what goes around: it is refused as it is, not made some slower way.
    fn smaller_parts_next(&self) -> bool {
        self.in_regions && !self.halves_beneath
    }

    /// Whether `x`, which the memory of the query does not hold for some cells, may be asked for half of them after the
    /// other: until the tables it reads were read again too many times.
    fn may_halve(&mut self, x: &X) -> bool {
        if self.in_ranges || self.smaller_parts_next() {
            return false;
        }
        let tabs = self.needs(|r, n| r.needs_x(x, &HashSet::new(), n)).tabs;
        let rows = tabs.into_iter().filter_map(|t| self.eng.rows(t).ok()).max();
        self.may_read_again(rows.unwrap_or(0), 2)
    }

    /// Whether a table of `rows` rows may be read `times` more for want of memory.
    fn may_read_again(&mut self, rows: usize, times: usize) -> bool {
        let more = rows.max(LEAST_READ_AGAIN).saturating_mul(times);
        self.read_again = self.read_again.saturating_add(more);
        #[cfg(test)]
        super::READ_AGAIN.with(|n| n.set(n.get().saturating_add(more)));
        self.read_again <= MOST_READ_AGAIN.max(rows.saturating_mul(READS_AGAIN))
    }

    /// The values `first` of the first half of `n` rows, then `second` of the others, which take room of their own: a number for each
    /// row, and each different text once, where they are texts that several rows have.
    fn halves_joined(&mut self, [first, second]: [Column; 2], n: usize) -> Out<Column> {
        if of_one_dictionary(&first, &second) {
            self.step(n, worth_counting(n.saturating_mul(4)))?;
            return Ok(one_then_other(&first, &second, n));
        }
        if first.may_hold_texts() || second.may_hold_texts() {
            let fits = |bytes: usize| self.fits_in_fact(bytes);
            if let Some((texts, codes)) = texts_of_halves(&first, &second, n, &fits)? {
                let bytes = texts.len().saturating_mul(TEXT_ROW);
                self.step(n, worth_counting(bytes.saturating_add(n.saturating_mul(4))))?;
                let len = texts.len();
                let texts = Column::of(Data::Vals(Arc::new(texts)));
                return Ok(Column::of(Data::Coded(
                    Dict::Own(Arc::new(texts), len, false),
                    Arc::new(codes),
                )));
            }
            self.step(n, worth_counting(n.saturating_mul(TEXT_ROW)))?;
        } else {
            self.step(n, worth_counting(n.saturating_mul(9)))?;
        }
        Ok(one_then_other(&first, &second, n))
    }

    /// What is reserved, which columns are read and what is remembered so far, for [`Run::let_go`].
    fn holding(&self) -> Holding {
        #[cfg(test)]
        NOTED.with(|n| {
            let each = [
                self.codes.len(),
                self.listed.len(),
                self.classes.len(),
                self.few.len(),
                self.shown.len(),
            ];
            n.set(n.get() + each.iter().sum::<usize>());
        });
        Holding {
            reserved: self.held.len(),
            read: self.codes.keys().copied().collect(),
            moment: self.moment,
            listed: self.listed.iter().map(|l| Rc::as_ptr(&l.combos)).collect(),
            classes: self.classes.keys().copied().collect(),
            few: (self.few.iter().map(|(_, r, _)| r))
                .chain(self.shown.iter().map(|(_, r, _)| r))
                .map(Arc::as_ptr)
                .collect(),
            filled: self.filled.len(),
            deep: self.deep_bytes,
        }
    }

    /// Lets go of what was made since `before`, but the columns of the model that were read, the numbers of the rows of a table and
    /// the variables defined before: what is left of these is reserved as it is, with nothing else.
    fn let_go(&mut self, before: Holding) -> Out<()> {
        self.moved.clear();
        let since = |f: &Frame| f.remembered.get() > before.moment;
        let there = |f: &Rc<Frame>| !since(f);
        let frames = (self.aggs.iter().map(|(f, ..)| f))
            .chain(self.lists.iter().map(|(f, ..)| f))
            .chain(self.turned.iter().map(|(f, ..)| f))
            .chain(self.measures.iter().map(|(f, ..)| f))
            .chain(self.named.iter().map(|m| &m.at))
            .chain(self.back_at.iter().map(|(f, _)| f));
        let gone: Vec<Rc<Frame>> = frames.filter(|f| since(f)).map(Rc::clone).collect();
        self.aggs.retain(|(f, ..)| there(f));
        self.lists.retain(|(f, ..)| there(f));
        self.turned.retain(|(f, ..)| there(f));
        self.measures.retain(|(f, ..)| there(f));
        self.named.retain(|m| there(&m.at));
        gone.iter().for_each(|f| f.remembered.set(0));
        self.listed
            .retain(|l| before.listed.contains(&Rc::as_ptr(&l.combos)));
        self.few.retain(|(_, r, _)| before.few.contains(&Arc::as_ptr(r)));
        self.shown
            .retain(|(_, r, _)| before.few.contains(&Arc::as_ptr(r)));
        self.back_at.retain(|(f, _)| there(f));
        // (what deep measures gave in many rows is made again)
        if self.deep_rows > DEEP_LEFT.get() {
            self.deep.clear();
            self.deep_rows = 0;
            self.deep_bytes = 0;
        }
        let filled = self.filled.iter().skip(before.filled);
        let mut bytes = filled.fold(self.deep_bytes.saturating_sub(before.deep), |s, (.., t)| {
            s.saturating_add(t.bytes())
        });
        for (slot, (from, made)) in self.slots.iter_mut().zip(&self.since) {
            let Some(held) = slot else { continue };
            if *from > before.moment {
                // (one of the rows let go of, which nothing else reads)
                *slot = None;
            } else if *made > before.moment {
                // (one that was to be made when read, and was: one that is not made takes nothing)
                bytes = bytes.saturating_add(held.bytes());
            }
        }
        self.held.truncate(before.reserved);
        let read = self.codes.iter().filter(|(c, _)| !before.read.contains(c));
        bytes = read.fold(bytes, |s, (_, k)| s.saturating_add(k.len().saturating_mul(4)));
        let numbered = self.classes.iter().filter(|(t, _)| !before.classes.contains(t));
        bytes = numbered.fold(bytes, |s, (_, (of, _))| {
            s.saturating_add(of.len().saturating_mul(12))
        });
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
        if let Some(shown) = self.shown_in(c, rows)? {
            return Ok(shown);
        }
        let codes = self.codes_at((*t, c), rows)?;
        Ok(Column::of(Data::Coded(self.dict(c)?, codes)))
    }

    /// `made` of the measure `name`, which a question stopped there names: the one asked for, not one that it reads.
    pub(super) fn in_named<R>(&mut self, name: &Rc<str>, made: impl FnOnce(&mut Self) -> Out<R>) -> Out<R> {
        let first = self.eng.in_measure.is_none();
        if first {
            self.eng.in_measure = Some(Rc::clone(name));
        }
        let made = made(self);
        // (left there for what tells that the question was stopped)
        let stopped = matches!(&made, Err(Stop::Failed(e)) if super::super::storage::blocks::stops(e));
        if first && !stopped {
            self.eng.in_measure = None;
        }
        made
    }

    /// The column `c`, which a file just opened has compressed and a list shows in its first rows alone, read in these
    /// `rows`; `None`: it is read whole.
    fn shown_in(&mut self, c: ColId, rows: &Map) -> Out<Option<Column>> {
        let Some(rows) = rows else { return Ok(None) };
        let same = |(of, at, _): &&(ColId, Codes, Column)| *of == c && Arc::ptr_eq(at, rows);
        if let Some((.., made)) = self.shown.iter().find(same) {
            return Ok(Some(made.clone()));
        }
        let Some(read) = self.eng.listed_in_rows(c, rows)? else {
            return Ok(None);
        };
        self.step(
            rows.len(),
            rows.len()
                .saturating_mul(size_of::<V>())
                .saturating_mul(read.len()),
        )?;
        let made = read
            .into_iter()
            .map(|(c, vals)| (c, Arc::clone(rows), Column::of(Data::Vals(Arc::new(vals)))));
        self.shown.extend(made);
        Ok(self.shown.iter().find(same).map(|(.., made)| made.clone()))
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
        Frame::map(from, to)
    }

    fn row_column(&mut self, rows: Rows, i: usize, f: &Rc<Frame>) -> Out<Column> {
        let Some((at, rel)) = self.rows.get(rows).cloned().flatten() else {
            return refuse("a row that is not there");
        };
        let map = self.map(f, &at)?;
        // (a few rows of a table's are read where they are: the column is not written out for them)
        if let (Some(m), Some((t, rows))) = (&map, &rel.model)
            && m.len().saturating_mul(group::FEW_OF.get()) < rel.n
            && let Some(c) = self.eng.value_cols(*t).get(i).copied()
        {
            let picked = match rows {
                None => Arc::clone(m),
                Some(rows) => Arc::new(gathered(rows, m)),
            };
            let codes = self.codes_at((*t, c), &Some(picked))?;
            return Ok(Column::of(Data::Coded(self.dict(c)?, codes)));
        }
        let c = self.rel_column(&rel, i)?;
        self.at(&c, &map)
    }

    fn set_rows(&mut self, rows: Rows, f: &Rc<Frame>, rel: Rel) {
        if let Some(slot) = self.rows.get_mut(rows) {
            *slot = Some((Rc::clone(f), rel));
        }
    }

    /// Whether a filter is being evaluated where roles hide a blank member of a table: the facts without a match are under it
    /// there, for a table held in a variable as for one written there (`Engine::table_of`).
    pub(super) fn hidden_are_there(&self) -> bool {
        self.eng.show_hidden_blank && self.eng.tabs.iter().any(|t| t.hidden_blank)
    }

    /// The table of a variable as a filter reads it, with the blank members that roles hide. `None`: as elsewhere.
    fn listed_in_a_filter(&mut self, slot: Slot) -> Out<Option<(Rc<Frame>, Tables)>> {
        if !self.hidden_are_there() {
            return Ok(None);
        }
        let Some((f, t)) = self.written.get(slot).cloned().flatten() else {
            return Ok(None);
        };
        let made = self
            .filled
            .iter()
            .find(|(s, at, _)| *s == slot && Rc::ptr_eq(at, &f));
        if let Some((.., made)) = made {
            return Ok(Some((f, made.clone())));
        }
        // (what was read without them is not read there)
        let inner = match f.single {
            true => Frame::single((Rc::clone(&f), None), f.ctx.child()),
            false => Frame::new(f.n, Some((Rc::clone(&f), None)), Rc::clone(&f.ctx)),
        };
        let made = self.table(&t, &inner)?;
        self.filled.push((slot, Rc::clone(&f), made.clone()));
        Ok(Some((f, made)))
    }

    /// The relationships turned on or off where the variable whose rows `t` keeps is defined, when they are not `here`, those in use:
    /// its rows are a filter by them (`Engine::rels_of_rows`).
    pub(super) fn made_by_rels(&self, t: &T, here: &[RelOverride], depth: usize) -> Option<Vec<RelOverride>> {
        let d = depth.checked_add(1).filter(|d| *d < MAX_EXPR_DEPTH)?;
        match t {
            T::Filter(t, ..) => self.made_by_rels(t, here, d),
            T::Slot(slot) => {
                let (at, rows) = match self.slots.get(*slot)?.as_ref()? {
                    Held::Tables(at, t) => (at, t.rel.model.is_some()),
                    Held::Later(at, ..) => (at, true),
                    _ => return None,
                };
                let rels = &at.ctx.base.rels;
                (rows && rels.as_slice() != here).then(|| rels.clone())
            }
            _ => None,
        }
    }

    /// The table of a slot, made the first time it is read.
    fn slot_tables(&mut self, slot: Slot) -> Out<(Rc<Frame>, Tables)> {
        if let Some(made) = self.listed_in_a_filter(slot)? {
            return Ok(made);
        }
        match self.slots.get(slot).cloned().flatten() {
            Some(Held::Tables(f, t)) => Ok((f, t)),
            Some(Held::Later(f, t, there)) => {
                let made = self.as_defined(&there, |r| r.table(&t, &f))?;
                self.hold(slot, Held::Tables(Rc::clone(&f), made.clone()));
                Ok((f, made))
            }
            _ => refuse("a variable that is not a table"),
        }
    }

    // --- what an expression depends on -------------------------------------------------------

    /// Whether a part of `x` that a row may not need reads a DirectQuery table: it is computed after what tells, not with it, since
    /// its source would be asked for nothing.
    pub(super) fn may_spare(&mut self, x: &X) -> bool {
        let parts = match x {
            X::If(xs) => xs.as_slice(),
            X::Both(_, xs) => xs.as_slice(),
            X::First(xs) => xs.as_slice(),
            _ => return false,
        };
        let Some((_, later)) = parts.split_first() else {
            return false;
        };
        if self.eng.all_imported() {
            return false;
        }
        let read = self.needs(|run, n| later.iter().for_each(|x| run.needs_x(x, &HashSet::new(), n)));
        let left = |t: &TabId| self.eng.tabs.get(*t).is_some_and(|t| !t.imported);
        read.tabs.iter().any(left)
    }

    fn needs_x(&mut self, x: &X, gone: &HashSet<ColId>, n: &mut Needs) {
        walk(|| self.needs_of_x(x, gone, n));
    }

    fn needs_of_x(&mut self, x: &X, gone: &HashSet<ColId>, n: &mut Needs) {
        match x {
            X::Const(_) | X::Raised(_) => {}
            // (what is filtered, and by what the cells are told, is the same for the rows of a frame)
            X::Scoped(_) => n.framed = true,
            X::Filtered(_) | X::Crossed(_) => {
                n.framed = true;
                n.filtered = true;
                n.loose = true;
            }
            // (each row has its own)
            X::Random => (n.shown, n.drawn) = (true, true),
            X::Over(o) => self.needs_over(o, gone, n),
            // (it sees the filter context alone)
            X::Referred(_) | X::Format(_) => {
                n.framed = true;
                n.reads(None, gone);
                n.turns = true;
                n.shown |= self.items_shown;
            }
            X::Under(t, xs) => {
                n.framed = true;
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
            X::Stands(s) => {
                self.needs_x(&s.value, gone, n);
                self.needs_x(&s.asc, gone, n);
                n.reads(self.eng.col_table(s.col).ok(), gone);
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

    /// The columns that the rows of `t` filter: its own, and those of the tables they lead to where that is one thing for the whole question.
    fn filtered_by_rows(&self, t: TabId) -> HashSet<ColId> {
        match self.turns {
            true => self.eng.table_cols(t).into_iter().collect(),
            false => self.eng.expanded_cols(t),
        }
    }

    /// The columns whose filters the arguments of `c` that depend on a row replace.
    fn replaced_by_arguments(&self, c: &Calc) -> HashSet<ColId> {
        let mut gone: HashSet<ColId> = HashSet::new();
        gone.extend(c.set.iter().filter(|(.., keep)| !keep).map(|(c, ..)| *c));
        gone.extend(c.when.iter().filter(|(.., keep)| !keep).map(|(c, ..)| *c));
        for k in c.kept.iter().filter(|k| !k.keep) {
            match &k.keeps {
                Keeps::Nothing => {}
                Keeps::Column(_, c) => gone.extend([*c]),
                Keeps::Rows(t) => gone.extend(self.filtered_by_rows(*t)),
                Keeps::Several(_, of) | Keeps::Across(of) => {
                    let cols: HashSet<ColId> = of.iter().map(|(_, c)| *c).collect();
                    // (one column twice is a filter of another kind)
                    if cols.len() > 1 {
                        gone.extend(cols);
                    }
                }
            }
        }
        gone
    }

    /// The row contexts of `c` that filter something in the end: the columns of the others are all replaced by a filter argument, or
    /// by a row further in (`RANKX(ALL(T[Key]), [M])` in the rows of `T[Key]`).
    pub(super) fn left_as_filters<'x>(&self, c: &'x Calc) -> Vec<&'x super::plan::Turned> {
        // (`ALLSELECTED` of columns that no row is on gives back none of the filters that a row takes the place of)
        let goes_back = |cols: &Option<HashSet<ColId>>| {
            let on = |r: &super::plan::Turned| {
                let own = cols.as_ref();
                r.model.is_some() || own.is_none_or(|cols| r.cols.iter().any(|(_, c)| cols.contains(c)))
            };
            c.rows.iter().any(on)
        };
        if c.of_group || c.selected.iter().any(goes_back) {
            return c.rows.iter().collect();
        }
        let of_rows = |t: TabId| self.filtered_by_rows(t);
        let mut gone = self.replaced_by_arguments(c);
        let mut whole: Vec<TabId> = Vec::new();
        let mut left = Vec::with_capacity(c.rows.len());
        for r in c.rows.iter().rev() {
            let replaced = match r.model {
                Some(t) => {
                    let replaced = whole.contains(&t) || !self.turns && of_rows(t).is_subset(&gone);
                    whole.push(t);
                    gone.extend(of_rows(t));
                    replaced
                }
                None => {
                    let replaced = r.cols.iter().all(|(_, c)| gone.contains(c));
                    gone.extend(r.cols.iter().map(|(_, c)| *c));
                    replaced
                }
            };
            if !replaced {
                left.push(r);
            }
        }
        left.reverse();
        left
    }

    /// The columns whose filters `CALCULATE` replaces, with those already replaced.
    fn needs_calc(&mut self, c: &Calc, gone: &HashSet<ColId>, n: &mut Needs) -> HashSet<ColId> {
        let mut now = gone.clone();
        self.frees(c, n);
        n.shown |= !c.selected.is_empty();
        // (relationships turned on or off: what reaches the tables read inside is not known here)
        n.anywhere |= c.same.iter().any(|e| changes_relationships(&e.written));
        n.turns |= c.same.iter().any(|e| self.may_turn(&e.written, 0));
        for e in &c.same {
            now.extend(self.freed_by(&e.written));
        }
        for r in self.left_as_filters(c) {
            match r.model {
                Some(_) => {
                    n.whole.insert(r.rows);
                }
                None => r.cols.iter().for_each(|(i, _)| n.row(r.rows, *i)),
            }
            // (a filter on more columns than those of a group is there still)
            if !c.of_group {
                now.extend(r.cols.iter().map(|(_, c)| *c));
                // (a row of a table filters those it leads to as well)
                now.extend(r.model.iter().flat_map(|t| self.filtered_by_rows(*t)));
            }
            if let Some(w) = self.goes_within.as_ref().filter(|w| w.is(r)) {
                now.extend(&w.implied);
            }
        }
        for (_, _, x, _) in &c.set {
            self.needs_x(x, gone, n);
        }
        for (_, _, x, _) in &c.when {
            self.needs_x(x, gone, n);
        }
        for k in &c.kept {
            self.needs_t(&k.table, gone, n);
        }
        now.extend(self.replaced_by_arguments(c));
        now
    }

    /// Notes the columns whose filters `c` takes away, those of their whole table rather than too few.
    fn frees(&mut self, c: &Calc, n: &mut Needs) {
        for e in &c.same {
            let plain =
                |a: &Option<Expr>| matches!(a, Some(Expr::Name { .. } | Expr::Column { table: Some(_), .. }));
            match (&e.table, &e.written) {
                (None, Expr::Call { args, .. }) if !args.is_empty() && args.iter().all(plain) => {
                    let freed = self.freed_by(&e.written);
                    n.loose |= freed.is_empty();
                    n.freed.extend(freed);
                }
                (Some(t), _) if e.alone => {
                    for c in t.1.iter().filter_map(|c| c.lin) {
                        self.frees_table_of(c, n);
                    }
                }
                _ => n.loose = true,
            }
        }
        for r in &c.rows {
            n.freed
                .extend(r.model.iter().flat_map(|t| self.eng.expanded_cols(*t)));
            r.cols.iter().for_each(|(_, c)| self.frees_table_of(*c, n));
        }
        c.set.iter().for_each(|(c, ..)| self.frees_table_of(*c, n));
        c.when.iter().for_each(|(c, ..)| self.frees_table_of(*c, n));
        for k in &c.kept {
            match &k.keeps {
                Keeps::Nothing => {}
                Keeps::Column(_, c) => self.frees_table_of(*c, n),
                Keeps::Rows(t) | Keeps::Several(t, _) => n.freed.extend(self.eng.expanded_cols(*t)),
                Keeps::Across(_) => n.loose = true,
            }
        }
    }

    fn frees_table_of(&mut self, c: ColId, n: &mut Needs) {
        match self.eng.col_table(c) {
            Ok(t) => n.freed.extend(self.eng.expanded_cols(t)),
            Err(_) => n.loose = true,
        }
    }

    /// The columns whose filters the argument `e` of `CALCULATE` takes away, as far as it is plain to see.
    fn freed_by(&self, e: &Expr) -> Vec<ColId> {
        let Expr::Call { name, args, .. } = e else {
            return Vec::new();
        };
        // (every column of the table and of those its rows lead to, but those named)
        if name.eq_ignore_ascii_case("ALLEXCEPT") {
            let mut args = args.iter();
            let Some(Some(Expr::Name { name, .. })) = args.next() else {
                return Vec::new();
            };
            let kept = args.map(|a| match a {
                Some(Expr::Column {
                    table: Some(t), name, ..
                }) => self.eng.col_id(t, name),
                _ => None,
            });
            let (Some(t), Some(kept)) = (self.eng.table_id(name), kept.collect::<Option<HashSet<_>>>())
            else {
                return Vec::new();
            };
            return self.eng.expanded_cols(t).difference(&kept).copied().collect();
        }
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
        walk(|| self.needs_of_t(t, gone, n));
    }

    fn needs_of_t(&mut self, t: &T, gone: &HashSet<ColId>, n: &mut Needs) {
        match t {
            T::Fixed(..) | T::Made(_) => {}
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
            T::Distinct(t) | T::Numbered(t) | T::First(t, _) | T::Levels(t, _) | T::Leveled(t, ..) => {
                self.needs_t(t, gone, n)
            }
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
            T::Page(p) => {
                n.own_rows.insert(p.rows);
                self.needs_x(&p.take, gone, n);
                self.needs_x(&p.skip, gone, n);
                self.needs_t(&p.table, gone, n);
                p.keys.iter().for_each(|(x, _)| self.needs_x(x, gone, n));
            }
            T::Cross(ts) | T::Set(_, ts, _) => ts.iter().for_each(|t| self.needs_t(t, gone, n)),
            T::Instead(ts) => ts.iter().for_each(|t| self.needs_t(t, gone, n)),
            T::Over(o) => self.needs_over(o, gone, n),
            T::Joined(j) => {
                for s in [&j.left, &j.right] {
                    n.own_rows.insert(s.rows);
                    self.needs_t(&s.table, gone, n);
                    let read = s.keys.iter().chain(&s.led);
                    read.for_each(|x| self.needs_x(x, gone, n));
                }
            }
            // (what is left of the filters is told by all of them)
            T::Under(_, t) => {
                n.anywhere = true;
                self.needs_t(t, gone, n);
            }
            T::Each(t, r, u, _) => {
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
                n.shown |= c.goes_back;
                c.values.iter().for_each(|x| self.needs_x(x, gone, n));
                let more = c.levels.iter().flat_map(|l| &l.filters);
                let all = c.filters.iter().chain(c.visual.iter().flatten()).chain(more);
                for (t, _) in all.filter_map(|s| s.table.as_deref()) {
                    self.needs_t(t, gone, n);
                }
            }
            // (what it goes back to, which no filter of a row says)
            T::Shown(_, named) => {
                n.shown = true;
                // (and the filters on the other columns of those that it leaves whole: none on its own columns alone)
                if let Some(named) = named {
                    n.reads(None, &gone.union(named).copied().collect());
                }
            }
            T::Dates(d) => {
                d.of.iter().for_each(|t| self.needs_t(t, gone, n));
                let more = d.count.iter().chain(&d.end);
                d.args.iter().chain(more).for_each(|x| self.needs_x(x, gone, n));
            }
            T::One(xs) => xs.iter().for_each(|x| self.needs_x(x, gone, n)),
        }
    }

    fn needs_over(&mut self, o: &super::plan::Over, gone: &HashSet<ColId>, n: &mut Needs) {
        n.framed = true;
        for w in &o.tables {
            n.own_rows.insert(w.rows);
            self.needs_t(&w.table, gone, n);
            w.made.iter().for_each(|x| self.needs_x(x, gone, n));
        }
        o.args.iter().for_each(|x| self.needs_x(x, gone, n));
    }

    fn needs(&mut self, f: impl FnOnce(&mut Self, &mut Needs)) -> Needs {
        let mut n = Needs::default();
        f(self, &mut n);
        n.settle();
        n
    }

    /// The columns of the rows around that `x` reads, and whether it reads more of one than a column, or is another value at
    /// each call.
    pub(super) fn reads_of_rows(&mut self, x: &X) -> (BTreeSet<(Rows, usize)>, bool) {
        let needs = self.needs(|r, n| r.needs_x(x, &HashSet::new(), n));
        (needs.rows, !needs.whole.is_empty() || needs.shown)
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
            drawn: needs.drawn,
            framed: needs.framed,
            ..Needs::default()
        };
        let mut left: Vec<Slot> = needs.slots.iter().copied().collect();
        let mut met: HashSet<Slot> = left.iter().copied().collect();
        while let Some(s) = left.pop() {
            let t = match self.slots.get(s).cloned().flatten() {
                Some(Held::Later(at, t, _)) if Rc::ptr_eq(&at.ctx, &f.ctx) && self.map(f, &at).is_ok() => t,
                _ => {
                    all.slots.insert(s);
                    continue;
                }
            };
            let own = self.needs(|r, n| r.needs_t(&t, &HashSet::new(), n));
            all.rows.extend(own.rows);
            all.whole.extend(own.whole);
            all.shown |= own.shown;
            all.drawn |= own.drawn;
            all.framed |= own.framed;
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

    /// Whether what `reads` says of an iterator over `rows` is one thing for every row of `f`.
    fn reads_one_thing(
        &mut self,
        f: &Rc<Frame>,
        rows: Rows,
        reads: impl FnOnce(&mut Self, &mut Needs),
    ) -> Out<bool> {
        let needs = self.outer(rows, reads);
        let mut parts = Vec::new();
        Ok(needs.none() || !needs.shown && self.apart_by(f, &needs, &mut parts)? && parts.is_empty())
    }

    /// The rows of `f` that differ in what `needs` says, one of each, and the place of each row among them.
    fn narrowed(&mut self, f: &Rc<Frame>, needs: &Needs) -> Out<(Rc<Frame>, Map)> {
        let mut parts = Vec::new();
        if f.n <= 1 || Self::told_by_rows(needs) || !self.apart_by(f, needs, &mut parts)? {
            return Ok((Rc::clone(f), None));
        }
        self.one_of_each(f, &parts)
    }

    /// Whether nothing less than the rows tells what `needs` says of them: it is another value at each call.
    fn told_by_rows(needs: &Needs) -> bool {
        needs.shown && needs.drawn
    }

    /// Adds to `parts` what `needs` tells the rows of `f` apart by; `false`: nothing less than the rows does.
    fn apart_by(&mut self, f: &Rc<Frame>, needs: &Needs, parts: &mut Vec<(Codes, usize)>) -> Out<bool> {
        let needs = &self.needs_written(f, needs);
        if Self::told_by_rows(needs) || needs.shown && !self.back_apart(f, parts)? {
            return Ok(false);
        }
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
            let filters = (&ctx.by[..], &ctx.when[..], &ctx.among[..], &ctx.rowed[..]);
            return self.told_by_filters(f, filters, (gone, &told), parts);
        }
        Ok(true)
    }

    /// Adds to `parts` what the filters of a context tell the rows of `f` apart by, but those on `gone`, and on tables that are not
    /// `told`; `false`: nothing less than the rows does.
    fn told_by_filters(
        &mut self,
        f: &Rc<Frame>,
        (by, when, among, rowed): (&[By], &[When], &[Among], &[Rowed]),
        (gone, told): (&HashSet<ColId>, &dyn Fn(TabId) -> bool),
        parts: &mut Vec<(Codes, usize)>,
    ) -> Out<bool> {
        for b in by.iter().filter(|b| !b.within(gone)) {
            if !told(self.eng.col_table(b.col)?) {
                continue;
            }
            let map = self.map(f, &b.at)?;
            parts.push((self.moved(&b.codes, &map)?, 0));
            if let Some(none) = &b.none {
                let of = |i: usize| u32::from(none.get(place(&map, i)) == Some(&true));
                parts.push((Arc::new(pool::table(f.n, of)), 2));
            }
        }
        for r in rowed.iter().filter(|r| told(r.table)) {
            let map = self.map(f, &r.at)?;
            parts.push((self.moved(&r.of, &map)?, 0));
        }
        for a in among.iter().filter(|a| !a.cols.is_subset(gone)) {
            if !told(self.eng.col_table(a.col)?) {
                continue;
            }
            let map = self.map(f, &a.at)?;
            parts.push((self.moved(&a.of, &map)?, a.lists.len()));
        }
        for w in when {
            if !told(self.eng.col_table(w.col)?) {
                continue;
            }
            match self.map(f, &w.at)? {
                Some(m) => parts.push((m, w.at.n)),
                None => return Ok(false),
            }
        }
        Ok(true)
    }

    /// The rows of `f` that `parts` tell apart, one of each, and the place of each row among them.
    pub(super) fn one_of_each(&mut self, f: &Rc<Frame>, parts: &[(Codes, usize)]) -> Out<(Rc<Frame>, Map)> {
        self.step(f.n.saturating_mul(parts.len().max(1)), f.n.saturating_mul(8))?;
        let g = self.combined(f.n, parts)?;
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
        self.calculated_for(None, c, f)
    }

    /// The filters that the `CALCULATE` `x` makes of those of the one row of `f`, all of them common ones; `None`: it is none, or
    /// one of its filters is an error.
    pub(super) fn filters_of(&mut self, x: &X, f: &Rc<Frame>) -> Out<Option<FCtx>> {
        let mut x = x;
        while let X::Named(_, inner) = x {
            x = inner;
        }
        let X::Calc(c, _) = x else {
            return Ok(None);
        };
        let (made, err) = self.calculated(c, f)?;
        if err.is_some() || made.n != 1 {
            return Ok(None);
        }
        Ok(Some(self.alone(&made, 0)?.ctx.base.child()))
    }

    /// [`Run::calculated`] for `x`, which alone is read under it.
    pub(super) fn calculated_x(
        &mut self,
        c: &Calc,
        x: &X,
        f: &Rc<Frame>,
    ) -> Out<(Rc<Frame>, Option<Errors>)> {
        let read = self.read_under(c, f, |r, n| r.needs_x(x, &HashSet::new(), n));
        self.calculated_for(read, c, f)
    }

    /// [`Run::calculated`] for `t`, which alone is read under it.
    pub(super) fn calculated_t(
        &mut self,
        c: &Calc,
        t: &T,
        f: &Rc<Frame>,
    ) -> Out<(Rc<Frame>, Option<Errors>)> {
        let read = self.read_under(c, f, |r, n| r.needs_t(t, &HashSet::new(), n));
        self.calculated_for(read, c, f)
    }

    /// What `ask` reads under the filters `c`, where some are the rows of a table and it can be told; `None`: it cannot.
    fn read_under(
        &mut self,
        c: &Calc,
        f: &Rc<Frame>,
        ask: impl FnOnce(&mut Self, &mut Needs),
    ) -> Option<Needs> {
        // (another relationship leads the rows elsewhere; `ALLSELECTED` goes back to filters on what they lead to; the rows that a
        // role leaves without a match have rules of their own)
        if !c
            .kept
            .iter()
            .any(|k| matches!(k.keeps, Keeps::Rows(_) | Keeps::Across(_)))
            || !c.selected.is_empty()
            || !f.ctx.base.rels.is_empty()
            || c.same.iter().any(|e| self.may_turn(&e.written, 0))
            || self.eng.tabs.iter().any(|t| t.hidden_blank)
        {
            return None;
        }
        let read = self.needs(ask);
        (!(read.anywhere || read.turns || read.shown || read.loose)).then_some(read)
    }

    /// The tables that rows of `home` lead to and that need not be filtered by them for what reads `read`: it reads neither them nor
    /// what a filter on them reaches but `home`, whose own rows say all that such a filter would.
    fn spared(&mut self, read: Option<&Needs>, home: TabId, f: &Rc<Frame>) -> Out<HashSet<TabId>> {
        let mut out = HashSet::new();
        let Some(read) = read else { return Ok(out) };
        let kept = !self.eng.table_cols(home).iter().any(|c| read.freed.contains(c));
        if !kept || self.paired(&f.ctx.base, home) {
            return Ok(out);
        }
        let to = self.eng.expanded(home).into_iter().map(|(d, _)| d);
        out.extend(to.filter(|d| *d != home && !read.tabs.contains(d)));
        for t in read.tabs.iter().filter(|t| **t != home) {
            let reach = self.eng.reach(&f.ctx.base, *t)?;
            out.retain(|d| reach.get(*d) == Some(&false));
        }
        Ok(out)
    }

    fn calculated_for(
        &mut self,
        read: Option<Needs>,
        c: &Calc,
        f: &Rc<Frame>,
    ) -> Out<(Rc<Frame>, Option<Errors>)> {
        if !(c.same.is_empty()
            && c.set.is_empty()
            && c.when.is_empty()
            && c.kept.is_empty()
            && c.selected.is_empty())
        {
            return self.as_an_argument(f, |run, f| run.filtered_by(c, read.as_ref(), f));
        }
        let rows: Vec<Rows> = c.rows.iter().map(|r| r.rows).collect();
        let same = |(at, r, _): &&(Rc<Frame>, Vec<Rows>, Rc<Frame>)| Rc::ptr_eq(at, f) && *r == rows;
        if let Some((.., made)) = self.turned.iter().find(same) {
            return Ok((Rc::clone(made), None));
        }
        let (made, err) = self.filtered_by(c, None, f)?;
        self.remembers(f);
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

    /// `ask` for a variable read elsewhere than `there`, where it is defined.
    fn as_defined<R>(&mut self, there: &Defined, ask: impl FnOnce(&mut Self) -> Out<R>) -> Out<R> {
        let hidden = std::mem::replace(&mut self.eng.show_hidden_blank, there.hidden);
        let outer = there.outer.as_ref();
        let outer = outer.map(|o| std::mem::replace(&mut self.eng.outer, o.child()));
        let made = ask(self);
        self.eng.show_hidden_blank = hidden;
        if let Some(outer) = outer {
            self.eng.outer = outer;
        }
        made
    }

    /// What a variable defined here is read with later.
    fn defined(&self) -> Rc<Defined> {
        Rc::new(Defined {
            hidden: self.eng.show_hidden_blank,
            outer: self.eng.shadow.then(|| self.eng.outer.child()),
        })
    }

    /// Adds to `by` the values `new` of a column in the rows of `f`, joined with the other filters on it.
    fn meet(&mut self, mut new: By, f: &Rc<Frame>, by: &mut Vec<By>, among: &mut Vec<Among>) -> Out<()> {
        let c = new.col;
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
            self.keep_among(old, f, by, among)?;
        }
        Ok(())
    }

    fn filtered_by(
        &mut self,
        c: &Calc,
        read: Option<&Needs>,
        f: &Rc<Frame>,
    ) -> Out<(Rc<Frame>, Option<Errors>)> {
        // (for the rows of each table that are a filter, the tables they lead to that are left as they are)
        let mut spared: HashMap<TabId, HashSet<TabId>> = HashMap::new();
        for k in &c.kept {
            if let Keeps::Rows(home) = &k.keeps {
                spared.insert(*home, self.spared(read, *home, f)?);
            }
        }
        // (the rows of a variable lead to others by the relationships in use where it is defined, and none of these is left as it is)
        let made_by: Vec<Option<Vec<RelOverride>>> = (c.kept.iter())
            .map(|k| {
                self.made_by_rels(&k.table, &f.ctx.base.rels, 0)
                    .filter(|_| matches!(k.keeps, Keeps::Rows(_)))
            })
            .collect();
        for (k, _) in c.kept.iter().zip(&made_by).filter(|(_, rels)| rels.is_some()) {
            if let Keeps::Rows(home) = &k.keeps {
                spared.remove(home);
            }
        }
        if f.single {
            return self.filtered_alone(c, &spared, f);
        }
        // (told before it is made for nothing: the table is another for each of the rows)
        if f.n > 1 {
            for k in c.kept.iter().filter(|k| matches!(k.keeps, Keeps::Across(_))) {
                let Keeps::Across(cols) = &k.keeps else { continue };
                if self.across_as_rows(read, cols, f)?.is_none()
                    && !self.needs(|r, n| r.needs_t(&k.table, &HashSet::new(), n)).none()
                {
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
        // (rows of the one table read, once the other filters are known)
        let mut across: Vec<across::Across> = Vec::new();
        for (i, (k, at)) in c.kept.iter().zip(&c.places.kept).enumerate() {
            let rels = made_by.get(i).and_then(Option::as_deref);
            if f.n > 1 && rels.is_none() && !self.is_given(c) {
                let less = match &k.keeps {
                    Keeps::Rows(home) => spared.get(home),
                    _ => None,
                };
                if let Some(own) = self.kept_between(k, less, f)? {
                    kept.push((own, k.keep));
                    continue;
                }
            }
            // (a function of dates is a few stretches of them, whose days nobody writes)
            if let (T::Dates(d), Keeps::Column(0, on), true) = (&k.table, &k.keeps, f.n > 1)
                && *on == d.col
                && rels.is_none()
                && !self.is_given(c)
                && let Some((own, err)) = self.dated(&k.table, f)?
            {
                failing.extend(err.map(|e| (*at, e)));
                kept.push((own, k.keep));
                continue;
            }
            let t = self.kept_table(c, i, f)?;
            // (what `ALLSELECTED` gives, the same for all the rows, is a filter of the store)
            if matches!(k.table, T::Shown(..))
                && f.n > 1
                && t.count == 1
                && t.err.is_none()
                && let Some(tab) = self.tab_of(&t, 0, &k.keeps)?
            {
                same.push((self.eng.tab_filters(&f.ctx.base, &tab)?, k.keep));
                continue;
            }
            failing.extend(t.failing(f.n).map(|e| (*at, e)));
            if let Keeps::Across(cols) = &k.keeps
                && (t.count > 1 || self.past_numbers(cols, &t)?)
                && let Some(reads) = self.across_as_rows(read, cols, f)?
            {
                across.push(across::Across::of(t, cols, k.keep, reads));
                continue;
            }
            let own = match (&k.keeps, rels) {
                (Keeps::Rows(home), Some(_)) => Some(self.rows_filters(&t, *home, &HashSet::new(), rels, f)),
                (Keeps::Rows(home), None) => {
                    (spared.get(home)).map(|less| self.rows_filters(&t, *home, less, None, f))
                }
                _ => None,
            };
            let (lists, rows) = match own.unwrap_or_else(|| self.listed(&t, &k.keeps, f)) {
                Err(Stop::Refused(why)) if t.count == 1 && why != TOO_MANY => {
                    if let Some(tab) = self.tab_of(&t, 0, &k.keeps)? {
                        let mut base = f.ctx.base.child();
                        if let Some(rels) = rels {
                            base.rels = rels.to_vec();
                        }
                        same.push((self.eng.tab_filters(&base, &tab)?, k.keep));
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
        for r in self.left_as_filters(c) {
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
            if c.of_group {
                base.filters.retain(|f| !within(f.cols.iter(), &cols));
                by.retain(|b| match &b.cols {
                    None => !cols.contains(&b.col),
                    Some(l) => !within(l.iter(), &cols),
                });
                tests.retain(|w| !cols.contains(&w.col));
                among.retain(|a| !within(a.cols.iter(), &cols));
                rowed.retain(|r| !within(r.cols.iter(), &cols));
                for new in turned {
                    self.meet(new, f, &mut by, &mut among)?;
                }
                continue;
            }
            self.eng.remove_cols(&mut base.filters, &cols)?;
            self.without(&cols, (&mut by, &mut tests, &mut among, &mut rowed))?;
            if let Some(t) = r.model {
                base.filters.extend(self.links_of(&f.ctx.base, t)?);
            }
            by.extend(turned);
            rowed.extend(turned_rows);
        }
        let selected = self.taken_back(c, f);
        let whole = match selected {
            [] => back::Whole::default(),
            _ => {
                let parts = (&mut base, &mut by, &mut tests, &mut among, &mut rowed);
                self.whole_in(selected, f, parts)?
            }
        };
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
        for a in &across {
            set_on.extend(a.cols.iter().copied());
            if !a.keep {
                gone.extend(a.cols.iter().copied());
            }
        }
        // (the filters on them go all the same)
        for k in &c.kept {
            let Keeps::Rows(home) = &k.keeps else { continue };
            for t in spared.get(home).into_iter().flatten() {
                let cols = self.eng.table_cols(*t);
                set_on.extend(cols.iter().copied());
                if !k.keep {
                    gone.extend(cols);
                }
            }
        }
        set_on.extend(gone.iter().copied());
        let whole_dates = c.kept.iter().all(|k| k.dates);
        let tagged = &c.tagged;
        for (c, _) in replaced.into_iter().filter(|(_, keep)| !keep) {
            gone.insert(c);
            if whole_dates && self.eng.is_date_key(c) && !tagged.contains(&c) {
                let t = self.eng.col_table(c)?;
                gone.extend(self.eng.table_cols(t));
            }
        }
        if !gone.is_empty() {
            self.eng.remove_cols(&mut base.filters, &gone)?;
            self.without(&gone, (&mut by, &mut tests, &mut among, &mut rowed))?;
        }
        for cols in selected {
            self.eng.groups_back(&mut base, cols.as_ref());
            match cols {
                None => {
                    base.filters.clear();
                    by.clear();
                    tests.clear();
                    among.clear();
                    rowed.clear();
                }
                Some(cols) => {
                    self.eng.remove_cols(&mut base.filters, cols)?;
                    self.without(cols, (&mut by, &mut tests, &mut among, &mut rowed))?;
                }
            }
        }
        let mut after = back::Applied::of(f, gone);
        after.turned = !c.rows.is_empty();
        if !c.same.is_empty()
            && let Some(e) = self.common(
                &c.same,
                f,
                &mut base,
                (&mut by, &mut tests, &mut among, &mut rowed),
                Some(&mut after.effects),
            )?
        {
            failing.push((c.places.same, Errors::everywhere(e, f.n)));
        }
        for cols in selected {
            self.back_to_shown(
                cols.as_ref(),
                &whole,
                f,
                (&mut base, &mut by, &mut tests, &mut among, &mut rowed),
            )?;
        }
        self.put_whole(
            whole,
            selected,
            (&after.gone, &after.effects),
            (&mut base, &mut by, &mut tests, &mut among, &mut rowed),
        )?;
        self.eng.reset_groups(&mut base, &mut set_on.into_iter());
        // (a value that is one for all the rows is a filter of the store)
        for (col, (op, test), value, _) in when {
            match self.same_for_all(col, (op, &test), &value, f)? {
                Some(filter) => after.filters.push(filter),
                None => after.when.push(When {
                    col,
                    op,
                    at: Rc::clone(f),
                    test,
                    value,
                }),
            }
        }
        let equal: HashMap<ColId, Kernel> = c.set.iter().map(|(c, k, ..)| (*c, Arc::clone(k))).collect();
        for (col, value, _) in set {
            let filter = match equal.get(&col) {
                Some(test) => self.same_for_all(col, ("=", test), &value, f)?,
                None => None,
            };
            match filter {
                Some(filter) => after.filters.push(filter),
                None => after.by.push(self.by_value(col, &value, f)?),
            }
        }
        for (home, rels) in c
            .kept
            .iter()
            .zip(&made_by)
            .filter_map(|(k, rels)| match &k.keeps {
                Keeps::Rows(home) => Some((*home, rels)),
                _ => None,
            })
        {
            // (relationships that nothing beneath turns on)
            if spared.get(&home).is_some_and(|t| !t.is_empty()) {
                continue;
            }
            let mut base = f.ctx.base.child();
            if let Some(rels) = rels {
                base.rels.clone_from(rels);
            }
            after.filters.extend(self.links_of(&base, home)?);
        }
        after
            .filters
            .extend(same.into_iter().flat_map(|(filters, _)| filters));
        after.among.extend(kept.into_iter().map(|(a, _)| a));
        after.rowed.extend(kept_rows.into_iter().map(|(r, _)| r));
        let after = match self.eng.shadow && !c.unwritten {
            true => {
                self.put(
                    after.clone(),
                    (&mut base, &mut by, &mut tests, &mut among, &mut rowed),
                )?;
                Some(after)
            }
            false => {
                self.put(after, (&mut base, &mut by, &mut tests, &mut among, &mut rowed))?;
                None
            }
        };
        let links = self.links_apart(&mut base);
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
        let mut made = Frame::new(f.n, Some((Rc::clone(f), None)), Rc::new(ctx));
        if !across.is_empty() {
            made = self.under_across(across, made, f)?;
        }
        Ok((Frame::after(made, after), err))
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
        let number = |v: &V| matches!(v, V::Num(_) | V::Whole(_) | V::Cur(_) | V::Large(_) | V::Date(_));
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

    /// What the filter arguments `args` of the frame `f` do, or the error one of them is.
    fn same_effects(&mut self, args: &[Same], f: &Rc<Frame>, base: &FCtx) -> Out<Result<Vec<ArgEff>, Wrong>> {
        // (the blank rows that roles hide take the facts without a match in a filter, as `Engine::calc_ctx` says)
        let shown = std::mem::replace(&mut self.eng.show_hidden_blank, true);
        let mut out = Vec::with_capacity(args.len());
        let mut each = || -> Out<Option<Wrong>> {
            for a in args {
                let Some(table) = &a.table else {
                    match self.eng.modifier(&a.written, (base, &[]), &mut out) {
                        Ok(true) => continue,
                        Ok(false) => return refuse("a filter that is neither a table nor a condition"),
                        Err(e) => return Ok(Some(carried(e)?)),
                    }
                };
                match self.same_filters(a, table, f, base)? {
                    // (over a calendar it replaces the filters on the calendar's columns, and no others)
                    Ok(filters) => match &a.frees {
                        None => out.push(self.eng.set_effect(filters, a.keep)),
                        Some(cols) => {
                            out.push(ArgEff::Remove(cols.clone()));
                            out.push(ArgEff::Set {
                                filters,
                                keep: a.keep,
                                also_remove: Vec::new(),
                            });
                        }
                    },
                    Err(e) => return Ok(Some(e)),
                }
            }
            Ok(None)
        };
        let failed = each();
        self.eng.show_hidden_blank = shown;
        Ok(match failed? {
            None => Ok(out),
            Some(e) => Err(e),
        })
    }

    /// The filters that the rows of a table are, made once for the question where it is `alone`.
    fn same_filters(
        &mut self,
        a: &Same,
        of: &Rc<(T, Vec<TCol>)>,
        f: &Rc<Frame>,
        base: &FCtx,
    ) -> Out<Result<Vec<Filter>, Wrong>> {
        let alone = a.alone;
        let there = |(at, rels, _): &&Filtering| Rc::ptr_eq(at, of) && *rels == rel_key(base);
        if alone && let Some((.., filters)) = self.filters.iter().find(there) {
            return Ok(Ok(Vec::clone(filters)));
        }
        // (a condition on the values of one column, or on the rows of a table: the store tells which hold it)
        if alone || a.of_query {
            let scope = Scope {
                fc: base,
                rc: &[],
                env: &self.env,
            };
            // (a variable of the query that nobody has read yet, in the context it is defined in)
            let compiled = match self.eng.ready_filters(&a.written, &scope) {
                Ok(compiled) => compiled,
                Err(e) => return Ok(Err(carried(e)?)),
            };
            if let Some(filters) = compiled {
                if alone {
                    self.filters.push((Rc::clone(of), rel_key(base), filters.clone()));
                }
                return Ok(Ok(filters));
            }
        }
        let at = match alone {
            // (the rows of blanks that a role hides are there, as in no other frame)
            true => Frame::new(1, Some((self.top(), None)), Rc::clone(&self.top.ctx)),
            false => {
                let ctx = Ctx {
                    base: base.child(),
                    ..f.ctx.child()
                };
                Frame::new(f.n, Some((Rc::clone(f), None)), Rc::new(ctx))
            }
        };
        let (t, cols) = of.as_ref();
        let made = self.table(t, &at)?;
        if let Some(e) = made.failing(1).as_ref().and_then(|e| e.get(0)) {
            return Ok(Err(Arc::clone(e)));
        }
        // (of a variable made for several rows, the table of this one)
        let rel = match made.count {
            1 => made.rel,
            _ => {
                let all = lists(&made.cell, made.rel.n, made.count);
                let own = list(&all, place(&made.of, 0)).to_vec();
                self.rel_at(&made.rel, &Some(Arc::new(own)))?
            }
        };
        let tab = self.tab_whole(rel, cols)?;
        let there = self
            .made_by_rels(t, &base.rels, 0)
            .map(|rels| FCtx { rels, ..base.child() });
        let filters = match self.eng.tab_filters(there.as_ref().unwrap_or(base), &tab) {
            Ok(filters) => filters,
            Err(e) => return Ok(Err(carried(e)?)),
        };
        if alone {
            self.filters.push((Rc::clone(of), rel_key(base), filters.clone()));
        }
        Ok(Ok(filters))
    }

    /// The rows of `rel`, whose columns are `cols`, as the store takes them for a filter.
    fn tab_whole(&mut self, rel: Rel, cols: &[TCol]) -> Out<Tab> {
        // (columns added to a table's rows filter nothing: the rows do, and what they lead to)
        if let Some((t, rows)) = &rel.model {
            let rows = match rows {
                Some(rows) => Arc::clone(rows),
                None => Arc::new(pool::table(rel.n, row_number)),
            };
            return Ok(Tab::Rows {
                table: *t,
                rows,
                ext: None,
            });
        }
        let made = (0..self.width(&rel))
            .map(|i| self.rel_column(&rel, i))
            .collect::<Out<Vec<_>>>()?;
        Ok(Tab::Tuples {
            cols: Arc::new(cols.to_vec()),
            rows: super::answer(Rel {
                n: rel.n,
                cols: made,
                model: None,
            }),
            levels: None,
        })
    }

    /// The filters that are the same for every row, added to `base`; what they replace of the others is dropped.
    /// Gives the error one of them is. `done`: takes what they do.
    fn common(
        &mut self,
        args: &[Same],
        f: &Rc<Frame>,
        base: &mut FCtx,
        parts: Parts<'_>,
        done: Option<&mut Vec<ArgEff>>,
    ) -> Out<Option<Wrong>> {
        let effects = |run: &mut Self, base: &FCtx| {
            let made = run.same_effects(args, f, base)?;
            if let (Ok(made), Some(done)) = (&made, done) {
                done.clone_from(made);
            }
            Ok(made)
        };
        self.with_common(effects, base, parts)
    }

    /// What `effects` tells, the same for every row, done to `base` and to the filters of each row.
    fn with_common(
        &mut self,
        effects: impl FnOnce(&mut Self, &FCtx) -> Out<Result<Vec<ArgEff>, Wrong>>,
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
        let made = match effects(self, base)? {
            Ok(effects) => self
                .eng
                .with_effects(effects, base.child())
                .map_or_else(|e| carried(e).map(Err), |m| Ok(Ok(m)))?,
            Err(e) => Err(e),
        };
        let made = match made {
            Ok(made) => made,
            Err(e) => {
                base.filters
                    .retain(|f| !marks.iter().any(|m| Arc::ptr_eq(&f.cols, m)));
                return Ok(Some(e));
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
        self.not_across(f, t)?;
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
        self.not_across(f, t)?;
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
            && let Some(places) = places_by(l, r)
        {
            // (a place for each number, then the pairs, once by task and once together)
            let bytes = places.saturating_mul(4).saturating_add(n.saturating_mul(16));
            let _meanwhile = self.meanwhile(&move || format!("the pairs of {n} rows"), bytes)?;
            if let Some(found) = by_place(l, r, places) {
                self.step(0, worth_counting(found.0.len().saturating_mul(8)))?;
                return Ok(found);
            }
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
        let g = self.combined(n.saturating_add(m), &parts)?;
        let (own, asked) = g.of.split_at(m.min(g.of.len()));
        // (each on the right alone with its numbers, as a key is: a row on the left has one or none)
        let alone = g.first.partition_point(|r| (*r as usize) < m) == m;
        if alone {
            let row = |i: usize| asked.get(i).copied().filter(|g| (*g as usize) < m);
            let parts = n.div_ceil(TASK.get());
            let part = |t: usize| -> (Vec<u32>, Vec<u32>) {
                let from = t.saturating_mul(TASK.get());
                (from..from.saturating_add(TASK.get()).min(n))
                    .filter_map(|i| Some((row_number(i), row(i)?)))
                    .unzip()
            };
            let made = pool::map(parts, part).unwrap_or_else(|| (0..parts).map(part).collect());
            let (a, b): (Vec<Vec<u32>>, Vec<Vec<u32>>) = made.into_iter().unzip();
            return Ok((pool::joined(a), pool::joined(b)));
        }
        let _lists = self.meanwhile(&move || format!("the rows of {m} keys"), m.saturating_mul(12))?;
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
        let total = (0..n)
            .looking()
            .fold(0usize, |s, i| s.saturating_add(list(&of, at(i)).len()));
        if total > self.most {
            return refuse(TOO_MANY);
        }
        self.step(total, total.saturating_mul(8))?;
        let (mut a, mut b) = (Vec::with_capacity(total), Vec::with_capacity(total));
        for i in (0..n).looking() {
            let rows = list(&of, at(i));
            a.extend(std::iter::repeat_n(row_number(i), rows.len()));
            b.extend_from_slice(rows);
        }
        Ok((Some(Arc::new(a)), Some(Arc::new(b))))
    }

    /// The tables `t` for an expression that reads of `f` what `needs` says, once for the rows of `f` that have the same table and
    /// are told apart by nothing it reads: a filter it replaces is one (`[M]` in the rows of `ALL(T[k])`, in cells by `T[k]`).
    /// `None`: they all differ.
    fn opened_once(&mut self, t: &Tables, f: &Rc<Frame>, needs: &Needs) -> Out<Option<Tables>> {
        let mut parts = Vec::new();
        let each_its_own = t.count == f.n && t.of.is_none();
        if f.n <= 1 || each_its_own || !self.apart_by(f, needs, &mut parts)? {
            return Ok(None);
        }
        if parts.is_empty() {
            return Ok(Some(t.clone()));
        }
        let of = self.table_of_rows(t, f.n);
        parts.push((Arc::clone(&of), t.count));
        self.step(f.n.saturating_mul(parts.len()), f.n.saturating_mul(8))?;
        let g = self.combined(f.n, &parts)?;
        let n = g.first.len();
        if n == f.n {
            return Ok(None);
        }
        let own = Tables {
            of: (t.count > 1).then(|| Arc::new(gathered(&of, &g.first))),
            ..t.clone()
        };
        let (cell, picked) = self.spread(&own, n)?;
        Ok(Some(Tables {
            rel: self.rel_at(&own.rel, &picked)?,
            cell,
            count: n,
            of: Some(Arc::new(g.of)),
            err: own.failing(n),
            order: own.order.at(&picked),
        }))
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
        self.as_a_frame(t, rows, f, needs.shown)
    }

    /// [`Run::opened`] for who reads the tables by the row of `f` that each is of, and by nothing else: once for the rows of `f`
    /// that ask for the same.
    fn opened_alike(
        &mut self,
        t: Tables,
        rows: Rows,
        f: &Rc<Frame>,
        needs: &Needs,
    ) -> Out<(Rc<Frame>, Tables)> {
        if !needs.none()
            && let Some(t) = self.opened_once(&t, f, needs)?
        {
            return self.as_a_frame(t, rows, f, needs.shown);
        }
        self.opened(t, rows, f, needs)
    }

    /// The rows of `t` as a frame, `rows` in what is read there; `shown`: it goes back to the filters around.
    fn as_a_frame(&mut self, t: Tables, rows: Rows, f: &Rc<Frame>, shown: bool) -> Out<(Rc<Frame>, Tables)> {
        // a row of `f` for each table
        let one: Map = match (&t.of, t.count == f.n) {
            (None, true) => t.cell.clone(),
            (of, _) => {
                let mut first = vec![0u32; t.count];
                if t.count > 1 {
                    for i in (0..f.n).rev().looking() {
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
        let shown = shown.then(|| (Rc::clone(f), t.clone(), rows));
        let frame = Frame::showing(t.rel.n, Some((Rc::clone(f), one)), Rc::clone(&f.ctx), shown);
        self.set_rows(rows, &frame, t.rel.clone());
        Ok((frame, t))
    }

    // --- scalars -----------------------------------------------------------------------------

    pub(super) fn scalar(&mut self, x: &X, f: &Rc<Frame>) -> Out<Column> {
        if let Some(met) = self.met_by_cells(f)? {
            return self.scalar(x, &met);
        }
        // (not of the first rows of a table, here as further in: those of each part together are more than the first. The table is made
        // by its parts, then read)
        if self.goes_by_regions(f)
            && let X::Count(t) | X::Iter(_, t, ..) = x
            && self.has_regions(t, 1)
            && !matches!(x, X::Iter(_, _, own, body) if self.goes_back_to(*own, [body.as_ref()]))
        {
            return self.value_by_regions(x, t, f);
        }
        let before = self.trying();
        let made = match x {
            // (the tables that are its filters may have too many rows together)
            X::Calc(c, _) if f.n > 1 && !c.kept.is_empty() => {
                let was = std::mem::replace(&mut self.most, MOST_AT_ONCE.get());
                let had = self.holding();
                let made = roomy_in(self, |r| &mut *r.eng, |r| r.scalar_at_once(x, f));
                self.most = was;
                let no_room = matches!(&made, Err(Stop::Failed(e)) if super::wants_memory(e));
                if no_room && !self.may_halve(x) {
                    return made;
                }
                if no_room || matches!(made, Err(Stop::Refused(TOO_MANY))) {
                    self.goes_one_by_one(TOO_MANY, f, before);
                    self.let_go(had)?;
                    let halves = self.halves_for_room(f, no_room, |run, part| run.scalar(x, part))?;
                    return self.halves_joined(halves, f.n);
                }
                made
            }
            _ => {
                // (what the memory of the query has no room for at once, it may have half after half, down to a row: and that
                // row under its filters alone, whose scan makes no groups)
                let had = (f.n > 0 && !f.single && self.eng.mem.on()).then(|| self.holding());
                match (roomy_in(self, |r| &mut *r.eng, |r| r.scalar_at_once(x, f)), had) {
                    (Err(Stop::Failed(e)), Some(had)) if super::wants_memory(&e) => {
                        if self.alone_refused >= ALONE_REFUSED || !self.may_halve(x) {
                            return Err(Stop::Failed(e));
                        }
                        self.goes_one_by_one(TOO_MANY, f, before);
                        self.let_go(had)?;
                        if f.n == 1 {
                            let alone = self.alone(f, 0)?;
                            let made = self.scalar(x, &alone);
                            if matches!(&made, Err(Stop::Failed(e)) if super::wants_memory(e)) {
                                self.alone_refused = self.alone_refused.saturating_add(1);
                            }
                            return made;
                        }
                        let halves = self.halves_for_room(f, true, |run, part| run.scalar(x, part))?;
                        return self.halves_joined(halves, f.n);
                    }
                    // (too many rows for the cells together: for fewer of them, then for one under its filters alone, which joins none)
                    (Err(Stop::Refused(TOO_MANY)), had) if f.n > 0 && !f.single => {
                        self.goes_one_by_one(TOO_MANY, f, before);
                        if let Some(had) = had {
                            self.let_go(had)?;
                        }
                        if f.n == 1 {
                            let alone = self.alone(f, 0)?;
                            return self.scalar(x, &alone);
                        }
                        let [first, second] = self.halves(f, |run, part| run.scalar(x, part))?;
                        return Ok(one_then_other(&first, &second, f.n));
                    }
                    (made, _) => made,
                }
            }
        };
        match made {
            Err(Stop::Refused(why)) if self.goes_one_by_one(why, f, before) => self.scalar_one_by_one(x, f),
            made => made,
        }
    }

    fn scalar_at_once(&mut self, x: &X, f: &Rc<Frame>) -> Out<Column> {
        let (n, asked) = (f.n, x);
        // (a part that no cell takes, `IF`'s other side: nothing is read for it, from a DirectQuery table's source least of all)
        if n == 0 {
            return Ok(Column::constant(V::Blank));
        }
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
            // (a measure sees nothing of what is around but the filters and the rows: read twice there, it is the same)
            X::Named(name, x) => {
                let rows: Vec<Rows> = match x.as_ref() {
                    X::Calc(c, _) => c.rows.iter().map(|r| r.rows).collect(),
                    _ => Vec::new(),
                };
                let same = |m: &&NamedBefore| Rc::ptr_eq(&m.at, f) && m.name == *name && m.rows == rows;
                if let Some(m) = self.named.iter().find(same) {
                    return Ok(m.made.clone());
                }
                let made = self.in_named(name, |run| run.scalar(x, f));
                let made = made?.of_measure(name);
                self.remembers(f);
                remember(
                    &mut self.named,
                    NamedBefore {
                        at: Rc::clone(f),
                        name: Rc::clone(name),
                        rows,
                        made: made.clone(),
                    },
                );
                made
            }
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
                let c = self.scalar(c, f)?;
                match one_sided(&c, n) {
                    Some(true) => self.scalar(a, f)?,
                    Some(false) => self.scalar(b, f)?,
                    None => {
                        let (a, b) = (self.scalar(a, f)?, self.scalar(b, f)?);
                        self.step(n, n.saturating_mul(16))?;
                        chosen(&c, &a, &b, n)
                    }
                }
            }
            X::Both(and, xs) => {
                let [a, b] = xs.as_ref();
                let a = self.scalar(a, f)?;
                match one_sided(&a, n) {
                    // (the first settles it in every row)
                    Some(first) if first != *and => Column::constant(V::Bool(first)),
                    _ => {
                        let b = self.scalar(b, f)?;
                        self.applied(&[&a, &b], &joined(*and), n)?
                    }
                }
            }
            X::First(xs) => {
                let mut left = xs.iter();
                let mut made = match left.next() {
                    Some(x) => self.scalar(x, f)?,
                    None => Column::constant(V::Blank),
                };
                let blank = blank();
                for x in left {
                    let c = computed(&[&made], n, blank.as_ref());
                    made = match one_sided(&c, n) {
                        // (every row has its value: what follows is not computed)
                        Some(false) => break,
                        Some(true) => self.scalar(x, f)?,
                        None => {
                            let next = self.scalar(x, f)?;
                            self.step(n, n.saturating_mul(16))?;
                            chosen(&c, &next, &made, n)
                        }
                    };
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
            X::Random => self.drawn(n)?,
            X::Crossed(t) => Column::constant(V::Bool(self.crossed(f, *t)?)),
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
                // (rows that differ in nothing it reads are one: a filter may replace all that tells them apart)
                if f.n > 1 && !f.single && !c.kept.is_empty() {
                    let needs = self.needs(|r, n| r.needs_x(asked, &HashSet::new(), n));
                    if needs.rows.is_empty() && needs.whole.is_empty() && needs.slots.is_empty() {
                        let (g, map) = self.narrowed(f, &needs)?;
                        if g.n.saturating_mul(2) <= f.n {
                            let made = self.scalar(asked, &g)?;
                            return self.at(&made, &map);
                        }
                    }
                }
                let given = self.given.len();
                if let Some(made) = self.by_pair(c, f)? {
                    return Ok(made);
                }
                if let Some(made) = self.met_by_rows(c, f)? {
                    return Ok(made);
                }
                let (inner, err) = self.calculated_x(c, x, f)?;
                self.given.truncate(given);
                self.scalar(x, &inner)?.after(err)
            }
            // (of one table a value is looked for once whatever rows repeat it: they are not told apart first)
            X::Rank(k)
                if self.reads_one_thing(f, k.rows, |r, n| {
                    r.needs_t(&k.table, &HashSet::new(), n);
                    r.needs_x(&k.body, &HashSet::new(), n);
                })? =>
            {
                self.over_in_parts(x, f)?
            }
            // (nor are the rows of a table that ask for their own places in it)
            X::Window(w, _) if self.asks_of_its_table(w, f)? => self.over_in_parts(x, f)?,
            _ => {
                // over tables: once for each different thing they depend on
                let needs = self.needs(|r, n| r.needs_x(x, &HashSet::new(), n));
                self.beside_finer(
                    finer::Of::At(std::ptr::from_ref(x).addr()),
                    Some(x),
                    &needs,
                    f,
                    |run| {
                        let (g, map) = run.narrowed(f, &needs)?;
                        let made = run.over_in_parts(x, &g)?;
                        run.partial_at(&map);
                        run.at(&made, &map)
                    },
                )?
            }
        })
    }

    /// [`ByPair`], where the table that filters differs by row, or has more columns than a number tells apart, and each of its columns has one value in a row of the table
    /// aggregated; `None`: it does not, or the pairs are too many to be made at once.
    fn by_pair(&mut self, c: &Calc, f: &Rc<Frame>) -> Out<Option<Column>> {
        let (Some(by), [kept], true) = (&c.by_pair, c.kept.as_slice(), !f.single) else {
            return Ok(None);
        };
        let alike = f.n <= 1
            || self
                .needs(|r, n| r.needs_t(&kept.table, &HashSet::new(), n))
                .none();
        // (one table for all is a filter, whose rows are kept here for it)
        if alike {
            let t = self.as_an_argument(f, |run, f| run.table(&kept.table, f))?;
            let cols: Vec<(usize, ColId)> = by.cols.iter().map(|c| (0, *c)).collect();
            // (nor where it is rows of the table aggregated, marked in one reading of them)
            let read = Needs {
                tabs: BTreeSet::from([by.home]),
                ..Needs::default()
            };
            let plain = f.ctx.base.rels.is_empty() && !self.eng.tabs.iter().any(|t| t.hidden_blank);
            let marked = plain && self.across_as_rows(Some(&read), &cols, f)?.is_some();
            if t.err.is_some() || marked || !self.past_numbers(&cols, &t)? {
                self.give(c, f, vec![t]);
                return Ok(None);
            }
        }
        for col in &by.cols {
            // (rows without a match are let in by a filter, even an empty one, where a role hides the blank they lead to)
            let home = self.eng.col_table(*col)?;
            let hidden = self.eng.hides_blank(home) || self.eng.loses_blank(home)?;
            if hidden || self.led(&f.ctx.base, by.home, *col)?.is_none() {
                return Ok(None);
            }
        }
        match self.scalar(&by.of, f) {
            Err(Stop::Refused(_)) => Ok(None),
            made => made.map(Some),
        }
    }

    /// Whether the columns `cols` have more combinations than a number tells apart, and `t` rows enough for a scan.
    fn past_numbers(&mut self, cols: &[(usize, ColId)], t: &Tables) -> Out<bool> {
        let mut all = 1usize;
        for (_, c) in cols {
            all = all.saturating_mul(self.dict(*c)?.len().max(1));
        }
        Ok(all > NUMBERED.get() && t.rel.n >= PAIRED.get())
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
                    Held::Later(Rc::clone(f), Rc::clone(t), self.defined())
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
        if let Some(e) = made.err.as_ref().filter(|e| e.list.len() > TASK.get()) {
            self.step(0, e.bytes())?;
        }
        Ok(made)
    }

    /// A function that is asked one value after the other (`preview_eval_values.rs`), once for each different row of its arguments.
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
                _ => parts.extend(self.numbers_told(c, f.n)?),
            }
            // (a row with a mark is not one with the value beside the mark)
            if let Some(e) = &c.err {
                parts.push((Arc::clone(&e.of), e.list.len().saturating_add(1)));
            }
        }
        let g = match apart {
            true => grouped::<_, super::cols::Mixed>(f.n, |i| i as u64),
            false => self.combined(f.n, &parts)?,
        };
        let mut made = Vec::with_capacity(g.first.len());
        self.eng.tick(g.first.len())?;
        // (the types of the arguments' own expressions)
        let noted = self.eng.noted_types();
        let types = of.names.iter().zip(&of.types);
        self.eng
            .type_tables
            .extend(types.map(|(n, t)| (n.clone(), None, *t)));
        for r in g.first.iter().looking() {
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

    /// [`Run::asked`] of the arguments `read`; one that is an error is that of the function when it is read.
    fn asked_once(&mut self, of: &Question, read: Vec<Result<V, Wrong>>) -> Out<Result<V, Wrong>> {
        let read = read.into_iter().map(|v| v.map_err(|e| Fail::clone(&e)));
        let given: Vec<(&str, Result<V, Fail>)> = of.names.iter().map(String::as_str).zip(read).collect();
        Ok(match of_given(self.eng, &of.call, &given) {
            Ok(v) => Ok(v),
            Err(f) => Err(carried(f)?),
        })
    }

    /// [`Run::over`], half of the rows of `f` after the other where their tables have too many rows together, each half
    /// letting go of them.
    fn over_in_parts(&mut self, x: &X, f: &Rc<Frame>) -> Out<Column> {
        let was = (self.in_rows.take(), self.no_pass.take(), self.halved);
        self.halved = false;
        let made = self.over_or_halves(x, f);
        (self.in_rows, self.no_pass, self.halved) = was;
        made
    }

    fn over_or_halves(&mut self, x: &X, f: &Rc<Frame>) -> Out<Column> {
        let was = std::mem::replace(&mut self.most, most_seen(f));
        let before = self.holding();
        let made = self.over(x, f);
        self.most = was;
        match made {
            Err(Stop::Refused(TOO_MANY)) if f.n > 1 => self.let_go(before)?,
            made => return made,
        }
        self.halved = true;
        let [(first, a), (second, b)] = self.halves(f, |run, part| {
            let made = run.over_or_halves(x, part)?;
            Ok((made, run.partial.take()))
        })?;
        self.partial = a.zip(b).and_then(|(a, b)| a.then(b));
        self.halves_joined([first, second], f.n)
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
                if let Some(made) = self.counted_cells(t, f)? {
                    return Ok(made);
                }
                if let Some(made) = self.counted_groups(t, f)? {
                    return Ok(made);
                }
                if let Some(made) = self.counted_in_sets(t, f)? {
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
                if let Some(made) = self.counted_values(t, f)? {
                    return Ok(made);
                }
                if let Some(made) = self.folded_between(("COUNTX", false), t, (usize::MAX, &one), f)? {
                    return Ok(made);
                }
                if let Some(made) = self.folded_under_two(("COUNTX", false), t, (usize::MAX, &one), f)? {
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
            X::Over(o) => self.value_over(o, f)?,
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
                let mut sides = Vec::with_capacity(xs.len());
                for (i, x) in xs.iter().enumerate() {
                    let (v, own) = self.scalar(x, f)?.split();
                    err = either(err, own);
                    sides.push((v, self.rel_column(&t.rel, i)?));
                }
                let unkeyed = |(v, c): &(Column, Column)| {
                    holds_nan(v) || holds_nan(c) || past_as_both((v, f.n), (c, t.rel.n))
                };
                if sides.iter().any(unkeyed) {
                    let err = either(err, t.failing(f.n));
                    return Ok(self.among_unkeyed(&sides, &t, f.n)?.after(err));
                }
                for (v, c) in sides {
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
                for i in met.into_iter().looking() {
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
                if holds_nan(&v) || holds_nan(&c) {
                    return Ok(self.among_unkeyed(&[(v, c)], &t, f.n)?.after(err));
                }
                let mut met: HashSet<(u32, _)> = HashSet::new();
                // (and the bytes that a text is told by)
                let texts = if c.may_hold_texts() { TEXT_KEY } else { 0 };
                let held = set_bytes(&met, t.rel.n).saturating_add(t.rel.n.saturating_mul(texts));
                let _held = self.meanwhile(&|| "the values a list is asked for".into(), held)?;
                met.reserve(t.rel.n);
                let (mut near, mut reals) = (HashSet::new(), HashSet::new());
                self.eng.tick(t.rel.n)?;
                for i in (0..t.rel.n).looking() {
                    let cell = if t.count == 1 {
                        0
                    } else {
                        row_number(place(&t.cell, i))
                    };
                    let y = c.get(i);
                    met.insert((cell, y.equal_key()));
                    // (a whole number that no double holds equals the double nearest to it, and no other whole number)
                    match &*y {
                        V::Whole(n) => near.insert((cell, V::Num(*n as f64).equal_key())),
                        V::Num(x) if whole::is_past(*x) => reals.insert((cell, y.equal_key())),
                        _ => false,
                    };
                }
                self.step(f.n, f.n)?;
                let there = |i: usize| {
                    let cell = if t.count == 1 {
                        0
                    } else {
                        row_number(place(&t.of, i))
                    };
                    let x = v.get(i);
                    met.contains(&(cell, x.equal_key()))
                        || match &*x {
                            V::Whole(n) => reals.contains(&(cell, V::Num(*n as f64).equal_key())),
                            V::Num(n) if whole::is_past(*n) => near.contains(&(cell, x.equal_key())),
                            _ => false,
                        }
                };
                Column::of(Data::Flags(Arc::new(pool::table(f.n, there)))).after(err)
            }
            X::Iter(of, t, rows, body) => {
                if let Some(made) = self.iterated_at_once(x, (of, t, *rows, body), f)? {
                    self.partial = None;
                    return Ok(made);
                }
                let whole = self.whole.contains(rows);
                if let Some(made) = self.expressed_in_a_pass((*of, whole), t, (*rows, body), f)? {
                    return Ok(made);
                }
                if let Some(made) = self.numbers_in_lists((*of, whole), t, (*rows, body), f)? {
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
                let (c, t) = match self.in_each_row(&t, (*rows, body), &needs, f)? {
                    Some(c) => (c, t),
                    None => {
                        let (inner, t) = self.opened_alike(t, *rows, f, &needs)?;
                        (self.scalar(body, &inner)?, t)
                    }
                };
                let made = self.gathered_by((*of, whole), &c, (t.rel.n, &t.order), &t.cell, t.count)?;
                match t.count == 1 && f.n != 1 {
                    true => self.partial_at(&Some(Arc::new(vec![0; f.n]))),
                    false => self.partial_at(&t.of),
                }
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
                let (inner, t) = self.opened_alike(t, k.rows, &g, &needs)?;
                let c = self.scalar(&k.body, &inner)?;
                let of = match t.count {
                    1 => None,
                    _ => through(&t.of, &map),
                };
                let t = Tables { of, ..t };
                self.rank_among(&t, &c, &value, (k.asc, k.dense), f)?
            }
            X::Stands(s) => {
                let needs = self.needs(|r, n| r.needs_x(x, &HashSet::new(), n));
                let (g, map) = self.narrowed(f, &needs)?;
                let made = self.stands(s, &g)?;
                self.at(&made, &map)?
            }
            X::Window(w, rank) => self.window(w, *rank, f)?,
            _ => return refuse("an expression the plan does not run"),
        })
    }

    /// How many different values an expression has in the rows of a table, `t` being these values: none is kept.
    fn counted_values(&mut self, t: &T, f: &Rc<Frame>) -> Out<Option<Column>> {
        let T::Distinct(src) = t else { return Ok(None) };
        let T::Select(_, _, false, xs) = src.as_ref() else {
            return Ok(None);
        };
        let plain = |x: &X| matches!(x, X::Const(_) | X::Row(..) | X::Related(..));
        if f.n != 1 || xs.len() != 1 || xs.iter().any(plain) {
            return Ok(None);
        }
        // (few values are told by the cells of one pass, as for the table)
        if let Some(made) = self.grouped_at_once(src, &[0], Slot::MAX, &[], f)? {
            let n = made.rel.n;
            return Ok(match made.err {
                None => Some(Column::constant(if n == 0 { V::Blank } else { V::Num(n as f64) })),
                Some(_) => None,
            });
        }
        let made = self.table(src, f)?;
        if made.err.is_some() || made.count != 1 {
            return Ok(None);
        }
        let c = self.rel_column(&made.rel, 0)?;
        let n = made.rel.n;
        let cols = [c];
        let found = match self.different_alone(&cols, n, 1, true)? {
            Some(rows) => rows.len(),
            None => self.different(&cols, n, &None, 1)?.first.len(),
        };
        Ok(Some(Column::constant(if found == 0 {
            V::Blank
        } else {
            V::Num(found as f64)
        })))
    }

    /// `body`, which needs nothing but the row, in each of the `n` rows of the table `home` of the model.
    fn of_every_row(
        &mut self,
        (home, n): (TabId, usize),
        (rows, body): (Rows, &X),
        needs: &Needs,
        f: &Rc<Frame>,
    ) -> Out<Column> {
        let one = Frame::new(
            1,
            Some((Rc::clone(f), Some(Arc::new(vec![0])))),
            Rc::clone(&f.ctx),
        );
        let all = Tables::one(Rel {
            n,
            cols: Vec::new(),
            model: Some((home, None)),
        });
        let (inner, _) = self.opened(all, rows, &one, needs)?;
        self.scalar(body, &inner)
    }

    /// `body` in the rows of `t`, computed once for each row of the table of the model they are of. `None`: it reads more than that row, or they
    /// are few beside that table's.
    fn in_each_row(
        &mut self,
        t: &Tables,
        (rows, body): (Rows, &X),
        needs: &Needs,
        f: &Rc<Frame>,
    ) -> Out<Option<Column>> {
        let Some((home, Some(picked))) = &t.rel.model else {
            return Ok(None);
        };
        let n = self.eng.rows(*home)?;
        let plain = needs.none() && t.rel.cols.is_empty() && !matches!(body, X::Row(..) | X::Const(_));
        // (the blank row is past the others)
        let least = if self.halved {
            n
        } else {
            n.saturating_mul(SEEN.get())
        };
        if !plain || t.rel.n <= least || n == 0 || picked.iter().any(|r| *r as usize >= n) {
            return Ok(None);
        }
        // (one half of the question after the other asks for the same)
        let had = self.in_rows.as_ref().filter(|(of, _)| *of == rows);
        let made = match had.map(|(_, made)| made.clone()) {
            Some(made) => made,
            None => {
                let made = self.of_every_row((*home, n), (rows, body), needs, f)?;
                self.in_rows = Some((rows, made.clone()));
                made
            }
        };
        self.at(&made, &t.rel.model.as_ref().and_then(|(_, rows)| rows.clone()))
            .map(Some)
    }

    /// The iterator `x` by one of the ways that make no row for each it goes through.
    fn iterated_at_once(
        &mut self,
        x: &X,
        (of, t, rows, body): (&&'static str, &T, Rows, &X),
        f: &Rc<Frame>,
    ) -> Out<Option<Column>> {
        if let Some(made) = self.end_of_first(of, t, (rows, body), f)? {
            return Ok(Some(made));
        }
        if let Some(made) = self.expression(rows, t, f)? {
            return Ok(Some(made));
        }
        if let Some(made) = self.folds(of, t, Some((rows, body)), f)? {
            return Ok(Some(made));
        }
        if let Some(made) = self.of_conditions(of, t, Some((rows, body)), f)? {
            return Ok(Some(made));
        }
        if let Some(made) = self.folded_members_within(of, t, (rows, body), f)? {
            return Ok(Some(made));
        }
        let whole = self.whole.contains(&rows);
        if let Some(made) = self.running((*of, whole), t, rows, body, f)? {
            return Ok(Some(made));
        }
        if let Some(made) = self.folded_between((*of, whole), t, (rows, body), f)? {
            return Ok(Some(made));
        }
        if let Some(made) = self.folded_under_two((*of, whole), t, (rows, body), f)? {
            return Ok(Some(made));
        }
        self.folded_at_once(x, f)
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
        for i in (0..t.rel.n).looking() {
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
        // (rows ranked among themselves, by one value: they ask where they stand)
        let same = t.count == 1 && f.n == t.rel.n && c.is_same(value);
        if same && let Some(found) = self.ranked_by_codes(c, (f.n, !asc), dense)? {
            let made = pool::table(f.n, |i| found.get(i).map_or(1.0, |k| f64::from(*k) + 1.0));
            return Ok(Column::of(Data::Nums(false, Arc::new(made), None)).after(t.failing(f.n)));
        }
        let (c, own) = c.clone().split();
        let (c, not) = self.numbers_to_rank(c, t.rel.n)?;
        let (value, own_value) = value.clone().split();
        let (value, not_value) = match same {
            true => (c.clone(), not.clone()),
            false => self.numbers_to_rank(value, f.n)?,
        };
        let of_tables = |e: Option<Errors>| {
            let t = Tables { err: e, ..t.clone() };
            t.failing(f.n)
        };
        let err = either(t.failing(f.n), of_tables(by_table(own)));
        let err = either(either(err, own_value), not_value);
        let err = either(err, of_tables(by_table(not)));
        // (the first place is that of no value before; what is not a number is before nothing, and nothing before it)
        let [keys, asks] = match same {
            true => standing::keyed(&c, t.rel.n, &Column::constant(V::Blank), 0, !asc),
            false => standing::keyed(&c, t.rel.n, &value, f.n, !asc),
        };
        let all = t.rel.n.saturating_add(if same { 0 } else { f.n });
        self.step(all.saturating_mul(4), all.saturating_mul(standing::ROW_BYTES))?;
        let at = |i: usize| if t.count == 1 { 0 } else { place(&t.of, i) };
        let rows = standing::Among {
            cell: &cells,
            keys: &keys,
            n: t.rel.n,
        };
        let asking = standing::Among {
            cell: &at,
            keys: &asks,
            n: f.n,
        };
        let few = match same || dense {
            true => None,
            false => standing::few_among(&rows, &asking, t.count),
        };
        if few.is_none()
            && let Some(found) = standing::told_at_once(&rows, (!same).then_some(&asking), t.count, dense)
        {
            let made = pool::table(f.n, |i| found.get(i).map_or(1.0, |k| f64::from(*k) + 1.0));
            return Ok(Column::of(Data::Nums(false, Arc::new(made), None)).after(err));
        }
        let asks = if same { &keys } else { &asks };
        let found = few.unwrap_or_else(|| {
            let held = standing::Standing::of(&cells, &keys, t.rel.n, t.count);
            held.asked(&at, asks, f.n)
        });
        // (NaN is counted before a number that another one precedes, from the greatest down: `Engine::rankx`)
        let nans = match asc || dense {
            true => None,
            false => keys.placeless(&cells, (t.rel.n, t.count)),
        };
        let place = |i: usize| {
            let before = found.get(i).copied().unwrap_or_default();
            let more = match &nans {
                Some(nans) if before.rows > 0 => nans.get(at(i)).copied().unwrap_or(0),
                _ => 0,
            };
            f64::from(if dense { before.values } else { before.rows }) + f64::from(more) + 1.0
        };
        let made = pool::table(f.n, place);
        Ok(Column::of(Data::Nums(false, Arc::new(made), None)).after(err))
    }

    /// The places of the values of `c`, from the largest when `desc`.
    fn order(&mut self, c: &Column, n: usize, desc: bool, blank: BlankAt) -> Out<Vec<u64>> {
        self.step(n, n.saturating_mul(8))?;
        // (the places of a few rows are not looked for among every value of their column)
        let few;
        let c = match &c.data {
            Data::Coded(d, _) if n.saturating_mul(group::FEW_OF.get()) < d.len() => {
                few = pages::few_values(c, n);
                &few
            }
            _ => c,
        };
        // (texts are sorted by keys made beside them)
        let keys = if c.may_hold_texts() {
            n.saturating_mul(TEXT_KEY)
        } else {
            0
        };
        let _sorting = self.meanwhile(&move || format!("the order of {n} texts"), keys)?;
        let mut k = places(c, n, self.known.lang, blank);
        if desc {
            standing::turn(&mut k);
        }
        Ok(k)
    }

    /// Numbers for the values of two columns, the same for those that `==` finds equal.
    fn equal_values(&mut self, a: &Column, n: usize, b: &Column, m: usize) -> Out<(Codes, Codes)> {
        let all = n.saturating_add(m);
        self.step(all, all.saturating_mul(8))?;
        let _keys = self.keyed(all, a, b)?;
        let g = grouped::<_, std::hash::DefaultHasher>(all, |i| match i.checked_sub(n) {
            None => a.get(i).equal_key(),
            Some(i) => b.get(i).equal_key(),
        });
        let (p, q) = g.of.split_at(n.min(g.of.len()));
        Ok((Arc::new(p.to_vec()), Arc::new(q.to_vec())))
    }

    /// Whether the values `sides` have in each of the `n` rows are together a row of its table of `t`, beside the columns of `t` they
    /// are compared with, where no key says what a comparison finds equal: NaN is equal to no number, itself
    /// included, a whole number past 2^53 to the double nearest to it and to no other whole number.
    fn among_unkeyed(&mut self, sides: &[(Column, Column)], t: &Tables, n: usize) -> Out<Column> {
        let of = lists(&t.cell, t.rel.n, t.count);
        let own = |i: usize| list(&of, if t.count == 1 { 0 } else { place(&t.of, i) });
        let pairs = (0..n).fold(0usize, |s, i| s.saturating_add(own(i).len()));
        if pairs > self.most {
            return refuse(TOO_MANY);
        }
        self.step(pairs.saturating_mul(sides.len()), n)?;
        Ok(built(n, |i| {
            for r in own(i) {
                let mut all = true;
                for (v, c) in sides {
                    all = all && strictly_equal(&v.get(i), &c.get(*r as usize)).map_err(Wrong::from)?;
                }
                if all {
                    return Ok(V::Bool(true));
                }
            }
            Ok(V::Bool(false))
        }))
    }

    /// [`numbers`] of the `n` rows of `c`, what they take meanwhile reserved.
    pub(super) fn numbers_told(&mut self, c: &Column, n: usize) -> Out<Option<(Codes, usize)>> {
        let bytes = super::cols::numbering_bytes(c, n);
        let _meanwhile = self.meanwhile(&move || format!("the different values of {n} rows"), bytes)?;
        Ok(numbers(c, n, &self.known.keys))
    }

    /// Reserves what the keys of the `n` rows of two columns take while they are numbered.
    pub(super) fn keyed(&mut self, n: usize, a: &Column, b: &Column) -> Out<super::super::mem::Charge> {
        let bytes = super::cols::grouped_bytes(n, a.may_hold_texts() || b.may_hold_texts());
        self.meanwhile(&move || format!("the keys of {n} rows"), bytes)
    }

    /// [`Run::same_numbers`] to say which rows of the two have the same value, and nothing of those of one side among themselves: the
    /// texts of a side far shorter than the other are kept alone, and the other's are looked for among them.
    fn matched_numbers(&mut self, a: &Column, n: usize, b: &Column, m: usize) -> Out<(Codes, Codes)> {
        if n.min(m) >= n.max(m) / FEW_AMONG.get().max(1) {
            return self.same_numbers(a, n, b, m);
        }
        self.step(n.saturating_add(m), n.saturating_add(m).saturating_mul(4))?;
        let keys = self.keys();
        // (a text that several rows have is looked for once)
        let apart = |c: &Column, n: usize| match &c.data {
            Data::Coded(d, codes) if d.len() <= n => (d.by_code(), d.len(), Some(Arc::clone(codes))),
            _ => (c.clone(), n, None),
        };
        let ((x, p, xs), (y, q, ys)) = (apart(a, n), apart(b, m));
        let held = self.keyed(p.min(q), &x, &y)?;
        let (few, many) = if p <= q {
            ((&x, p), (&y, q))
        } else {
            ((&y, q), (&x, p))
        };
        let Some((few, many)) = super::cols::numbered_among(few, many, &keys) else {
            drop(held);
            return self.same_numbers(a, n, b, m);
        };
        #[cfg(test)]
        AMONG.with(|a| a.set(a.get().saturating_add(1)));
        let (x, y) = if p <= q { (few, many) } else { (many, few) };
        let of_rows = |of: Vec<u32>, codes: Option<Arc<Vec<u32>>>| match codes {
            Some(codes) => Arc::new(gathered(&of, &codes)),
            None => Arc::new(of),
        };
        Ok((of_rows(x, xs), of_rows(y, ys)))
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
            let _keys = self.keyed(x.len().saturating_add(y.len()), &of_x, &of_y)?;
            let g = numbered_together((&of_x, x.len()), (&of_y, y.len()), &keys);
            let (p, q) = g.of.split_at(x.len().min(g.of.len()));
            return Ok((Arc::new(gathered(p, xs)), Arc::new(gathered(q, ys))));
        }
        let _keys = self.keyed(n.saturating_add(m), a, b)?;
        let g = numbered_together((a, n), (b, m), &keys);
        let (a, b) = g.of.split_at(n.min(g.of.len()));
        Ok((Arc::new(a.to_vec()), Arc::new(b.to_vec())))
    }
}

/// Whether one of the two columns, of so many rows, holds whole numbers that no double may hold and the other doubles as large.
fn past_as_both(a: (&Column, usize), b: (&Column, usize)) -> bool {
    let holds = |(c, n): (&Column, usize), whole: bool| {
        let neither = matches!(c.data, Data::Flags(_) | Data::Texts(_) | Data::Units(..));
        !neither
            && (0..n).looking().any(|i| match &*c.get(i) {
                V::Whole(_) => whole,
                V::Num(x) => !whole && whole::is_past(*x),
                _ => false,
            })
    };
    // (the list first: it is the shorter most often, and seldom has any)
    holds(b, true) && holds(a, false) || holds(b, false) && holds(a, true)
}

/// How many places [`by_place`] looks in; `None`: the numbers on the right are far apart.
fn places_by(left: &[u32], right: &[u32]) -> Option<usize> {
    let most = right.iter().copied().max().unwrap_or(0) as usize;
    (most <= left.len().saturating_add(right.len()).saturating_mul(4)).then(|| most.saturating_add(1))
}

/// [`Run::joined`] by one number each, below `places`, where no two rows on the right have the same; `None`: some have.
fn by_place(left: &[u32], right: &[u32], places: usize) -> Option<(Vec<u32>, Vec<u32>)> {
    let mut places = vec![u32::MAX; places];
    for (i, k) in right.iter().enumerate() {
        let slot = places.get_mut(*k as usize)?;
        if *slot != u32::MAX {
            return None;
        }
        *slot = row_number(i);
    }
    let place = |k: &u32| places.get(*k as usize).copied().filter(|p| *p != u32::MAX);
    let part = |t: usize| -> (Vec<u32>, Vec<u32>) {
        let from = t.saturating_mul(TASK.get());
        let rows = left.get(from..from.saturating_add(TASK.get()).min(left.len()));
        let rows = (from..).zip(rows.unwrap_or(&[]));
        rows.filter_map(|(i, k)| Some((row_number(i), place(k)?))).unzip()
    };
    let parts = left.len().div_ceil(TASK.get());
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

/// Numbers read where they are held, a blank as zero.
enum Plain<'a> {
    Nums(&'a [f64], Option<&'a Vec<bool>>),
    Units(&'a [i64], Option<&'a Vec<bool>>),
    One(f64),
}

impl<'a> Plain<'a> {
    /// `None`: other values, or numbers held another way.
    fn of(c: &'a Column) -> Option<Plain<'a>> {
        match &c.data {
            Data::Nums(_, v, blank) => Some(Plain::Nums(v, blank.as_deref())),
            Data::Units(v, blank) => Some(Plain::Units(v, blank.as_deref())),
            Data::Const(V::Blank) => Some(Plain::One(0.0)),
            _ => None,
        }
    }

    /// Whether the numbers are whole, none so large that a double may stand for two.
    fn is_whole(&self) -> bool {
        match self {
            Plain::Nums(v, _) => {
                let tasks: Vec<&[f64]> = v.chunks(TASK.get()).collect();
                let whole = |t: usize| tasks.get(t).is_some_and(|v| all_whole(v));
                pool::map(tasks.len(), whole).is_some_and(|w| w.into_iter().all(|x| x))
            }
            Plain::Units(..) => false,
            Plain::One(_) => true,
        }
    }

    /// Whether they are amounts, or blanks alone.
    fn is_units(&self) -> bool {
        matches!(self, Plain::Units(..) | Plain::One(_))
    }

    /// Whether some are amounts so large that the double of one may be another's.
    fn shares_doubles(&self) -> bool {
        matches!(self, Plain::Units(v, _) if !small_amounts(v))
    }

    /// The units of an amount.
    fn units(&self, i: usize) -> i64 {
        match self {
            Plain::Units(v, blank) => {
                let shown = blank.and_then(|b| b.get(i)) != Some(&true);
                v.get(i).copied().filter(|_| shown).unwrap_or(0)
            }
            _ => 0,
        }
    }

    fn at(&self, i: usize) -> f64 {
        let shown = |blank: &Option<&Vec<bool>>| blank.and_then(|b| b.get(i)) != Some(&true);
        match self {
            Plain::Nums(v, blank) => v.get(i).copied().filter(|_| shown(blank)).unwrap_or(0.0),
            Plain::Units(v, blank) => {
                let own = v.get(i).filter(|_| shown(blank));
                own.map_or(0.0, |n| currency::to_f64(*n))
            }
            Plain::One(x) => *x,
        }
    }
}

/// Keys that order the numbers of two columns, one after the other, as the evaluator ranks them: by their nearest
/// double, then whole numbers and amounts by themselves.
fn ranked_keys(a: &Column, n: usize, b: &Column, m: usize) -> Vec<u64> {
    let all = n.saturating_add(m);
    let key = |x: f64| {
        let bits = (x + 0.0).to_bits();
        if bits >> 63 == 1 { !bits } else { bits | 1 << 63 }
    };
    if let (Some(a), Some(b)) = (Plain::of(a), Plain::of(b)) {
        // (whole numbers and amounts are near one another as such, which puts them in order for less)
        let whole = |x: i64| (1u64 << 63).wrapping_add_signed(x);
        if a.is_whole() && b.is_whole() {
            return pool::table(all, |i| {
                whole(i.checked_sub(n).map_or_else(|| a.at(i), |i| b.at(i)) as i64)
            });
        }
        if a.is_units() && b.is_units() {
            return pool::table(all, |i| {
                whole(i.checked_sub(n).map_or_else(|| a.units(i), |i| b.units(i)))
            });
        }
        if !a.shares_doubles() && !b.shares_doubles() {
            return pool::table(all, |i| {
                key(i.checked_sub(n).map_or_else(|| a.at(i), |i| b.at(i)))
            });
        }
    }
    match join_numbers(a, n, b, m).map(|c| c.data) {
        Some(Data::Nums(_, x, _)) => pool::table(all, |i| key(x.get(i).copied().unwrap_or(0.0))),
        Some(Data::Wholes(x, _)) => pool::table(all, |i| x.get(i).copied().unwrap_or(0) as u64 ^ 1 << 63),
        // (whole numbers beside doubles as large: rare)
        _ => {
            let place = |i: usize| match i.checked_sub(n).map_or_else(|| a.get(i), |i| b.get(i)).as_ref() {
                V::Whole(n) => (key(whole::place(*n).0), whole::place(*n).1),
                V::Num(x) | V::Date(x) => (key(*x), whole::place_f64(*x).1),
                V::Cur(n) => (key(currency::place(*n).0), currency::place(*n).1),
                v @ V::Large(n) => (key(currency::wide_to_f64(**n)), super::super::tie(v)),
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

#[path = "preview_eval_batch_across.rs"]
mod across;

#[path = "preview_eval_batch_asread.rs"]
pub(super) mod asread;

#[path = "preview_eval_batch_back.rs"]
mod back;

#[path = "preview_eval_batch_between.rs"]
mod between;
#[cfg(test)]
pub(super) use between::between_hits;
/// How many times values of a dimension were counted among the rows that lead to them, on this thread.
#[cfg(test)]
pub(super) fn met_hits() -> usize {
    firsts::MET.with(std::cell::Cell::get)
}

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
#[path = "preview_eval_batch_cut.rs"]
mod cut;

#[cfg(test)]
pub(super) use cells::{counted, in_cells};

#[path = "preview_eval_batch_filters.rs"]
mod filters;

#[cfg(test)]
pub(super) use filters::way_hits;
#[cfg(test)]
pub(super) use group::{greatest_asked, pass_first};

#[path = "preview_eval_batch_dates.rs"]
mod dates;

#[path = "preview_eval_batch_dealt.rs"]
mod dealt;

#[path = "preview_eval_batch_early.rs"]
mod early;

#[path = "preview_eval_batch_expressions.rs"]
pub(super) mod expressions;
#[path = "preview_eval_batch_finer.rs"]
pub(super) mod finer;
#[path = "preview_eval_batch_firsts.rs"]
pub(super) mod firsts;
#[path = "preview_eval_batch_fold.rs"]
mod fold;
#[path = "preview_eval_batch_plain.rs"]
mod plain;
#[cfg(test)]
pub(super) use fold::{TIMES, folded_hits, left_at};

#[path = "preview_eval_batch_group.rs"]
pub(super) mod group;

#[path = "preview_eval_batch_items.rs"]
mod items;

#[path = "preview_eval_batch_join.rs"]
pub(super) mod join;

#[path = "preview_eval_batch_kept.rs"]
pub(super) mod kept;

#[path = "preview_eval_batch_leading.rs"]
pub(super) mod leading;
#[path = "preview_eval_batch_lists.rs"]
mod lists;

#[path = "preview_eval_batch_pages.rs"]
mod pages;

#[path = "preview_eval_batch_over.rs"]
mod over;

#[path = "preview_eval_batch_places.rs"]
mod places_of;

#[path = "preview_eval_batch_ranges.rs"]
pub(super) mod ranges;

#[path = "preview_eval_batch_regions.rs"]
mod regions;
#[cfg(test)]
pub(super) use {group::most_passes, regions::parts_made};

#[path = "preview_eval_batch_rows.rs"]
mod rows;

#[path = "preview_eval_batch_sets.rs"]
mod sets;

#[path = "preview_eval_batch_shared.rs"]
mod shared;

#[path = "preview_eval_batch_single.rs"]
mod single;
#[path = "preview_eval_batch_standing.rs"]
pub(super) mod standing;
#[cfg(test)]
pub(super) use single::single_hits;

#[path = "preview_eval_batch_stream.rs"]
mod stream;

#[path = "preview_eval_batch_met.rs"]
mod met;

#[path = "preview_eval_batch_members.rs"]
pub(super) mod members;

#[path = "preview_eval_batch_kinds.rs"]
mod kinds;
#[path = "preview_eval_batch_two_limits.rs"]
mod two_limits;
#[path = "preview_eval_batch_window.rs"]
mod window;

#[path = "preview_eval_batch_onepass.rs"]
pub(super) mod onepass;

#[path = "preview_eval_batch_order.rs"]
mod order;
#[path = "preview_eval_batch_tables.rs"]
mod tables;

/// Whether a filter on `of` is one of the columns `cols` alone.
pub(super) fn within<'c>(mut of: impl ExactSizeIterator<Item = &'c ColId>, cols: &HashSet<ColId>) -> bool {
    of.len() > 0 && of.all(|c| cols.contains(c))
}

#[cfg(test)]
mod deep_tests {
    use super::super::super::stack::parts_of;
    use super::*;

    /// A calculation item applied within itself makes a frame in another thousands of times over: the rows of the first are found
    /// from the last, and all are let go of, on the stack of any thread.
    #[test]
    fn frames_one_in_another_do_not_fill_the_stack() {
        let ctx = Rc::new(Ctx::default());
        let top = Frame::new(3, None, Rc::clone(&ctx));
        let mut last = Rc::clone(&top);
        for i in 0..200_000 {
            // (some rows of the one around now and then)
            let some = (i % 50_000 == 7).then(|| Arc::new(vec![2, 0, 1]));
            last = Frame::new(3, Some((last, some)), Rc::clone(&ctx));
        }
        let Ok(Some(map)) = Frame::map(&last, &top) else {
            panic!("no rows");
        };
        // (turned round four times)
        assert_eq!(*map, vec![2, 0, 1]);
        drop(last);
        assert_eq!(Rc::strong_count(&top), 1);
    }

    /// The same where a frame is held by the filters of the next alone, as an item that filters makes them.
    #[test]
    fn frames_held_by_filters_do_not_fill_the_stack() {
        let top = Frame::new(1, None, Rc::default());
        let mut last = Rc::clone(&top);
        for _ in 0..200_000 {
            let by = By {
                col: 0,
                at: last,
                codes: Arc::default(),
                none: None,
                cols: None,
                from: None,
                parts: None,
            };
            let ctx = Ctx {
                by: vec![by],
                ..Ctx::default()
            };
            last = Frame::new(1, None, Rc::new(ctx));
        }
        drop(last);
        assert_eq!(Rc::strong_count(&top), 1);
    }

    /// The same where a comparison with a value of each row holds it, beside the frame it comes from.
    #[test]
    fn frames_held_by_comparisons_do_not_fill_the_stack() {
        let top = Frame::new(1, None, Rc::default());
        for comes_from in [false, true] {
            let mut last = Rc::clone(&top);
            for _ in 0..200_000 {
                let when = When {
                    col: 0,
                    op: ">",
                    at: Rc::clone(&last),
                    test: Arc::new(|_| Ok(V::Blank)),
                    value: Column::constant(V::Num(0.0)),
                };
                let ctx = Ctx {
                    when: vec![when],
                    ..Ctx::default()
                };
                last = Frame::new(1, comes_from.then_some((last, None)), Rc::new(ctx));
            }
            drop(last);
            assert_eq!(Rc::strong_count(&top), 1);
        }
    }

    /// The same where the frame it comes from is under the same filters, as a row that adds none: the two go together, and the
    /// filters with the last of them. They went by calls, a frame in another, past the end of the stack: Windows then wrote over
    /// what is below it (G1195).
    #[test]
    fn frames_under_the_same_filters_as_the_one_around_do_not_fill_the_stack() {
        let asked = || {
            let top = Frame::new(1, None, Rc::default());
            let mut last = Rc::clone(&top);
            for _ in 0..100_000 {
                let by = By {
                    col: 0,
                    at: last,
                    codes: Arc::default(),
                    none: None,
                    cols: None,
                    from: None,
                    parts: None,
                };
                let ctx = Rc::new(Ctx {
                    by: vec![by],
                    ..Ctx::default()
                });
                let around = Frame::new(1, None, Rc::clone(&ctx));
                last = Frame::new(1, Some((around, None)), ctx);
            }
            drop(last);
            Rc::strong_count(&top)
        };
        let small = std::thread::Builder::new().stack_size(256 << 10);
        assert_eq!(small.spawn(asked).unwrap().join().unwrap(), 1);
    }

    /// A hundred thousand of them, each held by the next in every way one is, are let go of on a stack of 256 KiB, no other part
    /// of it taken: when they end, and while a stopped question unwinds.
    #[test]
    fn frames_held_in_every_way_are_let_go_of_by_turns() {
        let one = || Tables {
            rel: Rel {
                n: 1,
                cols: Vec::new(),
                model: None,
            },
            cell: None,
            count: 1,
            of: None,
            err: None,
            order: Order::Same,
        };
        let by = |at: &Rc<Frame>| By {
            col: 0,
            at: Rc::clone(at),
            codes: Arc::default(),
            none: None,
            cols: None,
            from: None,
            parts: None,
        };
        let chain = move |top: &Rc<Frame>| {
            let mut last = Rc::clone(top);
            for i in 0..100_000 {
                let (mut ctx, mut up, mut shown, mut after) = (Ctx::default(), None, None, None);
                match i % 5 {
                    0 => up = Some((Rc::clone(&last), None)),
                    1 => shown = Some((Rc::clone(&last), one(), 0)),
                    2 => after = Some(back::Applied::of(&last, HashSet::new())),
                    3 => ctx.by.push(By {
                        parts: Some(Rc::new(vec![Part::By(by(&last))])),
                        ..by(top)
                    }),
                    _ => ctx.by.push(by(&last)),
                }
                let made = Frame::after(Frame::showing(1, up, Rc::new(ctx), shown), after);
                if i % 7 == 0 {
                    made.maps.borrow_mut().push((last, None));
                }
                last = made;
            }
            last
        };
        let asked = move || {
            let top = Frame::new(1, None, Rc::default());
            let last = chain(&top);
            let ((), ended, _) = parts_of(|| drop(last));
            let last = chain(&top);
            let (stopped, all, unwinding) = parts_of(|| {
                pool::stoppable(pool::Stop::when(|| true), || {
                    let _held = last;
                    pool::look();
                })
            });
            assert_eq!(stopped, Err(pool::Stopped));
            assert_eq!(Rc::strong_count(&top), 1);
            (ended, all, unwinding)
        };
        let small = std::thread::Builder::new().stack_size(256 << 10);
        let taken = small.spawn(asked).unwrap().join().unwrap();
        assert_eq!(taken, (0, 0, 0), "parts taken");
    }
}

#[cfg(test)]
thread_local! {
    /// The joins whose longer side was looked for among the texts of the shorter.
    pub(super) static AMONG: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod halves_tests {
    use super::*;

    /// Two halves of a column that hold codes of the same values are joined as codes; of others, as values. Each row is what
    /// it was.
    #[test]
    fn halves_of_the_same_few_values_stay_codes() {
        let coded = |values: &[f64], codes: &[u32]| {
            let all: Vec<V> = values.iter().map(|x| V::Num(*x)).collect();
            let of = Column::of(Data::Vals(Arc::new(all)));
            let dict = Dict::Own(Arc::new(of), values.len(), false);
            Column::of(Data::Coded(dict, Arc::new(codes.to_vec())))
        };
        let first = coded(&[2.0, 4.0, 0.0], &[2, 0]);
        for (second, stays) in [
            (coded(&[2.0, 4.0, 0.0], &[1, 1, 2]), true),
            (coded(&[2.0, 5.0, 0.0], &[1, 1, 2]), false),
            (coded(&[2.0, 4.0, -0.0], &[1, 1, 2]), false),
            (coded(&[2.0, 4.0], &[1, 1, 0]), false),
        ] {
            let made = one_then_other(&first, &second, 5);
            assert_eq!(matches!(made.data, Data::Coded(..)), stays);
            let rows: Vec<V> = (0..5).map(|i| made.get(i).into_owned()).collect();
            let want = (0..2).map(|i| first.get(i).into_owned());
            let want: Vec<V> = want.chain((0..3).map(|i| second.get(i).into_owned())).collect();
            assert_eq!(rows, want);
        }
    }

    /// G960: two halves of texts that several rows have are joined as one of each text and a number for each row, whatever holds the
    /// halves; texts of one row each, and halves with anything else, are not. Each row is what it was.
    #[test]
    fn halves_of_repeated_texts_hold_each_once() {
        let text = |t: &str| match t {
            "" => V::Blank,
            t => V::Text(t.to_string()),
        };
        let written = |of: &[&str]| Column::of(Data::Vals(Arc::new(of.iter().map(|t| text(t)).collect())));
        let coded = |values: &[&str], codes: &[u32]| {
            let dict = Dict::Own(Arc::new(written(values)), values.len(), false);
            Column::of(Data::Coded(dict, Arc::new(codes.to_vec())))
        };
        let eight = |t: &str| {
            Column::of(Data::Vals(Arc::new(
                (0..8).map(|i| text(&format!("{t}{i}"))).collect(),
            )))
        };
        let numbers = Column::of(Data::Vals(Arc::new(vec![V::Num(1.0); 8])));
        let few = ["red", "", "Red", "red", "red", "", "Red", "red"];
        for (first, second, texts) in [
            (written(&few), written(&few), Some(3)),
            (coded(&["red", "blue"], &[0; 8]), written(&["blue"; 8]), Some(2)),
            (
                coded(&["a", "b", "c"], &[2; 8]),
                coded(&["c", "a"], &[0, 1, 0, 1, 0, 1, 0, 1]),
                Some(2),
            ),
            (eight("x"), eight("y"), None),
            (written(&few), numbers, None),
        ] {
            let made = texts_of_halves(&first, &second, 16, &|_| Ok(())).ok().flatten();
            assert_eq!(made.as_ref().map(|(t, _)| t.len()), texts);
            for (i, code) in made.iter().flat_map(|(_, codes)| codes.iter().enumerate()) {
                let was = if i < 8 { first.get(i) } else { second.get(i - 8) };
                let held = made.as_ref().and_then(|(t, _)| t.get(*code as usize));
                assert_eq!(held, Some(&*was), "row {i}");
            }
        }
        // (refused as they grow, where there is no memory for more)
        let made = texts_of_halves(&written(&few), &written(&few), 16, &|_| refuse("no memory"));
        assert!(matches!(made, Err(Stop::Refused("no memory"))));
    }
}
