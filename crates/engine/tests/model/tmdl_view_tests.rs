//! `tmdl.script` and `tmdl.apply` (the TMDL view): scripts of model objects, createOrReplace
//! applied in one undo step, positioned errors that change nothing, and what an applied script
//! writes saved to PBIP and PBIX.

use serde_json::{Value, json};

use bicraft_engine::Session;

use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn shop() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.import",
            json!({"name": "Sales", "m": "#table(type table [Amount = number], {{10}, {5}, {7}})"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])", "format_string": "0"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Count", "expression": "COUNTROWS(Sales)"}),
        ),
    ] {
        run(&mut s, id, p);
    }
    s
}

fn expression(s: &mut Session, name: &str) -> Option<String> {
    let m = s.execute("measure.get", &json!({"name": name})).ok()?;
    m.get("expression").and_then(Value::as_str).map(str::to_string)
}

#[test]
fn script_edit_and_apply_a_measure_in_one_undo_step() {
    let mut s = shop();
    let r = run(
        &mut s,
        "tmdl.script",
        json!({"objects": [{"kind": "measure", "table": "Sales", "name": "Total"}]}),
    );
    let script = r["script"].as_str().unwrap().to_string();
    assert!(
        script
            .starts_with("createOrReplace\n\n\tref table Sales\n\n\t\tmeasure Total = SUM(Sales[Amount])\n"),
        "{script}"
    );
    assert!(!script.contains("Count"), "{script}");
    let edited = script.replace("SUM(Sales[Amount])", "SUM(Sales[Amount]) * 2")
        + "\n\t\tmeasure Average = DIVIDE([Total], [Count])\n\n\tfunction Half = (x : NUMERIC) => x / 2\n";
    let rev = s.revision;
    let r = run(&mut s, "tmdl.apply", json!({"script": edited}));
    assert_eq!(
        r["applied"],
        json!([
            {"kind": "measure", "table": "Sales", "name": "Total", "action": "replaced"},
            {"kind": "measure", "table": "Sales", "name": "Average", "action": "added"},
            {"kind": "function", "name": "Half", "action": "added"},
        ]),
        "{r}"
    );
    assert_eq!(
        expression(&mut s, "Total").as_deref(),
        Some("SUM(Sales[Amount]) * 2")
    );
    assert_eq!(
        expression(&mut s, "Count").as_deref(),
        Some("COUNTROWS(Sales)"),
        "untouched"
    );
    assert!(s.revision > rev);
    let v = run(
        &mut s,
        "dax.evaluate",
        json!({"query": "EVALUATE ROW(\"x\", Half([Average]))"}),
    );
    // [Average] = (2 × 22) / 3 with the new [Total]; Half halves it
    let x = v["results"][0]["rows"][0]["[x]"].as_f64().unwrap();
    assert!((x - 22.0 / 3.0).abs() < 1e-9, "{v}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(expression(&mut s, "Total").as_deref(), Some("SUM(Sales[Amount])"));
    assert_eq!(expression(&mut s, "Average"), None);
}

#[test]
fn a_scripted_table_replaces_the_whole_table() {
    let mut s = shop();
    let r = run(
        &mut s,
        "tmdl.script",
        json!({"objects": [{"kind": "table", "name": "Sales"}]}),
    );
    let script = r["script"].as_str().unwrap();
    // drop the Count measure from the script: createOrReplace replaces every descendant
    let without: String = {
        let mut out = Vec::new();
        let mut skip = false;
        for l in script.lines() {
            if l.starts_with("\t\tmeasure Count") {
                skip = true;
                continue;
            }
            if skip && (l.starts_with("\t\t\t") || l.is_empty()) {
                continue;
            }
            skip = false;
            out.push(l);
        }
        out.join("\n")
    };
    let r = run(&mut s, "tmdl.apply", json!({"script": without}));
    assert_eq!(
        r["applied"][0],
        json!({"kind": "table", "name": "Sales", "action": "replaced"})
    );
    assert_eq!(expression(&mut s, "Count"), None);
    assert_eq!(expression(&mut s, "Total").as_deref(), Some("SUM(Sales[Amount])"));
    // the whole model scripts and applies back to the same model
    let before = s.model.clone();
    let all = run(&mut s, "tmdl.script", json!({}));
    run(&mut s, "tmdl.apply", json!({"script": all["script"]}));
    assert_eq!(s.model.as_ref().unwrap().tables, before.unwrap().tables);
}

#[test]
fn errors_are_positioned_and_change_nothing() {
    let mut s = shop();
    let rev = s.revision;
    for (script, why) in [
        ("", "line 1"),
        (
            "delete\n\ttable Sales\n",
            "line 1, column 1: a TMDL script starts with a command",
        ),
        (
            "createOrReplace\n\n\tref table Nope\n\t\tmeasure X = 1\n",
            "line 3, column 2: ref table `Nope`",
        ),
        (
            "createOrReplace\n\n\tref table Sales\n\t\tmeasure X = 1\n\n\t\tmeasure Y = SUM(Sales[Nope])\n",
            "line 6, column 19: measure [Y]",
        ),
        (
            "createOrReplace\n\n\tref table Sales\n\t\tmeasure Z =\n\t\t\t\tVAR a = 1\n\t\t\t\tRETURN a + [Nope]\n",
            "line 6, column 16: measure [Z]",
        ),
        (
            "createOrReplace\n\n\tfunction Bad = (x) => x + [Nope]\n",
            "line 3",
        ),
        (
            "createOrReplace\n\n\tref table Sales\n\t\tcolumn Amount\n\t\tmeasure 'x = 1\n",
            "line 5",
        ),
        ("createOrReplace\n\n\tkpi Foo\n", "cannot be applied"),
    ] {
        let e = s.execute("tmdl.apply", &json!({"script": script})).unwrap_err();
        assert!(e.contains(why), "{script:?}: {e}");
        assert!(
            e.contains("nothing was applied") || e.contains("cannot be applied") || e.contains("ref table"),
            "{e}"
        );
        assert_eq!(s.revision, rev, "{script:?} changed the session");
        assert_eq!(expression(&mut s, "X"), None);
    }
    for bad in [
        json!({}),
        json!({"script": 1}),
        json!({"script": "x", "other": 1}),
    ] {
        assert!(s.execute("tmdl.apply", &bad).is_err(), "{bad}");
    }
    for bad in [
        json!({"objects": []}),
        json!({"objects": "Sales"}),
        json!({"objects": [{"kind": "measure", "name": "Total"}]}),
        json!({"objects": [{"kind": "table", "name": "Nope"}]}),
        json!({"objects": [{"kind": "thing", "name": "x"}]}),
        json!({"objects": [1]}),
    ] {
        assert!(s.execute("tmdl.script", &bad).is_err(), "{bad}");
    }
    // force applies invalid DAX with a warning
    let r = run(
        &mut s,
        "tmdl.apply",
        json!({"script": "createOrReplace\n\tref table Sales\n\t\tmeasure Y = [Nope]\n", "force": true}),
    );
    assert!(r["warnings"][0].as_str().unwrap().contains("line 3"), "{r}");
}

#[test]
fn what_a_script_applies_is_saved_to_pbip_and_pbix() {
    let tmp = TempDir::new("engine-tmdl-apply-save");
    for (format, file) in [("pbip-tmdl", "Shop.pbip"), ("pbix", "Shop.pbix")] {
        let mut s = shop();
        run(
            &mut s,
            "tmdl.apply",
            json!({"script": "createOrReplace\n\tref table Sales\n\t\tmeasure Avg = DIVIDE([Total], [Count])\n\t\t\tformatString: 0.0\n"}),
        );
        let path = tmp.path().join(file);
        run(&mut s, "file.save_as", json!({"path": path, "format": format}));
        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": path}));
        assert_eq!(back.model_error, None, "{format}");
        let m = run(&mut back, "measure.get", json!({"name": "Avg"}));
        assert_eq!(m["expression"], "DIVIDE([Total], [Count])", "{format}");
        assert_eq!(m["format_string"], "0.0", "{format}: {m}");
    }
}

#[test]
fn format_lays_a_script_out_as_script_writes_it() {
    let mut s = shop();
    let scripted = run(
        &mut s,
        "tmdl.script",
        json!({"objects": [{"kind": "measure", "table": "Sales", "name": "Total"},
                           {"kind": "measure", "table": "Sales", "name": "Count"}]}),
    )["script"]
        .as_str()
        .unwrap()
        .to_string();
    // the same objects typed by hand: spaces for indentation, no blank lines, a property moved
    let typed = "createOrReplace\n  ref table Sales\n    measure Total = SUM(Sales[Amount])\n      formatString: 0\n    measure Count = COUNTROWS(Sales)\n";
    let rev = s.revision;
    let r = run(&mut s, "tmdl.format", json!({"script": typed}));
    assert_eq!(r["changed"], true);
    let laid = r["script"].as_str().unwrap();
    assert_ne!(laid, typed);
    let lines = |t: &str| {
        let mut v: Vec<String> = t
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty() && !l.starts_with("lineageTag"))
            .collect();
        v.sort();
        v
    };
    assert_eq!(lines(laid), lines(&scripted), "{laid}");
    assert!(laid.contains("\n\tref table Sales\n"), "{laid}");
    // idempotent, read-only
    let again = run(&mut s, "tmdl.format", json!({"script": laid}));
    assert_eq!(again["changed"], false);
    assert_eq!(again["script"], laid);
    assert_eq!(s.revision, rev);
    // a whole-model script stays the same model
    let model = run(&mut s, "tmdl.script", json!({}))["script"]
        .as_str()
        .unwrap()
        .to_string();
    let r = run(
        &mut s,
        "tmdl.format",
        json!({"script": model.replace('\t', "    ")}),
    );
    assert_eq!(r["script"], model.as_str());
    // a script that does not parse: positioned, nothing returned
    let e = s
        .execute("tmdl.format", &json!({"script": "table T\n\tcolumn A\n"}))
        .unwrap_err();
    assert!(e.contains("line "), "{e}");
    for bad in [json!({}), json!({"script": 3}), json!({"script": "x", "more": 1})] {
        assert!(s.execute("tmdl.format", &bad).is_err(), "{bad}");
    }
}

