//! Fuzz smoke test: mutated OData `$metadata` documents, entity-set pages (JSON light, verbose
//! JSON, Atom XML; complex, collection, duration and navigation values against `/sales/`'s
//! metadata, nested expansions), function-import answers and call URLs, property values, `Web.Contents` URLs, HTML pages (`Web.Page`'s tables,
//! `Html.Table`'s selectors), WebHDFS listings and folder URLs (`Hdfs.Files`) and Microsoft Graph's
//! calendar and event pages (`MicrosoftGraphCalendar.Contents`) and Smartsheet's lists, sheets, reports and
//! error answers (`SmartsheetGlobal.Contents`) and SDMX-CSV data messages and call arguments
//! (`SDMX.Contents`) must give `Err` or values, never a panic, a hang or an unbounded
//! allocation. Mirrors the `odata_payloads` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

use bicraft_data::connect::Arg;
use bicraft_data::html;
use bicraft_webdata::csdl::{self, Property};
use bicraft_webdata::{
    fake, google_analytics, google_sheets, hdfs, http, legacy, odata, odata_nav, outlook, sdmx, smartsheet,
};

/// A column of every M type the connector reads.
fn columns() -> Vec<Property> {
    [
        ("s", "Edm.String"),
        ("b", "Edm.Boolean"),
        ("i8", "Edm.SByte"),
        ("i16", "Edm.Int16"),
        ("i32", "Edm.Int32"),
        ("i64", "Edm.Int64"),
        ("f", "Edm.Single"),
        ("d", "Edm.Double"),
        ("m", "Edm.Decimal"),
        ("dt", "Edm.Date"),
        ("t", "Edm.DateTime"),
        ("o", "Edm.DateTimeOffset"),
        ("tod", "Edm.TimeOfDay"),
        ("bin", "Edm.Binary"),
    ]
    .into_iter()
    .filter_map(|(n, e)| Property::primitive(n, e))
    .collect()
}

/// A page of `/sales/`'s customers ([`fake::SALES_METADATA`]): complex, collection and duration
/// values, an expanded entity and an expanded collection with a next link.
const SALES_PAGE: &[u8] = br#"{"@odata.context":"http://localhost/feed/$metadata#Customers","value":[{"ID":1,"Name":"Ann","Address":{"City":"Lyon","Zip":"69001","Geo":{"Lat":45.75,"Lon":4.85}},"Tags":["vip","eu"],"Visits":[{"City":"Paris","Zip":null,"Geo":null}],"Wait":"PT1H30M","Manager":{"ID":2,"Name":"Bob","Address":null,"Tags":[],"Visits":[],"Wait":"P1DT0.5S"},"Orders":[{"ID":10,"Amount":"12.50","Customer@odata.navigationLink":"Orders(10)/Customer"}],"Orders@odata.nextLink":"Customers(1)/Orders?$skiptoken=1"},{"ID":2,"@odata.id":"Customers(2)","Manager":null,"Orders":{"__deferred":{"uri":"Customers(2)/Orders"}}}]}"#;

/// Answers of `/sales/`'s function imports and singleton: a decimal value, a complex value, a
/// list, and an entity with expansions nested three levels deep.
const FUNCTION_ANSWERS: [&[u8]; 3] = [
    br#"{"@odata.context":"http://localhost/feed/$metadata#Edm.Decimal","value":19.5}"#,
    br#"{"@odata.context":"http://localhost/feed/$metadata#Customers/$entity","ID":1,"Name":"Ann","City":"Lyon","Zip":"69001","Geo":{"Lat":45.75,"Lon":4.85},"Orders":[{"ID":10,"Amount":"12.50","Customer":{"Name":"Ann","Orders":[{"ID":11,"Customer":null}]}}],"Orders@odata.nextLink":"Me/Orders?$skiptoken=1"}"#,
    br#"{"@odata.context":"http://localhost/feed/$metadata#Collection(Edm.String)","value":["vip","eu","new"]}"#,
];

