//! An iterator's body, and the condition that chooses its rows, read the filter context of the cell, not the rows
//! chosen (G773, G785): aggregations, counts, lists, `ISFILTERED`, `SELECTEDVALUE`, measures, variables made
//! outside and columns of an outer row, over the tables that a fast path makes a filter of. Random queries, by a
//! draw of their own.

use super::*;

/// A value read in the filter context, by a body or a condition over the rows of `Sales`; `a` and `b` are
/// variables made outside.
fn of_context(r: &mut Draw) -> String {
    match r.below(16) {
        0..=2 => format!(
            "{}({})",
            r.pick(&["MAX", "MIN", "SUM", "AVERAGE", "COUNT", "DISTINCTCOUNT"]),
            r.pick(NUMBER_COLUMNS)
        ),
        3 => "COUNTROWS(Sales)".into(),
        4 => format!(
            "COUNTROWS(VALUES({}))",
            r.pick(&["Sales[Tag]", "Sales[Qty]", "Prod[Name]", "Cal[Month]"])
        ),
        5 => format!(
            "IF({}({}), 1, 3)",
            r.pick(&["ISFILTERED", "ISCROSSFILTERED", "HASONEVALUE", "ISINSCOPE"]),
            r.pick(&[
                "Sales[Qty]",
                "Sales[Tag]",
                "Sales[Prod]",
                "Prod[Name]",
                "Cal[Year]"
            ])
        ),
        6 | 7 => format!(
            "SELECTEDVALUE({}, -1)",
            r.pick(&[
                "Sales[Qty]",
                "Sales[Weight]",
                "Prod[Id]",
                "Cat[Rank]",
                "Cal[Month]"
            ])
        ),
        8 => r
            .pick(&["[Units]", "[Lines]", "[Some]", "[Share]", "[Held]"])
            .to_string(),
        9 => r
            .pick(&[
                "CALCULATE(MAX(Sales[Qty]))",
                "CALCULATE(COUNTROWS(Sales), ALL(Sales[Qty]))",
                "CALCULATE(MAX(Sales[Qty]), ALLSELECTED(Sales))",
            ])
            .to_string(),
        10 => r
            .pick(&[
                "COUNTROWS(Prod)",
                "COUNTROWS(Cat)",
                "MAX(Prod[Price])",
                "MAX(Cal[Month])",
                "COUNTROWS(RELATEDTABLE(Stock))",
            ])
            .to_string(),
        11 => format!(
            "{}(Sales, {})",
            r.pick(&["SUMX", "MAXX", "COUNTX"]),
            r.pick(&["Sales[Qty]", "Sales[Qty] * 2", "Sales[Weight]"])
        ),
        12 => "IF(ISEMPTY(FILTER(Sales, Sales[Qty] > 3)), 0, 2)".into(),
        13 => "b".into(),
        _ => "a".into(),
    }
}

/// A condition on a row of `Sales`: of the row alone, or beside a value of the context.
fn of_row(r: &mut Draw) -> Part {
    let op = *r.pick(COMPARE);
    match r.below(6) {
        0 => Part::leaf(Kind::RowTest, format!("Sales[Qty] {op} {}", of_context(r))),
        1 => Part::leaf(
            Kind::RowTest,
            format!("Sales[Tag] <> \"x\" && {} {op} Sales[Weight]", of_context(r)),
        ),
        2 | 3 => Part::leaf(Kind::RowTest, format!("Sales[Qty] {op} {}", literal(r))),
        _ => row_test(r, 1),
    }
}

/// The body of an iterator over rows of `Sales`.
fn body(r: &mut Draw) -> Part {
    let (x, own) = (of_context(r), row_number(r, 1));
    let pattern = match r.below(8) {
        0 | 1 => x,
        2 | 3 => format!("$ * {x}"),
        4 => format!("VAR q = $ RETURN q * {x}"),
        5 => format!("IF($ > {x}, 1, {})", of_context(r)),
        6 => format!("($ - {x})"),
        _ => format!("VAR m = {x} RETURN m * $"),
    };
    match pattern.contains('$') {
        true => Part::new(Kind::RowNumber, &pattern, vec![atom(own)]),
        false => Part::leaf(Kind::RowNumber, pattern),
    }
}

