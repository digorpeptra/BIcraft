//! BIcraft's model, Power Query and report-layout rules of `model.analyze` (`model_lint.rs`, G209):
//! each rule fires on a synthetic model or report that holds what the editing commands refuse, stays
//! quiet on the same file without it, and its `fix`, when it has one, clears the finding.

use bicraft_report::{Page, Position, Report, Visual};
use serde_json::{Value, json};

use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// A session holding the model of TMSL `model` as a file would give it (no command checked it).
fn opened(model: Value) -> Session {
    let mut s = Session::new();
    let doc = json!({"name": "Lint", "compatibilityLevel": 1567, "model": model});
    s.model = Some(bicraft_tmsl::read(&doc.to_string()).unwrap());
    s
}

/// The findings of `rule` (BIcraft's rules only).
fn found(s: &mut Session, rule: &str) -> Vec<Value> {
    let v = run(s, "model.analyze", json!({"default_rules": false}));
    v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["rule_id"] == rule)
        .cloned()
        .collect()
}

/// Runs a finding's fix.
fn fix(s: &mut Session, f: &Value) {
    let c = &f["fix"];
    let id = c["command"].as_str().unwrap_or_else(|| panic!("no fix: {f:#}"));
    run(s, id, c["params"].clone());
}

fn col(name: &str, ty: &str) -> Value {
    json!({"name": name, "dataType": ty, "sourceColumn": name})
}

fn rel(name: &str, from: (&str, &str), to: (&str, &str), active: bool) -> Value {
    let mut r = json!({"name": name, "fromTable": from.0, "fromColumn": from.1,
                       "toTable": to.0, "toColumn": to.1});
    if !active {
        r["isActive"] = json!(false);
    }
    r
}

/// Sales → Product → Category, plus `extra` relationships.
fn star(extra: Vec<Value>) -> Value {
    let mut rels = vec![
        rel("r1", ("Sales", "ProductKey"), ("Product", "Key"), true),
        rel("r2", ("Product", "CategoryKey"), ("Category", "Key"), true),
    ];
    rels.extend(extra);
    json!({
        "tables": [
            {"name": "Sales", "columns": [col("ProductKey", "int64"), col("Product2", "int64"),
                                          col("CategoryKey", "int64"), col("Amount", "double")]},
            {"name": "Product", "columns": [col("Key", "int64"), col("CategoryKey", "int64"),
                                            col("Code", "string")]},
            {"name": "Category", "columns": [col("Key", "int64")]},
        ],
        "relationships": rels,
    })
}

#[test]
fn two_active_relationships_between_two_tables() {
    let mut s = opened(star(vec![rel(
        "r3",
        ("Sales", "Product2"),
        ("Product", "Key"),
        true,
    )]));
    let f = found(&mut s, "MODEL_DUPLICATE_ACTIVE_RELATIONSHIP");
    assert_eq!(f.len(), 1, "{f:#?}");
    assert_eq!(f[0]["object"], "r3");
    assert_eq!(f[0]["location"]["other"], "r1");
    assert_eq!(f[0]["severity"], "error");
    // the second one is not also an ambiguous path
    assert!(found(&mut s, "MODEL_AMBIGUOUS_FILTER_PATH").is_empty());
    fix(&mut s, &f[0]);
    assert!(found(&mut s, "MODEL_DUPLICATE_ACTIVE_RELATIONSHIP").is_empty());
    // inactive from the start: nothing
    let mut s = opened(star(vec![rel(
        "r3",
        ("Sales", "Product2"),
        ("Product", "Key"),
        false,
    )]));
    assert!(found(&mut s, "MODEL_DUPLICATE_ACTIVE_RELATIONSHIP").is_empty());
}

