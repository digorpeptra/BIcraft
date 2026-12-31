//! Fuzz smoke test: mutated XML for Analysis answers (rowsets with their inline schema, SOAP
//! faults, exceptions inside the result, the multidimensional data sets of a cube's MDX query)
//! must give `Err` or rows, never a panic, a hang or an unbounded allocation. Mirrors the
//! `xmla_answers` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

/// The readers over one input (shared logic with the fuzz target), at most 10 000 rows; a
/// rowset read is also taken as a cube's dimensions, levels and measures, whose fields a
/// Navigator lists.
fn exercise(data: &[u8]) {
    if let Ok(rows) = bicraft_xmla::read_answer(data, 10_000)
        && let Ok(m) = bicraft_xmla::cube::meta(&rows, &rows, &rows, true)
    {
        let _ = bicraft_xmla::cube::fields(&m);
    }
    let _ = bicraft_xmla::read_mddataset(data, 10_000);
}

/// A data set of two measures by two rows, a missing cell and a cell holding an error.
const DATASET: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?><soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><ExecuteResponse xmlns="urn:schemas-microsoft-com:xml-analysis"><return><root xmlns="urn:schemas-microsoft-com:xml-analysis:mddataset" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><OlapInfo/><Axes><Axis name="Axis0"><Tuples><Tuple><Member Hierarchy="[Measures]"><UName>[Measures].[A]</UName><Caption>A</Caption></Member></Tuple><Tuple><Member Hierarchy="[Measures]"><UName>[Measures].[B]</UName><Caption>B</Caption></Member></Tuple></Tuples></Axis><Axis name="Axis1"><Tuples><Tuple><Member Hierarchy="[C].[City]"><UName>[C].[City].&amp;[Lyon]</UName><Caption>Lyon</Caption></Member></Tuple><Tuple><Member Hierarchy="[C].[City]"><UName>[C].[City].&amp;[Paris]</UName><Caption>Paris</Caption></Member></Tuple></Tuples></Axis><Axis name="SlicerAxis"><Tuples><Tuple/></Tuples></Axis></Axes><CellData><Cell CellOrdinal="0"><Value xsi:type="xsd:double">1.5</Value></Cell><Cell CellOrdinal="1"><Value xsi:type="xsd:long">2</Value></Cell><Cell CellOrdinal="3"><Value><Error><ErrorCode>1</ErrorCode><Description>bad cell</Description></Error></Value></Cell></CellData></root></return></ExecuteResponse></soap:Body></soap:Envelope>"#;

