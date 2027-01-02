//! What a question over DirectQuery tables asks of their source: the plan by blocks sends no more statements, and
//! brings back no more rows, than when these tests were written, for the answers of the judge.
//!
//! The fake server counts them itself; PostgreSQL through its extension `pg_stat_statements`, MySQL and MariaDB through
//! their status (`BICRAFT_…_TEST_SERVER`, as `preview_eval_dq_same_tests.rs`), which must serve nobody else meanwhile.

use super::super::super::{asked_of, batch::own_types};
use super::*;
use crate::LiveFor;

/// Statements and rows.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Load {
    statements: u64,
    rows: u64,
}

/// A question asked, what it asked of the source, and the statements where the server tells them.
struct Told {
    answer: Answer,
    load: Load,
    statements: Vec<String>,
}

impl Told {
    /// The descriptions of a table asked again of the fake server, in one question.
    fn again(&self) -> Vec<&String> {
        let mut seen = std::collections::BTreeSet::new();
        let described = self
            .statements
            .iter()
            .filter(|q| q.contains("SELECT * FROM") && q.ends_with(" LIMIT 0"));
        described.filter(|q| !seen.insert(*q)).collect()
    }
}

impl Server {
    /// What a real server answered since it started.
    fn total(&self) -> Load {
        let told = match self.connector {
            "postgresql" => self.send(
                "SELECT 'load', sum(calls), sum(rows) FROM pg_stat_statements WHERE query NOT LIKE '%pg_stat_statements%';",
            ),
            _ => self.send("SHOW GLOBAL STATUS WHERE Variable_name IN ('Questions', 'Rows_sent');"),
        };
        let numbers: Vec<u64> = told
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|n| n.parse().ok())
            .collect();
        let at = |i: usize| numbers.get(i).copied().unwrap_or_default();
        Load {
            statements: at(0),
            rows: at(1),
        }
    }

    /// `f`, and what it asked of the server.
    fn counted(&self, f: impl FnOnce() -> Answer) -> Told {
        if let Some(fake) = &self.fake {
            fake.asked();
            let answer = f();
            let asked = fake.sent();
            return Told {
                answer,
                load: Load {
                    statements: asked.len() as u64,
                    rows: asked.iter().map(|(_, n)| *n as u64).sum(),
                },
                statements: asked.into_iter().map(|(q, n)| format!("{n} rows: {q}")).collect(),
            };
        }
        let before = self.total();
        let answer = f();
        let after = self.total();
        Told {
            answer,
            load: Load {
                statements: after.statements.saturating_sub(before.statements),
                rows: after.rows.saturating_sub(before.rows),
            },
            statements: Vec::new(),
        }
    }
}

/// `q` asked of the source with nothing kept, by the plan or by the judge.
fn told(p: &mut Pair<'_>, q: &Asked, plan: bool) -> Told {
    let allow = json!({"allow_connectors": [p.v.connector], "max_rows": p.typed.most});
    run(&mut p.dq, "view.set_direct_query", allow);
    fresh(&mut p.dq);
    let (v, s) = (p.v, &mut p.dq);
    v.counted(|| asked_of(plan, || q.answer(s)))
}

/// What two answers to `q` over the same rows differ in; `None`: nothing, or a limit that one of them met.
fn apart_of(q: &Asked, a: &Answer, b: &Answer, size: f64) -> Option<String> {
    let plain = |a: &Answer| {
        a.as_ref().map_err(Clone::clone).map(|v| {
            let mut v = v.clone();
            for note in ["direct_query", "data_source", "warnings", "aggregations"] {
                v.as_object_mut().map(|o| o.remove(note));
            }
            v
        })
    };
    let limit = |a: &Answer| match a {
        Ok(v) => {
            stopped(v) || v["status"].as_str().is_some_and(|s| s != "ok") || v["totals_reason"].is_string()
        }
        Err(_) => gave_up(a),
    };
    if limit(a) || limit(b) {
        return None;
    }
    let (a, b) = (plain(a), plain(b));
    let same = match (q, &a, &b) {
        (Asked::Visual(_) | Asked::Measured(..), Ok(a), Ok(b)) => close(&spelt(a), &spelt(b), size),
        _ => {
            let text = q.what();
            let ordered = text.contains("ORDER BY") || text.contains("EVALUATE ROW");
            agree(&a, &b, ordered, size)
        }
    };
    (!same).then(|| format!("{:.900}\n  and {:.900}", format!("{a:?}"), format!("{b:?}")))
}

