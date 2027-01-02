//! What an expression gives has one type, whichever value it takes: the types and the figures of the functions that choose
//! (docs/formats/dax-functions.md, "One type for an expression"), asked of the plan by blocks.

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::same_tests::{EXACT, Few, agree, apart, reference, session, var};
use super::super::storage::iterx::set_iterx_off;
use super::super::storage_fuzz::Rng;
use super::run::expressions::expression_hits;
use super::tests::by_blocks;
use crate::Session;

/// The types a value may have: a whole number, a decimal number, an amount, a date, a text, a truth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Of {
    Whole,
    Real,
    Amount,
    Date,
    Text,
    Truth,
}
use Of::{Amount, Date, Real, Text, Truth, Whole};

const ALL: [Of; 6] = [Whole, Real, Amount, Date, Text, Truth];

impl Of {
    /// A constant, a column of the row and a measure of the type.
    fn written(self) -> [&'static str; 3] {
        match self {
            Whole => ["2", "Sales[Qty]", "[a whole]"],
            Real => ["2.5", "Sales[Weight]", "[a real]"],
            Amount => ["CURRENCY(3)", "Sales[Amount]", "[a amount]"],
            Date => ["DATE(2024, 3, 5)", "Sales[Ship]", "[a date]"],
            Text => ["\"t\"", "Sales[Tag]", "[a text]"],
            Truth => ["TRUE()", "(Sales[Qty] > 0)", "[a truth]"],
        }
    }

    /// What tells it.
    fn asked(self) -> &'static str {
        match self {
            Whole => "ISINT64",
            Real => "ISDOUBLE",
            Amount => "ISCURRENCY",
            Date => "ISDATETIME",
            Text => "ISTEXT",
            Truth => "ISLOGICAL",
        }
    }
}

/// What a function of a value of each of two types gives where the first, then the second, is taken.
///
/// - `IF`, `SWITCH`: <https://learn.microsoft.com/dax/if-function-dax>, numbers of two types become one, the others vary;
///   an amount and a whole number are an amount (Desktop 2.161.851.0).
/// - `IFERROR`: as `IF` (Desktop, `fn-iferror-cur-dbl` and `fn-iferror-divcur` of `tests/dax_coverage`).
/// - `SELECTEDVALUE`: <https://learn.microsoft.com/dax/selectedvalue-function-dax>, an `IF` of the column's value and the other.
/// - `MIN`, `MAX` of two: as `IF` for numbers (`fn-max-mixed`, `fn-min-cur-int`).
fn merged(a: Of, b: Of) -> (Of, Of) {
    match (a, b) {
        (Whole, Amount) | (Amount, Whole) => (Amount, Amount),
        (Real, Whole | Amount) | (Whole | Amount, Real) => (Real, Real),
        both => both,
    }
}

fn data() -> Session {
    let mut d = Few::new();
    for (qty, score, amount) in [(2, 2.5, 30_000), (5, 4.0, 25_000)] {
        d.row(
            "Sales",
            &[
                ("Qty", CellValue::Int(qty)),
                ("Weight", CellValue::Real(score)),
                ("Amount", CellValue::Decimal(amount)),
                ("Ship", CellValue::DateTime(45_000.0)),
                ("Tag", CellValue::Text("t".into())),
            ],
        );
    }
    session(&d.0)
}

const MEASURES: &str = "DEFINE MEASURE Sales[a whole] = MIN(Sales[Qty]) MEASURE Sales[a real] = MIN(Sales[Weight]) \
    MEASURE Sales[a amount] = MAX(Sales[Amount]) MEASURE Sales[a date] = MAX(Sales[Ship]) \
    MEASURE Sales[a text] = MAX(Sales[Tag]) MEASURE Sales[a truth] = MIN(Sales[Qty]) > 0 ";

/// The values `[x0]`, `[x1]`… of `xs`, in the row of the least quantity.
fn values(s: &mut Session, define: &str, xs: &[String]) -> Vec<Value> {
    let mut out = Vec::new();
    for part in xs.chunks(60) {
        let cols: Vec<String> = part
            .iter()
            .enumerate()
            .map(|(i, x)| format!("\"x{i}\", {x}"))
            .collect();
        let q = format!(
            "{define}EVALUATE SELECTCOLUMNS(FILTER(Sales, Sales[Qty] = 2), {})",
            cols.join(", ")
        );
        let (a, left) = by_blocks(s, &q);
        assert_eq!(left, None, "{q}");
        let a = a.unwrap_or_else(|e| panic!("{e}: {q}"));
        out.extend((0..part.len()).map(|i| a["results"][0]["rows"][0][format!("[x{i}]")].clone()));
    }
    out
}

