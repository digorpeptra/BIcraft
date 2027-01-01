//! What the comparison of a visual's rows leaves out (G285): the visuals it does not draw (pies, treemaps, scatter and
//! waterfall charts, bars beside lines, cards, gauges), and every visual with little memory: the rows of a session without a
//! limit, or words that say it is the memory. The rows loaded from a database beside the same rows held are in
//! `preview_eval_dq_same_tests.rs`.
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use super::*;

/// Each visual that [`visual`] and [`summarized`] do not draw, with its wells: the role, whether it takes a value, the fewest
/// fields and the most.
type Wells = &'static [(&'static str, bool, u64, u64)];
const OTHERS: &[(&str, Wells)] = &[
    ("pieChart", &[("Category", false, 1, 1), ("Y", true, 1, 1)]),
    ("donutChart", &[("Category", false, 1, 2), ("Y", true, 1, 1)]),
    ("donutChart", &[("Y", true, 2, 3)]),
    (
        "treemap",
        &[
            ("Group", false, 1, 1),
            ("Details", false, 0, 1),
            ("Values", true, 1, 1),
        ],
    ),
    ("funnel", &[("Category", false, 1, 1), ("Y", true, 1, 1)]),
    (
        "waterfallChart",
        &[
            ("Category", false, 1, 1),
            ("Breakdown", false, 0, 1),
            ("Y", true, 1, 1),
        ],
    ),
    (
        "scatterChart",
        &[
            ("Category", false, 1, 1),
            ("X", true, 1, 1),
            ("Y", true, 1, 1),
            ("Size", true, 0, 1),
        ],
    ),
    (
        "scatterChart",
        &[
            ("Category", false, 1, 1),
            ("Series", false, 1, 1),
            ("X", true, 1, 1),
            ("Y", true, 1, 1),
        ],
    ),
    (
        "lineClusteredColumnComboChart",
        &[("Category", false, 1, 1), ("Y", true, 1, 2), ("Y2", true, 1, 2)],
    ),
    (
        "lineStackedColumnComboChart",
        &[
            ("Category", false, 1, 1),
            ("Series", false, 1, 1),
            ("Y", true, 1, 1),
            ("Y2", true, 1, 1),
        ],
    ),
    (
        "ribbonChart",
        &[
            ("Category", false, 1, 1),
            ("Series", false, 1, 1),
            ("Y", true, 1, 1),
        ],
    ),
    (
        "hundredPercentStackedColumnChart",
        &[
            ("Category", false, 1, 1),
            ("Series", false, 1, 1),
            ("Y", true, 1, 1),
        ],
    ),
    ("card", &[("Values", true, 1, 1)]),
    ("cardVisual", &[("Data", true, 1, 3)]),
    ("multiRowCard", &[("Values", false, 1, 1), ("Values", true, 1, 2)]),
    (
        "gauge",
        &[
            ("Y", true, 1, 1),
            ("TargetValue", true, 0, 1),
            ("MaxValue", true, 0, 1),
        ],
    ),
    (
        "kpi",
        &[
            ("Indicator", true, 1, 1),
            ("TrendLine", false, 1, 1),
            ("Goal", true, 0, 1),
        ],
    ),
];

/// One of [`OTHERS`] on fields of the model, under a filter on a column, on a value or a top N now and then.
fn other(r: &mut Draw) -> Shown {
    let (kind, wells) = *r.pick(OTHERS);
    let mut fields: Vec<(&str, String)> = Vec::new();
    for &(role, value, least, most) in wells {
        for _ in 0..least + r.below(most - least + 1) {
            // (a field is once in a visual)
            for _ in 0..20 {
                let field = if value {
                    shown_value(r)
                } else {
                    r.group().to_string()
                };
                if !fields.iter().any(|(_, f)| *f == field) {
                    fields.push((role, field));
                    break;
                }
            }
        }
    }
    let mut then = Vec::new();
    if r.chance(45) {
        then.push((
            "visual.filter",
            match r.below(4) {
                0 => json!({"field": "Sales[Tag]", "in": ["ab", "x", null]}),
                1 => json!({"field": "Sales[Qty]", "op": ">", "value": r.below(6)}),
                2 => json!({"field": "Prod[Name]", "in": ["AB", "é", "", null]}),
                _ => json!({"field": "Cal[Year]", "op": "<=", "value": 2021}),
            },
        ));
    }
    let grouped = !fields[0].1.contains('(') && !fields[0].1.starts_with('[');
    if grouped && r.chance(30) {
        let by = format!("[{}]", r.pick(&["Units", "Lines", "Held"]));
        then.push((
            "visual.filter",
            match r.below(2) {
                0 => json!({"field": by, "op": r.pick(&["<=", ">"]), "value": r.below(9)}),
                _ => json!({"field": fields[0].1, "top": 1 + r.below(4), "by": by, "direction": r.pick(&["top", "bottom"])}),
            },
        ));
    }
    let list: Vec<Value> = fields
        .iter()
        .map(|(role, field)| json!({"role": role, "field": field}))
        .collect();
    Shown {
        what: format!("{kind} {fields:?} then {then:?}"),
        add: json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 300, "height": 200, "fields": list}),
        then,
    }
}

