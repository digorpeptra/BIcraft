//! The library functions of G108's fourth lot (2026-12-01): `Cube.*` over BIcraft's cube view of
//! a table, `Table.Profile`, the partition functions, the view error and view function helpers,
//! `Binary.View`, `Value.Lineage` and the other traits, `Variable.*`. Cases are the behaviours
//! the functions' public reference pages describe, BIcraft's reading where they describe none,
//! and hostile inputs; none was compared with Desktop.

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

const SALES: &str = "#table({\"Region\", \"City\", \"Year\", \"Amount\", \"Qty\"}, {\
{\"North\", \"Oslo\", 2024, 10, 1}, {\"North\", \"Bergen\", 2024, 20, 2}, \
{\"South\", \"Rome\", 2024, 5, 3}, {\"North\", \"Oslo\", 2025, 30, null}, \
{\"South\", \"Rome\", 2025, 7, 4}})";

#[test]
fn a_table_is_a_cube_of_its_columns_and_number_measures() {
    // each column is a dimension of one attribute; the number columns are measures
    eq(
        &format!("Cube.Dimensions({SALES})[Name]"),
        "{\"Region\", \"City\", \"Year\", \"Amount\", \"Qty\"}",
    );
    eq(&format!("Cube.Dimensions({SALES})[Id]{{0}}"), "\"[Region]\"");
    eq(
        &format!("Cube.Dimensions({SALES}){{[Name = \"Region\"]}}[Data]"),
        "#table({\"Region\"}, {{\"North\"}, {\"South\"}})",
    );
    eq(
        &format!("Cube.Measures({SALES})[Id]"),
        "{\"[Measures].[Year]\", \"[Measures].[Amount]\", \"[Measures].[Qty]\"}",
    );
    // a measure is a function of a table of facts
    eq(&format!("Cube.Measures({SALES}){{1}}[Data]({SALES})"), "72");
    // no parameters, properties or member identities in the view
    eq(&format!("Table.RowCount(Cube.Parameters({SALES}))"), "0");
    eq(
        &format!("Table.ColumnNames(Cube.Properties({SALES}))"),
        "{\"Id\", \"Name\", \"Data\"}",
    );
    eq(&format!("Table.RowCount(Cube.MeasureProperties({SALES}))"), "0");
    eq("Cube.AttributeMemberId(\"Oslo\")", "null");
    eq("Cube.AttributeMemberProperty(\"Oslo\", \"Key\")", "null");
    eq("Cube.MeasureProperty(each 1, \"FormatString\")", "null");
    eq("Cube.PropertyKey([Id = 1])", "null");
    eq(
        &format!("Cube.DisplayFolders({SALES})[Kind]"),
        "{\"Dimension\", \"Dimension\", \"Dimension\", \"Dimension\", \"Dimension\", \"Measure\", \"Measure\", \"Measure\"}",
    );
    fails("Cube.Measures(1)");
}

