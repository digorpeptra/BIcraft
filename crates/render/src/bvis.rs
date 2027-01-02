//! BIcraft's own chart visuals (ROADMAP M12.3, docs/formats/bicraft-visuals.md): the histogram,
//! the bullet chart, the box plot and the dumbbell / slope chart, laid out into the Spec visual's
//! drawing primitives ([`Prim`]).
//!
//! Each layout is written twice: here, for `report.render`, PDF export and the app's canvas, and
//! in TypeScript for the custom visual that runs inside Power BI (`crates/engine/src/bvis/`).
//! Both compute the same primitives from the same data and options, which the engine's golden
//! tests compare (`tests/report/bvis_tests.rs`); any change here goes to the TypeScript too. As
//! for the Spec visual, the arithmetic is kept to what both languages compute alike and text
//! widths are estimated from the character count.
//!
//! The data is a list of columns, each bound to one of the visual's data roles (the snapshot's
//! `data`, or the golden tests' `{columns: [{role, name, values}]}`); the options are the
//! visual's format objects as plain JSON (`{bins: {count: 20}}`). Both are hostile: rows,
//! columns and texts are capped and every option is checked, a bad one falling back to its
//! default.

use serde_json::{Value, json};

use crate::canvas::Canvas;
use crate::charts::Bx;
use crate::data::{Ctx, Dataset};
pub(crate) use crate::fmt::FormatUnit;
use crate::inks::Ink;
use crate::legends::{Key, Place};
use crate::look::Look;
use crate::own_hits;
use crate::spec::{
    Domain, Prim, TextOpts, date_text, dressed, est, fmt_auto, fmt_fixed, local_num, parse_iso, r2, text,
    text_opts, tick_decimals,
};
use crate::zones::{self, Described, Drawing, Zones};

#[path = "bvis_box.rs"]
pub mod box_plot;
#[path = "bvis_bullet.rs"]
pub mod bullet;
#[path = "bvis_dumbbell.rs"]
pub mod dumbbell;
#[path = "bvis_histogram.rs"]
pub mod histogram;
#[path = "bvis_spread.rs"]
pub(crate) mod spread;

/// The visuals, by the kind the snapshot's `bicraft_visual.kind` names.
pub const KINDS: &[&str] = &["histogram", "bullet", "box_plot", "dumbbell"];
/// Most rows read.
pub use crate::cuts::MAX_ROWS;
/// Most columns read.
pub const MAX_COLUMNS: usize = 16;
/// Most characters of a text cell.
const MAX_CELL: usize = 200;

/// Padding around every visual.
pub(crate) const PAD: f64 = 8.0;

// ---------------------------------------------------------------------------------------------
// The data
// ---------------------------------------------------------------------------------------------

/// A cell: a number, a text (dates written `YYYY-MM-DD[ HH:MM]`) or blank.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Num(f64),
    Text(String),
    Null,
}

/// A column bound to a data role.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Column {
    pub role: String,
    pub name: String,
    /// The column's format string (its labels of dates are written with it).
    pub format: String,
    /// The language its labels are written in (`en`, `fr`…: the UI's, as Power BI's `host.locale`).
    pub lang: String,
    pub cells: Vec<Cell>,
    /// The highlighted part of each row (the data view's `highlights` of a value column, another
    /// visual's selection highlighting this one: docs/formats/bicraft-visuals.md "Highlights");
    /// `None` when nothing is highlighted.
    pub hl: Option<Vec<Cell>>,
    /// Each row's own format string, when its measure's is dynamic (else empty).
    pub own: Vec<Option<String>>,
    /// The tags of its values that have an icon (`crate::value_icons`).
    pub(crate) tags: Option<std::sync::Arc<crate::value_icons::Tags>>,
    /// Whether its rows do not add up to its total: a visual that adds them says so.
    pub not_adding: bool,
}

impl Column {
    /// Row `i`'s number (a finite one), else `None`.
    pub fn num(&self, i: usize) -> Option<f64> {
        match self.cells.get(i) {
            Some(Cell::Num(n)) if n.is_finite() => Some(*n),
            _ => None,
        }
    }

    /// Row `i`'s highlighted part (a finite number), else `None` (not highlighted).
    pub fn hl(&self, i: usize) -> Option<f64> {
        match self.hl.as_ref()?.get(i) {
            Some(Cell::Num(n)) if n.is_finite() => Some(*n),
            _ => None,
        }
    }

    /// Row `i`'s number `v` written with its own format string; `None` without one.
    pub(crate) fn own_text(&self, i: usize, v: f64, lang: &str) -> Option<String> {
        let f = self.own.get(i)?.as_deref().filter(|f| !f.trim().is_empty())?;
        number_text(v, f, lang)
    }

    /// Row `i` as text (numbers as `fmt_auto` writes them, blanks empty).
    pub fn text(&self, i: usize) -> String {
        match self.cells.get(i) {
            Some(Cell::Num(n)) => fmt_auto(*n),
            Some(Cell::Text(s)) => s.clone(),
            _ => String::new(),
        }
    }

    /// Row `i` as a label: a date or a number written with the column's format string (a year in `0` is
    /// 2017, not 2,017), a number without one with the culture's marks, else as [`Column::text`] writes it.
    pub fn label(&self, i: usize) -> String {
        match self.cells.get(i) {
            Some(Cell::Text(s)) => {
                if let Some(l) =
                    parse_iso(s).and_then(|ms| crate::fmt::date_label(ms, &self.format, &self.lang))
                {
                    return l;
                }
                if let Some(t) = &self.tags {
                    return t.on(s, s.clone());
                }
            }
            Some(Cell::Num(n)) => {
                return number_text(*n, &self.format, &self.lang)
                    .unwrap_or_else(|| local_num(&self.text(i), &self.lang));
            }
            Some(Cell::Null) => return crate::visual_words::word(&self.lang, "(Blank)").to_string(),
            None => {}
        }
        self.text(i)
    }
}

/// The visual's columns.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Data {
    pub cols: Vec<Column>,
    /// Colours set row by row (`object.property` to one `#RRGGBB` or `None` per row): a
    /// conditional format's results (the engine's `data.row_colors`, the data view's
    /// `categories[0].objects` in Power BI).
    pub fills: std::collections::BTreeMap<String, Vec<Option<String>>>,
    /// The reader's language tag, which `style.direction: auto` follows.
    pub locale: String,
    /// How many rows are read, and of how many when that is known, when some are not.
    pub unread: Option<(usize, Option<usize>)>,
    /// What the engine says of every row, when it gives some of them ([`crate::whole`]).
    pub whole: Value,
}

/// Most row-by-row colour properties read.
const MAX_FILLS: usize = 16;

/// A `#RRGGBB` colour in upper case, else `None`.
fn hex_of(v: &Value) -> Option<String> {
    v.as_str().filter(|c| is_color(c)).map(str::to_ascii_uppercase)
}