/// Every pair of types in every function that chooses, each result taken, written as constants, columns and measures.
#[test]
fn a_value_has_the_type_of_its_expression_whichever_is_taken() {
    let mut s = data();
    type Rule = fn(Of, Of) -> (Of, Of);
    // (the function, what it makes of the results where the first is taken, where the second is, and its rule)
    let functions: [(&str, &str, &str, Rule); 9] = [
        (
            "IF",
            "IF(Sales[Qty] = 2, {A}, {B})",
            "IF(Sales[Qty] <> 2, {A}, {B})",
            merged,
        ),
        (
            "IF.EAGER",
            "IF.EAGER(Sales[Qty] = 2, {A}, {B})",
            "IF.EAGER(Sales[Qty] <> 2, {A}, {B})",
            merged,
        ),
        (
            "SWITCH",
            "SWITCH(Sales[Qty], 2, {A}, 9, BLANK(), {B})",
            "SWITCH(Sales[Qty], 7, {A}, 9, BLANK(), {B})",
            merged,
        ),
        (
            "SWITCH TRUE",
            "SWITCH(TRUE(), Sales[Qty] = 2, {A}, Sales[Qty] = 9, {B})",
            "SWITCH(TRUE(), Sales[Qty] = 9, {A}, Sales[Qty] = 2, {B})",
            merged,
        ),
        (
            "IFERROR",
            "IFERROR({A}, {B})",
            "IFERROR(IF(Sales[Qty] = 2, ERROR(\"e\"), {A}), {B})",
            merged,
        ),
        (
            "nested",
            "IF(Sales[Qty] = 2, IF(Sales[Qty] = 2, {A}), IF(Sales[Qty] = 9, {B}))",
            "IF(Sales[Qty] = 9, IF(Sales[Qty] = 9, {A}), IF(Sales[Qty] = 2, {B}))",
            merged,
        ),
        (
            "variables",
            "VAR a = {A} VAR b = {B} VAR c = IF(Sales[Qty] = 2, a, b) RETURN c",
            "VAR a = {A} VAR b = {B} VAR c = IF(Sales[Qty] = 9, a, b) RETURN c",
            merged,
        ),
        (
            "COALESCE",
            "COALESCE({A}, {B})",
            "COALESCE(IF(Sales[Qty] = 9, {A}), {B})",
            merged,
        ),
        (
            "MAXX",
            "MAXX(FILTER(Sales, Sales[Qty] = 2), IF(Sales[Qty] = 2, {A}, {B}))",
            "MINX(FILTER(Sales, Sales[Qty] = 2), IF(Sales[Qty] = 9, {A}, {B}))",
            merged,
        ),
    ];
    let (mut xs, mut wants) = (Vec::new(), Vec::new());
    for (name, first, second, rule) in functions {
        for a in ALL {
            for b in ALL {
                // (texts and dates are compared by these two, and truths are refused)
                if name == "MAXX" && [a, b].iter().any(|t| matches!(t, Text | Truth)) {
                    continue;
                }
                let (of_a, of_b) = rule(a, b);
                for (i, wa) in a.written().iter().enumerate() {
                    let wb = b.written()[i];
                    for (x, want) in [(first, of_a), (second, of_b)] {
                        let x = x.replace("{A}", wa).replace("{B}", wb);
                        // (whole or decimal: not told of a value that may be no number, or of the first of several)
                        let told = a == b || of_a == of_b;
                        if told || !matches!(want, Whole | Real) {
                            xs.push(format!("{}({x})", want.asked()));
                            wants.push((name, a, b, json!(true)));
                        }
                        if matches!(want, Whole | Real | Amount) {
                            xs.push(format!("ISCURRENCY(({x}) / 7)"));
                            wants.push((name, a, b, json!(want == Amount)));
                        }
                    }
                }
            }
        }
    }
    let got = values(&mut s, MEASURES, &xs);
    let mut wrong = Vec::new();
    for ((x, got), (name, a, b, want)) in xs.iter().zip(&got).zip(&wants) {
        if got != want {
            wrong.push(format!("{name} of {a:?} and {b:?}: {x} is {got}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {} wrong\n{}",
        wrong.len(),
        xs.len(),
        wrong.join("\n")
    );
}

/// The figures of one row: an amount divided is rounded to the ten-thousandth, a decimal number is not.
#[test]
fn a_figure_is_rounded_by_the_type_of_its_expression() {
    let mut s = data();
    let (amount, decimal) = (|x: f64| (x * 10_000.0).round() / 10_000.0, |x: f64| x);
    let xs: Vec<(&str, f64)> = vec![
        (
            "COALESCE(CALCULATE([a amount], Sales[Qty] = 99), 2) / 7",
            amount(2.0 / 7.0),
        ),
        ("IF(ISBLANK(Sales[Tag]), Sales[Amount], 2) / 7", amount(2.0 / 7.0)),
        ("IF([a whole] = 2, 1, [a amount]) / 7", amount(1.0 / 7.0)),
        ("IF([a whole] = 2, [a amount], 1.5) / 7", decimal(3.0 / 7.0)),
        ("IFERROR(Sales[Amount] / 0, 2) / 7", amount(2.0 / 7.0)),
        // the quotient is an amount, and so is what stands in for it
        ("DIVIDE(Sales[Amount], 0, 2) / 7", amount(2.0 / 7.0)),
        ("DIVIDE(Sales[Qty], 0, 2) / 7", decimal(2.0 / 7.0)),
        ("SELECTEDVALUE(Sales[Amount], 2) / 7", amount(2.0 / 7.0)),
        ("SELECTEDVALUE(Sales[Qty], [a amount]) / 7", amount(3.0 / 7.0)),
        (
            "CALCULATE(SELECTEDVALUE(Sales[Qty], [a amount])) / 7",
            amount(2.0 / 7.0),
        ),
        (
            "CALCULATE(SELECTEDVALUE(Sales[Amount], 1.5)) / 7",
            decimal(3.0 / 7.0),
        ),
        ("MAX(Sales[Qty], CURRENCY(1)) / 7", amount(2.0 / 7.0)),
        ("MIN(Sales[Amount], 9.5) / 7", decimal(3.0 / 7.0)),
        (
            "MINX(Sales, IF(Sales[Qty] = 2, 1, Sales[Amount])) / 7",
            amount(1.0 / 7.0),
        ),
        (
            "MAXX(Sales, IF(Sales[Qty] = 2, 5, Sales[Amount])) / 7",
            amount(5.0 / 7.0),
        ),
        // a chain of cases, one in another further than a type is looked for
        (
            "IF(1 > 2, 1, IF(1 > 2, 1, IF(1 > 2, 1, IF(1 > 2, 1, IF(1 > 2, 1, IF(1 > 2, 1, IF(1 > 2, 1, \
             IF(1 > 2, 1, IF(1 > 2, 1, IF([a whole] = 2, 2, [a amount])))))))))) / 7",
            amount(2.0 / 7.0),
        ),
        // the name of a variable is that of the nearest
        (
            "VAR a = 1.5 VAR b = (VAR a = [a amount] RETURN IF([a whole] = 2, 2, a)) RETURN b / 7",
            amount(2.0 / 7.0),
        ),
        // (Power BI Desktop 2.161.851.0, 2027-01-01: `COALESCE` as `IF`, a `DIVIDE` of the type of its quotient)
        ("COALESCE(Sales[Qty], [a amount]) / 7", amount(2.0 / 7.0)),
        ("COALESCE([a amount], Sales[Weight]) / 7", decimal(3.0 / 7.0)),
        ("DIVIDE(Sales[Amount], 0, 2.5) / 7", amount(2.5 / 7.0)),
        ("DIVIDE(Sales[Amount], 0, 1 / 3)", amount(1.0 / 3.0)),
        ("DIVIDE(Sales[Qty], 0, [a amount]) / 7", decimal(3.0 / 7.0)),
        (
            "SUMX(Sales, COALESCE(IF(Sales[Qty] = 9, 1), Sales[Amount], 1.5) / 7)",
            decimal(3.0 / 7.0 + 2.5 / 7.0),
        ),
        (
            "SUMX(FILTER(Sales, Sales[Qty] = 2), DIVIDE(Sales[Amount], 0, Sales[Weight] / 7))",
            amount(2.5 / 7.0),
        ),
    ];
    let asked: Vec<String> = xs.iter().map(|(x, _)| (*x).to_string()).collect();
    let got = values(&mut s, MEASURES, &asked);
    let wrong: Vec<String> = xs
        .iter()
        .zip(&got)
        .filter(|((_, want), got)| got.as_f64() != Some(*want))
        .map(|((x, want), got)| format!("{x}: {got}, not {want}"))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // a whole number past what a double holds is the nearest one beside a decimal number
    let x = "IF([a whole] = 2, 9007199254740993, 1.5) - 9007199254740992";
    assert_eq!(values(&mut s, MEASURES, &[x.to_string()])[0].as_f64(), Some(0.0));
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// Two rows of a source of their own: what changes a model reads them again.
fn imported() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Types"}));
    let m = "#table(type table [Qty = Int64.Type, Amount = Currency.Type], {{2, 3}, {5, 2.5}, {6, null}})";
    run(&mut s, "table.import", json!({"name": "U", "m": m}));
    s
}

/// A column of the question that is an amount in some rows and a whole number in others is an amount in all of them, by the plan
/// and by the judge that the tests compare it with (G1389).
#[test]
fn a_column_of_amounts_and_whole_numbers_is_of_amounts_by_every_way() {
    let mut s = imported();
    for made in ["SELECTCOLUMNS", "ADDCOLUMNS"] {
        let q = format!(
            "DEFINE VAR p = {made}(U, \"k\", 1, \"v\", IF(U[Qty] > 2, U[Qty], U[Amount])) EVALUATE GROUPBY(p, [k], \
             \"a\", AVERAGEX(CURRENTGROUP(), [v] * [k]), \"b\", MAXX(CURRENTGROUP(), [v] / 7))"
        );
        // (3, 5 and 6)
        for (way, got) in [
            ("the plan", by_blocks(&mut s, &q).0),
            ("the judge", reference(&mut s, &q)),
        ] {
            let row = got.unwrap()["results"][0]["rows"][0].clone();
            assert_eq!(
                (&row["[a]"], &row["[b]"]),
                (&json!(4.6667), &json!(0.8571)),
                "{way}: {made}"
            );
        }
    }
}

/// A measure under a calculation item that changes the type of those it reads, or puts a number in the place of a blank.
#[test]
fn a_calculation_item_gives_one_type_too() {
    let mut s = imported();
    for (name, dax) in [
        ("Money", "SUM(U[Amount])"),
        ("Count", "SUM(U[Qty])"),
        ("Either", "IF([Count] > 5, 2, [Money])"),
    ] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "U", "name": name, "expression": dax}),
        );
    }
    run(&mut s, "calculation_group.add", json!({"name": "How"}));
    for (name, dax) in [
        ("asis", "SELECTEDMEASURE()"),
        ("filled", "COALESCE(CALCULATE(SELECTEDMEASURE(), U[Qty] = 99), 2)"),
        ("real", "SELECTEDMEASURE() * 1.0 + 0.5"),
    ] {
        let p = json!({"group": "How", "name": name, "expression": dax});
        run(&mut s, "calculation_item.add", p);
    }
    for (dax, want) in [
        ("[Either] / 7", 0.2857),
        ("CALCULATE([Either], How[Name] = \"asis\") / 7", 0.2857),
        ("CALCULATE([Money], How[Name] = \"filled\") / 7", 0.2857),
        ("CALCULATE([Count], How[Name] = \"filled\") / 7", 2.0 / 7.0),
        // each member under its own item
        (
            "SUMX(FILTER(VALUES(How[Name]), How[Name] = \"filled\"), IF([Money] > 9, [Money], 1) / 7)",
            0.1429,
        ),
        (
            "SUMX(FILTER(VALUES(How[Name]), How[Name] = \"real\"), IF([Money] > 9, [Money], 1) / 7)",
            1.0 / 7.0,
        ),
    ] {
        let q = format!("EVALUATE ROW(\"x\", {dax})");
        let (a, left) = by_blocks(&mut s, &q);
        assert_eq!(left, None, "{q}");
        let got = a.unwrap()["results"][0]["rows"][0]["[x]"].as_f64();
        assert_eq!(got, Some(want), "{dax}");
    }
}

