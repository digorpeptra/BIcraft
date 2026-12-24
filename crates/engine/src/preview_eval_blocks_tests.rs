//! Row expressions evaluated by blocks (`preview_eval_blocks.rs`) against the evaluator, row by row
//! and with the path off: random star schemas (`preview_eval_storage_fuzz.rs`), random row
//! expressions, iterators and contexts, whose results must be the same bits.
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use serde_json::{Value, json};

use super::storage::blocks::{blocks_hits, set_blocks_off};
use super::storage_fuzz::{Rng, Spec, big_spec, model, spec};
use super::storage_tests::evaluate;

/// A row expression over `Ventes`: numbers of every type, blanks, related values, branches, and
/// errors some rows meet (a Currency divided by zero).
fn number(r: &mut Rng, depth: u32) -> String {
    if depth == 0 || r.chance(20) {
        return match r.below(12) {
            0 | 1 => "Ventes[Quantite]".into(),
            2 | 3 => "Ventes[Montant]".into(),
            4 | 5 => "Ventes[Poids]".into(),
            6 => "RELATED(Produit[Prix])".into(),
            7 => "MONTH(Ventes[Date])".into(),
            8 => "LEN(RELATED(Produit[Categorie]))".into(),
            9 => "BLANK()".into(),
            10 => format!("{}.{}", r.below(4), r.below(100)),
            _ => format!("{}", r.below(5)),
        };
    }
    let d = depth - 1;
    match r.below(14) {
        0..=4 => format!(
            "({} {} {})",
            number(r, d),
            r.pick(&["+", "-", "*", "*", "/"]),
            number(r, d)
        ),
        5 | 6 => format!("DIVIDE({}, {})", number(r, d), number(r, d)),
        7 => format!("DIVIDE({}, {}, {})", number(r, d), number(r, d), number(r, d)),
        8 => format!("IF({}, {}, {})", condition(r, d), number(r, d), number(r, d)),
        9 => format!("IF({}, {})", condition(r, d), number(r, d)),
        10 => format!("ROUND({}, {})", number(r, d), r.below(4) as i64 - 1),
        11 => format!(
            "{}({}, {})",
            r.pick(&["MIN", "MAX", "COALESCE"]),
            number(r, d),
            number(r, d)
        ),
        12 => format!("{}({})", r.pick(&["ABS", "INT", "SIGN", "-"]), number(r, d)),
        _ => format!(
            "SWITCH(Ventes[Quantite], {}, {}, {}, {}, {})",
            r.below(4),
            number(r, d),
            r.below(9),
            number(r, d),
            number(r, d)
        ),
    }
}

fn condition(r: &mut Rng, depth: u32) -> String {
    let d = depth.saturating_sub(1);
    match r.below(9) {
        0 => format!("ISBLANK({})", number(r, d)),
        1 => format!("RELATED(Produit[Categorie]) = \"C0{}\"", 1 + r.below(4)),
        2 if depth > 0 => format!("NOT({})", condition(r, d)),
        3 if depth > 0 => format!("{} && {}", condition(r, d), condition(r, d)),
        4 if depth > 0 => format!("({} || {})", condition(r, d), condition(r, d)),
        5 if depth > 0 => format!("AND({}, {})", condition(r, d), condition(r, d)),
        _ => format!(
            "{} {} {}",
            number(r, d),
            r.pick(&["=", "==", "<>", "<", "<=", ">", ">="]),
            number(r, d)
        ),
    }
}

/// An iterator over `Ventes` the evaluator adds row after row (a `VAR` in its body), or by
/// combinations of values.
fn iterator(r: &mut Rng) -> String {
    let source = if r.chance(30) {
        format!("FILTER(Ventes, {})", condition(r, 1))
    } else {
        "Ventes".into()
    };
    let body = match r.below(7) {
        0 => number(r, 2),
        1 => format!(
            "VAR a = {} VAR b = a - {} RETURN IF(a > b, a, b)",
            number(r, 1),
            number(r, 1)
        ),
        // read in the filter context, once for the whole iteration
        2 => format!("VAR a = {} RETURN a * MAX(Ventes[Quantite])", number(r, 1)),
        // evaluated though the result does not read it: its error is the iterator's
        4 => format!(
            "VAR a = {} VAR b = Ventes[Montant] / Ventes[Quantite] RETURN a",
            number(r, 1)
        ),
        // the name of an outer variable
        3 => format!("VAR q = {} RETURN q + 1", number(r, 2)),
        _ => format!("VAR a = {} RETURN {} + a", number(r, 2), number(r, 1)),
    };
    let f = *r.pick(&["SUMX", "SUMX", "SUMX", "AVERAGEX", "COUNTX", "MINX", "MAXX"]);
    let it = format!("{f}({source}, {body})");
    match r.below(5) {
        0 => format!("CALCULATE({it}, Ventes[Quantite] > {})", r.below(5)),
        1 => format!(
            "CALCULATE({it}, Calendrier[Mois] IN {{1, 2, {}}})",
            3 + r.below(9)
        ),
        2 => format!("VAR q = {} RETURN {it} + 0 * q", r.below(5)),
        _ => it,
    }
}

