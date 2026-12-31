//! Questions answered outside BIcraft (`crates/engine/tests/judged/`): the plan by blocks and the engine as it is against DuckDB
//! and PostgreSQL, over rows of our own. The other comparisons have our general evaluator for a judge: a fault it shares with
//! the plan is seen here alone.

use serde_json::{Value, json};

use super::super::same_tests::reference;
use super::super::storage_tests::evaluate;
use super::tests::by_blocks;
use crate::Session;

/// The texts of a model in en-US, where the case of the letters A to Z alone is not told.
fn folded(v: &Value) -> Value {
    match v {
        Value::String(s) => Value::String(s.to_ascii_lowercase()),
        v => v.clone(),
    }
}

/// `ours` as the judge has it: a day without its hours; a number to the digits a double keeps, or `near`, for an average or a
/// quotient of amounts is an amount in DAX, of four decimals.
fn same(ours: &Value, right: &Value, near: f64) -> bool {
    match (ours, right) {
        (Value::Number(a), Value::Number(b)) => match (a.as_f64(), b.as_f64()) {
            (Some(a), Some(b)) => (a - b).abs() <= (a.abs().max(b.abs()) * 1e-9).max(near),
            _ => false,
        },
        (Value::String(a), Value::String(b)) => a == b || a.strip_suffix("t00:00:00") == Some(b.as_str()),
        (a, b) => a == b,
    }
}

/// Whether the rows are those of the judge, in any order.
fn agree(got: &Value, q: &Value, near: f64) -> bool {
    let rows = got["results"][0]["rows"].as_array().unwrap();
    let columns = q["columns"].as_array().unwrap();
    let mut left: Vec<Vec<Value>> = (rows.iter())
        .map(|r| columns.iter().map(|c| folded(&r[c.as_str().unwrap()])).collect())
        .collect();
    let right = q["rows"].as_array().unwrap();
    left.len() == right.len()
        && right.iter().all(|r| {
            let r = r.as_array().unwrap();
            let at = left
                .iter()
                .position(|o| o.iter().zip(r).all(|(o, r)| same(o, r, near)));
            at.map(|at| left.swap_remove(at)).is_some()
        })
}

