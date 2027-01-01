//! Row expressions computed on vectors (`preview_eval_vectors.rs`) against the general evaluator and
//! against the blocks they replace: random conditions, `IF`, `SWITCH`, `DIVIDE` and arithmetic over whole
//! numbers, Currency and doubles, with blanks, zeros under a division, amounts beside numbers and values
//! an array may not hold. `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use serde_json::{Value, json};

use super::storage::blocks::blocks_hits;
use super::storage::blocks::held_hits;
use super::storage::blocks::vectors::{set_vectors_off, vector_hits};
use super::storage_fuzz::{Rng, Spec, big_spec, model, model_coded, spec};
use super::storage_tests::evaluate;

const QTY: &str = "Ventes[Quantite]";
const AMOUNT: &str = "Ventes[Montant]";
const WEIGHT: &str = "Ventes[Poids]";
const PRICE: &str = "RELATED(Produit[Prix])";

/// An expression over a row of `Ventes`.
fn number(r: &mut Rng, depth: u32) -> String {
    if depth == 0 || r.chance(15) {
        return match r.below(10) {
            0 | 1 => QTY.into(),
            2 | 3 => AMOUNT.into(),
            4 | 5 => WEIGHT.into(),
            6 => PRICE.into(),
            7 => r.pick(&["0", "1", "-3", "0.5", "2.0", "1000000"]).to_string(),
            8 => "CURRENCY(1.25)".into(),
            _ => "Ventes[ClientKey]".into(),
        };
    }
    let d = depth - 1;
    match r.below(12) {
        0..=3 => {
            let op = *r.pick(&["+", "-", "*", "*", "/"]);
            format!("({} {op} {})", number(r, d), number(r, d))
        }
        4 | 5 => format!("IF({}, {}, {})", condition(r, d), number(r, d), number(r, d)),
        6 => format!("IF({}, {}, 0)", condition(r, d), *r.pick(&[QTY, AMOUNT, WEIGHT])),
        7 => format!("IF({}, {})", condition(r, d), number(r, d)),
        8 => format!("DIVIDE({}, {})", number(r, d), number(r, d)),
        9 => format!("DIVIDE({}, {}, {})", number(r, d), number(r, d), number(r, d)),
        10 => format!(
            "SWITCH({}, {}, {}, {}, {}, {})",
            QTY,
            r.below(5),
            number(r, d),
            r.below(9),
            number(r, d),
            number(r, d)
        ),
        _ => {
            let x = number(r, d);
            match r.below(3) {
                0 => format!("COALESCE({x}, {})", number(r, d)),
                1 => format!("ABS({x})"),
                _ => format!("-{x}"),
            }
        }
    }
}

fn condition(r: &mut Rng, depth: u32) -> String {
    let d = depth.saturating_sub(1);
    match r.below(10) {
        0 => format!("ISBLANK({})", number(r, d)),
        1 => "RELATED(Produit[Categorie]) = \"C02\"".into(),
        2 if depth > 0 => format!("NOT({})", condition(r, d)),
        3 if depth > 0 => format!("{} && {}", condition(r, d), condition(r, d)),
        4 if depth > 0 => format!("({} || {})", condition(r, d), condition(r, d)),
        5 if depth > 0 => format!("OR({}, {})", condition(r, d), condition(r, d)),
        6 => format!("Ventes[Livraison] > DATE(2021, {}, 1)", 1 + r.below(12)),
        _ => format!(
            "{} {} {}",
            number(r, d),
            r.pick(&["=", "<>", "<", "<=", ">", ">="]),
            number(r, 0)
        ),
    }
}

fn query(r: &mut Rng) -> String {
    let f = *r.pick(&["SUMX", "SUMX", "SUMX", "AVERAGEX", "COUNTX"]);
    let source = match r.below(3) {
        0 => format!("FILTER(Ventes, {})", condition(r, 2)),
        _ => "Ventes".into(),
    };
    let it = format!("{f}({source}, {})", number(r, 3));
    let it = match r.below(5) {
        0 => format!("CALCULATE({it}, Ventes[Quantite] > {})", r.below(5)),
        1 => format!(
            "CALCULATE({it}, Calendrier[Mois] IN {{1, 2, {}}})",
            3 + r.below(9)
        ),
        _ => it,
    };
    let by = *r.pick(&[
        "Produit[Categorie]",
        "Magasin[Region]",
        "Calendrier[Mois]",
        "Ventes[Quantite]",
        "Produit[Categorie], Calendrier[Annee]",
        "Ventes[ClientKey]",
    ]);
    match r.below(5) {
        0 => format!("EVALUATE ROW(\"v\", {it})"),
        _ => format!("EVALUATE SUMMARIZECOLUMNS({by}, \"v\", {it}) ORDER BY {by}"),
    }
}

