//! `Web.Contents` and `OData.Feed` through bicraft's M evaluator, against the in-process test
//! server of `bicraft_webdata::fake` (never the internet): options, errors, caps, the cache, the
//! OData navigation table (entity sets, singletons, function imports), folding into the system
//! query options and paging.

use std::sync::Arc;

use bicraft_data::connect::Connectors;
use bicraft_data::{CellValue, DateKind, Error, SourceOptions, TableData};
use bicraft_webdata::fake::{self, FakeHttp, Reply, Request};
use bicraft_webdata::{ODataConnector, Settings, WebConnector};

fn opts(settings: Settings) -> SourceOptions {
    let mut c = Connectors::new();
    c.push(Arc::new(WebConnector::new(settings.clone())));
    c.push(Arc::new(ODataConnector::new(settings)));
    SourceOptions {
        connectors: c,
        ..SourceOptions::default()
    }
}

fn load(m: &str) -> Result<TableData, Error> {
    bicraft_data::m::load_m_with(m, &opts(Settings::default()))
}

fn cell(v: &CellValue) -> String {
    match v {
        CellValue::Null => "null".into(),
        CellValue::Int(i) => i.to_string(),
        CellValue::Real(x) => x.to_string(),
        CellValue::Decimal(d) => (*d as f64 / 10_000.0).to_string(),
        CellValue::Text(t) => t.clone(),
        CellValue::Bool(b) => b.to_string(),
        CellValue::DateTime(d) => format!("d{d}"),
    }
}

fn rows(t: &TableData) -> Vec<Vec<String>> {
    (0..t.row_count())
        .map(|r| {
            t.columns()
                .iter()
                .map(|c| c.values.get(r).map(cell).unwrap_or_default())
                .collect()
        })
        .collect()
}

fn names(t: &TableData) -> Vec<String> {
    t.columns().iter().map(|c| c.name.clone()).collect()
}

fn shop() -> FakeHttp {
    fake::start_shop().unwrap()
}

fn lit(s: &str) -> String {
    format!("\"{s}\"")
}

/// The decoded targets of the requests to `path`.
fn targets(srv: &FakeHttp, path: &str) -> Vec<String> {
    srv.seen()
        .iter()
        .filter(|r| r.path() == path)
        .map(Request::decoded)
        .collect()
}

#[test]
fn json_and_csv_over_http() {
    let srv = shop();
    let t = load(&format!(
        "Table.FromRecords(Json.Document(Web.Contents({})))",
        lit(&srv.url("/data.json"))
    ))
    .unwrap();
    assert_eq!(names(&t), ["id", "name", "score"]);
    assert_eq!(rows(&t), [["1", "Ann", "9.5"], ["2", "Bob", "7"]]);
    let t = load(&format!(
        "Table.PromoteHeaders(Csv.Document(Web.Contents({}), [Delimiter=\",\", Encoding=65001]))",
        lit(&srv.url("/data.csv"))
    ))
    .unwrap();
    assert_eq!(names(&t), ["id", "name"]);
    assert_eq!(rows(&t), [["1", "Ann"], ["2", "Bob"]]);
}

#[test]
fn options_build_the_request() {
    let srv = fake::start(Arc::new(|r: &Request, _: &str| {
        Reply::json(format!(
            "[{{\"target\": \"{}\", \"accept\": \"{}\", \"method\": \"{}\", \"body\": \"{}\"}}]",
            r.decoded(),
            r.header("accept").unwrap_or(""),
            r.method,
            String::from_utf8_lossy(&r.body)
        ))
    }))
    .unwrap();
    let t = load(&format!(
        "Table.FromRecords(Json.Document(Web.Contents({}, [RelativePath = \"v1/orders\", \
         Query = [top = \"10\", tag = {{\"a\", \"b c\"}}], Headers = [Accept = \"application/json\"], \
         Timeout = #duration(0, 0, 0, 30)])))",
        lit(&srv.url("/api"))
    ))
    .unwrap();
    assert_eq!(
        rows(&t),
        [[
            "/api/v1/orders?top=10&tag=a&tag=b c",
            "application/json",
            "GET",
            ""
        ]]
    );
    // Content makes it a POST
    let t = load(&format!(
        "Table.FromRecords(Json.Document(Web.Contents({}, [Content = Text.ToBinary(\"x=1\")])))",
        lit(&srv.url("/post"))
    ))
    .unwrap();
    assert_eq!(rows(&t), [["/post", "*/*", "POST", "x=1"]]);
}

#[test]
fn status_errors_are_catchable_and_manual_status_reads_the_body() {
    let srv = shop();
    let url = lit(&srv.url("/missing"));
    let e = load(&format!("Table.FromRecords(Json.Document(Web.Contents({url})))")).unwrap_err();
    let text = e.to_string();
    assert!(
        text.contains("Web.Contents failed to get contents from") && text.contains("(404)"),
        "{text}"
    );
    let t = load(&format!(
        "#table({{\"r\"}}, {{{{try Text.FromBinary(Web.Contents({url})) catch (e) => e[Reason]}}}})"
    ))
    .unwrap();
    assert_eq!(rows(&t), [["DataSource.Error"]]);
    let t = load(&format!(
        "#table({{\"r\"}}, {{{{Text.FromBinary(Web.Contents({url}, [ManualStatusHandling = {{404}}]))}}}})"
    ))
    .unwrap();
    assert_eq!(rows(&t), [["status 404"]]);
}

#[test]
fn bodies_are_capped_and_requests_cached() {
    let srv = shop();
    let small = Settings {
        max_response_bytes: 16,
        ..Settings::default()
    };
    let r = bicraft_data::m::load_m_with(
        &format!(
            "Table.FromRecords(Json.Document(Web.Contents({})))",
            lit(&srv.url("/data.json"))
        ),
        &opts(small),
    );
    assert!(matches!(r, Err(Error::LimitExceeded(_))), "{r:?}");
    // read twice in one query: one request
    let before = targets(&srv, "/data.csv").len();
    let url = lit(&srv.url("/data.csv"));
    load(&format!(
        "#table({{\"a\", \"b\"}}, {{{{Binary.Length(Web.Contents({url})), Binary.Length(Web.Contents({url}))}}}})"
    ))
    .unwrap();
    assert_eq!(targets(&srv, "/data.csv").len(), before + 1);
}

