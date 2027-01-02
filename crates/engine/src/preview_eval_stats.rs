//! Statistical distributions of the DAX evaluator ([`super`]): `NORM.DIST`, `NORM.INV`,
//! `NORM.S.DIST`, `NORM.S.INV`, `CHISQ.DIST`, `CHISQ.DIST.RT`, `CHISQ.INV`, `CHISQ.INV.RT`, `T.DIST`,
//! `T.DIST.2T`, `T.DIST.RT`, `T.INV`, `T.INV.2T`, `BETA.DIST`, `BETA.INV`, `EXPON.DIST`,
//! `POISSON.DIST`, `CONFIDENCE.NORM`, `CONFIDENCE.T`.
//!
//! Role: evaluate dax-expression number
//!
//! What each function computes, the arguments that are rounded and those that are an error are those
//! of its page of the public DAX reference (learn.microsoft.com/dax, `<name>-function-dax`, read
//! 2026-12-23), whose examples are the tests. The distributions are computed from their definitions:
//! the regularized incomplete gamma function by its power series and its continued fraction (NIST
//! Digital Library of Mathematical Functions, dlmf.nist.gov, 8.11.4 and 8.9.2), the incomplete beta
//! function by its continued fraction (8.17.22), the gamma function by Stirling's series (5.11.1);
//! the inverses by Newton's method kept between two bounds.
//!
//! Degrees of freedom that are not whole are rounded by `T.DIST`, and the parameters of the beta distribution are taken as they are
//! (Power BI Desktop 2.161.851.0, 2027-01-01; `BETA.INV` is the inverse, its page says). Left open by the pages, so refused: such
//! degrees in the other functions of the t distribution. A blank is 0; a result that is not a finite number is an
//! error ([`super::math`]).

use bicraft_dax::ast::Expr;

use super::super::Fail;
use super::math::round_half_away;
use super::values::Reads;
use super::{Scope, V, dax_error, num, truth, unsupported};

/// Functions this module evaluates.
pub(super) fn handles(up: &str) -> bool {
    matches!(
        up,
        "NORM.DIST"
            | "NORM.INV"
            | "NORM.S.DIST"
            | "NORM.S.INV"
            | "CHISQ.DIST"
            | "CHISQ.DIST.RT"
            | "CHISQ.INV"
            | "CHISQ.INV.RT"
            | "T.DIST"
            | "T.DIST.2T"
            | "T.DIST.RT"
            | "T.INV"
            | "T.INV.2T"
            | "BETA.DIST"
            | "BETA.INV"
            | "EXPON.DIST"
            | "POISSON.DIST"
            | "CONFIDENCE.NORM"
            | "CONFIDENCE.T"
    )
}

/// Most terms of a series or a continued fraction: enough for 10^10 degrees of freedom.
const MAX_TERMS: usize = 2_000_000;

/// The smallest number a denominator of a continued fraction is let fall to.
const TINY: f64 = 1e-300;

/// Most events, degrees of freedom, `alpha` or `beta`: [`MAX_TERMS`] are not enough past it.
const MOST: f64 = 1e10;

/// Most events of a Poisson distribution: a double holds one more of them.
const MOST_EVENTS: f64 = 1e15;

/// From this argument on, Stirling's series gives the gamma function to the last digits.
const LARGE: f64 = 15.0;

fn half_ln_tau() -> f64 {
    0.5 * std::f64::consts::TAU.ln()
}

/// What Stirling's formula lacks of `ln Γ(x)`, for `x` of [`LARGE`] or more.
fn stirling_rest(x: f64) -> f64 {
    let y = 1.0 / (x * x);
    (1.0 / 12.0
        + y * (-1.0 / 360.0
            + y * (1.0 / 1260.0 + y * (-1.0 / 1680.0 + y * (1.0 / 1188.0 - y * 691.0 / 360_360.0)))))
        / x
}