/// Row colours as `{"object.property": ["#RRGGBB" | null, …]}` (the golden tests' and the
/// engine's form).
pub(crate) fn fills_of(v: &Value) -> std::collections::BTreeMap<String, Vec<Option<String>>> {
    v.as_object()
        .into_iter()
        .flatten()
        .take(MAX_FILLS)
        .filter_map(|(k, l)| {
            let l = l.as_array()?;
            Some((k.clone(), l.iter().take(MAX_ROWS).map(hex_of).collect()))
        })
        .collect()
}

fn cell_text(s: &str) -> Cell {
    Cell::Text(s.chars().take(MAX_CELL).collect())
}

fn cell_of(v: &Value) -> Cell {
    match v {
        Value::Number(n) => n.as_f64().filter(|x| x.is_finite()).map_or(Cell::Null, Cell::Num),
        Value::String(s) => cell_text(s),
        Value::Bool(b) => Cell::Text(b.to_string()),
        _ => Cell::Null,
    }
}

impl Data {
    /// Whether the visual is read from right to left (the options' `style.direction` under the
    /// host's locale).
    pub(crate) fn turned(&self, o: Opts<'_>) -> bool {
        let direction = o.get("style", "direction").and_then(Value::as_str);
        crate::direction::turned(direction, &self.locale)
    }

