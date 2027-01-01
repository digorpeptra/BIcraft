//! Two field options of a visual, applied to its evaluated data (docs/formats/pbir.md "Show
//! value as" and "Show items with no data"):
//!
//! - **Show items with no data** (`queryState.<role>.showAll`): the category values of a
//!   show-all role that no row has a value for are listed too, with blank values. They are the
//!   rows of the field's table that pass the visual's filters (a filter on the field's table
//!   keeps its rows out; a filter on another table does not, as a filter on a fact table does
//!   not filter its dimension), and several show-all fields of one table list the combinations
//!   its rows hold (several tables: every combination of each table's).
//! - **Show value as** (`FieldBinding::show_as`): each value of the field divided by its total
//!   in the scope Desktop's `ScopedEval` names (none: the grand total; the matrix's column
//!   fields: its column's total; its row fields: its row's total). The totals are the visual
//!   evaluated again at that scope (a ratio's total is the ratio of the totals, as Desktop
//!   evaluates it), so the percentages are exact; a blank or zero total gives a blank, like
//!   `DIVIDE`. The data column is named `%GT …` (`%CT`, `%RT`) and formatted `0.00%`.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use bicraft_report::{ShowAs, Visual};
use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::columns::ColumnRows;
use super::every::Every;
use super::{Ctx, Fail, Grid, Item, Miss, Out, Query, general, grid, matrix, out_json};

/// Most category combinations "Show items with no data" lists (beyond, the note says so).
const MAX_ITEMS: usize = 100_000;

/// The text key of some cells (equal cells, equal keys).
pub(super) fn key_of<'a>(cells: impl Iterator<Item = &'a Out>) -> String {
    Value::Array(cells.map(out_json).collect()).to_string()
}

/// A column value as a grid cell.
fn cell_of(v: &CellValue) -> Out {
    match v {
        CellValue::Null => Out::Blank,
        v => Out::Cell(v.clone()),
    }
}

/// Why Power BI Desktop leaves "Show items with no data" off in `v`, if it does: a value shown as
/// a percentage of the grand total (Desktop 2.159.1231.0 draws the visual without the empty
/// categories and flags it: the two options are not compatible; docs/formats/pbir.md).
pub(crate) fn show_all_conflict(v: &Visual) -> Option<String> {
    v.fields
        .iter()
        .any(|b| b.show_as == Some(ShowAs::GrandTotal))
        .then(|| {
            "Show items with no data is not compatible with a percentage of the grand total: \
             Power BI Desktop leaves it off in this visual"
                .to_string()
        })
}