/// Rows of `Sales`, chosen in the ways that a fast path makes a filter of.
fn rows(r: &mut Draw) -> Part {
    let part = |t: &str, of: Vec<Part>| Part::new(Kind::Fixed, t, of);
    match r.below(16) {
        0..=3 => part("FILTER(Sales, $)", vec![of_row(r)]),
        4 => part("FILTER(FILTER(Sales, $), $)", vec![of_row(r), of_row(r)]),
        5 => part("FILTER(ALL(Sales), $)", vec![of_row(r)]),
        6 => part("FILTER(ALLSELECTED(Sales), $)", vec![of_row(r)]),
        7 => part("CALCULATETABLE(Sales, $)", vec![filter(r, 0)]),
        8 => part(
            "FILTER(CALCULATETABLE(Sales, $), $)",
            vec![filter(r, 0), of_row(r)],
        ),
        9 => part("RELATEDTABLE(Sales)", vec![]),
        10 => part("FILTER(RELATEDTABLE(Sales), $)", vec![of_row(r)]),
        11 => {
            let (n, way) = (1 + r.below(4), *r.pick(&["ASC", "DESC"]));
            let by = *r.pick(&["Sales[Qty]", "Sales[Date]", "Sales[Weight]"]);
            part(&format!("TOPN({n}, Sales, {by}, {way})"), vec![])
        }
        12 => {
            let (n, way) = (1 + r.below(4), *r.pick(&["ASC", "DESC"]));
            let by = *r.pick(&["Sales[Qty]", "Sales[Date]"]);
            part(
                &format!("TOPN({n}, FILTER(Sales, $), {by}, {way})"),
                vec![of_row(r)],
            )
        }
        13 => part(
            "CALCULATETABLE(FILTER(Sales, $), $)",
            vec![of_row(r), filter(r, 0)],
        ),
        14 => part("CALCULATETABLE(Sales, $, $)", vec![filter(r, 0), filter(r, 0)]),
        _ => part("Sales", vec![]),
    }
}

/// An iterator over members, their column in the body and the condition.
fn over_members(r: &mut Draw) -> String {
    let c = *r.pick(&["Sales[Qty]", "Prod[Id]", "Cat[Rank]", "Cal[Month]", "Prod[Price]"]);
    let op = *r.pick(COMPARE);
    let t = match r.below(5) {
        0 => format!("VALUES({c})"),
        1 => format!("FILTER(VALUES({c}), {c} {op} {})", of_context(r)),
        2 => format!("FILTER(ALL({c}), {c} {op} {})", of_context(r)),
        3 => format!("TOPN(2, VALUES({c}), {c}, DESC)"),
        _ => format!("FILTER(VALUES({c}), [Units] {op} {})", literal(r)),
    };
    let f = *r.pick(&["SUMX", "MAXX", "MINX", "COUNTX", "AVERAGEX"]);
    match r.below(3) {
        0 => format!("{f}({t}, {})", of_context(r)),
        1 => format!("{f}({t}, {c} * {})", of_context(r)),
        _ => format!("COUNTROWS(FILTER({t}, {c} {op} {}))", of_context(r)),
    }
}

/// An iterator over the rows of a dimension, chosen under other filters than those its body reads: they reach the
/// facts, which the row alone does not fix.
fn over_a_dimension(r: &mut Draw) -> Part {
    let (t, c) = *r.pick(&[
        ("Prod", "Prod[Id]"),
        ("Prod", "Prod[Price]"),
        ("Cat", "Cat[Rank]"),
        ("Cal", "Cal[Month]"),
    ]);
    let other = r
        .pick(&[
            "ALL(Cal)",
            "Cal[Year] = 2021",
            "Sales[Qty] > 1",
            "KEEPFILTERS(Sales[Qty] > 1)",
            "ALL(Prod)",
            "ALL(Sales)",
            "USERELATIONSHIP(Sales[Ship], Cal[Date])",
            "VALUES(Sales[Tag])",
        ])
        .to_string();
    let other = if r.chance(70) { other } else { filter(r, 0).text() };
    let op = *r.pick(COMPARE);
    let rows = match r.below(6) {
        0 | 1 => format!("CALCULATETABLE({t}, {other})"),
        2 => format!("FILTER(CALCULATETABLE({t}, {other}), {c} {op} {})", literal(r)),
        3 => format!("TOPN(2, CALCULATETABLE({t}, {other}), {c}, DESC)"),
        4 => format!("FILTER({t}, {c} {op} {})", of_context(r)),
        _ => format!("RELATEDTABLE({t})"),
    };
    let f = *r.pick(&["SUMX", "SUMX", "MAXX", "MINX", "COUNTX", "AVERAGEX"]);
    // (often a measure: the row is a filter there)
    let x = match r.chance(60) {
        true => r
            .pick(&[
                "[Units]",
                "[Lines]",
                "CALCULATE(SUM(Sales[Qty]))",
                "COUNTROWS(RELATEDTABLE(Sales))",
            ])
            .to_string(),
        false => of_context(r),
    };
    let one = match r.below(4) {
        0 => format!("COUNTROWS(FILTER({rows}, {x} {op} {}))", literal(r)),
        1 => format!("{f}({rows}, {c} * {x})"),
        _ => format!("{f}({rows}, {x})"),
    };
    // (in the rows of another table, whose filters those of the table choose without)
    let outer = *r.pick(&["Cal[Month]", "Cal[Year]", "Sales[Tag]", "Cat[Rank]"]);
    Part::leaf(
        Kind::Number,
        match r.chance(60) {
            true => format!("SUMX(VALUES({outer}), {one})"),
            false => one,
        },
    )
}

