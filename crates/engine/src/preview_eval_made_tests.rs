//! Columns made of an expression of one column, then grouped, filtered, counted or ordered
//! (`preview_eval_ofone.rs`, `preview_eval_made.rs`, `preview_eval_currentgroup.rs`), against the evaluator
//! without the storage engine and against the same with the path turned off: random expressions over texts of
//! several scripts, moments and numbers, blanks and errors among them, in the ways a query says the same thing.
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use serde_json::{Value, json};

use bicraft_vertipaq::CellValue;
use bicraft_vertipaq::system::TextStorage;

use super::currentgroup::groupby_hits;
use super::made::{made_hits, set_made_off};
use super::rowlist_tests::session_in;
use super::same_tests::var;
use super::storage_fuzz::{Rng, Spec, col, model, packed, spec};
use super::storage_tests::{evaluate, same};

const TEXTS: [&str; 3] = [
    "Ventes[Nom]",
    "RELATED(Produit[Categorie])",
    "RELATED(Magasin[Region])",
];

/// A text made of the column `c`, blank or in error in some rows.
fn text(r: &mut Rng, c: &str, depth: u32) -> String {
    let n = r.below(5);
    let t = match depth > 1 || r.chance(50) {
        true => c.to_string(),
        false => text(r, c, depth + 1),
    };
    let piece = *r.pick(&["a", "b", "1", "é", "Z", "-", "ss", "?", "0*", "~"]);
    // (now and then what fails in some rows)
    let (from, less, other) = match r.chance(12) {
        true => (n, n, ""),
        false => (n + 1, n.min(1), ", 1, 0"),
    };
    match r.below(16) {
        0 => format!("LEFT({t}, {n})"),
        1 => format!("RIGHT({t}, {n})"),
        2 => format!("LEFT({t})"),
        3 => format!("MID({t}, {from}, 2)"),
        4 => format!("MID({t}, SEARCH(\"{piece}\", {t}{other}) + 1, 100)"),
        5 => format!("MID({t}, SEARCH(\"{piece}\", {t}, 1, 1), {n})"),
        6 => format!(
            "VAR __from = SEARCH(\"{piece}\", {t}, 1, {n}) + 1 RETURN MID({t}, __from, FIND(\"1\", {t}, __from, LEN({t}) + 1) - __from)"
        ),
        7 | 8 => format!("UPPER({t})"),
        9 => format!("LOWER({t})"),
        10 => format!("TRIM({t} & \" \")"),
        11 => format!("SUBSTITUTE({t}, \"{piece}\", \"{}\")", r.pick(&["", "x", "Éé"])),
        12 => format!("LEFT({t}, 1) & \"-\" & RIGHT({t}, 1)"),
        13 => format!(
            "IF(LEN({t}) > {n}, LEFT({t}, 1), {})",
            r.pick(&["BLANK()", "\"\"", "\"A\"", "{t}"]).replace("{t}", &t)
        ),
        14 => format!("CONCATENATE({t}, LEN({t}))"),
        _ => format!("LEFT({t}, LEN({t}) - {less})"),
    }
}

