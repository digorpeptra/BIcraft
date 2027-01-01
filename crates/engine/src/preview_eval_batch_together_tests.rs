//! What several lots changed, asked at once (G1108): models of many calculation groups whose items go back to the
//! selection, columns computed in the session that read the clock, a role that hides keys and columns, little memory, and
//! lists with a number that is none, drawn from a seed. A session that answers one after the other under a role and at
//! several times is told what a session just opened without the role says, by the general evaluator and by the plan.
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use serde_json::{Value, json};

use super::super::same_tests::{Answer, EXACT, agree, apart, gave_up, reference, run, var};
use super::super::storage_fuzz::Rng;
use super::tests::by_blocks;
use crate::Session;
use crate::call_scope::{ServedRoles, served_roles};

type Step = (&'static str, Value);

/// How the session asked again and again is held to its role.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Held {
    ViewAs,
    Served,
}

const DAYS: &[&str] = &["2026-06-05", "2026-06-12", "2026-06-20T23:30:00"];

/// Items by which each measure is changed: those that go back to the selection first.
const ITEMS: &[&str] = &[
    "DIVIDE(SELECTEDMEASURE(), CALCULATE(SELECTEDMEASURE(), ALLSELECTED()))",
    "DIVIDE(SELECTEDMEASURE(), CALCULATE(SELECTEDMEASURE(), ALLSELECTED(Product)))",
    "DIVIDE(SELECTEDMEASURE(), CALCULATE(SELECTEDMEASURE(), ALLSELECTED(Product[Kind])))",
    "CALCULATE(SELECTEDMEASURE(), ALLSELECTED(), ALLCROSSFILTERED(Sales))",
    "CALCULATE(SELECTEDMEASURE(), ALLSELECTED(Product), CROSSFILTER(Sales[Product], Product[Key], BOTH))",
    "SELECTEDMEASURE() - CALCULATE(SELECTEDMEASURE(), ALLCROSSFILTERED(Product), CROSSFILTER(Sales[Product], Product[Key], BOTH))",
    "CALCULATE(SELECTEDMEASURE(), Sales[Past] = TRUE())",
    "SELECTEDMEASURE() * 2",
    "SUMX(VALUES(Product[Kind]), DIVIDE(SELECTEDMEASURE(), CALCULATE(SELECTEDMEASURE(), ALLSELECTED())))",
    "TOTALYTD(SELECTEDMEASURE(), Cal[Day])",
];

const MEASURES: &[(&str, &str)] = &[
    ("Units", "SUM(Sales[Qty])"),
    ("Lines", "COUNTROWS(Sales)"),
    ("Kinds", "COUNTROWS(Product)"),
    ("Sold before", "CALCULATE([Units], Sales[Past] = TRUE()) + 0"),
    ("Aged", "SUMX(Sales, Sales[Qty] * Sales[Ago])"),
    ("Part", "DIVIDE([Units], CALCULATE([Units], ALLSELECTED()))"),
    (
        "Part kind",
        "DIVIDE([Units], CALCULATE([Units], ALLSELECTED(Product[Kind])))",
    ),
    (
        "Found",
        "CALCULATE(COUNTROWS(FILTER(VALUES(Product[Name]), NOT ISBLANK(LOOKUPVALUE(Product[Kind], Product[Name], Product[Name])))), \
         CROSSFILTER(Sales[Product], Product[Key], BOTH))",
    ),
    (
        "Reached",
        "CALCULATE([Units], ALLCROSSFILTERED(Sales), ALLSELECTED(Product[Name]))",
    ),
    (
        "Listed",
        "COUNTROWS(FILTER(VALUES(Sales[Qty]), Sales[Qty] IN {1, 3, 0 / 0}))",
    ),
    (
        "Bought",
        "CALCULATE([Units], FILTER(ALL(Product), Product[Kind] = \"a\"))",
    ),
    (
        "New ones",
        "CALCULATE(COUNTROWS(Product), Product[Fresh] = \"new\") + 0",
    ),
    ("Rank", "RANKX(ALLSELECTED(Product[Name]), [Units])"),
    (
        "Best",
        "CONCATENATEX(TOPN(2, VALUES(Product[Name]), [Units], DESC, Product[Name], ASC), Product[Name], \",\", Product[Name])",
    ),
    ("Mean age", "AVERAGEX(FILTER(Sales, Sales[Past]), Sales[Ago] / 3)"),
    ("Month before", "CALCULATE([Units], DATEADD(Cal[Day], -1, MONTH))"),
    (
        "Shipped",
        "CALCULATE([Units], USERELATIONSHIP(Sales[Ship], Cal[Day]))",
    ),
    (
        "Pairs",
        "COUNTROWS(FILTER(SUMMARIZE(Sales, Sales[Qty], Sales[Shop]), (Sales[Qty], Sales[Shop]) IN {(1, \"s0\"), (0 / 0, \"s1\")}))",
    ),
    (
        "Large ones",
        "COUNTROWS(FILTER(Sales, (Sales[Large], Sales[Qty]) IN SELECTCOLUMNS(ALL(Sales), \"r\", Sales[Real], \"q\", Sales[Qty])))",
    ),
    (
        "Days sold",
        "COUNTROWS(FILTER(VALUES(Cal[Day]), Cal[Day] < TODAY() && [Units] > 0))",
    ),
    (
        "Beyond",
        "VAR a = [Units] VAR b = CALCULATE([Units], ALLSELECTED(Sales)) RETURN IF(a > b / 4, a - b)",
    ),
    (
        "So far",
        "CALCULATE([Units], FILTER(ALL(Cal), Cal[Day] <= MAX(Cal[Day])))",
    ),
    (
        "Beside before",
        "[Units] - CALCULATE([Units], DATEADD(Cal[Day], -7, DAY)) + CALCULATE([Units], DATESMTD(Cal[Day]))",
    ),
    (
        "First shop",
        "DIVIDE(CALCULATE(SUM(Sales[Qty]), Sales[Shop] = \"s0\"), CALCULATE(SUM(Sales[Qty]), Sales[Shop] = \"s1\") + SUM(Sales[Qty]))",
    ),
    (
        "Before today",
        "CALCULATE(SUM(Sales[Qty]) / COUNTROWS(Sales), FILTER(ALL(Cal), Cal[Rel] = \"before\"))",
    ),
];