/// A number made of an iterator whose body, or whose condition, reads the context.
fn chosen(r: &mut Draw) -> Part {
    let part = |t: &str, of: Vec<Part>| Part::new(Kind::Number, t, of);
    let f = *r.pick(&["SUMX", "SUMX", "MAXX", "MINX", "COUNTX", "AVERAGEX"]);
    let one = match r.below(21) {
        // over the days of a period, which may lead to the same rows
        20 => {
            let days = format!(
                "DATESINPERIOD(Cal[Date], MAX(Cal[Date]), -{}, DAY)",
                3 + r.below(60)
            );
            let m = if r.many { "[Aims]" } else { "[Held]" };
            Part::leaf(
                Kind::Number,
                match r.below(3) {
                    0 => format!("{f}({days}, {m})"),
                    _ => format!("CALCULATE({m}, {days})"),
                },
            )
        }
        // the rows by a variable, read where it is made or under other filters
        15 => part(&format!("(VAR s = $ RETURN {f}(s, $))"), vec![rows(r), body(r)]),
        16 => part(
            &format!("(VAR s = $ RETURN CALCULATE({f}(s, $), $))"),
            vec![rows(r), body(r), filter(r, 0)],
        ),
        17 => part(
            &format!("(VAR s = $ RETURN DIVIDE({f}(FILTER(s, $), $), COUNTROWS(s)))"),
            vec![rows(r), of_row(r), body(r)],
        ),
        12..=14 | 18 | 19 => over_a_dimension(r),
        0..=5 => part(&format!("{f}($, $)"), vec![rows(r), body(r)]),
        6 => part("COUNTROWS($)", vec![rows(r)]),
        7 => {
            let op = *r.pick(COMPARE);
            part(
                &format!("COUNTROWS(FILTER($, $ {op} {}))", of_context(r)),
                vec![rows(r), body(r)],
            )
        }
        8 => {
            let of = *r.pick(&["[Units]", "MAX(Sales[Qty])", "SELECTEDVALUE(Sales[Qty], -1)"]);
            part(&format!("CALCULATE({of} + a, $)"), vec![rows(r)])
        }
        _ => Part::leaf(Kind::Number, over_members(r)),
    };
    // the variables outside, sometimes of an outer row
    let (a, b) = (of_context(r), of_context(r));
    let clean = |x: String| match x.as_str() {
        "a" | "b" => "[Lines]".to_string(),
        _ => x,
    };
    let (a, b) = (clean(a), clean(b));
    match r.below(8) {
        6 | 7 => {
            let c = *r.pick(&["Prod[Id]", "Cat[Rank]", "Sales[Tag]", "Cal[Month]"]);
            part(
                &format!("(VAR a = {a} VAR b = {b} RETURN SUMX(VALUES({c}), $))"),
                vec![one],
            )
        }
        0 => {
            let c = *r.pick(&["Prod[Id]", "Cat[Rank]", "Sales[Qty]", "Cal[Month]"]);
            let g = *r.pick(&["SUMX", "MAXX"]);
            part(
                &format!("{g}(VALUES({c}), VAR a = {c} VAR b = {b} RETURN $)"),
                vec![one],
            )
        }
        1 => {
            let c = *r.pick(&["Prod[Id]", "Cat[Rank]", "Sales[Tag]"]);
            part(
                &format!("SUMX(VALUES({c}), CALCULATE(VAR a = {a} VAR b = {b} RETURN $))"),
                vec![one],
            )
        }
        2 => part(
            &format!("CALCULATE(VAR a = {a} VAR b = {b} RETURN $, $)"),
            vec![one, filter(r, 0)],
        ),
        3 => part(
            &format!("(VAR a = {a} VAR b = {b} RETURN CALCULATE($, $))"),
            vec![one, filter(r, 0)],
        ),
        _ => part(&format!("(VAR a = {a} VAR b = {b} RETURN $)"), vec![one]),
    }
}

