//! A chart's whole range over a continuous axis, its points chosen straight from the column
//! store's codes (G212, docs/render.md "Continuous axes past their points"): each row of the
//! aggregated tables reaches its axis code (and legend code), its values are accumulated in a
//! slot per code instead of a group found by key, and the axis' values, sorted once each, cut
//! into the stretches `bicraft_render::keep_points` cuts the evaluated rows into; only the rows
//! of the points kept are made. Anything this does not reproduce exactly answers why, and the
//! caller chooses the points from the evaluated rows as before.
//! Role: cap row visual (fast-path)

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;

use bicraft_render::lines::{Cell, Rows};
use bicraft_report::Visual;
use bicraft_vertipaq::CellValue;
use serde_json::{Map, Value, json};

use super::store::Values;
use super::{
    Agg, Ctx, Eval, Fail, Field, GROUP_BLOCK, Grid, HIDDEN, Kind, Leaf, LeafRead, LeafValue, Miss, Out,
    Query, Total, add_row, cell_json, compare, eval, fill_codes, model_table, order_spec, unsupported,
};

/// Most slots (axis values × legend values) one chart fills: past it, the evaluated rows.
const MAX_SLOTS: usize = 1 << 23;
/// Bytes one slot is estimated to hold under a memory limit (its accumulators and values, the
/// points read from them), an estimate, not a measure.
const SLOT_BYTES: usize = 160;

/// What the row-by-row evaluator compiled of a visual ([`super::evaluate`]).
pub(super) struct Shape<'s> {
    /// Each field's grouping column or value, the visual's then the hidden ones.
    pub fields: &'s [Field],
    pub leaves: &'s [Leaf],
    /// A value is not blank where its aggregations are: every group shows.
    pub every_group: bool,
    pub columns: Vec<Value>,
    pub groups: Vec<Option<(String, String)>>,
    pub ignored: Vec<String>,
}

/// The rows of a chart's whole range over a continuous axis chosen from the codes, when the
/// evaluation asks for its points reduced ([`super::PreviewLimits::reduce`]); `None` otherwise,
/// the reason recorded in the query detail. `row_reader`: what reads every row after the
/// evaluation, so that every row must be evaluated.
pub(super) fn first(ctx: &mut Ctx<'_>, v: &Visual, q: &Query<'_>, row_reader: Option<&str>) -> Option<Grid> {
    // (by blocks, the points are chosen from the evaluated rows, held as columns)
    if !ctx.limits.reduce || !super::reduce_by_codes() || super::general::by_blocks() {
        return None;
    }
    let why = match row_reader {
        Some(r) => r.to_string(),
        None => match super::evaluate(ctx, v, q, true) {
            Ok(g) => {
                if let Some(t) = ctx.st.trace.as_mut() {
                    t.continuous_axis(None);
                }
                return Some(g);
            }
            Err(f) => f.reason(),
        },
    };
    if let Some(t) = ctx.st.trace.as_mut() {
        t.continuous_axis(Some(&why));
    }
    None
}

/// A category's place on the axis as the evaluated rows' JSON places it: a number, or a date by
/// the second its text names.
fn place(v: &CellValue) -> Result<(f64, bool), &'static str> {
    match v {
        CellValue::Int(n) => Ok((*n as f64, false)),
        CellValue::Real(x) if x.is_finite() => Ok((*x, false)),
        CellValue::Decimal(n) => Ok((*n as f64 / 10_000.0, false)),
        // `ole_to_iso`: the milliseconds rounded, then the second written
        CellValue::DateTime(x) if x.is_finite() && x.abs() <= 3_000_000.0 => {
            let days = x.floor();
            let ms = ((x - days) * 86_400_000.0).round();
            Ok((days * 86_400.0 + (ms / 1000.0).floor(), true))
        }
        CellValue::DateTime(_) | CellValue::Real(_) => Err("a value the axis cannot place"),
        CellValue::Text(_) | CellValue::Bool(_) => Err("a text or logical value on the axis"),
        CellValue::Null => Err("a blank"),
    }
}

