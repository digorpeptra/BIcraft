//! The transforms of `transform_more.rs`: each step, added after a synthetic `#table`, evaluates to
//! the table the M function reference describes.

use super::steps::{self, insert_step};
use super::transform::{FilterOp, Literal, SplitAt, SplitTo, Transform};
use super::transform_more::{
    Argument, Arithmetic, COLUMN_OPS, ColumnOp, More, OpArgs, Operand, Rule, Transition,
};
use super::*;
use CellValue::{Int, Null, Real, Text};
use serde_json::json;

fn lim() -> Limits {
    Limits::default()
}

fn s(x: &str) -> CellValue {
    Text(x.into())
}

fn col(t: &TableData, name: &str) -> Vec<CellValue> {
    t.columns()
        .iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("no column {name}: {:?}", names(t)))
        .values
        .clone()
}

fn names(t: &TableData) -> Vec<String> {
    t.columns().iter().map(|c| c.name.clone()).collect()
}

/// The M of `x` added after the last step of `q`.
fn add(q: &str, x: More) -> String {
    let t = Transform::More(x);
    let st = steps::steps(q, &lim()).unwrap();
    let prev = st.last().unwrap().name.clone();
    let m = t.m(&prev).unwrap();
    insert_step(q, None, &st.free_name(&t.step_name()), &m, &lim()).unwrap()
}

fn apply(q: &str, x: More) -> TableData {
    let m = add(q, x);
    load_m(&m, &lim()).unwrap_or_else(|e| panic!("{e}\n{m}"))
}

const T: &str = "let\n    Source = #table(type table [Name = text, Qty = Int64.Type, City = text, Price = number, Day = date], {{\" ann \", 1, \"Paris\", 1.256, #date(2024, 1, 31)}, {\"BOB\", null, null, -2.5, #date(2024, 5, 4)}, {\"carl\", 3, \"Lyon\", 10, #date(2023, 12, 25)}, {\"dee\", null, null, 4, #date(2024, 7, 1)}, {\"eve\", 5, \"Nice\", 0.5, #date(2024, 2, 29)}})\nin\n    Source";

#[test]
fn remove_and_keep_rows() {
    let n = |x| apply(T, x).row_count();
    assert_eq!(n(More::RemoveTopRows(2)), 3);
    assert_eq!(col(&apply(T, More::RemoveTopRows(2)), "Qty")[0], Int(3));
    assert_eq!(n(More::RemoveBottomRows(1)), 4);
    assert_eq!(n(More::KeepTopRows(2)), 2);
    assert_eq!(col(&apply(T, More::KeepBottomRows(2)), "Qty"), [Null, Int(5)]);
    let t = apply(T, More::KeepRange { first: 2, count: 2 });
    assert_eq!(col(&t, "Name"), [s("BOB"), s("carl")]);
    // from row 2: remove 1, keep 1 → rows 1, 3, 5
    let t = apply(
        T,
        More::RemoveAlternateRows {
            first: 2,
            remove: 1,
            keep: 1,
        },
    );
    assert_eq!(col(&t, "Qty"), [Int(1), Int(3), Int(5)]);
    assert!(More::RemoveTopRows(0).m("Source").is_err());
    assert!(More::KeepRange { first: 0, count: 1 }.m("Source").is_err());
}

#[test]
fn blank_rows_errors_and_fill() {
    let q =
        "let Source = #table({\"A\", \"B\"}, {{1, \"x\"}, {null, \"\"}, {null, null}, {4, null}}) in Source";
    let t = apply(q, More::RemoveBlankRows);
    assert_eq!(col(&t, "A"), [Int(1), Int(4)]);
    let t = apply(q, More::FillDown(vec!["A".into()]));
    assert_eq!(col(&t, "A"), [Int(1), Int(1), Int(1), Int(4)]);
    let t = apply(q, More::FillUp(vec!["A".into()]));
    assert_eq!(col(&t, "A"), [Int(1), Int(4), Int(4), Int(4)]);
    let e = "let Source = #table({\"A\", \"B\"}, {{1, 2}, {3, 4}}), Typed = Table.TransformColumns(Source, {{\"A\", each if _ = 3 then error \"bad\" else _}}) in Typed";
    assert_eq!(apply(e, More::RemoveErrors(vec!["A".into()])).row_count(), 1);
    assert_eq!(apply(e, More::RemoveErrors(vec![])).row_count(), 1);
    assert_eq!(apply(e, More::KeepErrors(vec!["A".into()])).row_count(), 1);
    let t = apply(
        e,
        More::ReplaceErrors {
            columns: vec!["A".into()],
            value: Literal::Number(0.0),
        },
    );
    assert_eq!(col(&t, "A"), [Int(1), Int(0)]);
}

#[test]
fn table_shapes() {
    let q = "let Source = #table({\"A\", \"B\"}, {{1, \"x\"}, {2, \"y\"}}) in Source";
    assert_eq!(col(&apply(q, More::ReverseRows), "A"), [Int(2), Int(1)]);
    let t = apply(q, More::Transpose);
    assert_eq!(t.row_count(), 2);
    assert_eq!(names(&t), ["Column1", "Column2"]);
    let t = apply(q, More::DemoteHeaders);
    assert_eq!(t.row_count(), 3);
    assert_eq!(col(&t, "Column1")[0], s("A"));
    let t = apply(q, More::ReorderColumns(vec!["B".into(), "A".into()]));
    assert_eq!(names(&t), ["B", "A"]);
    let t = apply(
        q,
        More::DuplicateColumn {
            column: "B".into(),
            name: "B - Copy".into(),
        },
    );
    assert_eq!(names(&t), ["A", "B", "B - Copy"]);
    assert_eq!(col(&t, "B - Copy"), [s("x"), s("y")]);
    let t = apply(
        q,
        More::AddIndex {
            name: "Index".into(),
            start: 1,
            step: 1,
        },
    );
    assert_eq!(col(&t, "Index"), [Int(1), Int(2)]);
}

