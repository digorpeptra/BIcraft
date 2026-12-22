//! The usual aggregations of `Table.Group` over the cells of each group (G248;
//! docs/formats/data-sources.md, *Steps by blocks*).
//!
//! Role: evaluate table aggregation (fast-path)
//!
//! `each List.Sum([Amount])` and the few others of [`Agg`] are read off the group's rows by the
//! workers. Any other aggregation, and a group whose rows give anything but a plain result (a text
//! to add, an error value), is the evaluator's, called on the group's table. Both go group by group
//! in its order, the steps it counts counted.

use std::ops::Range;
use std::rc::Rc;

use super::columns::{Dict, Groups, compare, hash, on_pool, same_key};
use super::table::make_rows;
use crate::m::ast::Expr;
use crate::m::cols::{Cells, Col, Joined, Rows, View, gather, tag};
use crate::m::eval::blocks::{BLOCK, library};
use crate::m::eval::{Env, Interp};
use crate::m::value::{Column, Func, Res, Table, Value};

/// An aggregation run on the cells, and the column it reads.
#[derive(Debug, Clone, Copy)]
pub(super) enum Agg {
    /// `Table.RowCount`: the function itself, or `each Table.RowCount(_)` (`true`).
    Rows(bool),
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
#[derive(Debug, Clone, Copy)]
enum Made {
    Null,
    Number(f64),
    /// The value of this row of the column.
    Row(u32),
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
            Made::Slow => None,
        }
    }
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
    fn of(interp: &Interp, f: &Value, t: &Table) -> Option<Self> {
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
            return group(arg).then_some(Agg::Rows(true));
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

    /// [`Self::of_list`] of the values `rows` of `cells`, and the steps of calling it; `None`: left to
    /// the evaluator.
    pub fn of_values(self, cells: &Cells, rows: &[u32], by: &std::hash::RandomState) -> Option<(Value, u64)> {
        let v = self.run(Some(cells.view()), rows, by).value(cells)?;
        let through = match self {
            Agg::Count | Agg::NonNull(_) => 0,
            _ => rows.len() as u64,
        };
        Some((v, through.saturating_add(1)))
    }

    /// The column whose cells are read.
    fn column(self) -> Option<usize> {
        match self {
            Agg::Rows(_) | Agg::Count => None,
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
    fn steps(self, rows: usize) -> u64 {
        let (fixed, times) = match self {
            Agg::Rows(false) => (2, 0),
            Agg::Rows(true) => (6, 0),
            Agg::Count | Agg::NonNull(_) => (7, 1),
            Agg::Distinct(_) => (10, 2),
            Agg::Sum(_) | Agg::Average(_) | Agg::Min(_) | Agg::Max(_) => (7, 2),
        };
        (rows as u64).saturating_mul(times).saturating_add(fixed)
    }

    /// The aggregation of `rows` of its column.
    fn run(self, column: Option<View<'_>>, rows: &[u32], by: &std::hash::RandomState) -> Made {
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

/// The groups in runs of about a block of rows.
fn runs(groups: &Groups) -> Vec<Range<usize>> {
    let (mut out, mut from, mut rows) = (Vec::new(), 0, 0usize);
    for g in 0..groups.len() {
        rows = rows.saturating_add(groups.rows(g).len());
        if rows >= BLOCK {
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
    let read: Vec<Option<std::borrow::Cow<'_, Cells>>> = aggs
        .iter()
        .map(|a| cols.get(a.and_then(Agg::column)?)?.cells())
        .collect();
    let views: Vec<Option<View<'_>>> = read.iter().map(|c| c.as_ref().map(|c| c.view())).collect();
    let runs = runs(groups);
    let by = std::hash::RandomState::new();
    // a run of groups by one aggregation at a time
    let n = fns.len();
    let made: Vec<Vec<Made>> = on_pool(runs.len().saturating_mul(n), |i| {
        let (Some(run), f) = (i.checked_div(n).and_then(|r| runs.get(r)), i.checked_rem(n)) else {
            return Vec::new();
        };
        let agg = f.and_then(|f| Some(((*aggs.get(f)?)?, *views.get(f)?)));
        let Some((agg, view)) = agg else { return Vec::new() };
        run.clone().map(|g| agg.run(view, groups.rows(g), &by)).collect()
    });
    interp.check_stop()?;
    let mut out: Vec<Joined> = fns.iter().map(|_| Joined::with_capacity(groups.len())).collect();
    for (run, made) in runs.iter().zip(made.chunks(n.max(1))) {
        for (i, g) in run.clone().enumerate() {
            let rows = groups.rows(g);
            let mut table = None;
            for (f, out) in out.iter_mut().enumerate() {
                let made = made.get(f).and_then(|m| m.get(i)).copied().unwrap_or(Made::Slow);
                let v = match made {
                    Made::Null => Value::Null,
                    Made::Number(x) => Value::num(x),
                    Made::Row(r) => read
                        .get(f)
                        .and_then(Option::as_ref)
                        .map_or(Value::Null, |c| c.value(r as usize)),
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