    /// The golden tests' form: `{locale?, columns: [{role, name?, format?, values: [number |
    /// text | null], formats?: [text | null]}], unread?: {all}}`.
    pub fn from_json(v: &Value) -> Data {
        let given = v.get("columns").and_then(Value::as_array).into_iter().flatten();
        let given = given
            .take(MAX_COLUMNS)
            .filter_map(|c| c.get("values").and_then(Value::as_array).map(Vec::len))
            .max()
            .unwrap_or(0);
        let lang = v.get("locale").and_then(Value::as_str).unwrap_or("");
        let cols = v
            .get("columns")
            .and_then(Value::as_array)
            .map(|l| {
                l.iter()
                    .take(MAX_COLUMNS)
                    .map(|c| Column {
                        tags: None,
                        role: c.get("role").and_then(Value::as_str).unwrap_or("").to_string(),
                        name: c
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .chars()
                            .take(MAX_CELL)
                            .collect(),
                        format: format_of(c.get("format").and_then(Value::as_str).unwrap_or("")),
                        lang: lang_of(lang),
                        cells: c
                            .get("values")
                            .and_then(Value::as_array)
                            .map(|r| r.iter().take(MAX_ROWS).map(cell_of).collect())
                            .unwrap_or_default(),
                        hl: c
                            .get("highlights")
                            .and_then(Value::as_array)
                            .map(|r| r.iter().take(MAX_ROWS).map(cell_of).collect()),
                        own: c
                            .get("formats")
                            .and_then(Value::as_array)
                            .map(|r| {
                                r.iter()
                                    .take(MAX_ROWS)
                                    .map(|f| f.as_str().map(format_of))
                                    .collect()
                            })
                            .unwrap_or_default(),
                        not_adding: c.get("notAdding") == Some(&Value::Bool(true)),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Data {
            cols,
            fills: fills_of(v.get("fills").unwrap_or(&Value::Null)),
            locale: lang.chars().take(MAX_CELL).collect(),
            unread: crate::cuts::unread_of(v, given, MAX_ROWS),
            whole: v.get(crate::whole::KEY).cloned().unwrap_or_default(),
        }
    }

    /// Row `i`'s colour of property `key` (`object.property`) when a conditional format set
    /// one.
    pub fn row_color(&self, key: &str, i: usize) -> Option<&str> {
        self.fills.get(key)?.get(i)?.as_deref()
    }

    /// Rows: the longest column's.
    pub fn rows(&self) -> usize {
        self.cols
            .iter()
            .map(|c| c.cells.len())
            .max()
            .unwrap_or(0)
            .min(MAX_ROWS)
    }

    /// The `k`-th column of `role` (roles compared ignoring case).
    pub fn col(&self, role: &str, k: usize) -> Option<&Column> {
        self.cols
            .iter()
            .filter(|c| c.role.eq_ignore_ascii_case(role))
            .nth(k)
    }

    /// The columns of `role`.
    pub fn count(&self, role: &str) -> usize {
        self.cols
            .iter()
            .filter(|c| c.role.eq_ignore_ascii_case(role))
            .count()
    }

    /// Whether another visual's selection highlights this one (a column has `highlights`).
    pub fn highlighted(&self) -> bool {
        self.cols.iter().any(|c| c.hl.is_some())
    }

    /// Whether row `i` is highlighted: a value column has a highlighted part for it.
    pub fn lit(&self, i: usize) -> bool {
        self.cols.iter().any(|c| c.hl(i).is_some())
    }

    /// The units none of whose rows is highlighted while the visual is (drawn dimmed: the
    /// visuals whose marks have no highlighted part to draw, docs/formats/bicraft-visuals.md
    /// "Highlights").
    pub(crate) fn fade(&self, u: &mut Units) {
        if !self.highlighted() {
            return;
        }
        u.faded = u
            .units
            .iter()
            .enumerate()
            .filter(|(_, x)| !x.rows.iter().any(|r| self.lit(*r)))
            .map(|(k, _)| k)
            .collect();
    }
}

/// A number written with a measure's format string in language `lang` (the VB `FORMAT` rules,
/// as `numberText` in the visuals' runtime); `None` without a format, for a date's or for one that
/// writes nothing.
pub(crate) fn number_text(v: f64, f: &str, lang: &str) -> Option<String> {
    if f.trim().is_empty() || bicraft_locale::vb::is_date_format(f) {
        return None;
    }
    Some(crate::fmt::number_label(v, f, lang)).filter(|s| !s.is_empty())
}

/// A column's format string as the layouts read it (its first 200 characters).
fn format_of(f: &str) -> String {
    f.chars().take(MAX_CELL).collect()
}

/// The labels' language ([`crate::visual_words::lang_of`]).
fn lang_of(lang: &str) -> String {
    crate::visual_words::lang_of(lang).to_string()
}

/// The data of a visual's snapshot dataset: one column per bound field, with its role, labels
/// in the UI's language `lang`.
pub(crate) fn data_of(ds: &Dataset, lang: &str) -> Data {
    let cols = ds
        .cols
        .iter()
        .enumerate()
        .take(MAX_COLUMNS)
        .map(|(k, c)| {
            let date = c.is_date();
            Column {
                tags: None,
                role: c.role.clone(),
                name: c.name.chars().take(MAX_CELL).collect(),
                format: format_of(&c.fmt),
                lang: lang_of(lang),
                cells: ds
                    .rows
                    .iter()
                    .take(MAX_ROWS)
                    .map(|r| match r.get(k) {
                        Some(Value::String(s)) if date => parse_iso(s).map_or_else(
                            || cell_text(s),
                            |ms| Cell::Text(date_text(ms, (ms / 86_400_000.0).floor() * 86_400_000.0 != ms)),
                        ),
                        Some(v) => cell_of(v),
                        None => Cell::Null,
                    })
                    .collect(),
                // the highlights of a value column (the engine writes null under the grouping ones)
                hl: ds
                    .hl
                    .as_ref()
                    .filter(|_| c.kind == "measure" || c.kind == "aggregation")
                    .map(|h| {
                        (0..ds.rows.len().min(MAX_ROWS))
                            .map(|r| h.get(r).and_then(|x| x.get(k)).map_or(Cell::Null, cell_of))
                            .collect()
                    }),
                own: if c.has_own_formats() {
                    (0..ds.rows.len().min(MAX_ROWS))
                        .map(|r| ds.cf(r, k).map(|f| format_of(&f.fmt)))
                        .collect()
                } else {
                    Vec::new()
                },
                not_adding: c.not_adding,
            }
        })
        .collect();
    let unread = json!({"unread": crate::cuts::unread_value(ds)});
    Data {
        cols,
        locale: String::new(),
        fills: ds.row_colors.clone(),
        unread: crate::cuts::unread_of(&unread, ds.rows.len(), MAX_ROWS),
        whole: Value::Null,
    }
}

// ---------------------------------------------------------------------------------------------
// Options
// ---------------------------------------------------------------------------------------------

/// The visual's format objects as plain JSON: `{object: {property: value}}`.
#[derive(Debug, Clone, Copy)]
pub struct Opts<'a>(pub &'a Value);

impl Opts<'_> {
    fn get(&self, obj: &str, prop: &str) -> Option<&Value> {
        self.0.get(obj)?.get(prop)
    }

    /// A number within `lo..=hi`, else `def`.
    pub fn num(&self, obj: &str, prop: &str, def: f64, lo: f64, hi: f64) -> f64 {
        match self.get(obj, prop).and_then(Value::as_f64) {
            Some(v) if v.is_finite() => v.clamp(lo, hi),
            _ => def,
        }
    }

    /// A whole number within `lo..=hi` (rounded down), else `def`.
    pub fn int(&self, obj: &str, prop: &str, def: f64, lo: f64, hi: f64) -> f64 {
        self.num(obj, prop, def, lo, hi).floor()
    }

    /// One of the texts `items`, else the first.
    pub fn choice(&self, obj: &str, prop: &str, items: &[&'static str]) -> &'static str {
        let v = self.get(obj, prop).and_then(Value::as_str);
        let known = items.iter().copied().find(|i| Some(*i) == v);
        known.or(items.first().copied()).unwrap_or_default()
    }

    pub fn flag(&self, obj: &str, prop: &str, def: bool) -> bool {
        self.get(obj, prop).and_then(Value::as_bool).unwrap_or(def)
    }

    /// The look (`crate::look`): the `style` object's options and the theme the renderer adds
    /// as `$theme` (`{colors}`).
    pub fn look(&self) -> Look {
        let mut k = Look::of(self.0.get("style"), self.0.get("$theme"));
        k.align = crate::look::along(self.get("legend", "align"));
        k
    }

    /// A `#RRGGBB` colour (upper case), else `def`.
    pub fn color(&self, obj: &str, prop: &str, def: &str) -> String {
        match self.get(obj, prop).and_then(Value::as_str) {
            Some(c) if is_color(c) => c.to_ascii_uppercase(),
            _ => def.to_string(),
        }
    }

    /// The value axis's card (`axis`); `grid`: whether the visual draws gridlines when the option
    /// is not set.
    pub fn axis(&self, grid: bool) -> Axis {
        let bound = |p: &str| {
            self.get("axis", p)
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite())
        };
        Axis {
            start: bound("start"),
            end: bound("end"),
            gridlines: self.flag("axis", "gridlines", grid),
            title: self.flag("axis", "title", false),
        }
    }

    /// The lines and plot area around the data (`axis`, `colors.grid`, `plotArea`), by default
    /// the look's.
    pub fn lines(&self, k: &Look) -> Lines {
        let style = self.get("axis", "gridStyle").and_then(Value::as_str);
        let (show, width, own) = crate::identity::grid_of(k);
        Lines {
            hide: !show && !self.flag("axis", "gridlines", false),
            grid: self.color("colors", "grid", &k.grid),
            grid_width: self.num("axis", "gridWidth", width, 0.5, 10.0),
            grid_style: crate::chart_pack::GRID_STYLES
                .iter()
                .copied()
                .find(|s| Some(*s) == style)
                .unwrap_or(own),
            axis: self.color("axis", "color", &k.axis),
            plot: self.color("plotArea", "color", ""),
            plot_opacity: r2(1.0 - self.num("plotArea", "transparency", 0.0, 0.0, 100.0) / 100.0),
        }
    }

    /// Bar or point `p` with the border the options set (`outline`).
    pub(crate) fn outlined(&self, mut p: Prim, k: &Look) -> Prim {
        if self.flag("outline", "show", false)
            && let Prim::Rect { deco, .. } | Prim::Circle { deco, .. } = &mut p
        {
            deco.stroke = self.color("outline", "color", &k.label);
            deco.sw = r2(self.num("outline", "width", 1.0, 0.5, 10.0));
            deco.own = true;
        }
        p
    }

    /// The title `name` of the axis whose labels are text element `axis`: the settings of its own
    /// element (`xTitle`, `yTitle`), else the labels' font. Drawn when its show switch, else
    /// `show`, says so.
    pub(crate) fn title(&self, part: &str, axis: &str, k: &Look, name: String, show: bool) -> Title {
        let of = |p: &str| {
            self.0
                .get("$text")
                .and_then(|t| t.get(p))
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default()
        };
        let own = of(part);
        let mut all = of(axis);
        all.remove("show");
        all.extend(own.clone());
        let t = text_opts(&json!({"t": all}), "t", k.tick, &k.text);
        let s = if t.shown(show) { name } else { String::new() };
        // a size of its own takes the room it needs, the labels' keeps the row
        let sized = text_opts(&json!({"t": own}), "t", 0.0, &k.text).set.size;
        Title {
            h: if s.is_empty() {
                0.0
            } else {
                TITLE_H.max(sized + 5.0)
            },
            s,
            t,
        }
    }
}

/// The lines and plot area around the data ([`Opts::lines`]).
#[derive(Clone, Debug)]
pub struct Lines {
    pub grid: String,
    /// The identity draws no gridlines, and the visual does not ask for them.
    pub hide: bool,
    pub grid_width: f64,
    pub grid_style: &'static str,
    pub axis: String,
    /// The plot area's background (empty: none) and its opacity.
    pub plot: String,
    pub plot_opacity: f64,
}

/// An axis title: its text (empty: none), its settings and the height it takes.
#[derive(Clone, Debug)]
pub(crate) struct Title {
    pub s: String,
    pub t: TextOpts,
    pub h: f64,
}

impl Title {
    /// The title in a visual `h` high: none in a low one (`crate::room`).
    pub(crate) fn within(mut self, h: f64) -> Self {
        if !crate::room::titled(h) {
            self.s.clear();
            self.h = 0.0;
        }
        self
    }

    /// Draws the title along the bottom, its row ending at `foot`.
    pub(crate) fn below(&self, out: &mut Vec<Prim>, k: &Look, left: f64, right: f64, foot: f64) {
        if !self.s.is_empty() {
            let (x, y) = ((left + right) / 2.0, foot - self.h / 2.0);
            axis_title(out, k, &self.s, x, y, right - left, 0.0, &self.t);
        }
    }

    /// Draws the title at the left, read bottom to top.
    pub(crate) fn beside(&self, out: &mut Vec<Prim>, k: &Look, top: f64, bottom: f64) {
        if !self.s.is_empty() {
            let (x, y) = (PAD + self.h / 2.0, (top + bottom) / 2.0);
            axis_title(out, k, &self.s, x, y, bottom - top, -90.0, &self.t);
        }
    }
}

/// The plot area's background, when one is set (`role: plot`: left out in high contrast).
pub(crate) fn plot_back(out: &mut Vec<Prim>, l: &Lines, left: f64, right: f64, top: f64, bottom: f64) {
    if !l.plot.is_empty() {
        out.push(crate::chart_pack::plot_rect(
            left,
            top,
            right - left,
            bottom - top,
            &l.plot,
            l.plot_opacity,
        ));
    }
}

/// The names of the fields of `roles`, joined by commas (a value axis's title).
pub(crate) fn names_of(d: &Data, roles: &[&str]) -> String {
    let names: Vec<&str> = roles
        .iter()
        .filter_map(|r| d.col(r, 0))
        .map(|c| c.name.as_str())
        .filter(|n| !n.is_empty())
        .collect();
    names.join(", ")
}

/// A value's label: with the format string of the first of `roles` that has one (`0.0` writes
/// 39.8), else with up to two decimals.
pub(crate) fn value_text(d: &Data, roles: &[&str], v: f64, lang: &str) -> String {
    let f = roles
        .iter()
        .filter_map(|r| d.col(r, 0))
        .map(|c| c.format.as_str())
        .find(|f| !f.trim().is_empty());
    if let Some(f) = f
        && let Some(s) = number_text(v, f, lang)
    {
        return s;
    }
    local_num(&fmt_auto(v), lang)
}

/// The value axis's card (`axis`): its start and end (unset: from the data), gridlines and title.
#[derive(Clone, Copy, Debug)]
pub struct Axis {
    pub start: Option<f64>,
    pub end: Option<f64>,
    pub gridlines: bool,
    pub title: bool,
}

/// The value axis's scale over `vals`: the card's start and end, each moved out where it would
/// hide a value.
pub(crate) fn axis_domain(a: &Axis, vals: &[f64], zero: bool) -> Domain {
    let (mut lo, mut hi) = if zero {
        (0.0, 0.0)
    } else {
        (f64::INFINITY, f64::NEG_INFINITY)
    };
    for v in vals {
        lo = lo.min(*v);
        hi = hi.max(*v);
    }
    crate::spec::domain(
        vals,
        zero,
        a.start.map(|s| s.min(lo)),
        a.end.map(|e| e.max(hi)),
        5.0,
    )
}

/// The height an axis title takes.
pub(crate) const TITLE_H: f64 = 16.0;

/// An axis title: `s` centred on (x, y) in the axis text `t`, turned by `rotate`, clipped to
/// `room`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn axis_title(
    out: &mut Vec<Prim>,
    k: &Look,
    s: &str,
    x: f64,
    y: f64,
    room: f64,
    rotate: f64,
    t: &TextOpts,
) {
    out.push(dressed(
        text(
            x,
            y,
            fit(s, room, t.set.size),
            t.set.size,
            &k.text,
            "middle",
            rotate,
        ),
        t,
    ));
}

/// `#RRGGBB`.
pub fn is_color(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c.bytes().skip(1).all(|b| b.is_ascii_hexdigit())
}

// ---------------------------------------------------------------------------------------------
// Drawing helpers (the same in common.ts)
// ---------------------------------------------------------------------------------------------

pub(crate) fn path(points: &[(f64, f64)], stroke: &str, width: f64) -> Prim {
    Prim::Path {
        points: points.iter().map(|(x, y)| (r2(*x), r2(*y))).collect(),
        stroke: stroke.to_string(),
        width: r2(width),
        ink: Ink::Plain,
    }
}

/// A filled polygon (a violin, a notched box).
pub(crate) fn poly(points: &[(f64, f64)], fill: &str, opacity: f64) -> Prim {
    Prim::Poly {
        points: points.iter().map(|(x, y)| (r2(*x), r2(*y))).collect(),
        fill: fill.to_string(),
        opacity,
        ink: Ink::Plain,
        deco: crate::spec::Deco::default(),
    }
}

/// The Gaussian kernel density of the weighted values `(value, weight)` at `n` points from `lo` to
/// `hi` (docs/formats/bicraft-visuals.md "Density"): bandwidth `1.06 σ N^(−1/5)` (σ the weighted
/// standard deviation, N the total weight), each value's kernel cut at 8 bandwidths. `None` when
/// the values do not spread or the range is empty.
pub(crate) fn density(vals: &[(f64, f64)], lo: f64, hi: f64, n: usize) -> Option<Vec<f64>> {
    let total: f64 = vals.iter().map(|(_, w)| *w).sum();
    if !(total > 0.0 && hi > lo && n >= 2) {
        return None;
    }
    let mean = vals.iter().map(|(v, w)| v * w).sum::<f64>() / total;
    let var = vals.iter().map(|(v, w)| w * (v - mean) * (v - mean)).sum::<f64>() / total;
    let bw = 1.06 * var.sqrt() * total.powf(-0.2);
    if !(bw > 0.0 && bw.is_finite()) {
        return None;
    }
    let norm = 1.0 / (total * bw * 2.5066282746310002);
    let out = (0..n)
        .map(|i| {
            let x = lo + (hi - lo) * i as f64 / (n - 1) as f64;
            let mut d = 0.0;
            for (v, w) in vals {
                let z = (x - v) / bw;
                if z > -8.0 && z < 8.0 {
                    d += w * (-0.5 * z * z).exp();
                }
            }
            d * norm
        })
        .collect();
    Some(out)
}

/// A linear scale: domain `d` onto pixels `a` (at `d.lo`) to `b` (at `d.hi`).
pub(crate) fn scale(d: &Domain, a: f64, b: f64, v: f64) -> f64 {
    a + (v - d.lo) / (d.hi - d.lo) * (b - a)
}

/// The text settings of element `part` (the options' `$text`, the Format pane's text cards) over
/// the layout's `size` and `color`.
pub(crate) fn text_at(o: &Value, part: &str, size: f64, color: &str) -> TextOpts {
    text_opts(o.get("$text").unwrap_or(&Value::Null), part, size, color)
}

/// The labels' language (the first column's; `en` without data).
pub(crate) fn lang_in(d: &Data) -> &str {
    d.cols.first().map_or("en", |c| c.lang.as_str())
}

/// The largest magnitude of domain `d` (the display units' automatic choice).
fn most(d: &Domain) -> f64 {
    d.lo.abs().max(d.hi.abs())
}

/// A tick's label: in the display units and decimals of `t` when set, else with the step's
/// decimals.
pub(crate) fn tick_text(t: &TextOpts, d: &Domain, v: f64, lang: &str, unit: &FormatUnit) -> String {
    unit.tick(t, v, d.step, most(d), lang, false)
}

/// The unit of the values of the first of `roles` with a format string, for their axis (an earlier version of a
/// visual wrote none).
pub(crate) fn unit_of_roles(d: &Data, k: &Look, roles: &[&str], lang: &str) -> FormatUnit {
    let of = |r: &&str| d.col(r, 0).map(|c| c.format.as_str());
    let f = roles.iter().filter_map(of).find(|f| !f.trim().is_empty());
    match f {
        Some(f) if !k.earlier => FormatUnit::of(f, lang),
        _ => FormatUnit::default(),
    }
}

/// How much wider than at the look's size the widest tick label of `d` is in the text of `t` (0
/// when not shown or not wider).
pub(crate) fn gutter_extra(k: &Look, t: &TextOpts, d: &Domain, lang: &str, unit: &FormatUnit) -> f64 {
    if !t.shown(true) {
        return 0.0;
    }
    // (the gutter is 36 px, 4 of them between the labels and the plot)
    let (mut a, mut b) = (0.0f64, 0.0f64);
    for v in &d.ticks {
        a = a.max(est(&tick_text(t, d, *v, lang, unit), t.set.size));
        b = b.max(est(&fmt_fixed(*v, tick_decimals(d.step)), k.tick));
    }
    (a - b).max(a - 32.0).max(0.0)
}

/// How many rows of `least` pixels fit in `along` (one at least).
pub(crate) fn room_for(along: f64, least: f64) -> usize {
    (along / least).floor().clamp(1.0, 1e6) as usize
}

/// Tick labels of a vertical axis at `x` (right-aligned), one per tick of `d` between `bottom`
/// (`d.lo`) and `top` (`d.hi`), in the text of `t` (none when it is hidden).
#[allow(clippy::too_many_arguments)]
pub(crate) fn y_labels(
    out: &mut Vec<Prim>,
    k: &Look,
    d: &Domain,
    x: f64,
    top: f64,
    bottom: f64,
    t: &TextOpts,
    lang: &str,
    unit: &FormatUnit,
) {
    if !t.shown(true) {
        return;
    }
    let every = crate::room::ticks(d, bottom - top, t.set.size);
    for v in d.ticks.iter().step_by(every) {
        out.push(dressed(
            text(
                x,
                scale(d, bottom, top, *v),
                tick_text(t, d, *v, lang, unit),
                t.set.size,
                &k.text,
                "end",
                0.0,
            ),
            t,
        ));
    }
}

/// Horizontal gridlines at the ticks of `d`.
pub(crate) fn y_grid(
    out: &mut Vec<Prim>,
    l: &Lines,
    d: &Domain,
    left: f64,
    right: f64,
    top: f64,
    bottom: f64,
) {
    for t in d.ticks.iter().filter(|_| !l.hide) {
        let y = scale(d, bottom, top, *t);
        crate::chart_pack::styled_line(out, (left, y), (right, y), &l.grid, l.grid_width, l.grid_style);
    }
}

/// Vertical gridlines at the ticks of `d`.
pub(crate) fn x_grid(
    out: &mut Vec<Prim>,
    l: &Lines,
    d: &Domain,
    left: f64,
    right: f64,
    top: f64,
    bottom: f64,
) {
    for t in d.ticks.iter().filter(|_| !l.hide) {
        let x = scale(d, left, right, *t);
        crate::chart_pack::styled_line(out, (x, top), (x, bottom), &l.grid, l.grid_width, l.grid_style);
    }
}

/// A horizontal axis at `bottom`: its line in colour `ink`, and tick labels centred on their ticks in the text
/// of `t` (none when it is hidden), kept inside the visual's width `w`, a label that would come
/// within 4 px of the previous one skipped.
#[allow(clippy::too_many_arguments)]
pub(crate) fn x_axis(
    out: &mut Vec<Prim>,
    k: &Look,
    ink: &str,
    d: &Domain,
    left: f64,
    right: f64,
    bottom: f64,
    w: f64,
    t: &TextOpts,
    lang: &str,
    unit: &FormatUnit,
) {
    let said = |v: f64| tick_text(t, d, v, lang, unit);
    x_axis_said(out, k, ink, d, left, right, bottom, w, t, &said);
}

/// [`x_axis`] with the labels `said` writes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn x_axis_said(
    out: &mut Vec<Prim>,
    k: &Look,
    ink: &str,
    d: &Domain,
    left: f64,
    right: f64,
    bottom: f64,
    w: f64,
    t: &TextOpts,
    said: &dyn Fn(f64) -> String,
) {
    out.push(crate::spec::line(left, bottom, right, bottom, ink, 1.0));
    if !t.shown(true) {
        return;
    }
    let size = t.set.size;
    let mut end = f64::NEG_INFINITY;
    for v in &d.ticks {
        let s = said(*v);
        let half = est(&s, size) / 2.0;
        let x = tick_inside(scale(d, left, right, *v), &s, size, w);
        if x - half < end + 4.0 {
            continue;
        }
        end = x + half;
        out.push(dressed(
            text(
                x,
                bottom + 9.0 + (size - k.tick) / 2.0,
                s,
                size,
                &k.text,
                "middle",
                0.0,
            ),
            t,
        ));
    }
}

/// The height an axis's labels of text `t` take beyond the look's (larger text only).
pub(crate) fn row_extra(k: &Look, t: &TextOpts) -> f64 {
    if t.shown(true) {
        (t.set.size - k.tick).max(0.0)
    } else {
        0.0
    }
}

/// The height of a legend row of text `t`, what follows it 11 px away.
pub(crate) fn legend_row(k: &Look, t: &TextOpts) -> f64 {
    18.0 + k.legend_gap() + (t.set.size - k.name).max(0.0)
}

/// A legend row from `top`: a disc and the name of each item in the text of `t`, as the
/// Spec visual draws it, after its `title` ("": none), from item `first` with how many are out of
/// view when they do not all fit; item `hollow` is a ring in high contrast. Returns the view of a
/// row that overflows.
#[allow(clippy::too_many_arguments)]
pub(crate) fn legend(
    out: &mut Vec<Prim>,
    k: &Look,
    title: &str,
    items: &[(String, String)],
    top: f64,
    w: f64,
    t: &TextOpts,
    hollow: Option<usize>,
    first: usize,
) -> Option<crate::legends::LegendView> {
    let from = out.len();
    let size = t.set.size;
    let cy = top + 9.0 + (size - k.name).max(0.0) / 2.0;
    let mut x0 = PAD;
    if !title.is_empty() {
        let s = fit(title, 140.0, size);
        let wd = est(&s, size);
        if PAD + wd <= w - PAD {
            let p = crate::look::text_w(PAD, cy, s, size, &k.label, "start", 0.0, 600);
            out.push(dressed(p, t));
            x0 += wd + 14.0;
        }
    }
    let names: Vec<String> = items.iter().map(|(n, _)| n.clone()).collect();
    let height = legend_row(k, t) - k.legend_gap();
    let at = Place {
        x0,
        right: w - PAD,
        top,
        height,
        // (under the names, whose lower edge it would cross)
        bar: top + height - k.since(1.0, 4.0),
        gap: 12.0,
        size,
        key: Key::Disc.reach(k),
    };
    let row = crate::legends::row(&names, &|s| crate::look::clip_to(s, 30), at, first, &k.text);
    if row.squeezed && !k.earlier && !title.is_empty() {
        // the title left too little room for the entries: the entries alone
        out.truncate(from);
        return legend(out, k, "", items, top, w, t, hollow, first);
    }
    for (j, x, name) in row.entries {
        let c = items.get(j).map_or("", |(_, c)| c.as_str());
        let ink = if hollow == Some(j) {
            Ink::Hollow
        } else {
            Ink::Plain
        };
        Key::Disc.push(out, k, x, cy, c, ink);
        out.push(dressed(
            text(x + at.key, cy, name, size, &k.text, "start", 0.0),
            t,
        ));
    }
    if let Some((x, s)) = row.mark {
        out.push(dressed(text(x, cy, s, size, &k.text, "start", 0.0), t));
    }
    crate::legends::settle(out, from, row.end, w - PAD, k);
    row.view
}

/// The centre of a tick label moved so it stays 1 px within `[0, w]`, a percent sign counted at
/// the 0.86 em it draws (the estimate's 0.55 em left "150%" clipped at the edge).
pub(crate) fn tick_inside(x: f64, s: &str, size: f64, w: f64) -> f64 {
    let wide = s.chars().filter(|c| *c == '%').count() as f64 * 0.31 * size;
    let half = (est(s, size) + wide) / 2.0 + 1.0;
    x.min(w - half).max(half)
}

/// The width of a label column: the widest of `labels` at `size` plus 8 px, at most `max`.
pub(crate) fn label_width(labels: &[String], size: f64, max: f64) -> f64 {
    (labels.iter().map(|l| est(l, size)).fold(0.0, f64::max) + 8.0).min(max)
}

/// `s` clipped to the characters that fit in `width` at `size` (at least one).
pub(crate) fn fit(s: &str, width: f64, size: f64) -> String {
    let n = (width / (size * 0.55)).floor().clamp(1.0, 60.0) as usize;
    crate::look::clip_to(s, n)
}

// ---------------------------------------------------------------------------------------------
// Layout and drawing
// ---------------------------------------------------------------------------------------------

/// A unit the user selects and hovers (a bin, a bullet, a box, a row): its data rows and numbers
/// (the TypeScript's `Unit`; `stats` as each visual's tooltip reads them).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Unit {
    pub rows: Vec<usize>,
    pub stats: Vec<f64>,
}