#[test]
fn merge_and_conditional_columns() {
    let t = apply(
        T,
        More::MergeColumns {
            columns: vec!["City".into(), "Qty".into()],
            delimiter: "-".into(),
            name: "Merged".into(),
            add: false,
        },
    );
    assert_eq!(names(&t), ["Name", "Merged", "Price", "Day"]);
    assert_eq!(col(&t, "Merged")[0], s("Paris-1"));
    let t = apply(
        T,
        More::MergeColumns {
            columns: vec!["Name".into(), "Qty".into()],
            delimiter: "/".into(),
            name: "Both".into(),
            add: true,
        },
    );
    assert_eq!(col(&t, "Both")[2], s("carl/3"));
    assert_eq!(col(&t, "Both")[1], s("BOB"), "null parts are left out");
    let t = apply(
        T,
        More::ConditionalColumn {
            name: "Size".into(),
            rules: vec![
                Rule {
                    column: "Qty".into(),
                    op: FilterOp::Greater,
                    value: Operand::Value(Literal::Number(2.0)),
                    output: Operand::Value(Literal::Text("big".into())),
                },
                Rule {
                    column: "City".into(),
                    op: FilterOp::Equals,
                    value: Operand::Value(Literal::Text("Paris".into())),
                    output: Operand::Value(Literal::Text("paris".into())),
                },
            ],
            otherwise: Operand::Value(Literal::Null),
        },
    );
    assert_eq!(col(&t, "Size"), [s("paris"), Null, s("big"), Null, s("big")]);
    // another column as the result, and as what is compared (G67)
    let t = apply(
        T,
        More::ConditionalColumn {
            name: "Where".into(),
            rules: vec![Rule {
                column: "Name".into(),
                op: FilterOp::Equals,
                value: Operand::Column("Name".into()),
                output: Operand::Column("City".into()),
            }],
            otherwise: Operand::Column("Name".into()),
        },
    );
    assert_eq!(col(&t, "Where"), col(&t, "City"));
}

fn op(name: &str, a: OpArgs) -> ColumnOp {
    ColumnOp::from_name(name, &a).unwrap()
}

fn in_place(name: &str, a: OpArgs, column: &str) -> Vec<CellValue> {
    let t = apply(
        T,
        More::ColumnOp {
            op: op(name, a),
            columns: vec![column.into()],
            add: false,
            name: None,
        },
    );
    col(&t, column)
}

fn added(name: &str, a: OpArgs, column: &str) -> (Vec<String>, Vec<CellValue>) {
    let o = op(name, a);
    let new = o.column_name();
    let t = apply(
        T,
        More::ColumnOp {
            op: o,
            columns: vec![column.into()],
            add: true,
            name: None,
        },
    );
    (names(&t), col(&t, new))
}

#[test]
fn text_operations() {
    let none = OpArgs::default;
    let text = |t: &str| OpArgs {
        text: Some(t.into()),
        ..OpArgs::default()
    };
    let count = |n| OpArgs {
        count: Some(n),
        ..OpArgs::default()
    };
    assert_eq!(in_place("lower", none(), "Name")[1], s("bob"));
    assert_eq!(in_place("upper", none(), "Name")[2], s("CARL"));
    assert_eq!(in_place("proper", none(), "Name")[2], s("Carl"));
    assert_eq!(in_place("trim", none(), "Name")[0], s("ann"));
    assert_eq!(in_place("prefix", text("x-"), "Name")[1], s("x-BOB"));
    assert_eq!(in_place("suffix", text("!"), "Name")[1], s("BOB!"));
    assert_eq!(in_place("length", none(), "Name")[0], Int(5));
    assert_eq!(in_place("first_chars", count(2), "City")[0], s("Pa"));
    assert_eq!(in_place("first_chars", count(2), "City")[1], Null);
    assert_eq!(in_place("last_chars", count(2), "City")[2], s("on"));
    let range = OpArgs {
        start: Some(1),
        count: Some(2),
        ..OpArgs::default()
    };
    assert_eq!(in_place("text_range", range, "City")[0], s("ar"));
    assert_eq!(in_place("before_delimiter", text("r"), "City")[0], s("Pa"));
    assert_eq!(in_place("after_delimiter", text("r"), "City")[0], s("is"));
    let (n, v) = added("upper", none(), "City");
    assert_eq!(n.last().map(String::as_str), Some("UPPERCASE"));
    assert_eq!(v[2], s("LYON"));
    assert!(ColumnOp::from_name("prefix", &none()).is_err());
    assert!(ColumnOp::from_name("nope", &none()).is_err());
}

#[test]
fn number_operations() {
    let none = OpArgs::default;
    let number = |n| OpArgs {
        number: Some(n),
        ..OpArgs::default()
    };
    let digits = |n| OpArgs {
        count: Some(n),
        ..OpArgs::default()
    };
    assert_eq!(in_place("round", digits(2), "Price")[0], Real(1.26));
    assert_eq!(in_place("round_up", none(), "Price")[0], Int(2));
    assert_eq!(in_place("round_down", none(), "Price")[1], Int(-3));
    assert_eq!(in_place("abs", none(), "Price")[1], Real(2.5));
    assert_eq!(in_place("add", number(1.0), "Qty")[0], Real(2.0));
    assert_eq!(in_place("subtract", number(1.0), "Qty")[2], Real(2.0));
    assert_eq!(in_place("multiply", number(2.0), "Price")[1], Real(-5.0));
    assert_eq!(in_place("divide", number(2.0), "Price")[2], Real(5.0));
    assert!(ColumnOp::from_name("divide", &number(0.0)).is_err());
    let (_, v) = added("multiply", number(10.0), "Qty");
    assert_eq!(v[2], Real(30.0));
}

