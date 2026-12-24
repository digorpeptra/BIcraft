//! The equation and comparison criteria of the `List.*` and `Table.*` functions, and the values
//! `List.Average` and `List.Median` take. Cases are the forms the functions' public reference
//! pages describe; none was compared with Desktop.

use super::*;

fn eq(actual: &str, expected: &str) {
    let e = format!("#table({{\"OK\"}}, {{{{({actual}) = ({expected})}}}})");
    let got = load_m_with(&e, &SourceOptions::default())
        .map(|t| t.columns()[0].values.clone())
        .map_err(|e| e.to_string());
    assert_eq!(got, Ok(vec![CellValue::Bool(true)]), "{actual} = {expected}");
}

/// `expr` raises an M error (`try` catches it).
fn fails(expr: &str) {
    eq(&format!("(try {expr})[HasError]"), "true");
}

/// Two criteria that match on the last letter, and one that matches near numbers.
const END: &str = "each Text.End(_, 1)";
const END_CI: &str = "{each Text.End(_, 1), Comparer.OrdinalIgnoreCase}";
const NEAR: &str = "(x, y) => Number.Abs(x - y) <= 1";

#[test]
fn a_list_function_matches_by_a_key_a_comparer_or_both() {
    eq(
        &format!("List.Contains({{\"xa\", \"yb\"}}, \"zb\", {END})"),
        "true",
    );
    eq(
        &format!("List.Contains({{\"xa\", \"yb\"}}, \"zB\", {END})"),
        "false",
    );
    eq(
        &format!("List.Contains({{\"xa\", \"yb\"}}, \"zB\", {END_CI})"),
        "true",
    );
    eq(&format!("List.Contains({{1, 5}}, 6, {NEAR})"), "true");
    // a comparer that orders, as `Value.Compare` does, matches on 0
    eq("List.Contains({1, 5}, 5, Value.Compare)", "true");
    eq("List.Contains({1, 5}, 6, Value.Compare)", "false");
    // a library function that can be called with one value is a key
    eq("List.Sort({\"B\", \"a\"}, Text.Lower)", "{\"a\", \"B\"}");
    eq("List.Contains({\"A\"}, \"a\", Text.Lower)", "true");
    eq(
        &format!("List.ContainsAny({{\"xa\"}}, {{\"b\", \"ya\"}}, {END})"),
        "true",
    );
    eq(
        &format!("List.ContainsAll({{\"xa\"}}, {{\"b\", \"ya\"}}, {END})"),
        "false",
    );
    eq(
        &format!("List.ContainsAll({{\"xa\", \"yb\"}}, {{\"b\", \"ya\"}}, {END})"),
        "true",
    );
}

#[test]
fn distinct_and_modes_group_by_the_criteria() {
    eq(
        &format!("List.Distinct({{\"xa\", \"yb\", \"zb\"}}, {END})"),
        "{\"xa\", \"yb\"}",
    );
    eq(
        &format!("List.Distinct({{\"xa\", \"yb\", \"zB\"}}, {END_CI})"),
        "{\"xa\", \"yb\"}",
    );
    eq(&format!("List.Distinct({{1, 2, 5, 6}}, {NEAR})"), "{1, 5}");
    eq(&format!("List.IsDistinct({{\"xa\", \"ya\"}}, {END})"), "false");
    eq(&format!("List.Mode({{\"b\", \"xa\", \"ya\"}}, {END})"), "\"xa\"");
    eq(
        &format!("List.Modes({{\"b\", \"xa\", \"ya\"}}, {END})"),
        "{\"xa\"}",
    );
}

#[test]
fn positions_and_replacements_follow_the_criteria() {
    let l = "{\"xa\", \"yb\", \"zb\"}";
    eq(
        &format!("List.PositionOf({l}, \"b\", Occurrence.First, {END})"),
        "1",
    );
    eq(
        &format!("List.PositionOf({l}, \"B\", Occurrence.All, {END_CI})"),
        "{1, 2}",
    );
    eq(
        &format!("List.PositionOfAny({l}, {{\"b\", \"c\"}}, Occurrence.Last, {END})"),
        "2",
    );
    eq(
        &format!("List.RemoveMatchingItems({l}, {{\"b\"}}, {END})"),
        "{\"xa\"}",
    );
    eq(
        &format!("List.ReplaceMatchingItems({l}, {{{{\"b\", 0}}}}, {END})"),
        "{\"xa\", 0, 0}",
    );
    // the bag operations match one value with one value
    eq(
        &format!("List.Difference({l}, {{\"b\"}}, {END})"),
        "{\"xa\", \"zb\"}",
    );
    eq(&format!("List.Intersect({{{l}, {{\"b\"}}}}, {END})"), "{\"yb\"}");
    eq(
        &format!("List.Union({{{{\"xa\"}}, {{\"ya\", \"za\"}}}}, {END})"),
        "{\"xa\", \"za\"}",
    );
}

