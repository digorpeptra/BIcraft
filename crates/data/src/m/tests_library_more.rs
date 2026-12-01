//! The library functions and arguments of G108: the clock tests (`Date.IsIn*`, `DateTime.IsIn*`),
//! `DateTimeZone.ToLocal` and the file-time readers against a fixed clock, the `Number.*`,
//! `Combiner.*`, `List.FindText`, `Duration.ToRecord`, `Uri.*` and `Guid.From` functions,
//! `Error.Record`'s parameters and error code, the splitter's csvStyle, comparers called directly
//! and in `List.Sort`, and the parameter types checked on every call. Cases are the examples of the
//! functions' Microsoft Learn pages where they have one, plus edge cases and hostile inputs.

use super::*;

/// The clock of these tests: 2024-05-15 (a Wednesday) 10:30:00 UTC, local time one hour ahead.
fn clock() -> SourceOptions {
    // 2024-05-15 is serial day 45 427 (days since 1899-12-30)
    SourceOptions {
        clock_utc_ms: Some(45_427 * 86_400_000 + (10 * 60 + 30) * 60_000),
        clock_local_offset_minutes: Some(60),
        ..SourceOptions::default()
    }
}

/// Evaluates `actual = expected` in M with `opts`.
fn eq_with(opts: &SourceOptions, actual: &str, expected: &str) {
    let e = format!("#table({{\"OK\"}}, {{{{({actual}) = ({expected})}}}})");
    let got = load_m_with(&e, opts)
        .map(|t| t.columns()[0].values.clone())
        .map_err(|e| e.to_string());
    assert_eq!(got, Ok(vec![CellValue::Bool(true)]), "{actual} = {expected}");
}

fn eq(actual: &str, expected: &str) {
    eq_with(&SourceOptions::default(), actual, expected);
}

/// `expr` raises an M error (`try` catches it).
fn fails(expr: &str) {
    eq(&format!("(try {expr})[HasError]"), "true");
}

/// The evaluation of `expr` stops with an error `try` does not catch, matching `want`.
fn stops(opts: &SourceOptions, expr: &str, want: fn(&Error) -> bool) {
    let e = format!("#table({{\"V\"}}, {{{{Value.Type(try {expr}) = null}}}})");
    match load_m_with(&e, opts) {
        Err(err) => assert!(want(&err), "{expr}: {err}"),
        Ok(t) => panic!("{expr}: evaluated to {:?}", t.columns()[0].values),
    }
}

#[test]
fn the_test_clock_is_the_one_intended() {
    let c = clock();
    eq_with(&c, "DateTime.LocalNow()", "#datetime(2024, 5, 15, 11, 30, 0)");
    eq_with(&c, "Date.DayOfWeek(DateTime.LocalNow(), Day.Sunday)", "3");
}

