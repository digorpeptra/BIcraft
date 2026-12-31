//! A query evaluated on the rows of its files a piece at a time, none of its tables held whole (G1074;
//! docs/formats/data-sources.md, *Tables read in pieces*).
//!
//! Role: evaluate m-expression (streaming)
//!
//! A query of large files is a tree of steps ([`Node`]): the files at its leaves are read in regions, row groups
//! or one after the other (*Combine files*, `Table.Combine`), and each piece goes through the steps above it, which
//! are the evaluator's own functions called on the piece. Most give each row what they would give it in the whole
//! table. The others hold what their answer is made of: a group its totals, a removal of duplicates the keys met, a
//! merge its smaller table, a sort the rows it sorts.
//!
//! What is read is what the evaluator reads, once: a step that another names twice is evaluated whole, as it
//! would be. The error raised is the evaluator's: it makes a whole step before the next, so the first error is the
//! one of the innermost step, whatever row it is at. Each step has its number in that order; after an error the
//! rows still go through the steps before it, in case one of them raises its own. Whatever is not as expected gives
//! the query back ([`Halt::Back`]) to the evaluator, which starts again.

mod plan;

use std::rc::Rc;

use super::carried::Errand;
use super::stream::{Base as CsvFile, Region, Regions};
use super::{Env, Frame, Interp, Slot, lib};
use crate::Error;
use crate::m::ast::Expr;
use crate::m::cols::{NONE, Rows, own, stack};
use crate::m::value::{Bin, Column, Flow, MError, Res, Table, Value};
use plan::{Planner, plan, prune};

/// Bytes of a CSV file read at a time (tiny in tests, so small files have many pieces).
const REGION: usize = if cfg!(test) { 401 } else { 16 << 20 };
/// Rows of a Parquet file read at a time, or the row group that holds them.
const PIECE_ROWS: usize = if cfg!(test) { 30 } else { 1 << 20 };
/// Files smaller than this together are read as fast by the evaluator, which holds them.
const MIN_BYTES: u64 = if cfg!(test) { 1 } else { 32 << 20 };
/// Most rows of a table read a row at a time, as files.
const MAX_FILES: usize = 20_000;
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
    /// Anything else: evaluated whole.
    Base {
        stage: usize,
        e: Expr,
        env: Env,
        made: Option<Rc<Table>>,
    },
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
    failed: Option<(usize, Rc<MError>, Option<Rc<str>>)>,
    /// The file being read, of several.
    file: Option<Rc<str>>,
}