#[test]
fn refusals() {
    let srv = shop();
    // not allowed: nothing reaches the network
    let r = bicraft_data::m::load_m_with(
        &format!(
            "Table.FromRecords(Json.Document(Web.Contents({})))",
            lit(&srv.url("/data.json"))
        ),
        &SourceOptions::default(),
    );
    assert!(matches!(r, Err(Error::ExternalSource(_))), "{r:?}");
    assert!(srv.seen().is_empty());
    for m in [
        "Web.Contents(\"file:///etc/passwd\")".to_string(),
        format!("Web.Contents({}, [Unknown = 1])", lit(&srv.url("/"))),
        format!("Web.Contents({}, [Headers = [Host = \"x\"]])", lit(&srv.url("/"))),
    ] {
        let r = load(&format!("#table({{\"a\"}}, {{{{Binary.Length({m})}}}})"));
        assert!(matches!(r, Err(Error::UnsupportedSource(_))), "{m}: {r:?}");
    }
    // ApiKeyName needs a stored Web API key: nothing is sent without one
    let before = srv.seen().len();
    let r = load(&format!(
        "Binary.Length(Web.Contents({}, [ApiKeyName = \"k\"]))",
        lit(&srv.url("/"))
    ));
    assert!(
        matches!(&r, Err(Error::Connector(m)) if m.contains("Web API key")),
        "{r:?}"
    );
    assert_eq!(srv.seen().len(), before);
    let r = load(&format!(
        "Table.FirstN(OData.Feed({}), 1)",
        lit(&srv.url("/private"))
    ));
    assert!(matches!(r, Err(Error::Connector(_))), "{r:?}");
}

fn feed(srv: &FakeHttp) -> String {
    format!(
        "OData.Feed({}, null, [Implementation=\"2.0\"])",
        lit(&srv.url("/odata/"))
    )
}

#[test]
fn odata_navigation_table_lists_entity_sets() {
    let srv = shop();
    let t = load(&format!(
        "Table.SelectColumns({}, {{\"Name\", \"Signature\", \"Kind\"}})",
        feed(&srv)
    ))
    .unwrap();
    assert_eq!(
        rows(&t),
        [["Products", "table", "Table"], ["Categories", "table", "Table"]]
    );
}

#[test]
fn odata_reads_every_page_with_the_metadata_types() {
    let srv = shop();
    let t = load(&format!(
        "let Source = {}, P = Source{{[Name=\"Products\",Signature=\"table\"]}}[Data] in P",
        feed(&srv)
    ))
    .unwrap();
    assert_eq!(names(&t), ["ID", "Name", "Price", "InStock", "Released"]);
    let r = rows(&t);
    assert_eq!(r.len(), 5);
    assert_eq!(r[1][..4], ["2", "Chang", "19.5", "false"]);
    // three pages of two
    let p = targets(&srv, "/odata/Products");
    assert_eq!(p.len(), 3, "{p:?}");
    assert!(p[2].ends_with("$skiptoken=4"), "{p:?}");
    // the metadata is read once
    assert_eq!(targets(&srv, "/odata/$metadata").len(), 1);
}

#[test]
fn odata_folds_select_filter_sort_and_top() {
    let srv = shop();
    let t = load(&format!(
        "let Source = {}, P = Source{{[Name=\"Products\",Signature=\"table\"]}}[Data], \
         S = Table.SelectColumns(P, {{\"ID\", \"Price\"}}), \
         F = Table.SelectRows(S, each [ID] > 1 and [Price] <> null), \
         O = Table.Sort(F, {{{{\"ID\", Order.Descending}}}}), \
         T = Table.FirstN(O, 2) in T",
        feed(&srv)
    ))
    .unwrap();
    assert_eq!(rows(&t), [["5", "6"], ["4", "23.25"]]);
    let p = targets(&srv, "/odata/Products");
    assert_eq!(
        p,
        ["/odata/Products?$select=ID,Price&$filter=(ID gt 1) and (Price ne null)&$orderby=ID desc&$top=2"]
    );
}

/// A `date` compared with an `Edm.Date` property is sent as a date literal; compared with
/// another type (a `datetimezone`, which M never finds equal to a date) it is not.
#[test]
fn odata_folds_a_date_filter_only_on_a_date_property() {
    let srv = shop();
    let products = |cond: &str| {
        format!(
            "let Source = {}, P = Source{{[Name=\"Products\",Signature=\"table\"]}}[Data], \
             F = Table.SelectRows(P, each {cond}) in Table.SelectColumns(F, {{\"ID\"}})",
            feed(&srv)
        )
    };
    let t = load(&products("[Released] >= #date(2024, 3, 10)")).unwrap();
    assert_eq!(rows(&t), [["3"], ["4"], ["5"]]);
    let sent: Vec<String> = srv
        .seen()
        .iter()
        .filter(|r| r.path() == "/odata/Products")
        .filter_map(|r| r.query("$filter"))
        .collect();
    assert!(
        !sent.is_empty() && sent.iter().all(|f| f == "Released ge 2024-03-10"),
        "{sent:?}"
    );
    let before = srv.seen().len();
    let t = load(&products(
        "[Released] = #datetimezone(2024, 3, 10, 0, 0, 0, 0, 0)",
    ))
    .unwrap();
    assert_eq!(t.row_count(), 0);
    assert!(
        srv.seen()[before..].iter().all(|r| r.query("$filter").is_none()),
        "a mismatched type is not sent"
    );
}

