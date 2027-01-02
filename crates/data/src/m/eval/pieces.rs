//! A query evaluated on the rows of its files a piece at a time, none of its tables held whole (G1074;
//! docs/formats/data-sources.md, *Tables read in pieces*).
//!
//! Role: evaluate m-expression (streaming)
//!
//! A query of large files is a tree of steps ([`Node`]): the files at its leaves are read in regions, row groups
//! or one after the other (*Combine files*, `Table.Combine`), and each piece goes through the steps above it, which
//! are the evaluator's own functions called on the piece. Most give each row what they would give it in the whole
//! table. The others hold what their answer is made of: a group its totals, a removal of duplicates the keys met, a
//! merge its smaller table, a sort the rows it sorts; when that is more than a step may hold, in a temporary file
//! ([`large`]).
//!
//! What is read is what the evaluator reads, once: a step that two others read is evaluated for the first of them and
//! kept for the second, one that a function names is evaluated whole. The error raised is the evaluator's: it makes a whole step before the next, so the first error is the
//! one of the innermost step, whatever row it is at. Each step has its number in that order; after an error the
//! rows still go through the steps before it, in case one of them raises its own. Whatever is not as expected gives
//! the query back ([`Halt::Back`]) to the evaluator, which starts again.

mod large;
mod plan;
pub(in crate::m) mod shelf;

use std::cell::RefCell;
use std::rc::Rc;

use super::carried::Errand;
use super::stream::{Base as CsvFile, Region, Regions};
use super::{Env, Frame, Interp, Slot, lib};
use crate::Error;
use crate::m::ast::{Expr, Param};
use crate::m::cols::{Rows, own, stack};
use crate::m::remote;
use crate::m::value::{Bin, Column, Flow, Func, MError, Res, Table, Value};
use plan::{Planner, plan, prune};

/// Bytes of a CSV file read at a time (tiny in tests, so small files have many pieces).
const REGION: usize = if cfg!(test) { 401 } else { 16 << 20 };
/// Rows of a Parquet file read at a time, or the row group that holds them.
const PIECE_ROWS: usize = if cfg!(test) { 30 } else { 1 << 20 };
/// Files smaller than this together are read as fast by the evaluator, which holds them.
const MIN_BYTES: u64 = if cfg!(test) { 1 } else { 32 << 20 };
/// Parquet files smaller than this are read whole by the evaluator, whatever the steps need of them.
const NARROW_BYTES: u64 = if cfg!(test) { 1 } else { 4 << 20 };
/// Most rows of a table read a row at a time, as files.
const MAX_FILES: usize = 20_000;
/// Rows of a connector's table given on at a time.
const REMOTE_ROWS: usize = if cfg!(test) { 30 } else { 1 << 18 };
/// How many times larger a merge's other table must be for its first one to be held in its place.
const MUCH_LARGER: u64 = 4;

/// Why an evaluation in pieces stops.
#[derive(Debug)]
pub(in crate::m) enum Halt {
    /// The evaluator is to evaluate the query.
    Back,
    /// The rows wanted were found.
    Enough,
    /// The error the query raises, and the file it is of when several are read.
    Raised(Rc<MError>, Option<Rc<str>>),
    Fail(Error),
}

type Run<T> = Result<T, Halt>;

/// A function called with a table and these arguments after it.
struct Step {
    stage: usize,
    f: Value,
    name: &'static str,
    args: Vec<Value>,
    carry: Carry,
}

/// What a step keeps of the pieces before.
enum Carry {
    /// Nothing.
    Alone,
    /// `Table.AddIndexColumn`: the rows numbered.
    Index(u64),
    /// `Table.Skip`: the rows still to skip.
    Skip(usize),
    /// `Table.FillDown`: the last row given.
    Fill(Option<Rc<Table>>),
    /// `Table.PromoteHeaders`: the columns the first row names.
    Named(Option<Vec<Column>>),
}

enum Node {
    /// `Csv.Document` of a file, and `Table.PromoteHeaders` of it.
    Csv {
        stage: usize,
        file: Box<CsvFile>,
        promote: Option<Step>,
    },
    /// `Parquet.Document` of a file, the columns read of it when not all are.
    Parquet {
        stage: usize,
        f: Value,
        file: Value,
        names: Vec<Rc<str>>,
        keep: Option<Vec<usize>>,
    },
    /// `DeltaLake.Table`, the columns and the data files read of it when not all are.
    Delta {
        stage: usize,
        f: Value,
        args: Vec<Value>,
        table: Rc<lib::delta::Opened>,
        keep: Option<Vec<usize>>,
        files: Option<Vec<usize>>,
    },
    /// A connector's table and the steps its source takes: read as the source gives its rows.
    Remote {
        stage: usize,
        v: Value,
        /// The step it is part of, for the privacy firewall.
        of: Option<usize>,
    },
    /// Anything else: evaluated whole.
    Base {
        stage: usize,
        e: Expr,
        env: Env,
        /// The step it is part of, for the privacy firewall.
        of: Option<usize>,
        made: Option<Rc<Table>>,
    },
    /// A step that two others read: evaluated once, for the first of them.
    Shared(Rc<RefCell<Shared>>),
    /// The files a table lists, each read by a function of its row and expanded (*Combine files*): a row at a time
    /// through the steps.
    Files {
        base: Box<Node>,
        steps: Vec<Step>,
        /// The table of the first file, read for its columns.
        first: Option<Rc<Table>>,
    },
    Step(Step, Box<Node>),
    Whole(Step, Box<Node>),
    Group(Step, Box<Node>),
    Distinct(Step, Box<Node>),
    Combine {
        step: Step,
        of: Vec<Node>,
    },
    Join(Box<Join>),
}

