//! Products of columns past what a double holds, of Currency and of decimal numbers, against the evaluator
//! row by row (G490, causes 7, 11 and 17): random facts, products, sums of products and contexts. Whole
//! numbers and Currency must be the same digits, and so must a sum of doubles by blocks.
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::storage::blocks::blocks_hits;
use super::storage::blocks::vectors::{set_vectors_off, vector_hits};
use super::storage::iterx::iterx_hits;
use super::storage_fuzz::{Rng, col, packed};
use super::storage_tests::evaluate;
use crate::Session;

/// What the values of an expression are.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Of {
    Whole,
    Currency,
    Real,
}

const COLUMNS: &[(&str, &str)] = &[
    ("K", "int64"),
    ("G", "int64"),
    ("N", "int64"),
    ("Mid", "int64"),
    ("Huge", "int64"),
    ("Amount", "decimal"),
    ("Rate", "decimal"),
    ("Large", "decimal"),
    ("Weight", "double"),
    ("Round", "double"),
];

/// A fact of `rows` rows and its dimension.
fn model(r: &mut Rng, rows: u64, blanks: u64) -> Session {
    let mut s = Session::new();
    let mut step = |id: &str, p: Value| {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    };
    step("model.new", json!({"name": "Products", "culture": "en-US"}));
    let item: &[(&str, &str)] = &[
        ("K", "int64"),
        ("Grade", "string"),
        ("Price", "decimal"),
        ("Pack", "int64"),
        ("Share", "double"),
    ];
    for (t, cols) in [("Goods", item), ("F", COLUMNS)] {
        step(
            "table.add",
            json!({"name": t, "partition": {"source_type": "m", "expression": "#table({}, {})"}}),
        );
        for (c, ty) in cols {
            step("column.add", json!({"table": t, "name": c, "data_type": ty}));
        }
    }
    step("relationship.add", json!({"from": "F[K]", "to": "Goods[K]"}));
    let items = 5 + r.below(60);
    let mut v: Vec<Vec<CellValue>> = vec![Vec::new(); item.len()];
    for k in 1..=items {
        let values = [
            CellValue::Int(k as i64),
            CellValue::Text(format!("g{}", r.below(5))),
            CellValue::Decimal(r.below(9_000_000) as i64 + 1),
            CellValue::Int(r.below(4_000_000_000) as i64),
            CellValue::Real(r.below(1000) as f64 / 999.0),
        ];
        v.iter_mut().zip(values).for_each(|(c, x)| c.push(x));
    }
    let named = |of: &[(&str, &str)], v: Vec<Vec<CellValue>>, seg: Option<usize>| {
        let made = |values| match seg {
            Some(n) => packed(col(values), n),
            None => col(values),
        };
        let all = of.iter().zip(v);
        all.map(|((n, _), values)| (n.to_string(), made(values)))
            .collect::<Vec<_>>()
    };
    super::super::inject_table(&s, "Goods", items as usize, named(item, v, None));
    // few values met again and again, or nearly one a row
    let many = r.chance(60);
    let size = *r.pick(&[1_000u64, 1_000, 40_000_000, 3_000_000_000]);
    let groups = *r.pick(&[3u64, 40, 700]);
    let mut v: Vec<Vec<CellValue>> = vec![Vec::new(); COLUMNS.len()];
    for _ in 0..rows {
        let mut of = |most: u64| {
            let n = if many {
                r.below(most)
            } else {
                r.below(9) * (most / 9)
            };
            n as i64
        };
        let values = [
            CellValue::Int(1 + of(items + 2)),
            CellValue::Int(of(6) - 2),
            CellValue::Int(of(groups)),
            CellValue::Int(of(size) - 100),
            CellValue::Int(of(1 << 62) - (1 << 61)),
            CellValue::Decimal(of(20_000_000) - 1_000_000),
            CellValue::Decimal(of(30_000)),
            CellValue::Decimal(of(1 << 50) - (1 << 48)),
            CellValue::Real(of(1 << 40) as f64 / 7.0 - 1.0e10),
            CellValue::Real(of(5_000) as f64),
        ];
        for (i, (c, x)) in v.iter_mut().zip(values).enumerate() {
            let blank = i > 0 && r.below(100) < blanks;
            c.push(if blank { CellValue::Null } else { x });
        }
    }
    let seg = *r.pick(&[257usize, 2048, 65_536]);
    super::super::inject_table(&s, "F", rows as usize, named(COLUMNS, v, Some(seg)));
    s
}

