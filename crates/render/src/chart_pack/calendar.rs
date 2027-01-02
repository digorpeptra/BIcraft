//! BIcraft Calendar Heatmap (docs/formats/chart-pack.md "Calendar heatmap"): one cell per day
//! of each year of the data (or of its months only), weeks as columns and weekdays (Monday or
//! Sunday first) as rows, coloured from the low to the high colour by the day's value; months and
//! weekdays labelled in English or French. The Rust twin of `crates/engine/src/chart_pack/calendar.ts`.

use std::collections::{BTreeSet, HashMap};

use serde_json::{Value, json};

use super::{
    MS_PER_DAY, Out, PAD, cell_num, est, fit, highlighted, hl_num, lang_of, legend_place, legend_title,
    lerp_color, look_of, opt_bool, opt_color, opt_num, options_of, rows_of, text, title_before,
};
use crate::inks::Ink;
use crate::legends::Key;
use crate::look::{LEGACY_PALETTE, Look, mix, text_w};
use crate::side_legend;
use crate::spec::{
    Prim, TextOpts, civil_from_days, days_from_civil, dressed, fmt_auto, local_num, parse_iso, r2, text_opts,
};
use crate::visual_words;
use crate::zones::Pass;

#[path = "calendar_stripes.rs"]
mod stripes;

pub use crate::cuts::MAX_ROWS;
/// Most years drawn (the latest ones).
pub const MAX_YEARS: i64 = 4;
/// A week's width when a visual has no room for every week with a value.
const LEGIBLE: f64 = 6.0;
/// The least height of a visual whose scale has a row of its own.
const SCALED: f64 = 96.0;

/// The months' short names, and Monday's, Wednesday's and Friday's.
fn names_in(lang: &str) -> (&'static [&'static str; 12], [&'static str; 3]) {
    let d = &visual_words::culture_of(lang).days_abbr;
    (visual_words::month_names(lang), [d[1], d[3], d[5]])
}

/// Monday 0 … Sunday 6 of a day number (1970-01-01 was a Thursday).
pub fn weekday(z: i64) -> i64 {
    (z + 3).rem_euclid(7)
}

/// The first day of year `y` whose first month is `fm` (1: the calendar year; else the fiscal
/// year named after the calendar year it ends in, `fm` of the year before to `fm − 1` of `y`).
pub fn year_start(y: i64, fm: i64) -> i64 {
    if fm > 1 {
        days_from_civil(y - 1, fm, 1)
    } else {
        days_from_civil(y, 1, 1)
    }
}

/// The year (as [`year_start`] names it) day `z` falls in.
pub fn year_of(z: i64, fm: i64) -> i64 {
    let (y, m, _) = civil_from_days(z);
    if fm > 1 && m >= fm { y + 1 } else { y }
}

/// The year's twelve months in order: their first and last days and their index (0: January).
fn months_of(y: i64, fm: i64) -> Vec<(i64, i64, usize)> {
    (0..12)
        .map(|i| {
            let mm = fm + i;
            let (cy, mo) = if fm > 1 {
                if mm > 12 { (y, mm - 12) } else { (y - 1, mm) }
            } else {
                (y, mm)
            };
            let m1 = if mo == 12 {
                days_from_civil(cy, 12, 31)
            } else {
                days_from_civil(cy, mo + 1, 1) - 1
            };
            (
                days_from_civil(cy, mo, 1),
                m1,
                usize::try_from(mo - 1).unwrap_or(0),
            )
        })
        .collect()
}

/// A year's heading: the year, or `FY2026` (`Ex. 2026`) for a fiscal year.
fn year_label(y: i64, fm: i64, lang: &str) -> String {
    if fm > 1 {
        visual_words::fill(lang, "FY{0}", &[&y.to_string()])
    } else {
        y.to_string()
    }
}

/// The rows of each day.
pub(super) fn rows_by_day(rows: &[&[Value]]) -> HashMap<i64, Vec<usize>> {
    let mut out: HashMap<i64, Vec<usize>> = HashMap::new();
    for (i, r) in rows.iter().enumerate() {
        if let Some(z) = day_of(r.first()) {
            out.entry(z).or_default().push(i);
        }
    }
    out
}

fn day_of(v: Option<&Value>) -> Option<i64> {
    let ms = match v {
        Some(Value::String(s)) => parse_iso(s),
        Some(Value::Number(n)) => n.as_f64().filter(|x| x.is_finite()),
        _ => None,
    }?;
    (ms.abs() <= 8.64e15).then(|| (ms / MS_PER_DAY).floor() as i64)
}

/// A row of weeks: its year, its first and last day, and whether it is headed by the year.
struct Block {
    year: i64,
    days: (i64, i64),
    headed: bool,
}

/// The most rows a year alone is drawn in, each of whole months.
const MOST_PARTS: usize = 4;
/// How much larger a day must get for a year to go on several rows.
const LARGER: f64 = 1.5;

/// Year `y` whole in `n` rows of whole months.
fn parts_of(y: i64, fiscal: i64, n: usize) -> Vec<Block> {
    let months: Vec<(i64, i64, usize)> = months_of(y, fiscal).into_iter().collect();
    let each = months.len().div_ceil(n.max(1)).max(1);
    let ends = |m: &[(i64, i64, usize)]| Some((m.first()?.0, m.last()?.1));
    let rows = months.chunks(each).filter_map(ends).enumerate();
    rows.map(|(i, days)| Block {
        year: y,
        days,
        headed: i == 0,
    })
    .collect()
}

/// The most weeks one of `blocks` spans.
fn most_weeks(blocks: &[Block], row: &dyn Fn(i64) -> i64) -> i64 {
    let weeks = |b: &Block| (b.days.1 - (b.days.0 - row(b.days.0))).div_euclid(7) + 1;
    blocks.iter().map(weeks).max().unwrap_or(1)
}

