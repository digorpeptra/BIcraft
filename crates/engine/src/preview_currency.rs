//! DAX Currency (`Fixed Decimal Number`, TMSL `decimal`) arithmetic for the data preview.
//!
//! Role: evaluate number
//!
//! A Currency value is a 64-bit count of 1/10 000 units. Operations that return Currency round
//! their exact result half away from zero to 4 decimals; the rules (which operations return
//! Currency) are in docs/formats/dax-functions.md, "Currency arithmetic".

/// Units per 1.
pub(super) const SCALE: f64 = 10_000.0;

/// The number a Currency value stands for.
pub(super) fn to_f64(n: i64) -> f64 {
    n as f64 / SCALE
}

/// The place of a Currency value among numbers: its nearest double, then what tells apart those that
/// share it (0 for most: a double holds the others apart).
pub(super) fn place(n: i64) -> super::whole::Place {
    let x = to_f64(n);
    let near = from_scaled(x * SCALE).unwrap_or(n);
    (x, n.saturating_sub(near))
}

/// A result already expressed in 1/10 000 units (`n as f64 * r`), rounded half away from zero.
/// `None` when it does not fit (the engine reports an overflow).
pub(super) fn from_scaled(y: f64) -> Option<i64> {
    if !y.is_finite() {
        return None;
    }
    let r = y.round();
    // i64::MAX is not exactly representable; stay strictly inside.
    if r.abs() >= 9_223_372_036_854_775_000.0 {
        return None;
    }
    Some(r as i64)
}

/// A double converted to Currency: its exact binary value rounded half away from zero to 4
/// decimals. `CURRENCY(0.00015)` is 0.0001 because the double nearest 0.00015 lies just below
/// the tie, while `CURRENCY(0.0003) / 2` is 0.0002 (exact tie on the scaled integer).
pub(super) fn from_f64(x: f64) -> Option<i64> {
    if !x.is_finite() {
        return None;
    }
    if x == 0.0 {
        return Some(0);
    }
    let bits = x.to_bits();
    let negative = bits >> 63 == 1;
    let exp = ((bits >> 52) & 0x7ff) as i32;
    let frac = bits & ((1u64 << 52) - 1);
    // x = m · 2^e exactly
    let (m, e) = if exp == 0 {
        (frac, -1074)
    } else {
        (frac | (1u64 << 52), exp - 1075)
    };
    let m = u128::from(m).checked_mul(10_000)?;
    let magnitude: u128 = if e >= 0 {
        if e >= 64 {
            return None;
        }
        m.checked_mul(1u128 << e)?
    } else {
        let k = e.unsigned_abs();
        if k >= 100 {
            // m < 2^67: the value is below half a unit
            0
        } else {
            let q = m >> k;
            let rem = m & ((1u128 << k) - 1);
            if rem >= 1u128 << (k - 1) { q + 1 } else { q }
        }
    };
    let v = i64::try_from(magnitude).ok()?;
    Some(if negative { -v } else { v })
}

/// Why an operation on Currency has no result: DAX gives an error there, never a number or a blank.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Wrong {
    /// The result does not fit a Currency.
    TooLarge,
    /// A Currency divided by 0 or by a blank.
    ByZero,
}

impl Wrong {
    /// The error's text, the same from every evaluator.
    pub(super) fn why(self) -> &'static str {
        match self {
            Wrong::TooLarge => "the result of a Currency operation is too large or too small",
            Wrong::ByZero => "division by zero",
        }
    }
}

/// Up to this many units, a Currency value converted to a double and back is itself, and so is a
/// product or a quotient computed with doubles.
const EXACT: i64 = 1 << 51;

/// Whether a double stands for `n` units exactly.
pub(super) fn is_small(n: i64) -> bool {
    n.unsigned_abs() < EXACT.unsigned_abs()
}

/// `x` as a whole number an exact product or quotient can use.
fn whole_factor(x: f64) -> Option<i128> {
    (x.fract() == 0.0 && x.abs() < 9.2e18).then_some(x as i128)
}

/// `n` units times `x`, rounded half away from zero; exact when `x` has no fraction.
pub(super) fn times(n: i64, x: f64) -> Option<i64> {
    let y = n as f64 * x;
    if !(is_small(n) && y.abs() < EXACT as f64)
        && let Some(x) = whole_factor(x)
    {
        return i64::try_from(i128::from(n).checked_mul(x)?).ok();
    }
    from_scaled(y)
}

/// `n` units divided by `x` (not 0), rounded half away from zero; exact when `x` has no fraction.
pub(super) fn over(n: i64, x: f64) -> Option<i64> {
    if !is_small(n)
        && let Some(x) = whole_factor(x)
    {
        return div_round(i128::from(n), x);
    }
    from_scaled(n as f64 / x)
}

/// `a / b` on integers, rounded half away from zero (`None` when `b` is 0 or it overflows).
pub(super) fn div_round(a: i128, b: i128) -> Option<i64> {
    let (q, r) = (a.checked_div(b)?, a.checked_rem(b)?);
    let away = r.checked_abs()?.checked_mul(2)? >= b.checked_abs()?;
    let q = if away {
        if (a < 0) != (b < 0) { q - 1 } else { q + 1 }
    } else {
        q
    };
    i64::try_from(q).ok()
}

