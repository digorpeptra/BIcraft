//! Periods under conditions on the other columns of the calendar, one within the other, before and after the
//! days are moved (G822): each way of making many cells at once gives the cells of the general evaluator.
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use super::*;

/// The day of the week of a date, from 1.
fn weekday(v: &CellValue) -> CellValue {
    match v {
        CellValue::DateTime(x) => CellValue::Int((x.floor() as i64).rem_euclid(7) + 1),
        _ => CellValue::Null,
    }
}

/// The day of a date as a whole number.
fn numbered(v: &CellValue) -> CellValue {
    match v {
        CellValue::DateTime(x) => CellValue::Int(x.floor() as i64),
        _ => CellValue::Null,
    }
}

fn table_of<'d>(d: &'d mut Data, name: &str) -> &'d mut Table {
    d.tables.iter_mut().find(|t| t.name == name).unwrap()
}

/// Keeps the rows of `t` that `keep` tells by their first column's value.
fn keep_rows(t: &mut Table, column: &str, mut keep: impl FnMut(&CellValue) -> bool) {
    let by = t.columns.iter().find(|c| c.name == column).unwrap();
    let kept: Vec<bool> = by.values.iter().map(&mut keep).collect();
    for c in &mut t.columns {
        let mut k = kept.iter();
        c.values.retain(|_| *k.next().unwrap());
    }
}

/// A calendar with days of the week, marked or not, with holes or not, and months without a sale.
fn calendars(r: &mut Rng, d: &mut Data) {
    let told = *r.pick(&[Told::Marked, Told::Related, Told::Numbered]);
    calendar_told(told, r, d);
}

/// [`calendars`] related by a number, with many dates on two rows or more, each of a week and a month of its own.
fn dates_on_two_rows(r: &mut Rng, d: &mut Data) {
    calendar_told(Told::Numbered, r, d);
    let cal = table_of(d, "Cal");
    let n = cal.rows();
    let dates = &mut cal.columns[0].values;
    for k in 1..n {
        if r.chance(40) {
            dates[k] = dates[k - 1].clone();
        }
    }
}

fn calendar_told(told: Told, r: &mut Rng, d: &mut Data) {
    d.calendar = told;
    let first = match table_of(d, "Cal").columns[0].values.first() {
        Some(CellValue::DateTime(x)) => *x,
        _ => 0.0,
    };
    let day = |v: &CellValue| match v {
        CellValue::DateTime(x) => *x - first,
        _ => -1.0,
    };
    if r.chance(50) {
        let (from, n) = (r.below(90) as f64, 20.0 + r.below(40) as f64);
        keep_rows(table_of(d, "Sales"), "Date", |v| {
            !(from..from + n).contains(&day(v))
        });
    }
    if r.chance(30) {
        let (from, n) = (r.below(90) as f64, 1.0 + r.below(40) as f64);
        keep_rows(table_of(d, "Cal"), "Date", |v| {
            !(from..from + n).contains(&day(v))
        });
    }
    if r.chance(20) {
        keep_rows(table_of(d, "Cal"), "Date", |_| !r.chance(30));
    }
    let of = |t: &Table, f: fn(&CellValue) -> CellValue| -> Vec<CellValue> {
        let dates = t.columns.iter().find(|c| c.name == "Date").unwrap();
        dates.values.iter().map(f).collect()
    };
    let cal = table_of(d, "Cal");
    let values = of(cal, weekday);
    cal.columns.push(Column {
        name: "Week",
        ty: "int64",
        values,
    });
    if d.calendar == Told::Numbered {
        for t in ["Cal", "Sales", "Stock"] {
            let t = table_of(d, t);
            let values = of(t, numbered);
            t.columns.push(Column {
                name: "Day",
                ty: "int64",
                values,
            });
        }
        // two rows of the calendar for one date, or none
        if r.chance(30) {
            let cal = table_of(d, "Cal");
            let n = cal.rows();
            let dates = &mut cal.columns[0].values;
            for k in 1..n {
                if r.chance(10) {
                    dates[k] = dates[k - 1].clone();
                }
            }
        }
    }
}

