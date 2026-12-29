//! Optional arguments and accepted forms of the text, splitter, date, number and value functions.
//! Cases are the rules the functions' public reference pages state, on our own values; none was
//! compared with Desktop.

use super::*;

fn with(e: &str, opts: &SourceOptions) -> Result<Vec<CellValue>, String> {
    load_m_with(e, opts)
        .map(|t| t.columns()[0].values.clone())
        .map_err(|e| e.to_string())
}

fn eq(actual: &str, expected: &str) {
    let e = format!("#table({{\"OK\"}}, {{{{({actual}) = ({expected})}}}})");
    let got = with(&e, &SourceOptions::default());
    assert_eq!(got, Ok(vec![CellValue::Bool(true)]), "{actual} = {expected}");
}

/// The caller's clock, an hour ahead of UTC.
fn clock() -> SourceOptions {
    SourceOptions {
        clock_utc_ms: Some(3_976_000_000_000),
        clock_local_offset_minutes: Some(60),
        ..SourceOptions::default()
    }
}

/// `actual` equals `expected` in an evaluation that has [`clock`].
fn eq_now(actual: &str, expected: &str) {
    let e = format!("#table({{\"OK\"}}, {{{{({actual}) = ({expected})}}}})");
    assert_eq!(
        with(&e, &clock()),
        Ok(vec![CellValue::Bool(true)]),
        "{actual} = {expected}"
    );
}

/// `expr` raises an M error (`try` catches it).
fn fails(expr: &str) {
    eq(&format!("(try {expr})[HasError]"), "true");
}

#[test]
fn splitters_can_count_from_the_end() {
    eq(
        "Splitter.SplitTextByLengths({3, 2}, true)(\"abcdefg\")",
        "{\"cd\", \"efg\"}",
    );
    eq(
        "Splitter.SplitTextByPositions({0, 2, 3}, true)(\"abcdefg\")",
        "{\"abcd\", \"e\", \"fg\"}",
    );
    // read from the end, a quote left open runs to the start of the text
    eq(
        "Splitter.SplitTextByAnyDelimiter({\",\", \"=>\"}, QuoteStyle.Csv, true)(\"a,\"\"b=>c,d\")",
        "{\"a,b\", \"c\", \"d\"}",
    );
    // the same splitters over a column
    eq(
        "Table.SplitColumn(#table({\"a\"}, {{\"abcde\"}}), \"a\", Splitter.SplitTextByLengths({1, 2}, true), {\"x\", \"y\"})",
        "#table({\"x\", \"y\"}, {{\"cd\", \"e\"}})",
    );
}

#[test]
fn a_delimiter_can_be_counted_from_the_end() {
    eq(
        "Text.AfterDelimiter(\"1-2-3\", \"-\", {1, RelativePosition.FromEnd})",
        "\"2-3\"",
    );
    eq(
        "Text.BeforeDelimiter(\"1-2-3\", \"-\", {0, RelativePosition.FromEnd})",
        "\"1-2\"",
    );
    eq(
        "Text.BetweenDelimiters(\"(a) (b)\", \"(\", \")\", {0, RelativePosition.FromStart}, {0, RelativePosition.FromEnd})",
        "\"a) (b\"",
    );
}

#[test]
fn a_text_is_encoded_in_its_code_page_with_its_mark() {
    eq(
        "Text.ToBinary(\"é€\", TextEncoding.Windows)",
        "#binary({233, 128})",
    );
    // a character the page lacks is a question mark
    eq("Text.ToBinary(\"é€\", TextEncoding.Ascii)", "#binary({63, 63})");
    eq("Text.ToBinary(\"é€\", 28591)", "#binary({233, 63})");
    eq(
        "Text.FromBinary(Text.ToBinary(\"Привет\", 1251), 1251)",
        "\"Привет\"",
    );
    eq(
        "Text.ToBinary(\"a\", TextEncoding.Utf8, true)",
        "#binary({239, 187, 191, 97})",
    );
    eq(
        "Text.ToBinary(\"a\", TextEncoding.Utf16, true)",
        "#binary({255, 254, 97, 0})",
    );
    eq(
        "Text.ToBinary(\"a\", TextEncoding.BigEndianUnicode, true)",
        "#binary({254, 255, 0, 97})",
    );
    eq(
        "Text.ToBinary(\"a\", TextEncoding.Windows, true)",
        "#binary({97})",
    );
    eq("Text.ToBinary(null, TextEncoding.Windows)", "null");
    eq("Text.From(#binary({1, 2}))", "\"AQI=\"");
}

