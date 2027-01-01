//! The process's local clock (`bicraft_engine::set_local_clock`, docs/formats/data-sources.md
//! "Clock"): `DateTime.LocalNow()` and `DateTimeZone.LocalNow()` add the offset it gives at the
//! evaluation's instant, UTC by default (the server's and the Power BI service's).
//!
//! The clock is process-wide, so this file is in the `commands` binary (`tests/commands/main.rs`),
//! whose other tests never read the time of day, and its own tests take turns ([`CLOCK`]).

#[path = "../../../testsupport/zones.rs"]
mod zones;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use bicraft_engine::{Interactions, LocalClock, Session, local_clock, set_local_clock, set_utc_clock};
use serde_json::{Value, json};

use crate::tempdir::TempDir;

/// The process's clock, one test at a time; put back when dropped.
static CLOCK: Mutex<()> = Mutex::new(());

pub(crate) struct Clock {
    _turn: MutexGuard<'static, ()>,
}

impl Clock {
    fn take() -> Self {
        Self {
            _turn: CLOCK.lock().unwrap_or_else(PoisonError::into_inner),
        }
    }

    /// The time stopped at `utc`, in the default zone, until dropped.
    pub(crate) fn stopped(utc: &str) -> Self {
        let clock = Self::take();
        let ms = utc.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        set_utc_clock(Some(Arc::new(move || ms)));
        clock
    }

    /// Sets the time (`2026-03-29T01:00Z`) and the zone.
    fn set(&self, utc: &str, rule: &str) {
        let ms = utc.parse::<jiff::Timestamp>().unwrap().as_millisecond();
        set_utc_clock(Some(Arc::new(move || ms)));
        set_local_clock(LocalClock::Zone(zones::offsets(rule)));
    }
}

