//! A DirectQuery fact grouped by the years or the months of its dates, and not by day, for the measures that move the dates by
//! whole periods (G238, BIcraft's own design, `preview_dq_agg.rs` and docs/formats/model-objects.md "Dates grouped by
//! period").
//!
//! Role: convert date (direct-query)
//!
//! Last year's sales by client read the days of the calendar, so the groups had a day as their key: nearly as many as the
//! rows. Where the visual and its filters tell the days apart by the year only, and the measures move them by a year, a sale
//! counts the same on whichever day of its year it stands: each group is put on the first day of its period ([`Periods`]),
//! and the rest of the visual is computed as if the source had grouped by day.
//!
//! A period is a combination of the other columns read of the calendar, with one of its own columns more when these do not do.
//! It is taken when the calendar has every day once from its first to its last; each period is one run of days,
//! of whole months; and each function of the measures ([`composite::Shift`]) gives, for each period, whole periods. What such a
//! function gives for several periods is then whole periods too: it depends on the first and the last day, or moves each
//! run of days.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use bicraft_data::CellValue;
use bicraft_model::{Column, DataType, SemanticModel, Table};
use bicraft_report::{FieldRef, Visual};

use super::super::super::filters::{Applied, Item, Operand};
use super::super::super::store::{ColData, LiteralTable};
use super::super::super::{general, plan};
use super::super::{Fetched, Pushed, counted};
use super::{
    Dim, Grouped, MAX_READ_WHOLE, MAX_SPLIT_SLOW, combinations, data_column, dim_col, dim_key, factor,
    levels, others, whole, whole_by,
};
use crate::Session;

/// Most columns of a calendar tried beside those the visual reads.
const MAX_TRIED: usize = 12;

/// The days of a dimension as its groups stand on them.
pub(super) struct Periods {
    /// The column of the days.
    day: String,
    /// For each period, told by the other columns read of the dimension in their order: the key and the day of its first day.
    first: HashMap<Vec<Option<others::Id>>, (CellValue, CellValue)>,
}

impl Periods {
    /// How many there are.
    pub(super) fn count(&self) -> usize {
        self.first.len()
    }
}

/// The columns of the groups that a dimension's periods stand for: they are not asked of the source.
pub(super) fn left_out(j: usize, d: &Dim<'_>) -> Vec<String> {
    let Some(p) = &d.periods else {
        return Vec::new();
    };
    let day = d.cols.iter().position(|c| c.name == p.day);
    let mut out: Vec<String> = day.map(|k| dim_col(d.pass, j, k)).into_iter().collect();
    if !d.keyless {
        out.push(dim_key(d.pass, j));
    }
    out
}

/// Finds the periods of the dimensions of `g` whose days only the functions that move them read, where the groups by day would
/// be many (whatever their number in the tests that ask for it).
pub(super) fn find<'m>(
    s: &Session,
    model: &'m SemanticModel,
    g: &mut Grouped<'m>,
    (v, applied): (&Visual, &Applied),
    pushed: &[(&Table, Vec<Pushed>)],
) {
    if g.parts.shifts.is_empty() || !(s.direct_query.counted || counted::large(s, model, g.table)) {
        return;
    }
    for j in 0..g.dims.len() {
        let Some((extra, periods)) = of(s, model, g, j, (v, applied), pushed) else {
            continue;
        };
        if let Some(d) = g.dims.get_mut(j) {
            if let Some(c) = extra {
                d.col(c);
            }
            d.periods = Some(Arc::new(periods));
        }
    }
}