#[test]
fn questions_of_reports_are_answered_as_other_engines_do() {
    let kept: Value = serde_json::from_str(include_str!("../tests/judged/questions.json")).unwrap();
    let near = kept["near"].as_f64().unwrap();
    let mut s = Session::new();
    for c in kept["model"].as_array().unwrap() {
        s.execute(c["command"].as_str().unwrap(), &c["params"]).unwrap();
    }
    let mut wrong = Vec::new();
    for q in kept["questions"].as_array().unwrap() {
        let dax = q["dax"].as_str().unwrap();
        let (plan, why) = by_blocks(&mut s, dax);
        for (who, got) in [("plan", plan), ("engine as it is", evaluate(&mut s, dax, true))] {
            // (what Power BI Desktop has an error for, where SQL has rows: docs/formats/dax-functions.md, "Days that do not follow
            // each other")
            if let Some(why) = q["refused"].as_str() {
                if !got.as_ref().is_err_and(|e| e.contains(why)) {
                    wrong.push(format!(
                        "{who}: {dax}\n  is to be refused: {why}\n  got   {got:?}"
                    ));
                }
                continue;
            }
            if !got.as_ref().is_ok_and(|g| agree(g, q, near)) {
                let got = got.map(|g| g["results"][0]["rows"].to_string());
                wrong.push(format!(
                    "{who} {why:?}: {dax}\n  right {}\n  got   {got:?}",
                    q["rows"]
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}\n{} wrong", wrong.join("\n\n"), wrong.len());
}

/// A distinct count counts the blank (<https://learn.microsoft.com/dax/distinctcount-function-dax>): a customer whose only sale has no
/// product has one, and is among those whose count is not blank.
#[test]
fn a_member_whose_rows_hold_only_a_blank_has_a_distinct_count() {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "blanks"})).unwrap();
    for (name, m) in [
        (
            "Customer",
            "#table(type table [Id = Int64.Type], {{1}, {2}, {3}, {4}})",
        ),
        (
            "Sales",
            "#table(type table [Customer = Int64.Type, Product = Int64.Type], {{1, null}, {2, 7}, {3, 7}, {3, null}})",
        ),
    ] {
        let m = format!("let Source = {m} in Source");
        s.execute("table.import", &json!({"name": name, "m": m})).unwrap();
    }
    s.execute(
        "relationship.add",
        &json!({"from": "Sales[Customer]", "to": "Customer[Id]"}),
    )
    .unwrap();
    let count = "CALCULATE(DISTINCTCOUNT(Sales[Product]))";
    let q = format!(
        "EVALUATE ROW(\"some\", COUNTROWS(FILTER(VALUES(Customer[Id]), NOT ISBLANK({count}))), \
         \"none\", COUNTROWS(FILTER(Customer, ISBLANK({count}))), \
         \"first\", COUNTROWS(TOPN(2, FILTER(VALUES(Customer[Id]), NOT ISBLANK({count})), {count}, ASC)))"
    );
    for got in [by_blocks(&mut s, &q).0, evaluate(&mut s, &q, true)] {
        let row = got.unwrap()["results"][0]["rows"][0].clone();
        assert_eq!(row, json!({"[some]": 3, "[none]": 1, "[first]": 2}), "{q}");
    }
}

/// Numbers beside a text in one column of the question are numbers to the column made of it: they were read as dates.
#[test]
fn numbers_beside_texts_stay_numbers() {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "mixed"})).unwrap();
    let m = "let Source = Table.FromList(List.Numbers(0, 5000), each {_, Number.Mod(_, 4) + 0.5}, \
             type table [Id = Int64.Type, Weight = number]) in Source";
    s.execute("table.import", &json!({"name": "T", "m": m})).unwrap();
    let q = "DEFINE COLUMN T[k] = IF(T[Weight] > 3, \"heavy\", T[Weight]) COLUMN T[l] = T[k] & \"\" \
             EVALUATE SUMMARIZECOLUMNS(T[l], \"n\", COUNTROWS(T)) ORDER BY T[l]";
    for got in [by_blocks(&mut s, q).0, evaluate(&mut s, q, true)] {
        let got = got.unwrap()["results"][0]["rows"].clone();
        let got: Vec<_> = (got.as_array().unwrap().iter())
            .map(|r| (r["T[l]"].as_str().unwrap(), r["[n]"].as_u64().unwrap()))
            .collect();
        assert_eq!(
            got,
            [("0.5", 1250), ("1.5", 1250), ("2.5", 1250), ("heavy", 1250)]
        );
    }
}

/// The blank member of a table is that of rows without a match
/// (<https://learn.microsoft.com/power-bi/transform-model/desktop-relationships-understand>, "Regular relationships"): over
/// relationships that filter both ways, rows kept for a blank of theirs do not show it, two tables away either.
#[test]
fn a_blank_kept_by_a_filter_is_no_row_without_a_match() {
    let (lost_sale, lost_product) = (", {9, \"n\"}", ", {3, 9, \"red\"}");
    for (products, sales, column, want) in [
        // a sale of no product, which is not among those without a note
        ("", lost_sale, "Sales[Note]", vec!["Bikes"]),
        // the product it has none of is without a color, as product 1
        ("", lost_sale, "Product[Color]", vec!["", "Bikes"]),
        // a red product of no family
        (lost_product, "", "Product[Color]", vec!["Bikes"]),
        (lost_product, "", "Sales[Note]", vec!["Bikes"]),
    ] {
        let mut s = Session::new();
        s.execute("model.new", &json!({"name": "both"})).unwrap();
        for (name, columns, rows) in [
            (
                "Family",
                "Id = Int64.Type, Name = text",
                "{1, \"Bikes\"}, {2, \"Parts\"}".to_string(),
            ),
            (
                "Product",
                "Id = Int64.Type, Family = Int64.Type, Color = text",
                format!("{{1, 1, null}}, {{2, 2, \"red\"}}{products}"),
            ),
            (
                "Sales",
                "Product = Int64.Type, Note = text",
                format!("{{1, null}}, {{2, \"n\"}}{sales}"),
            ),
        ] {
            let m = format!("let Source = #table(type table [{columns}], {{{rows}}}) in Source");
            s.execute("table.import", &json!({"name": name, "m": m})).unwrap();
        }
        for (from, to) in [
            ("Sales[Product]", "Product[Id]"),
            ("Product[Family]", "Family[Id]"),
        ] {
            s.execute(
                "relationship.add",
                &json!({"from": from, "to": to, "cross_filter": "both"}),
            )
            .unwrap();
        }
        let q =
            format!("EVALUATE CALCULATETABLE(VALUES(Family[Name]), ISBLANK({column})) ORDER BY Family[Name]");
        for got in [by_blocks(&mut s, &q).0, evaluate(&mut s, &q, true)] {
            let got = got.unwrap()["results"][0]["rows"].clone();
            let names: Vec<&str> = (got.as_array().unwrap().iter())
                .map(|r| r["Family[Name]"].as_str().unwrap_or(""))
                .collect();
            assert_eq!(names, want, "{q} {products}{sales}");
        }
    }
}

