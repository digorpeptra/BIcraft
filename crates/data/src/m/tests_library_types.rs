//! The library functions of G108's second lot (2026-11-30): `Type.*` over list, record,
//! function and table types, `Function.From`, `Expression.*`, `Value.Optimize`, `Uri.Parts`,
//! `Uri.Combine`, the `BinaryFormat.*` readers, `Binary.Compress` and `Lines.ToBinary`. Cases are
//! the behaviours the functions' public reference pages describe, plus edge cases and hostile
//! inputs; none was compared with Desktop.

use super::*;

fn eq(actual: &str, expected: &str) {
    let e = format!("#table({{\"OK\"}}, {{{{({actual}) = ({expected})}}}})");
    let got = load_m_with(&e, &SourceOptions::default())
        .map(|t| t.columns()[0].values.clone())
        .map_err(|e| e.to_string());
    assert_eq!(got, Ok(vec![CellValue::Bool(true)]), "{actual} = {expected}");
}

fn yes(expr: &str) {
    eq(expr, "true");
}

/// `expr` raises an M error (`try` catches it).
fn fails(expr: &str) {
    eq(&format!("(try {expr})[HasError]"), "true");
}

/// Two types of the same kind and nullability (types do not compare with `=`).
fn same_type(a: &str, b: &str) {
    yes(&format!("Type.Is({a}, {b}) and Type.Is({b}, {a})"));
}

#[test]
fn list_and_record_types_keep_their_parts() {
    same_type("Type.ListItem(type {number})", "type number");
    same_type("Type.ListItem(type {nullable text})", "type nullable text");
    same_type("Type.ListItem(type list)", "type any");
    same_type("Type.ListItem(Value.Type({1, 2}))", "type any");
    fails("Type.ListItem(type number)");

    let r = "type [A = number, optional B = text]";
    eq(
        &format!("Record.FieldNames(Type.RecordFields({r}))"),
        "{\"A\", \"B\"}",
    );
    eq(&format!("Type.RecordFields({r})[B][Optional]"), "true");
    eq(&format!("Type.RecordFields({r})[A][Optional]"), "false");
    same_type(&format!("Type.RecordFields({r})[A][Type]"), "type number");
    eq(&format!("Type.IsOpenRecord({r})"), "false");
    eq("Type.IsOpenRecord(type [A = number, ...])", "true");
    eq("Type.IsOpenRecord(type record)", "true");
    eq(&format!("Type.IsOpenRecord(Type.OpenRecord({r}))"), "true");
    eq(
        &format!("Type.IsOpenRecord(Type.ClosedRecord(Type.OpenRecord({r})))"),
        "false",
    );
    // opening keeps the fields
    eq(
        &format!("Record.FieldCount(Type.RecordFields(Type.OpenRecord({r})))"),
        "2",
    );
    // a record value's type lists its fields, each of type any
    eq(
        "Record.FieldNames(Type.RecordFields(Value.Type([x = 1, y = \"a\"])))",
        "{\"x\", \"y\"}",
    );
    eq("Type.IsOpenRecord(Value.Type([x = 1]))", "false");
    fails("Type.RecordFields(type number)");
    fails("Type.OpenRecord(type table)");

    let built = "Type.ForRecord([A = [Type = type text, Optional = false], B = [Type = type number, Optional = true]], true)";
    eq(&format!("Type.IsOpenRecord({built})"), "true");
    eq(&format!("Type.RecordFields({built})[B][Optional]"), "true");
    same_type(&format!("Type.RecordFields({built})[A][Type]"), "type text");
    eq(
        "Record.FieldCount(Type.RecordFields(Type.ForRecord([], false)))",
        "0",
    );
    fails("Type.ForRecord([A = [Type = 1, Optional = false]], false)");
    fails("Type.ForRecord([A = [Type = type text]], false)");
    fails("Type.ForRecord([A = 1], false)");
}