/// G98: `tmdl.check` lists a script's problems on their lines and previews what Apply would
/// change, without changing the session.
#[test]
fn check_lists_problems_and_previews_the_changes() {
    let mut s = shop();
    let rev = s.revision;
    let ok = "createOrReplace\n\tref table Sales\n\t\tmeasure Total = SUM(Sales[Amount]) * 2\n\t\tmeasure Twice = [Total] * 2\n";
    let r = run(&mut s, "tmdl.check", json!({"script": ok}));
    assert_eq!(r["applies"], true, "{r}");
    assert_eq!(r["problems"], json!([]));
    let total = &r["changes"][0];
    assert_eq!(total["action"], "replaced");
    assert!(
        total["before"]
            .as_str()
            .unwrap()
            .contains("measure Total = SUM(Sales[Amount])\n"),
        "{total}"
    );
    assert!(
        total["after"]
            .as_str()
            .unwrap()
            .contains("SUM(Sales[Amount]) * 2"),
        "{total}"
    );
    assert_eq!(r["changes"][1]["action"], "added");
    assert!(r["changes"][1].get("before").is_none());
    assert_eq!(s.revision, rev, "nothing applied");
    assert_eq!(expression(&mut s, "Total").as_deref(), Some("SUM(Sales[Amount])"));
    // invalid DAX: a problem on its line, Apply would refuse
    let bad = "createOrReplace\n\tref table Sales\n\t\tmeasure Bad = SUM(Nope[X])\n";
    let r = run(&mut s, "tmdl.check", json!({"script": bad}));
    assert_eq!(r["applies"], false, "{r}");
    assert_eq!(r["problems"][0]["severity"], "error");
    assert_eq!(r["problems"][0]["line"], 3, "{r}");
    // an unknown ref and a syntax error: one problem each, at their line
    let r = run(
        &mut s,
        "tmdl.check",
        json!({"script": "createOrReplace\n\tref table Nope\n\t\tmeasure X = 1\n"}),
    );
    assert_eq!(r["problems"][0]["line"], 2, "{r}");
    assert!(
        r["problems"][0]["message"].as_str().unwrap().contains("Nope"),
        "{r}"
    );
    let r = run(&mut s, "tmdl.check", json!({"script": "table X\n"}));
    assert_eq!(r["applies"], false, "{r}");
    assert_eq!(r["problems"][0]["line"], 1, "{r}");
}