/// `ln Γ(x)`, `x > 0`.
fn ln_gamma(x: f64) -> f64 {
    let (mut x, mut product) = (x, 1.0f64);
    while x < LARGE {
        product *= x;
        x += 1.0;
    }
    (x - 0.5) * x.ln() - x + half_ln_tau() + stirling_rest(x) - product.ln()
}

/// `ln Γ(a + b) - ln Γ(a)`, whose two terms hide the difference when `a` is large.
fn ln_gamma_step(a: f64, b: f64) -> f64 {
    if a < LARGE {
        return ln_gamma(a + b) - ln_gamma(a);
    }
    b * a.ln() + (a + b - 0.5) * (b / a).ln_1p() - b + stirling_rest(a + b) - stirling_rest(a)
}

/// `x - ln(1 + x)`, whose two terms hide the difference when `x` is small.
fn away(x: f64) -> f64 {
    // (what is not a number goes here too: the series would never end on it)
    if x.is_nan() || x.abs() > 0.1 {
        return x - x.ln_1p();
    }
    let (mut power, mut total, mut k) = (x * x, 0.0f64, 2.0f64);
    loop {
        let next = total + power / k;
        if next == total {
            return total;
        }
        total = next;
        power *= -x;
        k += 1.0;
    }
}

/// `z^a e^-z / Γ(a + 1)`: the probability of `a` events of a Poisson distribution of mean `z`.
fn poisson(a: f64, z: f64) -> f64 {
    if a == 0.0 {
        (-z).exp()
    } else if z == 0.0 {
        0.0
    } else if a < LARGE {
        (a * z.ln() - z - ln_gamma(a + 1.0)).exp()
    } else {
        (-a * away((z - a) / a) - stirling_rest(a)).exp() / (std::f64::consts::TAU * a).sqrt()
    }
}

/// The regularized incomplete gamma functions `(P(a, z), Q(a, z))`, whose sum is 1.
fn gamma_parts(a: f64, z: f64) -> (f64, f64) {
    if z <= 0.0 {
        return (0.0, 1.0);
    }
    if z.is_infinite() {
        return (1.0, 0.0);
    }
    let head = poisson(a, z);
    if z < a + 1.0 {
        let (mut term, mut total, mut n) = (1.0f64, 1.0f64, a);
        for _ in 0..MAX_TERMS {
            n += 1.0;
            term *= z / n;
            total += term;
            if term <= total * 1e-17 {
                break;
            }
        }
        let p = head * total;
        (p, 1.0 - p)
    } else {
        let mut b = z + 1.0 - a;
        let (mut c, mut d) = (1.0 / TINY, 1.0 / b);
        let mut h = d;
        for i in 1..MAX_TERMS {
            let i = i as f64;
            let an = -i * (i - a);
            b += 2.0;
            d = an * d + b;
            d = 1.0 / if d.abs() < TINY { TINY } else { d };
            c = b + an / c;
            c = if c.abs() < TINY { TINY } else { c };
            h *= c * d;
            if (c * d - 1.0).abs() < 1e-16 {
                break;
            }
        }
        let q = head * a * h;
        (1.0 - q, q)
    }
}

/// `Q(a, z)` of an `a` above [`MOST`], by the expansion that holds whatever `z` is (dlmf.nist.gov, 8.12.4 and 8.12.7): half the
/// complementary error function of `η √(a/2)`, `η²/2` being `μ - ln(1 + μ)` and `μ` what `z/a` is more than 1, and a rest whose
/// first term is enough for such an `a`.
fn gamma_above(a: f64, z: f64) -> f64 {
    if z <= 0.0 {
        return 1.0;
    }
    let mu = (z - a) / a;
    let half = away(mu);
    let eta = (2.0 * half).sqrt().copysign(mu);
    // (`1/μ - 1/η`, by its series around 0: farther away the exponential leaves nothing of it)
    let first = -1.0 / 3.0 + eta * (1.0 / 12.0 - eta * (2.0 / 135.0 - eta / 864.0));
    let rest = (-a * half).exp() * first / (std::f64::consts::TAU * a).sqrt();
    (normal(-eta * a.sqrt()) + if rest.is_finite() { rest } else { 0.0 }).clamp(0.0, 1.0)
}

