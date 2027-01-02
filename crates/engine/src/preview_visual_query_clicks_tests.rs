//! What a click in a visual does to every other kind of visual, against the query that says the same (G1328): one mark,
//! several marks over two tables, beside a slicer and a filter of the page; the figures of a visual that is filtered, the lit
//! part of one that is highlighted; then Include and Exclude. What a click is in a query is in
//! docs/dev/interaction-oracle.md (rules 1, 10 and 11).
//! Role: check visual query

use serde_json::{Value, json};

use super::kinds::{Given, Shown, answer, given, grouped, kind, kinds, ways};
use super::*;

/// A click: the visual clicked in, the marks, and the filter it is.
struct Click {
    name: &'static str,
    source: &'static str,
    marks: &'static [&'static [&'static str]],
    set: &'static str,
}

const CLICKS: [Click; 4] = [
    Click {
        name: "a zone",
        source: "zones",
        marks: &[&["South"]],
        set: "TREATAS({\"South\"}, Land[Zone])",
    },
    Click {
        name: "two months",
        source: "months",
        marks: &[&["2024-01"], &["2024-03"]],
        set: "TREATAS({\"2024-01\", \"2024-03\"}, Cal[Month])",
    },
    Click {
        name: "a pair",
        source: "pairs",
        marks: &[&["2024-02", "DE"]],
        set: "TREATAS({(\"2024-02\", \"DE\")}, Cal[Month], Land[Land])",
    },
    Click {
        name: "three pairs",
        source: "pairs",
        marks: &[&["2024-01", "DE"], &["2024-02", "FR"], &["2024-03", "DE"]],
        set: "TREATAS({(\"2024-01\", \"DE\"), (\"2024-02\", \"FR\"), (\"2024-03\", \"DE\")}, Cal[Month], Land[Land])",
    },
];

fn limits() -> crate::SnapshotLimits {
    crate::SnapshotLimits {
        data_budget_ms: 120_000,
        validate: false,
        ..Default::default()
    }
}

/// The data of each visual of the page `Main`, by name.
pub(super) fn shown(s: &Session) -> BTreeMap<String, Value> {
    let snap = s.snapshot_with(&limits());
    let visuals = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
    let of = |v: &Value| (v["name"].as_str().unwrap().to_string(), v["data"].clone());
    visuals.iter().map(of).collect()
}

/// What is lit of the visual `of`, whose data is `d`, otherwise than its query says under the click `set`.
fn lit(s: &mut Session, of: &Shown, g: &Given, d: &Value, set: &str) -> Vec<String> {
    let (by, sets) = (of.all(), of.sets(g));
    if of.kind == "decompositionTreeVisual" {
        // (its root alone is shown)
        let m = &of.values[0].1;
        let q = grouped(
            &[],
            &sets,
            &[("h".into(), format!("CALCULATE({m}, KEEPFILTERS({set}))"))],
        );
        let want = answer(s, &q).first().map(|r| r[0].clone()).unwrap_or_default();
        let got = &d["highlights"][0][of.by.len()];
        let one = |v: &Value| told([vec![v]].into_iter());
        return match one(got) == one(&want) {
            true => Vec::new(),
            false => vec![format!("the root lit: {got} is not {want} of {q}")],
        };
    }
    let n = of.by.len();
    // (the line of a combo with a legend is lit by category, apart)
    let line = |r: &str| {
        r == "Y2" && of.by.iter().any(|(r, _)| r == "Series") && of.values.iter().any(|(r, _)| r == "Y")
    };
    let drawn: Vec<usize> = (0..of.values.len()).filter(|i| !line(&of.values[*i].0)).collect();
    let mut values: Vec<(String, String)> = Vec::new();
    for (i, (_, m)) in of.values.iter().enumerate() {
        values.push((format!("v{i}"), m.clone()));
    }
    for i in &drawn {
        let m = &of.values[*i].1;
        values.push((
            format!("h{i}"),
            format!("IGNORE(CALCULATE({m}, KEEPFILTERS({set})))"),
        ));
    }
    let q = grouped(&by, &sets, &values);
    let want = answer(s, &q);
    let (rows, lit) = (&d["rows"], &d["highlights"]);
    let Some(lit) = lit.as_array() else {
        return vec![format!("nothing says what is lit: {d}")];
    };
    let at: Vec<usize> = by
        .iter()
        .map(|c| of.by.iter().position(|(_, x)| x == c).unwrap())
        .collect();
    let got = rows.as_array().unwrap().iter().zip(lit).map(|(r, h)| {
        let groups = at.iter().map(|i| &r[*i]);
        groups.chain(drawn.iter().map(|i| &h[n + i])).collect::<Vec<_>>()
    });
    let held = told(
        rows.as_array()
            .unwrap()
            .iter()
            .map(|r| at.iter().map(|i| &r[*i]).collect()),
    );
    let want = want.iter().map(|r| {
        let groups = r.iter().take(by.len());
        groups
            .chain(r.iter().skip(by.len() + of.values.len()))
            .collect::<Vec<_>>()
    });
    // (the rows themselves are compared without a click)
    let want = want.filter(|r| held.contains(&told([r[..by.len()].to_vec()].into_iter())[0]));
    let (got, want) = (told(got), told(want));
    match got == want {
        true => Vec::new(),
        false => vec![format!("lit: {got:?}\n   is not {want:?}\n   of {q}")],
    }
}

/// [`on_clicks`] of a part of the measures, each `step` of the filters.
fn clicked(part: usize, parts: usize) {
    let mut s = sold();
    let m = json!({"table": "Sales", "name": "First", "expression": "MIN(Sales[Day])"});
    run(&mut s, "measure.add", m);
    on_clicks(&mut s, None, (part, parts), 7);
}

/// Compares every kind of visual of `s` under each click with its query, asked of `right` (the same rows imported) or of `s`.
pub(super) fn on_clicks(
    s: &mut Session,
    mut right: Option<&mut Session>,
    (part, parts): (usize, usize),
    step: usize,
) {
    let measures: Vec<String> = MEASURES.iter().map(|(n, _)| format!("[{n}]")).collect();
    let (mut wrong, mut compared) = (BTreeMap::new(), 0);
    let around = [
        ("alone", None, None),
        ("a slicer", Some("South"), None),
        ("a slicer and the page", Some("South"), Some(["A", "B"])),
    ];
    for m in 0..measures.len() {
        if m % parts != part {
            continue;
        }
        let of = [0, 5, 11, 7].map(|i| measures[(m + i) % measures.len()].as_str());
        for (g, filter) in given().iter().enumerate() {
            if !is_drawn(m / parts + g, step) {
                continue;
            }
            let at = |s: &mut Session, kind: &str, f: &[(&str, &str)]| add(s, "Main", kind, fields(f));
            let mut sources = BTreeMap::new();
            let zones = [("Category", "Land[Zone]"), ("Y", "[Total]")];
            sources.insert("zones", at(s, "clusteredColumnChart", &zones));
            let months = [("Category", "Cal[Month]"), ("Y", "[Total]")];
            sources.insert("months", at(s, "barChart", &months));
            let pairs = [
                ("Values", "Cal[Month]"),
                ("Values", "Land[Land]"),
                ("Values", "[Total]"),
            ];
            sources.insert("pairs", at(s, "tableEx", &pairs));
            let slicer = at(s, "slicer", &[("Values", "Land[Zone]")]);
            let mut targets = Vec::new();
            for (k, t) in kinds().iter().enumerate() {
                // (another slicer lists what it may choose)
                let pools: [&[&str]; 2] = [
                    &["Cal[Month]", "Land[Land]", "Sales[Kind]"],
                    &["Land[Zone]", "Sales[Kind]"],
                ];
                let by = pools[(k + m + g) % 2];
                let ways = ways(t, by, &of);
                let Some(w) = ways.get((k + m * 3 + g) % ways.len().max(1)) else {
                    continue;
                };
                targets.push((w.add(s, filter), w.clone()));
            }
            for (name, zone, kept) in &around {
                let mut all = filter.clone();
                if let Some(zone) = zone {
                    let set =
                        json!({"action": "slicer_set", "page": "Main", "visual": slicer, "values": [zone]});
                    run(s, "view.interact", set);
                    all.sets.push(format!("TREATAS({{\"{zone}\"}}, Land[Zone])"));
                }
                if let Some(kept) = kept {
                    run(
                        s,
                        "page.filter",
                        json!({"page": "Main", "field": "Sales[Kind]", "in": kept}),
                    );
                    all.sets.push("TREATAS({\"A\", \"B\"}, Sales[Kind])".into());
                }
                for (i, c) in CLICKS.iter().enumerate() {
                    // (each click in each case, not each beside each of the others)
                    if !is_drawn(m + g + i + name.len(), 2) {
                        continue;
                    }
                    let source = &sources[c.source];
                    for (i, mark) in c.marks.iter().enumerate() {
                        let point: Vec<Value> = mark
                            .iter()
                            .enumerate()
                            .map(|(c, v)| json!({"c": c, "v": v}))
                            .collect();
                        let click = json!({"action": "select", "page": "Main", "visual": source, "point": point, "ctrl": i > 0});
                        run(s, "view.interact", click);
                    }
                    let data = shown(s);
                    let nothing =
                        json!({"action": "select", "page": "Main", "visual": source, "point": null});
                    run(s, "view.interact", nothing);
                    for (v, of) in &targets {
                        let d = &data[v];
                        let page = &s.report.as_ref().unwrap().pages[0];
                        let lights = page
                            .visuals
                            .iter()
                            .find(|x| &x.name == v)
                            .map(crate::interact::can_highlight);
                        let told = if lights == Some(true) && !of.values.is_empty() {
                            let mut told = of.compared(right.as_deref_mut().unwrap_or(s), &all, d);
                            told.extend(lit(right.as_deref_mut().unwrap_or(s), of, &all, d, c.set));
                            told
                        } else {
                            let mut under = all.clone();
                            under.sets.push(c.set.into());
                            of.compared(right.as_deref_mut().unwrap_or(s), &under, d)
                        };
                        compared += 1;
                        if !told.is_empty() {
                            let case = format!("{of:?}, filter {}, {name}, {} clicked", filter.name, c.name);
                            wrong.insert(case, told);
                        }
                    }
                }
            }
            run(s, "view.interact", json!({"action": "reset"}));
            run(s, "page.clear_filters", json!({"page": "Main"}));
            let all: Vec<String> = s.report.as_ref().unwrap().pages[0]
                .visuals
                .iter()
                .map(|v| v.name.clone())
                .collect();
            for v in all {
                run(s, "visual.remove", json!({"page": "Main", "visual": v}));
            }
        }
    }
    end(wrong, compared);
}

/// Fails with the first of what is `wrong`.
pub(super) fn end(wrong: BTreeMap<String, Vec<String>>, compared: usize) {
    let n = wrong.len();
    let some: Vec<_> = wrong.into_iter().take(12).collect();
    assert!(
        n == 0,
        "{n} of {compared} visuals differ from their query: {some:#?}"
    );
}

#[test]
fn every_kind_has_the_figures_of_its_query_under_a_click_1() {
    clicked(0, 3);
}

#[test]
fn every_kind_has_the_figures_of_its_query_under_a_click_2() {
    clicked(1, 3);
}

#[test]
fn every_kind_has_the_figures_of_its_query_under_a_click_3() {
    clicked(2, 3);
}

/// Include keeps the pairs picked in a visual, Exclude leaves them out, under each measure: one that changes a column of
/// theirs too.
#[test]
fn pairs_included_and_excluded_are_those_of_the_query() {
    let mut s = sold();
    let (mut wrong, mut compared) = (BTreeMap::new(), 0);
    let pairs = "{(\"2024-01\", \"DE\"), (\"2024-02\", \"FR\"), (\"2024-03\", \"IT\")}";
    let without = format!(
        "FILTER(KEEPFILTERS(CROSSJOIN(VALUES(Cal[Month]), VALUES(Land[Land]))), NOT ((Cal[Month], Land[Land]) IN {pairs}))"
    );
    let of = [
        (
            "visual.include",
            format!("TREATAS({pairs}, Cal[Month], Land[Land])"),
        ),
        ("visual.exclude", without),
    ];
    let shapes: [(&str, [&str; 2]); 5] = [
        ("tableEx", ["Values", "Values"]),
        ("pivotTable", ["Rows", "Rows"]),
        ("pivotTable", ["Rows", "Columns"]),
        ("lineChart", ["Category", "Series"]),
        ("lineClusteredColumnComboChart", ["Category", "Series"]),
    ];
    for (k, roles) in shapes {
        for (name, _) in MEASURES.iter().chain(&SELECTED) {
            for (command, set) in &of {
                for filter in given()
                    .iter()
                    .filter(|g| ["none", "both", "fact"].contains(&g.name))
                {
                    let t = kind(k);
                    let value = t
                        .data_roles
                        .iter()
                        .find(|r| r.kind != bicraft_visuals::RoleKind::Grouping);
                    let mut shown = Shown {
                        kind: k.into(),
                        by: vec![
                            (roles[0].into(), "Cal[Month]".into()),
                            (roles[1].into(), "Land[Land]".into()),
                        ],
                        values: vec![(value.unwrap().name.clone(), format!("[{name}]"))],
                    };
                    if k.ends_with("ComboChart") {
                        shown.values.push(("Y2".into(), "[Average]".into()));
                        if *name == "Average" {
                            continue;
                        }
                    }
                    let v = shown.add(&mut s, filter);
                    let points = json!([
                        [{"c": 0, "v": "2024-01"}, {"c": 1, "v": "DE"}],
                        [{"c": 0, "v": "2024-02"}, {"c": 1, "v": "FR"}],
                        [{"c": 0, "v": "2024-03"}, {"c": 1, "v": "IT"}]
                    ]);
                    run(
                        &mut s,
                        command,
                        json!({"page": "Main", "visual": v, "points": points}),
                    );
                    let mut under = filter.clone();
                    under.sets.push(set.clone());
                    let d = asked(&s, &v);
                    let told = shown.compared(&mut s, &under, &d);
                    compared += 1;
                    if !told.is_empty() {
                        wrong.insert(format!("{command} {shown:?}, filter {}", filter.name), told);
                    }
                    run(&mut s, "visual.remove", json!({"page": "Main", "visual": v}));
                }
            }
        }
    }
    end(wrong, compared);
}

/// The levels of a tree are its value by their column, under the members chosen above them.
#[test]
fn the_levels_of_a_tree_are_those_of_its_queries() {
    let mut s = sold();
    let (mut wrong, mut compared) = (BTreeMap::new(), 0);
    for (name, _) in MEASURES {
        // (what a filter on a measure keeps of each level is not known: G1479)
        for filter in given().iter().filter(|g| g.over.is_none()) {
            let m = format!("[{name}]");
            let of = Shown {
                kind: "decompositionTreeVisual".into(),
                by: ["Cal[Month]", "Land[Land]"]
                    .map(|c| ("ExplainBy".into(), c.into()))
                    .to_vec(),
                values: vec![("Analyze".into(), m.clone())],
            };
            let v = of.add(&mut s, filter);
            for (level, column) in [(0, 0), (1, 1)] {
                let open = json!({"action": "decomp_expand", "page": "Main", "visual": v, "level": level,
                                  "value": "2024-02", "column": column});
                run(&mut s, "view.interact", open);
            }
            let d = shown(&s).remove(&v).unwrap();
            let sets = of.sets(filter);
            let under = [&sets[..], &["TREATAS({\"2024-02\"}, Cal[Month])".to_string()]].concat();
            let rows = d["rows"].as_array().unwrap();
            // (a row of the second level has the member above it too)
            for (at, sets) in [(0, &sets), (1, &under)] {
                let c = &of.by[at].1;
                let q = grouped(&[c], sets, &[("v".into(), m.clone())]);
                let want = told(answer(&mut s, &q).iter().map(|r| r.iter().collect()));
                let level = rows
                    .iter()
                    .filter(|r| !r[at].is_null() && (at == 1 || r[1].is_null()));
                let got = told(level.map(|r| vec![&r[at], &r[2]]));
                compared += 1;
                if got != want {
                    let case = format!("{name}, filter {}, level {at}", filter.name);
                    wrong.insert(case, vec![format!("{got:?} is not {want:?} of {q}: {d}")]);
                }
            }
            run(&mut s, "view.interact", json!({"action": "reset"}));
            run(&mut s, "visual.remove", json!({"page": "Main", "visual": v}));
        }
    }
    end(wrong, compared);
}

/// Under pairs of a month and a land, a visual by day and zone has the days of a month kept with a land of that zone, and no other
/// (G1494): the pairs clicked in another visual, or filtered on the page. The judge lists no group: every day beside every land.
pub(super) fn days_of_pairs(s: &mut Session, mut right: Option<&mut Session>) {
    let (mut wrong, mut compared) = (BTreeMap::new(), 0);
    let pairs = add(
        s,
        "Main",
        "tableEx",
        fields(&[
            ("Values", "Cal[Month]"),
            ("Values", "Land[Land]"),
            ("Values", "[Total]"),
        ]),
    );
    let click = CLICKS.iter().find(|c| c.name == "three pairs").unwrap();
    let held =
        "(Cal[Month], Land[Land]) IN {(\"2024-01\", \"DE\"), (\"2024-02\", \"FR\"), (\"2024-03\", \"DE\")}";
    let shapes: [(&str, [&str; 3]); 3] = [
        ("tableEx", ["Values", "Values", "Values"]),
        ("pivotTable", ["Rows", "Columns", "Values"]),
        ("pivotTable", ["Rows", "Rows", "Values"]),
    ];
    for (kind, roles) in shapes {
        for by in [
            ["Cal[Day]", "Land[Zone]"],
            ["Land[Land]", "Cal[Day]"],
            ["Cal[Month]", "Land[Zone]"],
        ] {
            for m in ["One", "Until", "Running", "Every", "Total", "Chosen lands"] {
                let of = Shown {
                    kind: kind.into(),
                    by: vec![(roles[0].into(), by[0].into()), (roles[1].into(), by[1].into())],
                    values: vec![(roles[2].into(), format!("[{m}]"))],
                };
                let none = given().into_iter().find(|g| g.name == "none").unwrap();
                let v = of.add(s, &none);
                for (i, mark) in click.marks.iter().enumerate() {
                    let point: Vec<Value> = mark
                        .iter()
                        .enumerate()
                        .map(|(c, v)| json!({"c": c, "v": v}))
                        .collect();
                    let click = json!({"action": "select", "page": "Main", "visual": pairs, "point": point, "ctrl": i > 0});
                    run(s, "view.interact", click);
                }
                s.direct_query.joined = compared % 3 != 0;
                s.direct_query.rows_only = compared % 7 == 6;
                let d = shown(s).remove(&v).unwrap();
                // (and as a long table is read, its first rows in order)
                super::super::set_first_rows(Some(true));
                let first = shown(s).remove(&v).unwrap();
                super::super::set_first_rows(None);
                let judge = right.as_deref_mut().unwrap_or(s);
                let mut under = none.clone();
                under.sets.push(click.set.into());
                let mut told_wrong = of.compared(judge, &under, &d);
                let listed = |d: &Value| {
                    let rows = d["rows"].as_array().unwrap();
                    told(rows.iter().map(|r| r.as_array().unwrap().iter().collect()))
                };
                if listed(&first) != listed(&d) {
                    told_wrong.push(format!("the first rows {} are not {}", first["rows"], d["rows"]));
                }
                if m == "One" {
                    let q = format!(
                        "DISTINCT(SELECTCOLUMNS(FILTER(CROSSJOIN(Cal, Land), {held}), \"a\", {}, \"b\", {}))",
                        by[0], by[1]
                    );
                    let want = told(answer(judge, &q).iter().map(|r| r.iter().collect()));
                    let rows = d["rows"].as_array().unwrap();
                    let got = told(
                        rows.iter()
                            .map(|r| r.as_array().unwrap().iter().take(2).collect()),
                    );
                    if got != want {
                        told_wrong.push(format!("the groups {got:?} are not {want:?}"));
                    }
                }
                compared += 1;
                if !told_wrong.is_empty() {
                    wrong.insert(format!("{of:?}"), told_wrong);
                }
                run(s, "view.interact", json!({"action": "reset"}));
                run(s, "visual.remove", json!({"page": "Main", "visual": v}));
            }
        }
    }
    end(wrong, compared);
}

#[test]
fn a_visual_by_day_under_pairs_of_months_has_the_days_of_its_own_pairs() {
    days_of_pairs(&mut sold(), None);
}

/// Pairs of a month and a land included or excluded, of which the visual shows the days next: an exclusion lists no values, and is held
/// to the groups as it is (G1494).
#[test]
fn pairs_included_and_excluded_hold_for_the_days_of_a_month() {
    let mut s = sold();
    let (mut wrong, mut compared) = (BTreeMap::new(), 0);
    let pairs = "(Cal[Month], Land[Land]) IN {(\"2024-01\", \"DE\"), (\"2024-02\", \"FR\")}";
    for (command, held) in [
        ("visual.include", pairs.to_string()),
        ("visual.exclude", format!("NOT ({pairs})")),
    ] {
        for (kind, roles) in [
            ("tableEx", ["Values", "Values", "Values"]),
            ("pivotTable", ["Rows", "Columns", "Values"]),
            ("lineChart", ["Category", "Series", "Y"]),
        ] {
            for m in ["One", "Until"] {
                let of = [
                    (roles[0], "Cal[Month]"),
                    (roles[1], "Land[Land]"),
                    (roles[2], &format!("[{m}]")),
                ];
                let v = add(&mut s, "Main", kind, fields(&of));
                let points = json!([
                    [{"c": 0, "v": "2024-01"}, {"c": 1, "v": "DE"}],
                    [{"c": 0, "v": "2024-02"}, {"c": 1, "v": "FR"}]
                ]);
                let asked_for = json!({"page": "Main", "visual": v, "points": points});
                run(&mut s, command, asked_for);
                let month = json!({"page": "Main", "visual": v, "role": roles[0], "field": "Cal[Month]"});
                run(&mut s, "visual.unbind", month);
                let day =
                    json!({"page": "Main", "visual": v, "role": roles[0], "field": "Cal[Day]", "index": 0});
                run(&mut s, "visual.bind", day);
                let q = format!(
                    "ADDCOLUMNS(DISTINCT(SELECTCOLUMNS(FILTER(CROSSJOIN(Cal, Land), {held}), Cal[Day], Land[Land])), \"v\", 1)"
                );
                let want = told(answer(&mut s, &q).iter().map(|r| r.iter().take(2).collect()));
                let d = asked(&s, &v);
                // (the field bound last is the last column)
                let columns = d["columns"].as_array().unwrap();
                let at = ["Day", "Land"].map(|n| columns.iter().position(|c| c["name"] == n).unwrap());
                let rows = d["rows"].as_array().unwrap();
                let got = told(rows.iter().map(|r| at.iter().map(|i| &r[*i]).collect()));
                // (the sum until a day has no value before the first sale)
                let fits = match m {
                    "One" => got == want,
                    _ => !got.is_empty() && got.iter().all(|r| want.contains(r)),
                };
                compared += 1;
                if !fits {
                    wrong.insert(
                        format!("{command} {kind} [{m}]"),
                        vec![format!("{got:?} is not {want:?}: {d}")],
                    );
                }
                run(&mut s, "visual.remove", json!({"page": "Main", "visual": v}));
            }
        }
    }
    end(wrong, compared);
}

/// Under the same pairs and a filter on the zone, a visual by month or by day alone has those kept with a land of that zone, and no
/// other (G1489), its first rows too. The judge lists no group.
pub(super) fn dates_of_pairs(s: &mut Session) {
    let (mut wrong, mut compared) = (BTreeMap::new(), 0);
    let pairs = add(
        s,
        "Main",
        "tableEx",
        fields(&[
            ("Values", "Cal[Month]"),
            ("Values", "Land[Land]"),
            ("Values", "[Total]"),
        ]),
    );
    let click = CLICKS.iter().find(|c| c.name == "three pairs").unwrap();
    let held =
        "(Cal[Month], Land[Land]) IN {(\"2024-01\", \"DE\"), (\"2024-02\", \"FR\"), (\"2024-03\", \"DE\")}";
    for (name, zone) in [("none", ""), ("column", " && Land[Zone] = \"South\"")] {
        let filter = given().into_iter().find(|g| g.name == name).unwrap();
        for (kind, roles) in [
            ("tableEx", ["Values", "Values"]),
            ("pivotTable", ["Rows", "Values"]),
        ] {
            for by in ["Cal[Month]", "Cal[Day]"] {
                let of = Shown {
                    kind: kind.into(),
                    by: vec![(roles[0].into(), by.into())],
                    values: vec![(roles[1].into(), "[One]".into())],
                };
                let v = of.add(s, &filter);
                for (i, mark) in click.marks.iter().enumerate() {
                    let point = mark.iter().enumerate();
                    let point: Vec<Value> = point.map(|(c, v)| json!({"c": c, "v": v})).collect();
                    let click = json!({"action": "select", "page": "Main", "visual": pairs, "point": point, "ctrl": i > 0});
                    run(s, "view.interact", click);
                }
                let q = format!(
                    "DISTINCT(SELECTCOLUMNS(FILTER(CROSSJOIN(Cal, Land), {held}{zone}), \"a\", {by}))"
                );
                let want = told(answer(s, &q).iter().map(|r| r.iter().collect()));
                for first in [None, Some(true)] {
                    super::super::set_first_rows(first);
                    let d = shown(s).remove(&v).unwrap();
                    super::super::set_first_rows(None);
                    let rows = d["rows"].as_array().unwrap();
                    let got = told(
                        rows.iter()
                            .map(|r| r.as_array().unwrap().iter().take(1).collect()),
                    );
                    compared += 1;
                    if got != want {
                        let case = format!("{of:?}, filter {name}, first rows {first:?}");
                        wrong.insert(case, vec![format!("{got:?} are not {want:?}")]);
                    }
                }
                run(s, "view.interact", json!({"action": "reset"}));
                run(s, "visual.remove", json!({"page": "Main", "visual": v}));
            }
        }
    }
    end(wrong, compared);
}

#[test]
fn a_visual_by_month_under_pairs_and_a_filter_on_the_land_has_its_own_months() {
    dates_of_pairs(&mut sold());
}