impl Drop for Clock {
    fn drop(&mut self) {
        set_utc_clock(None);
        set_local_clock(LocalClock::Utc);
    }
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Imports table `name` reading the clock, and answers local time minus UTC (minutes) and the
/// zone's hours of `DateTimeZone.LocalNow()`.
fn offsets(s: &mut Session, name: &str) -> (f64, f64) {
    let m = "let Source = #table(type table [U = datetime, L = datetime, Z = number], \
             {{DateTimeZone.RemoveZone(DateTimeZone.UtcNow()), DateTime.LocalNow(), \
             DateTimeZone.ZoneHours(DateTimeZone.LocalNow()) + DateTimeZone.ZoneMinutes(DateTimeZone.LocalNow()) / 60}}) \
             in Source";
    run(s, "table.import", json!({"name": name, "m": m}));
    let q = format!(
        "EVALUATE ROW(\"d\", ROUND((MAX('{name}'[L]) - MAX('{name}'[U])) * 1440, 0), \"z\", MAX('{name}'[Z]))"
    );
    let v = run(s, "dax.evaluate", json!({"query": q}));
    let row = &v["results"][0]["rows"][0];
    let num = |k: &str| {
        row[k]
            .as_f64()
            .unwrap_or_else(|| panic!("{k} is not a number: {v}"))
    };
    (num("[d]"), num("[z]"))
}

/// `NOW()` minus `UTCNOW()` in minutes, by `dax.evaluate` with these extra parameters.
fn dax_offset(s: &mut Session, extra: Value) -> f64 {
    let mut p = json!({"query": "EVALUATE ROW(\"d\", ROUND((NOW() - UTCNOW()) * 1440, 0))"});
    if let (Some(p), Some(e)) = (p.as_object_mut(), extra.as_object()) {
        p.extend(e.clone());
    }
    let v = run(s, "dax.evaluate", p);
    v["results"][0]["rows"][0]["[d]"]
        .as_f64()
        .unwrap_or_else(|| panic!("not a number: {v}"))
}

#[test]
fn local_now_follows_the_process_clock() {
    let _clock = Clock::take();
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Clock"}));

    // the default: UTC, as on a server and in the Power BI service
    assert!(matches!(local_clock(), LocalClock::Utc));
    assert_eq!(offsets(&mut s, "Utc"), (0.0, 0.0));
    assert_eq!(dax_offset(&mut s, json!({})), 0.0);

    // a fixed offset (`bicraft-cli serve --local-offset -05:30`)
    set_local_clock(LocalClock::parse("-05:30", None).unwrap());
    assert_eq!(offsets(&mut s, "Fixed"), (-330.0, -5.5));
    // DAX's NOW() and UTCNOW() are apart by the same offset without `utc_offset_minutes`, with
    // or without `as_of`; the parameter, when given, wins
    assert_eq!(dax_offset(&mut s, json!({})), -330.0);
    assert_eq!(
        dax_offset(&mut s, json!({"as_of": "2026-03-10T12:00:00"})),
        -330.0
    );
    assert_eq!(dax_offset(&mut s, json!({"utc_offset_minutes": 60})), 60.0);
    assert_eq!(dax_offset(&mut s, json!({"utc_offset_minutes": 0})), 0.0);

    // a time zone read at the evaluation's instant (here a made-up zone: +2 h after 2001, as the
    // machine's zone in the desktop app and the CLI)
    set_local_clock(LocalClock::Zone(Arc::new(|unix_ms| {
        Some(if unix_ms > 1_000_000_000_000 { 120 } else { 60 })
    })));
    assert_eq!(offsets(&mut s, "Zone"), (120.0, 2.0));
    // the zone's offset at the `as_of` instant (daylight saving or a change of zone rules)
    assert_eq!(dax_offset(&mut s, json!({})), 120.0);
    assert_eq!(dax_offset(&mut s, json!({"as_of": "1990-06-01"})), 60.0);
    assert_eq!(dax_offset(&mut s, json!({"as_of": "2026-06-01"})), 120.0);

    // an unknown zone, or an offset M cannot hold, is UTC
    set_local_clock(LocalClock::Zone(Arc::new(|_| None)));
    assert_eq!(offsets(&mut s, "Unknown"), (0.0, 0.0));
    set_local_clock(LocalClock::Fixed(20 * 60));
    assert_eq!(offsets(&mut s, "TooFar"), (0.0, 0.0));
    set_local_clock(LocalClock::Utc);
}

/// The first row of a query, its values in the order asked.
fn row(s: &mut Session, query: &str, extra: Value) -> Vec<Value> {
    let mut p = json!({"query": query});
    if let (Some(p), Some(e)) = (p.as_object_mut(), extra.as_object()) {
        p.extend(e.clone());
    }
    let v = run(s, "dax.evaluate", p);
    let row = v["results"][0]["rows"][0].as_object().unwrap().clone();
    row.into_iter().map(|(_, x)| x).collect()
}

/// A model with a table of days around 11 June 2026 and a page.
fn days() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Days"}));
    let m = "Table.FromList(List.Dates(#date(2026, 6, 1), 30, #duration(1, 0, 0, 0)), Splitter.SplitByNothing(), \
             type table [Day = date])";
    run(&mut s, "table.import", json!({"name": "Cal", "m": m}));
    run(
        &mut s,
        "measure.add",
        json!({"table": "Cal", "name": "Last", "expression": "MAX(Cal[Day])", "format_string": "yyyy-mm-dd"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Cal", "name": "Utc day", "expression": "DAY(UTCTODAY()) + 0 * COUNTROWS(Cal)"}),
    );
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    s
}

fn add_visual(s: &mut Session, kind: &str, field: &str) -> String {
    add_with_role(s, kind, "Values", field)
}

fn add_with_role(s: &mut Session, kind: &str, role: &str, field: &str) -> String {
    let v = run(
        s,
        "visual.add",
        json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 200, "height": 100,
               "fields": [{"role": role, "field": field}]}),
    );
    v["visual"].as_str().unwrap().to_string()
}

/// A visual of the snapshot.
fn shown(s: &Session, name: &str) -> Value {
    let snap = s.snapshot();
    let pages = snap["report"]["pages"].as_array().unwrap();
    let mut all = pages.iter().flat_map(|p| p["visuals"].as_array().unwrap());
    all.find(|v| v["name"] == name).unwrap().clone()
}