/// G98: an object of the script carrying the lineage tag of a model object of another name is a
/// rename: the old one goes and the DAX that used it follows, in one undo step.
#[test]
fn a_renamed_object_is_detected_by_its_lineage_tag() {
    let mut s = shop();
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Double", "expression": "[Total] * 2"}),
    );
    let script = run(
        &mut s,
        "tmdl.script",
        json!({"objects": [{"kind": "measure", "table": "Sales", "name": "Total"}]}),
    )["script"]
        .as_str()
        .unwrap()
        .replace("measure Total =", "measure 'Sales Total' =");
    let r = run(&mut s, "tmdl.check", json!({"script": script}));
    assert_eq!(r["changes"][0]["action"], "renamed", "{r}");
    assert_eq!(r["changes"][0]["from"], "Total");
    assert!(
        r["changes"][0]["before"]
            .as_str()
            .unwrap()
            .contains("measure Total"),
        "{r}"
    );
    assert_eq!(
        expression(&mut s, "Total").as_deref(),
        Some("SUM(Sales[Amount])"),
        "check changes nothing"
    );
    let r = run(&mut s, "tmdl.apply", json!({"script": script}));
    assert_eq!(r["applied"][0]["action"], "renamed", "{r}");
    assert_eq!(expression(&mut s, "Total"), None, "the old name is gone");
    assert_eq!(
        expression(&mut s, "Sales Total").as_deref(),
        Some("SUM(Sales[Amount])")
    );
    assert_eq!(expression(&mut s, "Double").as_deref(), Some("[Sales Total] * 2"));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(expression(&mut s, "Total").as_deref(), Some("SUM(Sales[Amount])"));
    assert_eq!(expression(&mut s, "Sales Total"), None);
    assert_eq!(expression(&mut s, "Double").as_deref(), Some("[Total] * 2"));
    // a whole table renamed: its old name goes
    let table = run(
        &mut s,
        "tmdl.script",
        json!({"objects": [{"kind": "table", "name": "Sales"}]}),
    )["script"]
        .as_str()
        .unwrap()
        .replace("table Sales", "table Orders")
        .replace("Sales[Amount]", "Orders[Amount]")
        .replace("COUNTROWS(Sales)", "COUNTROWS(Orders)");
    let r = run(&mut s, "tmdl.apply", json!({"script": table}));
    assert_eq!(r["applied"][0]["action"], "renamed", "{r}");
    let names: Vec<String> = s
        .model
        .as_ref()
        .unwrap()
        .tables
        .iter()
        .map(|t| t.name.clone())
        .collect();
    assert_eq!(names, ["Orders"]);
    // a rename followed by invalid DAX changes nothing
    let failing = run(
        &mut s,
        "tmdl.script",
        json!({"objects": [{"kind": "measure", "table": "Orders", "name": "Count"}]}),
    )["script"]
        .as_str()
        .unwrap()
        .replace("measure Count = COUNTROWS(Orders)", "measure Rows = SUM(Nope[X])");
    assert!(s.execute("tmdl.apply", &json!({"script": failing})).is_err());
    assert_eq!(expression(&mut s, "Count").as_deref(), Some("COUNTROWS(Orders)"));
    assert_eq!(expression(&mut s, "Rows"), None);
}

