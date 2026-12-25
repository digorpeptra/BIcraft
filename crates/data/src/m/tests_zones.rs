//! Local time in a zone whose offset changes with the date (`SourceOptions::local_zone`): the clock is
//! that of a refresh on 15 July 2026, the dates are of any season.

#[path = "../../../../testsupport/zones.rs"]
mod zones;

use super::*;
use crate::LocalZone;

/// 2026-07-15T12:00Z, in ms since 1899-12-30.
const JULY: i64 = 46_218 * 86_400_000 + 43_200_000;

fn refresh_in(rule: &str) -> SourceOptions {
    let zone = LocalZone::new(zones::offsets(rule));
    SourceOptions {
        clock_utc_ms: Some(JULY),
        clock_local_offset_minutes: zone.at(JULY - 25_569 * 86_400_000),
        local_zone: Some(zone),
        ..SourceOptions::default()
    }
}

fn eq(opts: &SourceOptions, actual: &str, expected: &str) {
    let e = format!("#table({{\"OK\"}}, {{{{({actual}) = ({expected})}}}})");
    let got = load_m_with(&e, opts).map(|t| t.columns()[0].values.clone());
    assert_eq!(
        got.map_err(|e| e.to_string()),
        Ok(vec![CellValue::Bool(true)]),
        "{actual} = {expected}"
    );
}

#[test]
fn an_instant_is_on_the_day_it_was_there() {
    // half an hour before midnight, there: the offset of July would give the next day in the north,
    // the evening before is an hour early in the south
    for (rule, utc, day, time) in [
        (zones::PARIS, "2026, 1, 14, 22, 30, 0", "2026, 1, 14", "23, 30, 0"),
        (zones::PARIS, "2026, 7, 14, 21, 30, 0", "2026, 7, 14", "23, 30, 0"),
        (
            zones::NEW_YORK,
            "2026, 1, 15, 4, 30, 0",
            "2026, 1, 14",
            "23, 30, 0",
        ),
        (
            zones::KOLKATA,
            "2026, 1, 14, 18, 0, 0",
            "2026, 1, 14",
            "23, 30, 0",
        ),
        (
            zones::ADELAIDE,
            "2026, 1, 14, 13, 45, 0",
            "2026, 1, 15",
            "0, 15, 0",
        ),
        (
            zones::KIRITIMATI,
            "2026, 1, 14, 9, 45, 0",
            "2026, 1, 14",
            "23, 45, 0",
        ),
    ] {
        let o = refresh_in(rule);
        let at = format!("#datetimezone({utc}, 0, 0)");
        let local = format!("#datetime({day}, {time})");
        eq(&o, &format!("Date.From({at})"), &format!("#date({day})"));
        eq(&o, &format!("Time.From({at})"), &format!("#time({time})"));
        eq(&o, &format!("DateTime.From({at})"), &local);
        eq(
            &o,
            &format!("DateTimeZone.RemoveZone(DateTimeZone.ToLocal({at}))"),
            &local,
        );
        eq(
            &o,
            &format!("Number.From({at})"),
            &format!("Number.From({local})"),
        );
        // a column's type change, by blocks and by rows
        let column = format!(
            "Table.TransformColumnTypes(#table({{\"a\"}}, {{{{{at}}}}}), {{{{\"a\", type date}}}}){{0}}[a]"
        );
        for by_rows in [false, true] {
            let o = SourceOptions { by_rows, ..o.clone() };
            eq(&o, &column, &format!("#date({day})"));
        }
        // a local time takes the offset it has there on that day: the same instant again
        eq(
            &o,
            &format!("DateTimeZone.ToUtc(DateTimeZone.From({local}))"),
            &at,
        );
        let text = format!("DateTime.ToText({local}, [Format = \"yyyy-MM-dd HH:mm\"])");
        eq(
            &o,
            &format!("DateTimeZone.ToUtc(DateTimeZone.FromText({text}))"),
            &at,
        );
    }
}

#[test]
fn a_file_time_is_read_in_its_own_season() {
    // 2026-01-14T22:30Z and 2026-07-14T21:30Z, in 100 ns since 1601
    let paris = refresh_in(zones::PARIS);
    for (ticks, zoned) in [
        ("134129034000000000", "2026, 1, 14, 23, 30, 0, 1, 0"),
        ("134285382000000000", "2026, 7, 14, 23, 30, 0, 2, 0"),
    ] {
        let e = format!("DateTimeZone.FromFileTime({ticks})");
        eq(&paris, &e, &format!("#datetimezone({zoned})"));
        eq(
            &paris,
            &format!("DateTimeZone.ZoneHours({e})"),
            &format!("DateTimeZone.ZoneHours(#datetimezone({zoned}))"),
        );
    }
}

#[test]
fn the_clock_tests_place_an_instant_in_its_own_season() {
    // New Year's Eve at 23:30 in Paris is of last year, though 00:30 with July's offset
    let paris = refresh_in(zones::PARIS);
    let eve = "#datetimezone(2025, 12, 31, 22, 30, 0, 0, 0)";
    eq(&paris, &format!("Date.IsInPreviousYear({eve})"), "true");
    eq(&paris, &format!("Date.IsInCurrentYear({eve})"), "false");
}

#[test]
fn an_hour_shown_twice_or_skipped_has_the_standard_offset() {
    for (rule, local, hours) in [
        (zones::PARIS, "2026, 3, 29, 1, 59, 0", 1.0),
        (zones::PARIS, "2026, 3, 29, 2, 30, 0", 1.0),
        (zones::PARIS, "2026, 3, 29, 3, 0, 0", 2.0),
        (zones::PARIS, "2026, 10, 25, 1, 59, 0", 2.0),
        (zones::PARIS, "2026, 10, 25, 2, 30, 0", 1.0),
        (zones::PARIS, "2026, 10, 25, 3, 0, 0", 1.0),
        (zones::NEW_YORK, "2026, 3, 8, 2, 30, 0", -5.0),
        (zones::NEW_YORK, "2026, 11, 1, 1, 30, 0", -5.0),
        (zones::ADELAIDE, "2026, 4, 5, 2, 30, 0", 9.5),
        (zones::ADELAIDE, "2026, 10, 4, 2, 30, 0", 9.5),
        (zones::ADELAIDE, "2026, 10, 4, 3, 0, 0", 10.5),
    ] {
        let z = format!("DateTimeZone.From(#datetime({local}))");
        eq(
            &refresh_in(rule),
            &format!("DateTimeZone.ZoneHours({z}) + DateTimeZone.ZoneMinutes({z}) / 60"),
            &hours.to_string(),
        );
    }
}

#[test]
fn what_is_kept_for_a_zone_is_not_another_s() {
    let zone = |rule| LocalZone::new(zones::offsets(rule));
    assert_eq!(zone(zones::PARIS), zone(zones::PARIS));
    // the same offset in July, not in January
    assert_ne!(zone(zones::PARIS), zone("EET-2"));
    assert_ne!(
        format!("{:?}", zone(zones::PARIS)),
        format!("{:?}", zone("EET-2"))
    );
}