/// A query of such numbers, by one column or two.
fn query_of_bodies(r: &mut Draw) -> Part {
    let mut by = vec![r.group()];
    if r.chance(35) {
        let more = *r.pick(&["Sales[Tag]", "Cat[Name]", "Cal[Year]"]);
        if !by.contains(&more) {
            by.push(more);
        }
    }
    let first = by[0];
    let by = by.join(", ");
    let values = Part::list(
        1,
        (0..1 + r.below(2) as usize).map(|i| item(i, chosen(r))).collect(),
    );
    match r.below(9) {
        // the first rows by a value, those of a visual with its grand total, those a value keeps
        6 => Part::new(
            Kind::Query,
            &format!(
                "EVALUATE TOPN(4, SUMMARIZECOLUMNS({by}, $), [v0], {}, {first}, ASC) ORDER BY [v0], {by}",
                r.pick(&["ASC", "DESC"])
            ),
            vec![values],
        ),
        7 => Part::new(
            Kind::Query,
            &format!(
                "DEFINE VAR core = SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(ROLLUPGROUP({by}), \"sub\"), $) \
                 EVALUATE TOPN(6, core, [sub], {}, {first}, {}) ORDER BY [sub], {by}",
                r.pick(&["ASC", "DESC"]),
                r.pick(&["ASC", "DESC"])
            ),
            vec![values],
        ),
        8 => Part::new(
            Kind::Query,
            &format!(
                "EVALUATE FILTER(SUMMARIZECOLUMNS({by}, $), [v0] {} {}) ORDER BY {by}",
                r.pick(COMPARE),
                literal(r)
            ),
            vec![values],
        ),
        0 => Part::new(
            Kind::Query,
            &format!("EVALUATE ADDCOLUMNS(VALUES({first}), $) ORDER BY {first}"),
            vec![values],
        ),
        1 => Part::new(
            Kind::Query,
            &format!("EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS({by}, $), $) ORDER BY {by}"),
            vec![values, filter(r, 0)],
        ),
        2 => Part::new(
            Kind::Query,
            &format!(
                "EVALUATE SUMMARIZECOLUMNS({by}, FILTER(ALL(Sales[Qty]), Sales[Qty] {} {}), $) ORDER BY {by}",
                r.pick(COMPARE),
                literal(r)
            ),
            vec![values],
        ),
        3 => Part::new(
            Kind::Query,
            &format!(
                "EVALUATE TOPN(5, SUMMARIZECOLUMNS({by}, $), {first}, {}) ORDER BY {by}",
                r.pick(&["ASC", "DESC"])
            ),
            vec![values],
        ),
        _ => Part::new(
            Kind::Query,
            &format!("EVALUATE SUMMARIZECOLUMNS({by}, $) ORDER BY {by}"),
            vec![values],
        ),
    }
}

/// What a body or a condition reads of the filter context is what the cell shows.
#[test]
fn a_body_over_chosen_rows_reads_the_context_of_the_cell() {
    compare_drawn(query_of_bodies);
}

/// Two products, sold in two months, one of them twice in January.
fn two_months() -> Few {
    let mut d = Few::new();
    d.row("Cat", &[("Key", text("k")), ("Name", text("c"))]);
    for (id, price) in [(1, 10_000), (2, 30_000)] {
        let cells = [
            ("Id", CellValue::Int(id)),
            ("Cat", text("k")),
            ("Price", CellValue::Decimal(price)),
        ];
        d.row("Prod", &cells);
    }
    for (month, day) in [(1, 44_197.0), (2, 44_228.0)] {
        let cells = [
            ("Date", CellValue::DateTime(day)),
            ("Month", CellValue::Int(month)),
            ("Year", CellValue::Int(2021)),
        ];
        d.row("Cal", &cells);
    }
    for (id, day, qty) in [
        (1, 44_197.0, 1),
        (1, 44_197.0, 4),
        (2, 44_197.0, 5),
        (1, 44_228.0, 7),
    ] {
        let cells = [
            ("Prod", CellValue::Int(id)),
            ("Date", CellValue::DateTime(day)),
            ("Ship", CellValue::DateTime(day)),
            ("Qty", CellValue::Int(qty)),
        ];
        d.row("Sales", &cells);
    }
    d
}

/// `CALCULATETABLE` chooses the rows iterated under filters of its own; a measure in the body is evaluated under
/// those around it, and the row's. The filters were on the measure too, where the row says nothing of
/// their columns: the sales of every month, once for each month.
#[test]
fn a_measure_of_rows_chosen_under_other_filters_is_not_under_them() {
    let mut s = session(&two_months().0);
    for (each, want) in [
        // (1 + 4 + 5 in January, 7 in February: 17, and not twice 17)
        ("SUMX(CALCULATETABLE(Prod, ALL(Cal)), [Units])", 17),
        ("SUMX(CALCULATETABLE(Prod, Cal[Month] = 1), [Units])", 17),
        ("SUMX(CALCULATETABLE(Prod, Sales[Qty] > 4), [Units])", 17),
        (
            "SUMX(CALCULATETABLE(Prod, Sales[Qty] > 4), CALCULATE(SUM(Sales[Qty])))",
            17,
        ),
        (
            "SUMX(CALCULATETABLE(Prod, ALL(Cal)), COUNTROWS(RELATEDTABLE(Sales)))",
            4,
        ),
        (
            "SUMX(FILTER(CALCULATETABLE(Prod, ALL(Cal)), Prod[Price] > 1), [Units])",
            5,
        ),
        (
            "SUMX(TOPN(1, CALCULATETABLE(Prod, ALL(Cal)), Prod[Id], DESC), [Units])",
            5,
        ),
        // (a sale fixes its product and its day: the same with these filters around the measure or not)
        ("SUMX(CALCULATETABLE(Sales, ALL(Cal)), [Units])", 34),
        ("SUMX(CALCULATETABLE(Prod, Prod[Price] > 1), [Units])", 5),
    ] {
        let q = format!("EVALUATE SUMMARIZECOLUMNS(Cat[Name], \"v\", SUMX(VALUES(Cal[Month]), {each}))");
        assert_eq!(
            all_ways(&mut s, &q),
            [json!({"Cat[Name]": "c", "[v]": want})],
            "{each}"
        );
    }
}

