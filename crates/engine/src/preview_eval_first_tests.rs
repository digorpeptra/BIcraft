//! The first rows of a table made without the others, and how many there are, against the whole table (G1078).
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use serde_json::{Value, json};

use super::batch::by_plan;
use super::first::{BY_VALUES, COUNTED, FURTHER};
use super::same_tests::{Draw, fresh, hiding, inject, plain, run, several, steps, var, view, wider};
use super::storage_fuzz::Rng;
use crate::{Session, SnapshotLimits};

/// Tables on each model.
const TABLES: u64 = 8;

/// The data of each visual of the page, `rows` rows of each, by the plan by blocks; `first`: the first rows alone where these
/// can be told.
fn shown(s: &mut Session, rows: usize, first: bool) -> Vec<Value> {
    let limits = SnapshotLimits {
        data_rows_per_visual: rows,
        data_budget_ms: 600_000,
        ..SnapshotLimits::default()
    };
    super::super::set_first_rows((!first).then_some(false));
    // (nothing kept of what was shown before)
    fresh(s);
    let snap = by_plan(|| s.snapshot_with(&limits)).0;
    super::super::set_first_rows(None);
    let visuals = snap["report"]["pages"][0]["visuals"].as_array().cloned();
    let data = visuals.unwrap_or_default().into_iter();
    data.map(|v| json!([v["name"], v["data"]])).collect()
}

/// A table of columns of one table or several, and of values that are blank without a row, or not, or read other rows.
fn table(r: &mut Draw) -> Vec<String> {
    let mut fields: Vec<String> = Vec::new();
    for _ in 0..2 + r.below(2) {
        let f = match r.chance(60) {
            true => r.group(),
            false => r.pick::<&str>(&[
                "Sales[Date]",
                "Sales[Qty]",
                "Sales[Tag]",
                "Prod[Id]",
                "Prod[Name]",
                "Cal[Date]",
            ]),
        };
        fields.push(f.to_string());
    }
    for _ in 0..1 + r.below(2) {
        fields.push(
            r.pick::<&str>(&[
                "Sum(Sales[Qty])",
                "Sum(Sales[Amount])",
                "Avg(Sales[Weight])",
                "Count(Sales[Tag])",
                "Max(Sales[Qty])",
                "[Units]",
                "[Amt]",
                "[Lines]",
                "[Lines]",
                "[Buyers]",
                "[Always]",
            ])
            .to_string(),
        );
    }
    let mut seen: Vec<String> = Vec::new();
    fields.retain(|f| {
        !seen.contains(f) && {
            seen.push(f.clone());
            true
        }
    });
    fields
}

/// The first rows of a table, and how many it has, are those of the whole table, whatever its order, its filters, the members
/// that a role hides and the rows that lead to several members.
#[test]
fn the_first_rows_of_a_visual_are_those_of_the_whole() {
    let models = var("BICRAFT_FUZZ_CASES", 240).div_ceil(TABLES);
    let start = var("BICRAFT_FUZZ_SEED", 0x1078_0001);
    let (counted, further) = (
        COUNTED.with(std::cell::Cell::get),
        FURTHER.with(std::cell::Cell::get),
    );
    let (mut compared, mut capped, mut wrong) = (0usize, 0usize, Vec::new());
    for m in 0..models {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let d = match seed % 5 {
            0 | 1 => plain(&mut r),
            2 => wider(&mut r),
            3 => hiding(&mut r),
            _ => several(&mut r, seed % 2 == 0),
        };
        let mut s = Session::new();
        for (id, p) in steps(&d, false) {
            run(&mut s, id, p);
        }
        run(&mut s, "report.new", json!({}));
        let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
        let mut r = Draw::of(r, &d);
        let mut asked = Vec::new();
        for k in 0..TABLES {
            // (a filter on the days reaches the plans, whose months it must not hide)
            let days = k == 0 && seed % 5 == 4;
            let fields = match days {
                true => ["Plans[Month]", "Cal[Date]", "Count(Sales[Tag])", "[Amt]"]
                    .map(String::from)
                    .to_vec(),
                false => table(&mut r),
            };
            let list: Vec<Value> = fields
                .iter()
                .map(|f| json!({"role": "Values", "field": f}))
                .collect();
            let v = run(
                &mut s,
                "visual.add",
                json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list}),
            )["visual"]
                .clone();
            let mut then = Vec::new();
            if days || r.chance(60) {
                let field = match days {
                    true => "Cal[Date]".to_string(),
                    false => r.pick(&fields).clone(),
                };
                then.push((
                    "visual.set_sort",
                    json!({"field": field, "direction": r.pick::<&str>(&["asc", "desc"])}),
                ));
            }
            if r.chance(30) {
                let n = r.below(4);
                then.push((
                    "visual.filter",
                    json!({"field": "Sales[Qty]", "op": ">", "value": n}),
                ));
            }
            for (id, p) in &mut then {
                p["page"] = json!(page);
                p["visual"] = v.clone();
                run(&mut s, id, p.clone());
            }
            asked.push((v, format!("{fields:?} {then:?}")));
        }
        inject(&s, &d);
        for secured in [false, true] {
            view(&mut s, &d, secured);
            let rows = 1 + r.below(9) as usize;
            let (whole, first) = (shown(&mut s, rows, false), shown(&mut s, rows, true));
            assert_eq!(whole.len(), first.len());
            // (fewer combinations than some tables have are evaluated at once: these have the same first rows, and more than those)
            let cap = 5 + r.below(60) as usize;
            super::set_candidates_cap(Some(cap));
            let past = shown(&mut s, rows, true);
            super::set_candidates_cap(None);
            for (whole, past) in whole.iter().zip(&past) {
                let (all, some) = (&whole[1], &past[1]);
                let what = asked
                    .iter()
                    .find(|(v, _)| *v == whole[0])
                    .map_or("", |(_, w)| w.as_str());
                // (a value there without a row is walked past the cap, and lacks some members: G1079)
                if all["status"] != "ok" || some["status"] != "ok" || what.contains("[Always]") {
                    continue;
                }
                capped += usize::from(some["total_rows"].is_null());
                let total = all["total_rows"].as_u64();
                let told = match some["total_rows"].is_null() {
                    true => some["total_rows_over"].as_u64() < total,
                    false => some["total_rows"].as_u64() == total,
                };
                if all["rows"] != some["rows"] || all["truncated"] != some["truncated"] || !told {
                    wrong.push(format!(
                        "seed {seed}, {rows} rows, {cap} at once: {what:?}\n  whole {all}\n  first {some}"
                    ));
                }
            }
            for (whole, first) in whole.iter().zip(&first) {
                compared += usize::from(whole[1]["status"] == "ok");
                if whole != first {
                    let what = asked
                        .iter()
                        .find(|(v, _)| *v == whole[0])
                        .map(|(_, w)| w.as_str());
                    let cut = |v: &Value| v[1].to_string().chars().take(900).collect::<String>();
                    wrong.push(format!(
                        "seed {seed}, model {}, {rows} rows, secured {secured}: {what:?}\n  whole {}\n  first {}",
                        seed % 5,
                        cut(whole),
                        cut(first)
                    ));
                }
            }
        }
    }
    let counted = COUNTED.with(std::cell::Cell::get) - counted;
    let further = FURTHER.with(std::cell::Cell::get) - further;
    println!(
        "{compared} compared, {counted} by their first rows, {further} times by further values, {capped} past the cap"
    );
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(5)].join("\n")
    );
    assert!(
        counted > 0 && further > 0 && capped > 0,
        "{counted} by their first rows, {further} times by further values"
    );
}

