//! Answers whose public reference page gives them (G330): the digits of dates, times and durations
//! below the millisecond, the Hijri calendar, the local time of a datetimezone, the last digit of
//! some numbers, and what is an error. None was compared with Desktop.

use super::*;

fn with(e: &str, opts: &SourceOptions) -> Result<Vec<CellValue>, String> {
    load_m_with(e, opts)
        .map(|t| t.columns()[0].values.clone())
        .map_err(|e| e.to_string())
}

fn eq_in(opts: &SourceOptions, actual: &str, expected: &str) {
    let e = format!("#table({{\"OK\"}}, {{{{({actual}) = ({expected})}}}})");
    assert_eq!(
        with(&e, opts),
        Ok(vec![CellValue::Bool(true)]),
        "{actual} = {expected}"
    );
}

fn eq(actual: &str, expected: &str) {
    eq_in(&SourceOptions::default(), actual, expected);
}

fn fails(expr: &str) {
    eq(&format!("(try {expr})[HasError]"), "true");
}

/// A caller whose local time is `minutes` ahead of UTC.
fn zone(minutes: i32) -> SourceOptions {
    SourceOptions {
        clock_local_offset_minutes: Some(minutes),
        ..SourceOptions::default()
    }
}

#[test]
fn times_keep_their_seven_digits() {
    eq(
        "Duration.From(\"2.05:55:20.34567\")",
        "#duration(2, 5, 55, 20.3456700)",
    );
    eq(
        "Duration.ToText(Duration.From(\"2.05:55:20.34567\"))",
        "\"2.05:55:20.3456700\"",
    );
    eq("Duration.Seconds(#duration(0, 0, 0, 0.0000001)) > 0", "true");
    eq(
        "DateTime.ToText(#datetime(2010, 12, 30, 2, 4, 50.36973), [Format = \"dd MMM yyyy HH:mm:ss.ffffff\", Culture = \"de-DE\"])",
        "\"30 Dez 2010 02:04:50.369730\"",
    );
    let t = "#datetime(2024, 5, 3, 14, 33, 20.1234567)";
    // each form of text: ISO 8601, a culture's date, a month's name, a format
    for (text, options) in [
        ("2024-05-03T14:33:20.1234567", "null"),
        ("5/3/2024 14:33:20.1234567", "null"),
        ("5/3/2024 2:33:20.1234567 PM", "null"),
        ("2024/05/03 14:33:20.1234567", "null"),
        ("3 May 2024 14:33:20.1234567", "null"),
        (
            "03052024 143320.1234567",
            "[Format = \"ddMMyyyy HHmmss.fffffff\"]",
        ),
    ] {
        eq(&format!("DateTime.FromText(\"{text}\", {options})"), t);
    }
    // the digits after the seventh are dropped, and fewer digits than letters are read as written
    eq(
        "Time.FromText(\"14:33:20.12345679\")",
        "#time(14, 33, 20.1234567)",
    );
    eq(
        "DateTime.FromText(\"2024 20.5\", [Format = \"yyyy ss.fff\"])",
        "#datetime(2024, 1, 1, 0, 0, 20.5)",
    );
    eq(&format!("Time.Second({t})"), "20.1234567");
    eq(
        &format!("{t} - #datetime(2024, 5, 3, 14, 33, 20)"),
        "#duration(0, 0, 0, 0.1234567)",
    );
    eq(
        "Text.FromBinary(Json.FromValue({#time(1, 2, 3.0000001), #duration(0, 0, 0, 0.25)}))",
        "\"[\"\"01:02:03.0000001\"\",\"\"PT0.25S\"\"]\"",
    );
    eq(
        "Expression.Evaluate(Expression.Constant(#time(1, 2, 3.0000001)), #shared)",
        "#time(1, 2, 3.0000001)",
    );
    // the pages of Date.EndOfDay and Time.EndOfHour
    eq(
        "Date.EndOfDay(#datetime(2011, 5, 14, 17, 0, 0))",
        "#datetime(2011, 5, 14, 23, 59, 59.9999999)",
    );
    eq(
        "Time.EndOfHour(#datetime(2011, 5, 14, 17, 0, 0))",
        "#datetime(2011, 5, 14, 17, 59, 59.9999999)",
    );
    // hour 24 is midnight, and nothing past it
    eq("Time.FromText(\"24:00:00\") = null", "false");
    fails("Time.FromText(\"24:00:00.0000001\")");
}