/// The periods of the `j`-th dimension, with the column of its own they take beside those read.
fn of<'m>(
    s: &Session,
    model: &'m SemanticModel,
    g: &Grouped<'m>,
    j: usize,
    (v, applied): (&Visual, &Applied),
    pushed: &[(&Table, Vec<Pushed>)],
) -> Option<(Option<&'m Column>, Periods)> {
    let d = g.dims.get(j)?;
    let t = d.table;
    let shifts: Vec<&super::composite::Shift<'m>> = g
        .parts
        .shifts
        .iter()
        .filter(|x| std::ptr::eq(x.dates.0, t))
        .collect();
    let name = &shifts.first()?.dates.1;
    let same = |n: &str| n.eq_ignore_ascii_case(name);
    let day = data_column(t, name)?;
    let read = g
        .parts
        .columns
        .iter()
        .filter(|(x, n)| std::ptr::eq(*x, t) && same(n));
    if d.apart
        || !d.keyed
        || !d.vals.is_empty()
        || (d.key_read && !std::ptr::eq(d.key, day))
        || g.parts.dates_read
        || day.data_type != DataType::DateTime
        || !shifts.iter().all(|x| same(&x.dates.1))
        || read.count() != g.parts.shifts_read(t)
        || g.dims.iter().any(|x| x.after == Some(j))
        || g.keys.iter().any(|k| std::ptr::eq(*k, d.fk))
        || shown(v, applied, t, name)
        || t.columns
            .iter()
            .any(|c| c.sort_by_column.as_deref().is_some_and(same))
    {
        return None;
    }
    // the groups there would be by day
    let held = whole(s, model, d, pushed)?.0;
    if held.rows == 0 || held.rows > MAX_READ_WHOLE {
        return None;
    }
    if !s.direct_query.counted {
        let values = |c: &Column| counted::values(s, model, g.table, c).map_or(1.0, factor);
        let mut groups = g.keys.iter().map(|c| values(c)).product::<f64>() * factor(held.rows);
        for (i, x) in g.dims.iter().enumerate().filter(|(_, x)| x.keyed) {
            if i != j {
                groups *= factor(combinations(x, &whole(s, model, x, pushed)?.0));
            }
        }
        if groups < MAX_SPLIT_SLOW {
            return None;
        }
    }
    let rest = |more: Option<&'m Column>| -> Vec<&'m Column> {
        let read = d.cols.iter().copied().chain(more);
        read.filter(|c| !std::ptr::eq(*c, day)).collect()
    };
    if let Some(p) = periods(model, (d.key, day), &held, &rest(None), &shifts) {
        return Some((None, p));
    }
    // a year or a month of the calendar's own, the fewest periods first
    let others = t.columns.iter().filter(|c| {
        c.expression.is_none()
            && !c.is_row_number()
            && c.data_type == DataType::Int64
            && !std::ptr::eq(*c, d.key)
            && !d.cols.iter().any(|x| std::ptr::eq(*x, *c))
    });
    let tried: Vec<&'m Column> = others.take(MAX_TRIED).collect();
    let mut all = vec![d.key, day];
    all.extend(rest(None));
    all.extend(tried.iter().copied());
    let mut wanted: Vec<&Column> = Vec::new();
    for c in all {
        if !wanted.iter().any(|x| std::ptr::eq(*x, c)) {
            wanted.push(c);
        }
    }
    let (held, _) = whole_by(s, model, t, &wanted, pushed)?;
    tried
        .into_iter()
        .filter_map(|c| {
            Some((
                Some(c),
                periods(model, (d.key, day), &held, &rest(Some(c)), &shifts)?,
            ))
        })
        .min_by_key(|(_, p)| p.count())
}

/// Whether the visual or a filter of it reads the column `name` of `t` itself.
fn shown(v: &Visual, applied: &Applied, t: &Table, name: &str) -> bool {
    let is =
        |table: &str, column: &str| t.name.eq_ignore_ascii_case(table) && column.eq_ignore_ascii_case(name);
    let of = |o: &Operand| match o {
        Operand::Col { table, column } | Operand::Agg { table, column, .. } => is(table, column),
        Operand::Measure { .. } => false,
    };
    let plan = plan(applied);
    v.fields.iter().any(|f| match &f.field {
        FieldRef::Column { table, column } | FieldRef::Aggregation { table, column, .. } => is(table, column),
        FieldRef::Measure { .. } => false,
        FieldRef::Other { .. } => true,
    }) || plan.values.iter().any(|c| c.operands().into_iter().any(of))
        || plan.items.iter().any(|it| match it {
            Item::Cond(c) => c.operands().into_iter().any(of),
            Item::TopN(n) => is(&n.table, &n.column) || of(&n.by),
        })
}