#[test]
fn a_criterion_of_another_kind_is_an_error() {
    for bad in [
        "1",
        "\"a\"",
        "{1}",
        "{}",
        "{each _, Comparer.Ordinal, 1}",
        "(x, y) => \"a\"",
        "() => 1",
    ] {
        fails(&format!("List.Contains({{1, 2}}, 2, {bad})"));
        fails(&format!("List.Distinct({{1, 2}}, {bad})"));
    }
    fails("List.PositionOf({1}, 1, 7)");
    // an item that is an error is raised
    fails("List.PositionOf({1, error \"x\"}, 1)");
}

#[test]
fn min_and_max_order_by_the_comparison_criteria() {
    let words = "{\"bb\", \"a\", \"ccc\"}";
    eq(&format!("List.Max({words}, null, each -Text.Length(_))"), "\"a\"");
    eq(&format!("List.Min({words}, null, Text.Length)"), "\"a\"");
    eq("List.Max({1, 3, 2}, null, (x, y) => Value.Compare(y, x))", "1");
    eq("List.Max({1, 3, 2}, null, Order.Descending)", "1");
    eq("List.Min({1, -3, 2}, null, {each _, Order.Descending})", "2");
    eq("List.Max({}, 7, each -_)", "7");
    // a null is the smallest value when it counts
    eq("List.Min({3, 1, null}, null, null, true)", "null");
    eq("List.Min({3, 1, null})", "1");
    eq("List.Max({3, 1, null}, null, null, true)", "3");
    fails("List.Max({1, 2}, null, (x, y) => \"a\")");
}

#[test]
fn max_n_counts_nulls_and_min_n_defaults_to_one_item() {
    eq("List.MaxN({3, 1, 2, null}, 4)", "{3, 2, 1, null}");
    eq("List.MaxN({3, 1, 2, null}, 4, null, false)", "{3, 2, 1}");
    eq("List.MinN({3, 1, 2}, null)", "{1}");
}

#[test]
fn average_and_median_take_dates_and_times() {
    eq(
        "List.Average({#date(2024, 1, 1), null, #date(2024, 1, 3)})",
        "#date(2024, 1, 2)",
    );
    // half a day over: the date it falls in
    eq(
        "List.Average({#date(2024, 1, 1), #date(2024, 1, 2)})",
        "#date(2024, 1, 1)",
    );
    eq(
        "List.Average({#time(1, 0, 0), #time(4, 0, 0)})",
        "#time(2, 30, 0)",
    );
    eq(
        "List.Average({#datetime(2024, 1, 1, 0, 0, 0), #datetime(2024, 1, 2, 0, 0, 0)})",
        "#datetime(2024, 1, 1, 12, 0, 0)",
    );
    eq(
        "DateTimeZone.ToRecord(List.Average({#datetimezone(2024, 1, 1, 2, 0, 0, 2, 0), #datetimezone(2024, 1, 1, 2, 0, 0, 0, 0)}))[[Hour], [ZoneHours]]",
        "[Hour = 3, ZoneHours = 2]",
    );
    fails("List.Average({#date(2024, 1, 1), 1})");
    fails("List.Average({#date(2024, 1, 1), #datetime(2024, 1, 1, 0, 0, 0)})");
    // the average of the two middle values, or the first of them where it has none
    eq("List.Median({#time(4, 0, 0), #time(1, 0, 0)})", "#time(2, 30, 0)");
    eq(
        "List.Median({#date(2024, 1, 3), #date(2024, 1, 1)})",
        "#date(2024, 1, 1)",
    );
    eq("List.Median({\"d\", \"b\", null, \"a\", \"c\"})", "\"b\"");
    eq(
        "List.Median({\"ccc\", \"a\", \"bb\"}, each -Text.Length(_))",
        "\"bb\"",
    );
    eq("List.Median({null})", "null");
}

/// Rows whose `b` ends or reads alike.
const T: &str = "#table({\"a\", \"b\"}, {{1, \"xa\"}, {2, \"ya\"}, {3, \"XA\"}})";