/// A Currency column without a value makes Currency of the number it is added to, as one with values does: an
/// average of such amounts has four decimals.
#[test]
fn a_currency_column_of_blanks_makes_amounts() {
    let mut d = Few::new();
    d.row("Prod", &[("Id", CellValue::Int(1))]);
    for qty in [1, 2, 2].repeat(8) {
        d.row(
            "Sales",
            &[("Prod", CellValue::Int(1)), ("Qty", CellValue::Int(qty))],
        );
    }
    let mut s = session(&d.0);
    let mut value = |e: &str| all_ways(&mut s, &format!("EVALUATE ROW(\"v\", {e})"))[0]["[v]"].clone();
    // (5 / 3 and 10 / 3)
    let price = "RELATED(Prod[Price])";
    assert_eq!(
        value(&format!(
            "AVERAGEX(Sales, ({price} + Sales[Qty]) * COUNTROWS(Prod))"
        )),
        1.6667
    );
    assert_eq!(
        value(&format!(
            "AVERAGEX(Sales, (Sales[Qty] - {price}) * MAX(Sales[Qty]))"
        )),
        3.3333
    );
    assert_eq!(value("AVERAGEX(Sales, Sales[Qty] * COUNTROWS(Prod))"), 5.0 / 3.0);
}

/// A sale's product without a row in the table joined one-to-one is under its blank row, in a table of columns
/// alone filtered by a measure too, beside a column of the sales (G785).
#[test]
fn a_filtered_list_of_two_columns_keeps_the_blank_row_of_a_partner() {
    let mut d = Few::new();
    for (k, qty) in [(1, 3), (2, 9), (3, 1)] {
        d.row(
            "Prod",
            &[("Id", CellValue::Int(k)), ("Name", text(format!("p{k}")))],
        );
        d.row(
            "Sales",
            &[("Prod", CellValue::Int(k)), ("Qty", CellValue::Int(qty))],
        );
    }
    d.row("Info", &[("Id", CellValue::Int(1)), ("Grade", CellValue::Int(5))]);
    let mut s = Session::new();
    for (id, p) in steps(&d.0, false) {
        run(&mut s, id, p);
    }
    run(&mut s, "report.new", json!({}));
    let page = json!(s.report.as_ref().map(|r| r.pages[0].name.clone()));
    let table = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
                       "fields": [{"role": "Values", "field": "Info[Grade]"}, {"role": "Values", "field": "Sales[Prod]"}]});
    let v = run(&mut s, "visual.add", table)["visual"].clone();
    for mut filter in [
        json!({"field": "Prod[Name]", "in": ["p1", "p2"]}),
        json!({"field": "[Units]", "op": ">", "value": 2}),
    ] {
        filter["page"] = page.clone();
        filter["visual"] = v.clone();
        run(&mut s, "visual.filter", filter);
    }
    inject(&s, &d.0);
    for (storage, by_row) in [(false, false), (true, false), (true, true)] {
        fresh(&mut s);
        super::super::set_storage_engine(storage);
        super::super::super::set_row_by_row_first(by_row);
        let got = run(&mut s, "visual.rows", json!({"page": page, "visual": v}));
        super::super::set_storage_engine(true);
        super::super::super::set_row_by_row_first(false);
        assert_eq!(
            got["data"]["rows"],
            json!([[null, 2], [5, 1]]),
            "storage {storage} by row {by_row}"
        );
    }
}

