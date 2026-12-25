//! What lots merged together must keep: each made one rule, and these ask for two at once.

use std::time::Duration;

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::same_tests::{Few, all_answers, inject, run, session, steps};
use crate::Session;

/// Three sales of 1.5 in a Currency, of 2^60 units each.
fn sales() -> Few {
    let mut d = Few::new();
    d.row("Prod", &[("Id", CellValue::Int(1))]);
    for _ in 0..3 {
        d.row(
            "Sales",
            &[
                ("Prod", CellValue::Int(1)),
                ("Qty", CellValue::Int(1 << 60)),
                ("Amount", CellValue::Decimal(15_000)),
            ],
        );
    }
    d
}

/// The type of a measure that averages itself in a branch never taken is not looked for without end
/// (the stack overflowed).
#[test]
fn a_type_read_through_an_average_of_itself_ends() {
    let mut s = session(&sales().0);
    for (name, dax) in [
        ("Loop", "IF(FALSE(), AVERAGEX(Sales, [Loop]), BLANK())"),
        ("Loop A", "IF(FALSE(), AVERAGEX(Sales, [Loop B]), BLANK())"),
        ("Loop B", "IF(FALSE(), MEDIANX(Prod, [Loop A]), BLANK())"),
    ] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": dax, "force": true}),
        );
    }
    every_way(
        &mut s,
        &[
            "EVALUATE ROW(\"x\", SUM(Sales[Amount]) + [Loop])",
            "EVALUATE ROW(\"x\", SUM(Sales[Amount]) + [Loop A])",
        ],
    );
}

/// Variables of many operands, each naming the one before many times, whose type a Currency beside the
/// last one asks for: each is read once, not once per way that leads to it.
#[test]
fn the_type_of_variables_that_name_each_other_many_times_is_told_soon() {
    let mut s = session(&sales().0);
    let of = |v: &str| vec![v; 200].join(" - ");
    let q = format!(
        "EVALUATE ROW(\"x\", VAR z = [Lines] - 3 VAR a = {} VAR b = {} VAR c = {} RETURN [Amt] + ({}))",
        of("z"),
        of("a"),
        of("b"),
        of("c")
    );
    let (told, end) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        every_way(&mut s, &[&q]);
        let _ = told.send(());
    });
    // (it took milliseconds, and over a minute without it)
    assert!(end.recv_timeout(Duration::from_secs(60)).is_ok());
}

/// A calculated table or column not refreshed yet is the model's: a query that gives a measure another
/// expression neither changes it nor leaves it changed.
#[test]
fn a_querys_own_measure_does_not_reach_the_models_calculated_tables() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Made"}));
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "T", "columns": [{"name": "k", "type": "int64"}], "rows": [[5]]}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "T", "name": "Number", "expression": "1"}),
    );
    run(
        &mut s,
        "table.add",
        json!({"name": "Made", "partition": {"source_type": "calculated", "expression": "ROW(\"x\", [Number])"}}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "T", "name": "Made", "data_type": "int64", "expression": "[Number]"}),
    );
    let ask = |s: &mut Session, q: &str| {
        let r = run(s, "dax.evaluate", json!({"query": q}));
        r["results"][0]["rows"][0]["[y]"].clone()
    };
    for what in ["SUM(Made[x])", "MAX(T[Made])"] {
        let own = format!("DEFINE MEASURE T[Number] = 7 EVALUATE ROW(\"y\", {what})");
        assert_eq!(ask(&mut s, &own), json!(1), "{own}");
        let plain = format!("EVALUATE ROW(\"y\", {what})");
        assert_eq!(ask(&mut s, &plain), json!(1), "after: {plain}");
    }
}

/// The rows of an answer, its numbers to ten digits: sums of doubles are added in another order.
fn rows(v: &Value) -> String {
    fn put(v: &Value, out: &mut String) {
        match v {
            Value::Number(n) => out.push_str(&match n.as_i64() {
                Some(n) => n.to_string(),
                None => format!("{:.9e}", n.as_f64().unwrap()),
            }),
            Value::Array(a) => a.iter().for_each(|x| put(x, out)),
            Value::Object(o) => o.iter().for_each(|(k, x)| {
                out.push_str(k);
                out.push('=');
                put(x, out);
                out.push(' ');
            }),
            other => out.push_str(&other.to_string()),
        }
    }
    let mut out = String::new();
    put(&v["results"][0]["rows"], &mut out);
    out
}

