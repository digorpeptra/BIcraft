//! A measure for each row of a table that leads to others, the rows of each cell in the order of a
//! column (`preview_eval_rowaxes.rs`, `preview_eval_within.rs`, `preview_eval_onerow.rs`): random
//! expressions over random snowflakes (persons, their teams, their events; unknown and blank keys, blank
//! values, ties, persons without an event), under no filter, one or two, against the evaluator without the
//! storage engine. The paths taken are counted, so that a silent fall back shows.

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::storage::cells::over::over_hits;
use super::storage::cells::within::within_hits;
use super::storage::cells::{cells_hits, set_cells_off};
use super::storage_fuzz::{DAY0, Rng, col, packed};
use super::storage_tests::{evaluate, same};
use crate::Session;

/// A random model. `hired`: a person leads to the calendar and the events do not; else the events do,
/// and a person's relationship to it is inactive.
fn model(r: &mut Rng) -> Session {
    let persons = 3 + r.below(24);
    let hired = r.chance(35);
    model_of(r, persons, hired)
}

fn model_of(r: &mut Rng, persons: u64, hired: bool) -> Session {
    let teams = 2 + r.below(4);
    let (events, days) = (r.below(260), 20 + r.below(60));
    let blanks = r.chance(70);
    // (no row of the active relationship to the calendar without a match: the calendar has no blank row)
    let dated = r.chance(40);
    let mut s = Session::new();
    let mut run = |id: &str, p: Value| {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    };
    run("model.new", json!({"name": "Rows", "culture": "en-US"}));
    let tables: [(&str, &[(&str, &str)]); 4] = [
        ("Team", &[("Id", "int64"), ("Zone", "string"), ("Goal", "int64")]),
        (
            "Person",
            &[
                ("Id", "int64"),
                ("Team", "int64"),
                ("Rate", "decimal"),
                ("Born", "int64"),
                ("Hired", "dateTime"),
                ("Name", "string"),
            ],
        ),
        ("Day", &[("Date", "dateTime"), ("Month", "int64")]),
        (
            "Event",
            &[
                ("Id", "int64"),
                ("Person", "int64"),
                ("Date", "dateTime"),
                ("At", "dateTime"),
                ("Kind", "string"),
                ("Qty", "int64"),
                ("Amount", "decimal"),
                ("Weight", "double"),
            ],
        ),
    ];
    for (t, cols) in tables {
        run(
            "table.add",
            json!({"name": t, "partition": {"source_type": "m", "expression": "#table({}, {})"}}),
        );
        for (c, ty) in cols {
            run("column.add", json!({"table": t, "name": c, "data_type": ty}));
        }
    }
    run(
        "table.set",
        json!({"name": "Day", "data_category": "Time", "key_column": "Date"}),
    );
    run(
        "relationship.add",
        json!({"from": "Event[Person]", "to": "Person[Id]"}),
    );
    run(
        "relationship.add",
        json!({"from": "Person[Team]", "to": "Team[Id]"}),
    );
    run(
        "relationship.add",
        json!({"from": "Event[Date]", "to": "Day[Date]", "active": !hired}),
    );
    run(
        "relationship.add",
        json!({"from": "Person[Hired]", "to": "Day[Date]", "active": hired}),
    );
    run(
        "relationship.add",
        json!({"from": "Event[At]", "to": "Day[Date]", "active": false}),
    );
    for (name, dax) in MEASURES {
        run(
            "measure.add",
            json!({"table": "Event", "name": name, "expression": dax}),
        );
    }
    let maybe = |v: CellValue, r: &mut Rng| match blanks && r.chance(12) {
        true => CellValue::Null,
        false => v,
    };
    let day = |r: &mut Rng, n: u64| CellValue::DateTime(DAY0 + r.below(n) as f64);
    let mut v: [Vec<CellValue>; 3] = Default::default();
    for k in 1..=teams {
        v[0].push(CellValue::Int(k as i64));
        v[1].push(CellValue::Text(format!("Z{}", 1 + r.below(2))));
        v[2].push(maybe(CellValue::Int(r.below(9) as i64 - 2), r));
    }
    let named = |names: &[&str], v: Vec<Vec<CellValue>>, seg: usize| {
        let cols = names.iter().zip(v);
        cols.map(|(n, v)| ((*n).to_string(), packed(col(v), seg)))
            .collect()
    };
    super::super::inject_table(
        &s,
        "Team",
        teams as usize,
        named(&["Id", "Zone", "Goal"], v.into(), 2048),
    );
    let mut v: [Vec<CellValue>; 6] = Default::default();
    for k in 0..persons {
        // (not in the order of their numbers)
        v[0].push(CellValue::Int(((k * 7) % 101) as i64 + 1));
        let team = CellValue::Int(1 + r.below(teams + 1) as i64);
        v[1].push(maybe(team, r));
        v[2].push(maybe(CellValue::Decimal(r.below(50) as i64 * 2500), r));
        v[3].push(CellValue::Int(1980 + r.below(5) as i64));
        v[4].push(match dated && hired {
            true => day(r, days),
            false => {
                let on = day(r, days + 2);
                maybe(on, r)
            }
        });
        v[5].push(maybe(CellValue::Text(format!("N{}", r.below(6))), r));
    }
    let ids = v[0].clone();
    super::super::inject_table(
        &s,
        "Person",
        persons as usize,
        named(&["Id", "Team", "Rate", "Born", "Hired", "Name"], v.into(), 2048),
    );
    let dates = (0..days).map(|d| DAY0 + d as f64);
    let v = vec![
        dates.clone().map(CellValue::DateTime).collect(),
        dates.map(|d| CellValue::Int(super::ymd(d as i64).1)).collect(),
    ];
    super::super::inject_table(&s, "Day", days as usize, named(&["Date", "Month"], v, 2048));
    let mut v: [Vec<CellValue>; 8] = Default::default();
    for k in 0..events {
        v[0].push(CellValue::Int(k as i64 + 1));
        let who = match r.below(20) {
            0 => CellValue::Int(500),
            // (some have none)
            _ => ids[(r.below(persons) * 2 / 3) as usize].clone(),
        };
        v[1].push(maybe(who, r));
        v[2].push(match dated && !hired {
            true => day(r, days),
            false => {
                let on = day(r, days + 1);
                maybe(on, r)
            }
        });
        // ties, and values before the first day
        let at = CellValue::DateTime(DAY0 + r.below(30) as f64 / 2.0);
        v[3].push(maybe(at, r));
        v[4].push(CellValue::Text((*r.pick(&["a", "b", "c"])).into()));
        v[5].push(maybe(CellValue::Int(r.below(9) as i64 - 3), r));
        v[6].push(maybe(
            CellValue::Decimal(r.below(40_000) as i64 * 25 - 100_000),
            r,
        ));
        v[7].push(maybe(CellValue::Real(r.below(64) as f64 / 8.0 - 1.0), r));
    }
    let names = ["Id", "Person", "Date", "At", "Kind", "Qty", "Amount", "Weight"];
    let seg = *r.pick(&[64usize, 2048]);
    super::super::inject_table(&s, "Event", events as usize, named(&names, v.into(), seg));
    s
}

