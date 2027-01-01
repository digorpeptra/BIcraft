//! `visual.heat_grid`: a grid coloured by its values, from two columns and a measure, in one step.
//!
//! Role: create visual
//!
//! It writes a plain matrix (`pivotTable`) with its own conditional format, totals, widths and row
//! padding, and nothing of BIcraft's: any tool that edits a matrix edits it. It adds one, or turns a
//! visual of two columns and a value (a table, a matrix, a chart) into one.
//!
//! - **Colours.** The fill is a colour scale over the cells (`apply_to: values`), never over the
//!   totals; a blank cell keeps the page's background, which no colour of the scales comes near.
//!   One direction goes from pale to strong; two directions go from orange through grey to blue,
//!   apart for the usual colour blindnesses. Without `scale`, two when the cells have both signs;
//!   the answer says which, and why. On a dark background the strong end of one direction
//!   is the bright one, and the middle of two is the dark one.
//! - **Figures.** One ink (dark or white) reads at 4.5:1 or more on every colour between the ends,
//!   so it holds whatever the data become; colours no ink reads on are refused with figures. Hidden
//!   figures are written in the colour of their cell.
//! - **Sizes.** The columns share the width right of the row labels, the rows the height. They follow a
//!   grid given another size ([`following`]) until somebody sets one of them by hand.
//! - **Order.** Days, months and hours written as texts: [`crate::calendar_order`].

use bicraft_model::SemanticModel;
use bicraft_render::look::contrast;
use bicraft_report::{FieldBinding, FieldRef, Visual};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};
use crate::refs::field_text;
use crate::report::{opt_num, page_at_mut, page_index, parts, report_ref, visual_index};

pub(crate) const SCALES: &[&str] = &["auto", "one", "two"];
pub(crate) const FIGURES: &[&str] = &["auto", "shown", "hidden"];

const MATRIX: &str = "pivotTable";
/// Most cells read to choose the scale and the sizes.
const MAX_CELLS: usize = 200_000;
/// The least contrast of a figure with its cell (WCAG 2.1, 1.4.3).
const READS: f64 = 4.5;
const DARK_INK: &str = "#111111";
const LIGHT_INK: &str = "#FFFFFF";

/// The default ends: one direction (low, high), two (low, middle, high), on a light and on a dark
/// background.
const LIGHT_ONE: (&str, &str) = ("#D3E4F5", "#3585D4");
const DARK_ONE: (&str, &str) = ("#3585D4", "#E3F0FC");
const LIGHT_TWO: (&str, &str, &str) = ("#E0802B", "#E6E6E6", "#3585D4");
const DARK_TWO: (&str, &str, &str) = ("#B5561C", "#45474D", "#2A72BF");

/// The size of a grid added without one.
const SIZE: (f64, f64) = (640.0, 360.0);

/// What the cells hold, read once.
#[derive(Debug, Default)]
struct Cells {
    rows: usize,
    columns: usize,
    /// The characters of the longest row label, column label and figure.
    row_label: usize,
    column_label: usize,
    figure: usize,
    lowest: Option<f64>,
    highest: Option<f64>,
    truncated: bool,
}

/// How many characters value `v` takes as a label.
fn label_len(v: &Value) -> usize {
    match v {
        Value::String(s) => s.chars().count(),
        // a true or false, or the word for a blank
        Value::Null | Value::Bool(_) => 7,
        other => other.to_string().chars().count(),
    }
}

/// How many characters `x` takes with thousands separators, and `format`'s decimals and signs.
fn figure_len(x: f64, format: Option<&str>) -> usize {
    let percent = format.is_some_and(|f| f.contains('%'));
    let shown = if percent { x * 100.0 } else { x };
    let whole = format!("{:.0}", shown.abs().trunc()).len();
    let decimals = match format.and_then(|f| f.split(';').next()) {
        Some(f) => f.split_once('.').map_or(0, |(_, d)| {
            d.chars().take_while(|c| matches!(c, '0' | '#')).count()
        }),
        None if x.fract() == 0.0 => 0,
        None => 2,
    };
    let sign = usize::from(x < 0.0) + usize::from(percent);
    let currency = usize::from(format.is_some_and(|f| f.contains(['$', '€', '£', '¥'])));
    whole + whole.saturating_sub(1) / 3 + if decimals > 0 { decimals + 1 } else { 0 } + sign + currency * 2
}

