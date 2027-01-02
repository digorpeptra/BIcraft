//! BIcraft Line / Area+ (docs/formats/chart-pack.md "Line / Area+"): lines or areas by series
//! on a continuous date axis (or a numeric or category axis), with a band between two measures
//! coloured by which one is above, shading beyond a threshold, an area fill formatted apart from
//! its line, labels on all, the last, or the lowest and highest points, line colours and widths
//! by series or by rule, a dashed stretch from a forecast date on, and series named at the end
//! of their line instead of in a legend, one series in colour among grey ones and notes on the curve
//! ([`super::story`]), and what happened over it ([`super::events`]). The Rust twin of
//! `crates/engine/src/chart_pack/linearea.ts`; its date ticks take the steps of
//! [`crate::timeaxis`] (`steps_of`), labelled with estimated widths as the TypeScript does.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::bands::{self, Spans};
use super::events::{self, Events, Place};
use super::story::{self, Note};
use super::{
    MS_PER_DAY, Out, PAD, axis_ink, cell_label, cell_num, cell_text, circle, compact, dashes, est, fit,
    grid_line, highlighted, hl_num, lang_of, legend, legend_aside, legend_foot, legend_place, legend_row,
    legend_title, line, look_of, names_of, opt_bool, opt_color, opt_enum, opt_num, opt_num_or_none, opt_text,
    options_of, other_ink, places_of, plot_back, poly, respelled, rows_of, text, text_in, title_above,
    title_below, title_row,
};
use crate::clear::Clear;
use crate::inks::Ink;
use crate::legends::Key;
use crate::look::{Look, contrast, dim, mix, text_w};
use crate::named::Named;
use crate::room;
use crate::spec::{
    Domain, Prim, TextOpts, civil_from_days, date_text, domain, dressed, fmt_fixed, inside, local_num,
    parse_iso, r2, tick_decimals,
};
use crate::timeaxis::{MAX_TICKS, STEPS, Unit, approx_days, steps_of};
use crate::visual_words;
use crate::whole;

pub use crate::cuts::MAX_ROWS;
/// Most series; stacked, the last one past them, Other, adds up the rest, so that a stack and its
/// shares are of all the data.
pub const MAX_SERIES: usize = 12;
/// Most points of one series (distinct axis values; of all of them together when stacked).
pub const MAX_POINTS: usize = 2000;
/// Most points with their own hit target (above it, each line is one target).
pub const MAX_HIT_POINTS: usize = 3000;
/// Most labels of one series in the `all` mode (above it, none).
pub const MAX_ALL_LABELS: usize = 60;
/// Thresholds and colour rules of the format pane (`threshold`, `threshold2`, `threshold3`;
/// `colorRule`…).
pub const MAX_RULES: usize = 3;
/// The default colours of the first, second and third threshold or rule.
const RULE_COLORS: [&str; MAX_RULES] = ["#E23D4F", "#BF8700", "#1C8FCC"];

// ---------------------------------------------------------------------------------------------
// Date ticks over OLE serials (days)

/// The OLE serial of 1970-01-01.
const EPOCH: f64 = 25_569.0;

fn civil_of(serial: f64) -> (i64, i64, i64) {
    civil_from_days(serial as i64 - EPOCH as i64)
}

/// A day tick: the column's date format when it writes at most 12 characters, else ISO;
/// `short`, the day and the month's short name ("Jan 5", "5 janv.").
fn day_text(x: f64, fmt: &str, lang: &str, short: bool) -> String {
    let day = x.floor();
    if short {
        let (_, m, d) = civil_of(day);
        return visual_words::month_with(lang, m, d, false);
    }
    let ms = (day - EPOCH) * MS_PER_DAY;
    let l = if fmt.is_empty() {
        None
    } else {
        crate::fmt::date_label(ms, fmt, lang)
    };
    match l {
        Some(l) if l.chars().count() <= 12 => l,
        _ => date_text(ms, false),
    }
}

fn tick_label(u: Unit, x: f64, fmt: &str, lang: &str, short: bool) -> String {
    let (y, m, _) = civil_of(x.floor());
    match u {
        Unit::Year => y.to_string(),
        Unit::Month => visual_words::month_with(lang, m, y, true),
        Unit::Day | Unit::Week => day_text(x, fmt, lang, short),
        Unit::Minute | Unit::Hour => {
            let whole = (x + 0.5).floor();
            if (x - whole).abs() < 1e-7 {
                day_text(whole, fmt, lang, short)
            } else {
                date_text((x - EPOCH) * MS_PER_DAY, true)
                    .chars()
                    .skip(11)
                    .collect()
            }
        }
    }
}

/// The ticks of a date axis from serial `lo` to `hi` over [`x0`, `x1`]: the finest step whose
/// labels keep 8 px apart (steps finer than the data's smallest `gap` skipped).
#[allow(clippy::too_many_arguments)]
fn time_ticks(
    lo: f64,
    hi: f64,
    gap: f64,
    x0: f64,
    x1: f64,
    size: f64,
    fmt: &str,
    lang: &str,
) -> Vec<(f64, String)> {
    let s = (x1 - x0) / (hi - lo);
    let pos = |t: f64| x0 + (t - lo) * s;
    let mut last: Vec<(f64, String)> = Vec::new();
    for (u, k) in STEPS {
        let d = approx_days(u, k);
        if d < gap * 0.9 || (hi - lo) / d > MAX_TICKS as f64 {
            continue;
        }
        let ts = steps_of(u, k, lo, hi);
        if ts.is_empty() {
            continue;
        }
        let shorts: &[bool] = if matches!(u, Unit::Month | Unit::Year) {
            &[false]
        } else {
            &[false, true]
        };
        for &short in shorts {
            let ticks: Vec<(f64, String)> = ts
                .iter()
                .map(|t| (pos(*t), tick_label(u, *t, fmt, lang, short)))
                .collect();
            let mut widest: f64 = 0.0;
            let mut room = x1 - x0;
            for (i, t) in ticks.iter().enumerate() {
                widest = widest.max(est(&t.1, size));
                if i > 0
                    && let Some(prev) = ticks.get(i - 1)
                {
                    room = room.min(t.0 - prev.0);
                }
            }
            if room >= widest + 8.0 {
                return ticks;
            }
            last = ticks;
        }
    }
    match last.into_iter().next() {
        Some(t) => vec![t],
        None => vec![(x0, day_text(lo, fmt, lang, false))],
    }
}

// ---------------------------------------------------------------------------------------------
// The layout

#[derive(Debug, Clone)]
struct Lp {
    key: f64,
    v: Option<f64>,
    v2: Option<f64>,
    hl: Option<f64>,
    row: usize,
    /// Its value written with its own dynamic format, when one row gives it.
    text: Option<String>,
    /// The point's own value (`v` is its top when stacked).
    own: Option<f64>,
    /// The values of its rows added up, before a share of 100 % is made of it.
    sum: Option<f64>,
    /// Stacked: the top of the series below at this point (0 for the first).
    base: f64,
    /// The note its row gives.
    note: Option<String>,
}

/// A threshold (`side`: shade above or below `v`) or a colour rule (`side`: colour above or
/// below `v`).
struct Rule {
    v: f64,
    side: &'static str,
    color: String,
}

impl Rule {
    /// Whether `v` is on the rule's side of its value.
    fn meets(&self, v: f64) -> bool {
        if self.side == "above" {
            v > self.v
        } else {
            v < self.v
        }
    }
}

/// The thresholds or rules set, suffixes "", "2", "3" (`on(suffix)`: the side set, `None` when
/// off).
fn rules_of(o: &Value, on: &dyn Fn(&str) -> Option<&'static str>, value: &str, color: &str) -> Vec<Rule> {
    let mut out = Vec::new();
    for (i, def) in RULE_COLORS.iter().enumerate() {
        let s = if i == 0 {
            String::new()
        } else {
            (i + 1).to_string()
        };
        if let Some(side) = on(&s) {
            out.push(Rule {
                v: opt_num(o, &format!("{value}{s}"), -1e15, 1e15, 0.0),
                side,
                color: opt_color(o, &format!("{color}{s}"), def),
            });
        }
    }
    out
}

/// A share in percent with `d` decimals: `42%`, `42,5 %` in French, with an ordinary space.
fn pct_text(v: f64, d: u32, lang: &str) -> String {
    visual_words::percent(&local_num(&fmt_fixed(v, d), lang), lang).replace("\u{a0}%", " %")
}

/// A share's decimals: none when it is within 0.05 of a whole number, else one.
fn pct_decimals(v: f64) -> u32 {
    if (v - v.round()).abs() < 0.05 { 0 } else { 1 }
}

/// The places of `xs` half a pixel or more after the one kept before.
fn apart(xs: &[Vec<f64>]) -> HashSet<u64> {
    let mut all: Vec<f64> = xs.iter().flatten().copied().collect();
    all.sort_by(f64::total_cmp);
    let mut last = f64::NEG_INFINITY;
    all.retain(|x| {
        let keep = x - last >= 0.5;
        if keep {
            last = *x;
        }
        keep
    });
    all.into_iter().map(f64::to_bits).collect()
}

