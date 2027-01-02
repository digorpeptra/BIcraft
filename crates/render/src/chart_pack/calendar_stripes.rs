//! The calendar's years as stripes (docs/formats/chart-pack.md "The year as stripes"): a band per
//! year, a stroke per day over its whole height, coloured by the day's value, the months under the
//! bands and the scale of the colours under them. A day without data leaves the band empty but for
//! a dash at half its height, which no low value looks like. The same layout is in
//! `crates/engine/src/chart_pack/calendar.ts` (`stripes`).
//! Role: render visual

use std::collections::HashMap;

use serde_json::{Value, json};

use super::{SCALED, Scale, faint, months_of, names_in, scale_key, shade, year_label, year_start};
use crate::chart_pack::{Out, PAD, est, opt_color, text, title_before};
use crate::inks::Ink;
use crate::look::{Look, dim, mix, part, text_w};
use crate::spec::{Prim, dressed, text_opts};
use crate::visual_words::word;

/// Most years drawn (the latest ones).
pub(super) const MAX_YEARS: i64 = 10;
/// The least height of a year's band, its gap included, when the years are counted.
pub(super) const LEAST_BAND: f64 = 24.0;
/// Between two years.
const GAP: f64 = 8.0;
/// The least width of a visual that names its years.
const NAMED: f64 = 140.0;
/// The scale of the colours: its pieces, their width and its height.
const STEPS: usize = 24;
const STEP: f64 = 4.0;
const HIGH: f64 = 10.0;

/// What the stripes are drawn from.
pub(super) struct Stripes<'a> {
    pub input: &'a Value,
    pub o: &'a Value,
    pub lk: &'a Look,
    /// The text cards' settings.
    pub text: &'a Value,
    pub first_year: i64,
    pub last_year: i64,
    /// The first month of the year (1: calendar years).
    pub fiscal: i64,
    /// The first and the last day drawn.
    pub span: (i64, i64),
    pub show_legend: bool,
    pub place: &'static str,
    pub title: &'a str,
    pub vmin: f64,
    pub vmax: f64,
    pub lang: &'static str,
    /// The highlighted part of each day (`None`: nothing is highlighted).
    pub parts: Option<&'a HashMap<i64, f64>>,
}