#[test]
fn date_operations() {
    let none = OpArgs::default;
    assert_eq!(in_place("year", none(), "Day")[2], Int(2023));
    assert_eq!(in_place("month", none(), "Day")[1], Int(5));
    assert_eq!(in_place("day", none(), "Day")[0], Int(31));
    assert_eq!(in_place("quarter", none(), "Day")[3], Int(3));
    assert_eq!(in_place("month_name", none(), "Day")[0], s("January"));
    assert_eq!(in_place("day_name", none(), "Day")[1], s("Saturday"));
    assert_eq!(in_place("day_of_year", none(), "Day")[4], Int(60));
    let (n, v) = added("year", none(), "Day");
    assert_eq!(n.last().map(String::as_str), Some("Year"));
    assert_eq!(v[0], Int(2024));
    let start = in_place("start_of_month", none(), "Day");
    let first = load_m("#table({\"D\"}, {{#date(2024, 1, 1)}})", &lim()).unwrap();
    assert_eq!(start[0], col(&first, "D")[0]);
    let dt =
        "let Source = #table(type table [At = datetime], {{#datetime(2024, 3, 9, 14, 25, 30)}}) in Source";
    let one = |o: &str| {
        let t = apply(
            dt,
            More::ColumnOp {
                op: op(o, none()),
                columns: vec!["At".into()],
                add: false,
                name: None,
            },
        );
        col(&t, "At")[0].clone()
    };
    assert_eq!(one("hour"), Int(14));
    assert_eq!(one("minute"), Int(25));
    assert_eq!(one("second"), Real(30.0));
    assert_eq!(one("year"), Int(2024));
    let d = load_m("#table({\"D\"}, {{#date(2024, 3, 9)}})", &lim()).unwrap();
    assert_eq!(one("date_only"), col(&d, "D")[0]);
}

/// Every operation name builds, writes M that parses, and names its step.
#[test]
fn every_operation_writes_m() {
    let a = OpArgs {
        text: Some(",".into()),
        end: Some(";".into()),
        count: Some(2),
        start: Some(0),
        number: Some(3.0),
    };
    for (name, _) in COLUMN_OPS {
        let o = ColumnOp::from_name(name, &a).unwrap();
        assert_eq!(o.name(), name);
        for add in [false, true] {
            let x = More::ColumnOp {
                op: o.clone(),
                columns: vec!["Name".into()],
                add,
                name: None,
            };
            let m = add_m(x);
            assert!(steps::steps(&m, &lim()).is_ok(), "{name}: {m}");
        }
    }
}

fn add_m(x: More) -> String {
    add(T, x)
}

#[test]
fn dates_in_filters() {
    let t = load_m(&add_filter(Literal::Date(2024, 5, 4)), &lim()).unwrap();
    assert_eq!(t.row_count(), 1);
    let q = "let Source = #table(type table [At = datetime], {{#datetime(2024, 3, 9, 14, 25, 30)}, {#datetime(2024, 3, 9, 0, 0, 0)}}) in Source";
    let f = Transform::FilterValues {
        column: "At".into(),
        values: vec![Literal::DateTime(2024, 3, 9, 0, 0, 0)],
        exclude: false,
    };
    let m = f.m("Source").unwrap();
    let out = insert_step(q, None, "Filtered Rows", &m, &lim()).unwrap();
    assert_eq!(load_m(&out, &lim()).unwrap().row_count(), 1);
}

#[test]
fn durations_in_filters_write_duration_literals() {
    let q = "let Source = #table(type table [D = duration], {{#duration(1, 12, 0, 0)}, {#duration(0, 6, 0, 0)}, {#duration(3, 0, 0, 0)}}) in Source";
    let f = Transform::FilterRows {
        column: "D".into(),
        op: FilterOp::GreaterOrEqual,
        value: Literal::duration(1.5).unwrap(),
        and: Some((FilterOp::Less, Literal::duration(3.0).unwrap())),
    };
    let m = f.m("Source").unwrap();
    assert_eq!(
        m,
        "Table.SelectRows(Source, each [D] >= #duration(1, 12, 0, 0) and [D] < #duration(3, 0, 0, 0))"
    );
    let out = insert_step(q, None, "Filtered Rows", &m, &lim()).unwrap();
    assert_eq!(load_m(&out, &lim()).unwrap().row_count(), 1);
    // a negative duration takes the sign on each part
    let f = Transform::FilterValues {
        column: "D".into(),
        values: vec![Literal::duration(-0.5).unwrap()],
        exclude: false,
    };
    assert_eq!(
        f.m("Source").unwrap(),
        "Table.SelectRows(Source, each ([D] = #duration(0, -12, 0, 0)))"
    );
    assert!(Literal::duration(f64::NAN).is_none());
}

fn add_filter(v: Literal) -> String {
    let f = Transform::FilterValues {
        column: "Day".into(),
        values: vec![v],
        exclude: false,
    };
    let m = f.m("Source").unwrap();
    insert_step(T, None, "Filtered Rows", &m, &lim()).unwrap()
}

/// One operation over one column of `q`, in place: the column's values.
fn over(q: &str, name: &str, a: OpArgs, column: &str) -> Vec<CellValue> {
    let t = apply(
        q,
        More::ColumnOp {
            op: op(name, a),
            columns: vec![column.into()],
            add: false,
            name: None,
        },
    );
    col(&t, column)
}

