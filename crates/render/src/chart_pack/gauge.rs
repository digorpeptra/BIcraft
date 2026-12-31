//! BIcraft Gauge / KPI+ (docs/formats/chart-pack.md "Gauge / KPI+"): one value against its
//! range (minimum, up to three thresholds, maximum, each from a role or the format pane), the
//! range drawn as free colour bands, a target marker and the variance from the target or the
//! previous value, in four styles: a radial arc, a linear bullet, a KPI card, or the trend over its
//! usual range (bounds given, or found from the earlier values). With a trend
//! field the value is the latest point's and a sparkline of every point runs along the foot.
//! Values are written with their field's format string. Drawn with BIcraft's look
//! (docs/formats/visual-look.md). The Rust twin of `crates/engine/src/chart_pack/gauge.ts`.

use std::f64::consts::PI;

use serde_json::{Value, json};

use super::table::BAR;
use super::waterfall::{fmt_num, format_at, pct_text, signed};
use super::{
    Out, PAD, axis_ink, cell_label, cell_num, circle, est, fit, highlighted, hl_num, lang_of, line, look_of,
    opt_bool, opt_color, opt_num, options_of, poly, rect, rows_of, styled_line, text, text_in,
};
use crate::data::{Ctx, Dataset};
use crate::direction::Kept;
use crate::inks::Ink;
use crate::item_scroll::{Reader, View};
use crate::look::{Look, dim, mix, part, text_w};
use crate::own_hits::{Target, num_text, role_col, tip_line, word};
use crate::spec::{Prim, TextOpts, domain, dressed, inside, r2, unit_text};
use crate::visual_words;

/// Most rows (trend points) read.
pub use crate::cuts::MAX_ROWS;
/// Most sparkline points drawn as dots (each a data point); beyond, only the latest.
pub const MAX_DOTS: usize = 60;
/// Values beyond this size are not read.
pub const MAX_ABS: f64 = 1e15;
/// Most small multiples in view at once (a gauge each); the others scroll.
pub const MAX_CELLS: usize = 36;
/// The input cell of the `multiples` role.
const MULTIPLES: usize = 9;
/// The space between two small multiples.
const GAP: f64 = 8.0;
/// The least width of a small multiple.
const LEAST_W: f64 = 64.0;
/// The band colours' bases, worst to best (drawn softened unless a band colour is set).
pub const BAND_BASES: [&str; 4] = ["#D64545", "#E0A100", "#2E9E5B", "#1C7A45"];
/// The bases each band count takes, worst to best.
const BAND_PICKS: [&[usize]; 4] = [&[0], &[0, 2], &[0, 1, 2], &[0, 1, 2, 3]];
const GOOD: [&str; 2] = ["#137A3F", "#5BD08A"];
const BAD: [&str; 2] = ["#C0392B", "#FF7B6E"];
/// The fewest earlier values a usual range is found from, and how many standard deviations it
/// reaches on each side of their average.
const EARLIER: usize = 5;
const DEVIATIONS: f64 = 2.0;
const NO_TREND: &str = "The usual range needs a field in Trend.";
const TOO_FEW: &str = "Too few earlier values to find a usual range: give its bounds.";

struct Pt {
    row: usize,
    v: f64,
    label: String,
}

fn num_of(v: Option<&Value>) -> Option<f64> {
    cell_num(v).filter(|n| n.abs() <= MAX_ABS)
}

/// Format string `f` with the commas right after a section's last decimal placeholder moved
/// before its decimal point (`$#,0.00,,"M"` → `$#,0,,.00"M"`): read as scaling commas, ÷1000
/// each, as before the point. Quoted and escaped text and scientific sections stay as they are.
/// The twin of `scaleCommas` in `crates/engine/src/visual_runtime/format.ts`.
pub fn scale_commas(f: &str) -> String {
    // each character, and whether it is outside quotes and escapes
    let mut sec: Vec<(char, bool)> = Vec::new();
    let mut out = String::new();
    let (mut quoted, mut esc) = (false, false);
    for c in f.chars() {
        if esc || quoted {
            quoted = quoted && c != '"';
            esc = false;
            sec.push((c, false));
            continue;
        }
        match c {
            '"' => quoted = true,
            '\\' => esc = true,
            ';' => {
                out.push_str(&scale_section(&sec));
                out.push(';');
                sec.clear();
                continue;
            }
            _ => {}
        }
        sec.push((c, c != '"' && c != '\\'));
    }
    out.push_str(&scale_section(&sec));
    out
}

fn scale_section(sec: &[(char, bool)]) -> String {
    let text = |r: Option<&[(char, bool)]>| r.unwrap_or(&[]).iter().map(|(c, _)| *c).collect::<String>();
    let dot = sec.iter().position(|&(c, p)| p && c == '.');
    let last = sec.iter().rposition(|&(c, p)| p && (c == '0' || c == '#'));
    let sci = sec.iter().any(|&(c, p)| p && (c == 'E' || c == 'e'));
    let (Some(d), Some(l)) = (dot, last) else {
        return text(Some(sec));
    };
    let n = sec
        .get(l + 1..)
        .map_or(0, |r| r.iter().take_while(|&&(c, p)| p && c == ',').count());
    if sci || l < d || n == 0 {
        return text(Some(sec));
    }
    format!(
        "{}{}{}{}",
        text(sec.get(..d)),
        ",".repeat(n),
        text(sec.get(d..=l)),
        text(sec.get(l + 1 + n..))
    )
}

/// `v` written with the whole format string `f`, as BIcraft's DAX `FORMAT` reads it
/// (`bicraft_locale::vb`: scaling commas, quoted and escaped text, sections), after
/// [`scale_commas`], grouped with the culture's display separator; `None` without a format string
/// or for one `FORMAT` refuses.
pub(crate) fn full_format(v: f64, f: &str, loc: &crate::fmt::Locale) -> Option<String> {
    let g: String = f.chars().take(200).collect();
    if g.trim().is_empty() || !v.is_finite() {
        return None;
    }
    let s = bicraft_locale::vb::format(
        bicraft_locale::vb::Value::Number(v),
        &scale_commas(g.trim()),
        loc.culture,
    )?;
    let vb = loc.culture.group;
    Some(match loc.group {
        Some(g) if g != vb => s.replace(vb, &g.to_string()),
        _ => s,
    })
}

/// A value of the gauge written with its field's format string ([`full_format`]); without one,
/// or with one `FORMAT` refuses, as the pack writes numbers.
fn fmt_value(v: f64, f: &str, lang: &str) -> String {
    let loc = crate::fmt::Locale::new(visual_words::culture_of(lang).name);
    full_format(v, f, &loc).unwrap_or_else(|| fmt_num(v, f, lang))
}

/// sin and cos of `t` in [0, π] by their series (the same arithmetic as the TypeScript, so both
/// drawers agree to the last bit).
pub fn sin_cos(t: f64) -> (f64, f64) {
    let mut x = t;
    let mut flip = false;
    if x > PI / 2.0 {
        x = PI - x;
        flip = true;
    }
    let x2 = x * x;
    let s = x
        * (1.0
            - (x2 / 6.0)
                * (1.0
                    - (x2 / 20.0)
                        * (1.0
                            - (x2 / 42.0)
                                * (1.0
                                    - (x2 / 72.0)
                                        * (1.0
                                            - (x2 / 110.0) * (1.0 - (x2 / 156.0) * (1.0 - x2 / 210.0)))))));
    let c = 1.0
        - (x2 / 2.0)
            * (1.0
                - (x2 / 12.0)
                    * (1.0
                        - (x2 / 30.0)
                            * (1.0
                                - (x2 / 56.0)
                                    * (1.0 - (x2 / 90.0) * (1.0 - (x2 / 132.0) * (1.0 - x2 / 182.0))))));
    (s, if flip { -c } else { c })
}

/// A ring sector of the half-circle gauge from fraction `f0` to `f1` (0 at the left end, 1 at
/// the right), between radii `r0` and `r1`.
#[allow(clippy::too_many_arguments)]
fn arc(cx: f64, cy: f64, r0: f64, r1: f64, f0: f64, f1: f64, fill: &str) -> Prim {
    let segs = (48.0 * (f1 - f0)).ceil().clamp(2.0, 48.0) as usize;
    let at = |r: f64, i: usize| {
        let (s, c) = sin_cos(PI * (1.0 - (f0 + ((f1 - f0) * i as f64) / segs as f64)));
        (cx + r * c, cy - r * s)
    };
    let mut pts: Vec<(f64, f64)> = (0..=segs).map(|i| at(r1, i)).collect();
    pts.extend((0..=segs).rev().map(|i| at(r0, i)));
    poly(&pts, fill, 1.0)
}

/// What every style draws from.
struct G {
    pts: Vec<Pt>,
    row: usize,
    val: f64,
    target: Option<f64>,
    min: f64,
    max: f64,
    edges: Vec<f64>,
    bands: Vec<String>,
    value_fill: String,
    target_fill: String,
    target_w: f64,
    /// The inks the format pane can set: the needle, the threshold ticks, the secondary texts
    /// (minimum, maximum, thresholds, trend axis, reference), the trend line and its axis.
    needle_ink: String,
    tick_ink: String,
    scale_ink: String,
    trend_ink: String,
    axis_ink: String,
    val_text: String,
    /// The Data labels card's settings of the value, and its size when set (else each style's
    /// own).
    tl: TextOpts,
    /// The scale's texts (minimum, maximum, thresholds) and the KPI card's reference line: their
    /// cards' font, size and colour, by default the tick size and `scale_ink`.
    st: TextOpts,
    rt: TextOpts,
    vs_own: Option<f64>,
    min_text: String,
    max_text: String,
    /// The variance line (empty without a target or previous value) and its ink.
    var_text: String,
    /// The variance line with less and less of it, for the arc's narrow middle: the whole line,
    /// then without its words (`-8 (-10.0%)`), then the difference alone.
    var_texts: Vec<String>,
    var_ink: String,
    ref_text: String,
    reference: Option<f64>,
    ref_kind: &'static str,
    /// The highlighted part of the value (`None`: none).
    hv: Option<f64>,
    lit: bool,
    /// The thresholds inside the range (the bands' inner edges) and their texts.
    ticks: Vec<(f64, String)>,
    /// The value's format string, for the scale and the usual range.
    scale_f: String,
    /// The inks of better and of worse than the reference.
    judged: [String; 2],
    /// The sparkline's lowest and highest values and their texts (its axis).
    spark_lo: (f64, String),
    spark_hi: (f64, String),
}