#[test]
fn a_record_keeps_the_type_given_to_it() {
    let fields = |v: &str| format!("Record.FieldNames(Type.RecordFields(Value.Type({v})))");
    let given = "Value.ReplaceType([a = 1, b = 2], type [b = text, a = number])";
    eq(&fields(given), "{\"b\", \"a\"}");
    yes(&format!(
        "Type.RecordFields(Value.Type({given}))[a][Type] = type number"
    ));
    // a change makes another record, and a type of other fields is not its own
    eq(&fields(&format!("{given} & [c = 3]")), "{\"a\", \"b\", \"c\"}");
    eq(
        &fields("Value.ReplaceType([a = 1], type [z = number])"),
        "{\"a\"}",
    );
}

#[test]
fn function_types_carry_their_signatures() {
    let f = "type function (x as number, optional y as nullable text) as text";
    eq(
        &format!("Record.FieldNames(Type.FunctionParameters({f}))"),
        "{\"x\", \"y\"}",
    );
    eq(&format!("Type.FunctionRequiredParameters({f})"), "1");
    same_type(&format!("Type.FunctionReturn({f})"), "type text");
    same_type(&format!("Type.FunctionParameters({f})[y]"), "type nullable text");
    // a library function's type comes from the catalogue
    eq("Type.FunctionRequiredParameters(Value.Type(Text.PadStart))", "2");
    eq(
        "Record.FieldNames(Type.FunctionParameters(Value.Type(Text.PadStart)))",
        "{\"text\", \"count\", \"character\"}",
    );
    same_type(
        "Type.FunctionReturn(Value.Type(Text.Upper))",
        "type nullable text",
    );
    // a function written in M: its parameters, untyped ones any
    eq(
        "Type.FunctionRequiredParameters(Value.Type((a, optional b) => a))",
        "1",
    );
    same_type(
        "Type.FunctionParameters(Value.Type((a as number) => a))[a]",
        "type number",
    );
    same_type("Type.FunctionParameters(Value.Type((a) => a))[a]", "type any");
    // the primitive function type has no parameters
    eq("Record.FieldCount(Type.FunctionParameters(type function))", "0");
    fails("Type.FunctionReturn(type number)");

    let built =
        "Type.ForFunction([ReturnType = type text, Parameters = [a = type number, b = type text]], 1)";
    eq(&format!("Type.FunctionRequiredParameters({built})"), "1");
    eq(
        &format!("Record.FieldNames(Type.FunctionParameters({built}))"),
        "{\"a\", \"b\"}",
    );
    same_type(&format!("Type.FunctionReturn({built})"), "type text");
    fails("Type.ForFunction([ReturnType = type text, Parameters = [a = type number]], 2)");
    fails("Type.ForFunction([Parameters = []], 0)");

    // Function.From: the arguments reach the function as one list
    let sum = format!(
        "Function.From({built}, (args) => Text.From(List.Sum(List.Transform(args, each Text.Length(Text.From(_))))))"
    );
    eq(&format!("({sum})(12, \"abc\")"), "\"5\"");
    eq(&format!("({sum})(12)"), "\"2\"");
    eq(
        &format!("Type.FunctionRequiredParameters(Value.Type({sum}))"),
        "1",
    );
    fails(&format!("({sum})()"));
    fails(&format!("({sum})(1, 2, 3)"));
    fails("Function.From(type number, each _)");
}