/// A filter on the calendar's other columns, or on all of them.
fn condition(r: &mut Rng) -> String {
    let n = 1 + r.below(7);
    r.pick::<&str>(&[
        "Cal[Month] > 2",
        "Cal[Month] > 2",
        "Cal[Month] <= #",
        "Cal[Month] = #",
        "Cal[Year] = 2021",
        "Cal[Year] <= 2020",
        "Cal[Week] = #",
        "Cal[Week] = #",
        "Cal[Week] < #",
        "KEEPFILTERS(Cal[Month] <> #)",
        "KEEPFILTERS(Cal[Week] <= #)",
        "KEEPFILTERS(FILTER(ALL(Cal[Date]), Cal[Date] > DATE(2021, 1, 9)))",
        "FILTER(ALL(Cal), Cal[Week] = #)",
        "FILTER(VALUES(Cal[Month]), Cal[Month] > 1)",
        "FILTER(ALL(Cal[Month]), Cal[Month] = MAX(Cal[Month]))",
        "FILTER(ALL(Cal[Week]), Cal[Week] <= MAX(Cal[Week]))",
        "FILTER(ALL(Cal[Year], Cal[Month]), Cal[Month] <= MAX(Cal[Month]))",
        "FILTER(ALL(Cal[Date]), Cal[Date] <= MAX(Cal[Date]))",
        "FILTER(ALL(Cal[Date]), Cal[Date] = MAX(Cal[Date]))",
        "FILTER(ALL(Cal), Cal[Date] <= MAX(Cal[Date]))",
        "FILTER(ALLSELECTED(Cal), Cal[Date] <= MAX(Cal[Date]))",
        "TREATAS({#, 2}, Cal[Month])",
        "VALUES(Cal[Month])",
        "VALUES(Cal[Week])",
        "VALUES(Cal[Date])",
        "ALL(Cal[Month])",
        "ALL(Cal[Week])",
        "ALL(Cal)",
        "ALLEXCEPT(Cal, Cal[Year])",
        "ALLEXCEPT(Cal, Cal[Week])",
        "Sales[Qty] > 0",
        "ALL(Prod)",
        "Prod[Price] > 1",
        "Cal[Date] >= DATE(2021, 2, 1)",
    ])
    .replace('#', &n.to_string())
}

