//! `LINEST` and `LINESTX` of the DAX evaluator ([`super`]): the line of least squares through the rows
//! of a table, with its statistics.
//!
//! Role: evaluate dax-expression table
//!
//! The columns, their names and what they hold follow the two functions' pages of the public DAX
//! reference (learn.microsoft.com/dax, `linest-function-dax` and `linestx-function-dax`, read
//! 2026-12-23). The line is found on the values less their means by Gram-Schmidt's method (twice over,
//! which keeps the digits of columns that nearly depend on each other). Refused, the pages not
//! telling: a row without a value, `const` FALSE (the standard error of an intercept that is not
//! computed), columns that depend on each other, and as many coefficients as rows.

#[cfg(test)]
use super::Scope;
#[cfg(test)]
use super::need;
#[cfg(test)]
use super::truth;
use std::borrow::Cow;

use bicraft_dax::ast::Expr;
use bicraft_model::DataType;
use bicraft_scan::pool;

use super::super::Fail;
use super::{Engine, TCol, Tab, V, dax_error, num, unsupported};

/// The part of a column's length left once the others are taken out under which it depends on them.
const DEPENDENT: f64 = 1e-10;

/// A line of least squares: `y = Σ slopes[i]·x[i] + intercept`.
#[derive(Debug, PartialEq)]
struct Line {
    slopes: Vec<f64>,
    intercept: f64,
    slope_errors: Vec<f64>,
    intercept_error: f64,
    explained: f64,
    rest: f64,
    freedom: f64,
}

/// Numbers of a task.
const TASK: usize = 1 << 16;
/// Numbers computed, then added, at once.
const BLOCK: usize = 512;

fn part(a: &[f64], t: usize) -> &[f64] {
    let from = t.saturating_mul(TASK);
    a.get(from..from.saturating_add(TASK).min(a.len())).unwrap_or(&[])
}

/// The sum of `f(x, y)` over two columns, rounded once.
fn summed(a: &[f64], b: &[f64], f: impl Fn(f64, f64) -> f64 + Sync) -> f64 {
    let own = |t: usize| {
        let mut sum = bicraft_scan::RealSum::NEW;
        let mut made = [0.0f64; BLOCK];
        for (xs, ys) in part(a, t).chunks(BLOCK).zip(part(b, t).chunks(BLOCK)) {
            let mut n = 0usize;
            for (to, (x, y)) in made.iter_mut().zip(xs.iter().zip(ys)) {
                *to = f(*x, *y);
                n = n.saturating_add(1);
            }
            sum.add_all(made.get(..n).unwrap_or(&[]));
        }
        sum
    };
    let tasks = a.len().div_ceil(TASK);
    if tasks <= 1 {
        return own(0).value();
    }
    let mut sum = bicraft_scan::RealSum::NEW;
    let parts = pool::map(tasks, own).unwrap_or_else(|| (0..tasks).map(own).collect());
    parts.iter().for_each(|s| sum.merge(s));
    sum.value()
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    summed(a, b, |x, y| x * y)
}

fn mean(a: &[f64]) -> f64 {
    summed(a, a, |x, _| x) / a.len() as f64
}

/// `f` of each number of `a` and the one beside it in `b`.
fn beside(a: &[f64], b: &[f64], f: impl Fn(f64, f64) -> f64 + Sync) -> Vec<f64> {
    pool::table(a.len(), |i| match (a.get(i), b.get(i)) {
        (Some(x), Some(y)) => f(*x, *y),
        _ => 0.0,
    })
}

/// `a` with `by` times `b` taken off.
fn take(a: &[f64], b: &[f64], by: f64) -> Vec<f64> {
    beside(a, b, |x, y| x - by * y)
}