/// Which way of reading the source the answer says it took.
fn way(a: &Answer) -> &'static str {
    let Ok(v) = a else { return "error" };
    let note = &v["direct_query"];
    let grouped = |t: &Value| t["path"] == "aggregate";
    match note["tables"].as_array() {
        Some(t) if t.iter().any(grouped) => "groups",
        Some(_) => "rows",
        None => "nothing",
    }
}

/// Models of `next`'s questions over each server.
///
/// `aggregated`: imported tables summarize the sales, which stay at the source. `most`: what the plan asked for these
/// questions when the test was written, which it may pass by a twentieth (other questions than these have no bound).
fn asks_no_more(
    servers: &[Server],
    (start, cases): (u64, u64),
    most: Option<Load>,
    aggregated: bool,
    next: &dyn Fn(&mut Draw, u64) -> Asked,
) {
    // (what is asked of the source is compared here: a chosen value keeps its own type, as with the judge, G656)
    let _own = own_types();
    let written = (start, cases);
    let cases = var("BICRAFT_FUZZ_CASES", cases);
    let start = var("BICRAFT_FUZZ_SEED", start);
    let bound = most.filter(|_| written == (start, cases));
    for v in servers {
        let (mut asked, mut by) = (
            [Load::default(); 2],
            std::collections::BTreeMap::<_, [Load; 2]>::new(),
        );
        let (mut fewer, mut more, mut wrong, mut hits) = (0u64, Vec::new(), Vec::new(), 0u64);
        let mut again = Vec::new();
        for m in 0..cases.div_ceil(PER_MODEL) {
            let seed = start.wrapping_add(m);
            let mut r = Rng(seed);
            let mut d = data(&mut r, true);
            at_the_limits(&mut r, &mut d, v);
            for x in d
                .tables
                .iter_mut()
                .flat_map(|t| &mut t.columns)
                .flat_map(|c| &mut c.values)
            {
                if let CellValue::DateTime(x) = x {
                    *x = x.floor();
                }
            }
            if m % 2 == 0 {
                // (what keeps every visual on the rows)
                d.calc = false;
                d.roles.clear();
                d.secured_both = false;
            }
            one_spelling(&mut d);
            let mut typed = Typed::of(&mut r, format!("same_{}_{seed}", std::process::id()));
            typed.most = 1_000_000;
            let mut p = Pair::new(v, typed.clone(), &d);
            if aggregated && !summarize(&mut p, &d) {
                typed.drop(v, &d);
                continue;
            }
            let size = size(&d);
            let mut r = Draw::of(r, &d);
            for k in 0..PER_MODEL {
                let q = next(&mut r, k).respelt(false);
                let secured = !d.roles.is_empty() && k % 3 != 0;
                p.view(&d, secured);
                (p.dq.direct_query.joined, p.dq.direct_query.sent) = (k % 2 == 1, k % 4 > 1);
                // (the first question of a connection sets it up, and reads the list of the tables)
                if k == 0 {
                    told(&mut p, &q, true);
                }
                let old = told(&mut p, &q, false);
                let new = told(&mut p, &q, true);
                let hit = |t: &Told| {
                    let answer = t.answer.as_ref();
                    answer.is_ok_and(|v| v["aggregations"]["hit"] == true)
                };
                hits += u64::from(hit(&new));
                for t in [&old, &new].into_iter().filter(|t| !t.again().is_empty()) {
                    again.push(format!("seed {seed} number {k}: {}\n  {:?}", q.what(), t.again()));
                }
                if let Some(why) = apart_of(&q, &old.answer, &new.answer, size) {
                    wrong.push(format!("seed {seed} number {k}: {}\n  {why}", q.what()));
                }
                if aggregated {
                    let want = q.answer(&mut p.imported);
                    // (under a role the source sends the rows it keeps alone: a text is spelt as in the first of those)
                    let alike = |a: &Answer| match a {
                        Ok(v) if secured => Ok(spelt(v)),
                        a => a.clone(),
                    };
                    if let Some(why) = apart_of(&q, &alike(&want), &alike(&new.answer), size) {
                        wrong.push(format!("seed {seed} number {k}, imported: {}\n  {why}", q.what()));
                    }
                }
                let of = by
                    .entry(format!("{} then {}", way(&old.answer), way(&new.answer)))
                    .or_default();
                for (i, x) in [&old, &new].into_iter().enumerate() {
                    for sum in [&mut asked[i], &mut of[i]] {
                        sum.statements += x.load.statements;
                        sum.rows += x.load.rows;
                    }
                }
                let (a, b) = (old.load, new.load);
                if b.statements > a.statements || b.rows > a.rows {
                    more.push(format!(
                        "seed {seed} number {k}: {}\n  judge {a:?} {}\n    {}\n  plan {b:?} {}\n    {}",
                        q.what(),
                        way(&old.answer),
                        old.statements.join("\n    "),
                        way(&new.answer),
                        new.statements.join("\n    "),
                    ));
                } else if a != b {
                    fewer += 1;
                }
            }
            typed.drop(v, &d);
        }
        println!(
            "{}: judge {:?}, plan {:?}, less for {fewer} questions, more for {}, {} describe a table twice, \
             {hits} from aggregations; {by:#?}",
            v.connector,
            asked[0],
            asked[1],
            more.len(),
            again.len(),
        );
        let most = var("BICRAFT_FUZZ_FAILURES", 3) as usize;
        let shown = |of: &[String]| of.iter().take(most).cloned().collect::<Vec<_>>().join("\n\n");
        if std::env::var("BICRAFT_FUZZ_FAILURES").is_ok() {
            println!("asks more:\n{}", shown(&more));
        }
        assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), shown(&wrong));
        assert!(
            again.is_empty(),
            "{} describe a table twice:\n{}",
            again.len(),
            shown(&again)
        );
        if let Some(most) = bound {
            let within = |n: u64, most: u64| n * 20 <= most * 21;
            let plan = asked[1];
            assert!(
                within(plan.statements, most.statements) && within(plan.rows, most.rows),
                "{plan:?} asked, {most:?} when the test was written"
            );
        }
        assert!(!aggregated || hits > 0);
    }
}

