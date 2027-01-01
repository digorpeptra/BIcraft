//! Exports of random visuals over random models, by the first rows alone (`preview_eval_chosen.rs`, the rows led by the
//! days a measure shifts to, `preview_eval_first.rs`) and with every row made first, as before G1114: the same file, to
//! the byte. And over tables in DirectQuery, whose source is asked no more when they have more rows.
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use super::super::batch::by_plan;
use super::super::chosen::set_every_row;
use super::super::set_candidates_cap;
use super::*;
use crate::direct_query::agg_tests::fold_tests::postgres::Source;

/// Measures added to those of the drawn model: that always have a value, that read the days of other cells, that take
/// away filters.
const BESIDE: &[(&str, &str)] = &[
    ("Q", "SUM(Sales[Qty])"),
    ("Goal", "100"),
    (
        "Names",
        "CONCATENATEX(ALL(Prod[Name]), Prod[Name], \", \", Prod[Name])",
    ),
    ("Everything", "CALCULATE([Q], ALL(Sales))"),
    ("Month Before", "CALCULATE([Q], DATEADD(Cal[Date], -1, MONTH))"),
    ("Year Before", "CALCULATE([Q], SAMEPERIODLASTYEAR(Cal[Date]))"),
    ("Tagged", "CALCULATE([Q], Sales[Tag] = \"a\")"),
    ("Any Tag", "CALCULATE([Q], ALL(Sales[Tag]), Sales[Qty] > 1)"),
    ("Cheap", "CALCULATE([Q], Prod[Price] <= 2)"),
    // (the condition further in takes the place of the other)
    (
        "Dear Before",
        "CALCULATE([Cheap], Prod[Price] > 2, DATEADD(Cal[Date], -1, YEAR))",
    ),
    ("To Date", "TOTALYTD([Q], Cal[Date])"),
    ("Of Products", "CALCULATE([Q], REMOVEFILTERS(Prod))"),
    ("Best Product", "MAXX(VALUES(Prod[Name]), [Q])"),
    ("Best Of All", "MAXX(ALL(Prod[Name]), [Q])"),
    ("Growth", "DIVIDE([Q] - [Month Before], [Month Before])"),
    ("Size", "IF([Q] > 3, \"many\", \"few\")"),
    ("Text Date", "IF([Q] > 3, \"2024-01-31\", [Q])"),
];

/// A measure that some rows have an error for.
const FAILS: (&str, &str) = ("Fails", "IF([Q] > 90, ERROR(\"too many\"), [Q])");

/// A table or a line of the days or other columns by some of [`BESIDE`].
fn beside(r: &mut Draw) -> Shown {
    const BY: &[&str] = &[
        "Cal[Date]",
        "Cal[Year]",
        "Prod[Name]",
        "Cat[Name]",
        "Sales[Tag]",
        "Sales[Qty]",
    ];
    let mut fields: Vec<String> = Vec::new();
    for _ in 0..1 + r.below(3) {
        let f = (*r.pick::<&str>(BY)).to_string();
        if !fields.contains(&f) {
            fields.push(f);
        }
    }
    for _ in 0..1 + r.below(3) {
        let f = format!("[{}]", r.pick(BESIDE).0);
        if !fields.contains(&f) {
            fields.push(f);
        }
    }
    let list: Vec<Value> = fields
        .iter()
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let mut then = Vec::new();
    if r.chance(40) {
        let f = r.pick(&fields).clone();
        let way = *r.pick::<&str>(&["asc", "desc"]);
        then.push(("visual.set_sort", json!({"field": f, "direction": way})));
    }
    if r.chance(25) {
        then.push(("visual.filter", json!({"field": "Sales[Tag]", "not_in": ["a"]})));
    }
    Shown {
        what: format!("{fields:?} then {then:?}"),
        add: json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": list}),
        then,
    }
}

fn with_measures(s: &mut Session, fails: bool) {
    for (name, dax) in BESIDE.iter().chain(fails.then_some(&FAILS)) {
        run(
            s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": dax}),
        );
    }
}

fn report(s: &mut Session) {
    run(s, "report.new", json!({}));
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    run(s, "page.rename", json!({"page": page, "display_name": "Main"}));
    run(
        s,
        "report.settings",
        json!({"export_data": "AllowSummarizedAndUnderlying"}),
    );
}