/// The line through the points of ordinates `y` and abscissas `xs` (one column each); `None`: the
/// columns depend on each other.
fn line(y: &[f64], xs: &[Cow<'_, [f64]>]) -> Option<Line> {
    let n = y.len() as f64;
    let k = xs.len();
    let (y_mean, means): (f64, Vec<f64>) = (mean(y), xs.iter().map(|x| mean(x)).collect());
    let mut rest = beside(y, y, |v, _| v - y_mean);
    let all = dot(&rest, &rest);
    // the columns at right angles to each other (`units`, of length 1) and what makes each `x` of
    // them (`r[i][j]`, `j <= i`)
    let mut units: Vec<Vec<f64>> = Vec::with_capacity(k);
    let mut r: Vec<Vec<f64>> = Vec::with_capacity(k);
    let mut along = Vec::with_capacity(k);
    for (x, m) in xs.iter().zip(&means) {
        let mut v = beside(x, x, |a, _| a - m);
        let size = dot(&v, &v).sqrt();
        let mut parts = vec![0.0f64; units.len()];
        for _ in 0..2 {
            for (u, p) in units.iter().zip(parts.iter_mut()) {
                let d = dot(u, &v);
                v = take(&v, u, d);
                *p += d;
            }
        }
        let left = dot(&v, &v).sqrt();
        if left <= size * DEPENDENT || left == 0.0 {
            return None;
        }
        v = beside(&v, &v, |a, _| a / left);
        parts.push(left);
        let d = dot(&v, &rest);
        rest = take(&rest, &v, d);
        along.push(d);
        units.push(v);
        r.push(parts);
    }
    // solves `Σ_i r[i][j] c[i] = b[j]` from the last column back
    let solve = |b: &[f64]| -> Option<Vec<f64>> {
        let mut c = vec![0.0f64; k];
        for j in (0..k).rev() {
            let mut v = *b.get(j)?;
            for i in j + 1..k {
                v -= r.get(i)?.get(j)? * c.get(i)?;
            }
            *c.get_mut(j)? = v / r.get(j)?.get(j)?;
        }
        Some(c)
    };
    let slopes = solve(&along)?;
    let intercept = y_mean - dot(&slopes, &means);
    let left = dot(&rest, &rest);
    let freedom = n - k as f64 - 1.0;
    let variance = left / freedom;
    // the inverse of the products of the columns is `Σ_j w_j w_j'`, `w_j` solving for the j-th axis
    let (mut spread, mut at_zero) = (vec![0.0f64; k], 1.0 / n);
    for j in 0..k {
        let mut axis = vec![0.0f64; k];
        *axis.get_mut(j)? = 1.0;
        let w = solve(&axis)?;
        for (s, w) in spread.iter_mut().zip(&w) {
            *s += w * w;
        }
        at_zero += dot(&w, &means).powi(2);
    }
    Some(Line {
        slopes,
        intercept,
        slope_errors: spread.iter().map(|s| (s * variance).sqrt()).collect(),
        intercept_error: (at_zero * variance).sqrt(),
        explained: all - left,
        rest: left,
        freedom,
    })
}

/// Whether the last argument is `const`: a constant logical value.
pub(super) fn constant_flag(e: &Expr) -> bool {
    match e {
        Expr::Bool { .. } => true,
        Expr::Call { name, args, .. } => {
            args.is_empty() && (name.eq_ignore_ascii_case("TRUE") || name.eq_ignore_ascii_case("FALSE"))
        }
        _ => false,
    }
}

impl Engine<'_, '_> {
    /// `LINEST(y, x… [, const])` over the rows of the columns' table, `LINESTX(table, y, x… [,
    /// const])`.
    #[cfg(test)]
    pub(super) fn linest(&mut self, up: &str, args: &[Option<Expr>], s: &Scope) -> Result<Tab, Fail> {
        let over = up == "LINESTX";
        let t = if over {
            self.table(need(args, 0, up)?, s)?
        } else {
            let y = self.col_arg(need(args, 0, up)?, s.rc, up)?;
            let t = self.col_table(y)?;
            for x in args.iter().skip(1).flatten().filter(|e| !constant_flag(e)) {
                let c = self.col_arg(x, s.rc, up)?;
                if self.col_table(c)? != t {
                    return dax_error("LINEST() takes columns of one table");
                }
            }
            Tab::rows_of(t, self.visible_rows(s.fc, t)?)
        };
        let mut exprs: Vec<&Expr> = args.iter().skip(usize::from(over)).flatten().collect();
        if let Some(last) = exprs.last().copied()
            && exprs.len() > 2
            && constant_flag(last)
        {
            exprs.pop();
            if !truth(&self.scalar(last, s)?)? {
                return no_intercept(up);
            }
        }
        if exprs.len() < 2 {
            return dax_error(format!("{up}() needs the values of y and of an x"));
        }
        let mut columns: Vec<Vec<V>> = Vec::with_capacity(exprs.len());
        for e in exprs {
            columns.push(self.each(&t, e, s)?);
        }
        self.fitted(up, &columns, t.len())
    }

    /// The table `LINEST` gives for the values of y, then those of each x, in `n` rows.
    pub(super) fn fitted(&mut self, up: &str, given: &[Vec<V>], n: usize) -> Result<Tab, Fail> {
        let mut columns: Vec<Cow<'_, [f64]>> = Vec::with_capacity(given.len());
        for of in given {
            let mut out = Vec::with_capacity(n);
            for v in of {
                match num(v)? {
                    Some(x) => out.push(x),
                    None => return no_value(up),
                }
            }
            columns.push(Cow::Owned(out));
        }
        self.tick(n.saturating_mul(given.len().saturating_sub(1)))?;
        let row = fitted_row(up, &columns, n)?;
        Ok(Tab::tuples(
            fitted_cols(given.len().saturating_sub(1)),
            vec![row.into_iter().map(V::Num).collect()],
        ))
    }
}

/// What the two functions say of a row without a value.
pub(super) fn no_value<R>(up: &str) -> Result<R, Fail> {
    unsupported(format!(
        "{up}() over a row without a value: the reference does not say whether it counts"
    ))
}

/// The row of the table `LINEST` gives for `n` values of y, then of each x.
pub(super) fn fitted_row(up: &str, columns: &[Cow<'_, [f64]>], n: usize) -> Result<Vec<f64>, Fail> {
    let Some((y, xs)) = columns.split_first() else {
        return dax_error(format!("{up}() needs the values of y and of an x"));
    };
    if n <= xs.len().saturating_add(1) {
        return unsupported(format!(
            "{up}() of {n} rows for {} coefficients: no degree of freedom is left",
            xs.len().saturating_add(1)
        ));
    }
    let Some(l) = line(y, xs) else {
        return unsupported(format!(
            "{up}() where an x is constant or depends on the others: the reference does not say which \
                 coefficients are given"
        ));
    };
    let k = xs.len();
    let mut row = l.slopes;
    row.push(l.intercept);
    row.extend(l.slope_errors);
    row.extend([
        l.intercept_error,
        l.explained / (l.explained + l.rest),
        (l.rest / l.freedom).sqrt(),
        l.explained / k as f64 / (l.rest / l.freedom),
        l.freedom,
        l.explained,
        l.rest,
    ]);
    if row.iter().any(|x| x.is_nan()) {
        return dax_error(format!("{up}(): the values of y are all the same"));
    }
    Ok(row)
}

/// The columns of the table `LINEST` gives for `k` values of x.
pub(super) fn fitted_cols(k: usize) -> Vec<TCol> {
    let numbered = |name: &str| (1..=k).map(|i| format!("{name}{i}")).collect::<Vec<_>>();
    let mut names = numbered("Slope");
    names.push("Intercept".into());
    names.extend(numbered("StandardErrorSlope"));
    for n in [
        "StandardErrorIntercept",
        "CoefficientOfDetermination",
        "StandardError",
        "FStatistic",
        "DegreesOfFreedom",
        "RegressionSumOfSquares",
        "ResidualSumOfSquares",
    ] {
        names.push(n.into());
    }
    let typed = |n: String| {
        let ty = if n == "DegreesOfFreedom" {
            DataType::Int64
        } else {
            DataType::Double
        };
        TCol::named(n, Some(ty))
    };
    names.into_iter().map(typed).collect()
}

/// What `LINEST` says of a line through the origin.
pub(super) fn no_intercept<R>(up: &str) -> Result<R, Fail> {
    unsupported(format!(
        "{up}() with const FALSE: the reference does not say what the standard error of the intercept is then"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two columns that nearly depend on each other keep their digits; one that is another twice over
    /// has no line.
    #[test]
    fn a_known_plane_is_found_back() {
        let n = 32usize;
        let x1: Vec<f64> = (0..n).map(|i| 1000.0 + i as f64).collect();
        let x2: Vec<f64> = (0..n)
            .map(|i| 1000.0 + i as f64 + 1e-3 * ((i * i) % 7) as f64)
            .collect();
        let y: Vec<f64> = x1.iter().zip(&x2).map(|(a, b)| 3.0 * a - 2.0 * b + 5.0).collect();
        let l = line(&y, &[(&x1).into(), (&x2).into()]).unwrap();
        assert!(
            (l.slopes[0] - 3.0).abs() < 1e-6 && (l.slopes[1] + 2.0).abs() < 1e-6,
            "{l:?}"
        );
        assert!((l.intercept - 5.0).abs() < 1e-3, "{l:?}");
        assert!(l.rest < 1e-15 * l.explained, "{l:?}");
        // one column twice over
        assert_eq!(
            line(
                &y,
                &[
                    (&x1).into(),
                    x1.iter().map(|v| 2.0 * v).collect::<Vec<_>>().into()
                ]
            ),
            None
        );
    }
}