/// A day's width and height in the modern drawing: `weeks` weeks and `rows` rows of them, each
/// headed by `hdr` pixels, in `aw`×`ah`.
fn modern_cell(aw: f64, ah: f64, weeks: i64, rows: f64, hdr: f64) -> (f64, f64) {
    let cw = (aw / weeks as f64).min(48.0);
    let ch = ((ah / rows - hdr) / 7.0).min(48.0);
    let cw = cw.min(ch * 2.0);
    (cw, ch.min(cw * 1.6))
}

/// Between two rows of weeks in the modern drawing.
const YEAR_GAP: f64 = 12.0;

/// A day's side in the minimal drawing, as [`modern_cell`].
fn minimal_cell(aw: f64, ah: f64, weeks: i64, rows: f64) -> f64 {
    24f64.min(aw / weeks as f64).min((ah / rows - 22.0) / 7.0)
}

/// What the modern drawing of the days needs.
struct Grid<'a> {
    input: &'a Value,
    /// The rows of weeks, one over the other: a year each, or the parts of one year.
    blocks: &'a [Block],
    weeks: i64,
    sunday_first: bool,
    /// The first month of the year (1: calendar years).
    fiscal: i64,
    /// The room left of the days (0: the years head their row).
    gutter: f64,
    show_legend: bool,
    /// The legend's place: above the days (`Top`), under them, or at a side, and its title.
    place: &'static str,
    title: &'a str,
    vmin: f64,
    vmax: f64,
    low: &'a str,
    high: &'a str,
    empty: &'a str,
    /// The line between months (Modern and Bold).
    edge: &'a str,
    lang: &'static str,
    /// The highlighted part of each day (`None`: nothing is highlighted).
    parts: Option<&'a HashMap<i64, f64>>,
    /// The days' values (`None`: not written).
    values: Option<&'a Values>,
    /// The text cards' settings (`{part: {key: value}}`): `x` the month and weekday names,
    /// `legend` its values.
    text: &'a Value,
}

/// How the days' values are written: their text, the largest magnitude and the language.
struct Values {
    t: TextOpts,
    most: f64,
    lang: &'static str,
    /// The measure's format string, and what it says of a number.
    format: String,
    unit: crate::fmt::FormatUnit,
    /// The days one row gives, written with its value's own dynamic format.
    own: HashMap<i64, String>,
}

/// Day `z`'s value `v` in the middle of a day's cell coloured `c`, in an ink read on it, where it fits.
fn day_value(
    out: &mut Out,
    lk: &Look,
    (x, y, w, h): (f64, f64, f64, f64),
    c: &str,
    (z, v): (i64, f64),
    s: &Values,
) {
    let size = s.t.set.size;
    let plain = s.own.get(&z).cloned().unwrap_or_else(|| {
        crate::bvis::number_text(v, &s.format, s.lang).unwrap_or_else(|| local_num(&fmt_auto(v), s.lang))
    });
    let label = s.unit.label(&s.t, v, s.most, s.lang, plain);
    if est(&label, size) + 2.0 <= w && size + 1.0 <= h {
        let ink = lk.on(c, c);
        out.prims.push(dressed(
            text(x + w / 2.0, y + h / 2.0, label, size, &ink, "middle"),
            &s.t,
        ));
    }
}

/// Day `z`'s cell (`b`: its box), coloured `c` (`scale`: its value from 0 to 1 between the
/// lowest and the highest), for its first row `row` and value `v`. When the
/// visual is highlighted (`parts`), the full cell is dimmed and the day's highlighted part fills
/// it from its foot in proportion (docs/formats/bicraft-visuals.md "Highlights").
#[allow(clippy::too_many_arguments)]
fn day_cell(
    out: &mut Out,
    lk: &Look,
    (x, y, w, h): (f64, f64, f64, f64),
    (c, scale): (&str, f64),
    corner: f64,
    (z, row, v): (i64, usize, f64),
    parts: Option<&HashMap<i64, f64>>,
    values: Option<&Values>,
) {
    out.hit(row as i64, json!({"day": z, "value": v}));
    let cell = |y: f64, h: f64| {
        lk.tile(x, y, w, h, c, corner, false)
            .marked(crate::identity::Mark::Flow)
    };
    let tile = cell(y, h);
    let Some(parts) = parts else {
        out.prims.push(tile.inked(Ink::Size(scale)));
        if let Some(s) = values {
            day_value(out, lk, (x, y, w, h), c, (z, v), s);
        }
        return;
    };
    out.prims.push(crate::look::dim(tile).inked(Ink::Empty));
    if let Some(p) = crate::look::part(v, parts.get(&z).copied()) {
        let ph = h * p / v;
        out.hit(row as i64, json!({"day": z, "value": v}));
        out.prims.push(cell(y + h - ph, ph));
    }
}

/// A polyline (a month's separator).
fn path_p(points: &[(f64, f64)], stroke: &str, width: f64) -> Prim {
    Prim::Path {
        points: points.iter().map(|(x, y)| (r2(*x), r2(*y))).collect(),
        stroke: stroke.to_string(),
        width: r2(width),
        ink: Ink::Plain,
    }
}

