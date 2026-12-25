//! Six bad projects an agent is given to repair, each repaired by a script of the calls it makes
//! from the tools' descriptions and answers alone: references broken by renames, totals wrong
//! from a many-to-many relationship, slow measures, a page nobody can read, a model without a
//! date table, sources that moved.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::agent_tasks_tests::{Agent, csv, sales_model, visual};
use crate::tempdir::TempDir;

/// The agent's report of its work, for the counts of docs/gaps-open.md (G602).
fn count(what: &str, a: &Agent) {
    eprintln!("{what}: {} calls, {} characters", a.calls, a.read);
}

fn run(a: &mut Agent, command: &str, params: Value) -> Value {
    a.ok("run_command", json!({"command": command, "params": params}))
}

fn measure(a: &mut Agent, name: &str, dax: &str) {
    a.ok(
        "add_measure",
        json!({"table": "Sales", "name": name, "expression": dax, "format_string": "#,0.0"}),
    );
}

/// The project saved in `dir`; its `.pbip`.
fn saved(a: &mut Agent, dir: &TempDir) -> PathBuf {
    let to = dir.path().join("p");
    a.ok("new_project", json!({"dir": to.to_str().unwrap(), "name": "Bad"}));
    to.join("Bad.pbip")
}

/// An agent that has just opened the project.
fn opened(path: &Path) -> Agent {
    let mut a = Agent::new();
    a.ok("open_file", json!({"path": path.to_str().unwrap()}));
    a
}

/// The rows of a query.
fn rows(a: &mut Agent, query: &str) -> Value {
    a.ok("evaluate_dax_query", json!({"query": query}))["results"][0]["rows"].clone()
}

/// Every `file` under `dir` rewritten by `f`; at least one must change.
fn by_hand(dir: &Path, file: &str, f: &dyn Fn(&str) -> String) {
    fn each(dir: &Path, file: &str, f: &dyn Fn(&str) -> String) -> usize {
        let mut n = 0;
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                n += each(&p, file, f);
            } else if p.file_name().unwrap() == file {
                let before = std::fs::read_to_string(&p).unwrap();
                let after = f(&before);
                if after != before {
                    std::fs::write(&p, after).unwrap();
                    n += 1;
                }
            }
        }
        n
    }
    assert!(each(dir, file, f) > 0, "{file} did not change");
}

#[test]
fn references_broken_by_renames() {
    let dir = TempDir::new("repair-renames");
    let mut a = Agent::new();
    sales_model(&mut a, &dir);
    a.ok(
        "add_relationship",
        json!({"from": "Sales[CustomerKey]", "to": "Customers[CustomerKey]"}),
    );
    measure(
        &mut a,
        "North",
        "CALCULATE([Total Sales], Customers[Region] = \"North\")",
    );
    a.ok("new_report", json!({"pages": ["Overview"]}));
    a.ok(
        "add_visual",
        visual(
            "Overview",
            "bar chart",
            [20, 20, 600, 600],
            &[("Category", "Customers[Region]"), ("Values", "Total Sales")],
        ),
    );
    let path = saved(&mut a, &dir);
    // renamed in the model's files alone: a measure, a column and a table
    by_hand(dir.path(), "Sales.tmdl", &|t| {
        t.replace("measure 'Total Sales' =", "measure Revenue =")
            .replace("column Amount", "column 'Net Amount'")
    });
    by_hand(dir.path(), "Customers.tmdl", &|t| {
        t.replace("table Customers", "table Clients")
    });
    by_hand(dir.path(), "model.tmdl", &|t| {
        t.replace("ref table Customers", "ref table Clients")
    });
    by_hand(dir.path(), "relationships.tmdl", &|t| {
        t.replace("Customers.CustomerKey", "Clients.CustomerKey")
    });

    let mut a = opened(&path);
    let v = a.ok("validate_model", json!({}));
    assert_eq!(v["valid"], false);
    assert!(v["next"].as_str().unwrap().contains("model.replace_dax"), "{v}");
    let v = a.ok("validate_report", json!({}));
    assert!(v["next"].to_string().contains("report.rebind"), "{v}");
    a.ok("model_summary", json!({"expressions": true}));
    // [North] names two things that are gone: each is replaced by its own call
    let r = run(
        &mut a,
        "model.replace_dax",
        json!({"find": "[Total Sales]", "replace": "[Revenue]"}),
    );
    assert!(r["warnings"][0].as_str().unwrap().contains("Customers"), "{r}");
    a.ok(
        "batch",
        json!({"commands": [
            {"command": "model.replace_dax", "params": {"find": "Sales[Amount]", "replace": "Sales[Net Amount]"}},
            {"command": "model.replace_dax", "params": {"find": "Customers[", "replace": "Clients["}},
            // the measure as report.validate names it
            {"command": "report.rebind", "params": {"from": "[Total Sales]", "to": "[Revenue]"}},
            {"command": "report.rebind", "params": {"from": "Customers[Region]", "to": "Clients[Region]"}},
        ]}),
    );
    a.valid();
    a.drawn("Overview", &dir);
    a.ok("save", json!({}));
    count("renames", &a);
}