/// A date of a row of `Ventes`, or one computed from it.
fn date(r: &mut Rng, depth: u32) -> String {
    if depth == 0 {
        return r
            .pick::<&str>(&[
                "Ventes[Livraison]",
                "Ventes[Date]",
                "RELATED(Calendrier[Date])",
                "DATE(2021, 6, 30)",
            ])
            .to_string();
    }
    let d = depth - 1;
    match r.below(6) {
        0 => format!("({} + {})", date(r, d), call(r, d)),
        1 => format!(
            "({} - {})",
            date(r, d),
            r.pick::<&str>(&["1", "0.75", QTY, AMOUNT])
        ),
        2 => format!("EDATE({}, {})", date(r, d), r.pick::<&str>(&["1", "-13", QTY])),
        3 => format!("EOMONTH({}, 0)", date(r, d)),
        4 => format!(
            "{}({}, {})",
            r.pick::<&str>(&["MIN", "MAX"]),
            date(r, d),
            date(r, d)
        ),
        _ => format!("IF({}, {}, {})", condition(r, d), date(r, d), date(r, d)),
    }
}

/// An expression over a row of `Ventes` with functions of numbers and of dates.
fn call(r: &mut Rng, depth: u32) -> String {
    if depth == 0 {
        return number(r, 1);
    }
    let d = depth - 1;
    let places = ["2", "0", "-1", "3", "5", "BLANK()", QTY];
    match r.below(20) {
        0 | 1 => format!("ROUND({}, {})", call(r, d), r.pick::<&str>(&places)),
        2 => format!(
            "{}({}, {})",
            r.pick::<&str>(&["ROUNDUP", "ROUNDDOWN", "TRUNC"]),
            call(r, d),
            r.pick::<&str>(&places)
        ),
        3 => format!("{}({})", r.pick::<&str>(&["INT", "TRUNC", "SIGN"]), call(r, d)),
        4 | 5 => format!(
            "MOD({}, {})",
            call(r, d),
            r.pick::<&str>(&["7", "0.3", "-4", "2.5", QTY, WEIGHT])
        ),
        6 => format!(
            "POWER({}, {})",
            call(r, d),
            r.pick::<&str>(&["2", "0.5", "-1", "0", QTY])
        ),
        7 => format!("({} ^ {})", call(r, d), r.pick::<&str>(&["2", "0", QTY])),
        8..=10 => format!(
            "{}({}, {})",
            r.pick::<&str>(&["MIN", "MAX"]),
            call(r, d),
            call(r, d)
        ),
        11 => format!("SQRT(ABS({}))", call(r, d)),
        12 => format!(
            "{}(ABS({}) + 1)",
            r.pick::<&str>(&["LN", "LOG10", "LOG"]),
            call(r, d)
        ),
        13 => format!(
            "{}({}, {})",
            r.pick::<&str>(&["QUOTIENT", "CEILING", "FLOOR"]),
            call(r, d),
            r.pick::<&str>(&["3", "0.5"])
        ),
        14 => format!(
            "IF({} == {}, {}, {})",
            call(r, d),
            number(r, 0),
            number(r, 0),
            number(r, 0)
        ),
        15 => format!("({} - {})", date(r, d), date(r, d)),
        16 => format!(
            "(({} - {}) * {})",
            date(r, d),
            date(r, 0),
            r.pick::<&str>(&["24", QTY, WEIGHT])
        ),
        17 => format!(
            "DATEDIFF({}, {}, {})",
            date(r, d),
            date(r, d),
            r.pick::<&str>(&[
                "SECOND", "MINUTE", "HOUR", "DAY", "WEEK", "MONTH", "QUARTER", "YEAR"
            ])
        ),
        18 => format!(
            "{}({} + {} / 7)",
            r.pick::<&str>(&["YEAR", "MONTH", "DAY", "QUARTER", "HOUR", "MINUTE", "SECOND"]),
            date(r, d),
            QTY
        ),
        _ => format!(
            "({} {} {})",
            call(r, d),
            r.pick::<&str>(&["+", "-", "*"]),
            call(r, d)
        ),
    }
}

