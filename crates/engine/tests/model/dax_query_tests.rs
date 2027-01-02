//! Tests of `dax.evaluate` (M9.4). The engine oracle (values compared with Analysis Services) is
//! `query_oracle_matches_the_engine` below, over `tests/dax_queries`.

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::Session;

/// A session on the small literal model of the table-function tests (data from its DATATABLE
/// partitions, no stored data).
fn literal_session() -> Session {
    let mut s = Session::new();
    s.model = Some(bicraft_tmsl::read(include_str!("../table_functions/model.bim")).unwrap());
    s
}

fn eval(s: &mut Session, query: &str) -> Value {
    s.execute("dax.evaluate", &json!({ "query": query }))
        .unwrap_or_else(|e| panic!("{query}: {e}"))
}

fn err(s: &mut Session, query: &str) -> String {
    match s.execute("dax.evaluate", &json!({ "query": query })) {
        Ok(v) => panic!("{query}: expected an error, got {v}"),
        Err(e) => e,
    }
}

/// The oracle model saved as a PBIX (data in the DataModel), opened.
fn oracle_pbix(dir: &TempDir) -> Session {
    let bim = dir.path().join("model.bim");
    std::fs::write(&bim, include_str!("../dax_queries/model.bim")).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": bim})).unwrap();
    let pbix = dir.path().join("q.pbix");
    s.execute("file.save_as", &json!({"path": pbix})).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": pbix})).unwrap();
    s
}

#[test]
fn columns_rows_and_types() {
    let mut s = literal_session();
    let v = eval(
        &mut s,
        "EVALUATE SUMMARIZECOLUMNS(Product[Category], \"Total\", [Total], \"N\", COUNTROWS(Sales)) \
         ORDER BY Product[Category]",
    );
    assert_eq!(v["data_source"], "partitions");
    let r = &v["results"][0];
    assert_eq!(
        r["columns"],
        json!([
            {"name": "Product[Category]", "type": "string"},
            {"name": "[Total]", "type": "double"},
            {"name": "[N]", "type": "int64"},
        ])
    );
    // ProductKey 9 has no product: its sale goes to the blank row, sorted first.
    assert_eq!(
        r["rows"],
        json!([
            {"Product[Category]": null, "[Total]": 50.0, "[N]": 1},
            {"Product[Category]": "Toys", "[Total]": 75.0, "[N]": 4},
            {"Product[Category]": "Wheels", "[Total]": 750.0, "[N]": 4},
        ])
    );
    assert_eq!(r["row_count"], 3);
    assert_eq!(r["truncated"], false);
}

#[test]
fn dates_blanks_and_currency() {
    let mut s = literal_session();
    let v = eval(
        &mut s,
        "EVALUATE ROW(\"d\", DATE(2024, 2, 29), \"b\", BLANK(), \"c\", MAX(Product[Price]), \"t\", TRUE())",
    );
    let r = &v["results"][0];
    assert_eq!(
        r["rows"][0],
        json!({"[d]": "2024-02-29T00:00:00", "[b]": null, "[c]": 250.0, "[t]": true})
    );
    assert_eq!(r["columns"][0]["type"], "dateTime");
    assert_eq!(r["columns"][2]["type"], "decimal");
}

/// A Currency and a decimal number make a decimal number, also when that number has no fraction or is
/// blank (docs/formats/dax-functions.md, "Currency arithmetic"): the division after it keeps its
/// digits, where a Currency's result has four decimals.
#[test]
fn a_decimal_number_without_a_fraction_is_not_whole_beside_a_currency() {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Shop"})).unwrap();
    s.execute(
        "table.add",
        &json!({"name": "T", "partition": {"source_type": "calculated", "expression":
            "DATATABLE(\"K\", INTEGER, \"Sold\", DOUBLE, \"Units\", INTEGER, \"Cost\", CURRENCY, \
             {{1, 100, 3, 40}, {2, 50, 4, 21.5}, {3, BLANK(), 7, 10}})"}}),
    )
    .unwrap();
    let mut value = |e: &str| {
        let v = eval(&mut s, &format!("EVALUATE ROW(\"x\", {e})"));
        v["results"][0]["rows"][0]["[x]"].as_f64().unwrap()
    };
    let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-12, "{a} for {b}");
    // 150 - 71.5 over 150
    let rate = 78.5 / 150.0;
    close(value("DIVIDE(SUM(T[Sold]) - SUM(T[Cost]), SUM(T[Sold]))"), rate);
    close(
        value("VAR a = SUM(T[Sold]) VAR b = SUM(T[Cost]) VAR c = a - b RETURN DIVIDE(c, a)"),
        rate,
    );
    close(value("DIVIDE(SUMX(T, T[Sold] - T[Cost]), SUM(T[Sold]))"), rate);
    close(
        value("DIVIDE(SUMX(T, VAR a = T[Sold] RETURN a - T[Cost]), SUM(T[Sold]))"),
        rate,
    );
    close(value("DIVIDE(SUM(T[Cost]) + 2.0, 7)"), 73.5 / 7.0);
    // nothing sold: a blank decimal number
    close(
        value("CALCULATE(DIVIDE(SUM(T[Sold]) - SUM(T[Cost]), 7), T[K] = 3)"),
        -10.0 / 7.0,
    );
    // one of the results is a decimal number, a whole or a blank one beside it
    let kept = "- SUM(T[Cost]), SUM(T[Sold]))";
    close(
        value(&format!("DIVIDE(IF(SUM(T[Sold]) > 0, SUM(T[Sold]), 0) {kept}")),
        rate,
    );
    close(
        value(&format!("DIVIDE(IF(SUM(T[Sold]) > 0, SUM(T[Sold])) {kept}")),
        rate,
    );
    close(
        value(&format!("DIVIDE(SWITCH(1, 1, SUM(T[Sold]), 2, BLANK()) {kept}")),
        rate,
    );
    close(value(&format!("DIVIDE(COALESCE(SUM(T[Sold]), 0) {kept}")), rate);
    close(
        value("CALCULATE(DIVIDE(COALESCE(SUM(T[Sold]), 0) - SUM(T[Cost]), 7), T[K] = 3)"),
        -10.0 / 7.0,
    );
    // whole numbers leave a Currency, and so does a Currency's blank beside one
    close(value("DIVIDE(SUM(T[Cost]) - SUM(T[Units]), 7)"), 8.2143);
    close(
        value("DIVIDE(SUM(T[Cost]) + CALCULATE(SUM(T[Cost]), T[K] = 9), 7)"),
        10.2143,
    );
    close(
        value("DIVIDE(SUM(T[Cost]) + DIVIDE(CALCULATE(SUM(T[Cost]), T[K] = 9), 2), 7)"),
        10.2143,
    );
}

/// `DATEDIFF` between times a whole number of minutes apart: a date with a time is a double, whose
/// error at today's dates is larger than a billionth of a minute.
#[test]
fn minutes_between_exact_times_are_whole() {
    let mut s = literal_session();
    let v = eval(
        &mut s,
        "EVALUATE ROW(\"wrong\", COUNTROWS(FILTER(CROSSJOIN(SELECTCOLUMNS(GENERATESERIES(0, 1439), \"m\", [Value]), \
             SELECTCOLUMNS({5, 20, 60, 1500}, \"d\", [Value])), \
             VAR a = DATE(2024, 3, 9) + [m] / 1440 VAR b = DATE(2024, 3, 9) + ([m] + [d]) / 1440 \
             RETURN DATEDIFF(a, b, MINUTE) <> [d] || DATEDIFF(DATE(2024, 3, 9), b, HOUR) <> INT(([m] + [d]) / 60))))",
    );
    assert_eq!(v["results"][0]["rows"][0]["[wrong]"], Value::Null);
    // the boundaries crossed (https://learn.microsoft.com/dax/datediff-function-dax): from 0.6 s to
    // 1.4 s one second begins, from 1.4 s to 1.6 s none does
    let v = eval(
        &mut s,
        "EVALUATE VAR d = DATE(2024, 3, 9) RETURN ROW(\"one\", DATEDIFF(d + 0.6 / 86400, d + 1.4 / 86400, SECOND), \
                      \"none\", DATEDIFF(d + 1.4 / 86400, d + 1.6 / 86400, SECOND))",
    );
    assert_eq!(v["results"][0]["rows"][0], json!({"[one]": 1, "[none]": 0}));
}