#[test]
fn date_tests_place_the_value_in_periods_of_the_clock() {
    let c = clock();
    let t = |e: &str| eq_with(&c, e, "true");
    let f = |e: &str| eq_with(&c, e, "false");
    // the examples of the reference pages
    t("Date.IsInCurrentWeek(DateTime.FixedLocalNow())");
    t("Date.IsInNextNDays(Date.AddDays(DateTime.FixedLocalNow(), 1), 2)");
    t("Date.IsInPreviousNMonths(Date.AddMonths(DateTime.FixedLocalNow(), -1), 2)");
    t("Date.IsInYearToDate(DateTime.FixedLocalNow())");
    // days
    t("Date.IsInCurrentDay(#date(2024, 5, 15))");
    f("Date.IsInCurrentDay(#date(2024, 5, 16))");
    t("Date.IsInNextDay(#datetime(2024, 5, 16, 23, 59, 59))");
    t("Date.IsInPreviousDay(#date(2024, 5, 14))");
    // the next and previous N never hold the current period
    f("Date.IsInNextNDays(#date(2024, 5, 15), 3)");
    t("Date.IsInNextNDays(#date(2024, 5, 17), 2)");
    f("Date.IsInNextNDays(#date(2024, 5, 18), 2)");
    f("Date.IsInPreviousNDays(#date(2024, 5, 15), 3)");
    t("Date.IsInPreviousNDays(#date(2024, 5, 12), 3)");
    f("Date.IsInPreviousNDays(#date(2024, 5, 11), 3)");
    f("Date.IsInNextNDays(#date(2024, 5, 16), 0)");
    // weeks start on the culture's first day (Sunday here): 12 to 18 May
    t("Date.IsInCurrentWeek(#date(2024, 5, 12))");
    f("Date.IsInCurrentWeek(#date(2024, 5, 11))");
    t("Date.IsInPreviousWeek(#date(2024, 5, 11))");
    t("Date.IsInNextWeek(#date(2024, 5, 19))");
    t("Date.IsInNextNWeeks(#date(2024, 6, 1), 2)");
    t("Date.IsInPreviousNWeeks(#date(2024, 4, 28), 2)");
    // months, quarters, years
    t("Date.IsInCurrentMonth(#date(2024, 5, 1))");
    t("Date.IsInNextMonth(#date(2024, 6, 30))");
    t("Date.IsInPreviousMonth(#date(2024, 4, 1))");
    t("Date.IsInPreviousNMonths(#date(2024, 3, 31), 2)");
    f("Date.IsInPreviousNMonths(#date(2024, 2, 29), 2)");
    t("Date.IsInNextNMonths(#date(2025, 1, 1), 8)");
    t("Date.IsInCurrentQuarter(#date(2024, 4, 1))");
    f("Date.IsInCurrentQuarter(#date(2024, 3, 31))");
    t("Date.IsInPreviousQuarter(#date(2024, 3, 31))");
    t("Date.IsInNextQuarter(#date(2024, 9, 30))");
    t("Date.IsInNextNQuarters(#date(2025, 3, 1), 3)");
    t("Date.IsInPreviousNQuarters(#date(2023, 12, 1), 2)");
    t("Date.IsInCurrentYear(#date(2024, 12, 31))");
    t("Date.IsInNextYear(#date(2025, 1, 1))");
    t("Date.IsInPreviousYear(#date(2023, 1, 1))");
    t("Date.IsInNextNYears(#date(2026, 1, 1), 2)");
    f("Date.IsInPreviousNYears(#date(2021, 12, 31), 2)");
    // year to date: this year, on or before today
    t("Date.IsInYearToDate(#date(2024, 1, 1))");
    f("Date.IsInYearToDate(#date(2024, 5, 16))");
    f("Date.IsInYearToDate(#date(2023, 5, 1))");
    // a datetimezone is moved to local time first: 23:30 at UTC-2 is 02:30 the next local day
    t("Date.IsInNextDay(#datetimezone(2024, 5, 15, 23, 30, 0, -2, 0))");
    eq_with(&c, "Date.IsInCurrentMonth(null)", "null");
    eq_with(&c, "(try Date.IsInCurrentDay(\"2024-05-15\"))[HasError]", "true");
    eq_with(
        &c,
        "(try Date.IsInNextNDays(#date(2024, 5, 16), 1.5))[HasError]",
        "true",
    );
    eq_with(&c, "Date.IsInNextNYears(#date(2025, 1, 1), 1e300)", "true");
}

