//! Conditions on the rows of a calendar against a value of each cell (`docs/dev/storage-engine.md`, "Conditions up
//! to a value of the cell"; G804): `VAR last = MAX('Date'[Date]) RETURN CALCULATE([Sales],
//! FILTER(ALL('Date'), 'Date'[Date] <= last))` by month.
//! Role: filter date row (fast-path)
//!
//! A running total by month, a year to date or a year before written by hand keep other days in each cell, so
//! the evaluator makes a filter, its groups and their sum for each. The condition compares columns of one
//! table with values that do not depend on its row: in the order of a column, what one comparison keeps is a
//! run of places, and what a cell keeps is the runs its comparisons have in common. The rest is
//! [`super`]'s: one filter context, one scan by that column, the totals of runs of its values.
//!
//! - A bound is any expression that the row does not change. It is computed by the tree of the cells
//!   ([`Engine::node`]), once for each different context it can see, with the variables it names.
//! - The filter context is the evaluator's: it is given the same filter with values written out in the place of the
//!   bounds, and that filter is taken out of what it makes.
//! - Several columns (a year and a day) are followed by the column that tells the rows apart.

use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use bicraft_dax::ast::Expr;

use super::super::super::super::Rel;
use super::super::super::super::once::{inside, names_variable};
use super::super::super::pure_function;
use super::{
    Around, At, Calendar, Cells, ColId, Done, Engine, Halt, Keys, MAX_EXPR_DEPTH, Node, Run, Spans, TabId, V,
    arg, call, column, num, small,
};
use crate::preview::{bound, currency};

/// The largest number a value of the axis may have, each then having a double of its own.
const MAX_NUMBER: f64 = 9_007_199_254_740_992.0;

/// Places compared one by one for the bounds on the other columns, for each cell, at most.
const PLACES_PER_CELL: usize = 4_096;

/// One comparison of a condition: `column op bound`.
struct Compared<'e> {
    column: ColId,
    op: &'static str,
    bound: &'e Expr,
}

/// A filter argument of `CALCULATE` that keeps the rows of a table by comparing its columns.
pub(super) struct Upto<'e> {
    /// `ALL(…)` or `ALLSELECTED(…)`; `None`: the condition alone is the argument.
    among: Option<&'e Expr>,
    /// Among the rows that the outer filters leave.
    selected: bool,
    /// Among the rows of the table, all its columns.
    whole: bool,
    table: TabId,
    conds: Vec<Compared<'e>>,
}

/// `op` with its sides exchanged.
fn turned(op: &str) -> Option<(&'static str, &'static str)> {
    Some(match op {
        "<" => ("<", ">"),
        "<=" => ("<=", ">="),
        ">" => (">", "<"),
        ">=" => (">=", "<="),
        "=" => ("=", "="),
        "==" => ("==", "=="),
        _ => return None,
    })
}

/// The places `v op x` holds for, `values` ascending from place 0, the blank, which counts for 0.
fn places(values: &[f64], op: &str, x: Option<f64>) -> Run {
    let n = small(values.len());
    let at = x.unwrap_or(0.0);
    let below = small(values.partition_point(|v| *v < at));
    let upto = small(values.partition_point(|v| *v <= at));
    match op {
        "<" => (0, below),
        "<=" => (0, upto),
        ">" => (upto, n),
        ">=" => (below, n),
        // (a blank is only itself)
        "==" if x.is_none() => (0, 1),
        "==" => (below.max(1), upto.max(1)),
        _ => (below, upto),
    }
}

/// Whether `v op x` holds, `None` being a blank.
fn holds(v: Option<f64>, op: &str, x: Option<f64>) -> bool {
    let (a, b) = (v.unwrap_or(0.0), x.unwrap_or(0.0));
    match op {
        "<" => a < b,
        "<=" => a <= b,
        ">" => a > b,
        ">=" => a >= b,
        "==" if v.is_none() || x.is_none() => v.is_none() && x.is_none(),
        _ => a == b,
    }
}

/// The places that both lists of runs, each ascending and apart, hold.
pub(super) fn common(a: &[Run], b: &[Run], out: &mut Vec<Run>) {
    let (mut i, mut j) = (0usize, 0usize);
    while let (Some(x), Some(y)) = (a.get(i), b.get(j)) {
        let r = (x.0.max(y.0), x.1.min(y.1));
        if r.0 < r.1 {
            out.push(r);
        }
        if x.1 <= y.1 {
            i = i.saturating_add(1);
        } else {
            j = j.saturating_add(1);
        }
    }
}