/// A rowset with a column of every type the reader maps, a null and an untyped column.
const ROWSET: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?><soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><ExecuteResponse xmlns="urn:schemas-microsoft-com:xml-analysis"><return><root xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:sql="urn:schemas-microsoft-com:xml-sql"><xsd:schema><xsd:complexType name="row"><xsd:sequence><xsd:element name="T_x005B_s_x005D_" sql:field="T[s]" type="xsd:string" minOccurs="0"/><xsd:element name="b" type="xsd:boolean"/><xsd:element name="i8" type="xsd:byte"/><xsd:element name="u8" type="xsd:unsignedByte"/><xsd:element name="i16" type="xsd:short"/><xsd:element name="i32" type="xsd:int"/><xsd:element name="i64" type="xsd:long"/><xsd:element name="u64" type="xsd:unsignedLong"/><xsd:element name="f" type="xsd:float"/><xsd:element name="d" type="xsd:double"/><xsd:element name="m" type="xsd:decimal"/><xsd:element name="dt" type="xsd:dateTime"/><xsd:element name="da" type="xsd:date"/><xsd:element name="t" type="xsd:time"/><xsd:element name="bin" type="xsd:base64Binary"/><xsd:element name="v"/><xsd:element name="r"><xsd:simpleType><xsd:restriction base="xsd:string"><xsd:maxLength value="10"/></xsd:restriction></xsd:simpleType></xsd:element></xsd:sequence></xsd:complexType></xsd:schema><row><T_x005B_s_x005D_>a &amp; b</T_x005B_s_x005D_><b>true</b><i8>-128</i8><u8>255</u8><i16>-32768</i16><i32>2147483647</i32><i64>-9223372036854775808</i64><u64>18446744073709551615</u64><f>1.5E3</f><d>-INF</d><m>-123.4567890123</m><dt>2026-01-05T10:20:30.1234567</dt><da>9999-12-31</da><t>23:59:59.999</t><bin>AQID</bin><v xsi:type="xsd:long">7</v><r>x</r></row><row><b>0</b><d>NaN</d><v xsi:type="xsd:dateTime">1899-12-30T00:00:00</v><i64 xsi:nil="true"/></row></root></return></ExecuteResponse></soap:Body></soap:Envelope>"#;
const FAULT: &[u8] = br#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><soap:Fault><faultcode>XMLAnalysisError.0xc10a0004</faultcode><faultstring>boom</faultstring><detail><Error ErrorCode="3238658052" Description="Query (1, 1) boom." Source="x"/></detail></soap:Fault></soap:Body></soap:Envelope>"#;
/// Column names escaped as `_xHHHH_` without `sql:field`, decoded from the element names.
const ESCAPED: &[u8] = br#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><ExecuteResponse xmlns="urn:schemas-microsoft-com:xml-analysis"><return><root xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsd="http://www.w3.org/2001/XMLSchema"><xsd:schema><xsd:complexType name="row"><xsd:sequence><xsd:element name="a_x0020_b_x00E9_" type="xsd:int"/><xsd:element name="_x005B_c_x005D_"/></xsd:sequence></xsd:complexType></xsd:schema><row><a_x0020_b_x00E9_>1</a_x0020_b_x00E9_></row></root></return></ExecuteResponse></soap:Body></soap:Envelope>"#;
const EXCEPTION: &[u8] = br#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><ExecuteResponse xmlns="urn:schemas-microsoft-com:xml-analysis"><return><root xmlns="urn:schemas-microsoft-com:xml-analysis:empty"><Exception xmlns="urn:schemas-microsoft-com:xml-analysis:exception"/><Messages xmlns="urn:schemas-microsoft-com:xml-analysis:exception"><Error ErrorCode="1" Description="gone"/></Messages></root></return></ExecuteResponse></soap:Body></soap:Envelope>"#;

/// One rowset holding every column a cube's fields read: a dimension, a hierarchy's levels (its
/// All level too) and measures, one with a display folder.
const LEVELS: &[u8] = br#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><DiscoverResponse xmlns="urn:schemas-microsoft-com:xml-analysis"><return><root xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsd="http://www.w3.org/2001/XMLSchema"><xsd:schema><xsd:complexType name="row"><xsd:sequence><xsd:element name="DIMENSION_UNIQUE_NAME" type="xsd:string"/><xsd:element name="DIMENSION_TYPE" type="xsd:short"/><xsd:element name="HIERARCHY_UNIQUE_NAME" type="xsd:string"/><xsd:element name="LEVEL_UNIQUE_NAME" type="xsd:string"/><xsd:element name="LEVEL_TYPE" type="xsd:int"/><xsd:element name="LEVEL_CAPTION" type="xsd:string"/><xsd:element name="MEASURE_NAME" type="xsd:string"/><xsd:element name="MEASURE_UNIQUE_NAME" type="xsd:string"/><xsd:element name="MEASURE_DISPLAY_FOLDER" type="xsd:string"/><xsd:element name="DATA_TYPE" type="xsd:unsignedShort"/></xsd:sequence></xsd:complexType></xsd:schema><row><DIMENSION_UNIQUE_NAME>[C]</DIMENSION_UNIQUE_NAME><DIMENSION_TYPE>3</DIMENSION_TYPE><HIERARCHY_UNIQUE_NAME>[C].[Geo]</HIERARCHY_UNIQUE_NAME><LEVEL_UNIQUE_NAME>[C].[Geo].[(All)]</LEVEL_UNIQUE_NAME><LEVEL_TYPE>1</LEVEL_TYPE><MEASURE_NAME>A</MEASURE_NAME><MEASURE_UNIQUE_NAME>[Measures].[A]</MEASURE_UNIQUE_NAME><DATA_TYPE>5</DATA_TYPE></row><row><DIMENSION_UNIQUE_NAME>[C]</DIMENSION_UNIQUE_NAME><HIERARCHY_UNIQUE_NAME>[C].[Geo]</HIERARCHY_UNIQUE_NAME><LEVEL_UNIQUE_NAME>[C].[Geo].[City]]x]</LEVEL_UNIQUE_NAME><LEVEL_TYPE>0</LEVEL_TYPE><LEVEL_CAPTION>City</LEVEL_CAPTION><MEASURE_UNIQUE_NAME>[Measures].[B]</MEASURE_UNIQUE_NAME><MEASURE_DISPLAY_FOLDER>F\\G</MEASURE_DISPLAY_FOLDER></row></root></return></DiscoverResponse></soap:Body></soap:Envelope>"#;

