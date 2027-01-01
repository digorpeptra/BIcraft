//! The usual aggregations of `Table.Group` over the cells of each group (G248;
//! docs/formats/data-sources.md, *Steps by blocks*).
//!
//! Role: evaluate table aggregation (fast-path)
//!
//! `each List.Sum([Amount])` and the few others of [`Agg`] are read off the group's rows by the
//! workers. Any other function that reads only the group is called by the workers on the group's
//! table ([`Carried`]). The others, and a group whose rows give anything but a plain result (a text
//! to add, an error value), are the evaluator's, called on the group's table. All go group by group
//! in its order, the steps it counts counted.

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use super::columns::{Dict, Groups, Seed, compare, hash, on_pool, same_key};
use super::table::make_rows;
use crate::m::ast::Expr;
use crate::m::cols::{Cells, Col, Flat, Joined, Rows, View, gather, ready, tag};
use crate::m::eval::blocks::{BLOCK, CARRIED_BLOCK, CARRIED_MIN, fields_read, library};
use crate::m::eval::carried::{Carried, Got, Plain, Simple};
use crate::m::eval::{Env, Interp};
use crate::m::value::{Column, Func, Res, Table, Value};

/// An aggregation run on the cells, and the column it reads.
#[derive(Debug, Clone, Copy)]
pub(super) enum Agg {
    /// `Table.RowCount`: the function itself, or `each Table.RowCount(_)` (`true`).
    Rows(bool),
    /// `each Table.RowCount(Table.Distinct(_))`: the editor's Count Distinct Rows, of every column.
    DistinctRows,
    /// `each List.Count([c])`, whatever the column.
    Count,
    NonNull(usize),
    /// `each List.Count(List.Distinct([c]))`.
    Distinct(usize),
    Sum(usize),
    Average(usize),
    Min(usize),
    Max(usize),
}

/// What a worker makes of a group.
#[derive(Debug, Clone)]
enum Made {
    Null,
    Number(f64),
    /// The value of this row of the column.
    Row(u32),
    /// What a function called on the group's table gives, and its steps.
    Called(Box<(Plain, u64)>),
    /// Left to the evaluator.
    Slow,
}

impl Made {
    /// The value, `cells` being the column; `None`: left to the evaluator.
    fn value(self, cells: &Cells) -> Option<Value> {
        match self {
            Made::Null => Some(Value::Null),
            Made::Number(x) => Some(Value::num(x)),
            Made::Row(r) => Some(cells.value(r as usize)),
            Made::Called(..) | Made::Slow => None,
        }
    }
}

/// What a worker makes of a list of a column's values, and the steps of calling the aggregation.
#[derive(Debug, Clone)]
pub(super) struct Aggregated(Made, u64);

impl Aggregated {
    /// One the evaluator makes.
    pub fn left() -> Self {
        Self(Made::Slow, 0)
    }

    /// A null, without calling anything.
    pub fn null() -> Self {
        Self(Made::Null, 0)
    }

    /// The value of a row, without calling anything.
    pub fn row(row: u32) -> Self {
        Self(Made::Row(row), 0)
    }

    /// The value, `cells` being the column, and its steps; `None`: left to the evaluator.
    pub fn value(self, cells: &Cells) -> Option<(Value, u64)> {
        Some((self.0.value(cells)?, self.1))
    }
}

/// An aggregation the workers call on the table of each group.
struct Called<'a> {
    function: Carried,
    names: Vec<(&'a str, Simple)>,
    /// The columns it may read; the others are nulls in the table it is given.
    views: Vec<Option<&'a Arc<Flat>>>,
}