const MEASURES: &[(&str, &str)] = &[
    ("Units", "SUM(Event[Qty])"),
    ("Total", "SUM(Event[Amount])"),
    ("Events", "COUNTROWS(Event)"),
    ("Share", "DIVIDE([Total], [Units])"),
    ("Upto", "CALCULATE([Units], Event[Date] <= MAX(Event[Date]) - 3)"),
    (
        "Last",
        "CALCULATE(MAXX(TOPN(1, Event, Event[At], DESC), Event[Amount]), Event[Qty] >= 0)",
    ),
    ("Same", "CALCULATE([Events], ALLEXCEPT(Event, Event[Person]))"),
];

/// Values of a row of `Person`.
const OF_PERSON: &[&str] = &[
    "[Units] * Person[Rate]",
    "[Share]",
    "IF([Units] > 3, Person[Born] - 1980, [Events])",
    "CALCULATE([Total], Event[Kind] = \"a\") + RELATED(Team[Goal])",
    "IF(ISEMPTY(RELATEDTABLE(Event)), 1)",
    "COUNTROWS(RELATEDTABLE(Event)) * 2",
    "SUMX(RELATEDTABLE(Event), Event[Qty] * Event[Qty])",
    "VAR L = CALCULATE(MAX(Event[At])) RETURN CALCULATE(SUM(Event[Qty]), Event[At] = L)",
    "VAR L = CALCULATE(MIN(Event[At])) RETURN CALCULATE([Total], Event[At] > L, Event[At] <= L + 5)",
    "CALCULATE(MAXX(TOPN(1, Event, Event[At], DESC), Event[Amount]))",
    "CALCULATE(MINX(TOPN(1, Event, Event[Date], ASC), Event[Qty]), Event[Kind] <> \"b\")",
    "CALCULATE(SUMX(TOPN(1, Event, Event[At]), Event[Qty]))",
    "[Last]",
    "CALCULATE([Units], ALL(Team))",
    "CALCULATE([Units], ALLEXCEPT(Person, Person[Born]))",
    "CALCULATE([Units], ALL(Person[Id]))",
    "CALCULATE([Units], ALL(Person), VALUES(Person[Born]))",
    "CALCULATE([Events], Person[Born] = 1981)",
    "CALCULATE([Events], Day[Month] = 1)",
    "CALCULATE([Events], USERELATIONSHIP(Event[Date], Day[Date]))",
    "CALCULATE(COUNTROWS(Person), ALLEXCEPT(Person, Person[Team]))",
    "CALCULATE(SUM(Event[Weight]))",
    "CALCULATE(DISTINCTCOUNT(Event[Kind]))",
    "VAR B = Person[Born] RETURN CALCULATE(COUNTROWS(Person), ALL(Person), Person[Born] < B)",
    "VAR R = Person[Rate] RETURN CALCULATE([Units], ALLEXCEPT(Person, Person[Team]), Person[Rate] >= R)",
    "IF(NOT ISBLANK(Person[Name]) && Person[Rate] <= K, [Units])",
    "CALCULATE([Units], Event[Qty] <= K)",
    "VAR J = K + 1 RETURN CALCULATE([Total], Event[Qty] < J) - K",
    "[Upto]",
];

