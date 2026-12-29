//! A visual whose filters make a question that is refused says why, and shows no figure of another question
//! (G1109): visuals drawn with filters on columns, on measures and top N, with conditional formatting and error
//! bars, asked with one of their questions refused, and under small limits of combinations and of work.

use serde_json::{Value, json};

use super::general::batch::{refuse_after, refuse_one};
use super::grid_tests::{add, model, run};
use super::store::Miss;
use super::{Fail, general, visual_data};
use crate::Session;

struct Draw(u64);

impl Draw {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap() % n
    }
    fn pick<T: Clone>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())].clone()
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

fn page(s: &Session) -> &bicraft_report::Page {
    &s.report.as_ref().unwrap().pages[0]
}

/// The data of `v` as its page would show it.
fn asked(s: &Session, v: &str) -> Value {
    let page = page(s);
    let v = page.visuals.iter().find(|x| x.name == v).unwrap();
    visual_data(s, &page.name, v)
}

const MEASURES: &[&str] = &["[Total]", "[Average]", "[Share]", "[Mixed]", "Sum(Sales[Qty])"];

/// A visual with filters, and what was drawn.
fn drawn(s: &mut Session, d: &mut Draw) -> (String, String) {
    let at = page(s).name.clone();
    let measure = |d: &mut Draw| d.pick::<&str>(MEASURES);
    let (one, two) = d.pick::<(&str, &str)>(&[
        ("Sales[Product]", "Sales[Region]"),
        ("Product[Category]", "Sales[Region]"),
        ("Sales[Id]", "Product[Product]"),
        ("Sales[Region]", "Sales[Day]"),
    ]);
    let kind = d.pick::<&str>(&[
        "tableEx",
        "pivotTable",
        "clusteredColumnChart",
        "lineChart",
        "card",
        "slicer",
        "decompositionTreeVisual",
    ]);
    let value = measure(d);
    let of: Vec<(&str, &str)> = match kind {
        "tableEx" => vec![("Values", one), ("Values", two), ("Values", value)],
        "pivotTable" => vec![("Rows", one), ("Columns", two), ("Values", value)],
        "card" => vec![("Values", value)],
        "slicer" => vec![("Values", one)],
        "decompositionTreeVisual" => vec![("Analyze", value), ("ExplainBy", one), ("ExplainBy", two)],
        _ => vec![("Category", one), ("Y", value)],
    };
    let fields: Value = of.iter().map(|(r, f)| json!({"role": r, "field": f})).collect();
    let v = add(s, &at, kind, fields);
    let mut what = format!("{kind} {of:?}");
    let mut filters = Vec::new();
    if d.chance(50) {
        filters.push(json!({"field": "Sales[Region]", "in": ["R1", "R3"]}));
    }
    if d.chance(60) {
        let by = measure(d);
        filters.push(json!({"field": by, "op": d.pick::<&str>(&[">", "<"]), "value": d.pick(&[1, 40, 600])}));
    }
    if d.chance(40) || filters.is_empty() {
        let by = d.pick::<&str>(&["[Total]", "[Average]"]);
        filters.push(json!({"field": "Sales[Product]", "top": 3, "by": by}));
    }
    for f in filters {
        what.push_str(&format!(" {f}"));
        let mut p = f;
        p["page"] = json!(at);
        p["visual"] = json!(v);
        run(s, "visual.filter", p);
    }
    if matches!(kind, "tableEx" | "pivotTable") && d.chance(60) {
        what.push_str(" dressed");
        let rule = json!({"gradient": {"field": "[Cost]", "min": "#FFFFFF", "max": "#FF0000"}});
        let p = json!({"page": at, "visual": v, "target": "background", "series": value, "rule": rule});
        run(s, "visual.conditional", p);
    }
    (v, what)
}

/// The figures of an answer: what a filter left out would change.
fn figures(d: &Value) -> Value {
    json!([
        d["rows"],
        d["total_rows"],
        d["decomp"],
        d["filters_applied"],
        d["filters_ignored"]
    ])
}

