//! `Cube.*` of G108 (2026-12-01) over BIcraft's in-memory cube view of a table, after the public
//! Power Query M reference. A cube in M is a table (its tabular view) with dimensions and
//! measures behind it; Power Query gets cubes only from analytical connectors, which BIcraft never
//! opens, so BIcraft gives every table a cube view of its own (our representation,
//! `docs/formats/data-sources.md`, "Added in G108"):
//!
//! - the table's rows are the facts; each of its columns is a dimension of one attribute, both
//!   named after the column (`Cube.ReplaceDimensions` groups columns into dimensions);
//! - each column whose values are numbers (null aside, at least one) is a measure that sums it;
//!   any function of a table is a measure too, called with the facts of each cell;
//! - the view starts empty: expanding attributes adds grouping columns (one row per combination
//!   of their values, in order of first appearance) and a measure column holds the measure of
//!   each row's facts; collapsing removes columns and the measures aggregate again.
//!
//! Ids follow the analytical naming: `[Dimension]`, `[Dimension].[Attribute]` (also
//! `[Dimension].[Attribute].[Attribute]`), `[Measures].[Measure]`; names work too. The view has
//! no parameters, member properties, measure properties or display folders of its own. Any
//! other table function gives a plain table, whose cube view starts again from its rows.

use std::rc::Rc;

use super::table::{col, group_rows, index_of, make, sub_table};
use super::{Builtin, arg, b, conv_err, func, items, list, native, tbl, text};
use crate::m::eval::Interp;
use crate::m::value::{Column, Kind, MType, Native, Res, Table, Value, expr_err};

pub(crate) static FUNCS: &[Builtin] = &[
    b("Cube.AddAndExpandDimensionColumn", 3, 4, add_and_expand),
    b("Cube.AddMeasureColumn", 3, 3, add_measure_column),
    b("Cube.ApplyParameter", 2, 3, apply_parameter),
    b("Cube.AttributeMemberId", 1, 1, nothing),
    b("Cube.AttributeMemberProperty", 2, 2, nothing),
    b("Cube.CollapseAndRemoveColumns", 2, 2, collapse_and_remove),
    b("Cube.Dimensions", 1, 1, dimensions),
    b("Cube.DisplayFolders", 1, 1, display_folders),
    b("Cube.MeasureProperties", 1, 1, no_rows),
    b("Cube.MeasureProperty", 2, 2, nothing),
    b("Cube.Measures", 1, 1, measures),
    b("Cube.Parameters", 1, 1, no_rows),
    b("Cube.Properties", 1, 1, no_rows),
    b("Cube.PropertyKey", 1, 1, nothing),
    b("Cube.ReplaceDimensions", 2, 2, replace_dimensions),
    b("Cube.Transform", 2, 2, transform),
];

/// The cube behind a table's view.
#[derive(Debug, Clone)]
pub(crate) struct Cube {
    /// The facts the measures aggregate (a plain table).
    fact: Rc<Table>,
    dims: Vec<Dim>,
    measures: Vec<Measure>,
    /// The view's columns, in the order they were added: name and what it holds.
    view: Vec<(Rc<str>, ViewCol)>,
}

/// A column of the view: an attribute (a fact column) or a measure (its function).
#[derive(Debug, Clone)]
enum ViewCol {
    Attr(usize),
    Measure(Value),
}

/// A dimension: its name and its attributes, each a fact column.
#[derive(Debug, Clone)]
struct Dim {
    name: Rc<str>,
    attrs: Vec<Rc<str>>,
}

/// A measure: its name and the function of a table of facts that gives its value.
#[derive(Debug, Clone)]
struct Measure {
    name: Rc<str>,
    f: Value,
}

fn dim_id(d: &Dim) -> String {
    format!("[{}]", d.name)
}

fn measure_id(m: &Measure) -> String {
    format!("[Measures].[{}]", m.name)
}

/// The cube behind a table: its own, or the default view of its rows.
fn cube_of(v: &Value) -> Res<Cube> {
    let t = tbl(v)?;
    if let Some(c) = &t.cube {
        return Ok(Cube::clone(c));
    }
    let mut fact = Table::clone(t);
    fact.cube = None;
    let dims = fact
        .columns
        .iter()
        .map(|c| Dim {
            name: c.name.clone(),
            attrs: vec![c.name.clone()],
        })
        .collect();
    let measures = fact
        .columns
        .iter()
        .enumerate()
        .filter(|(i, _)| {
            let mut present = fact
                .rows
                .iter()
                .filter_map(|r| r.get(*i))
                .filter(|v| !v.is_null());
            let first = present.next();
            first.is_some_and(|v| v.kind() == Kind::Number) && present.all(|v| v.kind() == Kind::Number)
        })
        .map(|(_, c)| Measure {
            name: c.name.clone(),
            f: native(Native::CubeMeasure(c.name.clone())),
        })
        .collect();
    Ok(Cube {
        fact: Rc::new(fact),
        dims,
        measures,
        view: Vec::new(),
    })
}

