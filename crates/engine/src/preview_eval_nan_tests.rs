//! Sorts over numbers holding NaN: DAX's `=` and `<` take NaN as equal to every number, which is
//! no order, so a sort by them could panic or answer by where the rows were. Every sort places
//! NaN before the numbers: the same rows in another order give the same answer.

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::store::ColData;
use super::once_tests::Rng;
use super::storage_tests::evaluate;
use crate::Session;

const ROWS: i64 = 90;

/// The number of the row `id`: NaN, blanks, infinities, numbers of both signs and ties.
fn number(id: i64) -> Option<f64> {
    match id % 9 {
        4 => Some(f64::NAN),
        7 if id % 2 == 0 => None,
        _ if id == 11 => Some(f64::INFINITY),
        _ if id == 12 => Some(f64::NEG_INFINITY),
        _ => Some((id * 151 % 47) as f64 - 20.0),
    }
}

/// `T` with its rows shuffled: `Id`, `X` ([`number`]), `Name` (a text of its own per row).
fn table(r: &mut Rng) -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Nan"})),
        (
            "table.add",
            json!({"name": "T", "partition": {"source_type": "m", "expression": "#table({}, {})"}}),
        ),
        (
            "column.add",
            json!({"table": "T", "name": "Id", "data_type": "int64"}),
        ),
        (
            "column.add",
            json!({"table": "T", "name": "X", "data_type": "double"}),
        ),
        (
            "column.add",
            json!({"table": "T", "name": "Name", "data_type": "string"}),
        ),
    ] {
        s.execute(id, &p).unwrap();
    }
    let mut ids: Vec<i64> = (0..ROWS).collect();
    for i in (1..ids.len()).rev() {
        ids.swap(i, r.below(i as u64 + 1) as usize);
    }
    let col = |f: &dyn Fn(i64) -> CellValue| {
        ColData::from_stored(ids.iter().map(|i| f(*i)).collect::<Vec<_>>()).unwrap()
    };
    let columns = vec![
        ("Id".to_string(), col(&CellValue::Int)),
        (
            "X".to_string(),
            col(&|i| number(i).map_or(CellValue::Null, CellValue::Real)),
        ),
        ("Name".to_string(), col(&|i| CellValue::Text(format!("n{i:02}")))),
    ];
    super::super::inject_table(&s, "T", ids.len(), columns);
    s
}

/// The rows' ids by `X` ascending as `CONCATENATEX` orders them: NaN, then the numbers (a blank
/// is 0), ties by id.
fn ordered() -> Vec<i64> {
    let mut ids: Vec<i64> = (0..ROWS).collect();
    ids.sort_by(|a, b| {
        let (x, y) = (number(*a).unwrap_or(0.0), number(*b).unwrap_or(0.0));
        (!x.is_nan(), x)
            .partial_cmp(&(!y.is_nan(), y))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.cmp(b))
    });
    ids
}

fn joined(ids: impl Iterator<Item = i64>) -> Value {
    json!(ids.map(|i| i.to_string()).collect::<Vec<_>>().join(","))
}

