//! Amounts past what a Currency holds (G820): drawn questions just below the largest amount, at it, above it and far
//! above, of both signs, and back below it, against sums and products written apart in 128 bits. The general
//! evaluator, the storage engine, the plan by blocks, a visual and the row-by-row evaluator give the exact amount, on
//! one thread and on four, and name the values past the largest one.
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::batch::by_plan;
use super::errors_tests::{inject, run, session, shown, var, visuals};
use super::storage_fuzz::Rng;
use super::storage_tests::evaluate;
use crate::Session;

const COLUMNS: &[(&str, &str)] = &[
    ("G", "int64"),
    ("W", "int64"),
    ("C", "decimal"),
    ("B", "decimal"),
    ("Q", "decimal"),
    ("R", "double"),
];

/// A row: its group, a whole number, amounts in units (`q` one a double holds, times a quarter too), and quarters.
#[derive(Debug, Clone, Copy)]
struct Row {
    g: i64,
    w: i64,
    c: i64,
    b: i64,
    q: i64,
    quarters: i64,
}

/// `a / b`, half away from zero.
fn divided(a: i128, b: i128) -> i128 {
    let (q, r) = (a / b, a % b);
    q + if 2 * r.abs() >= b.abs() {
        a.signum() * b.signum()
    } else {
        0
    }
}

fn data(r: &mut Rng) -> Vec<Row> {
    // (many rows go where a few do not: by blocks, on several threads)
    let n = if r.chance(20) {
        600 + r.below(900)
    } else {
        1 + r.below(24)
    };
    let share = *r.pick(&[1, 2, 3, 24, n as i64, 5_000]);
    let signs = *r.pick(&[0, 0, 50, 100]);
    let groups = 1 + r.below(4);
    let near = |r: &mut Rng| {
        let x = i64::MAX / share.max(1) - r.below(3) as i64;
        if r.chance(signs) { -x } else { x }
    };
    (0..n)
        .map(|_| Row {
            g: r.below(groups) as i64,
            w: *r.pick(&[1, 1, 2, 3, 500, -1, 0]),
            c: near(r),
            b: if r.chance(50) {
                near(r)
            } else {
                r.below(30_000) as i64
            },
            q: (1 + r.below(1 << 20) as i64) << 42,
            quarters: r.below(9) as i64 - 2,
        })
        .collect()
}

/// The exact units of a measure in the group `g`, from all the rows.
type Exact = Box<dyn Fn(&[Row], i64) -> i128>;

fn over(f: impl Fn(&Row) -> i128 + 'static, fold: impl Fn(Vec<i128>) -> i128 + 'static) -> Exact {
    Box::new(move |rows, g| fold(rows.iter().filter(|r| r.g == g).map(&f).collect()))
}

fn sum(v: Vec<i128>) -> i128 {
    v.into_iter().sum()
}

fn mean(v: Vec<i128>) -> i128 {
    let n = v.len() as i128;
    divided(sum(v), n)
}

fn median(mut v: Vec<i128>) -> i128 {
    v.sort_unstable();
    divided(v[(v.len() - 1) / 2] + v[v.len() / 2], 2)
}