/// The cells `v` would show, under its filters and its page's. `Err`: why they cannot be read.
fn read_cells(
    s: &Session,
    page: usize,
    v: &Visual,
    [row, column, value]: [&FieldRef; 3],
    format: Option<&str>,
) -> Result<Cells, String> {
    let report = report_ref(s)?;
    let page = report
        .pages
        .get(page)
        .ok_or("internal: page index out of range")?;
    let groups = [row.clone(), column.clone()];
    let d = crate::preview::grouped_rows(
        s,
        report,
        page,
        v,
        &groups,
        std::slice::from_ref(value),
        MAX_CELLS,
    );
    if d.get("status").and_then(Value::as_str) != Some("ok") {
        return Err(d
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("no data")
            .to_string());
    }
    let mut cells = Cells {
        truncated: d.get("truncated").and_then(Value::as_bool) == Some(true),
        ..Cells::default()
    };
    let (mut rows, mut columns) = (std::collections::HashSet::new(), std::collections::HashSet::new());
    for r in d.get("rows").and_then(Value::as_array).into_iter().flatten() {
        let at = |i: usize| r.get(i).unwrap_or(&Value::Null);
        let Some(x) = at(2).as_f64() else { continue };
        cells.row_label = cells.row_label.max(label_len(at(0)));
        cells.column_label = cells.column_label.max(label_len(at(1)));
        cells.figure = cells.figure.max(figure_len(x, format));
        cells.lowest = Some(cells.lowest.map_or(x, |l| l.min(x)));
        cells.highest = Some(cells.highest.map_or(x, |h| h.max(x)));
        rows.insert(at(0).to_string());
        columns.insert(at(1).to_string());
    }
    (cells.rows, cells.columns) = (rows.len(), columns.len());
    Ok(cells)
}

// ---------------------------------------------------------------------------------------------
// Colours
// ---------------------------------------------------------------------------------------------

/// The channels of `#RRGGBB`.
fn channels(c: &str) -> Option<[f64; 3]> {
    let hex = c.strip_prefix('#').filter(|h| h.len() == 6 && h.is_ascii())?;
    let of = |i: usize| {
        u8::from_str_radix(hex.get(i..i.saturating_add(2))?, 16)
            .ok()
            .map(f64::from)
    };
    Some([of(0)?, of(2)?, of(4)?])
}

/// The ink that reads on every colour of the scale through `stops`, with its least contrast;
/// `None` when neither does.
fn ink(stops: &[String]) -> Option<(&'static str, f64)> {
    /// Colours looked at between two stops.
    const STEPS: u32 = 32;
    let mut seen: Vec<String> = stops.to_vec();
    for pair in stops.windows(2) {
        let [a, b] = pair else { continue };
        let (a, b) = (channels(a)?, channels(b)?);
        for i in 1..STEPS {
            let t = f64::from(i) / f64::from(STEPS);
            let [r, g, b] = [0, 1, 2].map(|k: usize| {
                let (x, y) = (a.get(k).copied().unwrap_or(0.0), b.get(k).copied().unwrap_or(0.0));
                (x + (y - x) * t).round() as u8
            });
            seen.push(format!("#{r:02X}{g:02X}{b:02X}"));
        }
    }
    [DARK_INK, LIGHT_INK]
        .into_iter()
        .map(|ink| {
            let least = seen
                .iter()
                .map(|c| contrast(ink, c))
                .fold(f64::INFINITY, f64::min);
            (ink, least)
        })
        .filter(|(_, least)| *least >= READS)
        .max_by(|a, b| a.1.total_cmp(&b.1))
}

/// A colour parameter as `#RRGGBB`.
fn colour(p: &Value, name: &str) -> Result<Option<String>, String> {
    let Some(c) = opt_str(p, name)? else {
        return Ok(None);
    };
    let c = c.trim();
    if channels(c).is_none() {
        return Err(format!("`{name}` must be a colour like \"#3585D4\", not `{c}`"));
    }
    Ok(Some(c.to_ascii_uppercase()))
}