/// A point's value as the drawing reads it from the evaluated rows' JSON (a number, else none).
fn point_y(o: &Out) -> Option<f64> {
    match o {
        Out::Num(x) => x.is_finite().then_some(*x),
        Out::Cell(CellValue::Int(n)) => Some(*n as f64),
        Out::Cell(CellValue::Real(x)) => x.is_finite().then_some(*x),
        Out::Cell(CellValue::Decimal(n)) => Some(*n as f64 / 10_000.0),
        Out::Large(_) => super::out_num(o),
        Out::Blank | Out::Cell(_) | Out::Wrong(_) => None,
    }
}

/// A grouping column's value of code `c`, as the evaluated rows hold it.
fn cell_of(values: Option<&Values>, c: usize) -> Out {
    match value_at(values, c).into_owned() {
        CellValue::Null => Out::Blank,
        v => Out::Cell(v),
    }
}

/// The value of code `c`: the text where it was read, else among the values written out.
fn value_at(values: Option<&Values>, c: usize) -> Cow<'_, CellValue> {
    match values {
        Some(v) if v.in_place() => v.cell(c),
        Some(v) => v.get(c).map_or(Cow::Owned(CellValue::Null), Cow::Borrowed),
        None => Cow::Owned(CellValue::Null),
    }
}

/// Every row of a chart as its codes give it: what its analysis lines read.
struct Coded<'a> {
    /// Each row's axis and legend codes, in the visual's order.
    rows: Vec<(u32, u32)>,
    /// The axis' and the legend's data columns and values.
    axis: (usize, &'a Values),
    legend: Option<(usize, &'a Values)>,
    /// The data column of each point, and every slot's points.
    points: &'a [usize],
    ys: &'a [Option<f64>],
    /// How many codes the axis has.
    cards: usize,
}

impl Coded<'_> {
    /// The values of a grouping cell's column and its code; `None` for a point's.
    fn stored(&self, row: usize, column: usize) -> Option<(&Values, usize)> {
        let (c, s) = self.rows.get(row)?;
        match self.legend {
            _ if column == self.axis.0 => Some((self.axis.1, *c as usize)),
            Some((l, values)) if column == l => Some((values, *s as usize)),
            _ => None,
        }
    }

    fn point(&self, row: usize, column: usize) -> Option<f64> {
        let (c, s) = self.rows.get(row)?;
        let j = self.points.iter().position(|p| *p == column)?;
        let slot = (*s as usize).checked_mul(self.cards)?.checked_add(*c as usize)?;
        self.ys
            .get(slot.checked_mul(self.points.len())?.checked_add(j)?)
            .copied()
            .flatten()
    }
}

impl Rows for Coded<'_> {
    fn count(&self) -> usize {
        self.rows.len()
    }

    fn cell(&self, row: usize, column: usize) -> Cell<'_> {
        match self.stored(row, column) {
            Some((values, code)) => super::analytics::line_text(values, code),
            None => self.point(row, column).map_or(Cell::Blank, Cell::Num),
        }
    }

    fn value(&self, row: usize, column: usize) -> Value {
        let stored = self.stored(row, column);
        stored.map_or(Value::Null, |(values, code)| {
            cell_json(&value_at(Some(values), code))
        })
    }
}

/// Whether model column `table[column]` is sorted by another column.
fn sorted_by_other(ev: &Eval<'_, '_>, table: &str, column: &str) -> bool {
    model_table(ev.ctx.model, table)
        .and_then(|t| t.columns.iter().find(|c| c.name.eq_ignore_ascii_case(column)))
        .and_then(|c| c.sort_by_column.as_deref())
        .is_some_and(|s| !s.eq_ignore_ascii_case(column))
}

/// Whether no slot has two rows (a line over a table's key: every point is one row).
fn one_row_each(rows: &[u32], slots: usize) -> bool {
    let mut met = vec![false; slots];
    rows.iter().all(|slot| {
        met.get_mut(*slot as usize)
            .is_none_or(|met| !std::mem::replace(met, true))
    })
}

