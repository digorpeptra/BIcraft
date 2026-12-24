//! A query's `TABLE … WITH VISUAL SHAPE`: its rows placed on the axes the clause names, the
//! member combinations `DENSIFY` adds, and the query's `COLUMN`s over them evaluated as visual
//! calculations (`docs/formats/visual-calculations.md`, "Queries with a visual shape"; the clause
//! as learn.microsoft.com/dax/virtual-table-statement-dax describes it).
//!
//! Role: evaluate dax-expression visual

use std::collections::{HashMap, HashSet};

use bicraft_dax::ast::{ShapeColumn, VisualShape};
use bicraft_locale::collation::TextOrder;
use bicraft_vertipaq::system::TextStorage;

use super::super::Fail;
use super::super::general::V as Cell;
use super::super::{currency, store::Miss};
use super::{Ax, Calc, Key, Lv, MAX_DENSE, Matrix, V, evaluate};

const AXES: [Ax; 3] = [Ax::Rows, Ax::Cols, Ax::Pages];

/// The levels and the order of the axes of a visual shape.
#[derive(Debug, Clone, Default)]
pub(super) struct Axes {
    /// Per axis (rows, columns, small multiples), per level: how many of the axis's fields the
    /// levels through it hold (a `GROUP` of two columns is one level of two fields).
    ends: [Vec<usize>; 3],
    /// Per axis: its `ORDER BY` fields, each with whether it is descending.
    order: [Vec<(usize, bool)>; 3],
}

fn slot(ax: Ax) -> usize {
    match ax {
        Ax::Rows => 0,
        Ax::Cols => 1,
        Ax::Pages => 2,
    }
}

impl Axes {
    fn ends_of(&self, ax: Ax) -> &[usize] {
        self.ends.get(slot(ax)).map_or(&[], Vec::as_slice)
    }

    fn order_of(&self, ax: Ax) -> &[(usize, bool)] {
        self.order.get(slot(ax)).map_or(&[], Vec::as_slice)
    }

    pub(super) fn depth(&self, ax: Ax) -> usize {
        self.ends_of(ax).len()
    }

    /// How many fields the first `d` levels of `ax` hold.
    pub(super) fn fields_through(&self, ax: Ax, d: usize) -> usize {
        let ends = self.ends_of(ax);
        d.min(ends.len())
            .checked_sub(1)
            .and_then(|i| ends.get(i))
            .copied()
            .unwrap_or(0)
    }

    /// The level of the `k`-th field of `ax`.
    pub(super) fn level_at(&self, ax: Ax, k: usize) -> usize {
        self.ends_of(ax).iter().position(|end| k < *end).unwrap_or(0)
    }

    /// The fields `axis` (of the walked axes, outermost axis first) in the order their axes'
    /// `ORDER BY` gives, and which are descending.
    pub(super) fn order(&self, axis: &[usize]) -> (Vec<usize>, Vec<bool>) {
        let mut axes: Vec<Ax> = Vec::new();
        for f in axis {
            let of = AXES
                .into_iter()
                .find(|ax| self.order_of(*ax).iter().any(|(g, _)| g == f));
            if let Some(ax) = of.filter(|ax| !axes.contains(ax)) {
                axes.push(ax);
            }
        }
        axes.iter()
            .flat_map(|ax| self.order_of(*ax))
            .filter(|(f, _)| axis.contains(f))
            .copied()
            .unzip()
    }
}

/// A query's `COLUMN` over the shaped table.
pub(in super::super) struct Column {
    pub(in super::super) name: String,
    pub(in super::super) expression: String,
}

/// What the clause makes of the table's rows.
pub(in super::super) struct Shaped {
    /// The table's rows that are on the axes, then those `DENSIFY` adds; no added column.
    pub(in super::super) rows: Vec<Vec<Cell>>,
    /// How many of them are the table's own.
    pub(in super::super) own: usize,
    /// Per calculation: its value on each of `rows`. A date or a Currency is its number.
    pub(in super::super) values: Vec<Vec<Cell>>,
}