/// A report of `asked` over the data of `d`: each visual's name, with what it is.
fn reported(d: &Data, asked: Vec<Shown>) -> (Session, Vec<(Value, String)>) {
    let mut s = Session::new();
    for (id, p) in steps(d, false) {
        run(&mut s, id, p);
    }
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    run(
        &mut s,
        "page.rename",
        json!({"page": page, "display_name": "Main"}),
    );
    let mut visuals = Vec::new();
    for Shown { add, then, what } in asked {
        let v = run(&mut s, "visual.add", add)["visual"].clone();
        for (id, mut p) in then {
            p["page"] = json!("Main");
            p["visual"] = v.clone();
            run(&mut s, id, p);
        }
        visuals.push((v, what));
    }
    inject(&s, d);
    (s, visuals)
}

/// How the rows of a visual are made here.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Made {
    /// By the judge of the tests.
    Evaluator,
    /// By the plan by blocks, as users have it.
    Plan,
}

fn rows(s: &mut Session, v: &Value, made: Made) -> Value {
    fresh(s);
    let p = json!({"page": "Main", "visual": v});
    let ask = || super::super::query::without_time_budget(|| s.execute("visual.rows", &p));
    let data = super::super::asked_of(made == Made::Plan, ask);
    match data {
        Ok(d) => d["data"].clone(),
        Err(e) => json!({"status": "refused", "reason": e}),
    }
}

/// Whether the data of a visual says somewhere that there was no memory for it.
fn of_memory(d: &Value) -> bool {
    match d {
        Value::String(t) => t.contains("memory"),
        Value::Array(a) => a.iter().any(of_memory),
        Value::Object(o) => o.values().any(of_memory),
        _ => false,
    }
}

/// What two answers of a visual differ in, for a failure.
fn told(want: &Value, got: &Value) -> String {
    let (want, got) = parted(want, got, EXACT);
    let cut = |v: &Value| v.to_string().chars().take(1_600).collect::<String>();
    format!("\n  want {}\n  got  {}", cut(&want), cut(&got))
}

/// The visuals that the other comparison does not draw have the judge's rows by the plan.
#[test]
fn the_other_visuals_have_the_judge_s_rows() {
    let _own = super::super::batch::own_types();
    let cases = var("BICRAFT_FUZZ_CASES", 120);
    let start = var("BICRAFT_FUZZ_SEED", 0x0285_C001);
    let mut failures: Vec<String> = Vec::new();
    let mut kinds = std::collections::BTreeMap::<String, usize>::new();
    let mut refused = std::collections::BTreeMap::<String, usize>::new();
    let mut answered = 0u64;
    for seed in (0..cases.div_ceil(PER_MODEL)).map(|m| start.wrapping_add(m)) {
        let mut r = Rng(seed);
        let d = data(&mut r, true);
        let mut r = Draw::of(r, &d);
        let (mut s, visuals) = reported(&d, (0..PER_MODEL).map(|_| other(&mut r)).collect());
        for (k, (v, what)) in visuals.iter().enumerate() {
            let secured = k % 3 != 0;
            view(&mut s, &d, secured);
            let want = rows(&mut s, v, Made::Evaluator);
            if want["status"] != "ok" || stopped(&want) {
                let why = want["reason"]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(90)
                    .collect();
                *refused.entry(why).or_default() += 1;
                continue;
            }
            answered += 1;
            let kind = what.split(' ').next().unwrap_or_default();
            *kinds.entry(kind.to_string()).or_default() += 1;
            let got = rows(&mut s, v, Made::Plan);
            if !stopped(&got) && !close(&want, &got, EXACT) {
                let roles = secured.then_some(&d.roles);
                failures.push(format!(
                    "seed {seed}, roles {roles:?}: {what}{}",
                    told(&want, &got)
                ));
            }
        }
        if failures.len() >= 6 {
            break;
        }
    }
    println!("{answered} answered: {kinds:#?}, refused {refused:#?}");
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
    assert!(answered * 2 > cases, "{answered} of {cases}: {refused:?}");
}

