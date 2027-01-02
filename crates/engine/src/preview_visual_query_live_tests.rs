//! Visuals over a source read live against the query that says the same over its rows imported (G1328), on the fake server
//! of the tests of DirectQuery: whether the source groups, joins, or only gives its rows.
//! Role: check visual query

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::clicks::end;
use super::kinds::{Shown, given, kind, ways};
use super::*;
use crate::direct_query::agg_tests::fold_tests::postgres::Source;
use crate::tempdir::TempDir;

/// The columns of the tables, each with its type.
const COLUMNS: [(&str, &[(&str, &str)]); 3] = [
    ("Cal", &[("Day", "dateTime"), ("Month", "string")]),
    ("Land", &[("Land", "string"), ("Zone", "string")]),
    (
        "Sales",
        &[
            ("Day", "dateTime"),
            ("Land", "string"),
            ("Kind", "string"),
            ("Amount", "int64"),
        ],
    ),
];

/// A source that holds the rows of `s`, and a session that reads it live, but for the tables `imported`.
pub(super) fn live(s: &mut Session, imported: &[&str]) -> ((Source, TempDir), Session) {
    let source = Source::start();
    let dir = TempDir::new("visual-live");
    let mut held = Vec::new();
    for (t, columns) in COLUMNS {
        let rows = super::kinds::answer(s, t);
        let of = |i: usize, ty: &str| -> Vec<CellValue> {
            let cell = |v: &Value| match (v, ty) {
                (Value::Null, _) => CellValue::Null,
                (Value::String(d), "dateTime") => {
                    CellValue::DateTime(crate::interact::iso_serial(d).unwrap())
                }
                (Value::String(x), _) => CellValue::Text(x.as_str().into()),
                (n, _) => CellValue::Int(n.as_f64().unwrap() as i64),
            };
            rows.iter().map(|r| cell(&r[i])).collect()
        };
        let columns: Vec<_> = columns
            .iter()
            .enumerate()
            .map(|(i, (n, ty))| (*n, *ty, of(i, ty)))
            .collect();
        held.push((t, columns));
    }
    let given: Vec<_> = held
        .iter()
        .map(|(t, c)| {
            (
                *t,
                c.iter()
                    .map(|(n, ty, v)| (*n, *ty, v.as_slice()))
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    source.hold(&given, false);
    let mut out = Session::new();
    source.allow(&mut out);
    run(&mut out, "model.new", json!({"name": "Live"}));
    for (t, columns) in COLUMNS {
        let m = format!(
            "let\n    Source = PostgreSQL.Database(\"{}\", \"shop\"),\n    T = Source{{[Schema=\"public\", Item=\"{t}\"]}}[Data]\nin\n    T",
            source.server()
        );
        let p = json!({"name": t, "partition": {"source_type": "m", "expression": m}});
        run(&mut out, "table.add", p);
        for (n, ty) in columns {
            let c = json!({"table": t, "name": n, "data_type": ty, "source_column": n});
            run(&mut out, "column.add", c);
        }
        if !imported.contains(&t) {
            run(
                &mut out,
                "table.set_storage_mode",
                json!({"table": t, "mode": "directQuery"}),
            );
        }
    }
    for (from, to) in [("Sales[Day]", "Cal[Day]"), ("Sales[Land]", "Land[Land]")] {
        run(&mut out, "relationship.add", json!({"from": from, "to": to}));
    }
    for (name, expression) in MEASURES.iter().chain(&SELECTED) {
        let m = json!({"table": "Sales", "name": name, "expression": expression});
        run(&mut out, "measure.add", m);
    }
    run(&mut out, "report.new", json!({"pages": ["Main"]}));
    let allow = json!({"allow_connectors": ["postgresql"]});
    if !imported.is_empty() {
        run(
            &mut out,
            "project.new",
            json!({"dir": dir.path(), "name": "Live"}),
        );
        run(&mut out, "model.refresh", allow.clone());
    }
    run(&mut out, "view.set_direct_query", allow);
    ((source, dir), out)
}

fn read_live(imported: &[&str]) {
    let mut s = sold();
    let first = json!({"table": "Sales", "name": "First", "expression": "MIN(Sales[Day])"});
    run(&mut s, "measure.add", first.clone());
    let (_source, mut over) = live(&mut s, imported);
    run(&mut over, "measure.add", first);
    if imported.contains(&"Land") {
        // (a relationship between a live table and an imported one has no side known to be one: as one of many to many)
        let link = json!({"from": "Sales[Land]", "to": "Land[Land]"});
        run(&mut s, "relationship.remove", link.clone());
        let mut many = link;
        many["from_cardinality"] = json!("many");
        many["to_cardinality"] = json!("many");
        many["cross_filter"] = json!("single");
        run(&mut s, "relationship.add", many);
    }
    let measures: Vec<String> = MEASURES.iter().map(|(n, _)| format!("[{n}]")).collect();
    let (mut wrong, mut compared) = (BTreeMap::new(), 0);
    let shapes = [
        "tableEx",
        "pivotTable",
        "lineChart",
        "clusteredColumnChart",
        "lineClusteredColumnComboChart",
        "cardVisual",
        "waterfallChart",
        "scatterChart",
        "slicer",
        "kpi",
    ];
    let pools: [&[&str]; 3] = [
        &["Cal[Month]", "Land[Land]", "Sales[Kind]"],
        &["Land[Zone]", "Land[Land]"],
        &["Sales[Kind]", "Cal[Month]"],
    ];
    for (k, name) in shapes.iter().enumerate() {
        let t = kind(name);
        for (p, by) in pools.iter().enumerate() {
            for (g, filter) in given().iter().enumerate() {
                for m in 0..measures.len() {
                    if !is_drawn(m + g * 3 + p * 5 + k, 5) {
                        continue;
                    }
                    let of = [0, 4, 9, 6].map(|i| measures[(m + i) % measures.len()].as_str());
                    for (w, shown) in ways(&t, by, &of).iter().enumerate() {
                        if !is_drawn(w + m + g + p, 5) {
                            continue;
                        }
                        let v = shown.add(&mut over, filter);
                        // (the three ways a source is read: its groups, the rows of a join, the rows alone)
                        over.direct_query.joined = compared % 3 != 0;
                        over.direct_query.rows_only = compared % 7 == 6;
                        let d = asked(&over, &v);
                        let of = shown.compared(&mut s, filter, &d);
                        compared += 1;
                        if !of.is_empty() {
                            wrong.insert(format!("{shown:?}, filter {}", filter.name), of);
                        }
                        run(&mut over, "visual.remove", json!({"page": "Main", "visual": v}));
                    }
                }
            }
        }
    }
    end(wrong, compared);
}

#[test]
fn visuals_read_live_have_the_figures_of_their_queries() {
    read_live(&[]);
}

#[test]
fn visuals_read_live_beside_imported_tables_have_the_figures_of_their_queries() {
    read_live(&["Land"]);
}

/// What is selected of one table, under a filter on a measure or pairs included, in visuals read live: the pairs stay whole (G1487).
#[test]
fn what_is_selected_beside_pairs_read_live_is_that_of_the_query() {
    let mut s = sold();
    let (_source, mut over) = live(&mut s, &[]);
    let (mut wrong, mut compared) = (BTreeMap::new(), 0);
    let pairs = json!([
        [{"c": 0, "v": "2024-01"}, {"c": 1, "v": "DE"}],
        [{"c": 0, "v": "2024-02"}, {"c": 1, "v": "FR"}],
        [{"c": 0, "v": "2024-03"}, {"c": 1, "v": "DE"}]
    ]);
    let set = "TREATAS({(\"2024-01\", \"DE\"), (\"2024-02\", \"FR\"), (\"2024-03\", \"DE\")}, Cal[Month], Land[Land])";
    let running = MEASURES.iter().filter(|(n, _)| *n == "Running");
    let measures: Vec<_> = SELECTED.iter().chain(running).collect();
    for (name, roles) in [
        ("tableEx", ["Values", "Values", "Values"]),
        ("pivotTable", ["Rows", "Columns", "Values"]),
        ("clusteredColumnChart", ["Category", "Series", "Y"]),
    ] {
        for (m, _) in &measures {
            for filter in &given() {
                for included in [false, true] {
                    let shown = Shown {
                        kind: name.into(),
                        by: vec![
                            (roles[0].into(), "Cal[Month]".into()),
                            (roles[1].into(), "Land[Land]".into()),
                        ],
                        values: vec![(roles[2].into(), format!("[{m}]"))],
                    };
                    let v = shown.add(&mut over, filter);
                    let mut under = filter.clone();
                    if included {
                        let of = json!({"page": "Main", "visual": v, "points": pairs});
                        run(&mut over, "visual.include", of);
                        under.sets.push(set.into());
                    }
                    over.direct_query.joined = compared % 3 != 0;
                    over.direct_query.rows_only = compared % 7 == 6;
                    let told = shown.compared(&mut s, &under, &asked(&over, &v));
                    compared += 1;
                    if !told.is_empty() {
                        let case = format!("{shown:?}, filter {}, included {included}", filter.name);
                        wrong.insert(case, told);
                    }
                    run(&mut over, "visual.remove", json!({"page": "Main", "visual": v}));
                }
            }
        }
    }
    end(wrong, compared);
}

/// A click lights up, in a visual read live, what its query says.
#[test]
fn visuals_read_live_have_the_figures_of_their_queries_under_a_click() {
    let mut s = sold();
    let first = json!({"table": "Sales", "name": "First", "expression": "MIN(Sales[Day])"});
    run(&mut s, "measure.add", first.clone());
    let (_source, mut over) = live(&mut s, &[]);
    run(&mut over, "measure.add", first);
    super::clicks::on_clicks(&mut over, Some(&mut s), (0, 6), 6);
}

/// The days of pairs of a month and a land, read live (G1494).
#[test]
fn a_visual_by_day_under_pairs_read_live_has_the_days_of_its_own_pairs() {
    let mut s = sold();
    let (_source, mut over) = live(&mut s, &[]);
    super::clicks::days_of_pairs(&mut over, Some(&mut s));
}

/// The months of pairs under a filter on the land, read live (G1489).
#[test]
fn a_visual_by_month_under_pairs_and_a_filter_read_live_has_its_own_months() {
    let mut s = sold();
    let (_source, mut over) = live(&mut s, &[]);
    super::clicks::dates_of_pairs(&mut over);
}
