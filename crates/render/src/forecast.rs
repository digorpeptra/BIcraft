//! Forecast of a line chart's series (the Analytics pane's "Forecast", `objects.forecast`):
//! BIcraft's own estimate of the values after the last point and of their interval.
//!
//! Microsoft Learn ("Use the Analytics pane", *Forecast*) names the settings (length, confidence
//! interval) and the visual, not the algorithm. BIcraft uses the textbook exponential smoothing
//! state space models with additive errors: Holt's linear trend, ETS(A,A,N), and with a season
//! length the additive Holt-Winters model, ETS(A,A,A) (R. J. Hyndman and G. Athanasopoulos,
//! *Forecasting: Principles and Practice*, chapter 8). With `e` the one-step error:
//!
//! ```text
//! e = y - (l + b + s[-m]);  l' = l + b + alpha e;  b' = b + beta e;  s' = s[-m] + gamma e
//! forecast(h) = l + h b + s[of its place in the season]
//! variance(h) = sigma^2 (1 + sum over j = 1..h-1 of c_j^2),  c_j = alpha + beta j + gamma [m divides j]
//! interval(h) = forecast(h) +/- z sqrt(variance(h)),  sigma^2 = SSE / (n - parameters)
//! ```
//!
//! The smoothing parameters and the starting level and trend are those of the least sum of squared
//! one-step errors (a grid, then a pattern search, the level and trend solved exactly for each: no
//! randomness); the starting seasonal terms come from the first two seasons. A point missing from
//! an even axis changes no state. Results are labelled as BIcraft's estimate wherever they are
//! shown (docs/formats/pbir.md "Chart specifics", docs/gaps.md G56).
//!
//! Role: evaluate value statistics

use bicraft_locale::calendar::{civil_from_serial, days_in_month, serial_from_civil};
use serde_json::Value;

/// Fewest values a forecast is made from: one more than Holt's four parameters.
pub const MIN_POINTS: usize = 5;
/// Most points of the axis, missing ones included.
pub const MAX_POINTS: usize = 100_000;
/// Most points forecast.
pub const MAX_STEPS: usize = 1_000;
/// Largest share of an even axis' points that may be missing (BIcraft's choice).
const MAX_MISSING: f64 = 0.4;

/// What a forecast is asked for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    /// Points forecast, from the one after the last point used.
    pub length: usize,
    /// Last points left out.
    pub ignore_last: usize,
    /// The interval's confidence, between 0 and 1.
    pub confidence: f64,
    /// Points in a season; `None`, 0 or 1: no season.
    pub season: Option<usize>,
}

/// One forecast point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Step {
    pub x: f64,
    pub value: f64,
    pub low: f64,
    pub high: f64,
}

/// A series' forecast.
#[derive(Debug, Clone, PartialEq)]
pub struct Forecast {
    /// The last point used, where the forecast line starts.
    pub from: (f64, f64),
    pub steps: Vec<Step>,
    /// Values used, and points missing from the axis between them.
    pub used: usize,
    pub missing: usize,
    pub model: Model,
}

/// The smoothing parameters found and the one-step errors' standard deviation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Model {
    pub alpha: f64,
    pub beta: f64,
    pub gamma: f64,
    pub sigma: f64,
    /// The level and the trend before the first point.
    pub start: (f64, f64),
}

/// Why a series has no forecast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Fewer values than the model's parameters need.
    FewPoints,
    /// More points than [`MAX_POINTS`].
    ManyPoints,
    /// The axis' values are not at even steps, or too many are missing.
    Uneven,
}

/// A category's place on a continuous axis: a number, or an ISO date's serial.
pub fn axis_value(x: &Value) -> Option<f64> {
    match x {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => crate::fmt::iso_serial(s),
        _ => None,
    }
    .filter(|t| t.is_finite() && t.abs() < 1e15)
}

/// The step between two points of an even axis.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Pace {
    /// A constant distance.
    Even(f64),
    /// Every so many months, on the same day or at the month's end.
    Months { every: i64, day: i64, end: bool },
}

fn months_of(x: f64) -> (i64, i64, i64) {
    let (y, m, d) = civil_from_serial(x.round() as i64);
    (y * 12 + m - 1, d, days_in_month(y, m))
}