/// The runs of the places that are `true`.
pub(super) fn runs_of(kept: impl Iterator<Item = bool>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for (p, _) in (0u32..).zip(kept).filter(|(_, k)| *k) {
        match out.last_mut() {
            Some(r) if r.1 == p => r.1 = p.saturating_add(1),
            _ => out.push((p, p.saturating_add(1))),
        }
    }
    out
}

/// A number or a date as a double, a blank as `None`; anything else is compared otherwise.
fn number(v: &V) -> Done<Option<f64>> {
    match v {
        V::Blank => Ok(None),
        // (an amount that a double does not tell from the next one)
        V::Cur(n) if !currency::is_small(*n) => Err(Halt::Leave),
        V::Num(_) | V::Whole(_) | V::Date(_) | V::Cur(_) => match num(v)? {
            Some(x) if x.is_finite() && x.abs() < MAX_NUMBER => Ok(Some(x)),
            _ => Err(Halt::Leave),
        },
        _ => Err(Halt::Leave),
    }
}

/// Whether the row iterated leaves `e` as it is: values, variables, the first or last value of a column in the
/// filter context, and operators and pure functions over them. A measure turns the row into filters.
pub(super) fn rowless(eng: &mut Engine<'_, '_>, e: &Expr, depth: usize) -> bool {
    let d = depth.saturating_add(1);
    if d > MAX_EXPR_DEPTH {
        return false;
    }
    match e {
        Expr::Number { .. } | Expr::Date { .. } | Expr::Name { .. } => true,
        Expr::Unary { operand, .. } => rowless(eng, operand, d),
        Expr::Binary { op, lhs, rhs, .. } => {
            matches!(op.as_str(), "+" | "-" | "*" | "/") && rowless(eng, lhs, d) && rowless(eng, rhs, d)
        }
        Expr::Call { args, .. } => {
            let Some((up, _)) = call(e) else {
                return false;
            };
            match args.as_slice() {
                [Some(c)] if matches!(up.as_str(), "MAX" | "MIN" | "SELECTEDVALUE") => {
                    column(eng, c).is_some()
                }
                _ => pure_function(&up, args.len()) && args.iter().flatten().all(|a| rowless(eng, a, d)),
            }
        }
        _ => false,
    }
}

/// `e` with each variable of `known` written where it is read, in the filter context it is defined in; `None`: one
/// is read elsewhere.
pub(super) fn bounds_written(e: &Expr, known: &[(String, Expr)], depth: usize) -> Option<Expr> {
    let d = depth.saturating_add(1);
    if d > MAX_EXPR_DEPTH {
        return None;
    }
    if !known.iter().any(|(n, _)| names_variable(e, n, 0)) {
        return Some(e.clone());
    }
    let mut out = e.clone();
    match &mut out {
        Expr::Name { name, .. } => {
            let of = known.iter().rev().find(|(n, _)| n.eq_ignore_ascii_case(name));
            return of.map(|(_, x)| x.clone());
        }
        Expr::Unary { operand, .. } => **operand = bounds_written(operand, known, d)?,
        Expr::Binary { lhs, rhs, .. } => {
            **lhs = bounds_written(lhs, known, d)?;
            **rhs = bounds_written(rhs, known, d)?;
        }
        Expr::Call { name, args, .. } => {
            let up = name.to_ascii_uppercase();
            // (what the filters of a `CALCULATE` or of a `FILTER` are over sees others)
            let kept = usize::from(up == "CALCULATE" || up == "FILTER");
            if kept == 0 && up != "DIVIDE" && !pure_function(&up, args.len()) {
                return None;
            }
            for (i, a) in args.iter_mut().enumerate() {
                let Some(x) = a else {
                    continue;
                };
                if i < kept && known.iter().any(|(n, _)| names_variable(x, n, 0)) {
                    return None;
                }
                *a = Some(bounds_written(x, known, d)?);
            }
        }
        _ => return None,
    }
    Some(out)
}

/// Whether a table of the model is named in `e`, or all of them are.
fn names_table(eng: &mut Engine<'_, '_>, e: &Expr, t: TabId, depth: usize) -> bool {
    let d = depth.saturating_add(1);
    if d > MAX_EXPR_DEPTH {
        return true;
    }
    match e {
        Expr::Name { name, .. } => eng.table_id(name) == Some(t),
        Expr::Column { table, name, .. } => match table.as_deref() {
            Some(of) => eng.measure_def(Some(of), name).is_some() || eng.table_id(of) == Some(t),
            None => true,
        },
        Expr::Call { args, .. } if args.iter().all(Option::is_none) => true,
        _ => inside(e).into_iter().any(|x| names_table(eng, x, t, d)),
    }
}