fn path_p(points: &[(f64, f64)], stroke: &str, width: f64) -> Prim {
    Prim::Path {
        points: points.iter().map(|(x, y)| (r2(*x), r2(*y))).collect(),
        stroke: stroke.to_string(),
        width: r2(width),
        ink: Ink::Plain,
    }
}

fn add(a: Option<f64>, b: f64) -> Option<f64> {
    Some(a.unwrap_or(0.0) + b)
}

/// Shades between `a` and `b` (per point, `None` breaks a run) over the points' `xs`: each run
/// where `a - b` keeps its sign is one polygon, split where the two cross, in `color_of(sign)`
/// (`None`: not shaded); `signed`: high contrast hatches the two signs apart.
fn shade(
    p: &mut Vec<Prim>,
    xs: &[f64],
    a: &[Option<f64>],
    b: &[Option<f64>],
    sy: &dyn Fn(f64) -> f64,
    color_of: &dyn Fn(i32) -> Option<String>,
    opacity: f64,
    inks: [Ink; 2],
) {
    let mut top: Vec<(f64, f64)> = Vec::new();
    let mut bot: Vec<(f64, f64)> = Vec::new();
    let mut sign = 0;
    let flush = |p: &mut Vec<Prim>, top: &mut Vec<(f64, f64)>, bot: &mut Vec<(f64, f64)>, sign: &mut i32| {
        let c = if *sign != 0 && top.len() >= 2 {
            color_of(*sign)
        } else {
            None
        };
        if let Some(c) = c {
            let mut shape = top.clone();
            shape.extend(bot.iter().rev().copied());
            let m = poly(&shape, &c, opacity);
            let [up, down] = inks;
            p.push(m.inked(if *sign > 0 { up } else { down }));
        }
        top.clear();
        bot.clear();
        *sign = 0;
    };
    let (mut px, mut pa, mut pb) = (0.0, 0.0, 0.0);
    for (i, &x) in xs.iter().enumerate() {
        let (Some(va), Some(vb)) = (a.get(i).copied().flatten(), b.get(i).copied().flatten()) else {
            flush(p, &mut top, &mut bot, &mut sign);
            continue;
        };
        let d = va - vb;
        let s = if d > 0.0 {
            1
        } else if d < 0.0 {
            -1
        } else {
            0
        };
        if !top.is_empty() && s != 0 && sign != 0 && s != sign {
            let d0 = pa - pb;
            let t = d0 / (d0 - d);
            let xc = px + (x - px) * t;
            let yc = sy(pa + (va - pa) * t);
            top.push((xc, yc));
            bot.push((xc, yc));
            flush(p, &mut top, &mut bot, &mut sign);
            top.push((xc, yc));
            bot.push((xc, yc));
        }
        top.push((x, sy(va)));
        bot.push((x, sy(vb)));
        if s != 0 {
            sign = s;
        }
        px = x;
        pa = va;
        pb = vb;
    }
    flush(p, &mut top, &mut bot, &mut sign);
}

