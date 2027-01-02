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
use super::{
    Out, PAD, fit, line, look_of, opt_bool, opt_color, opt_enum, opt_num, options_of, outlined, own_format,
    rows_of, text, text_in,
};
use crate::data::{Ctx, Dataset};
use crate::identity::wider_in;
use crate::look::{mix, text_w};
use crate::own_hits::{Target, role_col, tip_line};
use crate::spec::{Prim, dressed};

/// Most cards and most fields read.
pub use crate::cuts::MAX_ROWS;
pub const MAX_FIELDS: usize = 12;
/// The space between two fields of a card, and between two cards by default.
const GAP: f64 = 8.0;
/// An accent bar's width.
const BAR_W: f64 = 4.0;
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

/// Rectangle `p` in colour `c`.
fn filled(mut p: Prim, c: &str, o: f64) -> Prim {
    if let Prim::Rect { fill, opacity, .. } = &mut p {
        *fill = c.to_string();
        *opacity = o;
    }
    p
}

/// `v` as a count from 1 to `max`.
fn count(v: f64, max: usize) -> usize {
    if v >= 1.0 { (v as usize).min(max) } else { 1 }
}

/// The first figure of the visual when it is one card for each field, as [`layout`] writes it.
pub(crate) fn figure(input: &Value) -> Option<String> {
    let one = input
        .get("categoryName")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty);
    let k = look_of(input);
    let tl = text_in(input, "labels", -1.0, &k.label);
    if !one || !tl.shown(true) || names_in(input, MAX_FIELDS).is_empty() {
        return None;
    }
    let row = rows_of(input, MAX_ROWS).first().copied()?;
    Some(value_text_as(
        input,
        1,
        own_format(input, 1, 0),
        row.get(1),
        Some(&tl),
    ))
}

