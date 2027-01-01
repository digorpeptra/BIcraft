//! The reading direction of a page or a visual (`page.set_direction`, G256): `ltr`, `rtl` or
//! `auto` (the report's language's), kept in an annotation BIcraft owns in the page's or visual's
//! own file and in a mark the copies made in Power BI Desktop keep, what it comes to once that
//! language is known, and the warning a save gives while Desktop shows such a visual from left to
//! right. Not set, a page reads from left to right whatever its language, as Desktop shows it. The
//! design is in `docs/dev/right-to-left.md`.
//!
//! Role: edit report layout

use serde_json::{Map, Value, json};

use crate::Session;
use crate::params::{allow, str_param};
use crate::report::{page_at_mut, page_index, parts, visual_index};
use bicraft_report::{Page, Properties, Report, Visual};

/// The annotation's name (PBIR `annotations`: `{name, value}`).
const ANNOTATION: &str = "BIcraft_Direction";
/// The start of the mark's id, its direction after it. Desktop leaves the annotations out of a page
/// or a visual it copies, and keeps an entry without properties, scoped to an id, of an object it
/// knows; a reset to default or its format painter takes that entry away and leaves the annotation.
/// Hence both, the annotation read first.
const MARK: &str = "BIcraft_Direction:";
/// The object holding a page's mark, in the page's `objects`.
pub(crate) const PAGE_MARK: [&str; 2] = ["objects", "pageInformation"];
/// The object holding a visual's, in its `visual`'s `visualContainerObjects`.
pub(crate) const VISUAL_MARK: [&str; 2] = ["visualContainerObjects", "general"];
/// The directions a command takes. [`NOT_SET`] is written as no annotation.
pub(crate) const DIRECTIONS: &[&str] = &[NOT_SET, "auto", "ltr", "rtl"];
/// No direction of its own: a page reads from left to right, a visual as its page.
pub(crate) const NOT_SET: &str = "none";
/// Most visuals one call sets.
const MAX_VISUALS: usize = 1000;
/// Most pages the save's warning names.
const MAX_PAGES_NAMED: usize = 10;
/// Visuals drawn alike in both directions (their title apart), which the warning does not count.
const SAME_BOTH_WAYS: [&str; 4] = ["shape", "basicShape", "image", "actionButton"];

/// Whether a visual of type `t` is drawn alike in both directions, its title apart.
pub(crate) fn same_both_ways(t: &str) -> bool {
    SAME_BOTH_WAYS.contains(&t)
}

/// Why a legacy report takes no direction.
pub(crate) const LEGACY: &str = "the report is a legacy layout (Report/Layout), which has no place for a \
     reading direction: convert it first (file.save_as with report_format: pbir)";

fn is_ours(a: &Value) -> bool {
    a.get("name").and_then(Value::as_str) == Some(ANNOTATION)
}

/// The direction `wanted` names.
pub(crate) fn parse(wanted: &str) -> Result<&'static str, String> {
    DIRECTIONS.iter().find(|d| **d == wanted).copied().ok_or_else(|| {
        format!(
            "unknown direction `{wanted}` (expected {})",
            DIRECTIONS.join(", ")
        )
    })
}

/// The direction set on `page`, [`NOT_SET`] without one or with a value BIcraft does not know.
pub(crate) fn of_page(page: &Page) -> &'static str {
    annotated(&page.extra)
        .or_else(|| marked(&page.extra, PAGE_MARK))
        .unwrap_or(NOT_SET)
}

/// The direction set on `v` itself, as [`of_page`].
pub(crate) fn of_visual(v: &Visual) -> &'static str {
    annotated(&v.extra)
        .or_else(|| marked(&v.visual_extra, VISUAL_MARK))
        .unwrap_or(NOT_SET)
}

/// Sets `page`'s direction.
pub(crate) fn set_page(page: &mut Page, direction: &'static str) {
    annotate(&mut page.extra, direction);
    mark(&mut page.extra, PAGE_MARK, direction);
}