/// What the readers of a step share of it.
enum Shared {
    /// Not evaluated yet.
    Of(Node),
    /// Its rows, in memory or on a shelf; `None`: a step raised.
    Whole(Option<Rc<Table>>),
    Shelf(shelf::Shelf),
    /// Being evaluated.
    Busy,
}

impl Shared {
    /// Evaluates it, unless it is.
    fn made(of: &RefCell<Self>, cx: &mut Cx<'_>) -> Run<()> {
        if !matches!(&*of.borrow(), Self::Of(_)) {
            return Ok(());
        }
        let Self::Of(mut node) = of.replace(Self::Busy) else {
            return Err(Halt::Back);
        };
        let mut held = shelf::Held::default();
        node.run(cx, &mut |cx, t| held.push_aside(cx.interp, &t))?;
        let made = match held.into_shelf(cx.interp)? {
            Ok(shelf) => Self::Shelf(shelf),
            Err(held) => Self::Whole(held.table()?),
        };
        of.replace(made);
        Ok(())
    }
}

struct Join {
    by: Joining,
    left: Node,
    right: Node,
    /// The columns of the right table that a step reads, its keys apart; `None`: all.
    read: Option<Vec<Rc<str>>>,
}

/// The function of a merge.
struct Joining {
    stage: usize,
    f: Value,
    /// `Table.NestedJoin`, rather than `Table.Join`.
    nested: bool,
    /// The arguments but the two tables.
    args: Vec<Value>,
    kind: u8,
    /// The step that takes the place of the column of tables: it expands or removes it.
    then: Option<Step>,
}

impl Joining {
    /// Whether `column` is the one it adds.
    fn names(&self, column: &str) -> bool {
        self.nested && matches!(self.args.get(2), Some(Value::Text(t)) if **t == *column)
    }

    /// The arguments of the function called on these two tables, for the join kind `kind`.
    fn called(&self, left: Rc<Table>, right: Rc<Table>, kind: u8) -> Vec<Value> {
        let mut args = self.args.iter().cloned();
        let mut out = vec![Value::Table(left)];
        out.extend(args.next());
        out.push(Value::Table(right));
        out.extend(args);
        let at = if self.nested { 5 } else { 4 };
        out.resize(out.len().max(at + 1), Value::Null);
        if let Some(k) = out.get_mut(at) {
            *k = Value::num(f64::from(kind));
        }
        out
    }

    fn keys(&self, right: bool) -> &Value {
        self.args.get(usize::from(right)).unwrap_or(&Value::Null)
    }
}

/// What a run keeps.
struct Cx<'i> {
    interp: &'i mut Interp,
    /// The first error in the evaluator's order: its step, what it is, and the file being read.
    failed: Option<(usize, Halt)>,
    /// The file being read, of several.
    file: Option<Rc<str>>,
}

/// Whether the privacy firewall refused a source beside another.
fn refused_beside(e: &Error) -> bool {
    matches!(e, Error::Evaluation { reason, .. } if reason == "Formula.Firewall")
}

impl Cx<'_> {
    /// Whether the step `stage` still matters: an error before it is the query's.
    fn runs(&self, stage: usize) -> bool {
        self.failed.as_ref().is_none_or(|(at, _)| stage < *at)
    }

    /// `f` as the step `stage`; `None` when it raises, or one before it did.
    fn at<T>(&mut self, stage: usize, f: impl FnOnce(&mut Interp) -> Res<T>) -> Run<Option<T>> {
        if !self.runs(stage) {
            return Ok(None);
        }
        match self.interp.check_stop().and_then(|()| f(self.interp)) {
            Ok(v) => Ok(Some(v)),
            Err(Flow::Err(e)) => {
                self.failed = Some((stage, Halt::Raised(e, self.file.clone())));
                Ok(None)
            }
            // a source refused beside another is refused by the evaluator, which names its step
            Err(Flow::Fatal(e)) if refused_beside(&e) || self.interp.is_split() => Err(Halt::Back),
            // (what ends the evaluation itself)
            Err(Flow::Fatal(e @ Error::LimitExceeded(_))) => Err(Halt::Fail(e)),
            // what is refused has its place among the errors, as a step before may raise one at a later row
            Err(Flow::Fatal(e)) => {
                self.failed = Some((stage, Halt::Fail(e)));
                Ok(None)
            }
        }
    }

    /// `f(t, …args)`, a table.
    fn call(&mut self, stage: usize, f: &Value, args: Vec<Value>) -> Run<Option<Rc<Table>>> {
        match self.at(stage, |i| i.call(f, args))? {
            Some(v) => table(v).map(Some),
            None => Ok(None),
        }
    }
}

/// The table `v`, without what is said of it or of its cells: a query that asks for that is the evaluator's
/// ([`Planner::asks_metadata`]).
fn table(v: Value) -> Run<Rc<Table>> {
    let v = match v {
        Value::Described(_) => v.plain().clone(),
        v => v,
    };
    match v {
        Value::Table(t) if t.cube.is_none() => Ok(t),
        _ => Err(Halt::Back),
    }
}

/// The rows `rows` of `t`.
fn part(t: &Table, rows: std::ops::Range<usize>) -> Rc<Table> {
    Rc::new(lib::table::with_rows(t, t.rows.range(rows)))
}

/// The row `row` of a table that lists files: their bytes, once read, are the row's and not the table's.
fn listed(t: &Table, row: usize) -> Rc<Table> {
    let fresh = |v: Value| match &v {
        Value::Binary(b) => match b.unread().filter(|_| b.metadata.is_none()) {
            Some(f) => Value::Binary(Rc::new(Bin::file(f.clone()))),
            None => v,
        },
        _ => v,
    };
    let values: Vec<Value> = t.rows.row(row).into_iter().map(fresh).collect();
    Rc::new(lib::table::with_rows(t, vec![values].into()))
}

