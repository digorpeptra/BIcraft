//! The first rows of a table, evaluated without the rest (docs/formats/data-sources.md, *First
//! rows only*).
//!
//! `Table.FirstN(<step>, n)` with a literal count (the Power Query editor's preview, a
//! "Keep top rows" step, the navigator's type detection) evaluates `<step>` through
//! [`Interp::eval_prefix`]: the steps whose first rows depend only on their input's first rows
//! (adding or converting columns, renaming, removing, promoting headers, skipping, filling down,
//! splitting into named columns, expanding, appending tables, `Csv.Document`, `Parquet.Document` (the first row groups), `DeltaLake.Table` (the first files), `Table.FromColumns` of `List.Numbers` / `List.Transform` lists) are run on
//! the first rows of their input only, a filter, a removal of duplicates, an unpivot and a join by its
//! left rows on a few more and on everything when those do not give enough rows, as is a grouping of rows that follow one another (`GroupKind.Local`); anything else is evaluated in full and cut. The rows given are the
//! first rows of the full evaluation; an error the full evaluation would raise on a later row is
//! not raised (Power Query's editor does not read those rows either).
//!
//! `Table.Sort` needs every row's keys, but not every row ordered: its first rows are the best
//! `n` found while the rows go by (ties in their input order, as the stable sort keeps them), and
//! a `Table.AddColumn` under it whose column it does not sort on runs after it, on those rows
//! only.
//!
//! When a connector is allowed, only the steps that need an exact number of their input's rows
//! take it (no filter is tried on a few rows first), and a remote table is cut by folding the row
//! limit, so a sort and its first rows reach the source as an `ORDER BY` with a limit. Each `let`
//! binding read for its first rows is a step of the privacy firewall, as when it is evaluated
//! whole, so the firewall refuses what it refuses for the whole query. Not used for folding
//! probes and query diagnostics: their requests to the sources stay as they were.

use std::rc::Rc;

use super::{Interp, Slot, lib};
use crate::m::ast::{Expr, ListItem};
use crate::m::value::{Func, Res, Value, expr_err, unsupported};

/// What [`Interp::eval_prefix`] evaluates.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Table,
    List,
    /// A navigation table (`Excel.Workbook`) whose items' `Data` tables are wanted for their
    /// first rows (`Source{[Item = …]}[Data]`).
    Nav,
}

/// The first rows a filter is tried on: this many times the rows wanted (at least
/// [`FILTER_MIN`]), then [`FILTER_GROWTH`] times more, then every row.
const FILTER_FACTOR: usize = 8;
const FILTER_MIN: usize = 8_192;
const FILTER_GROWTH: usize = 16;
/// Most steps looked at to find the column an expand reads.
const MAX_STEPS_BACK: usize = 16;

impl Interp {
    /// Whether `Table.FirstN` may evaluate only the first rows of its table.
    pub(super) fn prefix_ok(&self) -> bool {
        !self.probe && self.requests.is_none()
    }

    /// Whether only exact row counts are asked of the steps (a connector is allowed: no filter is
    /// tried on a few rows, which would send more requests).
    fn exact_only(&self) -> bool {
        !self.connectors.is_empty()
    }

    /// The count of `Table.FirstN(t, <literal>)`, when the call may evaluate only the first rows.
    pub(super) fn literal_count(f: &Value, args: &[Expr]) -> Option<usize> {
        let Value::Function(func) = f else { return None };
        let Func::Builtin(b) = &**func else { return None };
        if b.name != "Table.FirstN" {
            return None;
        }
        let [_, Expr::Const(Value::Number(n))] = args else {
            return None;
        };
        let x = n.f();
        (x >= 0.0 && x.fract() == 0.0 && x < 1e15).then_some(x as usize)
    }

    /// A table whose first `n` rows are those of `e`'s value (it may hold more), and whether it
    /// is all of `e`'s value.
    pub(super) fn eval_first_rows(&mut self, e: &Expr, env: &super::Env, n: usize) -> Res<(Value, bool)> {
        self.eval_prefix(e, env, n, Shape::Table)
    }

