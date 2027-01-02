//! What some sixty visuals as reports hold them ask of a DirectQuery source (G10): the statements sent, the rows that
//! came back and the time of each, over a fact of ten million rows, printed as a table; and their values, those of the
//! tables read as rows.
//!
//! `BICRAFT_DQ_VISUALS_WRITE=DIR` writes `DIR/postgres.sql` and `DIR/mysql.sql`, which create and fill the schema
//! `BICRAFT_DQ_VISUALS_SCHEMA` (`shop`) with `BICRAFT_DQ_VISUALS_ROWS` sales (10,000,000). With that variable and the ones of
//! `direct_query_live_tests.rs` set, [`visuals_ask_for_their_groups`] prints the table; `BICRAFT_DQ_TEST_ONLY` keeps the visuals
//! whose name holds it, `BICRAFT_DQ_VISUALS_MAX_ROWS` is the most rows a statement may bring back (20,000,000), and
//! `BICRAFT_DQ_VISUALS_ROLE` asks them as a reader of one of [`SHOP_ROLES`], and `BICRAFT_DQ_VISUALS_OVER_ROWS=1` as they were
//! under roles before (over the rows the roles keep);
//! `BICRAFT_DQ_VISUALS_CHECK=1` compares each with the same visual over the rows (on a small schema).

use super::*;

const SHOP: &[(&str, &str, Cols)] = &[
    (
        "Sales",
        "sales",
        &[
            ("Id", "int64", "id"),
            ("DateKey", "int64", "datekey"),
            ("ShipKey", "int64", "shipkey"),
            ("ProductId", "int64", "product_id"),
            ("CustomerId", "int64", "customer_id"),
            ("StoreId", "int64", "store_id"),
            ("Channel", "string", "channel"),
            ("Qty", "int64", "qty"),
            ("Price", "double", "price"),
            ("Amount", "decimal", "amount"),
        ],
    ),
    (
        "Returns",
        "returns",
        &[
            ("Id", "int64", "id"),
            ("DateKey", "int64", "datekey"),
            ("ProductId", "int64", "product_id"),
            ("Reason", "string", "reason"),
            ("Qty", "int64", "qty"),
            ("Cost", "decimal", "cost"),
        ],
    ),
    (
        "Product",
        "product",
        &[
            ("Id", "int64", "id"),
            ("Name", "string", "name"),
            ("Category", "string", "category"),
            ("Brand", "string", "brand"),
            ("Rate", "double", "rate"),
        ],
    ),
    (
        "Customer",
        "customer",
        &[
            ("Id", "int64", "id"),
            ("Name", "string", "name"),
            ("Country", "string", "country"),
            ("Segment", "string", "segment"),
        ],
    ),
    (
        "Store",
        "store",
        &[
            ("Id", "int64", "id"),
            ("City", "string", "city"),
            ("Zone", "string", "zone"),
        ],
    ),
    (
        "Calendar",
        "caldate",
        &[
            ("DateKey", "int64", "datekey"),
            ("Day", "dateTime", "day"),
            ("Year", "int64", "year"),
            ("Month", "int64", "month"),
            ("MonthName", "string", "monthname"),
        ],
    ),
    // related to nothing: its measures name what they filter by
    (
        "Budget",
        "budget",
        &[
            ("Year", "int64", "year"),
            ("Month", "int64", "month"),
            ("Category", "string", "category"),
            ("Target", "decimal", "target"),
        ],
    ),
    // the same by category, which is no key of the products: many to many
    (
        "Objective",
        "budget",
        &[
            ("Year", "int64", "year"),
            ("Category", "string", "category"),
            ("Target", "decimal", "target"),
        ],
    ),
    (
        "Visits",
        "visits",
        &[
            ("Id", "int64", "id"),
            ("StoreId", "int64", "store_id"),
            ("Visitors", "int64", "visitors"),
        ],
    ),
];

const LINKS: &[(&str, &str, bool, &str)] = &[
    ("Sales[DateKey]", "Calendar[DateKey]", true, "single"),
    ("Sales[ShipKey]", "Calendar[DateKey]", false, "single"),
    ("Sales[ProductId]", "Product[Id]", true, "single"),
    ("Sales[CustomerId]", "Customer[Id]", true, "single"),
    // (as many models have it, for a slicer that shows the stores with sales)
    ("Sales[StoreId]", "Store[Id]", true, "both"),
    ("Returns[ProductId]", "Product[Id]", true, "single"),
    ("Returns[DateKey]", "Calendar[DateKey]", true, "single"),
    // (what enters the stores is filtered by their sales)
    ("Visits[StoreId]", "Store[Id]", true, "single"),
];