#[test]
fn odata_text_filters_run_locally() {
    let srv = shop();
    let t = load(&format!(
        "let Source = {}, P = Source{{[Name=\"Products\",Signature=\"table\"]}}[Data], \
         F = Table.SelectRows(P, each [Name] = \"Tofu\") in Table.SelectColumns(F, {{\"ID\"}})",
        feed(&srv)
    ))
    .unwrap();
    assert_eq!(rows(&t), [["4"]]);
    assert!(
        targets(&srv, "/odata/Products")
            .iter()
            .all(|t| !t.contains("$filter"))
    );
}

#[test]
fn odata_no_rows_asked_reads_only_the_metadata() {
    let srv = shop();
    let t = load(&format!(
        "Table.FirstN({}{{[Name=\"Categories\",Signature=\"table\"]}}[Data], 0)",
        feed(&srv)
    ))
    .unwrap();
    assert_eq!(names(&t), ["ID", "Name"]);
    assert_eq!(t.row_count(), 0);
    assert!(targets(&srv, "/odata/Categories").is_empty());
}

#[test]
fn odata_feed_of_an_entity_set_is_a_table() {
    let srv = shop();
    let t = load(&format!("OData.Feed({})", lit(&srv.url("/odata/Categories")))).unwrap();
    assert_eq!(names(&t), ["ID", "Name"]);
    assert_eq!(rows(&t), [["1", "Beverages"], ["2", "Condiments"]]);
}

#[test]
fn web_page_reads_the_tables_of_a_page() {
    let srv = shop();
    let page = format!("Web.Page(Web.Contents({}))", lit(&srv.url("/tables.html")));
    let t = load(&format!(
        "Table.SelectColumns({page}, {{\"Caption\", \"Source\", \"Id\"}})"
    ))
    .unwrap();
    assert_eq!(
        rows(&t),
        [
            ["Price list", "Table", "prices"],
            ["null", "Table", "null"],
            ["null", "Table", "null"],
            ["Document", "Document", "null"],
        ]
    );
    let t = load(&format!("{page}{{0}}[Data]")).unwrap();
    assert_eq!(names(&t), ["Product", "Price"]);
    assert_eq!(rows(&t), [["Chai", "18.00"], ["Chang", "19.50"]]);
    let t = load(&format!("{page}{{1}}[Data]")).unwrap();
    assert_eq!(names(&t), ["Column1", "Column2"]);
    assert_eq!(rows(&t), [["Tofu", "4"], ["Konbu", "0"]]);
}

#[test]
fn the_web_navigator_lists_the_tables_of_a_page() {
    use bicraft_data::m::navigate::{NavOptions, web};
    let srv = shop();
    let o = opts(Settings::default());
    let items = web(&srv.url("/tables.html"), &o, &NavOptions::default()).unwrap();
    let listed: Vec<(&str, &str)> = items.iter().map(|i| (i.name.as_str(), i.kind.as_str())).collect();
    // the empty table is not listed
    assert_eq!(listed, [("Price list", "Table"), ("Table 1", "Table")]);
    assert!(items.iter().all(|i| i.error.is_none()), "{items:?}");
    assert!(items[1].m.contains("Web.Page(Web.Contents("), "{}", items[1].m);
    assert!(items[1].m.contains("Source{1}[Data]"), "{}", items[1].m);
    // the query the Navigator wrote loads, with the types it detected
    let t = load(&items[1].m).unwrap();
    assert_eq!(rows(&t), [["Tofu", "4"], ["Konbu", "0"]]);
    // a page without a table with rows is refused, saying so
    let e = web(&srv.url("/page.html"), &o, &NavOptions::default()).unwrap_err();
    assert!(e.to_string().contains("HTML page with no table"), "{e}");
}

fn legacy_feed(srv: &FakeHttp, path: &str) -> String {
    format!("OData.Feed({})", lit(&srv.url(path)))
}

#[test]
fn odata_v3_atom_and_verbose_json_read_as_json_light() {
    let srv = shop();
    let mut seen = Vec::new();
    for root in ["/atom/", "/verbose/"] {
        let t = load(&format!(
            "Table.SelectColumns({}, {{\"Name\"}})",
            legacy_feed(&srv, root)
        ))
        .unwrap();
        // the entity sets, then the function imports read with `GET`
        assert_eq!(
            rows(&t),
            [["Products"], ["Categories"], ["ProductsAbove"], ["ProductCount"]],
            "{root}"
        );
        let t = load(&format!(
            "{}{{[Name=\"Products\"]}}[Data]",
            legacy_feed(&srv, root)
        ))
        .unwrap();
        assert_eq!(
            names(&t),
            ["ID", "Name", "Price", "InStock", "Released"],
            "{root}"
        );
        let r = rows(&t);
        assert_eq!(r.len(), 5, "{root}");
        assert_eq!(r[1][..4], ["2", "Chang", "19.5", "false"], "{root}");
        assert!(r[0][4].starts_with('d'), "{root}: {r:?}");
        seen.push(r);
        // three pages of two, the metadata once per evaluation (the listing reads it for the
        // function imports)
        let path = format!("{root}Products");
        assert_eq!(targets(&srv, &path).len(), 3, "{root}");
        assert_eq!(targets(&srv, &format!("{root}$metadata")).len(), 2, "{root}");
        // a null value and an entity-set URL
        let t = load(&legacy_feed(&srv, &format!("{root}Categories"))).unwrap();
        assert_eq!(rows(&t), [["1", "Beverages"], ["2", "null"]], "{root}");
    }
    // both formats give the same values, the dates included
    assert_eq!(seen[0], seen[1]);
}

#[test]
fn odata_v3_folds_into_the_same_system_query_options() {
    let srv = shop();
    let t = load(&format!(
        "let P = {}{{[Name=\"Products\"]}}[Data], \
         S = Table.SelectColumns(P, {{\"ID\", \"InStock\"}}), \
         F = Table.SelectRows(S, each [ID] > 3) in Table.FirstN(F, 1)",
        legacy_feed(&srv, "/atom/")
    ))
    .unwrap();
    assert_eq!(rows(&t), [["4", "true"]]);
    assert_eq!(
        targets(&srv, "/atom/Products"),
        ["/atom/Products?$select=ID,InStock&$filter=ID gt 3&$top=1"]
    );
    // the requests also accept the v3 formats
    let accept = srv
        .seen()
        .iter()
        .find(|r| r.path() == "/atom/Products")
        .and_then(|r| r.header("accept").map(str::to_string))
        .unwrap_or_default();
    assert!(accept.contains("application/atom+xml"), "{accept}");
}