/// Every reader over one input (shared logic with the fuzz target): the `$metadata` parser, the
/// URL checks, the value readers, an entity-set page in each format, an HTML page's tables and
/// selectors, a WebHDFS listing and folder URL, a Google Drive error answer and spreadsheet URL, and
/// the Google Analytics account list, metadata, report page and error answer, and Microsoft
/// Graph's calendar and event pages and `Retry-After` values, and Smartsheet's list pages, sheet
/// and report pages, error answers and ISO dates, and SDMX-CSV messages in each display format.
fn exercise(data: &[u8]) {
    for d in [
        sdmx::Display::CodesAndLabels,
        sdmx::Display::Codes,
        sdmx::Display::Labels,
    ] {
        let _ = sdmx::parse(data, d, 10_000);
    }
    let _ = smartsheet::parse_page_list(data, smartsheet::ItemKind::Sheet);
    let _ = smartsheet::parse_key_list(data, None);
    let _ = smartsheet::parse_table(data, false);
    let _ = smartsheet::parse_table(data, true);
    let _ = smartsheet::answer_error("x", 429, data);
    let _ = outlook::page_rows(data);
    let _ = outlook::calendar_page(data);
    let _ = legacy::from_atom(data, "http://h/s/X");
    let _ = hdfs::statuses(data);
    let _ = google_sheets::answer_error("x", 403, data);
    let _ = google_analytics::answer_error("x", 429, data);
    let _ = google_analytics::quota_wait(429, data);
    let _ = google_analytics::parse_accounts(data);
    let _ = google_analytics::parse_metadata(data);
    let _ = google_analytics::parse_report(data, &["date", "country"], &["activeUsers", "purchaseRevenue"]);
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = hdfs::options("Hdfs.Files", &[Arg::Text(text.to_string())]);
        let _ = google_sheets::spreadsheet_id(text);
        let _ = csdl::parse(text);
        let limits = html::Limits {
            max_nodes: 100_000,
            max_cells: 1_000_000,
            ..html::Limits::default()
        };
        if let Ok(doc) = html::parse(text, &limits) {
            let mut budget = 2_000_000u64;
            for t in doc.table_nodes() {
                let _ = doc.table(t, &limits, &mut budget);
            }
            if let Ok(s) = html::Selector::parse(text.get(..text.len().min(200)).unwrap_or("td")) {
                let _ = doc.select(0, &s, &mut budget);
            }
        }
        if http::check_url(text).is_ok() {
            let _ = http::join_path(text, text);
            let _ = http::with_query(text, &[(text.to_string(), text.to_string())]);
        }
        for s in text.split('"').take(1000) {
            let _ = http::retry_after(s);
            let _ = odata::date(s);
            let _ = odata::time(s);
            let _ = bicraft_env::encode::unbase64(s);
            let _ = odata::duration(s);
            let _ = smartsheet::parse_iso(s);
            let _ = smartsheet::region(s);
            let _ = sdmx::display(s);
            let _ = sdmx::options(&[
                Arg::Text(s.to_string()),
                Arg::Text("Show codes only".into()),
                Arg::Text(s.to_string()),
            ]);
        }
    }
    let _ = odata::page_rows(data, &columns());
    if let Ok(m) = csdl::parse(fake::SALES_METADATA) {
        let _ = odata_nav::page_entities(data, m.clone(), "Customers");
        let _ = odata_nav::function_answers(data, m);
    }
}

