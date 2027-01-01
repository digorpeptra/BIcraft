//! What an ordinary visual without anything to draw says: that it has no value, none above zero where
//! only those are drawn, no item, no room, or not the fields it needs, in its middle
//! (docs/dev/render.md, "A visual with nothing to draw"). BIcraft's own visuals say it from their layouts
//! (`cuts.rs`), in the
//! same words; the HTML viewer's page as here (`page.html`, `whyNothing`).
//! Role: format visual warning

use crate::canvas::{Anchor, Base, Canvas, Text};
use crate::charts::{self, Bx};
use crate::data::{Ctx, Dataset, Rc, fin, is_num_col};
use crate::fonts::Font;

/// Why nothing is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Why {
    /// No row, or no value in those there are.
    Values,
    /// No value above zero, in a visual that draws shares.
    Above,
    /// A slicer without an item.
    Items,
    Room,
    /// A field the visual needs is not there.
    Fields,
}

impl Why {
    /// Of a chart without a category or without one of its `series`.
    pub(crate) fn of(series: usize) -> Why {
        if series == 0 { Why::Fields } else { Why::Values }
    }

    fn words(self, ctx: &Ctx<'_>) -> String {
        match self {
            Why::Values => ctx.t("no_values", "No values to draw."),
            Why::Above => ctx.t("no_values_above_zero", "No value above zero to draw."),
            Why::Items => ctx.t("no_items", "No item"),
            Why::Room => ctx.t("no_room", "Not enough room to draw."),
            Why::Fields => ctx.t("empty_visual", "Add fields to show data in this visual"),
        }
    }
}

/// The icon of a chart.
fn icon(k: &str) -> Option<&'static [&'static str]> {
    Some(match k {
        "col" | "colS" | "colP" | "bar" | "barS" | "barP" | "ribbon" | "waterfall" | "funnel" => {
            charts::ICON_BAR
        }
        "line" | "area" | "areaS" | "areaP" | "combo" | "comboS" => charts::ICON_LINE,
        "pie" | "donut" => charts::ICON_PIE,
        "scatter" => charts::ICON_SCATTER,
        "treemap" => charts::ICON_TABLE,
        "gauge" => charts::ICON_GAUGE,
        "kpi" => charts::ICON_KPI,
        _ if crate::maps::MAP_KINDS.contains(&k) => crate::maps::ICON_MAP,
        _ => return None,
    })
}

/// The charts whose axes would stand around nothing.
fn charted(k: &str) -> bool {
    icon(k).is_some() && !matches!(k, "gauge" | "kpi") && !crate::maps::MAP_KINDS.contains(&k)
}

/// Why visual `k` has nothing to draw of `ds`; `None` when it has something, or says so itself (a
/// card's "(Blank)"). `lists`: the items of a slicer are drawn as a list, not as a box or a range.
pub(crate) fn why(k: &str, ds: &Dataset, lists: bool) -> Option<Why> {
    // (a heat map is made of cells; its rows, if any, are of the points far from the others)
    if ds.crowd.as_ref().is_some_and(|c| c.heat.is_some()) {
        return None;
    }
    if ds.rows.is_empty() {
        return match k {
            "card" | "cardNew" | "gauge" | "kpi" | "decomp" => None,
            _ if k.starts_with("slicer") => lists.then_some(Why::Items),
            _ => Some(Why::Values),
        };
    }
    if !charted(k) {
        return None;
    }
    let values = |c: usize| ds.rows.iter().filter_map(move |r| r.get(c).and_then(fin));
    let of = |rcs: &[Rc]| -> Vec<usize> {
        (0..ds.cols.len())
            .filter(|c| ds.cols.get(*c).is_some_and(|x| rcs.contains(&x.rc)))
            .collect()
    };
    let axes = of(&[Rc::Cat, Rc::Col, Rc::Leg, Rc::Tip]);
    let numbers: Vec<usize> = (0..ds.cols.len())
        .filter(|c| !axes.contains(c))
        .filter(|c| ds.cols.get(*c).is_some_and(|x| is_num_col(x, &ds.rows, *c)))
        .collect();
    if numbers.is_empty() {
        return None;
    }
    let any = |f: &dyn Fn(f64) -> bool| numbers.iter().any(|c| values(*c).any(f));
    if !any(&|_| true) {
        return Some(Why::Values);
    }
    match k {
        "pie" | "donut" | "treemap" => (!any(&|x| x > 0.0)).then_some(Why::Above),
        // (a segment or a ribbon without height, a share of a total of zero)
        "colS" | "barS" | "colP" | "barP" | "areaP" | "ribbon" => (!any(&|x| x != 0.0)).then_some(Why::Above),
        _ => None,
    }
}

/// Whether what `why` says stands in place of the drawing (a chart), not under its headers or over
/// its map.
pub(crate) fn instead(k: &str) -> bool {
    charted(k) || k == "multiRow"
}

