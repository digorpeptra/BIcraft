//! `visual.include` and `visual.exclude`: Include and Exclude on a data point's right-click menu,
//! as Power BI Desktop's keep only the points picked in the visual or remove them, through a
//! visual-level filter of type `Include` or `Exclude` (docs/formats/pbir.md, "Include and
//! Exclude").
//! Role: filter visual

use bicraft_report::FieldRef;
use serde_json::{Map, Value, json};

use crate::Session;
use crate::params::allow;
use crate::visual_props::{edit_visual, extract_filters, filter_list, fresh_name, parse_lit};

/// The most `In` conditions an Exclude card chains under its `Or`s: the preview reads conditions
/// nested at most 32 deep.
const MAX_PARTS: usize = 24;

/// The most points the snapshot lists for one Include or Exclude card.
const MAX_LISTED: usize = 1_000;

/// `visual.include {page, visual, points?, point?}`.
pub(crate) fn visual_include(s: &mut Session, p: &Value) -> Result<Value, String> {
    include_exclude(s, p, false)
}

/// `visual.exclude {page, visual, points?, point?}`.
pub(crate) fn visual_exclude(s: &mut Session, p: &Value) -> Result<Value, String> {
    include_exclude(s, p, true)
}

/// Keeps (or removes) the points: those of `points`, else the page's data-point selection in the
/// visual, else `point` ([`crate::interact::given_points`]). As Desktop does, a visual has at most
/// one card of each type: an exclusion joins the Exclude card there, an inclusion rewrites the
/// Include card's points, and the other type's card is kept. The visual's point selection is
/// cleared (its points may be gone).
fn include_exclude(s: &mut Session, p: &Value, exclude: bool) -> Result<Value, String> {
    allow(p, &["page", "visual", "points", "point"])?;
    let points = crate::interact::given_points(s, p)?;
    let kind = if exclude { "Exclude" } else { "Include" };
    let mut out = edit_visual(s, p, |v, _| {
        let cfg = v.filter_config.as_ref();
        let taken: Vec<String> = filter_list(cfg)
            .unwrap_or_default()
            .iter()
            .filter_map(|c| c.get("name").and_then(Value::as_str).map(str::to_string))
            .collect();
        let mut list = extract_filters(cfg)
            .and_then(|f| f.as_array().cloned())
            .unwrap_or_default();
        let card = list
            .iter_mut()
            .filter_map(|x| x.get_mut("raw").and_then(Value::as_object_mut))
            .find(|c| c.get("type").and_then(Value::as_str) == Some(kind));
        let filter = match card.as_ref().map(|c| c.get("filter")) {
            Some(old) if exclude => joined_exclusion(old, &points)?,
            // an inclusion keeps only the points picked: the card's condition becomes theirs
            Some(_) => Some(new_filter(&points, false)?),
            None => None,
        };
        let joined = match (card, filter) {
            (Some(card), Some(f)) => {
                card.insert("filter".into(), f);
                true
            }
            _ => false,
        };
        if !joined {
            list.push(json!({"raw": {
                "name": fresh_name(&taken),
                "type": kind,
                "filter": new_filter(&points, exclude)?,
                "howCreated": kind,
            }}));
        }
        Ok(json!({ "filters": list }))
    })?;
    let page = out
        .get("page")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let visual = out
        .get("visual")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    s.interactions.clear_selection_in(&page, &visual);
    if let Some(o) = out.as_object_mut() {
        o.insert("points".into(), json!(points.len()));
    }
    Ok(out)
}

/// A new card's filter: the points' `In`, under a `Not` to exclude.
fn new_filter(points: &[Vec<crate::interact::Pv>], exclude: bool) -> Result<Value, String> {
    let mut from = Vec::new();
    let cond = crate::interact::points_in(points, &mut from)?;
    let cond = if exclude {
        json!({"Not": {"Expression": cond}})
    } else {
        cond
    };
    Ok(crate::interact::sources_filter(&from, cond))
}

/// The sources (alias, table) of a filter's `From`.
fn sources(filter: &Value) -> Option<Vec<(String, String)>> {
    filter
        .get("From")?
        .as_array()?
        .iter()
        .map(|f| {
            Some((
                f.get("Name")?.as_str()?.to_string(),
                f.get("Entity")?.as_str()?.to_string(),
            ))
        })
        .collect()
}

