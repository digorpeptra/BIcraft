//! The plan by blocks against the general evaluator: random models (blanks, unmatched keys, texts that differ by
//! case, dates outside the calendar, many-to-many and two-way relationships) and random queries of four
//! families, composed from pieces, not taken from a list: values transformed by row then grouped, ranks and
//! first rows within groups, measures for each member of a group, lists and their pages.
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others; `BICRAFT_FUZZ_FAILURES` stops later;
//! `BICRAFT_FUZZ_LEFT=1` names each query left to the evaluator; `BICRAFT_FUZZ_WAITING=1` asks each of a model just imported.

use std::collections::BTreeMap;

use super::super::same_tests::{
    Answer, Data, Draw, EXACT, HIDDEN, agree, apart, gave_up, hiding, inject, inject_waiting, of_rows, plain,
    reference, session, several, shown, tagged, unanswered, var, view_as_reader, whole_of_them, wider,
};
use super::super::storage::cells::within::beside_hits;
use super::super::storage::rowlist::page::page_hits;
use super::super::storage::rowlist::rowlist_hits;
use super::super::storage_fuzz::Rng;
use super::super::storage_tests::evaluate;
use super::coverage_tests::model as coverage;
use super::numbers::{number_blocks, number_blocks_left};
use super::run::bridge::{WAY, Way};
use super::run::expressions::expression_hits;
use super::run::group::ALONE;
use super::run::onepass::{OFF, PASSES};
use super::run::{single_hits, way_hits};
use super::{LAST, LATE, own_types};
use crate::Session;

/// The answer of the plan, and why it was left to the evaluator when it was.
pub(super) fn by_blocks(s: &mut Session, q: &str) -> (Answer, Option<String>) {
    super::super::limits::LOW.with(|l| l.set(true));
    LAST.with(|l| *l.borrow_mut() = Some("not asked".into()));
    let a = evaluate(s, q, true);
    super::super::limits::LOW.with(|l| l.set(false));
    // (one that is not valid is told so before anybody evaluates it)
    let invalid = matches!(&a, Err(e) if e.starts_with("the query is not valid"));
    (a, LAST.with(|l| l.borrow().clone()).filter(|_| !invalid))
}

/// `f`, asked of the plan under the limits that ship.
pub(super) fn within_the_plan<R>(f: impl FnOnce() -> R) -> R {
    f()
}

/// The same on a session that others ask at the same time.
pub(super) fn by_blocks_shared(s: &Session, q: &str) -> Answer {
    let p = serde_json::json!({"query": q, "max_rows": 1_000_000, "timeout_ms": 600_000});
    let a = super::super::query::without_time_budget(|| s.execute_shared("dax.evaluate", &p, None));
    a.map(|mut v| {
        if let Some(o) = v.as_object_mut() {
            o.remove("elapsed_ms");
        }
        v
    })
}

/// What an expression may read: columns by their type.
pub(super) struct Seen {
    texts: Vec<String>,
    numbers: Vec<String>,
    dates: Vec<String>,
    /// Some of what is drawn is an error for some values.
    wild: bool,
}

impl Seen {
    pub(super) fn sales() -> Seen {
        let of = |v: &[&str]| v.iter().map(|s| (*s).to_string()).collect();
        Seen {
            texts: of(&[
                "Sales[Tag]",
                "Sales[Tag]",
                "RELATED(Prod[Name])",
                "RELATED(Cat[Name])",
            ]),
            numbers: of(&[
                "Sales[Qty]",
                "Sales[Amount]",
                "Sales[Weight]",
                "RELATED(Prod[Price])",
            ]),
            dates: of(&["Sales[Date]", "Sales[Ship]"]),
            wild: false,
        }
    }
}

fn one<'a>(r: &mut Rng, of: &'a [String], or: &'a str) -> &'a str {
    if of.is_empty() { or } else { r.pick::<String>(of) }
}

fn text(r: &mut Rng, c: &Seen, depth: u32) -> String {
    if depth == 0 || r.chance(25) {
        return if r.chance(88) {
            one(r, &c.texts, "\"ab\"").to_string()
        } else {
            (*r.pick(&["\"x\"", "\"\"", "BLANK()", "\"AB\"", "\"é\""])).to_string()
        };
    }
    let d = depth - 1;
    let k = r.below(4);
    if c.wild && r.chance(20) {
        return match r.below(4) {
            0 => format!("MID({}, {k}, 2)", text(r, c, d)),
            1 => format!("LEFT({}, {})", text(r, c, d), number(r, c, 0)),
            2 => format!(
                "IF({}, {}, ERROR(\"no \" & {}))",
                test(r, c, d),
                text(r, c, d),
                text(r, c, 0)
            ),
            _ => format!("IFERROR({}, {})", text(r, c, d), text(r, c, 0)),
        };
    }
    match r.below(15) {
        0 => format!("LEFT({}, {k})", text(r, c, d)),
        1 => format!("RIGHT({}, {k})", text(r, c, d)),
        2 => format!("MID({}, 1 + ABS({}), {})", text(r, c, d), number(r, c, 0), k),
        3 => format!("MID({}, {}, {k})", text(r, c, d), 1 + r.below(3)),
        4 => format!("UPPER({})", text(r, c, d)),
        5 => format!("LOWER({})", text(r, c, d)),
        6 => format!("TRIM({})", text(r, c, d)),
        7 => format!("SUBSTITUTE({}, \"b\", {})", text(r, c, d), text(r, c, 0)),
        8 => format!("{} & {}", text(r, c, d), text(r, c, d)),
        9 => format!("IF({}, {}, {})", test(r, c, d), text(r, c, d), text(r, c, d)),
        10 => format!("COALESCE({}, {})", text(r, c, d), text(r, c, d)),
        11 => format!(
            "SWITCH({}, {}, {}, \"x\", \"one\", {})",
            text(r, c, d),
            text(r, c, 0),
            text(r, c, d),
            text(r, c, d)
        ),
        12 => format!("VAR t = {} RETURN t & RIGHT(t, 1)", text(r, c, d)),
        13 => format!("REPT({}, {k})", text(r, c, d)),
        _ => format!("FORMAT({}, \"0.0\")", number(r, c, d)),
    }
}

fn number(r: &mut Rng, c: &Seen, depth: u32) -> String {
    if depth == 0 || r.chance(25) {
        return if r.chance(80) {
            one(r, &c.numbers, "2").to_string()
        } else {
            (*r.pick(&["0", "1", "2.5", "-3", "BLANK()"])).to_string()
        };
    }
    let d = depth - 1;
    if c.wild && r.chance(25) {
        return match r.below(8) {
            0 => format!("VALUE({})", text(r, c, 0)),
            1 => format!("({} + {})", text(r, c, 0), number(r, c, d)),
            2 => format!("SEARCH(\"b\", {})", text(r, c, d)),
            3 => format!("({} / {})", number(r, c, d), number(r, c, 0)),
            4 => format!("ISERROR({}) * 1", number(r, c, d)),
            5 => format!("SQRT({})", number(r, c, d)),
            _ => format!("IFERROR({}, {})", number(r, c, d), number(r, c, 0)),
        };
    }
    match r.below(18) {
        0 => format!("LEN({})", text(r, c, d)),
        1 => format!("SEARCH({}, {}, 1, 0)", text(r, c, 0), text(r, c, d)),
        2 => format!("SEARCH(\"b\", {}, 1, BLANK())", text(r, c, d)),
        3 => format!("IFERROR(SEARCH(\"b\", {}), -1)", text(r, c, d)),
        4 => {
            let f = *r.pick(&["YEAR", "MONTH", "DAY", "HOUR", "MINUTE", "QUARTER", "WEEKDAY"]);
            format!("{f}({})", moment(r, c, d))
        }
        5 => {
            let u = *r.pick(&["DAY", "MONTH", "YEAR"]);
            format!("DATEDIFF({}, {}, {u})", moment(r, c, d), moment(r, c, d))
        }
        6 => format!("ABS({})", number(r, c, d)),
        7 => format!("INT({})", number(r, c, d)),
        8 => format!("ROUND({}, 1)", number(r, c, d)),
        9 => format!("MOD({}, 3)", number(r, c, d)),
        10 => format!(
            "DIVIDE({}, {}, {})",
            number(r, c, d),
            number(r, c, d),
            r.pick(&["0", "BLANK()", "-1"])
        ),
        11 => format!("IF({}, {}, {})", test(r, c, d), number(r, c, d), number(r, c, d)),
        12 => format!("IF({}, {})", test(r, c, d), number(r, c, d)),
        13 => format!("VAR n = {} RETURN n * n - n", number(r, c, d)),
        14 => format!("SQRT(ABS({}))", number(r, c, d)),
        15 => format!("ISEVEN(LEN({})) * 1", text(r, c, d)),
        _ => {
            let op = *r.pick(&["+", "-", "*"]);
            format!("({} {op} {})", number(r, c, d), number(r, c, d))
        }
    }
}

fn moment(r: &mut Rng, c: &Seen, depth: u32) -> String {
    if depth == 0 || r.chance(60) {
        return one(r, &c.dates, "DATE(2021, 2, 28)").to_string();
    }
    let f = *r.pick(&["EDATE", "EOMONTH"]);
    format!("{f}({}, {})", moment(r, c, depth - 1), r.below(5) as i64 - 2)
}

pub(super) fn test(r: &mut Rng, c: &Seen, depth: u32) -> String {
    let op = *r.pick(&["=", "<>", "<", "<=", ">", ">=", "=="]);
    let d = depth.saturating_sub(1);
    if c.wild && r.chance(10) {
        return format!("{} {op} {}", text(r, c, 0), number(r, c, 0));
    }
    match r.below(if depth == 0 { 6 } else { 9 }) {
        0 => format!("{} {op} {}", number(r, c, d), number(r, c, d)),
        1 => format!("{} {op} {}", text(r, c, d), text(r, c, d)),
        2 => format!("CONTAINSSTRING({}, {})", text(r, c, d), text(r, c, 0)),
        3 => format!("ISBLANK({})", text(r, c, d)),
        4 => format!("{} IN {{\"ab\", \"X\", BLANK()}}", text(r, c, d)),
        5 => format!("{} {op} \"ab\"", one(r, &c.texts, "\"a\"")),
        6 => format!("({} && {})", test(r, c, d), test(r, c, d)),
        7 => format!("({} || {})", test(r, c, d), test(r, c, d)),
        _ => format!("NOT({})", test(r, c, d)),
    }
}

/// A piece of some value, to group by.
fn piece(r: &mut Rng, c: &Seen) -> String {
    match r.below(5) {
        0 => number(r, c, 2),
        1 => moment(r, c, 1),
        _ => text(r, c, 3),
    }
}

const FOLDS: &[&str] = &["SUMX", "SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX"];

/// A filter of a grouping.
fn filter(r: &mut Draw) -> String {
    let c = r.group();
    let t = c.split('[').next().unwrap_or_default().to_string();
    match r.below(6) {
        0 => format!("FILTER(ALL({c}), NOT(ISBLANK({c})))"),
        1 => "FILTER(KEEPFILTERS(VALUES(Sales[Tag])), SEARCH(\"a\", Sales[Tag], 1, 0) >= 1)".into(),
        2 => "FILTER(ALL(Sales[Qty]), Sales[Qty] > 1)".into(),
        3 => "TREATAS({\"ab\", \"x\", BLANK()}, Sales[Tag])".into(),
        4 => "FILTER(KEEPFILTERS(VALUES(Prod[Name])), Prod[Name] <> \"x\")".into(),
        _ => format!("FILTER(VALUES({t}), {c} == MAX({c}))"),
    }
}

fn grouping(r: &mut Draw, groups: &[&str], values: &str) -> String {
    let filters: String = (0..r.below(3)).map(|_| format!("{}, ", filter(r))).collect();
    format!("SUMMARIZECOLUMNS({}, {filters}{values})", groups.join(", "))
}

/// Values made of texts and moments by row, or by member, then grouped.
pub(super) fn pieces(r: &mut Draw) -> String {
    let c = Seen {
        wild: r.chance(40),
        ..Seen::sales()
    };
    let (table, second) = if r.chance(65) {
        let rows = match r.below(3) {
            0 => "Sales".to_string(),
            1 => format!("FILTER(Sales, {})", test(r, &c, 2)),
            _ => "CALCULATETABLE(Sales, Prod[Name] <> \"x\")".to_string(),
        };
        let t = format!(
            "SELECTCOLUMNS({rows}, \"g0\", {}, \"g1\", {}, \"n\", 1, \"v\", {})",
            piece(r, &c),
            piece(r, &c),
            number(r, &c, 2)
        );
        (t, r.chance(35))
    } else {
        let by = *r.pick(&["Sales[Tag]", "Prod[Name]", "Sales[Date]"]);
        let mut own = Seen {
            texts: vec![by.into()],
            numbers: vec!["[n]".into(), "[v]".into()],
            dates: Vec::new(),
            wild: c.wild,
        };
        if by == "Sales[Date]" {
            own.dates = std::mem::take(&mut own.texts);
        }
        let of = grouping(r, &[by], "\"n\", COUNTROWS(Sales), \"v\", SUM(Sales[Qty])");
        let t = format!(
            "ADDCOLUMNS({of}, \"g0\", {}, \"g1\", {})",
            piece(r, &own),
            piece(r, &own)
        );
        (t, r.chance(35))
    };
    let by = if second { "[g0], [g1]" } else { "[g0]" };
    let body = (*r.pick(&["[v]", "[v]", "[v] * [n]", "IF([v] > 1, [v])"])).to_string();
    let fold = *r.pick(FOLDS);
    let groups = format!(
        "GROUPBY(p, {by}, \"a0\", SUMX(CURRENTGROUP(), [n]), \"a1\", {fold}(CURRENTGROUP(), {body}))"
    );
    let shown = match r.below(5) {
        0 => format!("TOPN({}, {groups}, [a0], DESC, [g0], ASC)", 1 + r.below(6)),
        1 => format!("FILTER({groups}, [a0] > {} && NOT(ISBLANK([g0])))", r.below(4)),
        2 => format!("ADDCOLUMNS({groups}, \"more\", DIVIDE([a1], [a0]) + 1)"),
        3 => "DISTINCT(SELECTCOLUMNS(p, \"g0\", [g0]))".into(),
        _ => groups,
    };
    format!("DEFINE VAR p = {table} EVALUATE {shown}")
}

/// Expressions of the rows of a table, over columns made of others, added up by group or all together.
fn passes(r: &mut Draw) -> String {
    let c = Seen {
        wild: r.chance(25),
        ..Seen::sales()
    };
    let rows = match r.below(4) {
        0 | 1 => "Sales".to_string(),
        2 => format!("FILTER(Sales, {})", test(r, &c, 1)),
        _ => format!(
            "CALCULATETABLE(Sales, {})",
            r.pick(&["Prod[Name] <> \"x\"", "Sales[Qty] > 1", "Sales[Tag] = \"ab\""])
        ),
    };
    let fold = |r: &mut Draw, rows: &str, body: String| {
        let of = *r.pick(FOLDS);
        format!("{of}({rows}, {body})")
    };
    if r.chance(35) {
        let (a, b) = (number(r, &c, 2), number(r, &c, 1));
        let (a, b) = (fold(r, &rows, a), fold(r, "Sales", b));
        return format!("EVALUATE ROW(\"a\", {a}, \"b\", {b}, \"c\", {a} + 1)");
    }
    let depth = r.below(3) as u32;
    let (g0, g1, v) = (text(r, &c, depth), piece(r, &c), number(r, &c, 1));
    let mut t = format!("SELECTCOLUMNS({rows}, \"g0\", {g0}, \"g1\", {g1}, \"n\", Sales[Qty], \"v\", {v})");
    let own = Seen {
        texts: vec!["[g0]".into()],
        numbers: vec!["[n]".into(), "[v]".into()],
        dates: Vec::new(),
        wild: c.wild,
    };
    if r.chance(30) {
        t = format!("FILTER({t}, {})", test(r, &own, 1));
    }
    if r.chance(30) {
        t = format!("ADDCOLUMNS({t}, \"g2\", {})", number(r, &own, 1));
    }
    let by = *r.pick(&["[g0]", "[g0]", "[g1]", "[g0], [g1]", "[n], [g0]"]);
    let more = number(r, &own, 1);
    let (a, b) = (
        fold(r, "CURRENTGROUP()", "[v]".into()),
        fold(r, "CURRENTGROUP()", more),
    );
    format!(
        "DEFINE VAR p = {t} EVALUATE GROUPBY(p, {by}, \"k\", COUNTX(CURRENTGROUP(), 1), \"a\", {a}, \"b\", {b})"
    )
}

pub(super) fn value(r: &mut Draw) -> String {
    if r.chance(12) {
        // whole numbers added past what a double holds, and values some of which are errors
        return (*r.pick(&[
            "SUMX(Sales, Sales[Qty] * 2)",
            "AVERAGEX(Sales, Sales[Qty] + 1)",
            "SUMX(VALUES(Sales[Qty]), Sales[Qty])",
            "(MAX(Sales[Qty]) - MIN(Sales[Qty]))",
            "SUM(Info[Grade])",
            "SUM(Prod[Price])",
            "SUMX(Sales, IFERROR(VALUE(Sales[Tag]), 0))",
            "SUMX(Sales, VALUE(Sales[Tag]))",
            "IFERROR(SUMX(Sales, Sales[Tag] * 1), -1)",
            "(SUM(Sales[Amount]) / SUM(Sales[Qty]))",
            "IFERROR(SUM(Sales[Amount]) / COUNT(Sales[Qty]), 0)",
        ]))
        .to_string();
    }
    (*r.pick(&[
        "SUM(Sales[Qty])",
        "SUM(Sales[Amount])",
        "SUM(Sales[Weight])",
        "COUNTROWS(Sales)",
        "AVERAGE(Sales[Qty])",
        "MAX(Sales[Amount])",
        "DISTINCTCOUNT(Sales[Tag])",
        "[Units]",
        "[Net]",
        "[Mean]",
        "[Share]",
        "[Held]",
        "[Shipped]",
        "[Worth]",
    ]))
    .to_string()
}

pub(super) fn two_groups(r: &mut Draw) -> (&'static str, &'static str) {
    let a = r.group();
    loop {
        let b = r.group();
        if b != a {
            return (a, b);
        }
    }
}

