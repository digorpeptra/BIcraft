//! The library functions of G108's fifth lot (2026-12-02): expression trees
//! (`RowExpression.*`, `ItemExpression.*`, `Value.Expression`), Well-Known Text
//! (`Geography.*`, `Geometry.*`, the point constructors), `Text.InferNumberType`,
//! `Binary.InferContentType`, `Function.ScalarVector`, `Function.IsDataSource`, the
//! error-context and version helpers, `Diagnostics.*` and the ordinal comparers as catalogue
//! functions. Cases are the behaviours the functions' public reference pages describe, BIcraft's
//! reading where they describe none, and hostile inputs; none was compared with Desktop.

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
fn row_expressions_are_trees_of_the_function_body() {
    // a column compared with a constant: the column node is RowExpression.Column's
    eq(
        "RowExpression.From(each [Qty] > 5)",
        "[Kind = \"Binary\", Operator = \"GreaterThan\", Left = RowExpression.Column(\"Qty\"), \
         Right = [Kind = \"Constant\", Value = 5]]",
    );
    eq(
        "RowExpression.Column(\"Qty\")",
        "[Kind = \"FieldAccess\", Expression = RowExpression.Row, MemberName = \"Qty\"]",
    );
    // a part without the parameter is evaluated in the function's environment
    eq(
        "let limit = 2 * 5, f = (r) => r[Qty] <= limit in RowExpression.From(f)[Right]",
        "[Kind = \"Constant\", Value = 10]",
    );
    // calls, if, unary operators
    let call = "RowExpression.From(each Text.Upper([Name]) = \"A\")[Left]";
    eq(&format!("{call}[Kind]"), "\"Invocation\"");
    eq(&format!("{call}[Function][Kind]"), "\"Constant\"");
    eq(&format!("{call}[Function][Value](\"b\")"), "\"B\"");
    eq(&format!("{call}[Arguments]"), "{RowExpression.Column(\"Name\")}");
    eq(
        "RowExpression.From(each if not [Flag] then 1 else -[N])",
        "[Kind = \"If\", Condition = [Kind = \"Unary\", Operator = \"Not\", Expression = \
         RowExpression.Column(\"Flag\")], TrueCase = [Kind = \"Constant\", Value = 1], \
         FalseCase = [Kind = \"Unary\", Operator = \"Negative\", Expression = \
         RowExpression.Column(\"N\")]]",
    );
    eq(
        "RowExpression.From(each [A] & [B] and [C] <> null)[Operator]",
        "\"And\"",
    );
    // item expressions name the item the same way
    eq(
        "ItemExpression.From(each _ <> null)",
        "[Kind = \"Binary\", Operator = \"NotEquals\", Left = ItemExpression.Item, Right = \
         [Kind = \"Constant\", Value = null]]",
    );
    eq(
        "ItemExpression.From(each _{0})",
        "[Kind = \"ElementAccess\", Collection = ItemExpression.Item, Key = [Kind = \
         \"Constant\", Value = 0]]",
    );
    // a value is its own constant expression
    eq("Value.Expression(42)", "[Kind = \"Constant\", Value = 42]");
}

#[test]
fn row_expressions_refuse_what_has_no_tree() {
    // a library function's body cannot be read; two parameters are not a row function
    fails("RowExpression.From(Text.Upper)");
    fails("RowExpression.From((a, b) => a)");
    fails("ItemExpression.From(() => 1)");
    // the parameter used in a let, a list, a record or an optional access has no tree
    fails("RowExpression.From(each let x = [A] in x)");
    fails("RowExpression.From(each {[A]})");
    fails("RowExpression.From(each [A]?)");
    fails("RowExpression.From(1)");
    fails("RowExpression.Column(1)");
    // an error in a part without the parameter is raised
    fails("RowExpression.From(each [A] = (error \"boom\"))");
    // a deeply nested body ends with an error, not a stack overflow
    let deep = format!(
        "RowExpression.From(each {}[A]{})",
        "(".repeat(300),
        ")".repeat(300)
    );
    let deep_sum = format!("RowExpression.From(each [A]{})", " + [A]".repeat(400));
    for e in [deep, deep_sum] {
        let src = format!("#table({{\"OK\"}}, {{{{try {e} otherwise 0}}}})");
        let _ = load_m_with(&src, &SourceOptions::default());
    }
}

