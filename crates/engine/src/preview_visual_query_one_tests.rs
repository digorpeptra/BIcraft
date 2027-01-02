//! Visuals of a model that does not say its value filters are independent (G1501, G1489): two filters of a visual, a slicer and a
//! filter of the page on columns of one table are one filter, in every kind of visual, over tables imported or read live, and the
//! part that a click lights up is not. Against the queries that say the same.
//! Role: check visual query

use serde_json::{Value, json};

use super::clicks::end;
use super::kinds::{Given, Shown, answer, grouped, kinds, ways};
use super::live::live;
use super::*;

/// Measures that take away one of two columns filtered, both, or a table; and one that reads what is left of the other.
const TAKEN: [(&str, &str); 7] = [
    ("Any zone", "CALCULATE([Total], ALL(Land[Zone]))"),
    ("Any land", "CALCULATE([Total], REMOVEFILTERS(Land[Land]))"),
    (
        "Of months",
        "DIVIDE([Total], CALCULATE([Total], ALLEXCEPT(Cal, Cal[Day])))",
    ),
    ("Any day", "CALCULATE([Total], ALL(Cal[Day]))"),
    (
        "Zones left",
        "COUNTROWS(CALCULATETABLE(VALUES(Land[Zone]), ALL(Land[Land])))",
    ),
    ("Any kind", "CALCULATE([Total], ALL(Sales[Kind]))"),
    (
        "Each zone",
        "SUMX(VALUES(Land[Zone]), CALCULATE([Total], ALL(Land[Land])))",
    ),
];

/// The filters, each with two or three of one table, of which some combinations are not there.
fn given() -> Vec<Given> {
    let of = |name, cards: Value, sets: &[&str], over| Given {
        name,
        cards: cards.as_array().unwrap().clone(),
        sets: sets.iter().map(|s| s.to_string()).collect(),
        first: false,
        over,
    };
    let lands = "TREATAS({\"DE\", \"FR\"}, Land[Land])";
    let zone = "TREATAS({\"South\"}, Land[Zone])";
    vec![
        of(
            "a zone and lands",
            json!([{"field": "Land[Zone]", "in": ["South"]}, {"field": "Land[Land]", "in": ["DE", "FR"]}]),
            &[zone, lands],
            None,
        ),
        of(
            "months and a day",
            json!([{"field": "Cal[Month]", "in": ["2024-01", "2024-02"]}, {"field": "Cal[Day]", "in": ["2024-01-10", "2024-03-10"]}]),
            &[
                "TREATAS({\"2024-01\", \"2024-02\"}, Cal[Month])",
                "TREATAS({DATE(2024, 1, 10), DATE(2024, 3, 10)}, Cal[Day])",
            ],
            None,
        ),
        of(
            "of the facts",
            json!([{"field": "Sales[Kind]", "in": ["A", "B"]}, {"field": "Sales[Land]", "in": ["DE", "ES"]}]),
            &[
                "TREATAS({\"A\", \"B\"}, Sales[Kind])",
                "TREATAS({\"DE\", \"ES\"}, Sales[Land])",
            ],
            None,
        ),
        of(
            "and a measure",
            json!([{"field": "Land[Zone]", "in": ["South"]}, {"field": "Land[Land]", "in": ["DE", "FR"]},
                   {"field": "[Total]", "op": ">", "value": 20}]),
            &[zone, lands],
            Some(20),
        ),
    ]
}

/// A session of [`sold`] whose model says nothing of its value filters, with the measures of [`TAKEN`].
fn joined(mut s: Session) -> Session {
    let m = s.model.as_mut().unwrap();
    assert!(m.extra.remove("valueFilterBehavior").is_some());
    let first = ("First", "MIN(Sales[Day])");
    for (name, expression) in TAKEN.iter().chain([&first]) {
        let m = json!({"table": "Sales", "name": name, "expression": expression});
        run(&mut s, "measure.add", m);
    }
    s
}

fn measures() -> Vec<String> {
    TAKEN.iter().map(|(n, _)| format!("[{n}]")).collect()
}

const POOLS: [&[&str]; 3] = [
    &["Land[Land]", "Cal[Month]", "Sales[Kind]"],
    &["Land[Zone]", "Sales[Kind]", "Cal[Month]"],
    &["Cal[Month]", "Land[Zone]", "Land[Land]"],
];