/// A number under `depth` conditions and periods, one within the other.
fn within(r: &mut Draw, depth: u32) -> Part {
    use Kind::Number as K;
    if depth == 0 {
        let of = *r.pick(&[
            "[Units]",
            "[Units]",
            "[Lines]",
            "SUM(Sales[Amount])",
            "AVERAGE(Sales[Weight])",
            "MAX(Sales[Qty])",
            "DISTINCTCOUNT(Sales[Tag])",
            "STDEV.P(Sales[Qty])",
            "DIVIDE([Units], [Lines])",
            "COUNTROWS(Cal)",
            "SUM(Stock[Level])",
        ]);
        return Part::leaf(K, of);
    }
    let inner = |r: &mut Draw| vec![within(r, depth - 1)];
    match r.below(16) {
        0..=3 => Part::new(K, &format!("CALCULATE($, {})", condition(r)), inner(r)),
        4 => Part::new(
            K,
            &format!("CALCULATE($, {}, {})", condition(r), condition(r)),
            inner(r),
        ),
        5 | 6 => Part::new(K, &format!("CALCULATE($, {})", dates(r, 1)), inner(r)),
        7 => Part::new(
            K,
            &format!("CALCULATE($, {}, {})", dates(r, 1), condition(r)),
            inner(r),
        ),
        8 | 9 => {
            let of = *r.pick(&["TOTALYTD", "TOTALYTD", "TOTALQTD", "TOTALMTD"]);
            Part::new(K, &format!("{of}($, Cal[Date])"), inner(r))
        }
        10 => Part::new(K, &format!("TOTALYTD($, Cal[Date], {})", condition(r)), inner(r)),
        11 => {
            let (op, of) = (
                *r.pick(&["<=", "<", ">=", "="]),
                *r.pick(&["ALL(Cal[Date])", "ALL(Cal)"]),
            );
            Part::new(
                K,
                &format!(
                    "(VAR last = MAX(Cal[Date]) RETURN CALCULATE($, FILTER({of}, Cal[Date] {op} last)))"
                ),
                inner(r),
            )
        }
        12 => {
            let n = 1 + r.below(50);
            Part::new(
                K,
                &format!("CALCULATE($, DATESINPERIOD(Cal[Date], MAX(Cal[Date]), -{n}, DAY))"),
                inner(r),
            )
        }
        13 => {
            let up = *r.pick(&["OPENING", "CLOSING"]);
            let unit = *r.pick(&["MONTH", "QUARTER", "YEAR"]);
            Part::new(K, &format!("{up}BALANCE{unit}($, Cal[Date])"), inner(r))
        }
        14 => {
            let of = *r.pick(&["ALL(Cal[Month])", "ALL(Prod[Name])", "ALL(Cal[Week])"]);
            Part::new(K, &format!("RANKX({of}, $)"), inner(r))
        }
        _ => Part::new(K, "($ - $)", vec![within(r, 0), within(r, depth - 1)]),
    }
}

fn query_within(r: &mut Draw) -> Part {
    let mut by = vec![*r.pick(&[
        "Cal[Month]",
        "Cal[Month]",
        "Cal[Date]",
        "Cal[Year]",
        "Cal[Week]",
        "Sales[Tag]",
    ])];
    if r.chance(40) {
        let more = *r.pick(&["Prod[Name]", "Sales[Tag]", "Cal[Year]", "Cal[Week]", "Cal[Month]"]);
        if !by.contains(&more) {
            by.push(more);
        }
    }
    let by = by.join(", ");
    let slicer = *r.pick(&[
        "",
        "",
        "",
        "",
        "TREATAS({2021}, Cal[Year]), ",
        "TREATAS({1, 2, 4}, Cal[Week]), ",
        "TREATAS({2}, Cal[Month]), ",
        "FILTER(KEEPFILTERS(VALUES(Cal[Date])), Cal[Date] >= DATE(2021, 1, 20)), ",
    ]);
    let mut value = |k| {
        let depth = 2 + r.below(3) as u32;
        item(k, within(r, depth))
    };
    let values = Part::list(1, vec![value(0), value(1)]);
    let query = format!("EVALUATE SUMMARIZECOLUMNS({by}, {slicer}$) ORDER BY {by}");
    Part::new(Kind::Query, &query, vec![values])
}

/// Year to date, last year, moving periods, running totals and ranks under conditions on the month, the year or the
/// day of the week, one within the other.
#[test]
fn periods_within_conditions_on_other_columns_answer_as_the_general_evaluator() {
    use super::super::storage::cells::periods::period_hits;
    let before = period_hits();
    let compared = compare_drawn_over(
        &[82_200_000, 82_200_020, 82_200_041, 82_480_088],
        calendars,
        query_within,
    );
    let hits = period_hits() - before;
    println!("{hits} measures in one pass, over {compared} queries");
    // (a few queries alone may all be of data the path leaves)
    assert!(compared < 100 || hits * 4 > compared, "{hits} of {compared}");
}

