//! A synthetic Smartsheet REST API 2.0 for tests (feature `fake-server`): workspaces, their
//! children, the sheet and report lists, sheets and a report, written from Smartsheet's public API
//! reference over data made up here.
//! Role: serve connector (test)
//!
//! The same data answers under two roots, [`US_PATH`] and [`EU_PATH`], so a test sees which region
//! a call used. Every request must carry `Authorization: Bearer <token>` (else `401`, `errorCode`
//! 1002). Lists page whatever size is asked: the workspaces one a page (`lastKey`), a workspace's
//! children two a page, the sheet and report lists two a page (`totalPages`). Sheets honour
//! `page` and `pageSize`; [`BIG_SHEET`] has [`BIG_ROWS`] rows, so it takes several pages. Sheet
//! [`BUSY_SHEET`] always answers `429` (`errorCode` 4003); [`throttling`] answers the first sheet
//! reads so.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

use super::{Handler, Reply, Request};

/// The US root of the fake, on its server.
pub const US_PATH: &str = "/us/2.0/";
/// The EU root of the fake, on its server.
pub const EU_PATH: &str = "/eu/2.0/";
/// A sheet of every column type.
pub const TASKS_SHEET: u64 = 5001;
/// A sheet in a folder of a workspace.
pub const BUDGET_SHEET: u64 = 5002;
/// A sheet of [`BIG_ROWS`] rows.
pub const BIG_SHEET: u64 = 5003;
/// A sheet that always answers the rate limit.
pub const BUSY_SHEET: u64 = 5004;
/// The rows of [`BIG_SHEET`].
pub const BIG_ROWS: u64 = 2345;
/// A report over [`TASKS_SHEET`].
pub const OPEN_TASKS_REPORT: u64 = 6001;

/// The API's JSON error.
pub fn error(status: u16, code: u64, message: &str) -> Reply {
    Reply::new(
        status,
        "application/json;charset=UTF-8",
        json!({"errorCode": code, "message": message, "refId": "synthetic-ref"}).to_string(),
    )
}

/// (resource type, id, name) of a workspace's or folder's children.
type Child = (&'static str, u64, &'static str);

/// The workspaces: (id, name, children). Two share a name.
const WORKSPACES: &[(u64, &str, &[Child])] = &[
    (
        9001,
        "Operations",
        &[
            ("folder", 7001, "Plans"),
            ("sheet", TASKS_SHEET, "Tasks"),
            ("report", OPEN_TASKS_REPORT, "Open tasks"),
            ("sight", 8001, "Dashboard"),
        ],
    ),
    (9002, "Operations", &[("sheet", BIG_SHEET, "Big")]),
];

/// The folders: (id, children).
const FOLDERS: &[(u64, &[Child])] = &[(7001, &[("sheet", BUDGET_SHEET, "Budget")])];

/// Every sheet, as `GET /sheets` lists them.
const SHEETS: &[(u64, &str)] = &[
    (TASKS_SHEET, "Tasks"),
    (BUDGET_SHEET, "Budget"),
    (BIG_SHEET, "Big"),
    (BUSY_SHEET, "Busy"),
];

/// The columns of the tasks sheet: (id, title, type, system type).
const TASK_COLUMNS: &[(u64, &str, &str, Option<&str>)] = &[
    (101, "Task", "TEXT_NUMBER", None),
    (102, "Estimate", "TEXT_NUMBER", None),
    (103, "Due", "DATE", None),
    (104, "Done", "CHECKBOX", None),
    (105, "Owner", "CONTACT_LIST", None),
    (106, "Status", "PICKLIST", None),
    (107, "Effort", "DURATION", None),
    (108, "Modified", "DATETIME", Some("MODIFIED_DATE")),
    (109, "Row ID", "TEXT_NUMBER", Some("AUTO_NUMBER")),
];