#[test]
fn today_is_the_day_it_is_there() {
    let clock = Clock::take();
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Zones"}));
    let q = "EVALUATE ROW(\"l\", FORMAT(TODAY(), \"yyyy-mm-dd\"), \"n\", FORMAT(NOW(), \"hh:nn\"), \
             \"u\", FORMAT(UTCTODAY(), \"yyyy-mm-dd\"))";
    for (utc, rule, today, now, utc_day) in [
        (
            "2026-06-10T21:59:00Z",
            zones::PARIS,
            "2026-06-10",
            "23:59",
            "2026-06-10",
        ),
        (
            "2026-06-10T22:01:00Z",
            zones::PARIS,
            "2026-06-11",
            "00:01",
            "2026-06-10",
        ),
        (
            "2026-01-10T22:01:00Z",
            zones::PARIS,
            "2026-01-10",
            "23:01",
            "2026-01-10",
        ),
        (
            "2026-06-11T03:59:00Z",
            zones::NEW_YORK,
            "2026-06-10",
            "23:59",
            "2026-06-11",
        ),
        (
            "2026-06-10T18:31:00Z",
            zones::KOLKATA,
            "2026-06-11",
            "00:01",
            "2026-06-10",
        ),
        (
            "2026-12-31T13:31:00Z",
            zones::ADELAIDE,
            "2027-01-01",
            "00:01",
            "2026-12-31",
        ),
        (
            "2026-06-10T10:01:00Z",
            zones::KIRITIMATI,
            "2026-06-11",
            "00:01",
            "2026-06-10",
        ),
        // the night the clocks change: 01:59 is followed by 03:00, and 02:59 by 02:00
        (
            "2026-03-29T00:59:00Z",
            zones::PARIS,
            "2026-03-29",
            "01:59",
            "2026-03-29",
        ),
        (
            "2026-03-29T01:00:00Z",
            zones::PARIS,
            "2026-03-29",
            "03:00",
            "2026-03-29",
        ),
        (
            "2026-10-25T00:59:00Z",
            zones::PARIS,
            "2026-10-25",
            "02:59",
            "2026-10-25",
        ),
        (
            "2026-10-25T01:00:00Z",
            zones::PARIS,
            "2026-10-25",
            "02:00",
            "2026-10-25",
        ),
    ] {
        clock.set(utc, rule);
        assert_eq!(row(&mut s, q, json!({})), [today, now, utc_day], "{utc} {rule}");
    }
}

/// `as_of` is a local time: its offset is the one it has there on that day, not the one of the same
/// clock time in UTC.
#[test]
fn an_as_of_time_has_its_own_offset() {
    let clock = Clock::take();
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "As of"}));
    for (rule, as_of, minutes) in [
        (zones::PARIS, "2026-03-29T01:30:00", 60.0),
        (zones::PARIS, "2026-03-29T03:00:00", 120.0),
        (zones::PARIS, "2026-10-25T01:30:00", 120.0),
        (zones::NEW_YORK, "2026-03-08T03:30:00", -240.0),
        (zones::NEW_YORK, "2026-11-01T03:30:00", -300.0),
        (zones::ADELAIDE, "2026-04-05T01:30:00", 630.0),
        (zones::ADELAIDE, "2026-10-04T03:30:00", 630.0),
    ] {
        clock.set("2026-07-15T12:00:00Z", rule);
        assert_eq!(
            dax_offset(&mut s, json!({"as_of": as_of})),
            minutes,
            "{rule} {as_of}"
        );
        run(&mut s, "view.set_as_of", json!({"as_of": as_of}));
        assert_eq!(
            dax_offset(&mut s, json!({})),
            minutes,
            "{rule} {as_of}, the session's"
        );
        run(&mut s, "view.set_as_of", json!({"as_of": null}));
    }
}

/// A refresh in July reads the instants of January with January's offset; with `utc_offset_minutes`,
/// every date has that one.
#[test]
fn a_refresh_reads_each_date_in_its_season() {
    let clock = Clock::take();
    clock.set("2026-07-15T12:00:00Z", zones::PARIS);
    let dir = TempDir::new("zones-refresh");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Orders"}));
    let m = "let Source = #table(type table [At = datetimezone], {{#datetimezone(2026, 1, 14, 22, 30, 0, 0, 0)}, \
             {#datetimezone(2026, 7, 14, 21, 30, 0, 0, 0)}}), \
             Day = Table.TransformColumnTypes(Source, {{\"At\", type date}}) in Day";
    run(&mut s, "table.import", json!({"name": "Orders", "m": m}));
    run(
        &mut s,
        "file.save_as",
        json!({"path": dir.path().join("Orders.pbip")}),
    );
    let q = "EVALUATE ROW(\"a\", FORMAT(MIN(Orders[At]), \"yyyy-mm-dd\"), \"b\", FORMAT(MAX(Orders[At]), \"yyyy-mm-dd\"))";
    assert_eq!(
        row(&mut s, q, json!({})),
        ["2026-01-14", "2026-07-14"],
        "imported"
    );
    run(&mut s, "model.refresh", json!({}));
    assert_eq!(
        row(&mut s, q, json!({})),
        ["2026-01-14", "2026-07-14"],
        "refreshed"
    );
    // the rows kept for one zone are not the other's
    run(&mut s, "model.refresh", json!({"utc_offset_minutes": 120}));
    assert_eq!(
        row(&mut s, q, json!({})),
        ["2026-01-15", "2026-07-14"],
        "at +02:00"
    );
}

