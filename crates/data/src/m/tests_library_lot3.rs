//! The library functions of G108's third lot (2026-11-30): `Xml.Tables`, `Xml.Document`, table
//! keys, type facets, `BinaryFormat.Decimal` and `Group`, `List.Random`, `Table.View` and the
//! fuzzy joins. Cases are the behaviours the functions' public reference pages describe, plus
//! edge cases and hostile inputs; none was compared with Desktop.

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

/// An M text literal of `s`.
fn lit(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

const BOOKS: &str = "<books owner=\"me\"><book id=\"1\"><name>Guide</name><pages>215</pages></book>\
<book id=\"2\"><name>Ring</name><pages>423</pages><tag>a</tag><tag>b</tag></book></books>";

#[test]
fn xml_tables_nests_elements_with_attribute_and_text_columns() {
    let src = format!("Xml.Tables({})", lit(BOOKS));
    // the root element is one row: a column per child element name, then its attributes
    eq(
        &format!("Table.ColumnNames({src})"),
        "{\"book\", \"Attribute:owner\"}",
    );
    eq(&format!("{src}{{0}}[#\"Attribute:owner\"]"), "\"me\"");
    let books = format!("{src}{{0}}[book]");
    eq(&format!("Table.RowCount({books})"), "2");
    eq(
        &format!("Table.ColumnNames({books})"),
        "{\"name\", \"pages\", \"tag\", \"Attribute:id\"}",
    );
    // a plain text element is its text; one missing in a row is null
    eq(&format!("{books}[name]"), "{\"Guide\", \"Ring\"}");
    eq(&format!("{books}[pages]{{1}}"), "\"423\"");
    eq(&format!("{books}[tag]{{0}}"), "null");
    eq(&format!("{books}[#\"Attribute:id\"]"), "{\"1\", \"2\"}");
    // repeated plain elements nest as a table of their texts
    eq(&format!("{books}[tag]{{1}}[#\"Element:Text\"]"), "{\"a\", \"b\"}");
    // an element with attributes and text keeps its text in Element:Text
    eq(
        "Xml.Tables(\"<r><v unit=\"\"kg\"\">5</v></r>\"){0}[v]{0}[#\"Element:Text\"]",
        "\"5\"",
    );
    // entities and CDATA read as text; binary input decodes as UTF-8
    eq(
        "Xml.Tables(\"<r><a>x &amp; y &#65;<![CDATA[<z>]]></a></r>\"){0}[a]",
        "\"x & y A<z>\"",
    );
    eq("Xml.Tables(Text.ToBinary(\"<r><a>é</a></r>\")){0}[a]", "\"é\"");
    eq("Xml.Tables(null)", "null");
}

#[test]
fn xml_document_lists_nodes_with_names_namespaces_and_attributes() {
    let src = "Xml.Document(\"<r xmlns=\"\"urn:x\"\"><a k=\"\"1\"\">t</a><b><c/></b></r>\")";
    eq(
        &format!("Table.ColumnNames({src})"),
        "{\"Name\", \"Namespace\", \"Value\", \"Attributes\"}",
    );
    eq(&format!("{src}{{0}}[Name]"), "\"r\"");
    eq(&format!("{src}{{0}}[Namespace]"), "\"urn:x\"");
    let kids = format!("{src}{{0}}[Value]");
    eq(&format!("{kids}[Name]"), "{\"a\", \"b\"}");
    eq(&format!("{kids}{{0}}[Value]"), "\"t\"");
    eq(&format!("{kids}{{0}}[Attributes]{{0}}[Name]"), "\"k\"");
    eq(&format!("{kids}{{0}}[Attributes]{{0}}[Value]"), "\"1\"");
    eq(&format!("Table.RowCount({kids}{{1}}[Attributes])"), "0");
    eq(&format!("{kids}{{1}}[Value]{{0}}[Name]"), "\"c\"");
    eq(&format!("{kids}{{1}}[Value]{{0}}[Value]"), "\"\"");
    // mixed content: text between elements is a row with only a value
    eq(
        "Xml.Document(\"<p>one<b>two</b>three</p>\"){0}[Value][Value]{2}",
        "\"three\"",
    );
}

#[test]
fn hostile_xml_is_refused_without_expanding_anything() {
    // a DTD (and so any entity it declares, internal or external) is refused
    fails(&format!(
        "Xml.Tables({})",
        lit("<!DOCTYPE r [<!ENTITY e \"x\">]><r>&e;</r>")
    ));
    fails(&format!(
        "Xml.Document({})",
        lit("<!DOCTYPE r SYSTEM \"file:///etc/passwd\"><r/>")
    ));
    fails("Xml.Tables(\"<r>&unknown;</r>\")");
    fails("Xml.Tables(\"<r><a></r>\")");
    fails("Xml.Document(\"not xml\")");
    // deep nesting is parsed without recursion and stopped while building values
    let deep = format!("{}{}", "<a>".repeat(100_000), "</a>".repeat(100_000));
    for f in ["Xml.Tables", "Xml.Document"] {
        let e = format!("#table({{\"X\"}}, {{{{Table.RowCount({f}({}))}}}})", lit(&deep));
        assert!(load_m_with(&e, &SourceOptions::default()).is_err(), "{f}");
    }
    // many nodes stop at the node cap (rows times 16)
    let limits = Limits {
        max_rows: 100,
        ..Limits::default()
    };
    let wide = format!("<r>{}</r>", "<a/>".repeat(5_000));
    let e = format!(
        "#table({{\"X\"}}, {{{{Table.RowCount(Xml.Tables({}))}}}})",
        lit(&wide)
    );
    let r = load_m(&e, &limits);
    assert!(r.is_err(), "{:?}", r.map(|t| t.columns()[0].values.clone()));
    // random bytes never panic
    let mut seed = 7u64;
    for _ in 0..300 {
        let n = (seed % 80) as usize;
        let mut s = String::from("<");
        for _ in 0..n {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let c = b"<>/=\"' &;!-[]?abx:#\n"[(seed >> 33) as usize % 20];
            s.push(char::from(c));
        }
        for f in ["Xml.Tables", "Xml.Document"] {
            let e = format!(
                "#table({{\"X\"}}, {{{{try Table.RowCount({f}({})) otherwise -1}}}})",
                lit(&s)
            );
            let _ = load_m_with(&e, &SourceOptions::default());
        }
    }
}

const IDS: &str = "Table.FromRecords({[Id = 1, Name = \"Hello There\"], [Id = 2, Name = \"Good Bye\"]})";

#[test]
fn tables_keep_their_keys() {
    let keyed = format!("Table.AddKey({IDS}, {{\"Id\"}}, true)");
    // the reference's example
    eq(
        &format!("Table.Keys({keyed})"),
        "{[Columns = {\"Id\"}, Primary = true]}",
    );
    eq(&format!("Table.Keys({IDS})"), "{}");
    // the table's type carries them, and row filters keep them
    eq(
        &format!("Type.TableKeys(Value.Type({keyed}))"),
        "{[Columns = {\"Id\"}, Primary = true]}",
    );
    eq(
        &format!("Table.Keys(Table.SelectRows({keyed}, each [Id] > 1))"),
        "{[Columns = {\"Id\"}, Primary = true]}",
    );
    eq(
        &format!("Table.Keys(Table.AddKey({keyed}, {{\"Name\"}}, false))"),
        "{[Columns = {\"Id\"}, Primary = true], [Columns = {\"Name\"}, Primary = false]}",
    );
    eq(
        &format!("Table.Keys(Table.ReplaceKeys({keyed}, {{[Columns = {{\"Name\"}}, Primary = false]}}))"),
        "{[Columns = {\"Name\"}, Primary = false]}",
    );
    eq(&format!("Table.Keys(Table.ReplaceKeys({keyed}, {{}}))"), "{}");
    // Value.ReplaceType takes the keys of the new type
    eq(
        &format!(
            "Table.Keys(Value.ReplaceType({IDS}, Type.AddTableKey(Value.Type({IDS}), {{\"Name\"}}, true)))"
        ),
        "{[Columns = {\"Name\"}, Primary = true]}",
    );
    // the rows are kept
    eq(&format!("Table.RowCount({keyed})"), "2");
    fails(&format!("Table.AddKey({IDS}, {{\"Nope\"}}, true)"));
    fails(&format!("Table.AddKey({keyed}, {{\"Name\"}}, true)"));
    fails(&format!("Table.AddKey({IDS}, {{\"Id\"}}, 1)"));
}

#[test]
fn type_facets_are_set_and_read() {
    eq(
        "Record.FieldNames(Type.Facets(type text))",
        "{\"NumericPrecisionBase\", \"NumericPrecision\", \"NumericScale\", \"DateTimePrecision\", \
         \"MaxLength\", \"IsVariableLength\", \"NativeTypeName\", \"NativeDefaultExpression\", \
         \"NativeExpression\"}",
    );
    eq("Type.Facets(type text)[MaxLength]", "null");
    let t = "Type.ReplaceFacets(type text, [MaxLength = 30, NativeTypeName = \"nvarchar\"])";
    eq(&format!("Type.Facets({t})[MaxLength]"), "30");
    eq(&format!("Type.Facets({t})[NativeTypeName]"), "\"nvarchar\"");
    // replacing drops the facets not given; the kind is kept
    eq(
        &format!("Type.Facets(Type.ReplaceFacets({t}, [IsVariableLength = true]))[MaxLength]"),
        "null",
    );
    eq(&format!("Type.Is({t}, type text)"), "true");
    // Table.Schema reports a column's facets
    eq(
        &format!(
            "Table.Schema(Value.ReplaceType(#table({{\"A\"}}, {{{{\"x\"}}}}), type table [A = {t}]))[MaxLength]{{0}}"
        ),
        "30",
    );
    fails("Type.ReplaceFacets(type text, [Colour = 1])");
    fails("Type.ReplaceFacets(type text, [MaxLength = \"long\"])");
}

#[test]
fn binary_decimal_and_group_formats() {
    // 1234.5 as .NET stores it: mantissa 12345, scale 1, little-endian parts
    eq(
        "BinaryFormat.Decimal(#binary({57, 48, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0}))",
        "1234.5",
    );
    eq(
        "BinaryFormat.Decimal(#binary({5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 128}))",
        "-0.05",
    );
    // a scale above 28 or stray flag bits are not a decimal; too few bytes is an error
    fails("BinaryFormat.Decimal(#binary({1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 29, 0}))");
    fails("BinaryFormat.Decimal(#binary({1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0}))");
    fails("BinaryFormat.Decimal(#binary({1, 2, 3}))");

    // the reference's first example: duplicates and unknown keys go to `extra`
    let g1 = "BinaryFormat.Group(BinaryFormat.Byte, {\
        {1, BinaryFormat.Byte, BinaryOccurrence.Required}, \
        {2, BinaryFormat.Byte, BinaryOccurrence.Repeating}, \
        {3, BinaryFormat.Byte, BinaryOccurrence.Optional}, \
        {4, BinaryFormat.Byte, BinaryOccurrence.Repeating}}, \
        (key) => BinaryFormat.Byte)";
    eq(
        &format!("{g1}(#binary({{1, 11, 2, 22, 2, 22, 5, 55, 1, 11}}))"),
        "{11, {22, 22}, null, {}}",
    );
    // the second: defaults, and a transform applied to the values read
    let g2 = "BinaryFormat.Group(BinaryFormat.Byte, {\
        {1, BinaryFormat.Byte, BinaryOccurrence.Repeating, 0, (list) => List.Sum(list)}, \
        {2, BinaryFormat.Byte, BinaryOccurrence.Optional, 123}})";
    eq(&format!("{g2}(#binary({{1, 101, 1, 102}}))"), "{203, 123}");
    eq(&format!("{g2}(#binary({{}}))"), "{0, 123}");
    // without `extra` an unexpected key is an error; a missing required item too
    fails(&format!("{g2}(#binary({{9, 1}}))"));
    fails(&format!("{g1}(#binary({{2, 22}}))"));
    // the last key ends the group
    eq(
        "BinaryFormat.Group(BinaryFormat.Byte, {{1, BinaryFormat.Byte, BinaryOccurrence.Repeating}}, \
         null, 0)(#binary({1, 5, 0, 1, 6}))",
        "{{5}}",
    );
    fails("BinaryFormat.Group(BinaryFormat.Byte, {{1, BinaryFormat.Byte}})");
}

#[test]
fn random_lists_repeat_with_a_seed() {
    eq("List.Random(3, 2) = List.Random(3, 2)", "true");
    eq("List.Random(3, 2) = List.Random(3, 5)", "false");
    eq("List.Count(List.Random(4, 1))", "4");
    eq(
        "List.MatchesAll(List.Random(200, 9), each _ >= 0 and _ < 1)",
        "true",
    );
    eq("List.Random(0, 1)", "{}");
    fails("List.Random(-1, 1)");
    fails("List.Random(2, 1.5)");
    // without a seed the caller's clock seeds it, so two calls differ; without a clock it is
    // unsupported
    let opts = SourceOptions {
        clock_utc_ms: Some(46_000 * 86_400_000),
        clock_local_offset_minutes: Some(0),
        ..SourceOptions::default()
    };
    let e = "#table({\"OK\"}, {{List.Random(3) <> List.Random(3)}})";
    let got = load_m_with(e, &opts).map(|t| t.columns()[0].values.clone());
    assert_eq!(got.ok(), Some(vec![CellValue::Bool(true)]));
    assert!(load_m_with(e, &SourceOptions::default()).is_err());
}

#[test]
fn views_are_their_rows_with_their_type() {
    // the reference's example
    let v = "Table.View(null, [GetType = () => type table [CustomerID = number, Name = text, \
             Phone = nullable text], GetRows = () => Table.FromRecords({[CustomerID = 1, \
             Name = \"Bob\", Phone = \"123-4567\"]}), GetRowCount = () => 1])";
    eq(
        &format!("Table.ToRecords({v})"),
        "{[CustomerID = 1, Name = \"Bob\", Phone = \"123-4567\"]}",
    );
    eq(
        &format!("Table.RowCount(Table.SelectRows({v}, each [CustomerID] = 1))"),
        "1",
    );
    // the type's names apply by position; missing handlers fall back to the table
    eq(
        "Table.ColumnNames(Table.View(#table({\"a\"}, {{1}}), [GetType = () => type table [B = number]]))",
        "{\"B\"}",
    );
    eq("Table.View(#table({\"a\"}, {{1}}), [])", "#table({\"a\"}, {{1}})");
    // a failing handler falls back when there is a table, and fails without one
    eq(
        "Table.View(#table({\"a\"}, {{1}}), [GetRows = () => error \"no\"])",
        "#table({\"a\"}, {{1}})",
    );
    fails("Table.View(null, [GetType = () => type table [a = number], GetRows = () => error \"no\"])");
    fails("Table.View(null, [GetRows = () => #table({\"a\"}, {{1}})])");
    fails("Table.View(#table({\"a\"}, {{1}}), [GetRows = 1])");
    // a view function is its function
    eq("Table.ViewFunction((x) => x + 1)(2)", "3");
}

const PEOPLE: &str = "Table.FromRecords({[CustomerID = 1, FirstName1 = \"Bob\", Phone = \"555-1234\"], \
    [CustomerID = 2, FirstName1 = \"Robert\", Phone = \"555-4567\"]})";
const STATES: &str = "Table.FromRecords({[CustomerStateID = 1, FirstName2 = \"Bob\", State = \"TX\"], \
    [CustomerStateID = 2, FirstName2 = \"bOB\", State = \"CA\"]})";

/// How many rows a fuzzy join of one-row tables `a` and `b` gives, with options `o`.
fn pair(a: &str, b: &str, o: &str) -> String {
    format!(
        "Table.RowCount(Table.FuzzyJoin(#table({{\"k\"}}, {{{{\"{a}\"}}}}), \"k\", \
         #table({{\"m\"}}, {{{{\"{b}\"}}}}), \"m\", null, {o}))"
    )
}

#[test]
fn fuzzy_joins_match_similar_texts() {
    // the reference's example
    let j = format!(
        "Table.FuzzyJoin({PEOPLE}, {{\"FirstName1\"}}, {STATES}, {{\"FirstName2\"}}, JoinKind.LeftOuter, \
         [IgnoreCase = true, IgnoreSpace = false])"
    );
    eq(&format!("Table.RowCount({j})"), "3");
    eq(&format!("{j}[State]"), "{\"TX\", \"CA\", null}");
    eq(&format!("{j}[FirstName1]"), "{\"Bob\", \"Bob\", \"Robert\"}");
    // inner by default; IgnoreCase false keeps only the exact match
    let inner = format!(
        "Table.FuzzyJoin({PEOPLE}, \"FirstName1\", {STATES}, \"FirstName2\", null, [IgnoreCase = false])"
    );
    eq(&format!("{inner}[State]"), "{\"TX\"}");
    // NumberOfMatches and the similarity column
    let one = format!(
        "Table.FuzzyJoin({PEOPLE}, \"FirstName1\", {STATES}, \"FirstName2\", JoinKind.Inner, \
         [NumberOfMatches = 1, SimilarityColumnName = \"Score\"])"
    );
    eq(&format!("{one}[Score]"), "{1}");
    // a near spelling passes the default threshold, a far one does not
    eq(&pair("Seattle", "Seatle", "null"), "1");
    eq(&pair("Seattle", "Vancouver", "null"), "0");
    eq(&pair("New York", "newyork", "null"), "1");
    eq(&pair("New York", "newyork", "[IgnoreSpace = false]"), "0");
    eq(&pair("Seattle", "Seatle", "[Threshold = 1]"), "0");
    // a transformation table maps a text before comparing
    eq(
        &pair(
            "NYC",
            "New York",
            "[TransformationTable = #table({\"From\", \"To\"}, {{\"nyc\", \"New York\"}})]",
        ),
        "1",
    );
    // the reference's nested example: left outer by default, an empty table without a match
    let n = format!(
        "Table.FuzzyNestedJoin({PEOPLE}, {{\"FirstName1\"}}, {STATES}, {{\"FirstName2\"}}, \"NestedTable\", \
         JoinKind.LeftOuter, [IgnoreCase = true, IgnoreSpace = false])"
    );
    eq(
        &format!("List.Transform({n}[NestedTable], Table.RowCount)"),
        "{2, 0}",
    );
    eq(&format!("{n}[NestedTable]{{0}}[State]"), "{\"TX\", \"CA\"}");
    fails(&format!(
        "Table.FuzzyJoin({PEOPLE}, \"CustomerID\", {STATES}, \"CustomerStateID\")"
    ));
    fails(&format!(
        "Table.FuzzyJoin({PEOPLE}, \"FirstName1\", {STATES}, \"FirstName2\", null, [Threshold = 2])"
    ));
}

#[test]
fn fuzzy_group_gathers_similar_keys() {
    // the reference's example
    let t = "Table.FromRecords({[EmployeeID = 1, Location = \"Seattle\"], [EmployeeID = 2, Location = \"seattl\"], \
             [EmployeeID = 3, Location = \"Vancouver\"], [EmployeeID = 4, Location = \"Seatle\"], \
             [EmployeeID = 5, Location = \"vancover\"], [EmployeeID = 6, Location = \"Seattle\"], \
             [EmployeeID = 7, Location = \"Vancouver\"]})";
    eq(
        &format!(
            "Table.ToRecords(Table.FuzzyGroup({t}, \"Location\", {{\"Count\", each Table.RowCount(_)}}, \
             [IgnoreCase = true, IgnoreSpace = true]))"
        ),
        "{[Location = \"Seattle\", Count = 4], [Location = \"Vancouver\", Count = 3]}",
    );
    // a threshold of 1 groups only equal keys (case still ignored)
    eq(
        &format!(
            "Table.RowCount(Table.FuzzyGroup({t}, \"Location\", {{\"Count\", each Table.RowCount(_)}}, \
             [Threshold = 1]))"
        ),
        "5",
    );
    // null keys group together
    eq(
        "Table.RowCount(Table.FuzzyGroup(#table({\"k\"}, {{null}, {\"a\"}, {null}}), \"k\", {}))",
        "2",
    );
}
