//! Which rows a map draws of the places its column names (G1404): all of them up to what a map draws; past
//! Power BI's 3,500 bubbles a sample of every place found, spread over the map as a scatter chart's is
//! (`bicraft_render::crowd`), and a country or a region of a filled map by its first row. What is not found is
//! counted from every row.
//!
//! Role: evaluate visual row

use std::collections::HashSet;

use bicraft_render::crowd::{self, Found};
use bicraft_render::lines::Rows;
use bicraft_render::places::{self, Meaning, Place};

use super::*;

/// Most rows a map reads: as many marks as it draws.
pub(super) const MOST: usize = bicraft_render::MAX_MAP_MARKS;
/// Most places looked up; of more rows, as many evenly taken.
const MAX_READ: usize = crowd::MOST;
/// Most rows kept of places not found: the map names some and counts the others.
const MAX_MISSED: usize = 1_000;

/// The kind of a map that places its rows by their names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Bubbles,
    Filled,
    /// Shapes of the author's own: matched by the map, not by the gazetteer.
    Shapes,
}

/// The kind of map `v` is, when names and not two measures say where its rows are.
pub(crate) fn kind(v: &Visual) -> Option<Kind> {
    let t = v.visual_type.as_deref()?.to_ascii_lowercase();
    let kind = match t.as_str() {
        "map" | "azuremap" => Kind::Bubbles,
        "filledmap" => Kind::Filled,
        "shapemap" => Kind::Shapes,
        _ => return None,
    };
    let has = |role: &str| v.fields.iter().any(|b| b.role.eq_ignore_ascii_case(role));
    (!(has("x") && has("y"))).then_some(kind)
}

/// What the model says the values of field `f` are.
fn meaning(model: &SemanticModel, f: &FieldRef) -> Meaning {
    let FieldRef::Column { table, column } = f else {
        return Meaning::Any;
    };
    let c = model.table(table).and_then(|t| t.column(column));
    c.and_then(|c| c.data_category.as_deref())
        .map_or(Meaning::Any, Meaning::of)
}

/// The rows map `v` draws of all of its own (`rows`, its fields in the order of `v.fields`), and what its data
/// says of them, with how many of its places are not found; `None`: each of them.
pub(super) fn drawn(model: &SemanticModel, v: &Visual, rows: &dyn Rows) -> Option<(Found, usize)> {
    let kind = kind(v).filter(|k| *k != Kind::Shapes)?;
    let all = rows.count();
    if all <= crowd::USUAL {
        return None;
    }
    let meanings: Vec<Meaning> = v.fields.iter().map(|b| meaning(model, &b.field)).collect();
    // (every row, or as many evenly taken)
    let step = all.div_ceil(MAX_READ).max(1);
    let read: Vec<usize> = (0..all).step_by(step).collect();
    let of = |m: Meaning| meanings.iter().position(|x| *x == m);
    let spots: Vec<Spot> = match of(Meaning::Latitude).zip(of(Meaning::Longitude)) {
        Some((lat, lon)) => {
            let n = |r: usize, c: usize| rows.value(r, c).as_f64();
            let spot = |r: &usize| Some((None, (n(*r, lon)?, n(*r, lat)?)));
            read.iter().map(spot).collect()
        }
        None => named(v, &meanings, rows, &read)?,
    };
    // (one row of an area is enough: it is filled once)
    let mut areas = HashSet::new();
    let mut of_area = Vec::new();
    let mut placed: Vec<(usize, f64, f64)> = Vec::new();
    let mut missed = Vec::new();
    for (r, spot) in read.iter().zip(&spots) {
        match spot {
            None => missed.push(*r),
            Some((Some(p), _)) if kind == Kind::Filled && p.is_area() => {
                if areas.insert(*p) {
                    of_area.push(*r);
                }
            }
            Some((_, (x, y))) => placed.push((*r, *x, *y)),
        }
    }
    let count = match step {
        1 => placed.len(),
        _ => all,
    };
    let sampled = placed.len() > crowd::USUAL;
    let kept = crowd::spread(&placed, crowd::USUAL);
    let told = match sampled {
        true => crowd::told_sample(&placed, count, kept.len()),
        false => Value::Null,
    };
    let at = (0..v.fields.len())
        .filter(|i| v.fields.get(*i).is_some_and(is_level))
        .collect::<Vec<_>>();
    let name = |r: &usize| at.iter().map(|c| rows.value(*r, *c).to_string()).collect();
    let mut names: HashSet<Vec<String>> = HashSet::new();
    // (a blank is no place)
    let last = at.last().copied().unwrap_or(0);
    missed.retain(|r| {
        rows.value(*r, last)
            .as_str()
            .is_some_and(|t| !t.trim().is_empty())
            && names.insert(name(r))
    });
    let mut kept = kept;
    kept.extend(of_area);
    kept.extend(missed.iter().take(MAX_MISSED));
    kept.sort_unstable();
    kept.truncate(MOST);
    Some((Found { rows: kept, told }, missed.len()))
}

