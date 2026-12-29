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
        let path = format!("{}/tests/documented/{model}.bim", env!("CARGO_MANIFEST_DIR"));
        s.execute("file.open", &json!({"path": path})).unwrap();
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

/// What Power BI Desktop 2.161.851.0 answered on 2026-12-28 to the questions of docs/desktop-session.md on filters, windows,
/// blank members and roles.
#[test]
fn what_desktop_answered_is_answered_so_in_every_way() {
    ask("desktop.json");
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

/// The same questions of the engine as it is, whose ways are not the plan's. `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` ask more.
#[test]
fn what_desktop_settled_is_answered_alike_by_the_engine_as_it_is() {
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
            let q = asked_of_desktop(&mut r);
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
