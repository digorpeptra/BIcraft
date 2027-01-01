//! The forms of `Csv.Document`, of the text comparers, of `Text.Proper` and of a change to
//! `datetimezone` that were refused or not read (G108). Cases are the rules the public reference
//! pages state, on our own values; none was compared with Desktop.

use super::*;
use crate::tempdir::TempDir;

fn with(e: &str, opts: &SourceOptions) -> Result<Vec<CellValue>, String> {
    load_m_with(e, opts)
        .map(|t| t.columns()[0].values.clone())
        .map_err(|e| e.to_string())
}

#[track_caller]
fn eq_in(opts: &SourceOptions, actual: &str, expected: &str) {
    let e = format!("#table({{\"OK\"}}, {{{{({actual}) = ({expected})}}}})");
    assert_eq!(
        with(&e, opts),
        Ok(vec![CellValue::Bool(true)]),
        "{actual} = {expected}"
    );
}

#[track_caller]
fn eq(actual: &str, expected: &str) {
    eq_in(&SourceOptions::default(), actual, expected);
}

#[track_caller]
fn fails(expr: &str) {
    eq(&format!("(try {expr})[HasError]"), "true");
}

/// The rows of `Csv.Document(text, arguments)`.
#[track_caller]
fn csv(text: &str, arguments: &str, rows: &str) {
    eq(&format!("Table.ToRows(Csv.Document({text}, {arguments}))"), rows);
}

#[test]
fn a_csv_splits_at_any_delimiter_of_a_list() {
    let text = "\"a;b,c#(lf)1,2;\"\"3,4;5\"\"\"";
    csv(
        text,
        "null, {\",\", \";\"}",
        "{{\"a\", \"b\", \"c\"}, {\"1\", \"2\", \"3,4;5\"}}",
    );
    csv(
        text,
        "[Delimiter = {\";\", \",\"}, Columns = 2]",
        "{{\"a\", \"b\"}, {\"1\", \"2\"}}",
    );
    fails("Table.ToRows(Csv.Document(\"a\", null, {}))");
    fails("Table.ToRows(Csv.Document(\"a\", null, {\",\", \"\"}))");
}

#[test]
fn a_csv_splits_at_white_space_with_an_empty_delimiter() {
    csv(
        "\"a  b#(tab) c#(cr,lf)1 \"\"2 3\"\" 4#(lf)\"",
        "3, \"\"",
        "{{\"a\", \"b\", \"c\"}, {\"1\", \"2 3\", \"4\"}}",
    );
}

#[test]
fn a_csv_splits_at_positions() {
    // a short line has empty fields, what is before the first position is dropped
    csv(
        "\"01Ann  Paris#(cr,lf)02Zoé#(lf)#(lf)03\"",
        "3, {0, 2, 7}",
        "{{\"01\", \"Ann  \", \"Paris\"}, {\"02\", \"Zoé\", \"\"}, {\"\", \"\", \"\"}, {\"03\", \"\", \"\"}}",
    );
    csv("\"abcdef\"", "null, {1, 3}", "{{\"bc\", \"def\"}}");
    fails("Table.ToRows(Csv.Document(\"a\", null, {0, -1}))");
    // no more positions than a table may have columns, whatever the width asked for
    let many = with("Csv.Document(\"a\", 1, {0..100000})", &SourceOptions::default());
    assert!(many.is_err(), "{many:?}");
    // a quote left open takes the next line, unless every line break ends a row
    let text = "\"a\"\"1#(lf)b\"\"2#(lf)c 3\"";
    csv(
        text,
        "[Delimiter = {0, 1}]",
        "{{\"a\", \"\"\"1#(lf)b\"\"2\"}, {\"c\", \" 3\"}}",
    );
    csv(
        text,
        "[Delimiter = {0, 1}, QuoteStyle = QuoteStyle.None]",
        "{{\"a\", \"\"\"1\"}, {\"b\", \"\"\"2\"}, {\"c\", \" 3\"}}",
    );
}

#[test]
fn quotes_open_a_part_anywhere_with_quote_always() {
    let text = "\"a,b\"\"c,d\"\"e,\"\"f\"\"\"\"g\"\"\"";
    csv(
        text,
        "[Columns = 4]",
        "{{\"a\", \"b\"\"c\", \"d\"\"e\", \"f\"\"g\"}}",
    );
    csv(
        text,
        "[CsvStyle = CsvStyle.QuoteAlways]",
        "{{\"a\", \"bc,de\", \"f\"\"g\"}}",
    );
    fails("Table.ToRows(Csv.Document(\"a\", [CsvStyle = 7]))");
}