#[test]
fn case_follows_the_culture() {
    eq("Text.Upper(\"ıi\", \"tr-TR\")", "\"Iİ\"");
    eq("Text.Lower(\"Iİ\", \"tr-TR\")", "\"ıi\"");
    eq("Text.Upper(\"i\", \"fr-FR\")", "\"I\"");
}

/// The letters `i` and `İ` are one to a Turkish comparer that ignores case, `i` and `I` to an English one (G108).
#[test]
fn a_text_is_looked_for_by_the_culture_of_the_comparer() {
    let by = |culture: &str| format!("Comparer.FromCulture(\"{culture}\", true)");
    for (culture, found) in [("tr-TR", "true"), ("az", "true"), ("en-US", "false")] {
        let by = by(culture);
        eq(
            &format!("Text.Contains(\"EV İSTANBUL\", \"istanbul\", {by})"),
            found,
        );
        eq(&format!("Text.StartsWith(\"İSTANBUL\", \"ist\", {by})"), found);
        eq(&format!("Text.EndsWith(\"EVİ\", \"vi\", {by})"), found);
    }
    let tr = by("tr-TR");
    eq(
        &format!("Text.PositionOf(\"EV İSTANBUL\", \"istanbul\", Occurrence.First, {tr})"),
        "3",
    );
    eq(&format!("Text.Contains(\"ISPARTA\", \"isparta\", {tr})"), "false");
    eq(&format!("Text.Contains(\"ISPARTA\", \"ısparta\", {tr})"), "true");
}

/// A sum of long durations keeps its last ticks, as adding them one by one does (G460).
#[test]
fn a_sum_of_durations_is_exact() {
    let (a, b) = (
        "#duration(20000, 0, 0, 0.0000001)",
        "#duration(20000, 0, 0, 0.0000002)",
    );
    eq(&format!("List.Sum({{{a}, null, {b}}}) = {a} + {b}"), "true");
    eq(&format!("List.Sum({{{a}, {b}, -{b}}}) = {a}"), "true");
}

#[test]
fn a_culture_comparer_orders_two_values() {
    // the lower case first, where the ordinal order has the upper case first
    eq("Comparer.FromCulture(\"en-US\")(\"a\", \"A\")", "-1");
    eq("Comparer.Ordinal(\"a\", \"A\")", "1");
    eq("Comparer.FromCulture(\"en-US\", true)(\"a\", \"A\")", "0");
    eq("Comparer.FromCulture(\"en-US\")(\"b\", \"A\")", "1");
    eq("Comparer.FromCulture(\"fr-FR\")(\"école\", \"zoo\")", "-1");
    eq("Comparer.FromCulture(\"en-US\")(2, 10)", "-1");
    eq(
        "Comparer.Equals(Comparer.FromCulture(\"en-US\"), \"1\", \"A\")",
        "false",
    );
    // Swedish has ö after z
    eq("Comparer.FromCulture(\"sv-SE\")(\"ö\", \"z\")", "1");
    eq("Comparer.FromCulture(\"de-DE\")(\"ö\", \"z\")", "-1");
    eq(
        "List.Sort({\"b\", \"A\", \"a\"}, Comparer.FromCulture(\"en-US\"))",
        "{\"a\", \"A\", \"b\"}",
    );
}

#[test]
fn lines_keep_their_breaks_and_their_quoted_breaks() {
    let t = "\"a#(cr,lf)\"\"b#(lf)c\"\"#(lf)d\"";
    eq(
        &format!("Lines.FromText({t})"),
        "{\"a\", \"\"\"b\", \"c\"\"\", \"d\"}",
    );
    eq(
        &format!("Lines.FromText({t}, QuoteStyle.Csv)"),
        "{\"a\", \"\"\"b#(lf)c\"\"\", \"d\"}",
    );
    eq(
        &format!("Lines.FromText({t}, null, true)"),
        "{\"a#(cr,lf)\", \"\"\"b#(lf)\", \"c\"\"#(lf)\", \"d\"}",
    );
    eq(
        &format!("Lines.FromText({t}, [QuoteStyle = QuoteStyle.Csv, IncludeLineSeparators = true])"),
        "{\"a#(cr,lf)\", \"\"\"b#(lf)c\"\"#(lf)\", \"d\"}",
    );
    // a quote that follows neither the delimiter nor the start of a line
    let mid = "\"x\"\"#(lf)y;\"\"#(lf)z\"\"\"";
    let after = "CsvStyle = CsvStyle.QuoteAfterDelimiter, Delimiter = \";\"";
    eq(
        &format!("Lines.FromText({mid}, [{after}])"),
        "{\"x\"\"\", \"y;\"\"#(lf)z\"\"\"}",
    );
    eq(
        &format!("Lines.FromText({mid}, [CsvStyle = CsvStyle.QuoteAlways])"),
        "{\"x\"\"#(lf)y;\"\"\", \"z\"\"\"}",
    );
    eq(
        "Lines.FromBinary(#binary({233, 10, 97}), [Encoding = 1252, IncludeLineSeparators = true])",
        "{\"é#(lf)\", \"a\"}",
    );
    fails("Lines.FromText(\"a\", [Delimiter = \"ab\"])");
    fails("Lines.FromText(\"a\", [Delimiter = \",\"], true)");
}

