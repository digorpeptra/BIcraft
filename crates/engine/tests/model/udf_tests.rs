//! `function.add`, `function.set`, `function.rename`, `function.remove`: the model's DAX
//! user-defined functions, their validation, the calls in measures, the evaluator, and the round
//! trips through TMDL, TMSL and PBIX.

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
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
    ] {
        run(&mut s, id, p);
    }
    s
}

fn functions(s: &Session) -> Value {
    s.model
        .as_ref()
        .unwrap()
        .extra
        .get("functions")
        .cloned()
        .unwrap_or(Value::Null)
}

fn value(s: &mut Session, query: &str) -> Value {
    let v = run(s, "dax.evaluate", json!({"query": query}));
    v["results"][0]["rows"][0].clone()
}

#[test]
fn add_from_parts_validates_raises_the_level_and_evaluates_in_a_measure() {
    let mut s = shop();
    let r = run(
        &mut s,
        "function.add",
        json!({"name": "Sales.AddTax", "description": "Adds the tax",
               "parameters": [{"name": "amount", "type": "scalar", "subtype": "numeric"},
                              {"name": "rate", "default": "0.1"}],
               "body": "amount * (1 + rate)"}),
    );
    assert_eq!(
        r["function"]["expression"],
        "(amount : SCALAR NUMERIC, rate = 0.1) => amount * (1 + rate)"
    );
    assert_eq!(r["function"]["parameters"][0]["mode"], "VAL");
    assert_eq!(r["function"]["parameters"][1]["default"], "0.1");
    let f = &functions(&s)[0];
    assert_eq!(f["name"], "Sales.AddTax");
    assert_eq!(f["description"], "Adds the tax");
    assert!(f["lineageTag"].is_string());
    assert!(s.model.as_ref().unwrap().compatibility_level >= Some(1702));
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "With Tax", "expression": "Sales.AddTax([Total])"}),
    );
    let row = value(
        &mut s,
        "EVALUATE ROW(\"x\", [With Tax], \"y\", Sales.AddTax(10, 1))",
    );
    let x = row["[x]"].as_f64().unwrap();
    assert!((x - 24.2).abs() < 1e-9, "{row}");
    assert_eq!(row["[y]"], 20.0, "{row}");
    // one undo takes the function back
    run(&mut s, "measure.remove", json!({"name": "With Tax"}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(functions(&s), Value::Null);
}

#[test]
fn bad_definitions_and_calls_are_refused() {
    let mut s = shop();
    for (p, why) in [
        (json!({"name": "SUM", "expression": "() => 1"}), "built-in"),
        (json!({"name": "My Func", "expression": "() => 1"}), "no spaces"),
        (
            json!({"name": "A..B", "expression": "() => 1"}),
            "consecutive periods",
        ),
        (
            json!({"name": "F", "expression": "(x) => x + [Nope]"}),
            "invalid DAX",
        ),
        (
            json!({"name": "F", "expression": "(x : NUMBER) => x"}),
            "invalid DAX",
        ),
        (json!({"name": "F", "expression": "x * 2"}), "invalid DAX"),
        (json!({"name": "F", "expression": "(x) => F(x)"}), "invalid DAX"),
        (
            json!({"name": "F", "body": "1", "parameters": [{"name": "a b"}]}),
            "parameter name",
        ),
        (
            json!({"name": "F", "body": "1", "parameters": [{"name": "x", "type": "Number"}]}),
            "unknown type",
        ),
        (
            json!({"name": "F", "expression": "() => 1", "body": "1"}),
            "not both",
        ),
        (json!({"name": "F"}), "required"),
        (json!({"name": "F", "expression": 1}), ""),
        (json!({"name": "F", "expression": "() => 1", "nope": 1}), ""),
    ] {
        let e = s.execute("function.add", &p).unwrap_err();
        assert!(e.contains(why), "{p}: {e}");
    }
    assert_eq!(functions(&s), Value::Null);
    run(
        &mut s,
        "function.add",
        json!({"name": "Twice", "expression": "(x : NUMERIC) => x * 2"}),
    );
    assert!(
        s.execute("function.add", &json!({"name": "twice", "expression": "() => 1"}))
            .is_err()
    );
    // calls in measures: arity and argument kinds
    for (expr, why) in [
        ("Twice()", "argument"),
        ("Twice(1, 2)", "argument"),
        ("Twice(Sales)", "scalar"),
    ] {
        let e = s
            .execute(
                "measure.add",
                &json!({"table": "Sales", "name": "M", "expression": expr}),
            )
            .unwrap_err();
        assert!(e.contains(why), "{expr}: {e}");
    }
    // mutual recursion through function.set
    run(
        &mut s,
        "function.add",
        json!({"name": "Other", "expression": "(x) => Twice(x)"}),
    );
    let e = s
        .execute(
            "function.set",
            &json!({"name": "Twice", "expression": "(x) => Other(x)"}),
        )
        .unwrap_err();
    assert!(e.contains("recursive"), "{e}");
    for bad in [
        json!({"name": "Nope", "body": "1"}),
        json!({"name": "Twice"}),
        json!({"name": "Twice", "hidden": "yes"}),
    ] {
        assert!(s.execute("function.set", &bad).is_err(), "{bad}");
    }
}

#[test]
fn set_rename_and_remove_follow_the_calls() {
    let mut s = shop();
    run(
        &mut s,
        "function.add",
        json!({"name": "Twice", "expression": "(x : NUMERIC) => x * 2"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Double", "expression": "Twice([Total])"}),
    );
    // the body alone: the parameters stay
    let r = run(
        &mut s,
        "function.set",
        json!({"name": "twice", "body": "x * 3", "hidden": true}),
    );
    assert_eq!(r["function"]["expression"], "(x : NUMERIC) => x * 3");
    assert_eq!(functions(&s)[0]["isHidden"], true);
    assert_eq!(value(&mut s, "EVALUATE ROW(\"x\", [Double])")["[x]"], 66.0);
    // a signature change that breaks the measure is reported
    let r = run(
        &mut s,
        "function.set",
        json!({"name": "Twice", "parameters": [{"name": "x"}, {"name": "y"}]}),
    );
    assert_eq!(r["broken"][0]["name"], "Double", "{r}");
    run(&mut s, "edit.undo", json!({}));
    // rename: the measure's call follows
    let r = run(
        &mut s,
        "function.rename",
        json!({"name": "Twice", "new_name": "Math.Triple"}),
    );
    assert_eq!(r["calls_rewritten"], 1, "{r}");
    let m = run(&mut s, "measure.get", json!({"name": "Double"}));
    assert_eq!(m["expression"], "Math.Triple([Total])");
    assert!(
        s.execute(
            "function.rename",
            &json!({"name": "Math.Triple", "new_name": "SUM"})
        )
        .is_err()
    );
    // remove: refused while called, unless force
    let e = s
        .execute("function.remove", &json!({"name": "Math.Triple"}))
        .unwrap_err();
    assert!(e.contains("measure"), "{e}");
    let r = run(
        &mut s,
        "function.remove",
        json!({"name": "Math.Triple", "force": true}),
    );
    assert_eq!(r["removed"], "Math.Triple");
    assert_eq!(functions(&s), Value::Null);
    assert!(
        s.execute("function.remove", &json!({"name": "Math.Triple"}))
            .is_err()
    );
}

#[test]
fn functions_round_trip_through_tmdl_tmsl_and_pbix() {
    let tmp = TempDir::new("engine-udf-save");
    for (format, file) in [
        ("pbip-tmdl", "Shop.pbip"),
        ("pbip-tmsl", "ShopT.pbip"),
        ("bim", "Shop.bim"),
        ("pbix", "Shop.pbix"),
    ] {
        let mut s = shop();
        run(
            &mut s,
            "function.add",
            json!({"name": "AddTax", "description": "Adds the tax",
                   "expression": "(amount : NUMERIC, rate : NUMERIC = 0.1) =>\n    amount * (1 + rate)"}),
        );
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": "With Tax", "expression": "AddTax([Total])"}),
        );
        // reference types keep the case they were written in
        run(
            &mut s,
            "function.add",
            json!({"name": "AllOf",
                   "expression": "(m : MeasureRef, t : tableref, c : ColumnRef expr) => CALCULATE(m, ALL(c), t)"}),
        );
        let before = functions(&s);
        let path = tmp.path().join(file);
        run(&mut s, "file.save_as", json!({"path": path, "format": format}));
        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": path}));
        assert_eq!(back.model_error, None, "{format}");
        assert_eq!(functions(&back), before, "{format}");
        let v = run(
            &mut back,
            "dax.validate",
            json!({"expression": "AddTax(1, 2, 3)"}),
        );
        assert_eq!(v["valid"], false, "{format}: {v}");
        let v = run(
            &mut back,
            "dax.validate",
            json!({"expression": "AllOf([Total], Sales, Sales[Amount] + 1)", "table": "Sales"}),
        );
        assert_eq!(v["valid"], false, "{format}: {v}");
        let row = value(
            &mut back,
            "EVALUATE ROW(\"x\", AllOf([Total], Sales, Sales[Amount]))",
        );
        assert_eq!(row["[x]"], 22.0, "{format}: {row}");
    }
}

/// G97: a rename reaches the report-level measures' calls, in the same undo step.
#[test]
fn rename_follows_into_report_measures() {
    let mut s = shop();
    run(
        &mut s,
        "function.add",
        json!({"name": "Twice", "expression": "(x : NUMERIC) => x * 2"}),
    );
    run(&mut s, "report.new", json!({}));
    run(
        &mut s,
        "report_measure.add",
        json!({"table": "Sales", "name": "Doubled", "expression": "Twice([Total])"}),
    );
    let expr = |s: &mut Session| {
        let l = run(s, "report_measure.list", json!({}));
        l["measures"][0]["expression"].as_str().unwrap().to_string()
    };
    let r = run(
        &mut s,
        "function.rename",
        json!({"name": "twice", "new_name": "Math.Double"}),
    );
    assert_eq!(r["report_calls_rewritten"][0]["name"], "Doubled", "{r}");
    assert_eq!(expr(&mut s), "Math.Double([Total])");
    let l = run(&mut s, "report_measure.list", json!({}));
    assert_ne!(l["measures"][0]["valid"], false, "{l}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(expr(&mut s), "Twice([Total])");
}

/// G97: `model.validate` lists a function whose body stopped validating after a model change.
#[test]
fn validate_lists_a_function_that_stops_validating() {
    let mut s = shop();
    run(
        &mut s,
        "function.add",
        json!({"name": "AllAmount", "expression": "() => SUM(Sales[Amount])"}),
    );
    let v = run(&mut s, "model.validate", json!({}));
    assert_eq!(v["valid"], true, "{v}");
    // the column goes; the function's body no longer binds
    run(
        &mut s,
        "column.remove",
        json!({"table": "Sales", "name": "Amount", "force": true}),
    );
    let v = run(&mut s, "model.validate", json!({}));
    assert_eq!(v["valid"], false, "{v}");
    let listed = v["objects_with_diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["kind"] == "function")
        .cloned()
        .unwrap_or_else(|| panic!("no function listed: {v}"));
    assert_eq!(listed["name"], "AllAmount");
    assert_eq!(listed["valid"], false);
}

/// Sales by region, with a hand-written `CALCULATE([Total], ALL(Sales[Region]))` measure.
fn regions() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.import",
            json!({"name": "Sales", "m": "#table(type table [Region = text, Amount = number], \
                   {{\"North\", 10}, {\"North\", 5}, {\"South\", 7}, {\"West\", 3}})"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Hand",
                   "expression": "CALCULATE([Total], ALL(Sales[Region]))"}),
        ),
    ] {
        run(&mut s, id, p);
    }
    s
}

fn rows(s: &mut Session, query: &str) -> Vec<Value> {
    let v = run(s, "dax.evaluate", json!({"query": query}));
    v["results"][0]["rows"].as_array().cloned().unwrap_or_default()
}

/// G97: reference parameters reach the body as the real column, measure and table, so `ALL`,
/// `CALCULATE` and `SUMMARIZECOLUMNS` there act on them as in a measure written by hand.
#[test]
fn reference_parameters_evaluate_as_the_objects_they_name() {
    let mut s = regions();
    for (name, expression) in [
        ("AllOf", "(m : MEASUREREF, c : COLUMNREF) => CALCULATE(m, ALL(c))"),
        ("Groups", "(c : COLUMNREF) => COUNTROWS(SUMMARIZECOLUMNS(c))"),
        ("RowsOf", "(t : TABLEREF) => COUNTROWS(ALL(t))"),
        ("Biggest", "(t : TABLEREF) => MAXX(ALL(t), t[Amount])"),
        ("Either", "(r : ANYREF) => COUNTROWS(VALUES(r))"),
    ] {
        run(
            &mut s,
            "function.add",
            json!({"name": name, "expression": expression}),
        );
    }
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Via UDF", "expression": "AllOf([Total], Sales[Region])"}),
    );
    let got = rows(
        &mut s,
        "EVALUATE SUMMARIZECOLUMNS(Sales[Region], \"t\", [Total], \"h\", [Hand], \
         \"u\", [Via UDF], \"g\", Groups(Sales[Region]), \"r\", RowsOf(Sales), \
         \"e\", Either(Sales[Region]), \"x\", Biggest('Sales'))",
    );
    assert_eq!(got.len(), 3, "{got:?}");
    for r in &got {
        assert_eq!(r["[u]"], r["[h]"], "{r}");
        // ALL(column) lifted the region's filter: wider than the region's own total
        assert!(r["[h]"].as_f64() > r["[t]"].as_f64(), "{r}");
        // the region filter still applies to the column the function names
        assert_eq!(r["[g]"], 1.0, "{r}");
        assert_eq!(r["[e]"], 1.0, "{r}");
        assert_eq!(r["[r]"], 4.0, "{r}");
        assert_eq!(r["[x]"], 10.0, "{r}");
    }
}

