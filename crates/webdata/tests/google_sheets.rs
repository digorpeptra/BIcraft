//! GoogleSheets.Contents through bicraft's M evaluator against the in-process Google Drive of
//! `bicraft_webdata::fake` (loopback only), exporting a workbook these tests write: the sign-in
//! it needs, the Navigator's sheets, a typed sheet, a URL of another form, and exports over the
//! size cap.

use std::sync::Arc;

use bicraft_data::connect::Connectors;
use bicraft_data::m::navigate::{self, NavOptions};
use bicraft_data::{CellValue, Error, SourceOptions, TableData};
use bicraft_webdata::auth::Secret;
use bicraft_webdata::fake::{self, FakeHttp, GOOGLE_SHEET_ID, GOOGLE_SHEET_OVERSIZE, GOOGLE_SHEET_TOO_LARGE};
use bicraft_webdata::google_sheets::{TokenProvider, URL_PREFIX};
use bicraft_webdata::{GoogleSheetsConnector, Settings};

/// The fake Drive's token: a synthetic text, never a real one.
const TOKEN: &str = "synthetic-test-token";

fn drive() -> FakeHttp {
    let book = fake::workbook(&[
        (
            "Sales",
            &[&["Region", "Amount"], &["North", "10"], &["South", "20.5"]],
        ),
        ("Notes", &[&["synthetic notes"]]),
    ])
    .unwrap();
    fake::start_google_drive(book, TOKEN).unwrap()
}

fn options(srv: &FakeHttp, token: Option<&str>) -> SourceOptions {
    let token = token.map(str::to_string);
    let provider: TokenProvider = Arc::new(move || {
        token
            .as_deref()
            .map(Secret::new)
            .ok_or_else(|| "no Google Sheets access token (test)".to_string())
    });
    let mut c = Connectors::new();
    c.push(Arc::new(
        GoogleSheetsConnector::new(Settings::default(), &srv.url("/drive/v3/"), provider).unwrap(),
    ));
    SourceOptions {
        connectors: c,
        ..SourceOptions::default()
    }
}

fn sheet_url(id: &str) -> String {
    format!("{URL_PREFIX}{id}/edit#gid=0")
}

fn load(m: &str, opts: &SourceOptions) -> Result<TableData, Error> {
    bicraft_data::m::load_m_with(m, opts)
}

fn texts(t: &TableData, column: &str) -> Vec<String> {
    t.column(column)
        .unwrap()
        .values
        .iter()
        .map(|v| match v {
            CellValue::Text(s) => s.clone(),
            other => format!("{other:?}"),
        })
        .collect()
}

#[test]
fn the_navigation_table_lists_the_exported_sheets() {
    let srv = drive();
    let opts = options(&srv, Some(TOKEN));
    let t = load(
        &format!(
            "Table.SelectColumns(GoogleSheets.Contents(\"{}\"), {{\"Item\", \"Kind\"}})",
            sheet_url(GOOGLE_SHEET_ID)
        ),
        &opts,
    )
    .unwrap();
    assert_eq!(texts(&t, "Item"), ["Sales", "Notes"]);
    assert_eq!(texts(&t, "Kind"), ["Sheet", "Sheet"]);
    // the export was asked once, as a workbook, with the token as a bearer header
    let seen = srv.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(
        seen[0].path(),
        format!("/drive/v3/files/{GOOGLE_SHEET_ID}/export")
    );
    assert_eq!(
        seen[0].query("mimeType").as_deref(),
        Some(bicraft_webdata::google_sheets::XLSX)
    );
}

#[test]
fn the_navigator_types_a_sheet_and_its_query_loads() {
    let srv = drive();
    let opts = options(&srv, Some(TOKEN));
    let items = navigate::google_sheets(&sheet_url(GOOGLE_SHEET_ID), &opts, &NavOptions::default()).unwrap();
    let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["Sales", "Notes"]);
    let sales = &items[0];
    assert_eq!(sales.kind, "Sheet");
    assert!(sales.error.is_none(), "{:?}", sales.error);
    assert!(
        sales
            .m
            .contains("GoogleSheets.Contents(\"https://docs.google.com/spreadsheets/d/")
    );
    assert!(sales.m.contains("Source{[Item=\"Sales\",Kind=\"Sheet\"]}[Data]"));
    assert!(sales.m.contains("Table.PromoteHeaders"));
    assert!(sales.m.contains("Table.TransformColumnTypes"), "{}", sales.m);
    let t = load(&sales.m, &opts).unwrap();
    assert_eq!(texts(&t, "Region"), ["North", "South"]);
    let amounts = &t.column("Amount").unwrap().values;
    assert!(
        amounts
            .iter()
            .all(|v| matches!(v, CellValue::Real(_) | CellValue::Int(_) | CellValue::Decimal(_))),
        "{amounts:?}"
    );
}

#[test]
fn the_export_needs_a_token_the_service_takes() {
    let srv = drive();
    let m = format!("GoogleSheets.Contents(\"{}\")", sheet_url(GOOGLE_SHEET_ID));
    // no token: refused before any request
    match load(&m, &options(&srv, None)) {
        Err(Error::Connector(msg)) => assert!(msg.contains("no Google Sheets access token"), "{msg}"),
        other => panic!("{other:?}"),
    }
    assert!(srv.seen().is_empty());
    // a token Google refuses: a credentials error that names no token
    match load(&m, &options(&srv, Some("wrong-token"))) {
        Err(Error::Connector(msg)) => {
            assert!(msg.contains("401"), "{msg}");
            assert!(!msg.contains("wrong-token"), "{msg}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn other_urls_are_refused_without_a_request() {
    let srv = drive();
    let opts = options(&srv, Some(TOKEN));
    for url in [
        format!("https://docs.google.com/document/d/{GOOGLE_SHEET_ID}/edit"),
        format!("http://docs.google.com/spreadsheets/d/{GOOGLE_SHEET_ID}"),
        srv.url(&format!("/drive/v3/files/{GOOGLE_SHEET_ID}/export")),
    ] {
        match load(&format!("GoogleSheets.Contents(\"{url}\")"), &opts) {
            Err(Error::UnsupportedSource(msg)) => assert!(msg.contains(URL_PREFIX), "{msg}"),
            other => panic!("{url}: {other:?}"),
        }
    }
    assert!(srv.seen().is_empty());
    // a spreadsheet the account cannot see: a catchable DataSource.Error
    let t = load(
        &format!(
            "#table({{\"r\"}}, {{{{try GoogleSheets.Contents(\"{}\") otherwise \"missing\"}}}})",
            sheet_url("1unknownSheet")
        ),
        &opts,
    )
    .unwrap();
    assert_eq!(texts(&t, "r"), ["missing"]);
}

#[test]
fn exports_over_the_size_cap_are_refused() {
    let srv = drive();
    let opts = options(&srv, Some(TOKEN));
    for id in [GOOGLE_SHEET_OVERSIZE, GOOGLE_SHEET_TOO_LARGE] {
        match load(&format!("GoogleSheets.Contents(\"{}\")", sheet_url(id)), &opts) {
            Err(Error::LimitExceeded(msg)) => assert!(msg.contains("larger than"), "{msg}"),
            other => panic!("{id}: {other:?}"),
        }
    }
}