/// Whether what lies under visual `v` is dark: its own background, else its page's, else the
/// theme's.
fn on_dark(s: &Session, page: usize, v: &Visual) -> bool {
    let Ok(r) = report_ref(s) else { return false };
    let theme = crate::theme::resolve(r);
    let format = crate::theme::visual_format(v, theme.as_ref());
    let own = format
        .get("background")
        .filter(|b| b.get("show").and_then(Value::as_bool) != Some(false))
        .filter(|b| {
            b.get("transparency")
                .and_then(Value::as_f64)
                .is_none_or(|t| t < 50.0)
        })
        .and_then(|b| b.get("color"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let under = own
        .or_else(|| {
            let p = r.pages.get(page)?;
            let c = crate::theme::page_background(p, theme.as_ref());
            c.as_str().map(str::to_string)
        })
        .or_else(|| theme.map(|t| t.background))
        .unwrap_or_else(|| LIGHT_INK.to_string());
    contrast(&under, LIGHT_INK) > contrast(&under, "#000000")
}

/// The scale chosen: its stops from the lowest to the highest, the value of the middle one, and why.
struct Scale {
    stops: Vec<String>,
    middle: f64,
    two: bool,
    why: String,
}

impl Scale {
    fn of(p: &Value, cells: Option<&Cells>, dark: bool) -> Result<Scale, String> {
        let asked = choice(p, "scale", SCALES)?;
        let (low, mid, high) = (colour(p, "low")?, colour(p, "middle")?, colour(p, "high")?);
        let at = opt_num(p, "middle_value")?;
        let middle = at.unwrap_or(0.0);
        let ends = cells.and_then(|c| c.lowest.zip(c.highest));
        let (two, why) = match (asked, ends) {
            ("one", _) => (false, "asked".to_string()),
            ("two", _) => (true, "asked".to_string()),
            _ if at.is_some() || mid.is_some() => (true, "a middle was given".to_string()),
            (_, Some((lo, hi))) if lo < 0.0 && hi > 0.0 => (
                true,
                format!("the cells have both signs, from {lo} to {hi}: one colour below 0, another above"),
            ),
            (_, Some(_)) => (false, "the cells have one sign".to_string()),
            (_, None) => (false, "the values could not be read".to_string()),
        };
        if !two && (at.is_some() || mid.is_some()) {
            return Err("`middle` and `middle_value` need `scale` two".into());
        }
        let or = |c: Option<String>, d: &str| c.unwrap_or_else(|| d.to_string());
        let stops = if two {
            let (l, m, h) = if dark { DARK_TWO } else { LIGHT_TWO };
            vec![or(low, l), or(mid, m), or(high, h)]
        } else {
            let (l, h) = if dark { DARK_ONE } else { LIGHT_ONE };
            vec![or(low, l), or(high, h)]
        };
        Ok(Scale {
            stops,
            middle,
            two,
            why,
        })
    }

    /// The conditional format's rule for `field` (`visual.conditional`).
    fn rule(&self, field: &str) -> Value {
        let mut g = Map::new();
        g.insert("field".into(), json!(field));
        g.insert("min".into(), json!(self.stops.first()));
        if self.two {
            g.insert(
                "mid".into(),
                json!({"color": self.stops.get(1), "value": self.middle}),
            );
        }
        g.insert("max".into(), json!(self.stops.last()));
        g.insert("empty".into(), json!("none"));
        json!({ "gradient": g })
    }
}

/// `p[name]` among `among`, whose first is the default.
fn choice<'a>(p: &'a Value, name: &str, among: &[&'a str]) -> Result<&'a str, String> {
    let default = among.first().copied().unwrap_or_default();
    let Some(x) = opt_str(p, name)? else {
        return Ok(default);
    };
    among
        .iter()
        .copied()
        .find(|a| a.eq_ignore_ascii_case(x))
        .ok_or_else(|| format!("`{name}` must be one of {}, not `{x}`", among.join(", ")))
}

// ---------------------------------------------------------------------------------------------
// Sizes
// ---------------------------------------------------------------------------------------------

/// The sizes of the grid: its font (points), its row padding, and its widths (pixels).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sizes {
    font: f64,
    padding: f64,
    row_labels: f64,
    cell: f64,
    /// The figures fit in the cells.
    figures: bool,
    /// The column labels are whole.
    labels: bool,
    /// Every row, every column shows without scrolling.
    all_rows: bool,
    all_columns: bool,
}

/// The filter and sort buttons over a matrix in the Fluent 2 look, and the gap under them.
const BUTTONS: f64 = 56.0;
/// A vertical scroll bar.
const SCROLL: f64 = 19.0;

/// The width and height the grid itself has in visual `v`: inside its padding, under its title or
/// its buttons, as the renderer places it.
fn room(s: &Session, v: &Visual, titled: bool) -> (f64, f64) {
    let theme = report_ref(s).ok().and_then(crate::theme::resolve);
    let f = crate::theme::visual_format(v, theme.as_ref());
    let title = f.get("title");
    let titled = titled
        || title
            .and_then(|t| t.get("show"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
    let side = |k: &str, or: f64| match f.get("padding").filter(|p| p.is_object()) {
        Some(p) => p.get(k).and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 200.0),
        None => or,
    };
    let over = if theme.is_some_and(|t| t.fluent2) {
        BUTTONS
    } else if titled {
        let points = title
            .and_then(|t| t.get("font_size"))
            .and_then(Value::as_f64)
            .unwrap_or(14.0);
        points.clamp(6.0, 60.0) * 4.0 / 3.0 * 1.42 + 8.0
    } else {
        0.0
    };
    let top = side("top", if titled { 0.0 } else { 5.0 }) + over;
    let width = v.position.width - side("left", 5.0) - side("right", 5.0);
    // a pixel or two more for the rule over the totals
    let height = v.position.height - top - side("bottom", 5.0) - 2.0;
    (width.max(1.0), height.max(1.0))
}
/// Font sizes tried, the largest first.
const FONTS: [f64; 3] = [10.0, 9.0, 8.0];
/// The widest a column is made for its label alone.
const LABEL_CAP: f64 = 40.0;
/// The largest row padding a matrix is drawn with.
const MAX_PADDING: f64 = 40.0;

/// The sizes that share a room of `width` by `height` between the cells of `c`. `figures`: must
/// they be read (`None`: only if they fit).
fn sizes(c: &Cells, (w, h): (f64, f64), names: usize, figures: Option<bool>) -> Sizes {
    let (n_rows, n_cols) = (c.rows.max(1) as f64, c.columns.max(1) as f64);
    let at = |font: f64, figures: bool| {
        let px = font * 4.0 / 3.0;
        let line = (px * 1.36).round();
        // a text's width and the padding of its cell
        let text = |chars: usize| (chars as f64 * px * 0.6 + px * 0.9 + 3.0).ceil();
        // the rows, and the one of the column labels
        let row = h / (n_rows + 1.0);
        let padding = ((row - line - 1.0).floor() / 2.0).min(MAX_PADDING);
        let all_rows = padding >= 0.0;
        let w = if all_rows { w } else { (w - SCROLL).max(1.0) };
        let row_labels = text(c.row_label.max(names)).min((w * 0.35).floor()).max(20.0);
        let share = ((w - row_labels) / n_cols).floor();
        let label = text(c.column_label);
        let least = label.min(LABEL_CAP);
        // digits are narrower than letters
        let digits = (c.figure as f64 * px * 0.55 + px * 0.9 + 1.0).ceil();
        let least = if figures { least.max(digits) } else { least };
        Sizes {
            font,
            padding: padding.max(0.0),
            row_labels,
            cell: share.max(least),
            figures,
            labels: share.max(least) >= label,
            all_rows,
            all_columns: share >= least,
        }
    };
    let whole = |x: &Sizes| x.all_rows && x.all_columns;
    // the first font that shows everything, the labels whole if one does, else the smallest
    let best = |figures: bool| {
        let tried = FONTS.map(|f| at(f, figures));
        tried
            .into_iter()
            .find(|x| whole(x) && x.labels)
            .or_else(|| tried.into_iter().find(whole))
            .unwrap_or_else(|| at(8.0, figures))
    };
    match figures {
        Some(f) => best(f),
        None => Some(best(true)).filter(whole).unwrap_or_else(|| {
            let (with, without) = (best(true), best(false));
            // rows that scroll anyway leave the figures, where the columns hold them
            if with.all_columns { with } else { without }
        }),
    }
}

// ---------------------------------------------------------------------------------------------
// The command
// ---------------------------------------------------------------------------------------------

/// The two columns and the value of visual `v`, when it has just those: what lies along the rows
/// (or the first column), what lies across, and the value.
fn three_of(v: &Visual) -> Result<[FieldRef; 3], String> {
    let refused = || {
        let bound: Vec<String> = v.fields.iter().map(|b| field_text(&b.field)).collect();
        format!(
            "`{}` is not a visual of two columns and one value (its fields: {}): give rows, columns and measure",
            v.name,
            if bound.is_empty() {
                "none".to_string()
            } else {
                bound.join(", ")
            }
        )
    };
    let mut groups: Vec<&FieldBinding> = Vec::new();
    let mut values: Vec<&FieldBinding> = Vec::new();
    for b in &v.fields {
        match &b.field {
            FieldRef::Column { .. } => groups.push(b),
            FieldRef::Measure { .. } | FieldRef::Aggregation { .. } => values.push(b),
            FieldRef::Other { .. } => return Err(refused()),
        }
    }
    let (&[a, b], &[value]) = (groups.as_slice(), values.as_slice()) else {
        return Err(refused());
    };
    // a matrix keeps what it has across
    let across = |x: &FieldBinding| x.role.eq_ignore_ascii_case("Columns");
    let (row, column) = if across(a) && !across(b) { (b, a) } else { (a, b) };
    Ok([row.field.clone(), column.field.clone(), value.field.clone()])
}

/// The measure's (or its column's) format string.
fn format_of(m: Option<&SemanticModel>, f: &FieldRef) -> Option<String> {
    let t = |name: &str| m?.table(name);
    match f {
        FieldRef::Measure { table, measure } => t(table)?
            .measures
            .iter()
            .find(|x| x.name.eq_ignore_ascii_case(measure))?
            .format_string
            .clone(),
        FieldRef::Aggregation {
            table,
            column,
            function,
        } if !function.to_ascii_lowercase().contains("count") => t(table)?
            .columns
            .iter()
            .find(|x| x.name.eq_ignore_ascii_case(column))?
            .format_string
            .clone(),
        _ => None,
    }
}

/// The name field `f` shows above its labels.
fn shown_name(f: &FieldRef) -> &str {
    match f {
        FieldRef::Column { column, .. } | FieldRef::Aggregation { column, .. } => column,
        FieldRef::Measure { measure, .. } => measure,
        FieldRef::Other { .. } => "",
    }
}

/// Field parameter `name` as what it says; a value that is a plain number column is summed.
fn field(s: &Session, p: &Value, name: &str, value: bool) -> Result<Option<FieldRef>, String> {
    let Some(text) = opt_str(p, name)? else {
        return Ok(None);
    };
    let report = report_ref(s)?;
    let measures = crate::report_measures::report_measures(report);
    let mut warnings = Vec::new();
    let f = crate::report::resolve_for_binding(s.model.as_ref(), &measures, text, false, &mut warnings)?;
    match (f, value) {
        (f @ FieldRef::Column { .. }, false) => Ok(Some(f)),
        (FieldRef::Column { table, column }, true) => Ok(Some(FieldRef::Aggregation {
            table,
            column,
            function: "Sum".into(),
        })),
        (f @ (FieldRef::Measure { .. } | FieldRef::Aggregation { .. }), true) => Ok(Some(f)),
        (_, false) => Err(format!(
            "`{name}` must be a column, like Calendar[Day], not `{text}`"
        )),
        (_, true) => Err(format!(
            "`{name}` must be a measure or an aggregated column, like [Sales] or Sum(Sales[Amount]), not `{text}`"
        )),
    }
}

/// `visual.heat_grid {page, visual? | rows, columns, measure, …}`; see the module docs.
pub(crate) fn visual_heat_grid(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "page",
            "visual",
            "rows",
            "columns",
            "measure",
            "x",
            "y",
            "width",
            "height",
            "title",
            "scale",
            "low",
            "middle",
            "high",
            "middle_value",
            "figures",
            "totals",
            "order",
            "week_start",
        ],
    )?;
    let page_key = str_param(p, "page")?.to_string();
    let given = [
        field(s, p, "rows", false)?,
        field(s, p, "columns", false)?,
        field(s, p, "measure", true)?,
    ];
    let totals = opt_bool(p, "totals")?.unwrap_or(false);
    let asked = choice(p, "figures", FIGURES)?;
    let order = choice(p, "order", crate::calendar_order::ORDERS)?;
    let week_start = match choice(p, "week_start", crate::calendar_order::WEEK_STARTS)? {
        "sunday" => Some(0),
        "monday" => Some(1),
        "saturday" => Some(6),
        _ => None,
    };
    // refused before anything is touched
    Scale::of(p, None, false)?;

    let page = page_index(report_ref(s)?, &page_key)?;
    let mut v = match opt_str(p, "visual")? {
        Some(name) => existing(s, page, name, given)?,
        None => added(s, p, &page_key, given)?,
    };
    let [row, column, value] = three_of(&v)?;
    if crate::refs::same_field(&row, &column) {
        return Err(format!(
            "rows and columns are the same column, {}",
            field_text(&row)
        ));
    }

    let format = format_of(s.model.as_ref(), &value);
    let read = read_cells(s, page, &v, [&row, &column, &value], format.as_deref());
    let scale = Scale::of(p, read.as_ref().ok(), on_dark(s, page, &v))?;
    let reads = ink(&scale.stops);
    let mut notes: Vec<String> = Vec::new();
    let figures = match (asked, reads) {
        ("hidden", _) => Some(false),
        ("shown", None) => {
            return Err(format!(
                "no ink reads at {READS}:1 on every colour from {}: take ends that are both light or both dark, \
                 or figures hidden",
                scale.stops.join(" to ")
            ));
        }
        ("shown", Some(_)) => Some(true),
        (_, None) => {
            notes.push(format!(
                "the figures are hidden: no ink reads at {READS}:1 on every colour of the scale"
            ));
            Some(false)
        }
        (_, Some(_)) => None,
    };
    let unread = Cells {
        rows: 10,
        columns: 10,
        row_label: 10,
        column_label: 4,
        figure: 6,
        ..Cells::default()
    };
    let cells = match &read {
        Ok(c) => c,
        Err(why) => {
            notes.push(format!(
                "the values could not be read ({why}): the colours and the sizes do not depend on them"
            ));
            &unread
        }
    };
    if cells.truncated {
        notes.push(format!("the scale was chosen on the first {MAX_CELLS} cells"));
    }
    let shown = with_totals(cells, totals);
    let names = shown_name(&row).chars().count();
    let title = opt_str(p, "title")?;
    let place = room(s, &v, title.is_some());
    let z = sizes(&shown, place, names, figures);
    if figures.is_none() && !z.figures {
        notes.push(
            "the figures are hidden: the cells are too narrow for them (figures: shown writes them)".into(),
        );
    }
    if !z.all_columns {
        let need = z.row_labels + z.cell * shown.columns as f64 + (v.position.width - place.0) + SCROLL;
        notes.push(format!(
            "the columns scroll sideways: a width of {need:.0} shows them all"
        ));
    }

    // nothing refuses the grid from here on: the model takes the order it is told of, then the
    // visual its columns, under the names they had
    let mut model_changes: Vec<Value> = Vec::new();
    let mut shown_fields = [row.clone(), column.clone()];
    if order == "auto" {
        for (f, binding) in shown_fields.iter_mut().zip(&mut v.fields) {
            match crate::calendar_order::ensure(s, f, week_start) {
                Ok(Some(o)) => {
                    model_changes.extend(o.change);
                    if let Some(copy) = o.shown {
                        binding
                            .display_name
                            .get_or_insert_with(|| shown_name(f).to_string());
                        binding.field = copy.clone();
                        *f = copy;
                    }
                }
                Ok(None) => {}
                Err(why) => notes.push(format!("{} keeps the order of its texts: {why}", field_text(f))),
            }
        }
    }
    let [row, column] = shown_fields;
    let props = props(
        &[&row, &column, &value],
        &scale,
        reads.map(|r| r.0),
        &z,
        totals,
        title,
    );
    crate::visual_props::apply_props(&mut v, &props, s.model.as_ref())?;

    let (_, r) = parts(s)?;
    let p = page_at_mut(r, page)?;
    let out_page = p.name.clone();
    let name = v.name.clone();
    match p.visuals.iter_mut().find(|x| x.name == name) {
        Some(x) => *x = v,
        None => p.visuals.push(v),
    }
    s.report_dirty = true;
    Ok(json!({
        "page": out_page,
        "visual": name,
        "visual_type": MATRIX,
        "rows": field_text(&row),
        "columns": field_text(&column),
        "measure": field_text(&value),
        "scale": if scale.two { "two" } else { "one" },
        "scale_reason": scale.why,
        "colors": scale.stops,
        "middle_value": scale.two.then_some(scale.middle),
        "figures": if z.figures { "shown" } else { "hidden" },
        "contrast": reads.filter(|_| z.figures).map(|r| (r.1 * 100.0).floor() / 100.0),
        "totals": totals,
        "cells": read.as_ref().ok().map(|c| json!({"rows": c.rows, "columns": c.columns,
                                                   "lowest": c.lowest, "highest": c.highest})),
        "sizes": {"font": z.font, "row_padding": z.padding, "row_labels": z.row_labels, "cell": z.cell,
                  "all_rows_in_view": z.all_rows, "all_columns_in_view": z.all_columns},
        "model_changes": model_changes,
        "notes": notes,
    }))
}

/// A copy of visual `name` turned into a matrix of its two columns and value, or of the fields given.
fn existing(
    s: &mut Session,
    page: usize,
    name: &str,
    [row, column, value]: [Option<FieldRef>; 3],
) -> Result<Visual, String> {
    let (_, r) = parts(s)?;
    let pg = page_at_mut(r, page)?;
    let vi = visual_index(pg, name)?;
    let mut v = pg
        .visuals
        .get(vi)
        .cloned()
        .ok_or("internal: visual index out of range")?;
    if v.visual_type.is_none() {
        return Err(format!("`{}` is a visual group; groups have no fields", v.name));
    }
    let [row, column, value] = match [row, column, value] {
        [Some(a), Some(b), Some(c)] => [a, b, c],
        [row, column, value] => {
            let [a, b, c] = three_of(&v)?;
            [row.unwrap_or(a), column.unwrap_or(b), value.unwrap_or(c)]
        }
    };
    let was = v.visual_type.as_deref().unwrap_or_default();
    if !was.eq_ignore_ascii_case(MATRIX) {
        // what the old type's format said does not say it of a matrix; the title, the background
        // and the filters are the container's and stay
        v.visual_extra.remove("objects");
        v.visual_type = Some(MATRIX.into());
    }
    let named = |f: &FieldRef| {
        v.fields
            .iter()
            .find(|b| crate::refs::same_field(&b.field, f))
            .and_then(|b| b.display_name.clone())
    };
    v.fields = bindings([
        (row.clone(), named(&row)),
        (column.clone(), named(&column)),
        (value.clone(), named(&value)),
    ]);
    Ok(v)
}

/// A new matrix of the fields given, at the place asked (else at the first free one).
fn added(s: &mut Session, p: &Value, page_key: &str, given: [Option<FieldRef>; 3]) -> Result<Visual, String> {
    let [Some(row), Some(column), Some(value)] = given else {
        return Err("give rows, columns and measure, or the visual to turn into a heat grid".into());
    };
    let page = page_index(report_ref(s)?, page_key)?;
    let (width, height) = (
        opt_num(p, "width")?.unwrap_or(SIZE.0),
        opt_num(p, "height")?.unwrap_or(SIZE.1),
    );
    let free = report_ref(s)?
        .pages
        .get(page)
        .map_or((0.0, 0.0), |pg| crate::parameters::free_spot(pg, (width, height)));
    // added by visual.add, which checks and places it, then taken back until it is ready
    let made = crate::report::visual_add(
        s,
        &json!({"page": page_key, "visual_type": MATRIX, "x": opt_num(p, "x")?.unwrap_or(free.0),
                "y": opt_num(p, "y")?.unwrap_or(free.1), "width": width, "height": height}),
    )?;
    let name = made.get("visual").and_then(Value::as_str).unwrap_or_default();
    let (_, r) = parts(s)?;
    let pg = page_at_mut(r, page)?;
    let at = visual_index(pg, name)?;
    let mut v = pg.visuals.remove(at);
    v.fields = bindings([(row, None), (column, None), (value, None)]);
    Ok(v)
}

fn bindings(fields: [(FieldRef, Option<String>); 3]) -> Vec<FieldBinding> {
    ["Rows", "Columns", "Values"]
        .into_iter()
        .zip(fields)
        .map(|(role, (field, display_name))| FieldBinding {
            display_name,
            show_as: None,
            role: role.into(),
            field,
        })
        .collect()
}

fn set(object: &str, property: &str, value: Value) -> Value {
    json!({"object": object, "property": property, "value": value})
}

/// The settings that hold the sizes of the rows and of the texts.
fn size_objects(z: &Sizes) -> Vec<Value> {
    vec![
        set("grid", "rowPadding", json!(z.padding)),
        set("values", "fontSize", json!(z.font)),
        set("rowHeaders", "fontSize", json!(z.font)),
        set("columnHeaders", "fontSize", json!(z.font)),
    ]
}

/// The matrix's settings that hold the sizes alone.
fn size_props([row, _, value]: &[FieldRef; 3], z: &Sizes) -> Value {
    json!({
        "format": {"objects": size_objects(z)},
        "series": [
            {"target": field_text(row), "objects": [set("columnWidth", "value", json!(z.row_labels))]},
            {"target": field_text(value), "objects": [set("columnWidth", "value", json!(z.cell))]},
        ],
    })
}

/// Most visuals of one command whose sizes follow.
const MAX_FOLLOWED: usize = 20;

/// The matrices of the report that may be heat grids: their pages, names, widths and heights.
fn candidates(s: &Session) -> Vec<(String, String, f64, f64)> {
    let Some(r) = s.report.as_ref() else {
        return Vec::new();
    };
    let sized = |v: &&Visual| {
        v.visual_type
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case(MATRIX))
            && v.visual_extra
                .get("objects")
                .and_then(|o| o.get("columnWidth"))
                .is_some()
    };
    r.pages
        .iter()
        .flat_map(|p| p.visuals.iter().filter(sized).map(move |v| (p, v)))
        .map(|(p, v)| {
            (
                p.name.clone(),
                v.name.clone(),
                v.position.width,
                v.position.height,
            )
        })
        .collect()
}