/// A replacement that breaks what was right is still refused, beside an expression already broken.
#[test]
fn a_replacement_adds_no_error() {
    let dir = TempDir::new("repair-replace");
    let mut a = Agent::new();
    sales_model(&mut a, &dir);
    a.ok(
        "add_measure",
        json!({"table": "Sales", "name": "Broken", "expression": "[Gone] + [Orders]", "force": true}),
    );
    let e = a.refused(
        "run_command",
        json!({"command": "model.replace_dax", "params": {"find": "[Orders]", "replace": "[Order]"}}),
    );
    assert!(e.contains("Broken") && e.contains("[Order]"), "{e}");
    // a calculated column reads no other table's column without RELATED, as model.validate says
    a.ok(
        "add_column",
        json!({"table": "Sales", "name": "Year", "expression": "YEAR(Sales[OrderDate])"}),
    );
    let params = json!({"find": "Sales[OrderDate]", "replace": "'Date'[Date]"});
    let e = a.refused(
        "run_command",
        json!({"command": "model.replace_dax", "params": params}),
    );
    assert!(e.contains("Year"), "{e}");
}

#[test]
fn totals_wrong_from_a_many_to_many_relationship() {
    let dir = TempDir::new("repair-many");
    let regions = ["North", "South", "West"];
    let mut sales = String::from("OrderDate,Region,Amount\n");
    for i in 0..72 {
        sales.push_str(&format!(
            "2025-{:02}-{:02},{},{}\n",
            i % 12 + 1,
            i % 27 + 1,
            regions[i % 3],
            100 + i
        ));
    }
    let mut targets = String::from("Month,Region,Target\n");
    for month in 1..=12 {
        for (i, r) in regions.iter().chain(&["East"]).enumerate() {
            targets.push_str(&format!(
                "2025-{month:02}-01,{r},{}\n",
                1000 + month * 10 + i * 100
            ));
        }
    }
    let mut a = Agent::new();
    a.ok("new_model", json!({"name": "Targets"}));
    for (name, text) in [("Sales", &sales), ("Targets", &targets)] {
        let path = csv(&dir, &format!("{name}.csv"), text);
        a.ok("import_table", json!({"name": name, "csv": path}));
    }
    a.ok("add_date_table", json!({"relate_to": ["Sales[OrderDate]"]}));
    a.ok(
        "add_relationship",
        json!({"from": "Targets[Region]", "to": "Sales[Region]", "from_cardinality": "many",
               "to_cardinality": "many", "cross_filter": "both"}),
    );
    measure(&mut a, "Total Sales", "SUM(Sales[Amount])");
    measure(&mut a, "Total Target", "SUM(Targets[Target])");
    a.ok("new_report", json!({"pages": ["Targets"]}));
    for (kind, at, group) in [
        ("matrix", [20, 20, 600, 600], ("Rows", "Date[Month Year]")),
        ("column chart", [640, 20, 600, 600], ("Category", "Sales[Region]")),
    ] {
        a.ok(
            "add_visual",
            visual(
                "Targets",
                kind,
                at,
                &[group, ("Values", "Total Sales"), ("Values", "Total Target")],
            ),
        );
    }
    let path = saved(&mut a, &dir);

    let by_month = "EVALUATE SUMMARIZECOLUMNS('Date'[Month Year], \"t\", [Total Target])";
    let sum = |rows: &Value| -> f64 {
        let list = rows.as_array().unwrap();
        list.iter().map(|r| r["[t]"].as_f64().unwrap()).sum()
    };
    let mut a = opened(&path);
    let v = a.ok("validate_model", json!({}));
    assert_eq!(v["valid"], true);
    assert_eq!(v["warnings"][0]["kind"], "many_to_many", "{v}");
    let total = rows(&mut a, "EVALUATE ROW(\"t\", [Total Target])")[0]["[t]"]
        .as_f64()
        .unwrap();
    assert_ne!(sum(&rows(&mut a, by_month)), total);
    a.ok(
        "batch",
        json!({"commands": [
            {"command": "relationship.remove", "params": {"from": "Targets[Region]", "to": "Sales[Region]"}},
            {"command": "table.import", "params": {"name": "Region",
                "dax": "DISTINCT(UNION(DISTINCT(Targets[Region]), DISTINCT(Sales[Region])))"}},
            {"command": "relationship.add", "params": {"from": "Sales[Region]", "to": "Region[Region]"}},
            {"command": "relationship.add", "params": {"from": "Targets[Region]", "to": "Region[Region]"}},
            {"command": "relationship.add", "params": {"from": "Targets[Month]", "to": "Date[Date]"}},
        ]}),
    );
    // the other table's column takes the place of one the model still has, when asked
    let params = json!({"from": "Sales[Region]", "to": "Region[Region]"});
    let e = a.refused(
        "run_command",
        json!({"command": "report.rebind", "params": params}),
    );
    assert!(e.contains("replace"), "{e}");
    run(
        &mut a,
        "report.rebind",
        json!({"from": "Sales[Region]", "to": "Region[Region]", "replace": true}),
    );
    assert_eq!(sum(&rows(&mut a, by_month)), total);
    let v = a.ok("validate_model", json!({}));
    assert!(v["warnings"].is_null(), "{v}");
    a.valid();
    a.drawn("Targets", &dir);
    a.ok("save", json!({}));
    count("many-to-many", &a);
}