#[test]
fn order_by_start_at_and_several_evaluates() {
    let mut s = literal_session();
    let v = eval(
        &mut s,
        "EVALUATE Product ORDER BY Product[Price] DESC START AT 100 \
         EVALUATE {1, 2} \
         EVALUATE SELECTCOLUMNS(Customer, \"Who\", Customer[Name]) ORDER BY [Who] DESC",
    );
    let results = v["results"].as_array().unwrap();
    assert_eq!(results.len(), 3);
    let names: Vec<&str> = results[0]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["Product[Product]"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Bike", "Kite", "Ball"]);
    assert_eq!(results[1]["columns"][0]["name"], "[Value]");
    assert_eq!(results[1]["rows"], json!([{"[Value]": 1}, {"[Value]": 2}]));
    assert_eq!(results[2]["rows"][0]["[Who]"], "Cid");
}

#[test]
fn query_definitions() {
    let mut s = literal_session();
    let v = eval(
        &mut s,
        "DEFINE \
           MEASURE Sales[Big] = CALCULATE([Total], Sales[Amount] >= 100) \
           MEASURE Sales[Total] = SUM(Sales[Amount]) * 2 \
           VAR Threshold = 100 \
           TABLE Cheap = FILTER(Product, Product[Price] < Threshold) \
           COLUMN Sales[Double Qty] = Sales[Qty] * 2 \
         EVALUATE ROW(\"Big\", [Big], \"Cheap\", COUNTROWS(Cheap), \"Q2\", SUM(Sales[Double Qty]))",
    );
    // The query's [Total] replaces the model's: [Big] doubles too.
    assert_eq!(
        v["results"][0]["rows"][0],
        json!({"[Big]": 1500.0, "[Cheap]": 2, "[Q2]": 34})
    );
    // Nothing is changed in the model.
    let m = s.model.as_ref().unwrap();
    let sales = m.tables.iter().find(|t| t.name == "Sales").unwrap();
    assert!(sales.columns.iter().all(|c| c.name != "Double Qty"));
    assert!(sales.measures.iter().all(|x| x.name != "Big"));
}

/// User-defined functions (Learn, "DAX user-defined functions"): the query's and the model's,
/// `val` parameters evaluated once in the caller's context, `expr` ones in the body's.
#[test]
fn user_defined_functions_are_evaluated() {
    let mut s = literal_session();
    let v = eval(
        &mut s,
        "DEFINE \
           FUNCTION AddTax = (amount : NUMERIC, rate : NUMERIC = 0.1) => amount * (1 + rate) \
           FUNCTION Twice = (x) => AddTax(x, 1) \
         EVALUATE ROW(\"a\", AddTax(10), \"b\", AddTax(10, 0.5), \"c\", Twice(3))",
    );
    // `Twice(3)` multiplies whole numbers: a whole number, as a variable holding one is (G205)
    assert_eq!(
        v["results"][0]["rows"][0],
        json!({"[a]": 11.0, "[b]": 15.0, "[c]": 6})
    );
    // a model function called by a model measure, with a lazy table and an eager one
    s.execute(
        "function.add",
        &json!({"name": "RowsAll", "expression": "(t : TABLE EXPR) => CALCULATE(COUNTROWS(t), ALL(Product))"}),
    )
    .unwrap();
    s.execute(
        "function.add",
        &json!({"name": "RowsNow", "expression": "(t : TABLE VAL) => CALCULATE(COUNTROWS(t), ALL(Product))"}),
    )
    .unwrap();
    s.execute(
        "measure.add",
        &json!({"table": "Sales", "name": "Lazy", "expression": "RowsAll(Sales)"}),
    )
    .unwrap();
    s.execute(
        "measure.add",
        &json!({"table": "Sales", "name": "Eager", "expression": "RowsNow(Sales)"}),
    )
    .unwrap();
    let v = eval(
        &mut s,
        "EVALUATE ROW(\"lazy\", CALCULATE([Lazy], Product[Category] = \"Toys\"), \
                      \"eager\", CALCULATE([Eager], Product[Category] = \"Toys\"))",
    );
    let row = &v["results"][0]["rows"][0];
    assert_eq!(row["[eager]"], 4, "{row}");
    assert_eq!(row["[lazy]"], 9, "{row}");
}

#[test]
fn orphan_keys_and_treatas() {
    let mut s = literal_session();
    let v = eval(
        &mut s,
        "EVALUATE EXCEPT(VALUES(Sales[ProductKey]), VALUES(Product[ProductKey])) \
         EVALUATE FILTER(Sales, ISBLANK(RELATED(Product[Product]))) \
         EVALUATE SUMMARIZECOLUMNS(Customer[City], TREATAS({\"Web\"}, Sales[Channel]), \"T\", [Total])",
    );
    assert_eq!(v["results"][0]["rows"], json!([{"Sales[ProductKey]": 9}]));
    assert_eq!(v["results"][1]["row_count"], 1);
    assert_eq!(v["results"][1]["rows"][0]["Sales[SalesKey]"], 4);
    let web = &v["results"][2]["rows"];
    assert_eq!(web.as_array().unwrap().len(), 2, "{web}");
}

#[test]
fn max_rows_truncates() {
    let mut s = literal_session();
    let v = s
        .execute(
            "dax.evaluate",
            &json!({"query": "EVALUATE 'Date'", "max_rows": 5}),
        )
        .unwrap();
    let r = &v["results"][0];
    assert_eq!(r["rows"].as_array().unwrap().len(), 5);
    assert_eq!(r["row_count"], 731);
    assert_eq!(r["truncated"], true);
}

#[test]
fn errors_name_the_problem() {
    let mut s = literal_session();
    // an engine function bicraft does not evaluate: named, no number
    let e = err(&mut s, "EVALUATE ROW(\"x\", USEROBJECTID())");
    assert!(e.contains("USEROBJECTID"), "{e}");
    // invalid queries are refused with their diagnostics
    let e = err(&mut s, "EVALUATE ROW(\"x\", [Nope])");
    assert!(e.starts_with("the query is not valid"), "{e}");
    for bad in [
        json!({"query": "EVALUATE {1}", "max_rows": 0}),
        json!({"query": "EVALUATE {1}", "timeout_ms": "x"}),
        json!({"query": "EVALUATE {1}", "allow_cache_abf": 1}),
        json!({"query": "EVALUATE {1}", "other": 1}),
        json!({}),
    ] {
        assert!(s.execute("dax.evaluate", &bad).is_err(), "{bad}");
    }
    let mut empty = Session::new();
    assert!(err(&mut empty, "EVALUATE {1}").contains("no model"));
    // a read-only command: the session is unchanged
    let rev = s.revision;
    eval(&mut s, "EVALUATE {1}");
    assert_eq!(s.revision, rev);
}

#[test]
fn time_budget_is_enforced() {
    let mut s = literal_session();
    let q = "EVALUATE ROW(\"x\", SUMX(GENERATESERIES(1, 1500000), [Value] * 2))";
    let e = s
        .execute("dax.evaluate", &json!({"query": q, "timeout_ms": 1}))
        .unwrap_err();
    assert!(e.contains("budget"), "{e}");
}

#[test]
fn stored_data_of_a_pbix_and_a_pbip_cache() {
    let dir = TempDir::new("engine-dax-query-stored");
    let mut s = oracle_pbix(&dir);
    let q = "EVALUATE ROW(\"n\", COUNTROWS(Sales), \"t\", [Total Sales])";
    let v = eval(&mut s, q);
    assert_eq!(v["data_source"], "DataModel");
    assert_eq!(v["results"][0]["rows"][0]["[n]"], 600);
    let total = v["results"][0]["rows"][0]["[t]"].clone();

    // the same data from a PBIP's .pbi/cache.abf; not read with allow_cache_abf: false
    let pbip = dir.path().join("proj").join("Q.pbip");
    s.execute("file.save_as", &json!({"path": pbip})).unwrap();
    let mut p = Session::new();
    p.execute("file.open", &json!({"path": pbip})).unwrap();
    let v = eval(&mut p, q);
    assert_eq!(v["data_source"], "cache.abf");
    assert_eq!(v["results"][0]["rows"][0]["[t]"], total);
    let v = p
        .execute("dax.evaluate", &json!({"query": q, "allow_cache_abf": false}))
        .unwrap();
    assert_eq!(v["data_source"], "partitions");
    // (its calculated tables are computed from their expressions)
    assert_eq!(v["results"][0]["rows"][0]["[t]"].as_f64(), total.as_f64());
    // a table nothing else gives is refused, and says why
    p.execute(
        "table.add",
        &json!({"name": "Remote", "partition": {"source_type": "m",
            "expression": "Sql.Database(\"server.example\", \"db\"){[Item=\"t\"]}[Data]"}}),
    )
    .unwrap();
    let e = p
        .execute(
            "dax.evaluate",
            &json!({"query": "EVALUATE ROW(\"n\", COUNTROWS(Remote))", "allow_cache_abf": false}),
        )
        .unwrap_err();
    assert!(e.contains("cache.abf"), "{e}");
}

/// The query corpus of `tests/dax_queries` against the results Analysis Services gave
/// (`expected.json`, recorded with the development oracles; see docs/dev/dax-oracle.md).
#[test]
fn query_oracle_matches_the_engine() {
    let doc: Value = serde_json::from_str(include_str!("../dax_queries/expected.json")).unwrap();
    let dir = TempDir::new("engine-dax-query-oracle");
    let mut s = oracle_pbix(&dir);
    let mut agree = 0usize;
    let mut refused = Vec::new();
    let mut wrong = Vec::new();
    let mut type_diffs = Vec::new();
    let entries = doc["queries"].as_array().unwrap();
    for q in entries {
        let id = q["id"].as_str().unwrap();
        let query = q["query"].as_str().unwrap();
        let got = s.execute("dax.evaluate", &json!({"query": query, "max_rows": 100_000}));
        if q.get("error").is_some() {
            match got {
                Err(_) => agree += 1,
                Ok(_) => wrong.push(format!("{id}: the engine fails, bicraft returns rows")),
            }
            continue;
        }
        let got = match got {
            Ok(v) => v,
            Err(e) => {
                refused.push(format!("{id}: {e}"));
                continue;
            }
        };
        let ordered = q["ordered"].as_bool().unwrap_or(false);
        match compare(&got["results"], &q["results"], ordered) {
            Ok(types) => {
                agree += 1;
                if !types.is_empty() {
                    type_diffs.push(format!("{id}: {}", types.join(", ")));
                }
            }
            Err(d) => wrong.push(format!("{id}: {d}")),
        }
    }
    let n = entries.len();
    println!(
        "dax.evaluate oracle: {agree}/{n} agree, {} refused (unsupported), {} wrong",
        refused.len(),
        wrong.len()
    );
    for r in &refused {
        println!("  refused  {r}");
    }
    for t in &type_diffs {
        println!("  type     {t}");
    }
    assert!(
        wrong.is_empty(),
        "results that differ from the engine:\n{}",
        wrong.join("\n")
    );
    assert!(
        type_diffs.is_empty(),
        "column types that differ:\n{}",
        type_diffs.join("\n")
    );
    assert!(refused.is_empty(), "queries refused:\n{}", refused.join("\n"));
    assert_eq!(agree, n);
}

/// A measure that a query redefines is the query's for what the query says, the model's for what the model says, however far
/// the one is read from the other.
#[test]
fn a_measure_redefined_by_a_query_stays_the_models_for_the_model() {
    let dir = TempDir::new("engine-dax-query-redefined");
    let mut s = oracle_pbix(&dir);
    let mut one = |q: &str| {
        let v = eval(&mut s, q);
        v["results"][0]["rows"][0].clone()
    };
    let model = one(
        "EVALUATE ROW(\"total\", [Total Sales], \"web\", [Web Sales], \"yoy\", [Sales YoY %], \"units\", [Units])",
    );
    // one that a query gives as the model has it reads what the query redefines beside it; one it does not name, the model's
    let v = one("DEFINE MEASURE Sales[Total Sales] = SUM(Sales[Qty]) \
         MEASURE Sales[Web Sales] = CALCULATE([Total Sales], Sales[Channel] = \"Web\") \
         EVALUATE ROW(\"total\", [Total Sales], \"web\", [Web Sales], \"yoy\", [Sales YoY %], \"share\", [Share of All])");
    assert_eq!(v["[total]"], model["[units]"]);
    let web = one("EVALUATE ROW(\"q\", CALCULATE([Units], Sales[Channel] = \"Web\"))");
    assert_eq!(v["[web]"], web["[q]"]);
    assert_eq!(v["[yoy]"], model["[yoy]"]);
    // the query's own may read the model's, which reads what it replaces
    let v = one("DEFINE MEASURE Sales[Total Sales] = [Web Sales] + 1 \
         EVALUATE ROW(\"total\", [Total Sales], \"web\", [Web Sales])");
    assert_eq!(v["[web]"], model["[web]"]);
    assert_eq!(v["[total]"].as_f64(), model["[web]"].as_f64().map(|x| x + 1.0));
    // what fails in the model's is told by the name a person knows
    s.execute(
        "measure.add",
        &json!({"table": "Sales", "name": "Bad", "expression": "ERROR(\"no such figure\")"}),
    )
    .unwrap();
    s.execute(
        "measure.add",
        &json!({"table": "Sales", "name": "Reads Bad", "expression": "[Bad] + 1"}),
    )
    .unwrap();
    let q = "DEFINE MEASURE Sales[Bad] = 1 EVALUATE ROW(\"x\", [Bad] + [Reads Bad])";
    let e = s.execute("dax.evaluate", &json!({"query": q})).unwrap_err();
    assert!(e.contains("no such figure") && !e.contains('\u{1}'), "{e:?}");
}

/// Function coverage (`tests/dax_coverage`, Desktop 2.159): math, information, conversion,
/// date and text conversions, calculation groups, format strings. Unsupported functions are
/// counted, never wrong; `KNOWN` are the remaining value or type differences, with their reason.
#[test]
fn coverage_oracle_matches_the_engine() {
    // (none left)
    const KNOWN: &[(&str, &str)] = &[];
    let doc: Value = serde_json::from_str(include_str!("../dax_coverage/expected.json")).unwrap();
    let dir = TempDir::new("engine-dax-coverage-oracle");
    let bim = dir.path().join("model.bim");
    std::fs::write(&bim, include_str!("../dax_coverage/model.bim")).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": bim})).unwrap();
    let pbix = dir.path().join("c.pbix");
    s.execute("file.save_as", &json!({"path": pbix})).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": pbix})).unwrap();
    let (mut agree, mut refused, mut known, mut wrong) = (0usize, Vec::new(), 0usize, Vec::new());
    let entries = doc["queries"].as_array().unwrap();
    for q in entries {
        let id = q["id"].as_str().unwrap();
        let query = q["query"].as_str().unwrap();
        let got = s.execute(
            "dax.evaluate",
            &json!({"query": query, "max_rows": 100_000, "as_of": "2026-10-23T16:43:44", "utc_offset_minutes": 120}),
        );
        let verdict = if q.get("error").is_some() {
            match got {
                Err(_) => Ok(()),
                Ok(_) => Err("the engine fails, bicraft returns rows".to_string()),
            }
        } else {
            match got {
                Err(e) if e.contains("not supported") => {
                    refused.push(format!("{id}: {e}"));
                    continue;
                }
                Err(e) => Err(format!("bicraft fails: {e}")),
                Ok(v) => match compare(
                    &v["results"],
                    &q["results"],
                    q["ordered"].as_bool().unwrap_or(false),
                ) {
                    Ok(types) if types.is_empty() => Ok(()),
                    Ok(types) => Err(types.join(", ")),
                    Err(d) => Err(d),
                },
            }
        };
        match verdict {
            Ok(()) => agree += 1,
            Err(_) if KNOWN.iter().any(|(k, _)| *k == id) => known += 1,
            Err(d) => wrong.push(format!("{id}: {d}")),
        }
    }
    println!(
        "dax coverage oracle: {agree}/{} agree, {} refused (unsupported), {known} known differences",
        entries.len(),
        refused.len()
    );
    for r in &refused {
        println!("  refused  {r}");
    }
    assert!(
        wrong.is_empty(),
        "results that differ from the engine:\n{}",
        wrong.join("\n")
    );
    assert!(refused.is_empty(), "queries refused:\n{}", refused.join("\n"));
}

/// The 2026-11-25 cases of gap G30 (`tests/dax_leftovers`, recorded on Desktop 2.160): every
/// query of the calendar, week-balance and leftover tests (`dax_calendar_tests.rs`,
/// `dax_leftovers_tests.rs`) on the same models, `FORMAT` with letters before and after the
/// number, and `SUMMARIZECOLUMNS` candidates and subtotal levels.
/// An engine error must be an error here; refusals are counted and capped.
#[test]
fn leftovers_oracle_matches_the_engine() {
    // differences left (none)
    const KNOWN: &[(&str, &str)] = &[];
    // refused, not wrong (none left)
    const REFUSED: &[&str] = &[];
    let doc: Value = serde_json::from_str(include_str!("../dax_leftovers/expected.json")).unwrap();
    let dir = TempDir::new("engine-dax-leftovers-oracle");
    let session = |name: &str, bim: &str| {
        let path = dir.path().join(format!("{name}.bim"));
        std::fs::write(&path, bim).unwrap();
        let mut s = Session::new();
        s.execute("file.open", &json!({ "path": path })).unwrap();
        s
    };
    let mut win = session("win", include_str!("../window_functions/model.bim"));
    let mut cal = session("cal", include_str!("../dax_leftovers/calendar.bim"));
    let mut week = session("week", include_str!("../dax_leftovers/weekly.bim"));
    // the window model with Sales–Region filtering both directions
    let mut bidi = session("bidi", include_str!("../dax_leftovers/bidi.bim"));
    let (mut agree, mut refused, mut known, mut wrong) = (0usize, Vec::new(), 0usize, Vec::new());
    let entries = doc["queries"].as_array().unwrap();
    for q in entries {
        let id = q["id"].as_str().unwrap();
        let query = q["query"].as_str().unwrap();
        let s = match q["model"].as_str().unwrap() {
            "win" => &mut win,
            "cal" => &mut cal,
            "week" => &mut week,
            "bidi" => &mut bidi,
            other => panic!("{id}: unknown model {other}"),
        };
        let got = s.execute("dax.evaluate", &json!({"query": query, "max_rows": 100_000}));
        let verdict = match (q.get("error").is_some(), got) {
            (true, Err(_)) => Ok(()),
            (true, Ok(_)) => Err("the engine fails, bicraft returns rows".to_string()),
            (false, Err(e)) if e.contains("not supported") => {
                if !REFUSED.contains(&id) {
                    refused.push(format!("{id}: {e}"));
                }
                continue;
            }
            (false, Err(e)) => Err(format!("bicraft fails: {e}")),
            (false, Ok(v)) => match compare(
                &v["results"],
                &q["results"],
                q["ordered"].as_bool().unwrap_or(false),
            ) {
                Ok(types) if types.is_empty() => Ok(()),
                Ok(types) => Err(types.join(", ")),
                Err(d) => Err(d),
            },
        };
        match verdict {
            Ok(()) => agree += 1,
            Err(_) if KNOWN.iter().any(|(k, _)| *k == id) => known += 1,
            Err(d) => wrong.push(format!(
                "{id}: {d}
    {query}"
            )),
        }
    }
    println!(
        "dax leftovers oracle: {agree}/{} agree, {} refused as listed, {known} known differences",
        entries.len(),
        REFUSED.len()
    );
    assert!(
        wrong.is_empty(),
        "{} results differ from the engine:
{}",
        wrong.len(),
        wrong.join(
            "
"
        )
    );
    assert!(
        refused.is_empty(),
        "queries refused that are not listed:
{}",
        refused.join(
            "
"
        )
    );
}

/// `RELATED`, `RELATEDTABLE` and the expanded tables under the relationships `USERELATIONSHIP`
/// and `CROSSFILTER` change (G204): the engine's results on `tests/dax_related_active/model.bim`.
#[test]
fn related_active_oracle_matches_the_engine() {
    // differences left, not about relationships
    const KNOWN: &[&str] = &[];
    let doc: Value = serde_json::from_str(include_str!("../dax_related_active/expected.json")).unwrap();
    let dir = TempDir::new("engine-dax-related-active-oracle");
    let path = dir.path().join("model.bim");
    std::fs::write(&path, include_str!("../dax_related_active/model.bim")).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({ "path": path })).unwrap();
    let (mut agree, mut known, mut wrong) = (0usize, 0usize, Vec::new());
    let entries = doc["queries"].as_array().unwrap();
    for q in entries {
        let id = q["id"].as_str().unwrap();
        let query = q["query"].as_str().unwrap();
        let got = s.execute("dax.evaluate", &json!({"query": query, "max_rows": 100_000}));
        let verdict = match (q.get("error").is_some(), got) {
            (true, Err(_)) => Ok(()),
            (true, Ok(v)) => Err(format!("the engine fails, bicraft returns {}", v["results"])),
            (false, Err(e)) => Err(format!("bicraft fails: {e}")),
            (false, Ok(v)) => match compare(&v["results"], &q["results"], false) {
                Ok(types) if types.is_empty() => Ok(()),
                Ok(types) => Err(types.join(", ")),
                Err(d) => Err(d),
            },
        };
        match verdict {
            Ok(()) => agree += 1,
            Err(_) if KNOWN.contains(&id) => known += 1,
            Err(d) => wrong.push(format!("{id}: {d}\n    {query}")),
        }
    }
    println!(
        "dax related-active oracle: {agree}/{} agree, {known} known differences",
        entries.len()
    );
    assert!(
        wrong.is_empty(),
        "{} results differ from the engine:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// A variable gives a result column the type of its expression (G205): a whole number, a
/// logical in arithmetic, a Currency and a date read through a variable, a `VAR … RETURN` or a
/// query's `DEFINE VAR`, are typed as the same expression written in place.
#[test]
fn variables_keep_their_expressions_type() {
    let dir = TempDir::new("engine-dax-var-types");
    let path = dir.path().join("model.bim");
    std::fs::write(&path, include_str!("../dax_related_active/model.bim")).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({ "path": path })).unwrap();
    let ty = |s: &mut Session, q: &str| eval(s, q)["results"][0]["columns"][0]["type"].clone();
    for (value, body) in [
        ("1", "x"),
        ("1", "x + COUNTROWS(Dim)"),
        ("TRUE()", "x + 1"),
        ("CURRENCY(1.5)", "x * 2"),
        ("DATE(2020, 1, 1)", "x + 1"),
    ] {
        let inline = body.replace('x', &format!("({value})"));
        let want = ty(&mut s, &format!("EVALUATE ROW(\"a\", {inline})"));
        for q in [
            format!("EVALUATE ROW(\"a\", VAR x = {value} RETURN {body})"),
            format!("EVALUATE ROW(\"a\", VAR y = {value} VAR x = y RETURN {body})"),
            format!("DEFINE VAR x = {value} EVALUATE ROW(\"a\", {body})"),
        ] {
            assert_eq!(ty(&mut s, &q), want, "{q}");
        }
    }
}

/// Relationship arguments that name no relationship, one already active, either direction, or a
/// table removed since give an answer or an error, never a panic (G204).
#[test]
fn related_under_hostile_relationship_arguments() {
    let dir = TempDir::new("engine-dax-related-active-hostile");
    let path = dir.path().join("model.bim");
    std::fs::write(&path, include_str!("../dax_related_active/model.bim")).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({ "path": path })).unwrap();
    let sumx = |args: &str| {
        format!("EVALUATE ROW(\"v\", CALCULATE(SUMX(Sales, Sales[Amt] * RELATED(Dim[K])), {args}))")
    };
    let value = |s: &mut Session, q: &str| eval(s, q)["results"][0]["rows"][0]["[v]"].clone();
    // no relationship between the columns, or between their tables
    err(&mut s, &sumx("USERELATIONSHIP(Sales[Amt], Dim[K])"));
    err(&mut s, &sumx("USERELATIONSHIP(Sales[B], Reg[RK])"));
    // the active relationship, either way round, is the model's
    let active = value(&mut s, &sumx("USERELATIONSHIP(Sales[A], Dim[K])"));
    assert_eq!(active, value(&mut s, &sumx("USERELATIONSHIP(Dim[K], Sales[A])")));
    assert_eq!(active, value(&mut s, "EVALUATE ROW(\"v\", [Weighted])"));
    // the inactive one, either way round, changes what RELATED reads
    let b = value(&mut s, &sumx("USERELATIONSHIP(Sales[B], Dim[K])"));
    assert_eq!(b, value(&mut s, &sumx("USERELATIONSHIP(Dim[K], Sales[B])")));
    assert_ne!(active, b);
    // both directions of CROSSFILTER, and NONE twice over
    for args in [
        "CROSSFILTER(Sales[B], Dim[K], BOTH), USERELATIONSHIP(Sales[B], Dim[K])",
        "CROSSFILTER(Dim[K], Sales[A], NONE), CROSSFILTER(Sales[A], Dim[K], NONE)",
        "USERELATIONSHIP(Sales[B], Dim[K]), USERELATIONSHIP(Sales[B], Dim[K])",
    ] {
        let _ = s.execute("dax.evaluate", &json!({ "query": sumx(args) }));
    }
    // a table removed: the relationship and its columns are gone
    s.execute("table.remove", &json!({ "name": "Reg", "force": true }))
        .unwrap();
    err(
        &mut s,
        "EVALUATE ROW(\"v\", CALCULATE(SUMX(Sales, RELATED(Reg[RK])), USERELATIONSHIP(Dim[RK2], Reg[RK])))",
    );
    assert_eq!(b, value(&mut s, &sumx("USERELATIONSHIP(Sales[B], Dim[K])")));
    s.execute("table.remove", &json!({ "name": "Dim", "force": true }))
        .unwrap();
    err(&mut s, &sumx("USERELATIONSHIP(Sales[B], Dim[K])"));
    err(
        &mut s,
        "EVALUATE CALCULATETABLE(FILTER(Sales, Sales[ID] > 2), USERELATIONSHIP(Sales[B], Dim[K]))",
    );
}

