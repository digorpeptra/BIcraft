//! BIcraft List slicer (docs/formats/table-pack.md "List slicer"): the values of a field to
//! choose from, as a list of check boxes (or radio buttons when only one can be chosen) or as
//! buttons in columns, with "Select all" and a search box; from the first item the reader
//! scrolled to. The Rust twin of `crates/engine/src/table_pack/slicer.ts`.
//!
//! Role: render slicer

use std::collections::HashSet;

use serde_json::{Value, json};

use super::table::{BAR, Scroll, heading, line_of, opts_of, scroll_bar, value_text, whole, zone};
use super::{
    Out, PAD, circle, fit, lang_of, line, look_of, opt_bool, opt_color, opt_enum, opt_num, options_of, rect,
    respelled_in, rows_of, text,
};
use crate::canvas::Canvas;
use crate::data::{Ctx, Dataset, get};
use crate::direction::Kept;
use crate::hits::{Check, HitAction};
use crate::inks::Ink;
use crate::look::Look;
use crate::spec::{Prim, dressed, r2};
use crate::visual_words::word;

/// Most items read, and most characters of a search.
pub const MAX_ITEMS: usize = crate::cuts::MAX_ROWS;
pub const MAX_SEARCH: usize = 200;
/// A check box's side, and the space between two buttons.
const BOX: f64 = 14.0;
const GAP: f64 = 6.0;
/// The narrowest button when the columns are automatic.
const BUTTON_W: f64 = 110.0;

/// A value's identity among the items: numbers by value, texts by their letters, a blank its own.
fn item_key(v: Option<&Value>) -> String {
    match v {
        Some(Value::Number(n)) => match n.as_f64().filter(|x| x.is_finite()) {
            Some(x) => format!("n{}", x + 0.0),
            None => String::new(),
        },
        Some(Value::String(s)) => format!("s{s}"),
        Some(Value::Bool(b)) => format!("b{b}"),
        _ => String::new(),
    }
}

/// A distinct value of the first column: the row it comes from, its identity and its text.
struct Item {
    row: usize,
    key: String,
    label: String,
}

/// The keys of the values chosen, as the items spell them.
fn chosen_of(input: &Value, items: &[Item]) -> HashSet<String> {
    let named = input
        .get("selected")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_ITEMS)
        .map(|v| item_key(Some(v)))
        .collect();
    respelled_in(input, named, items.iter().map(|i| i.key.as_str()))
        .into_iter()
        .collect()
}

fn items_of(input: &Value) -> Vec<Item> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (row, r) in rows_of(input, MAX_ITEMS).iter().enumerate() {
        let key = item_key(r.first());
        if seen.insert(key.clone()) {
            let label = value_text(input, 0, r.first(), None);
            out.push(Item { row, key, label });
        }
    }
    out
}

/// An edge around a shape.
fn edged(mut p: Prim, stroke: &str, sw: f64, rx: f64) -> Prim {
    if let Prim::Rect { deco, .. } | Prim::Circle { deco, .. } = &mut p {
        deco.stroke = stroke.to_string();
        deco.sw = sw;
        if rx > 0.0 {
            deco.rx = rx;
        }
    }
    p
}

/// A list's check box (or radio button) of side [`BOX`] in `state` (0 clear, 1 chosen, 2 some
/// chosen), ink `ink` when chosen; its mark keeps its shape from right to left.
fn check_box(out: &mut Out, k: &Look, x: f64, y: f64, state: u8, single: bool, ink: &str) -> Vec<usize> {
    let at = out.prims.len();
    let edge = if state == 1 { ink } else { k.text };
    let mid = BOX / 2.0;
    if single {
        let c = circle(x + mid, y + mid, mid - 0.5, &k.surface, 1.0);
        out.prims.push(edged(c, edge, 1.0, 0.0));
        if state == 1 {
            out.prims.push(circle(x + mid, y + mid, mid - 3.5, ink, 1.0));
        }
        return (at..out.prims.len()).collect();
    }
    let fill = if state == 1 { ink } else { k.surface.as_str() };
    let b = rect(x, y, BOX, BOX, fill, 1.0);
    out.prims
        .push(edged(b, edge, 1.0, if k.rounded { 3.0 } else { 0.0 }));
    if state == 1 {
        out.prims.push(Prim::Path {
            points: [(3.0, 7.5), (6.0, 10.5), (11.0, 4.0)]
                .iter()
                .map(|(dx, dy)| (r2(x + dx), r2(y + dy)))
                .collect(),
            stroke: k.on(ink, ink),
            width: 1.8,
            ink: Ink::Plain,
        });
        out.kept.push(Kept {
            from: at + 1,
            to: at + 2,
            cx: x + mid,
        });
    } else if state == 2 {
        out.prims
            .push(line(x + 3.5, y + mid, x + BOX - 3.5, y + mid, ink, 2.0));
    }
    (at..out.prims.len()).collect()
}

