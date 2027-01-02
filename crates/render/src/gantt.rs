//! The Gantt visual (`ganttChart`, docs/formats/gantt.md): the task list (task labels and the
//! detail columns), up to three levels of category rows with their expand/collapse icon, and a
//! time line with one bar per task from its start to its end, a milestone for a task without an
//! end, the progress inside the bar, the axis labels (one auto-scaled unit, or the two units the
//! `axis` object fixes), gridlines and shaded week days. Rows are one per task as the engine
//! evaluates them (at most 1,000).
//!
//! The roles come from a black-box wells test against Desktop 2.159.1231.0; the drawing follows
//! Microsoft Learn's description of the visual and the formatting objects of the published theme
//! schema 2.159. Sizes, default colours and transparencies are BIcraft's own choices, not
//! measured on Desktop's drawing.

use std::collections::HashMap;

use bicraft_locale::collation::TextIdentity;
use serde_json::Value;

use crate::canvas::{Anchor, Base, Canvas, Rgb, Text};
use crate::charts::Bx;
use crate::data::{CellFormats, Col, Ctx, Dataset, PT, SelKey, arr, clampf, fin, get, sel_key, sk};
use crate::fonts::Font;
use crate::hits::{self, HitShape, Point};

/// Most tasks read (Microsoft Learn: a Gantt shows at most 1,000 rows).
pub const MAX_ROWS: usize = 1000;
/// Most category levels (the `Category` well takes three fields).
const MAX_CATS: usize = 3;
/// Most detail and tooltip columns read.
const MAX_COLUMNS: usize = 20;
/// Most axis labels or gridlines drawn per level.
const MAX_TICKS: usize = 2000;
/// Height of one axis label level.
const LEVEL_H: f32 = 22.0;
/// The narrowest unit of the time line that gets a label (Desktop 2.160.1151.0 labelled months
/// 34.9 px wide and left those of 32.6 px blank, whatever the font size).
const MIN_LABEL_UNIT: f32 = 34.0;
/// What a time-line label leaves of its unit's width, both sides together (Desktop 2.160 cut
/// "janv." at 12 pt to "ja…" in 36 px).
const LABEL_MARGIN: f32 = 10.0;
/// Default width of each column of the task list (Desktop 2.160, no `defaultColumnWidth`).
const COLUMN_W: f32 = 200.0;
/// The space between the task list and the time line, and after the time line (Desktop 2.160).
const CHART_PAD: f32 = 10.0;
/// Default bar height (Desktop 2.160 drew 15.3 px).
const BAR_H: f32 = 15.0;
/// The least height of a line of the list (Desktop 2.160: 22 px with 11 px and 15 px bars).
const ROW_H: f32 = 22.0;
/// Default indentation of each category level.
const INDENT: f32 = 12.0;
/// Room of the expand/collapse icon.
const ICON_W: f32 = 14.0;
/// Category backgrounds: the row colour at 70 %, 80 % and 90 % transparency (Microsoft Learn).
const CATEGORY_TRANSPARENCY: [f32; 3] = [0.7, 0.8, 0.9];
/// The progress veil's transparency when the report sets none, in percent (Desktop 2.160 drew
/// white at 30 % opacity over the bar).
const PROGRESS_TRANSPARENCY: f32 = 70.0;
/// Days of the serial range DAX accepts (0100-01-01 to 9999-12-31).
const SERIAL_MIN: f64 = -657_434.0;
const SERIAL_MAX: f64 = 2_958_466.0;
/// Most magnification of the time line (the window then shows 1/512 of it, at least a day).
pub const MAX_ZOOM: f32 = 512.0;
/// Thickness of the scroll bars (the rows' on the right, the zoomed time line's at the bottom).
pub const SCROLL_W: f32 = 8.0;
/// Width of the today line.
const TODAY_W: f32 = 2.0;
/// Side of the today line's mark in the header band.
const TODAY_MARK: f32 = 8.0;

/// The reader's view of one Gantt: view state the app keeps (`RenderOptions::gantt`), never
/// written to the file or the snapshot. The default shows the first lines and the whole time
/// line.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct View {
    /// Lines scrolled out above the list (clamped so that the last line ends the list).
    pub first: usize,
    /// How many times the time line is magnified (1 or less: all of it; at most [`MAX_ZOOM`]).
    pub zoom: f32,
    /// Where the zoomed window is: 0 at the time line's start, 1 at its end.
    pub at: f32,
    /// How far a task list wider than its panel is scrolled, in report pixels.
    pub across: f32,
}

/// A date unit of the time axis, finest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Unit {
    Day,
    Month,
    Year,
}

impl Unit {
    fn of(s: &str) -> Option<Unit> {
        match s {
            "day" => Some(Unit::Day),
            "month" => Some(Unit::Month),
            "year" => Some(Unit::Year),
            _ => None,
        }
    }

    /// The start of the unit holding serial day `t`.
    fn floor(self, t: f64) -> f64 {
        use bicraft_locale::calendar as cal;
        let d = t.floor() as i64;
        match self {
            Unit::Day => d as f64,
            Unit::Month => cal::month_start(cal::month_index(d)) as f64,
            Unit::Year => {
                let (y, _, _) = cal::civil_from_serial(d);
                cal::serial_from_civil(y, 1, 1) as f64
            }
        }
    }

    /// The start of the next unit after the one holding `t`.
    fn next(self, t: f64) -> f64 {
        use bicraft_locale::calendar as cal;
        let d = t.floor() as i64;
        match self {
            Unit::Day => (d + 1) as f64,
            Unit::Month => cal::month_start(cal::month_index(d).saturating_add(1)) as f64,
            Unit::Year => {
                let (y, _, _) = cal::civil_from_serial(d);
                cal::serial_from_civil(y.saturating_add(1), 1, 1) as f64
            }
        }
    }
}

/// What a line of the list is.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// A category member at `level` (0: the first Category field).
    Category { level: usize, collapsed: bool },
    /// A task: its row in the data.
    Task { row: usize },
}

/// One line of the list, top to bottom.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub kind: Kind,
    /// Indentation steps.
    pub level: usize,
    /// The category members above it (a category: its own last), as the data holds them.
    pub path: Vec<Value>,
    /// Start and end (OLE serial days); a task without an end is a milestone at its start.
    pub start: Option<f64>,
    pub end: Option<f64>,
    /// Share done, 0 to 1.
    pub progress: Option<f64>,
    /// Top of the line.
    pub y: f32,
}

/// The bound fields, as data column indices.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Roles {
    pub task: Option<usize>,
    pub start: Option<usize>,
    pub end: Option<usize>,
    pub progress: Option<usize>,
    pub cats: Vec<usize>,
    pub details: Vec<usize>,
    pub tips: Vec<usize>,
}

impl Roles {
    pub fn of(cols: &[Col]) -> Roles {
        let mut r = Roles::default();
        for (i, c) in cols.iter().enumerate() {
            match c.role.to_ascii_lowercase().as_str() {
                "task" if r.task.is_none() => r.task = Some(i),
                "startdate" if r.start.is_none() => r.start = Some(i),
                "enddate" if r.end.is_none() => r.end = Some(i),
                "progress" if r.progress.is_none() => r.progress = Some(i),
                "category" if r.cats.len() < MAX_CATS => r.cats.push(i),
                "columns" if r.details.len() < MAX_COLUMNS => r.details.push(i),
                "tooltips" if r.tips.len() < MAX_COLUMNS => r.tips.push(i),
                _ => {}
            }
        }
        r
    }
}