/// Families, products and their sales; `cross` and `security`: how the sales filter the products.
fn families(cross: &str, security: &str, roles: &[(&str, &str, &str)]) -> Session {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "held"})).unwrap();
    for (name, columns, rows) in [
        (
            "Family",
            "Id = Int64.Type, Name = text",
            "{1, \"Bikes\"}, {2, \"Parts\"}",
        ),
        (
            "Product",
            "Id = Int64.Type, Family = Int64.Type, Color = text",
            "{1, 1, \"red\"}, {2, 2, \"red\"}, {3, 9, \"red\"}",
        ),
        (
            "Sales",
            "Product = Int64.Type, Note = text",
            "{1, \"a\"}, {2, \"a\"}, {2, null}, {9, \"b\"}, {3, \"c\"}",
        ),
    ] {
        let m = format!("let Source = #table(type table [{columns}], {{{rows}}}) in Source");
        s.execute("table.import", &json!({"name": name, "m": m})).unwrap();
    }
    for (from, to, cross, security) in [
        ("Sales[Product]", "Product[Id]", cross, security),
        ("Product[Family]", "Family[Id]", "both", "single"),
    ] {
        let p = json!({"from": from, "to": to, "cross_filter": cross, "security_filtering": security});
        s.execute("relationship.add", &p).unwrap();
    }
    for (role, table, filter) in roles {
        s.execute("role.add", &json!({"name": role})).unwrap();
        let p = json!({"role": role, "table": table, "filter_expression": filter});
        s.execute("role.set_filter", &p).unwrap();
    }
    s
}