    fn eval_prefix(&mut self, e: &Expr, env: &super::Env, n: usize, shape: Shape) -> Res<(Value, bool)> {
        self.enter()?;
        let r = self.eval_prefix_inner(e, env, n, shape);
        self.depth = self.depth.saturating_sub(1);
        r
    }

    fn eval_prefix_inner(
        &mut self,
        e: &Expr,
        env: &super::Env,
        n: usize,
        shape: Shape,
    ) -> Res<(Value, bool)> {
        self.tick(1)?;
        match e {
            Expr::Ident(name) => self.slot_prefix(env, name, n, shape),
            // an item of a navigation table: `Source{[Item = …]}[Data]`
            Expr::Field(target, field, opt) if shape == Shape::Table && &**field == "Data" => {
                let Expr::Item(nav, index, item_opt) = &**target else {
                    return self.whole(e, env, n, shape);
                };
                let (table, _) = self.eval_prefix(nav, env, n, Shape::Nav)?;
                let i = self.eval(index, env)?;
                let row = self.item(&table, &i, *item_opt)?;
                let v = self.field(&row, field, *opt)?;
                // fewer rows than wanted: the item's every row
                let all = rows(&v).is_some_and(|r| r < n);
                let (v, _) = self.cut(v, n, shape)?;
                Ok((v, all))
            }
            Expr::Let(bindings, body) => {
                let frame = self.lazy_frame(bindings, env);
                self.eval_prefix(body, &Some(frame), n, shape)
            }
            Expr::Call(fe, args) => {
                let f = self.eval(fe, env)?;
                let name = match &f {
                    Value::Function(func) => match &**func {
                        Func::Builtin(b) => b.name,
                        _ => "",
                    },
                    _ => "",
                };
                match (shape, name) {
                    (Shape::Table, _) => self.table_call(&f, name, args, env, n, e),
                    (Shape::Nav, "Excel.Workbook") => {
                        let vals = self.args(args, env)?;
                        self.row_hint = Some(n);
                        let r = self.call(&f, vals);
                        self.row_hint = None;
                        Ok((r?, false))
                    }
                    (Shape::List, "List.Numbers") => {
                        let mut vals = self.args(args, env)?;
                        let all = match vals.get(1) {
                            Some(Value::Number(c)) if c.f().fract() == 0.0 && c.f() > n as f64 => {
                                if let Some(c) = vals.get_mut(1) {
                                    *c = Value::num(n as f64);
                                }
                                false
                            }
                            _ => true,
                        };
                        Ok((self.call(&f, vals)?, all))
                    }
                    (Shape::List, "List.Transform") => match args.as_slice() {
                        [l, rest @ ..] => {
                            let (l, all) = self.eval_prefix(l, env, n, Shape::List)?;
                            let mut vals = vec![l];
                            vals.extend(self.args(rest, env)?);
                            Ok((self.call(&f, vals)?, all))
                        }
                        [] => self.whole(e, env, n, shape),
                    },
                    _ => self.whole(e, env, n, shape),
                }
            }
            _ => self.whole(e, env, n, shape),
        }
    }

    fn args(&mut self, args: &[Expr], env: &super::Env) -> Res<Vec<Value>> {
        let mut vals = Vec::with_capacity(args.len());
        for a in args {
            vals.push(self.eval(a, env)?);
        }
        Ok(vals)
    }

    /// A step bound by `let` (or a shared query): its first rows, from its expression, when it
    /// is not evaluated yet; the binding stays unevaluated (a step that needs it whole evaluates
    /// it then).
    fn slot_prefix(&mut self, env: &super::Env, name: &str, n: usize, shape: Shape) -> Res<(Value, bool)> {
        let Some((frame, i)) = self.pending(env, name) else {
            let v = self.lookup(env, name, false)?.bare();
            return self.cut(v, n, shape);
        };
        let mut carried = 0;
        let (v, all) = self.in_slot_carried(&frame, i, &mut carried, |me, expr, env| {
            me.eval_prefix(expr, env, n, shape)
        })?;
        // its first rows are all its rows: the step's value, as if evaluated in full
        // (these rows may be a step's whose metadata they no longer have)
        if all && !self.describes && shape == Shape::Table && matches!(v, Value::Table(_)) {
            Self::settle(&frame, i, &v, carried);
        }
        Ok((v.check()?, all))
    }

