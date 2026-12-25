//! Chains of thousands of operators (G317): evaluated from left to right in every way the
//! evaluator has (a value, a block of rows, a filter, a measure per cell), with the rounding of
//! the same operators written as short chains.

use serde_json::{Value, json};

use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id}: {}", e.chars().take(400).collect::<String>()))
}

/// 200 rows: `Amount`, a decimal number whose sums round, and `Region`, one of three.
fn shop() -> Session {
    let rows: Vec<String> = (0..200)
        .map(|i| format!("{{{}, \"R{}\"}}", f64::from(i) * 0.37 + 0.1, i % 3))
        .collect();
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let m = format!(
        "#table(type table [Amount = number, Region = text], {{{}}})",
        rows.join(", ")
    );
    run(&mut s, "table.import", json!({"name": "Sales", "m": m}));
    s
}

/// `operands` joined by the operators of `ops` in turn.
fn chain(operands: &[String], ops: &[&str]) -> String {
    let mut out = String::new();
    for (i, o) in operands.iter().enumerate() {
        if i > 0 {
            out.push_str(&format!(" {} ", ops[(i - 1) % ops.len()]));
        }
        out.push_str(o);
    }
    out
}

/// The same operators as [`chain`], from left to right, 50 to a variable.
fn in_steps(operands: &[String], ops: &[&str]) -> String {
    let mut out = String::new();
    let mut at = 0usize;
    for (k, piece) in operands.chunks(50).enumerate() {
        out.push_str(&format!("VAR s{k} = "));
        for (j, o) in piece.iter().enumerate() {
            if j == 0 && k > 0 {
                out.push_str(&format!("s{} ", k - 1));
            }
            if at > 0 {
                out.push_str(&format!("{} ", ops[(at - 1) % ops.len()]));
            }
            out.push_str(&format!("{o} "));
            at += 1;
        }
    }
    out.push_str(&format!("RETURN s{}", operands.chunks(50).count() - 1));
    out
}

fn rows(s: &mut Session, query: &str) -> Value {
    run(s, "dax.evaluate", json!({"query": query}))["results"][0]["rows"].clone()
}

#[test]
fn a_long_chain_gives_the_value_of_its_short_steps() {
    let mut s = shop();
    let numbers: Vec<String> = (0..3000).map(|i| format!("{}.{}", i % 7, i % 97 + 1)).collect();
    let near_one: Vec<String> = (0..3000).map(|i| format!("1.00{}", i % 97 + 1)).collect();
    let mixed: Vec<String> = (0..3000)
        .map(|i| match i % 4 {
            0 => "Sales[Amount]".to_string(),
            1 => format!("0.{}", i % 89 + 1),
            2 => "SUM(Sales[Amount])".to_string(),
            _ => "3".to_string(),
        })
        .collect();
    // the sum in Rust, from left to right
    let mut expected = 0.0f64;
    for (i, n) in numbers.iter().enumerate() {
        let x: f64 = n.parse().unwrap();
        expected = match i {
            0 => x,
            i if i % 2 == 1 => expected + x,
            _ => expected - x,
        };
    }
    let r = rows(&mut s, &format!("EVALUATE {{{}}}", chain(&numbers, &["+", "-"])));
    assert_eq!(r[0]["[Value]"].as_f64(), Some(expected));

    let sales = |body: String| format!("EVALUATE ROW(\"x\", SUMX(Sales, {body}))");
    let grouped = |body: String| {
        format!("EVALUATE SUMMARIZECOLUMNS(Sales[Region], \"x\", {body}) ORDER BY Sales[Region]")
    };
    let filtered = |body: String| format!("EVALUATE ROW(\"x\", COUNTROWS(FILTER(Sales, {body} > 60000)))");
    let where_ =
        |body: String| format!("EVALUATE ROW(\"x\", CALCULATE(COUNTROWS(Sales), Sales[Amount] > {body}))");
    let row = |body: String| format!("EVALUATE ROW(\"x\", {body})");
    let sums: Vec<String> = mixed
        .iter()
        .map(|m| {
            m.replace("Sales[Amount]", "MAX(Sales[Amount])")
                .replace("SUM(MAX(Sales[Amount]))", "SUM(Sales[Amount])")
        })
        .collect();
    let small: Vec<String> = (0..2999).map(|i| format!("0.0{}", i % 89 + 1)).collect();
    let queries: [(&str, String, String); 7] = [
        (
            "products",
            row(chain(&near_one, &["*", "/", "*"])),
            row(in_steps(&near_one, &["*", "/", "*"])),
        ),
        (
            "powers",
            row(chain(&near_one, &["^"])),
            row(in_steps(&near_one, &["^"])),
        ),
        (
            "rows",
            sales(chain(&mixed, &["+", "-", "+"])),
            sales(in_steps(&mixed, &["+", "-", "+"])),
        ),
        (
            "groups",
            grouped(chain(&sums, &["+", "-", "+"])),
            grouped(in_steps(&sums, &["+", "-", "+"])),
        ),
        (
            "filter",
            filtered(chain(&mixed, &["+"])),
            filtered(format!("({})", in_steps(&mixed, &["+"]))),
        ),
        (
            "calculate",
            where_(chain(&small, &["+", "-", "+"])),
            where_(format!("({})", in_steps(&small, &["+", "-", "+"]))),
        ),
        (
            "comparisons",
            row(format!(
                "1 = 2 = {}",
                chain(&vec!["TRUE".to_string(); 3000], &["=", "<>"])
            )),
            row("TRUE".into()),
        ),
    ];
    for (what, long, short) in queries {
        let (a, b) = (rows(&mut s, &long), rows(&mut s, &short));
        assert!(!b[0].is_null() && b[0]["[x]"] != Value::Null, "{what}: {b}");
        assert_eq!(a, b, "{what}");
    }
}