impl<'a> Called<'a> {
    /// `f` called on groups of rows of `t`, whose columns are `cols`, `cells` those held as cells; `None`:
    /// the evaluator calls it.
    fn of(interp: &Interp, f: &Value, t: &'a Table, cells: &'a [Option<Cow<'a, Cells>>]) -> Option<Self> {
        // a table's keys and types are not among what is carried
        if t.rows.len() < CARRIED_MIN || !t.keys.is_empty() || t.partition.is_some() || is_itself(f) {
            return None;
        }
        let names = t.columns.iter().map(|c| Some((&*c.name, Simple::of(&c.ty)?)));
        let used = fields_read(f, t);
        let views = cells.iter().enumerate().map(|(i, c)| {
            match (used.as_ref().is_none_or(|u| u.get(i) == Some(&true)), c) {
                (false, _) => Some(None),
                (true, Some(c)) => Some(Some(c.flat())),
                // the tables of a join stay with the evaluator
                (true, None) => None,
            }
        });
        Some(Self {
            names: names.collect::<Option<_>>()?,
            views: views.collect::<Option<_>>()?,
            function: Carried::of(interp, f).filter(|c| !c.pending)?,
        })
    }

    /// The function called on each group of `run`.
    fn run(&self, groups: &Groups, run: Range<usize>, stopped: &(dyn Fn() -> bool + Sync)) -> Vec<Made> {
        let mut own = self.function.own();
        let columns: Vec<Column> = self
            .names
            .iter()
            .map(|(name, ty)| Column {
                name: Rc::from(*name),
                ty: ty.make(),
            })
            .collect();
        let cols: Vec<Option<Rc<Col>>> = self
            .views
            .iter()
            .map(|v| v.map(|f| Rc::new(Col::Cells(Cells::new(Arc::clone(f), Vec::new())))))
            .collect();
        let one = |g: usize| {
            let rows = groups.rows(g);
            let odd = |v: &Arc<Flat>| rows.iter().any(|&r| v.view().tag(r as usize) == tag::ODD);
            if stopped() || self.views.iter().flatten().any(|v| odd(v)) {
                return Made::Slow;
            }
            let pick = Rc::new(rows.to_vec());
            let mut nulls = None;
            let cols = cols.iter().map(|c| match c {
                Some(c) => Rc::new(Col::Pick(Rc::clone(c), Rc::clone(&pick))),
                None => Rc::clone(nulls.get_or_insert_with(|| Rc::new(Col::Cells(Cells::nulls(rows.len()))))),
            });
            let table = Table {
                columns: columns.clone(),
                rows: Rows::of_cols(rows.len(), cols.collect()),
                keys: Vec::new(),
                partition: None,
                cube: None,
            };
            match own.call(vec![Value::table(table)]) {
                Ok((Got::Cell(c), steps)) => Made::Called(Box::new((Plain::Cell(c), steps))),
                Ok((Got::Other(v), steps)) => Made::Called(Box::new((v, steps))),
                Err(_) => Made::Slow,
            }
        };
        run.map(one).collect()
    }
}

/// Whether `f` gives the group's table itself (`each _`), which holds its rows without a copy.
pub(super) fn is_itself(f: &Value) -> bool {
    let Value::Function(f) = f else { return false };
    let Func::Closure { params, body, .. } = &**f else {
        return false;
    };
    matches!((params.as_slice(), &**body), ([p], Expr::Ident(n)) if *n == p.name)
}

/// The library function `e` calls with one argument, and the argument.
fn call<'e>(interp: &Interp, env: &Env, param: &str, e: &'e Expr) -> Option<(&'static str, &'e Expr)> {
    let Expr::Call(f, args) = e else { return None };
    let (Expr::Ident(name), [arg]) = (&**f, args.as_slice()) else {
        return None;
    };
    let b = library(interp, env, name).filter(|_| **name != *param)?;
    Some((b.name, arg))
}

