//! Macros (docs/macros.md): what is recorded on one report is played on a report of another model,
//! in one undo step, and undone the file is the one there was, byte for byte. The macros given with
//! BIcraft are recorded here ([`the_given_macros_are_the_ones_recorded`]).

use std::collections::BTreeMap;
use std::path::Path;

use bicraft_engine::{COMMANDS, READ_ONLY_COMMANDS, ServerConfig, Session};
use serde_json::{Value, json};

use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn fails(s: &mut Session, id: &str, p: Value) -> String {
    match s.execute(id, &p) {
        Err(e) => e,
        Ok(v) => panic!("{id} {p} was done: {v}"),
    }
}

fn session(dir: &Path) -> Session {
    let mut s = Session::new();
    s.set_kept_folder(dir.join("kept"));
    s
}

fn page(s: &Session, i: usize) -> String {
    s.report.as_ref().unwrap().pages[i].name.clone()
}

fn add_visual(s: &mut Session, page: &str, kind: &str, fields: Value) -> String {
    let v = run(
        s,
        "visual.add",
        json!({"page": page, "visual_type": kind, "x": 10, "y": 10, "width": 300, "height": 200, "fields": fields}),
    );
    let r = s.report.as_ref().unwrap();
    let p = r.pages.iter().find(|p| p.name == page).unwrap();
    assert!(v.is_object());
    p.visuals.last().unwrap().name.clone()
}

/// The report the macros are recorded on: `Sales` with an amount and a day.
fn shop(dir: &Path) -> Session {
    let mut s = session(dir);
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let csv = "Day,Product,Amount,Quantity\n2024-01-05,A,10.5,1\n2024-02-05,B,20,2\n";
    run(&mut s, "table.import", json!({"name": "Sales", "csv": csv}));
    for t in ["Dim Product", "Dim Store"] {
        run(
            &mut s,
            "table.import",
            json!({"name": t, "csv": "Code,Label\nA,x\n"}),
        );
    }
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Revenue", "expression": "SUM(Sales[Amount])"}),
    );
    run(&mut s, "report.new", json!({}));
    let p = page(&s, 0);
    let table =
        json!([{"role": "Values", "field": "Sales[Product]"}, {"role": "Values", "field": "[Revenue]"}]);
    add_visual(&mut s, &p, "tableEx", table.clone());
    add_visual(&mut s, &p, "tableEx", table);
    let chart = json!([{"role": "Category", "field": "Sales[Product]"}, {"role": "Y", "field": "[Revenue]"}]);
    add_visual(&mut s, &p, "clusteredColumnChart", chart);
    s
}

/// Another report, of another model, saved as a project.
fn clinic(dir: &Path) -> Session {
    let mut s = session(dir);
    run(&mut s, "model.new", json!({"name": "Clinic"}));
    let csv = "Seen on,Ward,Cost,Nights\n2024-03-01,North,100,2\n2023-03-01,South,50,1\n";
    run(
        &mut s,
        "table.import",
        json!({"name": "Hospital stays", "csv": csv}),
    );
    for t in ["Dim Ward", "Dim Doctor", "Dim Payer"] {
        run(
            &mut s,
            "table.import",
            json!({"name": t, "csv": "Id,Label\nA,x\n"}),
        );
    }
    run(
        &mut s,
        "measure.add",
        json!({"table": "Hospital stays", "name": "Spend", "expression": "SUM('Hospital stays'[Cost])"}),
    );
    run(&mut s, "report.new", json!({}));
    let p = page(&s, 0);
    let table = json!([{"role": "Values", "field": "'Hospital stays'[Ward]"}, {"role": "Values", "field": "[Spend]"}]);
    for _ in 0..3 {
        add_visual(&mut s, &p, "tableEx", table.clone());
    }
    let chart =
        json!([{"role": "Category", "field": "'Hospital stays'[Ward]"}, {"role": "Y", "field": "[Spend]"}]);
    add_visual(&mut s, &p, "clusteredColumnChart", chart);
    run(&mut s, "page.add", json!({"display_name": "Detail"}));
    run(&mut s, "page.set_active", json!({"page": p}));
    run(
        &mut s,
        "file.save_as",
        json!({"path": dir.join("Clinic.pbip"), "cache": false}),
    );
    s
}

fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, at: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(at).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                let name = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                out.insert(name, std::fs::read(&p).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out.retain(|n, _| !n.starts_with("kept/"));
    out
}

type Act = fn(&mut Session);

fn record(s: &mut Session, name: &str, act: Act) -> Value {
    run(s, "macro.record", json!({}));
    act(s);
    run(s, "macro.stop", json!({"name": name}))
}