impl Cx<'_> {
    /// Whether the step `stage` still matters: an error before it is the query's.
    fn runs(&self, stage: usize) -> bool {
        self.failed.as_ref().is_none_or(|(at, ..)| stage < *at)
    }

    /// `f` as the step `stage`; `None` when it raises, or one before it did.
    fn at<T>(&mut self, stage: usize, f: impl FnOnce(&mut Interp) -> Res<T>) -> Run<Option<T>> {
        if !self.runs(stage) {
            return Ok(None);
        }
        match self.interp.check_stop().and_then(|()| f(self.interp)) {
            Ok(v) => Ok(Some(v)),
            Err(Flow::Err(e)) => {
                self.failed = Some((stage, e, self.file.clone()));
                Ok(None)
            }
            // a source refused beside another is refused by the evaluator, which names its step
            Err(Flow::Fatal(_)) if self.interp.is_split() => Err(Halt::Back),
            Err(Flow::Fatal(e)) => Err(Halt::Fail(e)),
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

fn table(v: Value) -> Run<Rc<Table>> {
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

/// Rows held until the last piece.
#[derive(Default)]
struct Held {
    columns: Option<Rc<Table>>,
    parts: Vec<Rows>,
    bytes: usize,
}

impl Held {
    fn push(&mut self, interp: &Interp, t: &Rc<Table>) -> Run<()> {
        let first = self.columns.get_or_insert_with(|| part(t, 0..0));
        if !same_columns(&first.columns, &t.columns) {
            return Err(Halt::Back);
        }
        if t.rows.is_empty() {
            return Ok(());
        }
        let rows = own(&t.rows, t.columns.len()).ok_or(Halt::Back)?;
        self.bytes = self.bytes.saturating_add(rows.held_bytes());
        interp.check_room(self.bytes / 4).map_err(|e| match e {
            Flow::Fatal(e) => Halt::Fail(e),
            Flow::Err(_) => Halt::Back,
        })?;
        self.parts.push(rows);
        Ok(())
    }

    /// The table of the rows held; `None` when no piece came: a step before failed.
    fn table(self) -> Run<Option<Rc<Table>>> {
        let Some(t) = self.columns else { return Ok(None) };
        let mut parts = self.parts;
        let rows = match parts.len() {
            0 => t.rows.clone(),
            1 => parts.pop().unwrap_or_default(),
            _ => stack(parts, t.columns.len()).ok_or(Halt::Back)?,
        };
        Ok(Some(Rc::new(lib::table::with_rows(&t, rows))))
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
            Node::Step(_, of) | Node::Whole(_, of) => of.size(),
            Node::Combine { of, .. } => of.iter().map(Node::size).sum(),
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
            Node::Csv { .. } | Node::Parquet { .. } | Node::Base { .. } => false,
        }
    }

    /// The value of a base.
    fn made(&mut self, cx: &mut Cx<'_>) -> Run<Option<Rc<Table>>> {
        let Node::Base { stage, e, env, made } = self else {
            return Err(Halt::Back);
        };
        if made.is_none() {
            *made = match cx.at(*stage, |i| i.eval(e, env))? {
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
                        Some(Region::Table(v)) => table(v)?,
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
                        Some(v) => out(cx, table(v)?)?,
                        None => break,
                    }
                }
                Ok(())
            }
            Node::Files { base, steps, first } => {
                let Some(t) = base.made(cx)? else { return Ok(()) };
                files(cx, &t, steps, first.take(), out)
            }
            Node::Step(step, of) => of.run(cx, &mut |cx, t| match step.on(cx, t)? {
                Some(t) => out(cx, t),
                None => Ok(()),
            }),
            Node::Whole(step, of) => {
                let Some(t) = of.hold(cx, step.stage, None)? else {
                    return Ok(());
                };
                match step.whole(cx, t)? {
                    Some(t) => out(cx, t),
                    None => Ok(()),
                }
            }
            Node::Group(step, of) => {
                let Some(t) = group(cx, step, of)? else {
                    return Ok(());
                };
                out(cx, t)
            }
            Node::Distinct(step, of) => {
                let mut firsts = None;
                let mut held = Held::default();
                of.run(cx, &mut |cx, t| {
                    if !cx.runs(step.stage) {
                        return Ok(());
                    }
                    if firsts.is_none() {
                        let on = lib::table::distinct_on(&t, step.args.first().unwrap_or(&Value::Null));
                        firsts = Some(on.map(lib::totals::Firsts::of));
                    }
                    match &mut firsts {
                        Some(Some(firsts)) => match cx.at(step.stage, |i| firsts.of_piece(i, &t))? {
                            Some(Some(rows)) => out(cx, Rc::new(lib::table::sub_table(&t, &rows))),
                            Some(None) => Err(Halt::Back),
                            None => Ok(()),
                        },
                        _ => held.push(cx.interp, &t),
                    }
                })?;
                match held.table()? {
                    Some(t) => match step.whole(cx, t)? {
                        Some(t) => out(cx, t),
                        None => Ok(()),
                    },
                    None => Ok(()),
                }
            }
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
            Node::Join(join) => join.run(cx, out),
        }
    }

    /// The rows of the node in one table, its columns `read` alone when each piece has them; `None` when a step
    /// raised. `stage`: that of the step they are for.
    fn hold(&mut self, cx: &mut Cx<'_>, stage: usize, read: Option<&[Rc<str>]>) -> Run<Option<Rc<Table>>> {
        if let Node::Base { .. } = self {
            return self.made(cx);
        }
        let mut held = Held::default();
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
            Node::Files { base, steps, first } => {
                if first.is_none() {
                    let Some(t) = base.made(cx)? else { return Ok(None) };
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
                cx.call(j.by.stage, &j.by.f, j.by.called(left, right, kind))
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
    let first = match first {
        Some(t) => Some(t),
        None if n > 0 => through(cx, steps, listed(t, 0))?,
        None => through(cx, steps, part(t, 0..0))?,
    };
    let columns = first.as_ref().map(|t| part(t, 0..0));
    if let Some(t) = first {
        out(cx, t)?;
    }
    let mut one = |cx: &mut Cx<'_>, row: usize, made: Option<Rc<Table>>, steps: &mut [Step]| {
        cx.file = name(row);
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
            Some(t) => out(cx, t),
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

/// `Table.Group`: totals kept a group, or the rows' columns it reads when they do not do.
fn group(cx: &mut Cx<'_>, step: &Step, of: &mut Node) -> Run<Option<Rc<Table>>> {
    if let Node::Base { .. } = of {
        return match of.made(cx)? {
            Some(t) => step.whole(cx, t),
            None => Ok(None),
        };
    }
    let mut called = vec![Value::Null];
    called.extend(step.args.iter().cloned());
    let mut totals = None;
    let mut read = None;
    let mut held = Held::default();
    of.run(cx, &mut |cx, t| {
        if !cx.runs(step.stage) {
            return Ok(());
        }
        if totals.is_none() {
            let made = lib::totals::Totals::of(cx.interp, &t, &called);
            if made.is_none() {
                read = lib::totals::columns_read(cx.interp, &t, &called);
            }
            totals = Some(made);
        }
        match &mut totals {
            Some(Some(totals)) => match cx.at(step.stage, |i| totals.add(i, &t))? {
                Some(false) => Err(Halt::Back),
                _ => Ok(()),
            },
            _ => match &read {
                Some(places) => held.push(cx.interp, &narrowed(&t, places)?),
                None => held.push(cx.interp, &t),
            },
        }
    })?;
    if let Some(Some(totals)) = totals {
        return match cx.at(step.stage, |i| totals.finish(i))? {
            Some(v) => table(v).map(Some),
            None => Ok(None),
        };
    }
    match held.table()? {
        Some(t) => step.whole(cx, t),
        None => Ok(None),
    }
}

impl Join {
    fn run(&mut self, cx: &mut Cx<'_>, out: Out<'_>) -> Run<()> {
        let by = &self.by;
        let mut read: Option<Vec<Rc<str>>> = self.read.clone();
        if let Some(read) = &mut read {
            read.extend(lib::names(by.keys(true)).unwrap_or_default());
        }
        // the first table is held when it is much the smaller, with the rows of the other it matches
        let small = match (self.left.size(), self.right.size()) {
            (Some(l), Some(r)) => r >= MIN_BYTES && l.saturating_mul(MUCH_LARGER) <= r,
            _ => false,
        };
        if small && matches!(by.kind, 0 | 1 | 4 | 6) {
            return self.run_small(cx, read.as_deref(), out);
        }
        let right = self.right.hold(cx, by.stage, read.as_deref())?;
        // rows of the right table alone come after the others
        let after = matches!(by.kind, 2 | 3 | 5 | 7);
        if after && !by.nested {
            let left = self.left.hold(cx, by.stage, None)?;
            let (Some(left), Some(right)) = (left, right) else {
                return Ok(());
            };
            return match cx.call(by.stage, &by.f, by.called(left, right, by.kind))? {
                Some(t) => out(cx, t),
                None => Ok(()),
            };
        }
        let mut seen: Vec<bool> = Vec::new();
        let mut empty = None;
        self.left.run(cx, &mut |cx, t| {
            let Some(right) = right.as_ref().filter(|_| cx.runs(by.stage)) else {
                return Ok(());
            };
            if after && empty.is_none() {
                empty = Some(part(&t, 0..0));
            }
            // what the kind keeps of the left rows
            let kind = match by.kind {
                2 | 5 | 7 => 0,
                3 => 1,
                kind => kind,
            };
            let Some(made) = cx.call(by.stage, &by.f, by.called(t, Rc::clone(right), kind))? else {
                return Ok(());
            };
            if after {
                let cols = made.rows.cols(made.columns.len());
                let hits = cols.and_then(|c| c.last()?.nested()).ok_or(Halt::Back)?;
                for &g in hits.group.iter().filter(|g| **g != NONE) {
                    let g = g as usize;
                    if seen.len() <= g {
                        seen.resize(g.saturating_add(1), false);
                    }
                    if let Some(s) = seen.get_mut(g) {
                        *s = true;
                    }
                }
                if matches!(by.kind, 5 | 7) {
                    // none of these rows is given, but the columns are
                    return out(cx, part(&made, 0..0));
                }
            }
            out(cx, made)
        })?;
        let (Some(empty), Some(right)) = (empty, right) else {
            return Ok(());
        };
        // every right row by key, then those whose key a left row had, or none
        let Some(all) = cx.call(by.stage, &by.f, by.called(empty, right, 3))? else {
            return Ok(());
        };
        let had = |g: &usize| seen.get(*g).copied().unwrap_or(false) == (by.kind == 7);
        let rows: Vec<usize> = (0..all.rows.len()).filter(had).collect();
        out(cx, Rc::new(lib::table::sub_table(&all, &rows)))
    }

    /// The merge of a small table with a large one: of the large one, the rows some row of the small one
    /// matches are held.
    fn run_small(&mut self, cx: &mut Cx<'_>, read: Option<&[Rc<str>]>, out: Out<'_>) -> Run<()> {
        let by = &self.by;
        let left = self.left.hold(cx, by.stage, None)?;
        let mut held = Held::default();
        self.right.run(cx, &mut |cx, t| {
            let Some(left) = left.as_ref().filter(|_| cx.runs(by.stage)) else {
                return Ok(());
            };
            let keys = (
                lib::table::key_cols(left, by.keys(false)),
                lib::table::key_cols(&t, by.keys(true)),
            );
            let (Ok(lk), Ok(rk)) = keys else {
                return Err(Halt::Back);
            };
            if lk.len() != rk.len() {
                return Err(Halt::Back);
            }
            let rows = lib::columns::rows_matched(cx.interp, &t, &rk, left, &lk).ok_or(Halt::Back)?;
            let rows: Vec<usize> = rows.into_iter().map(|r| r as usize).collect();
            let t = Rc::new(lib::table::sub_table(&t, &rows));
            match read.and_then(|names| columns_named(&t, names)) {
                Some(places) => held.push(cx.interp, &narrowed(&t, &places)?),
                None => held.push(cx.interp, &t),
            }
        })?;
        let (Some(left), Some(right)) = (left, held.table()?) else {
            return Ok(());
        };
        match cx.call(by.stage, &by.f, by.called(left, right, by.kind))? {
            Some(t) => out(cx, t),
            None => Ok(()),
        }
    }
}

impl Interp {
    /// Whether the privacy firewall has more to say of the files read than that they are one source's.
    fn is_split(&self) -> bool {
        self.firewall.as_ref().is_some_and(|f| !f.one_place())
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
    if node.joins() {
        interp.indexed = Some(std::cell::RefCell::default());
    }
    // a binding of the tree that a function evaluated whole after all is read twice
    let twice = |slots: &[(Rc<Frame>, usize)]| {
        slots.iter().any(|(f, i)| {
            let slot = f.slots.get(*i).and_then(|s| s.try_borrow().ok());
            !matches!(slot.as_deref(), Some(Slot::Pending(_)))
        })
    };
    let mut cx = Cx {
        interp,
        failed: None,
        file: None,
    };
    let done = node.run(&mut cx, &mut |cx, t| {
        if cx.interp.describes || cx.interp.is_split() || twice(&planner.slots) {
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
    if interp.describes || interp.is_split() || twice(&planner.slots) {
        return Err(Halt::Back);
    }
    match failed {
        None => Ok(()),
        Some((_, e, file)) => Err(Halt::Raised(e, file)),
    }
}

/// Hands the rows of `main` to `out` piece after piece; `None` when the evaluator is to evaluate it: the pieces
/// given before are void.
pub(in crate::m) fn stream(
    main: &Expr,
    interp: &mut Interp,
    out: &mut dyn FnMut(&mut Interp, Rc<Table>) -> Run<()>,
) -> Option<Result<(), Error>> {
    let planned = plan(main, &None, interp, MIN_BYTES)?;
    match run(planned, interp, out) {
        Ok(()) | Err(Halt::Enough) => Some(Ok(())),
        Err(Halt::Back) => None,
        Err(Halt::Fail(e)) => Some(Err(e)),
        Err(Halt::Raised(e, file)) => {
            let mut message = e.told();
            if let Some(file) = file {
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
        // (tables small enough to be kept for the next steps are read whole)
        let min = self.kept_bytes().map_or(MIN_BYTES, |b| b.max(MIN_BYTES));
        if self.row_hint.is_some() {
            return Ok(None);
        }
        let Some(planned) = plan(e, env, self, min) else {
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