#[test]
fn datetime_tests_use_hours_minutes_and_seconds() {
    let c = clock();
    let t = |e: &str| eq_with(&c, e, "true");
    let f = |e: &str| eq_with(&c, e, "false");
    // the example of the reference page
    t("DateTime.IsInNextNHours(DateTime.FixedLocalNow() + #duration(0, 2, 0, 0), 2)");
    t("DateTime.IsInCurrentHour(#datetime(2024, 5, 15, 11, 0, 0))");
    f("DateTime.IsInCurrentHour(#datetime(2024, 5, 15, 10, 59, 59))");
    t("DateTime.IsInPreviousHour(#datetime(2024, 5, 15, 10, 59, 59))");
    t("DateTime.IsInNextHour(#datetime(2024, 5, 15, 12, 59, 59))");
    t("DateTime.IsInCurrentMinute(#datetime(2024, 5, 15, 11, 30, 59))");
    t("DateTime.IsInNextMinute(#datetime(2024, 5, 15, 11, 31, 0))");
    t("DateTime.IsInPreviousMinute(#datetime(2024, 5, 15, 11, 29, 0))");
    t("DateTime.IsInPreviousNMinutes(#datetime(2024, 5, 15, 11, 29, 0), 1)");
    f("DateTime.IsInPreviousNMinutes(#datetime(2024, 5, 15, 11, 30, 10), 1)");
    t("DateTime.IsInNextNMinutes(#datetime(2024, 5, 15, 11, 40, 0), 10)");
    t("DateTime.IsInCurrentSecond(DateTime.LocalNow())");
    t("DateTime.IsInNextSecond(DateTime.LocalNow() + #duration(0, 0, 0, 1))");
    t("DateTime.IsInPreviousSecond(DateTime.LocalNow() - #duration(0, 0, 0, 1))");
    t("DateTime.IsInNextNSeconds(DateTime.LocalNow() + #duration(0, 0, 0, 5), 5)");
    f("DateTime.IsInPreviousNSeconds(DateTime.LocalNow() - #duration(0, 0, 0, 6), 5)");
    t("DateTime.IsInPreviousNHours(#datetime(2024, 5, 15, 0, 0, 0), 11)");
    f("DateTime.IsInNextNHours(#datetime(2024, 5, 15, 11, 45, 0), 3)");
    // a date is the start of its day
    t("DateTime.IsInPreviousNHours(#date(2024, 5, 15), 12)");
}

#[test]
fn clock_functions_need_the_callers_clock() {
    let unsupported = |e: &Error| matches!(e, Error::UnsupportedSource(_));
    let none = SourceOptions::default();
    for e in [
        "Date.IsInCurrentWeek(#date(2024, 5, 15))",
        "DateTime.IsInNextNHours(#datetime(2024, 5, 15, 0, 0, 0), 2)",
        "DateTimeZone.ToLocal(#datetimezone(2010, 12, 31, 11, 56, 2, 7, 30))",
        "DateTime.FromFileTime(129876402529842245)",
    ] {
        stops(&none, e, unsupported);
    }
}

#[test]
fn local_time_conversions_use_the_clocks_offset() {
    let c = clock();
    // 11:56:02 at UTC+7:30 is 04:26:02 UTC, 05:26:02 at the local UTC+1
    eq_with(
        &c,
        "DateTimeZone.ToLocal(#datetimezone(2010, 12, 31, 11, 56, 2, 7, 30))",
        "#datetimezone(2010, 12, 31, 5, 26, 2, 1, 0)",
    );
    eq_with(&c, "DateTimeZone.ToLocal(null)", "null");
    eq_with(
        &c,
        "(try DateTimeZone.ToLocal(#datetime(2010, 1, 1, 0, 0, 0)))[HasError]",
        "true",
    );
    // the reference's file time is 2012-07-24 21:50:52.984 UTC (to the millisecond)
    eq_with(
        &c,
        "DateTime.FromFileTime(129876402529842245)",
        "#datetime(2012, 7, 24, 22, 50, 52.984)",
    );
    eq_with(
        &c,
        "DateTimeZone.FromFileTime(129876402529842245)",
        "#datetimezone(2012, 7, 24, 22, 50, 52.984, 1, 0)",
    );
    eq_with(&c, "DateTime.FromFileTime(null)", "null");
    eq_with(&c, "(try DateTime.FromFileTime(-1))[HasError]", "true");
    eq_with(&c, "(try DateTime.FromFileTime(1e300))[HasError]", "true");
}

#[test]
fn number_functions() {
    // the examples of the reference pages
    eq("Number.Combinations(5, 3)", "10");
    eq("Number.Permutations(5, 3)", "60");
    eq("Number.Combinations(5, 0)", "1");
    eq("Number.Combinations(3, 5)", "0");
    eq("Number.Permutations(3, 5)", "0");
    eq("Number.Combinations(52, 5)", "2598960");
    eq("Number.Combinations(null, 2)", "null");
    fails("Number.Combinations(-1, 2)");
    fails("Number.Permutations(2.5, 1)");
    // huge counts stop at infinity instead of looping
    eq("Number.Combinations(1e300, 1e300)", "1");
    eq("Number.Permutations(1e300, 1e300)", "Number.PositiveInfinity");
    eq("Number.Combinations(2e300, 1e300)", "Number.PositiveInfinity");
    // the angle of (x, y): y comes first
    eq("Number.Round(Number.Atan2(1, 1) - Number.PI / 4, 12)", "0");
    eq("Number.Round(Number.Atan2(1, -1) - 3 * Number.PI / 4, 12)", "0");
    eq("Number.Atan2(null, 1)", "null");
    eq("Number.Sinh(0)", "0");
    eq("Number.Cosh(0)", "1");
    eq("Number.Round(Number.Sinh(1), 6)", "1.175201");
    eq("Number.Round(Number.Cosh(1), 6)", "1.543081");
    eq("Number.Round(Number.Tanh(1), 6)", "0.761594");
    eq("Number.Tanh(null)", "null");
}

