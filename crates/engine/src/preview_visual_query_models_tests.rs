//! Visuals against the query that says the same, on models of every shape (G1328): an inactive relationship, a bridge, both
//! directions, blanks and keys without a match, a calculation group, a role, years and quarters, amounts to the cent, texts
//! that differ by case. Their rows are drawn from a seed.
//! Role: check visual query

use serde_json::json;

use super::clicks::end;
use super::kinds::{given, kind, ways};
use super::*;

/// A model: its name, the groups of its visuals, its own measures.
type Model = (
    &'static str,
    &'static [&'static [&'static str]],
    &'static [(&'static str, &'static str)],
);

const MODELS: [Model; 9] = [
    (
        "inactive",
        &[
            &["Cal[Month]", "Land[Zone]", "Sales[Kind]"],
            &["Sales[Kind]", "Cal[Month]"],
        ],
        &[
            (
                "Shipped",
                "CALCULATE([Total], USERELATIONSHIP(Sales[Ship], Cal[Day]))",
            ),
            ("Late", "[Shipped] - [Total]"),
            (
                "Shipped part",
                "DIVIDE([Shipped], CALCULATE([Shipped], ALLSELECTED()))",
            ),
        ],
    ),
    (
        "bridge",
        &[
            &["Seller[Team]", "Cal[Month]", "Land[Land]"],
            &["Land[Land]", "Seller[Seller]"],
            &["Seller[Seller]", "Sales[Kind]"],
        ],
        &[
            ("Sellers", "COUNTROWS(Seller)"),
            ("Each", "SUMX(VALUES(Seller[Seller]), [Total])"),
            (
                "Team part",
                "DIVIDE([Total], CALCULATE([Total], ALLSELECTED(Seller)))",
            ),
        ],
    ),
    (
        "both",
        &[
            &["Land[Land]", "Cal[Month]", "Sales[Kind]"],
            &["Land[Zone]", "Land[Land]"],
        ],
        &[
            ("Lands", "COUNTROWS(Land)"),
            ("Days", "COUNTROWS(Cal)"),
            ("Of zone", "CALCULATE([Lands], ALLSELECTED(Sales))"),
        ],
    ),
    (
        "unmatched",
        &[
            &["Land[Land]", "Sales[Kind]", "Cal[Month]"],
            &["Land[Zone]", "Sales[Land]"],
            &["Sales[Kind]", "Land[Zone]"],
        ],
        &[
            ("Lands", "DISTINCTCOUNT(Land[Land])"),
            ("Sold", "COUNT(Sales[Amount])"),
            ("Listed", "COUNTROWS(VALUES(Land[Zone]))"),
        ],
    ),
    (
        "items",
        &[
            &["Time[Name]", "Cal[Month]", "Land[Zone]"],
            &["Cal[Month]", "Time[Name]"],
            &["Land[Land]", "Time[Name]"],
        ],
        &[("Double", "[Total] * 2")],
    ),
    (
        "role",
        &[
            &["Land[Land]", "Cal[Month]", "Sales[Kind]"],
            &["Land[Zone]", "Sales[Kind]"],
        ],
        &[
            ("Lands", "COUNTROWS(Land)"),
            ("All lands", "COUNTROWS(ALL(Land))"),
        ],
    ),
    (
        "years",
        &[
            &["Cal[Year]", "Cal[Quarter]", "Cal[Month]"],
            &["Cal[Day]", "Land[Zone]"],
            &["Cal[Quarter]", "Sales[Kind]"],
        ],
        &[
            ("Last year", "CALCULATE([Total], SAMEPERIODLASTYEAR(Cal[Day]))"),
            ("Quarter", "TOTALQTD([Total], Cal[Day])"),
            ("Last day", "CLOSINGBALANCEMONTH([Total], Cal[Day])"),
        ],
    ),
    (
        "amounts",
        &[
            &["Cal[Month]", "Land[Land]", "Sales[Kind]"],
            &["Sales[Rate]", "Land[Zone]"],
        ],
        &[
            ("Paid", "SUMX(Sales, Sales[Amount] * Sales[Rate])"),
            ("Mean", "DIVIDE([Total], COUNTROWS(Sales))"),
            ("Least", "MIN(Sales[Amount])"),
        ],
    ),
    (
        "case",
        &[
            &["Land[Land]", "Sales[Kind]", "Cal[Month]"],
            &["Sales[Land]", "Cal[Month]"],
            &["Sales[Kind]", "Sales[Land]"],
        ],
        &[
            ("Names", "DISTINCTCOUNT(Sales[Land])"),
            ("Most", "MAX(Sales[Kind])"),
        ],
    ),
];

/// The model `of`, its rows drawn from `seed`.
fn made(of: &Model, seed: u32) -> Session {
    let (name, _, measures) = of;
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Crossed"}));
    run(&mut s, "report.new", json!({"pages": ["Main"]}));
    let mut seed = seed;
    let mut next = |n: u32| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 16) % n
    };
    let years: &[u32] = if *name == "years" { &[2023, 2024] } else { &[2024] };
    let months = if *name == "years" { 12 } else { 3 };
    let mut cal = String::from("Day,Year,Quarter,Month\n");
    for y in years {
        for m in 1..=months {
            for d in ["01", "10", "20"] {
                cal += &format!("{y}-{m:02}-{d},{y},Q{},{y}-{m:02}\n", (m - 1) / 3 + 1);
            }
        }
    }
    let (lands, kinds): (&[&str], &[&str]) = match *name {
        "unmatched" => (&["DE", "ES", "FR", "XX", ""], &["A", "B", "C", ""]),
        "case" => (&["DE", "de", "Fr", "FR", "it"], &["a", "A", "B", "b"]),
        _ => (&["DE", "ES", "FR", "IT"], &["A", "B", "C"]),
    };
    let day = |next: &mut dyn FnMut(u32) -> u32| {
        let y = years[next(years.len() as u32) as usize];
        format!(
            "{y}-{:02}-{}",
            next(months) + 1,
            ["01", "10", "20"][next(3) as usize]
        )
    };
    let mut sales = String::from("Day,Ship,Land,Kind,Amount,Rate\n");
    for _ in 0..36 {
        let (d, ship) = (day(&mut next), day(&mut next));
        let (land, kind) = (
            lands[next(lands.len() as u32) as usize],
            kinds[next(kinds.len() as u32) as usize],
        );
        let amount = match *name {
            "unmatched" if next(5) == 0 => String::new(),
            "amounts" => format!("{}.{:02}", next(40), next(100)),
            _ => (next(30) + 1).to_string(),
        };
        sales += &format!("{d},{ship},{land},{kind},{amount},1.{}\n", next(4) * 25);
    }
    let tables = [
        ("Cal", cal.as_str()),
        (
            "Land",
            "Land,Zone\nDE,North\nES,South\nFR,South\nIT,South\nNO,North\n",
        ),
        ("Sales", sales.as_str()),
        ("Seller", "Seller,Team\nAda,One\nBo,One\nCy,Two\nDi,Two\n"),
        (
            "Covers",
            "Who,Where\nAda,DE\nAda,FR\nBo,FR\nCy,ES\nCy,DE\nDi,NO\nBo,IT\n",
        ),
    ];
    let bridge = *name == "bridge";
    for (t, csv) in tables.iter().take(if bridge { 5 } else { 3 }) {
        run(&mut s, "table.import", json!({"name": t, "csv": csv}));
    }
    if *name == "amounts" {
        run(
            &mut s,
            "column.set",
            json!({"table": "Sales", "name": "Amount", "data_type": "decimal"}),
        );
    }
    let both = if *name == "both" { "both" } else { "single" };
    let mut links = vec![
        json!({"from": "Sales[Day]", "to": "Cal[Day]", "cross_filter": both}),
        json!({"from": "Sales[Land]", "to": "Land[Land]", "cross_filter": both}),
    ];
    if *name == "inactive" {
        links.push(json!({"from": "Sales[Ship]", "to": "Cal[Day]", "active": false}));
    }
    if bridge {
        links.push(json!({"from": "Covers[Where]", "to": "Land[Land]", "cross_filter": "both"}));
        links.push(json!({"from": "Covers[Who]", "to": "Seller[Seller]"}));
    }
    for l in links {
        run(&mut s, "relationship.add", l);
    }
    for (name, expression) in MEASURES.iter().chain(*measures) {
        let m = json!({"table": "Sales", "name": name, "expression": expression});
        run(&mut s, "measure.add", m);
    }
    let first = json!({"table": "Sales", "name": "First", "expression": "MIN(Sales[Day])"});
    run(&mut s, "measure.add", first);
    if *name == "items" {
        run(&mut s, "calculation_group.add", json!({"name": "Time"}));
        for (item, e) in [
            ("Now", "SELECTEDMEASURE()"),
            (
                "Part",
                "DIVIDE(SELECTEDMEASURE(), CALCULATE(SELECTEDMEASURE(), ALLSELECTED()))",
            ),
            (
                "Month before",
                "CALCULATE(SELECTEDMEASURE(), DATEADD(Cal[Day], -1, MONTH))",
            ),
        ] {
            let item = json!({"group": "Time", "name": item, "expression": e});
            run(&mut s, "calculation_item.add", item);
        }
    }
    if *name == "role" {
        run(&mut s, "role.add", json!({"name": "South"}));
        for (t, e) in [
            ("Land", "Land[Zone] = \"South\""),
            ("Sales", "Sales[Kind] <> \"C\""),
        ] {
            run(
                &mut s,
                "role.set_filter",
                json!({"role": "South", "table": t, "filter_expression": e}),
            );
        }
        run(
            &mut s,
            "view.interact",
            json!({"action": "view_as", "roles": ["South"]}),
        );
    }
    s
}