#[test]
fn cube_views_group_by_expanded_attributes_and_aggregate_measures() {
    let by_region = format!(
        "Cube.AddMeasureColumn(Cube.AddAndExpandDimensionColumn({SALES}, \"[Region]\", \
         {{\"[Region].[Region].[Region]\"}}, {{\"Region\"}}), \"Total\", \"[Measures].[Amount]\")"
    );
    eq(
        &by_region,
        "#table({\"Region\", \"Total\"}, {{\"North\", 60}, {\"South\", 12}})",
    );
    // a second attribute refines the rows; the measure follows
    let by_city = format!("Cube.AddAndExpandDimensionColumn({by_region}, \"City\", {{\"City\"}}, \"Town\")");
    eq(
        &by_city,
        "#table({\"Region\", \"Total\", \"Town\"}, {{\"North\", 40, \"Oslo\"}, {\"North\", 20, \"Bergen\"}, {\"South\", 12, \"Rome\"}})",
    );
    // collapsing an attribute aggregates again; removing the last one leaves the grand total
    eq(
        &format!("Cube.CollapseAndRemoveColumns({by_city}, {{\"Town\"}})"),
        &by_region,
    );
    eq(
        &format!("Cube.CollapseAndRemoveColumns({by_region}, {{\"Region\"}})"),
        "#table({\"Total\"}, {{72}})",
    );
    // any function of a table of facts is a measure; a dimension may be given by its table
    eq(
        &format!("Cube.AddMeasureColumn({by_region}, \"Lines\", each Table.RowCount(_))[Lines]"),
        "{3, 2}",
    );
    eq(
        &format!(
            "Cube.AddAndExpandDimensionColumn({SALES}, Cube.Dimensions({SALES}){{2}}[Data], {{\"Year\"}})"
        ),
        "#table({\"Year\"}, {{2024}, {2025}})",
    );
    // the measure ignores nulls; a column of other kinds is no measure
    eq(
        &format!("Cube.AddMeasureColumn({SALES}, \"Q\", \"Qty\")"),
        "#table({\"Q\"}, {{10}})",
    );
    fails(&format!("Cube.AddMeasureColumn({SALES}, \"C\", \"City\")"));
    fails(&format!(
        "Cube.AddAndExpandDimensionColumn({SALES}, \"[Nowhere]\", {{\"X\"}})"
    ));
    fails(&format!(
        "Cube.AddAndExpandDimensionColumn({SALES}, \"Region\", {{\"City\"}})"
    ));
    fails(&format!(
        "Cube.AddAndExpandDimensionColumn({SALES}, \"Region\", {{\"Region\"}}, {{\"A\", \"B\"}})"
    ));
    fails(&format!(
        "Cube.CollapseAndRemoveColumns({by_region}, {{\"Nope\"}})"
    ));
    // any other table function gives a plain table: the cube view starts again from its rows
    eq(
        &format!("Cube.Dimensions(Table.SelectRows({by_region}, each true))[Name]"),
        "{\"Region\", \"Total\"}",
    );
}

#[test]
fn cube_transform_applies_the_cube_functions_in_turn() {
    // the shape an analytical connector's navigation steps take
    eq(
        &format!(
            "Cube.Transform({SALES}, {{\
             {{Cube.AddAndExpandDimensionColumn, \"[Year]\", {{\"[Year].[Year].[Year]\"}}, {{\"Year\"}}}}, \
             {{Cube.AddMeasureColumn, \"Amount\", \"[Measures].[Amount]\"}}}})"
        ),
        "#table({\"Year\", \"Amount\"}, {{2024, 35}, {2025, 37}})",
    );
    eq(&format!("Cube.Transform({SALES}, {{}})"), SALES);
    fails(&format!("Cube.Transform({SALES}, {{{{}}}})"));
    fails(&format!("Cube.Transform({SALES}, {{{{(c) => 1}}}})"));
    // dimensions from a table of names and attribute tables
    let dims = "#table({\"Name\", \"Data\"}, {{\"Place\", #table({\"Region\", \"City\"}, {})}})";
    let replaced = format!("Cube.ReplaceDimensions({SALES}, {dims})");
    eq(&format!("Cube.Dimensions({replaced})[Id]"), "{\"[Place]\"}");
    eq(
        &format!(
            "Cube.AddAndExpandDimensionColumn({replaced}, \"Place\", {{\"[Place].[City]\", \"Region\"}})"
        ),
        "#table({\"[Place].[City]\", \"Region\"}, {{\"Oslo\", \"North\"}, {\"Bergen\", \"North\"}, {\"Rome\", \"South\"}})",
    );
    fails(&format!(
        "Cube.ReplaceDimensions({SALES}, #table({{\"Name\", \"Data\"}}, {{{{\"X\", #table({{\"Nope\"}}, {{}})}}}}))"
    ));
    // parameters are functions called with their arguments; the view names none
    eq(
        &format!("Cube.ApplyParameter({SALES}, (n) => Table.FirstN({SALES}, n), {{2}})[City]"),
        "{\"Oslo\", \"Bergen\"}",
    );
    fails(&format!("Cube.ApplyParameter({SALES}, \"[Year]\", {{2024}})"));
    fails(&format!("Cube.ApplyParameter({SALES}, () => 1)"));
}

