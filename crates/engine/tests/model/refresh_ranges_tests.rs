//! `model.refresh` applying incremental refresh policies: three years of refreshes of a source that
//! changes every day, compared after each with a program that only knows the public description
//! (`testsupport/policy_years.rs`): partitions, ranges, rows, and the requests the source saw.

use bicraft_engine::Session;
use serde_json::{Value, json};

use crate::policy_years::{Asked, Day, Dice, Ledger, Policy, Row, Source, a_day};
use crate::tempdir::TempDir;

const DAY: usize = 0;
const MONTH: usize = 1;
const QUARTER: usize = 2;
const YEAR: usize = 3;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn policy(store: (u32, usize), refresh: (u32, usize)) -> Policy {
    Policy {
        store,
        refresh,
        complete: false,
        detect: false,
    }
}

/// A model whose table `Sales` reads `source` between `RangeStart` and `RangeEnd`, saved as `file`.
fn build(dir: &TempDir, file: &str, source: &Source, p: &Policy) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    for (name, date) in [("RangeStart", "2027, 1, 1"), ("RangeEnd", "2027, 1, 3")] {
        run(
            &mut s,
            "expression.add",
            json!({"name": name, "expression": format!(
                "#datetime({date}, 0, 0, 0) meta [IsParameterQuery=true, Type=\"DateTime\", IsParameterQueryRequired=true]")}),
        );
    }
    run(
        &mut s,
        "table.add",
        json!({"name": "Sales", "partition": {"source_type": "m", "expression": source.query()}}),
    );
    for (name, t) in [
        ("Id", "int64"),
        ("Day", "dateTime"),
        ("Amount", "int64"),
        ("Changed", "dateTime"),
    ] {
        run(
            &mut s,
            "column.add",
            json!({"table": "Sales", "name": name, "data_type": t, "source_column": name}),
        );
    }
    run(&mut s, "table.set_refresh_policy", p.params());
    let mut save = json!({"path": dir.path().join(file)});
    if file.ends_with(".pbix") {
        // its rows are read by the first refresh
        save["empty_tables"] = json!(true);
    }
    run(&mut s, "file.save_as", save);
    s
}

fn refresh(s: &mut Session, today: Day, extra: Value) -> Result<Value, String> {
    let mut p =
        json!({"allow_connectors": ["web"], "effective_date": today.text(), "apply_refresh_policy": true});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    s.execute("model.refresh", &p)
}

/// A partition's name, start and end.
type Range = (String, String, String);

/// What a reader sees: the partitions and the rows.
fn seen(s: &mut Session) -> (Vec<Range>, Vec<(i64, i64)>) {
    let v = run(
        s,
        "dax.evaluate",
        json!({"query": "EVALUATE SELECTCOLUMNS(Sales, \"i\", [Id], \"a\", [Amount])\n\
             EVALUATE SELECTCOLUMNS(INFO.PARTITIONS(), \"n\", [Name], \"s\", [RangeStart], \"e\", [RangeEnd])",
             "max_rows": 100_000}),
    );
    let rows = |i: usize| v["results"][i]["rows"].as_array().unwrap().clone();
    let mut sales: Vec<(i64, i64)> = rows(0)
        .iter()
        .map(|r| (r["[i]"].as_i64().unwrap(), r["[a]"].as_i64().unwrap()))
        .collect();
    sales.sort_unstable();
    let text = |r: &Value, k: &str| {
        r[k].as_str()
            .unwrap_or_default()
            .chars()
            .take(10)
            .collect::<String>()
    };
    let parts = rows(1)
        .iter()
        .map(|r| (text(r, "[n]"), text(r, "[s]"), text(r, "[e]")))
        .collect();
    (parts, sales)
}