#[test]
fn an_ambiguous_filter_path_names_the_relationship_to_make_inactive() {
    // Category filters Sales through Product and directly
    let mut s = opened(star(vec![rel(
        "r3",
        ("Sales", "CategoryKey"),
        ("Category", "Key"),
        true,
    )]));
    let f = found(&mut s, "MODEL_AMBIGUOUS_FILTER_PATH");
    assert_eq!(f.len(), 1, "{f:#?}");
    assert_eq!(f[0]["location"]["from_table"], "Category");
    assert_eq!(f[0]["location"]["to_table"], "Sales");
    assert!(f[0]["suggestion"].is_string(), "{:#}", f[0]);
    fix(&mut s, &f[0]);
    assert!(found(&mut s, "MODEL_AMBIGUOUS_FILTER_PATH").is_empty());
    let mut s = opened(star(vec![rel(
        "r3",
        ("Sales", "CategoryKey"),
        ("Category", "Key"),
        false,
    )]));
    assert!(found(&mut s, "MODEL_AMBIGUOUS_FILTER_PATH").is_empty());
}

#[test]
fn relationship_keys_of_different_types() {
    let mut s = opened(star(vec![rel(
        "r3",
        ("Sales", "Amount"),
        ("Product", "Code"),
        false,
    )]));
    let f = found(&mut s, "MODEL_RELATIONSHIP_KEY_TYPES");
    assert_eq!(f.len(), 1, "{f:#?}");
    assert_eq!(f[0]["object"], "r3");
    assert!(f[0]["message"].as_str().unwrap().contains("double"), "{:#}", f[0]);
    // with the best-practice rules, their own rule on key types finds it, once
    let v = run(&mut s, "model.analyze", json!({}));
    let ids: Vec<&str> = v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| {
            f["object"].as_str().is_some_and(|o| o.contains("r3"))
                || f["rule_id"] == "MODEL_RELATIONSHIP_KEY_TYPES"
        })
        .map(|f| f["rule_id"].as_str().unwrap())
        .collect();
    assert!(!ids.contains(&"MODEL_RELATIONSHIP_KEY_TYPES"), "{ids:?}");
    let mut s = opened(star(Vec::new()));
    assert!(found(&mut s, "MODEL_RELATIONSHIP_KEY_TYPES").is_empty());
}

fn month(sorts: &[(&str, &str)]) -> Value {
    let mut cols = vec![
        col("Name", "string"),
        col("No", "int64"),
        col("Quarter", "string"),
    ];
    for (c, by) in sorts {
        if let Some(x) = cols.iter_mut().find(|x| x["name"] == *c) {
            x["sortByColumn"] = json!(by);
        }
    }
    json!({"tables": [{"name": "Month", "columns": cols}]})
}

#[test]
fn sort_by_cycles_and_self_references() {
    let mut s = opened(month(&[("Name", "No"), ("No", "Name"), ("Quarter", "Quarter")]));
    let f = found(&mut s, "MODEL_SORT_BY_CYCLE");
    assert_eq!(f.len(), 2, "one per cycle: {f:#?}");
    assert_eq!(f[0]["location"]["column"], "Name");
    assert!(
        f[0]["message"].as_str().unwrap().contains("come back"),
        "{:#}",
        f[0]
    );
    assert_eq!(f[1]["location"]["column"], "Quarter");
    assert!(f[1]["message"].as_str().unwrap().contains("itself"), "{:#}", f[1]);
    for x in &f {
        fix(&mut s, x);
    }
    assert!(found(&mut s, "MODEL_SORT_BY_CYCLE").is_empty());
    let mut s = opened(month(&[("Name", "No")]));
    assert!(found(&mut s, "MODEL_SORT_BY_CYCLE").is_empty());
}

#[test]
fn a_sort_by_column_with_several_values_per_value_in_the_data() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Sorts"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Month", "m": "let Source = #table(type table [Name = text, No = Int64.Type, Quarter = text], \
               {{\"Jan\", 1, \"Q1\"}, {\"Feb\", 2, \"Q1\"}, {\"Apr\", 4, \"Q2\"}, {\"jan\", 1, \"Q1\"}}) in Source"}),
    );
    // as a file holds them: set without column.set's check
    let t = s
        .model
        .as_mut()
        .unwrap()
        .tables
        .iter_mut()
        .find(|t| t.name == "Month")
        .unwrap();
    for (c, by) in [("Name", "No"), ("Quarter", "No")] {
        t.columns.iter_mut().find(|x| x.name == c).unwrap().sort_by_column = Some(by.into());
    }
    let f = found(&mut s, "MODEL_SORT_BY_SEVERAL_VALUES");
    // Name has one number per name ("Jan" and "jan" are one value); Quarter does not
    assert_eq!(f.len(), 1, "{f:#?}");
    assert_eq!(f[0]["location"]["column"], "Quarter");
    assert!(f[0]["message"].as_str().unwrap().contains("\"Q1\""), "{:#}", f[0]);
    fix(&mut s, &f[0]);
    assert!(found(&mut s, "MODEL_SORT_BY_SEVERAL_VALUES").is_empty());
}