#[test]
fn slow_measures() {
    let dir = TempDir::new("repair-slow");
    let mut sales = String::from("OrderDate,ProductKey,CustomerKey,Quantity,Price\n");
    for i in 0..3000 {
        sales.push_str(&format!(
            "{}-{:02}-{:02},{},{},{},{}\n",
            2024 + i % 2,
            i % 12 + 1,
            i % 28 + 1,
            i % 7 + 1,
            i % 150 + 1,
            i % 7 + 1,
            i % 97 + 5
        ));
    }
    let mut customers = String::from("CustomerKey,Customer,Region\n");
    for i in 1..=150 {
        customers.push_str(&format!("{i},Customer {i},{}\n", ["North", "South"][i % 2]));
    }
    let mut a = Agent::new();
    a.ok("new_model", json!({"name": "Slow"}));
    for (name, text) in [("Sales", &sales), ("Customers", &customers)] {
        let path = csv(&dir, &format!("{name}.csv"), text);
        a.ok("import_table", json!({"name": name, "csv": path}));
    }
    a.ok(
        "add_relationship",
        json!({"from": "Sales[CustomerKey]", "to": "Customers[CustomerKey]"}),
    );
    a.ok("add_date_table", json!({"relate_to": ["Sales[OrderDate]"]}));
    measure(&mut a, "Revenue", "SUMX(Sales, Sales[Quantity] * Sales[Price])");
    // each customer's rows found by reading them all, and a running total a day at a time
    measure(
        &mut a,
        "Big",
        "COUNTROWS(FILTER(Customers, SUMX(FILTER(Sales, Sales[CustomerKey] = Customers[CustomerKey]), \
         Sales[Quantity] * Sales[Price]) > 4000))",
    );
    measure(
        &mut a,
        "Running",
        "SUMX(FILTER(ALL('Date'), 'Date'[Date] <= MAX('Date'[Date])), CALCULATE([Revenue]))",
    );
    a.ok("new_report", json!({"pages": ["Slow"]}));
    for (kind, at, fields) in [
        (
            "table",
            [20, 20, 600, 600],
            [("Values", "Customers[Region]"), ("Values", "Big")],
        ),
        (
            "line chart",
            [640, 20, 600, 600],
            [("Category", "Date[Month Year]"), ("Values", "Running")],
        ),
    ] {
        a.ok("add_visual", visual("Slow", kind, at, &fields));
    }
    let path = saved(&mut a, &dir);

    let read = "EVALUATE SUMMARIZECOLUMNS('Date'[Month Year], \"b\", [Big], \"r\", [Running])";
    let work = |a: &mut Agent| -> u64 {
        let v = run(a, "perf.refresh", json!({"page": "Slow"}));
        let list = v["visuals"].as_array().unwrap();
        assert_eq!(list.len(), 2, "{v}");
        list.iter()
            .map(|e| {
                assert_eq!(e["status"], "ok", "{e}");
                assert!(e["detail"]["requests"].as_array().unwrap().len() <= 5, "{e}");
                e["detail"]["rows_materialized"].as_u64().unwrap()
            })
            .sum()
    };
    let mut a = opened(&path);
    let m = a.ok("model_summary", json!({"expressions": true}));
    assert!(m.to_string().contains("FILTER(Sales, Sales[CustomerKey]"), "{m}");
    run(&mut a, "perf.start", json!({}));
    let before = work(&mut a);
    let values = rows(&mut a, read);
    a.ok(
        "batch",
        json!({"commands": [
            {"command": "measure.set", "params": {"name": "Big",
                "expression": "COUNTROWS(FILTER(VALUES(Customers[CustomerKey]), [Revenue] > 4000))"}},
            {"command": "measure.set", "params": {"name": "Running",
                "expression": "CALCULATE([Revenue], FILTER(ALL('Date'[Date]), 'Date'[Date] <= MAX('Date'[Date])))"}},
        ]}),
    );
    let after = work(&mut a);
    assert!(after < before, "{after} rows read, {before} before");
    assert_eq!(rows(&mut a, read), values);
    a.valid();
    a.ok("save", json!({}));
    count("slow measures", &a);
}