struct Drawn {
    steps: Vec<Step>,
    /// The groups whose items change something, and the measures.
    groups: Vec<String>,
    measures: Vec<&'static str>,
}

/// The steps that make the model: the same for every session of the case.
fn drawn(r: &mut Rng) -> Drawn {
    let names = ["ant", "bee", "cat", "dog", "eel", "fox"];
    let products: Vec<String> = (0..names.len())
        .map(|i| {
            let kind = match r.below(5) {
                0 => "null".to_string(),
                k => format!("\"{}\"", ["a", "b", "c", "a"][k as usize - 1]),
            };
            format!(
                "{{{i}, \"{}\", {kind}, {}, #date(2026, 6, {})}}",
                names[i],
                r.below(50),
                1 + r.below(28)
            )
        })
        .collect();
    // (some models with rows enough for the periods of a number to be read in one scan)
    let rows = *r.pick(&[30, 60, 900]) + r.below(60);
    let sales: Vec<String> = (0..rows)
        .map(|_| {
            // (some of a product that is not there)
            let of = r.below(7);
            let (day, q, shop) = (1 + r.below(28), 1 + r.below(9), r.below(3));
            format!(
                "{{{of}, #date(2026, {}, {day}), {q}, \"s{shop}\", {}, #date(2026, 6, {}), {}, {}}}",
                5 + r.below(2),
                r.below(90),
                1 + r.below(28),
                *r.pick(&[
                    5,
                    9_007_199_254_740_992_i64,
                    9_007_199_254_740_993,
                    9_007_199_254_740_995
                ]),
                *r.pick::<&str>(&["5", "7.5", "9007199254740992", "9007199254740996"]),
            )
        })
        .collect();
    let days: Vec<String> = (0..61)
        .map(|d| {
            let (m, d) = if d < 31 { (5, d + 1) } else { (6, d - 30) };
            format!("{{#date(2026, {m}, {d}), {m}}}")
        })
        .chain((1..=1).map(|_| "{#date(2026, 7, 1), 7}".to_string()))
        .collect();
    let mut steps: Vec<Step> = vec![("model.new", json!({"name": "Together"}))];
    for (name, of, rows) in [
        (
            "Product",
            "Key = Int64.Type, Name = text, Kind = text, Cost = Int64.Type, Since = date",
            &products,
        ),
        (
            "Sales",
            "Product = Int64.Type, Day = date, Qty = Int64.Type, Shop = text, Margin = Int64.Type, Ship = date, \
             Large = Int64.Type, Real = number",
            &sales,
        ),
        ("Cal", "Day = date, Month = Int64.Type", &days),
    ] {
        let m = format!("#table(type table [{of}], {{{}}})", rows.join(", "));
        steps.push(("table.import", json!({"name": name, "m": m})));
    }
    let ways = *r.pick::<&str>(&["single", "single", "both"]);
    for p in [
        json!({"from": "Sales[Product]", "to": "Product[Key]", "cross_filter": ways}),
        json!({"from": "Sales[Day]", "to": "Cal[Day]"}),
        json!({"from": "Sales[Ship]", "to": "Cal[Day]", "active": false}),
    ] {
        steps.push(("relationship.add", p));
    }
    for (table, name, e) in [
        ("Sales", "Past", "Sales[Day] < TODAY()"),
        (
            "Sales",
            "Ago",
            "INT(TODAY()) - INT(Sales[Day]) + 0 * COUNTROWS(Sales)",
        ),
        (
            "Product",
            "Fresh",
            "IF(Product[Since] > TODAY() - 7, \"new\", \"old\")",
        ),
        ("Cal", "Rel", "IF(Cal[Day] < TODAY(), \"before\", \"after\")"),
    ] {
        steps.push((
            "column.add",
            json!({"table": table, "name": name, "expression": e}),
        ));
    }
    // (what names a hidden key is an error, and no more)
    let keys = r.below(5) < 3;
    let named = |e: &str| keys && e.contains("CROSSFILTER(");
    let mut measures = Vec::new();
    for (name, e) in MEASURES.iter().filter(|m| !named(m.1)) {
        measures.push(*name);
        steps.push((
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": e}),
        ));
    }
    // two groups that answer, among many that apply nothing
    let all = if r.below(2) == 0 { 2 } else { 66 + r.below(4) };
    let at = [r.below(all), r.below(all)];
    let items: Vec<&str> = ITEMS.iter().copied().filter(|e| !named(e)).collect();
    let mut left: Vec<u64> = (0..all).collect();
    let mut groups = Vec::new();
    for g in 0..all {
        let name = format!("G{g:02}");
        let answers = at.contains(&g);
        let precedence = left.swap_remove(r.below(left.len() as u64) as usize);
        steps.push((
            "calculation_group.add",
            json!({"name": name, "precedence": precedence}),
        ));
        for i in 0..if answers { 3 } else { 1 } {
            let e = if answers {
                *r.pick(&items)
            } else {
                "SELECTEDMEASURE()"
            };
            let p = json!({"group": name, "name": format!("i{i}"), "expression": e, "force": true});
            steps.push(("calculation_item.add", p));
        }
        if answers && !groups.contains(&name) {
            groups.push(name);
        }
    }
    // one role hides what no question reads, but the relationships; the other keeps rows beside, some by the clock
    for role in ["Less", "Rows"] {
        steps.push(("role.add", json!({"name": role})));
        for (table, column, key) in [
            ("Product", "Key", true),
            ("Sales", "Product", true),
            ("Product", "Cost", false),
            ("Sales", "Margin", false),
        ] {
            if keys || !key {
                let p =
                    json!({"role": role, "table": table, "column": column, "metadata_permission": "none"});
                steps.push(("role.set_permission", p));
            }
        }
    }
    let kept = *r.pick(&[
        "Product[Kind] <> \"b\"",
        "Product[Fresh] = \"new\"",
        "Product[Cost] < 30",
    ]);
    let p = json!({"role": "Rows", "table": "Product", "filter_expression": kept});
    steps.push(("role.set_filter", p));
    Drawn {
        steps,
        groups,
        measures,
    }
}

