//! The local clock of M evaluations: what `DateTime.LocalNow()`, `DateTimeZone.LocalNow()` and
//! their `Fixed` forms add to the UTC clock (docs/formats/data-sources.md, "Clock").
//!
//! A process-wide setting, because the offset belongs to the machine (or the server's
//! configuration), not to a session. The default is UTC (offset 0), as in the Power BI service:
//! `bicraft-cli serve` keeps it unless `--local-offset` says otherwise. The desktop app and the CLI
//! install the machine's time zone ([`LocalClock::Zone`] with
//! `bicraft_locale::calendar::machine_offset_minutes`), read at each evaluation, so a refresh
//! after a daylight-saving change gets the new offset.

use std::sync::{Arc, RwLock};

use bicraft_data::{LocalZone, SourceOptions};

/// The largest offset M accepts on a `datetimezone` (±14:00), in minutes.
pub const MAX_OFFSET_MINUTES: i32 = 14 * 60;

/// The offset of the local time zone at a UTC instant (Unix milliseconds); `None` when it is
/// unknown (then UTC is used).
pub use bicraft_data::OffsetFn;

/// Where local time comes from.
#[derive(Clone, Default)]
pub enum LocalClock {
    /// Local time is UTC (the default, and the Power BI service's).
    #[default]
    Utc,
    /// A fixed offset in minutes (`bicraft-cli serve --local-offset +02:00`).
    Fixed(i32),
    /// The machine's time zone: the offset at the evaluation's instant (daylight saving included).
    Zone(OffsetFn),
    /// The time zone of this name (`bicraft-cli serve --local-offset Europe/Paris`).
    Named(String, OffsetFn),
}

impl std::fmt::Debug for LocalClock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LocalClock::Utc => write!(f, "Utc"),
            LocalClock::Fixed(m) => write!(f, "Fixed({m})"),
            LocalClock::Zone(_) => write!(f, "Zone"),
            LocalClock::Named(name, _) => write!(f, "Named({name})"),
        }
    }
}

impl LocalClock {
    /// The offset in minutes at `unix_ms`, always within ±[`MAX_OFFSET_MINUTES`] (anything else,
    /// or an unknown zone, is UTC).
    pub fn offset_at(&self, unix_ms: i64) -> i32 {
        let off = match self {
            LocalClock::Utc => Some(0),
            LocalClock::Fixed(m) => Some(*m),
            LocalClock::Zone(f) | LocalClock::Named(_, f) => f(unix_ms),
        };
        off.filter(|m| m.unsigned_abs() <= MAX_OFFSET_MINUTES.unsigned_abs())
            .unwrap_or(0)
    }

    /// The offset in minutes of a local time (`local_ms`, its clock and calendar read as if they
    /// were UTC, Unix milliseconds): the zone's on that date ([`LocalZone::of_local`]).
    pub fn offset_of_local(&self, local_ms: i64) -> i32 {
        match self.zone() {
            Some(z) => z.of_local(local_ms).unwrap_or(0),
            None => self.offset_at(local_ms),
        }
    }

    /// The time zone, when the offset changes with the date.
    pub fn zone(&self) -> Option<LocalZone> {
        match self {
            LocalClock::Zone(f) | LocalClock::Named(_, f) => Some(LocalZone::new(f.clone())),
            LocalClock::Utc | LocalClock::Fixed(_) => None,
        }
    }

    /// Parses `--local-offset`: `±HH:MM` (`+02:00`), a whole number of minutes (`-300`), `UTC`
    /// or `Z` (0), or `machine` (also `local`): the time zone `zone` reads. (The caller, who has the
    /// zones, looks for a name first.)
    pub fn parse(text: &str, zone: Option<OffsetFn>) -> Result<LocalClock, String> {
        let t = text.trim();
        let bad = || {
            format!(
                "`{text}`: give ±HH:MM (e.g. +02:00), minutes (e.g. -300), a time zone \
                     (e.g. Europe/Paris), UTC or machine"
            )
        };
        if t.eq_ignore_ascii_case("z") || t.eq_ignore_ascii_case("utc") {
            return Ok(LocalClock::Utc);
        }
        if t.eq_ignore_ascii_case("machine") || t.eq_ignore_ascii_case("local") {
            return zone
                .map(LocalClock::Zone)
                .ok_or_else(|| format!("`{text}`: this build cannot read the machine's time zone"));
        }
        let two = |s: &str| s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit());
        let minutes = match t.split_once(':') {
            Some((h, m)) => {
                let sign = match h.as_bytes().first() {
                    Some(b'+') => 1,
                    Some(b'-') => -1,
                    _ => return Err(bad()),
                };
                let h = h.get(1..).unwrap_or_default();
                if !two(h) || !two(m) {
                    return Err(bad());
                }
                let (h, m): (i32, i32) = (h.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?);
                if m >= 60 {
                    return Err(bad());
                }
                sign * (h * 60 + m)
            }
            None => {
                let digits = t.strip_prefix(['+', '-']).unwrap_or(t);
                if digits.is_empty() || digits.len() > 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(bad());
                }
                t.parse::<i32>().map_err(|_| bad())?
            }
        };
        if minutes.unsigned_abs() > MAX_OFFSET_MINUTES.unsigned_abs() {
            return Err(format!("`{text}`: offsets go from -14:00 to +14:00"));
        }
        Ok(if minutes == 0 {
            LocalClock::Utc
        } else {
            LocalClock::Fixed(minutes)
        })
    }

    /// How the clock is described in a server's start line.
    pub fn describe(&self) -> String {
        match self {
            LocalClock::Utc => "UTC".into(),
            LocalClock::Fixed(m) => {
                let sign = if *m < 0 { '-' } else { '+' };
                format!(
                    "UTC{sign}{:02}:{:02}",
                    m.unsigned_abs() / 60,
                    m.unsigned_abs() % 60
                )
            }
            LocalClock::Zone(_) => "the machine's time zone".into(),
            LocalClock::Named(name, _) => format!("the time zone {name}"),
        }
    }
}

