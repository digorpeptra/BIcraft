//! Metadata records on values (G331): `meta`, `Value.Metadata`, `Value.ReplaceMetadata` and
//! `Value.RemoveMetadata`, what keeps a value's metadata and what drops it. Cases follow the M
//! language specification (*Operators and metadata*, *Metadata operator*) and the functions' pages,
//! on our own values; none was compared with Desktop.

use super::*;

fn value(expr: &str) -> Result<Vec<CellValue>, String> {
    load_m(&format!("#table({{\"OK\"}}, {{{{{expr}}}}})"), &Limits::default())
        .map(|t| t.columns()[0].values.clone())
        .map_err(|e| e.to_string())
}

fn eq(actual: &str, expected: &str) {
    assert_eq!(
        value(&format!("({actual}) = ({expected})")),
        Ok(vec![CellValue::Bool(true)]),
        "{actual} = {expected}"
    );
}

/// The metadata of `expr` is `expected`.
fn meta(expr: &str, expected: &str) {
    eq(&format!("Value.Metadata({expr})"), expected);
}

const M: &str = "meta [a = 1]";

#[test]
fn any_kind_of_value_holds_metadata() {
    for v in [
        "1",
        "\"Mozart\"",
        "null",
        "true",
        "#date(2024, 5, 3)",
        "#duration(1, 0, 0, 0)",
        "#binary({1, 2})",
        "{1, 2}",
        "{}",
        "[x = 1]",
        "#table({\"A\"}, {{1}})",
        "(each _ + 1)",
        "(type text)",
        "Text.Upper",
    ] {
        meta(v, "[]");
        meta(&format!("({v} {M})"), "[a = 1]");
        // it is not part of the value: equality and types do not see it
        if !v.contains("each") {
            eq(&format!("({v} {M}) = {v}"), "true");
        }
        eq(&format!("Value.Is({v} {M}, Value.Type({v}))"), "true");
        meta(&format!("Value.RemoveMetadata({v} {M})"), "[]");
        meta(&format!("Value.ReplaceMetadata({v} {M}, [b = 2])"), "[b = 2]");
    }
}

/// `x meta y` merges `y` into the metadata `x` has; the pages' examples.
#[test]
fn the_operator_merges_and_the_functions_replace_and_remove() {
    let x = "(\"Mozart\" meta [Rating = 5] meta [Tags = {\"Classical\"}])";
    meta(x, "[Rating = 5, Tags = {\"Classical\"}]");
    meta("(1 meta [a = 1, b = 2] meta [a = 3])", "[a = 3, b = 2]");
    meta("Value.RemoveMetadata(\"abc\" meta [a = 1, b = 2])", "[]");
    meta(
        "Value.RemoveMetadata(\"abc\" meta [a = 1, b = 2], {\"a\"})",
        "[b = 2]",
    );
    meta(
        "Value.RemoveMetadata(\"abc\" meta [a = 1, b = 2], \"b\")",
        "[a = 1]",
    );
    meta("Value.ReplaceMetadata(1 meta [a = 1], null)", "[]");
    // a metadata record is a value like another: it and its fields have their own
    let nested = "(1 meta ([a = 1 meta [deep = 2]] meta [own = 3]))";
    meta(&format!("Value.Metadata({nested})[a]"), "[deep = 2]");
    // the merge makes a new record, which has none
    meta(&format!("Value.Metadata({nested})"), "[]");
    meta(
        "Value.Metadata(Value.ReplaceMetadata(1, [a = 1] meta [own = 3]))",
        "[own = 3]",
    );
    eq("(try 1 meta 2)[HasError]", "true");
    eq("(try Value.ReplaceMetadata(1, 2))[HasError]", "true");
}