/// `ln(x^a y^b / B(a, b))`, `y` being `1 - x`.
fn ln_beta_head(a: f64, b: f64, x: f64, y: f64) -> f64 {
    let n = a + b;
    if a >= LARGE && b >= LARGE {
        let (x0, y0) = (a / n, b / n);
        return -(a * away((x - x0) / x0) + b * away((y - y0) / y0)) + 0.5 * (a * y0).ln()
            - half_ln_tau()
            - (stirling_rest(a) + stirling_rest(b) - stirling_rest(n));
    }
    let ln = |v: f64, other: f64| if v > 0.5 { (-other).ln_1p() } else { v.ln() };
    let (large, small) = if a >= b { (a, b) } else { (b, a) };
    a * ln(x, y) + b * ln(y, x) + ln_gamma_step(large, small) - ln_gamma(small)
}

/// The regularized incomplete beta function `I_x(a, b)`, `y` being `1 - x`.
fn beta_part(a: f64, b: f64, x: f64, y: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if y <= 0.0 {
        return 1.0;
    }
    // (`x` above the mean, told by the smaller of the two, which keeps its digits)
    let above = if x > 0.5 {
        y < (b + 1.0) / (a + b + 2.0)
    } else {
        x > (a + 1.0) / (a + b + 2.0)
    };
    if above {
        return 1.0 - beta_part_low(b, a, y, x);
    }
    beta_part_low(a, b, x, y)
}

/// [`beta_part`] below its mean, where the continued fraction converges fast. It is the even part
/// (dlmf.nist.gov, 1.12(iv)) of 8.17.22, whose terms then hold `a y - b x` instead of differences that
/// lose their digits when `a` is large and `x` near 1: `G₀ + α₁/(G₁ + α₂/(G₂ + …))`, with
/// `Gₘ = m + m(b-m)x/(a+2m-1) + (a+m)/(a+2m+1) · (a y - b x + 1 + m(1+y))` (`G₀` without its first
/// two terms) and `αₘ = m(b-m)x² (a+m-1)(a+b+m-1)/(a+2m-1)²`.
fn beta_part_low(a: f64, b: f64, x: f64, y: f64) -> f64 {
    let keep = |v: f64| if v.abs() < TINY { TINY } else { v };
    let apart = a * y - b * x + 1.0;
    let mut f = keep(a / (a + 1.0) * apart);
    let (mut c, mut d) = (f, 0.0f64);
    for m in 1..MAX_TERMS {
        let m = m as f64;
        let odd = a + 2.0 * m - 1.0;
        let by = m * (b - m) * x;
        let alpha = by * x * ((a + m - 1.0) / odd) * ((a + b + m - 1.0) / odd);
        let g = m + by / odd + (a + m) / (odd + 2.0) * (apart + m * (1.0 + y));
        d = 1.0 / keep(g + alpha * d);
        c = keep(g + alpha / c);
        f *= c * d;
        if (c * d - 1.0).abs() < 1e-16 {
            break;
        }
    }
    ln_beta_head(a, b, x, y).exp() / f
}

/// The probability under a standard normal distribution below `z`.
fn normal(z: f64) -> f64 {
    let (p, q) = gamma_parts(0.5, z * z / 2.0);
    if z < 0.0 { q / 2.0 } else { 0.5 + p / 2.0 }
}

fn normal_density(z: f64) -> f64 {
    (-z * z / 2.0).exp() / std::f64::consts::TAU.sqrt()
}

/// The probability of a t distribution of `v` degrees of freedom outside `-t` to `t`.
fn t_tails(t: f64, v: f64) -> f64 {
    if t.is_infinite() {
        return 0.0;
    }
    let s = t * t;
    if v / t.abs() / t.abs() < 1e-100 {
        // `v / (v + s)`, which nears the smallest double, is `v / s`: the first term of the incomplete
        // beta function by its logarithm, the others being nothing beside it
        let a = v / 2.0;
        let ln_x = v.ln() - 2.0 * t.abs().ln();
        return (a * ln_x + ln_gamma_step(a, 0.5) - ln_gamma(0.5)).exp() / a;
    }
    beta_part(v / 2.0, 0.5, v / (v + s), s / (v + s))
}

