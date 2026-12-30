//! Filters on a dimension larger than its facts, by the keys the facts hold and by the reference
//! evaluator: random members (texts of any case, blanks), facts of some of them, of none and of no key,
//! a table the members read in turn, and filters on any of them together. The same queries take the
//! first rows of the grouping by a text of many values.

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::once_tests::{Rng, check, env};
use super::super::storage_fuzz::packed;
use super::*;
use crate::Session;

const NAMES: &[&str] = &["Ada", "ada", "Élan", "elan", "Zoé", "bo", "😀", "x y", "Ω", "ａ"];

/// `Client` (many, a key each unless `odd`), the `Town` of each, `Paid` (few facts) and `Plan` (a second
/// dimension, small).
fn club(r: &mut Rng, culture: &str, odd: bool) -> Session {
    let mut s = Session::new();
    let mut steps: Vec<(&str, Value)> = vec![("model.new", json!({"name": "Club", "culture": culture}))];
    let tables: [(&str, &[(&str, &str)]); 4] = [
        ("Town", &[("Key", "int64"), ("Region", "string")]),
        ("Plan", &[("Key", "int64"), ("Kind", "string")]),
        (
            "Client",
            &[
                ("Id", "int64"),
                ("Name", "string"),
                ("Born", "dateTime"),
                ("Town", "int64"),
            ],
        ),
        (
            "Paid",
            &[
                ("Member", "int64"),
                ("Plan", "int64"),
                ("Qty", "int64"),
                ("Part", "double"),
            ],
        ),
    ];
    for (t, cols) in tables {
        steps.push((
            "table.add",
            json!({"name": t, "partition": {"source_type": "m", "expression": "#table({}, {})"}}),
        ));
        for (c, ty) in cols {
            steps.push(("column.add", json!({"table": t, "name": c, "data_type": ty})));
        }
    }
    let both = if r.below(4) == 0 { "both" } else { "single" };
    for (from, to, way) in [
        ("Client[Town]", "Town[Key]", "single"),
        ("Paid[Member]", "Client[Id]", both),
        ("Paid[Plan]", "Plan[Key]", "single"),
    ] {
        steps.push((
            "relationship.add",
            json!({"from": from, "to": to, "cross_filter": way}),
        ));
    }
    for (id, p) in steps {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    }
    let members = 130 + r.below(500);
    let step = [1u64, 7, 101][r.below(3) as usize];
    let towns = 2 + r.below(6);
    let int = |n: u64| CellValue::Int(n as i64);
    let mut member: [Vec<CellValue>; 4] = Default::default();
    for n in 0..members {
        // (keys in no order, far apart or not; a member without one when `odd`)
        member[0].push(match (odd, n) {
            (true, 3) => CellValue::Null,
            _ => int((n * 1_009 % members) * step),
        });
        member[1].push(match r.below(12) {
            0 => CellValue::Null,
            1 | 2 => CellValue::Text(r.pick(NAMES).to_string()),
            _ => CellValue::Text(format!("{} {}", r.pick(NAMES), r.below(members))),
        });
        member[2].push(match r.below(10) {
            0 => CellValue::Null,
            _ => CellValue::DateTime(20_000.0 + r.below(90) as f64),
        });
        member[3].push(match r.below(12) {
            0 => CellValue::Null,
            _ => int(r.below(towns + 1)),
        });
    }
    let facts = r.below(members);
    let mut paid: [Vec<CellValue>; 4] = Default::default();
    for _ in 0..facts {
        paid[0].push(match r.below(12) {
            0 => CellValue::Null,
            1 => int(members * step + r.below(3)),
            _ => int(r.below(members) * step),
        });
        paid[1].push(int(r.below(5)));
        paid[2].push(match r.below(8) {
            0 => CellValue::Null,
            _ => int(r.below(9)),
        });
        paid[3].push(CellValue::Real(r.below(50) as f64 / 4.0));
    }
    let labels = |n: u64, name: &str| {
        (0..n)
            .map(|k| CellValue::Text(format!("{name}{}", k % 3)))
            .collect()
    };
    let data: [(u64, Vec<Vec<CellValue>>); 4] = [
        (towns, vec![(0..towns).map(int).collect(), labels(towns, "r")]),
        (4, vec![(0..4).map(int).collect(), labels(4, "k")]),
        (members, member.into()),
        (facts, paid.into()),
    ];
    for ((name, columns), (rows, values)) in tables.into_iter().zip(data) {
        let cols = columns.iter().zip(values).map(|((c, _), v)| {
            let col = ColData::from_stored(v).unwrap();
            (c.to_string(), packed(col, 64))
        });
        super::super::super::inject_table(&s, name, rows as usize, cols.collect());
    }
    s
}

