//! The rows of each cell in the order of a column (`docs/storage-engine.md`, "The rows of a cell in
//! order"; G643): the next call of the same person, the last report of each task.
//! Role: evaluate measure cell (fast-path)
//!
//! `CALCULATE(MIN(Stay[Admitted]), ALLEXCEPT(Stay, Stay[Patient]), Stay[Admitted] > Out)`, `Out` a value of
//! the cell, keeps other rows in every cell: a filter context, and a scan, for each. The cells
//! differ by the bound alone. So one scan is grouped by what else tells them apart (the patient) and by the
//! column compared, the groups of each patient are put in the order of that column, and a cell
//! finds the groups between its bounds by bisection. Counts and exact sums are read as the difference
//! of two running totals; the least and the greatest from the ends; anything else folds the groups
//! between the bounds.
//!
//! `MAXX(TOPN(1, Report, Report[Day], DESC), Report[Done])` is the last group of the same list.
//!
//! What a bound is compared with has to be numbers or dates; texts and booleans, a second column
//! compared, a comparison that is not of a column with a value: the cells are evaluated as
//! before ([`Halt::Leave`]).

use std::collections::{HashMap, HashSet};
use std::hash::BuildHasherDefault;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use bicraft_dax::ast::Expr;

use super::super::super::onerow::Order;
use super::super::super::{Filter, Mix, arg, keyword, need, num};
use super::super::{Acc, RelKey, numbered, rel_key};
use super::{
    Agg, At, Calc, Cells, ColData, ColId, Done, Engine, Entry, FCtx, FKind, Halt, Level, Lut, Node, TabId, V,
    literal,
};
use crate::preview::currency;

/// How a value is compared with the column's, the column at the left.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Below,
    UpTo,
    Equal,
    From,
    Above,
}

impl Op {
    fn of(op: &str) -> Option<Op> {
        Some(match op {
            "<" => Op::Below,
            "<=" => Op::UpTo,
            "=" => Op::Equal,
            ">=" => Op::From,
            ">" => Op::Above,
            _ => return None,
        })
    }

    fn turned(self) -> Op {
        match self {
            Op::Below => Op::Above,
            Op::UpTo => Op::From,
            Op::Equal => Op::Equal,
            Op::From => Op::UpTo,
            Op::Above => Op::Below,
        }
    }
}

/// What is computed over the rows between the bounds.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Asked {
    agg: Agg,
    c: ColId,
    /// The column compared, or the order `TOPN` takes the rows in.
    on: ColId,
    /// Of the rows with the greatest (`true`) or the least value of `on` alone.
    end: Option<bool>,
}

/// What groups in order are the same for: what is asked, the cells' columns, the filters and the
/// relationships.
#[derive(PartialEq, Eq, Hash)]
pub(super) struct Same(Asked, Vec<(ColId, usize)>, Vec<u64>, RelKey);

/// The conditions of a `CALCULATE` with a value of each cell.
pub(super) struct Bounds {
    pub(super) asked: Asked,
    ops: Vec<(Op, Node)>,
    /// The column compared holds a blank, which has another place beside a bound than for `TOPN`.
    blanks: bool,
    /// The columns whose other filters they replace.
    pub(super) replaces: Option<HashSet<ColId>>,
}

/// The groups of each combination of the cells' codes, in the order of a column (see the module's
/// notes).
pub(super) struct Within {
    asked: Asked,
    d: Arc<ColData>,
    entry: Arc<Entry>,
    /// The cells' columns: how many codes each has, and its position in a combination.
    axes: Vec<(usize, usize)>,
    /// Where the groups of each combination are among `places`.
    at: Found,
    /// The groups' places in the order, and their numbers in the scan.
    places: Vec<u32>,
    groups: Vec<u32>,
    ready: Ready,
}

/// The groups of each combination, from the first one to past the last: by the combination's number, or where
/// these are far more than the groups, by a hash of it.
enum Found {
    Each(Vec<(u32, u32)>),
    Hashed(HashMap<u64, (u32, u32), BuildHasherDefault<Mix>>),
}

impl Found {
    fn get(&self, key: u64) -> Option<(u32, u32)> {
        match self {
            Found::Each(v) => v.get(usize::try_from(key).ok()?).copied(),
            Found::Hashed(m) => m.get(&key).copied(),
        }
    }