/// A value keeps its metadata wherever it is only passed on.
#[test]
fn a_value_passed_on_keeps_its_metadata() {
    meta(&format!("(let x = 1 {M}, y = x in y)"), "[a = 1]");
    meta(&format!("(if true then 1 {M} else 2)"), "[a = 1]");
    meta(&format!("((x) => x)(1 {M})"), "[a = 1]");
    meta(&format!("((optional x as number) => x)(1 {M})"), "[a = 1]");
    meta(&format!("((optional x as number) => x)(null {M})"), "[a = 1]");
    meta(&format!("(() => 1 {M})()"), "[a = 1]");
    meta(&format!("(try 1 {M})[Value]"), "[a = 1]");
    meta(&format!("(try error \"x\" otherwise 1 {M})"), "[a = 1]");
    meta(&format!("(try error \"x\" catch (e) => 1 {M})"), "[a = 1]");
    // the items of lists and records, however deep
    meta(&format!("{{0, 1 {M}}}{{1}}"), "[a = 1]");
    meta(&format!("{{0, 1 {M}}}{{0}}"), "[]");
    meta(&format!("[x = {{[y = 1 {M}]}}][x]{{0}}[y]"), "[a = 1]");
    meta(&format!("[x = 1 {M}, y = x][y]"), "[a = 1]");
    meta(&format!("[x = 1, y = 1 {M}][[y]][y]"), "[a = 1]");
    // the specification's Composer and ComposerRating
    eq(
        "[Composer = \"Mozart\" meta [Rating = 5], ComposerRating = Value.Metadata(Composer)[Rating]][ComposerRating]",
        "5",
    );
    // a list's own metadata and its items' are apart
    let l = format!("({{1 {M}, 2}} meta [l = 1])");
    meta(&l, "[l = 1]");
    meta(&format!("{l}{{0}}"), "[a = 1]");
    meta(&format!("Value.RemoveMetadata({l}){{0}}"), "[a = 1]");
    // a call of a function with metadata, and a query read by name
    eq(&format!("((x) => x + 1 {M})(1)"), "2");
    eq(&format!("(Text.Upper {M})(\"a\")"), "\"A\"");
    meta("Expression.Evaluate(\"x\", [x = 1]) meta [a = 1]", "[a = 1]");
}

/// The operators but `meta` and the functions that make a value give one without metadata.
#[test]
fn a_new_value_has_no_metadata() {
    for e in [
        "\"Amadeus \" & (\"Mozart\" meta [a = 1])",
        "(1 meta [a = 1]) + 1",
        "+(1 meta [a = 1])",
        "-(1 meta [a = 1])",
        "(1 meta [a = 1]) as number",
        "(1 meta [a = 1]) ?? 2",
        "null ?? (1 meta [a = 1])",
        "({1} meta [a = 1]) & {2}",
        "([x = 1] meta [a = 1]) & [y = 2]",
        "Text.Upper(\"a\" meta [a = 1])",
        "List.Sum({1 meta [a = 1], 2})",
        "List.Reverse({1, 2} meta [a = 1])",
        "Table.FirstN(#table({\"A\"}, {{1}}) meta [a = 1], 1)",
        "([x = 1] meta [a = 1])[x]",
        "Value.Metadata(1 meta [a = 1])",
    ] {
        meta(&format!("({e})"), "[]");
    }
}