impl<'e> Upto<'e> {
    /// `e` read as such a filter; `None`: it is another one.
    fn of(eng: &mut Engine<'_, '_>, e: &'e Expr, at: &At) -> Option<Upto<'e>> {
        let (among, cond) = match call(e) {
            Some((up, [Some(src), Some(cond)])) if up == "FILTER" => (Some(src), cond),
            Some((up, _)) if up != "AND" => return None,
            _ => (None, e),
        };
        let mut conds = Vec::new();
        Self::compared(eng, cond, &mut conds, 0)?;
        let table = eng.col_table(conds.first()?.column).ok()?;
        if conds.iter().any(|c| eng.col_table(c.column).ok() != Some(table)) {
            return None;
        }
        // (a filter that is the same in every cell is none of ours)
        let told = |x: &Expr| at.names.in_expr(x) || super::reads_data(x, &at.names.env, 0);
        if !conds.iter().any(|c| told(c.bound)) {
            return None;
        }
        let (mut whole, mut selected) = (false, false);
        if let Some(src) = among {
            let (up, args) = call(src)?;
            selected = match up.as_str() {
                "ALL" => false,
                "ALLSELECTED" => true,
                _ => return None,
            };
            if let [Some(Expr::Name { name, .. })] = args {
                let variable = at.names.env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name));
                if variable || eng.table_id(name) != Some(table) {
                    return None;
                }
                whole = true;
            } else {
                let mut cols = Vec::new();
                for a in args {
                    cols.push(column(eng, a.as_ref()?)?);
                }
                let of_table = cols.iter().all(|c| eng.col_table(*c).ok() == Some(table));
                if !of_table || conds.iter().any(|c| !cols.contains(&c.column)) {
                    return None;
                }
            }
        }
        Some(Upto {
            among,
            selected,
            whole,
            table,
            conds,
        })
    }

    /// The comparisons `e` joins by `&&`.
    fn compared(
        eng: &mut Engine<'_, '_>,
        e: &'e Expr,
        out: &mut Vec<Compared<'e>>,
        depth: usize,
    ) -> Option<()> {
        let d = depth.saturating_add(1);
        if d > MAX_EXPR_DEPTH {
            return None;
        }
        match e {
            Expr::Binary { op, lhs, rhs, .. } if op == "&&" => {
                Self::compared(eng, lhs, out, d)?;
                Self::compared(eng, rhs, out, d)
            }
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("AND") => {
                let [Some(a), Some(b)] = args.as_slice() else {
                    return None;
                };
                Self::compared(eng, a, out, d)?;
                Self::compared(eng, b, out, d)
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let (straight, back) = turned(op)?;
                let (column, op, bound) = match (column(eng, lhs), column(eng, rhs)) {
                    (Some(c), None) => (c, straight, &**rhs),
                    (None, Some(c)) => (c, back, &**lhs),
                    _ => return None,
                };
                if !rowless(eng, bound, 0) {
                    return None;
                }
                out.push(Compared { column, op, bound });
                Some(())
            }
            _ => None,
        }
    }

    /// The columns compared, each once.
    fn columns(&self) -> Vec<ColId> {
        let of: BTreeSet<ColId> = self.conds.iter().map(|c| c.column).collect();
        of.into_iter().collect()
    }

    /// The filter with values in the place of its bounds: the rows whose columns `cols` are `values`.
    fn written(&self, values: &[(ColId, f64)], e: &Expr, eng: &Engine<'_, '_>) -> Option<Expr> {
        let span = e.span();
        let mut cond: Option<Expr> = None;
        for (c, x) in values {
            let info = eng.cols.get(*c)?;
            let table = eng.tabs.get(info.table)?.name.clone();
            let one = Expr::Binary {
                op: "=".into(),
                lhs: Box::new(Expr::Column {
                    table: Some(table),
                    table_span: None,
                    name: info.name.clone(),
                    variation: None,
                    span,
                }),
                rhs: Box::new(Expr::Number {
                    text: format!("{x}"),
                    span,
                }),
                span,
            };
            cond = Some(match cond {
                None => one,
                Some(before) => Expr::Binary {
                    op: "&&".into(),
                    lhs: Box::new(before),
                    rhs: Box::new(one),
                    span,
                },
            });
        }
        let cond = cond?;
        Some(match self.among {
            None => cond,
            Some(src) => Expr::Call {
                name: "FILTER".into(),
                name_span: span,
                args: vec![Some(src.clone()), Some(cond)],
                span,
            },
        })
    }
}