fn leaf(r: &mut Rng) -> (String, Exact) {
    let of = |r: &Row| (i128::from(r.w), i128::from(r.c), i128::from(r.b));
    let (dax, exact): (&str, Exact) = match r.below(15) {
        0 | 1 => ("SUM(T[C])", over(move |r| of(r).1, sum)),
        2 => ("SUMX(T, T[C] + T[B])", over(move |r| of(r).1 + of(r).2, sum)),
        3 => ("SUMX(T, T[C] - T[B])", over(move |r| of(r).1 - of(r).2, sum)),
        4 => ("SUMX(T, T[W] * T[C])", over(move |r| of(r).0 * of(r).1, sum)),
        5 => (
            "SUMX(T, T[C] * 2 + T[B] * T[W])",
            over(move |r| of(r).1 * 2 + of(r).2 * of(r).0, sum),
        ),
        6 => (
            "SUMX(T, T[Q] * T[R])",
            over(|r| i128::from(r.q) * i128::from(r.quarters) / 4, sum),
        ),
        7 => ("AVERAGEX(T, T[W] * T[C])", over(move |r| of(r).0 * of(r).1, mean)),
        8 => ("AVERAGE(T[C])", over(move |r| of(r).1, mean)),
        9 => (
            "MAXX(T, T[W] * T[C])",
            over(move |r| of(r).0 * of(r).1, |v| v.into_iter().max().unwrap_or(0)),
        ),
        10 => (
            "MINX(T, T[C] + T[B])",
            over(move |r| of(r).1 + of(r).2, |v| v.into_iter().min().unwrap_or(0)),
        ),
        11 => ("MEDIAN(T[C])", over(move |r| of(r).1, median)),
        12 => (
            "CALCULATE(SUM(T[C]), FILTER(ALL(T[G]), T[G] <= MAX(T[G])))",
            Box::new(move |rows, g| rows.iter().filter(|r| r.g <= g).map(|r| of(r).1).sum()),
        ),
        13 => (
            "CALCULATE(SUM(T[B]), ALL(T))",
            Box::new(move |rows, _| rows.iter().map(|r| of(r).2).sum()),
        ),
        _ => (
            "SUMX(VALUES(T[G]), CALCULATE(SUM(T[C])) + CALCULATE(SUM(T[B])))",
            over(move |r| of(r).1 + of(r).2, sum),
        ),
    };
    (dax.to_string(), exact)
}

fn one(f: impl Fn(i128) -> i128 + 'static, a: Exact) -> Exact {
    Box::new(move |rows, g| f(a(rows, g)))
}

fn measure(r: &mut Rng, depth: u32) -> (String, Exact) {
    if depth == 0 || r.chance(20) {
        return leaf(r);
    }
    let (a, x) = measure(r, depth - 1);
    let two =
        |r: &mut Rng, op: &str, f: fn(i128, i128) -> i128, (a, x): (String, Exact)| -> (String, Exact) {
            let (b, y) = measure(r, depth - 1);
            let dax = match op {
                "MIN" | "MAX" => format!("{op}({a}, {b})"),
                op => format!("({a} {op} {b})"),
            };
            (dax, Box::new(move |rows, g| f(x(rows, g), y(rows, g))))
        };
    match r.below(17) {
        0 | 1 => two(r, "+", |a, b| a + b, (a, x)),
        2..=4 => two(r, "-", |a, b| a - b, (a, x)),
        5 => two(r, "MAX", i128::max, (a, x)),
        6 => two(r, "MIN", i128::min, (a, x)),
        7 => (format!("({a} * 3)"), one(|a| a * 3, x)),
        8 => (format!("(-2 * {a})"), one(|a| a * -2, x)),
        9 => (format!("({a} / 3)"), one(|a| divided(a, 3), x)),
        10 => (format!("DIVIDE({a}, -7)"), one(|a| divided(a, -7), x)),
        11 => (format!("(- {a})"), one(|a| -a, x)),
        12 => (format!("ABS({a})"), one(i128::abs, x)),
        13 => (format!("INT({a})"), one(|a| a - a.rem_euclid(10_000), x)),
        14 => (
            format!("ROUND({a}, -3)"),
            one(|a| divided(a, 10_000_000) * 10_000_000, x),
        ),
        15 => (format!("IFERROR({a}, 0)"), x),
        _ => (format!("({a} + 5)"), one(|a| a + 50_000, x)),
    }
}

/// What is left of `n` once its millions are taken away, as [`low_of`] asks: few enough digits for a double.
fn low(n: i128) -> i128 {
    let millions = divided(n, 1_000_000);
    n - (millions - millions.rem_euclid(10_000)) * 1_000_000
}

fn low_of(m: usize) -> String {
    format!("[M{m}] - INT([M{m}] / 1000000) * 1000000")
}

/// What is written of an amount: past a Currency, one that is a whole number is written as such (G1389).
fn number(units: i128) -> f64 {
    match is_past(units) && units % 10_000 == 0 {
        true => (units / 10_000) as f64,
        false => units as f64 / 10_000.0,
    }
}

fn is_past(units: i128) -> bool {
    i64::try_from(units).is_err()
}

type Told = Vec<(i64, f64, f64)>;