/// What a layout records for interactions besides its primitives (the TypeScript's `Out`): the
/// units and `(unit, prim)` for each primitive drawn for a unit, the unit's first one first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Units {
    pub units: Vec<Unit>,
    pub hits: Vec<(usize, usize)>,
    /// The units drawn dimmed because another visual's selection highlights none of their rows
    /// ([`Data::fade`]), ascending.
    pub faded: Vec<usize>,
    /// What a click on each unit names, of a visual whose rows are not all given.
    pub parts: Vec<Option<Value>>,
    /// The legend whose entries overflow its row.
    pub legend: Option<crate::legends::LegendView>,
    /// The scroll bar of the items without room.
    pub scroll: Option<crate::chart_pack::table::Scroll>,
    /// What the layout leaves out past its limits.
    pub cuts: crate::cuts::Cuts,
    /// How many things it draws, when they are not its rows (a box is of many values).
    pub(crate) things: Option<usize>,
    /// The plot area (x, y, w, h).
    pub(crate) chart: Option<[f64; 4]>,
    /// Its legend, for a layout run for it (`crate::zones`).
    pub(crate) key: Option<Described>,
    /// Where its zones stand, when one is set.
    pub zones: Option<Zones>,
}

impl Drawing for (Vec<Prim>, Units) {
    fn prims(&mut self) -> &mut Vec<Prim> {
        &mut self.0
    }