/// The numbers of a column at each place of the axis.
struct Beside {
    column: ColId,
    values: Vec<Option<f64>>,
}

impl Engine<'_, '_> {
    /// `CALCULATE(args)` in every cell when one of its filters is a condition on the rows of a table against
    /// values of the cell; [`Halt::Leave`]: something else.
    pub(in super::super) fn upto_node(
        &mut self,
        args: &[Option<Expr>],
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Node> {
        if at.row.is_some() || !at.level.rows.is_empty() || !at.level.fc.untold.is_empty() {
            return Err(Halt::Leave);
        }
        let body = arg(args, 0).ok_or(Halt::Leave)?;
        let mut found: Option<(Upto<'_>, &Expr)> = None;
        let mut others: Vec<&Expr> = Vec::new();
        for a in args.iter().skip(1).flatten() {
            match (Upto::of(self, a, at), &found) {
                (Some(u), None) => found = Some((u, a)),
                (Some(_), Some(_)) => return Err(Halt::Leave),
                (None, _) => others.push(a),
            }
        }
        let (upto, written) = found.ok_or(Halt::Leave)?;
        if let Some((agg, _)) = self.direct_agg(body, &at.names.env, 0)
            && super::listed(agg)
        {
            return Err(Halt::Leave);
        }
        // (the rows of a table that has one row of another for each: its filter is one on that one too)
        let led = |r: &Rel| (r.from_t == upto.table && r.to_one) || (r.to_t == upto.table && r.from_one);
        if upto.whole && self.rels.iter().any(led) {
            return Err(Halt::Leave);
        }
        let (axis, apart) = self.axis_of(&upto)?;
        let around = self.seen_places(axis, MAX_NUMBER, at, cells)?;
        for f in &others {
            if !self.same_for_all(f, &around, at)? {
                return Err(Halt::Leave);
            }
        }
        // (what it goes back to under the days of each cell is of each cell)
        if self.shadow && self.reads_shown(body, 0, &mut std::collections::HashSet::new()) {
            return Err(Halt::Leave);
        }
        let beside = self.beside(&upto, &around.calendar, apart)?;
        let kept = Rc::new(self.kept_places(&upto, &around.calendar, &beside, at, cells)?);
        let inner = self.under(&upto, written, &others, kept, &beside, &around, at, cells)?;
        let node = self.over_days(body, &inner, &at.deeper(), cells)?;
        hit();
        Ok(node)
    }

    /// The days that one of the filters of `CALCULATE(args)` keeps up to a day of those `around` tells, the other
    /// filters, and whether it stands for the whole table; `None`: no filter does.
    #[expect(clippy::type_complexity, reason = "the parts of a CALCULATE")]
    pub(super) fn days_upto<'e>(
        &mut self,
        args: &'e [Option<Expr>],
        around: &Around,
        at: &At,
    ) -> Done<Option<(Rc<Spans>, Vec<&'e Expr>, bool)>> {
        let mut found: Option<Upto<'_>> = None;
        let mut others: Vec<&Expr> = Vec::new();
        for a in args.iter().skip(1).flatten() {
            match (Upto::of(self, a, at), &found) {
                (Some(u), None) => found = Some(u),
                (Some(_), Some(_)) => return Err(Halt::Leave),
                (None, _) => others.push(a),
            }
        }
        let Some(upto) = found else {
            return Ok(None);
        };
        // (such a filter then replaces every other one on the table, as a period does)
        let cal = &around.calendar;
        if upto.selected || upto.columns() != [cal.column] || !self.is_date_key(cal.column) {
            return Err(Halt::Leave);
        }
        if upto.conds.iter().any(|c| at.names.in_expr(c.bound)) {
            return Err(Halt::Leave);
        }
        let shown = self.shown_days(around)?;
        let keys = &shown.keys;
        let every = self.every_place(cal)?;
        self.tick(keys.count.saturating_mul(upto.conds.len()))?;
        let mut out = Spans::new(keys, &shown.pos);
        for k in 0..keys.count {
            let day = |p: u32| cal.value.get(p as usize).copied();
            let ends = shown.ends(k);
            let ends = ends.and_then(|(a, b)| Some((day(a)?, day(b)?)));
            let mut runs: Vec<Run> = vec![every];
            for c in &upto.conds {
                let bound = self
                    .ends_written(c.bound, cal.column, ends, 0)
                    .ok_or(Halt::Leave)?;
                let x = number(&self.same_value(&bound, at)?)?;
                let mut next = Vec::with_capacity(runs.len());
                common(&runs, &[places(&cal.value, c.op, x)], &mut next);
                runs = next;
            }
            out.push(&mut runs);
        }
        Ok(Some((Rc::new(out), others, upto.whole)))
    }

    /// `e` with the first and the last day `ends` of `column` written where it asks for them (`None`: no day is
    /// seen); `None`: it asks for something else.
    fn ends_written(
        &mut self,
        e: &Expr,
        column: ColId,
        ends: Option<(f64, f64)>,
        depth: usize,
    ) -> Option<Expr> {
        let d = depth.saturating_add(1);
        if d > MAX_EXPR_DEPTH {
            return None;
        }
        let mut out = e.clone();
        match &mut out {
            Expr::Unary { operand, .. } => **operand = self.ends_written(operand, column, ends, d)?,
            Expr::Binary { lhs, rhs, .. } => {
                **lhs = self.ends_written(lhs, column, ends, d)?;
                **rhs = self.ends_written(rhs, column, ends, d)?;
            }
            Expr::Call { name, args, span, .. } => {
                let first = match name.to_ascii_uppercase().as_str() {
                    "MIN" => Some(true),
                    "MAX" => Some(false),
                    "SELECTEDVALUE" => return None,
                    _ => None,
                };
                if let (Some(first), [Some(x)]) = (first, args.as_slice())
                    && let Some(c) = super::column(self, x)
                {
                    if c != column {
                        return None;
                    }
                    let Some((lo, hi)) = ends else {
                        return Some(Expr::Call {
                            name: "BLANK".into(),
                            name_span: *span,
                            args: Vec::new(),
                            span: *span,
                        });
                    };
                    return Some(Expr::Date {
                        text: String::new(),
                        serial: if first { lo } else { hi },
                        span: *span,
                    });
                }
                for a in args.iter_mut().flatten() {
                    *a = self.ends_written(a, column, ends, d)?;
                }
            }
            _ => {}
        }
        Some(out)
    }

    /// The column of the days that `FILTER(ALL(…), condition)` or a condition (`e`) compares, or the key of their table when it
    /// compares others alone, for the scan made before those it serves ([`Engine::read_period_first`]).
    pub(in crate::preview::general::storage) fn compared_axis(&mut self, e: &Expr) -> Option<ColId> {
        let cond = match call(e) {
            None => e,
            Some((up, [Some(src), Some(cond)])) if up == "FILTER" => {
                let (among, _) = call(src)?;
                matches!(among.as_str(), "ALL" | "ALLSELECTED").then_some(cond)?
            }
            Some(_) => return None,
        };
        let mut conds = Vec::new();
        Upto::compared(self, cond, &mut conds, 0)?;
        let literal = |e: &Expr| matches!(e, Expr::Number { .. } | Expr::Date { .. });
        if conds.iter().all(|c| literal(c.bound)) {
            return None;
        }
        if let Some(c) = conds.iter().find(|c| self.is_date_key(c.column)) {
            return Some(c.column);
        }
        let t = self.col_table(conds.first()?.column).ok()?;
        let key = self.key_of(t)?;
        self.is_date_key(key).then_some(key)
    }

    /// The column of table `t` that the rows of others are told by.
    fn key_of(&self, t: TabId) -> Option<ColId> {
        let to = |r: &&Rel| r.to_t == t && r.to_one && r.active;
        self.rels.iter().find(to).map(|r| r.to)
    }

    /// The column the rows are followed by, and whether it has to tell them apart.
    fn axis_of(&mut self, upto: &Upto<'_>) -> Done<(ColId, bool)> {
        let cols = upto.columns();
        if let ([one], false) = (cols.as_slice(), upto.whole && upto.selected) {
            return Ok((*one, false));
        }
        Ok((self.key_of(upto.table).ok_or(Halt::Leave)?, true))
    }

    /// The other columns compared, at each place of the axis; `apart`: a row for each place.
    fn beside(&mut self, upto: &Upto<'_>, cal: &Calendar, apart: bool) -> Done<Vec<Beside>> {
        let mut out = Vec::new();
        if !apart {
            return Ok(out);
        }
        let days = self.col(cal.column)?;
        let mut row = vec![None; cal.len()];
        self.tick(days.codes.len())?;
        for (r, code) in days.codes.iter().enumerate() {
            let p = cal.place.get(*code as usize).copied().ok_or(Halt::Leave)?;
            let of = row.get_mut(p as usize).filter(|_| p > 0).ok_or(Halt::Leave)?;
            if of.replace(r).is_some() {
                return Err(Halt::Leave);
            }
        }
        // (a value no row holds)
        if row.iter().skip(1).any(Option::is_none) {
            return Err(Halt::Leave);
        }
        for c in upto.columns().into_iter().filter(|c| *c != cal.column) {
            let d = self.col(c)?;
            let nums = self.nums(c)?;
            self.tick(cal.len())?;
            let mut values = Vec::with_capacity(cal.len());
            for r in &row {
                values.push(match r {
                    None => None,
                    Some(r) => {
                        let code = d.codes.get(*r).ok_or(Halt::Leave)?;
                        match nums.get(code as usize).copied().ok_or(Halt::Leave)? {
                            None if code != 0 => return Err(Halt::Leave),
                            Some(x) if !x.is_finite() || x.abs() >= MAX_NUMBER => return Err(Halt::Leave),
                            x => x,
                        }
                    }
                });
            }
            out.push(Beside { column: c, values });
        }
        Ok(out)
    }

    /// The places the condition keeps in each context its bounds can see.
    fn kept_places(
        &mut self,
        upto: &Upto<'_>,
        cal: &Calendar,
        beside: &[Beside],
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Spans> {
        let mut pos: Vec<usize> = Vec::new();
        let mut slots = BTreeSet::new();
        for c in &upto.conds {
            pos.extend(self.touched(c.bound, false, at)?);
            slots_of(c.bound, at, cells, &mut slots, 0)?;
        }
        pos.sort_unstable();
        pos.dedup();
        let keys = self.keys(&pos, cells)?;
        let mut given = self.given_trees(slots, at, cells)?;
        let mut bounds = Vec::with_capacity(upto.conds.len());
        for c in &upto.conds {
            bounds.push(self.node(c.bound, &at.deeper(), cells)?);
        }
        let shown = match upto.selected {
            true => Some(self.shown_places(cal, &at.level.fc)?),
            false => None,
        };
        let own = own_values(&given, cells);
        let made = self.kept_by(
            upto,
            cal,
            beside,
            shown,
            (&keys, &pos),
            (&mut given, &mut bounds),
            cells,
        );
        put_back(own, cells);
        made
    }

    /// [`Engine::kept_places`] by the trees `given` of the variables and `bounds` of the bounds.
    #[expect(clippy::too_many_arguments, reason = "the parts of a condition")]
    fn kept_by(
        &mut self,
        upto: &Upto<'_>,
        cal: &Calendar,
        beside: &[Beside],
        shown: Option<Vec<Run>>,
        (keys, pos): (&Rc<Keys>, &[usize]),
        (given, bounds): (&mut [(usize, Node)], &mut [Node]),
        cells: &mut Cells<'_>,
    ) -> Done<Spans> {
        let every = self.every_place(cal)?;
        let mut out = Spans::new(keys, pos);
        // what one bound keeps of a column beside the axis, once for each value of it
        let mut known: HashMap<(usize, Option<u64>), Rc<Vec<Run>>> = HashMap::new();
        let mut read = 0usize;
        for k in 0..keys.count {
            let i = keys.a_cell(k).ok_or(Halt::Leave)?;
            self.given_in(given, cells, i)?;
            let mut runs: Vec<Run> = match &shown {
                Some(s) => s.clone(),
                None => vec![every],
            };
            for (n, (c, node)) in upto.conds.iter().zip(bounds.iter_mut()).enumerate() {
                let x = number(&self.cell(node, cells, i)?)?;
                let mut next = Vec::with_capacity(runs.len());
                if c.column == cal.column {
                    common(&runs, &[places(&cal.value, c.op, x)], &mut next);
                } else {
                    let id = (n, x.map(f64::to_bits));
                    let of = match known.get(&id) {
                        Some(of) => Rc::clone(of),
                        None => {
                            let b = beside.iter().find(|b| b.column == c.column);
                            let b = b.ok_or(Halt::Leave)?;
                            let of = Rc::new(runs_of(b.values.iter().map(|v| holds(*v, c.op, x))));
                            read = read.saturating_add(cal.len());
                            known.insert(id, Rc::clone(&of));
                            of
                        }
                    };
                    read = read.saturating_add(of.len());
                    common(&runs, &of, &mut next);
                }
                runs = next;
            }
            read = read.saturating_add(runs.len());
            if read > cells.combos.len().saturating_mul(bound(PLACES_PER_CELL, 1)) {
                return Err(Halt::Leave);
            }
            out.push(&mut runs);
        }
        self.tick(read.saturating_add(keys.count))?;
        Ok(out)
    }

    /// The places of the values `ALL` gives: the blank is one when a row holds it, or the row of the facts without a
    /// day does, which a role may hide.
    fn every_place(&mut self, cal: &Calendar) -> Done<Run> {
        let days = self.col(cal.column)?;
        let blank = self.has_blank_row(cal.table)? || self.blank_code_kept(&days)?;
        Ok((u32::from(!blank), small(cal.len())))
    }

    /// The places of the values that the outer filters leave.
    fn shown_places(&mut self, cal: &Calendar, fc: &super::FCtx) -> Done<Vec<Run>> {
        let outer = self.back_of(fc);
        Self::check_told(&outer, None)?;
        if outer.filters.is_empty() {
            return Ok(vec![self.every_place(cal)?]);
        }
        let mut shown = vec![false; cal.len()];
        for code in self.values_codes(&outer, cal.column, true)? {
            let p = cal.place.get(code as usize).copied().ok_or(Halt::Leave)?;
            *shown.get_mut(p as usize).ok_or(Halt::Leave)? = true;
        }
        Ok(runs_of(shown.into_iter()))
    }

    /// What the expression of the `CALCULATE` sees: the evaluator's own context for one cell, the cell's own
    /// filters and the condition's taken out of it.
    #[expect(clippy::too_many_arguments, reason = "what a filter context is made of")]
    fn under(
        &mut self,
        upto: &Upto<'_>,
        e: &Expr,
        others: &[&Expr],
        kept: Rc<Spans>,
        beside: &[Beside],
        around: &Around,
        at: &At,
        cells: &Cells<'_>,
    ) -> Done<Around> {
        let cal = &around.calendar;
        // a cell that keeps a value, and that value
        let one = (0..kept.keys.count).find_map(|k| kept.ends(k).map(|(p, _)| (k, p)));
        let (k, p) = one.ok_or(Halt::Leave)?;
        let i = kept.keys.a_cell(k).ok_or(Halt::Leave)?;
        let mut values = Vec::new();
        for c in upto.columns() {
            let x = match beside.iter().find(|b| b.column == c) {
                Some(b) => b.values.get(p as usize).copied().flatten(),
                None => cal.value.get(p as usize).copied(),
            };
            values.push((c, x.ok_or(Halt::Leave)?));
        }
        let written = upto.written(&values, e, self).ok_or(Halt::Leave)?;
        let mut filters: Vec<&Expr> = others.to_vec();
        filters.push(&written);
        let before: Vec<Arc<Vec<ColId>>> = at.level.fc.filters.iter().map(|f| Arc::clone(&f.cols)).collect();
        let (mut made, own) = self.in_cell(at, cells, i, |eng, s, own| {
            Ok((eng.calc_ctx_with(&filters, Vec::new(), s)?, own.to_vec()))
        })?;
        if !made.untold.is_empty() {
            return Err(Halt::Leave);
        }
        // the one filter on the table that was not there
        let known = |f: &super::Filter| before.iter().chain(&own).any(|c| Arc::ptr_eq(c, &f.cols));
        let new: Vec<usize> = (0..made.filters.len())
            .filter(|i| {
                made.filters
                    .get(*i)
                    .is_some_and(|f| f.table == upto.table && !known(f))
            })
            .collect();
        let [new] = new.as_slice() else {
            return Err(Halt::Leave);
        };
        let removed = made.filters.remove(*new);
        let mut axes = Vec::new();
        for ((c, p), cols) in at.level.axes.iter().zip(&own) {
            if let Some(k) = made.filters.iter().position(|f| Arc::ptr_eq(&f.cols, cols)) {
                // (a month left beside another month's days)
                if around.dates.iter().any(|(_, q)| q == p) {
                    return Err(Halt::Leave);
                }
                made.filters.remove(k);
                axes.push((*c, *p));
            }
        }
        axes.sort_unstable_by_key(|(_, p)| *p);
        Ok(Around {
            day_at: around.day_at,
            sliced: around.sliced,
            slicer: Rc::clone(&around.slicer),
            calendar: Rc::clone(cal),
            seen: kept,
            told: false,
            fc: made,
            axes,
            dates: Vec::new(),
            blank_unsure: false,
            stands: removed.cols.as_slice() != [cal.column],
            long: true,
        })
    }

    /// Whether the filters `args` of a `CALCULATE` leave the days of `around` as they are.
    pub(super) fn leaves_days(&mut self, args: &[Option<Expr>], around: &Around) -> bool {
        !around.stands
            || !args
                .iter()
                .skip(1)
                .flatten()
                .any(|a| names_table(self, a, around.calendar.table, 0))
    }
}

impl Engine<'_, '_> {
    /// The value of `e`, which may name variables that depend on the cell, in every cell.
    pub(in super::super) fn told_values(&mut self, e: &Expr, at: &At, cells: &mut Cells<'_>) -> Done<Vec<V>> {
        let mut slots = BTreeSet::new();
        slots_of(e, at, cells, &mut slots, 0)?;
        let given = self.given_trees(slots, at, cells)?;
        self.told_with(given, e, at, cells)
    }

    /// [`Engine::told_values`], the variables given in other contexts than that of `e` too: a row iterated
    /// around the `CALCULATE` that makes it a filter.
    pub(in super::super) fn values_everywhere(
        &mut self,
        e: &Expr,
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Vec<V>> {
        let mut slots = BTreeSet::new();
        slots_of(e, at, cells, &mut slots, 0)?;
        let mut given = Vec::with_capacity(slots.len());
        for k in slots {
            // (one of the cell around the rows iterated: its values are listed)
            if let Some((vals, pos)) = cells.fixed.get(&k) {
                given.push((k, Node::Lookup(Rc::clone(vals), *pos)));
                continue;
            }
            let (of, there) = cells.given.get(k).cloned().ok_or(Halt::Leave)?;
            given.push((k, self.node(&of, &there, cells)?));
        }
        self.told_with(given, e, at, cells)
    }

    /// The value of `e` in every cell, `given` the trees of its variables.
    fn told_with(
        &mut self,
        mut given: Vec<(usize, Node)>,
        e: &Expr,
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Vec<V>> {
        let mut node = self.node(e, at, cells)?;
        let own: Vec<(usize, V)> = own_values(&given, cells);
        let made = self.told_by(&mut given, &mut node, cells);
        put_back(own, cells);
        made
    }

    fn told_by(
        &mut self,
        given: &mut [(usize, Node)],
        node: &mut Node,
        cells: &mut Cells<'_>,
    ) -> Done<Vec<V>> {
        let n = cells.combos.len();
        self.tick(n)?;
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            self.given_in(given, cells, i)?;
            out.push(self.cell(node, cells, i)?);
        }
        Ok(out)
    }

    /// The trees of the variables `slots`, in the order they were given: one may name those before it.
    fn given_trees(
        &mut self,
        slots: BTreeSet<usize>,
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Vec<(usize, Node)>> {
        let mut given = Vec::with_capacity(slots.len());
        for k in slots {
            let (e, there) = cells.given.get(k).ok_or(Halt::Leave)?;
            let (e, there) = (Rc::clone(e), there.clone());
            if !Rc::ptr_eq(&there.level, &at.level) || there.row.is_some() {
                return Err(Halt::Leave);
            }
            given.push((k, self.node(&e, &there, cells)?));
        }
        Ok(given)
    }

    /// Gives the variables their values in cell `i`.
    fn given_in(&mut self, given: &mut [(usize, Node)], cells: &mut Cells<'_>, i: usize) -> Done<()> {
        for (slot, node) in given {
            let v = self.cell(node, cells, i)?;
            *cells.slots.get_mut(*slot).ok_or(Halt::Leave)? = v;
        }
        Ok(())
    }
}

/// The values the variables `given` have now: the cell being evaluated may be the one that asks.
fn own_values(given: &[(usize, Node)], cells: &Cells<'_>) -> Vec<(usize, V)> {
    let of = |(k, _): &(usize, Node)| Some((*k, cells.slots.get(*k)?.clone()));
    given.iter().filter_map(of).collect()
}

fn put_back(own: Vec<(usize, V)>, cells: &mut Cells<'_>) {
    for (k, v) in own {
        if let Some(slot) = cells.slots.get_mut(k) {
            *slot = v;
        }
    }
}

/// Adds to `out` the variables `e` needs, whose values differ from cell to cell, and those they need.
fn slots_of(e: &Expr, at: &At, cells: &Cells<'_>, out: &mut BTreeSet<usize>, depth: usize) -> Done<()> {
    let d = depth.saturating_add(1);
    if d > MAX_EXPR_DEPTH {
        return Err(Halt::Leave);
    }
    if let Expr::Name { name, .. } = e
        && let Some((k, _)) = at.names.slot(name)
        && out.insert(*k)
        && !cells.fixed.contains_key(k)
    {
        let (of, there) = cells.given.get(*k).ok_or(Halt::Leave)?;
        slots_of(of, there, cells, out, d)?;
    }
    for x in inside(e) {
        slots_of(x, at, cells, out, d)?;
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// The measures computed so on this thread, for the tests.
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(in crate::preview::general) fn upto_hits() -> usize {
    HITS.with(std::cell::Cell::get)
}

fn hit() {
    #[cfg(test)]
    HITS.with(|h| h.set(h.get().saturating_add(1)));
}