/// The tabular view of a cube: a row per combination of the attribute columns' values (one row
/// when there are only measure columns, none when there is no column), each measure column
/// holding the measure of the row's facts; the columns in the order they were added.
fn render(interp: &mut Interp, cube: Cube) -> Res<Value> {
    let fact = &cube.fact;
    let attrs: Vec<usize> = cube
        .view
        .iter()
        .filter_map(|(_, c)| match c {
            ViewCol::Attr(i) => Some(*i),
            ViewCol::Measure(_) => None,
        })
        .collect();
    let keys: Vec<Vec<&Value>> = fact
        .rows
        .iter()
        .map(|r| attrs.iter().map(|c| r.get(*c).unwrap_or(&Value::Null)).collect())
        .collect();
    let groups: Vec<Vec<usize>> = if !attrs.is_empty() {
        group_rows(interp, &keys, false)?
    } else if !cube.view.is_empty() {
        vec![(0..fact.rows.len()).collect()]
    } else {
        Vec::new()
    };
    let columns: Vec<Column> = cube
        .view
        .iter()
        .map(|(n, c)| match c {
            ViewCol::Attr(i) => col(
                n.clone(),
                fact.columns.get(*i).map_or_else(MType::any, |c| c.ty.clone()),
            ),
            ViewCol::Measure(_) => col(n.clone(), MType::any()),
        })
        .collect();
    let measured = attrs.len() < cube.view.len();
    let mut rows = Vec::with_capacity(groups.len());
    for g in &groups {
        let first = g.first().and_then(|&f| fact.rows.get(f));
        let facts = if measured {
            Value::table(sub_table(fact, g))
        } else {
            Value::Null
        };
        let mut row = Vec::with_capacity(cube.view.len());
        for (_, c) in &cube.view {
            row.push(match c {
                ViewCol::Attr(i) => first.and_then(|r| r.get(*i)).cloned().unwrap_or(Value::Null),
                ViewCol::Measure(f) => {
                    interp.tick(1)?;
                    Value::store(interp.call(f, vec![facts.clone()]))?
                }
            });
        }
        rows.push(row);
    }
    let view = make(interp, columns, rows)?;
    let mut view = Table::clone(tbl(&view)?);
    view.cube = Some(Rc::new(cube));
    Ok(Value::table(view))
}

/// The dimension a selector names: its id or name, or its table (`Cube.Dimensions`' `Data`).
fn find_dim<'a>(cube: &'a Cube, sel: &Value) -> Res<&'a Dim> {
    let found = match sel {
        Value::Text(s) => cube.dims.iter().find(|d| *d.name == **s || dim_id(d) == **s),
        Value::Table(t) => cube.dims.iter().find(|d| {
            d.attrs.len() == t.columns.len() && d.attrs.iter().zip(&t.columns).all(|(a, c)| *a == c.name)
        }),
        other => return conv_err(other, "Text"),
    };
    match found {
        Some(d) => Ok(d),
        None => expr_err("The dimension wasn't found in the cube."),
    }
}

/// The fact column of an attribute of a dimension, by name or id.
fn find_attr(cube: &Cube, d: &Dim, s: &str) -> Res<usize> {
    let id = dim_id(d);
    let attr = d
        .attrs
        .iter()
        .find(|a| &***a == s || format!("{id}.[{a}]") == s || format!("{id}.[{a}].[{a}]") == s);
    match attr {
        Some(a) => index_of(&cube.fact, a),
        None => expr_err(format!(
            "The attribute '{s}' wasn't found in the dimension '{}'.",
            d.name
        )),
    }
}

/// A list of texts, or one text.
fn texts(v: &Value) -> Res<Vec<Rc<str>>> {
    match v {
        Value::Text(t) => Ok(vec![t.clone()]),
        v => items(v)?.iter().map(|x| text(x).map(Rc::from)).collect(),
    }
}