fn told(out: Result<Value, String>) -> Result<(Told, bool), String> {
    let out = out?;
    let result = &out["results"][0];
    let rows = result["rows"].as_array().cloned().unwrap_or_default();
    let f = |r: &Value, k: &str| r[k].as_f64().unwrap_or(f64::NAN);
    let rows = rows
        .iter()
        .map(|r| (r["T[G]"].as_i64().unwrap_or(-1), f(r, "[v]"), f(r, "[low]")));
    let warned = out["warnings"].as_array().is_some_and(|w| !w.is_empty());
    assert_eq!(warned, result["past_currency"] == json!(["[v]"]), "{out}");
    Ok((rows.collect(), warned))
}

fn fill(s: &Session, rows: &[Row]) {
    let col = |f: &dyn Fn(&Row) -> CellValue| rows.iter().map(f).collect::<Vec<_>>();
    inject(
        s,
        vec![
            ("G", col(&|r| CellValue::Int(r.g))),
            ("W", col(&|r| CellValue::Int(r.w))),
            ("C", col(&|r| CellValue::Decimal(r.c))),
            ("B", col(&|r| CellValue::Decimal(r.b))),
            ("Q", col(&|r| CellValue::Decimal(r.q))),
            ("R", col(&|r| CellValue::Real(r.quarters as f64 / 4.0))),
        ],
    );
}

#[test]
fn every_way_gives_the_exact_amount_past_a_currency() {
    const PER_MODEL: u64 = 6;
    let cases = var("BICRAFT_FUZZ_CASES", 360);
    let start = var("BICRAFT_FUZZ_SEED", 0x0820);
    let (mut failures, mut past, mut within, mut planned, mut left) = (Vec::new(), 0, 0, 0, Vec::new());
    for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let mut s = session(COLUMNS);
        let depth = r.below(4) as u32;
        let asked: Vec<(String, Exact)> = (0..PER_MODEL).map(|_| measure(&mut r, depth)).collect();
        let texts: Vec<String> = asked.iter().map(|a| a.0.clone()).collect();
        let of = visuals(&mut s, "clusteredColumnChart", &texts);
        let rows = data(&mut r);
        fill(&s, &rows);
        let mut groups: Vec<i64> = rows.iter().map(|r| r.g).collect();
        groups.sort_unstable();
        groups.dedup();
        for (i, ((dax, exact), visual)) in asked.iter().zip(&of).enumerate() {
            let units: Vec<i128> = groups.iter().map(|g| exact(&rows, *g)).collect();
            let large = units.iter().any(|n| is_past(*n));
            past += u32::from(large);
            within += u32::from(!large);
            let want: Told = groups
                .iter()
                .zip(&units)
                .map(|(g, n)| (*g, number(*n), number(low(*n))))
                .collect();
            let want = Ok((want, large));
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(T[G], \"v\", [M{i}], \"low\", {}) ORDER BY T[G]",
                low_of(i)
            );
            let mut check = |way: &str, got: Result<(Told, bool), String>| {
                if got != want {
                    let some = rows.get(..rows.len().min(6));
                    failures.push(format!(
                        "seed {seed}, {dax}\n  want {want:?}\n  {way} {got:?}\n  {some:?}"
                    ));
                }
            };
            check("general", told(evaluate(&mut s, &q, false)));
            for threads in [1, 4] {
                bicraft_scan::set_threads(Some(threads));
                run(&mut s, "dax.clear_cache", json!({}));
                check("storage", told(evaluate(&mut s, &q, true)));
                check("storage, warm", told(evaluate(&mut s, &q, true)));
                run(&mut s, "dax.clear_cache", json!({}));
                let (got, why) = by_plan(|| evaluate(&mut s, &q, true));
                match why {
                    None => planned += 1,
                    Some(why) => left.push(format!("{dax}: {why}")),
                }
                check("plan", told(got));
            }
            bicraft_scan::set_threads(None);
            for by_row in [false, true] {
                let d = shown(&mut s, visual, by_row);
                let mut got: Vec<(i64, f64)> = d["rows"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|r| (r[0].as_i64().unwrap_or(-1), r[1].as_f64().unwrap_or(f64::NAN)))
                    .collect();
                got.sort_by_key(|r| r.0);
                let values: Vec<(i64, f64)> =
                    groups.iter().zip(&units).map(|(g, n)| (*g, number(*n))).collect();
                let name = format!("M{i}");
                let named = d["past_currency"] == json!([name]);
                if got != values || named != large {
                    failures.push(format!(
                        "seed {seed}, {dax}, a visual, by row {by_row}\n  want {values:?} {large}\n  got {got:?} {} {}",
                        d["past_currency"], d["reason"]
                    ));
                }
            }
        }
        if failures.len() > 6 {
            break;
        }
    }
    println!(
        "{past} past, {within} within, {planned} answers by the plan, {} left by it",
        left.len()
    );
    for l in left.iter().take(5) {
        println!("left: {l}");
    }
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(
        u64::from(past) * 4 > cases && u64::from(within) * 6 > cases,
        "{past} past, {within} within"
    );
    assert!(left.is_empty(), "{left:?}");
}

