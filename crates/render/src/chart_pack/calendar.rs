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
use crate::look::{Look, mix, text_w};
use crate::side_legend;
use crate::spec::{
    Prim, TextOpts, civil_from_days, days_from_civil, dressed, fmt_auto, local_num, parse_iso, r2, text_opts,
    unit_text,
};
use crate::visual_words;

pub use crate::cuts::MAX_ROWS;
/// Most years drawn (the latest ones).
pub const MAX_YEARS: i64 = 4;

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

fn day_of(v: Option<&Value>) -> Option<i64> {
    let ms = match v {
        Some(Value::String(s)) => parse_iso(s),
        Some(Value::Number(n)) => n.as_f64().filter(|x| x.is_finite()),
        _ => None,
    }?;
    (ms.abs() <= 8.64e15).then(|| (ms / MS_PER_DAY).floor() as i64)
}

/// What the modern drawing of the days needs.
struct Grid<'a> {
    first_year: i64,
    last_year: i64,
    weeks: i64,
    sunday_first: bool,
    /// The first month of the year (1: calendar years).
    fiscal: i64,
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
    let plain = s
        .own
        .get(&z)
        .cloned()
        .unwrap_or_else(|| local_num(&fmt_auto(v), s.lang));
    let label = unit_text(&s.t, v, s.most, s.lang, plain);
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
    let tile = lk.tile(x, y, w, h, c, corner, false);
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
        out.prims.push(lk.tile(x, y + h - ph, w, ph, c, corner, false));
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
    span: &dyn Fn(i64) -> (i64, i64),
    w: f64,
    h: f64,
) {
    let years = (g.last_year - g.first_year + 1) as f64;
    let tick = lk.tick;
    let tx = text_opts(g.text, "x", tick, lk.text);
    let tg = text_opts(g.text, "legend", tick, lk.text);
    let show_x = tx.shown(true);
    let (months, wds) = names_in(g.lang);
    let mut gutter = est(&year_label(g.last_year, g.fiscal, g.lang), lk.name) + 10.0;
    for s in wds.iter().filter(|_| show_x) {
        gutter = gutter.max(est(s, tx.set.size - 1.0) + 10.0);
    }
    let hdr = tick + 10.0;
    let year_gap = 12.0;
    // the scale at the left or right takes its column from the days
    let full = w;
    let scale = Scale::new(g.title, g.vmin, g.vmax, g.low, g.high, g.lang);
    let side = if g.show_legend {
        scale.width(g.place, &tg, 15.0, (w, h))
    } else {
        0.0
    };
    let w = w - side;
    let rowed = g.show_legend && side == 0.0;
    let legend_top = g.place != "Bottom";
    let legend_h = if rowed { 30.0 } else { 0.0 };
    let aw = w - 2.0 * PAD - gutter;
    let ah = h - 2.0 * PAD - legend_h - (years - 1.0) * year_gap;
    let mut cw = (aw / g.weeks as f64).min(48.0);
    let mut ch = ((ah / years - hdr) / 7.0).min(48.0);
    cw = cw.min(ch * 2.0);
    ch = ch.min(cw * 1.6);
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
    let corner = ((m - gap) * 0.3).min(6.0);
    let gw = g.weeks as f64 * cw;
    let block_h = hdr + 7.0 * ch;
    let total = years * block_h + (years - 1.0) * year_gap;
    let x0 = PAD + gutter + ((aw - gw) / 2.0).max(0.0);
    // the legend's row is under the days, or above them
    let head = PAD + ((h - 2.0 * PAD - legend_h - total) / 2.0).max(0.0);
    let y0 = head + if legend_top { legend_h } else { 0.0 };
    lk.push_card(&mut out.prims, full, h);
    if side > 0.0 {
        scale.aside(out, lk, g.place, side, &tg, (12.0, 3.0), full);
    }
    for y in g.first_year..=g.last_year {
        let top = y0 + (y - g.first_year) as f64 * (block_h + year_gap);
        let ty = top + hdr;
        let (z0, z1) = span(y);
        let start = z0 - row(z0);
        out.prims.push(text_w(
            x0 - 8.0,
            top + hdr / 2.0,
            year_label(y, g.fiscal, g.lang),
            lk.name,
            lk.label,
            "end",
            0.0,
            600,
        ));
        for (m0, m1, mi) in months_of(y, g.fiscal) {
            let label = months.get(mi).copied().unwrap_or_default();
            if m1 < z0 || m0 > z1 {
                continue;
            }
            let col = (m0.max(z0) - start).div_euclid(7) as f64;
            if show_x && cw * 4.0 >= est(label, tx.set.size) {
                out.prims.push(dressed(
                    text(
                        x0 + col * cw,
                        top + hdr / 2.0,
                        label.to_string(),
                        tx.set.size,
                        lk.text,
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
                out.prims.push(path_p(&pts, g.edge, 1.5));
            }
        }
        if ch >= 9.0 && show_x {
            for (k, label) in wds.iter().enumerate() {
                let r = 2.0 * k as f64 + if g.sunday_first { 1.0 } else { 0.0 };
                out.prims.push(dressed(
                    text(
                        x0 - 8.0,
                        ty + r * ch + (ch - gap) / 2.0,
                        label.to_string(),
                        tx.set.size - 1.0,
                        lk.text,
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
                    let c = lerp_color(g.low, g.high, t);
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
        let (min_text, max_text) = (scale.lo, scale.hi);
        let s = 12.0;
        let ly = if legend_top { head } else { y0 + total } + (legend_h - s) / 2.0;
        let right = (x0 + gw - gap).min(w - PAD);
        let xs = right - est(&max_text, tg.set.size) - 6.0 - 5.0 * (s + 3.0) + 3.0;
        let from = xs - 6.0 - est(&min_text, tg.set.size);
        if from >= PAD {
            title_before(&mut out.prims, lk, g.title, PAD, ly + s / 2.0, from - 14.0, &tg);
            if !scale.flat {
                out.prims.push(dressed(
                    text(xs - 6.0, ly + s / 2.0, min_text, tg.set.size, lk.text, "end"),
                    &tg,
                ));
            }
            for k in if scale.flat { 4 } else { 0 }..5 {
                let kf = f64::from(k);
                let c = lerp_color(g.low, g.high, kf / 4.0);
                out.prims.push(
                    lk.tile(xs + kf * (s + 3.0), ly, s, s, &c, 3.0, false)
                        .inked(Ink::Size(kf / 4.0)),
                );
            }
            out.prims.push(dressed(
                text(
                    xs + 5.0 * (s + 3.0) - 3.0 + 6.0,
                    ly + s / 2.0,
                    max_text,
                    tg.set.size,
                    lk.text,
                    "start",
                ),
                &tg,
            ));
        }
    }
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
}

impl<'a> Scale<'a> {
    fn new(title: &'a str, vmin: f64, vmax: f64, low: &'a str, high: &'a str, lang: &str) -> Self {
        Self {
            flat: vmax <= vmin,
            title,
            lo: local_num(&fmt_auto(vmin), lang),
            hi: local_num(&fmt_auto(vmax), lang),
            low,
            high,
        }
    }

    /// The width it takes at a side of a visual `w` by `h`, its steps `pitch` pixels apart (0:
    /// hidden, or in a row, above the days when the side has no room for it).
    fn width(&self, place: &str, t: &TextOpts, pitch: f64, (w, h): (f64, f64)) -> f64 {
        let size = t.set.size;
        let below = 2.0 * (size + 4.0) + 5.0 * pitch;
        if side_legend::aside(place) && side_legend::holds(self.title, size, below, h) {
            side_legend::width(self.title, [self.lo.as_str(), self.hi.as_str()], size, w)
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
        w: f64,
    ) {
        let size = t.set.size;
        let x = side_legend::left(place, wide, w);
        let mut y = side_legend::title(&mut out.prims, lk, self.title, x, wide, t);
        let value = |v: &str, y: f64| {
            let v = fit(v, size, wide - PAD);
            dressed(text(x, y + size / 2.0, v, size, lk.text, "start"), t)
        };
        out.prims.push(value(&self.hi, y));
        y += size + 4.0;
        for k in (if self.flat { 4 } else { 0 }..5).rev() {
            let kf = f64::from(k) / 4.0;
            let c = lerp_color(self.low, self.high, kf);
            out.prims
                .push(lk.tile(x, y, s, s, &c, 3.0, false).inked(Ink::Size(kf)));
            y += s + gap;
        }
        if !self.flat {
            out.prims.push(value(&self.lo, y));
        }
        out.beside(place, wide);
    }
}

/// Lays out `{rows: [[date, value]], options, lang}` in a `w`×`h` visual.
pub fn layout(input: &Value, w: f64, h: f64) -> Out {
    let o = options_of(input);
    let lk = look_of(input);
    let (low, high, empty) = if lk.minimal() {
        (
            opt_color(o, "low", "#D6E6EE"),
            opt_color(o, "high", "#1F6F8B"),
            opt_color(o, "empty", "#EFEFEF"),
        )
    } else {
        // one hue, light to dark: the palette's first colour and its tint
        let high = opt_color(o, "high", &lk.color(0));
        let tint = mix(&high, if lk.night { &lk.surface } else { "#FFFFFF" }, 0.86);
        (opt_color(o, "low", &tint), high, opt_color(o, "empty", lk.empty))
    };
    let text9 = input.get("text").unwrap_or(&Value::Null);
    let show_legend = text_opts(text9, "legend", 9.0, lk.text).shown(opt_bool(o, "showLegend", true));
    let tx9 = text_opts(text9, "x", 9.0, lk.text);
    let tg9 = text_opts(text9, "legend", 9.0, lk.text);
    let show_x9 = tx9.shown(true);
    let place = legend_place(input, "Bottom");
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
    for (i, r) in rows_of(input, MAX_ROWS).into_iter().enumerate() {
        let (Some(z), Some(v)) = (day_of(r.first()), cell_num(r.get(1))) else {
            continue;
        };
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
    if days.is_empty() {
        out.cuts.nothing(false);
        return out;
    }
    let last_year = year_of(max_day, fiscal);
    let mut years: BTreeSet<i64> = days.keys().map(|z| year_of(*z, fiscal)).collect();
    let mut first_year = years.first().copied().unwrap_or(last_year);
    // the last years, as many as the height gives a day three pixels in
    let tall = if lk.minimal() { 36.0 } else { 50.0 };
    let fit = ((h - 2.0 * PAD - if show_legend { 30.0 } else { 0.0 }) / tall).floor();
    first_year = first_year.max(last_year - (MAX_YEARS.min(fit.clamp(1.0, 100.0) as i64) - 1));
    years.retain(|y| *y < first_year);
    out.cuts.add("Years not drawn: {0}", years.len());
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
    let tl = text_opts(text9, "labels", lk.tick, lk.label);
    let values = tl.shown(false).then(|| Values {
        t: tl,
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
    let (first_day, last_day) = if weeks_only {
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
    let span = |y: i64| {
        (
            year_start(y, fiscal).max(first_day),
            (year_start(y + 1, fiscal) - 1).min(last_day),
        )
    };
    let years = (last_year - first_year + 1) as f64;
    // a fiscal year's longer heading widens the gutter when it needs to
    let gutter = if fiscal > 1 {
        30f64.max(est(&year_label(last_year, fiscal, lang), 11.0) + 4.0)
    } else {
        30.0
    };
    let mut weeks = 0i64;
    for y in first_year..=last_year {
        let (z0, z1) = span(y);
        let start = z0 - row(z0);
        weeks = weeks.max((z1 - start).div_euclid(7) + 1);
    }
    if !lk.minimal() {
        // Modern and Bold: the cells fill the visual
        let edge = opt_color(o, "monthEdge", lk.axis);
        let g = Grid {
            first_year,
            last_year,
            weeks,
            sunday_first,
            fiscal,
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
        modern(&mut out, &lk, &g, &days, &row, &span, w, h);
        return out;
    }
    // the scale at the left or right takes its column from the days
    let scale = Scale::new(&title, vmin, vmax, &low, &high, lang);
    let side = if show_legend {
        scale.width(place, &tg9, 12.0, (w, h))
    } else {
        0.0
    };
    let rowed = show_legend && side == 0.0;
    let legend_h = if rowed { 18.0 } else { 0.0 };
    let block = (h - 2.0 * PAD - legend_h) / years;
    let c = 24f64
        .min((w - side - 2.0 * PAD - gutter) / weeks as f64)
        .min((block - 22.0) / 7.0);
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
        scale.aside(&mut out, &lk, place, side, &tg9, (10.0, 2.0), w);
    }
    let (months, wds) = names_in(lang);
    for y in first_year..=last_year {
        let top = PAD + lead + (y - first_year) as f64 * (14.0 + 7.0 * c + 8.0);
        let (z0, z1) = span(y);
        let start = z0 - row(z0);
        out.prims.push(text(
            PAD,
            top + 6.0,
            year_label(y, fiscal, lang),
            11.0,
            lk.label,
            "start",
        ));
        for (m0, m1, mi) in months_of(y, fiscal) {
            let label = months.get(mi).copied().unwrap_or_default();
            if show_x9 && c * 4.0 >= est(label, tx9.set.size) && m1 >= z0 && m0 <= z1 {
                let col = (m0.max(z0) - start).div_euclid(7);
                out.prims.push(dressed(
                    text(
                        x0 + col as f64 * c,
                        top + 6.0,
                        label.to_string(),
                        tx9.set.size,
                        lk.text,
                        "start",
                    ),
                    &tx9,
                ));
            }
        }
        if c >= 7.0 && show_x9 {
            for (k, label) in wds.iter().enumerate() {
                let r = 2.0 * k as f64 + if sunday_first { 1.0 } else { 0.0 };
                let yy = top + 14.0 + r * c + cs / 2.0;
                out.prims.push(dressed(
                    text(x0 - 4.0, yy, label.to_string(), tx9.set.size, lk.text, "end"),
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
                    let c = lerp_color(&low, &high, t);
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
        let ly = if legend_top { PAD } else { h - PAD - 12.0 };
        let (min_text, max_text) = (scale.lo, scale.hi);
        let xs = w - PAD - est(&max_text, tg9.set.size) - 4.0 - 5.0 * 12.0;
        let from = xs - 4.0 - est(&min_text, tg9.set.size);
        if from >= PAD {
            title_before(&mut out.prims, &lk, &title, PAD, ly + 5.0, from - 14.0, &tg9);
            if !scale.flat {
                out.prims.push(dressed(
                    text(xs - 4.0, ly + 5.0, min_text, tg9.set.size, lk.text, "end"),
                    &tg9,
                ));
            }
            for k in if scale.flat { 4 } else { 0 }..5 {
                let kf = f64::from(k);
                out.prims.push(
                    lk.tile(
                        xs + kf * 12.0,
                        ly,
                        10.0,
                        10.0,
                        &lerp_color(&low, &high, kf / 4.0),
                        2.0,
                        false,
                    )
                    .inked(Ink::Size(kf / 4.0)),
                );
            }
            out.prims.push(dressed(
                text(
                    xs + 5.0 * 12.0 + 2.0,
                    ly + 5.0,
                    max_text,
                    tg9.set.size,
                    lk.text,
                    "start",
                ),
                &tg9,
            ));
        }
    }
    out
}