/// Ranks and first rows within groups.
pub(super) fn ranks(r: &mut Draw) -> String {
    let (g, k) = two_groups(r);
    let v = value(r);
    let way = *r.pick(&["ASC", "DESC", "DESC"]);
    let ties = *r.pick(&["SKIP", "DENSE"]);
    if r.chance(18) {
        // in the measure itself
        let of = *r.pick(&["ALL", "ALLSELECTED", "VALUES", "ALLNOBLANKROW"]);
        let grouped = grouping(
            r,
            &[g, k],
            &format!("\"a0\", {v}, \"a1\", RANKX({of}({k}), CALCULATE({v}), , {way}, {ties})"),
        );
        return format!("EVALUATE {grouped}");
    }
    let pairs = grouping(r, &[g, k], &format!("\"a0\", {v}"));
    let op = *r.pick(&["<", ">", ">", "<=", ">="]);
    let same = format!("{g} {} EARLIER({g})", r.pick(&["=", "=", "=="]));
    let by_var = r.chance(40);
    let (vars, same, own) = if by_var {
        (
            format!("VAR i = {g} VAR x = [a0] RETURN "),
            format!("{g} = i"),
            "x".to_string(),
        )
    } else {
        (String::new(), same, "EARLIER([a0])".to_string())
    };
    let fold = *r.pick(FOLDS);
    let rank = match r.below(8) {
        0 | 1 => format!("RANK({ties}, p, ORDERBY([a0], {way}), PARTITIONBY({g}))"),
        2 => format!("ROWNUMBER(p, ORDERBY([a0], {way}, {k}, ASC), PARTITIONBY({g}))"),
        3 => format!("{vars}RANKX(FILTER(p, {same}), [a0], , {way}, {ties})"),
        4 => format!("{vars}COUNTROWS(FILTER(p, {same} && [a0] {op} {own})) + 1"),
        5 => format!("{vars}{fold}(FILTER(p, {same} && [a0] {op} {own}), [a0])"),
        6 => format!("{vars}{fold}(FILTER(p, {same}), [a0])"),
        _ => format!("{vars}DIVIDE([a0], SUMX(FILTER(p, {same} && NOT(ISBLANK([a0]))), [a0]))"),
    };
    let first = 1 + r.below(3);
    match r.below(6) {
        0 => format!(
            "EVALUATE GENERATE(VALUES({g}), TOPN({first}, CALCULATETABLE(ADDCOLUMNS(VALUES({k}), \"x\", {v})), [x], {way}))"
        ),
        1 => format!(
            "DEFINE VAR p = {pairs} EVALUATE GENERATE(DISTINCT(SELECTCOLUMNS(p, \"h\", COALESCE({g}, BLANK()))), TOPN({first}, FILTER(p, {g} = [h]), [a0], {way}))"
        ),
        2 => format!("DEFINE VAR p = {pairs} EVALUATE ADDCOLUMNS(p, \"r\", {rank})"),
        3 => format!(
            "DEFINE VAR p = {pairs} VAR q = ADDCOLUMNS(p, \"r\", {rank}) EVALUATE TOPN(40, FILTER(q, [r] <= {first}), {g}, ASC, [r], ASC) ORDER BY {g}, [r], {k}"
        ),
        4 => format!(
            "DEFINE VAR p = {pairs} VAR q = ADDCOLUMNS(p, \"r\", {rank}) EVALUATE GROUPBY(q, {g}, \"n\", COUNTX(CURRENTGROUP(), [r]), \"m\", MAXX(CURRENTGROUP(), [r]))"
        ),
        _ => format!(
            "DEFINE VAR p = {pairs} VAR q = ADDCOLUMNS(p, \"r\", {rank}) EVALUATE FILTER(q, [r] <= {first})"
        ),
    }
}

/// A value of each member of `k`, the columns of the cells beside it.
fn of_member(r: &mut Draw, k: &str, depth: u32) -> String {
    let v = value(r);
    let x = *r.pick(&["Sales[Qty]", "Sales[Amount]", "Sales[Weight]"]);
    let op = *r.pick(&["<", ">", ">", "<=", ">=", "=", "=="]);
    let agg = *r.pick(&["SUM", "AVERAGE", "MIN", "MAX", "COUNT", "DISTINCTCOUNT"]);
    let c = r.group();
    let n = r.below(6);
    match r.below(if depth == 0 { 9 } else { 14 }) {
        0 | 1 => format!("CALCULATE({v})"),
        2 => format!("VAR m = CALCULATE(AVERAGE({x})) RETURN CALCULATE({agg}({x}), KEEPFILTERS({x} {op} m))"),
        3 => format!("VAR m = CALCULATE(MAX({x})) RETURN CALCULATE({agg}(Sales[Qty]), {x} {op} m)"),
        4 => format!("CALCULATE({v}, ALL({c}))"),
        5 => format!("DIVIDE(CALCULATE({v}), CALCULATE({v}, REMOVEFILTERS({k})))"),
        6 => format!("CALCULATE({v}, KEEPFILTERS(Sales[Tag] = \"ab\"))"),
        7 => format!("CALCULATE({v}, Prod[Name] = \"x\")"),
        8 => format!("IF(CALCULATE({v}) > {n}, CALCULATE({v}), {n})"),
        9 => {
            let inner = r.group();
            let f = *r.pick(FOLDS);
            format!("CALCULATE({f}(VALUES({inner}), {}))", of_member(r, inner, 0))
        }
        10 => format!("VAR a = CALCULATE({v}) VAR b = CALCULATE({agg}({x})) RETURN IF(a > b, a - b, b)"),
        11 => format!("CALCULATE(COUNTROWS(FILTER(VALUES({c}), CALCULATE({v}) > {n})))"),
        12 => format!("CALCULATE({v}, ALLEXCEPT(Prod, Prod[Name]))"),
        _ => format!("IF(ISBLANK(CALCULATE({v})), 1, SWITCH(TRUE(), CALCULATE({v}) > {n}, 2, 3))"),
    }
}

/// A measure for each member of a group, compared or folded.
pub(super) fn members(r: &mut Draw) -> String {
    let (g, k) = two_groups(r);
    let fold = *r.pick(FOLDS);
    let of = *r.pick(&["VALUES", "VALUES", "DISTINCT", "ALL"]);
    let n = r.below(6);
    let body = of_member(r, k, 1);
    let list = match r.below(5) {
        0 => format!("FILTER({of}({k}), CALCULATE({}) > {n})", value(r)),
        1 => format!(
            "TOPN({}, VALUES({k}), CALCULATE({}), DESC)",
            1 + r.below(3),
            value(r)
        ),
        _ => format!("{of}({k})"),
    };
    let measure = match r.below(5) {
        0 => format!("COUNTROWS(FILTER({list}, {body} > {n}))"),
        1 => format!(
            "VAR limit = {} RETURN COUNTROWS(FILTER({list}, {body} > limit))",
            value(r)
        ),
        _ => format!("{fold}({list}, {body})"),
    };
    match r.below(5) {
        0 => format!("EVALUATE ROW(\"a\", {measure})"),
        1 => format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", CALCULATE({measure}))"),
        2 => {
            let other = value(r);
            let first = grouping(r, &[g], &format!("\"a\", {measure}, \"b\", {other}"));
            format!("EVALUATE TOPN(5, {first}, [a], DESC, {g}, ASC) ORDER BY [a] DESC, {g}")
        }
        _ => format!("EVALUATE {}", grouping(r, &[g], &format!("\"a\", {measure}"))),
    }
}

/// A condition on a row of the sales, or a filter of them.
fn kept_rows(r: &mut Draw) -> String {
    let c = Seen::sales();
    match r.below(7) {
        0 | 1 => "Sales".into(),
        2 => format!("FILTER(Sales, {})", test(r, &c, 1)),
        3 => format!("FILTER(Sales, Sales[Qty] > {})", r.below(4)),
        4 => format!("CALCULATETABLE(Sales, {})", filter(r)),
        5 => "CALCULATETABLE(Sales, Sales[Tag] = \"ab\")".into(),
        _ => format!(
            "FILTER(CALCULATETABLE(Sales, Prod[Name] <> \"x\"), Sales[Qty] < {})",
            1 + r.below(5)
        ),
    }
}

/// A measure of the sales under rows of theirs that conditions keep, a filter that `CALCULATE` is given.
fn conditioned(r: &mut Draw) -> String {
    let mut c = Seen::sales();
    c.wild = r.chance(20);
    let rows = |r: &mut Draw| match r.below(7) {
        0 => format!("FILTER(Sales, Sales[Qty] > {})", r.below(4)),
        // (what the outer condition aggregates is not among the rows the inner one keeps)
        5 => {
            let of = r.pick(&["AVERAGE", "MAX", "MIN", "SUM"]);
            let cmp = r.pick(&[">", "<", ">=", "="]);
            format!(
                "FILTER(FILTER(Sales, {}), Sales[Qty] {cmp} {of}(Sales[Qty]) || {})",
                test(r, &c, 1),
                test(r, &c, 0)
            )
        }
        1 => format!("FILTER(FILTER(Sales, {}), {})", test(r, &c, 0), test(r, &c, 1)),
        2 => format!("KEEPFILTERS(FILTER(Sales, {}))", test(r, &c, 1)),
        3 => format!(
            "FILTER(Sales, Sales[Qty] > {} || Sales[Weight] < {})",
            r.below(4),
            r.below(4)
        ),
        4 => format!(
            "FILTER(Sales, Sales[Qty] >= AVERAGEX(ALL(Sales), Sales[Qty]) || {})",
            test(r, &c, 0)
        ),
        _ => format!("FILTER(Sales, {})", test(r, &c, 2)),
    };
    let mut filters = rows(r);
    if r.chance(20) {
        filters = format!("{filters}, {}", rows(r));
    }
    if r.chance(20) {
        filters = format!("{filters}, {}", filter(r));
    }
    let v = value(r);
    let v = match r.below(5) {
        0 => format!("DIVIDE({v}, COUNTROWS(Sales))"),
        1 => format!("IF(COUNTROWS(Sales) > 2, {v}, -1)"),
        _ => v,
    };
    let measure = match r.below(6) {
        0 => format!("VAR n = {} RETURN CALCULATE({v} + n, {filters})", value(r)),
        1 => format!("CALCULATE(CALCULATE({v}, {filters}), {})", filter(r)),
        _ => format!("CALCULATE({v}, {filters})"),
    };
    let (g, k) = two_groups(r);
    match r.below(6) {
        0 => format!("EVALUATE ROW(\"a\", {measure})"),
        1 => format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", {measure})"),
        2 => format!("EVALUATE {}", grouping(r, &[g, k], &format!("\"a\", {measure}"))),
        _ => format!("EVALUATE {}", grouping(r, &[g], &format!("\"a\", {measure}"))),
    }
}

/// Arithmetic, comparisons and branches of the numbers of a row: decimal ones, whole ones, amounts and blanks.
fn arithmetic(r: &mut Draw, depth: u32) -> String {
    const LEAVES: &[&str] = &[
        "Sales[Weight]",
        "Sales[Weight]",
        "Sales[Qty]",
        "Sales[Qty]",
        "Sales[Amount]",
        "RELATED(Prod[Price])",
        "2",
        "-0.5",
        "0",
        "BLANK()",
        "1E14",
    ];
    let Some(d) = depth.checked_sub(1) else {
        return (*r.pick(LEAVES)).to_string();
    };
    match r.below(7) {
        0 => (*r.pick(LEAVES)).to_string(),
        6 => {
            let f = *r.pick(&["MIN", "MAX"]);
            format!("{f}({}, {})", arithmetic(r, d), arithmetic(r, d))
        }
        1 => format!(
            "IF({}, {}, {})",
            numbers_held(r, d),
            arithmetic(r, d),
            arithmetic(r, d)
        ),
        2 => {
            let (a, b) = (arithmetic(r, d), arithmetic(r, d));
            format!("(VAR a = {a} VAR b = {b} RETURN a * b + a)")
        }
        _ => {
            let op = *r.pick(&["+", "-", "*"]);
            format!("({} {op} {})", arithmetic(r, d), arithmetic(r, d))
        }
    }
}

/// A condition on the numbers of a row.
fn numbers_held(r: &mut Draw, depth: u32) -> String {
    let d = depth.saturating_sub(1);
    match r.below(if depth == 0 { 2 } else { 4 }) {
        2 => format!("({} && {})", numbers_held(r, d), numbers_held(r, d)),
        3 => format!("({} || {})", numbers_held(r, d), numbers_held(r, d)),
        _ => {
            let op = *r.pick(&["=", "<>", "<", "<=", ">", ">=", "=="]);
            format!("{} {op} {}", arithmetic(r, d), arithmetic(r, d))
        }
    }
}

/// Numbers of a row computed, then added up, compared or grouped.
fn computed_numbers(r: &mut Draw) -> String {
    let g = r.group();
    let agg = *r.pick(FOLDS);
    let measure = match r.below(4) {
        0 => format!("COUNTROWS(FILTER(Sales, {}))", numbers_held(r, 2)),
        1 => format!(
            "{agg}(FILTER(Sales, {}), {})",
            numbers_held(r, 2),
            arithmetic(r, 2)
        ),
        2 => format!(
            "CALCULATE(SUM(Sales[Qty]), FILTER(Sales, {}))",
            numbers_held(r, 2)
        ),
        _ => format!("{agg}(Sales, {})", arithmetic(r, 3)),
    };
    match r.below(4) {
        0 => format!("EVALUATE ROW(\"a\", {measure})"),
        1 => format!(
            "DEFINE VAR p = SELECTCOLUMNS(Sales, \"g\", {}, \"v\", Sales[Qty]) \
             EVALUATE GROUPBY(p, [g], \"a\", {agg}(CURRENTGROUP(), [v]))",
            arithmetic(r, 2)
        ),
        _ => format!("EVALUATE SUMMARIZECOLUMNS({g}, \"a\", {measure})"),
    }
}

/// Lists of rows and of members: first rows, pages, the rows of one value, members without a row, rows beside a
/// value of their group.
pub(super) fn lists(r: &mut Draw) -> String {
    const OF: &[&str] = &[
        "Sales[Qty]",
        "Sales[Amount]",
        "Sales[Weight]",
        "Sales[Tag]",
        "Sales[Date]",
        "Sales[Ship]",
        "RELATED(Prod[Name])",
        "RELATED(Prod[Price])",
        "RELATED(Cat[Name])",
        "Sales[Qty] * 2",
        "1",
    ];
    let way = |r: &mut Draw| *r.pick(&["ASC", "DESC"]);
    let against = |w: &str| if w == "ASC" { "DESC" } else { "ASC" };
    let (skip, take) = (r.below(30), 1 + r.below(6));
    // a page of `list` by some of `keys`
    let page = |r: &mut Draw, list: &str, keys: &[String]| {
        let order: Vec<(String, &str)> = keys.iter().map(|k| (k.clone(), way(r))).collect();
        let said =
            |o: &[(String, &str)]| -> String { o.iter().map(|(k, w)| format!(", {k}, {w}")).collect() };
        if r.chance(35) {
            return format!("DEFINE VAR p = {list} EVALUATE TOPN({take}, p{})", said(&order));
        }
        let shown = 1 + r.below(order.len() as u64) as usize;
        let mut back: Vec<(String, &str)> = order[..shown]
            .iter()
            .map(|(k, w)| (k.clone(), against(w)))
            .collect();
        if r.chance(10) {
            back[0].1 = order[0].1;
        }
        format!(
            "DEFINE VAR p = {list} VAR q = TOPN({}, p{}) EVALUATE TOPN({take}, q{})",
            skip + take,
            said(&order),
            said(&back)
        )
    };
    match r.below(10) {
        0..=3 => {
            let rows = kept_rows(r);
            let n = 1 + r.below(4) as usize;
            let made: Vec<String> = (0..n).map(|i| format!("\"c{i}\", {}", r.pick(OF))).collect();
            let of = *r.pick(&["SELECTCOLUMNS", "SELECTCOLUMNS", "ADDCOLUMNS"]);
            let mut keys: Vec<String> = (0..n).map(|i| format!("[c{i}]")).collect();
            if of == "ADDCOLUMNS" && r.chance(50) {
                keys.push("Sales[Weight]".into());
            }
            let from = r.below(keys.len() as u64) as usize;
            keys.rotate_left(from);
            keys.truncate(1 + r.below(3) as usize);
            page(r, &format!("{of}({rows}, {})", made.join(", ")), &keys)
        }
        4 | 5 => {
            let (g, k) = two_groups(r);
            let (v, w) = (value(r), value(r));
            let of = if r.chance(50) { vec![g] } else { vec![g, k] };
            let list = grouping(r, &of, &format!("\"a0\", {v}, \"a1\", {w}"));
            let mut keys: Vec<String> = vec!["[a0]".into()];
            keys.extend(of.iter().map(|c| (*c).to_string()));
            if r.chance(25) {
                keys.rotate_left(1);
            }
            page(r, &list, &keys)
        }
        6 => {
            let of = *r.pick(&[
                "Sales[Tag] = \"ab\"",
                "Sales[Qty] = 2",
                "Prod[Name] = \"x\"",
                "Sales[Tag] == \"zz\"",
            ]);
            format!(
                "EVALUATE SELECTCOLUMNS(CALCULATETABLE(Sales, {of}), \"a\", {}, \"b\", {}, \"c\", RELATED(Prod[Name]))",
                r.pick(&OF[..3]),
                r.pick(&OF[3..6])
            )
        }
        7 | 8 => {
            let of = *r.pick(&[
                "Prod",
                "Cat",
                "Cal",
                "Info",
                "Team",
                "VALUES(Sales[Prod])",
                "VALUES(Prod[Id])",
            ]);
            let kept = *r.pick(&[
                "",
                "",
                ", Sales[Tag] = \"ab\"",
                ", Sales[Qty] > 1",
                ", ALL(Cal)",
                ", ALL(Prod[Id])",
                ", ALLEXCEPT(Prod, Prod[Name])",
                ", REMOVEFILTERS(Cat)",
                ", VALUES(Prod[Id])",
            ]);
            let counted = *r.pick(&[
                "COUNTROWS(Sales)",
                "SUM(Sales[Qty])",
                "[Units]",
                "COUNT(Sales[Weight])",
            ]);
            let v = format!("CALCULATE({counted}{kept})");
            let judged = match r.below(7) {
                3 => format!("0 {} {v}", r.pick(&["=", "<", ">=", "==", "<>"])),
                4 => format!("ISEMPTY(CALCULATETABLE(Sales{kept}))"),
                5 => "NOT(ISEMPTY(RELATEDTABLE(Sales)))".into(),
                0 => format!("NOT(ISBLANK({v}))"),
                1 => format!("{v} = 0"),
                2 => format!("{v} > {}", r.below(3)),
                _ => format!("ISBLANK({v})"),
            };
            let measure = match r.below(5) {
                0 => format!("SUMX({of}, {v})"),
                1 => format!(
                    "SUMX({of}, CALCULATE(COUNTROWS(FILTER(VALUES({}), {judged}))))",
                    r.group()
                ),
                _ => format!("COUNTROWS(FILTER({of}, {judged}))"),
            };
            match r.below(3) {
                0 => format!("EVALUATE ROW(\"a\", {measure})"),
                _ => {
                    let g = r.group();
                    format!("EVALUATE {}", grouping(r, &[g], &format!("\"a\", {measure}")))
                }
            }
        }
        _ => {
            let (g, k) = two_groups(r);
            let x = *r.pick(&["Sales[Qty]", "Sales[Amount]", "Sales[Weight]"]);
            let m = *r.pick(&["AVERAGE", "MAX", "MIN", "SUM"]);
            let agg = *r.pick(&["SUM", "AVERAGE", "MIN", "MAX", "COUNT", "DISTINCTCOUNT"]);
            let op = *r.pick(&["<", ">", "<=", ">=", "="]);
            let keep = r.chance(70);
            let kept = if r.chance(25) {
                format!("FILTER(ALL({x}), {x} {op} m)")
            } else if keep {
                format!("KEEPFILTERS({x} {op} m)")
            } else {
                format!("{x} {op} m")
            };
            let of = *r.pick(&["Sales[Qty]", "Sales[Amount]", "Sales[Weight]"]);
            let body = format!("VAR m = CALCULATE({m}({x})) RETURN CALCULATE({agg}({of}), {kept})");
            match r.below(3) {
                0 => format!("EVALUATE ROW(\"a\", SUMX(VALUES({k}), {body}))"),
                1 => format!("EVALUATE ADDCOLUMNS(VALUES({k}), \"a\", {body})"),
                _ => format!(
                    "EVALUATE {}",
                    grouping(r, &[g], &format!("\"a\", SUMX(VALUES({k}), {body})"))
                ),
            }
        }
    }
}

