//! Lists of the rows of a table, sorted or filtered (`preview_eval_rowlist.rs`), against the evaluator
//! without the storage engine and against the same with the path turned off: random star schemas, order
//! keys, conditions, wrappers and contexts. `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or
//! others.

use serde_json::{Value, json};

use bicraft_vertipaq::CellValue;

use super::storage::rowlist::page::page_hits;
use super::storage::rowlist::{rowlist_hits, set_rowlist_off};
use super::storage_fuzz::{DAY0, Rng, Spec, col, model, model_in, packed, spec};
use super::storage_tests::{evaluate, same};

/// The columns of the fact, whose rows are often equal to others when `kinds` is small.
const COLUMNS: [(&str, &str); 10] = [
    ("Date", "dateTime"),
    ("Livraison", "dateTime"),
    ("ProduitKey", "int64"),
    ("MagasinKey", "int64"),
    ("ClientKey", "int64"),
    ("Quantite", "int64"),
    ("Montant", "decimal"),
    ("Poids", "double"),
    ("Nom", "string"),
    ("Vu", "boolean"),
];

/// The fuzz's model, its fact made again with a text and a boolean, repeated rows and blanks.
fn session(sp: &Spec, seed: u64, r: &mut Rng) -> crate::Session {
    session_with(sp, seed, r, false, "en-US")
}

pub(super) fn session_in(sp: &Spec, seed: u64, r: &mut Rng, culture: &str) -> crate::Session {
    session_with(sp, seed, r, false, culture)
}

/// [`session`]; `once`: every row has a client of its own.
fn session_of(sp: &Spec, seed: u64, r: &mut Rng, once: bool) -> crate::Session {
    session_with(sp, seed, r, once, "en-US")
}

fn session_with(sp: &Spec, seed: u64, r: &mut Rng, once: bool, culture: &str) -> crate::Session {
    let mut s = model_in(sp, seed, culture);
    for (name, ty) in &COLUMNS[8..] {
        let p = json!({"table": "Ventes", "name": name, "data_type": ty});
        s.execute("column.add", &p).unwrap();
    }
    let kinds = match r.chance(40) {
        _ if once => sp.rows,
        true => 1 + r.below(sp.rows / 2),
        false => sp.rows * 4,
    };
    // (now and then almost every value: a column of comments)
    let blanks = *r.pick(&[0, 6, 12, 90]);
    let mut clients = 0i64;
    let of: Vec<Vec<CellValue>> = (0..kinds)
        .map(|_| {
            // (a column holds one of the texts equal but for the case: the letters go by the number)
            let names = 1 + r.below(sp.rows * 2);
            let word = r.pick(&["ab", "Ab", "é", "e", "z-", "Z", "a b", "ß", ""]);
            let row = [
                CellValue::DateTime(DAY0 + r.below(sp.days + 30) as f64),
                CellValue::DateTime(DAY0 + r.below(sp.days * 24) as f64 / 24.0),
                CellValue::Int(1 + r.below(sp.products + 2) as i64),
                CellValue::Int(1 + r.below(sp.stores) as i64),
                CellValue::Int(r.below(1 << 55) as i64 - (1 << 54)),
                CellValue::Int(r.below(13) as i64 - 3),
                CellValue::Decimal(r.below(2_000_000) as i64 - 1_000_000),
                CellValue::Real(r.below(4_000) as f64 / 7.0 - 250.0),
                CellValue::Text(match names % 2 {
                    0 => format!("{}{names}", word.to_lowercase()),
                    _ => format!("{}{names}", word.to_uppercase()),
                }),
                CellValue::Bool(r.chance(50)),
            ];
            let some = |v| if r.chance(blanks) { CellValue::Null } else { v };
            let mut row: Vec<CellValue> = row.into_iter().map(some).collect();
            if once && let Some(key) = row.get_mut(4) {
                clients += 1 + r.below(1 << 40) as i64;
                *key = CellValue::Int(clients * if clients % 2 == 0 { 1 } else { -1 });
            }
            row
        })
        .collect();
    let mut cols: Vec<Vec<CellValue>> = vec![Vec::new(); COLUMNS.len()];
    for i in 0..sp.rows {
        let row = if once { &of[i as usize] } else { r.pick(&of) };
        for (c, v) in cols.iter_mut().zip(row) {
            c.push(v.clone());
        }
    }
    let plain = r.chance(25);
    let cols = COLUMNS.iter().zip(cols).map(|((n, _), v)| {
        let c = col(v);
        (n.to_string(), if plain { c } else { packed(c, sp.seg) })
    });
    super::super::inject_table(&s, "Ventes", sp.rows as usize, cols.collect());
    s
}