    fn plot(&self) -> Option<[f64; 4]> {
        self.1.chart
    }

    fn take_key(&mut self) -> Option<Described> {
        self.1.key.take()
    }

    fn move_rest(&mut self, dx: f64, dy: f64) {
        if let Some(s) = &mut self.1.scroll {
            s.shift_x(dx);
            s.shift_y(dy);
        }
    }

    fn put(&mut self, legend: Option<crate::legends::LegendView>, zones: Zones) {
        self.1.legend = legend;
        self.1.zones = Some(zones);
    }
}

impl Units {
    /// A new unit of `rows` drawn by the primitives `prims` (its focus first).
    pub(crate) fn unit(&mut self, rows: Vec<usize>, stats: Vec<f64>, prims: &[usize]) {
        let k = self.units.len();
        self.units.push(Unit { rows, stats });
        self.hits.extend(prims.iter().map(|p| (k, *p)));
    }
}

/// Lays out visual `kind` over `data` with `opts` in a `w`×`h` visual.
pub fn layout(kind: &str, data: &Data, opts: &Value, w: f64, h: f64) -> Result<Vec<Prim>, String> {
    layout_units(kind, data, opts, w, h).map(|(p, _)| p)
}

/// [`layout`] with the units it draws (the primitives are the same).
pub fn layout_units(
    kind: &str,
    data: &Data,
    opts: &Value,
    w: f64,
    h: f64,
) -> Result<(Vec<Prim>, Units), String> {
    let o = Opts(opts);
    if !(w.is_finite() && h.is_finite()) || w <= 0.0 || h <= 0.0 {
        return Ok((Vec::new(), Units::default()));
    }
    let k = o.look();
    let icons = icons_of(data, &k);
    let notice = zones::Notice::of(&k, w, h);
    // what an icon of a pictogram stands for is said under it
    let each = icons.as_ref().map_or(0.0, |t| t.repeat()).max(0.0);
    let run = |data: &Data, room: f64| -> Result<(Vec<Prim>, Units), String> {
        let mut out = zoned(kind, data, o, &k, (w, h), room)?;
        if let (true, Some(c)) = (each > 0.0, data.col("value", 0)) {
            out.1.cuts.unit(each, &c.name, lang_in(data));
        }
        out.1
            .cuts
            .named(crate::pictures::MISSING, crate::pictures::missing(&k));
        Ok(out)
    };
    let laid = |data: &Data| -> Result<(Vec<Prim>, Units, bool), String> {
        let (out, u) = run(data, h)?;
        // what it leaves out is said on a line under it: laid out again a line lower
        let room = u.cuts.room(h, notice.as_ref());
        if room < h {
            let lower = run(data, room)?;
            if !lower.0.is_empty() || out.is_empty() {
                return Ok((lower.0, lower.1, true));
            }
        }
        Ok((out, u, false))
    };
    let (mut out, mut u, said) = match &icons {
        Some(t) => {
            let tags = std::sync::Arc::new(t.tags());
            let mut own = data.clone();
            own.cols.iter_mut().for_each(|c| c.tags = Some(tags.clone()));
            let (with, plain) = (laid(&own)?, laid(data)?);
            // a name goes before its icon does
            if t.keeps_names(&with.0, &plain.0) {
                with
            } else {
                plain
            }
        }
        None => laid(data)?,
    };
    let mut drawn_rows = Vec::new();
    if k.id.is_some() || icons.is_some() {
        let mut rows = crate::identity::rows_drawn(u.hits.iter().copied(), |i| {
            let r = u.units.get(i).and_then(|x| x.rows.first()).copied();
            let name = |c: &Column| match r.and_then(|r| c.cells.get(r)) {
                Some(Cell::Text(t)) => t.clone(),
                _ => String::new(),
            };
            let rule = r.and_then(|r| data.row_color(crate::identity::ACCENT_RULE, r));
            (data.cols.iter().map(name).collect(), rule.map(str::to_string))
        });
        for x in &mut rows {
            // a box's median, the end of a pair: the marks' size does not say them
            let s = u.units.get(x.row).map_or(&[][..], |u| u.stats.as_slice());
            let first = x.prims.first().and_then(|i| out.get(*i));
            if s.len() == 8 {
                x.value = s.get(3).copied();
            } else if matches!(first, Some(Prim::Circle { .. })) {
                x.value = Some(s.get(1).copied().unwrap_or(f64::NAN));
            }
        }
        if icons.is_some() {
            drawn_rows.clone_from(&rows);
        }
        crate::identity::stand_out(&mut out, &k, rows);
    }
    crate::readable::settle(&mut out, &k, w, h);
    if let Some(t) = &icons {
        if each > 0.0 {
            let first = |i: usize| u.units.get(i).and_then(|x| x.rows.first()).copied();
            let figure = |i: usize| data.col("value", 0)?.num(first(i)?);
            if !crate::value_icons::repeat(&mut out, &k, t, &drawn_rows, 0.45, &figure) {
                u.cuts.no_unit();
            }
        }
        let scene = crate::value_icons::Scene {
            w,
            h,
            rows: &drawn_rows,
            kept: &mut Vec::new(),
        };
        crate::value_icons::put(&mut out, &k, t, scene);
        if let Some(l) = &mut u.legend {
            l.untag();
        }
    }
    if said {
        u.cuts.say(&mut out, &k, lang_in(data), (w, h), notice.as_ref());
    }
    let rows = data.cols.iter().map(|c| c.cells.len()).max().unwrap_or(0);
    let items = u.things.unwrap_or(rows);
    let unplaced = u.cuts.unplaced(!u.hits.is_empty(), items, w, h);
    if u.cuts.empty() || unplaced {
        out.clear();
        u.scroll = None;
        u.zones = None;
        if unplaced {
            u.units.clear();
            u.legend = None;
        }
    }
    u.cuts
        .say_empty(&mut out, &o.look(), lang_in(data), (w, h), items);
    // from right to left when the Style card says so (`crate::direction`)
    if data.turned(o) {
        crate::direction::mirror(&mut out, w, &[]);
        if let Some(l) = &mut u.legend {
            l.mirror(w);
        }
        if let Some(s) = &mut u.scroll {
            s.mirror(w);
        }
        if let Some(z) = &mut u.zones {
            z.mirror(w);
        }
    }
    Ok((out, u))
}

