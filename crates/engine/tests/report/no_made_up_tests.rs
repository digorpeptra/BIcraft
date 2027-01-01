//! No figure in a report that nobody computed: every way a visual has no data (memory, time,
//! cancelled, an error of DAX, a role, a source, a table not loaded, a project without its data, a
//! field that is gone, data not read yet), in every way out the engine makes (`report.render`, PDF,
//! print, a viewer's exports, the snapshot the window and the browser app draw, the HTML page).

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use bicraft_engine::{Session, SnapshotLimits};
use serde_json::{Value, json};

use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// The visuals of the page, without a digit in what names them: type, and fields by role.
const VISUALS: &[(&str, &[(&str, &str)])] = &[
    ("card", &[("Values", "[Total]")]),
    ("cardVisual", &[("Data", "[Total]")]),
    ("multiRowCard", &[("Values", "Shop[Town]"), ("Values", "[Total]")]),
    ("columnChart", &[("Category", "Shop[Town]"), ("Y", "[Total]")]),
    ("lineChart", &[("Category", "Shop[Day]"), ("Y", "[Total]")]),
    ("pieChart", &[("Category", "Shop[Town]"), ("Y", "[Total]")]),
    ("treemap", &[("Group", "Shop[Town]"), ("Values", "[Total]")]),
    (
        "scatterChart",
        &[("Category", "Shop[Town]"), ("X", "[Total]"), ("Y", "[Total]")],
    ),
    ("gauge", &[("Y", "[Total]")]),
    ("kpi", &[("Indicator", "[Total]"), ("TrendLine", "Shop[Day]")]),
    ("tableEx", &[("Values", "Shop[Town]"), ("Values", "[Total]")]),
    ("pivotTable", &[("Rows", "Shop[Town]"), ("Values", "[Total]")]),
    ("slicer", &[("Values", "Shop[Town]")]),
    ("listSlicer", &[("Values", "Shop[Town]")]),
    ("map", &[("Category", "Shop[Town]"), ("Size", "[Total]")]),
    (
        "ganttChart",
        &[
            ("Task", "Shop[Town]"),
            ("StartDate", "Shop[Day]"),
            ("EndDate", "Shop[Day]"),
            ("Progress", "[Total]"),
        ],
    ),
    (
        "decompositionTreeVisual",
        &[("Analyze", "[Total]"), ("ExplainBy", "Shop[Town]")],
    ),
];
const TOTAL: &str = "SUMX(Shop, Shop[Amount])";
const DATA: &str = "#table(type table [Town = text, Day = date, Amount = number], \
    {{\"Lille\", #date(2025, 3, 1), 41}, {\"Nantes\", #date(2025, 4, 1), 43}, {\"Brest\", #date(2025, 5, 1), 47}})";