/// `Cube.AddAndExpandDimensionColumn(cube, dimensionSelector, attributeNames, newColumnNames)`:
/// the view grouped also by the dimension's attributes, as columns named `newColumnNames` (else
/// as the attributes were given).
fn add_and_expand(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let mut cube = cube_of(arg(a, 0))?;
    let d = find_dim(&cube, arg(a, 1))?.clone();
    list(arg(a, 2))?;
    let names = texts(arg(a, 2))?;
    let shown = match arg(a, 3) {
        Value::Null => names.clone(),
        v => texts(v)?,
    };
    if shown.len() != names.len() {
        return expr_err("The number of new column names doesn't match the number of attributes.");
    }
    for (n, s) in names.iter().zip(shown) {
        let c = find_attr(&cube, &d, n)?;
        cube.view.push((s, ViewCol::Attr(c)));
    }
    render(interp, cube)
}

/// `Cube.AddMeasureColumn(cube, column, measureSelector)`: a column of the measure (named by its
/// id or name, or any function of a table of facts) for each row of the view.
fn add_measure_column(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let mut cube = cube_of(arg(a, 0))?;
    let name: Rc<str> = text(arg(a, 1))?.into();
    let f = match arg(a, 2) {
        Value::Text(s) => match cube
            .measures
            .iter()
            .find(|m| *m.name == **s || measure_id(m) == **s)
        {
            Some(m) => m.f.clone(),
            None => return expr_err(format!("The measure '{s}' wasn't found in the cube.")),
        },
        v => func(v)?.clone(),
    };
    cube.view.push((name, ViewCol::Measure(f)));
    render(interp, cube)
}

/// `Cube.CollapseAndRemoveColumns(cube, columnNames)`: the view without those attribute or
/// measure columns, its measures aggregated over the coarser rows.
fn collapse_and_remove(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let mut cube = cube_of(arg(a, 0))?;
    for n in texts(arg(a, 1))? {
        let before = cube.view.len();
        cube.view.retain(|(c, _)| *c != n);
        if cube.view.len() == before {
            return expr_err(format!("The column '{n}' of the table wasn't found."));
        }
    }
    render(interp, cube)
}

/// A navigation table `Id`, `Name`, `Data` (and more columns) of rows.
fn nav(interp: &mut Interp, extra: &[&str], rows: Vec<Vec<Value>>) -> Res<Value> {
    let mut columns = vec![
        col("Id", MType::prim(Kind::Text)),
        col("Name", MType::prim(Kind::Text)),
        col("Data", MType::any()),
    ];
    columns.extend(extra.iter().map(|n| col(*n, MType::prim(Kind::Text))));
    make(interp, columns, rows)
}

/// A dimension's table: its attributes as columns, a row per combination of their values.
fn dim_table(interp: &mut Interp, cube: &Cube, d: &Dim) -> Res<Value> {
    let cols: Vec<usize> = d
        .attrs
        .iter()
        .map(|n| index_of(&cube.fact, n))
        .collect::<Res<_>>()?;
    let keys: Vec<Vec<&Value>> = cube
        .fact
        .rows
        .iter()
        .map(|r| cols.iter().map(|&c| r.get(c).unwrap_or(&Value::Null)).collect())
        .collect();
    let groups = group_rows(interp, &keys, false)?;
    let rows = groups
        .iter()
        .filter_map(|g| g.first().and_then(|&f| keys.get(f)))
        .map(|k| k.iter().map(|v| (*v).clone()).collect())
        .collect();
    let columns = cols
        .iter()
        .filter_map(|&c| cube.fact.columns.get(c).cloned())
        .collect();
    make(interp, columns, rows)
}

fn dim_rows(interp: &mut Interp, cube: &Cube, kind: bool) -> Res<Vec<Vec<Value>>> {
    let mut rows = Vec::with_capacity(cube.dims.len());
    for d in &cube.dims {
        let mut row = vec![
            Value::text(dim_id(d)),
            Value::Text(d.name.clone()),
            dim_table(interp, cube, d)?,
        ];
        if kind {
            row.push(Value::text("Dimension"));
        }
        rows.push(row);
    }
    Ok(rows)
}

fn measure_rows(cube: &Cube, kind: bool) -> Vec<Vec<Value>> {
    cube.measures
        .iter()
        .map(|m| {
            let mut row = vec![
                Value::text(measure_id(m)),
                Value::Text(m.name.clone()),
                m.f.clone(),
            ];
            if kind {
                row.push(Value::text("Measure"));
            }
            row
        })
        .collect()
}

/// `Cube.Dimensions(cube)`: `Id`, `Name`, `Data` (the dimension's table) per dimension.
fn dimensions(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let cube = cube_of(arg(a, 0))?;
    let rows = dim_rows(interp, &cube, false)?;
    nav(interp, &[], rows)
}

