//! `report.contrast` and the `contrast` rule of `project.test`: the colours a report's pages and
//! its theme put on one another, with the WCAG 2.1 contrast ratio of each pair.
//!
//! Role: validate visual colour
//!
//! A page is judged as the renderer draws it, so a colour counts wherever it comes from (the
//! visual, the theme, a default): each text run against the colour that fills most of its box; the
//! data colours a chart shows and a shape's fill or outline against what surrounds them. A theme is
//! judged alone: its text colours, data colours and sentiment colours against its background.
//!
//! The minimums start at WCAG 2.1's: 4.5:1 for text and 3:1 for large text (18 pt, or 14 pt in
//! bold), criterion 1.4.3; 3:1 for graphics, criterion 1.4.11.

use std::collections::HashMap;
use std::sync::Arc;

use bicraft_render::hits::{Hit, HitShape};
use bicraft_render::{FontBook, PageImage, RenderOptions, TextRun, VisualNote};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool};
use crate::snapshot::SnapshotLimits;
use crate::theme::Theme;

/// Time the data evaluation may take for one check (`report.render`'s budget).
const DATA_BUDGET_MS: u64 = 60_000;
/// Pixels looked at in one box: larger boxes are sampled on a coarser grid.
const MAX_SAMPLES: usize = 40_000;
/// Text runs judged on one page.
const MAX_RUNS: usize = 20_000;
/// Text boxes of one visual left out of its marks.
const MAX_TEXT_AREAS: usize = 2_000;
/// Pairs kept for one check.
const MAX_PAIRS: usize = 5_000;
/// Data points looked at in one visual.
const MAX_MARKS: usize = 500;
/// Samples of a colour under which it is not a mark of its own: the blended edge of another.
const MIN_SAMPLES: usize = 12;
/// Report pixels of the band around a shape that shows what it lies on.
const RING: f64 = 3.0;
/// Large text in report pixels (96 a inch): 18 pt, and 14 pt in bold.
const LARGE_PX: f64 = 24.0;
const LARGE_BOLD_PX: f64 = 14.0 * 96.0 / 72.0;
const PX_PER_PT: f64 = 96.0 / 72.0;
/// Longest text quoted in a pair.
const MAX_TEXT: usize = 60;

/// The least ratio of each kind of pair.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Limits {
    pub text: f64,
    pub large_text: f64,
    pub shapes: f64,
    pub series: f64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            text: 4.5,
            large_text: 3.0,
            shapes: 3.0,
            series: 3.0,
        }
    }
}

impl Limits {
    fn json(&self) -> Value {
        json!({"text": self.text, "large_text": self.large_text, "shapes": self.shapes,
               "series": self.series})
    }
}

type Color = [u8; 3];