const SHOP_MEASURES: &[(&str, &str)] = &[
    ("Turnover", "SUM(Sales[Amount])"),
    ("Units", "SUM(Sales[Qty])"),
    ("Orders", "COUNTROWS(Sales)"),
    ("Clients", "DISTINCTCOUNT(Sales[CustomerId])"),
    ("Items", "DISTINCTCOUNT(Sales[ProductId])"),
    ("Unit Price", "DIVIDE([Turnover], [Units])"),
    ("Per Client", "DIVIDE([Turnover], [Clients])"),
    ("Listed", "SUMX(Sales, Sales[Qty] * Sales[Price])"),
    ("Median Qty", "MEDIAN(Sales[Qty])"),
    ("Median Order", "MEDIAN(Sales[Amount])"),
    ("P90 Order", "PERCENTILE.INC(Sales[Amount], 0.9)"),
    ("Spread", "STDEV.P(Sales[Qty])"),
    ("Median Line", "MEDIANX(Sales, Sales[Qty] * 2)"),
    (
        "Last Year",
        "CALCULATE([Turnover], SAMEPERIODLASTYEAR(Calendar[Day]))",
    ),
    ("Growth", "DIVIDE([Turnover] - [Last Year], [Last Year])"),
    ("To Date", "TOTALYTD([Turnover], Calendar[Day])"),
    (
        "Clients Last Year",
        "CALCULATE([Clients], SAMEPERIODLASTYEAR(Calendar[Day]))",
    ),
    (
        "Rolling",
        "CALCULATE([Turnover], DATESINPERIOD(Calendar[Day], MAX(Calendar[Day]), -3, MONTH))",
    ),
    ("Share", "DIVIDE([Turnover], CALCULATE([Turnover], ALL(Product)))"),
    ("Place", "RANKX(ALL(Product[Category]), [Turnover])"),
    (
        "Shipped",
        "CALCULATE(SUM(Sales[Qty]), USERELATIONSHIP(Sales[ShipKey], Calendar[DateKey]))",
    ),
    (
        "Shipped Clients",
        "CALCULATE(DISTINCTCOUNT(Sales[CustomerId]), USERELATIONSHIP(Sales[ShipKey], Calendar[DateKey]))",
    ),
    (
        "Goal",
        "CALCULATE(SUM(Budget[Target]), TREATAS(VALUES(Product[Category]), Budget[Category]), TREATAS(VALUES(Calendar[Year]), Budget[Year]))",
    ),
    ("Reached", "DIVIDE([Turnover], [Goal])"),
    (
        "Planned",
        "CALCULATE([Turnover], TREATAS(VALUES(Budget[Category]), Product[Category]))",
    ),
    (
        "Mean Client",
        "AVERAGEX(SUMMARIZE(Sales, Sales[CustomerId]), [Turnover])",
    ),
    ("Mean Buyer", "AVERAGEX(VALUES(Customer[Id]), [Turnover])"),
    (
        "Best Cell",
        "MAXX(SUMMARIZE(Sales, Product[Category], Calendar[Year]), [Turnover])",
    ),
    ("Best Month", "MAXX(VALUES(Calendar[Month]), [Turnover])"),
    (
        "Pairs",
        "COUNTROWS(SUMMARIZE(Sales, Sales[StoreId], Sales[ProductId]))",
    ),
    // (about as many as the sales)
    (
        "Client Days",
        "COUNTROWS(SUMMARIZE(Sales, Sales[CustomerId], Sales[DateKey]))",
    ),
    (
        "Day Basket",
        "AVERAGEX(SUMMARIZE(Sales, Customer[Id], Calendar[Day]), [Turnover])",
    ),
    // (composite: a condition on the total of each client)
    (
        "Bonus",
        "SUMX(VALUES(Customer[Id]), IF([Turnover] > 500, [Turnover] * 0.1))",
    ),
    ("Large", "COUNTROWS(FILTER(Sales, Sales[Qty] > 15))"),
    ("Web", "CALCULATE([Turnover], Sales[Channel] = \"Web\")"),
    ("Sent Back", "SUM(Returns[Qty])"),
    ("Aim", "SUM(Objective[Target])"),
    ("Visitors", "SUM(Visits[Visitors])"),
    ("Return Rate", "DIVIDE([Sent Back], [Units])"),
    (
        "Top Ten",
        "CALCULATE([Turnover], TOPN(10, ALL(Product[Name]), [Turnover]))",
    ),
    (
        "Running",
        "CALCULATE([Turnover], FILTER(ALL(Calendar[Day]), Calendar[Day] <= MAX(Calendar[Day])))",
    ),
];

/// A visual: its name, its type, its fields by role and its filters.
type Shown = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
    Value,
);