/// Adds to the session over the source the tables that summarize its sales, imported from there.
fn summarize(p: &mut Pair<'_>, d: &Data) -> bool {
    let these: Vec<_> = AGGREGATIONS.iter().filter(|a| MOST.contains(&a.0)).collect();
    let mut all = d.clone();
    for (name, _, keys, ..) in &these {
        let Some(t) = summary(d, name, keys) else {
            return false;
        };
        all.tables.push(t);
    }
    p.v.write(&p.typed, &all);
    // (beside the source and beside its tables imported: a summary that is related to an imported table gives it a blank member for
    // the keys that it does not hold, which the sales themselves, of another source, do not)
    for (s, live) in [(&mut p.dq, true), (&mut p.imported, false)] {
        for (t, (name, _, keys, _, related)) in all.tables.iter().skip(d.tables.len()).zip(&these) {
            let query = p.v.query("public", name);
            run(
                s,
                "table.add",
                json!({"name": name, "partition": {"source_type": "m", "expression": query}}),
            );
            for c in &t.columns {
                run(
                    s,
                    "column.add",
                    json!({"table": name, "name": c.name, "data_type": c.ty, "source_column": c.name}),
                );
            }
            let ends = [("Date", "Cal[Date]"), ("Prod", "Prod[Id]")];
            for (c, to) in ends.into_iter().filter(|(c, _)| *related && keys.contains(c)) {
                let mut ends = json!({"from": format!("{name}[{c}]"), "to": to});
                let (table, _) = to.split_once('[').unwrap();
                if !live && crate::storage_mode::limited("import", p.typed.mode(table)) {
                    ends["from_cardinality"] = json!("many");
                    ends["to_cardinality"] = json!("many");
                    ends["cross_filter"] = json!("single");
                }
                run(s, "relationship.add", ends);
            }
        }
        if live {
            map_aggregations(s, MOST);
        }
        run(s, "model.refresh", json!({"allow_connectors": [p.v.connector]}));
    }
    true
}

fn any(r: &mut Draw, k: u64) -> Asked {
    match k % 6 {
        0 => Asked::Query(query(r)),
        1 => Asked::Text(own_tables(r)),
        2 => Asked::Visual(list(r)),
        3 => Asked::Visual(visual(r)),
        _ => grouped(r),
    }
}

#[test]
fn the_plan_asks_no_more_of_a_source() {
    asks_no_more(&servers(), (0x1004_0001, 96), None, false, &any);
}

#[test]
fn the_plan_asks_no_more_of_a_fake_source() {
    let most = Load {
        // (of those, a model with calculation groups asks for the groups of each level, where it asked for all the rows, and a query
        // asks how many rows a table has before it chooses its columns)
        statements: 683,
        rows: 26_374,
    };
    asks_no_more(&[Server::fake()], (0x1004_A001, 96), Some(most), false, &any);
}

