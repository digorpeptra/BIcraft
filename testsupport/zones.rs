//! Time zones for tests, by their POSIX rules, so that no test reads the machine's zone or its
//! database (2026's rules, at every date).
//!
//! Role: find date (test)

use std::sync::Arc;

pub const PARIS: &str = "CET-1CEST,M3.5.0,M10.5.0/3";
pub const NEW_YORK: &str = "EST5EDT,M3.2.0,M11.1.0";
pub const KOLKATA: &str = "IST-5:30";
pub const ADELAIDE: &str = "ACST-9:30ACDT,M10.1.0,M4.1.0/3";
pub const KIRITIMATI: &str = "<+14>-14";

/// Local time minus UTC in the zone `rule`, in minutes, at a Unix millisecond.
pub fn offsets(rule: &str) -> Arc<dyn Fn(i64) -> Option<i32> + Send + Sync> {
    let zone = jiff::tz::TimeZone::posix(rule).unwrap();
    Arc::new(move |ms| {
        let at = jiff::Timestamp::from_millisecond(ms).ok()?;
        Some(zone.to_offset(at).seconds() / 60)
    })
}