/// Values of a row of `Event`.
const OF_EVENT: &[&str] = &[
    "VAR A = Event[At] RETURN CALCULATE(COUNTROWS(Event), ALLEXCEPT(Event, Event[Person]), Event[At] > A)",
    "VAR A = Event[At] RETURN IF(CALCULATE(COUNTROWS(Event), ALLEXCEPT(Event, Event[Person]), Event[At] > A, \
     Event[At] <= A + 2) > 0, 1)",
    "VAR A = Event[At] VAR N = CALCULATE(MIN(Event[At]), ALLEXCEPT(Event, Event[Person]), Event[At] > A) \
     RETURN IF(NOT ISBLANK(N), N - A)",
    "VAR A = Event[At] RETURN CALCULATE(MAX(Event[Qty]), ALLEXCEPT(Event, Event[Person], Event[Kind]), Event[At] < A)",
    "VAR A = Event[At] RETURN CALCULATE(SUM(Event[Amount]), ALLEXCEPT(Event, Event[Person]), A >= Event[At])",
    "VAR A = Event[At] RETURN CALCULATE(MAXX(TOPN(1, Event, Event[At], DESC), Event[Qty]), \
     ALLEXCEPT(Event, Event[Person]), Event[At] < A)",
    "VAR A = Event[At] RETURN CALCULATE(SUM(Event[Weight]), ALLEXCEPT(Event, Event[Kind]), Event[At] < A && Event[At] > 9)",
    "VAR A = Event[At] RETURN CALCULATE([Units], KEEPFILTERS(Event[At] <= A))",
    "VAR A = Event[At] RETURN CALCULATE(AVERAGE(Event[Amount]), ALL(Event), Event[At] >= A - K)",
    "VAR A = Event[At] RETURN MAXX(TOPN(1, CALCULATETABLE(Event, ALLEXCEPT(Event, Event[Person]), Event[At] < A), \
     Event[At], DESC), Event[Amount])",
    "VAR A = Event[At] VAR P = TOPN(1, FILTER(CALCULATETABLE(Event, ALLEXCEPT(Event, Event[Person])), Event[At] < A), \
     Event[At], DESC) RETURN SUMX(P, Event[Qty])",
    // (rows without a day are none of the calendar's, but for its blank row)
    "VAR A = Event[At] RETURN CALCULATE([Events], USERELATIONSHIP(Event[At], Day[Date]), Day[Date] <= A)",
    "[Units] * RELATED(Person[Rate])",
    "[Same] - Event[Qty]",
    "CALCULATE([Units], ALL(Person))",
    "CALCULATE([Units], ALL(Event), VALUES(Event[Kind]))",
    "CALCULATE([Same], ALL(Day))",
];