impl G {
    fn frac(&self, v: f64) -> f64 {
        ((v - self.min) / (self.max - self.min)).clamp(0.0, 1.0)
    }

    fn value_hit(&self) -> Value {
        json!({"part": "value", "value": self.val, "target": self.target, "ref": self.reference,
               "refKind": self.ref_kind, "min": self.min, "max": self.max})
    }
}

/// Bold's bands behind the one colour: greys from the lowest band up, lighter one by one.
fn staged_band(k: &Look, j: usize) -> Option<String> {
    k.staged()
        .then(|| mix(&k.label, &k.surface, 0.76 + 0.06 * j.min(3) as f64))
}

/// A text card of the gauge's (`<prefix>Family`, `<prefix>Size`, `<prefix>Color`) over `size`
/// and `ink`.
fn label_opts(o: &Value, prefix: &str, size: f64, ink: &str) -> TextOpts {
    let at = |k: &str| o.get(format!("{prefix}{k}")).cloned().unwrap_or(Value::Null);
    let t = json!({"t": {"family": at("Family"), "size": at("Size"), "color": at("Color")}});
    crate::spec::text_opts(&t, "t", size, ink)
}

/// The difference `diff` of two percentages in points (`-8 pts`): in percent it would read as the
/// relative change. `None` when format `f` writes no percentage.
fn points_text(diff: f64, f: &str, lang: &str) -> Option<String> {
    let s = signed(diff, fmt_value(diff, f, lang));
    let n = s.trim_end().strip_suffix('%')?.trim_end();
    Some(visual_words::fill(lang, "{0} pts", &[n]))
}

fn prepare(input: &Value, k: &Look, keep: &[usize]) -> Option<G> {
    let o = options_of(input);
    let lang = lang_of(input);
    // the value's text: the Data labels card (its size -1 when not set)
    let tl = text_in(input, "labels", -1.0, &k.label);
    let rows = rows_of(input, MAX_ROWS);
    let pts: Vec<Pt> = keep
        .iter()
        .filter_map(|&i| {
            let r = rows.get(i)?;
            num_of(r.get(1)).map(|v| Pt {
                row: i,
                v,
                label: cell_label(input, 0, r.first()),
            })
        })
        .collect();
    let cur = pts.last()?;
    let r = rows.get(cur.row)?;
    let val = cur.v;
    let at = |c: usize, key: &str| num_of(r.get(c)).or_else(|| num_of(o.get(key)));
    let target = at(2, "target");
    let given: Vec<f64> = (0..3)
        .filter_map(|j| at(5 + j, &format!("threshold{}", j + 1)))
        .collect();
    // from zero, or from under the value and its target when one is below it
    let min = at(3, "min").unwrap_or_else(|| {
        let mut vals = vec![val];
        vals.extend(target);
        if vals.iter().any(|v| *v < 0.0) {
            domain(&vals, true, None, None, 4.0).lo
        } else {
            0.0
        }
    });
    let max = match at(4, "max") {
        Some(m) if m > min => m,
        _ => {
            let mut vals = vec![min, val];
            vals.extend(&given);
            vals.extend(target);
            let hi = if min < 0.0 && at(3, "min").is_none() {
                domain(&vals, true, None, None, 4.0).hi
            } else {
                domain(&vals, false, Some(min), None, 4.0).hi
            };
            if hi > min { hi } else { min + 1.0 }
        }
    };
    let mut ts: Vec<f64> = given.into_iter().filter(|t| *t > min && *t < max).collect();
    ts.sort_by(f64::total_cmp);
    let mut edges = vec![min];
    for t in ts {
        if edges.last() != Some(&t) {
            edges.push(t);
        }
    }
    edges.push(max);
    let nb = edges.len() - 1;
    let lower = opt_bool(o, "lowerIsBetter", false);
    let picks = BAND_PICKS.get(nb.clamp(1, 4) - 1).copied().unwrap_or(&[0]);
    let bases: Vec<&str> = (0..nb)
        .map(|j| {
            let i = if lower { nb - 1 - j } else { j };
            BAND_BASES
                .get(picks.get(i).copied().unwrap_or(0))
                .copied()
                .unwrap_or(BAND_BASES[0])
        })
        .collect();
    let bands: Vec<String> = bases
        .iter()
        .enumerate()
        .map(|(j, b)| {
            let def = if nb == 1 {
                k.empty.to_string()
            } else {
                staged_band(k, j).unwrap_or_else(|| mix(b, &k.surface, 0.62))
            };
            opt_color(o, &format!("band{}", j + 1), &def)
        })
        .collect();
    // a colour from a measure on the gauge's row, else the option's
    let mut value_fill = super::fill_at(input, "colors.value", cur.row as i64)
        .unwrap_or_else(|| opt_color(o, "valueFill", &k.color(0)));
    if opt_bool(o, "valueByBand", false) && nb > 1 {
        let mut j = 0;
        while j < nb - 1 && edges.get(j + 1).is_some_and(|e| val >= *e) {
            j += 1;
        }
        value_fill = if o.get(format!("band{}", j + 1)).is_some_and(Value::is_string) {
            bands.get(j).cloned().unwrap_or_default()
        } else {
            bases.get(j).map(|b| (*b).to_string()).unwrap_or_default()
        };
    }
    // each value's own format, dynamic, else its field's; the scale and the difference keep the
    // value's field's
    let cell_f = |i: usize, row: usize| {
        super::own_format(input, i, row).map_or_else(|| format_at(input, i), str::to_string)
    };
    let scale_f = format_at(input, 1);
    let or_scale = |f: String| if f.is_empty() { scale_f.clone() } else { f };
    let before = pts.len().checked_sub(2).and_then(|i| pts.get(i));
    let prev = num_of(r.get(8)).or_else(|| before.map(|p| p.v));
    let want_prev = o.get("compareTo").and_then(Value::as_str) == Some("previous");
    let (reference, ref_kind) = match (want_prev, prev, target) {
        (true, Some(p), _) => (Some(p), "previous"),
        (_, _, Some(t)) => (Some(t), "target"),
        (_, Some(p), None) => (Some(p), "previous"),
        _ => (None, ""),
    };
    let f = cell_f(1, cur.row);
    let ref_f = match (ref_kind, num_of(r.get(8))) {
        ("previous", Some(_)) => or_scale(cell_f(8, cur.row)),
        ("previous", None) => cell_f(1, before.map_or(cur.row, |p| p.row)),
        _ => or_scale(cell_f(2, cur.row)),
    };
    let (mut var_text, mut var_ink, mut ref_text) = (String::new(), k.label.to_string(), String::new());
    let mut var_texts = Vec::new();
    if let Some(rf) = reference {
        let diff = val - rf;
        let points = points_text(diff, &scale_f, lang).filter(|_| !k.earlier);
        let in_points = points.is_some();
        let diff_text = points.unwrap_or_else(|| signed(diff, fmt_value(diff, &scale_f, lang)));
        var_text = diff_text.clone();
        if rf != 0.0 && !in_points {
            var_text.push_str(&format!(" ({})", pct_text(diff / rf.abs(), lang)));
        }
        let bare = var_text.clone();
        let versus = if ref_kind == "target" {
            "{0} vs target"
        } else {
            "{0} vs previous"
        };
        var_text = visual_words::fill(lang, versus, &[&bare]);
        let good = if lower { diff <= 0.0 } else { diff >= 0.0 };
        let i = usize::from(k.night);
        // a colour from a measure on the gauge's row, else the option's
        let fx_key = if good { "colors.good" } else { "colors.bad" };
        var_ink = match super::fill_at(input, fx_key, cur.row as i64) {
            Some(c) => c,
            None => opt_color(
                o,
                if good { "goodColor" } else { "badColor" },
                (if good { GOOD } else { BAD })[i],
            ),
        };
        let named = if ref_kind == "target" {
            "Target: {0}"
        } else {
            "Previous: {0}"
        };
        ref_text = visual_words::fill(lang, named, &[&fmt_value(rf, &ref_f, lang)]);
        var_texts = vec![var_text.clone(), bare, diff_text];
    }
    let lit = highlighted(input);
    let row = cur.row;
    let ticks: Vec<(f64, String)> = edges
        .get(1..edges.len().saturating_sub(1))
        .unwrap_or(&[])
        .iter()
        .map(|t| (*t, fmt_value(*t, &scale_f, lang)))
        .collect();
    let lo = pts.iter().map(|p| p.v).fold(f64::INFINITY, f64::min);
    let hi = pts.iter().map(|p| p.v).fold(f64::NEG_INFINITY, f64::max);
    let trend_ink = opt_color(o, "trendColor", &value_fill);
    let i = usize::from(k.night);
    let judged = [
        opt_color(o, "goodColor", GOOD[i]),
        opt_color(o, "badColor", BAD[i]),
    ];
    let scale_ink = opt_color(o, "scaleColor", &k.text);
    Some(G {
        ticks,
        spark_lo: (lo, fmt_value(lo, &scale_f, lang)),
        spark_hi: (hi, fmt_value(hi, &scale_f, lang)),
        row,
        val,
        target,
        min,
        max,
        edges,
        bands,
        value_fill,
        target_fill: opt_color(o, "targetFill", &k.label),
        target_w: opt_num(o, "targetWidth", 1.0, 10.0, k.target_width()),
        needle_ink: opt_color(o, "needleColor", &k.label),
        tick_ink: opt_color(o, "tickColor", &k.text),
        st: label_opts(o, "scaleLabel", k.tick, &scale_ink),
        rt: label_opts(o, "targetLabel", k.tick, &scale_ink),
        scale_ink,
        trend_ink,
        axis_ink: axis_ink(o, k),
        val_text: if tl.shown(true) {
            unit_text(&tl, val, val.abs(), lang, fmt_value(val, &f, lang))
        } else {
            String::new()
        },
        vs_own: (tl.set.size > 0.0).then_some(tl.set.size),
        tl,
        min_text: fmt_value(min, &scale_f, lang),
        max_text: fmt_value(max, &scale_f, lang),
        scale_f,
        judged,
        var_text,
        var_texts,
        var_ink,
        ref_text,
        reference,
        ref_kind,
        hv: if lit { part(val, hl_num(input, row)) } else { None },
        lit,
        pts,
    })
}