/// What is wrong with `got`, the answer under a limit to what is answered `whole` without it.
fn wrong(whole: &Value, got: &Value) -> Option<String> {
    if got["status"] != "ok" {
        let why = got["reason"].as_str().or(got["error"]["reason"].as_str());
        return why.is_none_or(str::is_empty).then(|| format!("no reason: {got}"));
    }
    // (what is in another order says so, and a slicer without its blank item)
    let sorted = |d: &Value| {
        let rows = d["rows"].as_array().into_iter().flatten();
        let mut rows: Vec<String> = rows.map(Value::to_string).collect();
        rows.sort();
        rows
    };
    let lacks = |what: &str| {
        let list = got["cut_short"].as_array();
        list.is_some_and(|l| l.iter().any(|x| x["what"] == what))
    };
    let same = figures(whole) == figures(got)
        || (lacks("order") && sorted(whole) == sorted(got))
        || (lacks("items")
            && sorted(whole)
                .into_iter()
                .filter(|r| r != "[null]")
                .eq(sorted(got)));
    (!same).then(|| {
        let cut = |d: &Value| figures(d).to_string().chars().take(300).collect::<String>();
        format!(
            "{} instead of {}, {}",
            cut(got),
            cut(whole),
            got["filters_ignored_reason"]
        )
    })
}

#[test]
fn a_filtered_visual_shows_its_figures_or_says_why() {
    let refusals = [
        Fail::Unsupported(general::TIME_CAP.into()),
        Fail::Unsupported(format!("more than 20000 {}", general::CANDIDATES_CAP)),
        Fail::Unsupported(general::WORK_CAP.into()),
        Fail::Miss(Miss::Error(
            "not enough memory: the groups need more than is left".into(),
        )),
    ];
    let mut s = model(400);
    let mut bad = Vec::new();
    let mut whys = std::collections::BTreeMap::<String, usize>::new();
    let (mut told, mut kept, mut plain, mut filtered) = (0, 0, 0, 0);
    for seed in 0..60 {
        let mut d = Draw(seed);
        let (v, what) = drawn(&mut s, &mut d);
        let whole = asked(&s, &v);
        assert_eq!(whole["status"], "ok", "{what}: {whole}");
        assert!(whole["filters_ignored"].is_null(), "{what}: {whole}");
        let mut look = |got: &Value, limit: String| {
            if let Some(why) = wrong(&whole, got) {
                bad.push(format!("seed {seed}, {what}, {limit}: {why}"));
            }
            match got["status"] == "ok" {
                true => kept += 1,
                false => {
                    told += 1;
                    let why = got["reason"].as_str().unwrap_or("an error of DAX");
                    *whys.entry(why.chars().take(120).collect()).or_default() += 1;
                }
            }
            let undressed = got["status"] == "ok" && got["formatting_ignored_reason"].is_string();
            plain += usize::from(undressed);
            // (without its formatting, under a filter on a measure that it does not show all the same)
            let (shown, filters) = what.split_once(")]").unwrap_or_default();
            let hidden = |m: &&str| filters.contains(&format!("\"{m}\",\"op\"")) && !shown.contains(*m);
            filtered += usize::from(undressed && MEASURES.iter().any(hidden));
        };
        for why in &refusals {
            for n in 0..12 {
                refuse_one(n, why.clone());
                let got = asked(&s, &v);
                if refuse_after(None).is_some() {
                    break;
                }
                look(&got, format!("question {n} refused: {}", why.clone().reason()));
            }
        }
        for cap in [1, 6, 40] {
            general::set_candidates_cap(Some(cap));
            let got = asked(&s, &v);
            general::set_candidates_cap(None);
            look(&got, format!("{cap} combinations"));
        }
        for work in [300, 3_000, 30_000] {
            general::set_work_cap(Some(work));
            let got = asked(&s, &v);
            general::set_work_cap(None);
            look(&got, format!("a work of {work}"));
        }
        let at = page(&s).name.clone();
        run(&mut s, "visual.remove", json!({"page": at, "visual": v}));
    }
    println!("{told} say why, {kept} answered, {plain} of them undressed: {whys:#?}");
    assert!(bad.is_empty(), "{} wrong:\n{}", bad.len(), bad.join("\n"));
    assert!(told > 60 && kept > 60 && plain > 5, "{told} {kept} {plain}");
    assert!(
        filtered > 0,
        "none of the {plain} undressed has a filter on a measure"
    );
}