const HALF: i64 = 4_611_686_018_427_387_904;

/// Two rows of half the largest amount and more, whose sum is one ten-thousandth past it, and one of -1 in a group of
/// its own.
fn just_past(s: &Session) {
    let row = |g, c| Row {
        g,
        w: 1,
        c,
        b: 0,
        q: 0,
        quarters: 0,
    };
    fill(s, &[row(1, HALF), row(1, HALF), row(2, -10_000)]);
}

/// Every way the engine answers `ROW("v", x)`.
fn ways(s: &mut Session, x: &str) -> Vec<Result<Value, String>> {
    let q = format!("EVALUATE ROW(\"v\", {x})");
    let value = |out: Result<Value, String>| out.map(|o| o["results"][0]["rows"][0]["[v]"].clone());
    let general = value(evaluate(s, &q, false));
    let storage = value(evaluate(s, &q, true));
    run(s, "dax.clear_cache", json!({}));
    let (plan, why) = by_plan(|| evaluate(s, &q, true));
    assert_eq!(why, None, "{x}");
    vec![general, storage, value(plan)]
}

/// What reads an amount past the largest one.
#[test]
fn what_comes_after_an_amount_past_a_currency() {
    let big = |x: &str| format!("VAR Big = CALCULATE(SUM(T[C]), T[G] = 1) RETURN {x}");
    let mut s = session(COLUMNS);
    just_past(&s);
    let cases = [
        // one ten-thousandth above the largest, which a double does not tell from it
        ("Big > Big - CURRENCY(0.0001)", json!(true)),
        ("Big = Big - CURRENCY(0.0001)", json!(false)),
        ("Big = Big + 0", json!(true)),
        ("Big == BLANK()", json!(false)),
        ("Big > 922337203685476", json!(true)),
        ("(Big * 4) / 4 = Big", json!(true)),
        ("Big / Big", json!(1.0)),
        ("DIVIDE(Big, 0, -1)", json!(-1.0)),
        ("Big / 1000000 - 922337203", json!(0.6855)),
        ("INT(Big) - Big", json!(-0.5808)),
        ("ROUND(Big, 2) - Big", json!(-0.0008)),
        ("ROUNDUP(Big, 0) - Big", json!(0.4192)),
        ("MOD(Big, 1000)", json!(477.5808)),
        ("MOD(- Big, 1000)", json!(522.4192)),
        ("ISERROR(Big * 1000)", json!(false)),
        ("ISERROR(Big * 1E30)", json!(true)),
        ("ISBLANK(Big)", json!(false)),
        ("ISNUMBER(Big)", json!(true)),
        ("CURRENCY(Big) - Big", json!(0.0)),
        ("CONVERT(Big, CURRENCY) - Big", json!(0.0)),
        ("CONVERT(Big * 2, INTEGER)", json!(1_844_674_407_370_955i64)),
        ("CONVERT(Big, DOUBLE)", json!(922_337_203_685_477.6)),
        // (15 digits, as of any number)
        ("FORMAT(Big * 2, \"#,0\")", json!("1,844,674,407,370,960")),
        ("SUMX(VALUES(T[G]), Big) - Big - Big", json!(0.0)),
        (
            "COUNTROWS(DISTINCT(SELECTCOLUMNS(T, \"x\", Big + T[C])))",
            json!(2),
        ),
        ("MAXX(T, Big + T[C]) - Big", json!(461_168_601_842_738.8)),
        ("COUNTROWS(FILTER(T, Big + T[C] > Big))", json!(2)),
    ];
    for (x, want) in cases {
        for got in ways(&mut s, &big(x)) {
            let same = got
                .as_ref()
                .is_ok_and(|v| *v == want || (v.is_number() && v.as_f64() == want.as_f64()));
            assert!(same, "{x}: {got:?}, not {want}");
        }
    }
    // past 128 bits, and a value typed in or converted past the largest amount
    for x in ["Big * 1E30", "CURRENCY(1E15)", "CONVERT(1E15, CURRENCY)"] {
        for got in ways(&mut s, &big(x)) {
            assert!(
                got.as_ref().is_err_and(|e| e.contains("too large")),
                "{x}: {got:?}"
            );
        }
    }
}