/// Lists and records joined, and the functions that move items without reading them.
#[test]
fn items_moved_keep_their_metadata() {
    let l = format!("{{0, 1 {M}, 2}}");
    for (made, at) in [
        (format!("{l} & {{3}}"), 1),
        (format!("{{3}} & {l}"), 2),
        (format!("List.Skip({l})"), 0),
        (format!("List.Skip({l}, each _ = 0)"), 0),
        (format!("List.FirstN({l}, 2)"), 1),
        (format!("List.LastN({l}, 2)"), 0),
        (format!("List.RemoveLastN({l})"), 1),
        (format!("List.Range({l}, 1)"), 0),
        (format!("List.Reverse({l})"), 1),
        (format!("List.Buffer({l})"), 1),
        (format!("List.Select({l}, each _ > 0)"), 0),
        (format!("List.Repeat({l}, 2)"), 4),
        (format!("List.InsertRange({{8, 9}}, 1, {l})"), 2),
        (format!("List.RemoveRange({l}, 0)"), 0),
        (format!("List.Combine({{{{5}}, {l}}})"), 2),
        (format!("List.Transform({l}, each _)"), 1),
        (format!("List.Transform({{1, 2}}, each _ {M})"), 1),
        (
            format!("List.Generate(() => 1 {M}, each _ < 3, each (_ + 1) {M})"),
            1,
        ),
        (format!("Record.ToList([x = 0, y = 1 {M}])"), 1),
    ] {
        meta(&format!("({made}){{{at}}}"), "[a = 1]");
        // and only that item, for the lists that hold others
        if !made.contains("Transform({1") && !made.contains("Generate") {
            eq(
                &format!("List.Sum(List.Transform({made}, each Record.FieldCount(Value.Metadata(_))))"),
                if made.contains("Repeat") { "2" } else { "1" },
            );
        }
    }
    meta(&format!("List.First({{1 {M}}})"), "[a = 1]");
    meta(&format!("List.Last({{}}, 1 {M})"), "[a = 1]");
    meta(&format!("List.Accumulate({l}, 0, (s, x) => x)"), "[]");
    meta(&format!("List.Accumulate({{}}, 0 {M}, (s, x) => x)"), "[a = 1]");
    let r = format!("[x = 0, y = 1 {M}]");
    for made in [
        format!("{r} & [x = 5]"),
        format!("[y = 5] & {r}"),
        format!("Record.Combine({{[y = 0], {r}}})"),
        format!("Record.RemoveFields({r}, \"x\")"),
        format!("Record.SelectFields({r}, \"y\")"),
        format!("Record.ReorderFields({r}, {{\"y\", \"x\"}})"),
        format!("Record.RenameFields([x = 0, z = 1 {M}], {{\"z\", \"y\"}})"),
        format!("Record.AddField([x = 0], \"y\", 1 {M})"),
        format!("Record.TransformFields({r}, {{\"y\", each _}})"),
        format!("Record.FromList({{0, 1 {M}}}, {{\"x\", \"y\"}})"),
    ] {
        meta(&format!("({made})[y]"), "[a = 1]");
        meta(&format!("({made})[x]?"), "[]");
    }
    // a field written over has the new value's
    meta(&format!("({r} & [y = 2])[y]"), "[]");
    meta(&format!("Record.Field({r}, \"y\")"), "[a = 1]");
    meta(&format!("Record.FieldOrDefault([], \"y\", 1 {M})"), "[a = 1]");
    meta(&format!("Function.Invoke((x) => x, {{1 {M}}})"), "[a = 1]");
}

/// The cells of a table made of described values, read back.
#[test]
fn a_tables_cells_keep_their_metadata() {
    for t in [
        format!("#table({{\"K\", \"V\"}}, {{{{1, 2}}, {{3, 4 {M}}}}})"),
        format!("Table.FromRows({{{{1, 2}}, {{3, 4 {M}}}}}, {{\"K\", \"V\"}})"),
        format!("Table.FromRecords({{[K = 1, V = 2], [V = 4 {M}, K = 3]}})"),
    ] {
        meta(&format!("{t}{{1}}[V]"), "[a = 1]");
        meta(&format!("{t}{{[K = 3]}}[V]"), "[a = 1]");
        meta(&format!("{t}[V]{{1}}"), "[a = 1]");
        meta(&format!("{t}[[V]]{{1}}[V]"), "[a = 1]");
        for other in ["{0}[V]", "{1}[K]", "[V]{0}", "[K]{1}"] {
            meta(&format!("{t}{other}"), "[]");
        }
        eq(&format!("List.Sum({t}[V])"), "6");
        // a step that makes a new table of other cells
        meta(&format!("Table.Transpose({t}){{1}}[Column2]"), "[]");
    }
}