/// An amount less a share, an item that another one selects, is a decimal number with all its digits: the type is told under the item
/// that `CALCULATE` chooses (G1063). In a query as in a visual, and through a measure that chooses the item itself.
#[test]
fn an_item_that_selects_another_has_the_type_of_what_it_selects() {
    let mut s = imported();
    run(&mut s, "calculation_group.add", json!({"name": "How"}));
    for (name, dax) in [
        (
            "part",
            "DIVIDE(SELECTEDMEASURE(), CALCULATE(SELECTEDMEASURE(), ALL(U)))",
        ),
        (
            "less",
            "SELECTEDMEASURE() - CALCULATE(SELECTEDMEASURE(), How[Name] = \"part\")",
        ),
    ] {
        let p = json!({"group": "How", "name": name, "expression": dax});
        run(&mut s, "calculation_item.add", p);
    }
    for (name, dax) in [
        ("Money", "SUM(U[Amount])"),
        ("Part", "CALCULATE([Money], How[Name] IN {\"part\"})"),
    ] {
        let p = json!({"table": "U", "name": name, "expression": dax});
        run(&mut s, "measure.add", p);
    }
    let mut ask = |dax: &str| {
        let q = format!("EVALUATE ROW(\"x\", {dax})");
        let (a, left) = by_blocks(&mut s, &q);
        assert_eq!(left, None, "{q}");
        a.unwrap()["results"][0]["rows"][0]["[x]"].as_f64().unwrap()
    };
    let money = ask("[Money]");
    let less = (money - 1.0) / 7.0;
    assert!(
        (less * 10_000.0).fract().abs() > 0.01,
        "{less} has no fifth digit"
    );
    for (dax, want) in [
        ("CALCULATE([Money], How[Name] = \"less\") / 7", less),
        ("([Money] - [Part]) / 7", less),
        (
            "CALCULATE([Money], TREATAS({\"part\"}, How[Name])) / 7",
            1.0 / 7.0,
        ),
        // (the item taken away: an amount again)
        (
            "CALCULATE(CALCULATE([Money], ALL(How)) / 7, How[Name] = \"part\")",
            (money / 7.0 * 10_000.0).round() / 10_000.0,
        ),
    ] {
        let got = ask(dax);
        assert!((got - want).abs() < 1e-9, "{dax}: {got}, not {want}");
    }
}

