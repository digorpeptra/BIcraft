//! `MicrosoftGraphCalendar.Contents` (Microsoft Outlook Calendar) through bicraft's M evaluator
//! against the in-process test server `bicraft_webdata::fake::outlook` (loopback only, never
//! Microsoft Graph): Microsoft Entra sign-in required, the calendars Navigator, events read across
//! pages, `HierarchicalNavigation` and `ColumnView`, and throttled answers retried within bounds.

use std::sync::Arc;

use bicraft_data::connect::Connectors;
use bicraft_data::{CellValue, Error, SourceOptions, TableData};
use bicraft_webdata::auth::{Credential, Secret, Store};
use bicraft_webdata::fake::{self, FakeHttp};
use bicraft_webdata::{ODataConnector, Settings};

fn opts(store: &Store, srv: &FakeHttp) -> SourceOptions {
    let mut c = Connectors::new();
    c.push(Arc::new(
        ODataConnector::with_credentials(Settings::default(), Some(store.lookup()))
            .with_graph_root(&srv.url(fake::GRAPH_ROOT))
            .unwrap(),
    ));
    SourceOptions {
        connectors: c,
        ..SourceOptions::default()
    }
}

fn load(store: &Store, srv: &FakeHttp, m: &str) -> Result<TableData, Error> {
    bicraft_data::m::load_m_with(m, &opts(store, srv))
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

fn column(t: &TableData, name: &str) -> Vec<String> {
    t.column(name)
        .map(|c| c.values.iter().map(cell).collect())
        .unwrap_or_default()
}

/// The column names of the table `table` (an M expression) gives.
fn column_names(store: &Store, srv: &FakeHttp, options: &str, table: &str) -> Vec<String> {
    let m = calendar(
        options,
        &format!("Table.FromColumns({{Table.ColumnNames({table})}}, {{\"Column\"}})"),
    );
    column(&load(store, srv, &m).unwrap(), "Column")
}

/// The scalar columns of the events (records and lists cannot be loaded into a table).
fn scalars(table: &str) -> String {
    format!("Table.SelectColumns({table}, {{\"id\", \"subject\", \"isAllDay\"}})")
}

/// A Graph token stored for Graph's URL (the fake's root stands for it).
fn signed_in(srv: &FakeHttp, token: &str) -> Store {
    let store = Store::default();
    store.set(
        &srv.url(fake::GRAPH_ROOT),
        Credential::Bearer {
            token: Secret::new(token),
        },
    );
    store
}

/// `MicrosoftGraphCalendar.Contents(<options>)` then `steps` (`Source` is the call).
fn calendar(options: &str, steps: &str) -> String {
    format!("let Source = MicrosoftGraphCalendar.Contents({options}) in {steps}")
}

/// The events of the calendar named `Calendar`.
const CALENDAR_EVENTS: &str = "Source{[Name=\"Calendar\"]}[Data]";

#[test]
fn outlook_calendar_needs_an_entra_sign_in() {
    let srv = fake::start_outlook().unwrap();
    let store = Store::default();
    let m = calendar("", "Table.RowCount(Source)");
    let e = load(&store, &srv, &m).unwrap_err().to_string();
    assert!(
        e.contains("Microsoft Entra") && e.contains("source.sign_in"),
        "{e}"
    );
    store.set(
        &srv.url(fake::GRAPH_ROOT),
        Credential::Basic {
            user: "u".into(),
            password: Secret::new("not-a-token"),
        },
    );
    let e = load(&store, &srv, &m).unwrap_err().to_string();
    assert!(e.contains("Microsoft Entra") && !e.contains("not-a-token"), "{e}");
    assert!(srv.seen().is_empty());
    // a token Graph refuses is a credentials error that never shows the token
    let store = signed_in(&srv, "wrong-secret-token");
    let e = load(&store, &srv, &m).unwrap_err().to_string();
    assert!(e.contains("401") && e.contains("Access token"), "{e}");
    assert!(!e.contains("wrong-secret-token"), "{e}");
}

#[test]
fn navigator_lists_calendars_and_reads_events_across_pages() {
    let srv = fake::start_outlook().unwrap();
    let store = signed_in(&srv, fake::OUTLOOK_TOKEN);
    // three calendars, two a page
    let listed = load(
        &store,
        &srv,
        &calendar("", "Table.SelectColumns(Source, {\"Name\", \"Kind\"})"),
    )
    .unwrap();
    assert_eq!(column(&listed, "Name"), ["Calendar", "Birthdays", "Holidays"]);
    assert_eq!(column(&listed, "Kind"), ["Table", "Table", "Table"]);

    assert_eq!(
        column_names(&store, &srv, "", CALENDAR_EVENTS),
        bicraft_webdata::outlook::BASIC
    );
    let before = srv.seen().len();
    let t = load(&store, &srv, &calendar("", &scalars(CALENDAR_EVENTS))).unwrap();
    // three events, two a page: two pages, each sent with the selected columns as $select
    assert_eq!(column(&t, "subject"), ["Planning", "Review", "Retrospective"]);
    assert_eq!(column(&t, "isAllDay"), ["false", "false", "false"]);
    let seen = srv.seen();
    let events: Vec<_> = seen
        .iter()
        .skip(before)
        .filter(|r| r.path().ends_with("/events"))
        .collect();
    assert!(events.len() >= 2, "{seen:?}");
    for r in &events {
        // the calendar id is one encoded path segment
        assert!(
            r.path().contains("/me/calendars/AAMk%2Fcal%2B1=/events"),
            "{}",
            r.target
        );
        assert_eq!(
            r.query("$select").as_deref(),
            Some("id,subject,isAllDay"),
            "{}",
            r.target
        );
    }
    for r in &seen {
        assert_eq!(
            r.header("Authorization"),
            Some(format!("Bearer {}", fake::OUTLOOK_TOKEN).as_str())
        );
    }
    // the Navigator: one item per calendar, each query loading that calendar's events
    let o = opts(&store, &srv);
    let items = bicraft_data::m::navigate::outlook_calendar(true, false, &o).unwrap();
    assert_eq!(
        items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(),
        ["Calendar", "Birthdays", "Holidays"]
    );
    assert!(
        items[1].m.contains("MicrosoftGraphCalendar.Contents()"),
        "{}",
        items[1].m
    );
    let birthdays = bicraft_data::m::load_m_with(&scalars(&items[1].m), &o).unwrap();
    assert_eq!(column(&birthdays, "subject"), ["Ada's birthday"]);
    assert_eq!(column(&birthdays, "isAllDay"), ["true"]);
    // an empty calendar is an empty table with the view's columns
    let empty = load(
        &store,
        &srv,
        &calendar("", &scalars("Source{[Name=\"Holidays\"]}[Data]")),
    )
    .unwrap();
    assert_eq!(empty.row_count(), 0);
    assert_eq!(empty.columns().len(), 3);
}

#[test]
fn hierarchical_navigation_and_column_view_change_the_shape() {
    let srv = fake::start_outlook().unwrap();
    let store = signed_in(&srv, fake::OUTLOOK_TOKEN);
    // HierarchicalNavigation = false: the call is the flat events table of every calendar
    let flat = load(
        &store,
        &srv,
        &calendar("[HierarchicalNavigation = false]", &scalars("Source")),
    )
    .unwrap();
    assert_eq!(column(&flat, "id"), ["e1", "e2", "e3", "e4"]);
    assert!(srv.seen().iter().all(|r| !r.path().ends_with("/me/calendars")));

    // ColumnView = "All": every property of Graph's event, typed
    let all = column_names(&store, &srv, "[ColumnView = \"All\"]", CALENDAR_EVENTS);
    assert_eq!(all.len(), bicraft_webdata::outlook::EVENT.len());
    assert!(all.len() > bicraft_webdata::outlook::BASIC.len());
    assert!(all.iter().any(|n| n == "bodyPreview"));
    assert!(
        !column_names(&store, &srv, "", CALENDAR_EVENTS)
            .iter()
            .any(|n| n == "bodyPreview")
    );
    let typed = load(
        &store,
        &srv,
        &calendar(
            "[ColumnView = \"All\", HierarchicalNavigation = null]",
            &format!(
                "let r = {CALENDAR_EVENTS}{{0}} in #table({{\"tz\", \"cats\", \"created\", \"who\", \"reminder\"}}, \
                 {{{{r[start][timeZone], List.Count(r[categories]), Value.Is(r[createdDateTime], type datetimezone), \
                 r[organizer][emailAddress][name], r[reminderMinutesBeforeStart]}}}})"
            ),
        ),
    )
    .unwrap();
    assert_eq!(column(&typed, "tz"), ["UTC"]);
    assert_eq!(column(&typed, "cats"), ["2"]);
    assert_eq!(column(&typed, "created"), ["true"]);
    assert_eq!(column(&typed, "who"), ["Ada"]);
    assert_eq!(column(&typed, "reminder"), ["15"]);

    // options Learn does not list are refused by name, before any request
    let before = srv.seen().len();
    for bad in ["[ColumnView = \"Some\"]", "[Top = 3]", "\"x\""] {
        let e = load(&store, &srv, &calendar(bad, "Source"))
            .unwrap_err()
            .to_string();
        assert!(e.contains("MicrosoftGraphCalendar.Contents"), "{e}");
    }
    assert_eq!(srv.seen().len(), before);
}

#[test]
fn a_row_limit_stops_paging() {
    let srv = fake::start_outlook().unwrap();
    let store = signed_in(&srv, fake::OUTLOOK_TOKEN);
    let t = load(
        &store,
        &srv,
        &calendar(
            "[HierarchicalNavigation = false]",
            &scalars("Table.FirstN(Source, 1)"),
        ),
    )
    .unwrap();
    assert_eq!(column(&t, "id"), ["e1"]);
    let events: Vec<_> = srv
        .seen()
        .into_iter()
        .filter(|r| r.path().ends_with("/me/events"))
        .collect();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].query("$top").as_deref(), Some("1"));
}