#[test]
fn extra_values_of_a_csv_are_kept_in_a_list() {
    csv(
        "\"a,b#(lf)1,2,3,4#(lf)5\"",
        "2, \",\", ExtraValues.List",
        "{{\"a\", {\"b\"}}, {\"1\", {\"2\", \"3\", \"4\"}}, {\"5\", \"\"}}",
    );
}

/// A file read whole, by its first rows, and by the paths that take the common query gives the
/// table its text gives.
#[test]
fn a_csv_file_of_these_forms_is_read_as_its_text() {
    let dir = TempDir::new("csv-forms");
    let opts = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    };
    let text: String = (0..3000)
        .map(|i| format!("{i:04} {};n\"a,b\"{}\n", i % 7, i % 5))
        .collect();
    let path = dir.join("t.txt");
    std::fs::write(&path, &text).unwrap();
    let file = format!("File.Contents(\"{}\")", path.to_string_lossy().replace('\\', "/"));
    let text = format!("\"{}\"", text.replace('"', "\"\"").replace('\n', "#(lf)"));
    for options in [
        "Delimiter = {\";\", \" \"}",
        "Delimiter = \"\"",
        "Delimiter = {0, 5, 7}",
        "Delimiter = \";\", CsvStyle = CsvStyle.QuoteAlways",
        "Delimiter = \";\", CsvStyle = null",
    ] {
        let rows = |source: &str, last: &str| {
            format!(
                "let S = Csv.Document({source}, [{options}, Columns = 2]), \
                 T = Table.TransformColumnTypes(S, {{{{\"Column2\", type text}}}}) in {last}"
            )
        };
        for last in [
            "T",
            "Table.FirstN(T, 5)",
            "Table.FirstN(Table.Sort(T, \"Column2\"), 5)",
        ] {
            let whole = load_m_with(&rows(&text, last), &opts).unwrap();
            assert!(whole.row_count() == 3000 || whole.row_count() == 5);
            assert_eq!(
                load_m_with(&rows(&file, last), &opts).unwrap(),
                whole,
                "{options} {last}"
            );
        }
    }
    // an invalid style is an error on the fast paths too
    for last in ["S", "Table.FirstN(Table.Sort(S, \"Column1\"), 5)"] {
        let bad = format!("let S = Csv.Document({file}, [CsvStyle = \"x\"]) in {last}");
        assert!(load_m_with(&bad, &opts).is_err(), "{last}");
    }
}

/// The rows of these forms are columns whose fields are places in the text, whatever the threads that read them.
#[test]
fn a_csv_of_these_forms_is_read_into_columns() {
    let lines = |quoted: bool| -> String {
        let one = |i: usize| match quoted && i % 9 == 4 {
            true => format!("{i};\"é, {i}#(lf)\",x\"y\" {i}#(cr,lf)"),
            false => format!("{i};é {i},x y {i}#(lf)"),
        };
        (0..900).map(one).collect()
    };
    for options in [
        "[Delimiter = {\";\", \",\"}, Columns = 3]",
        "[Delimiter = \"\", Columns = 3]",
        "[Delimiter = {0, 5, 7}]",
        "[CsvStyle = CsvStyle.QuoteAlways, Columns = 3]",
        "[Delimiter = {\"x\", \"é\"}, QuoteStyle = QuoteStyle.None, Columns = 3]",
    ] {
        for quoted in [false, true] {
            let text = lines(quoted).replace('"', "\"\"");
            let rows = |by_rows: bool| {
                let query = format!("Csv.Document(\"{text}\", {options})");
                let opts = SourceOptions {
                    by_rows,
                    ..SourceOptions::default()
                };
                super::on_eval_thread(move || {
                    let (main, shared) = super::parsed(&query, &opts)?;
                    let mut interp = super::eval::Interp::new(&opts, shared);
                    let Ok(super::value::Value::Table(t)) = interp.eval(&main, &None) else {
                        panic!("not a table");
                    };
                    let columns = t.rows.held_cols().is_some();
                    Ok((columns, format!("{:?}", t.rows.to_vec())))
                })
                .unwrap()
            };
            let (columns, read) = rows(false);
            assert!(columns, "{options}");
            let (_, wanted) = rows(true);
            assert!(read == wanted, "{options} {quoted}");
        }
    }
}

