//! The value filter behavior of a model (G1501, G1489), judged by combinations listed by hand: the rows that the filters given to a
//! query keep are written here one by one, and what `ALL` leaves of them is read from that list, over models drawn at random.
//!
//! Role: check filter column

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use super::same_tests::{reference, var};
use super::storage_fuzz::Rng;
use super::storage_tests::evaluate;
use crate::Session;

const YEARS: [u32; 3] = [2022, 2023, 2024];
const TINTS: [&str; 4] = ["Blue", "Green", "Red", "White"];
const SIZES: [&str; 3] = ["L", "M", "S"];
/// The columns that filters and groups are on, of a product.
const COLUMNS: [&str; 3] = ["Year", "Tint", "Size"];

/// The values of each group.
type Answer = BTreeMap<Vec<String>, Vec<Option<u32>>>;

/// A product: the codes of its columns, and what it sold.
type Product = ([usize; 3], Option<u32>);

fn csv_of(rows: impl Iterator<Item = String>, head: &str) -> String {
    rows.fold(format!("{head}\n"), |all, r| all + &r + "\n")
}

fn said(column: usize, code: usize) -> String {
    match column {
        0 => YEARS[code].to_string(),
        1 => TINTS[code].into(),
        _ => SIZES[code].into(),
    }
}

fn written(column: usize, code: usize) -> String {
    match column {
        0 => said(0, code),
        _ => format!("\"{}\"", said(column, code)),
    }
}

fn run(s: &mut Session, id: &str, params: Value) {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"));
}

/// Products in a table, and the same in tables of their own, one for each column, that the sales lead to.
fn model(products: &[Product], behavior: Option<&str>) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Products"}));
    let all = || products.iter().enumerate();
    let goods = all().map(|(i, (c, _))| format!("{i},{},{},{}", said(0, c[0]), said(1, c[1]), said(2, c[2])));
    let sales = all().filter_map(|(i, (_, n))| Some(format!("{i},{}", (*n)?)));
    let apart = all().filter_map(|(_, (c, n))| {
        Some(format!(
            "{},{},{},{}",
            said(0, c[0]),
            said(1, c[1]),
            said(2, c[2]),
            (*n)?
        ))
    });
    run(
        &mut s,
        "table.import",
        json!({"name": "Good", "csv": csv_of(goods, "Id,Year,Tint,Size")}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Sold", "csv": csv_of(sales, "Id,Units")}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Star", "csv": csv_of(apart, "Year,Tint,Size,Units")}),
    );
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Sold[Id]", "to": "Good[Id]"}),
    );
    for (i, n) in [3, 4, 3].into_iter().enumerate() {
        let c = COLUMNS[i];
        let rows = csv_of((0..n).map(|k| said(i, k)), c);
        run(
            &mut s,
            "table.import",
            json!({"name": format!("{c}s"), "csv": rows}),
        );
        let link = json!({"from": format!("Star[{c}]"), "to": format!("{c}s[{c}]")});
        run(&mut s, "relationship.add", link);
    }
    let extra = &mut s.model.as_mut().unwrap().extra;
    match behavior {
        Some(b) => extra.insert("valueFilterBehavior".into(), json!(b)),
        None => extra.remove("valueFilterBehavior"),
    };
    s
}

/// A set of codes of some columns, drawn.
fn some(r: &mut Rng, n: usize, chance: u64) -> Vec<usize> {
    let of: Vec<usize> = (0..n).filter(|_| r.chance(chance)).collect();
    if of.is_empty() {
        vec![r.below(n as u64) as usize]
    } else {
        of
    }
}

/// The columns of `all` but at the places `gone`; those kept of a combination.
fn part(combo: &[usize], cols: &[usize], stay: &dyn Fn(usize) -> bool) -> Vec<usize> {
    let of = cols.iter().zip(combo).filter(|(c, _)| stay(**c));
    of.map(|(_, k)| *k).collect()
}