    fn all(&self) -> Box<dyn Iterator<Item = &(u32, u32)> + '_> {
        match self {
            Found::Each(v) => Box::new(v.iter()),
            Found::Hashed(m) => Box::new(m.values()),
        }
    }
}

/// What is known of the groups before a cell asks.
enum Ready {
    /// The sum and the count of all the groups before each.
    Sums(Vec<(i128, u64)>),
    /// The least (or greatest) rank from the first group of the combination up to each, and from each to
    /// its last one.
    Best(Vec<u32>, Vec<u32>),
    Nothing,
}

/// No value among the groups.
const NO_RANK: u32 = u32::MAX;

impl Engine<'_, '_> {
    /// `CALCULATE(…)` (`e`) with conditions that differ from cell to cell.
    pub(super) fn within_node(&mut self, e: &Expr, at: &At, cells: &mut Cells<'_>) -> Done<Node> {
        let Expr::Call {
            name,
            name_span,
            args,
            span,
        } = e
        else {
            return Err(Halt::Leave);
        };
        let body = need(args, 0, "CALCULATE")?;
        let picked = self.at_end(body, at);
        let mut on = picked.map(|p| p.on);
        let mut ops: Vec<(Op, Expr)> = Vec::new();
        let mut kept = vec![Some(body.clone())];
        let mut replaces = false;
        for a in args.iter().skip(1).flatten() {
            let seen = self.touched(a, true, at)?;
            let few = self.few_keys(&seen, &at.level, cells);
            if few.is_ok_and(|k| k.count <= super::MANY_CONTEXTS) {
                kept.push(Some(a.clone()));
                continue;
            }
            let (inner, keep) = match a {
                Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("KEEPFILTERS") => {
                    (need(args, 0, "KEEPFILTERS")?, true)
                }
                a => (a, false),
            };
            self.compared(inner, &mut on, &mut ops, 0)?;
            replaces |= !keep;
        }
        let on = on.filter(|_| !ops.is_empty()).ok_or(Halt::Leave)?;
        let asked = match picked {
            Some(p) => p,
            None => {
                let (agg, c) = self.direct_agg(body, &at.names.env, 0).ok_or(Halt::Leave)?;
                Asked {
                    agg,
                    c,
                    on,
                    end: None,
                }
            }
        };
        // the column's other filters go, as a condition on it replaces them
        let replaces = match replaces {
            false => None,
            true if self.is_date_key(on) => Some(self.table_cols(self.col_table(on)?).into_iter().collect()),
            true => Some(HashSet::from([on])),
        };
        let mut nodes = Vec::with_capacity(ops.len());
        for (op, value) in &ops {
            nodes.push((*op, self.node(value, at, cells)?));
        }
        let e = Expr::Call {
            name: name.clone(),
            name_span: *name_span,
            args: kept,
            span: *span,
        };
        let mut calc = self.calc_of(e, at, cells)?;
        calc.bounds = Some(Box::new(Bounds {
            asked,
            ops: nodes,
            blanks: asked.end.is_some() && {
                let d = self.col(on)?;
                self.blank_code_kept(&d)?
            },
            replaces,
        }));
        hit();
        Ok(Node::Calc(Box::new(calc)))
    }

    /// Adds the comparisons `e` is made of to `ops`, all of one column (`on`).
    fn compared(
        &mut self,
        e: &Expr,
        on: &mut Option<ColId>,
        ops: &mut Vec<(Op, Expr)>,
        depth: usize,
    ) -> Done<()> {
        if depth > super::MAX_EXPR_DEPTH {
            return Err(Halt::Leave);
        }
        let Expr::Binary { op, lhs, rhs, .. } = e else {
            return Err(Halt::Leave);
        };
        if op == "&&" {
            let d = depth.saturating_add(1);
            self.compared(lhs, on, ops, d)?;
            return self.compared(rhs, on, ops, d);
        }
        let op = Op::of(op).ok_or(Halt::Leave)?;
        let (col, value, op) = match (self.col_ref(lhs), self.col_ref(rhs)) {
            (Some(c), None) => (c, rhs, op),
            (None, Some(c)) => (c, lhs, op.turned()),
            _ => return Err(Halt::Leave),
        };
        // (a column beside it is the row's own, or that of the values filtered)
        if on.is_some_and(|x| x != col) || self.names_column(value, 0) {
            return Err(Halt::Leave);
        }
        *on = Some(col);
        ops.push((op, (**value).clone()));
        Ok(())
    }