/// A decomposition tree filtered by a measure other than the one it analyses keeps the members that a table under
/// the same filter does; it left the filter out.
#[test]
fn a_tree_is_filtered_by_a_measure_it_does_not_analyse() {
    let mut s = model(400);
    let at = page(&s).name.clone();
    let tree =
        json!([{"role": "Analyze", "field": "[Total]"}, {"role": "ExplainBy", "field": "Sales[Product]"}]);
    let table =
        json!([{"role": "Values", "field": "Sales[Product]"}, {"role": "Values", "field": "[Total]"}]);
    let mut made = Vec::new();
    for (kind, fields) in [("decompositionTreeVisual", tree), ("tableEx", table)] {
        let v = add(&mut s, &at, kind, fields);
        made.push(v);
    }
    let levels = json!({"levels": [{"column": 1, "ai": null}], "path": []});
    for v in s.report.as_mut().unwrap().pages[0]
        .visuals
        .iter_mut()
        .filter(|v| v.name == made[0])
    {
        v.visual_extra.insert(super::DECOMP_STATE.into(), levels.clone());
    }
    let all = asked(&s, &made[1]);
    for v in &made {
        let p = json!({"page": at, "visual": v, "field": "[Average]", "op": ">", "value": 10});
        run(&mut s, "visual.filter", p);
    }
    let (tree, table) = (asked(&s, &made[0]), asked(&s, &made[1]));
    assert!(tree["filters_ignored"].is_null(), "{tree}");
    let nodes = &tree["decomp"]["levels"][0]["nodes"];
    assert_eq!(nodes, &table["rows"], "{tree}");
    let n = |v: &Value| v.as_array().map_or(0, Vec::len);
    assert!(
        n(nodes) > 0 && n(nodes) < n(&all["rows"]),
        "{} of {}",
        n(nodes),
        n(&all["rows"])
    );
}

/// The root of a tree filtered by a measure is the total of a table of all its columns under that filter, whatever
/// levels are shown: `Amount sold > 100` by kind, then name, left 610 of 824 at the root in Power BI Desktop
/// 2.161.851.0 (2026-12-29).
#[test]
fn the_root_of_a_tree_is_the_total_of_the_groups_that_pass() {
    let mut s = model(400);
    let at = page(&s).name.clone();
    let by = ["Sales[Product]", "Sales[Region]"];
    for (value, filter, over) in [
        ("[Total]", "[Total]", 250),
        ("[Average]", "[Total]", 250),
        ("[Total]", "[Average]", 20),
    ] {
        let fields = |role: &str| by.map(|f| json!({"role": role, "field": f})).to_vec();
        let mut tree = vec![json!({"role": "Analyze", "field": value})];
        tree.extend(fields("ExplainBy"));
        let mut table = fields("Values");
        table.push(json!({"role": "Values", "field": value}));
        let made = [("decompositionTreeVisual", tree), ("tableEx", table)]
            .map(|(kind, f)| add(&mut s, &at, kind, json!(f)));
        let whole = asked(&s, &made[0])["decomp"]["root"].clone();
        for v in &made {
            let p = json!({"page": at, "visual": v, "field": filter, "op": ">", "value": over});
            run(&mut s, "visual.filter", p);
        }
        let (tree, table) = (asked(&s, &made[0]), asked(&s, &made[1]));
        let (root, total) = (&tree["decomp"]["root"], &table["totals"][2]);
        assert!(
            root.is_number() && *root != whole,
            "{value} by {filter}: {root} of {whole}, {}",
            table["total_rows"]
        );
        assert_eq!(root, total, "{value} by {filter}");
    }
}

