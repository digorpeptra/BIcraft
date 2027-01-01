//! Readers held to roles on large tables (G484): on three unlike models, every answer under a role is
//! the one of the same model whose hidden rows were taken out, unsorted rows in the same order and
//! errors included.
//!
//! `BICRAFT_RLS_ROWS` sets the rows of the largest table (the gate's are past the 2,000,000 rows it
//! was refused from); `BICRAFT_RLS_TIMES` prints what each role costs, first and again.

use std::time::Instant;

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::store::{Codes, ColData, Derived};
use super::storage_fuzz::Rng;
use super::storage_tests::{evaluate, same};
use crate::Session;

/// A column: its name, type, values, and which of them each row holds (0: blank).
struct Col(&'static str, &'static str, Vec<CellValue>, Vec<u32>);

struct Table(&'static str, Vec<Col>);

/// What a model is made of besides its tables.
struct Shape {
    /// The relationships, and whether they filter both ways, security included.
    rels: &'static [(&'static str, &'static str, bool)],
    measures: &'static [(&'static str, &'static str)],
    /// Items of a calculation group `View`.
    items: &'static [(&'static str, &'static str)],
    queries: &'static [&'static str],
}

/// A role: its filters, the user it is read as, and the rows it keeps of each table, told by the
/// test itself.
struct Case {
    filters: Vec<(&'static str, &'static str)>,
    user: &'static str,
    kept: Vec<(&'static str, Vec<bool>)>,
}

fn texts(prefix: &str, n: u32) -> Vec<CellValue> {
    let all = (0..n).map(|k| CellValue::Text(format!("{prefix}{k}")));
    std::iter::once(CellValue::Null).chain(all).collect()
}

fn whole(from: i64, step: i64, n: u32) -> Vec<CellValue> {
    let all = (0..i64::from(n)).map(|k| CellValue::Int(from + step * k));
    std::iter::once(CellValue::Null).chain(all).collect()
}

fn money(step: i64, n: u32) -> Vec<CellValue> {
    let all = (0..i64::from(n)).map(|k| CellValue::Decimal(step * k));
    std::iter::once(CellValue::Null).chain(all).collect()
}

/// `rows` places among `n` values, `blanks` in a hundred blank.
fn draw(r: &mut Rng, rows: usize, n: u32, blanks: u64) -> Vec<u32> {
    (0..rows)
        .map(|_| {
            if blanks > 0 && r.chance(blanks) {
                0
            } else {
                1 + r.below(u64::from(n)) as u32
            }
        })
        .collect()
}

/// The rows of `c` that `keep` keeps, stored as a refresh would store them alone.
fn stored(c: &Col, keep: Option<&[bool]>) -> ColData {
    let mut code_of = vec![0u32; c.2.len()];
    let mut values = vec![CellValue::Null];
    let codes: Vec<u32> =
        c.3.iter()
            .enumerate()
            .filter(|(i, _)| keep.is_none_or(|k| k[*i]))
            .map(|(_, v)| {
                let slot = &mut code_of[*v as usize];
                if *v > 0 && *slot == 0 {
                    *slot = values.len() as u32;
                    values.push(c.2[*v as usize].clone());
                }
                *slot
            })
            .collect();
    let plain = ColData {
        codes: Codes::Plain(codes),
        values: values.into(),
        derived: Derived::default(),
    };
    ColData {
        codes: Codes::pack_with(&plain, 1 << 20, 3_000),
        ..plain
    }
}

fn run(s: &mut Session, id: &str, p: Value) {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
}

/// The model over the rows `kept` of its tables, with the role `R` when given.
fn model(tables: &[Table], shape: &Shape, kept: &[(&str, Vec<bool>)], role: Option<&Case>) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Large", "culture": "en-US"}));
    for Table(name, cols) in tables {
        run(
            &mut s,
            "table.add",
            json!({"name": name, "partition": {"source_type": "m", "expression": "#table({}, {})"}}),
        );
        for c in cols {
            run(
                &mut s,
                "column.add",
                json!({"table": name, "name": c.0, "data_type": c.1}),
            );
        }
    }
    for (from, to, both) in shape.rels {
        let way = if *both { "both" } else { "single" };
        run(
            &mut s,
            "relationship.add",
            json!({"from": from, "to": to, "cross_filter": way, "security_filtering": way}),
        );
    }
    let fact = tables.last().unwrap().0;
    for (name, dax) in shape.measures {
        run(
            &mut s,
            "measure.add",
            json!({"table": fact, "name": name, "expression": dax}),
        );
    }
    if !shape.items.is_empty() {
        run(&mut s, "calculation_group.add", json!({"name": "View"}));
        for (name, dax) in shape.items {
            run(
                &mut s,
                "calculation_item.add",
                json!({"group": "View", "name": name, "expression": dax}),
            );
        }
    }
    if let Some(c) = role {
        run(&mut s, "role.add", json!({"name": "R"}));
        for (table, dax) in &c.filters {
            run(
                &mut s,
                "role.set_filter",
                json!({"role": "R", "table": table, "filter_expression": dax}),
            );
        }
    }
    for Table(name, cols) in tables {
        let keep = kept.iter().find(|(t, _)| t == name).map(|(_, k)| k.as_slice());
        let cols: Vec<(String, ColData)> = cols.iter().map(|c| (c.0.to_string(), stored(c, keep))).collect();
        super::super::inject_table(&s, name, cols[0].1.codes.len(), cols);
    }
    s
}

