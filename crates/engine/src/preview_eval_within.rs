//! The rows of each cell in the order of a column (`docs/dev/storage-engine.md`, "The rows of a cell in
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
use super::super::super::whole;
use super::super::super::{Filter, Mix, arg, keyword, need, num};
use super::super::{Acc, PredSet, Quick, RelKey, numbered, rel_key};
use super::percell::shown;
use super::{
    Agg, At, Calc, Cells, ColData, ColId, Done, Engine, Entry, FCtx, FKind, Halt, Level, Lut, Node, TabId, V,
    VecPlan, literal, scan,
};
use crate::preview::general::limits::{self, InRows};
use crate::preview::store::Kinds;
use crate::preview::{bound, currency, limit};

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
    /// The same values as they are written, for every cell at once.
    written: Vec<(Op, Expr)>,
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

/// Rows for each place a grouping by the cells' columns and the column compared would have, from which the
/// groups are made and kept: they then serve every condition on that column.
const ROWS_A_PLACE: usize = limit(8, 4);
/// Groups the limits are held for whatever the rows.
const MOST_FEW: usize = 1 << 16;
/// The value of a cell, when its scan holds it as a number.
#[derive(Clone, Copy, Default)]
enum Read {
    #[default]
    No,
    Is(Quick),
}

/// The limits of a group no cell reads.
const NO_ROW: (f64, f64) = (f64::INFINITY, f64::NEG_INFINITY);

/// No value among the groups.
const NO_RANK: u32 = u32::MAX;

/// The numbers of a column that conditions compare with limits.
pub(super) enum Numbers {
    /// By code; a NaN is within none.
    Codes(Vec<f64>),
    /// Those the column's sums keep, one a row, and whether a blank is compared, as zero.
    Rows(Arc<scan::RealValues>, bool),
    /// Whole numbers or amounts whose rows have ids that follow them, and whether a blank is compared, as zero.
    Even(InRows, bool),
}

impl Numbers {
    /// As a scan reads them, `col` having the codes.
    pub(super) fn of<'a>(&'a self, col: scan::Col<'a>) -> Done<scan::Beside<'a>> {
        Ok(match self {
            Numbers::Codes(v) => scan::Beside::Codes(col, v),
            Numbers::Rows(v, blank) => scan::Beside::Rows(v.by_rows(), *blank),
            Numbers::Even(of, blank) => {
                let (ids, first, base, step) = of.even().ok_or(Halt::Leave)?;
                scan::Beside::Even(scan::Even {
                    ids,
                    first,
                    line: (base, step),
                    scale: if of.amounts() { currency::SCALE } else { 1.0 },
                    blank: *blank,
                })
            }
        })
    }

    /// Bytes made for the question alone.
    fn bytes(&self) -> usize {
        match self {
            Numbers::Codes(v) => v.len().saturating_mul(8),
            Numbers::Rows(..) | Numbers::Even(..) => 0,
        }
    }
}