/// Neither a column nor a table holds an amount past the largest one: the error names the column and the row.
#[test]
fn a_column_holds_no_amount_past_a_currency() {
    let mut s = session(COLUMNS);
    just_past(&s);
    let model = s.model.clone().unwrap();
    let held = "a column cannot hold the amount";
    let mut ev = super::structural::StructEval::new(None, model, 10);
    let c = vec![CellValue::Decimal(1), CellValue::Decimal(HALF)];
    ev.provide("T", 2, &[("C".to_string(), c)], false).unwrap();
    let e = ev.column("T", "T[C] * 2").unwrap_err();
    assert!(e.starts_with("row 2: ") && e.contains(held), "{e}");
    let e = ev
        .table("SELECTCOLUMNS(T, \"twice\", T[C] * 2)")
        .map(|_| ())
        .unwrap_err();
    assert!(
        e.starts_with("column [twice], row 2: ") && e.contains(held),
        "{e}"
    );
    assert!(ev.column("T", "T[C] * 1.5").is_ok());
    // a query's own column and table
    for define in [
        "COLUMN T[twice] = T[C] * 2 EVALUATE ROW(\"v\", SUM(T[twice]))",
        "TABLE U = SELECTCOLUMNS(T, \"twice\", T[C] * 2) EVALUATE U",
    ] {
        let e = evaluate(&mut s, &format!("DEFINE {define}"), true).unwrap_err();
        assert!(e.contains("twice") && e.contains(held), "{e}");
    }
}

/// A running total of a visual calculation is exact past the largest amount too, and it alone is said to be past it.
#[test]
fn a_visual_calculation_past_a_currency_is_exact_and_is_said() {
    let mut s = session(COLUMNS);
    let table = visuals(&mut s, "tableEx", &["SUM(T[C])".to_string()]).remove(0);
    let calc = |s: &mut Session, name: &str, dax: &str| {
        let p = json!({"page": "Main", "visual": table, "name": name, "expression": dax});
        run(s, "visual.calculation.add", p);
    };
    calc(&mut s, "Running", "RUNNINGSUM([M0])");
    calc(&mut s, "Back", "[Running] - INT([Running] / 1000000) * 1000000");
    // amounts of which each is a Currency that no double holds
    let rows: Vec<Row> = (1..6)
        .map(|g| Row {
            g,
            w: 1,
            c: HALF + g,
            b: 0,
            q: 0,
            quarters: 0,
        })
        .collect();
    fill(&s, &rows);
    let d = shown(&mut s, &table, false);
    let cells = d["rows"].as_array().unwrap();
    let mut sum = 0i128;
    for (r, cell) in rows.iter().zip(cells) {
        sum += i128::from(r.c);
        assert_eq!(cell[2].as_f64(), Some(number(sum)), "{d}");
        assert_eq!(cell[3].as_f64(), Some(number(low(sum))), "{d}");
    }
    assert_eq!(cells.len(), rows.len());
    // (the total of the measure is past it too)
    assert_eq!(d["past_currency"], json!(["M0", "Running"]), "{d}");
}

/// An export says it with its result.
#[test]
fn an_export_says_which_values_are_past_a_currency() {
    let mut s = session(COLUMNS);
    let chart = visuals(&mut s, "clusteredColumnChart", &["SUM(T[C])".to_string()]).remove(0);
    just_past(&s);
    let r = run(
        &mut s,
        "visual.export_data",
        json!({"page": "Main", "visual": chart}),
    );
    assert_eq!(r["past_currency"], json!(["M0"]), "{r}");
    assert!(
        r["warnings"][0]
            .as_str()
            .is_some_and(|w| w.starts_with("M0: Past the largest amount")),
        "{r}"
    );
}