#[test]
fn a_page_nobody_can_read() {
    let dir = TempDir::new("repair-page");
    let mut a = Agent::new();
    sales_model(&mut a, &dir);
    a.ok("new_report", json!({"pages": ["Overview"]}));
    for (kind, at, fields) in [
        ("card", [20, 20, 60, 30], vec![("Fields", "Total Sales")]),
        ("card", [60, 30, 300, 120], vec![("Fields", "Margin")]),
        (
            "line chart",
            [20, 160, 700, 300],
            vec![("Category", "Date[Month Year]"), ("Values", "Total Sales")],
        ),
        (
            "bar chart",
            [400, 250, 1000, 300],
            vec![("Category", "Products[Product]"), ("Values", "Total Sales")],
        ),
        (
            "table",
            [600, 500, 500, 400],
            vec![("Values", "Products[Product]"), ("Values", "Margin")],
        ),
    ] {
        a.ok("add_visual", visual("Overview", kind, at, &fields));
    }
    let r = a.ok("report_summary", json!({}));
    for v in r["pages"][0]["visuals"].as_array().unwrap() {
        let faint = json!({"font_size": 8, "color": "#F2F2F2"});
        let format = match v["visual_type"].as_str().unwrap() {
            "card" => json!({"data_labels": faint}),
            "lineChart" => json!({"x_axis": faint, "y_axis": faint}),
            _ => continue,
        };
        let mut params = json!({"page": "Overview", "visual": v["name"]});
        for (k, x) in format.as_object().unwrap() {
            params[k] = x.clone();
        }
        run(&mut a, "visual.format", params);
    }
    let path = saved(&mut a, &dir);
    // smaller than visual.format writes
    by_hand(dir.path(), "visual.json", &|t| t.replace("\"8D\"", "\"5D\""));

    let mut a = opened(&path);
    let v = a.ok("validate_report", json!({}));
    assert!(v["issues"].to_string().contains("too small to read"), "{v}");
    let next = v["next"].to_string();
    assert!(
        next.contains("page.arrange") && next.contains("report.contrast"),
        "{v}"
    );
    run(&mut a, "page.arrange", json!({"page": "Overview"}));
    let faint = run(&mut a, "report.contrast", json!({"failures_only": true}));
    assert_eq!(faint["passed"], false);
    let r = a.ok("report_summary", json!({}));
    let steps: Vec<Value> = r["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| {
            let name = v["name"].clone();
            let mut params = json!({"page": "Overview", "visual": name});
            match v["visual_type"].as_str()? {
                "card" => params["data_labels"] = json!({"font_size": 24, "color": "#252423"}),
                "lineChart" => {
                    params["x_axis"] = json!({"font_size": 10, "color": "#605E5C"});
                    params["y_axis"] = params["x_axis"].clone();
                }
                _ => return None,
            }
            Some(json!({"command": "visual.format", "params": params}))
        })
        .collect();
    a.ok("batch", json!({"commands": steps}));
    let faint = run(&mut a, "report.contrast", json!({"failures_only": true}));
    assert_eq!(faint["passed"], true, "{faint}");
    let v = a.ok("validate_report", json!({}));
    assert_eq!(v["warning_count"], 0, "{v}");
    assert!(v["next"].is_null(), "{v}");
    a.drawn("Overview", &dir);
    a.ok("save", json!({}));
    count("unreadable page", &a);
}

