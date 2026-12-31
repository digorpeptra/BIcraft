//! Queries that follow others (G731): what one keeps for the next (scans, lists, rows of roles) must say
//! everything it depends on. The random queries of the comparison around are asked one after the other
//! without forgetting anything, forwards then backwards, the roles changing between them, and each must
//! give what the general evaluator gives alone, nothing kept. A failure is cut to the queries that
//! matter. `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use super::*;

/// A query, and whether the roles apply to it.
type Asked = (Part, bool);

/// What the last query of `asked` differs in after the others, on a new session of `d`; `None`: nothing.
fn after_others(d: &Data, asked: &[Asked]) -> Option<String> {
    let (last, before) = asked.split_last()?;
    let size = size(d);
    let mut s = session(d);
    let q = last.0.text();
    view(&mut s, d, last.1);
    let known = reference(&mut s, &q);
    fresh(&mut s);
    for (p, secured) in before {
        view(&mut s, d, *secured);
        let _ = evaluate(&mut s, &p.text(), true);
    }
    view(&mut s, d, last.1);
    let got = evaluate(&mut s, &q, true);
    let ordered = q.contains("ORDER BY") || q.contains("EVALUATE ROW");
    if gave_up(&known) || agree(&known, &got, ordered, size) {
        return None;
    }
    let (known, got) = apart(&known, &got, size);
    Some(format!("reference {known}\n  got       {got}"))
}

/// `asked` with fewer and simpler queries, then fewer rows, while its last one still differs.
fn fewer(d: &Data, asked: Vec<Asked>) -> String {
    let (mut d, mut asked) = (d.clone(), asked);
    let Some(mut why) = after_others(&d, &asked) else {
        return format!(
            "(not seen again on a new session)\n{}",
            asked.iter().map(|(q, _)| q.text()).collect::<Vec<_>>().join("\n")
        );
    };
    let mut at = 0;
    while at + 1 < asked.len() {
        let mut less = asked.clone();
        less.remove(at);
        match after_others(&d, &less) {
            Some(w) => (asked, why) = (less, w),
            None => at += 1,
        }
    }
    let mut tries = 0;
    'smaller: while tries < 800 {
        for i in 0..asked.len() {
            for p in asked[i].0.simpler() {
                tries += 1;
                if p.text().len() >= asked[i].0.text().len() {
                    continue;
                }
                let mut less = asked.clone();
                less[i].0 = p;
                if let Some(w) = after_others(&d, &less) {
                    (asked, why) = (less, w);
                    continue 'smaller;
                }
            }
        }
        break;
    }
    for t in 0..d.tables.len() {
        let mut cut = d.tables[t].rows().div_ceil(2);
        while cut > 0 {
            let mut at = 0;
            while at < d.tables[t].rows() {
                let mut less = d.clone();
                for c in &mut less.tables[t].columns {
                    let end = (at + cut).min(c.values.len());
                    c.values.drain(at..end);
                }
                match after_others(&less, &asked) {
                    Some(w) => (d, why) = (less, w),
                    None => at += cut,
                }
            }
            cut /= 2;
        }
    }
    let queries: Vec<String> = asked
        .iter()
        .map(|(q, roles)| format!("(roles {roles}) {}", q.text()))
        .collect();
    let rows: Vec<String> = (d.tables.iter())
        .filter(|t| t.rows() > 0)
        .map(|t| format!("{t:?}"))
        .collect();
    format!(
        "{}\n  {why}\n  seg {} both {} many {:?} calc {} roles {:?}\n  {}",
        queries.join("\n"),
        d.seg,
        d.both,
        d.many,
        d.calc,
        d.roles,
        rows.join("\n  ")
    )
}