/// What each query answers, whichever way.
fn every_way(s: &mut Session, queries: &[&str]) {
    let mut wrong = Vec::new();
    for q in queries {
        let mut told: Vec<(String, String)> = Vec::new();
        for (way, got) in all_answers(s, q) {
            let got = got.map(|v| rows(&v));
            told.push((way, format!("{got:?}")));
        }
        println!("{q}\n  {}", told[0].1);
        for (way, got) in &told {
            if *got != told[0].1 {
                wrong.push(format!("{q}\n  {way}: {got}\n  reference: {}", told[0].1));
            }
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// Two products whose sales have a price in a Currency and a weight without a fraction.
fn priced() -> Session {
    let mut d = Few::new();
    for (k, weight, size) in [(1, 3.0, 2.0), (2, 4.0, 1.0)] {
        d.row(
            "Prod",
            &[
                ("Id", CellValue::Int(k)),
                ("Size", CellValue::Real(size)),
                ("Price", CellValue::Decimal(10_000 * k)),
            ],
        );
        for amount in [15_000, 27_777] {
            d.row(
                "Sales",
                &[
                    ("Prod", CellValue::Int(k)),
                    ("Qty", CellValue::Int(3_037_000_501 + k)),
                    ("Amount", CellValue::Decimal(amount)),
                    ("Weight", CellValue::Real(weight)),
                ],
            );
        }
    }
    session(&d.0)
}

/// A Currency and a decimal number without a fraction make a decimal number: what is made of it next is
/// not rounded to four decimals.
#[test]
fn a_currency_beside_a_decimal_constant_is_a_decimal_number() {
    every_way(
        &mut priced(),
        &[
            "EVALUATE ROW(\"x\", SUMX(Sales, Sales[Amount] + 2.0) / 7)",
            "EVALUATE ROW(\"x\", VAR w = [Mass] RETURN SUMX(Sales, Sales[Amount] - w) / 3)",
            "EVALUATE SUMMARIZECOLUMNS(Prod[Id], \"x\", SUMX(Sales, Sales[Amount] + 2.0) / 7)",
            "EVALUATE SUMMARIZECOLUMNS(Prod[Id], \"x\", SUMX(Sales, Sales[Amount] + Sales[Qty] * 2.0) / 7)",
            "EVALUATE SUMMARIZECOLUMNS(Prod[Id], \"x\", SUMX(Sales, Sales[Amount] * 2.0) / 7)",
        ],
    );
}

/// So does a variable the query defines, as one defined where it is read.
#[test]
fn a_querys_own_decimal_variable_is_a_decimal_number() {
    let mut s = priced();
    let mut ask = |q: &str| rows(&run(&mut s, "dax.evaluate", json!({"query": q})));
    let want = ask("EVALUATE ROW(\"x\", VAR w = [Mass] RETURN ([Amt] + w) / 3)");
    let got = ask("DEFINE VAR w = [Mass] EVALUATE ROW(\"x\", ([Amt] + w) / 3)");
    assert_eq!(got, want);
}

/// `EARLIER` has the type of its column where it is read once for every row.
#[test]
fn an_outer_rows_value_keeps_its_type() {
    every_way(
        &mut priced(),
        &[
            "EVALUATE SELECTCOLUMNS(Sales, \"x\", SUMX(Sales, (Sales[Amount] + EARLIER(Sales[Weight])) / 7))",
            "EVALUATE SELECTCOLUMNS(Sales, \"x\", SUMX(Sales, Sales[Qty] * EARLIER(Sales[Qty])))",
            "EVALUATE SELECTCOLUMNS(Sales, \"x\", COUNTROWS(FILTER(Sales, Sales[Qty] * EARLIER(Sales[Qty]) = 9223372048232013005)))",
            "EVALUATE SELECTCOLUMNS(Sales, \"x\", COUNTROWS(FILTER(Sales, ISINTEGER(EARLIER(Sales[Qty])))))",
        ],
    );
}

/// So has an argument of a function whose value is computed cell by cell.
#[test]
fn an_argument_computed_by_cells_keeps_its_type() {
    every_way(
        &mut priced(),
        &[
            "EVALUATE SUMMARIZECOLUMNS(Prod[Id], \"x\", ISINTEGER([Units] + [Lines]))",
            "EVALUATE SUMMARIZECOLUMNS(Prod[Id], \"x\", ISINTEGER([Units]), \"y\", ISDOUBLE([Mass]))",
            "EVALUATE SUMMARIZECOLUMNS(Prod[Id], \"x\", MOD([Units] * 3000001 + 1, [Mass]))",
            "EVALUATE SUMMARIZECOLUMNS(Prod[Id], \"x\", MOD([Units] * 3000001 + 1, 3 * [Lines]))",
            "EVALUATE SUMMARIZECOLUMNS(Prod[Id], \"x\", MAX([Units] * 3000001 + 1, [Mass]))",
        ],
    );
}

/// "Show items with no data" lists the same items under a filter that a blank passes as without it: a table of
/// columns alone listed the products of no category at every date once `[Units] <= 8` filtered it, whichever
/// had a sale.
#[test]
fn a_filter_adds_no_item_to_those_with_no_data() {
    let mut d = Few::new();
    let day = |k: i32| CellValue::DateTime(44_180.0 + f64::from(k));
    let word = |t: &str| CellValue::Text(t.into());
    for k in 0..4 {
        d.row("Cal", &[("Date", day(k))]);
    }
    d.row("Cat", &[("Key", word("K0"))]);
    for (id, cat) in [(1, "none"), (2, "K0")] {
        d.row("Prod", &[("Id", CellValue::Int(id)), ("Cat", word(cat))]);
        d.row(
            "Sales",
            &[
                ("Prod", CellValue::Int(id)),
                ("Qty", CellValue::Int(3)),
                ("Date", day(id as i32)),
            ],
        );
    }
    let mut s = Session::new();
    for (id, p) in steps(&d.0, false) {
        run(&mut s, id, p);
    }
    run(&mut s, "report.new", json!({}));
    let page = json!(s.report.as_ref().map(|r| r.pages[0].name.clone()));
    let fields: Vec<Value> = ["Cat[Key]", "Cal[Date]"]
        .iter()
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let mut shown = Vec::new();
    for filtered in [false, true] {
        let add = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields});
        let v = run(&mut s, "visual.add", add)["visual"].clone();
        if filtered {
            let p = json!({"page": page, "visual": v, "field": "[Units]", "op": "<=", "value": 8});
            run(&mut s, "visual.filter", p);
        }
        let p = json!({"page": page, "visual": v, "role": "Values", "show": true});
        run(&mut s, "visual.show_items_no_data", p);
        inject(&s, &d.0);
        for by_row in [false, true] {
            super::super::set_row_by_row_first(by_row);
            let r = run(&mut s, "visual.rows", json!({"page": page, "visual": v}));
            super::super::set_row_by_row_first(false);
            shown.push(r["data"]["rows"].clone());
        }
    }
    // the sale of no category, and the four days of the one there is
    assert_eq!(shown[0].as_array().map(Vec::len), Some(5), "{}", shown[0]);
    assert!(shown.iter().all(|x| *x == shown[0]), "{shown:#?}");
}

/// A measure under a calculation item has the type of what the item makes of it: a Currency beside a whole
/// number halved is a decimal number, as in the same formula written by hand, not cut to four decimals.
#[test]
fn a_calculation_item_gives_its_type_to_the_measure() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Typed"}));
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "T", "columns": [{"name": "k", "type": "int64"}, {"name": "a", "type": "decimal"}],
               "rows": [[4, 1.5], [6, 1.5]]}),
    );
    for (group, precedence, items) in [
        (
            "Scale",
            1,
            [
                ("Half", "SELECTEDMEASURE() * 0.5"),
                ("Same", "SELECTEDMEASURE() + 0"),
            ],
        ),
        (
            "Other",
            2,
            [
                ("Seventh", "(SELECTEDMEASURE() + [Cur]) / 7"),
                ("Seven", "(SELECTEDMEASURE() + 7) / 7"),
            ],
        ),
    ] {
        run(
            &mut s,
            "calculation_group.add",
            json!({"name": group, "precedence": precedence}),
        );
        for (name, e) in items {
            run(
                &mut s,
                "calculation_item.add",
                json!({"group": group, "name": name, "expression": e, "force": true}),
            );
        }
    }
    for (name, e) in [
        ("Cur", "SUM(T[a])"),
        ("Int", "SUM(T[k])"),
        ("Sum", "([Cur] + [Int]) / 7"),
        ("By row", "SUMX(VALUES(T[k]), [Cur] + [Int]) / 7"),
    ] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "T", "name": name, "expression": e}),
        );
    }
    let mut ask = |e: &str| {
        let r = run(
            &mut s,
            "dax.evaluate",
            json!({"query": format!("EVALUATE ROW(\"x\", {e})")}),
        );
        r["results"][0]["rows"][0]["[x]"].clone()
    };
    let half = "Scale[Name] = \"Half\"";
    let same = "Scale[Name] = \"Same\"";
    let seventh = "Other[Name] = \"Seventh\"";
    let whole = "Other[Name] = \"Seven\"";
    for (under, by_hand) in [
        (
            format!("CALCULATE(([Cur] + [Int]) / 7, {half})"),
            "([Cur] * 0.5 + [Int] * 0.5) / 7",
        ),
        // (a whole number stays one, and the sum a Currency)
        (
            format!("CALCULATE(([Cur] + [Int]) / 7, {same})"),
            "([Cur] + 0 + ([Int] + 0)) / 7",
        ),
        (
            format!("CALCULATE(SUMX(VALUES(T[k]), [Cur] + [Int]) / 7, {half})"),
            "SUMX(VALUES(T[k]), [Cur] * 0.5 + [Int] * 0.5) / 7",
        ),
        // the group applied first selects the measure under the other's item
        (
            format!("CALCULATE([Int], {seventh}, {half})"),
            "([Int] * 0.5 + [Cur] * 0.5) / 7",
        ),
        (format!("CALCULATE([Cur], {whole})"), "([Cur] + 7) / 7"),
        // the measures an item's measure reads are under no item
        (format!("CALCULATE([Sum], {same})"), "[Sum] + 0"),
        (format!("CALCULATE([By row], {same})"), "[By row] + 0"),
    ] {
        assert_eq!(ask(&under), ask(by_hand), "{under}");
    }
}