fn t_density(t: f64, v: f64) -> f64 {
    (ln_gamma_step(v / 2.0, 0.5) - (v + 1.0) / 2.0 * (t * t / v).ln_1p()).exp()
        / (v.sqrt() * std::f64::consts::PI.sqrt())
}

fn chi_density(x: f64, k: f64) -> f64 {
    if x == 0.0 {
        // (infinite for one degree of freedom)
        return if k == 2.0 {
            0.5
        } else if k < 2.0 {
            f64::INFINITY
        } else {
            0.0
        };
    }
    poisson(k / 2.0, x / 2.0) * k / (2.0 * x)
}

/// Where `f`, which only grows (`rising`) or only falls, is `target`, from 0 up: `f` gives its value
/// and its slope. Newton's method, a halving where it would leave the bounds; `None`: `f` does not
/// reach it.
fn solve(target: f64, rising: bool, top: Option<f64>, f: impl Fn(f64) -> (f64, f64)) -> Option<f64> {
    let past = |x: f64| (f(x).0 >= target) == rising;
    let mut hi = top.unwrap_or(1.0);
    while top.is_none() && !past(hi) {
        hi *= 2.0;
        if !hi.is_finite() {
            return None;
        }
    }
    let mut lo = 0.0f64;
    let mut x = lo + (hi - lo) / 2.0;
    for _ in 0..2_000 {
        let (value, slope) = f(x);
        if value == target {
            return Some(x);
        }
        if (value > target) == rising {
            hi = x;
        } else {
            lo = x;
        }
        let step = x - (value - target) / slope;
        let next = if step > lo && step < hi {
            step
        } else {
            lo + (hi - lo) / 2.0
        };
        if (next - x).abs() <= 4.0 * f64::EPSILON * next.abs() {
            return Some(next);
        }
        x = next;
    }
    Some(x)
}

/// The `z` a standard normal distribution is below with the probability `p`, 0 to 1 excluded.
fn normal_inverse(p: f64) -> Option<f64> {
    let tail = p.min(1.0 - p);
    if tail == 0.5 {
        return Some(0.0);
    }
    let z = solve(tail, false, None, |z| (normal(-z), -normal_density(z)))?;
    Some(if p < 0.5 { -z } else { z })
}

/// The `t` such that the probability outside `-t` to `t` is `p`.
fn t_inverse(p: f64, v: f64) -> Option<f64> {
    if p >= 1.0 {
        return Some(0.0);
    }
    solve(p, false, None, |t| (t_tails(t, v), -2.0 * t_density(t, v)))
}

/// The `x` a chi-squared distribution is below (or above, `right`) with the probability `p`.
fn chi_inverse(p: f64, k: f64, right: bool) -> Option<f64> {
    let (p, right) = if p > 0.5 { (1.0 - p, !right) } else { (p, right) };
    if p == 0.0 {
        return (!right).then_some(0.0);
    }
    solve(p, !right, None, |x| {
        let (below, above) = gamma_parts(k / 2.0, x / 2.0);
        let slope = chi_density(x, k);
        if right { (above, -slope) } else { (below, slope) }
    })
}