fn visuals(s: &Session, kind: &str) -> Vec<String> {
    let p = &s.report.as_ref().unwrap().pages[0];
    p.visuals
        .iter()
        .filter(|v| v.visual_type.as_deref() == Some(kind))
        .map(|v| v.name.clone())
        .collect()
}

fn one_look(s: &mut Session) {
    let p = page(s, 0);
    for v in visuals(s, "tableEx") {
        run(
            s,
            "visual.set_title",
            json!({"page": p, "visual": v, "show": true, "bold": true, "font_size": 12, "color": "#1F3A5F"}),
        );
        run(
            s,
            "visual.format",
            json!({"page": p, "visual": v, "background": {"show": true, "color": "#FFFFFF"},
                   "border": {"show": true, "color": "#C9D3DF", "radius": 6}}),
        );
    }
}

fn five_measures(s: &mut Session) {
    let all = [
        ("Total amount", "SUM ( Sales[Amount] )", "#,0"),
        ("Average amount", "AVERAGE ( Sales[Amount] )", "#,0.00"),
        (
            "Share of the total",
            "DIVIDE ( [Total amount], CALCULATE ( [Total amount], ALLSELECTED ( Sales ) ) )",
            "0.0%",
        ),
        (
            "Amount since January",
            "TOTALYTD ( [Total amount], Sales[Day] )",
            "#,0",
        ),
        (
            "Change on last year",
            "VAR LastYear = CALCULATE ( [Total amount], SAMEPERIODLASTYEAR ( Sales[Day] ) ) RETURN DIVIDE ( [Total amount] - LastYear, LastYear )",
            "+0.0%;-0.0%;0.0%",
        ),
    ];
    for (name, dax, format) in all {
        run(
            s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": dax, "format_string": format}),
        );
    }
}

fn house_pages(s: &mut Session) {
    run(
        s,
        "theme.set_colors",
        json!({"data_colors": ["#1F3A5F", "#2F7F79", "#B4632A", "#7A5195", "#5B6B7B", "#A23B52"],
               "foreground": "#1B2430", "background": "#FFFFFF", "table_accent": "#1F3A5F"}),
    );
    for (name, title) in [
        ("Cover", "What this report answers"),
        ("Notes", "Where the figures come from"),
    ] {
        run(s, "page.add", json!({"display_name": name}));
        let new = s.report.as_ref().unwrap().pages.last().unwrap().name.clone();
        run(
            s,
            "page.format",
            json!({"page": new, "background_color": "#F4F6F9", "background_transparency": 0}),
        );
        run(
            s,
            "textbox.add",
            json!({"page": new, "x": 60, "y": 60, "width": 900, "height": 90, "text": title}),
        );
    }
}

/// The macros given with BIcraft, recorded as a user would. `BICRAFT_WRITE_MACROS=1` writes them.
#[test]
fn the_given_macros_are_the_ones_recorded() {
    let given: [(&str, &str, &str, Act); 3] = [
        (
            "one-look-for-tables",
            "One look for tables",
            "Gives every table of the page the same title, background and border",
            one_look,
        ),
        (
            "five-measures",
            "Five measures",
            "Adds a total, an average, a share, a total since January and a change on last year for one column",
            five_measures,
        ),
        (
            "house-pages",
            "House pages",
            "Sets the report's colours and adds a cover and a page of notes",
            house_pages,
        ),
    ];
    let tmp = TempDir::new("engine-macros-given");
    for (file, name, what, act) in given {
        let mut s = shop(tmp.path());
        run(&mut s, "macro.record", json!({}));
        act(&mut s);
        let m = run(&mut s, "macro.stop", json!({}));
        assert_eq!(m["left_out"], json!([]), "{name}");
        let m = run(
            &mut s,
            "macro.edit",
            json!({"macro": m["macro"], "new_name": name, "description": what}),
        );
        let text = format!("{}\n", serde_json::to_string_pretty(&m["macro"]).unwrap());
        let path = format!("{}/src/macros/{file}.json", crate::ENGINE);
        if bicraft_env::var("BICRAFT_WRITE_MACROS").is_ok() {
            std::fs::write(&path, &text).unwrap();
        }
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            text,
            "{path} is another recording"
        );
    }
}

/// The answers of the clinic for what the shop called otherwise.
fn answers(m: &Value) -> Value {
    let mut out = serde_json::Map::new();
    for a in m["ask"].as_array().unwrap() {
        let here = match a["default"].as_str().unwrap() {
            "Sales" => "Hospital stays",
            "Sales[Amount]" => "'Hospital stays'[Cost]",
            "Sales[Quantity]" => "Hospital stays[Nights]",
            "Sales[Day]" => "'Hospital stays'[Seen on]",
            "Sales[Product]" => "'Hospital stays'[Ward]",
            "[Revenue]" => "[Spend]",
            other => panic!("a question about {other}"),
        };
        out.insert(a["id"].as_str().unwrap().into(), json!(here));
    }
    Value::Object(out)
}