/// The ranks and the order of `x` over the rows of `T`, the largest first, by every way: `W` tells the rows apart.
fn placed(s: &mut Session, x: &str) -> Vec<(String, Result<Value, String>)> {
    let t = format!("VAR t = SELECTCOLUMNS(T, \"w\", T[W], \"x\", {x})");
    let list = |of: &str| format!("CONCATENATEX({of}, [w] & \"=\" & [r], \" \", [w], ASC)");
    let row = |of: String| format!("EVALUATE {t} RETURN ROW(\"v\", {of})");
    let questions = [
        row(list("ADDCOLUMNS(t, \"r\", RANKX(t, [x]))")),
        row(list("ADDCOLUMNS(t, \"r\", RANK(SKIP, t, ORDERBY([x], DESC)))")),
        row("CONCATENATEX(t, [w], \" \", [x], DESC, [w], ASC)".to_string()),
        row("CONCATENATEX(TOPN(1, t, [x]), [w], \" \", [w], ASC)".to_string()),
        format!("EVALUATE SELECTCOLUMNS(T, \"v\", T[W], \"x\", {x}) ORDER BY [x] DESC, [v] ASC"),
    ];
    let told = |out: Result<Value, String>| {
        out.map(|o| {
            let rows = o["results"][0]["rows"].as_array().cloned().unwrap_or_default();
            let of = |r: &Value| {
                r["[v]"]
                    .as_str()
                    .map_or_else(|| r["[v]"].to_string(), str::to_string)
            };
            json!(rows.iter().map(of).collect::<Vec<_>>().join(" "))
        })
    };
    let mut all = Vec::new();
    for q in questions {
        for (way, fast) in [("general", false), ("storage", true)] {
            run(s, "dax.clear_cache", json!({}));
            all.push((format!("{way}: {q}"), told(evaluate(s, &q, fast))));
        }
        run(s, "dax.clear_cache", json!({}));
        let (plan, why) = by_plan(|| evaluate(s, &q, true));
        all.push((format!("plan {why:?}: {q}"), told(plan)));
    }
    all
}