fn open(d: &Drawn) -> Session {
    let mut s = Session::new();
    for (id, p) in &d.steps {
        let mut p = p.clone();
        // (a visual is named when it is added: a filter tells it by its kind)
        if let Some(of) = p["of"].as_str() {
            let page = &s.report.as_ref().unwrap().pages[0];
            let of = page.visuals.iter().find(|v| v.visual_type.as_deref() == Some(of));
            let (page, visual) = (page.name.clone(), of.unwrap().name.clone());
            p = p["filter"].clone();
            p["page"] = json!(page);
            p["visual"] = json!(visual);
        }
        run(&mut s, id, p);
    }
    s
}

fn question(r: &mut Rng, d: &Drawn) -> String {
    let groups = &d.groups;
    const BY: &[&str] = &[
        "Product[Kind]",
        "Product[Name]",
        "Sales[Shop]",
        "Cal[Month]",
        "Cal[Rel]",
        "Sales[Past]",
        "Product[Fresh]",
    ];
    let mut by: Vec<String> = Vec::new();
    for _ in 0..r.below(3) {
        let c = (*r.pick(BY)).to_string();
        if !by.contains(&c) {
            by.push(c);
        }
    }
    let mut parts: Vec<String> = by.clone();
    for g in groups {
        match r.below(6) {
            0 => {
                by.push(format!("{g}[Name]"));
                parts.push(format!("{g}[Name]"));
            }
            1 | 2 => parts.push(format!("TREATAS({{\"i{}\"}}, {g}[Name])", r.below(3))),
            _ => {}
        }
    }
    parts.sort_by_key(|p| p.contains('('));
    for f in [
        "TREATAS({\"a\", \"b\"}, Product[Kind])",
        "FILTER(ALL(Sales[Shop]), Sales[Shop] IN {\"s0\", \"s2\"})",
        "TREATAS({\"before\"}, Cal[Rel])",
        "FILTER(ALL(Sales[Qty]), Sales[Qty] > 2)",
    ] {
        if r.below(4) == 0 {
            parts.push(f.to_string());
        }
    }
    for i in 0..1 + r.below(3) {
        parts.push(format!("\"v{i}\", [{}]", r.pick(&d.measures)));
    }
    if by.is_empty() || r.below(3) > 0 {
        return format!("EVALUATE SUMMARIZECOLUMNS({})", parts.join(", "));
    }
    let m = r.pick(&d.measures);
    let item = match groups.first() {
        Some(g) if r.below(2) == 0 => format!(", {g}[Name] = \"i{}\"", r.below(3)),
        _ => String::new(),
    };
    match r.below(3) {
        0 => format!(
            "EVALUATE CALCULATETABLE(ADDCOLUMNS(VALUES({}), \"x\", CALCULATE([{m}]{item})), Product[Kind] <> \"b\")",
            by[0]
        ),
        1 => format!(
            "EVALUATE CALCULATETABLE(TOPN(3, VALUES({0}), CALCULATE([{m}]{item}), DESC, {0}, ASC))",
            by[0]
        ),
        _ => format!(
            "EVALUATE ROW(\"t\", CALCULATE([{m}]{item}), \"n\", COUNTROWS(VALUES({})))",
            by[0]
        ),
    }
}

