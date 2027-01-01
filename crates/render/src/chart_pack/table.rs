//! What the layouts of the table pack (docs/formats/table-pack.md: the card, the list slicer and
//! the matrix) share: their scroll bars, the text settings kept in flat options and the turn of
//! a bar from right to left. The Rust twin of `crates/engine/src/table_pack/parts.ts`.
//!
//! Role: render visual

use serde_json::{Value, json};

use super::waterfall::{fmt_num, format_at};
use super::{Out, PAD, cell_label, fit, lang_of, opt_bool, rect};
use crate::canvas::Canvas;
use crate::data::{Ctx, Dataset};
use crate::hits::ScrollView;
use crate::look::{Look, text_w, width_units};
use crate::spec::{Prim, TextOpts, dressed, local_num, r2};
use crate::visual_words::word;

/// The width a scroll bar takes.
pub(crate) const BAR: f64 = 10.0;
/// Most characters read of a cell's or a name's text.
pub(crate) const MAX_CHARS: usize = 400;
/// Numbers of this size and beyond take no format string: they are written `1.00E+300`.
const MAX_FORMATTED: f64 = 1e15;

/// A scroll bar of a layout: `count` items of which `shown` fit whole, from item `first`.
#[derive(Debug, Clone, PartialEq)]
pub struct Scroll {
    /// What the items are: `cards`, `items`, `rows`, `columns`, `categories` or `multiples`, or `tree`: steps of an organization chart.
    pub unit: &'static str,
    /// It runs sideways.
    pub across: bool,
    pub first: usize,
    pub shown: usize,
    pub count: usize,
    /// The items one step scrolls (a row of cards).
    pub per: usize,
    /// An item's length along the bar.
    pub step: f64,
    /// Where the wheel scrolls, and the bar's strip (x, y, w, h).
    pub area: [f64; 4],
    pub bar: [f64; 4],
    /// The thumb's start and length along the strip.
    pub thumb: [f64; 2],
    /// The first item in view before the reader scrolled (0 but for a tree).
    pub start: usize,
    /// A sideways bar whose first item is at the right.
    pub reversed: bool,
}

impl Scroll {
    /// The golden tests' form (the TypeScript writes the same object).
    pub fn json(&self) -> Value {
        let mut o = json!({
            "unit": self.unit, "across": self.across, "first": self.first, "shown": self.shown,
            "count": self.count, "per": self.per, "step": self.step, "area": self.area,
            "bar": self.bar, "thumb": self.thumb,
        });
        if self.start > 0 {
            o["start"] = json!(self.start);
        }
        o
    }

    /// The bar `by` pixels further right.
    pub(crate) fn shift_x(&mut self, by: f64) {
        self.area[0] = r2(self.area[0] + by);
        self.bar[0] = r2(self.bar[0] + by);
    }

    /// The bar `by` pixels lower.
    pub(crate) fn shift_y(&mut self, by: f64) {
        self.area[1] = r2(self.area[1] + by);
        self.bar[1] = r2(self.bar[1] + by);
    }

    /// The bar on the other side of a visual `w` pixels wide.
    pub(crate) fn mirror(&mut self, w: f64) {
        let flip = |b: &mut [f64; 4]| b[0] = r2(w - b[0] - b[2]);
        flip(&mut self.area);
        flip(&mut self.bar);
        if self.across {
            self.thumb[0] = r2(self.bar[2] - self.thumb[0] - self.thumb[1]);
            self.reversed = true;
        }
    }
}

/// An option number as a whole count from 0 to `max` (`def` when it is not one).
pub(crate) fn whole(v: Option<&Value>, max: usize, def: usize) -> usize {
    match v.and_then(Value::as_f64).filter(|x| x.is_finite()) {
        Some(x) => (x.clamp(0.0, max as f64).floor() as usize).min(max),
        None => def,
    }
}

/// Draws a scroll bar's thumb and records the bar.
pub(crate) fn scroll_bar(out: &mut Out, k: &Look, s: Scroll) {
    let (p, s) = thumb(k, s);
    out.prims.push(p);
    out.scroll.push(s);
}