    /// Whether `e` reads a column that no aggregation or measure turns into a value.
    fn names_column(&mut self, e: &Expr, depth: usize) -> bool {
        let d = depth.saturating_add(1);
        match e {
            _ if depth > super::MAX_EXPR_DEPTH => true,
            Expr::Column { table, name, .. } => self.measure_def(table.as_deref(), name).is_none(),
            Expr::Call { name, args, .. }
                if !super::pure_function(&name.to_ascii_uppercase(), args.len()) =>
            {
                false
            }
            _ => super::super::super::once::inside(e)
                .into_iter()
                .any(|x| self.names_column(x, d)),
        }
    }

    /// `e` as an aggregation of a column over the rows of a table with the greatest or the least value of
    /// another: `MAXX(TOPN(1, T, T[k], DESC), T[c])`.
    fn at_end(&mut self, e: &Expr, at: &At) -> Option<Asked> {
        let Expr::Call { name, args, .. } = e else {
            return None;
        };
        let agg = match name.to_ascii_uppercase().as_str() {
            "MAXX" => Agg::Max,
            "MINX" => Agg::Min,
            "SUMX" => Agg::Sum,
            "AVERAGEX" => Agg::Avg,
            _ => return None,
        };
        let [Some(Expr::Call { name, args: top, .. }), Some(body)] = args.as_slice() else {
            return None;
        };
        if !name.eq_ignore_ascii_case("TOPN") || !(3..=4).contains(&top.len()) {
            return None;
        }
        let one = literal(arg(top, 0)?).and_then(|v| num(&v).ok().flatten());
        let Expr::Name { name, .. } = arg(top, 1)? else {
            return None;
        };
        if one != Some(1.0) || at.names.env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
            return None;
        }
        let t = self.table_id(name)?;
        let last = match arg(top, 3).map(keyword) {
            None if top.len() == 3 => true,
            Some(Some(k)) if k == "DESC" || k == "ASC" => k == "DESC",
            _ => return None,
        };
        let (on, c) = (self.col_ref(arg(top, 2)?)?, self.col_ref(body)?);
        let own = self.col_table(on).ok()? == t && self.col_table(c).ok()? == t;
        own.then_some(Asked {
            agg,
            c,
            on,
            end: Some(last),
        })
    }

    /// `e`, an aggregation over the last rows of a table, in the cells' context.
    pub(super) fn end_node(&mut self, e: &Expr, at: &At, cells: &mut Cells<'_>) -> Done<Node> {
        let asked = self.at_end(e, at).ok_or(Halt::Leave)?;
        let (w, own) = self.within(asked, &at.level, cells)?;
        hit();
        Ok(Node::Within(w, own))
    }

    /// The places of `order` that `f` keeps, when they follow one another and `f` is on a column that the rows
    /// of a table give through the same column of theirs as the one ordered (`own`): `'Date'[Date] <= d`
    /// for the reports in the order of their day.
    fn places_kept(
        &mut self,
        f: &Filter,
        t: TabId,
        fc: &FCtx,
        own: &Lut,
        order: &Order,
    ) -> Done<Option<Range<u32>>> {
        let [x] = f.cols.as_slice() else {
            return Ok(None);
        };
        let holds = |code: u32| match &f.kind {
            FKind::Code(k) => Some(*k == code),
            FKind::Codes(a) => Some(a.get(code as usize).copied().unwrap_or(false)),
            _ => None,
        };
        let Some(l) = self.group_lut(fc, t, *x)?.filter(|l| l.col == own.col) else {
            return Ok(None);
        };
        let codes = self.col(own.col)?.values.len();
        self.tick(codes)?;
        // whether each place is kept
        let mut kept: Vec<Option<bool>> = vec![None; order.xs.len()];
        for code in 0..u32::try_from(codes).map_err(|_| Halt::Leave)? {
            let read = |l: &Lut| match &l.map {
                None => code,
                Some(m) => m.get(code as usize).copied().unwrap_or(0),
            };
            let Some(keep) = holds(read(&l)) else {
                return Ok(None);
            };
            let place = order.place.get(read(own) as usize).copied().ok_or(Halt::Leave)?;
            let slot = kept.get_mut(place as usize).ok_or(Halt::Leave)?;
            if slot.is_some_and(|k| k != keep) {
                return Ok(None);
            }
            *slot = Some(keep);
        }
        let first = kept.iter().position(|k| *k == Some(true));
        let last = kept.iter().rposition(|k| *k == Some(true));
        let (Some(first), Some(last)) = (first, last) else {
            return Ok(Some(0..0));
        };
        let end = last.saturating_add(1);
        if kept.get(first..end).is_none_or(|k| k.contains(&Some(false))) {
            return Ok(None);
        }
        let place = |p: usize| u32::try_from(p).map_err(|_| Halt::Leave);
        Ok(Some(place(first)?..place(end)?))
    }

    /// The groups `asked` needs at `level`, in order, and the places of that order its filters leave.
    pub(super) fn within(
        &mut self,
        asked: Asked,
        level: &Level,
        cells: &mut Cells<'_>,
    ) -> Done<(Rc<Within>, Option<Range<u32>>)> {
        let Asked { agg, c, on, end } = asked;
        let t = self.col_table(c)?;
        let lean = self.lean_level(level, t)?;
        let level = lean.as_ref().unwrap_or(level);
        let fc = &level.fc;
        let order = self.order_of(on, end.is_some())?.ok_or(Halt::Leave)?;
        let (n, d) = (self.rows(t)?, self.col(c)?);
        if end.is_some() && d.values.texts() {
            return Err(Halt::Leave);
        }
        let reach = self.reach(fc, t)?;
        let mut keys: Vec<(ColId, Arc<Lut>)> = Vec::new();
        let mut axes = Vec::new();
        let mut positions = Vec::new();
        for (g, p) in &level.axes {
            if !reach.get(self.col_table(*g)?).copied().unwrap_or(true) {
                continue;
            }
            let l = self
                .group_lut(fc, t, *g)?
                .filter(|_| *g != on)
                .ok_or(Halt::Leave)?;
            axes.push((l.card.max(1), *p));
            keys.push((*g, l));
            positions.push((*g, *p));
        }
        let own = self.group_lut(fc, t, on)?.ok_or(Halt::Leave)?;
        keys.push((on, Arc::clone(&own)));
        let mut base = Vec::with_capacity(fc.filters.len());
        let mut left: Option<Range<u32>> = None;
        for f in &fc.filters {
            if !reach.get(f.table).copied().unwrap_or(true) {
                continue;
            }
            // (another context keeps other places of the same order)
            match self.places_kept(f, t, fc, &own, &order)? {
                Some(r) => {
                    let all = left.get_or_insert(0..u32::MAX);
                    *all = all.start.max(r.start)..all.end.min(r.end);
                }
                None => base.push(f.clone()),
            }
        }
        let mut fps = Vec::with_capacity(base.len());
        for f in &base {
            fps.push(self.filter_fp(f)?);
        }
        let same = Same(asked, positions, fps, rel_key(fc));
        if let Some(w) = cells.ordered.get(&same) {
            return Ok((Rc::clone(w), left));
        }
        let entry = self
            .entry(agg, c, &d, t, n, fc, base.clone(), &keys)?
            .ok_or(Halt::Leave)?;
        self.hold(&entry, cells)?;
        // (a group whose rows are all blank is the last one too)
        let rows = match end {
            None => Arc::clone(&entry),
            Some(_) => {
                let counted = self.counted_col(t).ok_or(Halt::Leave)?;
                let data = self.col(counted)?;
                self.entry(Agg::CountRows, counted, &data, t, n, fc, base, &keys)?
                    .ok_or(Halt::Leave)?
            }
        };
        let count = match &rows.by {
            Some(by) => by.groups(),
            None => numbered::product(&rows.cards).ok_or(Halt::Leave)?,
        };
        self.tick(count)?;
        let _made = self.charge_bytes(
            &move || format!("the order of {count} groups"),
            count.saturating_mul(24),
        )?;
        // (a condition keeps values the column has: rows without a match have none of them, unless its table
        // has a blank row, which an inactive relationship does not give it)
        let blank = end.is_some() || {
            let compared = self.col(on)?;
            let of = self.col_table(on)?;
            self.blank_code_kept(&compared)? || self.has_blank_row(of)?
        };
        let mut work = numbered::Work::default();
        let mut codes = vec![0u32; keys.len()];
        let mut items: Vec<(u64, u32, u32)> = Vec::new();
        for g in 0..count {
            let held = match &rows.acc {
                Acc::Rows(v) => v.get(g).is_some_and(|k| *k > 0),
                Acc::Cur(s) | Acc::Int(s) | Acc::Real(_, s) => s.get(g).1 > 0,
                Acc::Ranks { seen, .. } => seen.get(g).copied().unwrap_or(false),
                _ => true,
            };
            if !held {
                continue;
            }
            rows.codes(g, &mut work, &mut codes);
            let (last, cell) = codes.split_last().ok_or(Halt::Leave)?;
            if *last == 0 && !blank {
                continue;
            }
            let key = key_of(axes.iter().zip(cell).map(|((card, _), c)| (*card, *c))).ok_or(Halt::Leave)?;
            let place = order.place.get(*last as usize).copied().ok_or(Halt::Leave)?;
            let g = match end {
                None => g,
                Some(_) => entry.group(&codes).ok_or(Halt::Leave)?,
            };
            items.push((key, place, u32::try_from(g).map_err(|_| Halt::Leave)?));
        }
        items.sort_unstable();
        let size = items
            .len()
            .saturating_mul(16)
            .saturating_add(items.len().saturating_mul(24));
        let what = move || format!("the groups of {count} in order");
        cells.charges.push(self.charge_bytes(&what, size)?);
        // (as many combinations as codes: a list of them is no larger than the groups)
        let most = axes.iter().try_fold(1usize, |n, (card, _)| n.checked_mul(*card));
        let mut at = match most.filter(|n| *n <= items.len().saturating_mul(4).max(1 << 10)) {
            Some(n) => Found::Each(vec![(0, 0); n]),
            None => Found::Hashed(HashMap::default()),
        };
        let mut from = 0usize;
        for part in items.chunk_by(|a, b| a.0 == b.0) {
            let to = from.saturating_add(part.len());
            let ends = (u32::try_from(from), u32::try_from(to));
            let (Some((key, _, _)), (Ok(from32), Ok(to32))) = (part.first(), ends) else {
                return Err(Halt::Leave);
            };
            match &mut at {
                Found::Each(v) => {
                    let slot = usize::try_from(*key).ok().and_then(|k| v.get_mut(k));
                    *slot.ok_or(Halt::Leave)? = (from32, to32);
                }
                Found::Hashed(m) => {
                    m.insert(*key, (from32, to32));
                }
            }
            from = to;
        }
        let groups: Vec<u32> = items.iter().map(|(_, _, g)| *g).collect();
        let ready = match end {
            None => ready(agg, &entry.acc, &groups, &at),
            Some(_) => Ready::Nothing,
        };
        let w = Rc::new(Within {
            asked,
            d,
            entry,
            axes,
            at,
            places: items.iter().map(|(_, p, _)| *p).collect(),
            groups,
            ready,
        });
        cells.ordered.insert(same, Rc::clone(&w));
        Ok((w, left))
    }

    /// The value of `w` in cell `i`, among the places of its order that each of `bounds` leaves.
    pub(super) fn within_value(
        &mut self,
        w: &Within,
        cells: &mut Cells<'_>,
        i: usize,
        bounds: [Option<Range<u32>>; 2],
    ) -> Done<V> {
        let combo = cells.combos.get(i).ok_or(Halt::Leave)?;
        let codes = w
            .axes
            .iter()
            .map(|(card, p)| (*card, combo.get(*p).copied().unwrap_or(0)));
        // (a code past its column's: no row has it)
        let Some((from, to)) = key_of(codes).and_then(|k| w.at.get(k)) else {
            return Ok(V::Blank);
        };
        let (from, to) = (from as usize, to as usize);
        let places = w.places.get(from..to).ok_or(Halt::Leave)?;
        let (mut a, mut b) = (0, places.len());
        for r in bounds.iter().flatten() {
            a = a.max(places.partition_point(|p| *p < r.start));
            b = b.min(places.partition_point(|p| *p < r.end));
        }
        if a >= b {
            return Ok(V::Blank);
        }
        if let Some(last) = w.asked.end {
            let end = if last { b.saturating_sub(1) } else { a };
            let place = places.get(end).copied().ok_or(Halt::Leave)?;
            a = a.max(places.partition_point(|p| *p < place));
            b = b.min(places.partition_point(|p| *p <= place));
        }
        let (a, b) = (from.saturating_add(a), from.saturating_add(b));
        let agg = w.asked.agg;
        match &w.ready {
            Ready::Sums(v) => {
                let (x, y) = (v.get(a).ok_or(Halt::Leave)?, v.get(b).ok_or(Halt::Leave)?);
                let (sum, count) = (y.0.saturating_sub(x.0), y.1.saturating_sub(x.1));
                return summed(agg, &w.entry.acc, sum, count);
            }
            Ready::Best(up, down) if a == from || b == to => {
                let rank = match a == from {
                    true => up.get(b.saturating_sub(1)),
                    false => down.get(a),
                };
                let rank = rank.copied().ok_or(Halt::Leave)?;
                if rank == NO_RANK {
                    return Ok(V::Blank);
                }
                let Acc::Ranks { order, .. } = &w.entry.acc else {
                    return Err(Halt::Leave);
                };
                let code = self.code_of_rank(&w.d, order.as_ref(), rank);
                return Ok(V::of_code(&w.d.values, code));
            }
            _ => {}
        }
        let groups = w.groups.get(a..b).ok_or(Halt::Leave)?;
        cells.buf.clear();
        cells.buf.extend(groups.iter().map(|g| *g as usize));
        cells.folded = cells.folded.saturating_add(groups.len());
        let buf = std::mem::take(&mut cells.buf);
        let v = self.fold(agg, w.asked.c, &w.d, &w.entry, &buf);
        cells.buf = buf;
        Ok(v?)
    }

    /// The places of the order of `on` that the conditions of `calc` leave in cell `i`.
    pub(super) fn bounds_of(&mut self, b: &mut Bounds, cells: &mut Cells<'_>, i: usize) -> Done<Range<u32>> {
        let order = self
            .order_of(b.asked.on, b.asked.end.is_some())?
            .ok_or(Halt::Leave)?;
        if b.blanks {
            // (a blank is 0 beside a bound, and before every number for `TOPN`)
            return Err(Halt::Leave);
        }
        let mut out = 0..u32::try_from(order.xs.len()).map_err(|_| Halt::Leave)?;
        for (op, node) in &mut b.ops {
            let x = match self.cell(node, cells, i)? {
                V::Blank => 0.0,
                v @ (V::Num(_) | V::Date(_) | V::Cur(_)) => num(&v)?.ok_or(Halt::Leave)?,
                _ => return Err(Halt::Leave),
            };
            if x.is_nan() {
                return Err(Halt::Leave);
            }
            let below = order.xs.partition_point(|y| *y < x);
            let upto = order.xs.partition_point(|y| *y <= x);
            let place = |p: usize| u32::try_from(p).unwrap_or(u32::MAX);
            let (below, upto) = (place(below), place(upto));
            match op {
                Op::Below => out.end = out.end.min(below),
                Op::UpTo => out.end = out.end.min(upto),
                Op::Equal => out = out.start.max(below)..out.end.min(upto),
                Op::From => out.start = out.start.max(below),
                Op::Above => out.start = out.start.max(upto),
            }
        }
        out.start = out.start.min(out.end);
        Ok(out)
    }

    /// The part of `calc`, whose conditions differ from cell to cell, in the context `level`.
    pub(super) fn bounded_part(&mut self, calc: &Calc, level: &Level, cells: &mut Cells<'_>) -> Done<Node> {
        let b = calc.bounds.as_ref().ok_or(Halt::Leave)?;
        let (w, own) = self.within(b.asked, level, cells)?;
        Ok(Node::Within(w, own))
    }

    /// Whether the filter argument `e` differs from row to row by the values of variables alone.
    pub(super) fn sees_values(&mut self, e: &Expr) -> bool {
        match e {
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("KEEPFILTERS") => {
                matches!(args.as_slice(), [Some(x)] if self.sees_values(x))
            }
            _ => self
                .compared(e, &mut None, &mut Vec::new(), 0)
                .is_ok_and(|_| self.values_alone(e, 0)),
        }
    }

    /// Whether beside columns `e` holds constants, variables, operators and pure functions alone.
    fn values_alone(&mut self, e: &Expr, depth: usize) -> bool {
        let d = depth.saturating_add(1);
        match e {
            _ if depth > super::MAX_EXPR_DEPTH => false,
            Expr::Column { table, name, .. } => self.measure_def(table.as_deref(), name).is_none(),
            Expr::Call { name, args, .. }
                if !super::pure_function(&name.to_ascii_uppercase(), args.len()) =>
            {
                false
            }
            _ => super::super::super::once::inside(e)
                .into_iter()
                .all(|x| self.values_alone(x, d)),
        }
    }
}

