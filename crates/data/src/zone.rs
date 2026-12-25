//! The time zone of an M evaluation ([`crate::SourceOptions::local_zone`]): what local time is at
//! an instant that is not now, so that a winter date converted in summer has its winter offset
//! (docs/formats/data-sources.md, "Clock").
//!
//! Role: resolve date (locale)

use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

/// Local time minus UTC, in minutes, at a UTC instant (Unix milliseconds); `None` when unknown.
pub type OffsetFn = Arc<dyn Fn(i64) -> Option<i32> + Send + Sync>;

/// The largest offset a `datetimezone` holds (±14:00), in minutes.
const MAX_OFFSET: u32 = 14 * 60;
/// Further than any two zones are apart, so that an instant this far before (after) a local time
/// read as UTC is before (after) that local time wherever it is.
const REACH_MS: i64 = 15 * 3_600_000;
const DAY_MS: i64 = 86_400_000;

/// A time zone, known by the offsets it answers. Two are equal, and print the same, when they
/// answer the same offsets from 1970 to 2050: what a kept result depends on.
#[derive(Clone)]
pub struct LocalZone(OffsetFn);

impl LocalZone {
    pub fn new(offset: OffsetFn) -> Self {
        Self(offset)
    }

    /// The offset at the instant `unix_ms`; `None` when unknown or past ±14:00.
    pub fn at(&self, unix_ms: i64) -> Option<i32> {
        (self.0)(unix_ms).filter(|m| m.unsigned_abs() <= MAX_OFFSET)
    }

    /// The offset of the local time `local_ms` (its clock and calendar read as if they were UTC,
    /// Unix milliseconds). An hour the clocks show twice, or skip, has the zone's standard offset,
    /// the smaller one, as .NET documents
    /// (<https://learn.microsoft.com/en-us/dotnet/api/system.timezoneinfo.getutcoffset>).
    pub fn of_local(&self, local_ms: i64) -> Option<i32> {
        let before = self.at(local_ms.saturating_sub(REACH_MS))?;
        let after = self.at(local_ms.saturating_add(REACH_MS))?;
        let holds = |o: i32| {
            let instant = local_ms.saturating_sub(i64::from(o).saturating_mul(60_000));
            self.at(instant) == Some(o)
        };
        Some(match (holds(before), holds(after)) {
            (true, false) => before,
            (false, true) => after,
            _ => before.min(after),
        })
    }

    /// A number of the offsets answered every five days from 1970 to 2050.
    fn print(&self) -> u64 {
        let mut h = DefaultHasher::new();
        let mut last = None;
        for day in (0..29_220i64).step_by(5) {
            let o = self.at(day.saturating_mul(DAY_MS));
            if last != Some(o) {
                (day, o).hash(&mut h);
                last = Some(o);
            }
        }
        h.finish()
    }
}

impl fmt::Debug for LocalZone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LocalZone({:016x})", self.print())
    }
}

impl PartialEq for LocalZone {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.print() == other.print()
    }
}