#[test]
fn table_types_keys_partition_and_schema() {
    let t = "type table [A = Int64.Type, B = nullable text]";
    eq(&format!("Type.TableKeys({t})"), "{}");
    let k = format!("Type.AddTableKey({t}, {{\"A\"}}, true)");
    eq(
        &format!("Type.TableKeys({k})"),
        "{[Columns = {\"A\"}, Primary = true]}",
    );
    eq(
        &format!("Type.TableKeys(Type.AddTableKey({k}, {{\"A\", \"B\"}}, false))"),
        "{[Columns = {\"A\"}, Primary = true], [Columns = {\"A\", \"B\"}, Primary = false]}",
    );
    // a second primary key, or a key over a missing column, is an error
    fails(&format!("Type.AddTableKey({k}, {{\"B\"}}, true)"));
    fails(&format!("Type.AddTableKey({t}, {{\"Z\"}}, false)"));
    eq(
        &format!("Type.TableKeys(Type.ReplaceTableKeys({k}, {{[Columns = {{\"B\"}}, Primary = false]}}))"),
        "{[Columns = {\"B\"}, Primary = false]}",
    );
    eq(&format!("Type.TableKeys(Type.ReplaceTableKeys({k}, {{}}))"), "{}");
    fails(&format!(
        "Type.ReplaceTableKeys({t}, {{[Columns = {{\"A\"}}, Primary = true], [Columns = {{\"B\"}}, Primary = true]}})"
    ));
    fails(&format!("Type.ReplaceTableKeys({t}, {{[Columns = {{\"A\"}}]}})"));

    eq(&format!("Type.TablePartitionKey({t})"), "null");
    eq(
        &format!("Type.TablePartitionKey(Type.ReplaceTablePartitionKey({t}, {{\"B\"}}))"),
        "{\"B\"}",
    );
    eq(
        &format!(
            "Type.TablePartitionKey(Type.ReplaceTablePartitionKey(Type.ReplaceTablePartitionKey({t}, {{\"B\"}}), null))"
        ),
        "null",
    );

    eq(
        &format!("Record.FieldNames(Type.RecordFields(Type.TableRow({t})))"),
        "{\"A\", \"B\"}",
    );
    eq(&format!("Type.IsOpenRecord(Type.TableRow({t}))"), "false");
    eq(&format!("Type.TableSchema({t})[Name]"), "{\"A\", \"B\"}");
    eq(&format!("Type.TableSchema({t})[IsNullable]"), "{false, true}");
    // the same schema as a table of that type
    eq(
        &format!("Type.TableSchema({t})[TypeName]"),
        &format!("Table.Schema(#table({t}, {{}}))[TypeName]"),
    );
    fails("Type.TableSchema(type record)");
    fails("Type.TableKeys(type [A = number])");
}

#[test]
fn type_union_covers_every_type() {
    same_type("Type.Union({type number, type number})", "type number");
    same_type(
        "Type.Union({type number, type nullable number})",
        "type nullable number",
    );
    same_type("Type.Union({type number, type null})", "type nullable number");
    same_type("Type.Union({type number, type text})", "type anynonnull");
    same_type("Type.Union({type nullable number, type text})", "type any");
    same_type("Type.Union({type none, type text})", "type text");
    same_type("Type.Union({})", "type none");
    eq(
        "Record.FieldNames(Type.RecordFields(Type.Union({type [A = number], type [A = text]})))",
        "{\"A\"}",
    );
    same_type(
        "Type.RecordFields(Type.Union({type [A = number], type [A = nullable number]}))[A][Type]",
        "type nullable number",
    );
    fails("Type.Union({1})");
}

#[test]
fn expressions_and_optimize() {
    eq("Expression.Identifier(\"MyIdentifier\")", "\"MyIdentifier\"");
    eq(
        "Expression.Identifier(\"My Identifier\")",
        "\"#\"\"My Identifier\"\"\"",
    );
    eq("Expression.Identifier(\"let\")", "\"#\"\"let\"\"\"");
    eq("Expression.Constant(123)", "\"123\"");
    eq("Expression.Constant(-1.5)", "\"-1.5\"");
    eq("Expression.Constant(\"abc\")", "\"\"\"abc\"\"\"");
    eq(
        "Expression.Constant(\"a\"\"b#(lf)\")",
        "\"\"\"a\"\"\"\"b\" & \"#\" & \"(lf)\"\"\"",
    );
    eq("Expression.Constant(#date(2035, 1, 2))", "\"#date(2035, 1, 2)\"");
    eq(
        "Expression.Constant(#datetime(2035, 1, 2, 3, 4, 5.5))",
        "\"#datetime(2035, 1, 2, 3, 4, 5.5)\"",
    );
    eq("Expression.Constant(#time(10, 30, 0))", "\"#time(10, 30, 0)\"");
    eq(
        "Expression.Constant(#duration(1, 2, 3, 4))",
        "\"#duration(1, 2, 3, 4)\"",
    );
    eq(
        "Expression.Constant(#datetimezone(2020, 1, 2, 3, 4, 5, -7, -30))",
        "\"#datetimezone(2020, 1, 2, 3, 4, 5, -7, -30)\"",
    );
    eq("Expression.Constant(null)", "\"null\"");
    eq("Expression.Constant(true)", "\"true\"");
    eq("Expression.Constant(Number.NaN)", "\"#nan\"");
    eq("Expression.Constant(-Number.PositiveInfinity)", "\"-#infinity\"");
    // control characters are escaped; tabs and other controls too
    eq(
        "Expression.Constant(\"a#(tab)b#(0001)\")",
        "\"\"\"a\" & \"#\" & \"(tab)b\" & \"#\" & \"(0001)\"\"\"",
    );
    eq(
        "Expression.Constant(#datetime(2001, 2, 3, 4, 5, 6.25))",
        "\"#datetime(2001, 2, 3, 4, 5, 6.25)\"",
    );
    fails("Expression.Constant({1})");
    fails("Expression.Identifier(1)");
    eq("Value.Optimize(42)", "42");
}