impl Pace {
    /// The pace of the ascending values `xs` and each value's place on it, from 0.
    fn of(xs: &[f64], date: bool) -> Option<(Pace, Vec<usize>)> {
        let x0 = *xs.first()?;
        if date && let Some(p) = Pace::months(xs) {
            return Some(p);
        }
        let step = xs
            .windows(2)
            .filter_map(|w| Some(w.get(1)? - w.first()?))
            .fold(f64::INFINITY, f64::min);
        if !(step.is_finite() && step > 0.0) {
            return None;
        }
        let places = xs
            .iter()
            .map(|x| {
                let k = (x - x0) / step;
                ((k - k.round()).abs() < 1e-3 && k < MAX_POINTS as f64 * 2.0).then(|| k.round() as usize)
            })
            .collect::<Option<Vec<_>>>()?;
        Some((Pace::Even(step), places))
    }

    fn months(xs: &[f64]) -> Option<(Pace, Vec<usize>)> {
        if xs.iter().any(|x| (x - x.round()).abs() > 1e-7 || x.abs() > 4e6) {
            return None;
        }
        let at: Vec<(i64, i64, i64)> = xs.iter().map(|x| months_of(*x)).collect();
        let (m0, day, _) = *at.first()?;
        let end = at.iter().all(|(_, d, last)| d == last);
        if !end && at.iter().any(|(_, d, _)| *d != day) {
            return None;
        }
        let every = at
            .windows(2)
            .filter_map(|w| Some(w.get(1)?.0 - w.first()?.0))
            .min()
            .filter(|e| *e > 0)?;
        let places = at
            .iter()
            .map(|(m, ..)| {
                let k = m - m0;
                (k % every == 0)
                    .then(|| usize::try_from(k / every).ok())
                    .flatten()
            })
            .collect::<Option<Vec<_>>>()?;
        Some((Pace::Months { every, day, end }, places))
    }

    /// The value `h` steps after `x`.
    fn after(self, x: f64, h: usize) -> f64 {
        match self {
            Pace::Even(d) => x + d * h as f64,
            Pace::Months { every, day, end } => {
                let m = months_of(x).0 + every * h as i64;
                let (y, m) = (m.div_euclid(12), m.rem_euclid(12) + 1);
                let last = days_in_month(y, m);
                serial_from_civil(y, m, if end { last } else { day.min(last) }) as f64
            }
        }
    }
}

/// The states of the model: level, trend, seasonal terms (one per place in the season).
#[derive(Debug, Clone)]
struct States {
    l: f64,
    b: f64,
    s: Vec<f64>,
}

impl States {
    fn season(&self, t: usize) -> f64 {
        match self.s.len() {
            0 => 0.0,
            m => self.s.get(t % m).copied().unwrap_or(0.0),
        }
    }

    /// The seasonal terms before the first point, for a season of `m` (none under 2): each
    /// place's mean distance, over the first two seasons, from the line through their means.
    fn seasonal(ys: &[Option<f64>], m: usize) -> Vec<f64> {
        if m < 2 {
            return Vec::new();
        }
        let seen: Vec<(f64, f64)> = ys
            .iter()
            .take(m * 2)
            .enumerate()
            .filter_map(|(i, y)| y.map(|y| (i as f64 + 1.0, y)))
            .collect();
        let mean = |first: bool| {
            let half = || seen.iter().filter(|p| (p.0 <= m as f64) == first);
            let n = half().count().max(1) as f64;
            (
                half().map(|p| p.0).sum::<f64>() / n,
                half().map(|p| p.1).sum::<f64>() / n,
            )
        };
        let ((t1, y1), (t2, y2)) = (mean(true), mean(false));
        let b = if t2 > t1 { (y2 - y1) / (t2 - t1) } else { 0.0 };
        let l = y1 - b * t1;
        let mut sum = vec![(0.0f64, 0.0f64); m];
        for (t, y) in seen {
            if let Some(p) = sum.get_mut((t as usize).saturating_sub(1) % m) {
                p.0 += y - (l + b * t);
                p.1 += 1.0;
            }
        }
        sum.iter()
            .map(|(a, n)| if *n > 0.0 { a / n } else { 0.0 })
            .collect()
    }