/// The ten jobs of the lot: recorded on the shop, played on the clinic, undone in one step.
#[test]
fn ten_jobs_are_played_on_another_model_and_undone_whole() {
    let jobs: [(&str, Act); 10] = [
        ("tables", one_look),
        ("measures", five_measures),
        ("pages", house_pages),
        ("title of a visual", |s| {
            let (p, v) = (page(s, 0), visuals(s, "clusteredColumnChart")[0].clone());
            run(
                s,
                "visual.set_title",
                json!({"page": p, "visual": v, "title": "Hello"}),
            );
            run(
                s,
                "visual.format",
                json!({"page": p, "visual": v, "header": false}),
            );
        }),
        ("dimension tables", |s| {
            for t in ["Dim Product", "Dim Store"] {
                run(
                    s,
                    "table.set",
                    json!({"name": t, "description": "A list to choose from"}),
                );
            }
        }),
        ("columns hidden", |s| {
            for t in ["Dim Product", "Dim Store"] {
                run(
                    s,
                    "column.set",
                    json!({"table": t, "name": "Label", "display_folder": "Names"}),
                );
            }
        }),
        ("a new chart", |s| {
            let p = page(s, 0);
            let fields = json!([{"role": "Category", "field": "Sales[Product]"},
                                {"role": "Y", "field": "Sum(Sales[Quantity])"}]);
            let v = add_visual(s, &p, "lineChart", fields);
            run(
                s,
                "visual.set_title",
                json!({"page": p, "visual": v, "title": "By place"}),
            );
            run(
                s,
                "visual.set_position",
                json!({"page": p, "visual": v, "x": 600, "y": 300}),
            );
        }),
        ("a measure's format", |s| {
            run(
                s,
                "measure.set",
                json!({"name": "Revenue", "table": "Sales", "format_string": "#,0.0"}),
            );
        }),
        ("page backgrounds", |s| {
            let p = page(s, 0);
            run(
                s,
                "page.format",
                json!({"page": p, "background_color": "#FAFAFA"}),
            );
            run(
                s,
                "page.set_display_option",
                json!({"page": p, "display_option": "FitToWidth"}),
            );
        }),
        ("filter and hierarchy", |s| {
            let p = page(s, 0);
            run(
                s,
                "page.filter",
                json!({"page": p, "field": "Sales[Quantity]", "op": ">", "value": 0}),
            );
            run(s, "calculation_group.add", json!({"name": "Shown as"}));
            run(
                s,
                "calculation_item.add",
                json!({"group": "Shown as", "name": "Doubled", "expression": "2 * SELECTEDMEASURE()"}),
            );
        }),
    ];
    let tmp = TempDir::new("engine-macros-ten");
    let to = tmp.path().join("clinic");
    std::fs::create_dir_all(&to).unwrap();
    let mut there = clinic(&to);
    let before = files(&to);
    assert!(before.len() > 5);
    let shown = page(&there, 0);
    let chart = visuals(&there, "clusteredColumnChart")[0].clone();
    for (name, act) in jobs {
        there = session(&to);
        run(&mut there, "file.open", json!({"path": to.join("Clinic.pbip")}));
        let mut here = shop(&tmp.path().join(name.replace(' ', "-")));
        let m = record(&mut here, name, act);
        assert_eq!(m["left_out"], json!([]), "{name}");
        let play = json!({"macro": m["macro"], "page": shown, "visuals": [chart], "values": answers(&m)});
        let revision = there.revision;
        let told = run(&mut there, "macro.check", play.clone());
        assert_eq!(told["applies"], json!(true), "{name}: {told:#}");
        assert!(told["change_count"].as_u64().unwrap() > 0, "{name}: {told:#}");
        assert_eq!(there.revision, revision, "{name}: a check changes nothing");
        assert!(!there.dirty && !there.report_dirty, "{name}");
        let done = run(&mut there, "macro.run", play);
        assert_eq!(done["ran"], told["ran"], "{name}: what was told is what was done");
        run(&mut there, "file.save", json!({"backup": false}));
        assert_ne!(files(&to), before, "{name} changed nothing: {done:#}");
        let undone = run(&mut there, "edit.undo", json!({}));
        assert_eq!(undone["undone"][0]["label"], json!(format!("Macro: {name}")));
        assert_eq!(undone["can_undo"], json!(false), "{name}: one step");
        run(&mut there, "file.save", json!({"backup": false}));
        let after = files(&to);
        for (file, bytes) in &before {
            assert!(
                after.get(file) == Some(bytes),
                "{name}: {file} is not what it was"
            );
        }
        assert_eq!(after.len(), before.len(), "{name}: {:?}", after.keys());
    }
}