/// A number, a truth or a date made of one column.
fn number(r: &mut Rng) -> String {
    let c = *r.pick(&TEXTS);
    let n = r.below(9);
    let moment = *r.pick(&["Ventes[Livraison]", "Ventes[Date]", "RELATED(Calendrier[Date])"]);
    match r.below(17) {
        12 => format!(
            "FORMAT({moment}, \"{}\")",
            r.pick(&["yyyy-MM", "mmm yy", "HH:nn", "Long Date", "0"])
        ),
        13 => format!("{}({moment}, {})", r.pick(&["WEEKDAY", "WEEKNUM"]), 1 + n % 2),
        14 => format!(
            "SWITCH(TRUE(), HOUR({moment}) < {n}, \"early\", HOUR({moment}) > 15, \"Late\", {})",
            r.pick(&["BLANK()", "\"late\"", "0"])
        ),
        15 => format!("DIVIDE(Ventes[Montant], LEN({c}) - {n})").replace(c, "Ventes[Montant]"),
        16 => (*r.pick(&[
            "INT(Ventes[Poids] / 10)",
            "ROUND(Ventes[Poids], 0)",
            "SWITCH(Ventes[Quantite], 1, \"un\", 2, \"deux\", BLANK(), \"rien\", \"n\")",
            "DIVIDE(Ventes[Quantite], Ventes[Quantite] - 2, -1)",
            "ABS(Ventes[Montant])",
        ]))
        .into(),
        0..=2 => format!(
            "{}({moment})",
            r.pick(&["HOUR", "MINUTE", "DAY", "MONTH", "YEAR", "QUARTER"])
        ),
        3 => format!("LEN({c})"),
        4 => format!(
            "SEARCH(\"{}\", {c}, 1, {})",
            r.pick(&["a", "1", "é"]),
            r.pick(&["0", "BLANK()", "-1"])
        ),
        5 => format!("VALUE(\"0\" & LEN({c}))"),
        6 => format!("EDATE({moment}, {n})"),
        7 => format!("INT(Ventes[Quantite]) + {n}"),
        8 => format!("ROUNDDOWN(Ventes[Poids], {})", r.pick(&["0", "-1", "-2"])),
        9 => format!(
            "IF(LEFT({c}, 1) = \"{}\", 1, {})",
            r.pick(&["a", "E", "é", "z"]),
            r.pick(&["0", "BLANK()", "2.5"])
        ),
        10 => format!("IF(LEN({c}) > {n}, LEN({c}), LEFT({c}, 1))"),
        _ => format!("YEAR({moment}) * 100 + MONTH({moment})"),
    }
}

/// Something made of two columns.
fn of_two(r: &mut Rng) -> String {
    let (a, b) = (
        *r.pick(&TEXTS),
        *r.pick(&[
            "Ventes[Quantite]",
            "Ventes[Livraison]",
            "Ventes[Nom]",
            "Ventes[Montant]",
        ]),
    );
    let n = r.below(4);
    match r.below(6) {
        0 => format!("LEFT({a}, 1) & \"/\" & {b}"),
        1 => format!("MID({a}, HOUR(Ventes[Livraison]) + {n}, 2)").replace("+ 0", "+ 1"),
        2 => format!("IF(LEN({a}) > {n}, UPPER({a}), {b})"),
        3 => format!("LEN({a}) * Ventes[Quantite]"),
        4 => format!("DIVIDE(Ventes[Montant], Ventes[Quantite] - {n})"),
        _ => format!("SEARCH(RIGHT({b}, 1), {a}, 1, {n})"),
    }
}

fn made(r: &mut Rng) -> String {
    if r.chance(15) {
        return of_two(r);
    }
    match r.chance(60) {
        true => {
            let c = *r.pick(&TEXTS);
            text(r, c, 0)
        }
        false => number(r),
    }
}

/// A condition on what is made of a column.
fn condition(r: &mut Rng) -> String {
    let c = *r.pick(&TEXTS);
    match r.below(7) {
        0 | 1 => format!(
            "{} = \"{}\"",
            text(r, c, 0),
            r.pick(&["a", "A", "É", "", "1", "z-"])
        ),
        2 => format!("NOT(ISBLANK({}))", made(r)),
        3 => format!("{} > \"{}\"", text(r, c, 0), r.pick(&["a", "e", "1"])),
        4 => format!("LEN({c}) > 2 && LEFT({c}, 1) <> \"a\""),
        5 => format!(
            "HOUR(Ventes[Livraison]) {} {}",
            r.pick(&["=", ">", "<="]),
            r.below(24)
        ),
        _ => format!("SEARCH(\"1\", {c}, 1, 0) > 0 || LEN({c}) = 1"),
    }
}