#[test]
fn a_model_without_a_date_table() {
    let dir = TempDir::new("repair-dates");
    let mut a = Agent::new();
    sales_model(&mut a, &dir);
    run(&mut a, "table.remove", json!({"name": "Date", "force": true}));
    measure(&mut a, "YTD", "TOTALYTD([Total Sales], Sales[OrderDate])");
    measure(
        &mut a,
        "PY",
        "CALCULATE([Total Sales], SAMEPERIODLASTYEAR(Sales[OrderDate]))",
    );
    a.ok(
        "add_column",
        json!({"table": "Sales", "name": "Year", "expression": "YEAR(Sales[OrderDate])"}),
    );
    a.ok("new_report", json!({"pages": ["Trend"]}));
    a.ok(
        "add_visual",
        visual(
            "Trend",
            "table",
            [20, 20, 600, 600],
            &[
                ("Values", "Sales[Year]"),
                ("Values", "Total Sales"),
                ("Values", "PY"),
            ],
        ),
    );
    let path = saved(&mut a, &dir);

    let mut a = opened(&path);
    let v = a.ok("validate_model", json!({}));
    let kinds: Vec<&str> = v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["time_intelligence_without_date_table"; 2], "{v}");
    let blank = rows(
        &mut a,
        "EVALUATE SUMMARIZECOLUMNS(Sales[Year], \"s\", [Total Sales], \"py\", [PY])",
    );
    assert!(blank[1]["[py]"].is_null(), "{blank}");
    a.ok("add_date_table", json!({"relate_to": ["Sales[OrderDate]"]}));
    run(
        &mut a,
        "model.replace_dax",
        json!({"find": "Sales[OrderDate]", "replace": "'Date'[Date]", "scope": {"kinds": ["measure"]}}),
    );
    run(
        &mut a,
        "report.rebind",
        json!({"from": "Sales[Year]", "to": "Date[Year]", "replace": true}),
    );
    let years = rows(
        &mut a,
        "EVALUATE SUMMARIZECOLUMNS('Date'[Year], \"s\", [Total Sales], \"py\", [PY]) ORDER BY 'Date'[Year]",
    );
    assert_eq!(years[1]["[py]"], years[0]["[s]"], "{years}");
    assert!(a.ok("validate_model", json!({}))["warnings"].is_null());
    a.valid();
    a.drawn("Trend", &dir);
    a.ok("save", json!({}));
    count("no date table", &a);
}