/// A long duration has more ticks than a double has digits: whole parts are counted exactly.
#[test]
fn long_durations_are_exact() {
    eq(
        "#duration(10000000, 1, 1, 1) - #duration(10000000, 1, 1, 0)",
        "#duration(0, 0, 0, 1)",
    );
    for beyond in [
        "#duration(10700000, 0, 0, 0)",
        "#duration(1e300, 0, 0, 0)",
        "#duration(8e6, 1e9, 0, 0)",
    ] {
        fails(beyond);
    }
}

/// A sum of durations or a date of a list past the last one is an error, not the last one or a date
/// that does not exist.
#[test]
fn what_is_past_the_last_duration_or_date_is_an_error() {
    eq(
        "#duration(5000000, 0, 0, 0) + #duration(5000000, 0, 0, 0)",
        "#duration(10000000, 0, 0, 0)",
    );
    fails("#duration(10000000, 0, 0, 0) + #duration(10000000, 0, 0, 0)");
    fails("#duration(-10000000, 0, 0, 0) - #duration(10000000, 0, 0, 0)");
    eq(
        "List.Last(List.Dates(#date(9999, 12, 30), 2, #duration(1, 0, 0, 0)))",
        "#date(9999, 12, 31)",
    );
    fails("List.Dates(#date(9999, 12, 30), 3, #duration(1, 0, 0, 0))");
    fails("List.Dates(#date(1, 1, 2), 3, #duration(-1, 0, 0, 0))");
    fails("List.DateTimes(#datetime(9999, 12, 31, 12, 0, 0), 2, #duration(0, 12, 0, 0))");
}

/// Values that are equal are one key wherever rows are matched by one: a datetimezone at two offsets, 0
/// and -0; and those that are not are two, whatever their texts hold.
#[test]
fn equal_values_are_one_key() {
    let at = "#datetimezone(2024, 1, 1, 12, 0, 0, 2, 0), #datetimezone(2024, 1, 1, 10, 0, 0, 0, 0)";
    eq(&format!("List.Count(List.Distinct({{{at}}}))"), "1");
    let table = format!("Table.FromColumns({{{{{at}}}, {{1, 2}}}}, {{\"k\", \"v\"}})");
    eq(&format!("Table.RowCount(Table.Distinct({table}, \"k\"))"), "1");
    eq(
        &format!("Table.Group({table}, \"k\", {{{{\"s\", each List.Sum([v])}}}})[s]"),
        "{3}",
    );
    eq(
        &format!(
            "Table.RowCount(Table.Join({table}, \"k\", Table.RenameColumns({table}, {{{{\"k\", \"l\"}}, {{\"v\", \"w\"}}}}), \"l\"))"
        ),
        "4",
    );
    // apart by less than what an offset in milliseconds was taken for
    eq(
        "List.Count(List.Distinct({#datetimezone(2024, 1, 1, 12, 0, 0.72, 2, 0), #datetimezone(2024, 1, 1, 12, 0, 0, 0, 0)}))",
        "2",
    );
    eq(
        "Table.AddRankColumn(#table({\"a\"}, {{0}, {-1 * 0}}), \"r\", \"a\")[r]",
        "{1, 1}",
    );
    eq(
        "Table.Sort(#table({\"a\", \"b\"}, {{0, \"x\"}, {-1 * 0, \"y\"}, {0, \"w\"}}), {\"a\", \"b\"})[b]",
        "{\"w\", \"x\", \"y\"}",
    );
    eq(
        "Table.RowCount(Table.Distinct(#table({\"a\", \"b\"}, \
         {{\"a#(0001)#(0022)b\", \"c\"}, {\"a\", \"b#(0001)#(0022)c\"}})))",
        "2",
    );
}

/// A list of a key function and an order sorts as the function alone does, one of the library's with an
/// optional argument too.
#[test]
fn a_library_function_is_a_key_beside_an_order() {
    eq(
        "List.Sort({\"a\", \"B\", \"c\"}, {Text.Lower, Order.Descending})",
        "{\"c\", \"B\", \"a\"}",
    );
    eq(
        "List.MaxN({\"a\", \"B\"}, 1, {Text.Lower, Order.Ascending})",
        "{\"B\"}",
    );
}

/// Every list of the lists `List.Zip` puts together is as long as the longest: many short ones beside a
/// long one are stopped before the memory is.
#[test]
fn a_zip_of_many_lists_is_capped() {
    eq("List.Zip({{1, 2}, {3}})", "{{1, 3}, {2, null}}");
    let many = "#table({\"a\"}, List.Zip(List.Repeat({{1..100000}}, 100000)))";
    let e = with(many, &SourceOptions::default()).unwrap_err();
    assert!(e.contains("List.Zip"), "{e}");
}