fn rows(r: &mut Rng) -> String {
    match r.below(7) {
        0..=2 => "Ventes".into(),
        3 => "FILTER(Ventes, NOT(ISBLANK(Ventes[Nom])))".into(),
        4 => format!("FILTER(Ventes, {})", condition(r)),
        5 => "CALCULATETABLE(Ventes, Produit[Categorie] <> \"C01\")".into(),
        _ => "ALL(Ventes)".into(),
    }
}

/// What is said of a group, over the columns `n` and `v`.
fn of_group(r: &mut Rng) -> String {
    let f = *r.pick(&["SUMX", "SUMX", "AVERAGEX", "COUNTX", "MINX", "MAXX", "COUNTAX"]);
    let body = *r.pick(&["[n]", "[v]", "[v]", "[v]", "1", "[n] * [v]", "[t]"]);
    match r.below(8) {
        0 => "DIVIDE(SUMX(CURRENTGROUP(), [v]), COUNTX(CURRENTGROUP(), [n]))".into(),
        1 => "VAR k = 2 RETURN SUMX(CURRENTGROUP(), [v] * k)".into(),
        2 => "MAXX(CURRENTGROUP(), [v]) - MINX(CURRENTGROUP(), [v])".into(),
        _ => format!("{f}(CURRENTGROUP(), {body})"),
    }
}

fn query(r: &mut Rng) -> String {
    let v = *r.pick(&[
        "Ventes[Montant]",
        "Ventes[Poids]",
        "Ventes[Quantite]",
        "Ventes[ClientKey]",
        "Ventes[Livraison]",
    ]);
    let (g, h) = (made(r), made(r));
    let two = r.chance(30);
    let by = if two { "[g], [h]" } else { "[g]" };
    let order = if two { "[g], [h]" } else { "[g]" };
    let columns = format!("\"g\", {g}, \"h\", {h}, \"n\", 1, \"v\", {v}, \"t\", Ventes[Nom]");
    let grouped = format!("GROUPBY(p, {by}, \"a\", {}, \"b\", {})", of_group(r), of_group(r));
    let first = |r: &mut Rng, of: &str| {
        let way = |r: &mut Rng| *r.pick(&["ASC", "DESC"]);
        let (x, y) = (way(r), way(r));
        format!("TOPN({}, {of}, [a], {x}, [g], {y})", 1 + r.below(30))
    };
    match r.below(12) {
        0..=2 => {
            let of = format!("SELECTCOLUMNS({}, {columns})", rows(r));
            let last = if r.chance(50) { first(r, &grouped) } else { grouped };
            format!("EVALUATE VAR p = {of} RETURN {last}")
        }
        3 => format!(
            "EVALUATE VAR p = ADDCOLUMNS({}, {columns}) RETURN {grouped}",
            rows(r)
        ),
        // the groups of the column first, then those of what is made of it
        4 | 5 => {
            let (c, of) = match r.chance(70) {
                true => ("Ventes[Nom]", text(r, "Ventes[Nom]", 0)),
                false => ("Produit[Categorie]", text(r, "Produit[Categorie]", 0)),
            };
            let grouped = grouped.replace("[g], [h]", "[g]").replace("[t]", "[n]");
            let last = if r.chance(50) { first(r, &grouped) } else { grouped };
            format!(
                "EVALUATE VAR p = ADDCOLUMNS(SUMMARIZECOLUMNS({c}, \"n\", COUNTROWS(Ventes), \"v\", SUM({v})), \"g\", {of}) RETURN {last}"
            )
        }
        6 => format!(
            "EVALUATE SUMMARIZE(ADDCOLUMNS({}, \"g\", {g}, \"h\", {h}), {order})",
            rows(r)
        ),
        7 => format!(
            "EVALUATE DISTINCT(SELECTCOLUMNS({}, \"g\", {g}, \"h\", {h}))",
            rows(r)
        ),
        8 => format!(
            "EVALUATE ROW(\"d\", COUNTROWS(DISTINCT(SELECTCOLUMNS({}, \"g\", {g}))), \"k\", COUNTROWS(FILTER(Ventes, {})))",
            rows(r),
            condition(r)
        ),
        9 => format!(
            "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"a\", CALCULATE(SUM({v}), FILTER(Ventes, {})), \"b\", SUMX(Ventes, IF({}, {v}, 0)))",
            condition(r).replace("RELATED(Produit[Categorie])", "Ventes[Nom]"),
            condition(r)
        ),
        10 => format!(
            "EVALUATE FILTER(ADDCOLUMNS({}, \"g\", {g}), {})",
            rows(r),
            r.pick(&[
                "LEN([g]) > 1",
                "LEFT([g], 1) = \"a\"",
                "[g] = \"A\"",
                "ISBLANK([g])"
            ])
        ),
        _ => {
            let of = format!("SELECTCOLUMNS({}, \"g\", {g}, \"a\", {h})", rows(r));
            format!("EVALUATE {}", first(r, &of))
        }
    }
}