/// The cells of the tasks sheet's rows, by column (a missing value: no cell value).
fn task_rows() -> Vec<Vec<Value>> {
    vec![
        vec![
            json!({"columnId": 101, "value": "Write plan", "displayValue": "Write plan"}),
            json!({"columnId": 102, "value": 3.5, "displayValue": "3.5"}),
            json!({"columnId": 103, "value": "2024-03-01"}),
            json!({"columnId": 104, "value": true}),
            json!({"columnId": 105, "value": "ana@example.com", "displayValue": "Ana"}),
            json!({"columnId": 106, "value": "Green", "displayValue": "Green"}),
            json!({"columnId": 107, "value": "2d", "displayValue": "2d"}),
            json!({"columnId": 108, "value": "2024-03-02T10:30:00Z"}),
            json!({"columnId": 109, "value": "T-1", "displayValue": "T-1"}),
        ],
        vec![
            json!({"columnId": 101, "value": "Review", "displayValue": "Review"}),
            json!({"columnId": 102, "value": "n/a", "displayValue": "n/a"}),
            json!({"columnId": 103}),
            json!({"columnId": 104}),
            json!({"columnId": 106, "value": 2, "displayValue": "2"}),
            json!({"columnId": 108, "value": "2024-03-04T08:00:00Z"}),
            json!({"columnId": 109, "value": "T-2", "displayValue": "T-2"}),
        ],
        vec![
            json!({"columnId": 101, "value": "Ship", "displayValue": "Ship"}),
            json!({"columnId": 104, "value": false}),
            json!({"columnId": 108, "value": "2024-03-05T16:45:00Z"}),
            json!({"columnId": 109, "value": "T-3", "displayValue": "T-3"}),
        ],
    ]
}

fn int(r: &Request, name: &str) -> Option<u64> {
    r.query(name).and_then(|v| v.parse().ok())
}

/// A sheet's page (`page`, `pageSize`, 100 by default).
fn sheet(id: u64, r: &Request) -> Reply {
    let (columns, rows): (Vec<Value>, Vec<Vec<Value>>) = match id {
        TASKS_SHEET => (
            TASK_COLUMNS
                .iter()
                .enumerate()
                .map(|(i, (id, title, ty, system))| {
                    let mut c = json!({"id": id, "index": i, "title": title, "type": ty});
                    if i == 0 {
                        c["primary"] = json!(true);
                    }
                    if let Some(s) = system {
                        c["systemColumnType"] = json!(s);
                    }
                    c
                })
                .collect(),
            task_rows(),
        ),
        BUDGET_SHEET => (
            vec![json!({"id": 201, "index": 0, "title": "Line", "type": "TEXT_NUMBER", "primary": true})],
            vec![vec![json!({"columnId": 201, "value": "Travel"})]],
        ),
        BIG_SHEET => (
            vec![
                json!({"id": 301, "index": 0, "title": "N", "type": "TEXT_NUMBER", "primary": true}),
                json!({"id": 302, "index": 1, "title": "Day", "type": "DATE"}),
            ],
            (0..BIG_ROWS)
                .map(|n| {
                    vec![
                        json!({"columnId": 301, "value": n + 1}),
                        json!({"columnId": 302, "value": format!("2024-01-{:02}", n % 28 + 1)}),
                    ]
                })
                .collect(),
        ),
        _ => return error(404, 1006, "Not Found."),
    };
    let size = int(r, "pageSize").unwrap_or(100).max(1);
    let page = int(r, "page").unwrap_or(1).max(1);
    let total = rows.len();
    let skip = usize::try_from((page - 1).saturating_mul(size)).unwrap_or(usize::MAX);
    let take = usize::try_from(size).unwrap_or(usize::MAX);
    let rows: Vec<Value> = rows
        .into_iter()
        .enumerate()
        .skip(skip)
        .take(take)
        .map(|(i, cells)| json!({"id": 100_000 + i, "rowNumber": i + 1, "cells": cells}))
        .collect();
    Reply::json(
        json!({"id": id, "name": "sheet", "totalRowCount": total, "columns": columns, "rows": rows})
            .to_string(),
    )
}

/// The report over the tasks sheet: its `Task` and `Done` columns and a `Sheet Name` column.
fn report() -> Reply {
    let columns = json!([
        {"virtualId": 1, "index": 0, "title": "Sheet Name", "type": "TEXT_NUMBER", "sheetNameColumn": true},
        {"virtualId": 2, "index": 1, "title": "Task", "type": "TEXT_NUMBER", "primary": true},
        {"virtualId": 3, "index": 2, "title": "Done", "type": "CHECKBOX"},
    ]);
    let rows: Vec<Value> = task_rows()
        .iter()
        .enumerate()
        .map(|(i, cells)| {
            let value = |col: u64| {
                cells
                    .iter()
                    .find(|c| c["columnId"] == json!(col))
                    .and_then(|c| c.get("value"))
                    .cloned()
            };
            let mut out = vec![json!({"virtualColumnId": 1, "value": "Tasks"})];
            for (virtual_id, col) in [(2, 101), (3, 104)] {
                let mut c = json!({"virtualColumnId": virtual_id, "columnId": col});
                if let Some(v) = value(col) {
                    c["value"] = v;
                }
                out.push(c);
            }
            json!({"id": 100_000 + i, "sheetId": TASKS_SHEET, "rowNumber": i + 1, "cells": out})
        })
        .collect();
    Reply::json(
        json!({"id": OPEN_TASKS_REPORT, "name": "Open tasks", "totalRowCount": rows.len(), "columns": columns, "rows": rows})
            .to_string(),
    )
}