/// `/sales/` (G69): customers with navigation, complex, collection and duration properties.
fn sales(srv: &FakeHttp) -> String {
    format!(
        "OData.Feed({}, null, [Implementation=\"2.0\"]){{[Name=\"Customers\",Signature=\"table\"]}}[Data]",
        lit(&srv.url("/sales/"))
    )
}

/// The paths of the requests a step sent, after the first `before` requests.
fn paths_since(srv: &FakeHttp, before: usize) -> Vec<String> {
    srv.seen()[before..]
        .iter()
        .map(|r| r.path().to_string())
        .collect()
}

#[test]
fn odata_navigation_columns_are_read_only_when_used() {
    let srv = shop();
    // every property is a column, the navigation properties after the structural ones
    let t = load(&format!(
        "#table({{\"n\"}}, List.Transform(Table.ColumnNames({}), each {{_}}))",
        sales(&srv)
    ))
    .unwrap();
    assert_eq!(
        rows(&t).concat(),
        [
            "ID", "Name", "Address", "Tags", "Visits", "Wait", "Orders", "Manager"
        ]
    );
    // reading the rows reads no navigation property; `$select` names no navigation property
    let before = srv.seen().len();
    let t = load(&format!(
        "Table.SelectColumns(Table.SelectRows({}, each [ID] < 3), {{\"ID\", \"Name\", \"Orders\"}}) \
         [[ID], [Name]]",
        sales(&srv)
    ))
    .unwrap();
    assert_eq!(rows(&t), [["1", "Ann"], ["2", "Bob"]]);
    let sent = paths_since(&srv, before);
    assert!(
        sent.iter()
            .all(|p| !p.contains("/Orders") && !p.contains("/Manager")),
        "{sent:?}"
    );
    assert!(
        targets(&srv, "/sales/Customers")
            .iter()
            .any(|t| t.contains("$select=ID,Name&")),
        "{:?}",
        targets(&srv, "/sales/Customers")
    );
    // a step that only tests the values' types (the editor's preview of nested values) reads
    // none either
    let before = srv.seen().len();
    let t = load(&format!(
        "Table.TransformColumns(Table.SelectRows({}, each [ID] < 3), {{}}, \
         (v) => if v is table then \"[Table]\" else if v is record then \"[Record]\" else if v is list \
         then \"[List]\" else v)[[Manager], [Orders]]",
        sales(&srv)
    ))
    .unwrap();
    assert_eq!(rows(&t), [["[Record]", "[Table]"], ["[Record]", "[Table]"]]);
    let sent = paths_since(&srv, before);
    assert!(
        sent.iter()
            .all(|p| !p.contains("/Orders") && !p.contains("/Manager")),
        "{sent:?}"
    );
    // a single-valued navigation property is a record read from its URL when used; a missing
    // entity (204) is null
    let before = srv.seen().len();
    let t = load(&format!(
        "let C = Table.SelectRows({}, each [ID] < 3), \
         M = Table.AddColumn(C, \"Boss\", each if [Manager] = null then \"none\" else [Manager][Name]) \
         in Table.SelectColumns(M, {{\"ID\", \"Boss\"}})",
        sales(&srv)
    ))
    .unwrap();
    assert_eq!(rows(&t), [["1", "Bob"], ["2", "none"]]);
    let mut sent = paths_since(&srv, before);
    sent.retain(|p| p.contains("/Manager") || p.contains("/Orders"));
    sent.sort();
    sent.dedup();
    assert_eq!(
        sent,
        ["/sales/Customers(1)/Manager", "/sales/Customers(2)/Manager"]
    );
}

#[test]
fn odata_navigation_columns_expand_as_the_editor_writes_them() {
    let srv = shop();
    let t = load(&format!(
        "let C = Table.SelectRows({}, each [ID] < 3), \
         O = Table.ExpandTableColumn(C, \"Orders\", {{\"ID\", \"Amount\"}}, {{\"Order\", \"Amount\"}}), \
         M = Table.ExpandRecordColumn(O, \"Manager\", {{\"Name\"}}, {{\"Manager\"}}) \
         in Table.SelectColumns(M, {{\"Name\", \"Order\", \"Amount\", \"Manager\"}})",
        sales(&srv)
    ))
    .unwrap();
    assert_eq!(
        rows(&t),
        [
            ["Ann", "10", "12.5", "Bob"],
            ["Ann", "11", "7", "Bob"],
            ["Bob", "12", "3.25", "null"],
        ]
    );
    // each customer's orders from its own navigation URL
    assert_eq!(targets(&srv, "/sales/Customers(1)/Orders").len(), 1);
    assert_eq!(targets(&srv, "/sales/Customers(2)/Orders").len(), 1);
    // an order's customer, and that customer's orders: links from links
    let t = load(&format!(
        "let C = Table.SelectRows({}, each [ID] = 1){{0}}, \
         O = C[Orders]{{0}}[Customer] in #table({{\"n\"}}, {{{{O[Name]}}, {{Table.RowCount(O[Orders])}}}})",
        sales(&srv)
    ))
    .unwrap();
    assert_eq!(rows(&t), [["Ann"], ["2"]]);
    assert_eq!(
        targets(&srv, "/sales/Customers(1)/Orders(10)/Customer/Orders").len(),
        1
    );
}