/// Values of a row of `Team`.
const OF_TEAM: &[&str] = &[
    "[Units] - Team[Goal]",
    "[Last]",
    "CALCULATE(COUNTROWS(Person)) + [Events]",
];

/// Rows of rows, and columns `SUMMARIZE` adds.
const NESTED: &[&str] = &[
    // (what follows is made into a tree by the first cell that needs it)
    "VAR J = K * 2 RETURN IF(NOT ISBLANK(J), SUMX(Person, [Units] * J) + J)",
    "IF([Events] > 2, SUMX(VALUES(Event[Kind]), VAR C = Event[Kind] RETURN LEN(C) * [Units] + K), K)",
    "VAR J = [Units] RETURN DIVIDE(1, 0, COUNTROWS(FILTER(Person, [Units] > J)) + J)",
    "SUMX(FILTER(ADDCOLUMNS(VALUES(Person[Born]), \"@u\", [Units], \"@e\", [Events]), [@u] > K), [@u] - [@e])",
    "COUNTROWS(FILTER(SUMMARIZE(Event, Event[Person], \"@l\", MAX(Event[At])), \
     [@l] = CALCULATE(MAX(Event[At]), ALLEXCEPT(Event, Event[Person]))))",
    "AVERAGEX(Person, SUMX(VALUES(Event[Kind]), [Units] * K))",
    "AVERAGEX(VALUES(Person[Born]), CALCULATE(SUMX(Person, [Units] * Person[Rate])))",
    "SUMX(Person, CALCULATE(AVERAGEX(Team, [Units])))",
    "SUMX(Team, CALCULATE(SUMX(VALUES(Team[Zone]), CALCULATE([Events], ALL(Team[Id])))))",
    "SUMX(Person, CALCULATE(MAXX(VALUES(Person[Team]), [Units])))",
    "SUMX(Team, CALCULATE(COUNTROWS(FILTER(Person, [Units] > K))))",
    "SUMX(Person, VAR G = [Units] RETURN IF(ISEMPTY(FILTER(Day, Day[Month] <= G && G < 9)), 1, 2))",
    "CALCULATE(COUNTROWS(FILTER(Event, MOD(Event[Qty], 2) = 0)), USERELATIONSHIP(Event[Date], Day[Date]))",
    "SUMX(FILTER(Event, INT(Event[At]) > K + 44200), Event[Qty] * 2)",
    "VAR L = MAX(Day[Date]) RETURN CALCULATE([Events], USERELATIONSHIP(Event[At], Day[Date]), Day[Date] <= L)",
    "VAR L = MAX(Day[Date]) RETURN CALCULATE([Units], USERELATIONSHIP(Person[Hired], Day[Date]), Day[Date] <= L)",
    "DIVIDE([Units], COUNTROWS(FILTER(Person, Person[Born] - 1980 >= K && NOT ISBLANK(Person[Name]))))",
];

const GROUPS: &[&str] = &[
    "Team[Zone]",
    "Day[Month]",
    "Event[Kind]",
    "Person[Born]",
    "Team[Id]",
    "Person[Name]",
];

const FILTERS: &[&str] = &[
    "FILTER(ALL(Day[Date]), Day[Date] > DATE(2021, 1, 12))",
    "TREATAS({\"a\", \"b\"}, Event[Kind])",
    "FILTER(ALL(Person[Born]), Person[Born] <> 1982)",
    "TREATAS({\"Z1\"}, Team[Zone])",
    "FILTER(ALL(Event[Qty]), Event[Qty] > -1)",
];