/// What a visual, its total and a query show of a measure has the same decimals whichever result each row takes.
#[test]
fn a_visual_and_a_query_show_one_type() {
    let mut s = imported();
    run(&mut s, "report.new", json!({}));
    let rate = "IF(SELECTEDVALUE(U[Qty]) = 5, 2, SUM(U[Amount])) / 7";
    let p = json!({"table": "U", "name": "Sevenths", "expression": rate});
    run(&mut s, "measure.add", p);
    let fields = json!([{"role": "Values", "field": "U[Qty]"}, {"role": "Values", "field": "U[Sevenths]"}]);
    let place = |kind: &str, fields: Value| json!({"page": "Page 1", "visual_type": kind, "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields});
    let table = run(&mut s, "visual.add", place("tableEx", fields))["visual"].clone();
    let card = json!([{"role": "Values", "field": "U[Sevenths]"}]);
    let card = run(&mut s, "visual.add", place("card", card))["visual"].clone();
    let d = run(
        &mut s,
        "visual.rows",
        json!({"page": "Page 1", "visual": table, "limit": 100}),
    )["data"]
        .clone();
    assert_eq!(d["rows"], json!([[2, 0.4286], [5, 0.2857]]));
    assert_eq!(d["totals"], json!([null, 0.7857]));
    let d = run(
        &mut s,
        "visual.rows",
        json!({"page": "Page 1", "visual": card, "limit": 100}),
    );
    assert_eq!(d["data"]["rows"], json!([[0.7857]]));
    let d = run(
        &mut s,
        "visual.export_data",
        json!({"page": "Page 1", "visual": table}),
    );
    let csv = bicraft_env::encode::unbase64(d["data"].as_str().unwrap()).unwrap();
    let csv = String::from_utf8(csv).unwrap();
    assert!(csv.ends_with("2,0.4286\r\n5,0.2857\r\n"), "{csv}");
    let rows = |s: &mut Session, q: &str| run(s, "dax.evaluate", json!({"query": q}))["results"][0].clone();
    let q = "EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(U[Qty], \"all\"), \"r\", [Sevenths] + 0)";
    let d = rows(&mut s, q);
    let shown: Vec<_> = d["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["[r]"].as_f64())
        .collect();
    assert_eq!(shown, [Some(0.4286), Some(0.2857), Some(0.0), Some(0.7857)]);
    assert_eq!(d["columns"][2]["type"], "decimal");
    // a column of the query, and one of the model
    let p = json!({"table": "U", "name": "Kept", "expression": "IF(U[Qty] = 5, 2, U[Amount])"});
    run(&mut s, "column.add", p);
    let q = "DEFINE COLUMN U[own] = IF(U[Qty] = 5, 2, U[Amount]) \
             EVALUATE SELECTCOLUMNS(U, \"r\", U[own] / 7, \"k\", U[Kept] / 7)";
    for row in rows(&mut s, q)["rows"].as_array().unwrap() {
        assert_eq!(row["[r]"], row["[k]"]);
        assert!(
            [json!(0.4286), json!(0.2857), Value::Null].contains(&row["[r]"]),
            "{row}"
        );
    }
}

/// A number as it is by its type: an amount in ten-thousandths. The model's own reading of the rules, which shares nothing with
/// the engine's.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Is {
    Whole(i64),
    Real(f64),
    Amount(i64),
}

impl Is {
    fn of(self) -> Of {
        match self {
            Is::Whole(_) => Whole,
            Is::Real(_) => Real,
            Is::Amount(_) => Amount,
        }
    }

    fn number(self) -> f64 {
        match self {
            Is::Whole(n) => n as f64,
            Is::Real(x) => x,
            Is::Amount(u) => u as f64 / 10_000.0,
        }
    }

    fn given_as(self, to: Of) -> Is {
        match (self, to) {
            (Is::Whole(n), Amount) => Is::Amount(n * 10_000),
            (x, Real) => Is::Real(x.number()),
            (x, _) => x,
        }
    }

    /// Divided by a whole number: an amount is rounded, half away from zero.
    fn over(self, d: i64) -> Is {
        match self {
            Is::Amount(u) => Is::Amount(((2 * u.abs() + d) / (2 * d)) * u.signum()),
            x => Is::Real(x.number() / d as f64),
        }
    }
}

/// An expression, its type and its value in the row of the least quantity; `None`: blank.
struct Made {
    dax: String,
    of: Of,
    is: Option<Is>,
}

fn drawn(r: &mut Rng, depth: u32) -> Made {
    if depth == 0 || r.chance(20) {
        let leaves: [(&str, Is); 9] = [
            ("4", Is::Whole(4)),
            ("Sales[Qty]", Is::Whole(2)),
            ("[a whole]", Is::Whole(2)),
            ("1.25", Is::Real(1.25)),
            ("Sales[Weight]", Is::Real(2.5)),
            ("[a real]", Is::Real(2.5)),
            ("CURRENCY(1.1)", Is::Amount(11_000)),
            ("Sales[Amount]", Is::Amount(30_000)),
            ("[a amount]", Is::Amount(30_000)),
        ];
        let (dax, is) = *r.pick(&leaves);
        let is_of = is.of();
        // (a blank has the type of its expression)
        return match r.chance(20) {
            true => Made {
                dax: format!("CALCULATE(MAX({}), Sales[Qty] = 99)", column(is_of)),
                of: is_of,
                is: None,
            },
            false => Made {
                dax: dax.into(),
                of: is_of,
                is: Some(is),
            },
        };
    }
    let (a, b) = (drawn(r, depth - 1), drawn(r, depth - 1));
    let to = merged(a.of, b.of).0;
    let first = r.chance(50);
    let test = if first { "Sales[Qty] = 2" } else { "Sales[Qty] = 9" };
    let taken = |x: Option<Is>| x.map(|x| x.given_as(to));
    let either = taken(if first { a.is } else { b.is });
    let (x, y) = (&a.dax, &b.dax);
    let made = |dax: String, of: Of, is: Option<Is>| Made { dax, of, is };
    match r.below(9) {
        0 => made(format!("IF({test}, {x}, {y})"), to, either),
        1 => made(format!("SWITCH(TRUE(), {test}, {x}, {y})"), to, either),
        2 => {
            let k = if first { 2 } else { 7 };
            made(
                format!("SWITCH(Sales[Qty], {k}, {x}, 8, BLANK(), {y})"),
                to,
                either,
            )
        }
        3 => made(format!("IFERROR(IF({test}, {x}, ERROR(\"e\")), {y})"), to, either),
        4 => made(
            format!("(VAR a = {x} VAR b = {y} RETURN IF({test}, a, b))"),
            to,
            either,
        ),
        5 => made(
            format!(
                "MAXX(FILTER(ALL(Sales[Qty]), Sales[Qty] = 2), CALCULATE(IF([a whole] = {}, {}, {})))",
                if first { 2 } else { 9 },
                measured(&a),
                measured(&b)
            ),
            to,
            taken(if first { measured_is(&a) } else { measured_is(&b) }),
        ),
        // (told where the first is an amount and the others no decimal number, or all are of one type)
        6 if a.of == b.of || (a.of, b.of) == (Amount, Whole) => {
            made(format!("COALESCE({x}, {y})"), a.of, taken(a.is.or(b.is)))
        }
        7 if (a.of, b.of) == (Amount, Whole) || (a.of, b.of) == (Amount, Amount) => {
            made(format!("DIVIDE({x}, 0, {y})"), Amount, taken(b.is))
        }
        // an amount divided by a whole number is one, a whole number divided is a decimal number
        _ => {
            let of = if a.of == Amount { Amount } else { Real };
            made(format!("({x}) / 3"), of, a.is.map(|a| a.over(3)))
        }
    }
}

fn column(of: Of) -> &'static str {
    match of {
        Whole => "Sales[Qty]",
        Real => "Sales[Weight]",
        _ => "Sales[Amount]",
    }
}

/// A measure of the type of `m`, for a place where no row is around.
fn measured(m: &Made) -> &'static str {
    match m.of {
        Whole => "[a whole]",
        Real => "[a real]",
        _ => "[a amount]",
    }
}