/// A factor and what it is.
fn factor(r: &mut Rng) -> (String, Of) {
    let (text, of) = match r.below(17) {
        0 | 1 => ("F[G]", Of::Whole),
        2 | 3 => ("F[Mid]", Of::Whole),
        4 => ("F[Huge]", Of::Whole),
        5 | 6 => ("F[Amount]", Of::Currency),
        7 | 8 => ("F[Rate]", Of::Currency),
        9 => ("F[Large]", Of::Currency),
        10 => ("F[Weight]", Of::Real),
        11 => ("F[Round]", Of::Real),
        12 => ("RELATED(Goods[Price])", Of::Currency),
        13 | 14 => ("RELATED(Goods[Pack])", Of::Whole),
        15 => ("RELATED(Goods[Share])", Of::Real),
        _ => {
            let (n, of) = *r.pick(&[("3", Of::Whole), ("900000007", Of::Whole), ("0.37", Of::Real)]);
            return (n.into(), of);
        }
    };
    (text.into(), of)
}

fn product(r: &mut Rng) -> (String, Of) {
    let (mut text, mut of) = factor(r);
    for _ in 0..1 + r.below(5) / 4 {
        let (more, by) = factor(r);
        text = format!("{text} * {more}");
        of = match (of, by) {
            (Of::Whole, Of::Whole) => Of::Whole,
            (Of::Currency, Of::Currency) => Of::Real,
            (Of::Currency, _) | (_, Of::Currency) => Of::Currency,
            _ => Of::Real,
        };
    }
    (text, of)
}

fn body(r: &mut Rng) -> (String, Of) {
    let (one, of) = product(r);
    // (a Currency beside a whole number is whole where the first is blank: values of both types in one
    // cell are added as doubles)
    let sum = |a: Of, b: Of| if a == b { a } else { Of::Real };
    match r.below(10) {
        0..=5 => (one, of),
        6 | 7 => {
            let (two, by) = product(r);
            (format!("{one} {} {two}", r.pick(&["+", "-"])), sum(of, by))
        }
        8 => (format!("VAR x = {one} RETURN -x"), of),
        _ => {
            let (two, by) = product(r);
            let of = sum(of, by);
            (format!("IF(F[G] > 1, {one}, {two})"), of)
        }
    }
}

fn query(r: &mut Rng) -> (String, Of) {
    let (body, of) = body(r);
    let f = *r.pick(&["SUMX", "SUMX", "SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX"]);
    let source = *r.pick(&[
        "F",
        "F",
        "F",
        "FILTER(F, F[Mid] > 40)",
        "FILTER(F, F[G] * F[N] > 3)",
    ]);
    let mut item = format!("{f}({source}, {body})");
    if r.chance(20) {
        item = format!("CALCULATE({item}, F[G] > {})", r.below(3));
    }
    let g = *r.pick(&["Goods[Grade]", "F[G]", "F[N]"]);
    let q = match r.below(4) {
        0 => format!("EVALUATE ROW(\"v\", {item})"),
        _ => format!("EVALUATE SUMMARIZECOLUMNS({g}, \"v\", {item}) ORDER BY {g}"),
    };
    (q, if f == "COUNTX" { Of::Whole } else { of })
}

fn setting(name: &str, default: u64) -> u64 {
    let set = bicraft_env::var(name).ok().and_then(|v| v.parse().ok());
    set.unwrap_or(default)
}

fn cleared(s: &mut Session, q: &str) -> Result<Value, String> {
    s.execute("dax.clear_cache", &json!({})).unwrap();
    evaluate(s, q, true)
}