/// A product without a row in the table joined one-to-one gives that table a blank row, which gives `Prod` one,
/// which gives `Cat` one, the next of the snowflake: `VALUES` counts it, and a grouping by a column of each has a
/// row of blanks (G735), in the order the tables are asked in or another. The count of the products, rows of the
/// table alone, is blank there.
#[test]
fn a_grouping_by_two_dimensions_lists_the_blank_row_values_counts() {
    let mut d = Few::new();
    d.row("Cat", &[("Key", text("k")), ("Rank", CellValue::Int(1))]);
    for (k, name) in [(1, "p"), (2, "q")] {
        let cells = [
            ("Id", CellValue::Int(k)),
            ("Cat", text("k")),
            ("Name", text(name)),
        ];
        d.row("Prod", &cells);
    }
    d.row("Info", &[("Id", CellValue::Int(1)), ("Grade", CellValue::Int(5))]);
    let own = |rank: Value, name: Value, n: Value| json!({"Cat[Rank]": rank, "Prod[Name]": name, "[v]": 1, "[n]": n});
    let want = [
        own(json!(null), json!(null), json!(null)),
        own(json!(1), json!("p"), json!(1)),
        own(json!(1), json!("q"), json!(1)),
    ];
    for by in ["Cat[Rank], Prod[Name]", "Prod[Name], Cat[Rank]"] {
        let mut s = session(&d.0);
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS({by}, \"v\", COUNTROWS(VALUES(Prod[Name])), \"n\", COUNTROWS(Prod)) \
             ORDER BY Cat[Rank], Prod[Name]"
        );
        assert_eq!(all_ways(&mut s, &q), want, "{by}");
    }
}

/// A budget by month is related many-to-many to the months of the calendar: each of its rows comes from every day of
/// the month. The budget of a moving week holds it once; the sums of the days, one for each of them. An
/// iterator over the days reads it on each.
#[test]
fn a_moving_period_adds_a_row_of_several_days_once() {
    let mut d = Few::new();
    d.0.many = Some(false);
    for day in 0..5 {
        let cells = [
            ("Date", CellValue::DateTime(44_228.0 + f64::from(day))),
            ("Month", CellValue::Int(2)),
            ("Year", CellValue::Int(2021)),
        ];
        d.row("Cal", &cells);
    }
    d.row(
        "Plans",
        &[("Month", CellValue::Int(2)), ("Aim", CellValue::Int(10))],
    );
    let mut s = session(&d.0);
    let days = "DATESINPERIOD(Cal[Date], MAX(Cal[Date]), -3, DAY)";
    let q = format!(
        "EVALUATE SUMMARIZECOLUMNS(Cal[Date], \"v\", CALCULATE([Aims], {days}), \"n\", SUMX({days}, [Aims])) \
         ORDER BY Cal[Date]"
    );
    let rows = all_ways(&mut s, &q);
    let of = |name: &str| rows.iter().map(|r| r[name].clone()).collect::<Vec<_>>();
    assert_eq!(of("[v]"), [10, 10, 10, 10, 10]);
    assert_eq!(of("[n]"), [10, 20, 30, 30, 30]);
}

/// A table without a key, related many-to-many, as a filter: what it keeps is kept beside the group a cell is of. Where it
/// filtered the sales and they not it, each tag had the sales of all the tags of the teams.
#[test]
fn a_table_related_many_to_many_as_a_filter_keeps_the_group() {
    for both in [false, true] {
        let mut d = Few::new();
        d.0.many = Some(both);
        // (two teams that are the same: the table has no key)
        for tag in ["x", "x", "ab"] {
            d.row("Team", &[("Tag", text(tag)), ("Size", CellValue::Int(3))]);
        }
        for (tag, qty) in [("x", 1), ("x", 2), ("ab", 1), ("zz", 1)] {
            d.row("Sales", &[("Tag", text(tag)), ("Qty", CellValue::Int(qty))]);
        }
        let mut s = session(&d.0);
        let mut each = |q: &str| {
            let plan = super::super::batch::by_plan(|| evaluate(&mut s, q, true))
                .0
                .unwrap();
            assert_eq!(rows_of(&plan), all_ways(&mut s, q), "{q}, both {both}");
            rows_of(&plan).to_vec()
        };
        for team in ["Team", "FILTER(Team, Team[Size] = 3)"] {
            let q = format!(
                "EVALUATE ADDCOLUMNS(VALUES(Sales[Tag]), \"n\", CALCULATE(COUNTROWS(Sales), {team})) ORDER BY Sales[Tag]"
            );
            let row = |tag: &str, n: Value| json!({"Sales[Tag]": tag, "[n]": n});
            let want = [row("ab", json!(1)), row("x", json!(2)), row("zz", json!(null))];
            assert_eq!(each(&q), want, "{team}, both {both}");
            let q = format!(
                "EVALUATE ADDCOLUMNS(VALUES(Sales[Qty]), \"n\", CALCULATE(COUNTROWS(Sales), {team})) ORDER BY Sales[Qty]"
            );
            let row = |qty: i64, n: i64| json!({"Sales[Qty]": qty, "[n]": n});
            assert_eq!(each(&q), [row(1, 2), row(2, 1)], "{team}, both {both}");
        }
    }
}

