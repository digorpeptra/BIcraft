//! BIcraft Card (docs/formats/table-pack.md "Card"): a value with its label, and the same card
//! repeated: one per field, or with a category one per value of it, named after the value, its
//! fields side by side. The cards share the visual in the grid that gives them the most room,
//! and scroll by rows when they would be too small. The Rust twin of
//! `crates/engine/src/table_pack/card.ts`.
//!
//! Role: render visual

use serde_json::{Value, json};

use super::table::{
    BAR, Scroll, anchored, carded, clear, heading, names_in, opts_of, role_cols, scroll_bar, value_text,
    value_text_as, whole, widest,
};
use super::{Out, PAD, fit, look_of, opt_bool, opt_enum, options_of, own_format, rows_of, text, text_in};
use crate::data::{Ctx, Dataset};
use crate::look::{mix, text_w};
use crate::own_hits::{Target, role_col, tip_line};
use crate::spec::dressed;

/// Most cards and most fields read.
pub const MAX_ROWS: usize = 1000;
pub const MAX_FIELDS: usize = 12;
/// The space between two cards, and between two fields of one.
const GAP: f64 = 8.0;
/// The narrowest card and field drawn, and a card's width once they scroll.
const CARD_W: f64 = 96.0;
const FIELD_W: f64 = 72.0;
const SCROLLED_W: f64 = 160.0;

/// One card drawn: its data row, its name, its fields and their texts.
struct One {
    row: usize,
    title: String,
    fields: Vec<usize>,
    texts: Vec<String>,
}

/// `v` as a count from 1 to `max`.
fn count(v: f64, max: usize) -> usize {
    if v >= 1.0 { (v as usize).min(max) } else { 1 }
}

