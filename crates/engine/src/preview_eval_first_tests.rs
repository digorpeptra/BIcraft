//! The first rows of a table made without the others, and how many there are, against the whole table (G1078).
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use bicraft_data::CellValue;
use serde_json::{Value, json};

use super::super::some_ranks::{LOOKED, ORDERED};
use super::batch::by_plan;
use super::first::{ASKED, BY_VALUES, COUNTED, FURTHER, NARROWED, WALKED};
use super::same_tests::{Draw, Few, fresh, hiding, inject, plain, run, several, steps, var, view, wider};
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
                "[Or none]",
                "[One]",
                "[Nobody]",
                "[By row]",
                "[Mean by row]",
                "[Kept]",
                "[Ratio]",
                "[Of all]",
                "[Word]",
                "[Year before]",
                "[Since]",
                "[To date]",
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

/// Values that are there without a row, besides `[Always]`, and values made row by row, under a condition, of others.
const THERE: [(&str, &str); 12] = [
    ("By row", "SUMX(Sales, Sales[Qty] * 1.5)"),
    ("Mean by row", "AVERAGEX(Sales, Sales[Qty] * 2 - 1)"),
    ("Kept", "IF([Units] > 3, [Units])"),
    ("Ratio", "DIVIDE(SUMX(Sales, Sales[Qty] * 2), [Lines])"),
    ("Of all", "DIVIDE([Units], CALCULATE([Units], ALL(Prod)))"),
    ("Word", "IF([Units] > 3, \"high\", \"low\")"),
    ("Or none", "SUM(Sales[Qty]) + 0"),
    ("One", "1"),
    ("Year before", "CALCULATE([Units], SAMEPERIODLASTYEAR(Cal[Date]))"),
    (
        "Since",
        "[Units] - CALCULATE([Units], DATEADD(Cal[Date], -1, MONTH))",
    ),
    ("To date", "TOTALMTD([Amt], Cal[Date])"),
    ("Nobody", "ISBLANK([Units])"),
];

/// Columns sorted by another that has the same value for several of theirs: these tie.
const TIED: [(&str, &str, &str); 5] = [
    ("Sales", "Tag", "Paid"),
    ("Sales", "Amount", "Qty"),
    ("Prod", "Name", "Cat"),
    ("Prod", "Id", "Name"),
    ("Cal", "Date", "Month"),
];

/// The rows `offset..` of the visual `v` of `page`, and the file its export writes, by the plan by blocks.
fn read(s: &mut Session, page: &Value, v: &Value, offset: u64) -> [Value; 2] {
    let window = json!({"page": page, "visual": v, "offset": offset, "limit": 7});
    let file = json!({"page": page, "visual": v, "format": "csv"});
    [("visual.rows", window), ("visual.export_data", file)].map(|(id, p)| {
        fresh(s);
        let read = || super::query::without_time_budget(|| s.execute(id, &p));
        match by_plan(read).0 {
            // (refused past the cap, and shown without its filters)
            Ok(a) if a["data"]["filters_ignored"] == true => json!(["unfiltered"]),
            Ok(a) if id == "visual.rows" => json!([a["data"]["status"], a["data"]["rows"]]),
            Ok(a) => json!(["ok", a["data"], a["truncated"]]),
            Err(_) => json!(["refused"]),
        }
    })
}

/// The first rows of a table, and how many it has, are those of the whole table, whatever its order, its filters, the members
/// that a role hides and the rows that lead to several members.
#[test]
fn the_first_rows_of_a_visual_are_those_of_the_whole() {
    the_same(var("BICRAFT_FUZZ_SEED", 0x1078_0001), (false, false));
}

/// The same where columns are sorted by others whose values repeat: rows of equal places come in one order, whichever way
/// they are made.
#[test]
fn rows_of_equal_places_come_in_one_order() {
    the_same(var("BICRAFT_FUZZ_SEED", 0x1148_0001), (true, false));
}

/// The same sorted by two or three fields, values and columns in any order (G159).
#[test]
fn rows_sorted_by_several_fields_are_those_of_the_whole() {
    the_same(var("BICRAFT_FUZZ_SEED", 0x0159_0001), (false, true));
    the_same(var("BICRAFT_FUZZ_SEED", 0x0159_1001), (true, true));
}

/// Compares the tables of models drawn from `start` on, their first rows made alone, their pages and their exports past what is
/// evaluated at once, with the whole tables; `tied`: columns are sorted by [`TIED`]; `by_several`: the tables by several fields.
fn the_same(start: u64, (tied, by_several): (bool, bool)) {
    let models = var("BICRAFT_FUZZ_CASES", 240).div_ceil(TABLES);
    let (counted, further) = (
        COUNTED.with(std::cell::Cell::get),
        FURTHER.with(std::cell::Cell::get),
    );
    let (mut compared, mut capped, mut files, mut wrong) = (0usize, 0usize, 0usize, Vec::new());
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
        for (name, dax) in THERE {
            run(
                &mut s,
                "measure.add",
                json!({"table": "Sales", "name": name, "expression": dax}),
            );
        }
        for (table, name, by) in TIED.iter().filter(|_| tied) {
            run(
                &mut s,
                "column.set",
                json!({"table": table, "name": name, "sort_by_column": by}),
            );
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
            if by_several && !days {
                let mut by: Vec<Value> = Vec::new();
                for _ in 0..2 + r.below(2) {
                    let (field, to) = (
                        r.pick(&fields).clone(),
                        r.pick::<&str>(&["asc", "desc"]).to_string(),
                    );
                    if by.iter().all(|b| b["field"] != json!(field)) {
                        by.push(json!({"field": field, "direction": to}));
                    }
                }
                let mut first = by.remove(0);
                first["then"] = json!(by);
                then.push(("visual.set_sort", first));
            } else if days || r.chance(60) {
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
                // (a question refused past the cap is shown without its filters, and says so: G1109)
                let unfiltered = some["filters_ignored"] == true;
                if all["status"] != "ok" || some["status"] != "ok" || unfiltered {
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
            // (a page further down and the file of an export, of one of the tables)
            if let Some((v, what)) = asked.get(r.below(TABLES) as usize) {
                let offset = r.below(30);
                let whole = read(&mut s, &json!(page), v, offset);
                super::set_candidates_cap(Some(cap));
                let past = read(&mut s, &json!(page), v, offset);
                super::set_candidates_cap(None);
                // (the page again, cut from the first rows made alone)
                super::super::set_near_rows(Some(offset as usize + 7 + r.below(5) as usize));
                let near = read(&mut s, &json!(page), v, offset);
                super::super::set_near_rows(None);
                let pages = whole.iter().zip(&past).chain(whole.iter().zip(&near));
                for (whole, past) in pages {
                    if whole[0] != "ok" || past[0] != "ok" {
                        continue;
                    }
                    files += 1;
                    if whole != past {
                        let cut = |v: &Value| v.to_string().chars().take(600).collect::<String>();
                        wrong.push(format!(
                            "seed {seed}, from {offset}, {cap} at once, secured {secured}: {what:?}\n  whole {}\n  past  {}",
                            cut(whole),
                            cut(past)
                        ));
                    }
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
        "{compared} compared, {counted} by their first rows, {further} times by further values, {capped} past the cap, {files} pages and files"
    );
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(var("BICRAFT_FUZZ_FAILURES", 5) as usize)].join("\n")
    );
    assert!(
        counted > 0 && further > 0 && capped > 0 && files > 0,
        "{counted} by their first rows, {further} times by further values"
    );
}

/// A value that is there without a row shows the products that the sales a filter leaves have none of, and the blank one: past what
/// is evaluated at once, where relationships filter both ways, the table had the products of these sales alone (G1079).
#[test]
fn a_value_there_without_a_row_keeps_every_member_past_the_cap() {
    let mut d = Few::new();
    for (id, name) in [(1, "a"), (2, "b"), (3, "never sold")] {
        d.row(
            "Prod",
            &[("Id", CellValue::Int(id)), ("Name", CellValue::Text(name.into()))],
        );
    }
    for (prod, tag, qty) in [(1, "x", 4), (2, "y", 1), (9, "z", 1)] {
        let cells = [
            ("Prod", CellValue::Int(prod)),
            ("Tag", CellValue::Text(tag.into())),
            ("Qty", CellValue::Int(qty)),
        ];
        d.row("Sales", &cells);
    }
    // (the products are filtered by their sales; nobody reads by the role)
    d.secure(&["TRUE()"]);
    let d = d.0;
    let mut s = Session::new();
    for (id, p) in steps(&d, false) {
        run(&mut s, id, p);
    }
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    let list = ["Prod[Name]", "Cal[Year]", "Sales[Tag]", "[Always]"];
    let list: Vec<Value> = list
        .iter()
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list}),
    )["visual"]
        .clone();
    run(
        &mut s,
        "visual.filter",
        json!({"page": page, "visual": v, "field": "Sales[Qty]", "op": ">", "value": 2}),
    );
    inject(&s, &d);
    let whole = shown(&mut s, 9, false).remove(0)[1]["rows"].clone();
    assert_eq!(
        whole,
        json!([
            [null, null, "x", 0],
            ["a", null, "x", 1],
            ["b", null, "x", 0],
            ["never sold", null, "x", 0]
        ])
    );
    super::set_candidates_cap(Some(2));
    let past = shown(&mut s, 9, true).remove(0)[1]["rows"].clone();
    super::set_candidates_cap(None);
    assert_eq!(past, whole);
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

/// Values of the shop ([`shop`]): the last reads the rows of every product too.
const SHOWN: [(&str, &str); 7] = [
    ("Units", "SUM(Sales[Qty])"),
    ("By row", "SUMX(Sales, Sales[Qty] * 1.5)"),
    ("Mean", "AVERAGEX(Sales, Sales[Weight] * 2)"),
    ("Kept", "IF([Units] > 3, [Units])"),
    ("Ratio", "DIVIDE([By row], COUNTROWS(Sales))"),
    ("Buys", "DISTINCTCOUNT(Sales[Qty])"),
    ("Of all", "DIVIDE([Units], CALCULATE([Units], ALL(Prod)))"),
];

