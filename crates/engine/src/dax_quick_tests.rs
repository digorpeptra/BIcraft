//! `daxq.quick_query` and `daxq.column_statistics` (G190): the queries they write run through
//! `dax.evaluate`, and bad params are refused.

use serde_json::{Value, json};

use crate::Session;

/// Sales(Category, Amount) of four rows, one Amount blank, and a measure Total.
fn session() -> Session {
    let mut s = Session::new();
    let sales =
        r#"#table({"Category", "Amount"}, {{"Wheels", 100}, {"Toys", 5}, {"Toys", null}, {"Games", 20}})"#;
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Category", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Twice", "expression": "[Total] * 2"}),
        ),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s
}

/// The rows of the first EVALUATE of `query`.
fn rows(s: &mut Session, query: &str) -> Vec<Value> {
    let r = s
        .execute("dax.evaluate", &json!({"query": query}))
        .unwrap_or_else(|e| panic!("{e}\n{query}"));
    r["results"][0]["rows"].as_array().cloned().unwrap_or_default()
}

#[test]
fn each_quick_query_runs_and_answers_what_its_menu_item_says() {
    let mut s = session();
    let q = |s: &mut Session, p: Value| -> String {
        let r = s
            .execute("daxq.quick_query", &p)
            .unwrap_or_else(|e| panic!("{p}: {e}"));
        r["query"].as_str().unwrap().to_string()
    };
    let top = q(&mut s, json!({"kind": "top_rows", "table": "sales"}));
    assert_eq!(rows(&mut s, &top).len(), 4);
    let distinct = q(
        &mut s,
        json!({"kind": "distinct_values", "table": "Sales", "column": "Category"}),
    );
    let got: Vec<Value> = rows(&mut s, &distinct)
        .iter()
        .map(|r| r["Sales[Category]"].clone())
        .collect();
    assert_eq!(got, [json!("Games"), json!("Toys"), json!("Wheels")]);
    let total = q(&mut s, json!({"kind": "evaluate_measure", "measure": "Total"}));
    assert_eq!(rows(&mut s, &total)[0]["[Total]"], json!(125.0));
    // the Define kinds are dax.define_query's queries
    let all = q(&mut s, json!({"kind": "define_measures", "table": "Sales"}));
    let defined = s.execute("dax.define_query", &json!({"table": "Sales"})).unwrap();
    assert_eq!(all, defined["query"].as_str().unwrap());
    let refs = q(
        &mut s,
        json!({"kind": "define_with_references", "measure": "Twice"}),
    );
    assert!(
        refs.contains("MEASURE 'Sales'[Total]") && refs.contains("MEASURE 'Sales'[Twice]"),
        "{refs}"
    );
    assert_eq!(rows(&mut s, &refs)[0]["[Twice]"], json!(250.0));
}