/// Lays out `{rows: [[value]…], formats, options, selected, inverted, query, first}` in a `w`×`h`
/// visual.
pub fn layout(input: &Value, w: f64, h: f64) -> Out {
    let mut out = Out::default();
    if !(w >= 24.0 && h >= 24.0 && w.is_finite() && h.is_finite()) {
        return out;
    }
    let k = look_of(input);
    let o = options_of(input);
    let lang = lang_of(input);
    k.push_card(&mut out.prims, w, h);
    let single = opt_bool(o, "single", false);
    let buttons = opt_enum(o, "slicerMode", &["list", "buttons"], "list") == "buttons";
    let it = opts_of(o, "item", k.name, k.label);
    let size = it.set.size;
    let ink = opt_color(o, "itemFill", &k.color(0));
    let ink_on = opt_color(o, "itemChosenText", "");
    let back = opt_color(o, "itemBack", "");
    let edge = opt_color(o, "itemEdge", k.text);
    // the space between two items, and above and below an item's text
    let gap = opt_num(o, "itemGap", 0.0, 40.0, if buttons { GAP } else { 0.0 });
    let pad = opt_num(o, "itemPadding", 0.0, 60.0, if buttons { 16.0 } else { 14.0 });
    let all = items_of(input);
    let chosen = chosen_of(input, &all);
    let inverted = input.get("inverted") == Some(&Value::Bool(true));
    let is_on = |i: &Item| !chosen.is_empty() && chosen.contains(&i.key) != inverted;
    let mut y = heading(&mut out, &k, o, "start", w).max(PAD);
    // the search box: a click on it lets the reader type
    let query = input.get("query").and_then(Value::as_str).unwrap_or("");
    let query = line_of(query, MAX_SEARCH).trim().to_string();
    if opt_bool(o, "searchBox", false) && h - y >= size + 14.0 {
        let bh = size + 12.0;
        let at = out.prims.len();
        let f = rect(PAD, y, w - 2.0 * PAD, bh, &k.surface, 1.0);
        out.prims
            .push(edged(f, k.text, 1.0, if k.rounded { 4.0 } else { 0.0 }));
        let cy = y + bh / 2.0;
        let lens = circle(PAD + 11.0, cy - 1.0, 4.0, &k.surface, 1.0);
        out.prims.push(edged(lens, k.text, 1.2, 0.0));
        out.prims
            .push(line(PAD + 14.0, cy + 2.0, PAD + 17.0, cy + 5.0, k.text, 1.4));
        let search = word(lang, "Search");
        let shown = if query.is_empty() { search } else { &query };
        let s = fit(shown, size, w - 2.0 * PAD - 32.0);
        let mut with = Vec::new();
        if !s.is_empty() {
            with.push(out.prims.len());
            out.prims
                .push(dressed(text(PAD + 24.0, cy, s, size, k.text, "start"), &it));
        }
        out.hit_at(
            -1,
            at,
            json!({"with": with, "part": "search", "item": -1, "state": 0, "label": search}),
        );
        y += bh + 6.0;
    }
    let q = query.to_lowercase();
    let items: Vec<&Item> = all
        .iter()
        .filter(|i| q.is_empty() || i.label.to_lowercase().contains(&q))
        .collect();
    // "Select all" first, over every value
    let lead = usize::from(opt_bool(o, "selectAll", false) && !single && q.is_empty());
    let on = if lead > 0 {
        all.iter().filter(|i| is_on(i)).count()
    } else {
        0
    };
    let n = items.len() + lead;
    let room = h - y - 4.0;
    if n == 0 || room < size + 2.0 {
        let s = if n == 0 {
            fit(word(lang, "No item"), size, w - 2.0 * PAD)
        } else {
            String::new()
        };
        if !s.is_empty() && room >= size + 2.0 {
            out.prims.push(dressed(
                text(PAD, y + size / 2.0 + 4.0, s, size, k.text, "start"),
                &it,
            ));
        }
        return out;
    }
    let entry = |i: usize| -> (&str, u8, i64) {
        match i.checked_sub(lead).and_then(|i| items.get(i)) {
            Some(x) => (&x.label, u8::from(is_on(x)), x.row as i64),
            None => {
                let state = match on {
                    0 => 0,
                    n if n == all.len() => 1,
                    _ => 2,
                };
                (word(lang, "Select all"), state, -1)
            }
        }
    };
    let pitch = size + pad + gap;
    let inner = w - 2.0 * PAD;
    let mut c = 1;
    if buttons {
        c = whole(o.get("slicerColumns"), 50, 0);
        if c == 0 {
            c = (((inner + gap) / (BUTTON_W + gap)).floor().max(1.0) as usize).max(1);
        }
        c = c.min(n);
    }
    let total = n.div_ceil(c);
    let vis = (((room + gap) / pitch).floor().max(1.0) as usize).min(total);
    let width = if vis < total { w - PAD - BAR } else { inner };
    let from = (whole(input.get("first"), 1_000_000_000, 0) / c).min(total.saturating_sub(vis));
    for i in from * c..((from + vis) * c).min(n) {
        let (label, state, row) = entry(i);
        let top = y + (i / c - from) as f64 * pitch;
        let at = out.prims.len();
        let part = if i < lead { "all" } else { "item" };
        let mut with = Vec::new();
        if buttons {
            let bw = (width - gap * (c as f64 - 1.0)) / c as f64;
            if bw < 6.0 {
                return out;
            }
            let x = PAD + (i % c) as f64 * (bw + gap);
            let fill = if state == 1 {
                ink.as_str()
            } else if back.is_empty() {
                k.surface.as_str()
            } else {
                back.as_str()
            };
            let t = k.tile(x, top, bw, pitch - gap, fill, 6.0, false);
            let edge = if state == 0 { &edge } else { &ink };
            out.prims
                .push(edged(t, edge, if state == 2 { 2.0 } else { 1.0 }, 0.0));
            let s = fit(label, size, bw - 12.0);
            if !s.is_empty() {
                let cy = top + (pitch - gap) / 2.0;
                let mut t = dressed(text(x + bw / 2.0, cy, s, size, k.label, "middle"), &it);
                if state == 1
                    && let Prim::Text { fill, .. } = &mut t
                {
                    *fill = if ink_on.is_empty() {
                        k.on(&ink, &ink)
                    } else {
                        ink_on.clone()
                    };
                }
                with.push(out.prims.len());
                out.prims.push(t);
            }
            out.hit_at(
                row,
                at,
                json!({"with": with, "part": part, "item": i, "state": state, "label": label}),
            );
            continue;
        }
        out.prims.push(zone(0.0, top, PAD + width, pitch));
        let cy = top + (pitch - gap) / 2.0;
        if !back.is_empty() {
            let mut b = rect(PAD - 4.0, top, width + 4.0, pitch - gap, &back, 1.0);
            if let Prim::Rect { deco, .. } = &mut b {
                deco.role = "band";
            }
            out.prims.push(b);
        }
        let marks = check_box(&mut out, &k, PAD + 1.0, cy - BOX / 2.0, state, single, &ink);
        let s = fit(label, size, width - BOX - 10.0);
        if !s.is_empty() {
            with.push(out.prims.len());
            let mut l = dressed(text(PAD + BOX + 9.0, cy, s, size, k.label, "start"), &it);
            if state == 1
                && !ink_on.is_empty()
                && let Prim::Text { fill, .. } = &mut l
            {
                *fill = ink_on.clone();
            }
            out.prims.push(l);
        }
        out.hit_at(
            row,
            at,
            json!({"with": with, "marks": marks, "part": part, "item": i, "state": state, "label": label}),
        );
    }
    if vis < total {
        let s = Scroll {
            unit: "items",
            across: false,
            first: from * c,
            shown: vis * c,
            count: total * c,
            per: c,
            step: pitch / c as f64,
            area: [0.0, y, w, room],
            bar: [w - BAR, y, BAR, room],
            thumb: [0.0; 2],
            start: 0,
            reversed: false,
        };
        scroll_bar(&mut out, &k, s);
    }
    out
}

