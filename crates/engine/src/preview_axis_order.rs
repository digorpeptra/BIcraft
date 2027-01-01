//! The order of the members of a chart's axis or a matrix's rows in a visual sorted by a value, when
//! a legend, small multiples, matrix columns or deeper levels cut each member in pieces: members
//! follow their value whole, evaluated without the pieces (a distinct count or an average is not the
//! sum of its pieces), not that of their largest or smallest piece. A chart's categories are one
//! list; a matrix's members are sorted level by level, each under its parent. The pieces of one
//! member keep the order of the other grouping columns.
//!
//! Role: sort visual

use std::collections::HashMap;

use bicraft_report::{FieldBinding, FieldRef, Visual};

use super::{Ctx, Fail, Grid, Item, Out, Query, Sorter, grid, matrix, projections, show, sort_spec};

/// The visual types with a category axis along which marks are cut by a legend.
const TYPES: [&str; 13] = [
    "barChart",
    "clusteredBarChart",
    "hundredPercentStackedBarChart",
    "columnChart",
    "clusteredColumnChart",
    "hundredPercentStackedColumnChart",
    "lineChart",
    "areaChart",
    "stackedAreaChart",
    "hundredPercentStackedAreaChart",
    "lineClusteredColumnComboChart",
    "lineStackedColumnComboChart",
    "ribbonChart",
];

/// The role whose members are sorted whole: a chart's categories, a matrix's rows.
fn axis_role(v: &Visual) -> Option<&'static str> {
    let t = v.visual_type.as_deref()?;
    if t.eq_ignore_ascii_case("pivotTable") {
        return Some("Rows");
    }
    TYPES
        .iter()
        .any(|x| x.eq_ignore_ascii_case(t))
        .then_some("Category")
}

/// The fields of `v` that group by a column, those of its axis first.
fn axis_and_pieces(v: &Visual) -> (Vec<usize>, Vec<usize>) {
    let Some(role) = axis_role(v) else {
        return (Vec::new(), Vec::new());
    };
    let fields = v.fields.iter().enumerate();
    let (axis, pieces): (Vec<_>, Vec<_>) = fields
        .filter(|(_, b)| matches!(b.field, FieldRef::Column { .. }))
        .partition(|(_, b)| b.role.eq_ignore_ascii_case(role));
    let places = |x: Vec<(usize, &FieldBinding)>| x.into_iter().map(|(i, _)| i).collect();
    (places(axis), places(pieces))
}

/// The levels of the axis whose members are sorted, each with the ones above it: all of a chart's
/// categories at once, a matrix's rows one more at a time.
fn levels(v: &Visual, axis: &[usize]) -> Vec<Vec<usize>> {
    match axis_role(v) {
        Some("Rows") => (1..=axis.len())
            .filter_map(|n| axis.get(..n).map(<[usize]>::to_vec))
            .collect(),
        _ => vec![axis.to_vec()],
    }
}

/// Whether `v` is sorted by a value and its axis' members are cut in pieces.
pub(super) fn applies(v: &Visual) -> bool {
    let (axis, pieces) = axis_and_pieces(v);
    !axis.is_empty()
        && (!pieces.is_empty() || levels(v, &axis).len() > 1)
        && sort_spec(v, &projections(v))
            .first()
            .is_some_and(|(i, _)| !axis.contains(i) && !pieces.contains(i))
}

/// Sorts the rows of `g`, the result of `v` under `filters`, by the members of its axis; `Ok(false)`
/// when `v` is not such a visual ([`applies`]). `Err`: its members could not be evaluated whole.
pub(super) fn sort(ctx: &mut Ctx<'_>, v: &Visual, g: &mut Grid, filters: &[Item]) -> Result<bool, Fail> {
    if !applies(v) {
        return Ok(false);
    }
    let (axis, _) = axis_and_pieces(v);
    let grouping = |i: usize| g.is_group.get(i).copied().unwrap_or(false);
    let key = |r: &[Out], at: &[usize]| show::key_of(at.iter().map(|i| r.get(*i).unwrap_or(&Out::Blank)));
    // per level: the place of each member
    let mut places: Vec<(Vec<usize>, HashMap<String, usize>)> = Vec::new();
    for level in levels(v, &axis) {
        let keep: Vec<bool> = (0..v.fields.len())
            .map(|i| !grouping(i) || level.contains(&i))
            .collect();
        let whole = matrix::with_fields(v, &keep);
        let mut members = grid(
            ctx,
            &whole,
            &Query {
                filters,
                extra: &[],
                conditions: false,
                counted: 0,
            },
        )?;
        Sorter::new(ctx, &whole, &members.is_group, &members.groups).sort(&mut members.rows);
        let at: Vec<usize> = (0..whole.fields.len())
            .filter(|i| members.is_group.get(*i).copied().unwrap_or(false))
            .collect();
        let mut place = HashMap::new();
        for (n, r) in members.rows.iter().enumerate() {
            place.entry(key(r, &at)).or_insert(n);
        }
        places.push((level, place));
    }
    // the pieces in the order of their members, then the members in theirs
    let mut pieces = Sorter::new(ctx, v, &g.is_group, &g.groups);
    pieces.spec = (0..v.fields.len())
        .filter(|i| grouping(*i))
        .map(|i| (i, false))
        .collect();
    pieces.keys = super::sort_by_keys(ctx, &g.groups);
    pieces.sort(&mut g.rows);
    g.rows.sort_by_cached_key(|r| -> Vec<usize> {
        let place = |(level, place): &(Vec<usize>, HashMap<String, usize>)| {
            place.get(&key(r, level)).copied().unwrap_or(usize::MAX)
        };
        places.iter().map(place).collect()
    });
    Ok(true)
}