fn refused<T>(why: impl Into<String>) -> Result<T, Fail> {
    Err(Fail::Unsupported(why.into()))
}

fn invalid<T>(why: impl Into<String>) -> Result<T, Fail> {
    Err(Fail::Miss(Miss::Error(why.into())))
}

fn value(c: &Cell) -> V {
    match c {
        Cell::Blank => V::Blank,
        Cell::Num(x) | Cell::Date(x) => V::Num(*x),
        Cell::Whole(n) => V::Whole(*n),
        Cell::Cur(n) => V::Num(currency::to_f64(*n)),
        Cell::Text(s) => V::Text(s.clone()),
        Cell::Bool(b) => V::Bool(*b),
    }
}

fn cell(v: V) -> Cell {
    match v {
        V::Blank => Cell::Blank,
        V::Num(x) => Cell::Num(x),
        V::Whole(n) => Cell::Whole(n),
        V::Text(s) => Cell::Text(s),
        V::Bool(b) => Cell::Bool(b),
    }
}

/// One rollup group: the position of its `TOTAL` column.
struct Group {
    total: Option<usize>,
}

/// How many levels of an axis the row keeps: its leading groups that are not rolled up; `None` when
/// it keeps a group inside a rolled-up one, which is no member of the axis.
fn kept(groups: &[Group], row: &[Cell]) -> Result<Option<usize>, Fail> {
    let mut n = 0usize;
    let mut rolled = false;
    for g in groups {
        let total = match g.total.map(|t| row.get(t)) {
            None => false,
            Some(Some(Cell::Bool(b))) => *b,
            Some(_) => {
                return refused("a TOTAL column of a visual shape that is not true or false on every row");
            }
        };
        if rolled && !total {
            return Ok(None);
        }
        rolled = total;
        if !rolled {
            n = n.saturating_add(1);
        }
    }
    Ok(Some(n))
}

/// A member of an axis: its level and the values of the fields that level keeps.
type Member = (usize, Vec<(usize, Cell)>);