/// Modern and Bold: the year's weeks fill the visual's width and its weekdays its height (cells
/// at most 48 px and no more than twice as wide as tall or 1.6 times as tall as wide), centred;
/// each year headed by its number and its months, the months parted by a line along their first
/// days, three weekdays named, and a legend of five steps under the grid (`calendar.ts`
/// `modern`).
#[allow(clippy::too_many_arguments)]
fn modern(
    out: &mut Out,
    lk: &Look,
    g: &Grid<'_>,
    days: &HashMap<i64, (f64, usize)>,
    row: &dyn Fn(i64) -> i64,
    w: f64,
    h: f64,
) {
    let years = g.blocks.len() as f64;
    let tick = lk.tick;
    let tx = text_opts(g.text, "x", tick, &lk.text);
    let tg = text_opts(g.text, "legend", tick, &lk.text);
    let show_x = tx.shown(true);
    let (months, wds) = names_in(g.lang);
    let gutter = g.gutter;
    let hdr = tick + 10.0;
    let year_gap = YEAR_GAP;
    // the scale at the left or right takes its column from the days
    let full = w;
    let scale = Scale::new(g.title, (g.vmin, g.vmax), (g.low, g.high), g.input, g.lang);
    let side = if g.show_legend {
        scale.width(lk, g.place, &tg, 15.0, (w, h))
    } else {
        0.0
    };
    let w = w - side;
    let rowed = g.show_legend && side == 0.0 && h >= SCALED;
    let legend_top = g.place != "Bottom";
    let legend_h = if rowed { lk.since(36.0, 30.0) } else { 0.0 };
    let aw = w - 2.0 * PAD - gutter;
    let ah = h - 2.0 * PAD - legend_h - (years - 1.0) * year_gap;
    let (cw, ch) = modern_cell(aw, ah, g.weeks, years, hdr);
    if !(cw >= 3.0 && ch >= 3.0) {
        return;
    }
    let m = cw.min(ch);
    let gap = if m >= 12.0 {
        3.0
    } else if m >= 6.0 {
        2.0
    } else {
        1.0
    };
    let corner = ((m - gap) * 0.3).min(lk.since(2.0, 6.0));
    let gw = g.weeks as f64 * cw;
    let block_h = hdr + 7.0 * ch;
    let total = years * block_h + (years - 1.0) * year_gap;
    let x0 = PAD + gutter + ((aw - gw) / 2.0).max(0.0);
    // the legend's row is under the days, or above them
    let head = PAD + ((h - 2.0 * PAD - legend_h - total) / 2.0).max(0.0);
    let y0 = head + if legend_top { legend_h } else { 0.0 };
    lk.push_card(&mut out.prims, full, h);
    if side > 0.0 {
        scale.aside(out, lk, g.place, side, &tg, (12.0, 3.0), (full, h));
    }
    for (i, b) in g.blocks.iter().enumerate() {
        let (y, (z0, z1)) = (b.year, b.days);
        let top = y0 + i as f64 * (block_h + year_gap);
        let ty = top + hdr;
        let start = z0 - row(z0);
        let head = year_label(y, g.fiscal, g.lang);
        // without room at the left the year heads its row, over the first months
        let mut end = if gutter > 0.0 || !b.headed {
            f64::NEG_INFINITY
        } else {
            x0 + est(&head, lk.name) + 6.0
        };
        let (hx, anchor) = if gutter > 0.0 {
            (x0 - 8.0, "end")
        } else {
            (x0, "start")
        };
        if b.headed {
            let p = text_w(hx, top + hdr / 2.0, head, lk.name, &lk.label, anchor, 0.0, 600);
            out.prims.push(p);
        }
        for (m0, m1, mi) in months_of(y, g.fiscal) {
            let label = months.get(mi).copied().unwrap_or_default();
            if m1 < z0 || m0 > z1 {
                continue;
            }
            let col = (m0.max(z0) - start).div_euclid(7) as f64;
            let (mx, wide) = (x0 + col * cw, est(label, tx.set.size));
            if show_x && mx >= end && mx + wide <= full - 2.0 {
                end = mx + wide + 4.0;
                out.prims.push(dressed(
                    text(
                        mx,
                        top + hdr / 2.0,
                        label.to_string(),
                        tx.set.size,
                        &lk.text,
                        "start",
                    ),
                    &tx,
                ));
            }
            if m0 > z0 && m >= 8.0 {
                // the line between the month before and this one, along the gaps (cells of 8 px or more)
                let r = row(m0) as f64;
                let xb = x0 + col * cw - gap / 2.0;
                let yb = ty + 7.0 * ch - gap / 2.0;
                let pts: Vec<(f64, f64)> = if r == 0.0 {
                    vec![(xb, ty - gap / 2.0), (xb, yb)]
                } else {
                    let yr = ty + r * ch - gap / 2.0;
                    vec![(xb + cw, ty - gap / 2.0), (xb + cw, yr), (xb, yr), (xb, yb)]
                };
                out.prims
                    .push(path_p(&pts, g.edge, if lk.staged() { 3.0 } else { 1.5 }));
            }
        }
        if ch >= 9.0 && show_x && gutter > 0.0 {
            for (k, label) in wds.iter().enumerate() {
                let r = 2.0 * k as f64 + if g.sunday_first { 1.0 } else { 0.0 };
                out.prims.push(dressed(
                    text(
                        x0 - 8.0,
                        ty + r * ch + (ch - gap) / 2.0,
                        label.to_string(),
                        tx.set.size - 1.0,
                        &lk.text,
                        "end",
                    ),
                    &tx,
                ));
            }
        }
        for z in z0..=z1 {
            let x = x0 + (z - start).div_euclid(7) as f64 * cw;
            let yy = ty + row(z) as f64 * ch;
            match days.get(&z) {
                Some(&(v, r)) => {
                    let t = if g.vmax > g.vmin {
                        (v - g.vmin) / (g.vmax - g.vmin)
                    } else {
                        1.0
                    };
                    let c = shade(lk, g.low, g.high, t);
                    day_cell(
                        out,
                        lk,
                        (x, yy, cw - gap, ch - gap),
                        (&c, t),
                        corner,
                        (z, r, v),
                        g.parts,
                        g.values,
                    );
                }
                None => out
                    .prims
                    .push(lk.tile(x, yy, cw - gap, ch - gap, g.empty, corner, false)),
            }
        }
    }
    if rowed {
        // the lowest value, five steps and the highest, right-aligned under the grid
        let s = 12.0;
        let size = tg.set.size;
        let wide = est(&scale.lo, size) + est(&scale.hi, size) + 84.0;
        let scale = scale.in_row(size, wide, w - 2.0 * PAD);
        let more = scale.before(f64::INFINITY, size);
        let (min_text, max_text) = (scale.lo.clone(), scale.hi.clone());
        let ly = if legend_top { head } else { y0 + total } + (legend_h - s) / 2.0;
        let wide = wide + more;
        let right = (x0 + gw - gap).max(lk.since(PAD + wide, 0.0)).min(w - PAD);
        let xs = right - est(&max_text, tg.set.size) - 6.0 - 5.0 * (s + 3.0) + 3.0 - more;
        let from = xs - 6.0 - est(&min_text, tg.set.size);
        let start = out.prims.len();
        if from >= PAD {
            let head = title_before(&mut out.prims, lk, g.title, PAD, ly + s / 2.0, from - 14.0, &tg);
            if !scale.flat {
                out.prims.push(dressed(
                    text(xs - 6.0, ly + s / 2.0, min_text, tg.set.size, &lk.text, "end"),
                    &tg,
                ));
            }
            let mut steps = Vec::new();
            for k in if scale.flat { 4 } else { 0 }..5 {
                let kf = f64::from(k);
                let c = shade(lk, g.low, g.high, kf / 4.0);
                let x = xs + kf * (s + 3.0) + scale.before(kf / 4.0, size);
                steps.push((kf / 4.0, x));
                out.prims.push(
                    lk.tile(x, ly, s, s, &c, lk.since(2.0, 3.0), false)
                        .inked(Ink::Size(kf / 4.0)),
                );
            }
            scale.mark_limits(out, lk, &tg, &steps, (ly + s / 2.0, s + 6.0));
            out.prims.push(dressed(
                text(
                    xs + more + 5.0 * (s + 3.0) - 3.0 + 6.0,
                    ly + s / 2.0,
                    max_text,
                    tg.set.size,
                    &lk.text,
                    "start",
                ),
                &tg,
            ));
            row_along(&mut out.prims, start, lk, (x0, head), from);
        }
    }
}