/// Every kind over `over`, one of `step` of the cases, against the queries of `right`, or of `over` itself.
fn every_kind(over: &mut Session, mut right: Option<&mut Session>, step: usize) {
    let (mut wrong, mut compared) = (BTreeMap::new(), 0);
    let measures = measures();
    for (k, t) in kinds().iter().enumerate() {
        for (g, filter) in given().iter().enumerate() {
            for m in 0..measures.len() {
                let of = [0, 1, 3, 5].map(|i| measures[(m + i) % measures.len()].as_str());
                for (w, shown) in ways(t, POOLS[(k + g + m) % 3], &of).iter().enumerate() {
                    if !is_drawn(w + m + g * 3 + k, step) {
                        continue;
                    }
                    let v = shown.add(over, filter);
                    if right.is_some() {
                        over.direct_query.joined = compared % 3 != 0;
                        over.direct_query.rows_only = compared % 7 == 6;
                    }
                    let d = asked(over, &v);
                    let told = shown.compared(right.as_deref_mut().unwrap_or(over), filter, &d);
                    compared += 1;
                    if !told.is_empty() {
                        wrong.insert(format!("{shown:?}, filter {}", filter.name), told);
                    }
                    run(over, "visual.remove", json!({"page": "Main", "visual": v}));
                }
            }
        }
    }
    assert!(compared > 100, "{compared}");
    end(wrong, compared);
}

#[test]
fn two_filters_on_one_table_are_one_in_every_kind_of_visual() {
    every_kind(&mut joined(sold()), None, 11);
}

#[test]
fn two_filters_on_one_table_are_one_in_visuals_read_live() {
    let mut s = sold();
    let (_source, over) = live(&mut s, &[]);
    every_kind(&mut joined(over), Some(&mut joined(s)), 17);
}

#[test]
fn what_a_click_lights_up_is_not_one_with_a_slicer() {
    super::clicks::on_clicks(&mut joined(sold()), None, (0, 5), 5);
}

/// A slicer and a filter of the page: the card under both says what the query of both does, and not what each alone would.
#[test]
fn a_slicer_and_a_filter_of_the_page_on_one_table_are_one() {
    let mut s = joined(sold());
    let card = Shown {
        kind: "cardVisual".into(),
        by: vec![],
        values: vec![("Data".into(), "[Any land]".into())],
    };
    let none = Given {
        name: "none",
        cards: vec![],
        sets: vec![],
        first: false,
        over: None,
    };
    let v = card.add(&mut s, &none);
    let slicer = add(
        &mut s,
        "Main",
        "slicer",
        super::super::said_tests::fields(&[("Values", "Land[Land]")]),
    );
    // (no land of the south is DE: the zones are those of what is chosen together, and none is)
    for (lands, zones) in [
        (vec!["DE"], "{}"),
        (vec!["DE", "FR"], "{\"South\"}"),
        (vec![], "{\"South\"}"),
    ] {
        let set = json!({"action": "slicer_set", "page": "Main", "visual": slicer, "values": lands});
        run(&mut s, "view.interact", set);
        run(
            &mut s,
            "page.filter",
            json!({"page": "Main", "field": "Land[Zone]", "in": ["South"]}),
        );
        let d = super::clicks::shown(&s).remove(&v).unwrap();
        let held = format!("FILTER(ALL(Sales), RELATED(Land[Zone]) IN {zones})");
        let held = match zones {
            "{}" => "FILTER(ALL(Sales), FALSE())".to_string(),
            _ => held,
        };
        let want = answer(&mut s, &format!("ROW(\"v\", SUMX({held}, Sales[Amount]))"));
        assert_eq!(d["rows"][0][0], want[0][0], "{lands:?}: {d}");
        run(&mut s, "page.clear_filters", json!({"page": "Main"}));
    }
    // (the query of the same, as the figures of an export are)
    let sets = [
        "TREATAS({\"South\"}, Land[Zone])".to_string(),
        "TREATAS({\"DE\"}, Land[Land])".to_string(),
    ];
    let q = grouped(&[], &sets, &[("v".into(), "[Any land]".into())]);
    assert_eq!(
        answer(&mut s, &q).first().map_or(Value::Null, |r| r[0].clone()),
        Value::Null
    );
}