fn own(r: &mut Rng) -> String {
    format!("Ventes[{}]", r.pick(&COLUMNS).0)
}

/// A column of the fact, or one it is related to.
fn column(r: &mut Rng) -> String {
    match r.below(5) {
        0 => (*r.pick(&[
            "RELATED(Produit[Categorie])",
            "RELATED(Produit[Prix])",
            "RELATED(Magasin[Region])",
            "RELATED(Calendrier[Mois])",
        ]))
        .into(),
        _ => own(r),
    }
}

/// A column, or an expression of the row: numbers alone, Currency among them, a text made, one that fails in
/// some rows.
fn made(r: &mut Rng) -> String {
    if r.chance(60) {
        return column(r);
    }
    let n = r.below(9);
    match r.below(10) {
        0 => "Ventes[Poids] - Ventes[Quantite]".into(),
        1 => format!("-Ventes[Poids] * {n} + Ventes[ClientKey]"),
        2 => "Ventes[ClientKey] * Ventes[ClientKey]".into(),
        3 => format!("DIVIDE(Ventes[Poids], Ventes[Quantite] - {n})"),
        4 => format!("Ventes[Montant] * Ventes[Quantite] - {n}"),
        5 => "Ventes[Quantite] * RELATED(Produit[Prix])".into(),
        6 => format!("IF(Ventes[Quantite] > {n}, Ventes[Poids], Ventes[Montant])"),
        7 => "Ventes[Montant] / Ventes[Quantite]".into(),
        8 => "LEFT(Ventes[Nom], 2)".into(),
        _ => format!("Ventes[Quantite] > {n}"),
    }
}

fn condition(r: &mut Rng) -> String {
    let n = r.below(9) as i64 - 3;
    match r.below(15) {
        0 => format!("Ventes[Montant] > {}", r.below(200)),
        1 => format!("Ventes[Quantite] {} {n}", r.pick(&[">", "<", "=", "<>", ">="])),
        2 => format!(
            "Ventes[Quantite] IN {{1, {n}, 4}} && Ventes[Poids] < {}",
            r.below(400)
        ),
        3 => format!(
            "Ventes[Quantite] = {n} || Ventes[MagasinKey] = {}",
            1 + r.below(6)
        ),
        4 => format!("Ventes[Quantite] * Ventes[MagasinKey] > {}", r.below(60)),
        5 => format!("RELATED(Produit[Prix]) > {}", r.below(500)),
        6 => "ISBLANK(Ventes[Nom])".into(),
        7 => format!(
            "CONTAINSSTRING(Ventes[Nom], \"{}\")",
            r.pick(&["a", "1", "É", "z-"])
        ),
        8 => "Ventes[Date] <= MAX(Calendrier[Date]) - 100".into(),
        9 => format!("Ventes[Poids] >= {} && Ventes[Poids] <= {}", -100, r.below(300)),
        10 => "Ventes[Montant] / Ventes[Quantite] > 10".into(),
        // lists of many constants, or of some that are computed
        13 => {
            let c = r.pick(&["Ventes[ProduitKey]", "Ventes[Quantite] + 1", "Ventes[Montant]"]);
            let values: Vec<String> = (0..40 + r.below(9)).map(|_| r.below(90).to_string()).collect();
            format!("{c} IN {{{}}}", values.join(", "))
        }
        11 => {
            let days = [r.below(400), r.below(400), r.below(400)].map(|d| format!("DATE(2021, 1, {d})"));
            format!(
                "Ventes[Date] IN {{{}}} && Ventes[Quantite] > {n}",
                days.join(", ")
            )
        }
        12 => (*r.pick(&[
            "Ventes[Vu] IN {TRUE(), FALSE()}",
            "NOT(Ventes[Vu] IN {FALSE()})",
            "Ventes[Quantite] IN {-1, 2, 3}",
            "Ventes[Quantite] IN {BLANK(), 1 + 1}",
            "Ventes[Quantite] IN {1 / 0, 2}",
            "Ventes[Nom] IN {\"a\" & \"b2\", UPPER(\"z4\")}",
        ]))
        .into(),
        _ => format!("Ventes[Nom] >= \"{}\"", r.pick(&["b", "e5", "Z"])),
    }
}