/// The sales of days and products, which filter each other through them where `both`, and tables of each of [`SHOWN`] by a day, by a
/// product: their columns and value.
fn shop(both: bool) -> (Session, Vec<String>) {
    shop_of(both, false)
}

/// [`shop`]; `several`: a sale leads to each of the products of its number, two of most.
fn shop_of(both: bool, several: bool) -> (Session, Vec<String>) {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let list = |n: usize, f: &dyn Fn(usize) -> String| (0..n).map(f).collect::<Vec<_>>().join(", ");
    // (days and products without a sale, sales of a day and of products that are not there, products of one name)
    for (name, of, rows) in [
        (
            "Sales",
            "Day = Int64.Type, Product = Int64.Type, Weight = number, Qty = Int64.Type, Tip = nullable Int64.Type",
            list(2_000, &|i| {
                format!(
                    "{{{}, {}, {}.5, {}, {}}}",
                    i * 31 % 97,
                    i * 7 % 53,
                    i * 13 % 1_009,
                    i % 6,
                    ["null", "4", "null"][i % 3]
                )
            }),
        ),
        (
            "Cal",
            "Day = Int64.Type, Week = Int64.Type",
            list(100, &|i| format!("{{{}, {}}}", i + 1, i / 7)),
        ),
        (
            "Prod",
            "Id = Int64.Type, Name = text, Shelf = Int64.Type",
            list(60, &|i| {
                let id = if several { i % 37 } else { 60 - i };
                let name = i * 11 % 41;
                format!("{{{id}, \"p{name}\", {}}}", name / 10)
            }),
        ),
    ] {
        let m = format!("#table(type table [{of}], {{{rows}}})");
        run(&mut s, "table.import", json!({"name": name, "m": m}));
    }
    for (from, to) in [("Sales[Day]", "Cal[Day]"), ("Sales[Product]", "Prod[Id]")] {
        let mut p = json!({"from": from, "to": to, "cross_filter": if both { "both" } else { "single" }});
        if several && to == "Prod[Id]" {
            p["to_cardinality"] = json!("many");
        }
        run(&mut s, "relationship.add", p);
    }
    for (name, dax) in SHOWN {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": dax}),
        );
    }
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    let mut asked = Vec::new();
    for (value, _) in SHOWN {
        let value = format!("[{value}]");
        for columns in [
            ["Cal[Day]", "Prod[Name]", "Sales[Weight]"],
            ["Prod[Name]", "Cal[Week]", "Cal[Day]"],
        ] {
            let list: Vec<Value> = columns
                .iter()
                .chain([&value.as_str()])
                .map(|f| json!({"role": "Values", "field": f}))
                .collect();
            let p = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list});
            run(&mut s, "visual.add", p);
            asked.push(format!("{columns:?} {value}"));
        }
    }
    (s, asked)
}

/// Where the days and the products filter each other through the facts, a table by both is listed by its first days too: the members
/// of the others are those of the whole table. All its combinations were listed at once, and there was no time for ten million.
#[test]
fn a_table_whose_dimensions_filter_each_other_is_listed_by_its_first_values() {
    listed_by_first_values(shop(true));
}

/// So is one through a relationship of several to several, whichever way it filters: its first column's values have the rows that
/// lead to them, and a row has each of its products. All its combinations were listed at once, and it was refused (G1176).
#[test]
fn a_table_whose_rows_lead_to_several_products_is_listed_by_its_first_values() {
    listed_by_first_values(shop_of(false, true));
    listed_by_first_values(shop_of(true, true));
}

fn listed_by_first_values((mut s, asked): (Session, Vec<String>)) {
    let by_values = || BY_VALUES.with(std::cell::Cell::get);
    for rows in [5, 90] {
        let whole = shown(&mut s, rows, false);
        let before = by_values();
        super::set_candidates_cap(Some(100));
        let first = shown(&mut s, rows, true);
        super::set_candidates_cap(None);
        assert_eq!(whole.len(), asked.len());
        for ((whole, first), what) in whole.iter().zip(&first).zip(&asked) {
            assert_eq!(whole[1]["status"], "ok", "{what}: {whole}");
            assert_eq!(first[1]["rows"], whole[1]["rows"], "{what}: {first}");
        }
        assert!(by_values() >= before + asked.len(), "listed whole");
    }
}

/// Values that each row of sales bounds from below, or from above, and some that none does, with whether the first groups are told
/// by these rows from the least and from the largest.
const BOUNDED: [(&str, &str, [bool; 2]); 9] = [
    ("Mean weight", "AVERAGE(Sales[Weight])", [true, true]),
    ("Weights", "SUM(Sales[Weight])", [true, true]),
    (
        "Worth",
        "SUMX(Sales, Sales[Weight] * (Sales[Qty] + 1))",
        [true, true],
    ),
    (
        "Rate",
        "VAR w = SUM(Sales[Weight]) RETURN DIVIDE(w - SUM(Sales[Qty]), w)",
        [true, true],
    ),
    (
        "Mean worth",
        "AVERAGEX(Sales, Sales[Weight] * Sales[Qty] - 7)",
        [true, true],
    ),
    // (some sales have none, and the largest is on many: the groups of as much are told apart by what orders them)
    ("Tips", "SUM(Sales[Tip])", [true, true]),
    // (a divisor is zero in some sales; numbers on both sides of zero)
    (
        "By piece",
        "DIVIDE(SUM(Sales[Weight]), SUM(Sales[Qty]))",
        [false, false],
    ),
    ("Left", "SUMX(Sales, Sales[Qty] - 3)", [false, false]),
    ("Count of sales", "COUNTROWS(Sales)", [false, true]),
];

/// From the least or the largest average, sum by row or ratio, a table past what is evaluated at once shows its first rows, those of the
/// whole table, from the groups of the rows of the least or the largest numbers alone. Every group was made, and the blank ones looked
/// for among as many, until the time was over (G1176).
#[test]
fn a_long_table_from_the_least_value_makes_the_groups_of_the_least_rows() {
    let near = || super::leading::near::NEAR.with(std::cell::Cell::get);
    for both in [false, true] {
        let (mut s, _) = shop(both);
        for (name, dax, _) in BOUNDED {
            let p = json!({"table": "Sales", "name": name, "expression": dax});
            run(&mut s, "measure.add", p);
        }
        let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
        s.report.as_mut().unwrap().pages[0].visuals.clear();
        for (name, _, told) in BOUNDED {
            for (direction, told) in ["asc", "desc"].into_iter().zip(told) {
                // (beside another value, a table of one that some rows lack shows rows without it)
                for beside in [None, Some("[Units]")] {
                    let value = format!("[{name}]");
                    let fields = ["Cal[Day]", "Prod[Name]", "Sales[Weight]", &value];
                    let list = fields.iter().copied().chain(beside);
                    let list: Vec<Value> = list.map(|f| json!({"role": "Values", "field": f})).collect();
                    let p = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list});
                    let v = run(&mut s, "visual.add", p)["visual"].clone();
                    let p = json!({"page": page, "visual": v, "field": value, "direction": direction});
                    run(&mut s, "visual.set_sort", p);
                    let whole = shown(&mut s, 7, false);
                    let before = near();
                    super::set_candidates_cap(Some(100));
                    let first = shown(&mut s, 7, true);
                    super::set_candidates_cap(None);
                    let what = format!("{name} {direction} beside {beside:?}, both ways: {both}");
                    assert_eq!(whole[0][1]["status"], "ok", "{what}: {}", whole[0]);
                    assert_eq!(first[0][1]["rows"], whole[0][1]["rows"], "{what}: {}", first[0]);
                    let told = told && !both && (beside.is_none() || name != "Tips");
                    if !both {
                        assert_eq!(near() > before, told, "{what}");
                    }
                    s.report.as_mut().unwrap().pages[0].visuals.clear();
                }
            }
        }
    }
}