/// The grey Bold's scale starts from.
fn faint(lk: &Look) -> String {
    mix(&lk.label, &lk.surface, 0.9)
}

/// The colour at `t` (0 to 1) of the scale from `low` to `high`: under Bold greys up to its middle, so
/// that only the highest days are in colour, unless `low` was chosen.
fn shade(lk: &Look, low: &str, high: &str, t: f64) -> String {
    if !lk.staged() || low != faint(lk) {
        return lerp_color(low, high, t);
    }
    let mid = mix(&lk.label, &lk.surface, 0.62);
    if t <= 0.5 {
        lerp_color(low, &mid, t * 2.0)
    } else {
        lerp_color(&mid, high, t * 2.0 - 1.0)
    }
}

/// Describes the scale for a zone of its own: its five steps, the lowest and the highest value beside
/// the first and the last, and what the dash of a day without data (`missing`: its colour) stands for.
fn scale_key(
    out: &mut Out,
    lk: &Look,
    scale: &Scale<'_>,
    place: &'static str,
    lang: &str,
    t: &TextOpts,
    missing: Option<&str>,
) {
    let steps: Vec<f64> = if scale.flat {
        vec![1.0]
    } else {
        (0..5).map(|i| f64::from(i) / 4.0).collect()
    };
    let last = steps.len() - 1;
    let mut names: Vec<String> = (0..=last)
        .map(|i| match i {
            i if i == last => scale.hi.clone(),
            0 => scale.lo.clone(),
            _ => String::new(),
        })
        .collect();
    let mut colors: Vec<String> = steps
        .iter()
        .map(|t| shade(lk, scale.low, scale.high, *t))
        .collect();
    // (each limit after the last step under it)
    for (at, s) in &scale.limits {
        let under = steps.iter().rposition(|t| t <= at);
        if let Some(n) = under.and_then(|i| names.get_mut(i)) {
            let sep = if n.is_empty() { "| " } else { " | " };
            n.push_str(sep);
            n.push_str(s);
        }
    }
    if let Some(c) = missing {
        names.push(visual_words::word(lang, "Day without data").to_string());
        colors.push(c.to_string());
    }
    let ink = |i: usize| steps.get(i).map_or(Ink::Empty, |t| Ink::Size(*t));
    let place = if place.is_empty() { "Bottom" } else { place };
    out.describe(lk, place, scale.title, &names, &colors, t, Key::Bar, &ink);
}

/// Moves the scale's row, drawn from primitive `start` on against the days' end with its first text
/// at `from`, to the place along the days the look gives: its title (`head`, where it ends, from
/// [`PAD`]) goes with it from their start `x0`.
fn row_along(prims: &mut [Prim], start: usize, lk: &Look, (x0, head): (f64, f64), from: f64) {
    let Some(at) = lk.align.filter(|a| *a < 1.0) else {
        return;
    };
    let titled = head > PAD;
    let wide = head - PAD;
    let dx = (from - wide - x0).max(0.0) * (1.0 - at);
    for (i, p) in prims.iter_mut().skip(start).enumerate() {
        p.shift_x(if titled && i == 0 {
            from - wide - dx - PAD
        } else {
            -dx
        });
    }
}

/// `v`, a value of the calendar, as its measure's format writes it.
fn figure(input: &Value, v: f64, lang: &str) -> String {
    crate::bvis::number_text(v, super::format_in(input, 1), lang)
        .unwrap_or_else(|| local_num(&fmt_auto(v), lang))
}

/// The legend's scale: its title, its lowest and highest values as text and in colour.
struct Scale<'a> {
    /// Every day has the same value: one step of the scale, and its value.
    flat: bool,
    title: &'a str,
    lo: String,
    hi: String,
    low: &'a str,
    high: &'a str,
    /// The author's limits between the lowest and the highest value: where on the scale (0 to 1), and as text.
    limits: Vec<(f64, String)>,
}

/// The width of a limit in the scale's row beside its text: its line and the space round both.
const LIMIT: f64 = 14.0;

impl<'a> Scale<'a> {
    fn new(
        title: &'a str,
        (vmin, vmax): (f64, f64),
        (low, high): (&'a str, &'a str),
        input: &Value,
        lang: &str,
    ) -> Self {
        let o = super::options_of(input);
        let mut limits: Vec<(f64, String)> = ["limit1", "limit2"]
            .iter()
            .filter_map(|k| super::opt_num_or_none(o, k))
            .filter(|v| *v > vmin && *v < vmax)
            .map(|v| ((v - vmin) / (vmax - vmin), figure(input, v, lang)))
            .collect();
        limits.sort_by(|a, b| a.0.total_cmp(&b.0));
        limits.dedup_by(|a, b| a.1 == b.1);
        Self {
            flat: vmax <= vmin,
            title,
            lo: figure(input, vmin, lang),
            hi: figure(input, vmax, lang),
            low,
            high,
            limits,
        }
    }