fn visuals() -> Vec<Shown> {
    const V: &str = "Values";
    const R: &str = "Rows";
    const C: &str = "Columns";
    let none = || Value::Null;
    let year = || json!([{"field": "Calendar[Year]", "op": "=", "value": 2024}]);
    let zone = || json!([{"field": "Store[Zone]", "op": "=", "value": "Zone 2"}]);
    vec![
        ("card, turnover", "card", &[(V, "[Turnover]")], none()),
        ("card, turnover of a year", "card", &[(V, "[Turnover]")], year()),
        ("card, turnover of a zone", "card", &[(V, "[Turnover]")], zone()),
        ("card, orders", "card", &[(V, "[Orders]")], none()),
        ("card, clients", "card", &[(V, "[Clients]")], none()),
        ("card, unit price", "card", &[(V, "[Unit Price]")], none()),
        (
            "card, turnover per client",
            "card",
            &[(V, "[Per Client]")],
            year(),
        ),
        ("card, median quantity", "card", &[(V, "[Median Qty]")], none()),
        ("card, median order", "card", &[(V, "[Median Order]")], none()),
        (
            "card, median order of a year",
            "card",
            &[(V, "[Median Order]")],
            year(),
        ),
        ("card, last year", "card", &[(V, "[Last Year]")], year()),
        ("card, mean client", "card", &[(V, "[Mean Client]")], none()),
        ("card, return rate", "card", &[(V, "[Return Rate]")], none()),
        (
            "card, turnover and goal",
            "multiRowCard",
            &[(V, "[Turnover]"), (V, "[Goal]"), (V, "[Reached]")],
            none(),
        ),
        ("slicer, years", "slicer", &[(V, "Calendar[Year]")], none()),
        (
            "slicer, categories",
            "slicer",
            &[(V, "Product[Category]")],
            none(),
        ),
        ("slicer, channels", "slicer", &[(V, "Sales[Channel]")], none()),
        (
            "slicer, zones with sales",
            "slicer",
            &[(V, "Store[Zone]")],
            none(),
        ),
        (
            "table, turnover by category",
            "tableEx",
            &[(V, "Product[Category]"), (V, "[Turnover]")],
            none(),
        ),
        (
            "table, five measures by category",
            "tableEx",
            &[
                (V, "Product[Category]"),
                (V, "[Turnover]"),
                (V, "[Units]"),
                (V, "[Orders]"),
                (V, "[Unit Price]"),
                (V, "[Share]"),
            ],
            none(),
        ),
        (
            "table, by category and brand",
            "tableEx",
            &[(V, "Product[Category]"), (V, "Product[Brand]"), (V, "[Turnover]")],
            none(),
        ),
        (
            "table, by client",
            "tableEx",
            &[(V, "Customer[Name]"), (V, "[Turnover]")],
            none(),
        ),
        (
            "table, clients by category",
            "tableEx",
            &[(V, "Product[Category]"), (V, "[Clients]")],
            none(),
        ),
        (
            "table, clients beside totals",
            "tableEx",
            &[
                (V, "Product[Category]"),
                (V, "[Turnover]"),
                (V, "[Clients]"),
                (V, "[Items]"),
            ],
            none(),
        ),
        (
            "table, per client by country",
            "tableEx",
            &[(V, "Customer[Country]"), (V, "[Per Client]")],
            none(),
        ),
        (
            "table, median quantity by category",
            "tableEx",
            &[(V, "Product[Category]"), (V, "[Median Qty]")],
            none(),
        ),
        (
            "table, median order by category",
            "tableEx",
            &[(V, "Product[Category]"), (V, "[Median Order]")],
            none(),
        ),
        (
            "table, median order by year",
            "tableEx",
            &[(V, "Calendar[Year]"), (V, "[Median Order]"), (V, "[Turnover]")],
            none(),
        ),
        (
            "table, 90th percentile by zone",
            "tableEx",
            &[(V, "Store[Zone]"), (V, "[P90 Order]")],
            none(),
        ),
        (
            "table, deviation by category",
            "tableEx",
            &[(V, "Product[Category]"), (V, "[Spread]")],
            none(),
        ),
        (
            "table, median of an expression",
            "tableEx",
            &[(V, "Product[Category]"), (V, "[Median Line]")],
            none(),
        ),
        (
            "table, mean client by category",
            "tableEx",
            &[(V, "Product[Category]"), (V, "[Mean Client]")],
            none(),
        ),
        (
            "table, mean buyer by country",
            "tableEx",
            &[(V, "Customer[Country]"), (V, "[Mean Buyer]")],
            none(),
        ),
        (
            "table, best cell by zone",
            "tableEx",
            &[(V, "Store[Zone]"), (V, "[Best Cell]")],
            none(),
        ),
        (
            "table, best month by category",
            "tableEx",
            &[(V, "Product[Category]"), (V, "[Best Month]")],
            none(),
        ),
        (
            "table, pairs by year",
            "tableEx",
            &[(V, "Calendar[Year]"), (V, "[Pairs]")],
            none(),
        ),
        ("card, client days", "card", &[(V, "[Client Days]")], none()),
        (
            "table, client days by category",
            "tableEx",
            &[(V, "Product[Category]"), (V, "[Client Days]")],
            none(),
        ),
        (
            "table, client days by year",
            "tableEx",
            &[(V, "Calendar[Year]"), (V, "[Client Days]")],
            none(),
        ),
        ("card, day basket", "card", &[(V, "[Day Basket]")], none()),
        (
            "table, day basket by year",
            "tableEx",
            &[(V, "Calendar[Year]"), (V, "[Day Basket]")],
            none(),
        ),
        ("card, bonus", "card", &[(V, "[Bonus]")], none()),
        (
            "table, bonus by category",
            "tableEx",
            &[(V, "Product[Category]"), (V, "[Bonus]")],
            none(),
        ),
        (
            "table, bonus by year",
            "tableEx",
            &[(V, "Calendar[Year]"), (V, "[Bonus]")],
            none(),
        ),
        (
            "table, growth by client",
            "tableEx",
            &[(V, "Customer[Name]"), (V, "[Growth]")],
            none(),
        ),
        (
            "table, unit price by client and category",
            "tableEx",
            &[
                (V, "Customer[Name]"),
                (V, "Product[Category]"),
                (V, "[Unit Price]"),
            ],
            none(),
        ),
        (
            "table, large orders by category",
            "tableEx",
            &[(V, "Product[Category]"), (V, "[Large]")],
            none(),
        ),
        (
            "table, web by category",
            "tableEx",
            &[(V, "Product[Category]"), (V, "[Web]")],
            none(),
        ),
        (
            "table, ten products",
            "tableEx",
            &[(V, "Product[Name]"), (V, "[Turnover]")],
            json!([{"field": "Product[Name]", "top": 10, "by": "[Turnover]"}]),
        ),
        (
            "table, ten clients",
            "tableEx",
            &[(V, "Customer[Name]"), (V, "[Turnover]")],
            json!([{"field": "Customer[Name]", "top": 10, "by": "[Turnover]"}]),
        ),
        (
            "table, years of the ten best clients",
            "tableEx",
            &[(V, "Calendar[Year]"), (V, "[Turnover]")],
            json!([{"field": "Customer[Name]", "top": 10, "by": "[Turnover]"}]),
        ),
        (
            "table, ten best products as a measure",
            "tableEx",
            &[(V, "Calendar[Year]"), (V, "[Top Ten]")],
            none(),
        ),
        (
            "table, clients above an amount",
            "tableEx",
            &[(V, "Customer[Name]"), (V, "[Turnover]")],
            json!([{"field": "[Turnover]", "op": ">", "value": 60000}]),
        ),
        (
            "table, rank of the categories",
            "tableEx",
            &[(V, "Product[Category]"), (V, "[Place]")],
            none(),
        ),
        (
            "table, listed price",
            "tableEx",
            &[(V, "Product[Category]"), (V, "[Listed]")],
            none(),
        ),
        (
            "table, returns by category",
            "tableEx",
            &[
                (V, "Product[Category]"),
                (V, "[Units]"),
                (V, "[Sent Back]"),
                (V, "[Return Rate]"),
            ],
            none(),
        ),
        (
            "table, visitors by zone",
            "tableEx",
            &[(V, "Store[Zone]"), (V, "[Units]"), (V, "[Visitors]")],
            none(),
        ),
        (
            "table, aims by category",
            "tableEx",
            &[(V, "Product[Category]"), (V, "[Turnover]"), (V, "[Aim]")],
            none(),
        ),
        (
            "table, returns by month",
            "tableEx",
            &[
                (V, "Calendar[Year]"),
                (V, "Calendar[Month]"),
                (V, "[Return Rate]"),
            ],
            none(),
        ),
        (
            "table, reasons",
            "tableEx",
            &[(V, "Returns[Reason]"), (V, "[Sent Back]")],
            none(),
        ),
        (
            "table, goals by category",
            "tableEx",
            &[
                (V, "Product[Category]"),
                (V, "[Turnover]"),
                (V, "[Goal]"),
                (V, "[Reached]"),
            ],
            year(),
        ),
        (
            "table, planned categories",
            "tableEx",
            &[(V, "Budget[Category]"), (V, "[Planned]")],
            none(),
        ),
        (
            "table, shipped by year",
            "tableEx",
            &[(V, "Calendar[Year]"), (V, "[Units]"), (V, "[Shipped]")],
            none(),
        ),
        (
            "table, shipped clients by year",
            "tableEx",
            &[(V, "Calendar[Year]"), (V, "[Clients]"), (V, "[Shipped Clients]")],
            none(),
        ),
        (
            "matrix, category by year",
            "pivotTable",
            &[(R, "Product[Category]"), (C, "Calendar[Year]"), (V, "[Turnover]")],
            none(),
        ),
        (
            "matrix, brands by year, two measures",
            "pivotTable",
            &[
                (R, "Product[Category]"),
                (R, "Product[Brand]"),
                (C, "Calendar[Year]"),
                (V, "[Turnover]"),
                (V, "[Unit Price]"),
            ],
            none(),
        ),
        (
            "matrix, clients by category and year",
            "pivotTable",
            &[(R, "Product[Category]"), (C, "Calendar[Year]"), (V, "[Clients]")],
            none(),
        ),
        (
            "matrix, median by category and year",
            "pivotTable",
            &[
                (R, "Product[Category]"),
                (C, "Calendar[Year]"),
                (V, "[Median Qty]"),
            ],
            none(),
        ),
        (
            "line, turnover by month",
            "lineChart",
            &[
                ("Category", "Calendar[Year]"),
                ("Category", "Calendar[Month]"),
                ("Y", "[Turnover]"),
            ],
            none(),
        ),
        (
            "line, turnover by day",
            "lineChart",
            &[("Category", "Calendar[Day]"), ("Y", "[Turnover]")],
            none(),
        ),
        (
            "line, last year by month",
            "lineChart",
            &[
                ("Category", "Calendar[Month]"),
                ("Y", "[Turnover]"),
                ("Y", "[Last Year]"),
            ],
            year(),
        ),
        (
            "table, growth by category",
            "tableEx",
            &[(V, "Product[Category]"), (V, "[Turnover]"), (V, "[Growth]")],
            year(),
        ),
        (
            "table, to date by month",
            "tableEx",
            &[(V, "Calendar[Year]"), (V, "Calendar[Month]"), (V, "[To Date]")],
            none(),
        ),
        (
            "table, last year by client",
            "tableEx",
            &[(V, "Customer[Name]"), (V, "[Last Year]")],
            none(),
        ),
        (
            "table, growth by client in a year",
            "tableEx",
            &[(V, "Customer[Name]"), (V, "[Turnover]"), (V, "[Growth]")],
            year(),
        ),
        (
            "table, clients last year",
            "tableEx",
            &[
                (V, "Calendar[Year]"),
                (V, "[Clients]"),
                (V, "[Clients Last Year]"),
            ],
            none(),
        ),
        (
            "table, rolling three months",
            "tableEx",
            &[(V, "Calendar[Year]"), (V, "Calendar[Month]"), (V, "[Rolling]")],
            none(),
        ),
        (
            "table, running total by year",
            "tableEx",
            &[(V, "Calendar[Year]"), (V, "[Running]")],
            none(),
        ),
        (
            "bars, zones of a year",
            "barChart",
            &[("Category", "Store[Zone]"), ("Y", "[Turnover]")],
            year(),
        ),
    ]
}