#[test]
fn throttled_answers_are_retried_within_bounds() {
    let m = calendar("[HierarchicalNavigation = false]", &scalars("Source"));
    // two 429s with Retry-After: 0, then the answer
    let srv = fake::start(fake::outlook(2, "0")).unwrap();
    let store = signed_in(&srv, fake::OUTLOOK_TOKEN);
    let t = load(&store, &srv, &m).unwrap();
    assert_eq!(t.row_count(), 4);

    // always throttled: the retries stop at the settings' bound and the error says so
    let srv = fake::start(fake::outlook(usize::MAX, "0")).unwrap();
    let store = signed_in(&srv, fake::OUTLOOK_TOKEN);
    let e = load(&store, &srv, &m).unwrap_err().to_string();
    assert!(e.contains("429") && e.contains("retried 5 times"), "{e}");
    assert_eq!(srv.seen().len(), 6);

    // a wait longer than the settings allow is not waited
    let srv = fake::start(fake::outlook(1, "3600")).unwrap();
    let store = signed_in(&srv, fake::OUTLOOK_TOKEN);
    let e = load(&store, &srv, &m).unwrap_err().to_string();
    assert!(e.contains("429") && e.contains("asked to wait 3600 s"), "{e}");
    assert!(!e.contains(fake::OUTLOOK_TOKEN), "{e}");
    assert_eq!(srv.seen().len(), 1);
}
