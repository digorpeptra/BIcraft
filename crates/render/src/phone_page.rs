//! The page a phone shows its reader (docs/dev/browser-app.md, "On a phone"): the mobile layout its author made,
//! else the page laid out again ([`crate::recompose`]), with the row its filters' pills stand on. The app
//! (`bicraft-ui`) draws it, and so does a server for the picture a phone shows while the app is loading
//! (docs/dev/browser-app.md, "The first page on a phone"): both ask here, so that the one stands where the other was.
//!
//! Role: infer report page (ui)

use bicraft_locale::calendar;
use serde_json::{Value, json};

use crate::{Assets, FontBook, recompose};

/// A portrait phone screen (points): the least height of the page read. BIcraft's choice (Desktop's
/// visible height is its window's).
pub const LEAST_H: f64 = 568.0;
/// Room under the lowest visual of a page read.
const ROOM: f64 = 8.0;
/// Most visuals of a page considered.
const MAX_VISUALS: usize = 2000;
/// Most filters a phone offers.
pub const MAX_PILLS: usize = 60;
/// Most items of a slicer read to know whether a phone offers them.
const MAX_ITEMS: usize = 1000;

fn num(v: &Value, k: &str) -> Option<f64> {
    v.get(k).and_then(Value::as_f64).filter(|x| x.is_finite())
}

/// Whether page `page` of `snap` has visuals on its mobile layout.
pub fn has_layout(snap: &Value, page: usize) -> bool {
    snap.pointer(&format!("/report/pages/{page}/visuals"))
        .and_then(Value::as_array)
        .is_some_and(|a| {
            a.iter()
                .take(MAX_VISUALS)
                .any(|v| v.get("mobile").is_some_and(Value::is_object))
        })
}

/// The keys of a visual's `mobile` that say where it stands there, not how it is drawn.
const PLACE: [&str; 7] = ["x", "y", "z", "width", "height", "tab_order", "formatted"];

/// `snap` with page `page` as its author laid it out for phones: the phone canvas's width, at least `least`
/// high, `room` left under its last visual, holding only the visuals placed on the mobile layout, at their
/// phone place, with their phone format.
pub fn authored(snap: &Value, page: usize, least: f64, room: f64) -> Option<Value> {
    let p = snap.pointer(&format!("/report/pages/{page}"))?;
    let mut list = Vec::new();
    let mut bottom: f64 = 0.0;
    for v in p
        .get("visuals")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_VISUALS)
    {
        let Some(m) = v.get("mobile").filter(|m| m.is_object()) else {
            continue;
        };
        if !v.get("type").is_some_and(Value::is_string) {
            continue;
        }
        let (Some(x), Some(y), Some(w), Some(h)) =
            (num(m, "x"), num(m, "y"), num(m, "width"), num(m, "height"))
        else {
            continue;
        };
        let mut e = v.clone();
        let Some(o) = e.as_object_mut() else { continue };
        for (k, n) in [
            ("x", x),
            ("y", y),
            ("width", w),
            ("height", h),
            ("z", num(m, "z").unwrap_or(0.0)),
        ] {
            o.insert(k.into(), json!(n));
        }
        // the Tab key follows the phone's own order, else the page read from top to bottom
        let tab = m.get("tab_order").cloned().unwrap_or(Value::Null);
        o.insert("tab_order".into(), tab);
        // what the phone draws otherwise than the page: its format and title, a text box's words, a
        // button, the settings of BIcraft's own visuals, its rows with conditional formats of its own
        let own = m.as_object().into_iter().flatten();
        for (k, x) in own.filter(|(k, _)| !PLACE.contains(&k.as_str())) {
            let mut x = x.clone();
            if let (Some(x), Some(cards)) = (x.as_object_mut(), o.get(k).and_then(|p| p.get("cards"))) {
                x.entry("cards").or_insert_with(|| cards.clone());
            }
            o.insert(k.clone(), x);
        }
        o.remove("mobile");
        // groups are the desktop layout's: on the phone every visual stands alone
        o.insert("parent_group".into(), Value::Null);
        bottom = bottom.max(y + h);
        list.push(e);
    }
    let height = least.max((bottom + room).ceil()).min(20_000.0);
    let mut out = snap.clone();
    let slot = out
        .pointer_mut(&format!("/report/pages/{page}"))?
        .as_object_mut()?;
    slot.insert("width".into(), json!(crate::phone::WIDTH));
    slot.insert("height".into(), json!(height));
    slot.insert("visuals".into(), Value::Array(list));
    // the phone canvas starts at the top
    slot.remove("vertical_alignment");
    Some(out)
}

/// The author's layout as it is read ([`authored`]).
pub fn read(snap: &Value, page: usize) -> Option<Value> {
    authored(snap, page, LEAST_H, ROOM)
}