/// A whole number past 2^53 stays whole along the chain, as in a short one.
#[test]
fn a_long_chain_of_whole_numbers_keeps_its_last_digits() {
    let mut s = shop();
    let ones = vec!["1".to_string(); 1001];
    let r = rows(
        &mut s,
        &format!(
            "EVALUATE ROW(\"x\", FORMAT({} + 9007199254740000 + 2, \"0\"))",
            chain(&ones, &["+"])
        ),
    );
    assert_eq!(r[0]["[x]"], "9007199254741003");
}

/// The type of a sum is told whatever its length: whole numbers make a whole number, and one decimal
/// number makes all of it decimal, its last digits those of a double.
#[test]
fn a_sum_has_the_type_of_its_operands_whatever_its_length() {
    let mut s = shop();
    let ones = |n: usize| chain(&vec!["1".to_string(); n], &["+"]);
    for n in [3, 9, 10, 60, 128, 129, 400] {
        let whole = rows(&mut s, &format!("EVALUATE ROW(\"x\", {})", ones(n)));
        assert_eq!(whole[0]["[x]"], json!(n), "{n} ones");
        // 0.5 + 0.5 is a decimal number, though it shows no decimals
        let q = format!(
            "EVALUATE ROW(\"x\", (0.5 + 0.5) + {} + 9007199254740993)",
            ones(n)
        );
        let want = 1.0 + n as f64 + 9_007_199_254_740_992.0;
        assert_eq!(
            rows(&mut s, &q)[0]["[x]"],
            json!(want),
            "a half twice and {n} ones"
        );
    }
}

/// Measures of many operands that name one another: the type of each is told once, not once for each
/// way down to it (this test would not end).
#[test]
fn the_type_of_measures_of_measures_is_told_once() {
    let mut s = shop();
    let measure = |name: &str, of: &str| {
        let body = chain(&vec![of.to_string(); 3000], &["+"]);
        format!("MEASURE Sales[{name}] = {body} ")
    };
    let q = format!(
        "DEFINE {}{}{} EVALUATE ROW(\"x\", IF(COUNTROWS(Sales) < 0, [C], 7))",
        measure("A", "COUNTROWS(Sales)"),
        measure("B", "[A]"),
        measure("C", "[B]")
    );
    assert_eq!(rows(&mut s, &q)[0]["[x]"].as_f64(), Some(7.0));
}

/// A measure with such a chain is kept, evaluated and refreshed like another.
#[test]
fn a_measure_with_a_long_chain_is_accepted() {
    let mut s = shop();
    let body = chain(&vec!["SUM(Sales[Amount])".to_string(); 2000], &["+"]);
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Long", "expression": body}),
    );
    run(
        &mut s,
        "column.rename",
        json!({"table": "Sales", "name": "Amount", "new_name": "Net"}),
    );
    let r = rows(&mut s, "EVALUATE ROW(\"x\", [Long] / SUM(Sales[Net]))");
    let x = r[0]["[x]"].as_f64().unwrap();
    assert!((x - 2000.0).abs() < 1e-6, "{x}");
}