/// The trend's sparkline in the box (`x0`, `y0`)–(`x1`, `y1`): a line through every point, each
/// a dot (only the latest past [`MAX_DOTS`] points).
#[allow(clippy::too_many_arguments)]
fn spark(out: &mut Out, k: &Look, g: &G, input: &Value, x0: f64, y0: f64, x1: f64, y1: f64) {
    let n = g.pts.len();
    let (lo, hi) = (g.spark_lo.0, g.spark_hi.0);
    let mut x0 = x0;
    // the axis (option `trendAxis`): the highest and lowest values left of a vertical line, when
    // the box is two text lines tall and the texts take at most a third of its width
    let size = k.tick - 1.0;
    let aw = est(&g.spark_lo.1, size).max(est(&g.spark_hi.1, size));
    if opt_bool(options_of(input), "trendAxis", false) && y1 - y0 >= 2.0 * size && aw + 6.0 <= (x1 - x0) / 3.0
    {
        let ax = x0 + aw + 3.0;
        out.prims.push(line(ax, y0, ax, y1, &g.axis_ink, 1.0));
        if hi > lo {
            out.prims.push(text(
                x0 + aw,
                y0 + size / 2.0,
                g.spark_hi.1.clone(),
                size,
                &g.scale_ink,
                "end",
            ));
            out.prims.push(text(
                x0 + aw,
                y1 - size / 2.0,
                g.spark_lo.1.clone(),
                size,
                &g.scale_ink,
                "end",
            ));
        } else {
            out.prims.push(text(
                x0 + aw,
                (y0 + y1) / 2.0,
                g.spark_hi.1.clone(),
                size,
                &g.scale_ink,
                "end",
            ));
        }
        x0 = ax + 4.0;
    }
    let xs = |i: usize| {
        if n == 1 {
            (x0 + x1) / 2.0
        } else {
            x0 + ((x1 - x0) * i as f64) / (n - 1) as f64
        }
    };
    let ys = |v: f64| {
        if hi > lo {
            y1 - ((v - lo) / (hi - lo)) * (y1 - y0)
        } else {
            (y0 + y1) / 2.0
        }
    };
    let lw = k.line_width();
    for (i, w) in g.pts.windows(2).enumerate() {
        if let [a, b] = w {
            out.prims
                .push(line(xs(i), ys(a.v), xs(i + 1), ys(b.v), &g.trend_ink, lw));
        }
    }
    let from = if n <= MAX_DOTS { 0 } else { n - 1 };
    for (i, q) in g.pts.iter().enumerate().skip(from) {
        out.hit(
            q.row as i64,
            json!({"part": "point", "value": q.v, "label": q.label}),
        );
        let r = if i == n - 1 { 3.5 } else { 2.5 };
        let d = k.dot(xs(i), ys(q.v), r, &g.trend_ink, 1.0);
        let faded = g.lit && part(q.v, hl_num(input, q.row)).is_none();
        out.prims.push(if faded { dim(d) } else { d });
    }
}

/// Where a ray from (`cx`, `cy`) along (`dx`, `dy`) leaves the boxes it crosses (`(x0, y0, x1,
/// y1)` each): the largest exit distance, 0 when it crosses none.
fn ray_exit(cx: f64, cy: f64, dx: f64, dy: f64, boxes: &[(f64, f64, f64, f64)]) -> f64 {
    let slab = |p: f64, d: f64, a: f64, b: f64| -> Option<(f64, f64)> {
        if d.abs() < 1e-12 {
            return (a <= p && p <= b).then_some((f64::NEG_INFINITY, f64::INFINITY));
        }
        let (t1, t2) = ((a - p) / d, (b - p) / d);
        Some((t1.min(t2), t1.max(t2)))
    };
    let mut far: f64 = 0.0;
    for &(x0, y0, x1, y1) in boxes {
        let (Some(sx), Some(sy)) = (slab(cx, dx, x0, x1), slab(cy, dy, y0, y1)) else {
            continue;
        };
        let (t0, t1) = (sx.0.max(sy.0).max(0.0), sx.1.min(sy.1));
        if t1 >= t0 {
            far = far.max(t1);
        }
    }
    far
}

fn arc_style(out: &mut Out, k: &Look, g: &G, input: &Value, trend: bool, w: f64, h: f64) {
    let o = options_of(input);
    let ss = g.st.set.size;
    let trend_h = if trend && h >= 120.0 {
        (h * 0.22).min(40.0)
    } else {
        0.0
    };
    let ah = h - 2.0 * PAD - if trend_h > 0.0 { trend_h + 6.0 } else { 0.0 } - (ss + 6.0);
    let mut big_r = ((w - 2.0 * PAD) / 2.0 - 4.0).min(ah - 4.0);
    // threshold ticks (option `thresholdTicks`): their values outside the ring take room around
    // it when the ring keeps a radius of 16 px or more, else the ticks go without their values
    let ticks = opt_bool(o, "thresholdTicks", false) && !g.ticks.is_empty();
    let side = g.ticks.iter().map(|t| est(&t.1, ss)).fold(0.0, f64::max) + 6.0;
    let top = ss + 6.0;
    let with_r = ((w - 2.0 * PAD) / 2.0 - 4.0 - side).min(ah - 4.0 - top);
    let tick_texts = ticks && with_r >= 16.0;
    if tick_texts {
        big_r = with_r;
    }
    if big_r.is_nan() || big_r < 16.0 {
        let vs = g.vs_own.unwrap_or_else(|| (h * 0.3).clamp(10.0, 28.0));
        let vs = whole_size(g, vs, w - 2.0 * PAD);
        let s = whole_text(g, vs, w - 2.0 * PAD);
        if !s.is_empty() {
            out.hit(g.row as i64, g.value_hit());
            out.prims.push(dressed(
                text_w(w / 2.0, h / 2.0, s, vs, &k.label, "middle", 0.0, 700),
                &g.tl,
            ));
        }
        return;
    }
    // the dial is read clockwise in every language: from right to left it is not turned
    let dial = out.prims.len();
    let cx = w / 2.0;
    let cy = PAD + 4.0 + if tick_texts { top } else { 0.0 } + big_r;
    // for a presentation the value fills the whole ring
    let thick = big_r * if k.staged() { 0.36 } else { 0.26 };
    let margin = if k.staged() { 0.0 } else { 0.2 };
    for (j, fill) in g.bands.iter().enumerate() {
        let (Some(a), Some(b)) = (g.edges.get(j), g.edges.get(j + 1)) else {
            continue;
        };
        out.prims
            .push(arc(cx, cy, big_r - thick, big_r, g.frac(*a), g.frac(*b), fill));
    }
    let fv = g.frac(g.val);
    let r0 = big_r - thick * (1.0 - margin);
    let r1 = big_r - thick * margin;
    if fv > 0.0 {
        out.hit(g.row as i64, g.value_hit());
        let a = arc(cx, cy, r0, r1, 0.0, fv, &g.value_fill).marked(crate::identity::Mark::Block);
        out.prims.push(if g.lit { dim(a) } else { a });
        if let Some(hv) = g.hv {
            let fh = g.frac(hv);
            if fh > 0.0 {
                out.hit(g.row as i64, g.value_hit());
                out.prims
                    .push(arc(cx, cy, r0, r1, 0.0, fh, &g.value_fill).marked(crate::identity::Mark::Block));
            }
        }
    }
    if ticks {
        // a tick across the band at each threshold, its value outside the ring (left out when
        // it would meet one placed before)
        let mut placed: Vec<(f64, f64, f64, f64)> = Vec::new();
        for (t, label) in &g.ticks {
            let (s, c) = sin_cos(PI * (1.0 - g.frac(*t)));
            let (a, b) = (big_r - thick, big_r + 4.0);
            out.prims.push(line(
                cx + a * c,
                cy - a * s,
                cx + b * c,
                cy - b * s,
                &g.tick_ink,
                1.5,
            ));
            if !tick_texts {
                continue;
            }
            let tw = est(label, ss);
            let px = cx + (big_r + 6.0) * c + c * tw / 2.0;
            let py = cy - (big_r + 6.0) * s - s * ss / 2.0;
            let bx = (px - tw / 2.0, py - ss / 2.0, px + tw / 2.0, py + ss / 2.0);
            if placed
                .iter()
                .any(|p| bx.0 < p.2 && p.0 < bx.2 && bx.1 < p.3 && p.1 < bx.3)
            {
                continue;
            }
            placed.push(bx);
            out.prims.push(dressed(
                text(px, py, label.clone(), ss, &g.scale_ink, "middle"),
                &g.st,
            ));
        }
    }
    if let Some(t) = g.target {
        let (s, c) = sin_cos(PI * (1.0 - g.frac(t)));
        let a = big_r - thick - 3.0;
        let b = big_r + 3.0;
        out.hit(g.row as i64, json!({"part": "target", "value": t}));
        out.prims.push(line(
            cx + a * c,
            cy - a * s,
            cx + b * c,
            cy - b * s,
            &g.target_fill,
            g.target_w,
        ));
    }
    let ly = cy + 4.0 + ss / 2.0;
    let min_x = inside(cx - big_r + thick / 2.0, &g.min_text, ss, w);
    let max_x = inside(cx + big_r - thick / 2.0, &g.max_text, ss, w);
    let inner = big_r - thick;
    let vs = g.vs_own.unwrap_or_else(|| {
        if k.staged() {
            (big_r * 0.38).clamp(12.0, 64.0)
        } else {
            (big_r * 0.3).clamp(12.0, 40.0)
        }
    });
    let vs = whole_size(g, vs, 2.0 * inner - 8.0);
    let vy = cy - inner * 0.35;
    let s = whole_text(g, vs, 2.0 * inner - 8.0);
    // the variance under the value: the most of it that fits whole inside the ring, and between
    // the minimum and the maximum when it reaches their line, at the name size, else the tick size
    let gap = (cx - min_x - est(&g.min_text, ss) / 2.0).min(max_x - est(&g.max_text, ss) / 2.0 - cx);
    let var_y = |size: f64| vy + vs / 2.0 + 3.0 + size / 2.0;
    let room = |size: f64| {
        let r = 2.0 * inner - 8.0;
        if var_y(size) + size / 2.0 > ly - ss / 2.0 {
            r.min(2.0 * gap - 8.0)
        } else {
            r
        }
    };
    let pick = g
        .var_texts
        .iter()
        .flat_map(|t| [(t, k.name), (t, k.tick)])
        .find(|(t, size)| !t.is_empty() && est(t, *size) <= room(*size));
    if opt_bool(o, "needle", false) {
        // the needle (option `needle`): from the middle, or from past the value and variance
        // texts when they are in its way, to the band, at the value
        let mut boxes = Vec::new();
        if !s.is_empty() {
            let sw = est(&s, vs) / 2.0;
            boxes.push((cx - sw, vy - vs / 2.0, cx + sw, vy + vs / 2.0));
        }
        if let Some((v, size)) = pick {
            let (vw, y) = (est(v, size) / 2.0, var_y(size));
            boxes.push((cx - vw, y - size / 2.0, cx + vw, y + size / 2.0));
        }
        let (sn, cs) = sin_cos(PI * (1.0 - fv));
        let from = ray_exit(cx, cy, cs, -sn, &boxes);
        let hw = (big_r * 0.035).clamp(2.0, 6.0);
        let from = if from > 0.0 { from + hw + 2.0 } else { 0.0 };
        let to = big_r - 1.0;
        if to - from >= 6.0 {
            let (bx, by) = (cx + from * cs, cy - from * sn);
            let pts = [
                (bx + hw * sn, by + hw * cs),
                (cx + to * cs, cy - to * sn),
                (bx - hw * sn, by - hw * cs),
            ];
            let faded = g.lit && g.hv.is_none();
            out.hit(g.row as i64, g.value_hit());
            let p = poly(&pts, &g.needle_ink, 1.0);
            out.prims.push(if faded { dim(p) } else { p });
            let hub = circle(bx, by, hw, &g.needle_ink, 1.0);
            out.prims.push(if faded { dim(hub) } else { hub });
        }
    }
    out.prims.push(dressed(
        text(min_x, ly, g.min_text.clone(), ss, &g.scale_ink, "middle"),
        &g.st,
    ));
    out.prims.push(dressed(
        text(max_x, ly, g.max_text.clone(), ss, &g.scale_ink, "middle"),
        &g.st,
    ));
    if !s.is_empty() {
        out.hit(g.row as i64, g.value_hit());
        out.prims.push(dressed(
            text_w(cx, vy, s, vs, &k.label, "middle", 0.0, 700),
            &g.tl,
        ));
    }
    // the target's number between the minimum and the maximum
    let reads = !k.earlier
        && g.ref_kind == "target"
        && est(&g.ref_text, ss) <= 2.0 * gap - 12.0
        && pick.is_none_or(|(_, size)| var_y(size) + size / 2.0 + 1.0 <= ly - ss / 2.0);
    if reads {
        out.prims.push(dressed(
            text(cx, ly, g.ref_text.clone(), ss, &g.scale_ink, "middle"),
            &g.rt,
        ));
    }
    if let Some((v, size)) = pick {
        out.prims.push(text_w(
            cx,
            var_y(size),
            v.clone(),
            size,
            &g.var_ink,
            "middle",
            0.0,
            600,
        ));
    }
    out.kept.push(Kept {
        from: dial,
        to: out.prims.len(),
        cx,
    });
    if trend_h > 0.0 {
        spark(
            out,
            k,
            g,
            input,
            PAD + 4.0,
            h - PAD - trend_h,
            w - PAD - 4.0,
            h - PAD - 4.0,
        );
    }
}