#[test]
fn uri_parts_and_combine() {
    let p = "Uri.Parts(\"https://user:pw@Www.Example.com:8080/a/b%20c?x=1&y=two%20words&x=3#frag\")";
    eq(&format!("{p}[Scheme]"), "\"https\"");
    eq(&format!("{p}[Host]"), "\"www.example.com\"");
    eq(&format!("{p}[Port]"), "8080");
    eq(&format!("{p}[Path]"), "\"/a/b%20c\"");
    eq(&format!("{p}[Query]"), "[x = {\"1\", \"3\"}, y = \"two words\"]");
    eq(&format!("{p}[Fragment]"), "\"frag\"");
    eq(&format!("{p}[UserName]"), "\"user\"");
    eq(&format!("{p}[Password]"), "\"pw\"");
    eq("Uri.Parts(\"http://example.com\")[Port]", "80");
    eq("Uri.Parts(\"https://example.com\")[Path]", "\"/\"");
    eq("Uri.Parts(\"https://example.com\")[Query]", "[]");
    eq("Uri.Parts(\"http://[::1]/x\")[Host]", "\"[::1]\"");
    fails("Uri.Parts(\"no scheme\")");
    fails("Uri.Parts(\"http://h:port/\")");
    // the pages' example, then RFC 3986's resolution examples
    eq(
        "Uri.Combine(\"https://www.microsoft.com\", \"relative/path\")",
        "\"https://www.microsoft.com/relative/path\"",
    );
    eq(
        "Uri.Combine(\"https://www.microsoft.com\", \"https://www.example.com\")",
        "\"https://www.example.com\"",
    );
    let base = "\"http://a/b/c/d;p?q\"";
    for (rel, want) in [
        ("g", "http://a/b/c/g"),
        ("./g", "http://a/b/c/g"),
        ("g/", "http://a/b/c/g/"),
        ("/g", "http://a/g"),
        ("//g", "http://g"),
        ("?y", "http://a/b/c/d;p?y"),
        ("#s", "http://a/b/c/d;p?q#s"),
        ("", "http://a/b/c/d;p?q"),
        (".", "http://a/b/c/"),
        ("..", "http://a/b/"),
        ("../g", "http://a/b/g"),
        ("../../../g", "http://a/g"),
        ("g;x=1/../y", "http://a/b/c/y"),
    ] {
        eq(&format!("Uri.Combine({base}, \"{rel}\")"), &format!("\"{want}\""));
    }
    fails("Uri.Combine(\"relative\", \"x\")");
}

