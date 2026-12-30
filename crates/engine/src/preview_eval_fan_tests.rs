//! Groupings where a row counts for several members (`preview_eval_fan.rs`) against the general
//! evaluator: random models with a many-to-many relationship, one or two bridge tables and a second fact
//! that filters a dimension both ways, over data with many keys for one member, many members for one
//! key, members without a key, keys without a member and blank keys; roles, `CROSSFILTER`,
//! `USERELATIONSHIP`, `TREATAS`, filters on either side.
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::store::{Codes, ColData};
use super::same_tests::{EXACT, agree, apart, run, text};
use super::storage::fan;
use super::storage_fuzz::Rng;
use super::storage_tests::evaluate;
use crate::Session;

type Columns = Vec<(&'static str, &'static str, Vec<CellValue>)>;

struct Model {
    tables: Vec<(&'static str, Columns)>,
    /// Rows per segment of the packed columns; 0: plain codes.
    seg: usize,
    relationships: Vec<Value>,
    roles: bool,
}

/// How many of a hundred keys are blank, and how many no row of the other side holds.
#[derive(Clone, Copy)]
struct Gaps {
    blank: u64,
    lost: u64,
}

/// A key among `n`, or one of no row, or a blank.
fn key(r: &mut Rng, n: u64, g: Gaps) -> CellValue {
    if r.chance(g.blank) {
        CellValue::Null
    } else if n == 0 || r.chance(g.lost) {
        CellValue::Int(1_000 + r.below(3) as i64)
    } else {
        CellValue::Int(r.below(n) as i64 * 7)
    }
}

fn name(r: &mut Rng, of: &str, n: u64, blank: u64) -> CellValue {
    if r.chance(blank) {
        CellValue::Null
    } else {
        text(format!("{of}{}", r.below(n)))
    }
}

/// `n` rows, column by column, `make` giving the values of one row.
fn rows(
    n: u64,
    cols: &[(&'static str, &'static str)],
    mut make: impl FnMut(u64) -> Vec<CellValue>,
) -> Columns {
    let mut out: Columns = cols.iter().map(|(n, t)| (*n, *t, Vec::new())).collect();
    for k in 0..n {
        for (c, v) in out.iter_mut().zip(make(k)) {
            c.2.push(v);
        }
    }
    out
}

fn model(r: &mut Rng) -> Model {
    let g = Gaps {
        blank: *r.pick(&[0, 0, 8, 30]),
        lost: *r.pick(&[0, 0, 8, 30]),
    };
    let sales = *r.pick(&[0, 3, 70, 200, 400]);
    let zones = 1 + r.below(12);
    let people = r.below(30);
    let panels = r.below(7);
    let places = 1 + r.below(8);
    let agents = r.below(6);
    let few = |r: &mut Rng, most: u64| r.below(most + 1);
    // (thirds: a sum of doubles whose last digit depends on the order)
    let thirds = r.chance(40);
    let tables = vec![
        (
            "Sales",
            rows(
                sales,
                &[
                    ("Zone", "int64"),
                    ("Person", "int64"),
                    ("Place", "int64"),
                    ("Month", "int64"),
                    ("Kind", "string"),
                    ("Amount", "decimal"),
                    ("Qty", "int64"),
                    ("Weight", "double"),
                    ("Tag", "string"),
                    ("Other", "int64"),
                ],
                |_| {
                    let weight = match thirds {
                        true => r.below(1 << 20) as f64 / 7.0 - 5e4,
                        false => r.below(40) as f64 - 8.0,
                    };
                    vec![
                        key(r, zones, g),
                        key(r, people, g),
                        key(r, places, g),
                        CellValue::Int(1 + r.below(6) as i64),
                        name(r, "k", 4, g.blank),
                        if r.chance(g.blank) {
                            CellValue::Null
                        } else {
                            CellValue::Decimal((r.below(500) as i64 - 100) * 2_500)
                        },
                        if r.chance(10) {
                            CellValue::Null
                        } else {
                            CellValue::Int(r.below(13) as i64 - 4)
                        },
                        CellValue::Real(weight),
                        name(r, "t", 20, 5),
                        key(r, zones, g),
                    ]
                },
            ),
        ),
        (
            "Cover",
            rows(
                few(r, zones * 3),
                &[
                    ("Zone", "int64"),
                    ("Seller", "string"),
                    ("Office", "string"),
                    ("Level", "int64"),
                ],
                |_| {
                    vec![
                        key(r, zones, g),
                        name(r, "s", 6, g.blank / 2),
                        name(r, "o", 3, g.blank),
                        CellValue::Int(r.below(3) as i64),
                    ]
                },
            ),
        ),
        (
            "People",
            rows(
                people,
                &[("Id", "int64"), ("City", "string"), ("Age", "int64")],
                |k| {
                    vec![
                        CellValue::Int(k as i64 * 7),
                        name(r, "c", 4, g.blank),
                        CellValue::Int(20 + r.below(5) as i64),
                    ]
                },
            ),
        ),
        (
            "Link",
            rows(
                few(r, people * 3),
                &[("Person", "int64"), ("Panel", "int64"), ("Since", "int64")],
                |_| {
                    vec![
                        key(r, people, g),
                        key(r, panels, g),
                        CellValue::Int(r.below(4) as i64),
                    ]
                },
            ),
        ),
        (
            "Panel",
            rows(
                panels,
                &[("Id", "int64"), ("Name", "string"), ("Theme", "string")],
                |k| {
                    vec![
                        CellValue::Int(k as i64 * 7),
                        name(r, "p", 5, g.blank),
                        name(r, "h", 2, 0),
                    ]
                },
            ),
        ),
        (
            "Skill",
            rows(
                few(r, people * 2),
                &[("Person", "int64"), ("Skill", "string")],
                |_| vec![key(r, people, g), name(r, "x", 4, g.blank)],
            ),
        ),
        (
            "Place",
            rows(places, &[("Id", "int64"), ("Area", "string")], |k| {
                vec![CellValue::Int(k as i64 * 7), name(r, "a", 3, g.blank)]
            }),
        ),
        (
            "Visit",
            rows(
                few(r, 60),
                &[("Place", "int64"), ("Agent", "int64"), ("Hours", "int64")],
                |_| {
                    vec![
                        key(r, places, g),
                        key(r, agents, g),
                        CellValue::Int(r.below(9) as i64),
                    ]
                },
            ),
        ),
        (
            "Agent",
            rows(agents, &[("Id", "int64"), ("Team", "string")], |k| {
                vec![CellValue::Int(k as i64 * 7), name(r, "m", 3, g.blank)]
            }),
        ),
    ];
    let to_one = |from: &str, to: &str, way: &str, active: bool| json!({"from": from, "to": to, "cross_filter": way, "active": active});
    let many = |from: &str, to: &str, way: &str, active: bool| {
        json!({"from": from, "to": to, "from_cardinality": "many", "to_cardinality": "many",
               "cross_filter": way, "active": active})
    };
    let mostly = |r: &mut Rng| if r.chance(80) { "both" } else { "single" };
    let relationships = vec![
        many(
            "Sales[Zone]",
            "Cover[Zone]",
            if r.chance(30) { "both" } else { "single" },
            true,
        ),
        many("Sales[Other]", "Cover[Zone]", "single", false),
        to_one("Sales[Person]", "People[Id]", "single", true),
        to_one("Link[Person]", "People[Id]", mostly(r), r.chance(90)),
        to_one("Link[Panel]", "Panel[Id]", "single", true),
        to_one("Skill[Person]", "People[Id]", mostly(r), true),
        to_one("Sales[Place]", "Place[Id]", "single", true),
        to_one("Visit[Place]", "Place[Id]", mostly(r), true),
        to_one("Visit[Agent]", "Agent[Id]", "single", true),
    ];
    Model {
        tables,
        seg: *r.pick(&[0, 16, 64]),
        relationships,
        roles: r.chance(25),
    }
}

const MEASURES: &[(&str, &str)] = &[
    ("Amt", "SUM(Sales[Amount])"),
    ("Units", "SUM(Sales[Qty])"),
    ("Mass", "SUM(Sales[Weight])"),
    ("Lines", "COUNTROWS(Sales)"),
    ("Filled", "COUNT(Sales[Qty])"),
    ("Holes", "COUNTBLANK(Sales[Amount])"),
    ("Mean", "AVERAGE(Sales[Amount])"),
    ("Mean weight", "AVERAGE(Sales[Weight])"),
    ("Least", "MIN(Sales[Amount])"),
    ("Most", "MAX(Sales[Weight])"),
    ("Buyers", "DISTINCTCOUNT(Sales[Tag])"),
    ("Named", "DISTINCTCOUNTNOBLANK(Sales[Tag])"),
    ("Middle", "MEDIAN(Sales[Weight])"),
    ("Spread", "VAR.P(Sales[Qty])"),
    ("Ratio", "DIVIDE([Amt], [Units])"),
    ("Net", "[Amt] - 2 * [Units]"),
    ("Always", "COUNTROWS(Sales) + 0"),
    ("Share", "DIVIDE([Units], CALCULATE([Units], ALL(Panel)))"),
    ("Kept", "CALCULATE([Amt], Sales[Kind] = \"k1\")"),
    ("Worth", "SUMX(Sales, Sales[Qty] * Sales[Amount])"),
    ("Dear", "SUMX(FILTER(Sales, Sales[Amount] > 5), Sales[Qty])"),
    ("Priced", "SUMX(Sales, IF(Sales[Qty] > 1, Sales[Amount], 0))"),
    (
        "Weighed",
        "SUMX(FILTER(Sales, Sales[Qty] > 0), Sales[Weight] * Sales[Amount])",
    ),
    ("Each", "AVERAGEX(Sales, DIVIDE(Sales[Amount], Sales[Qty]))"),
    ("Dear too", "CALCULATE([Units], FILTER(Sales, Sales[Amount] > 5))"),
    ("Themed", "CALCULATE([Units], Panel[Theme] = \"h1\")"),
    (
        "Also covered",
        "CALCULATE([Units], USERELATIONSHIP(Sales[Other], Cover[Zone]))",
    ),
    (
        "One way",
        "CALCULATE([Amt], CROSSFILTER(Link[Person], People[Id], ONEWAY))",
    ),
    (
        "Both ways",
        "CALCULATE([Amt], CROSSFILTER(Link[Person], People[Id], BOTH))",
    ),
    (
        "No way",
        "CALCULATE([Lines], CROSSFILTER(Sales[Zone], Cover[Zone], NONE))",
    ),
    (
        "Treated",
        "CALCULATE([Units], TREATAS(VALUES(Cover[Zone]), Sales[Other]))",
    ),
    (
        "Until",
        "CALCULATE([Units], FILTER(ALL(Sales[Month]), Sales[Month] <= MAX(Sales[Month])))",
    ),
    ("Persons", "COUNTROWS(People)"),
    ("Cities", "DISTINCTCOUNT(People[City])"),
    ("Places", "COUNTROWS(Place)"),
    ("Hours", "SUM(Visit[Hours])"),
    ("Covers", "SUM(Cover[Level])"),
    ("Per panel", "AVERAGEX(VALUES(Panel[Name]), [Amt])"),
    ("Standing", "RANKX(ALL(Cover[Seller]), [Units])"),
];

/// Columns a row of the sales leads to several values of (some, one or the other).
const FANNED: &[&str] = &[
    "Cover[Seller]",
    "Cover[Office]",
    "Cover[Level]",
    "Cover[Zone]",
    "Panel[Name]",
    "Panel[Theme]",
    "Link[Since]",
    "Link[Panel]",
    "Skill[Skill]",
    "Agent[Team]",
    "Visit[Hours]",
];

const PLAIN: &[&str] = &[
    "Sales[Month]",
    "Sales[Kind]",
    "Sales[Tag]",
    "People[City]",
    "People[Age]",
    "Place[Area]",
];

const FILTERS: &[&str] = &[
    "TREATAS({\"s1\", \"s2\", \"s4\"}, Cover[Seller])",
    "TREATAS({\"o1\"}, Cover[Office])",
    "TREATAS({(\"s1\", \"o1\"), (\"s2\", \"o0\"), (\"s3\", \"o2\")}, Cover[Seller], Cover[Office])",
    "TREATAS({\"p1\", \"p2\"}, Panel[Name])",
    "TREATAS({\"h1\"}, Panel[Theme])",
    "TREATAS({\"x1\", \"x3\"}, Skill[Skill])",
    "TREATAS({\"c1\", \"c2\"}, People[City])",
    "TREATAS({\"k1\", \"k2\"}, Sales[Kind])",
    "TREATAS({BLANK()}, Panel[Name])",
    "FILTER(ALL(Link[Since]), Link[Since] > 1)",
    "FILTER(ALL(Sales[Month]), Sales[Month] < 4)",
    "FILTER(ALL(Cover[Level]), Cover[Level] <> 1)",
    "FILTER(VALUES(Agent[Team]), Agent[Team] <> \"m1\")",
    "FILTER(ALL(Visit[Hours]), Visit[Hours] > 2)",
    "FILTER(Sales, Sales[Qty] > 0)",
    "TREATAS(VALUES(Cover[Zone]), Sales[Other])",
];

fn session(m: &Model) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Fan", "culture": "en-US"}));
    for (t, cols) in &m.tables {
        let source = json!({"source_type": "m", "expression": "#table({}, {})"});
        run(&mut s, "table.add", json!({"name": t, "partition": source}));
        for (c, ty, _) in cols {
            run(
                &mut s,
                "column.add",
                json!({"table": t, "name": c, "data_type": ty}),
            );
        }
    }
    for r in &m.relationships {
        run(&mut s, "relationship.add", r.clone());
    }
    for (name, dax) in MEASURES {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": dax, "force": true}),
        );
    }
    for (role, table, dax) in [
        ("First", "Panel", "Panel[Name] <> \"p1\""),
        ("Second", "Cover", "Cover[Level] > 0"),
    ] {
        run(&mut s, "role.add", json!({"name": role}));
        let filter = json!({"role": role, "table": table, "filter_expression": dax});
        run(&mut s, "role.set_filter", filter);
    }
    fill(&s, m);
    s
}