/// From the largest sum or count, where the largest number is on many rows, with about a row for each group: the first rows, the pages
/// after them and their order are those of the whole table, which ties nearly everywhere. Every group was made (G1176). Three unlike models: of two
/// dimensions, of the facts' own columns with texts that are one, and of a first column nearly all of whose rows have one value.
#[test]
fn the_largest_sums_that_tie_are_those_of_the_whole_table() {
    let near = || super::leading::near::NEAR.with(std::cell::Cell::get);
    let (mut told, mut asked) = (0usize, 0usize);
    for seed in 0..var("BICRAFT_FUZZ_CASES", 36) {
        let mut r = Rng(var("BICRAFT_FUZZ_SEED", 0x1176_0001).wrapping_add(seed));
        let model = seed % 3;
        let n = 400 + r.below(1_200);
        let most = 1 + r.below(6);
        let (mut facts, mut days) = (Vec::new(), Vec::new());
        for i in 0..n {
            let tag = match model {
                2 if r.below(10) > 0 => "\"main\"".to_string(),
                _ => match r.below(30) {
                    0 => "null".to_string(),
                    k => format!("\"{}{}\"", if r.below(2) == 0 { "t" } else { "T" }, k % 23),
                },
            };
            let qty = match r.below(8) {
                0 if model > 0 => "null".to_string(),
                _ => (1 + r.below(most)).to_string(),
            };
            let (day, line) = (1 + r.below(90), if r.below(9) == 0 { r.below(n) } else { i });
            facts.push(format!("{{{day}, {tag}, {line}, {qty}, {}.25}}", 1 + r.below(3)));
        }
        for d in 0..80 {
            days.push(format!("{{{}, \"w{}\"}}", 80 - d, d * 7 % 12));
        }
        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "Ties"}));
        for (name, of, rows) in [
            (
                "Sales",
                "Day = Int64.Type, Tag = nullable text, Line = Int64.Type, Qty = nullable Int64.Type, Price = Currency.Type",
                facts,
            ),
            ("Cal", "Day = Int64.Type, Week = text", days),
        ] {
            let m = format!("#table(type table [{of}], {{{}}})", rows.join(", "));
            run(&mut s, "table.import", json!({"name": name, "m": m}));
        }
        run(
            &mut s,
            "relationship.add",
            json!({"from": "Sales[Day]", "to": "Cal[Day]"}),
        );
        for (name, dax) in [
            ("Units", "SUM(Sales[Qty])"),
            ("Spent", "SUM(Sales[Price])"),
            ("Lines", "COUNTROWS(Sales)"),
            ("Worth", "SUMX(Sales, Sales[Qty] * Sales[Price])"),
            ("Twice", "2 * SUM(Sales[Qty]) + COUNTROWS(Sales)"),
        ] {
            let p = json!({"table": "Sales", "name": name, "expression": dax});
            run(&mut s, "measure.add", p);
        }
        run(&mut s, "report.new", json!({}));
        let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
        for value in ["[Units]", "[Spent]", "[Lines]", "[Worth]", "[Twice]"] {
            let mut columns = match model {
                0 => vec!["Cal[Week]", "Cal[Day]", "Sales[Line]"],
                _ => vec!["Sales[Tag]", "Sales[Line]", "Sales[Day]"],
            };
            columns.rotate_left(r.below(3) as usize);
            let list: Vec<Value> = (columns.iter().chain([&value]))
                .map(|f| json!({"role": "Values", "field": f}))
                .collect();
            let p = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list});
            let v = run(&mut s, "visual.add", p)["visual"].clone();
            let p = json!({"page": page, "visual": v, "field": value, "direction": "desc"});
            run(&mut s, "visual.set_sort", p);
            let rows = 1 + r.below(40) as usize;
            let whole = shown(&mut s, rows, false);
            let before = near();
            super::set_candidates_cap(Some(100));
            let first = shown(&mut s, rows, true);
            super::set_candidates_cap(None);
            let what = format!("seed {seed}: {columns:?} {value}, {rows} rows");
            assert_eq!(whole[0][1]["status"], "ok", "{what}: {}", whole[0]);
            assert_eq!(first[0][1]["rows"], whole[0][1]["rows"], "{what}");
            (told, asked) = (told + usize::from(near() > before), asked + 1);
            s.report.as_mut().unwrap().pages[0].visuals.clear();
        }
    }
    println!("{told} of {asked} told by their rows");
    assert!(told > asked / 2, "{told} of {asked}");
}

/// A table past what is evaluated at once, sorted by a value beside a name that two products share: where it is the only value no row
/// lacks it, so that none is looked for in an order where these tie, and beside another every value is made. It was refused (G1114, G159).
#[test]
fn a_long_table_by_its_value_beside_names_that_tie_shows_its_first_rows() {
    let (mut s, _) = shop(false);
    let by = json!({"table": "Prod", "name": "Name", "sort_by_column": "Shelf"});
    run(&mut s, "column.set", by);
    let p = json!({"table": "Sales", "name": "Tips", "expression": "SUM(Sales[Tip])"});
    run(&mut s, "measure.add", p);
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    s.report.as_mut().unwrap().pages[0].visuals.clear();
    for (value, direction, beside) in [
        ("[Units]", "asc", None),
        ("[Units]", "desc", None),
        ("[Buys]", "asc", None),
        // (some rows have the other value alone)
        ("[Tips]", "asc", Some("[Units]")),
        ("[Tips]", "desc", Some("[Units]")),
    ] {
        let fields = ["Prod[Name]", "Cal[Day]", "Sales[Weight]", value];
        let list: Vec<Value> = (fields.iter().copied().chain(beside))
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        let p = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list});
        let v = run(&mut s, "visual.add", p)["visual"].clone();
        let p = json!({"page": page, "visual": v, "field": value, "direction": direction});
        run(&mut s, "visual.set_sort", p);
        let whole = shown(&mut s, 7, false);
        super::set_candidates_cap(Some(100));
        let first = shown(&mut s, 7, true);
        super::set_candidates_cap(None);
        assert_eq!(whole[0][1]["status"], "ok", "{value} {direction}: {}", whole[0]);
        assert_eq!(
            first[0][1]["rows"], whole[0][1]["rows"],
            "{value} {direction}: {}",
            first[0]
        );
        s.report.as_mut().unwrap().pages[0].visuals.clear();
    }
}

/// How many rows a table has is told without its values where one of them is there for each combination of the rows, or for those
/// that have a value in the one column aggregated, beside values of other rows too: its first rows are then made alone. A share, a
/// sum by row or a column with blanks had every row made (G1078).
#[test]
fn a_table_is_counted_beside_values_of_other_rows_and_blanks() {
    let (mut s, _) = shop(false);
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    s.report.as_mut().unwrap().pages[0].visuals.clear();
    let more = [
        ("Tips", "SUM(Sales[Tip])"),
        ("Tip by row", "SUMX(Sales, Sales[Tip] * 2)"),
        ("Rest", "DIVIDE([Units], CALCULATE([Units], ALL(Prod)), 0)"),
    ];
    for (name, dax) in more {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": dax}),
        );
    }
    let asked = [
        (&["[Units]", "[Of all]"][..], true),
        (&["[Of all]", "[Ratio]"], true),
        (&["[By row]"], true),
        (&["[Buys]", "[Kept]"], true),
        (&["[Tips]"], true),
        (&["Count(Sales[Tip])", "[Tips]"], true),
        // (which cells have a value is not told by the rows)
        (&["[Rest]"], false),
        (&["[Tips]", "[Of all]"], false),
        (&["[Tip by row]"], false),
        (&["[Kept]"], false),
        (&["[Of all]"], false),
    ];
    for (values, _) in &asked {
        let columns = ["Cal[Day]", "Prod[Name]", "Sales[Weight]"];
        let list = columns.iter().chain(*values);
        let list: Vec<Value> = list.map(|f| json!({"role": "Values", "field": f})).collect();
        let p = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list});
        run(&mut s, "visual.add", p);
    }
    let each = s.report.as_ref().unwrap().pages[0].visuals.clone();
    for (v, (what, told)) in each.into_iter().zip(asked) {
        s.report.as_mut().unwrap().pages[0].visuals = vec![v];
        let whole = shown(&mut s, 5, false);
        let before = COUNTED.with(std::cell::Cell::get);
        let first = shown(&mut s, 5, true);
        let counted = COUNTED.with(std::cell::Cell::get) - before;
        assert_eq!(whole[0][1]["status"], "ok", "{what:?}: {}", whole[0]);
        assert_eq!(first, whole, "{what:?}");
        assert_eq!(counted, usize::from(told), "{what:?}");
    }
}

/// Values of other days than those of their cell, on sales of 40 products over a year and a half.
const MOVED: [(&str, &str); 9] = [
    ("Units", "SUM(Sales[Qty])"),
    ("Last year", "CALCULATE([Units], SAMEPERIODLASTYEAR(Cal[Date]))"),
    ("Change", "[Units] - [Last year]"),
    ("Growth", "DIVIDE([Units] - [Last year], [Last year])"),
    (
        "Month before",
        "CALCULATE([Units], DATEADD(Cal[Date], -1, MONTH))",
    ),
    ("To date", "TOTALMTD([Units], Cal[Date])"),
    // (a day is read by each of those after it in its year, of which few are asked for at a time)
    ("Year to date", "TOTALYTD([Units], Cal[Date])"),
    (
        "Dear last year",
        "CALCULATE([Units], SAMEPERIODLASTYEAR(Cal[Date]), Sales[Line] > 0)",
    ),
    ("Both", "[Last year] + [Month before]"),
];

/// A report over the sales that [`MOVED`] are of.
fn years() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Years"}));
    let list = |n: usize, f: &dyn Fn(usize) -> String| (0..n).map(f).collect::<Vec<_>>().join(", ");
    // (days without a sale, sales of a day and of products that are not there)
    for (name, of, rows) in [
        (
            "Sales",
            "Day = date, Product = Int64.Type, Weight = Int64.Type, Qty = Int64.Type, Line = Int64.Type",
            list(900, &|i| {
                let day = i * 331 % 610;
                format!(
                    "{{Date.AddDays(#date(2022, 1, 1), {day}), {}, {}, {}, {}}}",
                    i * 7 % 43,
                    i * 13 % 5,
                    i % 6,
                    i % 4
                )
            }),
        ),
        (
            "Cal",
            "Date = date, Month = Int64.Type, Year = Int64.Type",
            list(600, &|i| {
                let day = format!("Date.AddDays(#date(2022, 1, 1), {i})");
                format!("{{{day}, Date.Month({day}), Date.Year({day})}}")
            }),
        ),
        (
            "Prod",
            "Id = Int64.Type, Name = text",
            list(40, &|i| format!("{{{}, \"p{}\"}}", 40 - i, i * 11 % 41)),
        ),
    ] {
        let m = format!("#table(type table [{of}], {{{rows}}})");
        run(&mut s, "table.import", json!({"name": name, "m": m}));
    }
    for (from, to) in [("Sales[Day]", "Cal[Date]"), ("Sales[Product]", "Prod[Id]")] {
        run(&mut s, "relationship.add", json!({"from": from, "to": to}));
    }
    for (name, dax) in MOVED {
        let p = json!({"table": "Sales", "name": name, "expression": dax});
        run(&mut s, "measure.add", p);
    }
    run(&mut s, "report.new", json!({}));
    s
}