/// `f` in the session `s`, held to `role`.
fn held<R>(s: &mut Session, role: &str, how: Held, f: impl FnOnce(&mut Session) -> R) -> R {
    match how {
        Held::ViewAs => {
            run(s, "view.interact", json!({"action": "view_as", "roles": [role]}));
            let made = f(s);
            run(s, "view.interact", json!({"action": "view_as", "roles": null}));
            made
        }
        Held::Served => {
            let _scope = served_roles(Some(ServedRoles {
                roles: vec![role.into()],
                user: "a@test".into(),
                custom_data: None,
            }));
            f(s)
        }
    }
}

#[test]
fn what_several_lots_changed_answers_together() {
    let (cases, start) = (var("BICRAFT_FUZZ_CASES", 8), var("BICRAFT_FUZZ_SEED", 1_108_000));
    let (mut asked, mut answered, mut small) = (0, 0, 0);
    let mut wrong: Vec<String> = Vec::new();
    for case in start..start + cases {
        let mut r = Rng(case);
        let d = drawn(&mut r);
        let mut long = open(&d);
        let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
        long.preview.lock().memory.pool = Some(pool);
        for _ in 0..14 {
            let (day, q) = (*r.pick(DAYS), question(&mut r, &d));
            let (how, role) = (
                *r.pick(&[Held::ViewAs, Held::Served]),
                *r.pick::<&str>(&["Less", "Less", "Rows"]),
            );
            // (the clock moves with the session, as when it is left open)
            run(&mut long, "view.set_as_of", json!({"as_of": day}));
            pool.set_limit(*r.pick(&[None, None, Some(40_000), Some(400_000)]));
            let (got, left) = held(&mut long, role, how, |s| by_blocks(s, &q));
            // (too little for it is said, and nothing else is)
            if pool.stats().limit.is_some() && matches!(&got, Err(e) if e.contains("memory")) {
                small += 1;
                continue;
            }
            // (a role that hides only what is not asked changes nothing)
            let mut fresh = open(&d);
            run(&mut fresh, "view.set_as_of", json!({"as_of": day}));
            let alone: Answer = match role {
                "Less" => reference(&mut fresh, &q),
                _ => held(&mut fresh, role, how, |s| reference(s, &q)),
            };
            asked += 1;
            answered += usize::from(got.is_ok() && left.is_none());
            if !gave_up(&alone) && !agree(&alone, &got, false, EXACT) {
                let (a, b) = apart(&alone, &got, EXACT);
                wrong.push(format!("seed {case}, {day}, {how:?}, {role}\n{q}\n  {a}\n  {b}"));
            }
        }
        // (what was computed for another day gave back its room)
        assert_eq!(pool.stats().class(bicraft_mem::Class::Query), 0, "seed {case}");
        drop(long);
        assert_eq!(pool.stats().used, 0, "seed {case}");
    }
    println!("{answered} answered of {asked}, {small} more without the memory for it");
    assert!(wrong.is_empty(), "{} wrong\n{}", wrong.len(), wrong.join("\n\n"));
    assert!(answered * 10 > asked * 8, "{answered} answered of {asked}");
}