/// Functions of numbers and of dates, `==`, and the least and the greatest value of an expression.
#[test]
fn functions_on_vectors_answer_as_the_general_evaluator() {
    let _own = super::batch::own_types();
    let (answered, fast) = compared("functions", 0x0234_0001, |r| {
        let f = *r.pick::<&str>(&["SUMX", "SUMX", "AVERAGEX", "COUNTX", "MINX", "MAXX"]);
        let of = match (f, r.below(6)) {
            ("COUNTX" | "MINX" | "MAXX", 0) => date(r, 2),
            _ => call(r, 2),
        };
        let source = match r.below(4) {
            0 => format!("FILTER(Ventes, {} > {})", call(r, 1), number(r, 0)),
            1 => format!("FILTER(Ventes, {} > {})", date(r, 1), date(r, 0)),
            _ => "Ventes".into(),
        };
        let by = *r.pick::<&str>(&["Produit[Categorie]", "Calendrier[Mois]", "Ventes[ClientKey]"]);
        format!("EVALUATE SUMMARIZECOLUMNS({by}, \"v\", {f}({source}, {of})) ORDER BY {by}")
    });
    assert!(answered >= 4, "{answered} of 10 answered");
    assert!(fast >= 2, "{fast} of 10 on vectors");
}

/// Each function is computed on vectors: none is left to the values one by one.
#[test]
fn each_function_has_its_vectors() {
    let _own = super::batch::own_types();
    let mut s = model_coded(
        &Spec {
            rows: 6_000,
            ..big_spec()
        },
        11,
    );
    let mut left = Vec::new();
    for of in [
        "ROUND(Ventes[Montant] * 0.37, 1)",
        "INT(Ventes[Montant] / 7)",
        "MOD(Ventes[ClientKey], 7) * Ventes[Poids]",
        "POWER(Ventes[Montant], 2)",
        "MIN(Ventes[Montant], Ventes[ClientKey])",
        "MAX(1.7 * Ventes[Montant], 0)",
        "(Ventes[Livraison] - Ventes[Date]) * 24 + Ventes[ClientKey]",
        "DATEDIFF(Ventes[Date], Ventes[Livraison], DAY) * Ventes[ClientKey]",
        "YEAR(Ventes[Livraison] + Ventes[Quantite]) * Ventes[ClientKey]",
        "IF(Ventes[Montant] == 0, 1, Ventes[ClientKey])",
        "LN(ABS(Ventes[Montant]) + 1)",
    ] {
        for f in ["SUMX", "MINX", "MAXX", "STDEVX.P", "VARX.S"] {
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"v\", {f}(Ventes, {of})) ORDER BY Magasin[Region]"
            );
            let want = evaluate(&mut s, &q, false);
            let before = vector_hits();
            assert_eq!(cleared(&mut s, &q), want, "{q}");
            if vector_hits() == before {
                left.push(q);
            }
        }
    }
    assert!(left.is_empty(), "{}", left.join("\n"));
}

