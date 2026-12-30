//! Facts dated outside the calendar, holes in it, blank dates and a calendar related many-to-many, asked by windows
//! that slide, balances, running totals and the days with rows (G760): each way of making many cells at once gives
//! the cells of the general evaluator. `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use super::inside::{calendar_told, keep_rows, table_of};
use super::*;

/// Moves dates of the facts to the days just before the calendar, just after it, or to none.
fn stray(r: &mut Rng, d: &mut Data) {
    let days: Vec<f64> = table_of(d, "Cal").columns[0]
        .values
        .iter()
        .filter_map(|v| match v {
            CellValue::DateTime(x) => Some(*x),
            _ => None,
        })
        .collect();
    let first = days.iter().copied().fold(f64::INFINITY, f64::min);
    let last = days.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if days.is_empty() {
        return;
    }
    let (out, none) = (*r.pick(&[0, 10, 30]), *r.pick(&[0, 5, 20]));
    for (table, column) in [("Sales", "Date"), ("Sales", "Ship"), ("Stock", "Date")] {
        let c = table_of(d, table).columns.iter_mut().find(|c| c.name == column);
        for v in &mut c.unwrap().values {
            let by = 1.0 + r.below(40) as f64;
            if r.chance(out) {
                *v = CellValue::DateTime(if r.chance(50) { first - by } else { last + by });
            } else if r.chance(none) {
                *v = CellValue::Null;
            }
        }
    }
}

/// Calendars told in every way, with holes or dates on several rows, and facts on days that they do not have.
fn outside(r: &mut Rng, d: &mut Data) {
    // (few days: a running total for each day of each cell reads them all again)
    let mut left = 40 + r.below(80);
    keep_rows(table_of(d, "Cal"), "Date", |_| {
        left = left.saturating_sub(1);
        left > 0
    });
    stray(r, d);
    let told = *r.pick(&[
        Told::Marked,
        Told::Related,
        Told::Numbered,
        Told::Several,
        Told::Several,
    ]);
    calendar_told(told, r, d);
    // (a stock then reaches the calendar through the products sold, several days for one row)
    d.both |= d.roles.is_empty() && r.chance(30);
    // (a row of the calendar without a date: one that the relationship does not read, or may lead to by a blank)
    if matches!(told, Told::Numbered | Told::Several) && r.chance(30) {
        let dates = &mut table_of(d, "Cal").columns[0].values;
        if !dates.is_empty() {
            let k = r.below(dates.len() as u64) as usize;
            dates[k] = CellValue::Null;
        }
    }
}

/// What a period is made of.
fn total(r: &mut Draw) -> String {
    if r.many && r.chance(15) {
        return "[Aims]".into();
    }
    r.pick::<&str>(&[
        "[Units]",
        "[Units]",
        "[Lines]",
        "[Held]",
        "[Held]",
        "SUM(Sales[Amount])",
        "SUM(Sales[Weight])",
        "COUNTROWS(Stock)",
        "MAX(Stock[Level])",
        "DISTINCTCOUNT(Sales[Tag])",
        "AVERAGE(Sales[Qty])",
    ])
    .to_string()
}

/// The days of a window, of a balance, up to the cell's or with rows.
fn some_days(r: &mut Draw) -> String {
    let n = 1 + r.below(60);
    let (few, unit) = (1 + r.below(3), *r.pick(&["MONTH", "QUARTER", "YEAR"]));
    let end = *r.pick(&[
        "MAX(Cal[Date])",
        "MAX(Cal[Date])",
        "MIN(Cal[Date])",
        "LASTDATE(Cal[Date])",
    ]);
    let sign = *r.pick(&["-", "-", ""]);
    let rows = *r.pick(&[
        "[Units]",
        "[Held]",
        "CALCULATE(COUNTROWS(Sales))",
        "CALCULATE(COUNTROWS(Stock))",
    ]);
    match r.below(12) {
        0..=2 => format!("DATESINPERIOD(Cal[Date], {end}, {sign}{n}, DAY)"),
        3 => format!("DATESINPERIOD(Cal[Date], {end}, {sign}{few}, {unit})"),
        4 => format!("DATESBETWEEN(Cal[Date], {end} - {n}, {end})"),
        5 => format!("DATESBETWEEN(Cal[Date], BLANK(), {end})"),
        6 => format!("LASTNONBLANK(Cal[Date], {rows})"),
        7 => format!("FIRSTNONBLANK(Cal[Date], {rows})"),
        8 => format!("FILTER(ALL(Cal[Date]), Cal[Date] <= {end})"),
        9 => format!("FILTER(ALL(Cal), Cal[Date] <= {end} && Cal[Date] > {end} - {n})"),
        // (by day, which `PARALLELPERIOD` refuses)
        _ => dates(r, 1).replace("PARALLELPERIOD", "DATEADD"),
    }
}