/// Several readers of one session at once, each with a role or none, short of memory at times: whoever is answered is told what a
/// session just opened says by the general evaluator, and nothing of the memory stays taken (G1154).
#[test]
fn several_readers_at_once_are_told_what_each_is_alone() {
    let (cases, start) = (var("BICRAFT_FUZZ_CASES", 5), var("BICRAFT_FUZZ_SEED", 1_154_000));
    let (mut asked, mut small) = (0, 0);
    let mut wrong: Vec<String> = Vec::new();
    for case in start..start + cases {
        let mut r = Rng(case);
        let d = drawn(&mut r);
        let mut long = open(&d);
        let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
        long.preview.lock().memory.pool = Some(pool);
        for _ in 0..4 {
            let day = *r.pick(DAYS);
            run(&mut long, "view.set_as_of", json!({"as_of": day}));
            // (read whole before some of the rounds, new to all in the others)
            if r.below(2) == 0 {
                run(&mut long, "dax.clear_cache", json!({}));
            }
            long.preview.never_wait();
            pool.set_limit(*r.pick(&[None, Some(30_000), Some(80_000), Some(200_000)]));
            let role = [None, Some("Rows"), Some("Less")];
            let same = *r.pick(&role);
            let some = [question(&mut r, &d), question(&mut r, &d)];
            // (four readers, most of one role, who ask some of the same)
            let readers: Vec<(Option<&'static str>, Vec<String>)> = (0..4)
                .map(|i| {
                    let role = if i < 3 { same } else { *r.pick(&role) };
                    let own = question(&mut r, &d);
                    let mut all = vec![some[0].clone(), some[1].clone(), own];
                    all.rotate_left(r.below(3) as usize);
                    (role, all)
                })
                .collect();
            let s = &long;
            let got: Vec<Vec<Answer>> = std::thread::scope(|sc| {
                let reader = |(role, all): &(Option<&'static str>, Vec<String>)| {
                    let _scope = role.map(|role| {
                        served_roles(Some(ServedRoles {
                            roles: vec![role.into()],
                            user: "a@test".into(),
                            custom_data: None,
                        }))
                    });
                    let ask = |q: &String| {
                        let p = json!({"query": q, "max_rows": 1_000_000, "timeout_ms": 600_000});
                        super::by_plan(|| s.execute_shared("dax.evaluate", &p, None)).0
                    };
                    all.iter().map(ask).collect()
                };
                let all: Vec<_> = readers.iter().map(|x| sc.spawn(move || reader(x))).collect();
                all.into_iter().map(|x| x.join().unwrap()).collect()
            });
            let limit = pool.stats().limit;
            for ((role, all), got) in readers.iter().zip(&got) {
                for (q, got) in all.iter().zip(got) {
                    if limit.is_some() && matches!(got, Err(e) if e.contains("memory")) {
                        small += 1;
                        continue;
                    }
                    let mut fresh = open(&d);
                    run(&mut fresh, "view.set_as_of", json!({"as_of": day}));
                    let alone: Answer = match role {
                        Some(role) => held(&mut fresh, role, Held::Served, |s| reference(s, q)),
                        None => reference(&mut fresh, q),
                    };
                    asked += 1;
                    if !gave_up(&alone) && !agree(&alone, got, false, EXACT) {
                        let (a, b) = apart(&alone, got, EXACT);
                        wrong.push(format!(
                            "seed {case}, {day}, {role:?}, {limit:?}\n{q}\n  {a}\n  {b}"
                        ));
                    }
                }
            }
            assert_eq!(pool.stats().class(bicraft_mem::Class::Query), 0, "seed {case}");
            assert_eq!(pool.stats().active_queries, 0, "seed {case}");
        }
        drop(long);
        assert_eq!(pool.stats().used, 0, "seed {case}");
    }
    println!("{asked} asked, {small} more without the memory for it");
    assert!(wrong.is_empty(), "{} wrong\n{}", wrong.len(), wrong.join("\n\n"));
    assert!(asked > small, "{asked} asked, {small} without memory");
}

/// The visuals of the first page once each is read: a snapshot takes no longer than its time, whatever is left.
fn read_whole(s: &Session) -> Vec<Value> {
    for _ in 0..500 {
        let snap = s.snapshot();
        let visuals = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
        if visuals.iter().all(|v| !v["data"].is_null()) {
            return visuals.clone();
        }
    }
    panic!("a visual is never read");
}

/// The visuals of a page, under a role and at a day after others, show what a session just opened shows of them: their rows, or
/// why there are none.
#[test]
fn visuals_of_a_session_left_open_are_those_of_one_just_opened() {
    let (cases, start) = (var("BICRAFT_FUZZ_CASES", 5), var("BICRAFT_FUZZ_SEED", 1_108_500));
    let (mut shown, mut without) = (0, 0);
    for case in start..start + cases {
        let mut r = Rng(case);
        let mut d = drawn(&mut r);
        d.steps.push(("report.new", json!({})));
        let by = [
            "Product[Kind]",
            "Product[Fresh]",
            "Sales[Past]",
            "Cal[Rel]",
            "Product[Name]",
        ];
        for (i, kind) in ["card", "tableEx", "pivotTable", "columnChart", "slicer", "card"]
            .iter()
            .enumerate()
        {
            let measure = format!("[{}]", r.pick(&d.measures));
            let (one, other) = (*r.pick::<&str>(&by), *r.pick::<&str>(&by[..4]));
            let fields = match *kind {
                "card" => json!([{"role": "Values", "field": measure}]),
                "tableEx" => json!([{"role": "Values", "field": one}, {"role": "Values", "field": measure}]),
                "pivotTable" => {
                    json!([{"role": "Rows", "field": "Product[Name]"}, {"role": "Columns", "field": other},
                                       {"role": "Values", "field": measure}])
                }
                "columnChart" => json!([{"role": "Category", "field": one}, {"role": "Y", "field": measure}]),
                _ => json!([{"role": "Values", "field": one}]),
            };
            let p = json!({"page": "Page 1", "visual_type": kind, "x": i * 200, "y": 0, "width": 190, "height": 300,
                           "fields": fields});
            d.steps.push(("visual.add", p));
        }
        // (a table and a matrix whose groups a measure filters: their totals are of the groups that stay)
        let kept =
            json!({"field": "[Units]", "op": *r.pick::<&str>(&[">", "<"]), "value": *r.pick(&[3, 20, 60])});
        for of in ["tableEx", "pivotTable"] {
            if r.below(3) > 0 {
                d.steps.push(("visual.filter", json!({"of": of, "filter": kept})));
            }
        }
        let mut long = open(&d);
        let mut last: Vec<Step> = Vec::new();
        for _ in 0..8 {
            let group = r.pick(&d.groups).clone();
            let filter = json!({"field": format!("{group}[Name]"), "in": [format!("i{}", r.below(3))]});
            last = match r.below(3) {
                0 => last,
                _ => vec![("report.filter", filter)],
            };
            last.push(("view.set_as_of", json!({"as_of": r.pick(DAYS)})));
            let how = *r.pick(&[Held::ViewAs, Held::Served]);
            let role = *r.pick::<&str>(&["Less", "Rows"]);
            let ask = |s: &mut Session| {
                for (id, p) in &last {
                    run(s, id, p.clone());
                }
                let visuals = held(s, role, how, |s| read_whole(s));
                let of = |v: &Value| {
                    json!([
                        v["type"],
                        v["data"]["status"],
                        v["data"]["rows"],
                        v["data"]["totals"],
                        v["data"]["subtotals"],
                        v["data"]["cut_short"],
                        v["data"]["filters_ignored"],
                        v["data"]["reason"],
                        v["data"]["error"]
                    ])
                };
                visuals.iter().map(of).collect::<Vec<Value>>()
            };
            let got = ask(&mut long);
            let mut fresh = open(&d);
            // (what was chosen in the other groups before stays)
            let kept = long.report.as_ref().and_then(|r| r.filter_config.clone());
            fresh.report.as_mut().unwrap().filter_config = kept;
            let right = ask(&mut fresh);
            assert_eq!(got, right, "seed {case}, {role}, {how:?}, {last:?}");
            shown += right.iter().filter(|v| v[1] == "ok").count();
            without += right.iter().filter(|v| v[1] != "ok").count();
        }
    }
    println!("{shown} visuals shown, {without} that say why not");
    assert!(shown > without * 4, "{shown} shown, {without} not");
}

/// A sale of each of three products, one of them not there; `Product[Key]` hidden by one role, the group `G` by another.
fn shop() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.import",
            json!({"name": "Product", "m": "#table(type table [Key = Int64.Type, Kind = text], {{1, \"a\"}, {2, \"b\"}})"}),
        ),
        (
            "table.import",
            json!({"name": "Sales", "m": "#table(type table [Product = Int64.Type, Qty = Int64.Type], {{1, 3}, {2, 4}, {9, 5}})"}),
        ),
        (
            "relationship.add",
            json!({"from": "Sales[Product]", "to": "Product[Key]"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Units", "expression": "SUM(Sales[Qty])"}),
        ),
        ("calculation_group.add", json!({"name": "G", "precedence": 1})),
        ("calculation_group.add", json!({"name": "H", "precedence": 2})),
        ("role.add", json!({"name": "NoKey"})),
        (
            "role.set_permission",
            json!({"role": "NoKey", "table": "Product", "column": "Key", "metadata_permission": "none"}),
        ),
        ("role.add", json!({"name": "NoGroup"})),
        (
            "role.set_permission",
            json!({"role": "NoGroup", "table": "G", "metadata_permission": "none"}),
        ),
    ] {
        run(&mut s, id, p);
    }
    let share = "DIVIDE(SELECTEDMEASURE(), CALCULATE(SELECTEDMEASURE(), ALLSELECTED()))";
    for (group, name, e) in [
        ("G", "share", share),
        ("G", "part", share),
        ("H", "to part", "CALCULATE(SELECTEDMEASURE(), G[Name] = \"part\")"),
    ] {
        let p = json!({"group": group, "name": name, "expression": e});
        run(&mut s, "calculation_item.add", p);
    }
    s
}

