//! Three tasks an agent does with the tools alone, on synthetic data: a sales report of four pages
//! from CSV files, a finance report with time intelligence and a matrix, and the correction of an
//! existing project. The calls are those an agent makes from the tools' descriptions, with the
//! everyday names it writes at first; each must succeed the first time.

use serde_json::{Value, json};

use crate::{Server, handle, tempdir::TempDir};

/// An agent at work: its calls, and the characters it was given to read.
pub(super) struct Agent {
    server: Server,
    pub(super) calls: usize,
    pub(super) read: usize,
}

impl Agent {
    pub(super) fn new() -> Self {
        Self {
            server: Server::new(),
            calls: 0,
            read: 0,
        }
    }

    pub(super) fn call(&mut self, name: &str, args: &Value) -> (bool, Value) {
        let msg = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                         "params": {"name": name, "arguments": args}});
        let reply: Value =
            serde_json::from_str(&handle(&mut self.server, &msg.to_string()).unwrap()).unwrap();
        let result = &reply["result"];
        let text = result["content"][0]["text"].as_str().unwrap();
        self.calls += 1;
        self.read += text.len();
        assert!(
            text.len() < 20_000,
            "{name} {args} gave {} characters",
            text.len()
        );
        (result["isError"] == true, result["structuredContent"].clone())
    }

    /// A call that must succeed.
    pub(super) fn ok(&mut self, name: &str, args: Value) -> Value {
        let (failed, v) = self.call(name, &args);
        assert!(!failed, "{name} {args}: {v}");
        v
    }

    /// A call that must fail; what it says.
    pub(super) fn refused(&mut self, name: &str, args: Value) -> String {
        let (failed, v) = self.call(name, &args);
        assert!(failed, "{name} {args}: {v}");
        v.to_string()
    }

    /// Every visual of the page is drawn, with the data it is bound to.
    pub(super) fn drawn(&mut self, page: &str, dir: &TempDir) {
        let out = dir.path().join("page.png");
        let r = self.ok("render_page", json!({"page": page, "out": out.to_str().unwrap()}));
        for v in r["pages"][0]["visuals"].as_array().unwrap() {
            assert_eq!(v["status"], "drawn", "{page}: {v}");
            assert!(v["data"] == "ok" || v["data"] == "partial_blank", "{page}: {v}");
        }
        assert_eq!(r["pages"][0]["visuals_without_data"], 0, "{r}");
    }

    pub(super) fn valid(&mut self) {
        assert_eq!(self.ok("validate_model", json!({}))["valid"], true);
        assert_eq!(self.ok("validate_report", json!({}))["valid"], true);
    }
}

pub(super) fn csv(dir: &TempDir, name: &str, text: &str) -> String {
    let path = dir.path().join(name);
    std::fs::write(&path, text).unwrap();
    path.to_str().unwrap().to_string()
}

const PRODUCTS: &str = "ProductKey,Product,Category\n1,Road,Bikes\n2,Trail,Bikes\n3,Shell,Helmets\n";

/// The model of the sales report, held in memory.
pub(super) fn sales_model(a: &mut Agent, dir: &TempDir) {
    let mut sales = String::from("OrderDate,ProductKey,CustomerKey,Amount,Cost\n");
    for i in 0..96 {
        sales.push_str(&format!(
            "{}-{:02}-15,{},{},{}.5,{}\n",
            2024 + i / 48,
            i % 12 + 1,
            i % 3 + 1,
            i % 8 + 1,
            100 + i,
            60 + i
        ));
    }
    let mut customers = String::from("CustomerKey,Customer,Region\n");
    for i in 1..=8 {
        customers.push_str(&format!("{i},Customer {i},{}\n", ["North", "South"][i % 2]));
    }
    a.ok("new_model", json!({"name": "Sales"}));
    for (name, text) in [
        ("Sales", sales.as_str()),
        ("Products", PRODUCTS),
        ("Customers", &customers),
    ] {
        let path = csv(dir, &format!("{name}.csv"), text);
        a.ok("import_table", json!({"name": name, "csv": path}));
    }
    a.ok(
        "add_relationship",
        json!({"from": "Sales[ProductKey]", "to": "Products[ProductKey]"}),
    );
    a.ok("add_date_table", json!({"relate_to": ["Sales[OrderDate]"]}));
    for (name, dax) in [
        ("Total Sales", "SUM(Sales[Amount])"),
        ("Margin", "[Total Sales] - SUM(Sales[Cost])"),
        ("Orders", "COUNTROWS(Sales)"),
    ] {
        a.ok(
            "add_measure",
            json!({"table": "Sales", "name": name, "expression": dax, "format_string": "#,0"}),
        );
    }
}