#[test]
fn measures_with_both_format_strings_or_visible_in_a_hidden_table() {
    let model = |both: bool, hidden_measure: bool| {
        let mut m = json!({"name": "Dyn", "expression": "1",
                           "formatStringDefinition": {"expression": "\"0.0\""}});
        if both {
            m["formatString"] = json!("0");
        }
        json!({"tables": [
            {"name": "Sales", "columns": [col("Amount", "double")], "measures": [m]},
            {"name": "Calc", "isHidden": true, "columns": [col("X", "int64")],
             "measures": [{"name": "Shown", "expression": "1", "isHidden": hidden_measure}]},
        ]})
    };
    let mut s = opened(model(true, false));
    let f = found(&mut s, "MODEL_STATIC_AND_DYNAMIC_FORMAT");
    assert_eq!(f.len(), 1, "{f:#?}");
    assert_eq!(f[0]["object"], "[Dyn]");
    fix(&mut s, &f[0]);
    assert!(found(&mut s, "MODEL_STATIC_AND_DYNAMIC_FORMAT").is_empty());
    let (_, m) = s.model.as_ref().unwrap().measure("Dyn").unwrap();
    assert!(m.format_string.is_none() && m.extra.contains_key("formatStringDefinition"));
    let f = found(&mut s, "MODEL_VISIBLE_MEASURE_IN_HIDDEN_TABLE");
    assert_eq!(f.len(), 1, "{f:#?}");
    assert_eq!(f[0]["object"], "[Shown]");
    let mut s = opened(model(false, true));
    assert!(found(&mut s, "MODEL_STATIC_AND_DYNAMIC_FORMAT").is_empty());
    assert!(found(&mut s, "MODEL_VISIBLE_MEASURE_IN_HIDDEN_TABLE").is_empty());
}

#[test]
fn an_m_query_naming_a_step_that_does_not_exist() {
    let model = |step: &str| {
        json!({
            "tables": [{"name": "Sales", "columns": [col("a", "int64")],
                "partitions": [{"name": "Sales", "source": {"type": "m", "expression":
                    format!("let Source = #table({{\"a\"}}, {{{{1}}}}), Kept = {step} in Kept")}}]}],
            "expressions": [{"name": "Rate", "kind": "m", "expression": "1 meta [IsParameterQuery = true]"}],
        })
    };
    let mut s = opened(model("Table.SelectRows(Sourc, each [a] > Rat)"));
    let f = found(&mut s, "M_UNDEFINED_NAME");
    assert_eq!(f.len(), 2, "{f:#?}");
    assert_eq!(f[0]["location"]["query"], "Sales");
    assert_eq!(f[0]["location"]["name"], "Sourc");
    assert_eq!(f[0]["suggestion"], "Source");
    assert_eq!(f[1]["suggestion"], "Rate");
    let mut s = opened(model("Table.SelectRows(Source, each [a] > Rate)"));
    assert!(found(&mut s, "M_UNDEFINED_NAME").is_empty());
}

fn at(x: f64, y: f64, width: f64, height: f64) -> Position {
    Position {
        x,
        y,
        z: 0.0,
        width,
        height,
        tab_order: None,
    }
}

fn visual(name: &str, position: Position) -> Visual {
    Visual {
        name: name.into(),
        position,
        visual_type: Some("card".into()),
        ..Default::default()
    }
}

fn page(name: &str, display: &str, visuals: Vec<Visual>) -> Page {
    Page {
        name: name.into(),
        display_name: display.into(),
        width: 1280.0,
        height: 720.0,
        visuals,
        ..Default::default()
    }
}

