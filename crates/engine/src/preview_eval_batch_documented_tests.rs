//! What the public pages of the functions, or a stored verdict of Microsoft's engine, settle, asked on small models of our own:
//! `tests/documented/questions.json` gives each question with the page or the verdict that says its answer, and that answer,
//! worked out by hand. Every way of evaluating gives it: the plan by blocks, the engine as it is and the general evaluator.
//!
//! `tests/documented/desktop.json`: the same for what Power BI Desktop answered, asked as a black box.
//!
//! `BICRAFT_DOCUMENTED=<id>` asks one.

use serde_json::{Value, json};

use super::super::same_tests::{
    Answer, Draw, EXACT, apart as differ, gave_up, reference, session, several, var, view_as_reader,
};
use super::super::storage_fuzz::Rng;
use super::super::storage_tests::evaluate;
use super::run::single_hits;
use super::tests::{Family, as_the_reference, by_blocks, compared, two_groups, value};
use crate::Session;

fn read(name: &str) -> Value {
    let path = format!("{}/tests/documented/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The values of the rows of the answer, each row in the order of the columns.
fn rows(v: &Value) -> Vec<Vec<Value>> {
    let t = &v["results"][0];
    let names: Vec<&str> = (t["columns"].as_array().unwrap().iter())
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    let of = |r: &Value| names.iter().map(|n| r[*n].clone()).collect();
    t["rows"].as_array().unwrap().iter().map(of).collect()
}

fn alike(a: &Value, b: &Value) -> bool {
    match (a.as_i64(), b.as_i64(), a.as_f64(), b.as_f64()) {
        (Some(x), Some(y), ..) => x == y,
        (.., Some(x), Some(y)) => (x - y).abs() <= 1e-12 * x.abs().max(y.abs()),
        _ => a == b,
    }
}

/// Why the answer is not the one the question `q` has; `None`: it is.
fn apart(q: &Value, got: &Answer) -> Option<String> {
    let got = match (got, q["error"].as_str()) {
        (Err(e), Some(want)) if e.contains(want) => return None,
        (Ok(v), None) => v,
        (got, want) => return Some(format!("{got:?}, the error expected: {want:?}")),
    };
    if let Some(names) = q["columns"].as_array() {
        let of = got["results"][0]["columns"].as_array().unwrap();
        let of: Vec<&Value> = of.iter().map(|c| &c["name"]).collect();
        if of != names.iter().collect::<Vec<_>>() {
            return Some(format!("the columns {of:?}"));
        }
    }
    let mut left = rows(got);
    if let Some(n) = q["count"].as_u64() {
        return (left.len() as u64 != n).then(|| format!("{} rows, not {n}", left.len()));
    }
    let want = q["rows"].as_array().unwrap();
    for w in want {
        let w = w.as_array().unwrap();
        let same = |r: &Vec<Value>| r.len() == w.len() && r.iter().zip(w).all(|(a, b)| alike(a, b));
        match left.iter().position(same) {
            // (rows in the order of `ORDER BY` come in turn)
            Some(0) => drop(left.remove(0)),
            Some(i) if q["ordered"] != json!(true) => drop(left.remove(i)),
            _ => return Some(format!("no row {} in turn: {}", json!(w), json!(rows(got)))),
        }
    }
    (!left.is_empty()).then(|| format!("rows too many: {}", json!(left)))
}

/// Asks the questions of `file` in every way, those with a `role` read as it; the answers that are not the ones it has are told.
fn ask(file: &str) {
    let only = std::env::var("BICRAFT_DOCUMENTED").ok();
    let doc = read(file);
    let mut wrong = Vec::new();
    for (model, questions) in doc["models"].as_object().unwrap() {
        let mut s = Session::new();
        // (the same model with a setting of its value filters: independent, as in those BIcraft makes)
        let told = ["independent", "coalesced"]
            .iter()
            .find_map(|set| Some((model.strip_suffix(set)?.strip_suffix('-')?, *set)));
        let path = format!(
            "{}/tests/documented/{}.bim",
            env!("CARGO_MANIFEST_DIR"),
            told.map_or(model.as_str(), |(file, _)| file)
        );
        s.execute("file.open", &json!({"path": path})).unwrap();
        if let Some((_, set)) = told {
            let m = s.model.as_mut().unwrap();
            m.extra.insert("valueFilterBehavior".into(), json!(set));
        }
        let own = s.model.as_ref().and_then(|m| m.culture.clone());
        let mut role = &Value::Null;
        for q in questions.as_array().unwrap() {
            let id = q["id"].as_str().unwrap();
            if only.as_ref().is_some_and(|o| o != id) {
                continue;
            }
            if q["role"] != *role {
                role = &q["role"];
                let roles = role.as_str().map(|r| vec![r]);
                s.execute("view.interact", &json!({"action": "view_as", "roles": roles}))
                    .unwrap();
            }
            // (of a reader of another language: Desktop reads some texts in that of Windows, BIcraft in the model's)
            let culture = q["culture"].as_str().map(String::from);
            let culture = culture.or_else(|| own.clone());
            if s.model.as_ref().and_then(|m| m.culture.clone()) != culture {
                s.execute("model.set", &json!({"culture": culture})).unwrap();
            }
            let query = q["query"].as_str().unwrap();
            assert!(
                !q["says"].as_str().unwrap_or_default().is_empty(),
                "{id}: what settles it"
            );
            let (plan, left) = by_blocks(&mut s, query);
            assert_eq!(left, None, "{id}");
            let ways = [
                ("by blocks", plan),
                ("as it is", evaluate(&mut s, query, true)),
                ("general", reference(&mut s, query)),
            ];
            // (what the engine as it is gives otherwise is told: it leaves with the evaluator)
            let known = q["only_by_blocks"].as_str().is_some();
            for (way, got) in ways.iter().take(if known { 1 } else { 3 }) {
                // (so many rows, each with the days until its own, are past the work of the general evaluator)
                if *way == "general" && q["count"].is_u64() && gave_up(got) {
                    continue;
                }
                // (an answer not given yet, with its gap: the day it is, it becomes a case as the others)
                if let Some(gap) = q["open"].as_str() {
                    if apart(q, got).is_none() {
                        wrong.push(format!("{model} {id} ({way}) is answered now: {gap}"));
                    }
                    continue;
                }
                if let Some(why) = apart(q, got) {
                    wrong.push(format!("{model} {id} ({way}): {query}\n  {why}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn what_is_documented_is_answered_so_in_every_way() {
    ask("questions.json");
}

/// What Power BI Desktop 2.161.851.0 answered on 2026-12-28 and 2026-12-29 to the questions of docs/dev/desktop-session.md on filters, windows,
/// blank members and roles.
#[test]
fn what_desktop_answered_is_answered_so_in_every_way() {
    ask("desktop.json");
}

/// In a calculated table no visual and no iterator is around: `ALLSELECTED()` leaves what a `CALCULATE` has written (Power BI Desktop
/// 2.161.851.0, G986 question 4).
#[test]
fn allselected_in_a_calculated_table_keeps_what_is_written() {
    let mut s = Session::new();
    let path = format!("{}/tests/documented/shop.bim", env!("CARGO_MANIFEST_DIR"));
    s.execute("file.open", &json!({"path": path})).unwrap();
    let made =
        "ROW(\"x\", CALCULATE(CALCULATE([Total], ALLSELECTED()), Town[Land] = \"FR\", Sales[Qty] > 1))";
    let made = json!({"source_type": "calculated", "expression": made});
    s.execute("table.add", &json!({"name": "Made", "partition": made}))
        .unwrap();
    let got = evaluate(&mut s, "EVALUATE Made", true).unwrap();
    assert!(alike(&rows(&got)[0][0], &json!(136.5)), "{got}");
}

/// A question of the kind that Desktop answered another way than we did: pairs as a filter, what `ALLSELECTED()` goes back to,
/// what is left of a row, a row without a partner, windows, tables of no row, days with holes.
fn asked_of_desktop(r: &mut Draw) -> String {
    let (g, k) = two_groups(r);
    let v = value(r);
    let n = r.below(4);
    let table = *r.pick(&["Prod", "Cat", "Info", "Cal", "Sales"]);
    let filter = |r: &mut Draw| -> String {
        r.pick::<&str>(&[
            "Sales[Qty] > 1",
            "NOT(ISBLANK(Prod[Name]))",
            "Cal[Month] IN {1, 2, 3, 7}",
            "Cal[Month] IN {1, 3}",
            "ISBLANK(Info[Grade])",
            "Cat[Rank] > 1",
        ])
        .to_string()
    };
    match r.below(9) {
        0 => {
            let pairs = format!(
                "FILTER(CROSSJOIN(VALUES({g}), VALUES({k})), MOD(LEN({g} & \"\") + LEN({k} & \"\"), 2) = {})",
                n % 2
            );
            let by = r.pick::<&str>(&[&format!("{g}, {k}"), g, k]).to_string();
            format!("EVALUATE SUMMARIZECOLUMNS({by}, {pairs}, \"a\", {v})")
        }
        1 => {
            let shown = r
                .pick::<&str>(&[
                    "ALLSELECTED()",
                    &format!("ALLSELECTED({g})"),
                    "KEEPFILTERS(ALLSELECTED())",
                ])
                .to_string();
            let of = format!("CALCULATE({v}, {shown})");
            let of = match r.below(3) {
                0 => format!("ROW(\"a\", {of})"),
                1 => format!("ADDCOLUMNS(VALUES({k}), \"a\", {of})"),
                _ => format!("ROW(\"a\", CALCULATE({of}, {}))", filter(r)),
            };
            format!("EVALUATE CALCULATETABLE({of}, {}, {})", filter(r), filter(r))
        }
        2 | 3 => {
            let left = match r.below(4) {
                0 => String::new(),
                1 => format!(", ALLEXCEPT({table}, {g})"),
                2 => ", ALLEXCEPT(Prod, Prod[Name])".into(),
                _ => ", ALLEXCEPT(Info, Info[Grade])".into(),
            };
            let of = match r.chance(50) {
                true => v,
                false => format!("COUNTROWS(VALUES({k}))"),
            };
            match r.chance(50) {
                true => format!("EVALUATE ROW(\"a\", SUMX({table}, CALCULATE({of}{left})))"),
                false => format!(
                    "EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", CALCULATE(SUMX({table}, CALCULATE({of}{left}))))"
                ),
            }
        }
        4 => format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", CALCULATE(MINX(VALUES({k}), CALCULATE({v}))))"),
        5 => {
            let window = r
                .pick::<&str>(&[
                    &format!("COUNTROWS(WINDOW(1, ABS, -1, ABS, ORDERBY({k}), KEEP))"),
                    &format!("COUNTROWS(WINDOW(-1, REL, 1, REL, ORDERBY({k})))"),
                    &format!("RANK(DENSE, ORDERBY({k}, DESC))"),
                    &format!("RANK(SKIP, Info, ORDERBY(Info[Grade]), MATCHBY({k}))"),
                    &format!("COUNTROWS(INDEX(1, ALL({k}), ORDERBY({k})))"),
                ])
                .to_string();
            format!(
                "EVALUATE ROW(\"a\", SUMX(TOPN({}, VALUES({k}), {k}), {window}))",
                n + 1
            )
        }
        6 => format!(
            "EVALUATE VAR t = SELECTCOLUMNS(VALUES({g}), \"x\", {g} & \"\") RETURN ADDCOLUMNS(t, \"a\", ROWNUMBER(t, ORDERBY([x])))"
        ),
        7 => {
            let of = r
                .pick::<&str>(&[
                    &format!("ROW(\"n\", {g}, \"m\", {v})"),
                    &format!("SELECTCOLUMNS(FILTER(VALUES({k}), {k} & \"\" <> {g} & \"\"), \"n\", {k})"),
                    &format!("CALCULATETABLE(VALUES({k}))"),
                ])
                .to_string();
            let each = r.pick::<&str>(&["GENERATE", "GENERATEALL"]).to_string();
            let none = r.pick::<&str>(&["FALSE()", "LEN(\"\" & 1) > 3"]).to_string();
            format!("EVALUATE {each}(FILTER(VALUES({g}), {none}), {of})")
        }
        _ => {
            let days = r
                .pick::<&str>(&[
                    "SAMEPERIODLASTYEAR(Cal[Date])",
                    "DATEADD(Cal[Date], -1, MONTH)",
                    "DATEADD(Cal[Date], 1, YEAR)",
                    "PARALLELPERIOD(Cal[Date], -1, YEAR)",
                ])
                .to_string();
            let turned = r
                .pick::<&str>(&["", ", USERELATIONSHIP(Sales[Ship], Cal[Date])"])
                .to_string();
            match r.chance(50) {
                true => format!(
                    "EVALUATE CALCULATETABLE(ROW(\"a\", CALCULATE({v}, {days}{turned})), {})",
                    filter(r)
                ),
                false => format!(
                    "EVALUATE ADDCOLUMNS(VALUES(Cal[{}]), \"a\", IFERROR(CALCULATE({v}, {days}{turned}), -1))",
                    r.pick::<&str>(&["Month", "Year"])
                ),
            }
        }
    }
}

const ASKED: &[Family] = &[("asked of desktop", asked_of_desktop)];

#[test]
fn what_desktop_settled_is_answered_as_the_general_evaluator() {
    compared(|r| several(r, false), ASKED);
}

#[test]
fn what_desktop_settled_held_to_roles_answers_as_the_general_evaluator() {
    compared(|r| several(r, true), ASKED);
}

/// A question of the kind that Desktop settled on 2026-12-29: what is not a number compared, ranked and among the least and the
/// greatest, the least of amounts and whole numbers, an order given by a call, a window where another table hides the row, the
/// deviation of one amount.
fn asked_since(r: &mut Draw) -> String {
    let (g, k) = two_groups(r);
    let v = value(r);
    let n = r.below(3);
    let odd = format!("IF(MOD(Sales[Qty], 3) = {n}, 0 / 0, Sales[Weight])");
    let by = |x: String| format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", CALCULATE({x}))");
    let call = |r: &mut Draw| {
        r.pick::<&str>(&["TRUE()", "FALSE()", "TRUE", "ASC", "DESC"])
            .to_string()
    };
    match r.below(8) {
        0 | 1 => {
            let op = *r.pick::<&str>(&["=", "==", "<>", "<", "<=", ">", ">="]);
            let with = *r.pick::<&str>(&["1", "0 / 0", "BLANK()", "Sales[Qty]", "Sales[Weight]"]);
            let holds = match r.chance(30) {
                true => format!("{odd} IN {{1, {with}}}"),
                false => format!("{odd} {op} {with}"),
            };
            by(match r.chance(50) {
                true => format!("COUNTROWS(FILTER(Sales, {holds}))"),
                false => format!("SUMX(Sales, IF({holds}, 1, 10))"),
            })
        }
        2 => by(format!(
            "{}(Sales, {odd})",
            r.pick::<&str>(&["MINX", "MAXX", "SUMX", "AVERAGEX"])
        )),
        3 => {
            let ties = *r.pick::<&str>(&["SKIP", "DENSE"]);
            let way = call(r);
            let of = r.pick::<&str>(&["MAXX", "MINX", "SUMX"]).to_string();
            format!(
                "EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", RANKX(ALL({g}), CALCULATE({of}(Sales, {odd})),, {way}, {ties}))"
            )
        }
        4 => {
            let (a, b) = (call(r), call(r));
            match r.chance(50) {
                true => by(format!(
                    "CONCATENATEX(VALUES({k}), {k} & \"\", \",\", IFERROR({v}, 0), {a}, {k}, {b})"
                )),
                false => by(format!(
                    "COUNTROWS(TOPN({}, VALUES({k}), IFERROR({v}, 0), {a}, {k}, {b}))",
                    n + 1
                )),
            }
        }
        5 => {
            let f = *r.pick::<&str>(&["MINX", "MAXX", "SUMX"]);
            by(format!(
                "{f}(Sales, IF(Sales[Qty] > {n}, Sales[Qty], Sales[Amount])) / 7"
            ))
        }
        6 => {
            let c = *r.pick::<&str>(&["Prod[Name]", "Prod[Cat]", "Prod[Id]"]);
            let window = r
                .pick::<&str>(&[
                    &format!("OFFSET(1, ALL({c}), ORDERBY({c}))"),
                    &format!("OFFSET(-1, ALL({c}), ORDERBY({c}, DESC))"),
                    &format!("WINDOW(-1, REL, 1, REL, ALL({c}), ORDERBY({c}))"),
                ])
                .to_string();
            let hidden = format!("FILTER(ALL(Cat[Name]), MOD(LEN(Cat[Name]), 2) = {})", n % 2);
            let of = *r.pick::<&str>(&["COUNTROWS(Prod)", "COUNTROWS(Sales)"]);
            match r.chance(50) {
                true => format!("EVALUATE SUMMARIZECOLUMNS({c}, {hidden}, \"a\", CALCULATE({of}, {window}))"),
                false => format!(
                    "EVALUATE ADDCOLUMNS(ALL({c}), \"a\", CALCULATE(CALCULATE({of}, {window}), {hidden}))"
                ),
            }
        }
        _ => by("IFERROR(STDEV.S(Sales[Amount]), -1)".into()),
    }
}

const SINCE: &[Family] = &[("asked of desktop since", asked_since)];

#[test]
fn what_desktop_settled_since_is_answered_as_the_general_evaluator() {
    compared(|r| several(r, false), SINCE);
}

#[test]
fn what_desktop_settled_since_held_to_roles_answers_as_the_general_evaluator() {
    compared(|r| several(r, true), SINCE);
}

/// A value by what `ALLSELECTED` goes back to, under up to four `CALCULATE` and iterators, one in another.
fn gone_back(r: &mut Draw) -> String {
    let (g, k) = two_groups(r);
    let v = value(r);
    let table = *r.pick(&["Prod", "Cat", "Cal", "Sales"]);
    let of = r.pick::<&str>(&["", "", "", g, k, table]).to_string();
    let named = match of.is_empty() {
        true => table.to_string(),
        false => of.clone(),
    };
    let mut x = match r.below(6) {
        0 => format!("COUNTROWS(ALLSELECTED({named}))"),
        1 => format!("SUMX(ALLSELECTED({named}), CALCULATE({v}))"),
        2 => format!("DIVIDE({v}, CALCULATE({v}, ALLSELECTED({of})))"),
        3 => "[Share]".into(),
        _ => format!("CALCULATE({v}, ALLSELECTED({of}))"),
    };
    for _ in 0..=r.below(4) {
        let (g, k) = two_groups(r);
        let rows = r
            .pick::<&str>(&[
                &format!("VALUES({g})"),
                &format!("ALL({g})"),
                &format!("ALLSELECTED({g})"),
                &format!("SUMMARIZE(Sales, {g}, {k})"),
                &format!("FILTER(VALUES({g}), NOT(ISBLANK({g})))"),
                &format!("CROSSJOIN(VALUES({g}), VALUES({k}))"),
                "GENERATESERIES(1, 2)",
                "Cat",
            ])
            .to_string();
        x = match r.below(8) {
            0 => format!("SUMX({rows}, {x})"),
            3 => format!("SUMX(SUMMARIZE(Sales, {g}, \"b\", {x}), [b])"),
            1 => format!("SUMX({rows}, CALCULATE({x}))"),
            2 => format!("MAXX({rows}, CALCULATE({x}, {}))", written(r)),
            _ => format!("CALCULATE({x}, {})", written(r)),
        };
    }
    x
}

/// A filter argument of a `CALCULATE`.
fn written(r: &mut Draw) -> String {
    let (g, k) = two_groups(r);
    let table = *r.pick(&["Prod", "Cat", "Cal", "Sales"]);
    let of = r
        .pick::<&str>(&[
            "Sales[Qty] > 1",
            "Cal[Month] IN {1, 2, 3}",
            "Cal[Year] = 2024",
            "Cat[Rank] > 1",
            "NOT(ISBLANK(Prod[Name]))",
            "SAMEPERIODLASTYEAR(Cal[Date])",
            "DATEADD(Cal[Date], -1, MONTH)",
            "FILTER(ALL(Cal), Cal[Date] <= MAX(Cal[Date]))",
            "FILTER(ALLSELECTED(Cal[Date]), Cal[Date] <= MAX(Cal[Date]))",
            "USERELATIONSHIP(Sales[Ship], Cal[Date])",
            &format!("ALL({table})"),
            &format!("REMOVEFILTERS({g})"),
            &format!("ALLEXCEPT({table}, {g})"),
            &format!("VALUES({g})"),
            &format!("ALLSELECTED({g})"),
            &format!("TOPN(2, ALL({g}), {g})"),
            &format!("SUMMARIZE(Sales, {g}, {k})"),
            "FILTER(Sales, Sales[Qty] > 1)",
        ])
        .to_string();
    let turns = ["ALL(", "REMOVE", "ALLE", "ALLS", "USER"]
        .iter()
        .any(|t| of.starts_with(t));
    match r.chance(20) && !turns {
        true => format!("KEEPFILTERS({of})"),
        false => of,
    }
}

/// What `ALLSELECTED` goes back to, asked of a visual, of rows, of a row alone and of a grouping in another.
fn gone_back_asked(r: &mut Draw) -> String {
    let (g, k) = two_groups(r);
    let x = gone_back(r);
    let slicer = match r.chance(60) {
        true => r
            .pick::<&str>(&[
                "TREATAS({2024}, Cal[Year]), ",
                "TREATAS({1, 2, 3}, Cal[Month]), ",
                &format!("FILTER(VALUES({k}), NOT(ISBLANK({k}))), "),
            ])
            .to_string(),
        false => String::new(),
    };
    let measured = r.chance(30);
    let (define, x) = match measured {
        true => (format!("DEFINE MEASURE Sales[Gone] = {x} "), "[Gone]".to_string()),
        false => (String::new(), x),
    };
    let of = match r.below(8) {
        6 => format!("SUMMARIZE(Sales, {g}, \"a\", {x})"),
        7 => format!(
            "SUMMARIZE({}, {g}, \"a\", {x})",
            r.pick::<&str>(&[
                "FILTER(Sales, Sales[Qty] > 1)",
                &format!("CROSSJOIN(VALUES({g}), VALUES({k}))")
            ])
        ),
        0 => format!("ROW(\"a\", {x})"),
        1 => format!("ADDCOLUMNS(VALUES({g}), \"a\", {x})"),
        2 => format!("SUMMARIZECOLUMNS({g}, {k}, {slicer}\"a\", {x})"),
        3 => format!("SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL({g}, \"s\"), {slicer}\"a\", {x})"),
        4 => format!("ROW(\"a\", SUMX(SUMMARIZECOLUMNS({g}, {slicer}\"b\", {x}), [b]))"),
        _ => format!("SUMMARIZECOLUMNS({g}, {slicer}\"a\", {x})"),
    };
    match r.chance(25) {
        true => format!("{define}EVALUATE CALCULATETABLE({of}, {})", written(r)),
        false => format!("{define}EVALUATE {of}"),
    }
}

const GONE_BACK: &[Family] = &[("what ALLSELECTED goes back to", gone_back_asked)];

#[test]
fn what_allselected_goes_back_to_is_as_the_general_evaluator() {
    compared(|r| several(r, false), GONE_BACK);
}

#[test]
fn what_allselected_goes_back_to_held_to_roles_is_as_the_general_evaluator() {
    compared(|r| several(r, true), GONE_BACK);
}

/// The same questions of the engine as it is, whose ways are not the plan's. `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` ask more.
#[test]
fn what_desktop_settled_is_answered_alike_by_the_engine_as_it_is() {
    alike_as_it_is(asked_of_desktop);
}

#[test]
fn what_desktop_settled_since_is_answered_alike_by_the_engine_as_it_is() {
    alike_as_it_is(asked_since);
}

#[test]
fn what_allselected_goes_back_to_is_alike_by_the_engine_as_it_is() {
    alike_as_it_is(gone_back_asked);
}

pub(super) fn alike_as_it_is(asked: fn(&mut Draw) -> String) {
    const PER_MODEL: u64 = 24;
    let start = var("BICRAFT_FUZZ_SEED", 0x0986_0001);
    let mut wrong = Vec::new();
    for m in 0..var("BICRAFT_FUZZ_CASES", 240).div_ceil(PER_MODEL) {
        let seed = start.wrapping_mul(1_000).wrapping_add(m);
        let mut r = Rng(seed);
        let d = several(&mut r, m % 2 == 1);
        let mut s = session(&d);
        view_as_reader(&mut s, &d);
        let mut r = Draw::of(r, &d);
        for i in 0..PER_MODEL {
            let q = asked(&mut r);
            let (got, want) = (evaluate(&mut s, &q, true), reference(&mut s, &q));
            if !gave_up(&want) && !as_the_reference(&want, &got, false) {
                wrong.push(format!(
                    "seed {seed} query {i}\n  {q}\n  {:?}",
                    differ(&want, &got, EXACT)
                ));
            }
        }
        if wrong.len() > 5 {
            break;
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n\n"));
}

/// Many rows iterated one in another are evaluated each alone in the end: the rows they go back to are one filter for all that are
/// beneath the same row, not made again for each.
#[test]
fn the_rows_gone_back_to_are_not_made_again_for_each_row_alone() {
    let q = "EVALUATE ROW(\"a\", SUMX(CROSSJOIN(VALUES(Cal[Date]), VALUES(Sales[Prod])), SUMX(VALUES(Sales[Tag]), \
        SUMX(FILTER(VALUES(Cal[Month]), NOT(ISBLANK(Cal[Month]))), SUMX(ALLSELECTED(Cal[Date]), \
        CALCULATE(SUMX(ALLSELECTED(Cat), CALCULATE(DISTINCTCOUNT(Sales[Tag])))))))))";
    let d = several(&mut Rng(6_201_038), true);
    let mut s = session(&d);
    view_as_reader(&mut s, &d);
    let before = super::gone_through_alone();
    let (got, want) = (evaluate(&mut s, q, true), reference(&mut s, q));
    let after = super::gone_through_alone();
    assert!(
        as_the_reference(&want, &got, false),
        "{:?}",
        differ(&want, &got, EXACT)
    );
    let (asked, made) = (after.0 - before.0, after.1 - before.1);
    assert!(made > 0 && made < asked / 2, "{made} made for {asked}");
    // (nor is each of the rows iterated asked for alone: most have what another has around it)
    let n = "EVALUATE ROW(\"n\", COUNTROWS(VALUES(Cal[Date])) * COUNTROWS(VALUES(Cal[Date])) * COUNTROWS(VALUES(Sales[Prod])) \
        * COUNTROWS(VALUES(Sales[Tag])) * COUNTROWS(FILTER(VALUES(Cal[Month]), NOT(ISBLANK(Cal[Month])))))";
    let n = evaluate(&mut s, n, true).unwrap()["results"][0]["rows"][0]["[n]"]
        .as_f64()
        .unwrap();
    assert!((asked as f64) < n, "{asked} asked for {n} rows");
}

/// Rows of columns of several tables are no list the plan holds; `ALLSELECTED` of another column asks nothing of them, and each row is
/// not asked for alone.
#[test]
fn rows_of_several_tables_are_not_asked_one_by_one_for_another_column() {
    let q = "EVALUATE ADDCOLUMNS(VALUES(Prod[Price]), \"a\", SUMX(CROSSJOIN(VALUES(Sales[Prod]), VALUES(Cat[Rank])), \
        SUMX(CROSSJOIN(VALUES(Sales[Ship]), VALUES(Plans[Month])), \
        CALCULATE(CALCULATE(MAX(Sales[Amount]), ALLSELECTED(Prod[Id]))))))";
    let mut s = session(&several(&mut Rng(6_202_002), false));
    let _ = single_hits();
    let (got, why) = by_blocks(&mut s, q);
    let alone = single_hits();
    let want = reference(&mut s, q);
    assert!(
        as_the_reference(&want, &got, false),
        "{:?}",
        differ(&want, &got, EXACT)
    );
    assert!(why.is_none() && alone.is_empty(), "{why:?} {alone:?}");
}

/// A filter on several columns at once: pairs and triples of columns of one table or of several, listed or kept by a measure.
fn together(r: &mut Draw) -> String {
    let (g, k) = two_groups(r);
    let n = r.below(2);
    match r.below(8) {
        0 | 1 => format!(
            "FILTER(CROSSJOIN(VALUES({g}), VALUES({k})), MOD(LEN({g} & \"\") + LEN({k} & \"\"), 2) = {n})"
        ),
        2 => format!("TOPN(4, SUMMARIZE(Sales, {g}, {k}), [Units], DESC, {g}, ASC, {k}, ASC)"),
        3 => "TREATAS({(1, 2021), (2, 2020), (3, 2021), (2, 2021)}, Prod[Id], Cal[Year])".into(),
        4 => "TREATAS({(1, 2021, 1), (2, 2021, 2), (1, 2020, 12), (3, 2020, 4), (2, 2020, 12)}, Prod[Id], Cal[Year], Cal[Month])".into(),
        5 => "TREATAS({(2021, 1), (2021, 2), (2020, 12), (2020, 3)}, Cal[Year], Cal[Month])".into(),
        6 => "FILTER(SUMMARIZE(Sales, Prod[Cat], Cal[Year], Cal[Month]), [Units] > 2)".into(),
        _ => format!("FILTER(SUMMARIZE(Sales, {g}, {k}), [Units] > {})", n + 1),
    }
}

/// What `ALLSELECTED` of a table or of columns gives where such a filter is around (G1487), by the columns of the filter and by others.
fn gone_back_under_pairs(r: &mut Draw) -> String {
    let pairs = together(r);
    gone_back_under(pairs, r)
}

/// The same under a table given as a filter, which filters the tables that its rows lead to (G1489).
fn gone_back_under_rows(r: &mut Draw) -> String {
    let n = r.below(3);
    let rows = match r.below(5) {
        0 => format!("FILTER(Sales, Sales[Tag] = {n})"),
        1 => format!("FILTER(Sales, [Units] > {n})"),
        2 => format!("FILTER(Prod, Prod[Id] > {n})"),
        _ => format!("FILTER(Sales, Sales[Qty] > {n})"),
    };
    gone_back_under(rows, r)
}

fn gone_back_under(pairs: String, r: &mut Draw) -> String {
    let v = value(r);
    let named: Vec<&str> = ["Prod[Id]", "Prod[Cat]", "Cal[Year]", "Cal[Month]", "Sales[Tag]"]
        .into_iter()
        .filter(|c| pairs.contains(c))
        .collect();
    let (g, k) = match named.as_slice() {
        [a, b, ..] if r.chance(70) => (*a, *b),
        _ => two_groups(r),
    };
    let of = match r.chance(60) {
        true => r.pick::<&str>(&["Cal", "Prod", "Cal", "Sales"]).to_string(),
        false => r
            .pick::<&str>(&[g, k, "Cal[Year], Cal[Month]", "Cal[Date]", "Prod[Id]"])
            .to_string(),
    };
    let x = match r.below(9) {
        0 => format!("COUNTROWS(ALLSELECTED({of}))"),
        1 | 2 => format!(
            "CALCULATE({v}, FILTER(ALLSELECTED(Cal), Cal[Date] <= {}))",
            r.pick::<&str>(&["MAX(Cal[Date])", "MAX(Sales[Date])"])
        ),
        3 => format!("SUMX(ALLSELECTED({of}), CALCULATE({v}))"),
        4 => {
            let with = r
                .pick::<&str>(&[
                    "ALL(Prod)",
                    "REMOVEFILTERS(Cal[Month])",
                    "Cal[Year] = 2021",
                    "ALLSELECTED(Prod)",
                    "ALL(Cal)",
                    "Prod[Id] = 2",
                    "ALL()",
                    "KEEPFILTERS(Prod[Id] < 3)",
                    "USERELATIONSHIP(Sales[Ship], Cal[Date])",
                ])
                .to_string();
            format!("CALCULATE({v}, ALLSELECTED({of}), {with})")
        }
        5 => format!("DIVIDE({v}, CALCULATE({v}, ALLSELECTED({of})))"),
        6 => format!("SUMX(VALUES({k}), CALCULATE({v}, ALLSELECTED({of})))"),
        _ => format!("CALCULATE({v}, ALLSELECTED({of}))"),
    };
    let (define, x) = match r.chance(40) {
        true => (format!("DEFINE MEASURE Sales[Gone] = {x} "), "[Gone]".to_string()),
        false => (String::new(), x),
    };
    let slicer = match r.chance(20) {
        true => ", TREATAS({1, 2}, Prod[Id])",
        false => "",
    };
    let asked = match r.below(8) {
        0 | 1 => format!("SUMMARIZECOLUMNS({g}, {pairs}{slicer}, \"a\", {x})"),
        2 => format!("SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL({g}, \"s\"), {k}, {pairs}, \"a\", {x})"),
        3 => format!("CALCULATETABLE(ADDCOLUMNS(VALUES({g}), \"a\", {x}), {pairs})"),
        4 => format!("CALCULATETABLE(ROW(\"a\", {x}), {pairs}{slicer})"),
        5 => format!("CALCULATETABLE(SUMMARIZECOLUMNS({g}, \"a\", {x}), {pairs})"),
        _ => format!("SUMMARIZECOLUMNS({g}, {k}, {pairs}{slicer}, \"a\", {x})"),
    };
    format!("{define}EVALUATE {asked}")
}

const UNDER_PAIRS: &[Family] = &[("ALLSELECTED under pairs", gone_back_under_pairs)];

#[test]
fn what_allselected_leaves_of_pairs_is_as_the_general_evaluator() {
    compared(|r| several(r, false), UNDER_PAIRS);
}

#[test]
fn what_allselected_leaves_of_pairs_held_to_roles_is_as_the_general_evaluator() {
    compared(|r| several(r, true), UNDER_PAIRS);
}

#[test]
fn what_allselected_leaves_of_pairs_is_alike_by_the_engine_as_it_is() {
    alike_as_it_is(gone_back_under_pairs);
}

const UNDER_ROWS: &[Family] = &[("ALLSELECTED under a table", gone_back_under_rows)];

#[test]
fn what_allselected_leaves_of_a_table_is_as_the_general_evaluator() {
    compared(|r| several(r, false), UNDER_ROWS);
}

#[test]
fn what_allselected_leaves_of_a_table_held_to_roles_is_as_the_general_evaluator() {
    compared(|r| several(r, true), UNDER_ROWS);
}

#[test]
fn what_allselected_leaves_of_a_table_is_alike_by_the_engine_as_it_is() {
    alike_as_it_is(gone_back_under_rows);
}

/// What is taken away of filters given to a query: several on one table, pairs, a table (G1501, G1489), by any way to take a filter away.
fn taken_from_filters(r: &mut Draw) -> String {
    let (g, k) = two_groups(r);
    let mut given: Vec<String> = Vec::new();
    match r.below(6) {
        0..=2 => {
            let of = [
                "TREATAS({2021}, Cal[Year])",
                "TREATAS({1, 2, 12}, Cal[Month])",
                "TREATAS({2020, 2021}, Cal[Year])",
                "FILTER(VALUES(Cal[Month]), Cal[Month] > 2)",
                "TREATAS({(2021, 1), (2021, 2), (2020, 12)}, Cal[Year], Cal[Month])",
            ];
            given.push(r.pick::<&str>(&of[..2]).to_string());
            given.push(r.pick::<&str>(&of[2..]).to_string());
        }
        3 => given.extend(
            [
                "TREATAS({1, 2}, Sales[Tag])",
                "FILTER(VALUES(Sales[Qty]), Sales[Qty] > 1)",
            ]
            .map(String::from),
        ),
        4 => given.push(together(r)),
        _ => given.push(
            r.pick::<&str>(&["FILTER(Sales, Sales[Qty] > 1)", "FILTER(Cal, Cal[Month] > 2)"])
                .to_string(),
        ),
    }
    if r.chance(40) {
        given.push("TREATAS({1, 2, 3}, Prod[Id])".into());
    }
    let v = value(r);
    let of = r
        .pick::<&str>(&[
            g,
            k,
            "Cal[Year]",
            "Cal[Month]",
            "Cal",
            "Prod",
            "Sales[Tag]",
            "Sales",
            "Prod[Cat]",
        ])
        .to_string();
    let x = match r.below(8) {
        0 => format!("CALCULATE({v}, ALLEXCEPT(Cal, Cal[Year]))"),
        1 => format!("CALCULATE({v}, Cal[Year] = 2020)"),
        2 => format!("SUMX(VALUES({k}), CALCULATE({v}, ALL({of})))"),
        3 => format!("COUNTROWS(CALCULATETABLE(VALUES({k}), ALL({of})))"),
        4 => format!("DIVIDE({v}, CALCULATE({v}, REMOVEFILTERS({of})))"),
        5 => format!("SUMX(ALL({k}), CALCULATE({v}))"),
        6 => format!("CALCULATE({v}, ALLSELECTED({of}))"),
        _ => format!("CALCULATE({v}, ALL({of}))"),
    };
    let given = given.join(", ");
    let asked = match r.below(6) {
        0 | 1 => format!("SUMMARIZECOLUMNS({g}, {given}, \"v\", {v}, \"a\", {x})"),
        2 => format!("SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL({g}, \"s\"), {k}, {given}, \"a\", {x})"),
        3 => format!("SUMMARIZECOLUMNS({given}, \"a\", {x})"),
        4 => format!("TOPN(3, SUMMARIZECOLUMNS({g}, {given}, \"a\", {x}), [a], DESC, {g}, ASC)"),
        _ => format!("SUMMARIZECOLUMNS({g}, {k}, {given}, \"v\", {v}, \"a\", {x})"),
    };
    format!("EVALUATE {asked}")
}

const TAKEN: &[Family] = &[("taken from filters given", taken_from_filters)];

#[test]
fn what_is_taken_from_filters_given_is_as_the_general_evaluator() {
    compared(|r| several(r, false), TAKEN);
}

#[test]
fn what_is_taken_from_filters_given_held_to_roles_is_as_the_general_evaluator() {
    compared(|r| several(r, true), TAKEN);
}

#[test]
fn what_is_taken_from_filters_given_is_alike_by_the_engine_as_it_is() {
    alike_as_it_is(taken_from_filters);
}

/// G1489: under sales kept by a filter on their table, the days selected in a cell are those of the sales kept of its land, and the
/// cells are the lands and years of these sales: the same counts written over the sales themselves, which name no day.
#[test]
fn the_days_selected_under_sales_are_those_of_the_sales_of_the_row() {
    let mut s = Session::new();
    let path = format!("{}/tests/documented/shop.bim", env!("CARGO_MANIFEST_DIR"));
    s.execute("file.open", &json!({"path": path})).unwrap();
    for holds in [
        "Sales[Qty] > 1",
        "Sales[Qty] = 1",
        "Sales[Amt] > 50",
        "MOD(Sales[SK], 2) = 1",
        "MOD(Sales[SK], 3) = 1",
        "Sales[IK] < 4",
    ] {
        let kept =
            |more: &str| format!("FILTER(ALL(Sales), {holds} && NOT ISBLANK(RELATED(Town[Land])){more})");
        let land = kept(" && RELATED(Town[Land]) = MAX(Town[Land])");
        let q = format!(
            "EVALUATE FILTER(SUMMARIZECOLUMNS(Town[Land], Cal[Year], FILTER(Sales, {holds}), \
             \"n\", COUNTROWS(ALLSELECTED(Cal)), \"k\", COUNTROWS(SUMMARIZE({land}, Sales[Day]))), NOT ISBLANK(Town[Land]))"
        );
        let there = format!(
            "EVALUATE ROW(\"n\", COUNTROWS(SUMMARIZE({}, Town[Land], Cal[Year])))",
            kept("")
        );
        for ask in [
            (|s: &mut Session, q: &str| by_blocks(s, q).0) as fn(&mut Session, &str) -> Answer,
            |s, q| evaluate(s, q, true),
            |s, q| reference(s, q),
        ] {
            let got = rows(&ask(&mut s, &q).unwrap());
            assert!(got.iter().all(|row| alike(&row[2], &row[3])), "{q}\n  {got:?}");
            let cells = rows(&ask(&mut s, &there).unwrap());
            assert!(alike(&cells[0][0], &json!(got.len())), "{q}\n  {got:?} {cells:?}");
        }
    }
}

/// G1487: the same sums written otherwise, the pairs as a condition on the rows of the sales: what `ALLSELECTED` of the dates, or of
/// the towns, leaves of pairs of a land and a year are the pairs of the land, or of the year, and no row of another.
#[test]
fn pairs_left_whole_give_the_sum_of_their_own_rows() {
    let mut s = Session::new();
    let path = format!("{}/tests/documented/shop.bim", env!("CARGO_MANIFEST_DIR"));
    s.execute("file.open", &json!({"path": path})).unwrap();
    let all: Vec<(&str, i64)> = ["FR", "DE", "NO"]
        .iter()
        .flat_map(|l| [2007, 2008, 2009].map(|y| (*l, y)))
        .collect();
    let mut r = Rng(0x1487);
    for _ in 0..24 {
        let kept: Vec<String> = (all.iter())
            .filter(|_| r.chance(50))
            .map(|(l, y)| format!("(\"{l}\", {y})"))
            .collect();
        if kept.is_empty() {
            continue;
        }
        let pairs = format!("{{{}}}", kept.join(", "));
        let of = |own: &str| {
            format!(
                "SUMX(FILTER(ALL(Sales), {own} && (RELATED(Town[Land]), RELATED(Cal[Year])) IN {pairs}), Sales[Amt])"
            )
        };
        let (land, year, until) = (
            of("RELATED(Town[Land]) = MAX(Town[Land])"),
            of("RELATED(Cal[Year]) = MAX(Cal[Year])"),
            of("RELATED(Town[Land]) = MAX(Town[Land]) && Sales[Day] <= MAX(Cal[Date])"),
        );
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(Town[Land], Cal[Year], TREATAS({pairs}, Town[Land], Cal[Year]), \"t\", [Total], \
             \"c\", CALCULATE([Total], ALLSELECTED(Cal)), \"l\", CALCULATE([Total], ALLSELECTED(Town)), \"u\", CALCULATE([Total], FILTER(ALLSELECTED(Cal), Cal[Date] <= MAX(Cal[Date]))), \
             \"rc\", {land}, \"rl\", {year}, \"ru\", {until})"
        );
        for got in [
            by_blocks(&mut s, &q).0,
            evaluate(&mut s, &q, true),
            reference(&mut s, &q),
        ] {
            for row in rows(&got.unwrap()).iter().filter(|row| !row[2].is_null()) {
                assert!((3..6).all(|i| alike(&row[i], &row[i + 3])), "{q}\n  {row:?}");
            }
        }
    }
}