/// A table past what is evaluated at once whose value is last year's, or of any days that the cell's are moved to, shows its first
/// rows: those of the whole table, a day without a sale of its own among them. It was refused (G1176).
#[test]
fn a_long_table_of_last_years_values_shows_its_first_rows() {
    let mut s = years();
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    let mut asked = Vec::new();
    for (value, _) in &MOVED[1..] {
        for (columns, sorted, from) in [
            (&["Cal[Date]", "Prod[Name]", "Sales[Weight]"][..], None, None),
            (&["Cal[Date]", "Prod[Name]"], Some("desc"), None),
            (
                &["Prod[Name]", "Cal[Year]", "Cal[Month]", "Sales[Qty]"],
                None,
                Some(2023),
            ),
            (&["Sales[Weight]", "Cal[Date]"], None, None),
        ] {
            let list: Vec<Value> = columns
                .iter()
                .map(|c| c.to_string())
                .chain([format!("[{value}]")])
                .map(|f| json!({"role": "Values", "field": f}))
                .collect();
            let p = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list});
            let v = run(&mut s, "visual.add", p)["visual"].clone();
            if let Some(direction) = sorted {
                let p = json!({"page": page, "visual": v, "field": columns[0], "direction": direction});
                run(&mut s, "visual.set_sort", p);
            }
            if let Some(year) = from {
                let p = json!({"page": page, "visual": v, "field": "Cal[Year]", "op": ">=", "value": year});
                run(&mut s, "visual.filter", p);
            }
            asked.push(format!("{columns:?} {value} {sorted:?} {from:?}"));
        }
    }
    let by_values = || BY_VALUES.with(std::cell::Cell::get);
    for rows in [5, 90] {
        let whole = shown(&mut s, rows, false);
        let before = by_values();
        super::set_candidates_cap(Some(100));
        let first = shown(&mut s, rows, true);
        super::set_candidates_cap(None);
        assert_eq!(whole.len(), asked.len());
        for ((whole, first), what) in whole.iter().zip(&first).zip(&asked) {
            assert_eq!(whole[1]["status"], "ok", "{what}: {whole}");
            assert_eq!(first[1]["rows"], whole[1]["rows"], "{what}: {first}");
        }
        assert!(by_values() >= before + asked.len(), "listed whole");
    }
    // (a first year without a year before it has no rows to look at: the days that have are found at once)
    let all = s.report.as_ref().unwrap().pages[0].visuals.clone();
    s.report.as_mut().unwrap().pages[0].visuals.truncate(1);
    super::set_candidates_cap(Some(100));
    let further = FURTHER.with(std::cell::Cell::get);
    shown(&mut s, 5, true);
    let further = FURTHER.with(std::cell::Cell::get) - further;
    super::set_candidates_cap(None);
    assert!(further <= 1, "{further} times more days");
    s.report.as_mut().unwrap().pages[0].visuals = all;
    // (its first scroll makes some rows more, once: not a hundred thousand)
    let v = s.report.as_ref().unwrap().pages[0].visuals[0].name.clone();
    let window = |s: &mut Session, offset: usize| {
        let p = json!({"page": page, "visual": v, "offset": offset, "limit": 10});
        let read = || super::query::without_time_budget(|| s.execute("visual.rows", &p));
        by_plan(read).0.unwrap()["data"]["rows"].clone()
    };
    let whole = [5, 20].map(|at| window(&mut s, at));
    fresh(&mut s);
    super::set_candidates_cap(Some(100));
    super::super::set_near_rows(Some(30));
    let made = super::super::window_counters(&s).0;
    let near = [5, 20].map(|at| window(&mut s, at));
    super::super::set_near_rows(None);
    super::set_candidates_cap(None);
    assert_eq!(near, whole);
    assert_eq!(super::super::window_counters(&s).0 - made, 1);
}

/// The same where the value of other days is under a condition on a column that the table shows, which then has the value in each of
/// that column's rows, and where a filter reaches the calendar from a table of its own. Every combination was listed (G1176).
#[test]
fn other_days_beside_a_condition_on_a_shown_column_show_their_first_rows() {
    let mut s = years();
    for (name, dax) in [
        (
            "Third last year",
            "CALCULATE([Units], SAMEPERIODLASTYEAR(Cal[Date]), Sales[Weight] = 3)",
        ),
        (
            "Third or all",
            "[Units] - CALCULATE([Units], DATEADD(Cal[Date], -1, MONTH), Sales[Weight] = 3)",
        ),
    ] {
        let p = json!({"table": "Sales", "name": name, "expression": dax});
        run(&mut s, "measure.add", p);
    }
    let m = "#table(type table [Year = Int64.Type, Era = Int64.Type], {{2022, 1}, {2023, 2}})";
    run(&mut s, "table.import", json!({"name": "Eras", "m": m}));
    let p = json!({"from": "Cal[Year]", "to": "Eras[Year]"});
    run(&mut s, "relationship.add", p);
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    for (columns, value, era, told) in [
        (
            &["Cal[Date]", "Prod[Name]", "Sales[Weight]"][..],
            "[Third last year]",
            None,
            true,
        ),
        (
            &["Sales[Weight]", "Cal[Date]", "Prod[Name]"],
            "[Third last year]",
            None,
            true,
        ),
        (
            &["Cal[Date]", "Prod[Name]", "Sales[Weight]"],
            "[Third or all]",
            None,
            true,
        ),
        (
            &["Prod[Name]", "Cal[Month]", "Sales[Weight]"],
            "[Third or all]",
            None,
            true,
        ),
        // (two columns of the sales, or three: the pairs that there are)
        (
            &["Cal[Date]", "Sales[Qty]", "Sales[Weight]"],
            "[Third last year]",
            None,
            true,
        ),
        (
            &["Sales[Weight]", "Sales[Qty]", "Cal[Date]"],
            "[Third or all]",
            None,
            true,
        ),
        (
            &[
                "Sales[Line]",
                "Cal[Month]",
                "Sales[Weight]",
                "Prod[Name]",
                "Sales[Qty]",
            ],
            "[Third or all]",
            Some(2),
            true,
        ),
        (&["Cal[Date]", "Prod[Name]"], "[Month before]", Some(2), true),
        (
            &["Prod[Name]", "Cal[Date]", "Sales[Weight]"],
            "[Third or all]",
            Some(1),
            true,
        ),
    ] {
        let list: Vec<Value> = (columns.iter().chain([&value]))
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        let p = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list});
        let v = run(&mut s, "visual.add", p)["visual"].clone();
        if let Some(era) = era {
            let p = json!({"page": page, "visual": v, "field": "Eras[Era]", "op": "=", "value": era});
            run(&mut s, "visual.filter", p);
        }
        for rows in [5, 90] {
            let whole = shown(&mut s, rows, false).remove(0)[1].clone();
            let before = BY_VALUES.with(std::cell::Cell::get);
            super::set_candidates_cap(Some(100));
            let first = shown(&mut s, rows, true).remove(0)[1].clone();
            super::set_candidates_cap(None);
            let what = format!("{columns:?} {value} {era:?}, {rows} rows");
            assert_eq!(whole["status"], "ok", "{what}: {whole}");
            assert!(whole["rows"].as_array().is_some_and(|r| !r.is_empty()), "{what}");
            let listed = BY_VALUES.with(std::cell::Cell::get) > before;
            assert_eq!(listed, told, "{what}: {first}");
            if told {
                assert_eq!(first["rows"], whole["rows"], "{what}: {first}");
            }
        }
        s.report.as_mut().unwrap().pages[0].visuals.clear();
    }
    // (columns drawn, in any order, with another of the sales or two)
    let mut r = Rng(var("BICRAFT_FUZZ_SEED", 0x1176_0002));
    let mut told = 0;
    let cases = var("BICRAFT_FUZZ_CASES", 24);
    for _ in 0..cases {
        let mut columns = vec!["Sales[Weight]", "Cal[Date]"];
        for c in [
            "Sales[Qty]",
            "Sales[Line]",
            "Prod[Name]",
            "Cal[Month]",
            "Cal[Year]",
        ] {
            if r.below(2) == 0 {
                columns.push(c);
            }
        }
        let at = r.below(columns.len() as u64) as usize;
        columns.rotate_left(at);
        let value = ["[Third last year]", "[Third or all]"][r.below(2) as usize];
        let list: Vec<Value> = (columns.iter().chain([&value]))
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        let p = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list});
        run(&mut s, "visual.add", p);
        let rows = 1 + r.below(60) as usize;
        let whole = shown(&mut s, rows, false).remove(0)[1].clone();
        let before = BY_VALUES.with(std::cell::Cell::get);
        super::set_candidates_cap(Some(100));
        let first = shown(&mut s, rows, true).remove(0)[1].clone();
        super::set_candidates_cap(None);
        if BY_VALUES.with(std::cell::Cell::get) > before {
            told += 1;
            assert_eq!(first["rows"], whole["rows"], "{columns:?} {value}, {rows} rows");
        }
        s.report.as_mut().unwrap().pages[0].visuals.clear();
    }
    assert!(told > cases / 2, "{told} of {cases}");
}