#[test]
fn positional_and_sequence_combiners() {
    // the examples of the reference pages
    eq(
        "Combiner.CombineTextByLengths({1, 2, 3})({\"aaa\", \"bbb\", \"ccc\"})",
        "\"abbccc\"",
    );
    eq(
        "Combiner.CombineTextByLengths({1, 2, 3}, \"*********\")({\"aaa\", \"bbb\", \"ccc\"})",
        "\"abbccc***\"",
    );
    eq(
        "Combiner.CombineTextByRanges({{0, 1}, {3, 2}, {6, null}})({\"abc\", \"def\", \"ghijkl\"})",
        "\"a  de ghijkl\"",
    );
    eq(
        "Combiner.CombineTextByPositions({0, 5, 10})({\"abc\", \"def\", \"ghi\"})",
        "\"abc  def  ghi\"",
    );
    eq(
        "Combiner.CombineTextByEachDelimiter({\"=\", \"+\"})({\"a\", \"b\", \"c\"})",
        "\"a=b+c\"",
    );
    // a text is cut where the next position starts; null items are empty
    eq(
        "Combiner.CombineTextByPositions({0, 2})({\"abcd\", \"xy\"})",
        "\"abxy\"",
    );
    eq(
        "Combiner.CombineTextByPositions({0, 3}, \"-----\")({null, \"x\"})",
        "\"---x-\"",
    );
    fails("Combiner.CombineTextByEachDelimiter({\"=\"})({\"a\", \"b\", \"c\"})");
    fails("Combiner.CombineTextByRanges({{0}})({\"a\"})");
    fails("Combiner.CombineTextByLengths({-1})({\"a\"})");
    fails("Combiner.CombineTextByLengths({1})({1})");
    // the quote style of the delimiter combiners (the reference's CombineColumns example)
    eq(
        "Table.CombineColumns(#table(type table [Column1 = text, Column2 = text], {{\"a\", \"b\"}, {\"c\", \"d,e,f\"}}), {\"Column1\", \"Column2\"}, Combiner.CombineTextByDelimiter(\",\", QuoteStyle.Csv), \"Merged\")[Merged]",
        "{\"a,b\", \"c,\"\"d,e,f\"\"\"}",
    );
    eq(
        "Combiner.CombineTextByDelimiter(\",\")({\"c\", \"d,e\"})",
        "\"c,d,e\"",
    );
    eq(
        "Combiner.CombineTextByEachDelimiter({\";\"}, QuoteStyle.Csv)({\"a;b\", \"c\"})",
        "\"\"\"a;b\"\";c\"",
    );
    fails("Combiner.CombineTextByDelimiter(\",\", 5)");
    // a far offset is stopped by the text cap, not allocated
    stops(
        &SourceOptions::default(),
        "Combiner.CombineTextByRanges({{1e15, null}})({\"a\"})",
        |e| matches!(e, Error::LimitExceeded(_)),
    );
}