#[test]
fn well_known_text_reads_and_writes_shapes() {
    // the reference's point shape
    eq(
        "Geography.FromWellKnownText(\"POINT (-122.335 47.608)\")",
        "[Kind = \"POINT\", Longitude = -122.335, Latitude = 47.608]",
    );
    eq(
        "Geometry.FromWellKnownText(\"point(1 2 3 4)\")",
        "[Kind = \"POINT\", X = 1, Y = 2, Z = 3, M = 4]",
    );
    eq(
        "Geometry.FromWellKnownText(\"POINT M (1 2 9)\")",
        "[Kind = \"POINT\", X = 1, Y = 2, M = 9]",
    );
    eq(
        "Geometry.FromWellKnownText(\"LINESTRING (0 0, 1 1.5)\")[Points]{1}",
        "[Kind = \"POINT\", X = 1, Y = 1.5]",
    );
    eq(
        "List.Count(Geometry.FromWellKnownText(\"POLYGON ((0 0, 4 0, 4 4, 0 0), (1 1, 2 1, 1 2, 1 1))\")[Rings])",
        "2",
    );
    eq(
        "Geometry.FromWellKnownText(\"MULTIPOINT (1 2, (3 4))\")[Components]{1}[Y]",
        "4",
    );
    eq(
        "Geometry.FromWellKnownText(\"GEOMETRYCOLLECTION (POINT (1 2), LINESTRING EMPTY)\")[Components]{1}",
        "[Kind = \"LINESTRING\", Points = {}]",
    );
    eq(
        "Geometry.FromWellKnownText(\"POINT EMPTY\")",
        "[Kind = \"POINT\"]",
    );
    eq(
        "Geography.FromWellKnownText(\"SRID=4326;POINT (1 2)\")[SRID]",
        "4326",
    );
    eq("Geography.FromWellKnownText(null)", "null");
    // writing gives text that reads back to the same record
    for wkt in [
        "POINT (1 2)",
        "POINT (1.5 -2 3 4)",
        "POINT M (1 2 9)",
        "LINESTRING (0 0, 1 1)",
        "LINESTRING M (0 0 5, 1 1 6)",
        "POLYGON ((0 0, 4 0, 4 4, 0 0))",
        "MULTIPOINT ((1 2), (3 4))",
        "MULTILINESTRING ((0 0, 1 1), (2 2, 3 3))",
        "MULTIPOLYGON (((0 0, 1 0, 1 1, 0 0)), ((5 5, 6 5, 6 6, 5 5)))",
        "GEOMETRYCOLLECTION (POINT (1 2), LINESTRING (0 0, 1 1))",
        "MULTIPOINT EMPTY",
        "POINT EMPTY",
    ] {
        eq(
            &format!("Geometry.ToWellKnownText(Geometry.FromWellKnownText(\"{wkt}\"))"),
            &format!("\"{wkt}\""),
        );
    }
    eq(
        "Geography.ToWellKnownText(GeographyPoint.From(-122.3, 47.6))",
        "\"POINT (-122.3 47.6)\"",
    );
    // the SRID prefix is written unless omitted
    eq(
        "Geography.ToWellKnownText(GeographyPoint.From(1, 2, null, null, 4326))",
        "\"SRID=4326;POINT (1 2)\"",
    );
    eq(
        "Geography.ToWellKnownText(GeographyPoint.From(1, 2, null, null, 4326), true)",
        "\"POINT (1 2)\"",
    );
    eq(
        "GeometryPoint.From(1, 2, 3)",
        "[Kind = \"POINT\", X = 1, Y = 2, Z = 3]",
    );
    eq("Geometry.ToWellKnownText(null)", "null");
}

#[test]
fn well_known_text_refuses_hostile_input() {
    for bad in [
        "",
        "POINT",
        "POINT (1)",
        "POINT (1 2 3 4 5)",
        "POINT (1 2",
        "POINT (1 2) extra",
        "CIRCLE (1 2)",
        "POINT (1e999 2)",
        "POINT (a b)",
        "POINT (1 2) ; DROP",
        "LINESTRING (0 0,, 1 1)",
        "SRID=x;POINT (1 2)",
        "SRID=4326 POINT (1 2)",
        "POINT Z (1 2)",
    ] {
        fails(&format!("Geometry.FromWellKnownText(\"{bad}\")"));
    }
    // deep collections end with an error
    let deep = format!(
        "{}POINT (1 2){}",
        "GEOMETRYCOLLECTION (".repeat(200),
        ")".repeat(200)
    );
    fails(&format!("Geometry.FromWellKnownText(\"{deep}\")"));
    // records without the needed fields, non-finite or wrong-typed coordinates
    fails("Geometry.ToWellKnownText([Kind = \"POINT\", X = 1])");
    fails("Geometry.ToWellKnownText([X = 1, Y = 2])");
    fails("Geometry.ToWellKnownText([Kind = \"LINESTRING\"])");
    fails("Geometry.ToWellKnownText([Kind = \"POINT\", X = \"1\", Y = 2])");
    fails("Geometry.ToWellKnownText([Kind = \"POINT\", X = #infinity, Y = 2])");
    fails("Geometry.ToWellKnownText([Kind = \"HEXAGON\"])");
    fails("Geometry.ToWellKnownText([Kind = \"POINT\", X = 1, Y = 2], 1)");
    fails("GeometryPoint.From(#nan, 1)");
    fails("GeographyPoint.From(1, 2, null, null, 1.5)");
    fails("GeographyPoint.From(\"1\", 2)");
}