/// The icons of the values of `data`, when look `k` has some.
fn icons_of(data: &Data, k: &Look) -> Option<crate::value_icons::Table> {
    use crate::value_icons::{Given, Table};
    k.icons.as_ref()?;
    let num = |roles: [&str; 2], i: usize| roles.iter().find_map(|r| data.col(r, 0)).and_then(|c| c.num(i));
    let n = data
        .cols
        .iter()
        .map(|c| c.cells.len())
        .max()
        .unwrap_or(0)
        .min(MAX_ROWS);
    Table::of(
        k,
        (0..n).map(|i| Given {
            names: data
                .cols
                .iter()
                .filter_map(|c| match c.cells.get(i) {
                    Some(Cell::Text(s)) => Some(s.clone()),
                    _ => None,
                })
                .collect(),
            // (a change is read against where it started)
            figure: num(["value", "end"], i),
            target: num(["target", "start"], i),
        }),
    )
}

/// [`laid_out`] of a `w`×`h` visual whose notice leaves `room` of its height, each part in its zone when
/// one is set (`crate::zones`).
fn zoned(
    kind: &str,
    data: &Data,
    o: Opts<'_>,
    k: &Look,
    (w, h): (f64, f64),
    room: f64,
) -> Result<(Vec<Prim>, Units), String> {
    if !zones::inside(k) {
        return laid_out(kind, data, o, w, room);
    }
    let mut own = o.0.clone();
    let first = crate::chart_pack::table::whole(o.0.get("$legendFirst"), 1_000_000, 0);
    let mut fault = None;
    let drawn = zones::arrange(k, data.turned(o), first, (w, h), room, &mut |pass, w, h| {
        pass.put(&mut own["$theme"]);
        laid_out(kind, data, Opts(&own), w, h).unwrap_or_else(|e| {
            fault = Some(e);
            Default::default()
        })
    });
    fault.map_or(Ok(drawn), Err)
}