/// The sales at the source, tables imported beside them that summarize them.
fn beside_aggregations(r: &mut Draw, k: u64) -> Asked {
    match k % 3 {
        0 => Asked::Query(covered_query(r)),
        1 => Asked::Visual(summarized(r)),
        _ => any(r, k / 3),
    }
}

#[test]
fn the_plan_asks_no_more_beside_aggregation_tables() {
    let most = Load {
        statements: 282,
        rows: 5_600,
    };
    asks_no_more(
        &[Server::fake()],
        (0x1004_B001, 60),
        Some(most),
        true,
        &beside_aggregations,
    );
}

/// A model that the nightly run drew (G1486): imported products, none of them, under sales at the source and their summaries. A
/// measure less a constant has a value for the blank product, which the summaries give, of each value of `Paid`.
#[test]
fn a_summary_gives_an_imported_table_its_blank_member() {
    asks_no_more(
        &[Server::fake()],
        (268_742_665, 1),
        None,
        true,
        &beside_aggregations,
    );
}

/// `few_sales`, one of them of `qty` more.
fn sold(qty: i64) -> Few {
    let mut d = few_sales();
    d.row(
        "Sales",
        &[
            ("Date", CellValue::DateTime(44_180.0)),
            ("Prod", CellValue::Int(1)),
            ("Tag", text("w")),
            ("Qty", CellValue::Int(qty)),
        ],
    );
    d
}

/// The visuals of a page describe each table once between them, and the next question describes it again: another program may have
/// changed it.
#[test]
fn a_page_describes_a_table_once_and_the_next_question_again() {
    let fake = Server::fake();
    let source = fake.fake.as_ref().unwrap();
    let whole = crate::SnapshotLimits {
        data_budget_ms: 60_000,
        ..Default::default()
    };
    for plan in [false, true] {
        let mut p = over(&fake, &few_sales().0);
        for fields in [
            ["Prod[Name]", "Sum(Sales[Qty])"],
            ["Prod[Cat]", "Sum(Sales[Amount])"],
        ] {
            let fields: Vec<Value> = fields.map(|f| json!({"role": "Values", "field": f})).into();
            let add = json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
                "fields": fields});
            run(&mut p.dq, "visual.add", add);
        }
        for _ in 0..2 {
            let allow = json!({"allow_connectors": [fake.connector]});
            run(&mut p.dq, "view.set_direct_query", allow);
            fresh(&mut p.dq);
            source.sent();
            let page = || p.dq.snapshot_with(&whole);
            let drawn = asked_of(plan, page);
            drop(drawn);
            let sent = source.sent();
            assert!(
                sent.iter().filter(|(q, _)| q.contains("GROUP BY")).count() >= 2,
                "{sent:#?}"
            );
            for table in ["Sales", "Prod"] {
                let said = format!("SELECT * FROM \"public\".\"{table}\" LIMIT 0");
                let times = sent.iter().filter(|(q, _)| *q == said).count();
                assert_eq!(times, 1, "{table}, plan {plan}: {sent:#?}");
            }
        }
    }
}

/// Somebody else changes the database: what the session read of it stands, whichever engine answers, until the user asks
/// for fresh rows or changes the query or the settings of the source, each of which counts as a refresh.
#[test]
fn a_changed_source_is_read_again_when_asked_or_when_its_settings_change() {
    let fake = Server::fake();
    for plan in [false, true] {
        let mut p = over(&fake, &sold(100).0);
        let sales =
            p.dq.model
                .as_ref()
                .unwrap()
                .tables
                .iter()
                .find(|t| t.name == "Sales")
                .unwrap();
        let (part, query) = (
            sales.partitions[0].name.clone(),
            sales.partitions[0].expression.clone().unwrap(),
        );
        let shown = Asked::Visual(Shown {
            add: json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
                "fields": [{"role": "Values", "field": "Prod[Name]"}, {"role": "Values", "field": "Sum(Sales[Qty])"}]}),
            then: Vec::new(),
            what: "Qty by Name".into(),
        });
        let asked = Asked::Text("EVALUATE ROW(\"q\", SUM(Sales[Qty]))".into());
        // the total of the query, and the first product of the visual
        let read = |s: &mut Session| {
            let one = |q: &Asked, s: &mut Session| asked_of(plan, || q.answer(s)).unwrap();
            (
                one(&asked, s)["results"][0]["rows"][0]["[q]"].clone(),
                one(&shown, s)["rows"][0][1].clone(),
            )
        };
        let set = |e: String| {
            (
                "partition.set",
                json!({"table": "Sales", "partition": part, "expression": e}),
            )
        };
        let acts = [
            ("model.refresh", json!({"allow_connectors": ["postgresql"]})),
            (
                "view.set_direct_query",
                json!({"allow_connectors": ["postgresql"]}),
            ),
            (
                "source.credentials",
                json!({"kind": "postgresql", "server": fake.at, "user": "reader", "password": "fold-pg-s3cret"}),
            ),
            (
                "source.privacy",
                json!({"kind": "postgresql", "source": fake.at, "level": "organizational"}),
            ),
            ("source.firewall", json!({"ignore_privacy_levels": true})),
            set(query.replace("Source = ", "Source =  ")),
            // (the query as it was: what it brought back before is older still)
            set(query.clone()),
        ];
        assert_eq!(read(&mut p.dq), (json!(112), json!(104)), "plan {plan}");
        let mut old = 100;
        for (id, params) in acts {
            let new = old + 1;
            let now = sold(new);
            fake.write(&p.typed, &now.0);
            assert_eq!(
                read(&mut p.dq),
                (json!(12 + old), json!(4 + old)),
                "kept before {id}, plan {plan}"
            );
            run(&mut p.dq, id, params.clone());
            assert_eq!(
                read(&mut p.dq),
                (json!(12 + new), json!(4 + new)),
                "after {id} {params}, plan {plan}"
            );
            old = new;
        }
    }
}