/// The thumb of scroll bar `s` as drawn, and the bar with its thumb's place.
pub(crate) fn thumb(k: &Look, mut s: Scroll) -> (Prim, Scroll) {
    let [x, y, w, h] = s.bar;
    let track = if s.across { w } else { h };
    let len = (s.shown as f64 / s.count.max(1) as f64 * track)
        .max(track.min(20.0))
        .min(track);
    let beyond = s.count.saturating_sub(s.shown).max(1) as f64;
    let at = ((track - len) * (s.first as f64 / beyond))
        .max(0.0)
        .min(track - len);
    let mut p = if s.across {
        rect(x + at, y + 3.0, len, 5.0, &k.text, 1.0)
    } else {
        rect(x + 3.0, y + at, 5.0, len, &k.text, 1.0)
    };
    if let Prim::Rect { deco, .. } = &mut p {
        deco.rx = 2.5;
    }
    s.step = r2(s.step);
    s.area = s.area.map(r2);
    s.bar = s.bar.map(r2);
    s.thumb = [r2(at), r2(len)];
    (p, s)
}

/// Records the layout's scroll bars for the app, which lays its own over them
/// (`crates/ui/src/visual_scroll.rs`): `all` items of the visual's whole result, down.
pub(crate) fn scroll_regions(cv: &mut Canvas, ctx: &Ctx<'_>, scroll: &[Scroll], all: usize) {
    for s in scroll {
        let f = |b: [f64; 4]| (b[0] as f32, b[1] as f32, b[2] as f32, b[3] as f32);
        let bar = f(s.bar);
        let v = ScrollView {
            unit: s.unit,
            across: s.across,
            // (the one bar of a visual's categories keeps its place under the visual's name)
            second: s.across && s.unit != "categories",
            first: s.first,
            shown: s.shown,
            count: s.count,
            all: if s.across { s.count } else { all.max(s.count) },
            step: s.step as f32,
            per: s.per,
            bar,
            thumb: (s.thumb[0] as f32, s.thumb[1] as f32),
            track: (0.0, if s.across { bar.2 } else { bar.3 }),
        };
        crate::hits::pack_view(cv, ctx, f(s.area), v, s.start, s.reversed);
    }
}

/// A text's settings in the flat options `<prefix>Family`, `<prefix>Size`, `<prefix>Color`,
/// `<prefix>Bold`, `<prefix>Italic` and `<prefix>Underline`, `size` and `ink` by default.
pub(crate) fn opts_of(o: &Value, prefix: &str, size: f64, ink: &str) -> TextOpts {
    let at = |k: &str| o.get(format!("{prefix}{k}")).cloned().unwrap_or(Value::Null);
    let t = json!({"t": {"family": at("Family"), "size": at("Size"), "color": at("Color"),
                          "bold": at("Bold"), "italic": at("Italic"), "underline": at("Underline")}});
    crate::spec::text_opts(&t, "t", size, ink)
}

/// The first `max` characters of a text, on one line.
pub(crate) fn line_of(s: &str, max: usize) -> String {
    let mut out = String::new();
    let mut control = false;
    for c in s.chars().take(max) {
        if c.is_control() {
            if !control {
                out.push(' ');
            }
            control = true;
        } else {
            out.push(c);
            control = false;
        }
    }
    out
}

/// The input's names (of the fields of its last role), at most `max`.
pub(crate) fn names_in(input: &Value, max: usize) -> Vec<String> {
    input
        .get("names")
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .take(max)
                .map(|n| line_of(n.as_str().unwrap_or(""), 80))
                .collect()
        })
        .unwrap_or_default()
}

/// Cell `v` of the input's column `c` as text: `(Blank)` without a value, a number with its
/// format, or with the units and decimals of `t`; a name (no `t`) that is a whole number without a
/// format has no separators (a year).
pub(crate) fn value_text(input: &Value, c: usize, v: Option<&Value>, t: Option<&TextOpts>) -> String {
    value_text_as(input, c, None, v, t)
}