/// Gives `set` the value of `leaf` in the slot of each row, `rows`, when no slot has two
/// ([`one_row_each`]): what [`Eval::leaf_accs`] and [`LeafRead::finish`] give, without an
/// accumulator kept for each slot. Returns how the leaf is read.
fn values_alone(
    ev: &mut Eval<'_, '_>,
    leaf: &Leaf,
    rows: &[u32],
    set: &mut impl FnMut(usize, Out),
) -> Result<LeafRead, Fail> {
    let read = ev.leaf_read(leaf)?;
    if read.views.iter().any(|view| view.col.rows() != rows.len()) {
        return Err(Fail::Miss(Miss::Error(format!(
            "columns of '{}' have different lengths",
            leaf.table
        ))));
    }
    // a sum or an average of one number is that number
    let number = match (&read.value, leaf.agg, read.views.first()) {
        (LeafValue::Code, Agg::Sum | Agg::Avg, Some(view))
            if read.kind != Kind::Currency
                && view.scaled.is_none()
                && view.wholes.is_none()
                && read.keep.iter().all(Option::is_none) =>
        {
            Some(&view.nums)
        }
        _ => None,
    };
    let block = GROUP_BLOCK.min(rows.len());
    let mut codes: Vec<Vec<u32>> = read.views.iter().map(|_| vec![0u32; block]).collect();
    let (mut buf, mut vals) = (Vec::new(), Vec::new());
    for (b, slots) in rows.chunks(GROUP_BLOCK).enumerate() {
        let start = b.saturating_mul(GROUP_BLOCK);
        fill_codes(&read, &mut codes, start, slots.len(), &mut buf);
        if let (Some(nums), Some(codes)) = (number, codes.first()) {
            for (slot, code) in slots.iter().zip(codes) {
                if *slot != HIDDEN
                    && let Some(Some(x)) = nums.get(*code as usize)
                {
                    // (one zero and one NaN, as [`bicraft_scan::RealSum::value`] gives)
                    set(
                        *slot as usize,
                        Out::Num(if x.is_nan() { f64::NAN } else { x + 0.0 }),
                    );
                }
            }
            continue;
        }
        for (i, slot) in slots.iter().enumerate() {
            if *slot != HIDDEN {
                let mut acc = read.acc(leaf.agg);
                add_row(&mut acc, leaf.agg, &read, &codes, i, &mut vals);
                set(*slot as usize, read.finish(leaf.agg, acc));
            }
        }
    }
    Ok(read)
}