fn seeds() -> Vec<Vec<u8>> {
    vec![
        fake::SHOP_METADATA.as_bytes().to_vec(),
        br#"{"@odata.context":"http://h/$metadata#X","value":[{"s":"a","b":true,"i8":-1,"i16":300,"i32":7,
            "i64":"9007199254740993","f":1.5,"d":"INF","m":"12.50","dt":"2024-02-29",
            "t":"/Date(86400000+0060)/","o":"2024-02-29T10:20:30.1234567+02:00","tod":"13:45:00.5",
            "bin":"AQID_w=="},{"s":null}],"@odata.nextLink":"X?$skiptoken=2"}"#
            .to_vec(),
        b"https://h.example.com/a/b?c=d e#f".to_vec(),
        fake::SHOP_TABLES_PAGE.as_bytes().to_vec(),
        br#"<feed xml:base="http://h/s/" xmlns="http://www.w3.org/2005/Atom" xmlns:d="http://schemas.microsoft.com/ado/2007/08/dataservices" xmlns:m="http://schemas.microsoft.com/ado/2007/08/dataservices/metadata"><link rel="self" href="X"/><entry><content><m:properties><d:i32 m:type="Edm.Int32">7</d:i32><d:b m:type="Edm.Boolean">true</d:b><d:s m:null="true"/></m:properties></content></entry><link rel="next" href="X?$skiptoken=2"/></feed>"#.to_vec(),
        br#"{"d":{"results":[{"__metadata":{},"i64":"5","t":"/Date(-86400000)/","m":"1.5"}],"__next":"http://h/s/X?$skiptoken=1"}}"#.to_vec(),
        b"TABLE > * > TR > :nth-child(2n+1), a[href^='x'] ~ span.k#i".to_vec(),
        br#"{"FileStatuses":{"FileStatus":[{"pathSuffix":"a.csv","type":"FILE","length":12,"modificationTime":1320171722771,"accessTime":0},{"pathSuffix":"sub","type":"DIRECTORY"}]}}"#.to_vec(),
        b"http://nn.example.com:9870/webhdfs/v1/data/sales%202024/".to_vec(),
        br#"{"error":{"code":403,"message":"too large","errors":[{"reason":"exportSizeLimitExceeded"}]}}"#.to_vec(),
        b"https://docs.google.com/spreadsheets/d/1Abc_-9/edit#gid=0".to_vec(),
        br#"{"accountSummaries":[{"account":"accounts/1","displayName":"A","propertySummaries":[{"property":"properties/2","displayName":"P"}]}],"nextPageToken":"t"}"#.to_vec(),
        br#"{"dimensions":[{"apiName":"date","uiName":"Date","category":"Time"}],"metrics":[{"apiName":"activeUsers","type":"TYPE_INTEGER"}]}"#.to_vec(),
        br#"{"dimensionHeaders":[{"name":"date"},{"name":"country"}],"metricHeaders":[{"name":"activeUsers","type":"TYPE_INTEGER"},{"name":"purchaseRevenue","type":"TYPE_CURRENCY"}],"rows":[{"dimensionValues":[{"value":"20240229"},{"value":"(not set)"}],"metricValues":[{"value":"12"},{"value":"1.50"}]}],"rowCount":"1"}"#.to_vec(),
        br#"{"error":{"code":429,"message":"Exhausted property tokens per hour.","status":"RESOURCE_EXHAUSTED"}}"#.to_vec(),
        br#"{"value":[{"id":"AAMk/1=","name":"Calendar"}],"@odata.nextLink":"https://graph.microsoft.com/v1.0/me/calendars?$skip=1"}"#.to_vec(),
        br#"{"value":[{"id":"e1","subject":"S","start":{"dateTime":"2026-12-01T09:00:00.0000000","timeZone":"UTC"},"categories":["a"],"attendees":[{"emailAddress":{"name":"N"}}],"isAllDay":false,"createdDateTime":"2026-11-20T08:15:30.1234567Z","reminderMinutesBeforeStart":15}],"@odata.nextLink":"https://graph.microsoft.com/v1.0/me/events?$skip=1"}"#.to_vec(),
        br#"<edmx:Edmx><edmx:DataServices><Schema Namespace="N" Alias="a"><EntityType Name="T" BaseType="a.T"><Property Name="P" Type="a.T"/></EntityType><TypeDefinition Name="D" UnderlyingType="a.D"/><EntityContainer><EntitySet Name="S" EntityType="a.T"/></EntityContainer></Schema></edmx:DataServices></edmx:Edmx>"#.to_vec(),
        br#"{"data":[{"id":9001,"name":"W","resourceType":"folder"},{"id":"5001","name":"S","resourceType":"sheet"}],"lastKey":"2","totalPages":3}"#.to_vec(),
        br#"{"totalRowCount":2,"columns":[{"id":1,"virtualId":1,"title":"A","type":"TEXT_NUMBER"},{"id":2,"virtualId":2,"title":"D","type":"DATE"},{"id":3,"virtualId":3,"title":"C","type":"CHECKBOX"},{"id":4,"virtualId":4,"title":"M","type":"DATETIME"}],"rows":[{"cells":[{"columnId":1,"virtualColumnId":1,"value":1.5},{"columnId":2,"virtualColumnId":2,"value":"2024-02-29"},{"columnId":3,"virtualColumnId":3,"value":true},{"columnId":4,"virtualColumnId":4,"value":"2024-02-29T10:20:30.5+02:00"}]}],"errorCode":4003,"message":"Rate limit exceeded."}"#.to_vec(),
        "\u{feff}DATAFLOW;FREQ: Fréquence;OBS_VALUE;COMMENT: Commentaire\r\nSYN:PRICES(1.0): Prix;A: Annuel;12,5;\"Révisé; voir\"\r\nSYN:PRICES(1.0);S1;NaN;\r\n".as_bytes().to_vec(),
        fake::SALES_METADATA.as_bytes().to_vec(),
        SALES_PAGE.to_vec(),
        FUNCTION_ANSWERS[0].to_vec(),
        FUNCTION_ANSWERS[1].to_vec(),
        FUNCTION_ANSWERS[2].to_vec(),
    ]
}