/// The slicer's own input: the selection the snapshot gives (`slicer`, docs/view-snapshot.md).
pub(crate) fn add_input(input: &mut Value, v: &Value) {
    let sl = get(v, "slicer");
    input["selected"] = get(sl, "selected").clone();
    input["inverted"] = get(sl, "inverted").clone();
}

/// Records what a click on each item does (the actions of the built-in slicers, which the app
/// lays its accessible items over, `Hit::check`): an item toggles, "Select all" clears the
/// choice, the search box opens the list of values with its own search.
pub(crate) fn hits(cv: &mut Canvas, input: &Value, out: &Out, ds: &Dataset, ctx: &Ctx<'_>) {
    if !ctx.ix.on() {
        return;
    }
    let o = options_of(input);
    let single = opt_bool(o, "single", false);
    let items = items_of(input);
    let lead = usize::from(opt_bool(o, "selectAll", false) && !single);
    let count = items.len() + lead;
    let per_row = out.scroll.first().map_or(1, |s| s.per).max(1);
    let chosen = chosen_of(input, &items);
    let inverted = input.get("inverted") == Some(&Value::Bool(true));
    let value = |row: usize| {
        ds.rows.get(row).and_then(|r| {
            let c = ds
                .cols
                .iter()
                .position(|c| c.role.eq_ignore_ascii_case("field"))?;
            r.get(c)
        })
    };
    for h in &out.hits {
        let at = |k: &str| {
            h.get(k)
                .and_then(Value::as_u64)
                .and_then(|x| usize::try_from(x).ok())
        };
        let Some(p) = at("prim").and_then(|i| out.prims.get(i)) else {
            continue;
        };
        let label = h.get("label").and_then(Value::as_str).unwrap_or("");
        let part = h.get("part").and_then(Value::as_str).unwrap_or("");
        let action = match part {
            "all" => ctx.ix.slicer("slicer_select_all", None),
            "item" => match at("row").and_then(value) {
                Some(x) => ctx.ix.slicer("slicer_toggle", Some(x)),
                None => HitAction::None,
            },
            _ => {
                let list: Vec<Value> = items
                    .iter()
                    .map(|i| {
                        let on = !chosen.is_empty() && chosen.contains(&i.key) != inverted;
                        json!({"label": i.label, "value": value(i.row).cloned().unwrap_or(Value::Null), "on": on})
                    })
                    .collect();
                ctx.ix.popup(
                    "dropdown",
                    json!({"items": list, "offset": 0, "all": items.len(), "select_all": Value::Null, "single": single}),
                )
            }
        };
        // a text cut short shows whole in the tooltip
        let cut = h
            .get("with")
            .and_then(|w| w.get(0))
            .and_then(Value::as_u64)
            .and_then(|i| out.prims.get(usize::try_from(i).ok()?))
            .is_none_or(|t| !matches!(t, Prim::Text { text, .. } if text == label));
        let tip = if cut && part == "item" {
            vec![(String::new(), label.to_string())]
        } else {
            Vec::new()
        };
        let check = (part != "search").then(|| Check {
            label: label.to_string(),
            state: at("state").and_then(|s| u8::try_from(s).ok()).unwrap_or(0),
            radio: single,
            index: at("item").unwrap_or(0),
            count,
            per_row,
        });
        for s in crate::own_hits::shapes_of(p) {
            let hit = ctx.ix.hit(s, action.clone(), tip.clone());
            cv.hit(match &check {
                Some(c) => hit.map(|h| h.checked(c.clone())),
                None => hit,
            });
        }
    }
}