fn setting(name: &str, default: u64) -> u64 {
    bicraft_env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn cleared(s: &mut crate::Session, q: &str) -> Result<Value, String> {
    s.execute("dax.clear_cache", &json!({})).unwrap();
    evaluate(s, q, true)
}

/// Questions that `query` draws over drawn models, with and without the vectors and on three threads, beside the general evaluator:
/// how many of ten are answered, and computed on vectors.
fn compared(what: &str, seed: u64, mut query: impl FnMut(&mut Rng) -> String) -> (u64, u64) {
    let cases = setting("BICRAFT_FUZZ_CASES", 400);
    let start = setting("BICRAFT_FUZZ_SEED", seed);
    let (mut answered, mut fast) = (0u64, 0u64);
    let mut failures = Vec::new();
    for m in 0..cases.div_ceil(25) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let sp = Spec {
            rows: 300 + r.below(2_500),
            ..spec(&mut r)
        };
        // (ids that say the values, and codes of values)
        let mut s = match m % 2 {
            0 => model(&sp, seed),
            _ => model_coded(&sp, seed),
        };
        for _ in 0..25 {
            let q = query(&mut r);
            let reference = evaluate(&mut s, &q, false);
            set_vectors_off(true);
            let off = cleared(&mut s, &q);
            set_vectors_off(false);
            let before = vector_hits();
            let got = cleared(&mut s, &q);
            fast += u64::from(vector_hits() > before);
            // (whichever thread adds a row)
            bicraft_scan::set_threads(Some(3));
            let threads = cleared(&mut s, &q);
            bicraft_scan::set_threads(None);
            if threads != got {
                failures.push(format!("seed {seed}, 3 threads\n  {q}\n  {got:?}\n  {threads:?}"));
            }
            answered += u64::from(reference.is_ok());
            if reference != got || off != got {
                failures.push(format!(
                    "seed {seed} {sp:?}\n  {q}\n  reference {reference:?}\n  off       {off:?}\n  got       {got:?}"
                ));
            }
        }
        if failures.len() >= 4 {
            break;
        }
    }
    println!("{what}: {answered} answered, {fast} on vectors");
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
    (answered * 10 / cases.max(1), fast * 10 / cases.max(1))
}

#[test]
fn row_expressions_on_vectors_answer_as_the_general_evaluator() {
    let _own = super::batch::own_types();
    let (answered, fast) = compared("expressions", 0x7EC7_0001, query);
    // the path must run, else this compares the evaluator with itself
    assert!(
        answered >= 5 && fast >= 2,
        "{answered} answered, {fast} on vectors, of ten"
    );
}