/// The value of a function of [`handles`]; `flag`: its `cumulative`.
fn distribution(up: &str, a: &[f64], flag: bool) -> Result<f64, Fail> {
    let n = |i: usize| a.get(i).copied().unwrap_or(0.0);
    let check = |ok: bool, what: &str| -> Result<(), Fail> {
        if ok {
            Ok(())
        } else {
            dax_error(format!("{up}(): {what}"))
        }
    };
    let probability = |p: f64| check(p > 0.0 && p < 1.0, "the probability is not between 0 and 1");
    let deviation = |s: f64| check(s > 0.0, "the standard deviation is not above 0");
    let chi_freedom = |v: f64| -> Result<f64, Fail> {
        let v = round_half_away(v);
        check(
            (1.0..=MOST).contains(&v),
            "the degrees of freedom are not 1 to 10^10",
        )?;
        Ok(v)
    };
    let freedom = |v: f64| -> Result<f64, Fail> {
        check(v >= 1.0, "the degrees of freedom are less than 1")?;
        if v.fract() != 0.0 {
            return unsupported(format!(
                "{up}() with degrees of freedom that are not whole: the reference does not say how they \
                 are rounded"
            ));
        }
        Ok(v)
    };
    let found = |x: Option<f64>| x.unwrap_or(f64::NAN);
    Ok(match up {
        "NORM.S.DIST" if flag => normal(n(0)),
        "NORM.S.DIST" => normal_density(n(0)),
        "NORM.DIST" => {
            deviation(n(2))?;
            let z = (n(0) - n(1)) / n(2);
            if flag { normal(z) } else { normal_density(z) / n(2) }
        }
        "NORM.S.INV" => {
            probability(n(0))?;
            found(normal_inverse(n(0)))
        }
        "NORM.INV" => {
            probability(n(0))?;
            deviation(n(2))?;
            n(1) + n(2) * found(normal_inverse(n(0)))
        }
        "CHISQ.DIST" | "CHISQ.DIST.RT" => {
            check(n(0) >= 0.0, "the value is negative")?;
            let k = chi_freedom(n(1))?;
            let (below, above) = gamma_parts(k / 2.0, n(0) / 2.0);
            match (up, flag) {
                ("CHISQ.DIST.RT", _) => above,
                (_, true) => below,
                (_, false) => chi_density(n(0), k),
            }
        }
        "CHISQ.INV" | "CHISQ.INV.RT" => {
            check((0.0..=1.0).contains(&n(0)), "the probability is not 0 to 1")?;
            found(chi_inverse(n(0), chi_freedom(n(1))?, up == "CHISQ.INV.RT"))
        }
        "T.DIST" => {
            // (rounded: 2.5 degrees are 3 in Power BI Desktop; the other functions were not asked)
            check(n(1) >= 1.0, "the degrees of freedom are less than 1")?;
            let v = round_half_away(n(1));
            let tail = t_tails(n(0), v) / 2.0;
            match flag {
                false => t_density(n(0), v),
                true if n(0) < 0.0 => tail,
                true => 1.0 - tail,
            }
        }
        "T.DIST.RT" => {
            let tail = t_tails(n(0), freedom(n(1))?) / 2.0;
            if n(0) < 0.0 { 1.0 - tail } else { tail }
        }
        "T.DIST.2T" => {
            let v = freedom(n(1))?;
            if n(0) < 0.0 {
                return unsupported("T.DIST.2T() of a negative number: the reference does not say");
            }
            t_tails(n(0), v)
        }
        "T.INV" => {
            probability(n(0))?;
            let t = found(t_inverse(2.0 * n(0).min(1.0 - n(0)), freedom(n(1))?));
            if n(0) < 0.5 { -t } else { t }
        }
        "T.INV.2T" => {
            check(
                n(0) > 0.0 && n(0) <= 1.0,
                "the probability is not above 0, up to 1",
            )?;
            found(t_inverse(n(0), freedom(n(1))?))
        }
        "BETA.DIST" | "BETA.INV" => {
            let dist = up == "BETA.DIST";
            // (BETA.DIST has `cumulative` before the bounds; it is not in `a`)
            let (alpha, beta) = (n(1), n(2));
            let (low, high) = (n(3), a.get(4).copied().unwrap_or(1.0));
            check(alpha > 0.0 && beta > 0.0, "alpha and beta must be above 0")?;
            if alpha > MOST || beta > MOST {
                return unsupported(format!("{up}() with an alpha or a beta above 10^10"));
            }
            check(low < high, "the bounds are not in order")?;
            check((high - low).is_finite(), "the bounds are not finite numbers")?;
            if dist {
                check(
                    (low..=high).contains(&n(0)),
                    "the value is not between the bounds",
                )?;
                let (x, y) = ((n(0) - low) / (high - low), (high - n(0)) / (high - low));
                if flag {
                    beta_part(alpha, beta, x, y)
                } else {
                    // at a bound, the power of 0 is 0 when it is above 0, and infinite below
                    let density = match (x == 0.0, y == 0.0) {
                        (true, _) if alpha < 1.0 => f64::NAN,
                        (_, true) if beta < 1.0 => f64::NAN,
                        // (an error in Power BI Desktop, though the density is 1 everywhere; no other was asked at a bound)
                        (true, _) if alpha == 1.0 && beta == 1.0 => f64::NAN,
                        (true, _) if alpha == 1.0 => beta,
                        (_, true) if beta == 1.0 => alpha,
                        (true, _) | (_, true) => 0.0,
                        _ => ln_beta_head(alpha, beta, x, y).exp() / (x * y),
                    };
                    density / (high - low)
                }
            } else {
                // (the page refuses a probability above 1; the engine refused 1 too)
                probability(n(0))?;
                let x = found(solve(n(0), true, Some(1.0), |x| {
                    let head = ln_beta_head(alpha, beta, x, 1.0 - x).exp();
                    (beta_part(alpha, beta, x, 1.0 - x), head / (x * (1.0 - x)))
                }));
                low + x * (high - low)
            }
        }
        "EXPON.DIST" => {
            check(n(0) >= 0.0, "the value is negative")?;
            check(n(1) > 0.0, "lambda is not above 0")?;
            let power = -n(1) * n(0);
            if flag { -power.exp_m1() } else { n(1) * power.exp() }
        }
        "POISSON.DIST" => {
            let x = round_half_away(n(0));
            check(x >= 0.0, "the number of events is negative")?;
            check(n(1) >= 0.0, "the mean is negative")?;
            if x > MOST_EVENTS {
                return unsupported("POISSON.DIST() of more than 10^15 events");
            }
            if flag && x > MOST {
                gamma_above(x + 1.0, n(1))
            } else if flag {
                gamma_parts(x + 1.0, n(1)).1
            } else {
                poisson(x, n(1))
            }
        }
        _ => {
            let (alpha, sd, size) = (n(0), n(1), round_half_away(n(2)));
            check(alpha > 0.0 && alpha < 1.0, "alpha is not between 0 and 1")?;
            deviation(sd)?;
            check(size >= 1.0, "the sample size is less than 1")?;
            let half = if up == "CONFIDENCE.NORM" {
                found(normal_inverse(alpha / 2.0)).abs()
            } else {
                check(size != 1.0, "a sample of 1 has no standard error")?;
                found(t_inverse(alpha, size - 1.0))
            };
            half * sd / size.sqrt()
        }
    })
}

/// A function of [`handles`].
pub(super) fn function<'c, 'a: 'c, R: Reads<'c, 'a>>(
    r: &mut R,
    up: &str,
    args: &[Option<Expr>],
    s: &Scope,
) -> Result<V, Fail> {
    let logical = match up {
        "NORM.S.DIST" => Some(1),
        "CHISQ.DIST" | "T.DIST" | "EXPON.DIST" | "POISSON.DIST" => Some(2),
        "NORM.DIST" | "BETA.DIST" => Some(3),
        _ => None,
    };
    // (a call may take milliseconds, and a row's others none: the time is looked at here)
    r.eng().tick(0)?;
    let mut flag = false;
    let mut values = Vec::with_capacity(args.len());
    for (i, a) in args.iter().enumerate() {
        let v = match a {
            Some(e) => r.scalar(e, s)?,
            None => V::Blank,
        };
        if logical == Some(i) {
            flag = truth(&v)?;
        } else {
            values.push(num(&v)?.unwrap_or(0.0));
        }
    }
    let x = distribution(up, &values, flag)?;
    if x.is_finite() {
        Ok(V::Num(x))
    } else {
        dax_error(format!("{up}(): the result is not a number"))
    }
}