fn laid_out(kind: &str, data: &Data, o: Opts<'_>, w: f64, h: f64) -> Result<(Vec<Prim>, Units), String> {
    let mut out = Vec::new();
    let mut u = Units::default();
    match kind {
        // highlighted, the bullet draws each value's highlighted part; the others dim the units
        // none of whose rows is highlighted (docs/formats/bicraft-visuals.md "Highlights")
        "histogram" => {
            histogram::layout(data, o, w, h, &mut out, &mut u);
            data.fade(&mut u);
        }
        "bullet" => bullet::layout(data, o, w, h, &mut out, &mut u),
        "box_plot" => {
            box_plot::layout(data, o, w, h, &mut out, &mut u);
            data.fade(&mut u);
        }
        "dumbbell" => {
            dumbbell::layout(data, o, w, h, &mut out, &mut u);
            data.fade(&mut u);
        }
        _ => {
            return Err(format!(
                "unknown BIcraft visual `{}` (one of {})",
                kind.chars().take(40).collect::<String>(),
                KINDS.join(", ")
            ));
        }
    }
    if let Some((read, all)) = data.unread {
        u.cuts.rows(read, all);
    }
    Ok((out, u))
}

/// The golden tests' form of [`layout`].
pub fn layout_json(kind: &str, data: &Data, opts: &Value, w: f64, h: f64) -> Value {
    match layout(kind, data, opts, w, h) {
        Ok(p) => Value::Array(p.iter().map(Prim::json).collect()),
        Err(e) => json!({"error": e}),
    }
}

