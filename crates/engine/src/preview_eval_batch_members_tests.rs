//! Members of a period beside those of others, against the general evaluator: new, returning, lost and kept ones, in the
//! wordings people write and others, on random models, with the members of a cell as bits and as lists. `BICRAFT_FUZZ_CASES`
//! and `BICRAFT_FUZZ_SEED` run more or others.

use super::super::same_tests::{Draw, EXACT, agree, apart, plain, reference, session, several, wider};
use super::super::storage_fuzz::Rng;
use super::run::members::in_sets;
use super::run::way_hits;
use super::tests::{by_blocks, compared, two_groups, value};
use crate::preview::{compress_again, set_lowered};

const MEMBER: &str = "Sales[Tag]";

/// What a filter argument leaves of the days, the cell's own among them.
fn period(r: &mut Draw) -> String {
    let op = *r.pick(&["<", "<", "<=", ">", ">="]);
    let end = *r.pick(&["MIN", "MIN", "MAX"]);
    match r.below(9) {
        0 | 1 => format!("FILTER(ALL(Cal[Date]), Cal[Date] {op} {end}(Cal[Date]))"),
        2 => format!("FILTER(ALL(Cal), Cal[Date] {op} {end}(Cal[Date]))"),
        3 => format!(
            "DATEADD(Cal[Date], {}, {})",
            r.pick(&["-1", "-1", "1", "-2"]),
            r.pick(&["MONTH", "YEAR", "DAY"])
        ),
        4 => "DATESYTD(Cal[Date])".into(),
        5 => "ALL(Cal)".into(),
        6 => format!("Cal[Date] {op} {end}(Sales[Date])"),
        7 => format!("KEEPFILTERS(Sales[Qty] > {})", r.below(4)),
        _ => format!(
            "FILTER(ALL(Cal[Month]), Cal[Month] {op} {end}(Cal[Month])), ALL({})",
            r.pick(&["Prod", "Cal[Date]", "Prod[Cat]"])
        ),
    }
}

/// The members of a filter context, or a set made of two.
fn set(r: &mut Draw, member: &str, depth: u32) -> String {
    let what = if depth == 0 { r.below(4) } else { r.below(8) };
    match what {
        0 => format!("VALUES({member})"),
        1 => format!("DISTINCT({member})"),
        2 | 3 => {
            let p = period(r);
            format!("CALCULATETABLE(VALUES({member}), {p})")
        }
        4 | 5 => {
            let (a, b) = (set(r, member, depth - 1), set(r, member, depth - 1));
            format!("{}({a}, {b})", r.pick(&["EXCEPT", "INTERSECT"]))
        }
        6 => {
            let (a, b) = (set(r, member, depth - 1), set(r, member, depth - 1));
            format!("DISTINCT(UNION({a}, {b}))")
        }
        _ => {
            let (a, c) = (set(r, member, depth - 1), condition(r));
            format!("FILTER({a}, {c})")
        }
    }
}

/// A condition on a member.
fn condition(r: &mut Draw) -> String {
    let x = *r.pick(&["Sales[Date]", "Sales[Qty]", "Sales[Amount]", "Sales[Weight]"]);
    let agg = *r.pick(&["MIN", "MAX", "MIN", "SUM", "AVERAGE"]);
    let agg = if x == "Sales[Date]" && agg.len() > 3 {
        "MIN"
    } else {
        agg
    };
    let op = *r.pick(&["<", "<=", ">", ">=", "=", "<>"]);
    let p = period(r);
    match r.below(8) {
        0..=2 => {
            let side = if x == "Sales[Date]" {
                "MIN(Cal[Date])"
            } else {
                "AVERAGE(Sales[Qty])"
            };
            let (a, b) = (format!("CALCULATE({agg}({x}), ALL(Cal))"), side.to_string());
            if r.chance(25) {
                format!("{b} {op} {a}")
            } else {
                format!("{a} {op} {b}")
            }
        }
        3 | 4 => format!("ISBLANK(CALCULATE({agg}({x}), {p}))"),
        5 => format!("CALCULATE(COUNTROWS(Sales), {p}) {op} 0"),
        6 => {
            let (a, b) = (condition(r), condition(r));
            format!("{a} && {b}")
        }
        _ => format!("[Units] {op} {}", r.below(5)),
    }
}