/// Rows of the fact.
fn rows(r: &mut Rng, depth: u32) -> String {
    match r.below(if depth > 1 { 3 } else { 9 }) {
        0..=2 => "Ventes".into(),
        3 => "ALL(Ventes)".into(),
        4 | 5 => format!("FILTER({}, {})", rows(r, depth + 1), condition(r)),
        6 | 7 => {
            let f = match r.below(5) {
                0 => "Produit[Categorie] = \"C01\"".into(),
                1 => "Calendrier[Mois] <= 6, Magasin[Region] = \"R1\"".into(),
                2 => format!("FILTER(ALL(Ventes[Poids]), Ventes[Poids] > {})", r.below(200)),
                3 => "USERELATIONSHIP(Ventes[Livraison], Calendrier[Date]), Calendrier[Mois] = 3".into(),
                _ => format!("Ventes[Quantite] > {}", r.below(5)),
            };
            format!("CALCULATETABLE({}, {f})", rows(r, depth + 1))
        }
        _ => format!("FILTER(ALL(Ventes), {})", condition(r)),
    }
}

/// Directions and order keys, of the columns `of`.
fn order(r: &mut Rng, of: &[String]) -> String {
    let mut out = String::new();
    for _ in 0..1 + r.below(3) {
        out += &format!(", {}{}", r.pick(of), r.pick(&[", DESC", ", ASC", "", ", 1"]));
    }
    out
}

/// A list of rows: its text without `EVALUATE`.
fn list(r: &mut Rng) -> String {
    let mut of = rows(r, 0);
    let n = *r.pick(&[1u64, 2, 3, 7, 20, 100]);
    let mut keys: Vec<String> = (0..4).map(|_| made(r)).collect();
    match r.below(7) {
        // the groups of some columns, many or few
        5 => {
            let by = [own(r), own(r), "Magasin[Region]".to_string()];
            of = format!("SUMMARIZE({of}, {})", by[..1 + r.below(3) as usize].join(", "));
            keys = vec![by[0].clone()];
        }
        // columns by names of their own
        0 | 1 => {
            let named: Vec<String> = (0..2 + r.below(3))
                .map(|i| format!("\"c{i}\", {}", made(r)))
                .collect();
            keys = (0..named.len()).map(|i| format!("[c{i}]")).collect();
            of = format!("SELECTCOLUMNS({of}, {})", named.join(", "));
            if r.chance(25) {
                of = format!("ADDCOLUMNS({of}, \"un\", 1)");
            }
        }
        2 => {
            of = format!("ADDCOLUMNS({of}, \"c\", {}, \"d\", {})", made(r), made(r));
            keys.extend(["[c]".into(), "[d]".into(), "[c] * 2 - [d]".into()]);
        }
        3 => {
            let named = [own(r), own(r)];
            of = format!("SELECTCOLUMNS({of}, \"c\", {}, {})", named[0], named[1]);
            keys = vec!["[c]".into(), named[1].clone(), named[0].clone()];
        }
        _ => {}
    }
    match r.below(10) {
        0 => of,
        1 => format!("TOPNSKIP({n}, {}, {of}{})", r.below(9), order(r, &keys)),
        _ => format!("TOPN({n}, {of}{})", order(r, &keys)),
    }
}