#[test]
fn comparers_compare_when_called_and_sort_lists() {
    eq("Comparer.Ordinal(\"a\", \"B\")", "1");
    eq("Comparer.OrdinalIgnoreCase(\"a\", \"B\")", "-1");
    eq("Comparer.Ordinal(\"a\", \"a\")", "0");
    eq("Comparer.Ordinal(1, 2)", "-1");
    // a culture's order is not implemented: it stops rather than giving the ordinal answer
    stops(
        &SourceOptions::default(),
        "Comparer.FromCulture(\"en-US\")(\"a\", \"B\")",
        |e| matches!(e, Error::UnsupportedSource(_)),
    );
    let cmp = "(x, y) => if x < y then -1 else if x > y then 1 else 0";
    eq(&format!("List.Sort({{3, 1, 2}}, {cmp})"), "{1, 2, 3}");
    eq(
        &format!("List.Sort({{3, 1, 2}}, {{{cmp}, Order.Descending}})"),
        "{3, 2, 1}",
    );
    eq(
        "List.Sort({\"b\", \"A\", \"c\"}, Comparer.OrdinalIgnoreCase)",
        "{\"A\", \"b\", \"c\"}",
    );
    // stable: equal items keep their order
    eq(
        "List.Sort({\"b\", \"B\", \"a\"}, Comparer.OrdinalIgnoreCase)",
        "{\"a\", \"b\", \"B\"}",
    );
    // an inconsistent comparer still gives every item back, without a panic
    eq("List.Count(List.Sort({3, 1, 2, 5, 4}, (x, y) => 1))", "5");
    eq(
        "List.Count(List.Sort(List.Numbers(1, 200), (x, y) => if Number.Mod(x * y, 3) = 0 then -1 else 1))",
        "200",
    );
    fails("List.Sort({2, 1}, (x, y) => \"a\")");
    fails("List.Sort({2, 1}, (x, y) => error \"no\")");
}

#[test]
fn list_duration_uri_and_guid_functions() {
    // the examples of the reference pages
    eq("List.FindText({\"a\", \"b\", \"ab\"}, \"a\")", "{\"a\", \"ab\"}");
    eq(
        "List.FindText({1, \"a1\", null, \"A1\"}, \"1\")",
        "{\"a1\", \"A1\"}",
    );
    eq("List.FindText({\"A\"}, \"a\")", "{}");
    eq(
        "Duration.ToRecord(#duration(2, 5, 55, 20))",
        "[Days = 2, Hours = 5, Minutes = 55, Seconds = 20]",
    );
    eq(
        "Duration.ToRecord(#duration(0, 0, 0, -90.5))",
        "[Days = 0, Hours = 0, Minutes = -1, Seconds = -30.5]",
    );
    fails("Duration.ToRecord(null)");
    eq("Uri.EscapeDataString(\"+money$\")", "\"%2Bmoney%24\"");
    eq("Uri.EscapeDataString(\"a-b_c.d~e f\")", "\"a-b_c.d~e%20f\"");
    eq("Uri.EscapeDataString(\"é\")", "\"%C3%A9\"");
    eq(
        "Uri.BuildQueryString([a = \"1\", b = \"+$\"])",
        "\"a=1&b=%2B%24\"",
    );
    eq("Uri.BuildQueryString([a = {\"1\", \"2\"}])", "\"a=1&a=2\"");
    eq("Uri.BuildQueryString([])", "\"\"");
    fails("Uri.BuildQueryString([a = 1])");
    let g = "\"05fe1dad-c8c2-4f3b-a4c2-d194116b4967\"";
    eq("Guid.From(\"05FE1DADC8C24F3BA4C2D194116B4967\")", g);
    eq("Guid.From(\"05FE1DAD-C8C2-4F3B-A4C2-D194116B4967\")", g);
    eq("Guid.From(\"{05FE1DAD-C8C2-4F3B-A4C2-D194116B4967}\")", g);
    eq("Guid.From(\"(05FE1DAD-C8C2-4F3B-A4C2-D194116B4967)\")", g);
    eq("Guid.From(null)", "null");
    fails("Guid.From(\"05FE1DADC8C24F3BA4C2D194116B496\")");
    fails("Guid.From(\"{05FE1DAD-C8C2-4F3B-A4C2-D194116B4967)\")");
    fails("Guid.From(\"05FE1DAD-C8C24-F3B-A4C2-D194116B4967\")");
    fails("Guid.From(\"G5FE1DADC8C24F3BA4C2D194116B4967\")");
}