#[test]
fn table_profile_gives_statistics_per_column() {
    let p = format!("Table.Profile({SALES})");
    eq(
        &format!("Table.ColumnNames({p})"),
        "{\"Column\", \"Min\", \"Max\", \"Average\", \"StandardDeviation\", \"Count\", \"NullCount\", \"DistinctCount\"}",
    );
    let row = |c: &str| format!("{p}{{[Column = \"{c}\"]}}");
    eq(&format!("{}[Min]", row("Amount")), "5");
    eq(&format!("{}[Max]", row("Amount")), "30");
    eq(&format!("{}[Average]", row("Amount")), "14.4");
    eq(
        &format!("Number.Round({}[StandardDeviation], 6)", row("Amount")),
        "Number.Round(Number.Sqrt(((10-14.4)*(10-14.4) + (20-14.4)*(20-14.4) + (5-14.4)*(5-14.4) + (30-14.4)*(30-14.4) + (7-14.4)*(7-14.4)) / 4), 6)",
    );
    eq(&format!("{}[Count]", row("Qty")), "5");
    eq(&format!("{}[NullCount]", row("Qty")), "1");
    eq(&format!("{}[Average]", row("Qty")), "2.5");
    // texts order but do not average; distinct values counted once
    eq(&format!("{}[Min]", row("City")), "\"Bergen\"");
    eq(&format!("{}[Max]", row("City")), "\"Rome\"");
    eq(&format!("{}[Average]", row("City")), "null");
    eq(&format!("{}[DistinctCount]", row("City")), "3");
    // mixed kinds have no minimum; one value has no deviation; an empty table profiles
    let mixed = "Table.Profile(#table({\"M\"}, {{1}, {\"a\"}, {null}})){0}";
    eq(&format!("{mixed}[Min]"), "null");
    eq(&format!("{mixed}[DistinctCount]"), "3");
    eq(
        "Table.Profile(#table({\"N\"}, {{4}})){0}[StandardDeviation]",
        "null",
    );
    eq("Table.Profile(#table({\"N\"}, {})){0}[Count]", "0");
    // additional aggregates: applied when the type check of the column's type holds
    let t = "#table(type table [N = number, T = text], {{1, \"a\"}, {3, \"b\"}})";
    eq(
        &format!("Table.Profile({t}, {{{{\"Median\", each Type.Is(_, type number), List.Median}}}})[Median]"),
        "{2, null}",
    );
    fails(&format!("Table.Profile({t}, {{{{\"Median\", List.Median}}}})"));
    fails("Table.Profile(#table({\"E\"}, {{error \"bad\"}}))");
}

#[test]
fn partition_keys_follow_the_table() {
    let t = "#table({\"Y\", \"M\", \"V\"}, {{2024, 1, \"a\"}, {2024, 2, \"b\"}, {2025, 1, \"c\"}, {2024, 1, \"d\"}})";
    eq(&format!("Table.PartitionKey({t})"), "null");
    let keyed = format!("Table.ReplacePartitionKey({t}, {{\"Y\", \"M\"}})");
    eq(&format!("Table.PartitionKey({keyed})"), "{\"Y\", \"M\"}");
    eq(
        &format!("Type.TablePartitionKey(Value.Type({keyed}))"),
        "{\"Y\", \"M\"}",
    );
    eq(
        &format!("Table.PartitionValues({keyed})"),
        "#table({\"Y\", \"M\"}, {{2024, 1}, {2024, 2}, {2025, 1}})",
    );
    // rows picked from a keyed table keep the key; a new table has none
    eq(
        &format!("Table.PartitionKey(Table.FirstN({keyed}, 2))"),
        "{\"Y\", \"M\"}",
    );
    eq(
        &format!("Table.PartitionKey(Table.AddColumn({keyed}, \"X\", each 1))"),
        "null",
    );
    eq(
        &format!("Table.PartitionKey(Table.ReplacePartitionKey({keyed}, null))"),
        "null",
    );
    // a table without a key is one partition
    eq(&format!("Table.RowCount(Table.PartitionValues({t}))"), "1");
    fails(&format!("Table.ReplacePartitionKey({t}, {{\"Nope\"}})"));
    fails(&format!("Table.ReplacePartitionKey({t}, {{1}})"));
}