/// Draws a stretch of a line, solid or dashed, in its colour or the colour of the rule `ruled`
/// (`pens`: line colour, the rules' colours, width), noting the series' first primitive in `fp`.
fn emit(
    p: &mut Vec<Prim>,
    fp: &mut Option<usize>,
    pp: &[(f64, f64)],
    (dashed, ruled): (bool, Option<usize>),
    pens: (&str, &[String], f64),
    ink: Ink,
) {
    if fp.is_none() {
        *fp = Some(p.len());
    }
    let stroke = ruled.and_then(|r| pens.1.get(r)).map_or(pens.0, String::as_str);
    if dashed {
        dashes(p, pp, stroke, pens.2, 6.0, 4.0);
    } else {
        let ink = match (ink, ruled) {
            (Ink::Dash(n), Some(r)) => Ink::Ruled(n, r),
            _ => ink,
        };
        p.push(path_p(pp, stroke, pens.2).inked(ink));
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Kind {
    Time,
    Number,
    Category,
}

/// A plate of the surface's colour under a word that a line would cross.
fn plate(k: &Look, b: [f64; 4]) -> Prim {
    let mut p = super::rect(b[0] - 1.0, b[1], b[2] - b[0] + 2.0, b[3] - b[1], &k.surface, 0.9);
    if let Prim::Rect { deco, .. } = &mut p {
        deco.rx = 2.0;
        deco.role = "pill";
    }
    p
}

/// The least width of a visual whose series are named at their lines' ends.
const ENDS: f64 = 150.0;
/// The width a category's name is given at least, in its text size: some 14 letters.
const LONG_NAME: f64 = 7.7;

/// Lays out `{rows: [[axis, series, value, value2, note, events]], formats, options, today?}` in a `w`×`h`
/// visual.
pub fn layout(input: &Value, w: f64, h: f64) -> Out {
    let o = options_of(input);
    let mut k = look_of(input);
    let lang = lang_of(input);
    let mut out = Out::default();
    let rows = rows_of(input, MAX_ROWS);
    // the axis: dates, numbers, else categories
    let axis_type = opt_enum(o, "axisType", &["auto", "category"], "auto");
    let (mut any, mut dates, mut nums) = (false, true, true);
    for r in &rows {
        let Some(c) = r.first().filter(|c| !c.is_null()) else {
            continue;
        };
        any = true;
        if c.as_str().and_then(parse_iso).is_none() {
            dates = false;
        }
        if cell_num(Some(c)).is_none() {
            nums = false;
        }
    }
    let kind = if axis_type == "category" || !any {
        Kind::Category
    } else if dates {
        Kind::Time
    } else if nums {
        Kind::Number
    } else {
        Kind::Category
    };
    let mut cats: Vec<String> = Vec::new();
    let mut cat_ix: HashMap<String, usize> = HashMap::new();
    let mut series: Vec<String> = Vec::new();
    let mut ser_ix: HashMap<String, usize> = HashMap::new();
    // stacked: the series past the last place are one, Other
    let stacks = opt_bool(o, "stacked", false);
    let (places, more) = if stacks {
        places_of(rows.iter().map(|r| cell_text(r.get(1))), MAX_SERIES)
    } else {
        (HashMap::new(), 0)
    };
    // (of more rows than are drawn, what the engine says of them all)
    let whole = super::whole_of(input);
    let more = whole::told(whole, "series").filter(|_| stacks).unwrap_or(more);
    let grouped = |place: usize| more > 0 && place + 1 == MAX_SERIES;
    let mut others: Vec<bool> = Vec::new();
    let mut axis_keys: HashSet<u64> = HashSet::new();
    // the series and the points past the limits
    let mut left_series: HashSet<String> = HashSet::new();
    let mut several = false;
    let mut left_points: HashSet<(String, String)> = HashSet::new();
    let mut pts: Vec<Vec<Lp>> = Vec::new();
    let mut key_ix: Vec<HashMap<u64, usize>> = Vec::new();
    let lit = highlighted(input);
    let mut events = Events::default();
    for (i, r) in rows.iter().enumerate() {
        let c = r.first();
        let here = match kind {
            Kind::Time => c.and_then(Value::as_str).and_then(parse_iso).map(Place::Key),
            Kind::Number => cell_num(c).map(Place::Key),
            Kind::Category => Some(Place::Category(cell_text(c))),
        };
        if here.is_some_and(|place| events.read(r, place)) {
            continue;
        }
        let key = match kind {
            Kind::Time => match c.and_then(Value::as_str).and_then(parse_iso) {
                Some(ms) => ms + 0.0,
                None => continue,
            },
            Kind::Number => match cell_num(c) {
                Some(n) => n + 0.0,
                None => continue,
            },
            Kind::Category => {
                let t = cell_text(c);
                match cat_ix.get(&t) {
                    Some(&ci) => ci as f64,
                    None => {
                        if cats.len() >= MAX_POINTS {
                            left_points.insert((cell_text(r.get(1)), t));
                            continue;
                        }
                        cat_ix.insert(t, cats.len());
                        cats.push(cell_label(input, 0, c));
                        (cats.len() - 1) as f64
                    }
                }
            }
        };
        let name = cell_text(r.get(1));
        let point = |name: &str| (name.to_string(), cell_text(c));
        if stacks && !axis_keys.contains(&key.to_bits()) {
            if axis_keys.len() >= MAX_POINTS {
                left_points.insert(point(&name));
                continue;
            }
            axis_keys.insert(key.to_bits());
        }
        let place = whole::series_told(whole, i).or_else(|| places.get(&name).copied());
        let other = place.is_some_and(grouped);
        let sk = if other { "\u{1}".to_string() } else { name.clone() };
        let si = match ser_ix.get(&sk) {
            Some(&si) => si,
            None => {
                if series.len() >= MAX_SERIES {
                    left_series.insert(sk);
                    continue;
                }
                ser_ix.insert(sk, series.len());
                others.push(other);
                series.push(if other {
                    visual_words::word(lang, "Other").to_string()
                } else {
                    cell_label(input, 1, r.get(1))
                });
                pts.push(Vec::new());
                key_ix.push(HashMap::new());
                series.len() - 1
            }
        };
        let (Some(l), Some(ix)) = (pts.get_mut(si), key_ix.get_mut(si)) else {
            continue;
        };
        let pi = match ix.get(&key.to_bits()) {
            Some(&pi) => pi,
            None => {
                if l.len() >= MAX_POINTS {
                    left_points.insert(point(&name));
                    continue;
                }
                ix.insert(key.to_bits(), l.len());
                l.push(Lp {
                    key,
                    v: None,
                    v2: None,
                    hl: None,
                    row: i,
                    text: None,
                    own: None,
                    sum: None,
                    base: 0.0,
                    note: None,
                });
                l.len() - 1
            }
        };
        let Some(q) = l.get_mut(pi) else { continue };
        if let Some(v) = whole::sum_told(whole, i, 0, cell_num(r.get(2))) {
            several |= q.v.is_some();
            // a sum of several rows has no format of its own
            q.text = q.v.is_none().then(|| super::own_text(input, 2, i, v)).flatten();
            q.v = add(q.v, v);
        }
        if let Some(v2) = whole::sum_told(whole, i, 1, cell_num(r.get(3))) {
            q.v2 = add(q.v2, v2);
        }
        if let Some(hv) = hl_num(input, i) {
            q.hl = add(q.hl, hv);
        }
        let note: String = cell_text(r.get(4)).trim().chars().take(200).collect();
        if q.note.is_none() && !note.is_empty() {
            q.note = Some(note);
        }
    }
    out.cuts.add("Series grouped as Other: {0}", more);
    let past = whole::told(whole, "series").filter(|_| !stacks).unwrap_or(0);
    out.cuts.add("Series not drawn: {0}", past.max(left_series.len()));
    let past = whole::told(whole, "left").unwrap_or(0);
    out.cuts
        .add("Points not drawn: {0}", past.saturating_add(left_points.len()));
    let is_other = |si: usize| others.get(si) == Some(&true);
    for l in &mut pts {
        l.sort_by(|a, b| a.key.partial_cmp(&b.key).unwrap_or(Ordering::Equal));
    }
    // stacked: each series' values on the ones before it at the same axis value (rises on the
    // rises, falls under the falls), no second measure; labels keep each point's own value
    let stacked = stacks && pts.len() > 1;
    // stacked to 100 %: each value (and its second value and highlight) as its share of the
    // values' sizes at its axis value
    let percent = stacked && opt_bool(o, "percent", false);
    out.cuts.sums(input, percent || more > 0 || several);
    for q in pts.iter_mut().flatten() {
        q.sum = q.v;
    }
    if percent {
        let mut tot: HashMap<u64, f64> = HashMap::new();
        for q in pts.iter().flatten() {
            if let Some(v) = q.v {
                *tot.entry(q.key.to_bits()).or_insert(0.0) += v.abs();
            }
        }
        for q in pts.iter_mut().flatten() {
            let t = tot.get(&q.key.to_bits()).copied().unwrap_or(0.0);
            let share = |x: Option<f64>| x.map(|x| if t > 0.0 { (x / t) * 100.0 } else { 0.0 });
            q.v = share(q.v);
            q.v2 = share(q.v2);
            q.hl = share(q.hl);
        }
    }
    // the second value stands on the same base as the value, so the band runs between the two
    // inside the series' layer
    let (mut ups, mut downs): (HashMap<u64, f64>, HashMap<u64, f64>) = (HashMap::new(), HashMap::new());
    for q in pts.iter_mut().flatten() {
        q.own = q.v;
        if !stacked {
            continue;
        }
        let Some(v) = q.v else {
            q.v2 = None;
            continue;
        };
        let m = if v >= 0.0 { &mut ups } else { &mut downs };
        let b = m.get(&q.key.to_bits()).copied().unwrap_or(0.0);
        q.base = b;
        q.v = Some(b + v);
        q.v2 = q.v2.map(|v2| b + v2);
        q.hl = q.hl.map(|h| b + h);
        m.insert(q.key.to_bits(), b + v);
    }
    let mut vals: Vec<f64> = Vec::new();
    let mut has_v2 = false;
    let mut count = 0usize;
    for q in pts.iter().flatten() {
        if let Some(v) = q.v {
            vals.push(v);
            count += 1;
        }
        if let Some(v2) = q.v2 {
            vals.push(v2);
            has_v2 = true;
        }
    }
    if count == 0 {
        out.cuts.nothing(false);
        return out;
    }
    // the events, on the values the lines have
    let axis_fmt: String = input
        .get("formats")
        .and_then(|l| l.get(0))
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .take(200)
        .collect();
    let mut places: Vec<f64> = pts.iter().flatten().map(|q| q.key).collect();
    places.sort_by(f64::total_cmp);
    places.dedup();
    let (unread, strays) = events.settle(
        &places,
        (kind == Kind::Category).then_some(&cat_ix),
        kind == Kind::Time,
        &axis_fmt,
        lang,
    );
    out.cuts.add("Events not drawn: {0}", unread);
    out.cuts.add("Events outside the data: {0}", strays);
    let area = opt_bool(o, "area", false);
    let area_opacity = opt_num(o, "areaOpacity", 0.0, 100.0, 25.0) / 100.0;
    let area_fill = opt_color(o, "areaFill", "");
    let line_color = opt_color(o, "lineColor", "");
    let width = opt_num(o, "lineWidth", 0.5, 8.0, k.line_width());
    let markers = opt_bool(o, "markers", false);
    let label_mode = opt_enum(o, "labelMode", &["last", "minmax", "all", "none"], "last");
    let tl = text_in(
        input,
        "labels",
        opt_num(o, "fontSize", 8.0, 20.0, k.value),
        &k.label,
    );
    let font_size = tl.set.size;
    let show_labels = label_mode != "none" && tl.shown(true);
    // the names at the lines' ends leave most of a narrow visual to the lines: the legend names them there
    let end_labels = opt_bool(o, "endLabels", true) && w >= ENDS;
    let tg = text_in(input, "legend", k.name, &k.label);
    let show_legend = tg.shown(opt_bool(o, "showLegend", true));
    let place = legend_place(input, "Top", w, h);
    let legend_top = place != "Bottom";
    let lg_title = legend_title(input, 1);
    let tx = text_in(input, "x", k.tick, &k.text);
    let ty = text_in(input, "y", k.tick, &k.text);
    // the axis titles, drawn when their card's Title switch is on: the fields' names
    let txt = text_in(input, "xTitle", k.tick, &k.text);
    let tyt = text_in(input, "yTitle", k.tick, &k.text);
    let titled = |t: &TextOpts, f: &[usize]| {
        if t.shown(false) && room::titled(h) {
            names_of(input, f)
        } else {
            String::new()
        }
    };
    let (x_title, y_title) = (titled(&txt, &[0]), titled(&tyt, &[2, 3]));
    let (show_x, show_y) = (tx.shown(true), ty.shown(true));
    let band = opt_bool(o, "band", true);
    let band_up = opt_color(o, "bandUp", "#0E9F84");
    let band_down = opt_color(o, "bandDown", "#E23D4F");
    let band_opacity = opt_num(o, "bandOpacity", 5.0, 100.0, 30.0) / 100.0;
    let thresholds = rules_of(
        o,
        &|s| {
            opt_bool(o, &format!("threshold{s}"), false)
                .then(|| opt_enum(o, &format!("thresholdSide{s}"), &["above", "below"], "above"))
        },
        "thresholdValue",
        "thresholdColor",
    );
    let rules = rules_of(
        o,
        &|s| match opt_enum(o, &format!("colorRule{s}"), &["none", "above", "below"], "none") {
            "none" => None,
            m => Some(m),
        },
        "ruleValue",
        "ruleColor",
    );
    let emphasize = opt_text(o, "emphasize", 200);
    let forecast_from = opt_text(o, "forecastFrom", 40);
    let y_zero = opt_bool(o, "yZero", area || stacked);
    for t in &thresholds {
        vals.push(t.v);
    }
    // where a date, a number or a name typed in the format pane is on the axis
    let key_of = |s: &str| match kind {
        Kind::Time => parse_iso(s),
        Kind::Number => bands::number(s),
        Kind::Category => {
            let name = respelled(
                o,
                std::slice::from_ref(&s.to_string()),
                cats.iter().map(String::as_str),
            )
            .pop();
            let at = cats.iter().position(|c| Some(c) == name.as_ref());
            at.map(|i| i as f64)
        }
    };
    let mut spans = Spans::of(o, &key_of);
    vals.extend(spans.values());
    let yd = domain(
        &vals,
        y_zero,
        opt_num_or_none(o, "yStart"),
        opt_num_or_none(o, "yEnd"),
        5.0,
    );
    let max_abs = yd.lo.abs().max(yd.hi.abs());
    let named = !(series.len() == 1 && series.first().is_some_and(String::is_empty));
    // emphasis: one series wider, the others muted
    let story = opt_bool(o, "story", false) && pts.len() > 1;
    // (a series named for the colour in Style is the chosen one too)
    let chosen = if emphasize.is_empty() && story {
        k.focus.clone()
    } else {
        emphasize.clone()
    };
    let hot: Option<usize> = if chosen.is_empty() {
        None
    } else {
        // a name typed in another case is the same series (a measure's name too)
        let name = respelled(
            o,
            std::slice::from_ref(&chosen),
            series.iter().map(String::as_str),
        )
        .pop();
        series.iter().position(|s| Some(s) == name.as_ref())
    };
    // one series in colour, the others in grey: the one named, else the one that changed most
    let valued = |si: usize| pts.get(si).into_iter().flatten().filter(|q| q.own.is_some());
    let most = if story && hot.is_none() {
        let ends: Vec<story::Ends> = (0..pts.len())
            .map(|si| {
                let own = |q: Option<&Lp>| q.and_then(|q| q.own);
                (!is_other(si)).then(|| own(valued(si).next()).zip(own(valued(si).next_back())))?
            })
            .collect();
        story::changed_most(&ends)
    } else {
        None
    };
    let hero = if story { hot.or(most).or(Some(0)) } else { hot };
    // the names stand at the lines' ends
    let at_ends = named && end_labels && show_legend;
    // the same colours as Bold's: one in colour among greys; the series emphasized is that one, unless
    // another is named
    if k.focus.is_empty() {
        k.focus.clone_from(&emphasize);
    }
    let k = match hero {
        Some(at) if story => k.led_at(at, !at_ends),
        _ => k.led_by(series.iter().map(String::as_str)),
    };
    let by_name = Named::of(&k);
    // a series' own colour (`seriesColor1`…), else the line colour of one unnamed series, else
    // the palette's
    let colors: Vec<String> = (0..series.len())
        .map(|i| {
            if is_other(i) && !story {
                return other_ink(&k);
            }
            let def = if !line_color.is_empty() && !named {
                line_color.clone()
            } else {
                k.color(i)
            };
            let own = opt_color(o, &format!("seriesColor{}", i + 1), &def);
            by_name.ink(series.get(i).map_or("", String::as_str), own)
        })
        .collect();
    k.push_card(&mut out.prims, w, h);
    let mut top = PAD;
    // the legend at the left or right takes its column from the plot
    let listed = named && !end_labels && show_legend && !place.is_empty();
    let side = if listed {
        let size = (w, h);
        legend_aside(
            &mut out,
            input,
            &k,
            place,
            &lg_title,
            &series,
            &colors,
            size,
            &tg,
            Key::Line(markers),
            &Ink::Dash,
        )
    } else {
        0.0
    };
    let w = w - side;
    // else its row: at the top, or at the bottom under the x labels
    let legend_row = if listed && side == 0.0 {
        legend_row(&k, &tg)
    } else {
        0.0
    };
    if legend_row > 0.0 && legend_top {
        legend(
            &mut out,
            input,
            &k,
            &lg_title,
            &series,
            &colors,
            PAD,
            PAD + 4.0,
            w - PAD,
            &tg,
            Key::Line(markers),
            &Ink::Dash,
        );
        top = PAD + legend_row;
    }
    let format = super::waterfall::format_at(input, 2);
    let unit = super::unit_of(input, &format, lang);
    let short = |v: f64| unit.short(v, &format, lang);
    // a value as its label writes it
    let written = |v: f64, own: Option<&String>| {
        if percent {
            pct_text(v, pct_decimals(v), lang)
        } else {
            let auto = || own.cloned().unwrap_or_else(|| short(v));
            unit.label(&tl, v, max_abs, lang, auto())
        }
    };
    // which series is in colour, and why when the author named none
    let mut said: Vec<String> = Vec::new();
    if story && !emphasize.is_empty() && hot.is_none() {
        said.push(visual_words::fill(lang, "No series is named {0}", &[&emphasize]));
    }
    if let Some(si) = most
        && let (Some(a), Some(b), Some(name)) = (valued(si).next(), valued(si).next_back(), series.get(si))
    {
        let text = |q: &Lp| written(q.own.unwrap_or(0.0), q.text.as_ref());
        said.push(visual_words::fill(
            lang,
            "{0} changed most: from {1} to {2}",
            &[name, &text(a), &text(b)],
        ));
    }
    let said = fit(&said.join(" · "), k.name, w - 2.0 * PAD);
    let captioned = !said.is_empty() && room::titled(h);
    if captioned {
        out.prims.push(text_w(
            PAD,
            top + k.name / 2.0 + 1.0,
            said,
            k.name,
            &k.label,
            "start",
            0.0,
            600,
        ));
        top += k.name + 8.0;
    }
    top += title_above(&mut out.prims, &k, &y_title, &tyt, top, w);
    // the last values after the names at the lines' ends, those of the lines that reach the end
    let end_key = pts
        .iter()
        .flatten()
        .filter(|q| q.v.is_some())
        .map(|q| q.key)
        .fold(f64::NEG_INFINITY, f64::max);
    let mut tails: Vec<Option<String>> = (0..pts.len())
        .map(|si| {
            let last = valued(si).next_back().filter(|q| q.key == end_key)?;
            (!k.earlier && at_ends && show_labels && label_mode == "last")
                .then(|| written(last.own.unwrap_or(0.0), last.text.as_ref()))
        })
        .collect();
    let ends: Vec<String> = series
        .iter()
        .map(|s| room::name(s, tg.set.size, 110f64.min(w * 0.3)))
        .collect();
    let tail_w = |tails: &[Option<String>], si: usize| match tails.get(si) {
        Some(Some(s)) => est(s, font_size) + 5.0,
        _ => 0.0,
    };
    // the end labels' room
    let mut end_w: f64 = 0.0;
    if at_ends {
        let widest = |tails: &[Option<String>]| {
            let wide = |(si, s): (usize, &String)| est(s, tg.set.size) + tail_w(tails, si);
            ends.iter().enumerate().map(wide).fold(0.0, f64::max)
        };
        // the values stay at their points where they would take too much from the lines
        if widest(&tails) + 20.0 > 130f64.max(w * 0.34) {
            tails.fill(None);
        }
        end_w = widest(&tails);
        end_w = if end_w > 0.0 {
            (end_w + 20.0).min(130f64.max(w * 0.34))
        } else {
            0.0
        };
    }
    let mid = top + events::STRIP / 2.0;
    // (in a low visual the marks stand over the plot's own top)
    if events.any() && room::titled(h) {
        top += events::STRIP;
    }
    top += if show_labels && !(label_mode == "last" && tails.iter().all(Option::is_some)) {
        font_size + 6.0
    } else {
        6.0
    };
    let y_labels: Vec<String> = yd
        .ticks
        .iter()
        .map(|t| {
            if percent {
                pct_text(*t, tick_decimals(yd.step), lang)
            } else {
                unit.tick(&ty, *t, yd.step, max_abs, lang, true)
            }
        })
        .collect();
    let mut lw: f64 = 0.0;
    for l in y_labels.iter().filter(|_| show_y) {
        lw = lw.max(est(l, ty.set.size));
    }
    let x0 = PAD + lw.max(10.0) + 6.0;
    let x1 = w - PAD - if end_w > 0.0 { end_w } else { 4.0 };
    let y0 = top;
    let x_row = if show_x {
        18.0 + (tx.set.size - k.tick).max(0.0)
    } else {
        4.0
    };
    let foot = h - PAD - if legend_top { 0.0 } else { legend_row };
    let y1 = foot - x_row - title_row(&k, &x_title, &txt);
    if x1 - x0 < 20.0 || y1 - y0 < 20.0 {
        return out;
    }
    let sy = |v: f64| y1 - ((v - yd.lo) / (yd.hi - yd.lo)) * (y1 - y0);
    // the x scale
    let (mut lo, mut hi, mut gap) = (0.0, 1.0, 1.0);
    let mut xd: Option<Domain> = None;
    match kind {
        Kind::Time => {
            let mut keys: Vec<f64> = pts.iter().flatten().map(|q| q.key / MS_PER_DAY + EPOCH).collect();
            keys.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
            lo = keys.first().copied().unwrap_or(0.0);
            hi = keys.last().copied().unwrap_or(1.0);
            gap = f64::INFINITY;
            for w2 in keys.windows(2) {
                if let [a, b] = w2
                    && b - a > 1e-9
                {
                    gap = gap.min(b - a);
                }
            }
            if hi.partial_cmp(&lo) != Some(Ordering::Greater) {
                lo -= 1.0;
                hi += 1.0;
            }
            if !gap.is_finite() {
                gap = 1.0;
            }
        }
        Kind::Number => {
            let keys: Vec<f64> = pts.iter().flatten().map(|q| q.key).collect();
            xd = Some(domain(&keys, false, None, None, 5.0));
        }
        Kind::Category => {}
    }
    let n = cats.len();
    let sx = |key: f64| -> f64 {
        match (kind, &xd) {
            (Kind::Time, _) => x0 + ((key / MS_PER_DAY + EPOCH - lo) * (x1 - x0)) / (hi - lo),
            (_, Some(d)) => x0 + ((key - d.lo) / (d.hi - d.lo)) * (x1 - x0),
            _ if n <= 1 => (x0 + x1) / 2.0,
            _ => x0 + (key * (x1 - x0)) / (n - 1) as f64,
        }
    };
    out.chart = Some([x0, y0, x1 - x0, y1 - y0]);
    let p = &mut out.prims;
    // grid, y ticks, x ticks
    plot_back(p, o, x0, y0, x1 - x0, y1 - y0);
    let zoned = spans.fill(p, &k, [x0, y0, x1, y1], &|across, v| {
        if across { sx(v) } else { sy(v) }
    });
    let axis = axis_ink(o, &k);
    let every_y = room::ticks(&yd, y1 - y0, ty.set.size);
    for (i, (t, l)) in yd.ticks.iter().zip(&y_labels).enumerate() {
        let yy = sy(*t);
        grid_line(p, o, &k, x0, yy, x1, yy);
        if show_y && i % every_y == 0 {
            p.push(dressed(
                text(x0 - 4.0, yy, l.clone(), ty.set.size, &k.text, "end"),
                &ty,
            ));
        }
    }
    let xt: Vec<(f64, String)> = match (kind, &xd) {
        (Kind::Time, _) => time_ticks(lo, hi, gap, x0, x1, tx.set.size, &axis_fmt, lang),
        (_, Some(d)) => d
            .ticks
            .iter()
            .map(|t| {
                let s = super::tick_as(*t, super::format_in(input, 0), lang);
                let s = s.unwrap_or_else(|| compact(*t, Some(tick_decimals(d.step)), lang));
                (sx(*t), s)
            })
            .filter(|t| !t.1.is_empty())
            .collect(),
        _ => cats
            .iter()
            .enumerate()
            .map(|(i, c)| (sx(i as f64), c.clone()))
            .collect(),
    };
    let mut widest: f64 = 0.0;
    for t in &xt {
        widest = widest.max(est(&t.1, tx.set.size));
    }
    if kind == Kind::Category {
        // a long name is cut rather than the only one written
        widest = widest.min(LONG_NAME * tx.set.size);
    }
    let room = if xt.len() > 1 {
        (x1 - x0) / (xt.len() - 1) as f64
    } else {
        x1 - x0
    };
    let every = if kind == Kind::Time {
        1
    } else {
        ((widest + 6.0) / room.max(1.0)).ceil().max(1.0) as usize
    };
    let mut end = f64::NEG_INFINITY;
    for (i, (x, l)) in xt.iter().enumerate().filter(|_| show_x) {
        if i % every != 0 {
            continue;
        }
        let s = if kind == Kind::Category {
            let long = (LONG_NAME * tx.set.size).max(room * every as f64 - 4.0);
            room::name(l, tx.set.size, long.min(x1 - x0).max(0.0))
        } else {
            l.clone()
        };
        if s.is_empty() {
            continue;
        }
        // (the first name, moved inside the visual, can reach the second)
        let (mid, half) = (inside(*x, &s, tx.set.size, w), est(&s, tx.set.size) / 2.0);
        if mid - half < end + 2.0 {
            continue;
        }
        end = mid + half;
        p.push(line(*x, y1, *x, y1 + 3.0, &axis, 1.0));
        p.push(dressed(
            text(
                mid,
                y1 + 10.0 + (tx.set.size - k.tick) / 2.0,
                s,
                tx.set.size,
                &k.text,
                "middle",
            ),
            &tx,
        ));
    }
    p.push(line(x0, y1, x1, y1, &axis, 1.0));
    title_below(p, &k, &x_title, &txt, x0, x1, foot);
    if legend_row > 0.0 && !legend_top {
        legend(
            &mut out,
            input,
            &k,
            &lg_title,
            &series,
            &colors,
            PAD,
            legend_foot(&k, &tg, h),
            w - PAD,
            &tg,
            Key::Line(markers),
            &Ink::Dash,
        );
    }
    let p = &mut out.prims;
    // the forecast cutoff (dates only, inside the data's range)
    let mut cutoff: Option<f64> = None;
    if kind == Kind::Time && !forecast_from.is_empty() {
        let ms = if forecast_from == "today" {
            input
                .get("today")
                .and_then(Value::as_f64)
                .filter(|x| x.is_finite())
        } else {
            parse_iso(&forecast_from)
        };
        if let Some(ms) = ms {
            let sr = ms / MS_PER_DAY + EPOCH;
            if sr > lo && sr <= hi {
                cutoff = Some(sx(ms));
            }
        }
    }
    let xs: Vec<Vec<f64>> = pts
        .iter()
        .map(|l| l.iter().map(|q| sx(q.key)).collect())
        .collect();
    let empty: Vec<f64> = Vec::new();
    let xs_of = |si: usize| xs.get(si).unwrap_or(&empty);
    let color_of = |si: usize| colors.get(si).cloned().unwrap_or_else(|| k.color(0));
    // without colours, the series that tells the story is the solid line
    let dash = |si: usize| match hero.filter(|_| story) {
        Some(h) if h == si => Ink::Dash(0),
        Some(h) if si < h => Ink::Dash(si + 1),
        _ => Ink::Dash(si),
    };
    // what the words keep clear of: the lines, then the words themselves
    let mut clear = Clear::default();
    for (si, l) in pts.iter().enumerate() {
        for second in [false, true] {
            let mut run: Vec<(f64, f64)> = Vec::new();
            for (q, x) in l.iter().zip(xs_of(si)) {
                match if second { q.v2 } else { q.v } {
                    Some(v) => run.push((*x, sy(v))),
                    None => clear.line(si, &std::mem::take(&mut run)),
                }
            }
            clear.line(si, &run);
        }
        for (q, x) in l.iter().zip(xs_of(si)).filter(|_| markers) {
            if let Some(v) = q.v {
                clear.mark([x - 4.0, sy(v) - 4.0, x + 4.0, sy(v) + 4.0]);
            }
        }
    }
    // what happened, behind the lines
    let mut hits: Vec<(i64, usize, Value)> = Vec::new();
    events.draw(
        p,
        &mut hits,
        &mut out.events,
        &mut clear,
        pts.len(),
        (&k, input, lang),
        &sx,
        [x0, y0, x1, y1],
        mid,
    );
    // shading beyond the threshold and between the two measures
    for (i, t) in thresholds.iter().enumerate() {
        for (si, l) in pts.iter().enumerate() {
            let a: Vec<Option<f64>> = l.iter().map(|q| q.v).collect();
            let b: Vec<Option<f64>> = l.iter().map(|_| Some(t.v)).collect();
            let above = t.side == "above";
            let tc = t.color.clone();
            shade(
                p,
                xs_of(si),
                &a,
                &b,
                &sy,
                &|s| (if above { s > 0 } else { s < 0 }).then(|| tc.clone()),
                0.25,
                [Ink::Veil(5 + i); 2],
            );
        }
    }
    if has_v2 && band {
        for (si, l) in pts.iter().enumerate() {
            let a: Vec<Option<f64>> = l.iter().map(|q| q.v).collect();
            let b: Vec<Option<f64>> = l.iter().map(|q| q.v2).collect();
            shade(
                p,
                xs_of(si),
                &a,
                &b,
                &sy,
                &|s| Some(if s > 0 { band_up.clone() } else { band_down.clone() }),
                band_opacity,
                [Ink::Veil(1), Ink::Veil(2)],
            );
        }
    }
    // areas, under each run of the line
    let base = sy(0f64.max(yd.lo).min(yd.hi));
    if area {
        for (si, l) in pts.iter().enumerate() {
            let fill = if area_fill.is_empty() {
                color_of(si)
            } else {
                area_fill.clone()
            };
            let mut run: Vec<(f64, f64)> = Vec::new();
            // stacked: down to the series below, else to zero
            let mut low: Vec<(f64, f64)> = Vec::new();
            let flush = |p: &mut Vec<Prim>, run: &mut Vec<(f64, f64)>, low: &mut Vec<(f64, f64)>| {
                if let (true, Some(&first), Some(&last)) = (run.len() >= 2, run.first(), run.last()) {
                    let mut shape = run.clone();
                    if stacked {
                        shape.extend(low.iter().rev());
                    } else {
                        shape.push((last.0, base));
                        shape.push((first.0, base));
                    }
                    let m = poly(&shape, &fill, area_opacity).marked(crate::identity::Mark::Area);
                    p.push(if lit { dim(m) } else { m }.inked(Ink::Veil(if pts.len() > 1 {
                        si % 4 + 1
                    } else {
                        0
                    })));
                }
                run.clear();
                low.clear();
            };
            for (i, q) in l.iter().enumerate() {
                match q.v {
                    None => flush(p, &mut run, &mut low),
                    Some(v) => {
                        let x = xs_of(si).get(i).copied().unwrap_or(x0);
                        run.push((x, sy(v)));
                        low.push((x, sy(q.base.max(yd.lo).min(yd.hi))));
                    }
                }
            }
            flush(p, &mut run, &mut low);
        }
    }
    // the second measure's lines
    if has_v2 {
        for (si, l) in pts.iter().enumerate() {
            let c = mix(&color_of(si), &k.surface, 0.45);
            let wd = (width * 0.6).max(1.0);
            let mut run: Vec<(f64, f64)> = Vec::new();
            for (i, q) in l.iter().enumerate() {
                match q.v2 {
                    None => {
                        if run.len() >= 2 {
                            p.push(path_p(&run, &c, wd).inked(dash(si)));
                        }
                        run.clear();
                    }
                    Some(v2) => run.push((xs_of(si).get(i).copied().unwrap_or(x0), sy(v2))),
                }
            }
            if run.len() >= 2 {
                p.push(path_p(&run, &c, wd).inked(dash(si)));
            }
        }
    }
    // the lines: runs of points with a value, split where the rule or the forecast changes
    let mut first_prim: Vec<Option<usize>> = vec![None; pts.len()];
    // the line in colour over the grey ones
    let mut order: Vec<usize> = (0..pts.len()).collect();
    if story {
        order.sort_by_key(|si| hero == Some(*si));
    }
    for si in order {
        let Some(l) = pts.get(si) else { continue };
        let muted = lit || (!story && hot.is_some_and(|h| h != si));
        let t = if lit { 0.6 } else { 0.55 };
        let base_c = color_of(si);
        let c = if muted {
            mix(&base_c, &k.surface, t)
        } else {
            base_c.clone()
        };
        let wd = match hero {
            Some(h) if h == si => width * if story { 1.4 } else { 1.6 },
            Some(_) => (width * 0.7).max(1.0),
            None => width,
        };
        let rcs: Vec<String> = rules
            .iter()
            .map(|r| {
                if muted {
                    mix(&r.color, &k.surface, t)
                } else {
                    r.color.clone()
                }
            })
            .collect();
        let xsi = xs_of(si);
        let mut fp: Option<usize> = None;
        let pens = (c.as_str(), rcs.as_slice(), wd);
        let mut runs: Vec<Vec<usize>> = Vec::new();
        let mut run: Vec<usize> = Vec::new();
        for (i, q) in l.iter().enumerate() {
            if q.v.is_none() {
                runs.push(std::mem::take(&mut run));
            } else {
                run.push(i);
            }
        }
        runs.push(run);
        for run in runs {
            if let [only] = run.as_slice()
                && let Some(v) = l.get(*only).and_then(|q| q.v)
                && !markers
            {
                if fp.is_none() {
                    fp = Some(p.len());
                }
                p.push(circle(
                    xsi.get(*only).copied().unwrap_or(x0),
                    sy(v),
                    wd / 2.0 + 1.5,
                    &c,
                    1.0,
                ));
            }
            let mut cur: Vec<(f64, f64)> = Vec::new();
            let (mut cur_dashed, mut cur_ruled) = (false, None);
            for pair in run.windows(2) {
                let [a, b] = pair else { continue };
                let (Some(&ax), Some(&bx)) = (xsi.get(*a), xsi.get(*b)) else {
                    continue;
                };
                let (Some(va), Some(vb)) = (l.get(*a).and_then(|q| q.v), l.get(*b).and_then(|q| q.v)) else {
                    continue;
                };
                let mut ts: Vec<f64> = vec![0.0, 1.0];
                if let Some(cx) = cutoff
                    && ax < cx
                    && bx > cx
                {
                    ts.push((cx - ax) / (bx - ax));
                }
                for r in &rules {
                    if (va - r.v) * (vb - r.v) < 0.0 {
                        ts.push((r.v - va) / (vb - va));
                    }
                }
                ts.sort_by(|x, y| x.partial_cmp(y).unwrap_or(Ordering::Equal));
                for tw in ts.windows(2) {
                    let [ta, tb] = tw else { continue };
                    let (ta, tb) = (*ta, *tb);
                    if tb.partial_cmp(&ta) != Some(Ordering::Greater) {
                        continue;
                    }
                    let tm = (ta + tb) / 2.0;
                    let dashed = cutoff.is_some_and(|cx| ax + (bx - ax) * tm >= cx);
                    let mv = va + (vb - va) * tm;
                    // the first rule the stretch's middle meets
                    let ruled = rules.iter().position(|r| r.meets(mv));
                    let pa = (ax + (bx - ax) * ta, sy(va + (vb - va) * ta));
                    let pb = (ax + (bx - ax) * tb, sy(va + (vb - va) * tb));
                    if !cur.is_empty() && (dashed != cur_dashed || ruled != cur_ruled) {
                        emit(p, &mut fp, &cur, (cur_dashed, cur_ruled), pens, dash(si));
                        cur.clear();
                    }
                    if cur.is_empty() {
                        cur.push(pa);
                        cur_dashed = dashed;
                        cur_ruled = ruled;
                    }
                    cur.push(pb);
                }
            }
            if cur.len() >= 2 {
                emit(p, &mut fp, &cur, (cur_dashed, cur_ruled), pens, dash(si));
            }
        }
        if let Some(slot) = first_prim.get_mut(si) {
            *slot = fp;
        }
        // another visual's selection: the highlighted parts over the muted line
        // (a lone highlighted point is a dot, as a lone point of the line is)
        if lit {
            let hflush = |p: &mut Vec<Prim>, hr: &mut Vec<(f64, f64)>| {
                if hr.len() >= 2 {
                    p.push(path_p(hr, &base_c, wd).inked(dash(si)));
                } else if let [(x, y)] = hr.as_slice()
                    && !markers
                {
                    p.push(circle(*x, *y, wd / 2.0 + 1.5, &base_c, 1.0));
                }
                hr.clear();
            };
            let mut hr: Vec<(f64, f64)> = Vec::new();
            for (i, q) in l.iter().enumerate() {
                match (q.hl, q.v) {
                    (Some(hv), Some(_)) => hr.push((xsi.get(i).copied().unwrap_or(x0), sy(hv))),
                    _ => hflush(p, &mut hr),
                }
            }
            hflush(p, &mut hr);
        }
    }
    for t in thresholds.iter().filter(|t| t.v >= yd.lo && t.v <= yd.hi) {
        let ty = sy(t.v);
        dashes(p, &[(x0, ty), (x1, ty)], &t.color, 1.5, 6.0, 4.0);
        let s = if percent {
            pct_text(t.v, pct_decimals(t.v), lang)
        } else {
            short(t.v)
        };
        if k.earlier {
            p.push(text(
                x1 - 2.0,
                (ty - 8.0).max(y0 + 4.0),
                s,
                k.tick,
                &k.text,
                "end",
            ));
            continue;
        }
        // at the right over its line, else where no line crosses it
        let (wd, half) = (est(&s, k.tick), k.tick / 2.0);
        let (over, under) = ((ty - 8.0).max(y0 + 4.0), (ty + 8.0).min(y1 - half));
        let box_at = |(x, y): (f64, f64)| [x - wd - 1.0, y - half, x + 1.0, y + half];
        let (first, third) = (x1 - 2.0, (x1 - x0) / 3.0);
        let places = [first, x0 + wd + 4.0, first - third, first - 2.0 * third]
            .map(|x| [(x, over), (x, under)])
            .concat();
        let place = places.iter().find(|q| clear.free(&box_at(**q)));
        let (x, y) = place.copied().unwrap_or((first, over));
        let b = box_at((x, y));
        // (on a plate: the shading may be under it)
        p.push(plate(&k, b));
        clear.mark(b);
        p.push(text(x, y, s, k.tick, &k.text, "end"));
    }
    let unsaid = bands::span_names(p, &k, &zoned, &mut clear);
    if let Some(cx) = cutoff {
        let ink = opt_color(o, "forecastColor", &k.axis);
        dashes(p, &[(cx, y0), (cx, y1)], &ink, 1.0, 4.0, 3.0);
        if k.earlier {
            let s = fit(visual_words::word(lang, "Forecast"), k.tick, x1 - cx - 6.0);
            if !s.is_empty() {
                p.push(text(cx + 4.0, y0 + 6.0, s, k.tick, &k.text, "start"));
            }
        }
        // whole at the right of its line, else at the left, where no line crosses it when it can
        let s = visual_words::word(lang, "Forecast");
        let (wd, half) = (est(s, k.tick), k.tick / 2.0);
        let box_at = |(right, y): (bool, f64)| {
            let a = if right { cx + 4.0 } else { cx - 4.0 - wd };
            [a - 1.0, y - half, a + wd + 1.0, y + half]
        };
        let places: Vec<(bool, f64)> = [
            (true, y0 + 6.0),
            (false, y0 + 6.0),
            (true, y1 - 8.0),
            (false, y1 - 8.0),
        ]
        .into_iter()
        .filter(|(right, _)| {
            if *right {
                !k.earlier && cx + 4.0 + wd <= x1 + 1.0
            } else {
                !k.earlier && cx - 4.0 - wd >= x0
            }
        })
        .collect();
        let place = places
            .iter()
            .find(|q| clear.free(&box_at(**q)))
            .or(places.first());
        if let Some(&(right, y)) = place {
            let b = box_at((right, y));
            if !clear.uncrossed(&b, None) {
                p.push(plate(&k, b));
            }
            clear.mark(b);
            let (x, anchor) = if right {
                (cx + 4.0, "start")
            } else {
                (cx - 4.0, "end")
            };
            p.push(text(x, y, s.to_string(), k.tick, &k.text, anchor));
        }
    }
    // the points' targets: markers (or invisible ones), else each line
    let hit_points = count <= MAX_HIT_POINTS;
    // a curve alone shows the point its identity makes stand out
    let spot = match pts.as_slice() {
        [l] if !markers && hit_points => {
            crate::identity::spot(&k, &l.iter().map(|q| q.v).collect::<Vec<_>>())
        }
        _ => None,
    };
    out.plot = Some((x0, y0, x1 - x0, y1 - y0));
    if !hit_points {
        // what the pointer reads between them: one category every half pixel is enough
        let seen = apart(&xs);
        for (si, l) in pts.iter().enumerate() {
            for (i, q) in l.iter().enumerate() {
                let (Some(v), Some(x)) = (q.v, xs_of(si).get(i).filter(|x| seen.contains(&x.to_bits())))
                else {
                    continue;
                };
                let mut hit = json!({"row": q.row, "prim": 0, "series": si, "point": i});
                if is_other(si) {
                    hit["other"] = json!(true);
                    hit["value"] = json!(q.sum);
                }
                out.near.push(super::Near {
                    x: x - x0,
                    y: sy(v) - y0,
                    color: color_of(si),
                    hit,
                });
            }
        }
    }
    for (si, l) in pts.iter().enumerate() {
        if !hit_points {
            if let (Some(Some(fp)), Some(q)) = (first_prim.get(si), l.first()) {
                let row = if is_other(si) { -1 } else { q.row as i64 };
                hits.push((row, *fp, json!({"series": si, "line": true})));
            }
            continue;
        }
        for (i, q) in l.iter().enumerate() {
            let Some(v) = q.v else { continue };
            let x = xs_of(si).get(i).copied().unwrap_or(x0);
            let y = sy(v);
            let c = color_of(si);
            let m = if markers {
                k.dot(x, y, (width + 1.0).max(3.0), &c, 1.0)
            } else if spot == Some(i) {
                k.dot(x, y, (width + 2.0).max(5.0), &c, 1.0)
            } else {
                circle(x, y, 4.0, &c, 0.0)
            };
            let fade = lit && q.hl.is_none();
            let mut extra = json!({"series": si, "point": i});
            if fade {
                extra["fade"] = json!(true);
            }
            if is_other(si) {
                // several series' values: no row's own
                extra["other"] = json!(true);
                extra["value"] = json!(q.sum);
            }
            hits.push((q.row as i64, p.len(), extra));
            p.push(if fade { dim(m) } else { m });
        }
    }
    // value labels: the series' own order, one that would run into a label written goes under its
    // point, or is left out
    if show_labels {
        let mut boxes: Vec<[f64; 4]> = Vec::new();
        // from a point to its label
        let gap = k.since(
            match (markers, spot) {
                (true, _) => 12.0,
                (_, Some(_)) => 15.0,
                _ => 9.0,
            },
            7.0,
        );
        // the lines' ends: no label lies over another line's
        let dots: Vec<(usize, [f64; 4])> = pts
            .iter()
            .enumerate()
            .filter_map(|(si, l)| {
                let i = l.iter().rposition(|q| q.v.is_some())?;
                let (x, y) = (*xs_of(si).get(i)?, sy(l.get(i)?.v?));
                Some((si, [x - 2.0, y - 2.0, x + 2.0, y + 2.0]))
            })
            .collect();
        for (si, l) in pts.iter().enumerate() {
            let (mut last, mut lo2, mut hi2): (Option<usize>, Option<usize>, Option<usize>) =
                (None, None, None);
            let mut nv = 0;
            let val = |i: Option<usize>| i.and_then(|i| l.get(i)).and_then(|q| q.own);
            for (i, q) in l.iter().enumerate() {
                let Some(v) = q.own else { continue };
                nv += 1;
                last = Some(i);
                if val(lo2).is_none_or(|m| v < m) {
                    lo2 = Some(i);
                }
                if val(hi2).is_none_or(|m| v > m) {
                    hi2 = Some(i);
                }
            }
            let mut at: Vec<(usize, char)> = Vec::new();
            match label_mode {
                // (written after its name, where that has room)
                "last" if tails.get(si).is_some_and(Option::is_some) => {}
                "last" => at.extend(last.map(|i| (i, 'n'))),
                "minmax" => {
                    if let Some(hi2) = hi2 {
                        at.push((hi2, 'n'));
                        if let Some(lo2) = lo2.filter(|l| *l != hi2) {
                            at.push((lo2, 's'));
                        }
                    }
                }
                _ if nv <= MAX_ALL_LABELS => {
                    at.extend(
                        l.iter()
                            .enumerate()
                            .filter(|(_, q)| q.v.is_some())
                            .map(|(i, _)| (i, 'n')),
                    );
                }
                _ => {}
            }
            for (i, side) in at {
                let (Some(v), Some(top)) = (val(Some(i)), l.get(i).and_then(|q| q.v)) else {
                    continue;
                };
                let s = written(v, l.get(i).and_then(|q| q.text.as_ref()));
                let half = est(&s, font_size) / 2.0 + if k.pills { 5.0 } else { 0.0 };
                // clear of the names at the lines' ends
                let edge = if end_w > 0.0 { x1 + 3.0 } else { w };
                let from = if show_y { x0 - 3.0 } else { 0.0 };
                let x = xs_of(si)
                    .get(i)
                    .copied()
                    .unwrap_or(x0)
                    .min(edge - half)
                    .max(from + half);
                let tall = font_size / 2.0 + if k.pills { 3.0 } else { 0.0 };
                let away = gap + tall - 5.0;
                // (a value beyond another line would be read as that line's)
                let px = xs_of(si).get(i).copied().unwrap_or(x);
                let stem = |b: &[f64; 4]| {
                    let (from, to) = if b[3] < sy(top) {
                        (b[3], sy(top) - 1.0)
                    } else {
                        (sy(top) + 1.0, b[1])
                    };
                    [px - 1.0, from.min(to), px + 1.0, to.max(from)]
                };
                let free = |side: char, crossed: u8| {
                    let y = sy(top) + if side == 'n' { -away } else { away };
                    let b = [x - half, y - tall, x + half, y + tall];
                    let clear = !boxes.iter().any(|q| super::scatter::meets(&b, q))
                        && !dots.iter().any(|(o, q)| *o != si && super::scatter::meets(&b, q))
                        && match crossed {
                            0 => clear.free(&b),
                            1 => clear.open(&b) && clear.uncrossed(&b, Some(si)),
                            _ => true,
                        }
                        && (k.earlier || clear.uncrossed(&stem(&b), Some(si)));
                    (clear && (side == 'n' || b[3] <= y1)).then_some((side, b))
                };
                // on a side no line crosses, when there is one
                let other = if side == 'n' { 's' } else { 'n' };
                // else on its own line, else anywhere
                let found = (k.since(0, 2)..3).find_map(|crossed| {
                    let (side, b) = free(side, crossed).or_else(|| free(other, crossed))?;
                    Some((side, b, crossed))
                });
                let Some((side, b, crossed)) = found else { continue };
                if crossed > 0 && !k.pills && !k.earlier {
                    p.push(plate(&k, b));
                }
                boxes.push(b);
                clear.mark(b);
                let at2 = k.value_label(p, x, sy(top), s, side, gap, font_size);
                if let Some(q) = p.get_mut(at2) {
                    *q = dressed(q.clone(), &tl);
                }
            }
        }
    }
    // the series' names at the end of their lines, never one over another: those without room are counted
    let mut unnamed = 0;
    if at_ends && end_w > 0.0 {
        let mut ends2: Vec<(usize, f64, f64)> = Vec::new();
        for (si, l) in pts.iter().enumerate() {
            if let Some((i, v)) = l.iter().enumerate().rev().find_map(|(i, q)| Some((i, q.v?))) {
                ends2.push((si, sy(v), sy(v)));
                if story && hero == Some(si) {
                    let x = xs_of(si).get(i).copied().unwrap_or(x1);
                    p.push(k.dot(x, sy(v), 4.5, &color_of(si), 1.0));
                    clear.mark([x - 5.0, sy(v) - 5.0, x + 5.0, sy(v) + 5.0]);
                }
            }
        }
        let has_tail = tails.iter().any(Option::is_some);
        let gap_y = if has_tail {
            tg.set.size.max(font_size)
        } else {
            tg.set.size
        } + 3.0;
        let floor = if captioned || events.any() {
            y0
        } else {
            tg.set.size / 2.0 + 1.0
        };
        let places = (((y1 - floor) / gap_y).floor().max(0.0) as usize) + 1;
        if ends2.len() > places && !k.earlier {
            // the series in colour first, then the largest last values
            let last = |si: usize| valued(si).next_back().and_then(|q| q.own).unwrap_or(0.0).abs();
            ends2.sort_by(|a, b| {
                (hero == Some(b.0))
                    .cmp(&(hero == Some(a.0)))
                    .then(last(b.0).total_cmp(&last(a.0)))
                    .then(a.0.cmp(&b.0))
            });
            unnamed = ends2.len() - places;
            ends2.truncate(places);
        }
        ends2.sort_by(|a, b| {
            a.1.partial_cmp(&b.1)
                .unwrap_or(Ordering::Equal)
                .then(a.0.cmp(&b.0))
        });
        let mut low = k.since(floor, f64::NEG_INFINITY);
        for e in &mut ends2 {
            e.1 = e.1.max(low);
            low = e.1 + gap_y;
        }
        let mut high = y1;
        for e in ends2.iter_mut().rev() {
            e.1 = e.1.min(high);
            high = e.1 - gap_y;
        }
        for (si, yy, at) in ends2 {
            let yy = k.since(yy, yy.max(floor));
            let tail = tails.get(si).cloned().flatten();
            let s = fit(
                ends.get(si).map_or("", String::as_str),
                tg.set.size,
                w - x1 - 16.0 - tail_w(&tails, si),
            );
            let c = color_of(si);
            let main = story && hero == Some(si);
            if !s.is_empty() || tail.is_some() {
                if story {
                    // a thin line to a name moved away from its line's end
                    p.push(line(
                        x1 + if main { 5.0 } else { 1.0 },
                        at,
                        x1 + 12.0,
                        yy,
                        &c,
                        1.0,
                    ));
                } else {
                    p.push(circle(x1 + 8.0, yy, 3.5, &c, 1.0));
                }
            }
            let (ink, weight) = match (story, main) {
                (false, _) => (k.label.to_string(), 600),
                (true, true) if contrast(&c, &k.surface) >= 4.5 => (c, 700),
                (true, true) => (k.label.to_string(), 700),
                (true, false) => (k.text.to_string(), 400),
            };
            let x = x1 + 15.0;
            let wide = est(&s, tg.set.size) * crate::identity::wider(&k, "names");
            if !s.is_empty() {
                p.push(dressed(
                    text_w(x, yy, s, tg.set.size, &ink, "start", 0.0, weight),
                    &tg,
                ));
            }
            if let Some(t) = tail {
                let x = x + if wide > 0.0 { wide + 5.0 } else { 0.0 };
                p.push(dressed(
                    text_w(x, yy, t, font_size, &ink, "start", 0.0, k.value_weight()),
                    &tl,
                ));
            }
        }
    }
    // the notes: the author's on the series in colour, the field's on their own points
    let mut notes: Vec<Note> = Vec::new();
    let mut outside = 0;
    let of = hero.unwrap_or(0);
    for n in story::typed(o) {
        let key = key_of(&n.at);
        // the nearest point of the series, for a date between two
        let l: Vec<&Lp> = pts
            .get(of)
            .into_iter()
            .flatten()
            .filter(|q| q.v.is_some())
            .collect();
        let range = l.first().map(|q| q.key).zip(l.last().map(|q| q.key));
        let near = key
            .zip(range)
            .filter(|(key, (a, b))| key >= a && key <= b)
            .and_then(|(key, _)| {
                l.iter()
                    .min_by(|a, b| (a.key - key).abs().total_cmp(&(b.key - key).abs()))
                    .filter(|q| kind != Kind::Category || q.key == key)
            });
        match near {
            Some(q) => notes.push(Note {
                x: sx(q.key),
                y: sy(q.v.unwrap_or(0.0)),
                of,
                text: n.text,
                color: color_of(of),
            }),
            None => outside += 1,
        }
    }
    let typed = notes.len();
    for (si, l) in pts.iter().enumerate() {
        for q in l {
            let Some(text) = &q.note else { continue };
            match q.v {
                Some(v) => notes.push(Note {
                    x: sx(q.key),
                    y: sy(v),
                    of: si,
                    text: text.clone(),
                    color: color_of(si),
                }),
                None => outside += 1,
            }
        }
    }
    if let Some(l) = notes.get_mut(typed..) {
        l.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.of.cmp(&b.of)));
    }
    let unwritten = story::write_notes(p, &k, &notes, &mut clear, [x0, y0, x1, y1]);
    out.cuts.add("Zones not drawn: {0}", spans.left);
    out.cuts.add("Names not written: {0}", unnamed + unsaid);
    out.cuts.add("Notes not written: {0}", unwritten);
    out.cuts.add("Notes outside the data: {0}", outside);
    for (row, prim, extra) in hits {
        out.hit_at(row, prim, extra);
    }
    out
}