const SHAPES: [&str; 12] = [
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
    "donutChart",
    "bicraftMatrix",
];

fn on(models: &[usize]) {
    let seed = seed();
    let (mut wrong, mut compared) = (BTreeMap::new(), 0);
    for at in models {
        let model = &MODELS[*at];
        let mut s = made(model, seed);
        let measures: Vec<String> = model
            .2
            .iter()
            .chain(&MEASURES)
            .map(|(n, _)| format!("[{n}]"))
            .collect();
        for (k, name) in SHAPES.iter().enumerate() {
            let t = kind(name);
            for (p, by) in model.1.iter().enumerate() {
                for (g, filter) in given().iter().enumerate() {
                    for m in 0..measures.len() {
                        // (the measures of the model with every filter, the others in turn)
                        if m >= model.2.len() && !is_drawn(m + g * 3 + p * 5 + k, 17) {
                            continue;
                        }
                        let of = [0, 4, 9, 6].map(|i| measures[(m + i) % measures.len()].as_str());
                        for (w, shown) in ways(&t, by, &of).iter().enumerate() {
                            if !is_drawn(w + m + g + p, 5) {
                                continue;
                            }
                            let v = shown.add(&mut s, filter);
                            let d = asked(&s, &v);
                            let of = shown.compared(&mut s, filter, &d);
                            compared += 1;
                            if !of.is_empty() {
                                wrong.insert(format!("{}: {shown:?}, filter {}", model.0, filter.name), of);
                            }
                            run(&mut s, "visual.remove", json!({"page": "Main", "visual": v}));
                        }
                    }
                }
            }
        }
    }
    end(wrong, compared);
}

#[test]
fn visuals_have_the_figures_of_their_queries_on_an_inactive_link_a_bridge_and_both_directions() {
    on(&[0, 1, 2]);
}

#[test]
fn visuals_have_the_figures_of_their_queries_on_blanks_items_and_roles() {
    on(&[3, 4, 5]);
}

#[test]
fn visuals_have_the_figures_of_their_queries_on_years_amounts_and_case() {
    on(&[6, 7, 8]);
}