    /// The level and trend before the first point that give the least sum of squared one-step
    /// errors with the parameters `p` and the seasonal terms `s`, and that sum. Each error is
    /// linear in both, so the sum is least where its two normal equations hold.
    fn start(ys: &[Option<f64>], s: &[f64], p: (f64, f64, f64)) -> (States, f64) {
        let of = |l: f64, b: f64, s: Vec<f64>| States { l, b, s };
        let mut data = of(0.0, 0.0, s.to_vec());
        let mut level = of(1.0, 0.0, vec![0.0; s.len()]);
        let mut trend = of(0.0, 1.0, vec![0.0; s.len()]);
        let (mut uu, mut uw, mut ww, mut ua, mut wa) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for (t, y) in ys.iter().enumerate() {
            let zero = y.map(|_| 0.0);
            let (a, u, w) = (
                data.step(t, *y, p),
                level.step(t, zero, p),
                trend.step(t, zero, p),
            );
            uu += u * u;
            uw += u * w;
            ww += w * w;
            ua += u * a;
            wa += w * a;
        }
        let det = uu * ww - uw * uw;
        let (l, b) = if det > 1e-12 * uu * ww {
            ((uw * wa - ww * ua) / det, (uw * ua - uu * wa) / det)
        } else if uu > 0.0 {
            (-ua / uu, 0.0)
        } else {
            (0.0, 0.0)
        };
        let start = of(l, b, s.to_vec());
        let sse = start.clone().run(ys, p);
        (start, sse)
    }

    /// The one-step error at point `t` (0 where its value is missing), the states moved past it.
    fn step(&mut self, t: usize, y: Option<f64>, (alpha, beta, gamma): (f64, f64, f64)) -> f64 {
        let level = self.l + self.b;
        let e = y.map_or(0.0, |y| y - (level + self.season(t)));
        self.l = level + alpha * e;
        self.b += beta * e;
        let m = self.s.len();
        if m > 0
            && let Some(s) = self.s.get_mut(t % m)
        {
            *s += gamma * e;
        }
        e
    }

    /// Runs the recursion over `ys`: the sum of the squared one-step errors.
    fn run(&mut self, ys: &[Option<f64>], p: (f64, f64, f64)) -> f64 {
        ys.iter()
            .enumerate()
            .map(|(t, y)| {
                let e = self.step(t, *y, p);
                e * e
            })
            .sum()
    }
}

/// The smoothing parameters of the shares `p`, each in 0..1: `alpha`, `beta` below it, `gamma`
/// below `1 - alpha` (the usual admissible region).
fn parameters(p: [f64; 3], seasonal: bool) -> (f64, f64, f64) {
    let [a, b, g] = p;
    (a, a * b, if seasonal { (1.0 - a) * g } else { 0.0 })
}

/// The parameters of the least sum of squared one-step errors.
fn fit(ys: &[Option<f64>], s: &[f64]) -> (f64, f64, f64) {
    const GRID: [f64; 5] = [0.01, 0.2, 0.45, 0.7, 0.95];
    let seasonal = !s.is_empty();
    let cost = |p: [f64; 3]| {
        let c = States::start(ys, s, parameters(p, seasonal)).1;
        if c.is_finite() { c } else { f64::INFINITY }
    };
    let mut best = ([0.01, 0.01, 0.01], f64::INFINITY);
    let gammas = if seasonal { GRID.as_slice() } else { &[0.01] };
    for a in GRID {
        for b in GRID {
            for g in gammas {
                let p = [a, b, *g];
                let c = cost(p);
                if c < best.1 {
                    best = (p, c);
                }
            }
        }
    }
    let mut step = 0.125;
    while step > 0.004 {
        let from = best;
        for k in 0..if seasonal { 3 } else { 2 } {
            for d in [-step, step] {
                let mut p = from.0;
                if let Some(x) = p.get_mut(k) {
                    *x = (*x + d).clamp(0.0001, 0.9999);
                }
                let c = cost(p);
                if c < best.1 {
                    best = (p, c);
                }
            }
        }
        if best.1 >= from.1 {
            step /= 2.0;
        }
    }
    parameters(best.0, seasonal)
}

/// The two-sided normal quantile of `confidence`: Abramowitz and Stegun, *Handbook of
/// Mathematical Functions*, formula 26.2.23 (error below 4.5e-4).
fn normal_quantile(confidence: f64) -> f64 {
    let c = if confidence.is_finite() {
        confidence.clamp(0.0, 0.9999)
    } else {
        0.95
    };
    let t = (-2.0 * ((1.0 - c) / 2.0).ln()).sqrt();
    (t - (2.515517 + 0.802853 * t + 0.010328 * t * t)
        / (1.0 + 1.432788 * t + 0.189269 * t * t + 0.001308 * t * t * t))
        .max(0.0)
}