/// G98: a KPI or an annotation under `ref measure`, a calculation item under `ref
/// calculationGroup`, applied alone.
#[test]
fn nested_objects_are_applied_alone() {
    let mut s = shop();
    let kpi = "createOrReplace\n\tref table Sales\n\t\tref measure Total\n\t\t\tkpi\n\t\t\t\ttargetExpression = 30\n\n\t\t\tannotation Note = checked\n";
    let r = run(&mut s, "tmdl.apply", json!({"script": kpi}));
    assert_eq!(r["applied"][0]["kind"], "kpi", "{r}");
    assert_eq!(r["applied"][0]["action"], "added");
    let total = |s: &Session| {
        s.model.as_ref().unwrap().tables[0]
            .measures
            .iter()
            .find(|m| m.name == "Total")
            .unwrap()
            .clone()
    };
    let m = total(&s);
    assert_eq!(m.expression, "SUM(Sales[Amount])", "the measure itself is kept");
    assert_eq!(m.format_string.as_deref(), Some("0"));
    assert!(m.extra.get("kpi").is_some());
    assert_eq!(
        m.annotations.iter().find(|a| a.name == "Note").unwrap().value,
        "checked"
    );
    // an invalid KPI expression is refused
    let bad = kpi.replace("= 30", "= SUM(Nope[X])");
    assert!(s.execute("tmdl.apply", &json!({"script": bad})).is_err());
    // an unknown measure under ref, at its line
    let e = s
        .execute(
            "tmdl.apply",
            &json!({"script": kpi.replace("ref measure Total", "ref measure Nope")}),
        )
        .unwrap_err();
    assert!(e.contains("line 3"), "{e}");
    // calculation items of a calculation group, one at a time
    run(&mut s, "calculation_group.add", json!({"name": "Time"}));
    run(
        &mut s,
        "calculation_item.add",
        json!({"group": "Time", "name": "Current", "expression": "SELECTEDMEASURE()"}),
    );
    let items = "createOrReplace\n\tref table Time\n\t\tref calculationGroup\n\t\t\tcalculationItem Double = SELECTEDMEASURE() * 2\n";
    let r = run(&mut s, "tmdl.apply", json!({"script": items}));
    assert_eq!(r["applied"][0]["action"], "added", "{r}");
    let t = s
        .model
        .as_ref()
        .unwrap()
        .tables
        .iter()
        .find(|t| t.name == "Time")
        .unwrap()
        .clone();
    let list = t.extra["calculationGroup"]["calculationItems"]
        .as_array()
        .unwrap()
        .clone();
    let names: Vec<&str> = list.iter().map(|i| i["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Current", "Double"], "the other item stays");
    assert_ne!(list[0]["ordinal"], list[1]["ordinal"]);
}