#[test]
fn a_comparer_of_the_query_decides_what_a_text_holds() {
    // a digit is as good as another
    let c = "(x, y) => let d = (t) => Text.Combine(List.Transform(Text.ToList(t), \
             each if List.Contains({\"0\"..\"9\"}, _) then \"#\" else _)) in Value.Compare(d(x), d(y))";
    let on = |call: &str, expected: &str| eq(&format!("let c = {c} in {call}"), expected);
    on("Text.Contains(\"ab-12-é\", \"-99-\", c)", "true");
    on("Text.Contains(\"ab-12-é\", \"-999\", c)", "false");
    on("Text.Contains(null, \"9\", c)", "null");
    on("Text.StartsWith(\"12é\", \"0\", c)", "true");
    on("Text.StartsWith(\"é12\", \"0\", c)", "false");
    on("Text.StartsWith(\"1\", \"00\", c)", "false");
    on("Text.EndsWith(\"é12\", \"00\", c)", "true");
    on("Text.EndsWith(\"12é\", \"0\", c)", "false");
    on("Text.EndsWith(\"1\", \"00\", c)", "false");
    on("Text.PositionOf(\"é1-23-456\", \"00\", null, c)", "3");
    on("Text.PositionOf(\"é1-23-456\", \"00\", Occurrence.Last, c)", "6");
    on(
        "Text.PositionOf(\"é1-23-4567\", \"00\", Occurrence.All, c)",
        "{3, 6, 8}",
    );
    on("Text.PositionOf(\"é\", \"00\", Occurrence.All, c)", "{}");
    // an answer of true is a match too
    eq("Text.Contains(\"abc\", \"zz\", (x, y) => x = \"bc\")", "true");
    // the comparer's own error is the call's
    fails("Text.Contains(\"abc\", \"b\", (x, y) => error \"no\")");
    fails("Text.Contains(\"abc\", \"b\", 1)");
}

#[test]
fn proper_knows_the_turkish_i() {
    let text = "\"istanbul ILIK İZMİR ısı\"";
    eq(
        &format!("Text.Proper({text}, \"tr-TR\")"),
        "\"İstanbul Ilık İzmir Isı\"",
    );
    eq("Text.Proper(\"istanbul ILIK\", \"en-US\")", "\"Istanbul Ilik\"");
}

#[test]
fn a_column_changed_to_datetimezone_takes_the_local_offset() {
    let zone = SourceOptions {
        clock_local_offset_minutes: Some(330),
        ..SourceOptions::default()
    };
    let change = |v: &str| {
        format!(
            "Table.TransformColumnTypes(#table({{\"a\"}}, {{{{{v}}}}}), {{{{\"a\", type datetimezone}}}}, \"fr-FR\"){{0}}[a]"
        )
    };
    let local = "#datetimezone(2024, 2, 1, 10, 30, 0, 5, 30)";
    for v in [
        "\"01/02/2024 10:30\"",
        "#datetime(2024, 2, 1, 10, 30, 0)",
        "45323.4375",
    ] {
        eq_in(&zone, &change(v), local);
        // without the caller's clock, refused as before
        let refused = with(
            &format!("#table({{\"b\"}}, {{{{{}}}}})", change(v)),
            &SourceOptions::default(),
        );
        assert!(refused.unwrap_err().contains("time zone"), "{v}");
    }
    eq_in(
        &zone,
        &change("#date(2024, 2, 1)"),
        "#datetimezone(2024, 2, 1, 0, 0, 0, 5, 30)",
    );
    eq_in(
        &zone,
        &change("#time(6, 0, 0)"),
        "#datetimezone(1899, 12, 30, 6, 0, 0, 5, 30)",
    );
    // its own offset stays
    eq_in(
        &zone,
        &change("\"2024-02-01T10:30:00+01:00\""),
        "#datetimezone(2024, 2, 1, 10, 30, 0, 1, 0)",
    );
    // a text that is no date is an error of its cell, with a clock or without
    for opts in [&zone, &SourceOptions::default()] {
        eq_in(opts, &format!("(try {})[HasError]", change("\"no\"")), "true");
    }
}

#[test]
fn a_date_of_a_culture_is_read_with_its_offset_and_its_words() {
    let at = "#datetimezone(2024, 9, 7, 8, 5, 0, -4, -30)";
    for (text, culture) in [
        ("7 de setembro de 2024 8:05 -04:30", "pt-BR"),
        ("07/09/2024 08:05:00 -04:30", "fr-FR"),
        ("7 septembre 2024 08:05-04:30", "fr-FR"),
        ("9/7/2024 8:05 AM -04:30", "en-US"),
    ] {
        eq(&format!("DateTimeZone.From(\"{text}\", \"{culture}\")"), at);
    }
    eq(
        "Date.From(\"7 de setembro de 2024\", \"pt-BR\")",
        "#date(2024, 9, 7)",
    );
    // a word of another culture, and what is no offset
    fails("Date.From(\"7 de september 2024\", \"en-US\")");
    fails("DateTimeZone.From(\"07/09/2024 08:05 -15:00\", \"fr-FR\")");
    fails("DateTimeZone.From(\"07/09/2024 08:05 -04:-3\", \"fr-FR\")");
}