fn query(r: &mut Rng) -> String {
    let g = *r.pick(&[
        "Produit[Categorie]",
        "Magasin[Region]",
        "Calendrier[Mois]",
        "Ventes[Quantite]",
    ]);
    let m = iterator(r);
    match r.below(4) {
        0 => format!("EVALUATE ROW(\"v\", {m})"),
        1 => format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"v\", CALCULATE({m})) ORDER BY {g}"),
        _ => format!("EVALUATE SUMMARIZECOLUMNS({g}, \"v\", {m}) ORDER BY {g}"),
    }
}

fn setting(name: &str, default: u64) -> u64 {
    bicraft_env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// The answer with nothing kept from before.
fn cleared(s: &mut crate::Session, q: &str) -> Result<Value, String> {
    s.execute("dax.clear_cache", &json!({})).unwrap();
    evaluate(s, q, true)
}

#[test]
fn row_expressions_by_blocks_give_the_bits_of_the_evaluation_row_by_row() {
    let cases = setting("BICRAFT_FUZZ_CASES", 300);
    let start = setting("BICRAFT_FUZZ_SEED", 0xB10C_0001);
    let (mut answered, mut fast) = (0u64, 0u64);
    let mut failures = Vec::new();
    for m in 0..cases.div_ceil(25) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let sp = Spec {
            rows: 500 + r.below(1500),
            ..spec(&mut r)
        };
        let mut s = model(&sp, seed);
        for _ in 0..25 {
            let q = query(&mut r);
            let reference = evaluate(&mut s, &q, false);
            set_blocks_off(true);
            let off = cleared(&mut s, &q);
            set_blocks_off(false);
            let before = blocks_hits();
            let got = cleared(&mut s, &q);
            fast += u64::from(blocks_hits().1 > before.1);
            let warm = evaluate(&mut s, &q, true);
            answered += u64::from(reference.is_ok());
            // the storage engine weighs the combinations of values of a body without `VAR`: other
            // last digits than the reference's, the same with and without the blocks
            let by_row = q.contains("VAR a") || q.contains("RETURN q + 1");
            let exact = !by_row || reference == got;
            if off != got || !exact || got != warm {
                failures.push(format!(
                    "seed {seed} {sp:?}\n  {q}\n  reference {reference:?}\n  off       {off:?}\n  got       {got:?}\n  warm      {warm:?}"
                ));
            }
        }
        if failures.len() >= 4 {
            break;
        }
    }
    println!("{answered} answered, {fast} by blocks");
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
    // the path must run, else this compares the evaluator with itself
    assert!(
        answered * 10 >= cases * 5 && fast * 4 >= cases,
        "{answered} answered, {fast} by blocks"
    );
}

#[test]
fn sums_of_doubles_by_blocks_are_the_same_bits_on_any_number_of_threads() {
    let mut s = model(&big_spec(), 5);
    let q = "EVALUATE SUMMARIZECOLUMNS(Produit[Categorie], \"v\", \
             SUMX(Ventes, VAR p = Ventes[Poids] / 3 RETURN DIVIDE(p, RELATED(Produit[Prix])))) \
             ORDER BY Produit[Categorie]";
    let before = blocks_hits().1;
    let mut answers = Vec::new();
    for n in [1, 2, 7] {
        bicraft_scan::set_threads(Some(n));
        answers.push(cleared(&mut s, q).unwrap());
    }
    bicraft_scan::set_threads(None);
    assert_eq!(blocks_hits().1, before + 3);
    assert!(answers.iter().all(|a| *a == answers[0]));
}

/// A block holds numbers as doubles (G286): a value, and a sum, that a double may not hold are the
/// evaluator's, to the last digit.
#[test]
fn whole_numbers_a_double_may_not_hold_keep_their_digits() {
    let mut s = model(&big_spec(), 5);
    let mut wrong = Vec::new();
    for body in [
        // each value
        "VAR a = Ventes[Quantite] RETURN a * 3000000000000001 + 1",
        // only their sum
        "VAR a = Ventes[Quantite] RETURN a * 800000000000001",
    ] {
        for f in ["SUMX", "MAXX"] {
            let q = format!("EVALUATE ROW(\"v\", {f}(Ventes, {body}))");
            set_blocks_off(true);
            let off = cleared(&mut s, &q);
            set_blocks_off(false);
            let got = cleared(&mut s, &q);
            if off.is_err() || got != off {
                wrong.push(format!("{q}\n  off {off:?}\n  got {got:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