/// Sets `v`'s own direction. A group has no `visual` object to mark.
pub(crate) fn set_visual(v: &mut Visual, direction: &'static str) {
    annotate(&mut v.extra, direction);
    if v.visual_type.is_some() {
        mark(&mut v.visual_extra, VISUAL_MARK, direction);
    }
}

/// The direction in `extra`'s annotations.
fn annotated(extra: &Properties) -> Option<&'static str> {
    let list = extra.get("annotations")?.as_array()?;
    let ours = list.iter().find(|a| is_ours(a))?;
    parse(ours.get("value")?.as_str()?).ok()
}

/// The direction in the id of an entry of `within`'s object `at`.
fn marked(within: &Properties, [group, object]: [&str; 2]) -> Option<&'static str> {
    let list = within.get(group)?.get(object)?.as_array()?;
    parse(list.iter().find_map(mark_value)?).ok()
}

/// What follows [`MARK`] in an entry's id.
fn mark_value(entry: &Value) -> Option<&str> {
    entry.get("selector")?.get("id")?.as_str()?.strip_prefix(MARK)
}

/// Writes `direction` in the id of an entry of `within`'s object `at`, the other entries kept.
fn mark(within: &mut Properties, [group, object]: [&str; 2], direction: &'static str) {
    let set = direction != NOT_SET;
    if !set && marked(within, [group, object]).is_none() {
        return;
    }
    let Some(objects) = within.entry(group).or_insert_with(|| json!({})).as_object_mut() else {
        return;
    };
    let Some(list) = objects.entry(object).or_insert_with(|| json!([])).as_array_mut() else {
        return;
    };
    list.retain(|e| mark_value(e).is_none());
    if set {
        list.push(json!({"selector": {"id": format!("{MARK}{direction}")}, "properties": {}}));
    }
    if list.is_empty() {
        objects.shift_remove(object);
    }
    if objects.is_empty() {
        within.shift_remove(group);
    }
}

/// Writes `direction` in `extra`'s annotations, the others kept.
fn annotate(extra: &mut Properties, direction: &'static str) {
    let mut list = match extra.get("annotations") {
        Some(Value::Array(list)) => list.clone(),
        _ => Vec::new(),
    };
    let kept = list.len();
    list.retain(|a| !is_ours(a));
    if direction == NOT_SET {
        if list.len() == kept {
            return;
        }
    } else {
        list.push(json!({"name": ANNOTATION, "value": direction}));
    }
    if list.is_empty() {
        extra.shift_remove("annotations");
    } else {
        extra.insert("annotations".into(), Value::Array(list));
    }
}

/// Whether the direction `set` reads from right to left (`auto`: as `culture`, the model's);
/// `None` when none is set.
fn own_rtl(set: &str, culture: Option<&str>) -> Option<bool> {
    match set {
        "rtl" => Some(true),
        "ltr" => Some(false),
        "auto" => Some(culture.is_some_and(bicraft_locale::right_to_left)),
        _ => None,
    }
}

/// Whether `page` reads from right to left. Not set, it does not, whatever the report's language:
/// a report made in Desktop for such readers is often already turned by hand.
pub(crate) fn page_rtl(page: &Page, culture: Option<&str>) -> bool {
    own_rtl(of_page(page), culture).unwrap_or(false)
}

/// Whether `v` does: its own direction, else its page's.
pub(crate) fn visual_rtl(v: &Visual, page: &Page, culture: Option<&str>) -> bool {
    own_rtl(of_visual(v), culture).unwrap_or_else(|| page_rtl(page, culture))
}

/// The snapshot's fields of a page or visual: `direction` when one is set, `rtl: true` when it
/// reads from right to left (the renderer turns it, the app's keys follow). A report read from
/// left to right has neither.
fn put(o: &mut Map<String, Value>, set: &str, rtl: bool) {
    if set != NOT_SET {
        o.insert("direction".into(), json!(set));
    }
    if rtl {
        o.insert("rtl".into(), Value::Bool(true));
    }
}