/// The body of one of BIcraft's visuals: the snapshot's `bicraft_visual` (`{kind, options}`) over
/// its data; what it leaves out past its limits, in English.
pub(crate) fn body(
    cv: &mut Canvas,
    v: &Value,
    ds: &Dataset,
    b: Bx,
    ctx: &Ctx<'_>,
) -> Result<Option<String>, String> {
    let bv = crate::data::get(v, "bicraft_visual");
    let kind = bv.get("kind").and_then(Value::as_str).unwrap_or("");
    let mut data = if ds.empty {
        Data::default()
    } else {
        data_of(ds, &ctx.own_lang)
    };
    data.locale.clone_from(&ctx.locale);
    data.whole = crate::data::get(crate::data::get(v, "data"), crate::whole::KEY).clone();
    let mut opts = bv.get("options").cloned().unwrap_or(Value::Null);
    if !opts.is_object() {
        opts = json!({});
    }
    if let Some(o) = opts.as_object_mut() {
        o.insert("$theme".into(), crate::spec::theme_value(v, ctx));
        o.insert("$legendFirst".into(), json!(ctx.scrolled_legend()));
        if let Some(t) = bv.get("text").filter(|t| t.is_object()) {
            o.insert("$text".into(), t.clone());
        }
    }
    crate::item_scroll::Reader::add(&mut opts, ctx);
    if crate::reads_rtl(v) {
        crate::direction::set(&mut opts["style"], "direction");
    }
    let (mut prims, units) = layout_units(kind, &data, &opts, f64::from(b.w), f64::from(b.h))?;
    crate::legends::push_bar(&mut prims, units.legend.as_ref(), ctx);
    let mut targets: Vec<own_hits::Target> = units
        .units
        .iter()
        .enumerate()
        .map(|(k, u)| own_hits::Target {
            // (the row of such a unit is one of many it stands for)
            rows: match units.parts.get(k) {
                Some(_) => Vec::new(),
                None => u.rows.clone(),
            },
            part: units.parts.get(k).cloned().flatten(),
            tip: tooltip(kind, ds, u, &opts, ctx),
            faded: units.faded.contains(&k),
            ..own_hits::Target::default()
        })
        .collect();
    for (k, p) in &units.hits {
        if let Some(t) = targets.get_mut(*k) {
            t.prims.push(*p);
        }
    }
    // the role whose column gives the selection ids (the TypeScript's `idRole`)
    let id_role = if kind == "histogram" { "values" } else { "category" };
    let ids = own_hits::id_cols(ds, &[id_role]);
    own_hits::draw(cv, &prims, &targets, v, ds, &ids, ctx);
    crate::legends::regions(cv, units.legend.as_ref(), ctx);
    cv.zones = units.zones;
    crate::chart_pack::table::scroll_regions(cv, ctx, units.scroll.as_slice(), 0);
    Ok(units.cuts.note())
}

/// A unit's tooltip, as each visual's TypeScript writes it.
fn tooltip(kind: &str, ds: &Dataset, u: &Unit, opts: &Value, ctx: &Ctx<'_>) -> Vec<(String, String)> {
    let w = |en| own_hits::word(ctx, en);
    let stat = |k: usize| u.stats.get(k).copied().unwrap_or(f64::NAN);
    match kind {
        "histogram" => {
            let vc = own_hits::role_col(ds, "values");
            let fc = own_hits::role_col(ds, "frequency");
            let name = |c: Option<usize>, def: String| {
                c.and_then(|c| ds.cols.get(c))
                    .map(|c| crate::data::clip(&c.name, 120))
                    .unwrap_or(def)
            };
            let mut count = name(fc, w("Count"));
            if stat(3) == 1.0 {
                count = crate::visual_words::fill(&ctx.ui_lang, "{0} (cumulative)", &[&count]);
            }
            let time = histogram::seconds_of(Opts(opts).choice("bins", "time", &histogram::TIMES));
            let end = |k: usize| match time {
                Some(unit) => {
                    let fine = [stat(0), stat(1)]
                        .iter()
                        .any(|v| histogram::not_whole(v * unit / 60.0));
                    histogram::duration_text(stat(k) * unit, fine)
                }
                None => own_hits::num_text(ds, vc, stat(k), ctx),
            };
            let mut out = vec![
                (name(vc, w("Bin")), format!("{} – {}", end(0), end(1))),
                (count, own_hits::num_text(ds, fc, stat(2), ctx)),
            ];
            if u.stats.len() > 4 {
                // the bar's height under bins.density: a density, or a share of the total
                let name = if stat(3) == 1.0 {
                    w("Share of the total")
                } else {
                    w("Density")
                };
                out.push((name, own_hits::num_text(ds, None, stat(4), ctx)));
            }
            out
        }
        "box_plot" => {
            let vc = own_hits::role_col(ds, "value");
            let mut out = match u.rows.first() {
                Some(r) => own_hits::tip_line(ds, own_hits::role_col(ds, "category"), *r, ctx),
                None => Vec::new(),
            };
            out.push((w("Count"), own_hits::num_text(ds, None, stat(0), ctx)));
            for (en, k) in [
                ("Maximum", 5),
                ("Third quartile", 4),
                ("Median", 3),
                ("First quartile", 2),
                ("Minimum", 1),
                ("Mean", 6),
            ] {
                out.push((w(en), own_hits::num_text(ds, vc, stat(k), ctx)));
            }
            out.push((w("Outliers"), own_hits::num_text(ds, None, stat(7), ctx)));
            out
        }
        _ => u
            .rows
            .first()
            .map(|r| own_hits::row_tip(ds, *r, ctx))
            .unwrap_or_default(),
    }
}

#[cfg(test)]
#[path = "bvis_tests.rs"]
mod tests;
