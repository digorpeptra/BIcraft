//! The library functions of G108's sixth lot (2026-12-11): `Arrow.Document`, `Arrow.FromBinary`
//! and `Arrow.ToBinary`, and `Excel.CurrentWorkbook`'s refusal (`Value.NativeQuery` is tested with the connectors, `tests_connect.rs`).
//! The M reference describes none of the Arrow functions: the cases are BIcraft's reading and
//! hostile inputs; none was compared with Desktop or with another Arrow implementation.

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

const TYPED: &str = "#table(type table [I = Int64.Type, N = number, T = text, L = logical, D = date, \
     DT = datetime, Z = datetimezone, Tm = time, Du = duration, B = binary], {\
     {-9007199254740991, 1.5, \"é\", true, #date(2026, 12, 11), #datetime(2026, 12, 11, 13, 4, 5.25), \
      #datetimezone(2026, 12, 11, 13, 4, 5, 0, 0), #time(13, 4, 5), #duration(1, 2, 3, 4.5), #binary({1, 2})}, \
     {null, null, null, null, null, null, null, null, null, null}, \
     {0, -0.125, \"\", false, #date(1900, 1, 1), #datetime(1969, 12, 31, 23, 59, 59), \
      #datetimezone(1970, 1, 1, 0, 0, 0, 0, 0), #time(0, 0, 0), #duration(-1, 0, 0, 0), #binary({})}})";

#[test]
fn arrow_tables_round_trip_with_their_types() {
    let back = format!("Arrow.Document(Arrow.ToBinary({TYPED}))");
    eq(&back, TYPED);
    eq(&format!("Arrow.FromBinary(Arrow.ToBinary({TYPED}))"), TYPED);
    eq(
        &format!("Table.Schema({back})[Kind]"),
        "{\"number\", \"number\", \"text\", \"logical\", \"date\", \"datetime\", \"datetimezone\", \
         \"time\", \"duration\", \"binary\"}",
    );
    // a whole-number type is written as integers, which read back as Int64.Type
    eq(
        &format!("Type.Is(Type.TableColumn(Value.Type({back}), \"I\"), Int64.Type)"),
        "true",
    );
    // a datetimezone is written as its instant in UTC
    eq(
        "Arrow.Document(Arrow.ToBinary(#table({\"Z\"}, {{#datetimezone(2026, 12, 11, 14, 4, 5, 1, 0)}}))){0}[Z]",
        "#datetimezone(2026, 12, 11, 13, 4, 5, 0, 0)",
    );
}

/// The digits of a second below the millisecond are written, in the unit that has them, and read back.
#[test]
fn arrow_keeps_times_to_the_tick() {
    for digits in ["5.123", "5.123456", "5.1234567"] {
        let t = format!(
            "#table({{\"D\", \"Z\", \"T\", \"S\"}}, {{{{#datetime(1961, 5, 3, 1, 2, {digits}), \
             #datetimezone(2024, 5, 3, 1, 2, {digits}, 0, 0), #time(1, 2, {digits}), \
             #duration(-1, 0, 0, {digits})}}, {{null, null, null, null}}}})"
        );
        eq(
            &format!("Table.ToRows(Arrow.Document(Arrow.ToBinary({t})))"),
            &format!("Table.ToRows({t})"),
        );
    }
    // past the years nanoseconds hold, a microsecond is the last digit
    eq(
        "Arrow.Document(Arrow.ToBinary(#table({\"D\"}, {{#datetime(9999, 5, 3, 1, 2, 5.1234567)}}))){0}[D]",
        "#datetime(9999, 5, 3, 1, 2, 5.123456)",
    );
}

#[test]
fn untyped_columns_take_their_values_kind() {
    eq(
        "Arrow.Document(Arrow.ToBinary(#table({\"A\", \"B\", \"C\"}, {{1, \"x\", null}, {2.5, null, null}})))",
        "#table({\"A\", \"B\", \"C\"}, {{1, \"x\", null}, {2.5, null, null}})",
    );
    eq(
        "Table.RowCount(Arrow.Document(Arrow.ToBinary(#table({\"A\"}, {}))))",
        "0",
    );
}

#[test]
fn arrow_errors() {
    // not Arrow bytes, cut bytes: catchable format errors
    fails("Arrow.Document(#binary({1, 2, 3}))");
    fails("Arrow.Document(Binary.Range(Arrow.ToBinary(#table({\"A\"}, {{1}})), 0, 20))");
    // a fraction in a whole-number column, a list in a cell
    fails("Arrow.ToBinary(#table(type table [I = Int64.Type], {{1.5}}))");
    let r = load_m("Arrow.ToBinary(#table({\"A\"}, {{{1}}}))", &Limits::default());
    assert!(
        matches!(&r, Err(Error::UnsupportedSource(m)) if m.contains("List")),
        "{r:?}"
    );
    let r = load_m(
        "Arrow.ToBinary(#table({\"A\"}, {{1}, {\"x\"}}))",
        &Limits::default(),
    );
    assert!(
        matches!(&r, Err(Error::UnsupportedSource(m)) if m.contains("several kinds")),
        "{r:?}"
    );
    let r = load_m(
        "Arrow.Document(Arrow.ToBinary(#table({\"A\"}, {{1}})), [Mode = 1])",
        &Limits::default(),
    );
    assert!(matches!(&r, Err(Error::UnsupportedSource(_))), "{r:?}");
}

#[test]
fn the_current_workbook_is_refused_outside_excel() {
    let r = load_m("Excel.CurrentWorkbook()", &Limits::default());
    assert!(
        matches!(&r, Err(Error::UnsupportedSource(m)) if m.contains("outside Excel")),
        "{r:?}"
    );
}