/// One number for codes, each below its column's number of codes.
fn key_of(codes: impl Iterator<Item = (usize, u32)>) -> Option<u64> {
    let mut key = 0u64;
    for (card, code) in codes {
        if code as usize >= card {
            return None;
        }
        key = key
            .checked_mul(u64::try_from(card).ok()?)?
            .checked_add(u64::from(code))?;
    }
    Some(key)
}

/// What can be known of `groups` before a cell asks.
fn ready(agg: Agg, acc: &Acc, groups: &[u32], at: &Found) -> Ready {
    let running = |of: &dyn Fn(usize) -> (i128, u64)| {
        let mut all = (0i128, 0u64);
        let mut out = Vec::with_capacity(groups.len().saturating_add(1));
        out.push(all);
        for g in groups {
            let (s, n) = of(*g as usize);
            all = (all.0.saturating_add(s), all.1.saturating_add(n));
            out.push(all);
        }
        Ready::Sums(out)
    };
    match acc {
        Acc::Rows(v) => running(&|g| (0, v.get(g).copied().unwrap_or(0))),
        Acc::Cur(s) | Acc::Int(s) | Acc::Real(_, s) => running(&|g| s.get(g)),
        Acc::Ranks { min, max, seen, .. } => {
            let least = agg == Agg::Min;
            let rank = |g: u32| {
                let of = if least { min } else { max };
                let g = g as usize;
                match seen.get(g).copied().unwrap_or(false) {
                    true => of.get(g).copied().unwrap_or(NO_RANK),
                    false => NO_RANK,
                }
            };
            let better = |a: u32, b: u32| match (a, b) {
                (NO_RANK, x) | (x, NO_RANK) => x,
                (a, b) if least => a.min(b),
                (a, b) => a.max(b),
            };
            let (mut up, mut down) = (vec![NO_RANK; groups.len()], vec![NO_RANK; groups.len()]);
            for (from, to) in at.all() {
                let part = *from as usize..*to as usize;
                let own = groups.get(part.clone()).unwrap_or_default();
                let mut so_far = NO_RANK;
                for (slot, g) in up.iter_mut().skip(part.start).zip(own) {
                    so_far = better(so_far, rank(*g));
                    *slot = so_far;
                }
                so_far = NO_RANK;
                for (slot, g) in down.iter_mut().take(part.end).rev().zip(own.iter().rev()) {
                    so_far = better(so_far, rank(*g));
                    *slot = so_far;
                }
            }
            Ready::Best(up, down)
        }
        _ => Ready::Nothing,
    }
}