/// The static type of a number, as far as Currency rules care.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// Whole number (`Int64`, a count, `TRUE`/`FALSE`, `BLANK` next to a number).
    Int,
    /// Double (`Decimal Number`).
    Real,
    Currency,
    /// A date, which a number moves by days.
    Date,
}

impl Kind {
    /// The kind of a plain number when only its value is known: integral values count as
    /// whole numbers.
    pub(super) fn of_value(x: f64) -> Kind {
        if x.fract() == 0.0 && x.abs() < 9.0e15 {
            Kind::Int
        } else {
            Kind::Real
        }
    }
}

/// A side of an operation: a number of a type.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Side {
    /// A whole number a double holds.
    Int(f64),
    /// Any whole number.
    Whole(i64),
    Real(f64),
    /// Units.
    Currency(i64),
}

impl Side {
    /// A plain number whose value alone is known ([`Kind::of_value`]).
    pub(super) fn of_value(x: f64) -> Side {
        match Kind::of_value(x) {
            Kind::Int => Side::Int(x),
            _ => Side::Real(x),
        }
    }

    pub(super) fn is_zero(self) -> bool {
        match self {
            Side::Int(x) | Side::Real(x) => x == 0.0,
            Side::Whole(n) | Side::Currency(n) => n == 0,
        }
    }

    /// Its units, when it is added to a Currency as one.
    fn units(self) -> Option<i64> {
        match self {
            Side::Int(x) => from_f64(x),
            Side::Whole(n) => n.checked_mul(10_000),
            Side::Currency(n) => Some(n),
            Side::Real(_) => None,
        }
    }
}

/// The result of `a op b` when it is Currency, in 1/10 000 units; `None` when the result is
/// not Currency (the caller computes it with doubles).
///
/// Engine rules (Power BI Desktop 2.158): `+`/`-` give Currency for Currency with Currency or
/// with a whole number, a double for Currency with a double; `*` gives Currency for Currency with
/// a whole number or a double, a double for Currency × Currency; `/` gives Currency for Currency
/// divided by a whole number or a double, a double otherwise (`x / Currency`); `^` gives a double.
/// The caller handles blanks first.
pub(super) fn binary(op: char, a: Side, b: Side) -> Option<Result<i64, Wrong>> {
    use Side::{Currency, Int, Real, Whole};
    let r = match (op, a, b) {
        ('+' | '-', Currency(_), Currency(_) | Int(_) | Whole(_))
        | ('+' | '-', Int(_) | Whole(_), Currency(_)) => {
            a.units().zip(b.units()).and_then(|(x, y)| match op {
                '+' => x.checked_add(y),
                _ => x.checked_sub(y),
            })
        }
        ('*', Currency(n), Int(x) | Real(x)) | ('*', Int(x) | Real(x), Currency(n)) => times(n, x),
        ('*', Currency(n), Whole(x)) | ('*', Whole(x), Currency(n)) => n.checked_mul(x),
        ('/', Currency(_), b) if b.is_zero() => return Some(Err(Wrong::ByZero)),
        ('/', Currency(n), Int(x) | Real(x)) => over(n, x),
        ('/', Currency(n), Whole(x)) => div_round(i128::from(n), i128::from(x)),
        _ => return None,
    };
    Some(r.ok_or(Wrong::TooLarge))
}