fn hex(c: Color) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa` (alpha dropped).
fn parse(c: &str) -> Option<Color> {
    let t = c.trim().strip_prefix('#')?;
    if !t.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let full: String = match t.len() {
        3 | 4 => t.chars().take(3).flat_map(|c| [c, c]).collect(),
        6 | 8 => t.chars().take(6).collect(),
        _ => return None,
    };
    let [_, r, g, b] = u32::from_str_radix(&full, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}

fn ratio(a: Color, b: Color) -> f64 {
    bicraft_render::look::contrast(&hex(a), &hex(b))
}

/// `over` at `alpha` on `under`.
fn blend(over: Color, under: Color, alpha: f64) -> Color {
    let ch =
        |a: u8, b: u8| (f64::from(b) + (f64::from(a) - f64::from(b)) * alpha.clamp(0.0, 1.0)).round() as u8;
    [
        ch(over[0], under[0]),
        ch(over[1], under[1]),
        ch(over[2], under[2]),
    ]
}

/// A colour on its background.
#[derive(Debug, Clone)]
pub(crate) struct Pair {
    /// `text`, `large_text`, `shapes` or `series`: the limit it is held to.
    pub check: &'static str,
    /// What it is: `title`, `label`, `table`, `card`, `button`, `slicer`, `text box`, `shape`,
    /// `series`, `mark` (the faintest point drawn in no data colour as it is, `count` of them under the limit); for a theme, the property (`textClasses.title`).
    pub part: String,
    /// The page's name and display name; `None` for a theme.
    pub page: Option<(String, String)>,
    /// The visual's name and type.
    pub visual: Option<(String, String)>,
    /// The first text drawn so.
    pub text: Option<String>,
    pub color: Color,
    pub background: Color,
    pub ratio: f64,
    pub min: f64,
    /// Texts drawn so in the visual.
    pub count: usize,
}

impl Pair {
    pub(crate) fn passes(&self) -> bool {
        self.ratio >= self.min
    }

    /// The ratio to two decimals, cut and not rounded: 4.499 is not 4.5.
    fn shown(&self) -> f64 {
        (self.ratio * 100.0).floor() / 100.0
    }

    pub(crate) fn json(&self) -> Value {
        let mut o = json!({
            "check": self.check,
            "part": self.part,
            "color": hex(self.color),
            "background": hex(self.background),
            "ratio": self.shown(),
            "min": self.min,
            "passes": self.passes(),
        });
        if let Some((name, display)) = &self.page {
            o["page"] = json!(display);
            o["page_name"] = json!(name);
        }
        if let Some((name, kind)) = &self.visual {
            o["visual"] = json!(name);
            o["visual_type"] = json!(kind);
        }
        if let Some(t) = &self.text {
            o["text"] = json!(t);
        }
        if self.text.is_some() || self.part == "mark" {
            o["count"] = json!(self.count);
        }
        o
    }

    /// The pair in a sentence, for a test's finding.
    pub(crate) fn message(&self) -> String {
        let place = match (&self.page, &self.visual) {
            (Some((_, page)), Some((visual, kind))) => {
                format!("page '{page}', {kind} {visual}: {}", self.part)
            }
            (Some((_, page)), None) => format!("page '{page}': {}", self.part),
            _ => format!("theme: {}", self.part),
        };
        let text = self
            .text
            .as_ref()
            .map(|t| format!(" \"{t}\""))
            .unwrap_or_default();
        format!(
            "{place}{text} {} on {} is {:.2}:1 (at least {}:1)",
            hex(self.color),
            hex(self.background),
            self.shown(),
            self.min
        )
    }
}

/// What a check found.
#[derive(Debug, Default)]
pub(crate) struct Found {
    pub pairs: Vec<Pair>,
    /// Pairs judged, those past [`MAX_PAIRS`] included.
    pub checked: usize,
    /// Pairs under their minimum, those past [`MAX_PAIRS`] included.
    pub failures: usize,
    /// Pairs past [`MAX_PAIRS`].
    pub omitted: usize,
    /// What was not judged, in words.
    pub notes: Vec<String>,
}

impl Found {
    /// The result of a check, every pair listed.
    pub(crate) fn json(&self, limits: &Limits) -> Value {
        json!({
            "passed": self.failures == 0,
            "failures": self.failures,
            "checked": self.checked,
            "omitted": self.omitted,
            "limits": limits.json(),
            "pairs": self.pairs.iter().map(Pair::json).collect::<Vec<_>>(),
            "notes": self.notes,
        })
    }

    fn push(&mut self, p: Pair) {
        self.checked = self.checked.saturating_add(1);
        if !p.passes() {
            self.failures = self.failures.saturating_add(1);
        }
        if self.pairs.len() < MAX_PAIRS {
            self.pairs.push(p);
        } else {
            self.omitted = self.omitted.saturating_add(1);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// A theme
// ---------------------------------------------------------------------------------------------

/// The pairs of a theme: its texts and its marks on its background.
pub(crate) fn theme_pairs(t: &Theme, limits: &Limits, out: &mut Found) {
    let Some(background) = parse(&t.background) else {
        out.notes.push(format!(
            "the theme's background `{}` is not a hexadecimal colour: the theme is not judged",
            t.background
        ));
        return;
    };
    let mut add = |check, part: String, color: &str, background, min| match parse(color) {
        Some(color) => out.push(Pair {
            check,
            part,
            page: None,
            visual: None,
            text: None,
            color,
            background,
            ratio: ratio(color, background),
            min,
            count: 1,
        }),
        None => out.notes.push(format!(
            "the theme's {part} `{color}` is not a hexadecimal colour: not judged"
        )),
    };
    for text in t.texts() {
        let large = text.size.is_some_and(|pt| is_large(pt * PX_PER_PT, text.bold));
        let (check, min) = text_limit(large, limits);
        add(check, text.part, &text.color, background, min);
    }
    for (part, color) in t.marks() {
        add("series", part, &color, background, limits.series);
    }
    // (a style says no size for most of its texts: held to the limit of small ones)
    for (part, color, behind) in t.styled_texts() {
        let Some(behind) = parse(&behind) else { continue };
        add("text", part, &color, behind, limits.text);
    }
}

fn is_large(px: f64, bold: bool) -> bool {
    // a hundredth of a pixel for sizes rounded on their way from points
    px + 0.01 >= if bold { LARGE_BOLD_PX } else { LARGE_PX }
}

fn text_limit(large: bool, limits: &Limits) -> (&'static str, f64) {
    if large {
        ("large_text", limits.large_text)
    } else {
        ("text", limits.text)
    }
}

// ---------------------------------------------------------------------------------------------
// A page's drawing
// ---------------------------------------------------------------------------------------------

/// A box in report pixels.
#[derive(Debug, Clone, Copy)]
struct Area {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

impl Area {
    fn of(v: &Value) -> Area {
        let n = |k: &str| {
            v.get(k)
                .and_then(Value::as_f64)
                .filter(|x| x.is_finite())
                .unwrap_or(0.0)
        };
        Area {
            x: n("x"),
            y: n("y"),
            w: n("width"),
            h: n("height"),
        }
    }

    fn of_run(t: &TextRun) -> Area {
        Area {
            x: f64::from(t.x),
            y: f64::from(t.y),
            w: f64::from(t.w),
            h: f64::from(t.h),
        }
    }

    fn grown(self, by: f64) -> Area {
        Area {
            x: self.x - by,
            y: self.y - by,
            w: self.w + 2.0 * by,
            h: self.h + 2.0 * by,
        }
    }

    fn holds(&self, x: f64, y: f64) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
}

/// The colours of a box: how many samples show each.
type Tally = HashMap<Color, usize>;

/// The colour most samples show; the darkest of equals, so that two runs agree.
fn most(t: &Tally) -> Option<Color> {
    t.iter()
        .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
        .map(|(c, _)| *c)
}

/// A drawn page's pixels (the page is opaque: premultiplied is plain).
struct Pixels<'a> {
    rgba: &'a [u8],
    w: usize,
    h: usize,
    scale: f64,
}

impl Pixels<'_> {
    fn of(img: &PageImage) -> Pixels<'_> {
        Pixels {
            rgba: &img.rgba,
            w: usize::try_from(img.width).unwrap_or(0),
            h: usize::try_from(img.height).unwrap_or(0),
            scale: f64::from(img.scale).max(0.01),
        }
    }

    /// The colours in `area`, but where `skip` (report pixels) says so.
    fn tally(&self, area: Area, skip: impl Fn(f64, f64) -> bool) -> Tally {
        let edge = |v: f64, most: usize| (v * self.scale).round().clamp(0.0, most as f64) as usize;
        let (x0, x1) = (edge(area.x, self.w), edge(area.x + area.w, self.w));
        let (y0, y1) = (edge(area.y, self.h), edge(area.y + area.h, self.h));
        let pixels = x1.saturating_sub(x0).saturating_mul(y1.saturating_sub(y0));
        let mut step = 1usize;
        while pixels / step.saturating_mul(step).max(1) > MAX_SAMPLES {
            step = step.saturating_add(1);
        }
        let mut out = Tally::new();
        for y in (y0..y1).step_by(step) {
            for x in (x0..x1).step_by(step) {
                if skip((x as f64 + 0.5) / self.scale, (y as f64 + 0.5) / self.scale) {
                    continue;
                }
                let at = y.saturating_mul(self.w).saturating_add(x).saturating_mul(4);
                if let Some([r, g, b]) = self.rgba.get(at..at.saturating_add(3)) {
                    *out.entry([*r, *g, *b]).or_default() += 1;
                }
            }
        }
        out
    }
}

/// What the text of a visual of type `kind` is.
fn text_part(kind: &str) -> &'static str {
    match kind.to_ascii_lowercase().as_str() {
        "tableex" | "pivottable" => "table",
        "slicer" | "listslicer" | "advancedslicervisual" | "textslicer" => "slicer",
        "actionbutton" | "pagenavigator" | "bookmarknavigator" => "button",
        "textbox" => "text box",
        "shape" | "basicshape" => "shape text",
        "card" | "cardvisual" | "multirowcard" | "kpi" => "card",
        _ => "label",
    }
}

/// Whether a visual of type `kind` draws series or categories in the data colours.
fn draws_series(kind: &str) -> bool {
    text_part(kind) == "label" && !kind.eq_ignore_ascii_case("image")
}

fn is_shape(kind: &str) -> bool {
    text_part(kind) == "shape text"
}

/// Whether `drawn` is a piece of `title`: the whole, a line of it, or its start cut with an ellipsis.
fn is_title(drawn: &str, title: &str) -> bool {
    let piece = drawn.trim_end_matches('…').trim();
    !piece.is_empty() && title.contains(piece)
}

/// Whether some of `tally`'s samples blend `ink` into `background`, as the edges of letters do.
fn shows_ink(tally: &Tally, ink: Color, background: Color) -> bool {
    tally.keys().any(|c| {
        (3..=10).any(|tenth| {
            let blended = blend(ink, background, f64::from(tenth) / 10.0);
            blended.iter().zip(c).all(|(a, b)| a.abs_diff(*b) <= 4)
        })
    })
}

/// The grey the renderer writes a scatter chart's axes and a funnel's stages in whatever the
/// report says (gap G146): no colour of the report's to judge.
const RENDERER_GREY: Color = [0x77, 0x77, 0x77];

fn renderers_own(kind: &str, color: Color) -> bool {
    color == RENDERER_GREY
        && (kind.eq_ignore_ascii_case("scatterChart") || kind.eq_ignore_ascii_case("funnel"))
}

/// Whether a region of the page is that of a data point: it has a tooltip, and is no cell, item of a list or line.
fn is_mark(h: &Hit) -> bool {
    !h.tip.is_empty()
        && h.cell.is_none()
        && h.item.is_none()
        && h.check.is_none()
        && h.stop.is_none()
        && !matches!(h.shape, HitShape::Band { .. })
}

/// One drawn page and what the snapshot says of it.
struct Drawn<'a> {
    page: (String, String),
    pixels: Pixels<'a>,
    texts: &'a [TextRun],
    /// The regions of the data points drawn.
    marks: Vec<&'a Hit>,
    /// The visuals drawn, back to front, each with its snapshot.
    visuals: Vec<(&'a VisualNote, &'a Value, Area)>,
}

impl Drawn<'_> {
    fn pair(
        &self,
        note: &VisualNote,
        check: &'static str,
        part: &str,
        color: Color,
        background: Color,
        min: f64,
    ) -> Pair {
        Pair {
            check,
            part: part.to_string(),
            page: Some(self.page.clone()),
            visual: Some((note.name.clone(), note.visual_type.clone())),
            text: None,
            color,
            background,
            ratio: ratio(color, background),
            min,
            count: 1,
        }
    }

    /// The texts of a visual, one pair for each way they are drawn. Returns how many are in the
    /// renderer's own grey, not judged.
    fn texts(
        &self,
        index: usize,
        note: &VisualNote,
        visual: &Value,
        limits: &Limits,
        out: &mut Found,
    ) -> usize {
        let above: Vec<Area> = self
            .visuals
            .iter()
            .skip(index.saturating_add(1))
            .map(|v| v.2)
            .collect();
        let text = |k: &str| visual.get(k).and_then(Value::as_str).unwrap_or_default();
        let title = [text("title"), text("auto_title")]
            .into_iter()
            .find(|t| !t.is_empty())
            .unwrap_or_default();
        let mut seen: Vec<Pair> = Vec::new();
        let mut places: HashMap<(Color, Color, bool, &str), usize> = HashMap::new();
        let mut own = 0usize;
        // the title is drawn first
        let mut in_title = true;
        for t in self.texts.get(note.texts.clone()).unwrap_or_default() {
            // a legend's mark is no text
            if t.alpha <= 0.0 || !t.text.chars().any(char::is_alphanumeric) {
                continue;
            }
            let ink = [t.color.0, t.color.1, t.color.2];
            if renderers_own(&note.visual_type, ink) {
                own = own.saturating_add(1);
                continue;
            }
            let tally = self.pixels.tally(Area::of_run(t), |_, _| false);
            let Some(background) = most(&tally) else {
                continue;
            };
            let color = blend(ink, background, f64::from(t.alpha));
            // a visual on top may hide it: then nothing in its box is of its colour
            let (x, y) = (f64::from(t.x + t.w / 2.0), f64::from(t.y + t.h / 2.0));
            if above.iter().any(|a| a.holds(x, y)) && !shows_ink(&tally, color, background) {
                continue;
            }
            let large = is_large(f64::from(t.size), t.weight >= 700);
            in_title = in_title && is_title(&t.text, title);
            let part = if in_title {
                "title"
            } else {
                text_part(&note.visual_type)
            };
            let key = (color, background, large, part);
            if let Some(p) = places.get(&key).and_then(|i| seen.get_mut(*i)) {
                p.count = p.count.saturating_add(1);
                continue;
            }
            places.insert(key, seen.len());
            let (check, min) = text_limit(large, limits);
            let mut p = self.pair(note, check, part, color, background, min);
            p.text = Some(t.text.chars().take(MAX_TEXT).collect());
            seen.push(p);
        }
        for p in seen {
            out.push(p);
        }
        own
    }

    /// The text boxes of a visual: their pixels are no mark.
    fn text_areas(&self, note: &VisualNote) -> Vec<Area> {
        self.texts
            .get(note.texts.clone())
            .unwrap_or_default()
            .iter()
            .take(MAX_TEXT_AREAS)
            .map(Area::of_run)
            .collect()
    }

    /// The data colours a chart shows, on the colour that fills most of the rest of it.
    fn series(
        &self,
        note: &VisualNote,
        visual: &Value,
        area: Area,
        palette: &[Color],
        limits: &Limits,
        out: &mut Found,
    ) {
        let own = visual
            .pointer("/format/series_colors")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|c| parse(c.get("color")?.as_str()?));
        let mut colors: Vec<Color> = Vec::new();
        for c in own.chain(palette.iter().copied()) {
            if !colors.contains(&c) {
                colors.push(c);
            }
        }
        let texts = self.text_areas(note);
        let tally = self
            .pixels
            .tally(area, |x, y| texts.iter().any(|t| t.holds(x, y)));
        let rest: Tally = tally
            .iter()
            .filter(|(c, _)| !colors.contains(c))
            .map(|(c, n)| (*c, *n))
            .collect();
        let Some(background) = most(&rest) else {
            return;
        };
        let shown = |c: &Color| tally.get(c).is_some_and(|n| *n >= MIN_SAMPLES);
        for c in colors.iter().filter(|c| shown(c)) {
            out.push(self.pair(note, "series", "series", *c, background, limits.series));
        }
        if let Some((color, count)) = self.faintest_mark(note, &texts, &colors, background, limits) {
            let mut p = self.pair(note, "series", "mark", color, background, limits.series);
            p.count = count;
            out.push(p);
        }
    }

    /// The mark of a chart that shows least on `background` among those drawn in no data colour as it is: half
    /// transparent, in a gradient, by a colour scale. With it, how many of them are under the limit. Each is
    /// judged by its strongest tenth, which is what the eye follows in a gradient.
    fn faintest_mark(
        &self,
        note: &VisualNote,
        texts: &[Area],
        colors: &[Color],
        background: Color,
        limits: &Limits,
    ) -> Option<(Color, usize)> {
        let mut faintest: Option<(f64, Color)> = None;
        let mut under = 0usize;
        let marks = self.marks.iter().filter(|h| h.visual == note.name);
        for h in marks.take(MAX_MARKS) {
            let (x, y, w, h_) = h.shape.bounds();
            let area = Area {
                x: f64::from(x),
                y: f64::from(y),
                w: f64::from(w),
                h: f64::from(h_),
            };
            let tally = self.pixels.tally(area, |x, y| {
                !h.shape.contains(x as f32, y as f32) || texts.iter().any(|t| t.holds(x, y))
            });
            let all: usize = tally.values().sum();
            let mut ink: Vec<(f64, Color, usize)> = tally
                .iter()
                .filter(|(c, _)| **c != background)
                .map(|(c, n)| (ratio(*c, background), *c, *n))
                .collect();
            let inked: usize = ink.iter().map(|i| i.2).sum();
            // a region wider than its mark, or a mark as its data colour is: judged already
            let plain = ink
                .iter()
                .any(|(_, c, n)| colors.contains(c) && n.saturating_mul(2) > inked);
            if inked < MIN_SAMPLES || inked.saturating_mul(3) < all || plain {
                continue;
            }
            ink.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
            let mut left = inked / 10;
            let Some((best, color, _)) = ink.iter().find(|(.., n)| {
                let here = left < *n;
                left = left.saturating_sub(*n);
                here
            }) else {
                continue;
            };
            if *best < limits.series {
                under = under.saturating_add(1);
            }
            if faintest.is_none_or(|(least, _)| *best < least) {
                faintest = Some((*best, *color));
            }
        }
        faintest.map(|(_, c)| (c, under.max(1)))
    }

    /// A shape's best colour (fill or outline: either shows it) on what surrounds it. A shape other
    /// visuals lie on is a panel, not a mark, and a shape of its surroundings' colour alone draws
    /// nothing: neither is judged.
    fn shape(&self, index: usize, note: &VisualNote, area: Area, limits: &Limits, out: &mut Found) {
        let under_others = self
            .visuals
            .iter()
            .skip(index.saturating_add(1))
            .any(|(_, _, a)| area.holds(a.x + a.w / 2.0, a.y + a.h / 2.0));
        if under_others {
            return;
        }
        let around = self
            .pixels
            .tally(area.grown(RING), |x, y| area.grown(1.0).holds(x, y));
        let Some(background) = most(&around) else {
            return;
        };
        let texts = self.text_areas(note);
        let tally = self
            .pixels
            .tally(area, |x, y| texts.iter().any(|t| t.holds(x, y)));
        let best = tally
            .iter()
            .filter(|(c, n)| **n >= MIN_SAMPLES && **c != background)
            .map(|(c, _)| (ratio(*c, background), *c))
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
        if let Some((_, color)) = best {
            out.push(self.pair(note, "shapes", "shape", color, background, limits.shapes));
        }
    }
}

/// Draws the pages `wanted` keeps (by name and display name) and lists their pairs, in page and
/// drawing order. No slicer, selection or other view state of the session counts, but the roles
/// it is viewed under (View as) do: a pair quotes the texts drawn.
pub(crate) fn page_pairs(
    s: &Session,
    wanted: &dyn Fn(&str, &str) -> bool,
    limits: &Limits,
    out: &mut Found,
) -> Result<(), String> {
    let text = |page: &Value, k: &str| {
        page.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let (snap, picked) = s.snapshot_picked(
        &crate::Interactions::untouched(s.view_as_now()),
        &SnapshotLimits {
            data_budget_ms: DATA_BUDGET_MS,
            ..SnapshotLimits::default()
        },
        |undrawn| {
            let pages = undrawn.pointer("/report/pages").and_then(Value::as_array);
            let pages = pages.into_iter().flatten().enumerate();
            let kept = pages.filter(|(_, p)| wanted(&text(p, "name"), &text(p, "display_name")));
            Ok(kept.map(|(i, _)| i).collect())
        },
    )?;
    if let Some(e) = snap.get("error").and_then(Value::as_str) {
        return Err(e.to_string());
    }
    let assets: HashMap<String, Arc<[u8]>> =
        s.snapshot_assets().into_iter().map(|a| (a.id, a.bytes)).collect();
    // the bundled fonts alone: the same answer on every machine
    let fonts = FontBook::with(Vec::new(), false);
    let opts = RenderOptions {
        system_fonts: false,
        badges: false,
        text_dump: true,
        raw: true,
        hits: true,
        ..RenderOptions::default()
    };
    let palette: Vec<Color> = bicraft_render::data_colors(&snap)
        .iter()
        .filter_map(|c| parse(c))
        .collect();
    let empty = Vec::new();
    let pages = snap
        .pointer("/report/pages")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    for (i, page) in pages.iter().enumerate() {
        if !picked.contains(&i) {
            continue;
        }
        let (name, display) = (text(page, "name"), text(page, "display_name"));
        let img = bicraft_render::render_page(&snap, i, &assets, &fonts, &opts).map_err(|e| e.to_string())?;
        let by_name: HashMap<&str, &Value> = page
            .get("visuals")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| Some((v.get("name")?.as_str()?, v)))
            .collect();
        let mut visuals = Vec::new();
        for note in &img.visuals {
            // a placeholder's words and colours are the renderer's, not the report's
            if matches!(note.status, "placeholder" | "blank") {
                out.notes.push(format!(
                    "page '{display}', {} {}: not judged ({})",
                    note.visual_type,
                    note.name,
                    if note.status == "blank" {
                        "no field bound"
                    } else {
                        "a visual BIcraft does not draw"
                    }
                ));
                continue;
            }
            if note.status == "skipped" {
                continue;
            }
            if note.data.kind.without_data() {
                out.notes.push(format!(
                    "page '{display}', {} {}: without data, only what it draws empty is judged",
                    note.visual_type, note.name
                ));
            }
            if let Some(v) = by_name.get(note.name.as_str()) {
                visuals.push((note, *v, Area::of(v)));
            }
        }
        let texts = img.texts.get(..MAX_RUNS).unwrap_or(&img.texts);
        if texts.len() < img.texts.len() {
            out.notes.push(format!(
                "page '{display}': {} texts, the first {MAX_RUNS} judged",
                img.texts.len()
            ));
        }
        let drawn = Drawn {
            page: (name, display.clone()),
            pixels: Pixels::of(&img),
            texts,
            marks: img.hits.iter().filter(|h| is_mark(h)).collect(),
            visuals,
        };
        for (k, (note, v, area)) in drawn.visuals.iter().enumerate() {
            let own = drawn.texts(k, note, v, limits, out);
            if own > 0 {
                out.notes.push(format!(
                    "page '{display}', {} {}: {own} axis texts not judged, in the grey BIcraft draws them whatever \
                     their colour is set to",
                    note.visual_type, note.name
                ));
            }
            if draws_series(&note.visual_type) {
                drawn.series(note, v, *area, &palette, limits, out);
            } else if is_shape(&note.visual_type) {
                drawn.shape(k, note, *area, limits, out);
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The command
// ---------------------------------------------------------------------------------------------

/// A contrast ratio given as a minimum: 1 (anything) to 21 (black on white).
pub(crate) fn limit(v: Option<&Value>, name: &str, default: f64) -> Result<f64, String> {
    match v {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_f64()
            .filter(|x| (1.0..=21.0).contains(x))
            .ok_or_else(|| format!("`{name}` must be a contrast ratio, from 1 to 21")),
    }
}

/// The limits set by the keys `min_text`, `min_large_text`, `min_shapes` and `min_series`.
pub(crate) fn limits(get: &dyn Fn(&str) -> Option<Value>) -> Result<Limits, String> {
    let d = Limits::default();
    let read = |k: &str, default| limit(get(k).as_ref(), k, default);
    Ok(Limits {
        text: read("min_text", d.text)?,
        large_text: read("min_large_text", d.large_text)?,
        shapes: read("min_shapes", d.shapes)?,
        series: read("min_series", d.series)?,
    })
}

pub(crate) fn report_contrast(s: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "page",
            "theme",
            "builtin",
            "include_theme",
            "failures_only",
            "min_text",
            "min_large_text",
            "min_shapes",
            "min_series",
        ],
    )?;
    let limits = limits(&|k| p.get(k).cloned())?;
    let failures_only = opt_bool(p, "failures_only")?.unwrap_or(false);
    let include_theme = opt_bool(p, "include_theme")?.unwrap_or(false);
    let page = match p.get("page") {
        None | Some(Value::Null) => None,
        Some(Value::String(t)) => Some(t.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(_) => return Err("`page` must be a page name, display name or 0-based index".into()),
    };
    let mut found = Found::default();
    if let Some(doc) = crate::theme_edit::theme_param(p)? {
        if page.is_some() || include_theme {
            return Err(
                "`theme` and `builtin` check a theme alone: leave out `page` and `include_theme`".into(),
            );
        }
        theme_pairs(&crate::theme::of_doc(&Value::Object(doc)), &limits, &mut found);
    } else {
        let r = s
            .report
            .as_ref()
            .ok_or("no report is open (open one, or name a theme with `theme` or `builtin`)")?;
        let page = match page {
            None => None,
            Some(sel) => Some(
                r.page(&sel)
                    .or_else(|| sel.parse::<usize>().ok().and_then(|i| r.pages.get(i)))
                    .ok_or_else(|| crate::not_found::page(r, &sel))?
                    .name
                    .clone(),
            ),
        };
        if include_theme {
            let theme = crate::theme::resolve(r).unwrap_or_else(|| crate::theme::of_doc(&Value::Null));
            theme_pairs(&theme, &limits, &mut found);
        }
        page_pairs(
            s,
            &|name, _| page.as_deref().is_none_or(|p| p == name),
            &limits,
            &mut found,
        )?;
    }
    if failures_only {
        found.pairs.retain(|p| !p.passes());
    }
    Ok(found.json(&limits))
}