#[test]
fn binary_formats_read_numbers_texts_and_structures() {
    let bin = |bytes: &str| format!("#binary({{{bytes}}})");
    // numbers are big-endian unless the byte order says otherwise
    eq(&format!("BinaryFormat.Byte({})", bin("200")), "200");
    eq(&format!("BinaryFormat.UnsignedInteger16({})", bin("1, 2")), "258");
    eq(
        &format!("BinaryFormat.SignedInteger16({})", bin("255, 254")),
        "-2",
    );
    eq(
        &format!("BinaryFormat.SignedInteger32({})", bin("255, 255, 255, 255")),
        "-1",
    );
    eq(
        &format!("BinaryFormat.UnsignedInteger32({})", bin("255, 255, 255, 255")),
        "4294967295",
    );
    eq(
        &format!(
            "BinaryFormat.UnsignedInteger64({})",
            bin("255, 255, 255, 255, 255, 255, 255, 255")
        ),
        "18446744073709551615",
    );
    eq(
        &format!("BinaryFormat.SignedInteger64({})", bin("0, 0, 0, 0, 0, 0, 1, 0")),
        "256",
    );
    eq(
        &format!(
            "BinaryFormat.ByteOrder(BinaryFormat.UnsignedInteger16, ByteOrder.LittleEndian)({})",
            bin("1, 2")
        ),
        "513",
    );
    eq(
        &format!("BinaryFormat.Double({})", bin("63, 248, 0, 0, 0, 0, 0, 0")),
        "1.5",
    );
    eq(&format!("BinaryFormat.Single({})", bin("63, 192, 0, 0")), "1.5");
    eq(&format!("BinaryFormat.Null({})", bin("1")), "null");
    eq(
        &format!("BinaryFormat.7BitEncodedUnsignedInteger({})", bin("172, 2")),
        "300",
    );
    eq(
        &format!(
            "BinaryFormat.7BitEncodedSignedInteger({})",
            bin("255, 255, 255, 255, 255, 255, 255, 255, 255, 1")
        ),
        "-1",
    );
    // not enough bytes, or an over-long 7-bit integer, is an error
    fails(&format!("BinaryFormat.SignedInteger32({})", bin("1, 2")));
    fails(&format!(
        "BinaryFormat.7BitEncodedUnsignedInteger({})",
        bin("128, 128, 128, 128, 128, 128, 128, 128, 128, 128, 1")
    ));
    fails("BinaryFormat.Byte(1)");

    // records, lists, lengths, texts, binaries, choices and transforms
    let rec = "BinaryFormat.Record([A = BinaryFormat.Byte, B = BinaryFormat.UnsignedInteger16])";
    eq(&format!("{rec}({})", bin("1, 0, 2, 99")), "[A = 1, B = 2]");
    eq(
        &format!("BinaryFormat.List(BinaryFormat.Byte)({})", bin("1, 2, 3")),
        "{1, 2, 3}",
    );
    eq(
        &format!("BinaryFormat.List(BinaryFormat.Byte, 2)({})", bin("1, 2, 3")),
        "{1, 2}",
    );
    eq(
        &format!(
            "BinaryFormat.List(BinaryFormat.Byte, (x) => x < 2)({})",
            bin("1, 2, 3, 4")
        ),
        "{1, 2}",
    );
    eq(
        &format!(
            "BinaryFormat.List(BinaryFormat.Byte, BinaryFormat.Byte)({})",
            bin("2, 7, 8, 9")
        ),
        "{7, 8}",
    );
    fails(&format!(
        "BinaryFormat.List(BinaryFormat.Byte, 4)({})",
        bin("1, 2")
    ));
    eq(
        &format!("BinaryFormat.Text(3)({})", bin("97, 98, 99, 100")),
        "\"abc\"",
    );
    eq(
        &format!("BinaryFormat.Text(BinaryFormat.Byte)({})", bin("2, 104, 105, 33")),
        "\"hi\"",
    );
    eq(
        &format!(
            "BinaryFormat.Text(4, TextEncoding.Utf16)({})",
            bin("104, 0, 105, 0")
        ),
        "\"hi\"",
    );
    eq(
        &format!("BinaryFormat.Binary(2)({})", bin("5, 6, 7")),
        &bin("5, 6"),
    );
    eq(
        &format!("BinaryFormat.Binary()({})", bin("5, 6, 7")),
        &bin("5, 6, 7"),
    );
    // a length limits the part read and is always used up
    let lim = format!(
        "BinaryFormat.Record([A = BinaryFormat.Length(BinaryFormat.List(BinaryFormat.Byte), 2), B = BinaryFormat.Byte])({})",
        bin("1, 2, 3")
    );
    eq(&lim, "[A = {1, 2}, B = 3]");
    eq(
        &format!(
            "BinaryFormat.Record([A = BinaryFormat.Length(BinaryFormat.Byte, 2), B = BinaryFormat.Byte])({})",
            bin("1, 2, 3")
        ),
        "[A = 1, B = 3]",
    );
    fails(&format!(
        "BinaryFormat.Length(BinaryFormat.Byte, 5)({})",
        bin("1, 2")
    ));
    let choice = "BinaryFormat.Choice(BinaryFormat.Byte, (k) => if k = 1 then BinaryFormat.Byte else BinaryFormat.UnsignedInteger16)";
    eq(&format!("{choice}({})", bin("1, 9")), "9");
    eq(&format!("{choice}({})", bin("2, 1, 0")), "256");
    fails(&format!(
        "BinaryFormat.Choice(BinaryFormat.Byte, (k) => 1)({})",
        bin("1, 9")
    ));
    eq(
        &format!(
            "BinaryFormat.Transform(BinaryFormat.Byte, (x) => x + 1)({})",
            bin("1")
        ),
        "2",
    );
    // a function that is not a format, or a byte order that is not one, is an error
    fails("BinaryFormat.List((x) => x)");
    fails("BinaryFormat.ByteOrder(BinaryFormat.Byte, 7)");
}

