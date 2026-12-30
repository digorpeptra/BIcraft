//! Visual calculations over whole numbers past 2^53 (G324): the members of an axis that share
//! their nearest double stay apart, and what is computed from such numbers is what the evaluator
//! computes for the same measure written in DAX.
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` set how many random calculations are compared and
//! from which seed. `cargo test --release -p bicraft-engine viscalc_micro -- --ignored
//! --nocapture` times calculations over ordinary numbers (`BICRAFT_MICRO_ROWS` members, default
//! 100,000): the best of five.

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::store::ColData;
use crate::Session;

pub(super) fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

pub(super) struct Rng(pub(super) u64);

impl Rng {
    pub(super) fn below(&mut self, n: u64) -> u64 {
        // (splitmix64)
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % n
    }

    pub(super) fn pick<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len() as u64) as usize]
    }
}

/// A row of the table `T`: a group, an identifier, two whole numbers and a decimal one.
type Row = (&'static str, i64, Option<i64>, Option<i64>, f64);

/// `T` holding `rows`, with a measure per number: `[Last]` is the identifier.
fn model(rows: &[Row]) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Whole"}));
    run(
        &mut s,
        "table.add",
        json!({"name": "T", "partition": {"source_type": "m", "expression": "#table({}, {})"}}),
    );
    let types = [
        ("G", "string"),
        ("Id", "int64"),
        ("A", "int64"),
        ("B", "int64"),
        ("P", "double"),
    ];
    for (name, ty) in types {
        run(
            &mut s,
            "column.add",
            json!({"table": "T", "name": name, "data_type": ty}),
        );
    }
    for (name, e) in [
        ("SA", "SUM(T[A])"),
        ("SB", "SUM(T[B])"),
        ("SP", "SUM(T[P])"),
        ("Last", "MAX(T[Id])"),
    ] {
        measure(&mut s, name, e);
    }
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    let whole = |v: &Option<i64>| v.map_or(CellValue::Null, CellValue::Int);
    let columns: [Vec<CellValue>; 5] = [
        rows.iter().map(|r| CellValue::Text(r.0.into())).collect(),
        rows.iter().map(|r| CellValue::Int(r.1)).collect(),
        rows.iter().map(|r| whole(&r.2)).collect(),
        rows.iter().map(|r| whole(&r.3)).collect(),
        rows.iter().map(|r| CellValue::Real(r.4)).collect(),
    ];
    let columns = types
        .iter()
        .zip(columns)
        .map(|((name, _), v)| ((*name).to_string(), ColData::from_stored(v).unwrap()))
        .collect();
    super::super::inject_table(&s, "T", rows.len(), columns);
    s
}

pub(super) fn measure(s: &mut Session, name: &str, e: &str) {
    run(
        s,
        "measure.add",
        json!({"table": "T", "name": name, "expression": e}),
    );
}

const MEASURES: [&str; 4] = ["SA", "SB", "SP", "Last"];

/// The visual of the identifiers (under their groups in a matrix) with the measures `more`.
fn visual(s: &mut Session, matrix: bool, more: &[String]) -> String {
    let axis = if matrix { "Rows" } else { "Values" };
    let mut fields = Vec::new();
    if matrix {
        fields.push(json!({"role": axis, "field": "T[G]"}));
    }
    fields.push(json!({"role": axis, "field": "T[Id]"}));
    let shown = MEASURES
        .iter()
        .map(|m| (*m).to_string())
        .chain(more.iter().cloned());
    fields.extend(shown.map(|m| json!({"role": "Values", "field": format!("T[{m}]")})));
    let kind = if matrix { "pivotTable" } else { "tableEx" };
    let v = run(
        s,
        "visual.add",
        json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": fields}),
    );
    v["visual"].as_str().unwrap().to_string()
}

pub(super) fn calc(s: &mut Session, v: &str, name: &str, e: &str) {
    run(
        s,
        "visual.calculation.add",
        json!({"page": "Main", "visual": v, "name": name, "expression": e}),
    );
}

