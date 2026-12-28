//! The plan of a question evaluated by blocks (`docs/batch-evaluation.md`): one translation of the parsed DAX,
//! names resolved, into scalars ([`X`]) and tables ([`T`]) whose operators run once for all the rows and cells
//! that ask. What is not one of them refuses the whole question here, before any data is read.
//!
//! Role: parse dax-expression query

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use bicraft_dax::ast::Expr;
use bicraft_model::DataType;

use super::super::calc::Applies;
use super::super::currency::Kind;
use super::super::storage::blocks::stops;
use super::super::storage::word_argument;
use super::super::tables::{number_kind, pairs};
use super::super::{
    Agg, Bind, ColId, Engine, Env, FCtx, Fail, Interval, MAX_EXPR_DEPTH, MeasureDef, Scope, TCol, TabId, V,
    agg_function, arg, iterator, keyword, lineage_at, may_stand_in, reads_data, to_date_args, truth,
};
use super::cols::{Column, Data, Wrong, computed};
use super::func::{
    Kernel, Known, arithmetic, as_currency, bridged, comparison, difference, division, kernel, listed,
    listed_together, of_type, unary,
};
use super::text::Op;
use super::{Out, Stop, refuse};
use refer::{is_balance, of_dates};

/// A row context: the rows of one table being iterated.
pub(super) type Rows = usize;
/// A variable.
pub(super) type Slot = usize;
/// How many of both there are; the iterators whose values are whole numbers by their expression; those that the store may
/// be asked for whole.
pub(super) type Numbered = (usize, HashSet<Rows>, HashMap<Rows, Rc<Expr>>);

/// How deep expressions, and measures in measures, are followed.
const MAX_DEPTH: usize = 96;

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
    /// A function asked of the evaluator, value by value: the call, its variables, their values.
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
    /// [`Planner::shown`] where it is read.
    shown: bool,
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
}

/// `SUMMARIZECOLUMNS`.
pub(super) struct Cells {
    pub(super) groups: Vec<ColId>,
    pub(super) filters: Vec<Expr>,
    pub(super) levels: Vec<Level>,
    /// The filters, and with them those of each level, where they read variables that are not the query's: made by the plan.
    pub(super) local: Option<(Rc<Calc>, Vec<Rc<Calc>>)>,
    /// For each flag of a subtotal, the first of the columns it tells.
    pub(super) flags: Vec<usize>,
    pub(super) values: Vec<X>,
    /// The values as they are written, and those under `IGNORE`.
    pub(super) written: Vec<Expr>,
    pub(super) ignored: Vec<bool>,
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
    pub(super) filters: Vec<Expr>,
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

/// What `CALCULATE` does to the filter context.
#[derive(Default)]
pub(super) struct Calc {
    /// The row contexts that become filters, outermost first.
    pub(super) rows: Vec<Turned>,
    /// The filter arguments that read no row and no cell.
    pub(super) same: Vec<Expr>,
    /// Columns that are (`==`) a value of the row, with that comparison (`true`: besides the filters there are).
    pub(super) set: Vec<(ColId, Kernel, X, bool)>,
    /// Columns compared with a value of the row, by the operator given.
    pub(super) when: Vec<(ColId, Test, X, bool)>,
    /// Tables that depend on the row.
    pub(super) kept: Vec<Kept>,
    /// `ALLSELECTED` in the rows of an iterator: the columns whose filters go back to those around it (`None`: all).
    pub(super) selected: Vec<Option<HashSet<ColId>>>,
    /// The place among the arguments of the first of `same`, and of each of `set`, `when` and `kept`: the first that
    /// fails is the one whose error is told.
    pub(super) places: Places,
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
    /// A table that reads neither a row nor the filter context, made by the evaluator.
    Fixed(Expr),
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
    /// A table with subtotals: after its columns, one that tells the level of each row. Only a reader that knows of levels meets it
    /// ([`Planner::leveled`]).
    Levels(Box<T>, ByLevel),
    /// By some of its columns; the rows of each group are the table of the slot.
    Group(Box<T>, Vec<usize>, Slot, Vec<X>),
    Summed(Box<Summed>),
    Window(Box<windows::Placed>, Box<windows::Pick>),
    /// The first rows by the keys (`true`: from the largest).
    Top(Box<X>, Box<T>, Rows, Vec<(X, bool)>),
    Cross(Vec<T>),
    Set(SetOf, Vec<T>),
    /// The rows of the first with those the second has for each.
    Each(Box<T>, Rows, Box<T>),
    Calc(Rc<Calc>, Box<T>),
    Cells(Box<Cells>),
    Dates(Box<Dates>),
    /// The table under the filters around the innermost iterator, its rows among them (`ALLSELECTED`).
    Shown(Box<T>),
    One(Vec<X>),
}

/// Which columns of a table with subtotals its own expressions read, and whether they read more: its reader then sees every
/// row, else one for each value of the columns read and level (`preview_eval_levels.rs`).
#[derive(Clone)]
pub(super) struct ByLevel {
    pub(super) read: Vec<bool>,
    pub(super) whole: bool,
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
    /// The variables of the query as the evaluator holds them, for the filters it reads.
    env: Env,
    next: usize,
    depth: usize,
    /// The table whose rows are the current group's.
    group: Option<(Slot, Shape)>,
    /// The columns made so far, by their names in lower case: whether a value of another number type may stand in one.
    stand_ins: HashMap<String, bool>,
    /// `ALLSELECTED` restores what is known here.
    shown: bool,
    /// The iterators whose values are whole numbers by their expression.
    whole: HashSet<Rows>,
    /// The iterators over the rows of a table whose expression, or whose condition, reads the row alone: the call, or the
    /// condition, as it is written.
    asked: HashMap<Rows, Rc<Expr>>,
    /// The measures read, in a model that has calculation groups, and the one an item is translated for.
    items: Vec<Referred>,
    selected: Option<Rc<MeasureDef>>,
    /// The calculation groups, a bit each, whose items apply to no measure of the expression at hand.
    settled: u64,
    /// The columns of the tables iterated.
    pub(super) iterated: Vec<(Rows, Shape)>,
    /// `ALLSELECTED` is read in the rows of one of them.
    pub(super) goes_back: bool,
    /// The columns the groups of a `SUMMARIZE` are by, and those the level being made rolls up.
    rolled: (Vec<ColId>, Vec<ColId>),
    /// How many `FIRSTNONBLANK` or its like are around.
    pub(super) chosen: usize,
}

impl<'p, 'c, 'a> Planner<'p, 'c, 'a> {
    pub(super) fn new(eng: &'p mut Engine<'c, 'a>, known: Known, env: Env) -> Self {
        Planner {
            eng,
            known,
            contexts: Vec::new(),
            vars: Vec::new(),
            env,
            next: 0,
            depth: 0,
            group: None,
            stand_ins: HashMap::new(),
            shown: true,
            whole: HashSet::new(),
            asked: HashMap::new(),
            items: Vec::new(),
            selected: None,
            settled: 0,
            iterated: Vec::new(),
            goes_back: false,
            rolled: Default::default(),
            chosen: 0,
        }
    }