/// The Exclude card's filter `old` with the points `points` excluded too, as Desktop joins them:
/// when the excluded condition is one `In` over the same columns, the points become further rows
/// of it; otherwise the condition becomes `Or(old, In(points))`, under the one `Not`. `None` when
/// `old` is not an exclusion BIcraft reads (a new card is added instead).
fn joined_exclusion(
    old: Option<&Value>,
    points: &[Vec<crate::interact::Pv>],
) -> Result<Option<Value>, String> {
    let Some(old) = old else { return Ok(None) };
    let Some(mut from) = sources(old) else {
        return Ok(None);
    };
    let Some(inner) = old.pointer("/Where/0/Condition/Not/Expression") else {
        return Ok(None);
    };
    let added = crate::interact::points_in(points, &mut from)?;
    let same_columns = match (inner.get("In"), added.get("In")) {
        (Some(a), Some(b)) => a.get("Expressions").is_some() && a.get("Expressions") == b.get("Expressions"),
        _ => false,
    };
    let inner = if same_columns {
        let mut inner = inner.clone();
        let rows = inner
            .pointer_mut("/In/Values")
            .and_then(Value::as_array_mut)
            .ok_or("the Exclude card's `In` has no values")?;
        for r in added
            .pointer("/In/Values")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            if !rows.contains(r) {
                rows.push(r.clone());
            }
        }
        inner
    } else {
        if parts(inner, 0) >= MAX_PARTS {
            return Err(format!(
                "the visual's Exclude filter already joins {MAX_PARTS} sets of fields; remove it from the Filters pane first"
            ));
        }
        json!({"Or": {"Left": inner, "Right": added}})
    };
    let mut filter = old.clone();
    let o = filter
        .as_object_mut()
        .ok_or("the Exclude card's filter is not an object")?;
    o.insert(
        "From".into(),
        Value::Array(
            from.iter()
                .map(|(a, t)| json!({"Name": a, "Entity": t, "Type": 0}))
                .collect(),
        ),
    );
    let cond = filter
        .pointer_mut("/Where/0/Condition")
        .ok_or("the Exclude card's filter has no condition")?;
    *cond = json!({"Not": {"Expression": inner}});
    Ok(Some(filter))
}

/// How many `In`s an `Or` chain joins (at least 1).
fn parts(c: &Value, depth: usize) -> usize {
    match c.get("Or") {
        Some(or) if depth < MAX_PARTS => {
            parts(or.get("Left").unwrap_or(&Value::Null), depth.saturating_add(1)).saturating_add(parts(
                or.get("Right").unwrap_or(&Value::Null),
                depth.saturating_add(1),
            ))
        }
        Some(_) => MAX_PARTS,
        None => 1,
    }
}

/// The points an `Include` or `Exclude` card keeps or removes, for the snapshot: each point a
/// list of `{field, value}` (the field as commands write it, the value typed), in the order
/// Desktop's Filters pane lists them. `None` when the card's condition is not one BIcraft reads.
pub(crate) fn card_points(card: &Value) -> Option<Vec<Value>> {
    let exclude = match card.get("type").and_then(Value::as_str) {
        Some("Exclude") => true,
        Some("Include") => false,
        _ => return None,
    };
    let filter = card.get("filter")?;
    let from = sources(filter)?;
    let wh = filter.get("Where")?.as_array()?;
    let [first] = wh.as_slice() else { return None };
    let cond = first.get("Condition")?;
    let cond = if exclude {
        cond.get("Not")?.get("Expression")?
    } else {
        cond
    };
    let mut out = Vec::new();
    collect(cond, &from, &mut out, 0)?;
    Some(out)
}

/// Appends the points of the `In`s of the `Or` chain `c` to `out`, left to right.
fn collect(c: &Value, from: &[(String, String)], out: &mut Vec<Value>, depth: usize) -> Option<()> {
    if depth > MAX_PARTS {
        return None;
    }
    if let Some(or) = c.get("Or") {
        collect(or.get("Left")?, from, out, depth.saturating_add(1))?;
        return collect(or.get("Right")?, from, out, depth.saturating_add(1));
    }
    let inn = c.get("In")?;
    let fields: Vec<String> = inn
        .get("Expressions")?
        .as_array()?
        .iter()
        .map(|e| {
            let col = e.get("Column")?;
            let src = col.pointer("/Expression/SourceRef")?;
            let table = match src.get("Source").and_then(Value::as_str) {
                Some(a) => from.iter().find(|(x, _)| x == a)?.1.clone(),
                None => src.get("Entity")?.as_str()?.to_string(),
            };
            let column = col.get("Property")?.as_str()?.to_string();
            Some(crate::refs::field_text(&FieldRef::Column { table, column }))
        })
        .collect::<Option<_>>()?;
    for row in inn.get("Values")?.as_array()? {
        let row = row.as_array()?;
        if row.len() != fields.len() {
            return None;
        }
        if out.len() >= MAX_LISTED {
            return Some(());
        }
        let point: Vec<Value> = fields
            .iter()
            .zip(row)
            .map(|(f, v)| {
                let lit = v.pointer("/Literal/Value")?.as_str()?;
                let mut m = Map::new();
                m.insert("field".into(), json!(f));
                m.insert("value".into(), parse_lit(lit).to_json());
                Some(Value::Object(m))
            })
            .collect::<Option<_>>()?;
        out.push(Value::Array(point));
    }
    Some(())
}