/// A session over the shop of `v`, every table in DirectQuery.
fn shop(v: &Server, schema: &str, dir: &TempDir, most: usize) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let star = std::env::var("BICRAFT_DQ_TEST_SCHEMA").unwrap_or_else(|_| "star".into());
    for (name, source, cols) in SHOP {
        // (the queries of `servers` name the star's schema)
        let query = v
            .query(source)
            .replace(&format!("\"{star}\""), &format!("\"{schema}\""));
        run(
            &mut s,
            "table.add",
            json!({"name": name, "partition": {"source_type": "m", "expression": query}}),
        );
        for (c, ty, src) in *cols {
            run(
                &mut s,
                "column.add",
                json!({"table": name, "name": c, "data_type": ty, "source_column": src}),
            );
        }
        let mode = json!({"table": name, "mode": "directQuery"});
        run(&mut s, "table.set_storage_mode", mode);
    }
    for (from, to, active, cross) in LINKS {
        run(
            &mut s,
            "relationship.add",
            json!({"from": from, "to": to, "active": active, "cross_filter": cross}),
        );
    }
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Objective[Category]", "to": "Product[Category]", "from_cardinality": "many",
               "to_cardinality": "many", "cross_filter": "single"}),
    );
    for (name, expr) in SHOP_MEASURES {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": expr}),
        );
    }
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Shop"}));
    run(
        &mut s,
        "view.set_direct_query",
        json!({"allow_connectors": [v.connector], "max_rows": most}),
    );
    s
}

