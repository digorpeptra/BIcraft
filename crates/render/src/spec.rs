//! The BIcraft Spec visual's chart spec (ROADMAP M11.32, docs/formats/spec-visual.md): a
//! declarative JSON document an agent writes (marks, encodings from the visual's data roles,
//! scales, axes, legend), parsed and checked here, and laid out into drawing primitives.
//!
//! The same layout is written in TypeScript for the custom visual that runs inside Power BI
//! (`crates/engine/src/spec_visual/spec.ts`): both compute the same primitives from the same spec
//! and data, which the engine's golden tests compare (`tests/report/spec_visual_tests.rs`). Any
//! change here goes to the TypeScript too. The arithmetic is kept to what both languages compute
//! alike (IEEE doubles, `floor`, our own number and date formatting); text widths are estimated
//! from the character count, never measured.
//!
//! The spec is hostile input: its text is capped ([`MAX_SPEC_BYTES`]), every list and string is
//! capped, unknown keys are refused with their path, and the layout bounds its loops.

use serde_json::{Map, Value, json};

use crate::canvas::{Anchor, Base, Canvas, Rgb, Text, corner_rect_path};
use crate::chart_pack::{GRID_STYLES, dashes, styled_line};
use crate::charts::{Bx, font};
use crate::data::{Ctx, Dataset};
use crate::fmt::FormatUnit;
use crate::identity::{self, Worn};
use crate::inks::Ink;
use crate::legends::{Key, LegendView, Place};
use crate::look::clip_to;
use crate::named::Named;
use crate::room;
use crate::side_legend;
use crate::zones::{self, Described, Drawing, Pass, Zones};

/// The spec version this code reads.
pub const SPEC_VERSION: u64 = 1;
/// Longest spec text.
pub const MAX_SPEC_BYTES: usize = 32 * 1024;
/// Most marks of a spec.
pub const MAX_MARKS: usize = 16;
/// Most measures a spec refers to (`value.0` … `value.15`).
pub const MAX_VALUES: usize = 16;
/// Most rows laid out (the visual's data reduction keeps 1,000 categories).
pub const MAX_ROWS: usize = 1000;
/// Most colours of a palette.
pub const MAX_PALETTE: usize = 32;
/// Longest name, title or text constant.
pub const MAX_TEXT: usize = 200;
/// The mark types.
pub const MARK_TYPES: &[&str] = &["bar", "line", "point", "area", "text", "rule", "rect"];
/// The default palette (our own colours).
pub const DEFAULT_PALETTE: [&str; 8] = [
    "#1F6F8B", "#E07A1F", "#5A9E3A", "#C23B5A", "#7A5BA8", "#2E9C9C", "#B08A1E", "#6B6B6B",
];
/// The default colour range of a colour encoding by value.
const VALUE_RANGE: [&str; 2] = ["#D6E6EE", "#1F6F8B"];
/// The colour of a palette slot that is missing (never drawn: palettes are not empty).
const TEXT: &str = "#555555";
/// Most dashes the gridlines of a chart, or of a whole grid of small multiples, are drawn with:
/// past them the dashes and gaps grow longer.
const MAX_GRID_DASHES: f64 = 12_000.0;
/// The legend's places in `spec.legendPosition`.
const LEGEND_PLACES: [&str; 4] = ["top", "bottom", "left", "right"];
const MS_PER_DAY: f64 = 86_400_000.0;
/// Most axis ticks.
const MAX_TICKS: usize = 50;
/// Most small-multiple panels drawn (the rest are named in the notice line).
pub const MAX_PANELS: usize = 36;
/// Most columns of a small-multiple grid.
pub const MAX_FACET_COLUMNS: usize = 12;
/// Most points of a line drawn with a marker on each (Modern and Bold).
const MAX_LINE_DOTS: usize = 40;

// ---------------------------------------------------------------------------------------------
// The spec
// ---------------------------------------------------------------------------------------------

/// A data field: the category, or the measure at an index of the `values` role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ref {
    Category,
    Value(usize),
}

/// A position encoding: a field, a number or a text (a category's label, an ISO date).
#[derive(Debug, Clone, PartialEq)]
pub enum Enc {
    Field(Ref),
    Num(f64),
    Text(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Color {
    Fixed(String),
    ByCategory,
    ByValue(Ref, String, String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Size {
    Fixed(f64),
    ByValue(Ref, f64, f64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkType {
    Bar,
    Line,
    Point,
    Area,
    Text,
    Rule,
    Rect,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub kind: MarkType,
    pub name: Option<String>,
    pub x: Option<Enc>,
    pub y: Option<Enc>,
    pub x2: Option<Enc>,
    pub y2: Option<Enc>,
    pub color: Option<Color>,
    pub size: Option<Size>,
    pub label: Option<Ref>,
    pub opacity: f64,
    pub decimals: Option<u32>,
    /// A bar, area or line stacked on the stacked marks of its kind before it (positive values
    /// above, negative below).
    pub stack: bool,
    /// A stacked mark of a 100 % stack: segments are shares of the row's stacked values.
    pub percent: bool,
    /// `y` (and `y2`) read on the right axis (`spec.y2`).
    pub right: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaleKind {
    Band,
    Linear,
    Time,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Axis {
    pub scale: ScaleKind,
    pub axis: bool,
    pub title: Option<String>,
    pub grid: bool,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub zero: bool,
    pub padding: f64,
    /// The order of a band scale's rows (none: the data view's).
    pub sort: Option<Sort>,
}

/// A band scale's row order: by a field or by the stacked marks' total, ascending or
/// descending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort {
    pub by: SortBy,
    pub descending: bool,
}

/// What a band scale's rows are sorted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortBy {
    Field(Ref),
    /// The sum of the stacked marks' values at the row (the first stacked kind's).
    Stack,
}

/// Small multiples (docs/formats/spec-visual.md "Small multiples"): the grid's columns (none:
/// about a square grid) and whether each panel has scales of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Facet {
    pub columns: Option<usize>,
    pub independent: bool,
}

/// How the gridlines are drawn (`spec.grid`; no colour: the look's), whichever axis draws them.
#[derive(Debug, Clone, PartialEq)]
pub struct GridLook {
    pub color: Option<String>,
    pub width: f64,
    pub style: &'static str,
}

/// The plot area's background (`spec.plotArea`; no colour: none) and its transparency in percent.
#[derive(Debug, Clone, PartialEq)]
pub struct PlotLook {
    pub color: Option<String>,
    pub transparency: f64,
}

/// The border of the bars, rectangles and points (`spec.outline`; no colour: the look's).
#[derive(Debug, Clone, PartialEq)]
pub struct OutlineLook {
    pub show: bool,
    pub color: Option<String>,
    pub width: f64,
}

/// The legend's title (`spec.legendTitle`): drawn when `show`; without a text the category
/// field's name, where the legend names categories.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LegendTitle {
    pub show: bool,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    pub padding: f64,
    pub palette: Vec<String>,
    /// The spec gives its palette (else the look's: the report theme's or BIcraft's).
    pub own_palette: bool,
    /// The Style options (`{preset, palette, rounded, gradient, shadow, animation}`, checked;
    /// docs/formats/visual-look.md), an empty object when not given.
    pub style: Value,
    /// The text settings by element (`labels`, `x`, `y`, `xTitle`, `yTitle`, `legend`:
    /// docs/formats/spec-visual.md "Text"), checked; an empty object when not given.
    pub text: Value,
    pub x: Axis,
    pub y: Axis,
    /// The right axis of the marks whose `y` says `"axis": "right"`.
    pub y2: Axis,
    pub legend: Option<bool>,
    /// The legend is under the plot (`legendPosition` bottom).
    pub legend_below: bool,
    /// The side the legend stands at (`Left` or `Right`; empty: at the top or under the plot).
    pub legend_side: &'static str,
    /// Where the legend stands along its side (`legendAlign`; none: at its start).
    pub legend_align: Option<f64>,
    pub legend_title: LegendTitle,
    pub grid: GridLook,
    /// The X axis's line (none: the look's).
    pub axis_color: Option<String>,
    pub plot_area: PlotLook,
    pub outline: OutlineLook,
    pub marks: Vec<Mark>,
    /// The small multiples' options (panels are drawn when the `facet` role has a field).
    pub facet: Facet,
}

impl Spec {
    /// The look the spec asks for over `data` in a report whose theme is `theme`.
    fn look(&self, theme: &Value, data: &SpecData) -> crate::look::Look {
        let mut k = crate::look::Look::of(Some(&self.style), Some(theme));
        k.align = self.legend_align;
        if k.focus.is_empty() || !k.staged() {
            return k;
        }
        // the series the legend names, among which one is in colour
        let (spec, _) = resolve(self, data, &k.palette);
        let items = legend_items(&spec, data, &k.palette, &Named::default());
        k.led_by(items.iter().map(|(n, _, _)| n.as_str()))
    }

    /// The measures the spec refers to (highest index plus one).
    pub fn values_used(&self) -> usize {
        self.marks.iter().map(mark_reads).max().unwrap_or(0)
    }
}

/// The measures mark `m` reads (highest index plus one).
fn mark_reads(m: &Mark) -> usize {
    let mut n = 0usize;
    let mut see = |r: &Ref| {
        if let Ref::Value(k) = r {
            n = n.max(k.saturating_add(1));
        }
    };
    for e in [&m.x, &m.y, &m.x2, &m.y2].into_iter().flatten() {
        if let Enc::Field(r) = e {
            see(r);
        }
    }
    if let Some(Color::ByValue(r, _, _)) = &m.color {
        see(r);
    }
    if let Some(Size::ByValue(r, _, _)) = &m.size {
        see(r);
    }
    if let Some(r) = &m.label {
        see(r);
    }
    n
}

fn keys(o: &Map<String, Value>, allowed: &[&str], at: &str) -> Result<(), String> {
    for k in o.keys() {
        if !allowed.contains(&k.as_str()) {
            return Err(format!(
                "{at}: unknown key `{}` (allowed: {})",
                clip(k, 40),
                allowed.join(", ")
            ));
        }
    }
    Ok(())
}

fn text_of(v: &Value, at: &str) -> Result<String, String> {
    match v {
        Value::String(s) if s.chars().count() <= MAX_TEXT && !s.chars().any(char::is_control) => {
            Ok(s.clone())
        }
        Value::String(_) => Err(format!(
            "{at}: at most {MAX_TEXT} characters, without control characters"
        )),
        _ => Err(format!("{at}: a string is needed")),
    }
}

fn num_of(v: &Value, at: &str, lo: f64, hi: f64) -> Result<f64, String> {
    match v.as_f64() {
        Some(x) if x.is_finite() && x >= lo && x <= hi => Ok(x),
        _ => Err(format!("{at}: a number from {lo} to {hi} is needed")),
    }
}

fn bool_of(v: &Value, at: &str) -> Result<bool, String> {
    v.as_bool()
        .ok_or_else(|| format!("{at}: true or false is needed"))
}

/// The spec's `style` (the Style options of BIcraft's look), checked.
fn style_of(v: Option<&Value>) -> Result<Value, String> {
    let Some(v) = v else {
        return Ok(json!({}));
    };
    let o = v.as_object().ok_or("spec.style: an object is needed")?;
    keys(
        o,
        &[
            "preset",
            "palette",
            "rounded",
            "gradient",
            "shadow",
            "animation",
            "card",
            "pills",
            "direction",
            "focus",
        ],
        "spec.style",
    )?;
    for (k, list) in [
        ("preset", &crate::look::PRESETS[..]),
        ("palette", &crate::look::PALETTES[..]),
        ("direction", &crate::direction::DIRECTIONS[..]),
    ] {
        if let Some(x) = o.get(k)
            && !x.as_str().is_some_and(|x| list.contains(&x))
        {
            return Err(format!("spec.style.{k}: one of {}", list.join(", ")));
        }
    }
    for k in ["rounded", "gradient", "shadow", "animation", "card", "pills"] {
        if let Some(x) = o.get(k) {
            bool_of(x, &format!("spec.style.{k}"))?;
        }
    }
    if let Some(x) = o.get("focus") {
        text_of(x, "spec.style.focus")?;
    }
    Ok(v.clone())
}

/// `#RRGGBB` (upper case kept as given, checked).
fn color_of(v: &Value, at: &str) -> Result<String, String> {
    let s = v.as_str().unwrap_or_default();
    let ok = s.len() == 7 && s.starts_with('#') && s.bytes().skip(1).all(|b| b.is_ascii_hexdigit());
    if ok {
        Ok(s.to_ascii_uppercase())
    } else {
        Err(format!("{at}: a colour as #RRGGBB is needed"))
    }
}

/// `category`, `value` (the first measure) or `value.N`.
pub fn parse_ref(s: &str) -> Option<Ref> {
    match s {
        "category" => Some(Ref::Category),
        "value" => Some(Ref::Value(0)),
        _ => {
            let n = s.strip_prefix("value.")?;
            if n.is_empty() || n.len() > 2 || !n.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let k: usize = n.parse().ok()?;
            (k < MAX_VALUES).then_some(Ref::Value(k))
        }
    }
}

fn ref_of(v: &Value, at: &str) -> Result<Ref, String> {
    v.as_str().and_then(parse_ref).ok_or_else(|| {
        format!(
            "{at}: a field is `category`, `value` (the first measure) or `value.N` (N from 0 to {})",
            MAX_VALUES - 1
        )
    })
}

/// A position encoding; `axis`: whether it may name its y axis (a mark's `y`).
fn enc_of(v: &Value, at: &str, axis: bool) -> Result<Enc, String> {
    match v {
        Value::String(_) => Ok(Enc::Field(ref_of(v, at)?)),
        Value::Object(o) => {
            let allowed: &[&str] = if axis {
                &["field", "value", "axis"]
            } else {
                &["field", "value"]
            };
            keys(o, allowed, at)?;
            match (o.get("field"), o.get("value")) {
                (Some(f), None) => Ok(Enc::Field(ref_of(f, &format!("{at}.field"))?)),
                (None, Some(Value::String(s))) => Ok(Enc::Text(text_of(&Value::String(s.clone()), at)?)),
                (None, Some(n)) => Ok(Enc::Num(num_of(n, &format!("{at}.value"), -1e15, 1e15)?)),
                _ => Err(format!("{at}: give `field` or `value`")),
            }
        }
        _ => Err(format!("{at}: a field name or {{field}} / {{value}} is needed")),
    }
}

fn mark_of(v: &Value, i: usize) -> Result<Mark, String> {
    let at = format!("marks[{i}]");
    let o = v
        .as_object()
        .ok_or_else(|| format!("{at}: an object is needed"))?;
    keys(
        o,
        &[
            "type", "name", "x", "y", "x2", "y2", "color", "size", "label", "opacity", "decimals", "stack",
        ],
        &at,
    )?;
    let kind = match o.get("type").and_then(Value::as_str) {
        Some("bar") => MarkType::Bar,
        Some("line") => MarkType::Line,
        Some("point") => MarkType::Point,
        Some("area") => MarkType::Area,
        Some("text") => MarkType::Text,
        Some("rule") => MarkType::Rule,
        Some("rect") => MarkType::Rect,
        _ => {
            return Err(format!("{at}.type: one of {}", MARK_TYPES.join(", ")));
        }
    };
    let enc = |k: &str| -> Result<Option<Enc>, String> {
        o.get(k)
            .map(|v| enc_of(v, &format!("{at}.{k}"), k == "y"))
            .transpose()
    };
    let rule = kind == MarkType::Rule;
    let x = match enc("x")? {
        None if !rule => Some(Enc::Field(Ref::Category)),
        e => e,
    };
    let y = match enc("y")? {
        None if !rule => Some(Enc::Field(Ref::Value(0))),
        e => e,
    };
    if rule && x.is_some() == y.is_some() {
        return Err(format!(
            "{at}: a rule takes `x` (a vertical line) or `y` (a horizontal one)"
        ));
    }
    let color = match o.get("color") {
        None => None,
        Some(c @ Value::String(_)) => Some(Color::Fixed(color_of(c, &format!("{at}.color"))?)),
        Some(Value::Object(c)) => {
            let cat = format!("{at}.color");
            keys(c, &["field", "range"], &cat)?;
            let f = ref_of(c.get("field").unwrap_or(&Value::Null), &format!("{cat}.field"))?;
            match f {
                Ref::Category => {
                    if c.contains_key("range") {
                        return Err(format!(
                            "{cat}: colours by category come from the palette (no range)"
                        ));
                    }
                    Some(Color::ByCategory)
                }
                r => {
                    let (a, b) = match c.get("range") {
                        None => (VALUE_RANGE[0].to_string(), VALUE_RANGE[1].to_string()),
                        Some(Value::Array(l)) if l.len() == 2 => (
                            color_of(l.first().unwrap_or(&Value::Null), &format!("{cat}.range[0]"))?,
                            color_of(l.get(1).unwrap_or(&Value::Null), &format!("{cat}.range[1]"))?,
                        ),
                        _ => return Err(format!("{cat}.range: two colours are needed")),
                    };
                    Some(Color::ByValue(r, a, b))
                }
            }
        }
        Some(_) => return Err(format!("{at}.color: #RRGGBB or {{field, range?}} is needed")),
    };
    let size = match o.get("size") {
        None => None,
        Some(Value::Object(c)) => {
            let sat = format!("{at}.size");
            keys(c, &["field", "range"], &sat)?;
            let r = ref_of(c.get("field").unwrap_or(&Value::Null), &format!("{sat}.field"))?;
            if r == Ref::Category {
                return Err(format!("{sat}.field: a size comes from a measure"));
            }
            let (a, b) = match c.get("range") {
                None => (3.0, 12.0),
                Some(Value::Array(l)) if l.len() == 2 => (
                    num_of(
                        l.first().unwrap_or(&Value::Null),
                        &format!("{sat}.range[0]"),
                        0.0,
                        200.0,
                    )?,
                    num_of(
                        l.get(1).unwrap_or(&Value::Null),
                        &format!("{sat}.range[1]"),
                        0.0,
                        200.0,
                    )?,
                ),
                _ => return Err(format!("{sat}.range: two numbers are needed")),
            };
            Some(Size::ByValue(r, a, b))
        }
        Some(n) => Some(Size::Fixed(num_of(n, &format!("{at}.size"), 0.0, 200.0)?)),
    };
    let label = o
        .get("label")
        .map(|v| ref_of(v, &format!("{at}.label")))
        .transpose()?;
    if kind == MarkType::Text && label.is_none() {
        return Err(format!("{at}: a text mark needs `label` (the field it writes)"));
    }
    let opacity = match o.get("opacity") {
        None if kind == MarkType::Area => 0.35,
        None => 1.0,
        Some(v) => num_of(v, &format!("{at}.opacity"), 0.0, 1.0)?,
    };
    let decimals = o
        .get("decimals")
        .map(|v| num_of(v, &format!("{at}.decimals"), 0.0, 6.0).map(|d| d.floor() as u32))
        .transpose()?;
    let name = o
        .get("name")
        .map(|v| text_of(v, &format!("{at}.name")))
        .transpose()?;
    let (stack, percent) = match o.get("stack") {
        None => (false, false),
        Some(Value::String(s)) if s == "percent" => (true, true),
        Some(Value::Bool(b)) => (*b, false),
        Some(_) => return Err(format!("{at}.stack: true, false or \"percent\" (a 100 % stack)")),
    };
    let right = match o.get("y").and_then(|y| y.get("axis")) {
        None => false,
        Some(a) => match a.as_str() {
            Some("left") => false,
            Some("right") => true,
            _ => return Err(format!("{at}.y.axis: left or right")),
        },
    };
    if stack && !matches!(kind, MarkType::Bar | MarkType::Area | MarkType::Line) {
        return Err(format!("{at}.stack: only bars, areas and lines stack"));
    }
    if right && stack {
        return Err(format!("{at}.y.axis: stacked marks use the left axis"));
    }
    if stack && (!matches!(y, Some(Enc::Field(Ref::Value(_)))) || o.contains_key("y2")) {
        return Err(format!("{at}: a stacked mark takes `y` as a measure and no `y2`"));
    }
    if stack && kind != MarkType::Bar && x != Some(Enc::Field(Ref::Category)) {
        return Err(format!(
            "{at}.x: a stacked area or line takes `x` as the category"
        ));
    }
    Ok(Mark {
        kind,
        name: name.filter(|n| !n.trim().is_empty()),
        x,
        y,
        x2: enc("x2")?,
        y2: enc("y2")?,
        color,
        size,
        label,
        opacity,
        decimals,
        stack,
        percent,
        right,
    })
}

fn axis_of(v: Option<&Value>, at: &str, is_x: bool) -> Result<Axis, String> {
    let mut a = Axis {
        scale: if is_x { ScaleKind::Band } else { ScaleKind::Linear },
        axis: true,
        title: None,
        grid: !is_x,
        min: None,
        max: None,
        zero: !is_x,
        padding: 0.2,
        sort: None,
    };
    let Some(v) = v else {
        return Ok(a);
    };
    let o = v
        .as_object()
        .ok_or_else(|| format!("{at}: an object is needed"))?;
    keys(
        o,
        &[
            "scale", "axis", "title", "grid", "min", "max", "zero", "padding", "sort",
        ],
        at,
    )?;
    if let Some(s) = o.get("scale") {
        a.scale = match (s.as_str(), is_x) {
            (Some("band"), true) => ScaleKind::Band,
            (Some("linear"), _) => ScaleKind::Linear,
            (Some("time"), true) => ScaleKind::Time,
            (_, true) => return Err(format!("{at}.scale: band, linear or time")),
            (_, false) => return Err(format!("{at}.scale: the y scale is linear")),
        };
    }
    if let Some(v) = o.get("axis") {
        a.axis = bool_of(v, &format!("{at}.axis"))?;
    }
    if let Some(v) = o.get("title") {
        a.title = Some(text_of(v, &format!("{at}.title"))?).filter(|t| !t.trim().is_empty());
    }
    if let Some(v) = o.get("grid") {
        a.grid = bool_of(v, &format!("{at}.grid"))?;
    }
    if let Some(v) = o.get("zero") {
        a.zero = bool_of(v, &format!("{at}.zero"))?;
    }
    if let Some(v) = o.get("min") {
        a.min = Some(num_of(v, &format!("{at}.min"), -1e15, 1e15)?);
    }
    if let Some(v) = o.get("max") {
        a.max = Some(num_of(v, &format!("{at}.max"), -1e15, 1e15)?);
    }
    if let Some(v) = o.get("padding") {
        a.padding = num_of(v, &format!("{at}.padding"), 0.0, 0.9)?;
    }
    if let Some(v) = o.get("sort") {
        let sat = format!("{at}.sort");
        if !is_x {
            return Err(format!("{sat}: only the x axis sorts its categories"));
        }
        let so = v
            .as_object()
            .ok_or_else(|| format!("{sat}: {{field, order?}} is needed"))?;
        keys(so, &["field", "order"], &sat)?;
        let by = match so.get("field") {
            Some(Value::String(f)) if f == "stack" => SortBy::Stack,
            f => SortBy::Field(
                f.and_then(Value::as_str)
                    .and_then(parse_ref)
                    .ok_or_else(|| {
                        format!(
                            "{sat}.field: `category`, `value`, `value.N` (N from 0 to {}) or `stack` (the total of the stack)",
                            MAX_VALUES - 1
                        )
                    })?,
            ),
        };
        let descending = match so.get("order").map(Value::as_str) {
            None | Some(Some("ascending")) => false,
            Some(Some("descending")) => true,
            Some(_) => return Err(format!("{sat}.order: ascending or descending")),
        };
        a.sort = Some(Sort { by, descending });
    }
    Ok(a)
}

/// The spec's `facet` (small multiples' options), checked.
fn facet_of(v: Option<&Value>) -> Result<Facet, String> {
    let Some(v) = v else {
        return Ok(Facet::default());
    };
    let o = v.as_object().ok_or("spec.facet: an object is needed")?;
    keys(o, &["columns", "scales"], "spec.facet")?;
    let columns = match o.get("columns") {
        None => None,
        Some(c) => Some(
            c.as_f64()
                .filter(|n| n.fract() == 0.0 && *n >= 1.0 && *n <= MAX_FACET_COLUMNS as f64)
                .map(|n| n as usize)
                .ok_or_else(|| format!("spec.facet.columns: a whole number from 1 to {MAX_FACET_COLUMNS}"))?,
        ),
    };
    let independent = match o.get("scales").map(Value::as_str) {
        None | Some(Some("shared")) => false,
        Some(Some("independent")) => true,
        Some(_) => return Err("spec.facet.scales: shared or independent".into()),
    };
    Ok(Facet { columns, independent })
}

/// An optional object of the spec (`spec.<key>`), its keys checked.
struct Part<'a> {
    at: String,
    o: Option<&'a Map<String, Value>>,
}

/// The object `key` of the spec `o`, with none but the keys `allowed`.
fn part_of<'a>(o: &'a Map<String, Value>, key: &str, allowed: &[&str]) -> Result<Part<'a>, String> {
    let at = format!("spec.{key}");
    let o = match o.get(key) {
        None => None,
        Some(v) => {
            let o = v
                .as_object()
                .ok_or_else(|| format!("{at}: an object is needed"))?;
            keys(o, allowed, &at)?;
            Some(o)
        }
    };
    Ok(Part { at, o })
}

impl<'a> Part<'a> {
    /// The value of `key`, when given, and its place.
    fn get(&self, key: &str) -> Option<(&'a Value, String)> {
        Some((self.o?.get(key)?, format!("{}.{key}", self.at)))
    }