/// A day read at 23:30 in winter time, archived the next day in summer time: it was not over.
#[test]
fn a_period_read_before_the_clocks_change_is_told_from_a_whole_one() {
    let clock = Clock::take();
    let dir = TempDir::new("zones-policy");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    for (name, day) in [("RangeStart", 1), ("RangeEnd", 3)] {
        run(
            &mut s,
            "expression.add",
            json!({"name": name, "expression": format!("#datetime(2026, 1, {day}, 0, 0, 0) meta \
                   [IsParameterQuery=true, Type=\"DateTime\", IsParameterQueryRequired=true]")}),
        );
    }
    let m = "let Source = #table(type table [At = datetime], {{#datetime(2026, 3, 28, 9, 0, 0)}}), \
             Rows = Table.SelectRows(Source, each [At] >= RangeStart and [At] < RangeEnd) in Rows";
    run(
        &mut s,
        "table.add",
        json!({"name": "Sales", "partition": {"source_type": "m", "expression": m}}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Sales", "name": "At", "data_type": "dateTime", "source_column": "At"}),
    );
    run(
        &mut s,
        "table.set_refresh_policy",
        json!({"table": "Sales", "store": {"n": 1, "unit": "year"}, "refresh": {"n": 1, "unit": "day"}}),
    );
    run(
        &mut s,
        "file.save_as",
        json!({"path": dir.path().join("Shop.pbip")}),
    );
    let mut warned = |utc: &str| {
        clock.set(utc, zones::PARIS);
        run(&mut s, "model.refresh", json!({"apply_refresh_policy": true}))["warnings"].to_string()
    };
    // Saturday 23:30, then Sunday 14:00; Sunday is read whole on Monday
    warned("2026-03-28T22:30:00Z");
    let sunday = warned("2026-03-29T12:00:00Z");
    assert!(sunday.contains("`2026Q10328`"), "{sunday}");
}

/// What visuals show changes at midnight here, and at midnight UTC when they ask for UTC's day.
#[test]
fn kept_answers_follow_both_midnights() {
    let clock = Clock::take();
    clock.set("2026-06-10T17:00:00Z", zones::KOLKATA);
    let mut s = days();
    let card = add_visual(&mut s, "card", "[Utc day]");
    let value = |s: &Session| shown(s, &card)["data"]["rows"][0][0].clone();
    clock.set("2026-06-10T23:00:00Z", zones::KOLKATA);
    let (before, stamp) = (value(&s), s.snapshot_stamp());
    assert_eq!(before, json!(10));
    // 04:30 there, then 06:30 the same day
    clock.set("2026-06-11T01:00:00Z", zones::KOLKATA);
    assert_eq!(value(&s), json!(11));
    assert_ne!(s.snapshot_stamp(), stamp);
}

/// The last three days, by a filter and by what a slicer writes under its inputs, in Kiritimati where it
/// is already the 11th.
#[test]
fn relative_dates_count_from_the_local_day() {
    let clock = Clock::take();
    clock.set("2026-06-10T12:00:00Z", zones::KIRITIMATI);
    let mut s = days();
    let card = add_visual(&mut s, "card", "[Last]");
    run(
        &mut s,
        "visual.filter",
        json!({"page": "Main", "visual": card, "field": "Cal[Day]", "relative": {"range": "last", "count": 3, "unit": "days"}}),
    );
    let data = shown(&s, &card)["data"].to_string();
    assert!(data.contains("2026-06-11"), "{data}");

    let slicer = add_visual(&mut s, "slicer", "Cal[Day]");
    run(
        &mut s,
        "view.interact",
        json!({"action": "slicer_relative", "page": "Main", "visual": slicer, "range": "last", "duration": 3, "period": "days"}),
    );
    let relative = shown(&s, &slicer)["slicer"]["relative"].clone();
    assert_eq!(
        (&relative["from"], &relative["to"]),
        (&json!("2026-06-09"), &json!("2026-06-11")),
        "{relative}"
    );
}

/// On 30 June 2027 at UTC it is July in Kiritimati: a new report's dates and a forecast from today
/// start there.
#[test]
fn a_new_report_and_a_forecast_start_from_the_local_day() {
    let clock = Clock::take();
    let dates = |utc: &str, rule: &str| {
        clock.set(utc, rule);
        let v = run(&mut Session::new(), "template.new", json!({"id": "plant"}));
        v["shifted_months"].as_i64().unwrap()
    };
    let june = dates("2027-06-30T12:00:00Z", zones::PARIS);
    assert_eq!(dates("2027-06-30T12:00:00Z", zones::KIRITIMATI), june + 1);

    clock.set("2026-06-10T12:00:00Z", zones::KIRITIMATI);
    let mut s = days();
    let line = add_with_role(
        &mut s,
        "bicraftLineAreaPlus9D2B6F4A8C0E3B5D7F1A",
        "value",
        "[Last]",
    );
    let midnight = "2026-06-11T00:00:00Z".parse::<jiff::Timestamp>().unwrap();
    assert_eq!(
        shown(&s, &line)["chart_pack"]["today"].as_f64(),
        Some(midnight.as_millisecond() as f64)
    );
}

/// A page filtered to the last 60 minutes is another one a minute later; one filtered to days is not.
#[test]
fn a_snapshot_by_the_hour_is_a_minutes() {
    let clock = Clock::take();
    clock.set("2026-06-10T12:00:00Z", zones::PARIS);
    let mut s = days();
    let card = add_visual(&mut s, "card", "[Last]");
    let view = Interactions::default();
    let mut filter = |unit: &str| {
        run(
            &mut s,
            "visual.filter",
            json!({"page": "Main", "visual": card, "field": "Cal[Day]", "relative": {"range": "last", "count": 60, "unit": unit}}),
        );
        clock.set("2026-06-10T12:00:00Z", zones::PARIS);
        let first = s.snapshot_minute(&view);
        clock.set("2026-06-10T12:01:00Z", zones::PARIS);
        (first, s.snapshot_minute(&view))
    };
    assert_eq!(filter("days"), (None, None));
    let (first, next) = filter("minutes");
    assert!(first.is_some() && next > first, "{first:?} {next:?}");
}

/// A measure and a role that read `NOW()` are answered at the time of the question: they kept the day's
/// first answer. What reads no moment keeps its own, and the page is another one a minute later.
#[test]
fn what_reads_now_is_answered_at_the_time_of_the_question() {
    let clock = Clock::take();
    clock.set("2026-06-10T08:00:00Z", "UTC0");
    let mut s = days();
    for (name, dax) in [
        ("Clock", "FORMAT(NOW(), \"hh:nn\")"),
        ("Through", "\"at \" & [Clock]"),
        ("Date now", "FORMAT(TODAY(), \"yyyy-mm-dd\")"),
    ] {
        let p = json!({"table": "Cal", "name": name, "expression": dax});
        run(&mut s, "measure.add", p);
    }
    let [day, now, through] = ["[Date now]", "[Clock]", "[Through]"].map(|m| add_visual(&mut s, "card", m));
    let view = Interactions::default();
    let told = |s: &Session, v: &str| shown(s, v)["data"]["rows"][0][0].clone();
    assert_eq!(told(&s, &now), "08:00");
    assert_eq!(told(&s, &through), "at 08:00");
    let minute = s.snapshot_minute(&view);
    clock.set("2026-06-10T15:30:00Z", "UTC0");
    assert_eq!(told(&s, &now), "15:30");
    assert_eq!(told(&s, &through), "at 15:30");
    assert_eq!(told(&s, &day), "2026-06-10");
    assert!(minute.is_some() && s.snapshot_minute(&view) > minute);
    let p = json!({"page": "Main", "visual": now});
    assert_eq!(run(&mut s, "visual.rows", p)["data"]["rows"][0][0], "15:30");

    // the days a role keeps, by the hour
    run(&mut s, "role.add", json!({"name": "Early"}));
    let filter = "HOUR(NOW()) < 12";
    let p = json!({"role": "Early", "table": "Cal", "filter_expression": filter});
    run(&mut s, "role.set_filter", p);
    run(
        &mut s,
        "view.interact",
        json!({"action": "view_as", "roles": ["Early"]}),
    );
    let mut rows = |utc: &str| {
        clock.set(utc, "UTC0");
        let q = json!({"query": "EVALUATE ROW(\"n\", COUNTROWS(Cal) + 0)"});
        run(&mut s, "dax.evaluate", q)["results"][0]["rows"][0]["[n]"].as_i64()
    };
    let early = rows("2026-06-11T08:00:00Z");
    assert!(early > Some(0), "{early:?}");
    assert_eq!(rows("2026-06-11T15:30:00Z"), Some(0));
}

/// [`days`] with what is computed in the session and reads the clock: a column of the day, one that reads it, one of the
/// minute, a table, a measure over each.
fn days_computed_here() -> Session {
    let mut s = days();
    let mut add = |id: &str, table: &str, name: &str, dax: &str| {
        let p = json!({"table": table, "name": name, "expression": dax});
        run(&mut s, id, p);
    };
    add("column.add", "Cal", "Asked", "FORMAT(TODAY(), \"yyyy-mm-dd\")");
    add("column.add", "Cal", "After", "\"after \" & Cal[Asked]");
    add("column.add", "Cal", "Utc", "FORMAT(UTCTODAY(), \"yyyy-mm-dd\")");
    add("column.add", "Cal", "Past", "Cal[Day] < TODAY()");
    run(
        &mut s,
        "table.add",
        json!({"name": "Now", "partition": {"source_type": "calculated",
               "expression": "ROW(\"Day\", FORMAT(TODAY(), \"yyyy-mm-dd\"))"}}),
    );
    for (name, dax) in [
        ("Told", "MAX(Cal[After])"),
        ("Told utc", "MAX(Cal[Utc])"),
        ("Told table", "MAX('Now'[Day])"),
        ("Days past", "CALCULATE(COUNTROWS(Cal), Cal[Past] = TRUE()) + 0"),
    ] {
        let p = json!({"table": "Cal", "name": name, "expression": dax});
        run(&mut s, "measure.add", p);
    }
    s
}

const TOLD: &str = "EVALUATE ROW(\"a\", [Told], \"u\", [Told utc], \"t\", [Told table], \"p\", [Days past])";

/// What is computed in the session of the day follows the day asked for, and the one it has become: it kept the first.
#[test]
fn what_is_computed_here_follows_the_day() {
    let clock = Clock::take();
    clock.set("2026-06-10T20:00:00Z", zones::KOLKATA);
    let mut s = days_computed_here();
    let at = |day: &str, utc: &str, past: u32| {
        vec![json!(format!("after {day}")), json!(utc), json!(day), json!(past)]
    };
    // 01:30 on the 11th there
    assert_eq!(row(&mut s, TOLD, json!({})), at("2026-06-11", "2026-06-10", 10));
    for (day, past) in [("2026-06-05", 4), ("2026-06-20", 19), ("2026-06-05", 4)] {
        let got = row(&mut s, TOLD, json!({"as_of": format!("{day}T12:00:00")}));
        assert_eq!(got, at(day, day, past), "as of {day}");
    }
    assert_eq!(row(&mut s, TOLD, json!({})), at("2026-06-11", "2026-06-10", 10));
    // midnight at UTC, then there
    clock.set("2026-06-11T01:00:00Z", zones::KOLKATA);
    assert_eq!(row(&mut s, TOLD, json!({})), at("2026-06-11", "2026-06-11", 10));
    clock.set("2026-06-11T19:00:00Z", zones::KOLKATA);
    assert_eq!(row(&mut s, TOLD, json!({})), at("2026-06-12", "2026-06-11", 11));
    run(&mut s, "view.set_as_of", json!({"as_of": "2026-06-03"}));
    assert_eq!(row(&mut s, TOLD, json!({}))[0], "after 2026-06-03");
}

/// The same in what a window shows: its visuals, its slicer, the rows of the Data view, in a session left open overnight.
#[test]
fn a_window_left_open_shows_the_new_day() {
    let clock = Clock::take();
    clock.set("2026-06-10T20:00:00Z", "UTC0");
    let mut s = days_computed_here();
    let names = ["[Told]", "[Told table]", "[Days past]"].map(|m| add_visual(&mut s, "card", m));
    let slicer = add_visual(&mut s, "slicer", "Cal[Asked]");
    let told = |s: &mut Session| {
        let mut out: Vec<Value> = names
            .iter()
            .map(|v| shown(s, v)["data"]["rows"][0][0].clone())
            .collect();
        out.push(shown(s, &slicer)["data"]["rows"][0][0].clone());
        let p = json!({"table": "Cal", "columns": ["After"], "limit": 1});
        out.push(run(s, "table.rows", p)["rows"][0][0].clone());
        let p = json!({"table": "Cal", "columns": ["After"], "limit": 1,
                       "sort": {"column": "After", "descending": true}});
        out.push(run(s, "table.rows", p)["rows"][0][0].clone());
        out
    };
    let of = |day: &str, past: u32| {
        let after = json!(format!("after {day}"));
        vec![
            after.clone(),
            json!(day),
            json!(past),
            json!(day),
            after.clone(),
            after,
        ]
    };
    assert_eq!(told(&mut s), of("2026-06-10", 9));
    clock.set("2026-06-11T06:00:00Z", "UTC0");
    assert_eq!(told(&mut s), of("2026-06-11", 10));
    assert_eq!(told(&mut s), of("2026-06-11", 10));
}

/// A column computed here that reads `NOW()` is of the minute, as a measure is, and so is the page that shows it; an
/// `as_of` is exact.
#[test]
fn a_moment_computed_here_is_of_the_minute() {
    let clock = Clock::take();
    clock.set("2026-06-10T08:00:00Z", zones::PARIS);
    let mut s = days();
    for (name, dax) in [("Here", "NOW()"), ("There", "UTCNOW()")] {
        let text = format!("FORMAT({dax}, \"hh:nn:ss\")");
        let p = json!({"table": "Cal", "name": name, "expression": text});
        run(&mut s, "column.add", p);
    }
    let p = json!({"table": "Cal", "name": "Both", "expression": "MAX(Cal[Here]) & \" \" & MAX(Cal[There])"});
    run(&mut s, "measure.add", p);
    let card = add_visual(&mut s, "card", "[Both]");
    let view = Interactions::default();
    let told = |s: &Session| shown(s, &card)["data"]["rows"][0][0].clone();
    assert_eq!(told(&s), "10:00:00 08:00:00");
    let minute = s.snapshot_minute(&view);
    clock.set("2026-06-10T08:05:00Z", zones::PARIS);
    assert_eq!(told(&s), "10:05:00 08:05:00");
    assert!(minute.is_some() && s.snapshot_minute(&view) > minute);
    let mut asked = |as_of: &str| {
        let q = "EVALUATE ROW(\"b\", [Both])";
        row(&mut s, q, json!({"as_of": as_of, "utc_offset_minutes": 60}))[0].clone()
    };
    assert_eq!(asked("2026-06-10T07:00:10"), "07:00:10 06:00:10");
    assert_eq!(asked("2026-06-10T07:00:40"), "07:00:40 06:00:40");
}

/// The rows a role keeps by such a column are those of the day it is, whatever day a question names.
#[test]
fn roles_keep_the_rows_of_the_day_it_is() {
    let clock = Clock::take();
    clock.set("2026-06-10T08:00:00Z", "UTC0");
    let mut s = days_computed_here();
    run(&mut s, "role.add", json!({"name": "Past"}));
    let p = json!({"role": "Past", "table": "Cal", "filter_expression": "Cal[Past]"});
    run(&mut s, "role.set_filter", p);
    let p = json!({"action": "view_as", "roles": ["Past"]});
    run(&mut s, "view.interact", p);
    let q = "EVALUATE ROW(\"n\", COUNTROWS(Cal), \"p\", [Days past])";
    assert_eq!(row(&mut s, q, json!({})), [9, 9]);
    for _ in 0..2 {
        assert_eq!(row(&mut s, q, json!({"as_of": "2026-06-25"})), [9, 9]);
    }
    clock.set("2026-06-12T08:00:00Z", "UTC0");
    assert_eq!(row(&mut s, q, json!({})), [11, 11]);
}

/// Drawn: models whose columns, tables and measures read the clock one through another, and a session asked at one time after
/// the other, some given by `as_of`; each answer is that of a session made for the question. `BICRAFT_FUZZ_CASES` and
/// `BICRAFT_FUZZ_SEED` ask more or others.
#[test]
fn a_session_answers_at_any_time_as_one_just_opened() {
    let var = |name: &str, or: u64| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(or)
    };
    let (cases, start) = (var("BICRAFT_FUZZ_CASES", 6), var("BICRAFT_FUZZ_SEED", 1_033_000));
    const READS: &[&str] = &["TODAY()", "NOW()", "UTCTODAY()", "UTCNOW()", "DATE(2026, 6, 12)"];
    const TIMES: &[&str] = &[
        "2026-06-10T17:59:30Z",
        "2026-06-10T18:00:10Z",
        "2026-06-10T18:29:59Z",
        "2026-06-10T18:30:01Z",
        "2026-06-10T23:59:50Z",
        "2026-06-11T00:00:20Z",
        "2026-06-11T18:31:00Z",
        "2026-06-14T03:00:00Z",
    ];
    const GIVEN: &[&str] = &[
        "2026-06-05",
        "2026-06-05T00:00:20",
        "2026-06-05T00:00:40",
        "2026-06-20T23:30:00",
    ];
    let clock = Clock::take();
    let mut asked = 0;
    for case in start..start + cases {
        let mut state = case.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut below = move |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as usize % n
        };
        let mut steps: Vec<(&str, Value)> = Vec::new();
        let mut columns: Vec<String> = Vec::new();
        for i in 0..4 {
            let read = READS[below(READS.len())];
            let own = match below(4) {
                0 => format!("INT({read}) - INT(Cal[Day])"),
                1 => format!("Cal[Day] < {read}"),
                2 => format!("FORMAT({read}, \"yyyy-mm-dd hh:nn\")"),
                _ => format!("COUNTROWS(FILTER(ALL(Cal[Day]), Cal[Day] <= {read}))"),
            };
            let e = match columns.last() {
                Some(c) if below(3) == 0 => format!("Cal[{c}] & \"/\" & Cal[Day]"),
                _ => own,
            };
            steps.push((
                "column.add",
                json!({"table": "Cal", "name": format!("C{i}"), "expression": e}),
            ));
            columns.push(format!("C{i}"));
        }
        let of = |below: &mut dyn FnMut(usize) -> usize| columns[below(columns.len())].clone();
        let made = match below(3) {
            0 => format!("ROW(\"V\", {})", READS[below(READS.len())]),
            1 => format!(
                "SELECTCOLUMNS(TOPN(3, Cal, Cal[Day]), \"V\", Cal[{}])",
                of(&mut below)
            ),
            _ => format!(
                "SELECTCOLUMNS(FILTER(Cal, Cal[Day] < {}), \"V\", Cal[Day])",
                READS[below(READS.len())]
            ),
        };
        steps.push((
            "table.add",
            json!({"name": "Made", "partition": {"source_type": "calculated", "expression": made}}),
        ));
        let measures = [
            format!(
                "CONCATENATEX(VALUES(Cal[{0}]), Cal[{0}], \",\", Cal[{0}])",
                of(&mut below)
            ),
            "COUNTROWS(Made) & \" \" & MAXX(Made, Made[V] & \"\")".to_string(),
            format!(
                "CALCULATE(COUNTROWS(Cal), Cal[{0}] = MAX(Cal[{0}]))",
                of(&mut below)
            ),
        ];
        for (i, e) in measures.iter().enumerate() {
            steps.push((
                "measure.add",
                json!({"table": "Cal", "name": format!("M{i}"), "expression": e}),
            ));
        }
        let open = || {
            let mut s = days();
            for (id, p) in &steps {
                run(&mut s, id, p.clone());
            }
            let cards = ["[M0]", "[M1]", "[M2]"].map(|m| add_visual(&mut s, "card", m));
            (s, cards)
        };
        clock.set(TIMES[0], zones::KOLKATA);
        let (mut long, cards) = open();
        let mut done: Vec<String> = Vec::new();
        for _ in 0..14 {
            let time = TIMES[below(TIMES.len())];
            let given = (below(3) == 0).then(|| GIVEN[below(GIVEN.len())]);
            let (kind, k, c) = (below(4), below(3), of(&mut below));
            let ask = |s: &mut Session, cards: &[String; 3]| match kind {
                0 => {
                    run(s, "view.set_as_of", json!({"as_of": given}));
                    let v = shown(s, &cards[k])["data"].clone();
                    run(s, "view.set_as_of", json!({"as_of": null}));
                    v["rows"].clone()
                }
                1 => run(
                    s,
                    "table.rows",
                    json!({"table": "Cal", "columns": [c], "limit": 40}),
                )["rows"]
                    .clone(),
                2 => {
                    let q = format!(
                        "EVALUATE SUMMARIZECOLUMNS(Cal[{c}], \"n\", COUNTROWS(Cal)) ORDER BY Cal[{c}]"
                    );
                    run(s, "dax.evaluate", json!({"query": q, "as_of": given}))["results"][0]["rows"].clone()
                }
                _ => {
                    let q = "EVALUATE ROW(\"a\", [M0], \"b\", [M1], \"c\", [M2])";
                    run(s, "dax.evaluate", json!({"query": q, "as_of": given}))["results"][0]["rows"].clone()
                }
            };
            clock.set(time, zones::KOLKATA);
            done.push(format!("{time} as_of {given:?}: way {kind}, M{k}, {c}"));
            let got = ask(&mut long, &cards);
            let (mut fresh, own) = open();
            let right = ask(&mut fresh, &own);
            assert_eq!(got, right, "seed {case}, after {done:#?}\n{steps:#?}");
            assert!(
                right.as_array().is_some_and(|r| !r.is_empty()),
                "seed {case}: {done:?}"
            );
            asked += 1;
        }
    }
    println!("{asked} questions");
}

/// Several who ask one session at once, each at a day of its own: what one computes is not what another is told.
#[test]
fn questions_of_several_days_at_once_have_each_their_own() {
    let clock = Clock::take();
    clock.set("2026-06-10T08:00:00Z", "UTC0");
    let s = days_computed_here();
    std::thread::scope(|threads| {
        for t in 0..6u32 {
            let s = &s;
            threads.spawn(move || {
                for i in 0..40u32 {
                    let day = (i * 7 + t * 5) % 28 + 2;
                    let date = format!("2026-06-{day:02}");
                    let p = json!({"query": TOLD, "as_of": date});
                    let v = s.execute_shared("dax.evaluate", &p, None).unwrap();
                    let row = &v["results"][0]["rows"][0];
                    let told = [&row["[a]"], &row["[t]"], &row["[p]"]];
                    assert_eq!(
                        told,
                        [&json!(format!("after {date}")), &json!(date), &json!(day - 1)],
                        "{date}: {v}"
                    );
                }
            });
        }
    });
}