/// The list functions that compare or group the items give those of the list, metadata included.
#[test]
fn items_compared_keep_their_metadata() {
    let l = format!("{{3, 1 {M}, 2, null meta [n = 1]}}");
    for (made, at) in [
        (format!("List.Sort({l})"), 1),
        (format!("List.Sort({l}, Order.Descending)"), 2),
        (format!("List.Sort({l}, each if _ = null then 9 else _)"), 0),
        (
            format!("List.Sort(List.RemoveNulls({l}), (x, y) => Value.Compare(x, y))"),
            0,
        ),
        (format!("List.Distinct({l} & {{1, 1}})"), 1),
        (format!("List.RemoveNulls({l})"), 1),
        (format!("List.RemoveItems({l}, {{3}})"), 0),
        (format!("List.RemoveMatchingItems({l}, {{3}})"), 0),
        (format!("List.Difference({l}, {{3}})"), 0),
        (format!("List.Intersect({{{l}, {{1, 2}}}})"), 0),
        (format!("List.Union({{{{9}}, {l}}})"), 2),
        (format!("List.MinN({l}, 2)"), 0),
        (format!("List.MaxN({l}, 3)"), 2),
        (format!("List.Modes({l})"), 1),
        (format!("List.ReplaceValue({l}, 3, 4, Replacer.ReplaceValue)"), 1),
        (format!("List.ReplaceMatchingItems({l}, {{{{3, 4}}}})"), 1),
        (format!("List.ReplaceMatchingItems({{5}}, {{{{5, 1 {M}}}}})"), 0),
        (format!("List.Zip({{{{7, 8}}, {l}}}){{1}}"), 1),
        (format!("List.Split({l}, 2){{0}}"), 1),
        (format!("List.TransformMany({l}, each {{_}}, (x, y) => y)"), 1),
    ] {
        meta(&format!("({made}){{{at}}}"), "[a = 1]");
    }
    meta(&format!("List.Min({l})"), "[a = 1]");
    meta(&format!("List.Max({{0, 1 {M}}})"), "[a = 1]");
    meta(&format!("List.Mode({{0, 1 {M}, 1}})"), "[a = 1]");
    // a value replaced is the new one
    meta(
        &format!("List.ReplaceValue({l}, 1, 4, Replacer.ReplaceValue){{1}}"),
        "[]",
    );
    eq(&format!("List.Sort({l})"), "{null, 1, 2, 3}");
}