/// A measure for each row, as a value of a cell.
fn item(r: &mut Rng) -> String {
    let (t, bodies) = *r.pick(&[
        ("Person", OF_PERSON),
        ("Person", OF_PERSON),
        ("Event", OF_EVENT),
        ("Event", OF_EVENT),
        ("Team", OF_TEAM),
    ]);
    let body = *r.pick(bodies);
    let source = match (t, r.below(5)) {
        ("Person", 0) => "FILTER(Person, Person[Born] <= 1980 + K)".to_string(),
        ("Event", 0) => "FILTER(Event, Event[Kind] = \"a\")".to_string(),
        _ => t.to_string(),
    };
    let e = match r.below(9) {
        // a table held by a variable, with a column of its own
        5 | 6 => format!(
            "VAR T = FILTER(ADDCOLUMNS({source}, \"@x\", {body}), NOT ISBLANK([@x])) \
             RETURN DIVIDE(SUMX(T, [@x] * 2), COUNTROWS(T))"
        ),
        7 | 8 => (*r.pick(NESTED)).to_string(),
        0 => format!("COUNTROWS(FILTER({source}, ({body}) > K))"),
        1 => format!("AVERAGEX({source}, {body})"),
        2 => format!("MAXX({source}, {body})"),
        _ => format!("SUMX({source}, {body})"),
    };
    format!("VAR K = MAX(Event[Qty]) - 1 RETURN {e}")
}

fn setting(name: &str, default: u64) -> u64 {
    let v = bicraft_env::var(name).ok();
    v.and_then(|v| v.parse().ok()).unwrap_or(default)
}

#[test]
fn a_measure_for_each_row_agrees_with_the_reference() {
    let _evaluator = crate::preview::by_evaluator();
    let cases = setting("BICRAFT_FUZZ_CASES", 300);
    let mut r = Rng(setting("BICRAFT_FUZZ_SEED", 643));
    let mut s = Session::new();
    let (rows, ends) = (over_hits(), within_hits());
    let mut answered = 0u64;
    for case in 0..cases {
        if case % 12 == 0 {
            s = model(&mut r);
        }
        let mut groups: Vec<&str> = Vec::new();
        for _ in 0..r.below(3) {
            let g = *r.pick(GROUPS);
            if !groups.contains(&g) {
                groups.push(g);
            }
        }
        let filters: Vec<&str> = (0..r.below(3)).map(|_| *r.pick(FILTERS)).collect();
        let mut args: Vec<String> = groups.iter().chain(&filters).map(|x| (*x).to_string()).collect();
        let query = if r.chance(12) {
            // the rows themselves, as a calculated column asks them
            let body = *r.pick(OF_EVENT);
            let id = "\"id\", Event[Id]";
            let mut of = format!("SELECTCOLUMNS(Event, {id}, \"v\", VAR K = 1 RETURN {body})");
            if let [f, ..] = filters.as_slice() {
                of = format!("CALCULATETABLE({of}, {f})");
            }
            format!("EVALUATE {of} ORDER BY [id]")
        } else {
            args.push(format!("\"v\", {}", item(&mut r)));
            let by = match groups.is_empty() {
                true => String::new(),
                false => format!(" ORDER BY {}", groups.join(", ")),
            };
            format!("EVALUATE SUMMARIZECOLUMNS({}){by}", args.join(", "))
        };
        let want = evaluate(&mut s, &query, false);
        if let Some(why) = super::batch::plan_differs(&s, &query, &want, 1e3) {
            panic!("case {case}: {why}");
        }
        s.execute("dax.clear_cache", &json!({})).unwrap();
        for way in ["cold", "warm", "row by row"] {
            // (a row turned into filters by itself, `preview_eval_onerow.rs`)
            set_cells_off(way == "row by row");
            let got = evaluate(&mut s, &query, true);
            set_cells_off(false);
            let ok = match (&want, &got) {
                (Ok(a), Ok(b)) => same(a, b),
                (a, b) => a.is_err() == b.is_err(),
            };
            assert!(
                ok,
                "case {case}, {way}: {query}\nreference: {want:?}\ngot: {got:?}"
            );
        }
        answered += u64::from(want.is_ok());
        s.execute("dax.clear_cache", &json!({})).unwrap();
    }
    let (now, ended) = (over_hits(), within_hits());
    eprintln!("{cases} cases, {answered} answered, {rows:?} to {now:?} tables, {ends} to {ended} in order");
    assert!(answered * 10 > cases * 9, "{answered} of {cases} answered");
    assert!((now[1] - rows[1]) as u64 * 3 > cases, "{rows:?} {now:?}");
    assert!((ended - ends) as u64 * 10 > cases, "{ends} {ended}");
}