    fn bool(&self, key: &str) -> Result<bool, String> {
        self.get(key).map_or(Ok(false), |(v, at)| bool_of(v, &at))
    }

    fn color(&self, key: &str) -> Result<Option<String>, String> {
        self.get(key).map(|(v, at)| color_of(v, &at)).transpose()
    }

    fn num(&self, key: &str, lo: f64, hi: f64, def: f64) -> Result<f64, String> {
        self.get(key).map_or(Ok(def), |(v, at)| num_of(v, &at, lo, hi))
    }
}

/// Parses and checks a spec (docs/formats/spec-visual.md).
pub fn parse(v: &Value) -> Result<Spec, String> {
    let o = v.as_object().ok_or("the spec must be a JSON object")?;
    keys(
        o,
        &[
            "$schema",
            "version",
            "padding",
            "palette",
            "style",
            "text",
            "x",
            "y",
            "y2",
            "legend",
            "legendPosition",
            "legendAlign",
            "legendTitle",
            "grid",
            "axisColor",
            "plotArea",
            "outline",
            "marks",
            "facet",
        ],
        "spec",
    )?;
    if let Some(ver) = o.get("version")
        && ver.as_u64() != Some(SPEC_VERSION)
    {
        return Err(format!(
            "spec.version: {SPEC_VERSION} is the version BIcraft reads"
        ));
    }
    let padding = match o.get("padding") {
        None => 8.0,
        Some(p) => num_of(p, "spec.padding", 0.0, 64.0)?,
    };
    let palette = match o.get("palette") {
        None => DEFAULT_PALETTE.iter().map(|c| c.to_string()).collect(),
        Some(Value::Array(l)) if !l.is_empty() && l.len() <= MAX_PALETTE => l
            .iter()
            .enumerate()
            .map(|(i, c)| color_of(c, &format!("spec.palette[{i}]")))
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => return Err(format!("spec.palette: 1 to {MAX_PALETTE} colours as #RRGGBB")),
    };
    let own_palette = o.contains_key("palette");
    let style = style_of(o.get("style"))?;
    let text = text_set_of(o.get("text"))?;
    let x = axis_of(o.get("x"), "spec.x", true)?;
    let y = axis_of(o.get("y"), "spec.y", false)?;
    let mut y2 = axis_of(o.get("y2"), "spec.y2", false)?;
    if o.get("y2").and_then(|v| v.get("grid")).is_none() {
        // the left axis draws the gridlines
        y2.grid = false;
    }
    let facet = facet_of(o.get("facet"))?;
    if x.sort.is_some() && x.scale != ScaleKind::Band {
        return Err(
            "spec.x.sort: only a band scale sorts (a linear or time scale places rows by their value)".into(),
        );
    }
    let legend = match o.get("legend") {
        None => None,
        Some(v) => Some(bool_of(v, "spec.legend")?),
    };
    let (legend_below, legend_side) = match o.get("legendPosition").map(Value::as_str) {
        None | Some(Some("top")) => (false, ""),
        Some(Some("bottom")) => (true, ""),
        Some(Some("left")) => (false, "Left"),
        Some(Some("right")) => (false, "Right"),
        _ => {
            return Err(format!(
                "spec.legendPosition: one of {}",
                LEGEND_PLACES.join(", ")
            ));
        }
    };
    let legend_align = match o.get("legendAlign") {
        None => None,
        v => Some(
            crate::look::along(v)
                .ok_or_else(|| format!("spec.legendAlign: one of {}", crate::look::ALIGNS.join(", ")))?,
        ),
    };
    let lt = part_of(o, "legendTitle", &["show", "text"])?;
    let legend_title = LegendTitle {
        show: lt.bool("show")?,
        text: match lt.get("text") {
            Some((v, at)) => text_of(v, &at)?,
            None => String::new(),
        },
    };
    let gl = part_of(o, "grid", &["color", "width", "style"])?;
    let grid = GridLook {
        color: gl.color("color")?,
        width: gl.num("width", 0.5, 10.0, 1.0)?,
        style: match gl.get("style") {
            None => "solid",
            Some((v, at)) => GRID_STYLES
                .iter()
                .copied()
                .find(|s| v.as_str() == Some(s))
                .ok_or_else(|| format!("{at}: one of {}", GRID_STYLES.join(", ")))?,
        },
    };
    let axis_color = match o.get("axisColor") {
        None => None,
        Some(c) => Some(color_of(c, "spec.axisColor")?),
    };
    let pa = part_of(o, "plotArea", &["color", "transparency"])?;
    let plot_area = PlotLook {
        color: pa.color("color")?,
        transparency: pa.num("transparency", 0.0, 100.0, 0.0)?,
    };
    let ol = part_of(o, "outline", &["show", "color", "width"])?;
    let outline = OutlineLook {
        show: ol.bool("show")?,
        color: ol.color("color")?,
        width: ol.num("width", 0.5, 10.0, 1.0)?,
    };
    let marks = match o.get("marks") {
        Some(Value::Array(l)) if !l.is_empty() && l.len() <= MAX_MARKS => l
            .iter()
            .enumerate()
            .map(|(i, m)| mark_of(m, i))
            .collect::<Result<Vec<_>, _>>()?,
        _ => return Err(format!("spec.marks: a list of 1 to {MAX_MARKS} marks is needed")),
    };
    for (i, m) in marks.iter().enumerate() {
        let at = format!("marks[{i}]");
        for (k, e) in [("x", &m.x), ("x2", &m.x2)] {
            match (x.scale, e) {
                (_, None) => {}
                (ScaleKind::Band, Some(Enc::Num(_))) => {
                    return Err(format!(
                        "{at}.{k}: the x scale is a band (categories): give `category` or a category's text, or make spec.x.scale linear or time"
                    ));
                }
                (ScaleKind::Band, Some(Enc::Field(Ref::Value(_)))) => {
                    return Err(format!(
                        "{at}.{k}: a measure on x needs spec.x.scale linear (a band scale places categories)"
                    ));
                }
                (ScaleKind::Linear, Some(Enc::Text(_))) => {
                    return Err(format!("{at}.{k}: the linear x scale takes numbers"));
                }
                (ScaleKind::Time, Some(Enc::Text(t))) if parse_iso(t).is_none() => {
                    return Err(format!("{at}.{k}: the time scale takes ISO dates (2024-01-31)"));
                }
                _ => {}
            }
        }
        for (k, e) in [("y", &m.y), ("y2", &m.y2)] {
            match e {
                Some(Enc::Field(Ref::Category)) => {
                    return Err(format!(
                        "{at}.{k}: y is a measure (`value`, `value.N`) or a number"
                    ));
                }
                Some(Enc::Text(_)) => return Err(format!("{at}.{k}: y takes numbers")),
                _ => {}
            }
        }
        if m.kind == MarkType::Bar && x.scale != ScaleKind::Band {
            return Err(format!(
                "{at}: bars need the band x scale (use rect on a linear scale)"
            ));
        }
        if m.kind == MarkType::Rect && x.scale != ScaleKind::Band && m.x2.is_none() {
            return Err(format!("{at}: a rect on a linear or time x scale needs `x2`"));
        }
    }
    // a 100 % stack: every stacked mark stacks the same way, and the left axis is in percent
    let percent = marks.iter().find(|m| m.stack).is_some_and(|m| m.percent);
    for (i, m) in marks.iter().enumerate() {
        if m.stack && m.percent != percent {
            return Err(format!(
                "marks[{i}].stack: every stacked mark of a spec stacks the same way (true or \"percent\")"
            ));
        }
        let measure = |e: &Option<Enc>| matches!(e, Some(Enc::Field(Ref::Value(_))));
        if percent && !m.stack && !m.right && (measure(&m.y) || measure(&m.y2)) {
            return Err(format!(
                "marks[{i}]: the left axis of a 100 % stack is in percent: put this mark on the right axis (\"y\": {{\"field\": …, \"axis\": \"right\"}})"
            ));
        }
    }
    if o.contains_key("y2") && !marks.iter().any(|m| m.right) {
        return Err(
            "spec.y2: no mark reads the right axis (give a mark \"y\": {\"field\": …, \"axis\": \"right\"})"
                .into(),
        );
    }
    if x.sort.is_some_and(|s| s.by == SortBy::Stack) && !marks.iter().any(|m| m.stack) {
        return Err(
            "spec.x.sort.field: `stack` sorts by the total of the stack, and no mark has `stack`".into(),
        );
    }
    Ok(Spec {
        padding,
        palette,
        own_palette,
        style,
        text,
        x,
        y,
        y2,
        legend,
        legend_below,
        legend_side,
        legend_align,
        legend_title,
        grid,
        axis_color,
        plot_area,
        outline,
        marks,
        facet,
    })
}

/// The text elements of `spec.text` and their settings.
const TEXT_PARTS: [&str; 6] = ["labels", "x", "y", "xTitle", "yTitle", "legend"];
const TEXT_KEYS: [&str; 7] = ["show", "size", "family", "color", "bold", "italic", "underline"];
/// Display units: 0 automatic, 1 none, then thousands to trillions.
pub const UNITS: [f64; 6] = [0.0, 1.0, 1e3, 1e6, 1e9, 1e12];

/// The spec's `text` (font and number settings of its text elements), checked; colours upper
/// case, decimals whole.
fn text_set_of(v: Option<&Value>) -> Result<Value, String> {
    let Some(v) = v else {
        return Ok(json!({}));
    };
    let o = v.as_object().ok_or("spec.text: an object is needed")?;
    keys(o, &TEXT_PARTS, "spec.text")?;
    let mut out = Map::new();
    for part in TEXT_PARTS {
        let Some(p) = o.get(part) else {
            continue;
        };
        let at = format!("spec.text.{part}");
        let p = p
            .as_object()
            .ok_or_else(|| format!("{at}: an object is needed"))?;
        let numeric = part == "labels" || part == "y";
        let mut allowed = TEXT_KEYS.to_vec();
        if numeric {
            allowed.extend(["units", "decimals"]);
        }
        keys(p, &allowed, &at)?;
        let mut s = Map::new();
        for k in ["show", "bold", "italic", "underline"] {
            if let Some(x) = p.get(k) {
                s.insert(k.into(), json!(bool_of(x, &format!("{at}.{k}"))?));
            }
        }
        if let Some(x) = p.get("size") {
            s.insert("size".into(), json!(num_of(x, &format!("{at}.size"), 6.0, 60.0)?));
        }
        if let Some(x) = p.get("family") {
            s.insert("family".into(), json!(text_of(x, &format!("{at}.family"))?));
        }
        if let Some(x) = p.get("color") {
            s.insert("color".into(), json!(color_of(x, &format!("{at}.color"))?));
        }
        if let Some(x) = p.get("units") {
            let u = x.as_f64().filter(|u| UNITS.contains(u)).ok_or_else(|| {
                format!(
                    "{at}.units: one of 0 (automatic), 1 (none), 1000, 1000000, 1000000000, 1000000000000"
                )
            })?;
            s.insert("units".into(), json!(u));
        }
        if let Some(x) = p.get("decimals") {
            let d = num_of(x, &format!("{at}.decimals"), 0.0, 6.0)?.floor();
            s.insert("decimals".into(), json!(d as u32));
        }
        out.insert(part.into(), Value::Object(s));
    }
    Ok(Value::Object(out))
}

/// Parses spec text (at most [`MAX_SPEC_BYTES`]).
pub fn parse_text(text: &str) -> Result<(Value, Spec), String> {
    if text.len() > MAX_SPEC_BYTES {
        return Err(format!(
            "the spec is {} bytes; at most {MAX_SPEC_BYTES}",
            text.len()
        ));
    }
    let v: Value = serde_json::from_str(text).map_err(|e| format!("the spec is not valid JSON: {e}"))?;
    let s = parse(&v)?;
    Ok((v, s))
}

/// A starting spec for a chart kind (`bar`, `line`, `area`, `point`, `scatter`, `combo`,
/// `text`, `rule`), `None` for another name.
pub fn template(kind: &str) -> Option<Value> {
    Some(match kind {
        "bar" => json!({"version": 1, "marks": [{"type": "bar", "y": "value", "label": "value"}]}),
        "line" => json!({"version": 1, "marks": [
            {"type": "line", "y": "value", "name": "{value}"},
            {"type": "point", "y": "value", "size": 3}
        ]}),
        "area" => json!({"version": 1, "marks": [
            {"type": "area", "y": "value"},
            {"type": "line", "y": "value"}
        ]}),
        "point" => {
            json!({"version": 1, "marks": [{"type": "point", "y": "value", "color": {"field": "category"}}]})
        }
        "scatter" => json!({"version": 1, "x": {"scale": "linear", "grid": true}, "marks": [
            {"type": "point", "x": "value", "y": "value.1", "size": {"field": "value.1", "range": [3, 10]}, "opacity": 0.8}
        ]}),
        "combo" => json!({"version": 1, "marks": [
            {"type": "bar", "y": "value", "name": "{value}"},
            {"type": "line", "y": "value.1", "name": "{value}", "color": "#E07A1F"}
        ]}),
        "text" => json!({"version": 1, "y": {"axis": false, "grid": false}, "marks": [
            {"type": "text", "y": "value", "label": "value", "size": 14}
        ]}),
        "rule" => json!({"version": 1, "marks": [
            {"type": "bar", "y": "value"},
            {"type": "rule", "y": {"value": 0}, "color": "#C23B5A"}
        ]}),
        _ => return None,
    })
}

/// The chart kinds [`template`] knows.
pub const TEMPLATES: &[&str] = &["bar", "line", "area", "point", "scatter", "combo", "text", "rule"];

// ---------------------------------------------------------------------------------------------
// The data
// ---------------------------------------------------------------------------------------------

/// A category value.
#[derive(Debug, Clone, PartialEq)]
pub enum Cat {
    Text(String),
    Num(f64),
    /// Milliseconds since 1970-01-01 (the value's own clock, no time zone).
    Date(f64),
}

/// What the visual draws: a category per row and the measures of the `values` role.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SpecData {
    pub cats: Vec<Cat>,
    pub values: Vec<Vec<Option<f64>>>,
    /// The highlighted part of each value (the data view's `highlights`, another visual's
    /// selection highlighting this one: docs/formats/bicraft-visuals.md "Highlights"), by value
    /// column then row; empty when nothing is highlighted.
    pub highlights: Vec<Vec<Option<f64>>>,
    /// The place of each row's category among those of every panel, in a small multiple with its own
    /// scales: a category has one colour in all of them. Empty: the row's own place.
    pub tints: Vec<usize>,
    /// The category column's format string: its dates are labelled with it.
    pub cat_format: String,
    /// The labels' language (a tag of [`crate::visual_words::languages`]: the UI's, as Power BI's `host.locale`).
    pub lang: String,
    /// The reader's language tag itself, which `style.direction: auto` follows.
    pub locale: String,
    /// The category field's name and each value field's name (series names and default axis
    /// titles).
    pub cat_name: String,
    pub names: Vec<String>,
    /// The `facet` role's value of each row (empty: no small multiples).
    pub facets: Vec<Cat>,
    /// That column's format string.
    pub facet_format: String,
    /// The text of each value cell that is not a number (a measure returning text), by value
    /// column then row; empty when every value is a number or blank. A text mark's label shows
    /// it (G146).
    pub texts: Vec<Vec<Option<String>>>,
    /// The legend's first entry, as the reader scrolled it.
    pub legend_first: usize,
    /// Each value's own format string, when its measure's is dynamic, by value column then row
    /// (empty without one).
    pub formats: Vec<Vec<Option<String>>>,
    /// The format string of each value column.
    pub value_formats: Vec<String>,
    /// How many rows are read, and of how many when that is known, when some are not.
    pub unread: Option<(usize, Option<usize>)>,
    /// The tags of its values that have an icon (`crate::value_icons`).
    pub(crate) tags: Option<std::sync::Arc<crate::value_icons::Tags>>,
}

/// The text of a value cell that is not a number (`None` for a number, a blank or nothing).
fn text_cell(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(|s| clip(s, MAX_TEXT))
}

/// `texts` kept only when one of them is set.
fn some_texts(texts: Vec<Vec<Option<String>>>) -> Vec<Vec<Option<String>>> {
    if texts.iter().flatten().any(Option::is_some) {
        texts
    } else {
        Vec::new()
    }
}