/// Every kind of visual under limits from what it needs down to nearly nothing: the rows it has without a limit, or that there
/// is no memory; then, the limit gone, its rows again. Nothing stays reserved.
#[test]
fn a_visual_with_little_memory_has_its_rows_or_says_so() {
    let cases = var("BICRAFT_FUZZ_CASES", 60);
    let start = var("BICRAFT_FUZZ_SEED", 0x0285_D001);
    let mut failures: Vec<String> = Vec::new();
    let (mut answered, mut refused) = (0u64, 0u64);
    // (the two first: a top N, then a sum over the values of a column, drawn from columns that no memory was left for)
    let seeds = (0..cases.div_ceil(PER_MODEL)).map(|m| start.wrapping_add(m));
    for seed in [70_035, 30_043].into_iter().chain(seeds) {
        let mut r = Rng(seed);
        let rows_held = 600 + r.below(3_000);
        let d = data_of(&mut r, true, rows_held);
        let mut r = Draw::of(r, &d);
        let asked = (0..PER_MODEL)
            .map(|k| match k % 4 {
                0 => visual(&mut r),
                1 => summarized(&mut r),
                2 => list(&mut r),
                _ => other(&mut r),
            })
            .collect();
        let (mut s, visuals) = reported(&d, asked);
        let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
        s.preview.lock().memory.pool = Some(pool);
        'visuals: for (k, (v, what)) in visuals.iter().enumerate() {
            let secured = k % 3 != 0;
            view(&mut s, &d, secured);
            pool.set_limit(None);
            let want = rows(&mut s, v, Made::Plan);
            if stopped(&want) {
                continue;
            }
            for limit in [1_000_000, 300_000, 100_000, 30_000, 8_000, 1] {
                // (the last asks the same without a limit again: a refusal is not kept)
                for limit in [Some(limit), None] {
                    pool.set_limit(limit);
                    let got = rows(&mut s, v, Made::Plan);
                    if limit.is_some() && of_memory(&got) {
                        refused += 1;
                        continue;
                    }
                    answered += 1;
                    if !close(&want, &got, EXACT) {
                        let roles = secured.then_some(&d.roles);
                        failures.push(format!(
                            "seed {seed}, limit {limit:?}, roles {roles:?}: {what}{}",
                            told(&want, &got)
                        ));
                        continue 'visuals;
                    }
                }
            }
            let left = pool.stats().class(bicraft_mem::Class::Query);
            assert_eq!(left, 0, "seed {seed}: {what}");
        }
        if failures.len() >= 6 {
            break;
        }
    }
    println!("{answered} answered, {refused} without memory");
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
    assert!(
        answered > refused && refused > cases / 4,
        "{answered} answered, {refused} without memory"
    );
}

/// A list of columns alone has no row for the facts that match none of its table's rows, whether its rows are read one by one or, for
/// want of room, listed by the store: a server's limit added a blank to the lists that a condition on a measure filters. A row of the
/// table that is blank itself stays.
#[test]
fn a_list_has_no_blank_member_where_memory_is_short() {
    let mut d = Few::new();
    for (k, name) in [(1, text("a")), (2, text("b")), (3, null())] {
        let of = [("Id", CellValue::Int(k)), ("Name", name), ("Cat", text("K0"))];
        d.row("Prod", &of);
    }
    for (prod, n) in [(1, 3), (2, 9), (3, 4), (8, 5)] {
        d.row(
            "Sales",
            &[("Prod", CellValue::Int(prod)), ("Qty", CellValue::Int(n))],
        );
    }
    let list = |fields: &[&str], least: i64| {
        let fields: Vec<Value> = fields
            .iter()
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        Shown {
            add: json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields}),
            then: vec![(
                "visual.filter",
                json!({"field": "[Units]", "op": ">", "value": least}),
            )],
            what: String::new(),
        }
    };
    let asked = vec![
        list(&["Prod[Id]"], 1),
        list(&["Prod[Name]"], 1),
        list(&["Prod[Name]"], 4),
        list(&["Prod[Id]", "Prod[Name]"], 1),
    ];
    let (mut s, visuals) = reported(&d.0, asked);
    let want = [
        json!([[1], [2], [3]]),
        json!([[null], ["a"], ["b"]]),
        // (4 of the product without a name and 5 of no product are 9 under the blank)
        json!([[null], ["b"]]),
        json!([[1, "a"], [2, "b"], [3, null]]),
    ];
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    s.preview.lock().memory.pool = Some(pool);
    for limit in [None, Some(4_000_000)] {
        pool.set_limit(limit);
        for ((v, _), want) in visuals.iter().zip(&want) {
            let got = rows(&mut s, v, Made::Plan);
            assert_eq!(&got["rows"], want, "under {limit:?}: {got}");
        }
    }
}