fn close(v: &CellValue, x: f64) -> bool {
    match v {
        Real(r) => (r - x).abs() < 1e-9,
        Int(i) => (*i as f64 - x).abs() < 1e-9,
        _ => false,
    }
}

#[test]
fn standard_scientific_trigonometry_and_information() {
    use CellValue::Bool;
    let none = OpArgs::default;
    let number = |n| OpArgs {
        number: Some(n),
        ..OpArgs::default()
    };
    let n = "let Source = #table(type table [N = number], {{7}, {-2}, {0}, {null}}) in Source";
    assert_eq!(
        over(n, "integer_divide", number(2.0), "N")[..3],
        [Int(3), Int(-1), Int(0)]
    );
    assert_eq!(over(n, "modulo", number(3.0), "N")[0], Real(1.0));
    assert_eq!(over(n, "percentage", number(50.0), "N")[0], Real(3.5));
    assert_eq!(over(n, "percent_of", number(14.0), "N")[0], Real(50.0));
    assert_eq!(over(n, "power", number(2.0), "N")[..2], [Real(49.0), Real(4.0)]);
    assert_eq!(over(n, "sign", none(), "N"), [Int(1), Int(-1), Int(0), Null]);
    assert_eq!(
        over(n, "is_even", none(), "N")[..3],
        [Bool(false), Bool(true), Bool(true)]
    );
    assert_eq!(over(n, "is_odd", none(), "N")[0], Bool(true));
    assert_eq!(over(n, "factorial", none(), "N")[0], Real(5040.0));
    assert_eq!(over(n, "factorial", none(), "N")[2], Real(1.0));
    let p = "let Source = #table(type table [P = number], {{100}, {1}}) in Source";
    assert_eq!(over(p, "square_root", none(), "P")[0], Real(10.0));
    assert_eq!(over(p, "log10", none(), "P")[0], Real(2.0));
    assert_eq!(over(p, "ln", none(), "P")[1], Real(0.0));
    assert!(close(&over(p, "exponent", none(), "P")[1], std::f64::consts::E));
    let z = "let Source = #table(type table [A = number], {{0}, {1}}) in Source";
    assert_eq!(over(z, "sin", none(), "A")[0], Real(0.0));
    assert_eq!(over(z, "cos", none(), "A")[0], Real(1.0));
    assert_eq!(over(z, "tan", none(), "A")[0], Real(0.0));
    assert_eq!(over(z, "asin", none(), "A")[0], Real(0.0));
    assert!(close(&over(z, "acos", none(), "A")[1], 0.0));
    assert!(close(
        &over(z, "atan", none(), "A")[1],
        std::f64::consts::FRAC_PI_4
    ));
    for bad in ["integer_divide", "modulo", "percent_of"] {
        assert!(ColumnOp::from_name(bad, &number(0.0)).is_err(), "{bad}");
    }
    assert!(ColumnOp::from_name("power", &none()).is_err());
    // the M as the ribbon writes it
    let m = add_m(More::ColumnOp {
        op: op("power", number(2.0)),
        columns: vec!["Qty".into()],
        add: false,
        name: None,
    });
    assert!(
        m.contains("{{\"Qty\", each Number.Power(_, 2), type number}}"),
        "{m}"
    );
    let m = add_m(More::ColumnOp {
        op: op("is_even", none()),
        columns: vec!["Qty".into()],
        add: true,
        name: None,
    });
    assert!(
        m.contains("\"Is Even\", each Number.IsEven([Qty]), type logical)"),
        "{m}"
    );
}

#[test]
fn factorial_of_a_fraction_or_a_negative_is_an_error_value() {
    let n = "let Source = #table(type table [N = number], {{-1}, {1.5}, {200}}) in Source";
    let t = apply(
        n,
        More::ColumnOp {
            op: op("factorial", OpArgs::default()),
            columns: vec!["N".into()],
            add: true,
            name: None,
        },
    );
    // error values load as blanks; 200! overflows to infinity
    let v = col(&t, "Factorial");
    assert_eq!(v[..2], [Null, Null]);
    assert!(matches!(v[2], Real(x) if x.is_infinite()), "{v:?}");
}

