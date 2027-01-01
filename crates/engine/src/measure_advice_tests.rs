//! What to write instead of a slow form gives the same figures, and a form that has no such text is
//! left alone.

use serde_json::{Value, json};

use crate::Session;

/// Two products, customers with a key, and sales with repeated and blank values, one of a customer not there.
fn shop() -> Session {
    let mut s = Session::new();
    let sales = r#"#table({"Product", "Customer", "Amount", "Quantity"}, {{"Bike", 1, 100, 2}, {"Bike", 1, 100, 2}, {"Car", 2, 1000, 1}, {"Car", 3, null, 7}, {"Ball", 2, 5, 9}, {null, 1, 8, 4}, {"Car", 9, 70, 3}})"#;
    let customers = r#"#table({"Key", "Town"}, {{1, "Lyon"}, {2, "Oslo"}, {3, "Lyon"}})"#;
    let column = |t: &str, c: &str, ty: &str| ("column.add", json!({"table": t, "name": c, "data_type": ty}));
    let steps = [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        (
            "table.add",
            json!({"name": "Our Customers", "partition": {"source_type": "m", "expression": customers}}),
        ),
        column("Sales", "Product", "string"),
        column("Sales", "Customer", "int64"),
        column("Sales", "Amount", "double"),
        column("Sales", "Quantity", "int64"),
        column("Our Customers", "Key", "int64"),
        column("Our Customers", "Town", "string"),
        (
            "relationship.add",
            json!({"from": "Sales[Customer]", "to": "Our Customers[Key]"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
    ];
    for (id, p) in steps {
        run(&mut s, id, p);
    }
    s
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn define(s: &mut Session, dax: &str) {
    let (id, p) = match s.model.as_ref().unwrap().measure("M") {
        None => (
            "measure.add",
            json!({"table": "Sales", "name": "M", "expression": dax}),
        ),
        Some(_) => (
            "measure.set",
            json!({"table": "Sales", "name": "M", "expression": dax}),
        ),
    };
    run(s, id, p);
}

fn advice(s: &mut Session, dax: &str) -> Vec<super::Advice> {
    define(s, dax);
    super::of(s.model.as_ref().unwrap(), "M")
}

/// `dax` in several filter contexts: in all, by product, by town, and under filters that meet its own.
fn figures(s: &mut Session, dax: &str) -> Vec<Value> {
    define(s, dax);
    [
        "EVALUATE ROW(\"v\", [M])",
        "EVALUATE ADDCOLUMNS(ALL(Sales[Product]), \"v\", [M]) ORDER BY Sales[Product]",
        "EVALUATE ADDCOLUMNS(ALL('Our Customers'[Town]), \"v\", [M]) ORDER BY 'Our Customers'[Town]",
        "EVALUATE ROW(\"v\", CALCULATE([M], Sales[Quantity] > 3))",
        "EVALUATE ROW(\"v\", CALCULATE([M], Sales[Product] = \"Car\", 'Our Customers'[Town] = \"Lyon\"))",
    ]
    .map(|q| {
        let r = run(s, "dax.evaluate", json!({"query": q}));
        r.pointer("/results/0/rows")
            .or_else(|| r.get("rows"))
            .cloned()
            .unwrap_or(r)
    })
    .to_vec()
}

#[test]
fn what_to_write_instead_gives_the_same_figures() {
    let mut s = shop();
    for (kind, dax, instead) in [
        (
            "table_filtered",
            "CALCULATE([Total], FILTER(Sales, Sales[Quantity] > 1))",
            "KEEPFILTERS(Sales[Quantity] > 1)",
        ),
        (
            "table_filtered",
            "CALCULATE([Total], FILTER(Sales, Sales[Product] = \"Car\" || Sales[Quantity] = 2), KEEPFILTERS(Sales[Amount] > 50))",
            "KEEPFILTERS(Sales[Product] = \"Car\" || Sales[Quantity] = 2)",
        ),
        (
            "table_filtered",
            "CALCULATE([Total], FILTER('Our Customers', 'Our Customers'[Town] = \"Lyon\"))",
            "KEEPFILTERS('Our Customers'[Town] = \"Lyon\")",
        ),
        (
            "rows_filtered",
            "SUMX(FILTER(Sales, Sales[Quantity] < 8), Sales[Amount])",
            "CALCULATE(SUM(Sales[Amount]), KEEPFILTERS(Sales[Quantity] < 8))",
        ),
        (
            "rows_filtered",
            "1 + AVERAGEX(FILTER(Sales, NOT ISBLANK(Sales[Amount])), Sales[Amount] * Sales[Quantity])",
            "CALCULATE(AVERAGEX(Sales, Sales[Amount] * Sales[Quantity]), KEEPFILTERS(NOT ISBLANK(Sales[Amount])))",
        ),
        (
            "rows_filtered",
            "COUNTROWS(FILTER(Sales, Sales[Quantity] IN {2, 9}))",
            "CALCULATE(COUNTROWS(Sales), KEEPFILTERS(Sales[Quantity] IN {2, 9}))",
        ),
        (
            "column_iterated",
            "SUMX(Sales, Sales[Amount])",
            "SUM(Sales[Amount])",
        ),
        (
            "column_iterated",
            "AVERAGEX(Sales, Sales[Amount])",
            "AVERAGE(Sales[Amount])",
        ),
        (
            "column_iterated",
            "MINX(Sales, Sales[Amount])",
            "MIN(Sales[Amount])",
        ),
        (
            "column_iterated",
            "MAXX(Sales, Sales[Product])",
            "MAX(Sales[Product])",
        ),
    ] {
        let found = advice(&mut s, dax);
        let [a] = found.as_slice() else {
            panic!("{dax}: {found:?}")
        };
        assert_eq!((a.kind, a.instead.as_deref()), (kind, Some(instead)), "{dax}");
        let before = figures(&mut s, dax);
        let after = figures(&mut s, &dax.replace(&a.found, instead));
        assert_eq!(before, after, "{dax}");
    }
}

/// Where the rows of a table also hold what other filters replace or lift, the advice gives no text to copy: the
/// two figures differ.
#[test]
fn a_filter_whose_figure_would_change_is_only_explained() {
    let mut s = shop();
    for dax in [
        "CALCULATE([Total], FILTER(Sales, Sales[Quantity] > 1), ALL('Our Customers'))",
        "CALCULATE([Total], FILTER(Sales, Sales[Quantity] > 1), 'Our Customers'[Town] = \"Oslo\")",
        "CALCULATE(COUNTROWS('Our Customers'), FILTER(Sales, Sales[Quantity] > 3))",
    ] {
        let found = advice(&mut s, dax);
        let [a] = found.as_slice() else {
            panic!("{dax}: {found:?}")
        };
        assert_eq!((a.kind, &a.instead), ("table_filtered", &None), "{dax}");
        assert!(a.message.contains("the figure can change"), "{}", a.message);
        let other = dax.replace(&a.found, &a.found.replace("FILTER(Sales, ", "KEEPFILTERS("));
        assert_ne!(figures(&mut s, dax), figures(&mut s, &other), "{dax}");
    }
}

#[test]
fn a_measure_asked_for_each_sale_is_said_also_through_the_measures_it_uses() {
    let mut s = shop();
    for dax in [
        "SUMX(Sales, [Total])",
        "MAXX(FILTER(Sales, Sales[Quantity] > 1), CALCULATE(SUM(Sales[Amount])))",
        "CALCULATE([Total], FILTER(Sales, [Total] > 10))",
        "COUNTROWS(TOPN(2, Sales, [Total]))",
    ] {
        let found = advice(&mut s, dax);
        assert_eq!(found.len(), 1, "{dax}: {found:?}");
        assert_eq!(
            (found[0].kind, &found[0].instead),
            ("measure_by_row", &None),
            "{dax}"
        );
    }
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Share", "expression": "DIVIDE([M], [M] + 1)"}),
    );
    let found = super::of(s.model.as_ref().unwrap(), "Share");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].measure, "M");
}

#[test]
fn a_form_whose_other_writing_could_change_a_figure_is_left_alone() {
    let mut s = shop();
    for dax in [
        // one value a row of a table of one row a key
        "SUMX('Our Customers', [Total])",
        "SUMX(VALUES(Sales[Customer]), [Total])",
        // the condition depends on the filters, on a variable, on another table or on the outer row
        "CALCULATE([Total], FILTER(Sales, Sales[Quantity] = MAX(Sales[Quantity])))",
        "VAR q = MAX(Sales[Quantity]) RETURN CALCULATE([Total], FILTER(Sales, Sales[Quantity] = q))",
        "CALCULATE([Total], FILTER(Sales, RELATED('Our Customers'[Town]) = \"Lyon\"))",
        "CALCULATE([Total], FILTER(ALL(Sales), Sales[Quantity] > 1))",
        // the sale of a customer not there is under the blank town, which FILTER does not go through
        "CALCULATE([Total], FILTER('Our Customers', 'Our Customers'[Town] <> \"Lyon\"))",
        "CALCULATE([Total], FILTER('Our Customers', ISBLANK('Our Customers'[Town])))",
        // inside an iteration, CALCULATE would turn the row into a filter
        "SUMX('Our Customers', COUNTROWS(FILTER(Sales, Sales[Quantity] > 1)))",
        // a variable of the name of a table
        "VAR Sales = FILTER('Our Customers', 'Our Customers'[Key] > 1) RETURN COUNTROWS(Sales)",
        "SUMX(Sales, Sales[Amount] * Sales[Quantity])",
        "SUMX(",
    ] {
        // (a formula that cannot be read is refused by the command: read as a file may hold it)
        let m = s.model.as_mut().unwrap();
        match m.tables[0].measure_mut("M") {
            Some(x) => x.expression = dax.into(),
            None => {
                let mut x = m.tables[0].measures[0].clone();
                x.name = "M".into();
                x.expression = dax.into();
                m.tables[0].measures.push(x);
            }
        }
        let found = super::of(m, "M");
        assert!(found.is_empty(), "{dax}: {found:?}");
    }
}