/// A model that has a calculation group shows the first rows of a table that no item of it is under as one that has none: by its
/// columns, by its value, and by days. Every crossing of its columns was listed, and the table refused (G1114).
#[test]
fn a_calculation_group_elsewhere_leaves_the_first_rows_as_they_are() {
    let mut s = years();
    run(
        &mut s,
        "calculation_group.add",
        json!({"name": "Periods", "column": "Period"}),
    );
    for (name, dax) in [
        ("Current", "SELECTEDMEASURE()"),
        ("Double", "2 * SELECTEDMEASURE()"),
    ] {
        let p = json!({"group": "Periods", "name": name, "expression": dax});
        run(&mut s, "calculation_item.add", p);
    }
    let doubled = json!({"table": "Sales", "name": "Doubled", "expression": "CALCULATE([Units], Periods[Period] = \"Double\")"});
    run(&mut s, "measure.add", doubled);
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    let by_values = || BY_VALUES.with(std::cell::Cell::get);
    let near = || super::leading::near::NEAR.with(std::cell::Cell::get);
    let columns = ["Cal[Date]", "Prod[Name]", "Sales[Weight]"];
    for (value, sort, filter, told) in [
        ("[Units]", "Cal[Date]", false, true),
        ("[Last year]", "Cal[Date]", false, true),
        ("[Units]", "[Units]", false, true),
        // (under an item: its expression may be anything)
        ("[Doubled]", "Cal[Date]", false, false),
        ("[Units]", "Cal[Date]", true, false),
    ] {
        let list: Vec<Value> = (columns.iter().chain([&value]))
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        let p = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list});
        let v = run(&mut s, "visual.add", p)["visual"].clone();
        let p = json!({"page": page, "visual": v, "field": sort, "direction": "asc"});
        run(&mut s, "visual.set_sort", p);
        if filter {
            let p =
                json!({"page": page, "visual": v, "field": "Periods[Period]", "op": "=", "value": "Double"});
            run(&mut s, "visual.filter", p);
        }
        let whole = shown(&mut s, 7, false).remove(0)[1].clone();
        let before = by_values() + near();
        super::set_candidates_cap(Some(100));
        let first = shown(&mut s, 7, true).remove(0)[1].clone();
        super::set_candidates_cap(None);
        let what = format!("{value} by {sort}, filtered: {filter}");
        assert_eq!(whole["status"], "ok", "{what}: {whole}");
        assert_eq!(by_values() + near() > before, told, "{what}: {first}");
        if told {
            assert_eq!(first["rows"], whole["rows"], "{what}: {first}");
        }
        s.report.as_mut().unwrap().pages[0].visuals.clear();
    }
}

/// Sorted by two values, one from the least, beside another: past the groups that are held, those without a value there are found
/// with every value made, and the rows are those of the whole. It was refused (G159).
#[test]
fn a_long_table_by_two_values_beside_another_shows_its_first_rows() {
    let (mut s, _) = shop(false);
    let p = json!({"table": "Sales", "name": "Tips", "expression": "SUM(Sales[Tip])"});
    run(&mut s, "measure.add", p);
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    // (fewer groups than these are all counted and looked at)
    let few = std::sync::Arc::new(bicraft_env::seams::Draw::one("first::MAX_COUNTED", 50));
    let every = || super::first::EVERY_VALUE.with(std::cell::Cell::get);
    let before = every();
    for (values, then) in [
        (&["[Tips]", "[Units]"][..], true),
        (&["[Tips]", "[Units]", "[Buys]"], true),
        (&["[Tips]", "[Buys]"], false),
    ] {
        s.report.as_mut().unwrap().pages[0].visuals.clear();
        let columns = ["Cal[Day]", "Prod[Name]", "Sales[Weight]"];
        let list: Vec<Value> = (columns.iter().chain(values))
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        let p = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list});
        let v = run(&mut s, "visual.add", p)["visual"].clone();
        let mut p = json!({"page": page, "visual": v, "field": "[Tips]", "direction": "asc"});
        if then {
            p["then"] = json!([{"field": "[Units]", "direction": "desc"}]);
        }
        run(&mut s, "visual.set_sort", p);
        let whole = shown(&mut s, 7, false).remove(0)[1].clone();
        super::set_candidates_cap(Some(100));
        let first = || shown(&mut s, 7, true).remove(0)[1].clone();
        let first = bicraft_env::seams::with(Some(few.clone()), first);
        super::set_candidates_cap(None);
        assert_eq!(whole["status"], "ok", "{values:?}: {whole}");
        assert_eq!(first["rows"], whole["rows"], "{values:?}: {first}");
    }
    assert!(every() > before, "no value made at once");
}

/// A sum or an average made row by row, or under a condition, reads the rows of the first values alone, as a plain sum does: it read
/// every row of the facts.
#[test]
fn what_the_rows_of_a_cell_make_reads_those_of_the_first_values_alone() {
    let (mut s, asked) = shop(false);
    let each = s.report.as_ref().unwrap().pages[0].visuals.clone();
    for (v, what) in each.into_iter().zip(asked) {
        s.report.as_mut().unwrap().pages[0].visuals = vec![v];
        let whole = shown(&mut s, 5, false);
        let before = NARROWED.with(std::cell::Cell::get);
        super::set_candidates_cap(Some(100));
        let first = shown(&mut s, 5, true);
        super::set_candidates_cap(None);
        let narrowed = NARROWED.with(std::cell::Cell::get) > before;
        assert_eq!(first[0][1]["rows"], whole[0][1]["rows"], "{what}: {}", first[0]);
        assert!(narrowed, "{what}: every row is read");
    }
}

/// Notes in the notes' own table, nothing of whose columns was read yet: each text has its own place, and one of every ten rows shares
/// its number with the one before.
fn notes(rows: usize) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Notes"}));
    let list: Vec<String> = (0..rows)
        .map(|i| {
            let text = i * 7_919 % rows;
            let number = i - usize::from(i % 10 == 9);
            format!("{{{number}, {}, \"note {text:05}\", {}}}", i % 400, i % 7)
        })
        .collect();
    let m = format!(
        "#table(type table [Number = Int64.Type, Day = Int64.Type, Note = text, Qty = Int64.Type], {{{}}})",
        list.join(", ")
    );
    run(&mut s, "table.import", json!({"name": "Notes", "m": m}));
    for (name, dax) in [
        ("Total", "SUM(Notes[Qty])"),
        ("Mean", "AVERAGEX(Notes, Notes[Qty] * 2)"),
        ("Word", "IF([Total] > 3, \"high\", \"low\")"),
    ] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Notes", "name": name, "expression": dax}),
        );
    }
    run(&mut s, "report.new", json!({}));
    s
}

/// The first rows of a table of the rows themselves put in order the texts these rows hold, and those that come first where the text
/// is the first column, once: not every text of the table, which took longer than a visual may.
#[test]
fn the_first_rows_put_few_texts_in_order() {
    const ROWS: usize = 3_000;
    // (the last is there for every member, whether it has a row or not: G1176)
    for value in ["[Total]", "[Mean]", "[Word]"] {
        for (sort, direction) in [
            ("Notes[Number]", "asc"),
            ("Notes[Number]", "desc"),
            ("Notes[Note]", "asc"),
            ("Notes[Note]", "desc"),
        ] {
            let mut s = notes(ROWS);
            let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
            let list: Vec<Value> = ["Notes[Number]", "Notes[Day]", "Notes[Note]", value]
                .iter()
                .map(|f| json!({"role": "Values", "field": f}))
                .collect();
            let p = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list});
            let v = run(&mut s, "visual.add", p)["visual"].clone();
            let p = json!({"page": page, "visual": v, "field": sort, "direction": direction});
            run(&mut s, "visual.set_sort", p);
            let what = format!("{value} by {sort} {direction}");
            let counts = || {
                (
                    ORDERED.with(std::cell::Cell::get),
                    LOOKED.with(std::cell::Cell::get),
                )
            };
            super::set_candidates_cap(Some(500));
            let before = counts();
            let first = shown(&mut s, 5, true).remove(0)[1].clone();
            let after = counts();
            // (one row more is another question: a table refused for the time the first texts took finds them)
            let limits = SnapshotLimits {
                data_rows_per_visual: 6,
                data_budget_ms: 600_000,
                ..SnapshotLimits::default()
            };
            by_plan(|| s.snapshot_with(&limits));
            let again = counts();
            super::set_candidates_cap(None);
            let whole = shown(&mut s, 5, false).remove(0)[1].clone();
            assert_eq!(whole["status"], "ok", "{what}: {whole}");
            assert_eq!(first["rows"], whole["rows"], "{what}");
            // (every number is put in order, at little cost, and no column of texts)
            let by_text = sort == "Notes[Note]";
            let most = if by_text { ROWS / 2 } else { ROWS + ROWS / 2 };
            let ordered = after.0 - before.0;
            assert!(ordered < most, "{what}: {ordered} values put in order");
            let looked = (after.1 - before.1, again.1 - after.1);
            assert_eq!(looked, (usize::from(by_text), 0), "{what}: every text read");
        }
    }
}

/// The windows near the top of a long table are cut from its first rows, made once without the others, which only a window further
/// down asks for: the first scroll made every row, 13 s for a million rows of sixteen measures (G1078, G1114).
#[test]
fn the_first_scroll_of_a_long_table_does_not_make_every_row() {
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
        "[Lines]",
    ];
    let list: Vec<Value> = list
        .iter()
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let p = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list});
    let v = run(&mut s, "visual.add", p)["visual"].clone();
    inject(&s, &d);
    let window = |s: &mut Session, offset: usize| {
        let p = json!({"page": page, "visual": v, "offset": offset, "limit": 20});
        let read = || super::query::without_time_budget(|| s.execute("visual.rows", &p));
        by_plan(read).0.unwrap()["data"].clone()
    };
    let every: Vec<Value> = [0, 30, 60, 400].map(|at| window(&mut s, at)).to_vec();
    let total = every[0]["total_rows"].as_u64().unwrap();
    assert!(total > 1_000, "{}", every[0]);
    fresh(&mut s);
    super::super::set_near_rows(Some(80));
    let evaluated = |s: &Session| super::super::window_counters(s).0;
    let (made, asked) = (evaluated(&s), ASKED.with(std::cell::Cell::get));
    for (at, all) in [0, 30, 60].into_iter().zip(&every) {
        assert_eq!(window(&mut s, at), *all, "from {at}");
    }
    let asked = ASKED.with(std::cell::Cell::get) - asked;
    assert_eq!(evaluated(&s) - made, 1, "made once for the three");
    assert!((60..400).contains(&asked), "{asked} rows made of {total}");
    let far = window(&mut s, 400);
    super::super::set_near_rows(None);
    assert_eq!(far, every[3]);
    assert_eq!(evaluated(&s) - made, 2, "further down, every row");
}