/// The rows of a chart's whole range over a continuous axis whose points
/// `bicraft_render::keep_points` keeps from the evaluated rows, made from the column store's
/// codes; an error saying why not otherwise (the caller then evaluates the rows).
pub(super) fn reduce(ev: &mut Eval<'_, '_>, v: &Visual, shape: Shape<'_>) -> Result<Grid, Fail> {
    let Shape {
        fields,
        leaves,
        every_group,
        columns,
        groups,
        ignored,
    } = shape;
    let shown = v.fields.len();
    if fields.len() != shown {
        return unsupported("hidden fields read every row");
    }
    if every_group {
        return unsupported("a value that is not blank where its aggregations are");
    }
    if !crate::visual_rows::continuous_axis(&columns) {
        return unsupported("the axis is not continuous");
    }
    let Some((ci, li, point_cols)) = bicraft_render::point_columns(&columns) else {
        return unsupported("no axis column");
    };
    // one axis column and at most one legend column group; every other field is a value
    let group_of = |i: usize| match fields.get(i) {
        Some(Field::Group(g)) => Some(*g),
        _ => None,
    };
    let Some(gc) = group_of(ci) else {
        return unsupported("the axis is not a column");
    };
    let gs = match li {
        Some(li) => match group_of(li) {
            Some(g) if g != gc => Some(g),
            _ => return unsupported("the legend is not a column of its own"),
        },
        None => None,
    };
    let grouped = fields.iter().filter(|f| matches!(f, Field::Group(_))).count();
    if grouped != 1 + usize::from(gs.is_some()) {
        return unsupported("a grouping column other than the axis and the legend");
    }
    if point_cols.iter().any(|i| group_of(*i).is_some()) {
        return unsupported("a grouping column among the values");
    }
    if leaves.is_empty() {
        return unsupported("no aggregation");
    }
    if let Some(l) = leaves.iter().find(|l| {
        l.row.is_some()
            || !matches!(
                l.agg,
                Agg::Sum | Agg::Avg | Agg::Min | Agg::Max | Agg::Count | Agg::CountRows
            )
    }) {
        return unsupported(format!(
            "an aggregation other than a sum, an average, a minimum, a maximum or a count of '{}'",
            l.table
        ));
    }
    // the rows' order: the axis, the legend before or after it, each up or down, as the
    // visual's sort and its ties give it ([`order_spec`]); by a value, the points kept among
    // equal values would follow it
    let is_group: Vec<bool> = fields.iter().map(|f| matches!(f, Field::Group(_))).collect();
    let spec = order_spec(v, &is_group);
    let mut cat_desc = None;
    let mut ser_first = false;
    let mut ser_desc = false;
    for (i, desc) in &spec {
        if *i == ci {
            cat_desc.get_or_insert(*desc);
        } else if Some(*i) == li {
            ser_first |= cat_desc.is_none();
            ser_desc = *desc;
        } else {
            return unsupported("the chart is sorted by a value, not by its axis");
        }
    }
    let Some(cat_desc) = cat_desc else {
        return unsupported("the chart is not sorted by its axis");
    };
    let (Some(cg), sg) = (ev.groups.get(gc), gs.and_then(|g| ev.groups.get(g))) else {
        return unsupported("a grouping column without data");
    };
    if sorted_by_other(ev, &cg.table, &cg.column)
        || sg.is_some_and(|g| sorted_by_other(ev, &g.table, &g.column))
    {
        return unsupported("the axis or the legend is sorted by another column");
    }
    let cdata = Arc::clone(&cg.data);
    let sdata = sg.map(|g| Arc::clone(&g.data));
    let ccard = cdata.values.len().max(1);
    let scard = sdata.as_ref().map_or(1, |d| d.values.len().max(1));
    let Some(slots) = ccard.checked_mul(scard).filter(|n| *n <= MAX_SLOTS) else {
        return unsupported(format!("more than {MAX_SLOTS} axis and legend values"));
    };
    // under a memory limit, the slots reserved in the session's pool for the evaluation
    let pool = ev.ctx.st.memory.pool();
    let _charge = match pool.limit() {
        Some(_) => {
            let bytes = slots
                .saturating_mul(SLOT_BYTES)
                .saturating_add(slots.saturating_mul(leaves.len()).saturating_mul(48));
            let mut r = pool.empty(bicraft_mem::Class::Query);
            r.try_grow(bytes).map_err(|e| {
                Fail::Unsupported(format!(
                    "the axis' slots need more memory than the limit admits ({e})"
                ))
            })?;
            Some(r)
        }
        None => None,
    };

    // each row's slot (axis code + legend code × axis values), per aggregated table
    let mut slot_of: Vec<(String, Arc<Vec<u32>>, bool)> = Vec::new();
    for leaf in leaves {
        if slot_of.iter().any(|(t, ..)| t.eq_ignore_ascii_case(&leaf.table)) {
            continue;
        }
        let rows = ev.ctx.rows(&leaf.table)?;
        let rc = ev.reach(&leaf.table, gc, rows)?;
        let rs = match gs {
            Some(g) => Some(ev.reach(&leaf.table, g, rows)?),
            None => None,
        };
        let mask = ev.masks.get(&leaf.table.to_lowercase()).cloned().flatten();
        let mut out = Vec::with_capacity(rows);
        let block = GROUP_BLOCK.min(rows);
        let (mut cs, mut ss, mut buf) = (vec![0u32; block], vec![0u32; block], Vec::new());
        let mut start = 0usize;
        while start < rows {
            let len = GROUP_BLOCK.min(rows - start);
            let (Some(cb), Some(sb)) = (cs.get_mut(..len), ss.get_mut(..len)) else {
                break;
            };
            rc.fill(start, cb, &mut buf);
            if let Some(rs) = &rs {
                rs.fill(start, sb, &mut buf);
            }
            for (i, (c, s)) in cb.iter().zip(sb.iter()).enumerate() {
                let hidden = mask
                    .as_ref()
                    .is_some_and(|m| !m.get(start + i).copied().unwrap_or(false));
                let slot = (*c as usize)
                    .min(ccard - 1)
                    .saturating_add((*s as usize).min(scard - 1).saturating_mul(ccard));
                out.push(if hidden {
                    HIDDEN
                } else {
                    u32::try_from(slot).unwrap_or(HIDDEN)
                });
            }
            start += len;
        }
        let alone = one_row_each(&out, slots);
        slot_of.push((leaf.table.clone(), Arc::new(out), alone));
    }

    // each slot's leaf values, slot after slot
    let width = leaves.len();
    let mut leaf_vals: Vec<Out> = vec![Out::Blank; slots.saturating_mul(width)];
    let mut kinds = vec![Kind::Real; width];
    for (lx, leaf) in leaves.iter().enumerate() {
        let Some((_, rows, alone)) = slot_of.iter().find(|(t, ..)| t.eq_ignore_ascii_case(&leaf.table))
        else {
            continue;
        };
        let (rows, alone) = (Arc::clone(rows), *alone);
        let mut set = |slot: usize, out: Out| {
            if out != Out::Blank
                && let Some(x) = slot
                    .checked_mul(width)
                    .and_then(|at| at.checked_add(lx))
                    .and_then(|at| leaf_vals.get_mut(at))
            {
                *x = out;
            }
        };
        let read = if alone {
            values_alone(ev, leaf, &rows, &mut set)?
        } else {
            let (accs, read) = ev.leaf_accs(leaf, &rows, slots)?;
            for (slot, acc) in accs.into_iter().enumerate() {
                set(slot, read.finish(leaf.agg, acc));
            }
            read
        };
        if let Some(k) = kinds.get_mut(lx) {
            *k = read.result(leaf.agg);
        }
    }
    let leaves_of = |slot: usize| -> &[Out] {
        let at = slot.saturating_mul(width);
        leaf_vals.get(at..at.saturating_add(width)).unwrap_or_default()
    };
    // the rows: the slots where a value is not blank (as the evaluated rows show), and each
    // point's value
    let values: Vec<(usize, &super::Ir)> = fields
        .iter()
        .enumerate()
        .filter_map(|(i, f)| match f {
            Field::Value(ir) => Some((i, ir)),
            Field::Group(_) => None,
        })
        .collect();
    let npts = point_cols.len();
    let mut present = vec![false; slots];
    let mut ys: Vec<Option<f64>> = vec![None; slots.saturating_mul(npts)];
    let mut n_rows = 0usize;
    for (slot, shown_here) in present.iter_mut().enumerate() {
        let lv = leaves_of(slot);
        if lv.iter().all(|o| *o == Out::Blank) {
            continue;
        }
        for (i, ir) in &values {
            let o = eval(ir, lv, &kinds).map_err(Fail::from)?;
            *shown_here |= o != Out::Blank;
            if let Some(j) = point_cols.iter().position(|p| p == i)
                && let Some(y) = slot
                    .checked_mul(npts)
                    .and_then(|at| ys.get_mut(at.saturating_add(j)))
            {
                *y = point_y(&o);
            }
        }
        n_rows = n_rows.saturating_add(usize::from(*shown_here));
    }
    if n_rows > ev.ctx.limits.rows_per_visual {
        return unsupported("more rows than a chart's whole result holds");
    }
    let is_present = |c: usize, s: usize| {
        s.checked_mul(ccard)
            .and_then(|at| at.checked_add(c))
            .and_then(|at| present.get(at))
            .copied()
            .unwrap_or(false)
    };
    let mut cat_here = vec![false; ccard];
    let mut ser_here = vec![false; scard];
    for (slot, p) in present.iter().enumerate() {
        if *p {
            if let Some(x) = cat_here.get_mut(slot % ccard) {
                *x = true;
            }
            if let Some(x) = ser_here.get_mut(slot / ccard) {
                *x = true;
            }
        }
    }

    // the legend's values, each told apart as its JSON text is, in their order
    let svalues: Option<&Values> = sdata.as_ref().map(|d| &d.values);
    let mut series: Vec<usize> = (0..scard)
        .filter(|s| ser_here.get(*s).copied().unwrap_or(false))
        .collect();
    if sdata.is_some() {
        let mut seen = HashSet::new();
        for s in &series {
            if !seen.insert(cell_json(&value_at(svalues, *s)).to_string()) {
                return unsupported("two legend values written alike");
            }
        }
        let lang = ev.ctx.text_order();
        series.sort_by(|a, b| compare(lang, &cell_of(svalues, *a), &cell_of(svalues, *b)));
        if series.windows(2).any(
            |w| matches!(w, [a, b] if compare(lang, &cell_of(svalues, *a), &cell_of(svalues, *b)).is_eq()),
        ) {
            return unsupported("two legend values sorted alike");
        }
        if ser_desc {
            series.reverse();
        }
    }
    let mut ser_at = vec![0usize; scard];
    for (k, s) in series.iter().enumerate() {
        if let Some(x) = ser_at.get_mut(*s) {
            *x = k;
        }
    }
    let nser = series.len().max(1);

    // the axis' values in its order (a sorted dictionary as it is, else its values sorted), each
    // placed once; the blank, without a place, after them
    let mut placed: Vec<(f64, u32)> = Vec::new();
    let mut dates = None;
    for (c, here) in cat_here.iter().enumerate() {
        if !*here || c == 0 {
            continue;
        }
        if c >= cdata.values.len() {
            continue;
        }
        if cdata.values.is_blank(c) {
            return unsupported("a blank axis value besides the blank");
        }
        let (t, date) = place(&cdata.values.cell(c)).map_err(|r| Fail::Unsupported(r.to_string()))?;
        if *dates.get_or_insert(date) != date {
            return unsupported("dates and numbers on one axis");
        }
        placed.push((t, u32::try_from(c).unwrap_or(u32::MAX)));
    }
    if placed.windows(2).any(|w| matches!(w, [a, b] if a.0 >= b.0)) {
        placed.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    }
    if placed.windows(2).any(|w| matches!(w, [a, b] if a.0 == b.0)) {
        return unsupported("two axis values at one place");
    }
    let blank = cat_here.first().copied().unwrap_or(false);
    let cats = placed.len().saturating_add(usize::from(blank));
    let lines = nser.saturating_mul(npts.max(1));

    // the categories in the rows' order, each with its place on the axis: up, the blank first
    // (it sorts first); down, last
    let order: Vec<(usize, usize)> = {
        let by_place = placed.iter().enumerate().map(|(p, (_, c))| (p, *c as usize));
        let blank_row = blank.then_some((cats.saturating_sub(1), 0usize));
        if cat_desc {
            by_place.rev().chain(blank_row).collect()
        } else {
            blank_row.into_iter().chain(by_place).collect()
        }
    };
    // the legend's values in the order of their first row
    let first_rows: Vec<usize> = if ser_first {
        series.clone()
    } else {
        let mut seen = vec![false; scard];
        let mut out = Vec::with_capacity(series.len());
        'rows: for (_, c) in &order {
            for s in &series {
                if is_present(*c, *s) && !seen.get(*s).copied().unwrap_or(true) {
                    if let Some(x) = seen.get_mut(*s) {
                        *x = true;
                    }
                    out.push(*s);
                    if out.len() == series.len() {
                        break 'rows;
                    }
                }
            }
        }
        out
    };

    // as `keep_points`: stretches of equal numbers of categories, at least as many as two points
    // a line and stretch allow, then the most whose categories kept stay within the budget
    // (`bicraft_render::most_bins`); in each, each line's lowest and highest point, the first
    // met among equal ones (in the rows' order), and the ends
    let reduced = cats.saturating_mul(nser) > bicraft_render::MAX_POINTS;
    let (keep_cat, kept) = if reduced {
        // each line's points in the rows' order, read once: (place, category, line, value)
        let nv = npts.max(1);
        let mut pts: Vec<(u32, u32, u32, f64)> = Vec::new();
        for (p, c) in &order {
            for s in &series {
                let Some(slot) = s.checked_mul(ccard).and_then(|x| x.checked_add(*c)) else {
                    continue;
                };
                if !present.get(slot).copied().unwrap_or(false) {
                    continue;
                }
                let si = ser_at.get(*s).copied().unwrap_or(0);
                for j in 0..npts {
                    let y = slot
                        .checked_mul(npts)
                        .and_then(|at| ys.get(at.saturating_add(j)))
                        .copied()
                        .flatten();
                    let line = si.saturating_mul(nv).saturating_add(j);
                    if let (Some(y), Ok(p), Ok(c), Ok(line)) =
                        (y, u32::try_from(*p), u32::try_from(*c), u32::try_from(line))
                    {
                        pts.push((p, c, line, y));
                    }
                }
            }
        }
        // the ends and the blank, kept whatever the stretches
        let mut ends = vec![false; ccard];
        let mut n_ends = 0usize;
        for c in placed
            .first()
            .into_iter()
            .chain(placed.last())
            .map(|(_, c)| *c as usize)
            .chain(blank.then_some(0))
        {
            if let Some(k) = ends.get_mut(c)
                && !*k
            {
                *k = true;
                n_ends = n_ends.saturating_add(1);
            }
        }
        let kept_with = |bins: usize| -> (Vec<bool>, usize) {
            let mut keep_cat = ends.clone();
            let mut n = n_ends;
            let mut ext: Vec<Option<(f64, u32, f64, u32)>> = vec![None; bins.saturating_mul(lines)];
            for (p, c, line, y) in &pts {
                let b = (*p as usize).saturating_mul(bins) / cats.max(1);
                let Some(e) = ext.get_mut(b.saturating_mul(lines).saturating_add(*line as usize)) else {
                    continue;
                };
                match e {
                    None => *e = Some((*y, *c, *y, *c)),
                    Some(e) => {
                        if *y < e.0 {
                            (e.0, e.1) = (*y, *c);
                        }
                        if *y > e.2 {
                            (e.2, e.3) = (*y, *c);
                        }
                    }
                }
            }
            for (_, lo, _, hi) in ext.iter().flatten() {
                for c in [*lo, *hi] {
                    if let Some(k) = keep_cat.get_mut(c as usize)
                        && !*k
                    {
                        *k = true;
                        n = n.saturating_add(1);
                    }
                }
            }
            (keep_cat, n)
        };
        bicraft_render::most_bins(nser, lines, kept_with)
    } else {
        // every point fits: every row, chosen again (to the same) from the rows made
        (cat_here, cats)
    };

    // the analysis lines, from every row (once reduced, the caller sees the points kept only)
    let asked = reduced
        .then(|| super::analytics::asked(v, Some(ev.ctx.model)))
        .flatten();
    let lines = asked.and_then(|asked| {
        let at = |c: usize, s: usize| Some((u32::try_from(c).ok()?, u32::try_from(s).ok()?));
        let present = |(c, s): &(usize, usize)| is_present(*c, *s);
        // in the visual's order
        let rows: Vec<(u32, u32)> = if ser_first {
            let all = series
                .iter()
                .flat_map(|s| order.iter().map(move |(_, c)| (*c, *s)));
            all.filter(present).filter_map(|(c, s)| at(c, s)).collect()
        } else {
            let all = order
                .iter()
                .flat_map(|(_, c)| series.iter().map(move |s| (*c, *s)));
            all.filter(present).filter_map(|(c, s)| at(c, s)).collect()
        };
        let coded = Coded {
            rows,
            axis: (ci, &cdata.values),
            legend: li.zip(svalues),
            points: &point_cols,
            ys: &ys,
            cards: ccard,
        };
        bicraft_render::lines::of_rows(&asked, &columns, &[], &coded)
    });

    // the rows of the categories kept (the caller sorts them)
    let cvalues = Some(&cdata.values);
    let mut rows: Vec<Vec<Out>> = Vec::new();
    for (_, c) in &order {
        if !keep_cat.get(*c).copied().unwrap_or(false) {
            continue;
        }
        for s in &series {
            let Some(slot) = s.checked_mul(ccard).and_then(|x| x.checked_add(*c)) else {
                continue;
            };
            if !present.get(slot).copied().unwrap_or(false) {
                continue;
            }
            let lv = leaves_of(slot);
            let row = fields.iter().map(|f| {
                Ok(match f {
                    Field::Group(g) if *g == gc => cell_of(cvalues, *c),
                    Field::Group(_) => cell_of(svalues, *s),
                    Field::Value(ir) => eval(ir, lv, &kinds)?,
                })
            });
            rows.push(row.collect::<Result<_, super::currency::Wrong>>()?);
        }
    }
    let meta = reduced.then(|| {
        let mut m = Map::new();
        m.insert("kept".into(), json!(kept));
        m.insert("sampled".into(), json!(cats));
        if sdata.is_some() {
            let firsts: Vec<Value> = first_rows
                .iter()
                .take(crate::visual_rows::MAX_WINDOW)
                .map(|s| cell_json(&value_at(svalues, *s)))
                .collect();
            m.insert("series".into(), Value::Array(firsts));
        }
        if let Some(l) = lines {
            m.insert(super::analytics::LINES.into(), l);
        }
        Value::Object(m)
    });
    Ok(Grid {
        columns,
        is_group,
        groups,
        rows,
        ignored,
        total: if meta.is_some() {
            Total::Counted(n_rows)
        } else {
            Total::All
        },
        reduced: meta,
    })
}