/// How many they are, or the sales of some, in the cells of a visual.
pub(super) fn members_of_periods(r: &mut Draw) -> String {
    let member = *r.pick(&[MEMBER, MEMBER, MEMBER, "Sales[Prod]", "Sales[Qty]"]);
    let (g, k) = two_groups(r);
    let of = match r.below(8) {
        0 => {
            let (c, v) = (condition(r), value(r));
            format!("SUMX(FILTER(VALUES({member}), {c}), {v})")
        }
        1 => {
            let c = condition(r);
            let f = *r.pick(&["SUMX", "SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX"]);
            let x = *r.pick(&["Sales[Qty]", "Sales[Weight]", "Sales[Amount]"]);
            let agg = *r.pick(&["SUM", "SUM", "AVERAGE", "MIN", "MAX"]);
            format!("{f}(FILTER(VALUES({member}), {c}), CALCULATE({agg}({x})))")
        }
        2 => {
            let (a, b) = (set(r, member, 1), set(r, member, 0));
            format!(
                "VAR a = {a} VAR b = {b} RETURN COUNTROWS(EXCEPT(a, b)) + 10 * COUNTROWS(INTERSECT(b, a))"
            )
        }
        _ => format!("COUNTROWS({})", set(r, member, 2)),
    };
    let by = *r.pick(&["Cal[Month]", "Cal[Month]", "Cal[Date]", "Cal[Year], Cal[Month]"]);
    match r.below(7) {
        0 => format!("EVALUATE ROW(\"a\", {of})"),
        1 => format!("EVALUATE SUMMARIZECOLUMNS({g}, {k}, \"a\", {of})"),
        2 => format!("EVALUATE SUMMARIZECOLUMNS({by}, {g}, \"a\", {of})"),
        3 => format!("EVALUATE SUMMARIZECOLUMNS({by}, TREATAS({{1, 2, BLANK()}}, Sales[Qty]), \"a\", {of})"),
        4 => format!(
            "EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL({}, \"t\"), \"a\", {of})",
            by.split(", ").next().unwrap()
        ),
        _ => format!("EVALUATE SUMMARIZECOLUMNS({by}, \"a\", {of})"),
    }
}

#[test]
fn members_of_periods_answer_as_the_general_evaluator() {
    let before = in_sets();
    compared(wider, &[("members of periods", members_of_periods)]);
    assert!(in_sets() > before);
}

#[test]
fn members_of_periods_as_lists_answer_as_the_general_evaluator() {
    set_lowered(true);
    compared(plain, &[("members of periods", members_of_periods)]);
    set_lowered(false);
}

#[test]
fn members_of_periods_seen_by_several_answer_as_the_general_evaluator() {
    compared(
        |r| several(r, false),
        &[("members of periods", members_of_periods)],
    );
}

#[test]
fn members_of_periods_held_to_roles_answer_as_the_general_evaluator() {
    compared(
        |r| several(r, true),
        &[("members of periods", members_of_periods)],
    );
}

/// The measures of new, returning and lost members are each made of sets, without a list of the members of a cell.
#[test]
fn new_and_returning_members_are_sets() {
    let old = "CALCULATETABLE(VALUES(Sales[Tag]), FILTER(ALL(Cal[Date]), Cal[Date] < MIN(Cal[Date])))";
    let last = "CALCULATETABLE(VALUES(Sales[Tag]), DATEADD(Cal[Date], -1, MONTH))";
    let mut s = session(&plain(&mut Rng(12_053)));
    for of in [
        "COUNTROWS(FILTER(VALUES(Sales[Tag]), CALCULATE(MIN(Sales[Date]), ALL(Cal)) >= MIN(Cal[Date])))".to_string(),
        "COUNTROWS(FILTER(VALUES(Sales[Tag]), ISBLANK(CALCULATE(SUM(Sales[Qty]), FILTER(ALL(Cal[Date]), Cal[Date] < MIN(Cal[Date]))))))".to_string(),
        "COUNTROWS(FILTER(VALUES(Sales[Tag]), CALCULATE(COUNTROWS(Sales), FILTER(ALL(Cal[Date]), Cal[Date] < MIN(Cal[Date]))) = 0))".to_string(),
        format!("COUNTROWS(EXCEPT(VALUES(Sales[Tag]), {old}))"),
        format!("COUNTROWS(INTERSECT(VALUES(Sales[Tag]), {old}))"),
        format!("COUNTROWS(EXCEPT({last}, VALUES(Sales[Tag])))"),
        format!("VAR a = VALUES(Sales[Tag]) VAR b = {last} RETURN COUNTROWS(INTERSECT(a, b))"),
    ] {
        let q = format!("EVALUATE SUMMARIZECOLUMNS(Cal[Month], \"v\", {of})");
        let before = in_sets();
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None, "{q}");
        assert!(in_sets() > before, "{q}");
        let want = reference(&mut s, &q);
        assert!(agree(&want, &got, false, EXACT), "{q}: {:?}", apart(&want, &got, EXACT));
    }
}

/// Sales of the days of a year, no day missing from the calendar.
fn sales_by_day() -> crate::Session {
    sales_from(0)
}

