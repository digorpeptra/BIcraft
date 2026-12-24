//! The Hijri calendar the dates of an `ar-SA` format are in: day numbers to years, months and days,
//! and back.
//!
//! Role: convert date
//!
//! The arithmetic calendar .NET documents as `HijriCalendar`: months of 30 and 29 days in turn, the
//! twelfth of 30 in the 2nd, 5th, 7th, 10th, 13th, 16th, 18th, 21st, 24th, 26th and 29th years of
//! each cycle of 30. Its first day, 18 July 622, is the one that gives the example of
//! `Date.FromText`'s page (1 Muharram 1400 is 20 November 1979).

use super::eval::MAX_DAY;

/// The serial (days since 1899-12-30) of 1 Muharram of the year 1: 18 July 622.
const FIRST_DAY: i64 = -466_580;

const CYCLE_YEARS: i64 = 30;
const CYCLE_DAYS: i64 = 10_631;

/// The month names (CLDR 48, `ar`, Islamic calendar).
pub(crate) const MONTHS: [&str; 12] = [
    "محرم",
    "صفر",
    "ربيع الأول",
    "ربيع الآخر",
    "جمادى الأولى",
    "جمادى الآخرة",
    "رجب",
    "شعبان",
    "رمضان",
    "شوال",
    "ذو القعدة",
    "ذو الحجة",
];

/// Days in the first `years` years of a cycle.
fn days_before(years: i64) -> i64 {
    let leap = [2, 5, 7, 10, 13, 16, 18, 21, 24, 26, 29];
    years * 354 + leap.iter().filter(|y| **y <= years).count() as i64
}

/// Days in the first `months` months of a year (its twelfth only in part of the years).
fn days_before_month(months: i64) -> i64 {
    months * 29 + (months + 1) / 2
}

/// The Hijri year, month and day of a serial; `None` before the calendar's first day.
pub(crate) fn from_serial(day: i64) -> Option<(i64, i64, i64)> {
    let n = day.checked_sub(FIRST_DAY).filter(|n| *n >= 0)?;
    let (cycle, rest) = (n / CYCLE_DAYS, n % CYCLE_DAYS);
    let year = (0..CYCLE_YEARS).rev().find(|y| days_before(*y) <= rest)?;
    let rest = rest - days_before(year);
    let month = (0..12).rev().find(|m| days_before_month(*m) <= rest)?;
    let d = rest - days_before_month(month) + 1;
    Some((cycle * CYCLE_YEARS + year + 1, month + 1, d))
}

/// The serial of a Hijri date; `None` when the date does not exist or is past the year 9999.
pub(crate) fn to_serial(y: i64, m: i64, d: i64) -> Option<i64> {
    if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=30).contains(&d) {
        return None;
    }
    let (cycle, year) = ((y - 1) / CYCLE_YEARS, (y - 1) % CYCLE_YEARS);
    let day = FIRST_DAY + cycle * CYCLE_DAYS + days_before(year) + days_before_month(m - 1) + d - 1;
    // the 30th of a month of 29 days is the next month's first
    (day <= MAX_DAY && from_serial(day) == Some((y, m, d))).then_some(day)
}