    /// Binding `i` of `frame` holds `v`, its whole value, unless it was evaluated meanwhile.
    fn settle(frame: &super::Frame, i: usize, v: &Value, carried: u64) {
        if let Some(cell) = frame.slots.get(i)
            && let Ok(mut slot) = cell.try_borrow_mut()
            && matches!(&*slot, Slot::Pending(_) | Slot::Busy)
        {
            *slot = Slot::Done(v.clone(), carried);
        }
    }

    /// The binding `name` visible from `env` when it is not evaluated yet: its frame and index.
    pub(super) fn pending(&self, env: &super::Env, name: &str) -> Option<(Rc<super::Frame>, usize)> {
        let mut found = match Self::bound(env, name, false) {
            Ok(b) => Some(b),
            // Expression.Evaluate's environment: nothing further is in scope (the lookup says so)
            Err(true) => return None,
            Err(false) => None,
        };
        if found.is_none()
            && let Some(g) = self.globals.clone()
            && let Some(i) = g.names.iter().position(|x| &**x == name)
        {
            found = Some((g, i));
        }
        let (frame, i) = found?;
        // evaluated already, or a cycle (reported by the lookup)
        let pending = matches!(&*frame.slots.get(i)?.try_borrow().ok()?, Slot::Pending(_));
        pending.then_some((frame, i))
    }

    /// The expression of the pending binding `i` of `frame`.
    pub(super) fn pending_expr(frame: &super::Frame, i: usize) -> Option<Rc<Expr>> {
        match &*frame.slots.get(i)?.try_borrow().ok()? {
            Slot::Pending(e) => Some(Rc::clone(e)),
            _ => None,
        }
    }

    /// `f` of the pending binding `i` of `frame` (its expression, its scope); the binding stays
    /// unevaluated, marked busy meanwhile so that a cycle is reported.
    fn in_slot<T>(
        &mut self,
        frame: &Rc<super::Frame>,
        i: usize,
        f: impl FnOnce(&mut Self, &Expr, &super::Env) -> Res<T>,
    ) -> Res<T> {
        let mut carried = 0;
        self.in_slot_carried(frame, i, &mut carried, f)
    }

    /// [`Self::in_slot`], setting `carried` to what the privacy firewall followed into the
    /// binding. When `f` evaluated the binding's whole expression ([`Self::whole`]), the binding
    /// keeps that value, as if referenced.
    fn in_slot_carried<T>(
        &mut self,
        frame: &Rc<super::Frame>,
        i: usize,
        carried: &mut u64,
        f: impl FnOnce(&mut Self, &Expr, &super::Env) -> Res<T>,
    ) -> Res<T> {
        let cycle = || expr_err("A cyclic reference was encountered during evaluation.");
        let Some(cell) = frame.slots.get(i) else {
            return cycle();
        };
        let expr = {
            let Ok(mut slot) = cell.try_borrow_mut() else {
                return cycle();
            };
            match &*slot {
                Slot::Pending(e) => {
                    let e = Rc::clone(e);
                    *slot = Slot::Busy;
                    e
                }
                _ => return cycle(),
            }
        };
        // a step of the privacy firewall, as when the binding is evaluated whole (`Interp::force`):
        // what it reads and inherits is its own, passed on to the step that references it
        let shared = self.globals.as_ref().is_some_and(|g| Rc::ptr_eq(g, frame));
        let step = match (self.firewall.as_mut(), frame.names.get(i)) {
            (Some(fw), Some(name)) => {
                fw.enter(shared.then_some(name), name);
                true
            }
            _ => false,
        };
        self.note_step(frame, i);
        let (inner, env) = Self::initializer(frame, i, &expr);
        let outer = self.whole_of.replace((inner as *const Expr, None));
        let r = f(self, inner, &env);
        let whole = std::mem::replace(&mut self.whole_of, outer).and_then(|(_, v)| v);
        if step && let Some(fw) = self.firewall.as_mut() {
            *carried = fw.leave();
        }
        if let Ok(mut slot) = cell.try_borrow_mut()
            && matches!(&*slot, Slot::Busy)
        {
            *slot = match whole {
                Some(v) if r.is_ok() => Slot::Done(v, *carried),
                _ => Slot::Pending(expr),
            };
        }
        r
    }

