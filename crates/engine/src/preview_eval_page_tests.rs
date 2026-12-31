//! The measures of a report's page (G730) on the random models of the comparison around: averages
//! for each member, members that pass a comparison, ranks inside a group, several aggregations of one
//! visual, visuals that share their filters. Each is answered by every way and by the general
//! evaluator. `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use super::super::storage::cells::{members::members_hits, spans::spans_hits};
use super::*;

const MEMBERS: &[&str] = &[
    "Sales[Tag]",
    "Sales[Prod]",
    "Sales[Qty]",
    "Prod[Id]",
    "Prod[Name]",
    "Cat[Name]",
    "Cal[Date]",
];

/// A sum, or a measure that is one.
fn total(r: &mut Draw) -> &'static str {
    r.pick::<&str>(&[
        "[Units]",
        "[Amt]",
        "[Mass]",
        "[Units]",
        "[Amt]",
        "CALCULATE(SUM(Sales[Qty]))",
        "CALCULATE([Amt])",
        "SUM(Sales[Qty])",
    ])
}

/// An average for each member.
fn averaged(r: &mut Draw) -> String {
    format!(
        "{}({}({}), {})",
        r.pick(&["AVERAGEX", "AVERAGEX", "SUMX", "COUNTX", "COUNTAX", "MAXX"]),
        r.pick(&["VALUES", "VALUES", "DISTINCT"]),
        r.pick(MEMBERS),
        total(r)
    )
}

/// The members that pass one comparison or two.
fn passing(r: &mut Draw) -> String {
    let side = |r: &mut Draw| {
        let of = *r.pick(&[
            "CALCULATE(MIN(Sales[Date]), ALL(Cal))",
            "CALCULATE(MAX(Sales[Date]), REMOVEFILTERS(Cal))",
            "CALCULATE(MIN(Sales[Ship]), ALL(Cal), ALL(Prod))",
            "MIN(Sales[Date])",
        ]);
        let with = *r.pick(&[
            "MIN(Cal[Date])",
            "MAX(Cal[Date])",
            "MIN(Cal[Date]) - 30",
            "d",
            "CALCULATE(MIN(Cal[Date]))",
        ]);
        let op = *r.pick(&[">=", "<=", "<", ">", "="]);
        if r.chance(80) {
            format!("{of} {op} {with}")
        } else {
            format!("{with} {op} {of}")
        }
    };
    let number = |r: &mut Draw| {
        let of = *r.pick(&[
            "CALCULATE([Units], ALL(Cal))",
            "CALCULATE([Amt], ALL(Prod))",
            "CALCULATE([Lines], ALL(Cal), ALL(Prod))",
            "[Units]",
        ]);
        let with = *r.pick(&[
            "2",
            "MAX(Sales[Qty])",
            "AVERAGE(Sales[Qty])",
            "0",
            "MAX(Sales[Amount])",
        ]);
        format!("{of} {} {with}", r.pick(&[">=", "<=", "<", ">"]))
    };
    let one = |r: &mut Draw| if r.chance(65) { side(r) } else { number(r) };
    let test = if r.chance(70) {
        one(r)
    } else {
        format!("{} && {}", one(r), one(r))
    };
    format!(
        "VAR d = MIN(Cal[Date]) RETURN COUNTROWS(FILTER({}({}), {test}))",
        r.pick(&["VALUES", "VALUES", "DISTINCT"]),
        r.pick(MEMBERS)
    )
}

fn aggregation(r: &mut Draw) -> String {
    if r.chance(15) {
        return "COUNTROWS(Sales)".into();
    }
    format!(
        "{}(Sales[{}])",
        r.pick(&[
            "SUM",
            "AVERAGE",
            "MIN",
            "MAX",
            "COUNT",
            "COUNTBLANK",
            "DISTINCTCOUNT",
            "DISTINCTCOUNTNOBLANK"
        ]),
        r.pick(&["Qty", "Amount", "Weight", "Qty", "Amount"])
    )
}

