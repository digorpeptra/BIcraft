//! Optional arguments and accepted forms of the `Table.*` and `Record.*` functions, and
//! `Table.ClearDown`. Cases are the rules the functions' public reference pages state, on our own
//! tables; none was compared with Desktop.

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

#[test]
fn clear_down_empties_the_columns_all_repeated_from_the_row_before() {
    let t = "#table({\"r\", \"p\", \"n\"}, {{\"w\", 1, 1}, {\"w\", 1, 2}, {\"w\", 2, 3}, {\"w\", 2, 4}, {null, 2, 5}, {null, 2, 6}})";
    // a row compares with the values before clearing, so the third repeat clears too
    eq(
        &format!("Table.ClearDown({t}, {{\"r\", \"p\"}})"),
        "#table({\"r\", \"p\", \"n\"}, {{\"w\", 1, 1}, {null, null, 2}, {\"w\", 2, 3}, {null, null, 4}, {null, 2, 5}, {null, null, 6}})",
    );
    eq(
        &format!("Table.ClearDown({t}, {{\"r\"}})[r]"),
        "{\"w\", null, null, null, null, null}",
    );
    eq(
        "Table.RowCount(Table.ClearDown(#table({\"a\"}, {}), {\"a\"}))",
        "0",
    );
    fails(&format!("Table.ClearDown({t}, {{\"zz\"}})"));
    fails(&format!("Table.ClearDown({t}, \"r\")"));
}

#[test]
fn split_column_keeps_or_refuses_the_extra_values() {
    let t = "#table({\"a\", \"z\"}, {{\"1-2-3\", 0}, {\"1-2\", 0}, {\"1\", 0}, {null, 0}})";
    let split = |extra: &str| {
        format!(
            "Table.SplitColumn({t}, \"a\", Splitter.SplitTextByDelimiter(\"-\"), {{\"x\", \"y\"}}, \"d\", {extra})"
        )
    };
    eq(
        &format!("{}[y]", split("ExtraValues.List")),
        "{{\"2\", \"3\"}, {\"2\"}, \"d\", \"d\"}",
    );
    eq(&format!("{}[y]", split("null")), "{\"2\", \"2\", \"d\", \"d\"}");
    eq(
        &format!("{}[y]", split("ExtraValues.Ignore")),
        "{\"2\", \"2\", \"d\", \"d\"}",
    );
    fails(&split("ExtraValues.Error"));
    fails(&split("9"));
}

#[test]
fn a_missing_column_can_be_added_as_null() {
    let t = "#table(type table [a = number], {{1}})";
    let added = |name: &str| format!("#table({{\"a\", \"{name}\"}}, {{{{1, null}}}})");
    let use_null = "MissingField.UseNull";
    eq(
        &format!("Table.TransformColumns({t}, {{\"x\", each 5}}, null, {use_null})"),
        &added("x"),
    );
    // the default transformation leaves the added column alone
    eq(
        &format!("Table.TransformColumns({t}, {{\"x\", each 5}}, each 7, {use_null})"),
        "#table({\"a\", \"x\"}, {{7, null}})",
    );
    eq(
        &format!("Table.TransformColumns({t}, {{\"x\", each 5}}, null, MissingField.Ignore)"),
        t,
    );
    eq(
        &format!(
            "Table.TransformColumnTypes({t}, {{{{\"x\", type text}}, {{\"x\", type text}}}}, [MissingField = {use_null}])"
        ),
        &added("x"),
    );
    eq(
        &format!(
            "Table.Schema(Table.TransformColumnTypes({t}, {{{{\"x\", type text}}}}, [MissingField = {use_null}]))[TypeName]{{1}}"
        ),
        "\"Text.Type\"",
    );
    eq(
        &format!(
            "Table.TransformColumnTypes({t}, {{{{\"x\", type text}}}}, [MissingField = MissingField.Ignore])"
        ),
        t,
    );
    fails(&format!(
        "Table.TransformColumnTypes({t}, {{{{\"x\", type text}}}}, [Culture = \"fr-FR\"])"
    ));
    eq(
        &format!("Table.RenameColumns({t}, {{\"x\", \"y\"}}, {use_null})"),
        &added("y"),
    );
    eq(
        &format!("Table.ReorderColumns({t}, {{\"x\", \"a\"}}, {use_null})"),
        "#table({\"x\", \"a\"}, {{null, 1}})",
    );
    eq(
        &format!("Record.TransformFields([a = 1], {{\"x\", each 5}}, {use_null})"),
        "[a = 1, x = null]",
    );
    eq(
        "Record.TransformFields([a = 1], {\"x\", each 5}, MissingField.Ignore)",
        "[a = 1]",
    );
    eq(
        &format!("Record.RenameFields([a = 1], {{\"x\", \"y\"}}, {use_null})"),
        "[a = 1, y = null]",
    );
    fails("Record.TransformFields([a = 1], {\"x\", each 5})");
}

