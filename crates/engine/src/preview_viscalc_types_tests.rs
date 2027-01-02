//! Visual calculations over dates, times, Currency values, truth values and texts (G544): what they
//! give is what the evaluator gives for the same measure written in DAX, value and type.
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` set how many random calculations are compared and
//! from which seed.

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::store::ColData;
use super::whole_tests::{Rng, calc, data, measure, run, same};
use crate::Session;

/// A row of `T`: a group, a small multiple's or a column's member, an identifier, a day, a moment,
/// a Currency value (in 1/10 000), a whole number, a decimal one and a text.
#[derive(Debug, Clone)]
struct Row {
    g: &'static str,
    k: &'static str,
    id: i64,
    day: Option<f64>,
    at: Option<f64>,
    cur: Option<i64>,
    n: Option<i64>,
    x: Option<f64>,
    t: Option<&'static str>,
}

const TYPES: [(&str, &str); 9] = [
    ("G", "string"),
    ("K", "string"),
    ("Id", "int64"),
    ("Day", "dateTime"),
    ("At", "dateTime"),
    ("C", "decimal"),
    ("N", "int64"),
    ("X", "double"),
    ("T", "string"),
];

/// The measures every visual shows: `[Last]` is the identifier, `[On]` a truth value.
const MEASURES: [(&str, &str); 9] = [
    ("Last", "MAX(T[Id])"),
    ("D", "MAX(T[Day])"),
    ("M", "MAX(T[At])"),
    ("SC", "SUM(T[C])"),
    ("AC", "AVERAGE(T[C])"),
    ("SN", "SUM(T[N])"),
    ("SX", "SUM(T[X])"),
    ("Name", "MAX(T[T])"),
    // (blank where the visual has no row, as a cell it is made of is)
    ("On", "IF(COUNTROWS(T) > 0, MAX(T[N]) > 3)"),
];

fn model(rows: &[Row], culture: &str) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Typed", "culture": culture}));
    run(
        &mut s,
        "table.add",
        json!({"name": "T", "partition": {"source_type": "m", "expression": "#table({}, {})"}}),
    );
    for (name, ty) in TYPES {
        run(
            &mut s,
            "column.add",
            json!({"table": "T", "name": name, "data_type": ty}),
        );
    }
    for (name, e) in MEASURES {
        measure(&mut s, name, e);
    }
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    fill(&s, rows);
    s
}

/// Gives `T` its `rows`, which a change of the model takes away.
fn fill(s: &Session, rows: &[Row]) {
    let text = |v: Option<&str>| v.map_or(CellValue::Null, |t| CellValue::Text(t.into()));
    let date = |v: Option<f64>| v.map_or(CellValue::Null, CellValue::DateTime);
    let columns = TYPES
        .iter()
        .enumerate()
        .map(|(i, (name, _))| {
            let values = rows.iter().map(|r| match i {
                0 => text(Some(r.g)),
                1 => text(Some(r.k)),
                2 => CellValue::Int(r.id),
                3 => date(r.day),
                4 => date(r.at),
                5 => r.cur.map_or(CellValue::Null, CellValue::Decimal),
                6 => r.n.map_or(CellValue::Null, CellValue::Int),
                7 => r.x.map_or(CellValue::Null, CellValue::Real),
                _ => text(r.t),
            });
            (
                (*name).to_string(),
                ColData::from_stored(values.collect()).unwrap(),
            )
        })
        .collect();
    super::super::inject_table(s, "T", rows.len(), columns);
}

/// What the visuals compared are.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Shape {
    /// A row per identifier.
    Table,
    /// The identifiers under their groups, with subtotals.
    Matrix,
    /// The same, crossed with the members of `K`.
    Crossed,
    /// A chart by identifier, one for each member of `K`.
    Multiples,
}

/// A visual of the identifiers with every measure of [`MEASURES`], those `hidden` hidden, and `more`.
fn visual(s: &mut Session, shape: Shape, more: &[String]) -> String {
    let (axis, kind) = match shape {
        Shape::Table => ("Values", "tableEx"),
        Shape::Multiples => ("Category", "clusteredColumnChart"),
        _ => ("Rows", "pivotTable"),
    };
    let mut fields = Vec::new();
    if matches!(shape, Shape::Matrix | Shape::Crossed) {
        fields.push(json!({"role": axis, "field": "T[G]"}));
    }
    fields.push(json!({"role": axis, "field": "T[Id]"}));
    if shape == Shape::Crossed {
        fields.push(json!({"role": "Columns", "field": "T[K]"}));
    }
    if shape == Shape::Multiples {
        fields.push(json!({"role": "Rows", "field": "T[K]"}));
    }
    let values = if shape == Shape::Multiples { "Y" } else { "Values" };
    let shown = MEASURES
        .iter()
        .map(|m| m.0.to_string())
        .chain(more.iter().cloned());
    fields.extend(shown.map(|m| json!({"role": values, "field": format!("T[{m}]")})));
    let v = run(
        s,
        "visual.add",
        json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": fields}),
    );
    v["visual"].as_str().unwrap().to_string()
}

/// Every cell of column `name` of `d`: of its rows, its total and its subtotals, each with the
/// members of its row.
fn cells(d: &Value, name: &str) -> Vec<(String, Value)> {
    let columns = d["columns"].as_array().unwrap();
    let at = columns.iter().position(|c| c["name"] == name).unwrap();
    let mut out = Vec::new();
    let mut add = |level: &str, row: &Value| {
        let members: Vec<String> = columns
            .iter()
            .zip(row.as_array().unwrap())
            .filter(|(c, _)| c["kind"] == "column")
            .map(|(_, v)| v.to_string())
            .collect();
        out.push((format!("{level} {}", members.join(" ")), row[at].clone()));
    };
    for r in d["rows"].as_array().unwrap() {
        add("row", r);
    }
    if d["totals"].is_array() {
        add("total", &d["totals"]);
    }
    for l in d["subtotals"].as_array().into_iter().flatten() {
        for r in l["data"].as_array().unwrap() {
            add(&format!("{}/{}", l["rows"], l["columns"]), r);
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// The data of visual `name`, whatever its status.
fn raw(s: &Session, name: &str) -> Value {
    let snap = s.snapshot();
    let pages = snap["report"]["pages"].as_array().unwrap();
    let mut visuals = pages.iter().flat_map(|p| p["visuals"].as_array().unwrap());
    visuals.find(|v| v["name"] == name).unwrap()["data"].clone()
}

fn reason(d: &Value, name: &str) -> Option<String> {
    let columns = d["columns"].as_array().unwrap();
    let c = columns.iter().find(|c| c["name"] == name).unwrap();
    c["reason"].as_str().map(str::to_string)
}

/// The same value, a date to the second: an answer writes thousandths. A number of a measure of dates (a
/// blank date plus one: G611) is a date in a calculation.
fn alike(got: &Value, want: &Value) -> bool {
    let date = |v: &Value| v.as_str().and_then(super::calculated::written_date);
    let near = |x: f64, y: f64| (x - y).abs() < 1.1 / 86_400.0;
    same(got, want)
        || date(got)
            .zip(date(want).or(want.as_f64()))
            .is_some_and(|(x, y)| near(x, y))
}

/// The calculations of `pairs` beside the measures of the same visual: those that differ, in any
/// cell (`leaves`: in the rows alone).
fn differences(s: &mut Session, shape: Shape, pairs: &[(String, String)], leaves: bool) -> Vec<String> {
    let names: Vec<String> = (0..pairs.len()).map(|k| format!("m{k}")).collect();
    for (n, (_, dax)) in names.iter().zip(pairs) {
        measure(s, n, dax);
    }
    let with_measures = visual(s, shape, &names);
    if raw(s, &with_measures)["status"] != "ok" {
        run(
            s,
            "visual.remove",
            json!({"page": "Main", "visual": with_measures}),
        );
        let refused = |(n, (_, dax)): (&String, &(String, String))| {
            let one = visual(s, shape, std::slice::from_ref(n));
            let d = raw(s, &one);
            run(s, "visual.remove", json!({"page": "Main", "visual": one}));
            (d["status"] != "ok").then(|| format!("as a measure, {dax}: {}", d["reason"]))
        };
        return names.iter().zip(pairs).filter_map(refused).collect();
    }
    let with_calcs = visual(s, shape, &[]);
    for (n, (e, _)) in names.iter().zip(pairs) {
        calc(s, &with_calcs, n, e);
    }
    // (a calculation reads the fields hidden from the visual)
    if shape != Shape::Table {
        for (m, _) in MEASURES {
            let p = json!({"page": "Main", "visual": with_calcs, "name": m, "hidden": true});
            run(s, "visual.calculation.set", p);
        }
    }
    let (got, want) = (data(s, &with_calcs), data(s, &with_measures));
    let mut wrong = Vec::new();
    for (n, (e, dax)) in names.iter().zip(pairs) {
        if let Some(why) = reason(&got, n) {
            wrong.push(format!("{shape:?} {e}: {why}"));
            continue;
        }
        let kept = |c: &(String, Value)| !leaves || c.0.starts_with("row");
        let g: Vec<_> = cells(&got, n).into_iter().filter(kept).collect();
        let w: Vec<_> = cells(&want, n).into_iter().filter(kept).collect();
        assert_eq!(g.len(), w.len(), "{e}");
        if let Some((g, w)) = g.iter().zip(&w).find(|(g, w)| g.0 != w.0 || !alike(&g.1, &w.1)) {
            wrong.push(format!("{shape:?} {e}\n  {g:?}\n  {w:?} by {dax}"));
        }
    }
    wrong
}

fn assert_none(wrong: &[String]) {
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// Days, moments and amounts with blanks, a leap day, a month's end, a sum past four decimals.
fn mixed() -> Vec<Row> {
    let row = |id, day: Option<f64>, at: Option<f64>, cur, n, x, t| Row {
        g: if id < 4 { "one" } else { "two" },
        k: ["p", "q"][id as usize % 2],
        id,
        day,
        at,
        cur,
        n,
        x,
        t,
    };
    vec![
        row(
            1,
            Some(45_306.0),
            Some(45_306.604_166_7),
            Some(123_456),
            Some(5),
            Some(0.1),
            Some("été"),
        ),
        row(
            2,
            Some(45_351.0),
            Some(45_306.75),
            Some(1),
            Some(0),
            Some(2.5),
            Some("2024-02-29"),
        ),
        row(3, None, None, None, None, None, None),
        row(
            4,
            Some(45_382.0),
            Some(45_351.000_011_574),
            Some(-99_999),
            Some(3),
            Some(1.0),
            Some("12"),
        ),
        row(
            5,
            Some(45_291.0),
            Some(0.5),
            Some(33_333),
            Some(9_100_000_000_000_001),
            Some(-7.25),
            Some("ÉTÉ"),
        ),
        row(
            6,
            Some(45_306.0),
            Some(45_400.123_456_789),
            Some(70_000),
            Some(2),
            None,
            Some(""),
        ),
    ]
}

/// Every scalar function and operator over dates, Currency values, truth values and texts gives what
/// a measure of the same text gives, on the rows, the subtotals and the total.
#[test]
fn a_typed_calculation_is_the_measure_of_the_same_text() {
    let mut cases: Vec<String> = Vec::new();
    for d in ["[D]", "[M]"] {
        for e in [
            "# + 1",
            "1 + #",
            "# - 1",
            "# - [D]",
            "[D] - #",
            "# + 0.25",
            "-#",
            "# * 1",
            "# & \"\"",
            "# & \"x\"",
            "# = [D]",
            "# > [D]",
            "# <= [M]",
            "# = BLANK()",
            "# == BLANK()",
            "# > 45306",
            "# < DATE(2024, 2, 1)",
            "YEAR(#)",
            "MONTH(#)",
            "DAY(#)",
            "QUARTER(#)",
            "WEEKDAY(#)",
            "WEEKDAY(#, 2)",
            "WEEKNUM(#)",
            "HOUR(#)",
            "MINUTE(#)",
            "SECOND(#)",
            "EDATE(#, 1)",
            "EDATE(#, -[SC])",
            "EOMONTH(#, 0)",
            "DATEDIFF(#, [D], DAY)",
            "DATEDIFF([D], #, HOUR)",
            "DATEDIFF(DATE(2023, 12, 31), #, MONTH)",
            "DATEDIFF(#, DATE(2025, 1, 1), QUARTER)",
            "DATEDIFF(#, [M], WEEK)",
            "DATEDIFF(#, [M], YEAR)",
            "DATEDIFF(#, [M], SECOND)",
            "DATEDIFF(#, [M], MINUTE)",
            "FORMAT(#, \"yyyy-mm-dd hh:nn:ss\")",
            "FORMAT(#, \"dddd d mmmm yyyy\", \"fr-FR\")",
            "FORMAT(#, \"Short Date\")",
            "FORMAT(#, \"Long Date\")",
            "FORMAT(#, \"General Date\")",
            "IF([On], #, [D])",
            "IF([On], #)",
            "SWITCH(#, DATE(2024, 1, 15), \"it\", BLANK(), \"none\", \"no\")",
            "COALESCE(#, DATE(2020, 1, 1))",
            "MIN(#, [D])",
            "MAX(#, DATE(2024, 2, 1))",
            "MAX([M], #)",
            "INT(#)",
            "TRUNC(#)",
            "ROUND(#, 0)",
            "MOD(#, 1)",
            "ABS(#)",
            "ISBLANK(#)",
            "ISDATETIME(#)",
            "ISNUMBER(#)",
            "CONVERT(#, INTEGER)",
            "CONVERT(#, STRING)",
            "IF(ISBLANK(#), 0, VALUE(FORMAT(#, \"yyyy\")))",
            "VAR a = # VAR b = [D] RETURN a - b + 1",
            "VAR a = # RETURN FORMAT(a, \"mmm\") & \" \" & YEAR(a)",
            "IF(#, 1, 2)",
            "NOT(#)",
            "DIVIDE(# - [D], 7)",
            "YEARFRAC([D], #)",
            "NETWORKDAYS(#, DATE(2024, 6, 30))",
            "DATE(YEAR(#), 1, 1)",
            "# IN {DATE(2024, 1, 15), DATE(2024, 2, 29)}",
        ] {
            cases.push(e.replace('#', d));
        }
    }
    for c in ["[SC]", "[AC]"] {
        for e in [
            "# * 1.1",
            "# / 3",
            "# + 0.00005",
            "# + 1",
            "1 - #",
            "# - [SX]",
            "# * [Last]",
            "# * [SC]",
            "[SX] / IF(# = 0, 1, #)",
            "DIVIDE(#, 3)",
            "DIVIDE(#, [SN])",
            "DIVIDE([SX], #)",
            "DIVIDE(#, 7) * 7",
            "-#",
            "ABS(#)",
            "INT(#)",
            "SIGN(#)",
            "ROUND(#, 1)",
            "ROUND(#, -1)",
            "ROUNDUP(#, 2)",
            "ROUNDDOWN(#, 2)",
            "TRUNC(#)",
            "TRUNC(#, 3)",
            "MROUND(#, 0.05 * SIGN(#))",
            "MIN(#, 3)",
            "MAX(#, [AC])",
            "MIN(#, [SX])",
            "# & \"\"",
            "# = 12.3456",
            "# > [SX]",
            "# = BLANK()",
            "FORMAT(#, \"0.00\")",
            "FORMAT(#, \"Currency\")",
            "FORMAT(#, \"#,0.0000\", \"de-DE\")",
            "FORMAT(#, \"$#,0.00;($#,0.00)\")",
            "IF([On], #, 0)",
            "IF([On], #, 0.5) + 0.00001",
            "COALESCE(#, 0) + 1",
            "SWITCH(#, 7, \"seven\", \"other\")",
            "CURRENCY([SX]) + #",
            "CURRENCY([SX] / 3)",
            "POWER(#, 2)",
            "SQRT(ABS(#))",
            "EXP(# / 100)",
            "VAR a = # / 7 RETURN a * 7",
            "# + BLANK()",
            "BLANK() - #",
            "ISBLANK(#)",
            "ISCURRENCY(#)",
            "CONVERT(#, DOUBLE) / 3",
            "CONVERT(#, INTEGER)",
            "# + 0 + 0.00001 - 0.00001",
            "PMT(0.05, 12, #)",
            "FIXED(#, 3)",
            "CEILING(#, 1)",
            "FLOOR(ABS(#), 1)",
        ] {
            cases.push(e.replace('#', c));
        }
    }
    for e in [
        "[On] = TRUE()",
        "[On] && [SN] > 0",
        "[On] + 1",
        "[On] & \"\"",
        "FORMAT([On], \"True/False\")",
        "NOT [On]",
        "IF([On], \"yes\", \"no\")",
        "[On] = BLANK()",
        "[On] == FALSE()",
        "MAX([On] * 1, 0)",
        "ISLOGICAL([On])",
        "UPPER([Name])",
        "LOWER([Name])",
        "LEN([Name])",
        "LEFT([Name], 2)",
        "RIGHT([Name], 1)",
        "MID([Name], 2, 3)",
        "SUBSTITUTE([Name], \"t\", \"d\")",
        "SEARCH(\"t\", [Name], 1, 0)",
        "FIND(\"t\", [Name], 1, BLANK())",
        "REPT([Name], 2)",
        "CONCATENATE([Name], [SN])",
        "TRIM(\" \" & [Name] & \" \")",
        "EXACT([Name], \"ete\")",
        "[Name] = \"ÉTÉ\"",
        "[Name] < \"f\"",
        "[Name] & [D]",
        "CONTAINSSTRING([Name], \"T\")",
        "ISTEXT([Name])",
        "[Name] IN {\"12\", \"été\"}",
        "COMBINEVALUES(\",\", [Name], [SN])",
        "UNICODE([Name] & \"a\")",
        "IFERROR(VALUE([Name]), -1)",
        "ISERROR(VALUE([Name]))",
        "IFERROR([Name] + 1, [D])",
        "DATEVALUE(\"2024-02-29\") + [SN]",
        "TIME(1, 30, 0) + [D]",
        "TIMEVALUE(\"14:30:00\")",
        "DATE(2024, 1, 31) + 1",
        "FORMAT([SN], \"#,0\")",
        "[SN] + 1",
        "[SN] * 2",
        "[SN] - 1 = [SN]",
        "ROUND([SN], -1)",
        "[SN] / 3",
        "QUOTIENT([SN], 7)",
        "GCD(12, 18) + [SX]",
        "PI() * [SX]",
        "LOG(ABS([SX]) + 1, 2)",
        "NORM.DIST([SX], 0, 1, TRUE())",
        "TODAY() - TODAY()",
        "YEAR(TODAY()) > 2000",
        "ISINTEGER([SN])",
        "ISEVEN([Last])",
    ] {
        cases.push(e.to_string());
    }
    let pairs: Vec<(String, String)> = cases.into_iter().map(|e| (e.clone(), e)).collect();
    let mut wrong = Vec::new();
    for shape in [Shape::Table, Shape::Matrix] {
        let mut s = model(&mixed(), "en-US");
        wrong.extend(differences(&mut s, shape, &pairs, false));
    }
    assert_none(&wrong);
}

/// The iterators and the aggregations of a field over the cells give what they give over the members
/// in a measure, and the windows what `SUMX` and its like give over the members they hold.
#[test]
fn typed_cells_add_up_as_the_members_do() {
    let members = "ALL(T[G], T[Id])";
    let cells = "WINDOW(1, ABS, -1, ABS)";
    let mut pairs: Vec<(String, String)> = Vec::new();
    for f in [
        "SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX", "COUNTAX", "MEDIANX", "PRODUCTX", "STDEVX.P", "VARX.S",
    ] {
        for e in [
            "[SC]",
            "[SC] / 7",
            "[SC] * [SX]",
            "[AC] + 1",
            "IF([SN] > 2, [SC], 0)",
            "[D]",
            "[M]",
            "[D] + 1",
            "[M] - [D]",
        ] {
            pairs.push((
                format!("{f}({cells}, {e})"),
                format!("{f}({members}, CALCULATE({e}))"),
            ));
        }
    }
    for e in ["[Name]", "[Name] & [D]", "[SC]", "[D]"] {
        pairs.push((
            format!("CONCATENATEX({cells}, {e}, \", \", [Last], DESC)"),
            format!("CONCATENATEX({members}, CALCULATE({e}), \", \", CALCULATE([Last]), DESC)"),
        ));
    }
    pairs.push((
        format!("PERCENTILEX.INC({cells}, [SC], 0.3)"),
        format!("PERCENTILEX.INC({members}, CALCULATE([SC]), 0.3)"),
    ));
    for field in ["SC", "D", "M", "On", "SN"] {
        let list = format!("SELECTCOLUMNS({members}, \"v\", CALCULATE([{field}]))");
        let mut of = vec![
            ("COUNTA", format!("COUNTAX({list}, [v])")),
            ("COUNTBLANK", format!("COUNTROWS(FILTER({list}, ISBLANK([v])))")),
            ("DISTINCTCOUNT", format!("COUNTROWS(DISTINCT({list}))")),
        ];
        if field != "On" {
            for f in ["SUM", "AVERAGE", "MIN", "MAX", "COUNT"] {
                of.push((f, format!("{f}X({list}, [v])")));
            }
            // (`MEDIAN` leaves the blanks out, which `MEDIANX` takes for 0)
            let some = format!("FILTER({list}, NOT ISBLANK([v]))");
            of.push(("MEDIAN", format!("MEDIANX({some}, [v])")));
        }
        for (f, dax) in of {
            pairs.push((format!("CALCULATE({f}([{field}]), {cells})"), dax));
        }
    }
    let mut s = model(&mixed(), "en-US");
    assert_none(&differences(&mut s, Shape::Table, &pairs, true));
}

/// A value, written alike in both languages, whose type is `of`.
fn value(r: &mut Rng, of: &str, depth: u32) -> String {
    let leaf = depth == 0 || r.below(4) == 0;
    let (next, k) = (depth.saturating_sub(1), r.below(6));
    match of {
        "date" if leaf => (*r.pick(&["[D]", "[M]", "[D]", "DATE(2024, 2, 29)", "BLANK()"])).into(),
        "date" => match k {
            0 => format!("({} + {})", value(r, "date", next), value(r, "whole", 0)),
            1 => format!("({} - {})", value(r, "date", next), r.pick(&["1", "0.5", "30"])),
            2 => format!("EDATE({}, {})", value(r, "date", next), r.pick(&["1", "-12"])),
            3 => format!("EOMONTH({}, 0)", value(r, "date", next)),
            4 => format!(
                "{}({}, {})",
                r.pick(&["MIN", "MAX"]),
                value(r, "date", next),
                value(r, "date", next)
            ),
            _ => format!(
                "IF({}, {}, {})",
                value(r, "truth", next),
                value(r, "date", next),
                value(r, "date", next)
            ),
        },
        "currency" if leaf => (*r.pick(&["[SC]", "[SC]", "[AC]"])).into(),
        "currency" => match k {
            0 => format!(
                "({} + {})",
                value(r, "currency", next),
                value(r, "currency", next)
            ),
            1 => format!(
                "({} * {})",
                value(r, "currency", next),
                r.pick(&["1.1", "3", "0.333", "[SX]"])
            ),
            2 => format!(
                "({} / {})",
                value(r, "currency", next),
                r.pick(&["3", "7", "0.7"])
            ),
            3 => format!(
                "ROUND({}, {})",
                value(r, "currency", next),
                r.pick(&["1", "2", "0"])
            ),
            4 => format!("({} - 1)", value(r, "currency", next)),
            _ => format!("ABS({})", value(r, "currency", next)),
        },
        "whole" if leaf => (*r.pick(&["[SN]", "[Last]", "2", "[Last]"])).into(),
        "whole" => match k {
            0 => format!(
                "DATEDIFF({}, {}, {})",
                value(r, "date", next),
                value(r, "date", next),
                r.pick(&["DAY", "HOUR", "MONTH", "WEEK", "MINUTE"])
            ),
            1 => format!(
                "{}({})",
                r.pick(&["YEAR", "MONTH", "WEEKDAY", "HOUR"]),
                value(r, "date", next)
            ),
            2 => format!("LEN({})", value(r, "text", next)),
            _ => format!("({} + {})", value(r, "whole", next), value(r, "whole", next)),
        },
        "truth" if leaf => (*r.pick(&["[On]", "([SN] > 2)", "([SC] < [SX])"])).into(),
        "truth" => {
            let of = *r.pick(&["date", "currency", "whole", "text"]);
            let op = *r.pick(&["=", "<", ">", "<=", "<>", "=="]);
            format!("({} {op} {})", value(r, of, next), value(r, of, next))
        }
        _ if leaf => (*r.pick(&["[Name]", "\"a\"", "[Name]"])).into(),
        _ => match k {
            0 => format!("FORMAT({}, \"dd mmm yyyy hh:nn\")", value(r, "date", next)),
            1 => format!("FORMAT({}, \"#,0.00\")", value(r, "currency", next)),
            2 => format!("({} & {})", value(r, "date", next), value(r, "currency", next)),
            3 => format!("({} & {})", value(r, "text", next), value(r, "truth", next)),
            _ => format!("UPPER({})", value(r, "text", next)),
        },
    }
}

/// A calculation that walks the visual, and the measure that says the same of the model.
fn pair(r: &mut Rng, ids: &[i64], shape: Shape) -> (String, String) {
    let of = *r.pick(&["date", "currency", "whole", "truth", "text"]);
    let e = value(r, of, 2);
    // the walk along the rows, of all of them, of those of the group, or across the columns
    let (group, across) = (
        matches!(shape, Shape::Matrix | Shape::Crossed) && r.below(2) == 0,
        shape == Shape::Crossed && r.below(3) == 0,
    );
    let (reset, by) = match (group, across) {
        (_, true) => (", COLUMNS", ", COLUMNS"),
        (true, _) => (", HIGHESTPARENT", ", PARTITIONBY([G])"),
        _ => ("", ""),
    };
    let (all, key, now) = match (group, across) {
        (_, true) => ("ALL(T[K])", "T[K]", "VAR c = MAX(T[K])"),
        (true, _) => (
            "CALCULATETABLE(VALUES(T[Id]), ALL(T[Id], T[K]))",
            "T[Id]",
            "VAR c = SELECTEDVALUE(T[Id])",
        ),
        // (a small multiple has the identifiers of its own)
        _ if shape == Shape::Multiples => (
            "CALCULATETABLE(VALUES(T[Id]), ALL(T[Id]))",
            "T[Id]",
            "VAR c = SELECTEDVALUE(T[Id])",
        ),
        _ => (
            "CALCULATETABLE(SUMMARIZE(T, T[G], T[Id]), ALL(T))",
            "T[Id]",
            "VAR c = SELECTEDVALUE(T[Id])",
        ),
    };
    let order = if across { "[K]" } else { "[Id]" };
    let axis = if across { ", COLUMNS" } else { "" };
    let near = |n: u64| format!("TOPN({n}, FILTER({all}, {key} <= c), {key}, DESC)");
    let dax = |body: String| format!("{now} RETURN {body}");
    // (a walk over a field that is no axis of the visual's rows orders by the identifiers, which the
    // groups follow: see `random`)
    match r.below(10) {
        0 | 1 if matches!(of, "currency" | "whole") => (
            format!("RUNNINGSUM({e}{reset})"),
            dax(format!("SUMX(FILTER({all}, {key} <= c), CALCULATE({e}))")),
        ),
        2 if matches!(of, "currency" | "whole" | "date") => (
            format!("MOVINGAVERAGE({e}, 3{reset})"),
            dax(format!("AVERAGEX({}, CALCULATE({e}))", near(3))),
        ),
        3 if of != "truth" => (
            format!("PREVIOUS({e}{reset})"),
            dax(format!(
                "MAXX(TOPN(1, FILTER({all}, {key} < c), {key}, DESC), CALCULATE({e}))"
            )),
        ),
        4 if of != "truth" => (
            format!("NEXT({e}{reset})"),
            dax(format!(
                "MAXX(TOPN(1, FILTER({all}, {key} > c), {key}, ASC), CALCULATE({e}))"
            )),
        ),
        5 if of == "date" => (
            format!("DATEDIFF(FIRST({e}{reset}), {e}, DAY)"),
            dax(format!(
                "DATEDIFF(MAXX(TOPN(1, {all}, {key}, ASC), CALCULATE({e})), {e}, DAY)"
            )),
        ),
        5 | 6 if of != "truth" => {
            let f = match of {
                "text" => *r.pick(&["MINX", "MAXX", "COUNTX", "COUNTAX"]),
                _ => *r.pick(&["SUMX", "MINX", "MAXX", "AVERAGEX", "COUNTX"]),
            };
            (
                format!(
                    "{f}(WINDOW(-2, REL, 0, REL{axis}, ORDERBY({order}){}), {e})",
                    by.trim_start_matches(", COLUMNS")
                ),
                dax(format!("{f}({}, CALCULATE({e}))", near(3))),
            )
        }
        7 if of != "text" && !across && of != "truth" => (
            format!("RANK(DENSE, ORDERBY(({e}) + 0, DESC){by})"),
            format!("RANKX({all}, CALCULATE(({e}) + 0), , DESC, DENSE)"),
        ),
        8 if shape == Shape::Table => {
            let id = r.pick(ids);
            (
                format!("LOOKUP({e}, [Id], {id})"),
                format!("CALCULATE({e}, T[Id] = {id})"),
            )
        }
        9 if of != "truth" => (
            format!("IF(COLLAPSE([SN], ROWS) > 0, COLLAPSEALL({e}, ROWS))"),
            format!("IF(CALCULATE([SN], ALL(T[Id])) > 0, CALCULATE({e}, ALL(T[G], T[Id])))"),
        ),
        _ => (e.clone(), e),
    }
}

/// Random calculations of every type, over random rows, beside the measures that say the same.
#[test]
fn random_typed_calculations_are_the_measures_in_dax() {
    let var = |name: &str, or: u64| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(or)
    };
    let (cases, start) = (var("BICRAFT_FUZZ_CASES", 240), var("BICRAFT_FUZZ_SEED", 544));
    const EACH: u64 = 12;
    let mut wrong = Vec::new();
    for seed in (0..cases.div_ceil(EACH)).map(|k| start.wrapping_add(k)) {
        let mut r = Rng(seed);
        let n = 3 + r.below(14) as i64;
        let some = |r: &mut Rng| r.below(8) > 0;
        let rows: Vec<Row> = (1..=n)
            .flat_map(|id| ["p", "q", "r"].map(|k| (id, k)))
            // (each identifier has the last one, not all of the others)
            .filter(|(id, k)| *k == "r" || (id * 7 + k.len() as i64 + i64::from(*k == "p")) % 3 > 0)
            .map(|(id, k)| {
                let day = 45_292.0 + r.below(800) as f64;
                Row {
                    // (the identifiers follow their groups)
                    g: if id * 2 <= n { "one" } else { "two" },
                    k,
                    id,
                    day: some(&mut r).then_some(day),
                    at: some(&mut r).then_some(day + r.below(86_400) as f64 / 86_400.0),
                    cur: some(&mut r).then_some(r.below(9_000_000) as i64 - 2_000_000),
                    n: some(&mut r).then_some(r.below(9) as i64),
                    x: some(&mut r).then_some(r.below(4_000) as f64 / 8.0),
                    t: some(&mut r).then(|| *r.pick(&["a", "B", "çà", "Zoé", "12"])),
                }
            })
            .collect();
        let ids: Vec<i64> = (1..=n).collect();
        let culture = *r.pick(&["en-US", "fr-FR", "de-DE", "tr-TR"]);
        let shape = *r.pick(&[Shape::Table, Shape::Matrix, Shape::Crossed, Shape::Multiples]);
        let pairs: Vec<(String, String)> = (0..EACH).map(|_| pair(&mut r, &ids, shape)).collect();
        let mut s = model(&rows, culture);
        let found = differences(&mut s, shape, &pairs, true);
        wrong.extend(found.into_iter().map(|w| format!("seed {seed} {culture}: {w}")));
    }
    assert_none(&wrong);
}

/// `j` with the measure `name` of `T` read as the visual calculation of that name: by the visual's own
/// reference to it, as Power BI Desktop writes a rule of a matrix, or (`whole`) by its expression.
fn as_calculation(j: &Value, name: &str, expression: &str, whole: bool) -> Value {
    let calculation =
        json!({"NativeVisualCalculation": {"Language": "dax", "Expression": expression, "Name": name}});
    match j {
        Value::Object(o) if o.get("Measure").is_some_and(|m| m["Property"] == name) => match whole {
            true => calculation,
            false => json!({"SelectRef": {"ExpressionName": name}}),
        },
        Value::Object(o) => o
            .iter()
            .map(|(k, v)| (k.clone(), as_calculation(v, name, expression, whole)))
            .collect(),
        Value::Array(a) => a
            .iter()
            .map(|v| as_calculation(v, name, expression, whole))
            .collect(),
        Value::String(t) if *t == format!("T.{name}") => json!(name),
        other => other.clone(),
    }
}

/// A calculation of each type sorts the rows, colours the cells and is exported as the measure of the
/// same values is.
#[test]
fn a_calculation_sorts_colours_and_is_exported_as_a_measure_is() {
    let dir = crate::tempdir::TempDir::new("viscalc-alike");
    let out = |n: &str| dir.path().join(n).to_string_lossy().into_owned();
    let mut wrong = Vec::new();
    for (k, e) in [
        "IF(NOT ISBLANK([M]), [M] - 1)",
        "[D]",
        "[SC] / 7",
        "[SN] + 1",
        "\"n \" & [Name]",
        "[SX] * 2",
        "[On]",
    ]
    .iter()
    .enumerate()
    {
        for direction in ["asc", "desc"] {
            let mut s = model(&mixed(), "en-US");
            measure(&mut s, "Made", e);
            let with_measure = visual(&mut s, Shape::Table, &["Made".to_string()]);
            let with_calc = visual(&mut s, Shape::Table, &[]);
            calc(&mut s, &with_calc, "Made", e);
            run(
                &mut s,
                "visual.set_sort",
                json!({"page": "Main", "visual": with_measure, "field": "[Made]", "direction": direction}),
            );
            let rule = json!({"gradient": {"field": "[Made]", "min": "#000000", "max": "#FFFFFF"}});
            for (target, series) in [("background", "[SX]"), ("font_color", "[Made]")] {
                run(
                    &mut s,
                    "visual.conditional",
                    json!({"page": "Main", "visual": with_measure, "target": target, "series": series, "rule": rule}),
                );
            }
            // the same sort and rules, of the calculation
            let page = s.report.as_mut().unwrap().pages.last_mut().unwrap();
            let of = |n: &str| page.visuals.iter().position(|v| v.name == n).unwrap();
            let (from, to) = (of(&with_measure), of(&with_calc));
            let (objects, sort) = {
                let x = &page.visuals[from].visual_extra;
                (x["objects"].clone(), x["query"]["sortDefinition"].clone())
            };
            let x = &mut page.visuals[to].visual_extra;
            x.insert("objects".into(), as_calculation(&objects, "Made", e, false));
            x["query"]["sortDefinition"] = as_calculation(&sort, "Made", e, true);

            let (got, want) = (data(&s, &with_calc), data(&s, &with_measure));
            let rows = |d: &Value| -> Vec<Value> {
                d["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| r[0].clone())
                    .collect()
            };
            if rows(&got) != rows(&want) {
                wrong.push(format!(
                    "{e} {direction}: sorted {:?}, {:?}",
                    rows(&got),
                    rows(&want)
                ));
            }
            assert!(
                want["cell_styles"].is_array() || k == 4 || k == 6,
                "{e}: no style to compare"
            );
            if got["cell_styles"] != want["cell_styles"] {
                wrong.push(format!(
                    "{e} {direction}: {}\n  {}",
                    got["cell_styles"], want["cell_styles"]
                ));
            }
            let mut written = Vec::new();
            for (n, v) in [("calc.csv", &with_calc), ("measure.csv", &with_measure)] {
                run(
                    &mut s,
                    "visual.export_data",
                    json!({"page": "Main", "visual": v, "out": out(n)}),
                );
                written.push(std::fs::read_to_string(out(n)).unwrap());
            }
            if written[0] != written[1] {
                wrong.push(format!(
                    "{e} {direction}: exported\n{}\n{}",
                    written[0], written[1]
                ));
            }
        }
    }
    assert_none(&wrong);
}

/// A time of day is told to the fraction of a second in the total too, where the data writes seconds.
#[test]
fn a_time_less_its_total_is_nothing() {
    for shape in [Shape::Table, Shape::Matrix] {
        let mut s = model(&mixed(), "en-US");
        let v = visual(&mut s, shape, &[]);
        calc(&mut s, &v, "gap", "[M] - COLLAPSEALL([M], ROWS)");
        calc(&mut s, &v, "same", "[M] = COLLAPSEALL([M], ROWS)");
        let d = data(&s, &v);
        let of = |name: &str| {
            cells(&d, name)
                .into_iter()
                .filter(|c| c.0.starts_with("total") || c.0.starts_with("0/0"))
        };
        assert_eq!(of("same").count(), 1, "{shape:?}");
        assert!(
            of("same").all(|c| c.1 == true),
            "{shape:?}: {:?}",
            cells(&d, "gap")
        );
        // (the row with the latest moment has the total's)
        assert!(
            cells(&d, "same")
                .iter()
                .any(|c| c.0.starts_with("row") && c.1 == true),
            "{shape:?}"
        );
    }
}

/// The calculations of a query's table with a visual shape have the types of a visual's.
#[test]
fn a_shaped_tables_calculations_are_those_of_a_visual() {
    let calcs = [
        "[D] + 1",
        "[M] - FIRST([M])",
        "[D] & \" \" & [Name]",
        "DATEDIFF(PREVIOUS([D]), [D], DAY)",
        "FORMAT([M], \"dd/mm/yyyy hh:nn\")",
        "RUNNINGSUM([SC] / 7)",
        "IF([On], [D])",
        "[c0] - [D]",
    ];
    let mut s = model(&mixed(), "fr-FR");
    let v = visual(&mut s, Shape::Table, &[]);
    let mut columns = String::new();
    for (k, e) in calcs.iter().enumerate() {
        calc(&mut s, &v, &format!("c{k}"), e);
        columns.push_str(&format!(" COLUMN V[c{k}] = {e}"));
    }
    let read: Vec<String> = MEASURES.iter().map(|(m, _)| format!("\"{m}\", [{m}]")).collect();
    let q = format!(
        "DEFINE TABLE V = SUMMARIZECOLUMNS(T[Id], {}) WITH VISUAL SHAPE AXIS ROWS GROUP [Id] ORDER BY [Id]{columns} \
         EVALUATE V ORDER BY V[Id]",
        read.join(", ")
    );
    let answer = run(&mut s, "dax.evaluate", json!({"query": q}));
    let rows = answer["results"][0]["rows"].as_array().unwrap();
    let d = data(&s, &v);
    for (k, e) in calcs.iter().enumerate() {
        let shown = cells(&d, &format!("c{k}"));
        let shown = shown.iter().filter(|c| c.0.starts_with("row"));
        let asked = rows.iter().map(|r| r[format!("V[c{k}]")].clone());
        for (a, b) in asked.zip(shown) {
            assert!(alike(&a, &b.1), "{e}: {a} asked, {b:?} shown");
        }
    }
}

/// A blank date plus a number is a date among the others, so that the column holds dates alone.
#[test]
fn a_calculation_of_dates_with_a_blank_one_has_dates_alone() {
    let mut s = model(&mixed(), "en-US");
    let v = visual(&mut s, Shape::Table, &[]);
    calc(&mut s, &v, "next", "[D] + 1");
    let d = data(&s, &v);
    let columns = d["columns"].as_array().unwrap();
    let c = columns.iter().find(|c| c["name"] == "next").unwrap();
    assert_eq!(c["data_type"], "dateTime");
    assert!(cells(&d, "next").iter().all(|c| c.1.is_string()));
}

/// The types a calculation reads of the measures, of its variables and of its own results are those
/// the evaluator tells: through `DIVIDE`, an iterator's average and the results of an `IF`.
#[test]
fn a_type_told_through_a_branch_or_an_average_is_the_measures() {
    let mut wrong = Vec::new();
    for shape in [Shape::Table, Shape::Matrix] {
        let mut s = model(&mixed(), "en-US");
        for (name, e) in [
            ("Each", "DIVIDE(SUM(T[C]), SUM(T[N]))"),
            ("Mean", "AVERAGEX(T, T[C])"),
            ("Some", "IF(SUM(T[N]) > 2, SUM(T[C]), BLANK())"),
        ] {
            measure(&mut s, name, e);
        }
        let shown = ["Each", "Mean", "Some"].map(str::to_string);
        let cases = [
            "[Each] / 3",
            "[Mean] / 7",
            "[Some] / 7",
            "ISCURRENCY([Each])",
            "VAR r = IF([SN] > 2, 2.5, 3) RETURN ([SC] + r) / 7",
            "VAR r = DIVIDE([SC], [SN]) RETURN ([SC] + r) / 3",
            "IF([SN] >= 0, [D] + 7, BLANK())",
            "IF([Last] > 0, [D] + 7, BLANK())",
        ];
        for (k, e) in cases.iter().enumerate() {
            let name = format!("c{k}");
            measure(&mut s, &name, e);
            let mut more = shown.to_vec();
            let with_calc = visual(&mut s, shape, &more);
            calc(&mut s, &with_calc, &name, e);
            more.push(name.clone());
            let with_measure = visual(&mut s, shape, &more);
            let (got, want) = (data(&s, &with_calc), data(&s, &with_measure));
            for (g, w) in cells(&got, &name).iter().zip(&cells(&want, &name)) {
                if !alike(&g.1, &w.1) {
                    wrong.push(format!("{shape:?} {e}: {g:?}, the measure {w:?}"));
                }
            }
            if e.contains("[D]") {
                let c = got["columns"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|c| c["name"] == *name);
                assert_eq!(c.unwrap()["data_type"], "dateTime", "{e}");
                assert!(cells(&got, &name).iter().all(|c| !c.1.is_number()), "{e}");
            }
        }
    }
    assert_none(&wrong);
}

/// The visual `name`'s sort is by the calculation (`calc`) or measure `Made`.
fn sort_by_made(s: &mut Session, name: &str, expression: Option<&str>, direction: &str) {
    if expression.is_none() {
        run(
            s,
            "visual.set_sort",
            json!({"page": "Main", "visual": name, "field": "[Made]", "direction": direction}),
        );
        return;
    }
    let page = s.report.as_mut().unwrap().pages.last_mut().unwrap();
    let v = page.visuals.iter_mut().find(|v| v.name == name).unwrap();
    let direction = if direction == "asc" {
        "Ascending"
    } else {
        "Descending"
    };
    v.visual_extra["query"]["sortDefinition"] = json!({"sort": [{"field": {"NativeVisualCalculation":
        {"Language": "dax", "Expression": expression, "Name": "Made"}}, "direction": direction}]});
}

/// Sorted by a calculation, a matrix's groups and the members a legend or matrix columns cut in
/// pieces follow their own value, as sorted by the same measure.
#[test]
fn members_sorted_by_a_calculation_follow_their_whole_value() {
    let row = |g, k, id, n| Row {
        g,
        k,
        id,
        day: None,
        at: None,
        cur: None,
        n: Some(n),
        x: None,
        t: None,
    };
    // the largest piece is of the member with the least
    let rows = [
        row("one", "p", 1, 60),
        row("one", "q", 1, 1),
        row("two", "p", 2, 50),
        row("two", "q", 2, 50),
        row("two", "q", 3, 5),
        row("three", "p", 4, 55),
        row("three", "p", 5, 20),
    ];
    let mut wrong = Vec::new();
    for shape in [Shape::Matrix, Shape::Crossed, Shape::Multiples] {
        for direction in ["asc", "desc"] {
            let mut s = model(&rows, "en-US");
            let e = "[SN] * 2";
            measure(&mut s, "Made", e);
            let with_measure = visual(&mut s, shape, &["Made".to_string()]);
            let with_calc = visual(&mut s, shape, &[]);
            calc(&mut s, &with_calc, "Made", e);
            sort_by_made(&mut s, &with_measure, None, direction);
            sort_by_made(&mut s, &with_calc, Some(e), direction);
            let (got, want) = (data(&s, &with_calc), data(&s, &with_measure));
            let members = |d: &Value| -> Vec<Vec<Value>> {
                let groups = d["columns"].as_array().unwrap();
                let groups = groups.iter().take_while(|c| c["kind"] == "column").count();
                let levels = d["subtotals"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|l| &l["data"]);
                std::iter::once(&d["rows"])
                    .chain(levels)
                    .map(|rows| {
                        let rows = rows.as_array().unwrap().iter();
                        rows.map(|r| r.as_array().unwrap()[..groups].iter().cloned().collect())
                            .collect()
                    })
                    .collect()
            };
            if members(&got) != members(&want) {
                wrong.push(format!(
                    "{shape:?} {direction}:\n  {:?}\n  {:?}",
                    members(&got),
                    members(&want)
                ));
            }
        }
    }
    assert_none(&wrong);
}

/// A walk follows the grouping field the visual is sorted by wherever its calculation stands among the
/// fields.
#[test]
fn a_calculation_before_the_grouping_fields_walks_as_one_after_them() {
    let mut s = model(&mixed(), "en-US");
    let fields = ["T[G]", "T[K]", "T[Last]"].map(|f| json!({"role": "Values", "field": f}));
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": fields}),
    );
    let v = v["visual"].as_str().unwrap().to_string();
    calc(&mut s, &v, "sum", "RUNNINGSUM([Last])");
    run(
        &mut s,
        "visual.set_sort",
        json!({"page": "Main", "visual": v, "field": "T[K]", "direction": "desc"}),
    );
    let after = cells(&data(&s, &v), "sum");
    let page = s.report.as_mut().unwrap().pages.last_mut().unwrap();
    let visual = page.visuals.iter_mut().find(|x| x.name == v).unwrap();
    visual.fields.rotate_right(1);
    let projections = visual.visual_extra["query"]["queryState"]["Values"]["projections"].as_array_mut();
    projections.unwrap().rotate_right(1);
    s.preview.revised();
    s.revision += 1;
    let d = data(&s, &v);
    assert_eq!(d["columns"][0]["name"], "sum");
    assert_eq!(cells(&d, "sum"), after);
}

/// A sort by a calculation leaves no style of the rows as they were.
#[test]
fn a_sorted_visuals_styles_are_its_own_rows() {
    let rows: Vec<Row> = (0..1500)
        .map(|i| Row {
            g: "one",
            k: "p",
            id: i,
            day: None,
            at: None,
            cur: None,
            n: Some(i),
            x: None,
            t: None,
        })
        .collect();
    let mut s = model(&rows, "en-US");
    let v = visual(&mut s, Shape::Table, &[]);
    let e = "[Last] * 2";
    calc(&mut s, &v, "Made", e);
    let rule = json!({"rules": {"field": "[SN]", "cases": [{"op": "<", "value": 5, "color": "#FF0000"}]}});
    run(
        &mut s,
        "visual.conditional",
        json!({"page": "Main", "visual": v, "target": "background", "series": "[SN]", "rule": rule}),
    );
    assert_eq!(data(&s, &v)["cell_styles"].as_array().map(Vec::len), Some(5));
    sort_by_made(&mut s, &v, Some(e), "desc");
    s.preview.revised();
    s.revision += 1;
    let d = data(&s, &v);
    assert!(d["rows"].as_array().unwrap().len() < 1495);
    assert_eq!(d["rows"][0][0], 1499);
    assert!(d["cell_styles"].is_null(), "{}", d["cell_styles"]);
}

/// The average of equal numbers is that number, as `AVERAGEX` gives it.
#[test]
fn an_average_stays_among_its_numbers() {
    let mut rows = mixed();
    for r in &mut rows {
        r.x = Some(0.1);
    }
    let mut s = model(&rows, "en-US");
    let v = visual(&mut s, Shape::Table, &[]);
    calc(&mut s, &v, "moving", "MOVINGAVERAGE([SX], 3) = 0.1");
    calc(&mut s, &v, "all", "AVERAGEX(RANGE(3), [SX]) = 0.1");
    let d = data(&s, &v);
    for c in ["moving", "all"] {
        let rows = cells(&d, c).into_iter().filter(|c| c.0.starts_with("row"));
        assert!(
            rows.clone().all(|c| c.1 == true),
            "{c}: {:?}",
            rows.collect::<Vec<_>>()
        );
    }
}

/// A running sum of dates is a number in a query too: no date is that far.
#[test]
fn a_shaped_running_sum_of_dates_is_a_number() {
    let mut s = model(&mixed(), "en-US");
    let q = "DEFINE TABLE V = SUMMARIZECOLUMNS(T[Id], \"D\", [D]) WITH VISUAL SHAPE AXIS ROWS GROUP [Id] \
             ORDER BY [Id] COLUMN V[r] = RUNNINGSUM([D]) COLUMN V[n] = [D] + 1 EVALUATE V ORDER BY V[Id]";
    let answer = run(&mut s, "dax.evaluate", json!({"query": q}));
    let rows = answer["results"][0]["rows"].as_array().unwrap();
    assert_eq!(rows[1]["V[r]"].as_f64(), Some(45_306.0 + 45_351.0), "{answer}");
    assert!(rows.iter().all(|r| r["V[n]"].is_string()), "{answer}");
}

/// A share of an amount under a calculation item is no Currency value: a visual calculation reads its
/// decimals, whether the item is chosen by a filter or on the visual's axis.
#[test]
fn a_calculation_reads_the_type_its_measure_has_under_the_calculation_items() {
    let row = |id: i64, cur: i64| Row {
        g: "a",
        k: "x",
        id,
        day: None,
        at: None,
        cur: Some(cur),
        n: None,
        x: None,
        t: None,
    };
    let rows = [row(1, 10_000), row(2, 20_000), row(3, 40_000)];
    let mut s = model(&rows, "en-US");
    run(
        &mut s,
        "calculation_group.add",
        json!({"name": "Show", "column": "As"}),
    );
    for (name, e) in [
        (
            "Share",
            "DIVIDE(SELECTEDMEASURE(), CALCULATE(SELECTEDMEASURE(), ALL(T)))",
        ),
        ("Twice", "SELECTEDMEASURE() * 2"),
        // (an item that selects another one has its type, not that of the measure)
        ("Chosen", "CALCULATE(SELECTEDMEASURE(), Show[As] = \"Share\")"),
    ] {
        run(
            &mut s,
            "calculation_item.add",
            json!({"group": "Show", "name": name, "expression": e}),
        );
    }
    fill(&s, &rows);
    let mut table = |fields: Value, of: &str| {
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
                   "fields": fields}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string();
        let item = json!({"visual": v, "page": "Main", "field": "Show[As]", "in": [of]});
        run(&mut s, "visual.filter", item);
        calc(&mut s, &v, "Third", "[SC] / 3");
        let d = data(&s, &v);
        let at = d["columns"]
            .as_array()
            .unwrap()
            .iter()
            .position(|c| c["name"] == "Third");
        d["rows"].as_array().unwrap()[0][at.unwrap()].as_f64().unwrap()
    };
    let id = json!({"role": "Values", "field": "T[Id]"});
    let amount = json!({"role": "Values", "field": "T[SC]"});
    let item = json!({"role": "Values", "field": "Show[As]"});
    for fields in [json!([id, amount]), json!([item, id, amount])] {
        for of in ["Share", "Chosen"] {
            let got = table(fields.clone(), of);
            assert!((got - 1.0 / 21.0).abs() < 1e-12, "{fields} {of}: {got}");
        }
    }
}