/// A window far down a table whose result is not kept is made without the rows before it, wherever it is: these are counted, not
/// made. Each window made them all again, and there was none past row 1,000,000 (G850, G1068).
#[test]
fn a_window_far_down_does_not_make_the_rows_before_it() {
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
        "[Lines]",
    ];
    let list: Vec<Value> = list
        .iter()
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let p = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list});
    let v = run(&mut s, "visual.add", p)["visual"].clone();
    inject(&s, &d);
    let window = |s: &mut Session, offset: u64| {
        let p = json!({"page": page, "visual": v, "offset": offset, "limit": 20});
        let read = || super::query::without_time_budget(|| s.execute("visual.rows", &p));
        by_plan(read).0.unwrap()["data"].clone()
    };
    let total = window(&mut s, 0)["total_rows"].as_u64().unwrap();
    let places = [100, 900, total - 7, total + 5];
    let whole = places.map(|at| window(&mut s, at));
    fresh(&mut s);
    crate::visual_rows::set_keep_none(true);
    // (and past the last row that a table evaluated by itself reads)
    crate::visual_rows::set_caps(None, Some(500));
    // (the first one tells that the result is not kept)
    window(&mut s, 0);
    for (at, whole) in places.into_iter().zip(&whole) {
        let asked = ASKED.with(std::cell::Cell::get);
        let own = window(&mut s, at);
        let asked = ASKED.with(std::cell::Cell::get) - asked;
        for k in ["status", "rows", "total_rows", "truncated", "totals", "unread"] {
            assert_eq!(own[k], whole[k], "{k} from {at}");
        }
        assert!(asked <= 30, "{asked} rows made from {at} of {total}");
    }
    crate::visual_rows::set_caps(None, None);
    crate::visual_rows::set_keep_none(false);
}

/// The first rows that an export or an opened page asks for are made alone too, and it is told how many there are: the way to the
/// count stands before the evaluation of the whole, which another lot changed beside it (G1154).
#[test]
fn the_first_rows_asked_alone_are_counted_before_the_whole_is_made() {
    let d = super::same_tests::wider_of_rows(&mut Rng(1_078), 2_000);
    let mut s = Session::new();
    for (id, p) in steps(&d, false) {
        run(&mut s, id, p);
    }
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    let list = ["Cal[Date]", "Prod[Name]", "Sales[Qty]", "[Lines]"];
    let list: Vec<Value> = list
        .iter()
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let p = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list});
    run(&mut s, "visual.add", p);
    inject(&s, &d);
    let report = s.report.clone().unwrap();
    let v = report.pages[0].visuals[0].clone();
    let asked = |first: bool| {
        // (the whole is every row: an export evaluates its first ones alone, G1114)
        let limits = super::super::PreviewLimits {
            rows_per_visual: 5,
            top_rows: first,
            ..super::super::rls::unlimited(&s)
        };
        let model = s.model.as_ref().unwrap();
        let mut st = s.preview.acquire(&s);
        let mut ctx = super::super::Ctx {
            s: &s,
            st: &mut st,
            model,
            limits: &limits,
        };
        let q = super::super::Query {
            filters: &[],
            extra: &[],
            conditions: false,
        };
        let before = COUNTED.with(std::cell::Cell::get);
        let made = match first {
            true => by_plan(|| super::super::grid_of(&mut ctx, &v, &q)).0,
            false => by_plan(|| super::evaluate(&mut ctx, &v, &q, true)).0,
        };
        let Ok(made) = made else { panic!("no rows") };
        (made, COUNTED.with(std::cell::Cell::get) - before)
    };
    let ((whole, _), (first, counted)) = (asked(false), asked(true));
    assert_eq!(counted, 1, "made whole");
    assert!(
        matches!(first.total, super::super::Total::Counted(n) if n == whole.rows.len()),
        "{:?} of {}",
        first.total,
        whole.rows.len()
    );
}

/// A visual with little memory for its query: what is answered whole is answered by its first rows too, the same, for counting them
/// is only a way to do less (G1154).
#[test]
fn first_rows_that_have_no_room_to_be_counted_are_made_as_the_whole() {
    let d = super::same_tests::wider_of_rows(&mut Rng(1_078), 2_000);
    let mut s = Session::new();
    for (id, p) in steps(&d, false) {
        run(&mut s, id, p);
    }
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    for list in [
        &["Cal[Date]", "Prod[Name]", "Sales[Qty]", "[Lines]"][..],
        &["Sales[Qty]", "[Lines]"],
        &["Prod[Name]", "Sum(Sales[Amount])", "[Lines]"],
        &["Cal[Date]", "Sales[Amount]", "Sales[Weight]", "[Lines]"],
    ] {
        let list: Vec<Value> = list
            .iter()
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        let p = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list});
        run(&mut s, "visual.add", p);
    }
    inject(&s, &d);
    let (mut both, mut neither, mut wrong) = (0, 0, Vec::new());
    for kilobytes in (1u64..=40).chain([60, 80, 120, 200, 400, 1_000]) {
        run(&mut s, "dax.memory", json!({"query_budget": kilobytes << 10}));
        let whole = shown(&mut s, 5, false);
        // (past what is evaluated at once, the number of rows is told from some of them)
        for cap in [None, Some(400), Some(100)] {
            super::set_candidates_cap(cap);
            let first = shown(&mut s, 5, true);
            super::set_candidates_cap(None);
            for (i, (whole, first)) in whole.iter().zip(&first).enumerate() {
                let same = whole == first || cap.is_some() && whole[1]["rows"] == first[1]["rows"];
                match (whole[1]["status"] == "ok", first[1]["status"] == "ok") {
                    (true, false) => wrong.push(format!("{kilobytes} K, {cap:?}, visual {i}: {}", first[1])),
                    (true, true) if !same => {
                        wrong.push(format!("{kilobytes} K, visual {i}: {whole}\n{first}"))
                    }
                    (true, true) => both += 1,
                    _ => neither += 1,
                }
            }
        }
    }
    println!("{both} answered both ways, {neither} not as a whole");
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert!(both > 20 && neither > 5, "{both}, {neither}");
}

/// The first rows by a table that the facts reach through another, whose blank row several roles hide: they are, and are counted, as
/// the whole has them (G1154).
#[test]
fn first_rows_through_a_table_with_a_hidden_blank_row_are_those_of_the_whole() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Kinds"}));
    let sales: Vec<String> = (0..400)
        .map(|i| format!("{{{}, {}, {}}}", i * 7 % 13, i % 23, i % 5))
        .collect();
    // (products 10 to 12 are not there; kinds 3 and none are not either)
    let products: Vec<String> = (0..10)
        .map(|i| {
            format!(
                "{{{i}, {}, \"p{i}\"}}",
                if i % 5 == 4 {
                    "null".into()
                } else {
                    (i % 4).to_string()
                }
            )
        })
        .collect();
    let kinds = "{0, \"a\"}, {1, \"b\"}, {2, \"c\"}";
    for (name, of, rows) in [
        (
            "Sales",
            "Product = Int64.Type, Day = Int64.Type, Qty = Int64.Type",
            sales.join(", "),
        ),
        (
            "Product",
            "Key = Int64.Type, Kind = Int64.Type, Name = text",
            products.join(", "),
        ),
        ("Kind", "Key = Int64.Type, Name = text", kinds.to_string()),
    ] {
        let m = format!("#table(type table [{of}], {{{rows}}})");
        run(&mut s, "table.import", json!({"name": name, "m": m}));
    }
    for (from, to) in [("Sales[Product]", "Product[Key]"), ("Product[Kind]", "Kind[Key]")] {
        run(&mut s, "relationship.add", json!({"from": from, "to": to}));
    }
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Lines", "expression": "COUNTROWS(Sales)"}),
    );
    for (role, table, filter) in [
        ("P", "Product", "Product[Key] <> 3"),
        ("N", "Product", "Product[Name] <> BLANK()"),
        ("K", "Kind", "Kind[Name] <> \"b\""),
        ("S", "Sales", "Sales[Qty] > 0"),
        ("D", "Sales", "Sales[Day] <> 4"),
    ] {
        run(&mut s, "role.add", json!({"name": role}));
        run(
            &mut s,
            "role.set_filter",
            json!({"role": role, "table": table, "filter_expression": filter}),
        );
    }
    run(&mut s, "report.new", json!({}));
    for fields in [
        &["Kind[Name]", "Sales[Day]", "[Lines]"][..],
        &["Sales[Day]", "Kind[Name]", "Sum(Sales[Qty])", "[Lines]"],
        &["Product[Name]", "Sales[Day]", "[Lines]"],
        &["Kind[Name]", "Product[Name]", "Sales[Day]", "[Lines]"],
        &["Product[Kind]", "Sales[Qty]", "[Lines]"],
    ] {
        let fields: Vec<Value> = fields
            .iter()
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        run(
            &mut s,
            "visual.add",
            json!({"page": "Page 1", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields}),
        );
    }
    let counted = COUNTED.with(std::cell::Cell::get);
    let mut wrong = Vec::new();
    let names = ["P", "N", "K", "S", "D"];
    for set in 0..1u32 << names.len() {
        let roles: Vec<&str> = (0..names.len())
            .filter(|i| set >> i & 1 == 1)
            .map(|i| names[i])
            .collect();
        let held = if roles.is_empty() {
            Value::Null
        } else {
            json!(roles)
        };
        run(
            &mut s,
            "view.interact",
            json!({"action": "view_as", "roles": held}),
        );
        for rows in [1, 4, 9] {
            let (whole, first) = (shown(&mut s, rows, false), shown(&mut s, rows, true));
            for (i, (whole, first)) in whole.iter().zip(&first).enumerate() {
                if whole != first {
                    wrong.push(format!(
                        "{roles:?}, {rows} rows, visual {i}\n  {}\n  {}",
                        whole[1], first[1]
                    ));
                }
            }
        }
    }
    let counted = COUNTED.with(std::cell::Cell::get) - counted;
    println!("{counted} by their first rows");
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(6)].join("\n")
    );
    assert!(counted > 0);
}