fn over_some_days(r: &mut Draw) -> Part {
    let (of, days) = (total(r), some_days(r));
    let ship = "USERELATIONSHIP(Sales[Ship], Cal[Date])";
    let text = match r.below(12) {
        0 | 1 if !r.shipped => format!("CALCULATE({of}, {days}, Cal[Month] > 1)"),
        0 => format!("CALCULATE({of}, {days}, {ship})"),
        1 => format!("CALCULATE(CALCULATE({of}, {days}), {ship})"),
        2 => {
            // (a measure, so that the date of the row is a filter)
            let m = *r.pick(&["[Units]", "[Held]", "[Lines]"]);
            let f = *r.pick(&["AVERAGEX", "SUMX", "COUNTX", "MAXX"]);
            format!("{f}({days}, {m})")
        }
        3 => {
            let (way, unit) = (
                *r.pick(&["OPENING", "CLOSING"]),
                *r.pick(&["MONTH", "QUARTER", "YEAR"]),
            );
            format!("{way}BALANCE{unit}({of}, Cal[Date])")
        }
        4 => format!(
            "{}({of}, Cal[Date])",
            r.pick(&["TOTALYTD", "TOTALQTD", "TOTALMTD"])
        ),
        5 => {
            format!("(VAR last = MAX(Cal[Date]) RETURN CALCULATE({of}, FILTER(ALL(Cal), Cal[Date] <= last)))")
        }
        6 => format!("DIVIDE({of}, CALCULATE({of}, {days}))"),
        7 => format!(
            "CALCULATE({of}, {days}, CROSSFILTER(Sales[Prod], Prod[Id], {}))",
            r.pick(&["BOTH", "NONE"])
        ),
        _ => format!("CALCULATE({of}, {days})"),
    };
    Part::leaf(Kind::Number, text)
}

fn query_outside(r: &mut Draw) -> Part {
    let mut by = vec![*r.pick(&[
        "Cal[Date]",
        "Cal[Date]",
        "Cal[Date]",
        "Cal[Month]",
        "Cal[Week]",
        "Cal[Year]",
        "Prod[Name]",
    ])];
    if r.chance(40) {
        let more = *r.pick(&["Prod[Cat]", "Sales[Tag]", "Cal[Month]", "Cal[Year]"]);
        if !by.contains(&more) {
            by.push(more);
        }
    }
    let by = by.join(", ");
    let slicer = *r.pick(&[
        "",
        "",
        "",
        "TREATAS({2021}, Cal[Year]), ",
        "TREATAS({2, 3}, Cal[Month]), ",
        "FILTER(KEEPFILTERS(VALUES(Cal[Date])), Cal[Date] >= DATE(2021, 1, 20)), ",
    ]);
    let values = Part::list(1, vec![item(0, over_some_days(r)), item(1, over_some_days(r))]);
    let query = format!("EVALUATE SUMMARIZECOLUMNS({by}, {slicer}$) ORDER BY {by}");
    Part::new(Kind::Query, &query, vec![values])
}

#[test]
fn facts_outside_the_calendar_answer_as_the_general_evaluator() {
    use super::super::storage::cells::periods::{period_hits, upto::upto_hits};
    use super::super::storage::cells::spans::spans_hits;
    let (spans, periods) = (spans_hits(), period_hits() + upto_hits());
    let compared = compare_drawn_over(&[1_002_328_180, 1_603_305_996], outside, query_outside);
    let (spans, periods) = (spans_hits() - spans, period_hits() + upto_hits() - periods);
    println!("{spans} windows and {periods} periods in one pass, over {compared} queries");
    // (a few queries alone may all be of data the paths leave)
    assert!(
        super::super::batch::on_by_default() || compared < 100 || spans > 0 && periods * 4 > compared,
        "{spans}, {periods} of {compared}"
    );
}
