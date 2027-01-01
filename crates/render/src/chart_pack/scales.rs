//! How an axis of BIcraft's own visuals places its values (docs/formats/chart-pack.md "Logarithmic and reversed axes"): evenly or by
//! their logarithm, from the low ones to the high or the other way. The Rust twin of
//! `crates/engine/src/chart_pack/scales.ts`.
//!
//! Role: render visual

use serde_json::Value;

use super::{compact, opt_bool};
use crate::fmt::FormatUnit;
use crate::spec::{Domain, domain, tick_decimals};

/// A logarithmic axis of more powers of ten than this has no tick between them.
const FEW: f64 = 3.0;
/// Most ticks that are powers of ten.
const MOST: f64 = 8.0;
/// Of two numbers that are the same but for their last digits.
const NEAR: f64 = 1e-9;

/// The scale of one axis.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Scale {
    /// By the logarithm of the values: those of zero or less have no place.
    pub log: bool,
    /// From the high values to the low.
    pub back: bool,
}

/// 10 to the power `k`, as it is written.
fn ten(k: f64) -> f64 {
    format!("1e{k}").parse().unwrap_or(f64::INFINITY)
}

impl Scale {
    /// That of axis `x` or `y` (`log` and `back`, the keys of its options).
    pub fn of(o: &Value, log: &str, back: &str) -> Scale {
        Scale {
            log: opt_bool(o, log, false),
            back: opt_bool(o, back, false),
        }
    }

    /// Whether `v` has a place on the axis.
    pub fn holds(self, v: f64) -> bool {
        !self.log || v > 0.0
    }

    /// `v` in what the axis is even in: itself, or its logarithm.
    pub fn even(self, v: f64) -> f64 {
        if self.log { v.max(0.0).log10() } else { v }
    }

    /// The value [`Scale::even`] gives `t` of.
    pub fn real(self, t: f64) -> f64 {
        if self.log { 10f64.powf(t) } else { t }
    }

    /// Where `t`, in what the axis is even in, stands between `from` and `to`, the pixels of the axis's first
    /// end and of its last.
    pub fn place_even(self, t: f64, d: &Domain, from: f64, to: f64) -> f64 {
        let (lo, hi) = (self.even(d.lo), self.even(d.hi));
        let part = (t - lo) / (hi - lo);
        from + (if self.back { 1.0 - part } else { part }) * (to - from)
    }

    /// Where `v` stands, as [`Scale::place_even`].
    pub fn place(self, v: f64, d: &Domain, from: f64, to: f64) -> f64 {
        self.place_even(self.even(v), d, from, to)
    }

    /// The axis over `vals`, its ends as set when they have a place on it.
    pub fn domain(self, vals: &[f64], min: Option<f64>, max: Option<f64>, count: f64) -> Domain {
        if !self.log {
            return domain(vals, false, min, max, count);
        }
        let (min, max) = (min.filter(|v| *v > 0.0), max.filter(|v| *v > 0.0));
        let held = || vals.iter().copied().filter(|v| *v > 0.0);
        let (mut lo, mut hi) = (
            min.unwrap_or(held().fold(f64::INFINITY, f64::min)),
            max.unwrap_or(held().fold(0.0, f64::max)),
        );
        if !lo.is_finite() || !hi.is_finite() || hi <= 0.0 {
            (lo, hi) = (min.unwrap_or(1.0), max.unwrap_or(10.0));
        }
        if hi < lo {
            (lo, hi) = (hi, lo);
        }
        let few = (hi / lo).log10() <= FEW + NEAR;
        let marks: &[f64] = if few { &[1.0, 2.0, 5.0] } else { &[1.0] };
        let (k0, k1) = (lo.log10().floor() - 1.0, hi.log10().ceil() + 1.0);
        let mut all = Vec::new();
        let mut k = k0;
        while k <= k1 {
            all.extend(marks.iter().map(|m| (k, m * ten(k))));
            k += 1.0;
        }
        if min.is_none() {
            let under = all.iter().map(|t| t.1).filter(|t| *t <= lo * (1.0 + NEAR));
            lo = under.fold(0.0, f64::max).max(f64::MIN_POSITIVE);
        }
        if max.is_none() {
            let over = all.iter().map(|t| t.1).filter(|t| *t >= hi * (1.0 - NEAR));
            hi = over.fold(f64::INFINITY, f64::min).min(f64::MAX);
        }
        if hi <= lo {
            hi = lo * 10.0;
        }
        let every = ((hi / lo).log10() / MOST).ceil().max(1.0);
        let mut ticks: Vec<f64> = all
            .iter()
            .filter(|(k, _)| every <= 1.0 || k.rem_euclid(every) == 0.0)
            .map(|t| t.1)
            .filter(|t| *t >= lo * (1.0 - NEAR) && *t <= hi * (1.0 + NEAR))
            .collect();
        if ticks.len() < 2 {
            // (between two ends near each other)
            ticks = domain(&[lo, hi], false, Some(lo), Some(hi), count).ticks;
        }
        Domain {
            lo,
            hi,
            step: hi - lo,
            ticks,
        }
    }

    /// The text of tick `t` of the axis `d`, its values in `unit`.
    pub fn tick(self, t: f64, d: &Domain, unit: &FormatUnit, lang: &str) -> String {
        unit.wrap(&self.figure(unit.count(t), unit.count(d.step), lang))
    }

    fn figure(self, t: f64, step: f64, lang: &str) -> String {
        if !self.log {
            return compact(t, Some(tick_decimals(step)), lang);
        }
        if t >= 1.0 && t.fract() == 0.0 {
            return compact(t, Some(0), lang);
        }
        // (two decimals more when the ticks are not powers of ten)
        let round = (t / ten((t.log10() + NEAR).floor()) - 1e-6).fract() > 0.99;
        let decimals = (-t.log10() - NEAR).ceil().max(0.0) + if round { 0.0 } else { 2.0 };
        if decimals > 6.0 {
            return crate::fmt::number_label(t, "", lang);
        }
        compact(t, Some(decimals as u32), lang)
    }

    /// The least pixels between two ticks of the axis `d` drawn over `room`.
    pub fn apart(self, d: &Domain, room: f64) -> f64 {
        if !self.log {
            return if d.ticks.len() > 1 {
                room / (d.ticks.len() - 1) as f64
            } else {
                room
            };
        }
        let at = |t: f64| self.place(t, d, 0.0, room);
        let pairs = d.ticks.windows(2).map(|w| match w {
            [a, b] => (at(*b) - at(*a)).abs(),
            _ => room,
        });
        pairs.fold(room, f64::min)
    }
}