fn bullet_style(out: &mut Out, k: &Look, g: &G, input: &Value, trend: bool, w: f64, h: f64) {
    let ss = g.st.set.size;
    let vs = g.vs_own.unwrap_or_else(|| {
        if k.staged() {
            (h * 0.28).clamp(12.0, 44.0)
        } else {
            (h * 0.2).clamp(12.0, 30.0)
        }
    });
    let vs = whole_size(g, vs, (w - 2.0 * PAD) * 0.6);
    let trend_h = if trend && h >= 120.0 {
        (h * 0.22).min(36.0)
    } else {
        0.0
    };
    let avail = h - (PAD + vs + 10.0) - PAD - (ss + 8.0) - if trend_h > 0.0 { trend_h + 6.0 } else { 0.0 };
    let bh = avail.clamp(0.0, 40.0);
    // the bar and its texts in the middle of a visual higher than they are
    let over = if trend_h > 0.0 || k.earlier {
        0.0
    } else {
        ((avail - bh) / 2.0).max(0.0)
    };
    let hy = over + PAD + vs / 2.0 + 2.0;
    let s = whole_text(g, vs, (w - 2.0 * PAD) * 0.6);
    let room = w - 2.0 * PAD - est(&s, vs) - 12.0;
    if !s.is_empty() {
        out.hit(g.row as i64, g.value_hit());
        out.prims.push(dressed(
            text_w(PAD + 2.0, hy, s, vs, &k.label, "start", 0.0, 700),
            &g.tl,
        ));
    }
    let v = whole_variance(g, k.name, room);
    if !v.is_empty() {
        out.prims
            .push(text_w(w - PAD - 2.0, hy, v, k.name, &g.var_ink, "end", 0.0, 600));
    }
    let by0 = over + PAD + vs + 10.0;
    let bx0 = PAD + 2.0;
    let bx1 = w - PAD - 2.0;
    let bw = bx1 - bx0;
    if bh >= 6.0 && bw >= 20.0 {
        let x_of = |x: f64| bx0 + g.frac(x) * bw;
        let nb = g.bands.len();
        for (j, fill) in g.bands.iter().enumerate() {
            let (Some(e0), Some(e1)) = (g.edges.get(j), g.edges.get(j + 1)) else {
                continue;
            };
            let a = x_of(*e0);
            let sq = if nb == 1 {
                ""
            } else if j == 0 {
                "r"
            } else if j == nb - 1 {
                "l"
            } else {
                "x"
            };
            out.prims.push(k.band(a, by0, x_of(*e1) - a, bh, fill, sq));
        }
        let vh = bh * if k.staged() { 0.6 } else { 0.42 };
        let vy = by0 + (bh - vh) / 2.0;
        let fv = g.frac(g.val);
        if fv > 0.0 {
            out.hit(g.row as i64, g.value_hit());
            let m = k.bar(bx0, vy, fv * bw, vh, &g.value_fill, "l");
            out.prims.push(if g.lit { dim(m) } else { m });
            if let Some(hv) = g.hv
                && g.frac(hv) > 0.0
            {
                out.hit(g.row as i64, g.value_hit());
                out.prims
                    .push(k.bar(bx0, vy, g.frac(hv) * bw, vh, &g.value_fill, "l"));
            }
        }
        if let Some(t) = g.target {
            let tx = x_of(t);
            out.hit(g.row as i64, json!({"part": "target", "value": t}));
            out.prims.push(line(
                tx,
                by0 - 3.0,
                tx,
                by0 + bh + 3.0,
                &g.target_fill,
                g.target_w,
            ));
        }
        let ly = by0 + bh + 4.0 + ss / 2.0;
        out.prims.push(dressed(
            text(
                bx0,
                ly,
                fit(&g.min_text, ss, bw / 2.0 - 4.0),
                ss,
                &g.scale_ink,
                "start",
            ),
            &g.st,
        ));
        out.prims.push(dressed(
            text(
                bx1,
                ly,
                fit(&g.max_text, ss, bw / 2.0 - 4.0),
                ss,
                &g.scale_ink,
                "end",
            ),
            &g.st,
        ));
    }
    if trend_h > 0.0 {
        spark(
            out,
            k,
            g,
            input,
            PAD + 4.0,
            h - PAD - trend_h,
            w - PAD - 4.0,
            h - PAD - 4.0,
        );
    }
}

fn kpi_style(out: &mut Out, k: &Look, g: &G, input: &Value, trend: bool, w: f64, h: f64) {
    let rs = g.rt.set.size;
    let mut trend_h = if trend && h >= 80.0 {
        (h * 0.3).min(60.0)
    } else {
        0.0
    };
    let area_of = |t: f64| h - 2.0 * PAD - if t > 0.0 { t + 6.0 } else { 0.0 };
    let vs = g.vs_own.unwrap_or_else(|| {
        let area = area_of(trend_h);
        if k.staged() {
            (area * 0.55).min(w * 0.22).clamp(12.0, 72.0)
        } else {
            (area * 0.42).min(w * 0.16).clamp(12.0, 48.0)
        }
    });
    let vs = whole_size(g, vs, w - 2.0 * PAD);
    let mut show_var = !g.var_text.is_empty();
    let mut show_ref = !g.ref_text.is_empty();
    let block_of =
        |var: bool, rf: bool| vs + if var { k.name + 6.0 } else { 0.0 } + if rf { rs + 4.0 } else { 0.0 };
    // the text first: the sparkline takes what it leaves (none under 16 px), then the reference
    // and the variance lines give way when even that is too little
    if trend_h > 0.0 && block_of(show_var, show_ref) > area_of(trend_h) {
        trend_h = h - 2.0 * PAD - 6.0 - block_of(show_var, show_ref);
        if trend_h < 16.0 {
            trend_h = 0.0;
        }
    }
    let area = area_of(trend_h);
    if block_of(show_var, show_ref) > area {
        show_ref = false;
    }
    if block_of(show_var, show_ref) > area {
        show_var = false;
    }
    let block = block_of(show_var, show_ref);
    let mut y = PAD + ((area - block) / 2.0).max(0.0);
    let cx = w / 2.0;
    let s = whole_text(g, vs, w - 2.0 * PAD);
    if !s.is_empty() {
        out.hit(g.row as i64, g.value_hit());
        let ink = if g.lit && g.hv.is_none() {
            mix(&k.label, &k.surface, 0.6)
        } else {
            k.label.to_string()
        };
        out.prims.push(dressed(
            text_w(cx, y + vs / 2.0, s, vs, &ink, "middle", 0.0, 700),
            &g.tl,
        ));
    }
    y += vs;
    // the most of the variance that fits whole
    let v = whole_variance(g, k.name, w - 2.0 * PAD);
    if show_var && !v.is_empty() {
        out.prims.push(text_w(
            cx,
            y + 6.0 + k.name / 2.0,
            v,
            k.name,
            &g.var_ink,
            "middle",
            0.0,
            600,
        ));
        y += k.name + 6.0;
    }
    let r = &g.ref_text;
    if show_ref && est(r, rs) <= w - 2.0 * PAD {
        out.prims.push(dressed(
            text(cx, y + 4.0 + rs / 2.0, r.clone(), rs, &g.scale_ink, "middle"),
            &g.rt,
        ));
    }
    if trend_h > 0.0 {
        spark(
            out,
            k,
            g,
            input,
            PAD + 6.0,
            h - PAD - trend_h,
            w - PAD - 6.0,
            h - PAD - 4.0,
        );
    }
}