/// `Cube.Measures(cube)`: `Id`, `Name`, `Data` (the measure's function) per measure.
fn measures(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let cube = cube_of(arg(a, 0))?;
    nav(interp, &[], measure_rows(&cube, false))
}

/// `Cube.DisplayFolders(cube)`: the view has no folders, so one level: each dimension, then each
/// measure, with its `Kind`.
fn display_folders(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let cube = cube_of(arg(a, 0))?;
    let mut rows = dim_rows(interp, &cube, true)?;
    rows.extend(measure_rows(&cube, true));
    nav(interp, &["Kind"], rows)
}

/// `Cube.Parameters`, `Cube.Properties`, `Cube.MeasureProperties`: the view has none, so an
/// empty `Id`, `Name`, `Data` table.
fn no_rows(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    cube_of(arg(a, 0))?;
    nav(interp, &[], Vec::new())
}

/// `Cube.AttributeMemberId`, `Cube.AttributeMemberProperty`, `Cube.MeasureProperty`,
/// `Cube.PropertyKey`: the view's values carry no member identity or property, so null.
fn nothing(_: &mut Interp, _: &[Value]) -> Res<Value> {
    Ok(Value::Null)
}

/// `Cube.ReplaceDimensions(cube, dimensions)`: dimensions from a table of `Name` and `Data`
/// (as `Cube.Dimensions` gives), each `Data` table's columns naming fact columns.
fn replace_dimensions(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let mut cube = cube_of(arg(a, 0))?;
    let t = tbl(arg(a, 1))?.clone();
    let (name, data) = (index_of(&t, "Name")?, index_of(&t, "Data")?);
    let mut dims = Vec::with_capacity(t.rows.len());
    for r in &t.rows {
        interp.tick(1)?;
        let n = r.get(name).cloned().unwrap_or(Value::Null).check()?;
        let d = r.get(data).cloned().unwrap_or(Value::Null).check()?;
        let attrs: Vec<Rc<str>> = tbl(&d)?.columns.iter().map(|c| c.name.clone()).collect();
        for a in &attrs {
            index_of(&cube.fact, a)?;
        }
        dims.push(Dim {
            name: text(&n)?.into(),
            attrs,
        });
    }
    cube.dims = dims;
    render(interp, cube)
}

/// `Cube.ApplyParameter(cube, parameter, arguments)`: a parameter function called with the
/// arguments, which must give a cube (a table). The view has no parameter of its own, so a
/// parameter named by text is not found.
fn apply_parameter(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    tbl(arg(a, 0))?;
    let p = match arg(a, 1) {
        Value::Text(s) => return expr_err(format!("The parameter '{s}' wasn't found in the cube.")),
        v => func(v)?.clone(),
    };
    let args = match arg(a, 2) {
        Value::Null => Vec::new(),
        v => items(v)?,
    };
    let out = interp.call(&p, args)?.check()?;
    tbl(&out)?;
    Ok(out)
}

/// `Cube.Transform(cube, transforms)`: each `{function, arguments…}` called in turn with the cube
/// so far first, each giving the next cube.
fn transform(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let mut cube = tbl(arg(a, 0))?.clone();
    for t in items(arg(a, 1))? {
        interp.tick(1)?;
        let parts = items(&t)?;
        let Some((f, rest)) = parts.split_first() else {
            return expr_err("Each cube transform must be a list starting with a function.");
        };
        let f = func(f)?.clone();
        let mut args = vec![Value::Table(cube)];
        args.extend(rest.iter().cloned());
        let out = interp.call(&f, args)?.check()?;
        cube = tbl(&out)?.clone();
    }
    Ok(Value::Table(cube))
}

/// A default measure called with a table of facts: the sum of the column's numbers (null when
/// it has none).
pub(crate) fn call_measure(interp: &mut Interp, column: &str, args: &[Value]) -> Res<Value> {
    let t = tbl(args.first().unwrap_or(&Value::Null))?;
    let c = index_of(t, column)?;
    interp.tick(t.rows.len() as u64)?;
    let mut sum: Option<f64> = None;
    for r in &t.rows {
        match r.get(c).cloned().unwrap_or(Value::Null).check()? {
            Value::Number(n) => sum = Some(sum.unwrap_or(0.0) + n.f()),
            Value::Null => {}
            other => return conv_err(&other, "Number"),
        }
    }
    Ok(sum.map_or(Value::Null, Value::num))
}