#[test]
fn odata_payloads() {
    let seeds = seeds();
    assert_eq!(columns().len(), 14);
    assert_eq!(csdl::parse(fake::SHOP_METADATA).unwrap().sets.len(), 2);
    let (rows, next) = odata::page_rows(&seeds[1], &columns()).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(next.as_deref(), Some("X?$skiptoken=2"));
    assert_eq!(outlook::calendar_page(&seeds[15]).unwrap().0.len(), 1);
    assert_eq!(outlook::page_rows(&seeds[16]).unwrap().0.len(), 1);
    assert_eq!(smartsheet::parse_key_list(&seeds[18], None).unwrap().0.len(), 2);
    assert_eq!(smartsheet::parse_table(&seeds[19], true).unwrap().rows.len(), 1);
    let t = sdmx::parse(&seeds[20], sdmx::Display::Labels, 10).unwrap();
    assert_eq!(t.rows.len(), 2);
    assert_eq!(t.columns[1].name, "Fréquence");
    let sales = csdl::parse(fake::SALES_METADATA).unwrap();
    assert_eq!(
        odata_nav::page_entities(&seeds[22], sales.clone(), "Customers").unwrap(),
        2
    );
    // each answer reads as the value of some of the functions (the decimal as `OrderTotal`'s two
    // overloads, the entity as `CustomerByName`'s and `AddressOf`'s, the list as `AllTags`'s
    // and `TopCustomers`' page)
    for (i, at_least) in [(23, 2), (24, 2), (25, 2)] {
        let read = odata_nav::function_answers(&seeds[i], sales.clone()).unwrap();
        assert!(read >= at_least, "seed {i}: {read}");
    }
    let dict: &[&[u8]] = &[
        b"<EntityType Name=\"",
        b"<Property Name=\"x\" Type=\"Edm.Int32\"/>",
        b"BaseType=\"",
        b"</",
        b"\"value\":[",
        b"\"@odata.nextLink\":\"",
        b"\"/Date(",
        b"T23:59:59.9999999-14:00",
        b"\"INF\"",
        b"9223372036854775808",
        b"[[[[[[[[",
        b"<m:properties>",
        b"<entry>",
        b" m:null=\"true\"",
        b"{\"d\":{\"results\":[",
        b"<table><tr><td>",
        b" colspan=1000 rowspan=0>",
        b"&#x10FFFF;&eacute",
        b":nth-last-of-type(-n+3)",
        b"{\"pathSuffix\":\"..\",\"type\":\"DIRECTORY\"}",
        b"\"modificationTime\":-9223372036854775808",
        b"{\"dateTime\":\"",
        b"\"reminderMinutesBeforeStart\":2147483648",
        b"DATAFLOW,",
        b"OBS_VALUE",
        b": ",
        b"\"\"\"",
        b"\"Collection(",
        b"<ComplexType Name=\"",
        b"\"PT1H30M\"",
        b"@odata.navigationLink\":\"",
        b"{\"__deferred\":{\"uri\":\"",
        b"\"Orders\":[{\"Orders\":[{",
        b"<FunctionImport Name=\"F\" Function=\"",
        b"<Parameter Name=\"p\" Type=\"Edm.Int32\" Nullable=\"false\"/>",
        b"<ReturnType Type=\"Collection(",
        b"<Singleton Name=\"",
        b"\"Customer\":{\"Orders\":[{\"Customer\":{",
    ];

    smoke::run("odata_payloads", &seeds, dict, 20000, exercise);
}

/// Regression: deeply nested XML overflowed the stack of the `$metadata` parser (fixed by the
/// nesting check in `csdl::parse`).
#[test]
fn deep_metadata_is_refused() {
    let e = csdl::parse(&"<a>".repeat(50_000)).unwrap_err();
    assert!(e.contains("deep"), "{e}");
    // deep JSON stops at serde_json's recursion limit
    assert!(odata::page_rows(&[b'['; 100_000], &columns()).is_err());
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