/// Lays the stripes out: a hit per day with a value, as the cells give.
pub(super) fn layout(out: &mut Out, s: &Stripes<'_>, days: &HashMap<i64, (f64, usize)>, w: f64, h: f64) {
    let lk = s.lk;
    // the strongest value is the darkest on a light page and the brightest on a dark one
    let hue = lk.color(0);
    let (to_high, to_low) = if lk.night {
        ("#FFFFFF", lk.surface.as_str())
    } else {
        ("#000000", "#FFFFFF")
    };
    let high = opt_color(s.o, "high", &mix(&hue, to_high, 0.35));
    let tint = if lk.staged() {
        faint(lk)
    } else {
        mix(&hue, to_low, 0.76)
    };
    let low = opt_color(s.o, "low", &tint);
    let missing = opt_color(s.o, "empty", &lk.text);
    let tx = text_opts(s.text, "x", lk.tick, &lk.text);
    let tg = text_opts(s.text, "legend", lk.tick, &lk.text);
    let scale = Scale::new(s.title, (s.vmin, s.vmax), (&low, &high), s.input, s.lang);
    let full = w;
    let side = if s.show_legend {
        scale.width(lk, s.place, &tg, 15.0, (w, h))
    } else {
        0.0
    };
    let w = w - side;
    let years: Vec<(i64, i64, i64, i64)> = (s.first_year..=s.last_year)
        .map(|y| {
            let (a, b) = (year_start(y, s.fiscal), year_start(y + 1, s.fiscal) - 1);
            (y, a, a.max(s.span.0), b.min(s.span.1))
        })
        .collect();
    // the days of a year from its first one, the same stretch for every year
    let from = years.iter().map(|(_, a, z0, _)| z0 - a).min().unwrap_or(0);
    let to = years.iter().map(|(_, a, _, z1)| z1 - a + 1).max().unwrap_or(1);
    let gaps = years
        .iter()
        .any(|(_, _, z0, z1)| (*z0..=*z1).any(|z| !days.contains_key(&z)));
    if s.show_legend {
        let dash = gaps.then_some(missing.as_str());
        scale_key(out, lk, &scale, s.place, s.lang, &tg, dash);
    }
    let rowed = s.show_legend && h >= SCALED && (side == 0.0 || gaps);
    let row = if rowed { tg.set.size + 13.0 } else { 0.0 };
    let above = rowed && side == 0.0 && s.place != "Bottom";
    let named = tx.shown(true) && h >= 60.0;
    let foot = if named { tx.set.size + 6.0 } else { 0.0 };
    let gutter = if w >= NAMED {
        let wide = est(&year_label(s.last_year, s.fiscal, s.lang), lk.name);
        wide + 12.0
    } else {
        0.0
    };
    let (left, right) = (PAD + gutter, w - PAD);
    let top = PAD + if above { row } else { 0.0 };
    let n = years.len() as f64;
    let high_band = (h - 2.0 * PAD - row - foot - (n - 1.0) * GAP) / n;
    if right - left < 24.0 || high_band < 4.0 || to <= from {
        return;
    }
    lk.push_card(&mut out.prims, full, h);
    if side > 0.0 {
        scale.aside(out, lk, s.place, side, &tg, (12.0, 3.0), (full, h));
    }
    let one = (right - left) / (to - from) as f64;
    for (k, (y, start, z0, z1)) in years.iter().copied().enumerate() {
        let t = top + k as f64 * (high_band + GAP);
        if gutter > 0.0 {
            let name = year_label(y, s.fiscal, s.lang);
            let mid = t + high_band / 2.0;
            let p = text_w(left - 8.0, mid, name, lk.name, &lk.label, "end", 0.0, 600);
            out.prims.push(p);
        }
        let x = |z: i64| left + (z - start - from) as f64 * one;
        // the days without data: a dash over each run of them
        let mut z = z0;
        while z <= z1 {
            let run = (z..=z1).take_while(|d| !days.contains_key(d)).count() as i64;
            if run > 0 {
                let mid = t + high_band / 2.0;
                let p = lk.tile(x(z), mid - 1.0, one * run as f64, 2.0, &missing, 0.0, false);
                out.prims.push(p);
            }
            z += run + 1;
        }
        for z in z0..=z1 {
            let Some(&(v, r)) = days.get(&z) else { continue };
            let at = if s.vmax > s.vmin {
                (v - s.vmin) / (s.vmax - s.vmin)
            } else {
                1.0
            };
            let c = shade(lk, &low, &high, at);
            // a little over the next day's stroke, so that no light shows between the two
            let wide = one
                + if days.contains_key(&(z + 1)) && z < z1 {
                    0.4
                } else {
                    0.0
                };
            let stroke = |y: f64, high: f64| {
                lk.tile(x(z), y, wide, high, &c, 0.0, false)
                    .marked(crate::identity::Mark::Flow)
            };
            out.hit(r as i64, json!({"day": z, "value": v}));
            let Some(parts) = s.parts else {
                out.prims.push(stroke(t, high_band).inked(Ink::Rise(at)));
                continue;
            };
            out.prims.push(dim(stroke(t, high_band)).inked(Ink::Empty));
            if let Some(p) = part(v, parts.get(&z).copied()) {
                let ph = high_band * p / v;
                out.hit(r as i64, json!({"day": z, "value": v}));
                out.prims.push(stroke(t + high_band - ph, ph));
            }
        }
    }
    if named {
        let y = h - PAD - if above { 0.0 } else { row } - tx.set.size / 2.0;
        let mut end = f64::NEG_INFINITY;
        let months = names_in(s.lang).0;
        for (m0, m1, mi) in months_of(s.last_year, s.fiscal) {
            let start = year_start(s.last_year, s.fiscal);
            let (a, b) = ((m0 - start).max(from), m1 - start + 1);
            let label = months.get(mi).copied().unwrap_or_default();
            let x = left + (a - from) as f64 * one;
            let wide = est(label, tx.set.size);
            if b > from && a < to && x >= end && x + wide <= w - 2.0 {
                end = x + wide + 6.0;
                let p = text(x, y, label.to_string(), tx.set.size, &lk.text, "start");
                out.prims.push(dressed(p, &tx));
            }
        }
    }
    if rowed {
        let y = if above {
            PAD + tg.set.size / 2.0 + 1.0
        } else {
            h - PAD - tg.set.size / 2.0 - 1.0
        };
        key(
            out,
            scale,
            &tg,
            s,
            gaps.then_some(&missing),
            side,
            (left, right, y),
        );
    }
}