#[test]
fn odata_expand_reads_navigation_properties_inline() {
    let srv = shop();
    // `$expand` in the Query option: sent with the entity set's request only
    let before = srv.seen().len();
    let t = load(&format!(
        "let S = OData.Feed({}, null, [Query=[#\"$expand\"=\"Manager,Orders\"]]), \
         C = Table.SelectRows(S{{[Name=\"Customers\"]}}[Data], each [ID] < 3), \
         M = Table.ExpandRecordColumn(C, \"Manager\", {{\"Name\"}}, {{\"Boss\"}}), \
         O = Table.AddColumn(M, \"Orders#\", each Table.RowCount([Orders])) \
         in Table.SelectColumns(O, {{\"ID\", \"Boss\", \"Orders#\"}})",
        lit(&srv.url("/sales/"))
    ))
    .unwrap();
    assert_eq!(rows(&t), [["1", "Bob", "2"], ["2", "null", "1"]]);
    let sent = paths_since(&srv, before);
    assert!(
        sent.iter()
            .all(|p| !p.contains("/Manager") && !p.contains("/Orders")),
        "{sent:?}"
    );
    let all: Vec<String> = srv.seen()[before..].iter().map(Request::decoded).collect();
    assert!(
        all.iter()
            .all(|t| t.contains("$expand") == t.starts_with("/sales/Customers")),
        "{all:?}"
    );
    // `$expand` in the URL of an entity set
    let t = load(&format!(
        "let C = Table.SelectRows(OData.Feed({}), each [ID] = 1) \
         in Table.ExpandTableColumn(C, \"Orders\", {{\"Amount\"}})[[Name], [Amount]]",
        lit(&srv.url("/sales/Customers?$expand=Orders"))
    ))
    .unwrap();
    assert_eq!(rows(&t), [["Ann", "12.5"], ["Ann", "7"]]);
    assert!(targets(&srv, "/sales/Customers(1)/Orders").is_empty());
    // any other system query option is still refused
    let e = load(&format!(
        "OData.Feed({}, null, [Query=[#\"$top\"=\"1\"]])",
        lit(&srv.url("/sales/"))
    ))
    .unwrap_err();
    assert!(e.to_string().contains("system query options"), "{e}");
}

#[test]
fn odata_complex_collection_and_duration_columns() {
    let srv = shop();
    let t = load(&format!(
        "let C = {}, \
         A = Table.AddColumn(C, \"City\", each [Address][City]), \
         G = Table.AddColumn(A, \"Lat\", each [Address][Geo]?[Lat]?), \
         T = Table.AddColumn(G, \"Tags#\", each Text.Combine([Tags], \",\")), \
         V = Table.AddColumn(T, \"Visit\", each if List.IsEmpty([Visits]) then null else [Visits]{{0}}[City]), \
         W = Table.AddColumn(V, \"Secs\", each Duration.TotalSeconds([Wait])) \
         in Table.SelectColumns(W, {{\"ID\", \"City\", \"Lat\", \"Tags#\", \"Visit\", \"Secs\"}})",
        sales(&srv)
    ))
    .unwrap();
    assert_eq!(
        rows(&t),
        [
            ["1", "Lyon", "45.75", "vip,eu", "Paris", "5400"],
            ["2", "null", "null", "", "null", "86400.5"],
            ["3", "null", "null", "new", "null", "null"],
        ]
    );
    // the M types: records for complex values and single-valued navigation properties, tables
    // for collection-valued ones
    let t = load(&format!(
        "let C = {} in #table({{\"t\"}}, {{{{Type.Is(Value.Type(C{{0}}[Address]), type record)}}, \
         {{Type.Is(Value.Type(C{{0}}[Orders]), type table)}}, {{C{{0}}[Tags] is list}}, {{C{{0}}[Wait] is duration}}}})",
        sales(&srv)
    ))
    .unwrap();
    assert_eq!(rows(&t), [["true"], ["true"], ["true"], ["true"]]);
}

/// A navigation column a query keeps is left out of a model load, unread, and named in the
/// load's result; a table of navigation columns only does not load.
#[test]
fn odata_a_navigation_column_is_not_loaded_into_a_model_table() {
    let srv = shop();
    let before = srv.seen().len();
    let t = load(&format!(
        "Table.SelectColumns({}, {{\"ID\", \"Orders\"}})",
        sales(&srv)
    ))
    .unwrap();
    assert_eq!(names(&t), ["ID"]);
    assert_eq!(t.left_out(), ["Orders"]);
    let sent = paths_since(&srv, before);
    assert!(
        sent.iter().all(|p| !p.contains("/Orders")),
        "nothing is read to leave it out: {sent:?}"
    );
    let e = load(&format!(
        "Table.SelectColumns({}, {{\"Orders\", \"Manager\"}})",
        sales(&srv)
    ))
    .unwrap_err();
    assert!(e.to_string().contains("leaves out"), "{e}");
}