#[test]
fn more_dates_times_and_durations() {
    let none = OpArgs::default;
    let lit = |e: &str| {
        let t = load_m(&format!("#table({{\"D\"}}, {{{{{e}}}}})"), &lim()).unwrap();
        col(&t, "D")[0].clone()
    };
    // 2024-05-04 is a Saturday
    let d = |o: &str| in_place(o, none(), "Day")[1].clone();
    assert_eq!(d("start_of_quarter"), lit("#date(2024, 4, 1)"));
    assert_eq!(d("end_of_quarter"), lit("#date(2024, 6, 30)"));
    assert_eq!(d("start_of_week"), lit("#date(2024, 4, 28)"));
    assert_eq!(d("end_of_week"), lit("#date(2024, 5, 4)"));
    assert_eq!(d("days_in_month"), Int(31));
    assert_eq!(in_place("days_in_month", none(), "Day")[4], Int(29));
    assert_eq!(d("week_of_month"), Int(1));
    let dt =
        "let Source = #table(type table [At = datetime], {{#datetime(2024, 3, 9, 14, 25, 30)}}) in Source";
    let at = |o: &str| over(dt, o, none(), "At")[0].clone();
    assert_eq!(at("time_only"), lit("#time(14, 25, 30)"));
    assert_eq!(at("start_of_hour"), lit("#datetime(2024, 3, 9, 14, 0, 0)"));
    assert_eq!(at("start_of_day"), lit("#datetime(2024, 3, 9, 0, 0, 0)"));
    assert!(matches!(at("end_of_hour"), CellValue::DateTime(_)));
    assert!(matches!(at("end_of_day"), CellValue::DateTime(_)));
    let du = "let Source = #table(type table [L = duration], {{#duration(2, 3, 4, 5)}, {#duration(730, 0, 0, 0)}}) in Source";
    let l = |o: &str| over(du, o, none(), "L");
    assert_eq!(l("duration_days")[0], Int(2));
    assert_eq!(l("duration_hours")[0], Int(3));
    assert_eq!(l("duration_minutes")[0], Int(4));
    assert_eq!(l("duration_seconds")[0], Real(5.0));
    assert!(close(&l("total_hours")[0], 51.0 + 4.0 / 60.0 + 5.0 / 3600.0));
    assert!(close(&l("total_minutes")[0], 3064.0 + 5.0 / 60.0));
    assert!(close(&l("total_seconds")[0], 183_845.0));
    assert!(close(&l("total_days")[1], 730.0));
    assert!(close(&l("total_years")[1], 2.0));
    // Age reads the clock: today minus the date
    let m = add_m(More::ColumnOp {
        op: op("age", none()),
        columns: vec!["Day".into()],
        add: true,
        name: None,
    });
    assert!(
        m.contains("\"Age\", each Date.From(DateTime.LocalNow()) - [Day], type duration)"),
        "{m}"
    );
    // the clock at OLE day 46 030, 01:00 UTC; the first date, 2024-01-31, is OLE day 45 322
    let opts = SourceOptions {
        clock_utc_ms: Some(46_030 * 86_400_000 + 3_600_000),
        clock_local_offset_minutes: Some(0),
        ..SourceOptions::default()
    };
    let t = load_m_with(&m, &opts).unwrap_or_else(|e| panic!("{e}\n{m}"));
    let age = col(&t, "Age");
    assert!(close(&age[0], 708.0), "{age:?}");
}

#[test]
fn text_between_delimiters_and_its_settings() {
    let a = OpArgs {
        text: Some("[".into()),
        end: Some("]".into()),
        ..OpArgs::default()
    };
    let q = "let Source = #table(type table [T = text], {{\"a [b] c\"}}) in Source";
    assert_eq!(over(q, "between_delimiters", a.clone(), "T"), [s("b")]);
    let only = OpArgs {
        text: Some("[".into()),
        ..OpArgs::default()
    };
    assert!(ColumnOp::from_name("between_delimiters", &only).is_err());
    let m = add_m(More::ColumnOp {
        op: op("between_delimiters", a),
        columns: vec!["City".into()],
        add: false,
        name: None,
    });
    assert!(
        m.contains("{{\"City\", each Text.BetweenDelimiters(_, \"[\", \"]\"), type text}}"),
        "{m}"
    );
}