fn add(s: &mut Session, shown: &Shown) -> Option<Value> {
    let v = run(s, "visual.add", shown.add.clone())["visual"].clone();
    for (id, p) in &shown.then {
        let mut p = p.clone();
        p["page"] = json!("Main");
        p["visual"] = v.clone();
        s.execute(id, &p).ok()?;
    }
    Some(v)
}

/// What `v` exports, made by [`set_every_row`] `every` or not.
fn made(s: &mut Session, v: &Value, how: (&str, &str, usize, Option<usize>), every: bool) -> Exported {
    let (kind, format, rows, cap) = how;
    fresh(s);
    set_every_row(every);
    set_candidates_cap(cap);
    crate::export_data::set_rows(Some(rows));
    let made = exported(s, v, kind, format);
    crate::export_data::set_rows(None);
    set_candidates_cap(None);
    set_every_row(false);
    made
}

/// The file an export writes, in base64, and how many rows the visual has; or its error.
type Exported = Result<(String, Option<u64>), String>;

fn exported(s: &mut Session, v: &Value, kind: &str, format: &str) -> Exported {
    let p = json!({"page": "Main", "visual": v, "kind": kind, "format": format});
    let (r, _) = by_plan(|| super::super::query::without_time_budget(|| s.execute("visual.export_data", &p)));
    let of = |e: String| e.replace(v.as_str().unwrap_or_default(), "it");
    let r = r.map_err(of)?;
    let data = r["data"].as_str().unwrap_or_default().to_string();
    Ok((data, r["total_rows"].as_u64()))
}

#[test]
fn an_export_writes_the_file_that_every_row_made_first_gives() {
    let cases = var("BICRAFT_FUZZ_CASES", 96);
    let start = var("BICRAFT_FUZZ_SEED", 0xE8_1114);
    let mut failures: Vec<String> = Vec::new();
    let (mut same, mut refused, mut hidden, mut uncounted) = (0, 0, 0, 0);
    for m in 0..cases.div_ceil(8) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let d = data(&mut r, true);
        let mut s = Session::new();
        for (id, p) in steps(&d, false) {
            run(&mut s, id, p);
        }
        report(&mut s);
        with_measures(&mut s, m % 8 == 7);
        inject(&s, &d);
        let mut r = Draw::of(r, &d);
        for k in 0..8 {
            let shown = if k % 2 == 0 {
                beside(&mut r)
            } else {
                visual(&mut r)
            };
            let Some(v) = add(&mut s, &shown) else { continue };
            view(&mut s, &d, r.chance(50));
            let kind = *r.pick::<&str>(&["summarized", "underlying"]);
            let (rows, format) = (1 + r.below(40) as usize, *r.pick::<&str>(&["csv", "csv", "xlsx"]));
            let cap = r.chance(50).then(|| 1 + r.below(200) as usize);
            let how = (kind, format, rows, cap);
            let (want, got) = (made(&mut s, &v, how, true), made(&mut s, &v, how, false));
            let what = || {
                format!(
                    "seed {seed} {kind} {format} {rows} rows, cap {cap:?}: {}",
                    shown.what
                )
            };
            match (want, got) {
                (Ok((a, n)), Ok((b, k))) => {
                    same += 1;
                    uncounted += usize::from(n.is_some() && k.is_none());
                    if a != b || n.is_some() && k.is_some() && n != k {
                        let short = |t: &str| t.chars().take(300).collect::<String>();
                        failures.push(format!(
                            "{}\n  {n:?} {}\n  {k:?} {}",
                            what(),
                            short(&a),
                            short(&b)
                        ));
                    }
                }
                (Err(a), Err(b)) => {
                    refused += 1;
                    // (past a limit, either may say so in its own words)
                    let limit = |t: &str| gave_up(&Err(t.to_string())) || t.contains("more than");
                    // (nor is the first of two errors met the same)
                    let error = |t: &str| t.contains(" fails: ");
                    if a != b && !limit(&a) && !limit(&b) && !(error(&a) && error(&b)) {
                        failures.push(format!("{}\n  {a}\n  {b}", what()));
                    }
                }
                // (the error of a row that is not written, or a limit)
                (Err(_), Ok(_)) => hidden += 1,
                (Ok(_), Err(e)) => failures.push(format!("{}\n  refused now: {e}", what())),
            }
        }
    }
    println!("{same} the same file, {refused} refused, {hidden} refused before, {uncounted} not counted");
    assert!(
        failures.is_empty(),
        "{} differ\n{}",
        failures.len(),
        failures[..failures.len().min(5)].join("\n")
    );
    assert!(same as u64 * 2 > cases, "{same} of {cases}");
    assert!(uncounted * 10 <= same, "{uncounted} of {same}");
}