#[test]
fn queries_that_follow_others_answer_as_each_alone() {
    let _own = crate::preview::general::batch::own_types();
    let cases = var("BICRAFT_FUZZ_CASES", 120);
    let start = var("BICRAFT_FUZZ_SEED", 0x0731_0001);
    let most = var("BICRAFT_FUZZ_FAILURES", 3) as usize;
    let mut failures: Vec<String> = Vec::new();
    let (mut answered, mut asked_in_all) = (0u64, 0u64);
    for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let d = data(&mut r, false);
        let size = size(&d);
        let mut s = session(&d);
        let mut r = Draw::of(r, &d);
        let queries: Vec<Asked> = (0..PER_MODEL)
            .map(|k| (query(&mut r), !d.roles.is_empty() && k % 3 != 0))
            .collect();
        let known: Vec<Answer> = (queries.iter())
            .map(|(q, secured)| {
                view(&mut s, &d, *secured);
                fresh(&mut s);
                reference(&mut s, &q.text())
            })
            .collect();
        fresh(&mut s);
        let order: Vec<usize> = (0..queries.len()).chain((0..queries.len()).rev()).collect();
        for (n, &k) in order.iter().enumerate() {
            // (the other ways may take as long)
            if unanswered(&known[k]) {
                continue;
            }
            let (q, secured) = &queries[k];
            let text = q.text();
            view(&mut s, &d, *secured);
            let got = evaluate(&mut s, &text, true);
            asked_in_all += 1;
            answered += u64::from(got.is_ok());
            let ordered = text.contains("ORDER BY") || text.contains("EVALUATE ROW");
            if !gave_up(&known[k]) && !agree(&known[k], &got, ordered, size) {
                let asked = order[..=n].iter().map(|&k| queries[k].clone()).collect();
                failures.push(format!("seed {seed}, question {n}: {}", fewer(&d, asked)));
                break;
            }
        }
        if failures.len() >= most {
            break;
        }
    }
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
    assert!(
        answered * 10 >= asked_in_all * 7,
        "{answered} answered of {asked_in_all}"
    );
}

/// What is kept of a grouping is found again by its columns: the months an iterator reads through the
/// dates of the sales (`RELATED`), grouped with two columns of theirs, are not the grouping by those columns and the
/// dates. The sales of the last day of each cell were blank after such an iterator, and the
/// iterator after them read dates for months.
#[test]
fn months_read_through_dates_are_not_kept_as_the_dates() {
    let mut d = Few::new();
    let day = |k: i64| CellValue::DateTime(44_197.0 + k as f64);
    for k in 0..75 {
        let month = CellValue::Int(1 + k / 30);
        d.row("Cal", &[("Date", day(k)), ("Month", month)]);
    }
    for k in 0..400i64 {
        let cells = [
            ("Date", day(k * 37 % 75)),
            ("Ship", day(k * 11 % 60)),
            ("Qty", CellValue::Int(1 + k * 7 % 13)),
        ];
        d.row("Sales", &cells);
    }
    let mut s = session(&d.0);
    let of = |v: &str| format!("EVALUATE SUMMARIZECOLUMNS(Sales[Ship], Sales[Qty], \"v\", {v})");
    let months = of("MINX(Sales, SLN(RELATED(Cal[Month]), Sales[Qty], 4))");
    let last = of("CALCULATE([Units], FILTER(Sales, Sales[Date] = MAX(Sales[Date])))");
    for order in [[&months, &last], [&last, &months]] {
        for cells_off in [false, true] {
            let known = order.map(|q| evaluate(&mut s, q, false));
            fresh(&mut s);
            for (q, known) in order.into_iter().zip(known) {
                super::super::storage::cells::set_cells_off(cells_off);
                let got = evaluate(&mut s, q, true);
                super::super::storage::cells::set_cells_off(false);
                assert!(known.is_ok(), "{known:?}");
                assert!(
                    agree(&known, &got, false, 0.0),
                    "cells off {cells_off}, {q}\n{:?}",
                    apart(&known, &got, 0.0)
                );
            }
        }
    }
}