/// A calculation item that is refused is not left out of what a visual shows: its figures would be others, as if the item were
/// not chosen. (Two items that select each other: G1062, which was the refusal here, has a value since Desktop answered it.)
#[test]
fn a_visual_whose_item_is_refused_shows_no_figure_without_it() {
    let mut s = shop();
    for (group, other) in [("G", "H"), ("H", "G")] {
        let e = format!("CALCULATE(SELECTEDMEASURE(), {other}[Name] = \"round\")");
        let p = json!({"group": group, "name": "round", "expression": e});
        run(&mut s, "calculation_item.add", p);
    }
    run(&mut s, "report.new", json!({}));
    let p = json!({"page": "Page 1", "visual_type": "card", "x": 0, "y": 0, "width": 200, "height": 100,
                   "fields": [{"role": "Values", "field": "[Units]"}]});
    run(&mut s, "visual.add", p);
    let mut shown = |group: &str, item: &str| {
        run(
            &mut s,
            "report.filter",
            json!({"field": format!("{group}[Name]"), "in": [item]}),
        );
        read_whole(&s)[0]["data"].clone()
    };
    let one = shown("G", "share");
    assert_eq!(one["rows"][0][0].as_f64(), Some(1.0), "{one}");
    // (the item that the other names takes the place of the one chosen, in the total too)
    let named = shown("H", "to part");
    assert_eq!(named["rows"][0][0].as_f64(), Some(1.0), "{named}");
    let refused = shown("H", "round");
    assert_ne!(refused["status"], "ok", "{refused}");
    assert!(refused["rows"].is_null(), "{refused}");
    let why = refused["reason"].as_str().unwrap_or_default();
    assert!(why.contains("nest too deeply"), "{refused}");
}