#[test]
fn times_dates_and_offsets_are_read_from_more_texts() {
    eq("Time.FromText(\"0930\")", "#time(9, 30, 0)");
    eq("Time.FromText(\"9\")", "#time(9, 0, 0)");
    eq("Time.FromText(\"9 PM\")", "#time(21, 0, 0)");
    fails("Time.FromText(\"930\")");
    fails("Time.FromText(\"2960\")");
    // the standard formats, a letter each
    eq(
        "Date.FromText(\"05/03/2024\", [Format = \"d\", Culture = \"fr-FR\"])",
        "#date(2024, 3, 5)",
    );
    eq(
        "DateTime.FromText(\"2024-03-05T14:03:02\", [Format = \"s\"])",
        "#datetime(2024, 3, 5, 14, 3, 2)",
    );
    eq(
        "DateTimeZone.ZoneHours(DateTimeZone.FromText(\"2024-03-05T14:03:02.0000000+02:00\", [Format = \"o\"]))",
        "2",
    );
    eq(
        "DateTime.From(#time(6, 45, 12))",
        "#datetime(1899, 12, 30, 6, 45, 12)",
    );
    eq(
        "DateTime.FromText(\"5 Mai 2024 14:33\", \"de-DE\")",
        "#datetime(2024, 5, 5, 14, 33, 0)",
    );
    let dtz = "#datetimezone(2024, 5, 5, 14, 33, 0, -3, -30)";
    eq(
        &format!(
            "DateTimeZone.FromText(\"05/05/2024 14:33 -03:30\", [Format = \"dd/MM/yyyy HH:mm zzz\"]) = {dtz}"
        ),
        "true",
    );
    eq(
        "DateTimeZone.ZoneHours(DateTimeZone.FromText(\"20240505+02\", [Format = \"yyyyMMddzz\"]))",
        "2",
    );
    eq(
        "DateTimeZone.ZoneHours(DateTimeZone.FromText(\"2024-05-05Z\", [Format = \"yyyy-MM-ddK\"]))",
        "0",
    );
    fails("DateTimeZone.FromText(\"20240505+99\", [Format = \"yyyyMMddzz\"])");
    fails("DateTimeZone.FromText(\"20240505 02\", [Format = \"yyyyMMddzz\"])");
}

#[test]
fn a_datetimezone_without_an_offset_has_the_callers() {
    for (v, h) in [
        ("#date(2024, 5, 5)", 0),
        ("#datetime(2024, 5, 5, 14, 0, 0)", 14),
        ("\"2024-05-05T14:00:00\"", 14),
        ("45417.5", 12),
    ] {
        eq_now(
            &format!("DateTimeZone.From({v})"),
            &format!("#datetimezone(2024, 5, 5, {h}, 0, 0, 1, 0)"),
        );
        // without the caller's offset, it is not guessed
        let e = format!("#table({{\"A\"}}, {{{{DateTimeZone.From({v})}}}})");
        assert!(
            with(&e, &SourceOptions::default()).is_err_and(|m| m.contains("datetimezone")),
            "{v}"
        );
    }
    eq_now(
        "DateTimeZone.From(#time(2, 0, 0))",
        "#datetimezone(1899, 12, 30, 2, 0, 0, 1, 0)",
    );
    eq_now(
        "DateTimeZone.ZoneHours(DateTimeZone.FromText(\"05/05/2024\", [Format = \"dd/MM/yyyy\"]))",
        "1",
    );
}

#[test]
fn a_value_is_read_from_a_percentage_and_a_duration() {
    eq("Value.FromText(\"25%\")", "0.25");
    eq("Value.FromText(\"1.02:03:04\")", "#duration(1, 2, 3, 4)");
    eq(
        "Value.FromText(\"3 Mai 2024 14:33:20\", \"de-DE\")",
        "#datetime(2024, 5, 3, 14, 33, 20)",
    );
    eq("Value.FromText(\"a:b\")", "\"a:b\"");
    eq("Record.FieldOrDefault(null, \"a\", 1)", "1");
    fails("Duration.ToText(#duration(0, 0, 0, 1), \"x\")");
}