/// The visual of a table of the fact's columns, ordered by one or two of them.
fn table_visual(r: &mut Rng) -> String {
    let by = [own(r), own(r), own(r)];
    let filter = match r.below(4) {
        0 => ", TREATAS({1, 2, 3}, Ventes[Quantite])",
        1 => ", FILTER(ALL(Ventes[Poids]), Ventes[Poids] > 10)",
        2 => ", KEEPFILTERS(TREATAS({\"R1\"}, Magasin[Region])), TREATAS({1, 2}, Ventes[Quantite])",
        _ => "",
    };
    let many = 1 + r.below(3) as usize;
    format!(
        "TOPN({}, SUMMARIZECOLUMNS({}{filter}){})",
        1 + r.below(40),
        by[..many].join(", "),
        order(r, &by[..many])
    )
}

fn query(r: &mut Rng) -> String {
    let l = match r.chance(12) {
        true => table_visual(r),
        false => list(r),
    };
    match r.below(10) {
        // iterators over columns by names of their own
        8 | 9 => {
            let of = r.pick(&["SELECTCOLUMNS", "ADDCOLUMNS"]);
            let f = r.pick(&["SUMX", "AVERAGEX", "MAXX", "MINX", "COUNTX"]);
            let body = r.pick(&["[c]", "[c] - [d]", "[c] * 2 + DIVIDE([d], 3)", "IF([d] > 2, [c])"]);
            format!(
                "EVALUATE ADDCOLUMNS(VALUES(Magasin[Region]), \"v\", CALCULATE({f}({of}({}, \"c\", {}, \"d\", {}), {body}))) \
                 ORDER BY Magasin[Region]",
                rows(r, 0),
                made(r),
                made(r)
            )
        }
        0 => format!("EVALUATE ROW(\"n\", COUNTROWS({l}))"),
        1 => format!("EVALUATE CALCULATETABLE({l}, Produit[Categorie] <> \"C02\")"),
        2 => format!(
            "EVALUATE ADDCOLUMNS(VALUES(Magasin[Region]), \"n\", CALCULATE(COUNTROWS({l}))) ORDER BY Magasin[Region]"
        ),
        3 => {
            let n = 1 + r.below(30);
            format!(
                "EVALUATE VAR t = {} RETURN TOPN({n}, t{})",
                rows(r, 0),
                order(
                    r,
                    &[
                        "Ventes[Montant]".into(),
                        "Ventes[Nom]".into(),
                        "Ventes[Vu]".into()
                    ]
                )
            )
        }
        _ => format!("EVALUATE {l}"),
    }
}

/// The answers of the evaluator without the storage engine, with the path turned off and with it.
fn differs(s: &mut crate::Session, q: &str, counts: &mut (u64, u64)) -> Option<String> {
    let reference = evaluate(s, q, false);
    if let Some(why) = super::batch::plan_differs(s, q, &reference, 1e3) {
        return Some(why);
    }
    set_rowlist_off(true);
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let without = evaluate(s, q, true);
    set_rowlist_off(false);
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let before = rowlist_hits();
    let got = evaluate(s, q, true);
    counts.1 += u64::from(rowlist_hits() > before);
    counts.0 += u64::from(reference.is_ok());
    let agree = |want: &Result<Value, String>| match (want, &got) {
        (Ok(a), Ok(b)) => same(a, b),
        // (a variable evaluated on first use is not named)
        (Err(a), Err(b)) => {
            let what = |e: &str| match e.strip_prefix("VAR ").and_then(|e| e.split_once(": ")) {
                Some((_, what)) => what.to_string(),
                None => e.to_string(),
            };
            what(a) == what(b)
        }
        _ => false,
    };
    let cut = |x: &Result<Value, String>| format!("{x:?}").chars().take(900).collect::<String>();
    (!agree(&reference) || !agree(&without)).then(|| {
        format!(
            "{q}\n  reference {}\n  without   {}\n  got       {}",
            cut(&reference),
            cut(&without),
            cut(&got)
        )
    })
}