/// The step settings gear (`transform_parse::settings`): Choose columns, a filter menu's value
/// list, a column operation that takes no value added as a new column (Year, Is even) and Custom
/// column read back as the settings that wrote them, from BIcraft's M and from the shapes
/// Power BI Desktop 2.161.851.0 opened a gear on (docs/formats/data-sources.md).
#[test]
fn choose_columns_value_lists_plain_new_columns_and_custom_columns_read_back() {
    use super::transform::ColumnType;
    use super::transform_parse::settings;
    use serde_json::json;
    let read = |m: &str| settings(m, &lim());
    let no_value = |name: &str| op(name, OpArgs::default());
    let added = |o: ColumnOp, c: &str, name: &str| {
        Transform::More(More::ColumnOp {
            op: o,
            columns: vec![c.into()],
            add: true,
            name: Some(name.into()),
        })
    };
    // params → M → params, each as BIcraft writes it reading step `Prev`
    let cases = [
        (
            Transform::KeepColumns(vec!["Region".into(), "Product".into(), "Qty".into()]),
            json!({"kind": "keep_columns", "columns": ["Region", "Product", "Qty"]}),
        ),
        (
            Transform::FilterValues {
                column: "Region".into(),
                values: vec![
                    Literal::Text("North".into()),
                    Literal::Text("South".into()),
                    Literal::Null,
                ],
                exclude: false,
            },
            json!({"kind": "filter_values", "column": "Region", "values": ["North", "South", null], "exclude": false}),
        ),
        (
            Transform::FilterValues {
                column: "Day".into(),
                values: vec![Literal::Date(2026, 2, 1), Literal::Date(2026, 3, 1)],
                exclude: true,
            },
            json!({"kind": "filter_values", "column": "Day",
                "values": [{"date": "2026-02-01"}, {"date": "2026-03-01"}], "exclude": true}),
        ),
        (
            added(no_value("year"), "Day", "Year"),
            json!({"kind": "column_op", "op": "year", "columns": ["Day"], "add": true, "name": "Year"}),
        ),
        (
            added(no_value("month_name"), "Day", "Month"),
            json!({"kind": "column_op", "op": "month_name", "columns": ["Day"], "add": true, "name": "Month"}),
        ),
        (
            added(no_value("start_of_quarter"), "Day", "Q"),
            json!({"kind": "column_op", "op": "start_of_quarter", "columns": ["Day"], "add": true, "name": "Q"}),
        ),
        (
            added(no_value("is_even"), "Qty", "Even"),
            json!({"kind": "column_op", "op": "is_even", "columns": ["Qty"], "add": true, "name": "Even"}),
        ),
        (
            added(no_value("is_odd"), "Qty", "Odd"),
            json!({"kind": "column_op", "op": "is_odd", "columns": ["Qty"], "add": true, "name": "Odd"}),
        ),
        (
            Transform::AddColumn {
                name: "Amount".into(),
                formula: "[Qty] * [Price]".into(),
                ty: None,
            },
            json!({"kind": "add_column", "name": "Amount", "formula": "[Qty] * [Price]"}),
        ),
        (
            Transform::AddColumn {
                name: "Label, \"quoted\"".into(),
                formula: "Text.Combine({[A], \"(x, y)\"}, \", \") & \"]\"".into(),
                ty: Some(ColumnType::Text),
            },
            json!({"kind": "add_column", "name": "Label, \"quoted\"",
                "formula": "Text.Combine({[A], \"(x, y)\"}, \", \") & \"]\"", "type": "text"}),
        ),
    ];
    for (t, want) in cases {
        let m = t.m("Prev").unwrap();
        assert_eq!(read(&m), Some(("Prev".to_string(), want)), "{m}");
    }
    // the shapes Desktop wrote and opened a gear on (corpus pq_g67.json), and its other forms
    for (m, want) in [
        (
            "Table.SelectColumns(Source,{\"Region\", \"Product\", \"Qty\"})",
            json!({"kind": "keep_columns", "columns": ["Region", "Product", "Qty"]}),
        ),
        (
            "Table.SelectRows(#\"Filtered Rows\", each ([Region] = \"North\" or [Region] = \"South\"))",
            json!({"kind": "filter_values", "column": "Region", "values": ["North", "South"], "exclude": false}),
        ),
        (
            "Table.SelectRows(Source, each List.Contains({\"North\", \"South\"}, [Region]))",
            json!({"kind": "filter_values", "column": "Region", "values": ["North", "South"], "exclude": false}),
        ),
        (
            "Table.SelectRows(Source, each not List.Contains({1, 2}, [Qty]))",
            json!({"kind": "filter_values", "column": "Qty", "values": [1.0, 2.0], "exclude": true}),
        ),
        (
            "Table.AddColumn(Source, \"Year\", each Date.Year([Day]), Int64.Type)",
            json!({"kind": "column_op", "op": "year", "columns": ["Day"], "add": true, "name": "Year"}),
        ),
        (
            "Table.AddColumn(#\"Rounded Off\", \"Even\", each Number.IsEven([Qty]), type logical)",
            json!({"kind": "column_op", "op": "is_even", "columns": ["Qty"], "add": true, "name": "Even"}),
        ),
        (
            "Table.AddColumn(Source, \"Amount\", each [Qty] * [Price])",
            json!({"kind": "add_column", "name": "Amount", "formula": "[Qty] * [Price]"}),
        ),
        (
            "Table.AddColumn(Source, \"Amount\", each [Qty] * [Price], type number)",
            json!({"kind": "add_column", "name": "Amount", "formula": "[Qty] * [Price]", "type": "decimal"}),
        ),
        // Year typed otherwise is a custom column of that type, not Add column › Year
        (
            "Table.AddColumn(Source, \"Y\", each Date.Year([Day]), type text)",
            json!({"kind": "add_column", "name": "Y", "formula": "Date.Year([Day])", "type": "text"}),
        ),
    ] {
        let (_, v) = read(m).unwrap_or_else(|| panic!("no settings: {m}"));
        assert_eq!(v, want, "{m}");
    }
    // shapes no form asks: edited as M
    for m in [
        "Table.SelectColumns(Source, {\"A\"}, MissingField.Ignore)",
        "Table.SelectColumns(Source, {})",
        "Table.SelectRows(Source, each [A] = 1 or [B] = 2)",
        "Table.SelectRows(Source, each [A] = 1 or [A] > 2)",
        "Table.SelectRows(Source, each [A] <> 1 or [A] <> 2)",
        "Table.SelectRows(Source, each List.Contains(Other, [A]))",
        "Table.AddColumn(Source, \"Y\", each Date.Year([Day]), type foo)",
        "Table.AddColumn(Source, \"Y\", each [A], Int64.Type, 1)",
        "Table.AddColumn(Source, \"Y\", (r) => r[A])",
        "Table.AddColumn(Source, \"Y\", each [A]) & x",
    ] {
        assert_eq!(read(m), None, "{m}");
    }
}

#[test]
fn counting_listing_and_splitting_by_length() {
    // a value, not a table: read back through a one-cell table
    let value = |x: More| {
        let m = add(T, x);
        let m = format!("let V =\n{m}\nin #table({{\"V\"}}, {{{{if V is list then List.Count(V) else V}}}})");
        col(&load_m(&m, &lim()).unwrap_or_else(|e| panic!("{e}\n{m}")), "V")
    };
    assert_eq!(value(More::CountRows), [Int(5)]);
    assert_eq!(value(More::ToList("City".into())), [Int(5)]);
    let q = "let Source = #table({\"Code\"}, {{\"FR75A\"}, {\"DE\"}, {null}}) in Source";
    let split = More::SplitLength {
        column: "Code".into(),
        length: 2,
        at: SplitAt::Each,
        to: SplitTo::Columns(3),
    };
    let t = apply(q, split.clone());
    assert_eq!(names(&t), ["Code.1", "Code.2", "Code.3"]);
    assert_eq!(col(&t, "Code.1"), [s("FR"), s("DE"), Null]);
    assert_eq!(col(&t, "Code.3"), [s("A"), Null, Null]);
    // the gear reads the step back
    let m = Transform::More(split).m("Source").unwrap();
    let (prev, v) = super::transform_parse::settings(&m, &lim()).unwrap();
    assert_eq!(prev, "Source");
    assert_eq!(
        v,
        serde_json::json!({"kind": "split_length", "column": "Code", "length": 2, "parts": 3})
    );
}