fn measured_is(m: &Made) -> Option<Is> {
    Some(match m.of {
        Whole => Is::Whole(2),
        Real => Is::Real(2.5),
        _ => Is::Amount(30_000),
    })
}

/// Functions that choose, one in another at random, against a reading of the rules of its own: the figure once divided, and
/// whether it is an amount. `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.
#[test]
fn random_choices_have_the_type_of_the_rules() {
    let (cases, seed) = (var("BICRAFT_FUZZ_CASES", 600), var("BICRAFT_FUZZ_SEED", 0x656));
    let mut r = Rng(seed);
    let mut s = data();
    let all: Vec<Made> = (0..cases).map(|_| drawn(&mut r, 4)).collect();
    let xs: Vec<String> = all
        .iter()
        .flat_map(|m| [format!("({}) / 7", m.dax), format!("ISCURRENCY({})", m.dax)])
        .collect();
    let got = values(&mut s, MEASURES, &xs);
    let mut wrong = Vec::new();
    for (m, got) in all.iter().zip(got.chunks(2)) {
        let want = m.is.map(|x| x.over(7).number());
        if got[0].as_f64() != want || (m.is.is_some() && got[1] != json!(m.of == Amount)) {
            wrong.push(format!(
                "{}\n    {} and {}, not {want:?} of {:?}",
                m.dax, got[0], got[1], m.of
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "seed {seed}: {} wrong\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// An iterator over the rows of a table, which the store may add up as it is written: groups of amounts alone, of whole numbers
/// alone and of both have the type of the expression.
#[test]
fn groups_whose_rows_all_take_one_result_have_the_type_of_the_expression() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Groups"}));
    let row = |i: i64| format!("{{{}, {}.0001, {}.5, {}}}", i % 3, i % 7, i % 5, i % 4);
    let rows: Vec<String> = (0..300).map(row).collect();
    let m = format!(
        "#table(type table [G = Int64.Type, C = Currency.Type, R = Number.Type, N = Int64.Type], {{{}}})",
        rows.join(", ")
    );
    run(&mut s, "table.import", json!({"name": "T", "m": m}));
    let of = |g: i64| (0..300i64).filter(move |i| i % 3 == g);
    let (amount, real, whole) = (
        |i: i64| (i % 7) * 10_000 + 1,
        |i: i64| (i % 5) as f64 + 0.5,
        |i: i64| i % 4,
    );
    let rounded = |units: i64, d: i64| Is::Amount(units).over(d).number();
    let real_mean = |g: i64| match g {
        1 => of(g).map(|i| amount(i) as f64 / 10_000.0).sum::<f64>() / 100.0,
        _ => of(g).map(real).sum::<f64>() / 100.0,
    };
    let near = |a: Option<f64>, b: f64| a.is_some_and(|a| (a - b).abs() < 1e-12 * b.abs().max(1.0));
    for g in 0..3 {
        let units: i64 = of(g)
            .map(|i| if g == 1 { amount(i) } else { whole(i) * 10_000 })
            .sum();
        let sum_real: f64 = of(g)
            .map(|i| {
                if g == 1 {
                    amount(i) as f64 / 10_000.0
                } else {
                    real(i)
                }
            })
            .sum();
        for (x, want) in [
            ("AVERAGEX(T, IF(T[G] = 1, T[C], T[R]))", real_mean(g)),
            ("SUMX(T, IF(T[G] = 1, T[C], T[R])) / 7", sum_real / 7.0),
            ("AVERAGEX(T, IF(T[G] = 1, T[C], T[N]))", rounded(units, 100)),
            ("SUMX(T, IF(T[G] = 1, T[C], T[N])) / 7", rounded(units, 7)),
            // one result divided in each row
            (
                "SUMX(T, IF(T[G] = 1, T[C], T[N]) / 7)",
                of(g)
                    .map(|i| if g == 1 { amount(i) } else { whole(i) * 10_000 })
                    .map(|u| (rounded(u, 7) * 10_000.0).round())
                    .sum::<f64>()
                    / 10_000.0,
            ),
            (
                "MAXX(T, IF(T[G] = 1, T[C], T[N])) / 7",
                rounded(if g == 1 { 60_001 } else { 30_000 }, 7),
            ),
            (
                "MAXX(T, IF(T[G] = 1, T[C], T[R])) / 7",
                if g == 1 { 6.0001 / 7.0 } else { 4.5 / 7.0 },
            ),
            // a condition on the rows
            (
                "COUNTROWS(FILTER(T, IF(T[G] = 1, T[C], T[N]) / 7 = 0.1429)) + 0",
                of(g)
                    .filter(|i| rounded(if g == 1 { amount(*i) } else { whole(*i) * 10_000 }, 7) == 0.1429)
                    .count() as f64,
            ),
            // the same as filters of a measure, and one of a column alone
            (
                "CALCULATE(COUNTROWS(T), FILTER(T, IF(T[G] = 1, T[C], T[N]) / 7 = 0.1429)) + 0",
                of(g)
                    .filter(|i| rounded(if g == 1 { amount(*i) } else { whole(*i) * 10_000 }, 7) == 0.1429)
                    .count() as f64,
            ),
            (
                "CALCULATE(COUNTROWS(T), IF(T[N] = 1, T[N], CURRENCY(2)) / 7 = 0.1429) + 0",
                of(g).filter(|i| whole(*i) == 1).count() as f64,
            ),
        ] {
            let q = format!("EVALUATE FILTER(SUMMARIZECOLUMNS(T[G], \"x\", {x}), T[G] = {g})");
            let (a, left) = by_blocks(&mut s, &q);
            assert_eq!(left, None, "{q}");
            let got = a.unwrap()["results"][0]["rows"][0]["[x]"].as_f64();
            assert!(near(got, want), "group {g}, {x}: {got:?}, not {want}");
        }
    }
}

/// An expression of a row that chooses, drawn from the columns of `T`.
fn row_choice(r: &mut Rng, depth: u32) -> String {
    if depth == 0 || r.chance(25) {
        let leaves = [
            "T[C]",
            "T[R]",
            "T[N]",
            "T[C]",
            "2",
            "0",
            "1.5",
            "CURRENCY(1.1)",
            "T[B]",
        ];
        return (*r.pick::<&str>(&leaves)).to_string();
    }
    let (a, b) = (row_choice(r, depth - 1), row_choice(r, depth - 1));
    let test = *r.pick::<&str>(&["T[N] > 1", "T[G] = 1", "T[C] < 3 && T[N] <> 2", "T[R] >= T[N]"]);
    match r.below(8) {
        0..=2 => format!("IF({test}, {a}, {b})"),
        3 => format!("SWITCH(T[N], 1, {a}, 2, {b}, {a})"),
        4 => format!("SWITCH(TRUE(), {test}, {a}, T[N] = 3, {b})"),
        5 => format!("COALESCE({a}, {b})"),
        6 => format!("DIVIDE({a}, T[N], {b})"),
        _ => format!("({a}) * {}", r.pick::<&str>(&["1.1", "2", "T[N]"])),
    }
}

/// The store, which adds up the choices of a table's rows on arrays of one type, gives what the plan gives without it: by group,
/// under filters that are lists of values (a running total), and once more where it kept what it gave.
#[test]
fn the_store_gives_the_types_of_the_plan() {
    let (cases, seed) = (var("BICRAFT_FUZZ_CASES", 240), var("BICRAFT_FUZZ_SEED", 0x1057));
    let mut r = Rng(seed);
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Groups"}));
    let row = |i: i64| {
        let b = if i % 11 == 0 {
            "null".to_string()
        } else {
            format!("{}.25", i % 6)
        };
        format!("{{{}, {}.0001, {}.5, {}, {b}}}", i % 3, i % 97, i % 89, i % 4)
    };
    let rows: Vec<String> = (0..3_000).map(row).collect();
    let m = format!(
        "#table(type table [G = Int64.Type, C = Currency.Type, R = Number.Type, N = Int64.Type, B = Currency.Type], {{{}}})",
        rows.join(", ")
    );
    run(&mut s, "table.import", json!({"name": "T", "m": m}));
    let before = expression_hits();
    let mut wrong = Vec::new();
    for _ in 0..cases {
        let body = row_choice(&mut r, 3);
        let f = *r.pick::<&str>(&["SUMX", "SUMX", "AVERAGEX", "AVERAGEX", "MINX", "MAXX"]);
        let (by, of) = match r.chance(40) {
            true => (
                "T[N]",
                format!("CALCULATE({f}(T, {body}), FILTER(ALL(T[N]), T[N] <= MAX(T[N])))"),
            ),
            false => ("T[G]", format!("{f}(T, {body})")),
        };
        let q = format!("EVALUATE SUMMARIZECOLUMNS({by}, \"x\", {of}, \"y\", {of} / 7)");
        run(&mut s, "dax.clear_cache", json!({}));
        let (by_store, left) = by_blocks(&mut s, &q);
        let (again, _) = by_blocks(&mut s, &q);
        if again != by_store {
            wrong.push(format!("{q}\n  asked again: {again:?}\n  not {by_store:?}"));
        }
        run(&mut s, "dax.clear_cache", json!({}));
        set_iterx_off(true);
        let (alone, also) = by_blocks(&mut s, &q);
        set_iterx_off(false);
        if (left, also) != (None, None) || !agree(&alone, &by_store, false, EXACT) {
            wrong.push(format!("{q}\n  {:?}", apart(&alone, &by_store, EXACT)));
        }
    }
    assert!(
        wrong.is_empty(),
        "seed {seed}: {} wrong\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    let hits = expression_hits() - before;
    assert!(cases < 100 || hits as u64 * 2 > cases, "{hits} by the store");
}