/// Columns that group rows, the numbers compared, the limits of each group, and the group of each cell.
type Grouped = (
    Vec<(ColId, Arc<Lut>)>,
    Numbers,
    Vec<(f64, f64)>,
    Vec<Option<usize>>,
);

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
            written: ops,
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
            FKind::Limits(l) => Some(l.codes().get(code as usize).copied().unwrap_or(false)),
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
                Acc::Moments(_, v) => v.get(g).is_some_and(|m| m.count() > 0),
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
            let x = number_beside(&self.cell(node, cells, i)?)?;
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
        let whole = calc.keys.count == 1;
        let b = calc.bounds.as_ref().ok_or(Halt::Leave)?;
        if whole {
            match self.beside_groups(b, &calc.at, level, cells) {
                Ok(Some(values)) => return Ok(Node::Values(values, None)),
                Ok(None) | Err(Halt::Leave) => {}
                Err(e) => return Err(e),
            }
        }
        let (w, own) = self.within(b.asked, level, cells)?;
        Ok(Node::Within(w, own))
    }

    /// The value of every cell at once, when each reads rows of its own (`docs/dev/storage-engine.md`, "Rows
    /// beside a value of their group"): the limits of each cell are computed first, one pass over the rows
    /// keeps those within the limits of their cell, and the aggregation reads these. For a column of many
    /// values: the groups of every cell and value would be about as many as the rows. `None`: two
    /// cells read the same rows, or the groups are few.
    fn beside_groups(
        &mut self,
        b: &Bounds,
        at: &At,
        level: &Level,
        cells: &mut Cells<'_>,
    ) -> Done<Option<Vec<V>>> {
        let Asked { agg, c, on, end } = b.asked;
        if end.is_some() {
            return Ok(None);
        }
        let t = self.col_table(c)?;
        let lean = self.lean_level(level, t)?;
        let level = lean.as_ref().unwrap_or(level);
        let fc = &level.fc;
        let n = self.rows(t)?;
        let reach = self.reach(fc, t)?;
        let mut keys: Vec<(ColId, Arc<Lut>)> = Vec::new();
        let mut axes = Vec::new();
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
        }
        let own = self.group_lut(fc, t, on)?.ok_or(Halt::Leave)?;
        let groups = axes
            .iter()
            .try_fold(1usize, |all, (card, _)| all.checked_mul(*card))
            .filter(|g| *g <= bound(n.max(MOST_FEW), 2))
            .ok_or(Halt::Leave)?;
        if groups.saturating_mul(own.card) < n / ROWS_A_PLACE {
            return Ok(None);
        }
        let Some(xs) = self.numbers_beside(on, own.map_codes())? else {
            return Ok(None);
        };
        let what = move || format!("the limits of {groups} groups and the rows within them");
        let _held = self.charge_bytes(
            &what,
            groups
                .saturating_mul(16)
                .saturating_add(n)
                .saturating_add(xs.bytes()),
        )?;
        let count = cells.combos.len();
        let own_limits = self.limits_of(b, at, cells)?;
        let mut limits = vec![NO_ROW; groups];
        let mut group_of = Vec::with_capacity(count);
        for (i, of) in own_limits.into_iter().enumerate() {
            let combo = cells.combos.get(i).ok_or(Halt::Leave)?;
            let codes = axes
                .iter()
                .map(|(card, p)| (*card, combo.get(*p).copied().unwrap_or(0)));
            // (a code past its column's: no row has it)
            let group = key_of(codes).and_then(|k| usize::try_from(k).ok());
            group_of.push(group);
            if let Some(slot) = group.and_then(|g| limits.get_mut(g)) {
                if *slot != NO_ROW {
                    return Ok(None);
                }
                *slot = of;
            }
        }
        self.rows_beside((agg, c), (fc, &keys), on, &xs, (&limits, &group_of))
    }

    /// Whether each row of the table of `c` has a number (`xs`, by the codes of `on`) within the limits of the group that `keys` put it in.
    fn rows_in_limits(
        &mut self,
        c: ColId,
        (fc, keys): (&FCtx, &[(ColId, Arc<Lut>)]),
        on: ColId,
        xs: &Numbers,
        limits: &[(f64, f64)],
    ) -> Done<Vec<bool>> {
        let t = self.col_table(c)?;
        let n = self.rows(t)?;
        let own = self.group_lut(fc, t, on)?.ok_or(Halt::Leave)?;
        let mut datas = Vec::with_capacity(keys.len());
        for (_, l) in keys {
            datas.push(self.col(l.col)?);
        }
        let compared = self.col(own.col)?;
        let parts = keys.iter().zip(&datas).map(|((_, l), d)| scan::KeyPart {
            codes: d.codes.col(),
            lut: l.map_codes(),
            card: l.card,
        });
        let key = scan::Key::new(parts.collect()).ok_or(Halt::Leave)?;
        self.tick_scan(n)?;
        self.trace_scanned(n);
        scan::rows_between(n, &key, xs.of(compared.codes.col())?, limits).ok_or(Halt::Leave)
    }

    /// `agg(c)` for each group of `group_of`, over the rows seen in `fc` whose column `on` has a number (`xs`, by
    /// code) within the limits, both kept, of the group `keys` put them in.
    fn rows_beside(
        &mut self,
        (agg, c): (Agg, ColId),
        (fc, keys): (&FCtx, &[(ColId, Arc<Lut>)]),
        on: ColId,
        xs: &Numbers,
        (limits, group_of): (&[(f64, f64)], &[Option<usize>]),
    ) -> Done<Option<Vec<V>>> {
        let t = self.col_table(c)?;
        let (n, d) = (self.rows(t)?, self.col(c)?);
        let reach = self.reach(fc, t)?;
        let count = group_of.len();
        let mut base = fc.child();
        base.filters
            .retain(|f| reach.get(f.table).copied().unwrap_or(true));
        let mut p = self.pred(&base, t)?.unwrap_or_else(|| PredSet::all(n));
        let kept = self.rows_in_limits(c, (fc, keys), on, xs, limits)?;
        p.mask(Arc::new(kept));
        let entry = self
            .compute_with(agg, c, &d, n, Some(p), keys)?
            .ok_or(Halt::Leave)?;
        beside_hit();
        self.tick(count)?;
        // (a number for each group, as most aggregations have: read by every thread)
        let plan = VecPlan {
            agg,
            c,
            d: Arc::clone(&d),
            entry: Arc::new(entry),
            pos: Vec::new(),
        };
        let group = |i: usize| group_of.get(i).copied().flatten();
        let quick = scan::pool::table(count, |i| plan.quick(group(i)).map_or(Read::No, Read::Is));
        if !quick.iter().any(|q| matches!(q, Read::No)) {
            let value = |q: Read| match q {
                Read::Is(q) => shown(q),
                Read::No => V::Blank,
            };
            return Ok(Some(quick.into_iter().map(value).collect()));
        }
        let entry = &plan.entry;
        let mut out = Vec::with_capacity(count);
        for g in group_of.iter().copied() {
            out.push(match g {
                Some(g) => self.value_of(agg, c, &d, entry, g)?,
                None => V::Blank,
            });
        }
        Ok(Some(out))
    }

    /// `agg(c)` in `fc` for each of the rows that have the codes `codes` of the columns `cols`, over the rows of its
    /// table whose own column `on` is within the limits, both kept, that go with the codes. `None`: two of them
    /// see the same rows, or a row is seen through several members, or the numbers are not those of doubles.
    pub(in crate::preview::general) fn aggregate_beside(
        &mut self,
        (agg, c): (Agg, ColId),
        fc: &FCtx,
        (cols, codes): (&[ColId], &[Arc<Vec<u32>>]),
        on: ColId,
        own_limits: &[(f64, f64)],
    ) -> Result<Option<Vec<V>>, super::super::super::Fail> {
        self.aggregate_beside_numbers((agg, c), fc, (cols, codes), (on, None), own_limits)
    }

    /// [`Engine::aggregate_beside`], what is within the limits being the number `xs` gives for each code of `on` (`None`: its
    /// own; a NaN is within none).
    pub(in crate::preview::general) fn aggregate_beside_numbers(
        &mut self,
        (agg, c): (Agg, ColId),
        fc: &FCtx,
        (cols, codes): (&[ColId], &[Arc<Vec<u32>>]),
        on: (ColId, Option<Vec<f64>>),
        own_limits: &[(f64, f64)],
    ) -> Result<Option<Vec<V>>, super::super::super::Fail> {
        match self.beside_codes((agg, c), fc, (cols, codes), on, own_limits) {
            Ok(v) => Ok(v),
            Err(Halt::Leave) => Ok(None),
            Err(Halt::Stop(f)) => Err(f),
        }
    }

    /// Which rows of the table of `c` have a member of `c` whose number, `numbers` by its code, is within the limits, both kept, of the
    /// one of `own_limits` whose codes `codes` of the columns `cols` they have. `None`: as [`Engine::aggregate_beside`] says.
    pub(in crate::preview::general) fn rows_of_members_within(
        &mut self,
        c: ColId,
        fc: &FCtx,
        (cols, codes): (&[ColId], &[Arc<Vec<u32>>]),
        numbers: Vec<f64>,
        own_limits: &[(f64, f64)],
    ) -> Result<Option<Vec<bool>>, super::super::super::Fail> {
        let made = self.grouped_beside(c, fc, (cols, codes), (c, Some(numbers)), own_limits);
        let made = made.and_then(|found| match found {
            Some((keys, xs, limits, _)) => self.rows_in_limits(c, (fc, &keys), c, &xs, &limits).map(Some),
            None => Ok(None),
        });
        match made {
            Ok(v) => Ok(v),
            Err(Halt::Leave) => Ok(None),
            Err(Halt::Stop(f)) => Err(f),
        }
    }

    fn beside_codes(
        &mut self,
        (agg, c): (Agg, ColId),
        fc: &FCtx,
        (cols, codes): (&[ColId], &[Arc<Vec<u32>>]),
        on: (ColId, Option<Vec<f64>>),
        own_limits: &[(f64, f64)],
    ) -> Done<Option<Vec<V>>> {
        let column = on.0;
        match self.grouped_beside(c, fc, (cols, codes), on, own_limits)? {
            Some((keys, xs, limits, group_of)) => {
                self.rows_beside((agg, c), (fc, &keys), column, &xs, (&limits, &group_of))
            }
            None => Ok(None),
        }
    }

    /// The columns `cols` as they group the rows of the table of `c`, the numbers compared, the limits of each group and the group of
    /// each of `own_limits`.
    fn grouped_beside(
        &mut self,
        c: ColId,
        fc: &FCtx,
        (cols, codes): (&[ColId], &[Arc<Vec<u32>>]),
        (on, numbers): (ColId, Option<Vec<f64>>),
        own_limits: &[(f64, f64)],
    ) -> Done<Option<Grouped>> {
        let t = self.col_table(c)?;
        let n = self.rows(t)?;
        if self.col_table(on)? != t || cols.contains(&on) {
            return Ok(None);
        }
        let mut keys: Vec<(ColId, Arc<Lut>)> = Vec::with_capacity(cols.len());
        for g in cols {
            let l = self.group_lut(fc, t, *g)?.filter(|l| !l.numbers_rows());
            keys.push((*g, l.ok_or(Halt::Leave)?));
        }
        let groups = keys
            .iter()
            .try_fold(1usize, |all, (_, l)| all.checked_mul(l.card.max(1)))
            .filter(|g| *g <= n.max(MOST_FEW))
            .ok_or(Halt::Leave)?;
        let numbers = match numbers {
            None => self.numbers_beside(on, None)?,
            Some(xs) => Some(Numbers::Codes(xs)),
        };
        let Some(xs) = numbers else {
            return Ok(None);
        };
        let what = move || format!("the limits of {groups} groups and the rows within them");
        let bytes = groups.saturating_mul(16).saturating_add(n);
        let _held = self.charge_bytes(&what, bytes.saturating_add(xs.bytes()))?;
        let mut limits = vec![NO_ROW; groups];
        let mut met = vec![false; groups];
        let mut group_of = Vec::with_capacity(own_limits.len());
        for (i, of) in own_limits.iter().enumerate() {
            let digits = keys
                .iter()
                .zip(codes)
                .map(|((_, l), k)| (l.card.max(1), k.get(i).copied().unwrap_or(0)));
            // (a code past its column's: no row has it)
            let group = key_of(digits).and_then(|k| usize::try_from(k).ok());
            group_of.push(group);
            if let Some(g) = group
                && let (Some(slot), Some(met)) = (limits.get_mut(g), met.get_mut(g))
            {
                if std::mem::replace(met, true) {
                    return Ok(None);
                }
                *slot = *of;
            }
        }
        Ok(Some((keys, xs, limits, group_of)))
    }

    /// The number of `e` in every cell, a blank as 0, when it is what a scan holds for each, or a variable that is:
    /// read by every thread. `None`: it is evaluated in each cell.
    fn numbers_scanned(&mut self, e: &Expr, at: &At, cells: &mut Cells<'_>) -> Done<Option<Vec<f64>>> {
        let (of, there) = match e {
            Expr::Name { name, .. } => {
                let Some((k, _)) = at.names.slot(name) else {
                    return Ok(None);
                };
                if cells.fixed.contains_key(k) {
                    return Ok(None);
                }
                cells.given.get(*k).cloned().ok_or(Halt::Leave)?
            }
            e => (Rc::new(e.clone()), at.clone()),
        };
        let mut node = self.node(&of, &there, cells)?;
        // (a `CALCULATE` whose filters are the same in every cell is what it computes)
        while let Node::Calc(calc) = &node
            && calc.keys.count == 1
            && calc.bounds.is_none()
            && cells.combos.len() > 0
        {
            node = self.calc_part(calc, cells, 0)?;
        }
        let Node::Scan(plan) = node else {
            return Ok(None);
        };
        let combos = cells.combos;
        let (codes, width): (&[u32], usize) = (&combos.codes, combos.width);
        if plan.entry.by.is_some() {
            return Ok(None);
        }
        self.tick(combos.len())?;
        let number = |q: Quick| match q {
            Quick::Blank => Some(0.0),
            Quick::Cur(n) => currency::is_small(n).then(|| currency::to_f64(n)),
            Quick::Whole(n) => whole::is_small(n).then_some(n as f64),
            Quick::Num(x) => Some(x),
        };
        // (a NaN: a cell to be evaluated)
        let xs = scan::pool::table(combos.len(), |i| {
            let from = i.saturating_mul(width);
            let combo = codes.get(from..from.saturating_add(width));
            let group = combo.and_then(|c| plan.group_of(c));
            plan.quick(group).and_then(number).unwrap_or(f64::NAN)
        });
        Ok((!xs.iter().any(|x| x.is_nan())).then_some(xs))
    }

    /// The number a condition compares for each code of a column whose codes give those of `on` through
    /// `map`; `None`: not numbers a double holds.
    pub(super) fn numbers_beside(&mut self, on: ColId, map: Option<&[u32]>) -> Done<Option<Numbers>> {
        let d = self.col(on)?;
        if d.values.texts() {
            return Ok(None);
        }
        let of = self.col_table(on)?;
        // (a condition keeps values the column has: see [`Engine::within`])
        let blank = self.blank_code_kept(&d)? || self.has_blank_row(of)?;
        self.tick(d.values.len())?;
        d.values.ready();
        // (the numbers that the column's sums keep: one a row where a value is met about once)
        let (len, n) = (d.values.len(), d.codes.len());
        let kinds = d.values.kinds();
        let real = !kinds.none() && kinds.all(Kinds::REAL);
        if real && map.is_none() && scan::RealValues::by_row(n, len) {
            let alone = || d.values.blank_codes().iter().all(|c| *c == 0);
            if blank || alone() {
                let nums = self.nums(on)?;
                if let Some(rows) = self.real_values(&d, &nums, n)?.filter(|v| v.by_rows().len() == n) {
                    return Ok(Some(Numbers::Rows(rows, blank)));
                }
            }
        }
        // (of many whole numbers or amounts, no table of them all)
        if map.is_none()
            && !real
            && len >= limits::from()
            && (d.codes.affine().is_some() || self.numbers_in_rows(&d, n, 1))
            && let Some(of) = InRows::new(&d).filter(InRows::doubles)
        {
            return Ok(Some(Numbers::Even(of, blank)));
        }
        let number = |code: usize| match V::of_code(&d.values, u32::try_from(code).unwrap_or(0)) {
            V::Blank if code == 0 && !blank => f64::NAN,
            V::Blank => 0.0,
            v @ (V::Num(_) | V::Date(_) | V::Cur(_)) => num(&v).ok().flatten().unwrap_or(f64::NAN),
            _ => f64::NAN,
        };
        let xs: Vec<f64> = if kinds.numbers() && !kinds.none() && !kinds.any(Kinds::CURRENCY) {
            // (kept with the column too, sooner read than its values one by one)
            let nums = self.nums(on)?;
            scan::pool::table(len, |code| match nums.get(code).copied().flatten() {
                Some(x) if real || !whole::is_past(x) => x,
                Some(_) => f64::NAN,
                None if code == 0 && !blank => f64::NAN,
                None => 0.0,
            })
        } else {
            scan::pool::table(len, number)
        };
        if xs.iter().skip(1).any(|x| !x.is_finite()) {
            return Ok(None);
        }
        Ok(Some(Numbers::Codes(match map {
            None => xs,
            Some(map) => {
                let of = |code: &u32| xs.get(*code as usize).copied().unwrap_or(f64::NAN);
                map.iter().map(of).collect()
            }
        })))
    }

    /// The least and the greatest number the conditions of `b`, written at `at`, leave in each cell, both of
    /// them kept.
    fn limits_of(&mut self, b: &Bounds, at: &At, cells: &mut Cells<'_>) -> Done<Vec<(f64, f64)>> {
        let mut out = vec![(f64::NEG_INFINITY, f64::INFINITY); cells.combos.len()];
        for (op, value) in &b.written {
            let xs = match self.numbers_scanned(value, at, cells)? {
                Some(xs) => xs,
                None => {
                    let of = self.values_everywhere(value, at, cells)?;
                    of.iter().map(number_beside).collect::<Done<Vec<f64>>>()?
                }
            };
            for ((least, most), x) in out.iter_mut().zip(xs) {
                match op {
                    Op::Below => *most = most.min(x.next_down()),
                    Op::UpTo => *most = most.min(x),
                    Op::Equal => (*least, *most) = (least.max(x), most.min(x)),
                    Op::From => *least = least.max(x),
                    Op::Above => *least = least.max(x.next_up()),
                }
            }
        }
        Ok(out)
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

/// Whether `n` is a `CALCULATE` whose value is known in every cell: nothing reads its variables any more.
pub(super) fn told(n: &Node) -> bool {
    matches!(n, Node::Calc(c) if c.bounds.is_some()
        && matches!(c.parts.as_slice(), [Some(Node::Values(_, None))]))
}

/// The values of `n` in every cell, taken from it, when they are such ([`told`]).
pub(super) fn all_told(n: &mut Node) -> Option<Vec<V>> {
    match n {
        Node::Let(_, body) => all_told(body),
        Node::Calc(c) if c.bounds.is_some() => match c.parts.as_mut_slice() {
            [Some(Node::Values(all, None))] => Some(std::mem::take(all)),
            _ => None,
        },
        _ => None,
    }
}

/// The number a column's are compared with, a blank as 0.
fn number_beside(v: &V) -> Done<f64> {
    let x = match v {
        V::Blank => 0.0,
        // (an amount that a double does not tell from the next one)
        V::Cur(n) if !currency::is_small(*n) => return Err(Halt::Leave),
        V::Num(_) | V::Date(_) | V::Cur(_) => num(v)?.ok_or(Halt::Leave)?,
        _ => return Err(Halt::Leave),
    };
    if x.is_nan() { Err(Halt::Leave) } else { Ok(x) }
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
        (Acc::Cur(_), Agg::Avg) => {
            V::amount_of(currency::div_wide(sum, i128::from(count))).map_err(|_| Halt::Leave)?
        }
        (Acc::Cur(_), _) => V::amount_of(Some(sum)).map_err(|_| Halt::Leave)?,
        (Acc::Real(grid, _), Agg::Avg) => V::Num(grid.value(sum) / count as f64),
        (Acc::Real(grid, _), _) => V::Num(grid.value(sum)),
        (_, Agg::Avg) => V::Num(sum as f64 / count as f64),
        _ => V::whole_result(sum),
    })
}

#[cfg(test)]
thread_local! {
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static BESIDE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Expressions whose rows were kept beside a value of their group so far on this thread.
#[cfg(test)]
pub(in crate::preview::general) fn beside_hits() -> usize {
    BESIDE.with(std::cell::Cell::get)
}

/// One more expression.
fn beside_hit() {
    #[cfg(test)]
    BESIDE.with(|h| h.set(h.get() + 1));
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