#[test]
fn error_records_carry_parameters_and_an_error_code() {
    let e = "(try error Error.Record(\"CustomerNotFound\", \"Customer ID 12345 wasn't found.\", \"Customer doesn't exist.\", {\"Invalid ID = 12345\"}, \"ERR404\"))[Error]";
    eq(&format!("{e}[Reason]"), "\"CustomerNotFound\"");
    eq(&format!("{e}[Detail]"), "\"Customer doesn't exist.\"");
    eq(
        &format!("{e}[Message.Format]"),
        "\"Customer ID 12345 wasn't found.\"",
    );
    eq(&format!("{e}[Message.Parameters]"), "{\"Invalid ID = 12345\"}");
    eq(&format!("{e}[ErrorCode]"), "\"ERR404\"");
    eq(
        "Error.Record(\"R\", null, null, null, \"E1\")[ErrorCode]",
        "\"E1\"",
    );
    fails("Error.Record(\"R\", null, null, \"not a list\")");
    fails("Error.Record(\"R\", null, null, null, 7)");
}

#[test]
fn the_csv_style_says_where_a_quote_opens() {
    // the example of the reference page
    eq(
        "Splitter.SplitTextByDelimiter(\",\", QuoteStyle.Csv)(\"a,\"\"b,c\"\",d\")",
        "{\"a\", \"b,c\", \"d\"}",
    );
    // by default a quote inside a field is a plain character
    eq(
        "Splitter.SplitTextByDelimiter(\",\", QuoteStyle.Csv)(\"a\"\"b,c\"\"d,e\")",
        "{\"a\"\"b\", \"c\"\"d\", \"e\"}",
    );
    eq(
        "Splitter.SplitTextByDelimiter(\",\", QuoteStyle.Csv, CsvStyle.QuoteAfterDelimiter)(\"a\"\"b,c\"\"d,e\")",
        "{\"a\"\"b\", \"c\"\"d\", \"e\"}",
    );
    // QuoteAlways: it opens a quoted part anywhere
    eq(
        "Splitter.SplitTextByDelimiter(\",\", QuoteStyle.Csv, CsvStyle.QuoteAlways)(\"a\"\"b,c\"\"d,e\")",
        "{\"ab,cd\", \"e\"}",
    );
    // without quote handling the csv style changes nothing
    eq(
        "Splitter.SplitTextByDelimiter(\",\", QuoteStyle.None, CsvStyle.QuoteAlways)(\"a\"\"b,c\")",
        "{\"a\"\"b\", \"c\"}",
    );
    fails("Splitter.SplitTextByDelimiter(\",\", QuoteStyle.Csv, 7)");
}

#[test]
fn arguments_are_checked_against_the_parameter_types() {
    // library functions: the types of the catalogue (those Desktop's engine reports)
    fails("Text.Upper(1)");
    eq(
        "(try Text.Upper(1))[Error][Message]",
        "\"We cannot convert the value 1 to type Text.\"",
    );
    eq("Text.Upper(null)", "null");
    fails("Text.PadStart(\"a\", null)");
    fails("List.Count(\"abc\")");
    fails("Date.AddDays(#date(2024, 1, 1), \"1\")");
    eq_with(
        &clock(),
        "(try Date.IsInCurrentDay(\"x\"))[Error][Message]",
        "\"We cannot convert the value \"\"x\"\" to type DateTime.\"",
    );
    // an optional parameter left out passes
    eq("List.LastN({1, 2})", "{2}");
    // a stored error is raised by the function that reads it, not reported as a wrong type
    eq(
        "(try Text.Upper({error \"inner\"}{0}))[Error][Message]",
        "\"inner\"",
    );
    // functions written in M: the declared parameter types
    fails("((x as number) => x)(\"a\")");
    eq(
        "(try ((x as number) => x)(\"a\"))[Error][Message]",
        "\"We cannot convert the value \"\"a\"\" to type Number.\"",
    );
    fails("((x as number) => x)(null)");
    eq("((x as nullable number) => x)(null)", "null");
    eq("((optional x as number) => x)()", "null");
    eq("((x as any) => x)(\"a\")", "\"a\"");
    eq("((x as anynonnull) => x)(1)", "1");
    fails("((x as anynonnull) => x)(null)");
    eq("((x, y as text) => y)(1, \"b\")", "\"b\"");
    fails("((x, y as text) => y)(1, 2)");
    eq("List.Transform({1, 2}, (n as number) => n * 2)", "{2, 4}");
    eq(
        "(try List.Transform({\"a\"}, (n as number) => n){0})[HasError]",
        "true",
    );
}