/// Few persons, each of a team of their own: the team then tells the person, whose place among the cells'
/// columns is left out, and the rows around keep theirs.
#[test]
fn a_row_told_by_another_column_keeps_its_place() {
    let q = "EVALUATE SUMMARIZECOLUMNS(Person[Name], Day[Month], \"v\", \
             SUMX(Person, CALCULATE(MAXX(VALUES(Person[Team]), [Units])))) ORDER BY Person[Name], Day[Month]";
    for seed in 0..60 {
        let mut s = model_of(&mut Rng(seed), 3, true);
        let want = evaluate(&mut s, q, false).unwrap();
        assert!(same(&want, &evaluate(&mut s, q, true).unwrap()), "seed {seed}");
    }
}

/// Events whose own date is no day of the calendar, through an inactive relationship: a condition on the day
/// keeps them where another relationship gives the calendar a blank row, and nowhere else.
#[test]
fn rows_without_a_day_are_kept_with_the_blank_row_alone() {
    let q = "EVALUATE SUMMARIZECOLUMNS(Day[Month], \"v\", VAR L = MAX(Day[Date]) RETURN CALCULATE([Events], \
             USERELATIONSHIP(Event[At], Day[Date]), Day[Date] <= L)) ORDER BY Day[Month]";
    for seed in 0..20 {
        let mut s = model_of(&mut Rng(seed), 9, false);
        let want = evaluate(&mut s, q, false).unwrap();
        assert!(same(&want, &evaluate(&mut s, q, true).unwrap()), "seed {seed}");
    }
}

/// Values of columns of two tables kept together: sums and counts under a filter of pairs are those of
/// each pair added up, whatever groups them, and a visual filtered by a measure keeps its own rows.
#[test]
fn values_of_two_tables_kept_together_add_up_pair_by_pair() {
    let cases = setting("BICRAFT_FUZZ_CASES", 200) / 2;
    let mut r = Rng(setting("BICRAFT_FUZZ_SEED", 491));
    let mut s = Session::new();
    let mut left_out = 0u64;
    for case in 0..cases {
        if case % 10 == 0 {
            s = model(&mut r);
        }
        let (a, b) = *r.pick(&[
            ("Team[Zone]", "Day[Month]"),
            ("Person[Born]", "Event[Kind]"),
            ("Event[Kind]", "Day[Month]"),
            ("Team[Zone]", "Person[Born]"),
        ]);
        let value = |c: &str, r: &mut Rng| match c {
            "Team[Zone]" => format!("\"Z{}\"", 1 + r.below(2)),
            "Day[Month]" => format!("{}", 1 + r.below(3)),
            "Event[Kind]" => (*r.pick(&["\"a\"", "\"b\"", "\"c\""])).to_string(),
            _ => format!("{}", 1980 + r.below(5)),
        };
        let mut pairs: Vec<(String, String)> = Vec::new();
        for _ in 0..2 + r.below(3) {
            let p = (value(a, &mut r), value(b, &mut r));
            if !pairs.contains(&p) {
                pairs.push(p);
            }
        }
        let m = *r.pick(&["[Units]", "[Total]", "[Events]"]);
        let group = *r.pick(GROUPS);
        let rows: Vec<String> = pairs.iter().map(|(x, y)| format!("({x}, {y})")).collect();
        let together = format!(
            "CALCULATE({m}, KEEPFILTERS(TREATAS({{{}}}, {a}, {b})))",
            rows.join(", ")
        );
        let each: Vec<String> = (pairs.iter())
            .map(|(x, y)| format!("CALCULATE({m}, KEEPFILTERS({a} = {x}), KEEPFILTERS({b} = {y}))"))
            .collect();
        let of = |e: &str| format!("EVALUATE SUMMARIZECOLUMNS({group}, \"v\", {e}) ORDER BY {group}");
        let want = evaluate(&mut s, &of(&each.join(" + ")), false).unwrap();
        // the rows of a visual that a measure keeps, as a report writes them
        let kept = format!(
            "DEFINE VAR F = FILTER(KEEPFILTERS(SUMMARIZECOLUMNS({a}, {b}, \"m\", {m})), [m] > 2) \
             EVALUATE SUMMARIZECOLUMNS({a}, {b}, F, \"v\", {m}) ORDER BY {a}, {b}"
        );
        let listed =
            format!("EVALUATE FILTER(SUMMARIZECOLUMNS({a}, {b}, \"v\", {m}), [v] > 2) ORDER BY {a}, {b}");
        let listed = evaluate(&mut s, &listed, false).unwrap();
        for storage in [false, true] {
            let got = evaluate(&mut s, &of(&together), storage).unwrap();
            assert!(
                same(&want, &got),
                "case {case} {storage}: {together}\n{want}\n{got}"
            );
            let got = evaluate(&mut s, &kept, storage).unwrap();
            assert!(
                same(&listed, &got),
                "case {case} {storage}: {kept}\n{listed}\n{got}"
            );
        }
        // each column's values alone let more through
        let apart = |i: usize| -> String {
            let of = |(x, y): &(String, String)| if i == 0 { x.clone() } else { y.clone() };
            pairs.iter().map(of).collect::<Vec<_>>().join(", ")
        };
        let apart = format!(
            "CALCULATE({m}, KEEPFILTERS({a} IN {{{}}}), KEEPFILTERS({b} IN {{{}}}))",
            apart(0),
            apart(1)
        );
        left_out += u64::from(!same(&want, &evaluate(&mut s, &of(&apart), false).unwrap()));
        s.execute("dax.clear_cache", &json!({})).unwrap();
    }
    assert!(
        left_out * 5 > cases,
        "{left_out} of {cases} differ from each column's values alone"
    );
}