/// The rows of the sales over the source, and the note of when they were read.
fn sales_of(s: &mut Session, plan: bool) -> Result<(Value, Value), String> {
    let q = json!({"query": "EVALUATE ROW(\"q\", SUM(Sales[Qty]))"});
    let ask = || s.execute("dax.evaluate", &q);
    let v = asked_of(plan, ask)?;
    Ok((
        v["results"][0]["rows"][0]["[q]"].clone(),
        v["direct_query"]["read_at"].clone(),
    ))
}

/// A source that the network fails, before it answers or half way, gives an error and none of its rows; that error is told for a
/// while, then the source is asked again, and nothing else is read again.
#[test]
fn a_source_the_network_failed_is_asked_again() {
    let fake = Server::fake();
    let network = &fake.fake.as_ref().unwrap().network;
    for plan in [false, true] {
        for half_way in [false, true] {
            let mut p = over(&fake, &sold(100).0);
            let shown = |s: &mut Session| {
                let q = json!({"query": "EVALUATE ROW(\"n\", COUNTROWS(Prod))"});
                s.execute("dax.evaluate", &q).unwrap()["results"][0]["rows"][0]["[n]"].clone()
            };
            let products = shown(&mut p.dq);
            match half_way {
                true => network.cut(),
                false => network.stop(),
            }
            let failed = sales_of(&mut p.dq, plan).unwrap_err();
            network.mend();
            let asked = fake.fake.as_ref().unwrap();
            asked.asked();
            // (told again without waiting for the network at each visual of a page)
            assert_eq!(
                sales_of(&mut p.dq, plan).unwrap_err(),
                failed,
                "half way {half_way}"
            );
            assert!(asked.asked().is_empty());
            std::thread::sleep(std::time::Duration::from_millis(1_100));
            assert_eq!(
                sales_of(&mut p.dq, plan).unwrap().0,
                json!(112),
                "half way {half_way}"
            );
            assert_eq!(shown(&mut p.dq), products);
            let again = asked.asked();
            let own = |(q, _): &(String, usize)| q.contains("\"Sales\"");
            assert!(!again.is_empty() && again.iter().all(own), "{again:#?}");
        }
    }
}

/// Rows kept longer than the session lets them be are read again by the next question, and each answer says when its rows were read.
#[test]
fn rows_older_than_the_session_allows_are_read_again() {
    let fake = Server::fake();
    let day = |v: &Value| v.as_str().unwrap_or_default().len() == "2026-12-28T00:00:00Z".len();
    for plan in [false, true] {
        let mut p = over(&fake, &sold(100).0);
        let (sum, read) = sales_of(&mut p.dq, plan).unwrap();
        assert_eq!(sum, json!(112));
        assert!(day(&read), "{read}");
        fake.write(&p.typed, &sold(200).0);
        std::thread::sleep(std::time::Duration::from_millis(1_100));
        // (no age is asked for: until a refresh)
        assert_eq!(sales_of(&mut p.dq, plan).unwrap(), (sum, read));
        let settings = json!({"allow_connectors": ["postgresql"], "max_age_seconds": 1});
        assert_eq!(
            run(&mut p.dq, "view.set_direct_query", settings)["max_age_seconds"],
            1
        );
        assert_eq!(sales_of(&mut p.dq, plan).unwrap().0, json!(212));
        fake.write(&p.typed, &sold(300).0);
        std::thread::sleep(std::time::Duration::from_millis(1_100));
        assert_eq!(sales_of(&mut p.dq, plan).unwrap().0, json!(312), "plan {plan}");
    }
}