/// The same, the first rows being those of other days.
fn sales_from(first: usize) -> crate::Session {
    let mut s = crate::Session::new();
    s.execute("model.new", &serde_json::json!({"name": "M"})).unwrap();
    let sales = format!(
        "Table.FromColumns({{List.Transform({{0..5999}}, each Number.Mod(_ * 7919 + Number.Mod(_, 13), 701)), \
         List.Transform({{0..5999}}, each Date.AddDays(#date(2021, 1, 3), Number.Mod((_ + {first}) * 6151, 340)))}}, \
         type table [Tag = Int64.Type, Date = date])"
    );
    let cal = "Table.FromColumns({List.Transform({0..364}, each Date.AddDays(#date(2021, 1, 1), _)), \
               List.Transform({0..364}, each Date.Month(Date.AddDays(#date(2021, 1, 1), _)))}, \
               type table [Date = date, Month = Int64.Type])";
    for (name, m) in [("Sales", sales.as_str()), ("Cal", cal)] {
        s.execute("table.import", &serde_json::json!({"name": name, "m": m}))
            .unwrap();
    }
    s.execute(
        "relationship.add",
        &serde_json::json!({"from": "Sales[Date]", "to": "Cal[Date]", "from_cardinality": "many", "to_cardinality": "one"}),
    )
    .unwrap();
    s
}

/// A card beside its month before and its year to date reads the rows by day once: the two periods are added up from it.
#[test]
fn a_card_beside_other_periods_reads_its_days_once() {
    use super::super::storage::batch_lists::READ_BEFORE;
    let mut s = sales_by_day();
    let q = "DEFINE MEASURE Sales[S] = SUM(Sales[Tag]) MEASURE Sales[Before] = CALCULATE([S], DATEADD(Cal[Date], -1, MONTH)) \
             MEASURE Sales[To date] = TOTALYTD([S], Cal[Date]) EVALUATE ROW(\"s\", CALCULATE([S], Cal[Month] = 3), \
             \"b\", CALCULATE([Before], Cal[Month] = 3), \"y\", CALCULATE([To date], Cal[Month] = 2))";
    let before = READ_BEFORE.with(std::cell::Cell::get);
    let (got, why) = by_blocks(&mut s, q);
    assert_eq!(why, None);
    assert!(READ_BEFORE.with(std::cell::Cell::get) >= before + 2);
    let want = reference(&mut s, q);
    assert!(
        agree(&want, &got, false, EXACT),
        "{:?}",
        apart(&want, &got, EXACT)
    );
}

/// The first day of a member is no earlier than a month where it has no row before it: no first day is looked for, and the answer
/// is that of the day written the other way round, of the last one, and where both are asked.
#[test]
fn first_and_last_days_are_the_rows_beyond_a_limit() {
    let mut s = sales_by_day();
    let first = "CALCULATE(MIN(Sales[Date]), ALL(Cal))";
    let last = "CALCULATE(MAX(Sales[Date]), ALL(Cal))";
    for of in [
        format!("{first} >= MIN(Cal[Date])"),
        format!("MIN(Cal[Date]) + 9 < {first}"),
        format!("{first} < MIN(Cal[Date])"),
        format!("{last} <= MAX(Cal[Date])"),
        format!("{last} < MAX(Cal[Date]) - 3"),
        format!("{last} > MAX(Cal[Date])"),
    ] {
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(Cal[Month], \"v\", COUNTROWS(FILTER(VALUES(Sales[Tag]), {of})))"
        );
        let before = way_hits()[5];
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None, "{q}");
        assert!(way_hits()[5] > before, "{q}");
        let want = reference(&mut s, &q);
        assert!(
            agree(&want, &got, false, EXACT),
            "{q}: {:?}",
            apart(&want, &got, EXACT)
        );
    }
}

/// The members a month sees for the last time are told by the later days from the last month back, each month's going on from those of
/// the next one: that goes through as few members as the first time does from the first month on.
#[test]
fn the_last_time_goes_through_no_more_members_than_the_first() {
    use super::super::storage::batch_lists::members::WORDS;
    let mut s = sales_by_day();
    let mut words = |of: &str| {
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(Cal[Month], \"v\", COUNTROWS(FILTER(VALUES(Sales[Tag]), {of})))"
        );
        WORDS.with(|n| n.set(0));
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None, "{q}");
        let want = reference(&mut s, &q);
        assert!(
            agree(&want, &got, false, EXACT),
            "{q}: {:?}",
            apart(&want, &got, EXACT)
        );
        WORDS.with(std::cell::Cell::get)
    };
    let first = words("CALCULATE(MIN(Sales[Date]), ALL(Cal)) >= MIN(Cal[Date])");
    let last = words("CALCULATE(MAX(Sales[Date]), ALL(Cal)) <= MAX(Cal[Date])");
    assert!(
        first > 0 && last <= first,
        "{last} words, {first} for the first time"
    );
}