/// Kinds of roles: the filters of each role held, and whether the sales filter the stores for the roles too.
type Kind = (
    &'static str,
    &'static [&'static [(&'static str, &'static str)]],
    bool,
);

const SHOP_ROLES: &[Kind] = &[
    (
        "category",
        &[&[("Product", "Product[Category] = \"Category 7\"")]],
        false,
    ),
    // (it keeps the products without a category, and the sales of no known product)
    (
        "but-one",
        &[&[("Product", "Product[Category] <> \"Category 7\"")]],
        false,
    ),
    (
        "country",
        &[&[("Customer", "Customer[Country] = \"Country 7\"")]],
        false,
    ),
    ("year", &[&[("Calendar", "Calendar[Year] = 2024")]], false),
    (
        "own-zone",
        &[&[("Store", "Store[Zone] = USERPRINCIPALNAME()")]],
        false,
    ),
    (
        "looked-up",
        &[&[(
            "Store",
            "Store[Id] = LOOKUPVALUE(Budget[Month], Budget[Year], 2022, Budget[Category], \"Category 3\", Budget[Month], 5)",
        )]],
        false,
    ),
    (
        "channel-both-ways",
        &[&[("Sales", "Sales[Channel] = \"Web\"")]],
        true,
    ),
    // (more keys than a statement names)
    (
        "many-customers",
        &[&[("Customer", "Customer[Segment] IN {\"S1\", \"S2\"}")]],
        false,
    ),
    (
        "function",
        &[&[("Sales", "LEFT(Sales[Channel], 1) = \"W\"")]],
        false,
    ),
    ("decimal", &[&[("Sales", "Sales[Price] > 19.5")]], false),
    ("lines-both-ways", &[&[("Sales", "Sales[StoreId] = 7")]], true),
    // (what a function makes of a measure, and a sum of it over the years)
    (
        "best-products",
        &[&[("Product", "ROUND([Turnover] / 1000, 0) > 1200")]],
        false,
    ),
    (
        "best-years",
        &[&[("Product", "SUMX(VALUES(Calendar[Year]), [Turnover]) > 2000000")]],
        false,
    ),
    (
        "two-roles",
        &[
            &[("Product", "Product[Category] = \"Category 7\"")],
            &[
                ("Product", "Product[Brand] = \"Brand 3\""),
                ("Store", "Store[Zone] = \"Zone 1\""),
            ],
        ],
        false,
    ),
];

/// Holds the session to the roles of `kind`.
fn held_to(s: &mut Session, (_, roles, both): &Kind) {
    if *both {
        let link = json!({"from": "Sales[StoreId]", "to": "Store[Id]", "security_filtering": "both"});
        run(s, "relationship.set", link);
    }
    let mut names = Vec::new();
    for (i, filters) in roles.iter().enumerate() {
        let name = format!("role {i}");
        run(s, "role.add", json!({"name": name}));
        for (table, filter) in *filters {
            let set = json!({"role": name, "table": table, "filter_expression": filter});
            run(s, "role.set_filter", set);
        }
        names.push(name);
    }
    let view = json!({"action": "view_as", "roles": names, "user": "Zone 3"});
    run(s, "view.interact", view);
}

/// The numbers a server's own client tells of it, by the statement `postgres` or `mysql`.
fn told(v: &Server, postgres: &str, mysql: &str) -> Vec<u64> {
    let var = |n: &str| std::env::var(n).unwrap_or_default();
    let of = |prefix: &str| {
        let at = var(&format!("{prefix}_TEST_SERVER"));
        let (host, port) = at
            .split_once(':')
            .map_or((at.clone(), String::new()), |(h, p)| (h.into(), p.into()));
        (
            host,
            port,
            var(&format!("{prefix}_USER")),
            var(&format!("{prefix}_PASSWORD")),
        )
    };
    let out = if v.connector == "postgresql" {
        let (host, port, user, password) = of("BICRAFT_POSTGRESQL");
        std::process::Command::new("psql")
            .args(["-X", "-t", "-A", "-F", " ", "-h", &host, "-p", &port, "-U", &user])
            .arg(var("BICRAFT_POSTGRESQL_TEST_DATABASE"))
            .args(["-c", postgres])
            .env("PGPASSWORD", password)
            .output()
    } else {
        let (host, port, user, password) = of("BICRAFT_MYSQL");
        std::process::Command::new("mysql")
            .args(["-N", "-h", &host, "-P", &port, "-u", &user])
            .args(["-e", mysql])
            .env("MYSQL_PWD", password)
            .output()
    };
    let told = String::from_utf8_lossy(&out.unwrap().stdout).into_owned();
    told.split(|c: char| !c.is_ascii_digit())
        .filter_map(|n| n.parse().ok())
        .collect()
}