/// G98: what a table, a partition, a level, a perspective, a role and the model hold is applied alone too, at
/// any depth, and the objects that hold it stay as they are.
#[test]
fn every_nested_object_is_applied_alone() {
    let mut s = shop();
    let whole = "createOrReplace\n\tref table Sales\n\t\thierarchy H\n\t\t\tlevel Amount\n\t\t\t\tcolumn: Amount\n\n\tperspective Lite\n\t\tperspectiveTable Sales\n\t\t\tperspectiveMeasure Total\n\n\trole Reader\n\t\tmodelPermission: read\n";
    run(&mut s, "tmdl.apply", json!({"script": whole}));
    let partition = s.model.as_ref().unwrap().tables[0].partitions[0].clone();
    let script = format!(
        "createOrReplace\n\tref table Sales\n\t\tannotation OnTable = t\n\n\t\tref partition '{}'\n\t\t\tannotation OnPartition = p\n\n\t\tref hierarchy H\n\t\t\tannotation OnHierarchy = h\n\n\t\t\tref level Amount\n\t\t\t\tannotation OnLevel = l\n\n\t\tref measure Total\n\t\t\textendedProperty Extra = {{ \"a\": 1 }}\n\n\t\t\tdetailRowsDefinition = Sales\n\n\tref perspective Lite\n\t\tref perspectiveTable Sales\n\t\t\tperspectiveColumn Amount\n\n\tref role Reader\n\t\ttablePermission Sales = [Amount] > 1\n\n\tref model Model\n\t\tannotation OnModel = m\n",
        partition.name
    );
    let c = run(&mut s, "tmdl.check", json!({"script": script}));
    assert_eq!(c["applies"], true, "{c}");
    let r = run(&mut s, "tmdl.apply", json!({"script": script}));
    assert_eq!(r["applied"].as_array().unwrap().len(), 9, "{r}");
    let m = s.model.as_ref().unwrap();
    let t = &m.tables[0];
    assert_eq!(t.annotations.last().unwrap().value, "t");
    let p = &t.partitions[0];
    assert_eq!(p.expression, partition.expression, "the partition itself is kept");
    assert_eq!(p.extra["annotations"][0]["value"], "p");
    let h = &t.extra["hierarchies"][0];
    assert_eq!(h["annotations"][0]["name"], "OnHierarchy");
    assert_eq!(h["levels"][0]["column"], "Amount");
    assert_eq!(h["levels"][0]["annotations"][0]["value"], "l");
    let total = t.measures.iter().find(|x| x.name == "Total").unwrap();
    assert_eq!(total.extra["extendedProperties"][0]["name"], "Extra");
    assert_eq!(total.extra["detailRowsDefinition"]["expression"], "Sales");
    let lite = &m.extra["perspectives"][0]["tables"][0];
    assert_eq!(lite["columns"][0]["name"], "Amount");
    assert_eq!(lite["measures"][0]["name"], "Total", "the measure stays");
    let role = &m.roles[0];
    assert_eq!(role.model_permission.as_deref(), Some("read"));
    assert_eq!(
        role.table_permissions[0].filter_expression.as_deref(),
        Some("[Amount] > 1")
    );
    assert_eq!(m.annotations.last().unwrap().name, "OnModel");
    // one step takes it all back
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.model.as_ref().unwrap().tables[0].partitions[0], partition);
}