/// A table of more rows than are evaluated at once is told from others without the numbers of all its combinations, which took the
/// place of the sums kept for the other visuals: twice the time after each edit, at 10 M rows.
#[test]
fn a_table_past_what_is_evaluated_at_once_is_not_counted_whole() {
    let d = super::same_tests::wider_of_rows(&mut Rng(1_078), 2_000);
    let mut s = Session::new();
    for (id, p) in steps(&d, false) {
        run(&mut s, id, p);
    }
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    let list = [
        "Cal[Date]",
        "Prod[Name]",
        "Sales[Amount]",
        "Sales[Weight]",
        "Sales[Qty]",
        "[Lines]",
    ];
    let list: Vec<Value> = list
        .iter()
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list}),
    );
    inject(&s, &d);
    let counted = || super::held::COUNTED_ALL.with(std::cell::Cell::get);
    let whole = shown(&mut s, 5, false).remove(0)[1].clone();
    let total = whole["total_rows"].as_u64().unwrap_or(0) as usize;
    assert!(
        total > 1_800,
        "nearly each row has a combination of its own: {whole}"
    );
    for (cap, all) in [(total * 2, true), (total / 2, false), (total / 8, false)] {
        super::set_candidates_cap(Some(cap));
        let before = counted();
        let first = shown(&mut s, 5, true).remove(0)[1].clone();
        super::set_candidates_cap(None);
        assert_eq!(first["rows"], whole["rows"], "{cap} at once");
        assert_eq!(
            first["total_rows"].as_u64(),
            all.then_some(total as u64),
            "{cap} at once"
        );
        assert_eq!(counted() > before, all, "{cap} at once");
    }
}

/// A table by a column of a dimension, then columns of the facts themselves, is listed by the first values of the dimension's, though
/// these filter the facts: each of its rows is one of theirs. It was listed whole, 10 M rows for the first ones.
#[test]
fn a_table_of_the_facts_own_columns_is_listed_by_its_first_values() {
    let d = super::same_tests::wider_of_rows(&mut Rng(1_078), 2_000);
    let mut s = Session::new();
    for (id, p) in steps(&d, false) {
        run(&mut s, id, p);
    }
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    let list = ["Cal[Date]", "Sales[Amount]", "Sales[Weight]", "[Lines]"];
    let list: Vec<Value> = list
        .iter()
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list}),
    );
    inject(&s, &d);
    let by_values = || BY_VALUES.with(std::cell::Cell::get);
    let whole = shown(&mut s, 40, false);
    let before = by_values();
    assert_eq!(shown(&mut s, 40, true), whole);
    assert!(by_values() > before, "listed whole");
}