pub(super) fn visual(page: &str, kind: &str, at: [i32; 4], fields: &[(&str, &str)]) -> Value {
    let fields: Vec<Value> = fields
        .iter()
        .map(|(r, f)| json!({"role": r, "field": f}))
        .collect();
    json!({"page": page, "visual_type": kind, "x": at[0], "y": at[1], "width": at[2], "height": at[3],
           "title": format!("{page}: {kind}"), "fields": fields})
}

#[test]
fn a_sales_report_of_four_pages_from_csv_files() {
    let dir = TempDir::new("agent-sales");
    let mut a = Agent::new();
    sales_model(&mut a, &dir);
    a.ok(
        "add_relationship",
        json!({"from": "Sales[CustomerKey]", "to": "Customers[CustomerKey]"}),
    );
    let pages = ["Overview", "Products", "Customers", "Details"];
    let r = a.ok("new_report", json!({"pages": pages}));
    assert_eq!(r["pages"].as_array().unwrap().len(), pages.len());
    // the names an agent writes: a visual by its everyday name, a role by its caption, a measure
    // without brackets
    for v in [
        visual(
            "Overview",
            "card",
            [20, 20, 300, 120],
            &[("Fields", "Total Sales")],
        ),
        visual(
            "Overview",
            "line chart",
            [20, 160, 1200, 500],
            &[("X-axis", "Date[Month Year]"), ("Values", "Margin")],
        ),
        visual(
            "Products",
            "bar chart",
            [20, 20, 600, 600],
            &[("Axis", "Products[Product]"), ("Values", "[Total Sales]")],
        ),
        visual(
            "Products",
            "donut",
            [640, 20, 600, 600],
            &[("Legend", "Products[Category]"), ("Values", "[Total Sales]")],
        ),
        visual(
            "Customers",
            "slicer",
            [20, 20, 200, 200],
            &[("Field", "Customers[Region]")],
        ),
        visual(
            "Customers",
            "clusteredColumnChart",
            [240, 20, 1000, 600],
            &[("Category", "Customers[Region]"), ("Y", "[Orders]")],
        ),
        visual(
            "Details",
            "table",
            [20, 20, 1200, 600],
            &[
                ("Columns", "Date[Year]"),
                ("Values", "Products[Product]"),
                ("Values", "[Total Sales]"),
            ],
        ),
    ] {
        a.ok("add_visual", v);
    }
    a.valid();
    // the charts by month have their values before any save or refresh
    for page in pages {
        a.drawn(page, &dir);
    }
    a.ok(
        "new_project",
        json!({"dir": dir.path().join("out").to_str().unwrap(), "name": "Sales"}),
    );
    a.drawn("Overview", &dir);
    eprintln!("sales report: {} calls, {} characters", a.calls, a.read);
}