/// Draws the icon of visual `k`, when it has one, over the words, in the middle of `b`.
pub(crate) fn draw(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, k: &str, why: Why) {
    let f = Font::new(&ctx.font, 12.0);
    let words = lines(ctx, &f, &why.words(ctx), b.w - 8.0);
    let tall = words.len() as f32 * LINE;
    if let Some(icon) = icon(k) {
        let above = b.h - tall - 4.0;
        if above >= 20.0 {
            // the icon and the words as one block, the icon as large as in a visual without a field
            let m = above.min(b.h.min(b.w) * 0.42);
            let top = (b.h - m - 4.0 - tall) / 2.0;
            if let Some(mut c) = cv.layer(0.0, top, b.w, m) {
                charts::icon_in(&mut c, ctx, Bx { w: b.w, h: m }, icon, m);
                cv.draw(&c, 0.0, top, 1.0);
            }
            return say(cv, ctx, b.w, (top + m + 4.0, tall), &words, &f, false);
        }
    }
    say(cv, ctx, b.w, (0.0, b.h), &words, &f, false);
}

/// The words over a drawing without data (a map of the world), on the page's colour.
pub(crate) fn over(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, why: Why) {
    let f = Font::new(&ctx.font, 12.0);
    let words = lines(ctx, &f, &why.words(ctx), b.w - 16.0);
    say(cv, ctx, b.w, (0.0, b.h), &words, &f, true);
}

/// The words under a grid's headers, `top` high.
pub(crate) fn under(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, top: f32, why: Why) {
    let f = Font::new(&ctx.font, 12.0);
    let words = lines(ctx, &f, &why.words(ctx), b.w - 8.0);
    say(cv, ctx, b.w, (top, b.h - top), &words, &f, false);
}

const LINE: f32 = 16.0;

/// `words` on lines `w` wide, a language that writes no space broken between its letters.
pub(crate) fn lines(ctx: &Ctx<'_>, f: &Font, words: &str, w: f32) -> Vec<String> {
    let unspaced = |c: char| ('\u{3000}'..='\u{9fff}').contains(&c) || ('\u{ff00}'..='\u{ffef}').contains(&c);
    if !words.chars().any(unspaced) || ctx.fonts.measure(f, words) <= w {
        return crate::keyinf::wrap(ctx, f, words, w.max(10.0));
    }
    // a name or a number in other letters stays whole, and a line starts with no closing mark
    let mut parts: Vec<String> = Vec::new();
    let mut before = ' ';
    for c in words.chars().take(400) {
        let breaks = before == ' ' || unspaced(before) || unspaced(c);
        match parts.last_mut() {
            Some(p) if !breaks || c == ' ' || CLOSING.contains(c) => p.push(c),
            _ => parts.push(c.to_string()),
        }
        before = c;
    }
    let mut out = vec![String::new()];
    for part in parts {
        let wide = out
            .last()
            .is_some_and(|l| !l.is_empty() && ctx.fonts.measure(f, format!("{l}{part}").trim_end()) > w);
        if wide {
            out.push(String::new());
        }
        if let Some(l) = out.last_mut() {
            l.push_str(&part);
        }
    }
    out.iter().map(|l| l.trim_end().to_string()).collect()
}

/// The marks that close: none starts a line.
const CLOSING: &str = "。、，：；！？）」』】”";

/// Draws `words` in the middle of the strip `(top, high)` of a body `w` wide, over a chip of the
/// page's colour when `chip`; those without room are cut on the last line that has some.
fn say(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    w: f32,
    (top, high): (f32, f32),
    words: &[String],
    f: &Font,
    chip: bool,
) {
    let room = (high / LINE).floor().max(1.0) as usize;
    let mut shown: Vec<String> = words.iter().take(room).cloned().collect();
    if words.len() > room
        && let Some(last) = shown.last_mut()
    {
        let rest = words.get(room - 1..).unwrap_or_default().join(" ");
        *last = ctx.fonts.fit(f, &rest, w - 8.0);
    }
    let tall = shown.len() as f32 * LINE;
    let y = top + (high - tall) / 2.0;
    if chip {
        let wide = shown.iter().map(|l| ctx.fonts.measure(f, l)).fold(0.0, f32::max) + 12.0;
        cv.round_rect(
            (w - wide) / 2.0,
            y - 3.0,
            wide,
            tall + 6.0,
            4.0,
            Some((ctx.bg, 0.92)),
            None,
        );
    }
    for (i, l) in shown.iter().enumerate() {
        cv.text(
            ctx.fonts,
            &Text::new(l, f.clone(), ctx.fg)
                .anchor(Anchor::Middle)
                .base(Base::Central),
            w / 2.0,
            y + (i as f32 + 0.5) * LINE,
        );
    }
}