/// Conditions and expressions of columns with nearly as many values as rows, amounts and whole numbers, which are read as
/// one number for each row: on vectors, by blocks, and where a filter shows few rows.
#[test]
fn numbers_held_for_each_row_answer_as_the_general_evaluator() {
    let _own = super::batch::own_types();
    let sp = Spec {
        rows: 6_000,
        ..big_spec()
    };
    let mut s = model_coded(&sp, 11);
    let mut wrong = Vec::new();
    let wheres = [
        "Ventes[Montant] > 250.5",
        "Ventes[Montant] < 90 || Ventes[ClientKey] >= 20000",
        "Ventes[Montant] <> 100 && Ventes[ClientKey] <= 15000",
        "Ventes[Montant] + Ventes[ClientKey] > 12000.25",
        "Ventes[Montant] = 0 || NOT(Ventes[ClientKey] > 400)",
        "Ventes[Quantite] = 3 && 300 >= Ventes[Montant]",
    ];
    let bodies = [
        "Ventes[Montant]",
        "IF(Ventes[ClientKey] > 14000, Ventes[Montant], 0)",
        "Ventes[Montant] * 2 + Ventes[ClientKey]",
        "Ventes[ClientKey] - 5",
    ];
    let before = held_hits();
    for w in wheres {
        let mut asked: Vec<String> = bodies
            .iter()
            .flat_map(|b| ["SUMX", "AVERAGEX", "MAXX"].map(|f| format!("{f}(FILTER(Ventes, {w}), {b})")))
            .collect();
        asked.push(format!("CALCULATE(SUM(Ventes[Montant]), FILTER(Ventes, {w}))"));
        asked.push(format!(
            "CALCULATE(COUNTROWS(FILTER(Ventes, {w})), Ventes[Quantite] = 2)"
        ));
        for x in asked {
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(Produit[Categorie], \"v\", {x}) ORDER BY Produit[Categorie]"
            );
            let reference = evaluate(&mut s, &q, false);
            assert!(reference.is_ok(), "{q}: {reference:?}");
            for off in [false, true] {
                set_vectors_off(off);
                let got = cleared(&mut s, &q);
                set_vectors_off(false);
                if got != reference {
                    wrong.push(format!("vectors off: {off}\n  {q}\n  {reference:?}\n  {got:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(held_hits() > before, "no column was read so");
}

/// Amounts beside whole numbers add up exactly: the same digits whatever the order of the rows, the
/// path, and the threads.
#[test]
fn amounts_beside_numbers_and_doubles_are_the_same_bits_on_any_number_of_threads() {
    let mut s = model(&big_spec(), 5);
    let mut wrong = Vec::new();
    for body in [
        "IF(Ventes[Poids] > 300, Ventes[Montant], 0)",
        "IF(Ventes[Poids] > 300, Ventes[Montant], Ventes[Quantite])",
        "Ventes[Poids] / 3 * Ventes[Quantite]",
        "DIVIDE(Ventes[Montant], Ventes[Quantite], 0)",
        // (a Currency over 0 that no row reaches)
        "IF(Ventes[Quantite] = 0 || Ventes[Montant] / Ventes[Quantite] > 50, Ventes[Montant], 0)",
    ] {
        for f in ["SUMX", "AVERAGEX"] {
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(Produit[Categorie], \"v\", {f}(Ventes, {body})) ORDER BY Produit[Categorie]"
            );
            let reference = evaluate(&mut s, &q, false).unwrap();
            let before = vector_hits();
            for n in [1, 2, 7] {
                bicraft_scan::set_threads(Some(n));
                let got = cleared(&mut s, &q).unwrap();
                if got != reference {
                    wrong.push(format!("{n} threads: {q}"));
                }
            }
            bicraft_scan::set_threads(None);
            if vector_hits() != before + 3 {
                wrong.push(format!("not on vectors: {q}"));
            }
            // (the blocks that take over where vectors do not, over amounts and whole numbers)
            if body.contains("Montant], ") {
                set_vectors_off(true);
                let before = blocks_hits().1;
                let got = cleared(&mut s, &q).unwrap();
                set_vectors_off(false);
                if got != reference || blocks_hits().1 == before {
                    wrong.push(format!("by blocks: {q}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A cell that holds whole numbers alone, where others hold amounts, is an amount as the `IF` is (Desktop 2.161.851.0): it keeps
/// its digits past the 2^53 units a double holds, and past the largest amount it is told as it is, by every way (G820).
#[test]
fn whole_numbers_alone_in_a_cell_keep_their_digits_beside_amounts() {
    let mut s = model(&big_spec(), 5);
    let mut wrong = Vec::new();
    // (values that are themselves past an amount are still added up as whole numbers, G656)
    for times in ["100003", "1000000007", "3000000000007"] {
        for f in ["SUMX", "AVERAGEX"] {
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(Ventes[Quantite], \"v\", {f}(Ventes, IF(Ventes[Quantite] > 4, \
                 Ventes[Montant], Ventes[ClientKey] * {times}))) ORDER BY Ventes[Quantite]"
            );
            let reference = evaluate(&mut s, &q, false);
            let got = cleared(&mut s, &q);
            if reference.is_err() || got != reference {
                wrong.push(format!("{q}\n  {reference:?}\n  {got:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What an array may not hold is the evaluator's: whole numbers past a double, amounts past 64 bits, a
/// Currency over 0 in a row that counts, and none in a branch that is not taken.
#[test]
fn values_an_array_may_not_hold_are_left_to_the_evaluator() {
    let mut s = model(&big_spec(), 5);
    let mut wrong = Vec::new();
    for body in [
        "Ventes[Quantite] * 3000000000000001 + 1",
        "Ventes[Quantite] * 800000000000001",
        "Ventes[Quantite] * 1000000000001",
        // (what each thread adds passes 64 bits)
        "IF(Ventes[Quantite] > -99, (Ventes[ClientKey] + 70000) * 88000000001, 1)",
        "IF(Ventes[Quantite] >= 0 && Ventes[Montant] / Ventes[Quantite] > 50, 1, 0)",
        "Ventes[Quantite] * 1000000000001.0",
        "IF(Ventes[Quantite] > 3, Ventes[Quantite] * 70000000000001, 1)",
        "Ventes[Montant] * 90000000000",
        // (amounts that pass 64 bits on the way to a sum that does not)
        "IF(Ventes[Quantite] > 4, Ventes[Montant] * 9000000, Ventes[Montant] * -9000000)",
        "Ventes[Montant] * 90000000000.5",
        "Ventes[Montant] / (Ventes[Quantite] - Ventes[Quantite])",
        "IF(Ventes[Quantite] = 0, 0, Ventes[Montant] / Ventes[Quantite])",
        "IF(Ventes[Quantite] > 0, Ventes[Montant] / Ventes[Quantite])",
        "Ventes[Poids] / (Ventes[Quantite] - Ventes[Quantite])",
    ] {
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"v\", SUMX(Ventes, {body})) ORDER BY Magasin[Region]"
        );
        let reference = evaluate(&mut s, &q, false);
        let got = cleared(&mut s, &q);
        if reference != got {
            wrong.push(format!("{q}\n  {reference:?}\n  {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Products of whole numbers past what a double holds stay on vectors, with every digit, blanks and sums past 64 bits included.
#[test]
fn whole_products_past_a_double_are_computed_as_whole_numbers() {
    let mut s = model(&big_spec(), 5);
    let mut wrong = Vec::new();
    for body in [
        "Ventes[ClientKey] * 9000000000001 - Ventes[Quantite] * 8000000000001",
        "Ventes[Quantite] - Ventes[ClientKey] * 9000000000001",
        "Ventes[ClientKey] * Ventes[ClientKey] * 7000001 * Ventes[Quantite]",
        "IF(Ventes[Quantite] > 3, Ventes[ClientKey] * 9000000000001)",
    ] {
        for f in ["SUMX", "AVERAGEX", "COUNTX"] {
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"v\", {f}(Ventes, {body})) ORDER BY Magasin[Region]"
            );
            let reference = evaluate(&mut s, &q, false);
            let before = vector_hits();
            let got = cleared(&mut s, &q);
            // (a sum of terms of one column each may be added up column by column)
            let apart = f == "SUMX" && body.contains(" - ");
            if reference.is_err() || got != reference || !apart && vector_hits() == before {
                let hits = vector_hits() - before;
                wrong.push(format!("{q}\n  {hits} on vectors\n  {reference:?}\n  {got:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The square of a whole number of 19 digits is a double: what a part of the expression gives for each value
/// of a column is no whole number an array adds up when a double does not hold it.
#[test]
fn squares_past_64_bits_add_up_as_the_evaluators() {
    // (few rows for the values, in every store: on vectors, if they were whole)
    let sp = Spec {
        rows: 2_000,
        ..big_spec()
    };
    let mut s = model(&sp, 5);
    let q = "DEFINE TABLE T = SELECTCOLUMNS(Ventes, \"k\", Ventes[MagasinKey], \"q\", Ventes[Quantite] + 4611686018427387904) \
             EVALUATE SUMMARIZECOLUMNS(T[k], \"v\", SUMX(T, T[q] * T[q]), \"a\", AVERAGEX(T, T[q] * T[q])) ORDER BY T[k]";
    let reference = evaluate(&mut s, q, false);
    assert!(reference.is_ok(), "{reference:?}");
    let got = cleared(&mut s, q);
    assert_eq!(reference, got);
}

/// Iterators whose last digits depended on the way they were computed: a constant added for each row or counted by
/// them, the least of a blank and an amount beside an amount, products that take each other away.
#[test]
fn the_last_digits_do_not_depend_on_the_way() {
    let mut s = model(&big_spec(), 5);
    let mut wrong = Vec::new();
    for it in [
        "SUMX(FILTER(Ventes, Ventes[Quantite] > 2), 0.17)",
        "SUMX(FILTER(Ventes, Ventes[Montant] > 100), 0.17)",
        "AVERAGEX(Ventes, VAR a = Ventes[Montant] RETURN MIN(BLANK(), RELATED(Produit[Prix])) + a)",
        "SUMX(Ventes, (MIN(RELATED(Produit[Prix]), BLANK()) + -(Ventes[Montant])))",
        "SUMX(Ventes, 0.37 * (Ventes[Quantite] - 5))",
        "SUMX(Ventes, Ventes[Poids] * 0.1) - SUMX(Ventes, Ventes[Poids] / 10)",
    ] {
        for q in [
            format!("EVALUATE ROW(\"v\", {it})"),
            format!("EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"v\", {it}) ORDER BY Magasin[Region]"),
            format!("EVALUATE SUMMARIZECOLUMNS(Ventes[Quantite], \"v\", {it}) ORDER BY Ventes[Quantite]"),
            format!("EVALUATE ADDCOLUMNS(VALUES(Magasin[Region]), \"v\", CALCULATE({it}))"),
        ] {
            let reference = evaluate(&mut s, &q, false).unwrap();
            for vectors in [false, true] {
                set_vectors_off(!vectors);
                let got = cleared(&mut s, &q).unwrap();
                set_vectors_off(false);
                if got != reference {
                    wrong.push(format!("vectors {vectors}: {q}\n  {reference}\n  {got}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