impl Agg {
    /// The aggregation `f` is of the rows of `t`; `None`: one only the evaluator runs.
    pub fn of(interp: &Interp, f: &Value, t: &Table) -> Option<Self> {
        let Value::Function(f) = f else { return None };
        let (params, body, env) = match &**f {
            Func::Builtin(b) => return (b.name == "Table.RowCount").then_some(Agg::Rows(false)),
            Func::Closure { params, body, env } => (params, body, env),
            _ => return None,
        };
        let [p] = params.as_slice() else { return None };
        if p.ty.is_some() {
            return None;
        }
        let group = |e: &Expr| matches!(e, Expr::Ident(n) if *n == p.name);
        let (name, arg) = call(interp, env, &p.name, body)?;
        if name == "Table.RowCount" {
            return match call(interp, env, &p.name, arg) {
                Some(("Table.Distinct", of)) => group(of).then_some(Agg::DistinctRows),
                _ => group(arg).then_some(Agg::Rows(true)),
            };
        }
        let (distinct, arg) = match call(interp, env, &p.name, arg) {
            Some(("List.Distinct", of)) if name == "List.Count" => (true, of),
            Some(_) => return None,
            None => (false, arg),
        };
        let Expr::Field(of, field, _) = arg else {
            return None;
        };
        let c = t.index(field).filter(|_| group(of))?;
        Some(match name {
            "List.Count" if distinct => Agg::Distinct(c),
            "List.Count" => Agg::Count,
            "List.NonNullCount" => Agg::NonNull(c),
            "List.Sum" => Agg::Sum(c),
            "List.Average" => Agg::Average(c),
            "List.Min" => Agg::Min(c),
            "List.Max" => Agg::Max(c),
            _ => return None,
        })
    }

    /// The aggregation of a list the library function `f` is.
    pub fn of_list(f: &Value) -> Option<Self> {
        let Value::Function(f) = f else { return None };
        let Func::Builtin(b) = &**f else { return None };
        Some(match b.name {
            "List.Count" => Agg::Count,
            "List.NonNullCount" => Agg::NonNull(0),
            "List.Sum" => Agg::Sum(0),
            "List.Average" => Agg::Average(0),
            "List.Min" => Agg::Min(0),
            "List.Max" => Agg::Max(0),
            _ => return None,
        })
    }

    /// [`Self::of_list`] of the values `rows` of a column, as a worker makes it.
    pub fn of_rows(self, column: View<'_>, rows: &[u32], by: &Seed) -> Aggregated {
        let through = match self {
            Agg::Count | Agg::NonNull(_) => 0,
            _ => rows.len() as u64,
        };
        Aggregated(self.run(Some(column), rows, by), through.saturating_add(1))
    }

    /// The column whose cells are read.
    pub fn column(self) -> Option<usize> {
        match self {
            Agg::Rows(_) | Agg::Count | Agg::DistinctRows => None,
            Agg::NonNull(c)
            | Agg::Distinct(c)
            | Agg::Sum(c)
            | Agg::Average(c)
            | Agg::Min(c)
            | Agg::Max(c) => Some(c),
        }
    }

    /// The steps the evaluator counts for a group of `rows` rows: the aggregation, its call, those
    /// of the functions, their names and the field; the rows of the field, and those a function
    /// goes through.
    pub fn steps(self, rows: usize) -> u64 {
        let (fixed, times) = match self {
            Agg::Rows(false) => (2, 0),
            Agg::Rows(true) => (6, 0),
            Agg::DistinctRows => (9, 1),
            Agg::Count | Agg::NonNull(_) => (7, 1),
            Agg::Distinct(_) => (10, 2),
            Agg::Sum(_) | Agg::Average(_) | Agg::Min(_) | Agg::Max(_) => (7, 2),
        };
        (rows as u64).saturating_mul(times).saturating_add(fixed)
    }