/// A column of comments, most of them blank: the other keys tell which of the blanks come first, and no more
/// rows than that are kept, whatever the blanks are compared as (texts, numbers).
#[test]
fn rows_blank_in_the_first_key_are_told_apart_by_the_next() {
    let _evaluator = crate::preview::by_evaluator();
    let mut r = Rng(7);
    let sp = Spec {
        rows: 6_000,
        ..spec(&mut r)
    };
    let mut s = model(&sp, 7);
    s.execute(
        "column.add",
        &json!({"table": "Ventes", "name": "Nom", "data_type": "string"}),
    )
    .unwrap();
    let rows = |of: &dyn Fn(u64) -> CellValue| packed(col((0..sp.rows).map(of).collect()), 2_048);
    let often = |i: u64, v: CellValue| if i.is_multiple_of(20) { v } else { CellValue::Null };
    let cols = vec![
        (
            "Nom".to_string(),
            rows(&|i| often(i, CellValue::Text(format!("é{i}")))),
        ),
        (
            "ClientKey".to_string(),
            rows(&|i| often(i, CellValue::Int(i as i64 - 90))),
        ),
        (
            "Poids".to_string(),
            rows(&|i| CellValue::Real((i * 7_919 % 6_007) as f64)),
        ),
    ];
    super::super::inject_table(&s, "Ventes", sp.rows as usize, cols);
    for key in ["Ventes[Nom]", "Ventes[ClientKey]"] {
        let q = format!(
            "EVALUATE TOPN(5, SELECTCOLUMNS(Ventes, \"k\", {key}, \"p\", Ventes[Poids]), [k], ASC, [p], DESC)"
        );
        assert_eq!(differs(&mut s, &q, &mut (0, 0)), None);
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let out = s
            .execute("dax.evaluate", &json!({"query": q, "detail": true}))
            .unwrap();
        let kept = out["detail"]["rows_materialized"].as_u64().unwrap();
        assert!((5..200).contains(&kept), "{q}: {kept} rows kept");
    }
}

/// `IN` with constants that are computed is read by the store as with literals: no list of every row is made.
#[test]
fn a_list_of_computed_constants_is_a_filter() {
    let mut r = Rng(11);
    let sp = Spec {
        rows: 6_000,
        ..spec(&mut r)
    };
    let mut s = session(&sp, 11, &mut r);
    let many: Vec<String> = (0..40).map(|i| (i - 38).to_string()).collect();
    for list in [
        &format!("Ventes[Quantite] IN {{{}}}", many.join(", ")),
        "Ventes[Date] IN {DATE(2021, 1, 9), DATE(2021, 2, 3)}",
        "Ventes[Vu] IN {TRUE()}",
        "Ventes[Quantite] IN {-1, 2}",
    ] {
        let q =
            format!("EVALUATE TOPN(3, FILTER(Ventes, {list} && Ventes[Poids] > 300), Ventes[Poids], DESC)");
        assert_eq!(differs(&mut s, &q, &mut (0, 0)), None);
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let out = s
            .execute("dax.evaluate", &json!({"query": q, "detail": true}))
            .unwrap();
        let read = out["detail"]["rows_materialized"].as_u64().unwrap();
        assert!(read < sp.rows / 2, "{q}: {read} rows listed");
    }
}