#[test]
fn text_infer_number_type_names_the_number_type() {
    eq("Type.Is(Text.InferNumberType(\"42\"), Int64.Type)", "true");
    eq(
        "Table.Schema(#table(type table [A = Text.InferNumberType(\"42\")], {}))[TypeName]{0}",
        "\"Int64.Type\"",
    );
    eq(
        "Table.Schema(#table(type table [A = Text.InferNumberType(\"4.5\")], {}))[TypeName]{0}",
        "\"Double.Type\"",
    );
    eq(
        "Table.Schema(#table(type table [A = Text.InferNumberType(\"1e3\")], {}))[TypeName]{0}",
        "\"Double.Type\"",
    );
    eq(
        "Table.Schema(#table(type table [A = Text.InferNumberType(\"12%\")], {}))[TypeName]{0}",
        "\"Percentage.Type\"",
    );
    // the culture's decimal separator
    eq(
        "Table.Schema(#table(type table [A = Text.InferNumberType(\"4,5\", \"fr-FR\")], {}))[TypeName]{0}",
        "\"Double.Type\"",
    );
    // beyond 64 bits a whole number is a double
    eq(
        "Table.Schema(#table(type table [A = Text.InferNumberType(\"99999999999999999999\")], {}))[TypeName]{0}",
        "\"Double.Type\"",
    );
    eq(
        "(try Text.InferNumberType(\"abc\"))[Error][Reason]",
        "\"DataFormat.Error\"",
    );
    fails("Text.InferNumberType(\"\")");
    fails("Text.InferNumberType(1)");
}

#[test]
fn binary_infer_content_type_recognises_formats_and_delimiters() {
    let of = |text: &str| format!("Binary.InferContentType(Text.ToBinary({text}))");
    eq(
        &format!("{}[Content.Type]", of("\"a,b,c#(lf)1,2,3#(lf)4,5,6\"")),
        "\"text/csv\"",
    );
    eq(
        &format!("{}[Csv.PotentialDelimiter]", of("\"a,b,c#(lf)1,2,3#(lf)4,5,6\"")),
        "#table({\"PotentialDelimiter\", \"ColumnCount\"}, {{\",\", 3}})",
    );
    // a quoted delimiter does not split; two delimiters, most columns first
    eq(
        &format!(
            "{}[Csv.PotentialDelimiter][PotentialDelimiter]",
            of("\"a;b|c;d#(lf)\"\"x;y\"\";2|3;4\"")
        ),
        "{\";\", \"|\"}",
    );
    eq(&format!("{}[Content.Encoding]", of("\"a,b\"")), "65001");
    eq(
        &format!("{}[Content.Type]", of("\"just words\"")),
        "\"text/plain\"",
    );
    eq(
        &format!("{}[Content.Type]", of("\"{\"\"a\"\": 1}\"")),
        "\"application/json\"",
    );
    eq(
        &format!("{}[Content.Type]", of("\"<!DOCTYPE html><html></html>\"")),
        "\"text/html\"",
    );
    eq(
        &format!("{}[Content.Type]", of("\"<?xml version=\"\"1.0\"\"?><a/>\"")),
        "\"text/xml\"",
    );
    eq(
        "Binary.InferContentType(Binary.Combine({#binary({255, 254}), Text.ToBinary(\"a,b\", TextEncoding.Utf16)}))[Content.Encoding]",
        "1200",
    );
    // binary signatures
    eq(
        "Binary.InferContentType(#binary({37, 80, 68, 70, 45, 49}))[Content.Type]",
        "\"application/pdf\"",
    );
    eq(
        "Binary.InferContentType(#binary({137, 80, 78, 71, 13, 10, 26, 10, 0}))[Content.Type]",
        "\"image/png\"",
    );
    eq(
        "Binary.InferContentType(Binary.Compress(Text.ToBinary(\"x\"), Compression.GZip))[Content.Type]",
        "\"application/gzip\"",
    );
    eq(
        "Binary.InferContentType(#binary({0, 1, 2, 255}))",
        "[Content.Type = \"application/octet-stream\"]",
    );
    eq(
        "Binary.InferContentType(#binary({}))[Content.Type]",
        "\"text/plain\"",
    );
    fails("Binary.InferContentType(\"text\")");
    fails("Binary.InferContentType(null)");
}