/// The steps that move rows and columns keep the metadata of the cells, which a row function sees.
#[test]
fn a_steps_cells_keep_their_metadata() {
    // K 1 to 4, V twice K, the V of the third row described
    let t = format!(
        "Table.AddColumn(#table({{\"K\"}}, {{{{1}}, {{2}}, {{3}}, {{4}}}}), \"V\", each if [K] = 3 then ([K] * 2) {M} else [K] * 2)"
    );
    let cells = |made: &str| format!("List.Transform({made}, each Record.FieldCount(Value.Metadata(_)))");
    eq(&cells(&format!("{t}[V]")), "{0, 0, 1, 0}");
    for (made, column, row, rows) in [
        (t.clone(), "V", 2, 4),
        (format!("Table.SelectRows({t}, each [K] > 1)"), "V", 1, 3),
        (
            format!("Table.SelectRows({t}, each Value.Metadata([V]) <> [])"),
            "V",
            0,
            1,
        ),
        (format!("Table.Skip({t}, 1)"), "V", 1, 3),
        (format!("Table.LastN({t}, 2)"), "V", 0, 2),
        (format!("Table.RemoveLastN({t}, 1)"), "V", 2, 3),
        (format!("Table.Range({t}, 2, 1)"), "V", 0, 1),
        (format!("Table.ReverseRows({t})"), "V", 1, 4),
        (
            format!("Table.Sort({t}, {{{{\"K\", Order.Descending}}}})"),
            "V",
            1,
            4,
        ),
        (
            format!("Table.Sort({t}, (x, y) => Value.Compare(y[K], x[K]))"),
            "V",
            1,
            4,
        ),
        (format!("Table.Buffer({t})"), "V", 2, 4),
        (format!("Table.RenameColumns({t}, {{\"V\", \"W\"}})"), "W", 2, 4),
        (format!("Table.RemoveColumns({t}, {{\"K\"}})"), "V", 2, 4),
        (format!("Table.SelectColumns({t}, {{\"V\", \"K\"}})"), "V", 2, 4),
        (format!("Table.ReorderColumns({t}, {{\"V\", \"K\"}})"), "V", 2, 4),
        (format!("Table.AddIndexColumn({t}, \"I\")"), "V", 2, 4),
        (format!("Table.AddColumn({t}, \"W\", each [V])"), "W", 2, 4),
        (format!("Table.AddColumn({t}, \"W\", each 1)"), "V", 2, 4),
        (
            format!("Table.TransformColumns({t}, {{\"K\", each _ + 1}})"),
            "V",
            2,
            4,
        ),
        (
            format!("Table.TransformColumns({t}, {{\"V\", each _}})"),
            "V",
            2,
            4,
        ),
        (format!("Table.FromRecords(Table.ToRecords({t}))"), "V", 2, 4),
        (
            format!("Table.FromRows(Table.ToRows({t}), {{\"K\", \"V\"}})"),
            "V",
            2,
            4,
        ),
    ] {
        let want: Vec<&str> = (0..rows).map(|r| if r == row { "1" } else { "0" }).collect();
        eq(
            &cells(&format!("{made}[{column}]")),
            &format!("{{{}}}", want.join(", ")),
        );
    }
    eq(&cells(&format!("Table.Column({t}, \"V\")")), "{0, 0, 1, 0}");
    eq(&cells(&format!("Table.ToColumns({t}){{1}}")), "{0, 0, 1, 0}");
    meta(&format!("Table.First(Table.Skip({t}, 2))[V]"), "[a = 1]");
    meta(&format!("Table.Last(Table.RemoveLastN({t}, 1))[V]"), "[a = 1]");
    // rows compared or put together (Power BI Desktop 2.161.851.0, 2026-12-29, G1042)
    let twice = format!("Table.Combine({{{t}, {t}}})");
    eq(&cells(&format!("{twice}[V]")), "{0, 0, 1, 0, 0, 0, 1, 0}");
    eq(
        &cells(&format!(
            "Table.Combine({{Table.Skip({t}, 2), {t}}}, {{\"V\", \"K\"}})[V]"
        )),
        "{1, 0, 0, 0, 1, 0}",
    );
    eq(&cells(&format!("Table.Distinct({twice})[V]")), "{0, 0, 1, 0}");
    eq(
        &cells(&format!("Table.Distinct({twice}, {{\"K\"}})[V]")),
        "{0, 0, 1, 0}",
    );
    let groups = format!(
        "Table.Group({twice}, {{\"V\"}}, {{{{\"Rows\", each _}}, {{\"First\", each List.First([V])}}, {{\"Sum\", each List.Sum([V])}}}})"
    );
    eq(&cells(&format!("{groups}[V]")), "{0, 0, 1, 0}");
    eq(&cells(&format!("{groups}[First]")), "{0, 0, 1, 0}");
    eq(&cells(&format!("{groups}[Sum]")), "{0, 0, 0, 0}");
    eq(&cells(&format!("{groups}{{2}}[Rows][V]")), "{1, 1}");
    // a cell computed again is a new value
    eq(
        &cells(&format!("Table.TransformColumns({t}, {{\"V\", each _ + 1}})[V]")),
        "{0, 0, 0, 0}",
    );
}