/// The rows of a table with columns `names` (`whole`: whether each holds whole numbers, by its type),
/// placed on the axes of `shape`, densified when it asks, and the calculations `columns` evaluated at
/// each.
pub(in super::super) fn evaluate_shape(
    names: &[String],
    whole: Vec<Option<bool>>,
    rows: Vec<Vec<Cell>>,
    shape: &VisualShape,
    columns: &[Column],
    lang: TextOrder,
    texts: TextStorage,
) -> Result<Shaped, Fail> {
    let width = names.len();
    let at = |c: &ShapeColumn| -> Result<usize, Fail> {
        let mut found = names
            .iter()
            .enumerate()
            .filter(|(_, n)| n.eq_ignore_ascii_case(&c.name))
            .map(|(i, _)| i);
        match (found.next(), found.next()) {
            (Some(i), None) => Ok(i),
            (None, _) => invalid(format!("WITH VISUAL SHAPE: the table has no column [{}]", c.name)),
            _ => invalid(format!(
                "WITH VISUAL SHAPE: the table has several columns named [{}]",
                c.name
            )),
        }
    };
    if let Some(c) = &shape.densify
        && names.iter().any(|n| n.eq_ignore_ascii_case(&c.name))
    {
        return invalid(format!("DENSIFY: the table already has a column [{}]", c.name));
    }
    let mut given = Axes::default();
    let mut groups: [Vec<Group>; 3] = Default::default();
    let mut m = Matrix {
        lang,
        texts,
        ..Matrix::default()
    };
    let mut used: HashSet<usize> = HashSet::new();
    for axis in &shape.axes {
        let ax = match axis.name.to_ascii_uppercase().as_str() {
            "ROWS" => Ax::Rows,
            "COLUMNS" => Ax::Cols,
            "ROWPAGES" => Ax::Pages,
            other => return refused(format!("axis {other} of a visual shape")),
        };
        let (Some(list), Some(ends), Some(order)) = (
            groups.get_mut(slot(ax)),
            given.ends.get_mut(slot(ax)),
            given.order.get_mut(slot(ax)),
        ) else {
            continue;
        };
        if !list.is_empty() {
            return invalid(format!("WITH VISUAL SHAPE: axis {} is given twice", axis.name));
        }
        let mut fields: Vec<usize> = Vec::new();
        for g in &axis.groups {
            let own = g.columns.iter().map(&at).collect::<Result<Vec<_>, _>>()?;
            let total = g.total.as_ref().map(at).transpose()?;
            for f in own.iter().chain(&total) {
                if !used.insert(*f) {
                    return invalid("WITH VISUAL SHAPE: a column stands in it more than once");
                }
            }
            fields.extend(&own);
            ends.push(fields.len());
            list.push(Group { total });
        }
        for o in &axis.order_by {
            let f = at(&o.column)?;
            if !fields.contains(&f) {
                return refused(format!(
                    "ORDER BY [{}] of a visual shape's axis {}, which does not group by it",
                    o.column.name, axis.name
                ));
            }
            order.push((f, o.descending));
        }
        match ax {
            Ax::Rows => m.rows = fields,
            Ax::Cols => m.cols = fields,
            Ax::Pages => m.pages = fields,
        }
    }
    m.names = names.iter().map(|n| vec![n.clone()]).collect();
    m.names.extend(shape.densify.iter().map(|c| vec![c.name.clone()]));
    let base = m.names.len();
    m.names.extend(columns.iter().map(|c| vec![c.name.clone()]));
    m.whole = whole;
    m.whole.resize(m.names.len(), None);
    m.given = Some(given);

    let mut levels: Vec<Lv> = Vec::with_capacity(rows.len());
    let mut placed = Vec::with_capacity(rows.len());
    'rows: for r in rows {
        let mut lv = [0usize; 3];
        for (n, g) in lv.iter_mut().zip(&groups) {
            match kept(g, &r)? {
                Some(k) => *n = k,
                // densifying keeps the combinations of the axes' members only: the engine leaves
                // such a row out (Desktop 2.160.1233.0, `tr-matrix2` of the recording)
                None if shape.densify.is_some() => continue 'rows,
                // the clause adds nothing to the table: only a calculation would tell where it is
                None if columns.is_empty() => {}
                None => {
                    return refused(
                        "a visual shape without DENSIFY over a row that keeps a group whose outer group is \
                         rolled up (TOTAL)",
                    );
                }
            }
        }
        levels.push((lv[0], lv[1], lv[2]));
        placed.push(r);
    }
    let mut rows = placed;
    let own = rows.len();
    if shape.densify.is_some() {
        densify(&m, &groups, width, &mut rows, &mut levels)?;
    }

    // the cells of the matrix, and where each row's is
    let total_width = m.names.len();
    let mut places: Vec<usize> = Vec::with_capacity(rows.len());
    for (i, (r, lv)) in rows.iter().zip(&levels).enumerate() {
        let mut full: Vec<V> = r.iter().map(value).collect();
        if shape.densify.is_some() {
            full.push(V::Bool(i >= own));
        }
        full.resize(total_width, V::Blank);
        let key = m.key(*lv, &full);
        let level = m.levels.entry(*lv).or_default();
        let place = level.rows.len();
        // (the left outer join densifying is keeps them both; a calculation would have to tell which
        // of the two it walks)
        if level.index.insert(key, place).is_some() && !columns.is_empty() {
            return refused("a visual shape with two rows for the same members of its axes");
        }
        level.rows.push(full);
        places.push(place);
    }
    if !columns.is_empty() {
        ordered(&m)?;
    }

    let calcs: Vec<Calc> = columns
        .iter()
        .enumerate()
        .map(|(k, c)| Calc {
            at: base.saturating_add(k),
            name: c.name.clone(),
            expression: c.expression.clone(),
        })
        .collect();
    let (results, errors) = evaluate(&mut m, &calcs);
    let mut values = Vec::with_capacity(calcs.len());
    for (k, (r, c)) in results.into_iter().zip(&calcs).enumerate() {
        let by_level = match r {
            Ok(v) => v,
            Err(why) if errors.get(k) == Some(&true) => {
                return invalid(format!("COLUMN [{}]: {why}", c.name));
            }
            Err(why) => return refused(format!("COLUMN [{}]: {why}", c.name)),
        };
        values.push(
            levels
                .iter()
                .zip(&places)
                .map(|(lv, i)| {
                    let v = by_level.get(lv).and_then(|col| col.get(*i)).cloned();
                    cell(v.unwrap_or(V::Blank))
                })
                .collect(),
        );
    }
    Ok(Shaped { rows, own, values })
}