/// The visual-shape queries of `tests/visual_calculations` (`TABLE … WITH VISUAL SHAPE` and its
/// `COLUMN`s, Power BI Desktop 2.160): every row the engine returned, the totals and the densified
/// ones included, every column and its type; the queries it refuses are refused.
#[test]
fn visual_shape_queries_match_the_engine() {
    let doc: Value = serde_json::from_str(include_str!("../visual_calculations/expected.json")).unwrap();
    let (mut answered, mut refused) = (0usize, 0usize);
    let mut wrong = Vec::new();
    for model in ["shop", "trend", "resets"] {
        let mut s = Session::new();
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/tests/visual_calculations");
        s.execute("file.open", &json!({"path": format!("{path}/{model}.bim")}))
            .unwrap();
        for q in doc["queries"].as_array().unwrap() {
            if q["model"] != model {
                continue;
            }
            let id = q["id"].as_str().unwrap();
            let got = s.execute("dax.evaluate", &json!({"query": q["query"]}));
            match (got, q["error"] == true) {
                (Err(_), true) => refused += 1,
                (Ok(_), true) => wrong.push(format!("{id}: rows, the engine refuses it")),
                (Err(e), false) => wrong.push(format!("{id}: {e}")),
                (Ok(v), false) => match compare(&v["results"], &q["results"], false) {
                    Ok(types) if types.is_empty() => answered += 1,
                    Ok(types) => wrong.push(format!("{id}: types {}", types.join(", "))),
                    Err(e) => wrong.push(format!("{id}: {e}")),
                },
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(answered > 5 && refused > 20, "{answered} {refused}");
}

const YEARS: &str = "DEFINE TABLE T = SELECTCOLUMNS(DATATABLE(\"Year\", INTEGER, \"Product\", STRING, \
     \"YT\", BOOLEAN, \"PT\", BOOLEAN, \"Amount\", DOUBLE, {{BLANK(), BLANK(), TRUE, TRUE, 40.6}, \
     {2000, BLANK(), FALSE, TRUE, 20.3}, {2001, BLANK(), FALSE, TRUE, 20.3}, {BLANK(), \"Apple\", TRUE, FALSE, 30.4}, \
     {2000, \"Apple\", FALSE, FALSE, 10.1}, {2001, \"Apple\", FALSE, FALSE, 20.3}, \
     {BLANK(), \"Banana\", TRUE, FALSE, 10.2}, {2000, \"Banana\", FALSE, FALSE, 10.2}}), \"Year\", [Year], \
     \"Product\", [Product], \"YT\", [YT], \"PT\", [PT], \"Amount\", [Amount], \"Day\", IF([YT], BLANK(), DATE([Year], 1, 1)))";

/// Learn's example of the clause: the rows of its table and the one cell densification adds.
#[test]
fn a_visual_shape_densifies_and_orders_as_documented() {
    let mut s = literal_session();
    let axes = |rows: &str| {
        format!(
            "{YEARS} WITH VISUAL SHAPE AXIS ROWS GROUP [Year] TOTAL [YT] ORDER BY [Year] {rows} \
             AXIS COLUMNS GROUP [Product] TOTAL [PT] ORDER BY [Product]"
        )
    };
    let mut first = |q: &str| eval(&mut s, q)["results"][0].clone();
    let plain = first(&format!("{} EVALUATE T", axes("")));
    assert_eq!(plain["row_count"], 8);
    let r = first(&format!(
        "{} DENSIFY \"Added\" EVALUATE T ORDER BY [Added] DESC",
        axes("")
    ));
    assert_eq!(r["row_count"], 9);
    let added: Vec<&Value> = r["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["T[Added]"] == true)
        .collect();
    assert_eq!(added.len(), 1);
    assert_eq!(
        (
            &added[0]["T[Year]"],
            &added[0]["T[Product]"],
            &added[0]["T[Amount]"]
        ),
        (&json!(2001), &json!("Banana"), &Value::Null)
    );
    assert_eq!(
        (&added[0]["T[YT]"], &added[0]["T[PT]"]),
        (&json!(false), &json!(false))
    );
    // the axis's order is the calculations' order; a calculation may read one defined after it,
    // and a date stays a date
    let mut last = |order: &str| {
        let r = first(&format!(
            "{} COLUMN T[Twice] = [Run] * 2 COLUMN T[Run] = RUNNINGSUM([Amount]) \
                 COLUMN T[Before] = PREVIOUS([Day]) EVALUATE FILTER(T, [Year] = 2001 && [Product] = \"Apple\")",
            axes(order)
        ));
        r["rows"][0].clone()
    };
    let (up, down) = (last("ASC"), last("DESC"));
    assert_eq!(
        (&up["T[Run]"], &up["T[Twice]"]),
        (&json!(10.1 + 20.3), &json!((10.1 + 20.3) * 2.0)),
        "{up}"
    );
    assert_eq!(up["T[Before]"], "2000-01-01T00:00:00");
    assert_eq!(
        (&down["T[Run]"], &down["T[Before]"]),
        (&json!(20.3), &Value::Null)
    );
}

/// The query's later definitions read the shaped table by its name, as Desktop's queries do.
#[test]
fn a_shaped_table_is_read_by_its_name() {
    let mut s = literal_session();
    let q = format!(
        "{YEARS} WITH VISUAL SHAPE AXIS ROWS GROUP [Year] TOTAL [YT] ORDER BY [Year] AXIS COLUMNS \
         GROUP [Product] TOTAL [PT] ORDER BY [Product] DENSIFY \"Added\" COLUMN T[Run] = RUNNINGSUM([Amount]) \
         VAR kept = FILTER('T', NOT T[Added] && NOT T[YT] && NOT 'T'[PT]) \
         EVALUATE TOPN(2, kept, T[Run], DESC) ORDER BY 'T'[Run] DESC \
         EVALUATE SELECTCOLUMNS(kept, \"twice\", T[Run] * 2, \"day\", T[Day]) ORDER BY [twice]"
    );
    let r = eval(&mut s, &q);
    let runs: Vec<&Value> = r["results"][0]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| &x["T[Run]"])
        .collect();
    assert_eq!(runs, [&json!(10.1 + 20.3), &json!(10.2)]);
    assert_eq!(r["results"][1]["rows"][0]["[twice]"], 20.2);
    assert_eq!(
        r["results"][1]["columns"][1],
        json!({"name": "[day]", "type": "dateTime"})
    );
}

/// What the documentation leaves open, or a table that does not fit its shape, is refused with
/// its reason rather than guessed.
#[test]
fn a_visual_shape_that_is_not_settled_is_refused() {
    let mut s = literal_session();
    let columns = "AXIS COLUMNS GROUP [Product] TOTAL [PT] ORDER BY [Product]";
    for (clause, reason) in [
        // without the columns axis two rows share each year
        (
            "AXIS ROWS GROUP [Year] TOTAL [YT] ORDER BY [Year] COLUMN T[x] = RUNNINGSUM([Amount])",
            "same members",
        ),
        // a measure is no column of the axis
        (
            &format!("AXIS ROWS GROUP [Year] TOTAL [YT] ORDER BY [Amount] {columns}"),
            "does not group by it",
        ),
        // two years tie
        (
            "AXIS ROWS GROUP [Product], [Year] ORDER BY [Product] COLUMN T[x] = RUNNINGSUM([Amount])",
            "ties two",
        ),
        // the total of a group inside a rolled-up one
        (
            "AXIS ROWS GROUP [Year] TOTAL [YT] GROUP [Product] TOTAL [PT] ORDER BY [Year], [Product] \
             COLUMN T[x] = RUNNINGSUM([Amount])",
            "outer group is rolled up",
        ),
        (
            &format!("AXIS ROWS GROUP [Year] TOTAL [Amount] ORDER BY [Year] {columns}"),
            "not true or false",
        ),
    ] {
        let e = err(&mut s, &format!("{YEARS} WITH VISUAL SHAPE {clause} EVALUATE T"));
        assert!(e.contains(reason), "{clause}: {e}");
    }
}

/// A date is one in a calculation of a shaped table: its text is a date's (it was refused, G544).
#[test]
fn a_visual_shapes_calculation_reads_dates() {
    let mut s = literal_session();
    let q = format!(
        "{YEARS} WITH VISUAL SHAPE AXIS ROWS GROUP [Year] TOTAL [YT] ORDER BY [Year] AXIS COLUMNS GROUP [Product] \
         TOTAL [PT] ORDER BY [Product] COLUMN T[x] = \"on \" & [Day] COLUMN T[y] = [Day] + 1 \
         EVALUATE FILTER(T, T[Year] = 2000 && T[Product] = \"Apple\")"
    );
    let r = &eval(&mut s, &q)["results"][0]["rows"][0].clone();
    assert_eq!(r["T[x]"], "on 1/1/2000");
    assert_eq!(r["T[y]"], "2000-01-02T00:00:00");
}

/// The clause alone adds nothing to the table but what `DENSIFY` asks for, a left outer join of the
/// axes' combinations with the table's rows (Learn's page): rows that share their members, or that
/// keep a group inside a rolled-up one, only matter to a calculation.
#[test]
fn a_visual_shape_without_calculations_keeps_the_rows() {
    let mut s = literal_session();
    let mut rows = |clause: &str| {
        let q = format!("{YEARS} {clause} EVALUATE T ORDER BY T[Amount], T[Year], T[Product]");
        let mut r = eval(&mut s, &q)["results"][0]["rows"].as_array().unwrap().clone();
        for x in &mut r {
            x.as_object_mut().unwrap().remove("T[Added]");
        }
        r
    };
    let plain = rows("");
    let years = "WITH VISUAL SHAPE AXIS ROWS GROUP [Year] TOTAL [YT] ORDER BY [Year]";
    assert_eq!(rows(years), plain);
    assert_eq!(rows(&format!("{years} DENSIFY \"Added\"")), plain);
    let nested = "WITH VISUAL SHAPE AXIS ROWS GROUP [Year] TOTAL [YT] GROUP [Product] TOTAL [PT] \
                  ORDER BY [Year], [Product]";
    assert_eq!(rows(nested), plain);
}

/// A query's own table is a table like the model's (Learn's page of virtual tables: a lineage of its
/// own): its columns are `T[c]` in the result and wherever a function takes a column.
#[test]
fn a_query_table_is_read_by_its_columns() {
    let mut s = literal_session();
    let define = "DEFINE TABLE T = SELECTCOLUMNS(Product, \"Kind\", Product[Category], \"Price\", Product[Price], \
                  \"Total\", Product[ProductKey]) COLUMN T[Twice] = T[Price] * 2 ";
    let mut first = |q: &str| eval(&mut s, &format!("{define} {q}"))["results"][0].clone();
    let all = first("EVALUATE T");
    let names: Vec<&str> = all["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["T[Kind]", "T[Price]", "T[Total]", "T[Twice]"]);
    let model = first(
        "EVALUATE SUMMARIZECOLUMNS(Product[Category], \"p\", SUM(Product[Price])) ORDER BY Product[Category]",
    );
    for grouped in [
        "SUMMARIZECOLUMNS(T[Kind], \"p\", SUM(T[Price]), \"t\", SUM(T[Twice]))",
        "ADDCOLUMNS(VALUES(T[Kind]), \"p\", CALCULATE(SUM(T[Price])), \"t\", CALCULATE(SUM(T[Twice])))",
        "ADDCOLUMNS(SUMMARIZE(T, T[Kind]), \"p\", CALCULATE(SUMX(T, T[Price])), \
         \"t\", CALCULATE(SUMX(T, [Twice])))",
    ] {
        let own = first(&format!("EVALUATE {grouped} ORDER BY T[Kind]"));
        let (own, model) = (own["rows"].as_array().unwrap(), model["rows"].as_array().unwrap());
        assert_eq!(own.len(), model.len(), "{grouped}");
        for (o, m) in own.iter().zip(model) {
            assert_eq!(o["T[Kind]"], m["Product[Category]"], "{grouped}");
            assert_eq!(o["[p]"], m["[p]"], "{grouped}");
            assert_eq!(o["[t]"].as_f64(), m["[p]"].as_f64().map(|x| x * 2.0), "{grouped}");
        }
    }
    // in a row of the table its column wins over the measure of that name
    let r = first("EVALUATE ROW(\"own\", SUMX(T, [Total]), \"named\", SUM(T[Total]), \"measure\", [Total])");
    let r = &r["rows"][0];
    assert_eq!(r["[own]"], r["[named]"], "{r}");
    assert_ne!(r["[own]"], r["[measure]"], "{r}");
    // a name two columns share tells neither
    let e = err(
        &mut s,
        "DEFINE TABLE T = CROSSJOIN(VALUES(Product[ProductKey]), VALUES(Sales[ProductKey])) \
         EVALUATE VALUES(T[ProductKey])",
    );
    assert!(e.contains("several columns"), "{e}");
}

/// The columns of a table with a visual shape, calculations included, are arguments too.
#[test]
fn the_columns_of_a_shaped_table_are_aggregated() {
    let mut s = literal_session();
    let q = format!(
        "{YEARS} WITH VISUAL SHAPE AXIS ROWS GROUP [Year] TOTAL [YT] ORDER BY [Year] AXIS COLUMNS \
         GROUP [Product] TOTAL [PT] ORDER BY [Product] DENSIFY \"Added\" COLUMN T[Run] = RUNNINGSUM([Amount]) \
         COLUMN T[Mark] = IF([Year] = 2000, \"a\", \"A\") \
         EVALUATE ROW(\"marks\", COUNTROWS(VALUES(T[Mark])), \"most\", MAX(T[Run]), \"it\", MAXX(T, T[Run]), \"years\", COUNTROWS(VALUES(T[Year])), \
         \"added\", CALCULATE(COUNTROWS(T), T[Added] = TRUE()))"
    );
    let r = eval(&mut s, &q)["results"][0]["rows"][0].clone();
    assert!(r["[most]"].as_f64() > Some(0.0), "{r}");
    assert_eq!(r["[most]"], r["[it]"]);
    assert_eq!((&r["[years]"], &r["[added]"]), (&json!(3), &json!(1)));
    // texts that are one value to a column are one here too
    assert_eq!(r["[marks]"], 1, "{r}");
}

/// A query table named like a model table takes its place in the query; what a measure of the model
/// would read then is not documented, so such a query is refused.
#[test]
fn a_query_table_hides_the_model_table_of_its_name() {
    let mut s = literal_session();
    let define = "DEFINE TABLE Sales = FILTER(Sales, Sales[Amount] >= 100)";
    let r = eval(
        &mut s,
        &format!(
            "{define} EVALUATE ROW(\"own\", SUM(Sales[Amount]), \"it\", SUMX(Sales, Sales[Amount])) \
             EVALUATE Sales"
        ),
    );
    let of_model =
        "EVALUATE ROW(\"own\", CALCULATE(SUM(Sales[Amount]), Sales[Amount] >= 100), \"all\", [Total])";
    let m = eval(&mut s, of_model)["results"][0]["rows"][0].clone();
    let own = &r["results"][0]["rows"][0];
    assert_eq!((&own["[own]"], &own["[it]"]), (&m["[own]"], &m["[own]"]));
    assert_ne!(m["[own]"], m["[all]"]);
    assert!(
        r["results"][1]["columns"][0]["name"]
            .as_str()
            .unwrap()
            .starts_with("Sales[")
    );
    for (q, reason) in [
        (
            format!("{define} EVALUATE ROW(\"x\", [Total])"),
            "measure [Total] of the model",
        ),
        (
            format!(
                "DEFINE VAR v = COUNTROWS(Sales) {} EVALUATE ROW(\"x\", v)",
                &define[7..]
            ),
            "a definition before it",
        ),
    ] {
        let e = err(&mut s, &q);
        assert!(e.contains(reason), "{q}: {e}");
    }
    // the next query reads the model's
    assert_eq!(eval(&mut s, of_model)["results"][0]["rows"][0], m);
}

/// Sums and products of thousands of operands are added up from left to right like short ones, in
/// a measure, an iterator, a filter and a variable.
#[test]
fn long_sums_are_evaluated_in_order() {
    let mut s = literal_session();
    let piece = |i: usize| match i % 3 {
        0 => ("+ 0.1", 0.1),
        1 => ("- 7 / 3", -(7.0 / 3.0)),
        _ => ("+ [x]", 1e9 / 7.0),
    };
    for n in [100, 250, 5_000, 100_000] {
        let mut text = String::from("1");
        let mut want = 1.0f64;
        for i in 0..n {
            text.push_str(piece(i).0);
            want += piece(i).1;
        }
        let r = eval(
            &mut s,
            &format!("EVALUATE ADDCOLUMNS(ROW(\"x\", 1000000000 / 7), \"sum\", {text})"),
        );
        // the very bits: no regrouping
        assert_eq!(
            r["results"][0]["rows"][0]["[sum]"].as_f64(),
            Some(want),
            "{n} operands"
        );
    }
    let ones = |n: usize| vec!["[Value]"; n].join(" + ");
    for n in [100, 5_000] {
        let sum = ones(n);
        let q = format!(
            "DEFINE VAR t = {{1, 2, 3}} VAR many = {} EVALUATE ROW(\"it\", SUMX(t, {sum}), \
             \"f\", COUNTROWS(FILTER(t, {sum} > {n})), \"v\", many, \"p\", {})",
            vec!["1"; n].join(" + "),
            vec!["1"; n].join(" * ")
        );
        let r = eval(&mut s, &q)["results"][0]["rows"][0].clone();
        let got = ["[it]", "[f]", "[v]", "[p]"].map(|c| r[c].as_f64());
        assert_eq!(got, [6 * n, 2, n, 1].map(|x| Some(x as f64)), "{n}");
    }
}

/// A long sum of whole numbers past 2^53 stays whole, as a short one does.
#[test]
fn long_sums_of_large_whole_numbers_keep_their_digits() {
    let mut s = literal_session();
    for n in [100i64, 250, 5_000] {
        let ones = " + 1".repeat(n as usize);
        let q = format!(
            "DEFINE VAR t = {{9007199254740993}} EVALUATE ROW(\"sum\", 9007199254740993{ones}, \
             \"it\", SUMX(t, [Value]{ones}))"
        );
        let r = eval(&mut s, &q)["results"][0]["rows"][0].clone();
        let got = ["[sum]", "[it]"].map(|c| r[c].as_i64());
        assert_eq!(got, [Some(9_007_199_254_740_993 + n); 2], "{n} operands: {r}");
    }
}

/// An amount that is a whole number past 2^53 is written with all its digits, as a whole number is: a `GROUPBY` over a column of
/// both gave the one or the other (G1389).
#[test]
fn a_large_whole_amount_keeps_its_last_digit() {
    let mut s = literal_session();
    let q = "EVALUATE ROW(\"x\", CURRENCY(900000000000000) * 11 + 3, \"y\", SUMX(GROUPBY(SELECTCOLUMNS({1, 2}, \"g\", 1, \"v\", \
             IF([Value] = 1, 9007199254740992, CURRENCY(1))), [g], \"s\", SUMX(CURRENTGROUP(), [v])), [s]))";
    let r = eval(&mut s, q)["results"][0]["rows"][0].clone();
    assert_eq!(
        (r["[x]"].as_i64(), r["[y]"].as_i64()),
        (Some(9_900_000_000_000_003), Some(9_007_199_254_740_993)),
        "{r}"
    );
}

/// Under calculation groups a variable has the type of what it holds: differences of whole numbers near 9 x 10^15 add up as whole
/// numbers, whether the variable is made in each row or around them (G492).
#[test]
fn a_variable_under_calculation_groups_keeps_the_last_digit() {
    let mut s = Session::new();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run("model.new", json!({"name": "Groups"}));
    let rows: Vec<String> = (1..=40)
        .map(|k| format!("{{{k}, {}}}", if k == 40 { 8_999_999_999_999_999_i64 } else { k }))
        .collect();
    let e = format!(
        "DATATABLE(\"k\", INTEGER, \"q\", INTEGER, {{{}}})",
        rows.join(", ")
    );
    let made = json!({"source_type": "calculated", "expression": e});
    run("table.add", json!({"name": "T", "partition": made}));
    run(
        "measure.add",
        json!({"table": "T", "name": "Units", "expression": "SUM(T[q])"}),
    );
    run("calculation_group.add", json!({"name": "Shown"}));
    let item = json!({"group": "Shown", "name": "As it is", "expression": "SELECTEDMEASURE()"});
    run("calculation_item.add", item);
    let window = "WINDOW(1, ABS, 7, ABS, ALL(T[k]), ORDERBY(T[k]))";
    let q = format!(
        "EVALUATE ADDCOLUMNS(FILTER(VALUES(T[k]), T[k] = 40), \"around\", VAR m = [Units] RETURN SUMX({window}, [Units] - m), \
         \"within\", CALCULATE(SUMX({window}, VAR m = [Units] RETURN m - 8999999999999999)))"
    );
    let r = s.execute("dax.evaluate", &json!({"query": q})).unwrap();
    let r = &r["results"][0]["rows"][0];
    // 1 + 2 + ... + 7 less seven times the last one
    let want = Some(28 - 7 * 8_999_999_999_999_999_i64);
    assert_eq!(
        (r["[around]"].as_i64(), r["[within]"].as_i64()),
        (want, want),
        "{r}"
    );
}

/// A measure of thousands of operands is evaluated by group, over rows, renamed and formatted like
/// any other.
#[test]
fn a_long_sum_is_a_measure_like_another() {
    let mut s = literal_session();
    let n = 5_000;
    let mut run = |cmd: &str, p: Value| s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"));
    for (name, item) in [
        ("Big", "[Total]"),
        ("Rows", "SUMX(Sales, Sales[Qty] * 2 + Sales[Qty])"),
    ] {
        let e = vec![item; n].join(" + ");
        run(
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": e}),
        );
    }
    // over rows: the sum is inside the iterator
    let e = format!("SUMX(Sales, {})", vec!["Sales[Qty]"; n].join(" + "));
    run(
        "measure.add",
        json!({"table": "Sales", "name": "Inside", "expression": e}),
    );
    let check = |run: &mut dyn FnMut(&str, Value) -> Value, total: &str| {
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(Product[Category], \"a\", [Big] - [{total}] * {n}, \"b\", \
             [Rows] - [Units] * {}, \"c\", [Inside] - [Units] * {n}, \"d\", [Units])",
            3 * n
        );
        let r = run("dax.evaluate", json!({ "query": q }));
        let rows = r["results"][0]["rows"].as_array().unwrap().clone();
        assert!(rows.len() > 1 && rows.iter().all(|x| x["[d]"].as_f64() > Some(0.0)));
        for x in rows {
            for c in ["[a]", "[b]", "[c]"] {
                assert_eq!(x[c].as_f64(), Some(0.0), "{c} {x}");
            }
        }
    };
    check(&mut run, "Total");
    run("measure.rename", json!({"name": "Total", "new_name": "Turnover"}));
    check(&mut run, "Turnover");
    let text = format!("EVALUATE ROW(\"x\", {})", vec!["[Turnover]"; n].join("+"));
    let out = run("dax.format", json!({ "query": text }))["query"].clone();
    assert_eq!(out.as_str().unwrap().matches("[Turnover]").count(), n);
}

/// Compares our results with the engine's; returns the column type differences.
fn compare(ours: &Value, theirs: &Value, ordered: bool) -> Result<Vec<String>, String> {
    let (ours, theirs) = (
        ours.as_array().ok_or("no results")?,
        theirs.as_array().ok_or("no results")?,
    );
    if ours.len() != theirs.len() {
        return Err(format!("{} results, engine {}", ours.len(), theirs.len()));
    }
    let mut types = Vec::new();
    for (k, (o, t)) in ours.iter().zip(theirs).enumerate() {
        let names = |v: &Value| -> Vec<String> {
            v["columns"]
                .as_array()
                .map(|c| {
                    c.iter()
                        .map(|x| x["name"].as_str().unwrap_or("").to_string())
                        .collect()
                })
                .unwrap_or_default()
        };
        if names(o) != names(t) {
            return Err(format!(
                "result {k}: columns {:?}, engine {:?}",
                names(o),
                names(t)
            ));
        }
        for (a, b) in o["columns"]
            .as_array()
            .unwrap()
            .iter()
            .zip(t["columns"].as_array().unwrap())
        {
            // The engine's client reports a currency column as decimal and every integer as int64.
            if a["type"] != b["type"] && !(b["type"].is_null()) {
                types.push(format!("{} {} (engine {})", a["name"], a["type"], b["type"]));
            }
        }
        let cols = names(o);
        let row = |r: &Value| -> Vec<Value> { cols.iter().map(|c| r[c.as_str()].clone()).collect() };
        let mut ro: Vec<Vec<Value>> = o["rows"].as_array().unwrap().iter().map(row).collect();
        let mut rt: Vec<Vec<Value>> = t["rows"].as_array().unwrap().iter().map(row).collect();
        if ro.len() != rt.len() {
            return Err(format!("result {k}: {} rows, engine {}", ro.len(), rt.len()));
        }
        if !ordered {
            let key =
                |r: &Vec<Value>| serde_json::to_string(&r.iter().map(canon).collect::<Vec<_>>()).unwrap();
            ro.sort_by_key(key);
            rt.sort_by_key(key);
        }
        for (i, (a, b)) in ro.iter().zip(&rt).enumerate() {
            for (j, (x, y)) in a.iter().zip(b).enumerate() {
                if !same(x, y) {
                    return Err(format!("result {k} row {i} column {}: {x}, engine {y}", cols[j]));
                }
            }
        }
    }
    Ok(types)
}

/// A value for sorting rows: numbers rounded so tiny float differences sort alike.
fn canon(v: &Value) -> Value {
    match v.as_f64() {
        Some(x) => json!(format!("{:.6e}", x)),
        None => v.clone(),
    }
}

fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => x == y || (x - y).abs() <= 1e-9 * x.abs().max(y.abs()).max(1.0),
        _ => a == b,
    }
}

/// `ORDER BY` keys that name a result column are read in place; they order (and `START AT`
/// cuts) exactly as the same keys evaluated as expressions (`IF(TRUE(), key)`), ascending and
/// descending, on text (case and accents), numbers, blanks, and next to evaluated keys.
#[test]
fn order_by_result_columns_matches_evaluated_keys() {
    fn slow(keys: &str) -> String {
        keys.split(", ")
            .map(|k| match k.strip_suffix(" DESC") {
                Some(k) => format!("IF(TRUE(), {k}) DESC"),
                None => format!("IF(TRUE(), {k})"),
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
    let mut s = literal_session();
    let table = "{(1, \"b\", 2), (2, \"B\", BLANK()), (3, \"a\", 2), (4, \"\u{e9}\", -1), (5, \"E\", 2), \
                 (6, BLANK(), 0), (7, \"A\", 2.5), (8, \"\u{c9}\", -1), (9, \"b\", 1), (10, \"\", BLANK())}";
    let keys = [
        "[Value2], [Value1] DESC",
        "[Value3] DESC, [Value2], [Value1]",
        "[Value2] DESC, [Value3], [Value1]",
        "[Value3], [Value1] DESC",
        "[Value2], [Value1] + 0",
    ];
    for k in keys {
        let a = eval(&mut s, &format!("EVALUATE {table} ORDER BY {k}"));
        let b = eval(&mut s, &format!("EVALUATE {table} ORDER BY {}", slow(k)));
        assert_eq!(a["results"][0]["rows"], b["results"][0]["rows"], "{k}");
    }
    let cuts = [
        ("[Value2], [Value1]", "\"b\""),
        ("[Value2] DESC", "\"B\""),
        ("[Value3] DESC, [Value1]", "2, 5"),
    ];
    for (k, at) in cuts {
        let a = eval(&mut s, &format!("EVALUATE {table} ORDER BY {k} START AT {at}"));
        let b = eval(
            &mut s,
            &format!("EVALUATE {table} ORDER BY {} START AT {at}", slow(k)),
        );
        assert_eq!(a["results"][0]["rows"], b["results"][0]["rows"], "{k}");
        assert_eq!(a["results"][0]["row_count"], b["results"][0]["row_count"], "{k}");
    }
    // model columns of a grouping, and a measure that is not a result column
    for k in [
        "Sales[Channel] DESC, Product[Category]",
        "[Units] DESC, Product[Category]",
    ] {
        let q = "EVALUATE SUMMARIZECOLUMNS(Product[Category], Sales[Channel], \"T\", [Total]) ORDER BY ";
        let a = eval(&mut s, &format!("{q}{k}"));
        let b = eval(&mut s, &format!("{q}{}", slow(k)));
        assert_eq!(a["results"][0]["rows"], b["results"][0]["rows"], "{k}");
        assert!(a["results"][0]["row_count"].as_u64().unwrap() > 1);
    }
}

/// The result object keeps its key order (clients see the serialized text): `results`,
/// `data_source`, `elapsed_ms`; per statement `columns`, `rows`, `row_count`, `truncated`; each
/// row's keys in column order.
#[test]
fn result_keys_keep_their_order() {
    let mut s = literal_session();
    let v = eval(
        &mut s,
        "EVALUATE {(2, \"b\", TRUE), (1, \"a\", FALSE)} ORDER BY [Value1] EVALUATE ROW(\"x\", 1)",
    );
    let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(keys(&v), ["results", "data_source", "elapsed_ms"]);
    for r in v["results"].as_array().unwrap() {
        assert_eq!(keys(r), ["columns", "rows", "row_count", "truncated"]);
    }
    let text = serde_json::to_string(&v["results"]).unwrap();
    assert_eq!(
        text,
        "[{\"columns\":[{\"name\":\"[Value1]\",\"type\":\"int64\"},{\"name\":\"[Value2]\",\"type\":\"string\"},\
         {\"name\":\"[Value3]\",\"type\":\"boolean\"}],\"rows\":[{\"[Value1]\":1,\"[Value2]\":\"a\",\"[Value3]\":false},\
         {\"[Value1]\":2,\"[Value2]\":\"b\",\"[Value3]\":true}],\"row_count\":2,\"truncated\":false},\
         {\"columns\":[{\"name\":\"[x]\",\"type\":\"int64\"}],\"rows\":[{\"[x]\":1}],\"row_count\":1,\"truncated\":false}]"
    );
}

/// The cancel flag (`Session::set_cancel`, raised by the MCP HTTP transport when the client
/// closes the response stream) stops an evaluation where its time budget is checked.
#[test]
fn a_raised_cancel_flag_stops_the_evaluation() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    let mut s = literal_session();
    let small = "EVALUATE ROW(\"x\", SUMX(GENERATESERIES(1, 1000), [Value]))";
    let flag = Arc::new(AtomicBool::new(true));
    s.set_cancel(Some(Arc::clone(&flag)));
    assert!(s.is_cancelled());
    let e = err(&mut s, small);
    assert!(e.contains(bicraft_engine::CANCELLED), "{e}");
    flag.store(false, Ordering::SeqCst);
    assert_eq!(eval(&mut s, small)["results"][0]["rows"][0]["[x]"], 500500.0);
    // raised from another thread while a long evaluation runs
    // (each row of the inner table reads the outer one: no part of it is told once for all)
    let long = "EVALUATE ROW(\"x\", SUMX(GENERATESERIES(1, 100000), VAR a = [Value] RETURN \
                SUMX(GENERATESERIES(1, 100000), MOD([Value] * a, 7))))";
    let raiser = {
        let flag = Arc::clone(&flag);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            flag.store(true, Ordering::SeqCst);
        })
    };
    let started = Instant::now();
    let e = s
        .execute("dax.evaluate", &json!({"query": long, "timeout_ms": 600_000}))
        .unwrap_err();
    raiser.join().unwrap();
    assert!(e.contains(bicraft_engine::CANCELLED), "{e}");
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "{:?}",
        started.elapsed()
    );
    s.set_cancel(None);
    assert!(!s.is_cancelled());
}

/// Row-level security under View as against the engine (`tests/dax_rls`, Power BI Desktop
/// 2.160.1151.0 connected with the role names, docs/dev/dax-oracle.md "Row-level security"): the
/// queries of each role (and of no role) give the engine's rows, or fail where it refuses.
#[test]
fn rls_oracle_matches_the_engine() {
    // differences left, by query id, each with its reason (docs/gaps.md G65)
    const KNOWN: &[(&str, &str)] = &[];
    let known_reason = |id: &str| KNOWN.iter().find(|(k, _)| *k == id).map(|(_, r)| *r);
    let doc: Value = serde_json::from_str(include_str!("../dax_rls/expected.json")).unwrap();
    let dir = TempDir::new("engine-dax-rls-oracle");
    let models = [
        ("rls", include_str!("../dax_rls/rls.bim")),
        ("rlsi2", include_str!("../dax_rls/rls_i2.bim")),
        ("rlssr", include_str!("../dax_rls/rls_sr.bim")),
    ];
    let mut sessions: std::collections::HashMap<String, Session> = std::collections::HashMap::new();
    let (mut agree, mut known, mut wrong) = (0usize, 0usize, Vec::new());
    let entries = doc["queries"].as_array().unwrap();
    for q in entries {
        let id = q["id"].as_str().unwrap();
        let model = q["model"].as_str().unwrap();
        let roles = q["roles"].as_str().unwrap_or("");
        let s = sessions.entry(format!("{model}|{roles}")).or_insert_with(|| {
            let bim = models.iter().find(|(n, _)| *n == model).map(|(_, b)| *b).unwrap();
            let path = dir.path().join(format!("{model}.bim"));
            std::fs::write(&path, bim).unwrap();
            let mut s = Session::new();
            s.execute("file.open", &json!({ "path": path })).unwrap();
            if !roles.is_empty() {
                let r: Vec<&str> = roles.split(',').collect();
                s.execute("view.interact", &json!({"action": "view_as", "roles": r}))
                    .unwrap();
            }
            s
        });
        let query = q["query"].as_str().unwrap();
        let got = s.execute("dax.evaluate", &json!({"query": query, "max_rows": 100_000}));
        let verdict = match (q.get("error").is_some(), got) {
            (true, Err(_)) => Ok(()),
            (true, Ok(_)) => Err("the engine fails, bicraft returns rows".to_string()),
            (false, Err(e)) => Err(format!("bicraft fails: {e}")),
            (false, Ok(v)) => match compare(&v["results"], &q["results"], false) {
                Ok(types) if types.is_empty() => Ok(()),
                Ok(types) => Err(types.join(", ")),
                Err(d) => Err(d),
            },
        };
        match verdict {
            Ok(()) => agree += 1,
            Err(_) if known_reason(id).is_some() => known += 1,
            Err(d) => wrong.push(format!(
                "{id} ({roles}): {d}
    {query}"
            )),
        }
    }
    println!(
        "dax rls oracle: {agree}/{} agree, {known} known differences",
        entries.len()
    );
    assert!(
        wrong.is_empty(),
        "{} results differ from the engine:
{}",
        wrong.len(),
        wrong.join(
            "
"
        )
    );
}

/// The engine refuses a model where a table some role filters is the one side of a relationship
/// applying security filters in both directions: View as fails there, whichever role is chosen.
#[test]
fn rls_on_the_one_side_of_a_both_direction_security_filter_is_refused() {
    let mut bim: Value = serde_json::from_str(include_str!("../dax_rls/rls.bim")).unwrap();
    for r in bim["model"]["relationships"].as_array_mut().unwrap() {
        if r["name"] == "Sales_Region" {
            r["securityFilteringBehavior"] = json!("bothDirections");
            r["crossFilteringBehavior"] = json!("bothDirections");
        }
    }
    let dir = TempDir::new("engine-dax-rls-refused");
    let path = dir.path().join("refused.bim");
    std::fs::write(&path, bim.to_string()).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({ "path": path })).unwrap();
    // without View as the model reads as usual
    s.execute(
        "dax.evaluate",
        &json!({"query": "EVALUATE VALUES(Region[Region])"}),
    )
    .unwrap();
    for role in ["CatX", "East"] {
        s.execute("view.interact", &json!({"action": "view_as", "roles": [role]}))
            .unwrap();
        let e = err(&mut s, "EVALUATE VALUES(Region[Region])");
        assert!(e.contains("both directions"), "{role}: {e}");
    }
}