#[test]
fn a_remainder_can_be_worked_out_in_decimals() {
    eq("Number.Mod(5.3, 0.1, Precision.Decimal)", "0");
    eq("Text.From(Number.Mod(5.35, 0.1, Precision.Decimal))", "\"0.05\"");
    eq("Number.Mod(5.3, 0.1) = 0", "false");
    eq("Number.Mod(-7.5, 2, Precision.Decimal)", "-1.5");
    eq("Number.Mod(0.5, 7, Precision.Decimal)", "0.5");
    eq(
        "Number.Mod(1e28, 0.0000000000000000000000000003, Precision.Decimal) < 1",
        "true",
    );
    eq("Number.IntegerDivide(0.6, 0.2, Precision.Decimal)", "3");
    eq("Number.IntegerDivide(0.6, 0.2)", "2");
    eq("Number.IntegerDivide(-7, 2, Precision.Decimal)", "-3");
    fails("Number.IntegerDivide(1e28, 0.0000000000000000000000000003, Precision.Decimal)");
    fails("Number.Mod(1, 0, Precision.Decimal)");
    fails("Number.Mod(1e300, 7, Precision.Decimal)");
}

#[test]
fn random_values_need_a_clock_and_differ() {
    for f in ["Number.Random()", "Number.RandomBetween(1, 2)", "Text.NewGuid()"] {
        let e = format!("#table({{\"A\"}}, {{{{{f}}}}})");
        assert!(
            with(&e, &SourceOptions::default()).is_err_and(|m| m.contains("clock")),
            "{f}"
        );
        eq_now(&format!("{f} = {f}"), "false");
    }
    eq_now(
        "List.MatchesAll(List.Transform({1..200}, each Number.RandomBetween(5, 7)), each _ >= 5 and _ < 7)",
        "true",
    );
    eq_now(
        "List.MatchesAll(List.Transform({1..200}, each Number.Random()), each _ >= 0 and _ < 1)",
        "true",
    );
    // each row of an added column has its own
    eq_now(
        "List.IsDistinct(Table.AddColumn(Table.FromList({1..200}, Splitter.SplitByNothing(), {\"a\"}), \"g\", each Text.NewGuid())[g])",
        "true",
    );
    // the form of a version 4 identifier, which `Guid.From` reads
    eq_now(
        "let g = Text.NewGuid() in Guid.From(g) = g and Text.At(g, 14) = \"4\" and List.Contains({\"8\", \"9\", \"a\", \"b\"}, Text.At(g, 19))",
        "true",
    );
}

#[test]
fn a_record_format_echoes_the_values_that_are_not_formats() {
    let f = "BinaryFormat.Record([k = \"x\", a = BinaryFormat.Byte, n = null, b = BinaryFormat.Byte, g = 5])";
    eq(
        &format!("{f}(#binary({{7, 8}}))"),
        "[k = \"x\", a = 7, n = null, b = 8, g = 5]",
    );
    // the value read first is known to the format chosen from it
    eq(
        "BinaryFormat.Choice(BinaryFormat.Byte, (n) => BinaryFormat.Record([n = n, l = BinaryFormat.List(BinaryFormat.Byte, n)]))(#binary({2, 3, 4, 5}))",
        "[n = 2, l = {3, 4}]",
    );
    fails("BinaryFormat.Record([a = error \"x\"])");
}

#[test]
fn a_choice_can_combine_its_two_values() {
    let choice = |combine: &str| {
        format!(
            "BinaryFormat.Choice(BinaryFormat.Byte, (n) => BinaryFormat.Byte, type any, {combine})(#binary({{2, 9}}))"
        )
    };
    eq(&choice("(x, y) => {x, y}"), "{2, 9}");
    eq(&choice("null"), "9");
    fails(&choice("1"));
    fails(&choice("(x) => x"));
}

#[test]
fn no_compression_is_the_value_itself() {
    eq(
        "Binary.Compress(#binary({1, 2}), Compression.None)",
        "#binary({1, 2})",
    );
    eq(
        "Binary.Decompress(#binary({1, 2}), Compression.None)",
        "#binary({1, 2})",
    );
}

#[test]
fn a_host_without_a_scheme_is_a_web_address() {
    eq(
        "Uri.Parts(\"shop.example/a?q=1\")[[Scheme], [Host], [Port], [Path], [Query]]",
        "[Scheme = \"http\", Host = \"shop.example\", Port = 80, Path = \"/a\", Query = [q = \"1\"]]",
    );
    fails("Uri.Parts(\"/a/b\")");
    fails("Uri.Parts(\"\")");
}