/// The statements a server answered since it started, the rows it sent, and how often PostgreSQL forgot some of them, its
/// list being full (documentation of `pg_stat_statements`).
fn load(v: &Server) -> (u64, u64, u64) {
    let numbers = told(
        v,
        "SELECT sum(calls), sum(rows), (SELECT dealloc FROM pg_stat_statements_info) FROM pg_stat_statements WHERE query NOT LIKE '%pg_stat_statements%'",
        "SHOW GLOBAL STATUS WHERE Variable_name IN ('Questions', 'Rows_sent')",
    );
    (
        numbers.first().copied().unwrap_or_default(),
        numbers.get(1).copied().unwrap_or_default(),
        numbers.get(2).copied().unwrap_or_default(),
    )
}

/// How many statements on the sales a server runs now.
fn running(v: &Server) -> u64 {
    let n = told(
        v,
        "SELECT count(*) FROM pg_stat_activity WHERE state = 'active' AND query LIKE '%sales%' AND query NOT LIKE '%pg_stat_activity%'",
        "SELECT count(*) FROM information_schema.processlist WHERE info LIKE '%sales%' AND info NOT LIKE '%processlist%'",
    );
    n.first().copied().unwrap_or_default()
}

/// A visual cancelled while its source works: it ends at once, and nothing goes on at the source.
#[test]
fn a_cancelled_visual_leaves_nothing_running() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let Ok(schema) = std::env::var("BICRAFT_DQ_VISUALS_SCHEMA") else {
        eprintln!("note: BICRAFT_DQ_VISUALS_SCHEMA is unset: skipped");
        return;
    };
    for v in servers() {
        let dir = TempDir::new("dq-visuals");
        let mut s = shop(&v, &schema, &dir, 20_000_000);
        let every = visuals();
        let clients = every
            .iter()
            .find(|x| x.0 == "table, clients beside totals")
            .unwrap();
        let name = placed(&mut s, clients);
        let left = std::sync::Arc::new(AtomicBool::new(false));
        s.set_cancel(Some(std::sync::Arc::clone(&left)));
        let (mut asked, mut waited) = (0, std::time::Duration::ZERO);
        std::thread::scope(|scope| {
            let visual = scope.spawn(|| answer_of(&s, &name));
            // (its longest statements are under way)
            while asked == 0 && !visual.is_finished() {
                std::thread::sleep(std::time::Duration::from_millis(300));
                asked = running(&v);
            }
            left.store(true, Ordering::Relaxed);
            let began = std::time::Instant::now();
            let _ = visual.join();
            waited = began.elapsed();
        });
        // (the server has what it was asked, and acts on it in its own time)
        std::thread::sleep(std::time::Duration::from_millis(500));
        let after = running(&v);
        println!(
            "{}: {asked} running, then {after}, left after {waited:?}",
            v.connector
        );
        if asked > 0 {
            assert!(
                waited < std::time::Duration::from_secs(5),
                "{}: {waited:?}",
                v.connector
            );
            assert_eq!(after, 0, "{}", v.connector);
        }
    }
}

/// `v` added to the page under its filters: its name.
fn placed(s: &mut Session, (_, kind, fields, filters): &Shown) -> String {
    let fields: Vec<Value> = fields
        .iter()
        .map(|(role, f)| json!({"role": role, "field": f}))
        .collect();
    let added = run(
        s,
        "visual.add",
        json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 600, "height": 400, "fields": fields}),
    );
    let name = added["visual"].as_str().unwrap().to_string();
    for f in filters.as_array().into_iter().flatten() {
        let mut f = f.clone();
        f["page"] = json!("Main");
        f["visual"] = json!(name);
        run(s, "visual.filter", f);
    }
    name
}

