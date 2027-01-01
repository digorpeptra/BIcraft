//! Groupings that a cap on a query's memory does not hold, made by ranges of the values of a column (G932, G1003): the answers
//! are those without a cap, on one thread and on four.
//!
//! Role: test dax-expression partition

use serde_json::{Value, json};

use super::super::storage_fuzz::Rng;
use super::super::storage_tests::{evaluate, same, star_with};
use super::ranges_read;
use super::run::leading::leading_hits;
use super::run::{most_passes, parts_made};
use crate::Session;

fn cap(s: &mut Session, cap: Option<u64>) {
    let cap = cap.map_or(Value::Null, |c| json!(c));
    s.execute("dax.memory", &json!({ "query_budget": cap })).unwrap();
    s.execute("dax.clear_cache", &json!({})).unwrap();
}

fn asked(s: &mut Session, q: &str) -> Result<Value, String> {
    let (got, left) = super::by_plan(|| evaluate(s, q, true));
    assert_eq!(left, None, "{q}");
    got
}

/// Questions about twenty thousand groups, whose list alone is larger than the caps: each is answered by parts.
#[test]
fn groups_past_the_memory_are_taken_by_ranges() {
    let mut s = star_with(20_000, true, true);
    let of =
        "SUMMARIZECOLUMNS(Ventes[ClientKey], Ventes[ProduitKey], \"CA\", [CA], \"q\", SUM(Ventes[Quantite]))";
    let questions = [
        format!("EVALUATE ROW(\"n\", COUNTROWS(FILTER({of}, [q] > 5)))"),
        format!(
            "EVALUATE ROW(\"n\", SUMX({of}, [q] * 2), \"m\", MAXX({of}, [CA]), \"a\", AVERAGEX({of}, [q]))"
        ),
        // (the first rows of a table are not those of its parts together)
        format!(
            "EVALUATE ROW(\"n\", COUNTROWS(TOPN(20, {of}, [CA], DESC)), \"s\", SUMX(TOPN(20, {of}, [CA], DESC), [q]))"
        ),
        format!("EVALUATE FILTER({of}, [q] > 19) ORDER BY Ventes[ClientKey], Ventes[ProduitKey]"),
        format!(
            "EVALUATE TOPN(20, {of}, [CA], DESC) ORDER BY [CA] DESC, Ventes[ClientKey], Ventes[ProduitKey]"
        ),
        format!(
            "DEFINE VAR t = {of} VAR w = TOPN(7, t, [q], DESC, [CA], DESC) \
             EVALUATE w ORDER BY [q] DESC, [CA] DESC, Ventes[ClientKey], Ventes[ProduitKey]"
        ),
    ];
    for threads in [1, 4] {
        bicraft_scan::set_threads(Some(threads));
        for q in &questions {
            cap(&mut s, None);
            let want = asked(&mut s, q).unwrap();
            for bytes in [700u64 << 10, 1 << 20, 1 << 21] {
                cap(&mut s, Some(bytes));
                let before = parts_made();
                let got = asked(&mut s, q).unwrap_or_else(|e| panic!("{bytes}: {q}: {e}"));
                assert!(same(&got["results"], &want["results"]), "{threads}, {bytes}: {q}");
                assert!(
                    bytes > 700 << 10 || parts_made() > before,
                    "{threads}, {bytes}: {q}"
                );
            }
        }
        bicraft_scan::set_threads(None);
    }
}