    /// `e` evaluated in full, then cut to its first `n` rows or items.
    fn whole(&mut self, e: &Expr, env: &super::Env, n: usize, shape: Shape) -> Res<(Value, bool)> {
        // what large files make is not held to show its first rows
        if shape == Shape::Table
            && matches!(e, Expr::Call(..))
            && let Some(first) = self.first_in_pieces(e, env, n, None)?
        {
            return Ok(first);
        }
        let v = self.eval_whole(e, env)?;
        // the whole value of the binding being read for its first rows (`in_slot_carried`)
        if let Some((at, kept @ None)) = &mut self.whole_of
            && std::ptr::eq(*at, e)
        {
            *kept = Some(v.clone());
        }
        self.cut(v.bare(), n, shape)
    }

    /// [`cut`]; a remote table is cut by `Table.FirstN`, which folds the row limit into its query.
    fn cut(&mut self, v: Value, n: usize, shape: Shape) -> Res<(Value, bool)> {
        match (shape, v) {
            (Shape::Table, v @ Value::Remote(_)) => {
                let first = self.library("Table.FirstN")?;
                Ok((self.call(&first, vec![v, Value::num(n as f64)])?, false))
            }
            (_, Value::Lazy(l)) => Ok(cut(Value::Table(l.force(self)?), n, shape)),
            (_, v) => Ok(cut(v, n, shape)),
        }
    }

    /// The library function `name` as a value.
    fn library(&self, name: &str) -> Res<Value> {
        match self.builtin(name) {
            Some(b) => Ok(Value::Function(Rc::new(Func::Builtin(b)))),
            None => unsupported(format!("M function `{name}` is not supported by bicraft")),
        }
    }

    /// The first `n` rows of `Table.Sort(<t>, crit)` (`sort` is `Table.Sort`), and whether they
    /// are all of its rows: a `Table.AddColumn` under the sort whose column it does not sort on
    /// runs after it, on those rows only; the rest is evaluated in full and its best `n` rows
    /// kept (`lib::table::top_rows`); a remote table folds the sort, then the limit.
    fn sorted_prefix(
        &mut self,
        sort: &Value,
        t: &Expr,
        crit: &Value,
        env: &super::Env,
        n: usize,
    ) -> Res<(Value, bool)> {
        self.enter()?;
        let r = self.sorted_prefix_inner(sort, t, crit, env, n);
        self.depth = self.depth.saturating_sub(1);
        r
    }