/// The usual range of a trend: its bounds (`None`: open on that side) and whether they were found
/// from the earlier values, rather than given (`zoneLow`, `zoneHigh`).
#[derive(Clone, Copy)]
struct Zone {
    lo: Option<f64>,
    hi: Option<f64>,
    found: bool,
}

impl Zone {
    /// The average of the values before the latest, [`DEVIATIONS`] standard deviations on each side.
    fn of(o: &Value, pts: &[Pt]) -> Option<Zone> {
        let given = |k: &str| num_of(o.get(k));
        match (given("zoneLow"), given("zoneHigh")) {
            (None, None) => {}
            (Some(a), Some(b)) => {
                let (lo, hi) = (Some(a.min(b)), Some(a.max(b)));
                return Some(Zone { lo, hi, found: false });
            }
            (lo, hi) => return Some(Zone { lo, hi, found: false }),
        }
        let earlier = pts.get(..pts.len().saturating_sub(1))?;
        if earlier.len() < EARLIER {
            return None;
        }
        let n = earlier.len() as f64;
        let mut sum = 0.0;
        for p in earlier {
            sum += p.v;
        }
        let mean = sum / n;
        let mut squares = 0.0;
        for p in earlier {
            squares += (p.v - mean) * (p.v - mean);
        }
        let reach = DEVIATIONS * (squares / n).sqrt();
        Some(Zone {
            lo: Some(mean - reach),
            hi: Some(mean + reach),
            found: true,
        })
    }

    /// -1 under it, 1 over it, 0 in it.
    fn side(&self, v: f64) -> i32 {
        if self.lo.is_some_and(|lo| v < lo) {
            -1
        } else {
            i32::from(self.hi.is_some_and(|hi| v > hi))
        }
    }
}

/// A usual range's bounds in words, each written by `write`.
fn zone_text(lo: Option<f64>, hi: Option<f64>, lang: &str, write: impl Fn(f64) -> String) -> String {
    match (lo, hi) {
        (Some(a), Some(b)) => format!("{} – {}", write(a), write(b)),
        (Some(a), None) => visual_words::fill(lang, "From {0}", &[&write(a)]),
        (None, Some(b)) => visual_words::fill(lang, "Up to {0}", &[&write(b)]),
        _ => String::new(),
    }
}

/// The trend over its usual range: the value, a sentence saying where it stands and since when, the
/// range as a band behind the line, and a ring on each point out of it.
fn zone_style(out: &mut Out, k: &Look, g: &G, input: &Value, w: f64, h: f64) {
    let o = options_of(input);
    let lang = lang_of(input);
    let n = g.pts.len();
    if n < 2 {
        out.cuts.add(NO_TREND, 1);
        kpi_style(out, k, g, input, false, w, h);
        return;
    }
    let zone = Zone::of(o, &g.pts);
    if zone.is_none() {
        out.cuts.add(TOO_FEW, 1);
    }
    let side = |v: f64| zone.map_or(0, |z| z.side(v));
    let inner = w - 2.0 * PAD - 4.0;
    let left = PAD + 2.0;
    let vs = whole_size(
        g,
        g.vs_own.unwrap_or_else(|| (h * 0.16).clamp(14.0, 30.0)),
        inner * 0.6,
    );
    let s = whole_text(g, vs, inner * 0.6);
    let mut y = PAD + vs + 4.0;
    let wide = est(&s, vs);
    let hy = PAD + vs / 2.0 + 2.0;
    if !s.is_empty() {
        out.hit(g.row as i64, g.value_hit());
        out.prims.push(dressed(
            text_w(left, hy, s, vs, &k.label, "start", 0.0, 700),
            &g.tl,
        ));
    }
    // where the value stands, and since which point (clear of large figures, wider than estimated)
    let beside = if wide > 0.0 { vs * 0.4 + 6.0 } else { 0.0 };
    let now = side(g.val);
    let lower = opt_bool(o, "lowerIsBetter", false);
    let ink_of = |side: i32| match side {
        0 => &g.trend_ink,
        s if (s < 0) == lower => &g.judged[0],
        _ => &g.judged[1],
    };
    if zone.is_some() {
        let before = g.pts.iter().rposition(|p| side(p.v) != now);
        let since = g
            .pts
            .get(before.map_or(0, |i| i + 1))
            .map_or("", |p| p.label.as_str());
        let (long, short) = match now {
            0 => ("", "In the usual range"),
            -1 => ("Below the usual range since {0}", "Below the usual range"),
            _ => ("Above the usual range since {0}", "Above the usual range"),
        };
        let mut said = vec![visual_words::word(lang, short).to_string()];
        if !long.is_empty() && !since.is_empty() {
            said.insert(0, visual_words::fill(lang, long, &[since]));
        }
        let ink = if now == 0 { &*k.text } else { ink_of(now) };
        let fits = |room: f64| said.iter().find(|s| est(s, k.name) <= room).cloned();
        if let Some(s) = fits(inner - wide - beside) {
            out.prims.push(text_w(
                left + wide + beside,
                hy,
                s,
                k.name,
                ink,
                "start",
                0.0,
                600,
            ));
        } else if let Some(s) = fits(inner).filter(|_| h >= 96.0) {
            out.prims.push(text_w(
                left,
                y + k.name / 2.0 + 2.0,
                s,
                k.name,
                ink,
                "start",
                0.0,
                600,
            ));
            y += k.name + 5.0;
        }
    }
    // the range in numbers, and the difference from the target
    let room = h - PAD - y;
    if room >= 70.0 {
        let mut used = 0.0;
        let row = y + k.tick / 2.0 + 2.0;
        if let Some(z) = zone {
            let bounds = zone_text(z.lo, z.hi, lang, |v| fmt_value(v, &g.scale_f, lang));
            let named = if z.found {
                "Usual range, from the past: {0}"
            } else {
                "Usual range: {0}"
            };
            let named = visual_words::fill(lang, named, &[&bounds]);
            if let Some(s) = [named, bounds].into_iter().find(|s| est(s, k.tick) <= inner) {
                used = est(&s, k.tick) + 14.0;
                out.prims.push(text(left, row, s, k.tick, &g.scale_ink, "start"));
            }
        }
        if g.ref_kind == "target" {
            let v = whole_variance(g, k.tick, inner - used);
            if !v.is_empty() {
                used = used.max(1.0);
                out.prims
                    .push(text_w(w - PAD - 2.0, row, v, k.tick, &g.var_ink, "end", 0.0, 600));
            }
        }
        if used > 0.0 {
            y += k.tick + 5.0;
        }
    }
    let (x0, x1) = (PAD + 6.0, w - PAD - 6.0);
    let y0 = y + 6.0;
    let named = h - PAD - y0 >= 50.0;
    let y1 = h - PAD - if named { k.tick + 8.0 } else { 4.0 };
    if y1 - y0 < 12.0 || x1 - x0 < 20.0 {
        return;
    }
    let (mut lo, mut hi) = (g.spark_lo.0, g.spark_hi.0);
    let others = [zone.and_then(|z| z.lo), zone.and_then(|z| z.hi), g.target];
    for v in others.into_iter().flatten() {
        (lo, hi) = (lo.min(v), hi.max(v));
    }
    let air = if hi > lo { (hi - lo) * 0.08 } else { 1.0 };
    (lo, hi) = (lo - air, hi + air);
    let xs = |i: usize| x0 + (x1 - x0) * i as f64 / (n - 1) as f64;
    let ys = |v: f64| y1 - (v - lo) / (hi - lo) * (y1 - y0);
    if let Some(z) = zone {
        let (a, b) = (z.hi.map_or(y0, ys), z.lo.map_or(y1, ys));
        let edge = opt_color(o, "zoneColor", BAND_BASES[2]);
        out.hit(
            -1,
            json!({"part": "zone", "lo": z.lo, "hi": z.hi, "found": z.found}),
        );
        let fill = mix(&edge, &k.surface, 0.82);
        let band = rect(x0 - 6.0, a, x1 - x0 + 12.0, (b - a).max(1.0), &fill, 1.0);
        out.prims.push(band.inked(Ink::Empty));
        for v in [z.lo, z.hi].into_iter().flatten() {
            out.prims.push(line(x0 - 6.0, ys(v), x1 + 6.0, ys(v), &edge, 1.0));
        }
    }
    if let Some(t) = g.target {
        out.hit(g.row as i64, json!({"part": "target", "value": t}));
        styled_line(
            &mut out.prims,
            (x0 - 6.0, ys(t)),
            (x1 + 6.0, ys(t)),
            &g.target_fill,
            g.target_w.min(2.0),
            "dashed",
        );
    }
    out.prims.push(Prim::Path {
        points: g
            .pts
            .iter()
            .enumerate()
            .map(|(i, p)| (r2(xs(i)), r2(ys(p.v))))
            .collect(),
        stroke: g.trend_ink.clone(),
        width: k.line_width(),
        ink: Ink::Plain,
    });
    let away = g.pts.iter().filter(|p| side(p.v) != 0).count();
    for (i, q) in g.pts.iter().enumerate() {
        let (at, last) = (side(q.v), i == n - 1);
        if !(last || n <= MAX_DOTS || (at != 0 && away <= MAX_DOTS)) {
            continue;
        }
        out.hit(
            q.row as i64,
            json!({"part": "point", "value": q.v, "label": q.label}),
        );
        let faded = |p: Prim| {
            if g.lit && part(q.v, hl_num(input, q.row)).is_none() {
                dim(p)
            } else {
                p
            }
        };
        let (x, y) = (xs(i), ys(q.v));
        if at == 0 {
            let r = if last { 4.0 } else { 2.5 };
            out.prims.push(faded(k.dot(x, y, r, &g.trend_ink, 1.0)));
            continue;
        }
        // out of the range: a ring, the latest with its middle
        let mut ring = circle(x, y, if last { 6.0 } else { 4.0 }, &k.surface, 1.0);
        if let Prim::Circle { deco, .. } = &mut ring {
            deco.stroke.clone_from(ink_of(at));
            deco.sw = 2.0;
        }
        out.prims.push(faded(ring.inked(Ink::Hollow)));
        if last {
            out.prims.push(faded(circle(x, y, 3.0, ink_of(at), 1.0)));
        }
    }
    if named {
        let ends = [(0, x0 - 4.0, "start"), (n - 1, x1 + 4.0, "end")];
        for (i, x, anchor) in ends {
            let label = g.pts.get(i).map_or("", |p| p.label.as_str());
            let s = fit(label, k.tick, (x1 - x0) / 2.0 - 6.0);
            if !s.is_empty() {
                let y = y1 + 6.0 + k.tick / 2.0;
                out.prims.push(text(x, y, s, k.tick, &g.scale_ink, anchor));
            }
        }
    }
}