fn ranked(r: &mut Draw) -> String {
    format!(
        "RANKX(ALL({}), {}{})",
        r.pick(&["Prod[Name]", "Prod[Id]", "Cat[Name]", "Sales[Tag]"]),
        r.pick(&["[Units]", "[Amt]", "[Lines]"]),
        r.pick(&["", ", , ASC", ", , DESC, DENSE"])
    )
}

fn moved(r: &mut Draw) -> String {
    r.pick(&[
        "AVERAGEX(DATESINPERIOD(Cal[Date], MAX(Cal[Date]), -9, DAY), [Units])",
        "SUMX(DATESINPERIOD(Cal[Date], MAX(Cal[Date]), -2, MONTH), [Amt])",
        "AVERAGEX(DATESBETWEEN(Cal[Date], MIN(Cal[Date]) - 3, MAX(Cal[Date])), [Amt])",
        "CALCULATE([Units], DATESINPERIOD(Cal[Date], MIN(Cal[Date]), 5, DAY))",
        "COUNTROWS(DATESINPERIOD(Cal[Date], MAX(Cal[Date]), -4, DAY))",
        "[YTD]",
        "[Before]",
    ])
    .to_string()
}

/// The visuals of a page: one or two filters they share, then a grouping and measures for each.
fn page(r: &mut Draw) -> Vec<String> {
    let mut slicers = String::new();
    for _ in 0..r.below(3) {
        slicers += *r.pick(&[
            ", TREATAS({2021}, Cal[Year])",
            ", TREATAS({1, 2, 3}, Cal[Month])",
            ", TREATAS({1, 2}, Sales[Qty])",
            ", FILTER(ALL(Cat[Rank]), Cat[Rank] > 1)",
            ", FILTER(ALL(Prod[Price]), Prod[Price] > 2)",
            ", FILTER(ALL(Sales[Qty], Sales[Prod]), Sales[Qty] > 1 || Sales[Prod] = 1)",
        ]);
    }
    let visual = |r: &mut Draw| {
        let mut groups: Vec<&str> = Vec::new();
        for _ in 0..1 + r.below(2) {
            let g = *r.pick(&[
                "Cal[Year]",
                "Cal[Month]",
                "Prod[Cat]",
                "Prod[Name]",
                "Cat[Name]",
                "Sales[Tag]",
                "Sales[Qty]",
                "Cal[Date]",
            ]);
            if !groups.contains(&g) && !(g == "Cal[Date]" && !groups.is_empty()) && groups != ["Cal[Date]"] {
                groups.push(g);
            }
        }
        let items: Vec<String> = (0..1 + r.below(5))
            .map(|i| {
                let v = match r.below(12) {
                    0..=2 => averaged(r),
                    3..=5 => passing(r),
                    6 => ranked(r),
                    7 => moved(r),
                    _ => aggregation(r),
                };
                format!("\"v{i}\", {v}")
            })
            .collect();
        let (by, items) = (groups.join(", "), items.join(", "));
        match r.below(6) {
            0 => format!("EVALUATE CALCULATETABLE(ROW({items}){slicers})"),
            1 => {
                let subtotals: Vec<String> = (groups.iter().enumerate())
                    .map(|(i, g)| format!("ROLLUPADDISSUBTOTAL({g}, \"t{i}\")"))
                    .collect();
                let subtotals = subtotals.join(", ");
                format!("EVALUATE SUMMARIZECOLUMNS({subtotals}{slicers}, {items})")
            }
            _ => format!("EVALUATE SUMMARIZECOLUMNS({by}{slicers}, {items}) ORDER BY {by}"),
        }
    };
    (0..4).map(|_| visual(r)).collect()
}

/// Pages for each model.
const PAGES: u64 = 3;