#[test]
fn sorts_over_nan_answer_the_same_whatever_the_order_of_the_rows() {
    let mut r = Rng(0x246);
    let ids = "CONCATENATEX({}, T[Id], \",\", T[Id])";
    let of = |t: &str| ids.replace("{}", t);
    let exprs = [
        "CONCATENATEX(T, T[Id], \",\", T[X], ASC, T[Id], ASC)".to_string(),
        "CONCATENATEX(T, T[Id], \",\", T[X] + 0, DESC, T[Id], ASC)".to_string(),
        of("TOPN(25, T, T[X], ASC, T[Id], ASC)"),
        of("TOPN(25, T, T[X], DESC, T[Id], ASC)"),
        of("TOPN(25, T, T[X] * 2, ASC, T[Id], ASC)"),
        of("TOPN(12, VALUES(T[Id]), CALCULATE(SUM(T[X])), DESC, T[Id], ASC)"),
        of("TOPNSKIP(20, 15, T, T[X], ASC, T[Id], ASC)"),
        of("WINDOW(1, ABS, 30, ABS, SUMMARIZE(T, T[Id], T[X]), ORDERBY(T[X], ASC, T[Id], ASC))"),
        of("WINDOW(1, ABS, 30, ABS, SUMMARIZE(T, T[Id], T[X]), ORDERBY(T[X], DESC, T[Id], ASC))"),
        "CONCATENATEX(T, RANKX(ALL(T), T[X],, ASC, DENSE), \",\", T[Id])".to_string(),
        "CONCATENATEX(T, RANKX(ALL(T), T[X] + 0,, DESC, SKIP), \",\", T[Id])".to_string(),
        "MEDIAN(T[X])".to_string(),
        "MEDIANX(T, T[X] + 0)".to_string(),
        "MEDIANX(FILTER(T, T[Id] < 71), T[X])".to_string(),
        "PERCENTILE.INC(T[X], 0.8)".to_string(),
        "PERCENTILEX.EXC(T, T[X] + 0, 0.7)".to_string(),
        "MINX(T, T[X] + 0)".to_string(),
        "MAXX(T, T[X] + 0)".to_string(),
        "MAXX(FILTER(T, T[X] <> 1), T[X])".to_string(),
        "MIN(T[X])".to_string(),
        "MAX(T[X])".to_string(),
    ];
    let mut first: Vec<Option<Value>> = vec![None; exprs.len() + 1];
    for round in 0..6 {
        let mut s = table(&mut r);
        for storage in [false, true] {
            s.execute("dax.clear_cache", &json!({})).unwrap();
            for (e, first) in exprs.iter().zip(&mut first) {
                let q = format!("EVALUATE ROW(\"v\", {e})");
                let out =
                    evaluate(&mut s, &q, storage).unwrap_or_else(|x| panic!("{storage} {round} {q}: {x}"));
                let got = out["results"][0]["rows"][0]["[v]"].clone();
                let want = first.get_or_insert_with(|| got.clone());
                assert_eq!(&got, want, "storage engine {storage}, rows {round}: {q}");
            }
            let q = "EVALUATE SELECTCOLUMNS(T, \"i\", T[Id], \"x\", T[X]) ORDER BY [x] DESC, [i]";
            let got = evaluate(&mut s, q, storage).unwrap()["results"][0]["rows"].clone();
            let want = first[exprs.len()].get_or_insert_with(|| got.clone());
            assert_eq!(&got, want, "storage engine {storage}, rows {round}: {q}");
        }
    }
    let sorted = ordered();
    assert_eq!(first[0], Some(joined(sorted.iter().copied())), "NaN first");
    let mut low: Vec<i64> = ordered()
        .into_iter()
        .filter(|i| number(*i).is_some_and(f64::is_nan))
        .collect();
    low.truncate(25);
    let top = first[2].as_ref().and_then(Value::as_str).unwrap();
    for i in low {
        assert!(top.split(',').any(|x| x == i.to_string()), "{i} is among {top}");
    }
}

/// The same for a visual: its sort, a top N filter, its own medians and largest values, a
/// measure's, and a visual calculation's walk.
#[test]
fn a_visual_over_nan_shows_the_same_rows_whatever_their_order() {
    let mut r = Rng(0x247);
    let run = |s: &mut Session, id: &str, p: Value| -> Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    };
    // the visual calculation's order: NaN, the numbers under 0, a number the visual shows as blank
    // (its own NaN, an infinity), the others; a row without a number is not in the visual
    let mut walked: Vec<i64> = (0..ROWS).filter(|i| number(*i).is_some()).collect();
    let place = |i: &i64| match number(*i).filter(|x| x.is_finite()) {
        Some(x) if x > 15.0 => (0, 0),
        Some(x) => (if x < 0.0 { 1 } else { 3 }, x as i64),
        None => (2, 0),
    };
    walked.sort_by_key(|i| (place(i), *i));
    let mut first: Option<Vec<Value>> = None;
    for round in 0..6 {
        let mut s = table(&mut r);
        run(&mut s, "report.new", json!({}));
        run(&mut s, "page.add", json!({"display_name": "Main"}));
        for (name, m) in [
            ("Largest", "MAXX(T, T[X] * 1)"),
            ("Smallest", "MINX(T, T[X] * 1)"),
            ("Middle", "MEDIAN(T[X])"),
        ] {
            run(
                &mut s,
                "measure.add",
                json!({"table": "T", "name": name, "expression": m}),
            );
        }
        let add = |s: &mut Session, fields: &[&str]| -> String {
            let fields: Vec<Value> = fields
                .iter()
                .map(|f| json!({"role": "Values", "field": f}))
                .collect();
            let p = json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300,
                           "height": 200, "fields": fields});
            run(s, "visual.add", p)["visual"].as_str().unwrap().to_string()
        };
        let card = add(
            &mut s,
            &["Median(T[X])", "Max(T[X])", "[Largest]", "[Smallest]", "[Middle]"],
        );
        // (without the infinities, shown as blank like NaN)
        let finite = add(&mut s, &["[Largest]", "[Smallest]", "[Middle]"]);
        run(
            &mut s,
            "visual.filter",
            json!({"page": "Main", "visual": finite, "field": "T[Id]", "not_in": [11, 12]}),
        );
        let by = add(&mut s, &["T[Name]", "Sum(T[X])"]);
        run(
            &mut s,
            "visual.set_sort",
            json!({"page": "Main", "visual": by, "field": "Sum(T[X])", "direction": "asc"}),
        );
        let top = add(&mut s, &["T[Name]", "Sum(T[X])"]);
        run(
            &mut s,
            "visual.filter",
            json!({"page": "Main", "visual": top, "field": "T[Name]", "top": 20, "by": "Sum(T[X])"}),
        );
        let walk = add(&mut s, &["T[Name]", "Sum(T[X])"]);
        for (name, dax) in [
            (
                "Up",
                "ROWNUMBER(ORDERBY(IF([Sum of X] > 15, 10 ^ 400 - 10 ^ 400, [Sum of X]), ASC, [Name], ASC))",
            ),
            ("Rank", "RANK(DENSE, ORDERBY([Sum of X], DESC))"),
            ("Most", "MAXX(ROWS, [Sum of X])"),
        ] {
            run(
                &mut s,
                "visual.calculation.add",
                json!({"page": "Main", "visual": walk, "name": name, "expression": dax}),
            );
        }
        for by_row in [false, true] {
            s.execute("dax.clear_cache", &json!({})).unwrap();
            crate::preview::set_row_by_row_first(by_row);
            let got: Vec<Value> = [&card, &finite, &by, &top, &walk]
                .iter()
                .map(|v| {
                    let p = json!({"page": "Main", "visual": v, "limit": 1000});
                    let d = run(&mut s, "visual.rows", p)["data"].clone();
                    assert_eq!(d["status"], "ok", "{d}");
                    json!([d["rows"], d["totals"]])
                })
                .collect();
            crate::preview::set_row_by_row_first(false);
            for row in got[4][0].as_array().unwrap() {
                let id: i64 = row[0].as_str().unwrap()[1..].parse().unwrap();
                let at = walked.iter().position(|i| *i == id).unwrap() + 1;
                assert_eq!(row[2].as_f64(), Some(at as f64), "rows {round}: {row}");
            }
            let want = first.get_or_insert_with(|| got.clone());
            for (g, w) in got.iter().zip(want.iter()) {
                assert_eq!(g, w, "rows {round}, row by row {by_row}");
            }
        }
    }
}