/// The usual ways to ask a measure for each row are computed for all the cells at once.
#[test]
fn usual_measures_of_rows_are_computed_at_once() {
    let _evaluator = crate::preview::by_evaluator();
    let mut s = model_of(&mut Rng(7), 20, false);
    let mut left = Vec::new();
    for body in [
        // the value of what is held, those below nothing, those without anything
        "SUMX(Person, [Units] * Person[Rate])",
        "COUNTROWS(FILTER(Person, [Units] < 0))",
        "COUNTROWS(FILTER(Person, Person[Born] > 1980 && ISEMPTY(RELATEDTABLE(Event))))",
        // the last value of each by a day of the cell
        "VAR D = MAX(Day[Date]) RETURN SUMX(Person, Person[Rate] * \
         CALCULATE(MAXX(TOPN(1, Event, Event[Date], DESC), Event[Qty]), Day[Date] <= D))",
        "SUMX(FILTER(Person, Person[Born] <> 1981), VAR L = CALCULATE(MAX(Event[At])) \
         RETURN CALCULATE(SUM(Event[Amount]), Event[At] = L))",
        // the next of the same person
        "SUMX(Event, VAR A = Event[At] VAR N = CALCULATE(MIN(Event[At]), ALLEXCEPT(Event, Event[Person]), Event[At] > A) \
         RETURN IF(NOT ISBLANK(N) && N <= A + 2, 1))",
        "COUNTROWS(FILTER(SUMMARIZE(Event, Event[Person], \"@l\", MAX(Event[At])), \
         [@l] = CALCULATE(MAX(Event[At]), ALLEXCEPT(Event, Event[Person]))))",
        // averages of averages, a table held by a variable
        "VAR S = FILTER(ADDCOLUMNS(VALUES(Team), \"@a\", [Share]), NOT ISBLANK([@a])) \
         RETURN DIVIDE(SUMX(S, [@a] * Team[Goal]), SUMX(S, Team[Goal]))",
        "VAR D = MAX(Day[Date]) VAR H = FILTER(ADDCOLUMNS(Person, \"@u\", [Units], \"@f\", \
         CALCULATE(MIN(Event[Date]), Event[Kind] = \"a\", ALL(Day))), [@u] > 0) \
         RETURN DIVIDE(SUMX(H, [@u] * DATEDIFF([@f], D, DAY)), SUMX(H, [@u]))",
        "COUNTROWS(FILTER(VALUES(Person[Id]), VAR G = [Units] RETURN NOT ISEMPTY(FILTER(Team, Team[Goal] < G))))",
        "CALCULATE(COUNTROWS(FILTER(Event, HOUR(Event[At]) < 12)), USERELATIONSHIP(Event[Date], Day[Date])) + 0",
        "COUNTROWS(FILTER(VALUES(Person[Id]), VAR G = ROUND([Share], 1) RETURN NOT ISBLANK(G) && G >= 0))",
    ] {
        let q = format!("EVALUATE SUMMARIZECOLUMNS(Team[Zone], Day[Month], \"v\", {body})");
        let hits = cells_hits().0;
        let got = evaluate(&mut s, &q, true).unwrap();
        if cells_hits().0 == hits {
            left.push(body);
        }
        assert!(same(&got, &evaluate(&mut s, &q, false).unwrap()), "{q}");
    }
    assert!(left.is_empty(), "cell by cell:\n{}", left.join("\n"));
}