/// Whether a table has a blank member does not depend on which table was asked first, which what is kept of
/// other queries changes: a product without a row in `Info` gives `Info` one, its one-to-one partner
/// `Prod` too, and by it `Cat`. The blank category was lost the second time a query was asked: the filter
/// on `Prod` was kept, and `Prod` no longer looked at before `Cat`.
#[test]
fn a_blank_member_does_not_depend_on_the_table_asked_first() {
    let mut d = Few::new();
    d.row("Cat", &[("Key", text("K0")), ("Name", text("one"))]);
    for (id, name) in [(1, "p"), (2, "q")] {
        let price = CellValue::Decimal(id * 30_000);
        let cells = [
            ("Id", CellValue::Int(id)),
            ("Cat", text("K0")),
            ("Name", text(name)),
            ("Price", price),
        ];
        d.row("Prod", &cells);
    }
    d.row("Info", &[("Id", CellValue::Int(1)), ("Grade", CellValue::Int(5))]);
    d.row(
        "Sales",
        &[("Prod", CellValue::Int(1)), ("Qty", CellValue::Int(2))],
    );
    let mut s = session(&d.0);
    let (cat, prod) = ("COUNTROWS(VALUES(Cat[Name]))", "COUNTROWS(VALUES(Prod[Name]))");
    for storage in [false, true] {
        for q in [
            format!("EVALUATE ROW(\"cat\", {cat}, \"prod\", {prod})"),
            format!("EVALUATE ROW(\"prod\", {prod}, \"cat\", {cat})"),
        ] {
            fresh(&mut s);
            let got = evaluate(&mut s, &q, storage).unwrap();
            assert_eq!(rows_of(&got), [json!({"[cat]": 2, "[prod]": 3})], "{q}");
        }
        fresh(&mut s);
        let q = "EVALUATE SUMMARIZECOLUMNS(Cat[Name], FILTER(ALL(Prod[Price]), Prod[Price] > 2), \"v\", 1)";
        for time in ["first", "second"] {
            let got = evaluate(&mut s, q, storage).unwrap();
            assert_eq!(rows_of(&got).len(), 2, "the {time} time: {got}");
        }
    }
}

/// Three columns of a dimension whose combinations two numbers of 32 bits do not count (70,000 codes each):
/// a table of them with a sum lists those the sales reach (G694).
#[test]
fn a_table_by_columns_of_a_very_large_dimension_is_answered() {
    const MEMBERS: i64 = 70_000;
    let mut d = Few::new();
    let member = |k: i64| {
        [
            ("Id", CellValue::Int(k)),
            ("Name", text(format!("n{k}"))),
            ("Price", CellValue::Decimal(k * 10_000)),
            ("Size", CellValue::Real(k as f64 / 2.0)),
        ]
    };
    for k in 0..MEMBERS {
        d.row("Prod", &member(k));
    }
    // (two sales of the first and of the last, one of a product that does not exist)
    let sold = [
        (0, 3),
        (MEMBERS - 1, 5),
        (0, 4),
        (12_345, 1),
        (MEMBERS - 1, 6),
        (-1, 9),
    ];
    for (k, qty) in sold {
        d.row(
            "Sales",
            &[("Prod", CellValue::Int(k)), ("Qty", CellValue::Int(qty))],
        );
    }
    let mut s = session(&d.0);
    let by = "SUMMARIZECOLUMNS(Prod[Name], Prod[Price], Prod[Size], \"v\", SUM(Sales[Qty]))";
    for q in [
        format!("EVALUATE {by} ORDER BY [v]"),
        format!("EVALUATE TOPN(502, {by}, [v]) ORDER BY [v]"),
    ] {
        for time in ["first", "second"] {
            let got = evaluate(&mut s, &q, true).unwrap_or_else(|e| panic!("the {time} time: {e}"));
            let got: Vec<(Value, Value)> = (rows_of(&got).iter())
                .map(|r| (r["Prod[Size]"].clone(), r["[v]"].clone()))
                .collect();
            let want = [
                (json!(6172.5), json!(1)),
                (json!(0.0), json!(7)),
                (Value::Null, json!(9)),
                (json!(34999.5), json!(11)),
            ];
            assert_eq!(got.len(), want.len(), "{got:?}");
            for ((size, v), (s, w)) in got.iter().zip(&want) {
                assert!(size.as_f64() == s.as_f64() && v.as_f64() == w.as_f64(), "{got:?}");
            }
        }
    }
}