/// Lays out `{rows: [[category, value…]…], names, categoryName, formats, options, text, first, window}`
/// in a `w`×`h` visual; of a card past the rows given (`super::window_of`) only the place is there.
pub fn layout(input: &Value, w: f64, h: f64) -> Out {
    let mut out = Out::default();
    let k = look_of(input);
    let o = options_of(input);
    let names = names_in(input, MAX_FIELDS);
    let mut rows = rows_of(input, MAX_ROWS);
    if !(w >= 24.0 && h >= 24.0 && w.is_finite() && h.is_finite()) {
        return out;
    }
    let cats = input
        .get("categoryName")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    if !cats {
        rows.truncate(1);
    }
    if rows.is_empty() || names.is_empty() {
        out.cuts.nothing(false);
        return out;
    }
    let (offset, every) = super::window_of(input);
    let n = if cats {
        every.unwrap_or(rows.len()).max(rows.len())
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
    let tl = text_in(input, "labels", -1.0, &k.label);
    let values = tl.shown(true);
    let lt = opts_of(o, "label", if k.staged() { k.tick } else { k.name }, &k.text);
    let mut labels = opt_bool(o, "labelShow", true);
    let above = opt_enum(o, "labelPosition", &["below", "above"], "below") == "above";
    let ct = opts_of(o, "cardTitle", k.name + 1.0, &k.label);
    // the cards: their colour when set, the space between them and inside them, their accent bar
    let tint = opt_color(o, "cardFill", "");
    let fill = if tint.is_empty() { &k.surface } else { &tint };
    let gap = opt_num(o, "cardGap", 0.0, 40.0, GAP);
    let margin = opt_num(o, "cardPadding", 0.0, 60.0, PAD);
    // for a presentation: a card's name on a band of the colour, a bar of it beside one without a name
    let banded = k.staged() && cats && !opt_bool(o, "accentShow", false);
    let strip =
        opt_bool(o, "accentShow", k.staged() && !cats).then(|| opt_color(o, "accentColor", &k.color(0)));
    let back = if n <= 1 { k.card_of(w, h) } else { None };
    let backed = back.is_some();
    if let Some(p) = back {
        out.prims.push(outlined(filled(p, fill, 1.0), o, &k));
    }
    let top = heading(&mut out, &k, o, align, w);
    // the cards as a ranking: a row each, from the first to the last
    let ranked = opt_bool(o, "rankShow", false);
    if ranked && cats {
        let texts = super::ranking::Texts {
            values: &tl,
            names: &ct,
            labels: &lt,
            labelled: labels,
        };
        let field = names.first().map_or("", String::as_str);
        super::ranking::layout(&mut out, &k, input, o, &rows, field, &texts, (w, h, top));
        return out;
    }
    let h = if ranked {
        h - super::ranking::no_category(&mut out, &k, input, w, h)
    } else {
        h
    };
    // the cards' shadow stays inside the visual
    let room = h - top - if n > 1 && k.card && k.shadow { 4.0 } else { 0.0 };
    if n == 0 || room < 12.0 {
        return out;
    }
    let ls = lt.set.size;
    let own = tl.set.size.max(0.0);
    let title_h = if cats {
        ct.set.size + if banded { 8.0 } else { 6.0 }
    } else {
        0.0
    };
    let per_line = |cw: f64| count(((cw - 2.0 * margin + GAP) / (FIELD_W + GAP)).floor(), nf);
    // the least height of a card `cw` wide
    let need = |cw: f64| {
        let lines = nf.div_ceil(per_line(cw)) as f64;
        let value = match (values, own > 0.0) {
            (false, _) => 0.0,
            (true, true) => own,
            (true, false) => 16.0,
        };
        2.0 * margin + title_h + lines * (value + if labels { ls + 4.0 } else { 0.0 }) + (lines - 1.0) * GAP
    };
    let wide = |c: usize, width: f64| (width - gap * (c as f64 - 1.0)) / c as f64;
    let most = count(((w + gap) / (CARD_W + gap)).floor(), n);
    let mut c = whole(o.get("cardColumns"), 50, 0).min(n);
    if c == 0 {
        let mut score = f64::NEG_INFINITY;
        for i in 1..=most {
            let r = n.div_ceil(i) as f64;
            let cw = wide(i, w);
            let ch = (room - gap * (r - 1.0)) / r;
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
                count(((w - BAR + gap) / (SCROLLED_W + gap)).floor(), most)
            };
        }
    }
    let total = n.div_ceil(c);
    let mut cw = wide(c, w);
    let mut vis = total;
    if total > 1 && (room - gap * (total as f64 - 1.0)) / (total as f64) < need(cw) {
        cw = wide(c, w - BAR);
        vis = count(((room + gap) / (need(cw) + gap)).floor(), total - 1);
    }
    let ch = (room - gap * (vis as f64 - 1.0)) / vis as f64;
    if !(cw >= 8.0 && ch >= 8.0) {
        return out;
    }
    let from = (whole(input.get("first"), 1_000_000_000, 0) / c).min(total.saturating_sub(vis));
    let mut drawn: Vec<One> = Vec::new();
    for i in from * c..((from + vis) * c).min(n) {
        // (one before the rows given has none)
        let row = if cats {
            i.checked_sub(offset).unwrap_or(usize::MAX)
        } else {
            0
        };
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
            title: if cats && row < rows.len() {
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
    let pad = if ch < 48.0 { margin.min(3.0) } else { margin };
    // the texts keep clear of the accent bar
    let side = if strip.is_some() {
        pad.max(BAR_W + 4.0)
    } else {
        pad
    };
    let fw = (cw - side - pad - GAP * (per as f64 - 1.0)) / per as f64;
    // (a name's band stands at the card's edge)
    let line_h = (ch - pad * if banded { 1.5 } else { 2.0 } - title_h - GAP * (lines - 1.0)) / lines;
    labels = labels && (!values || line_h >= (if own > 0.0 { own } else { 10.0 }) + ls + 4.0);
    let mut vs = own;
    // (the letters of an identity's font are wider than the layouts take one to be)
    let (wv, wn) = (wider_in(&k, "values", &tl), wider_in(&k, "names", &lt));
    if own > 0.0 {
        // a figure cut short is another figure: it is written smaller than the size asked
        let figures = drawn.iter().flat_map(|d| {
            let cells = rows.get(d.row).copied().unwrap_or_default();
            let number = move |j: &usize| cells.get(1 + j).is_some_and(Value::is_number);
            d.fields
                .iter()
                .zip(&d.texts)
                .filter(move |(j, _)| number(j))
                .map(|(_, s)| s)
        });
        vs = vs.min((fw / (widest(figures) as f64 * 0.55 * wv) - 0.01).max(8.0));
    } else {
        let long = widest(drawn.iter().flat_map(|d| d.texts.iter())) as f64;
        vs = ((line_h - if labels { ls + 4.0 } else { 0.0 }) * if k.staged() { 0.95 } else { 0.8 })
            .min(fw * if k.staged() { 0.36 } else { 0.3 })
            .min(match (n == 1, k.staged()) {
                (true, false) => 60.0,
                (true, true) => 84.0,
                (false, false) => 32.0,
                (false, true) => 44.0,
            });
        vs = vs.min((fw / (long * 0.55 * wv) - 0.01).max(9.0)).max(8.0);
    }
    // the labels at one size, smaller before one is cut
    let ls = drawn
        .iter()
        .flat_map(|d| d.fields.iter().filter_map(|j| names.get(*j)))
        .fold(ls, |a, s| a.min(crate::room::name_size(s, ls, fw / wn)));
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
        k.since(crate::look::CARD_EDGE, crate::look::EARLIER_EDGE)
            .to_string()
    };
    // cards without a card behind them: a light line between two of them
    let parted = !k.earlier
        && !k.minimal()
        && !k.card
        && !banded
        && tint.is_empty()
        && !opt_bool(o, "outlineShow", false);
    for i in 0..if parted { drawn.len() } else { 0 } {
        let (col, row) = ((i % c) as f64, (i / c) as f64);
        let (ox, oy) = (col * (cw + gap), top + row * (ch + gap));
        if row > 0.0 {
            let y = oy - gap / 2.0;
            let x0 = if col > 0.0 { ox - gap } else { pad };
            let x1 = if i % c + 1 == c { ox + cw - pad } else { ox + cw };
            out.prims.push(line(x0, y, x1, y, &k.grid, 1.0));
        }
        if col > 0.0 {
            let x = ox - gap / 2.0;
            out.prims.push(line(x, oy + pad, x, oy + ch - pad, &k.grid, 1.0));
        }
    }
    for (i, d) in drawn.iter().enumerate() {
        let ox = (i % c) as f64 * (cw + gap);
        let oy = top + (i / c) as f64 * (ch + gap);
        let mark = out.prims.len();
        let mut more: Vec<usize> = Vec::new();
        // a line that would leave a card too small for it is not drawn
        let inside = |y: f64, size: f64| y + size <= oy + ch + 0.5;
        out.prims.push(if n > 1 && k.card {
            let p = k.card(ox + 1.0, oy + 1.0, cw - 2.0, ch - 2.0, fill, &edge);
            outlined(carded(p), o, &k)
        } else if backed {
            clear(&k, ox, oy, cw, ch)
        } else {
            let p = clear(&k, ox, oy, cw, ch);
            outlined(if tint.is_empty() { p } else { filled(p, fill, 1.0) }, o, &k)
        });
        if d.row >= rows.len() {
            continue;
        }
        if let Some(c) = &strip {
            more.push(out.prims.len());
            out.prims.push(k.accent(ox + 1.0, oy + 1.0, BAR_W, ch - 2.0, c));
        }
        let mut y = if banded {
            oy
        } else {
            oy + ((ch - block) / 2.0).max(pad)
        };
        let title_ink = if banded {
            let ink = opt_color(o, "accentColor", &k.color(0));
            more.push(out.prims.len());
            out.prims.push(carded_band(ox, oy, cw, title_h - 2.0, &ink));
            k.on(&ink, &ink)
        } else {
            k.label.to_string()
        };
        let name = fit(&d.title, ct.set.size, cw - side - pad);
        if !name.is_empty() && inside(y, ct.set.size) {
            let (x, a) = anchored(align, ox + side, ox + cw - pad);
            let size = ct.set.size;
            more.push(out.prims.len());
            out.prims.push(dressed(
                text_w(
                    x,
                    y + if banded { (title_h - 2.0) / 2.0 } else { size / 2.0 },
                    name,
                    size,
                    &title_ink,
                    a,
                    0.0,
                    600,
                ),
                &ct,
            ));
        }
        y += title_h;
        if banded {
            y += ((oy + ch - y - (block - title_h)) / 2.0).max(0.0);
        }
        for (f, (j, s)) in d.fields.iter().zip(&d.texts).enumerate() {
            let x0 = ox + side + (f % per) as f64 * (fw + GAP);
            let y0 = y + (f / per) as f64 * (one + GAP);
            let (x, a) = anchored(align, x0, x0 + fw);
            let v = if values {
                fit(s, vs, fw / wv)
            } else {
                String::new()
            };
            let l = match names.get(*j) {
                Some(name) if labels => fit(name, ls, fw / wn),
                _ => String::new(),
            };
            let yv = y0 + if above && labels { ls + 4.0 } else { 0.0 };
            let yl = y0 + if above || !values { 0.0 } else { vs + 4.0 };
            if !v.is_empty() && inside(yv, vs) {
                more.push(out.prims.len());
                let p = dressed(text_w(x, yv + vs / 2.0, v, vs, &k.label, a, 0.0, 700), &tl);
                out.prims.push(super::ranking::valued(input, o, d.row, p));
            }
            if !l.is_empty() && inside(yl, ls) {
                more.push(out.prims.len());
                out.prims
                    .push(dressed(text(x, yl + ls / 2.0, l, ls, &k.text, a), &lt));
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
            step: (ch + gap) / c as f64,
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

/// The band behind a card's name (`role: band`).
fn carded_band(x: f64, y: f64, w: f64, h: f64, fill: &str) -> Prim {
    let mut p = super::rect(x, y, w, h, fill, 1.0);
    if let Prim::Rect { deco, .. } = &mut p {
        deco.role = "band";
    }
    p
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
            // a ranking's row: its rank and the one before
            if let Some(rank) = h.get("rank").and_then(Value::as_str) {
                tip.push((crate::own_hits::word(ctx, "Rank"), rank.to_string()));
                if let Some(was) = h.get("was").and_then(Value::as_u64) {
                    tip.push((crate::own_hits::word(ctx, "Previous rank"), was.to_string()));
                }
            }
            let one = at(h, "field");
            for (j, c) in values.iter().enumerate() {
                if one.is_none_or(|f| f == j) {
                    tip.extend(tip_line(ds, Some(*c), row, ctx));
                }
            }
            tip.extend(tip_line(ds, role_col(ds, "previous"), row, ctx));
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