fn var(name: &str, or: u64) -> u64 {
    let v = bicraft_env::var(name).ok();
    v.and_then(|v| v.parse().ok()).unwrap_or(or)
}

/// Bounds of a column, or a piece of its texts, as a filter.
fn range(r: &mut Rng) -> String {
    let (c, x, y) = match r.below(6) {
        0 => ("Poids", r.below(600) as f64 - 260.0, r.below(400) as f64 / 3.0),
        1 => (
            "Montant",
            r.below(300) as f64 - 150.0,
            0.0001 * r.below(9000) as f64,
        ),
        2 => ("ClientKey", r.below(1 << 55) as f64 - (1u64 << 54) as f64, 1e16),
        3 => ("Quantite", r.below(12) as f64 - 4.0, r.below(6) as f64),
        4 => ("Livraison", DAY0 + r.below(500) as f64, r.below(200) as f64 / 4.0),
        _ => {
            let piece = r.pick(&["1", "ab", "AB1", "é", "z-", "12", "B", "?", "a*3"]);
            let of = r.pick(&["CONTAINSSTRING", "CONTAINSSTRINGEXACT"]);
            return format!("FILTER(ALL(Ventes[Nom]), {of}(Ventes[Nom], \"{piece}\"))");
        }
    };
    let c = format!("Ventes[{c}]");
    let test = match r.below(8) {
        6 => format!("{c} >= {c} && {c} > {x}"),
        0 => format!("{c} > {x}"),
        1 => format!("{c} <= {x}"),
        2 => format!("{x} < {c}"),
        3 => format!("{c} >= {x} && {c} < {}", x + y),
        4 => format!("AND({c} > {x}, {c} <= {})", x + y),
        5 => format!("{c} = {x} || {c} < {}", x - y),
        _ => format!("{c} >= {} && {c} <= {x}", x + y),
    };
    match r.below(3) {
        0 => test,
        _ => format!("FILTER(ALL({c}), {test})"),
    }
}

#[test]
fn bounds_of_a_column_keep_the_rows_the_evaluator_keeps() {
    let cases = var("BICRAFT_FUZZ_CASES", 400);
    let start = var("BICRAFT_FUZZ_SEED", 0x0801_0001);
    let mut answered = 0;
    for m in 0..cases.div_ceil(20) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let sp = Spec {
            rows: 150 + r.below(600),
            ..spec(&mut r)
        };
        let mut s = session(&sp, seed, &mut r);
        for _ in 0..20 {
            let (a, b) = (range(&mut r), range(&mut r));
            let q = match r.below(3) {
                0 => format!("EVALUATE ROW(\"n\", CALCULATE(COUNTROWS(Ventes), {a}, {b}))"),
                1 => format!(
                    "EVALUATE SUMMARIZECOLUMNS(Ventes[Vu], {}, \"n\", COUNTROWS(Ventes)) ORDER BY Ventes[Vu]",
                    if a.starts_with("FILTER") {
                        &a
                    } else {
                        "TREATAS({TRUE()}, Ventes[Vu])"
                    }
                ),
                _ => format!("EVALUATE CALCULATETABLE(ROW(\"n\", COUNTROWS(Ventes)), {a})"),
            };
            let reference = evaluate(&mut s, &q, false);
            s.execute("dax.clear_cache", &json!({})).unwrap();
            let got = evaluate(&mut s, &q, true);
            answered += u64::from(reference.is_ok());
            let agree = match (&reference, &got) {
                (Ok(a), Ok(b)) => same(a, b),
                (Err(a), Err(b)) => a == b,
                _ => false,
            };
            assert!(agree, "seed {seed} {sp:?}\n{q}\n{reference:?}\n{got:?}");
        }
    }
    assert!(answered * 10 >= cases * 8, "{answered} answered");
}