/// Page `page` of `snap` as a phone shows it to a reader: its author's layout when `own`, else laid out
/// again without `slicers`, which the pills stand for; with their row when `pills`. `None` when nothing is
/// left to show.
pub fn for_reader(
    snap: &Value,
    page: usize,
    assets: &dyn Assets,
    fonts: &FontBook,
    own: bool,
    slicers: &[String],
    pills: bool,
) -> Option<Value> {
    let mut s = if own {
        let mut s = read(snap, page)?;
        recompose::grounded(&mut s, snap, page, assets, fonts);
        let culture = recompose::culture(snap);
        let all = s.pointer_mut(&format!("/report/pages/{page}/visuals"));
        for v in all.and_then(Value::as_array_mut).into_iter().flatten() {
            recompose::flat_names(v, &culture);
        }
        s
    } else {
        recompose::snapshot(snap, page, assets, fonts, slicers)?
    };
    if pills {
        recompose::make_room(&mut s, page);
    }
    Some(s)
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// The day a text that starts with `YYYY-MM-DD` says.
pub fn day(text: &str) -> Option<i64> {
    let mut parts = text.trim().get(..10)?.split('-');
    let mut next = || parts.next()?.parse::<i64>().ok();
    let (y, m, d) = (next()?, next()?, next()?);
    calendar::serial_of_valid(y, m, d)
}

/// Whether column `name` of table `table` holds dates.
fn dated(snap: &Value, table: &str, name: &str) -> bool {
    let named = |v: &&Value, n: &str| text(v, "name").eq_ignore_ascii_case(n);
    snap.pointer("/model/tables")
        .and_then(Value::as_array)
        .and_then(|all| all.iter().find(|t| named(t, table)))
        .and_then(|t| list(t, "columns").iter().find(|c| named(c, name)))
        .is_some_and(|c| text(c, "data_type").eq_ignore_ascii_case("dateTime"))
}

/// Whether a pill stands for slicer `v` on a phone: one with values (of its first field when it has several),
/// a period, a range, a value to slide or a text to choose.
pub fn piled(snap: &Value, v: &Value, fonts: &FontBook) -> bool {
    if !matches!(
        text(v, "type"),
        "slicer" | "listSlicer" | "advancedSlicerVisual" | "textSlicer"
    ) {
        return false;
    }
    let (Some(sl), Some((field, more))) = (v.get("slicer"), list(v, "fields").split_first()) else {
        return false;
    };
    if text(v, "type") == "textSlicer" {
        return true;
    }
    match text(sl, "mode") {
        "between" | "before" | "after" | "relative" | "single" if !more.is_empty() => false,
        "single" => crate::words::slider_values(snap, v, fonts).is_some(),
        "between" | "before" | "after" => {
            let dates = dated(snap, text(field, "table"), text(field, "name"));
            ["min", "max"].iter().all(|k| {
                sl.get("domain").and_then(|d| d.get(k)).is_some_and(|x| {
                    if dates {
                        x.as_str().and_then(day).is_some()
                    } else {
                        x.as_f64().is_some_and(f64::is_finite)
                    }
                })
            })
        }
        "relative" => true,
        _ => crate::words::slicer_items(snap, v, fonts, None, MAX_ITEMS).is_some(),
    }
}

/// Whether the reader is offered a filter of the page beside its slicers: a card of the page or of the report
/// that its author did not hide, in a report that shows its filters.
fn filtered(snap: &Value, page: &Value) -> bool {
    let shown = snap.pointer("/report/settings/filter_pane_visible");
    let card = |c: &Value| {
        let kind = text(c, "kind");
        let hidden = c.get("hidden").and_then(Value::as_bool) == Some(true);
        kind != "points" && !text(c, "field").is_empty() && !hidden
    };
    let report = snap.pointer("/report/filters").and_then(Value::as_array);
    shown.and_then(Value::as_bool) != Some(false)
        && (list(page, "filters").iter().any(card) || report.is_some_and(|all| all.iter().any(card)))
}

/// The slicers of page `page` of `snap` that pills stand for on a phone, and whether there is any pill: what
/// `bicraft-ui`'s `phone_choices.rs` offers a reader who may filter.
pub fn pills(snap: &Value, page: usize, fonts: &FontBook) -> (Vec<String>, bool) {
    let Some(p) = snap.pointer(&format!("/report/pages/{page}")) else {
        return (Vec::new(), false);
    };
    let visuals = list(p, "visuals");
    let slicers: Vec<String> = visuals
        .iter()
        .take(MAX_VISUALS)
        .filter(|v| !recompose::hidden(visuals, v) && piled(snap, v, fonts))
        .take(MAX_PILLS)
        .map(|v| text(v, "name").to_string())
        .collect();
    let any = !slicers.is_empty() || filtered(snap, p);
    (slicers, any)
}