#[test]
fn splitting_by_positions_and_where_characters_change_kind() {
    let read_back = |x: &More, expected: serde_json::Value| {
        let m = Transform::More(x.clone()).m("Source").unwrap();
        let (_, v) = super::transform_parse::settings(&m, &lim()).unwrap_or_else(|| panic!("{m}"));
        assert_eq!(v, expected);
    };
    // the example of Microsoft Learn's page: a name, a day, the units
    let q = "let Source = #table({\"C\"}, {{\"AA123420240131500\"}, {\"AA12\"}, {\"\"}, {null}}) in Source";
    let split = More::SplitPositions {
        column: "C".into(),
        positions: vec![0, 6, 14],
        rows: false,
    };
    let t = apply(q, split.clone());
    assert_eq!(names(&t), ["C.1", "C.2", "C.3"]);
    assert_eq!(col(&t, "C.1"), [s("AA1234"), s("AA12"), s(""), Null]);
    assert_eq!(col(&t, "C.2").first(), Some(&s("20240131")));
    assert_eq!(col(&t, "C.3").first(), Some(&s("500")));
    read_back(
        &split,
        serde_json::json!({"kind": "split_positions", "column": "C", "positions": [0, 6, 14]}),
    );

    let q = "let Source = #table({\"C\"}, {{\"redGreen12Blue\"}, {\"ABc34\"}, {\"x\"}, {null}}) in Source";
    let cut = |transition, parts, first: [&str; 3]| {
        let x = More::SplitTransition {
            column: "C".into(),
            transition,
            to: SplitTo::Columns(parts),
        };
        let t = apply(q, x.clone());
        let row = |i: usize| -> Vec<CellValue> {
            (1..=parts)
                .map(|p| col(&t, &format!("C.{p}")).get(i).cloned().expect("a row"))
                .collect()
        };
        let given = |cells: Vec<CellValue>| -> String {
            let texts = cells.into_iter().map(|c| match c {
                Text(t) => t,
                Null => "-".into(),
                other => panic!("{other:?}"),
            });
            texts.collect::<Vec<_>>().join("|")
        };
        assert_eq!(
            [given(row(0)), given(row(1)), given(row(2))],
            first,
            "{transition:?}"
        );
        assert!(row(3).iter().all(|c| *c == Null));
        read_back(
            &x,
            serde_json::json!({"kind": "split_transition", "column": "C",
                "transition": transition.name(), "parts": parts}),
        );
    };
    cut(Transition::LowerToUpper, 2, ["red|Green12Blue", "ABc34|-", "x|-"]);
    cut(
        Transition::UpperToLower,
        3,
        ["redG|reen12B|lue", "AB|c34|-", "x|-|-"],
    );
    cut(
        Transition::DigitToNonDigit,
        2,
        ["redGreen12|Blue", "ABc34|-", "x|-"],
    );
    cut(
        Transition::NonDigitToDigit,
        2,
        ["redGreen|12Blue", "ABc|34", "x|-"],
    );
}

/// The function that says what is no digit is asked once for each character, not for each row.
#[test]
fn a_split_where_digits_end_asks_its_function_once_for_each_character() {
    let q = "let Source = Table.FromColumns({List.Transform(List.Numbers(1, 5000), each \"abcdef\" & Text.From(_) & \"ghijkl\")}, {\"C\"}) in Source";
    let m = add(
        q,
        More::SplitTransition {
            column: "C".into(),
            transition: Transition::NonDigitToDigit,
            to: SplitTo::Columns(2),
        },
    );
    let mut opts = SourceOptions::default();
    // less than three steps for each character of the column
    opts.limits.max_steps = 5_000 * 16 * 3;
    let t = load_m_with(&m, &opts).unwrap();
    assert_eq!(col(&t, "C.2").last(), Some(&s("5000ghijkl")));
}

#[test]
fn operations_between_columns_and_invoked_functions() {
    let q = "let Source = #table(type table [A = number, B = number, C = number], {{7, 2, 1}, {9, 3, null}}) in Source";
    let over = |op, columns: &[&str]| {
        let x = More::ColumnArithmetic {
            op,
            columns: columns.iter().map(|c| c.to_string()).collect(),
            name: Some("R".into()),
            skip_blanks: true,
        };
        col(&apply(q, x), "R")
            .iter()
            .map(|v| match v {
                Int(x) => *x as f64,
                Real(x) => *x,
                other => panic!("{other:?}"),
            })
            .collect::<Vec<_>>()
    };
    // a null counts as nothing in a sum and a product that leave blanks out
    assert_eq!(over(Arithmetic::Add, &["A", "B", "C"]), [10.0, 12.0]);
    assert_eq!(over(Arithmetic::Multiply, &["A", "B", "C"]), [14.0, 27.0]);
    // the first column picked is the left one
    assert_eq!(over(Arithmetic::Subtract, &["B", "A"]), [-5.0, -6.0]);
    assert_eq!(over(Arithmetic::Divide, &["A", "B"]), [3.5, 3.0]);
    assert_eq!(over(Arithmetic::IntegerDivide, &["A", "B"]), [3.0, 3.0]);
    assert_eq!(over(Arithmetic::Modulo, &["A", "B"]), [1.0, 0.0]);
    assert_eq!(over(Arithmetic::PercentOf, &["A", "B"]), [350.0, 300.0]);
    for (op, columns) in [
        (Arithmetic::Add, vec!["A"]),
        (Arithmetic::Divide, vec!["A", "B", "C"]),
        (Arithmetic::Subtract, vec!["A"]),
    ] {
        let x = More::ColumnArithmetic {
            op,
            columns: columns.into_iter().map(String::from).collect(),
            name: None,
            skip_blanks: true,
        };
        assert!(x.m("Source").is_err(), "{op:?}");
    }
    let q =
        "let #\"Net price\" = (p, rate) => p * (1 - rate), Source = #table({\"P\"}, {{10}, {20}}) in Source";
    let t = apply(
        q,
        More::InvokeFunction {
            function: "Net price".into(),
            name: Some("Net".into()),
            arguments: vec![
                Argument::Column("P".into()),
                Argument::Value(Literal::Number(0.5)),
            ],
        },
    );
    assert_eq!(col(&t, "Net"), [Int(5), Int(10)]);
}