/// A page that asks its sources again, and an age the report keeps: each is over by itself for the page's reader or by the next
/// question, the session's own age wins over the report's, and what was only read again is no edit.
#[test]
fn a_page_and_a_report_say_how_fresh_their_live_values_are() {
    let fake = Server::fake();
    let past = || std::thread::sleep(std::time::Duration::from_millis(1_100));
    let mut p = over(&fake, &sold(100).0);
    let s = &mut p.dq;
    if s.report.as_ref().is_none_or(|r| r.pages.is_empty()) {
        run(s, "page.add", json!({"display_name": "Main"}));
    }
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    run(s, "report.live_refresh", json!({"page": page, "seconds": 1}));
    // (nothing was asked yet: nothing is old)
    assert_eq!(s.live_holds(LiveFor::Window), None);
    assert_eq!(sales_of(s, true).unwrap().0, json!(112));
    assert!(!s.live_holds(LiveFor::Window).unwrap().is_zero());
    assert!(!s.renew_live(LiveFor::Window));
    fake.write(&p.typed, &sold(200).0);
    past();
    // a question does not look at the page's interval: the page's reader does
    assert_eq!(sales_of(s, true).unwrap().0, json!(112));
    assert!(!s.renew_live(LiveFor::Question));
    let read = s.revision;
    assert!(s.live_holds(LiveFor::Window).unwrap().is_zero() && s.renew_live(LiveFor::Window));
    assert!(s.revision > read && s.same_edits(read));
    assert_eq!(sales_of(s, true).unwrap().0, json!(212));
    past();
    assert!(s.renew_live(LiveFor::Window) && s.same_edits(read));
    run(s, "report.live_refresh", json!({"page": page, "seconds": 0}));
    assert!(!s.same_edits(read), "an edit");
    assert_eq!(sales_of(s, true).unwrap().0, json!(212));
    past();
    assert_eq!(s.live_holds(LiveFor::Window), None);
    // the report's own age, by the next question
    run(s, "report.live_refresh", json!({"seconds": 1}));
    fake.write(&p.typed, &sold(300).0);
    past();
    assert_eq!(sales_of(s, true).unwrap().0, json!(312));
    let own = json!({"allow_connectors": ["postgresql"], "max_age_seconds": 0});
    assert_eq!(run(s, "view.set_direct_query", own)["max_age_seconds"], 0);
    assert_eq!(sales_of(s, true).unwrap().0, json!(312));
    fake.write(&p.typed, &sold(400).0);
    past();
    assert_eq!(sales_of(s, true).unwrap().0, json!(312));
}

/// A page whose card of Desktop watches a measure asks for it at each of its times, and for everything only once it has changed.
#[test]
fn a_page_is_read_again_when_its_measure_changes() {
    let fake = Server::fake();
    let past = || std::thread::sleep(std::time::Duration::from_millis(1_100));
    let mut p = over(&fake, &sold(100).0);
    let s = &mut p.dq;
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let literal = |t: &str| json!({"expr": {"Literal": {"Value": t}}});
    let of = |measure: serde_json::Value| {
        json!({"pageRefresh": [{"properties": {
            "show": literal("true"), "refreshType": literal("'CDM'"), "checkEvery": literal("'00:00:01'"),
            "measure": {"expr": measure}}}]})
    };
    let source = json!({"SourceRef": {"Entity": "Sales"}});
    let units = json!({"Measure": {"Expression": source, "Property": "Units"}});
    let most = json!({"Aggregation": {"Expression": {"Column": {"Expression": source, "Property": "Qty"}}, "Function": 4}});
    let mut qty = 100;
    for measure in [units, most] {
        let first = &mut s.report.as_mut().unwrap().pages[0];
        first.extra.insert("objects".into(), of(measure));
        assert_eq!(sales_of(s, true).unwrap().0, json!(qty + 12));
        // the first look says what it is
        assert!(s.live_holds(LiveFor::Window).unwrap().is_zero());
        assert!(!s.renew_live(LiveFor::Window));
        assert!(!s.live_holds(LiveFor::Window).unwrap().is_zero());
        past();
        let source = fake.fake.as_ref().unwrap();
        source.asked();
        assert!(!s.renew_live(LiveFor::Window), "nothing changed");
        assert!(!source.asked().is_empty(), "the measure is asked");
        sales_of(s, true).unwrap();
        assert!(source.asked().is_empty(), "what was kept stays");
        qty += 100;
        fake.write(&p.typed, &sold(qty).0);
        past();
        assert!(s.live_holds(LiveFor::Window).unwrap().is_zero());
        assert_eq!(sales_of(s, true).unwrap().0, json!(qty - 88));
        let read = s.revision;
        assert!(s.renew_live(LiveFor::Window) && s.same_edits(read));
        assert_eq!(sales_of(s, true).unwrap().0, json!(qty + 12));
        past();
        assert!(!s.renew_live(LiveFor::Window), "it is what it became");
    }
    // told never, by BIcraft's own word
    run(s, "report.live_refresh", json!({"page": page, "seconds": 60}));
    past();
    assert!(!s.renew_live(LiveFor::Window));
}