/// Measures of tables that filters reach by every kind of relationship, those the query turns on or both ways among
/// them; their members, their blanks, and conditions on the columns that rows lead to several values of.
fn bridged(r: &mut Draw) -> String {
    let (g, k) = two_groups(r);
    let has_team = r.has_many();
    let numbers = [
        "Prod[Price]",
        "Cat[Rank]",
        "Info[Grade]",
        "Cal[Month]",
        "Stock[Level]",
        "Sales[Qty]",
    ];
    let number = |r: &mut Draw| match has_team && r.chance(35) {
        true => "Team[Size]",
        false => *r.pick(&numbers),
    };
    let x = number(r);
    let n = r.below(4);
    let v = value(r);
    let c = r.group();
    let of = match r.below(9) {
        0 | 1 => {
            let agg = *r.pick(&[
                "SUM",
                "AVERAGE",
                "MAX",
                "COUNT",
                "COUNTBLANK",
                "DISTINCTCOUNT",
                "MEDIAN",
            ]);
            format!("{agg}({x})")
        }
        2 => format!("COUNTROWS(VALUES({c}))"),
        3 => format!(
            "COUNTROWS({})",
            r.pick(&["Prod", "Cat", "Cal", "Info", "Stock", "Sales"])
        ),
        4 => format!("IF(HASONEVALUE({c}), {v}, COUNTROWS(DISTINCT({c})))"),
        5 | 6 => {
            let op = *r.pick(&["<", ">", ">=", "=", "=="]);
            let (keep, end) = *r.pick(&[("KEEPFILTERS(", ")"), ("", "")]);
            format!(
                "SUMX(VALUES({k}), VAR m = CALCULATE(MAX({x})) RETURN CALCULATE({v}, {keep}{x} {op} m - {n}{end}))"
            )
        }
        7 => format!("SUMX(VALUES({c}), CALCULATE({v}))"),
        _ => "SUMX(Sales, Sales[Qty] * RELATED(Cat[Rank]))".into(),
    };
    let turned: String = (0..r.below(3))
        .map(|_| {
            r.pick(&[
                ", CROSSFILTER(Sales[Prod], Prod[Id], BOTH)",
                ", CROSSFILTER(Sales[Prod], Prod[Id], NONE)",
                ", CROSSFILTER(Stock[Prod], Prod[Id], BOTH)",
                ", CROSSFILTER(Prod[Cat], Cat[Key], BOTH)",
                ", CROSSFILTER(Stock[Date], Cal[Date], BOTH)",
                ", USERELATIONSHIP(Sales[Ship], Cal[Date])",
            ])
            .to_string()
        })
        .collect();
    let of = format!("CALCULATE({of}{turned})");
    match r.below(5) {
        0 => format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", {of})"),
        1 => format!("EVALUATE ADDCOLUMNS(CROSSJOIN(VALUES({g}), VALUES({k})), \"a\", {of})"),
        2 => format!("EVALUATE GENERATE(FILTER(VALUES({g}), {of} > {n}), CALCULATETABLE(VALUES({k})))"),
        3 => format!("EVALUATE {}", grouping(r, &[g], &format!("\"a\", {of}"))),
        _ => format!("EVALUATE {}", grouping(r, &[g, k], &format!("\"a\", {of}"))),
    }
}

/// Counts and sums under filters, added up, compared, made texts of, beside variables that are tables.
fn made(r: &mut Draw) -> String {
    let g = r.group();
    let of = *r.pick(&[
        "COUNTROWS(Sales)",
        "COUNTROWS(Stock)",
        "COUNT(Sales[Weight])",
        "SUM(Sales[Qty])",
        "[Amt]",
        "[Units]",
        "DISTINCTCOUNT(Sales[Tag])",
        "MAX(Sales[Qty])",
    ]);
    let kept = *r.pick(&["", "", ", Sales[Qty] > 1", ", ALL(Cal)", ", REMOVEFILTERS(Cat)"]);
    let own = *r.pick(&["Cat[Rank]", "Sales[Qty]", "Prod[Id]", "Stock[Level]"]);
    let v = match r.below(6) {
        0 => of.to_string(),
        5 => format!(
            "{}(VALUES({g}), CALCULATE({of}{kept}))",
            r.pick(&["COUNTX", "AVERAGEX", "MAXX", "SUMX"])
        ),
        1 => format!("(VAR l = SELECTEDVALUE({own}) RETURN CALCULATE({of}{kept}, Sales[Qty] = l))"),
        2 => format!(
            "(VAR m = CALCULATE(AVERAGE({own})) RETURN CALCULATE({of}, KEEPFILTERS(Sales[Qty] >= m)))"
        ),
        3 => format!("COUNTROWS(FILTER(VALUES({g}), CALCULATE({of}{kept}) > 1))"),
        _ => format!("CALCULATE({of}{kept})"),
    };
    let n = *r.pick(&["0", "0", "1", "2"]);
    let sum = match r.below(7) {
        0 | 1 => format!("{v} + {n}"),
        2 => format!("{n} + {v}"),
        3 => format!("{v} - {n}"),
        4 => format!("{n} - {v}"),
        5 => format!("{v} * {n}"),
        _ => v.clone(),
    };
    let x = match r.below(10) {
        8 => format!("IF({sum} > 1, {v} > 2)"),
        9 => format!("IF(ISBLANK({v}), BLANK(), {sum} = {n})"),
        0 => format!("IF({sum} > 1, \"many\", \"few \" & {v})"),
        1 => format!("SWITCH({sum}, 0, \"none\", 1, \"one\", {v} & \"\")"),
        2 => format!(
            "(VAR t = VALUES({g}) VAR n = COUNTROWS(t) + {n} RETURN UPPER(\"n\") & n & \"/\" & ({sum}))"
        ),
        3 => format!("(VAR a = {sum} VAR b = {v} RETURN IF(a > b, a - b, b))"),
        4 => format!("IF({sum} = {n} || ISBLANK({v}), 1, IFERROR(1 / ({sum}), -1))"),
        _ => sum,
    };
    let measure = match r.below(6) {
        0 => format!("MAXX(VALUES({}), CALCULATE({x}))", r.group()),
        1 => format!("CALCULATE({x}, ALL({}))", r.group()),
        // (the rows around become filters in the inner CALCULATE alone)
        2 => format!("COUNTX(ALL({}), {x})", r.group()),
        3 => format!("RANKX(ALL({}), {v})", r.group()),
        _ => x,
    };
    let g = r.group();
    match r.below(3) {
        0 => format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", CALCULATE({measure}))"),
        _ => format!("EVALUATE {}", grouping(r, &[g], &format!("\"a\", {measure}"))),
    }
}

/// Queries that showed a fault once, with the model of their seed.
const KEPT: &[(u64, &str)] = &[
    // a condition that seems to read its own columns alone reads the row around
    (
        408_261_042,
        "EVALUATE ADDCOLUMNS(VALUES(Sales[Prod]), \"a\", CALCULATE([Units], FILTER(ALL(Sales[Qty]), Sales[Qty] > IF(Sales[Prod] = 2, 9, 1))))",
    ),
    // `ALL` of a table that the rows of a group lead to frees no row of theirs, and all those of others
    (
        141_033_473_002,
        "EVALUATE SUMMARIZE(Stock, Prod[Name], \"v0\", CALCULATE(COUNTROWS(VALUES(Prod[Cat])), ALL(Prod)), \"v1\", CALCULATE(COUNTROWS(Info), ALL(Prod)), \
         \"v2\", CALCULATE(SUM(Stock[Level]), ALL(Prod)))",
    ),
    // a whole number beside amounts and quotients of amounts is no amount: the average is not rounded as one
    (
        408_261_042,
        "EVALUATE SUMMARIZECOLUMNS(Sales[Ship], \"a\", AVERAGEX(VALUES(Prod[Name]), COALESCE(IF([Units] > 0, CALCULATE(MIN(Sales[Amount])), [Mean]), 3)))",
    ),
    // a list of values that names a column of the row around is no constant one
    (
        594_102_047,
        "EVALUATE ADDCOLUMNS(Prod, \"a\", COUNTROWS(EXCEPT({1, 2, Prod[Id]}, SELECTCOLUMNS(VALUES(Sales[Qty]), \"q\", Sales[Qty] + 0))))",
    ),
    // the day that an opening or closing balance is of is a filter of it
    (
        594_102_047,
        "EVALUATE SUMMARIZECOLUMNS(Cal[Year], Cal[Month], \"u\", [Units], \"a\", OPENINGBALANCEMONTH([Units], Cal[Date]), \"b\", CLOSINGBALANCEYEAR([Units], Cal[Date]))",
    ),
    // what a condition compares with is computed under the cell's filters, not under the conditions beneath it
    (
        12_053,
        "EVALUATE SUMMARIZECOLUMNS(Prod[Cat], \"a\", CALCULATE(SUM(Sales[Qty]), FILTER(FILTER(Sales, \
         Sales[Qty] > AVERAGE(Sales[Qty])), Sales[Qty] > AVERAGE(Sales[Qty]))))",
    ),
    // `==` is not what the dictionary of a column finds: a whole number of 19 digits equals the nearest double
    (
        11_035,
        "EVALUATE ADDCOLUMNS(VALUES(Cal[Date]), \"a\", VAR m = CALCULATE(AVERAGE(Sales[Qty])) \
         RETURN CALCULATE(COUNT(Sales[Qty]), KEEPFILTERS(Sales[Qty] == m)))",
    ),
    // members that do not filter the facts are those their cell shows, not those the facts hold
    (
        121_039,
        "EVALUATE ADDCOLUMNS(VALUES(Cal[Month]), \"a\", CALCULATE(COUNTROWS(FILTER(VALUES(Sales[Prod]), CALCULATE([Held]) > 4))))",
    ),
    // rows without a grade are under a blank that the grades do not have
    (
        123_051,
        "EVALUATE ROW(\"a\", SUMX(VALUES(Prod[Id]), \
         CALCULATE(COUNTROWS(FILTER(VALUES(Info[Grade]), CALCULATE(SUM(Sales[Weight])) > 2)))))",
    ),
    // an amount of 0 beside the number 0: texts alone have one spelling
    (
        102_094,
        "DEFINE VAR p = SELECTCOLUMNS(Sales, \"g0\", Sales[Date], \"n\", 1, \"v\", DIVIDE(Sales[Amount], Sales[Qty], 0)) \
         EVALUATE GROUPBY(p, [g0], \"a0\", SUMX(CURRENTGROUP(), [n]), \"a1\", AVERAGEX(CURRENTGROUP(), [v]))",
    ),
    // members and cells whose filters meet the facts in more ways than one
    (
        102_014,
        "EVALUATE SUMMARIZECOLUMNS(Cal[Date], \"a\", AVERAGEX(FILTER(VALUES(Sales[Qty]), CALCULATE([Held]) > 0), IF(ISBLANK(CALCULATE([Worth])), 1, 2)))",
    ),
    (
        102_059,
        "EVALUATE ADDCOLUMNS(VALUES(Prod[Price]), \"a\", CALCULATE(VAR limit = [Share] RETURN COUNTROWS(FILTER(FILTER(VALUES(Info[Grade]), CALCULATE(SUM(Sales[Weight])) > 5), CALCULATE([Units]) > limit))))",
    ),
    (
        123_029,
        "EVALUATE ROW(\"a\", SUMX(FILTER(VALUES(Prod[Cat]), CALCULATE(SUM(Sales[Weight])) > 1), CALCULATE(COUNTX(VALUES(Sales[Tag]), CALCULATE([Held])))))",
    ),
    (
        124_011,
        "EVALUATE SUMMARIZECOLUMNS(Cat[Rank], \"a\", COUNTX(VALUES(Sales[Ship]), VAR a = CALCULATE([Held]) VAR b = CALCULATE(SUM(Sales[Qty])) RETURN IF(a > b, a - b, b)), \"b\", COUNTROWS(Sales))",
    ),
    (
        124_053,
        "EVALUATE ADDCOLUMNS(VALUES(Prod[Price]), \"a\", CALCULATE(MAXX(TOPN(2, VALUES(Cat[Key]), CALCULATE(MAX(Sales[Amount])), DESC), CALCULATE(COUNTROWS(FILTER(VALUES(Sales[Prod]), CALCULATE([Held]) > 4))))))",
    ),
    // which columns the cells are told by, at each level
    (
        1_000,
        "EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(Sales[Tag], \"sub\"), \"a\", IF(ISINSCOPE(Sales[Tag]), 1, 2))",
    ),
    // rows of the facts as a filter beside a day that is not theirs: what the day does not reach is shown
    (
        8_940_123_008,
        "EVALUATE SUMMARIZECOLUMNS(Sales[Prod], \"v1\", SUMX(Cal, MAXX(VALUES(Sales[Prod]), CALCULATE(SUM(Info[Grade]), KEEPFILTERS(FILTER(Sales, Sales[Qty] >= 1)), Sales[Qty] > 4 || Sales[Weight] < 3))))",
    ),
    // rows as a filter that do not reach the table read: every cell sees the same rows of it
    (
        8_940_126_000,
        "EVALUATE ROW(\"v0\", SUMX({1, 2, 4}, VAR q = [Value] RETURN CALCULATE(COUNTROWS(VALUES(Team[Size])), FILTER(Sales, Sales[Qty] == q))))",
    ),
    // the type of a measure is told inside an item, whatever the other items of its group make of it
    (
        8_940_302_076,
        "EVALUATE SUMMARIZECOLUMNS(Calc[Name], \"v0\", CALCULATE([Amt], TOPN(3, ALL(Prod[Name]), MIN(Sales[Weight]), DESC)))",
    ),
    // no item selected in one group, another group there: a blank amount and a number are an amount still
    (
        8_940_400_001,
        "EVALUATE ROW(\"s\", IF(1 > COUNTROWS(Prod), 1, CALCULATE([Amt], Sales[Qty] = 987654)))",
    ),
    // a percentile of several groups together is not made from theirs
    (
        8_940_201_045,
        "EVALUATE ADDCOLUMNS(VALUES(Info[Grade]), \"v0\", CALCULATE(PERCENTILE.INC(Sales[Weight], 0.9), FILTER(ALL(Cal), Cal[Date] <= MAX(Cal[Date]))))",
    ),
    (
        8_940_201_067,
        "EVALUATE SUMMARIZECOLUMNS(Info[Grade], \"v0\", CALCULATE(DISTINCTCOUNTNOBLANK(Sales[Ship]), FILTER(ALLSELECTED(Cal), Cal[Date] <= MAX(Cal[Date]) && Cal[Date] > CALCULATE(MIN(Cal[Date]), ALLSELECTED(Cal)))))",
    ),
    // the multiple of a whole number past 2^53 is a whole number, 0 and no blank for a blank
    (
        8_940_202_097,
        "EVALUATE TOPN(6, SUMMARIZECOLUMNS(Cal[Month], \"v0\", COUNTX(Sales, CEILING(RELATED(Cat[Rank]), ROUNDUP(1152921504606846982, 0)))), [v0], ASC, Cal[Month], ASC)",
    ),
    (
        8_940_206_085,
        "EVALUATE SELECTCOLUMNS(Sales, \"q\", Sales[Qty], \"x\", MROUND(9007199254740993, RELATED(Cat[Rank])))",
    ),
    // a row whose key is taken away, and not its other columns
    (
        12_053,
        "EVALUATE ROW(\"a\", SUMX(Prod, CALCULATE(SUM(Sales[Qty]), ALL(Prod[Id]))))",
    ),
    // a row that leads to another: what it leads to is a filter too
    (
        12_053,
        "EVALUATE ROW(\"a\", SUMX(Prod, CALCULATE(COUNTROWS(VALUES(Cat[Name])))))",
    ),
    // members of a cell without rows, their values under another value of the cell's own column
    (
        8_940_400_007,
        "EVALUATE SUMMARIZECOLUMNS(Cal[Month], \"a\", SUMX(ALL(Cal[Month]), COUNTX(VALUES(Sales[Paid]), CALCULATE(SUM(Sales[Qty])))))",
    ),
    // truths for some rows, nothing for several others after them
    (
        1_003,
        "EVALUATE ADDCOLUMNS(VALUES(Cal[Date]), \"a\", IF(DAY(Cal[Date]) > 9, FALSE()))",
    ),
    (
        1_003,
        "EVALUATE ADDCOLUMNS(VALUES(Cal[Date]), \"a\", IF(DAY(Cal[Date]) <= 9, MONTH(Cal[Date]) > 2))",
    ),
    // a text made of a value whose variable is read from inside a filter
    (
        1_003,
        "EVALUATE SUMMARIZECOLUMNS(Cat[Rank], \"n\", UPPER(\"n\") & (VAR l = SELECTEDVALUE(Cat[Rank]) \
         RETURN CALCULATE(COUNTROWS(Sales), ALL(Cat), Sales[Qty] = l)))",
    ),
    // a count and zero added up, not compared
    (
        1_003,
        "EVALUATE SUMMARIZECOLUMNS(Cat[Rank], \"n\", (VAR l = SELECTEDVALUE(Cat[Rank]) \
         RETURN CALCULATE(COUNTROWS(Sales), ALL(Cat), Sales[Qty] = l) + 0))",
    ),
    // an expression of texts with a variable that is a table
    (
        1_000,
        "EVALUATE ADDCOLUMNS(VALUES(Sales[Tag]), \"a\", VAR t = VALUES(Sales[Qty]) VAR n = COUNTROWS(t) + 1 \
         RETURN UPPER(Sales[Tag]) & n)",
    ),
    // a part that gives blanks and errors alone: its marks are those of the rows, not of its values
    (
        635_037_104,
        "EVALUATE DISTINCT(SELECTCOLUMNS(Sales, \"g0\", \
         IFERROR(COALESCE(SUBSTITUTE(BLANK(), RELATED(Prod[Name]), \"\"), REPT(Sales[Tag], -1)), \"error\")))",
    ),
    // more rows under all the cells than a join makes at once
    (
        1_000,
        "EVALUATE ADDCOLUMNS(CROSSJOIN(VALUES(Cal[Date]), VALUES(Sales[Tag])), \"a\", VAR m = CALCULATE(AVERAGE(Sales[Qty])) \
         RETURN CALCULATE(SUM(Sales[Qty]), ALL(Cal[Date]), KEEPFILTERS(Sales[Qty] > m)))",
    ),
    // two filters of one table that no row of it has together, and that do not reach the facts
    (
        302_175,
        "EVALUATE GENERATE(VALUES(Team[Size]), CALCULATETABLE(ADDCOLUMNS(ALL(Team[Tag]), \"n\", \
         CALCULATE(COUNTROWS(FILTER(VALUES(Cal[Month]), CALCULATE([Held]) > 3))))))",
    ),
    // rows that lead to several members, and the columns of a table made for no row
    (
        124_095,
        "EVALUATE SUMMARIZECOLUMNS(Sales[Ship], \"a\", MINX(FILTER(VALUES(Info[Grade]), CALCULATE(AVERAGE(Sales[Qty])) > 2), CALCULATE(SUM(Sales[Weight]), ALL(Cat[Key]))))",
    ),
    (
        114_096,
        "EVALUATE GENERATE(VALUES(Team[Size]), \
         TOPN(2, CALCULATETABLE(ADDCOLUMNS(VALUES(Cat[Name]), \"x\", [Net])), [x], ASC))",
    ),
    // members told by the rows of the facts, some without a value in the cell
    (
        771_024,
        "EVALUATE ADDCOLUMNS(VALUES(Cal[Date]), \"a\", CALCULATE(VAR limit = [Units] RETURN MINX(ADDCOLUMNS(SUMMARIZE(Sales, Cat[Name]), \"x\", IF(ISBLANK(CALCULATE(MAX(Sales[Weight]), REMOVEFILTERS(Sales[Paid]))), 1, limit)), [x])))",
    ),
    // a row that leads to several members is in the sum of each
    (
        6_848_006,
        "EVALUATE ROW(\"a\", SUMX(ADDCOLUMNS(VALUES(Team[Size]), \"x\", CALCULATE(COUNT(Sales[Weight]))), [x]))",
    ),
    // rows without a grade again, their members' sums added up
    (
        4_711_012,
        "EVALUATE SUMMARIZECOLUMNS(Prod[Price], FILTER(ALL(Sales[Qty]), Sales[Qty] > 1), FILTER(ALL(Sales[Paid]), NOT(ISBLANK(Sales[Paid]))), \"a\", SUMX(VALUES(Info[Grade]), CALCULATE(SUM(Sales[Weight]))))",
    ),
    // an amount for some members and a plain number for others, folded by an iterator around
    (
        12_965_086,
        "EVALUATE ADDCOLUMNS(VALUES(Sales[Paid]), \"a\", CALCULATE(VAR limit = [Units] RETURN MINX(ADDCOLUMNS(VALUES(Prod[Price]), \"x\", CALCULATE(MINX(FILTER(VALUES(Cat[Name]), CALCULATE(DISTINCTCOUNT(Sales[Weight])) > 3), COALESCE(IF(CALCULATE(AVERAGE(Sales[Amount]), REMOVEFILTERS(Cal[Month])) > 0, [Net]), 4)))), [x])))",
    ),
    // members listed in a cell, their values under another value of the cell's own column
    (
        8_940_400_005,
        "EVALUATE SUMMARIZECOLUMNS(Cat[Name], \"a\", SUMX(ALL(Cat[Name]), COUNTX(VALUES(Prod[Id]), CALCULATE(SUM(Sales[Qty])))))",
    ),
    // members told by the facts of the cell, their values by those of every cell
    (
        725_783_295,
        "EVALUATE ADDCOLUMNS(VALUES(Cal[Date]), \"a\", CALCULATE(VAR limit = [Units] RETURN AVERAGEX(SUMMARIZE(Sales, Prod[Price]), CALCULATE(SUM(Sales[Weight]), REMOVEFILTERS(Cal[Date])))))",
    ),
    // the error of a column nobody reads is the table's
    (
        1_000,
        "DEFINE VAR p = SELECTCOLUMNS(Sales, \"g0\", EDATE(Sales[Ship], 1), \"g1\", MID(Sales[Tag], -1, 1)) \
         EVALUATE DISTINCT(SELECTCOLUMNS(p, \"g0\", [g0]))",
    ),
    // a function asked of the evaluator by value: a row in error is not the row without a text
    (
        202_072,
        "DEFINE VAR p = SELECTCOLUMNS(FILTER(Sales, LOWER(Sales[Tag]) IN {\"ab\", \"X\", BLANK()}), \"g0\", 1, \
         \"g1\", ISEVEN(LEN(MID(RELATED(Cat[Name]), 1 + ABS(Sales[Qty]), 1))) * 1) \
         EVALUATE GROUPBY(p, [g0], \"a0\", COUNTX(CURRENTGROUP(), 1))",
    ),
    // a second blank among truths, held one by one
    (
        8_512_990_095,
        "EVALUATE SUMMARIZECOLUMNS(Cal[Year], Sales[Paid], \"s\", IF(ISBLANK(SELECTEDVALUE(Sales[Paid])), 7, [Units]))",
    ),
    // (of the coverage model) a cell's own value that a filter beside it leaves out
    (
        8_940_400_005,
        "EVALUATE SUMMARIZECOLUMNS(Cal[Date], \"a\", CALCULATE(MAX(Cal[Year]), KEEPFILTERS(FILTER(Cal, Cal[Year] > 9999))))",
    ),
    // whole numbers in the place of amounts, in a column that a group reads, are amounts
    (
        821_652_041,
        "DEFINE VAR p = SELECTCOLUMNS(Sales, \"g\", Sales[Tag], \"v\", IFERROR(Sales[Qty], RELATED(Prod[Price]))) \
         EVALUATE GROUPBY(p, [g], \"a\", AVERAGEX(CURRENTGROUP(), [v]), \"s\", SUMX(CURRENTGROUP(), [v]))",
    ),
    // the least of a number and an amount that tie is the first member's
    (
        764_918_037,
        "EVALUATE ADDCOLUMNS(VALUES(Cat[Key]), \"a\", CALCULATE(MINX(VALUES(Info[Grade]), IF(ISBLANK(Info[Grade]), 2, CURRENCY(2)))))",
    ),
    // a whole number in the place of an error among amounts is an amount: the average is one, whatever the rows of the cell
    (
        764_918_037,
        "EVALUATE SUMMARIZECOLUMNS(Sales[Prod], \"a\", AVERAGEX(VALUES(Sales[Tag]), IFERROR(CALCULATE(SUM(Sales[Amount])) / \
         CALCULATE(COUNT(Sales[Qty])), 0)), \"b\", AVERAGEX(Sales, IFERROR(Sales[Qty], Sales[Amount])))",
    ),
    // days that filter a table by two ways let a row in by one day on each, not by the same
    (
        8_940_800_005,
        "EVALUATE SUMMARIZECOLUMNS(Cat[Rank], Cal[Year], \"a\", CALCULATE(COUNTROWS(VALUES(Stock[Prod])), CROSSFILTER(Sales[Prod], Prod[Id], BOTH), FILTER(ALL(Cal[Date]), Cal[Date] >= MIN(Sales[Date]) && Cal[Date] > MIN(Cal[Date]) - 40)))",
    ),
];