/// What names a hidden key or a hidden calculation group fails as for any hidden object, however the roles are taken.
#[test]
fn a_hidden_key_or_group_that_is_named_is_said_to_be_hidden() {
    let mut s = shop();
    let turned = "EVALUATE ROW(\"n\", CALCULATE([Units], CROSSFILTER(Sales[Product], Product[Key], BOTH)))";
    let related = "EVALUATE ROW(\"n\", CALCULATE([Units], USERELATIONSHIP(Sales[Product], Product[Key])))";
    for (role, q) in [
        ("NoKey", turned),
        ("NoKey", related),
        (
            "NoGroup",
            "EVALUATE ROW(\"n\", CALCULATE([Units], G[Name] = \"share\"))",
        ),
        ("NoGroup", "EVALUATE VALUES(G[Name])"),
        (
            "NoGroup",
            "EVALUATE ROW(\"n\", CALCULATE([Units], H[Name] = \"to part\"))",
        ),
    ] {
        assert!(by_blocks(&mut s, q).0.is_ok(), "{q}");
        let told = held(&mut s, role, Held::ViewAs, |s| {
            [by_blocks(s, q).0, reference(s, q)]
        });
        for told in told {
            let why = told.unwrap_err();
            assert!(why.contains("(object-level security)"), "{q}: {why}");
        }
    }
    // (the relationship and the other groups are as they were)
    for role in ["NoKey", "NoGroup"] {
        let q = "EVALUATE SUMMARIZECOLUMNS(Product[Kind], \"n\", [Units])";
        let whole = by_blocks(&mut s, q).0;
        assert!(agree(
            &whole,
            &held(&mut s, role, Held::ViewAs, |s| by_blocks(s, q).0),
            false,
            EXACT
        ));
    }
}