#[test]
fn a_finance_report_with_time_intelligence_and_a_matrix() {
    let dir = TempDir::new("agent-finance");
    let mut a = Agent::new();
    let mut ledger = String::from("Date,AccountKey,Amount\n");
    for i in 0..72 {
        ledger.push_str(&format!(
            "{}-{:02}-28,{},{}\n",
            2024 + i / 36,
            i % 12 + 1,
            i % 3 + 1,
            100 + i
        ));
    }
    a.ok("new_model", json!({"name": "Finance"}));
    let path = csv(&dir, "ledger.csv", &ledger);
    a.ok("import_table", json!({"name": "Ledger", "csv": path}));
    let accounts =
        "AccountKey,Account,Type,Sign\n1,Revenue,Income,1\n2,Salaries,Expense,-1\n3,Rent,Expense,-1\n";
    a.ok("import_table", json!({"name": "Accounts", "csv": accounts}));
    let swapped = a.refused(
        "add_relationship",
        json!({"from": "Accounts[AccountKey]", "to": "Ledger[AccountKey]"}),
    );
    assert!(swapped.contains("swap `from` and `to`"), "{swapped}");
    a.ok(
        "add_relationship",
        json!({"from": "Ledger[AccountKey]", "to": "Accounts[AccountKey]"}),
    );
    a.ok("add_date_table", json!({"relate_to": ["Ledger[Date]"]}));
    for (name, dax) in [
        ("Net", "SUMX(Ledger, Ledger[Amount] * RELATED(Accounts[Sign]))"),
        ("Net YTD", "TOTALYTD([Net], 'Date'[Date])"),
        ("Net PY", "CALCULATE([Net], SAMEPERIODLASTYEAR('Date'[Date]))"),
    ] {
        a.ok(
            "add_measure",
            json!({"table": "Ledger", "name": name, "expression": dax}),
        );
    }
    a.ok("new_report", json!({"pages": ["Income statement"]}));
    a.ok(
        "add_visual",
        visual(
            "Income statement",
            "matrix",
            [20, 20, 1200, 320],
            &[
                ("Rows", "Accounts[Type]"),
                ("Rows", "Accounts[Account]"),
                ("Columns", "Date[Year]"),
                ("Values", "Net"),
            ],
        ),
    );
    a.ok(
        "add_visual",
        visual(
            "Income statement",
            "lineChart",
            [20, 360, 1200, 320],
            &[
                ("Category", "Date[Month Year]"),
                ("Y", "[Net YTD]"),
                ("Y", "[Net PY]"),
            ],
        ),
    );
    a.valid();
    a.drawn("Income statement", &dir);
    // last year's value is the year's before, read from the date table's rows
    let query = json!({"query": "EVALUATE SUMMARIZECOLUMNS('Date'[Year], \"n\", [Net], \"py\", [Net PY]) ORDER BY 'Date'[Year]"});
    let before = a.ok("evaluate_dax_query", query.clone());
    let rows = &before["results"][0]["rows"];
    assert_eq!(rows[1]["[py]"], rows[0]["[n]"], "{before}");
    assert!(rows[0]["[n]"].is_number(), "{before}");
    // a refresh computes the same date table
    a.ok(
        "new_project",
        json!({"dir": dir.path().join("out").to_str().unwrap(), "name": "Finance"}),
    );
    a.ok("refresh_model", json!({}));
    let after = a.ok("evaluate_dax_query", query);
    assert_eq!(after["results"][0]["rows"], *rows);
    assert_ne!(after["data_source"], before["data_source"]);
    eprintln!("finance report: {} calls, {} characters", a.calls, a.read);
}