fn seeds() -> Vec<Vec<u8>> {
    vec![
        LEVELS.to_vec(),
        ROWSET.to_vec(),
        FAULT.to_vec(),
        EXCEPTION.to_vec(),
        ESCAPED.to_vec(),
        DATASET.to_vec(),
        b"<soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\"><soap:Body><DiscoverResponse xmlns=\"urn:schemas-microsoft-com:xml-analysis\"><return/></DiscoverResponse></soap:Body></soap:Envelope>".to_vec(),
    ]
}

#[test]
fn xmla_answers() {
    let seeds = seeds();
    let levels = bicraft_xmla::read_answer(LEVELS, 10_000).unwrap();
    let meta = bicraft_xmla::cube::meta(&levels, &levels, &levels, true).unwrap();
    let fields = bicraft_xmla::cube::fields(&meta).unwrap();
    assert_eq!(
        (fields.dimensions.len(), fields.measures.len()),
        (1, 2),
        "the seed's fields read"
    );
    let rows = bicraft_xmla::read_answer(ROWSET, 10_000).unwrap();
    assert_eq!(rows.columns.len(), 17);
    assert_eq!(rows.rows.len(), 2);
    assert!(bicraft_xmla::read_answer(FAULT, 10_000).is_err());
    let names = bicraft_xmla::read_answer(ESCAPED, 10_000).unwrap().columns;
    assert_eq!(names.first().map(|c| c.name.as_str()), Some("a b\u{e9}"));
    let set = bicraft_xmla::read_mddataset(DATASET, 10_000).unwrap();
    assert_eq!(
        (
            set.columns.len(),
            set.rows.as_ref().map(Vec::len),
            set.cells.len()
        ),
        (2, Some(2), 3)
    );
    assert!(bicraft_xmla::read_mddataset(DATASET, 1).is_err());
    let dict: &[&[u8]] = &[
        b"<row>",
        b"</row>",
        b"xsi:type=\"xsd:",
        b"xsi:nil=\"true\"",
        b"type=\"xsd:dateTime\"",
        b"sql:field=\"",
        b"_x005B_",
        b"_x",
        b"_x00",
        b"&amp;",
        b"&#x0;",
        b"<!DOCTYPE x [<!ENTITY a \"aaaaaaaaaa\">]>",
        b"<soap:Fault>",
        b"<Exception/>",
        b"<xsd:element name=\"",
        b"9999-99-99T99:99:99.9999999999",
        b"18446744073709551616",
        b"<Tuple>",
        b"</Tuple>",
        b"<Member Hierarchy=\"[x]\"><UName>[x]</UName><Caption>x</Caption></Member>",
        b"CellOrdinal=\"",
        b"<Axis name=\"Axis1\">",
        b"<Error><Description>",
        b"<LEVEL_UNIQUE_NAME>[a].[b]]",
        b"<LEVEL_TYPE>1</LEVEL_TYPE>",
        b"<DIMENSION_TYPE>2</DIMENSION_TYPE>",
        b"<MEASURE_DISPLAY_FOLDER>",
    ];
    let mut dict = dict.to_vec();
    dict.extend_from_slice(smoke::JSON_DICT);
    smoke::run("xmla_answers", &seeds, &dict, 50000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