#[test]
fn lists_of_rows_are_those_of_the_evaluator() {
    let _own = super::batch::own_types();
    let cases = var("BICRAFT_FUZZ_CASES", 400);
    let start = var("BICRAFT_FUZZ_SEED", 0x0800_0001);
    let mut counts = (0u64, 0u64);
    let mut failures = Vec::new();
    for m in 0..cases.div_ceil(20) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let sp = Spec {
            rows: 1 + r.below(600),
            ..spec(&mut r)
        };
        let mut s = session(&sp, seed, &mut r);
        for _ in 0..20 {
            let q = query(&mut r);
            if let Some(d) = differs(&mut s, &q, &mut counts) {
                failures.push(format!("seed {seed} {sp:?}\n  {d}"));
            }
        }
        if failures.len() >= 4 {
            break;
        }
    }
    let (answered, fast) = counts;
    println!("{answered} answered, {fast} by the path");
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(
        answered * 10 >= cases * 7 && (super::batch::on_by_default() || fast * 3 >= cases),
        "{answered} answered, {fast} by the path"
    );
}

/// A page of a list of rows, `n` of them after `skip`, by one to three keys: `TOPN` of a `TOPN`, `TOPNSKIP` or
/// `WINDOW`, the list written in its place or held by variables.
fn page(r: &mut Rng, rows_of: u64) -> String {
    let of = rows(r, 0);
    let (skip, n) = (r.below(rows_of + rows_of / 4), 1 + r.below(30));
    let (list, mut keys) = match r.below(4) {
        0 => (of, vec![own(r), own(r), "Ventes[ClientKey]".into()]),
        1 => {
            let l = format!("ADDCOLUMNS({of}, \"c0\", {}, \"c1\", {})", made(r), column(r));
            (l, vec!["[c0]".into(), "[c1]".into(), own(r)])
        }
        _ => {
            let made = if r.chance(30) { made(r) } else { column(r) };
            let l = format!(
                "SELECTCOLUMNS({of}, \"c0\", {made}, \"c1\", {}, \"c2\", Ventes[ClientKey])",
                column(r)
            );
            (l, (0..3).map(|i| format!("[c{i}]")).collect())
        }
    };
    if r.chance(40) {
        keys.swap(0, 1);
    }
    if r.chance(60) {
        keys.remove(0);
    }
    keys.truncate(1 + r.below(3) as usize);
    if r.chance(50) {
        // (each row is told apart)
        keys.push(
            if list.starts_with("SELECT") {
                "[c2]"
            } else {
                "Ventes[ClientKey]"
            }
            .into(),
        );
    }
    let ways: Vec<bool> = keys.iter().map(|_| r.chance(50)).collect();
    let order = |turned: bool, many: usize| {
        let mut out = String::new();
        for (k, desc) in keys.iter().zip(&ways).take(many) {
            out += &format!(", {k}, {}", if *desc != turned { "DESC" } else { "ASC" });
        }
        out
    };
    let many = if r.chance(80) { keys.len() } else { 1 };
    let named = r.below(4);
    let list_name = if named == 0 { list.as_str() } else { "__rows" };
    let page = match r.below(3) {
        0 => format!("TOPNSKIP({n}, {skip}, {list_name}{})", order(false, keys.len())),
        1 => {
            let by: Vec<String> = keys
                .iter()
                .zip(&ways)
                .map(|(k, desc)| {
                    let blanks = *r.pick(&["", "", "", ", FIRST", ", LAST"]);
                    format!("{k}, {}{blanks}", if *desc { "DESC" } else { "ASC" })
                })
                .collect();
            let from = skip + u64::from(r.chance(90));
            format!(
                "WINDOW({from}, ABS, {}, ABS, {list_name}, ORDERBY({}))",
                skip + n,
                by.join(", ")
            )
        }
        _ => {
            let first = format!("TOPN({}, {list_name}{})", skip + n, order(false, keys.len()));
            match named {
                2 | 3 => {
                    let last = format!("TOPN({n}, __upto{})", order(true, many));
                    return match named {
                        2 => format!("DEFINE VAR __rows = {list} VAR __upto = {first} EVALUATE {last}"),
                        _ => format!("EVALUATE VAR __rows = {list} VAR __upto = {first} RETURN {last}"),
                    };
                }
                _ => format!("TOPN({n}, {first}{})", order(true, many)),
            }
        }
    };
    match named {
        0 => format!("EVALUATE {page}"),
        1 => format!("EVALUATE VAR __rows = {list} RETURN {page}"),
        _ => format!("DEFINE VAR __rows = {list} EVALUATE {page}"),
    }
}