/// A model's datetime holds milliseconds, whatever the evaluator keeps.
#[test]
fn a_load_drops_the_digits_below_the_millisecond() {
    let at = |s: &str| {
        with(
            &format!("#table({{\"A\"}}, {{{{#datetime(2024, 5, 3, 1, 2, {s})}}}})"),
            &zone(0),
        )
        .unwrap()
    };
    assert_eq!(at("3.1239999"), at("3.123"));
    assert_ne!(at("3.1239999"), at("3.124"));
    eq(
        "Number.From(#datetime(2024, 5, 3, 1, 2, 3.1239999)) = Number.From(#datetime(2024, 5, 3, 1, 2, 3.123))",
        "true",
    );
}

#[test]
fn a_saudi_format_is_in_the_hijri_calendar() {
    eq(
        "Date.FromText(\"1400\", [Format = \"yyyy\", Culture = \"ar-SA\"])",
        "#date(1979, 11, 20)",
    );
    eq(
        "Date.ToText(#date(2000, 1, 1), [Format = \"yyyy\", Culture = \"ar-SA\"])",
        "\"1420\"",
    );
    // every day of a few cycles comes back, a month's name included
    eq(
        "List.MatchesAll(List.Dates(#date(1950, 1, 1), 25000, #duration(1, 0, 0, 0)), (d) =>
            let o = [Format = \"d MMMM yyyy\", Culture = \"ar-SA\"] in Date.FromText(Date.ToText(d, o), o) = d)",
        "true",
    );
    // the 30th of a month of 29 days, a date before the calendar and a year past ours
    fails("Date.FromText(\"30/02/1420\", [Format = \"dd/MM/yyyy\", Culture = \"ar-SA\"])");
    fails("Date.ToText(#date(600, 1, 1), [Format = \"yyyy\", Culture = \"ar-SA\"])");
    fails("Date.FromText(\"9999\", [Format = \"yyyy\", Culture = \"ar-SA\"])");
    // the round-trip format and other Arabic cultures are Gregorian
    eq(
        "Text.Start(DateTime.ToText(#datetime(2000, 1, 1, 0, 0, 0), [Format = \"o\", Culture = \"ar-SA\"]), 4)",
        "\"2000\"",
    );
    eq(
        "Date.ToText(#date(2000, 1, 1), [Format = \"yyyy\", Culture = \"ar-EG\"])",
        "\"2000\"",
    );
}

#[test]
fn a_datetimezone_is_converted_at_the_local_time() {
    // 23:30 at -2 is 03:30 the next day at +2
    let z = "#datetimezone(2024, 5, 3, 23, 30, 0, -2, 0)";
    let c = zone(120);
    eq_in(&c, &format!("Date.From({z})"), "#date(2024, 5, 4)");
    eq_in(&c, &format!("Time.From({z})"), "#time(3, 30, 0)");
    eq_in(
        &c,
        &format!("DateTime.From({z}, \"fr-FR\")"),
        "#datetime(2024, 5, 4, 3, 30, 0)",
    );
    eq_in(
        &c,
        &format!("Number.From({z})"),
        "Number.From(#datetime(2024, 5, 4, 3, 30, 0))",
    );
    // a column's type change too
    eq_in(
        &c,
        &format!(
            "Table.TransformColumnTypes(#table({{\"A\"}}, {{{{{z}}}}}), {{{{\"A\", type date}}}}){{0}}[A]"
        ),
        "#date(2024, 5, 4)",
    );
    // the functions that take the clock as written still do
    eq_in(&c, &format!("DateTime.Date({z})"), "#date(2024, 5, 3)");
    eq_in(
        &c,
        &format!("DateTimeZone.RemoveZone({z})"),
        "#datetime(2024, 5, 3, 23, 30, 0)",
    );
    eq_in(
        &c,
        "(try DateTime.From(#datetimezone(9999, 12, 31, 23, 0, 0, -14, 0)))[HasError]",
        "true",
    );
}

#[test]
fn the_last_digit_is_the_pages() {
    eq("Number.From(\"12.3%\")", "0.123");
    eq("Number.From(\"1.5e1%\")", "0.15");
    eq("Number.From(\"-7%\")", "-0.07");
    eq("Number.Log(2, 10)", "0.3010299956639812");
    eq("Number.Log(8, 2)", "3");
    eq("Duration.TotalHours(#duration(5, 4, 3, 2))", "124.05055555555555");
}

#[test]
fn an_error_record_always_shows_its_six_fields() {
    let shown = |e: &str| format!("Record.FieldNames((try {e})[Error])");
    let six =
        "{\"Reason\", \"Message\", \"Detail\", \"Message.Format\", \"Message.Parameters\", \"ErrorCode\"}";
    let raised = "error Error.Record(\"DivideByZero\", \"You attempted to divide by zero.\")";
    eq(&shown(raised), six);
    eq(&format!("(try {raised})[Error][Message.Format]"), "null");
    // an error stored in a cell and raised again keeps them
    eq(&shown(&format!("{{{raised}}}{{0}}")), six);
    // the others have three
    eq(&shown("error \"x\""), "{\"Reason\", \"Message\", \"Detail\"}");
}

#[test]
fn a_point_is_written_as_its_page_shows() {
    eq(
        "Geography.ToWellKnownText([Kind = \"POINT\", Longitude = -122.127222, Latitude = 47.641944])",
        "\"POINT(-122.127222 47.641944)\"",
    );
}

/// An empty text converts to null, not to an error (an empty cell of a CSV file typed as a number):
/// by the functions, by a column's type change row by row and by blocks, and while a file loads. A
/// blank space is still no number.
#[test]
fn an_empty_text_converts_to_null() {
    for f in [
        "Number.From",
        "Number.FromText",
        "Int64.From",
        "Currency.From",
        "Logical.From",
        "Logical.FromText",
        "Date.From",
        "Date.FromText",
        "DateTime.From",
        "DateTime.FromText",
        "DateTimeZone.From",
        "DateTimeZone.FromText",
        "Time.From",
        "Time.FromText",
        "Duration.From",
        "Duration.FromText",
    ] {
        eq(&format!("{f}(\"\")"), "null");
        fails(&format!("{f}(\" x\")"));
    }
    let dir = crate::tempdir::TempDir::new("empty-text");
    std::fs::write(dir.join("a.csv"), "v,w\n1,a\n,b\n3,c\n").unwrap();
    for by_rows in [false, true] {
        let opts = SourceOptions {
            file_roots: vec![dir.to_path_buf()],
            strict_errors: true,
            by_rows,
            ..SourceOptions::default()
        };
        for t in [
            "Int64.Type",
            "Currency.Type",
            "type number",
            "Percentage.Type",
            "Int32.Type",
        ] {
            let typed = format!(
                "Table.TransformColumnTypes(Table.PromoteHeaders(Csv.Document(File.Contents(\"a.csv\"))), {{{{\"v\", {t}}}}})"
            );
            // the file's own path, then the evaluator's steps
            for e in [typed.clone(), format!("Table.Skip({typed}, each false)")] {
                let blank =
                    with(&e, &opts).map(|v| v.iter().map(|c| *c == CellValue::Null).collect::<Vec<_>>());
                assert_eq!(blank, Ok(vec![false, true, false]), "{e} by_rows: {by_rows}");
            }
            eq_in(&opts, &format!("List.Sum({typed}[v])"), "4");
        }
    }
}

/// A column that some of the nested tables lack is null in their rows, and a list's items keep the type
/// the column's list type gives them.
#[test]
fn expanded_columns_may_be_missing_and_keep_their_items_type() {
    let t = "#table({\"t\"}, {{#table({\"a\"}, {{1}})}, {#table({\"a\", \"b\"}, {{2, 3}})}})";
    eq(
        &format!("Table.ToRows(Table.ExpandTableColumn({t}, \"t\", {{\"a\", \"b\"}}))"),
        "{{1, null}, {2, 3}}",
    );
    let join = "Table.NestedJoin(#table({\"k\"}, {{1}, {2}}), \"k\", #table({\"j\"}, {{1}}), \"j\", \"n\")";
    eq(
        &format!("Table.ToRows(Table.ExpandTableColumn({join}, \"n\", {{\"j\", \"b\"}}))"),
        "{{1, 1, null}, {2, null, null}}",
    );
    let days = "Table.AddColumn(#table({\"k\"}, {{1}}), \"d\", each {#date(2024, 1, 1), null}, type {date})";
    let t = load_m(
        &format!("Table.ExpandListColumn({days}, \"d\")"),
        &Limits::default(),
    )
    .unwrap();
    assert_eq!(t.date_kind(1), Some(crate::DateKind::Date));
}