fn with_report(pages: Vec<Page>) -> Session {
    let mut s = opened(star(Vec::new()));
    s.report = Some(Report {
        pages,
        ..Default::default()
    });
    s
}

#[test]
fn duplicate_page_and_visual_names() {
    let mut s = with_report(vec![
        page("p1", "Overview", vec![visual("v1", at(0.0, 0.0, 100.0, 100.0))]),
        page("p2", "Overview", Vec::new()),
        page("p1", "Other", Vec::new()),
        page(
            "p4",
            "Fourth",
            vec![
                visual("v1", at(0.0, 0.0, 100.0, 100.0)),
                visual("V1", at(200.0, 0.0, 100.0, 100.0)),
            ],
        ),
    ]);
    let f = found(&mut s, "REPORT_DUPLICATE_PAGE_NAME");
    assert_eq!(f.len(), 2, "{f:#?}");
    assert_eq!(f[0]["location"]["page_name"], "p2");
    assert_eq!(f[0]["suggestion"], "Overview (2)");
    assert!(
        f[1]["fix"].is_null(),
        "no command renames a page's name: {:#}",
        f[1]
    );
    let v = found(&mut s, "REPORT_DUPLICATE_VISUAL_NAME");
    assert_eq!(v.len(), 1, "{v:#?}");
    assert_eq!(v[0]["location"]["page"], "Fourth");
    fix(&mut s, &f[0]);
    let f = found(&mut s, "REPORT_DUPLICATE_PAGE_NAME");
    assert_eq!(f.len(), 1, "the display name is unique now: {f:#?}");
    let mut s = with_report(vec![page(
        "p1",
        "Overview",
        vec![visual("v1", at(0.0, 0.0, 100.0, 100.0))],
    )]);
    assert!(found(&mut s, "REPORT_DUPLICATE_PAGE_NAME").is_empty());
    assert!(found(&mut s, "REPORT_DUPLICATE_VISUAL_NAME").is_empty());
}

#[test]
fn visuals_off_their_page_or_without_a_size() {
    let mut s = with_report(vec![page(
        "p1",
        "Overview",
        vec![
            visual("inside", at(10.0, 10.0, 100.0, 100.0)),
            visual("right", at(1200.0, 10.0, 200.0, 100.0)),
            visual("away", at(5000.0, 5000.0, 2000.0, 100.0)),
            visual("flat", at(10.0, 10.0, 100.0, 0.0)),
        ],
    )]);
    let f = found(&mut s, "REPORT_VISUAL_OFF_PAGE");
    let names: Vec<&str> = f.iter().map(|x| x["object"].as_str().unwrap()).collect();
    assert_eq!(names, ["right", "away"], "{f:#?}");
    let z = found(&mut s, "REPORT_VISUAL_NO_SIZE");
    assert_eq!(z.len(), 1, "{z:#?}");
    assert_eq!(z[0]["object"], "flat");
    for x in &f {
        fix(&mut s, x);
    }
    assert!(found(&mut s, "REPORT_VISUAL_OFF_PAGE").is_empty());
    let r = s.report.as_ref().unwrap();
    let away = r.pages[0].visuals.iter().find(|v| v.name == "away").unwrap();
    assert!(away.position.width <= 1280.0 && away.position.x + away.position.width <= 1280.0);
}