/// Values of two types compared by an ordered `CONCATENATEX` are an error, blanks among them or
/// not, never a sort that fails.
#[test]
fn an_order_by_values_of_two_types_is_an_error() {
    let mut r = Rng(0x248);
    let by = "SWITCH(MOD(T[Id], 5), 0, \"a\" & T[Id], 1, BLANK(), 2, -T[Id], T[Id])";
    for _ in 0..6 {
        let mut s = table(&mut r);
        for q in [
            format!("EVALUATE ROW(\"v\", CONCATENATEX(T, T[Id], \",\", {by}))"),
            format!("EVALUATE ROW(\"v\", CONCATENATEX(T, T[Id], \",\", INT(T[Id] / 45), DESC, {by}))"),
        ] {
            for storage in [false, true] {
                let e = evaluate(&mut s, &q, storage).unwrap_err();
                assert!(
                    e.contains("cannot compare a text value with a number"),
                    "{q}: {e}"
                );
            }
        }
        // the two types never compared: an order
        let q = "EVALUATE ROW(\"v\", CONCATENATEX(T, T[Id], \",\", MOD(T[Id], 2), ASC, \
                 IF(MOD(T[Id], 2) = 0, \"a\" & (100 + T[Id]), T[Id])))";
        let want = joined((0..ROWS).step_by(2).chain((1..ROWS).step_by(2)));
        for storage in [false, true] {
            let out = evaluate(&mut s, q, storage).unwrap();
            assert_eq!(out["results"][0]["rows"][0]["[v]"], want);
        }
    }
}

/// `IN` takes NaN as `=` does, equal to every number and to no blank, whether the list is written in place or read from a
/// table, of one column or of two.
#[test]
fn a_list_holds_nan_wherever_it_is_read_from() {
    let mut s = table(&mut Rng(0x249));
    let nan = (0..ROWS).filter(|id| number(*id).is_some_and(f64::is_nan));
    let listed: Vec<i64> = nan
        .chain((0..ROWS).filter(|id| number(*id) == Some(3.0)))
        .collect();
    let want = json!(listed.len());
    assert!(listed.iter().any(|id| number(*id) == Some(3.0)));
    let all = json!((0..ROWS).filter(|id| number(*id).is_some()).count());
    for (q, want) in [
        ("COUNTROWS(FILTER(T, T[X] IN {3}))", &want),
        ("VAR L = {3} RETURN COUNTROWS(FILTER(T, T[X] IN L))", &want),
        (
            "VAR L = {(3, 1)} RETURN COUNTROWS(FILTER(T, (T[X], 1) IN L))",
            &want,
        ),
        (
            "COUNTROWS(FILTER(T, T[X] IN SELECTCOLUMNS(FILTER(T, T[Id] = 4), \"x\", T[X])))",
            &all,
        ),
    ] {
        let q = format!("EVALUATE ROW(\"v\", {q})");
        let by_evaluator = {
            let _evaluator = super::batch::by_evaluator();
            evaluate(&mut s, &q, true).unwrap()
        };
        assert_eq!(&by_evaluator["results"][0]["rows"][0]["[v]"], want, "{q}");
        let (plan, left) = super::batch::by_plan(|| evaluate(&mut s, &q, true).unwrap());
        assert_eq!(&plan["results"][0]["rows"][0]["[v]"], want, "by blocks, {q}");
        assert_eq!(left, None, "{q}");
    }
}