#[test]
fn the_same_change_of_several_visuals_is_one_step_on_each() {
    let tmp = TempDir::new("engine-macros-each");
    let mut s = shop(tmp.path());
    let m = record(&mut s, "Look", one_look);
    let steps = m["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 2, "{m:#}");
    let each = json!({"object": "visual", "which": "each", "page": "current", "type": "tableEx"});
    assert!(steps.iter().all(|x| x["target"] == each), "{m:#}");
    // three tables there are three runs of each step
    let dir = tmp.path().join("there");
    std::fs::create_dir_all(&dir).unwrap();
    let mut there = clinic(&dir);
    let done = run(&mut there, "macro.run", json!({"macro": m["macro"]}));
    assert_eq!(done["ran"], json!(6));
    // and the target is changed from the list each step gives
    let wide = json!({"object": "visual", "which": "each", "page": "all"});
    assert!(
        steps[0]["targets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["target"] == wide)
    );
    let m = run(
        &mut s,
        "macro.edit",
        json!({"name": "Look", "step": 1, "target": wide}),
    );
    assert_eq!(m["steps"][0]["target"], wide);
    let again = run(&mut s, "macro.get", json!({"name": "look"}));
    assert_eq!(again["macro"], m["macro"], "it is kept");
}

#[test]
fn what_undo_takes_back_leaves_the_recording() {
    let tmp = TempDir::new("engine-macros-undo");
    let mut s = shop(tmp.path());
    let m = record(&mut s, "Undone", |s| {
        run(s, "page.add", json!({"display_name": "One"}));
        run(s, "page.add", json!({"display_name": "Two"}));
        run(s, "edit.undo", json!({}));
        run(s, "page.add", json!({"display_name": "Three"}));
        run(s, "page.add", json!({"display_name": "Four"}));
        run(s, "edit.undo", json!({}));
        run(s, "edit.redo", json!({}));
        // a batch that fails leaves nothing, one that is done is noted
        let page = |n: &str| ("page.add".to_string(), json!({"display_name": n}));
        let bad = ("page.remove".to_string(), json!({"page": "none"}));
        s.batch_atomic(&[page("Five"), bad]).unwrap_err();
        s.batch_atomic(&[page("Six"), page("Seven")]).unwrap();
        run(s, "edit.undo", json!({}));
    });
    let names: Vec<&str> = m["macro"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["params"]["display_name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["One", "Three", "Four"]);
}

#[test]
fn what_a_macro_cannot_hold_is_said_and_left_out() {
    let tmp = TempDir::new("engine-macros-left-out");
    let mut s = shop(tmp.path());
    let m = record(&mut s, "Some", |s| {
        run(s, "table.add", json!({"name": "Extra"}));
        run(s, "role.add", json!({"name": "Reader"}));
        run(s, "page.add", json!({"display_name": "Kept"}));
        let p = page(s, 0);
        run(s, "button.add", json!({"page": p, "kind": "blank"}));
        let v = s.report.as_ref().unwrap().pages[0]
            .visuals
            .last()
            .unwrap()
            .name
            .clone();
        run(
            s,
            "visual.set_action",
            json!({"page": p, "visual": v, "type": "web_url", "url": "https://example.com"}),
        );
    });
    let out: Vec<&str> = m["left_out"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["command"].as_str().unwrap())
        .collect();
    assert_eq!(out, ["table.add", "role.add", "visual.set_action"]);
    let kept: Vec<&str> = m["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["command"].as_str().unwrap())
        .collect();
    assert_eq!(kept, ["page.add", "button.add"]);
}

#[test]
fn a_step_that_does_not_apply_stops_all_and_is_said() {
    let tmp = TempDir::new("engine-macros-refused");
    let mut s = shop(tmp.path());
    let m = json!({"bicraft_macro": 1, "name": "Half", "steps": [
        {"command": "page.add", "params": {"display_name": "New"}},
        {"command": "measure.remove", "params": {"name": "Not there"}},
        {"command": "visual.set_title", "params": {"title": "x"}, "target": {"object": "visual", "which": "selected"}},
        {"command": "visual.format", "params": {"header": false},
         "target": {"object": "visual", "which": "each", "type": "gauge"}},
    ]});
    let before = (s.model.clone(), s.report.clone(), s.revision);
    let e = fails(&mut s, "macro.run", json!({"macro": m}));
    assert!(e.contains("step 2") && e.contains("nothing was changed"), "{e}");
    assert!(before.0 == s.model && before.1 == s.report, "changed by halves");
    let told = run(&mut s, "macro.check", json!({"macro": m}));
    let ok: Vec<bool> = told["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["ok"].as_bool().unwrap())
        .collect();
    assert_eq!(ok, [true, false, false, true], "{told:#}");
    assert!(told["steps"][3]["note"].is_string(), "{told:#}");
    assert_eq!(told["applies"], json!(false));
    // the two left out, the rest is done
    let done = run(&mut s, "macro.run", json!({"macro": m, "without": [2, 3]}));
    assert_eq!(done["ran"], json!(1));
}

#[test]
fn a_question_without_an_answer_here_is_asked() {
    let tmp = TempDir::new("engine-macros-asked");
    let dir = tmp.path().join("there");
    std::fs::create_dir_all(&dir).unwrap();
    let mut there = clinic(&dir);
    let e = fails(&mut there, "macro.run", json!({"name": "Five measures"}));
    assert!(e.contains("asks for") && e.contains("Sales"), "{e}");
    let told = run(&mut there, "macro.check", json!({"name": "Five measures"}));
    assert_eq!(told["questions"].as_array().unwrap().len(), 3, "{told:#}");
    // the sentences tell names, not places
    let m = run(&mut there, "macro.get", json!({"name": "Five measures"}));
    for s in m["steps"].as_array().unwrap() {
        assert!(!s["sentence"].as_str().unwrap().contains("{{"), "{s:#}");
        assert!(!s["details"].to_string().contains("{{"), "{s:#}");
    }
    let first = m["steps"][0]["sentence"].as_str().unwrap();
    assert!(first.contains("SUM ( Sales[Amount] )"), "{first}");
    let e = fails(
        &mut there,
        "macro.run",
        json!({"name": "Five measures", "values": {"nothing": 1}}),
    );
    assert!(e.contains("asks no `nothing`"), "{e}");
}

/// A recorded text that looks like a place stays the text it was.
#[test]
fn braces_in_a_recorded_text_are_kept() {
    let tmp = TempDir::new("engine-macros-braces");
    let mut s = shop(tmp.path());
    let m = record(&mut s, "Braces", |s| {
        run(s, "page.add", json!({"display_name": "{{a}} {{{b} {{"}));
    });
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "macro.run", json!({"macro": m["macro"]}));
    let pages = &s.report.as_ref().unwrap().pages;
    assert_eq!(pages.last().unwrap().display_name, "{{a}} {{{b} {{");
}

/// A macro is somebody's file: what is not on the closed list, or reaches out of the report, is no
/// macro, wherever it stands.
#[test]
fn a_macro_holds_nothing_that_leaves_the_report() {
    let tmp = TempDir::new("engine-macros-hostile");
    let mut s = shop(tmp.path());
    let step = |command: &str, params: Value| json!({"bicraft_macro": 1, "name": "x", "steps": [{"command": command, "params": params}]});
    for c in COMMANDS {
        let outside = [
            "file.",
            "project.",
            "source.",
            "sources.",
            "query.",
            "partition.",
            "expression.",
            "role.",
            "relationship.",
            "env.",
            "edit.",
            "recovery.",
            "macro.",
            "view.",
            "perf.",
            "tmdl.",
            "template.",
        ];
        if outside.iter().any(|p| c.id.starts_with(p)) || READ_ONLY_COMMANDS.contains(&c.id) {
            let e = fails(&mut s, "macro.run", json!({"macro": step(c.id, json!({}))}));
            assert!(e.contains("a macro cannot hold"), "{}: {e}", c.id);
        }
    }
    let p = page(&s, 0);
    let bad = [
        ("visual.import_custom", json!({"data": "x"})),
        ("model.refresh", json!({})),
        ("image.add", json!({"page": p, "path": "/etc/passwd"})),
        (
            "page.format",
            json!({"page": p, "background_image_path": "a.png"}),
        ),
        ("textbox.add", json!({"page": p, "text": "https://example.com"})),
        (
            "theme.set",
            json!({"theme": {"name": "t", "a": [{"b": "http://example.com/x.png"}]}}),
        ),
        ("page.add", json!({"display_name": "\\\\server\\share"})),
        (
            "visual.set_action",
            json!({"page": p, "visual": "v", "url": "example.com"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "m", "expression": "1", "data_category": "ImageUrl"}),
        ),
        ("page.add", json!({"display_name": "{{unknown}}"})),
        ("page.add", json!({"display_name": "{{open"})),
        ("page.add", json!({"display_name": "{{target}}"})),
    ];
    for (id, params) in bad {
        let m = step(id, params);
        fails(&mut s, "macro.run", json!({"macro": m}));
        fails(&mut s, "macro.save", json!({"macro": m}));
    }
    // an answer is held to it too
    let m = json!({"bicraft_macro": 1, "name": "x", "ask": [{"id": "t", "kind": "text"}],
                   "steps": [{"command": "page.add", "params": {"display_name": "{{t}}"}}]});
    fails(
        &mut s,
        "macro.run",
        json!({"macro": m, "values": {"t": "file://x"}}),
    );
    // sizes
    let many: Vec<Value> = (0..201)
        .map(|_| json!({"command": "page.add", "params": {}}))
        .collect();
    fails(
        &mut s,
        "macro.save",
        json!({"macro": {"bicraft_macro": 1, "name": "x", "steps": many}}),
    );
    fails(
        &mut s,
        "macro.save",
        json!({"macro": step("page.add", json!({"display_name": "x".repeat(1 << 21)}))}),
    );
    assert!(!tmp.path().join("kept/macros").exists(), "nothing was kept");
    // files in the folder: a broken one is said, the others are listed
    let dir = tmp.path().join("kept/macros");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.json"), b"{\"bicraft_macro\": 1").unwrap();
    std::fs::write(dir.join("b.json"), vec![b' '; (1 << 20) + 10]).unwrap();
    std::fs::write(dir.join("c.json"), step("page.add", json!({})).to_string()).unwrap();
    let l = run(&mut s, "macro.list", json!({}));
    assert_eq!(l["unread"].as_array().unwrap().len(), 2, "{l:#}");
    assert_eq!(l["macros"].as_array().unwrap().len(), 4, "{l:#}");
}

/// On a server the macros are the workspace's, and a macro file is read inside it only.
#[test]
fn a_server_keeps_macros_in_its_workspace() {
    let tmp = TempDir::new("engine-macros-server");
    let root = tmp.path().join("root");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(tmp.path().join("out.json"), b"{}").unwrap();
    let mut s = Session::server(ServerConfig::new(&root).unwrap());
    let m = json!({"bicraft_macro": 1, "name": "Con", "steps": [{"command": "page.add", "params": {}}]});
    run(&mut s, "macro.save", json!({"macro": m}));
    assert_eq!(files(&root).len(), 1);
    let e = fails(&mut s, "macro.save", json!({"path": "../out.json"}));
    assert!(e.contains(".."), "{e}");
    let e = fails(&mut s, "macro.save", json!({"macro": m}));
    assert!(e.contains("already"), "{e}");
    let reader = s.reader_check("macro.run", &json!({"name": "Con"}));
    assert!(reader.is_err(), "a reader plays none");
    run(&mut s, "macro.remove", json!({"name": "con"}));
    assert!(files(&root).is_empty());
    fails(&mut s, "macro.remove", json!({"name": "House pages"}));
}

/// The values of a step are changed without recording again; the macro is checked whole, and what the
/// step is run on stays the target's.
#[test]
fn the_values_of_a_step_are_changed() {
    let tmp = TempDir::new("engine-macros-set");
    let mut s = shop(tmp.path());
    let m = record(&mut s, "Title", |s| {
        let (p, v) = (page(s, 0), visuals(s, "clusteredColumnChart")[0].clone());
        run(
            s,
            "visual.set_title",
            json!({"page": p, "visual": v, "title": "Old", "font_size": 12}),
        );
    });
    let values = m["steps"][0]["values"].as_array().unwrap();
    assert!(
        values.contains(&json!({"name": "title", "value": "Old"})),
        "{values:?}"
    );
    let set = |s: &mut Session, set: Value| {
        s.execute("macro.edit", &json!({"name": "Title", "step": 1, "set": set}))
            .map_err(|e| e.to_string())
    };
    set(&mut s, json!({"title": "New", "font_size": null, "bold": true})).unwrap();
    for (wrong, why) in [
        (json!({"visual": "x"}), "run on"),
        (json!({"nothing": 1}), "takes no"),
        (json!({"title": "https://example.com"}), "address"),
        (json!({"title": "{{who}}"}), "who"),
    ] {
        let e = set(&mut s, wrong).unwrap_err();
        assert!(e.contains(why), "{e}");
    }
    let chart = visuals(&s, "clusteredColumnChart")[0].clone();
    run(&mut s, "macro.run", json!({"name": "Title", "visuals": [chart]}));
    let all = &s.report.as_ref().unwrap().pages[0].visuals;
    let v = all.iter().find(|v| v.name == chart).unwrap();
    let text = serde_json::to_string(v).unwrap();
    assert!(text.contains("New") && !text.contains("Old"), "{text}");
}

/// The preview of a step that reads the rows of the file says what the run does.
#[test]
fn a_preview_reads_the_rows_of_the_file() {
    let tmp = TempDir::new("engine-macros-rows");
    let mut s = shop(tmp.path());
    let csv = tmp.path().join("stock.csv");
    std::fs::write(&csv, "Shelf,Boxes\nAbove,10\nBelow,20\n").unwrap();
    let found = run(&mut s, "source.navigate", json!({"path": csv}));
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Stock", "m": found["items"][0]["m"]}], "data_root": found["data_root"]}),
    );
    let p = page(&s, 0);
    let chart =
        json!([{"role": "Category", "field": "Stock[Shelf]"}, {"role": "Y", "field": "Sum(Stock[Boxes])"}]);
    add_visual(&mut s, &p, "clusteredBarChart", chart);
    let path = tmp.path().join("Shop.pbix");
    run(&mut s, "file.save_as", json!({"path": path}));
    // (only the file has them now)
    std::fs::remove_file(&csv).unwrap();
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    let m = json!({"bicraft_macro": 1, "name": "Styles", "steps": [
        {"command": "column.set_value_styles", "params": {"table": "Stock", "column": "Shelf",
            "styles": {"rules": [{"when": {"contains": "A"}, "style": {"color": "#AA3300"}}]}}}]});
    let told = run(&mut s, "macro.check", json!({"macro": m}));
    assert!(s.source.is_some(), "the file is still there");
    assert!(!s.report_dirty && !s.dirty);
    let before = s.report.clone();
    let done = run(&mut s, "macro.run", json!({"macro": m}));
    assert!(s.report != before, "{done:#}");
    assert!(
        told["changes"].to_string().contains("clusteredBarChart"),
        "{told:#}"
    );
}

/// A macro that pastes a visual asks for the fields the visual shows, those chosen right after the
/// paste included, and the visual is one of the other report's when it is played.
#[test]
fn a_pasted_visual_asks_for_its_fields() {
    let tmp = TempDir::new("engine-macros-paste");
    let mut s = shop(tmp.path());
    let chart = visuals(&s, "clusteredColumnChart")[0].clone();
    let p = page(&s, 0);
    let clip = run(&mut s, "visual.copy", json!({"page": p, "visual": chart}))["clip"].clone();
    run(&mut s, "macro.record", json!({}));
    run(&mut s, "visual.paste", json!({"page": p, "clip": clip}));
    let m = run(&mut s, "macro.stop", json!({"name": "Paste"}));
    let dir = tmp.path().join("there");
    std::fs::create_dir_all(&dir).unwrap();
    let mut there = clinic(&dir);
    let play = |there: &mut Session, m: &Value| {
        let had = visuals(there, "clusteredColumnChart");
        let done = run(
            there,
            "macro.run",
            json!({"macro": m["macro"], "values": answers(m)}),
        );
        assert_eq!(done["ran"], json!(1), "{done:#}");
        let new = visuals(there, "clusteredColumnChart")
            .into_iter()
            .find(|v| !had.contains(v));
        let all = &there.report.as_ref().unwrap().pages[0].visuals;
        let v = all.iter().find(|v| Some(&v.name) == new.as_ref()).unwrap();
        serde_json::to_string(v).unwrap()
    };
    let pasted = play(&mut there, &m);
    assert!(
        pasted.contains("Ward") && pasted.contains("Spend"),
        "its fields are those of the clinic: {pasted}"
    );
    assert!(
        !pasted.contains("Sales") && !pasted.contains("Revenue"),
        "{pasted}"
    );

    // the fields chosen after the paste are the paste's
    run(&mut s, "macro.record", json!({}));
    let out = run(&mut s, "visual.paste", json!({"page": p, "clip": clip}));
    run(
        &mut s,
        "visual.replace_fields",
        json!({"page": p, "visuals": out["visuals"], "with_paste": true,
               "fields": [{"from": "Sales[Product]", "to": "Sales[Day]"}]}),
    );
    let m = run(&mut s, "macro.stop", json!({"name": "Paste and choose"}));
    assert_eq!(m["steps"].as_array().unwrap().len(), 1, "{m:#}");
    let pasted = play(&mut there, &m);
    assert!(
        pasted.contains("Seen on") && pasted.contains("Spend") && !pasted.contains("Ward"),
        "{pasted}"
    );

    // and both leave the recording with one Undo
    run(&mut s, "macro.record", json!({}));
    let out = run(&mut s, "visual.paste", json!({"page": p, "clip": clip}));
    run(
        &mut s,
        "visual.replace_fields",
        json!({"page": p, "visuals": out["visuals"], "with_paste": true,
               "fields": [{"from": "Sales[Product]", "to": "Sales[Day]"}]}),
    );
    run(&mut s, "edit.undo", json!({}));
    let m = run(&mut s, "macro.stop", json!({}));
    assert_eq!(m["steps"], json!([]), "{m:#}");
}

/// The names inside hierarchies are asked, and those of a query expression kept as the file writes it:
/// two columns read through one alias get one each, since they may be in two tables elsewhere.
#[test]
fn names_inside_hierarchies_and_queries_are_asked() {
    let tmp = TempDir::new("engine-macros-levels");
    let mut s = shop(tmp.path());
    run(
        &mut s,
        "hierarchy.add",
        json!({"table": "Sales", "name": "Range", "levels": ["Product", "Day"]}),
    );
    run(&mut s, "macro.record", json!({}));
    let (p, v) = (page(&s, 0), visuals(&s, "tableEx")[0].clone());
    run(
        &mut s,
        "visual.bind_hierarchy",
        json!({"page": p, "visual": v, "role": "Values", "table": "Sales", "hierarchy": "Range", "levels": ["Product", "Day"]}),
    );
    let column = |source: Value, name: &str| json!({"Column": {"Expression": {"SourceRef": source}, "Property": name}});
    let alias = json!({"Source": "s"});
    let raw = json!({"properties": {"where": {
        "From": [{"Name": "s", "Entity": "Sales", "Type": 0}],
        "Where": [{"Condition": {"Comparison": {"ComparisonKind": 0,
            "Left": column(alias.clone(), "Product"), "Right": {"Literal": {"Value": "'{{x}}'"}}}}},
            {"Condition": {"Not": {"Expression": column(alias, "Day")}}}]},
        "value": column(json!({"Entity": "Sales"}), "Amount")}});
    run(
        &mut s,
        "visual.analytics",
        json!({"page": p, "visual": v, "lines": [{"object": "y1AxisReferenceLine", "raw": raw}]}),
    );
    let m = run(&mut s, "macro.stop", json!({"name": "Levels"}));
    let asked: Vec<(&str, &str)> = m["ask"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["kind"].as_str().unwrap(), a["default"].as_str().unwrap()))
        .collect();
    assert_eq!(
        asked,
        [
            ("hierarchy", "Sales[Range]"),
            ("column", "Sales[Product]"),
            ("column", "Sales[Day]"),
            ("column", "Sales[Amount]")
        ],
        "{m:#}"
    );
    let steps = &m["macro"]["steps"];
    assert_eq!(steps[0]["params"].get("levels"), None, "all of them: {m:#}");
    let text = steps[1]["params"].to_string();
    assert!(!text.contains("Sales\""), "{text}");
    assert!(text.contains("'{{{{x}}'"), "a value is a text: {text}");

    let dir = tmp.path().join("there");
    std::fs::create_dir_all(&dir).unwrap();
    let mut there = clinic(&dir);
    run(
        &mut there,
        "hierarchy.add",
        json!({"table": "Hospital stays", "name": "Places", "levels": ["Ward", "Seen on"]}),
    );
    let values = json!({"sales_range": "'Hospital stays'[Places]", "sales_product": "'Hospital stays'[Ward]",
        "sales_day": "'Dim Ward'[Label]", "sales_amount": "'Hospital stays'[Cost]"});
    let v = visuals(&there, "tableEx")[0].clone();
    run(
        &mut there,
        "macro.run",
        json!({"macro": m["macro"], "values": values, "visuals": [v]}),
    );
    let all = &there.report.as_ref().unwrap().pages[0].visuals;
    let x = serde_json::to_value(all.iter().find(|x| x.name == v).unwrap()).unwrap();
    let text = x.to_string();
    assert!(
        text.contains("\"Places\"") && text.contains("\"Level\":\"Seen on\""),
        "{text}"
    );
    assert!(text.contains("'{{x}}'") && !text.contains("Sales"), "{text}");
    assert!(
        text.contains(r#""From":[{"Name":"s","Entity":"Hospital stays","Type":0},{"Name":"s1","Entity":"Dim Ward","Type":0}]"#),
        "{text}"
    );
    // a hierarchy this report lacks is said
    let e = fails(
        &mut there,
        "macro.run",
        json!({"macro": m["macro"], "visuals": [v]}),
    );
    assert!(e.contains("asks for"), "{e}");
}