    /// What was numbered.
    pub(super) fn made_of(self) -> Numbered {
        (self.next, self.whole, self.asked)
    }

    /// Whether a variable has this name.
    pub(super) fn names_a_variable(&self, name: &str) -> bool {
        self.var(name).is_some() || self.env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name))
    }

    /// The variables a filter may name from here on.
    pub(super) fn see(&mut self, env: &Env) {
        self.env.clone_from(env);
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
                self.eng.has_currency && self.kind(e) == Some(Kind::Real),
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
                Expr::Name { name, .. } => {
                    match bindings.iter().find(|b| b.name.eq_ignore_ascii_case(name)) {
                        Some(b) => self.is_table(&b.value),
                        None => self.is_table(body),
                    }
                }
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
                .position(|x| self.eng.tcol_name(x).eq_ignore_ascii_case(name)),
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

    /// The model column the expression names, when it names one.
    fn model_column(&mut self, e: &Expr) -> Option<ColId> {
        let Expr::Column {
            table,
            name,
            variation: None,
            ..
        } = e
        else {
            return None;
        };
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
            let decimal = matches!(v, Var::X(_, true));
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
        let told = self.eng.typing(&env, false, (&[], None), of);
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

    pub(super) fn scalar(&mut self, e: &Expr) -> Out<X> {
        if self.depth > MAX_DEPTH {
            return refuse("an expression nested too deeply");
        }
        self.depth = self.depth.saturating_add(1);
        let r = self.scalar_of(e);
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
                None => refuse("a number"),
            },
            Expr::Str { value, .. } => Ok(X::Const(V::Text(value.clone()))),
            Expr::Date { serial, .. } => Ok(X::Const(V::Date(*serial))),
            Expr::Bool { value, .. } => Ok(X::Const(V::Bool(*value))),
            Expr::Name { name, .. } => match self.var(name) {
                Some(Var::X(s, _)) => Ok(X::Slot(*s)),
                Some(Var::Const(v, _)) => Ok(X::Const(v.clone())),
                _ => refuse("a table as a value"),
            },
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => self.column(table.as_deref(), name),
            Expr::Column { .. } => refuse("a column's variation"),
            Expr::Unary { op, operand, .. } => {
                let x = self.scalar(operand)?;
                match op.to_ascii_uppercase().as_str() {
                    "+" => Ok(x),
                    op => match unary(op) {
                        Some(f) => Ok(X::Fun(f, vec![x])),
                        None => refuse("an operator"),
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
                [Expr::Tuple { items, .. }] if items.len() != 1 => refuse("a table as a value"),
                [Expr::Tuple { items, .. }] => items
                    .first()
                    .map_or_else(|| refuse("a table as a value"), |x| self.scalar(x)),
                [one] => self.scalar(one),
                _ => Ok(X::Sole(Box::new(self.table(e)?.0))),
            },
            Expr::Tuple { .. } => refuse("a table as a value"),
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
            && let Some((rows, i, None)) = held.first()
        {
            return Ok(X::Row(*rows, *i));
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
            // (an error where it is read)
            None => match table {
                None => Err(Stop::Failed(Fail::Unsupported(format!(
                    "[{name}] is neither a measure nor a column in row context"
                )))),
                Some(t) => match self.eng.col_id(t, name) {
                    Some(c) => Err(Stop::Failed(Fail::dax(format!(
                        "a single value for column {} cannot be determined (no row context)",
                        self.eng.col_name(c)
                    )))),
                    None => refuse("an unknown column"),
                },
            },
        }
    }

    fn measure(&mut self, def: &Rc<MeasureDef>) -> Out<X> {
        if !self.eng.groups.is_empty() {
            let k = self.refer(def);
            return self.in_filters(X::Referred(k));
        }
        let Some(body) = def.expr.as_ref() else {
            return refuse("a measure that is not valid");
        };
        if self.depth > MAX_DEPTH {
            return refuse("measures nested too deeply");
        }
        // it sees none of the variables around it
        let vars = std::mem::take(&mut self.vars);
        let group = self.group.take();
        let env = std::mem::take(&mut self.env);
        let r = self.calculated(Calc::default(), |p| p.scalar(body));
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

    /// `body` where the row contexts are filters.
    fn calculated<R>(&mut self, mut calc: Calc, body: impl FnOnce(&mut Self) -> Out<R>) -> Out<(Calc, R)> {
        calc.rows = self.contexts.iter().map(turned).collect();
        let contexts = std::mem::take(&mut self.contexts);
        let r = body(self);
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
        self.joined(op, (a, lhs), (b, rhs))
    }

    /// `a op b op c …`, from the left.
    fn chain(&mut self, ops: &[&'static str], operands: &[Expr], span: bicraft_dax::Span) -> Out<X> {
        let Some((first, rest)) = operands.split_first() else {
            return refuse("a chain of operators");
        };
        let mut left = first.clone();
        let mut x = self.scalar(first)?;
        for (op, rhs) in ops.iter().zip(rest) {
            x = match *op {
                "&&" | "||" => X::Both(*op == "&&", Box::new([x, self.scalar(rhs)?])),
                "+" | "-" | "*" | "/" | "&" => {
                    let b = self.scalar(rhs)?;
                    let x = self.joined(op, (x, &left), (b, rhs))?;
                    self.folded(x)
                }
                _ => return refuse("a chain of comparisons"),
            };
            left = Expr::Binary {
                op: (*op).to_string(),
                lhs: Box::new(left),
                rhs: Box::new(rhs.clone()),
                span,
            };
        }
        Ok(x)
    }

    /// `a op b`, the sides beside their expressions.
    fn joined(&mut self, op: &str, (a, lhs): (X, &Expr), (b, rhs): (X, &Expr)) -> Out<X> {
        if let Some(op) = ["=", "==", "<>", "<", "<=", ">", ">="]
            .into_iter()
            .find(|o| *o == op)
        {
            let stored = self.stored(lhs, rhs) || self.stored(rhs, lhs);
            return match comparison(op, stored, &self.known) {
                Some(f) => Ok(X::Cmp(op, f, Box::new([a, b]))),
                None => refuse("an operator"),
            };
        }
        if op == "&" {
            return Ok(X::Text(Op::Join, vec![a, b]));
        }
        let of = match op {
            "+" | "-" | "*" => (self.kind(lhs), self.kind(rhs)),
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
            None => refuse("an operator"),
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
            return Ok(X::Fun(listed(of, stored, &self.known), vec![x]));
        }
        if !self.is_table(rhs) {
            return refuse("IN of something other than a table");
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
                return refuse("IN of something other than a table");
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
            None => Err(Stop::Refused("a missing argument")),
        };
        if let Some(agg) = agg_function(up, args.len()) {
            let c = self.model_column(need(0)?);
            return match c {
                Some(c) => Ok(X::Agg(agg, c)),
                None => refuse("an aggregation of something other than a column of the model"),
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
                let name = iterator(up, body);
                let Some(f) = f.into_iter().find(|f| *f == name) else {
                    return refuse("an iterator");
                };
                let (t, shape) = self.table_read_by(src, &[body])?;
                let (rows, (x, ty)) = self.within(&shape, |p| Ok((p.scalar(body)?, p.type_of(body))))?;
                let whole = Some(DataType::Int64);
                let told = self.eng.iterated_type(src, body);
                if ty == whole || told == whole {
                    self.whole.insert(rows);
                }
                // (what an iterator around gives its rows is told at run: a column of them is no reason to keep it)
                if self.rows_of_a_table(src, 0) && self.of_the_row(body, 0) {
                    self.asked.insert(rows, Rc::new(e.clone()));
                }
                let stands_in = self.eng.has_currency && self.stands_in(body);
                // (the evaluator's rules do not know the columns of a group from here)
                let amount = told.or(ty) == Some(DataType::Decimal);
                let amount = matches!(f, "SUMX" | "AVERAGEX") && stands_in && amount;
                let x = match amount {
                    true => X::Fun(as_currency(), vec![x]),
                    false => x,
                };
                Ok(X::Iter(f, Box::new(t), rows, Box::new(x)))
            }
            "RANKX" => self.ranked(args),
            "RANK" | "ROWNUMBER" => self.window(up == "RANK", args),
            "TOTALYTD" | "TOTALQTD" | "TOTALMTD" => {
                self.no_calendar(need(1)?)?;
                let args = to_date_args(e, up, args)?;
                self.call(e, "CALCULATE", &args)
            }
            _ if is_balance(up) => self.balance(up, args),
            "FIRSTNONBLANKVALUE" | "LASTNONBLANKVALUE" => self.non_blank_value(up, args),
            "SELECTEDMEASURE"
            | "SELECTEDMEASURENAME"
            | "ISSELECTEDMEASURE"
            | "SELECTEDMEASUREFORMATSTRING" => self.selected(up, args),
            "ISSUBTOTAL" => self.is_subtotal(need(0)?),
            "CONCATENATEX" | "MEDIANX" | "PERCENTILEX.INC" | "PERCENTILEX.EXC" | "STDEVX.S" | "STDEVX.P"
            | "VARX.S" | "VARX.P" | "PRODUCTX" | "GEOMEANX" => self.ordered(up, args),
            "PRODUCT" | "GEOMEAN" => self.of_column(up, need(0)?),
            "PERCENTILE.INC" | "PERCENTILE.EXC" => {
                let Some(c) = self.model_column(need(0)?) else {
                    return refuse("a percentile of something other than a column");
                };
                match self.eng.percentile_agg(up, c, need(1)?) {
                    Some(agg) => Ok(X::Agg(agg, c)),
                    None => refuse("a percentile that is not written"),
                }
            }
            "ISINSCOPE" => match self.model_column(need(0)?) {
                Some(c) => Ok(X::Scoped(c)),
                None => refuse("ISINSCOPE of something other than a column"),
            },
            "ISFILTERED" => self.is_filtered(need(0)?),
            "CALCULATE" => {
                let calc = self.filters(args.get(1..).unwrap_or(&[]))?;
                let body = need(0)?;
                let (calc, x) = self.calculated(calc, |p| p.scalar(body))?;
                Ok(X::Calc(Rc::new(calc), Box::new(x)))
            }
            "IF" | "IF.EAGER" => {
                let c = self.scalar(need(0)?)?;
                let a = self.scalar(need(1)?)?;
                let b = match arg(args, 2) {
                    Some(b) => self.scalar(b)?,
                    None => X::Const(V::Blank),
                };
                Ok(X::If(Box::new([c, a, b])))
            }
            "SWITCH" => self.switch(args),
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
            "COALESCE" => Ok(X::First(self.scalars(args)?)),
            "IFERROR" => Ok(X::Caught(
                Box::new(self.scalar(need(0)?)?),
                Box::new(self.scalar(need(1)?)?),
            )),
            "ISERROR" => Ok(X::Fails(Box::new(self.scalar(need(0)?)?))),
            "DIVIDE" => {
                let mut all = vec![self.scalar(need(0)?)?, self.scalar(need(1)?)?];
                if let Some(x) = arg(args, 2) {
                    all.push(self.scalar(x)?);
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
                let Some(c) = self.model_column(need(0)?) else {
                    return refuse("RELATED of something other than a column");
                };
                let home = self.eng.col_table(c)?;
                let from = self.contexts.iter().rev().find_map(|x| match x.shape.model {
                    Some(t) if t != home && self.eng.expanded(t).iter().any(|(to, _)| *to == home) => {
                        Some(x.rows)
                    }
                    _ => None,
                });
                match from {
                    Some(rows) => Ok(X::Related(rows, c)),
                    None => Err(self.not_related(c)),
                }
            }
            "EARLIER" | "EARLIEST" => self.earlier(up, need(0)?, arg(args, 1)),
            "SELECTEDVALUE" | "HASONEVALUE" => {
                let Some(c) = self.model_column(need(0)?) else {
                    return refuse("the value of something other than a column");
                };
                let t = Box::new(T::Values(c, true));
                if up == "HASONEVALUE" {
                    return Ok(X::One(t));
                }
                let other = match arg(args, 1) {
                    Some(x) => self.scalar(x)?,
                    None => X::Const(V::Blank),
                };
                Ok(X::Lone(t, Box::new(other)))
            }
            "DATEDIFF" => {
                let sides = vec![self.scalar(need(0)?)?, self.scalar(need(1)?)?];
                match difference(need(2)?) {
                    Some(f) => Ok(X::Fun(f, sides)),
                    None => refuse("DATEDIFF by an unknown interval"),
                }
            }
            _ if self.is_table(e) => {
                let (t, shape) = self.table(e)?;
                match shape.cols.len() {
                    1 => Ok(X::Sole(Box::new(t))),
                    _ => refuse("a table as a value"),
                }
            }
            _ => self.function(e, up, args),
        }
    }

    /// `EARLIER` and `EARLIEST`: the column `e` in a row context further out, and what the evaluator says where there is none.
    fn earlier(&mut self, up: &str, e: &Expr, passes: Option<&Expr>) -> Out<X> {
        let unsupported = |why: String| Err(Stop::Failed(Fail::Unsupported(why)));
        let Expr::Column { table, name, .. } = e else {
            return unsupported(format!("{up}() of something other than a column"));
        };
        let n = match passes {
            None => 1.0,
            Some(x) => match self.scalar(x)? {
                X::Const(v) => super::super::num(&v)?.unwrap_or(0.0),
                _ => return refuse("a number of passes that is not constant"),
            },
        };
        if n < 1.0 || n.fract() != 0.0 {
            let why = format!("{up}(): the number of passes is a whole number from 1");
            return Err(Stop::Failed(Fail::dax(why)));
        }
        let held = self.holding(table.as_deref(), name);
        let at = |k: usize| held.get(k).map(|(rows, i, _)| X::Row(*rows, *i));
        let label = super::super::expr_label(e);
        let far = held.len() as f64 > n;
        match (up, held.len()) {
            (_, 0) => Err(Stop::Failed(Fail::dax(format!(
                "{up}(): no row context holds {label}"
            )))),
            (_, 1) if self.contexts.len() > 1 => unsupported(format!(
                "{up}() where one row context only holds {label}: the reference does not say whether those of other \
                 tables count"
            )),
            ("EARLIEST", k) if k > 2 => unsupported(format!(
                "EARLIEST() where {k} row contexts hold {label}: the reference does not say which one it reads; \
                 EARLIER({label}, n) does"
            )),
            ("EARLIEST", 2) => at(1).map_or_else(|| refuse("a row that is not there"), Ok),
            _ if far => at(n as usize).map_or_else(|| refuse("a row that is not there"), Ok),
            _ => Err(Stop::Failed(Fail::dax(format!(
                "{up}(): there is no row context that far out for {label}"
            )))),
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
        let asked = bridged(e);
        let none = (None, None);
        if asked.is_none() && kernel(up, &vec![None; args.len()], none, &self.known).is_none() {
            // (its name is the cause)
            return refuse(bicraft_dax::signature(up).map_or("an unknown function", |s| s.name));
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
            return refuse("a function that reads more than values");
        };
        let (mut xs, mut types) = (Vec::with_capacity(which.len()), Vec::new());
        for i in which {
            match arg(args, i) {
                Some(a) => {
                    xs.push(self.scalar(a)?);
                    types.push(self.type_of(a));
                }
                None => return refuse("a missing argument"),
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
            let env = names
                .iter()
                .cloned()
                .zip(values.into_iter().map(Bind::S))
                .collect();
            let fc = FCtx::default();
            let scope = Scope {
                fc: &fc,
                rc: &[],
                env: &env,
                depth: 0,
                mdepth: 0,
            };
            let noted = self.eng.noted_types();
            let of = names.iter().zip(&types).map(|(n, t)| (n.clone(), None, *t));
            self.eng.type_tables.extend(of);
            let v = self.eng.scalar(&call, &scope);
            self.eng.forget_types(noted);
            if let Ok(v) = v {
                return Ok(X::Const(v));
            }
        }
        Ok(X::Asked(Rc::new(Question { call, names, types }), xs))
    }

    fn switch(&mut self, args: &[Option<Expr>]) -> Out<X> {
        let (Some(of), rest) = (arg(args, 0), args.get(1..).unwrap_or(&[])) else {
            return refuse("a missing argument");
        };
        let of = self.scalar(of)?;
        let truths = matches!(of, X::Const(V::Bool(true)));
        // (its value is read once)
        let slot = self.fresh();
        let mut cases = Vec::new();
        let mut otherwise = X::Const(V::Blank);
        for pair in rest.chunks(2) {
            match pair {
                [Some(w), Some(r)] => cases.push((self.scalar(w)?, self.scalar(r)?)),
                [Some(x)] => otherwise = self.scalar(x)?,
                _ => return refuse("a missing argument"),
            }
        }
        let same: Kernel = std::sync::Arc::new(|v| {
            let (a, b) = (v.get(0)?, v.get(1)?);
            if a.is_blank() || b.is_blank() {
                return Ok(V::Bool(a.is_blank() && b.is_blank()));
            }
            Ok(V::Bool(super::super::equal_vals(a, b)?))
        });
        for (w, r) in cases.into_iter().rev() {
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
        let (Some(src), Some(body)) = (arg(args, 0), arg(args, 1)) else {
            return refuse("a missing argument");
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
                _ => return refuse("RANKX in an order that is not constant"),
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

    /// Whether the filter argument, or the table, reads no row, no cell and no variable.
    fn alone(&mut self, e: &Expr, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => true,
            Expr::Name { name, .. } => self.env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)),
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
                    "ALL" | "ALLNOBLANKROW" | "REMOVEFILTERS" | "ALLEXCEPT" | "USERELATIONSHIP"
                    | "CROSSFILTER" | "ALLSELECTED" => {
                        (up != "ALLSELECTED" || self.shown) && args.iter().flatten().all(|a| {
                            matches!(a, Expr::Column { table: Some(_), .. })
                                || matches!(a, Expr::Name { name, .. } if self.eng.table_id(name).is_some())
                                || keyword(a).is_some()
                        })
                    }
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
            if self.alone(a, 0) {
                if calc.same.is_empty() {
                    calc.places.same = at;
                }
                calc.same.push(a.clone());
                continue;
            }
            if let Expr::Call { name, args, .. } = a
                && name.eq_ignore_ascii_case("ALLSELECTED")
            {
                let cols = self.columns_named(args)?;
                self.goes_back = true;
                calc.selected.push(cols);
                continue;
            }
            let (mut of, mut keep) = (a, false);
            if let Expr::Call { name, args, .. } = a
                && name.eq_ignore_ascii_case("KEEPFILTERS")
                && let Some(x) = arg(args, 0)
            {
                (of, keep) = (x, true);
            }
            if !self.compared((of, keep), at, &mut calc)? {
                let kept = self.kept(of, keep)?;
                calc.places.kept.push(at);
                calc.kept.push(kept);
            }
        }
        Ok(calc)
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
                    None => return refuse("an unknown table"),
                },
                _ => return refuse("ALLSELECTED of something other than columns"),
            }
        }
        Ok(args.iter().any(Option::is_some).then_some(cols))
    }

    /// The condition of a filter written in full on one column: `FILTER(ALL(T[c]), T[c] > x)`. With `ALLSELECTED`, where it
    /// reads no row: the values it shows too, as a filter that keeps them all, which such a condition stands beside.
    fn condition_on<'e>(&mut self, of: &'e Expr) -> Option<(ColId, &'e Expr, Option<Expr>)> {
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
        if !name.eq_ignore_ascii_case("FILTER") {
            return None;
        }
        let shown = match all.eq_ignore_ascii_case("ALL") {
            true => None,
            false if all.eq_ignore_ascii_case("ALLSELECTED") && self.shown => {
                let whole = Expr::Bool {
                    value: true,
                    span: x.span(),
                };
                let mut every = of.clone();
                if let Expr::Call { args, .. } = &mut every {
                    args.truncate(1);
                    args.push(Some(whole));
                }
                Some(every)
            }
            false => return None,
        };
        Some((self.model_column(c)?, x, shown))
    }

    /// Takes the filter `of` as a column compared with a value of the row; `false`: it is something else.
    fn compared(&mut self, (of, keep): (&Expr, bool), at: usize, calc: &mut Calc) -> Out<bool> {
        let (of, only, shown) = match self.condition_on(of) {
            Some((.., Some(_))) if keep => return Ok(false),
            Some((c, x, shown)) => (x, Some(c), shown),
            None => (of, None, None),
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
            } if p.eng.measure_def(Some(t), name).is_none() => p.eng.col_id(t, name),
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
        if only.is_some_and(|o| o != c) || self.reads_columns(value) {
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
            None => return refuse("a filter that depends on the row or the cell"),
        }
        if let Some(shown) = shown {
            if calc.same.is_empty() {
                calc.places.same = at;
            }
            calc.same.push(shown);
        }
        Ok(true)
    }

    /// The filter `of` as a table for each row: itself, or the values of its columns for which it holds.
    fn kept(&mut self, of: &Expr, keep: bool) -> Out<Kept> {
        let (table, shape) = if self.is_table(of) {
            self.table(of)?
        } else {
            let mut cols: Vec<Expr> = Vec::new();
            self.filtered_columns(of, &mut cols, 0)?;
            if cols.is_empty() {
                let why = "a CALCULATE filter that references no column";
                return Err(Stop::Failed(Fail::Unsupported(why.into())));
            }
            let call = |name: &str, args: Vec<Option<Expr>>| Expr::Call {
                name: name.to_string(),
                name_span: of.span(),
                args,
                span: of.span(),
            };
            let all = call("ALL", cols.into_iter().map(Some).collect());
            self.table(&call("FILTER", vec![Some(all), Some(of.clone())]))?
        };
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
            return refuse("an expression nested too deeply");
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Column {
                table: Some(t), name, ..
            } if self.eng.measure_def(Some(t), name).is_none() => {
                let Some(c) = self.eng.col_id(t, name) else {
                    return refuse("a filter on an unknown column");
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
            Expr::Number { .. }
            | Expr::Str { .. }
            | Expr::Date { .. }
            | Expr::Bool { .. }
            | Expr::Name { .. }
            | Expr::TableCtor { .. }
            | Expr::Call { .. } => Ok(()),
            _ => refuse("a filter that depends on the row or the cell"),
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
            Expr::Chain { .. } | Expr::Var { .. } => true,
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
        Ok(ByLevel { read, whole })
    }

    /// The table `e` as a reader that evaluates `exprs` in each of its rows sees it.
    fn table_read_by(&mut self, e: &Expr, exprs: &[&Expr]) -> Out<(T, Shape)> {
        let (t, shape) = self.leveled(e)?;
        let T::Levels(inner, l) = t else {
            return Ok((t, shape));
        };
        let l = self.levels_read(&l, &shape, exprs)?;
        if l.whole {
            return Ok((self.unleveled(T::Levels(inner, l), &shape)?, shape));
        }
        let width = shape.cols.len();
        let read = l.read.iter().enumerate().filter(|(_, r)| **r).map(|(i, _)| i);
        Ok((T::First(inner, read.chain([width]).collect()), shape))
    }

    /// The table `e`, with the level of each row when it has subtotals.
    fn leveled(&mut self, e: &Expr) -> Out<(T, Shape)> {
        if self.depth > MAX_DEPTH {
            return refuse("a table nested too deeply");
        }
        self.depth = self.depth.saturating_add(1);
        let r = self.table_of(e);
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
                        _ => refuse("a value as a table"),
                    };
                }
                match self.eng.table_id(name) {
                    Some(t) if !self.eng.tabs.get(t).is_some_and(|t| t.query) => {
                        Ok((T::Model(t, false), self.model_shape(t)))
                    }
                    _ => refuse("an unknown table"),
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
            Expr::TableCtor { rows, .. } if self.alone(e, 0) => {
                let width = match rows.first() {
                    Some(Expr::Tuple { items, .. }) => items.len(),
                    _ => 1,
                };
                let cols = self.eng.ctor_cols(rows, width, 0);
                Ok((T::Fixed(e.clone()), Shape { cols, model: None }))
            }
            Expr::TableCtor { rows, .. } => {
                let mut parts = Vec::with_capacity(rows.len());
                let mut width = None;
                for r in rows {
                    let items = match r {
                        Expr::Tuple { items, .. } => items.as_slice(),
                        other => std::slice::from_ref(other),
                    };
                    if width.replace(items.len()).is_some_and(|w| w != items.len()) {
                        return Err(Stop::Failed(Fail::dax("a table's rows of different widths")));
                    }
                    parts.push(T::One(items.iter().map(|x| self.scalar(x)).collect::<Out<_>>()?));
                }
                let cols = self.eng.ctor_cols(rows, width.unwrap_or(1), 0);
                Ok((T::Set(SetOf::Union, parts), Shape { cols, model: None }))
            }
            _ => refuse("a table made otherwise"),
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

    fn made(&mut self, items: &[(String, &Expr)], shape: &Shape) -> Out<(Rows, Vec<TCol>, Vec<X>)> {
        let mut cols = Vec::with_capacity(items.len());
        for (n, e) in items {
            cols.push(TCol::named(n.clone(), self.eng.type_in(e, &shape.cols)));
            self.note_stand_in(n, e);
        }
        let (rows, xs) = self.within(shape, |p| items.iter().map(|(_, e)| p.scalar(e)).collect())?;
        Ok((rows, cols, xs))
    }

    fn table_call(&mut self, e: &Expr, up: &str, args: &[Option<Expr>]) -> Out<(T, Shape)> {
        let need = |i: usize| match arg(args, i) {
            Some(a) => Ok(a),
            None => Err(Stop::Refused("a missing argument")),
        };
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
                    None => Err(Stop::Failed(Fail::Unsupported(format!(
                        "{up}() of a column added by an iterator"
                    )))),
                },
                Expr::Name { name, .. }
                    if up == "VALUES" && self.var(name).is_none() && self.eng.table_id(name).is_some() =>
                {
                    match self.table(need(0)?)? {
                        (T::Model(t, _), shape) => Ok((T::Model(t, true), shape)),
                        _ => refuse("the values of a table of the model"),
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
                        Some(t) if !self.eng.tabs.get(t).is_some_and(|t| t.query) => {
                            Ok((T::Fixed(e.clone()), self.model_shape(t)))
                        }
                        _ => refuse("an unknown table"),
                    };
                }
                for a in args.iter().flatten() {
                    match self.model_column(a) {
                        Some(c) => cols.push(TCol::of(c)),
                        None => return refuse("every row of a table"),
                    }
                }
                Ok((T::Fixed(e.clone()), Shape { cols, model: None }))
            }
            "ALLSELECTED" if !self.shown => {
                let (t, shape) = match args {
                    [Some(Expr::Name { name, .. })] => match self.eng.table_id(name) {
                        Some(t) if !self.eng.tabs.get(t).is_some_and(|t| t.query) => {
                            (T::Model(t, true), self.model_shape(t))
                        }
                        _ => return refuse("an unknown table"),
                    },
                    [Some(a)] => match self.model_column(a) {
                        Some(c) => (
                            T::Values(c, true),
                            Shape {
                                cols: vec![TCol::of(c)],
                                model: None,
                            },
                        ),
                        None => return refuse("ALLSELECTED of something other than columns"),
                    },
                    several => {
                        let mut cols = Vec::with_capacity(several.len());
                        for a in several.iter().flatten() {
                            match self.model_column(a) {
                                Some(c) => cols.push(c),
                                None => return refuse("ALLSELECTED of something other than columns"),
                            }
                        }
                        self.together_in(cols)?
                    }
                };
                self.goes_back = true;
                Ok((T::Shown(Box::new(t)), shape))
            }
            "KEEPFILTERS" => self.table(need(0)?),
            // (the values are those of the columns named from here on)
            "TREATAS" => {
                let (t, shape) = self.table(need(0)?)?;
                let mut cols = Vec::with_capacity(shape.cols.len());
                for a in args.iter().skip(1).flatten() {
                    match self.model_column(a) {
                        Some(c) => cols.push(TCol::of(c)),
                        None => return refuse("TREATAS of something other than columns of the model"),
                    }
                }
                if cols.len() != shape.cols.len() {
                    return refuse("TREATAS of a table of other columns");
                }
                Ok((t, Shape { cols, model: None }))
            }
            "FILTER" => {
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
                if self.rows_of_a_table(e, 0) {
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
                    let all = own.chain(xs).chain([X::Row(rows, width)]).collect();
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
                    return refuse("RELATEDTABLE of something other than a table");
                }
                let (calc, (t, shape)) = self.calculated(Calc::default(), |p| p.table(of))?;
                Ok((T::Calc(Rc::new(calc), Box::new(t)), shape))
            }
            "SUMMARIZE" => {
                if let Some(made) = self.summarized(args)? {
                    return Ok(made);
                }
                let (t, shape) = self.table(need(0)?)?;
                let (rows, made) = self.within(&shape, |p| {
                    let mut made = Vec::new();
                    for a in args.iter().skip(1).flatten() {
                        let Expr::Column { table, name, .. } = a else {
                            return refuse("SUMMARIZE with columns made in it");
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
                    return refuse("SUMMARIZE without a column");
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
                            (Err(Stop::Failed(_)), Some(c)) => match p.not_related(c) {
                                Stop::Failed(f) => (TCol::of(c), X::Raised(Wrong::new(f))),
                                why => return Err(why),
                            },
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
                    cols.push(TCol::named(n.clone(), self.eng.static_type(e, 0)));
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
                None => refuse("CURRENTGROUP outside GROUPBY"),
            },
            "TOPN" => {
                let n = self.scalar(need(0)?)?;
                let (t, shape) = self.leveled(need(1)?)?;
                let mut keys: Vec<(&Expr, bool)> = Vec::new();
                let mut i = 2usize;
                while let Some(e) = arg(args, i) {
                    i = i.saturating_add(1);
                    let desc = match arg(args, i).map(|o| (o, keyword(o))) {
                        Some((_, Some(k))) if k == "ASC" => Some(false),
                        Some((_, Some(k))) if k == "DESC" => Some(true),
                        Some((Expr::Number { text, .. }, _)) => Some(text.trim() == "0"),
                        Some((Expr::Bool { value, .. }, _)) => Some(!*value),
                        _ => None,
                    };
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
                let (rows, mut xs) = self.within(&shape, |p| {
                    keys.iter().map(|(e, _)| p.scalar(e)).collect::<Out<Vec<X>>>()
                })?;
                // (without an order every row ties)
                if xs.is_empty() {
                    xs.push(X::Const(V::Num(0.0)));
                }
                let dirs = keys.iter().map(|(_, d)| *d).chain([true]);
                let keys = xs.into_iter().zip(dirs).collect();
                Ok((
                    leveled_as(T::Top(Box::new(n), Box::new(t), rows, keys), levels),
                    shape,
                ))
            }
            "CROSSJOIN" => {
                let (mut all, mut cols) = (Vec::new(), Vec::new());
                for a in args.iter().flatten() {
                    let (t, shape) = self.table(a)?;
                    all.push(t);
                    cols.extend(shape.cols);
                }
                self.eng.check_names(&cols, up)?;
                Ok((T::Cross(all), Shape { cols, model: None }))
            }
            "GENERATE" => {
                let (t, shape) = self.table(need(0)?)?;
                let second = need(1)?;
                let (rows, (u, more)) = self.within(&shape, |p| p.table(second))?;
                let mut cols = shape.cols;
                cols.extend(more.cols);
                self.eng.check_names(&cols, up)?;
                Ok((
                    T::Each(Box::new(t), rows, Box::new(u)),
                    Shape { cols, model: None },
                ))
            }
            "CALCULATETABLE" => {
                let calc = self.filters(args.get(1..).unwrap_or(&[]))?;
                let body = need(0)?;
                let (calc, (t, shape)) = self.calculated(calc, |p| p.table(body))?;
                Ok((T::Calc(Rc::new(calc), Box::new(t)), shape))
            }
            "ROW" => {
                let items = pairs(args, 0, up)?;
                let mut cols = Vec::with_capacity(items.len());
                let mut xs = Vec::with_capacity(items.len());
                for (n, e) in &items {
                    cols.push(TCol::named(n.clone(), self.eng.static_type(e, 0)));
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
            _ => refuse(bicraft_dax::signature(up).map_or("an unknown table function", |s| s.name)),
        }
    }

    /// The combinations of columns of one table that its rows have.
    fn together_in(&mut self, cols: Vec<ColId>) -> Out<(T, Shape)> {
        let Some(home) = cols.first().map(|c| self.eng.col_table(*c)).transpose()? else {
            return refuse("a missing argument");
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

    /// `RELATED` where no row leads to the column `c`.
    fn not_related(&mut self, c: ColId) -> Stop {
        let of = self.eng.col_name(c);
        Stop::Failed(Fail::dax(format!(
            "RELATED({of}) needs a row context of a related table"
        )))
    }

    /// `UNION`, `INTERSECT` and `EXCEPT`.
    fn sets(&mut self, up: &str, args: &[Option<Expr>]) -> Out<(T, Shape)> {
        let mut all = Vec::with_capacity(args.len());
        let mut shape: Option<Shape> = None;
        for a in args.iter().flatten() {
            let (t, s) = self.table(a)?;
            match &shape {
                None => shape = Some(s),
                Some(first) if first.cols.len() != s.cols.len() => {
                    return Err(Stop::Failed(Fail::dax(format!(
                        "{up}(): the tables have different numbers of columns"
                    ))));
                }
                Some(_) if up == "UNION" => {
                    // (a column is the model's where all the tables agree)
                    for (mine, theirs) in shape.iter_mut().flat_map(|f| f.cols.iter_mut()).zip(&s.cols) {
                        if mine.lin.is_some() && mine.lin != theirs.lin {
                            mine.origin = if mine.name.is_none() { mine.lin } else { None };
                            mine.name = Some(self.eng.tcol_name(mine));
                            mine.lin = None;
                        }
                    }
                }
                Some(_) => {}
            }
            all.push(t);
        }
        let Some(first) = shape else {
            return refuse("a missing argument");
        };
        let how = match up {
            "UNION" => SetOf::Union,
            "INTERSECT" => SetOf::Both,
            _ => SetOf::Without,
        };
        if how != SetOf::Union && all.len() != 2 {
            return refuse("a missing argument");
        }
        let shape = Shape {
            cols: first.cols,
            model: None,
        };
        Ok((T::Set(how, all), shape))
    }

    /// `CONCATENATEX`, `MEDIANX`, and percentiles of an expression.
    fn ordered(&mut self, up: &str, args: &[Option<Expr>]) -> Out<X> {
        let (Some(src), Some(body)) = (arg(args, 0), arg(args, 1)) else {
            return refuse("a missing argument");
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
        let (table, shape) = self.table_read_by(src, &read_of)?;
        let (rows, (body, keys)) = self.within(&shape, |p| {
            let body = p.scalar(body)?;
            let mut keys = Vec::with_capacity(given.len());
            for (k, desc) in &given {
                keys.push((p.scalar(k)?, *desc));
            }
            Ok((body, keys))
        })?;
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
            return refuse("a statistic of something other than a column");
        };
        let home = self.eng.col_table(c)?;
        let Some(i) = self.eng.value_cols(home).iter().position(|x| *x == c) else {
            return refuse("a statistic of something other than a column");
        };
        let rows = self.fresh();
        Ok(X::Listed(Box::new(Ordered {
            read: Read::Statistic(if up == "PRODUCT" { "PRODUCTX" } else { "GEOMEANX" }),
            table: T::Model(home, false),
            rows,
            body: X::Row(rows, i),
            keys: Vec::new(),
            with: None,
            order: InOrder::Rows,
        })))
    }

    fn select(&mut self, args: &[Option<Expr>]) -> Out<(T, Shape)> {
        let Some(src) = arg(args, 0) else {
            return refuse("a missing argument");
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
                _ => return refuse("SELECTCOLUMNS with other arguments"),
            };
            self.note_stand_in(&name, e);
            // (a plain column keeps its lineage)
            let lin = self.eng.lineage_in(e, &shape.cols);
            let ty = match lin {
                Some(c) => self.eng.col_type(c),
                None => self.eng.type_in(e, &shape.cols),
            };
            cols.push(TCol {
                lin,
                name: Some(name),
                ty,
                qualified: qualified && lin.is_some(),
                origin: None,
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

    /// Whether `e` names a variable that is not the query's.
    fn names_locals(&self, e: &Expr, depth: usize) -> bool {
        let d = depth.saturating_add(1);
        match e {
            Expr::Name { name, .. } => {
                self.var(name).is_some() && !self.env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name))
            }
            e => {
                depth > MAX_DEPTH
                    || super::super::once::inside(e)
                        .into_iter()
                        .any(|x| self.names_locals(x, d))
            }
        }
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
        let mut rollups = Vec::new();
        let env = self.env.clone();
        let fc = FCtx::default();
        let scope = Scope {
            fc: &fc,
            rc: &[],
            env: &env,
            depth: 0,
            mdepth: 0,
        };
        let mut i = 0usize;
        while let Some(a) = arg(args, i) {
            match a {
                Expr::Str { .. } => break,
                Expr::Column { .. } => match self.model_column(a) {
                    Some(c) if !groups.contains(&c) => groups.push(c),
                    _ => return refuse("SUMMARIZECOLUMNS by something other than columns"),
                },
                Expr::Call { name, args: of, .. } if name.eq_ignore_ascii_case("ROLLUPADDISSUBTOTAL") => {
                    rollups.push(self.eng.rollup_arg(of, &mut groups, &scope)?);
                }
                Expr::Call { name, .. }
                    if ["ROLLUPGROUP", "ROLLUP", "NONVISUAL"]
                        .iter()
                        .any(|f| name.eq_ignore_ascii_case(f)) =>
                {
                    return refuse("SUMMARIZECOLUMNS with NONVISUAL");
                }
                // (the evaluator's own way of reading a filter; its variables are those of the query)
                other if self.is_table(other) => filters.push(other.clone()),
                _ => return refuse("SUMMARIZECOLUMNS with other arguments"),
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
        let levels = super::super::tables::rollup_levels(&rollups)?;
        let levels = levels.into_iter().map(|(rolled, filters)| Level {
            rolled,
            filters: filters.into_iter().cloned().collect(),
        });
        let levels: Vec<Level> = levels.collect();
        let more = levels.iter().flat_map(|l| &l.filters);
        let local = match filters.iter().chain(more).any(|e| self.names_locals(e, 0)) {
            false => None,
            true => {
                let mut of = |more: &[Expr]| {
                    let all: Vec<Option<Expr>> = filters.iter().chain(more).cloned().map(Some).collect();
                    self.filters(&all).map(Rc::new)
                };
                let base = of(&[])?;
                let each = levels.iter().map(|l| of(&l.filters));
                let each = each.collect::<Out<Vec<_>>>()?;
                Some((base, each))
            }
        };
        let items = pairs(args, i, "SUMMARIZECOLUMNS")?;
        // (`ALLSELECTED` goes back to the filters given here, whatever rows are around)
        let shown = std::mem::replace(&mut self.shown, true);
        let (mut values, mut written, mut ignored) = (Vec::new(), Vec::new(), Vec::new());
        for (n, e) in &items {
            cols.push(TCol::named(n.clone(), self.eng.static_type(e, 0)));
            let (e, under) = match e {
                Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("IGNORE") => match arg(args, 0) {
                    Some(x) => (x, true),
                    None => {
                        self.shown = shown;
                        return refuse("a missing argument");
                    }
                },
                other => (*other, false),
            };
            match self.scalar(e) {
                Ok(x) => values.push(x),
                Err(why) => {
                    self.shown = shown;
                    return Err(why);
                }
            }
            written.push(e.clone());
            ignored.push(under);
        }
        self.shown = shown;
        self.eng.check_names(&cols, "SUMMARIZECOLUMNS")?;
        let cells = Cells {
            groups,
            filters,
            levels,
            local,
            flags,
            values,
            written,
            ignored,
        };
        Ok((T::Cells(Box::new(cells)), Shape { cols, model: None }))
    }
}

fn leveled_as(t: T, levels: Option<ByLevel>) -> T {
    match levels {
        Some(l) => T::Levels(Box::new(t), l),
        None => t,
    }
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

#[path = "preview_eval_batch_grouped.rs"]
mod grouped;

#[path = "preview_eval_batch_refer.rs"]
mod refer;

#[path = "preview_eval_batch_windows.rs"]
pub(super) mod windows;
