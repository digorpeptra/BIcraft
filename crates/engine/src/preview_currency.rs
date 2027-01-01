//! DAX Currency (`Fixed Decimal Number`, TMSL `decimal`) arithmetic for the data preview.
//!
//! Role: evaluate number
//!
//! A Currency value is a 64-bit count of 1/10 000 units. Operations that return Currency round
//! their exact result half away from zero to 4 decimals; the rules (which operations return
//! Currency) are in docs/formats/dax-functions.md, "Currency arithmetic".
//!
//! A computed amount may pass the 64 bits: it is then exact in 128 ([`wide`]), and shown with a note, where Power BI
//! Desktop goes round to another number (docs/formats/dax-functions.md, "Past the largest amount").

/// What is said beside an amount past what a Currency holds (docs/formats/dax-functions.md, "Past the largest amount").
pub(crate) const PAST: &str =
    "Past the largest amount Power BI can hold (922 trillion): Power BI Desktop shows another value here";

/// [`PAST`] of each value of `names`.
pub(crate) fn past_warnings<'n>(names: impl IntoIterator<Item = &'n str>) -> Vec<String> {
    names.into_iter().map(|n| format!("{n}: {PAST}")).collect()
}

/// Units per 1.
pub(super) const SCALE: f64 = 10_000.0;

/// The number a Currency value stands for.
pub(super) fn to_f64(n: i64) -> f64 {
    n as f64 / SCALE
}

/// The number that `x`, of units by units, stands for.
pub(super) fn of_squares(x: f64) -> f64 {
    x / (SCALE * SCALE)
}

/// The number of an amount of any size, in units.
pub(super) fn wide_to_f64(n: i128) -> f64 {
    n as f64 / SCALE
}

/// The whole number that an amount of any size, in units, is: a double does not hold those past 2^53 (G1389). `None`: it has
/// decimals, or is past 64 bits.
pub(super) fn wide_whole(n: i128) -> Option<i64> {
    let units = SCALE as i128;
    (n % units == 0).then(|| i64::try_from(n / units).ok()).flatten()
}

/// The place of a Currency value among numbers: its nearest double, then what tells apart those that
/// share it (0 for most: a double holds the others apart).
pub(super) fn place(n: i64) -> super::whole::Place {
    wide_place(i128::from(n))
}

/// [`place`] of an amount of any size.
pub(super) fn wide_place(n: i128) -> super::whole::Place {
    let x = wide_to_f64(n);
    let near = (x * SCALE).round() as i128;
    let end = if n < near { i64::MIN } else { i64::MAX };
    (x, i64::try_from(n.saturating_sub(near)).unwrap_or(end))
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
    /// The result does not fit 128 bits, or a value to hold as a Currency does not fit one.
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
pub(super) const EXACT: i64 = 1 << 51;

/// Whether a double stands for `n` units exactly.
pub(super) fn is_small(n: i64) -> bool {
    n.unsigned_abs() < EXACT.unsigned_abs()
}

/// [`is_small`], of an amount of any size.
pub(super) fn is_exact(n: i128) -> bool {
    n.unsigned_abs() < EXACT.unsigned_abs().into()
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
    // (one division of 64 bits where they hold both, as nearly always)
    if let (Ok(a), Ok(b @ 1..)) = (i64::try_from(a), i64::try_from(b)) {
        let (q, r) = (a / b, a % b);
        let away = u128::from(r.unsigned_abs()) * 2 >= u128::from(b.unsigned_abs());
        return q.checked_add(if away { a.signum() } else { 0 });
    }
    i64::try_from(div_wide(a, b)?).ok()
}

/// [`div_round`], whose result may be past a Currency.
pub(super) fn div_wide(a: i128, b: i128) -> Option<i128> {
    let (q, r) = (a.checked_div(b)?, a.checked_rem(b)?);
    let away = r.checked_abs()?.checked_mul(2)? >= b.checked_abs()?;
    Some(if away {
        if (a < 0) != (b < 0) { q - 1 } else { q + 1 }
    } else {
        q
    })
}

/// `x` as `m * 2^e`, `m` as small as it can be; `None`: it is not finite.
fn binary_parts(x: f64) -> Option<(i128, i32)> {
    if !x.is_finite() {
        return None;
    }
    let bits = x.to_bits();
    let exp = ((bits >> 52) & 0x7ff) as i32;
    let frac = bits & ((1u64 << 52) - 1);
    let (m, e) = if exp == 0 {
        (frac, -1074)
    } else {
        (frac | (1u64 << 52), exp - 1075)
    };
    if m == 0 {
        return Some((0, 0));
    }
    let zeros = m.trailing_zeros();
    let m = i128::from(m >> zeros);
    Some((if x < 0.0 { -m } else { m }, e.checked_add(zeros as i32)?))
}

/// `2^k`, where 128 bits hold it.
fn power_of_two(k: i32) -> Option<i128> {
    1i128.checked_shl(u32::try_from(k).ok()?).filter(|x| *x > 0)
}

/// A result in units already, rounded half away from zero, where 128 bits hold it.
fn rounded(y: f64) -> Option<i128> {
    // (2^126 is a double)
    (y.is_finite() && y.abs() < 85_070_591_730_234_615_865_843_651_857_942_052_864.0)
        .then(|| y.round() as i128)
}

/// `n` units times the exact value of `x`, or over it (`over`), rounded half away from zero; through a double where 128 bits
/// do not hold what the exact one goes through.
fn wide_by_real(n: i128, x: f64, over: bool) -> Option<i128> {
    let exact = || {
        let (m, e) = binary_parts(x)?;
        // n * m * 2^e, or n * 2^-e / m
        let (up, down, e) = if over {
            (n, m, e.checked_neg()?)
        } else {
            (n.checked_mul(m)?, 1, e)
        };
        if e >= 0 {
            div_wide(up.checked_mul(power_of_two(e)?)?, down)
        } else {
            div_wide(up, down.checked_mul(power_of_two(e.checked_neg()?)?)?)
        }
    };
    exact().or_else(|| rounded(if over { n as f64 / x } else { n as f64 * x }))
}

/// The units of the exact value of `x`, a computed amount: [`from_f64`] of any size.
pub(super) fn wide_from_f64(x: f64) -> Option<i128> {
    wide_by_real(10_000, x, false)
}

/// The amount of `units` when 64 bits do not hold it: what adds amounts up stops at the ends of 128 bits, which is
/// no amount.
pub(super) fn held(units: i128) -> Result<i128, Wrong> {
    if units == i128::MAX || units == i128::MIN {
        return Err(Wrong::TooLarge);
    }
    Ok(units)
}

/// The sum of amounts in units, each counted for some rows; `None`: past 128 bits.
pub(super) fn total(items: impl Iterator<Item = (i128, u64)>) -> Option<i128> {
    items.into_iter().try_fold(0i128, |sum, (units, rows)| {
        sum.checked_add(units.checked_mul(i128::from(rows))?)
    })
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
    /// The units of an amount past a Currency.
    Wide(i128),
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
            Side::Wide(n) => n == 0,
        }
    }

    /// Its units, when it is added to a Currency as one.
    fn units(self) -> Option<i64> {
        match self {
            Side::Int(x) => from_f64(x),
            Side::Whole(n) => n.checked_mul(10_000),
            Side::Currency(n) => Some(n),
            Side::Real(_) | Side::Wide(_) => None,
        }
    }

    /// [`Side::units`], of any size.
    pub(super) fn wide_units(self) -> Option<i128> {
        match self {
            Side::Int(x) => match whole_factor(x) {
                Some(n) => n.checked_mul(10_000),
                None => from_f64(x).map(i128::from),
            },
            Side::Whole(n) => i128::from(n).checked_mul(10_000),
            Side::Currency(n) => Some(i128::from(n)),
            Side::Wide(n) => Some(n),
            Side::Real(_) => None,
        }
    }
}