#[test]
fn the_rules_are_selected_like_the_others() {
    let mut s = with_report(vec![page(
        "p1",
        "Overview",
        vec![visual("flat", at(0.0, 0.0, 0.0, 0.0))],
    )]);
    let v = run(
        &mut s,
        "model.analyze",
        json!({"default_rules": false, "all_rules": true}),
    );
    let rules: Vec<&str> = v["rules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["rule_id"].as_str().unwrap())
        .collect();
    assert!(
        rules.contains(&"MODEL_SORT_BY_CYCLE") && rules.contains(&"REPORT_VISUAL_NO_SIZE"),
        "{rules:?}"
    );
    // model_rules off keeps the layout rules; report_rules off keeps the model ones
    let v = run(
        &mut s,
        "model.analyze",
        json!({"default_rules": false, "model_rules": false, "all_rules": true}),
    );
    assert!(v["rules"].to_string().contains("REPORT_VISUAL_NO_SIZE"));
    assert!(!v["rules"].to_string().contains("MODEL_SORT_BY_CYCLE"));
    let v = run(
        &mut s,
        "model.analyze",
        json!({"default_rules": false, "report_rules": false, "all_rules": true}),
    );
    assert!(!v["rules"].to_string().contains("REPORT_VISUAL_NO_SIZE"));
    assert!(v["rules"].to_string().contains("MODEL_SORT_BY_CYCLE"));
    // by id and by severity
    let v = run(
        &mut s,
        "model.analyze",
        json!({"default_rules": false, "rule_ids": ["REPORT_VISUAL_NO_SIZE"]}),
    );
    assert_eq!(v["summary"]["rules"], 1, "{:#}", v["rules"]);
    assert_eq!(v["summary"]["findings"], 1);
    let v = run(
        &mut s,
        "model.analyze",
        json!({"default_rules": false, "severity_min": "error", "all_rules": true}),
    );
    assert!(!v["rules"].to_string().contains("REPORT_VISUAL_NO_SIZE"));
    assert_eq!(v["summary"]["findings"], 0, "{:#}", v["findings"]);
}

/// What is computed from a table keeps the values of every row: a role that filters the table shows them again where
/// none of its filters reaches.
#[test]
fn calculated_data_that_a_role_filters_elsewhere_is_told() {
    let calculated = |name: &str, dax: &str| {
        json!({"name": name, "columns": [{"type": "calculatedTableColumn", "name": "Key", "dataType": "int64",
            "sourceColumn": "[Key]"}],
            "partitions": [{"name": name, "source": {"type": "calculated", "expression": dax}}]})
    };
    let model = |roles: Value| {
        let mut m = star(Vec::new());
        let tables = m["tables"].as_array_mut().unwrap();
        for t in tables.iter_mut() {
            match t["name"].as_str().unwrap() {
                "Category" => t["columns"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"type": "calculated",
                    "name": "Sold", "dataType": "int64", "expression": "[Rows of sales]"})),
                // (the filter of its category reaches it)
                "Sales" => t["columns"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"type": "calculated",
                    "name": "Category of it", "dataType": "int64", "expression": "RELATED(Category[Key])"})),
                _ => {}
            }
        }
        tables[0]["measures"] = json!([{"name": "Rows of sales", "expression": "COUNTROWS(Sales)"}]);
        tables.push(calculated(
            "Copy",
            "SELECTCOLUMNS(Product, \"Key\", Product[Key])",
        ));
        tables.push(calculated("Apart", "DATATABLE(\"Key\", INTEGER, {{1}})"));
        m["roles"] = roles;
        m
    };
    let role = |name: &str, table: &str| {
        json!({"name": name, "modelPermission": "read",
               "tablePermissions": [{"name": table, "filterExpression": format!("{table}[Key] = 1")}]})
    };
    let rule = "MODEL_CALCULATED_DATA_SHOWN_TO_ROLES";
    let told = |roles: Value| -> Vec<(String, Value)> {
        let f = found(&mut opened(model(roles)), rule);
        f.iter()
            .map(|f| {
                (
                    f["object"].as_str().unwrap().to_string(),
                    f["location"]["roles"].clone(),
                )
            })
            .collect()
    };
    assert_eq!(told(json!([])), []);
    // a filter of the category reaches the products and the sales: `Copy` has them all
    let category = role("One category", "Category");
    assert_eq!(
        told(json!([category])),
        [("Copy".into(), json!(["One category"]))]
    );
    // one of the products leaves the categories whole, with what each sold
    let product = role("One product", "Product");
    let mut both = told(json!([category, product]));
    both.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        both,
        [
            ("Category[Sold]".into(), json!(["One product"])),
            ("Copy".into(), json!(["One category", "One product"])),
        ]
    );
    // filtered as well, it shows nothing more
    let mut whole = category.clone();
    whole["tablePermissions"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "Copy", "filterExpression": "Copy[Key] = 1"}));
    assert_eq!(told(json!([whole])), []);
}