/// Adds the combinations of the axes' members (each axis's totals among them) the table has no
/// row for: blank but for the members and the `TOTAL` columns.
fn densify(
    m: &Matrix,
    groups: &[Vec<Group>; 3],
    width: usize,
    rows: &mut Vec<Vec<Cell>>,
    levels: &mut Vec<Lv>,
) -> Result<(), Fail> {
    let mut members: [Vec<Member>; 3] = Default::default();
    let mut seen: [HashSet<(usize, Vec<Option<Key>>)>; 3] = Default::default();
    let mut present: HashSet<(Lv, Vec<Option<Key>>)> = HashSet::with_capacity(rows.len());
    for (r, lv) in rows.iter().zip(levels.iter()) {
        let plain: Vec<V> = r.iter().map(value).collect();
        present.insert((*lv, m.key(*lv, &plain)));
        for ((ax, list), seen) in AXES.into_iter().zip(&mut members).zip(&mut seen) {
            let d = super::level_of(*lv, ax);
            let fields = m.fields_at(ax, d);
            if seen.insert((d, m.members(fields, &plain))) {
                let values = fields
                    .iter()
                    .map(|f| (*f, r.get(*f).cloned().unwrap_or(Cell::Blank)))
                    .collect();
                list.push((d, values));
            }
        }
    }
    let cells = members
        .iter()
        .fold(1usize, |n, list| n.saturating_mul(list.len()));
    if cells > MAX_DENSE {
        return refused(format!("DENSIFY to more than {MAX_DENSE} rows"));
    }
    let [on_rows, on_cols, on_pages] = &members;
    for a in on_rows {
        for b in on_cols {
            for c in on_pages {
                let lv: Lv = (a.0, b.0, c.0);
                let mut r = vec![Cell::Blank; width];
                for (f, v) in a.1.iter().chain(&b.1).chain(&c.1) {
                    if let Some(x) = r.get_mut(*f) {
                        *x = v.clone();
                    }
                }
                let plain: Vec<V> = r.iter().map(value).collect();
                if present.contains(&(lv, m.key(lv, &plain))) {
                    continue;
                }
                for (ax, list) in AXES.into_iter().zip(groups) {
                    let d = super::level_of(lv, ax);
                    for (i, g) in list.iter().enumerate() {
                        if let Some(x) = g.total.and_then(|t| r.get_mut(t)) {
                            *x = Cell::Bool(i >= d);
                        }
                    }
                }
                rows.push(r);
                levels.push(lv);
            }
        }
    }
    Ok(())
}

/// Whether each axis's `ORDER BY` puts its members in one order at every level: the clause does
/// not say which of two tied members comes first, so a tie is refused.
fn ordered(m: &Matrix) -> Result<(), Fail> {
    let Some(given) = &m.given else { return Ok(()) };
    for ax in AXES {
        for d in 1..=given.depth(ax) {
            let fields = m.fields_at(ax, d);
            let (by, _) = given.order(fields);
            if fields.iter().all(|f| by.contains(f)) {
                continue;
            }
            let mut first: HashMap<Vec<Option<Key>>, Vec<Option<Key>>> = HashMap::new();
            for (lv, level) in &m.levels {
                if super::level_of(*lv, ax) != d {
                    continue;
                }
                for r in &level.rows {
                    let member = m.members(fields, r);
                    let known = first.entry(m.members(&by, r)).or_insert_with(|| member.clone());
                    if *known != member {
                        return refused(
                            "an ORDER BY of a visual shape's axis that ties two of its members: order by every \
                             GROUP column",
                        );
                    }
                }
            }
        }
    }
    Ok(())
}