/// The result of `a op b` when it is Currency, in 1/10 000 units; `None` when the result is
/// not Currency (the caller computes it with doubles). A result past a Currency is exact ([`wide`]).
///
/// Engine rules (Power BI Desktop 2.158): `+`/`-` give Currency for Currency with Currency or
/// with a whole number, a double for Currency with a double; `*` gives Currency for Currency with
/// a whole number or a double, a double for Currency × Currency; `/` gives Currency for Currency
/// divided by a whole number or a double, a double otherwise (`x / Currency`); `^` gives a double.
/// The caller handles blanks first.
pub(super) fn binary(op: char, a: Side, b: Side) -> Option<Result<i128, Wrong>> {
    use Side::{Currency, Int, Real, Whole, Wide};
    let r = match (op, a, b) {
        (_, Wide(_), _) | (_, _, Wide(_)) => None,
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
    match r {
        Some(n) => Some(Ok(i128::from(n))),
        None => wide(op, a, b),
    }
}

/// [`binary`] in 128 bits, exact to the ten-thousandth, where 64 do not hold a side or the result.
#[cold]
fn wide(op: char, a: Side, b: Side) -> Option<Result<i128, Wrong>> {
    use Side::{Currency, Int, Real, Whole, Wide};
    let amount = |s: Side| match s {
        Currency(n) => Some(i128::from(n)),
        Wide(n) => Some(n),
        Int(_) | Whole(_) | Real(_) => None,
    };
    let by = |n: i128, x: Side, over: bool| {
        let whole = match x {
            Whole(x) => Some(i128::from(x)),
            Int(x) | Real(x) => whole_factor(x),
            Currency(_) | Wide(_) => None,
        };
        match (whole, x) {
            (Some(x), _) if over => div_wide(n, x),
            (Some(x), _) => n.checked_mul(x),
            (None, Int(x) | Real(x)) => wide_by_real(n, x, over),
            _ => None,
        }
    };
    let r = match (op, amount(a), amount(b)) {
        ('+' | '-', None, None) => return None,
        ('+' | '-', ..) if matches!(a, Real(_)) || matches!(b, Real(_)) => return None,
        ('+', ..) => a
            .wide_units()
            .zip(b.wide_units())
            .and_then(|(x, y)| x.checked_add(y)),
        ('-', ..) => a
            .wide_units()
            .zip(b.wide_units())
            .and_then(|(x, y)| x.checked_sub(y)),
        ('*', Some(n), None) => by(n, b, false),
        ('*', None, Some(n)) => by(n, a, false),
        // (by another amount too: no operation on Currency divides by zero)
        ('/', Some(_), _) if b.is_zero() => return Some(Err(Wrong::ByZero)),
        ('/', Some(n), None) => by(n, b, true),
        _ => return None,
    };
    Some(r.ok_or(Wrong::TooLarge).and_then(held))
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

/// The type of the lesser or the greater of two numbers: the wider of theirs (docs/formats/dax-functions.md, "Currency
/// arithmetic").
pub(super) fn wider(ka: Kind, kb: Kind) -> Kind {
    match (ka, kb) {
        (a, b) if a == b => a,
        (Kind::Currency, Kind::Int) | (Kind::Int, Kind::Currency) => Kind::Currency,
        _ => Kind::Real,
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
        assert_eq!(
            binary('*', 900_000_000_000_000.0, C, 100.0, R),
            Some(Some(900_000_000_000_000_000_000))
        );
        assert_eq!(binary('/', 1.0, C, 0.0, R), Some(None));
        assert_eq!(binary_kind('/', C, I), C);
        assert_eq!(binary_kind('/', I, I), R);
        assert_eq!(binary_kind('+', I, I), I);
        assert_eq!(binary_kind('+', C, R), R);
        assert_eq!(binary_kind('*', C, C), R);
        assert_eq!(Kind::of_value(3.0), I);
        assert_eq!(Kind::of_value(0.5), R);
    }

    /// To the last unit, where a double no longer tells two of them apart, below the largest Currency and past it.
    #[test]
    fn the_largest_values_are_exact() {
        let c = Side::Currency;
        for most in [i64::MAX, i64::MIN] {
            let units = i128::from(most);
            for op in ['+', '-'] {
                assert_eq!(binary(op, c(most), Side::Int(0.0)), Some(Ok(units)));
            }
            for op in ['*', '/'] {
                assert_eq!(binary(op, c(most), Side::Int(1.0)), Some(Ok(units)));
                assert_eq!(binary(op, c(most), Side::Whole(1)), Some(Ok(units)));
            }
            for two in [Side::Int(2.0), Side::Real(2.0), Side::Whole(2)] {
                assert_eq!(binary('*', c(most), two), Some(Ok(units * 2)));
                assert_eq!(binary('/', Side::Wide(units * 2), two), Some(Ok(units)));
            }
            // (half a unit goes away from zero)
            let away = i128::from(most % 2) * i128::from(most.signum());
            assert_eq!(
                binary('*', c(most), Side::Real(1.5)),
                Some(Ok((units * 3 + away) / 2))
            );
            assert_eq!(binary('-', Side::Wide(units * 2), c(most)), Some(Ok(units)));
        }
        assert_eq!(binary('/', c(1), Side::Whole(0)), Some(Err(Wrong::ByZero)));
        assert_eq!(
            binary('/', Side::Wide(1 << 70), Side::Int(0.0)),
            Some(Err(Wrong::ByZero))
        );
        assert_eq!(
            binary('+', c(1), Side::Whole(i64::MAX)),
            Some(Ok(i128::from(i64::MAX) * 10_000 + 1))
        );
        // (an amount past 64 bits divided by one that is zero, as a smaller one is)
        for a in [c(1), Side::Wide(1 << 70)] {
            for b in [c(0), Side::Wide(0)] {
                assert_eq!(binary('/', a, b), Some(Err(Wrong::ByZero)), "{a:?} / {b:?}");
            }
        }
        assert_eq!(binary('/', Side::Wide(1 << 70), c(1)), None);
        // two amounts multiplied are a decimal number, an amount and a decimal number added too
        assert_eq!(binary('*', Side::Wide(1 << 70), c(2)), None);
        assert_eq!(binary('+', Side::Wide(1 << 70), Side::Real(0.5)), None);
        // past 128 bits
        for (op, by) in [
            ('*', Side::Whole(i64::MAX)),
            ('*', Side::Real(1e300)),
            ('+', Side::Wide(i128::MAX - 1)),
        ] {
            assert_eq!(
                binary(op, Side::Wide(i128::MAX - 1), by),
                Some(Err(Wrong::TooLarge))
            );
        }
    }

    #[test]
    fn an_amount_has_its_place_past_the_largest_one() {
        let most = i128::from(i64::MAX);
        let near: Vec<i128> = (-3..4).map(|k| most + k).collect();
        for sign in [1, -1] {
            let places = near.iter().map(|n| match i64::try_from(n * sign) {
                Ok(n) => place(n),
                Err(_) => wide_place(n * sign),
            });
            let places: Vec<_> = places.collect();
            let ordered = |w: &[super::super::whole::Place]| {
                let o = w[0].0.total_cmp(&w[1].0).then(w[0].1.cmp(&w[1].1));
                o == if sign == 1 {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Greater
                }
            };
            assert!(places.windows(2).all(ordered), "{places:?}");
        }
    }
}