/// What a source refused to who had not signed in yet is asked again once the sign-in in the browser has ended.
#[test]
fn a_sign_in_that_ends_reads_the_sources_again() {
    let fake = Server::fake();
    let mut p = over(&fake, &sold(100).0);
    assert_eq!(sales_of(&mut p.dq, true).unwrap().0, json!(112));
    fake.write(&p.typed, &sold(200).0);
    p.dq.sign_ins.end_one("https://example.org");
    assert_eq!(p.dq.live_holds(LiveFor::Window), Some(std::time::Duration::ZERO));
    assert_eq!(sales_of(&mut p.dq, true).unwrap().0, json!(212));
    assert_eq!(p.dq.live_holds(LiveFor::Window), None);
}

/// The stock is of a product that the filter leaves at the source: read as a stock of no product, it gave the
/// categories a blank one, which a value that has one everywhere shows.
#[test]
fn a_product_left_at_the_source_makes_no_blank_category() {
    let fake = Server::fake();
    let mut d = Few::new();
    for (key, name) in [("k", "ab"), ("l", "x")] {
        d.row("Cat", &[("Key", text(key)), ("Name", text(name))]);
    }
    for (id, cat, name) in [(1, "k", "b"), (2, "k", "a")] {
        d.row(
            "Prod",
            &[
                ("Id", CellValue::Int(id)),
                ("Cat", text(cat)),
                ("Name", text(name)),
            ],
        );
    }
    d.row(
        "Stock",
        &[("Prod", CellValue::Int(2)), ("Level", CellValue::Int(4))],
    );
    let mut p = over(&fake, &d.0);
    let shown = Shown {
        add: json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
            "fields": [{"role": "Values", "field": "Cat[Name]"}, {"role": "Values", "field": "[Own A]"}]}),
        then: vec![(
            "visual.filter",
            json!({"field": "Prod[Name]", "op": ">", "value": "a"}),
        )],
        what: "1 by category".into(),
    };
    let one = Part::new(Kind::Number, "1", Vec::new());
    let q = Asked::Measured(shown, vec![one]);
    let differs = q.differs(&mut p, (false, false, false, false), 1.0, &mut Seen::default());
    assert_eq!(differs, None);
    let rows = q.answer(&mut p.dq).unwrap()["rows"].clone();
    assert_eq!(rows, json!([["ab", 1], ["x", 1]]));
}

/// The roles' own filters read more rows than the session lets a source send: which rows they keep is not known, and a
/// list of calculation items, which reads no table, was shown all the same, out of its order.
#[test]
fn a_visual_is_refused_while_the_rows_the_roles_keep_are_not_known() {
    let fake = Server::fake();
    let mut d = few_sales();
    d.0.calc = true;
    d.secure(&["Sales[Qty] > 1"]);
    let mut p = over(&fake, &d.0);
    p.view(&d.0, true);
    let list = Asked::Visual(Shown {
        add: json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
            "fields": [{"role": "Values", "field": "Calc[Name]"}]}),
        then: Vec::new(),
        what: "the items".into(),
    });
    let differs = list.differs(&mut p, (false, false, false, false), 1.0, &mut Seen::default());
    assert_eq!(differs, None);
    p.typed.most = 2;
    let few = json!({"allow_connectors": ["postgresql"], "max_rows": 2});
    run(&mut p.dq, "view.set_direct_query", few);
    let shown = list.answer(&mut p.dq).unwrap();
    assert_eq!(shown["status"], "error", "{shown}");
    assert!(
        shown["reason"].as_str().unwrap().contains("too many rows"),
        "{shown}"
    );
}