/// `ALLSELECTED` restores the query's own filters wherever it is written: in a calculation item, in what
/// a group applies without one, in a function of the model, as in a measure.
#[test]
fn allselected_out_of_a_measure_restores_the_querys_filters() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shares"}));
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "T", "columns": [{"name": "k", "type": "int64"}], "rows": [[1], [2], [5]]}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "T", "name": "Total", "expression": "SUM(T[k])"}),
    );
    let share = |s: &mut Session, more: &str, shown: &str| {
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(T[k], TREATAS({{1, 2}}, T[k]){more}, \"v\", {shown}) ORDER BY T[k]"
        );
        let r = run(s, "dax.evaluate", json!({"query": q}));
        let rows = r["results"][0]["rows"].as_array().unwrap().clone();
        rows.iter()
            .map(|r| r["[v]"].as_f64().unwrap())
            .collect::<Vec<f64>>()
    };
    let want = [1.0 / 3.0, 2.0 / 3.0];
    // (the text of the query itself does not say ALLSELECTED: it is looked for in the model)
    let of = |m: &str| format!("DIVIDE({m}, CALCULATE({m}, ALLSELECTED(T)))");
    run(
        &mut s,
        "function.add",
        json!({"name": "Share", "expression": format!("() => {}", of("[Total]"))}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "T", "name": "Shared", "expression": "Share()"}),
    );
    assert_eq!(share(&mut s, "", "[Shared]"), want, "a function");
    run(&mut s, "measure.remove", json!({"name": "Shared"}));
    run(&mut s, "function.remove", json!({"name": "Share"}));
    run(&mut s, "calculation_group.add", json!({"name": "Calc"}));
    run(
        &mut s,
        "calculation_item.add",
        json!({"group": "Calc", "name": "Share", "expression": of("SELECTEDMEASURE()")}),
    );
    let item = ", TREATAS({\"Share\"}, Calc[Name])";
    assert_eq!(share(&mut s, item, "[Total]"), want, "an item");
    run(
        &mut s,
        "calculation_item.set",
        json!({"group": "Calc", "name": "Share", "expression": "SELECTEDMEASURE()"}),
    );
    run(
        &mut s,
        "calculation_group.set",
        json!({"name": "Calc", "no_selection_expression": of("SELECTEDMEASURE()")}),
    );
    assert_eq!(share(&mut s, "", "[Total]"), want, "no item");
}