/// The size the value is written at: `size`, less when it takes more than `room` pixels and no
/// size was set (a number cut short is another number).
fn whole_size(g: &G, size: f64, room: f64) -> f64 {
    let wide = est(&g.val_text, size);
    if g.vs_own.is_some() || wide <= room || room <= 0.0 {
        return size;
    }
    // (a hair less: the division rounds)
    (size * room / wide * 100.0 - 0.5).floor().max(900.0) / 100.0
}

/// The value where it is whole in `room` pixels at `size`, else nothing.
fn whole_text(g: &G, size: f64, room: f64) -> String {
    if est(&g.val_text, size) <= room {
        g.val_text.clone()
    } else {
        String::new()
    }
}

/// The most of the variance that is whole in `room` pixels at `size`, else nothing.
fn whole_variance(g: &G, size: f64, room: f64) -> String {
    let mut all = g.var_texts.iter();
    all.find(|t| !t.is_empty() && est(t, size) <= room)
        .cloned()
        .unwrap_or_default()
}

/// The gauge `g` in a `w`×`h` box at the origin, in its style.
fn draw_one(out: &mut Out, k: &Look, g: &G, input: &Value, w: f64, h: f64) {
    let o = options_of(input);
    let trend = g.pts.len() >= 2 && opt_bool(o, "showTrend", true);
    match o.get("gaugeStyle").and_then(Value::as_str) {
        Some("bullet") => bullet_style(out, k, g, input, trend, w, h),
        Some("kpi") => kpi_style(out, k, g, input, trend, w, h),
        Some("zone") => zone_style(out, k, g, input, w, h),
        _ => arc_style(out, k, g, input, trend, w, h),
    }
}

/// The rows of each small multiple, by the `multiples` cell's text in the order first seen, a blank
/// one named `(Blank)`; `None` when no row has a `multiples` value (one gauge of every row).
fn multiples(input: &Value, rows: &[&[Value]]) -> Option<Vec<(String, Vec<usize>)>> {
    if !rows
        .iter()
        .any(|r| r.get(MULTIPLES).is_some_and(|v| !v.is_null()))
    {
        return None;
    }
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    let mut places: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (i, r) in rows.iter().enumerate() {
        let mut name = cell_label(input, MULTIPLES, r.get(MULTIPLES));
        if name.is_empty() {
            name = visual_words::word(lang_of(input), "(Blank)").to_string();
        }
        match places.get(&name).and_then(|g| groups.get_mut(*g)) {
            Some(g) => g.1.push(i),
            None => {
                places.insert(name.clone(), groups.len());
                groups.push((name, vec![i]));
            }
        }
    }
    Some(groups)
}

/// The grid of `n` cells in a `w`×`h` visual: its columns, and each cell's width and height.
/// The columns give the largest of a cell's width and 1.5 times its height, whichever is the
/// smaller (the fewest columns on a tie).
fn grid(n: usize, w: f64, h: f64) -> (usize, f64, f64) {
    let size = |c: usize| {
        let r = n.div_ceil(c.max(1));
        (
            (w - GAP * (c as f64 - 1.0)) / c as f64,
            (h - GAP * (r as f64 - 1.0)) / r as f64,
        )
    };
    let mut best = (1, f64::NEG_INFINITY);
    for c in 1..=n.max(1) {
        let (cw, ch) = size(c);
        let s = cw.min(ch * 1.5);
        if s > best.1 {
            best = (c, s);
        }
    }
    let (cw, ch) = size(best.0);
    (best.0, cw, ch)
}

/// Primitive `p` moved by (`dx`, `dy`).
fn shifted(mut p: Prim, dx: f64, dy: f64) -> Prim {
    let mv = |x: &mut f64, d: f64| *x = r2(*x + d);
    match &mut p {
        // (a gauge draws none)
        Prim::Bands { .. } | Prim::Icon { .. } => {}
        Prim::Rect { x, y, .. } | Prim::Text { x, y, .. } => {
            mv(x, dx);
            mv(y, dy);
        }
        Prim::Line { x1, y1, x2, y2, .. } => {
            mv(x1, dx);
            mv(y1, dy);
            mv(x2, dx);
            mv(y2, dy);
        }
        Prim::Path { points, .. } | Prim::Poly { points, .. } => {
            for (x, y) in points.iter_mut() {
                mv(x, dx);
                mv(y, dy);
            }
        }
        Prim::Circle { cx, cy, .. } => {
            mv(cx, dx);
            mv(cy, dy);
        }
    }
    p
}

/// Lays out `{rows: [[trend, value, target, min, max, threshold1, threshold2, threshold3,
/// previous, multiples]], formats, options}` in a `w`×`h` visual: one gauge, or with a
/// `multiples` field a grid of gauges, one per value, each named above it.
pub fn layout(input: &Value, w: f64, h: f64) -> Out {
    let k = look_of(input);
    let mut out = Out::default();
    let rows = rows_of(input, MAX_ROWS);
    let large = |r: &&&[Value]| cell_num(r.get(1)).is_some_and(|v| v.abs() > MAX_ABS);
    out.cuts
        .add("Values too large to draw: {0}", rows.iter().filter(large).count());
    let Some(groups) = multiples(input, &rows) else {
        let all: Vec<usize> = (0..rows.len()).collect();
        let Some(g) = prepare(input, &k, &all) else {
            out.cuts.nothing(false);
            return out;
        };
        if !(w >= 24.0 && h >= 24.0) {
            return out;
        }
        k.push_card(&mut out.prims, w, h);
        draw_one(&mut out, &k, &g, input, w, h);
        return out;
    };
    // as many as have the room for a dial with its scale (a number needs less of it, a bar more)
    let band = k.name + 6.0;
    let style = options_of(input).get("gaugeStyle").and_then(Value::as_str);
    let least = band
        + match style {
            Some("kpi") => 40.0,
            Some("bullet") => 64.0,
            Some("zone") => 90.0,
            _ => 56.0,
        };
    if !rows.iter().any(|r| num_of(r.get(1)).is_some()) {
        out.cuts.nothing(false);
        return out;
    }
    let all = groups.len();
    // the largest grid of at most `n` cells that have that room in `w` pixels
    let fitting = |n: usize, w: f64| {
        let fits = |n: &usize| {
            let (_, cw, ch) = grid(*n, w, h);
            cw >= LEAST_W && ch >= least
        };
        let n = (2..=n).rev().find(fits).unwrap_or(1);
        (n, grid(n, w, h))
    };
    let reader = Reader::of(input);
    let (mut shown, (mut cols, mut cw, mut ch)) = fitting(all.min(MAX_CELLS), w);
    // with a scroll bar at its right, whole rows of cells
    let mut view = View::new(reader, all, shown, 1);
    if view.bar {
        (shown, (cols, cw, ch)) = fitting(all.min(MAX_CELLS), w - BAR);
        shown = shown.div_ceil(cols) * cols;
        view = View::new(reader, all, shown, cols);
    }
    view.count_in(
        &mut out.cuts,
        "Small multiples not drawn: {0}",
        "Small multiples {0}–{1} of {2}",
    );
    let gauges: Vec<(String, Option<G>)> = groups
        .into_iter()
        .skip(view.first)
        .take(shown)
        .map(|(name, keep)| {
            let g = prepare(input, &k, &keep);
            (name, g)
        })
        .collect();
    if !(w >= 24.0 && h >= 24.0) {
        return out;
    }
    k.push_card(&mut out.prims, w, h);
    // the name's band over each gauge
    for (j, (name, g)) in gauges.iter().enumerate() {
        let ox = (j % cols) as f64 * (cw + GAP);
        let oy = (j / cols) as f64 * (ch + GAP);
        let s = crate::room::name(name, k.name, cw - 2.0 * PAD);
        if !s.is_empty() && ch >= band {
            out.prims.push(text_w(
                ox + cw / 2.0,
                oy + 3.0 + k.name / 2.0,
                s,
                k.name,
                &k.label,
                "middle",
                0.0,
                600,
            ));
        }
        let Some(g) = g else {
            continue;
        };
        if !(cw >= 24.0 && ch - band >= 24.0) {
            continue;
        }
        let mut one = Out::default();
        draw_one(&mut one, &k, g, input, cw, ch - band);
        // what the option lacks is said once
        if j == 0 {
            for need in [NO_TREND, TOO_FEW] {
                out.cuts.add(need, usize::from(one.cuts.has(need)));
            }
        }
        let base = out.prims.len();
        out.kept.extend(one.kept.iter().map(|x| Kept {
            from: x.from + base,
            to: x.to + base,
            cx: x.cx + ox,
        }));
        let base = base as u64;
        out.prims
            .extend(one.prims.into_iter().map(|p| shifted(p, ox, oy + band)));
        for mut hit in one.hits {
            if let Some(p) = hit.get("prim").and_then(Value::as_u64) {
                hit["prim"] = json!(p + base);
            }
            out.hits.push(hit);
        }
    }
    let area = [0.0, 0.0, w, h];
    let bar = view.down(&mut out.prims, &k, "multiples", ch + GAP, [w, 0.0, h], area);
    out.scroll.extend(bar);
    out
}