fn condition(r: &mut Rng) -> String {
    let day = |r: &mut Rng| format!("DATE(1954, 10, 3) + {}", r.below(95));
    match r.below(13) {
        0 | 1 => {
            let (a, b) = (day(r), day(r));
            format!("FILTER(KEEPFILTERS(VALUES(Client[Born])), AND(Client[Born] >= {a}, Client[Born] < {b}))")
        }
        2 => format!("FILTER(ALL(Client[Born]), Client[Born] <= {})", day(r)),
        3 | 4 => {
            let not = r.pick(&["", "NOT"]);
            let (a, b) = (r.pick(NAMES), r.pick(NAMES));
            format!(
                "FILTER(KEEPFILTERS(VALUES(Client[Name])), {not}(Client[Name] IN {{\"{a}\", \"{b} {}\"}}))",
                r.below(200)
            )
        }
        5 => format!(
            "FILTER(KEEPFILTERS(VALUES(Client[Name])), SEARCH(\"{}\", Client[Name], 1, 0) >= 1)",
            r.pick(&["A", "1", "y ", "é", "?1", "😀"])
        ),
        6 => format!(
            "FILTER(VALUES(Client[Name]), {}(ISBLANK(Client[Name])))",
            r.pick(&["", "NOT"])
        ),
        7 => format!("TREATAS({{\"r{}\"}}, Town[Region])", r.below(4)),
        8 => format!("TREATAS({{{}, BLANK()}}, Client[Town])", r.below(6)),
        9 => format!("TREATAS({{\"k{}\"}}, Plan[Kind])", r.below(4)),
        10 => format!("FILTER(ALL(Paid[Qty]), Paid[Qty] > {})", r.below(8)),
        11 => format!("FILTER(ALL(Client[Id]), Client[Id] < {})", r.below(900)),
        _ => format!(
            "FILTER(ALL(Client[Name], Client[Town]), Client[Town] > {})",
            r.below(4)
        ),
    }
}

fn query(r: &mut Rng) -> String {
    let by = r.pick(&[
        "Client[Name]",
        "Client[Name]",
        "Client[Born]",
        "Town[Region]",
        "Plan[Kind]",
        "Paid[Qty]",
        "Client[Name], Plan[Kind]",
        "Plan[Kind], Client[Name]",
        "Client[Name], Client[Born]",
    ]);
    let filters: String = (0..r.below(4)).map(|_| format!("{}, ", condition(r))).collect();
    let value = r.pick(&[
        "\"a\", SUM(Paid[Qty])",
        "\"a\", SUM(Paid[Part]), \"b\", COUNTROWS(Paid)",
        "\"a\", COUNTROWS(Client)",
        "\"a\", DISTINCTCOUNT(Paid[Member])",
        "\"a\", MAX(Paid[Qty])",
    ]);
    let way = r.pick(&["ASC", "DESC"]);
    let keys = by
        .split(", ")
        .map(|c| format!("{c}, {way}"))
        .collect::<Vec<_>>()
        .join(", ");
    let table = format!("SUMMARIZECOLUMNS({by}, {filters}{value})");
    match r.below(4) {
        0 => format!("EVALUATE {table}"),
        1 => format!(
            "EVALUATE TOPN({}, SUMMARIZECOLUMNS({by}), {keys})",
            1 + r.below(12)
        ),
        _ => format!("EVALUATE TOPN({}, {table}, {keys})", 1 + r.below(12)),
    }
}

#[test]
fn a_filter_on_a_dimension_larger_than_its_facts_matches_the_reference() {
    let _evaluator = crate::preview::by_evaluator();
    let mut r = Rng(env("BICRAFT_FUZZ_SEED", 0x490));
    let cases = env("BICRAFT_FUZZ_CASES", 400);
    let (keys, heads) = (
        KEYS_KEPT.with(std::cell::Cell::get),
        super::super::ranks::heads_read(),
    );
    let mut s = Session::new();
    let (mut answered, mut refused) = (0u64, String::new());
    for i in 0..cases {
        if i % 10 == 0 {
            let culture = r.pick(&["en-US", "fr-FR", "ja-JP", "sv-SE"]);
            let odd = r.below(5) == 0;
            s = club(&mut r, culture, odd);
        }
        let q = query(&mut r);
        match check(&mut s, &q) {
            Ok(_) => answered += 1,
            Err(e) => refused = format!("{q}: {e}"),
        }
    }
    assert!(answered * 10 > cases * 9, "{answered} of {cases}, {refused}");
    let keys = KEYS_KEPT.with(std::cell::Cell::get) - keys;
    let heads = super::super::ranks::heads_read() - heads;
    assert!(
        keys as u64 > cases / 8 && heads as u64 > cases / 8,
        "{keys} {heads}"
    );
}

/// The order of the few texts of a small column is found once and kept with it, whatever the filters, the
/// direction asked or the number of rows; other values than texts keep none.
#[test]
fn a_small_columns_texts_are_ordered_once() {
    let _evaluator = crate::preview::by_evaluator();
    let mut s = club(&mut Rng(7), "en-US", false);
    let mut heads = |q: &str| {
        let before = super::super::ranks::heads_read();
        s.execute("dax.clear_cache", &json!({})).unwrap();
        check(&mut s, q).unwrap_or_else(|e| panic!("{q}: {e}"));
        super::super::ranks::heads_read() - before
    };
    let first = |by: &str, n: usize, way: &str, filter: &str| {
        format!("EVALUATE TOPN({n}, SUMMARIZECOLUMNS({by}, {filter}\"a\", COUNTROWS(Paid)), {by}, {way})")
    };
    for (n, way) in [(1, "ASC"), (1, "DESC"), (50, "ASC")] {
        for filter in ["", "TREATAS({1, 2}, Paid[Plan]), "] {
            let read = heads(&first("Plan[Kind]", n, way, filter));
            // (every group is kept: none is looked for)
            assert_eq!(read > 0, n == 1, "{n} {way} {filter}");
        }
    }
    assert_eq!(heads(&first("Paid[Qty]", 2, "ASC", "")), 0);
}