/// Runs a command that may change the size of visuals, then gives the heat grids it resized the sizes of their
/// new room: those whose sizes are still the ones [`visual_heat_grid`] gives. In the command's own undo step.
pub(crate) fn following(
    s: &mut Session,
    p: &Value,
    run: fn(&mut Session, &Value) -> Result<Value, String>,
) -> Result<Value, String> {
    let before = candidates(s);
    let out = run(s, p)?;
    if before.is_empty() {
        return Ok(out);
    }
    let after = candidates(s);
    let resized = before.into_iter().filter(|(page, name, w, h)| {
        after
            .iter()
            .any(|a| a.0 == *page && a.1 == *name && (a.2 != *w || a.3 != *h))
    });
    for (page, name, w, h) in resized.take(MAX_FOLLOWED) {
        refit(s, &page, &name, (w, h));
    }
    Ok(out)
}

/// The sizes of the grid `name` in its room, if those it has are the ones it was given when it was `w` by `h`.
fn refit(s: &mut Session, page: &str, name: &str, (w, h): (f64, f64)) -> Option<()> {
    let pi = page_index(report_ref(s).ok()?, page).ok()?;
    let now = report_ref(s)
        .ok()?
        .pages
        .get(pi)?
        .visuals
        .iter()
        .find(|v| v.name == name)?
        .clone();
    let fields = three_of(&now).ok()?;
    let [row, column, value] = &fields;
    let format = format_of(s.model.as_ref(), value);
    let cells = read_cells(s, pi, &now, [row, column, value], format.as_deref()).ok()?;
    let mut was = now.clone();
    (was.position.width, was.position.height) = (w, h);
    let names = was
        .fields
        .iter()
        .find(|b| crate::refs::same_field(&b.field, row))
        .and_then(|b| b.display_name.as_deref())
        .unwrap_or(shown_name(row))
        .chars()
        .count();
    for totals in [false, true] {
        let shown = with_totals(&cells, totals);
        for figures in [None, Some(true), Some(false)] {
            let z = sizes(&shown, room(s, &was, false), names, figures);
            let mut same = now.clone();
            crate::visual_props::apply_props(&mut same, &size_props(&fields, &z), s.model.as_ref()).ok()?;
            if same != now {
                continue;
            }
            // (its figures stay shown, or hidden)
            let z = sizes(&shown, room(s, &now, false), names, Some(z.figures));
            crate::visual_props::apply_props(&mut same, &size_props(&fields, &z), s.model.as_ref()).ok()?;
            let (_, r) = parts(s).ok()?;
            let visuals = &mut page_at_mut(r, pi).ok()?.visuals;
            *visuals.iter_mut().find(|v| v.name == name)? = same;
            s.report_dirty = true;
            return Some(());
        }
    }
    None
}