/// Readings of sensors, each at its own moment, and a table of `columns` and a value that is there without a reading; `nothing`: with a
/// table that has no row.
fn readings(rows: usize, columns: &[&str], dax: &str, nothing: bool) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Readings"}));
    let list = |n: usize, f: &dyn Fn(usize) -> String| (0..n).map(f).collect::<Vec<_>>().join(", ");
    for (name, of, rows) in [
        (
            "Readings",
            "Moment = Int64.Type, Sensor = Int64.Type, Pressure = number, Kind = Int64.Type",
            list(rows, &|i| {
                // (a few of one moment, the last: they are none of the first rows)
                let moment = if i < 390 { i * 7 % 401 } else { 900 };
                format!("{{{}, {}, {}.5, {}}}", moment, i * 31 % 40, i * 13 % 397, i % 2)
            }),
        ),
        (
            "Sensor",
            "Id = Int64.Type, Name = text",
            list(50, &|i| format!("{{{i}, \"s{}\"}}", i * 11 % 50)),
        ),
    ] {
        let m = format!("#table(type table [{of}], {{{rows}}})");
        run(&mut s, "table.import", json!({"name": name, "m": m}));
    }
    if nothing {
        let m = "#table(type table [A = Int64.Type], {})";
        run(&mut s, "table.import", json!({"name": "Nothing", "m": m}));
    }
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Readings[Sensor]", "to": "Sensor[Id]"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Readings", "name": "V", "expression": dax}),
    );
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    let list: Vec<Value> = (columns.iter().chain(&["[V]"]))
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let p = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list});
    run(&mut s, "visual.add", p);
    s
}

/// A table whose value is there for every sensor at every moment is refused by the numbers of values of its columns: none of its
/// combinations is listed, nor its rows read for each sensor and moment, which took 5 s for a million rows (G1184). It is shown where
/// its first rows are found at once, and where all its combinations are few.
#[test]
fn a_crossing_too_large_is_refused_before_its_rows_are_read() {
    let apart = ["Readings[Moment]", "Sensor[Name]", "Readings[Pressure]"].as_slice();
    // (the columns of both tables)
    let both = [
        "Readings[Moment]",
        "Sensor[Name]",
        "Readings[Pressure]",
        "Sensor[Id]",
    ]
    .as_slice();
    let beside = ["Readings[Moment]", "Readings[Pressure]", "Sensor[Name]"].as_slice();
    let read = || {
        [
            super::storage::LISTINGS.with(std::cell::Cell::get),
            WALKED.with(std::cell::Cell::get),
        ]
    };
    for dax in [
        "AVERAGE(Readings[Pressure]) + 1",
        "COALESCE(SUM(Readings[Pressure]), 0)",
        "IF(ISBLANK(SUM(Readings[Pressure])), 0, 1)",
        "\"a\"",
    ] {
        for columns in [apart, both, beside] {
            let mut s = readings(400, columns, dax, false);
            let whole = shown(&mut s, 5, false).remove(0)[1].clone();
            assert_eq!(whole["status"], "ok", "{dax}: {whole}");
            // (two readings of the rows are more than the work of a visual)
            super::set_candidates_cap(Some(1_000));
            super::set_work_cap(Some(700));
            let before = read();
            let past = shown(&mut s, 5, true).remove(0)[1].clone();
            let after = read();
            super::set_work_cap(None);
            let free = shown(&mut s, 5, true).remove(0)[1].clone();
            super::set_candidates_cap(None);
            assert_eq!(free["rows"], whole["rows"], "{dax} by {columns:?}: {free}");
            if columns != beside {
                let why = past["reason"].as_str().unwrap_or("");
                assert!(why.ends_with(super::CANDIDATES_CAP), "{dax}: {past}");
                assert_eq!(before, after, "{dax}: rows were read");
            }
        }
    }
}

/// The columns of one table on either side of another's are read once for many moments, whatever the sensors between them: the first
/// rows are shown in the work of a few readings. The rows were read once for each sensor of each moment, and the table refused (G1190).
#[test]
fn a_crossing_whose_columns_come_apart_reads_its_rows_a_few_times() {
    for (columns, rows) in [
        (["Readings[Moment]", "Sensor[Name]", "Readings[Pressure]"], 300),
        (["Sensor[Name]", "Readings[Moment]", "Sensor[Id]"], 300),
        // (many readings of one moment come first)
        (["Readings[Kind]", "Sensor[Name]", "Readings[Pressure]"], 300),
    ] {
        for dax in [
            "AVERAGE(Readings[Pressure]) + 1",
            "COALESCE(SUM(Readings[Pressure]), 0)",
        ] {
            let mut s = readings(400, &columns, dax, false);
            let whole = shown(&mut s, rows, false).remove(0)[1].clone();
            assert_eq!(whole["status"], "ok", "{columns:?}: {whole}");
            let before = WALKED.with(std::cell::Cell::get);
            super::set_candidates_cap(Some(1_000));
            let past = shown(&mut s, rows, true).remove(0)[1].clone();
            super::set_candidates_cap(None);
            let walked = WALKED.with(std::cell::Cell::get) - before;
            assert_eq!(past["rows"], whole["rows"], "{columns:?}: {past}");
            println!("{columns:?}: {walked} readings");
            assert!(walked < 60, "{columns:?}: {walked} readings");
        }
    }
}

/// The refusal names the measures that give the visual a row for every combination, and says what to write (G1190); with the
/// work of a visual so low that they cannot be asked, it is the refusal alone.
#[test]
fn a_crossing_too_large_says_which_measure_makes_it_so() {
    let columns = ["Readings[Moment]", "Sensor[Name]", "Readings[Pressure]"];
    for dax in [
        "AVERAGE(Readings[Pressure]) + 1",
        "COALESCE(SUM(Readings[Pressure]), 0)",
        "\"a\"",
    ] {
        let (mut refused, mut told) = (0, 0);
        for most in [700, 1_500, 3_000, 6_000, 12_000] {
            let mut s = readings(400, &columns, dax, false);
            super::set_candidates_cap(Some(1_000));
            super::set_work_cap(Some(most));
            let past = shown(&mut s, 5, true).remove(0)[1].clone();
            super::set_work_cap(None);
            super::set_candidates_cap(None);
            let Some(why) = past["reason"].as_str() else {
                continue;
            };
            assert!(why.ends_with(super::CANDIDATES_CAP), "{dax}: {past}");
            println!("{dax}, {most}: {why}");
            refused += 1;
            told += usize::from(why.contains("] has a value where there is no row"));
        }
        assert!(refused > 0 && told > 0, "{dax}: {told} of {refused}");
    }
}

/// The crossing with a table that has no row is empty, and that is found by one reading of the others, however many the columns that
/// come apart would take: the visual is shown, without a row.
#[test]
fn a_crossing_with_a_table_without_rows_is_not_refused() {
    let columns = ["Readings[Moment]", "Nothing[A]", "Readings[Pressure]"];
    let mut s = readings(4, &columns, "1", true);
    // (the rows can be read once, not twice)
    super::set_candidates_cap(Some(3));
    super::set_work_cap(Some(6));
    let past = shown(&mut s, 5, true).remove(0)[1].clone();
    super::set_work_cap(None);
    super::set_candidates_cap(None);
    assert_eq!(past["status"], "ok", "{past}");
    assert_eq!(past["rows"], json!([]), "{past}");
}

/// Every table that is shown when nothing is told before its rows are read is shown when it is: under filters, roles and any order,
/// whatever the combinations and the work that a visual may have.
#[test]
fn no_table_is_refused_that_its_rows_would_show() {
    let start = var("BICRAFT_FUZZ_SEED", 0x1184_0001);
    let (mut both, mut refused, mut changed, mut wrong) = (0usize, 0usize, 0usize, Vec::new());
    for m in 0..var("BICRAFT_FUZZ_CASES", 240).div_ceil(TABLES) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let d = match seed % 4 {
            0 => plain(&mut r),
            1 => wider(&mut r),
            2 => hiding(&mut r),
            _ => several(&mut r, seed % 8 == 3),
        };
        let mut s = Session::new();
        for (id, p) in steps(&d, false) {
            run(&mut s, id, p);
        }
        for (name, dax) in THERE {
            run(
                &mut s,
                "measure.add",
                json!({"table": "Sales", "name": name, "expression": dax}),
            );
        }
        run(&mut s, "report.new", json!({}));
        let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
        let mut r = Draw::of(r, &d);
        for _ in 0..TABLES {
            let mut fields = table(&mut r);
            if r.chance(50) {
                // (the columns of the facts come apart)
                let first = r.pick::<&str>(&["Sales[Tag]", "Sales[Date]"]).to_string();
                fields.retain(|f| *f != first && f != "Sales[Qty]" && f != "Prod[Name]");
                let front = [first, "Prod[Name]".to_string(), "Sales[Qty]".to_string()];
                fields.splice(0..0, front);
                fields.retain(|f| f != "[Or none]");
                if r.chance(40) {
                    // (and those of another table)
                    fields.retain(|f| f != "Prod[Id]");
                    fields.push("Prod[Id]".to_string());
                }
                fields.push("[Or none]".to_string());
            }
            let list: Vec<Value> = fields
                .iter()
                .map(|f| json!({"role": "Values", "field": f}))
                .collect();
            let p = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list});
            let v = run(&mut s, "visual.add", p)["visual"].clone();
            if r.chance(40) {
                let by = json!({"page": page, "visual": v, "field": r.pick(&fields).clone(), "direction": r.pick::<&str>(&["asc", "desc"])});
                run(&mut s, "visual.set_sort", by);
            }
            if r.chance(30) {
                let few =
                    json!({"page": page, "visual": v, "field": "Sales[Qty]", "op": ">", "value": r.below(4)});
                run(&mut s, "visual.filter", few);
            }
        }
        inject(&s, &d);
        for secured in [false, true] {
            view(&mut s, &d, secured);
            let rows = 1 + r.below(9) as usize;
            let cap = 3 + r.below(60) as usize;
            let work = r.chance(70).then(|| 20 + r.below(3_000));
            super::set_candidates_cap(Some(cap));
            super::set_work_cap(work);
            super::leading::shown::TOLD_FIRST.with(|t| t.set(false));
            let late = shown(&mut s, rows, true);
            super::leading::shown::TOLD_FIRST.with(|t| t.set(true));
            let told = shown(&mut s, rows, true);
            super::leading::shown::TOLD_FIRST.with(|t| t.set(false));
            let again = shown(&mut s, rows, true);
            super::leading::shown::TOLD_FIRST.with(|t| t.set(true));
            super::set_work_cap(None);
            super::set_candidates_cap(None);
            for ((late, told), again) in late.iter().zip(&told).zip(&again) {
                // (what was kept of the question before changes the work of the next, whoever tells it)
                if late[1]["status"] != again[1]["status"] {
                    changed += 1;
                    continue;
                }
                match (late[1]["status"] == "ok", told[1]["status"] == "ok") {
                    (true, true) if late[1]["rows"] == told[1]["rows"] => both += 1,
                    // (what is spared leaves work for others)
                    (false, shown) => refused += usize::from(!shown),
                    _ => {
                        let cut = |v: &Value| v[1].to_string().chars().take(700).collect::<String>();
                        wrong.push(format!(
                            "seed {seed}, {rows} rows, {cap} at once, work {work:?}, secured {secured}\n  late {}\n  told {}",
                            cut(late),
                            cut(told)
                        ));
                    }
                }
            }
        }
    }
    println!("{both} shown by both, {refused} refused by both, {changed} by what was kept");
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(5)].join("\n")
    );
    assert!(both > 0 && refused > 0, "{both} shown, {refused} refused");
    assert!(changed * 50 <= both, "{changed} compared nothing");
}