/// The sales kept as a filter under a relationship that a question turned on group as they are listed there: read by the relationship
/// that is off, none of them led to its day any more, and `SUMMARIZECOLUMNS` had no group of a column of theirs.
#[test]
fn rows_kept_as_a_filter_under_a_changed_relationship_have_their_groups() {
    let under = |table: &str| {
        format!(
            "CALCULATETABLE(CALCULATETABLE({table}, FILTER(Sales, TRUE())), USERELATIONSHIP(Sales[Ship], Cal[Date]))"
        )
    };
    let counted = |table: &str| format!("COUNTROWS({})", under(table));
    let q = format!(
        "EVALUATE ROW(\"listed\", {}, \"grouped\", {}, \"valued\", {}, \"filtered\", {})",
        counted("VALUES(Sales[Tag])"),
        counted("SUMMARIZECOLUMNS(Sales[Tag])"),
        counted("SUMMARIZECOLUMNS(Sales[Tag], \"n\", COUNTROWS(Sales))"),
        counted("FILTERS(Sales[Tag])"),
    );
    for seed in 61_119..61_122 {
        let d = data(&mut Rng(seed), false);
        let mut s = session(&d);
        for plan in [false, true] {
            fresh(&mut s);
            let got = match plan {
                true => super::super::batch::by_plan(|| evaluate(&mut s, &q, true)).0,
                false => reference(&mut s, &q),
            };
            let row = rows_of(&got.unwrap())[0].clone();
            assert!(row["[listed]"].as_u64() > Some(0), "seed {seed}: {row}");
            for of in ["[grouped]", "[valued]", "[filtered]"] {
                assert_eq!(row[of], row["[listed]"], "seed {seed}, by the plan {plan}: {row}");
            }
        }
    }
}

/// The limits that a question is asked under, in bytes.
const LIMITS: [usize; 9] = [1_000_000, 200_000, 60_000, 30_000, 16_000, 8_000, 4_000, 2_000, 1];

/// Under which limit the plan gives another answer to `q` than without one, and the two.
fn differs_under_a_limit(
    s: &mut Session,
    pool: &'static bicraft_mem::Pool,
    q: &str,
    seen: &mut [u64; 2],
) -> Option<String> {
    let mut ask = |limit: Option<usize>| {
        pool.set_limit(limit);
        fresh(s);
        let a = super::super::batch::by_plan(|| evaluate(s, q, true)).0;
        pool.set_limit(None);
        a
    };
    let want = ask(None);
    let ordered = q.contains("ORDER BY") || q.contains("EVALUATE ROW");
    for limit in LIMITS {
        let got = ask(Some(limit));
        if matches!(&got, Err(e) if e.contains("memory")) {
            seen[1] += 1;
        } else if agree(&want, &got, ordered, EXACT) {
            seen[0] += 1;
        } else {
            let (want, got) = apart(&want, &got, EXACT);
            return Some(format!("under {limit} bytes\n  want {want}\n  got  {got}"));
        }
    }
    None
}

/// Questions over models with calculation groups, many-to-many relationships and roles, under limits down to nothing: the plan's
/// answer without a limit, or that there is no memory.
#[test]
fn a_question_under_roles_with_little_memory_has_its_answer_or_says_so() {
    let cases = var("BICRAFT_FUZZ_CASES", 240);
    let start = var("BICRAFT_FUZZ_SEED", 0x0285_9001);
    let mut failures: Vec<String> = Vec::new();
    let mut seen = [0u64; 2];
    // (the first: a sum of 130 operands for each day, each asking those under it again by halves, which took minutes)
    let seeds = (0..cases.div_ceil(PER_MODEL)).map(|m| start.wrapping_add(m));
    for seed in std::iter::once(65_010).chain(seeds) {
        let mut r = Rng(seed);
        let d = data(&mut r, false);
        let mut s = session(&d);
        let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
        s.preview.lock().memory.pool = Some(pool);
        let mut r = Draw::of(r, &d);
        for k in 0..PER_MODEL {
            let mut q = query(&mut r);
            if var("BICRAFT_FUZZ_SHOWN", 0) == 1 {
                println!("seed {seed} query {k}: {}", q.text());
            }
            view(&mut s, &d, k % 3 != 0);
            let Some(mut why) = differs_under_a_limit(&mut s, pool, &q.text(), &mut seen) else {
                continue;
            };
            // the smallest question that still does
            let mut tries = 0;
            'smaller: while tries < 400 {
                for p in q.simpler() {
                    tries += 1;
                    if p.text().len() < q.text().len()
                        && let Some(w) = differs_under_a_limit(&mut s, pool, &p.text(), &mut [0; 2])
                    {
                        (q, why) = (p, w);
                        continue 'smaller;
                    }
                }
                break;
            }
            let roles = (k % 3 != 0).then_some(&d.roles);
            failures.push(format!(
                "seed {seed} query {k}, roles {roles:?}: {}\n  {why}",
                q.text()
            ));
            break;
        }
        if failures.len() >= 5 {
            break;
        }
    }
    println!("{} answered, {} without memory", seen[0], seen[1]);
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
    assert!(seen[0] > seen[1] && seen[1] > cases, "{seen:?}");
}