/// Records the plot `area` of a drawn Line / Area+ so that any height of it reads the point nearest in x (G332,
/// [`crate::hover`]): the axis value as the head, then each series' value there. Its points are `out`'s hits, one
/// target each, which takes its stop; past [`MAX_HIT_POINTS`] they are `out.near`, and a target is a whole line.
pub(super) fn stops(
    cv: &mut crate::canvas::Canvas,
    (kind, input, out): (&str, &Value, &Out),
    area: (f64, f64, f64, f64),
    targets: &mut [crate::own_hits::Target],
    ds: &crate::data::Dataset,
    ctx: &crate::data::Ctx<'_>,
) {
    use crate::hover::{LINE, LinePoint};
    use crate::own_hits::role_col;
    let kinds = (role_col(ds, "axis").is_some(), role_col(ds, "series").is_some());
    let wide = (area.0 as f32, area.1 as f32, area.2 as f32, area.3 as f32);
    if !out.near.is_empty() {
        let read = Out {
            hits: out.near.iter().map(|q| q.hit.clone()).collect(),
            ..Out::default()
        };
        let read = super::row_targets(kind, input, &read, ds, ctx);
        let points = out.near.iter().enumerate().filter_map(|(of, q)| {
            Some(LinePoint {
                x: (area.0 + q.x) as f32,
                y: (area.1 + q.y) as f32,
                color: crate::canvas::Rgb::from_value(&json!(q.color))?,
                of,
            })
        });
        let plot = u32::try_from(cv.plots.len()).ok();
        let tip = |of: usize| read.get(of).map_or(&[][..], |t| t.tip.as_slice());
        crate::hover::record_points(cv, ctx, wide, points.collect(), &tip, kinds);
        for t in targets.iter_mut().filter(|t| t.event.is_none()) {
            t.stop = plot.map(|p| (p, LINE));
        }
        return;
    }
    // (a mark of events is over the plot, not a point of a line)
    let points = targets.iter().enumerate().filter(|(_, t)| t.event.is_none());
    let points: Vec<LinePoint> = points
        .filter_map(|(of, t)| {
            let (x, y, color) = mark_at(out.prims.get(*t.prims.first()?)?)?;
            Some(LinePoint { x, y, color, of })
        })
        .collect();
    let tip = |of: usize| targets.get(of).map_or(&[][..], |t| t.tip.as_slice());
    let at = crate::hover::record_points(cv, ctx, wide, points, &tip, kinds);
    for (of, stop) in at {
        if let Some(t) = targets.get_mut(of) {
            t.stop = Some(stop);
        }
    }
}

/// A point's mark: its centre and its colour.
fn mark_at(p: &Prim) -> Option<(f32, f32, crate::canvas::Rgb)> {
    let fill = match p {
        Prim::Circle { fill, .. } | Prim::Rect { fill, .. } | Prim::Poly { fill, .. } => fill,
        _ => return None,
    };
    let (x, y, w, h) = crate::own_hits::shapes_of(p).first()?.bounds();
    let color = crate::canvas::Rgb::from_value(&json!(fill))?;
    Some((x + w / 2.0, y + h / 2.0, color))
}