/// Adds to `grid` the rows of the show-all roles' category values that it lacks ("Show items
/// with no data"). `Err` says why they could not be listed (the grid is then unchanged).
pub(super) fn add_items_with_no_data(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    grid: &mut Grid,
    filters: &[Item],
) -> Result<(), String> {
    let query = v.visual_extra.get("query");
    let any_show_all = v
        .fields
        .iter()
        .any(|b| bicraft_report::query::show_all(query, &b.role));
    if any_show_all && let Some(why) = show_all_conflict(v) {
        return Err(why);
    }
    let shown = v.fields.len();
    let is_group = |i: usize| grid.is_group.get(i).copied().unwrap_or(false);
    let all: Vec<usize> = (0..shown)
        .filter(|i| {
            is_group(*i)
                && v.fields
                    .get(*i)
                    .is_some_and(|b| bicraft_report::query::show_all(query, &b.role))
        })
        .collect();
    if all.is_empty() {
        return Ok(());
    }
    let others: Vec<usize> = (0..shown).filter(|i| is_group(*i) && !all.contains(i)).collect();
    // the show-all fields by table, in field order
    let mut tables: Vec<(String, Vec<(usize, String)>)> = Vec::new();
    for &i in &all {
        let Some(Some((t, c))) = grid.groups.get(i) else {
            return Err("a show-all field is not a model column".into());
        };
        match tables.iter_mut().find(|(x, _)| x.eq_ignore_ascii_case(t)) {
            Some((_, cols)) => cols.push((i, c.clone())),
            None => tables.push((t.clone(), vec![(i, c.clone())])),
        }
    }
    let names: Vec<String> = tables.iter().map(|(t, _)| t.clone()).collect();
    let masks = general::masks(ctx, filters, &names).map_err(Fail::reason)?;
    // each table's combinations, then every combination across the tables
    let mut combos: Vec<Vec<(usize, Out)>> = vec![Vec::new()];
    for (t, cols) in &tables {
        let data = cols
            .iter()
            .map(|(_, c)| ctx.column(t, c))
            .collect::<Result<Vec<_>, Miss>>()
            .map_err(|m| Fail::Miss(m).reason())?;
        let rows = data.first().map_or(0, |d| d.codes.len());
        let mask = masks.get(&t.to_lowercase()).cloned().flatten();
        let mut seen: HashSet<String> = HashSet::new();
        let mut own: Vec<Vec<(usize, Out)>> = Vec::new();
        for r in 0..rows {
            if mask.as_ref().is_some_and(|m| !m.get(r).copied().unwrap_or(false)) {
                continue;
            }
            let tuple: Vec<(usize, Out)> = cols
                .iter()
                .zip(&data)
                .map(|((i, _), d)| {
                    let value = d
                        .codes
                        .get(r)
                        .and_then(|k| usize::try_from(k).ok())
                        .map_or(Out::Blank, |k| cell_of(&d.values.cell(k)));
                    (*i, value)
                })
                .collect();
            if seen.insert(key_of(tuple.iter().map(|(_, o)| o))) {
                own.push(tuple);
                if own.len() > MAX_ITEMS {
                    return Err(format!("more than {MAX_ITEMS} items with no data"));
                }
            }
        }
        let mut next = Vec::new();
        for c in &combos {
            for o in &own {
                let mut x = c.clone();
                x.extend(o.iter().cloned());
                next.push(x);
                if next.len() > MAX_ITEMS {
                    return Err(format!("more than {MAX_ITEMS} items with no data"));
                }
            }
        }
        combos = next;
    }
    // the other categories: the combinations the visual shows
    let groups: Vec<usize> = (0..shown).filter(|i| is_group(*i)).collect();
    let mut present: HashSet<String> = HashSet::new();
    let mut outer: Vec<Vec<Out>> = Vec::new();
    let mut outer_seen: HashSet<String> = HashSet::new();
    for row in &grid.rows {
        present.insert(key_of(groups.iter().map(|i| row.get(*i).unwrap_or(&Out::Blank))));
        let o: Vec<Out> = others
            .iter()
            .map(|i| row.get(*i).cloned().unwrap_or(Out::Blank))
            .collect();
        if outer_seen.insert(key_of(o.iter())) {
            outer.push(o);
        }
    }
    if others.is_empty() && outer.is_empty() {
        outer.push(Vec::new());
    }
    let width = grid.is_group.len();
    let mut added: Vec<Vec<Out>> = Vec::new();
    for o in &outer {
        for c in &combos {
            let mut row = vec![Out::Blank; width];
            for (i, x) in others.iter().zip(o) {
                if let Some(slot) = row.get_mut(*i) {
                    *slot = x.clone();
                }
            }
            for (i, x) in c {
                if let Some(slot) = row.get_mut(*i) {
                    *slot = x.clone();
                }
            }
            if present.insert(key_of(groups.iter().map(|i| row.get(*i).unwrap_or(&Out::Blank)))) {
                added.push(row);
                if added.len() > MAX_ITEMS {
                    return Err(format!("more than {MAX_ITEMS} items with no data"));
                }
            }
        }
    }
    grid.rows.append(&mut added);
    Ok(())
}

/// One percentage field: its position, and the positions of the grouping fields its total
/// keeps.
struct Target {
    at: usize,
    scope: Vec<usize>,
}

fn targets(v: &Visual, is_group: &[bool]) -> Vec<Target> {
    let group = |i: usize| is_group.get(i).copied().unwrap_or(false);
    v.fields
        .iter()
        .enumerate()
        .filter(|(i, _)| !group(*i))
        .filter_map(|(at, b)| {
            let kind = b.show_as?;
            let scope = match kind.scope_role() {
                None => Vec::new(),
                Some(role) => v
                    .fields
                    .iter()
                    .enumerate()
                    .filter(|(j, x)| group(*j) && x.role.eq_ignore_ascii_case(role))
                    .map(|(j, _)| j)
                    .collect(),
            };
            Some(Target { at, scope })
        })
        .collect()
}