/// The filter of a role is judged on the blank member of its table too, for the facts without a match. Where there was no memory to judge
/// it, the facts were hidden without a word: an empty answer, or a total without them.
#[test]
fn a_role_short_of_memory_hides_no_fact_without_a_word() {
    let mut d = Few::new();
    d.row("Cat", &[("Key", text("K0")), ("Rank", CellValue::Int(1))]);
    d.row("Prod", &[("Id", CellValue::Int(1)), ("Cat", text("K0"))]);
    d.row("Prod", &[("Id", CellValue::Int(2)), ("Cat", text("none"))]);
    for (prod, n) in [(1, 3), (2, 9), (8, 5)] {
        d.row(
            "Sales",
            &[("Prod", CellValue::Int(prod)), ("Qty", CellValue::Int(n))],
        );
    }
    d.0.roles = vec![vec![("Cat", "Cat[Rank] <> 1")]];
    let mut s = session(&d.0);
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    s.preview.lock().memory.pool = Some(pool);
    view(&mut s, &d.0, true);
    let q = "EVALUATE ROW(\"n\", [Units])";
    let (mut right, mut short) = (0, 0);
    for limit in [None, Some(1_000_000)]
        .into_iter()
        .chain((0..60).map(|k| Some(1 + k * 200)))
    {
        pool.set_limit(limit);
        fresh(&mut s);
        match super::super::batch::by_plan(|| evaluate(&mut s, q, true)).0 {
            Err(e) if limit.is_some() && e.contains("memory") => short += 1,
            a => {
                // (the sales of the category that the role hides are 3)
                assert_eq!(
                    rows_of(&a.unwrap())[0]["[n]"].as_f64(),
                    Some(14.0),
                    "under {limit:?}"
                );
                right += 1;
            }
        }
    }
    assert!(right > 1 && short > 0, "{right} right, {short} without memory");
}

/// For whoever looks for a fault of the visuals with little memory: the questions of `BICRAFT_MICRO_QUERY`, one a line, over the model
/// of the seed `BICRAFT_FUZZ_SEED` that a failure says, under its roles (`BICRAFT_MICRO_OPEN=1`: without; `BICRAFT_MICRO_DRAWN=1`: the model of the
/// questions), by the evaluator and by the
/// plan, without a limit and under `BICRAFT_MICRO_LIMIT` bytes.
#[test]
#[ignore = "a tool: asks what its variables say"]
fn asked_with_little_memory() {
    let mut r = Rng(var("BICRAFT_FUZZ_SEED", 0));
    let d = match var("BICRAFT_MICRO_DRAWN", 0) {
        // (that of the questions, not of the visuals)
        1 => data(&mut r, false),
        _ => {
            let rows_held = 600 + r.below(3_000);
            data_of(&mut r, true, rows_held)
        }
    };
    let mut s = session(&d);
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    s.preview.lock().memory.pool = Some(pool);
    view(&mut s, &d, var("BICRAFT_MICRO_OPEN", 0) == 0);
    for q in std::env::var("BICRAFT_MICRO_QUERY").unwrap_or_default().lines() {
        println!("{q}\n  evaluator {}", shown(&reference(&mut s, q)));
        for limit in [None, Some(var("BICRAFT_MICRO_LIMIT", 8_000) as usize)] {
            pool.set_limit(limit);
            fresh(&mut s);
            let a = super::super::batch::by_plan(|| evaluate(&mut s, q, true)).0;
            println!("  {limit:?} {}", shown(&a));
            pool.set_limit(None);
        }
    }
}