#[test]
fn the_measures_of_a_page_answer_as_the_general_evaluator() {
    let _evaluator = crate::preview::by_evaluator();
    let cases = var("BICRAFT_FUZZ_CASES", 240);
    let start = var("BICRAFT_FUZZ_SEED", 0x0730_0001);
    let mut tally = Tally::default();
    let before = (members_hits(), spans_hits());
    // (two whose members, as lists, were read by another number: G907)
    let kept = [300_030, 400_050];
    let drawn = (0..cases.div_ceil(PAGES * 4)).map(|m| start.wrapping_add(m));
    for seed in kept.into_iter().chain(drawn) {
        let mut r = Rng(seed);
        let d = data(&mut r, false);
        let size = size(&d);
        let mut s = session(&d);
        let mut r = Draw::of(r, &d);
        for k in 0..PAGES {
            let secured = !d.roles.is_empty() && k % 3 != 0;
            view(&mut s, &d, secured);
            let visuals = page(&mut r);
            for q in &visuals {
                if let Some(why) = differs(&mut s, q, size, &mut tally) {
                    // (alone, it may agree: what the queries before it kept is part of it)
                    let q = Part::leaf(Kind::Query, q.clone());
                    panic!("seed {seed} page {k}: {why}\n{}", shrink(&d, q, secured));
                }
            }
            // one after the other, what each keeps read by the next
            compress_again(&s);
            run(&mut s, "dax.clear_cache", json!({}));
            for q in visuals.iter().chain(&visuals) {
                let known = evaluate(&mut s, q, false);
                let got = evaluate(&mut s, q, true);
                assert!(
                    gave_up(&known) || agree(&known, &got, q.contains("ORDER BY"), size),
                    "seed {seed} page {k}, one after the other: {q}\n{:?}",
                    apart(&known, &got, size)
                );
            }
        }
    }
    println!(
        "{} answered, {} refused: {:#?}",
        tally.answered, tally.refused, tally.errors
    );
    assert!(tally.answered > tally.refused * 4, "{tally:?}");
    assert!(members_hits() > before.0 && spans_hits() > before.1);
}