/// Where everything goes, in body pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub roles: Roles,
    /// The lines shown (collapsed categories hide their members), at most what fits.
    pub lines: Vec<Line>,
    /// Lines below the body, not drawn.
    pub cut: usize,
    /// Lines scrolled out above, and every line of the list (shown, above and below).
    pub first: usize,
    pub total: usize,
    /// The bottom of the rows' area (the zoom bar and the bottom axis below it).
    pub rows_bottom: f32,
    /// The rows' scroll bar (more lines than fit) and the zoomed time line's bar.
    pub vbar: bool,
    pub hbar: bool,
    /// The whole time line (`domain` is the window shown when zoomed).
    pub full: Option<(f64, f64)>,
    /// The magnification and window position applied (1 and 0: not zoomed).
    pub zoom: f32,
    pub at: f32,
    /// The width of the task list's panel, and that of its columns where they go past it: the list then has
    /// its own scroll bar, under the rows, and is scrolled by `across`.
    pub panel: f32,
    pub list: Option<f32>,
    pub across: f32,
    /// The task column and each detail column.
    pub task_w: f32,
    pub detail_w: Vec<f32>,
    /// Left edge and width of the time line.
    pub chart_x: f32,
    pub chart_w: f32,
    /// Header band (column headers, axis labels on top) and axis labels at the bottom.
    pub header_h: f32,
    pub footer_h: f32,
    pub row_h: f32,
    pub bar_h: f32,
    /// The time line's first and last day (serials); `None` without dates.
    pub domain: Option<(f64, f64)>,
    /// Axis label levels, top first.
    pub units: Vec<Unit>,
    /// Labels on top and at the bottom.
    pub top: bool,
    pub bottom: bool,
    /// Time runs right to left.
    pub invert: bool,
}

impl Layout {
    /// The x of serial day `t`.
    pub fn x_of(&self, t: f64) -> f32 {
        let Some((lo, hi)) = self.domain else {
            return self.chart_x;
        };
        let k = ((t - lo) / (hi - lo).max(1e-9)) as f32;
        let k = if self.invert { 1.0 - k } else { k };
        self.chart_x + k * self.chart_w
    }

    /// The bar of a line: `(x, w)`, `None` for a milestone or a line without dates.
    pub fn bar(&self, l: &Line) -> Option<(f32, f32)> {
        let (s, e) = (l.start?, l.end?);
        if e <= s {
            return None;
        }
        let (a, b) = (self.x_of(s), self.x_of(e));
        let (a, b) = (a.min(b), a.max(b));
        Some((a, (b - a).max(2.0)))
    }

    /// The milestone of a task: its centre x (a task with a start and no end, or an end not
    /// after its start).
    pub fn milestone(&self, l: &Line) -> Option<f32> {
        if !matches!(l.kind, Kind::Task { .. }) {
            return None;
        }
        let s = l.start?;
        match l.end {
            Some(e) if e > s => None,
            _ => Some(self.x_of(s)),
        }
    }
}

fn gantt(v: &Value) -> &Value {
    get(get(v, "format"), "gantt")
}

fn opt<'a>(v: &'a Value, object: &str, key: &str) -> &'a Value {
    get(get(gantt(v), object), key)
}

fn flag(x: &Value, default: bool) -> bool {
    x.as_bool().unwrap_or(default)
}

fn number(x: &Value, default: f32, lo: f32, hi: f32) -> f32 {
    fin(x).map_or(default, |n| clampf(n as f32, lo, hi))
}

/// A date cell as an OLE serial day: ISO text, or a number taken as a serial.
pub fn serial(x: &Value) -> Option<f64> {
    let t = match x {
        Value::String(s) => crate::fmt::iso_serial(s),
        Value::Number(_) => fin(x),
        _ => None,
    }?;
    (SERIAL_MIN..=SERIAL_MAX).contains(&t).then_some(t)
}

/// A progress cell as a share, 0 to 1.
fn share(x: &Value) -> Option<f64> {
    fin(x).map(|p| p.clamp(0.0, 1.0))
}

fn cell(ds: &Dataset, row: usize, col: Option<usize>) -> &Value {
    col.and_then(|c| ds.rows.get(row).and_then(|r| r.get(c)))
        .unwrap_or(&Value::Null)
}

/// Whether the visual's saved state collapses the category `path` (its last member at
/// `path.len() - 1`): a `row` entry naming it, else the whole-visual `row.isCollapsed`.
fn collapsed(v: &Value, roles: &Roles, path: &[Value], same: TextIdentity) -> bool {
    let level = path.len().saturating_sub(1);
    let mut out = flag(opt(v, "row", "collapsed"), false);
    for e in arr(get(get(v, "format"), "gantt_rows")).iter().take(500) {
        let pairs = arr(get(e, "path"));
        let names_level = roles
            .cats
            .get(level)
            .is_some_and(|c| pairs.iter().any(|p| get(p, "c").as_u64() == Some(*c as u64)));
        let all_match = pairs.iter().all(|p| {
            let c = get(p, "c").as_u64();
            roles
                .cats
                .iter()
                .take(level + 1)
                .position(|x| Some(*x as u64) == c)
                .and_then(|k| path.get(k))
                .is_some_and(|m| hits::same(same, m, get(p, "v")))
        });
        if names_level && all_match && !pairs.is_empty() {
            out = flag(get(e, "collapsed"), out);
        }
    }
    out
}

/// The engine's row of the category `path` at `level` (`data.subtotals`, the level keeping
/// `level + 1` category fields): its `Columns` values in the category's filter context, with
/// their formats and its place among them.
fn category_row<'a>(
    ds: &'a Dataset,
    roles: &Roles,
    level: usize,
    path: &[Value],
    same: TextIdentity,
) -> Option<(&'a Vec<Value>, &'a CellFormats, usize)> {
    let lv = ds.subtotals.iter().find(|l| l.rows == level + 1 && l.cols == 0)?;
    let k = lv.data.iter().position(|r| {
        roles
            .cats
            .iter()
            .take(level + 1)
            .zip(path)
            .all(|(c, m)| r.get(*c).is_some_and(|x| hits::same(same, x, m)))
    })?;
    Some((lv.data.get(k)?, &lv.fmts, k))
}

/// The lines of the list: categories in the order their first task comes, each followed by its
/// members unless collapsed; tasks in data order.
fn lines(v: &Value, ds: &Dataset, roles: &Roles, same: TextIdentity) -> Vec<Line> {
    let rows: Vec<usize> = (0..ds.rows.len().min(MAX_ROWS)).collect();
    let mut out = Vec::new();
    group(v, ds, roles, &rows, &mut Vec::new(), same, &mut out);
    out
}