impl SpecData {
    /// The golden tests' form: `{categories: [text | number | {date: "2024-01-31"}], values:
    /// [[number | null]], highlights?: [[number | null]], categoryFormat?, valueFormats?: [text], locale?,
    /// facets?: [text | number | {date}], facetFormat?, formats?: [[text | null]], unread?: {all}}`.
    pub fn from_json(v: &Value) -> SpecData {
        let len = |l: &Value| l.as_array().map_or(0, Vec::len);
        let given = v.get("values").and_then(Value::as_array).into_iter().flatten();
        let given = given.map(len).max().unwrap_or(0);
        let given = given.max(v.get("categories").map_or(0, len));
        let cats = v
            .get("categories")
            .and_then(Value::as_array)
            .map(|l| l.iter().take(MAX_ROWS).map(cat_from_json).collect())
            .unwrap_or_default();
        let columns = |key: &str| -> Vec<Vec<Option<f64>>> {
            v.get(key)
                .and_then(Value::as_array)
                .map(|l| {
                    l.iter()
                        .take(MAX_VALUES)
                        .map(|c| {
                            c.as_array()
                                .map(|r| r.iter().take(MAX_ROWS).map(num_cell).collect())
                                .unwrap_or_default()
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        SpecData {
            tags: None,
            cats,
            values: columns("values"),
            highlights: columns("highlights"),
            tints: Vec::new(),
            cat_format: format_of(v.get("categoryFormat").and_then(Value::as_str).unwrap_or("")),
            lang: lang_of(v.get("locale").and_then(Value::as_str).unwrap_or("")),
            locale: v
                .get("locale")
                .and_then(Value::as_str)
                .map(|s| clip(s, MAX_TEXT))
                .unwrap_or_default(),
            cat_name: v
                .get("categoryName")
                .and_then(Value::as_str)
                .map(|s| clip(s, MAX_TEXT))
                .unwrap_or_default(),
            names: v
                .get("names")
                .and_then(Value::as_array)
                .map(|l| {
                    l.iter()
                        .take(MAX_VALUES)
                        .map(|x| x.as_str().map(|s| clip(s, MAX_TEXT)).unwrap_or_default())
                        .collect()
                })
                .unwrap_or_default(),
            facets: v
                .get("facets")
                .and_then(Value::as_array)
                .map(|l| l.iter().take(MAX_ROWS).map(cat_from_json).collect())
                .unwrap_or_default(),
            texts: some_texts(
                v.get("values")
                    .and_then(Value::as_array)
                    .map(|l| {
                        l.iter()
                            .take(MAX_VALUES)
                            .map(|c| {
                                c.as_array()
                                    .map(|r| r.iter().take(MAX_ROWS).map(text_cell).collect())
                                    .unwrap_or_default()
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            ),
            legend_first: crate::chart_pack::table::whole(v.get("legendFirst"), MAX_ROWS, 0),
            formats: some_texts(
                v.get("formats")
                    .and_then(Value::as_array)
                    .map(|l| {
                        l.iter()
                            .take(MAX_VALUES)
                            .map(|c| {
                                c.as_array()
                                    .map(|r| r.iter().take(MAX_ROWS).map(text_cell).collect())
                                    .unwrap_or_default()
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            ),
            facet_format: format_of(v.get("facetFormat").and_then(Value::as_str).unwrap_or("")),
            value_formats: v
                .get("valueFormats")
                .and_then(Value::as_array)
                .map(|l| {
                    let of = |f: &Value| format_of(f.as_str().unwrap_or(""));
                    l.iter().take(MAX_VALUES).map(of).collect()
                })
                .unwrap_or_default(),
            unread: crate::cuts::unread_of(v, given, MAX_ROWS),
        }
    }

    /// Value `v`, `k` at row `i`, written with its own format string, else with its measure's; `None` without one.
    fn own_text(&self, k: usize, i: usize, v: f64) -> Option<String> {
        let own = self.formats.get(k).and_then(|c| c.get(i)?.as_deref());
        own.and_then(|f| crate::bvis::number_text(v, f, &self.lang))
            .or_else(|| crate::bvis::number_text(v, self.format(k), &self.lang))
    }

    /// The format string of value column `k` ("": none).
    fn format(&self, k: usize) -> &str {
        self.value_formats.get(k).map_or("", String::as_str)
    }

    /// The unit of the measures `of`, for their axis: the one they all have, else none.
    fn unit_of(&self, of: impl Iterator<Item = usize>) -> FormatUnit {
        let mut all = of.map(|k| FormatUnit::of(self.format(k), &self.lang));
        let first = all.next().unwrap_or_default();
        if all.all(|u| u == first) {
            first
        } else {
            FormatUnit::default()
        }
    }

    /// The text of value `k` at row `i` when it is not a number.
    fn text(&self, k: usize, i: usize) -> Option<&str> {
        self.texts.get(k)?.get(i)?.as_deref()
    }

    fn rows(&self) -> usize {
        self.values
            .iter()
            .map(Vec::len)
            .fold(self.cats.len(), usize::max)
            .min(MAX_ROWS)
    }

    fn value(&self, k: usize, i: usize) -> Option<f64> {
        self.values
            .get(k)?
            .get(i)
            .copied()
            .flatten()
            .filter(|x| x.is_finite())
    }

    /// The place that gives row `i`'s category its colour.
    fn tint(&self, i: usize) -> usize {
        self.tints.get(i).copied().unwrap_or(i)
    }

    /// Whether another visual's selection highlights this one.
    fn highlighted(&self) -> bool {
        !self.highlights.is_empty()
    }

    /// The highlighted part of value `k` at row `i` (none: not highlighted).
    fn highlight(&self, k: usize, i: usize) -> Option<f64> {
        self.highlights
            .get(k)?
            .get(i)
            .copied()
            .flatten()
            .filter(|x| x.is_finite())
    }

    /// Whether row `i`'s marks are drawn dimmed: the visual is highlighted and no value of the
    /// row is.
    fn faded(&self, i: usize) -> bool {
        self.highlighted() && !(0..self.highlights.len()).any(|k| self.highlight(k, i).is_some())
    }
}

fn cat_from_json(v: &Value) -> Cat {
    match v {
        Value::Number(n) => n.as_f64().map_or(Cat::Text(String::new()), Cat::Num),
        Value::Object(o) => o
            .get("date")
            .and_then(Value::as_str)
            .and_then(parse_iso)
            .map_or(Cat::Text(String::new()), Cat::Date),
        Value::String(s) => Cat::Text(s.clone()),
        Value::Bool(b) => Cat::Text(b.to_string()),
        _ => Cat::Text(String::new()),
    }
}

fn num_cell(v: &Value) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite())
}

/// The data of a visual's snapshot dataset: the first column of the `category` role (else the
/// first column that is not a measure) and the columns of the `values` role (else the measures).
pub(crate) fn data_of(ds: &Dataset, lang: &str) -> SpecData {
    let is_measure = |k: &str| k == "measure" || k == "aggregation";
    let cat = ds
        .cols
        .iter()
        .position(|c| c.role.eq_ignore_ascii_case("category"))
        .or_else(|| {
            ds.cols
                .iter()
                .position(|c| !is_measure(&c.kind) && !c.role.eq_ignore_ascii_case("facet"))
        });
    let mut vals: Vec<usize> = ds
        .cols
        .iter()
        .enumerate()
        .filter(|(_, c)| c.role.eq_ignore_ascii_case("values"))
        .map(|(i, _)| i)
        .collect();
    if vals.is_empty() {
        vals = (0..ds.cols.len())
            .filter(|i| {
                Some(*i) != cat
                    && ds
                        .cols
                        .get(*i)
                        .is_none_or(|c| !c.role.eq_ignore_ascii_case("facet"))
            })
            .collect();
    }
    let facet = ds.cols.iter().position(|c| c.role.eq_ignore_ascii_case("facet"));
    let rows = ds.rows.iter().take(MAX_ROWS);
    let column = |at: Option<usize>| -> Vec<Cat> {
        let Some(c) = at else {
            return Vec::new();
        };
        let date = ds.cols.get(c).is_some_and(|c| c.is_date());
        rows.clone()
            .map(|r| match r.get(c) {
                Some(Value::String(s)) if date => {
                    parse_iso(s).map_or_else(|| Cat::Text(s.clone()), Cat::Date)
                }
                None | Some(Value::Null) => Cat::Text(crate::visual_words::word(lang, "(Blank)").to_string()),
                Some(v) => cat_from_json(v),
            })
            .collect()
    };
    let cats = column(cat);
    let facets = column(facet);
    let values = vals
        .iter()
        .take(MAX_VALUES)
        .map(|k| rows.clone().map(|r| r.get(*k).and_then(num_cell)).collect())
        .collect();
    let texts = some_texts(
        vals.iter()
            .take(MAX_VALUES)
            .map(|k| rows.clone().map(|r| r.get(*k).and_then(text_cell)).collect())
            .collect(),
    );
    let highlights = match &ds.hl {
        Some(h) => vals
            .iter()
            .take(MAX_VALUES)
            .map(|k| {
                (0..ds.rows.len().min(MAX_ROWS))
                    .map(|r| h.get(r).and_then(|x| x.get(*k)).and_then(num_cell))
                    .collect()
            })
            .collect(),
        None => Vec::new(),
    };
    SpecData {
        tags: None,
        cats,
        values,
        highlights,
        tints: Vec::new(),
        cat_format: format_of(cat.and_then(|c| ds.cols.get(c)).map_or("", |c| c.fmt.as_str())),
        lang: lang_of(lang),
        locale: String::new(),
        cat_name: cat
            .and_then(|c| ds.cols.get(c))
            .map(|c| clip(&c.name, MAX_TEXT))
            .unwrap_or_default(),
        names: vals
            .iter()
            .take(MAX_VALUES)
            .map(|k| {
                ds.cols
                    .get(*k)
                    .map(|c| clip(&c.name, MAX_TEXT))
                    .unwrap_or_default()
            })
            .collect(),
        facets,
        texts,
        legend_first: 0,
        formats: some_texts(
            vals.iter()
                .take(MAX_VALUES)
                .map(|k| {
                    let own = ds.cols.get(*k).is_some_and(crate::data::Col::has_own_formats);
                    (0..if own { ds.rows.len().min(MAX_ROWS) } else { 0 })
                        .map(|r| ds.cf(r, *k).map(|f| format_of(&f.fmt)).filter(|f| !f.is_empty()))
                        .collect()
                })
                .collect(),
        ),
        facet_format: format_of(facet.and_then(|c| ds.cols.get(c)).map_or("", |c| c.fmt.as_str())),
        value_formats: vals
            .iter()
            .take(MAX_VALUES)
            .map(|k| ds.cols.get(*k).map(|c| format_of(&c.fmt)).unwrap_or_default())
            .collect(),
        unread: crate::cuts::unread_of(
            &json!({"unread": crate::cuts::unread_value(ds)}),
            ds.rows.len(),
            MAX_ROWS,
        ),
    }
}

/// What `spec` leaves out of `data`: the rows past the first ones, and what its notice line says;
/// `left`: the small multiples without room.
fn cuts_of(spec: &Spec, data: &SpecData, left: usize) -> crate::cuts::Cuts {
    let mut cuts = crate::cuts::Cuts::default();
    let hidden = resolve(spec, data, &[]).1;
    if hidden > 0 {
        let of = data.values.len().min(MAX_VALUES);
        cuts.drawn(
            "{0} of {1} measures not drawn: the spec does not read them",
            &[hidden, of],
        );
    }
    let mut panels: Vec<&Cat> = Vec::new();
    for c in &data.facets {
        if !panels.contains(&c) {
            panels.push(c);
        }
    }
    let left = left.max(panels.len().saturating_sub(MAX_PANELS));
    if left > 0 {
        cuts.drawn(
            "{0} of {1} small multiples not drawn: at most {2}",
            &[left, panels.len(), panels.len().saturating_sub(left)],
        );
    }
    if data.rows() == 0 {
        cuts.nothing(false);
    }
    if let Some((read, all)) = data.unread {
        cuts.rows(read, all);
    }
    cuts
}

/// Whether some of `spec`'s marks are of the data's rows, not a rule or a band that stands alone.
fn of_rows(spec: &Spec) -> bool {
    spec.marks
        .iter()
        .any(|m| !matches!(m.kind, MarkType::Rule | MarkType::Rect))
}

/// Whether none of `data`'s measures has a value: a drawing without a mark (`hits`) is then one of
/// nothing.
fn blank(spec: &Spec, data: &SpecData, hits: &[Hit]) -> bool {
    hits.is_empty()
        && of_rows(spec)
        && data.rows() > 0
        && !data.values.is_empty()
        && data.values.iter().flatten().all(Option::is_none)
        && data.texts.iter().flatten().all(Option::is_none)
}

/// A format string as the layout reads it (its first 200 characters).
fn format_of(f: &str) -> String {
    f.chars().take(200).collect()
}

/// The labels' language ([`crate::visual_words::lang_of`]).
fn lang_of(lang: &str) -> String {
    crate::visual_words::lang_of(lang).to_string()
}

// ---------------------------------------------------------------------------------------------
// Numbers, dates and text (the same in spec.ts)
// ---------------------------------------------------------------------------------------------

/// `v` rounded to 0.01 (half up), as the primitives carry it.
pub fn r2(v: f64) -> f64 {
    (v * 100.0 + 0.5).floor() / 100.0
}

/// `v` with `d` decimals, half away from zero, thousands separated by `,`.
pub fn fmt_fixed(v: f64, d: u32) -> String {
    if !v.is_finite() {
        return String::new();
    }
    let d = d.min(6);
    let scale = 10f64.powf(f64::from(d));
    let a = (v.abs() * scale + 0.5).floor();
    if a > 9.0e15 {
        return "#".into();
    }
    let r = a as u64;
    let s = 10u64.pow(d);
    let int = (r / s).to_string();
    let mut out = String::new();
    if v < 0.0 && r != 0 {
        out.push('-');
    }
    let len = int.len();
    for (i, ch) in int.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if d > 0 {
        let frac = (r % s).to_string();
        out.push('.');
        for _ in frac.len()..(d as usize) {
            out.push('0');
        }
        out.push_str(&frac);
    }
    out
}

/// `v` with no decimals when it is whole, else 2.
pub fn fmt_auto(v: f64) -> String {
    let d = if (v - v.floor()).abs() < 1e-9 { 0 } else { 2 };
    fmt_fixed(v, d)
}

/// `s` (written by [`fmt_fixed`]) with the culture's marks: `1 000,5` in French (a no-break
/// space), unchanged in English.
pub fn local_num(s: &str, lang: &str) -> String {
    crate::visual_words::local_marks(s, lang)
}

/// The display unit an automatic setting takes for values up to `max_abs`.
pub fn auto_unit(max_abs: f64) -> f64 {
    if max_abs >= 1e12 {
        1e12
    } else if max_abs >= 1e9 {
        1e9
    } else if max_abs >= 1e6 {
        1e6
    } else if max_abs >= 1e3 {
        1e3
    } else {
        1.0
    }
}

/// The unit drawn for setting `units` (none: none, 0: automatic from `max_abs`).
pub fn unit_of(units: Option<f64>, max_abs: f64) -> f64 {
    match units {
        None => 1.0,
        Some(0.0) => auto_unit(max_abs),
        Some(u) => u,
    }
}

/// `v` in unit `u` with `d` decimals (none: none for whole numbers, else 2), in the culture of
/// `lang`, with the unit's suffix.
pub fn num_text(v: f64, d: Option<u32>, u: f64, lang: &str) -> String {
    let x = if u > 1.0 { v / u } else { v };
    let s = local_num(
        &match d {
            Some(d) => fmt_fixed(x, d),
            None => fmt_auto(x),
        },
        lang,
    );
    let units = &crate::visual_words::culture_of(lang).display.units;
    let suffix = [1e3, 1e6, 1e9, 1e12]
        .iter()
        .position(|x| *x == u)
        .and_then(|i| units.get(i))
        .copied()
        .unwrap_or("");
    format!("{s}{suffix}")
}

/// The decimals tick labels need for a step.
pub(crate) fn tick_decimals(step: f64) -> u32 {
    if step >= 1.0 || step <= 0.0 {
        0
    } else {
        (-step.log10() - 1e-9).ceil().clamp(0.0, 6.0) as u32
    }
}

/// Days since 1970-01-01 of a proleptic Gregorian date.
pub(crate) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub(crate) fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn digits(s: &str, n: usize) -> Option<i64> {
    (s.len() == n && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

/// `YYYY-MM-DD`, optionally with `THH:MM[:SS[.fff]]` and a zone suffix (ignored), as
/// milliseconds since 1970-01-01.
pub fn parse_iso(s: &str) -> Option<f64> {
    let s = s.trim();
    if s.len() > 40 || !s.is_ascii() {
        return None;
    }
    let (date, time) = match s.find(['T', ' ']) {
        Some(i) => (s.get(..i)?, s.get(i + 1..)?),
        None => (s, ""),
    };
    let mut dp = date.split('-');
    let y = digits(dp.next()?, 4)?;
    let m = digits(dp.next()?, 2)?;
    let d = digits(dp.next()?, 2)?;
    if dp.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let time = time.trim_end_matches('Z');
    let time = match time.find(['+', '-']) {
        Some(i) => time.get(..i)?,
        None => time,
    };
    let (mut hh, mut mi, mut ss, mut ms) = (0i64, 0i64, 0i64, 0i64);
    if !time.is_empty() {
        let (hms, frac) = match time.split_once('.') {
            Some((a, b)) => (a, Some(b)),
            None => (time, None),
        };
        let mut tp = hms.split(':');
        hh = digits(tp.next()?, 2)?;
        mi = digits(tp.next()?, 2)?;
        if let Some(x) = tp.next() {
            ss = digits(x, 2)?;
        }
        if tp.next().is_some() || hh > 23 || mi > 59 || ss > 59 {
            return None;
        }
        if let Some(f) = frac {
            if f.is_empty() || f.len() > 9 || !f.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let three: String = f.chars().chain("00".chars()).take(3).collect();
            ms = three.parse().ok()?;
        }
    }
    let days = days_from_civil(y, m, d);
    Some(days as f64 * MS_PER_DAY + (hh * 3_600_000 + mi * 60_000 + ss * 1000 + ms) as f64)
}

/// `YYYY-MM-DD`, with ` HH:MM` when `time`.
pub fn date_text(ms: f64, time: bool) -> String {
    if !ms.is_finite() {
        return String::new();
    }
    let ms = ms.clamp(-8.64e15, 8.64e15);
    let days = (ms / MS_PER_DAY).floor();
    let (y, m, d) = civil_from_days(days as i64);
    let mut out = format!("{y:04}-{m:02}-{d:02}");
    if time {
        let rem = ms - days * MS_PER_DAY;
        let h = (rem / 3_600_000.0).floor();
        let mi = ((rem - h * 3_600_000.0) / 60_000.0).floor();
        out.push_str(&format!(" {:02}:{:02}", h as i64, mi as i64));
    }
    out
}

pub(crate) fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let mut out: String = s.chars().take(n.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// A text's estimated width (no font is measured, so both drawers agree).
pub(crate) fn est(s: &str, size: f64) -> f64 {
    crate::look::width_units(s) as f64 * size * 0.55
}

/// The centre of a centred text moved so its estimated width stays within `[0, w]` (the first
/// and last x tick labels; a text wider than the visual starts at 0).
pub(crate) fn inside(x: f64, s: &str, size: f64, w: f64) -> f64 {
    let half = est(s, size) / 2.0;
    x.min(w - half).max(half)
}

fn cat_text(c: Option<&Cat>) -> String {
    match c {
        Some(Cat::Text(s)) => s.clone(),
        Some(Cat::Num(n)) => fmt_auto(*n),
        Some(Cat::Date(ms)) => date_text(*ms, (*ms / MS_PER_DAY).floor() * MS_PER_DAY != *ms),
        None => String::new(),
    }
}

/// A category as a label: a date or a number written with the category's format string (`date_label`),
/// else as [`cat_text`] writes it.
fn cat_label(d: &SpecData, i: usize) -> String {
    label_in(d.cats.get(i), &d.cat_format, &d.lang)
}

/// Value `c` of a column whose format string is `f`, as a label.
fn label_in(c: Option<&Cat>, f: &str, lang: &str) -> String {
    let written = match c {
        Some(Cat::Date(ms)) => crate::fmt::date_label(*ms, f, lang),
        Some(Cat::Num(n)) => {
            crate::bvis::number_text(*n, f, lang).or_else(|| Some(local_num(&fmt_auto(*n), lang)))
        }
        _ => None,
    };
    written.unwrap_or_else(|| cat_text(c))
}

/// [`cat_label`] with the tag of its icon.
fn cat_name(d: &SpecData, i: usize) -> String {
    let label = cat_label(d, i);
    match (&d.tags, d.cats.get(i)) {
        (Some(t), Some(Cat::Text(s))) => t.on(s, label),
        _ => label,
    }
}

fn hex(c: &str) -> (f64, f64, f64) {
    let p = |i: usize| {
        c.get(i..i + 2)
            .and_then(|h| u8::from_str_radix(h, 16).ok())
            .map_or(0.0, f64::from)
    };
    (p(1), p(3), p(5))
}

fn lerp_color(a: &str, b: &str, t: f64) -> String {
    let (a, b) = (hex(a), hex(b));
    let ch = |x: f64, y: f64| (x + (y - x) * t + 0.5).floor().clamp(0.0, 255.0) as u8;
    format!("#{:02X}{:02X}{:02X}", ch(a.0, b.0), ch(a.1, b.1), ch(a.2, b.2))
}

// ---------------------------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------------------------

/// A drawing primitive, in the visual's pixels (origin top left).
#[derive(Debug, Clone, PartialEq)]
pub enum Prim {
    Rect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        fill: String,
        opacity: f64,
        /// Rounded corners, gradient, edge and shadow (BIcraft's look, `crate::look`).
        deco: Deco,
    },
    Line {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        stroke: String,
        width: f64,
        ink: Ink,
        /// The dashes an identity draws an axis with: drawn, left out.
        dash: Option<(f64, f64)>,
    },
    Path {
        points: Vec<(f64, f64)>,
        stroke: String,
        width: f64,
        /// What it stands for in high contrast (no part of the golden form).
        ink: Ink,
    },
    Poly {
        points: Vec<(f64, f64)>,
        fill: String,
        opacity: f64,
        ink: Ink,
        /// What it is, and what an identity adds to it.
        deco: Deco,
    },
    /// Shapes of many outlines each (what an odd number of them holds is filled), painted one over the
    /// other and cut together at `clip` when it has outlines: the empty tiles of a map, its halo. It
    /// stands for no value: high contrast draws outlines, and nothing of what is cut.
    Bands {
        bands: Vec<(String, Vec<Outline>)>,
        clip: Vec<Outline>,
    },
    Circle {
        cx: f64,
        cy: f64,
        r: f64,
        fill: String,
        opacity: f64,
        deco: Deco,
    },
    /// An icon in a square of `side` pixels, stroked with round ends (`crate::value_icons`).
    Icon {
        x: f64,
        y: f64,
        side: f64,
        /// Its path on a 24-unit grid.
        art: std::sync::Arc<str>,
        stroke: String,
        /// Only this part of it is drawn, from this side (`b`, `t`, `l`, `r`).
        cut: Option<(&'static str, f64)>,
    },
    Text {
        x: f64,
        y: f64,
        text: String,
        size: f64,
        fill: String,
        /// `start`, `middle` or `end`.
        anchor: &'static str,
        /// Degrees (`-90`: read bottom to top).
        rotate: f64,
        /// The font weight (400 regular).
        weight: u16,
        /// The family, italic and underline the text settings give (default: none).
        font: TextFont,
    },
}

/// A closed outline.
pub type Outline = Vec<(f64, f64)>;

/// Every point of a primitive's bands and of what cuts them.
fn band_points<'a>(
    bands: &'a mut [(String, Vec<Outline>)],
    clip: &'a mut [Outline],
) -> impl Iterator<Item = &'a mut (f64, f64)> {
    let rings = bands.iter_mut().flat_map(|b| b.1.iter_mut());
    rings.chain(clip.iter_mut()).flatten()
}

/// What a text element's settings add to a text primitive (docs/formats/spec-visual.md "Text");
/// the default adds nothing. The golden form writes only what is set.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextFont {
    /// A CSS family list (empty: the visual's own).
    pub family: String,
    pub italic: bool,
    pub underline: bool,
    /// The colour drawn around the letters, for a text over a map (empty: none).
    pub halo: String,
    /// Pixels between two letters besides the font's own, and its figures (`old`, `lining`; empty:
    /// the font's own): a visual identity's (`crate::identity`).
    pub spacing: f64,
    pub figures: &'static str,
    /// The colour of the plate that parts it from the pattern under it (empty: none).
    pub plate: String,
    /// It writes a value (no part of the golden form).
    pub value: bool,
    /// Its weight is the visual's own setting (no part of the golden form).
    pub own: bool,
    /// Its colour is the visual's own setting (no part of the golden form).
    pub inked: bool,
}

/// What BIcraft's look adds to a rectangle or a circle (docs/formats/visual-look.md); the
/// default adds nothing. The golden form writes only what is set.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Deco {
    /// Corner radius (0: square).
    pub rx: f64,
    /// The side left square (`b`, `t`, `l`, `r`; empty: every corner rounded).
    pub sq: &'static str,
    /// The top colour of a vertical gradient down to the fill (empty: a plain fill).
    pub grad: String,
    /// An edge drawn over the fill, and its width (empty: none).
    pub stroke: String,
    pub sw: f64,
    /// A soft shadow's size in pixels (0: none).
    pub shadow: f64,
    /// What the shape is besides a mark (empty: a mark): `card`, the surface behind a plot, or
    /// `pill`, a value label's chip. High contrast leaves both out (the TypeScript draws them
    /// as outlines over the background).
    pub role: &'static str,
    /// What the mark stands for in high contrast (no part of the golden form).
    pub ink: Ink,
    /// What the shape is to a visual identity (`crate::identity`), whether its outline is the
    /// visual's own setting, and whether it stands out (no part of the golden form).
    pub mark: identity::Mark,
    pub own: bool,
    pub lit: bool,
    /// The value whose motif it takes (`crate::motif`).
    pub motif: Option<std::sync::Arc<str>>,
    /// What an identity adds.
    pub worn: Option<Box<Worn>>,
    /// The first point of a polygon's hole, a second outline after the first (0: none), so that no edge joins them.
    pub hole: usize,
}

impl Deco {
    /// Whether it adds an edge, and nothing else outside high contrast.
    fn is_edge_alone(&self) -> bool {
        self.role.is_empty()
            && self.grad.is_empty()
            && self.shadow <= 0.0
            && self
                .worn
                .as_ref()
                .is_none_or(|w| w.pic.is_none() && w.pat.is_none() && w.cast.is_none())
    }

    /// Whether it adds nothing outside high contrast.
    fn plain(&self) -> bool {
        *self
            == Deco {
                ink: self.ink,
                mark: self.mark,
                own: self.own,
                lit: self.lit,
                motif: self.motif.clone(),
                ..Deco::default()
            }
    }

    fn add_to(&self, o: &mut Value) {
        let Some(m) = o.as_object_mut() else {
            return;
        };
        let slant = self.worn.as_ref().is_some_and(|w| w.slant > 0.0);
        if self.rx > 0.0 || slant {
            if self.rx > 0.0 {
                m.insert("rx".into(), json!(self.rx));
            }
            if !self.sq.is_empty() {
                m.insert("sq".into(), json!(self.sq));
            }
        }
        if !self.grad.is_empty() {
            m.insert("grad".into(), json!(self.grad));
        }
        if !self.stroke.is_empty() {
            m.insert("stroke".into(), json!(self.stroke));
            m.insert("sw".into(), json!(self.sw));
        }
        if self.shadow > 0.0 {
            m.insert("shadow".into(), json!(self.shadow));
        }
        if !self.role.is_empty() {
            m.insert("role".into(), json!(self.role));
        }
        if let Some(w) = &self.worn {
            w.add_to(m);
        }
        if self.hole > 0 {
            m.insert("hole".into(), json!(self.hole));
        }
    }
}

impl Prim {
    /// The primitive moved by (`dx`, `dy`) (a small multiple into its place in the grid).
    pub(crate) fn shifted(mut self, dx: f64, dy: f64) -> Prim {
        let mv = |v: &mut f64, d: f64| *v = r2(*v + d);
        match &mut self {
            Prim::Rect { x, y, .. } | Prim::Text { x, y, .. } | Prim::Icon { x, y, .. } => {
                mv(x, dx);
                mv(y, dy);
            }
            Prim::Circle { cx, cy, .. } => {
                mv(cx, dx);
                mv(cy, dy);
            }
            Prim::Line { x1, y1, x2, y2, .. } => {
                mv(x1, dx);
                mv(y1, dy);
                mv(x2, dx);
                mv(y2, dy);
            }
            Prim::Path { points, .. } | Prim::Poly { points, .. } => {
                for (x, y) in points {
                    mv(x, dx);
                    mv(y, dy);
                }
            }
            Prim::Bands { bands, clip } => {
                for (x, y) in band_points(bands, clip) {
                    mv(x, dx);
                    mv(y, dy);
                }
            }
        }
        self
    }

    /// The primitive moved by `dx` in place, its other coordinates untouched.
    pub(crate) fn shift_x(&mut self, dx: f64) {
        let mv = |v: &mut f64| *v = r2(*v + dx);
        match self {
            Prim::Rect { x, .. }
            | Prim::Text { x, .. }
            | Prim::Icon { x, .. }
            | Prim::Circle { cx: x, .. } => mv(x),
            Prim::Line { x1, x2, .. } => {
                mv(x1);
                mv(x2);
            }
            Prim::Path { points, .. } | Prim::Poly { points, .. } => {
                for (x, _) in points {
                    mv(x);
                }
            }
            Prim::Bands { bands, clip } => band_points(bands, clip).for_each(|p| mv(&mut p.0)),
        }
    }

    /// The primitive moved down by `dy` in place, its other coordinates untouched.
    pub(crate) fn shift_y(&mut self, dy: f64) {
        let mv = |v: &mut f64| *v = r2(*v + dy);
        match self {
            Prim::Rect { y, .. }
            | Prim::Text { y, .. }
            | Prim::Icon { y, .. }
            | Prim::Circle { cy: y, .. } => mv(y),
            Prim::Line { y1, y2, .. } => {
                mv(y1);
                mv(y2);
            }
            Prim::Path { points, .. } | Prim::Poly { points, .. } => {
                for (_, y) in points {
                    mv(y);
                }
            }
            Prim::Bands { bands, clip } => band_points(bands, clip).for_each(|p| mv(&mut p.1)),
        }
    }

    /// The golden tests' form (spec.ts writes the same objects).
    pub fn json(&self) -> Value {
        let pts = |p: &[(f64, f64)]| Value::Array(p.iter().map(|(x, y)| json!([x, y])).collect());
        match self {
            Prim::Rect {
                x,
                y,
                w,
                h,
                fill,
                opacity,
                deco,
            } => {
                let mut o =
                    json!({"t": "rect", "x": x, "y": y, "w": w, "h": h, "fill": fill, "opacity": opacity});
                deco.add_to(&mut o);
                o
            }
            Prim::Line {
                x1,
                y1,
                x2,
                y2,
                stroke,
                width,
                dash,
                ..
            } => {
                let mut o = json!({"t": "line", "x1": x1, "y1": y1, "x2": x2, "y2": y2, "stroke": stroke, "width": width});
                if let Some((on, off)) = dash {
                    o["dash"] = json!(format!("{on} {off}"));
                }
                o
            }
            Prim::Path {
                points,
                stroke,
                width,
                ..
            } => {
                json!({"t": "path", "points": pts(points), "stroke": stroke, "width": width})
            }
            Prim::Poly {
                points,
                fill,
                opacity,
                deco,
                ..
            } => {
                let mut o = json!({"t": "poly", "points": pts(points), "fill": fill, "opacity": opacity});
                deco.add_to(&mut o);
                o
            }
            Prim::Bands { bands, clip } => {
                let rings = |l: &[Outline]| l.iter().map(|r| pts(r)).collect::<Vec<Value>>();
                let bands: Vec<Value> = bands
                    .iter()
                    .map(|(fill, l)| json!({"fill": fill, "rings": rings(l)}))
                    .collect();
                json!({"t": "bands", "bands": bands, "clip": rings(clip)})
            }
            Prim::Icon {
                x,
                y,
                side,
                art,
                stroke,
                cut,
            } => {
                let mut o =
                    json!({"t": "icon", "x": x, "y": y, "side": side, "art": &**art, "stroke": stroke});
                if let Some((from, part)) = cut {
                    o["cut"] = json!([from, part]);
                }
                o
            }
            Prim::Circle {
                cx,
                cy,
                r,
                fill,
                opacity,
                deco,
            } => {
                let mut o =
                    json!({"t": "circle", "cx": cx, "cy": cy, "r": r, "fill": fill, "opacity": opacity});
                deco.add_to(&mut o);
                o
            }
            Prim::Text {
                x,
                y,
                text,
                size,
                fill,
                anchor,
                rotate,
                weight,
                font,
            } => {
                let mut o = json!({"t": "text", "x": x, "y": y, "text": text, "size": size, "fill": fill, "anchor": anchor, "rotate": rotate});
                if let Some(m) = o.as_object_mut() {
                    if *weight != 400 {
                        m.insert("weight".into(), json!(weight));
                    }
                    if !font.family.is_empty() {
                        m.insert("family".into(), json!(font.family));
                    }
                    if font.italic {
                        m.insert("italic".into(), json!(true));
                    }
                    if font.underline {
                        m.insert("underline".into(), json!(true));
                    }
                    if !font.halo.is_empty() {
                        m.insert("halo".into(), json!(font.halo));
                    }
                    if font.spacing != 0.0 {
                        m.insert("spacing".into(), json!(font.spacing));
                    }
                    if !font.figures.is_empty() {
                        m.insert("figures".into(), json!(font.figures));
                    }
                    if !font.plate.is_empty() {
                        m.insert("plate".into(), json!(font.plate));
                    }
                }
                o
            }
        }
    }
}

/// A linear domain with its ticks.
#[derive(Debug, Clone)]
pub(crate) struct Domain {
    pub(crate) lo: f64,
    pub(crate) hi: f64,
    pub(crate) step: f64,
    pub(crate) ticks: Vec<f64>,
}

fn nice_step(raw: f64) -> f64 {
    if raw.is_nan() || raw <= 0.0 || !raw.is_finite() {
        return 1.0;
    }
    let p = 10f64.powf(raw.log10().floor());
    let f = raw / p;
    let m = if f <= 1.0 {
        1.0
    } else if f <= 2.0 {
        2.0
    } else if f <= 5.0 {
        5.0
    } else {
        10.0
    };
    m * p
}

pub(crate) fn domain(vals: &[f64], zero: bool, min: Option<f64>, max: Option<f64>, count: f64) -> Domain {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for v in vals {
        lo = lo.min(*v);
        hi = hi.max(*v);
    }
    if zero {
        lo = lo.min(0.0);
        hi = hi.max(0.0);
    }
    if !lo.is_finite() || !hi.is_finite() {
        lo = 0.0;
        hi = 1.0;
    }
    if let Some(m) = min {
        lo = m;
    }
    if let Some(m) = max {
        hi = m;
    }
    if hi < lo {
        std::mem::swap(&mut lo, &mut hi);
    }
    if hi == lo {
        if lo == 0.0 {
            hi = 1.0;
        } else {
            let d = lo.abs() * 0.1;
            lo -= d;
            hi += d;
        }
    }
    let step = nice_step((hi - lo) / count);
    if min.is_none() {
        lo = (lo / step).floor() * step;
    }
    if max.is_none() {
        hi = (hi / step).ceil() * step;
    }
    let k0 = (lo / step - 1e-9).ceil();
    let k1 = (hi / step + 1e-9).floor();
    let mut ticks = Vec::new();
    let mut k = k0;
    while k <= k1 && ticks.len() < MAX_TICKS {
        ticks.push(k * step);
        k += 1.0;
    }
    Domain { lo, hi, step, ticks }
}

/// Whether a value axis's labels, written in full, pass the 36 px beside the plot and the padding
/// before them: they are then written short (`10bn`).
fn too_wide(ticks: &[String], t: &TextSet, tick: f64) -> bool {
    let room = 40.0 * t.size / tick;
    ticks.iter().any(|s| est(s, t.size) > room)
}

/// `v` with `d` decimals and the unit its format says, in display units `units` (automatic from `max_abs`) unless the
/// format counts in percent or in thousands itself.
fn with_unit(
    unit: &FormatUnit,
    v: f64,
    d: Option<u32>,
    units: Option<f64>,
    max_abs: f64,
    lang: &str,
) -> String {
    let u = unit_of(units.filter(|_| !unit.counts()), max_abs);
    let s = num_text(unit.count(v), d, u, lang);
    // (without display units a number is alone but for its currency: that is how one drops `GWh`)
    if units == Some(1.0) && unit.worded() && !unit.counts() {
        s
    } else {
        unit.wrap(&s)
    }
}

/// The labels of the ticks of value axis `y`, in the display units and decimals of its text settings `set`, with the unit
/// of its measures; short (`10bn`) where they are too wide. `percent`: the axis of a 100 % stack.
fn value_ticks(
    y: &Domain,
    set: Option<&Value>,
    unit: &FormatUnit,
    percent: bool,
    lang: &str,
    t: &TextSet,
    tick: f64,
) -> Vec<String> {
    let get = |k: &str| set.and_then(|s| s.get(k));
    let units = get("units").and_then(Value::as_f64).filter(|_| !percent);
    let most = y.lo.abs().max(y.hi.abs());
    let u = unit_of(units.filter(|_| !unit.counts()), most);
    let d = get("decimals")
        .and_then(Value::as_u64)
        .and_then(|d| u32::try_from(d).ok())
        .unwrap_or_else(|| tick_decimals(unit.count(y.step) / u));
    let full = |v: &f64| {
        let s = with_unit(unit, *v, Some(d), units, most, lang);
        if percent { percent_text(s, lang) } else { s }
    };
    let all: Vec<String> = y.ticks.iter().map(full).collect();
    if percent || get("units").is_some() || !too_wide(&all, t, tick) {
        return all;
    }
    let short = |v: &f64| unit.wrap(&crate::chart_pack::compact(unit.count(*v), None, lang));
    y.ticks.iter().map(short).collect()
}

/// The measures of the marks of one value axis, the right one or the left.
fn measures_of(spec: &Spec, right: bool) -> impl Iterator<Item = usize> {
    spec.marks
        .iter()
        .filter(move |m| m.right == right)
        .flat_map(|m| [&m.y, &m.y2])
        .filter_map(|e| match e {
            Some(Enc::Field(Ref::Value(k))) => Some(*k),
            _ => None,
        })
}

/// The label of tick `v` of a linear x axis whose ticks are `step` apart: as the format of the category or of the
/// measures it is of writes it; `None` for a part of a whole number (2017.5 on an axis of years in `0`).
fn number_tick(spec: &Spec, data: &SpecData, v: f64, step: f64) -> Option<String> {
    let ends = || spec.marks.iter().flat_map(|m| [&m.x, &m.x2]);
    let of = ends().filter_map(|e| match e {
        Some(Enc::Field(Ref::Value(k))) => Some(*k),
        _ => None,
    });
    if ends().any(|e| matches!(e, Some(Enc::Field(Ref::Category))))
        && let Some(s) = crate::chart_pack::tick_as(v, &data.cat_format, &data.lang)
    {
        return Some(s).filter(|s| !s.is_empty());
    }
    let unit = data.unit_of(of);
    let d = tick_decimals(unit.count(step));
    Some(unit.wrap(&local_num(&fmt_fixed(unit.count(v), d), &data.lang)))
}

/// The plot area and the scales of one layout.
struct Frame<'a> {
    spec: &'a Spec,
    data: &'a SpecData,
    n: usize,
    left: f64,
    right: f64,
    top: f64,
    bottom: f64,
    y: Domain,
    x: Option<Domain>,
    look: crate::look::Look,
    /// The palette drawn with: the spec's, else the look's.
    pal: Vec<String>,
    /// The colours given by name.
    by_name: Named,
    /// By mark, a stacked mark's segment at each row: where it starts, its length and whether it
    /// is the outermost of its side (empty for a mark that is not stacked).
    stack: Vec<Vec<Seg>>,
}

impl Frame<'_> {
    fn ys(&self, v: f64) -> f64 {
        self.ys_in(&self.y, v)
    }

    /// `v`'s position, kept inside the axis.
    fn ys_kept(&self, v: f64) -> f64 {
        self.ys(v.clamp(self.y.lo, self.y.hi))
    }

    /// `v`'s position on domain `d` (the right axis's ticks).
    fn ys_in(&self, d: &Domain, v: f64) -> f64 {
        self.bottom - (v - d.lo) / (d.hi - d.lo) * (self.bottom - self.top)
    }

    fn xs(&self, v: f64) -> f64 {
        match &self.x {
            Some(d) => self.left + (v - d.lo) / (d.hi - d.lo) * (self.right - self.left),
            None => self.left,
        }
    }

    /// Row `i`'s band: its start and width.
    fn band(&self, i: usize) -> (f64, f64) {
        let step = (self.right - self.left) / self.n.max(1) as f64;
        let p = self.spec.x.padding;
        (self.left + step * i as f64 + step * p / 2.0, step * (1.0 - p))
    }

    fn band_of_text(&self, t: &str) -> Option<usize> {
        (0..self.n).find(|i| cat_text(self.data.cats.get(*i)) == t)
    }

    fn cat_num(&self, i: usize) -> Option<f64> {
        cat_num_of(self.spec, self.data, i)
    }

    /// An x encoding's value at row `i` on a linear or time scale.
    fn x_value(&self, e: &Enc, i: usize) -> Option<f64> {
        x_value_of(self.spec, self.data, e, i)
    }

    /// An x encoding's position at row `i` (a band's middle on the band scale).
    fn x_pos(&self, e: &Enc, i: usize) -> Option<f64> {
        if self.spec.x.scale == ScaleKind::Band {
            let row = match e {
                Enc::Text(t) => self.band_of_text(t)?,
                _ => i,
            };
            let (x0, bw) = self.band(row);
            return Some(x0 + bw / 2.0);
        }
        self.x_value(e, i).map(|v| self.xs(v))
    }

    /// Whether encoding `e` reads a text value at row `i`.
    fn text_at(&self, e: &Enc, i: usize) -> bool {
        matches!(e, Enc::Field(Ref::Value(k)) if self.data.text(*k, i).is_some())
    }

    fn y_value(&self, e: &Enc, i: usize) -> Option<f64> {
        match e {
            Enc::Field(Ref::Value(k)) => self.data.value(*k, i),
            Enc::Num(v) => Some(*v),
            _ => None,
        }
    }

    /// Stacked mark `mi`'s segment at row `i`.
    fn stack_at(&self, mi: usize, i: usize) -> Option<Seg> {
        self.stack.get(mi)?.get(i).copied()
    }

    /// Where the stack of `mi`'s kind has come to at row `i` before mark `mi`, on the rises or
    /// (`below`) under the falls.
    fn side_total(&self, mi: usize, i: usize, below: bool) -> f64 {
        let kind = self.spec.marks.get(mi).map(|m| m.kind);
        self.spec
            .marks
            .iter()
            .zip(&self.stack)
            .take(mi)
            .filter(|(m, _)| Some(m.kind) == kind)
            .filter_map(|(_, s)| s.get(i))
            .map(|s| s.1)
            .filter(|len| (*len < 0.0) == below)
            .sum()
    }

    /// The baseline of a bar, area or rect: `y2`, else 0, inside the domain.
    fn base(&self, m: &Mark, i: usize) -> f64 {
        let v = m.y2.as_ref().and_then(|e| self.y_value(e, i)).unwrap_or(0.0);
        self.ys(v.clamp(self.y.lo, self.y.hi))
    }

    fn ref_value(&self, r: Ref, i: usize) -> Option<f64> {
        match r {
            Ref::Value(k) => self.data.value(k, i),
            Ref::Category => self.cat_num(i),
        }
    }

    /// Where a value lies between the smallest and largest of a field. When they are equal, 1: one category of 40 is the
    /// most there is; but 0 where they are all zero, as a grid without a risk is not the worst one (G534).
    fn t_of(&self, r: Ref, i: usize) -> Option<f64> {
        let v = self.ref_value(r, i)?;
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for j in 0..self.n {
            if let Some(x) = self.ref_value(r, j) {
                lo = lo.min(x);
                hi = hi.max(x);
            }
        }
        Some(match hi > lo {
            true => (v - lo) / (hi - lo),
            false if hi == 0.0 => 0.0,
            false => 1.0,
        })
    }

    fn palette(&self, i: usize) -> String {
        let p = &self.pal;
        p.get(i % p.len().max(1))
            .cloned()
            .unwrap_or_else(|| TEXT.to_string())
    }

    fn mark_color(&self, m: &Mark, mi: usize) -> String {
        match &m.color {
            Some(Color::Fixed(c)) => c.clone(),
            _ => self.palette(mi),
        }
    }

    fn color_at(&self, m: &Mark, mi: usize, i: usize) -> String {
        match &m.color {
            Some(Color::Fixed(c)) => c.clone(),
            Some(Color::ByCategory) => self
                .by_name
                .ink(&cat_name(self.data, i), self.palette(self.data.tint(i))),
            Some(Color::ByValue(r, a, b)) => match self.t_of(*r, i) {
                Some(t) => lerp_color(a, b, t),
                None => a.clone(),
            },
            None => self.palette(mi),
        }
    }

    fn size_at(&self, m: &Mark, i: usize, default: f64) -> f64 {
        match &m.size {
            Some(Size::Fixed(v)) => *v,
            Some(Size::ByValue(r, a, b)) => match self.t_of(*r, i) {
                Some(t) => a + t * (b - a),
                None => *a,
            },
            None => default,
        }
    }

    fn label_text(&self, m: &Mark, i: usize) -> Option<String> {
        match m.label? {
            Ref::Category => Some(cat_name(self.data, i)).filter(|s| !s.is_empty()),
            Ref::Value(k) => {
                // a text value (a measure returning text) is its own label
                let Some(v) = self.data.value(k, i) else {
                    return self.data.text(k, i).map(str::to_string);
                };
                // the text settings' display units and decimals over the mark's decimals
                let t = self.spec.text.get("labels");
                let units = t.and_then(|t| t.get("units")).and_then(Value::as_f64);
                let max_abs = if units == Some(0.0) {
                    (0..self.n)
                        .filter_map(|j| self.data.value(k, j))
                        .fold(0.0, |a: f64, x| a.max(x.abs()))
                } else {
                    0.0
                };
                let d = t
                    .and_then(|t| t.get("decimals"))
                    .and_then(Value::as_u64)
                    .and_then(|d| u32::try_from(d).ok())
                    .or(m.decimals);
                if units.is_none()
                    && d.is_none()
                    && let Some(s) = self.data.own_text(k, i, v)
                {
                    return Some(s);
                }
                if units.is_none() && d.is_none() {
                    return Some(local_num(&fmt_auto(v), &self.data.lang));
                }
                let (lang, unit) = (&self.data.lang, self.data.unit_of(std::iter::once(k)));
                Some(if unit.counts() && d.is_none() {
                    crate::bvis::number_text(v, self.data.format(k), lang).unwrap_or_default()
                } else {
                    with_unit(&unit, v, d, units, max_abs, lang)
                })
            }
        }
    }
}

pub(crate) fn text(
    x: f64,
    y: f64,
    s: String,
    size: f64,
    fill: &str,
    anchor: &'static str,
    rotate: f64,
) -> Prim {
    Prim::Text {
        x: r2(x),
        y: r2(y),
        text: s,
        size,
        fill: fill.to_string(),
        anchor,
        rotate,
        weight: 400,
        font: TextFont::default(),
    }
}

pub(crate) fn line(x1: f64, y1: f64, x2: f64, y2: f64, stroke: &str, width: f64) -> Prim {
    Prim::Line {
        x1: r2(x1),
        y1: r2(y1),
        x2: r2(x2),
        y2: r2(y2),
        stroke: stroke.to_string(),
        width: r2(width),
        ink: Ink::Plain,
        dash: None,
    }
}

/// Lays out `spec` over `data` in a `w`×`h` visual (docs/formats/spec-visual.md "Layout"),
/// without a report theme.
pub fn layout(spec: &Spec, data: &SpecData, w: f64, h: f64) -> Vec<Prim> {
    layout_themed(spec, data, w, h, &crate::look::theme_json(&[]))
}

/// A data point a layout drew (the TypeScript's `Hit`): data row `row` is primitive `prim`, or
/// (`prim` `None`) the point `at` of a line or an area; `label`: its value label.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub row: usize,
    pub prim: Option<usize>,
    pub at: Option<(f64, f64)>,
    pub label: bool,
    /// Drawn dimmed: another visual's selection highlights none of the row's values (a bar
    /// draws its highlighted part instead).
    pub fade: bool,
    /// Of a line or an area: its colour and how far its plot reaches from the point.
    pub(crate) line: Option<LineAt>,
}

/// The line a point is on.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LineAt {
    color: String,
    /// The plot's left, top, right and bottom edges, from the point.
    reach: [f64; 4],
}

/// [`layout`] in a report whose theme (`{colors, background?}`) gives the data colours and
/// the surface.
pub fn layout_themed(spec: &Spec, data: &SpecData, w: f64, h: f64, theme: &Value) -> Vec<Prim> {
    layout_hits(spec, data, w, h, theme).0
}

/// Most marks once every bound measure is drawn as its own series ("Series" in spec-visual.md).
const MAX_SERIES_MARKS: usize = 64;

/// A text element's drawing settings: the spec's `text` over the look's defaults.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TextSet {
    pub(crate) size: f64,
    pub(crate) family: String,
    pub(crate) color: String,
    pub(crate) bold: Option<bool>,
    pub(crate) italic: bool,
    pub(crate) underline: bool,
    /// It writes the values.
    pub(crate) value: bool,
}

/// The settings of text element `part` (`labels`, `x`, `y`, `xTitle`, `yTitle`, `legend`),
/// `size` and `color` by default.
pub(crate) fn text_set(spec: &Spec, part: &str, size: f64, color: &str) -> TextSet {
    let o = spec.text.get(part);
    let get = |k: &str| o.and_then(|o| o.get(k));
    TextSet {
        size: get("size").and_then(Value::as_f64).unwrap_or(size),
        family: get("family").and_then(Value::as_str).unwrap_or("").to_string(),
        color: get("color").and_then(Value::as_str).unwrap_or(color).to_string(),
        bold: get("bold").and_then(Value::as_bool),
        italic: get("italic").and_then(Value::as_bool) == Some(true),
        underline: get("underline").and_then(Value::as_bool) == Some(true),
        value: part == "labels",
    }
}

/// `p` (a text primitive) with the font of `t`: its weight when bold is set, its family, italic
/// and underline when set.
pub(crate) fn styled(mut p: Prim, t: &TextSet) -> Prim {
    if let Prim::Text { weight, font, .. } = &mut p {
        font.value = t.value;
        font.own = t.bold.is_some();
        match t.bold {
            Some(true) => *weight = 700,
            Some(false) => *weight = 400,
            None => {}
        }
        if !t.family.is_empty() {
            font.family.clone_from(&t.family);
        }
        if t.italic {
            font.italic = true;
        }
        if t.underline {
            font.underline = true;
        }
    }
    p
}

/// A text element's settings as BIcraft's other visuals take them
/// (docs/formats/bicraft-visuals-format-gaps.md; `spec.ts` `TextOpts`): the font of
/// [`TextSet`], whether the colour was set (else the layout keeps its own ink), the show switch
/// (none: the visual's own default), and the display units and decimals (none: not set).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TextOpts {
    pub(crate) set: TextSet,
    pub(crate) inked: bool,
    pub(crate) show: Option<bool>,
    pub(crate) units: Option<f64>,
    pub(crate) decimals: Option<u32>,
}

impl TextOpts {
    /// Whether the element is drawn: its show switch, else `def`.
    pub(crate) fn shown(&self, def: bool) -> bool {
        self.show.unwrap_or(def)
    }
}

/// Element `part` of `text` (`{part: {key: value}}`, the text cards' settings; hostile: a value
/// out of range is ignored), `size` and `color` by default (`spec.ts` `textOpts`).
pub(crate) fn text_opts(text: &Value, part: &str, size: f64, color: &str) -> TextOpts {
    let o = text.get(part).filter(|o| o.is_object());
    let get = |k: &str| o.and_then(|o| o.get(k));
    let family = get("family")
        .and_then(Value::as_str)
        .filter(|f| f.chars().count() <= MAX_TEXT && !f.chars().any(char::is_control))
        .unwrap_or("")
        .to_string();
    let ink = get("color")
        .and_then(Value::as_str)
        .filter(|c| c.len() == 7 && c.starts_with('#') && c.bytes().skip(1).all(|b| b.is_ascii_hexdigit()))
        .map(str::to_ascii_uppercase);
    let size = get("size")
        .and_then(Value::as_f64)
        .filter(|s| s.is_finite() && (6.0..=60.0).contains(s))
        .unwrap_or(size);
    TextOpts {
        inked: ink.is_some(),
        set: TextSet {
            size,
            family,
            color: ink.unwrap_or_else(|| color.to_string()),
            bold: get("bold").and_then(Value::as_bool),
            italic: get("italic").and_then(Value::as_bool) == Some(true),
            underline: get("underline").and_then(Value::as_bool) == Some(true),
            value: part == "labels",
        },
        show: get("show").and_then(Value::as_bool),
        units: get("units").and_then(Value::as_f64).filter(|u| UNITS.contains(u)),
        decimals: get("decimals")
            .and_then(Value::as_f64)
            .filter(|d| d.is_finite() && (0.0..=6.0).contains(d))
            .map(|d| d.floor() as u32),
    }
}

/// Text primitive `p` in the element's colour (when set) and font (`spec.ts` `dressed`).
pub(crate) fn dressed(mut p: Prim, t: &TextOpts) -> Prim {
    if t.inked
        && let Prim::Text { fill, font, .. } = &mut p
    {
        font.inked = true;
        fill.clone_from(&t.set.color);
    }
    styled(p, &t.set)
}

/// `v` as the element's display units and decimals write it (units automatic from `max_abs`)
/// when either is set, else `fallback` (`spec.ts` `unitText`).
pub(crate) fn unit_text(t: &TextOpts, v: f64, max_abs: f64, lang: &str, fallback: String) -> String {
    if t.units.is_none() && t.decimals.is_none() {
        return fallback;
    }
    num_text(v, t.decimals, unit_of(t.units, max_abs), lang)
}

/// Whether mark `m` draws the first measure as one plain series (so it can be repeated for each
/// other measure).
fn plain_series(m: &Mark) -> bool {
    matches!(
        m.kind,
        MarkType::Bar | MarkType::Line | MarkType::Area | MarkType::Point
    ) && m.y == Some(Enc::Field(Ref::Value(0)))
        && matches!(m.x, None | Some(Enc::Field(Ref::Category)))
        && m.x2.is_none()
        && matches!(m.y2, None | Some(Enc::Num(_)))
        && matches!(m.color, None | Some(Color::Fixed(_)))
        && matches!(m.size, None | Some(Size::Fixed(_)))
        && matches!(m.label, None | Some(Ref::Value(0)))
}

/// Whether the spec's marks are plain series of the first measure, or marks that read no
/// measure (rules at a value), with at least one series.
fn one_series(spec: &Spec) -> bool {
    spec.x.scale != ScaleKind::Linear
        && spec.marks.iter().any(plain_series)
        && spec.marks.iter().all(|m| plain_series(m) || mark_reads(m) == 0)
}

/// A value field's name (its series name), else `value.N`.
fn series_name(d: &SpecData, k: usize) -> String {
    match d.names.get(k) {
        Some(n) if !n.trim().is_empty() => n.clone(),
        _ if k == 0 => "value".into(),
        _ => format!("value.{k}"),
    }
}

/// What a mark's name says in the place of its measure's name.
const MEASURE_NAME: &str = "{value}";

/// The spec as drawn over `data` (docs/formats/spec-visual.md "Series" and "Text"): every bound
/// measure as its own series when the spec draws only the first one as one plain series; the
/// text settings' `show` over the axes, the axis titles, the legend and the value labels. Also
/// how many bound measures stay undrawn (the visual says so).
pub fn resolve(spec: &Spec, data: &SpecData, pal: &[String]) -> (Spec, usize) {
    let cols = data.values.len().min(MAX_VALUES);
    let used = spec.values_used();
    let mut out = spec.clone();
    let mut hidden = cols.saturating_sub(used);
    if cols > 1 && used == 1 && one_series(spec) {
        let plain = spec.marks.iter().filter(|m| plain_series(m)).count();
        let first = spec.marks.iter().position(plain_series);
        let series = cols.min((MAX_SERIES_MARKS / plain.max(1)).max(1));
        let mut marks = Vec::new();
        for k in 0..series {
            let c = pal
                .get(k % pal.len().max(1))
                .cloned()
                .unwrap_or_else(|| TEXT.to_string());
            for (j, m) in spec.marks.iter().enumerate() {
                if !plain_series(m) {
                    // a mark that reads no measure (a rule at a value) is drawn once
                    if k == 0 {
                        marks.push(m.clone());
                    }
                    continue;
                }
                marks.push(Mark {
                    kind: m.kind,
                    name: (Some(j) == first).then(|| clip(&series_name(data, k), MAX_TEXT)),
                    x: m.x.clone(),
                    y: Some(Enc::Field(Ref::Value(k))),
                    x2: m.x2.clone(),
                    y2: m.y2.clone(),
                    color: match &m.color {
                        Some(c0) if k == 0 => Some(c0.clone()),
                        _ => Some(Color::Fixed(c.clone())),
                    },
                    size: m.size.clone(),
                    label: m.label.map(|_| Ref::Value(k)),
                    opacity: m.opacity,
                    decimals: m.decimals,
                    stack: m.stack,
                    percent: m.percent,
                    right: m.right,
                });
            }
        }
        out.marks = marks;
        hidden = cols - series;
    }
    let show = |part: &str| {
        spec.text
            .get(part)
            .and_then(|t| t.get("show"))
            .and_then(Value::as_bool)
    };
    if let Some(labels) = show("labels") {
        for m in &mut out.marks {
            if matches!(m.kind, MarkType::Text | MarkType::Rule | MarkType::Rect) {
                continue;
            }
            if !labels {
                m.label = None;
            } else if m.label.is_none()
                && let Some(Enc::Field(r @ Ref::Value(_))) = &m.y
            {
                m.label = Some(*r);
            }
        }
    }
    // a name may say its mark's measure (`{value}`)
    for m in &mut out.marks {
        let of = match &m.y {
            Some(Enc::Field(Ref::Value(k))) => series_name(data, *k),
            _ => String::new(),
        };
        if let Some(name) = m.name.as_mut().filter(|n| n.contains(MEASURE_NAME)) {
            *name = clip(&name.replace(MEASURE_NAME, &of), MAX_TEXT);
        }
    }
    let value_names: Vec<String> = (0..cols.min(used.max(cols - hidden)))
        .map(|k| series_name(data, k))
        .collect();
    let (xt, yt) = (show("xTitle"), show("yTitle"));
    out.x.title = match xt {
        Some(false) => None,
        _ => spec.x.title.clone().or_else(|| {
            (xt == Some(true) && !data.cat_name.trim().is_empty()).then(|| data.cat_name.clone())
        }),
    };
    out.y.title = match yt {
        Some(false) => None,
        _ => spec
            .y
            .title
            .clone()
            .or_else(|| (yt == Some(true) && !value_names.is_empty()).then(|| value_names.join(", "))),
    };
    out.x.axis = show("x").unwrap_or(spec.x.axis);
    out.y.axis = show("y").unwrap_or(spec.y.axis);
    // the right axis takes the y axis's switches
    out.y2.axis = show("y").unwrap_or(spec.y2.axis);
    if yt == Some(false) {
        out.y2.title = None;
    }
    if let Some(l) = show("legend") {
        out.legend = Some(l);
    }
    (out, hidden)
}

/// The line saying how many bound measures the spec leaves undrawn.
fn notice_text(hidden: usize, cols: usize, lang: &str) -> String {
    crate::visual_words::fill(
        lang,
        "{0} of {1} measures not drawn: the spec does not read them",
        &[&hidden.to_string(), &cols.to_string()],
    )
}

/// The rows of `data` in the order `sort` gives (stable; a row without the value last). A sort
/// by the stack reads the stacked marks of `spec` as drawn over `data` ([`resolve`]): those of
/// the first stacked mark's kind, so an area and the line on its edge count once.
fn sort_order(spec: &Spec, data: &SpecData, sort: Sort) -> Vec<usize> {
    let n = data.rows();
    let mut order: Vec<usize> = (0..n).collect();
    let keyed = |order: &mut Vec<usize>, keys: Vec<Option<f64>>| {
        order.sort_by(
            |a, b| match (keys.get(*a).copied().flatten(), keys.get(*b).copied().flatten()) {
                (Some(x), Some(y)) if sort.descending => y.total_cmp(&x),
                (Some(x), Some(y)) => x.total_cmp(&y),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            },
        );
    };
    match sort.by {
        SortBy::Field(Ref::Value(k)) => keyed(&mut order, (0..n).map(|i| data.value(k, i)).collect()),
        SortBy::Stack => {
            // the sum of the stack's values at each row (none: no stacked value)
            let marks = resolve(spec, data, &[]).0.marks;
            let kind = marks.iter().find(|m| m.stack).map(|m| m.kind);
            let ks: Vec<usize> = marks
                .iter()
                .filter(|m| m.stack && Some(m.kind) == kind)
                .filter_map(|m| match m.y {
                    Some(Enc::Field(Ref::Value(k))) => Some(k),
                    _ => None,
                })
                .collect();
            let total = |i: usize| {
                ks.iter()
                    .filter_map(|k| data.value(*k, i))
                    .fold(None, |a: Option<f64>, v| Some(a.unwrap_or(0.0) + v))
            };
            keyed(&mut order, (0..n).map(total).collect());
        }
        SortBy::Field(Ref::Category) => order.sort_by(|a, b| {
            // numbers and dates before texts; texts by code point
            let key = |i: usize| match data.cats.get(i) {
                Some(Cat::Num(n) | Cat::Date(n)) => (0, *n, String::new()),
                Some(Cat::Text(s)) => (1, 0.0, s.clone()),
                None => (1, 0.0, String::new()),
            };
            let (x, y) = (key(*a), key(*b));
            let o =
                x.0.cmp(&y.0)
                    .then(x.1.total_cmp(&y.1))
                    .then_with(|| x.2.cmp(&y.2));
            if sort.descending { o.reverse() } else { o }
        }),
    }
    order
}

/// `data`'s rows `rows` (none: a row without values) under categories `cats`.
fn subset(data: &SpecData, cats: Vec<Cat>, rows: &[Option<usize>]) -> SpecData {
    let cols = |c: &[Vec<Option<f64>>]| -> Vec<Vec<Option<f64>>> {
        c.iter()
            .map(|col| {
                rows.iter()
                    .map(|i| i.and_then(|i| col.get(i).copied().flatten()))
                    .collect()
            })
            .collect()
    };
    let kept = |c: &[Vec<Option<String>>]| -> Vec<Vec<Option<String>>> {
        c.iter()
            .map(|col| {
                rows.iter()
                    .map(|i| i.and_then(|i| col.get(i).cloned().flatten()))
                    .collect()
            })
            .collect()
    };
    SpecData {
        cats,
        values: cols(&data.values),
        highlights: cols(&data.highlights),
        tints: match data.tints.is_empty() {
            true => Vec::new(),
            false => rows
                .iter()
                .enumerate()
                .map(|(at, i)| i.and_then(|i| data.tints.get(i).copied()).unwrap_or(at))
                .collect(),
        },
        facets: Vec::new(),
        texts: kept(&data.texts),
        formats: kept(&data.formats),
        ..data.clone()
    }
}

/// `data` with its rows in `order`.
fn reordered(data: &SpecData, order: &[usize]) -> SpecData {
    let cats = order
        .iter()
        .map(|i| data.cats.get(*i).cloned().unwrap_or(Cat::Text(String::new())))
        .collect();
    let rows: Vec<Option<usize>> = order.iter().map(|i| Some(*i)).collect();
    subset(data, cats, &rows)
}

/// What a layout draws besides its spec: a small multiple's title (in place of the notice and
/// the legend) and the grid's shared scales; `beside`: the legend's column and the card behind
/// both are drawn already; `count`: how many panels the grid has (0: no grid).
#[derive(Debug, Clone, Default)]
struct Panel {
    beside: bool,
    count: usize,
    title: Option<String>,
    y: Option<Domain>,
    y2: Option<Domain>,
    x: Option<Domain>,
}

/// [`layout_themed`] with the data points drawn (the primitives are the same). A sorted band
/// scale lays out the rows in its order; the hits keep the data's row numbers. With a field in
/// the `facet` role, a grid of small multiples. Turned from right to left as `style.direction`
/// says ([`crate::direction`]).
pub fn layout_hits(given: &Spec, data: &SpecData, w: f64, h: f64, theme: &Value) -> (Vec<Prim>, Vec<Hit>) {
    let (prims, hits, _) = layout_scrolled(given, data, w, h, theme);
    (prims, hits)
}

/// [`layout_hits`] with the legend whose entries overflow its row.
pub fn layout_scrolled(
    given: &Spec,
    data: &SpecData,
    w: f64,
    h: f64,
    theme: &Value,
) -> (Vec<Prim>, Vec<Hit>, Option<LegendView>) {
    let ((prims, hits), view, _, _) = laid_out(given, data, w, h, theme);
    (prims, hits, view)
}

/// [`layout_scrolled`] with where its zones stand, when one is set (`crate::zones`).
pub fn layout_zones(
    given: &Spec,
    data: &SpecData,
    w: f64,
    h: f64,
    theme: &Value,
) -> (Vec<Prim>, Vec<Hit>, Option<LegendView>, Option<Zones>) {
    let ((prims, hits), view, zones, _) = laid_out(given, data, w, h, theme);
    (prims, hits, view, zones)
}

/// What a layout says besides its primitives and its points: the legend whose entries overflow its
/// row, and for its zones (`crate::zones`) its legend and its plot area.
#[derive(Debug, Clone, Default)]
struct More {
    view: Option<LegendView>,
    key: Option<Described>,
    chart: Option<[f64; 4]>,
    zones: Option<Zones>,
}

/// A layout's result.
#[derive(Debug, Clone, Default)]
struct Laid {
    prims: Vec<Prim>,
    hits: Vec<Hit>,
    more: More,
}

impl Drawing for Laid {
    fn prims(&mut self) -> &mut Vec<Prim> {
        &mut self.prims
    }

    fn plot(&self) -> Option<[f64; 4]> {
        self.more.chart
    }

    fn take_key(&mut self) -> Option<Described> {
        self.more.key.take()
    }

    fn move_rest(&mut self, dx: f64, dy: f64) {
        for (x, y) in self.hits.iter_mut().filter_map(|h| h.at.as_mut()) {
            *x = r2(*x + dx);
            *y = r2(*y + dy);
        }
    }

    fn put(&mut self, legend: Option<LegendView>, zones: Zones) {
        self.more.view = legend;
        self.more.zones = Some(zones);
    }
}

/// [`layout_scrolled`] with where its zones stand, when one is set, and how many small multiples have no room.
pub(crate) fn laid_out(
    given: &Spec,
    data: &SpecData,
    w: f64,
    h: f64,
    theme: &Value,
) -> (Drawn, Option<LegendView>, Option<Zones>, usize) {
    let mut left = 0;
    // the rows not read are said on a line under the drawing
    let mut cuts = crate::cuts::Cuts::default();
    if let Some((read, all)) = data.unread {
        cuts.rows(read, all);
    }
    if data.rows() == 0 {
        cuts.nothing(false);
    }
    let look = given.look(theme, data);
    cuts.named(crate::pictures::MISSING, crate::pictures::missing(&look));
    let icons = icons_of(data, &look);
    // what an icon of a pictogram stands for is said under it
    if let Some(each) = icons.as_ref().map(|t| t.repeat()).filter(|n| *n > 0.0)
        && data.values.len() == 1
    {
        cuts.unit(each, data.names.first().map_or("", String::as_str), &data.lang);
    }
    let notice = zones::Notice::of(&look, w, h);
    let room = cuts.room(h, notice.as_ref());
    let direction = given.style.get("direction").and_then(Value::as_str);
    let turned = crate::direction::turned(direction, &data.locale);
    let mut run = |data: &SpecData, theme: &Value, w: f64, h: f64| {
        let mut more = More::default();
        left = 0;
        let (prims, hits) = if data.facets.is_empty() {
            layout_sorted(given, data, w, h, theme, &Panel::default(), &mut more)
        } else {
            layout_facets(given, data, (w, h), theme, false, &mut more, &mut left)
        };
        Laid { prims, hits, more }
    };
    let mut whole = |data: &SpecData| {
        if !zones::inside(&look) {
            return run(data, theme, w, room);
        }
        let mut own = theme.clone();
        let first = data.legend_first;
        zones::arrange(&look, turned, first, (w, h), room, &mut |pass, w, h| {
            pass.put(&mut own);
            run(data, &own, w, h)
        })
    };
    let plain = whole(data);
    let laid = match &icons {
        Some(t) => {
            let mut own = data.clone();
            own.tags = Some(std::sync::Arc::new(t.tags()));
            let with = whole(&own);
            // a name goes before its icon does
            if t.keeps_names(&with.prims, &plain.prims) {
                with
            } else {
                plain
            }
        }
        None => plain,
    };
    let Laid {
        mut prims,
        mut hits,
        more: More {
            mut view, mut zones, ..
        },
    } = laid;
    let mut drawn_rows = Vec::new();
    if look.id.is_some() || icons.is_some() {
        let drawn = hits.iter().filter_map(|h| Some((h.row, h.prim?)));
        let rows = identity::rows_drawn(drawn, |r| (vec![cat_label(data, r)], None));
        if icons.is_some() {
            drawn_rows.clone_from(&rows);
        }
        identity::stand_out(&mut prims, &look, rows);
    }
    crate::readable::settle(&mut prims, &look, w, h);
    if let Some(t) = &icons {
        if data.values.len() == 1 {
            let figure = |i: usize| data.value(0, i);
            if !crate::value_icons::repeat(&mut prims, &look, t, &drawn_rows, 0.0, &figure) {
                cuts.no_unit();
            }
        }
        let scene = crate::value_icons::Scene {
            w,
            h,
            rows: &drawn_rows,
            kept: &mut Vec::new(),
        };
        crate::value_icons::put(&mut prims, &look, t, scene);
        if let Some(l) = &mut view {
            l.untag();
        }
    }
    if room < h {
        cuts.say(&mut prims, &look, &data.lang, (w, h), notice.as_ref());
    }
    if blank(given, data, &hits) {
        cuts.nothing(false);
    }
    if cuts.empty() || cuts.unplaced(!hits.is_empty() || !of_rows(given), data.rows(), w, h) {
        // no value, or no room for them: the visual says so rather than draw an axis of nothing
        prims.clear();
        hits.clear();
        view = None;
        zones = None;
    }
    cuts.say_empty(&mut prims, &look, &data.lang, (w, h), data.rows());
    if turned {
        crate::direction::mirror(&mut prims, w, &[]);
        for h in &mut hits {
            if let Some((x, _)) = &mut h.at {
                *x = r2(w - *x);
            }
            if let Some(l) = &mut h.line {
                let [left, top, right, bottom] = l.reach;
                l.reach = [-right, top, -left, bottom];
            }
        }
        if let Some(l) = &mut view {
            l.mirror(w);
        }
        if let Some(z) = &mut zones {
            z.mirror(w);
        }
    }
    ((prims, hits), view, zones, left)
}

/// The icons of the categories of `data`, when look `k` has some.
fn icons_of(data: &SpecData, k: &crate::look::Look) -> Option<crate::value_icons::Table> {
    use crate::value_icons::{Given, Table};
    k.icons.as_ref()?;
    let one = data.values.len() == 1;
    Table::of(
        k,
        data.cats.iter().enumerate().map(|(i, c)| Given {
            names: match c {
                Cat::Text(s) => vec![s.clone()],
                _ => Vec::new(),
            },
            figure: data.value(0, i).filter(|_| one),
            target: None,
        }),
    )
}

/// One chart (or panel) with its rows sorted.
fn layout_sorted(
    given: &Spec,
    data: &SpecData,
    w: f64,
    h: f64,
    theme: &Value,
    panel: &Panel,
    more: &mut More,
) -> (Vec<Prim>, Vec<Hit>) {
    let Some(sort) = given.x.sort.filter(|_| given.x.scale == ScaleKind::Band) else {
        return layout_rows(given, data, w, h, theme, panel, more);
    };
    let order = sort_order(given, data, sort);
    let (out, mut hits) = layout_rows(given, &reordered(data, &order), w, h, theme, panel, more);
    for h in &mut hits {
        if let Some(r) = order.get(h.row) {
            h.row = *r;
        }
    }
    (out, hits)
}

/// A stacked mark's segment at a row: where it starts, its length (the value, or its share of
/// the row's stacked sizes in a 100 % stack) and whether it is the outermost of its side.
type Seg = (f64, f64, bool);

/// Where each stacked mark's segment starts at each row, its length and whether it is the
/// outermost of its side: positive values pile up from 0, negative ones down, in the marks'
/// order. Bars stack on bars, areas on areas and lines on lines, so a stacked line over the same
/// measures runs along the stacked areas' edges. A missing value adds nothing.
fn stack_bases(spec: &Spec, data: &SpecData, n: usize) -> Vec<Vec<Seg>> {
    let mut out: Vec<Vec<Seg>> = vec![Vec::new(); spec.marks.len()];
    for kind in [MarkType::Bar, MarkType::Area, MarkType::Line] {
        stack_kind(spec, data, n, kind, &mut out);
    }
    out
}

/// The segments of the stacked marks of `kind` ([`stack_bases`]).
fn stack_kind(spec: &Spec, data: &SpecData, n: usize, kind: MarkType, out: &mut [Vec<Seg>]) {
    let stacked = |m: &Mark| match (m.stack && m.kind == kind, &m.y) {
        (true, Some(Enc::Field(Ref::Value(k)))) => Some(*k),
        _ => None,
    };
    if !spec.marks.iter().any(|m| stacked(m).is_some()) {
        return;
    }
    // a 100 % stack: the sizes of each row's stacked values make 100
    let mut sizes = vec![0.0f64; n];
    for m in spec.marks.iter().filter(|m| m.percent) {
        if let Some(k) = stacked(m) {
            for (i, s) in sizes.iter_mut().enumerate() {
                if let Some(v) = data.value(k, i) {
                    *s += v.abs();
                }
            }
        }
    }
    let (mut pos, mut neg) = (vec![0.0f64; n], vec![0.0f64; n]);
    // the mark of the last segment on each side of each row
    let (mut last_pos, mut last_neg): (Vec<Option<usize>>, Vec<Option<usize>>) =
        (vec![None; n], vec![None; n]);
    for (mi, m) in spec.marks.iter().enumerate() {
        let Some(k) = stacked(m) else {
            continue;
        };
        let mut col = vec![(0.0, 0.0, false); n];
        for i in 0..n {
            let Some(v) = data.value(k, i) else { continue };
            let len = if m.percent {
                match sizes.get(i) {
                    Some(t) if *t > 0.0 => v / t * 100.0,
                    _ => 0.0,
                }
            } else {
                v
            };
            let (sum, last) = if v < 0.0 {
                (&mut neg, &mut last_neg)
            } else {
                (&mut pos, &mut last_pos)
            };
            if let (Some(b), Some(c), Some(l)) = (sum.get_mut(i), col.get_mut(i), last.get_mut(i)) {
                *c = (*b, len, false);
                *b += len;
                *l = Some(mi);
            }
        }
        if let Some(c) = out.get_mut(mi) {
            *c = col;
        }
    }
    for last in [&last_pos, &last_neg] {
        for (i, l) in last.iter().enumerate() {
            if let Some(c) = l.and_then(|mi| out.get_mut(mi)).and_then(|c| c.get_mut(i)) {
                c.2 = true;
            }
        }
    }
}

/// The values a y domain holds: every y and y2 of the marks on the left (or right) axis, a
/// stacked mark's end.
fn y_values(spec: &Spec, data: &SpecData, stack: &[Vec<Seg>], right: bool) -> Vec<f64> {
    let n = data.rows();
    let mut yv: Vec<f64> = Vec::new();
    for (mi, m) in spec.marks.iter().enumerate() {
        if m.right != right {
            continue;
        }
        let seg = |i: usize| stack.get(mi).and_then(|c| c.get(i));
        for e in [&m.y, &m.y2].into_iter().flatten() {
            match e {
                Enc::Field(Ref::Value(k)) => yv.extend((0..n).filter_map(|i| {
                    data.value(*k, i).map(|v| match seg(i) {
                        Some(s) => s.0 + s.1,
                        None => 0.0 + v,
                    })
                })),
                Enc::Num(v) => yv.push(*v),
                _ => {}
            }
        }
    }
    yv
}

/// Row `i`'s category as a number on a linear or time scale.
fn cat_num_of(spec: &Spec, data: &SpecData, i: usize) -> Option<f64> {
    match data.cats.get(i)? {
        Cat::Num(n) => Some(*n),
        Cat::Date(ms) => Some(*ms),
        Cat::Text(s) if spec.x.scale == ScaleKind::Time => parse_iso(s),
        Cat::Text(_) => None,
    }
}

/// An x encoding's value at row `i` on a linear or time scale.
fn x_value_of(spec: &Spec, data: &SpecData, e: &Enc, i: usize) -> Option<f64> {
    match e {
        Enc::Field(Ref::Category) => cat_num_of(spec, data, i),
        Enc::Field(Ref::Value(k)) => data.value(*k, i),
        Enc::Num(v) => Some(*v),
        Enc::Text(t) => parse_iso(t),
    }
}

/// The values a linear or time x domain holds.
fn x_values(spec: &Spec, data: &SpecData) -> Vec<f64> {
    let mut xv: Vec<f64> = Vec::new();
    for m in &spec.marks {
        for e in [&m.x, &m.x2].into_iter().flatten() {
            xv.extend((0..data.rows()).filter_map(|i| x_value_of(spec, data, e, i)));
        }
    }
    xv
}

/// What tells series `n` drawn by `m` from another without colour (high contrast).
fn ink_of(m: &Mark, n: usize) -> Ink {
    match m.kind {
        MarkType::Line => Ink::Dash(n),
        // stacked areas lie side by side: nothing to see through
        MarkType::Area if m.stack => Ink::Hatch(n),
        MarkType::Area => Ink::Veil(n),
        MarkType::Point => Ink::Shape(n),
        _ => Ink::Hatch(n),
    }
}

/// Gives the marks of the series that have a colour by their name, or by their measure's, that colour.
fn named_marks(spec: &mut Spec, data: &SpecData, by_name: &Named) {
    for m in &mut spec.marks {
        if matches!(m.color, Some(Color::ByCategory | Color::ByValue(..))) {
            continue;
        }
        let of_measure = match &m.y {
            Some(Enc::Field(Ref::Value(k))) => by_name.ink(&series_name(data, *k), String::new()),
            _ => String::new(),
        };
        let own = by_name.ink(m.name.as_deref().unwrap_or_default(), of_measure);
        if !own.is_empty() {
            m.color = Some(Color::Fixed(own));
        }
    }
}

/// The legend's items: the named marks, else the categories of a mark coloured by category.
fn legend_items(spec: &Spec, data: &SpecData, pal: &[String], by_name: &Named) -> Vec<(String, String, Ink)> {
    let items: Vec<(String, String, Ink)> = spec
        .marks
        .iter()
        .enumerate()
        .filter_map(|(mi, m)| {
            let name = m.name.as_ref()?;
            let c = match &m.color {
                Some(Color::Fixed(c)) => c.clone(),
                _ => pal.get(mi % pal.len().max(1)).cloned().unwrap_or_default(),
            };
            Some((name.clone(), c, ink_of(m, mi)))
        })
        .collect();
    if items.is_empty()
        && let Some(by) = spec.marks.iter().find(|m| m.color == Some(Color::ByCategory))
    {
        return (0..data.rows().min(20))
            .map(|i| {
                let name = cat_name(data, i);
                let own = pal.get(i % pal.len().max(1)).cloned().unwrap_or_default();
                let own = by_name.ink(&name, own);
                (name, own, ink_of(by, i))
            })
            .collect();
    }
    items
}

/// The legend's title: the text given, else the category field's name where the legend names
/// categories; empty when it is not shown.
fn legend_title_of(spec: &Spec, data: &SpecData) -> String {
    if !spec.legend_title.show {
        return String::new();
    }
    let own = spec.legend_title.text.trim();
    if own.is_empty() && spec.marks.iter().all(|m| m.name.is_none()) {
        return data.cat_name.trim().to_string();
    }
    own.to_string()
}

/// What a layout drew.
pub(crate) type Drawn = (Vec<Prim>, Vec<Hit>);

/// A visual whose legend stands at one side: the legend in its column, then `plot` drawn in the
/// width that is left (none: no side named, or no room for both). `card`: the card behind both; `view`: that
/// of a legend that overflows its column.
fn with_side(
    spec: &Spec,
    data: &SpecData,
    look: &crate::look::Look,
    items: &[(String, String, Ink)],
    (w, h): (f64, f64),
    card: bool,
    view: &mut Option<LegendView>,
    plot: &mut dyn FnMut(f64) -> Drawn,
) -> Option<Drawn> {
    if !side_legend::aside(spec.legend_side) {
        return None;
    }
    let direction = spec.style.get("direction").and_then(Value::as_str);
    let place = side_legend::placed(
        spec.legend_side,
        crate::direction::turned(direction, &data.locale),
    );
    let t = text_opts(&spec.text, "legend", look.name, &look.text);
    let title = legend_title_of(spec, data);
    let wide = side_legend::width(
        look,
        &title,
        items.iter().map(|(n, _, _)| n.as_str()),
        key_of(items),
        t.set.size,
        w,
    );
    if wide <= 0.0 {
        return None;
    }
    let (inner, mut hits) = plot(w - wide);
    if inner.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    if card {
        look.push_card(&mut out, w, h);
    }
    let side = side_legend::Side {
        place,
        wide,
        title: &title,
        ink: &look.text,
        key: key_of(items),
        first: data.legend_first,
    };
    let pairs = items.iter().map(|(n, c, _)| (n.as_str(), c.as_str()));
    *view = side_legend::draw(&mut out, look, &side, pairs, &t, (w, h), &|i| {
        items.get(i).map_or(Ink::Plain, |(_, _, ink)| *ink)
    });
    let dx = if place == "Left" { wide } else { 0.0 };
    let base = out.len();
    for hit in &mut hits {
        hit.prim = hit.prim.map(|k| k + base);
        hit.at = hit.at.map(|(x, y)| (r2(x + dx), y));
    }
    out.extend(inner.into_iter().map(|p| p.shifted(dx, 0.0)));
    Some((out, hits))
}

/// The legend of `items` for a layout run for it (`crate::zones`).
fn described(
    spec: &Spec,
    data: &SpecData,
    look: &crate::look::Look,
    items: &[(String, String, Ink)],
) -> Described {
    let direction = spec.style.get("direction").and_then(Value::as_str);
    let turned = crate::direction::turned(direction, &data.locale);
    Described {
        title: legend_title_of(spec, data),
        items: items.to_vec(),
        key: key_of(items),
        text: text_opts(&spec.text, "legend", look.name, &look.text),
        ink: look.text.to_string(),
        place: if side_legend::aside(spec.legend_side) {
            side_legend::placed(spec.legend_side, turned)
        } else if spec.legend_below {
            "Bottom"
        } else {
            "Top"
        },
        tails: Vec::new(),
        round: false,
    }
}

/// The room each of the legend's `items` gives its swatch: a line's when one is a line.
fn key_of(items: &[(String, String, Ink)]) -> Key {
    let mut keys = items.iter().map(|(_, _, ink)| Key::of(*ink));
    keys.find(|k| matches!(k, Key::Line(_))).unwrap_or(Key::Bar)
}

/// The legend row at `head`, after its `title` (empty: none): a swatch and a name per item, from item `first` with how many are out
/// of view when they do not all fit. Returns the view of a row that overflows.
#[allow(clippy::too_many_arguments)]
fn push_legend(
    out: &mut Vec<Prim>,
    look: &crate::look::Look,
    title: &str,
    items: &[(String, String, Ink)],
    pad: f64,
    head: f64,
    w: f64,
    tl: &TextSet,
    size: f64,
    first: usize,
) -> Option<LegendView> {
    let ly = head + (tl.size - size) / 2.0;
    let height = 18.0 + (tl.size - size);
    let names: Vec<String> = items.iter().map(|(n, _, _)| n.clone()).collect();
    let before = out.len();
    let t = TextOpts {
        inked: tl.color != *look.text,
        set: tl.clone(),
        show: None,
        units: None,
        decimals: None,
    };
    let at = Place {
        x0: crate::chart_pack::title_before(out, look, title, pad, ly + 9.0, w - pad, &t),
        right: w - pad,
        top: head,
        height,
        // (under the names, whose lower edge it would cross)
        bar: head + height - look.since(1.0, 4.0),
        gap: 12.0,
        size: tl.size,
        key: key_of(items).reach(look),
    };
    let row = crate::legends::row(&names, &|s| clip_to(s, 30), at, first, &look.text);
    if (row.entries.is_empty() || row.squeezed && !look.earlier) && !title.is_empty() {
        // the title left too little room for the entries: the entries alone
        out.truncate(before);
        return push_legend(out, look, "", items, pad, head, w, tl, size, first);
    }
    let written = |x: f64, s: String| styled(text(x, ly + 9.0, s, tl.size, &tl.color, "start", 0.0), tl);
    for (j, x, name) in row.entries {
        let Some((_, c, ink)) = items.get(j) else {
            continue;
        };
        Key::of(*ink).push(out, look, x, ly + 9.0, c, *ink);
        out.push(written(x + at.key, name));
    }
    if let Some((x, s)) = row.mark {
        out.push(written(x, s));
    }
    crate::legends::settle(out, before, row.end, w - pad, look);
    row.view
}

/// The notice line (which measures or small multiples are not drawn).
fn push_notice(out: &mut Vec<Prim>, look: &crate::look::Look, s: &str, pad: f64, w: f64) {
    let fit = ((w - 2.0 * pad) / (look.tick * 0.55)).floor().max(1.0) as usize;
    out.push(text(
        pad,
        pad + 6.0,
        clip_to(s, fit),
        look.tick,
        &look.text,
        "start",
        0.0,
    ));
}

/// A tick label of a 100 % stack's axis: the share with a percent sign.
fn percent_text(s: String, lang: &str) -> String {
    crate::visual_words::percent(&s, lang)
}

/// A gridline's two ends.
type GridLine = ((f64, f64), (f64, f64));

/// The gridlines `lines` of one of `count` panels, as the spec's `grid` draws them.
fn push_grid(out: &mut Vec<Prim>, g: &GridLook, look: &crate::look::Look, lines: &[GridLine], count: usize) {
    let ink = g.color.as_deref().unwrap_or(&look.grid);
    let mut g = g.clone();
    if look.id.is_some() && g.color.is_none() && g.width == 1.0 && g.style == "solid" {
        // the spec says nothing of them: as the identity draws them
        let (show, width, style) = identity::grid_of(look);
        if !show {
            return;
        }
        (g.width, g.style) = (width, style);
    }
    let (on, off) = if g.style == "dashed" {
        (4.0 * g.width, 3.0 * g.width)
    } else {
        (g.width, 2.0 * g.width)
    };
    let long = lines.iter().fold(0.0, |n, (a, b)| n + (b.0 - a.0 + (b.1 - a.1)));
    let f = (long / (on + off) * count as f64 / MAX_GRID_DASHES).max(1.0);
    for (a, b) in lines {
        if g.style == "solid" || f == 1.0 {
            styled_line(out, *a, *b, ink, g.width, g.style);
        } else {
            dashes(out, &[*a, *b], ink, g.width, on * f, off * f);
        }
    }
}

/// [`layout_hits`] over the rows in the data's order.
fn layout_rows(
    given: &Spec,
    data: &SpecData,
    w: f64,
    h: f64,
    theme: &Value,
    panel: &Panel,
    more: &mut More,
) -> (Vec<Prim>, Vec<Hit>) {
    let mut out = Vec::new();
    let mut hits = Vec::new();
    if !(w.is_finite() && h.is_finite()) {
        return (out, hits);
    }
    let look = given.look(theme, data);
    let (tick, size) = (look.tick, look.name);
    let pal = if given.own_palette {
        given.palette.clone()
    } else {
        look.palette.clone()
    };
    let (mut spec, hidden) = resolve(given, data, &pal);
    let by_name = Named::of(&look);
    named_marks(&mut spec, data, &by_name);
    let legend_at = give_way(&mut spec, panel, w, h) && look.pass != Pass::Chart;
    let spec = &spec;
    let tx = text_set(spec, "x", tick, &look.text);
    let ty = text_set(spec, "y", tick, &look.text);
    let txt = text_set(spec, "xTitle", size, &look.text);
    let tyt = text_set(spec, "yTitle", size, &look.text);
    let tl = text_set(spec, "legend", size, &look.text);
    let n = data.rows();
    let pad = spec.padding;
    // the legend (none in a small multiple: the grid has it)
    let items = if panel.title.is_some() || panel.beside {
        Vec::new()
    } else {
        legend_items(spec, data, &pal, &by_name)
    };
    let mut legend = legend_at && spec.legend.unwrap_or(true) && !items.is_empty();
    if legend && look.pass == Pass::Key {
        more.key = Some(described(spec, data, &look, &items));
    }
    if legend {
        let beside = Panel {
            beside: true,
            ..panel.clone()
        };
        let drawn = with_side(
            spec,
            data,
            &look,
            &items,
            (w, h),
            true,
            &mut more.view,
            &mut |room| layout_rows(given, data, room, h, theme, &beside, &mut More::default()),
        );
        if let Some(drawn) = drawn {
            return drawn;
        }
    }
    // the right axis: its ticks and title take room on the right
    let right_marks = spec.marks.iter().any(|m| m.right);
    let raxis = right_marks && spec.y2.axis;
    let rtitle = if right_marks { spec.y2.title.clone() } else { None };
    let percent = spec.marks.iter().any(|m| m.stack && m.percent);
    // a line saying which measures are not drawn (a small multiple: its title), then the legend
    // row, then half the top y tick label (10 px text centred on its tick) and 1 px; larger text
    // takes more room
    let mut notice = match &panel.title {
        Some(t) => Some(t.clone()),
        None => (hidden > 0).then(|| notice_text(hidden, data.values.len().min(MAX_VALUES), &data.lang)),
    };
    let head_of = |n: bool| pad + if n { 14.0 } else { 0.0 };
    let below = spec.legend_below;
    let legend_h = 18.0 + look.legend_gap() + (tl.size - size);
    // the plot, its axes and titles end here: over the legend when it is below
    let foot_of = |legend: bool| h - if legend && below { legend_h } else { 0.0 };
    let top_of = |n: bool, legend: bool| {
        let legend = legend && !below;
        head_of(n)
            + if legend { legend_h } else { 0.0 }
            + if (legend || n) && (spec.y.axis || raxis) {
                6.0 + (ty.size - tick) / 2.0
            } else {
                0.0
            }
    };
    let mut head = head_of(notice.is_some());
    let mut top = top_of(notice.is_some(), legend);
    let left = pad
        + if spec.y.axis { 36.0 * ty.size / tick } else { 0.0 }
        + if spec.y.title.is_some() {
            14.0 + (tyt.size - size)
        } else {
            0.0
        };
    let bottom_of = |legend: bool| {
        foot_of(legend)
            - pad
            - if spec.x.axis { 18.0 + (tx.size - tick) } else { 0.0 }
            - if spec.x.title.is_some() {
                14.0 + (txt.size - size)
            } else {
                0.0
            }
    };
    let mut bottom = bottom_of(legend);
    let right = w
        - pad
        - if raxis { 36.0 * ty.size / tick } else { 0.0 }
        - if rtitle.is_some() {
            14.0 + (tyt.size - size)
        } else {
            0.0
        };
    if notice.is_some() && (right - left < 8.0 || bottom - top < 8.0) {
        // a visual too small for the notice still draws its plot
        notice = None;
        head = head_of(false);
        top = top_of(false, legend);
    }
    if legend && (right - left < 8.0 || bottom - top < 8.0) {
        // nor for the legend
        legend = false;
        top = top_of(false, false);
        bottom = bottom_of(false);
    }
    if right - left < 8.0 || bottom - top < 8.0 {
        return (out, hits);
    }
    if !panel.beside {
        look.push_card(&mut out, w, h);
    }
    if panel.title.is_none() {
        more.chart = Some([left, top, right - left, bottom - top]);
    }
    if let Some(c) = &spec.plot_area.color {
        let opacity = r2(1.0 - spec.plot_area.transparency / 100.0);
        out.push(crate::chart_pack::plot_rect(
            left,
            top,
            right - left,
            bottom - top,
            c,
            opacity,
        ));
    }
    // the y domains: every y and y2 (a stacked mark's end) of the marks on each axis, unless the
    // grid of small multiples shares them
    let stack = stack_bases(spec, data, n);
    let ydom = panel.y.clone().unwrap_or_else(|| {
        domain(
            &y_values(spec, data, &stack, false),
            spec.y.zero,
            spec.y.min,
            spec.y.max,
            5.0,
        )
    });
    let mut y2dom = right_marks.then(|| {
        panel.y2.clone().unwrap_or_else(|| {
            domain(
                &y_values(spec, data, &stack, true),
                spec.y2.zero,
                spec.y2.min,
                spec.y2.max,
                5.0,
            )
        })
    });
    let mut f = Frame {
        spec,
        data,
        n,
        left,
        right,
        top,
        bottom,
        y: ydom,
        x: None,
        look,
        pal,
        by_name,
        stack,
    };
    if spec.x.scale != ScaleKind::Band {
        let count = if spec.x.scale == ScaleKind::Time { 4.0 } else { 5.0 };
        f.x =
            Some(panel.x.clone().unwrap_or_else(|| {
                domain(&x_values(spec, data), spec.x.zero, spec.x.min, spec.x.max, count)
            }));
    }
    // gridlines
    let mut grid: Vec<GridLine> = Vec::new();
    if spec.y.grid {
        for t in &f.y.ticks {
            let yy = f.ys(*t);
            grid.push(((left, yy), (right, yy)));
        }
    }
    if spec.x.grid
        && let Some(d) = &f.x
    {
        for t in &d.ticks {
            let xx = f.xs(*t);
            grid.push(((xx, top), (xx, bottom)));
        }
    }
    if spec.y2.grid
        && let Some(d) = &y2dom
    {
        for t in &d.ticks {
            let yy = f.ys_in(d, *t);
            grid.push(((left, yy), (right, yy)));
        }
    }
    push_grid(&mut out, &spec.grid, &f.look, &grid, panel.count.max(1));
    // marks, each followed by its labels; each bar mark has its slot of the band, the stacked
    // ones share the slot of the first
    let mut slots = vec![0usize; spec.marks.len()];
    let (mut nb, mut stacked) = (0usize, None);
    for (mi, m) in spec.marks.iter().enumerate() {
        if m.kind != MarkType::Bar {
            continue;
        }
        let slot = match (m.stack, stacked) {
            (true, Some(s)) => s,
            _ => {
                nb += 1;
                nb - 1
            }
        };
        if m.stack {
            stacked = Some(slot);
        }
        if let Some(s) = slots.get_mut(mi) {
            *s = slot;
        }
    }
    let stacked_areas: Vec<usize> = (0..spec.marks.len())
        .filter(|i| {
            spec.marks
                .get(*i)
                .is_some_and(|m| m.stack && m.kind == MarkType::Area)
        })
        .collect();
    let mut over = Over {
        labels: Vec::new(),
        taken: room::Taken::new(w),
        lines: crate::clear::Clear::default(),
    };
    for (mi, m) in spec.marks.iter().enumerate() {
        let slot = (nb.max(1), slots.get(mi).copied().unwrap_or(0));
        // the stacked areas are drawn together where the first one comes, so that none covers a
        // line or a label of another
        if stacked_areas.first() == Some(&mi) {
            for (ai, a) in stacked_areas
                .iter()
                .filter_map(|ai| spec.marks.get(*ai).map(|a| (*ai, a)))
            {
                for r in runs_of(&f, a, ai) {
                    let c = f.mark_color(a, ai);
                    stacked_area(&f, a, ai, &r, &c, false, &mut out);
                    if lit_area(&f, a).is_some() {
                        stacked_area(&f, a, ai, &r, &c, true, &mut out);
                    }
                }
            }
        }
        match y2dom.as_mut().filter(|_| m.right) {
            // a mark on the right axis is drawn on its scale
            Some(d) => {
                std::mem::swap(&mut f.y, d);
                mark(&f, m, mi, slot, &mut out, &mut hits, &mut over);
                std::mem::swap(&mut f.y, d);
            }
            None => mark(&f, m, mi, slot, &mut out, &mut hits, &mut over),
        }
    }
    // the values over the marks, those that have a place of their own
    let foot = if spec.x.axis { bottom + 3.0 } else { h };
    let Over {
        labels,
        mut taken,
        lines,
    } = over;
    for mut l in labels {
        // over the line that would cross it, where there is room
        if let Some(mi) = l.over.filter(|_| !f.look.earlier) {
            let near = |up: f64| [l.at[0], l.at[1] - up - 3.0, l.at[2], l.at[3] - up + 3.0];
            let steps = (0..=(RISE / RISE_STEP) as usize).map(|n| n as f64 * RISE_STEP);
            let up = steps
                .take_while(|up| *up == 0.0 || l.at[1] - up >= 0.0)
                .find(|up| lines.uncrossed(&near(*up), Some(mi)))
                .unwrap_or(0.0);
            if up > 0.0 {
                l.at = [l.at[0], l.at[1] - up, l.at[2], l.at[3] - up];
                l.prims = l.prims.into_iter().map(|p| p.shifted(0.0, -up)).collect();
            }
        }
        if l.at[3] > foot || (spec.y.axis && l.at[0] < left - 3.01) || !taken.place(l.at, l.within) {
            continue;
        }
        for p in l.prims {
            out.push(p);
            hits.push(Hit {
                row: l.row,
                prim: out.len().checked_sub(1),
                at: None,
                label: true,
                fade: data.faded(l.row),
                line: None,
            });
        }
    }
    // axes
    if spec.y.axis {
        // (a 100 % stack is in percent of its own)
        let unit = if percent {
            FormatUnit::default()
        } else {
            data.unit_of(measures_of(spec, false))
        };
        let all = value_ticks(&f.y, spec.text.get("y"), &unit, percent, &data.lang, &ty, tick);
        let every = room::ticks(&f.y, bottom - top, ty.size);
        for (t, s) in f.y.ticks.iter().zip(all).step_by(every) {
            out.push(styled(
                text(left - 4.0, f.ys(*t), s, ty.size, &ty.color, "end", 0.0),
                &ty,
            ));
        }
    }
    if raxis && let Some(d2) = &y2dom {
        let unit = data.unit_of(measures_of(spec, true));
        let all = value_ticks(d2, spec.text.get("y"), &unit, false, &data.lang, &ty, tick);
        let every = room::ticks(d2, bottom - top, ty.size);
        for (t, s) in d2.ticks.iter().zip(all).step_by(every) {
            out.push(styled(
                text(right + 4.0, f.ys_in(d2, *t), s, ty.size, &ty.color, "start", 0.0),
                &ty,
            ));
        }
    }
    if spec.x.axis {
        let ink = spec.axis_color.as_deref().unwrap_or(&f.look.axis);
        out.push(line(left, bottom, right, bottom, ink, 1.0));
        let ly = bottom + 9.0 + (tx.size - tick) / 2.0;
        match &f.x {
            None => {
                let labels: Vec<String> = (0..n).map(|i| clip_to(&cat_name(data, i), 20)).collect();
                let maxw = labels.iter().map(|l| est(l, tx.size)).fold(0.0, f64::max) + 6.0;
                let k = ((n as f64 * maxw / (right - left)).ceil() as usize).max(1);
                let mut end = f64::NEG_INFINITY;
                for (i, l) in labels.into_iter().enumerate() {
                    if i % k == 0 {
                        let (x0, bw) = f.band(i);
                        let l = room::name(&l, tx.size, w - 4.0);
                        let x = inside(x0 + bw / 2.0, &l, tx.size, w);
                        // (a name moved inside the visual can reach the one before)
                        let half = est(&l, tx.size) / 2.0;
                        if l.is_empty() || x - half < end + 2.0 {
                            continue;
                        }
                        end = x + half;
                        out.push(styled(text(x, ly, l, tx.size, &tx.color, "middle", 0.0), &tx));
                    }
                }
            }
            Some(dx) => {
                let mut end = f64::NEG_INFINITY;
                for t in &dx.ticks {
                    let s = if spec.x.scale == ScaleKind::Time {
                        // a tick of days or more: in the category's date format
                        (dx.step >= MS_PER_DAY)
                            .then(|| crate::fmt::date_label(*t, &data.cat_format, &data.lang))
                            .flatten()
                            .unwrap_or_else(|| date_text(*t, dx.step < MS_PER_DAY))
                    } else {
                        let Some(s) = number_tick(spec, data, *t, dx.step) else {
                            continue;
                        };
                        s
                    };
                    let x = inside(f.xs(*t), &s, tx.size, w);
                    let half = est(&s, tx.size) / 2.0;
                    if x - half < end + 2.0 {
                        continue;
                    }
                    end = x + half;
                    out.push(styled(text(x, ly, s, tx.size, &tx.color, "middle", 0.0), &tx));
                }
            }
        }
    }
    if let Some(t) = &spec.y.title {
        out.push(styled(
            text(
                pad + 7.0 + (tyt.size - size) / 2.0,
                (top + bottom) / 2.0,
                clip_to(t, 60),
                tyt.size,
                &tyt.color,
                "middle",
                -90.0,
            ),
            &tyt,
        ));
    }
    if let Some(t) = &rtitle {
        out.push(styled(
            text(
                w - pad - 7.0 - (tyt.size - size) / 2.0,
                (top + bottom) / 2.0,
                clip_to(t, 60),
                tyt.size,
                &tyt.color,
                "middle",
                90.0,
            ),
            &tyt,
        ));
    }
    if let Some(t) = &spec.x.title {
        out.push(styled(
            text(
                (left + right) / 2.0,
                foot_of(legend) - pad - 7.0 - (txt.size - size) / 2.0,
                clip_to(t, 60),
                txt.size,
                &txt.color,
                "middle",
                0.0,
            ),
            &txt,
        ));
    }
    match (&notice, &panel.title) {
        (Some(s), Some(_)) => {
            // a small multiple's title, centred above its plot
            let fit = ((w - 2.0 * pad) / (size * 0.55)).floor().max(1.0) as usize;
            out.push(text(
                w / 2.0,
                pad + 7.0,
                clip_to(s, fit),
                size,
                &f.look.text,
                "middle",
                0.0,
            ));
        }
        (Some(s), None) => push_notice(&mut out, &f.look, s, pad, w),
        _ => {}
    }
    if legend {
        let at = if below {
            foot_of(true) - pad + f.look.legend_gap()
        } else {
            head
        };
        more.view = push_legend(
            &mut out,
            &f.look,
            &legend_title_of(spec, data),
            &items,
            pad,
            at,
            w,
            &tl,
            size,
            data.legend_first,
        );
    }
    (out, hits)
}

/// What a chart in a low place leaves out (`crate::room`): its axis titles, and its legend's row, for
/// a column at the side; whether the legend is still drawn.
fn give_way(spec: &mut Spec, panel: &Panel, w: f64, h: f64) -> bool {
    if panel.title.is_some() {
        return true;
    }
    if !room::titled(h) {
        spec.x.title = None;
        spec.y.title = None;
        spec.y2.title = None;
    }
    let row = if spec.legend_below { "Bottom" } else { "Top" };
    let place = if side_legend::aside(spec.legend_side) {
        spec.legend_side
    } else {
        room::legend(row, w, h)
    };
    if side_legend::aside(place) {
        spec.legend_side = place;
    }
    !place.is_empty()
}

/// The line saying how many small multiples of `total` are left out where at most `most` are drawn.
fn panels_notice(total: usize, most: usize, lang: &str) -> String {
    crate::visual_words::fill(
        lang,
        "{0} of {1} small multiples not drawn: at most {2}",
        &[
            &total.saturating_sub(most).to_string(),
            &total.to_string(),
            &most.to_string(),
        ],
    )
}

/// Small multiples (docs/formats/spec-visual.md "Small multiples"): one panel per value of the
/// `facet` role (in the order the values first come, at most [`MAX_PANELS`]) in a grid, each
/// laid out as the spec over its rows and titled with its value; the notice line and the legend
/// above the grid (`beside`: the legend is drawn already, in its column). The panels without room are
/// left out, the last ones first, and counted (`left`). With shared scales every panel has every category (each once, in the data's
/// order, sorted by the totals over the panels) and the same y, right y and x domains.
fn layout_facets(
    given: &Spec,
    data: &SpecData,
    (w, h): (f64, f64),
    theme: &Value,
    beside: bool,
    more: &mut More,
    left: &mut usize,
) -> (Vec<Prim>, Vec<Hit>) {
    let mut out = Vec::new();
    let mut hits = Vec::new();
    if !(w.is_finite() && h.is_finite()) {
        return (out, hits);
    }
    let n = data.rows();
    let blank = Cat::Text(String::new());
    let cat = |i: usize| data.cats.get(i).unwrap_or(&blank);
    // the panels, in the order their values first come
    let mut keys: Vec<Cat> = Vec::new();
    let mut panel_of: Vec<usize> = Vec::with_capacity(n);
    for i in 0..n {
        let c = data.facets.get(i).unwrap_or(&blank);
        let k = match keys.iter().position(|x| x == c) {
            Some(k) => k,
            None => {
                keys.push(c.clone());
                keys.len() - 1
            }
        };
        panel_of.push(k);
    }
    let shown = keys.len().min(MAX_PANELS);
    let drawn = |i: usize| panel_of.get(i).is_some_and(|p| *p < shown);
    let independent = given.facet.independent;
    let look = given.look(theme, data);
    let size = look.name;
    let pal = if given.own_palette {
        given.palette.clone()
    } else {
        look.palette.clone()
    };
    let (mut spec, hidden) = resolve(given, data, &pal);
    let by_name = Named::of(&look);
    named_marks(&mut spec, data, &by_name);
    let tl = text_set(&spec, "legend", size, &look.text);
    let pad = spec.padding;
    // the categories every panel shares: each once, in the data's order, sorted by their totals
    let mut union: Vec<Cat> = Vec::new();
    for i in (0..n).filter(|i| drawn(*i)) {
        let c = cat(i);
        if !union.contains(c) {
            union.push(c.clone());
        }
    }
    let sort = given.x.sort.filter(|_| given.x.scale == ScaleKind::Band);
    if !independent && let Some(sort) = sort {
        let sums = (0..data.values.len())
            .map(|k| {
                union
                    .iter()
                    .map(|u| {
                        (0..n)
                            .filter(|i| drawn(*i) && cat(*i) == u)
                            .filter_map(|i| data.value(k, i))
                            .fold(None, |a: Option<f64>, v| Some(a.unwrap_or(0.0) + v))
                    })
                    .collect()
            })
            .collect();
        let totals = SpecData {
            cats: union.clone(),
            values: sums,
            highlights: Vec::new(),
            tints: Vec::new(),
            facets: Vec::new(),
            ..data.clone()
        };
        let order = sort_order(given, &totals, sort);
        union = order.iter().filter_map(|i| union.get(*i).cloned()).collect();
    }
    // each panel's data and the data row of each of its rows
    let mut panels: Vec<(SpecData, Vec<Option<usize>>)> = Vec::new();
    for p in 0..shown {
        let rows: Vec<usize> = (0..n).filter(|i| panel_of.get(*i) == Some(&p)).collect();
        let (cats, map): (Vec<Cat>, Vec<Option<usize>>) = if independent {
            (
                rows.iter().map(|i| cat(*i).clone()).collect(),
                rows.iter().map(|i| Some(*i)).collect(),
            )
        } else {
            (
                union.clone(),
                union
                    .iter()
                    .map(|u| rows.iter().copied().find(|i| cat(*i) == u))
                    .collect(),
            )
        };
        let mut d = subset(data, cats, &map);
        if independent && !crate::look::whole_areas(theme) {
            let place = |i: &usize| union.iter().position(|u| u == cat(*i)).unwrap_or(*i);
            d.tints = rows.iter().map(place).collect();
        }
        panels.push((d, map));
    }
    // shared scales: the domains over every panel
    let mut shared = Panel::default();
    if !independent {
        let (mut yl, mut yr, mut xv) = (Vec::new(), Vec::new(), Vec::new());
        for (d, _) in &panels {
            let st = stack_bases(&spec, d, d.rows());
            yl.extend(y_values(&spec, d, &st, false));
            yr.extend(y_values(&spec, d, &st, true));
            if spec.x.scale != ScaleKind::Band {
                xv.extend(x_values(&spec, d));
            }
        }
        shared.y = Some(domain(&yl, spec.y.zero, spec.y.min, spec.y.max, 5.0));
        if spec.marks.iter().any(|m| m.right) {
            shared.y2 = Some(domain(&yr, spec.y2.zero, spec.y2.min, spec.y2.max, 5.0));
        }
        if spec.x.scale != ScaleKind::Band {
            let count = if spec.x.scale == ScaleKind::Time { 4.0 } else { 5.0 };
            shared.x = Some(domain(&xv, spec.x.zero, spec.x.min, spec.x.max, count));
        }
    }
    // the notice line and the legend above the grid
    let mut notes = Vec::new();
    if hidden > 0 {
        notes.push(notice_text(hidden, data.values.len().min(MAX_VALUES), &data.lang));
    }
    if keys.len() > shown {
        notes.push(panels_notice(keys.len(), shown, &data.lang));
    }
    let none: Vec<Option<usize>> = vec![None; union.len()];
    let items = if beside {
        Vec::new()
    } else {
        legend_items(&spec, &subset(data, union.clone(), &none), &pal, &by_name)
    };
    let mut legend = spec.legend.unwrap_or(true) && !items.is_empty() && look.pass != Pass::Chart;
    if legend && look.pass == Pass::Key {
        more.key = Some(described(&spec, data, &look, &items));
    }
    if legend {
        let drawn = with_side(
            &spec,
            data,
            &look,
            &items,
            (w, h),
            false,
            &mut more.view,
            &mut |room| layout_facets(given, data, (room, h), theme, true, &mut More::default(), left),
        );
        if let Some(drawn) = drawn {
            return drawn;
        }
    }
    let half = pad / 2.0;
    let mut pspec = given.clone();
    pspec.padding = half;
    if !independent {
        // the shared categories are already in order
        pspec.x.sort = None;
    }
    let head_of = |n: bool| pad + if n { 14.0 } else { 0.0 };
    let below = spec.legend_below;
    let legend_h = 18.0 + look.legend_gap() + (tl.size - size);
    let top_of = |n: bool, legend: bool| head_of(n) + if legend { legend_h } else { 0.0 };
    // the grid of `count` panels under a notice and a legend: about square unless the spec gives its
    // columns, panels inset by half the padding: its top, columns and a panel's sides
    let grid = |count: usize, notice: bool, legend: bool| {
        let gy = top_of(notice, legend && !below) - half;
        let foot = h - if legend && below { legend_h } else { 0.0 };
        let cols = given
            .facet
            .columns
            .unwrap_or_else(|| (count as f64).sqrt().ceil() as usize)
            .clamp(1, count.max(1));
        let cw = (w - pad) / cols as f64;
        let ch = (foot - half - gy) / count.div_ceil(cols).max(1) as f64;
        (gy, cols, cw, ch)
    };
    let panel = |p: usize| Panel {
        title: Some(
            keys.get(p)
                .map_or_else(String::new, |k| label_in(Some(k), &data.facet_format, &data.lang)),
        ),
        count: shown,
        ..shared.clone()
    };
    // the most panels that have the room for a plot (every panel of a grid has the same)
    let fits = |notice: bool, legend: bool| {
        (1..=shown).rev().find(|count| {
            let (_, _, cw, ch) = grid(*count, notice, legend);
            panels.first().is_none_or(|(d, _)| {
                let (prims, _) = layout_sorted(&pspec, d, cw, ch, theme, &panel(0), &mut More::default());
                !prims.is_empty()
            })
        })
    };
    let mut noted = !notes.is_empty();
    if h - top_of(noted, legend) < 8.0 {
        noted = false;
        legend = false;
    }
    let mut count = fits(noted, legend).unwrap_or(0);
    if count < shown && !noted {
        // (the line that says so takes its room)
        noted = true;
        count = fits(noted, legend).unwrap_or(0);
    }
    if count == 0 && shown > 0 {
        // a panel comes before the line and the legend
        noted = false;
        legend = false;
        count = fits(noted, legend).unwrap_or(0);
    }
    if count < shown {
        *left = keys.len() - count;
        notes.truncate(usize::from(hidden > 0));
        notes.push(panels_notice(keys.len(), count, &data.lang));
    }
    let notice = noted.then(|| notes.join("; "));
    if count == 0 && shown > 0 {
        return (out, hits);
    }
    panels.truncate(count);
    let head = head_of(notice.is_some());
    let foot = h - if legend && below { legend_h } else { 0.0 };
    let (gy, cols, cw, ch) = grid(count, notice.is_some(), legend);
    for (p, (d, map)) in panels.iter().enumerate() {
        let px = half + cw * (p % cols) as f64;
        let py = gy + ch * (p / cols) as f64;
        let (prims, phits) = layout_sorted(&pspec, d, cw, ch, theme, &panel(p), &mut More::default());
        let base = out.len();
        for hit in phits {
            if let Some(Some(row)) = map.get(hit.row) {
                hits.push(Hit {
                    row: *row,
                    prim: hit.prim.map(|k| k + base),
                    at: hit.at.map(|(x, y)| (r2(x + px), r2(y + py))),
                    ..hit
                });
            }
        }
        out.extend(prims.into_iter().map(|q| q.shifted(px, py)));
    }
    if let Some(s) = &notice {
        push_notice(&mut out, &look, s, pad, w);
    }
    if legend {
        let at = if below {
            foot - pad + look.legend_gap()
        } else {
            head
        };
        more.view = push_legend(
            &mut out,
            &look,
            &legend_title_of(&spec, data),
            &items,
            pad,
            at,
            w,
            &tl,
            size,
            data.legend_first,
        );
    }
    (out, hits)
}

/// The points of a line or an area by run: a missing value ends one.
fn runs_of(f: &Frame<'_>, m: &Mark, mi: usize) -> Vec<Vec<(f64, f64, usize)>> {
    let mut runs: Vec<Vec<(f64, f64, usize)>> = vec![Vec::new()];
    for i in 0..f.n {
        let p = match (&m.x, &m.y) {
            // a stacked mark's point is its segment's end, kept inside the axis
            (Some(xe), Some(ye)) => f.x_pos(xe, i).zip(f.y_value(ye, i).map(|v| {
                f.stack_at(mi, i)
                    .map_or_else(|| f.ys(v), |s| f.ys_kept(s.0 + s.1))
            })),
            _ => None,
        };
        match p {
            Some((x, y)) => {
                if let Some(r) = runs.last_mut() {
                    r.push((r2(x), r2(y), i));
                }
            }
            None => {
                if runs.last().is_some_and(|r| !r.is_empty()) {
                    runs.push(Vec::new());
                }
            }
        }
    }
    runs.retain(|r| !r.is_empty());
    runs
}

/// The value whose highlighted part a bar or an area from zero draws over its dimmed whole, when another
/// visual highlights this one.
fn lit_value(f: &Frame<'_>, m: &Mark) -> Option<usize> {
    match (&m.y, &m.y2) {
        (Some(Enc::Field(Ref::Value(k))), None) if f.data.highlighted() => Some(*k),
        _ => None,
    }
}

/// [`lit_value`] of an area; `None` in a version of the visual that only dims its points.
fn lit_area(f: &Frame<'_>, m: &Mark) -> Option<usize> {
    lit_value(f, m).filter(|_| !f.look.whole_areas)
}

/// The share of its value that is highlighted at row `i`, 0 to 1.
fn lit_share(f: &Frame<'_>, m: &Mark, i: usize) -> f64 {
    let Some((k, v)) = lit_value(f, m).and_then(|k| Some((k, f.data.value(k, i)?))) else {
        return 0.0;
    };
    crate::look::part(v, f.data.highlight(k, i)).map_or(0.0, |p| p / v)
}

/// A stacked area's layer over one run of its points: a polygon for each stretch of its values
/// of 0 or more on the rises and one for each stretch of its negative values under the falls, a
/// stretch reaching the next point of the other side at no height, so the layers of a row never
/// cover each other. A point alone between missing ones is an upright stroke of its height. `lit`: the
/// highlighted part alone of each value, over the layer.
fn stacked_area(
    f: &Frame<'_>,
    m: &Mark,
    mi: usize,
    r: &[(f64, f64, usize)],
    c: &str,
    lit: bool,
    out: &mut Vec<Prim>,
) {
    let behind = !lit && lit_area(f, m).is_some();
    // the ends of the layer on one side at the run's point `k`
    let ends = |k: usize, below: bool| -> Option<(f64, f64, f64, bool)> {
        let (x, _, i) = r.get(k)?;
        let (from, len, _) = f.stack_at(mi, *i)?;
        let (from, to, there) = if (len < 0.0) == below {
            let high = if lit { len * lit_share(f, m, *i) } else { len };
            (from, from + high, high != 0.0)
        } else {
            // the other side's total of the marks before this one: this layer is flat there
            let at = f.side_total(mi, *i, below);
            (at, at, false)
        };
        let ys = |v: f64| r2(f.ys_kept(v));
        Some((*x, ys(to), ys(from), there))
    };
    if let [(x, _, i)] = r {
        if let Some((from, len, _)) = f.stack_at(mi, *i).filter(|_| !lit) {
            let (y0, y1) = (f.ys_kept(from), f.ys_kept(from + len));
            out.push(line(*x, y0, *x, y1, c, 3.0));
        }
        return;
    }
    for below in [false, true] {
        let side: Vec<_> = (0..r.len()).filter_map(|k| ends(k, below)).collect();
        let there = |k: Option<usize>| k.and_then(|k| side.get(k)).is_some_and(|e| e.3);
        let mut piece: Vec<(f64, f64, f64)> = Vec::new();
        for (k, (x, to, from, _)) in side.iter().enumerate() {
            let near = there(Some(k)) || there(k.checked_sub(1)) || there(k.checked_add(1));
            if near {
                piece.push((*x, *to, *from));
            }
            // a stretch ends where this side has no height before the next point
            let ends = !near || k + 1 == side.len() || !(there(Some(k)) || there(k.checked_add(1)));
            if ends && !piece.is_empty() {
                let mut points: Vec<(f64, f64)> = piece.iter().map(|(x, to, _)| (*x, *to)).collect();
                points.extend(piece.iter().rev().map(|(x, _, from)| (*x, *from)));
                let layer = Prim::Poly {
                    points,
                    fill: c.to_string(),
                    opacity: m.opacity,
                    ink: ink_of(m, mi),
                    deco: Deco {
                        mark: identity::Mark::Area,
                        ..Deco::default()
                    },
                };
                out.push(match behind {
                    true => crate::look::dim(layer).inked(Ink::Empty),
                    false => layer,
                });
                piece.clear();
            }
        }
    }
}

/// A value to write over the marks: its primitives (a chip, then its text), its row and its place;
/// `within` its own mark, or clear of the bars.
struct Label {
    prims: Vec<Prim>,
    row: usize,
    at: [f64; 4],
    within: bool,
    /// It is over its mark (`mi`), and may go higher.
    over: Option<usize>,
}

/// What the marks leave to write over them, and the room they take.
struct Over {
    labels: Vec<Label>,
    taken: room::Taken,
    /// The lines of the marks, and their dots.
    lines: crate::clear::Clear,
}

/// How far over its place a value goes to keep clear of another mark's line, and by which step.
const RISE: f64 = 36.0;
const RISE_STEP: f64 = 2.0;

// The primitives of one mark.
/// Bar, rectangle or point `p` with the border the spec sets (`outline`).
fn bordered(f: &Frame<'_>, mut p: Prim) -> Prim {
    let o = &f.spec.outline;
    if o.show
        && let Prim::Rect { deco, .. } | Prim::Circle { deco, .. } = &mut p
    {
        deco.stroke = o.color.clone().unwrap_or_else(|| f.look.label.to_string());
        deco.sw = r2(o.width);
        deco.own = true;
    }
    p
}

/// `slot`: how many bar slots a band has, and this mark's.
fn mark(
    f: &Frame<'_>,
    m: &Mark,
    mi: usize,
    slot: (usize, usize),
    out: &mut Vec<Prim>,
    hits: &mut Vec<Hit>,
    over: &mut Over,
) {
    let n = f.n;
    // the data labels' text settings (their colour by default: the look's ink, on a chip when it
    // has one)
    let tl = text_set(f.spec, "labels", f.look.value, "");
    // `bar`: the foot and the width of the upright bar under the label, and its colour
    let mut label =
        |f: &Frame<'_>, i: usize, x: f64, y: f64, side: char, gap: f64, bar: Option<(f64, f64, &str)>| {
            if let Some(s) = f.label_text(m, i) {
                let wide = est(&s, tl.size) + if f.look.pills { 10.0 } else { 0.0 };
                // a bar up to the visual's top has its value inside it, else none
                let high = tl.size + if f.look.pills { 6.0 } else { 0.0 };
                let top = y - gap - (tl.size - 10.0) / 2.0 - high / 2.0;
                let (y, side, ink) = match bar {
                    Some((foot, width, c)) if side == 'n' && top < 0.0 => {
                        if foot - y < high + 4.0 || width < wide {
                            return;
                        }
                        (y + high / 2.0 + 3.0, 'c', Some(f.look.on(c, c)))
                    }
                    _ => (y, side, None),
                };
                // the label of a mark at the right end stays inside the visual
                let x = if matches!(side, 'n' | 's') {
                    let half = est(&s, tl.size) / 2.0 + if f.look.pills { 5.0 } else { 0.0 };
                    // (and that of one at the left end clear of the axis's values)
                    x.min((f.right + crate::chart_pack::PAD - half).max(half))
                        .max(f.left - 3.0 + half)
                } else {
                    x
                };
                let mut drawn = Vec::new();
                let t = f.look.value_label(&mut drawn, x, y, s, side, gap, tl.size);
                let mut at = [0.0; 4];
                if let Some(p) = drawn.get_mut(t) {
                    if let Prim::Text { fill, x, y, font, .. } = p {
                        if !tl.color.is_empty() {
                            font.inked = true;
                            fill.clone_from(&tl.color);
                        } else if let Some(ink) = ink.filter(|_| !f.look.pills) {
                            *fill = ink;
                        }
                        at = [*x - wide / 2.0, *y - high / 2.0, *x + wide / 2.0, *y + high / 2.0];
                    }
                    *p = styled(p.clone(), &tl);
                }
                over.labels.push(Label {
                    prims: drawn,
                    row: i,
                    at,
                    within: side == 'c',
                    over: (side == 'n').then_some(mi),
                });
            }
        };
    // what tells row i's series, category or value in high contrast
    let told = |i: usize| match &m.color {
        Some(Color::ByValue(r, _, _)) => match f.t_of(*r, i) {
            Some(t) if m.kind == MarkType::Rect => Ink::Size(t),
            _ => Ink::Plain,
        },
        Some(Color::ByCategory) => ink_of(m, f.data.tint(i)),
        _ => ink_of(m, mi),
    };
    // the primitive just pushed is row i's (`fade`: dimmed when the row is not highlighted)
    let hit_as = |hits: &mut Vec<Hit>, out: &[Prim], i: usize, fade: bool| {
        hits.push(Hit {
            row: i,
            prim: out.len().checked_sub(1),
            at: None,
            label: false,
            fade,
            line: None,
        });
    };
    let hit = |hits: &mut Vec<Hit>, out: &[Prim], i: usize| hit_as(hits, out, i, f.data.faded(i));
    match m.kind {
        MarkType::Bar | MarkType::Rect => {
            let (nb, j) = if m.kind == MarkType::Bar { slot } else { (1, 0) };
            for i in 0..n {
                let Some(v) = m.y.as_ref().and_then(|e| f.y_value(e, i)) else {
                    continue;
                };
                let (x0, x1) = match (&f.x, &m.x, &m.x2) {
                    (None, _, _) => {
                        let (x0, bw) = f.band(i);
                        let sub = bw / nb as f64;
                        (x0 + sub * j as f64, x0 + sub * (j as f64 + 1.0))
                    }
                    (Some(_), Some(a), Some(b)) => {
                        let (Some(a), Some(b)) = (f.x_value(a, i), f.x_value(b, i)) else {
                            continue;
                        };
                        let (a, b) = (f.xs(a), f.xs(b));
                        (a.min(b), a.max(b))
                    }
                    _ => continue,
                };
                // a stacked segment starts where the one below it ends; only the outermost of
                // its side keeps the rounded end
                let seg = f.stack_at(mi, i);
                let base = match seg {
                    Some((b, _, _)) => f.ys(b.clamp(f.y.lo, f.y.hi)),
                    None => f.base(m, i),
                };
                let from = seg.map_or(0.0, |s| s.0);
                // the segment's length: the value, or its share in a 100 % stack
                let len = seg.map_or(v, |s| s.1);
                let c = f.color_at(m, mi, i);
                let draw = |v: f64| {
                    let yv = f.ys(from + v);
                    let (y0, y1) = (yv.min(base), yv.max(base));
                    let mut p = if m.kind == MarkType::Bar {
                        f.look
                            .bar(x0, y0, x1 - x0, y1 - y0, &c, if yv <= base { "b" } else { "t" })
                    } else {
                        f.look
                            .tile(x0, y0, x1 - x0, y1 - y0, &c, f.look.radius() / 2.0, false)
                    };
                    if let Prim::Rect { opacity, deco, .. } = &mut p {
                        *opacity = m.opacity;
                        if seg.is_some_and(|s| !s.2) {
                            deco.rx = 0.0;
                            deco.sq = "";
                        }
                    }
                    bordered(f, p)
                };
                // highlighted: a bar of a value from zero draws its highlighted part over the
                // dimmed full value; other bars are dimmed with their row
                match lit_value(f, m) {
                    Some(k) => {
                        out.push(crate::look::dim(draw(len)).inked(Ink::Empty));
                        hit_as(hits, out, i, false);
                        let pv = crate::look::part(v, f.data.highlight(k, i))
                            .map(|p| if m.percent { p * len / v } else { p });
                        if let Some(pv) = pv {
                            out.push(draw(pv).inked(told(i)));
                            hit_as(hits, out, i, false);
                        }
                    }
                    None => {
                        out.push(draw(len).inked(told(i)));
                        hit(hits, out, i);
                    }
                }
                let yv = f.ys(from + len);
                let (y0, y1) = (yv.min(base), yv.max(base));
                let upright = m.kind == MarkType::Bar && f.x.is_none();
                if upright {
                    over.taken.bar(x0, x1, y0, y1);
                }
                let bar = upright.then_some((y1, x1 - x0, c.as_str()));
                if seg.is_some() {
                    // a stacked segment's label sits in its middle
                    label(f, i, (x0 + x1) / 2.0, (y0 + y1) / 2.0, 'c', 0.0, None);
                } else if yv <= base {
                    label(f, i, (x0 + x1) / 2.0, y0, 'n', 7.0, bar);
                } else {
                    label(f, i, (x0 + x1) / 2.0, y1, 's', 7.0, None);
                }
            }
        }
        MarkType::Line | MarkType::Area => {
            let runs = runs_of(f, m, mi);
            let c = f.mark_color(m, mi);
            for r in &runs {
                if m.kind == MarkType::Line {
                    let points: Vec<(f64, f64)> = r.iter().map(|(x, y, _)| (*x, *y)).collect();
                    over.lines.line(mi, &points);
                    let modern = !f.look.minimal();
                    if r.len() >= 2 {
                        out.push(Prim::Path {
                            points: r.iter().map(|(x, y, _)| (*x, *y)).collect(),
                            stroke: c.clone(),
                            width: r2(f.size_at(
                                m,
                                0,
                                if f.look.earlier && modern {
                                    2.5
                                } else {
                                    f.look.line_width()
                                },
                            )),
                            ink: Ink::Dash(mi),
                        });
                    }
                    // Modern and Bold: a marker on each point of a short line, ringed in the
                    // surface; a stacked line's lone point has one in every look
                    if (modern && r.len() <= MAX_LINE_DOTS) || (m.stack && r.len() == 1) {
                        for (x, y, _) in r {
                            out.push(f.look.dot(*x, *y, 3.5, &c, 1.0));
                        }
                    }
                } else if !m.stack {
                    // (the stacked areas are drawn together: `layout_rows`)
                    let filled = |r: &[(f64, f64, usize)]| {
                        let mut pts: Vec<(f64, f64)> = r.iter().map(|(x, y, _)| (*x, *y)).collect();
                        for (x, _, i) in r.iter().rev() {
                            pts.push((*x, r2(f.base(m, *i))));
                        }
                        Prim::Poly {
                            points: pts,
                            fill: c.clone(),
                            opacity: m.opacity,
                            ink: Ink::Veil(mi),
                            deco: Deco {
                                mark: identity::Mark::Area,
                                ..Deco::default()
                            },
                        }
                    };
                    match lit_area(f, m) {
                        None => out.push(filled(r)),
                        // highlighted: its part over the dimmed whole, down to the base where a row has none
                        Some(k) => {
                            out.push(crate::look::dim(filled(r)).inked(Ink::Empty));
                            let part = |i: usize| {
                                let v = f.data.value(k, i).unwrap_or(0.0);
                                crate::look::part(v, f.data.highlight(k, i)).unwrap_or(0.0)
                            };
                            let lit: Vec<(f64, f64, usize)> =
                                r.iter().map(|(x, _, i)| (*x, r2(f.ys(part(*i))), *i)).collect();
                            if lit.iter().any(|(_, _, i)| part(*i) != 0.0) {
                                out.push(filled(&lit));
                            }
                        }
                    }
                }
                for (x, y, i) in r {
                    hits.push(Hit {
                        row: *i,
                        prim: None,
                        at: Some((*x, *y)),
                        label: false,
                        fade: f.data.faded(*i),
                        line: Some(LineAt {
                            color: c.clone(),
                            reach: [f.left - x, f.top - y, f.right - x, f.bottom - y],
                        }),
                    });
                    match f.stack_at(mi, *i).filter(|_| m.kind == MarkType::Area) {
                        // a stacked area's label sits in the middle of its layer
                        Some(s) => {
                            let base = f.ys_kept(s.0);
                            label(f, *i, *x, (*y + base) / 2.0, 'c', 0.0, None);
                        }
                        None => label(f, *i, *x, *y, 'n', 8.0, None),
                    }
                }
            }
        }
        MarkType::Point | MarkType::Text => {
            for i in 0..n {
                let (Some(xe), Some(ye)) = (&m.x, &m.y) else {
                    break;
                };
                let Some(x) = f.x_pos(xe, i) else { continue };
                // a text mark on a text value: in the plot's middle, as there is no number
                let y = match f.y_value(ye, i) {
                    Some(v) => f.ys(v),
                    None if m.kind == MarkType::Text && f.text_at(ye, i) => (f.top + f.bottom) / 2.0,
                    None => continue,
                };
                if m.kind == MarkType::Point {
                    let r = f.size_at(m, i, 4.0);
                    let dot = f.look.dot(x, y, r, &f.color_at(m, mi, i), m.opacity);
                    out.push(bordered(f, dot).inked(told(i)));
                    hit(hits, out, i);
                    label(f, i, x, y, 'n', r + 6.0, None);
                } else if let Some(s) = f.label_text(m, i) {
                    let size = f.size_at(m, i, 11.0);
                    out.push(text(x, y, s, r2(size), &f.color_at(m, mi, i), "middle", 0.0));
                    hit(hits, out, i);
                }
            }
        }
        MarkType::Rule => {
            let c = f.mark_color(m, mi);
            let wd = f.size_at(m, 0, 1.0);
            match (&m.x, &m.y) {
                (None, Some(Enc::Num(v))) => {
                    let y = f.ys(*v);
                    out.push(line(f.left, y, f.right, y, &c, wd));
                }
                (None, Some(ye)) => {
                    for i in 0..n {
                        let Some(v) = f.y_value(ye, i) else { continue };
                        let y = f.ys(v);
                        let (x0, x1) = match &f.x {
                            None => {
                                let (x0, bw) = f.band(i);
                                (x0, x0 + bw)
                            }
                            Some(_) => match f.x_pos(&Enc::Field(Ref::Category), i) {
                                Some(x) => (x - 5.0, x + 5.0),
                                None => continue,
                            },
                        };
                        out.push(line(x0, y, x1, y, &c, wd));
                        hit(hits, out, i);
                    }
                }
                (Some(xe @ (Enc::Num(_) | Enc::Text(_))), None) => {
                    if let Some(x) = f.x_pos(xe, 0) {
                        out.push(line(x, f.top, x, f.bottom, &c, wd));
                    }
                }
                (Some(xe), None) => {
                    for i in 0..n {
                        if let Some(x) = f.x_pos(xe, i) {
                            out.push(line(x, f.top, x, f.bottom, &c, wd));
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// The golden tests' form of a layout.
pub fn layout_json(spec: &Spec, data: &SpecData, w: f64, h: f64) -> Value {
    Value::Array(layout(spec, data, w, h).iter().map(Prim::json).collect())
}

// ---------------------------------------------------------------------------------------------
// Drawing (report.render, PDF export, the app's canvas)
// ---------------------------------------------------------------------------------------------

fn rgb(c: &str) -> Rgb {
    Rgb::parse(c).unwrap_or(Rgb(0x55, 0x55, 0x55))
}

/// The report theme's data colours as `#RRGGBB` (what BIcraft's visuals follow by default).
pub(crate) fn theme_hex(ctx: &Ctx<'_>) -> Vec<String> {
    ctx.colors
        .iter()
        .take(16)
        .map(|c| format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2))
        .collect()
}

/// The report theme as BIcraft's visual `v` reads it: `{colors, background}` (`#RRGGBB`), and
/// `earlier` when the report holds a version of the visual with the earlier look.
pub(crate) fn theme_value(v: &Value, ctx: &Ctx<'_>) -> Value {
    let bg = format!("#{:02X}{:02X}{:02X}", ctx.bg.0, ctx.bg.1, ctx.bg.2);
    let mut theme = crate::look::theme_json_bg(&theme_hex(ctx), &bg);
    if crate::data::get(v, "earlier_look").as_bool() == Some(true) {
        theme["earlier"] = json!(true);
    }
    if crate::data::get(v, "whole_areas").as_bool() == Some(true) {
        theme["whole_areas"] = json!(true);
    }
    if let Some(id) = identity::of_visual(v) {
        theme["identity"] = id;
    }
    if let Some(a) = ctx.area.get() {
        theme["area"] = json!(a);
    }
    if ctx.probe.get() && !theme["identity"]["chartZone"].is_object() {
        theme["identity"]["chartZone"] = json!({"margin": 0});
    }
    theme
}

/// `f` at `weight` (400 keeps the font's own).
fn weighted(mut f: crate::fonts::Font, weight: u16) -> crate::fonts::Font {
    if weight != 400 {
        f.weight = weight;
    }
    f
}

/// A decorated shape (`shape(dx, dy, grow)`: the shape moved and grown): its soft shadow (three
/// widening translucent copies below it; none in high contrast), its fill (a vertical gradient
/// from `deco.grad` at `top` down to `fill` at `bottom`), then its edge at `alpha`, the mark's
/// own opacity (a dimmed mark's edge fades with it, as the SVG element's opacity fades its
/// stroke in Power BI).
#[allow(clippy::too_many_arguments)]
fn decorated(
    cv: &mut Canvas,
    shape: &dyn Fn(f32, f32, f32) -> Option<tiny_skia::Path>,
    top: f32,
    bottom: f32,
    fill: &str,
    opacity: f32,
    alpha: f32,
    deco: &Deco,
    assets: Option<&dyn crate::Assets>,
) {
    let worn = deco.worn.as_deref();
    if let Some(c) = worn.and_then(|w| w.cast.as_ref())
        && let Some(ink) = Rgb::parse(&c.color)
    {
        let (dx, dy, blur) = (c.x as f32, c.y as f32, c.blur as f32);
        let steps = if blur > 0.0 { 8 } else { 1 };
        for k in 1..=steps {
            let grow = if blur > 0.0 { blur * k as f32 / 8.0 } else { 0.0 };
            if let Some(p) = shape(dx, dy, grow) {
                cv.fill_path(&p, ink, c.opacity as f32 / steps as f32 * alpha);
            }
        }
    }
    let s = (deco.shadow as f32).clamp(0.0, 24.0);
    if s > 0.0 && !crate::canvas::high_contrast_on() {
        for k in 1..=3 {
            let grow = s * k as f32 / 6.0;
            if let Some(p) = shape(0.0, s / 3.0, grow) {
                cv.fill_path(&p, Rgb(0x10, 0x18, 0x28), 0.05 * opacity.clamp(0.0, 1.0));
            }
        }
    }
    let Some(p) = shape(0.0, 0.0, 0.0) else {
        return;
    };
    let base = rgb(fill);
    let across = worn.is_some_and(|w| w.turned);
    if let Some(pic) = worn.and_then(|w| w.pic.as_ref()) {
        crate::pictures::draw(cv, &p, pic, base, opacity, assets);
    }
    match (worn.and_then(|w| w.pat.as_ref()), Rgb::parse(&deco.grad)) {
        _ if worn.is_some_and(|w| w.pic.is_some()) => {}
        (Some(t), _) => crate::inks::pattern(cv, &p, t, opacity),
        (None, Some(t)) if across => {
            let b = p.bounds();
            cv.fill_gradient_between(&p, (t, base), (b.left(), 0.0), (b.right(), 0.0), opacity);
        }
        (None, Some(t)) => cv.fill_gradient(&p, t, base, top, bottom, opacity),
        (None, None) => cv.fill_path(&p, base, opacity),
    }
    if let Some(c) = Rgb::parse(&deco.stroke)
        && deco.sw > 0.0
    {
        cv.stroke(&p, c, alpha, deco.sw as f32, None);
    }
}

/// A bar whose free end leans by `s` pixels, all of them before the value: its furthest point is at
/// the value (paint.ts `slantPath`).
fn slant_path(x: f32, y: f32, w: f32, h: f32, s: f32, sq: &str) -> Option<tiny_skia::Path> {
    let (r, b) = (x + w, y + h);
    let pts = match sq {
        "b" => [(x, y + s), (r, y), (r, b), (x, b)],
        "t" => [(x, y), (r, y), (r, b), (x, b - s)],
        "l" => [(x, y), (r, y), (r - s, b), (x, b)],
        _ => [(x, y), (r, y), (r, b), (x + s, b)],
    };
    crate::canvas::poly(&pts, true)
}

/// `c` faded towards white to opacity `a`.
fn faded(c: Rgb, a: f64) -> Rgb {
    if a >= 1.0 {
        return c;
    }
    let ch = |x: u8| (f64::from(x) * a + 255.0 * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
    Rgb(ch(c.0), ch(c.1), ch(c.2))
}

fn pt(p: &[(f64, f64)]) -> Vec<(f32, f32)> {
    p.iter().map(|(x, y)| (*x as f32, *y as f32)).collect()
}

/// Draws the lines `prims` begins with when they are one trend, each from the end of the one before and in its ink, of
/// more points than a line takes ([`crate::sampling::MAX_POINTS`]): what shows of them. How many they are; none when they
/// are fewer, and in high contrast, which has inks of its own.
fn trend(cv: &mut Canvas, prims: &[Prim], a: f64, alpha: &dyn Fn(usize) -> f64) -> Option<usize> {
    if prims.len() <= crate::sampling::MAX_POINTS || crate::canvas::high_contrast_on() {
        return None;
    }
    let of = |p: &Prim| match p {
        Prim::Line {
            x1,
            y1,
            x2,
            y2,
            width,
            dash: None,
            ..
        } if *width > 0.0 => Some(((*x1, *y1), (*x2, *y2), *width)),
        _ => None,
    };
    let ink = |p: &Prim| match p {
        Prim::Line { stroke, .. } => stroke.clone(),
        _ => String::new(),
    };
    let (from, mut end, width) = of(prims.first()?)?;
    let stroke = ink(prims.first()?);
    let mut points = vec![(from.0 as f32, from.1 as f32), (end.0 as f32, end.1 as f32)];
    for (k, p) in prims.iter().enumerate().skip(1) {
        match of(p) {
            Some((b, e, w))
                if b == end && w == width && ink(p) == stroke && alpha(k).clamp(0.0, 1.0) == a =>
            {
                end = e;
                points.push((e.0 as f32, e.1 as f32));
            }
            _ => break,
        }
    }
    let n = points.len() - 1;
    if n <= crate::sampling::MAX_POINTS {
        return None;
    }
    for l in crate::sampling::in_pixels(points, cv.scale).windows(2) {
        if let [p, q] = l {
            cv.line_a(
                p.0,
                p.1,
                q.0,
                q.1,
                rgb(&stroke),
                a as f32,
                width as f32,
                None,
                false,
            );
        }
    }
    Some(n)
}

/// Which of the primitives are points that others hide wholly ([`crate::dots::covered`]): no list where there are
/// none, and where each is kept (an outline, high contrast).
fn covered(cv: &Canvas, prims: &[Prim], alpha: &dyn Fn(usize) -> f64) -> Vec<bool> {
    if prims.len() <= crate::crowd::MANY || cv.recording() || crate::canvas::high_contrast_on() {
        return Vec::new();
    }
    let mut at = Vec::new();
    let mut discs = Vec::new();
    for (i, p) in prims.iter().enumerate() {
        if let Prim::Circle {
            cx,
            cy,
            r,
            opacity,
            deco,
            ..
        } = p
            && deco.is_edge_alone()
        {
            at.push(i);
            discs.push(crate::dots::Disc {
                x: *cx,
                y: *cy,
                r: *r,
                past: deco.sw.max(0.0) / 2.0,
                opacity: opacity * alpha(i),
            });
        }
    }
    let mut out = vec![false; prims.len()];
    for (i, hidden) in at.into_iter().zip(crate::dots::covered(&discs)) {
        if let Some(o) = out.get_mut(i) {
            *o = hidden;
        }
    }
    out
}

/// Draws the primitives onto a visual's body, primitive `i` at opacity `alpha(i)` (a point the
/// selection leaves out is drawn at [`crate::hits::DIM`]; text is faded towards white).
pub(crate) fn draw_with(cv: &mut Canvas, prims: &[Prim], ctx: &Ctx<'_>, alpha: &dyn Fn(usize) -> f64) {
    // high contrast: the marks drawn with an ink, which a text over them keeps clear of
    let hc = crate::canvas::high_contrast_on();
    let mut under: Vec<(f64, f64, f64, f64)> = Vec::new();
    let mut drawn = 0;
    let covered = covered(cv, prims, alpha);
    for (i, p) in prims.iter().enumerate() {
        if i < drawn || covered.get(i) == Some(&true) {
            continue;
        }
        let a = alpha(i).clamp(0.0, 1.0);
        if let Some(n) = trend(cv, prims.get(i..).unwrap_or_default(), a, &|k| alpha(i + k)) {
            drawn = i + n;
            continue;
        }
        if crate::inks::draw(cv, p, a as f32) {
            under.extend(crate::inks::under_text(p));
            continue;
        }
        match p {
            Prim::Rect {
                x,
                y,
                w,
                h,
                fill,
                opacity,
                deco,
            } => {
                let (x, y, w, h) = (*x as f32, *y as f32, *w as f32, *h as f32);
                if !deco.role.is_empty() && crate::canvas::high_contrast_on() {
                    // a card or a label's chip: high contrast draws the plain marks only
                    continue;
                }
                if deco.plain() {
                    cv.rect(x, y, w, h, rgb(fill), (*opacity * a) as f32);
                } else {
                    let slant = deco.worn.as_ref().map_or(0.0, |w| w.slant as f32);
                    let shape = |dx: f32, dy: f32, grow: f32| {
                        if slant > 0.0 {
                            let (x, y) = (x - grow + dx, y - grow + dy);
                            return slant_path(x, y, w + 2.0 * grow, h + 2.0 * grow, slant, deco.sq);
                        }
                        corner_rect_path(
                            x - grow + dx,
                            y - grow + dy,
                            w + 2.0 * grow,
                            h + 2.0 * grow,
                            deco.rx as f32 + grow,
                            deco.sq,
                        )
                    };
                    let alpha = (*opacity * a) as f32;
                    decorated(cv, &shape, y, y + h, fill, alpha, a as f32, deco, ctx.assets);
                }
            }
            Prim::Line {
                x1,
                y1,
                x2,
                y2,
                stroke,
                width,
                dash,
                ..
            } => {
                // (an identity may draw no axis)
                if *width > 0.0 {
                    cv.line_a(
                        *x1 as f32,
                        *y1 as f32,
                        *x2 as f32,
                        *y2 as f32,
                        rgb(stroke),
                        a as f32,
                        *width as f32,
                        dash.map(|(on, off)| (on as f32, off as f32)),
                        false,
                    );
                }
            }
            Prim::Path {
                points,
                stroke,
                width,
                ..
            } => {
                // dimmed, a piece of a curve (a flow of a map) has flat ends: round ones would
                // show a dark bead where two lie over one another
                match crate::canvas::poly(&pt(points), false) {
                    Some(l) if a < 1.0 && points.len() == 2 => {
                        cv.stroke_plain(&l, rgb(stroke), a as f32, *width as f32, None)
                    }
                    Some(l) => cv.stroke(&l, rgb(stroke), a as f32, *width as f32, None),
                    None => {}
                }
            }
            Prim::Poly {
                points,
                fill,
                opacity,
                deco,
                ..
            } => {
                if deco.plain() {
                    cv.polygon(&pt(points), rgb(fill), (*opacity * a) as f32);
                } else if let Some(b) = crate::canvas::poly(&pt(points), true).map(|p| p.bounds()) {
                    let shape = |dx: f32, dy: f32, _: f32| {
                        let moved: Vec<(f32, f32)> = points
                            .iter()
                            .map(|(x, y)| (*x as f32 + dx, *y as f32 + dy))
                            .collect();
                        match moved.split_at_checked(deco.hole) {
                            Some((outer, hole)) if deco.hole > 0 => {
                                crate::canvas::rings_path([outer, hole].into_iter().map(<[_]>::to_vec))
                            }
                            _ => crate::canvas::poly(&moved, true),
                        }
                    };
                    decorated(
                        cv,
                        &shape,
                        b.top(),
                        b.bottom(),
                        fill,
                        (*opacity * a) as f32,
                        a as f32,
                        deco,
                        ctx.assets,
                    );
                }
            }
            Prim::Bands { bands, clip } => {
                if hc {
                    let l = bands.iter().flat_map(|b| &b.1).filter(|_| clip.is_empty());
                    for p in l.filter_map(|r| crate::canvas::poly(&pt(r), true)) {
                        cv.stroke_plain(&p, Rgb(0, 0, 0), a as f32, 0.5, None);
                    }
                    continue;
                }
                let of = |l: &[Outline]| crate::canvas::rings_path(l.iter().map(|r| pt(r)));
                let bands: Vec<(Rgb, tiny_skia::Path)> =
                    bands.iter().filter_map(|(c, l)| Some((rgb(c), of(l)?))).collect();
                match of(clip) {
                    None if !clip.is_empty() => {}
                    clip => cv.bands(bands, clip, a as f32),
                }
            }
            Prim::Circle {
                cx,
                cy,
                r,
                fill,
                opacity,
                deco,
            } => {
                if hc && deco.role == "disc" {
                    // (what an icon stands on: the icon has its own edge)
                    continue;
                }
                if deco.plain() || deco.role == "disc" {
                    cv.circle(
                        *cx as f32,
                        *cy as f32,
                        *r as f32,
                        Some((rgb(fill), (*opacity * a) as f32)),
                        None,
                    );
                } else {
                    let (cx, cy, r) = (*cx as f32, *cy as f32, (*r as f32).max(0.05));
                    // (a point of thousands, with its edge)
                    let edge = Rgb::parse(&deco.stroke).filter(|_| deco.sw > 0.0);
                    if let (Some(edge), true) = (edge, deco.is_edge_alone())
                        && cv.dot(
                            (cx, cy, r),
                            (rgb(fill), (*opacity * a) as f32),
                            Some((edge, a as f32, deco.sw as f32)),
                        )
                    {
                        continue;
                    }
                    let shape = |dx: f32, dy: f32, grow: f32| {
                        tiny_skia::PathBuilder::from_circle(cx + dx, cy + dy, r + grow)
                    };
                    decorated(
                        cv,
                        &shape,
                        cy - r,
                        cy + r,
                        fill,
                        (*opacity * a) as f32,
                        a as f32,
                        deco,
                        ctx.assets,
                    );
                }
            }
            Prim::Icon {
                x,
                y,
                side,
                art,
                stroke,
                cut,
            } => {
                let ink = if hc { Rgb(0, 0, 0) } else { rgb(stroke) };
                let at = (*x as f32, *y as f32, *side as f32);
                crate::value_icons::draw(cv, at, art, ink, a as f32, *cut);
            }
            Prim::Text {
                x,
                y,
                text,
                size,
                fill,
                anchor,
                rotate,
                weight,
                font: tf,
            } => {
                if hc
                    && *rotate == 0.0
                    && under
                        .iter()
                        .any(|b| *x >= b.0 && *x <= b.2 && *y >= b.1 && *y <= b.3)
                {
                    let wide = est(text, *size) + 2.0;
                    let left = match *anchor {
                        "middle" => x - wide / 2.0,
                        "end" => x - wide + 1.0,
                        _ => x - 1.0,
                    };
                    let (left, top) = (left as f32, (y - size / 2.0 - 1.0) as f32);
                    cv.rect(left, top, wide as f32, (*size + 2.0) as f32, Rgb::WHITE, 1.0);
                }
                if !tf.plate.is_empty() && !hc && !text.is_empty() {
                    let wide = est(text, *size) + 6.0;
                    let left = match *anchor {
                        "middle" => x - wide / 2.0,
                        "end" => x - wide + 3.0,
                        _ => x - 3.0,
                    };
                    let (left, top) = (left as f32, (y - size / 2.0 - 2.0) as f32);
                    let (wide, high) = (wide as f32, (*size + 4.0) as f32);
                    if *rotate == 0.0 {
                        cv.round_rect(left, top, wide, high, 3.0, Some((rgb(&tf.plate), a as f32)), None);
                    } else if let Some(p) = crate::canvas::round_rect_path(left, top, wide, high, 3.0) {
                        let about =
                            tiny_skia::Transform::from_rotate_at(*rotate as f32, *x as f32, *y as f32);
                        cv.fill_path_tf(&p, rgb(&tf.plate), a as f32, about);
                    }
                }
                let a = match *anchor {
                    "middle" => Anchor::Middle,
                    "end" => Anchor::End,
                    _ => Anchor::Start,
                };
                cv.text(
                    ctx.fonts,
                    &Text::new(
                        text,
                        weighted(
                            if tf.family.is_empty() {
                                font(ctx, *size as f32)
                            } else {
                                crate::fonts::Font::new(&tf.family, *size as f32)
                            },
                            *weight,
                        )
                        .italic(tf.italic)
                        .spaced(tf.spacing as f32)
                        .figures(tf.figures),
                        faded(rgb(fill), alpha(i).clamp(0.0, 1.0)),
                    )
                    .underline(tf.underline)
                    .halo((!tf.halo.is_empty()).then(|| rgb(&tf.halo)))
                    .anchor(a)
                    .base(Base::Central)
                    .rotate(*rotate as f32),
                    *x as f32,
                    *y as f32,
                );
            }
        }
    }
}

/// The body of a BIcraft Spec visual: its spec (the snapshot's `spec`) over its data; an error for a
/// spec that does not parse (the engine checks it before storing it).
pub(crate) fn spec_body(
    cv: &mut Canvas,
    v: &Value,
    ds: &Dataset,
    b: Bx,
    ctx: &Ctx<'_>,
) -> Result<Option<String>, String> {
    let mut spec = parse(crate::data::get(v, "spec"))?;
    if crate::reads_rtl(v) {
        crate::direction::set(&mut spec.style, "direction");
    }
    let mut data = if ds.empty {
        SpecData::default()
    } else {
        data_of(ds, &ctx.own_lang)
    };
    data.locale.clone_from(&ctx.locale);
    data.legend_first = ctx.scrolled_legend();
    let ((mut prims, hits), legend, zones, left) =
        laid_out(&spec, &data, f64::from(b.w), f64::from(b.h), &theme_value(v, ctx));
    crate::legends::push_bar(&mut prims, legend.as_ref(), ctx);
    // one target per data row: its marks, its line points and its labels (those the layout fades
    // in a target of their own); the selection ids are the category's (the TypeScript's
    // `categoryIds`)
    let mut targets: Vec<crate::own_hits::Target> = Vec::new();
    let mut of_row: std::collections::HashMap<(usize, bool), usize> = std::collections::HashMap::new();
    for h in &hits {
        let k = *of_row.entry((h.row, h.fade)).or_insert_with(|| {
            targets.push(crate::own_hits::Target {
                rows: vec![h.row],
                tip: crate::own_hits::row_tip(ds, h.row, ctx),
                faded: h.fade,
                ..crate::own_hits::Target::default()
            });
            targets.len() - 1
        });
        if let Some(t) = targets.get_mut(k) {
            t.prims.extend(h.prim);
            t.at.extend(h.at);
        }
    }
    read_lines(cv, &hits, &of_row, &mut targets, ctx);
    let ids = crate::own_hits::id_cols(ds, &["category", "facet"]);
    crate::own_hits::draw(cv, &prims, &targets, v, ds, &ids, ctx);
    crate::legends::regions(cv, legend.as_ref(), ctx);
    cv.zones = zones;
    let mut cuts = cuts_of(&spec, &data, left);
    if blank(&spec, &data, &hits) {
        cuts.nothing(false);
    }
    Ok(cuts.note())
}

/// Records the plots of the lines and areas in `hits` (one per small multiple), read at any height by the category
/// nearest in x ([`crate::hover`]). A row that is also a bar or a point keeps its own tooltip there.
fn read_lines(
    cv: &mut crate::canvas::Canvas,
    hits: &[Hit],
    of_row: &std::collections::HashMap<(usize, bool), usize>,
    targets: &mut [crate::own_hits::Target],
    ctx: &crate::data::Ctx<'_>,
) {
    use crate::hover::LinePoint;
    let target = |h: &Hit| of_row.get(&(h.row, h.fade)).copied();
    let marks: std::collections::HashSet<usize> = (hits.iter().filter(|h| h.prim.is_some() && !h.label))
        .filter_map(target)
        .collect();
    // each plot by its corner: its area and its lines' points
    let mut plots: Vec<([f64; 4], Vec<LinePoint>)> = Vec::new();
    for h in hits {
        let (Some((x, y)), Some(l), Some(of)) = (h.at, &h.line, target(h)) else {
            continue;
        };
        let Some(color) = crate::canvas::Rgb::from_value(&json!(l.color)) else {
            continue;
        };
        let [left, top, right, bottom] = l.reach;
        let area = [x + left, y + top, x + right, y + bottom];
        let point = LinePoint {
            x: x as f32,
            y: y as f32,
            color,
            of,
        };
        let here = |a: &[f64; 4]| (a[0] - area[0]).abs() < 1.0 && (a[1] - area[1]).abs() < 1.0;
        match plots.iter_mut().rev().find(|(a, _)| here(a)) {
            Some((_, l)) => l.push(point),
            None => plots.push((area, vec![point])),
        }
    }
    for ([left, top, right, bottom], points) in plots {
        let area = (
            left as f32,
            top as f32,
            (right - left) as f32,
            (bottom - top) as f32,
        );
        let tip = |of: usize| targets.get(of).map_or(&[][..], |t| t.tip.as_slice());
        let at = crate::hover::record_points(cv, ctx, area, points, &tip, (false, false));
        for (of, stop) in at {
            if let Some(t) = targets.get_mut(of).filter(|_| !marks.contains(&of)) {
                t.stop = Some(stop);
            }
        }
    }
}

#[cfg(test)]
#[path = "spec_tests.rs"]
mod tests;