/// Every way to cut a text, into columns and into rows: what is made of it, and the step read back.
#[test]
fn every_split_goes_into_columns_or_rows_and_reads_back() {
    let q = "let Source = #table({\"Id\", \"C\"}, {{1, \"a-b-cd\"}, {2, \"\"}, {3, null}, {4, \"xyz\"}}) in Source";
    let cuts = [
        (json!({"kind": "split_column", "delimiter": "-"}), "a|b|cd", "xyz"),
        (
            json!({"kind": "split_column", "delimiter": "-", "at": "first"}),
            "a|b-cd",
            "xyz",
        ),
        (
            json!({"kind": "split_column", "delimiter": "-", "at": "last"}),
            "a-b|cd",
            "xyz",
        ),
        (json!({"kind": "split_length", "length": 4}), "a-b-|cd", "xyz"),
        (
            json!({"kind": "split_length", "length": 2, "at": "each_from_end"}),
            "a-|b-|cd",
            "x|yz",
        ),
        (
            json!({"kind": "split_length", "length": 1, "at": "first"}),
            "a|-b-cd",
            "x|yz",
        ),
        (
            json!({"kind": "split_length", "length": 1, "at": "last"}),
            "a-b-c|d",
            "xy|z",
        ),
        (
            json!({"kind": "split_positions", "positions": [0, 2]}),
            "a-|b-cd",
            "xy|z",
        ),
        (
            json!({"kind": "split_transition", "transition": "lower_to_upper"}),
            "a-b-cd",
            "xyz",
        ),
    ];
    let transform = |v: &serde_json::Value, to: SplitTo| {
        let at = v["at"]
            .as_str()
            .map_or(SplitAt::Each, |a| SplitAt::from_name(a).unwrap());
        let column = "C".to_string();
        match v["kind"].as_str().unwrap() {
            "split_column" => Transform::SplitColumn {
                column,
                delimiter: v["delimiter"].as_str().unwrap().into(),
                at,
                to,
            },
            "split_length" => Transform::More(More::SplitLength {
                column,
                length: v["length"].as_u64().unwrap(),
                at,
                to,
            }),
            "split_positions" => Transform::More(More::SplitPositions {
                column,
                positions: vec![0, 2],
                rows: to == SplitTo::Rows,
            }),
            _ => Transform::More(More::SplitTransition {
                column,
                transition: Transition::LowerToUpper,
                to,
            }),
        }
    };
    for (cut, first, last) in cuts {
        for to in [SplitTo::Rows, SplitTo::Columns(2)] {
            let x = transform(&cut, to);
            let step = x.m("Source").unwrap();
            let mut want = cut.clone();
            want["column"] = json!("C");
            match to {
                SplitTo::Rows => want["rows"] = json!(true),
                SplitTo::Columns(_) if cut["kind"] == "split_positions" => {}
                SplitTo::Columns(n) => want["parts"] = json!(n),
            }
            let back = super::transform_parse::settings(&step, &lim());
            assert_eq!(back, Some(("Source".to_string(), want)), "{step}");
            let m = format!("let\n    P = {q},\n    S = {}\nin\n    S", x.m("P").unwrap());
            let t = load_m(&m, &lim()).unwrap_or_else(|e| panic!("{e}\n{m}"));
            if to != SplitTo::Rows {
                assert_eq!(names(&t), ["Id", "C.1", "C.2"]);
                assert_eq!(col(&t, "C.1")[0], s(first.split('|').next().unwrap()), "{step}");
                continue;
            }
            assert_eq!(names(&t), ["Id", "C"]);
            let of = |id: i64| -> String {
                let rows = col(&t, "Id").into_iter().zip(col(&t, "C"));
                let parts = rows.filter(|(i, _)| *i == Int(id)).map(|(_, c)| match c {
                    Text(t) => t,
                    c => format!("{c:?}"),
                });
                parts.collect::<Vec<_>>().join("|")
            };
            assert_eq!((of(1).as_str(), of(4).as_str()), (first, last), "{step}");
            // no row is lost: an empty text and a null keep one at least, and nothing is made up in it
            assert!(
                col(&t, "Id").contains(&Int(2)) && col(&t, "Id").contains(&Int(3)),
                "{step}"
            );
            assert!(
                ["", "Null"].contains(&of(2).trim_matches('|')),
                "{step}: {}",
                of(2)
            );
            assert_eq!(of(3), "Null", "{step}");
        }
    }
}

/// A custom column whose formula is what a window writes, but of another type, keeps its type: it is read back as
/// the custom column it is.
#[test]
fn a_custom_column_of_another_type_is_not_read_as_a_windows() {
    let kind = |step: &str| {
        let (_, v) = super::transform_parse::settings(step, &lim()).unwrap_or_else(|| panic!("{step}"));
        (v["kind"].as_str().unwrap().to_string(), v["type"].clone())
    };
    let custom = |ty: &str| ("add_column".to_string(), json!(ty));
    for (formula, window) in [
        ("[Id] * 2", "column_op"),
        ("if [Id] > 1 then \"a\" else \"b\"", "conditional_column"),
        ("Text.Combine({Text.From([Id])}, \"-\")", "merge_columns"),
    ] {
        let step = |ty: &str| format!("Table.AddColumn(Source, \"New\", each {formula}{ty})");
        let own = match window {
            "column_op" => ", type number",
            "merge_columns" => ", type text",
            _ => "",
        };
        assert_eq!(kind(&step(own)).0, window);
        assert_eq!(kind(&step(", Int64.Type")), custom("whole"));
    }
}