/// The documentation of a custom function, written and read as *Adding function documentation*
/// (learn.microsoft.com/power-query/handling-documentation) says: in the metadata of its type and of
/// its parameters' types.
#[test]
fn a_functions_type_keeps_its_documentation() {
    let of = |rest: &str| {
        format!(
            "let F = (x as text, optional n as number) as text => x & \"!\",
                 T = type function (
                     x as (type text meta [Documentation.FieldCaption = \"Name\", Documentation.AllowedValues = {{\"a\", \"b\"}}]),
                     optional n as number) as text meta [Documentation.Name = \"Greet\"],
                 G = Value.ReplaceType(F, T)
             in {rest}"
        )
    };
    eq(
        &of("Value.Metadata(Value.Type(G))[Documentation.Name]"),
        "\"Greet\"",
    );
    eq(
        &of("Value.Metadata(Type.FunctionParameters(Value.Type(G))[x])[Documentation.FieldCaption]"),
        "\"Name\"",
    );
    eq(&of("Value.Metadata(Value.Type(F))"), "[]");
    // Microsoft's page writes the parameters so; a return type may be any type too
    let full =
        "type function (a as {number}, optional b as [x = text], c) as table [Z = (type text meta [z = 1])]";
    eq(
        &format!("Type.Is(Type.FunctionParameters({full})[a], type list)"),
        "true",
    );
    eq(&format!("Type.FunctionRequiredParameters({full})"), "2");
    meta(
        &format!("Type.TableColumn(Type.FunctionReturn({full}), \"Z\")"),
        "[z = 1]",
    );
    // it is called, and is a function, as before
    eq(&of("G(\"a\")"), "\"a!\"");
    eq(&of("G is function"), "true");
    eq(&of("List.Transform({\"a\", \"b\"}, G)"), "{\"a!\", \"b!\"}");
    eq(&of("Type.FunctionRequiredParameters(Value.Type(G))"), "1");
    // a type inside another
    let x = "(type text meta [x = 1])";
    meta(
        &format!("Type.TableColumn(type table [A = {x}], \"A\")"),
        "[x = 1]",
    );
    meta(&format!("Type.ListItem(type {{{x}}})"), "[x = 1]");
    meta(&format!("Type.RecordFields(type [A = {x}])[A][Type]"), "[x = 1]");
    eq(&format!("Type.ListItem(type {{{x}}}) = type text"), "true");
    // a type made by a function from others
    meta(
        &format!("Type.RecordFields(Type.ForRecord([A = [Type = {x}, Optional = false]], false))[A][Type]"),
        "[x = 1]",
    );
    let made = format!("Type.ForFunction([ReturnType = {x}, Parameters = [p = {x}, q = type number]], 1)");
    meta(&format!("Type.FunctionReturn({made})"), "[x = 1]");
    meta(&format!("Type.FunctionParameters({made})[p]"), "[x = 1]");
    eq(&format!("Type.FunctionRequiredParameters({made})"), "1");
}

/// Values with metadata reach the functions, the row functions and the load as plain ones.
#[test]
fn metadata_changes_no_other_answer() {
    eq(
        "let P = 2 meta [IsParameterQuery = true, Type = \"Number\"], T = #table({\"A\"}, {{1}, {2}, {3}})
         in Table.AddColumn(Table.SelectRows(T, each [A] >= P), \"B\", each [A] * P meta [x = 1])[B]",
        "{4, 6}",
    );
    eq("List.Sort({3 meta [a = 1], 1, 2 meta [b = 1]})", "{1, 2, 3}");
    eq("List.RemoveNulls({null meta [a = 1], 1})", "{1}");
    eq(
        "Table.Group(#table({\"K\", \"V\"}, {{\"x\" meta [a = 1], 1}, {\"x\", 2 meta [a = 1]}}), {\"K\"}, {{\"S\", each List.Sum([V])}})",
        "#table({\"K\", \"S\"}, {{\"x\", 3}})",
    );
    eq("List.FirstN({1, 2, 3}, 2 meta [a = 1])", "{1, 2}");
    eq("List.Transform({\"a\"}, Text.Upper meta [a = 1])", "{\"A\"}");
    let limits = Limits::default();
    let table = |m: &str| load_m(m, &limits).unwrap();
    let plain = "#table({\"A\", \"B\"}, {{1, \"x\"}, {2, null}})";
    let described =
        "#table({\"A\", \"B\"}, {{1 meta [a = 1], \"x\" meta [b = 1]}, {2, null meta [c = 1]}}) meta [t = 1]";
    assert_eq!(table(plain), table(described));
    // the first rows of a step under one with metadata, whose metadata is read after
    eq(
        "let T = #table({\"A\"}, {{1}, {2}, {3}}) meta [t = 1], U = T, F = Table.FirstN(U, 5) in {Table.RowCount(F), Value.Metadata(U)}",
        "{3, [t = 1]}",
    );
}

/// Metadata put on metadata, over and over, is dropped without filling the stack: here a small one.
#[test]
fn deep_metadata_is_dropped_without_overflow() {
    use super::value::Value;
    let chain = || {
        let mut plain = Value::Null;
        let mut in_lists = Value::Null;
        for _ in 0..50_000 {
            let meta = Value::record(vec![("last", plain)]).gathered();
            plain = Value::num(1.0).with_metadata(meta);
            let item = Value::num(1.0).with_metadata(Value::record(vec![("last", in_lists)]).gathered());
            in_lists = Value::list(vec![item]).gathered();
        }
        (plain, in_lists)
    };
    let dropped = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || drop(chain()))
        .unwrap()
        .join();
    assert!(dropped.is_ok());
}