#[test]
fn scalar_vector_functions_call_the_vector_function_with_a_row() {
    let f = "Function.ScalarVector(type function (a as number, b as number) as number, \
             (t) => List.Transform(Table.ToRecords(t), each [a] + [b]))";
    eq(&format!("({f})(2, 3)"), "5");
    // each row of a column is its own call
    eq(
        &format!("Table.AddColumn(#table({{\"x\"}}, {{{{1}}, {{2}}}}), \"y\", each ({f})([x], 10))[y]"),
        "{11, 12}",
    );
    // the vector function sees the parameters as columns
    eq(
        "Function.ScalarVector(type function (left as text) as any, Table.ColumnNames)(\"x\")",
        "\"left\"",
    );
    let params = "Type.FunctionParameters(Value.Type(Function.ScalarVector(type function (a as number) \
                  as number, (t) => {1})))";
    eq(&format!("Record.FieldNames({params})"), "{\"a\"}");
    eq(&format!("Type.Is({params}[a], type number)"), "true");
    // a vector function must give one result per row
    fails("Function.ScalarVector(type function (a as number) as number, (t) => {1, 2})(1)");
    fails("Function.ScalarVector(type function (a as number) as number, (t) => 1)(1)");
    fails("Function.ScalarVector(type function (a as number) as number, (t) => {1})(1, 2)");
    fails("Function.ScalarVector(type text, (t) => {1})");
    fails("Function.ScalarVector(type function () as any, 1)");
}

#[test]
fn host_helpers_give_what_a_host_without_context_gives() {
    eq("Function.IsDataSource(File.Contents)", "true");
    eq("Function.IsDataSource(Folder.Files)", "true");
    eq("Function.IsDataSource(Text.Upper)", "false");
    eq("Function.IsDataSource(each _)", "false");
    fails("Function.IsDataSource(1)");
    eq("Function.InvokeWithErrorContext(() => 7, \"ctx\")", "7");
    eq(
        "(try Function.InvokeWithErrorContext(() => error \"boom\", \"ctx\"))[Error][Message]",
        "\"boom\"",
    );
    fails("Function.InvokeWithErrorContext((x) => x, \"ctx\")");
    eq("Action.WithErrorContext(5, \"ctx\")", "5");
    eq(
        "Table.WithErrorContext(#table({\"a\"}, {{1}}), \"ctx\")",
        "#table({\"a\"}, {{1}})",
    );
    eq(
        "Table.ReplaceRelationshipIdentity(#table({\"a\"}, {{1}}), \"id\")",
        "#table({\"a\"}, {{1}})",
    );
    fails("Table.WithErrorContext(1, \"ctx\")");
    eq("Table.RowCount(Value.Versions(1))", "0");
    eq("Module.Versions()", "[]");
    // without the caller's clock there is no evaluation identifier
    eq("Diagnostics.ActivityId()", "null");
    eq("Diagnostics.CorrelationId()", "null");
    // the ordinal comparers behave as before as catalogue functions
    eq("Comparer.OrdinalIgnoreCase(\"a\", \"A\")", "0");
    eq("Value.Is(Comparer.Ordinal, type function)", "true");
}

#[test]
fn diagnostics_identifiers_are_stable_within_an_evaluation() {
    let opts = SourceOptions {
        clock_utc_ms: Some(46_000 * 86_400_000),
        clock_local_offset_minutes: Some(0),
        ..SourceOptions::default()
    };
    let e = "#table({\"OK\"}, {{Diagnostics.ActivityId() = Diagnostics.ActivityId() and \
             Diagnostics.ActivityId() <> Diagnostics.CorrelationId() and \
             Text.Length(Diagnostics.ActivityId()) = 36 and \
             Text.Length(Text.Remove(Diagnostics.ActivityId(), {\"0\"..\"9\", \"a\"..\"f\"})) = 4}})";
    let got = load_m_with(e, &opts).map(|t| t.columns()[0].values.clone());
    assert_eq!(got.ok(), Some(vec![CellValue::Bool(true)]));
}