/// Compares what the refresh answered, what a reader sees and what the source was asked with `l`.
fn check(s: &mut Session, l: &Ledger, source: &Source, asked: &Asked, answer: &Value, at: &str) {
    asked.check_read(answer, at);
    assert_eq!(source.taken(), asked.requests(), "{at}: requests\n{answer}");
    let want = l.parts();
    let (parts, rows) = seen(s);
    let names: Vec<_> = want
        .iter()
        .map(|p| (p.name.clone(), p.start.text(), p.end.text()))
        .collect();
    assert_eq!(parts, names, "{at}: partitions");
    let held: Vec<(i64, i64)> = l.rows().iter().map(|r| (r.id, r.amount)).collect();
    assert_eq!(rows, held, "{at}: rows");
    if let Some(t) = answer["tables"].as_array().and_then(|t| t.first()) {
        let counts: Vec<_> = t["policy"]["partitions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["rows"].as_u64().unwrap() as usize)
            .collect();
        let want: Vec<_> = want.iter().map(|p| p.rows).collect();
        assert_eq!(counts, want, "{at}: rows of each partition");
    }
}

/// Three years from 1 November 2026, refreshed every `step` days or so, over 29 February 2028; the
/// policy becomes `later` in the second year; the refreshes of two months are missed, one is cut
/// short, one reads a partition alone, and one opens the file again.
fn three_years(name: &str, file: &str, first: Policy, later: Policy, step: u64) {
    let dir = TempDir::new(name);
    let source = Source::start();
    let mut dice = Dice(0x9E37_79B9 ^ step ^ u64::from(first.store.0) << 20 ^ (first.refresh.1 as u64) << 40);
    let mut s = build(&dir, file, &source, &first);
    source.taken();
    let (mut ledger, mut p) = (Ledger::default(), first);
    let (mut next_id, mut minute) = (1i64, 0i64);
    // the source is older than the model
    let mut day = Day(2024, 3, 1);
    let mut refreshes = 0;
    let mut wait = 0;
    let (mut cut, mut alone) = (0, 0);
    while day < Day(2029, 11, 5) {
        minute += 1440;
        a_day(
            &mut source.rows.lock().unwrap(),
            &mut dice,
            day,
            minute,
            &mut next_id,
        );
        let today = day;
        day = day.next();
        let missed = today >= Day(2028, 3, 20) && today < Day(2028, 5, 25);
        if today < Day(2026, 11, 1) || missed {
            continue;
        }
        if wait > 0 {
            wait -= 1;
            continue;
        }
        wait = if step == 1 { 0 } else { dice.roll(2 * step - 1) };
        let at = format!("{name}, {}", today.text());
        if p != later && today >= Day(2027, 10, 10) {
            p = later;
            run(&mut s, "table.set_refresh_policy", p.params());
            run(&mut s, "file.save", json!({}));
        }
        let rows: Vec<Row> = source.rows.lock().unwrap().clone();
        refreshes += 1;
        if refreshes % 40 == 7 {
            // the source goes away part of the way: nothing changes
            source.cut_after(Some(1));
            let e = refresh(&mut s, today, json!({}));
            source.cut_after(None);
            // (a refresh of one request that is enough is whole)
            let mut tried = ledger.clone();
            let asked = tried.refresh(&p, today, &rows);
            let got = source.taken();
            if asked.requests().len() > 1 {
                cut += 1;
                let e = e.expect_err(&at);
                assert!(e.contains("nothing was refreshed"), "{at}: {e}");
                assert_eq!(got.len(), 1, "{at}");
                let held: Vec<(i64, i64)> = ledger.rows().iter().map(|r| (r.id, r.amount)).collect();
                assert_eq!(seen(&mut s).1, held, "{at}: a refresh cut short");
            } else {
                e.expect(&at);
                ledger = tried;
            }
        }
        if refreshes % 50 == 11 {
            // one partition of the archive alone, for its late rows
            let parts = ledger.parts();
            let one = &parts[parts.len() / 2];
            let v = s
                .execute(
                    "model.refresh",
                    &json!({"allow_connectors": ["web"], "tables": ["Sales"], "partitions": [one.name]}),
                )
                .unwrap_or_else(|e| panic!("{at}: {e}"));
            let asked = ledger.refresh_one(&p, &one.name, &rows);
            check(
                &mut s,
                &ledger,
                &source,
                &asked,
                &v,
                &format!("{at}, {} alone", one.name),
            );
            alone += 1;
        }
        if refreshes % 60 == 13 {
            s = Session::new();
            run(&mut s, "file.open", json!({"path": dir.path().join(file)}));
        }
        let v = refresh(&mut s, today, json!({})).unwrap_or_else(|e| panic!("{at}: {e}"));
        let asked = ledger.refresh(&p, today, &rows);
        check(&mut s, &ledger, &source, &asked, &v, &at);
    }
    assert!(
        cut > 0 && alone > 0 && refreshes > 30,
        "{cut} {alone} {refreshes}"
    );
}

#[test]
fn a_project_every_day_with_years_then_months() {
    let first = policy((3, YEAR), (3, DAY));
    // a shorter archive in months cuts the years it held
    three_years(
        "ranges-days",
        "Shop.pbip",
        first,
        policy((18, MONTH), (10, DAY)),
        1,
    );
}

#[test]
fn a_project_with_complete_periods_and_detected_changes() {
    let first = Policy {
        complete: true,
        detect: true,
        ..policy((14, MONTH), (3, MONTH))
    };
    // two years of archive: months never held are read once; the quarters of the refresh period
    three_years(
        "ranges-months",
        "Shop.pbip",
        first,
        Policy {
            complete: false,
            ..policy((2, YEAR), (2, QUARTER))
        },
        4,
    );
}

#[test]
fn a_project_whose_archive_is_shorter_than_its_refresh_period() {
    three_years(
        "ranges-short",
        "Shop.pbip",
        policy((40, DAY), (1, YEAR)),
        Policy {
            detect: true,
            ..policy((400, DAY), (35, DAY))
        },
        9,
    );
}

#[test]
fn a_pbix_with_quarters_then_days_and_detected_changes() {
    three_years(
        "ranges-pbix",
        "Shop.pbix",
        policy((9, QUARTER), (2, MONTH)),
        Policy {
            detect: true,
            complete: true,
            ..policy((3, YEAR), (12, DAY))
        },
        12,
    );
}

#[test]
fn a_pbix_with_years_then_months() {
    three_years(
        "ranges-pbix-years",
        "Shop.pbix",
        Policy {
            detect: true,
            ..policy((2, YEAR), (1, QUARTER))
        },
        policy((15, MONTH), (4, DAY)),
        16,
    );
}

/// The example Learn gives: on 2 February 2021, three years archived and one day refreshed.
#[test]
fn the_partitions_are_those_of_the_documented_example() {
    let dir = TempDir::new("ranges-example");
    let source = Source::start();
    let mut s = build(&dir, "Shop.pbip", &source, &policy((3, YEAR), (1, DAY)));
    let v = refresh(&mut s, Day(2021, 2, 2), json!({})).unwrap();
    let names = |v: &Value| -> Vec<String> {
        v["tables"][0]["policy"]["partitions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["name"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(
        names(&v),
        ["2018", "2019", "2020", "2021Q101", "2021Q10201", "2021Q10202"]
    );
    // the year 2018 goes with the first refresh of 2022
    refresh(&mut s, Day(2021, 12, 31), json!({})).unwrap();
    assert!(seen(&mut s).0.iter().any(|p| p.0 == "2018"));
    let v = refresh(&mut s, Day(2022, 1, 1), json!({})).unwrap();
    assert_eq!(names(&v), ["2019", "2020", "2021", "2022Q10101"]);
}

/// A policy with the latest data in real time (G590): complete periods in their partitions, and every row after them
/// in a last one that each refresh reads again, said in its warnings.
#[test]
fn the_latest_rows_of_a_real_time_policy_are_read_at_each_refresh() {
    for file in ["Shop.pbip", "Shop.pbix"] {
        let dir = TempDir::new("ranges-latest");
        let source = Source::start();
        let row = |id: i64, day: Day| Row {
            id,
            day,
            amount: 10 * id,
            changed: 0,
        };
        source.rows.lock().unwrap().extend([
            row(1, Day(2026, 5, 5)),
            row(2, Day(2027, 1, 2)),
            row(3, Day(2027, 1, 3)),
            row(4, Day(2027, 1, 20)),
        ]);
        let mut s = build(&dir, file, &source, &policy((1, YEAR), (1, DAY)));
        let mut p = policy((1, YEAR), (1, DAY)).params();
        p["realtime"] = json!(true);
        p["only_complete_periods"] = json!(true);
        run(&mut s, "table.set_refresh_policy", p);
        run(&mut s, "file.save", json!({}));
        let v = refresh(&mut s, Day(2027, 1, 3), json!({})).unwrap();
        assert!(
            v["warnings"].to_string().contains("from 2027-01-03 on"),
            "{file}: {v}"
        );
        let (parts, rows) = seen(&mut s);
        assert_eq!(rows, [(1, 10), (2, 20), (3, 30), (4, 40)], "{file}: {parts:?}");
        let last = parts.last().unwrap();
        assert_eq!(
            (last.0.as_str(), last.1.as_str()),
            ("2027Q10103", "2027-01-03"),
            "{file}"
        );

        // the next day: the complete day and what comes after it, nothing else
        source.rows.lock().unwrap().push(row(5, Day(2027, 1, 4)));
        source.taken();
        refresh(&mut s, Day(2027, 1, 4), json!({})).unwrap();
        let read = source.taken();
        assert_eq!(read.len(), 2, "{file}: {read:?}");
        assert_eq!(read[0], (Day(2027, 1, 3), Day(2027, 1, 4)), "{file}");
        assert_eq!(read[1].0, Day(2027, 1, 4), "{file}");
        assert_eq!(seen(&mut s).1.len(), 5, "{file}");
        // read back from the file, the ranges and the rows are the same
        let before = seen(&mut s);
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": dir.path().join(file)}));
        assert_eq!(seen(&mut s), before, "{file}");
        // the policy stays the one Power BI applies
        let t = &s.model.as_ref().unwrap().tables[0];
        assert_eq!(t.extra["refreshPolicy"]["mode"], "hybrid", "{file}");
    }
}

/// A project saved as a PBIX, and that PBIX as a project, keep the ranges their rows were read by (G590): the next
/// refresh reads the refresh period alone.
#[test]
fn a_converted_file_keeps_its_ranges() {
    let dir = TempDir::new("ranges-converted");
    let source = Source::start();
    source.rows.lock().unwrap().extend([2, 3].map(|id| Row {
        id: i64::from(id),
        day: Day(2027, 1, id),
        amount: 10,
        changed: 0,
    }));
    let mut s = build(&dir, "Shop.pbip", &source, &policy((1, YEAR), (1, DAY)));
    refresh(&mut s, Day(2027, 1, 3), json!({})).unwrap();
    let want = seen(&mut s);
    assert!(want.0.len() > 1, "{want:?}");
    for file in ["Other.pbix", "Again.pbip"] {
        let path = dir.path().join(file);
        run(&mut s, "file.save_as", json!({"path": path}));
        s = Session::new();
        run(&mut s, "file.open", json!({"path": path}));
        assert_eq!(seen(&mut s), want, "{file}");
        source.taken();
        refresh(&mut s, Day(2027, 1, 3), json!({})).unwrap();
        assert_eq!(source.taken(), [(Day(2027, 1, 3), Day(2027, 1, 4))], "{file}");
    }
}

/// `schema: true` reads the columns of a table whose partitions are ranges too (G590): a new one is there with its
/// values in every range, those not refreshed any more included.
#[test]
fn a_new_column_reaches_every_range() {
    for file in ["Shop.pbip", "Shop.pbix"] {
        let dir = TempDir::new("ranges-schema");
        let source = Source::start();
        let day = |id: i64, day: Day| Row {
            id,
            day,
            amount: 10 * id,
            changed: 0,
        };
        let days = [day(1, Day(2026, 5, 5)), day(2, Day(2027, 1, 3))];
        source.rows.lock().unwrap().extend(days);
        let mut s = build(&dir, file, &source, &policy((1, YEAR), (1, DAY)));
        refresh(&mut s, Day(2027, 1, 3), json!({})).unwrap();
        let more = format!(
            "let Q = {} in Table.AddColumn(Q, \"Twice\", each [Amount] * 2, Int64.Type)",
            source.query()
        );
        run(
            &mut s,
            "query.apply",
            json!({"queries": [{"name": "Sales", "expression": more}], "refresh": false}),
        );
        run(&mut s, "file.save", json!({}));
        let v = refresh(&mut s, Day(2027, 1, 3), json!({"schema": true})).unwrap();
        assert_eq!(v["schema"]["tables"][0]["added"], json!(["Twice"]), "{file}: {v}");
        let v = run(
            &mut s,
            "dax.evaluate",
            json!({"query": "EVALUATE ROW(\"t\", SUM(Sales[Twice]))"}),
        );
        assert_eq!(v["results"][0]["rows"][0]["[t]"], 60, "{file}: {v}");
        assert!(seen(&mut s).0.len() > 1, "{file}");
    }
}

/// A refresh that is not asked to apply a policy never applied loads what Desktop loads, and says so;
/// once applied, the next ones follow it, a changed query included.
#[test]
fn a_policy_is_applied_when_asked_and_then_followed() {
    for file in ["Shop.pbip", "Shop.pbix"] {
        let dir = TempDir::new("ranges-asked");
        let source = Source::start();
        source.rows.lock().unwrap().extend((1..=3).map(|id| Row {
            id,
            day: Day(2027, 1, id as u32),
            amount: 10 * id,
            changed: 0,
        }));
        let mut s = build(&dir, file, &source, &policy((1, YEAR), (2, DAY)));
        let plain = json!({"allow_connectors": ["web"], "effective_date": "2027-01-03"});
        source.taken();
        let v = run(&mut s, "model.refresh", plain.clone());
        assert!(v["warnings"].to_string().contains("apply_refresh_policy"), "{v}");
        assert_eq!(source.taken(), [(Day(2027, 1, 1), Day(2027, 1, 3))]);
        assert_eq!(seen(&mut s).1, [(1, 10), (2, 20)]);
        let one = json!({"tables": ["Sales"], "partitions": ["2026"], "allow_connectors": ["web"]});
        assert!(s.execute("model.refresh", &one).is_err(), "not applied yet");

        let v = refresh(&mut s, Day(2027, 1, 3), json!({})).unwrap();
        assert!(!v["warnings"].to_string().contains("apply_refresh_policy"), "{v}");
        assert_eq!(seen(&mut s).1, [(1, 10), (2, 20), (3, 30)], "{file}");
        source.taken();
        run(&mut s, "model.refresh", plain.clone());
        assert_eq!(source.taken().len(), 2, "{file}: the refresh period only");

        for bad in [
            json!({"partitions": ["2026"]}),
            json!({"tables": ["Sales"], "partitions": []}),
            json!({"tables": ["Sales"], "partitions": ["1999"], "allow_connectors": ["web"]}),
            json!({"effective_date": "2027-02-29"}),
            json!({"effective_date": "today"}),
        ] {
            assert!(s.execute("model.refresh", &bad).is_err(), "{file}: {bad}");
        }
        source.taken();
        // nothing changes but the rows
        let v = refresh(&mut s, Day(2027, 1, 3), json!({"apply_refresh_policy": false})).unwrap();
        assert_eq!(source.taken().len(), seen(&mut s).0.len(), "{file}: {v}");

        // without the policy the table has one partition, with its query
        run(&mut s, "table.remove_refresh_policy", json!({"table": "Sales"}));
        let t = &s.model.as_ref().unwrap().tables[0];
        assert_eq!(t.partitions.len(), 1, "{file}");
        assert!(
            t.partitions[0]
                .expression
                .as_ref()
                .unwrap()
                .contains("RangeStart")
        );
    }
}

/// A project whose TMDL already holds the service's range partitions.
#[test]
fn a_project_that_declares_its_ranges_is_refreshed_by_them() {
    let dir = TempDir::new("ranges-declared");
    let source = Source::start();
    source.rows.lock().unwrap().push(Row {
        id: 7,
        day: Day(2028, 2, 29),
        amount: 70,
        changed: 0,
    });
    let mut s = build(&dir, "Shop.pbip", &source, &policy((1, MONTH), (1, DAY)));
    let t = &mut s.model.as_mut().unwrap().tables[0];
    let mut range = t.partitions[0].clone();
    range.name = "2028Q102".into();
    range.source_type = "policyRange".into();
    range.expression = None;
    range
        .source_extra
        .insert("start".into(), json!("2028-02-01T00:00:00"));
    range
        .source_extra
        .insert("end".into(), json!("2028-03-01T00:00:00"));
    range.source_extra.insert("granularity".into(), json!("month"));
    t.partitions = vec![range];
    let p = json!({"allow_connectors": ["web"], "effective_date": "2028-03-01"});
    source.taken();
    run(&mut s, "model.refresh", p);
    assert_eq!(
        source.taken(),
        [
            (Day(2028, 2, 1), Day(2028, 3, 1)),
            (Day(2028, 3, 1), Day(2028, 3, 2))
        ]
    );
    let (parts, rows) = seen(&mut s);
    assert_eq!(rows, [(7, 70)]);
    assert_eq!(parts.len(), 2, "{parts:?}");
}

/// A day read before it ended goes to the archive with what it had: said once, by the refresh that
/// archives it. (The rows' time is the machine's, long before these days.)
#[test]
fn a_period_archived_before_its_end_is_said_once() {
    let dir = TempDir::new("ranges-early");
    let source = Source::start();
    let mut s = build(&dir, "Shop.pbip", &source, &policy((1, YEAR), (1, DAY)));
    let mut warned = |d: u32| {
        // the machine's seconds tell the refreshes apart
        std::thread::sleep(std::time::Duration::from_millis(1100));
        refresh(&mut s, Day(2099, 5, d), json!({})).unwrap()["warnings"].to_string()
    };
    assert!(!warned(4).contains("2099Q20504"), "still in the refresh period");
    let next = warned(5);
    assert!(next.contains("`2099Q20504`"), "{next}");
    let after = warned(6);
    assert!(
        after.contains("`2099Q20505`") && !after.contains("`2099Q20504`"),
        "{after}"
    );
}

/// Undo takes back the edits made before a refresh, not the partitions the refresh made, whose rows are
/// in the file: the next save keeps the ranges and every row. So does the save of edits a refresh with
/// `force` left unsaved.
#[test]
fn undo_and_unsaved_edits_keep_the_partitions_of_a_refreshed_pbix() {
    let dir = TempDir::new("ranges-undo");
    let source = Source::start();
    source.rows.lock().unwrap().extend((1..=6).map(|id| Row {
        id,
        day: Day(2027, 1, id as u32),
        amount: 10 * id,
        changed: 0,
    }));
    let mut s = build(&dir, "Shop.pbix", &source, &policy((1, YEAR), (2, DAY)));
    let measure = |s: &mut Session, name: &str| {
        run(
            s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": "SUM(Sales[Amount])"}),
        );
    };
    let measures = |s: &Session| s.model.as_ref().unwrap().tables[0].measures.len();
    let saved = |s: &mut Session, at: &str| {
        run(s, "file.save", json!({}));
        let mut o = Session::new();
        run(&mut o, "file.open", json!({"path": dir.path().join("Shop.pbix")}));
        let now = seen(s);
        assert_eq!(seen(&mut o), now, "{at}: the file");
        now
    };
    // the first partitions, then those of two days later, each over an edit saved before
    for (day, name) in [(4, "First"), (6, "Second")] {
        measure(&mut s, name);
        run(&mut s, "file.save", json!({}));
        refresh(&mut s, Day(2027, 1, day), json!({})).unwrap();
        let want = seen(&mut s);
        assert_eq!(want.1.len(), day as usize);
        let had = measures(&s);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(seen(&mut s), want, "{name}: undone");
        assert_eq!(saved(&mut s, name), want, "{name}: undone and saved");
        assert_eq!(measures(&s), had - 1, "{name}: the refresh is no step of its own");
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(measures(&s), had, "{name}: redone");
        assert_eq!(saved(&mut s, name), want, "{name}: redone and saved");
    }
    // edits not saved, over a file refreshed under them
    measure(&mut s, "Third");
    refresh(&mut s, Day(2027, 1, 5), json!({"force": true})).unwrap();
    let want = seen(&mut s);
    assert_eq!(want.0.last().unwrap().0, "2027Q10105");
    assert_eq!(saved(&mut s, "forced"), want);
    assert_eq!(measures(&s), 3);
    // a batch that fails after its refresh puts the edits back, not the partitions
    let batch = [
        (
            "model.refresh".to_string(),
            json!({"allow_connectors": ["web"], "effective_date": "2027-01-06"}),
        ),
        ("measure.delete".to_string(), json!({"name": "No such measure"})),
    ];
    s.batch_atomic(&batch).unwrap_err();
    let want = seen(&mut s);
    assert_eq!(want.0.last().unwrap().0, "2027Q10106", "{want:?}");
    measure(&mut s, "Fourth");
    assert_eq!(saved(&mut s, "failed batch"), want);
}

/// Rows of `days.csv`: Id, Day, Amount, Note, Rate.
fn write_days(dir: &TempDir, days: std::ops::RangeInclusive<u32>) {
    let mut text = String::from("Id,Day,Amount,Note,Rate\n");
    for d in days {
        text.push_str(&format!("{d},2027-01-{d:02},{},note {d},{d}.5\n", 10 * d));
    }
    std::fs::write(dir.path().join("days.csv"), text).unwrap();
}

/// A refreshed `Shop.pbix` whose table `Sales` holds six days of `days.csv` in the ranges of its policy.
fn ranges_over_a_file(dir: &TempDir) -> Session {
    write_days(dir, 1..=6);
    let source = Source::start();
    let mut s = build(dir, "Shop.pbip", &source, &policy((1, YEAR), (2, DAY)));
    let query = format!(
        "let\n    Source = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001]),\n    \
         Headers = Table.PromoteHeaders(Source),\n    \
         Typed = Table.TransformColumnTypes(Headers, {{{{\"Id\", Int64.Type}}, {{\"Day\", type datetime}}, \
         {{\"Amount\", Int64.Type}}, {{\"Note\", type text}}, {{\"Rate\", type number}}}}),\n    \
         Rows = Table.SelectRows(Typed, each [Day] >= RangeStart and [Day] < RangeEnd)\nin\n    Rows",
        dir.path()
            .join("days.csv")
            .display()
            .to_string()
            .replace('\\', "\\\\")
    );
    run(
        &mut s,
        "column.remove",
        json!({"table": "Sales", "name": "Changed"}),
    );
    run(
        &mut s,
        "partition.set",
        json!({"table": "Sales", "expression": query}),
    );
    let path = dir.path().join("Shop.pbix");
    run(
        &mut s,
        "file.save_as",
        json!({"path": path, "empty_tables": true}),
    );
    let mut s = Session::new();
    run(
        &mut s,
        "file.open",
        json!({"path": path, "data_root": dir.path()}),
    );
    refresh(&mut s, Day(2027, 1, 6), json!({"data_root": dir.path()})).unwrap();
    assert!(seen(&mut s).0.len() > 2, "{:?}", seen(&mut s));
    s
}

/// The table's rows as the saved file gives them, sorted.
fn file_rows(dir: &TempDir, columns: &str) -> Vec<String> {
    let mut o = Session::new();
    run(&mut o, "file.open", json!({"path": dir.path().join("Shop.pbix")}));
    let v = run(
        &mut o,
        "dax.evaluate",
        json!({"query": format!("EVALUATE SELECTCOLUMNS(Sales, \"i\", [Id], {columns}) ORDER BY [i]")}),
    );
    let rows = v["results"][0]["rows"].as_array().unwrap();
    rows.iter().map(|r| r["[x]"].to_string()).collect()
}

/// The table of an applied policy takes a new column, and a column another type, at the save: its ranges are
/// read again from the source, each row's value beside the row stored.
#[test]
fn a_table_of_ranges_takes_a_new_and_a_retyped_column_at_the_save() {
    let dir = TempDir::new("ranges-columns");
    let mut s = ranges_over_a_file(&dir);
    let before = seen(&mut s);
    run(
        &mut s,
        "column.add",
        json!({"table": "Sales", "name": "Remark", "data_type": "string", "source_column": "Note"}),
    );
    run(
        &mut s,
        "column.set",
        json!({"table": "Sales", "name": "Amount", "data_type": "string"}),
    );
    run(&mut s, "file.save", json!({}));
    let want: Vec<String> = (1..=6)
        .map(|d| json!(format!("note {d}/{}", 10 * d)).to_string())
        .collect();
    assert_eq!(file_rows(&dir, "\"x\", [Remark] & \"/\" & [Amount]"), want);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "file.save", json!({}));
    let mut o = Session::new();
    run(&mut o, "file.open", json!({"path": dir.path().join("Shop.pbix")}));
    assert_eq!(seen(&mut o), before, "the partitions and the rows");
}

/// A row of the archive the source no longer has keeps its value of another type, and no new column can be
/// read for it: the save says so, and never sends the user to a refresh that would leave the edit out.
#[test]
fn an_archive_the_source_forgot_is_retyped_and_takes_no_new_column() {
    let dir = TempDir::new("ranges-forgotten");
    let mut s = ranges_over_a_file(&dir);
    write_days(&dir, 3..=6);
    run(
        &mut s,
        "column.set",
        json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
    );
    run(&mut s, "file.save", json!({}));
    assert_eq!(
        file_rows(&dir, "\"x\", [Amount] / 4"),
        ["2.5", "5.0", "7.5", "10.0", "12.5", "15.0"]
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Sales", "name": "Remark", "data_type": "string", "source_column": "Note"}),
    );
    let e = s.execute("file.save", &json!({})).unwrap_err();
    assert!(e.contains("returns 4 rows, the file stores 6"), "{e}");
    assert!(!e.contains("model.refresh"), "{e}");
}

/// Once a refresh applied the policy to a PBIX, the table's query is in the policy alone. What reads or
/// rewrites the model's queries reads that one too.
#[test]
fn the_query_a_policy_holds_is_one_of_the_models_queries() {
    let dir = TempDir::new("ranges-query");
    let source = Source::start();
    source.rows.lock().unwrap().push(Row {
        id: 1,
        day: Day(2027, 1, 2),
        amount: 10,
        changed: 0,
    });
    let detect = Policy {
        detect: true,
        ..policy((1, YEAR), (2, DAY))
    };
    let mut s = build(&dir, "Shop.pbip", &source, &detect);
    // the query reads a query of the model, and names its server
    let host = url_of(&source.query());
    let query = source.query().replace(&format!("\"{host}\""), "Address");
    assert_ne!(query, source.query());
    run(
        &mut s,
        "expression.add",
        json!({"name": "Address", "expression": format!("\"{host}\"")}),
    );
    run(
        &mut s,
        "partition.set",
        json!({"table": "Sales", "expression": query, "force": true}),
    );
    run(
        &mut s,
        "file.save_as",
        json!({"path": dir.path().join("Query.pbix"), "empty_tables": true}),
    );
    refresh(&mut s, Day(2027, 1, 3), json!({})).unwrap();
    assert_eq!(seen(&mut s).1, [(1, 10)]);

    let unused = run(&mut s, "model.unused", json!({}));
    assert!(!unused.to_string().contains("Address"), "{unused}");
    let listed = run(&mut s, "sources.list", json!({}));
    assert!(
        listed["sources"].to_string().contains("refresh_policy"),
        "{listed}"
    );
    let valid = run(&mut s, "model.validate", json!({}));
    assert_eq!(valid["m"]["invalid_count"], 0, "{valid}");

    // as a project: a query renamed, then the table, whose polling reads it by its name
    let project = dir.path().join("p").join("Shop.pbip");
    std::fs::create_dir_all(dir.path().join("p")).unwrap();
    run(&mut s, "file.save_as", json!({"path": project}));
    run(
        &mut s,
        "expression.rename",
        json!({"name": "Address", "new_name": "The host"}),
    );
    run(
        &mut s,
        "table.rename",
        json!({"name": "Sales", "new_name": "Orders"}),
    );
    let policy = s.model.as_ref().unwrap().tables[0].extra["refreshPolicy"].to_string();
    assert!(
        policy.contains("The host") && !policy.contains("Address"),
        "{policy}"
    );
    let v = run(
        &mut s,
        "model.refresh",
        json!({"allow_connectors": ["web"], "effective_date": "2027-01-03", "tables": ["Orders"]}),
    );
    assert_eq!(v["tables"][0]["rows"], 1, "{v}");
}

/// The policy's copy of a table's query follows the partition's: a refresh by ranges reads the source the
/// table has now.
#[test]
fn a_policys_copy_of_the_query_follows_the_tables_own() {
    let dir = TempDir::new("ranges-moved");
    let (old, new) = (Source::start(), Source::start());
    for (source, amount) in [(&old, 1), (&new, 2)] {
        source.rows.lock().unwrap().push(Row {
            id: 1,
            day: Day(2027, 1, 2),
            amount,
            changed: 0,
        });
    }
    let (from, to) = (url_of(&old.query()), url_of(&new.query()));
    for by in ["sources.rebase", "partition.set"] {
        let mut s = build(&dir, &format!("{by}.pbip"), &old, &policy((1, YEAR), (2, DAY)));
        if by == "sources.rebase" {
            run(&mut s, by, json!({"urls": {(from.clone()): to}}));
        } else {
            run(&mut s, by, json!({"table": "Sales", "expression": new.query()}));
        }
        refresh(&mut s, Day(2027, 1, 3), json!({})).unwrap();
        assert_eq!(seen(&mut s).1, [(1, 2)], "{by}");
        let policy = s.model.as_ref().unwrap().tables[0].extra["refreshPolicy"].to_string();
        assert!(policy.contains(&to) && !policy.contains(&from), "{by}: {policy}");
    }
}

/// A redacted copy names neither the server nor the database of a query only the policy holds.
#[test]
fn a_redacted_copy_hides_the_query_a_policy_holds() {
    let dir = TempDir::new("ranges-redacted");
    let source = Source::start();
    let mut s = build(&dir, "Shop.pbip", &source, &policy((1, YEAR), (2, DAY)));
    let t = &mut s.model.as_mut().unwrap().tables[0];
    let mut range = t.partitions[0].clone();
    range.source_type = "policyRange".into();
    range.expression = None;
    for (k, v) in [
        ("start", "2027-01-01T00:00:00"),
        ("end", "2027-01-02T00:00:00"),
        ("granularity", "day"),
    ] {
        range.source_extra.insert(k.into(), json!(v));
    }
    t.partitions = vec![range];
    t.extra["refreshPolicy"]["sourceExpression"] = json!(
        "let Source = Sql.Database(\"finance-prod-01\", \"PayrollLedger\"), Rows = Source{[Schema=\"dbo\",Item=\"Pay\"]}[Data] in Table.SelectRows(Rows, each [Day] >= RangeStart and [Day] < RangeEnd)"
    );
    let file = dir.path().join("Policy.bim");
    run(&mut s, "file.save_as", json!({"path": file}));
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .contains("finance-prod-01")
    );
    let out = dir.path().join("Redacted.bim");
    run(&mut s, "file.redact", json!({"path": file, "out": out}));
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(
        !text.contains("finance-prod-01") && !text.contains("PayrollLedger"),
        "{text}"
    );
    // the policy stays, with a query that gives the table's columns, and so do its two parameters
    assert!(!text.contains("Sql.Database"), "{text}");
    for kept in [
        "refreshPolicy",
        "sourceExpression",
        "#table(type table [",
        "RangeStart",
    ] {
        assert!(text.contains(kept), "{kept}: {text}");
    }
}

/// The address a source's query reads.
fn url_of(query: &str) -> String {
    let from = query.find("http://").unwrap();
    let rest = &query[from..];
    rest[..rest.find('"').unwrap()].to_string()
}