type Answer = Result<Value, String>;

/// The answers of the evaluator without the storage engine, with the path turned off and with it, on several
/// threads and on one.
fn differs(s: &mut crate::Session, q: &str, counts: &mut [u64; 3]) -> Option<String> {
    let reference = evaluate(s, q, false);
    if let Some(why) = super::batch::plan_differs(s, q, &reference, 1e3) {
        return Some(why);
    }
    set_made_off(true);
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let without = evaluate(s, q, true);
    set_made_off(false);
    counts[0] += u64::from(reference.is_ok());
    let cut = |x: &Answer| format!("{x:?}").chars().take(900).collect::<String>();
    for threads in [None, Some(1)] {
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let before = (made_hits(), groupby_hits());
        bicraft_scan::set_threads(threads);
        let got = evaluate(s, q, true);
        bicraft_scan::set_threads(None);
        counts[1] += u64::from(made_hits() > before.0);
        counts[2] += u64::from(groupby_hits() > before.1);
        let agree = |want: &Answer| match (want, &got) {
            (Ok(a), Ok(b)) => same(a, b),
            (Err(a), Err(b)) => a == b,
            _ => false,
        };
        // (which of two errors is said depends on the order of the work, with the path or without it)
        let failed = reference.is_err() && got.is_err();
        if !(failed || agree(&reference)) || !agree(&without) {
            return Some(format!(
                "{q}\n  reference {}\n  without   {}\n  got       {}",
                cut(&reference),
                cut(&without),
                cut(&got)
            ));
        }
    }
    None
}

#[test]
fn columns_made_of_one_match_the_general_evaluator() {
    let _evaluator = crate::preview::by_evaluator();
    let cases = var("BICRAFT_FUZZ_CASES", 24);
    let seed = var("BICRAFT_FUZZ_SEED", 1);
    let mut counts = [0; 3];
    let mut wrong = Vec::new();
    for case in 0..cases {
        let mut r = Rng(seed.wrapping_mul(1_000_003).wrapping_add(case));
        let mut sp = spec(&mut r);
        sp.rows = sp.rows.clamp(60, 900);
        let culture = *r.pick(&["en-US", "en-US", "fr-FR", "tr-TR"]);
        let mut s = session_in(&sp, case, &mut r, culture);
        for _ in 0..12 {
            let q = query(&mut r);
            wrong.extend(differs(&mut s, &q, &mut counts).map(|w| format!("case {case}, {culture}: {w}")));
        }
    }
    eprintln!("answered, made, grouped by column: {counts:?} of {}", cases * 12);
    assert!(wrong.is_empty(), "{} wrong\n{}", wrong.len(), wrong.join("\n"));
    assert!(counts[1] > cases * 6 && counts[2] > cases, "{counts:?}");
}