/// The same, over models whose rows lead to several members ([`several`]), held to roles (`true`) or not.
const KEPT_LED: &[(u64, bool, &str)] = &[
    // under a role that hides the blank product, a filter of pairs without a row lets in the sales that have none
    (
        91_567_233_017,
        true,
        "EVALUATE SUMMARIZECOLUMNS(Prod[Id], \"v\", CALCULATE(COUNTROWS(Sales), INDEX(-2, SUMMARIZE(Sales, Prod[Cat], Cal[Month]), \
         ORDERBY(Prod[Cat], Cal[Month]), PARTITIONBY(Prod[Cat]))))",
    ),
    // a table asked cell by cell that has a row in none of them has its columns all the same
    (
        89_888_522_050,
        false,
        "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", COUNTROWS(DISTINCT(UNION(CALCULATETABLE(VALUES(Sales[Tag]), \
         FILTER(ALL(Cal), Cal[Date] < MIN(Cal[Date]))), VALUES(Sales[Tag])))))",
    ),
    // a window without a relation is of what the question shows, not of the rows around it
    (
        800_001_008,
        false,
        "EVALUATE ADDCOLUMNS(VALUES(Cal[Month]), \"v\", SUMX(WINDOW([Lines] - 2, ABS, MAX(Cal[Month]) - 3, ABS, \
         ORDERBY(Prod[Cat]), LAST, PARTITIONBY(Prod[Id])), SUM(Sales[Qty])))",
    ),
    // the blank that rows without a match lead to is a member of a table that has no row, or none that a role shows
    (
        750_001_006,
        true,
        "EVALUATE SUMMARIZE(FILTER(Sales, Sales[Qty] > 0), ROLLUP(Prod[Name]), \"v0\", COUNTROWS(Sales) + SUM(Sales[Qty]), \
         \"v1\", COUNTROWS(VALUES(Prod[Cat])))",
    ),
    // `ALLSELECTED` of a table goes back to its rows that the rows iterated lead to
    (
        760_001_011,
        false,
        "EVALUATE SUMMARIZECOLUMNS(Cal[Year], Cal[Month], \"v\", SUMX(TOPN(5, Sales, Sales[Weight], DESC, Sales[Qty], DESC, \
         Sales[Amount]), CALCULATE(SUM(Stock[Level]), ALLSELECTED(Prod))))",
    ),
    // a constant by what it is made of, not only a literal, is matched as the column stores its texts
    (
        202_086,
        false,
        "EVALUATE SELECTCOLUMNS(FILTER(Sales, Sales[Tag] == COALESCE(\"é\", \"é\")), \"t\", Sales[Tag])",
    ),
    // a condition that holds of a blank lets in the unmatched rows only where a blank is one of the values
    (
        302_164,
        false,
        "EVALUATE ADDCOLUMNS(CROSSJOIN(VALUES(Team[Size]), VALUES(Sales[Paid])), \"a\", CALCULATE(SUMX(VALUES(Sales[Paid]), \
         VAR m = CALCULATE(MAX(Stock[Level])) RETURN CALCULATE([Shipped], KEEPFILTERS(Stock[Level] >= m - 1))), \
         CROSSFILTER(Prod[Cat], Cat[Key], BOTH), CROSSFILTER(Stock[Prod], Prod[Id], BOTH)))",
    ),
    (
        402_189,
        true,
        "EVALUATE CALCULATETABLE(ADDCOLUMNS(VALUES(Team[Squad]), \"w\", VAR m = CALCULATE(MAX(Cat[Rank])) \
         RETURN CALCULATE([Units], KEEPFILTERS(Cat[Rank] >= m - 0))), Plans[Month] = 7)",
    ),
    // a value that its column does not hold hides nothing of a table the column does not filter
    (
        302_248,
        false,
        "EVALUATE ADDCOLUMNS(VALUES(Sales[Prod]), \"a\", CALCULATE(SUMX(VALUES(Sales[Qty]), VAR m = CALCULATE(MAX(Team[Size])) \
         RETURN CALCULATE([Held], Team[Size] == m - 1)), CROSSFILTER(Stock[Prod], Prod[Id], BOTH), \
         CROSSFILTER(Sales[Prod], Prod[Id], NONE)))",
    ),
    // a cell that sees nothing and one that sees something may have the same codes
    (
        603_098,
        false,
        "EVALUATE ADDCOLUMNS(VALUES(Cal[Month]), \"a\", CALCULATE(SUMX(VALUES(Cat[Rank]), VAR m = CALCULATE(MAX(Cat[Rank])) \
         RETURN CALCULATE(SUM(Sales[Qty]), KEEPFILTERS(Cat[Rank] == m - 0))), CROSSFILTER(Stock[Prod], Prod[Id], BOTH)))",
    ),
    // a row that several of its members let in is counted once
    (
        302_316,
        false,
        "EVALUATE ADDCOLUMNS(CROSSJOIN(VALUES(Cal[Year]), VALUES(Cal[Month])), \"a\", CALCULATE(SUMX(VALUES(Cal[Month]), \
         VAR m = CALCULATE(MAX(Team[Size])) RETURN CALCULATE(COUNTROWS(Sales), KEEPFILTERS(Team[Size] < m - 2)))))",
    ),
    // the blank row is seen under the members that the unmatched rows lead to
    (
        302_108,
        false,
        "EVALUATE ADDCOLUMNS(VALUES(Team[Squad]), \"a\", CALCULATE(COUNTROWS(VALUES(Prod[Id]))))",
    ),
    // rows kept as a filter are seen though a role hides the member they lead to: alone, where two such filters meet, and
    // where another filter meets them
    (
        536_702_041,
        true,
        "EVALUATE SUMMARIZECOLUMNS(Sales[Prod], Prod[Id], \"a\", VAR m = CALCULATE(MIN(Cat[Rank])) + 2 RETURN \
         CALCULATE(SUMX(Sales, Sales[Qty] * 2), FILTER(Sales, Sales[Qty] > 0 && Sales[Weight] = m), \
         FILTER(Sales, Sales[Qty] > 1 && Sales[Amount] <> m)))",
    ),
    (
        536_702_041,
        true,
        "EVALUATE ROW(\"a\", CALCULATE(SUMX(Sales, LEN(Sales[Tag])), Sales))",
    ),
    (
        536_702_041,
        true,
        "EVALUATE ROW(\"a\", CALCULATE(SUMX(Sales, LEN(Sales[Tag])), FILTER(Sales, Sales[Qty] > 0), VALUES(Prod[Id])))",
    ),
    // the facts whose product a role hides are of no member that its table lists
    (
        648_574_020,
        true,
        "EVALUATE ROW(\"a\", COUNTROWS(FILTER(VALUES(Prod[Name]), CALCULATE(MAX(Sales[Amount])) > 0)), \"b\", MAXX(VALUES(Prod[Name]), CALCULATE(COUNTROWS(Sales))))",
    ),
    // a cell without a row of its own sees the facts without a match through the blank row between them
    (
        619_962_018,
        false,
        "EVALUATE ADDCOLUMNS(CROSSJOIN(VALUES(Sales[Qty]), VALUES(Sales[Tag])), \"a\", CALCULATE(SUMX(VALUES(Cat[Rank]), CALCULATE([Held])), CROSSFILTER(Stock[Date], Cal[Date], BOTH)))",
    ),
    // the blank row that a role hides counts in the filters of `CALCULATE`
    (
        840_001_012,
        true,
        "EVALUATE SUMMARIZECOLUMNS(Prod[Cat], \"v\", CALCULATE([Units], VALUES(Prod)))",
    ),
    (
        840_001_012,
        true,
        "EVALUATE ROW(\"v\", COUNTROWS(VALUES(Prod[Cat])), \"w\", CALCULATE([Units], VALUES(Prod[Cat])), \"x\", \
         CALCULATE([Units], FILTER(VALUES(Prod), [Units] > 5)))",
    ),
    // the rows of a `ROLLUP` come by the place where the rows first have each value, the last column first
    (
        850_001_013,
        true,
        "EVALUATE ROW(\"v\", CONCATENATEX(SUMMARIZE(Sales, Sales[Paid], ROLLUP(Prod[Cat]), \"n\", SUM(Sales[Qty])), \
         Prod[Cat], \"-\", Prod[Cat]))",
    ),
    (
        850_001_013,
        true,
        "EVALUATE ROW(\"v\", CONCATENATEX(SUMMARIZE(Sales, Sales[Tag], ROLLUPGROUP(Prod[Cat], Sales[Paid])), \
         Prod[Cat] & Sales[Paid] & Sales[Tag], \"-\"))",
    ),
    // values all blank keep the rows without a match, which a role may leave where it hides the blank row
    (
        880_001_004,
        true,
        "EVALUATE SUMMARIZECOLUMNS(Cal[Month], \"v\", CALCULATE([Units], SUMMARIZE(Sales, Prod[Cat], Prod[Name])))",
    ),
    // the first key of `TOPN` tells amounts apart that a double does not
    (
        54_285_804_011,
        true,
        "DEFINE VAR p = SUMMARIZECOLUMNS(Sales[Paid], Sales[Ship], FILTER(ALL(Sales[Qty]), Sales[Qty] > 1), \"a0\", SUM(Sales[Amount])) \
         EVALUATE TOPN(2, FILTER(p, Sales[Paid] = FALSE()), [a0], DESC)",
    ),
];