fn group(
    v: &Value,
    ds: &Dataset,
    roles: &Roles,
    rows: &[usize],
    path: &mut Vec<Value>,
    same: TextIdentity,
    out: &mut Vec<Line>,
) {
    let level = path.len();
    let Some(&col) = roles.cats.get(level) else {
        for &r in rows {
            let start = serial(cell(ds, r, roles.start));
            let end = serial(cell(ds, r, roles.end));
            let mut p = path.clone();
            p.push(cell(ds, r, roles.task).clone());
            out.push(Line {
                kind: Kind::Task { row: r },
                level,
                path: p,
                start,
                end,
                progress: share(cell(ds, r, roles.progress)),
                y: 0.0,
            });
        }
        return;
    };
    // members in the order of their first row
    let mut members: Vec<(Value, Vec<usize>)> = Vec::new();
    let mut places: HashMap<SelKey, usize> = HashMap::new();
    for &r in rows {
        let m = cell(ds, r, Some(col));
        let at = *places.entry(sel_key(same, m)).or_insert(members.len());
        match members.get_mut(at) {
            Some((_, list)) => list.push(r),
            None => members.push((m.clone(), vec![r])),
        }
    }
    for (m, list) in members {
        path.push(m);
        let starts = list.iter().filter_map(|r| serial(cell(ds, *r, roles.start)));
        let ends = list
            .iter()
            .filter_map(|r| serial(cell(ds, *r, roles.end)).or_else(|| serial(cell(ds, *r, roles.start))));
        let start = starts.fold(None, |a: Option<f64>, x| Some(a.map_or(x, |a| a.min(x))));
        let end = ends.fold(None, |a: Option<f64>, x| Some(a.map_or(x, |a| a.max(x))));
        let shut = collapsed(v, roles, path, same);
        out.push(Line {
            kind: Kind::Category {
                level,
                collapsed: shut,
            },
            level,
            path: path.clone(),
            start,
            end,
            progress: None,
            y: 0.0,
        });
        if !shut {
            group(v, ds, roles, &list, path, same, out);
        }
        path.pop();
    }
}

/// A fixed axis bound (`axis.start` / `axis.end`): an ISO date or a serial.
fn bound(x: &Value) -> Option<f64> {
    match x {
        Value::String(s) => {
            let s = s.trim().trim_matches('\'');
            crate::fmt::iso_serial(s)
                .or_else(|| s.parse::<f64>().ok())
                .filter(|t| t.is_finite() && (SERIAL_MIN..=SERIAL_MAX).contains(t))
        }
        _ => serial(x),
    }
}

/// The layout of a Gantt whose snapshot visual is `v` and data `ds`, in a body of `w` × `h`,
/// scrolled to its first line and showing its whole time line.
pub fn layout(v: &Value, ds: &Dataset, w: f32, h: f32) -> Layout {
    layout_in(v, ds, w, h, View::default(), TextIdentity::default())
}

/// The narrowest panel whose scroll bar can be held.
const LEAST_PANEL: f32 = 24.0;
/// The lowest body that has the room for it under its rows.
const LEAST_BODY: f32 = 100.0;

/// The width a month needs for auto-scale to show months (Desktop 2.160.1233.0 showed years at
/// 44.2 px a month and months at 46.0 px).
const MONTH_MIN_PX: f64 = 45.0;

/// The auto-scaled unit for `span` days on `width` pixels.
fn auto_unit(span: f64, width: f32) -> Unit {
    let per_day = f64::from(width) / span.max(1e-9);
    if per_day >= 18.0 {
        Unit::Day
    } else if per_day * 30.44 >= MONTH_MIN_PX {
        Unit::Month
    } else {
        Unit::Year
    }
}