#[test]
fn from_partitions_adds_each_partition_value_as_a_column() {
    // the reference page's example
    let foo = "#table({\"Foo\"}, {{\"Bar\"}})";
    let days = |a: u32, b: u32| format!("Table.FromPartitions(\"Day\", {{{{{a}, {foo}}}, {{{b}, {foo}}}}})");
    let months = format!(
        "Table.FromPartitions(\"Month\", {{{{\"Jan\", {}}}, {{\"Feb\", {}}}}})",
        days(1, 2),
        days(3, 4)
    );
    let years = format!("Table.FromPartitions(\"Year\", {{{{1994, {months}}}}})");
    eq(
        &years,
        "Table.FromRecords({[Foo = \"Bar\", Day = 1, Month = \"Jan\", Year = 1994], \
         [Foo = \"Bar\", Day = 2, Month = \"Jan\", Year = 1994], \
         [Foo = \"Bar\", Day = 3, Month = \"Feb\", Year = 1994], \
         [Foo = \"Bar\", Day = 4, Month = \"Feb\", Year = 1994]})",
    );
    eq(
        &format!("Table.PartitionKey({years})"),
        "{\"Year\", \"Month\", \"Day\"}",
    );
    // the column's type, and the columns of parts that differ
    eq(
        "Table.Schema(Table.FromPartitions(\"P\", {{1, #table({\"A\"}, {{1}})}}, Int64.Type))[Kind]",
        "{\"any\", \"number\"}",
    );
    eq(
        "Table.Schema(Table.FromPartitions(\"P\", {{1, #table({\"A\"}, {{1}})}}))[Kind]",
        "{\"any\", \"any\"}",
    );
    eq(
        "Table.FromPartitions(\"P\", {{1, #table({\"A\"}, {{1}})}, {2, #table({\"B\"}, {{2}})}})",
        "#table({\"A\", \"B\", \"P\"}, {{1, null, 1}, {null, 2, 2}})",
    );
    fails("Table.FromPartitions(\"P\", {{1}})");
    fails("Table.FromPartitions(\"A\", {{1, #table({\"A\"}, {{1}})}})");
}

#[test]
fn view_errors_are_raised_instead_of_falling_back() {
    let t = "#table({\"A\"}, {{1}, {2}})";
    // a failing handler falls back to the table...
    eq(
        &format!("Table.RowCount(Table.View({t}, [GetRows = () => error \"no\"]))"),
        "2",
    );
    // ...but not when its error comes from Table.ViewError
    let raised = format!(
        "Table.View({t}, [GetRows = () => error Table.ViewError(Error.Record(\"Custom\", \"stop\"))])"
    );
    eq(
        &format!("(try Table.RowCount({raised}))[Error][Message]"),
        "\"stop\"",
    );
    eq(
        &format!("(try Table.RowCount({raised}))[Error][Reason]"),
        "\"Custom\"",
    );
    // the record keeps its fields
    eq(
        "Table.ViewError([Reason = \"R\", Message = \"M\", Detail = null])",
        "[Reason = \"R\", Message = \"M\", Detail = null]",
    );
    eq("Value.ViewError([Reason = \"R\"])[Reason]", "\"R\"");
    eq("Binary.ViewError([Reason = \"R\"])[Reason]", "\"R\"");
    fails("Table.ViewError(1)");
    // the view functions are the functions themselves
    eq("Value.ViewFunction((x) => x * 2)(4)", "8");
    eq("Binary.ViewFunction((x) => x * 2)(4)", "8");
}

