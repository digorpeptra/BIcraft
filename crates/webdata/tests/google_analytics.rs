//! GoogleAnalytics.Accounts through bicraft's M evaluator against the in-process Google Analytics
//! API of `bicraft_webdata::fake::google_analytics` (loopback only, synthetic facts): the token it
//! needs, accounts and properties across a page token, a report's typed columns across pages, an
//! exhausted quota retried then reported, date filters and relative date tests folded into the
//! report's dates, and what is refused before any report runs.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_data::connect::Connectors;
use bicraft_data::{CellValue, Error, SourceOptions, TableData};
use bicraft_webdata::auth::Secret;
use bicraft_webdata::fake::google_analytics::{
    ADMIN_PATH, DATA_PATH, QUOTA_PROPERTY, lacking, start_google_analytics, throttling,
};
use bicraft_webdata::fake::{FakeHttp, Request, start};
use bicraft_webdata::google_sheets::TokenProvider;
use bicraft_webdata::{GoogleAnalyticsConnector, Settings};
use serde_json::json;

/// The fake API's token: a synthetic text, never a real one.
const TOKEN: &str = "synthetic-analytics-token";

fn options(srv: &FakeHttp, token: Option<&str>) -> SourceOptions {
    let token = token.map(str::to_string);
    let provider: TokenProvider = Arc::new(move || {
        token
            .as_deref()
            .map(Secret::new)
            .ok_or_else(|| "no Google Analytics access token (test)".to_string())
    });
    let mut c = Connectors::new();
    c.push(Arc::new(
        GoogleAnalyticsConnector::new(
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
            &srv.url(ADMIN_PATH),
            &srv.url(DATA_PATH),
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

/// The steps Desktop's Navigator writes for a property, then `transforms`.
fn property(account: &str, property: &str, transforms: &str) -> String {
    format!(
        "let\n    Source = GoogleAnalytics.Accounts([Implementation=\"2.0\"]),\n    \
         #\"{account}\" = Source{{[Id=\"{account}\"]}}[Data],\n    \
         #\"{property}\" = #\"{account}\"{{[Id=\"{property}\"]}}[Data],\n    \
         #\"Added Items\" = Cube.Transform(#\"{property}\", {{{transforms}}})\nin\n    #\"Added Items\""
    )
}

fn reports(srv: &FakeHttp) -> Vec<Request> {
    srv.seen()
        .into_iter()
        .filter(|r| r.path().ends_with(":runReport"))
        .collect()
}

const DATE_AND_USERS: &str = "{Cube.AddAndExpandDimensionColumn, \"date\", {\"date\"}, {\"Date\"}}, \
     {Cube.AddMeasureColumn, \"Active users\", \"activeUsers\"}";

#[test]
fn a_token_is_needed_and_sent() {
    let srv = start_google_analytics(TOKEN).unwrap();
    let m = property("1001", "2001", DATE_AND_USERS);
    let r = load(&m, &options(&srv, None));
    assert!(
        matches!(&r, Err(Error::Connector(e)) if e.contains("no Google Analytics access token")),
        "{r:?}"
    );
    let r = load(&m, &options(&srv, Some("another-token")));
    assert!(
        matches!(&r, Err(Error::Connector(e)) if e.contains("refused the access token")),
        "{r:?}"
    );
    assert!(!format!("{r:?}").contains("another-token"));
    assert!(reports(&srv).is_empty(), "no report without an accepted token");
    assert!(load(&m, &options(&srv, Some(TOKEN))).is_ok());
}

#[test]
fn accounts_and_properties_are_listed_across_pages() {
    let srv = start_google_analytics(TOKEN).unwrap();
    let opts = options(&srv, Some(TOKEN));
    let t = load(
        "Table.SelectColumns(GoogleAnalytics.Accounts(), {\"Name\", \"Id\", \"Kind\"})",
        &opts,
    )
    .unwrap();
    // two accounts share a display name: each gets its id
    assert_eq!(texts(&t, "Name"), ["Shop (1001)", "Shop (1002)", "Blog"]);
    assert_eq!(texts(&t, "Id"), ["1001", "1002", "1003"]);
    assert_eq!(texts(&t, "Kind"), ["Folder", "Folder", "Folder"]);
    let pages: Vec<Option<String>> = srv
        .seen()
        .iter()
        .filter(|r| r.path().ends_with("accountSummaries"))
        .map(|r| r.query("pageToken"))
        .collect();
    assert_eq!(pages, [None, Some("page-2".to_string())]);
    let t = load(
        "Table.SelectColumns(GoogleAnalytics.Accounts([Implementation=\"2.0\"]){[Id=\"1001\"]}[Data], {\"Name\", \"Id\", \"Kind\"})",
        &opts,
    )
    .unwrap();
    assert_eq!(texts(&t, "Name"), ["Shop - GA4", "Shop - staging"]);
    assert_eq!(texts(&t, "Kind"), ["Cube", "Cube"]);
}

#[test]
fn a_report_has_typed_columns_across_pages() {
    let srv = start_google_analytics(TOKEN).unwrap();
    let opts = options(&srv, Some(TOKEN));
    let t = load(
        &property(
            "1001",
            "2001",
            &format!("{DATE_AND_USERS}, {{Cube.AddMeasureColumn, \"Revenue\", \"purchaseRevenue\"}}"),
        ),
        &opts,
    )
    .unwrap();
    let names: Vec<&str> = t.columns().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Date", "Active users", "Revenue"]);
    assert_eq!(t.row_count(), 6, "six days");
    // 2024-01-01 is OLE day 45292; each day's users are 12 × day + 3 over the synthetic facts
    assert_eq!(t.columns()[0].values[0], CellValue::DateTime(45_292.0));
    assert_eq!(t.columns()[0].values[5], CellValue::DateTime(45_297.0));
    assert_eq!(t.columns()[1].values[0], CellValue::Int(15));
    assert_eq!(t.columns()[1].values[5], CellValue::Int(75));
    assert_eq!(t.columns()[1].data_type, bicraft_data::DataType::Int64);
    // a currency metric is an exact decimal number: 1250 cents a user
    assert_eq!(t.columns()[2].values[0], CellValue::Real(187.5));
    // the fake gives four rows a page: two pages, the second from offset 4
    let offsets: Vec<String> = reports(&srv)
        .iter()
        .map(|r| {
            let body: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
            assert_eq!(body["dimensions"], serde_json::json!([{"name": "date"}]));
            assert_eq!(
                body["metrics"],
                serde_json::json!([{"name": "activeUsers"}, {"name": "purchaseRevenue"}])
            );
            body["offset"].as_str().unwrap().to_string()
        })
        .collect();
    assert_eq!(offsets, ["0", "4"]);
}

#[test]
fn first_rows_fold_into_the_report_limit() {
    let srv = start_google_analytics(TOKEN).unwrap();
    let opts = options(&srv, Some(TOKEN));
    let m = format!("Table.FirstN({}, 2)", property("1001", "2001", DATE_AND_USERS));
    assert_eq!(load(&m, &opts).unwrap().row_count(), 2);
    let r = reports(&srv);
    assert_eq!(r.len(), 1);
    let body: serde_json::Value = serde_json::from_slice(&r[0].body).unwrap();
    assert_eq!(body["limit"], "2");
    // no rows (what a load asks first, for the columns): no report, the metadata's types
    let m = format!("Table.FirstN({}, 0)", property("1001", "2001", DATE_AND_USERS));
    let t = load(&m, &opts).unwrap();
    assert_eq!(t.row_count(), 0);
    assert_eq!(t.columns()[0].data_type, bicraft_data::DataType::DateTime);
    assert_eq!(t.columns()[1].data_type, bicraft_data::DataType::Int64);
    assert_eq!(reports(&srv).len(), 1, "no second report");
}

#[test]
fn an_exhausted_quota_is_a_data_source_error() {
    let srv = start_google_analytics(TOKEN).unwrap();
    let opts = options(&srv, Some(TOKEN));
    let m = property("1002", QUOTA_PROPERTY, DATE_AND_USERS);
    let r = load(&m, &opts);
    assert!(
        matches!(&r, Err(Error::Evaluation { reason, message }) if reason == "DataSource.Error" && message.contains("quota")),
        "{r:?}"
    );
    // catchable, as Desktop's DataSource.Error is
    let caught = load(
        &format!("#table({{\"n\"}}, {{{{try Table.RowCount({m}) otherwise -1}}}})"),
        &opts,
    )
    .unwrap();
    assert_eq!(caught.columns()[0].values, vec![CellValue::Int(-1)]);
}

#[test]
fn what_cannot_run_is_refused_before_a_report() {
    let srv = start_google_analytics(TOKEN).unwrap();
    let opts = options(&srv, Some(TOKEN));
    // Universal Analytics is retired
    let r = load("GoogleAnalytics.Accounts([Implementation=\"1.0\"])", &opts);
    assert!(
        matches!(&r, Err(Error::UnsupportedSource(m)) if m.contains("Universal Analytics")),
        "{r:?}"
    );
    assert!(srv.seen().is_empty(), "refused before any request");
    // a name the property's metadata does not list
    let r = load(
        &property(
            "1001",
            "2001",
            "{Cube.AddAndExpandDimensionColumn, \"ga:date\", {\"ga:date\"}}",
        ),
        &opts,
    );
    assert!(
        matches!(&r, Err(Error::Evaluation { reason, message }) if reason == "DataSource.Error" && message.contains("ga:date")),
        "{r:?}"
    );
    // a cube function that would need the facts
    let r = load(
        "Cube.Dimensions(GoogleAnalytics.Accounts(){[Id=\"1001\"]}[Data]{[Id=\"2001\"]}[Data])",
        &opts,
    );
    assert!(matches!(&r, Err(Error::UnsupportedSource(_))), "{r:?}");
    assert!(reports(&srv).is_empty(), "no report ran");
}

/// The `dateRanges` of the reports `srv` received.
fn report_dates(srv: &FakeHttp) -> Vec<(String, String)> {
    reports(srv)
        .iter()
        .map(|r| {
            let body: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
            let range = &body["dateRanges"][0];
            (
                range["startDate"].as_str().unwrap().to_string(),
                range["endDate"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[test]
fn an_exhausted_quota_is_retried_within_bounds() {
    let m = property("1001", "2001", DATE_AND_USERS);
    // two refusals naming their wait: waited at least that long, then the report (two pages)
    let srv = start(throttling(TOKEN, 2, Some("0.4s"))).unwrap();
    let started = Instant::now();
    assert_eq!(load(&m, &options(&srv, Some(TOKEN))).unwrap().row_count(), 6);
    assert!(started.elapsed() >= Duration::from_millis(800));
    assert_eq!(reports(&srv).len(), 4);
    // no wait named: a backoff, then the report
    let srv = start(throttling(TOKEN, 1, None)).unwrap();
    assert_eq!(load(&m, &options(&srv, Some(TOKEN))).unwrap().row_count(), 6);
    // always refused: the bound reached, the catchable error says so
    let srv = start(throttling(TOKEN, usize::MAX, Some("0.01s"))).unwrap();
    let r = load(&m, &options(&srv, Some(TOKEN)));
    assert!(
        matches!(&r, Err(Error::Evaluation { reason, message }) if reason == "DataSource.Error" && message.contains("quota") && message.contains("retried 3 times")),
        "{r:?}"
    );
    assert_eq!(reports(&srv).len(), 4);
    // a wait longer than the bound: the error at once, naming it
    let srv = start(throttling(TOKEN, usize::MAX, Some("60s"))).unwrap();
    let r = load(&m, &options(&srv, Some(TOKEN)));
    assert!(
        matches!(&r, Err(Error::Evaluation { message, .. }) if message.contains("wait 60 s")),
        "{r:?}"
    );
    assert_eq!(reports(&srv).len(), 1);
}

#[test]
fn date_filters_fold_into_the_report_dates() {
    let srv = start_google_analytics(TOKEN).unwrap();
    let opts = options(&srv, Some(TOKEN));
    let view = property("1001", "2001", DATE_AND_USERS);
    let mut seen = 0;
    let mut run = |filter: &str| {
        let t = load(&format!("Table.SelectRows({view}, each {filter})"), &opts).unwrap();
        let dates = report_dates(&srv);
        let new = dates[seen..].to_vec();
        seen = dates.len();
        (t, new)
    };
    // between: the report covers those days only; the strict end is dropped from the rows
    let (t, dates) = run("[Date] >= #date(2024, 1, 3) and [Date] < #date(2024, 1, 5)");
    assert_eq!(t.row_count(), 2);
    assert_eq!(t.columns()[0].values[0], CellValue::DateTime(45_294.0));
    assert_eq!(dates, [("2024-01-03".to_string(), "2024-01-05".to_string())]);
    // one day
    let (t, dates) = run("[Date] = #date(2024, 1, 2)");
    assert_eq!(t.row_count(), 1);
    assert_eq!(dates, [("2024-01-02".to_string(), "2024-01-02".to_string())]);
    // on or after, and a list of days
    let (t, dates) = run("[Date] > #date(2024, 1, 4)");
    assert_eq!(t.row_count(), 2);
    assert_eq!(dates[0].1, "today");
    let (t, dates) = run("List.Contains({#date(2024, 1, 2), #date(2024, 1, 6)}, [Date])");
    assert_eq!(t.row_count(), 2);
    // five days: two pages of the same range
    assert!(
        !dates.is_empty()
            && dates
                .iter()
                .all(|d| *d == ("2024-01-02".to_string(), "2024-01-06".to_string()))
    );
    // a filter that does not fold: the whole range, filtered over the rows
    let (t, dates) = run("Date.Day([Date]) = 2");
    assert_eq!(t.row_count(), 1);
    assert_eq!(dates[0], ("2015-08-14".to_string(), "today".to_string()));
    // no day can match: no report
    let (t, dates) = run("[Date] > #date(2024, 1, 5) and [Date] < #date(2024, 1, 2)");
    assert_eq!(t.row_count(), 0);
    assert!(dates.is_empty(), "{dates:?}");
    // the first rows are taken after the filter
    let m = format!("Table.FirstN(Table.SelectRows({view}, each [Date] >= #date(2024, 1, 4)), 2)");
    let t = load(&m, &opts).unwrap();
    assert_eq!(t.row_count(), 2);
    assert_eq!(t.columns()[0].values[0], CellValue::DateTime(45_295.0));
}

#[test]
fn relative_date_tests_fold_into_the_report_dates() {
    // a fixed clock: 2024-01-04 23:30 UTC (serial day 45 295), 00:30 on 2024-01-05 at UTC+1
    let clocked = |srv: &FakeHttp| SourceOptions {
        clock_utc_ms: Some(45_295 * 86_400_000 + (23 * 60 + 30) * 60_000),
        clock_local_offset_minutes: Some(60),
        ..options(srv, Some(TOKEN))
    };
    let view = property("1001", "2001", DATE_AND_USERS);
    let rows = |t: &TableData| -> Vec<Vec<CellValue>> {
        (0..t.row_count())
            .map(|i| t.columns().iter().map(|c| c.values[i].clone()).collect())
            .collect()
    };
    // each filter on servers of its own: an evaluation keeps the rows it read
    let run = |filter: &str| {
        let srv = start_google_analytics(TOKEN).unwrap();
        let t = load(
            &format!("Table.SelectRows({view}, each {filter})"),
            &clocked(&srv),
        )
        .unwrap();
        // each range once (a report of more than four rows reads two pages of it)
        let mut dates = report_dates(&srv);
        dates.dedup();
        // the same filter over the rows read whole, in the evaluator
        let whole = start_google_analytics(TOKEN).unwrap();
        let local = load(
            &format!("Table.SelectRows(Table.Buffer({view}), each {filter})"),
            &clocked(&whole),
        )
        .unwrap();
        assert_eq!(rows(&t), rows(&local), "{filter}");
        (t.row_count(), dates)
    };
    let range = |a: &str, b: &str| vec![(a.to_string(), b.to_string()); 1];
    // the days before today (local: 5 January), today, the next day
    assert_eq!(
        run("Date.IsInPreviousNDays([Date], 2)"),
        (2, range("2024-01-03", "2024-01-04"))
    );
    assert_eq!(
        run("Date.IsInCurrentDay([Date])"),
        (1, range("2024-01-05", "2024-01-05"))
    );
    assert_eq!(
        run("Date.IsInNextNDays([Date], 1)"),
        (1, range("2024-01-06", "2024-01-06"))
    );
    // the year to date; the week from the culture's first day (Sunday), whole
    assert_eq!(
        run("Date.IsInYearToDate([Date])"),
        (5, range("2024-01-01", "2024-01-05"))
    );
    assert_eq!(
        run("Date.IsInCurrentWeek([Date])"),
        (6, range("2023-12-31", "2024-01-06"))
    );
    // with a comparison: both narrow the report
    assert_eq!(
        run("Date.IsInCurrentMonth([Date]) and [Date] < #date(2024, 1, 3)"),
        (2, range("2024-01-01", "2024-01-03"))
    );
    // no day: no report
    assert_eq!(run("Date.IsInPreviousNDays([Date], 0)"), (0, vec![]));
    // `not` and `or` do not fold: the whole range, filtered over the rows
    let whole = range("2015-08-14", "today");
    assert_eq!(run("not Date.IsInCurrentDay([Date])"), (5, whole.clone()));
    assert_eq!(
        run("Date.IsInPreviousDay([Date]) or Date.IsInNextDay([Date])"),
        (2, whole)
    );
}

/// What a report gathers under `(other)`, samples, leaves out, shortens or restricts is told with its rows, once for
/// all its pages; a whole report tells nothing.
#[test]
fn what_a_report_lacks_is_told() {
    use bicraft_data::connect::{Connector, CubeColumn, CubeQuery};
    let by_day = CubeColumn::Dimension {
        name: "Date".into(),
        dimension: "date".into(),
        attribute: "date".into(),
    };
    let q = CubeQuery {
        table: vec!["Blog".into(), "Blog".into()],
        columns: vec![by_day],
        ..CubeQuery::default()
    };
    let told = |said: serde_json::Value| {
        let srv = start(lacking(TOKEN, said)).unwrap();
        let provider: TokenProvider = Arc::new(|| Ok(Secret::new(TOKEN)));
        let c = GoogleAnalyticsConnector::new(
            Settings::default(),
            &srv.url(ADMIN_PATH),
            &srv.url(DATA_PATH),
            provider,
        );
        let mut source = c.unwrap().open("GoogleAnalytics.Accounts", &[]).unwrap();
        // six days, four rows a page
        assert_eq!(source.fetch_cube(&q, 100).unwrap().rows.len(), 6);
        source.cut()
    };
    assert!(
        told(json!({"dataLossFromOtherRow": false, "samplingMetadatas": [], "subjectToThresholding": false}))
            .is_empty()
    );
    for (said, want) in [
        (json!({"dataLossFromOtherRow": true}), "under `(other)`"),
        (
            json!({"samplingMetadatas": [{"samplesReadCount": "250", "samplingSpaceSize": "1000"}]}),
            "a sample, 250 of 1000 events",
        ),
        (json!({"samplingMetadatas": [{}]}), "a sample of its events"),
        (
            json!({"subjectToThresholding": true}),
            "the rows of too few users",
        ),
        (
            json!({"dataTruncationReasons": [{"dataTruncationType": "T", "dataTruncationMessage": "nothing before May"}]}),
            "every day of the report of property 2004: nothing before May",
        ),
        (
            json!({"schemaRestrictionResponse": {"activeMetricRestrictions": [{"metricName": "purchaseRevenue"}]}}),
            "the metric `purchaseRevenue`",
        ),
    ] {
        let got = told(said);
        assert!(matches!(&got[..], [one] if one.contains(want)), "{want}: {got:?}");
    }
    let both = told(json!({"dataLossFromOtherRow": true, "subjectToThresholding": true}));
    assert_eq!(both.len(), 2, "{both:?}");
}