/// The rows a role keeps that there was no memory to read are read once there is: who asks meanwhile is told that it is the
/// memory, and nobody is told so afterwards.
#[test]
fn a_role_refused_memory_is_read_once_there_is_some() {
    let mut s = shop();
    for (id, p) in [
        ("role.add", json!({"name": "Bikes"})),
        (
            "role.set_filter",
            json!({"role": "Bikes", "table": "Product", "filter_expression": "Product[Kind] = \"a\""}),
        ),
        ("report.new", json!({})),
        (
            "visual.add",
            json!({"page": "Page 1", "visual_type": "card", "x": 0, "y": 0, "width": 200, "height": 100,
                   "fields": [{"role": "Values", "field": "[Units]"}]}),
        ),
    ] {
        run(&mut s, id, p);
    }
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    s.preview.lock().memory.pool = Some(pool);
    let q = "EVALUATE ROW(\"n\", [Units])";
    let shown = |s: &mut Session| read_whole(s)[0]["data"].clone();
    for how in [Held::Served, Held::ViewAs] {
        pool.set_limit(Some(1));
        let short = held(&mut s, "Bikes", how, |s| by_blocks(s, q).0).unwrap_err();
        assert!(short.contains("memory"), "{how:?}: {short}");
        let none = held(&mut s, "Bikes", how, shown);
        assert_eq!(
            (&none["status"], &none["cause"]),
            (&json!("error"), &json!("memory")),
            "{how:?}: {none}"
        );
        pool.set_limit(None);
        let there = held(&mut s, "Bikes", how, |s| by_blocks(s, q).0).unwrap();
        assert_eq!(
            there["results"][0]["rows"][0]["[n]"].as_f64(),
            Some(3.0),
            "{how:?}"
        );
        let one = held(&mut s, "Bikes", how, shown);
        assert_eq!(one["rows"][0][0].as_f64(), Some(3.0), "{how:?}: {one}");
        run(&mut s, "dax.clear_cache", json!({}));
        s.preview.drop_secured();
    }
}

/// Rows of several columns are in a list by the comparison of `=`, whole numbers past 2^53 beside decimal ones too, as one column is.
#[test]
fn rows_with_a_large_whole_number_are_in_a_list_of_decimal_ones() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Large"}));
    let m = "#table(type table [i = Int64.Type, r = number, k = Int64.Type], {{9007199254740993, 9007199254740992, 1}, \
             {9007199254740992, 9007199254740992, 2}, {9007199254740995, 9007199254740996, 3}, {5, 5, 4}, {6, 7.5, 5}})";
    run(&mut s, "table.import", json!({"name": "L", "m": m}));
    let q = "EVALUATE FILTER(L, (L[i], L[k]) IN SELECTCOLUMNS(L, \"r\", L[r], \"k\", L[k]))";
    let one = "EVALUATE FILTER(L, L[i] = L[r])";
    let (got, why) = by_blocks(&mut s, q);
    assert_eq!(why, None);
    let equal = by_blocks(&mut s, one).0;
    assert!(agree(&equal, &got, false, EXACT), "{equal:?}\n{got:?}");
    assert_eq!(
        got.unwrap()["results"][0]["rows"].as_array().map(Vec::len),
        Some(4)
    );
    let turned = "EVALUATE FILTER(L, (L[r], L[k]) IN SELECTCOLUMNS(L, \"i\", L[i], \"k\", L[k]))";
    assert!(agree(&equal, &by_blocks(&mut s, turned).0, false, EXACT));
    // (nor does a key say that NaN is equal to a number: it is to none, Power BI Desktop 2.161.851.0, 2026-12-29)
    let none = "EVALUATE FILTER(L, (L[i], L[k]) IN {(0 / 0, 2), (5, 0 / 0), (7, 1)})";
    let got = by_blocks(&mut s, none).0;
    assert!(agree(&reference(&mut s, none), &got, false, EXACT), "{got:?}");
    assert_eq!(
        got.unwrap()["results"][0]["rows"].as_array().map(Vec::len),
        Some(0)
    );
}