/// A table of the model `steps` make, with `fields`, sorted `sort`: its export past the combinations evaluated at once, beside the
/// whole one's.
fn exported(steps: &[(&str, Value)], fields: &[&str], sort: Value) -> [Value; 2] {
    let mut s = Session::new();
    for (id, p) in steps {
        run(&mut s, id, p.clone());
    }
    run(&mut s, "report.new", json!({}));
    let page = json!(s.report.as_ref().map(|r| r.pages[0].name.clone()));
    let list: Vec<Value> = (fields.iter())
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let add = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list});
    let v = run(&mut s, "visual.add", add)["visual"].clone();
    let mut by = sort;
    by["page"] = page.clone();
    by["visual"] = v.clone();
    run(&mut s, "visual.set_sort", by);
    crate::export_data::set_rows(Some(25));
    let whole = read(&mut s, &page, &v, 0)[1].clone();
    super::set_candidates_cap(Some(40));
    let past = read(&mut s, &page, &v, 0)[1].clone();
    super::set_candidates_cap(None);
    crate::export_data::set_rows(None);
    [whole, past]
}

/// Sales of 60 products in 12 kinds over 30 days, whose products' names are sorted by their kind, and values of these.
fn sold() -> Vec<(&'static str, Value)> {
    let sales = "#table({\"P\", \"D\", \"Q\"}, List.Transform({0..399}, each {Number.Mod(_ * 37, 61), #date(2024, 1, 1) + #duration(Number.Mod(_ * 11, 30), 0, 0, 0), if Number.Mod(_, 5) = 0 then null else Number.Mod(_ * 7, 23) - 4}))";
    let prod = "#table({\"P\", \"Name\", \"Kind\"}, List.Transform({0..59}, each {_, \"Name \" & Text.From(Number.Mod(_ * 7, 60)), Number.Mod(_, 12)}))";
    let table =
        |name: &str, m: &str| json!({"name": name, "partition": {"source_type": "m", "expression": m}});
    let column = |t: &str, name: &str, ty: &str| json!({"table": t, "name": name, "data_type": ty});
    let measure = |name: &str, dax: &str| json!({"table": "Sales", "name": name, "expression": dax});
    vec![
        ("model.new", json!({"name": "Shop"})),
        ("table.add", table("Sales", sales)),
        ("table.add", table("Prod", prod)),
        ("column.add", column("Sales", "P", "int64")),
        ("column.add", column("Sales", "D", "dateTime")),
        ("column.add", column("Sales", "Q", "int64")),
        ("column.add", column("Prod", "P", "int64")),
        ("column.add", column("Prod", "Name", "string")),
        ("column.add", column("Prod", "Kind", "int64")),
        ("relationship.add", json!({"from": "Sales[P]", "to": "Prod[P]"})),
        ("measure.add", measure("Units", "SUM(Sales[Q])")),
        ("measure.add", measure("To date", "TOTALYTD([Units], Sales[D])")),
        ("measure.add", measure("Sign", "SIGN([Units])")),
        ("measure.add", measure("Always", "1")),
    ]
}

/// Exports past the combinations evaluated at once, which were refused: sorted by two values, the rows whose values are all blank
/// being at an end or between others, and by a value of time intelligence (G159).
#[test]
fn an_export_sorted_by_two_values_writes_the_rows_of_the_whole() {
    let fields = [
        "Prod[Name]",
        "Sales[D]",
        "[Sign]",
        "[Units]",
        "[To date]",
        "[Always]",
    ];
    for (first, second) in [("asc", "asc"), ("asc", "desc"), ("desc", "asc"), ("desc", "desc")] {
        let then = json!([{"field": "[Units]", "direction": second}]);
        let [whole, past] = exported(
            &sold(),
            &fields,
            json!({"field": "[Sign]", "direction": first, "then": then}),
        );
        assert_eq!(whole[0], "ok");
        assert_eq!(past, whole, "{first} {second}");
        let [whole, past] = exported(
            &sold(),
            &fields,
            json!({"field": "[To date]", "direction": first}),
        );
        assert_eq!(past, whole, "to date {first}");
    }
}

/// An order that comes back to a table after another's column, values of its columns having equal places (a name sorted by its kind),
/// was refused past the combinations evaluated at once (G159).
#[test]
fn an_export_in_an_order_that_comes_back_to_a_table_keeps_the_order_of_ties() {
    let mut steps = sold();
    steps.push((
        "column.set",
        json!({"table": "Prod", "name": "Name", "sort_by_column": "Kind"}),
    ));
    let fields = ["Prod[P]", "Sales[D]", "Prod[Name]", "[Always]"];
    for (first, last) in [("asc", "asc"), ("desc", "asc"), ("asc", "desc")] {
        let then =
            json!([{"field": "Sales[D]", "direction": first}, {"field": "Prod[P]", "direction": last}]);
        let [whole, past] = exported(
            &steps,
            &fields,
            json!({"field": "Prod[Name]", "direction": first, "then": then}),
        );
        assert_eq!(whole[0], "ok");
        assert_eq!(past, whole, "{first} {last}");
    }
}

/// A table whose columns have too many values for one key of 128 bits is exported as another (G1114).
#[test]
fn an_export_of_many_columns_of_many_values_writes_the_rows_of_the_whole() {
    let columns: Vec<String> = (0..24).map(|i| format!("C{i}")).collect();
    let names: Vec<String> = columns.iter().map(|c| format!("\"{c}\"")).collect();
    // (the first columns have few values: rows that they do not tell apart are told by the last ones; C0 follows from C1, and may sort it)
    let cell = |i: usize| match i {
        0 => "Number.Mod(_ * 7, 3)".to_string(),
        1 => "Number.Mod(_ * 7, 6)".to_string(),
        i => format!("Number.Mod(_ * {}, 97)", 7 + 2 * i),
    };
    let cells: Vec<String> = (0..24).map(cell).collect();
    let m = format!(
        "#table({{\"D\", {}}}, List.Transform({{0..119}}, each {{#date(2024, 1, 1) + #duration(Number.Mod(_ * 11, 60), 0, 0, 0), {}}}))",
        names.join(", "),
        cells.join(", ")
    );
    let mut steps = vec![("model.new", json!({"name": "Wide"}))];
    steps.push((
        "table.add",
        json!({"name": "T", "partition": {"source_type": "m", "expression": m}}),
    ));
    steps.push((
        "column.add",
        json!({"table": "T", "name": "D", "data_type": "dateTime"}),
    ));
    for c in &columns {
        steps.push((
            "column.add",
            json!({"table": "T", "name": c, "data_type": "int64"}),
        ));
    }
    steps.push((
        "measure.add",
        json!({"table": "T", "name": "Rows", "expression": "COUNTROWS(T)"}),
    ));
    steps.push((
        "measure.add",
        json!({"table": "T", "name": "Before", "expression": "CALCULATE([Rows], DATEADD(T[D], -1, DAY))"}),
    ));
    let mut fields: Vec<String> = columns.iter().map(|c| format!("T[{c}]")).collect();
    fields.extend(["T[D]", "[Rows]", "[Before]"].map(String::from));
    let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
    for direction in ["asc", "desc"] {
        let [whole, past] = exported(&steps, &fields, json!({"field": "T[C1]", "direction": direction}));
        assert_eq!(whole[0], "ok");
        assert_eq!(past, whole, "{direction}");
        // (names sorted by another column tie)
        let mut tied = steps.clone();
        tied.push((
            "column.set",
            json!({"table": "T", "name": "C1", "sort_by_column": "C0"}),
        ));
        let [whole, past] = exported(&tied, &fields, json!({"field": "T[C1]", "direction": direction}));
        assert_eq!(past, whole, "tied {direction}");
    }
}