/// Amounts that differ by one ten-thousandth have each their own place, whatever their size and whatever stands beside
/// them: past the largest amount, far past it, and with decimal and whole numbers among them.
#[test]
fn amounts_of_one_double_keep_their_places_beside_other_numbers() {
    // (an `IF` of an amount and a decimal number is a decimal number, G656, whose amounts of one double tie: each result
    // keeps its own type here)
    let _own = super::batch::own_types();
    let mut s = session(COLUMNS);
    let row = |w: i64, c: i64| Row {
        g: 1,
        w,
        c,
        b: 0,
        q: 0,
        quarters: 0,
    };
    // (the rows in no order: 3 is the largest, then 1, 2 and 4)
    let far = 9_000_000_000_000_000_000;
    fill(
        &s,
        &[row(1, far + 1), row(2, far), row(3, far + 2), row(4, 10_000)],
    );
    let mut wrong = Vec::new();
    let ranks = ["1=2 2=3 3=1 4=4", "3 1 2 4", "3"];
    for x in [
        "T[C]",
        // past the largest amount, then past twice as much
        "T[C] + CURRENCY(300000000000000)",
        "T[C] * 3",
        "T[C] * 1000",
        "- (4 - T[C] * 3)",
        // a decimal number beside them
        "IF(T[W] = 4, 0.5, T[C])",
        "IF(T[W] = 4, 0.5, T[C] * 3)",
        // the same whole number as an amount and as a number
        "IF(T[W] = 4, INT(T[C]), T[C] * 3)",
    ] {
        for (i, (q, got)) in placed(&mut s, x).into_iter().enumerate() {
            let want = match i / 3 {
                0 | 1 => ranks[0],
                3 => ranks[2],
                _ => ranks[1],
            };
            if got != Ok(json!(want)) {
                wrong.push(format!("{q}\n    {got:?}, not {want}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A whole number equal to an amount past the largest one ties with it, as `=` says that they are equal.
#[test]
fn a_number_equal_to_a_large_amount_has_its_place() {
    let mut s = session(COLUMNS);
    let row = |w: i64, c: i64| Row {
        g: 1,
        w,
        c,
        b: 0,
        q: 0,
        quarters: 0,
    };
    fill(
        &s,
        &[
            row(1, 10_000_000_000_000),
            row(2, 10_000),
            row(3, 20_000_000_000_000),
        ],
    );
    let x = "IF(T[W] = 2, 1000000000000000.0, T[C] * 1000000)";
    let mut wrong = Vec::new();
    for (i, (q, got)) in placed(&mut s, x).into_iter().enumerate() {
        let want = match i / 3 {
            0 | 1 => "1=2 2=2 3=1",
            3 => "3",
            _ => "3 1 2",
        };
        if got != Ok(json!(want)) {
            wrong.push(format!("{q}\n    {got:?}, not {want}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Whole numbers past what a double tells apart keep their order where a list is ordered by an expression of them.
#[test]
fn whole_numbers_of_one_double_keep_their_places() {
    let mut s = session(COLUMNS);
    let row = |w: i64, c: i64| Row {
        g: 1,
        w,
        c,
        b: 0,
        q: 0,
        quarters: 0,
    };
    fill(&s, &[row(1, 10_000), row(2, 0), row(3, 20_000)]);
    let mut wrong = Vec::new();
    for x in [
        "9007199254740993 + T[W] * 0 + CONVERT(T[C], INTEGER)",
        "IF(T[W] = 2, 0.5, 9007199254740993 + CONVERT(T[C], INTEGER))",
    ] {
        for (i, (q, got)) in placed(&mut s, x).into_iter().enumerate() {
            let want = match i / 3 {
                0 | 1 => "1=2 2=3 3=1",
                3 => "3",
                _ => "3 1 2",
            };
            if got != Ok(json!(want)) {
                wrong.push(format!("{q}\n    {got:?}, not {want}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A visual sorts by such amounts as they are, below the largest one, past it and far past it.
#[test]
fn a_visual_sorts_amounts_of_one_double() {
    for m in ["SUM(T[C])", "SUM(T[C]) * 3", "SUM(T[C]) * 1000"] {
        let mut s = session(COLUMNS);
        let table = visuals(&mut s, "tableEx", &[m.to_string()]).remove(0);
        let sort = json!({"page": "Main", "visual": table, "field": "[M0]", "direction": "desc"});
        run(&mut s, "visual.set_sort", sort);
        let far = 9_000_000_000_000_000_000;
        let rows: Vec<Row> = [far + 1, far, far + 2]
            .into_iter()
            .zip(1..)
            .map(|(c, g)| Row {
                g,
                w: 1,
                c,
                b: 0,
                q: 0,
                quarters: 0,
            })
            .collect();
        fill(&s, &rows);
        for by_row in [false, true] {
            let d = shown(&mut s, &table, by_row);
            let groups: Vec<&Value> = d["rows"].as_array().unwrap().iter().map(|r| &r[0]).collect();
            assert_eq!(json!(groups), json!([3, 1, 2]), "{m}, {by_row}: {d}");
        }
    }
}

/// A visual, a slicer's list and an axis put a column of such amounts in their own order, the rows of the table in any. (Of many
/// values: a column of numbers is then sorted by them alone.)
#[test]
fn a_column_of_amounts_of_one_double_is_in_order() {
    let mut s = session(COLUMNS);
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    let fields = json!([{"role": "Values", "field": "T[C]"}, {"role": "Values", "field": "Sum(T[W])"}]);
    let p = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields});
    let table = run(&mut s, "visual.add", p)["visual"].clone();
    let far = 900_000_000_000_000_000;
    let rows: Vec<Row> = [far + 1, far, far + 2]
        .into_iter()
        .chain((1..100).map(|k| k * 10_000))
        .zip(1..)
        .map(|(c, w)| Row {
            g: 1,
            w,
            c,
            b: 0,
            q: 0,
            quarters: 0,
        })
        .collect();
    fill(&s, &rows);
    for (direction, want) in [("asc", json!([102, 2, 1, 3])), ("desc", json!([3, 1, 2, 102]))] {
        let sort = json!({"page": page, "visual": table, "field": "T[C]", "direction": direction});
        run(&mut s, "visual.set_sort", sort);
        run(&mut s, "dax.clear_cache", json!({}));
        let d = s
            .execute("visual.rows", &json!({"page": page, "visual": table}))
            .unwrap()["data"]
            .clone();
        let all: Vec<&Value> = d["rows"].as_array().unwrap().iter().map(|r| &r[1]).collect();
        let told = if direction == "asc" { &all[98..] } else { &all[..4] };
        assert_eq!(json!(told), want, "{direction}: {d}");
    }
}