#[test]
fn column_statistics_count_the_rows_values_and_blanks() {
    let mut s = session();
    let r = s
        .execute(
            "daxq.column_statistics",
            &json!({"table": "Sales", "column": "Amount"}),
        )
        .unwrap();
    let names: Vec<&str> = r["statistics"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let row = rows(&mut s, r["query"].as_str().unwrap()).remove(0);
    assert_eq!(row["[Rows]"], json!(4));
    assert_eq!(row["[Blank rows]"], json!(1));
    assert_eq!(row["[Min]"], json!(5.0));
    assert_eq!(row["[Max]"], json!(100.0));
    assert!(names.contains(&"Average"), "{names:?}");
    // a text column: no min, max or average
    let r = s
        .execute(
            "daxq.column_statistics",
            &json!({"table": "Sales", "column": "Category"}),
        )
        .unwrap();
    let row = rows(&mut s, r["query"].as_str().unwrap()).remove(0);
    assert_eq!(row["[Distinct values]"], json!(3));
    assert!(
        row.get("[Average]").is_none() && row.get("[Min]").is_none(),
        "{row}"
    );
}

#[test]
fn the_quick_queries_refuse_what_they_cannot_write() {
    let mut s = session();
    for (id, p) in [
        ("daxq.quick_query", json!({"kind": "top_rows"})),
        ("daxq.quick_query", json!({"kind": "top_rows", "table": "Nope"})),
        (
            "daxq.quick_query",
            json!({"kind": "distinct_values", "table": "Sales"}),
        ),
        (
            "daxq.quick_query",
            json!({"kind": "distinct_values", "table": "Sales", "column": "Nope"}),
        ),
        (
            "daxq.quick_query",
            json!({"kind": "evaluate_measure", "measure": "Nope"}),
        ),
        ("daxq.quick_query", json!({"kind": "sideways", "table": "Sales"})),
        (
            "daxq.quick_query",
            json!({"kind": "top_rows", "table": "Sales", "extra": 1}),
        ),
        ("daxq.column_statistics", json!({"table": "Sales"})),
        (
            "daxq.column_statistics",
            json!({"table": "Sales", "column": "Nope"}),
        ),
    ] {
        assert!(s.execute(id, &p).is_err(), "{id} {p}");
    }
    // read-only: no undo step
    let before = s.revision;
    s.execute("daxq.quick_query", &json!({"kind": "top_rows", "table": "Sales"}))
        .unwrap();
    assert_eq!(s.revision, before);
}

/// The session with `Tax` (documented), `Net` calling it, and `TopTwo` returning a table.
fn with_functions() -> Session {
    let mut s = session();
    for (name, expression, description) in [
        (
            "Tax",
            "(amount : NUMERIC, rate : NUMERIC = 0.1) => amount * rate",
            "The tax\n@param {NUMERIC} amount - before tax",
        ),
        ("Net", "(m : MEASUREREF, label : STRING) => m - Tax(m)", ""),
        ("TopTwo", "(t : TABLEREF) => TOPN(2, t)", ""),
    ] {
        let p = json!({"name": name, "expression": expression, "description": description});
        s.execute("function.add", &p).unwrap_or_else(|e| panic!("{e}"));
    }
    s
}

fn quick(s: &mut Session, p: Value) -> String {
    let r = s
        .execute("daxq.quick_query", &p)
        .unwrap_or_else(|e| panic!("{p}: {e}"));
    r["query"].as_str().unwrap().to_string()
}

/// G97: every quick query of a function runs, with an argument of the kind each parameter
/// takes; the define kinds carry the definitions, the called functions first, and doc comments.
#[test]
fn the_quick_queries_of_a_function_run() {
    let mut s = with_functions();
    let q = quick(&mut s, json!({"kind": "evaluate_function", "function": "tax"}));
    assert!(!q.contains("DEFINE"), "{q}");
    assert_eq!(rows(&mut s, &q)[0]["[Tax]"], json!(0.1));
    // a table function is evaluated as a table
    let q = quick(&mut s, json!({"kind": "evaluate_function", "function": "TopTwo"}));
    assert_eq!(rows(&mut s, &q).len(), 2, "{q}");
    let q = quick(&mut s, json!({"kind": "define_function", "function": "Net"}));
    assert!(q.contains("FUNCTION Net") && !q.contains("FUNCTION Tax"), "{q}");
    assert_eq!(rows(&mut s, &q)[0]["[Net]"], json!(112.5));
    let q = quick(
        &mut s,
        json!({"kind": "define_function_with_references", "function": "Net"}),
    );
    let (tax, net) = (q.find("FUNCTION Tax").unwrap(), q.find("FUNCTION Net").unwrap());
    assert!(tax < net && !q.contains("FUNCTION TopTwo"), "{q}");
    assert!(q.contains("/// @param {NUMERIC} amount - before tax\n"), "{q}");
    assert_eq!(rows(&mut s, &q)[0]["[Net]"], json!(112.5));
    let q = quick(&mut s, json!({"kind": "define_functions"}));
    assert_eq!(q.matches("FUNCTION ").count(), 3, "{q}");
    rows(&mut s, &q);
    // a new one: a name the model does not have, saved by Update model with its description
    let q = quick(&mut s, json!({"kind": "define_new_function"}));
    assert_eq!(rows(&mut s, &q).len(), 1);
    let r = s.execute("dax.apply_define", &json!({"query": q})).unwrap();
    assert_eq!(r["added"], 1, "{r}");
    let again = quick(&mut s, json!({"kind": "define_new_function"}));
    assert!(again.contains("FUNCTION NewFunction2"), "{again}");
    for p in [
        json!({"kind": "evaluate_function"}),
        json!({"kind": "define_function", "function": "Nope"}),
    ] {
        assert!(s.execute("daxq.quick_query", &p).is_err(), "{p}");
    }
}

/// G97: a function that needs an object the model does not have says which.
#[test]
fn a_function_that_cannot_be_called_says_why() {
    let mut s = with_functions();
    let p = json!({"name": "OnCal", "expression": "(k : CALENDARREF) => NAMEOF(k)"});
    s.execute("function.add", &p).unwrap();
    let e = s
        .execute(
            "daxq.quick_query",
            &json!({"kind": "evaluate_function", "function": "OnCal"}),
        )
        .unwrap_err();
    assert!(e.contains("calendar") && e.contains("`k`"), "{e}");
}