/// The totals of `v` at the grouping fields `kept` (positions in `v.fields`): one row of
/// `v.fields.len()` cells per member combination of the kept fields.
pub(super) fn totals_at(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    is_group: &[bool],
    filters: &[Item],
    kept: &[usize],
) -> Result<Vec<Vec<Out>>, Fail> {
    let width = v.fields.len();
    if kept.is_empty() {
        return Ok(vec![general::totals(ctx, v, filters)?]);
    }
    let mut out = Vec::new();
    let keep: Vec<bool> = (0..width)
        .map(|i| !is_group.get(i).copied().unwrap_or(false) || kept.contains(&i))
        .collect();
    let pv = matrix::with_fields(v, &keep);
    let q = Query {
        filters,
        extra: &[],
        conditions: false,
        counted: 0,
    };
    let grid = grid(ctx, &pv, &q)?;
    let at: Vec<usize> = (0..width)
        .filter(|i| keep.get(*i).copied().unwrap_or(false))
        .collect();
    for r in &grid.rows {
        let mut full = vec![Out::Blank; width];
        for (j, x) in r.iter().take(at.len()).enumerate() {
            if let Some(slot) = at.get(j).and_then(|i| full.get_mut(*i)) {
                *slot = x.clone();
            }
        }
        out.push(full);
    }
    Ok(out)
}

fn ratio(value: Option<f64>, total: Option<&Out>) -> Option<f64> {
    let den = match total {
        Some(Out::Num(x)) => Some(*x),
        Some(Out::Cell(c)) => super::as_num(c),
        _ => None,
    };
    match (value, den) {
        (Some(x), Some(d)) if d != 0.0 && (x / d).is_finite() => Some(x / d),
        _ => None,
    }
}

/// The row cells as grid cells (for their keys).
fn cells(row: &Value) -> Vec<Out> {
    row.as_array()
        .into_iter()
        .flatten()
        .map(|x| match x {
            Value::Null => Out::Blank,
            Value::Number(n) => match n.as_i64() {
                Some(n) => super::whole_out(n.into()),
                None => Out::Num(n.as_f64().unwrap_or(0.0)),
            },
            other => Out::Cell(CellValue::Text(other.to_string())),
        })
        .collect()
}

/// The totals of one scope by the key of its members, and the grouping fields it keeps.
struct Scoped {
    at: usize,
    scope: Vec<usize>,
    totals: Rc<HashMap<String, Vec<Out>>>,
}

impl Scoped {
    /// The key of a row's members, from its `cells` as they are written.
    fn key(&self, cells: &Value) -> String {
        let c = self::cells(cells);
        key_of(self.scope.iter().map(|i| c.get(*i).unwrap_or(&Out::Blank)))
    }

    fn total(&self, key: &str) -> Option<&Out> {
        self.totals.get(key).and_then(|r| r.get(self.at))
    }

    /// Divides the value of a row as it is written.
    fn divide(&self, row: &mut Value) {
        let key = self.key(row);
        if let Some(cell) = row.get_mut(self.at) {
            *cell = ratio(cell.as_f64(), self.total(&key)).map_or(Value::Null, |x| json!(x));
        }
    }

    /// Divides the values of rows kept as columns, each scope's total found once.
    fn divide_every(&self, rows: &mut ColumnRows) {
        let numbered = rows.numbered(&self.scope);
        let totals: Vec<Option<&Out>> = numbered
            .first
            .iter()
            .map(|r| {
                let mut row = vec![Value::Null; rows.columns()];
                for c in &self.scope {
                    if let Some(x) = row.get_mut(*c) {
                        *x = rows.value(*r as usize, *c);
                    }
                }
                self.total(&self.key(&Value::Array(row)))
            })
            .collect();
        let shares: Vec<Option<f64>> = numbered
            .of
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let total = totals.get(*n as usize).copied().flatten();
                ratio(rows.value(i, self.at).as_f64(), total)
            })
            .collect();
        rows.replace(self.at, true, |i| {
            shares.get(i).copied().flatten().map_or(Out::Blank, Out::Num)
        });
    }
}