/// A sum of whole numbers past the greatest of 64 bits is a decimal number; read by each row of an iterator, it was
/// taken for that greatest one when it was the next, 2^63.
#[test]
fn a_whole_sum_of_two_to_the_63_stays_a_decimal_number_in_a_body() {
    let mut d = Few::new();
    for weight in [2.0, 3.0] {
        let cells = [
            ("Qty", CellValue::Int(1 << 62)),
            ("Weight", CellValue::Real(weight)),
        ];
        d.row("Sales", &cells);
    }
    for _ in 0..12 {
        d.row(
            "Sales",
            &[("Qty", CellValue::Int(0)), ("Weight", CellValue::Real(1.0))],
        );
    }
    let mut s = session(&d.0);
    let q = "EVALUATE ROW(\"v\", SUMX(FILTER(Sales, Sales[Weight] = 2), SUMX(Sales, Sales[Qty] * 1)))";
    assert_eq!(all_ways(&mut s, q), [json!({"[v]": 9_223_372_036_854_775_808.0})]);
}

/// `IF` of a decimal and a whole number gives decimal numbers, whichever it takes
/// (<https://learn.microsoft.com/dax/if-function-dax>), and so do `MIN` and `MAX` of it: a decimal number without a
/// fraction passed for a whole one there, beside a whole number past what a double holds.
#[test]
fn the_greatest_of_a_whole_number_and_a_decimal_branch_is_decimal() {
    let mut d = Few::new();
    let id = 1_234_567_890_123_456_781i64;
    d.row(
        "Sales",
        &[("Qty", CellValue::Int(id)), ("Weight", CellValue::Real(2.0))],
    );
    let mut s = session(&d.0);
    let q = "EVALUATE ROW(\"v\", MAX([Units], IF([Lines] > 0, SUM(Sales[Weight]), [Units])), \
             \"w\", MAX([Units], IF([Lines] > 0, [Lines], [Units])))";
    assert_eq!(all_ways(&mut s, q), [json!({"[v]": id as f64, "[w]": id})]);
}

/// Sales that filter the products both ways leave a stock one way to the calendar: through the products sold, on
/// several days. A window of these days holds each row of the stock once (G760).
#[test]
fn a_window_adds_a_stock_of_products_sold_on_several_days_once() {
    let mut d = Few::new();
    d.0.both = true;
    let date = |k: u32| ("Date", CellValue::DateTime(44_240.0 + f64::from(k)));
    d.row("Prod", &[("Id", CellValue::Int(1))]);
    for k in 0..4 {
        d.row("Cal", &[date(k), ("Month", CellValue::Int(2))]);
        d.row(
            "Sales",
            &[date(k), ("Prod", CellValue::Int(1)), ("Qty", CellValue::Int(1))],
        );
    }
    d.row(
        "Stock",
        &[date(0), ("Prod", CellValue::Int(1)), ("Level", CellValue::Int(5))],
    );
    let mut s = session(&d.0);
    for days in [
        "DATESINPERIOD(Cal[Date], MAX(Cal[Date]), -3, DAY)",
        "DATESBETWEEN(Cal[Date], BLANK(), MAX(Cal[Date]))",
        "DATESINPERIOD(Cal[Date], MAX(Cal[Date]), -1, MONTH)",
        "FILTER(ALL(Cal[Date]), Cal[Date] <= MAX(Cal[Date]))",
    ] {
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(Cal[Date], \"v\", CALCULATE([Held], {days})) ORDER BY Cal[Date]"
        );
        let rows = all_ways(&mut s, &q);
        // (a blank day beside them where the window has no start)
        let once = rows.iter().all(|r| r["[v]"] == 5);
        assert!(once && rows.len() >= 4, "{days}: {rows:?}");
    }
}

/// Under a role that keeps some years, the row of the facts without a day is hidden, and nothing tells it: a sale shipped
/// after the calendar was once in a running total by the day of shipping (found by the draw of
/// `preview_eval_same_outside_tests.rs`, seed 1603305996). There is none under the role, by any way, as in Power BI Desktop
/// 2.161.851.0: `USERELATIONSHIP` towards the calendar is refused (G742).
#[test]
fn a_running_total_tells_no_day_a_role_hides() {
    let mut d = Few::new();
    let date = |k: u32| CellValue::DateTime(44_290.0 + f64::from(k));
    for k in 0..3 {
        d.row(
            "Cal",
            &[
                ("Date", date(k)),
                ("Year", CellValue::Int(2021)),
                ("Month", CellValue::Int(4)),
            ],
        );
    }
    for (ship, n) in [(1, 10), (20, 500)] {
        d.row(
            "Sales",
            &[
                ("Date", date(1)),
                ("Ship", date(ship)),
                ("Qty", CellValue::Int(n)),
            ],
        );
    }
    d.0.roles = vec![vec![("Cal", "Cal[Year] = 2021")]];
    let mut s = session(&d.0);
    let ship = "USERELATIONSHIP(Sales[Ship], Cal[Date])";
    for days in [
        "FILTER(ALL(Cal[Date]), Cal[Date] <= MAX(Cal[Date]))",
        "FILTER(ALL(Cal), Cal[Date] <= MAX(Cal[Date]))",
    ] {
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(Cal[Date], \"v\", CALCULATE([Units], {days}, {ship})) ORDER BY Cal[Date]"
        );
        view(&mut s, &d.0, true);
        for (way, got) in all_answers(&mut s, &q) {
            let refused = got.as_ref().is_err_and(|e| e.contains("USERELATIONSHIP"));
            assert!(refused, "{way}, {days}: {got:?}");
        }
        view(&mut s, &d.0, false);
        let rows = all_ways(&mut s, &q);
        assert_eq!(
            rows.last().map(|r| r["[v]"].clone()),
            Some(json!(510)),
            "{days}: {rows:?}"
        );
    }
}