/// Under roles the blank member of a table between two others is shown, hidden or taken away, and that is the roles' alone
/// (`crates/engine/tests/dax_rls`): one taken away leads to nothing, one that several roles hide leads the facts it takes on to the
/// next table; and a reader has the same answers whatever was asked before, by them or by another reader.
#[test]
fn a_blank_member_under_a_role_is_what_the_role_leaves_whoever_asked_before() {
    let colorless = "EVALUATE SELECTCOLUMNS(CALCULATETABLE(VALUES(Family[Name]), ISBLANK(Product[Color])), \"v\", Family[Name])";
    let sold = "EVALUATE FILTER(SELECTCOLUMNS(SUMMARIZE(Sales, Family[Name], \"n\", CALCULATE(COUNTROWS(Sales), REMOVEFILTERS(Sales[Note]))), \
                \"f\", Family[Name], \"v\", [n]), ISBLANK([f]))";
    let by_sales = [
        ("A", "Sales", "Sales[Note] = \"a\""),
        ("B", "Sales", "Sales[Note] = \"b\""),
    ];
    type Case<'a> = (&'a [&'a str], &'a str, Vec<Value>);
    let cases: [(Session, Vec<Case<'_>>); 2] = [
        // the sale without a product is seen by B, alone or with A, whom the blank product is hidden from
        (
            families("both", "both", &by_sales),
            vec![
                (&["A"], colorless, vec![]),
                (&["B"], colorless, vec![json!(null)]),
                (&["A", "B"], colorless, vec![json!(null)]),
                (&["A"], sold, vec![]),
                (&["B"], sold, vec![json!(1)]),
                (&["A", "B"], sold, vec![json!(1)]),
            ],
        ),
        // the role takes the blank product away: no product that it leaves is without a color
        (
            families(
                "single",
                "single",
                &[("Red", "Product", "Product[Color] = \"red\"")],
            ),
            vec![(&[], colorless, vec![json!(null)]), (&["Red"], colorless, vec![])],
        ),
    ];
    for (mut s, asked) in cases {
        for (roles, q, want) in asked.iter().chain(asked.iter().rev()) {
            s.execute("view.interact", &json!({"action": "view_as", "roles": roles}))
                .unwrap();
            for got in [
                by_blocks(&mut s, q).0,
                evaluate(&mut s, q, true),
                reference(&mut s, q),
            ] {
                let got = got.unwrap()["results"][0]["rows"].clone();
                let got: Vec<Value> = (got.as_array().unwrap().iter())
                    .map(|r| r["[v]"].clone())
                    .collect();
                assert_eq!(&got, want, "{roles:?} {q}");
            }
        }
    }
}

/// A role on the far table of a snowflake keeps what a filter there keeps: a sale without a product is without a family too, and
/// is not of the family the role keeps. It is seen where the role keeps the blank family.
#[test]
fn a_role_two_tables_away_keeps_no_row_without_a_match() {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "far"})).unwrap();
    for (name, columns, rows) in [
        (
            "Family",
            "Id = Int64.Type, Name = text",
            "{1, \"Bikes\"}, {2, \"Parts\"}",
        ),
        (
            "Product",
            "Id = Int64.Type, Family = Int64.Type",
            "{1, 1}, {2, 2}",
        ),
        (
            "Sales",
            "Product = Int64.Type, Qty = Int64.Type",
            "{1, 1}, {2, 10}, {9, 100}, {null, 1000}",
        ),
    ] {
        let m = format!("let Source = #table(type table [{columns}], {{{rows}}}) in Source");
        s.execute("table.import", &json!({"name": name, "m": m})).unwrap();
    }
    for (from, to) in [
        ("Sales[Product]", "Product[Id]"),
        ("Product[Family]", "Family[Id]"),
    ] {
        s.execute("relationship.add", &json!({"from": from, "to": to}))
            .unwrap();
    }
    for (role, filter) in [
        ("Bikes", "Family[Name] = \"Bikes\""),
        ("Not bikes", "Family[Name] <> \"Bikes\""),
    ] {
        s.execute("role.add", &json!({"name": role})).unwrap();
        let p = json!({"role": role, "table": "Family", "filter_expression": filter});
        s.execute("role.set_filter", &p).unwrap();
    }
    let q = "EVALUATE ROW(\"all\", SUM(Sales[Qty]), \"products\", COUNTROWS(VALUES(Product[Id])))";
    for (roles, qty, products) in [
        (&["Bikes"] as &[&str], 1, 1),
        (&["Not bikes"], 1110, 2),
        (&["Bikes", "Not bikes"], 1111, 3),
    ] {
        s.execute("view.interact", &json!({"action": "view_as", "roles": roles}))
            .unwrap();
        for got in [
            by_blocks(&mut s, q).0,
            evaluate(&mut s, q, true),
            reference(&mut s, q),
        ] {
            let row = got.unwrap()["results"][0]["rows"][0].clone();
            assert_eq!(row, json!({"[all]": qty, "[products]": products}), "{roles:?}");
        }
    }
}