/// How table Shop has its rows.
enum Load<'a> {
    Now(&'a str),
    /// From its source, at each question (DirectQuery).
    Live(&'a str),
    /// By a refresh nobody made.
    Later(&'a str),
    Never,
}

/// The report over table Shop, loaded by `load`, its measure [Total] being `total`.
fn report(load: Load<'_>, total: &str) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    match load {
        Load::Now(m) => {
            run(&mut s, "table.import", json!({"name": "Shop", "m": m}));
        }
        _ => {
            let partition = match load {
                Load::Live(m) | Load::Later(m) => json!({"source_type": "m", "expression": m}),
                _ => Value::Null,
            };
            let mut p = json!({"name": "Shop"});
            if partition.is_object() {
                p["partition"] = partition;
            }
            run(&mut s, "table.add", p);
            if matches!(load, Load::Live(_)) {
                run(
                    &mut s,
                    "table.set_storage_mode",
                    json!({"table": "Shop", "mode": "directQuery"}),
                );
            }
            for (c, t) in [("Town", "string"), ("Day", "dateTime"), ("Amount", "double")] {
                run(
                    &mut s,
                    "column.add",
                    json!({"table": "Shop", "name": c, "data_type": t}),
                );
            }
        }
    }
    run(
        &mut s,
        "measure.add",
        json!({"table": "Shop", "name": "Total", "expression": total}),
    );
    run(&mut s, "report.new", json!({}));
    run(
        &mut s,
        "page.add",
        json!({"display_name": "Main", "width": 1280, "height": 720}),
    );
    run(&mut s, "page.remove", json!({"page": "Page 1"}));
    for (i, (ty, fields)) in VISUALS.iter().enumerate() {
        let fields: Vec<Value> = fields
            .iter()
            .map(|(r, f)| json!({"role": r, "field": f}))
            .collect();
        run(
            &mut s,
            "visual.add",
            json!({"page": "Main", "visual_type": ty, "x": i % 5 * 250, "y": i / 5 * 175, "width": 245, "height": 170, "fields": fields}),
        );
    }
    s
}

/// An infinite value is written, in the total too, as Power BI Desktop 2.161.851.0 writes it (2026-12-29, G1086): it was
/// a blank, and the total of the column 0.
#[test]
fn an_infinite_value_is_neither_a_blank_nor_a_zero() {
    let mut s = report(
        Load::Now(DATA),
        "SUM(Shop[Amount]) / IF(MAX(Shop[Town]) = \"Nantes\", 0, -1)",
    );
    let snap = s.snapshot();
    let page = &snap["report"]["pages"][0];
    let of = |ty: &str| {
        let v = page["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["type"] == ty);
        v.unwrap_or_else(|| panic!("{ty}"))["data"].clone()
    };
    assert_eq!(of("card")["rows"], json!([["Infinity"]]));
    let table = of("tableEx");
    assert_eq!(
        table["rows"],
        json!([["Brest", -47], ["Lille", -41], ["Nantes", "Infinity"]])
    );
    assert_eq!(table["totals"], json!([null, "Infinity"]));
    // an exported file has it too
    let dir = TempDir::new("infinite");
    let to = dir.join("t.csv");
    let v = page["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["type"] == "tableEx");
    run(
        &mut s,
        "visual.export_data",
        json!({"page": "Main", "visual": v.unwrap()["name"], "out": to}),
    );
    let csv = std::fs::read_to_string(to).unwrap();
    assert!(csv.contains("Nantes,Infinity"), "{csv}");
}

struct Case {
    name: &'static str,
    s: Session,
    limits: SnapshotLimits,
    /// The budget and the pause only show through a snapshot.
    snapshot_only: bool,
    _dir: Option<TempDir>,
}

fn cases() -> Vec<Case> {
    let case = |name, s| Case {
        name,
        s,
        limits: SnapshotLimits::default(),
        snapshot_only: false,
        _dir: None,
    };
    let mut out = Vec::new();
    let mut s = report(Load::Now(DATA), TOTAL);
    run(&mut s, "dax.memory", json!({"query_budget": 1}));
    out.push(case("memory", s));
    let mut c = case(
        "time",
        report(
            Load::Now(DATA),
            "SUMX(GENERATESERIES(1, 100000), VAR a = [Value] RETURN SUMX(GENERATESERIES(1, 100000), MOD([Value] * a, 7)))",
        ),
    );
    c.limits.data_budget_ms = 300;
    c.snapshot_only = true;
    out.push(c);
    let mut s = report(Load::Now(DATA), TOTAL);
    s.set_cancel(Some(Arc::new(AtomicBool::new(true))));
    out.push(case("cancelled", s));
    out.push(case(
        "error of DAX",
        report(Load::Now(DATA), "ERROR(\"the till is shut\")"),
    ));
    let mut s = report(Load::Now(DATA), TOTAL);
    run(&mut s, "role.add", json!({"name": "Broken"}));
    run(
        &mut s,
        "role.set_filter",
        json!({"role": "Broken", "table": "Shop", "filter_expression": "VALUE([Town]) > 0"}),
    );
    run(
        &mut s,
        "view.interact",
        json!({"action": "view_as", "roles": ["Broken"], "user": null}),
    );
    out.push(case("role that fails", s));
    let mut s = report(Load::Now(DATA), TOTAL);
    run(&mut s, "role.add", json!({"name": "Hides"}));
    run(
        &mut s,
        "role.set_permission",
        json!({"role": "Hides", "table": "Shop", "metadata_permission": "none"}),
    );
    run(
        &mut s,
        "view.interact",
        json!({"action": "view_as", "roles": ["Hides"], "user": null}),
    );
    out.push(case("role that hides", s));
    let sql = "let Source = Sql.Database(\"db.invalid\", \"shop\"), \
               t = Source{[Schema=\"dbo\",Item=\"Shop\"]}[Data] in t";
    out.push(case(
        "source not asked",
        report(Load::Live(sql), "COUNTROWS(Shop)"),
    ));
    let csv = "Csv.Document(File.Contents(\"/nowhere/shop.csv\"), [Delimiter=\",\"])";
    out.push(case("source not found", report(Load::Later(csv), TOTAL)));
    out.push(case("table not loaded", report(Load::Never, TOTAL)));
    let mut s = report(Load::Now(DATA), TOTAL);
    let dir = TempDir::new("no-made-up");
    run(
        &mut s,
        "project.new",
        json!({"dir": dir.path(), "name": "Shop", "format": "tmsl"}),
    );
    let mut s = report(Load::Never, TOTAL);
    let d = dir.path().join("p");
    std::fs::create_dir_all(&d).unwrap();
    run(
        &mut s,
        "project.new",
        json!({"dir": d, "name": "Shop", "format": "tmsl"}),
    );
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": d.join("Shop.pbip")}));
    let mut c = case("project without data", s);
    c._dir = Some(dir);
    out.push(c);
    let mut s = report(Load::Now(DATA), TOTAL);
    run(&mut s, "measure.remove", json!({"name": "Total"}));
    run(
        &mut s,
        "column.remove",
        json!({"table": "Shop", "name": "Town", "force": true}),
    );
    out.push(case("field gone", s));
    let mut c = case("not read yet", report(Load::Now(DATA), TOTAL));
    c.limits.data_budget_ms = 0;
    c.snapshot_only = true;
    out.push(c);
    let mut s = report(Load::Now(DATA), TOTAL);
    run(&mut s, "report.pause_visuals", json!({}));
    out.push(case("paused", s));
    out
}

/// The digits of a drawing that no answer of the engine holds: there are none in the names, and no
/// value was answered.
fn figures(texts: &str) -> bool {
    texts.chars().any(|c| c.is_ascii_digit())
}

fn states(cause: &str) -> &'static [&'static str] {
    match cause {
        "table not loaded" | "project without data" | "source not found" => &["no_data"],
        "not read yet" | "paused" | "cancelled" => &["pending"],
        // the one that takes the time, then those there was none left for
        "time" => &["error", "pending"],
        // (a name nobody answers for is looked for some seconds on Windows, which leaves no time for the last visuals)
        "source not asked" => &["error", "pending"],
        _ => &["error"],
    }
}

fn joined<'a>(l: impl Iterator<Item = &'a str>) -> String {
    l.collect::<Vec<_>>().join(" ")
}

/// The gate gives each visual a minute (docs/dev/checks.md, "Tests on a busy machine"): the one whose time runs out
/// here has the five seconds that users have, so
/// the test runs in a process of its own, which reads that limit once.
#[test]
fn no_way_out_shows_a_figure_nobody_computed() {
    const LIMIT: &str = "BICRAFT_VISUAL_SECONDS";
    if bicraft_env::var(LIMIT).is_ok_and(|v| v == "5") {
        return no_way_out();
    }
    let path = concat!(module_path!(), "::no_way_out_shows_a_figure_nobody_computed");
    let name = path.split_once("::").map_or(path, |(_, n)| n);
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env(LIMIT, "5")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && said.contains("1 passed"), "{said}");
}