#[test]
fn an_existing_project_corrected() {
    let dir = TempDir::new("agent-correct");
    let mut a = Agent::new();
    // the project to correct: the customers' key goes to the products
    sales_model(&mut a, &dir);
    a.ok(
        "run_command",
        json!({"command": "relationship.remove", "params": {"from": "Sales[ProductKey]", "to": "Products[ProductKey]"}}),
    );
    a.ok(
        "add_relationship",
        json!({"from": "Sales[CustomerKey]", "to": "Products[ProductKey]"}),
    );
    a.ok("new_report", json!({"pages": ["Overview"]}));
    a.ok(
        "add_visual",
        visual("Overview", "card", [20, 20, 300, 120], &[("Values", "[Orders]")]),
    );
    a.ok(
        "new_project",
        json!({"dir": dir.path().join("p").to_str().unwrap(), "name": "Sales"}),
    );

    let mut a = Agent::new();
    let path = dir.path().join("p").join("Sales.pbip");
    a.ok("open_file", json!({"path": path.to_str().unwrap()}));
    a.ok("model_summary", json!({}));
    a.ok(
        "set_measure",
        json!({"name": "Orders", "new_name": "Order Count", "update_report": true}),
    );
    // the one to correct is said when another is named
    let other = a.refused(
        "set_relationship",
        json!({"from": "Sales[CustomerKey]", "to": "Customers[CustomerKey]"}),
    );
    assert!(other.contains("is related to Products[ProductKey]"), "{other}");
    a.ok(
        "set_relationship",
        json!({"from": "Sales[CustomerKey]", "to": "Products[ProductKey]", "new_to": "Customers[CustomerKey]"}),
    );
    a.ok(
        "add_relationship",
        json!({"from": "Sales[ProductKey]", "to": "Products[ProductKey]"}),
    );
    a.ok("add_page", json!({"display_name": "Regions"}));
    a.ok(
        "add_visual",
        visual(
            "Regions",
            "bar chart",
            [20, 20, 1200, 600],
            &[("Category", "Customers[Region]"), ("Values", "Order Count")],
        ),
    );
    a.valid();
    a.drawn("Overview", &dir);
    a.drawn("Regions", &dir);
    a.ok("save", json!({}));
    a.ok("open_file", json!({"path": path.to_str().unwrap()}));
    let model = a.ok("model_summary", json!({})).to_string();
    assert!(
        model.contains("Order Count") && !model.contains("\"Orders\""),
        "{model}"
    );
    eprintln!("correction: {} calls, {} characters", a.calls, a.read);
}

/// What a failed call says is enough for the next one to succeed.
#[test]
fn a_refusal_says_what_to_write() {
    let dir = TempDir::new("agent-refusals");
    let mut a = Agent::new();
    sales_model(&mut a, &dir);
    a.ok("new_report", json!({"pages": ["P"]}));
    // a column without its table
    let e = a.refused(
        "add_visual",
        visual("P", "slicer", [0, 0, 200, 200], &[("Values", "Region")]),
    );
    assert!(e.contains("did you mean Customers[Region]?"), "{e}");
    // a chart with two value roles does not guess
    let e = a.refused(
        "add_visual",
        visual("P", "scatter", [0, 0, 200, 200], &[("Values", "[Margin]")]),
    );
    assert!(e.contains("did you mean `Y`?"), "{e}");
    // nothing was added by the refused calls
    assert_eq!(a.ok("report_summary", json!({}))["visual_count"], 0);
    // a rename that leaves the report behind says how to redo it
    a.ok(
        "add_visual",
        visual("P", "card", [0, 0, 200, 200], &[("Values", "Margin")]),
    );
    let r = a.ok("set_measure", json!({"name": "Margin", "new_name": "Gross"}));
    assert!(r["report"]["hint"].as_str().unwrap().contains("edit.undo"), "{r}");
    a.ok("run_command", json!({"command": "edit.undo"}));
    a.ok(
        "set_measure",
        json!({"name": "Margin", "new_name": "Gross", "update_report": true}),
    );
    assert_eq!(a.ok("validate_report", json!({}))["valid"], true);
}

/// A calculated table evaluated before any refresh follows the measures it reads.
#[test]
fn a_calculated_table_in_memory_follows_an_edited_measure() {
    let dir = TempDir::new("agent-calculated");
    let mut a = Agent::new();
    sales_model(&mut a, &dir);
    let dax = "ADDCOLUMNS(VALUES(Products[Category]), \"n\", [Orders])";
    a.ok("import_table", json!({"name": "ByCategory", "dax": dax}));
    let query = json!({"query": "EVALUATE ROW(\"x\", SUM(ByCategory[n]))"});
    let read =
        |a: &mut Agent| a.ok("evaluate_dax_query", query.clone())["results"][0]["rows"][0]["[x]"].clone();
    let before = read(&mut a).as_f64().unwrap();
    a.ok(
        "set_measure",
        json!({"name": "Orders", "expression": "2 * COUNTROWS(Sales)"}),
    );
    assert_eq!(read(&mut a).as_f64().unwrap(), 2.0 * before);
}