/// The same with the models of the drawn queries ([`wider`]).
const KEPT_WIDER: &[(u64, &str)] = &[
    // (members without a sale, by the column of a many-to-many relationship: G1427)
    (
        7_719_031_000,
        "EVALUATE SUMMARIZECOLUMNS(Sales[Tag], \"a\", COUNTROWS(FILTER(Team, ISBLANK(CALCULATE(SUM(Sales[Qty]))))))",
    ),
    // members whose number is another in each cell, each cell's counted apart
    (
        141_033_473_006,
        "EVALUATE SUMMARIZECOLUMNS(Cal[Date], \"a\", VAR a = FILTER(VALUES(Sales[Tag]), [Units] > 0) VAR b = DISTINCT(Sales[Tag]) \
         RETURN COUNTROWS(EXCEPT(a, b)) + 10 * COUNTROWS(INTERSECT(b, a)))",
    ),
    // two texts that have one place in an order (`fi` and its ligature) come as the relation of a window has them
    (
        760_001_002,
        "EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(Cal[Year], \"sub\"), \"v\", CALCULATE([Shipped], \
         KEEPFILTERS(INDEX(MAX(Cal[Month]) - 3, VALUES(Sales[Tag]), ORDERBY([Before], Sales[Tag])))))",
    ),
    // a table held by a variable of the expression filters a grouping
    (
        730_001_000,
        "EVALUATE ROW(\"v\", VAR t = VALUES(Cal[Month]) RETURN SUMX(SUMMARIZECOLUMNS(Cal[Month], t, \"@x\", \
         DISTINCTCOUNT(Sales[Tag])), [@x]))",
    ),
    // an amount past the largest there is, of the rows of a table read in one pass, is an error
    (
        7_002_142,
        "EVALUATE ROW(\"b\", SUMX(Sales, (Sales[Amount] + Sales[Amount])))",
    ),
    // the error of a column made is the table's, though a condition drops its row afterwards
    (
        7_005_012,
        "DEFINE VAR p = FILTER(SELECTCOLUMNS(Sales, \"g0\", RELATED(Cat[Name]), \"g1\", MID(Sales[Tag], 1 + ABS(Sales[Weight]), 2), \
         \"n\", Sales[Qty]), NOT(CONTAINSSTRING([g0], [g0]))) EVALUATE GROUPBY(p, [g1], \"k\", COUNTX(CURRENTGROUP(), 1))",
    ),
    // rows as filters around the cells of a visual, where nothing beneath them turns a relationship on or off
    (
        8_934_864_051,
        "EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS(Sales[Prod], \"v0\", COUNTROWS(VALUES(Cat[Rank])) - [Net]), \
         FILTER(Sales, Sales[Qty] > 0)) ORDER BY Sales[Prod]",
    ),
    (
        8_934_864_051,
        "EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS(Cal[Year], TREATAS({\"ab\", \"x\"}, Sales[Tag]), \"v0\", [Net], \"v1\", COUNTROWS(Prod)), \
         FILTER(Sales, Sales[Qty] > 0), KEEPFILTERS(FILTER(Sales, Sales[Amount] >= 1))) ORDER BY Cal[Year]",
    ),
    // a column of another table, compared as the rows are read: by the relationship, not by the rows of that table
    (
        141_033_473_002,
        "EVALUATE SUMMARIZECOLUMNS(Sales[Qty], Team[Tag], \"a\", VAR d = CALCULATE(MAX(Sales[Date])) \
         RETURN CALCULATE(SUM(Sales[Amount]), Cal[Date] <= d))",
    ),
    // a condition on the column that tells the cells: a cell whose value does not meet it sees nothing, listed or not
    (
        91_010,
        "EVALUATE ADDCOLUMNS(VALUES(Cal[Date]), \"a\", CALCULATE(SUMX(VALUES(Cat[Name]), \
         VAR d = CALCULATE(MAX(Sales[Date])) RETURN CALCULATE(DISTINCTCOUNT(Sales[Tag]), KEEPFILTERS(Cal[Date] > d)))))",
    ),
    // lists of values of cells that no column tells apart
    (
        141_033_473_003,
        "EVALUATE ADDCOLUMNS(VALUES(Cal[Date]), \"a\", CALCULATE(VAR d = CALCULATE(MAX(Sales[Date])) \
         RETURN CALCULATE(AVERAGE(Sales[Qty]), Cal[Date] < d)))",
    ),
    // the values of a column in a cell are those that rows hold there, whatever else the store lists
    (
        141_033_473_018,
        "EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"a\", COUNTX(VALUES(Sales[Ship]), \
         MINX(FILTER(Sales, NOT(Sales[Tag] IN {\"ab\", \"X\", BLANK()})), Sales[Qty])))",
    ),
    // texts of one place in the order that are not one value tell rows apart
    (
        502_031,
        "DEFINE VAR p = SUMMARIZECOLUMNS(Cat[Key], Sales[Tag], \"a0\", [Held]) EVALUATE ADDCOLUMNS(p, \"r\", \
         ROWNUMBER(p, ORDERBY([a0], DESC, Sales[Tag], ASC), PARTITIONBY(Cat[Key])))",
    ),
    // the first member that is an error is the first in the evaluator's order of the members, not in that of the facts
    (
        501_020,
        "EVALUATE ADDCOLUMNS(VALUES(Cal[Date]), \"a\", CALCULATE(COUNTROWS(FILTER(TOPN(2, VALUES(Sales[Prod]), \
         CALCULATE(SUMX(Sales, VALUE(Sales[Tag]))), DESC), CALCULATE(AVERAGE(Sales[Qty])) > 5))))",
    ),
    // truths of a column under rows given as filters: an iterator refuses them, `MAX` and `COUNT` of a column do not
    (
        68_148_908_004,
        "EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"a\", CALCULATE(CALCULATE(COUNTROWS(Sales) + 1, FILTER(VALUES(Sales), \
         Sales[Paid] == MAX(Sales[Paid]))), FILTER(VALUES(Sales), Sales[Paid] == MAX(Sales[Paid]))))",
    ),
    (
        68_148_908_004,
        "EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"a\", CALCULATE(CALCULATE(COUNT(Sales[Paid]) + MIN(Sales[Paid]) + SUM(Sales[Paid]), \
         FILTER(VALUES(Sales), Sales[Qty] == MAX(Sales[Qty]))), FILTER(VALUES(Sales), Sales[Qty] >= 0)))",
    ),
    // members listed by the cell's filter, which the row of an iterator around them replaces
    (
        8_512_990_067,
        "EVALUATE ADDCOLUMNS(VALUES(Prod[Name]), \"a\", CALCULATE(COUNTX(ALL(Prod[Name]), SUMX(VALUES(Team[Size]), CALCULATE(SUM(Sales[Qty]))))))",
    ),
    // an amount whose type a calculation item decides is not guessed from its value
    (
        8_940_203_076,
        "EVALUATE SUMMARIZECOLUMNS(Sales[Prod], \"v0\", DIVIDE([Mean], [Worth]) / 13)",
    ),
    // a value that is a blank for every member, counted under a condition
    (
        7_262_677_096,
        "EVALUATE ADDCOLUMNS(VALUES(Sales[Ship]), \"a\", CALCULATE(COUNTX(FILTER(VALUES(Prod[Name]), CALCULATE(COUNTROWS(Sales)) > 1), CALCULATE([Units], Prod[Name] = \"nothing\"))))",
    ),
    (
        214_118_010,
        "EVALUATE ADDCOLUMNS(VALUES(Sales[Paid]), \"a\", CALCULATE(COUNTX(FILTER(VALUES(Sales[Ship]), \
         CALCULATE(SUM(Sales[Qty])) > 2), CALCULATE(SUM(Prod[Price]), ALL(Sales[Ship])))))",
    ),
    // two amounts that one double stands for have one rank, as they are equal
    (
        70_865_028,
        "DEFINE VAR p = SUMMARIZECOLUMNS(Sales[Qty], Prod[Id], \"a0\", [Mean]) EVALUATE ADDCOLUMNS(p, \"r\", RANK(DENSE, p, ORDERBY([a0], DESC), PARTITIONBY(Sales[Qty])))",
    ),
    // the blank row of a table related one to one leads to the rows without a match of the other as well
    (
        494_619_081,
        "EVALUATE ROW(\"n\", COUNTROWS(CALCULATETABLE(Sales, VALUES(Info))), \"p\", COUNTROWS(FILTER(CALCULATETABLE(Prod, VALUES(Info)), TRUE())))",
    ),
    // a member whose value is a blank constant is not counted
    (
        1_001,
        "EVALUATE SUMMARIZECOLUMNS(Cat[Key], \"a\", COUNTX(FILTER(VALUES(Prod[Name]), [Units] > 0), BLANK()), \"b\", COUNTROWS(Sales))",
    ),
    // a row without a match across a one-to-one relationship is of no member, not of a blank one
    (
        176_712_055,
        "EVALUATE ADDCOLUMNS(VALUES(Info[Grade]), \"a\", CALCULATE(VAR limit = [Share] RETURN COUNTROWS(FILTER(VALUES(Prod[Price]), CALCULATE(SUM(Info[Grade]), KEEPFILTERS(Sales[Tag] = \"ab\")) > limit))))",
    ),
    // the one row of a table is the blank one that unmatched rows lead to: a condition on it is met by their rows
    (
        65_144_530_090,
        "EVALUATE ROW(\"x\", COUNTROWS(CALCULATETABLE(Sales, FILTER(VALUES(Info), Info[Grade] == MAX(Info[Grade])))))",
    ),
    // a cell of a visual whose value a filter given as rows leaves out sees nothing
    (
        1_001,
        "EVALUATE SUMMARIZECOLUMNS(Cat[Key], \"a\", CALCULATE(COUNTROWS(Cat), KEEPFILTERS(FILTER(Sales, Sales[Qty] = 987654321))), \"n\", 1)",
    ),
];