#[test]
fn a_table_function_matches_rows_by_columns_a_key_or_a_comparer() {
    let same = |crit: &str, want: &str| {
        eq(
            &format!("Table.PositionOf({T}, [a = 9, b = \"xa\"], Occurrence.All, {crit})"),
            want,
        );
    };
    same("\"b\"", "{0}");
    same("{\"b\", Comparer.OrdinalIgnoreCase}", "{0, 2}");
    same("{{\"b\", Comparer.OrdinalIgnoreCase}}", "{0, 2}");
    same("each Text.End([b], 1)", "{0, 1}");
    same("{each Text.End([b], 1), Comparer.OrdinalIgnoreCase}", "{0, 1, 2}");
    same("(x, y) => x[a] < y[a] and x[b] < y[b]", "{2}");
    same("{{\"a\", (x, y) => x < y}, \"b\"}", "{0}");
    same("null", "{}");
    eq(&format!("Table.PositionOf({T}, [a = 2, b = \"ya\"])"), "1");
    eq(
        &format!("Table.PositionOf({T}, [b = \"xa\"], Occurrence.Last, each Text.End([b], 1))"),
        "1",
    );
    eq(
        &format!("Table.Contains({T}, [a = 9, b = \"xa\"], \"b\")"),
        "true",
    );
    eq(
        &format!("Table.Contains({T}, [a = 9, b = \"xa\"], {{\"a\", \"b\"}})"),
        "false",
    );
    eq(
        &format!("Table.ContainsAny({T}, {{[b = \"za\"]}}, each Text.End([b], 1))"),
        "true",
    );
    eq(
        &format!("Table.RemoveMatchingRows({T}, {{[a = 0, b = \"za\"]}}, each Text.End([b], 1))[a]"),
        "{3}",
    );
    eq(
        &format!(
            "Table.ReplaceMatchingRows({T}, {{{{[a = 0, b = \"ZA\"], [a = 9, b = \"-\"]}}}}, each Text.End([b], 1))[a]"
        ),
        "{1, 2, 9}",
    );
    fails(&format!("Table.Contains({T}, [a = 1], \"b\")"));
    fails(&format!("Table.Contains({T}, [a = 1], 5)"));
    fails(&format!("Table.PositionOf({T}, [a = 1], 5)"));
}

#[test]
fn distinct_rows_follow_the_criteria() {
    eq(
        &format!("Table.Distinct({T}, each Text.End([b], 1))[a]"),
        "{1, 3}",
    );
    eq(
        &format!("Table.Distinct({T}, (x, y) => y[a] - x[a] = 2)[a]"),
        "{1, 2}",
    );
    eq(
        &format!("Table.Distinct({T}, {{\"b\", (x, y) => Text.Start(x, 1) = Text.Start(y, 1)}})[a]"),
        "{1, 2, 3}",
    );
    // each column has its own comparer
    let two = "#table({\"a\", \"b\"}, {{\"x\", \"u\"}, {\"X\", \"u\"}, {\"x\", \"U\"}})";
    eq(
        &format!("Table.RowCount(Table.Distinct({two}, {{{{\"a\", Comparer.OrdinalIgnoreCase}}, \"b\"}}))"),
        "2",
    );
    eq(&format!("Table.IsDistinct({T}, each Text.End([b], 1))"), "false");
    fails(&format!("Table.Distinct({T}, each error \"x\")"));
}

#[test]
fn group_takes_a_comparer_of_the_keys() {
    let t = "#table({\"k\", \"v\"}, {{\"h\", 1}, {null, 2}, {null, 3}, {\"i\", 4}, {null, 5}})";
    let n = "{\"n\", each List.Sum([v])}";
    // a new group at each value of `k`: the comparer gets the value of a column given by a text,
    // and a record for a list of columns
    eq(
        &format!("Table.Group({t}, \"k\", {n}, GroupKind.Local, (x, y) => Number.From(y <> null))[n]"),
        "{6, 9}",
    );
    eq(
        &format!("Table.Group({t}, {{\"k\"}}, {n}, GroupKind.Local, (x, y) => Number.From(y[k] <> null))[n]"),
        "{6, 9}",
    );
    // over the whole table, each row joins the first group it matches
    let g = "#table({\"k\", \"v\"}, {{1, 1}, {7, 2}, {2, 3}})";
    eq(
        &format!("Table.Group({g}, \"k\", {n}, GroupKind.Global, (x, y) => Number.Abs(x - y) <= 1)[n]"),
        "{4, 2}",
    );
    fails(&format!(
        "Table.Group({g}, \"k\", {n}, GroupKind.Global, (x, y) => \"a\")"
    ));
}

#[test]
fn endless_and_quadratic_criteria_stop_at_the_limits() {
    let opts = SourceOptions {
        limits: Limits {
            max_steps: 200_000,
            ..Limits::default()
        },
        ..SourceOptions::default()
    };
    for e in [
        // nothing matches, by a comparer or by equality of values that are not hashed
        "List.Distinct({1..3000}, (x, y) => false)",
        "List.Union({List.Transform({1..3000}, each {_}), List.Transform({3001..6000}, each {_})})",
        "Table.Distinct(Table.FromList({1..3000}, Splitter.SplitByNothing(), {\"a\"}), (x, y) => false)",
        "Table.Group(Table.FromList({1..3000}, Splitter.SplitByNothing(), {\"a\"}), \"a\", {}, GroupKind.Global, (x, y) => false)",
        "List.Contains({1}, 2, let f = (x, y) => @f(x, y) in f)",
        "Table.Contains(#table({\"a\"}, {{1}}), [a = 2], let f = (x) => @f(x) in f)",
    ] {
        let got = load_m_with(&format!("#table({{\"A\"}}, {{{{{e}}}}})"), &opts);
        assert!(matches!(got, Err(Error::LimitExceeded(_))), "{e}: {got:?}");
    }
}