fn var(name: &str) -> Option<usize> {
    bicraft_env::var(name).ok().and_then(|v| v.parse().ok())
}

/// The rows of the largest table.
fn rows() -> usize {
    var("BICRAFT_RLS_ROWS").unwrap_or(2_100_000)
}

/// Every query of `shape` under each role of `cases` and on the model without the rows it hides.
fn check(what: &str, tables: &[Table], shape: &Shape, cases: &[Case]) {
    for c in cases {
        let mut s = model(tables, shape, &[], Some(c));
        run(
            &mut s,
            "view.interact",
            json!({"action": "view_as", "roles": ["R"], "user": c.user}),
        );
        let mut alone = model(tables, shape, &c.kept, None);
        let mut ms = [0.0f64; 5];
        let t = Instant::now();
        assert_eq!(s.roles_refused(), None, "{what} {:?}", c.filters);
        ms[0] = t.elapsed().as_secs_f64() * 1e3;
        for q in shape.queries {
            let mut timed = |s: &mut Session, at: usize| {
                let t = Instant::now();
                let a = evaluate(s, q, true);
                ms[at] += t.elapsed().as_secs_f64() * 1e3;
                a
            };
            let (got, want) = (timed(&mut s, 1), timed(&mut alone, 3));
            let again = timed(&mut s, 2);
            timed(&mut alone, 4).unwrap();
            let (got, want, again) = (got.unwrap(), want.unwrap(), again.unwrap());
            for got in [&got, &again] {
                assert!(same(got, &want), "{what} {:?}: {q}\n{got}\n{want}", c.filters);
            }
        }
        if var("BICRAFT_RLS_TIMES").is_some() {
            let (_, bytes, ..) = s.preview.secured_stats();
            println!(
                "{what} {:?} ({}): rows found in {:.0} ms; queries first {:.0} ms, again {:.0} ms; \
                 without the hidden rows {:.0} and {:.0} ms; state {} MiB",
                c.filters,
                c.user,
                ms[0],
                ms[1],
                ms[2],
                ms[3],
                ms[4],
                bytes >> 20
            );
        }
    }
}