/// The seed of a model, how it is drawn from it, whether the plan takes the query, and the query.
type Beside = (u64, fn(&mut Rng) -> Data, bool, &'static str);

/// Queries over the model beside each, whatever its seed.
const KEPT_BESIDE: &[Beside] = &[
    // (no row of the facts as the filter of a grouping made in each cell: what they lead to has none either, G1427)
    (
        50_112_877_003,
        wider,
        true,
        "EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(Prod[Name], \"t0\", Sales[Paid], \"t1\"), TREATAS({1, 2, 3}, Sales[Qty]), \
         \"b\", COUNTROWS(SUMMARIZECOLUMNS(Prod[Cat], Sales, \"@x\", AVERAGE(Info[Grade]))))",
    ),
    // a member that a filter on two columns does not list has rows once its own value replaces that column there (G944)
    (
        679_244_066,
        coverage,
        true,
        "EVALUATE ADDCOLUMNS(VALUES(Cat[Key]), \"a\", CALCULATE(AVERAGEX(VALUES(Sales[Tag]), [Units]), \
         FILTER(ALL(Sales[Qty], Sales[Tag]), Sales[Qty] <= 2.0 || Sales[Tag] = \"01\"), USERELATIONSHIP(Sales[Ship], Cal[Date])))",
    ),
    // a percentile out of range in the only cell there is, written or computed, is that cell's error, not the question's
    (
        486_330_006,
        plain,
        true,
        "EVALUATE ADDCOLUMNS(Prod, \"a\", IFERROR(PERCENTILE.EXC(Sales[Amount], 1), -7))",
    ),
    (
        141_033_473_006,
        plain,
        true,
        "EVALUATE ROW(\"a\", IFERROR(PERCENTILE.EXC(Sales[Qty], DIVIDE(1, 1 + COUNTROWS(Sales))), -7))",
    ),
    // constants looked for in the rows of a table are compared with its texts as they are stored
    (
        585_972_048,
        plain,
        true,
        "EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"u\", [Lines], \"a\", ((\"é\", 1) IN SUMMARIZE(Sales, Sales[Tag], \
         Sales[Qty])) * 1)",
    ),
    // a percentile's error where the cells are told by a column that does not reach the table
    (
        627_440_008,
        plain,
        true,
        "EVALUATE ADDCOLUMNS(VALUES(Plans[Month]), \"a\", CALCULATE(IFERROR(PERCENTILE.INC(Sales[Weight], \
         DIVIDE(MAX(Sales[Qty]), 5)), -1)))",
    ),
    // the average of every value is that of its exact sum, whatever the order of the rows
    (
        141_033_473_002,
        plain,
        true,
        "EVALUATE ADDCOLUMNS(Prod, \"a\", CALCULATE(IFERROR(AVERAGEA(Sales[Amount]), -7)))",
    ),
    // a `FILTER` in a `FILTER`: the average of the outer condition is of all the rows, not of those the inner one keeps
    (
        8_201_113_074,
        coverage,
        true,
        "EVALUATE ROW(\"v\", CALCULATE([Units], FILTER(FILTER(Sales, Sales[Qty] IN {1, 2} && Sales[Weight] > \
         AVERAGE(Sales[Qty])), Sales[Qty] > AVERAGE(Sales[Qty]) || Sales[Weight] < MAX(Cal[Month]))))",
    ),
    // a blank that every member gives is counted for none
    (
        6_697_396_025,
        coverage,
        true,
        "EVALUATE ROW(\"v\", COUNTX(FILTER(VALUES(Prod[Name]), [Units] > 0), MAX(Info[Grade])))",
    ),
    // two filters made of the same rows are still rows where they meet, which another relationship does not lead elsewhere
    (
        141_033_473_001,
        wider,
        true,
        "EVALUATE ROW(\"a\", CALCULATE([Shipped], FILTER(Sales, Sales[Qty] > 0), FILTER(Sales, Sales[Qty] > 1)))",
    ),
    // each table given as a filter is judged by itself: the second fails in rows that the first does not keep
    (
        56_250_834_006,
        wider,
        true,
        "EVALUATE SUMMARIZECOLUMNS(Sales[Ship], FILTER(ALL(Cat[Name]), NOT(ISBLANK(Cat[Name]))), \"a\", \
         CALCULATE(AVERAGEX(Sales, Sales[Qty] + 1), FILTER(FILTER(Sales, RELATED(Cat[Name]) <> RELATED(Cat[Name])), \
         Sales[Qty] = Sales[Qty]), FILTER(FILTER(Sales, CONTAINSSTRING(Sales[Tag], RELATED(Prod[Name]))), \
         RELATED(Cat[Name]) == 1)))",
    ),
    // columns of several tables are one filter, that `ALLSELECTED` of one of them restores whole
    (
        890_001_010,
        plain,
        true,
        "EVALUATE ADDCOLUMNS(TREATAS({(\"K0\", 1), (\"é\", 2), (\"k1\", 3)}, Prod[Cat], Cal[Month]), \"v\", \
         CALCULATE(SUM(Sales[Qty]), ALLSELECTED(Prod)))",
    ),
    // the error of a day that is not the last with a value is not read
    (
        900_001_008,
        coverage,
        true,
        "EVALUATE SUMMARIZECOLUMNS(Sales[Ship], Sales[Tag], \"v0\", LASTNONBLANKVALUE(Cal[Date], [Net]))",
    ),
    (
        900_001_008,
        coverage,
        true,
        "EVALUATE SUMMARIZECOLUMNS(Sales[Ship], Sales[Tag], \"v0\", CALCULATE(COUNTROWS(Sales), FIRSTNONBLANK(Cal[Date], [Net])))",
    ),
    // the rows of a group replace what the rows around filter, in the columns their table leads to
    (
        44_271_948_042,
        plain,
        true,
        "EVALUATE ADDCOLUMNS(VALUES(Cal[Year]), \"v\", CONCATENATEX(SUMMARIZE(Sales, Sales[Paid], ROLLUP(Prod[Cat]), \"n\", \
         SUM(Sales[Qty])), [n] & \"\", \"|\"))",
    ),
    (
        44_271_948_042,
        plain,
        true,
        "EVALUATE ADDCOLUMNS(VALUES(Cal[Year]), \"v\", SUMX(SUMMARIZE(Sales, Prod[Cat], \"n\", SUM(Sales[Qty])), [n]))",
    ),
    // several columns of a table are restored by `ALLSELECTED` of one of them as the rows they are, not value by value
    (
        60_637_414_012,
        plain,
        true,
        "EVALUATE ADDCOLUMNS(VALUES(Prod[Cat]), \"v\", SUMX(TREATAS({(\"K0\", \"ab\"), (\"k1\", \"x\"), (\"K2 B\", \"é\")}, \
         Prod[Cat], Prod[Name]), CALCULATE(MAX(Sales[Weight]), ALLSELECTED(Prod[Cat]))))",
    ),
    // a column that no row around has is an error where it is read, and nowhere else
    (
        710_001_000,
        plain,
        true,
        "EVALUATE ROW(\"a\", IF(FALSE(), Sales[Tag], 1), \"b\", IFERROR(Sales[Tag], 2), \"c\", IFERROR([Tag], 3))",
    ),
    (710_001_000, plain, true, "EVALUATE ROW(\"a\", Sales[Tag])"),
    // the average of amounts beside decimal numbers is a decimal number (G938)
    (
        676_082_063,
        plain,
        true,
        "EVALUATE SUMMARIZECOLUMNS(Sales[Qty], \"a\", VAR limit = [Units] RETURN AVERAGEX(VALUES(Cal[Year]), \
         IF(CALCULATE(COUNTROWS(Sales)) > 4, DIVIDE([Mean], CALCULATE(COUNTROWS(Sales))), \
         COALESCE(CALCULATE(SUM(Sales[Amount])), 3))))",
    ),
    // a variable of the row that holds a table filters what each row of the iterator asks (G938)
    (
        524_581_049,
        |r| several(r, true),
        true,
        "EVALUATE ROW(\"v\", VAR t = VALUES(Prod[Cat]) RETURN SUMX(SUMMARIZECOLUMNS(Prod[Cat], t, \"@x\", \
         DISTINCTCOUNT(Sales[Tag])), [@x]))",
    ),
    // and where there is one table for each cell, that of the cell does
    (
        141_033_473_008,
        |r| several(r, true),
        true,
        "EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(Sales[Tag], \"sub\"), \"v\", VAR t = VALUES(Sales[Tag]) RETURN \
         SUMX(SUMMARIZECOLUMNS(Sales[Tag], t, \"@x\", MIN(Prod[Price])), [@x]))",
    ),
    // the row replaces a filter that keeps no row of its table (G938)
    (
        524_581_060,
        coverage,
        true,
        "EVALUATE ROW(\"a\", CALCULATE(SUMX(ALL(Sales), CALCULATE(COUNTROWS(Sales))), FILTER(Sales, FALSE())))",
    ),
    // in a condition on a column a measure, `CALCULATE` and a function of dates see the row's value alone
    // (https://learn.microsoft.com/dax/calculate-function-dax, context transition)
    (
        7,
        plain,
        true,
        "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Sales[Qty]), Sales[Qty] <= [Lines])))",
    ),
    (
        7,
        plain,
        true,
        "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), Cal[Date] = LASTDATE(Cal[Date])))",
    ),
    (
        3,
        |r| several(r, true),
        true,
        "EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"a\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Cal[Date]), Cal[Date] >= \
         LASTNONBLANK(Cal[Date], CALCULATE([Units])))))",
    ),
    // `TOPN` without an order gives as many rows as it is asked (https://learn.microsoft.com/dax/topn-function-dax)
    (7, plain, true, "EVALUATE ROW(\"n\", COUNTROWS(TOPN(2, Sales)))"),
    // columns added to the rows of a table take nothing from what these filter
    (
        880_101_036,
        |r| several(r, true),
        true,
        "EVALUATE SUMMARIZECOLUMNS(ADDCOLUMNS(FILTER(Sales, Sales[Qty] > 2), \"@x\", 1), \"a\", COUNTROWS(VALUES(Cal[Year])))",
    ),
    // the rows of a variable of the query lead to others by the relationships in use where they filter, as those of any other
    (
        880_101_555,
        whole_of_them,
        true,
        "DEFINE VAR q0 = FILTER(Sales, Sales[Paid] = FALSE()) EVALUATE ROW(\"a0\", CALCULATE(COUNTROWS( \
         SUMMARIZECOLUMNS(Cal[Month], q0, \"@x\", MAX(Sales[Amount]))), USERELATIONSHIP(Sales[Ship], Cal[Date])))",
    ),
    // `ALLSELECTED` goes back to the filters around, kept or not
    (
        880_101_366,
        whole_of_them,
        true,
        "EVALUATE ADDCOLUMNS(VALUES(Prod[Cat]), \"a0\", CALCULATE(COUNTROWS(Sales), KEEPFILTERS(ALLSELECTED(Team[Tag]))))",
    ),
    // amounts made in the rows are added up as amounts
    (
        5,
        coverage,
        true,
        "EVALUATE ROW(\"v\", SUMX(Sales, CURRENCY(Sales[Amount]) * Sales[Qty]))",
    ),
    // a text has no place beside a number, unless a key before it tells the two rows apart
    (
        7,
        plain,
        true,
        "EVALUATE ROW(\"c\", CONCATENATEX(DATATABLE(\"k\", INTEGER, {{1}, {2}, {3}}), [k], \",\", IF([k] = 2, \"a\", [k])))",
    ),
    (
        7,
        plain,
        true,
        "EVALUATE ROW(\"c\", CONCATENATEX(DATATABLE(\"k\", INTEGER, {{1}, {2}, {3}}), [k], \",\", [k], ASC, IF([k] = 2, \"a\", [k])))",
    ),
    // rows as a filter let in what has no match, whether or not the column has a blank of its own
    (
        880_401_147,
        whole_of_them,
        true,
        "EVALUATE CALCULATETABLE(ROW(\"a0\", SUMX(Sales, 3)), Stock)",
    ),
    // the rows of a variable are read under the filters of what reads them, not under those they were made with
    (
        880_401_561,
        whole_of_them,
        true,
        "EVALUATE ROW(\"a0\", VAR q0 = Sales RETURN CALCULATE(SUMX(q0, COUNTROWS(VALUES(Sales[Paid]))), NOT(Sales[Paid])))",
    ),
    // a table with subtotals keeps the levels of its rows through what takes it whole
    (
        5,
        coverage,
        true,
        "EVALUATE ROW(\"n\", COUNTROWS(CALCULATETABLE(SUMMARIZE(Sales, ROLLUP(Sales[Tag], Sales[Qty])), Sales[Qty] > 1)))",
    ),
    (
        5,
        coverage,
        true,
        "EVALUATE ROW(\"n\", COUNTROWS(UNION(SUMMARIZE(Sales, ROLLUP(Sales[Tag], Sales[Qty])), SUMMARIZE(Sales, ROLLUP(Sales[Tag], Sales[Qty])))))",
    ),
    (
        5,
        coverage,
        true,
        "EVALUATE ROW(\"n\", COUNTROWS(UNION(SUMMARIZE(Sales, ROLLUP(Sales[Tag], Sales[Qty])), ROW(\"a\", \"Z\", \"b\", 1), ROW(\"a\", \"Z\", \"b\", 1))))",
    ),
    (
        5,
        coverage,
        true,
        "EVALUATE ROW(\"n\", COUNTROWS(CROSSJOIN(SUMMARIZE(Sales, ROLLUP(Sales[Tag], Sales[Qty])), {1, 1})))",
    ),
    (
        5,
        coverage,
        true,
        "EVALUATE ROW(\"n\", COUNTROWS(GENERATE(SUMMARIZE(Sales, ROLLUP(Sales[Tag], Sales[Qty])), {1, 1})))",
    ),
    (
        5,
        coverage,
        true,
        "EVALUATE ROW(\"n\", COUNTROWS(GENERATE(SUMMARIZE(Sales, ROLLUP(Sales[Tag], Sales[Qty])), ROW(\"q\", Sales[Tag]))))",
    ),
    (
        5,
        coverage,
        true,
        "EVALUATE ROW(\"n\", COUNTROWS(FILTER(CROSSJOIN(ROW(\"q\", 1), SUMMARIZE(Sales, ROLLUP(Sales[Tag], Sales[Qty]))), [q] = 1 && Sales[Tag] <> \"z\")))",
    ),
    (
        5,
        coverage,
        true,
        "EVALUATE ROW(\"n\", COUNTROWS(UNION(CROSSJOIN(SUMMARIZE(Sales, ROLLUP(Sales[Tag], Sales[Qty])), ROW(\"q\", 1)), GENERATE(SUMMARIZE(Sales, ROLLUP(Sales[Tag], Sales[Qty])), ROW(\"q\", 1)))))",
    ),
    (
        5,
        coverage,
        true,
        "EVALUATE ROW(\"n\", COUNTROWS(SUMMARIZE(Sales, ROLLUP(Sales[Tag], Sales[Qty]), \"x\", Sales[Tag])))",
    ),
    (
        5,
        coverage,
        true,
        "EVALUATE ROW(\"n\", COUNTROWS(SUMMARIZE(Sales, ROLLUP(Sales[Tag], Sales[Qty]), \"x\", ISBLANK(Sales[Qty]))))",
    ),
    (
        5,
        coverage,
        true,
        "EVALUATE ROW(\"n\", SUMX(SUMMARIZE(Sales, ROLLUP(Sales[Tag]), \"s\", SUMX(SUMMARIZE(Sales, ROLLUP(Sales[Qty]), \"x\", ISSUBTOTAL(Sales[Tag])), 1)), [s]))",
    ),
    // the error of a filter of `CALCULATETABLE` is told before that of its table
    (
        41_822_431_073,
        whole_of_them,
        true,
        "EVALUATE ROW(\"a\", SUMX(CALCULATETABLE(SUMMARIZE(Sales, ROLLUP(Cal[Year], Sales[Paid])), \
         FILTER(VALUES(Prod[Name]), COUNTX(Sales, DAY(EDATE(Sales[Ship], 1234567890123456782))) > 3)), 1))",
    ),
    // whole numbers of which some are blank by a branch are added as whole numbers: the evaluators lost the last digit
    (
        1,
        plain,
        true,
        "DEFINE VAR t = DATATABLE(\"n\", INTEGER, {{8999999999999999}, {8999999999999999}, {8999999999999999}}) \
         EVALUATE ROW(\"a\", SUMX(t, IF([n] > 1, [n], BLANK())), \"b\", SUMX(t, SWITCH(TRUE(), [n] > 1, [n], BLANK())))",
    ),
    // too many rows for the cells of an iterator together are made for fewer of them at a time
    (
        36_128_439_186,
        coverage,
        true,
        "EVALUATE ROW(\"v1\", CALCULATE(MAXX(VALUES(Stock[Prod]), [Held]), ALL(Calc), FILTER(ALL(Cal), Cal[Date] <> MAX(Cal[Date]))))",
    ),
    // multiples of amounts are amounts, those of a blank one, a zero, among them: their average is rounded as one
    (
        88_269_788_507,
        coverage,
        true,
        "EVALUATE SUMMARIZECOLUMNS(Sales[Tag], \"a\", AVERAGEX(Sales, CEILING(ABS(Sales[Qty]), ABS(Sales[Amount]))), \
         \"b\", AVERAGEX(Sales, FLOOR(ABS(Sales[Qty]), ABS(Sales[Amount]))), \"c\", AVERAGEX(Sales, MROUND(ABS(Sales[Qty]), ABS(Sales[Amount]))))",
    ),
    // in a model that has calculation groups too, whole numbers beside amounts are averaged as amounts where the evaluators do
    (
        88_269_788_507,
        coverage,
        true,
        "EVALUATE ROW(\"a\", AVERAGEX(Sales, IF(Sales[Qty] > 3, BLANK(), IFERROR(Sales[Qty], Sales[Amount]))), \
         \"b\", AVERAGEX(Sales, IFERROR(Sales[Qty], Sales[Amount])))",
    ),
    // the error of the rows summarized is told before that of a column they do not lead to
    (
        10_762_006_022,
        whole_of_them,
        true,
        "EVALUATE ROW(\"a\", COUNTROWS(SUMMARIZE(FILTER(Sales, Sales[Qty] * Sales[Amount] > 2.0), ROLLUP(Cal[Year], Prod[Cat]), \"x\", 3)))",
    ),
    // an amount times a quotient of amounts is a decimal number: the general evaluator rounded an average of whole ones as an amount
    (
        68_007_104_548,
        coverage,
        true,
        "EVALUATE SUMMARIZECOLUMNS(Info[Grade], Prod[Cat], \"v\", AVERAGEX(Sales, Sales[Amount] * DIVIDE(RELATED(Prod[Price]), RELATED(Prod[Size]))))",
    ),
    // a table of `ALLSELECTED` reads the filters around the iterator by the relationships in use there, not by those used since:
    // several cells, then one alone (what Desktop does is asked in G942)
    (
        68_007_104_049,
        super::super::same_tests::whole_of_them,
        true,
        "EVALUATE SUMMARIZECOLUMNS(Sales[Tag], \"a\", SUMX(SUMMARIZE(Sales, Cal[Year]), CALCULATE(COUNTROWS(ALLSELECTED(Prod[Price])), \
         USERELATIONSHIP(Sales[Ship], Cal[Date]))))",
    ),
    (
        68_007_104_049,
        super::super::same_tests::whole_of_them,
        true,
        "EVALUATE CALCULATETABLE(ROW(\"a\", SUMX(FILTER(VALUES(Cal[Year]), Cal[Year] = 2021), CALCULATE(COUNTROWS(ALLSELECTED(Sales)), \
         USERELATIONSHIP(Sales[Ship], Cal[Date])))), Sales[Tag] = \"1\")",
    ),
    // whole numbers alone, of an amount by its type, have the average of amounts in every group (the arrays gave a decimal number)
    (
        95_160_369_207,
        plain,
        true,
        "EVALUATE SUMMARIZECOLUMNS(Info[Grade], \"a\", AVERAGEX(Sales, IFERROR(Sales[Qty], CURRENCY(1.5))))",
    ),
    // the values of a group are of its rows: a filter on its column and another one stays
    (
        78_870_252_862,
        super::super::same_tests::whole_of_them,
        true,
        "EVALUATE CALCULATETABLE(SUMMARIZE(Sales, Sales[Qty], \"x\", COUNTROWS(Sales)), FILTER(ALL(Sales[Qty], Sales[Tag]), Sales[Qty] = 6 || Sales[Tag] = \"é\"))",
    ),
    (
        78_870_252_862,
        super::super::same_tests::whole_of_them,
        true,
        "EVALUATE SUMMARIZECOLUMNS(Cat[Name], \"a\", SUMX(CALCULATETABLE(SUMMARIZE(Sales, ROLLUP(Sales[Paid], Sales[Qty]), \"x\", COUNTROWS(Sales)), FILTER(ALL(Sales[Qty], Sales[Tag]), Sales[Qty] = 6 || Sales[Tag] = \"é\")), [x]))",
    ),
    // `ALLSELECTED` as a filter of `SUMMARIZECOLUMNS` goes back to the rows of the iterator it is in
    (
        78_870_253_672,
        super::super::same_tests::whole_of_them,
        true,
        "EVALUATE ROW(\"a\", MINX(FILTER(VALUES(Prod[Cat]), Prod[Cat] = \"É\"), COUNTROWS(SUMMARIZECOLUMNS(Prod[Name], ALLSELECTED(Prod[Cat])))))",
    ),
    // `INT` of an amount is one, so that an amount times it is a decimal number
    (
        78_870_253_760,
        super::super::same_tests::whole_of_them,
        true,
        "EVALUATE ROW(\"a\", AVERAGEX(Sales, Sales[Amount] * INT(Sales[Amount])))",
    ),
    // rows without a match, seen beside a list on another table, once the filter they made lost some of its columns
    (
        90_652_362_531,
        super::super::same_tests::whole_of_them,
        true,
        "EVALUATE ROW(\"a\", CALCULATE(COUNTROWS(CALCULATETABLE(CALCULATETABLE(SUMMARIZE(Sales, Sales[Paid]), \
         ALLEXCEPT(Sales, Cat[Name])), VALUES(Team[Tag]))), Sales))",
    ),
    // `ALLSELECTED` in a variable goes back to the filters there are where it is defined, not to those of the visual that reads it
    (
        38_836_855_660,
        super::super::same_tests::whole_of_them,
        true,
        "DEFINE VAR q = TOPN(4, ALLSELECTED(Sales[Tag]), Sales[Tag], ASC) EVALUATE SUMMARIZECOLUMNS(Sales[Paid], \
         FILTER(VALUES(Prod[Cat]), Prod[Cat] >= \"01\"), \"a\", COUNTROWS(q))",
    ),
    // two whole numbers so far apart that the line they are on does not fit (the store of the tests read a row by it)
    (
        21_165_434_005,
        super::super::same_tests::whole_of_them,
        true,
        "EVALUATE SUMMARIZE(FILTER(Sales, Sales[Tag] = \"Zz\"), Sales[Qty])",
    ),
    // an amount and the number it equals, among the values an expression is computed once for, are two
    (
        11_133_789_522,
        super::super::same_tests::whole_of_them,
        true,
        "EVALUATE ROW(\"a\", SUMX(DISTINCT(Calc[Name]), AVERAGEX(ALL(Prod), IF(DISTINCTCOUNT(Sales[Tag]) > BLANK(), DISTINCTCOUNTNOBLANK(Sales[Weight]), [Mean]))))",
    ),
    // the first rows by amounts that a double does not tell apart, with those that tie (the evaluators kept the first ones met)
    (
        46_240_427_108,
        super::super::same_tests::whole_of_them,
        true,
        "EVALUATE ADDCOLUMNS(VALUES(Cal[Year]), \"n\", COUNTROWS(TOPN(2, VALUES(Cal[Month]), [Running])))",
    ),
    // whole numbers past a double added by a calculation item keep their digits (the evaluators did not know the type of the measure)
    (
        46_240_428_508,
        super::super::same_tests::whole_of_them,
        true,
        "EVALUATE SUMMARIZECOLUMNS(Calc[Name], Prod[Cat], \"a\", SUMX(SUMMARIZE(Sales, Prod[Name], Cal[Year]), [Shipped]))",
    ),
];

/// Queries the plan leaves to the evaluator.
const ONE_BY_ONE: &[(u64, &str)] = &[
    // what `ALLEXCEPT` leaves of a row is a blank name, which the sales without a product have as well
    (
        12_050,
        "EVALUATE ROW(\"a\", SUMX(Prod, CALCULATE(COUNT(Sales[Weight]), ALLEXCEPT(Prod, Prod[Name]))))",
    ),
    // rows of the facts as a filter lead where they did, whatever relationship is in use under it
    (
        8_940_121_008,
        "EVALUATE SUMMARIZECOLUMNS(Sales[Ship], Sales[Qty], \"v1\", CALCULATE([Rate], FILTER(FILTER(Sales, Sales[Ship] > Sales[Date] + 3), ISBLANK(Sales[Weight])), USERELATIONSHIP(Sales[Ship], Cal[Date]))) ORDER BY Sales[Ship], Sales[Qty]",
    ),
    (
        8_934_864_051,
        "EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS(Sales[Prod], \"v0\", CALCULATE([Net], USERELATIONSHIP(Sales[Ship], Cal[Date]))), \
         FILTER(Sales, Sales[Qty] > 0)) ORDER BY Sales[Prod]",
    ),
    (
        8_934_864_051,
        "EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS(Sales[Prod], \"v0\", [Shipped]), FILTER(Sales, Sales[Qty] > 0)) \
         ORDER BY Sales[Prod]",
    ),
    // the same where two such filters are one list
    (
        8_983_989_086,
        "EVALUATE ROW(\"v0\", CALCULATE([Shipped], FILTER(Sales, Sales[Tag] <= \"Ab\"), FILTER(Sales, [Lines] * CALCULATE(SELECTEDVALUE(Prod[Price])) <= 0.1)))",
    ),
];

/// Whether the plan's answer is the reference's, but for what is known to differ: a variable that waits to be read
/// is not named by its error, as in the engine as it is.
pub(super) fn as_the_reference(reference: &Answer, got: &Answer, ordered: bool) -> bool {
    match (reference, got) {
        (Err(a), Err(b)) => {
            let unnamed = |e: &str| match e.strip_prefix("VAR ").and_then(|e| e.split_once(": ")) {
                Some((_, e)) => e.to_string(),
                None => e.to_string(),
            };
            unnamed(a) == unnamed(b)
        }
        _ if agree(reference, got, ordered, EXACT) => true,
        _ => false,
    }
}

/// Whether the plan differs from the evaluator on `q` by the types of what is chosen alone: the plan gives a branch the type of
/// its expression, as Power BI Desktop does (G656), and the evaluator, which is not changed, its own. With each result left as it
/// is, the plan is to have the evaluator's answer to the digit.
pub(super) fn only_by_type(s: &mut Session, q: &str, reference: &Answer, ordered: bool) -> bool {
    let names = ["IF", "SWITCH", "COALESCE", "IFERROR", "DIVIDE", "SELECTEDVALUE"];
    let _own = own_types();
    if !names.iter().any(|f| q.contains(f)) {
        return false;
    }
    let got = by_blocks(s, q).0;
    // (the evaluator gives a column of the question one type, and leaves that too)
    as_the_reference(reference, &got, ordered) || as_the_reference(&self::reference(s, q), &got, ordered)
}

/// A table given whole as a filter keeps its own rows, those that match no row across a one-to-one relationship too, by every
/// way (G894).
#[test]
fn a_table_as_a_filter_keeps_its_rows_without_a_match() {
    let mut s = session(&coverage(&mut Rng(8_940_406_041)));
    let q = "EVALUATE ROW(\"alone\", COUNTROWS(FILTER(Info, ISBLANK(RELATED(Prod[Id])))), \"all\", COUNTROWS(Info), \
             \"kept\", CALCULATE(COUNTROWS(Info), Info))";
    for got in three_ways(&mut s, q) {
        let row = got.unwrap()["results"][0]["rows"][0].clone();
        assert!(row["[alone]"].as_f64() > Some(0.0), "{row}");
        assert_eq!(row["[kept]"], row["[all]"], "{row}");
    }
}