/// A question reads the tables its answer needs: neither those that a filter could only have reached through, nor those of
/// a later part of a `COALESCE` that no cell takes.
#[test]
fn a_question_reads_its_own_tables_alone() {
    let fake = Server::fake();
    let mut p = over(&fake, &few_sales().0);
    for q in [
        "EVALUATE ADDCOLUMNS(VALUES(Sales[Tag]), \"v\", COALESCE(SUM(Sales[Qty]), SUM(Stock[Level])))",
        "EVALUATE ADDCOLUMNS(VALUES(Sales[Tag]), \"v\", IF(SUM(Sales[Qty]) > 0, 1, SUM(Stock[Level])))",
        // the second condition settles nothing
        "EVALUATE ADDCOLUMNS(VALUES(Sales[Tag]), \"v\", IF(SUM(Sales[Qty]) > 0 || SUM(Stock[Level]) > 0, 1))",
        // rows of the sales as a filter of what reads the sales alone, not the products and days they lead to
        "EVALUATE ADDCOLUMNS(VALUES(Sales[Tag]), \"v\", CALCULATE([Units], FILTER(Sales, Sales[Qty] = MAX(Sales[Qty]))))",
        "DEFINE TABLE T = SELECTCOLUMNS(FILTER(Sales, NORM.S.DIST(Sales[Qty], TRUE()) > 0.5), \"q\", Sales[Qty]) EVALUATE T",
    ] {
        let told = told(&mut p, &Asked::Text(q.into()), true);
        assert!(told.answer.is_ok(), "{q}: {:?}", told.answer);
        let own = |s: &String| s.contains("\"Sales\"");
        assert!(told.statements.iter().all(own), "{q}: {:#?}", told.statements);
    }
}

/// Whether the months have a blank one, for a stock of a day that is not in the calendar, matters where a value shows it: the source
/// is asked for the stock then, and not for the sales by month.
#[test]
fn a_blank_member_is_asked_for_where_a_value_shows_it() {
    let fake = Server::fake();
    for lost in [false, true] {
        let mut d = few_sales();
        d.row(
            "Stock",
            &[
                ("Prod", CellValue::Int(1)),
                ("Date", CellValue::DateTime(if lost { 1.0 } else { 44_180.0 })),
                ("Level", CellValue::Int(3)),
            ],
        );
        let mut p = over(&fake, &d.0);
        for (value, asks) in [("SUM(Sales[Qty])", false), ("1", true)] {
            let q = Asked::Text(format!("EVALUATE SUMMARIZECOLUMNS(Cal[Month], \"v\", {value})"));
            let old = told(&mut p, &q, false).answer.unwrap();
            let new = told(&mut p, &q, true);
            let stock = |s: &String| s.contains("\"Stock\"");
            assert_eq!(
                new.statements.iter().any(stock),
                asks,
                "{value}: {:#?}",
                new.statements
            );
            let rows = |v: &Value| v["results"][0]["rows"].as_array().unwrap().clone();
            let new = rows(&new.answer.unwrap());
            assert_eq!(new, rows(&old), "{value}");
            let blank = new.iter().any(|r| r["Cal[Month]"].is_null());
            assert_eq!(blank, asks && lost, "{value}: {new:?}");
        }
    }
}

/// Two products have no information: across a relationship one to one, they give it a blank row, which its values count.
/// The groups of the information alone do not tell.
#[test]
fn a_blank_row_across_a_one_to_one_relationship_is_counted() {
    let fake = Server::fake();
    let mut d = few_sales();
    d.row("Info", &[("Id", CellValue::Int(1)), ("Grade", CellValue::Int(5))]);
    let typed = Typed {
        apart: false,
        ..over(&fake, &d.0).typed
    };
    let mut p = Pair::new(&fake, typed, &d.0);
    let shown = Shown {
        add: json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
            "fields": [{"role": "Values", "field": "[Own A]"}]}),
        then: Vec::new(),
        what: "grades".into(),
    };
    let grades = Part::new(Kind::Number, "COUNTROWS(VALUES(Info[Grade]))", Vec::new());
    let q = Asked::Measured(shown, vec![grades]);
    assert_eq!(
        q.differs(&mut p, (false, false, false, false), 1.0, &mut Seen::default()),
        None
    );
    let rows = q.answer(&mut p.dq).unwrap()["rows"].clone();
    assert_eq!(rows, json!([[2]]));
}