/// A calculated column that asks for the row before of the same customer is computed for all the rows at once,
/// whichever way it is written.
#[test]
fn a_calculated_column_of_the_row_before_is_computed_at_once() {
    let _evaluator = crate::preview::by_evaluator();
    let model = bicraft_tmsl::read(
        r#"{"name": "m", "model": {"tables": [{"name": "Sub", "columns": [
            {"name": "Id", "dataType": "int64", "sourceColumn": "Id"},
            {"name": "Who", "dataType": "int64", "sourceColumn": "Who"},
            {"name": "Start", "dataType": "int64", "sourceColumn": "Start"},
            {"name": "End", "dataType": "int64", "sourceColumn": "End"}]}]}}"#,
    )
    .unwrap();
    let mut r = Rng(5);
    let rows: Vec<[i64; 3]> = (0..3000)
        .map(|_| {
            let start = r.below(900) as i64;
            [r.below(400) as i64, start, start + r.below(40) as i64]
        })
        .collect();
    let of = |k: usize| rows.iter().map(|r| CellValue::Int(r[k])).collect::<Vec<_>>();
    let mut ev = super::structural::StructEval::new(None, model, 10_000);
    let columns = [
        ("Id".to_string(), (0..3000).map(CellValue::Int).collect()),
        ("Who".to_string(), of(0)),
        ("Start".to_string(), of(1)),
        ("End".to_string(), of(2)),
    ];
    ev.provide("Sub", rows.len(), &columns, false).unwrap();
    // the greatest end among the rows of the customer that start before; of the last of them, the greatest
    let before = |r: &[i64; 3], last: bool| {
        let own = rows.iter().filter(|x| x[0] == r[0] && x[1] < r[1]);
        let start = own.clone().map(|x| x[1]).max();
        let own = own.filter(|x| !last || Some(x[1]) == start);
        own.map(|x| x[2]).max()
    };
    for (dax, last) in [
        (
            "VAR S = Sub[Start] RETURN CALCULATE(MAX(Sub[End]), ALLEXCEPT(Sub, Sub[Who]), Sub[Start] < S)",
            false,
        ),
        (
            "VAR S = Sub[Start] RETURN MAXX(TOPN(1, CALCULATETABLE(Sub, ALLEXCEPT(Sub, Sub[Who]), Sub[Start] < S), \
             Sub[Start], DESC), Sub[End])",
            true,
        ),
        (
            "VAR S = Sub[Start] VAR P = TOPN(1, FILTER(CALCULATETABLE(Sub, ALLEXCEPT(Sub, Sub[Who])), Sub[Start] < S), \
             Sub[Start], DESC) RETURN MAXX(P, Sub[End])",
            true,
        ),
    ] {
        let hits = over_hits()[0];
        let got = ev.column("Sub", dax).unwrap();
        assert_eq!(over_hits()[0], hits + 1, "{dax}");
        for (i, r) in rows.iter().enumerate() {
            let v = match got.get(i) {
                Some(CellValue::Real(x)) => Some(*x as i64),
                Some(CellValue::Int(n)) => Some(*n),
                _ => None,
            };
            assert_eq!(v, before(r, last), "{dax}, row {i}");
        }
    }
}
