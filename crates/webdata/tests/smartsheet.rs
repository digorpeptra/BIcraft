//! SmartsheetGlobal.Contents through bicraft's M evaluator against the in-process Smartsheet API
//! of `bicraft_webdata::fake::smartsheet` (loopback only, synthetic sheets): the Navigator's
//! workspaces, folders, sheets and reports across list pages, a sheet read across row pages with
//! its columns typed by their Smartsheet types, the region's root used, a throttled read retried
//! then named, and the token never in an error.

use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::Connectors;
use bicraft_data::{CellValue, DataType, DateKind, Error, SourceOptions, TableData};
use bicraft_webdata::auth::Secret;
use bicraft_webdata::fake::smartsheet::{
    BIG_ROWS, BIG_SHEET, BUSY_SHEET, EU_PATH, US_PATH, start_smartsheet, throttling,
};
use bicraft_webdata::fake::{FakeHttp, Request, start};
use bicraft_webdata::google_sheets::TokenProvider;
use bicraft_webdata::{Settings, SmartsheetConnector};

/// The fake API's token: a synthetic text, never a real one.
const TOKEN: &str = "synthetic-smartsheet-token";

fn options(srv: &FakeHttp, token: &str) -> SourceOptions {
    let token = token.to_string();
    let provider: TokenProvider = Arc::new(move || Ok(Secret::new(&token)));
    let mut c = Connectors::new();
    c.push(Arc::new(
        SmartsheetConnector::new(
            Settings {
                // short waits: the tests never sleep long
                retry: bicraft_data::retry::Retry {
                    max_retries: 3,
                    max_wait: Duration::from_secs(2),
                    max_total: Duration::from_secs(3),
                    first_backoff: Duration::from_millis(20),
                },
                ..Settings::default()
            },
            &srv.url(US_PATH),
            &srv.url(EU_PATH),
            provider,
        )
        .unwrap(),
    ));
    SourceOptions {
        connectors: c,
        ..SourceOptions::default()
    }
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

/// The query of an item reached by `ids` from the root of region `region`.
fn item(region: &str, ids: &[&str]) -> String {
    let mut m = format!("SmartsheetGlobal.Contents(\"{region}\")");
    for id in ids {
        m = format!("{m}{{[Id=\"{id}\"]}}[Data]");
    }
    m
}

fn names(t: &TableData) -> Vec<String> {
    texts(t, "Name")
}

/// A navigation table's `Name`, `Id` and `Kind` (its `Data` column holds tables).
fn nav(m: &str, opts: &SourceOptions) -> TableData {
    load(
        &format!("Table.SelectColumns({m}, {{\"Name\", \"Id\", \"Kind\"}})"),
        opts,
    )
    .unwrap()
}

fn reads(srv: &FakeHttp, part: &str) -> Vec<Request> {
    srv.seen()
        .into_iter()
        .filter(|r| r.path().contains(part))
        .collect()
}

#[test]
fn the_navigator_lists_workspaces_folders_sheets_and_reports() {
    let srv = start_smartsheet(TOKEN).unwrap();
    let opts = options(&srv, TOKEN);
    let root = nav(&item("US", &[]), &opts);
    // two workspaces share a name: each gets its id; then the sheets and reports folders
    assert_eq!(
        names(&root),
        ["Operations (9001)", "Operations (9002)", "Sheets", "Reports"]
    );
    assert_eq!(
        texts(&root, "Kind"),
        ["Workspace", "Workspace", "Folder", "Folder"]
    );
    assert_eq!(texts(&root, "Id"), ["9001", "9002", "sheets", "reports"]);
    // the workspaces came one a page, through lastKey
    let keys: Vec<Option<String>> = reads(&srv, "/workspaces")
        .iter()
        .map(|r| r.query("lastKey"))
        .collect();
    assert_eq!(keys, [None, Some("1".to_string())]);

    // a workspace's children (two a page): its folder, sheet and report; its dashboard is left out
    let ws = nav(&item("US", &["9001"]), &opts);
    assert_eq!(names(&ws), ["Plans", "Tasks", "Open tasks"]);
    assert_eq!(texts(&ws, "Kind"), ["Folder", "Sheet", "Report"]);
    let folder = nav(&item("US", &["9001", "7001"]), &opts);
    assert_eq!(names(&folder), ["Budget"]);
    // every sheet, across the list's pages, and every report
    let sheets = nav(&item("US", &["sheets"]), &opts);
    assert_eq!(names(&sheets), ["Tasks", "Budget", "Big", "Busy"]);
    let pages: Vec<Option<String>> = srv
        .seen()
        .iter()
        .filter(|r| r.path().ends_with("/sheets"))
        .map(|r| r.query("page"))
        .collect();
    assert_eq!(pages, [Some("1".into()), Some("2".into())]);
    let reports = nav(&item("US", &["reports"]), &opts);
    assert_eq!(names(&reports), ["Open tasks"]);
    assert_eq!(texts(&reports, "Kind"), ["Report"]);
}

#[test]
fn a_sheet_is_read_across_pages_with_typed_columns() {
    let srv = start_smartsheet(TOKEN).unwrap();
    let opts = options(&srv, TOKEN);
    let big = load(&item("US", &["9002", &BIG_SHEET.to_string()]), &opts).unwrap();
    assert_eq!(big.row_count() as u64, BIG_ROWS);
    let n = &big.column("N").unwrap().values;
    assert_eq!(n.last(), Some(&CellValue::Int(BIG_ROWS as i64)));
    let pages: Vec<Option<String>> = reads(&srv, &format!("/sheets/{BIG_SHEET}"))
        .iter()
        .map(|r| r.query("page"))
        .collect();
    assert!(pages.len() > 1, "{pages:?}");
    assert_eq!(pages.first(), Some(&Some("1".to_string())));

    let tasks = load(&item("US", &["9001", "5001"]), &opts).unwrap();
    let col = |name: &str| tasks.column(name).unwrap().values.clone();
    let kind = |name: &str| {
        let i = tasks.columns().iter().position(|c| c.name == name).unwrap();
        tasks.date_kind(i)
    };
    // a date column: 2024-03-01 (serial 45352), a cell without a value null
    assert_eq!(kind("Due"), Some(DateKind::Date));
    assert_eq!(col("Due")[..2], [CellValue::DateTime(45_352.0), CellValue::Null]);
    // the modified date is a date and time with its zone
    assert_eq!(kind("Modified"), Some(DateKind::DateTimeZone));
    assert!(
        matches!(col("Modified")[0], CellValue::DateTime(_)),
        "{:?}",
        col("Modified")
    );
    // a checkbox never ticked reads false
    assert_eq!(tasks.column("Done").unwrap().data_type, DataType::Boolean);
    assert_eq!(
        col("Done"),
        [
            CellValue::Bool(true),
            CellValue::Bool(false),
            CellValue::Bool(false)
        ]
    );
    // a text and number column keeps each value's kind
    let is_number = load(
        &format!(
            "Table.SelectColumns(Table.AddColumn({}, \"N\", each [Estimate] is number), {{\"N\"}})",
            item("US", &["9001", "5001"])
        ),
        &opts,
    )
    .unwrap();
    assert_eq!(
        is_number.column("N").unwrap().values,
        [
            CellValue::Bool(true),
            CellValue::Bool(false),
            CellValue::Bool(false)
        ]
    );
    assert_eq!(tasks.column("Owner").unwrap().data_type, DataType::String);
    assert_eq!(texts(&tasks, "Owner")[0], "ana@example.com");
    // a number in a picklist reads as its display text
    assert_eq!(texts(&tasks, "Status"), ["Green", "2", "Null"]);
    assert_eq!(texts(&tasks, "Row ID"), ["T-1", "T-2", "T-3"]);

    // a report's cells by their virtual column
    let report = load(&item("US", &["reports", "6001"]), &opts).unwrap();
    assert_eq!(texts(&report, "Task"), ["Write plan", "Review", "Ship"]);
    assert_eq!(texts(&report, "Sheet Name"), ["Tasks", "Tasks", "Tasks"]);

    // a row limit stops the pages early
    let first = load(
        &format!(
            "Table.FirstN({}, 3)",
            item("US", &["sheets", &BIG_SHEET.to_string()])
        ),
        &opts,
    )
    .unwrap();
    assert_eq!(first.row_count(), 3);
}

#[test]
fn the_region_names_the_api_root() {
    let srv = start_smartsheet(TOKEN).unwrap();
    let opts = options(&srv, TOKEN);
    load(&item("EU", &["9001", "5001"]), &opts).unwrap();
    let seen = srv.seen();
    assert!(!seen.is_empty());
    assert!(seen.iter().all(|r| r.path().starts_with(EU_PATH)), "{seen:?}");
    let before = seen.len();
    nav(&item("us", &["sheets"]), &opts);
    assert!(srv.seen()[before..].iter().all(|r| r.path().starts_with(US_PATH)));
    for bad in ["AU", "Gov", ""] {
        let r = load(&item(bad, &[]), &opts);
        assert!(r.is_err() && format!("{r:?}").contains("or \\\"EU\\\""), "{r:?}");
    }
    let r = load("SmartsheetGlobal.Query(\"US\", \"a\", \"b\", \"c\")", &opts);
    assert!(
        r.is_err() && format!("{r:?}").contains("SmartsheetGlobal.Query is not supported"),
        "{r:?}"
    );
}

#[test]
fn a_throttled_read_is_retried_then_named() {
    let srv = start(throttling(TOKEN, 2)).unwrap();
    let opts = options(&srv, TOKEN);
    let t = load(&item("US", &["sheets", "5002"]), &opts).unwrap();
    assert_eq!(texts(&t, "Line"), ["Travel"]);
    assert_eq!(reads(&srv, "/sheets/5002").len(), 3, "two 429s, then the page");

    let srv = start_smartsheet(TOKEN).unwrap();
    let opts = options(&srv, TOKEN);
    let r = load(&item("US", &["sheets", &BUSY_SHEET.to_string()]), &opts);
    let e = format!("{r:?}");
    assert!(r.is_err() && e.contains("DataSource.Error"), "{e}");
    assert!(
        e.contains("rate limit") && e.contains("4003") && e.contains("retried"),
        "{e}"
    );
}

#[test]
fn the_token_is_never_in_an_error() {
    let srv = start_smartsheet(TOKEN).unwrap();
    let wrong = "wrong-synthetic-token";
    let r = load(&item("US", &[]), &options(&srv, wrong));
    let e = format!("{r:?}");
    assert!(
        e.contains("refused the access token") && e.contains("1002"),
        "{e}"
    );
    assert!(!e.contains(wrong));
    let r = load(
        &item("US", &["sheets", &BUSY_SHEET.to_string()]),
        &options(&srv, TOKEN),
    );
    assert!(!format!("{r:?}").contains(TOKEN));
    // the token went in the header only, never in a URL
    assert!(
        srv.seen()
            .iter()
            .all(|r| !r.target.contains(TOKEN) && !r.target.contains(wrong))
    );
}