#[test]
fn binary_formats_stay_bounded_on_hostile_input() {
    // nesting deeper than the cap is refused while building
    fails("List.Accumulate({1..500}, BinaryFormat.Byte, (s, _) => BinaryFormat.Transform(s, each _))");
    // a list of items that read nothing ends instead of repeating forever
    eq(
        "List.Count(BinaryFormat.List(BinaryFormat.Null)(#binary({1, 2})))",
        "1",
    );
    // a count read from the data larger than the row cap stops cleanly
    let huge =
        "BinaryFormat.List(BinaryFormat.Null, BinaryFormat.UnsignedInteger32)(#binary({255, 255, 255, 255}))";
    assert!(
        load_m_with(
            &format!("#table({{\"V\"}}, {{{{List.Count({huge})}}}})"),
            &SourceOptions::default()
        )
        .is_err()
    );
    // a choice that keeps choosing itself stops at the read depth cap
    let rec = "let f = BinaryFormat.Choice(BinaryFormat.Byte, (k) => @f) in f(Binary.FromList(List.Repeat({1}, 1000)))";
    assert!(
        load_m_with(
            &format!("#table({{\"V\"}}, {{{{{rec}}}}})"),
            &SourceOptions::default()
        )
        .is_err()
    );
}

#[test]
fn compress_and_lines_to_binary() {
    let data = "Text.ToBinary(Text.Repeat(\"abc\", 100))";
    eq(
        &format!(
            "Text.FromBinary(Binary.Decompress(Binary.Compress({data}, Compression.Deflate), Compression.Deflate))"
        ),
        "Text.Repeat(\"abc\", 100)",
    );
    eq(
        &format!(
            "Text.FromBinary(Binary.Decompress(Binary.Compress({data}, Compression.GZip), Compression.GZip))"
        ),
        "Text.Repeat(\"abc\", 100)",
    );
    yes(&format!(
        "Binary.Length(Binary.Compress({data}, Compression.Deflate)) < 300"
    ));
    eq("Binary.Compress(null, Compression.Deflate)", "null");
    eq(
        "Binary.ToList(Binary.Range(Binary.Compress(#binary({}), Compression.GZip), 0, 3))",
        "{31, 139, 8}",
    );
    // other compressions are unsupported (as for Binary.Decompress), not silently wrong
    assert!(
        load_m_with(
            "#table({\"V\"}, {{Binary.Compress(#binary({1}), Compression.Brotli)}})",
            &SourceOptions::default()
        )
        .is_err()
    );

    eq(
        "Lines.ToBinary({\"a\", \"b\"})",
        "Text.ToBinary(\"a#(cr,lf)b#(cr,lf)\")",
    );
    eq("Lines.ToBinary({\"a\"}, \";\")", "Text.ToBinary(\"a;\")");
    eq(
        "Binary.ToList(Lines.ToBinary({\"a\"}, \"\", null, true))",
        "{239, 187, 191, 97}",
    );
    eq(
        "Binary.ToList(Lines.ToBinary({\"a\"}, \"\", TextEncoding.Utf16, true))",
        "{255, 254, 97, 0}",
    );
    fails("Lines.ToBinary({1})");
}