/// [`layout`] under the reader's `view`: the lines from `view.first` on, and the time line's
/// window when zoomed. `same`: which texts are one member ([`Ctx::identity`]).
pub fn layout_in(v: &Value, ds: &Dataset, w: f32, h: f32, view: View, same: TextIdentity) -> Layout {
    let roles = Roles::of(&ds.cols);
    let lines = lines(v, ds, &roles, same);
    // the task list: the task column, then each detail column, all as wide as
    // `columnHeaders.defaultColumnWidth` (Desktop 2.160 applied it to the task column too and
    // drew no per-column `columnWidth`); the panel is `columnPanel.width`, else the columns'
    // sum; columns that go past it scroll under it
    let col_w = number(opt(v, "column_headers", "default_width"), COLUMN_W, 10.0, 2000.0);
    let natural = col_w * (1 + roles.details.len()) as f32;
    let panel = match fin(opt(v, "column_panel", "width")) {
        Some(p) => clampf(p as f32, 0.0, w),
        None => natural.min(w),
    };
    let list = (natural > panel + 0.5 && panel >= LEAST_PANEL && h >= LEAST_BODY).then_some(natural);
    let across = match list {
        Some(all) if view.across.is_finite() => view.across.clamp(0.0, all - panel),
        _ => 0.0,
    };
    // the columns keep their width under a scroll bar; a panel too narrow for one cuts them
    let held = if list.is_some() { natural } else { panel };
    let task_w = col_w.min(held);
    let mut room = held - task_w;
    let detail_w: Vec<f32> = roles
        .details
        .iter()
        .map(|_| {
            let d = col_w.min(room.max(0.0));
            room -= d;
            d
        })
        .collect();
    let chart_x = panel + CHART_PAD;
    let mut chart_w = (w - chart_x - CHART_PAD).max(1.0);
    // the time line: every task's dates (collapsed ones too), or the fixed bounds
    let mut lo: Option<f64> = None;
    let mut hi: Option<f64> = None;
    for r in 0..ds.rows.len().min(MAX_ROWS) {
        for t in [serial(cell(ds, r, roles.start)), serial(cell(ds, r, roles.end))]
            .into_iter()
            .flatten()
        {
            lo = Some(lo.map_or(t, |x| x.min(t)));
            hi = Some(hi.map_or(t, |x| x.max(t)));
        }
    }
    let fixed_lo = bound(opt(v, "axis", "start"));
    let fixed_hi = bound(opt(v, "axis", "end"));
    let auto = flag(opt(v, "axis", "auto_scale"), true);
    let mut domain = match (fixed_lo.or(lo), fixed_hi.or(hi)) {
        (Some(a), Some(b)) if b > a => Some((a, b)),
        (Some(a), _) => Some((a, a + 1.0)),
        (None, Some(b)) => Some((b - 1.0, b)),
        (None, None) => None,
    };
    let mut units: Vec<Unit> = if auto {
        let span = domain.map_or(30.0, |(a, b)| (b - a).max(1.0));
        vec![auto_unit(span, chart_w)]
    } else {
        // Desktop 2.160: the primary unit on the lower row, the secondary unit above it (the
        // primary again when unset or finer), no upper row when `secondaryUnit` is 'none'
        let p = Unit::of(sk(gantt_axis(v), "primary_unit")).unwrap_or(Unit::Month);
        match sk(gantt_axis(v), "secondary_unit") {
            "none" => vec![p],
            s => vec![Unit::of(s).map_or(p, |u| u.max(p)), p],
        }
    };
    // the time line runs from the first date to the last, not widened to whole units (Desktop
    // 2.160 drew part of the first and last month)
    // the reader's zoom: a window of the whole time line, at least a day wide, whose unit
    // auto-scales again
    let full = domain;
    let mut zoom = 1.0f32;
    let mut at = 0.0f32;
    if let Some((a, b)) = full
        && view.zoom.is_finite()
        && view.zoom > 1.0
    {
        let span = b - a;
        let z = f64::from(view.zoom.min(MAX_ZOOM)).min(span.max(1.0));
        if z > 1.0 {
            zoom = z as f32;
            at = if view.at.is_finite() {
                view.at.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let window = span / z;
            let start = a + f64::from(at) * (span - window);
            domain = Some((start, start + window));
            if auto {
                units = vec![auto_unit(window, chart_w)];
            }
        }
    }
    let hbar = zoom > 1.0;
    let position = sk(gantt_axis(v), "position");
    let show_axis = flag(opt(v, "axis_tick", "show"), true);
    let (top, bottom) = match position {
        "bottom" => (false, true),
        "both" => (true, true),
        _ => (true, false),
    };
    let (top, bottom) = (top && show_axis, bottom && show_axis);
    let levels = units.len() as f32 * LEVEL_H;
    let headers = flag(opt(v, "column_headers", "show"), true);
    let header_h = if top {
        levels
    } else if headers {
        LEVEL_H
    } else {
        0.0
    };
    let footer_h = if bottom { levels } else { 0.0 };
    let bar_h = number(opt(v, "bar", "height"), BAR_H, 2.0, 80.0);
    let value_px = number(opt(v, "column_value", "font_size"), 9.0, 5.0, 40.0) * PT;
    // Desktop 2.160: 22 px rows for 11 px and for its default 15 px bars
    let row_h = (bar_h + 7.0).max(value_px * 1.9).max(ROW_H).round();
    // the rows' area, above the zoom bar and the bottom axis; the reader's scroll position
    // keeps it full (the last line at its bottom)
    let rows_bottom = (h - footer_h - if hbar || list.is_some() { SCROLL_W } else { 0.0 }).max(header_h);
    let fit = ((rows_bottom - header_h + 0.5) / row_h).floor().max(0.0) as usize;
    let total = lines.len();
    let first = view.first.min(total.saturating_sub(fit));
    let vbar = total > fit && fit > 0;
    if vbar {
        chart_w = (chart_w - SCROLL_W).max(1.0);
    }
    let mut lines: Vec<Line> = lines.into_iter().skip(first).take(fit).collect();
    for (k, l) in lines.iter_mut().enumerate() {
        l.y = header_h + k as f32 * row_h;
    }
    let cut = total.saturating_sub(first + lines.len());
    Layout {
        roles,
        lines,
        cut,
        first,
        total,
        rows_bottom,
        vbar,
        hbar,
        full,
        zoom,
        at,
        panel,
        list,
        across,
        task_w,
        detail_w,
        chart_x,
        chart_w,
        header_h,
        footer_h,
        row_h,
        bar_h,
        domain,
        units,
        top,
        bottom,
        invert: flag(opt(v, "axis", "invert"), false),
    }
}

fn gantt_axis(v: &Value) -> &Value {
    get(gantt(v), "axis")
}

/// The ticks of `unit` in the time line: (start serial, label).
fn ticks(lay: &Layout, unit: Unit, v: &Value, ctx: &Ctx<'_>, single: bool) -> Vec<(f64, String)> {
    let Some((lo, hi)) = lay.domain else {
        return Vec::new();
    };
    let own = match unit {
        Unit::Day => sk(gantt_axis(v), "format_day"),
        Unit::Month => sk(gantt_axis(v), "format_month"),
        Unit::Year => sk(gantt_axis(v), "format_year"),
    };
    let culture = ctx.loc.culture;
    let mut out = Vec::new();
    let mut t = unit.floor(lo);
    let mut first = true;
    while t < hi && out.len() < MAX_TICKS {
        let (y, m, d) = bicraft_locale::calendar::civil_from_serial(t as i64);
        let label = if !own.is_empty() {
            bicraft_locale::vb::format_date(t, own, culture).unwrap_or_default()
        } else {
            let month = culture
                .months_abbr
                .get(usize::try_from(m - 1).unwrap_or(0))
                .copied()
                .unwrap_or("");
            match unit {
                Unit::Year => y.saturating_add(culture.year_offset()).to_string(),
                Unit::Month => month.to_string(),
                Unit::Day if single && (first || d == 1) => format!("{d} {month}"),
                Unit::Day => d.to_string(),
            }
        };
        out.push((t, label));
        first = false;
        let n = unit.next(t);
        if n <= t {
            break;
        }
        t = n;
    }
    out
}

fn color_of(x: &Value) -> Option<Rgb> {
    Rgb::from_value(x)
}

/// `transparency` (percent) as an opacity.
fn alpha_of(x: &Value, default: f32) -> f32 {
    1.0 - number(x, default, 0.0, 100.0) / 100.0
}

fn text_font(v: &Value, object: &str, ctx: &Ctx<'_>, px: f32) -> Font {
    // the first family of a CSS-style list ("'Segoe UI', wf_segoe-ui_normal")
    let fam = opt(v, object, "font_family")
        .as_str()
        .and_then(|s| s.split(',').next())
        .map(|s| s.trim().trim_matches(['\'', '"']).to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| ctx.font.clone());
    let mut f = Font::new(&fam, px);
    if flag(opt(v, object, "bold"), false) {
        f = f.weight(700);
    }
    f.italic = flag(opt(v, object, "italic"), false);
    f
}

/// The tooltip rows of a line.
fn tip(lay: &Layout, ds: &Dataset, l: &Line, ctx: &Ctx<'_>) -> Vec<(String, String)> {
    let r = &lay.roles;
    let name = |c: usize| ds.cols.get(c).map(|c| c.name.clone()).unwrap_or_default();
    let text = |row: usize, c: usize| -> String {
        let x = cell(ds, row, Some(c));
        match ds.cols.get(c) {
            _ if x.is_null() => ctx.blank(),
            Some(col) => hits::cell_as(x, &col.cf_as(ds.fmts.get(row, c)), ctx),
            None => String::new(),
        }
    };
    let mut out = Vec::new();
    match l.kind {
        Kind::Category { level, .. } => {
            if let (Some(c), Some(m)) = (r.cats.get(level), l.path.last()) {
                let col = ds.cols.get(*c);
                let label = match col {
                    _ if m.is_null() => ctx.blank(),
                    Some(col) => hits::cell(m, col, ctx),
                    None => String::new(),
                };
                out.push((name(*c), label));
            }
        }
        Kind::Task { row } => {
            for c in r.cats.iter().chain(r.task.iter()) {
                out.push((name(*c), text(row, *c)));
            }
            for c in [r.start, r.end, r.progress]
                .into_iter()
                .flatten()
                .chain(r.details.iter().copied())
                .chain(r.tips.iter().copied())
            {
                out.push((name(c), text(row, c)));
            }
        }
    }
    out
}

/// The selection point of a line: its categories and, for a task, the task.
fn point(lay: &Layout, l: &Line) -> Point {
    let r = &lay.roles;
    let mut cols: Vec<usize> = r.cats.clone();
    if matches!(l.kind, Kind::Task { .. })
        && let Some(t) = r.task
    {
        cols.push(t);
    }
    cols.into_iter().zip(l.path.iter().cloned()).collect()
}

/// The colour a `row` entry with a data selector gives the category member it names (and the
/// lines under it), the most specific entry first: Desktop 2.160 colours that member's row and
/// its tasks' bars with it, whatever `colorByCategory` says (docs/formats/gantt.md).
fn member_color(v: &Value, roles: &Roles, path: &[Value], same: TextIdentity) -> Option<Rgb> {
    let mut best: Option<(usize, Rgb)> = None;
    for e in arr(get(get(v, "format"), "gantt_rows")).iter().take(500) {
        let Some(c) = color_of(get(e, "color")) else {
            continue;
        };
        let pairs = arr(get(e, "path"));
        let names = !pairs.is_empty()
            && pairs.iter().all(|p| {
                let col = get(p, "c").as_u64();
                roles
                    .cats
                    .iter()
                    .position(|x| Some(*x as u64) == col)
                    .and_then(|k| path.get(k))
                    .is_some_and(|m| hits::same(same, m, get(p, "v")))
            });
        if names && best.is_none_or(|(n, _)| pairs.len() >= n) {
            best = Some((pairs.len(), c));
        }
    }
    best.map(|(_, c)| c)
}

/// The row colour of a line: its category member's, else `row.color`, else the theme's first
/// colour (`colorByCategory` alone changes no colour in Desktop 2.160).
fn row_color(v: &Value, ctx: &Ctx<'_>, roles: &Roles, l: &Line) -> Rgb {
    member_color(v, roles, &l.path, ctx.identity)
        .or_else(|| color_of(opt(v, "row", "color")))
        .unwrap_or_else(|| ctx.color(0))
}

/// The fill of a shape object (`milestone`, `progress`): its own colour unless switched off.
fn shape_color(v: &Value, object: &str, base: Rgb) -> Rgb {
    // a colour set without the switch (the Format pane writes only the colour) applies too
    if flag(opt(v, object, "customize_color"), true) {
        color_of(opt(v, object, "color")).unwrap_or(base)
    } else {
        base
    }
}

/// A bar's fill: the row colour, unless `bar.customizeColor` is on with a colour (Desktop 2.160
/// ignored `bar.color` without the switch).
fn bar_color(v: &Value, base: Rgb) -> Rgb {
    if flag(opt(v, "bar", "customize_color"), false) {
        color_of(opt(v, "bar", "color")).unwrap_or(base)
    } else {
        base
    }
}

/// A shape's border, when shown: (colour, width).
fn border(v: &Value, object: &str, fill: Rgb, ctx: &Ctx<'_>) -> Option<(Rgb, f32)> {
    if !flag(opt(v, object, "border_show"), false) {
        return None;
    }
    let c = if flag(opt(v, object, "border_match"), false) {
        fill
    } else {
        color_of(opt(v, object, "border_color")).unwrap_or(ctx.fg)
    };
    Some((c, number(opt(v, object, "border_width"), 1.0, 0.0, 20.0)))
}

fn dash_of(style: &str, width: f32) -> crate::canvas::Dash {
    match style {
        "dashed" => Some((width * 4.0, width * 3.0)),
        "dotted" => Some((width, width * 2.0)),
        _ => None,
    }
}

/// The expand/collapse icon of a category row (`row.expandCollapseToggleType`: 0 chevron, 1
/// plus/minus, 2 caret).
fn toggle_icon(cv: &mut Canvas, kind: u64, x: f32, cy: f32, open: bool, c: Rgb) {
    let s = 3.5;
    let cx = x + ICON_W / 2.0 - 2.0;
    match kind {
        1 => {
            cv.round_rect(cx - s, cy - s, 2.0 * s, 2.0 * s, 0.0, None, Some((c, 1.0, None)));
            cv.line(cx - s + 1.5, cy, cx + s - 1.5, cy, c, 1.0, None);
            if !open {
                cv.line(cx, cy - s + 1.5, cx, cy + s - 1.5, c, 1.0, None);
            }
        }
        2 => {
            let pts = if open {
                [
                    (cx - s, cy - s / 2.0),
                    (cx + s, cy - s / 2.0),
                    (cx, cy + s / 2.0 + 1.0),
                ]
            } else {
                [
                    (cx - s / 2.0, cy - s),
                    (cx - s / 2.0, cy + s),
                    (cx + s / 2.0 + 1.0, cy),
                ]
            };
            cv.polygon(&pts, c, 1.0);
        }
        _ => {
            let pts = if open {
                vec![(cx - s, cy - s / 2.0), (cx, cy + s / 2.0), (cx + s, cy - s / 2.0)]
            } else {
                vec![(cx - s / 2.0, cy - s), (cx + s / 2.0, cy), (cx - s / 2.0, cy + s)]
            };
            cv.polyline(&pts, c, 1.0, 1.3, None);
        }
    }
}

/// A milestone shape centred on `(cx, cy)` of size `s`.
fn milestone_shape(
    cv: &mut Canvas,
    shape: &str,
    cx: f32,
    cy: f32,
    s: f32,
    fill: (Rgb, f32),
    line: Option<(Rgb, f32)>,
) {
    let r = s / 2.0;
    let pts: Vec<(f32, f32)> = match shape {
        "circle" => {
            cv.circle(cx, cy, r, Some(fill), line);
            return;
        }
        "square" => vec![
            (cx - r, cy - r),
            (cx + r, cy - r),
            (cx + r, cy + r),
            (cx - r, cy + r),
        ],
        "triangle" => vec![(cx, cy - r), (cx + r, cy + r), (cx - r, cy + r)],
        _ => vec![(cx, cy - r), (cx + r, cy), (cx, cy + r), (cx - r, cy)],
    };
    cv.polygon(&pts, fill.0, fill.1);
    if let Some((c, w)) = line {
        let mut closed = pts.clone();
        if let Some(p) = pts.first() {
            closed.push(*p);
        }
        cv.polyline(&closed, c, 1.0, w, None);
    }
}

/// Draws the Gantt body under the reader's view of it (`ctx.gantt`): the number of lines not
/// drawn (scrolled out above or below the body); `None` when it has no task field to list.
pub fn gantt_body(cv: &mut Canvas, v: &Value, ds: &Dataset, b: Bx, ctx: &Ctx<'_>) -> Option<usize> {
    let view = ctx.gantt.get(sk(v, "name")).copied().unwrap_or_default();
    let lay = layout_in(v, ds, b.w, b.h, view, ctx.identity);
    lay.roles.task?;
    let (w, h) = (b.w, b.h);
    let rows_bottom = lay.rows_bottom;
    // where the app lays its scroll and zoom controls (behind the lines' own regions)
    if ctx.ix.on() {
        cv.hit(ctx.ix.hit(
            HitShape::Rect { x: 0.0, y: 0.0, w, h },
            ctx.ix.menu(
                "gantt_view",
                serde_json::json!({
                    "first": lay.first, "shown": lay.lines.len(), "total": lay.total,
                    "header_h": lay.header_h, "rows_bottom": rows_bottom, "row_h": lay.row_h,
                    "chart_x": lay.chart_x, "chart_w": lay.chart_w, "footer_h": lay.footer_h,
                    "vbar": lay.vbar, "hbar": lay.hbar, "zoom": lay.zoom, "at": lay.at,
                    "panel": lay.panel, "list": lay.list, "across": lay.across,
                }),
            ),
            Vec::new(),
        ));
    }
    let rows_end = lay
        .lines
        .last()
        .map_or(lay.header_h, |l| l.y + lay.row_h)
        .min(rows_bottom);
    let value_px = number(opt(v, "column_value", "font_size"), 9.0, 5.0, 40.0) * PT;
    // column headers are 12 pt unless set (Desktop 2.160)
    let header_px = number(opt(v, "column_headers", "font_size"), 12.0, 5.0, 40.0) * PT;
    // time-line labels are 12 pt unless set (Desktop 2.160)
    let tick_px = number(opt(v, "axis_tick", "font_size"), 12.0, 5.0, 40.0) * PT;
    let ink = color_of(opt(v, "column_value", "color")).unwrap_or(ctx.fg);
    let head_ink = color_of(opt(v, "column_headers", "color")).unwrap_or(ctx.fg);
    let tick_ink = color_of(opt(v, "axis_tick", "color")).unwrap_or(ctx.fg2);
    let grid = color_of(opt(v, "axis", "gridline_color")).unwrap_or(ctx.grid);
    let indent = number(opt(v, "row", "indent"), INDENT, 0.0, 100.0);
    let toggle = fin(opt(v, "row", "toggle_type")).map_or(0, |t| t.clamp(0.0, 2.0) as u64);
    let icon_ink = color_of(opt(v, "row", "icon_color")).unwrap_or(ctx.fg2);

    // the column headers' band
    if lay.header_h > 0.0
        && let Some(bg) = color_of(opt(v, "column_headers", "background_color"))
    {
        let a = alpha_of(opt(v, "column_headers", "background_transparency"), 0.0);
        cv.rect(0.0, 0.0, lay.chart_x, lay.header_h, bg, a);
    }
    // category backgrounds: the row colour, lighter at each level
    let bg_show = flag(opt(v, "row", "background_show"), true);
    for l in &lay.lines {
        let Kind::Category { level, .. } = l.kind else {
            continue;
        };
        if !bg_show {
            break;
        }
        let custom = flag(opt(v, "row", "background_customize"), true);
        let (c, t) = match color_of(opt(v, "row", "background_color")) {
            Some(c) if custom => (c, alpha_of(opt(v, "row", "background_transparency"), 70.0)),
            _ => {
                // the cascade ends at the deepest level: one category level is 90 % transparent
                // (Desktop 2.160), two are 80 % then 90 %
                let k = MAX_CATS - lay.roles.cats.len().clamp(1, MAX_CATS) + level;
                (
                    row_color(v, ctx, &lay.roles, l),
                    1.0 - CATEGORY_TRANSPARENCY.get(k).copied().unwrap_or(0.9),
                )
            }
        };
        cv.rect(0.0, l.y, w, lay.row_h, c, t);
    }
    // shaded week days (where a day is at least 2 px wide)
    let shading = flag(opt(v, "axis", "shading_show"), false);
    if shading && let Some((lo, hi)) = lay.domain {
        let days: Vec<i64> = match get(gantt_axis(v), "shading_days").as_array() {
            Some(a) => a
                .iter()
                .filter_map(Value::as_i64)
                .filter(|d| (0..7).contains(d))
                .collect(),
            None => vec![0, 6],
        };
        let day_w = lay.chart_w / (hi - lo).max(1e-9) as f32;
        if day_w >= 2.0 && !days.is_empty() {
            let c = color_of(opt(v, "axis", "shading_color")).unwrap_or(ctx.band);
            let a = alpha_of(opt(v, "axis", "shading_transparency"), 0.0);
            let mut t = lo.floor();
            let mut n = 0;
            while t < hi && n < MAX_TICKS * 4 {
                let wd = bicraft_locale::calendar::weekday_of_serial(t as i64);
                if days.contains(&wd) {
                    let (x0, x1) = (lay.x_of(t.max(lo)), lay.x_of((t + 1.0).min(hi)));
                    cv.rect(
                        x0.min(x1),
                        lay.header_h,
                        (x1 - x0).abs(),
                        rows_end - lay.header_h,
                        c,
                        a,
                    );
                }
                t += 1.0;
                n += 1;
            }
        }
    }
    // gridlines at the finest level's units
    if flag(opt(v, "axis", "gridline_show"), true)
        && let Some(u) = lay.units.last().copied()
    {
        let width = number(opt(v, "axis", "gridline_thickness"), 1.0, 0.0, 10.0);
        let a = alpha_of(opt(v, "axis", "gridline_transparency"), 0.0);
        let dash = dash_of(sk(gantt_axis(v), "gridline_style"), width);
        let ts = ticks(&lay, u, v, ctx, lay.units.len() == 1);
        // too dense: every k-th
        let step = (ts.len() as f32 * 4.0 / lay.chart_w.max(1.0)).ceil().max(1.0) as usize;
        let lo = lay.domain.map_or(f64::MIN, |d| d.0);
        for (t, _) in ts.iter().step_by(step) {
            if *t < lo {
                continue;
            }
            let x = lay.x_of(*t);
            cv.line_a(x, lay.header_h, x, rows_end, grid, a, width, dash, false);
        }
    }
    // a line where a year begins, across the rows (Desktop 2.160), when the time line goes by smaller units
    if let Some((lo, hi)) = lay.domain
        && lay.units.last().is_some_and(|u| *u != Unit::Year)
    {
        let mut t = Unit::Year.next(lo);
        for _ in 0..MAX_TICKS {
            if t >= hi {
                break;
            }
            let x = lay.x_of(t);
            cv.line(x, lay.header_h, x, rows_end, grid.mix(ctx.fg, 0.35), 1.0, None);
            t = Unit::Year.next(t);
        }
    }
    // row dividers
    if flag(opt(v, "row", "divider_show"), true) {
        let c = color_of(opt(v, "row", "divider_color")).unwrap_or(ctx.grid);
        let width = number(opt(v, "row", "divider_width"), 1.0, 0.0, 10.0);
        let a = alpha_of(opt(v, "row", "divider_transparency"), 0.0);
        let dash = dash_of(sk(get(gantt(v), "row"), "divider_style"), width);
        for l in &lay.lines {
            let y = l.y + lay.row_h - width / 2.0;
            cv.line_a(0.0, y, w, y, c, a, width, dash, false);
        }
    }
    // the separators of the task list and the axis band
    if lay.chart_x > 0.0 {
        cv.line(
            lay.chart_x - 0.5,
            0.0,
            lay.chart_x - 0.5,
            rows_bottom,
            ctx.grid,
            1.0,
            None,
        );
    }
    if lay.header_h > 0.0 {
        cv.line(
            0.0,
            lay.header_h - 0.5,
            w,
            lay.header_h - 0.5,
            ctx.grid,
            1.0,
            None,
        );
    }
    // the texts of a list that scrolls are drawn apart, to be cut at its panel's edges
    let mut apart = lay
        .list
        .and_then(|_| cv.layer(0.0, 0.0, lay.panel, rows_bottom.max(1.0)));
    let from = if apart.is_some() { -lay.across } else { 0.0 };
    // column headers
    let pad = 4.0;
    if flag(opt(v, "column_headers", "show"), true) && lay.header_h > 0.0 {
        let f = text_font(v, "column_headers", ctx, header_px).weight(600);
        let f = if flag(opt(v, "column_headers", "bold"), false) {
            f.weight(700)
        } else {
            f
        };
        let y = lay.header_h - LEVEL_H / 2.0;
        let mut x = from;
        let cv = apart.as_mut().unwrap_or(&mut *cv);
        let heads = lay.roles.task.into_iter().zip([lay.task_w]).chain(
            lay.roles
                .details
                .iter()
                .copied()
                .zip(lay.detail_w.iter().copied()),
        );
        for (c, cw) in heads {
            // (a summed column by its own name, as Desktop 2.160 heads it)
            let name = ds.cols.get(c).map_or("", |c| c.bare.as_ref().unwrap_or(&c.name));
            let s = ctx.fonts.fit(&f, name, (cw - 2.0 * pad).max(0.0));
            cv.text(
                ctx.fonts,
                &Text::new(&s, f.clone(), head_ink).base(Base::Central),
                x + pad,
                y,
            );
            x += cw;
        }
    }
    // axis labels
    let tick_font = text_font(v, "axis_tick", ctx, tick_px);
    // auto-scale's one row of days names the month with the first day and each 1st; months
    // carry no year, auto-scaled or fixed (Desktop 2.160)
    let single = lay.units.len() == 1 && flag(opt(v, "axis", "auto_scale"), true);
    for (k, u) in lay.units.iter().enumerate() {
        let ts = ticks(&lay, *u, v, ctx, single);
        let Some((lo, hi)) = lay.domain else {
            break;
        };
        let mut bands = Vec::new();
        if lay.top {
            bands.push(k as f32 * LEVEL_H);
        }
        if lay.bottom {
            bands.push(h - lay.footer_h + k as f32 * LEVEL_H);
        }
        for by in bands {
            for (t, s) in &ts {
                let x = lay.x_of(t.max(lo));
                if k + 1 < lay.units.len() && lay.units.get(k + 1) != Some(u) {
                    // an upper level: its boundaries across the band
                    cv.line(x, by, x, by + LEVEL_H, ctx.grid, 1.0, None);
                }
                let end = lay.x_of(u.next(*t).min(hi));
                let (x0, x1) = (x.min(end), x.max(end));
                // a unit narrower than MIN_LABEL_UNIT has no label; a wider one shows its label
                // centred in the part shown, cut with an ellipsis to that part less a margin
                // (Desktop 2.160): the partial first and last units are judged on their whole
                // width ("ja…" in 29 px of a 46 px January, Desktop 2.160.1233.0)
                let whole = (lay.x_of(u.next(*t)) - lay.x_of(*t)).abs();
                if whole < MIN_LABEL_UNIT {
                    continue;
                }
                let s = ctx.fonts.fit(&tick_font, s, (x1 - x0 - LABEL_MARGIN).max(0.0));
                if s.is_empty() {
                    continue;
                }
                let tx = (x0 + x1) / 2.0;
                cv.text(
                    ctx.fonts,
                    &Text::new(&s, tick_font.clone(), tick_ink)
                        .anchor(Anchor::Middle)
                        .base(Base::Central),
                    tx,
                    by + LEVEL_H / 2.0,
                );
            }
        }
    }
    // the lines: labels, details, bars, milestones, progress
    let value_font = text_font(v, "column_value", ctx, value_px);
    let bar_show = flag(opt(v, "bar", "show"), true);
    let ms_show = flag(opt(v, "milestone", "show"), true);
    let pr_show = flag(opt(v, "progress", "show"), true) && lay.roles.progress.is_some();
    let radius = number(opt(v, "bar", "corner_radius"), 2.0, 0.0, 40.0);
    let bar_a = alpha_of(opt(v, "bar", "transparency"), 0.0);
    let pr_a = alpha_of(opt(v, "progress", "transparency"), PROGRESS_TRANSPARENCY);
    let pr_rel = number(opt(v, "progress", "relative_height"), 100.0, 1.0, 100.0) / 100.0;
    let pr_radius = number(opt(v, "progress", "corner_radius"), radius, 0.0, 40.0);
    let ms_size = number(opt(v, "milestone", "size"), lay.bar_h, 2.0, 80.0);
    let ms_alpha = alpha_of(opt(v, "milestone", "transparency"), 0.0);
    let ms_shape = sk(get(gantt(v), "milestone"), "shape");
    for l in &lay.lines {
        let pt = point(&lay, l);
        let mut alpha = ctx.ix.alpha(&pt);
        if let (Some(hl), Kind::Task { row }) = (&ds.hl, &l.kind) {
            let lit = hl.get(*row).is_some_and(|r| {
                [lay.roles.start, lay.roles.end, lay.roles.progress]
                    .into_iter()
                    .flatten()
                    .any(|c| r.get(c).is_some_and(|x| !x.is_null()))
            });
            if !lit {
                alpha = hits::DIM;
            }
        }
        let cy = l.y + lay.row_h / 2.0;
        let is_cat = matches!(l.kind, Kind::Category { .. });
        // the label, indented, with its icon
        let x = from + pad + l.level as f32 * indent;
        let on = apart.as_mut().unwrap_or(&mut *cv);
        let lx = if let Kind::Category { collapsed, .. } = l.kind {
            toggle_icon(on, toggle, x, cy, !collapsed, icon_ink);
            x + ICON_W
        } else if lay.roles.cats.is_empty() {
            x
        } else {
            x + ICON_W
        };
        let raw = l.path.last().unwrap_or(&Value::Null);
        let col = if is_cat {
            if let Kind::Category { level, .. } = l.kind {
                lay.roles.cats.get(level).and_then(|c| ds.cols.get(*c))
            } else {
                None
            }
        } else {
            lay.roles.task.and_then(|c| ds.cols.get(c))
        };
        let label = match col {
            _ if raw.is_null() => ctx.blank(),
            Some(c) => hits::cell(raw, c, ctx),
            None => String::new(),
        };
        let f = if is_cat {
            value_font.clone().weight(600)
        } else {
            value_font.clone()
        };
        let s = ctx.fonts.fit(&f, &label, (from + lay.task_w - lx - pad).max(0.0));
        on.text(
            ctx.fonts,
            &Text {
                alpha,
                ..Text::new(&s, f.clone(), ink).base(Base::Central)
            },
            lx,
            cy,
        );
        // a task's detail values, or a category's evaluated for the category (Desktop 2.160)
        let values = match l.kind {
            Kind::Task { row } => ds.rows.get(row).map(|r| (r, &ds.fmts, row)),
            Kind::Category { level, .. } => category_row(ds, &lay.roles, level, &l.path, ctx.identity),
        };
        let untotalled = |c: &Col| match l.kind {
            Kind::Category { level, .. } => c.untotalled_at(level + 1, 0),
            Kind::Task { .. } => false,
        };
        let none = (Vec::new(), CellFormats::default());
        let values = values.or_else(|| {
            let missing = lay
                .roles
                .details
                .iter()
                .filter_map(|c| ds.cols.get(*c))
                .any(&untotalled);
            missing.then_some((&none.0, &none.1, 0))
        });
        if let Some((values, fmts, row)) = values {
            let mut dx = from + lay.task_w;
            for (c, cw) in lay.roles.details.iter().zip(&lay.detail_w) {
                let x = values.get(*c).unwrap_or(&Value::Null);
                let s = match ds.cols.get(*c) {
                    Some(col) if untotalled(col) => crate::tables::not_computed(ctx),
                    _ if x.is_null() => String::new(),
                    Some(col) => hits::cell_as(x, &col.cf_as(fmts.get(row, *c)), ctx),
                    None => String::new(),
                };
                let s = ctx.fonts.fit(&value_font, &s, (cw - 2.0 * pad).max(0.0));
                let (tx, anchor) = match sk(get(gantt(v), "column_value"), "alignment") {
                    "center" => (dx + cw / 2.0, Anchor::Middle),
                    "right" => (dx + cw - pad, Anchor::End),
                    // (numbers at the left too, as Desktop 2.160 draws them)
                    _ => (dx + pad, Anchor::Start),
                };
                on.text(
                    ctx.fonts,
                    &Text {
                        alpha,
                        ..Text::new(&s, value_font.clone(), ink)
                            .anchor(anchor)
                            .base(Base::Central)
                    },
                    tx,
                    cy,
                );
                dx += cw;
            }
        }
        // the bar, clipped to the time line
        let base = row_color(v, ctx, &lay.roles, l);
        let (cx0, cx1) = (lay.chart_x, lay.chart_x + lay.chart_w);
        // a category row has no bar of its own (Desktop 2.160)
        if bar_show
            && !is_cat
            && let Some((bx, bw)) = lay.bar(l)
        {
            let (x0, x1) = (bx.max(cx0), (bx + bw).min(cx1));
            if x1 > x0 {
                {
                    let fill = bar_color(v, base);
                    let y0 = cy - lay.bar_h / 2.0;
                    cv.round_rect(
                        x0,
                        y0,
                        x1 - x0,
                        lay.bar_h,
                        radius,
                        Some((fill, bar_a * alpha)),
                        border(v, "bar", fill, ctx).map(|(c, w)| (c, w, None)),
                    );
                    if pr_show && let Some(p) = l.progress.filter(|p| *p > 0.0) {
                        // done: a veil over the bar's start, white unless the progress has its
                        // own colour, 70 % transparent by default (Desktop 2.160)
                        let pf = shape_color(v, "progress", Rgb::WHITE);
                        let ph = lay.bar_h * pr_rel;
                        let pw = bw * p as f32;
                        // done from the start: the left end, or the right when inverted
                        let (p0, p1) = if lay.invert {
                            (bx + bw - pw, bx + bw)
                        } else {
                            (bx, bx + pw)
                        };
                        let (p0, p1) = (p0.max(cx0), p1.min(cx1));
                        if p1 > p0 {
                            cv.round_rect(
                                p0,
                                cy - ph / 2.0,
                                p1 - p0,
                                ph,
                                pr_radius,
                                Some((pf, pr_a * alpha)),
                                border(v, "progress", pf, ctx).map(|(c, w)| (c, w, None)),
                            );
                        }
                    }
                }
            }
        }
        if ms_show
            && let Some(mx) = lay.milestone(l)
            && mx >= cx0
            && mx <= cx1
        {
            let fill = shape_color(v, "milestone", base);
            milestone_shape(
                cv,
                ms_shape,
                mx,
                cy,
                ms_size,
                (fill, ms_alpha * alpha),
                border(v, "milestone", fill, ctx),
            );
        }
        if ctx.ix.on() {
            cv.hit(ctx.ix.hit(
                HitShape::Rect {
                    x: 0.0,
                    y: l.y,
                    w,
                    h: lay.row_h,
                },
                ctx.ix.select(&pt),
                tip(&lay, ds, l, ctx),
            ));
            // the expand/collapse icon, over the row: the reader's gantt_toggle
            let icon = (x - 2.0).max(0.0)..(x + ICON_W).min(lay.panel);
            if let Kind::Category { collapsed, .. } = l.kind
                && icon.end - icon.start > 4.0
            {
                let (page, visual) = ctx.ix.page_visual();
                cv.hit(ctx.ix.hit(
                    HitShape::Rect {
                        x: icon.start,
                        y: l.y,
                        w: icon.end - icon.start,
                        h: lay.row_h,
                    },
                    ctx.ix.plain(serde_json::json!({
                        "action": "gantt_toggle", "page": page, "visual": visual,
                        "path": l.path, "collapsed": !collapsed,
                    })),
                    Vec::new(),
                ));
            }
        }
    }
    if let Some(list) = &apart {
        cv.draw(list, 0.0, 0.0, 1.0);
    }
    today_line(cv, &lay, rows_end, ctx);
    scroll_bars(cv, &lay, ctx);
    Some(lay.first + lay.cut)
}

/// The reader's today (`RenderOptions::today`, the app's view option) across the rows, where it
/// falls in the window of the time line: a dashed line in the accent colour, named in its tip
/// (BIcraft's own marker: the schema has no property for it), with a mark in the header band.
fn today_line(cv: &mut Canvas, lay: &Layout, rows_end: f32, ctx: &Ctx<'_>) {
    let (Some(t), Some((lo, hi))) = (ctx.today, lay.domain) else {
        return;
    };
    // the middle of the day
    let t = t.floor() + 0.5;
    if t < lo || t > hi || rows_end <= lay.header_h {
        return;
    }
    let x = lay.x_of(t);
    cv.line_a(
        x,
        lay.header_h,
        x,
        rows_end,
        ctx.accent,
        1.0,
        TODAY_W,
        dash_of("dashed", TODAY_W),
        false,
    );
    // a small triangle at the foot of the header band points at it, and names it in its tip
    // (over the band, so the rows keep their clicks)
    if lay.header_h >= TODAY_MARK {
        let y = lay.header_h;
        cv.polygon(
            &[
                (x - TODAY_MARK / 2.0, y - TODAY_MARK),
                (x + TODAY_MARK / 2.0, y - TODAY_MARK),
                (x, y),
            ],
            ctx.accent,
            1.0,
        );
        if ctx.ix.on() {
            let culture = ctx.loc.culture;
            let date =
                bicraft_locale::vb::format_date(t.floor(), culture.short_date, culture).unwrap_or_default();
            cv.hit(ctx.ix.hit(
                HitShape::Rect {
                    x: x - TODAY_MARK,
                    y: y - TODAY_MARK,
                    w: 2.0 * TODAY_MARK,
                    h: TODAY_MARK,
                },
                hits::HitAction::None,
                vec![(ctx.t("today", "Today"), date)],
            ));
        }
    }
}

/// The task list's scroll bar where its columns go past its panel, the rows' on the right of the time line and, when zoomed, the window's bar under
/// the rows: a track and a thumb for the part shown.
fn scroll_bars(cv: &mut Canvas, lay: &Layout, ctx: &Ctx<'_>) {
    let thumb = ctx.muted;
    if let Some(all) = lay.list {
        let y = lay.rows_bottom;
        let wide = (lay.panel * lay.panel / all.max(1.0)).max(12.0_f32.min(lay.panel));
        let at = lay.across / (all - lay.panel).max(1e-3) * (lay.panel - wide);
        cv.rect(0.0, y, lay.panel, SCROLL_W, ctx.band, 1.0);
        cv.round_rect(at, y + 1.5, wide, SCROLL_W - 3.0, 2.5, Some((thumb, 1.0)), None);
    }
    if lay.vbar {
        let (x, y0) = (lay.chart_x + lay.chart_w, lay.header_h);
        let len = (lay.rows_bottom - y0).max(0.0);
        let total = lay.total.max(1) as f32;
        let t0 = y0 + len * lay.first as f32 / total;
        let tl = (len * lay.lines.len() as f32 / total).max(12.0_f32.min(len));
        cv.rect(x, y0, SCROLL_W, len, ctx.band, 1.0);
        cv.round_rect(
            x + 1.5,
            t0.min(y0 + len - tl),
            SCROLL_W - 3.0,
            tl,
            2.5,
            Some((thumb, 1.0)),
            None,
        );
    }
    if lay.hbar
        && let (Some((a, b)), Some((lo, hi))) = (lay.full, lay.domain)
    {
        let (x0, y) = (lay.chart_x, lay.rows_bottom);
        let span = (b - a).max(1e-9);
        let k0 = ((lo - a) / span).clamp(0.0, 1.0) as f32;
        let k1 = ((hi - a) / span).clamp(0.0, 1.0) as f32;
        let (k0, k1) = if lay.invert {
            (1.0 - k1, 1.0 - k0)
        } else {
            (k0, k1)
        };
        let tw = ((k1 - k0) * lay.chart_w).max(12.0_f32.min(lay.chart_w));
        cv.rect(x0, y, lay.chart_w, SCROLL_W, ctx.band, 1.0);
        cv.round_rect(
            (x0 + k0 * lay.chart_w).min(x0 + lay.chart_w - tw),
            y + 1.5,
            tw,
            SCROLL_W - 3.0,
            2.5,
            Some((thumb, 1.0)),
            None,
        );
    }
}