/// The UTC clock: Unix milliseconds now.
pub type UtcFn = Arc<dyn Fn() -> i64 + Send + Sync>;

static UTC: RwLock<Option<UtcFn>> = RwLock::new(None);

/// Sets the process's UTC clock (`None`, the default: the machine's). What a refresh is dated
/// with and what the M and DAX clock functions read; a simulation of weeks of refreshes moves it
/// on (`crates/mcp/tests/http_weeks.rs`).
pub fn set_utc_clock(clock: Option<UtcFn>) {
    *UTC.write().unwrap_or_else(|e| e.into_inner()) = clock;
}

/// Unix milliseconds now, by the process's UTC clock.
pub fn utc_now_ms() -> i64 {
    let set = UTC.read().unwrap_or_else(|e| e.into_inner()).clone();
    match set {
        Some(f) => f(),
        None => std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0)),
    }
}

static CLOCK: RwLock<LocalClock> = RwLock::new(LocalClock::Utc);

/// Sets the process's local clock (the desktop app and the CLI at start, `bicraft-cli serve` from
/// `--local-offset`).
pub fn set_local_clock(clock: LocalClock) {
    *CLOCK.write().unwrap_or_else(|e| e.into_inner()) = clock;
}

/// The process's local clock.
pub fn local_clock() -> LocalClock {
    CLOCK.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The local offset, in minutes, at `serial_ms` (milliseconds since 1899-12-30 UTC, the M clock's
/// unit).
pub(crate) fn offset_at_serial_ms(serial_ms: i64) -> i32 {
    let unix_ms = serial_ms.saturating_sub(25_569 * 86_400_000);
    local_clock().offset_at(unix_ms)
}

/// Sets the clock of an M evaluation: the instant `serial_ms` (the unit of
/// [`offset_at_serial_ms`]), in the process's local time zone or at `offset_minutes`
/// (`utc_offset_minutes`), then the same at every date.
pub(crate) fn set_on(opts: &mut SourceOptions, serial_ms: i64, offset_minutes: Option<i32>) {
    opts.clock_utc_ms = Some(serial_ms);
    opts.clock_local_offset_minutes = Some(offset_minutes.unwrap_or_else(|| offset_at_serial_ms(serial_ms)));
    opts.local_zone = match offset_minutes {
        Some(_) => None,
        None => local_clock().zone(),
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_parse() {
        let p = |t: &str| LocalClock::parse(t, None).map(|c| c.offset_at(0));
        assert_eq!(p("+02:00"), Ok(120));
        assert_eq!(p("-05:30"), Ok(-330));
        assert_eq!(p("+05:45"), Ok(345));
        assert_eq!(p("-300"), Ok(-300));
        assert_eq!(p("60"), Ok(60));
        assert_eq!(p("UTC"), Ok(0));
        assert_eq!(p("z"), Ok(0));
        assert!(p("+15:00").is_err());
        assert!(p("+02:60").is_err());
        assert!(p("900").is_err());
        assert!(p("02:00").is_err());
        assert!(p("+2:00").is_err());
        assert!(p("Europe/Paris").is_err());
        assert!(p("machine").is_err());
        assert!(p("").is_err());
        let zone: OffsetFn = Arc::new(|_| Some(60));
        assert_eq!(
            LocalClock::parse("machine", Some(zone)).map(|c| c.offset_at(0)),
            Ok(60)
        );
    }

    #[test]
    fn a_zone_is_read_at_the_instant_and_bounded() {
        // a made-up zone: +1 h before the Unix epoch, +2 h after (daylight saving)
        let zone = LocalClock::Zone(Arc::new(|ms| Some(if ms < 0 { 60 } else { 120 })));
        assert_eq!(zone.offset_at(-1), 60);
        assert_eq!(zone.offset_at(1), 120);
        assert_eq!(LocalClock::Zone(Arc::new(|_| None)).offset_at(0), 0);
        assert_eq!(LocalClock::Zone(Arc::new(|_| Some(24 * 60))).offset_at(0), 0);
        assert_eq!(LocalClock::Zone(Arc::new(|_| Some(i32::MIN))).offset_at(0), 0);
        assert_eq!(LocalClock::Fixed(i32::MIN).offset_at(0), 0);
        assert!(!LocalClock::Fixed(i32::MIN).describe().is_empty());
        assert_eq!(LocalClock::Fixed(-330).describe(), "UTC-05:30");
        assert_eq!(LocalClock::Utc.offset_at(0), 0);
    }
}