    fn sorted_prefix_inner(
        &mut self,
        sort: &Value,
        t: &Expr,
        crit: &Value,
        env: &super::Env,
        n: usize,
    ) -> Res<(Value, bool)> {
        self.tick(1)?;
        if let Some(keys) = sort_columns(crit) {
            // the step under the sort, through the `let` bindings not evaluated yet
            if let Expr::Ident(name) = t
                && let Some((frame, i)) = self.pending(env, name)
                && let Some(expr) = Self::pending_expr(&frame, i)
                && self.added_column(&expr, &Some(frame.clone()), &keys).is_some()
            {
                let (v, all) = self.in_slot(&frame, i, |me, expr, env| {
                    me.sorted_prefix(sort, expr, crit, env, n)
                })?;
                return Ok((v.check()?, all));
            }
            if let Some((f, input, rest)) = self.added_column(t, env, &keys) {
                let (input, all) = self.sorted_prefix(sort, input, crit, env, n)?;
                let mut vals = vec![input];
                for a in rest {
                    vals.push(self.eval(a, env)?);
                }
                return Ok((self.call(&f, vals)?, all));
            }
        }
        // the rows of large files go through the steps before the sort a piece at a time, the best kept, so a
        // file larger than the byte cap still previews (G140, G1074)
        if let Some((v, all)) = self.first_in_pieces(t, env, n, Some(crit))? {
            return Ok((v, all));
        }
        match self.eval(t, env)? {
            Value::Table(table) => match lib::table::top_rows(self, &table, crit, n)? {
                Some(v) => Ok((v, table.rows.len() <= n)),
                None => {
                    let v = self.call(sort, vec![Value::Table(table), crit.clone()])?;
                    Ok(cut(v, n, Shape::Table))
                }
            },
            // a remote table folds the sort, then the limit; any other value raises as the sort does
            v => {
                let v = self.call(sort, vec![v, crit.clone()])?;
                self.cut(v, n, Shape::Table)
            }
        }
    }