/// The forecast of the points `(x, value)` of one series (any order; `date`: `x` are date
/// serials), or why there is none.
pub fn forecast(points: &[(f64, f64)], date: bool, p: &Params) -> Result<Forecast, Refusal> {
    let mut pts: Vec<(f64, f64)> = points
        .iter()
        .filter(|(x, y)| x.is_finite() && y.is_finite())
        .map(|(x, y)| (*x, y.clamp(-1e15, 1e15)))
        .collect();
    if pts.len() > MAX_POINTS {
        return Err(Refusal::ManyPoints);
    }
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let xs: Vec<f64> = pts.iter().map(|p| p.0).collect();
    if pts.len() < 2 {
        return Err(Refusal::FewPoints);
    }
    // the axis' own step, read before the last points are left out
    let (pace, places) = Pace::of(&xs, date).ok_or(Refusal::Uneven)?;
    let used = pts.len().saturating_sub(p.ignore_last);
    let m = p.season.filter(|m| *m > 1).unwrap_or(0);
    let (free, least) = match m {
        0 => (4, MIN_POINTS),
        m => (m.saturating_add(4), m.saturating_mul(2).max(m.saturating_add(5))),
    };
    if used < least {
        return Err(Refusal::FewPoints);
    }
    let (Some(last), Some(from)) = (
        places.get(used.saturating_sub(1)).copied(),
        pts.get(used.saturating_sub(1)).copied(),
    ) else {
        return Err(Refusal::FewPoints);
    };
    let n = last.saturating_add(1);
    let missing = n.saturating_sub(used);
    if n > MAX_POINTS {
        return Err(Refusal::ManyPoints);
    }
    if missing as f64 > n as f64 * MAX_MISSING {
        return Err(Refusal::Uneven);
    }
    let mut ys: Vec<Option<f64>> = vec![None; n];
    for (k, (_, y)) in places.iter().zip(&pts).take(used) {
        match ys.get_mut(*k) {
            Some(slot) if slot.is_none() => *slot = Some(*y),
            // two values at one place
            _ => return Err(Refusal::Uneven),
        }
    }
    let s = States::seasonal(&ys, m);
    let (alpha, beta, gamma) = fit(&ys, &s);
    let (mut st, _) = States::start(&ys, &s, (alpha, beta, gamma));
    let start = (st.l, st.b);
    let sse = st.run(&ys, (alpha, beta, gamma));
    let sigma = (sse / used.saturating_sub(free).max(1) as f64).sqrt();
    let z = normal_quantile(p.confidence);
    let mut spread = 1.0f64;
    let steps = (1..=p.length.min(MAX_STEPS))
        .map(|h| {
            let value = st.l + st.b * h as f64 + st.season(n - 1 + h);
            let half = z * sigma * spread.sqrt();
            let c = alpha + beta * h as f64 + if m > 0 && h.is_multiple_of(m) { gamma } else { 0.0 };
            spread += c * c;
            Step {
                x: pace.after(from.0, h),
                value,
                low: value - half,
                high: value + half,
            }
        })
        .filter(|s| s.x.is_finite() && s.low.is_finite() && s.high.is_finite())
        .collect();
    Ok(Forecast {
        from,
        steps,
        used,
        missing,
        model: Model {
            alpha,
            beta,
            gamma,
            sigma,
            start,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(length: usize) -> Params {
        Params {
            length,
            ignore_last: 0,
            confidence: 0.95,
            season: None,
        }
    }

    fn close(a: f64, b: f64, tol: f64) {
        assert!((a - b).abs() <= tol, "{a} is not {b}");
    }

    #[test]
    fn a_straight_line_goes_on_with_no_interval() {
        // y = 3 + 2x: every one-step error is 0, so the line goes on and its interval is empty
        let pts: Vec<(f64, f64)> = (0..12)
            .map(|x| (f64::from(x), 3.0 + 2.0 * f64::from(x)))
            .collect();
        let f = forecast(&pts, false, &params(3)).unwrap();
        assert_eq!(f.from, (11.0, 25.0));
        for (s, (x, y)) in f.steps.iter().zip([(12.0, 27.0), (13.0, 29.0), (14.0, 31.0)]) {
            close(s.x, x, 1e-9);
            close(s.value, y, 1e-6);
            close(s.high - s.low, 0.0, 1e-6);
        }
        // the last two points left out: the forecast starts after the third from last
        let f = forecast(
            &pts,
            false,
            &Params {
                ignore_last: 2,
                ..params(1)
            },
        )
        .unwrap();
        close(f.steps[0].x, 10.0, 1e-9);
        close(f.steps[0].value, 23.0, 1e-6);
    }

    #[test]
    fn the_recursion_is_holts() {
        // by hand, alpha 0.5, beta 0.2, from l = 10, b = 1:
        // y 13: e = 13 - 11 = 2, l = 11 + 1 = 12, b = 1.4
        // y 12: e = 12 - 13.4 = -1.4, l = 13.4 - 0.7 = 12.7, b = 1.12
        // missing: l = 13.82, b = 1.12
        // y 16: e = 16 - 14.94 = 1.06, l = 14.94 + 0.53 = 15.47, b = 1.332
        let mut s = States {
            l: 10.0,
            b: 1.0,
            s: Vec::new(),
        };
        let sse = s.run(&[Some(13.0), Some(12.0), None, Some(16.0)], (0.5, 0.2, 0.0));
        close(s.l, 15.47, 1e-12);
        close(s.b, 1.332, 1e-12);
        close(sse, 4.0 + 1.96 + 1.1236, 1e-12);
    }

    #[test]
    fn a_noisy_series_matches_the_closed_forms() {
        let ys = [
            10.0, 13.0, 11.0, 15.0, 14.0, 18.0, 16.0, 19.0, 21.0, 20.0, 24.0, 22.0,
        ];
        let pts: Vec<(f64, f64)> = ys.iter().enumerate().map(|(i, y)| (i as f64, *y)).collect();
        let f = forecast(&pts, false, &params(6)).unwrap();
        let Model {
            alpha: a,
            beta: b,
            sigma,
            start,
            ..
        } = f.model;
        // a plain run of Holt's equations from the states and parameters found;
        // sigma^2 = SSE / (12 - 4)
        let holt = |a: f64, b: f64, (mut l, mut t): (f64, f64)| {
            let mut sse = 0.0;
            for y in ys {
                let e = y - l - t;
                l = l + t + a * e;
                t += b * e;
                sse += e * e;
            }
            (l, t, sse)
        };
        let (l, t, sse) = holt(a, b, start);
        close(sigma, (sse / 8.0).sqrt(), 1e-9);
        for (i, s) in f.steps.iter().enumerate() {
            let h = i as f64 + 1.0;
            close(s.value, l + h * t, 1e-9);
            // the closed form of the variance of ETS(A,A,N) (Hyndman and Athanasopoulos,
            // chapter 8, "Forecasting with ETS models"); the normal quantile of 95 % is 1.95996
            let v = 1.0 + (h - 1.0) * (a * a + a * b * h + b * b * h * (2.0 * h - 1.0) / 6.0);
            close(
                (s.high - s.low) / 2.0,
                1.95996 * sigma * v.sqrt(),
                1e-3 * sigma * v.sqrt(),
            );
        }
        // nothing near the starting states does better, and no parameters of a fine grid with
        // these states do much better
        for (dl, dt) in [
            (0.1, 0.0),
            (-0.1, 0.0),
            (0.0, 0.01),
            (0.0, -0.01),
            (0.1, -0.01),
            (-0.1, 0.01),
        ] {
            assert!(holt(a, b, (start.0 + dl, start.1 + dt)).2 > sse, "{dl} {dt}");
        }
        for i in 1..50 {
            for j in 1..50 {
                let (x, y) = (f64::from(i) / 50.0, f64::from(j) / 50.0);
                let c = holt(x, x * y, start).2;
                assert!(c > sse * 0.98, "alpha {x}, share {y}: {c} against {sse}");
            }
        }
    }

    #[test]
    fn one_spike_does_not_carry_the_forecast_away() {
        let mut pts: Vec<(f64, f64)> = (0..12)
            .map(|i| (f64::from(i), 100.0 + f64::from(i % 3)))
            .collect();
        pts[6].1 = 190.0;
        let f = forecast(&pts, false, &params(3)).unwrap();
        // the values but the spike lie in 100..102: the forecast stays by them, the spike in reach
        assert!(f.steps.iter().all(|s| (90.0..120.0).contains(&s.value)), "{f:?}");
        assert!(f.steps.iter().all(|s| s.high - s.low > 50.0), "{f:?}");
    }

    #[test]
    fn a_season_repeats() {
        // a line plus a pattern of four that sums to zero: the model holds it exactly
        let y = |t: usize| 50.0 + 0.5 * t as f64 + [6.0, -2.0, -5.0, 1.0][t % 4];
        let pts: Vec<(f64, f64)> = (0..16).map(|t| (t as f64, y(t))).collect();
        let f = forecast(
            &pts,
            false,
            &Params {
                season: Some(4),
                ..params(5)
            },
        )
        .unwrap();
        for (i, s) in f.steps.iter().enumerate() {
            close(s.value, y(16 + i), 0.2);
        }
        // without the season the same points give another forecast, with a wide interval
        let g = forecast(&pts, false, &params(5)).unwrap();
        assert!(g.steps[0].high - g.steps[0].low > 2.0 * (f.steps[0].high - f.steps[0].low));
        // two whole seasons at least
        assert_eq!(
            forecast(
                &pts[..8],
                false,
                &Params {
                    season: Some(4),
                    ..params(5)
                }
            )
            .unwrap_err(),
            Refusal::FewPoints
        );
    }

    #[test]
    fn dates_go_on_by_the_calendar() {
        let at = |y, m, d| serial_from_civil(y, m, d) as f64;
        let firsts: Vec<(f64, f64)> = (0..14)
            .map(|k| (at(2025 + k / 12, k % 12 + 1, 1), k as f64))
            .collect();
        let f = forecast(&firsts, true, &params(2)).unwrap();
        assert_eq!([f.steps[0].x, f.steps[1].x], [at(2026, 3, 1), at(2026, 4, 1)]);
        let ends: Vec<(f64, f64)> = (0..12)
            .map(|k| (at(2025, k + 1, days_in_month(2025, k + 1)), k as f64))
            .collect();
        let f = forecast(&ends, true, &params(2)).unwrap();
        assert_eq!([f.steps[0].x, f.steps[1].x], [at(2026, 1, 31), at(2026, 2, 28)]);
        // working days: the weekends are missing points, not an uneven axis
        let monday = at(2026, 1, 5);
        let week: Vec<(f64, f64)> = (0..28)
            .filter(|d| d % 7 < 5)
            .map(|d| (monday + f64::from(d), f64::from(d)))
            .collect();
        let f = forecast(&week, true, &params(1)).unwrap();
        assert_eq!((f.used, f.missing), (20, 6));
        close(f.steps[0].value, 26.0, 1e-6);
    }

    #[test]
    fn what_cannot_be_forecast_is_refused() {
        let pts = |xs: &[f64]| xs.iter().map(|x| (*x, *x)).collect::<Vec<_>>();
        let few = forecast(&pts(&[1.0, 2.0, 3.0, 4.0]), false, &params(3));
        assert_eq!(few.unwrap_err(), Refusal::FewPoints);
        assert_eq!(forecast(&[], true, &params(3)).unwrap_err(), Refusal::FewPoints);
        let uneven = forecast(&pts(&[1.0, 2.0, 3.5, 4.1, 9.0, 11.0]), false, &params(3));
        assert_eq!(uneven.unwrap_err(), Refusal::Uneven);
        let sparse = forecast(&pts(&[1.0, 2.0, 30.0, 31.0, 90.0, 91.0]), false, &params(3));
        assert_eq!(sparse.unwrap_err(), Refusal::Uneven);
        let double = forecast(&pts(&[1.0, 2.0, 2.0, 3.0, 4.0, 5.0]), false, &params(3));
        assert_eq!(double.unwrap_err(), Refusal::Uneven);
        // hostile numbers stay finite and bounded
        let wild: Vec<(f64, f64)> = (0..20)
            .map(|i| (f64::from(i), if i % 2 == 0 { 1e300 } else { -1e300 }))
            .collect();
        let p = Params {
            length: usize::MAX,
            ignore_last: 1,
            confidence: f64::NAN,
            season: Some(usize::MAX),
        };
        assert!(forecast(&wild, true, &p).is_err());
        let f = forecast(&wild, false, &Params { season: Some(3), ..p }).unwrap();
        assert!(f.steps.len() <= MAX_STEPS && f.steps.iter().all(|s| s.high.is_finite()));
        assert!(forecast(&[(1.0, 1.0); 9], true, &params(1)).is_err());
    }
}