/// A text of its own on every row: no row is made as a value to be grouped, and the first groups are found
/// without making the others.
#[test]
fn texts_that_all_differ_are_grouped_without_a_row_for_each() {
    let _evaluator = crate::preview::by_evaluator();
    let mut r = Rng(3);
    let sp = Spec {
        rows: 6_000,
        ..spec(&mut r)
    };
    let mut s = model(&sp, 3);
    s.execute(
        "column.add",
        &json!({"table": "Ventes", "name": "Nom", "data_type": "string"}),
    )
    .unwrap();
    let names = (0..sp.rows).map(|i| CellValue::Text(format!("n° {:05}/{i}é", i * 7 % 6_007)));
    let cols = vec![("Nom".to_string(), packed(col(names.collect()), 2_048))];
    super::super::inject_table(&s, "Ventes", sp.rows as usize, cols);
    for piece in [
        "UPPER(Ventes[Nom])",
        "MID(Ventes[Nom], 4, SEARCH(\"/\", Ventes[Nom]) - 6)",
    ] {
        let q = format!(
            "EVALUATE TOPN(5, GROUPBY(SELECTCOLUMNS(Ventes, \"g\", {piece}, \"n\", 1), [g], \"a\", \
             SUMX(CURRENTGROUP(), [n])), [a], DESC, [g], ASC) ORDER BY [a] DESC, [g] ASC"
        );
        let mut counts = [0; 3];
        assert_eq!(differs(&mut s, &q, &mut counts), None);
        assert_eq!(counts, [1, 2, 2], "{q}");
    }
}

/// A calculated column of one column: the values, and the error with its row, of the evaluation row by row.
#[test]
fn a_calculated_column_is_the_one_made_row_by_row() {
    let _evaluator = crate::preview::by_evaluator();
    let mut s = crate::Session::new();
    s.execute("model.new", &json!({"name": "M", "culture": "en-US"}))
        .unwrap();
    let source = json!({"source_type": "m", "expression": "#table({}, {})"});
    s.execute("table.add", &json!({"name": "T", "partition": source}))
        .unwrap();
    for (c, ty) in [("Nom", "string"), ("At", "dateTime")] {
        s.execute("column.add", &json!({"table": "T", "name": c, "data_type": ty}))
            .unwrap();
    }
    let words = ["ab-1", "AB-2", "é-3", "", "b-1", "Ab-1x"];
    let nom = |i: usize| match i % 7 {
        6 => CellValue::Null,
        n => CellValue::Text(format!("{}{}", words[n], i % 11 / 6)),
    };
    let at = |i: usize| match i % 9 {
        8 => CellValue::Null,
        _ => CellValue::DateTime(44_000.0 + (i * 37 % 1_000) as f64 / 13.0),
    };
    let rows = 700;
    let columns = [
        ("Nom".to_string(), (0..rows).map(nom).collect::<Vec<_>>()),
        ("At".to_string(), (0..rows).map(at).collect::<Vec<_>>()),
    ];
    let mut made = 0;
    for expression in [
        "LEFT(T[Nom], 2)",
        "UPPER([Nom])",
        "HOUR(T[At])",
        "EDATE(T[At], 1)",
        "LEFT(T[Nom], 1) & HOUR(T[At])",
        "IF(LEN(T[Nom]) > 4, 1.5)",
        "MID(T[Nom], SEARCH(\"-\", T[Nom]) + 1, 9)",
        "FORMAT(T[At], \"yyyy-MM\")",
    ] {
        let mut column = |off: bool| {
            let model = s.model.clone().unwrap();
            let mut e = super::structural::StructEval::new(None, model, 1_000_000);
            e.provide("T", rows, &columns, false).unwrap();
            set_made_off(off);
            let before = made_hits();
            // (texts the store holds as one are written as the first of them when the column is stored)
            let keys = TextStorage::for_culture("en-US", false);
            let out = e.column("T", expression);
            let out = out.map(|c| c.canonicalize(&keys).unwrap().to_vec());
            set_made_off(false);
            made += made_hits() - before;
            out
        };
        assert_eq!(column(false), column(true), "{expression}");
    }
    assert!(made >= 7, "{made}");
}
