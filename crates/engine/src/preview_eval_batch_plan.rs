//! The plan of a question evaluated by blocks (`docs/dev/engine.md`, "Planning, then running"): one translation of
//! the parsed DAX,
//! names resolved, into scalars ([`X`]) and tables ([`T`]) whose operators run once for all the rows and cells
//! that ask. What is not one of them refuses the whole question here, before any data is read.
//!
//! Role: parse dax-expression query

use bicraft_env::seams::Seam;
use bicraft_model::NameCase;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use bicraft_dax::ast::Expr;
use bicraft_model::DataType;
use bicraft_scan::pool;

use super::super::calc::Applies;
use super::super::context::Every;
use super::super::currency::Kind;
use super::super::stack::roomy_in;
use super::super::storage::blocks::stops;
use super::super::storage::word_argument;
use super::super::tables::{
    alternate, arithmetic_type, chooses, given_type, is_amount, is_blank_call, is_number, merges,
    number_kind, pairs, quotient_of, says_nothing, types_of_union,
};
use super::super::values::of_given;
use super::super::{
    Agg, Bind, ColId, Engine, Env, FCtx, Fail, Interval, MAX_EXPR_DEPTH, MeasureDef, Scope, TCol, Tab, TabId,
    V, agg_function, arg, descends, keyword, lineage_at, may_stand_in, reads_data, to_date_args, truth,
};
use super::cols::{Column, Data, Wrong, computed};
use super::func::{
    Kernel, Known, arithmetic, bridged, comparison, difference, division, joined as either, kernel, listed,
    listed_together, of_type, one_after_the_other, path_type_told, turned_in_a_column, turned_to, unary,
};
use super::text::Op;
use super::{Out, Stop, refuse, undone};
pub(super) use functions::{Flat, Given, Gives, Joined, Only, Over, Rowful, Side, Whole};
use refer::{is_balance, of_dates};

/// A row context: the rows of one table being iterated.
pub(super) type Rows = usize;
/// A variable.
pub(super) type Slot = usize;
/// How many of both there are; the iterators whose values are whole numbers by their expression; those that the store may
/// be asked for whole; whether a relationship is turned on or off.
pub(super) type Numbered = (usize, HashSet<Rows>, HashMap<Rows, Rc<Expr>>, bool);

/// How deep the walks over one expression go: past what the parser takes.
const MAX_DEPTH: usize = 2 * bicraft_dax::MAX_DEPTH + 8;
/// Most values of a column read to know whether one is a whole number that no double holds.
const FEW_VALUES: usize = 1 << 12;
/// How many expressions are translated for a question before each measure is translated once, whoever reads it.
const SHARED: Seam = Seam::new("batch::plan::SHARED", 1 << 15);
/// How many measures deep one is translated once, whoever reads it: two that read the two before them each time are thousands of
/// expressions a few levels down, and what they give is kept there (`Run::deep`).
const NESTED: Seam = Seam::new("batch::plan::NESTED", 8);
/// The same of one that reads others and was translated [`OFTEN`] times: measures that each read the one before twice.
const NESTED_AGAIN: Seam = Seam::new("batch::plan::NESTED_AGAIN", 4);
const OFTEN: u32 = 8;
/// Expressions translated between two looks at the time.
const LOOKED: usize = 16;
/// Most expressions translated for a question, those of each measure again wherever it is read.
const MOST_READ: Seam = Seam::new("batch::plan::MOST_READ", 1 << 20).among(&[1 << 20]);
/// The most operands of a chain that are each an operator over those before.
const LONG: Seam = Seam::new("batch::plan::LONG", 64);