pub(super) fn data(s: &Session, name: &str) -> Value {
    let snap = s.snapshot();
    let pages = snap["report"]["pages"].as_array().unwrap();
    let mut visuals = pages.iter().flat_map(|p| p["visuals"].as_array().unwrap());
    let d = visuals.find(|v| v["name"] == name).unwrap()["data"].clone();
    assert_eq!(d["status"], "ok", "{d}");
    d
}

/// The column `name` of the rows of `d`, by identifier.
pub(super) fn column(d: &Value, name: &str) -> Vec<(i64, Value)> {
    let at = |n: &str| {
        let columns = d["columns"].as_array().unwrap();
        columns.iter().position(|c| c["name"] == n).unwrap()
    };
    assert!(d["columns"][at(name)]["reason"].is_null(), "{}", d["columns"]);
    let mut out: Vec<(i64, Value)> = d["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r[at("Id")].as_i64().unwrap(), r[at(name)].clone()))
        .collect();
    out.sort_by_key(|r| r.0);
    out
}

/// Three neighbours of one double.
const ID: i64 = 1_234_567_890_123_456_781;

#[test]
fn members_that_share_their_double_are_kept_apart() {
    let big = 4_611_686_018_427_387_905; // 2^62 + 1
    let rows = [
        ("x", ID, Some(10), Some(big), 0.5),
        ("x", ID + 1, Some(200), Some(1), 0.25),
        ("x", ID + 2, Some(3_000), Some(1), 1.0),
    ];
    let mut s = model(&rows);
    let v = visual(&mut s, false, &[]);
    let last = format!("[Id] = {}", ID + 1);
    let cases = [
        ("PREVIOUS([SA])", json!([null, 10, 200])),
        ("RUNNINGSUM([SA])", json!([10, 210, 3_210])),
        ("RUNNINGSUM([SB])", json!([big, big + 1, big + 2])),
        ("[SB] + 1", json!([big + 1, 2, 2])),
        ("[Id]", json!([ID, ID + 1, ID + 2])),
        ("[Id] - FIRST([Id])", json!([0, 1, 2])),
        ("[Id] * 2 - [Id]", json!([ID, ID + 1, ID + 2])),
        ("MOD([Id], 10)", json!([1, 2, 3])),
        ("-[Id]", json!([-ID, -ID - 1, -ID - 2])),
        ("ROUND([Id], -1)", json!([ID - 1, ID - 1, ID - 1])),
        ("RANK(ORDERBY([Id], DESC))", json!([3, 2, 1])),
        ("RANK(DENSE, ORDERBY([Last] + 0, DESC))", json!([3, 2, 1])),
        (
            "MINX(WINDOW(-1, ABS, -1, ABS), [Id])",
            json!([ID + 2, ID + 2, ID + 2]),
        ),
        (last.as_str(), json!([false, true, false])),
        (
            "[Id] & \"\"",
            json!([ID.to_string(), (ID + 1).to_string(), (ID + 2).to_string()]),
        ),
        ("LOOKUP([SA], [Id], 1234567890123456782)", json!([200, 200, 200])),
    ];
    for (k, (e, _)) in cases.iter().enumerate() {
        calc(&mut s, &v, &format!("c{k}"), e);
    }
    let d = data(&s, &v);
    let mut wrong = Vec::new();
    for (k, (e, want)) in cases.iter().enumerate() {
        let got = column(&d, &format!("c{k}"));
        let same = got.len() == 3
            && got
                .iter()
                .zip(want.as_array().unwrap())
                .all(|(g, w)| same(&g.1, w));
        if !same {
            wrong.push(format!("{e}: {got:?}, want {want}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Equal: a whole number a double may not hold by all its digits, another to 12 of them.
pub(super) fn same(got: &Value, want: &Value) -> bool {
    match (got.as_f64(), want.as_f64()) {
        (Some(x), Some(y)) => {
            let large = |v: &Value| v.as_i64().filter(|n| n.unsigned_abs() >= 9_000_000_000_000_000);
            match (large(got), large(want)) {
                (None, None) => (x - y).abs() <= 1e-12 * x.abs().max(y.abs()),
                (g, w) => g == w,
            }
        }
        _ => got == want,
    }
}

/// A number computed from the measures, written alike in both languages.
fn scalar(r: &mut Rng, ids: &[i64], depth: u32) -> String {
    if depth == 0 || r.below(4) == 0 {
        return match r.below(12) {
            0 => format!("({})", r.pick(ids)),
            1 => (r.below(9) + 1).to_string(),
            2 => "[SP]".into(),
            3..=5 => "[Last]".into(),
            6..=8 => "[SB]".into(),
            _ => "[SA]".into(),
        };
    }
    let a = scalar(r, ids, depth - 1);
    let b = scalar(r, ids, depth - 1);
    match r.below(11) {
        0..=2 => format!("({a} + {b})"),
        3 | 4 => format!("({a} - {b})"),
        5 => format!("({a} * {b})"),
        6 => format!("ABS({a})"),
        7 => format!("(-{a})"),
        8 => format!("MOD({a}, {})", r.pick(&["7", "1000", "-9", "1234567890123456"])),
        9 => match r.below(3) {
            0 => format!("ROUND({a}, {})", r.pick(&["0", "-1", "-3"])),
            1 => format!("SIGN({a})"),
            _ => format!("{}({a}, {b})", r.pick(&["MIN", "MAX"])),
        },
        _ => {
            let (c, d) = (scalar(r, ids, 0), scalar(r, ids, 0));
            format!("IF({c} {} {d}, {a}, {b})", r.pick(&["=", "<", ">", "<=", "<>"]))
        }
    }
}

/// A visual calculation and the same measure in DAX, for the identifiers of a table or those of
/// each group of a matrix.
fn pair(r: &mut Rng, ids: &[i64], matrix: bool) -> (String, String) {
    let e = scalar(r, ids, 2);
    let reset = if matrix { ", HIGHESTPARENT" } else { "" };
    let part = if matrix { ", PARTITIONBY([G])" } else { "" };
    let all = "CALCULATETABLE(VALUES(T[Id]), ALL(T[Id]))";
    let near = |n: u64| format!("TOPN({n}, FILTER({all}, T[Id] <= c), T[Id], DESC)");
    let dax = |body: String| format!("VAR c = MAX(T[Id]) RETURN {body}");
    match r.below(12) {
        0 | 1 => (
            format!("RUNNINGSUM({e}{reset})"),
            dax(format!("SUMX(FILTER({all}, T[Id] <= c), CALCULATE({e}))")),
        ),
        2 => (
            format!("MOVINGAVERAGE({e}, 3{reset})"),
            dax(format!("AVERAGEX({}, CALCULATE({e}))", near(3))),
        ),
        3 => (
            format!("PREVIOUS({e}{reset})"),
            dax(format!(
                "MAXX(TOPN(1, FILTER({all}, T[Id] < c), T[Id], DESC), CALCULATE({e}))"
            )),
        ),
        4 => (
            format!("NEXT({e}{reset})"),
            dax(format!(
                "MAXX(TOPN(1, FILTER({all}, T[Id] > c), T[Id], ASC), CALCULATE({e}))"
            )),
        ),
        5 => (
            format!("{e} - FIRST({e}{reset})"),
            dax(format!("{e} - MAXX(TOPN(1, {all}, T[Id], ASC), CALCULATE({e}))")),
        ),
        6 | 7 => {
            let f = r.pick(&["SUMX", "MINX", "MAXX", "AVERAGEX", "COUNTX", "COUNTAX"]);
            (
                format!("{f}(WINDOW(-2, REL, 0, REL, ORDERBY([Id]){part}), {e})"),
                dax(format!("{f}({}, CALCULATE({e}))", near(3))),
            )
        }
        8 => {
            let e = format!("({e} + 0)");
            (
                format!("RANK(DENSE, ORDERBY({e}, DESC){part})"),
                format!("RANKX({all}, CALCULATE({e}), , DESC, DENSE)"),
            )
        }
        9 if !matrix => {
            let id = r.pick(ids);
            (
                format!("LOOKUP({e}, [Id], {id})"),
                format!("CALCULATE({e}, T[Id] = {id})"),
            )
        }
        10 => (
            format!("COLLAPSE({e}, ROWS)"),
            format!("CALCULATE({e}, ALL(T[Id]))"),
        ),
        _ => (e.clone(), e),
    }
}

/// Random calculations over random numbers, large and ordinary, beside the same measures.
#[test]
fn calculations_on_whole_numbers_are_the_measures_in_dax() {
    let var = |name: &str, or: u64| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(or)
    };
    let (cases, start) = (var("BICRAFT_FUZZ_CASES", 240), var("BICRAFT_FUZZ_SEED", 324));
    const EACH: u64 = 12;
    let mut wrong: Vec<String> = Vec::new();
    let mut large = 0;
    for seed in (0..cases.div_ceil(EACH)).map(|k| start.wrapping_add(k)) {
        let mut r = Rng(seed);
        let (first, step) = *r.pick(&[(ID, 1), (ID, 1), (-ID, 1), (ID, 1_024), (1, 3)]);
        // (sums and products of two within 64 bits, or not)
        let size = *r.pick(&[1_000u64, 4_000_000_000, 1_000_000_000_000_000_000]);
        let number = |r: &mut Rng| {
            let n = r.below(size) as i64;
            let n = if r.below(5) == 0 { -n } else { n };
            (r.below(12) > 0).then_some(n)
        };
        let rows: Vec<Row> = (0..3 + r.below(22) as i64)
            .map(|k| {
                let g = *r.pick(&["x", "y"]);
                let (a, b) = (number(&mut r), number(&mut r));
                (g, first + k * step, a, b, r.below(4_000) as f64 / 8.0)
            })
            .collect();
        let ids: Vec<i64> = rows.iter().map(|r| r.1).collect();
        let mut s = model(&rows);
        let matrix = r.below(2) == 0;
        let pairs: Vec<(String, String)> = (0..EACH).map(|_| pair(&mut r, &ids, matrix)).collect();
        let names: Vec<String> = (0..pairs.len()).map(|k| format!("m{k}")).collect();
        for (name, (_, dax)) in names.iter().zip(&pairs) {
            measure(&mut s, name, dax);
        }
        let (with_calcs, with_measures) = (visual(&mut s, matrix, &[]), visual(&mut s, matrix, &names));
        for (name, (e, _)) in names.iter().zip(&pairs) {
            calc(&mut s, &with_calcs, name, e);
        }
        let (got, want) = (data(&s, &with_calcs), data(&s, &with_measures));
        for (name, (e, dax)) in names.iter().zip(&pairs) {
            let (g, w) = (column(&got, name), column(&want, name));
            large += w
                .iter()
                .filter(|v| v.1.as_i64().is_some_and(|n| n.unsigned_abs() > 1 << 53))
                .count();
            // (a visual leaves out the rows whose measures are all blank: none here, `[Last]`)
            assert_eq!(g.len(), rows.len());
            if let Some((g, w)) = g.iter().zip(&w).find(|(g, w)| g.0 != w.0 || !same(&g.1, &w.1)) {
                wrong.push(format!(
                    "seed {seed}, matrix {matrix}: {e}\n  {g:?}\n  {w:?} by {dax}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
    assert!(
        cases < 100 || large as u64 > cases,
        "{large} large numbers compared"
    );
}

/// Rows with a blank, a zero, a negative number and texts to read, one of them blank.
const MIXED: [Row; 6] = [
    ("x", 1, Some(10), Some(4), 0.5),
    ("b", 2, Some(0), Some(3), -2.5),
    ("x", 3, None, Some(0), 1.0),
    ("", 4, Some(-7), None, 0.0),
    ("Abc", 5, None, None, 0.1),
    ("12", 6, Some(3), Some(-2), 12.25),
];

/// Every scalar function and operator of visual calculations gives what the evaluator gives for the
/// same expression in a measure, blanks, zeros, infinities and texts included (G378).
#[test]
fn a_scalar_calculation_is_the_measure_of_the_same_text() {
    let mut s = model(&MIXED);
    measure(&mut s, "Name", "MAX(T[G])");
    measure(&mut s, "None", "IF([Last] > 3, MAX(T[G]))");
    let one = ["ABS", "INT", "SIGN", "EXP", "SQRT", "ISBLANK", "NOT", "-", "+"];
    let two = [
        "ROUND", "MOD", "POWER", "MIN", "MAX", "DIVIDE", "AND", "OR", "COALESCE",
    ];
    let infix = [
        "+", "-", "*", "/", "^", "&", "=", "==", "<>", "<", "<=", ">", ">=", "&&", "||",
    ];
    let mut cases: Vec<String> = Vec::new();
    for a in ["[SA]", "[SB]", "[SP]", "BLANK()", "[SA] / [SB]"] {
        for f in one {
            // (a square root of what is not negative)
            let a = if f == "SQRT" {
                format!("ABS({a})")
            } else {
                a.to_string()
            };
            cases.push(format!("{f}({a})"));
        }
    }
    for f in two {
        for (a, b) in [
            ("[SA]", "[SB]"),
            ("[SP]", "[SA]"),
            ("BLANK()", "[SP]"),
            ("[SA]", "2"),
        ] {
            // (0 divides no number, a negative one has no fractional power)
            cases.push(match f {
                "MOD" => format!("MOD({a}, IF({b} = 0, 3, {b}))"),
                "POWER" => format!("POWER({a}, ABS(INT({b})))"),
                _ => format!("{f}({a}, {b})"),
            });
        }
    }
    for op in infix {
        for (a, b) in [
            ("[SA]", "[SB]"),
            ("[SP]", "[SA]"),
            ("[SA]", "BLANK()"),
            ("0", "[SA]"),
        ] {
            cases.push(format!("({a}) {op} ({b})"));
        }
    }
    for op in ["=", "==", "<>", "<", ">=", "&"] {
        cases.push(format!("[Name] {op} \"X\""));
        cases.push(format!("[None] {op} BLANK()"));
        cases.push(format!("[None] {op} \"\""));
    }
    for e in [
        "SWITCH([SA], 0, \"zero\", BLANK(), \"none\", 10, \"ten\", \"other\")",
        "SWITCH([SA], BLANK(), \"none\", 0, \"zero\")",
        "SWITCH([Name], \"X\", 1, \"\", 2, 3)",
        "SWITCH(TRUE(), [SA] > 3, \"a\", [SB] > 3, \"b\", \"c\")",
        "IF([SA] / [SB] > 1, \"more\", \"less\")",
        "IF([SA], 1, 2)",
        "IF(\"\", 1, 2)",
        "IF(\"True\", 1, 2)",
        "LN(ABS([SP]) + 1)",
        "LN(BLANK()) < 0",
        "(0.1 + 0.2) & \"\"",
        "([SP] / 3) & \"\"",
        "([SA] > 0) & \"\"",
        "DIVIDE([SA], [SB], -1)",
        "DIVIDE([SA], 0, [SP])",
        "\"12\" + [SA]",
        "ROUND([SP], BLANK())",
        "TRUE() + [SA]",
    ] {
        cases.push(e.to_string());
    }
    let names: Vec<String> = (0..cases.len()).map(|k| format!("m{k}")).collect();
    for (n, e) in names.iter().zip(&cases) {
        measure(&mut s, n, e);
    }
    let more = ["Name".to_string(), "None".to_string()];
    let with_calcs = visual(&mut s, false, &more);
    let with_measures = visual(&mut s, false, &names);
    for (n, e) in names.iter().zip(&cases) {
        calc(&mut s, &with_calcs, n, e);
    }
    let (got, want) = (data(&s, &with_calcs), data(&s, &with_measures));
    let mut wrong = Vec::new();
    for (n, e) in names.iter().zip(&cases) {
        let (g, w) = (column(&got, n), column(&want, n));
        if !g.iter().zip(&w).all(|(g, w)| same(&g.1, &w.1)) {
            wrong.push(format!("{e}\n  {g:?}\n  {w:?} as a measure"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {}:\n{}",
        wrong.len(),
        cases.len(),
        wrong.join("\n")
    );
}

/// Every aggregation of visual calculations over the cells, beside the same iterator over the members in
/// a measure; numbers, texts, and what both refuse.
#[test]
fn an_aggregation_over_the_cells_is_the_iterator_over_the_members() {
    let mut s = model(&MIXED);
    measure(&mut s, "Name", "IF([Last] <> 2, MAX(T[G]))");
    let mut cases: Vec<(String, String)> = Vec::new();
    let members = "ALL(T[Id])";
    let cells = "WINDOW(1, ABS, -1, ABS)";
    for f in ["SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX", "COUNTAX"] {
        let numbers = ["[SA]", "[SP]", "[SA] * [SP]", "BLANK()", "[SA] / 4"];
        let texts: &[&str] = if matches!(f, "SUMX" | "AVERAGEX") {
            &[]
        } else {
            &["[Name]"]
        };
        for e in numbers.iter().chain(texts) {
            cases.push((
                format!("{f}({cells}, {e})"),
                format!("{f}({members}, CALCULATE({e}))"),
            ));
        }
    }
    cases.push((
        format!("COUNTAX({cells}, [SA] > 1)"),
        format!("COUNTAX({members}, CALCULATE([SA] > 1))"),
    ));
    // (over a column of the visual, the values of its cells)
    for field in ["SA", "SP", "Name"] {
        let list = format!("SELECTCOLUMNS({members}, \"v\", CALCULATE([{field}]))");
        let over = |x: &str| format!("{x}({list}, [v])");
        let mut of = vec![
            ("MIN", over("MINX")),
            ("MAX", over("MAXX")),
            ("COUNT", over("COUNTX")),
            ("COUNTA", over("COUNTAX")),
            ("COUNTBLANK", format!("COUNTROWS(FILTER({list}, ISBLANK([v])))")),
            ("DISTINCTCOUNT", format!("COUNTROWS(DISTINCT({list}))")),
        ];
        if field != "Name" {
            of.push(("SUM", over("SUMX")));
            of.push(("AVERAGE", over("AVERAGEX")));
        }
        for (f, dax) in of {
            cases.push((format!("CALCULATE({f}([{field}]), {cells})"), dax));
        }
    }
    let names: Vec<String> = (0..cases.len()).map(|k| format!("m{k}")).collect();
    for (n, (_, dax)) in names.iter().zip(&cases) {
        measure(&mut s, n, dax);
    }
    let with_calcs = visual(&mut s, false, &["Name".to_string()]);
    let with_measures = visual(&mut s, false, &names);
    for (n, (e, _)) in names.iter().zip(&cases) {
        calc(&mut s, &with_calcs, n, e);
    }
    let (got, want) = (data(&s, &with_calcs), data(&s, &with_measures));
    let mut wrong = Vec::new();
    for (n, (e, dax)) in names.iter().zip(&cases) {
        let (g, w) = (column(&got, n), column(&want, n));
        if !g.iter().zip(&w).all(|(g, w)| same(&g.1, &w.1)) {
            wrong.push(format!("{e}\n  {g:?}\n  {w:?} by {dax}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What the evaluator refuses in a measure has no value in a visual calculation either, and says why.
#[test]
fn a_calculation_refuses_what_a_measure_refuses() {
    let mut wrong = Vec::new();
    for (e, dax) in [
        ("SQRT([SA])", "SQRT([SA])"),
        ("LN([SA])", "LN([SA])"),
        ("MOD([SP], [SB])", "MOD([SP], [SB])"),
        ("POWER([SA], -1)", "POWER([SA], -1)"),
        ("TRUE() = [SA]", "TRUE() = [SA]"),
        ("[Name] > 3", "[Name] > 3"),
        (
            "SUMX(WINDOW(1, ABS, -1, ABS), [SA] > 1)",
            "SUMX(ALL(T[Id]), CALCULATE([SA] > 1))",
        ),
        (
            "MAXX(WINDOW(1, ABS, -1, ABS), [SA] > 1)",
            "MAXX(ALL(T[Id]), CALCULATE([SA] > 1))",
        ),
        (
            "SUMX(WINDOW(1, ABS, -1, ABS), [Name])",
            "SUMX(ALL(T[Id]), CALCULATE([Name]))",
        ),
    ] {
        let mut s = model(&MIXED);
        measure(&mut s, "Name", "MAX(T[G])");
        run(
            &mut s,
            "measure.add",
            json!({"table": "T", "name": "m", "expression": dax, "force": true}),
        );
        let with_measure = visual(&mut s, false, &["m".to_string()]);
        let with_calc = visual(&mut s, false, &["Name".to_string()]);
        run(
            &mut s,
            "visual.calculation.add",
            json!({"page": "Main", "visual": with_calc, "name": "c", "expression": e, "force": true}),
        );
        let snap = s.snapshot();
        let pages = snap["report"]["pages"].as_array().unwrap();
        let of = |name: &str| {
            let mut visuals = pages.iter().flat_map(|p| p["visuals"].as_array().unwrap());
            &visuals.find(|v| v["name"] == name).unwrap()["data"]
        };
        let columns = of(&with_calc)["columns"].as_array().unwrap();
        let c = columns.iter().find(|c| c["name"] == "c").unwrap();
        if of(&with_measure)["status"] == "ok" || !c["reason"].is_string() {
            wrong.push(format!("{e}: {c}, {} as a measure", of(&with_measure)["status"]));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Windows wide enough to be read from running sums: an infinite value, texts and truth values count in the
/// windows that hold them, and in no other.
#[test]
fn a_wide_window_holds_its_own_values_alone() {
    // (the second row divides by zero, and is the only one with a text that is no number)
    let rows: Vec<Row> = (0..2_600)
        .map(|k| {
            let b = if k == 1 { 0 } else { 2 };
            (if k == 1 { "text" } else { "7" }, k, Some(k), Some(b), 0.5)
        })
        .collect();
    let mut s = model(&rows);
    measure(&mut s, "Name", "MAX(T[G])");
    let v = visual(&mut s, false, &["Name".to_string()]);
    let w = "WINDOW(-1099, REL, 0, REL)";
    calc(&mut s, &v, "sum", &format!("SUMX({w}, [SA] / [SB])"));
    calc(&mut s, &v, "names", &format!("COUNTX({w}, [Name])"));
    calc(
        &mut s,
        &v,
        "count",
        &format!("COUNTX({w}, IF([SA] <> 5, [Name]))"),
    );
    let mut d = Value::Null;
    for offset in [0, 1_000, 2_000] {
        let p = json!({"page": "Main", "visual": v, "offset": offset, "limit": 1_000});
        let window = run(&mut s, "visual.rows", p)["data"].clone();
        match d["rows"].as_array_mut() {
            Some(rows) => rows.extend(window["rows"].as_array().unwrap().iter().cloned()),
            None => d = window,
        }
    }
    let at = |name: &str, k: i64| {
        let c = column(&d, name);
        c.iter().find(|r| r.0 == k).unwrap().1.clone()
    };
    // half the sum of 1100 numbers up to the row's
    let half = |k: i64| json!((k * 1_100 - 1_099 * 1_100 / 2) as f64 / 2.0);
    assert_eq!(at("sum", 1_050), json!("Infinity"), "holds the infinite value");
    for k in [1_101, 2_000, 2_599] {
        assert!(same(&at("sum", k), &half(k)), "{k}: {}", at("sum", k));
    }
    for (name, row, want) in [
        ("names", 2_000, 1_100),
        ("count", 1_050, 1_050),
        ("count", 1_200, 1_100),
    ] {
        assert!(
            same(&at(name, row), &json!(want)),
            "{name} {row}: {}",
            at(name, row)
        );
    }
}

/// A sum of more operands than a tree has levels is one flat node: a decimal operand makes it decimal,
/// and a variable in it has its type, as in a short one.
#[test]
fn a_long_sum_has_the_type_of_a_short_one() {
    let mut s = model(&[("x", ID, Some(1), None, 2.0), ("y", ID + 9, Some(1), None, 4.0)]);
    let v = visual(&mut s, false, &[]);
    let long = " + 0".repeat(200);
    let sums = ["[SP] + [Last]", "(VAR a = [SA] * 3037000499 RETURN a * a)"];
    for (k, e) in sums.iter().enumerate() {
        calc(&mut s, &v, &format!("short{k}"), &format!("{e} + 0"));
        calc(&mut s, &v, &format!("long{k}"), &format!("{e}{long}"));
    }
    let d = data(&s, &v);
    for (k, e) in sums.iter().enumerate() {
        assert_eq!(
            column(&d, &format!("long{k}")),
            column(&d, &format!("short{k}")),
            "{e}"
        );
    }
}

/// The calculations of a query's table with a visual shape know its whole-number columns, as those of a
/// visual do: numbers a double holds, whose sums and products it does not.
#[test]
fn a_shaped_tables_calculations_are_those_of_a_visual_on_whole_numbers() {
    let n = 8_000_000_000_000_001;
    let mut s = model(&[
        ("x", 1, Some(n), None, 0.5),
        ("x", 2, Some(n), None, 0.5),
        ("x", 3, Some(n), None, 0.5),
    ]);
    let v = visual(&mut s, false, &[]);
    let calcs = ["RUNNINGSUM([SA])", "[SA] * 3", "[c1] - [SA]", "[SP] * [SA] * 3"];
    let mut columns = String::new();
    for (k, e) in calcs.iter().enumerate() {
        calc(&mut s, &v, &format!("c{k}"), e);
        columns.push_str(&format!(" COLUMN V[c{k}] = {e}"));
    }
    let d = data(&s, &v);
    let q = format!(
        "DEFINE TABLE V = SUMMARIZECOLUMNS(T[Id], \"SA\", [SA], \"SP\", [SP]) \
         WITH VISUAL SHAPE AXIS ROWS GROUP [Id] ORDER BY [Id]{columns} EVALUATE V ORDER BY V[Id]"
    );
    let answer = run(&mut s, "dax.evaluate", json!({"query": q}));
    let rows = answer["results"][0]["rows"].as_array().unwrap();
    for (k, e) in calcs.iter().enumerate() {
        let shown: Vec<Value> = column(&d, &format!("c{k}")).into_iter().map(|c| c.1).collect();
        let asked: Vec<Value> = rows.iter().map(|r| r[format!("V[c{k}]")].clone()).collect();
        let alike = asked.len() == 3 && asked.iter().zip(&shown).all(|(a, b)| same(a, b));
        assert!(alike, "{e}: {asked:?} asked, {shown:?} shown");
    }
}

/// Times calculations over ordinary numbers, whole and decimal, along one axis.
#[test]
#[ignore = "a measure, run by hand"]
fn viscalc_micro() {
    use super::{Calc, Matrix, Split, V};
    let n: usize = std::env::var("BICRAFT_MICRO_ROWS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(100_000);
    let names: Vec<Vec<String>> = ["N", "W", "D", "c"].iter().map(|n| vec![(*n).into()]).collect();
    let mut r = Rng(7);
    let leaves: Vec<Vec<V>> = (0..n)
        .map(|k| {
            let (w, d) = (r.below(1_000) as f64, r.below(4_000) as f64 / 7.0);
            vec![V::Num((k * 7 % n) as f64), V::Num(w), V::Num(d), V::Blank]
        })
        .collect();
    for e in [
        "RUNNINGSUM([W])",
        "RUNNINGSUM([D])",
        "MOVINGAVERAGE([D], 30)",
        "AVERAGEX(WINDOW(-2000, REL, 0, REL), [D])",
        "[W] * 2 + [W] - [D]",
        "PREVIOUS([W])",
        "RANK(DENSE, ORDERBY([D], DESC))",
        "SUMX(WINDOW(-5, REL, 0, REL), [W] * [D])",
    ] {
        let sp = Split {
            base: bicraft_report::Visual::default(),
            full: bicraft_report::Visual::default(),
            map: vec![Some(0), Some(1), Some(2), None],
            calcs: vec![Calc {
                at: 3,
                name: "c".into(),
                expression: e.into(),
            }],
            names: names.clone(),
            hidden: vec![false; 4],
            roles: vec!["Values".into(); 4],
        };
        let best = (0..7).map(|_| {
            let mut m = Matrix {
                rows: vec![0],
                one_row_level: true,
                names: names.clone(),
                ..Matrix::default()
            };
            m.add((1, 0, 0), leaves.clone());
            let t = std::time::Instant::now();
            let (results, _) = super::tests::evaluated(&mut m, &sp.calcs);
            let took = t.elapsed();
            assert!(results[0].is_ok(), "{results:?}");
            took
        });
        println!("{e}: {:?}", best.min().unwrap());
    }
}