/// A decimal number a row has no value of, beside a Currency, is a decimal number still.
#[test]
fn a_blank_decimal_number_beside_a_currency_is_one() {
    let mut d = Few::new();
    d.row(
        "Sales",
        &[
            ("Prod", CellValue::Int(6)),
            ("Qty", CellValue::Int(-4)),
            ("Amount", CellValue::Decimal(2_320_000)),
            ("Weight", CellValue::Real(3.0)),
        ],
    );
    every_way(
        &mut session(&d.0),
        &[
            "EVALUATE ADDCOLUMNS(VALUES(Cat[Rank]), \"x\", SUMX(Sales, RELATED(Prod[Size]) - Sales[Amount]) / 7)",
            "EVALUATE ADDCOLUMNS(VALUES(Cat[Rank]), \"x\", SUMX(Sales, -(RELATED(Prod[Size]) - Sales[Amount])) / 7)",
            "EVALUATE ADDCOLUMNS(VALUES(Cat[Rank]), \"x\", SUMX(Sales, Sales[Amount] - RELATED(Prod[Size])) / 7)",
            "EVALUATE ADDCOLUMNS(VALUES(Cat[Rank]), \"x\", SUMX(Sales, 2 * (Sales[Amount] - RELATED(Prod[Size]))) / 7)",
            "EVALUATE ADDCOLUMNS(VALUES(Cat[Rank]), \"x\", SWITCH(TRUE(), [Lines] > 0, SUMX(Sales, -(RELATED(Prod[Size]) - Sales[Amount])), [Amt] < 0, [Lines]) / 7)",
            "EVALUATE SUMMARIZECOLUMNS(Cat[Rank], \"x\", SUMX(Sales, -(RELATED(Prod[Size]) - Sales[Amount])) / 7)",
            "EVALUATE ROW(\"x\", SUMX(Sales, -(RELATED(Prod[Size]) - Sales[Amount])) / 7)",
        ],
    );
}