/// What is kept by the text of a measure says which columns it is grouped by when it, or a measure it reads,
/// asks (`ISINSCOPE`): the values `RANKX` ranks among were those of the other query, and the rows of a
/// condition on a measure those of the other half of the same query.
#[test]
fn a_measure_that_asks_its_grouping_is_kept_for_that_grouping() {
    let mut d = Few::new();
    d.row("Cat", &[("Key", text("K0")), ("Name", text("one"))]);
    for id in 1..=20 {
        let cells = [
            ("Id", CellValue::Int(id)),
            ("Cat", text("K0")),
            ("Name", text(format!("p{id}"))),
        ];
        d.row("Prod", &cells);
    }
    for k in 0..400i64 {
        let cells = [
            ("Prod", CellValue::Int(1 + k * 7 % 20)),
            ("Qty", CellValue::Int(1 + k * k % 5)),
        ];
        d.row("Sales", &cells);
    }
    let mut s = session(&d.0);
    let signed = "[Units] * IF(ISINSCOPE(Cat[Name]), 1, -1)";
    for (name, dax) in [
        ("Signed", signed),
        ("Rank", "RANKX(ALL(Prod[Name]), [Signed], 20)"),
        ("Rows", "COUNTROWS(FILTER(Sales, Sales[Qty] * [Signed] > 0))"),
        (
            "Sold",
            "CALCULATE([Units], FILTER(Sales, Sales[Qty] * [Signed] > 0))",
        ),
        ("Total", "SUMX(Prod, [Signed])"),
    ] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": dax}),
        );
    }
    inject(&s, &d.0);
    let mut wrong = Vec::new();
    for m in ["Rank", "Rows", "Sold", "Total"] {
        let grouped = format!(
            "SELECTCOLUMNS(SUMMARIZECOLUMNS(Cat[Name], \"v\", CALCULATE([{m}], Cat[Name] = \"one\")), \"v\", [v])"
        );
        let alone = format!("ROW(\"v\", CALCULATE([{m}], Cat[Name] = \"one\"))");
        let known = [&grouped, &alone].map(|q| evaluate(&mut s, &format!("EVALUATE {q}"), false));
        assert_ne!(
            rows_of(known[0].as_ref().unwrap())[0],
            rows_of(known[1].as_ref().unwrap())[0],
            "[{m}] depends on its grouping"
        );
        for (first, then) in [(&grouped, &alone), (&alone, &grouped)] {
            // one query after the other, then both in one
            let one = [format!("EVALUATE {first}"), format!("EVALUATE {then}")];
            let both = [format!("EVALUATE UNION({first}, {then})")];
            for queries in [&one[..], &both[..]] {
                fresh(&mut s);
                for q in queries {
                    let known = evaluate(&mut s, q, false);
                    let got = evaluate(&mut s, q, true);
                    if !agree(&known, &got, false, 0.0) {
                        wrong.push(format!("{q}\n{:?}", apart(&known, &got, 0.0)));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A sale of a tag that two teams share is seen under the size of each: under one filter on the size, and
/// of those rows under another, whichever team meets each (G767). The filters the rows of the inner one were
/// made of were read with the other as one, so that one team had to meet both: the members that
/// the condition leaves out had no value.
#[test]
fn two_filters_through_a_many_to_many_relationship_are_met_apart() {
    for both in [false, true] {
        for calc in [false, true] {
            let mut d = Few::new();
            (d.0.many, d.0.calc) = (Some(both), calc);
            let sizes = [
                ("x", Some(1)),
                ("x", None),
                ("y", Some(0)),
                ("y", Some(2)),
                ("z", None),
            ];
            for (tag, size) in sizes {
                let size = size.map_or(CellValue::Null, CellValue::Int);
                d.row("Team", &[("Tag", text(tag)), ("Size", size)]);
            }
            for k in 0..80i64 {
                let tag = ["x", "y", "z"][k as usize % 3];
                d.row("Sales", &[("Tag", text(tag)), ("Qty", CellValue::Int(k % 4))]);
            }
            let mut s = session(&d.0);
            let sold = "FILTER(Sales, Sales[Qty] > 0)";
            let mut rows = Vec::new();
            for q in [
                format!(
                    "EVALUATE SUMMARIZECOLUMNS(Team[Size], \"v\", CALCULATE([Lines], Team[Size] <> BLANK(), {sold}))"
                ),
                format!("EVALUATE SUMMARIZECOLUMNS(Team[Size], \"v\", CALCULATE([Lines], {sold}))"),
                format!(
                    "EVALUATE ROW(\"v\", CALCULATE(CALCULATE([Units], Team[Size] > 0, {sold}), Team[Size] = 0))"
                ),
                "EVALUATE ROW(\"v\", CALCULATE(CALCULATE([Lines], Team[Size] > 0, Sales), Team[Size] = 0))"
                    .into(),
                format!(
                    "EVALUATE ROW(\"v\", CALCULATE(CALCULATE(CALCULATE([Lines], Team[Size] = 1, {sold}), \
                     ISBLANK(Team[Size]), {sold}), Team[Tag] = \"x\"))"
                ),
            ] {
                let answers = all_answers(&mut s, &q);
                let (_, known) = &answers[0];
                for (way, got) in &answers {
                    assert!(
                        agree(known, got, false, 0.0),
                        "{way}, {q}\n{:?}",
                        apart(known, got, 0.0)
                    );
                }
                rows.push(rows_of(known.as_ref().unwrap()).to_vec());
            }
            // (every size has sales that a team of another size shares; that of no team has none)
            assert_eq!(rows[0].len(), 4);
            assert!(
                rows[2..].iter().all(|r| r[0]["[v]"].as_i64() > Some(0)),
                "{rows:?}"
            );
        }
    }
}

/// The blank row that several roles hide is listed for values alone: a list of a table's combinations kept from a
/// table with a value is not the list of one without, nor the reverse.
#[test]
fn a_list_with_a_hidden_blank_row_is_not_kept_for_one_without() {
    let mut d = Few::new();
    for id in 1..=20 {
        let cells = [
            ("Id", CellValue::Int(id)),
            ("Name", text(format!("p{id}"))),
            ("Price", CellValue::Decimal(id * 10_000)),
        ];
        d.row("Prod", &cells);
        // (its one-to-one partner: the roles hide the products without one)
        d.row(
            "Info",
            &[("Id", CellValue::Int(id)), ("Grade", CellValue::Int(1))],
        );
    }
    for k in 0..400i64 {
        // (some of a product that does not exist)
        let cells = [
            ("Prod", CellValue::Int(1 + k * 7 % 24)),
            ("Qty", CellValue::Int(1 + k * k % 5)),
        ];
        d.row("Sales", &cells);
    }
    (d.0.both, d.0.secured_both) = (true, true);
    d.0.roles = vec![
        vec![("Sales", "Sales[Qty] > 1")],
        vec![("Sales", "Sales[Qty] > 4")],
    ];
    let mut s = session(&d.0);
    view(&mut s, &d.0, true);
    let valued = "EVALUATE SUMMARIZECOLUMNS(Prod[Name], Prod[Price], \"v\", [Units])";
    let alone = "EVALUATE SUMMARIZECOLUMNS(Prod[Name], Prod[Price])";
    let known = [valued, alone].map(|q| evaluate(&mut s, q, false));
    let rows = |a: &Answer| rows_of(a.as_ref().unwrap()).len();
    assert_eq!(known.each_ref().map(rows), [21, 20], "the blank row is hidden");
    // (both lists in one query, each first)
    let names = |q: &str| {
        format!(
            "SELECTCOLUMNS({}, \"n\", Prod[Name])",
            q.trim_start_matches("EVALUATE ")
        )
    };
    for [first, then] in [[valued, alone], [alone, valued]] {
        let q = format!("EVALUATE UNION({}, {})", names(first), names(then));
        let known = evaluate(&mut s, &q, false);
        fresh(&mut s);
        let got = evaluate(&mut s, &q, true);
        assert!(
            agree(&known, &got, false, 0.0),
            "{q}: {:?}",
            apart(&known, &got, 0.0)
        );
    }
    for order in [[0, 1], [1, 0]] {
        fresh(&mut s);
        for i in order {
            let got = evaluate(&mut s, [valued, alone][i], true);
            assert!(
                agree(&known[i], &got, false, 0.0),
                "{order:?} {i}: {:?}",
                apart(&known[i], &got, 0.0)
            );
        }
    }
}