/// The value of an exact sum over `count` rows, as [`Engine::fold`] gives it.
fn summed(agg: Agg, acc: &Acc, sum: i128, count: u64) -> Done<V> {
    if count == 0 {
        return Ok(V::Blank);
    }
    Ok(match (acc, agg) {
        (Acc::Rows(_), _) => V::Num(count as f64),
        (Acc::Cur(_), Agg::Avg) => V::Cur(currency::div_round(sum, i128::from(count)).ok_or(Halt::Leave)?),
        (Acc::Cur(_), _) => V::Cur(i64::try_from(sum).map_err(|_| Halt::Leave)?),
        (Acc::Real(grid, _), Agg::Avg) => V::Num(grid.value(sum) / count as f64),
        (Acc::Real(grid, _), _) => V::Num(grid.value(sum)),
        (_, Agg::Avg) => V::Num(sum as f64 / count as f64),
        _ => V::whole_result(sum),
    })
}

#[cfg(test)]
thread_local! {
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Expressions read from groups in the order of a column so far on this thread.
#[cfg(test)]
pub(in crate::preview::general) fn within_hits() -> usize {
    HITS.with(std::cell::Cell::get)
}

/// One more expression.
fn hit() {
    #[cfg(test)]
    HITS.with(|h| h.set(h.get() + 1));
}