/// An entity set with navigation, complex and collection properties loads into a model with the
/// columns it loaded before they were read (G69): its primitive properties and its durations,
/// whether its rows stream from the connector or a local step ran over them, without a
/// navigation request. A column the query expands or builds from them loads; a record column
/// built in M is refused as before.
#[test]
fn odata_an_entity_set_loads_the_columns_it_loaded_before() {
    let srv = shop();
    let structured = ["Address", "Tags", "Visits", "Orders", "Manager"];
    // streamed from the connector: the structured columns are not asked for
    let before = srv.seen().len();
    let t = load(&sales(&srv)).unwrap();
    assert_eq!(names(&t), ["ID", "Name", "Wait"]);
    assert_eq!(
        rows(&t),
        [
            ["1", "Ann", "0.0625"],
            ["2", "Bob", (1.0 + 0.5 / 86_400.0).to_string().as_str()],
            ["3", "Cy", "null"]
        ]
    );
    assert_eq!(t.left_out(), structured);
    let sent = paths_since(&srv, before);
    assert!(
        sent.iter().all(|p| !p.contains("Customers(")),
        "no navigation request: {sent:?}"
    );
    assert!(
        targets(&srv, "/sales/Customers")
            .iter()
            .any(|t| t.contains("$select=ID,Name,Wait")),
        "{:?}",
        targets(&srv, "/sales/Customers")
    );
    // a local step over the rows (a rename does not fold): the same columns
    let before = srv.seen().len();
    let t = load(&format!(
        "Table.RenameColumns({}, {{\"Name\", \"Who\"}})",
        sales(&srv)
    ))
    .unwrap();
    assert_eq!(names(&t), ["ID", "Who", "Wait"]);
    assert_eq!(t.left_out(), structured);
    let sent = paths_since(&srv, before);
    assert!(
        sent.iter().all(|p| !p.contains("Customers(")),
        "no navigation request: {sent:?}"
    );
    // an expanded navigation column and a column built from one load (customer 3's orders
    // are the server's next-link loop)
    let t = load(&format!(
        "let C = Table.SelectRows({}, each [ID] < 3), \
         E = Table.ExpandRecordColumn(C, \"Manager\", {{\"Name\"}}, {{\"Boss\"}}) \
         in Table.AddColumn(E, \"Orders#\", each Table.RowCount([Orders]), Int64.Type)",
        sales(&srv)
    ))
    .unwrap();
    assert_eq!(names(&t), ["ID", "Name", "Wait", "Boss", "Orders#"]);
    assert_eq!(t.left_out(), ["Address", "Tags", "Visits", "Orders"]);
    // a record column built in M is refused, as before
    let e = load(&format!(
        "Table.AddColumn({}, \"R\", each [Address])",
        sales(&srv)
    ))
    .unwrap_err();
    assert!(e.to_string().contains("cannot be loaded"), "{e}");
}

#[test]
fn odata_navigation_cycles_and_next_link_loops_end_in_errors() {
    let srv = shop();
    // Orders and Customer link back and forth: past 32 links, an error
    let hops = "[Orders]{0}[Customer]".repeat(17);
    let e = load(&format!(
        "let C = Table.SelectRows({}, each [ID] = 1) in #table({{\"n\"}}, {{{{C{{0}}{}[Name]}}}})",
        sales(&srv),
        hops
    ))
    .unwrap_err();
    assert!(e.to_string().contains("navigation links away"), "{e}");
    // customer 3's orders: an expansion whose next page links back to itself
    let e = load(&format!(
        "let C = Table.SelectRows(OData.Feed({}), each [ID] = 3) \
         in Table.ExpandTableColumn(C, \"Orders\", {{\"Amount\"}})[[Name], [Amount]]",
        lit(&srv.url("/sales/Customers?$expand=Orders"))
    ))
    .unwrap_err();
    assert!(e.to_string().contains("link back"), "{e}");
    // and the same pages read from the navigation URL
    let e = load(&format!(
        "let C = Table.SelectRows({}, each [ID] = 3) \
         in Table.ExpandTableColumn(C, \"Orders\", {{\"Amount\"}})[[Name], [Amount]]",
        sales(&srv)
    ))
    .unwrap_err();
    assert!(e.to_string().contains("link back"), "{e}");
    assert_eq!(targets(&srv, "/sales/Customers(3)/Orders").len(), 2);
}

/// An `Edm.Duration` column is typed `duration` and loads as Power Query loads a duration: a
/// decimal number of days, the column marked as durations, streamed or after a local step.
#[test]
fn odata_duration_columns_are_typed_and_load_as_days() {
    let srv = shop();
    let t = load(&format!(
        "let C = {} in Table.SelectRows(Table.Schema(C), each [Name] = \"Wait\")[[Kind]]",
        sales(&srv)
    ))
    .unwrap();
    assert_eq!(rows(&t), [["duration"]]);
    for m in [
        format!("Table.SelectColumns({}, {{\"ID\", \"Wait\"}})", sales(&srv)),
        format!(
            "Table.RenameColumns(Table.SelectColumns({}, {{\"ID\", \"Wait\"}}), {{\"ID\", \"K\"}})",
            sales(&srv)
        ),
    ] {
        let t = load(&m).unwrap();
        assert_eq!(names(&t)[1], "Wait", "{m}");
        assert_eq!(t.date_kind(1), Some(DateKind::Duration), "{m}");
        assert!(
            matches!(t.columns()[1].values[0], CellValue::Real(x) if (x - 0.0625).abs() < 1e-12),
            "{m}"
        );
    }
}

/// The navigation table of a service lists its singletons (a record each) and the function
/// imports of `$metadata` (an M function each, every overload its own row); an action import
/// is not listed, and naming it alone is refused by name.
#[test]
fn odata_singletons_and_function_imports_are_listed() {
    let srv = shop();
    let before = srv.seen().len();
    let t = load(&format!(
        "Table.SelectColumns(OData.Feed({}), {{\"Name\", \"Signature\", \"Kind\"}})",
        lit(&srv.url("/sales/"))
    ))
    .unwrap();
    assert_eq!(
        rows(&t),
        [
            ["Customers", "table", "Table"],
            ["Orders", "table", "Table"],
            ["Me", "record", "Record"],
            ["TopCustomers", "function (Count as number) as table", "Function"],
            [
                "CustomerByName",
                "function (Name as nullable text) as record",
                "Function"
            ],
            [
                "OrderTotal",
                "function (Customer as number) as number",
                "Function"
            ],
            [
                "OrderTotal",
                "function (Customer as number, Min as number) as number",
                "Function"
            ],
            ["AddressOf", "function (Customer as number) as record", "Function"],
            ["AllTags", "function () as any", "Function"],
            ["AverageWait", "function () as any", "Function"],
            [
                "Echo",
                "function (At as nullable datetimezone, For as nullable duration, Clock as nullable time, \
                 Mark as nullable binary) as text",
                "Function"
            ],
            // the bound functions, on each set and singleton of the type they are bound to
            [
                "Customers/Sales.Orders",
                "function (ID as number) as table",
                "Function"
            ],
            ["Me/Sales.Orders", "function () as table", "Function"],
            [
                "Orders/Sales.Cheapest",
                "function (Count as number) as table",
                "Function"
            ],
        ]
    );
    // listing reads the singleton and calls no function
    let sent = paths_since(&srv, before);
    assert!(
        sent.iter().all(|p| p == "/sales/" || p == "/sales/$metadata"),
        "{sent:?}"
    );
    let e = load(&format!(
        "OData.Feed({}){{[Name=\"Reset\"]}}[Data]",
        lit(&srv.url("/sales/"))
    ))
    .unwrap_err();
    assert!(e.to_string().contains("action import"), "{e}");
    assert!(targets(&srv, "/sales/Reset").is_empty());
    let e = load(&format!(
        "OData.Feed({}){{[Name=\"Orders/Sales.Close\"]}}[Data]",
        lit(&srv.url("/sales/"))
    ))
    .unwrap_err();
    assert!(e.to_string().contains("is an action"), "{e}");
}

