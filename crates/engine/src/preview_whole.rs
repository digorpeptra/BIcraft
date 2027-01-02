//! Whole numbers past what a double holds, for the data preview: what tells them from doubles, and
//! their order beside them.
//!
//! Role: evaluate number
//!
//! The evaluator holds a number as a double, which is exact for whole numbers up to 2^53. From
//! [`FROM`] on, a whole number is held as such ([`super::general`]'s `V::Whole`), so a double of
//! that size is always a decimal number, and one below it that has no fraction may be either:
//! its expression's type tells, where it matters (docs/dev/column-store.md, "Whole numbers past a double").

use bicraft_model::DataType;
use bicraft_vertipaq::CellValue;

/// The least magnitude of a whole number held as such: below it (and a little further, to 2^53) a
/// double holds every whole number, and is written without an exponent.
pub(super) const FROM: i64 = 9_000_000_000_000_000;

/// [`FROM`] as a double (exact).
const FROM_F64: f64 = 9.0e15;

/// Whether a double stands for the whole number `n` in the evaluator.
pub(crate) fn is_small(n: i64) -> bool {
    n.unsigned_abs() < FROM.unsigned_abs()
}

/// Whether `x` is past the whole numbers a double stands for: a decimal number, or a result to
/// compute again on whole numbers.
pub(super) fn is_past(x: f64) -> bool {
    x.abs() >= FROM_F64
}

/// The whole number the double `x` may stand for: no fraction, below [`FROM`].
pub(super) fn of_f64(x: f64) -> Option<i64> {
    (x.fract() == 0.0 && !is_past(x)).then_some(x as i64)
}

/// The number `units` ten thousandths are: the sum of Currency amounts and whole numbers, which is a
/// decimal number. Added up in units, it is the same in any order.
pub(super) fn units_sum(units: i128) -> f64 {
    units as f64 / super::currency::SCALE
}

/// The sum of amounts, in units, and of whole numbers.
pub(super) fn units_among(units: i128, wholes: i128) -> f64 {
    units_sum(units.saturating_add(wholes.saturating_mul(10_000)))
}

/// The whole number `n` in ten thousandths.
pub(super) fn units_of(n: i64) -> i128 {
    i128::from(n).saturating_mul(10_000)
}

/// A number's place among numbers: its nearest double, then what tells apart those that share it
/// (the whole number itself; 0 for a small one, which shares its double with none).
pub(super) type Place = (f64, i64);

/// The place of a whole number.
pub(super) fn place(n: i64) -> Place {
    (n as f64, if is_small(n) { 0 } else { n })
}

/// The place of a double (the cast saturates: such doubles differ by themselves).
pub(super) fn place_f64(x: f64) -> Place {
    (x, if is_past(x) { x as i64 } else { 0 })
}

/// Makes a computed column of whole numbers hold them all as such: the evaluator gives the small ones
/// as doubles. A column with a decimal number, or without a large whole one, is left as it is.
pub(super) fn one_kind(values: &mut [CellValue]) {
    one_kind_as(values, None);
}

/// [`one_kind`] of a column of type `ty`: one of whole numbers holds them as such whatever their size,
/// so that they add up exactly past what a double holds.
pub(super) fn one_kind_as(values: &mut [CellValue], ty: Option<DataType>) {
    let mut big = ty == Some(DataType::Int64);
    for v in values.iter() {
        match v {
            CellValue::Int(_) => big = true,
            CellValue::Real(x) if of_f64(*x).is_none() => return,
            _ => {}
        }
    }
    if !big {
        return;
    }
    for v in values {
        if let CellValue::Real(x) = v
            && let Some(n) = of_f64(*x)
        {
            *v = CellValue::Int(n);
        }
    }
}

/// Whether two numbers of a result are one: whole numbers by all their digits, others as doubles.
pub(crate) fn same_number(a: &serde_json::Number, b: &serde_json::Number) -> bool {
    match (a.as_i64(), b.as_i64()) {
        (Some(x), Some(y)) => x == y,
        _ => a.as_f64() == b.as_f64(),
    }
}

/// How [`round`] rounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Round {
    /// To the nearest, half away from zero.
    Half,
    /// Away from zero.
    Up,
    /// Towards zero.
    Down,
}

/// `n` rounded to `places` decimals: itself, or to a multiple of a power of ten when negative.
pub(super) fn round(n: i64, places: i32, how: Round) -> i128 {
    // (past 10^20 every whole number of 64 bits rounds alike)
    round_wide(i128::from(n), places.max(-20), how)
}

/// [`round`] of a number of up to 128 bits; the largest one, which is none, where they do not hold the result.
pub(super) fn round_wide(n: i128, places: i32, how: Round) -> i128 {
    let unit = match u32::try_from(places.saturating_neg()) {
        // (twice 10^37 fits)
        Ok(k) if k > 37 => {
            let none = match how {
                Round::Half => n.unsigned_abs() < 5 * 10u128.pow(36),
                Round::Up => n == 0,
                Round::Down => true,
            };
            return if none { 0 } else { i128::MAX };
        }
        Ok(k) if k > 0 => 10i128.pow(k),
        _ => return n,
    };
    let rest = n % unit;
    let down = n - rest;
    let away = match how {
        Round::Half => rest.abs() * 2 >= unit,
        Round::Up => rest != 0,
        Round::Down => false,
    };
    if away {
        down.saturating_add(unit * n.signum())
    } else {
        down
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbours_have_their_own_places_and_doubles_stand_among_them() {
        let n = 1_234_567_890_123_456_781;
        assert_eq!(place(n).0, place(n + 1).0);
        assert!(place(n) < place(n + 1));
        assert!(place(-n - 1) < place(-n));
        assert_eq!(place(1 << 60), place_f64((1u64 << 60) as f64));
        assert_eq!(place(FROM - 1), place_f64(FROM as f64 - 1.0));
        assert!(place(i64::MAX) < place_f64(1.0e300));
        assert_eq!(of_f64(FROM as f64 - 1.0), Some(FROM - 1));
        assert_eq!(of_f64(FROM as f64), None);
        assert_eq!(of_f64(0.5), None);
        assert_eq!(of_f64(f64::NAN), None);
    }

    #[test]
    fn a_computed_column_of_whole_numbers_has_one_kind() {
        let (int, real) = (CellValue::Int, CellValue::Real);
        let big = i64::MAX - 7;
        let made = |mut v: Vec<CellValue>| {
            one_kind(&mut v);
            v
        };
        assert_eq!(
            made(vec![real(2.0), CellValue::Null, int(big)]),
            [int(2), CellValue::Null, int(big)]
        );
        let mixed = vec![real(2.5), int(big), real(1.0)];
        assert_eq!(made(mixed.clone()), mixed);
        assert_eq!(made(vec![real(2.0)]), [real(2.0)]);
    }

    #[test]
    fn rounding_to_tens_goes_by_the_digits() {
        let n = 1_234_567_890_123_456_785;
        assert_eq!(round(n, 2, Round::Half), i128::from(n));
        assert_eq!(round(n, -1, Round::Half), i128::from(n) + 5);
        assert_eq!(round(-n, -1, Round::Half), -i128::from(n) - 5);
        assert_eq!(round(n, -2, Round::Down), i128::from(n) - 85);
        assert_eq!(round(-n, -2, Round::Up), -i128::from(n) - 15);
        assert_eq!(round(i64::MIN, i32::MIN, Round::Down), 0);
    }
}