#[test]
fn binary_views_read_get_stream() {
    // the reference page's example
    eq(
        "Binary.View(null, [GetLength = () => 12, GetStream = () => Text.ToBinary(\"hello world!\")])",
        "Text.ToBinary(\"hello world!\")",
    );
    let b = "Text.ToBinary(\"abc\")";
    eq(&format!("Binary.View({b}, [])"), b);
    eq(&format!("Binary.View({b}, [GetStream = () => error \"no\"])"), b);
    fails("Binary.View(null, [])");
    fails("Binary.View(null, [GetStream = () => 1])");
    fails(&format!(
        "Binary.View({b}, [GetStream = () => error Binary.ViewError([Reason = \"X\", Message = \"m\"])])"
    ));
}

#[test]
fn values_carry_no_lineage_traits_versions_or_variables() {
    eq("Value.Lineage(1)", "null");
    eq("Value.VersionIdentity(#table({}, {}))", "null");
    eq("Table.RowCount(Value.Traits(\"a\"))", "0");
    fails("Variable.Value(\"Region\")");
    eq("Variable.ValueOrDefault(\"Region\", \"North\")", "\"North\"");
    eq("Variable.ValueOrDefault(\"Region\")", "null");
    fails("Variable.Value(1)");
}

/// Hostile inputs: deep cube transforms and large profiles stay bounded by the evaluation limits
/// and never panic.
#[test]
fn cube_and_profile_inputs_stay_bounded() {
    let deep = format!(
        "List.Accumulate({{1..200}}, {SALES}, (c, _) => Cube.Transform(c, {{{{Cube.CollapseAndRemoveColumns, {{}}}}}}))"
    );
    eq(&format!("Table.RowCount({deep})"), "0");
    let wide = "Table.Profile(Table.FromColumns(List.Transform({1..50}, each {1..200})))";
    eq(&format!("Table.RowCount({wide})"), "50");
    fails(&format!(
        "Cube.AddMeasureColumn({SALES}, \"E\", each error \"x\")[E]{{0}}"
    ));
}

#[test]
fn fuzzy_cluster_columns_hold_each_values_representative() {
    // the reference page's example
    let t = "Table.FromRecords({[EmployeeID = 1, Location = \"Seattle\"], [EmployeeID = 2, Location = \"seattl\"], \
             [EmployeeID = 3, Location = \"Vancouver\"], [EmployeeID = 4, Location = \"Seatle\"], \
             [EmployeeID = 5, Location = \"vancover\"], [EmployeeID = 6, Location = \"Seattle\"], \
             [EmployeeID = 7, Location = \"Vancouver\"]}, type table [EmployeeID = nullable number, Location = nullable text])";
    let c = format!(
        "Table.AddFuzzyClusterColumn({t}, \"Location\", \"Location_Cleaned\", [IgnoreCase = true, IgnoreSpace = true])"
    );
    eq(
        &format!("{c}[Location_Cleaned]"),
        "{\"Seattle\", \"Seattle\", \"Vancouver\", \"Seattle\", \"Vancouver\", \"Seattle\", \"Vancouver\"}",
    );
    eq(
        &format!("Table.ColumnNames({c})"),
        "{\"EmployeeID\", \"Location\", \"Location_Cleaned\"}",
    );
    // a similarity column scores each value against its representative; null stays null
    let s = "Table.AddFuzzyClusterColumn(#table({\"K\"}, {{\"abc\"}, {null}, {\"abc\"}}), \"K\", \"C\", [SimilarityColumnName = \"S\"])";
    eq(&format!("{s}[S]"), "{1, null, 1}");
    eq(&format!("{s}[C]"), "{\"abc\", null, \"abc\"}");
    fails("Table.AddFuzzyClusterColumn(#table({\"K\"}, {{1}}), \"K\", \"C\")");
    fails("Table.AddFuzzyClusterColumn(#table({\"K\"}, {{\"a\"}}), \"Nope\", \"C\")");
}

#[test]
fn invoke_after_calls_the_function_without_waiting() {
    eq("Function.InvokeAfter(() => 42, #duration(0, 0, 0, 5))", "42");
    fails("Function.InvokeAfter(() => 42, #duration(0, 0, 0, -1))");
    fails("Function.InvokeAfter(() => 42, 5)");
}