/// A bound function is called on the entity its first arguments name by their key, on the
/// singleton, or on the whole entity set; the entities it returns keep their own navigation.
#[test]
fn odata_bound_functions_are_called_on_what_they_are_bound_to() {
    let srv = shop();
    let t = load(&format!(
        "let S = OData.Feed({}), F = (n) => S{{[Name=n]}}[Data], \
         Own = F(\"Customers/Sales.Orders\")(2), Mine = F(\"Me/Sales.Orders\")(), \
         Low = F(\"Orders/Sales.Cheapest\")(1) in \
         #table({{\"v\"}}, {{{{Own{{0}}[ID]}}, {{Table.RowCount(Mine)}}, {{Low{{0}}[ID]}}, \
         {{Low{{0}}[Customer][Name]}}}})",
        lit(&srv.url("/sales/"))
    ))
    .unwrap();
    assert_eq!(rows(&t), [["12"], ["2"], ["12"], ["Bob"]]);
    assert_eq!(targets(&srv, "/sales/Customers(2)/Sales.Orders()").len(), 1);
    assert_eq!(targets(&srv, "/sales/Me/Sales.Orders()").len(), 1);
}

/// Dates with their offset, durations, times and binary values are sent to a function in the
/// URL syntax of OData v4 *Part 2: URL Conventions* (5.1.1.14.1); a value of another type is not.
#[test]
fn odata_function_parameters_of_date_time_duration_and_binary() {
    let srv = shop();
    let call = |args: &str| {
        load(&format!(
            "#table({{\"v\"}}, {{{{OData.Feed({}){{[Name=\"Echo\"]}}[Data]({args})}}}})",
            lit(&srv.url("/sales/"))
        ))
    };
    let t = call(
        "#datetimezone(2026, 1, 5, 10, 20, 30.5, 2, 0), #duration(1, 0, 90, 0), #time(8, 5, 0), \
         #binary({251, 255, 1, 2})",
    )
    .unwrap();
    assert_eq!(
        rows(&t),
        [["At=2026-01-05T10:20:30.500+02:00,For=duration'P1DT1H30M',Clock=08:05:00,Mark=binary'-_8BAg'"]]
    );
    assert_eq!(
        rows(&call("null, #duration(0, 0, 0, -5), null, null").unwrap()),
        [["At=null,For=duration'-PT5S',Clock=null,Mark=null"]]
    );
    assert!(call("null, 5, null, null").is_err());
    // a `datetime` has no offset: M's own type check refuses it, an error value
    let before = srv.seen().len();
    let t = call("#datetime(2026, 1, 5, 0, 0, 0), null, null, null").unwrap();
    assert_eq!(rows(&t), [["null"]]);
    assert!(paths_since(&srv, before).iter().all(|p| !p.contains("Echo")));
}

/// A duration property compares with a duration in the service, the rows those a local filter
/// keeps.
#[test]
fn odata_duration_filters_fold() {
    let srv = shop();
    let feed = format!(
        "OData.Feed({}){{[Name=\"Customers\",Signature=\"table\"]}}[Data]",
        lit(&srv.url("/sales/"))
    );
    for op in [">", "<=", "=", "<>"] {
        let filter = |t: &str| {
            format!(
                "Table.SelectColumns(Table.SelectRows({t}, each [Wait] {op} #duration(0, 1, 0, 0)), {{\"ID\"}})"
            )
        };
        let before = srv.seen().len();
        let folded = load(&filter(&feed)).unwrap();
        let sent: Vec<String> = srv.seen()[before..]
            .iter()
            .filter_map(|r| r.query("$filter"))
            .collect();
        assert!(
            !sent.is_empty() && sent.iter().all(|f| f.contains("duration'PT1H'")),
            "{op}: {sent:?}"
        );
        let local = load(&filter(&format!("Table.Buffer({feed})"))).unwrap();
        assert_eq!(rows(&folded), rows(&local), "{op}");
    }
}

/// A singleton is its entity, read when used, its navigation properties from its URL.
#[test]
fn odata_a_singleton_is_a_record_read_when_used() {
    let srv = shop();
    let t = load(&format!(
        "let Me = OData.Feed({}){{[Name=\"Me\",Signature=\"record\"]}}[Data] \
         in #table({{\"Name\", \"Orders\", \"City\"}}, {{{{Me[Name], Table.RowCount(Me[Orders]), Me[Address][City]}}}})",
        lit(&srv.url("/sales/"))
    ))
    .unwrap();
    assert_eq!(rows(&t), [["Ann", "2", "Lyon"]]);
    assert_eq!(targets(&srv, "/sales/Me").len(), 1);
    assert_eq!(targets(&srv, "/sales/Me/Orders").len(), 1);
}