/// A filter that keeps the rows of the calendar, or of products, by values of the cell.
fn condition_of_the_cell(r: &mut Draw) -> (String, String) {
    let op = *r.pick(&["<=", "<=", "<", ">=", ">", "=", "=="]);
    let last = *r.pick(&[
        "MAX(Cal[Date])",
        "MAX(Cal[Date])",
        "MIN(Cal[Date])",
        "SELECTEDVALUE(Cal[Date])",
        "CALCULATE(MAX(Sales[Date]), ALL(Prod))",
        "MAX(Cal[Date]) - 40",
        "EDATE(MAX(Cal[Date]), -2)",
        "EOMONTH(MAX(Cal[Date]), -1)",
    ]);
    let among = *r.pick(&[
        "ALL(Cal)",
        "ALL(Cal)",
        "ALL(Cal[Date])",
        "ALLSELECTED(Cal)",
        "ALLSELECTED(Cal[Date])",
    ]);
    match r.below(9) {
        0 => (
            "VAR none = 0 ".into(),
            format!("FILTER({among}, Cal[Date] {op} MAX(Cal[Date]))"),
        ),
        1 => (format!("VAR last = {last} "), format!("Cal[Date] {op} last")),
        2 => (
            format!("VAR last = {last} "),
            format!(
                "FILTER({among}, Cal[Date] <= last && Cal[Date] > last - {})",
                1 + r.below(70)
            ),
        ),
        3 => (
            format!("VAR last = {last} VAR y = MAX(Cal[Year]) "),
            format!(
                "FILTER({}, Cal[Year] = y && Cal[Date] {op} last)",
                r.pick(&["ALL(Cal)", "ALLSELECTED(Cal)"])
            ),
        ),
        4 => (
            "VAR y = SELECTEDVALUE(Cal[Year]) VAR m = SELECTEDVALUE(Cal[Month]) ".into(),
            format!(
                "FILTER(ALL(Cal), Cal[Year] = y - {} && Cal[Month] {op} m)",
                r.below(2)
            ),
        ),
        5 => (
            "VAR m = MAX(Cal[Month]) ".into(),
            format!(
                "FILTER({}, Cal[Month] {op} m)",
                r.pick(&["ALL(Cal)", "ALL(Cal[Month])", "ALL(Cal[Year], Cal[Month])"])
            ),
        ),
        6 => (
            "VAR p = MAX(Prod[Price]) ".into(),
            format!(
                "FILTER({}, Prod[Price] {op} p)",
                r.pick(&["ALL(Prod)", "ALL(Prod[Price])", "ALLSELECTED(Prod)"])
            ),
        ),
        _ => (
            format!("VAR last = {last} "),
            format!("FILTER({among}, last {op} Cal[Date])"),
        ),
    }
}

/// A measure over the rows a condition keeps by values of the cell: a running total, a share of the end, what is
/// left of it, a year before.
fn upto(r: &mut Draw) -> String {
    let of = *r.pick(&[
        "[Units]",
        "[Lines]",
        "SUM(Sales[Amount])",
        "SUM(Sales[Weight])",
        "AVERAGE(Sales[Weight])",
        "MIN(Sales[Weight])",
        "MAX(Sales[Qty])",
        "DISTINCTCOUNT(Sales[Tag])",
        "STDEV.P(Sales[Qty])",
        "DIVIDE([Units], [Lines])",
        "([Units] - SUM(Sales[Amount]) * 2)",
        "COUNTROWS(Cal)",
        "SUM(Stock[Level])",
        "CALCULATE([Units], Cal[Year] = 2021)",
        "CALCULATE([Units], ALL(Cal[Date]))",
        "CALCULATE([Units], ALL(Prod))",
        "TOTALYTD([Units], Cal[Date])",
    ]);
    let (vars, filter) = condition_of_the_cell(r);
    let more = *r.pick(&[
        "",
        "",
        "",
        ", ALL(Prod)",
        ", Sales[Qty] > 0",
        ", Cal[Month] > 2",
        ", VALUES(Cal[Year])",
    ]);
    let kept = format!("CALCULATE({of}, {filter}{more})");
    let all = *r.pick(&["ALL(Cal)", "ALLSELECTED(Cal)", "ALLSELECTED()"]);
    // a running total read in another period, as a measure's own text is
    if r.chance(15) {
        let at = *r.pick(&[
            "PREVIOUSMONTH(Cal[Date])",
            "SAMEPERIODLASTYEAR(Cal[Date])",
            "DATEADD(Cal[Date], -1, MONTH)",
        ]);
        return format!("([Units] - CALCULATE({vars}RETURN {kept}, {at}))");
    }
    match r.below(6) {
        0 => format!("({vars}RETURN DIVIDE({kept}, CALCULATE({of}, {all})))"),
        1 => format!("({vars}RETURN IF([Lines] > 1, {kept}))"),
        2 => format!("({vars}VAR a = {kept} RETURN a - [Units])"),
        _ => format!("({vars}RETURN {kept})"),
    }
}