    /// The same, its limits only where a row with them fits in `room` pixels, `wide` being its width without.
    fn in_row(mut self, size: f64, wide: f64, room: f64) -> Self {
        if wide + self.before(f64::INFINITY, size) > room {
            self.limits.clear();
        }
        self
    }

    /// The width the limits under step `t` take in the row.
    fn before(&self, t: f64, size: f64) -> f64 {
        let under = self.limits.iter().filter(|l| l.0 < t);
        under.map(|l| est(&l.1, size) + LIMIT).sum()
    }

    /// The limits of a row whose steps are at `step(t)`, each before the first step over it: a line across the
    /// row, `high` pixels high, and its value.
    fn mark_limits(
        &self,
        out: &mut Out,
        lk: &Look,
        t: &TextOpts,
        steps: &[(f64, f64)],
        (y, high): (f64, f64),
    ) {
        let size = t.set.size;
        for (i, (at, s)) in self.limits.iter().enumerate() {
            let Some((_, x)) = steps.iter().find(|(k, _)| k > at) else {
                continue;
            };
            // (two under one step stand side by side)
            let over = steps.iter().find(|(k, _)| k > at).map_or(1.0, |s| s.0);
            let after = self.limits.iter().skip(i).filter(|l| l.0 < over);
            let x = x - after.map(|l| est(&l.1, size) + LIMIT).sum::<f64>() + 2.0;
            out.prims
                .push(super::line(x, y - high / 2.0, x, y + high / 2.0, &lk.label, 1.5));
            let p = text(x + 4.0, y, s.clone(), size, &lk.text, "start");
            out.prims.push(dressed(p, t));
        }
    }

    /// The width it takes at a side of a visual `w` by `h`, its steps `pitch` pixels apart (0:
    /// hidden, or in a row, above the days when the side has no room for it).
    fn width(&self, lk: &Look, place: &str, t: &TextOpts, pitch: f64, (w, h): (f64, f64)) -> f64 {
        let size = t.set.size;
        let below = 2.0 * (size + 4.0) + 5.0 * pitch;
        if side_legend::aside(place) && side_legend::holds(self.title, size, below, h) {
            side_legend::width(
                lk,
                self.title,
                [self.lo.as_str(), self.hi.as_str()]
                    .into_iter()
                    .chain(self.limits.iter().map(|l| l.1.as_str())),
                Key::Bar,
                size,
                w,
            )
        } else {
            0.0
        }
    }

    /// The scale in its column at the side, from the highest value down: its title, the highest
    /// value, five steps of `s` pixels parted by `gap`, the lowest value; the days drawn after it
    /// stand beside it.
    #[allow(clippy::too_many_arguments)]
    fn aside(
        &self,
        out: &mut Out,
        lk: &Look,
        place: &str,
        wide: f64,
        t: &TextOpts,
        (s, gap): (f64, f64),
        w_h: (f64, f64),
    ) {
        let size = t.set.size;
        let x = side_legend::left(lk, place, wide, w_h.0);
        let from = out.prims.len();
        let mut y = side_legend::title(&mut out.prims, lk, self.title, x, wide, t);
        let value = |v: &str, y: f64| {
            let v = fit(v, size, side_legend::room(lk, wide, 0.0));
            dressed(text(x, y + size / 2.0, v, size, &lk.text, "start"), t)
        };
        out.prims.push(value(&self.hi, y));
        y += size + 4.0;
        let head = y;
        let mut free = f64::INFINITY;
        for k in (if self.flat { 4 } else { 0 }..5).rev() {
            let kf = f64::from(k) / 4.0;
            // a limit: a line between the step over it and the one under it, its value beside them
            for (_, v) in self.limits.iter().rev().filter(|l| l.0 >= kf && l.0 < kf + 0.25) {
                let edge = y - gap / 2.0;
                let beside = Key::Bar.reach(lk).max(s + 2.0);
                let v = fit(v, size, side_legend::room(lk, wide, beside));
                out.prims
                    .push(super::line(x - 2.0, edge, x + s, edge, &lk.label, 1.5));
                if !v.is_empty() && (free.is_infinite() || edge - free >= size + 1.0) {
                    free = edge;
                    let p = text(x + beside, edge.max(head), v, size, &lk.text, "start");
                    out.prims.push(dressed(p, t));
                }
            }
            let c = shade(lk, self.low, self.high, kf);
            out.prims.push(
                lk.tile(x, y, s, s, &c, lk.since(2.0, 3.0), false)
                    .inked(Ink::Size(kf)),
            );
            y += s + gap;
        }
        if !self.flat {
            out.prims.push(value(&self.lo, y));
            y += size;
        }
        side_legend::settle(&mut out.prims, from, y, w_h.1, lk);
        out.beside(place, wide);
    }
}

/// The weeks a calendar draws: its first year and first day, its last day, and the room at the left
/// for the years and the weekdays (0: the years head their row).
struct Weeks {
    first_year: i64,
    first_day: i64,
    last_day: i64,
    gutter: f64,
    /// Whether days with a value are left out before `first_day`.
    cut: bool,
}