/// Gives the tables of `s` their rows, which an edit of the model takes away.
fn fill(s: &Session, m: &Model) {
    let model = s.model.clone().unwrap();
    for (t, cols) in &m.tables {
        let n = cols.first().map_or(0, |c| c.2.len());
        let cols = cols
            .iter()
            .map(|(c, _, values)| {
                let stored = crate::datasrc::stored_values(&model, true, values);
                let mut col = ColData::from_stored(stored).unwrap();
                if m.seg > 0 {
                    col.codes = Codes::pack(&col, m.seg);
                }
                ((*c).to_string(), col)
            })
            .collect();
        super::super::inject_table(s, t, n, cols);
    }
}

fn some<'a>(r: &mut Rng, of: &[&'a str], n: u64) -> Vec<&'a str> {
    let mut out: Vec<&str> = Vec::new();
    for _ in 0..n {
        let x = *r.pick(of);
        if !out.contains(&x) {
            out.push(x);
        }
    }
    out
}

fn query(r: &mut Rng) -> String {
    let n = 1 + r.below(2);
    let mut groups = some(r, FANNED, n);
    let n = r.below(3);
    groups.extend(some(r, PLAIN, n));
    if r.chance(50) {
        groups.reverse();
    }
    let n = 1 + r.below(4);
    let names: Vec<&str> = MEASURES.iter().map(|(n, _)| *n).collect();
    let items: Vec<String> = some(r, &names, n)
        .iter()
        .enumerate()
        .map(|(i, m)| format!("\"m{i}\", [{m}]"))
        .collect();
    let items = items.join(", ");
    let n = r.below(3);
    let filters = some(r, FILTERS, n);
    let filters: String = filters.iter().map(|f| format!("{f}, ")).collect();
    let by = groups.join(", ");
    match r.below(10) {
        0 => {
            let g = groups[0];
            format!("EVALUATE CALCULATETABLE(ADDCOLUMNS(VALUES({g}), {items}), {filters}ALL(Agent))")
        }
        1 => format!(
            "EVALUATE TOPN(5, SUMMARIZECOLUMNS({by}, {filters}{items}), [m0], DESC, {})",
            groups
                .iter()
                .map(|g| format!("{g}, ASC"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        2 | 3 => {
            let flags: Vec<String> = groups
                .iter()
                .enumerate()
                .map(|(i, g)| format!("{g}, \"f{i}\""))
                .collect();
            let flags = flags.join(", ");
            format!("EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL({flags}), {filters}{items})")
        }
        _ => format!("EVALUATE SUMMARIZECOLUMNS({by}, {filters}{items}) ORDER BY {by}"),
    }
}

fn var(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

const PER_MODEL: u64 = 8;

/// The answers of the general evaluator, whatever the relationships lead to: cold, warm, over numbered
/// combinations, and without this path (its answers are the ones it replaces).
#[test]
fn members_of_several_keys_answer_as_the_general_evaluator() {
    let cases = var("BICRAFT_FUZZ_CASES", 240);
    let start = var("BICRAFT_FUZZ_SEED", 0xFA_0001);
    let mut wrong = Vec::new();
    let (mut answered, mut taken) = (0, 0);
    let mut errors = std::collections::BTreeMap::<String, usize>::new();
    for k in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_add(k);
        let mut r = Rng(seed);
        let m = model(&mut r);
        let mut s = session(&m);
        if m.roles {
            let roles = *r.pick(&[&["First"][..], &["Second"][..], &["First", "Second"][..]]);
            run(
                &mut s,
                "view.interact",
                json!({"action": "view_as", "roles": roles}),
            );
        }
        for i in 0..PER_MODEL {
            let q = query(&mut r);
            let reference = evaluate(&mut s, &q, false);
            match &reference {
                Ok(_) => answered += 1,
                Err(e) => *errors.entry(e.chars().take(90).collect()).or_default() += 1,
            }
            for way in ["warm", "cold", "numbered", "lists", "off"] {
                if way != "warm" {
                    run(&mut s, "dax.clear_cache", json!({}));
                    s.preview.drop_secured();
                }
                super::storage::fused::set_most_groups((way == "numbered").then_some(6));
                fan::set_off(way == "off");
                // (no bitmap: the members of each key, and distinct counts, as lists)
                super::storage::set_dense_distinct_limit(if way == "lists" { 0 } else { 64 << 20 });
                let before = fan::hits();
                let got = evaluate(&mut s, &q, true);
                taken += usize::from(way == "cold" && fan::hits() > before);
                super::storage::fused::set_most_groups(None);
                fan::set_off(false);
                super::storage::set_dense_distinct_limit(64 << 20);
                if !agree(&reference, &got, q.contains("ORDER BY"), EXACT) {
                    let (want, got) = apart(&reference, &got, EXACT);
                    wrong.push(format!(
                        "seed {seed} query {i}, {way}, roles {}\n  {q}\n  want {want}\n  got  {got}",
                        m.roles
                    ));
                    break;
                }
            }
        }
        if wrong.len() > 5 {
            break;
        }
    }
    println!("{answered} answered, {taken} by one scan, errors {errors:#?}");
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert!(
        answered * 10 >= cases as usize * 9 && taken * 2 >= answered,
        "{taken} of {answered}"
    );
}

/// `n` sales of `zones` zones, and `sellers`: each covers one of them, in turn, but the first `everywhere`,
/// who are one seller.
fn covered(n: u64, zones: u64, sellers: u64, everywhere: u64) -> Session {
    covered_by((n, zones), (sellers, everywhere), |_| CellValue::Null)
}

/// [`covered`], each sale of a weight.
fn covered_by(
    (n, zones): (u64, u64),
    (sellers, everywhere): (u64, u64),
    weight: impl Fn(u64) -> CellValue,
) -> Session {
    let mut m = model(&mut Rng(1));
    (m.seg, m.roles) = (0, false);
    let whole = |x: u64| CellValue::Int(x as i64);
    for (t, cols) in &mut m.tables {
        for (c, _, values) in cols.iter_mut() {
            *values = match (*t, *c) {
                ("Sales", "Zone") => (0..n).map(|k| whole(k % zones)).collect(),
                ("Sales", "Month" | "Qty") => (0..n).map(whole).collect(),
                ("Sales", "Amount") => (0..n).map(|k| CellValue::Decimal(k as i64 * 10_000)).collect(),
                ("Sales", "Tag") => (0..n).map(|k| text(format!("t{k}"))).collect(),
                ("Sales", "Weight") => (0..n).map(&weight).collect(),
                ("Sales", _) => vec![CellValue::Null; n as usize],
                ("Cover", "Zone") => (0..sellers).map(|k| whole(k % zones)).collect(),
                ("Cover", "Seller") => (0..sellers)
                    .map(|k| text(format!("s{}", if k < everywhere { 0 } else { k })))
                    .collect(),
                ("Cover", _) => vec![CellValue::Null; sellers as usize],
                _ => Vec::new(),
            };
        }
    }
    session(&m)
}

/// A sale of a zone three sellers cover counts for each of them and once in the total, for a column's
/// sum and for a product's, by one scan.
#[test]
fn a_total_counts_once_the_rows_its_members_share() {
    let mut s = covered(200, 10, 30, 10);
    for m in ["[Units]", "[Worth]"] {
        let q = |by: &str| format!("EVALUATE SUMMARIZECOLUMNS({by}\"x\", {m})");
        let before = fan::hits();
        let sellers = evaluate(&mut s, &q("Cover[Seller], "), true).unwrap();
        assert!(fan::hits() > before, "{m}: a scan for each seller");
        let total = evaluate(&mut s, &q(""), true).unwrap();
        let sum = |v: &Value| {
            let rows = v["results"][0]["rows"].as_array().unwrap();
            rows.iter().filter_map(|r| r["[x]"].as_f64()).sum::<f64>()
        };
        assert!(
            (sum(&sellers) - 3.0 * sum(&total)).abs() < 1e-6,
            "{m}: {sellers} {total}"
        );
        // (and after the sellers' cells were kept)
        let rolled = "EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(Cover[Seller], \"f\"), \"x\", ";
        let rolled = evaluate(&mut s, &format!("{rolled}{m})"), true).unwrap();
        assert!((sum(&rolled) - 4.0 * sum(&total)).abs() < 1e-6, "{m}: {rolled}");
    }
}

/// Decimal numbers that are all whole, by whole numbers: a product is a decimal number however large, by the type of one side,
/// and is added up by one scan for all the members.
#[test]
fn large_products_of_a_decimal_column_are_added_up_by_one_scan() {
    let blank_or = |k: u64, x: f64| {
        if k % 7 == 3 {
            CellValue::Null
        } else {
            CellValue::Real(x)
        }
    };
    let mut s = covered_by((200, 10), (30, 10), |k| blank_or(k, (k + 1) as f64 * 1e14));
    let mut wrong = Vec::new();
    for body in [
        "Sales[Weight] * Sales[Qty]",
        "Sales[Qty] * Sales[Weight]",
        "Sales[Weight] * Sales[Weight]",
        "Sales[Weight] * Sales[Qty] + Sales[Weight]",
        "Sales[Weight] * Sales[Qty] - Sales[Qty]",
        "IF(Sales[Qty] > 9, Sales[Weight] * Sales[Qty], 1)",
    ] {
        for f in ["SUMX", "AVERAGEX", "COUNTX"] {
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(Cover[Seller], \"x\", {f}(Sales, {body})) ORDER BY Cover[Seller]"
            );
            let want = evaluate(&mut s, &q, false);
            let before = fan::hits();
            let got = evaluate(&mut s, &q, true);
            if want.is_err() || !agree(&want, &got, false, EXACT) || fan::hits() == before {
                wrong.push(format!(
                    "{q}: {} scans\n{:?}",
                    fan::hits() - before,
                    apart(&want, &got, EXACT)
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Cells that the evaluator visits one by one read one scan, once a few of them asked.
#[test]
fn cells_visited_one_by_one_share_the_scan_of_their_members() {
    let mut s = covered(200, 10, 30, 10);
    let q = "EVALUATE GENERATE(VALUES(Cover[Seller]), ROW(\"x\", [Units])) ORDER BY Cover[Seller]";
    let reference = evaluate(&mut s, q, false);
    let before = fan::hits();
    let got = evaluate(&mut s, q, true);
    assert_eq!(fan::hits(), before + 1);
    assert!(agree(&reference, &got, true, EXACT), "{reference:?} {got:?}");
}

/// A table whose columns make more combinations than a query lists, of which few exist.
#[test]
fn a_table_through_a_many_to_many_relationship_lists_the_rows_there_are() {
    let mut s = covered(8_000, 4_000, 8_000, 0);
    let q = "EVALUATE SUMMARIZECOLUMNS(Cover[Seller], Sales[Tag], \"x\", [Units])";
    let got = evaluate(&mut s, q, true).unwrap();
    assert_eq!(got["results"][0]["rows"].as_array().unwrap().len(), 16_000);
}

/// A top N filter ranks the values of its column all at once: across these relationships, under a
/// calculation item and under roles too, it keeps the values that one evaluation for each gives.
#[test]
fn a_top_n_filter_ranks_members_as_one_by_one() {
    let cases = var("BICRAFT_FUZZ_CASES", 48).min(1_200);
    let start = var("BICRAFT_FUZZ_SEED", 0xFA_7001);
    let mut wrong = Vec::new();
    let mut shown = 0;
    for k in 0..cases {
        let seed = start.wrapping_add(k);
        let mut r = Rng(seed);
        let m = model(&mut r);
        let mut s = session(&m);
        run(&mut s, "calculation_group.add", json!({"name": "How"}));
        for (name, dax) in [
            ("Kind", "CALCULATE(SELECTEDMEASURE(), Sales[Kind] = \"k1\")"),
            ("Less", "SELECTEDMEASURE() - 3 * [Units]"),
            (
                "Alone",
                "CALCULATE(SELECTEDMEASURE(), CROSSFILTER(Sales[Zone], Cover[Zone], NONE))",
            ),
        ] {
            let item = json!({"group": "How", "name": name, "expression": dax});
            run(&mut s, "calculation_item.add", item);
        }
        run(&mut s, "report.new", json!({"pages": ["Main"]}));
        fill(&s, &m);
        if m.roles {
            let p = json!({"action": "view_as", "roles": ["First"]});
            run(&mut s, "view.interact", p);
        }
        for _ in 0..4 {
            let column = *r.pick(&[FANNED, PLAIN].concat());
            let (by, _) = *r.pick(MEASURES);
            let fields =
                json!([{"role": "Values", "field": column}, {"role": "Values", "field": format!("[{by}]")}]);
            let v = run(
                &mut s,
                "visual.add",
                json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300,
                       "height": 300, "fields": fields}),
            )["visual"]
                .clone();
            let item = r.pick(&["", "", "Kind", "Less", "Alone"]).to_string();
            if !item.is_empty() {
                let p = json!({"page": "Main", "visual": v, "field": "How[Name]", "in": [item]});
                run(&mut s, "visual.filter", p);
            }
            let (top, direction) = (1 + r.below(4), *r.pick(&["top", "bottom"]));
            let p = json!({"page": "Main", "visual": v, "field": column, "top": top, "by": format!("[{by}]"),
                           "direction": direction});
            run(&mut s, "visual.filter", p);
            let [one_by_one, at_once] = [true, false].map(|off| {
                run(&mut s, "dax.clear_cache", json!({}));
                s.preview.drop_secured();
                super::storage::cells::set_cells_off(off);
                let snap = s.snapshot();
                super::storage::cells::set_cells_off(false);
                snap["report"]["pages"][0]["visuals"][0]["data"].clone()
            });
            shown += usize::from(one_by_one["rows"].as_array().is_some_and(|x| !x.is_empty()));
            let same = one_by_one["status"] == at_once["status"]
                && super::storage_tests::same(&one_by_one["rows"], &at_once["rows"]);
            if !same {
                wrong.push(format!(
                    "seed {seed}: {direction} {top} {column} by [{by}] under `{item}`, roles {}\n  want {one_by_one}\n  got  {at_once}",
                    m.roles
                ));
            }
            run(&mut s, "visual.remove", json!({"page": "Main", "visual": v}));
        }
        if wrong.len() > 3 {
            break;
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(shown as u64 > cases, "{shown} with rows");
}

/// `n` people of one sale each, who are in each of 20 panels `share` times in 100: the same ones as one in
/// `sets` others, or their own.
fn panels(n: u64, sets: u64, share: u64) -> Session {
    panels_of(n, sets, share, 1)
}

/// [`panels`] of people of `each` sales, who live in a hundred cities when they have several.
fn panels_of(n: u64, sets: u64, share: u64, each: u64) -> Session {
    let mut m = model(&mut Rng(1));
    (m.seg, m.roles) = (0, false);
    m.relationships[3]["cross_filter"] = json!("both");
    let whole = |x: u64| CellValue::Int(x as i64);
    let mut r = Rng(9);
    let mut links = (Vec::new(), Vec::new());
    for k in 0..n {
        let mut own = Rng(if sets == u64::MAX { r.next() } else { k % sets });
        for panel in (0..20).filter(|_| own.chance(share)) {
            links.0.push(whole(k));
            links.1.push(whole(panel));
        }
    }
    for (t, cols) in &mut m.tables {
        for (c, _, values) in cols.iter_mut() {
            *values = match (*t, *c) {
                ("Sales", "Person") => (0..n * each).map(|k| whole(k % n)).collect(),
                ("People", "Id") => (0..n).map(whole).collect(),
                ("Sales", "Qty") => (0..n * each).map(whole).collect(),
                ("Sales", "Kind") => (0..n * each).map(|k| text(format!("k{}", k % 7))).collect(),
                ("People", "City") if each > 1 => (0..n).map(|k| text(format!("c{}", k % 100))).collect(),
                ("People", "Age") if each > 1 => (0..n).map(|k| whole(20 + k % 5)).collect(),
                ("Sales", _) => vec![CellValue::Null; (n * each) as usize],
                ("People", _) => vec![CellValue::Null; n as usize],
                ("Link", "Person") => links.0.clone(),
                ("Link", "Panel") => links.1.clone(),
                ("Link", _) => vec![CellValue::Null; links.0.len()],
                ("Panel", "Id") => (0..20).map(whole).collect(),
                ("Panel", _) => (0..20).map(|k| text(format!("p{k}"))).collect(),
                _ => Vec::new(),
            };
        }
    }
    session(&m)
}

/// 3,000 people in 10 panels of 20: listing the panels of each costs more than reading the sales once a
/// panel when the sets are their own.
#[test]
fn keys_with_members_of_their_own_are_scanned_for_each_member() {
    let _evaluator = crate::preview::by_evaluator();
    for (sets, one_scan) in [(8, true), (u64::MAX, false)] {
        let mut s = panels(3_000, sets, 50);
        let q = "EVALUATE SUMMARIZECOLUMNS(Panel[Name], \"x\", [Units]) ORDER BY Panel[Name]";
        let reference = evaluate(&mut s, q, false);
        let before = fan::hits();
        let got = evaluate(&mut s, q, true);
        assert!(agree(&reference, &got, true, EXACT), "{reference:?} {got:?}");
        assert_eq!(fan::hits() > before, one_scan, "{sets}");
    }
}

/// People in two panels of their own, by panel and kind of sale: nearly a group for each sale, whose rows are
/// added to the cells of their members one by one.
#[test]
fn rows_with_a_group_each_are_added_to_their_members() {
    let mut s = panels(3_000, u64::MAX, 10);
    for by in ["Panel[Name], Sales[Kind]", "Sales[Kind], Panel[Name]"] {
        for filter in [
            "",
            "TREATAS({\"k1\", \"k4\"}, Sales[Kind]), ",
            "TREATAS({\"p3\", \"p5\"}, Panel[Name]), ",
        ] {
            let q = format!("EVALUATE SUMMARIZECOLUMNS({by}, {filter}\"x\", [Units]) ORDER BY {by}");
            let reference = evaluate(&mut s, &q, false);
            run(&mut s, "dax.clear_cache", json!({}));
            let before = fan::rows_added();
            let got = evaluate(&mut s, &q, true);
            assert!(
                agree(&reference, &got, true, 1.0),
                "{q} {:?}",
                apart(&reference, &got, 1.0)
            );
            // (two panels alone: few sets of them, each with many sales)
            let few = filter.contains("Panel");
            assert_eq!(fan::rows_added() > before, !few, "{q}");
        }
    }
}

/// People in half of the panels, each in sets of their own, by panel and kind of sale: few cells, and more pairs of a group and a
/// member than are ever kept ([`fan`]'s `MAX_PAIRS`, small in tests). They are added as they are met: one scan still answers.
#[test]
fn pairs_that_are_added_and_not_kept_have_no_limit() {
    let mut s = panels_of(520, u64::MAX, 50, 60);
    let by = "Panel[Name], Sales[Kind]";
    for value in ["[Units]", "COUNTROWS(Sales)"] {
        let q = format!("EVALUATE SUMMARIZECOLUMNS({by}, \"x\", {value}) ORDER BY {by}");
        let reference = evaluate(&mut s, &q, false);
        run(&mut s, "dax.clear_cache", json!({}));
        let before = (fan::hits(), fan::rows_added());
        let got = evaluate(&mut s, &q, true);
        assert!(agree(&reference, &got, true, EXACT), "{q}");
        assert!(fan::hits() > before.0, "{q}");
        assert_eq!(fan::rows_added(), before.1, "{q}");
    }
}

/// The same people and more pairs than are kept, for values that are not added: their number is told from the classes, none being
/// made and thrown away (G1003).
#[test]
fn pairs_that_are_too_many_are_counted_and_not_made() {
    let given_up = || fan::GIVEN_UP.with(std::cell::Cell::get);
    let mut s = panels_of(520, u64::MAX, 50, 60);
    let by = "Panel[Name], Sales[Kind]";
    for value in ["MAX(Sales[Qty])", "MIN(Sales[Qty])", "DISTINCTCOUNT(Sales[Qty])"] {
        let q = format!("EVALUATE SUMMARIZECOLUMNS({by}, \"x\", {value}) ORDER BY {by}");
        let reference = evaluate(&mut s, &q, false);
        run(&mut s, "dax.clear_cache", json!({}));
        let before = given_up();
        let got = evaluate(&mut s, &q, true);
        assert!(agree(&reference, &got, true, EXACT), "{q}");
        assert_eq!(given_up(), before, "{q}");
    }
}

/// People of several sales by columns that their key alone leads to, their panels among them: the sales are added
/// up by person, then each person's to the cells they are in. Not when the filters leave fewer sales than there
/// are people.
#[test]
fn rows_of_a_key_are_added_up_before_they_are_dealt_out() {
    let by_key = || fan::BY_KEY.with(std::cell::Cell::get);
    let cities: Vec<String> = (3..13).map(|c| format!("\"c{c}\"")).collect();
    let tenth = format!("TREATAS({{{}}}, People[City]), ", cities.join(", "));
    for (people, each) in [(3_000, 6), (900, 20)] {
        let mut s = panels_of(people, u64::MAX, 10, each);
        let by = "Panel[Name], People[Age], People[City]";
        for (filter, one_in) in [
            ("", 1),
            ("TREATAS({\"k1\", \"k4\"}, Sales[Kind]), ", 4),
            ("TREATAS({\"c3\", \"c7\", \"c8\"}, People[City]), ", 34),
            (tenth.as_str(), 11),
        ] {
            for value in ["[Units]", "COUNTROWS(Sales)", "AVERAGE(Sales[Qty])"] {
                let q = format!("EVALUATE SUMMARIZECOLUMNS({by}, {filter}\"x\", {value}) ORDER BY {by}");
                let reference = evaluate(&mut s, &q, false);
                run(&mut s, "dax.clear_cache", json!({}));
                let (before, added) = (by_key(), fan::rows_added());
                let got = evaluate(&mut s, &q, true);
                assert!(
                    agree(&reference, &got, true, 1.0),
                    "{q} {:?}",
                    apart(&reference, &got, 1.0)
                );
                let many = each > one_in;
                assert_eq!(by_key() > before, many, "{people} {q}");
                assert_eq!(fan::rows_added() > added, !many, "{people} {q}");
            }
        }
    }
}

/// Places by what their visits lead to, both ways: few teams (a bit each), a hundred lengths of visit
/// (lists), keys no table holds and blank ones, filters on the visits and on the agents.
#[test]
fn members_met_by_many_rows_are_those_of_the_general_evaluator() {
    let mut seen = [0usize; 2];
    for seed in 0..12u64 {
        let mut r = Rng(0xFA_0728 + seed);
        let mut m = model(&mut r);
        (m.seg, m.roles) = ([0, 64][seed as usize % 2], false);
        let gaps = Gaps {
            blank: [0, 5][seed as usize / 2 % 2],
            lost: [0, 5][seed as usize / 4 % 2],
        };
        let (places, agents, visits) = (90, 30, 700);
        for (t, cols) in &mut m.tables {
            for (c, _, values) in cols.iter_mut() {
                let mut fill = |n: u64, make: &mut dyn FnMut(&mut Rng, u64) -> CellValue| {
                    *values = (0..n).map(|k| make(&mut r, k)).collect();
                };
                match (*t, *c) {
                    ("Place" | "Agent", "Id") => {
                        let n = if *t == "Place" { places } else { agents };
                        fill(n, &mut |_, k| CellValue::Int(k as i64 * 7));
                    }
                    ("Place", _) => fill(places, &mut |r, _| name(r, "a", 3, gaps.blank)),
                    ("Agent", _) => fill(agents, &mut |r, _| name(r, "m", 5, gaps.blank)),
                    ("Visit", "Place") => fill(visits, &mut |r, _| key(r, places, gaps)),
                    ("Visit", "Agent") => fill(visits, &mut |r, _| key(r, agents, gaps)),
                    ("Visit", _) => fill(visits, &mut |r, _| CellValue::Int(r.below(100) as i64)),
                    _ => {}
                }
            }
        }
        for x in &mut m.relationships {
            if x["from"] == "Visit[Place]" {
                x["cross_filter"] = json!("both");
            }
        }
        let mut s = session(&m);
        for by in ["Agent[Team]", "Visit[Hours]", "Agent[Team], Place[Area]"] {
            for filter in [
                "",
                "FILTER(ALL(Visit[Hours]), Visit[Hours] > 60), ",
                "TREATAS({\"m1\", \"m2\"}, Agent[Team]), ",
            ] {
                let q = format!(
                    "EVALUATE SUMMARIZECOLUMNS({by}, {filter}\"n\", [Places], \"h\", [Hours]) ORDER BY {by}"
                );
                let reference = evaluate(&mut s, &q, false);
                run(&mut s, "dax.clear_cache", json!({}));
                let before = fan::scans();
                let got = evaluate(&mut s, &q, true);
                let after = fan::scans();
                (0..2).for_each(|i| seen[i] += after[i] - before[i]);
                assert!(
                    agree(&reference, &got, true, 1e9),
                    "seed {seed}: {q}\n{:?}",
                    apart(&reference, &got, 1e9)
                );
            }
        }
    }
    assert!(seen.iter().all(|n| *n > 0), "{seen:?}");
}