#[test]
fn products_of_columns_have_the_digits_of_the_evaluation_row_by_row() {
    let _own = super::batch::own_types();
    let cases = setting("BICRAFT_FUZZ_CASES", 300);
    let start = setting("BICRAFT_FUZZ_SEED", 0x9A0D_0001);
    let mut failures = Vec::new();
    // answered, and by blocks: of whole numbers, Currency, decimal numbers
    let mut met = [(0u64, 0u64); 3];
    let mut refused = std::collections::BTreeMap::new();
    for m in 0..cases.div_ceil(25) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let rows = 300 + r.below(2_700);
        let blanks = *r.pick(&[0, 5, 60]);
        let mut s = model(&mut r, rows, blanks);
        for _ in 0..25 {
            let (q, of) = query(&mut r);
            let reference = evaluate(&mut s, &q, false);
            // (without vectors, blocks compute what is added row after row alone)
            set_vectors_off(true);
            let before = blocks_hits().1;
            let off = cleared(&mut s, &q);
            let by_row = blocks_hits().1 > before;
            set_vectors_off(false);
            let before = blocks_hits().1;
            let got = cleared(&mut s, &q);
            let fast = blocks_hits().1 > before;
            let warm = evaluate(&mut s, &q, true);
            let at = &mut met[of as usize];
            at.0 += u64::from(reference.is_ok());
            if let Err(e) = &reference {
                *refused
                    .entry(e.chars().take(60).collect::<String>())
                    .or_insert(0u64) += 1;
            }
            at.1 += u64::from(fast);
            if reference != off || reference != got || got != warm {
                failures.push(format!(
                    "seed {seed}, {rows} rows, {of:?}, by blocks: {fast}, row after row: {by_row}\n  {q}\n  reference \
                     {reference:?}\n  off       {off:?}\n  got       {got:?}\n  warm      {warm:?}"
                ));
            }
        }
        if failures.len() >= 4 {
            break;
        }
    }
    println!("(answered, by blocks) whole, Currency, decimal: {met:?}; refused: {refused:?}");
    let shown: Vec<String> = failures.iter().map(|f| f.chars().take(3_000).collect()).collect();
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        shown.join("\n")
    );
    // each kind must meet the path, else this compares the evaluator with itself
    assert!(
        met.iter().all(|(ok, fast)| ok * 20 > cases && fast * 50 > cases),
        "{met:?}"
    );
}

/// Whole numbers whose values, or whose sum alone, pass what a double holds: from the sums of exact products
/// or by blocks, to the last digit.
#[test]
fn whole_products_past_a_double_take_a_fast_path() {
    let _evaluator = crate::preview::by_evaluator();
    let mut s = model(&mut Rng(3), 6_000, 5);
    let mut wrong = Vec::new();
    for body in [
        "F[Huge] * F[G]",
        "F[Mid] * F[Mid] * F[Mid]",
        "VAR x = F[Mid] RETURN x * 900000007 - F[Huge]",
        "IF(F[G] > 0, F[Huge], F[Mid])",
    ] {
        for f in ["SUMX", "AVERAGEX", "MINX", "MAXX"] {
            let q = format!("EVALUATE SUMMARIZECOLUMNS(F[N], \"v\", {f}(FILTER(F, F[Mid] <> F[N]), {body}))");
            let q = format!("{q} ORDER BY F[N]");
            let reference = evaluate(&mut s, &q, false);
            let before = (blocks_hits().1, iterx_hits().0);
            let got = cleared(&mut s, &q);
            let fast = (blocks_hits().1, iterx_hits().0) != before;
            if reference.is_err() || got != reference || !fast {
                wrong.push(format!("{q}\n  a fast path: {fast}\n  {reference:?}\n  {got:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Few combinations of values met in many cells go by blocks, on vectors or not, sums of doubles too, and each
/// cell has the bits it has on its own.
#[test]
fn combinations_met_in_many_cells_go_by_blocks() {
    // a fact of many values of `N`
    let (mut s, n) = (0..40)
        .find_map(|seed| {
            let mut s = model(&mut Rng(seed), 6_000, 5);
            let of = evaluate(&mut s, "EVALUATE VALUES(F[N]) ORDER BY F[N]", true).unwrap();
            let rows = of.pointer("/results/0/rows").and_then(Value::as_array)?;
            Some((s, rows.get(100)?["F[N]"].clone()))
        })
        .unwrap();
    let mut wrong = Vec::new();
    for body in ["IF(F[G] > 1, F[G] * 7, F[G])", "(F[G] + 10) / 7"] {
        let q = format!("SUMX(F, {body})");
        let all = format!("EVALUATE SUMMARIZECOLUMNS(F[N], \"v\", {q}) ORDER BY F[N]");
        let reference = evaluate(&mut s, &all, false).unwrap();
        for vectors in [false, true] {
            set_vectors_off(!vectors);
            let before = (blocks_hits().1, vector_hits());
            let got = cleared(&mut s, &all).unwrap();
            let hit = (blocks_hits().1 > before.0, vector_hits() > before.1);
            let alone = cleared(
                &mut s,
                &format!("EVALUATE ROW(\"v\", CALCULATE({q}, F[N] = {n}))"),
            )
            .unwrap();
            set_vectors_off(false);
            let rows = got.pointer("/results/0/rows").and_then(Value::as_array).unwrap();
            let of_one = rows.iter().find(|r| r["F[N]"] == n).unwrap();
            let same_alone = Some(&of_one["[v]"]) == alone.pointer("/results/0/rows/0/[v]");
            if hit != (true, vectors) || got != reference || !same_alone {
                wrong.push(format!(
                    "{q}, vectors {vectors}: by blocks and on vectors {hit:?}, alone {same_alone}\n  {reference}\n  {got}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