/// Several roles on `rls_sr.bim` (Region narrowed from Sales both ways), with values the engine
/// returned for the same roles and queries (Power BI Desktop 2.160.1151.0, 2026-12-02,
/// docs/dev/dax-oracle.md "Row-level security"): the union lists Region's blank row only for a sale
/// whose key is blank, even when each role alone keeps it (same filter twice included), the
/// one-to-one partner's unmatched row going with it; the unmatched sales still group and filter
/// under blank; a `none` role chosen with another reads like a role without filters.
#[test]
fn rls_several_roles_keep_a_blank_row_only_for_a_blank_key() {
    let mut bim: Value = serde_json::from_str(include_str!("../dax_rls/rls_sr.bim")).unwrap();
    let roles = bim["model"]["roles"].as_array_mut().unwrap();
    let read = |n: &str, t: &str, f: &str| {
        json!({"name": n, "modelPermission": "read",
               "tablePermissions": [{"name": t, "filterExpression": f}]})
    };
    roles.push(read("CatX2", "Product", "[Cat] = \"X\""));
    roles.push(read("SalesSouth2", "Sales", "[Region] = \"South\""));
    roles.push(json!({"name": "NoneRole", "modelPermission": "none"}));
    let dir = TempDir::new("engine-dax-rls-several");
    let path = dir.path().join("several.bim");
    std::fs::write(&path, bim.to_string()).unwrap();
    let byreg = "EVALUATE SUMMARIZECOLUMNS(Region[Region], \"T\", [Total])";
    let cases: &[(&[&str], &str, Value)] = &[
        (
            &["CatX", "CatX2"],
            "EVALUATE VALUES(Region[Region])",
            json!([["East"], ["West"]]),
        ),
        (
            &["CatX", "CatX2"],
            byreg,
            json!([[null, 7.0], ["East", 10.0], ["West", 20.0]]),
        ),
        (
            &["SalesSouth", "SalesSouth2"],
            "EVALUATE VALUES(Region[Region])",
            json!([]),
        ),
        (
            &["SalesSouth", "SalesSouth2"],
            "EVALUATE VALUES(Info2[Region])",
            json!([]),
        ),
        (&["SalesSouth", "SalesSouth2"], byreg, json!([[null, 7.0]])),
        (
            &["SalesSouth", "SalesBlank"],
            "EVALUATE VALUES(Region[Region])",
            json!([[null]]),
        ),
        (
            &["SalesSouth", "SalesBlank"],
            "EVALUATE VALUES(Info2[Region])",
            json!([["South"], [null]]),
        ),
        (
            &["SalesBig", "CatX"],
            "EVALUATE ROW(\"v\", CALCULATE([Total], VALUES(Region[Region])), \"f\", \
             CALCULATE([Total], FILTER(ALL(Region[Region]), ISBLANK(Region[Region]))))",
            json!([[57.0, 7.0]]),
        ),
        (
            &["CatX", "NoneRole"],
            "EVALUATE ROW(\"s\", COUNTROWS(Sales), \"t\", [Total])",
            json!([[8, 65.0]]),
        ),
    ];
    let mut wrong = Vec::new();
    for (roles, query, want) in cases {
        let mut s = Session::new();
        s.execute("file.open", &json!({ "path": path })).unwrap();
        s.execute("view.interact", &json!({"action": "view_as", "roles": roles}))
            .unwrap();
        let v = s.execute("dax.evaluate", &json!({"query": query})).unwrap();
        let r = &v["results"][0];
        let cols: Vec<String> = r["columns"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["name"].as_str().unwrap().to_string())
            .collect();
        let mut got: Vec<Value> = r["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| Value::Array(cols.iter().map(|c| row[c.as_str()].clone()).collect()))
            .collect();
        let mut want = want.as_array().unwrap().clone();
        let key = |v: &Value| v.to_string();
        got.sort_by_key(key);
        want.sort_by_key(key);
        // numbers compared as numbers (an integer total may come back as 7 or 7.0)
        let same = got.len() == want.len()
            && got.iter().zip(&want).all(|(a, b)| {
                let (a, b) = (a.as_array().unwrap(), b.as_array().unwrap());
                a.len() == b.len()
                    && a.iter().zip(b).all(|(x, y)| match (x.as_f64(), y.as_f64()) {
                        (Some(x), Some(y)) => x == y,
                        _ => x == y,
                    })
            });
        if !same {
            wrong.push(format!("{roles:?} {query}: {got:?}, engine {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A saved PBIX tells the texts of a French, a Turkish and a German model apart, and matches
/// relationship keys, as Power BI Desktop did on the same tables (`desktop/text_languages.json`),
/// and sorts them in the language's own order (G250).
#[test]
fn a_models_language_groups_texts_as_desktop() {
    let seen: Value = serde_json::from_str(include_str!("../desktop/text_languages.json")).unwrap();
    let dir = TempDir::new("text-languages");
    for c in seen["cultures"].as_array().unwrap() {
        let culture = c["culture"].as_str().unwrap();
        let mut s = Session::new();
        let mut run = |id: &str, params: Value| {
            s.execute(id, &params)
                .unwrap_or_else(|e| panic!("{culture} {id}: {e}"))
        };
        run("model.new", json!({"name": "Text", "culture": culture}));
        for (table, text, number, rows) in [
            ("Facts", "Name", "Amount", "facts"),
            ("Keys", "Key", "Rank", "keys"),
        ] {
            let rows: Vec<String> = c[rows]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| format!("{{{}, {}}}", r[0], r[1]))
                .collect();
            let m = format!(
                "#table(type table [{text} = text, {number} = Int64.Type], {{{}}})",
                rows.join(", ")
            );
            run("table.import", json!({"name": table, "m": m}));
        }
        run(
            "relationship.add",
            json!({"from": "Facts[Name]", "to": "Keys[Key]"}),
        );
        let pbix = dir.path().join(format!("{culture}.pbix"));
        run("file.save_as", json!({"path": pbix}));
        let mut s = Session::new();
        s.execute("file.open", &json!({"path": pbix})).unwrap();
        let mut rows = |query: String| -> Vec<String> {
            let v = eval(&mut s, &query);
            v["results"][0]["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| Value::from_iter(r.as_object().unwrap().values().cloned()).to_string())
                .collect()
        };
        let recorded =
            |key: &str| -> Vec<String> { c[key].as_array().unwrap().iter().map(Value::to_string).collect() };
        let values = "\"T\", CALCULATE(SUM(Facts[Amount])), \"R\", CALCULATE(COUNTROWS(Facts))";
        assert_eq!(
            rows(format!(
                "EVALUATE ADDCOLUMNS(VALUES(Facts[Name]), {values}) ORDER BY Facts[Name]"
            )),
            recorded("by_name"),
            "{culture}"
        );
        assert_eq!(
            rows(format!(
                "EVALUATE ADDCOLUMNS(VALUES('Keys'[Key]), {values}) ORDER BY 'Keys'[Key]"
            )),
            recorded("by_key"),
            "{culture}"
        );
    }
}

/// A query that finds no data in a file never refreshed advises a refresh, whether the file has
/// no data beside its model (a project) or tables written empty (a PBIX); one that finds data
/// does not.
#[test]
fn a_file_without_loaded_data_advises_a_refresh() {
    let dir = TempDir::new("dax-advice");
    let path = |n: &str| dir.path().join(n).display().to_string();
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.add",
        json!({"name": "Sales", "partition": {"source_type": "m",
               "expression": "let Source = Sql.Database(\"server.example\", \"shop\") in Source{[Schema=\"dbo\",Item=\"Sales\"]}[Data]"}}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
    );
    run(&mut s, "report.new", json!({}));
    let e = err(&mut s, "EVALUATE Sales");
    assert!(!e.contains("bicraft-cli refresh"), "nothing to refresh yet: {e}");
    run(&mut s, "file.save_as", json!({"path": path("Shop.pbip")}));
    let mut p = Session::new();
    run(&mut p, "file.open", json!({"path": path("Shop.pbip")}));
    let e = err(&mut p, "EVALUATE Sales");
    assert!(
        e.contains("data not available") && e.contains("bicraft-cli refresh"),
        "{e}"
    );
    let v = eval(&mut p, "EVALUATE {1}");
    assert!(v.get("warnings").is_none(), "{v}");

    run(
        &mut p,
        "file.convert",
        json!({"from": path("Shop.pbip"), "to": path("Shop.pbix"), "empty_tables": true}),
    );
    let mut x = Session::new();
    run(&mut x, "file.open", json!({"path": path("Shop.pbix")}));
    let v = eval(&mut x, "EVALUATE Sales");
    assert!(v["warnings"].to_string().contains("bicraft-cli refresh"), "{v}");
    let text = x
        .execute_text("dax.evaluate", &json!({"query": "EVALUATE Sales"}))
        .unwrap();
    assert!(text.contains("bicraft-cli refresh"), "{text}");
    let v = eval(&mut x, "EVALUATE {1}");
    assert!(v.get("warnings").is_none(), "{v}");
}