/// The scale of the colours at the right of a row, the lowest and the highest value at its ends, and
/// at its left what the dash of a day without data (`missing`: its colour) stands for.
fn key(
    out: &mut Out,
    scale: Scale<'_>,
    tg: &crate::spec::TextOpts,
    s: &Stripes<'_>,
    missing: Option<&String>,
    side: f64,
    (left, right, y): (f64, f64, f64),
) {
    let (lk, size) = (s.lk, tg.set.size);
    let put = |out: &mut Out, x: f64, s: &str, anchor: &'static str| {
        let p: Prim = text(x, y, s.to_string(), size, &lk.text, anchor);
        out.prims.push(dressed(p, tg));
    };
    // where the scale starts and where the dash's words may stand: before it, or past it where the
    // look puts the scale elsewhere than at the end
    let (mut from, mut end) = (left, right);
    if side == 0.0 {
        let steps = if scale.flat { 1 } else { STEPS };
        let lo = if scale.flat {
            0.0
        } else {
            6.0 + est(&scale.lo, size)
        };
        let wide = lo + est(&scale.hi, size) + 6.0 + STEP * STEPS as f64;
        let scale = scale.in_row(size, wide, right - PAD);
        let more = scale.before(f64::INFINITY, size);
        let xs = right - est(&scale.hi, size) - 6.0 - STEP * STEPS as f64 - more;
        let start = out.prims.len();
        let drawn = xs - lo >= PAD;
        end = if drawn { xs - lo - 14.0 } else { right };
        let head = title_before(&mut out.prims, lk, scale.title, left, y, end, tg);
        from = head;
        if drawn {
            if !scale.flat {
                put(out, xs - 6.0, &scale.lo, "end");
            }
            let mut at = Vec::new();
            for k in 0..steps {
                let t = if scale.flat {
                    1.0
                } else {
                    k as f64 / (STEPS - 1) as f64
                };
                let wide = STEP * STEPS as f64 / steps as f64;
                let c = shade(lk, scale.low, scale.high, t);
                let x = xs + wide * k as f64 + scale.before(t, size);
                at.push((t, x));
                let p = lk.tile(x, y - HIGH / 2.0, wide, HIGH, &c, 0.0, false);
                out.prims.push(p.inked(Ink::Rise(t)));
            }
            scale.mark_limits(out, lk, tg, &at, (y, HIGH + 6.0));
            put(out, right, &scale.hi, "end");
            if let Some(at) = lk.align.filter(|a| *a < 1.0) {
                let by = (xs - lo - head).max(0.0) * (1.0 - at);
                let titled = usize::from(head > left);
                for p in out.prims.iter_mut().skip(start + titled) {
                    p.shift_x(-by);
                }
                (from, end) = (right - by + 14.0, right);
            }
        }
    }
    if let Some(c) = missing {
        let words = word(s.lang, "Day without data");
        if from + 20.0 + est(words, size) <= end {
            out.prims.push(lk.tile(from, y - 1.0, 14.0, 2.0, c, 0.0, false));
            put(out, from + 20.0, words, "start");
        }
    }
}