/// The periods that the columns `rest` make of the calendar `held`, when they are whole ones for every function of `shifts`.
fn periods(
    model: &SemanticModel,
    (key, day): (&Column, &Column),
    held: &LiteralTable,
    rest: &[&Column],
    shifts: &[&super::composite::Shift<'_>],
) -> Option<Periods> {
    if rest.is_empty() {
        return None;
    }
    let of = |c: &Column| held.columns.get(&c.name.to_lowercase()).map(Arc::clone);
    let (keys, days) = (of(key)?, of(day)?);
    let cols: Vec<Arc<ColData>> = rest.iter().map(|c| of(c)).collect::<Option<_>>()?;
    let ids = others::Ids::of(model);
    // each period: its first row, its first and last day, its days
    let mut found: HashMap<Vec<Option<others::Id>>, (usize, i64, i64, i64)> = HashMap::new();
    let (mut first, mut last) = (i64::MAX, i64::MIN);
    for r in 0..held.rows {
        let cell = super::cell(&days, r);
        let at = levels::day(&cell).filter(|d| cell == CellValue::DateTime(*d as f64))?;
        (first, last) = (first.min(at), last.max(at));
        let period: Vec<_> = cols.iter().map(|c| ids.id(&super::cell(c, r))).collect();
        // (all blank: as a row of no day)
        if period.iter().all(Option::is_none) {
            return None;
        }
        let p = found.entry(period).or_insert((r, at, at, 0));
        if at < p.1 {
            (p.0, p.1) = (r, at);
        }
        p.2 = p.2.max(at);
        p.3 = p.3.checked_add(1)?;
    }
    // every day once, and each period a run of whole months
    let run = |a: i64, b: i64| b.checked_sub(a).and_then(|n| n.checked_add(1));
    if run(first, last) != i64::try_from(held.rows).ok() {
        return None;
    }
    let starts: BTreeSet<i64> = found.values().map(|p| p.1).collect();
    let ends: BTreeSet<i64> = found.values().map(|p| p.2).collect();
    let date = bicraft_locale::calendar::civil_from_serial;
    let whole = |a: i64, b: i64| date(a).2 == 1 && b.checked_add(1).is_some_and(|b| date(b).2 == 1);
    // (a day twice makes another period longer than its days, or one of its own no run)
    if starts.len() != found.len()
        || !found
            .values()
            .all(|(_, a, b, n)| run(*a, *b) == Some(*n) && whole(*a, *b))
    {
        return None;
    }
    for x in shifts {
        for (_, a, b, _) in found.values() {
            let days: Vec<i64> = (*a..=*b).collect();
            for (from, to) in general::moved_dates(&x.function, &days, x.by, (12, 31)) {
                let (from, to) = (from.max(first), to.min(last));
                if from <= to && !(starts.contains(&from) && ends.contains(&to)) {
                    return None;
                }
            }
        }
    }
    let first = found
        .into_iter()
        .map(|(p, (r, ..))| (p, (super::cell(&keys, r), super::cell(&days, r))))
        .collect();
    Some(Periods {
        day: day.name.clone(),
        first,
    })
}

/// The groups `f` of `g`, whose columns are `fetched`, with the columns [`left_out`]: each on the first day of its period.
/// `None`: the source has a period the calendar had not when it was read.
pub(super) fn stand(
    model: &SemanticModel,
    g: &Grouped<'_>,
    f: &Fetched,
    fetched: &[Column],
) -> Option<Fetched> {
    let data = &*f.data;
    let mut columns = data.columns.clone();
    let ids = others::Ids::of(model);
    let named = |k: &str| {
        let mut of = fetched.iter();
        of.find(|c| c.source_column.as_ref().unwrap_or(&c.name) == k)
            .map(|c| c.name.to_lowercase())
    };
    for (j, d) in g.dims.iter().enumerate() {
        let Some(p) = &d.periods else { continue };
        let of: Vec<&Arc<ColData>> = d
            .cols
            .iter()
            .enumerate()
            .filter(|(_, c)| c.name != p.day)
            .map(|(k, _)| data.columns.get(&named(&dim_col(d.pass, j, k))?))
            .collect::<Option<_>>()?;
        let mut keys = Vec::with_capacity(data.rows);
        let mut days = Vec::with_capacity(data.rows);
        for r in 0..data.rows {
            let period: Vec<_> = of.iter().map(|c| ids.id(&super::cell(c, r))).collect();
            let (key, day) = match period.iter().all(Option::is_none) {
                true => (CellValue::Null, CellValue::Null),
                false => p.first.get(&period)?.clone(),
            };
            keys.push(key);
            days.push(day);
        }
        let mut put = |k: String, values: Vec<CellValue>| -> Option<()> {
            columns.insert(named(&k)?, Arc::new(ColData::from_stored(values).ok()?));
            Some(())
        };
        if !d.keyless {
            put(dim_key(d.pass, j), keys)?;
        }
        if let Some(k) = d.cols.iter().position(|c| c.name == p.day) {
            put(dim_col(d.pass, j, k), days)?;
        }
    }
    Some(Fetched {
        data: Arc::new(LiteralTable::of(data.rows, columns)),
        meta: Arc::clone(&f.meta),
    })
}