/// The sum of the sales that the list `kept` of combinations of `cols` leaves in the cell `cell` of `groups` once the filters on
/// `gone` are taken away. `cut`: the list has the combinations of the cell alone.
fn left(
    products: &[Product],
    (cols, kept): (&[usize], &BTreeSet<Vec<usize>>),
    (groups, cell): (&[usize], &[usize]),
    gone: &[usize],
    cut: bool,
) -> Option<u32> {
    let stays = |c: usize| !gone.contains(&c);
    let in_cell = |combo: &&Vec<usize>| {
        !cut || cols
            .iter()
            .zip(*combo)
            .all(|(c, k)| groups.iter().zip(cell).all(|(g, own)| g != c || own == k))
    };
    let rest: BTreeSet<Vec<usize>> = kept
        .iter()
        .filter(in_cell)
        .map(|k| part(k, cols, &stays))
        .collect();
    let all_gone = !cols.iter().any(|c| stays(*c));
    let mut sum = None;
    for (c, n) in products {
        let of: Vec<usize> = cols.iter().filter(|x| stays(**x)).map(|x| c[*x]).collect();
        let there = groups
            .iter()
            .zip(cell)
            .all(|(g, own)| !stays(*g) || c[*g] == *own);
        if there && (all_gone || rest.contains(&of)) {
            sum = match (sum, n) {
                (s, None) => s,
                (s, Some(n)) => Some(s.unwrap_or(0) + n),
            };
        }
    }
    sum
}

fn rows(v: &Value, groups: usize) -> Answer {
    let t = &v["results"][0];
    let names: Vec<&str> = (t["columns"].as_array().unwrap().iter())
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    let of = |r: &Value| {
        let at = |n: &&str| r[*n].clone();
        let key = names[..groups]
            .iter()
            .map(at)
            .map(|v| v.as_str().map_or(v.to_string(), Into::into));
        let values = names[groups..]
            .iter()
            .map(at)
            .map(|v| v.as_f64().map(|x| x as u32));
        (key.collect(), values.collect())
    };
    t["rows"].as_array().unwrap().iter().map(of).collect()
}