#[test]
fn sources_that_moved() {
    let dir = TempDir::new("repair-sources");
    let share = dir.path().join("share");
    std::fs::create_dir(&share).unwrap();
    // the products' file has another name, and one of its columns too
    std::fs::write(share.join("sales.csv"), "ProductKey,Amount\n1,10\n2,20\n1,30\n").unwrap();
    std::fs::write(
        share.join("products_v2.csv"),
        "ProductKey,Product Name\n1,Road\n2,Trail\n",
    )
    .unwrap();
    let query = |file: &str, column: &str, ty: &str| {
        format!(
            "let\n    Source = Csv.Document(File.Contents(\"C:\\Reports\\Data\\{file}\"), [Delimiter = \",\", \
             Encoding = 65001]),\n    Headers = Table.PromoteHeaders(Source, [PromoteAllScalars = \
             true]),\n    Typed = Table.TransformColumnTypes(Headers, {{{{\"ProductKey\", Int64.Type}}, \
             {{\"{column}\", {ty}}}}}, \"en-US\")\nin\n    Typed"
        )
    };
    let mut a = Agent::new();
    a.ok("new_model", json!({"name": "Moved"}));
    for (name, text, m) in [
        (
            "Sales",
            "ProductKey,Amount\n1,10\n",
            query("sales.csv", "Amount", "Int64.Type"),
        ),
        (
            "Products",
            "ProductKey,Product\n1,Road\n",
            query("products.csv", "Product", "type text"),
        ),
    ] {
        a.ok("import_table", json!({"name": name, "csv": text}));
        run(&mut a, "partition.set", json!({"table": name, "expression": m}));
    }
    a.ok(
        "add_relationship",
        json!({"from": "Sales[ProductKey]", "to": "Products[ProductKey]"}),
    );
    measure(&mut a, "Total", "SUM(Sales[Amount])");
    a.ok("new_report", json!({"pages": ["Overview"]}));
    a.ok(
        "add_visual",
        visual(
            "Overview",
            "bar chart",
            [20, 20, 1200, 600],
            &[("Category", "Products[Product]"), ("Values", "Total")],
        ),
    );
    let path = saved(&mut a, &dir);

    let mut a = opened(&path);
    let share = share.to_str().unwrap();
    let e = a.refused("refresh_model", json!({}));
    assert!(e.contains("C:\\\\Reports") || e.contains("C:\\Reports"), "{e}");
    // what every table's failure advises is said once
    assert_eq!(e.matches("data_root").count(), 1, "{e}");
    a.ok("list_sources", json!({}));
    a.ok(
        "rebase_sources",
        json!({"from": "C:\\Reports\\Data", "to": share}),
    );
    let e = a.refused("refresh_model", json!({"data_root": share}));
    assert!(e.contains("products.csv") && e.contains("sources.rebase"), "{e}");
    let moved = run(&mut a, "sources.list", json!({}));
    let old = moved["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["arguments"][0]["value"].as_str())
        .find(|p| p.ends_with("products.csv"))
        .unwrap()
        .to_string();
    a.ok(
        "rebase_sources",
        json!({"from": old, "to": old.replace("products.csv", "products_v2.csv")}),
    );
    // the column renamed in the file is named, not the key the step reads already
    let e = a.refused("refresh_model", json!({"data_root": share}));
    assert!(e.contains("closest column is `Product Name`"), "{e}");
    let step = json!({"kind": "rename_columns",
                      "renames": [{"column": "Product Name", "new_name": "Product"}]});
    let params = json!({"name": "Products", "after": "Headers", "step": step});
    let draft = run(&mut a, "query.apply_step", params.clone());
    assert_eq!(draft["applied"], false);
    assert!(
        draft["next"].as_str().unwrap().contains("partition.set"),
        "{draft}"
    );
    a.ok(
        "batch",
        json!({"commands": [
            {"command": "query.apply_step", "params": params},
            {"command": "partition.set", "params": {"table": "Products", "expression": {"$ref": "0.expression"}}},
        ]}),
    );
    a.ok("refresh_model", json!({"data_root": share}));
    let totals = rows(
        &mut a,
        "EVALUATE SUMMARIZECOLUMNS(Products[Product], \"t\", [Total])",
    );
    assert_eq!(totals.as_array().unwrap().len(), 2, "{totals}");
    a.valid();
    a.drawn("Overview", &dir);
    a.ok("save", json!({}));
    count("moved sources", &a);
}

/// A word no command is named after, or a name no command has, leads to the ones to use.
#[test]
fn a_command_looked_for_by_another_word_is_found() {
    let mut a = Agent::new();
    for (word, id) in [("many", "relationship.add"), ("overlap", "page.arrange")] {
        let v = a.ok("list_commands", json!({"filter": word}));
        let found = v["commands"].as_array().unwrap();
        assert!(found.iter().any(|c| c["id"] == id), "{word}: {v}");
    }
    let e = a.refused("run_command", json!({"command": "measure.list"}));
    assert!(e.contains("measure.get"), "{e}");
}

/// A query stopped by its budget names the measure asked for, which spent it, not the one that was
/// being read.
#[test]
fn a_spent_budget_names_the_measure_asked_for() {
    let mut a = Agent::new();
    a.ok("new_model", json!({"name": "Budget"}));
    a.ok("import_table", json!({"name": "Sales", "csv": "A\n1\n2\n"}));
    let inner = "SUMX(FILTER(GENERATESERIES(1, 900000), MOD([Value], 7) > RAND()), [Value] * RAND())";
    measure(&mut a, "Inner", inner);
    measure(
        &mut a,
        "Outer",
        "SUMX(GENERATESERIES(1, 1000), [Value] + [Inner] * RAND())",
    );
    let e = a.refused(
        "evaluate_dax_query",
        json!({"query": "EVALUATE ROW(\"x\", [Outer])", "timeout_ms": 400}),
    );
    assert!(e.contains("measure [Outer]") && !e.contains("[Inner]"), "{e}");
}