/// The kind of `a op b` (for the fast path, which types its expression tree statically).
pub(super) fn binary_kind(op: char, ka: Kind, kb: Kind) -> Kind {
    use Kind::{Currency, Int, Real};
    match (op, ka, kb) {
        ('+' | '-', Currency, Currency | Int) | ('+' | '-', Int, Currency) => Currency,
        ('*', Currency, Int | Real) | ('*', Int | Real, Currency) | ('/', Currency, Int | Real) => Currency,
        ('+' | '-' | '*', Int, Int) => Int,
        _ => Real,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversion_rounds_the_exact_double_half_away_from_zero() {
        // What the engine gives (Power BI Desktop 2.158, CURRENCY(x)).
        assert_eq!(from_f64(0.00005), Some(1));
        assert_eq!(from_f64(0.00015), Some(1));
        assert_eq!(from_f64(0.00025), Some(3));
        assert_eq!(from_f64(-0.00005), Some(-1));
        assert_eq!(from_f64(1.00005), Some(10_001));
        assert_eq!(from_f64(1.23456), Some(12_346));
        // A true tie (0.03125 is exact in binary) goes away from zero.
        assert_eq!(from_f64(0.031_25), Some(313));
        assert_eq!(from_f64(-0.031_25), Some(-313));
        assert_eq!(from_f64(0.0), Some(0));
        assert_eq!(from_f64(5e-324), Some(0));
        assert_eq!(from_f64(1e300), None);
        assert_eq!(from_f64(f64::NAN), None);
        assert_eq!(from_f64(922_337_203_685_477.0), Some(9_223_372_036_854_770_000));
        assert_eq!(from_f64(1e15), None);
    }

    #[test]
    fn scaled_results_round_half_away_from_zero() {
        assert_eq!(from_scaled(1.5), Some(2));
        assert_eq!(from_scaled(0.5), Some(1));
        assert_eq!(from_scaled(-2.5), Some(-3));
        assert_eq!(from_scaled(33_333.33), Some(33_333));
        assert_eq!(from_scaled(f64::INFINITY), None);
        assert_eq!(from_scaled(1e19), None);
    }

    #[test]
    fn integer_division_rounds_half_away_from_zero() {
        assert_eq!(div_round(9_824_500, 16), Some(614_031)); // 61.403125 → 61.4031
        assert_eq!(div_round(3, 2), Some(2));
        assert_eq!(div_round(-3, 2), Some(-2));
        assert_eq!(div_round(3, -2), Some(-2));
        assert_eq!(div_round(-25, 10), Some(-3));
        assert_eq!(div_round(7, 0), None);
        assert_eq!(div_round(i128::MAX, 1), None);
        assert_eq!(from_f64(61.403_125), Some(614_031));
    }

    #[test]
    fn binary_follows_the_engine() {
        use Kind::{Currency as C, Int as I, Real as R};
        let side = |x: f64, k: Kind| match k {
            C => Side::Currency(from_f64(x).unwrap()),
            I => Side::Int(x),
            R | Kind::Date => Side::Real(x),
        };
        let binary = |op, a, ka, b, kb| super::binary(op, side(a, ka), side(b, kb)).map(Result::ok);
        // Values and types the engine returned (see docs/formats/dax-functions.md).
        assert_eq!(binary('/', 10.0, C, 3.0, I), Some(Some(33_333)));
        assert_eq!(binary('/', 10.0, C, 3.3, R), Some(Some(30_303)));
        assert_eq!(
            binary('/', 10.0, C, 3.0, C),
            None,
            "Currency / Currency is a double"
        );
        assert_eq!(binary('/', 10.0, I, 3.0, C), None, "x / Currency is a double");
        assert_eq!(binary('*', 1.2345, C, 3.0, I), Some(Some(37_035)));
        assert_eq!(binary('*', 1.2345, C, 1.1111, R), Some(Some(13_717)));
        assert_eq!(binary('*', 1.1111, R, 1.2345, C), Some(Some(13_717)));
        assert_eq!(binary('*', 1.2345, C, 1.1111, C), None);
        assert_eq!(binary('+', 1.2345, C, 1.0, I), Some(Some(22_345)));
        assert_eq!(binary('+', 1.0, C, 2.0, C), Some(Some(30_000)));
        assert_eq!(
            binary('+', 1.2345, C, 0.000_01, R),
            None,
            "Currency + double is a double"
        );
        assert_eq!(binary('-', 1.0, C, 0.000_04, R), None);
        assert_eq!(binary('^', 1.5, C, 2.0, I), None);
        // Ties on the scaled value go away from zero.
        assert_eq!(binary('/', 0.0001, C, 2.0, I), Some(Some(1)));
        assert_eq!(binary('/', 0.0003, C, 2.0, I), Some(Some(2)));
        assert_eq!(binary('/', -0.0003, C, 2.0, I), Some(Some(-2)));
        assert_eq!(binary('*', 0.0003, C, 0.5, R), Some(Some(2)));
        assert_eq!(binary('/', -2.5, C, 10_000.0, I), Some(Some(-3)));
        // Overflow.
        assert_eq!(binary('*', 900_000_000_000_000.0, C, 100.0, R), Some(None));
        assert_eq!(binary('/', 1.0, C, 0.0, R), Some(None));
        assert_eq!(binary_kind('/', C, I), C);
        assert_eq!(binary_kind('/', I, I), R);
        assert_eq!(binary_kind('+', I, I), I);
        assert_eq!(binary_kind('+', C, R), R);
        assert_eq!(binary_kind('*', C, C), R);
        assert_eq!(Kind::of_value(3.0), I);
        assert_eq!(Kind::of_value(0.5), R);
    }

    /// To the last unit a Currency holds, where a double no longer tells two of them apart.
    #[test]
    fn the_largest_values_are_exact() {
        let c = Side::Currency;
        for most in [i64::MAX, i64::MIN] {
            for op in ['+', '-'] {
                assert_eq!(binary(op, c(most), Side::Int(0.0)), Some(Ok(most)));
            }
            for op in ['*', '/'] {
                assert_eq!(binary(op, c(most), Side::Int(1.0)), Some(Ok(most)));
                assert_eq!(binary(op, c(most), Side::Whole(1)), Some(Ok(most)));
            }
            for other in [Side::Int(2.0), Side::Real(2.0), Side::Real(1.5), Side::Whole(2)] {
                assert_eq!(binary('*', c(most), other), Some(Err(Wrong::TooLarge)));
            }
        }
        assert_eq!(binary('/', c(1), Side::Whole(0)), Some(Err(Wrong::ByZero)));
        assert_eq!(
            binary('+', c(1), Side::Whole(i64::MAX)),
            Some(Err(Wrong::TooLarge))
        );
    }
}