/// Members told by a comparison in cells whose members come as lists, not as bits (many members by many
/// periods): new, returning and lost ones, those above a limit, and what is counted, ranked or averaged beside
/// them. With the member of each row drawn at random, a data id is no code (G907).
#[test]
fn members_of_cells_too_many_for_bitmaps_answer_as_the_general_evaluator() {
    let _evaluator = crate::preview::by_evaluator();
    let mut d = Few::new();
    let day = |k: i64| CellValue::DateTime(44_197.0 + k as f64);
    for k in 0..240 {
        let (month, year) = (CellValue::Int(1 + k / 20), CellValue::Int(2021 + k / 120));
        d.row("Cal", &[("Date", day(k)), ("Month", month), ("Year", year)]);
    }
    for k in 0..7 {
        d.row(
            "Prod",
            &[("Id", CellValue::Int(k)), ("Name", text(format!("p{k}")))],
        );
    }
    for k in 0..1_500u64 {
        let r = Rng(k).below(1 << 40) as i64;
        let mut cells = vec![
            ("Date", day(r % 240)),
            ("Ship", day((r >> 6) % 240)),
            ("Prod", CellValue::Int((r >> 12) % 7)),
            ("Qty", CellValue::Int(1 + (r >> 20) % 9)),
        ];
        // (some of no member)
        if k % 50 != 0 {
            cells.push(("Tag", text(format!("t{}", (r >> 24) % 400))));
        }
        d.row("Sales", &cells);
    }
    d.0.seg = 500;
    let mut s = session(&d.0);
    let first = "CALCULATE(MIN(Sales[Date]), ALL(Cal))";
    let last = "CALCULATE(MAX(Sales[Date]), ALL(Cal))";
    let kept = |test: &str| format!("FILTER(VALUES(Sales[Tag]), {test})");
    let new = kept(&format!("{first} >= MIN(Cal[Date])"));
    let mut wrong = Vec::new();
    // (`true`: counted over the members of the cells, the path this is about, by month)
    for (m, over) in [
        (format!("COUNTROWS({new})"), true),
        (
            format!("COUNTROWS({})", kept(&format!("{first} <= MIN(Cal[Date])"))),
            true,
        ),
        (
            format!("COUNTROWS({})", kept(&format!("{first} < MIN(Cal[Date])"))),
            true,
        ),
        (
            format!("COUNTROWS({})", kept(&format!("{last} <= MAX(Cal[Date])"))),
            true,
        ),
        (
            format!(
                "COUNTROWS({})",
                kept(&format!("{first} >= MIN(Cal[Date]) && {last} > MAX(Cal[Date])"))
            ),
            true,
        ),
        (
            format!(
                "COUNTROWS({})",
                kept("CALCULATE([Units], ALL(Cal), ALL(Prod)) > 20")
            ),
            true,
        ),
        (
            format!(
                "COUNTROWS({})",
                kept("CALCULATE([Units], ALL(Cal), ALL(Prod)) > 4 * AVERAGE(Sales[Qty])")
            ),
            true,
        ),
        (
            format!("COUNTROWS(FILTER(DISTINCT(Sales[Tag]), {first} >= MIN(Cal[Date])))"),
            true,
        ),
        (format!("CALCULATE([Units], {new})"), false),
        (
            format!("CALCULATE(DISTINCTCOUNT(Sales[Tag]), {})", kept("[Units] > 6")),
            false,
        ),
        (
            format!(
                "CALCULATE([Buyers], {})",
                kept("CALCULATE([Units], ALL(Cal)) > 12")
            ),
            false,
        ),
        (
            "SUMX(TOPN(3, VALUES(Sales[Tag]), [Units], DESC, Sales[Tag]), [Units])".into(),
            false,
        ),
        (
            "CALCULATE([Buyers], FILTER(ALL(Cal[Date]), Cal[Date] <= MAX(Cal[Date])))".into(),
            false,
        ),
        (
            format!(
                "COUNTROWS(EXCEPT(VALUES(Sales[Tag]), CALCULATETABLE(VALUES(Sales[Tag]), {})))",
                "FILTER(ALL(Cal), Cal[Date] < MIN(Cal[Date]))"
            ),
            false,
        ),
        ("AVERAGEX(VALUES(Sales[Tag]), [Units])".into(), false),
    ] {
        for by in [
            "Cal[Month]",
            "Cal[Date]",
            "Cal[Month], Prod[Name]",
            "ROLLUPADDISSUBTOTAL(Cal[Year], \"y\", Cal[Month], \"m\")",
            "Prod[Name], TREATAS({2, 3, 5}, Sales[Qty])",
        ] {
            let q = format!("EVALUATE SUMMARIZECOLUMNS({by}, \"v\", {m})");
            let known = evaluate(&mut s, &q, false);
            assert!(known.is_ok(), "{q}: {known:?}");
            for (lists, threads) in [(false, 4), (true, 1), (true, 4)] {
                compress_again(&s);
                run(&mut s, "dax.clear_cache", json!({}));
                let before = members_hits();
                set_lowered(lists);
                bicraft_scan::set_threads(Some(threads));
                let got = evaluate(&mut s, &q, true);
                bicraft_scan::set_threads(None);
                set_lowered(false);
                assert!(!over || by != "Cal[Month]" || members_hits() > before, "{q}");
                if !agree(&known, &got, false, EXACT) {
                    wrong.push(format!(
                        "lists {lists}, {threads} threads: {q}\n  {:?}",
                        apart(&known, &got, EXACT)
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// The rows that two slicers keep are known: those of a condition beside them are looked for among these (G824), and are
/// that condition's alone.
#[test]
fn a_condition_beside_slicers_reads_the_rows_they_keep() {
    use super::super::{storage::AMONG_KNOWN, storage_tests::same};
    let mut d = Few::new();
    for k in 0..80 {
        let name = text(format!("p{k:02}"));
        let cat = text(["a", "b"][k as usize % 2]);
        d.row("Prod", &[("Id", CellValue::Int(k)), ("Name", name), ("Cat", cat)]);
    }
    for k in 0..6_000u64 {
        let r = Rng(k).below(1 << 40) as i64;
        let row = [
            ("Prod", CellValue::Int((r >> 12) % 80)),
            ("Qty", CellValue::Int(1 + (r >> 20) % 9)),
            ("Tag", text(format!("t{}", (r >> 24) % 30))),
        ];
        d.row("Sales", &row);
    }
    let mut s = session(&d.0);
    let by = |values: &str| {
        format!(
            "EVALUATE SUMMARIZECOLUMNS(Sales[Tag], TREATAS({{\"p03\", \"p07\"}}, Prod[Name]), {values}) ORDER BY Sales[Tag]"
        )
    };
    let questions = [
        by("\"v\", [Units]"),
        by("\"n\", COUNTROWS(Sales)"),
        by("\"v\", CALCULATE([Units], Sales[Qty] > 6)"),
        by("\"v\", CALCULATE([Units], Sales[Qty] < 3), \"n\", CALCULATE(COUNTROWS(Sales), Sales[Qty] < 3)"),
        by("\"v\", [Units]"),
    ];
    let before = AMONG_KNOWN.with(std::cell::Cell::get);
    let rows = |v: &Value| v["results"][0]["rows"].clone();
    let got: Vec<Value> = questions
        .iter()
        .map(|q| rows(&run(&mut s, "dax.evaluate", json!({ "query": q }))))
        .collect();
    assert!(AMONG_KNOWN.with(std::cell::Cell::get) > before);
    for (q, got) in questions.iter().zip(got) {
        fresh(&mut s);
        let want = evaluate(&mut s, q, false).unwrap();
        assert!(same(&rows(&want), &got), "{q}\n{want}\n{got}");
    }
}

/// How many times the measures of a page read the facts: once or twice each, however many cells, and
/// the filters the visuals of a page share are applied once.
#[test]
fn the_measures_of_a_page_read_the_facts_once_or_twice() {
    let _evaluator = crate::preview::by_evaluator();
    let mut d = Few::new();
    let day = |k: i64| CellValue::DateTime(44_197.0 + k as f64);
    for k in 0..600 {
        let (year, month) = (2021 + k / 365, 1 + k % 365 / 31);
        let cells = [
            ("Date", day(k)),
            ("Year", CellValue::Int(year)),
            ("Month", CellValue::Int(month)),
        ];
        d.row("Cal", &cells);
    }
    for k in 0..40 {
        let name = text(format!("p{k:02}"));
        d.row(
            "Prod",
            &[
                ("Id", CellValue::Int(k)),
                ("Name", name),
                ("Cat", text(["a", "b", "c", "d"][k as usize % 4])),
            ],
        );
    }
    let rows = 5_000;
    for k in 0..rows {
        let r = Rng(k as u64).below(1 << 40) as i64;
        d.row(
            "Sales",
            &[
                ("Date", day(r % 600)),
                ("Prod", CellValue::Int((r >> 12) % 40)),
                ("Qty", CellValue::Int(1 + (r >> 20) % 9)),
                ("Tag", text(format!("t{}", (r >> 24) % 300))),
            ],
        );
    }
    d.0.seg = 2_000;
    let mut s = session(&d.0);
    let read = |s: &mut Session, q: &str| {
        let out = run(s, "dax.evaluate", json!({"query": q, "detail": true}));
        let requests = out["detail"]["requests"].as_array().unwrap();
        let of_facts = requests
            .iter()
            .filter(|r| r["table"] == "Sales" && r["level"] == 0);
        let scanned: u64 = of_facts.map(|r| r["rows_scanned"].as_u64().unwrap()).sum();
        (scanned as f64 / rows as f64).round() as u64
    };
    for (q, most) in [
        // an average for each member: a sum and a distinct count
        (
            "SUMMARIZECOLUMNS(Prod[Cat], \"v\", AVERAGEX(VALUES(Sales[Tag]), [Units]))",
            2,
        ),
        (
            "SUMMARIZECOLUMNS(Cal[Month], \"v\", AVERAGEX(VALUES(Prod[Id]), [Units]))",
            2,
        ),
        // the new members of a month: those met, and the first day of each
        (
            "SUMMARIZECOLUMNS(Cal[Year], Cal[Month], \"v\", COUNTROWS(FILTER(VALUES(Sales[Tag]), \
             CALCULATE(MIN(Sales[Date]), ALL(Cal)) >= MIN(Cal[Date]))))",
            2,
        ),
        // a rank inside a group, from the scan of its value
        (
            "SUMMARIZECOLUMNS(Prod[Cat], Prod[Name], \"v\", [Units], \"r\", RANKX(ALL(Prod[Name]), [Units]))",
            1,
        ),
        // a period of each day
        (
            "SUMMARIZECOLUMNS(Cal[Date], \"v\", AVERAGEX(DATESINPERIOD(Cal[Date], MAX(Cal[Date]), -28, DAY), [Units]))",
            1,
        ),
        (
            "SUMMARIZECOLUMNS(Cal[Date], \"v\", CALCULATE([Units], DATESINPERIOD(Cal[Date], MAX(Cal[Date]), -28, DAY)))",
            1,
        ),
        // several aggregations of one column, and the rows
        (
            "SUMMARIZECOLUMNS(Prod[Cat], \"s\", SUM(Sales[Qty]), \"a\", AVERAGE(Sales[Qty]), \"n\", COUNTROWS(Sales))",
            1,
        ),
        (
            "SUMMARIZECOLUMNS(Prod[Cat], \"s\", MIN(Sales[Qty]), \"a\", MAX(Sales[Qty]))",
            1,
        ),
    ] {
        let q = format!("EVALUATE {q}");
        let known = evaluate(&mut s, &q, false);
        run(&mut s, "dax.clear_cache", json!({}));
        assert_eq!(read(&mut s, &q), most, "{q}");
        let got = evaluate(&mut s, &q, true);
        assert!(
            agree(&known, &got, false, 1e4),
            "{q}: {:?}",
            apart(&known, &got, 1e4)
        );
    }
}

/// A condition added to the filters of a measure is neither lost where the rows they keep are known, nor
/// kept with them for the next measure.
#[test]
fn a_condition_beside_shared_filters_is_of_its_own_measure() {
    let mut d = Few::new();
    d.row(
        "Cal",
        &[
            ("Date", CellValue::DateTime(44_197.0)),
            ("Year", CellValue::Int(2021)),
        ],
    );
    for (id, name) in [(1, "one"), (2, "two")] {
        d.row("Prod", &[("Id", CellValue::Int(id)), ("Name", text(name))]);
    }
    for k in 0..12i64 {
        let cells = [
            ("Prod", CellValue::Int(1 + k % 3)),
            ("Qty", CellValue::Int(k % 4)),
        ];
        d.row("Sales", &cells);
    }
    let mut s = session(&d.0);
    // (the first reads each row the filters keep, the others these rows and their own condition)
    let all = "COUNTROWS(VALUES(Sales[Qty]))";
    let some = [
        "SUMX(FILTER(Sales, Sales[Qty] > 1), Sales[Qty] / 4)",
        "SUMX(FILTER(Sales, SQRT(Sales[Qty]) > 1), Sales[Prod] / 4)",
    ];
    for (a, b) in some.into_iter().flat_map(|some| [(all, some), (some, all)]) {
        run(&mut s, "dax.clear_cache", json!({}));
        for v in [a, b] {
            let q = format!("EVALUATE CALCULATETABLE(ROW(\"v\", {v}), Prod[Name] = \"one\")");
            let (known, got) = (
                evaluate(&mut s, &q, false).unwrap(),
                evaluate(&mut s, &q, true).unwrap(),
            );
            assert_eq!(rows_of(&known), rows_of(&got), "{q}");
        }
    }
}
