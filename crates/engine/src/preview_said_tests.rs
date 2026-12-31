//! A visual whose answer is a part of what was asked, or in another order, for want of time, rows or
//! memory says so (docs/dev/drawing-limits.md "What was cut short"): each question that a visual asks beside
//! its rows is refused in its turn, and what the visual then gives is its whole answer, a refusal, or an
//! answer that says what it lacks.

use serde_json::{Value, json};

use super::general::batch::refuse_after;
use super::grid_tests::{add, model, run};
use super::store::Miss;
use super::{Fail, general, visual_data};
use crate::Session;

/// A name, a visual type and its fields, and what is done to it.
type Asked = (&'static str, &'static str, Value, Vec<(&'static str, Value)>);

pub(super) fn fields(of: &[(&str, &str)]) -> Value {
    of.iter().map(|(r, f)| json!({"role": r, "field": f})).collect()
}

/// Visuals that ask more than one question.
fn visuals() -> Vec<Asked> {
    let desc = |f: &str| ("visual.set_sort", json!({"field": f, "direction": "desc"}));
    let cut = fields(&[
        ("Category", "Sales[Product]"),
        ("Series", "Sales[Region]"),
        ("Y", "[Average]"),
    ]);
    let mut out: Vec<Asked> = [
        "clusteredColumnChart",
        "columnChart",
        "hundredPercentStackedColumnChart",
        "clusteredBarChart",
        "barChart",
        "hundredPercentStackedBarChart",
        "lineChart",
        "areaChart",
        "stackedAreaChart",
        "ribbonChart",
    ]
    .into_iter()
    .map(|t| {
        (
            "sorted by a value, with a legend",
            t,
            cut.clone(),
            vec![desc("[Average]")],
        )
    })
    .collect();
    let rows = [
        ("Rows", "Product[Category]"),
        ("Rows", "Sales[Region]"),
        ("Values", "[Average]"),
    ];
    let columns = [
        ("Rows", "Product[Category]"),
        ("Columns", "Sales[Region]"),
        ("Values", "[Average]"),
    ];
    let bars = [("Category", "Product[Category]"), ("Y", "[Average]")];
    let table = [
        ("Values", "Product[Category]"),
        ("Values", "[Average]"),
        ("Values", "[Units]"),
    ];
    let no_data = |role: &str| ("visual.show_items_no_data", json!({"role": role, "show": true}));
    let share = |role: &str| {
        let p = json!({"role": role, "index": 0, "as": "percent_of_grand_total"});
        ("visual.show_value_as", p)
    };
    out.extend([
        (
            "levels sorted by a value",
            "pivotTable",
            fields(&rows),
            vec![desc("[Average]")],
        ),
        ("rows and columns", "pivotTable", fields(&columns), vec![]),
        (
            "items with no data",
            "pivotTable",
            fields(&columns),
            vec![no_data("Rows")],
        ),
        ("a share", "pivotTable", fields(&columns), vec![share("Values")]),
        ("a total", "tableEx", fields(&table), vec![]),
        (
            "items with no data",
            "clusteredColumnChart",
            fields(&bars),
            vec![no_data("Category")],
        ),
        ("a share", "clusteredColumnChart", fields(&bars), vec![share("Y")]),
        (
            "a sparkline",
            "tableEx",
            fields(&table),
            vec![("visual.add_sparkline", json!({"y": "[Units]", "x": "Sales[Day]"}))],
        ),
        (
            "a calculation of the axis",
            "pivotTable",
            fields(&rows),
            vec![(
                "visual.calculation.add",
                json!({"name": "Part", "expression": "DIVIDE([Average], COLLAPSE([Average], ROWS))"}),
            )],
        ),
        (
            "lines",
            "lineChart",
            fields(&[("Category", "Sales[Day]"), ("Y", "[Average]")]),
            vec![(
                "visual.analytics",
                json!({"lines": [{"kind": "average"}, {"kind": "trend"}]}),
            )],
        ),
        (
            "items",
            "slicer",
            fields(&[("Values", "Product[Category]")]),
            vec![],
        ),
        ("one value", "card", fields(&[("Values", "[Average]")]), vec![]),
    ]);
    out
}

fn made(s: &mut Session, (_, ty, f, then): &Asked) -> String {
    let v = add(s, "Main", ty, f.clone());
    for (id, p) in then {
        let mut p = p.clone();
        p["page"] = json!("Main");
        p["visual"] = json!(v);
        run(s, id, p);
    }
    v
}

pub(super) fn named(rows: usize) -> Session {
    let mut s = model(rows);
    let first = s
        .report
        .as_ref()
        .map(|r| r.pages[0].name.clone())
        .unwrap_or_default();
    run(
        &mut s,
        "page.rename",
        json!({"page": first, "display_name": "Main"}),
    );
    s
}

/// The data of `v` as its page would show it.
pub(super) fn asked(s: &Session, v: &str) -> Value {
    let page = &s.report.as_ref().unwrap().pages[0];
    let v = page.visuals.iter().find(|x| x.name == v).unwrap();
    visual_data(s, &page.name, v)
}

/// What a question is refused with: for want of time, of memory, and of the rows that one may hold.
pub(super) fn refusals() -> [Fail; 3] {
    [
        Fail::Unsupported(general::TIME_CAP.into()),
        Fail::Miss(Miss::Error(
            "not enough memory: the groups need more than is left".into(),
        )),
        Fail::Unsupported(format!("more than 20000 {}", general::CANDIDATES_CAP)),
    ]
}

#[test]
fn a_visual_whose_questions_are_refused_one_by_one_says_what_it_lacks() {
    let mut s = named(400);
    let mut silent = Vec::new();
    let mut seen = 0;
    for a in visuals() {
        let v = made(&mut s, &a);
        let whole = asked(&s, &v);
        assert_eq!(whole["status"], "ok", "{}: {whole}", a.0);
        for why in refusals() {
            for n in 0..40 {
                refuse_after(Some((n, why.clone())));
                let got = asked(&s, &v);
                if refuse_after(None).is_some() {
                    // (answered without that many questions)
                    assert_eq!(got, whole, "{} {}", a.0, a.1);
                    break;
                }
                seen += 1;
                // (no filter is left out for it: the badge of those is not this answer's)
                assert!(got["filters_ignored"].is_null(), "{} {}: {got}", a.0, a.1);
                if got["status"] != "ok" || got == whole {
                    continue;
                }
                let keys = |d: &Value| d.as_object().cloned().unwrap_or_default();
                let (g, w) = (keys(&got), keys(&whole));
                let other: Vec<&String> = w
                    .keys()
                    .chain(g.keys())
                    .filter(|k| g.get(*k) != w.get(*k))
                    .collect();
                let line = format!(
                    "{} | {} | question {n} | {} | {other:?}",
                    a.0,
                    a.1,
                    why.clone().reason()
                );
                eprintln!("{line} | said {}", got["cut_short"]);
                if got["cut_short"].as_array().is_none_or(Vec::is_empty) {
                    silent.push(line);
                }
            }
        }
    }
    assert!(seen > 60, "{seen}");
    assert!(
        silent.is_empty(),
        "{} silent:\n{}",
        silent.len(),
        silent.join("\n")
    );
}

/// What the data of visual `v` says it lacks, in a snapshot of `rows` rows a visual.
fn lacks_in_page(s: &Session, v: &str, rows: usize) -> (Value, Value) {
    let limits = crate::SnapshotLimits {
        data_rows_per_visual: rows,
        data_budget_ms: 60_000,
        ..Default::default()
    };
    let snap = s.snapshot_with(&limits);
    let mut all = snap["report"]["pages"][0]["visuals"]
        .as_array()
        .into_iter()
        .flatten();
    let d = all.find(|x| x["name"] == v).map(|x| x["data"].clone()).unwrap();
    (d["cut_short"].clone(), d)
}

/// A sparkline is drawn from the first rows of a flat table: past them, the later rows of the visual have none.
#[test]
fn sparklines_of_the_first_rows_only_say_so() {
    let mut s = named(400);
    let a = visuals().into_iter().find(|a| a.0 == "a sparkline").unwrap();
    let v = made(&mut s, &a);
    let (said, d) = lacks_in_page(&s, &v, 1000);
    assert!(said.is_null(), "{d}");
    // (as when all the points cannot be read)
    super::sparks::FEWER.set(Some(0));
    let (said, d) = lacks_in_page(&s, &v, 60);
    super::sparks::FEWER.set(None);
    assert_eq!(d["truncated"], false, "every row of the table is there");
    assert!(
        d["rows"].as_array().unwrap().iter().any(|r| r
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["missing"] == true))
    );
    assert_eq!(said[0]["what"], "sparklines", "{said}");
}

/// The highlighted part of a chart is read from the first rows under the selection: a category that is not
/// among them is not one without any part.
#[test]
fn a_highlight_of_the_first_rows_only_says_so() {
    let mut s = named(400);
    let by = |c: &str| fields(&[("Category", c), ("Y", "[Units]")]);
    let source = add(&mut s, "Main", "clusteredColumnChart", by("Sales[Region]"));
    let v = add(&mut s, "Main", "clusteredColumnChart", by("Sales[Product]"));
    let sort = json!({"page": "Main", "visual": v, "field": "[Units]", "direction": "desc"});
    run(&mut s, "visual.set_sort", sort);
    let point = json!([{"c": 0, "v": "R1"}]);
    let p = json!({"action": "select", "page": "Main", "visual": source, "point": point});
    run(&mut s, "view.interact", p);
    let (said, d) = lacks_in_page(&s, &v, 1000);
    assert!(said.is_null() && d["highlights"].is_array(), "{d}");
    let (said, d) = lacks_in_page(&s, &v, 5);
    let missed = |r: &Value| r[1].is_null();
    assert!(d["highlights"].as_array().unwrap().iter().any(missed), "{d}");
    assert_eq!(said[0]["what"], "highlight", "{d}");
}

/// The column that a column is sorted by gives an error: the categories are in the order of their names.
#[test]
fn an_order_whose_column_cannot_be_read_is_said() {
    let mut s = named(100);
    let e = json!({"table": "Product", "name": "Rank", "data_type": "int64", "expression": "IF([Category] = \"C1\", ERROR(\"no\"), 1)"});
    run(&mut s, "column.add", e);
    let sort = json!({"table": "Product", "name": "Product", "sort_by_column": "Rank"});
    run(&mut s, "column.set", sort);
    let v = add(
        &mut s,
        "Main",
        "clusteredColumnChart",
        fields(&[("Category", "Product[Product]"), ("Y", "[Units]")]),
    );
    let d = asked(&s, &v);
    assert_eq!(d["status"], "ok", "{d}");
    assert_eq!(d["cut_short"][0]["what"], "order", "{d}");
}

/// The file of a chart whose axis could not be sorted says so to who asked for it; what a file does not write,
/// a total, it does not speak of.
#[test]
fn an_export_says_the_order_it_is_not_in() {
    let mut s = named(400);
    let dir = crate::tempdir::TempDir::new("said-export");
    let late = || Fail::Unsupported(general::TIME_CAP.into());
    let mut warned = Vec::new();
    for (name, kind, format) in [
        ("sorted by a value, with a legend", "summarized", "csv"),
        ("a total", "summarized", "csv"),
        ("rows and columns", "current_layout", "xlsx"),
    ] {
        let a = visuals().into_iter().find(|a| a.0 == name).unwrap();
        let v = made(&mut s, &a);
        let out = dir.path().join(format!("{}.{format}", warned.len()));
        let p = json!({"page": "Main", "visual": v, "kind": kind, "format": format, "out": out});
        let whole = run(&mut s, "visual.export_data", p.clone());
        assert!(whole["warnings"].is_null(), "{whole}");
        refuse_after(Some((1, late())));
        let got = s.execute("visual.export_data", &p);
        let refused = refuse_after(None).is_none();
        let got = got.unwrap();
        warned.push((name, refused, got["warnings"].to_string()));
    }
    let [chart, table, layout] = warned.as_slice() else {
        panic!("{warned:?}")
    };
    assert!(chart.1 && chart.2.contains("not in the order asked"), "{chart:?}");
    assert!(!table.2.contains("total"), "{table:?}");
    assert!(
        layout.1 && layout.2.contains("not in the order of the matrix"),
        "{layout:?}"
    );
}

/// A slicer that selects its first item, when that item could not be found in the time there was: what it filters has no
/// figure, and it is asked again, not kept so until the data change (G1102).
#[test]
fn a_first_item_that_was_refused_is_asked_again() {
    let mut s = named(400);
    let slicer = add(&mut s, "Main", "slicer", fields(&[("Values", "Sales[Region]")]));
    // (a list that takes a measure to make)
    let some = json!({"page": "Main", "visual": slicer, "field": "[Units]", "op": ">", "value": 1});
    run(&mut s, "visual.filter", some);
    let on = json!({"expr": {"Literal": {"Value": "true"}}});
    let report = s.report.as_mut().unwrap();
    let all = report.pages.iter_mut().flat_map(|p| &mut p.visuals);
    for x in all.filter(|x| x.name == slicer) {
        let objects = json!({"selection": [{"properties": {"strictSingleSelect": on}}]});
        x.visual_extra.insert("objects".into(), objects);
    }
    s.revision += 1;
    let report = s.report.as_ref().unwrap();
    let page = report
        .pages
        .iter()
        .find(|p| p.visuals.iter().any(|x| x.name == slicer))
        .unwrap();
    let of = page.visuals.iter().find(|x| x.name == slicer).unwrap();
    let first = || crate::preview::slicer_first_item(&s, report, page, of);
    refuse_after(Some((0, Fail::Unsupported(general::TIME_CAP.into()))));
    assert!(first().is_err());
    assert!(refuse_after(None).is_none(), "the slicer's items were asked for");
    assert!(first().is_ok_and(|item| item.is_some()));
}