pub(crate) fn put_page(o: &mut Map<String, Value>, page: &Page, culture: Option<&str>) {
    put(o, of_page(page), page_rtl(page, culture));
}

pub(crate) fn put_visual(o: &mut Map<String, Value>, v: &Visual, page: &Page, culture: Option<&str>) {
    put(o, of_visual(v), visual_rtl(v, page, culture));
}

/// `page.set_direction`: the direction of a page, or of the visuals named.
pub(crate) fn page_set_direction(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["page", "direction", "visual", "visuals"])?;
    let key = str_param(p, "page")?;
    let direction = parse(str_param(p, "direction")?)?;
    let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    let names = if given("visual") || given("visuals") {
        crate::canvas_edit::listed_names(p, MAX_VISUALS)?
    } else {
        Vec::new()
    };
    if crate::convert::source_is_legacy(s) {
        return Err(LEGACY.into());
    }
    let (model, r) = parts(s)?;
    let culture = model.and_then(|m| m.culture.clone());
    let culture = culture.as_deref();
    let i = page_index(r, key)?;
    let page = page_at_mut(r, i)?;
    let mut new = page.clone();
    if names.is_empty() {
        set_page(&mut new, direction);
    }
    let mut set = Vec::with_capacity(names.len());
    for n in &names {
        if let Some(v) = new.visuals.get_mut(visual_index(page, n)?) {
            set_visual(v, direction);
            set.push(v.name.clone());
        }
    }
    let visuals: Vec<Value> = new
        .visuals
        .iter()
        .filter(|v| set.contains(&v.name))
        .map(|v| json!({"visual": v.name, "right_to_left": visual_rtl(v, &new, culture)}))
        .collect();
    let mut out = json!({
        "page": new.name,
        "direction": direction,
        "right_to_left": page_rtl(&new, culture),
        "changed": new != *page,
    });
    if !names.is_empty() {
        out["visuals"] = Value::Array(visuals);
    }
    if new != *page {
        *page = new;
        s.report_dirty = true;
    }
    if let Some(w) = save_warning(s) {
        out["note"] = json!(w);
    }
    Ok(out)
}

/// What a save says of the visuals that read from right to left: Power BI Desktop shows them from
/// left to right, unless the file is written turned for it (`crate::turn`). `None` when the report
/// has none.
pub(crate) fn save_warning(s: &Session) -> Option<String> {
    let r: &Report = s.report.as_ref()?;
    if crate::turn::on(r) {
        return None;
    }
    let culture = s.model.as_ref().and_then(|m| m.culture.as_deref());
    let turned = |v: &&Visual, p: &Page| {
        v.visual_type.as_deref().is_some_and(|t| !same_both_ways(t)) && visual_rtl(v, p, culture)
    };
    let pages: Vec<(&str, usize)> = r
        .pages
        .iter()
        .map(|p| {
            let n = p.visuals.iter().filter(|v| turned(v, p)).count();
            (p.display_name.as_str(), n)
        })
        .filter(|(_, n)| *n > 0)
        .collect();
    if pages.is_empty() {
        return None;
    }
    let count: usize = pages.iter().map(|(_, n)| n).sum();
    let named: Vec<&str> = pages.iter().take(MAX_PAGES_NAMED).map(|(p, _)| *p).collect();
    let more = match pages.len().saturating_sub(MAX_PAGES_NAMED) {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    Some(format!(
        "Power BI Desktop will show this report from left to right: only BIcraft draws its visuals set \
         to read from right to left ({count} on {}{more}). `report.turn_for_desktop` writes the file turned \
         for Desktop too",
        named.join(", ")
    ))
}

#[cfg(test)]
#[path = "direction_tests.rs"]
mod tests;