    /// `e` when it is `Table.AddColumn(<input>, name, …)` adding a column `keys` does not name:
    /// the function, the input's expression and the arguments after it.
    fn added_column<'e>(
        &mut self,
        e: &'e Expr,
        env: &super::Env,
        keys: &[Rc<str>],
    ) -> Option<(Value, &'e Expr, &'e [Expr])> {
        let Expr::Call(fe, args) = e else { return None };
        let [input, name, rest @ ..] = args.as_slice() else {
            return None;
        };
        if rest.is_empty() || rest.len() > 2 {
            return None;
        }
        let f = self.eval(fe, env).ok()?;
        match &f {
            Value::Function(func) if matches!(&**func, Func::Builtin(b) if b.name == "Table.AddColumn") => {}
            _ => return None,
        }
        let Ok(Value::Text(name)) = self.eval(name, env) else {
            return None;
        };
        if keys.iter().any(|k| k.eq_ignore_ascii_case(&name)) {
            return None;
        }
        Some((f, input, args.get(1..).unwrap_or_default()))
    }

    /// Whether the table `e` is an added column's, some of its columns renamed or taken away since.
    /// Read from the text alone: it only says which rows to try first.
    fn added(&self, e: &Expr, env: &super::Env) -> bool {
        let mut next = None;
        for _ in 0..MAX_STEPS_BACK {
            let e = next.as_deref().unwrap_or(e);
            let input = match e {
                Expr::Ident(name) => self
                    .pending(env, name)
                    .and_then(|(frame, i)| Self::pending_expr(&frame, i)),
                Expr::Call(f, args) => match (&**f, args.first()) {
                    (Expr::Ident(f), _) if &**f == "Table.AddColumn" => return true,
                    (Expr::Ident(f), Some(Expr::Ident(input)))
                        if matches!(
                            &**f,
                            "Table.SelectColumns"
                                | "Table.RemoveColumns"
                                | "Table.RenameColumns"
                                | "Table.ReorderColumns"
                                | "Table.RemoveRowsWithErrors"
                        ) =>
                    {
                        self.pending(env, input)
                            .and_then(|(frame, i)| Self::pending_expr(&frame, i))
                    }
                    _ => None,
                },
                _ => None,
            };
            match input {
                Some(e) => next = Some(e),
                None => return false,
            }
        }
        false
    }

    /// A call whose value is a table: its first `n` rows.
    fn table_call(
        &mut self,
        f: &Value,
        name: &str,
        args: &[Expr],
        env: &super::Env,
        n: usize,
        e: &Expr,
    ) -> Res<(Value, bool)> {
        // rows of the input each needs for `n` rows out
        let need = match name {
            "Table.AddColumn"
            | "Table.TransformColumnTypes"
            | "Table.TransformColumns"
            | "Table.RenameColumns"
            | "Table.SelectColumns"
            | "Table.RemoveColumns"
            | "Table.ReorderColumns"
            | "Table.DuplicateColumn"
            | "Table.ReplaceValue"
            | "Table.ReplaceErrorValues"
            | "Table.AddIndexColumn"
            | "Table.ExpandRecordColumn"
            | "Table.FillDown" => Some(n),
            // the others only here: a connector is sent the requests of the whole step
            _ if self.exact_only()
                && !matches!(
                    name,
                    "Table.PromoteHeaders" | "Table.Skip" | "Table.RemoveFirstN" | "Table.FirstN"
                ) =>
            {
                None
            }
            // (tables an added column makes, below)
            "Table.ExpandTableColumn"
                if !self.exact_only() && args.first().is_some_and(|t| self.added(t, env)) =>
            {
                None
            }
            "Table.ExpandListColumn"
            | "Table.ExpandTableColumn"
            | "Table.CombineColumns"
            | "Table.DemoteHeaders" => Some(n),
            // the columns asked for, not those the longest text of the table makes
            "Table.SplitColumn"
                if matches!(args.get(3), Some(Expr::List(_) | Expr::Const(Value::Number(_)))) =>
            {
                Some(n)
            }
            "Table.RemoveLastN" => literal(args.get(1)).map(|k| n.saturating_add(k)),
            "Table.Range" => match (literal(args.get(1)), args.get(2)) {
                (Some(from), None) => Some(from.saturating_add(n)),
                (Some(from), of) => literal(of).map(|k| from.saturating_add(k.min(n))),
                _ => None,
            },
            // each run of rows skipped and taken gives those taken
            "Table.AlternateRows" => match (literal(args.get(1)), literal(args.get(2)), literal(args.get(3)))
            {
                (Some(from), Some(skip), Some(take)) if take > 0 => {
                    let runs = n.div_ceil(take).saturating_add(1);
                    Some(from.saturating_add(runs.saturating_mul(skip.saturating_add(take))))
                }
                _ => None,
            },
            "Table.PromoteHeaders" => Some(n.saturating_add(1)),
            "Table.Skip" | "Table.RemoveFirstN" => match args.get(1) {
                None => Some(n.saturating_add(1)),
                Some(Expr::Const(Value::Number(k)))
                    if k.f() >= 0.0 && k.f().fract() == 0.0 && k.f() < 1e15 =>
                {
                    Some(n.saturating_add(k.f() as usize))
                }
                _ => None,
            },
            "Table.FirstN" => Self::literal_count(f, args).map(|k| k.min(n)),
            _ => None,
        };
        if let (Some(need), [t, rest @ ..]) = (need, args) {
            // (taken before the input: it is for this column only)
            let few = name == "Table.AddColumn" && std::mem::take(&mut self.few_rows);
            let (mut t, mut all) = self.eval_prefix(t, env, need, Shape::Table)?;
            if few && rows(&t).is_some_and(|r| r > need) {
                (t, all) = (self.cut(t, need, Shape::Table)?.0, false);
            }
            let mut vals = vec![t];
            vals.extend(self.args(rest, env)?);
            return Ok((self.call(f, vals)?, all));
        }
        match (name, args) {
            ("Table.Sort", [t, crit]) => {
                let crit = self.eval(crit, env)?;
                self.sorted_prefix(f, t, &crit, env, n)
            }
            // the rows out are in the order of the rows in, each row in giving some or none
            (
                "Table.SelectRows"
                | "Table.Distinct"
                | "Table.RemoveRowsWithErrors"
                | "Table.SelectRowsWithErrors"
                | "Table.Unpivot"
                | "Table.UnpivotOtherColumns",
                [t, rest @ ..],
            ) if !self.exact_only() => {
                let rest = self.args(rest, env)?;
                // (rows an added column makes one by one are not computed ahead)
                let first = match name == "Table.RemoveRowsWithErrors" && self.added(t, env) {
                    true => n,
                    false => first_tried(n),
                };
                self.enough_rows(f, t, &rest, (env, first), n, e)
            }
            // the files of a folder, each read by the function called for it (Combine files): the
            // first ones are enough when they have the rows wanted; each gives one row at least
            ("Table.ExpandTableColumn", [t, rest @ ..]) => {
                let rest = self.args(rest, env)?;
                let mut tried = 1;
                loop {
                    self.few_rows = true;
                    let r = self.eval_prefix(t, env, tried.min(n), Shape::Table);
                    self.few_rows = false;
                    let (input, all) = r?;
                    let mut vals = vec![input];
                    vals.extend(rest.iter().cloned());
                    let out = self.call(f, vals)?;
                    if all || tried >= n || rows(&out).is_some_and(|r| r >= n) {
                        return Ok((out, all));
                    }
                    tried = tried.saturating_mul(FILTER_GROWTH);
                }
            }
            // groups of rows that follow one another: the first ones are whole once another has started (any
            // other grouping, and a pivot, may find a row of its first group at the end of the table)
            ("Table.Group", [t, rest @ ..]) if rest.len() >= 3 && !self.exact_only() => {
                let rest = self.args(rest, env)?;
                match rest.get(2) {
                    Some(Value::Number(kind)) if kind.f() == 0.0 => {
                        let more = n.saturating_add(1);
                        let (out, all) = self.enough_rows(f, t, &rest, (env, first_tried(more)), more, e)?;
                        let few = rows(&out).is_some_and(|r| r <= n);
                        Ok((self.cut(out, n, Shape::Table)?.0, all && few))
                    }
                    _ => self.whole(e, env, n, Shape::Table),
                }
            }
            ("Table.NestedJoin" | "Table.Join", [t, rest @ ..]) if !self.exact_only() => {
                let rest = self.args(rest, env)?;
                // the kind follows the name of the nested column
                let kind = rest.get(if name == "Table.Join" { 3 } else { 4 });
                match lib::table::join_kind(kind.unwrap_or(&Value::Null)) {
                    // the left rows in order, each with its matches: every one, or those the kind keeps
                    Ok(0 | 1 | 3 | 4 | 6) if matches!(rest.get(1), Some(Value::Table(_))) => {
                        self.enough_rows(f, t, &rest, (env, first_tried(n)), n, e)
                    }
                    _ => self.whole(e, env, n, Shape::Table),
                }
            }
            ("Table.Combine", [Expr::List(items), rest @ ..])
                if !self.exact_only() && items.iter().all(|i| matches!(i, ListItem::One(_))) =>
            {
                let (mut tables, mut all, mut left) = (Vec::with_capacity(items.len()), true, n);
                for item in items {
                    if let ListItem::One(x) = item {
                        // a table after enough rows gives its columns
                        let (t, a) = self.eval_prefix(x, env, left.max(1), Shape::Table)?;
                        all &= a;
                        left = left.saturating_sub(rows(&t).unwrap_or(0));
                        tables.push(t);
                    }
                }
                let mut vals = vec![Value::list(tables)];
                vals.extend(self.args(rest, env)?);
                Ok((self.call(f, vals)?, all))
            }
            ("Csv.Document" | "Parquet.Document" | "DeltaLake.Table", _) => {
                let vals = self.args(args, env)?;
                self.row_hint = Some(n);
                let r = self.call(f, vals);
                self.row_hint = None;
                let v = r?;
                let all = rows(&v).is_some_and(|r| r < n);
                Ok((v, all))
            }
            ("Table.FromColumns", [Expr::List(items), rest @ ..])
                if items.iter().all(|i| matches!(i, ListItem::One(_))) =>
            {
                let mut lists = Vec::with_capacity(items.len());
                let mut all = true;
                for item in items {
                    if let ListItem::One(x) = item {
                        let (l, a) = self.eval_prefix(x, env, n, Shape::List)?;
                        all &= a;
                        lists.push(l);
                    }
                }
                let mut vals = vec![Value::list(lists)];
                vals.extend(self.args(rest, env)?);
                Ok((self.call(f, vals)?, all))
            }
            _ => self.whole(e, env, n, Shape::Table),
        }
    }
}