/// A rank among the members a condition keeps, or a count and a sum of those ahead (G240).
fn rank_among_kept(r: &mut Draw) -> String {
    let k = *r.pick(&[
        "Prod[Name]",
        "Prod[Id]",
        "Sales[Tag]",
        "Cal[Month]",
        "Cat[Name]",
        "Prod",
    ]);
    let of = *r.pick(&[
        "[Units]",
        "[Amt]",
        "CALCULATE(AVERAGE(Sales[Weight]) / 10, Sales[Qty] > 0)",
        "CALCULATE(AVERAGE(Sales[Weight]), ISBLANK(Sales[Tag]))",
        "DIVIDE([Units], [Lines])",
    ]);
    let all = *r.pick(&["ALL", "ALL", "ALLSELECTED"]);
    let kept = r
        .pick(&["NOT ISBLANK($)", "$ > 1", "[Lines] > 2", "$ <> 0 && [Lines] > 1"])
        .replace('$', of);
    let table = format!("FILTER({all}({k}), {kept})");
    let how = *r.pick(&["", ", , DESC, SKIP", ", , ASC, DENSE", ", , DESC, DENSE"]);
    let op = *r.pick(&[">", ">=", "<", "<="]);
    let sum = *r.pick(&[
        "[Units]",
        "SUM(Sales[Weight])",
        "CALCULATE(SUM(Sales[Weight]))",
        "[Amt]",
        "[Lines]",
    ]);
    let more = *r.pick(&["", "", " && [Lines] > 1"]);
    match r.below(8) {
        4 => format!("(VAR me = {of} RETURN SUMX(FILTER({all}({k}), {of} {op} me{more}), {sum}))"),
        5 => format!("(VAR me = {of} RETURN SUMX(FILTER({all}({k}), me {op} {of}), {of}))"),
        6 => format!("(VAR me = {of} RETURN COUNTROWS(FILTER({all}({k}), {of} {op} me{more})))"),
        0 => format!("(VAR t = {table} RETURN RANKX(t, {of}{how}))"),
        1 => format!("(VAR me = {of} RETURN COUNTROWS(FILTER({all}({k}), {of} > me)) + 1)"),
        2 => format!("IF(NOT ISBLANK({of}), RANKX({table}, {of}{how}))"),
        _ => format!("RANKX({table}, {of}{how})"),
    }
}

/// Ranks among kept members, by one of the columns or two.
fn query_ranks(r: &mut Draw) -> Part {
    let mut by = vec![*r.pick(&["Prod[Name]", "Prod[Id]", "Sales[Tag]", "Cal[Month]", "Cat[Name]"])];
    if r.chance(40) {
        let more = *r.pick(&["Cal[Year]", "Cat[Rank]", "Sales[Qty]"]);
        by.push(more);
    }
    let by = by.join(", ");
    let slicer = match r.below(5) {
        0 => "TREATAS({2021}, Cal[Year]), ".to_string(),
        1 => format!(
            "TREATAS({{{}, {}}}, Prod[Name]), ",
            text_literal(r),
            text_literal(r)
        ),
        _ => String::new(),
    };
    let one = |r: &mut Draw| Part::leaf(Kind::Number, rank_among_kept(r));
    let values = Part::list(1, vec![item(0, one(r)), item(1, one(r))]);
    Part::new(
        Kind::Query,
        &format!("EVALUATE SUMMARIZECOLUMNS({by}, {slicer}$) ORDER BY {by}"),
        vec![values],
    )
}