/// Rewrites the percentage fields of `d` (visual `v`'s data, whose grouping fields are
/// `is_group`): the rows, those kept in `every`, the table total and the matrix subtotals; names
/// and formats their columns. `Err` says why the totals could not be evaluated (`d` then keeps the
/// values).
pub(super) fn apply_show_value_as(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    is_group: &[bool],
    filters: &[Item],
    d: &mut Value,
    every: Option<&mut Every>,
) -> Result<(), Fail> {
    let targets = targets(v, is_group);
    if targets.is_empty() {
        return Ok(());
    }
    // which grouping fields each part of the data keeps
    let all_groups: Vec<usize> = (0..v.fields.len())
        .filter(|i| is_group.get(*i).copied().unwrap_or(false))
        .collect();
    let subtotal_levels: Vec<(usize, usize)> = d
        .get("subtotals")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|l| {
            let n = |k: &str| l.get(k).and_then(Value::as_u64).unwrap_or(0) as usize;
            (n("rows"), n("columns"))
        })
        .collect();
    let role_groups = |role: &str| -> Vec<usize> {
        all_groups
            .iter()
            .copied()
            .filter(|i| {
                v.fields
                    .get(*i)
                    .is_some_and(|b| b.role.eq_ignore_ascii_case(role))
            })
            .collect()
    };
    let (rows_g, cols_g) = (role_groups("Rows"), role_groups("Columns"));
    // the totals of each part, every one evaluated before a value is divided
    let mut cache: HashMap<Vec<usize>, Rc<HashMap<String, Vec<Out>>>> = HashMap::new();
    let wider = super::wider::kept(ctx, v, is_group);
    let mut scoped = |kept: &[usize]| -> Result<Vec<Scoped>, Fail> {
        let mut out = Vec::with_capacity(targets.len());
        for t in &targets {
            let scope: Vec<usize> = t.scope.iter().copied().filter(|i| kept.contains(i)).collect();
            let totals = match cache.get(&scope) {
                Some(made) => Rc::clone(made),
                None => {
                    // keyed by the cells' JSON, as the data rows are
                    let keyed = totals_at(ctx, v, is_group, filters, &scope)?
                        .into_iter()
                        .map(|row| {
                            let c = cells(&Value::Array(row.iter().map(out_json).collect()));
                            (
                                key_of(scope.iter().map(|i| c.get(*i).unwrap_or(&Out::Blank))),
                                row,
                            )
                        })
                        .collect();
                    let made = Rc::new(keyed);
                    cache.insert(scope.clone(), Rc::clone(&made));
                    made
                }
            };
            out.push(Scoped {
                at: t.at,
                scope,
                totals,
            });
        }
        Ok(out)
    };
    let on_rows = scoped(&all_groups)?;
    let on_total = match d.get("totals") {
        Some(_) => scoped(&[])?,
        None => Vec::new(),
    };
    let on_levels = subtotal_levels
        .iter()
        .map(|(r, c)| {
            if let Some(kept) = &wider {
                return scoped(kept);
            }
            let kept: Vec<usize> = rows_g
                .iter()
                .take(*r)
                .chain(cols_g.iter().take(*c))
                .copied()
                .collect();
            scoped(&kept)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let divide = |rows: Option<&mut Value>, by: &[Scoped]| {
        for row in rows.and_then(Value::as_array_mut).into_iter().flatten() {
            by.iter().for_each(|t| t.divide(row));
        }
    };
    divide(d.get_mut("rows"), &on_rows);
    if let Some(row) = d.get_mut("totals") {
        on_total.iter().for_each(|t| t.divide(row));
    }
    for (k, by) in on_levels.iter().enumerate() {
        let level = d.get_mut("subtotals").and_then(|s| s.get_mut(k));
        divide(level.and_then(|l| l.get_mut("data")), by);
    }
    if let Some(e) = every {
        on_rows.iter().for_each(|t| t.divide_every(&mut e.main.rows));
        for (part, by) in e.levels.iter_mut().zip(&on_levels) {
            if let Some(p) = part {
                by.iter().for_each(|t| t.divide_every(&mut p.rows));
            }
        }
    }
    // the columns: Desktop's name (`%GT Sum of Amount`, unless renamed) and a percent format
    if let Some(cols) = d.get_mut("columns").and_then(Value::as_array_mut) {
        for t in &targets {
            let Some(b) = v.fields.get(t.at) else {
                continue;
            };
            let Some(col) = cols.get_mut(t.at).and_then(Value::as_object_mut) else {
                continue;
            };
            if b.display_name.is_none() {
                let kind: ShowAs = b.show_as.unwrap_or(ShowAs::GrandTotal);
                let name = col.get("name").and_then(Value::as_str).unwrap_or_default();
                let name = format!("{} {name}", kind.prefix());
                col.insert("name".into(), json!(name));
            }
            col.insert(
                "format_string".into(),
                json!(crate::desktop_defaults::PERCENT_FORMAT),
            );
            if let Some(k) = b.show_as {
                col.insert("show_as".into(), json!(k.as_str()));
            }
        }
    }
    Ok(())
}