/// A shop: a dimension the usual role filters, sales without a store, a filter on the sales.
#[test]
fn a_shops_roles_answer_as_if_their_rows_were_alone() {
    let n = rows() * 2 / 3;
    let mut r = Rng(0x4841);
    let (stores, products, days, regions) = (60u32, 400u32, 1_096u32, 5u32);
    let region: Vec<u32> = (0..stores).map(|k| 1 + k * 7 % regions).collect();
    let cat: Vec<u32> = (0..products).map(|k| 1 + k * 3 % 8).collect();
    let store = draw(&mut r, n, stores + 1, 0);
    let product = draw(&mut r, n, products, 0);
    let qty = draw(&mut r, n, 9, 2);
    // the last key of the sales is no store's
    let of_store = |k: u32| region.get(k as usize - 1).copied();
    let by_region = |keep: &dyn Fn(Option<u32>) -> bool| {
        vec![
            ("Store", region.iter().map(|g| keep(Some(*g))).collect()),
            (
                "Sales",
                store.iter().map(|k| keep(of_store(*k))).collect::<Vec<bool>>(),
            ),
        ]
    };
    let price = |product: u32| (product - 1) * 77 % products;
    let mut sold = vec![0u32; products as usize];
    for (p, q) in product.iter().zip(&qty) {
        sold[*p as usize - 1] += q;
    }
    let most = sold.iter().sum::<u32>() / products;
    let much = format!("SUMX(RELATEDTABLE(Sales), Sales[Qty]) > {most}");
    let cases = [
        // (a measure over another table in the context of each sale, in a model that has calculation groups)
        Case {
            filters: vec![("Sales", "[Cost] > 123")],
            user: "x",
            kept: vec![("Sales", product.iter().map(|p| price(*p) > 100).collect())],
        },
        // (an iterator over the rows related to each product)
        Case {
            filters: vec![("Product", String::leak(much))],
            user: "x",
            kept: vec![
                ("Product", sold.iter().map(|n| *n > most).collect()),
                (
                    "Sales",
                    product.iter().map(|p| sold[*p as usize - 1] > most).collect(),
                ),
            ],
        },
        Case {
            filters: vec![("Store", "Store[Region] <> \"R1\"")],
            user: "x",
            kept: by_region(&|g| g != Some(2)),
        },
        Case {
            filters: vec![("Store", "Store[Region] = \"R\" & RIGHT(USERPRINCIPALNAME(), 1)")],
            user: "ann-3",
            kept: by_region(&|g| g == Some(4)),
        },
        Case {
            filters: vec![(
                "Sales",
                "Sales[Qty] > 2 && RELATED(Product[Cat]) <> \"C2\" && NOT Sales[Store] IN \
                 SELECTCOLUMNS(FILTER(Store, Store[Region] = USERPRINCIPALNAME()), \"k\", Store[Key])",
            )],
            user: "R0",
            // (the values of Qty are 1 to 9)
            kept: vec![(
                "Sales",
                (0..n)
                    .map(|i| qty[i] > 2 && cat[product[i] as usize - 1] != 3 && of_store(store[i]) != Some(1))
                    .collect(),
            )],
        },
    ];
    let tables = [
        Table(
            "Store",
            vec![
                Col("Key", "int64", whole(1, 1, stores + 1), (1..=stores).collect()),
                Col("Region", "string", texts("R", regions), region.clone()),
            ],
        ),
        Table(
            "Product",
            vec![
                Col("Key", "int64", whole(1, 1, products), (1..=products).collect()),
                Col("Cat", "string", texts("C", 8), cat.clone()),
                Col(
                    "Price",
                    "decimal",
                    money(12_300, products),
                    (0..products).map(|k| 1 + k * 77 % products).collect(),
                ),
            ],
        ),
        Table(
            "Day",
            vec![
                Col(
                    "Date",
                    "dateTime",
                    std::iter::once(CellValue::Null)
                        .chain((0..days).map(|d| CellValue::DateTime(44_562.0 + f64::from(d))))
                        .collect(),
                    (1..=days).collect(),
                ),
                Col(
                    "Year",
                    "int64",
                    whole(2022, 1, 3),
                    (0..days).map(|d| 1 + (d / 365).min(2)).collect(),
                ),
            ],
        ),
        Table(
            "Sales",
            vec![
                Col(
                    "Date",
                    "dateTime",
                    std::iter::once(CellValue::Null)
                        .chain((0..days).map(|d| CellValue::DateTime(44_562.0 + f64::from(d))))
                        .collect(),
                    draw(&mut r, n, days, 0),
                ),
                Col("Store", "int64", whole(1, 1, stores + 1), store.clone()),
                Col("Product", "int64", whole(1, 1, products), product.clone()),
                Col(
                    "Client",
                    "int64",
                    whole(10, 3, 200_000),
                    draw(&mut r, n, 200_000, 1),
                ),
                Col("Qty", "int64", whole(1, 1, 9), qty.clone()),
                Col(
                    "Amount",
                    "decimal",
                    money(3_700, 5_000),
                    draw(&mut r, n, 5_000, 1),
                ),
            ],
        ),
    ];
    let shape = Shape {
        rels: &[
            ("Sales[Date]", "Day[Date]", false),
            ("Sales[Store]", "Store[Key]", false),
            ("Sales[Product]", "Product[Key]", false),
        ],
        measures: &[
            ("Total", "SUM(Sales[Amount])"),
            ("Clients", "DISTINCTCOUNT(Sales[Client])"),
            ("Cost", "SUM(Product[Price])"),
            ("Share", "DIVIDE([Total], CALCULATE([Total], ALL(Store)))"),
            ("Last year", "CALCULATE([Total], SAMEPERIODLASTYEAR(Day[Date]))"),
        ],
        items: &[
            ("Now", "SELECTEDMEASURE()"),
            ("Year", "CALCULATE(SELECTEDMEASURE(), DATESYTD(Day[Date]))"),
        ],
        queries: &[
            "EVALUATE ROW(\"n\", COUNTROWS(Sales), \"t\", [Total], \"c\", [Clients], \"s\", COUNTROWS(Store), \
             \"v\", COUNTROWS(VALUES(Store[Region])), \"a\", CALCULATE([Total], ALL(Sales)))",
            "EVALUATE SUMMARIZECOLUMNS(Store[Region], \"t\", [Total], \"p\", [Share], \"c\", [Clients])",
            "EVALUATE SUMMARIZECOLUMNS(Day[Year], View[Name], \"t\", [Total], \"l\", [Last year])",
            "EVALUATE TOPN(20, SUMMARIZECOLUMNS(Sales[Client], \"t\", [Total]), [t], DESC, Sales[Client])",
            "EVALUATE SUMMARIZECOLUMNS(Product[Cat], \"x\", SUMX(Sales, Sales[Qty] * RELATED(Product[Price])), \
             \"f\", CALCULATE([Total], FILTER(Sales, Sales[Amount] > 500 && Sales[Qty] < 6)))",
            "EVALUATE ADDCOLUMNS(VALUES(Product[Cat]), \"r\", RANKX(ALL(Product[Cat]), [Total]))",
            "EVALUATE SUMMARIZECOLUMNS(Sales[Qty], \"n\", COUNTROWS(Sales), \"m\", MEDIAN(Sales[Amount]))",
            "EVALUATE DISTINCT(Sales[Qty])",
            "EVALUATE TOPN(5, VALUES(Sales[Client]), Sales[Client])",
        ],
    };
    check("shop", &tables, &shape, &cases);
}

