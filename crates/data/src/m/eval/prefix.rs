//! The first rows of a table, evaluated without the rest (docs/formats/data-sources.md, *First
//! rows only*).
//!
//! `Table.FirstN(<step>, n)` with a literal count (the Power Query editor's preview, a
//! "Keep top rows" step, the navigator's type detection) evaluates `<step>` through
//! [`Interp::eval_prefix`]: the steps whose first rows depend only on their input's first rows
//! (adding or converting columns, renaming, removing, promoting headers, skipping, filling down,
//! `Csv.Document`, `Table.FromColumns` of `List.Numbers` / `List.Transform` lists) are run on
//! the first rows of their input only, a filter on a few more and on everything when those do
//! not give enough rows; anything else is evaluated in full and cut. The rows given are the
//! first rows of the full evaluation; an error the full evaluation would raise on a later row is
//! not raised (Power Query's editor does not read those rows either).
//!
//! Not used when a connector is allowed, nor for folding probes and query diagnostics: their
//! requests to the sources stay as they were.

use std::rc::Rc;

use super::{Interp, Slot};
use crate::m::ast::{Expr, ListItem};
use crate::m::value::{Func, Res, Value};

/// What [`Interp::eval_prefix`] evaluates.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Table,
    List,
}

/// The first rows a filter is tried on: this many times the rows wanted (at least
/// [`FILTER_MIN`]), then [`FILTER_GROWTH`] times more, then every row.
const FILTER_FACTOR: usize = 8;
const FILTER_MIN: usize = 8_192;
const FILTER_GROWTH: usize = 16;

impl Interp {
    /// Whether `Table.FirstN` may evaluate only the first rows of its table.
    pub(super) fn prefix_ok(&self) -> bool {
        self.connectors.is_empty() && !self.probe && self.requests.is_none()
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
        let mut cur = env.clone();
        let mut found = None;
        while let Some(f) = cur {
            if let Some(i) = f.names.iter().position(|x| &**x == name) {
                found = Some((f, i));
                break;
            }
            cur = f.parent.clone();
        }
        if found.is_none()
            && let Some(g) = self.globals.clone()
            && let Some(i) = g.names.iter().position(|x| &**x == name)
        {
            found = Some((g, i));
        }
        let Some((frame, i)) = found else {
            let v = self.lookup(env, name)?;
            return Ok(cut(v, n, shape));
        };
        let Some(cell) = frame.slots.get(i) else {
            let v = self.lookup(env, name)?;
            return Ok(cut(v, n, shape));
        };
        let expr = {
            let Ok(mut slot) = cell.try_borrow_mut() else {
                let v = self.lookup(env, name)?;
                return Ok(cut(v, n, shape));
            };
            match &*slot {
                Slot::Pending(e) => {
                    let e = Rc::clone(e);
                    *slot = Slot::Busy;
                    e
                }
                // evaluated already, or a cycle (reported by the lookup)
                _ => {
                    drop(slot);
                    let v = self.lookup(env, name)?;
                    return Ok(cut(v, n, shape));
                }
            }
        };
        let r = self.eval_prefix(&expr, &Some(frame.clone()), n, shape);
        if let Ok(mut slot) = cell.try_borrow_mut()
            && matches!(&*slot, Slot::Busy)
        {
            *slot = Slot::Pending(expr);
        }
        let (v, all) = r?;
        Ok((v.check()?, all))
    }

    /// `e` evaluated in full, then cut to its first `n` rows or items.
    fn whole(&mut self, e: &Expr, env: &super::Env, n: usize, shape: Shape) -> Res<(Value, bool)> {
        let v = self.eval(e, env)?;
        Ok(cut(v, n, shape))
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
            let (t, all) = self.eval_prefix(t, env, need, Shape::Table)?;
            let mut vals = vec![t];
            vals.extend(self.args(rest, env)?);
            return Ok((self.call(f, vals)?, all));
        }
        match (name, args) {
            ("Table.SelectRows", [t, rest @ ..]) => {
                let pred = self.args(rest, env)?;
                let mut tried = n.saturating_mul(FILTER_FACTOR).max(FILTER_MIN);
                for _ in 0..2 {
                    let (input, all) = self.eval_prefix(t, env, tried, Shape::Table)?;
                    let mut vals = vec![input];
                    vals.extend(pred.iter().cloned());
                    let out = self.call(f, vals)?;
                    if all || rows(&out).is_some_and(|r| r >= n) {
                        return Ok((out, all));
                    }
                    tried = tried.saturating_mul(FILTER_GROWTH);
                }
                self.whole(e, env, n, Shape::Table)
            }
            ("Csv.Document", _) => {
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
