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

use bicraft_dax::ast::Expr;
use bicraft_model::DataType;

use super::super::Fail;
use super::{Engine, Scope, TCol, Tab, V, dax_error, need, num, truth, unsupported};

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

fn dot(a: &[f64], b: &[f64]) -> f64 {
    let (mut sum, mut lost) = (0.0f64, 0.0f64);
    for (x, y) in a.iter().zip(b) {
        bicraft_scan::neumaier(&mut sum, &mut lost, x * y);
    }
    sum + lost
}

fn mean(a: &[f64]) -> f64 {
    let (mut sum, mut lost) = (0.0f64, 0.0f64);
    for x in a {
        bicraft_scan::neumaier(&mut sum, &mut lost, *x);
    }
    (sum + lost) / a.len() as f64
}

/// Takes `by` times `b` off `a`.
fn take(a: &mut [f64], b: &[f64], by: f64) {
    for (x, y) in a.iter_mut().zip(b) {
        *x -= by * y;
    }
}

/// The line through the points of ordinates `y` and abscissas `xs` (one column each); `None`: the
/// columns depend on each other.
fn line(y: &[f64], xs: &[Vec<f64>]) -> Option<Line> {
    let n = y.len() as f64;
    let k = xs.len();
    let (y_mean, means): (f64, Vec<f64>) = (mean(y), xs.iter().map(|x| mean(x)).collect());
    let mut rest: Vec<f64> = y.iter().map(|v| v - y_mean).collect();
    let all = dot(&rest, &rest);
    // the columns at right angles to each other (`units`, of length 1) and what makes each `x` of
    // them (`r[i][j]`, `j <= i`)
    let mut units: Vec<Vec<f64>> = Vec::with_capacity(k);
    let mut r: Vec<Vec<f64>> = Vec::with_capacity(k);
    let mut along = Vec::with_capacity(k);
    for (x, m) in xs.iter().zip(&means) {
        let mut v: Vec<f64> = x.iter().map(|a| a - m).collect();
        let size = dot(&v, &v).sqrt();
        let mut parts = vec![0.0f64; units.len()];
        for _ in 0..2 {
            for (u, p) in units.iter().zip(parts.iter_mut()) {
                let d = dot(u, &v);
                take(&mut v, u, d);
                *p += d;
            }
        }
        let left = dot(&v, &v).sqrt();
        if left <= size * DEPENDENT || left == 0.0 {
            return None;
        }
        for a in &mut v {
            *a /= left;
        }
        parts.push(left);
        let d = dot(&v, &rest);
        take(&mut rest, &v, d);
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
fn constant_flag(e: &Expr) -> bool {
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
                return unsupported(format!(
                    "{up}() with const FALSE: the reference does not say what the standard error of the \
                     intercept is then"
                ));
            }
        }
        if exprs.len() < 2 {
            return dax_error(format!("{up}() needs the values of y and of an x"));
        }
        let mut columns: Vec<Vec<f64>> = Vec::with_capacity(exprs.len());
        for e in exprs {
            let mut out = Vec::with_capacity(t.len());
            for v in self.each(&t, e, s)? {
                match num(&v)? {
                    Some(x) => out.push(x),
                    None => {
                        return unsupported(format!(
                            "{up}() over a row without a value: the reference does not say whether it counts"
                        ));
                    }
                }
            }
            columns.push(out);
        }
        let (Some((y, xs)), n) = (columns.split_first(), t.len()) else {
            return dax_error(format!("{up}() needs the values of y and of an x"));
        };
        if n <= xs.len().saturating_add(1) {
            return unsupported(format!(
                "{up}() of {n} rows for {} coefficients: no degree of freedom is left",
                xs.len().saturating_add(1)
            ));
        }
        self.tick(n.saturating_mul(xs.len()))?;
        let Some(l) = line(y, xs) else {
            return unsupported(format!(
                "{up}() where an x is constant or depends on the others: the reference does not say which \
                 coefficients are given"
            ));
        };
        let k = xs.len();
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
        let cols = names
            .into_iter()
            .map(|n| {
                let ty = if n == "DegreesOfFreedom" {
                    DataType::Int64
                } else {
                    DataType::Double
                };
                TCol::named(n, Some(ty))
            })
            .collect();
        Ok(Tab::tuples(cols, vec![row.into_iter().map(V::Num).collect()]))
    }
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
        let l = line(&y, &[x1.clone(), x2.clone()]).unwrap();
        assert!(
            (l.slopes[0] - 3.0).abs() < 1e-6 && (l.slopes[1] + 2.0).abs() < 1e-6,
            "{l:?}"
        );
        assert!((l.intercept - 5.0).abs() < 1e-3, "{l:?}");
        assert!(l.rest < 1e-15 * l.explained, "{l:?}");
        // one column twice over
        assert_eq!(
            line(&y, &[x1.clone(), x1.iter().map(|v| 2.0 * v).collect()]),
            None
        );
    }
}