impl Interp {
    /// The first `n` rows of `f` called with the table `t` and `rest`, whose rows out follow the rows in:
    /// tried on the `first` ones, then on more, then on every row.
    fn enough_rows(
        &mut self,
        f: &Value,
        t: &Expr,
        rest: &[Value],
        (env, first): (&super::Env, usize),
        n: usize,
        e: &Expr,
    ) -> Res<(Value, bool)> {
        let few = self.few_rows;
        let mut tried = first;
        for round in 0..3 {
            self.few_rows = few;
            let (input, all) = self.eval_prefix(t, env, tried, Shape::Table)?;
            let mut vals = vec![input];
            vals.extend(rest.iter().cloned());
            let out = self.call(f, vals)?;
            let got = rows(&out).unwrap_or(0);
            if all {
                return Ok((out, true));
            }
            if got >= n {
                // no row past those asked for: a full join of the first rows ends with the other table's
                // rows whose match was not read
                return Ok((self.cut(out, n, Shape::Table)?.0, false));
            }
            let more = tried.saturating_mul(FILTER_GROWTH);
            tried = if round == 0 {
                more
            } else {
                // half as many again as the rows found say, when that is not far more
                match tried.saturating_mul(n).checked_div(got) {
                    Some(wanted) if wanted.saturating_add(wanted / 2) <= more => {
                        wanted.saturating_add(wanted / 2)
                    }
                    _ => break,
                }
            };
        }
        self.whole(e, env, n, Shape::Table)
    }
}