/// `g`, or fewer weeks when `room` pixels do not hold them, each at least `least` wide: the room at
/// the left goes first, then the years but the last, then its weeks without a value, then the
/// earliest ones.
fn fit_weeks(
    g: Weeks,
    last_year: i64,
    fiscal: i64,
    days: &HashMap<i64, (f64, usize)>,
    row: &dyn Fn(i64) -> i64,
    room: f64,
    least: f64,
) -> Weeks {
    let weeks = |a: i64, b: i64| ((b - (a - row(a))).div_euclid(7) + 1) as f64;
    let widest = |g: &Weeks| {
        (g.first_year..=last_year)
            .map(|y| {
                let a = year_start(y, fiscal).max(g.first_day);
                weeks(a, (year_start(y + 1, fiscal) - 1).min(g.last_day))
            })
            .fold(1.0, f64::max)
    };
    let holds = |n: f64, gutter: f64| (room - gutter) / n >= least;
    let n = widest(&g);
    if holds(n, g.gutter) {
        return g;
    }
    if holds(n, 0.0) {
        return Weeks { gutter: 0.0, ..g };
    }
    let from = year_start(last_year, fiscal);
    let mut seen: Vec<i64> = days.keys().copied().filter(|z| *z >= from).collect();
    seen.sort_unstable();
    let (Some(a), Some(b)) = (seen.first().copied(), seen.last().copied()) else {
        return g;
    };
    let (a, b) = (a - row(a), b - row(b) + 6);
    let gutter = if holds(weeks(a, b), g.gutter) {
        g.gutter
    } else {
        0.0
    };
    if holds(weeks(a, b), gutter) {
        return Weeks {
            first_year: last_year,
            first_day: a.max(from),
            last_day: b,
            gutter,
            cut: false,
        };
    }
    // the last weeks, wide enough to be read
    let n = (room / LEGIBLE).floor().clamp(1.0, 60.0) as i64;
    Weeks {
        first_year: last_year,
        first_day: (b + 1 - 7 * n).max(from),
        last_day: b,
        gutter: 0.0,
        cut: true,
    }
}