/// Whether field `b` is a level of the locations.
fn is_level(b: &bicraft_report::FieldBinding) -> bool {
    places::is_level(&b.role)
}

/// Where the location of each row of `read` is, by its name and what stands beside it.
type Spot = Option<(Option<Place>, (f64, f64))>;

fn named(v: &Visual, meanings: &[Meaning], rows: &dyn Rows, read: &[usize]) -> Option<Vec<Spot>> {
    let mut beside: Vec<usize> = (0..v.fields.len())
        .filter(|i| v.fields.get(*i).is_some_and(is_level))
        .collect();
    let at = beside.pop()?;
    let of = |i: &usize| meanings.get(*i).copied().unwrap_or_default();
    // (a legend of countries or of states says where its places are)
    let legend = (0..v.fields.len()).filter(|i| v.fields.get(*i).is_some_and(|b| places::is_legend(&b.role)));
    beside
        .extend(legend.filter(|i| matches!(of(i), Meaning::Continent | Meaning::Country | Meaning::Region)));
    beside.sort_by_key(|i| match of(i) {
        Meaning::Continent => 0,
        Meaning::Country => 1,
        _ => 2,
    });
    let text = |r: usize, c: usize| rows.value(r, c).as_str().map(str::to_string);
    let texts: Vec<(Option<String>, Vec<String>)> = read
        .iter()
        .map(|r| {
            let others = beside.iter().map(|c| text(*r, *c).unwrap_or_default());
            (text(*r, at), others.collect())
        })
        .collect();
    let mut known: HashMap<&[String], places::Beside> = HashMap::new();
    let asked: Vec<(Option<&str>, places::Beside)> = texts
        .iter()
        .map(|(t, others)| {
            let by = *known.entry(others.as_slice()).or_insert_with(|| {
                places::beside(others.iter().map(String::as_str).zip(beside.iter().map(of)))
            });
            (t.as_deref(), by)
        })
        .collect();
    let found = places::place_all(&asked, of(&at));
    let spot = |a: Option<places::Answer>| {
        let p = a?.place.ok()?;
        Some((Some(p), p.point()?))
    };
    Some(found.into_iter().map(spot).collect())
}

/// Lights in the rows `given` of map `v`'s data those that a selection in another visual keeps, by their names:
/// the rows `some`, which have a figure where the map has one.
pub(super) fn lit(v: &Visual, given: &[Value], some: &dyn Rows) -> Vec<Value> {
    let (names, figures): (Vec<usize>, Vec<usize>) = (0..v.fields.len())
        .partition(|i| matches!(v.fields.get(*i).map(|b| &b.field), Some(FieldRef::Column { .. })));
    let name = |value: &dyn Fn(usize) -> Value| -> Vec<String> {
        names.iter().map(|c| value(*c).to_string()).collect()
    };
    let on: HashMap<Vec<String>, usize> = (0..some.count())
        .filter(|r| figures.is_empty() || figures.iter().any(|c| !some.value(*r, *c).is_null()))
        .map(|r| (name(&|c| some.value(r, c)), r))
        .collect();
    given
        .iter()
        .map(|r| {
            let hit = on.get(&name(&|c| r.get(c).cloned().unwrap_or(Value::Null)));
            let cell = |c: usize| match hit {
                Some(r) if figures.contains(&c) => some.value(*r, c),
                _ => Value::Null,
            };
            (0..v.fields.len()).map(cell).collect()
        })
        .collect()
}