/// What each hit selects and shows, as `gauge_visual.ts` `point` does: the value, its target
/// and a sparkline point their row (the latest for the value).
pub(crate) fn targets(out: &Out, ds: &Dataset, ctx: &Ctx<'_>) -> Vec<Target> {
    let lang = visual_words::lang_of(&ctx.own_lang);
    let vc = role_col(ds, "value");
    let field_f = |c: Option<usize>| {
        c.and_then(|c| ds.cols.get(c))
            .map_or_else(String::new, |c| c.fmt.clone())
    };
    // the format of the row's own value, else the field's
    let row_f = |c: Option<usize>, row: Option<usize>| {
        let own = row.zip(c).and_then(|(r, c)| ds.cf(r, c)).filter(|_| {
            c.and_then(|c| ds.cols.get(c))
                .is_some_and(crate::data::Col::has_own_formats)
        });
        own.map_or_else(|| field_f(c), |f| f.fmt)
    };
    let write = |x: f64, fmt: String| {
        if fmt.trim().is_empty() && x.is_finite() {
            // without a format string, as the labels write numbers (`1 490` in French)
            fmt_num(x, "", lang)
        } else {
            full_format(x, &fmt, &ctx.loc).unwrap_or_else(|| num_text(ds, vc, x, ctx))
        }
    };
    let value_name = vc
        .and_then(|c| ds.cols.get(c))
        .map(|c| c.name.clone())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| word(ctx, "Value"));
    let num = |h: &Value, k: &str| h.get(k).and_then(Value::as_f64);
    let mut list = Vec::new();
    for h in &out.hits {
        let Some(prim) = h
            .get("prim")
            .and_then(Value::as_u64)
            .and_then(|p| usize::try_from(p).ok())
        else {
            continue;
        };
        let row = h
            .get("row")
            .and_then(Value::as_i64)
            .and_then(|r| usize::try_from(r).ok());
        let value = |x: f64| write(x, row_f(vc, row));
        // the target with its own format, the difference with the value's field's
        let target = |x: f64| {
            let f = row_f(role_col(ds, "target"), row);
            write(x, if f.is_empty() { field_f(vc) } else { f })
        };
        let mut tip: Vec<(String, String)> = Vec::new();
        match h.get("part").and_then(Value::as_str) {
            Some("value") => {
                if let Some(r) = row {
                    tip.extend(tip_line(ds, role_col(ds, "multiples"), r, ctx));
                    tip.extend(tip_line(ds, role_col(ds, "trend"), r, ctx));
                }
                let v = num(h, "value").unwrap_or(f64::NAN);
                tip.push((value_name.clone(), value(v)));
                if let Some(t) = num(h, "target") {
                    tip.push((word(ctx, "Target"), target(t)));
                }
                if let Some(rf) = num(h, "ref") {
                    let diff = v - rf;
                    let points = points_text(diff, &field_f(vc), lang);
                    let relative = rf != 0.0 && points.is_none();
                    let mut s = points.unwrap_or_else(|| signed(diff, write(diff, field_f(vc))));
                    if relative {
                        s.push_str(&format!(" ({})", pct_text(diff / rf.abs(), lang)));
                    }
                    let name = if h.get("refKind").and_then(Value::as_str) == Some("previous") {
                        word(ctx, "Variance vs previous")
                    } else {
                        word(ctx, "Variance vs target")
                    };
                    tip.push((name, s));
                }
                if let Some(r) = row {
                    tip.extend(super::tooltip_lines(ds, r, ctx));
                }
            }
            Some("target") => {
                if let Some(r) = row {
                    tip.extend(tip_line(ds, role_col(ds, "multiples"), r, ctx));
                }
                tip.push((word(ctx, "Target"), target(num(h, "value").unwrap_or(f64::NAN))));
            }
            Some("zone") => {
                let f = field_f(vc);
                let bounds = zone_text(num(h, "lo"), num(h, "hi"), lang, |x| write(x, f.clone()));
                tip.push((word(ctx, "Usual range"), bounds));
                if h.get("found") == Some(&Value::Bool(true)) {
                    let rule = "Average of the earlier values, two standard deviations on each side";
                    tip.push((word(ctx, "How it is found"), word(ctx, rule)));
                }
            }
            Some("point") => {
                if let Some(r) = row {
                    tip.extend(tip_line(ds, role_col(ds, "multiples"), r, ctx));
                    tip.extend(tip_line(ds, role_col(ds, "trend"), r, ctx));
                }
                tip.push((value_name.clone(), value(num(h, "value").unwrap_or(f64::NAN))));
                if let Some(r) = row {
                    tip.extend(super::tooltip_lines(ds, r, ctx));
                }
            }
            _ => continue,
        }
        list.push(Target {
            rows: row.map(|r| vec![r]).unwrap_or_default(),
            prims: vec![prim],
            at: Vec::new(),
            tip,
            faded: false,
            send: None,
            stop: None,
            event: None,
            measure: None,
        });
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The series agree with the platform's sine and cosine over the half turn.
    #[test]
    fn the_series_are_sine_and_cosine() {
        for i in 0..=1000 {
            let t = PI * f64::from(i) / 1000.0;
            let (s, c) = sin_cos(t);
            assert!(
                (s - t.sin()).abs() < 1e-9 && (c - t.cos()).abs() < 1e-9,
                "{t}: {s} {c}"
            );
        }
    }

    fn edges(input: Value) -> Vec<f64> {
        let k = look_of(&input);
        prepare(&input, &k, &[0]).map(|g| g.edges).unwrap_or_default()
    }

    /// The range: roles before the format pane, a maximum above every value when none is given,
    /// thresholds outside the range or repeated left out.
    #[test]
    fn the_range_and_its_bands() {
        let row = |v: Value| json!({"rows": [v]});
        assert_eq!(edges(row(json!([null, 72, null, null, null]))), [0.0, 80.0]);
        assert_eq!(
            edges(row(json!([null, 72, 90, 0, 100, 70, 40, 40]))),
            [0.0, 40.0, 70.0, 100.0]
        );
        let input =
            json!({"rows": [[null, 5, null, null, null, 150, -3]], "options": {"max": 10, "threshold3": 6}});
        assert_eq!(edges(input), [0.0, 6.0, 10.0]);
        // a maximum at or below the minimum is not one: the range is found again
        let e = edges(json!({"rows": [[null, 5, null, 10, 2]]}));
        assert!(
            e.first() == Some(&10.0) && e.last().is_some_and(|m| *m > 10.0),
            "{e:?}"
        );
        assert!(edges(json!({"rows": [["a", "x"]]})).is_empty());
    }

    /// Each text's box as the layouts estimate it: (left, top, right, bottom).
    fn text_boxes(out: &Out) -> Vec<(f64, f64, f64, f64, String)> {
        out.prims
            .iter()
            .filter_map(|p| match p {
                Prim::Text {
                    x,
                    y,
                    text,
                    size,
                    anchor,
                    ..
                } => {
                    let w = est(text, *size);
                    let x0 = match *anchor {
                        "middle" => x - w / 2.0,
                        "end" => x - w,
                        _ => *x,
                    };
                    Some((x0, y - size / 2.0, x0 + w, y + size / 2.0, text.clone()))
                }
                _ => None,
            })
            .collect()
    }

    fn overlap(a: &(f64, f64, f64, f64, String), b: (f64, f64, f64, f64)) -> bool {
        a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
    }

    /// Every text whole (no ellipsis), inside the `w`×`h` visual and clear of the other texts.
    fn texts_fit(out: &Out, w: f64, h: f64, at: &str) {
        let boxes = text_boxes(out);
        for (i, a) in boxes.iter().enumerate() {
            assert!(!a.4.contains('…'), "{at}: {:?} is cut", a.4);
            assert!(
                a.0 >= 0.0 && a.1 >= 0.0 && a.2 <= w && a.3 <= h,
                "{at}: {a:?} outside {w}x{h}"
            );
            for b in boxes.iter().skip(i + 1) {
                assert!(!overlap(a, (b.0, b.1, b.2, b.3)), "{at}: {a:?} over {b:?}");
            }
        }
    }

    /// The KPI card's numbers are written with the whole format string: scaling commas after
    /// the decimals and quoted text.
    #[test]
    fn the_value_takes_its_whole_format_string() {
        let input = json!({"rows": [[null, 7_433_915.0, null, null, null, null, null, null, 6_900_000.0]],
                           "formats": ["", "$#,0.00,,\"M\""], "options": {"gaugeStyle": "kpi"}});
        let texts: Vec<String> = text_boxes(&layout(&input, 300.0, 168.0))
            .into_iter()
            .map(|b| b.4)
            .collect();
        assert!(texts.iter().any(|t| t == "$7.43M"), "{texts:?}");
        assert!(texts.iter().any(|t| t == "Previous: $6.90M"), "{texts:?}");
        assert!(texts.iter().any(|t| t.starts_with("+$0.53M (")), "{texts:?}");
        let fr = json!({"rows": [[null, 7_433_915.0]], "formats": ["", "#,0.0,,\" M€\""],
                        "lang": "fr", "options": {"gaugeStyle": "kpi"}});
        let texts: Vec<String> = text_boxes(&layout(&fr, 300.0, 168.0))
            .into_iter()
            .map(|b| b.4)
            .collect();
        assert!(texts.iter().any(|t| t == "7,4 M€"), "{texts:?}");
    }

    /// The arc's variance line fits its narrow middle whole, with less of it when needed, and
    /// no text runs over another or out of the visual.
    #[test]
    fn the_arc_variance_fits_a_short_arc() {
        let one = json!({"rows": [[null, 0.375, 0.38]], "formats": ["", "0.0%"]});
        let trend = json!({"rows": [["a", 0.31, 0.38], ["b", 0.36, 0.38], ["c", 0.375, 0.38]],
                           "formats": ["", "0.0%"], "options": {"min": 0.3, "max": 0.45}});
        for input in [&one, &trend] {
            for (w, h) in [
                (300.0, 136.0),
                (276.0, 120.0),
                (240.0, 110.0),
                (300.0, 168.0),
                (360.0, 240.0),
            ] {
                let out = layout(input, w, h);
                let at = format!("{w}x{h} {input}");
                texts_fit(&out, w, h, &at);
                let boxes = text_boxes(&out);
                assert!(
                    boxes.iter().any(|b| b.4.starts_with("-0.5 pts")),
                    "{at}: no variance in {boxes:?}"
                );
            }
        }
    }

    /// The usual range holds at every size, over a few points and a thousand, with blanks, negative
    /// values and long names: its texts are inside, clear of one another, and its value is there.
    #[test]
    fn the_usual_range_holds_at_every_size() {
        let long = "The closing of the second quarter of the year";
        for n in [2, 7, 40, 1000] {
            for name in ["Q2", long] {
                let v = |i: i32| match i % 6 {
                    3 if i + 1 < n => Value::Null,
                    k => json!((k * 37 - 60) * if i + 1 == n { 5 } else { 1 }),
                };
                let rows: Vec<Value> = (0..n).map(|i| json!([format!("{name} {i}"), v(i), 40])).collect();
                let input = json!({"rows": rows, "options": {"gaugeStyle": "zone"}});
                for w in [120.0, 200.0, 300.0, 640.0] {
                    for h in [80.0, 100.0, 140.0, 200.0, 360.0] {
                        let out = layout(&input, w, h);
                        let at = format!("{w}x{h}, {n} {name}");
                        for (i, a) in text_boxes(&out).iter().enumerate() {
                            assert!(a.0 >= 0.0 && a.1 >= 0.0 && a.2 <= w && a.3 <= h, "{at}: {a:?}");
                            for b in text_boxes(&out).iter().skip(i + 1) {
                                assert!(!overlap(a, (b.0, b.1, b.2, b.3)), "{at}: {a:?} over {b:?}");
                            }
                        }
                        let part = |p: &str| out.hits.iter().filter(|h| h["part"] == p).count();
                        assert_eq!(part("value"), 1, "{at}");
                        assert!(part("point") <= MAX_DOTS + 1, "{at}");
                    }
                }
            }
        }
    }

    /// The KPI card keeps its sparkline below the reference line at every height.
    #[test]
    fn the_kpi_sparkline_stays_clear_of_the_text() {
        let input = json!({"rows": [["a", 52, 70], ["b", 61, 70], ["c", 58, 75], ["d", 66, 75], ["e", 79, 80]],
                           "formats": ["", "#,0"], "options": {"gaugeStyle": "kpi", "compareTo": "previous"}});
        for w in [200.0, 300.0] {
            for h in (80..=240).step_by(4).map(f64::from) {
                let out = layout(&input, w, h);
                let at = format!("{w}x{h}");
                texts_fit(&out, w, h, &at);
                let mut spark: Option<(f64, f64, f64, f64)> = None;
                let mut add = |x0: f64, y0: f64, x1: f64, y1: f64| {
                    let b = spark.get_or_insert((x0, y0, x1, y1));
                    *b = (b.0.min(x0), b.1.min(y0), b.2.max(x1), b.3.max(y1));
                };
                for p in &out.prims {
                    match p {
                        Prim::Line { x1, y1, x2, y2, .. } => {
                            add(x1.min(*x2), y1.min(*y2), x1.max(*x2), y1.max(*y2))
                        }
                        Prim::Circle { cx, cy, r, .. } => add(cx - r, cy - r, cx + r, cy + r),
                        _ => {}
                    }
                }
                for t in text_boxes(&out) {
                    assert!(
                        !spark.is_some_and(|s| overlap(&t, s)),
                        "{at}: {t:?} over the sparkline {spark:?}"
                    );
                }
                assert!(
                    text_boxes(&out).iter().any(|t| t.4.starts_with("Previous: ")),
                    "{at}: no reference line"
                );
            }
        }
    }

    /// The texts of a layout.
    fn texts_of(out: &Out) -> Vec<String> {
        text_boxes(out).into_iter().map(|b| b.4).collect()
    }

    /// With `thresholdTicks` the arc marks each threshold inside the range by a tick across its
    /// band with its value outside the ring, every text whole, inside and clear of the others;
    /// without it, no tick and no value. A threshold the ring cannot hold a value for keeps its
    /// tick.
    #[test]
    fn the_arc_marks_its_thresholds() {
        let row = json!([[null, 55, 60, 0, 100, 40, 70, 90]]);
        let base = json!({"rows": row, "formats": ["", "0"]});
        let mut on = base.clone();
        on["options"] = json!({"thresholdTicks": true});
        let is_tick = |p: &Prim| matches!(p, Prim::Line { width, .. } if (*width - 1.5).abs() < 1e-9);
        for (w, h) in [(360.0, 240.0), (300.0, 168.0), (240.0, 130.0), (600.0, 200.0)] {
            let at = format!("{w}x{h}");
            let out = layout(&on, w, h);
            texts_fit(&out, w, h, &at);
            assert_eq!(out.prims.iter().filter(|p| is_tick(p)).count(), 3, "{at}");
            let texts = texts_of(&out);
            for t in ["40", "70", "90"] {
                assert!(texts.iter().any(|x| x == t), "{at}: no {t} in {texts:?}");
            }
            let off = layout(&base, w, h);
            assert!(!off.prims.iter().any(is_tick), "{at}: a tick without the option");
            assert!(!texts_of(&off).iter().any(|x| x == "40"), "{at}");
        }
        // too small for the values: the ticks alone
        let out = layout(&on, 80.0, 70.0);
        assert_eq!(out.prims.iter().filter(|p| is_tick(p)).count(), 3);
        assert!(!texts_of(&out).iter().any(|x| x == "40"));
    }

    /// Whether point (`x`, `y`) is inside the box.
    fn within(b: &(f64, f64, f64, f64, String), x: f64, y: f64) -> bool {
        b.0 < x && x < b.2 && b.1 < y && y < b.3
    }

    /// With `needle` the arc points a needle at the value: its tip on the value's angle near
    /// the band, never over the value or variance texts, its hub at the middle when no text is
    /// in its way; a value of the visual's data point.
    #[test]
    fn the_needle_points_at_the_value_clear_of_the_texts() {
        for (v, w, h) in [
            (55.0, 360.0, 240.0),
            (50.0, 300.0, 168.0),
            (5.0, 360.0, 240.0),
            (97.0, 240.0, 130.0),
            (0.0, 360.0, 240.0),
        ] {
            let at = format!("{v} {w}x{h}");
            let input = json!({"rows": [[null, v, 60, 0, 100]], "options": {"needle": true}});
            let out = layout(&input, w, h);
            let needle = out
                .prims
                .iter()
                .enumerate()
                .find_map(|(i, p)| match p {
                    Prim::Poly { points, .. } if points.len() == 3 => Some((i, points.clone())),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{at}: no needle"));
            assert!(
                out.hits
                    .iter()
                    .any(|x| x["prim"] == json!(needle.0) && x["part"] == "value"),
                "{at}: the needle is no data point"
            );
            let tip = needle.1[1];
            let base = (
                (needle.1[0].0 + needle.1[2].0) / 2.0,
                (needle.1[0].1 + needle.1[2].1) / 2.0,
            );
            let (s, c) = sin_cos(PI * (1.0 - v / 100.0));
            let (dx, dy) = (tip.0 - base.0, base.1 - tip.1);
            let len = dx.hypot(dy);
            assert!(len >= 6.0, "{at}: {len}");
            assert!(
                (dx / len - c).abs() < 0.02 && (dy / len - s).abs() < 0.02,
                "{at}: the needle points at ({dx}, {dy}), not the value"
            );
            for b in text_boxes(&out) {
                for k in 0..=20 {
                    let f = f64::from(k) / 20.0;
                    let (x, y) = (base.0 + (tip.0 - base.0) * f, base.1 + (tip.1 - base.1) * f);
                    assert!(!within(&b, x, y), "{at}: the needle runs over {b:?}");
                }
            }
            let off = layout(&json!({"rows": [[null, v, 60, 0, 100]]}), w, h);
            assert!(
                !off.prims
                    .iter()
                    .any(|p| matches!(p, Prim::Poly { points, .. } if points.len() == 3)),
                "{at}: a needle without the option"
            );
        }
    }

    /// With `trendAxis` the sparkline writes its highest and lowest values beside a vertical
    /// line, its dots right of it, every text whole, inside and clear of the others, in each
    /// style; without it, neither value.
    #[test]
    fn the_trend_axis_writes_the_sparkline_range() {
        let rows = json!([
            ["a", 52, 70],
            ["b", 79, 70],
            ["c", 58, 75],
            ["d", 61, 75],
            ["e", 66, 80]
        ]);
        for style in ["arc", "bullet", "kpi"] {
            for (w, h) in [(360.0, 300.0), (300.0, 200.0), (240.0, 140.0)] {
                let at = format!("{style} {w}x{h}");
                let input = json!({"rows": rows, "formats": ["", "0"],
                                   "options": {"gaugeStyle": style, "trendAxis": true, "compareTo": "previous"}});
                let out = layout(&input, w, h);
                texts_fit(&out, w, h, &at);
                let boxes = text_boxes(&out);
                let hi = boxes.iter().find(|b| b.4 == "79");
                let lo = boxes.iter().find(|b| b.4 == "52");
                let (Some(hi), Some(lo)) = (hi, lo) else {
                    panic!("{at}: no range in {boxes:?}");
                };
                assert!(hi.3 <= lo.1, "{at}: the highest value is not above the lowest");
                for p in &out.prims {
                    if let Prim::Circle { cx, .. } = p {
                        assert!(*cx > hi.2.max(lo.2), "{at}: a dot left of the axis");
                    }
                }
                let off = json!({"rows": rows, "formats": ["", "0"], "options": {"gaugeStyle": style}});
                assert!(!texts_of(&layout(&off, w, h)).iter().any(|t| t == "52"), "{at}");
            }
        }
    }
}