/// More members by cells than 64 MB of bits hold (560 million), over columns still compressed: a member is told by its data id,
/// which is not its code. The counts are those of the rows as they were made.
#[test]
fn members_past_what_bits_hold_are_told_by_their_data_ids() {
    const MEMBERS: u64 = 40_000;
    const DAYS: u64 = 14_000;
    const ROWS: u64 = 120_000;
    let mut s = crate::Session::new();
    s.execute("model.new", &serde_json::json!({"name": "M"})).unwrap();
    // (a member's rows are far apart, and members far from the order of their numbers)
    let m = format!(
        "Table.FromColumns({{List.Transform({{0..{}}}, each Number.Mod(_ * 7919 + Number.Mod(_, 13) * 101, {MEMBERS})), \
         List.Transform({{0..{}}}, each Number.Mod(_ * 6151, {DAYS}))}}, type table [who = Int64.Type, day = Int64.Type])",
        ROWS - 1,
        ROWS - 1
    );
    s.execute("table.import", &serde_json::json!({"name": "T", "m": m}))
        .unwrap();
    let mut first = std::collections::HashMap::new();
    let row = |i: u64| ((i * 7919 + i % 13 * 101) % MEMBERS, (i * 6151) % DAYS);
    let mut pairs = std::collections::BTreeSet::new();
    for (who, day) in (0..ROWS).map(row) {
        first
            .entry(who)
            .and_modify(|d: &mut u64| *d = day.min(*d))
            .or_insert(day);
        pairs.insert((day, who));
    }
    let mut new = vec![0u64; DAYS as usize];
    for (day, who) in pairs {
        new[day as usize] += u64::from(first[&who] == day);
    }
    let old = "CALCULATETABLE(VALUES(T[who]), FILTER(ALL(T[day]), T[day] < MIN(T[day])))";
    for of in [
        "COUNTROWS(FILTER(VALUES(T[who]), CALCULATE(MIN(T[day]), ALL(T[day])) >= MIN(T[day])))".to_string(),
        format!("COUNTROWS(EXCEPT(VALUES(T[who]), {old}))"),
    ] {
        compress_again(&s);
        let q = format!("EVALUATE SUMMARIZECOLUMNS(T[day], \"v\", {of})");
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None, "{q}");
        let got = got.unwrap();
        let mut told = 0u64;
        for r in got["results"][0]["rows"].as_array().unwrap() {
            let (day, n) = (
                r["T[day]"].as_f64().unwrap() as usize,
                r["[v]"].as_f64().unwrap_or(0.0) as u64,
            );
            assert_eq!(n, new[day], "day {day} of {q}");
            told += n;
        }
        assert_eq!(told, first.len() as u64, "{q}");
    }
}

/// The sum of the last day of each month reads every day where a filter on these days would skip no row: the month before and the
/// year to date, asked next, are added up from the same groups.
#[test]
fn the_last_days_of_the_months_leave_the_days_for_the_periods() {
    // (a last day among the first rows: a part of the rows without any is one the filter skips)
    let mut s = sales_from(241);
    let last = "EVALUATE SUMMARIZECOLUMNS(Cal[Month], \"l\", CALCULATE(SUM(Sales[Tag]), \
                LASTNONBLANK(Cal[Date], CALCULATE(COUNTROWS(Sales)))))";
    let next = "EVALUATE SUMMARIZECOLUMNS(Cal[Month], \"b\", CALCULATE(SUM(Sales[Tag]), DATEADD(Cal[Date], -1, MONTH)), \
                \"y\", TOTALYTD(SUM(Sales[Tag]), Cal[Date]))";
    let asked = [last, next].map(|q| {
        super::ON.with(|o| o.set(true));
        let made = s.execute("dax.evaluate", &serde_json::json!({"query": q, "detail": true}));
        super::ON.with(|o| o.set(false));
        made.unwrap()["detail"]["requests"].clone()
    });
    let read = |of: &serde_json::Value| -> u64 {
        let sums = of.as_array().unwrap().iter().filter(|r| r["function"] == "SUM");
        sums.map(|r| r["rows_scanned"].as_u64().unwrap()).sum()
    };
    assert!(read(&asked[0]) > 0 && read(&asked[1]) == 0, "{asked:#?}");
    for q in [last, next] {
        let (got, why) = by_blocks(&mut s, q);
        assert_eq!(why, None, "{q}");
        let want = reference(&mut s, q);
        assert!(
            agree(&want, &got, false, EXACT),
            "{q}: {:?}",
            apart(&want, &got, EXACT)
        );
    }
}