/// A visual of such measures, by month, year or day and by another column.
fn query_upto(r: &mut Draw) -> Part {
    let mut by = vec![*r.pick(&[
        "Cal[Month]",
        "Cal[Month]",
        "Cal[Year]",
        "Cal[Date]",
        "Prod[Name]",
        "Prod[Id]",
    ])];
    if r.chance(50) {
        let more = *r.pick(&[
            "Prod[Name]",
            "Sales[Tag]",
            "Cat[Name]",
            "Cal[Year]",
            "Prod[Price]",
        ]);
        if !by.contains(&more) {
            by.push(more);
        }
    }
    let by = by.join(", ");
    let slicer = match r.below(6) {
        0 => "TREATAS({2021}, Cal[Year]), ".to_string(),
        1 => "FILTER(KEEPFILTERS(VALUES(Cal[Date])), Cal[Date] >= DATE(2021, 2, 1)), ".into(),
        2 => format!(
            "TREATAS({{{}, {}}}, Prod[Name]), ",
            text_literal(r),
            text_literal(r)
        ),
        _ => String::new(),
    };
    let one = |r: &mut Draw| Part::leaf(Kind::Number, upto(r));
    let values = Part::list(
        1,
        vec![
            item(0, one(r)),
            item(1, one(r)),
            item(2, Part::leaf(Kind::Number, "[Units]")),
        ],
    );
    Part::new(
        Kind::Query,
        &format!("EVALUATE SUMMARIZECOLUMNS({by}, {slicer}$) ORDER BY {by}"),
        vec![values],
    )
}

/// The periods, the conditions up to a value of the cell and the ranks of the other comparisons, over calendars
/// that are not marked, or have holes.
#[test]
fn periods_over_other_calendars_answer_as_the_general_evaluator() {
    compare_drawn_over(&[], calendars, |r| match r.below(5) {
        0 | 1 => query_over_days(r),
        2 | 3 => query_upto(r),
        _ => query_ranks(r),
    });
}

/// The first or the last day of the cell with rows, read where nothing else of the cell is left on the calendar.
fn query_last_day(r: &mut Draw) -> Part {
    let mut value = |k| {
        let of = *r.pick(&["[Lines]", "[Units]", "COUNTROWS(Cal)", "MAX(Cal[Date])"]);
        let end = *r.pick(&["LASTNONBLANK", "FIRSTNONBLANK"]);
        let body = *r.pick(&["CALCULATE(COUNTROWS(Sales))", "[Units]"]);
        let left = *r.pick(&["ALL(Cal)", "ALL(Cal[Week], Cal[Month])", "ALL(Cal[Week])"]);
        let value = format!("CALCULATE({of}, {end}(Cal[Date], {body}), {left})");
        item(k, Part::leaf(Kind::Number, value))
    };
    let values = Part::list(1, vec![value(0), value(1)]);
    let by = *r.pick(&["Cal[Week]", "Cal[Month], Cal[Week]", "Cal[Week], Sales[Tag]"]);
    let query = format!("EVALUATE SUMMARIZECOLUMNS({by}, $) ORDER BY {by}");
    Part::new(Kind::Query, &query, vec![values])
}

/// A date on two rows of the calendar, of two weeks: the days of a cell do not tell its rows (G858).
#[test]
fn periods_over_dates_on_two_rows_answer_as_the_general_evaluator() {
    compare_drawn_over(&[], dates_on_two_rows, |r| match r.below(3) {
        0 => query_within(r),
        _ => query_last_day(r),
    });
}