/// Parts whose scans another evaluation has made take no more room than those made here: each scan goes with its part (G1154).
#[test]
fn parts_whose_scans_another_made_fit_as_well() {
    let mut s = star_with(20_000, true, true);
    let (mut wrong, mut by_taken) = (Vec::new(), 0);
    for by in [
        "Ventes[ClientKey]",
        "Produit[Categorie], Calendrier[Date]",
        "Ventes[ClientKey], Ventes[ProduitKey]",
    ] {
        let of = format!("SUMMARIZECOLUMNS({by}, \"CA\", [CA], \"q\", SUM(Ventes[Quantite]))");
        let q = format!("EVALUATE ROW(\"n\", SUMX({of}, [q] * 2), \"m\", MAXX({of}, [CA]))");
        cap(&mut s, None);
        let want = asked(&mut s, &q).unwrap();
        for bytes in [60u64, 80, 100, 130, 160, 200, 260, 340, 500, 700] {
            cap(&mut s, Some(bytes << 10));
            let before = parts_made();
            let alone = asked(&mut s, &q);
            let parts = parts_made() - before;
            // made once more, held by others, then taken from them
            let together = std::sync::Arc::clone(&s.preview.together);
            together.clear();
            together.scans.hold();
            s.preview.lock().storage = None;
            assert_eq!(asked(&mut s, &q).is_ok(), alone.is_ok(), "{bytes}");
            s.preview.lock().storage = None;
            let (before, taken) = (parts_made(), together.scans.waiting_and_taken().1);
            let got = asked(&mut s, &q);
            let again = parts_made() - before;
            let taken = together.scans.waiting_and_taken().1 - taken;
            println!(
                "{by}, {bytes} K: {parts} parts alone, {again} beside, {taken} scans taken, {}",
                got.is_ok()
            );
            if let Ok(got) = &got {
                assert!(same(&got["results"], &want["results"]), "{bytes}: {q}");
            }
            by_taken += usize::from(parts > 0 && taken > 1);
            if alone.is_ok() && (got.is_err() || again > parts) {
                wrong.push(format!(
                    "{by}, {bytes} K: {parts} parts alone, {again} beside: {:?}",
                    got.err()
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(by_taken > 0, "no part had its scan from another");
}

/// A short answer without `ORDER BY` has one order, whether its groups fit together or are made by parts: a blank among the values
/// is where its first row is, not first, and under a filter the first row seen tells.
#[test]
fn a_short_answer_made_by_parts_has_the_order_of_the_whole() {
    let mut s = star_with(20_000, true, true);
    // (a count of different values, so that no grouping is made in one reading of the facts, in the order of their rows: G1290)
    let of = |by: &str, more: &str| {
        format!(
            "SUMMARIZECOLUMNS({by}{more}, \"CA\", [CA], \"q\", SUM(Ventes[Quantite]), \"d\", DISTINCTCOUNT(Ventes[MagasinKey]))"
        )
    };
    let (one, two) = (
        "Ventes[ClientKey], Ventes[ProduitKey]",
        "Ventes[ProduitKey], Produit[Categorie], Calendrier[Date]",
    );
    let filtered = ", TREATAS({3, 1, 2}, Ventes[MagasinKey])";
    let questions = [
        format!("EVALUATE FILTER({}, [q] > 12)", of(one, "")),
        format!(
            "EVALUATE FILTER({}, ISBLANK(Ventes[ProduitKey]) || [q] > 12)",
            of(two, "")
        ),
        format!("EVALUATE FILTER({}, [q] > 7)", of(one, filtered)),
        format!(
            "EVALUATE SELECTCOLUMNS(FILTER({}, [q] > 12), \"x\", [q], \"p\", Ventes[ProduitKey], \"c\", Ventes[ClientKey])",
            of(one, "")
        ),
        format!(
            "DEFINE VAR t = {} EVALUATE CALCULATETABLE(FILTER(t, [q] > 12), Magasin[MagasinKey] > 2)",
            of(one, "")
        ),
        format!("EVALUATE TOPN(50, {}, [q], DESC)", of(one, "")),
        "EVALUATE FILTER(VALUES(Ventes[ProduitKey]), [CA] > 0)".to_string(),
        "EVALUATE SUMMARIZECOLUMNS(Ventes[ProduitKey], \"CA\", [CA])".to_string(),
    ];
    let (mut wrong, mut parted) = (Vec::new(), 0);
    for q in &questions {
        cap(&mut s, None);
        let want = asked(&mut s, q).unwrap();
        let rows = want["results"][0]["rows"].as_array().map_or(0, Vec::len);
        let mut by_parts = 0;
        for bytes in [24u64, 32, 48, 64, 96, 128, 200, 300, 400, 500, 700, 1_000] {
            cap(&mut s, Some(bytes << 10));
            let before = parts_made();
            match asked(&mut s, q) {
                Ok(got) => {
                    by_parts += usize::from(parts_made() > before);
                    if !same(&got["results"], &want["results"]) {
                        wrong.push(format!("{bytes} K: {q}"));
                    }
                }
                Err(e) => assert!(e.contains("more memory than its cap"), "{bytes}: {e}"),
            }
        }
        println!("{rows} rows, {by_parts} times by parts: {q}");
        assert!(rows > 1, "{rows} rows: {q}");
        parted += usize::from(by_parts > 0);
    }
    assert!(parted > 3, "{parted}");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The same of the groups of a table's rows: under some cap they are made by parts, and never told otherwise.
#[test]
fn groups_of_rows_past_the_memory_are_taken_by_ranges() {
    let mut s = star_with(60_000, true, true);
    let of = "Ventes[ClientKey], Ventes[ProduitKey], Ventes[Date]";
    let of = format!("SUMMARIZE(Ventes, {of})");
    let q = format!("EVALUATE ROW(\"n\", COUNTROWS(FILTER({of}, [CA] > 100)), \"a\", AVERAGEX({of}, [CA]))");
    cap(&mut s, None);
    let want = asked(&mut s, &q).unwrap();
    let mut by_parts = 0;
    for bytes in (1_000u64..=5_000).step_by(500) {
        cap(&mut s, Some(bytes << 10));
        let before = parts_made();
        match asked(&mut s, &q) {
            Ok(got) => {
                assert!(same(&got["results"], &want["results"]), "{bytes}: {q}");
                by_parts += usize::from(parts_made() > before);
            }
            Err(e) => {
                assert!(
                    e.contains("the query needs more memory than its cap"),
                    "{bytes}: {e}"
                );
            }
        }
    }
    assert!(by_parts > 0, "{q}");
}

/// Has queries list `most` combinations at once.
fn listed(most: Option<usize>) {
    super::super::query::LISTED_AT_ONCE.with(|l| l.set(most));
}

/// More groups than are listed at once, with all the memory there is: what the rows hold is taken by parts, or in one reading where
/// it is made of sums alone; an answer of as many rows that are listed, or a crossing that no row holds, is refused as before.
#[test]
fn more_groups_than_are_listed_at_once_are_taken_by_ranges() {
    let mut s = star_with(40_000, true, true);
    cap(&mut s, None);
    // (what only counts and adds up its rows lists no group first: answered whole, however many there are; a distinct count is not)
    let summed = "\"CA\", [CA], \"q\", SUM(Ventes[Quantite])";
    let listed_first = format!("{summed}, \"d\", DISTINCTCOUNT(Ventes[MagasinKey])");
    let by = "ORDER BY [CA] DESC, Ventes[ClientKey], Ventes[ProduitKey]";
    let all = |values: &str| format!("SUMMARIZECOLUMNS(Ventes[ClientKey], Ventes[ProduitKey], {values})");
    let answered = |values: &str| {
        let of = all(values);
        [
            format!("EVALUATE ROW(\"n\", COUNTROWS(FILTER({of}, [q] > 5)), \"a\", AVERAGEX({of}, [CA]))"),
            format!("EVALUATE TOPN(20, {of}, [CA], DESC) {by}"),
        ]
    };
    let mut alike = |q: &str, in_parts: bool| {
        let want = asked(&mut s, q).unwrap();
        for most in [5_000, 15_000] {
            s.execute("dax.clear_cache", &json!({})).unwrap();
            listed(Some(most));
            let before = parts_made();
            let got = asked(&mut s, q).unwrap_or_else(|e| panic!("{most}: {q}: {e}"));
            assert!(same(&got["results"], &want["results"]), "{most}: {q}");
            assert!(!in_parts || parts_made() > before, "{most}: {q}");
            listed(None);
        }
    };
    for q in &answered(&listed_first) {
        alike(q, true);
    }
    for q in &answered(summed) {
        alike(q, false);
    }
    alike(&format!("EVALUATE {} {by}", all(summed)), false);
    let refused = [
        format!("EVALUATE {}", all(&listed_first)),
        "EVALUATE ROW(\"n\", COUNTROWS(SUMMARIZECOLUMNS(Produit[Produit], Calendrier[Date])))".to_string(),
    ];
    listed(Some(15_000));
    for q in &refused {
        let e = asked(&mut s, q).unwrap_err();
        assert!(e.contains("combinations of grouping values"), "{q}: {e}");
    }
    listed(None);
}

/// `ALLSELECTED` in the rows of a table goes back to all of them: they are not parted, or a share would be that of a part (found
/// by the random questions of seeds 33 and 44).
#[test]
fn rows_that_go_back_to_their_whole_table_are_not_parted() {
    let mut s = star_with(6_000, true, true);
    let share = "DIVIDE([CA], CALCULATE([CA], ALLSELECTED()))";
    let of = format!("ADDCOLUMNS(VALUES(Ventes[ProduitKey]), \"w\", {share})");
    for q in [
        format!("EVALUATE ROW(\"a\", AVERAGEX({of}, [w]))"),
        format!("EVALUATE ROW(\"a\", AVERAGEX(VALUES(Ventes[ProduitKey]), {share}))"),
        format!("EVALUATE ROW(\"n\", COUNTROWS(FILTER(VALUES(Ventes[ProduitKey]), {share} > 0.001)))"),
        format!(
            "EVALUATE TOPN(3, VALUES(Ventes[ProduitKey]), {share}, DESC, Ventes[ProduitKey]) ORDER BY Ventes[ProduitKey]"
        ),
    ] {
        cap(&mut s, None);
        let want = asked(&mut s, &q).unwrap();
        for bytes in [32u64, 48, 64, 96, 128, 256] {
            cap(&mut s, Some(bytes << 10));
            match asked(&mut s, &q) {
                Ok(got) => assert!(same(&got["results"], &want["results"]), "{bytes}: {q}"),
                Err(e) => assert!(e.contains("more memory than its cap"), "{bytes}: {e}"),
            }
        }
    }
}

/// The cells shown of an answer are listed by ranges of a column; a measure that lists the same column, its filter taken away, sees
/// all of its members (it saw those of the range).
#[test]
fn what_a_measure_lists_sees_no_range_of_the_cells_around() {
    let mut s = star_with(20_000, true, true);
    let mut by_ranges = 0;
    for inner in [
        "MAXX(SUMMARIZECOLUMNS(Ventes[ClientKey], \"q\", SUM(Ventes[Quantite])), Ventes[ClientKey])",
        "COUNTROWS(TOPN(3000, SUMMARIZECOLUMNS(Ventes[ClientKey], \"q\", SUM(Ventes[Quantite])), [q]))",
    ] {
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(Ventes[ClientKey], \"k\", [CA], \"x\", CALCULATE({inner}, ALL(Ventes[ClientKey]))) \
             ORDER BY [k] DESC, Ventes[ClientKey]"
        );
        cap(&mut s, None);
        let want = shown(&mut s, &q, 9).unwrap();
        for bytes in [96u64, 128, 160, 200, 240, 280, 320, 400] {
            cap(&mut s, Some(bytes << 10));
            let before = ranges_read();
            match shown(&mut s, &q, 9) {
                Ok(got) => {
                    assert!(
                        same(&got["results"], &want["results"]),
                        "{bytes}: {q}\n{got}\n{want}"
                    );
                    by_ranges += usize::from(ranges_read() > before);
                }
                Err(e) => assert!(e.contains("more memory than its cap"), "{bytes}: {e}"),
            }
        }
    }
    assert!(by_ranges > 0);
}

/// The different values of an expression, nearly one a row, are looked for in several readings where one does not fit.
#[test]
fn different_values_past_the_memory_are_found_in_several_readings() {
    let mut s = star_with(40_000, true, true);
    let of = "DISTINCT(SELECTCOLUMNS(Ventes, \"x\", Ventes[ClientKey] * 97.5 + Ventes[ProduitKey]))";
    let q = format!("EVALUATE ROW(\"n\", COUNTROWS({of}), \"s\", SUMX({of}, [x]))");
    cap(&mut s, None);
    // (one value after the other, by the evaluator)
    let want = evaluate(&mut s, &q, false).unwrap();
    for threads in [1, 4] {
        bicraft_scan::set_threads(Some(threads));
        // (the rows' codes and numbers take some 1.1 MB, the first row of each value 0.3)
        cap(&mut s, Some(1_700 << 10));
        let got = asked(&mut s, &q).unwrap_or_else(|e| panic!("{threads}: {e}"));
        assert!(same(&got["results"], &want["results"]), "{threads}");
        bicraft_scan::set_threads(None);
    }
    assert!(most_passes() > 1);
}

/// Random questions over one to three columns, under caps from ample to too small for the answer: never another answer, and
/// what is refused says what did not fit.
#[test]
fn random_questions_under_small_caps_answer_as_without() {
    let mut s = star_with(6_000, true, true);
    let (answered, refused, parts, ranges) = under_small_caps(&mut s, (932_1003, false), 60);
    assert!(parts > 100 && ranges > 100, "{parts} parts, {ranges} ranges");
    assert!(answered > refused, "{answered} for {refused}");
}

/// The same of a model with a calculation group, whose items go back to what is selected, and seen as a role that hides members.
#[test]
fn random_questions_under_small_caps_with_items_and_a_role_answer_as_without() {
    let mut s = small_star();
    for (id, p) in [
        ("calculation_group.add", json!({"name": "Calc"})),
        (
            "calculation_item.add",
            json!({"group": "Calc", "name": "twice", "expression": "2 * SELECTEDMEASURE()"}),
        ),
        (
            "calculation_item.add",
            json!({"group": "Calc", "name": "share", "expression": "DIVIDE(SELECTEDMEASURE(), CALCULATE(SELECTEDMEASURE(), ALLSELECTED()))"}),
        ),
    ] {
        s.execute(id, &p).unwrap();
    }
    let (_, _, parts, ranges) = under_small_caps(&mut s, (1110, true), 30);
    assert!(parts > 30 && ranges > 30, "{parts} parts, {ranges} ranges");
    let filter = json!({"role": "Some", "table": "Produit", "filter_expression": "Produit[ProduitKey] <> 7 && NOT ISBLANK(Produit[Categorie])"});
    s.execute("role.add", &json!({"name": "Some"})).unwrap();
    s.execute("role.set_filter", &filter).unwrap();
    s.execute("view.interact", &json!({"action": "view_as", "roles": ["Some"]}))
        .unwrap();
    under_small_caps(&mut s, (1111, true), 30);
}

/// The columns that [`drawn`] asks of, in tables that a change of the model leaves loaded.
fn small_star() -> Session {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Star"})).unwrap();
    let whole = |names: &str| names.replace(',', " = Int64.Type,") + " = Int64.Type";
    for (name, types, rows, row) in [
        (
            "Produit",
            format!("{}, Produit = text, Categorie = text", whole("ProduitKey")),
            300,
            "_, \"P\" & Text.From(_), \"C\" & Text.From(Number.Mod(_, 7))",
        ),
        (
            "Magasin",
            format!("{}, Magasin = text", whole("MagasinKey")),
            40,
            "_, \"M\" & Text.From(_)",
        ),
        (
            "Calendrier",
            format!("Date = date, {}", whole("Annee,AnneeMois")),
            900,
            "Date.AddDays(#date(2022, 1, 1), _), 2022 + Number.IntegerDivide(_, 365), Number.IntegerDivide(_, 30)",
        ),
        (
            "Ventes",
            format!(
                "Date = date, {}, Montant = Currency.Type",
                whole("ClientKey,ProduitKey,MagasinKey,Quantite")
            ),
            6_000,
            "Date.AddDays(#date(2022, 1, 1), Number.Mod(_ * 37, 880)), Number.Mod(_ * 7919, 1500), Number.Mod(_ * 101, 310), \
             Number.Mod(_ * 13, 41), Number.Mod(_ * 17, 23), Number.Mod(_ * 7907, 100003) / 100",
        ),
    ] {
        let m = format!(
            "#table(type table [{types}], List.Transform({{0..{}}}, each {{{row}}}))",
            rows - 1
        );
        s.execute("table.import", &json!({"name": name, "m": m})).unwrap();
    }
    for (from, to) in [
        ("Ventes[ProduitKey]", "Produit[ProduitKey]"),
        ("Ventes[MagasinKey]", "Magasin[MagasinKey]"),
        ("Ventes[Date]", "Calendrier[Date]"),
    ] {
        s.execute("relationship.add", &json!({"from": from, "to": to}))
            .unwrap();
    }
    let measure = json!({"table": "Ventes", "name": "CA", "expression": "SUM(Ventes[Montant])"});
    s.execute("measure.add", &measure).unwrap();
    s
}

/// Some `cases` questions, each under four caps: how many answers there were, how many refusals, parts and ranges.
fn under_small_caps(s: &mut Session, (seed, items): (u64, bool), cases: u32) -> (u32, u32, usize, usize) {
    let (mut answered, mut refused) = (0u32, 0u32);
    let mut kinds = std::collections::BTreeMap::<String, u32>::new();
    let (parts, ranges) = (parts_made(), ranges_read());
    let drawn_seed = bicraft_env::var("BICRAFT_FUZZ_SEED")
        .ok()
        .and_then(|x| x.parse::<u64>().ok());
    let mut r = Rng(drawn_seed.map_or(seed, |d| d.wrapping_add(seed)));
    for case in 0..cases {
        let (q, kind) = drawn(&mut r, items);
        // (an answer cut to the rows shown is listed by ranges)
        let most = *r.pick::<u64>(&[1_000_000, 1_000_000, 100, 7]);
        bicraft_scan::set_threads(Some(if case % 2 == 0 { 1 } else { 4 }));
        cap(s, None);
        // (a crossing of all the values there are, with a value for each, has tens of millions of rows)
        listed(Some(1 << 20));
        let want = match shown(s, &q, most) {
            Ok(want) => want,
            // (a crossing past what is listed at once)
            Err(e) => {
                assert!(e.contains("combinations of grouping values"), "{q}: {e}");
                continue;
            }
        };
        for bytes in [1u64 << 16, 1 << 18, 1 << 19, 1 << 20] {
            cap(s, Some(bytes));
            match shown(s, &q, most) {
                Ok(got) => {
                    assert!(
                        same(&got["results"], &want["results"]),
                        "{bytes}, {most}: {q}\n{got}\n{want}"
                    );
                    answered += 1;
                }
                Err(e) if e.contains("the query needs more memory than") => {
                    refused += 1;
                    *kinds.entry(format!("{kind}, {} K", bytes >> 10)).or_default() += 1;
                }
                Err(e) => panic!("{bytes}: {q}: {e}"),
            }
        }
        bicraft_scan::set_threads(None);
    }
    listed(None);
    let (parts, ranges) = (parts_made() - parts, ranges_read() - ranges);
    println!("{answered} answered, {refused} refused, {parts} parts, {ranges} ranges; refused: {kinds:?}");
    (answered, refused, parts, ranges)
}

/// The first `most` rows of the answer of `q`.
fn shown(s: &mut Session, q: &str, most: u64) -> Result<Value, String> {
    let p = json!({"query": q, "max_rows": most, "timeout_ms": 600_000});
    let (got, left) = super::by_plan(|| s.execute("dax.evaluate", &p));
    assert_eq!(left, None, "{q}");
    got
}

/// A question, and what it asks of its groups.
fn drawn(r: &mut Rng, items: bool) -> (String, &'static str) {
    let columns = [
        "Ventes[ClientKey]",
        "Ventes[ProduitKey]",
        "Produit[Produit]",
        "Produit[Categorie]",
        "Calendrier[Date]",
        "Calendrier[AnneeMois]",
        "Magasin[Magasin]",
        "Ventes[Quantite]",
    ];
    let mut by: Vec<&str> = Vec::new();
    for _ in 0..*r.pick::<usize>(&[1, 2, 2, 3]) {
        let c = *r.pick::<&str>(&columns);
        if !by.contains(&c) {
            by.push(c);
        }
    }
    let value = |r: &mut Rng| {
        *r.pick::<&str>(&[
            "[CA]",
            "SUM(Ventes[Quantite])",
            "COUNTROWS(Ventes)",
            "MAX(Ventes[Montant])",
            "DISTINCTCOUNT(Ventes[MagasinKey])",
            "CALCULATE([CA], ALL(Produit))",
            "CALCULATE([CA], ALLSELECTED(Ventes[ClientKey]))",
            "CALCULATE([CA], REMOVEFILTERS(Ventes))",
            "DIVIDE([CA], CALCULATE([CA], ALLSELECTED()))",
            "SUMX(Ventes, Ventes[Quantite] * 2)",
            "COUNTROWS(VALUES(Ventes[ProduitKey]))",
            "IF([CA] > 100, 1)",
        ])
    };
    let (mut v, w) = (value(r).to_string(), value(r));
    if items && r.pick::<bool>(&[true, false]) == &true {
        let item = *r.pick::<&str>(&["twice", "share"]);
        v = format!("CALCULATE({v}, Calc[Name] = \"{item}\")");
    }
    let filter = *r.pick::<&str>(&[
        "",
        "",
        "TREATAS({2022, 2023}, Calendrier[Annee]), ",
        "TREATAS({3, 5, 8, 9}, Ventes[ClientKey]), ",
    ]);
    let list = by.join(", ");
    let of = match *r.pick::<usize>(&[0, 0, 0, 1, 2]) {
        0 => format!("SUMMARIZECOLUMNS({list}, {filter}\"v\", {v}, \"w\", {w})"),
        1 => format!("ADDCOLUMNS(SUMMARIZE(Ventes, {list}), \"v\", {v}, \"w\", {w})"),
        _ => {
            by.truncate(1);
            format!("ADDCOLUMNS(VALUES({}), \"v\", {v}, \"w\", {w})", by[0])
        }
    };
    let list = by.join(", ");
    let (kind, q) = match *r.pick::<usize>(&[0, 1, 2, 3, 4, 5, 6, 7]) {
        0 => ("all", format!("EVALUATE {of} ORDER BY {list}")),
        1 => (
            "kept",
            format!("EVALUATE FILTER({of}, [v] > [w]) ORDER BY {list}"),
        ),
        2 => (
            "first",
            format!("EVALUATE TOPN(9, {of}, [v], DESC, [w], ASC) ORDER BY [v] DESC, [w], {list}"),
        ),
        3 => (
            "counted",
            format!("EVALUATE ROW(\"n\", COUNTROWS({of}), \"k\", COUNTROWS(FILTER({of}, [w] > 3)))"),
        ),
        4 => (
            "iterated",
            format!(
                "EVALUATE ROW(\"s\", SUMX({of}, [v]), \"m\", MINX({of}, [w]), \"a\", AVERAGEX({of}, [w]))"
            ),
        ),
        5 => (
            "held",
            format!(
                "DEFINE VAR t = {of} EVALUATE ROW(\"n\", COUNTROWS(FILTER(t, [v] >= AVERAGEX(t, [v]))), \"x\", MAXX(t, [v]))"
            ),
        ),
        6 => (
            "first by column",
            format!("EVALUATE TOPN(20, {of}, {list}) ORDER BY {list}"),
        ),
        _ => ("all by value", format!("EVALUATE {of} ORDER BY [v] DESC, {list}")),
    };
    (q, kind)
}

/// The first rows of a table by two and three of its own columns, whose groups the memory does not hold or are more than are listed at
/// once: made from the first values of the first column, no range and no part of the groups being read for them (G1003).
#[test]
fn first_rows_whose_groups_do_not_fit_come_from_the_first_values() {
    let mut s = star_with(40_000, true, true);
    for (columns, way) in [
        ("Ventes[ClientKey], Ventes[ProduitKey]", "ASC"),
        ("Ventes[ClientKey], Ventes[Date], Ventes[ProduitKey]", "ASC"),
        ("Ventes[ClientKey], Ventes[Date], Ventes[ProduitKey]", "DESC"),
    ] {
        let keys = columns.replace(',', &format!(", {way},"));
        let shown = columns.replace(',', &format!(" {way},"));
        let q = format!(
            "EVALUATE TOPN(20, SUMMARIZECOLUMNS({columns}, \"CA\", [CA], \"q\", SUM(Ventes[Quantite])), {keys}, {way}) \
             ORDER BY {shown} {way}"
        );
        cap(&mut s, None);
        let want = asked(&mut s, &q).unwrap();
        for (bytes, most) in [(Some(1u64 << 20), None), (None, Some(5_000))] {
            cap(&mut s, bytes);
            listed(most);
            let before = (leading_hits()[0], ranges_read(), parts_made());
            let got = asked(&mut s, &q);
            listed(None);
            let got = got.unwrap_or_else(|e| panic!("{bytes:?}, {most:?}: {q}: {e}"));
            assert!(
                same(&got["results"], &want["results"]),
                "{bytes:?}, {most:?}: {q}"
            );
            let now = (leading_hits()[0], ranges_read(), parts_made());
            assert!(
                now.0 > before.0 && (now.1, now.2) == (before.1, before.2),
                "{bytes:?}, {most:?}: {before:?}, then {now:?}: {q}"
            );
        }
    }
}