/// Whether two tables have the same columns, of the same types.
pub(in crate::m) fn same_columns(a: &[Column], b: &[Column]) -> bool {
    let same = |a: &Column, b: &Column| {
        a.name == b.name
            && (a.ty.kind, a.ty.facet, a.ty.nullable) == (b.ty.kind, b.ty.facet, b.ty.nullable)
            && a.ty.fields.is_some() == b.ty.fields.is_some()
            && a.ty.ext.is_some() == b.ty.ext.is_some()
    };
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
}

type Out<'o> = &'o mut dyn FnMut(&mut Cx<'_>, Rc<Table>) -> Run<()>;

impl Step {
    /// The step called on the next piece `t`.
    fn on(&mut self, cx: &mut Cx<'_>, t: Rc<Table>) -> Run<Option<Rc<Table>>> {
        if !cx.runs(self.stage) {
            return Ok(None);
        }
        let mut vals = vec![Value::Null];
        vals.extend(self.args.iter().cloned());
        let mut before = false;
        let mut t = t;
        match &mut self.carry {
            Carry::Alone => {}
            Carry::Index(n) => {
                let rows = t.rows.len() as u64;
                if *n > 0 {
                    vals.resize(vals.len().max(3), Value::Null);
                    let number = |v: Option<&Value>, none: f64| match v {
                        Some(Value::Number(n)) => n.f(),
                        _ => none,
                    };
                    let from = number(vals.get(2), 0.0) + number(vals.get(3), 1.0) * *n as f64;
                    if let Some(v) = vals.get_mut(2) {
                        *v = Value::num(from);
                    }
                }
                *n = n.saturating_add(rows);
            }
            Carry::Skip(n) => {
                let skipped = (*n).min(t.rows.len());
                *n -= skipped;
                return Ok(Some(part(&t, skipped..t.rows.len())));
            }
            Carry::Named(Some(named)) if named.len() == t.columns.len() => {
                return Ok(Some(Rc::new(Table {
                    columns: named.clone(),
                    ..lib::table::with_rows(&t, t.rows.clone())
                })));
            }
            // the first row may be in the next piece
            Carry::Named(None) if t.rows.is_empty() => return Err(Halt::Back),
            Carry::Named(None) => {}
            Carry::Named(Some(_)) => return Err(Halt::Back),
            Carry::Fill(last) => {
                if let Some(last) = last {
                    let width = t.columns.len();
                    let rows = stack(vec![last.rows.clone(), t.rows.clone()], width).ok_or(Halt::Back)?;
                    t = Rc::new(lib::table::with_rows(&t, rows));
                    before = true;
                }
            }
        }
        if let Some(v) = vals.first_mut() {
            *v = Value::Table(t);
        }
        let Some(mut out) = cx.call(self.stage, &self.f, vals)? else {
            return Ok(None);
        };
        if let Carry::Named(named) = &mut self.carry {
            *named = Some(out.columns.clone());
        }
        if let Carry::Fill(last) = &mut self.carry {
            let n = out.rows.len();
            if n > 0 {
                let row = part(&out, n - 1..n);
                let rows = own(&row.rows, row.columns.len()).ok_or(Halt::Back)?;
                *last = Some(Rc::new(lib::table::with_rows(&row, rows)));
            }
            if before {
                out = part(&out, 1..n);
            }
        }
        Ok(Some(out))
    }

    /// The step called on `t` as if it were the whole table.
    fn whole(&self, cx: &mut Cx<'_>, t: Rc<Table>) -> Run<Option<Rc<Table>>> {
        let mut vals = vec![Value::Table(t)];
        vals.extend(self.args.iter().cloned());
        cx.call(self.stage, &self.f, vals)
    }
}

/// The columns of `t` named `names`, in its order; `None` when one is not there, or none is left out.
fn columns_named(t: &Table, names: &[Rc<str>]) -> Option<Vec<usize>> {
    let mut places = names.iter().map(|n| t.index(n)).collect::<Option<Vec<_>>>()?;
    places.sort_unstable();
    places.dedup();
    (places.len() < t.columns.len()).then_some(places)
}

/// `t` with the columns at `places` alone.
fn narrowed(t: &Rc<Table>, places: &[usize]) -> Run<Rc<Table>> {
    let cols = t.rows.cols(t.columns.len()).ok_or(Halt::Back)?;
    let kept = places.iter().filter_map(|&c| cols.get(c).cloned()).collect();
    Ok(Rc::new(Table {
        columns: places.iter().filter_map(|&c| t.columns.get(c).cloned()).collect(),
        rows: Rows::of_cols(t.rows.len(), kept),
        keys: Vec::new(),
        partition: None,
        cube: None,
    }))
}

impl Node {
    /// The bytes of the files under it, about, when they are known.
    fn size(&self) -> Option<u64> {
        match self {
            Node::Csv { file, .. } => Some(file.size()),
            // (its columns are packed)
            Node::Parquet {
                file: Value::Binary(b),
                ..
            } => Some(b.file_path()?.metadata().ok()?.len().saturating_mul(3)),
            Node::Delta { table, .. } => Some(table.bytes().saturating_mul(3)),
            Node::Step(_, of) | Node::Whole(_, of) => of.size(),
            Node::Combine { of, .. } => of.iter().map(Node::size).sum(),
            Node::Shared(of) => match &*of.borrow() {
                Shared::Of(node) => node.size(),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether a merge is in it.
    fn joins(&self) -> bool {
        match self {
            Node::Join(_) => true,
            Node::Step(_, of) | Node::Whole(_, of) | Node::Group(_, of) | Node::Distinct(_, of) => of.joins(),
            Node::Combine { of, .. } => of.iter().any(Node::joins),
            Node::Files { base, .. } => base.joins(),
            Node::Shared(of) => matches!(&*of.borrow(), Shared::Of(node) if node.joins()),
            Node::Csv { .. }
            | Node::Parquet { .. }
            | Node::Delta { .. }
            | Node::Remote { .. }
            | Node::Base { .. } => false,
        }
    }

    /// Notes each connector's table of the tree as read by its step, before any is asked for its rows: the privacy
    /// firewall then judges them all together ([`Interp::is_split`]), whatever the order they are asked in.
    fn foresee(&self, interp: &mut Interp) -> Res<()> {
        match self {
            Node::Remote { v, of, .. } => interp.for_step(*of, |i| remote::foresee(i, v)),
            Node::Join(j) => {
                j.left.foresee(interp)?;
                j.right.foresee(interp)
            }
            Node::Step(_, of) | Node::Whole(_, of) | Node::Group(_, of) | Node::Distinct(_, of) => {
                of.foresee(interp)
            }
            Node::Combine { of, .. } => of.iter().try_for_each(|n| n.foresee(interp)),
            Node::Files { base, .. } => base.foresee(interp),
            Node::Shared(of) => match &*of.borrow() {
                Shared::Of(node) => node.foresee(interp),
                _ => Ok(()),
            },
            Node::Csv { .. } | Node::Parquet { .. } | Node::Delta { .. } | Node::Base { .. } => Ok(()),
        }
    }

    /// The value of a base.
    fn made(&mut self, cx: &mut Cx<'_>) -> Run<Option<Rc<Table>>> {
        let Node::Base {
            stage,
            e,
            env,
            of,
            made,
        } = self
        else {
            return Err(Halt::Back);
        };
        if made.is_none() {
            *made = match cx.at(*stage, |i| i.for_step(*of, |i| i.eval(e, env)))? {
                Some(v) => Some(table(v)?),
                None => None,
            };
        }
        Ok(made.clone())
    }

    /// Hands the rows of the node to `out`, piece after piece, one at least unless a step raised.
    fn run(&mut self, cx: &mut Cx<'_>, out: Out<'_>) -> Run<()> {
        match self {
            Node::Base { .. } => match self.made(cx)? {
                Some(t) => out(cx, t),
                None => Ok(()),
            },
            Node::Csv { stage, file, promote } => {
                let Some(regions) = cx.at(*stage, |i| Regions::of(i, file, REGION))? else {
                    return Ok(());
                };
                let mut regions = regions.ok_or(Halt::Back)?;
                // the columns the file's first record names
                let mut named: Option<Vec<Column>> = None;
                loop {
                    let t = match cx.at(*stage, |i| regions.next(i, file))? {
                        Some(Region::Table(v)) => {
                            let t = table(v)?;
                            cx.interp.read_rows(t.rows.len());
                            t
                        }
                        Some(Region::Other) => return Err(Halt::Back),
                        Some(Region::End) | None => return Ok(()),
                    };
                    let t = match (&mut *promote, &named) {
                        (None, _) => Some(t),
                        (Some(step), None) => step.on(cx, t)?,
                        (Some(_), Some(named)) if named.len() == t.columns.len() => Some(Rc::new(Table {
                            columns: named.clone(),
                            ..lib::table::with_rows(&t, t.rows.clone())
                        })),
                        (Some(_), Some(_)) => return Err(Halt::Back),
                    };
                    // (an error in the names: what follows is not read)
                    let Some(t) = t else { return Ok(()) };
                    if promote.is_some() && named.is_none() {
                        named = Some(t.columns.clone());
                    }
                    out(cx, t)?;
                }
            }
            Node::Parquet {
                stage, file, keep, ..
            } => {
                let read = cx.at(*stage, |i| lib::parquet::Columnar::of(i, file, Some(PIECE_ROWS)))?;
                let Some(read) = read else { return Ok(()) };
                let mut read = read.ok_or(Halt::Back)?;
                if let Some(keep) = keep {
                    read.select(keep);
                }
                while let Some(got) = cx.at(*stage, |i| read.read(i, PIECE_ROWS, false))? {
                    match got.ok_or(Halt::Back)? {
                        Some(v) => {
                            let t = table(v)?;
                            cx.interp.read_rows(t.rows.len());
                            out(cx, t)?;
                        }
                        None => break,
                    }
                }
                Ok(())
            }
            Node::Delta {
                stage,
                table,
                keep,
                files,
                ..
            } => {
                if !cx.runs(*stage) {
                    return Ok(());
                }
                // what stops the steps stops the read too, and is told in its place
                let mut halted = None;
                let failed = &mut cx.failed;
                let file = cx.file.clone();
                let read = table.pieces(cx.interp, keep.as_deref(), files.as_deref(), &mut |interp, v| {
                    let mut cx = Cx {
                        interp,
                        failed: failed.take(),
                        file: file.clone(),
                    };
                    let done = self::table(v).and_then(|t| {
                        cx.interp.read_rows(t.rows.len());
                        out(&mut cx, t)
                    });
                    *failed = cx.failed.take();
                    Ok(done.map_err(|h| halted = Some(h)).is_ok())
                });
                match (halted, read) {
                    (Some(h), _) => Err(h),
                    (None, read) => cx.at(*stage, |_| read).map(|_| ()),
                }
            }
            Node::Shared(of) => {
                Shared::made(of, cx)?;
                match &*of.borrow() {
                    Shared::Whole(Some(t)) => out(cx, Rc::clone(t)),
                    Shared::Whole(None) => Ok(()),
                    Shared::Shelf(shelf) => (0..shelf.blocks()).try_for_each(|b| {
                        let t = shelf.read(cx.interp, b)?;
                        out(cx, t)
                    }),
                    Shared::Of(_) | Shared::Busy => Err(Halt::Back),
                }
            }
            Node::Remote { stage, v, of } => {
                let Some(r) = remote::in_pieces(v) else {
                    let made = cx.at(*stage, |i| i.for_step(*of, |i| remote::force_value(i, v.clone())))?;
                    return match made {
                        Some(v) => out(cx, table(v)?),
                        None => Ok(()),
                    };
                };
                // what stops the steps stops the read too, and is told in its place
                let mut halted = None;
                let failed = &mut cx.failed;
                let file = cx.file.clone();
                let read = remote::pieces(cx.interp, &r, REMOTE_ROWS, &mut |interp, t| {
                    let mut cx = Cx {
                        interp,
                        failed: failed.take(),
                        file: file.clone(),
                    };
                    let done = out(&mut cx, t);
                    *failed = cx.failed.take();
                    done.or_else(|h| {
                        halted = Some(h);
                        crate::m::value::fatal(Error::LimitExceeded("the read was stopped".into()))
                    })
                });
                match (halted, read) {
                    (Some(h), _) => Err(h),
                    (None, read) => cx.at(*stage, |_| read).map(|_| ()),
                }
            }
            Node::Files { base, steps, first } => {
                let Some(t) = base.made(cx)? else { return Ok(()) };
                files(cx, &t, steps, first.take(), out)
            }
            Node::Step(step, of) => of.run(cx, &mut |cx, t| match step.on(cx, t)? {
                Some(t) => out(cx, t),
                None => Ok(()),
            }),
            Node::Whole(step, of) => large::whole(cx, step, of, out),
            Node::Group(step, of) => large::group(cx, step, of, out),
            Node::Distinct(step, of) => large::distinct(cx, step, of, out),
            Node::Combine { step, of } => {
                let mut heads = Vec::with_capacity(of.len());
                for node in of.iter_mut() {
                    match node.head(cx)? {
                        Some(t) => heads.push(part(&t, 0..0)),
                        // the first error found may not be the first of the query
                        None => return Err(Halt::Back),
                    }
                }
                for (k, node) in of.iter_mut().enumerate() {
                    node.run(cx, &mut |cx, t| {
                        let same = heads.get(k).is_some_and(|h| same_columns(&h.columns, &t.columns));
                        if !same {
                            return Err(Halt::Back);
                        }
                        let one = |(i, h): (usize, &Rc<Table>)| if i == k { &t } else { h }.clone();
                        let tables = heads.iter().enumerate().map(one).map(Value::Table);
                        let mut vals = vec![Value::list(tables.collect())];
                        vals.extend(step.args.iter().cloned());
                        match cx.call(step.stage, &step.f, vals)? {
                            Some(t) => out(cx, t),
                            None => Ok(()),
                        }
                    })?;
                }
                Ok(())
            }
            Node::Join(join) => large::join(join, cx, out),
        }
    }

    /// The rows of the node in one table, its columns `read` alone when each piece has them; `None` when a step
    /// raised. `stage`: that of the step they are for.
    fn hold(&mut self, cx: &mut Cx<'_>, stage: usize, read: Option<&[Rc<str>]>) -> Run<Option<Rc<Table>>> {
        if let Node::Base { .. } = self {
            return self.made(cx);
        }
        if let Node::Shared(of) = self {
            Shared::made(of, cx)?;
            if let Shared::Whole(t) = &*of.borrow() {
                return Ok(t.clone());
            }
        }
        let mut held = shelf::Held::default();
        self.run(cx, &mut |cx, t| {
            if !cx.runs(stage) {
                return Ok(());
            }
            let t = match read.and_then(|names| columns_named(&t, names)) {
                Some(places) => narrowed(&t, &places)?,
                None => t,
            };
            held.push(cx.interp, &t)
        })?;
        held.table()
    }

    /// A few of the node's first rows, for its columns; `None` when a step raises.
    fn head(&mut self, cx: &mut Cx<'_>) -> Run<Option<Rc<Table>>> {
        const FEW: usize = 3;
        match self {
            Node::Base { .. } => Ok(self.made(cx)?.map(|t| part(&t, 0..FEW))),
            Node::Csv { stage, file, promote } => {
                cx.interp.row_hint = Some(FEW);
                let t = cx.call(*stage, &file.csv, file.args.clone());
                cx.interp.row_hint = None;
                match (t?, promote) {
                    (Some(t), Some(step)) => step.whole(cx, t),
                    (t, _) => Ok(t),
                }
            }
            Node::Parquet { stage, f, file, .. } => {
                cx.interp.row_hint = Some(FEW);
                let t = cx.call(*stage, f, vec![file.clone()]);
                cx.interp.row_hint = None;
                t
            }
            Node::Delta { stage, f, args, .. } => {
                cx.interp.row_hint = Some(FEW);
                let t = cx.call(*stage, f, args.clone());
                cx.interp.row_hint = None;
                t
            }
            Node::Shared(of) => {
                if let Shared::Of(node) = &mut *of.borrow_mut() {
                    return node.head(cx);
                }
                match &*of.borrow() {
                    Shared::Whole(t) => Ok(t.as_ref().map(|t| part(t, 0..FEW))),
                    Shared::Shelf(shelf) => Ok(Some(part(&*shelf.read(cx.interp, 0)?, 0..FEW))),
                    Shared::Of(_) | Shared::Busy => Err(Halt::Back),
                }
            }
            // (asked of the source for its first rows alone, before the others)
            Node::Remote { .. } => Err(Halt::Back),
            Node::Files { base, steps, first } => {
                if first.is_none() {
                    let Some(t) = base.made(cx)? else { return Ok(None) };
                    if too_large(cx, &t, 0) {
                        let mut head = None;
                        let read = large_file(cx, steps, listed(&t, 0), &mut |_, t| {
                            head = Some(t);
                            Err(Halt::Enough)
                        });
                        return match read {
                            Ok(()) | Err(Halt::Enough) => Ok(head),
                            Err(e) => Err(e),
                        };
                    }
                    *first = through(cx, steps, part(&t, 0..1))?;
                }
                Ok(first.clone())
            }
            Node::Step(step, of)
            | Node::Whole(step, of)
            | Node::Group(step, of)
            | Node::Distinct(step, of) => match of.head(cx)? {
                Some(t) => step.whole(cx, t),
                None => Ok(None),
            },
            Node::Combine { step, of } => {
                let mut tables = Vec::with_capacity(of.len());
                for node in of {
                    let Some(t) = node.head(cx)? else { return Ok(None) };
                    tables.push(Value::Table(t));
                }
                let mut vals = vec![Value::list(tables)];
                vals.extend(step.args.iter().cloned());
                cx.call(step.stage, &step.f, vals)
            }
            Node::Join(j) => {
                let (Some(left), Some(right)) = (j.left.head(cx)?, j.right.head(cx)?) else {
                    return Ok(None);
                };
                let kind = j.by.kind;
                let made = cx.call(j.by.stage, &j.by.f, j.by.called(left, right, kind))?;
                match (made, &j.by.then) {
                    (Some(t), Some(then)) => then.whole(cx, t),
                    (made, _) => Ok(made),
                }
            }
        }
    }
}

/// `t` through the steps, each keeping nothing.
fn through(cx: &mut Cx<'_>, steps: &mut [Step], t: Rc<Table>) -> Run<Option<Rc<Table>>> {
    let mut t = t;
    for step in steps {
        match step.on(cx, t)? {
            Some(made) => t = made,
            None => return Ok(None),
        }
    }
    Ok(Some(t))
}

/// The steps between the one that reads a listed file and the one that expands its table that do not look into it.
const BESIDE: &[&str] = &[
    "Table.RemoveColumns",
    "Table.RenameColumns",
    "Table.ReorderColumns",
    "Table.SelectColumns",
];

/// Whether the row `row` of `t` lists a file the evaluator may not hold.
fn too_large(cx: &Cx<'_>, t: &Table, row: usize) -> bool {
    row < t.rows.len() && t.rows.row(row).iter().any(|v| too_large_file(cx.interp, v))
}

/// Whether `v` is a file the evaluator may not hold.
fn too_large_file(interp: &Interp, v: &Value) -> bool {
    let Value::Binary(b) = v.plain() else { return false };
    let meta = b.file_path().and_then(|p| p.metadata().ok());
    meta.is_some_and(|m| m.is_file() && m.len() > interp.limits.max_bytes as u64)
}

/// A few rows of what `node` gives; `None` when they are not had without the others, or raise.
fn head_of(interp: &mut Interp, mut node: Node) -> Option<Rc<Table>> {
    let mut cx = Cx {
        interp,
        failed: None,
        file: None,
    };
    let t = node.head(&mut cx).ok()?;
    t.filter(|_| cx.failed.is_none())
}

/// The one row of `t`, which lists such a file, through `steps`: the table its function gives is read in pieces, and
/// each goes through the steps after in its place. Whatever is not of that form, or raises, is the evaluator's, which
/// says how large the file is.
fn large_file(cx: &mut Cx<'_>, steps: &mut [Step], t: Rc<Table>, out: Out<'_>) -> Run<()> {
    let of = |s: &Step, name: &str, column: &str| {
        s.name == name && matches!(s.args.first(), Some(Value::Text(c)) if **c == *column)
    };
    let expand = steps.iter().position(|s| s.name == "Table.ExpandTableColumn");
    let (Some(expand), None) = (expand, &cx.failed) else {
        return Err(Halt::Back);
    };
    let Some(Value::Text(column)) = steps.get(expand).and_then(|s| s.args.first()).cloned() else {
        return Err(Halt::Back);
    };
    let (before, _) = steps.split_at(expand);
    let reads = before.iter().rposition(|s| of(s, "Table.AddColumn", &column));
    let reads = reads.ok_or(Halt::Back)?;
    let between = before.iter().skip(reads.saturating_add(1));
    if !between.map(|s| s.name).all(|n| BESIDE.contains(&n)) {
        return Err(Halt::Back);
    }
    let (before, rest) = steps.split_at_mut(reads);
    let Some((read, after)) = rest.split_first_mut() else {
        return Err(Halt::Back);
    };
    let t = through(cx, before, t)?
        .filter(|t| t.rows.len() == 1)
        .ok_or(Halt::Back)?;
    let f = read.args.get(1).cloned().unwrap_or(Value::Null);
    let row = super::row_record(&t, &t.rows.row(0));
    let (mut node, planner) = plan::of_call(cx.interp, &f, vec![row]).ok_or(Halt::Back)?;
    prune(&mut node, cx.interp);
    node.run(cx, &mut |cx, piece| {
        let parameter = Param {
            name: Rc::from("_"),
            optional: false,
            ty: None,
        };
        let given = Func::Closure {
            params: Rc::new(vec![parameter]),
            body: Rc::new(Expr::Const(Value::Table(piece))),
            env: None,
        };
        let mut vals = vec![Value::Table(Rc::clone(&t))];
        vals.extend(read.args.iter().cloned());
        if let Some(f) = vals.get_mut(2) {
            *f = Value::Function(Rc::new(given));
        }
        let Some(made) = cx.call(read.stage, &read.f, vals)? else {
            return Err(Halt::Back);
        };
        let made = through(cx, after, made)?.ok_or(Halt::Back)?;
        cx.interp.read_rows(made.rows.len());
        out(cx, made)
    })?;
    // (a function of the steps may have read a binding of the tree too)
    match cx.failed.is_some() || read_apart(&planner.slots) {
        true => Err(Halt::Back),
        false => Ok(()),
    }
}

/// Whether one of the bindings of a tree was evaluated apart from it: it is read twice.
fn read_apart(slots: &[(Rc<Frame>, usize)]) -> bool {
    slots.iter().any(|(f, i)| {
        let slot = f.slots.get(*i).and_then(|s| s.try_borrow().ok());
        !matches!(slot.as_deref(), Some(Slot::Pending(_)))
    })
}

/// The files the table `t` lists, one a row, each through `steps`, in its order; several are read at a time.
fn files(
    cx: &mut Cx<'_>,
    t: &Rc<Table>,
    steps: &mut [Step],
    first: Option<Rc<Table>>,
    out: Out<'_>,
) -> Run<()> {
    let names = t.index("Name").or_else(|| t.index("Source.Name"));
    let name = |row: usize| match names.map(|c| t.rows.value(row, c)) {
        Some(Value::Text(n)) => Some(n),
        _ => None,
    };
    let n = t.rows.len();
    if n > MAX_FILES {
        return match through(cx, steps, Rc::clone(t))? {
            Some(t) => out(cx, t),
            None => Ok(()),
        };
    }
    // the first one here: it gives the columns, and evaluates what the functions name
    cx.file = name(0);
    let mut columns = None;
    if too_large(cx, t, 0) {
        large_file(cx, steps, listed(t, 0), &mut |cx, t| {
            columns.get_or_insert_with(|| part(&t, 0..0));
            out(cx, t)
        })?;
    } else {
        let first = match first {
            Some(t) => Some(t),
            None if n > 0 => through(cx, steps, listed(t, 0))?,
            None => through(cx, steps, part(t, 0..0))?,
        };
        columns = first.as_ref().map(|t| part(t, 0..0));
        if let Some(t) = first {
            cx.interp.read_rows(t.rows.len());
            out(cx, t)?;
        }
    }
    let mut one = |cx: &mut Cx<'_>, row: usize, made: Option<Rc<Table>>, steps: &mut [Step]| {
        cx.file = name(row);
        if cx.failed.is_none() && too_large(cx, t, row) {
            return large_file(cx, steps, listed(t, row), out);
        }
        // what a thread could not read, or another kind of table, is read here
        let same = |m: &Rc<Table>| {
            columns
                .as_ref()
                .is_some_and(|c| same_columns(&c.columns, &m.columns))
        };
        let made = match made.filter(same) {
            Some(t) if cx.failed.is_none() => Some(t),
            _ => through(cx, steps, listed(t, row))?,
        };
        match made {
            Some(t) => {
                cx.interp.read_rows(t.rows.len());
                out(cx, t)
            }
            None => Ok(()),
        }
    };
    let errand = match cx.failed {
        None if n > 2 => {
            let calls = steps.iter().map(|s| (&s.f, s.args.as_slice()));
            Errand::of(cx.interp, t, 1, calls)
        }
        _ => None,
    };
    let done = match errand {
        Some(errand) => errand.run(|at, made| one(cx, at + 1, made, steps)),
        None => (1..n).try_for_each(|row| one(cx, row, None, steps)),
    };
    cx.file = None;
    done
}

impl Interp {
    /// Whether the privacy firewall might refuse what the evaluator reads, in its order, where the pieces read it.
    fn is_split(&self) -> bool {
        self.firewall.as_ref().is_some_and(|f| !f.agreed())
    }

    /// `f`, done for the step `n` of the privacy firewall ([`crate::m::firewall::Firewall::enter_apart`]).
    fn for_step<T>(&mut self, n: Option<usize>, f: impl FnOnce(&mut Self) -> T) -> T {
        let n = n.filter(|n| self.firewall.as_mut().is_some_and(|fw| fw.resume(*n)));
        let out = f(self);
        if let (Some(n), Some(fw)) = (n, self.firewall.as_mut()) {
            fw.pause(n);
        }
        out
    }

    /// `f`, steps being read in pieces by it: what the privacy firewall refuses meanwhile is the evaluator's to refuse,
    /// which starts again from where the firewall was when `f` gives nothing.
    fn tried<T>(&mut self, f: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        let before = self.firewall.as_mut().map(|fw| fw.try_apart());
        let out = f(self);
        if let (Some(before), Some(fw)) = (before, self.firewall.as_mut()) {
            fw.tried(before, out.is_some());
        }
        out
    }
}

/// Runs the tree, its rows given to `out`.
fn run(
    (mut node, planner): (Node, Planner),
    interp: &mut Interp,
    out: &mut dyn FnMut(&mut Interp, Rc<Table>) -> Run<()>,
) -> Run<()> {
    prune(&mut node, interp);
    for (frame, i) in &planner.slots {
        interp.note_step(frame, *i);
    }
    if interp.firewall.is_some() && (node.foresee(interp).is_err() || interp.is_split()) {
        return Err(Halt::Back);
    }
    if node.joins() {
        interp.indexed = Some(std::cell::RefCell::default());
    }
    let mut cx = Cx {
        interp,
        failed: None,
        file: None,
    };
    let done = node.run(&mut cx, &mut |cx, t| {
        if (cx.interp.describes && planner.asks_metadata)
            || cx.interp.is_split()
            || read_apart(&planner.slots)
        {
            return Err(Halt::Back);
        }
        match cx.failed {
            None => {
                // (a file read by a thread before the evaluation was stopped)
                let stop = cx.interp.check_stop();
                stop.map_err(|e| match e {
                    Flow::Fatal(e) => Halt::Fail(e),
                    Flow::Err(_) => Halt::Back,
                })?;
                out(cx.interp, t)
            }
            Some(_) => Ok(()),
        }
    });
    let failed = cx.failed.take();
    interp.indexed = None;
    done?;
    if (interp.describes && planner.asks_metadata) || interp.is_split() || read_apart(&planner.slots) {
        return Err(Halt::Back);
    }
    match failed {
        None => Ok(()),
        Some((_, halt)) => Err(halt),
    }
}

/// What [`of_connector`] made of a query.
pub(in crate::m) enum Connected {
    /// The table a connector gives, every step taken by its source, or what the query is when it has no other steps:
    /// not read.
    Value(Value),
    /// The rows were given piece after piece.
    Given(Result<(), Error>),
}

/// The rows of `main`, a query of a connector, handed to `out` piece after piece as the source gives them; `None` when
/// the evaluator is to evaluate it: no request was sent, or the pieces given before are void.
pub(in crate::m) fn of_connector(
    main: &Expr,
    interp: &mut Interp,
    out: &mut dyn FnMut(&mut Interp, Rc<Table>) -> Run<()>,
) -> Option<Connected> {
    interp.tried(|interp| connected(main, interp, out))
}

fn connected(
    main: &Expr,
    interp: &mut Interp,
    out: &mut dyn FnMut(&mut Interp, Rc<Table>) -> Run<()>,
) -> Option<Connected> {
    let (node, planner) = plan::of_connector(main, interp)?;
    match node {
        Node::Remote { v, .. } => Some(Connected::Value(v)),
        // (evaluated here: what it navigated to was not forgotten)
        Node::Base { e, env, .. } => match interp.eval(&e, &env) {
            Ok(v) => Some(Connected::Value(v)),
            Err(Flow::Fatal(e)) => Some(Connected::Given(Err(e))),
            Err(Flow::Err(_)) => None,
        },
        node => ended(run((node, planner), interp, out)).map(Connected::Given),
    }
}

/// Hands the rows of `main` to `out` piece after piece; `None` when the evaluator is to evaluate it: the pieces
/// given before are void.
pub(in crate::m) fn stream(
    main: &Expr,
    interp: &mut Interp,
    out: &mut dyn FnMut(&mut Interp, Rc<Table>) -> Run<()>,
) -> Option<Result<(), Error>> {
    interp.tried(|interp| {
        let planned = plan(main, &None, interp, MIN_BYTES, NARROW_BYTES)?;
        ended(run(planned, interp, out))
    })
}

/// Whether `main` is read in pieces when files are large from `min` bytes on.
#[cfg(test)]
pub(in crate::m) fn worth_it(main: &Expr, interp: &mut Interp, min: u64) -> bool {
    plan(main, &None, interp, min, NARROW_BYTES).is_some()
}

/// What a run gives its caller; `None`: the evaluator is to evaluate the query.
fn ended(done: Run<()>) -> Option<Result<(), Error>> {
    match done {
        Ok(()) | Err(Halt::Enough) => Some(Ok(())),
        Err(Halt::Back) => None,
        Err(Halt::Fail(e)) => Some(Err(e)),
        Err(Halt::Raised(e, file)) => {
            let mut message = e.told();
            if let Some(file) = file.filter(|_| e.file.is_none()) {
                message.push_str(&format!(" (file: {file})"));
            }
            let reason = e.reason.clone();
            Some(Err(Error::Evaluation { reason, message }))
        }
    }
}

impl Interp {
    /// The first `n` rows of the table `e`, or of that table sorted by `sorted`, and whether they are all of them,
    /// when `e` is a query of files worth reading in pieces; `None`: the evaluator reads them, or says what is wrong.
    pub(super) fn first_in_pieces(
        &mut self,
        e: &Expr,
        env: &Env,
        n: usize,
        sorted: Option<&Value>,
    ) -> Res<Option<(Value, bool)>> {
        self.tried(|i| i.first_of(e, env, n, sorted).transpose())
            .transpose()
    }

    fn first_of(
        &mut self,
        e: &Expr,
        env: &Env,
        n: usize,
        sorted: Option<&Value>,
    ) -> Res<Option<(Value, bool)>> {
        // (tables small enough to be kept for the next steps are read whole)
        let min = self.kept_bytes().map_or(MIN_BYTES, |b| b.max(MIN_BYTES));
        if self.row_hint.is_some() {
            return Ok(None);
        }
        let Some(planned) = plan(e, env, self, min, min) else {
            return Ok(None);
        };
        let buffered = planned.1.buffered;
        let counted = self.counted();
        let mut best: Option<Rc<Table>> = None;
        let mut rows = 0usize;
        let done = run(planned, self, &mut |interp, t| {
            rows = rows.saturating_add(t.rows.len());
            let of = |interp: &mut Interp, t: &Table| match sorted {
                None => Ok(Rc::new(lib::table::with_rows(t, t.rows.range(0..n)))),
                Some(by) => match lib::table::top_rows(interp, t, by, n) {
                    Ok(Some(v)) => table(v),
                    Err(Flow::Fatal(e)) => Err(Halt::Fail(e)),
                    // the evaluator sorts by a comparer, or raises
                    _ => Err(Halt::Back),
                },
            };
            let next = of(interp, &t)?;
            let all = match &best {
                // (rows whose order is known already: the first of equal ones stay first)
                Some(best) => {
                    if !same_columns(&best.columns, &next.columns) {
                        return Err(Halt::Back);
                    }
                    let width = next.columns.len();
                    let both = stack(vec![best.rows.clone(), next.rows.clone()], width).ok_or(Halt::Back)?;
                    of(interp, &lib::table::with_rows(best, both))?
                }
                None => next,
            };
            let width = all.columns.len();
            let held = own(&all.rows, width).ok_or(Halt::Back)?;
            best = Some(Rc::new(lib::table::with_rows(&all, held)));
            match sorted {
                None if rows > n && !buffered => Err(Halt::Enough),
                _ => Ok(()),
            }
        });
        match done {
            Ok(()) | Err(Halt::Enough) => Ok(best.map(|t| (Value::Table(t), rows <= n))),
            Err(Halt::Back | Halt::Raised(..)) => {
                self.set_counted(counted);
                Ok(None)
            }
            Err(Halt::Fail(e)) => Err(Flow::Fatal(e)),
        }
    }
}