#[test]
fn new_column_names_are_cut_and_told_apart() {
    let names = |cols: &str, options: &str| {
        format!("Table.ColumnNames(Table.TransformColumnNames(#table({cols}, {{}}), each _{options}))")
    };
    eq(
        &names("{\"abcd\", \"abce\", \"b\"}", ", [MaxLength = 3]"),
        "{\"abc\", \"ab1\", \"b\"}",
    );
    eq(
        &names(
            "{\"ab\", \"AB\", \"Ab\"}",
            ", [Comparer = Comparer.OrdinalIgnoreCase]",
        ),
        "{\"ab\", \"AB1\", \"Ab2\"}",
    );
    eq(&names("{\"ab\", \"AB\"}", ""), "{\"ab\", \"AB\"}");
    fails(&names("{\"ab\", \"cd\"}", ", [MaxLength = 0]"));
    fails(&names("{\"ab\"}", ", [MaxLength = -1]"));
    fails(&names("{\"ab\"}", ", 3"));
}

#[test]
fn values_tables_and_types_make_tables() {
    eq(
        "Table.FromValue({1, 2}, [DefaultColumnName = \"v\"])",
        "#table({\"v\"}, {{1}, {2}})",
    );
    eq(
        "Table.FromValue(1, [DefaultColumnName = \"v\"])",
        "#table({\"v\"}, {{1}})",
    );
    fails("Table.FromValue(1, [DefaultColumnName = 1])");
    eq(
        "#table(null, {{1, 2}})",
        "#table({\"Column1\", \"Column2\"}, {{1, 2}})",
    );
    let t = "{#table({\"a\"}, {{1}}), #table({\"b\"}, {{2}})}";
    eq(
        &format!("Table.Combine({t}, type table [b = number, c = text])"),
        "#table({\"b\", \"c\"}, {{null, null}, {2, null}})",
    );
    eq(
        &format!("Table.Schema(Table.Combine({t}, type table [b = number, c = text]))[Kind]"),
        "{\"number\", \"text\"}",
    );
}

#[test]
fn expand_takes_a_table_as_a_list_of_rows_and_a_list_of_records_as_a_table() {
    let t = "#table({\"k\", \"c\"}, {{1, #table({\"x\"}, {{1}, {2}})}, {2, #table({\"x\"}, {})}})";
    eq(
        &format!("Table.ExpandListColumn({t}, \"c\")"),
        "#table({\"k\", \"c\"}, {{1, [x = 1]}, {1, [x = 2]}, {2, null}})",
    );
    let l = "#table({\"k\", \"c\"}, {{1, {[x = 1], [y = 2]}}, {2, {}}})";
    eq(
        &format!("Table.ExpandTableColumn({l}, \"c\", {{\"x\", \"y\"}}, {{\"p\", \"q\"}})"),
        "#table({\"k\", \"p\", \"q\"}, {{1, 1, null}, {1, null, 2}, {2, null, null}})",
    );
    fails("Table.ExpandTableColumn(#table({\"c\"}, {{{1}}}), \"c\", {\"x\"})");
}

#[test]
fn an_inner_join_has_one_column_for_keys_of_one_name() {
    let (l, r) = (
        "#table({\"k\", \"v\"}, {{1, \"a\"}, {2, \"b\"}})",
        "#table({\"w\", \"k\"}, {{\"c\", 1}, {\"d\", 3}})",
    );
    eq(
        &format!("Table.Join({l}, \"k\", {r}, \"k\")"),
        "#table({\"k\", \"v\", \"w\"}, {{1, \"a\", \"c\"}})",
    );
    // not told by the page: the other kinds keep their error
    fails(&format!("Table.Join({l}, \"k\", {r}, \"k\", JoinKind.FullOuter)"));
    fails(&format!(
        "Table.Join({l}, \"k\", #table({{\"j\", \"v\"}}, {{{{1, 2}}}}), \"j\")"
    ));
}

#[test]
fn max_and_min_rows_take_the_criteria_of_a_sort() {
    let t = "#table({\"a\", \"b\"}, {{1, 5}, {3, 5}, {2, 4}})";
    eq(&format!("Table.Max({t}, {{\"a\", Order.Descending}})[a]"), "1");
    eq(&format!("Table.Max({t}, each -[a])[a]"), "1");
    eq(
        &format!("Table.Min({t}, {{{{\"b\", Order.Descending}}, {{\"a\", Order.Ascending}}}})[a]"),
        "1",
    );
    // the first of the rows that tie
    eq(&format!("Table.Max({t}, \"b\")[a]"), "1");
}

#[test]
fn a_fuzzy_nested_join_can_show_each_score() {
    let j = "Table.FuzzyNestedJoin(#table({\"k\"}, {{\"apple\"}, {\"pear\"}}), \"k\", #table({\"j\"}, {{\"Apple\"}, {\"applet\"}}), \"j\", \"n\", JoinKind.LeftOuter, [Threshold = 0.5, SimilarityColumnName = \"s\"])";
    eq(&format!("Table.ColumnNames({j}[n]{{0}})"), "{\"j\", \"s\"}");
    eq(&format!("{j}[n]{{0}}[s]{{0}}"), "1");
    eq(&format!("{j}[n]{{0}}[s]{{1}} < 1"), "true");
    eq(&format!("Table.ColumnNames({j}[n]{{1}})"), "{\"j\", \"s\"}");
    eq(&format!("Table.RowCount({j}[n]{{1}})"), "0");
}