/// A log: one table, sorted by time, its filter over several of its columns.
#[test]
fn a_logs_roles_answer_as_if_their_rows_were_alone() {
    let n = rows();
    let mut r = Rng(0x4842);
    let hours = 5_000usize;
    let level = draw(&mut r, n, 4, 0);
    let host = draw(&mut r, n, 200, 0);
    let ms = draw(&mut r, n, 5_000, 1);
    let size = draw(&mut r, n, 40_000, 0);
    let keep = |f: &dyn Fn(usize) -> bool| vec![("Event", (0..n).map(f).collect::<Vec<bool>>())];
    let cases = [
        Case {
            filters: vec![(
                "Event",
                "Event[Level] = \"L0\" || Event[Ms] > 4000 && Event[Host] <> \"h7\"",
            )],
            user: "x",
            kept: keep(&|i| level[i] == 1 || ms[i] > 4_001 && host[i] != 8),
        },
        Case {
            // (more values together than any condition is evaluated for one by one)
            filters: vec![("Event", "Event[Ms] * 4 > Event[Size]")],
            user: "x",
            kept: keep(&|i| ms[i].saturating_sub(1) * 4 > size[i] - 1),
        },
        Case {
            // (a measure, in the context of each row)
            filters: vec![("Event", "[Bytes] > 20000")],
            user: "x",
            kept: keep(&|i| size[i] > 20_001),
        },
        Case {
            filters: vec![("Event", "Event[Host] = USERPRINCIPALNAME()")],
            user: "H42",
            kept: keep(&|i| host[i] == 43),
        },
        Case {
            filters: vec![("Event", "Event[Host] = USERPRINCIPALNAME()")],
            user: "nobody",
            kept: keep(&|_| false),
        },
    ];
    let tables = [Table(
        "Event",
        vec![
            Col(
                "Hour",
                "int64",
                whole(0, 1, hours as u32),
                (0..n)
                    .map(|i| 1 + (i as u64 * hours as u64 / n as u64) as u32)
                    .collect(),
            ),
            Col("Level", "string", texts("L", 4), level.clone()),
            Col("Host", "string", texts("h", 200), host.clone()),
            Col("Ms", "int64", whole(0, 1, 5_000), ms.clone()),
            Col("Size", "int64", whole(0, 1, 40_000), size.clone()),
        ],
    )];
    let shape = Shape {
        rels: &[],
        measures: &[("Lines", "COUNTROWS(Event)"), ("Bytes", "SUM(Event[Size])")],
        items: &[],
        queries: &[
            "EVALUATE ROW(\"n\", [Lines], \"b\", [Bytes], \"m\", MAX(Event[Ms]), \"a\", AVERAGE(Event[Ms]), \
             \"f\", MIN(Event[Hour]), \"h\", DISTINCTCOUNT(Event[Host]), \"e\", CALCULATE([Lines], ALL(Event)))",
            "EVALUATE SUMMARIZECOLUMNS(Event[Level], \"n\", [Lines], \"b\", [Bytes])",
            "EVALUATE TOPN(12, SUMMARIZECOLUMNS(Event[Hour], \"n\", [Lines], \"b\", [Bytes]), Event[Hour])",
            "EVALUATE TOPN(9, SUMMARIZECOLUMNS(Event[Host], \"x\", SUMX(Event, Event[Ms] * Event[Size])), [x], DESC)",
            "EVALUATE ROW(\"p\", PERCENTILE.INC(Event[Ms], 0.95), \"s\", STDEV.P(Event[Ms]))",
            "EVALUATE VALUES(Event[Level])",
        ],
    };
    check("log", &tables, &shape, &cases);
}