/// Lays out `{rows: [[category, value…]…], names, categoryName, formats, options, text, first}`
/// in a `w`×`h` visual.
pub fn layout(input: &Value, w: f64, h: f64) -> Out {
    let mut out = Out::default();
    let k = look_of(input);
    let o = options_of(input);
    let names = names_in(input, MAX_FIELDS);
    let mut rows = rows_of(input, MAX_ROWS);
    if !(w >= 24.0 && h >= 24.0 && w.is_finite() && h.is_finite()) || names.is_empty() {
        return out;
    }
    let cats = input
        .get("categoryName")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    if !cats {
        rows.truncate(1);
    }
    let n = if cats {
        rows.len()
    } else {
        rows.len() * names.len()
    };
    let nf = if cats { names.len() } else { 1 };
    let align = opt_enum(
        o,
        "cardAlign",
        &["start", "center", "end"],
        if cats { "start" } else { "center" },
    );
    // the texts: the value's card (its size -1 when not set), the labels, the cards' names
    let tl = text_in(input, "labels", -1.0, k.label);
    let values = tl.shown(true);
    let lt = opts_of(o, "label", k.name, k.text);
    let mut labels = opt_bool(o, "labelShow", true);
    let above = opt_enum(o, "labelPosition", &["below", "above"], "below") == "above";
    let ct = opts_of(o, "cardTitle", k.name + 1.0, k.label);
    if n <= 1 {
        k.push_card(&mut out.prims, w, h);
    }
    let top = heading(&mut out, &k, o, align, w);
    // the cards' shadow stays inside the visual
    let room = h - top - if n > 1 && k.card && k.shadow { 4.0 } else { 0.0 };
    if n == 0 || room < 12.0 {
        return out;
    }
    let ls = lt.set.size;
    let own = tl.set.size.max(0.0);
    let title_h = if cats { ct.set.size + 6.0 } else { 0.0 };
    let per_line = |cw: f64| count(((cw - 2.0 * PAD + GAP) / (FIELD_W + GAP)).floor(), nf);
    // the least height of a card `cw` wide
    let need = |cw: f64| {
        let lines = nf.div_ceil(per_line(cw)) as f64;
        let value = match (values, own > 0.0) {
            (false, _) => 0.0,
            (true, true) => own,
            (true, false) => 16.0,
        };
        2.0 * PAD + title_h + lines * (value + if labels { ls + 4.0 } else { 0.0 }) + (lines - 1.0) * GAP
    };
    let wide = |c: usize, width: f64| (width - GAP * (c as f64 - 1.0)) / c as f64;
    let most = count(((w + GAP) / (CARD_W + GAP)).floor(), n);
    let mut c = whole(o.get("cardColumns"), 50, 0).min(n);
    if c == 0 {
        let mut score = f64::NEG_INFINITY;
        for i in 1..=most {
            let r = n.div_ceil(i) as f64;
            let cw = wide(i, w);
            let ch = (room - GAP * (r - 1.0)) / r;
            let v = cw.min(ch * 2.0);
            if ch >= need(cw) && v > score {
                c = i;
                score = v;
            }
        }
        if c == 0 {
            c = if n == 1 {
                1
            } else {
                count(((w - BAR + GAP) / (SCROLLED_W + GAP)).floor(), most)
            };
        }
    }
    let total = n.div_ceil(c);
    let mut cw = wide(c, w);
    let mut vis = total;
    if total > 1 && (room - GAP * (total as f64 - 1.0)) / (total as f64) < need(cw) {
        cw = wide(c, w - BAR);
        vis = count(((room + GAP) / (need(cw) + GAP)).floor(), total - 1);
    }
    let ch = (room - GAP * (vis as f64 - 1.0)) / vis as f64;
    if !(cw >= 8.0 && ch >= 8.0) {
        return out;
    }
    let from = (whole(input.get("first"), 1_000_000_000, 0) / c).min(total.saturating_sub(vis));
    let mut drawn: Vec<One> = Vec::new();
    for i in from * c..((from + vis) * c).min(n) {
        let row = if cats { i } else { 0 };
        let cells = rows.get(row).copied().unwrap_or_default();
        let fields: Vec<usize> = if cats { (0..names.len()).collect() } else { vec![i] };
        let texts = fields
            .iter()
            .map(|j| {
                let own = own_format(input, 1 + j, row);
                value_text_as(input, 1 + j, own, cells.get(1 + j), Some(&tl))
            })
            .collect();
        drawn.push(One {
            row,
            title: if cats {
                value_text(input, 0, cells.first(), None)
            } else {
                String::new()
            },
            fields,
            texts,
        });
    }
    // one size for every value: what the cards' height and the longest text leave
    let per = per_line(cw);
    let lines = nf.div_ceil(per) as f64;
    let pad = if ch < 48.0 { 3.0 } else { PAD };
    let fw = (cw - 2.0 * pad - GAP * (per as f64 - 1.0)) / per as f64;
    let line_h = (ch - 2.0 * pad - title_h - GAP * (lines - 1.0)) / lines;
    labels = labels && (!values || line_h >= (if own > 0.0 { own } else { 10.0 }) + ls + 4.0);
    let mut vs = own;
    if own <= 0.0 {
        let long = widest(drawn.iter().flat_map(|d| d.texts.iter())) as f64;
        vs = ((line_h - if labels { ls + 4.0 } else { 0.0 }) * 0.8)
            .min(fw * 0.3)
            .min(if n == 1 { 60.0 } else { 32.0 });
        vs = vs.min((fw / (long * 0.55) - 0.01).max(9.0)).max(8.0);
    }
    let one = if values { vs } else { 0.0 }
        + match (labels, values) {
            (false, _) => 0.0,
            (true, true) => ls + 4.0,
            (true, false) => ls,
        };
    let block = title_h + lines * one + (lines - 1.0) * GAP;
    let edge = if k.night {
        mix(&k.surface, "#FFFFFF", 0.08)
    } else {
        "#E9E8E3".to_string()
    };
    for (i, d) in drawn.iter().enumerate() {
        let ox = (i % c) as f64 * (cw + GAP);
        let oy = top + (i / c) as f64 * (ch + GAP);
        let mark = out.prims.len();
        let mut more: Vec<usize> = Vec::new();
        // a line that would leave a card too small for it is not drawn
        let inside = |y: f64, size: f64| y + size <= oy + ch + 0.5;
        out.prims.push(if n > 1 && k.card {
            carded(k.card(ox + 1.0, oy + 1.0, cw - 2.0, ch - 2.0, &k.surface, &edge))
        } else {
            clear(&k, ox, oy, cw, ch)
        });
        let mut y = oy + ((ch - block) / 2.0).max(pad);
        let name = fit(&d.title, ct.set.size, cw - 2.0 * pad);
        if !name.is_empty() && inside(y, ct.set.size) {
            let (x, a) = anchored(align, ox + pad, ox + cw - pad);
            let size = ct.set.size;
            more.push(out.prims.len());
            out.prims.push(dressed(
                text_w(x, y + size / 2.0, name, size, k.label, a, 0.0, 600),
                &ct,
            ));
        }
        y += title_h;
        for (f, (j, s)) in d.fields.iter().zip(&d.texts).enumerate() {
            let x0 = ox + pad + (f % per) as f64 * (fw + GAP);
            let y0 = y + (f / per) as f64 * (one + GAP);
            let (x, a) = anchored(align, x0, x0 + fw);
            let v = if values { fit(s, vs, fw) } else { String::new() };
            let l = match names.get(*j) {
                Some(name) if labels => fit(name, ls, fw),
                _ => String::new(),
            };
            let yv = y0 + if above && labels { ls + 4.0 } else { 0.0 };
            let yl = y0 + if above || !values { 0.0 } else { vs + 4.0 };
            if !v.is_empty() && inside(yv, vs) {
                more.push(out.prims.len());
                out.prims.push(dressed(
                    text_w(x, yv + vs / 2.0, v, vs, k.label, a, 0.0, 700),
                    &tl,
                ));
            }
            if !l.is_empty() && inside(yl, ls) {
                more.push(out.prims.len());
                out.prims
                    .push(dressed(text(x, yl + ls / 2.0, l, ls, k.text, a), &lt));
            }
        }
        let field = match d.fields.first() {
            Some(j) if !cats => *j as i64,
            _ => -1,
        };
        out.hit_at(
            d.row as i64,
            mark,
            json!({"with": more, "part": "card", "field": field, "item": from * c + i}),
        );
    }
    if vis < total {
        let s = Scroll {
            unit: "cards",
            across: false,
            first: from * c,
            shown: vis * c,
            count: total * c,
            per: c,
            step: (ch + GAP) / c as f64,
            area: [0.0, top, w, room],
            bar: [w - BAR, top, BAR, room],
            thumb: [0.0; 2],
            start: 0,
            reversed: false,
        };
        scroll_bar(&mut out, &k, s);
    }
    out
}

/// What each card selects and shows (`card_visual.ts` `point`): its row; the category's value,
/// its fields' and the Tooltips well's.
pub(crate) fn targets(out: &Out, ds: &Dataset, ctx: &Ctx<'_>) -> Vec<Target> {
    let values = role_cols(ds, "values", MAX_FIELDS);
    let at = |h: &Value, k: &str| {
        h.get(k)
            .and_then(Value::as_u64)
            .and_then(|x| usize::try_from(x).ok())
    };
    out.hits
        .iter()
        .filter_map(|h| {
            let (prim, row) = (at(h, "prim")?, at(h, "row")?);
            let mut tip = tip_line(ds, role_col(ds, "category"), row, ctx);
            let one = at(h, "field");
            for (j, c) in values.iter().enumerate() {
                if one.is_none_or(|f| f == j) {
                    tip.extend(tip_line(ds, Some(*c), row, ctx));
                }
            }
            tip.extend(super::tooltip_lines(ds, row, ctx));
            let mut prims = vec![prim];
            prims.extend(
                h.get("with")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|x| x.as_u64().and_then(|x| usize::try_from(x).ok())),
            );
            Some(Target {
                rows: vec![row],
                prims,
                tip,
                ..Target::default()
            })
        })
        .collect()
}