/// `cells` with the totals, which take a row and a column.
fn with_totals(cells: &Cells, totals: bool) -> Cells {
    Cells {
        rows: cells.rows.saturating_add(usize::from(totals)),
        columns: cells.columns.saturating_add(usize::from(totals)),
        // (the word at the head of the totals)
        row_label: cells.row_label.max(if totals { 6 } else { 0 }),
        ..*cells
    }
}

/// The matrix's settings, as `visual.format` and `report.apply` take them.
fn props(
    [row, _, value]: &[&FieldRef; 3],
    scale: &Scale,
    ink: Option<&str>,
    z: &Sizes,
    totals: bool,
    title: Option<&str>,
) -> Value {
    let (row, value) = (field_text(row), field_text(value));
    let fill = scale.rule(&value);
    let cf = |target: &str, rule: Value| json!({"target": target, "series": value, "apply_to": "values", "rule": rule});
    // one ink from end to end, or the cell's own colour
    let text = match ink.filter(|_| z.figures) {
        Some(ink) => json!({"gradient": {"field": value, "min": ink, "max": ink, "empty": "none"}}),
        None => fill.clone(),
    };
    let mut objects = vec![
        set("subTotals", "rowSubtotals", json!(totals)),
        set("subTotals", "columnSubtotals", json!(totals)),
        set("columnHeaders", "alignment", json!("Center")),
    ];
    objects.extend(size_objects(z));
    let mut out = json!({
        "sort": null,
        "format": {"objects": objects},
        "series": [
            {"target": row, "objects": [set("columnWidth", "value", json!(z.row_labels))]},
            {"target": value, "objects": [
                set("columnWidth", "value", json!(z.cell)),
                set("columnFormatting", "alignment", json!("Center")),
            ]},
        ],
        "conditional": [cf("background", fill), cf("font_color", text)],
    });
    if let (Some(t), Some(o)) = (title, out.as_object_mut()) {
        o.insert("title".into(), json!(t));
    }
    out
}

#[cfg(test)]
#[path = "heat_grid_tests.rs"]
mod tests;