/// The tables of `d` held by a fake source, in DirectQuery.
fn over(source: &Source, d: &Data) -> Session {
    let tables: Vec<_> = d
        .tables
        .iter()
        .map(|t| {
            let columns = t.columns.iter().map(|c| (c.name, c.ty, c.values.as_slice()));
            (t.name, columns.collect())
        })
        .collect();
    source.hold(&tables, false);
    let mut s = Session::new();
    source.allow(&mut s);
    for (id, mut p) in steps(d, false) {
        let mut name = None;
        if id == "table.add" {
            let table = p["name"].as_str().unwrap().to_string();
            p["partition"]["expression"] = json!(format!(
                "let\n    Source = PostgreSQL.Database(\"{}\", \"shop\"),\n    T = Source{{[Schema=\"public\", Item=\"{table}\"]}}[Data]\nin\n    T",
                source.server()
            ));
            name = Some(table);
        }
        run(&mut s, id, p);
        if let Some(name) = name {
            run(
                &mut s,
                "table.set_storage_mode",
                json!({"table": name, "mode": "directQuery"}),
            );
        }
    }
    report(&mut s);
    with_measures(&mut s, false);
    run(
        &mut s,
        "view.set_direct_query",
        json!({"allow_connectors": ["postgresql"]}),
    );
    s
}

#[test]
fn an_export_of_a_source_is_the_same_file_and_asks_no_more_for_more_rows() {
    let start = var("BICRAFT_FUZZ_SEED", 0xD0_1114);
    let source = Source::start();
    let (mut same, mut asked) = (0, Vec::new());
    for m in 0..var("BICRAFT_FUZZ_CASES", 24).div_ceil(4) {
        let seed = start.wrapping_add(m);
        let mut most = Vec::new();
        for rows in [20, 200] {
            let mut r = Rng(seed);
            let d = data_of(&mut r, true, rows);
            let mut s = over(&source, &d);
            let mut r = Draw::of(Rng(seed), &d);
            let mut sent = Vec::new();
            for _ in 0..4 {
                let shown = beside(&mut r);
                let Some(v) = add(&mut s, &shown) else { continue };
                let how = (
                    *r.pick::<&str>(&["summarized", "underlying"]),
                    "csv",
                    1 + r.below(30) as usize,
                    None,
                );
                let mut each = |every: bool| {
                    // (what the source sent is forgotten)
                    run(
                        &mut s,
                        "view.set_direct_query",
                        json!({"allow_connectors": ["postgresql"]}),
                    );
                    source.asked();
                    let file = made(&mut s, &v, how, every);
                    let mut statements = source.asked();
                    // (a statement is described, then run)
                    statements.dedup();
                    (file, statements.len())
                };
                let ((want, before), (got, now)) = (each(true), each(false));
                assert!(
                    now <= before,
                    "seed {seed} {how:?} {}: {now} statements, {before} before",
                    shown.what
                );
                sent.push(now);
                assert_eq!(
                    want.is_ok(),
                    got.is_ok(),
                    "seed {seed} {how:?} {}: {want:?} {got:?}",
                    shown.what
                );
                if let (Ok((a, _)), Ok((b, _))) = (want, got) {
                    assert_eq!(a, b, "seed {seed}, {rows} rows, {how:?}: {}", shown.what);
                    same += 1;
                }
            }
            most.push(sent);
        }
        asked.push((seed, most));
    }
    assert!(same >= 12, "{same} files");
    // (which way a visual is answered follows its data: the most of any is compared)
    let most = |k: usize| asked.iter().filter_map(|(_, sent)| sent[k].iter().max()).max();
    assert!(
        most(1) <= most(0),
        "the statements sent for 200 rows and for 20: {asked:?}"
    );
}