/// Over a relationship of many to many there is no blank member
/// (<https://learn.microsoft.com/power-bi/transform-model/desktop-relationships-understand>, "Limited relationships"): a role on the
/// owners shows no sale that nobody owns, even where its condition keeps a blank, as the same condition in a filter.
#[test]
fn a_role_over_many_to_many_keeps_no_row_without_a_match() {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "owners"})).unwrap();
    for (name, columns, rows) in [
        (
            "Owner",
            "Status = text, Level = Int64.Type",
            "{\"Open\", 0}, {\"Open\", 2}, {\"Late\", 3}",
        ),
        (
            "Sales",
            "Status = text, Qty = Int64.Type",
            "{\"Open\", 1}, {\"Late\", 10}, {\"Lost\", 100}, {null, 1000}",
        ),
    ] {
        let m = format!("let Source = #table(type table [{columns}], {{{rows}}}) in Source");
        s.execute("table.import", &json!({"name": name, "m": m})).unwrap();
    }
    let p = json!({"from": "Sales[Status]", "to": "Owner[Status]", "from_cardinality": "many", "to_cardinality": "many", "cross_filter": "single"});
    s.execute("relationship.add", &p).unwrap();
    s.execute("role.add", &json!({"name": "Low"})).unwrap();
    let p = json!({"role": "Low", "table": "Owner", "filter_expression": "Owner[Level] <= 1"});
    s.execute("role.set_filter", &p).unwrap();
    let filtered = "EVALUATE ROW(\"v\", CALCULATE(SUM(Sales[Qty]), Owner[Level] <= 1))";
    for (roles, q) in [
        (&[] as &[&str], filtered),
        (&["Low"], "EVALUATE ROW(\"v\", SUM(Sales[Qty]))"),
    ] {
        s.execute("view.interact", &json!({"action": "view_as", "roles": roles}))
            .unwrap();
        for got in [
            by_blocks(&mut s, q).0,
            evaluate(&mut s, q, true),
            reference(&mut s, q),
        ] {
            assert_eq!(
                got.unwrap()["results"][0]["rows"][0],
                json!({"[v]": 1}),
                "{roles:?}"
            );
        }
    }
}

/// `ALLSELECTED` in the rows of an iterator goes back to those rows (`tests/dax_queries`, `allselected-calculatetable`), those of the
/// iterator it is in and not of one further out, also where they differ from one cell to the next.
#[test]
fn allselected_goes_back_to_the_iterator_it_is_in() {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "back"})).unwrap();
    for (name, columns, rows) in [
        (
            "P",
            "Id = Int64.Type, Name = text",
            "{1, \"a\"}, {2, \"b\"}, {3, \"c\"}",
        ),
        (
            "S",
            "P = Int64.Type, F = text, Q = Int64.Type",
            "{1, \"x\", 1}, {1, \"y\", 2}, {2, \"x\", 4}, {2, \"x\", 8}, {1, \"z\", 16}",
        ),
    ] {
        let m = format!("let Source = #table(type table [{columns}], {{{rows}}}) in Source");
        s.execute("table.import", &json!({"name": name, "m": m})).unwrap();
    }
    s.execute("relationship.add", &json!({"from": "S[P]", "to": "P[Id]"}))
        .unwrap();
    // (of x, only b has more than 5: two sales, not the three of x)
    for (kept, want) in [
        ("SUM(S[Q]) > 5", [json!(2), json!(null), json!(1)]),
        ("ISBLANK(SUM(S[Q]))", [json!(null), json!(null), json!(null)]),
    ] {
        let q = format!(
            "EVALUATE ADDCOLUMNS(VALUES(S[F]), \"v\", CALCULATE(SUMX(FILTER(VALUES(P[Name]), CALCULATE({kept})), \
             CALCULATE(COUNTROWS(S), ALLSELECTED(P[Name]))))) ORDER BY S[F]"
        );
        for got in [
            by_blocks(&mut s, &q).0,
            evaluate(&mut s, &q, true),
            reference(&mut s, &q),
        ] {
            let got = got.unwrap()["results"][0]["rows"].clone();
            let got: Vec<Value> = (got.as_array().unwrap().iter())
                .map(|r| r["[v]"].clone())
                .collect();
            assert_eq!(got, want, "{q}");
        }
    }
}