/// Every visual on its own, nothing kept from one to the next: what it asked, its rows and its time.
#[test]
fn visuals_ask_for_their_groups() {
    let Ok(schema) = std::env::var("BICRAFT_DQ_VISUALS_SCHEMA") else {
        eprintln!("note: BICRAFT_DQ_VISUALS_SCHEMA is unset: skipped");
        return;
    };
    let only = std::env::var("BICRAFT_DQ_TEST_ONLY").unwrap_or_default();
    let role = std::env::var("BICRAFT_DQ_VISUALS_ROLE").unwrap_or_default();
    assert!(
        role.is_empty() || SHOP_ROLES.iter().any(|k| k.0 == role),
        "{role}"
    );
    let check = std::env::var("BICRAFT_DQ_VISUALS_CHECK").is_ok();
    let most = std::env::var("BICRAFT_DQ_VISUALS_MAX_ROWS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(20_000_000);
    let mut differ = Vec::new();
    for v in servers() {
        let dir = TempDir::new("dq-visuals");
        let mut s = shop(&v, &schema, &dir, most);
        if let Some(kind) = SHOP_ROLES.iter().find(|k| k.0 == role) {
            held_to(&mut s, kind);
        }
        s.direct_query.counted = check;
        s.direct_query.rows_only = std::env::var("BICRAFT_DQ_VISUALS_OVER_ROWS").is_ok();
        let own = load(&v).0;
        let own = load(&v).0.saturating_sub(own);
        let mut sum = (0u64, 0u64, 0u128);
        println!(
            "| {} | Path | Statements | Rows | ms | Why rows |\n|---|---|---|---|---|---|",
            v.connector
        );
        for shown in visuals().iter().filter(|x| x.0.contains(&only)) {
            let name = placed(&mut s, shown);
            let again = json!({"allow_connectors": [v.connector], "max_rows": most});
            run(&mut s, "view.set_direct_query", again.clone());
            let before = load(&v);
            let t0 = std::time::Instant::now();
            let d = answer_of(&s, &name);
            let ms = t0.elapsed().as_millis();
            let after = load(&v);
            assert_eq!(
                before.2, after.2,
                "PostgreSQL forgot statements it had counted: SELECT pg_stat_statements_reset(), then again"
            );
            let asked = (after.0 - before.0).saturating_sub(own);
            let rows = after.1 - before.1;
            let paths: Vec<String> = d["direct_query"]["tables"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|t| t["table"] == "Sales" || t["table"] == "Returns")
                .map(|t| t["path"].as_str().unwrap_or("?").to_string())
                .collect();
            let because = d["direct_query"]["rows_because"].as_str().unwrap_or_default();
            println!(
                "| {} | {} {} | {asked} | {rows} | {ms} | {} {because} |",
                shown.0,
                d["status"].as_str().unwrap_or("?"),
                paths.join("+"),
                d["reason"].as_str().unwrap_or_default(),
            );
            sum = (sum.0 + asked, sum.1 + rows, sum.2 + ms);
            if std::env::var("BICRAFT_DQ_VISUALS_SQL").is_ok() {
                println!("{:#}", d["direct_query"]);
            }
            if check {
                s.direct_query.rows_only = true;
                run(&mut s, "view.set_direct_query", again);
                let mut want = answer_of(&s, &name);
                s.direct_query.rows_only = false;
                let mut d = d.clone();
                for a in [&mut want, &mut d] {
                    a.as_object_mut().map(|o| o.remove("direct_query"));
                }
                if spelt(&want) != spelt(&d) {
                    differ.push(format!(
                        "{} {}\n  rows   {:.600}\n  groups {:.600}",
                        v.connector,
                        shown.0,
                        spelt(&want),
                        spelt(&d)
                    ));
                }
            }
            run(&mut s, "visual.remove", json!({"page": "Main", "visual": name}));
        }
        println!("| all | | {} | {} | {} | |", sum.0, sum.1, sum.2);
    }
    assert!(differ.is_empty(), "{}", differ.join("\n"));
}

/// Ten visuals of one page, drawn at once with nothing kept, five times: what they asked together, and the median time.
#[test]
fn a_first_page_of_ten_visuals() {
    let Ok(schema) = std::env::var("BICRAFT_DQ_VISUALS_SCHEMA") else {
        eprintln!("note: BICRAFT_DQ_VISUALS_SCHEMA is unset: skipped");
        return;
    };
    let whole = crate::SnapshotLimits {
        data_budget_ms: 600_000,
        ..Default::default()
    };
    for v in servers() {
        let dir = TempDir::new("dq-page");
        let mut s = shop(&v, &schema, &dir, 1_000_000);
        // (one visual in six, of every kind)
        let ten: Vec<Shown> = visuals().into_iter().step_by(6).take(10).collect();
        for shown in &ten {
            placed(&mut s, shown);
        }
        let mut times = Vec::new();
        for _ in 0..5 {
            let again = json!({"allow_connectors": [v.connector], "max_rows": 1_000_000});
            run(&mut s, "view.set_direct_query", again);
            let before = load(&v);
            let t0 = std::time::Instant::now();
            let drawn = s.snapshot_with(&whole);
            times.push(t0.elapsed().as_millis());
            let after = load(&v);
            let pages = drawn["report"]["pages"].as_array().into_iter().flatten();
            let shown = pages.flat_map(|p| p["visuals"].as_array().into_iter().flatten());
            let ok = shown.filter(|x| x["data"]["status"] == "ok").count();
            println!(
                "{}: {ok} of {} answered, {} statements, {} rows, {:?} ms",
                v.connector,
                ten.len(),
                after.0 - before.0,
                after.1 - before.1,
                times.last(),
            );
            assert_eq!(ok, ten.len(), "{drawn:#}");
        }
        times.sort_unstable();
        println!("{}: median {:?} ms", v.connector, times.get(2));
    }
}

/// Writes the statements that create and fill the shop, the same rows on both servers.
#[test]
fn the_shop_is_written() {
    let Ok(dir) = std::env::var("BICRAFT_DQ_VISUALS_WRITE") else {
        eprintln!("note: BICRAFT_DQ_VISUALS_WRITE is unset: skipped");
        return;
    };
    let schema = std::env::var("BICRAFT_DQ_VISUALS_SCHEMA").unwrap_or_else(|_| "shop".into());
    let rows: u64 = std::env::var("BICRAFT_DQ_VISUALS_ROWS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(10_000_000);
    for pg in [true, false] {
        let div = |a: &str, b: u64| format!("(({a}) {} {b})", if pg { "/" } else { "DIV" });
        // a number below `n` drawn from the row's own, another for each `k`
        let draw = |k: u64, n: u64| {
            let of = format!(
                "MOD((n + {k}) * {}, 4294967291)",
                2_654_435_761 + 2 * k * k * 7919
            );
            format!("MOD({}, {n})", div(&of, 64))
        };
        // the day that many days after the first
        let date = |k: &str| match pg {
            true => format!("(date '2022-01-01' + ({k})::int)"),
            false => format!("DATE_ADD('2022-01-01', INTERVAL ({k}) DAY)"),
        };
        let key = |k: &str| match pg {
            true => format!("to_char({}, 'YYYYMMDD')::int", date(k)),
            false => format!("DATE_FORMAT({}, '%Y%m%d')", date(k)),
        };
        // the numbers from 1
        let seq = |n: u64| match pg {
            true => format!("generate_series(1::bigint, {n}) AS s(n)"),
            false => format!("(SELECT seq AS n FROM seq_1_to_{n}) s"),
        };
        let d = draw(1, 1461);
        // (some products sold are no row of the products)
        let p = format!("(1 + {})", draw(3, 2_004));
        let q = format!("(1 + {})", draw(7, 20));
        let tables = [
            (
                "sales",
                "id int primary key, datekey int, shipkey int, product_id int, customer_id int, store_id int, channel varchar(10), qty int, price double precision, amount decimal(19,4)",
                format!(
                    "n, {}, {}, {p}, 1 + {}, 1 + {}, CASE {} WHEN 0 THEN NULL WHEN 1 THEN 'Web' WHEN 2 THEN 'web' \
                     WHEN 3 THEN 'Phone' ELSE 'Shop' END, {q}, {p} * 0.25 + 1, {p} * {q} * (100 - 5 * {}) * 0.0025 FROM {}",
                    key(&d),
                    key(&format!("LEAST({d} + {}, 1460)", draw(2, 20))),
                    draw(4, 50_000),
                    draw(5, 200),
                    draw(6, 12),
                    draw(8, 4),
                    seq(rows)
                ),
            ),
            (
                "returns",
                "id int primary key, datekey int, product_id int, reason varchar(10), qty int, cost decimal(19,4)",
                format!(
                    "n, {}, 1 + {}, CASE {} WHEN 0 THEN NULL WHEN 1 THEN 'Broken' WHEN 2 THEN 'Late' ELSE 'Wrong' END, \
                     1 + {}, {} * 0.01 FROM {}",
                    key(&draw(11, 1461)),
                    draw(12, 2_000),
                    draw(14, 9),
                    draw(15, 3),
                    draw(16, 40_000),
                    seq(rows / 4)
                ),
            ),
            (
                "visits",
                "id int primary key, store_id int, visitors int",
                format!(
                    "n, 1 + {}, {} FROM {}",
                    draw(21, 203),
                    draw(22, 500),
                    seq(rows / 20)
                ),
            ),
            (
                "product",
                "id int primary key, name varchar(30), category varchar(30), brand varchar(30), rate double precision",
                format!(
                    "n, CONCAT('Product ', n), CASE WHEN MOD(n, 97) = 0 THEN NULL ELSE CONCAT('Category ', MOD(n, 12)) END, \
                     CONCAT('Brand ', MOD(n, 60)), MOD(n, 9) * 0.125 FROM {}",
                    seq(2_000)
                ),
            ),
            (
                "customer",
                "id int primary key, name varchar(30), country varchar(30), segment varchar(10)",
                format!(
                    "n, CONCAT('Customer ', n), CONCAT('Country ', MOD(n, 30)), CONCAT('S', MOD(n, 5)) FROM {}",
                    seq(50_000)
                ),
            ),
            (
                "store",
                "id int primary key, city varchar(30), zone varchar(30)",
                format!(
                    "n, CONCAT('City ', n), CONCAT('Zone ', MOD(n, 6)) FROM {}",
                    seq(200)
                ),
            ),
            (
                "caldate",
                "datekey int primary key, day date unique, year int, month int, monthname varchar(5)",
                format!(
                    "{}, {day}, extract(year FROM {day}), extract(month FROM {day}), \
                     CONCAT('M', LPAD(CAST(extract(month FROM {day}) AS char(2)), 2, '0')) FROM {}",
                    key("n - 1"),
                    seq(1_461),
                    day = date("n - 1")
                ),
            ),
            (
                "budget",
                "year int, month int, category varchar(30), target decimal(19,4)",
                format!(
                    "2022 + MOD(n, 4), 1 + MOD({}, 12), CONCAT('Category ', {}), 100000 + n * 10 FROM {}",
                    div("n - 1", 4),
                    div("n - 1", 48),
                    seq(480)
                ),
            ),
        ];
        let mut out = match pg {
            true => format!(
                "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}; SET search_path={schema};\n"
            ),
            false => format!(
                "DROP DATABASE IF EXISTS {schema}; CREATE DATABASE {schema} CHARACTER SET utf8mb4; USE {schema};\n"
            ),
        };
        for (name, columns, select) in &tables {
            out.push_str(&format!(
                "CREATE TABLE {name}({columns});\nINSERT INTO {name} SELECT {select};\n"
            ));
            out.push_str(&if pg {
                "ANALYZE;\n".into()
            } else {
                format!("ANALYZE TABLE {name};\n")
            });
        }
        let file = if pg { "postgres.sql" } else { "mysql.sql" };
        std::fs::write(std::path::Path::new(&dir).join(file), out).unwrap();
    }
}