/// Lays out `{rows: [[date, value]], options, lang}` in a `w`×`h` visual.
pub fn layout(input: &Value, w: f64, h: f64) -> Out {
    let o = options_of(input);
    let lk = look_of(input);
    // one hue, light to dark: the palette's first colour and its tint (Minimal without a theme
    // keeps its own)
    let first = lk.color(0);
    let own = lk.minimal() && (lk.earlier || (!lk.night && first == LEGACY_PALETTE[0]));
    // (for a presentation from a grey to its deep shade)
    let deep = if own {
        LEGACY_PALETTE[0].to_string()
    } else if lk.staged() && !lk.night {
        mix(&first, "#000000", 0.25)
    } else {
        first
    };
    let high = opt_color(o, "high", &deep);
    let tint = if own {
        "#D6E6EE".to_string()
    } else if lk.staged() {
        faint(&lk)
    } else {
        mix(&high, if lk.night { &lk.surface } else { "#FFFFFF" }, 0.86)
    };
    let low = opt_color(o, "low", &tint);
    let empty = opt_color(o, "empty", if own && lk.earlier { "#EFEFEF" } else { &lk.empty });
    let text9 = input.get("text").unwrap_or(&Value::Null);
    // a stroke per day over the whole height (`stripes`)
    let striped = opt_bool(o, "stripes", false) && !lk.earlier;
    // (in a zone of its own, the scale is drawn there: `scale_key`)
    let show_legend = lk.pass != Pass::Chart
        && text_opts(text9, "legend", 9.0, &lk.text).shown(opt_bool(o, "showLegend", true));
    let tx9 = text_opts(text9, "x", 9.0, &lk.text);
    let tg9 = text_opts(text9, "legend", 9.0, &lk.text);
    let show_x9 = tx9.shown(true);
    let place = legend_place(input, "Bottom", w, f64::INFINITY);
    let title = legend_title(input, 1);
    let legend_top = place != "Bottom";
    let months_only = opt_bool(o, "monthsOnly", false);
    let sunday_first = opt_bool(o, "sundayFirst", false);
    let weeks_only = opt_bool(o, "weeksOnly", false);
    // the first month of the year (1: calendar years, else fiscal years)
    let fiscal = opt_num(o, "fiscalStart", 1.0, 12.0, 1.0).floor() as i64;
    // the row of a day: Monday (or Sunday) 0
    let row = |z: i64| {
        if sunday_first {
            (z + 4).rem_euclid(7)
        } else {
            weekday(z)
        }
    };
    let lang = lang_of(input);
    let mut out = Out::default();
    // the value (summed) and first row of each day, and its highlighted part
    let mut days: HashMap<i64, (f64, usize)> = HashMap::new();
    let mut own: HashMap<i64, Option<String>> = HashMap::new();
    let mut part_of: HashMap<i64, f64> = HashMap::new();
    let mut max_day = i64::MIN;
    let mut several = false;
    for (i, r) in rows_of(input, MAX_ROWS).into_iter().enumerate() {
        let (Some(z), Some(v)) = (day_of(r.first()), cell_num(r.get(1))) else {
            continue;
        };
        several |= days.contains_key(&z);
        days.entry(z).and_modify(|d| d.0 += v).or_insert((v, i));
        // a sum of several rows has no format of its own
        own.entry(z)
            .and_modify(|t| *t = None)
            .or_insert_with(|| super::own_text(input, 1, i, v));
        if let Some(hv) = hl_num(input, i) {
            *part_of.entry(z).or_insert(0.0) += hv;
        }
        max_day = max_day.max(z);
    }
    let parts = highlighted(input).then_some(&part_of);
    out.cuts.sums(input, several);
    if days.is_empty() {
        out.cuts.nothing(false);
        return out;
    }
    let last_year = year_of(max_day, fiscal);
    let years: BTreeSet<i64> = days.keys().map(|z| year_of(*z, fiscal)).collect();
    let mut first_year = years.first().copied().unwrap_or(last_year);
    // the last years, as many as the height gives a day three pixels in
    let tall = if striped {
        stripes::LEAST_BAND
    } else if lk.minimal() {
        36.0
    } else {
        50.0
    };
    let fit = ((h - 2.0 * PAD - if show_legend && h >= SCALED { 30.0 } else { 0.0 }) / tall).floor();
    let most_years = if striped { stripes::MAX_YEARS } else { MAX_YEARS };
    first_year = first_year.max(last_year - (most_years.min(fit.clamp(1.0, 100.0) as i64) - 1));
    let from = year_start(first_year, fiscal);
    let mut vmin = f64::INFINITY;
    let mut vmax = f64::NEG_INFINITY;
    let mut min_day = max_day;
    for (z, d) in &days {
        if *z >= from {
            vmin = vmin.min(d.0);
            vmax = vmax.max(d.0);
            min_day = min_day.min(*z);
        }
    }
    let tl = text_opts(text9, "labels", lk.tick, &lk.label);
    let format = super::format_in(input, 1).to_string();
    let values = tl.shown(false).then(|| Values {
        t: tl,
        unit: super::unit_of(input, &format, lang),
        format,
        most: vmin.abs().max(vmax.abs()),
        lang,
        own: own.into_iter().filter_map(|(z, t)| Some((z, t?))).collect(),
    });
    let values = values.as_ref();
    // the days drawn: whole years, or from the first week (month) with data to the last
    let month_end = |y: i64, m: i64| {
        if m >= 12 {
            days_from_civil(y, 12, 31)
        } else {
            days_from_civil(y, m + 1, 1) - 1
        }
    };
    let (mut first_day, mut last_day) = if weeks_only {
        first_year = year_of(min_day, fiscal);
        (min_day - row(min_day), max_day - row(max_day) + 6)
    } else if months_only {
        let a = civil_from_days(min_day);
        let b = civil_from_days(max_day);
        first_year = year_of(min_day, fiscal);
        (days_from_civil(a.0, a.1, 1), month_end(b.0, b.1))
    } else {
        (from, year_start(last_year + 1, fiscal) - 1)
    };
    if striped {
        let left = years.iter().filter(|y| **y < first_year).count();
        out.cuts.add("Years not drawn: {0}", left);
        let s = stripes::Stripes {
            input,
            o,
            lk: &lk,
            text: text9,
            first_year,
            last_year,
            fiscal,
            span: (first_day, last_day),
            show_legend,
            place,
            title: &title,
            vmin,
            vmax,
            lang,
            parts,
        };
        stripes::layout(&mut out, &s, &days, w, h);
        return out;
    }
    // a fiscal year's longer heading widens the gutter when it needs to
    let (months, wds) = names_in(lang);
    let gutter = if !lk.minimal() {
        let tx = text_opts(text9, "x", lk.tick, &lk.text);
        let names = wds.iter().filter(|_| tx.shown(true));
        names.fold(
            est(&year_label(last_year, fiscal, lang), lk.name) + 10.0,
            |g, s| g.max(est(s, tx.set.size - 1.0) + 10.0),
        )
    } else if fiscal > 1 {
        30f64.max(est(&year_label(last_year, fiscal, lang), 11.0) + 4.0)
    } else {
        30.0
    };
    // the scale at the left or right takes its column from the days
    let scale = Scale::new(&title, (vmin, vmax), (&low, &high), input, lang);
    if show_legend {
        let own = text_opts(text9, "legend", lk.tick, &lk.text);
        let t = if lk.minimal() { &tg9 } else { &own };
        scale_key(&mut out, &lk, &scale, place, lang, t, None);
    }
    let side = if !show_legend {
        0.0
    } else if lk.minimal() {
        scale.width(&lk, place, &tg9, 12.0, (w, h))
    } else {
        scale.width(
            &lk,
            place,
            &text_opts(text9, "legend", lk.tick, &lk.text),
            15.0,
            (w, h),
        )
    };
    let all = Weeks {
        first_year,
        first_day,
        last_day,
        gutter,
        cut: false,
    };
    let least = if lk.minimal() { 2.0 } else { 3.0 };
    // a year alone goes on several rows of whole months where that makes its days much larger
    let rowed = show_legend && side == 0.0 && h >= SCALED;
    let (aw, ah) = (w - side - 2.0 * PAD - gutter, h - 2.0 * PAD);
    let area = |blocks: &[Block]| {
        let (weeks, n) = (most_weeks(blocks, &row), blocks.len() as f64);
        let (cw, ch) = if lk.minimal() {
            let c = minimal_cell(aw, ah - if rowed { lk.since(22.0, 18.0) } else { 0.0 }, weeks, n);
            (c, c)
        } else {
            let ah = ah - if rowed { lk.since(36.0, 30.0) } else { 0.0 } - (n - 1.0) * YEAR_GAP;
            modern_cell(aw, ah, weeks, n, lk.tick + 10.0)
        };
        if cw >= least && ch >= least { cw * ch } else { 0.0 }
    };
    let whole = !lk.earlier
        && first_year == last_year
        && (first_day, last_day)
            == (
                year_start(last_year, fiscal),
                year_start(last_year + 1, fiscal) - 1,
            );
    let mut blocks = parts_of(last_year, fiscal, 1);
    if whole {
        let mut most = area(&blocks) * LARGER;
        for n in 2..=MOST_PARTS {
            let parts = parts_of(last_year, fiscal, n);
            let a = area(&parts);
            if a > most {
                (blocks, most) = (parts, a * LARGER);
            }
        }
    }
    let gutter = if blocks.len() > 1 {
        gutter
    } else {
        let kept = fit_weeks(all, last_year, fiscal, &days, &row, w - side - 2.0 * PAD, least);
        if kept.cut {
            let left = days.keys().filter(|z| **z < kept.first_day && **z >= from);
            out.cuts.add("Days not drawn: {0}", left.count());
        }
        (first_year, first_day, last_day) = (kept.first_year, kept.first_day, kept.last_day);
        let year = |y: i64| Block {
            year: y,
            days: (
                year_start(y, fiscal).max(first_day),
                (year_start(y + 1, fiscal) - 1).min(last_day),
            ),
            headed: true,
        };
        blocks = (first_year..=last_year).map(year).collect();
        kept.gutter
    };
    out.cuts.add(
        "Years not drawn: {0}",
        years.iter().filter(|y| **y < first_year).count(),
    );
    let weeks = most_weeks(&blocks, &row);
    if !lk.minimal() {
        // Modern and Bold: the cells fill the visual
        let edge = opt_color(o, "monthEdge", if lk.staged() { &lk.label } else { &lk.axis });
        let g = Grid {
            input,
            blocks: &blocks,
            weeks,
            sunday_first,
            fiscal,
            gutter,
            show_legend,
            place,
            title: &title,
            vmin,
            vmax,
            low: &low,
            high: &high,
            empty: &empty,
            edge: &edge,
            lang,
            parts,
            values,
            text: text9,
        };
        modern(&mut out, &lk, &g, &days, &row, w, h);
        return out;
    }
    let legend_h = if rowed { lk.since(22.0, 18.0) } else { 0.0 };
    let years = blocks.len() as f64;
    let c = minimal_cell(w - side - 2.0 * PAD - gutter, ah - legend_h, weeks, years);
    if c.partial_cmp(&2.0).is_none_or(|o| o == std::cmp::Ordering::Less) {
        return out;
    }
    let gap = if c >= 10.0 {
        2.0
    } else if c >= 4.0 {
        1.0
    } else {
        0.0
    };
    let cs = c - gap;
    let corner = (cs * 0.25).min(3.0);
    let x0 = PAD + gutter;
    let lead = if legend_top { legend_h } else { 0.0 };
    if side > 0.0 {
        scale.aside(&mut out, &lk, place, side, &tg9, (10.0, 2.0), (w, h));
    }
    for (i, b) in blocks.iter().enumerate() {
        let (y, (z0, z1)) = (b.year, b.days);
        let top = PAD + lead + i as f64 * (14.0 + 7.0 * c + 8.0);
        let start = z0 - row(z0);
        let head = year_label(y, fiscal, lang);
        let mut end = f64::NEG_INFINITY;
        if b.headed {
            end = PAD + est(&head, 11.0) + 4.0;
            out.prims
                .push(text(PAD, top + 6.0, head, 11.0, &lk.label, "start"));
        }
        for (m0, m1, mi) in months_of(y, fiscal) {
            let label = months.get(mi).copied().unwrap_or_default();
            if !show_x9 || m1 < z0 || m0 > z1 {
                continue;
            }
            let mx = x0 + (m0.max(z0) - start).div_euclid(7) as f64 * c;
            let wide = est(label, tx9.set.size);
            if mx >= end && mx + wide <= w - 2.0 {
                end = mx + wide + 4.0;
                out.prims.push(dressed(
                    text(mx, top + 6.0, label.to_string(), tx9.set.size, &lk.text, "start"),
                    &tx9,
                ));
            }
        }
        if c >= 7.0 && show_x9 && gutter > 0.0 {
            for (k, label) in wds.iter().enumerate() {
                let r = 2.0 * k as f64 + if sunday_first { 1.0 } else { 0.0 };
                let yy = top + 14.0 + r * c + cs / 2.0;
                out.prims.push(dressed(
                    text(x0 - 4.0, yy, label.to_string(), tx9.set.size, &lk.text, "end"),
                    &tx9,
                ));
            }
        }
        for z in z0..=z1 {
            let col = (z - start).div_euclid(7);
            let x = x0 + col as f64 * c;
            let yy = top + 14.0 + row(z) as f64 * c;
            match days.get(&z) {
                Some(&(v, row)) => {
                    let t = if vmax > vmin {
                        (v - vmin) / (vmax - vmin)
                    } else {
                        1.0
                    };
                    let c = shade(&lk, &low, &high, t);
                    day_cell(
                        &mut out,
                        &lk,
                        (x, yy, cs, cs),
                        (&c, t),
                        corner,
                        (z, row, v),
                        parts,
                        values,
                    );
                }
                None => out.prims.push(lk.tile(x, yy, cs, cs, &empty, corner, false)),
            }
        }
    }
    if rowed {
        // under the last days, not at the foot of the visual
        let foot = PAD + years * (22.0 + 7.0 * c) - 8.0 - gap;
        let ly = if legend_top {
            PAD
        } else {
            lk.since(foot + 12.0, h).min(h - PAD - 12.0)
        };
        let size = tg9.set.size;
        let wide = est(&scale.lo, size) + est(&scale.hi, size) + 68.0;
        let scale = scale.in_row(size, wide, w - 2.0 * PAD);
        let more = scale.before(f64::INFINITY, size);
        let (min_text, max_text) = (scale.lo.clone(), scale.hi.clone());
        let wide = wide + more;
        let right = (x0 + weeks as f64 * c - gap)
            .max(lk.since(PAD + wide, w))
            .min(w - PAD);
        let xs = right - est(&max_text, tg9.set.size) - 4.0 - 5.0 * 12.0 - more;
        let from = xs - 4.0 - est(&min_text, tg9.set.size);
        let start = out.prims.len();
        if from >= PAD {
            let head = title_before(&mut out.prims, &lk, &title, PAD, ly + 5.0, from - 14.0, &tg9);
            if !scale.flat {
                out.prims.push(dressed(
                    text(xs - 4.0, ly + 5.0, min_text, tg9.set.size, &lk.text, "end"),
                    &tg9,
                ));
            }
            let mut steps = Vec::new();
            for k in if scale.flat { 4 } else { 0 }..5 {
                let kf = f64::from(k);
                let x = xs + kf * 12.0 + scale.before(kf / 4.0, size);
                steps.push((kf / 4.0, x));
                out.prims.push(
                    lk.tile(x, ly, 10.0, 10.0, &shade(&lk, &low, &high, kf / 4.0), 2.0, false)
                        .inked(Ink::Size(kf / 4.0)),
                );
            }
            scale.mark_limits(&mut out, &lk, &tg9, &steps, (ly + 5.0, 14.0));
            out.prims.push(dressed(
                text(
                    xs + more + 5.0 * 12.0 + 2.0,
                    ly + 5.0,
                    max_text,
                    tg9.set.size,
                    &lk.text,
                    "start",
                ),
                &tg9,
            ));
            row_along(&mut out.prims, start, &lk, (x0, head), from);
        }
    }
    out
}
/// Gives each of `rows` its day's value: the cells of a calendar are all of one size.
pub(super) fn values_of_days(out: &Out, rows: &mut [crate::identity::Row]) {
    let of: HashMap<u64, f64> = out
        .hits
        .iter()
        .filter_map(|h| Some((h.get("row")?.as_u64()?, h.get("value")?.as_f64()?)))
        .collect();
    for r in rows {
        r.value = of.get(&(r.row as u64)).copied();
    }
}