#[test]
fn a_page_deep_in_a_list_is_the_evaluators() {
    let _evaluator = crate::preview::by_evaluator();
    let cases = var("BICRAFT_FUZZ_CASES", 800);
    let start = var("BICRAFT_FUZZ_SEED", 0x0850_0001);
    let mut counts = (0u64, 0u64);
    // pages found so, by what writes them
    let mut found = [0usize; 3];
    let mut failures = Vec::new();
    for m in 0..cases.div_ceil(20) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let sp = Spec {
            rows: 1 + r.below(600),
            ..spec(&mut r)
        };
        let once = r.chance(60);
        let mut s = session_of(&sp, seed, &mut r, once);
        for _ in 0..20 {
            let q = page(&mut r, sp.rows);
            let before = page_hits();
            if let Some(d) = differs(&mut s, &q, &mut counts) {
                failures.push(format!("seed {seed} {sp:?}\n  {d}"));
            }
            let by = ["TOPNSKIP(", "WINDOW("]
                .iter()
                .position(|f| q.contains(f))
                .unwrap_or(2);
            found[by] += usize::from(page_hits() > before);
        }
        if failures.len() >= 4 {
            break;
        }
    }
    println!("{} answered, {found:?} pages found by their rank", counts.0);
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(
        found.iter().all(|n| *n as u64 * 30 >= cases),
        "{found:?} pages found by their rank"
    );
}

/// The page is found and nothing else: as many rows are made at row 5,000 as at row 100.
#[test]
fn a_page_costs_no_more_rows_the_deeper_it_is() {
    let _evaluator = crate::preview::by_evaluator();
    let mut r = Rng(5);
    let sp = Spec {
        rows: 6_000,
        ..spec(&mut r)
    };
    let mut s = session_of(&sp, 5, &mut r, true);
    let list = "SELECTCOLUMNS(Ventes, \"k\", Ventes[ClientKey], \"q\", Ventes[Quantite], \"n\", Ventes[Nom])";
    for skip in [100u64, 5_000] {
        let upto = skip + 10;
        for q in [
            format!(
                "DEFINE VAR __rows = {list} VAR __upto = TOPN({upto}, __rows, [q], DESC, [k], ASC) \
                 EVALUATE TOPN(10, __upto, [q], ASC, [k], DESC)"
            ),
            format!(
                "EVALUATE VAR r = {list} VAR u = TOPN({upto}, r, [n], ASC, [k], ASC) RETURN TOPN(10, u, [n], DESC, [k], DESC)"
            ),
            format!("EVALUATE TOPNSKIP(10, {skip}, {list}, [q], DESC, [k], ASC)"),
            format!(
                "EVALUATE WINDOW({}, ABS, {upto}, ABS, {list}, ORDERBY([n], ASC, [k], ASC))",
                skip + 1
            ),
        ] {
            assert_eq!(differs(&mut s, &q, &mut (0, 0)), None);
            s.execute("dax.clear_cache", &json!({})).unwrap();
            let before = page_hits();
            let out = s
                .execute("dax.evaluate", &json!({"query": q, "detail": true}))
                .unwrap();
            assert!(page_hits() > before, "{q}");
            let made = out["detail"]["rows_materialized"].as_u64().unwrap();
            assert!(made < 100, "{q}: {made} rows made");
        }
    }
}