    /// How many rows of `rows` differ in one of `columns`.
    fn distinct_rows(columns: &[Option<View<'_>>], rows: &[u32], by: &Seed) -> Made {
        // nested tables, or a value only the evaluator compares
        let odd =
            |v: &Option<View<'_>>| v.is_none_or(|v| rows.iter().any(|&r| v.tag(r as usize) == tag::ODD));
        if columns.iter().any(odd) {
            return Made::Slow;
        }
        let keys: Vec<View<'_>> = columns.iter().copied().flatten().collect();
        let mut seen = Dict::new(rows.len());
        for &r in rows {
            let row = r as usize;
            seen.number(hash(&keys, row, by), r, |first| {
                same_key(&keys, first, &keys, row)
            });
        }
        Made::Number(seen.len() as f64)
    }

    /// The aggregation of `rows` of its column.
    fn run(self, column: Option<View<'_>>, rows: &[u32], by: &Seed) -> Made {
        if let Agg::Rows(_) | Agg::Count = self {
            return Made::Number(rows.len() as f64);
        }
        let Some(v) = column else { return Made::Slow };
        if rows.iter().any(|&r| v.tag(r as usize) == tag::ODD) {
            return Made::Slow;
        }
        let there = rows.iter().filter(|&&r| v.tag(r as usize) != tag::NULL);
        match self {
            Agg::Sum(_) | Agg::Average(_) => {
                let number = |r: u32| v.cell(r as usize).and_then(|c| c.double());
                if !there.clone().all(|&r| number(r).is_some()) {
                    return Made::Slow;
                }
                let mut xs = there.filter_map(|&r| number(r));
                let Some(first) = xs.clone().next() else {
                    return Made::Null;
                };
                Made::Number(match self {
                    Agg::Sum(_) => xs.sum(),
                    // as `List.Average` adds them: how far each is from the first
                    _ => {
                        let mut n = 0u64;
                        let far: f64 = xs.by_ref().inspect(|_| n += 1).map(|x| x - first).sum();
                        first + far / n as f64
                    }
                })
            }
            Agg::Min(_) | Agg::Max(_) => {
                let max = matches!(self, Agg::Max(_));
                let best = there.copied().reduce(|best, r| {
                    let o = compare(v, r as usize, best as usize);
                    if if max { o.is_gt() } else { o.is_lt() } {
                        r
                    } else {
                        best
                    }
                });
                best.map_or(Made::Null, Made::Row)
            }
            Agg::NonNull(_) => Made::Number(there.count() as f64),
            Agg::DistinctRows => Made::Slow,
            _ => {
                let (key, mut seen) = ([v], Dict::new(rows.len()));
                for &r in rows {
                    let row = r as usize;
                    seen.number(hash(&key, row, by), r, |first| same_key(&key, first, &key, row));
                }
                Made::Number(seen.len() as f64)
            }
        }
    }
}

/// The groups in runs of about `size` rows.
pub(super) fn runs(groups: &Groups, size: usize) -> Vec<Range<usize>> {
    let (mut out, mut from, mut rows) = (Vec::new(), 0, 0usize);
    for g in 0..groups.len() {
        rows = rows.saturating_add(groups.rows(g).len());
        if rows >= size {
            out.push(from..g + 1);
            (from, rows) = (g + 1, 0);
        }
    }
    if from < groups.len() {
        out.push(from..groups.len());
    }
    out
}

/// `Table.Group`'s result: the key columns `keys` of the groups `groups` of `t`'s rows, then one
/// value a group for each function of `fns`. `columns` are the result's.
pub(super) fn group(
    interp: &mut Interp,
    t: &Table,
    cols: &[Rc<Col>],
    keys: &[usize],
    columns: Vec<Column>,
    fns: &[Value],
    groups: &Groups,
) -> Res<Value> {
    let aggs: Vec<Option<Agg>> = fns.iter().map(|f| Agg::of(interp, f, t)).collect();
    // what each reads: nested tables are the evaluator's
    let read: Vec<Option<Cow<'_, Cells>>> = aggs
        .iter()
        .map(|a| cols.get(a.and_then(Agg::column)?)?.cells())
        .collect();
    let views: Vec<Option<View<'_>>> = read.iter().map(|c| c.as_ref().map(|c| c.view())).collect();
    // the columns a function the workers call may read, the others are not made for it
    let mut may = vec![false; cols.len()];
    if aggs.iter().any(|a| matches!(a, Some(Agg::DistinctRows))) {
        may.fill(true);
    }
    for (f, _) in fns.iter().zip(&aggs).filter(|(_, a)| a.is_none()) {
        match fields_read(f, t) {
            _ if is_itself(f) => {}
            Some(used) => may.iter_mut().zip(used).for_each(|(m, u)| *m = *m || u),
            None => may.fill(true),
        }
    }
    ready(cols.iter().zip(&may).filter(|(_, m)| **m).map(|(c, _)| c));
    let cells: Vec<Option<Cow<'_, Cells>>> = cols
        .iter()
        .zip(&may)
        .map(|(c, m)| if *m { c.cells() } else { None })
        .collect();
    let called: Vec<Option<Called<'_>>> = fns
        .iter()
        .zip(&aggs)
        .map(|(f, a)| {
            if a.is_none() {
                Called::of(interp, f, t, &cells)
            } else {
                None
            }
        })
        .collect();
    let size = if called.iter().any(Option::is_some) {
        CARRIED_BLOCK
    } else {
        BLOCK
    };
    let every: Vec<Option<View<'_>>> = cells.iter().map(|c| c.as_ref().map(|c| c.view())).collect();
    let runs = runs(groups, size);
    let stopped = interp.stopped();
    let by = Seed::new();
    // a run of groups by one aggregation at a time
    let n = fns.len();
    let made: Vec<Vec<Made>> = on_pool(runs.len().saturating_mul(n), |i| {
        let (Some(run), f) = (i.checked_div(n).and_then(|r| runs.get(r)), i.checked_rem(n)) else {
            return Vec::new();
        };
        if let Some(Some(called)) = f.and_then(|f| called.get(f)) {
            return called.run(groups, run.clone(), &stopped);
        }
        let agg = f.and_then(|f| Some(((*aggs.get(f)?)?, *views.get(f)?)));
        let Some((agg, view)) = agg else { return Vec::new() };
        if matches!(agg, Agg::DistinctRows) {
            return run
                .clone()
                .map(|g| Agg::distinct_rows(&every, groups.rows(g), &by))
                .collect();
        }
        run.clone().map(|g| agg.run(view, groups.rows(g), &by)).collect()
    });
    interp.check_stop()?;
    let mut out: Vec<Joined> = fns.iter().map(|_| Joined::with_capacity(groups.len())).collect();
    let mut names = None;
    for (run, made) in runs.iter().zip(made.chunks(n.max(1))) {
        for (i, g) in run.clone().enumerate() {
            let rows = groups.rows(g);
            let mut table = None;
            for (f, out) in out.iter_mut().enumerate() {
                let made = made.get(f).and_then(|m| m.get(i)).unwrap_or(&Made::Slow);
                let v = match made {
                    Made::Null => Value::Null,
                    Made::Number(x) => Value::num(*x),
                    Made::Called(called) => {
                        let (v, steps) = &**called;
                        interp.tick(steps.saturating_add(1))?;
                        out.push(&v.value_after(&mut names));
                        continue;
                    }
                    Made::Row(r) => read
                        .get(f)
                        .and_then(Option::as_ref)
                        .map_or(Value::Null, |c| c.value(*r as usize)),
                    Made::Slow => {
                        interp.tick(1)?;
                        let of = table.get_or_insert_with(|| Value::table(groups.table(t, cols, g)));
                        let Some(f) = fns.get(f) else { continue };
                        let r = interp.call(f, vec![of.clone()]);
                        out.push(&Value::store(r)?);
                        continue;
                    }
                };
                if let Some(Some(a)) = aggs.get(f) {
                    interp.tick(a.steps(rows.len()))?;
                }
                out.push(&v);
            }
        }
    }
    let of_keys: Vec<Rc<Col>> = keys.iter().filter_map(|&c| cols.get(c).cloned()).collect();
    let mut result = gather(&of_keys, &groups.first_rows());
    result.extend(out.into_iter().map(|c| Rc::new(Col::Cells(c.finish()))));
    make_rows(interp, columns, Rows::of_cols(groups.len(), result))
}