/// G97: a call site that passes an expression where the function declares a reference is
/// refused, with the parameter and what it takes in the message.
#[test]
fn reference_parameters_refuse_expressions_at_the_call_site() {
    let mut s = regions();
    run(
        &mut s,
        "function.add",
        json!({"name": "AllOf", "expression": "(m : MEASUREREF, c : COLUMNREF) => CALCULATE(m, ALL(c))"}),
    );
    let v = run(
        &mut s,
        "dax.validate",
        json!({"expression": "AllOf([Total], IF(TRUE(), Sales[Region]))", "table": "Sales"}),
    );
    assert_eq!(v["valid"], false, "{v}");
    let message = v["diagnostics"][0]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("`c`") && message.contains("column reference"),
        "{v}"
    );
    assert!(
        s.execute(
            "measure.add",
            &json!({"table": "Sales", "name": "Bad", "expression": "AllOf(CALCULATE([Total]), Sales[Region])"}),
        )
        .is_err()
    );
}

/// G97: the references of a function are its calls (not a string, not the definition), those of
/// a parameter its uses in the definition, each at its line and column.
#[test]
fn references_of_a_function_and_of_a_parameter() {
    let mut s = shop();
    for (id, p) in [
        (
            "function.add",
            json!({"name": "Tax", "expression": "(amount, rate = 0.1) =>\n    amount * rate"}),
        ),
        (
            "function.add",
            json!({"name": "Net", "expression": "(x) => x - Tax(x)"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "T", "expression": "VAR s = \"Tax(1)\"\nRETURN tax([Total]) + Tax(1, 2)"}),
        ),
    ] {
        run(&mut s, id, p);
    }
    let rev = s.revision;
    let r = run(&mut s, "function.references", json!({"name": "TAX"}));
    let at: Vec<(&str, u64, u64)> = r["references"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            (
                x["name"].as_str().unwrap(),
                x["line"].as_u64().unwrap(),
                x["column"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(at, [("T", 2, 8), ("T", 2, 23), ("Net", 1, 12)], "{r}");
    let r = run(
        &mut s,
        "function.references",
        json!({"name": "Tax", "parameter": "rate"}),
    );
    assert_eq!(
        (&r["declared"]["line"], &r["declared"]["column"]),
        (&json!(1), &json!(10))
    );
    assert_eq!(r["count"], 1, "{r}");
    assert_eq!(r["references"][0]["text"], "amount * rate");
    assert_eq!(s.revision, rev, "read-only");
    for bad in [
        json!({"name": "Nope"}),
        json!({"name": "Tax", "parameter": "nope"}),
        json!({}),
    ] {
        assert!(s.execute("function.references", &bad).is_err(), "{bad}");
    }
}

/// G97: renaming a parameter follows its uses and its `@param` tag, leaves the callers alone,
/// and is one undo step; a name the body already uses changes nothing.
#[test]
fn a_parameter_is_renamed_with_its_doc_comment() {
    let mut s = shop();
    run(
        &mut s,
        "function.add",
        json!({"name": "Tax", "expression": "(amount, rate = 0.1) => VAR r = rate RETURN amount * r",
               "description": "The tax\n@param {NUMERIC} rate - the rate"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "T", "expression": "Tax([Total], 0.5)"}),
    );
    let rename = |to: &str| json!({"name": "tax", "parameter": "RATE", "new_name": to});
    for bad in ["amount", "r", "a b", "return"] {
        let before = functions(&s);
        assert!(
            s.execute("function.rename_parameter", &rename(bad)).is_err(),
            "{bad}"
        );
        assert_eq!(functions(&s), before);
    }
    let r = run(&mut s, "function.rename_parameter", rename("share"));
    assert_eq!(r["uses_rewritten"], 1, "{r}");
    let f = &functions(&s)[0];
    assert_eq!(
        f["expression"],
        "(amount, share = 0.1) => VAR r = share RETURN amount * r"
    );
    assert_eq!(f["description"], "The tax\n@param {NUMERIC} share - the rate");
    assert_eq!(value(&mut s, "EVALUATE ROW(\"x\", [T])")["[x]"], 11.0);
    run(&mut s, "edit.undo", json!({}));
    assert!(
        functions(&s)[0]["description"]
            .as_str()
            .unwrap()
            .contains("rate -")
    );
}

/// G97: a query's `///` comment is the saved function's description, kept when a later query has
/// none, and `dax.functions` describes the function with it.
#[test]
fn a_doc_comment_is_saved_and_described() {
    let mut s = shop();
    let q = |doc: &str, body: &str| json!({"query": format!("DEFINE\n{doc}    FUNCTION Tax = (amount, rate = 0.1) => {body}\nEVALUATE {{Tax(1)}}")});
    let doc = "    /// The tax\n    /// @param {NUMERIC} rate - the rate\n";
    run(&mut s, "dax.apply_define", q(doc, "amount * rate"));
    let described = |s: &Session| functions(s)[0]["description"].clone();
    assert_eq!(described(&s), "The tax\n@param {NUMERIC} rate - the rate");
    run(&mut s, "dax.apply_define", q("", "amount * rate * 2"));
    assert_eq!(described(&s), "The tax\n@param {NUMERIC} rate - the rate");
    // the comment alone is a change
    let r = run(
        &mut s,
        "dax.apply_define",
        q("    /// Twice the tax\n", "amount * rate * 2"),
    );
    assert_eq!(r["updated"], 1, "{r}");
    assert_eq!(described(&s), "Twice the tax");
    let r = run(&mut s, "dax.functions", json!({"query": "tax"}));
    let f = r["functions"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(f["signature"], "Tax(amount[, rate = 0.1])");
    assert_eq!(f["description"], "Twice the tax");
}

/// G97: hidden and captured names, evaluated.
#[test]
fn a_hidden_parameter_and_a_captured_name_keep_their_values() {
    let mut s = shop();
    for (name, expression) in [
        ("Hid", "(t) => VAR t = 2 RETURN t"),
        ("PerRow", "(t) => SUMX(Sales, VAR t = Sales[Amount] RETURN t) + t"),
        ("Plus", "(x : SCALAR EXPR) => VAR t = 2 RETURN t * 10 + x"),
        ("CountSales", "() => COUNTROWS(Sales)"),
        ("Dflt", "(b = a + 1, a) => a * b"),
    ] {
        run(
            &mut s,
            "function.add",
            json!({"name": name, "expression": expression}),
        );
    }
    for (call, expected) in [
        ("Hid(7)", 2.0),
        ("PerRow(100)", 122.0),
        ("VAR t = 5 RETURN Plus(t)", 25.0),
        (
            "VAR Sales = FILTER(Sales, Sales[Amount] > 6) RETURN CountSales() * 10 + COUNTROWS(Sales)",
            32.0,
        ),
        ("Dflt(, 3)", 12.0),
    ] {
        let row = value(&mut s, &format!("EVALUATE ROW(\"x\", {call})"));
        assert_eq!(row["[x]"].as_f64(), Some(expected), "{call}: {row}");
    }
}
