//! What the `Detail` of an error holds (G586): the record a field is missing from, the list or table an
//! item is, the key looked for, the operands of an operator, the value and type of a conversion, the
//! name of a missing column (*Dealing with errors*, learn.microsoft.com/power-query/dealing-with-errors,
//! gives the last; the others are the details that messages quoted in public forums show).

use super::*;

fn value(expr: &str) -> Result<Vec<CellValue>, String> {
    load_m(&format!("#table({{\"OK\"}}, {{{{{expr}}}}})"), &Limits::default())
        .map(|t| t.columns()[0].values.clone())
        .map_err(|e| e.to_string())
}

fn detail(expr: &str, expected: &str) {
    assert_eq!(
        value(&format!("(try {expr})[Error][Detail] = ({expected})")),
        Ok(vec![CellValue::Bool(true)]),
        "{expr}: {expected}"
    );
}

const T: &str = "#table({\"A\", \"B\"}, {{1, 2}, {1, 3}})";

#[test]
fn a_missing_part_is_told_with_what_it_is_missing_from() {
    detail("[a = 1][b]", "[a = 1]");
    detail("[a = 1][[a], [b]]", "[a = 1]");
    detail("Record.Field([a = 1], \"b\")", "[a = 1]");
    detail("Record.SelectFields([a = 1], \"b\")", "[a = 1]");
    detail("Record.RemoveFields([a = 1], \"b\")", "[a = 1]");
    detail("Record.RenameFields([a = 1], {\"b\", \"c\"})", "[a = 1]");
    detail("{1, 2}{5}", "{1, 2}");
    detail("List.Single({})", "{}");
    detail("List.Single({1, 2})", "{1, 2}");
    // without the metadata of what they hold
    detail("List.Single({1 meta [m = 1], 2})", "{1, 2}");
    detail("Record.Field([a = 1 meta [m = 1]], \"b\")", "[a = 1]");
    detail(&format!("{T}{{9}}"), T);
    detail(
        &format!("{T}{{[A = 9]}}"),
        &format!("[Key = [A = 9], Table = {T}]"),
    );
    detail(
        &format!("{T}{{[A = 1]}}"),
        &format!("[Key = [A = 1], Table = {T}]"),
    );
    for step in ["[Z]", "[[Z]]", "{[Z = 1]}"] {
        detail(&format!("{T}{step}"), "\"Z\"");
    }
    for step in [
        "Table.RenameColumns(T, {\"Z\", \"Y\"})",
        "Table.RemoveColumns(T, {\"Z\"})",
        "Table.SelectColumns(T, {\"Z\"})",
        "Table.ReorderColumns(T, {\"Z\", \"A\"})",
        "Table.TransformColumns(T, {\"Z\", each _})",
        "Table.TransformColumnTypes(T, {{\"Z\", type text}})",
        "Table.Sort(T, {\"Z\"})",
        "Table.Group(T, {\"Z\"}, {})",
        "Table.ExpandRecordColumn(T, \"Z\", {\"a\"})",
        "Table.Column(T, \"Z\")",
        "Table.FillDown(T, {\"Z\"})",
    ] {
        detail(&format!("(let T = {T} in {step})"), "\"Z\"");
    }
}

#[test]
fn an_operator_and_a_conversion_are_told_with_their_values() {
    detail("1 & \"a\"", "[Operator = \"&\", Left = 1, Right = \"a\"]");
    detail("\"a\" + 1", "[Operator = \"+\", Left = \"a\", Right = 1]");
    detail("1 < \"a\"", "[Operator = \"<\", Left = 1, Right = \"a\"]");
    detail("(\"abc\")[x]", "[Value = \"abc\", Key = \"x\"]");
    detail("(\"abc\" as number)", "[Value = \"abc\", Type = type number]");
    detail("Text.Upper(1)", "[Value = 1, Type = type text]");
    detail("(if 1 then 2 else 3)", "[Value = 1, Type = type logical]");
    detail("Number.From(\"zz\")", "\"zz\"");
    // as Power BI Desktop 2.161.851.0 gave them at a refresh (2026-12-29, G1042)
    detail("-\"a\"", "[Operator = \"-\", Value = \"a\"]");
    for e in ["1 and true", "true and 1", "1 or true", "false or 1"] {
        detail(e, "[Value = 1, Type = type logical]");
        let message =
            format!("(try {e})[Error][Message] = \"We cannot convert the value 1 to type Logical.\"");
        assert_eq!(value(&message), Ok(vec![CellValue::Bool(true)]), "{e}");
    }
}

/// The details of the errors in a column, whichever way the step is run, and in a kept step table.
#[test]
fn the_errors_of_a_column_have_their_details() {
    let t = "Table.AddColumn(Table.FromColumns({{1..40}}, {\"A\"}), \"B\", each if [A] = 30 then [A] & \"x\" else if [A] = 31 then [Z] else 1)";
    let detail =
        |row: usize| format!("(try Table.SelectRowsWithErrors(S, {{\"B\"}}){{{row}}}[B])[Error][Detail]");
    let m = format!(
        "let S = {t} in #table({{\"P\", \"Q\"}}, {{{{{} = [Operator = \"&\", Left = 30, Right = \"x\"], {} = [A = 31]}}}})",
        detail(0),
        detail(1)
    );
    let table = load_m(&m, &Limits::default()).unwrap();
    for c in table.columns() {
        assert_eq!(c.values, [CellValue::Bool(true)], "{}", c.name);
    }
}

/// Errors that hold the record they were raised in, over and over, are dropped without filling the
/// stack.
#[test]
fn errors_inside_errors_are_dropped_without_overflow() {
    let got = value("Record.FieldCount(List.Accumulate({1..100000}, [a = 1], (s, x) => [e = s[b]]))");
    assert_eq!(got, Ok(vec![CellValue::Int(1)]));
}