/// G98: everything a script cannot apply is told, each at its line, not the first alone.
#[test]
fn every_object_that_cannot_be_applied_is_told() {
    let mut s = shop();
    let script = "createOrReplace\n\tref table Nope\n\t\tmeasure X = 1\n\n\tref table Sales\n\t\tref measure Gone\n\t\t\tannotation A = 1\n\n\t\tref column Amount\n\t\t\tkpi\n\t\t\t\ttargetExpression = 1\n\n\tref perspective None\n\t\tperspectiveTable Sales\n";
    let c = run(&mut s, "tmdl.check", json!({"script": script}));
    let lines: Vec<u64> = c["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["line"].as_u64().unwrap())
        .collect();
    assert_eq!(lines, [2, 6, 10, 13], "{c}");
    assert_eq!(c["applies"], false);
    let e = s.execute("tmdl.apply", &json!({"script": script})).unwrap_err();
    for line in lines {
        assert!(e.contains(&format!("line {line}, ")), "{e}");
    }
    // a perspective's column the table does not have, and one the same script adds after it
    run(
        &mut s,
        "tmdl.apply",
        json!({"script": "createOrReplace\n\tperspective Lite\n\t\tperspectiveTable Sales\n"}),
    );
    let names = |c: &str| {
        format!(
            "createOrReplace\n\tref perspective Lite\n\t\tref perspectiveTable Sales\n\t\t\tperspectiveMeasure {c}\n\n\tref table Sales\n\t\tmeasure Later = 1\n"
        )
    };
    let e = s
        .execute("tmdl.apply", &json!({"script": names("Never")}))
        .unwrap_err();
    assert!(e.contains("line 4") && e.contains("Never"), "{e}");
    run(&mut s, "tmdl.apply", json!({"script": names("Later")}));
}

/// G98: the script tabs are saved in a PBIP project's TMDLScripts folder and read back.
#[test]
fn script_tabs_are_saved_in_the_project() {
    let tmp = TempDir::new("engine-tmdl-scripts");
    let mut s = shop();
    let path = tmp.join("Shop.pbip");
    run(
        &mut s,
        "file.save_as",
        json!({"path": path, "format": "pbip-tmdl"}),
    );
    let tabs = json!({"tabs": [{"name": "Script 1", "text": "createOrReplace\n"},
                               {"name": "Measures", "text": "createOrReplace\n\tref table Sales\n"}],
                      "default_tab": "Measures"});
    run(&mut s, "tmdl.set_scripts", tabs.clone());
    assert_eq!(s.snapshot()["dirty"]["queries"], true);
    run(&mut s, "file.save", json!({"backup": false}));
    assert_eq!(s.snapshot()["dirty"]["queries"], false);
    let dir = tmp.join("Shop.SemanticModel/TMDLScripts");
    assert_eq!(
        std::fs::read_to_string(dir.join("Measures.tmdl")).unwrap(),
        "createOrReplace\n\tref table Sales\n"
    );
    assert!(dir.join(".pbi/tmdlscripts.json").is_file());
    assert!(
        !tmp.join("Shop.SemanticModel/DAXQueries").exists(),
        "not the DAX queries"
    );
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": path}));
    let r = run(&mut back, "tmdl.scripts", json!({}));
    assert_eq!(r["tabs"], tabs["tabs"]);
    assert_eq!(r["default_tab"], "Measures");
    assert_eq!(back.snapshot()["tmdl_scripts"]["tabs"][1]["name"], "Measures");
    assert!(
        back.execute("tmdl.set_scripts", &json!({"tabs": [{"name": "a/b"}]}))
            .is_err()
    );
}

/// G98: a script that needs a higher compatibility level says which objects need it, at their
/// lines; `upgrade: false` refuses it, else the level goes up in the script's undo step.
#[test]
fn a_script_that_needs_a_higher_level_says_so() {
    let mut s = shop();
    s.model.as_mut().unwrap().compatibility_level = Some(1550);
    let script = "createOrReplace\n\tref table Sales\n\t\tmeasure Shown = [Total]\n\t\t\tformatStringDefinition = \"0\"\n\tfunction Half = (x) => x / 2\n";
    let r = run(&mut s, "tmdl.check", json!({"script": script}));
    let c = &r["compatibility"];
    assert_eq!(
        (&c["current"], &c["required"]),
        (&json!(1550), &json!(1702)),
        "{r}"
    );
    let lines: Vec<&Value> = c["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| &o["line"])
        .collect();
    assert_eq!(lines, [&json!(4), &json!(5)], "{r}");
    let before = s.model.clone();
    let e = s
        .execute("tmdl.apply", &json!({"script": script, "upgrade": false}))
        .unwrap_err();
    assert!(
        e.contains("line 4") && e.contains("1702") && e.contains("function `Half`"),
        "{e}"
    );
    assert_eq!(s.model, before);
    let r = run(&mut s, "tmdl.apply", json!({"script": script}));
    assert!(r["warnings"].to_string().contains("1702"), "{r}");
    assert_eq!(s.model.as_ref().unwrap().compatibility_level, Some(1702));
    // now there: nothing more is needed
    let r = run(&mut s, "tmdl.check", json!({"script": script}));
    assert!(r.get("compatibility").is_none(), "{r}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.model.as_ref().unwrap().compatibility_level, Some(1550));
}

/// G98: the preview lists what goes when a parent is replaced without it, and marks what stays
/// the same; Apply names what it removed.
#[test]
fn check_lists_what_a_script_removes() {
    let mut s = shop();
    let table = run(
        &mut s,
        "tmdl.script",
        json!({"objects": [{"kind": "table", "name": "Sales"}]}),
    )["script"]
        .as_str()
        .unwrap()
        .to_string();
    let r = run(&mut s, "tmdl.check", json!({"script": table}));
    assert_eq!(r["changes"][0]["unchanged"], true, "{r}");
    assert_eq!(r["changes"].as_array().unwrap().len(), 1);
    // Count left out
    let at = table.find("\t\tmeasure Count").unwrap();
    let end = at + 2 + table[at + 2..].find("\n\t\t").map_or(0, |_| 0);
    let rest = &table[end..];
    let next = rest
        .match_indices("\n\t\t")
        .find(|(i, _)| !rest[i + 3..].starts_with('\t'))
        .map_or(rest.len(), |(i, _)| i + 1);
    let without = format!("{}{}", &table[..at], &rest[next..]);
    let r = run(&mut s, "tmdl.check", json!({"script": without}));
    assert!(r["changes"][0].get("unchanged").is_none(), "{r}");
    let gone = r["changes"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(
        (&gone["action"], &gone["kind"], &gone["table"], &gone["name"]),
        (
            &json!("removed"),
            &json!("measure"),
            &json!("Sales"),
            &json!("Count")
        ),
        "{r}"
    );
    assert!(
        gone["before"].as_str().unwrap().contains("COUNTROWS(Sales)"),
        "{gone}"
    );
    let r = run(&mut s, "tmdl.apply", json!({"script": without}));
    assert_eq!(r["removed"][0]["name"], "Count", "{r}");
}

/// G98: a script that would leave a relationship, a sort-by column or a hierarchy level without
/// its column, or two objects of one name, is refused whole at the object's line.
#[test]
fn a_script_that_breaks_the_model_is_refused_whole() {
    let mut s = shop();
    for (id, p) in [
        (
            "table.import",
            json!({"name": "Days", "m": "#table(type table [Day = number, Label = text], {{10, \"a\"}})"}),
        ),
        (
            "relationship.add",
            json!({"from": "Sales[Amount]", "to": "Days[Day]"}),
        ),
    ] {
        run(&mut s, id, p);
    }
    let before = s.model.clone();
    let rev = s.revision;
    for (script, line, why) in [
        (
            "createOrReplace\n\ttable Days\n\t\tcolumn Label\n\t\t\tdataType: string\n",
            2,
            "relationship",
        ),
        (
            "createOrReplace\n\tref table Sales\n\t\tmeasure Fine = 1\n\n\t\tcolumn Amount\n\t\t\tdataType: double\n\t\t\tsortByColumn: Nope\n",
            5,
            "[Nope]",
        ),
        (
            "createOrReplace\n\tref table Sales\n\t\tmeasure Fine = 1\n\n\t\tmeasure Amount = 1\n",
            5,
            "two objects named `Amount`",
        ),
        (
            "createOrReplace\n\trelationship r1\n\t\tfromColumn: Sales.Amount\n\t\ttoColumn: Days.Nope\n",
            2,
            "Days[Nope]",
        ),
    ] {
        for force in [false, true] {
            let e = s
                .execute("tmdl.apply", &json!({"script": script, "force": force}))
                .unwrap_err();
            assert!(
                e.contains(&format!("line {line},")) && e.contains(why),
                "{script}: {e}"
            );
        }
        assert_eq!(s.model, before, "{script}");
        assert_eq!(s.revision, rev);
        let r = run(&mut s, "tmdl.check", json!({"script": script}));
        assert_eq!(r["applies"], false, "{r}");
        assert_eq!(r["problems"][0]["line"], line, "{r}");
    }
}

/// G98: hostile scripts are an error or a whole success, never a panic or a model changed in
/// part; `tmdl.check` and `tmdl.format` answer them too.
#[test]
fn hostile_scripts_change_nothing_or_everything() {
    let mut s = shop();
    let whole = run(&mut s, "tmdl.script", json!({}))["script"]
        .as_str()
        .unwrap()
        .to_string();
    let deep = |open: &str, close: &str| {
        format!(
            "createOrReplace\n\tref table Sales\n\t\tmeasure D = {}1{}\n",
            open.repeat(50_000),
            close.repeat(50_000)
        )
    };
    let nested: String = (0..500)
        .map(|d| format!("{}table T{d}\n", "\t".repeat(d)))
        .collect();
    let long = "n".repeat(1_000_000);
    let twice = |a: &str, b: &str| format!("createOrReplace\n{a}{b}");
    let scripts = [
        deep("(", ")"),
        deep("-", ""),
        deep("IF(1,", ")"),
        deep("VAR x = ", ""),
        format!("createOrReplace\n{nested}"),
        format!("createOrReplace\n\ttable {long}\n\t\tcolumn {long}\n"),
        format!("createOrReplace\n\tref table Sales\n\t\tmeasure '{long}' = 1\n"),
        format!("createOrReplace\n\tfunction {long} = () => 1\n"),
        twice("\ttable A\n\t\tcolumn X\n", "\ttable a\n\t\tcolumn x\n"),
        twice("\tref table Sales\n\t\tmeasure A = 1\n", "\t\tmeasure a = 2\n"),
        twice("\tfunction F = () => 1\n", "\tfunction f = () => 2\n"),
        twice(
            "\tref table Sales\n\t\tmeasure Q = 1\n",
            "\tref table Sales\n\t\tmeasure Q = 2\n",
        ),
        twice("\trole R\n", "\trole r\n"),
        twice("\texpression E = 1\n", "\texpression E = 2\n"),
        "createOrReplace\n\tref table Sales\n\t\tmeasure M = ```\n".into(),
        "createOrReplace\n\u{feff}\ttable T\u{0}\n\t\tcolumn \u{202e}\n".into(),
        "createOrReplace\r\n\tref table Sales\r\n\t\tmeasure 'a''b".into(),
    ];
    for script in &scripts {
        let before = s.model.clone();
        let p = json!({"script": script});
        let shown: String = script.chars().take(80).collect();
        let check = run(&mut s, "tmdl.check", p.clone());
        let _ = s.execute("tmdl.format", &p);
        match s.execute("tmdl.apply", &p) {
            Ok(r) => {
                assert_eq!(check["applies"], true, "{shown}: {check}");
                // no name twice
                let applied = r["applied"].as_array().unwrap();
                assert!(!applied.is_empty(), "{shown}");
                run(&mut s, "edit.undo", json!({}));
            }
            Err(e) => {
                assert_eq!(check["applies"], false, "{shown}: {e}");
                assert!(!e.contains("panic"), "{shown}: {e}");
                assert!(e.len() < 100_000, "{shown}: an error of {} bytes", e.len());
            }
        }
        assert_eq!(s.model, before, "{shown}");
    }
    for twice in &scripts[8..14] {
        let r = run(&mut s, "tmdl.check", json!({"script": twice}));
        assert_eq!(r["applies"], false, "{twice}: {r}");
        assert!(r["problems"][0]["message"].to_string().contains("twice"), "{r}");
    }
    // half a script: cut anywhere, it applies whole or changes nothing
    let step = (whole.len() / 60).max(1);
    for end in (0..whole.len()).step_by(step) {
        let Some(half) = whole.get(..end) else { continue };
        let before = s.model.clone();
        let rev = s.revision;
        if s.execute("tmdl.apply", &json!({"script": half})).is_ok() {
            run(&mut s, "edit.undo", json!({}));
        } else {
            assert_eq!(s.revision, rev);
        }
        assert_eq!(s.model, before, "cut at {end}");
    }
}

/// The preview compares every object of a script, however many: an untouched one is unchanged.
#[test]
fn a_long_untouched_script_changes_nothing() {
    let mut s = shop();
    let steps: Vec<(String, Value)> = (0..510)
        .map(|i| {
            let p = json!({"table": "Sales", "name": format!("M{i}"), "expression": format!("{i}")});
            ("measure.add".to_string(), p)
        })
        .collect();
    s.batch(&steps).unwrap();
    let objects: Vec<Value> = (0..510)
        .map(|i| json!({"kind": "measure", "table": "Sales", "name": format!("M{i}")}))
        .collect();
    let script = run(&mut s, "tmdl.script", json!({"objects": objects}));
    let r = run(&mut s, "tmdl.check", json!({"script": script["script"]}));
    let changes = r["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 510);
    let same = changes.iter().filter(|c| c["unchanged"] == true).count();
    assert_eq!(same, 510);
    // the texts are given for the first ones only
    assert!(changes.last().unwrap().get("before").is_none());
}