/// Under the limits that ship, a filter on a measure and a top N over more members than are asked one by one are
/// applied: what the visual says why for is not a filter of every day.
#[test]
fn filters_over_many_members_are_applied() {
    let mut s = model(25_000);
    let at = page(&s).name.clone();
    let mut refused = Vec::new();
    let tables: [&[&str]; 5] = [
        &["Sales[Id]"],
        &["Sales[Id]", "Product[Category]"],
        &["Sales[Id]", "Sales[Day]", "Sales[Region]"],
        &["Product[Product]", "Sales[Day]", "Sales[Region]"],
        &["Product[Category]", "Product[Product]"],
    ];
    for by in tables {
        for value in ["[Total]", "[Mixed]", "[Last day]", ""] {
            let fields: Vec<&str> = by
                .iter()
                .copied()
                .chain(Some(value).filter(|v| !v.is_empty()))
                .collect();
            for filter in ["[Average]", "[Mixed]", "[Share]", "[R1]", "top"] {
                let mut p = match filter {
                    "top" => json!({"field": by[0], "top": 5, "by": "[Mixed]"}),
                    m => json!({"field": m, "op": "<", "value": 600}),
                };
                for dressed in [false, true] {
                    if dressed && value.is_empty() {
                        continue;
                    }
                    let v = add(
                        &mut s,
                        &at,
                        "tableEx",
                        fields
                            .iter()
                            .map(|f| json!({"role": "Values", "field": f}))
                            .collect(),
                    );
                    p["page"] = json!(at);
                    p["visual"] = json!(v);
                    run(&mut s, "visual.filter", p.clone());
                    if dressed {
                        let rule =
                            json!({"gradient": {"field": "[Cost]", "min": "#FFFFFF", "max": "#FF0000"}});
                        let p = json!({"page": at, "visual": v, "target": "background", "series": value, "rule": rule});
                        run(&mut s, "visual.conditional", p);
                    }
                    let d = asked(&s, &v);
                    if d["status"] != "ok" || !d["formatting_ignored_reason"].is_null() {
                        refused.push(format!(
                            "{fields:?} {filter} dressed {dressed}: {} {}",
                            d["reason"], d["formatting_ignored_reason"]
                        ));
                    }
                    run(&mut s, "visual.remove", json!({"page": at, "visual": v}));
                }
            }
        }
    }
    assert!(refused.is_empty(), "{}:\n{}", refused.len(), refused.join("\n"));
}

/// A top N filter by a column that the model no longer has is not left out: the visual says why, without a figure (no test failed
/// without it, G1154).
#[test]
fn a_top_filter_that_cannot_be_applied_leaves_no_figure() {
    let mut s = model(400);
    let at = page(&s).name.clone();
    let v = add(
        &mut s,
        &at,
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    let p = json!({"page": at, "visual": v, "field": "Sales[Product]", "top": 3, "by": "[Total]"});
    run(&mut s, "visual.filter", p);
    assert_eq!(asked(&s, &v)["status"], "ok");
    let visuals = s.report.as_mut().unwrap().pages[0].visuals.iter_mut();
    for of in visuals.filter(|x| x.name == v) {
        let stored = serde_json::to_string(&of.filter_config).unwrap();
        let gone = stored.replace("\"Property\":\"Product\"", "\"Property\":\"Gone\"");
        assert_ne!(stored, gone);
        of.filter_config = serde_json::from_str(&gone).unwrap();
    }
    // (what was shown is kept by the revision, which an edit by a command moves)
    run(&mut s, "dax.clear_cache", json!({}));
    let d = asked(&s, &v);
    assert_eq!(d["status"], "unsupported", "{d}");
    assert!(
        d["rows"].is_null() && d["reason"].to_string().contains("[Gone]"),
        "{d}"
    );
}