/// [`value_text`] with the cell's own format string `own` in the place of its column's.
pub(crate) fn value_text_as(
    input: &Value,
    c: usize,
    own: Option<&str>,
    v: Option<&Value>,
    t: Option<&TextOpts>,
) -> String {
    let lang = lang_of(input);
    if let Some(n) = super::cell_num(v) {
        let f = own.map_or_else(|| format_at(input, c), str::to_string);
        // the whole numbers a double holds exactly
        if t.is_none() && f.trim().is_empty() && n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0 {
            return (n as i64).to_string();
        }
        let s = if n.abs() >= MAX_FORMATTED {
            local_num(&format!("{n:.2e}").replace('e', "E+"), lang)
        } else {
            fmt_num(n, &f, lang)
        };
        return match t {
            Some(t) => super::unit_of(input, &f, lang).label(t, n, n.abs(), lang, s),
            None => s,
        };
    }
    let s = match v {
        Some(Value::String(s)) if s.len() > MAX_CHARS => line_of(s, MAX_CHARS),
        _ => line_of(&cell_label(input, c, v), MAX_CHARS),
    };
    if s.is_empty() {
        word(lang, "(Blank)").to_string()
    } else {
        s
    }
}

/// Where a text of alignment `align` (start, center, end) is anchored between `x0` and `x1`, and
/// its anchor.
pub(crate) fn anchored(align: &str, x0: f64, x1: f64) -> (f64, &'static str) {
    match align {
        "start" => (x0, "start"),
        "end" => (x1, "end"),
        _ => ((x0 + x1) / 2.0, "middle"),
    }
}

/// Draws the title the options give (`headingShow`, `headingText` and its font) at the top; the
/// height it takes (0 without one).
pub(crate) fn heading(out: &mut Out, k: &Look, o: &Value, align: &str, w: f64) -> f64 {
    let t = opts_of(o, "heading", k.name + 2.0, &k.label);
    let size = t.set.size;
    let s = match o.get("headingText").and_then(Value::as_str) {
        Some(s) if opt_bool(o, "headingShow", true) => fit(&line_of(s, 200), size, w - 2.0 * PAD),
        _ => String::new(),
    };
    if s.is_empty() {
        return 0.0;
    }
    let (x, a) = anchored(align, PAD, w - PAD);
    out.prims.push(dressed(
        text_w(x, PAD + size / 2.0, s, size, &k.label, a, 0.0, 600),
        &t,
    ));
    PAD + size + 4.0
}

/// A place that takes the pointer and is never seen (`role: hit`).
pub(crate) fn zone(x: f64, y: f64, w: f64, h: f64) -> Prim {
    let mut p = rect(x, y, w, h, "#FFFFFF", 0.0);
    if let Prim::Rect { deco, .. } = &mut p {
        deco.role = "hit";
    }
    p
}

/// A surface a data point stands on, not seen itself (`role: card`).
pub(crate) fn clear(k: &Look, x: f64, y: f64, w: f64, h: f64) -> Prim {
    carded(rect(x, y, w, h, &k.surface, 0.0))
}

/// `p` as a surface: high contrast draws it as an outline.
pub(crate) fn carded(mut p: Prim) -> Prim {
    if let Prim::Rect { deco, .. } = &mut p {
        deco.role = "card";
    }
    p
}

/// The widest of the texts in average letters (at least 1).
pub(crate) fn widest<'a>(l: impl Iterator<Item = &'a String>) -> usize {
    l.map(|s| width_units(s)).max().unwrap_or(1).max(1)
}

/// The columns of role `role` in the data, at most `max`.
pub(crate) fn role_cols(ds: &Dataset, role: &str, max: usize) -> Vec<usize> {
    ds.cols
        .iter()
        .enumerate()
        .filter(|(_, c)| c.role.eq_ignore_ascii_case(role))
        .map(|(i, _)| i)
        .take(max)
        .collect()
}