fn no_way_out() {
    let mut errors: Vec<String> = Vec::new();
    let mut tops: Vec<String> = Vec::new();
    let mut table = String::new();
    let fonts = bicraft_render::FontBook::bundled_only();
    for mut c in cases() {
        let want = states(c.name);
        let snap = c.s.snapshot_with(&c.limits);
        let visuals = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
        // (a slicer reads no measure: its towns are there when the measure is not)
        let there: Vec<&str> = visuals
            .iter()
            .filter(|v| v["data"]["status"] == "ok")
            .map(|v| v["type"].as_str().unwrap())
            .collect();
        assert!(
            there.iter().all(|t| t.ends_with("licer")),
            "{}: {there:?}",
            c.name
        );
        let lack = VISUALS.len() - there.len();
        let mut row = format!("| {} |", c.name);
        let mut said = |way: &str, texts: Option<String>, statuses: Vec<String>| {
            let mut odd: Vec<&String> = statuses.iter().filter(|s| !want.contains(&s.as_str())).collect();
            if odd.len() == there.len() {
                odd.retain(|s| *s != "drawn");
            }
            let shown = texts.as_deref().is_some_and(figures);
            row.push_str(match (shown, odd.is_empty()) {
                (true, _) => " figures |",
                (_, true) => " why |",
                _ => " other |",
            });
            if shown || !odd.is_empty() {
                errors.push(format!(
                    "{}, {way}: {odd:?} {}",
                    c.name,
                    texts.unwrap_or_default()
                ));
            }
        };
        // the window and the browser app draw the snapshot, the HTML page too
        let opts = bicraft_render::RenderOptions {
            system_fonts: false,
            text_dump: true,
            hits: true,
            ..Default::default()
        };
        let none = std::collections::HashMap::<String, Vec<u8>>::new();
        let img = bicraft_render::render_page(&snap, 0, &none, &fonts, &opts).unwrap();
        let tips = img.hits.iter().flat_map(|h| h.tip.iter().map(|t| t.1.as_str()));
        said(
            "window",
            Some(joined(img.texts.iter().map(|t| t.text.as_str()).chain(tips))),
            img.visuals.iter().map(|v| v.status.to_string()).collect(),
        );
        if let Some(drawn) = crate::viewer_page::draw_with_node(&json!([{"snapshot": snap}])) {
            let page = drawn[0][0].as_object().unwrap();
            let texts = page.values().flat_map(|v| v.as_array().into_iter().flatten());
            said(
                "HTML page",
                Some(joined(texts.filter_map(|t| t["text"].as_str()))),
                Vec::new(),
            );
        }
        if c.snapshot_only {
            table.push_str(&row);
            table.push('\n');
            continue;
        }
        let mut top = |way: &str, r: &Value| {
            let first = r.as_object().and_then(|o| o.iter().next());
            let n = first
                .filter(|f| f.0 == "visuals_not_shown")
                .and_then(|f| f.1.as_u64());
            let warned = r["warnings"][0].as_str().unwrap_or_default().to_string();
            if n != Some(lack as u64) || !warned.contains("show no value") {
                tops.push(format!("{}, {way}: {n:?} {warned}", c.name));
            }
        };
        let statuses = |r: &Value| -> Vec<String> {
            let l = r["pages"][0]["visuals"].as_array().unwrap();
            l.iter()
                .map(|v| v["status"].as_str().unwrap().to_string())
                .collect()
        };
        // a command stopped by its caller draws nothing at all, and always says so
        let stopped = |e: String| assert!(e.contains(bicraft_engine::CANCELLED), "{}: {e}", c.name);
        let ask = json!({"page": "Main", "system_fonts": false, "text_dump": true});
        match c.s.execute("report.render", &ask) {
            Err(e) => stopped(e),
            Ok(r) => {
                assert_ne!(c.name, "cancelled", "{r}");
                let texts = r["pages"][0]["texts"].as_array().unwrap();
                said(
                    "report.render",
                    Some(joined(texts.iter().filter_map(|t| t["t"].as_str()))),
                    statuses(&r),
                );
                top("report.render", &r);
            }
        }
        let out = TempDir::new("no-made-up-out");
        for id in ["report.export_pdf", "report.print"] {
            let path = out.path().join(format!("{id}.pdf"));
            let mut p = json!({"out": path});
            if id == "report.print" {
                p["dry_run"] = json!(true);
            }
            match c.s.execute(id, &p) {
                Err(e) => stopped(e),
                Ok(r) => {
                    assert_ne!(c.name, "cancelled", "{id}: {r}");
                    let pdf = bicraft_render::pdf_read::inspect(&std::fs::read(&path).unwrap()).unwrap();
                    said(
                        id,
                        Some(joined(pdf.pages.iter().map(|p| p.text.as_str()))),
                        statuses(&r),
                    );
                    top(id, &r);
                }
            }
        }
        // a reader's own view: the window's exports on a server, a frame's, the page's
        let view = c.s.interactions.clone();
        for (id, p) in [
            ("report.export_pdf", json!({})),
            (
                "report.render",
                json!({"page": "Main", "system_fonts": false, "text_dump": true}),
            ),
        ] {
            match c.s.export_view(&view, id, &p) {
                Err(e) => stopped(e),
                Ok(e) => {
                    assert_ne!(c.name, "cancelled", "a view's {id}");
                    let texts = if id == "report.render" {
                        joined(
                            e.result["pages"][0]["texts"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .filter_map(|t| t["t"].as_str()),
                        )
                    } else {
                        let pdf = bicraft_render::pdf_read::inspect(&e.bytes).unwrap();
                        joined(pdf.pages.iter().map(|p| p.text.as_str()))
                    };
                    said(&format!("a view's {id}"), Some(texts), statuses(&e.result));
                    top(&format!("a view's {id}"), &e.result);
                }
            }
        }
        table.push_str(&row);
        table.push('\n');
    }
    println!("{table}");
    errors.append(&mut tops);
    assert!(errors.is_empty(), "{} errors: {errors:#?}", errors.len());
}

/// A refresh that loads nothing is why there are still no data, and a file that is gone is said, without its
/// path: who reads the report may not know it.
#[test]
fn a_visual_without_data_says_that_the_refresh_failed() {
    let dir = TempDir::new("no-data-refresh");
    let (gone, bad) = (dir.path().join("gone.csv"), dir.path().join("bad.json"));
    std::fs::write(&bad, "the till is shut").unwrap();
    let of = |s: &Session| s.snapshot()["report"]["pages"][0]["visuals"][0]["data"]["cause"].clone();
    for (expression, cause) in [
        (
            format!("Csv.Document(File.Contents({gone:?}), [Delimiter=\",\"])"),
            "refresh_file",
        ),
        (format!("Json.Document(File.Contents({bad:?}))"), "refresh_failed"),
    ] {
        let mut s = report(Load::Later(&expression), TOTAL);
        let d = dir.path().join(cause);
        std::fs::create_dir_all(&d).unwrap();
        run(
            &mut s,
            "project.new",
            json!({"dir": d, "name": "Shop", "format": "tmsl"}),
        );
        assert_ne!(of(&s), json!(cause));
        let before = s.revision;
        let ask = json!({"data_root": dir.path()});
        let e = s.execute("model.refresh", &ask).unwrap_err();
        assert!(e.contains("nothing was refreshed"), "{e}");
        assert_eq!(of(&s), json!(cause), "{e}");
        // (what is on screen is drawn again)
        assert_ne!(s.revision, before);
    }
}