/// A function import is an M function: its arguments are checked against its parameters'
/// types, then sent as `Name(p=v)`; it returns a table (its pages followed, its entities keyed
/// under their entity set), a record (null for 204), a number, a complex value, a list or a
/// duration as its return type says.
#[test]
fn odata_function_imports_call_the_service() {
    let srv = shop();
    let feed = format!("OData.Feed({})", lit(&srv.url("/sales/")));
    let f = |name: &str| format!("S{{[Name=\"{name}\"]}}[Data]");
    let t = load(&format!(
        "let S = {feed}, Top = {top}(3), Total2 = S{{[Name=\"OrderTotal\", \
         Signature=\"function (Customer as number, Min as number) as number\"]}}[Data] in \
         #table({{\"v\"}}, List.Transform({{ \
           Table.RowCount(Top), Text.Combine(Top[Name], \",\"), Table.RowCount(Top{{0}}[Orders]), \
           {by}(\"Bob\")[ID], {by}(\"Zed\"), \
           S{{[Name=\"OrderTotal\", Signature=\"function (Customer as number) as number\"]}}[Data](1), Total2(1, 10), \
           {addr}(1)[City], Text.Combine({tags}(), \",\"), Duration.TotalMinutes({wait}()) \
         }}, each {{_}}))",
        top = f("TopCustomers"),
        by = f("CustomerByName"),
        addr = f("AddressOf"),
        tags = f("AllTags"),
        wait = f("AverageWait"),
    ))
    .unwrap();
    assert_eq!(
        rows(&t),
        [
            ["3"],
            ["Ann,Bob,Cy"],
            ["2"],
            ["2"],
            ["null"],
            ["19.5"],
            ["12.5"],
            ["Lyon"],
            ["vip,eu,new"],
            ["45"]
        ]
    );
    // the table's two pages, and its first entity's orders under its entity set's key
    assert_eq!(
        targets(&srv, "/sales/TopCustomers(Count=3)"),
        [
            "/sales/TopCustomers(Count=3)",
            "/sales/TopCustomers(Count=3)?$skiptoken=2"
        ]
    );
    assert_eq!(targets(&srv, "/sales/Customers(1)/Orders").len(), 1);
    assert_eq!(targets(&srv, "/sales/CustomerByName(Name='Bob')").len(), 1);
    // arguments of the wrong type or count, a null for a non-nullable parameter: M errors,
    // nothing sent
    let before = srv.seen().len();
    for (call, says) in [
        ("(\"x\")", "convert"),
        ("()", "arguments"),
        ("(1, 2)", "arguments"),
        ("(null)", "convert"),
    ] {
        let t = load(&format!(
            "let S = {feed} in #table({{\"e\"}}, {{{{(try {}{call})[Error][Message]}}}})",
            f("TopCustomers")
        ))
        .unwrap();
        let said = rows(&t).concat().concat();
        assert!(said.contains(says), "{call}: {said}");
    }
    let sent = paths_since(&srv, before);
    assert!(sent.iter().all(|p| !p.contains("TopCustomers")), "{sent:?}");
}

/// A v2/v3 function import read with `GET` takes its parameters as query options, its literals
/// with their type's suffix (`10.0M`); one that is not read with `GET` is an action, not listed.
#[test]
fn odata_v3_function_imports_take_query_options() {
    let srv = shop();
    let feed = legacy_feed(&srv, "/verbose/");
    let t = load(&format!("Table.SelectColumns({feed}, {{\"Name\", \"Kind\"}})")).unwrap();
    assert_eq!(
        rows(&t),
        [
            ["Products", "Table"],
            ["Categories", "Table"],
            ["ProductsAbove", "Function"],
            ["ProductCount", "Function"]
        ]
    );
    let t = load(&format!(
        "let S = {feed}, P = S{{[Name=\"ProductsAbove\"]}}[Data](10) \
         in #table({{\"v\"}}, {{{{Text.Combine(List.Transform(P[ID], Text.From), \",\")}}, \
         {{S{{[Name=\"ProductCount\"]}}[Data]()}}}})"
    ))
    .unwrap();
    assert_eq!(rows(&t), [["1,2,4"], ["5"]]);
    assert_eq!(
        targets(&srv, "/verbose/ProductsAbove")[0],
        "/verbose/ProductsAbove?Price=10.0M"
    );
}

/// `$expand` with nested options in the Query option reads every level inline (`$select` inside
/// it keeps the selected properties); levels nested past the link cap are an error.
#[test]
fn odata_nested_expand_reads_every_level_inline() {
    let srv = shop();
    let before = srv.seen().len();
    let t = load(&format!(
        "let S = OData.Feed({}, null, [Query=[#\"$expand\"=\"Orders($expand=Customer($select=Name))\"]]), \
         C = S{{[Name=\"Customers\"]}}[Data], O = C{{0}}[Orders]{{0}} \
         in #table({{\"Amount\", \"Who\", \"City\"}}, {{{{O[Amount], O[Customer][Name], O[Customer][Address]}}}})",
        lit(&srv.url("/sales/"))
    ))
    .unwrap();
    assert_eq!(rows(&t), [["12.5", "Ann", "null"]]);
    let sent = paths_since(&srv, before);
    assert!(
        sent.iter().all(|p| !p.contains('(')),
        "no navigation request: {sent:?}"
    );
    assert!(
        targets(&srv, "/sales/Customers")
            .iter()
            .any(|t| t.contains("$expand=Orders($expand=Customer($select=Name))")),
        "{:?}",
        targets(&srv, "/sales/Customers")
    );
    // 34 levels nested: past the 32 links a value may be away from the feed (customer 2 has one order;
    // the two of customer 1 would double the answer every other level)
    let mut expand = String::new();
    for i in 0..34 {
        expand.push_str(if i % 2 == 0 { "Orders" } else { "Customer" });
        if i < 33 {
            expand.push_str("($expand=");
        }
    }
    expand.push_str(&")".repeat(33));
    let hops = "[Orders]{0}[Customer]".repeat(17);
    let e = load(&format!(
        "let S = OData.Feed({}, null, [Query=[#\"$expand\"=\"{expand}\"]]), \
         C = Table.SelectRows(S{{[Name=\"Customers\"]}}[Data], each [ID] = 2) \
         in #table({{\"n\"}}, {{{{C{{0}}{hops}[Name]}}}})",
        lit(&srv.url("/sales/"))
    ))
    .unwrap_err();
    assert!(e.to_string().contains("navigation links away"), "{e}");
}