/// The rows a filter is tried on first.
fn first_tried(n: usize) -> usize {
    n.saturating_mul(FILTER_FACTOR).max(FILTER_MIN)
}

/// The count a literal gives.
fn literal(e: Option<&Expr>) -> Option<usize> {
    match e {
        Some(Expr::Const(Value::Number(n))) if n.f() >= 0.0 && n.f().fract() == 0.0 && n.f() < 1e15 => {
            Some(n.f() as usize)
        }
        _ => None,
    }
}

/// The columns a `Table.Sort` criteria argument sorts on, when it names columns only (`"a"`,
/// `{"a", Order.*}`, a list of those); `None` with a key function or a comparer.
fn sort_columns(v: &Value) -> Option<Vec<Rc<str>>> {
    let one = |x: &Value| match x {
        Value::Text(t) => Some(Rc::clone(t)),
        Value::List(p) if (1..=2).contains(&p.len()) => match (p.first(), p.get(1)) {
            (Some(Value::Text(t)), None | Some(Value::Number(_) | Value::Null)) => Some(Rc::clone(t)),
            _ => None,
        },
        _ => None,
    };
    match v {
        Value::List(l) if l.len() == 2 && matches!(l.get(1), Some(Value::Number(_))) => Some(vec![one(v)?]),
        Value::List(l) => l.iter().map(one).collect(),
        other => Some(vec![one(other)?]),
    }
}

fn rows(v: &Value) -> Option<usize> {
    match v {
        Value::Table(t) => Some(t.rows.len()),
        _ => None,
    }
}

/// The first `n` rows (or items) of `v`, and whether that is all of it. A cube's table and any
/// other value are kept whole.
fn cut(v: Value, n: usize, shape: Shape) -> (Value, bool) {
    match (shape, v) {
        (Shape::Table, Value::Table(t)) if t.rows.len() > n && t.cube.is_none() => {
            let idx: Vec<usize> = (0..n).collect();
            (Value::table(crate::m::lib::table::sub_table(&t, &idx)), false)
        }
        (Shape::List, Value::List(l)) if l.len() > n => {
            (Value::list(l.iter().take(n).cloned().collect()), false)
        }
        (_, v) => (v, true),
    }
}