/// Accounts and who may see them: a dynamic role that reaches two facts through a bridge, back from
/// its many side.
#[test]
fn a_bridges_roles_answer_as_if_their_rows_were_alone() {
    let n = rows() / 2;
    let mut r = Rng(0x4843);
    let (accounts, users) = (20_000u32, 50u32);
    let links = accounts as usize * 2;
    let link = |r: &mut Rng, n| draw(r, links, n, 0);
    let (who, acc) = (link(&mut r, users), link(&mut r, accounts));
    let posting = draw(&mut r, n, accounts, 0);
    let balance = draw(&mut r, n / 2, accounts, 0);
    let kind: Vec<u32> = (0..accounts).map(|k| 1 + k % 6).collect();
    let case = |user: &'static str, u: u32| {
        let mut seen = vec![false; accounts as usize];
        for (w, a) in who.iter().zip(&acc) {
            seen[*a as usize - 1] |= *w == u;
        }
        let of = |f: &[u32]| f.iter().map(|a| seen[*a as usize - 1]).collect::<Vec<bool>>();
        Case {
            filters: vec![("Person", "Person[Upn] = USERPRINCIPALNAME()")],
            user,
            kept: vec![
                ("Person", (1..=users).map(|k| k == u).collect()),
                ("Link", who.iter().map(|w| *w == u).collect()),
                ("Account", seen.clone()),
                ("Balance", of(&balance)),
                ("Posting", of(&posting)),
            ],
        }
    };
    let cases = [case("u7", 8), case("U21", 22)];
    let key = || whole(1_000_000, 17, accounts);
    let tables = [
        Table(
            "Person",
            vec![Col("Upn", "string", texts("u", users), (1..=users).collect())],
        ),
        Table(
            "Link",
            vec![
                Col("Upn", "string", texts("u", users), who.clone()),
                Col("Account", "int64", key(), acc.clone()),
            ],
        ),
        Table(
            "Account",
            vec![
                Col("Id", "int64", key(), (1..=accounts).collect()),
                Col("Kind", "string", texts("K", 6), kind.clone()),
            ],
        ),
        Table(
            "Balance",
            vec![
                Col("Account", "int64", key(), balance.clone()),
                Col(
                    "Value",
                    "decimal",
                    money(900, 90_000),
                    draw(&mut r, n / 2, 90_000, 0),
                ),
            ],
        ),
        Table(
            "Posting",
            vec![
                Col("Account", "int64", key(), posting.clone()),
                Col("Month", "int64", whole(1, 1, 24), draw(&mut r, n, 24, 0)),
                Col("Value", "decimal", money(100, 60_000), draw(&mut r, n, 60_000, 0)),
            ],
        ),
    ];
    let shape = Shape {
        rels: &[
            ("Link[Upn]", "Person[Upn]", false),
            ("Link[Account]", "Account[Id]", true),
            ("Posting[Account]", "Account[Id]", false),
            ("Balance[Account]", "Account[Id]", false),
        ],
        measures: &[
            ("Moved", "SUM(Posting[Value])"),
            ("Held", "SUM(Balance[Value])"),
            ("Ratio", "DIVIDE([Moved], [Held])"),
        ],
        items: &[],
        queries: &[
            "EVALUATE ROW(\"m\", [Moved], \"h\", [Held], \"n\", COUNTROWS(Posting), \"a\", COUNTROWS(Account), \
             \"p\", COUNTROWS(Person), \"d\", DISTINCTCOUNT(Posting[Account]))",
            "EVALUATE SUMMARIZECOLUMNS(Account[Kind], \"m\", [Moved], \"r\", [Ratio])",
            "EVALUATE SUMMARIZECOLUMNS(Person[Upn], Posting[Month], \"m\", [Moved])",
            "EVALUATE TOPN(15, SUMMARIZECOLUMNS(Account[Id], \"m\", [Moved], \"h\", [Held]), [m], DESC)",
            "EVALUATE TOPN(15, ADDCOLUMNS(VALUES(Account[Id]), \"r\", RANKX(ALL(Account[Id]), [Held])), [r], ASC)",
        ],
    };
    check("accounts", &tables, &shape, &cases);
}