/// A `page`/`pageSize` list, two items a page whatever size is asked.
fn page_list(items: &[(u64, &str)], r: &Request) -> Reply {
    let page = int(r, "page").unwrap_or(1).max(1);
    let pages = items.len().div_ceil(2);
    let data: Vec<Value> = items
        .iter()
        .skip(usize::try_from((page - 1) * 2).unwrap_or(usize::MAX))
        .take(2)
        .map(|(id, name)| json!({"id": id, "name": name, "accessLevel": "OWNER", "permalink": "https://example.com/x"}))
        .collect();
    Reply::json(
        json!({"pageNumber": page, "pageSize": 2, "totalPages": pages, "totalCount": items.len(), "data": data})
            .to_string(),
    )
}

/// A `maxItems`/`lastKey` list, `per` items a page (`lastKey` is the next item's index).
fn key_list(items: Vec<Value>, per: usize, r: &Request) -> Reply {
    let from: usize = r.query("lastKey").and_then(|k| k.parse().ok()).unwrap_or(0);
    let data: Vec<Value> = items.iter().skip(from).take(per).cloned().collect();
    let mut out = json!({"data": data});
    if from + per < items.len() {
        out["lastKey"] = json!((from + per).to_string());
    }
    Reply::json(out.to_string())
}

fn children(list: &[Child]) -> Vec<Value> {
    list.iter()
        .map(|(kind, id, name)| json!({"id": id, "name": name, "resourceType": kind}))
        .collect()
}

/// The fake's handler: requests must carry `Authorization: Bearer <token>`.
pub fn handler(token: &str) -> Handler {
    let bearer = format!("Bearer {token}");
    Arc::new(move |r: &Request, _: &str| {
        if r.header("authorization") != Some(bearer.as_str()) {
            return error(401, 1002, "Your Access Token is invalid.");
        }
        let path = r.path();
        let Some(rest) = path.strip_prefix(US_PATH).or_else(|| path.strip_prefix(EU_PATH)) else {
            return error(404, 1006, "Not Found.");
        };
        if r.method != "GET" {
            return error(405, 1000, "Method not supported.");
        }
        let parts: Vec<&str> = rest.split('/').collect();
        let num = |s: &str| s.parse::<u64>().ok();
        match parts.as_slice() {
            ["workspaces"] => key_list(
                WORKSPACES
                    .iter()
                    .map(|(id, name, _)| json!({"id": id, "name": name, "accessLevel": "OWNER"}))
                    .collect(),
                1,
                r,
            ),
            ["workspaces", id, "children"] => match WORKSPACES.iter().find(|(w, _, _)| Some(*w) == num(id)) {
                Some((_, _, c)) => key_list(children(c), 2, r),
                None => error(404, 1006, "Not Found."),
            },
            ["folders", id, "children"] => match FOLDERS.iter().find(|(f, _)| Some(*f) == num(id)) {
                Some((_, c)) => key_list(children(c), 2, r),
                None => error(404, 1006, "Not Found."),
            },
            ["sheets"] => page_list(SHEETS, r),
            ["reports"] => page_list(&[(OPEN_TASKS_REPORT, "Open tasks")], r),
            ["sheets", id] if num(id) == Some(BUSY_SHEET) => error(429, 4003, "Rate limit exceeded."),
            ["sheets", id] => match num(id) {
                Some(id) => sheet(id, r),
                None => error(404, 1006, "Not Found."),
            },
            ["reports", id] if num(id) == Some(OPEN_TASKS_REPORT) => report(),
            _ => error(404, 1006, "Not Found."),
        }
    })
}

/// [`handler`], whose first `times` sheet reads answer the rate limit (`429`, `errorCode` 4003).
pub fn throttling(token: &str, times: usize) -> Handler {
    let inner = handler(token);
    let count = AtomicUsize::new(0);
    Arc::new(move |r: &Request, base: &str| {
        let sheet_read = r.path().contains("/sheets/");
        if sheet_read && count.fetch_add(1, Ordering::SeqCst) < times {
            return error(429, 4003, "Rate limit exceeded.");
        }
        inner(r, base)
    })
}

/// A server running [`handler`]; its API roots are `url(US_PATH)` and `url(EU_PATH)`.
pub fn start_smartsheet(token: &str) -> std::io::Result<super::FakeHttp> {
    super::start(handler(token))
}