/// A row without a match, of a table related one to one, leads to the blank rows further on (G893), on every model drawn.
#[test]
fn a_row_without_a_partner_leads_to_the_blank_rows_further_on() {
    let q = "EVALUATE ROW(\"a\", SUMX(Info, CALCULATE(COUNTROWS(VALUES(Cat[Name])))))";
    let mut wrong = Vec::new();
    for m in 0..40 {
        let mut s = session(&plain(&mut Rng(32_000 + m)));
        let (got, why) = by_blocks(&mut s, q);
        assert_eq!(why, None);
        let (reference, as_is) = (reference(&mut s, q), evaluate(&mut s, q, true));
        if !agree(&reference, &got, false, EXACT) || !agree(&reference, &as_is, false, EXACT) {
            wrong.push((m, reference, got, as_is));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn faults_found_stay_corrected() {
    let mut wrong = Vec::new();
    let mut asked = |seed: u64, d: Data, q: &str, taken: bool| {
        let mut s = session(&d);
        view_as_reader(&mut s, &d);
        let (got, why) = by_blocks(&mut s, q);
        let reference = reference(&mut s, q);
        // (what is left is answered as before the plan, whose words for an error are not the reference's)
        let failed = !taken && reference.is_err() && got.is_err();
        if why.is_none() != taken {
            wrong.push(format!("{seed} {q}\n  taken: {}, {why:?}", why.is_none()));
        } else if !failed
            && !as_the_reference(&reference, &got, false)
            && !only_by_type(&mut s, q, &reference, false)
        {
            wrong.push(format!("{seed} {q}\n  {:?}", apart(&reference, &got, EXACT)));
        }
    };
    type Model = fn(&mut Rng) -> Data;
    let kept: [(_, Model, bool); 3] = [
        (KEPT, plain, true),
        (KEPT_WIDER, wider, true),
        (ONE_BY_ONE, plain, true),
    ];
    for (kept, model, taken) in kept {
        for (seed, q) in kept {
            // (from here on a seed is that of `preview_eval_batch_coverage_tests.rs`)
            let of = if *seed > 8_900_000_000 { coverage } else { model };
            asked(*seed, of(&mut Rng(*seed)), q, taken);
        }
    }
    for (seed, of, taken, q) in KEPT_BESIDE {
        asked(*seed, of(&mut Rng(*seed)), q, *taken);
    }
    for (seed, held, q) in KEPT_LED {
        asked(*seed, several(&mut Rng(*seed), *held), q, true);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// A table of whole numbers with a text beside each.
fn wholes(rows: &[(i64, &str)]) -> Session {
    let rows: Vec<_> = rows.iter().map(|(n, t)| (Some(*n), *t)).collect();
    wholes_or_blanks(&rows)
}

fn wholes_or_blanks(rows: &[(Option<i64>, &str)]) -> Session {
    let mut s = Session::new();
    let mut run = |id: &str, p: serde_json::Value| s.execute(id, &p).unwrap();
    run("model.new", serde_json::json!({"name": "Wholes"}));
    let number = |n: Option<i64>| n.map_or("null".to_owned(), |n| n.to_string());
    let rows: Vec<String> = (rows.iter())
        .map(|(n, t)| format!("{{{}, \"{t}\"}}", number(*n)))
        .collect();
    let m = format!("#table({{\"Qty\", \"Tag\"}}, {{{}}})", rows.join(", "));
    run(
        "table.add",
        serde_json::json!({"name": "T", "partition": {"source_type": "m", "expression": m}}),
    );
    for (name, ty) in [("Qty", "int64"), ("Tag", "string")] {
        run(
            "column.add",
            serde_json::json!({"table": "T", "name": name, "data_type": ty}),
        );
    }
    s
}

/// The first value of the answer of `EVALUATE ROW("a", …)` by the plan, which must take it.
fn value_by_plan(s: &mut Session, x: &str) -> Result<serde_json::Value, String> {
    let (got, why) = by_blocks(s, &format!("EVALUATE ROW(\"a\", {x})"));
    assert_eq!(why, None, "{x}");
    got.map(|v| v["results"][0]["rows"][0]["[a]"].clone())
}

#[test]
fn whole_numbers_past_what_a_double_holds_are_added_as_such() {
    // (each sum is past 2^53 while no number is, then with numbers that are)
    let small = 8_999_999_999_999_999i64;
    for rows in [
        vec![(small, "a"), (small, "a"), (1, "b")],
        vec![(1 << 61, "a"), (1 << 61, "b"), (3, "b")],
    ] {
        let mut s = wholes(&rows);
        let sum: i64 = rows.iter().map(|r| r.0).sum();
        for x in [
            "SUMX(T, T[Qty])",
            "SUMX(T, T[Qty] + 0)",
            "SUMX(VALUES(T[Tag]), CALCULATE(SUM(T[Qty])))",
            "SUMX(FILTER(T, T[Tag] <> \"none\"), IF(T[Qty] > 0, T[Qty], 0))",
            "VAR t = SELECTCOLUMNS(T, \"g\", 1, \"q\", T[Qty]) RETURN SUMX(t, [q])",
        ] {
            assert_eq!(value_by_plan(&mut s, x), Ok(serde_json::json!(sum)), "{x}");
        }
    }
}

#[test]
fn the_first_rows_of_a_cell_with_fewer_values_than_wanted_have_its_blanks() {
    // (many rows of few values, nearly all blank: the store's counts of the values tell which rows may be among the first)
    let rows: Vec<_> = (0..3000i64)
        .map(|i| {
            (
                (i % 40 < 4).then_some(1 + i % 3),
                ["a", "b", "c", "d"][(i % 4) as usize],
            )
        })
        .collect();
    let mut s = wholes_or_blanks(&rows);
    for first in ["TOPN(300, T, T[Qty], DESC)", "TOPN(300, T, T[Qty], DESC, T[Tag])"] {
        let q = format!("EVALUATE ADDCOLUMNS(VALUES(T[Tag]), \"n\", CALCULATE(COUNTROWS({first})))");
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None, "{q}");
        assert!(
            as_the_reference(&reference(&mut s, &q), &got, false),
            "{q}\n{got:?}"
        );
    }
}

/// The answers of the general evaluator, of the engine as it is and of the plan to `q`.
fn three_ways(s: &mut Session, q: &str) -> [Answer; 3] {
    [reference(s, q), evaluate(s, q, true), by_blocks(s, q).0]
}

#[test]
fn a_renamed_column_is_read_from_its_own_row() {
    let mut s = wholes(&[(1, "a"), (2, "a"), (3, "b"), (4, "c")]);
    let grouped = "DEFINE VAR p = SUMMARIZECOLUMNS(T[Tag], \"n\", COUNTROWS(T)) \
                   VAR h = SELECTCOLUMNS(p, \"h\", T[Tag])";
    let count = |s: &mut Session, table: &str| {
        three_ways(s, &format!("{grouped} EVALUATE ROW(\"a\", COUNTROWS({table}))"))
            .map(|a| a.unwrap()["results"][0]["rows"][0]["[a]"].as_f64())
    };
    for (table, rows) in [
        // each group beside itself, then beside the two others
        ("GENERATE(h, FILTER(p, T[Tag] = [h]))", 3.0),
        ("GENERATE(h, FILTER(p, T[Tag] <> [h]))", 6.0),
        ("GENERATE(h, FILTER(T, T[Tag] = [h]))", 4.0),
        // both names in one row
        ("FILTER(GENERATE(h, p), T[Tag] = [h])", 3.0),
        ("FILTER(CROSSJOIN(p, h), [h] > T[Tag])", 3.0),
        // the row further out, by its name
        ("FILTER(h, COUNTROWS(FILTER(p, T[Tag] <= [h])) > 1)", 2.0),
    ] {
        assert_eq!(count(&mut s, table), [Some(rows); 3], "{table}");
    }
    // two names of one column are two columns
    let q = "DEFINE VAR t = SELECTCOLUMNS(T, \"a\", T[Tag], \"b\", T[Tag]) \
             EVALUATE GROUPBY(t, [a], [b], \"n\", COUNTX(CURRENTGROUP(), [a]))";
    for a in three_ways(&mut s, q) {
        let rows = a.unwrap()["results"][0]["rows"].clone();
        assert_eq!(rows.as_array().map(Vec::len), Some(3), "{rows}");
    }
}

#[test]
fn whole_numbers_of_a_variable_or_a_group_are_added_as_such() {
    let small = 8_999_999_999_999_999i64;
    let mut s = wholes(&[(small, "a"), (small, "a"), (1, "b")]);
    let of = [
        "VAR t = SELECTCOLUMNS(T, \"q\", T[Qty]) RETURN SUMX(t, [q])",
        "VAR t = ADDCOLUMNS(T, \"q\", T[Qty] + 0) RETURN SUMX(FILTER(t, [q] > 0), [q])",
        "SUMX(GROUPBY(SELECTCOLUMNS(T, \"q\", T[Qty], \"g\", 1), [g], \"s\", SUMX(CURRENTGROUP(), [q])), [s])",
    ];
    for x in of {
        for a in three_ways(&mut s, &format!("EVALUATE ROW(\"a\", {x})")) {
            let got = a.unwrap()["results"][0]["rows"][0]["[a]"].clone();
            assert_eq!(got, serde_json::json!(17_999_999_999_999_999i64), "{x}");
        }
    }
}

#[test]
fn a_whole_number_in_place_of_an_amount_is_one() {
    let mut s = Session::new();
    s.execute("model.new", &serde_json::json!({"name": "Amounts"}))
        .unwrap();
    let m = "#table(type table [c = Currency.Type, n = Int64.Type], {{1.5, 1}, {null, 1}, {null, 2}})";
    s.execute("table.import", &serde_json::json!({"name": "U", "m": m}))
        .unwrap();
    for (x, want) in [
        ("(SUMX(U, COALESCE(U[c], 2)) - 1) / 7", 0.6429),
        ("AVERAGEX(U, COALESCE(U[c], 2)) + 0", 1.8333),
        // (no amount among them)
        ("SUMX(FILTER(U, U[n] = 2), COALESCE(U[c], 2)) / 7", 0.2857),
        (
            "SUMX(VALUES(U[n]), CALCULATE(SUMX(U, COALESCE(U[c], 2)))) / 7",
            0.7857,
        ),
        // (a decimal number stays one)
        ("SUMX(U, COALESCE(U[n], 2)) / 7", 4.0 / 7.0),
    ] {
        for a in three_ways(&mut s, &format!("EVALUATE ROW(\"a\", {x})")) {
            let got = a.unwrap()["results"][0]["rows"][0]["[a]"].as_f64();
            assert_eq!(got, Some(want), "{x}");
        }
    }
}

#[test]
fn an_error_is_told_where_it_is_read_and_nowhere_else() {
    let mut s = wholes(&[(1, "10"), (2, "two"), (3, "three"), (4, "7")]);
    // nobody asks for it: another branch, `IFERROR`, a condition before it, an argument that is not read
    for (x, want) in [
        ("SUMX(T, IF(T[Qty] IN {1, 4}, VALUE(T[Tag]), 0))", Some(17.0)),
        ("SUMX(T, IFERROR(VALUE(T[Tag]), 0))", Some(17.0)),
        ("COUNTROWS(FILTER(T, T[Qty] < 2 && VALUE(T[Tag]) > 1))", Some(1.0)),
        ("SUMX(T, IF(ISERROR(VALUE(T[Tag])), 1, 0))", Some(2.0)),
        ("SUMX(T, LEN(LEFT(BLANK(), VALUE(T[Tag]))))", None),
        ("IFERROR(SUMX(T, VALUE(T[Tag])), -1)", Some(-1.0)),
    ] {
        let got = value_by_plan(&mut s, x).unwrap();
        assert_eq!(got.as_f64(), want, "{x}");
    }
    // it is read: that of the first row, in the evaluator's words
    for x in [
        "SUMX(T, VALUE(T[Tag]))",
        "COUNTROWS(FILTER(T, T[Qty] > 1 && VALUE(T[Tag]) > 1))",
        "MAXX(TOPN(2, T, T[Qty], DESC), T[Tag] + 0)",
        "SUMX(FILTER(T, T[Qty] = 3), VALUE(T[Tag]))",
        "SUMX(T, 1 + ERROR(\"row \" & T[Qty]))",
    ] {
        let told = value_by_plan(&mut s, x).unwrap_err();
        let reference = reference(&mut s, &format!("EVALUATE ROW(\"a\", {x})")).unwrap_err();
        assert_eq!(told, reference, "{x}");
    }
}

/// Queries of a model.
const PER_MODEL: u64 = 24;

pub(super) type Family = (&'static str, fn(&mut Draw) -> String);
const FAMILIES: &[Family] = &[("pieces", pieces), ("ranks", ranks), ("members", members)];
/// With questions of what rows lead to.
const LED: &[Family] = &[
    ("pieces", pieces),
    ("ranks", ranks),
    ("members", members),
    ("bridged", bridged),
];

/// Every family drawn here, for the comparison of the cuts.
pub(super) const EVERY: &[Family] = &[
    ("pieces", pieces),
    ("ranks", ranks),
    ("members", members),
    ("lists", lists),
    ("conditioned", conditioned),
    ("numbers", computed_numbers),
    ("passes", passes),
    ("bridged", bridged),
    ("made", made),
    ("kept", kept_rows),
];

/// Whether the tests that count which way answers may: a way is chosen by size, and theirs are the sizes the tests lower, over small
/// tables. With others the answers alone are compared.
pub(super) fn ways_are_counted() -> bool {
    option_env!("BICRAFT_REAL_LIMITS").is_none() && var("BICRAFT_FUZZ_ROWS", 0) == 0
}

/// Seconds a question of large tables may take.
const SECONDS: u64 = 20;

/// The answer to `q` within [`SECONDS`].
fn within_seconds(s: &mut Session, q: &str, plan: bool) -> Answer {
    let p = serde_json::json!({"query": q, "max_rows": 1_000_000, "timeout_ms": SECONDS * 1_000});
    super::super::set_storage_engine(plan);
    let a = s.execute("dax.evaluate", &p);
    super::super::set_storage_engine(true);
    a.map(|mut v| {
        if let Some(o) = v.as_object_mut() {
            o.remove("elapsed_ms");
        }
        v
    })
}

fn reference_within(s: &mut Session, q: &str) -> Answer {
    let a = super::super::query::with_work_budget(1_000_000_000, || within_seconds(s, q, false));
    crate::preview::compress_again(s);
    a
}

fn over_time(a: &Answer) -> bool {
    matches!(a, Err(e) if e.contains("the query needs more than its budget"))
}

/// Asks random queries over the models `model` gives, by the plan and by the general evaluator.
///
/// `BICRAFT_FUZZ_CUTS=n`: each asked again under `n` draws of every cut of the loops instead (`seams_tests.rs`).
pub(super) fn compared(model: fn(&mut Rng) -> Data, families: &[Family]) {
    let draws = var("BICRAFT_FUZZ_CUTS", 0);
    if draws > 0 {
        return super::seams_tests::the_same_under_cuts(model, families, draws);
    }
    let cases = var("BICRAFT_FUZZ_CASES", 240);
    let start = var("BICRAFT_FUZZ_SEED", 0x0868_0001);
    let most = var("BICRAFT_FUZZ_FAILURES", 3) as usize;
    let listed = var("BICRAFT_FUZZ_LEFT", 0) == 1;
    let waiting = var("BICRAFT_FUZZ_WAITING", 0) == 1;
    // (the plan under a cap of so many bytes: it answers right, or says that something does not fit)
    let cap = var("BICRAFT_FUZZ_CAP", 0);
    let capped = |s: &mut Session, cap: u64| {
        let cap = serde_json::json!({"query_budget": cap});
        s.execute("dax.memory", &cap).unwrap();
    };
    let mut unfit = 0usize;
    // (over rows that cross the program's own sizes, a question may join each of its cells with every row, whoever answers)
    let large = var("BICRAFT_FUZZ_ROWS", 0) > 0;
    let mut out_of_time = 0usize;
    // (without the pass, for what it changes in what is left)
    OFF.with(|o| o.set(var("BICRAFT_FUZZ_NO_PASS", 0) == 1));
    single_hits();
    let mut late = 0usize;
    let (mut unread, mut typed) = (0usize, 0usize);
    let mut wrong: Vec<String> = Vec::new();
    let mut taken: BTreeMap<&str, [usize; 3]> = BTreeMap::new();
    let mut left: BTreeMap<String, usize> = BTreeMap::new();
    for m in 0..cases.div_ceil(PER_MODEL) {
        // (a model depends on its seed and its place alone)
        let seed = start.wrapping_mul(1_000).wrapping_add(m);
        let mut r = Rng(seed);
        let d: Data = model(&mut r);
        let mut s = session(&d);
        view_as_reader(&mut s, &d);
        let mut r = Draw::of(r, &d);
        for i in 0..PER_MODEL {
            let (family, draw) = families[i as usize % families.len()];
            let q = draw(&mut r);
            // (asked of rows that an import has just read, whose columns nobody made ready)
            if waiting {
                inject_waiting(&s, &d, &mut Rng(seed ^ i), 1);
            }
            if cap > 0 {
                capped(&mut s, cap);
            }
            let (got, why) = match large {
                true => (within_seconds(&mut s, &q, true), None),
                false => by_blocks(&mut s, &q),
            };
            if large && over_time(&got) {
                out_of_time += 1;
                if listed {
                    println!("out of time {seed} {i} ({family}): {q}");
                }
                continue;
            }
            if cap > 0 {
                capped(&mut s, 0);
                if got
                    .as_ref()
                    .is_err_and(|e| e.contains("needs more memory than its cap"))
                {
                    unfit += 1;
                    continue;
                }
            }
            let count = taken.entry(family).or_default();
            count[0] += 1;
            if let Some(why) = why {
                late += usize::from(LATE.with(std::cell::Cell::get));
                if listed {
                    println!("left {seed} {i}: {why}\n  {q}");
                }
                *left.entry(why.chars().take(90).collect()).or_default() += 1;
                continue;
            }
            count[1] += 1;
            let reference = match large {
                true => reference_within(&mut s, &q),
                false => reference(&mut s, &q),
            };
            if unanswered(&reference) || large && (over_time(&reference) || gave_up(&reference)) {
                count[2] += 1;
                continue;
            }
            if !as_the_reference(&reference, &got, q.contains("ORDER BY")) {
                // (the general evaluator without the storage engine evaluates every variable of the query, one that nothing reads
                // too: a variable is evaluated where it is first read, https://www.sqlbi.com/articles/variables-in-dax/)
                if reference.is_err()
                    && q.contains("VAR ")
                    && as_the_reference(&evaluate(&mut s, &q, true), &got, q.contains("ORDER BY"))
                {
                    unread += 1;
                    continue;
                }
                if only_by_type(&mut s, &q, &reference, q.contains("ORDER BY")) {
                    typed += 1;
                    continue;
                }
                let (want, got) = apart(&reference, &got, EXACT);
                wrong.push(format!(
                    "seed {seed} query {i} ({family})\n  {q}\n  reference {want}\n  got       {got}"
                ));
            }
        }
        if wrong.len() >= most {
            break;
        }
    }
    if large {
        println!("out of time: {out_of_time}");
    }
    if cap > 0 {
        println!("refused under {cap} bytes: {unfit}");
    }
    println!(
        "drawn, taken, without a reference: {taken:?}\nleft: {left:#?}\nof which after reading data: {late}\n\
         with an error in a variable nothing reads: {unread}, apart by the type of what is chosen: {typed}\n\
         operators asked row by row: {:#?}",
        single_hits()
    );
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n\n"));
    if large {
        return;
    }
    assert!(left.is_empty(), "left to the evaluator: {left:#?}");
    for (family, [drawn, by_plan, _]) in taken {
        assert!(
            by_plan * 2 > drawn,
            "{family}: {by_plan} of {drawn} taken; left: {left:#?}"
        );
    }
}

#[test]
fn a_plan_answers_as_the_general_evaluator() {
    compared(wider, FAMILIES);
}

/// Drawn apart, so that the queries of the other families stay those they were.
#[test]
fn lists_and_pages_answer_as_the_general_evaluator() {
    compared(wider, &[("lists", lists)]);
}

/// Rows of a table as a filter, drawn apart too.
#[test]
fn rows_kept_by_conditions_answer_as_the_general_evaluator() {
    compared(wider, &[("conditioned", conditioned)]);
}

/// Blocks of numbers computed whole, and those left to the general way, drawn apart too.
#[test]
fn numbers_of_a_row_answer_as_the_general_evaluator() {
    let (before, left) = (number_blocks(), number_blocks_left());
    compared(wider, &[("numbers", computed_numbers)]);
    let (whole, left) = (number_blocks() - before, number_blocks_left() - left);
    // (both ways ran, whatever the seed)
    assert!(
        whole > 20 && left > 0 || !ways_are_counted(),
        "{whole} computed whole, {left} left"
    );
}

/// The rows that conditions keep are asked of the store as conditions where the measure reads their table alone, and as
/// rows elsewhere: members of another table, and a filter that another argument takes away.
#[test]
fn rows_kept_by_conditions_are_filters_of_the_store() {
    let mut s = session(&plain(&mut Rng(12_053)));
    let two = "FILTER(Sales, Sales[Qty] > 1 || Sales[Weight] < 2)";
    let asked = [
        (true, format!("CALCULATE(SUM(Sales[Qty]), {two})")),
        (true, "CALCULATE([Net], FILTER(Sales, Sales[Qty] > 1))".into()),
        (
            true,
            format!("CALCULATE(COUNTROWS(Sales) + 1, KEEPFILTERS({two}))"),
        ),
        (
            true,
            format!("CALCULATE(COUNTROWS(FILTER(Sales, Sales[Qty] > 0)), {two})"),
        ),
        // (what every value meets, and what all but the blank do)
        (
            true,
            "CALCULATE(COUNTROWS(Sales), FILTER(Sales, Sales[Qty] > -1000))".into(),
        ),
        (
            true,
            "CALCULATE(COUNTROWS(Sales), FILTER(Sales, NOT ISBLANK(Sales[Qty])))".into(),
        ),
        (false, format!("CALCULATE(SUM(Sales[Qty]), {two}, ALL(Prod))")),
        // (a column compared with a value of each cell)
        (
            true,
            "CALCULATE(SUM(Sales[Qty]), FILTER(Sales, Sales[Qty] > COUNTROWS(VALUES(Sales[Tag]))))".into(),
        ),
        (
            false,
            "CALCULATE(SUM(Sales[Qty]), FILTER(Sales, Sales[Qty] * 2 > COUNTROWS(VALUES(Sales[Tag]))))"
                .into(),
        ),
    ];
    let mut asked: Vec<(bool, String)> = (asked.into_iter())
        .map(|(store, x)| {
            (
                store,
                format!("EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"a\", {x})"),
            )
        })
        .collect();
    // (the groups of rows kept, and what only the rows of each group say)
    let grouped = |by: &str, x: &str| format!("EVALUATE SUMMARIZE(FILTER(Sales, Sales[Qty] > 1), {by}, {x})");
    let sums = "\"a\", [Net], \"b\", COUNTROWS(Sales)";
    asked.push((true, grouped("Prod[Name], Cal[Month]", sums)));
    asked.push((true, grouped("ROLLUP(Prod[Name])", sums)));
    asked.push((
        false,
        grouped("Prod[Name]", "\"a\", COUNTROWS(VALUES(Prod[Cat]))"),
    ));
    let mut wrong = Vec::new();
    for (store, q) in &asked {
        let before = way_hits()[0];
        let (got, why) = by_blocks(&mut s, q);
        let by_store = way_hits()[0] > before;
        if why.is_some() || by_store != *store {
            wrong.push(format!("by the store: {by_store}, {why:?}: {q}"));
        }
        let reference = reference(&mut s, q);
        if !agree(&reference, &got, false, EXACT) {
            wrong.push(format!("{q}: {:?}", apart(&reference, &got, EXACT)));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// An expression of the row added up in each cell is one scan of the store, and is computed by the plan where a variable or
/// an aggregation in it reads what is around the row.
#[test]
fn expressions_of_rows_are_asked_of_the_store() {
    let mut s = session(&plain(&mut Rng(12_053)));
    let asked = [
        (true, "SUMX(Sales, Sales[Qty] * RELATED(Prod[Price]) + 1)"),
        (
            true,
            "AVERAGEX(FILTER(Sales, Sales[Qty] > 1), IF(Sales[Weight] > 2, Sales[Qty], Sales[Weight]))",
        ),
        (
            true,
            "CALCULATE(MAXX(Sales, Sales[Qty] - Sales[Weight]), Sales[Tag] = \"ab\")",
        ),
        // (`DAY` is a word, not a value)
        (
            true,
            "AVERAGEX(Sales, IF(NOT ISBLANK(Sales[Ship]), DATEDIFF(Sales[Date], Sales[Ship], DAY)))",
        ),
        // (variables of the row alone, one of them within another of its name)
        (
            true,
            "SUMX(Sales, VAR n = Sales[Qty] VAR m = n * 2 RETURN IF(m > 3, VAR n = m + Sales[Weight] RETURN n, m))",
        ),
        (
            true,
            "SUMX(FILTER(Sales, VAR d = DATEDIFF(Sales[Date], Sales[Ship], MONTH) RETURN d > 1), Sales[Qty])",
        ),
        (
            false,
            "SUMX(Sales, VAR n = MAX(Sales[Qty]) RETURN Sales[Qty] * n)",
        ),
        (
            false,
            "VAR n = COUNTROWS(Sales) RETURN SUMX(Sales, Sales[Qty] * n)",
        ),
        (false, "SUMX(Sales, Sales[Qty] * MAX(Sales[Qty]))"),
        // (the values that a comparison with one of the cell keeps are a list)
        (
            true,
            "CALCULATE(SUMX(Sales, Sales[Qty] * 2 + 1), KEEPFILTERS(Sales[Qty] > AVERAGE(Sales[Qty])))",
        ),
    ];
    let mut wrong = Vec::new();
    for (store, x) in asked {
        let q = format!("EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"a\", {x})");
        let before = expression_hits();
        let (got, why) = by_blocks(&mut s, &q);
        if why.is_some() || (expression_hits() > before) != store {
            wrong.push(format!(
                "by the store: {}, {why:?}: {q}",
                expression_hits() > before
            ));
        }
        let reference = reference(&mut s, &q);
        if !agree(&reference, &got, false, EXACT) {
            wrong.push(format!("{q}: {:?}", apart(&reference, &got, EXACT)));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The cells of an expression of the row are kept for the next question that asks them, and are not those of other cells, of other
/// filters nor of other rows.
#[test]
fn the_cells_of_an_expression_are_kept() {
    let mut s = session(&plain(&mut Rng(12_053)));
    let x = "AVERAGEX(Sales, IF(NOT ISBLANK(Sales[Ship]), DATEDIFF(Sales[Date], Sales[Ship], DAY)))";
    let asked = [
        (0, format!("EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"a\", {x})")),
        (
            1,
            format!("EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"b\", {x} + 1)"),
        ),
        (0, format!("EVALUATE SUMMARIZECOLUMNS(Sales[Tag], \"a\", {x})")),
        (
            0,
            format!("EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS(Prod[Name], \"a\", {x}), Sales[Qty] > 1)"),
        ),
        (
            0,
            format!("EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS(Prod[Name], \"a\", {x}), Sales[Qty] > 2)"),
        ),
        (
            1,
            format!("EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS(Prod[Name], \"a\", {x}), Sales[Qty] > 1)"),
        ),
    ];
    let again = || super::run::expressions::AGAIN.with(std::cell::Cell::get);
    // (the reference empties what is kept)
    let answers: Vec<_> = asked.iter().map(|(_, q)| reference(&mut s, q)).collect();
    s.execute("dax.clear_cache", &serde_json::json!({})).unwrap();
    for ((kept, q), reference) in asked.iter().zip(&answers) {
        let before = again();
        let (got, why) = super::by_plan(|| evaluate(&mut s, q, true));
        assert!(why.is_none(), "{why:?}: {q}");
        assert!(
            agree(reference, &got, false, EXACT),
            "{q}: {:?}",
            apart(reference, &got, EXACT)
        );
        assert_eq!(again() - before, *kept, "{q}");
    }
}

/// A function of texts nearly all different is computed by the plan, a value of the column at a time in blocks: the store's
/// scan would make each of them alone. Where they are few, by the store.
#[test]
fn functions_of_texts_nearly_all_different_stay_in_the_plan() {
    for many in [false, true] {
        let d = tagged(plain(&mut Rng(12_053)), |i| {
            format!("t{}", if many { i } else { i % 3 })
        });
        let mut s = session(&d);
        let x = "SUMX(Sales, IFERROR(VALUE(RIGHT(Sales[Tag], 1)), 0))";
        let q = format!("EVALUATE ROW(\"a\", {x})");
        let before = expression_hits();
        let (got, why) = by_blocks(&mut s, &q);
        assert!(why.is_none(), "{why:?}: {q}");
        assert_eq!(expression_hits() > before, !many, "{q}");
        assert!(agree(&reference(&mut s, &q), &got, false, EXACT), "{q}");
    }
}

/// Texts that an expression makes are counted, and listed, without the group of each row, whatever their case and the language
/// of the model. Few are found by the cells of one pass over the rows.
#[test]
fn different_texts_of_an_expression_are_told_without_groups() {
    for (culture, letters) in [
        ("en-US", ["Ab", "aB", "à", "À"]),
        ("fr-FR", ["Ab", "aB", "à", "À"]),
        ("fr-FR", ["Ab", "aB", "e\u{301}", "é"]),
    ] {
        for many in [false, true] {
            let d = tagged(of_rows(&mut Rng(40_053), 900), |i| match many {
                true => format!("{}{}", letters[i % 4], i / 8),
                false => format!("{}{}", letters[i % 4], i % 3),
            });
            let mut s = session(&d);
            s.model.as_mut().unwrap().culture = Some(culture.into());
            inject(&s, &d);
            let made = "SELECTCOLUMNS(Sales, \"k\", Sales[Tag] & \"-\" & Sales[Qty])";
            for q in [
                format!("EVALUATE ROW(\"n\", COUNTROWS(DISTINCT({made})))"),
                format!("EVALUATE TOPN(40, DISTINCT({made}), [k]) ORDER BY [k]"),
            ] {
                let before = ALONE.with(std::cell::Cell::get);
                let (got, why) = by_blocks(&mut s, &q);
                assert!(why.is_none(), "{why:?}: {q}");
                assert!(
                    ALONE.with(std::cell::Cell::get) > before || !many,
                    "{culture}: {q}"
                );
                assert!(agree(&reference(&mut s, &q), &got, true, EXACT), "{culture}: {q}");
            }
        }
    }
}

#[test]
fn rows_read_in_one_pass_answer_as_the_general_evaluator() {
    PASSES.with(|p| p.set(0));
    compared(wider, &[("passes", passes)]);
    let made = PASSES.with(std::cell::Cell::get);
    println!("made in one pass: {made}");
    let counted = ways_are_counted() && !OFF.with(std::cell::Cell::get);
    assert!(made > 40 || !counted, "{made}");
}

/// What one part of the plan makes, read by another: drawn apart too.
#[test]
fn values_made_of_counts_answer_as_the_general_evaluator() {
    compared(wider, &[("made", made)]);
}

#[test]
fn rows_that_lead_to_several_members_answer_as_the_general_evaluator() {
    compared(|r| several(r, false), LED);
}

/// The rows repeated for their members, the cells for the classes of rows, or each cell by its own filters: which
/// of them runs is a choice of cost.
#[test]
fn each_way_of_joining_members_answers_as_the_general_evaluator() {
    for way in [Way::ByRow, Way::ByCell, Way::Apart] {
        WAY.with(|w| w.set(Some(way)));
        compared(|r| several(r, false), LED);
        WAY.with(|w| w.set(None));
    }
}

#[test]
fn a_plan_held_to_roles_answers_as_the_general_evaluator() {
    compared(|r| several(r, true), LED);
}

/// A table whose key is a blank in one row, and facts without a match: rows of it kept for each cell count that row once, and
/// not the blank row that the unmatched facts lead to (`COUNTROWS` of a table counts its own rows,
/// <https://learn.microsoft.com/dax/countrows-function-dax>).
#[test]
fn rows_of_a_table_with_a_blank_key_are_its_own() {
    let mut s = super::super::rowkeys_tests::seeded(21);
    for x in ["COUNTROWS(A)", "DISTINCTCOUNT(A[Day])", "COUNTROWS(VALUES(A))"] {
        let q = format!(
            "EVALUATE ADDCOLUMNS(VALUES(A[Cat]), \"a\", CALCULATE({x}, FILTER(ALL(A), A[Key] <= MAX(F[AKey]))))"
        );
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None, "{q}");
        assert!(agree(&reference(&mut s, &q), &got, false, EXACT), "{q}: {got:?}");
    }
}

/// Neither a value nor an error of an answer names what the reader's role hides.
#[test]
fn a_plan_tells_nothing_a_role_hides() {
    let cases = var("BICRAFT_FUZZ_CASES", 240);
    let start = var("BICRAFT_FUZZ_SEED", 0x0868_0002);
    let mut taken = 0;
    for m in 0..cases.div_ceil(PER_MODEL) {
        let mut r = Rng(start.wrapping_mul(1_000).wrapping_add(m));
        let d = hiding(&mut r);
        let mut s = session(&d);
        view_as_reader(&mut s, &d);
        let mut r = Draw::of(r, &d);
        for i in 0..PER_MODEL {
            let q = LED[i as usize % LED.len()].1(&mut r);
            let (got, why) = by_blocks(&mut s, &q);
            taken += u64::from(why.is_none());
            let told = match &got {
                Ok(v) => v.to_string(),
                Err(e) => e.clone(),
            };
            let told = format!("{told} {}", why.unwrap_or_default()).to_lowercase();
            assert!(!told.contains(HIDDEN), "{q}\n{}", shown(&got));
        }
    }
    assert!(taken * 2 > cases, "{taken} of {cases} taken");
}

/// Each rule of lists is taken for what it is made for, and answers as the general evaluator.
#[test]
fn lists_and_pages_are_found_by_the_store() {
    let d = plain(&mut Rng(12_053));
    let mut s = session(&d);
    let list = "SELECTCOLUMNS(Sales, \"q\", Sales[Qty], \"w\", Sales[Weight], \"n\", RELATED(Prod[Name]))";
    type Asked = (&'static str, String, fn() -> usize);
    let asked: [Asked; 4] = [
        (
            "first rows",
            format!("EVALUATE TOPN(3, {list}, [w], DESC, [q], ASC)"),
            rowlist_hits,
        ),
        (
            "first rows of those kept",
            "EVALUATE TOPN(2, SELECTCOLUMNS(FILTER(Sales, Sales[Qty] > 1), \"w\", Sales[Weight]), [w], ASC)"
                .into(),
            rowlist_hits,
        ),
        (
            "a page",
            format!("DEFINE VAR p = {list} VAR q = TOPN(12, p, [w], DESC) EVALUATE TOPN(2, q, [w], ASC)"),
            page_hits,
        ),
        (
            "rows beside a value of their group",
            "EVALUATE ADDCOLUMNS(VALUES(Sales[Prod]), \"a\", VAR m = CALCULATE(AVERAGE(Sales[Weight])) \
             RETURN CALCULATE(COUNTROWS(Sales), KEEPFILTERS(Sales[Weight] > m)))"
                .into(),
            beside_hits,
        ),
    ];
    let mut wrong = Vec::new();
    for (what, q, hits) in &asked {
        let before = hits();
        let (got, why) = by_blocks(&mut s, q);
        if why.is_some() || hits() == before {
            wrong.push(format!("{what}: not found by the store ({why:?}): {q}"));
        }
        let reference = reference(&mut s, q);
        if !agree(&reference, &got, false, EXACT) {
            wrong.push(format!("{what}: {:?}", apart(&reference, &got, EXACT)));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The time of each question of a file by the judge and by the plan, caches
/// emptied before each: `BICRAFT_MICRO_FILE` (a `.pbix`), `BICRAFT_MICRO_QUESTIONS` (a JSON list of `id` and
/// `dax`), built with `BICRAFT_REAL_LIMITS=1`; `BICRAFT_MICRO_SECONDS` bounds each answer.
#[test]
#[ignore = "a micro-bench: run by name, in release"]
fn batch_micro() {
    let given = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let mut s = Session::new();
    s.execute(
        "file.open",
        &serde_json::json!({"path": given("BICRAFT_MICRO_FILE")}),
    )
    .unwrap();
    let text = std::fs::read_to_string(given("BICRAFT_MICRO_QUESTIONS")).unwrap();
    let questions: serde_json::Value = serde_json::from_str(&text).unwrap();
    let seconds = var("BICRAFT_MICRO_SECONDS", 30);
    for q in questions.as_array().unwrap() {
        let mut times = Vec::new();
        for way in ["judge", "plan"] {
            let mut ask = || {
                s.execute("dax.clear_cache", &serde_json::json!({})).unwrap();
                super::super::set_storage_engine(way != "judge");
                let start = std::time::Instant::now();
                let p = serde_json::json!({"query": q["dax"], "max_rows": 1_000_000, "timeout_ms": seconds * 1_000});
                let r = s.execute("dax.evaluate", &p);
                super::super::set_storage_engine(true);
                (start.elapsed().as_secs_f64() * 1e3, r.is_ok())
            };
            // (the first run reads the columns)
            let mut runs = vec![ask()];
            while runs.len() < 4 && runs[0].0 < 5e3 {
                runs.push(ask());
            }
            let from = usize::from(runs.len() > 1);
            let mut kept: Vec<f64> = runs[from..].iter().map(|r| r.0).collect();
            kept.sort_by(f64::total_cmp);
            let failed = if runs.iter().all(|r| r.1) { "" } else { " stopped" };
            times.push(format!("{way} {:.1}{failed}", kept[kept.len() / 2]));
        }
        println!("{} | {}", q["id"].as_str().unwrap_or(""), times.join(" | "));
    }
}