/// A question, and what it is to answer for each cell.
fn asked(r: &mut Rng, products: &[Product], independent: bool) -> (String, usize, Answer) {
    let sizes = [3, 4, 3];
    let of_one_table = r.chance(50);
    let column = |c: usize| match of_one_table {
        true => format!("Good[{}]", COLUMNS[c]),
        false => format!("{0}s[{0}]", COLUMNS[c]),
    };
    let facts = if of_one_table {
        "SUM(Sold[Units])"
    } else {
        "SUM(Star[Units])"
    };
    let cols: Vec<usize> = match r.below(5) {
        0 => vec![0, 1, 2],
        1 => vec![1, 2],
        2 => vec![0, 2],
        _ => vec![0, 1],
    };
    let together = !of_one_table || r.chance(40);
    let (filters, listed): (Vec<String>, BTreeSet<Vec<usize>>) = if together {
        // (combinations drawn, as a filter on a measure or a click keeps)
        let mut all = BTreeSet::new();
        for (c, _) in products {
            if r.chance(35) {
                all.insert(cols.iter().map(|x| c[*x]).collect::<Vec<_>>());
            }
        }
        if all.is_empty() {
            all.insert(cols.iter().map(|x| products[0].0[*x]).collect());
        }
        let one = |k: &Vec<usize>| {
            let v: Vec<String> = cols.iter().zip(k).map(|(c, k)| written(*c, *k)).collect();
            format!("({})", v.join(", "))
        };
        let of: Vec<String> = all.iter().map(one).collect();
        let on: Vec<String> = cols.iter().map(|c| column(*c)).collect();
        (
            vec![format!("TREATAS({{{}}}, {})", of.join(", "), on.join(", "))],
            all,
        )
    } else {
        let sets: Vec<Vec<usize>> = cols.iter().map(|c| some(r, sizes[*c], 45)).collect();
        let text = cols.iter().zip(&sets).map(|(c, set)| {
            let of: Vec<String> = set.iter().map(|k| written(*c, *k)).collect();
            format!("TREATAS({{{}}}, {})", of.join(", "), column(*c))
        });
        let text = text.collect();
        // (independent: each says its own values; one: the combinations that a product has)
        let mut all = BTreeSet::new();
        match independent {
            true => {
                let mut combos = vec![Vec::new()];
                for set in &sets {
                    combos = combos
                        .iter()
                        .flat_map(|c: &Vec<usize>| set.iter().map(move |k| [&c[..], &[*k]].concat()))
                        .collect();
                }
                all.extend(combos);
            }
            false => {
                for (c, _) in products {
                    let k: Vec<usize> = cols.iter().map(|x| c[*x]).collect();
                    if k.iter().zip(&sets).all(|(k, set)| set.contains(k)) {
                        all.insert(k);
                    }
                }
            }
        }
        (text, all)
    };
    let groups: Vec<usize> = (0..3).filter(|_| r.chance(40)).collect();
    let mut gone: Vec<Vec<usize>> = vec![vec![]];
    for _ in 0..3 {
        gone.push((0..3).filter(|_| r.chance(45)).collect());
    }
    let values = gone.iter().enumerate().map(|(i, g)| {
        let frees: Vec<String> = g.iter().map(|c| format!("ALL({})", column(*c))).collect();
        match g.is_empty() {
            true => format!("\"v{i}\", {facts}"),
            false => format!("\"v{i}\", CALCULATE({facts}, {})", frees.join(", ")),
        }
    });
    let by = groups.iter().map(|c| column(*c));
    let all: Vec<String> = by.chain(filters).chain(values).collect();
    let q = format!("EVALUATE SUMMARIZECOLUMNS({})", all.join(", "));
    // the cells: of one table, those of a product; of several, every member beside every other, where the list has them
    let mut cells: BTreeSet<Vec<usize>> = BTreeSet::new();
    let fits = |c: &[usize; 3]| {
        let own: Vec<(usize, usize)> = groups
            .iter()
            .filter(|g| cols.contains(g))
            .map(|g| (*g, c[*g]))
            .collect();
        listed.iter().any(|k| {
            own.iter()
                .all(|(g, v)| cols.iter().zip(k).all(|(x, k)| x != g || k == v))
        })
    };
    if of_one_table {
        for (c, _) in products {
            if listed.contains(&cols.iter().map(|x| c[*x]).collect::<Vec<_>>()) {
                cells.insert(groups.iter().map(|g| c[*g]).collect());
            }
        }
    } else {
        for a in 0..3 {
            for b in 0..4 {
                for c in 0..3 {
                    if fits(&[a, b, c]) {
                        cells.insert(groups.iter().map(|g| [a, b, c][*g]).collect());
                    }
                }
            }
        }
    }
    if groups.is_empty() {
        cells.insert(Vec::new());
    }
    let mut want = BTreeMap::new();
    for cell in cells {
        let of = |gone: &Vec<usize>| left(products, (&cols, &listed), (&groups, &cell), gone, !independent);
        let values: Vec<Option<u32>> = gone.iter().map(of).collect();
        if values.iter().any(Option::is_some) {
            want.insert(
                groups.iter().zip(&cell).map(|(g, k)| said(*g, *k)).collect(),
                values,
            );
        }
    }
    (q, groups.len(), want)
}

fn judged(behavior: Option<&str>, seed: u64) {
    let more = var("BICRAFT_FUZZ_CASES", 1);
    let mut r = Rng(seed);
    for _ in 0..12 * more.max(1) {
        let n = 6 + r.below(14) as usize;
        let products: Vec<Product> = (0..n)
            .map(|_| {
                let c = [r.below(3) as usize, r.below(4) as usize, r.below(3) as usize];
                (c, r.chance(85).then(|| 1 + r.below(900) as u32))
            })
            .collect();
        let mut s = model(&products, behavior);
        for _ in 0..14 {
            let (q, groups, want) = asked(&mut r, &products, behavior == Some("independent"));
            for (way, got) in [
                ("as it is", evaluate(&mut s, &q, true)),
                ("general", reference(&mut s, &q)),
            ] {
                let got = rows(&got.unwrap_or_else(|e| panic!("{q}: {e}")), groups);
                assert_eq!(got, want, "{way}, {behavior:?}: {q}\n{products:?}");
            }
        }
    }
}

#[test]
fn what_is_left_of_filters_is_what_the_combinations_listed_say() {
    judged(None, 0x1501);
}

#[test]
fn what_is_left_of_coalesced_filters_is_what_the_combinations_listed_say() {
    judged(Some("coalesced"), 0x1502);
}

#[test]
fn what_is_left_of_independent_filters_is_what_each_says() {
    judged(Some("independent"), 0x1503);
}