/// A scalar in each row of a frame.
pub(super) enum X {
    Const(V),
    /// What the evaluator says is an error before it reads a row.
    Raised(Wrong),
    /// A column of a row context.
    Row(Rows, usize),
    /// A column of the model that the rows of a table lead to.
    Related(Rows, ColId),
    Slot(Slot),
    Let(Vec<(Slot, Bound)>, Box<X>),
    /// A function of values.
    Fun(Kernel, Vec<X>),
    /// A function of texts or of the parts of a date, computed with what is around it (`preview_eval_batch_text.rs`).
    Text(Op, Vec<X>),
    /// A comparison or a sum, by its operator.
    Cmp(&'static str, Kernel, Box<[X; 2]>),
    /// Arithmetic with a side whose type depends on the calculation items its measures are under.
    Under(Rc<Typed>, Box<[X; 2]>),
    /// A function without a kernel, asked value by value: the call, its variables, their values.
    Asked(Rc<Question>, Vec<X>),
    /// The value of a measure, whose name an error may tell.
    Named(Rc<str>, Box<X>),
    If(Box<[X; 3]>),
    /// `&&` (`true`) or `||`: the second is read where the first does not settle it.
    Both(bool, Box<[X; 2]>),
    /// The first value that is not blank.
    First(Vec<X>),
    /// `IFERROR`: the second where the first is an error.
    Caught(Box<X>, Box<X>),
    /// `ISERROR`.
    Fails(Box<X>),
    /// Whether it is blank.
    Blank(Box<X>),
    /// An aggregation of a column in the filter context.
    Agg(Agg, ColId),
    Calc(Rc<Calc>, Box<X>),
    /// The number of rows of a table.
    Count(Box<T>),
    /// Whether a table has no row.
    Empty(Box<T>),
    /// Whether values are together a row of a table's.
    In(Vec<X>, Box<T>),
    /// An aggregation of an expression in each row of a table.
    Iter(&'static str, Box<T>, Rows, Box<X>),
    /// The one value of a table of one column, else the other.
    Lone(Box<T>, Box<X>),
    /// Whether a table has one row.
    One(Box<T>),
    Rank(Box<Ranked>),
    /// `RANK.EQ`.
    Stands(Box<Stands>),
    /// `RANK` (`Some(true)`: `DENSE`), or `ROWNUMBER`: the place of the current row among those of a table.
    Window(Box<windows::Placed>, Option<bool>),
    /// The value of a table of one column and at most one row.
    Sole(Box<T>),
    /// Whether the cells are told by this column at their level (`ISINSCOPE`).
    Scoped(ColId),
    /// Whether a filter is on one of these columns.
    Filtered(HashSet<ColId>),
    /// A measure of a model that has calculation groups, or its format string: the expression is that of the item
    /// each row is under.
    Referred(usize),
    Format(usize),
    /// The values of an expression over the rows of a table, read in their order.
    Listed(Box<Ordered>),
    /// A number drawn anew for each row (`RAND`).
    Random,
    /// Whether a filter reaches a table (`ISCROSSFILTERED`).
    Crossed(TabId),
    /// A function of whole tables.
    Over(Box<Over>),
}

/// `CONCATENATEX`, or a function of the place of values among others.
pub(super) struct Ordered {
    pub(super) read: Read,
    pub(super) table: T,
    pub(super) rows: Rows,
    pub(super) body: X,
    /// `true`: from the largest.
    pub(super) keys: Vec<(X, bool)>,
    /// What stands between the texts, or the place asked for.
    pub(super) with: Option<X>,
    pub(super) order: InOrder,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Read {
    Joined,
    /// `MEDIANX`, `PERCENTILEX.INC` or `PERCENTILEX.EXC`.
    Nth(&'static str),
    /// A statistic whose last digits depend on the order the values are added in.
    Statistic(&'static str),
}

/// The order the evaluator goes through the rows of a table in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum InOrder {
    Rows,
    /// Of the codes of its one column.
    Codes,
    NotTold,
}

/// What a set is of two tables, or more.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SetOf {
    Union,
    Both,
    Without,
}

/// A measure, and what calculation groups may make of it: each expression translated once, whoever refers to it.
pub(super) struct Referred {
    pub(super) def: Rc<MeasureDef>,
    /// [`Planner::shown`] where it is read, and [`Planner::pairs`].
    pub(super) shown: bool,
    pub(super) pairs: bool,
    written: Vec<(Which, Written)>,
}

impl Referred {
    pub(super) fn of(&self, which: Which) -> Option<&Written> {
        self.written.iter().find(|(w, _)| *w == which).map(|(_, x)| x)
    }
}

/// An expression of a measure: its own, that of an item (by its group), their format strings.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Which {
    Body,
    Item(usize, Applies),
    Own,
    Format(usize, Applies),
}

/// An expression translated, or why it is not: told only where a row needs it.
pub(super) enum Written {
    Made(X),
    Refused(&'static str),
    Failed(Fail),
}

/// `SUMMARIZECOLUMNS`.
pub(super) struct Cells {
    pub(super) groups: Vec<ColId>,
    pub(super) filters: Vec<Same>,
    /// Those `ALLSELECTED` goes back to, where some are `NONVISUAL`.
    pub(super) visual: Option<Vec<Same>>,
    pub(super) levels: Vec<Level>,
    /// For each flag of a subtotal, the first of the columns it tells.
    pub(super) flags: Vec<usize>,
    pub(super) values: Vec<X>,
    /// The values as they are written, and those under `IGNORE`.
    pub(super) written: Vec<Expr>,
    pub(super) ignored: Vec<bool>,
    /// A filter is `ALLSELECTED`, in the rows of an iterator: it goes back to these.
    pub(super) goes_back: bool,
}

impl Cells {
    /// Whether it is one level, each of whose values keeps a cell.
    pub(super) fn alone(&self) -> bool {
        let one = matches!(self.levels.as_slice(), [l] if l.rolled.is_empty() && l.filters.is_empty());
        one && self.flags.is_empty() && !self.ignored.contains(&true)
    }
}

/// A level of subtotals: the columns it rolls up, by their places, and its own filters.
pub(super) struct Level {
    pub(super) rolled: Vec<usize>,
    pub(super) filters: Vec<Same>,
}

/// A function of dates.
pub(super) struct Dates {
    pub(super) up: String,
    pub(super) col: ColId,
    /// The dates it reads.
    pub(super) of: Option<T>,
    /// The bounds of a period, and its number of intervals.
    pub(super) args: Vec<X>,
    pub(super) shift: (i64, Interval),
    pub(super) year_end: (i64, i64),
    /// The number of intervals, and the last day of the year, where they are not constants.
    pub(super) count: Option<X>,
    pub(super) end: Option<X>,
}

/// What tells the types of the sides of `op` once the calculation items are known: their expressions, and what is around.
pub(super) struct Typed {
    pub(super) op: &'static str,
    pub(super) sides: [Expr; 2],
    /// Where the left side is a long chain, `sides` has its first operand, and these are the ones after, up to `upto`.
    pub(super) chain: Rc<Vec<(&'static str, Expr)>>,
    pub(super) upto: usize,
    /// Of a function that gives one of several results: its name and them all, the value being the one at `upto`.
    pub(super) results: Option<(String, Rc<Vec<Expr>>)>,
    pub(super) scope: Vec<TCol>,
    pub(super) env: Env,
    pub(super) selected: Option<Rc<MeasureDef>>,
    /// The rows around that filter a calculation group.
    pub(super) at: Rc<Calc>,
}

/// A table that is a filter of `CALCULATE`.
pub(super) struct Kept {
    pub(super) table: T,
    pub(super) keeps: Keeps,
    pub(super) keep: bool,
    /// Whether a filter on the key of a table of dates takes away those on its other columns, as an argument of `CALCULATE` does.
    pub(super) dates: bool,
}

/// `SUMMARIZE` whose values are made of the rows of each group.
pub(super) struct Summed {
    pub(super) source: T,
    pub(super) rows: Rows,
    /// The columns of the groups, those rolled up blank.
    pub(super) by: Vec<X>,
    /// The rows of the current group, and its columns as a row.
    pub(super) slot: Slot,
    pub(super) own: Rows,
    pub(super) values: Vec<X>,
}

/// What the rows of a table given as a filter tell.
pub(super) enum Keeps {
    /// Nothing: it has no column of the model.
    Nothing,
    /// The values of the column at a place.
    Column(usize, ColId),
    /// The rows of a table of the model.
    Rows(TabId),
    /// The values together of several columns of one table.
    Several(TabId, Vec<(usize, ColId)>),
    /// Those of columns of several tables.
    Across(Vec<(usize, ColId)>),
}

/// A call whose arguments are variables, their names, and the types of what they stand for.
pub(super) struct Question {
    pub(super) call: Expr,
    pub(super) names: Vec<String>,
    pub(super) types: Vec<Option<DataType>>,
}

/// `RANKX`.
pub(super) struct Ranked {
    pub(super) table: T,
    pub(super) rows: Rows,
    pub(super) body: X,
    pub(super) value: X,
    pub(super) asc: bool,
    pub(super) dense: bool,
}

/// `RANK.EQ`: the place of a value among those of a column of the model.
pub(super) struct Stands {
    pub(super) col: ColId,
    pub(super) value: X,
    /// Whether the least is first: a number for a truth.
    pub(super) asc: X,
}

pub(super) enum Bound {
    X(X),
    T(Rc<T>),
}

/// Whether the operator of an [`X::Cmp`] is a comparison, not a sum or a product.
pub(super) fn compares(op: &str) -> bool {
    matches!(op, "=" | "==" | "<>" | "<" | "<=" | ">" | ">=")
}

/// A row context that becomes filters: its columns that are the model's, or the table it is a row of.
#[derive(Clone)]
pub(super) struct Turned {
    pub(super) rows: Rows,
    pub(super) cols: Vec<(usize, ColId)>,
    pub(super) model: Option<TabId>,
}

/// A filter argument that is one for every row.
#[derive(Clone)]
pub(super) struct Same {
    pub(super) written: Expr,
    /// Besides the filters there are.
    pub(super) keep: bool,
    /// Its table, with its columns; `None`: it takes filters away, or turns a relationship on.
    pub(super) table: Option<Rc<(T, Vec<TCol>)>>,
    /// It reads nothing that is not the same for the whole question.
    pub(super) alone: bool,
    /// A filter of `SUMMARIZECOLUMNS` whose variables are all the query's: the filters around are what else it reads.
    pub(super) of_query: bool,
    /// Of a function of dates over a calendar: the columns whose filters it replaces.
    pub(super) frees: Option<HashSet<ColId>>,
}

impl Same {
    /// Whether it may be a filter on several columns.
    fn is_of_pairs(&self) -> bool {
        let table = self.table.as_deref();
        table.is_some_and(|(_, cols)| cols.iter().filter(|c| c.lin.is_some()).count() > 1)
    }

    pub(super) fn modifier(written: Expr) -> Same {
        Same {
            written,
            keep: false,
            table: None,
            alone: true,
            of_query: false,
            frees: None,
        }
    }
}

/// What `CALCULATE` does to the filter context.
#[derive(Default)]
pub(super) struct Calc {
    /// The row contexts that become filters, outermost first.
    pub(super) rows: Vec<Turned>,
    /// They are those of a group of rows that the filters there show: a filter on more columns than its own stays.
    pub(super) of_group: bool,
    /// Its filters are the rows of a group, written by nobody: `ALLSELECTED` does not keep them.
    pub(super) unwritten: bool,
    /// The filter arguments that read no row and no cell.
    pub(super) same: Vec<Same>,
    /// Columns that are (`==`) a value of the row, with that comparison (`true`: besides the filters there are).
    pub(super) set: Vec<(ColId, Kernel, X, bool)>,
    /// Columns compared with a value of the row, by the operator given.
    pub(super) when: Vec<(ColId, Test, X, bool)>,
    /// Tables that depend on the row.
    pub(super) kept: Vec<Kept>,
    /// `ALLSELECTED` in the rows of an iterator: the columns whose filters go back to those around it (`None`: all).
    pub(super) selected: Vec<Option<HashSet<ColId>>>,
    /// Columns of dates that a function over a calendar gives: a filter on one leaves the rest of its table filtered.
    pub(super) tagged: Vec<ColId>,
    /// The place among the arguments of the first of `same`, and of each of `set`, `when` and `kept`: the first that
    /// fails is the one whose error is told.
    pub(super) places: Places,
    /// What is calculated, by the rows of the one table it is filtered by, where that is of columns of several tables.
    pub(super) by_pair: Option<Box<ByPair>>,
    /// The values of a column that the rows of a table meet, where that table is the one filter and they are counted.
    pub(super) met: Option<Box<Met>>,
}

/// How many values of a column of another table the rows of a table lead to: `CALCULATE(DISTINCTCOUNT(Product[Color]), Sales)`.
pub(super) struct Met {
    pub(super) home: TabId,
    pub(super) col: ColId,
    /// The same counted among the rows: `COUNTROWS(SUMMARIZE(Sales, Product[Color]))`.
    pub(super) of: X,
}

impl Calc {
    /// Whether an argument may set a filter on several columns.
    fn sets_pairs(&self) -> bool {
        let several = |k: &Kept| !matches!(k.keeps, Keeps::Nothing | Keeps::Column(..));
        self.kept.iter().any(several) || self.same.iter().any(Same::is_of_pairs)
    }

    /// Whether an argument sets a filter, takes one away or turns a relationship on: any but `ALLSELECTED`.
    fn writes(&self) -> bool {
        let goes_back = |s: &Same| {
            s.table.is_none()
                && matches!(&s.written, Expr::Call { name, .. } if name.eq_ignore_ascii_case("ALLSELECTED"))
        };
        !(self.set.is_empty()
            && self.when.is_empty()
            && self.kept.is_empty()
            && self.same.iter().all(goes_back))
    }
}

/// An aggregation under a table of columns of several tables: that of each of its rows, taken together. A row of the table
/// aggregated has one value of each of these columns, so it is in one of them at most.
pub(super) struct ByPair {
    pub(super) home: TabId,
    pub(super) cols: Vec<ColId>,
    pub(super) of: X,
}

#[derive(Default)]
pub(super) struct Places {
    pub(super) same: usize,
    pub(super) set: Vec<usize>,
    pub(super) when: Vec<usize>,
    pub(super) kept: Vec<usize>,
}

/// A comparison of a column with a value, by its operator.
pub(super) type Test = (&'static str, Kernel);

/// A table for each row of a frame.
pub(super) enum T {
    /// The rows of a table that the filters show (`true`: with the one unmatched rows lead to).
    Model(TabId, bool),
    /// The values of a column in the filter context (`true`: with the blank of the unmatched rows).
    Values(ColId, bool),
    /// What `ALL`, or one like it, gives: it reads neither a row nor the filter context.
    Fixed(&'static str, Every),
    /// Rows of constants.
    Made(Rc<Tab>),
    Slot(Slot),
    Let(Vec<(Slot, Bound)>, Box<T>),
    Filter(Box<T>, Rows, Vec<X>),
    /// The table's columns (`true`), then the ones made.
    Select(Box<T>, Rows, bool, Vec<X>),
    Distinct(Box<T>),
    /// The first table, or the second where that is an error in some row.
    Instead(Box<[T; 2]>),
    /// The first of the rows that are the same on these columns.
    First(Box<T>, Vec<usize>),
    /// The rows of the levels of a `ROLLUP`, whose number the column at the last place tells, sorted in each level: by these
    /// columns in turn, each value at the place where the rows first have it (Desktop 2.160).
    Leveled(Box<T>, Vec<usize>, usize),
    /// The table, then the place of each row among those of its table.
    Numbered(Box<T>),
    /// A table with subtotals: after its columns, some that tell the level of each row. Only a reader that knows of levels meets it
    /// ([`Planner::leveled`]).
    Levels(Box<T>, ByLevel),
    /// By some of its columns; the rows of each group are the table of the slot.
    Group(Box<T>, Vec<usize>, Slot, Vec<X>),
    Summed(Box<Summed>),
    Window(Box<windows::Placed>, Box<windows::Pick>),
    /// The first rows by the keys (`true`: from the largest).
    Top(Box<X>, Box<T>, Rows, Vec<(X, bool)>),
    /// The rows of `TOPNSKIP`.
    Page(Box<Paged>),
    Cross(Vec<T>),
    /// (`true`: a column that is none of the model's, whose texts have one spelling)
    Set(SetOf, Vec<T>, Vec<bool>),
    /// The rows of the first with those the second has for each (`true`: with one of blanks where it has none).
    Each(Box<T>, Rows, Box<T>, bool),
    Calc(Rc<Calc>, Box<T>),
    Cells(Box<Cells>),
    Dates(Box<Dates>),
    /// The table under the filters around the innermost iterator, its rows among them (`ALLSELECTED`), and the columns named where
    /// [`Planner::pairs`] says that a filter on some of them and on others may be around.
    Shown(Box<T>, Option<Rc<HashSet<ColId>>>),
    One(Vec<X>),
    /// The table where some of the filters around it alone are left.
    Under(Only, Box<T>),
    /// The table a function of whole tables gives.
    Over(Box<Over>),
    /// `NATURALINNERJOIN` and `NATURALLEFTOUTERJOIN`.
    Joined(Box<Joined>),
}

/// `take` rows of a table after the first `skip` by the keys (`true`: from the largest).
pub(super) struct Paged {
    pub(super) take: X,
    pub(super) skip: X,
    pub(super) table: T,
    pub(super) rows: Rows,
    pub(super) keys: Vec<(X, bool)>,
    /// The rows that tie with the last one on the keys come along, and none can be skipped.
    pub(super) tied: bool,
    /// No row comes along, not even one like the last in every column.
    pub(super) exact: bool,
}

/// Which columns of a table with subtotals its own expressions read, and whether they read more: its reader then sees every
/// row, else one for each value of the columns read and level (`preview_eval_levels.rs`).
#[derive(Clone)]
pub(super) struct ByLevel {
    pub(super) read: Vec<bool>,
    pub(super) whole: bool,
    /// How many columns tell the level.
    pub(super) by: usize,
}

/// The columns of a table, and the types of their values as far as they are known.
#[derive(Clone)]
pub(super) struct Shape {
    pub(super) cols: Vec<TCol>,
    pub(super) model: Option<TabId>,
}

/// Whether a value is a whole number by its type, or that the calculation items its measures are under say so.
enum Told {
    Now(Option<bool>),
    Later,
}

struct Context {
    rows: Rows,
    shape: Shape,
    /// The columns a subtotal rolls up: they filter nothing.
    rolled: Vec<ColId>,
}

fn turned(c: &Context) -> Turned {
    let cols = c.shape.cols.iter().enumerate();
    Turned {
        rows: c.rows,
        cols: (cols.filter_map(|(i, x)| Some((i, x.lin?))))
            .filter(|(_, x)| !c.rolled.contains(x))
            .collect(),
        model: c.shape.model,
    }
}

#[derive(Clone)]
enum Var {
    /// A value (`true`: a decimal number by its expression, where that must be told from a whole one).
    X(Slot, bool),
    /// A constant (`true`: it reads no data, and is compared as one).
    Const(V, bool),
    T(Slot, Shape, Option<ByLevel>),
}

pub(super) struct Planner<'p, 'c, 'a> {
    pub(super) eng: &'p mut Engine<'c, 'a>,
    known: Known,
    contexts: Vec<Context>,
    vars: Vec<(String, Var)>,
    /// The variables of the query that a filter may read, as constants or as tables, and how many of `vars` are the query's.
    env: Env,
    of_query: usize,
    next: usize,
    depth: usize,
    /// The expressions translated so far.
    read: usize,
    /// The table whose rows are the current group's.
    group: Option<(Slot, Shape)>,
    /// The columns made so far, by their names in lower case: whether a value of another number type may stand in one.
    stand_ins: HashMap<String, bool>,
    /// `ALLSELECTED` restores what is known here.
    shown: bool,
    /// A filter around may be on several columns: `ALLSELECTED` of some of them leaves it whole, and as a table has the rows it
    /// leaves in each cell (`preview_eval_apart.rs`).
    pairs: bool,
    /// The iterators whose values are whole numbers by their expression.
    whole: HashSet<Rows>,
    /// The iterators over the rows of a table whose expression, or whose condition, reads the row alone: the call, or the
    /// condition, as it is written.
    asked: HashMap<Rows, Rc<Expr>>,
    /// A `CALCULATE` turns a relationship on or off.
    turns: bool,
    /// The measures read, in a model that has calculation groups, and the one an item is translated for.
    items: Vec<Referred>,
    selected: Option<Rc<MeasureDef>>,
    /// The measures whose expressions are being translated, each in the one before.
    measuring: Vec<Rc<MeasureDef>>,
    /// How many times each measure was translated, by the address of its definition.
    times: HashMap<usize, u32>,
    /// The calculation groups, a bit each, whose items apply to no measure of the expression at hand.
    settled: u64,
    /// The columns of the tables iterated.
    pub(super) iterated: Vec<(Rows, Shape)>,
    /// `ALLSELECTED` is read in the rows of one of them.
    pub(super) goes_back: bool,
    /// The table planned is the one a window function goes by where it names none ([`Every::Clauses`]).
    pub(super) by_clauses: bool,
    /// How many `FIRSTNONBLANK` or its like are around.
    pub(super) chosen: usize,
    /// A column was read that no row has.
    missed: bool,
    /// The columns the groups of each `SUMMARIZE` around are by, those the level being made rolls up, and the number of its rows.
    rolled: Vec<(Vec<ColId>, Vec<ColId>, Rows)>,
    /// What is translated is a measure that others refer to.
    referring: bool,
    /// A table is being written a second time, for [`ByPair`].
    pairing: bool,
    /// The type that the last function that chooses gives ([`Planner::of_one_type`]).
    given: Option<Option<DataType>>,
    /// How many results were turned into the type of their expression so far.
    turned: usize,
}

impl<'p, 'c, 'a> Planner<'p, 'c, 'a> {
    pub(super) fn new(eng: &'p mut Engine<'c, 'a>, known: Known, env: Env) -> Self {
        let pairs = eng.outer.filters.iter().any(|f| f.cols.len() > 1);
        Planner {
            eng,
            pairs,
            known,
            contexts: Vec::new(),
            vars: Vec::new(),
            env,
            of_query: 0,
            next: 0,
            depth: 0,
            read: 0,
            group: None,
            stand_ins: HashMap::new(),
            shown: true,
            whole: HashSet::new(),
            asked: HashMap::new(),
            turns: false,
            items: Vec::new(),
            selected: None,
            measuring: Vec::new(),
            settled: 0,
            iterated: Vec::new(),
            goes_back: false,
            by_clauses: false,
            times: HashMap::new(),
            missed: false,
            rolled: Vec::new(),
            referring: false,
            chosen: 0,
            pairing: false,
            given: None,
            turned: 0,
        }
    }

    /// What was numbered.
    pub(super) fn made_of(self) -> Numbered {
        (self.next, self.whole, self.asked, self.turns)
    }

    /// Whether a variable has this name.
    pub(super) fn names_a_variable(&self, name: &str) -> bool {
        self.var(name).is_some() || self.env.iter().any(|(n, _)| n.same_name(name))
    }

    /// `e` in the rows of the table `t`, which are those of the number given.
    pub(super) fn in_rows_of(&mut self, t: TabId, e: &Expr) -> Out<(Rows, X)> {
        let shape = self.model_shape(t);
        self.within(&shape, |p| p.scalar(e))
    }

    /// The values of `es` in a row of a table whose columns are `cols`.
    pub(super) fn in_rows_with(&mut self, cols: &[TCol], es: &[&Expr]) -> Out<(Rows, Vec<X>)> {
        let shape = Shape {
            cols: cols.to_vec(),
            model: None,
        };
        self.within(&shape, |p| es.iter().map(|e| p.scalar(e)).collect())
    }

    /// The value of `e` where nothing is around.
    pub(super) fn alone_value(&mut self, e: &Expr) -> Out<X> {
        self.scalar(e)
    }

    /// A value that is an error wherever it is read.
    pub(super) fn error(f: Fail) -> Out<X> {
        Ok(X::Raised(super::cols::carried(f)?))
    }

    /// The value of a visual's field in a cell.
    pub(super) fn item(&mut self, of: &super::callers::Item) -> Out<X> {
        match of {
            super::callers::Item::Measure(def) => self.measure(def),
            super::callers::Item::Agg(agg, c) => Ok(X::Agg(*agg, *c)),
            super::callers::Item::Format(def) => self.format_of(def),
        }
    }

    /// The variables of a scope around, whose values are known already: the tables among them, to be defined.
    pub(super) fn take_vars(&mut self, env: &Env) -> Out<Vec<(Slot, Bound)>> {
        let mut out = Vec::new();
        for (name, b) in env {
            let var = match b {
                Bind::S(v) => Var::Const(v.clone(), false),
                Bind::C(v) => Var::Const(v.clone(), true),
                Bind::D(v) => {
                    let slot = self.fresh();
                    out.push((slot, Bound::X(X::Const(v.clone()))));
                    Var::X(slot, true)
                }
                Bind::T(tab) => {
                    let slot = self.fresh();
                    let shape = Shape {
                        cols: self.eng.tab_cols(tab),
                        model: match tab {
                            Tab::Rows { table, ext: None, .. } => Some(*table),
                            _ => None,
                        },
                    };
                    out.push((slot, Bound::T(Rc::new(T::Made(Rc::new(tab.clone()))))));
                    Var::T(slot, shape, None)
                }
                // (one that waits is known by its name alone)
                Bind::L(_) => continue,
            };
            self.vars.push((name.clone(), var));
        }
        self.of_query = self.vars.len();
        Ok(out)
    }

    /// The variables a filter may name from here on.
    pub(super) fn see(&mut self, env: &Env) {
        self.env.clone_from(env);
        self.of_query = self.vars.len();
    }

    fn fresh(&mut self) -> usize {
        self.next = self.next.saturating_add(1);
        self.next.saturating_sub(1)
    }

    /// A variable of the query, as a table or as a value.
    pub(super) fn define(&mut self, name: &str, e: &Expr) -> Out<(Slot, Bound)> {
        let (bound, var) = self.bound(e)?;
        let slot = match &var {
            Var::X(s, _) | Var::T(s, ..) => *s,
            Var::Const(..) => self.fresh(),
        };
        if let Var::T(_, shape, _) = &var {
            self.eng
                .define_type(name.to_string(), Some(shape.cols.clone()), None);
        } else {
            let ty = match var {
                Var::X(_, true) => Some(DataType::Double),
                _ => self.eng.static_type(e, 0),
            };
            self.eng.define_type(name.to_string(), None, ty);
        }
        self.vars.push((name.to_lowercase(), var));
        Ok((slot, bound))
    }

    fn bound(&mut self, e: &Expr) -> Out<(Bound, Var)> {
        if self.is_table(e) {
            let (t, shape) = self.leveled(e)?;
            let slot = self.fresh();
            let (t, levels) = match t {
                T::Levels(t, l) => (*t, Some(l)),
                t => (t, None),
            };
            return Ok((Bound::T(Rc::new(t)), Var::T(slot, shape, levels)));
        }
        let x = self.scalar(e)?;
        let var = match &x {
            X::Const(v) => Var::Const(v.clone(), !reads_data(e, &self.env, 0)),
            _ => Var::X(
                self.fresh(),
                // (a text is a decimal number to arithmetic alone)
                self.eng.has_currency && self.type_of(e) == Some(DataType::Double),
            ),
        };
        Ok((Bound::X(x), var))
    }

    fn var(&self, name: &str) -> Option<&Var> {
        let lower = name.to_lowercase();
        self.vars.iter().rev().find(|(n, _)| *n == lower).map(|(_, v)| v)
    }

    fn is_table(&self, e: &Expr) -> bool {
        match e {
            Expr::Name { name, .. } => match self.var(name) {
                Some(v) => matches!(v, Var::T(..)),
                None => self.eng.table_id(name).is_some(),
            },
            Expr::Var { bindings, body, .. } => match body.as_ref() {
                Expr::Name { name, .. } => match bindings.iter().find(|b| b.name.same_name(name)) {
                    Some(b) => self.is_table(&b.value),
                    None => self.is_table(body),
                },
                body => self.is_table(body),
            },
            other => self.eng.is_table_expr(other, &Env::new()),
        }
    }

    /// `f` with the rows of `shape` as the innermost row context.
    fn within<R>(&mut self, shape: &Shape, f: impl FnOnce(&mut Self) -> Out<R>) -> Out<(Rows, R)> {
        let rows = self.fresh();
        self.iterated.push((rows, shape.clone()));
        let shown = std::mem::replace(&mut self.shown, false);
        self.contexts.push(Context {
            rows,
            shape: shape.clone(),
            rolled: Vec::new(),
        });
        let r = f(self);
        self.contexts.pop();
        self.shown = shown;
        r.map(|r| (rows, r))
    }

    /// The place of the column `table[name]` in the rows of `shape`.
    fn column_in(&mut self, shape: &Shape, table: Option<&str>, name: &str) -> Option<usize> {
        match table {
            Some(t) => {
                let c = self.eng.col_id(t, name)?;
                lineage_at(&shape.cols, c)
            }
            None => shape
                .cols
                .iter()
                .position(|x| self.eng.tcol_name(x).same_name(name)),
        }
    }

    /// The row contexts that hold the column, innermost first.
    fn holding(&mut self, table: Option<&str>, name: &str) -> Vec<(Rows, usize, Option<ColId>)> {
        let shapes: Vec<(Rows, Shape)> = self
            .contexts
            .iter()
            .rev()
            .map(|c| (c.rows, c.shape.clone()))
            .collect();
        let mut out = Vec::new();
        for (rows, shape) in shapes {
            if let Some(i) = self.column_in(&shape, table, name) {
                out.push((rows, i, shape.cols.get(i).and_then(|c| c.lin)));
            }
        }
        out
    }

    /// The model column that an argument of `up` is, or the error of one that is none.
    pub(super) fn column_arg(&mut self, e: &Expr, up: &str) -> Out<ColId> {
        match self.model_column(e) {
            Some(c) => Ok(c),
            None => Ok(self.eng.col_arg(e, &[], up)?),
        }
    }

    /// The model column the expression names, when it names one.
    fn model_column(&mut self, e: &Expr) -> Option<ColId> {
        let Expr::Column {
            table,
            name,
            variation,
            ..
        } = e
        else {
            return None;
        };
        if let Some(v) = variation {
            return self.eng.variation_col(table.as_deref(), name, &v.name).ok();
        }
        match table {
            Some(t) if self.eng.measure_def(Some(t), name).is_none() => self.eng.col_id(t, name),
            Some(_) => None,
            None => self.holding(None, name).first().and_then(|(_, _, lin)| *lin),
        }
    }

    /// The type an operator takes a side for, as the evaluator tells it.
    fn kind(&mut self, e: &Expr) -> Option<Kind> {
        self.type_of(e).map(number_kind)
    }

    /// The variables there are, as their types are read.
    pub(super) fn typed_vars(&self) -> Env {
        let held = self.vars.iter().map(|(n, v)| {
            // (a table of one column stands for its value)
            let of = |s: &Shape| matches!(s.cols.as_slice(), [c] if c.ty == Some(DataType::Double));
            let decimal = matches!(v, Var::X(_, true)) || matches!(v, Var::T(_, s, _) if of(s));
            let bind = if decimal { Bind::D } else { Bind::C };
            (n.clone(), bind(V::Blank))
        });
        held.collect()
    }

    /// The columns of the rows around that are no table of the model.
    pub(super) fn scope(&self) -> Vec<TCol> {
        // (of rows of a table, the columns a function added)
        let own = |c: &Context| c.shape.model.map_or(0, |t| self.eng.value_cols(t).len());
        let made = self.contexts.iter().rev();
        made.flat_map(|c| c.shape.cols.iter().skip(own(c)).cloned())
            .collect()
    }

    /// The type of the value of `e` in the row contexts and among the variables there are.
    fn type_of(&mut self, e: &Expr) -> Option<DataType> {
        let scope = self.scope();
        if !self.eng.groups.is_empty() {
            return self.type_under_items(e, &scope);
        }
        let env = self.typed_vars();
        self.eng
            .typing(&env, true, (&[], None), |eng| eng.type_in(e, &scope))
    }

    /// [`Planner::type_of`] by the rules the evaluator tells what an iterator adds by: branches of several types have none, and
    /// a division is a decimal number, unless `branches`.
    fn type_iterated(&mut self, e: &Expr, branches: bool) -> Option<DataType> {
        self.type_among(e, self.scope(), branches)
    }

    /// [`Planner::type_iterated`] of rows with the columns `scope`.
    fn type_among(&mut self, e: &Expr, mut scope: Vec<TCol>, branches: bool) -> Option<DataType> {
        let env = self.typed_vars();
        if branches {
            for c in &mut scope {
                c.ty = c.ty.or(c.by_branches);
            }
        }
        self.eng
            .typing(&env, branches, (&[], None), |eng| eng.type_in(e, &scope))
    }

    /// The values of `results`, one of which the function `up` gives, each of the one type it gives ([`given_type`]).
    fn of_one_type(&mut self, up: &str, results: &[&Expr]) -> Out<Vec<X>> {
        let mut xs = Vec::with_capacity(results.len());
        let mut types = Vec::with_capacity(results.len());
        for e in results {
            let (x, t) = self.with_its_type(e)?;
            xs.push(x);
            types.push(t);
        }
        let to = self.given_by(up, results, &types);
        let written = Rc::new(results.iter().map(|e| (*e).clone()).collect::<Vec<_>>());
        let mut out = Vec::with_capacity(xs.len());
        for (i, x) in xs.into_iter().enumerate() {
            out.push(self.result_as(up, (&written, i), &types, to, x)?);
        }
        self.given = Some(to);
        Ok(out)
    }

    /// The last of `results`, of the one type that `up` gives; `types`: those of the results before it, which are not made here.
    fn last_of(&mut self, up: &str, results: &[&Expr], types: &[Option<DataType>]) -> Out<X> {
        let Some(last) = results.last() else {
            return Ok(X::Const(V::Blank));
        };
        let (x, t) = self.with_its_type(last)?;
        let mut types = types.to_vec();
        types.push(t);
        let to = self.given_by(up, results, &types);
        let written = Rc::new(results.iter().map(|e| (*e).clone()).collect::<Vec<_>>());
        let i = results.len().saturating_sub(1);
        let x = self.result_as(up, (&written, i), &types, to, x);
        self.given = Some(to);
        x
    }

    /// The value of `e` and its type, that of a function that chooses being told by what it was made of: as deep as they are
    /// one in another.
    fn with_its_type(&mut self, e: &Expr) -> Out<(X, Option<DataType>)> {
        self.given = None;
        let x = self.scalar(e)?;
        let told = match e {
            Expr::Call { name, .. } if chooses(name) => self.given.take(),
            _ => None,
        };
        // (what is not told of the first of several is that of the evaluator)
        let first = matches!(e, Expr::Call { name, .. } if !merges(name));
        let t = match told {
            Some(t) if t.is_some() || !first => t,
            _ => self.type_of(e),
        };
        Ok((x, t))
    }

    /// [`given_type`] of the `types` of `results`: a `BLANK()` or an `ERROR()` among them says nothing.
    fn given_by(&self, up: &str, results: &[&Expr], types: &[Option<DataType>]) -> Option<DataType> {
        let of = results.iter().zip(types).filter(|(e, _)| !says_nothing(e));
        given_type(up, of.map(|(_, t)| *t))
    }

    /// `x`, the result `at` of those `written`, of the type `to` that `up` gives.
    fn result_as(
        &mut self,
        up: &str,
        (written, at): (&Rc<Vec<Expr>>, usize),
        types: &[Option<DataType>],
        to: Option<DataType>,
        x: X,
    ) -> Out<X> {
        #[cfg(test)]
        if super::OWN_TYPES.with(std::cell::Cell::get) {
            return Ok(x);
        }
        if matches!(x, X::Const(V::Blank) | X::Raised(_)) {
            return Ok(x);
        }
        let own = types.get(at).copied().flatten();
        if let Some((own, to)) = own.zip(to) {
            return Ok(self.turned_into(x, own, to));
        }
        // (a measure may be of another type under an item: told where the items are known)
        let several = written.iter().filter(|e| !says_nothing(e)).count() > 1;
        let open = !self.eng.groups.is_empty() && types.iter().any(Option::is_none);
        match several && open && self.eng.has_currency {
            true => {
                self.turned = self.turned.saturating_add(1);
                self.given_later(up, (written, at), x)
            }
            false => Ok(x),
        }
    }

    /// `x`, of the type `own`, as a value of the type `to`.
    fn turned_into(&mut self, x: X, own: DataType, to: DataType) -> X {
        self.turned_by(turned_to(own, to), x, own, to)
    }

    /// `x`, of the type `own`, as a value of a column of the type `to` that holds others.
    pub(super) fn put_in_a_column(&mut self, x: X, own: DataType, to: DataType) -> X {
        self.turned_by(turned_in_a_column(own, to), x, own, to)
    }

    fn turned_by(&mut self, by: Option<Kernel>, x: X, own: DataType, to: DataType) -> X {
        #[cfg(test)]
        if super::OWN_TYPES.with(std::cell::Cell::get) {
            return x;
        }
        // (a whole number that a double holds is a decimal number as it is: numbers stay numbers, which are read by the block)
        let held = own == DataType::Int64 && to == DataType::Double && self.gives_small(&x, 0);
        match by {
            Some(f) if !held => {
                self.turned = self.turned.saturating_add(1);
                self.folded(X::Fun(f, vec![x]))
            }
            _ => x,
        }
    }

    /// Whether a double holds each whole number that `x` gives, as far as the columns it reads tell.
    fn gives_small(&mut self, x: &X, depth: usize) -> bool {
        let d = depth.saturating_add(1);
        if d > MAX_DEPTH {
            return false;
        }
        match x {
            X::Const(v) => !matches!(v, V::Whole(_)),
            X::Count(_) | X::Rank(_) | X::Window(..) | X::Agg(Agg::CountRows | Agg::Count, _) => true,
            X::Row(rows, i) => {
                let from = self.contexts.iter().find(|c| c.rows == *rows);
                let of = from.and_then(|c| c.shape.cols.get(*i)).and_then(|c| c.lin);
                of.is_some_and(|c| self.holds_small(c))
            }
            X::Related(_, c) | X::Agg(Agg::Min | Agg::Max, c) => self.holds_small(*c),
            X::Named(_, x) | X::Calc(_, x) | X::Let(_, x) => self.gives_small(x, d),
            X::If(xs) => xs.iter().skip(1).all(|x| self.gives_small(x, d)),
            X::First(xs) => xs.iter().all(|x| self.gives_small(x, d)),
            _ => false,
        }
    }

    /// Whether a double holds each whole number of the column: told by its first and last where its values are in order, else by
    /// them all where they are few.
    fn holds_small(&mut self, c: ColId) -> bool {
        self.eng.col(c).is_ok_and(|d| {
            let last = d.values.len().saturating_sub(1);
            let small =
                |k: usize| u32::try_from(k).is_ok_and(|k| !matches!(V::of_code(&d.values, k), V::Whole(_)));
            match d.rises() {
                true => small(1) && small(last),
                false => last < FEW_VALUES && (0..=last).all(small),
            }
        })
    }

    /// Whether `e` gives whole numbers by its type; `None`: a value of two types, or one not known.
    fn whole_by_type(&mut self, e: &Expr) -> Out<Told> {
        let scope = self.scope();
        if !self.eng.groups.is_empty() {
            return match self.type_under_items(e, &scope) {
                Some(t) => Ok(Told::Now(Some(number_kind(t) == Kind::Int))),
                None => Ok(Told::Later),
            };
        }
        let env = self.typed_vars();
        let of = |eng: &mut Engine<'_, '_>| eng.type_in(e, &scope);
        let told = self.eng.typing(&env, true, (&[], None), of);
        Ok(Told::Now(told.map(|t| number_kind(t) == Kind::Int)))
    }

    fn folded(&mut self, x: X) -> X {
        if let X::Text(op, args) = &x {
            let one = |a: &X| match a {
                X::Const(v) => Some(v.clone()),
                _ => None,
            };
            let made = args.iter().map(one).collect::<Option<Vec<V>>>();
            return match made.and_then(|args| op.of_values(args, &self.known)) {
                Some(v) => X::Const(v),
                None => x,
            };
        }
        let (f, args) = match &x {
            X::Fun(f, args) => (f, args.iter().collect::<Vec<_>>()),
            X::Cmp(_, f, args) => (f, args.iter().collect()),
            _ => return x,
        };
        let consts: Option<Vec<Column>> = args
            .iter()
            .map(|a| match a {
                X::Const(v) => Some(Column::constant(v.clone())),
                _ => None,
            })
            .collect();
        let Some(consts) = consts else { return x };
        let consts: Vec<&Column> = consts.iter().collect();
        match computed(&consts, 1, f.as_ref()) {
            Column {
                data: Data::Const(v),
                err: None,
            } => X::Const(v),
            _ => x,
        }
    }

    /// The error of measures, or expressions, one in another past what is followed.
    fn within_bounds(&self) -> Out<()> {
        if self.depth >= super::super::MAX_LEVELS || self.measuring.len() >= super::super::MAX_MEASURE_DEPTH {
            return undone("measure references nest too deeply");
        }
        if self.read > MOST_READ.get() {
            return undone("an expression too long with the measures it reads");
        }
        // (what an iterator reads in its rows and in its cell is translated for each: nested, twice as many a level. And one may
        // look through every variable before it.)
        if self.read.is_multiple_of(LOOKED) {
            pool::look();
        }
        Ok(())
    }

    pub(super) fn scalar(&mut self, e: &Expr) -> Out<X> {
        self.within_bounds()?;
        self.read = self.read.saturating_add(1);
        self.depth = self.depth.saturating_add(1);
        let r = roomy_in(self, |p| &mut *p.eng, |p| p.scalar_of(e));
        self.depth = self.depth.saturating_sub(1);
        let x = match r {
            Err(Stop::Failed(f)) if !stops(&f) => X::Raised(Wrong::new(f)),
            r => r?,
        };
        Ok(self.folded(x))
    }

    fn scalars(&mut self, es: &[Option<Expr>]) -> Out<Vec<X>> {
        es.iter()
            .map(|e| match e {
                Some(e) => self.scalar(e),
                None => Ok(X::Const(V::Blank)),
            })
            .collect()
    }

    fn scalar_of(&mut self, e: &Expr) -> Out<X> {
        match e {
            Expr::Number { text, .. } => match V::literal(text) {
                Some(v) => Ok(X::Const(v)),
                None => undone("a number"),
            },
            Expr::Str { value, .. } => Ok(X::Const(V::Text(value.clone()))),
            Expr::Date { serial, .. } => Ok(X::Const(V::Date(*serial))),
            Expr::Bool { value, .. } => Ok(X::Const(V::Bool(*value))),
            Expr::Name { name, .. } => match self.var(name) {
                Some(Var::X(s, _)) => Ok(X::Slot(*s)),
                Some(Var::Const(v, _)) => Ok(X::Const(v.clone())),
                // (that of its one row, as where the table is written)
                Some(Var::T(..)) => match self.table(e)? {
                    (t, shape) if shape.cols.len() == 1 => Ok(X::Sole(Box::new(t))),
                    _ => undone("a table as a value"),
                },
                None => undone("a table as a value"),
            },
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => self.column(table.as_deref(), name),
            Expr::Column { table, name, .. } => match self.model_column(e) {
                Some(c) => self.varied(c),
                None => self.unresolved(e, table.as_deref(), name),
            },
            Expr::Unary { op, operand, .. } => {
                let x = self.scalar(operand)?;
                match op.to_ascii_uppercase().as_str() {
                    "+" => Ok(x),
                    op => match unary(op) {
                        Some(f) => Ok(X::Fun(f, vec![x])),
                        None => undone("an operator"),
                    },
                }
            }
            Expr::Binary { op, lhs, rhs, .. } => self.binary(op, lhs, rhs),
            Expr::Chain { ops, operands, span } => self.chain(ops, operands, *span),
            Expr::Var { bindings, body, .. } => {
                let (made, x) = self.scoped(bindings, |p| p.scalar(body))?;
                Ok(if made.is_empty() {
                    x
                } else {
                    X::Let(made, Box::new(x))
                })
            }
            Expr::Call { name, args, .. } => self.call(e, &name.to_ascii_uppercase(), args),
            Expr::TableCtor { rows, .. } => match rows.as_slice() {
                [Expr::Tuple { items, .. }] if items.len() != 1 => undone("a table as a value"),
                [Expr::Tuple { items, .. }] => items
                    .first()
                    .map_or_else(|| undone("a table as a value"), |x| self.scalar(x)),
                [one] => self.scalar(one),
                _ => Ok(X::Sole(Box::new(self.table(e)?.0))),
            },
            Expr::Tuple { .. } => undone("a table as a value"),
        }
    }

    /// `body` with the variables `bindings` in scope.
    fn scoped<R>(
        &mut self,
        bindings: &[bicraft_dax::ast::Binding],
        body: impl FnOnce(&mut Self) -> Out<R>,
    ) -> Out<(Vec<(Slot, Bound)>, R)> {
        let held = self.vars.len();
        let mut made = Vec::with_capacity(bindings.len());
        let all = |p: &mut Self| -> Out<R> {
            for b in bindings {
                let (bound, var) = p.bound(&b.value)?;
                if !p.eng.groups.is_empty() {
                    // (what an item may change of its type is told here)
                    let ty = p.type_of(&b.value);
                    p.eng.type_tables.push((b.name.clone(), None, ty));
                }
                match &var {
                    Var::X(s, _) | Var::T(s, ..) => made.push((*s, bound)),
                    Var::Const(..) => {}
                }
                p.vars.push((b.name.to_lowercase(), var));
            }
            body(p)
        };
        let types = self.eng.type_tables.len();
        let r = all(self);
        self.eng.type_tables.truncate(types);
        self.vars.truncate(held);
        r.map(|r| (made, r))
    }

    fn column(&mut self, table: Option<&str>, name: &str) -> Out<X> {
        // as the evaluator reads a name: a column a table function made, a measure, a column of the model
        let held = self.holding(table, name);
        if table.is_none()
            && let Some((rows, i, of)) = held.first()
        {
            // (a table the query defines: its column, even where a measure has its name)
            let from = self.contexts.iter().find(|c| c.rows == *rows);
            let from = from.and_then(|c| self.eng.tabs.get(c.shape.model?));
            if of.is_none() || from.is_some_and(|t| t.query) {
                return Ok(X::Row(*rows, *i));
            }
        }
        if let Some(def) = self.eng.measure_def(table, name) {
            return self.measure(&def);
        }
        if let Some(def) = bicraft_dax::format_string_ref(name)
            .and_then(|m| self.eng.measure_def(table, m))
            .filter(|_| self.eng.col_id(table.unwrap_or_default(), name).is_none())
        {
            return self.format_of(&def);
        }
        match held.first() {
            Some((rows, i, _)) => Ok(X::Row(*rows, *i)),
            None => {
                let nothing = Expr::Bool {
                    value: false,
                    span: Default::default(),
                };
                self.unresolved(&nothing, table, name)
            }
        }
    }

    /// A column of a table of dates that a column's variation points to: that of the row of its own table, or of the row that
    /// one of the table that has the variation leads to.
    fn varied(&mut self, c: ColId) -> Out<X> {
        let (own, leads) = (
            |x: &Context| {
                x.shape
                    .cols
                    .iter()
                    .position(|t| t.lin == Some(c))
                    .map(|i| X::Row(x.rows, i))
            },
            |x: &Context| x.shape.model,
        );
        if let Some(x) = self.contexts.iter().rev().find_map(own) {
            return Ok(x);
        }
        let from: Vec<(Rows, TabId)> = (self.contexts.iter().rev())
            .filter_map(|x| Some((x.rows, leads(x)?)))
            .collect();
        self.led_from(from, c)
    }

    /// The column `c` where the innermost of the rows `around` leads to one of its table; an error where none does. A filter
    /// around may turn a relationship on or off: which rows lead there is then known when they are read.
    fn led_from(&mut self, around: Vec<(Rows, TabId)>, c: ColId) -> Out<X> {
        let home = self.eng.col_table(c)?;
        let turned = !self.eng.rels.iter().all(|r| r.active);
        let mut found = Vec::new();
        for (rows, t) in around {
            let path = self.eng.expanded_by(t, &|_, r| turned || r.active);
            if path.iter().any(|(to, _)| *to == home) {
                found.push(X::Related(rows, c));
                if !turned {
                    break;
                }
            }
        }
        let Some(last) = found.pop() else {
            return Self::error(self.eng.unrelated(c));
        };
        let next = |x: X, inner: X| X::Caught(Box::new(inner), Box::new(x));
        Ok(found.into_iter().rev().fold(last, next))
    }

    /// The error of a name that is no column, or of a column where no row is around.
    fn unresolved(&mut self, e: &Expr, table: Option<&str>, name: &str) -> Out<X> {
        match self.eng.resolve_col(e, table, name, &[]) {
            Ok(c) => {
                self.missed = true;
                Self::error(self.eng.without_a_row(c))
            }
            Err(f) => Self::error(f),
        }
    }

    /// Whether `def`, which reads other measures, was translated many times already. Counts it.
    fn often(&mut self, def: &Rc<MeasureDef>) -> bool {
        let times = self.times.entry(Rc::as_ptr(def).addr()).or_default();
        *times = times.saturating_add(1);
        *times > OFTEN && self.eng.reads_measures(def)
    }

    fn measure(&mut self, def: &Rc<MeasureDef>) -> Out<X> {
        // (translated once, whoever refers to it: calculation items may change it, or measures that read others twice, which
        // read others twice, would have no end)
        // (and within one translated apart, so are those it reads: their values are kept by what their frames hold)
        let deep = self.measuring.len();
        let apart = self.referring
            || self.read > SHARED.get()
            || deep >= NESTED.get()
            || deep >= NESTED_AGAIN.get() && self.often(def);
        if apart || !self.eng.groups.is_empty() {
            let k = self.refer(def);
            return self.in_filters(X::Referred(k));
        }
        let Some(body) = def.expr.as_ref() else {
            return Self::error(Fail::Unsupported(format!(
                "measure [{}] does not parse",
                def.name
            )));
        };
        if self.measuring.iter().any(|d| Rc::ptr_eq(d, def))
            && let Some(cycle) = self.eng.measure_cycle(def)
        {
            return Self::error(Fail::Unsupported(format!("circular dependency: {cycle}")));
        }
        self.measuring.push(Rc::clone(def));
        // it sees none of the variables around it
        let vars = std::mem::take(&mut self.vars);
        let group = self.group.take();
        let env = std::mem::take(&mut self.env);
        let own = u32::from(def.in_model);
        self.eng.in_model_measure = self.eng.in_model_measure.saturating_add(own);
        let r = self.calculated(Calc::default(), |p| p.scalar(body));
        self.eng.in_model_measure = self.eng.in_model_measure.saturating_sub(own);
        self.measuring.pop();
        self.vars = vars;
        self.group = group;
        self.env = env;
        let (calc, x) = r?;
        if matches!(x, X::Const(_)) {
            return Ok(x);
        }
        let x = match calc.rows.is_empty() {
            true => x,
            false => X::Calc(Rc::new(calc), Box::new(x)),
        };
        Ok(X::Named(def.name.as_str().into(), Box::new(x)))
    }

    /// Whether `x` is an amount or a blank whatever the row: a sum or an extreme of a column that holds nothing else.
    fn gives_amounts(&mut self, x: &X) -> bool {
        match x {
            X::Named(_, x) | X::Calc(_, x) | X::Let(_, x) => self.gives_amounts(x),
            X::Agg(Agg::Sum | Agg::Min | Agg::Max, c) => self.eng.col(*c).is_ok_and(|d| {
                let (some, all, _) = d.kinds();
                some && all
            }),
            _ => false,
        }
    }

    /// What `x` is under `calc`, where it counts the different values of a column and the one filter is every row of another table
    /// that the cell sees. Which of them lead to that column is told at run.
    fn met(&mut self, calc: &Calc, x: &X) -> Out<Option<Box<Met>>> {
        let [
            Kept {
                table: T::Model(home, false),
                keeps: Keeps::Rows(on),
                keep: false,
                ..
            },
        ] = calc.kept.as_slice()
        else {
            return Ok(None);
        };
        let alone = calc.rows.is_empty()
            && calc.same.is_empty()
            && calc.set.is_empty()
            && calc.when.is_empty()
            && calc.selected.is_empty()
            && !calc.of_group;
        let mut x = x;
        while let X::Named(_, of) = x {
            x = of;
        }
        let col = match x {
            X::Agg(Agg::Distinct, c) => *c,
            X::Count(t) => match t.as_ref() {
                T::Values(c, _) => *c,
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        let home = *home;
        if !alone || home != *on || self.eng.col_table(col)? == home {
            return Ok(None);
        }
        let shape = Shape {
            cols: Vec::new(),
            model: Some(home),
        };
        let (rows, led) = self.within(&shape, |p| {
            Ok(X::Related(p.contexts.last().map_or(0, |c| c.rows), col))
        })?;
        let led = T::Select(Box::new(T::Model(home, false)), rows, false, vec![led]);
        let of = X::Count(Box::new(T::Distinct(Box::new(led))));
        Ok(Some(Box::new(Met { home, col, of })))
    }

    /// What `x`, written `body`, is under the one filter `filter` of `calc` as a fold over its rows ([`ByPair`]). `None`: another
    /// expression than an aggregation that such folds give, or a filter that is not of columns of several tables.
    fn by_pair(&mut self, calc: &Calc, (body, x): (&Expr, &X), filter: &Expr) -> Out<Option<Box<ByPair>>> {
        let [
            Kept {
                keeps: Keeps::Across(cols),
                keep: false,
                ..
            },
        ] = calc.kept.as_slice()
        else {
            return Ok(None);
        };
        let mut x = x;
        while let X::Named(_, of) = x {
            x = of;
        }
        let X::Agg(agg, c) = x else { return Ok(None) };
        let numbers = |t: Option<DataType>| {
            matches!(
                t,
                Some(DataType::Int64 | DataType::Decimal | DataType::Double | DataType::DateTime)
            )
        };
        let fold = match agg {
            Agg::CountRows | Agg::Count => "SUMX",
            Agg::Sum if self.eng.adds_exactly(*c)? => "SUMX",
            Agg::Min if numbers(self.eng.col_type(*c)) => "MINX",
            Agg::Max if numbers(self.eng.col_type(*c)) => "MAXX",
            _ => return Ok(None),
        };
        let home = self.eng.col_table(*c)?;
        if self.pairing {
            return Ok(None);
        }
        self.pairing = true;
        let made = self.kept(filter, false);
        self.pairing = false;
        // (its columns alone, each combination once)
        let width = cols.iter().map(|(i, _)| i.saturating_add(1)).max().unwrap_or(0);
        let mut shape = Shape {
            cols: (0..width).map(|_| TCol::named("", None)).collect(),
            model: None,
        };
        for (i, c) in cols {
            if let Some(slot) = shape.cols.get_mut(*i) {
                *slot = TCol::of(*c);
            }
        }
        let (rows, xs) = self.within(&shape, |p| {
            let rows = p.contexts.last().map_or(0, |c| c.rows);
            Ok(cols.iter().map(|(i, _)| X::Row(rows, *i)).collect())
        })?;
        let pairs = T::Distinct(Box::new(T::Select(Box::new(made?.table), rows, false, xs)));
        let of = Shape {
            cols: cols.iter().map(|(_, c)| TCol::of(*c)).collect(),
            model: None,
        };
        let (rows, of) = self.within(&of, |p| {
            Ok(X::Calc(
                Rc::new(Calc {
                    rows: p.contexts.iter().map(turned).collect(),
                    ..Calc::default()
                }),
                Box::new(X::Agg(*agg, *c)),
            ))
        })?;
        if fold == "SUMX" && self.type_of(body) == Some(DataType::Int64) {
            self.whole.insert(rows);
        }
        Ok(Some(Box::new(ByPair {
            home,
            cols: cols.iter().map(|(_, c)| *c).collect(),
            of: X::Iter(fold, Box::new(pairs), rows, Box::new(of)),
        })))
    }

    /// What is translated from here on is under a filter on several columns, where `pairs`.
    pub(super) fn sees_pairs(&mut self, pairs: bool) {
        self.pairs |= pairs;
    }

    /// `body` where the row contexts are filters.
    fn calculated<R>(&mut self, mut calc: Calc, body: impl FnOnce(&mut Self) -> Out<R>) -> Out<(Calc, R)> {
        calc.rows = self.contexts.iter().map(turned).collect();
        let contexts = std::mem::take(&mut self.contexts);
        // (what `ALLSELECTED` goes back to has the filters set here: it is not the same throughout the question)
        let (shown, pairs) = (self.shown, self.pairs);
        self.shown = shown && !calc.writes();
        self.sees_pairs(calc.sets_pairs());
        let r = body(self);
        (self.shown, self.pairs) = (shown, pairs);
        self.contexts = contexts;
        r.map(|r| (calc, r))
    }

    /// Whether texts are compared as the model column `col` stores them with the constant `value`.
    fn stored(&mut self, col: &Expr, value: &Expr) -> bool {
        // (told by what it is made of, whether the plan made one value of it or not)
        let held = self.vars.iter().map(|(n, v)| match v {
            Var::Const(v, true) => (n.clone(), Bind::S(v.clone())),
            _ => (n.clone(), Bind::C(V::Blank)),
        });
        let constant = match value {
            Expr::Name { name, .. } => matches!(self.var(name), Some(Var::Const(_, true))),
            other => !reads_data(other, &held.collect(), 0),
        };
        constant && self.model_column(col).is_some_and(|c| self.eng.imported_col(c))
    }

    fn binary(&mut self, op: &str, lhs: &Expr, rhs: &Expr) -> Out<X> {
        match op {
            "&&" | "||" => {
                let sides = [self.scalar(lhs)?, self.scalar(rhs)?];
                return Ok(X::Both(op == "&&", Box::new(sides)));
            }
            "IN" => return self.among(lhs, rhs),
            _ => {}
        }
        let (a, b) = (self.scalar(lhs)?, self.scalar(rhs)?);
        self.joined(op, (a, lhs), (b, rhs), None)
    }

    /// `a op b op c …`, from the left.
    fn chain(&mut self, ops: &[&'static str], operands: &[Expr], span: bicraft_dax::Span) -> Out<X> {
        let Some((first, rest)) = operands.split_first() else {
            return undone("a chain of operators");
        };
        if operands.len() > LONG.get() {
            return self.long_chain(ops, first, rest);
        }
        let mut left = first.clone();
        let mut x = self.scalar(first)?;
        // the type of what stands before an operator, told operand after operand
        let mut before = self.side_type(first);
        let mut one = true;
        let compared = !ops
            .iter()
            .all(|o| matches!(*o, "&&" | "||" | "+" | "-" | "*" | "/" | "&"));
        for (op, rhs) in ops.iter().zip(rest) {
            x = match *op {
                "&&" | "||" => X::Both(*op == "&&", Box::new([x, self.scalar(rhs)?])),
                "+" | "-" | "*" | "/" | "&" => {
                    let b = self.scalar(rhs)?;
                    let x = self.joined(op, (x, &left), (b, rhs), (!one).then_some(before))?;
                    self.folded(x)
                }
                // (a comparison reads how its sides are written)
                _ => {
                    let b = self.scalar(rhs)?;
                    let x = self.joined(op, (x, &left), (b, rhs), None)?;
                    self.folded(x)
                }
            };
            one = false;
            before = self.type_after(before, op, rhs);
            // (read again where items may change a type)
            if self.eng.groups.is_empty() && !compared {
                continue;
            }
            left = Expr::Binary {
                op: (*op).to_string(),
                lhs: Box::new(left),
                rhs: Box::new(rhs.clone()),
                span,
            };
        }
        Ok(x)
    }

    /// The type of `a op rhs`, `a` of the type `before`.
    fn type_after(&mut self, before: Option<DataType>, op: &str, rhs: &Expr) -> Option<DataType> {
        match op {
            "&&" | "||" => Some(DataType::Boolean),
            "&" => Some(DataType::String),
            op => before
                .zip(self.side_type(rhs))
                .map(|(a, b)| arithmetic_type(op, a, b)),
        }
    }

    /// [`Planner::chain`] of many operands, as many at a time as there are times: an operator in another for each of them
    /// would be as deep as the chain is long, and so would all that reads it.
    fn long_chain(&mut self, ops: &[&'static str], first: &Expr, rest: &[Expr]) -> Out<X> {
        let most = rest.len().isqrt().max(LONG.get());
        let mut before = self.type_of(first);
        let mut xs = vec![self.scalar(first)?];
        let mut steps: Vec<Kernel> = Vec::new();
        let mut written: Option<Rc<Vec<(&'static str, Expr)>>> = None;
        for (i, (op, rhs)) in ops.iter().zip(rest).enumerate() {
            let b = self.scalar(rhs)?;
            let untold = matches!(*op, "+" | "-" | "*") && (before.is_none() || self.kind(rhs).is_none());
            if untold && !self.eng.groups.is_empty() {
                // (told where the items are known: what stands before is computed, its type is that of its operands)
                let of = std::mem::take(&mut xs);
                let left = match steps.is_empty() {
                    true => of.into_iter().next(),
                    false => Some(X::Fun(one_after_the_other(std::mem::take(&mut steps)), of)),
                };
                let Some(left) = left else {
                    return undone("a chain of operators");
                };
                let chain = written.get_or_insert_with(|| {
                    Rc::new(ops.iter().copied().zip(rest.iter().cloned()).collect::<Vec<_>>())
                });
                let chain = (Rc::clone(chain), i);
                xs.push(self.typed_after(op, [first, rhs], chain, [left, b])?);
                if i == 0 {
                    before = self.side_type(first);
                }
                before = self.type_after(before, op, rhs);
                continue;
            }
            xs.push(b);
            steps.push(match *op {
                "&&" | "||" => either(*op == "&&"),
                "+" | "-" | "*" | "/" | "&" | "^" => {
                    let of = match *op {
                        "+" | "-" | "*" => (before.map(number_kind), self.kind(rhs)),
                        _ => (Some(Kind::Real), Some(Kind::Real)),
                    };
                    match arithmetic(op, of, &self.known) {
                        Some(f) => f,
                        None => return undone("an operator"),
                    }
                }
                _ => match comparison(op, false, &self.known) {
                    Some(f) => f,
                    None => return undone(format!("operator `{op}`")),
                },
            });
            if i == 0 {
                before = self.side_type(first);
            }
            before = self.type_after(before, op, rhs);
            if steps.len() >= most {
                let of = std::mem::take(&mut xs);
                let x = X::Fun(one_after_the_other(std::mem::take(&mut steps)), of);
                xs.push(self.folded(x));
            }
        }
        if steps.is_empty() {
            return match xs.pop() {
                Some(x) => Ok(x),
                None => undone("a chain of operators"),
            };
        }
        Ok(X::Fun(one_after_the_other(steps), xs))
    }

    /// The type of `e` beside an operator of arithmetic.
    fn side_type(&mut self, e: &Expr) -> Option<DataType> {
        match is_blank_call(e) {
            true => Some(DataType::Int64),
            false => self.type_of(e),
        }
    }

    /// `a op b`, the sides beside their expressions; `before`: the type of `a`, when it is told already.
    fn joined(
        &mut self,
        op: &str,
        (a, lhs): (X, &Expr),
        (b, rhs): (X, &Expr),
        before: Option<Option<DataType>>,
    ) -> Out<X> {
        if let Some(op) = ["=", "==", "<>", "<", "<=", ">", ">="]
            .into_iter()
            .find(|o| *o == op)
        {
            let stored = self.stored(lhs, rhs) || self.stored(rhs, lhs);
            return match comparison(op, stored, &self.known) {
                Some(f) => Ok(X::Cmp(op, f, Box::new([a, b]))),
                None => undone("an operator"),
            };
        }
        if op == "&" {
            return Ok(X::Text(Op::Join, vec![a, b]));
        }
        let of = match op {
            "+" | "-" | "*" => {
                let left = match before {
                    Some(t) => t.map(number_kind),
                    None => self.kind(lhs),
                };
                (left, self.kind(rhs))
            }
            _ => (Some(Kind::Real), Some(Kind::Real)),
        };
        if (of.0.is_none() || of.1.is_none()) && !self.eng.groups.is_empty() {
            return self.typed_later(op, [lhs, rhs], [a, b]);
        }
        match arithmetic(op, of, &self.known) {
            Some(f) => Ok(match ["+", "-", "*", "/"].into_iter().find(|o| *o == op) {
                Some(op) => X::Cmp(op, f, Box::new([a, b])),
                None => X::Fun(f, vec![a, b]),
            }),
            None => undone("an operator"),
        }
    }

    fn among(&mut self, lhs: &Expr, rhs: &Expr) -> Out<X> {
        if let Expr::Tuple { items, .. } = lhs {
            return self.among_several(items, rhs);
        }
        let x = self.scalar(lhs)?;
        if let Expr::TableCtor { rows, .. } = rhs {
            if rows
                .iter()
                .any(|r| matches!(r, Expr::Tuple { items, .. } if items.len() != 1))
            {
                return widths();
            }
            let mut of = Vec::with_capacity(rows.len());
            let mut stored = true;
            for r in rows {
                match self.scalar(r)? {
                    X::Const(v) => {
                        stored &= self.stored(lhs, r);
                        of.push(v);
                    }
                    _ => return self.among_several(std::slice::from_ref(lhs), rhs),
                }
            }
            // (beside a text the others are texts too: the column of the list has one type)
            let mixed = of.iter().any(|v| matches!(v, V::Text(_)))
                && of.iter().any(|v| !matches!(v, V::Text(_) | V::Blank));
            if mixed {
                stored = false;
                for v in &mut of {
                    if !matches!(v, V::Text(_) | V::Blank) {
                        *v = V::Text(super::super::text_of(v));
                    }
                }
            }
            return Ok(X::Fun(listed(of, stored, &self.known), vec![x]));
        }
        if !self.is_table(rhs) {
            return undone("IN of something other than a table");
        }
        if matches!(x, X::Const(_)) {
            return self.among_rows(std::slice::from_ref(lhs), rhs);
        }
        let (t, shape) = self.table(rhs)?;
        match shape.cols.len() {
            1 => Ok(X::In(vec![x], Box::new(t))),
            _ => widths(),
        }
    }

    /// `(a, b) IN …`, a list of rows, constant or not, or a table.
    fn among_several(&mut self, items: &[Expr], rhs: &Expr) -> Out<X> {
        let mut xs = Vec::with_capacity(items.len());
        for i in items {
            xs.push(self.scalar(i)?);
        }
        let Expr::TableCtor { rows, .. } = rhs else {
            if !self.is_table(rhs) {
                return undone("IN of something other than a table");
            }
            if xs.iter().any(|x| matches!(x, X::Const(_))) {
                return self.among_rows(items, rhs);
            }
            let (t, shape) = self.table(rhs)?;
            return match shape.cols.len() == xs.len() {
                true => Ok(X::In(xs, Box::new(t))),
                false => widths(),
            };
        };
        let mut stored = true;
        for r in rows {
            let cells = match r {
                Expr::Tuple { items, .. } => items.as_slice(),
                other => std::slice::from_ref(other),
            };
            if cells.len() != items.len() {
                return widths();
            }
            for (i, c) in items.iter().zip(cells) {
                stored &= self.stored(i, c);
                xs.push(self.scalar(c)?);
            }
        }
        Ok(X::Fun(listed_together(items.len(), stored, &self.known), xs))
    }

    fn call(&mut self, e: &Expr, up: &str, args: &[Option<Expr>]) -> Out<X> {
        let need = |i: usize| match arg(args, i) {
            Some(a) => Ok(a),
            None => undone("a missing argument"),
        };
        if let Some(agg) = agg_function(up, args.len()) {
            let c = self.model_column(need(0)?);
            return match c {
                Some(c) => Ok(X::Agg(agg, c)),
                None => match self.eng.col_arg(need(0)?, &[], up) {
                    Ok(c) => Ok(X::Agg(agg, c)),
                    Err(f) => Self::error(f),
                },
            };
        }
        match up {
            "ISNUMERIC" | "ISCURRENCY" | "ISDECIMAL" | "ISINTEGER" | "ISINT64" | "ISDOUBLE" => {
                let e = need(0)?;
                let x = self.scalar(e)?;
                let by_type = matches!(up, "ISINTEGER" | "ISINT64" | "ISDOUBLE");
                let whole = match by_type {
                    true => self.whole_by_type(e)?,
                    false => Told::Now(None),
                };
                match whole {
                    Told::Now(whole) => Ok(X::Fun(of_type(up, whole), vec![x])),
                    Told::Later => self.typed_later(up, [e, e], [x, X::Const(V::Blank)]),
                }
            }
            "COUNTROWS" => {
                // (written in a measure or a calculated column it has its table's name by now)
                if args.iter().all(Option::is_none) {
                    return undone("COUNTROWS() without a table, outside a measure or a calculated column");
                }
                let of = need(0)?;
                if let Expr::Name { name, .. } = of
                    && self.var(name).is_none()
                    && let Some(t) = self.eng.table_id(name)
                    && let Some(c) = self.eng.counted_col(t)
                {
                    return Ok(X::Agg(Agg::CountRows, c));
                }
                Ok(X::Count(Box::new(self.table_read_by(of, &[])?.0)))
            }
            "ISEMPTY" => Ok(X::Empty(Box::new(self.table(need(0)?)?.0))),
            "SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX" | "COUNTAX" => {
                let f = ["SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX", "COUNTAX"];
                let (src, body) = (need(0)?, need(1)?);
                let Some(f) = f.into_iter().find(|f| *f == up) else {
                    return undone("an iterator");
                };
                let before = self.turned;
                let (t, shape) = self.table_read_by(src, &[body])?;
                // (a condition on the rows is judged by the store without the types of what it chooses)
                let as_written = self.turned == before;
                let (rows, (x, ty, added, wider, number_beside)) = self.within(&shape, |p| {
                    let x = p.scalar(body)?;
                    Ok((
                        x,
                        p.type_of(body),
                        p.type_iterated(body, false),
                        p.type_iterated(body, true),
                        alternate(body).is_some_and(|x| is_number(p.type_iterated(x, false))),
                    ))
                })?;
                let whole = Some(DataType::Int64);
                let told = self.eng.iterated_type(src, body);
                if ty == whole || told == whole {
                    self.whole.insert(rows);
                }
                // (what an iterator around gives its rows is told at run: a column of them is no reason to keep it)
                if as_written && self.rows_of_a_table(src, 0) && self.of_the_row(body, 0) {
                    self.asked.insert(rows, Rc::new(e.clone()));
                }
                let mixes = self.stands_in(body) || of_multiples(body, MAX_EXPR_DEPTH);
                let stands_in = self.eng.has_currency && mixes;
                // (the evaluator's rules do not know the columns of a group from here)
                let mut amount = !matches!(f, "COUNTX" | "COUNTAX") && stands_in && !self.gives_amounts(&x);
                let by_type =
                    is_amount(told.or(added), wider) || (number_beside && wider == Some(DataType::Decimal));
                if amount && !by_type {
                    // (a column made in the table iterated is known here by its type alone, there by its branches too)
                    let env = self.typed_vars();
                    amount = self.eng.iterated_amount(src, body, &env);
                }
                let x = match amount {
                    true => X::Fun(std::sync::Arc::clone(&self.known.amount), vec![x]),
                    false => x,
                };
                Ok(X::Iter(f, Box::new(t), rows, Box::new(x)))
            }
            "RANKX" => self.ranked(args),
            "RANK" | "ROWNUMBER" => self.window(up == "RANK", args),
            "TOTALYTD" | "TOTALQTD" | "TOTALMTD" | "TOTALWTD" => {
                match self.eng.calendar_of(need(1)?) {
                    Some(_) if arg(args, 3).is_some() => {
                        return undone("a total over a calendar with a year's end");
                    }
                    None if up == "TOTALWTD" => return functions::week_without_a_calendar(up),
                    _ => {}
                }
                let args = to_date_args(e, up, args)?;
                self.call(e, "CALCULATE", &args)
            }
            _ if is_balance(up) || matches!(up, "OPENINGBALANCEWEEK" | "CLOSINGBALANCEWEEK") => {
                match self.eng.calendar_of(need(1)?) {
                    Some(cal) => self.calendar_balance(up, cal, args),
                    None if !is_balance(up) => functions::week_without_a_calendar(up),
                    None => self.balance(up, args),
                }
            }
            "FIRSTNONBLANKVALUE" | "LASTNONBLANKVALUE" => self.non_blank_value(up, args),
            "SELECTEDMEASURE"
            | "SELECTEDMEASURENAME"
            | "ISSELECTEDMEASURE"
            | "SELECTEDMEASUREFORMATSTRING" => self.selected(up, args),
            "ISSUBTOTAL" => self.is_subtotal(need(0)?),
            "CONCATENATEX" | "MEDIANX" | "PERCENTILEX.INC" | "PERCENTILEX.EXC" | "STDEVX.S" | "STDEVX.P"
            | "VARX.S" | "VARX.P" | "PRODUCTX" | "GEOMEANX" => self.ordered(e, up, args),
            "PRODUCT" | "GEOMEAN" => self.of_column(up, need(0)?),
            "PERCENTILE.INC" | "PERCENTILE.EXC" => {
                let c = self.column_arg(need(0)?, up)?;
                match self.eng.percentile_agg(up, c, need(1)?) {
                    Some(agg) => Ok(X::Agg(agg, c)),
                    None => {
                        let k = self.scalar(need(1)?)?;
                        self.percentile_of(up, c, k)
                    }
                }
            }
            "ISINSCOPE" => Ok(X::Scoped(self.column_arg(need(0)?, up)?)),
            "ISFILTERED" => self.is_filtered(need(0)?),
            "CALCULATE" => {
                let calc = self.filters(args.get(1..).unwrap_or(&[]))?;
                let body = need(0)?;
                let (mut calc, x) = self.calculated(calc, |p| p.scalar(body))?;
                if let [_, Some(filter)] = args {
                    if let Some(as_column) = self.rows_by_column(&x, filter)? {
                        calc = Calc {
                            rows: calc.rows,
                            ..as_column
                        };
                    }
                    calc.by_pair = self.by_pair(&calc, (body, &x), filter)?;
                    calc.met = self.met(&calc, &x)?;
                }
                Ok(X::Calc(Rc::new(calc), Box::new(x)))
            }
            "IF" | "IF.EAGER" => {
                let c = self.scalar(need(0)?)?;
                let results: Vec<&Expr> = [Some(need(1)?), arg(args, 2)].into_iter().flatten().collect();
                let mut of = self.of_one_type(up, &results)?.into_iter();
                let mut next = || of.next().unwrap_or(X::Const(V::Blank));
                Ok(X::If(Box::new([c, next(), next()])))
            }
            "SWITCH" => self.switch(up, args),
            "AND" | "OR" => {
                let (a, b) = (self.scalar(need(0)?)?, self.scalar(need(1)?)?);
                if up == "OR" {
                    return Ok(X::Both(false, Box::new([a, b])));
                }
                // (`AND` reads both)
                let f: Kernel = std::sync::Arc::new(|v| {
                    let (a, b) = (truth(v.get(0)?)?, truth(v.get(1)?)?);
                    Ok(V::Bool(a && b))
                });
                Ok(X::Fun(f, vec![a, b]))
            }
            "COALESCE" => {
                let results: Vec<&Expr> = args.iter().flatten().collect();
                Ok(X::First(self.of_one_type(up, &results)?))
            }
            "IFERROR" => {
                let mut of = self.of_one_type(up, &[need(0)?, need(1)?])?.into_iter();
                let mut next = || Box::new(of.next().unwrap_or(X::Const(V::Blank)));
                Ok(X::Caught(next(), next()))
            }
            "ISERROR" => Ok(X::Fails(Box::new(self.scalar(need(0)?)?))),
            "DIVIDE" => {
                let mut all = vec![self.scalar(need(0)?)?, self.scalar(need(1)?)?];
                self.given = None;
                if let Some(x) = arg(args, 2) {
                    let quotient = quotient_of(e);
                    let types = [self.type_of(&quotient)];
                    all.push(self.last_of(up, &[&quotient, x], &types)?);
                }
                Ok(X::Fun(division(), all))
            }
            "BLANK" => Ok(X::Const(V::Blank)),
            "ISBLANK" => Ok(match self.scalar(need(0)?)? {
                X::Const(v) => X::Const(V::Bool(v.is_blank())),
                x => X::Blank(Box::new(x)),
            }),
            "TRUE" => Ok(X::Const(V::Bool(true))),
            "FALSE" => Ok(X::Const(V::Bool(false))),
            "RELATED" => {
                let c = self.column_arg(need(0)?, up)?;
                let home = self.eng.col_table(c)?;
                let rows = |x: &Context| x.shape.model.filter(|t| *t != home).map(|t| (x.rows, t));
                let around = self.contexts.iter().rev().filter_map(rows).collect();
                self.led_from(around, c)
            }
            "EARLIER" | "EARLIEST" => self.earlier(up, args),
            "SELECTEDVALUE" | "HASONEVALUE" => {
                let c = self.column_arg(need(0)?, up)?;
                let t = Box::new(T::Values(c, true));
                if up == "HASONEVALUE" {
                    return Ok(X::One(t));
                }
                let Some(other) = arg(args, 1) else {
                    return Ok(X::Lone(t, Box::new(X::Const(V::Blank))));
                };
                // (the value of a column has its type, and the function that of both)
                let of = need(0)?;
                let own = self.eng.col_type(c);
                let other_x = self.last_of(up, &[of, other], &[own])?;
                let x = X::Lone(t, Box::new(other_x));
                Ok(match own.zip(self.given.flatten()) {
                    Some((own, to)) => self.turned_into(x, own, to),
                    None => x,
                })
            }
            "DATEDIFF" => {
                let sides = vec![self.scalar(need(0)?)?, self.scalar(need(1)?)?];
                match difference(need(2)?) {
                    Some(f) => Ok(X::Fun(f, sides)),
                    None => undone("DATEDIFF by an unknown interval"),
                }
            }
            _ if let Some(x) = self.more_scalar(up, args)? => Ok(x),
            _ if self.is_table(e) => {
                let (t, shape) = self.table(e)?;
                match shape.cols.len() {
                    1 => Ok(X::Sole(Box::new(t))),
                    _ => undone("a table as a value"),
                }
            }
            _ => self.function(e, up, args),
        }
    }

    /// A function of its arguments' values.
    fn function(&mut self, e: &Expr, up: &str, args: &[Option<Expr>]) -> Out<X> {
        // (`FORMAT` in a language there is no data for is told so by its kernel's absence)
        if let Some(op) =
            Op::of(up, args.len()).filter(|op| *op != Op::Format || self.known.culture.is_some())
            && args.iter().all(Option::is_some)
        {
            return Ok(X::Text(op, self.scalars(args)?));
        }
        if let Some(told) = path_type_told(e) {
            return match &told {
                Expr::Call { args, .. } => self.function(&told, up, args),
                _ => undone("a function that reads more than values"),
            };
        }
        let asked = bridged(e);
        let none = (None, None);
        if asked.is_none() && kernel(up, &vec![None; args.len()], none, &self.known).is_none() {
            // (its name is the cause)
            return undone(format!("{up}() is not evaluated by the preview"));
        }
        if args.iter().all(Option::is_some) && !(0..args.len()).any(|i| word_argument(up, i)) {
            let xs = self.scalars(args)?;
            let with: Vec<Option<V>> = xs
                .iter()
                .map(|x| match x {
                    X::Const(v) => Some(v.clone()),
                    _ => None,
                })
                .collect();
            // (whole numbers a double may not hold are told by the types of the arguments)
            let typed = matches!(
                up,
                "MOD" | "MIN" | "MAX" | "QUOTIENT" | "CEILING" | "FLOOR" | "MROUND"
            );
            let of = match (arg(args, 0), arg(args, 1)) {
                (Some(a), Some(b)) if typed => (self.kind(a), self.kind(b)),
                _ => none,
            };
            if let Some(f) = kernel(up, &with, of, &self.known) {
                return Ok(X::Fun(f, xs));
            }
        }
        let Some((call, names, which)) = asked else {
            return undone("a function that reads more than values");
        };
        let (mut xs, mut types) = (Vec::with_capacity(which.len()), Vec::new());
        for i in which {
            match arg(args, i) {
                Some(a) => {
                    xs.push(self.scalar(a)?);
                    types.push(self.type_of(a));
                }
                None => return undone("a missing argument"),
            }
        }
        // (of constants: asked now)
        let values: Option<Vec<V>> = xs
            .iter()
            .map(|x| match x {
                X::Const(v) => Some(v.clone()),
                _ => None,
            })
            .collect();
        if let Some(values) = values {
            let given: Vec<(&str, Result<V, Fail>)> = names
                .iter()
                .map(String::as_str)
                .zip(values.into_iter().map(Ok))
                .collect();
            let noted = self.eng.noted_types();
            let of = names.iter().zip(&types).map(|(n, t)| (n.clone(), None, *t));
            self.eng.type_tables.extend(of);
            let v = of_given(self.eng, &call, &given);
            self.eng.forget_types(noted);
            if let Ok(v) = v {
                return Ok(X::Const(v));
            }
        }
        Ok(X::Asked(Rc::new(Question { call, names, types }), xs))
    }

    fn switch(&mut self, up: &str, args: &[Option<Expr>]) -> Out<X> {
        let (Some(of), rest) = (arg(args, 0), args.get(1..).unwrap_or(&[])) else {
            return undone("a missing argument");
        };
        let of = self.scalar(of)?;
        let truths = matches!(of, X::Const(V::Bool(true)));
        // (its value is read once)
        let slot = self.fresh();
        let (mut tests, mut results) = (Vec::new(), Vec::new());
        for pair in rest.chunks(2) {
            match pair {
                [Some(w), Some(r)] => {
                    tests.push(self.scalar(w)?);
                    results.push(r);
                }
                [Some(x)] => results.push(x),
                _ => return undone("a missing argument"),
            }
        }
        let mut results = self.of_one_type(up, &results)?;
        let mut otherwise = X::Const(V::Blank);
        if results.len() > tests.len() {
            otherwise = results.pop().unwrap_or(otherwise);
        }
        let same: Kernel = std::sync::Arc::new(|v| {
            let (a, b) = (v.get(0)?, v.get(1)?);
            if a.is_blank() || b.is_blank() {
                return Ok(V::Bool(a.is_blank() && b.is_blank()));
            }
            Ok(V::Bool(super::super::equal_vals(a, b)?))
        });
        for (w, r) in tests.into_iter().zip(results).rev() {
            let value = if truths {
                X::Const(V::Bool(true))
            } else {
                X::Slot(slot)
            };
            // (a condition is the truth it is compared with, or an error)
            let truth = matches!(
                &w,
                X::Cmp("=" | "==" | "<>" | "<" | "<=" | ">" | ">=", ..) | X::Both(..)
            );
            let hit = match truths && truth {
                true => w,
                false => X::Fun(std::sync::Arc::clone(&same), vec![value, w]),
            };
            otherwise = X::If(Box::new([hit, r, otherwise]));
        }
        Ok(match truths {
            true => otherwise,
            false => X::Let(vec![(slot, Bound::X(of))], Box::new(otherwise)),
        })
    }

    fn ranked(&mut self, args: &[Option<Expr>]) -> Out<X> {
        // (its order is a value of the cell: one rank or the other)
        if let Some(e) = arg(args, 3)
            && keyword(e).is_none()
        {
            let order = self.scalar(e)?;
            if !matches!(order, X::Const(_)) {
                return self.ranked_by(order, args);
            }
        }
        let (Some(src), Some(body)) = (arg(args, 0), arg(args, 1)) else {
            return undone("a missing argument");
        };
        let (table, shape) = self.table_read_by(src, &[body])?;
        let (rows, x) = self.within(&shape, |p| p.scalar(body))?;
        let value = self.scalar(arg(args, 2).unwrap_or(body))?;
        let asc = match arg(args, 3).map(|e| (e, keyword(e))) {
            None => false,
            Some((_, Some(k))) if k == "ASC" => true,
            Some((_, Some(k))) if k == "DESC" => false,
            Some((e, _)) => match self.scalar(e)? {
                X::Const(v) => truth(&v)?,
                _ => return undone("RANKX in an order that is not constant"),
            },
        };
        let dense = match arg(args, 4).map(keyword) {
            None => false,
            Some(Some(k)) if k == "SKIP" => false,
            Some(Some(k)) if k == "DENSE" => true,
            Some(None) => false,
            Some(Some(k)) => return Err(Stop::Failed(Fail::Unsupported(format!("RANKX ties `{k}`")))),
        };
        Ok(X::Rank(Box::new(Ranked {
            table,
            rows,
            body: x,
            value,
            asc,
            dense,
        })))
    }

    /// `RANKX` from the least where `order` is true, from the greatest where it is not.
    fn ranked_by(&mut self, order: X, args: &[Option<Expr>]) -> Out<X> {
        let mut one = |asc: bool| {
            let mut args = args.to_vec();
            if let Some(slot) = args.get_mut(3) {
                let span = slot.as_ref().map_or_else(Default::default, Expr::span);
                *slot = Some(Expr::Bool { value: asc, span });
            }
            self.ranked(&args)
        };
        let (up, down) = (one(true)?, one(false)?);
        Ok(X::If(Box::new([order, up, down])))
    }

    /// Whether the filter argument, or the table, reads no row, no cell and no variable.
    fn alone(&mut self, e: &Expr, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => true,
            Expr::Name { name, .. } => self.of_the_query(name),
            Expr::Column {
                table: Some(t),
                name,
                variation: None,
                ..
            } => self.eng.measure_def(Some(t), name).is_none() && self.eng.col_id(t, name).is_some(),
            Expr::Column { .. } => false,
            Expr::Unary { operand, .. } => self.alone(operand, d),
            Expr::Binary { lhs, rhs, .. } => self.alone(lhs, d) && self.alone(rhs, d),
            Expr::Chain { operands, .. } => operands.iter().all(|x| self.alone(x, d)),
            Expr::TableCtor { rows: items, .. } | Expr::Tuple { items, .. } => {
                items.iter().all(|x| self.alone(x, d))
            }
            Expr::Var { .. } => false,
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                let all = |p: &mut Self| args.iter().flatten().all(|a| p.alone(a, d));
                match up.as_str() {
                    "ALL" | "ALLNOBLANKROW" | "REMOVEFILTERS" | "ALLCROSSFILTERED" | "ALLEXCEPT"
                    | "USERELATIONSHIP" | "CROSSFILTER" | "ALLSELECTED" => (up != "ALLSELECTED"
                        || self.shown && (!self.pairs || args.is_empty()))
                        && args.iter().flatten().all(|a| {
                            matches!(a, Expr::Column { table: Some(_), .. })
                                || matches!(a, Expr::Name { name, .. } if self.eng.table_id(name).is_some())
                                || keyword(a).is_some()
                        }),
                    "FILTER" | "KEEPFILTERS" | "TREATAS" | "CROSSJOIN" => all(self),
                    _ => bridged(e).is_some() && !matches!(up.as_str(), "EARLIER" | "PATH") && all(self),
                }
            }
        }
    }

    /// What the filter arguments of `CALCULATE` do.
    fn filters(&mut self, args: &[Option<Expr>]) -> Out<Calc> {
        let mut calc = Calc::default();
        for (at, a) in args.iter().flatten().enumerate() {
            self.turns |= super::run::changes_relationships(a);
            if self.alone(a, 0) {
                // (a column taken for the filter's own may be that of a row around: read below, among them)
                if let Some(same) = self.same_or_rowful(a, true)? {
                    if calc.same.is_empty() {
                        calc.places.same = at;
                    }
                    calc.same.push(same);
                    continue;
                }
            }
            let (mut of, mut keep) = (a, false);
            while let Expr::Call { name, args, .. } = of
                && name.eq_ignore_ascii_case("KEEPFILTERS")
                && let Some(x) = arg(args, 0)
            {
                (of, keep) = (x, true);
            }
            // (it goes back to the filters around whether they are kept or not)
            if let Expr::Call { name, args, .. } = of
                && name.eq_ignore_ascii_case("ALLSELECTED")
            {
                let cols = self.columns_named(args)?;
                self.goes_back = true;
                calc.selected.push(cols);
                continue;
            }
            let mut over_calendar = false;
            // (a function of dates over a calendar replaces the filters on the calendar's columns)
            if let Expr::Call { name, args, .. } = of
                && let up = name.to_ascii_uppercase()
                && super::super::calendar_ti::takes_calendar(&up)
                && let Some(cal) = arg(args, 0).and_then(|a| self.eng.calendar_of(a))
            {
                if calc.same.is_empty() {
                    calc.places.same = at;
                }
                calc.same
                    .push(Same::modifier(self.eng.freed(cal.replaced(&up), a.span())));
                over_calendar = true;
            }
            let selected = self.among_selected(of);
            let written = selected.as_ref().map_or(of, |(_, all)| all);
            if self.compared((written, keep), at, &mut calc)? {
                if let (Some(_), Expr::Call { args, .. }) = (&selected, of)
                    && let Some(source) = arg(args, 0).filter(|x| !self.alone(x, 0))
                {
                    let kept = self.kept(source, keep)?;
                    calc.places.kept.push(at);
                    calc.kept.push(kept);
                } else if let Some((values, _)) = &selected {
                    if calc.same.is_empty() {
                        calc.places.same = at;
                    }
                    let mut values = self.same(values, true)?;
                    values.keep = keep;
                    calc.same.push(values);
                }
            } else {
                let kept = self.kept(of, keep)?;
                if let (true, Keeps::Column(_, c)) = (over_calendar, &kept.keeps) {
                    calc.tagged.push(*c);
                }
                calc.places.kept.push(at);
                calc.kept.push(kept);
            }
        }
        Ok(calc)
    }

    /// The filter argument `e`, which reads no row; `alone`: nor what filters there are.
    fn same(&mut self, e: &Expr, alone: bool) -> Out<Same> {
        match self.same_or_rowful(e, alone)? {
            Some(same) => Ok(same),
            None => undone("a filter that depends on the row or the cell"),
        }
    }

    /// [`Planner::same`]; `None`: it reads a column that none of its own rows has, and there are rows around it.
    fn same_or_rowful(&mut self, e: &Expr, alone: bool) -> Out<Option<Same>> {
        let (mut of, mut keep) = (e, false);
        while let Expr::Call { name, args, .. } = of
            && name.eq_ignore_ascii_case("KEEPFILTERS")
            && let Some(x) = arg(args, 0)
        {
            (of, keep) = (x, true);
        }
        let mut frees = None;
        if let Expr::Call { name, args, .. } = of {
            let up = name.to_ascii_uppercase();
            let known = [
                "ALL",
                "REMOVEFILTERS",
                "ALLSELECTED",
                "ALLNOBLANKROW",
                "ALLCROSSFILTERED",
                "ALLEXCEPT",
                "USERELATIONSHIP",
                "CROSSFILTER",
            ];
            if known.contains(&up.as_str()) {
                return Ok(Some(Same::modifier(of.clone())));
            }
            if super::super::calendar_ti::takes_calendar(&up)
                && let Some(cal) = arg(args, 0).and_then(|a| self.eng.calendar_of(a))
            {
                frees = Some(cal.replaced(&up).clone());
            }
        }
        // (it sees neither the rows around nor the variables beside: those of the query)
        let contexts = std::mem::take(&mut self.contexts);
        let group = self.group.take();
        let missed = std::mem::replace(&mut self.missed, false);
        let made = self.filter_table(of);
        let rowful = std::mem::replace(&mut self.missed, missed) && !contexts.is_empty();
        self.contexts = contexts;
        self.group = group;
        if rowful {
            return Ok(None);
        }
        let (t, shape) = made?;
        Ok(Some(Same {
            written: of.clone(),
            keep,
            table: Some(Rc::new((t, shape.cols))),
            alone: alone && !names_shown(of, 0),
            of_query: !alone && frees.is_none() && !self.names_locals(of, 0),
            frees,
        }))
    }

    /// Whether `e` names a variable that is not the query's.
    fn names_locals(&self, e: &Expr, depth: usize) -> bool {
        let d = depth.saturating_add(1);
        match e {
            Expr::Name { name, .. } => self.var(name).is_some() && !self.of_the_query(name),
            e => {
                depth > MAX_DEPTH
                    || super::super::once::inside(e)
                        .into_iter()
                        .any(|x| self.names_locals(x, d))
            }
        }
    }

    /// Whether `name` is a variable of the query, which no other hides, that a filter may read.
    fn of_the_query(&self, name: &str) -> bool {
        let mut last = self.vars.iter().enumerate().rev();
        let at = last.find(|(_, (n, _))| n.same_name(name)).map(|(i, _)| i);
        let known = self.env.iter().any(|(n, _)| n.same_name(name));
        known && at.is_none_or(|i| i < self.of_query)
    }

    /// The rows of `rows` where each value is a constant.
    fn of_constants(&mut self, rows: &[Expr]) -> Out<Option<(T, Shape)>> {
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let items = match r {
                Expr::Tuple { items, .. } => items.as_slice(),
                other => std::slice::from_ref(other),
            };
            let mut row = Vec::with_capacity(items.len());
            for x in items {
                if reads_data(x, &self.env, 0) {
                    return Ok(None);
                }
                match self.scalar(x)? {
                    X::Const(v) => row.push(v),
                    _ => return Ok(None),
                }
            }
            out.push(row);
        }
        let made = match self.eng.constructed(rows, out) {
            Ok(made) => made,
            Err(f) => return Self::failing(f, Vec::new()).map(Some),
        };
        let cols = self.eng.tab_cols(&made);
        Ok(Some((T::Made(Rc::new(made)), Shape { cols, model: None })))
    }

    /// The columns that the arguments of `ALLSELECTED` are; `None`: every one.
    fn columns_named(&mut self, args: &[Option<Expr>]) -> Out<Option<HashSet<ColId>>> {
        let mut cols = HashSet::new();
        for a in args.iter().flatten() {
            match (a, self.model_column(a)) {
                (_, Some(c)) => {
                    cols.insert(c);
                }
                (Expr::Name { name, .. }, _) => match self.eng.table_id(name) {
                    Some(t) => cols.extend(self.eng.expanded_cols(t)),
                    None => return undone("an unknown table"),
                },
                _ => return undone("ALLSELECTED of something other than columns"),
            }
        }
        Ok(args.iter().any(Option::is_some).then_some(cols))
    }

    /// What `FILTER(ALL(T), T[c] > x)` does to `x`, made of aggregations, as filters of columns: every filter of the table taken away, or
    /// the rows that `ALLSELECTED` gives, then the comparison. `None`: another filter, a table that leads to others, which its rows filter too, or a value that may tell
    /// rows of a table from values of a column (`ISFILTERED`, `ALL` of one of the columns).
    fn rows_by_column(&mut self, x: &X, filter: &Expr) -> Out<Option<Calc>> {
        let Expr::Call { name, args, .. } = filter else {
            return Ok(None);
        };
        let (true, true, [Some(source), Some(test)]) = (
            of_aggregations(x, 0),
            name.eq_ignore_ascii_case("FILTER"),
            args.as_slice(),
        ) else {
            return Ok(None);
        };
        let Expr::Call { name, args: of, .. } = source else {
            return Ok(None);
        };
        // (the rows selected are one table for all the cells, unless there are rows around that it goes back to)
        let selected = name.eq_ignore_ascii_case("ALLSELECTED") && self.alone(source, 0);
        let ([Some(Expr::Name { name: table, .. })], true) =
            (of.as_slice(), name.eq_ignore_ascii_case("ALL") || selected)
        else {
            return Ok(None);
        };
        let Some(home) = self.eng.table_id(table).filter(|_| self.var(table).is_none()) else {
            return Ok(None);
        };
        let Expr::Binary { lhs, rhs, .. } = test else {
            return Ok(None);
        };
        let leads = self.eng.expanded_by(home, &|_, _| true).len() > 1
            || (self.eng.rels.iter()).any(|r| r.to_t == home && r.from_one);
        let mut own = None;
        for side in [lhs, rhs] {
            if matches!(side.as_ref(), Expr::Column { table: Some(_), .. })
                && let Some(c) = self.model_column(side)
                && self.eng.col_table(c)? == home
            {
                own = Some(side.as_ref().clone());
            }
        }
        let Some(own) = own.filter(|_| !leads) else {
            return Ok(None);
        };
        let mut all = source.clone();
        if let Expr::Call { name, args, .. } = &mut all {
            *name = "ALL".to_string();
            *args = vec![Some(own)];
        }
        let mut by_value = filter.clone();
        if let Expr::Call { args, .. } = &mut by_value
            && let Some(slot) = args.first_mut()
        {
            *slot = Some(all);
        }
        let mut rows = source.clone();
        if selected {
            rows = filter.clone();
            if let Expr::Call { args, .. } = &mut rows
                && let Some(slot) = args.get_mut(1)
            {
                let span = source.span();
                *slot = Some(Expr::Bool { value: true, span });
            }
        }
        let made = self.filters(&[Some(rows), Some(by_value)])?;
        let one = made.when.len().saturating_add(made.set.len()) == 1;
        Ok(Some(made).filter(|c| one && c.kept.is_empty() && c.selected.is_empty()))
    }

    /// `FILTER(ALLSELECTED(T[c]), T[c] > x)` as the two filters it is: the values that `ALLSELECTED` gives, one table for all
    /// the cells unless there are rows around that it goes back to, and the comparison among all the values. `None`: another
    /// filter.
    fn among_selected(&mut self, of: &Expr) -> Option<(Expr, Expr)> {
        let Expr::Call { name, args, .. } = of else {
            return None;
        };
        let [Some(source), Some(_)] = args.as_slice() else {
            return None;
        };
        let Expr::Call {
            name: selected,
            args: cols,
            ..
        } = source
        else {
            return None;
        };
        let one = matches!(cols.as_slice(), [Some(Expr::Column { .. })]);
        let written = name.eq_ignore_ascii_case("FILTER") && selected.eq_ignore_ascii_case("ALLSELECTED");
        if !(one && written) {
            return None;
        }
        // (as a table: by itself it would give back the filters there were)
        let with = |first: &Expr, test: Option<Expr>| {
            let mut made = of.clone();
            if let Expr::Call { args, .. } = &mut made {
                if let Some(slot) = args.first_mut() {
                    *slot = Some(first.clone());
                }
                if let (Some(slot), Some(test)) = (args.get_mut(1), test) {
                    *slot = Some(test);
                }
            }
            made
        };
        let mut all = source.clone();
        if let Expr::Call { name, .. } = &mut all {
            *name = "ALL".to_string();
        }
        let holds = Expr::Bool {
            value: true,
            span: of.span(),
        };
        Some((with(source, Some(holds)), with(&all, None)))
    }

    /// The condition of a filter written in full on one column: `FILTER(ALL(T[c]), T[c] > x)`.
    fn condition_on<'e>(&mut self, of: &'e Expr) -> Option<(ColId, &'e Expr)> {
        let Expr::Call { name, args, .. } = of else {
            return None;
        };
        let (
            Expr::Call {
                name: all,
                args: of_all,
                ..
            },
            x,
        ) = (arg(args, 0)?, arg(args, 1)?)
        else {
            return None;
        };
        let [Some(c)] = of_all.as_slice() else {
            return None;
        };
        let written = name.eq_ignore_ascii_case("FILTER") && all.eq_ignore_ascii_case("ALL");
        Some((self.model_column(c).filter(|_| written)?, x))
    }

    /// Takes the filter `of` as a column compared with a value of the row; `false`: it is something else.
    fn compared(&mut self, (of, keep): (&Expr, bool), at: usize, calc: &mut Calc) -> Out<bool> {
        let (of, only) = match self.condition_on(of) {
            Some((c, x)) => (x, Some(c)),
            None => (of, None),
        };
        let Expr::Binary { op, lhs, rhs, .. } = of else {
            return Ok(false);
        };
        if comparison(op, false, &self.known).is_none() {
            return Ok(false);
        }
        let named = |p: &mut Self, e: &Expr| match e {
            Expr::Column {
                table: Some(t), name, ..
            } if p.eng.measure_def(Some(t), name).is_none() => p.model_column(e),
            _ => None,
        };
        let (c, value, op) = match (named(self, lhs), named(self, rhs)) {
            (Some(c), None) => (c, rhs, op.as_str()),
            (None, Some(c)) => {
                let flipped = [("<", ">"), ("<=", ">="), (">", "<"), (">=", "<=")];
                let op = flipped
                    .iter()
                    .find(|(o, _)| o == op)
                    .map_or(op.as_str(), |(_, f)| *f);
                (c, lhs, op)
            }
            _ => return Ok(false),
        };
        let value: &Expr = value;
        if only.is_some_and(|o| o != c)
            || self.reads_columns(value)
            || self.enters_the_row(value, 0)
            || self.names_in_a_row(value, c, 0)
        {
            return Ok(false);
        }
        let x = self.scalar(value)?;
        // (a constant that a variable holds)
        let stored = match value {
            Expr::Name { name, .. } => matches!(self.var(name), Some(Var::Const(_, true))),
            _ => matches!(x, X::Const(_)),
        };
        match comparison(op, stored, &self.known) {
            Some(f) if op == "==" && !stored => {
                calc.places.set.push(at);
                calc.set.push((c, f, x, keep));
            }
            Some(f) => {
                let known = ["=", "==", "<>", "<", "<=", ">", ">="];
                let op = known.into_iter().find(|o| *o == op).unwrap_or_default();
                calc.places.when.push(at);
                calc.when.push((c, (op, f), x, keep));
            }
            None => return undone("a filter that depends on the row or the cell"),
        }
        Ok(true)
    }

    /// The filter `of` as a table: itself, or the values of its columns for which it holds.
    fn filter_table(&mut self, of: &Expr) -> Out<(T, Shape)> {
        if self.is_table(of) {
            return self.table(of);
        }
        let mut cols: Vec<Expr> = Vec::new();
        self.filtered_columns(of, &mut cols, 0)?;
        if cols.is_empty() {
            let why = "a CALCULATE filter that references no column";
            return Self::failing(Fail::Unsupported(why.into()), Vec::new());
        }
        let call = |name: &str, args: Vec<Option<Expr>>| Expr::Call {
            name: name.to_string(),
            name_span: of.span(),
            args,
            span: of.span(),
        };
        let all = call("ALL", cols.into_iter().map(Some).collect());
        self.table(&call("FILTER", vec![Some(all), Some(of.clone())]))
    }

    /// The filter `of` as a table for each row.
    pub(super) fn kept(&mut self, of: &Expr, keep: bool) -> Out<Kept> {
        let (table, shape) = self.filter_table(of)?;
        let lineage: Vec<(usize, ColId)> = shape
            .cols
            .iter()
            .enumerate()
            .filter_map(|(i, c)| Some((i, c.lin?)))
            .collect();
        let keeps = keeps(self.eng, shape.model, lineage)?;
        Ok(Kept {
            table,
            keeps,
            keep,
            dates: true,
        })
    }

    /// The columns a condition given as a filter is about: those it names outside an aggregation.
    fn filtered_columns(&mut self, e: &Expr, out: &mut Vec<Expr>, depth: usize) -> Out<()> {
        if depth > MAX_DEPTH {
            return undone("an expression nested too deeply");
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Column {
                table: Some(t), name, ..
            } if self.eng.measure_def(Some(t), name).is_none() => {
                // (a variation is a column of a table of dates)
                let Some(c) = self.model_column(e) else {
                    return undone("a filter on an unknown column");
                };
                let mut there = false;
                for x in out.iter() {
                    there |= self.model_column(x) == Some(c);
                }
                if !there {
                    out.push(e.clone());
                }
                Ok(())
            }
            Expr::Unary { operand, .. } => self.filtered_columns(operand, out, d),
            Expr::Chain { operands, .. } => {
                operands.iter().try_for_each(|x| self.filtered_columns(x, out, d))
            }
            Expr::Binary { lhs, rhs, .. } => {
                self.filtered_columns(lhs, out, d)?;
                self.filtered_columns(rhs, out, d)
            }
            Expr::Call { name, args, .. }
                if super::super::storage::pure_function(&name.to_ascii_uppercase(), args.len()) =>
            {
                args.iter()
                    .flatten()
                    .try_for_each(|a| self.filtered_columns(a, out, d))
            }
            Expr::Tuple { items, .. } => items.iter().try_for_each(|x| self.filtered_columns(x, out, d)),
            Expr::Number { .. }
            | Expr::Str { .. }
            | Expr::Date { .. }
            | Expr::Bool { .. }
            | Expr::Name { .. }
            | Expr::TableCtor { .. }
            | Expr::Call { .. } => Ok(()),
            Expr::Var { bindings, body, .. } => {
                let mut of = bindings.iter().map(|b| &b.value);
                of.try_for_each(|x| self.filtered_columns(x, out, d))?;
                self.filtered_columns(body, out, d)
            }
            _ => undone("a filter that depends on the row or the cell"),
        }
    }

    /// Whether `e`, in the rows of a filter, may make filters of them, or read them: a measure, `CALCULATE`, a function of dates of a
    /// column (`CALCULATETABLE(DISTINCT(column))`, https://dax.guide/lastdate/), `EARLIER`. What is not known to read the
    /// filter context alone may.
    fn enters_the_row(&mut self, e: &Expr, depth: usize) -> bool {
        let d = depth.saturating_add(1);
        match e {
            _ if depth > MAX_DEPTH => true,
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => false,
            Expr::Name { .. } => false,
            Expr::Column {
                table: Some(t), name, ..
            } => self.eng.measure_def(Some(t), name).is_some(),
            // (a measure, or a column that a table made in the value has)
            Expr::Column { name, .. } => self.eng.measure_def(None, name).is_some(),
            Expr::Unary { operand, .. } => self.enters_the_row(operand, d),
            Expr::Binary { lhs, rhs, .. } => self.enters_the_row(lhs, d) || self.enters_the_row(rhs, d),
            Expr::Chain { operands: items, .. }
            | Expr::Tuple { items, .. }
            | Expr::TableCtor { rows: items, .. } => items.iter().any(|x| self.enters_the_row(x, d)),
            Expr::Var { bindings, body, .. } => {
                bindings.iter().any(|b| self.enters_the_row(&b.value, d)) || self.enters_the_row(body, d)
            }
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                let known = [
                    "COUNTROWS",
                    "ISEMPTY",
                    "SUMX",
                    "AVERAGEX",
                    "MINX",
                    "MAXX",
                    "COUNTX",
                    "COUNTAX",
                    "PRODUCTX",
                    "MEDIANX",
                    "CONCATENATEX",
                    "FILTER",
                    "VALUES",
                    "DISTINCT",
                    "ALL",
                    "ALLNOBLANKROW",
                    "SELECTEDVALUE",
                    "HASONEVALUE",
                    "ISINSCOPE",
                    "ISFILTERED",
                    "ISCROSSFILTERED",
                    "HASONEFILTER",
                    "TOPN",
                    "ADDCOLUMNS",
                    "SELECTCOLUMNS",
                    "SUMMARIZE",
                    "CROSSJOIN",
                    "UNION",
                    "INTERSECT",
                    "EXCEPT",
                    "TREATAS",
                    "TODAY",
                    "NOW",
                    "UTCNOW",
                    "UTCTODAY",
                    "MEDIAN",
                    "PERCENTILE.INC",
                    "PERCENTILE.EXC",
                    "PRODUCT",
                    "GEOMEAN",
                    "USERNAME",
                    "USERPRINCIPALNAME",
                    "USERCULTURE",
                ];
                let safe = known.contains(&up.as_str())
                    || agg_function(&up, args.len()).is_some()
                    || super::super::storage::pure_function(&up, args.len());
                !safe || args.iter().flatten().any(|x| self.enters_the_row(x, d))
            }
        }
    }

    /// Whether `e`, the value a filter on the column `c` compares it with, may name `c` inside an iterator whose rows do not have it:
    /// it is then that of the filter's row, another value for each
    /// (<https://learn.microsoft.com/dax/calculate-function-dax>, "Boolean filter expressions").
    fn names_in_a_row(&mut self, e: &Expr, c: ColId, depth: usize) -> bool {
        let d = depth.saturating_add(1);
        match e {
            _ if depth > MAX_DEPTH => true,
            Expr::Column { name, .. } => match self.model_column(e) {
                Some(named) => named == c,
                None => self.is_named(c, name),
            },
            Expr::Unary { operand, .. } => self.names_in_a_row(operand, c, d),
            Expr::Binary { lhs, rhs, .. } => self.names_in_a_row(lhs, c, d) || self.names_in_a_row(rhs, c, d),
            Expr::Chain { operands: items, .. }
            | Expr::Tuple { items, .. }
            | Expr::TableCtor { rows: items, .. } => items.iter().any(|x| self.names_in_a_row(x, c, d)),
            Expr::Var { bindings, body, .. } => {
                bindings.iter().any(|b| self.names_in_a_row(&b.value, c, d))
                    || self.names_in_a_row(body, c, d)
            }
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                // (a column that a function takes as such, not its value)
                let taken = |i: usize| match up.as_str() {
                    "SELECTEDVALUE" => i == 0,
                    "VALUES" | "DISTINCT" | "ALL" | "ALLNOBLANKROW" | "HASONEVALUE" | "ISINSCOPE"
                    | "ISFILTERED" | "ISCROSSFILTERED" | "HASONEFILTER" | "SUMMARIZE" | "TREATAS" => true,
                    // (the percentile itself is a value)
                    "PERCENTILE.INC" | "PERCENTILE.EXC" => i == 0,
                    "PRODUCT" | "GEOMEAN" => true,
                    _ => agg_function(&up, args.len()).is_some(),
                };
                let source = usize::from(up == "TOPN");
                let iterates = matches!(
                    up.as_str(),
                    "FILTER" | "ADDCOLUMNS" | "SELECTCOLUMNS" | "TOPN" | "CONCATENATEX"
                ) || up.ends_with('X');
                let has = iterates && arg(args, source).is_some_and(|t| self.rows_have(t, c, d));
                args.iter().enumerate().any(|(i, a)| match a {
                    None => false,
                    Some(Expr::Column { .. }) if taken(i) => false,
                    // (what the iterator computes in its rows)
                    Some(_) if has && i > source => false,
                    Some(a) => self.names_in_a_row(a, c, d),
                })
            }
            _ => false,
        }
    }

    /// Whether `name` is that of the column `c`.
    fn is_named(&self, c: ColId, name: &str) -> bool {
        let own = self.eng.cols.get(c).map(|c| c.name.to_lowercase());
        own.is_none_or(|own| own == name.to_lowercase())
    }

    /// Whether the rows of the table `t` surely have the column `c` of the model.
    fn rows_have(&mut self, t: &Expr, c: ColId, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        let d = depth.saturating_add(1);
        match t {
            Expr::Name { name, .. } if self.var(name).is_none() => {
                let home = self.eng.col_table(c).ok();
                home.is_some() && self.eng.table_id(name) == home
            }
            Expr::Column { .. } => self.model_column(t) == Some(c),
            Expr::Call { name, args, .. } => {
                let of = match name.to_ascii_uppercase().as_str() {
                    "VALUES" | "DISTINCT" | "ALLNOBLANKROW" | "FILTER" | "ADDCOLUMNS" => 0,
                    "ALL" if args.len() == 1 => 0,
                    "TOPN" => 1,
                    // (each is a column it groups by)
                    "SUMMARIZE" => {
                        let mut by = args.iter().skip(1).flatten();
                        return by.any(|x| self.model_column(x) == Some(c));
                    }
                    _ => return false,
                };
                arg(args, of).is_some_and(|t| self.rows_have(t, c, d))
            }
            _ => false,
        }
    }

    /// Whether the value of a filter names a column itself: one of the filter's, not of the row.
    fn reads_columns(&mut self, e: &Expr) -> bool {
        match e {
            Expr::Column {
                table: Some(t), name, ..
            } => self.eng.measure_def(Some(t), name).is_none(),
            Expr::Unary { operand, .. } => self.reads_columns(operand),
            Expr::Binary { lhs, rhs, .. } => self.reads_columns(lhs) || self.reads_columns(rhs),
            Expr::Chain { operands, .. } => operands.iter().any(|x| self.reads_columns(x)),
            Expr::Var { bindings, body, .. } => {
                bindings.iter().any(|b| self.reads_columns(&b.value)) || self.reads_columns(body)
            }
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                // (an aggregation or an iterator reads its own)
                super::super::storage::pure_function(&up, args.len())
                    && args.iter().flatten().any(|a| self.reads_columns(a))
            }
            _ => false,
        }
    }

    fn model_shape(&self, t: TabId) -> Shape {
        Shape {
            cols: self.eng.value_cols(t).into_iter().map(TCol::of).collect(),
            model: Some(t),
        }
    }

    pub(super) fn table(&mut self, e: &Expr) -> Out<(T, Shape)> {
        let (t, shape) = self.leveled(e)?;
        Ok((self.unleveled(t, &shape)?, shape))
    }

    /// The table `t` without the column that tells the level of its rows, when it has one.
    fn unleveled(&mut self, t: T, shape: &Shape) -> Out<T> {
        let T::Levels(t, _) = t else { return Ok(t) };
        let (rows, xs) = self.within(shape, |p| {
            let rows = p.contexts.last().map_or(0, |c| c.rows);
            Ok((0..shape.cols.len()).map(|i| X::Row(rows, i)).collect())
        })?;
        Ok(T::Select(t, rows, false, xs))
    }

    /// What `exprs`, read in each row of the table, make of its levels; `None`: they read more than its columns.
    fn levels_read(&mut self, l: &ByLevel, shape: &Shape, exprs: &[&Expr]) -> Out<ByLevel> {
        self.eng.no_transition(exprs, &shape.cols)?;
        let mut read = l.read.clone();
        let own = |p: &mut Self, e: &Expr, read: &mut Vec<bool>| p.eng.level_reads(e, &shape.cols, read, 0);
        let whole = l.whole || !exprs.iter().all(|e| own(self, e, &mut read));
        Ok(ByLevel {
            read,
            whole,
            by: l.by,
        })
    }

    /// The table `e` as a reader that evaluates `exprs` in each of its rows sees it.
    fn table_read_by(&mut self, e: &Expr, exprs: &[&Expr]) -> Out<(T, Shape)> {
        let (mut t, shape) = self.leveled(e)?;
        if let T::Joined(j) = &mut t {
            let mut read = vec![false; shape.cols.len()];
            let all = (exprs.iter()).all(|e| self.eng.level_reads(e, &shape.cols, &mut read, 0));
            if all {
                j.unread = read.iter().map(|r| !r).collect();
            }
        }
        let T::Levels(inner, l) = t else {
            return Ok((t, shape));
        };
        let l = self.levels_read(&l, &shape, exprs)?;
        if l.whole {
            return Ok((self.unleveled(T::Levels(inner, l), &shape)?, shape));
        }
        let width = shape.cols.len();
        let read = l.read.iter().enumerate().filter(|(_, r)| **r).map(|(i, _)| i);
        Ok((
            T::First(inner, read.chain(width..width.saturating_add(l.by)).collect()),
            shape,
        ))
    }

    /// The table `e`, with the level of each row when it has subtotals.
    fn leveled(&mut self, e: &Expr) -> Out<(T, Shape)> {
        self.within_bounds()?;
        self.depth = self.depth.saturating_add(1);
        let r = roomy_in(self, |p| &mut *p.eng, |p| p.table_of(e));
        self.depth = self.depth.saturating_sub(1);
        r
    }

    fn table_of(&mut self, e: &Expr) -> Out<(T, Shape)> {
        match e {
            Expr::Name { name, .. } => {
                if let Some(v) = self.var(name) {
                    return match v {
                        Var::T(s, shape, None) => Ok((T::Slot(*s), shape.clone())),
                        Var::T(s, shape, Some(l)) => {
                            Ok((T::Levels(Box::new(T::Slot(*s)), l.clone()), shape.clone()))
                        }
                        _ => undone("a value as a table"),
                    };
                }
                match self.eng.table_id(name) {
                    Some(t) => Ok((T::Model(t, false), self.model_shape(t))),
                    _ => Self::failing(Fail::Unsupported(format!("unknown table `{name}`")), Vec::new()),
                }
            }
            Expr::Var { bindings, body, .. } => {
                let (made, (t, shape)) = self.scoped(bindings, |p| p.leveled(body))?;
                Ok(match (made.is_empty(), t) {
                    (true, t) => (t, shape),
                    (false, T::Levels(t, l)) => (T::Levels(Box::new(T::Let(made, t)), l), shape),
                    (false, t) => (T::Let(made, Box::new(t)), shape),
                })
            }
            Expr::Call { name, args, .. } => self.table_call(e, &name.to_ascii_uppercase(), args),
            // (`alone` takes a column for the filter's own: here it is a row's)
            Expr::TableCtor { rows, .. } => match self.of_constants(rows)? {
                Some(made) => Ok(made),
                None => self.constructed(rows),
            },
            _ => undone("an expression that is not a table where a table is expected"),
        }
    }

    /// The names and expressions of the columns a table function makes, in the rows of `shape`.
    /// Whether `e` may give a value of another number type than its own; a column made here is known by what makes it.
    fn stands_in(&self, e: &Expr) -> bool {
        let made = match e {
            Expr::Column {
                table: None, name, ..
            } => self.stand_ins.get(&name.to_lowercase()),
            _ => None,
        };
        made.copied().unwrap_or_else(|| may_stand_in(e, MAX_EXPR_DEPTH))
    }

    /// Whether every value of `e` that is not blank is of its type: a column of the model, a product of some, or a column made
    /// here of such. (Not a sum: beside a blank amount it is the other number.)
    fn is_as_typed(&mut self, e: &Expr, depth: usize) -> bool {
        let d = depth.saturating_add(1);
        match e {
            Expr::Column { table: None, .. } => !self.stands_in(e),
            Expr::Column { .. } => self.model_column(e).is_some(),
            Expr::Binary { op, lhs, rhs, .. } if op == "*" && d < MAX_DEPTH => {
                let mut side = |e: &Expr| matches!(e, Expr::Number { .. }) || self.is_as_typed(e, d);
                side(lhs) && side(rhs)
            }
            _ => false,
        }
    }

    /// Notes of the column `name`, made by `e`, whether it may ([`Planner::stands_in`]).
    fn note_stand_in(&mut self, name: &str, e: &Expr) {
        let may = !self.is_as_typed(e, 0);
        *self.stand_ins.entry(name.to_lowercase()).or_default() |= may;
    }

    /// The type that its branches give a column made by `e` of rows with the columns `of`, where it has no one type `ty`
    /// otherwise: what adds the column up adds such values.
    pub(super) fn by_branches(&mut self, ty: Option<DataType>, e: &Expr, of: &[TCol]) -> Option<DataType> {
        if ty.is_some() || !self.eng.has_currency {
            return None;
        }
        let mut scope = of.to_vec();
        scope.extend(self.scope());
        self.type_among(e, scope, true)
    }

    /// The column `name` made by `e`, of the type `ty`, in rows with the columns `of`.
    pub(super) fn column_made(&mut self, name: &str, ty: Option<DataType>, e: &Expr, of: &[TCol]) -> TCol {
        TCol {
            by_branches: self.by_branches(ty, e, of),
            ..TCol::named(name, ty)
        }
    }

    fn made(&mut self, items: &[(String, &Expr)], shape: &Shape) -> Out<(Rows, Vec<TCol>, Vec<X>)> {
        let mut cols = Vec::with_capacity(items.len());
        for (n, e) in items {
            let ty = self.eng.type_in(e, &shape.cols);
            let made = self.column_made(n, ty, e, &shape.cols);
            cols.push(made);
            self.note_stand_in(n, e);
        }
        let (rows, xs) = self.within(shape, |p| items.iter().map(|(_, e)| p.scalar(e)).collect())?;
        Ok((rows, cols, xs))
    }

    fn table_call(&mut self, e: &Expr, up: &str, args: &[Option<Expr>]) -> Out<(T, Shape)> {
        let need = |i: usize| match arg(args, i) {
            Some(a) => Ok(a),
            None => undone("a missing argument"),
        };
        if let Some(made) = self.more_table(e, up, args)? {
            return Ok(made);
        }
        match up {
            "VALUES" | "DISTINCT" => match need(0)? {
                of @ Expr::Column { .. } => match self.model_column(of) {
                    Some(c) => Ok((
                        T::Values(c, up == "VALUES"),
                        Shape {
                            cols: vec![TCol::of(c)],
                            model: None,
                        },
                    )),
                    None => {
                        let held = matches!(of, Expr::Column { table, name, .. }
                            if !self.holding(table.as_deref(), name).is_empty());
                        if let (false, Expr::Column { table, name, .. }) = (held, of) {
                            self.eng.resolve_col(of, table.as_deref(), name, &[])?;
                        }
                        Err(Stop::Failed(Fail::Unsupported(format!(
                            "{up}() of a column added by an iterator"
                        ))))
                    }
                },
                Expr::Name { name, .. }
                    if up == "VALUES" && self.var(name).is_none() && self.eng.table_id(name).is_some() =>
                {
                    match self.table(need(0)?)? {
                        (T::Model(t, _), shape) => Ok((T::Model(t, true), shape)),
                        _ => undone("the values of a table of the model"),
                    }
                }
                of => {
                    let (t, shape) = self.table(of)?;
                    if let Some(home) = shape.model
                        && self.eng.unique_col(home)?.is_some()
                    {
                        // (no two of its rows are the same)
                        return Ok((t, shape));
                    }
                    Ok((T::Distinct(Box::new(t)), shape))
                }
            },
            "ALL" | "ALLNOBLANKROW" | "ALLSELECTED" if self.alone(e, 0) && !args.is_empty() => {
                let mut cols = Vec::new();
                if let [Some(Expr::Name { name, .. })] = args {
                    return match self.eng.table_id(name) {
                        Some(t) => Ok((T::Fixed(every(up), Every::Rows(t)), self.model_shape(t))),
                        _ => Self::failing(Fail::Unsupported(format!("{up}() of `{name}`")), Vec::new()),
                    };
                }
                for a in args.iter().flatten() {
                    match self.model_column(a) {
                        Some(c) => cols.push(c),
                        None => return undone("every row of a table"),
                    }
                }
                let shape = Shape {
                    cols: cols.iter().map(|c| TCol::of(*c)).collect(),
                    model: None,
                };
                let all = match self.by_clauses {
                    true => Every::Clauses(cols),
                    false => Every::Values(cols),
                };
                Ok((T::Fixed(every(up), all), shape))
            }
            "ALLSELECTED" if !self.shown || self.pairs => {
                let named = self.columns_named(args)?.filter(|_| self.pairs);
                let (t, shape) = match args {
                    [Some(Expr::Name { name, .. })] => match self.eng.table_id(name) {
                        Some(t) => (T::Model(t, true), self.model_shape(t)),
                        _ => {
                            return Self::failing(
                                Fail::Unsupported(format!("{up}() of `{name}`")),
                                Vec::new(),
                            );
                        }
                    },
                    [Some(a)] => match self.model_column(a) {
                        Some(c) => (
                            T::Values(c, true),
                            Shape {
                                cols: vec![TCol::of(c)],
                                model: None,
                            },
                        ),
                        None => return undone("ALLSELECTED of something other than columns"),
                    },
                    several => {
                        let mut cols = Vec::with_capacity(several.len());
                        for a in several.iter().flatten() {
                            match self.model_column(a) {
                                Some(c) => cols.push(c),
                                None => return undone("ALLSELECTED of something other than columns"),
                            }
                        }
                        // (a filter on another column of their table is not kept)
                        let others = match self.by_clauses {
                            true => HashSet::new(),
                            false => self.eng.others_of(&cols)?,
                        };
                        let (t, shape) = self.together_in(cols)?;
                        match others.is_empty() {
                            true => (t, shape),
                            false => (T::Under(Only::But(Rc::new(others)), Box::new(t)), shape),
                        }
                    }
                };
                self.goes_back = true;
                Ok((T::Shown(Box::new(t), named.map(Rc::new)), shape))
            }
            "KEEPFILTERS" => self.table(need(0)?),
            // (the values are those of the columns named from here on)
            "TREATAS" => {
                let (t, shape) = self.table(need(0)?)?;
                let mut cols = Vec::with_capacity(shape.cols.len());
                for a in args.iter().skip(1).flatten() {
                    match self.model_column(a) {
                        Some(c) => cols.push(TCol::of(c)),
                        None => return undone("TREATAS of something other than columns of the model"),
                    }
                }
                if cols.len() != shape.cols.len() {
                    return undone("TREATAS of a table of other columns");
                }
                Ok((t, Shape { cols, model: None }))
            }
            "FILTER" => {
                let before = self.turned;
                let (t, shape) = self.leveled(need(0)?)?;
                let (t, levels) = match t {
                    T::Levels(t, l) => (*t, Some(self.levels_read(&l, &shape, &[need(1)?])?)),
                    t => (t, None),
                };
                let mut tests = Vec::new();
                split(need(1)?, &mut tests);
                let (rows, tests) = self.within(&shape, |p| {
                    tests.iter().map(|e| p.scalar(e)).collect::<Out<Vec<X>>>()
                })?;
                if self.turned == before && self.rows_of_a_table(e, 0) {
                    self.asked.insert(rows, Rc::new(need(1)?.clone()));
                }
                Ok((leveled_as(T::Filter(Box::new(t), rows, tests), levels), shape))
            }
            "ADDCOLUMNS" => {
                let (t, shape) = self.leveled(need(0)?)?;
                let items = pairs(args, 1, up)?;
                let (rows, new, xs) = self.made(&items, &shape)?;
                if let T::Levels(t, l) = t {
                    let exprs: Vec<&Expr> = items.iter().map(|(_, e)| *e).collect();
                    let mut l = self.levels_read(&l, &shape, &exprs)?;
                    let width = shape.cols.len();
                    let own = (0..width).map(|i| X::Row(rows, i));
                    let levels = (width..width.saturating_add(l.by)).map(|i| X::Row(rows, i));
                    let all = own.chain(xs).chain(levels).collect();
                    let mut cols = shape.cols;
                    cols.extend(new);
                    self.eng.check_names(&cols, up)?;
                    // (what is added is made of the columns read: it is none of them)
                    l.read.resize(cols.len(), false);
                    let made = T::Select(t, rows, false, all);
                    return Ok((T::Levels(Box::new(made), l), Shape { cols, model: None }));
                }
                let mut cols = shape.cols;
                cols.extend(new);
                self.eng.check_names(&cols, up)?;
                Ok((
                    T::Select(Box::new(t), rows, true, xs),
                    Shape {
                        cols,
                        model: shape.model,
                    },
                ))
            }
            "SELECTCOLUMNS" => self.select(args),
            "UNION" | "INTERSECT" | "EXCEPT" => self.sets(up, args),
            "RELATEDTABLE" => {
                let of = need(0)?;
                let home = match of {
                    Expr::Name { name, .. } if self.var(name).is_none() => self.eng.table_id(name),
                    _ => None,
                };
                if home.is_none() {
                    return undone(match of {
                        Expr::Name { name, .. } => format!("{up}() of unknown table `{name}`"),
                        _ => format!("{up}() of something other than a table"),
                    });
                }
                let (calc, (t, shape)) = self.calculated(Calc::default(), |p| p.table(of))?;
                Ok((T::Calc(Rc::new(calc), Box::new(t)), shape))
            }
            "SUMMARIZE" => {
                let made = match self.summarized(args) {
                    Err(Stop::Failed(f)) if !stops(&f) => return self.failing_after(need(0)?, f),
                    made => made?,
                };
                if let Some(made) = made {
                    return Ok(made);
                }
                let (t, shape) = self.table(need(0)?)?;
                let (rows, made) = self.within(&shape, |p| {
                    let mut made = Vec::new();
                    for a in args.iter().skip(1).flatten() {
                        let Expr::Column {
                            table,
                            name,
                            variation: None,
                            ..
                        } = a
                        else {
                            return undone("SUMMARIZE with columns made in it");
                        };
                        let here = p.column_in(&shape, table.as_deref(), name);
                        let rows = p.contexts.last().map_or(0, |c| c.rows);
                        match (here, p.model_column(a), shape.model) {
                            (Some(i), ..) => {
                                let of = shape
                                    .cols
                                    .get(i)
                                    .cloned()
                                    .unwrap_or_else(|| TCol::named(name, None));
                                made.push((of, X::Row(rows, i)));
                            }
                            (None, Some(c), Some(from)) => {
                                let home = p.eng.col_table(c)?;
                                if !p.eng.expanded(from).iter().any(|(to, _)| *to == home) {
                                    return not_led(p.eng, a);
                                }
                                made.push((TCol::of(c), X::Related(rows, c)));
                            }
                            _ => return not_led(p.eng, a),
                        }
                    }
                    Ok(made)
                })?;
                if made.is_empty() {
                    return undone("SUMMARIZE without a column");
                }
                let (cols, xs) = made.into_iter().unzip();
                let t = T::Select(Box::new(t), rows, false, xs);
                Ok((T::Distinct(Box::new(t)), Shape { cols, model: None }))
            }
            "GROUPBY" => {
                let (mut t, shape) = self.table(need(0)?)?;
                let (mut by, mut cols) = (Vec::new(), Vec::new());
                let mut i = 1usize;
                // (a column of a table its rows lead to is one more of theirs)
                let (rows, more) = self.within(&shape, |p| {
                    let rows = p.contexts.last().map_or(0, |c| c.rows);
                    let mut more: Vec<X> = Vec::new();
                    while let Some(e @ Expr::Column { .. }) = arg(args, i) {
                        let (col, x) = match (p.group_column(e, &shape, rows), p.model_column(e)) {
                            // (told by the first row, in the evaluator's words)
                            (Err(Stop::Failed(_)), Some(c)) => {
                                (TCol::of(c), Self::error(p.eng.unrelated(c))?)
                            }
                            (made, _) => made?,
                        };
                        by.push(match x {
                            X::Row(_, at) => at,
                            x => {
                                more.push(x);
                                shape.cols.len().saturating_add(more.len()).saturating_sub(1)
                            }
                        });
                        cols.push(col);
                        i = i.saturating_add(1);
                    }
                    Ok(more)
                })?;
                if !more.is_empty() {
                    t = T::Select(Box::new(t), rows, true, more);
                }
                let items = pairs(args, i, up)?;
                for (n, e) in &items {
                    let ty = self.eng.static_type(e, 0);
                    let made = self.column_made(n, ty, e, &[]);
                    cols.push(made);
                }
                self.eng.check_names(&cols, up)?;
                let slot = self.fresh();
                let outer = self.group.replace((slot, shape));
                let xs: Out<Vec<X>> = items.iter().map(|(_, e)| self.scalar(e)).collect();
                self.group = outer;
                Ok((T::Group(Box::new(t), by, slot, xs?), Shape { cols, model: None }))
            }
            "CURRENTGROUP" => match &self.group {
                Some((slot, shape)) => Ok((T::Slot(*slot), shape.clone())),
                None => undone("CURRENTGROUP outside GROUPBY"),
            },
            "TOPN" => {
                let n = self.scalar(need(0)?)?;
                let (t, shape) = self.leveled(need(1)?)?;
                let mut keys: Vec<(&Expr, bool)> = Vec::new();
                let mut i = 2usize;
                while let Some(e) = arg(args, i) {
                    i = i.saturating_add(1);
                    let desc = arg(args, i).and_then(descends);
                    if desc.is_some() {
                        i = i.saturating_add(1);
                    }
                    keys.push((e, desc.unwrap_or(true)));
                }
                let (t, levels) = match t {
                    T::Levels(t, l) => {
                        let read: Vec<&Expr> = keys.iter().map(|(e, _)| *e).collect();
                        (*t, Some(self.levels_read(&l, &shape, &read)?))
                    }
                    t => (t, None),
                };
                let (rows, xs) = self.within(&shape, |p| {
                    keys.iter().map(|(e, _)| p.scalar(e)).collect::<Out<Vec<X>>>()
                })?;
                // (without an order, that many of its rows, whichever they are: https://learn.microsoft.com/dax/topn-function-dax)
                if xs.is_empty() {
                    let paged = Paged {
                        take: n,
                        skip: X::Const(V::Num(0.0)),
                        table: t,
                        rows,
                        keys: Vec::new(),
                        tied: false,
                        exact: true,
                    };
                    return Ok((leveled_as(T::Page(Box::new(paged)), levels), shape));
                }
                let keys = xs.into_iter().zip(keys.iter().map(|(_, d)| *d)).collect();
                Ok((
                    leveled_as(T::Top(Box::new(n), Box::new(t), rows, keys), levels),
                    shape,
                ))
            }
            "CROSSJOIN" => {
                let (mut all, mut widths, mut cols) = (Vec::new(), Vec::new(), Vec::new());
                for a in args.iter().flatten() {
                    let (t, shape) = self.leveled(a)?;
                    all.push(t);
                    widths.push(shape.cols.len());
                    cols.extend(shape.cols);
                }
                self.eng.check_names(&cols, up)?;
                let made = match all.iter().any(|t| matches!(t, T::Levels(..))) {
                    false => T::Cross(all),
                    true => self.crossed(all, &widths)?,
                };
                Ok((made, Shape { cols, model: None }))
            }
            "GENERATE" | "GENERATEALL" => {
                let (t, shape) = self.leveled(need(0)?)?;
                let second = need(1)?;
                let (rows, (u, more)) = self.within(&shape, |p| p.table(second))?;
                if let T::Levels(t, mut l) = t {
                    l.whole |= !self.eng.level_reads(second, &shape.cols, &mut l.read, 0);
                    let widths = [shape.cols.len(), more.cols.len()];
                    let mut cols = shape.cols;
                    cols.extend(more.cols);
                    self.eng.check_names(&cols, up)?;
                    let second = Box::new(T::Numbered(Box::new(u)));
                    let made = T::Each(t, rows, second, up == "GENERATEALL");
                    let made = self.levels_last(made, &[(widths[0], l.by), (widths[1], 1)])?;
                    l.read.resize(cols.len(), false);
                    l.by = l.by.saturating_add(1);
                    return Ok((T::Levels(Box::new(made), l), Shape { cols, model: None }));
                }
                let mut cols = shape.cols;
                cols.extend(more.cols);
                self.eng.check_names(&cols, up)?;
                Ok((
                    T::Each(Box::new(t), rows, Box::new(u), up == "GENERATEALL"),
                    Shape { cols, model: None },
                ))
            }
            "CALCULATETABLE" => {
                let calc = self.filters(args.get(1..).unwrap_or(&[]))?;
                let body = need(0)?;
                // (an error of a filter is told before that of the table)
                let filtered = args.iter().skip(1).flatten().next().is_some();
                let made = |p: &mut Self| match p.leveled(body) {
                    Err(Stop::Failed(f)) if filtered && !stops(&f) => Self::failing(f, Vec::new()),
                    made => made,
                };
                let (calc, (t, shape)) = self.calculated(calc, made)?;
                let (t, levels) = match t {
                    T::Levels(t, l) => (*t, Some(l)),
                    t => (t, None),
                };
                Ok((leveled_as(T::Calc(Rc::new(calc), Box::new(t)), levels), shape))
            }
            "ROW" => {
                let items = pairs(args, 0, up)?;
                let mut cols = Vec::with_capacity(items.len());
                let mut xs = Vec::with_capacity(items.len());
                for (n, e) in &items {
                    let ty = self.eng.static_type(e, 0);
                    let made = self.column_made(n, ty, e, &[]);
                    cols.push(made);
                    xs.push(self.scalar(e)?);
                }
                self.eng.check_names(&cols, up)?;
                Ok((T::One(xs), Shape { cols, model: None }))
            }
            "OFFSET" => self.window_table("OFFSET", args),
            "INDEX" => self.window_table("INDEX", args),
            "WINDOW" => self.window_table("WINDOW", args),
            "SUMMARIZECOLUMNS" => self.cells(args),
            "FIRSTNONBLANK" | "LASTNONBLANK" => self.non_blank(up, args),
            _ if of_dates(up) => self.dates(up, args),
            _ => undone(format!("{up}() is not evaluated by the preview")),
        }
    }

    /// The combinations of columns of one table that its rows have.
    fn together_in(&mut self, cols: Vec<ColId>) -> Out<(T, Shape)> {
        let Some(home) = cols.first().map(|c| self.eng.col_table(*c)).transpose()? else {
            return undone("a missing argument");
        };
        let own = self.model_shape(home);
        let at = |c: &ColId| lineage_at(&own.cols, *c);
        let Some(at) = cols.iter().map(at).collect::<Option<Vec<usize>>>() else {
            return Err(Stop::Failed(Fail::dax(
                "ALLSELECTED() takes columns of one table",
            )));
        };
        let (rows, xs) = self.within(&own, |p| {
            let rows = p.contexts.last().map_or(0, |c| c.rows);
            Ok(at.iter().map(|i| X::Row(rows, *i)).collect())
        })?;
        let all = T::Select(Box::new(T::Model(home, true)), rows, false, xs);
        let cols = cols.into_iter().map(TCol::of).collect();
        Ok((T::Distinct(Box::new(all)), Shape { cols, model: None }))
    }

    /// `UNION`, `INTERSECT` and `EXCEPT`.
    fn sets(&mut self, up: &str, args: &[Option<Expr>]) -> Out<(T, Shape)> {
        let mut all = Vec::with_capacity(args.len());
        let mut shape: Option<Shape> = None;
        let mut spelled = Vec::new();
        // (the types of the columns of each table that `UNION` puts together)
        let mut own: Vec<Vec<Option<DataType>>> = Vec::new();
        for a in args.iter().flatten() {
            let (t, s) = match up {
                "UNION" => self.leveled(a)?,
                _ => self.table(a)?,
            };
            all.push(t);
            if up == "UNION" {
                own.push(s.cols.iter().map(|c| self.eng.tcol_type(c)).collect());
            }
            let Some(first) = &mut shape else {
                spelled = s.cols.iter().map(|c| c.lin.is_none()).collect();
                shape = Some(s);
                continue;
            };
            if s.cols.len() != first.cols.len() {
                let why = format!("{up}(): the tables have different numbers of columns");
                return Self::failing(Fail::dax(why), std::mem::take(&mut first.cols));
            }
            for ((mine, theirs), spelled) in first.cols.iter_mut().zip(&s.cols).zip(&mut spelled) {
                match up {
                    // (its texts are spelled as the second table does where neither column is the model's)
                    "INTERSECT" => *spelled &= theirs.lin.is_none(),
                    "UNION" if mine.lin.is_some() && mine.lin != theirs.lin => {
                        // (the lineage is kept where every table has it, the name of the first's too)
                        mine.origin = if mine.name.is_none() { mine.lin } else { None };
                        mine.name = Some(self.eng.tcol_name(mine));
                        (mine.lin, *spelled) = (None, true);
                    }
                    "UNION" => {}
                    _ => *spelled = false,
                }
            }
        }
        let Some(mut first) = shape else {
            return undone("a missing argument");
        };
        let types = types_of_union(args, &own);
        for (c, ty) in first.cols.iter_mut().zip(&types) {
            if c.lin.is_none() && ty.is_some() {
                c.ty = *ty;
            }
        }
        for (t, own) in all.iter_mut().zip(&own) {
            self.of_types(t, own, &types)?;
        }
        let how = match up {
            "UNION" => SetOf::Union,
            "INTERSECT" => SetOf::Both,
            _ => SetOf::Without,
        };
        if how != SetOf::Union && all.len() != 2 {
            return undone("a missing argument");
        }
        let shape = Shape {
            cols: first.cols,
            model: None,
        };
        if all.iter().any(|t| matches!(t, T::Levels(..))) {
            return Ok((self.one_after_another(all, spelled, shape.cols.len())?, shape));
        }
        Ok((T::Set(how, all, spelled), shape))
    }

    /// The values of `t`, whose columns are of the types `own`, turned into the types `to` of the columns they are put in.
    fn of_types(&mut self, t: &mut T, own: &[Option<DataType>], to: &[Option<DataType>]) -> Out<()> {
        let turn = |i: usize| {
            let (own, to) = own.get(i).copied().flatten().zip(to.get(i).copied().flatten())?;
            super::super::tables::turns(own, to).then_some((own, to))
        };
        if (0..own.len()).all(|i| turn(i).is_none()) {
            return Ok(());
        }
        let (t, held) = match t {
            T::Levels(t, l) => (t.as_mut(), own.len().saturating_add(l.by)),
            t => (t, own.len()),
        };
        let none = Shape {
            cols: Vec::new(),
            model: None,
        };
        let (rows, ()) = self.within(&none, |_| Ok(()))?;
        let mut xs = Vec::with_capacity(held);
        for i in 0..held {
            let x = X::Row(rows, i);
            xs.push(match turn(i) {
                Some((own, to)) => self.put_in_a_column(x, own, to),
                None => x,
            });
        }
        let was = std::mem::replace(t, T::Cross(Vec::new()));
        *t = T::Select(Box::new(was), rows, false, xs);
        Ok(())
    }

    /// The rows of a table that have a level, or one of their own each: they are none of the others'.
    fn with_levels(t: T, width: usize) -> (T, ByLevel) {
        match t {
            T::Levels(t, l) => (*t, l),
            t => {
                let l = ByLevel {
                    read: vec![false; width],
                    whole: false,
                    by: 1,
                };
                (T::Numbered(Box::new(t)), l)
            }
        }
    }

    /// `t`, whose columns are those of tables one after the other, each with the columns of its levels after its own (their
    /// numbers): the columns of the levels are put last.
    fn levels_last(&mut self, t: T, widths: &[(usize, usize)]) -> Out<T> {
        let none = Shape {
            cols: Vec::new(),
            model: None,
        };
        let (rows, ()) = self.within(&none, |_| Ok(()))?;
        let (mut own, mut levels) = (Vec::new(), Vec::new());
        let mut from = 0usize;
        for (width, by) in widths {
            let to = from.saturating_add(*width);
            own.extend((from..to).map(|i| X::Row(rows, i)));
            from = to.saturating_add(*by);
            levels.extend((to..from).map(|i| X::Row(rows, i)));
        }
        own.extend(levels);
        Ok(T::Select(Box::new(t), rows, false, own))
    }

    /// `CROSSJOIN` of tables of which one has subtotals: the level of a row is that of each of them (Desktop 2.160).
    fn crossed(&mut self, all: Vec<T>, widths: &[usize]) -> Out<T> {
        let mut l = ByLevel {
            read: Vec::new(),
            whole: false,
            by: 0,
        };
        let (mut tables, mut places) = (Vec::with_capacity(all.len()), Vec::with_capacity(all.len()));
        for (t, width) in all.into_iter().zip(widths) {
            let (t, own) = Self::with_levels(t, *width);
            tables.push(t);
            places.push((*width, own.by));
            l.read.extend(own.read);
            l.whole |= own.whole;
            l.by = l.by.saturating_add(own.by);
        }
        let made = self.levels_last(T::Cross(tables), &places)?;
        Ok(T::Levels(Box::new(made), l))
    }

    /// `UNION` of tables of which one has subtotals: the level of a row is its table and its level there (Desktop 2.160).
    fn one_after_another(&mut self, all: Vec<T>, mut spelled: Vec<bool>, width: usize) -> Out<T> {
        let all: Vec<(T, ByLevel)> = all.into_iter().map(|t| Self::with_levels(t, width)).collect();
        let most = all.iter().map(|(_, l)| l.by).max().unwrap_or(0);
        let mut l = ByLevel {
            read: vec![false; width],
            whole: false,
            by: most.saturating_add(1),
        };
        let none = Shape {
            cols: Vec::new(),
            model: None,
        };
        let mut tables = Vec::with_capacity(all.len());
        for (k, (t, own)) in all.into_iter().enumerate() {
            for (a, b) in l.read.iter_mut().zip(&own.read) {
                *a |= *b;
            }
            l.whole |= own.whole;
            let (rows, ()) = self.within(&none, |_| Ok(()))?;
            let held = width.saturating_add(own.by);
            let mut xs: Vec<X> = (0..held).map(|i| X::Row(rows, i)).collect();
            xs.extend((own.by..most).map(|_| X::Const(V::Blank)));
            xs.push(X::Const(V::Num(k as f64)));
            tables.push(T::Select(Box::new(t), rows, false, xs));
        }
        spelled.resize(width.saturating_add(l.by), false);
        let made = T::Set(SetOf::Union, tables, spelled);
        Ok(T::Levels(Box::new(made), l))
    }

    /// `CONCATENATEX`, `MEDIANX`, and percentiles of an expression.
    fn ordered(&mut self, e: &Expr, up: &str, args: &[Option<Expr>]) -> Out<X> {
        let (Some(src), Some(body)) = (arg(args, 0), arg(args, 1)) else {
            return undone("a missing argument");
        };
        let nth = ["MEDIANX", "PERCENTILEX.INC", "PERCENTILEX.EXC"];
        let more = ["STDEVX.S", "STDEVX.P", "VARX.S", "VARX.P", "PRODUCTX", "GEOMEANX"];
        let named = |of: &[&'static str]| of.iter().copied().find(|n| *n == up);
        let read = match (named(&nth), named(&more)) {
            (Some(n), _) => Read::Nth(n),
            (_, Some(n)) => Read::Statistic(n),
            _ => Read::Joined,
        };
        let with = match arg(args, 2) {
            Some(x) => Some(self.scalar(x)?),
            None => None,
        };
        let given = match read {
            Read::Joined => super::super::joined_order(args),
            _ => Vec::new(),
        };
        let read_of: Vec<&Expr> = given.iter().map(|(k, _)| *k).chain([body]).collect();
        let before = self.turned;
        let (table, shape) = self.table_read_by(src, &read_of)?;
        let (rows, (body, keys)) = self.within(&shape, |p| {
            let body = p.scalar(body)?;
            let mut keys = Vec::with_capacity(given.len());
            for (k, desc) in &given {
                keys.push((p.scalar(k)?, *desc));
            }
            Ok((body, keys))
        })?;
        // (`body` is the plan's own from here on)
        let own = self.turned == before && arg(args, 1).is_some_and(|body| self.of_the_row(body, 0));
        let asked = match read {
            Read::Nth(_) | Read::Statistic("STDEVX.S" | "STDEVX.P" | "VARX.S" | "VARX.P") => true,
            Read::Statistic(_) | Read::Joined => false,
        };
        if own && asked && self.rows_of_a_table(src, 0) {
            self.asked.insert(rows, Rc::new(e.clone()));
        }
        let order = in_order(&table);
        Ok(X::Listed(Box::new(Ordered {
            read,
            table,
            rows,
            body,
            keys,
            with,
            order,
        })))
    }

    /// `PRODUCT` and `GEOMEAN` of a column, as of its value in each row.
    fn of_column(&mut self, up: &str, e: &Expr) -> Out<X> {
        let Some(c) = self.model_column(e) else {
            return undone("a statistic of something other than a column");
        };
        let home = self.eng.col_table(c)?;
        let Some(i) = self.eng.value_cols(home).iter().position(|x| *x == c) else {
            return undone("a statistic of something other than a column");
        };
        let statistic = match up {
            "PRODUCT" => "PRODUCT",
            "GEOMEAN" => "GEOMEAN",
            _ => return undone("a statistic"),
        };
        let rows = self.fresh();
        Ok(X::Listed(Box::new(Ordered {
            read: Read::Statistic(statistic),
            table: T::Model(home, false),
            rows,
            body: X::Row(rows, i),
            keys: Vec::new(),
            with: None,
            order: InOrder::Rows,
        })))
    }

    /// `PERCENTILE.INC` or `PERCENTILE.EXC` of a column, at a place that is computed.
    fn percentile_of(&mut self, up: &str, c: ColId, k: X) -> Out<X> {
        let home = self.eng.col_table(c)?;
        let named = ["PERCENTILE.INC", "PERCENTILE.EXC"]
            .into_iter()
            .find(|n| *n == up);
        let at = self.eng.value_cols(home).iter().position(|x| *x == c);
        let (Some(up), Some(at)) = (named, at) else {
            return undone("a percentile of something other than a column");
        };
        let rows = self.fresh();
        Ok(X::Listed(Box::new(Ordered {
            read: Read::Nth(up),
            table: T::Model(home, false),
            rows,
            body: X::Row(rows, at),
            keys: Vec::new(),
            with: Some(k),
            order: InOrder::Rows,
        })))
    }

    fn select(&mut self, args: &[Option<Expr>]) -> Out<(T, Shape)> {
        let Some(src) = arg(args, 0) else {
            return undone("a missing argument");
        };
        let read = args.iter().skip(1).flatten();
        let read: Vec<&Expr> = read.filter(|a| !matches!(a, Expr::Str { .. })).collect();
        let (t, shape) = self.table_read_by(src, &read)?;
        let (mut cols, mut exprs) = (Vec::new(), Vec::new());
        let mut i = 1usize;
        while let Some(a) = arg(args, i) {
            let (name, e, qualified) = match (a, arg(args, i.saturating_add(1))) {
                (Expr::Str { value, .. }, Some(e)) => {
                    i = i.saturating_add(2);
                    (value.clone(), e, false)
                }
                (Expr::Column { name, .. }, _) => {
                    i = i.saturating_add(1);
                    (name.clone(), a, true)
                }
                _ => return undone("SELECTCOLUMNS with other arguments"),
            };
            self.note_stand_in(&name, e);
            // (a plain column keeps its lineage)
            let lin = self.eng.lineage_in(e, &shape.cols);
            let ty = match lin {
                Some(c) => self.eng.col_type(c),
                None => self.eng.type_in(e, &shape.cols),
            };
            let by_branches = self.by_branches(ty, e, &shape.cols);
            cols.push(TCol {
                lin,
                name: Some(name),
                ty,
                qualified: qualified && lin.is_some(),
                origin: None,
                by_branches,
            });
            exprs.push(e);
        }
        self.eng.check_names(&cols, "SELECTCOLUMNS")?;
        let (rows, xs) = self.within(&shape, |p| {
            exprs.iter().map(|e| p.scalar(e)).collect::<Out<Vec<X>>>()
        })?;
        Ok((
            T::Select(Box::new(t), rows, false, xs),
            Shape { cols, model: None },
        ))
    }

    fn cells(&mut self, args: &[Option<Expr>]) -> Out<(T, Shape)> {
        if !self.contexts.is_empty() {
            // (the rows around neither filter it nor are read in it)
            let contexts = std::mem::take(&mut self.contexts);
            let made = self.cells(args);
            self.contexts = contexts;
            return made;
        }
        let (mut groups, mut filters) = (Vec::new(), Vec::new());
        let (mut rollups, mut hidden) = (Vec::new(), Vec::new());
        let env = self.env.clone();
        let fc = FCtx::default();
        let scope = Scope {
            fc: &fc,
            rc: &[],
            env: &env,
        };
        let mut i = 0usize;
        while let Some(a) = arg(args, i) {
            match a {
                Expr::Str { .. } => break,
                Expr::Column { .. } => match self.model_column(a) {
                    Some(c) if !groups.contains(&c) => groups.push(c),
                    _ => return undone("SUMMARIZECOLUMNS by something other than columns"),
                },
                Expr::Call { name, args: of, .. } if name.eq_ignore_ascii_case("ROLLUPADDISSUBTOTAL") => {
                    rollups.push(self.eng.rollup_arg(of, &mut groups, &scope)?);
                }
                Expr::Call { name, .. }
                    if ["ROLLUPGROUP", "ROLLUP"]
                        .iter()
                        .any(|f| name.eq_ignore_ascii_case(f)) =>
                {
                    let why = match name.eq_ignore_ascii_case("ROLLUP") {
                        true => {
                            "ROLLUP() can only group the columns of SUMMARIZE(), not of SUMMARIZECOLUMNS()"
                        }
                        false => {
                            "ROLLUPGROUP() in SUMMARIZECOLUMNS() is only allowed inside ROLLUPADDISSUBTOTAL()"
                        }
                    };
                    return Self::failing(Fail::dax(why), Vec::new());
                }
                Expr::Call { name, args: of, .. } if name.eq_ignore_ascii_case("NONVISUAL") => {
                    let [Some(of)] = of.as_slice() else {
                        return Self::failing(Fail::dax("NONVISUAL() takes one filter table"), Vec::new());
                    };
                    if let Err(f) = super::super::tables::not_a_set(of) {
                        return Self::failing(f, Vec::new());
                    }
                    hidden.push((filters.len(), self.table(of)?.1));
                    filters.push(self.same(of, false)?);
                }
                other if self.is_table(other) => filters.push(self.same(other, false)?),
                _ => return undone("SUMMARIZECOLUMNS with other arguments"),
            }
            i = i.saturating_add(1);
        }
        let mut cols: Vec<TCol> = groups.iter().map(|c| TCol::of(*c)).collect();
        let mut flags = Vec::new();
        for p in rollups.iter().flat_map(|r| &r.pairs) {
            cols.push(TCol::named(
                p.name.clone(),
                Some(bicraft_model::DataType::Boolean),
            ));
            flags.extend(p.at.first());
        }
        // (it filters a plain column of the grouping alone)
        let rolled: HashSet<usize> = rollups
            .iter()
            .flat_map(|r| &r.pairs)
            .flat_map(|p| p.at.iter().copied())
            .collect();
        let plain = |c: ColId| {
            let mut at = groups.iter().enumerate();
            at.any(|(i, g)| *g == c && !rolled.contains(&i))
        };
        let on = hidden.iter().flat_map(|(_, s)| &s.cols).filter_map(|c| c.lin);
        if !on.into_iter().all(plain) {
            let f = Fail::dax("NONVISUAL() filters a column that is not a group-by column");
            return Self::failing(f, cols);
        }
        let visual = (!hidden.is_empty()).then(|| {
            let shown = filters
                .iter()
                .enumerate()
                .filter(|(i, _)| !hidden.iter().any(|(k, _)| k == i));
            shown.map(|(_, e): (usize, &Same)| e.clone()).collect()
        });
        let levels = super::super::tables::rollup_levels(&rollups)?;
        let levels = levels.into_iter().map(|(rolled, filters)| {
            let filters = filters.into_iter().map(|e| self.same(e, false));
            Ok(Level {
                rolled,
                filters: filters.collect::<Out<_>>()?,
            })
        });
        let levels = levels.collect::<Out<Vec<Level>>>()?;
        let mut told = filters.iter().chain(levels.iter().flat_map(|l| &l.filters));
        let mut goes_back = !self.shown && told.any(|s| s.table.is_none() && names_shown(&s.written, 0));
        let items = pairs(args, i, "SUMMARIZECOLUMNS")?;
        // (nor are its values under the rows and the groups around)
        if !self.shown && self.eng.shadow {
            goes_back |= !self.eng.groups.is_empty()
                || (items.iter()).any(|(_, e)| self.eng.reads_shown(e, 0, &mut HashSet::new()));
        }
        self.goes_back |= goes_back;
        // (`ALLSELECTED` goes back to the filters given here, whatever rows are around)
        let shown = std::mem::replace(&mut self.shown, true);
        let pairs = self.pairs;
        self.sees_pairs(filters.iter().any(Same::is_of_pairs) || self.makes_one(&filters));
        let (mut values, mut written, mut ignored) = (Vec::new(), Vec::new(), Vec::new());
        for (n, e) in &items {
            let ty = self.eng.static_type(e, 0);
            let made = self.column_made(n, ty, e, &[]);
            cols.push(made);
            let (e, under) = match e {
                Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("IGNORE") => match arg(args, 0) {
                    Some(x) => (x, true),
                    None => {
                        (self.shown, self.pairs) = (shown, pairs);
                        return undone("a missing argument");
                    }
                },
                other => (*other, false),
            };
            match self.scalar(e) {
                Ok(x) => values.push(x),
                Err(why) => {
                    (self.shown, self.pairs) = (shown, pairs);
                    return Err(why);
                }
            }
            written.push(e.clone());
            ignored.push(under);
        }
        (self.shown, self.pairs) = (shown, pairs);
        self.eng.check_names(&cols, "SUMMARIZECOLUMNS")?;
        let cells = Cells {
            groups,
            filters,
            visual,
            levels,
            flags,
            values,
            written,
            ignored,
            goes_back,
        };
        Ok((T::Cells(Box::new(cells)), Shape { cols, model: None }))
    }

    /// Whether some of the filters `given` to a query are one, on several columns of a table (`preview_eval_as_one.rs`).
    fn makes_one(&self, given: &[Same]) -> bool {
        let mut on: Vec<(TabId, ColId)> = Vec::new();
        for s in given {
            let cols = s.table.iter().flat_map(|t| &t.1).filter_map(|c| c.lin);
            on.extend(cols.filter_map(|c| Some((self.eng.col_table(c).ok()?, c))));
        }
        let meets = |(t, c): &(TabId, ColId)| on.iter().any(|(x, other)| x == t && other != c);
        given.len() > 1 && !self.eng.filters_are_independent() && on.iter().any(meets)
    }
}

fn leveled_as(t: T, levels: Option<ByLevel>) -> T {
    match levels {
        Some(l) => T::Levels(Box::new(t), l),
        None => t,
    }
}

/// Whether `e` takes a multiple of a value: an amount where the value is one, and the number zero where it is blank.
fn of_multiples(e: &Expr, depth: usize) -> bool {
    let Some(d) = depth.checked_sub(1) else {
        return false;
    };
    match e {
        Expr::Unary { operand, .. } => of_multiples(operand, d),
        Expr::Binary { lhs, rhs, .. } => of_multiples(lhs, d) || of_multiples(rhs, d),
        Expr::Chain { operands, .. } => operands.iter().any(|x| of_multiples(x, d)),
        Expr::Var { body, .. } => of_multiples(body, d),
        Expr::Call { name, args, .. } => {
            let own = ["CEILING", "FLOOR", "ISO.CEILING", "MROUND"];
            own.iter().any(|f| name.eq_ignore_ascii_case(f))
                || args.iter().flatten().any(|x| of_multiples(x, d))
        }
        _ => false,
    }
}

/// The name of a function whose table [`T::Fixed`] is.
fn every(up: &str) -> &'static str {
    match up {
        "ALLNOBLANKROW" => "ALLNOBLANKROW",
        "ALLSELECTED" => "ALLSELECTED",
        _ => "ALL",
    }
}

/// Whether `e` reads what `ALLSELECTED` goes back to, which is not the same throughout a question.
fn names_shown(e: &Expr, depth: usize) -> bool {
    let own = matches!(e, Expr::Call { name, .. } if name.eq_ignore_ascii_case("ALLSELECTED"));
    let d = depth.saturating_add(1);
    own || depth > MAX_DEPTH
        || super::super::once::inside(e)
            .into_iter()
            .any(|x| names_shown(x, d))
}

fn in_order(t: &T) -> InOrder {
    match t {
        T::Model(..) => InOrder::Rows,
        T::Values(..) => InOrder::Codes,
        T::Filter(t, ..) | T::Calc(_, t) | T::Let(_, t) => in_order(t),
        _ => InOrder::NotTold,
    }
}

/// What a table of these columns of the model tells as a filter.
pub(super) fn keeps(eng: &Engine<'_, '_>, model: Option<TabId>, lineage: Vec<(usize, ColId)>) -> Out<Keeps> {
    Ok(match (model, lineage.as_slice()) {
        (Some(t), _) => Keeps::Rows(t),
        (None, []) => Keeps::Nothing,
        (None, [(i, c)]) => Keeps::Column(*i, *c),
        (None, [(_, c), ..]) => {
            let home = eng.col_table(*c)?;
            for (_, c) in &lineage {
                if eng.col_table(*c)? != home {
                    return Ok(Keeps::Across(lineage));
                }
            }
            Keeps::Several(home, lineage)
        }
    })
}

fn widths<R>() -> Out<R> {
    Err(Stop::Failed(Fail::dax("IN compares rows of different widths")))
}

/// `SUMMARIZE` by a column its rows do not lead to, in the evaluator's words.
fn not_led<R>(eng: &Engine<'_, '_>, c: &Expr) -> Out<R> {
    let why = match c {
        Expr::Column {
            table: Some(t), name, ..
        } => match eng.col_id(t, name) {
            Some(_) => format!("SUMMARIZE() by '{t}'[{name}], which is not a column of the table"),
            None => format!("unknown column '{t}'[{name}]"),
        },
        Expr::Column { name, .. } => format!("SUMMARIZE() by [{name}], which is not a column of the table"),
        _ => "SUMMARIZE() groups by something other than a column".to_string(),
    };
    Err(Stop::Failed(Fail::Unsupported(why)))
}

/// The conditions `&&` joins, in order.
fn split<'e>(e: &'e Expr, out: &mut Vec<&'e Expr>) {
    match e {
        Expr::Binary { op, lhs, rhs, .. } if op == "&&" => {
            split(lhs, out);
            split(rhs, out);
        }
        other => out.push(other),
    }
}

#[path = "preview_eval_batch_functions.rs"]
pub(super) mod functions;
#[path = "preview_eval_batch_grouped.rs"]
mod grouped;

#[path = "preview_eval_batch_refer.rs"]
mod refer;

#[path = "preview_eval_batch_windows.rs"]
pub(super) mod windows;

/// Whether some of `xs` is no constant, and each of these [`of_aggregations`].
fn all_of_aggregations(xs: &[X], depth: usize) -> bool {
    let mut left = xs.iter().filter(|x| !matches!(x, X::Const(_))).peekable();
    left.peek().is_some() && left.all(|x| of_aggregations(x, depth))
}

/// Whether `x` is aggregations of columns and constants alone, through functions of values: nothing in it tells the rows of a table
/// from the values of a column.
fn of_aggregations(x: &X, depth: usize) -> bool {
    let Some(d) = depth.checked_add(1).filter(|d| *d < MAX_DEPTH) else {
        return false;
    };
    match x {
        X::Agg(..) => true,
        X::Named(_, x) | X::Blank(x) => of_aggregations(x, d),
        X::Fun(_, xs) => all_of_aggregations(xs, d),
        X::Cmp(_, _, xs) => all_of_aggregations(xs.as_slice(), d),
        _ => false,
    }
}