/// A row of the calendar without a date is not that of the facts without a day: the first day with a stock of its month
/// is not looked for among the stocks of no month (found by the same draw, seed 1002328180).
#[test]
fn a_row_without_a_date_has_not_the_stocks_of_no_day() {
    let mut d = Few::new();
    d.0.calendar = Told::Numbered;
    for (name, ty) in [("Cal", "int64"), ("Sales", "int64"), ("Stock", "int64")] {
        let t = inside::table_of(&mut d.0, name);
        t.columns.push(Column {
            name: "Day",
            ty,
            values: Vec::new(),
        });
    }
    let at = |k: u32| ("Date", CellValue::DateTime(44_290.0 + f64::from(k)));
    let day = |k: i64| ("Day", CellValue::Int(k));
    d.row("Cal", &[day(1), ("Month", CellValue::Int(2))]);
    d.row("Cal", &[at(5), day(5), ("Month", CellValue::Int(3))]);
    d.row("Sales", &[day(1), ("Qty", CellValue::Int(1))]);
    d.row("Sales", &[day(5), ("Qty", CellValue::Int(1))]);
    d.row("Stock", &[day(9), ("Level", CellValue::Int(8))]);
    d.row("Stock", &[day(5), ("Level", CellValue::Int(8))]);
    let mut s = session(&d.0);
    let q = "EVALUATE SUMMARIZECOLUMNS(Cal[Month], \"v\", CALCULATE([Lines], FIRSTNONBLANK(Cal[Date], \
             CALCULATE(COUNTROWS(Stock))), Cal[Month] > 1)) ORDER BY Cal[Month]";
    let rows = all_ways(&mut s, q);
    assert!(rows.iter().all(|r| r["Cal[Month]"] != 2), "{rows:?}");
    assert!(rows.iter().any(|r| r["Cal[Month]"] == 3), "{rows:?}");
}

/// A condition compares each row with a value of the cell after another condition on a column: that value is the one of all the
/// rows of the cell, not of those that the first condition keeps. The answers are worked out by hand.
#[test]
fn a_value_of_the_cell_is_compared_under_the_filters_of_the_cell() {
    let mut d = Few::new();
    // the first day: weights 2, 11 and 28, amounts of -3 in all, 77 without the first row; the second: nothing kept
    for (day, amount, weight, tag) in [
        (44_200.0, -80, Some(2.0), Some("X")),
        (44_200.0, 164, Some(11.0), None),
        (44_201.0, 31, None, None),
        (44_200.0, -87, Some(28.0), None),
    ] {
        let cells = [
            ("Ship", CellValue::DateTime(day)),
            ("Amount", CellValue::Decimal(amount * 10_000)),
            ("Weight", weight.map_or(CellValue::Null, CellValue::Real)),
            ("Tag", tag.map_or(CellValue::Null, text)),
        ];
        d.row("Sales", &cells);
    }
    let mut s = session(&d.0);
    for (of, value) in [
        ("SUM(Sales[Amount]) < Sales[Weight]", 308.0),
        ("MIN(Sales[Weight]) < Sales[Weight]", 308.0),
        ("Sales[Weight] < SUM(Sales[Amount])", 0.0),
        ("Sales[Weight] >= COUNTROWS(Sales) * 9", 784.0),
    ] {
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(Sales[Ship], \"v\", MINX(FILTER(Sales, Sales[Tag] <> \"x\" && {of}), \
             Sales[Weight] * MAX(Sales[Weight])))"
        );
        let got = evaluate(&mut s, &q, true).unwrap();
        let rows = got["results"][0]["rows"].as_array().unwrap();
        let of_day = |day: &str| {
            let r = rows.iter().find(|r| r["Sales[Ship]"].to_string().contains(day));
            r.and_then(|r| r["[v]"].as_f64())
        };
        assert_eq!(of_day("2021-01-04"), Some(value).filter(|v| *v != 0.0), "{q}");
        let judged = evaluate(&mut s, &q, false);
        assert!(
            agree(&judged, &Ok(got.clone()), false, EXACT),
            "{q}: {}",
            shown(&judged)
        );
    }
}
