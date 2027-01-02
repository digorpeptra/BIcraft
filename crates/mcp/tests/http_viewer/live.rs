//! Values queried live on a server (G1004): readers' questions follow the age the report allows, a page left open asks its sources
//! again by itself, and neither is an edit.

use std::net::TcpListener;
use std::sync::atomic::{AtomicI64, Ordering};

use super::*;

/// The source keeps its next asker waiting; it does.
const HANGS: i64 = -1;
const HANGING: i64 = -2;

/// A web source of one CSV, and the number it holds; below zero, it answers once there is another.
fn source() -> (SocketAddr, Arc<AtomicI64>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let now = Arc::new(AtomicI64::new(100));
    let held = Arc::clone(&now);
    std::thread::spawn(move || {
        for mut c in listener.incoming().flatten() {
            let _ = c.set_read_timeout(Some(Duration::from_secs(2)));
            let (mut head, mut buf) = (Vec::new(), [0u8; 1024]);
            while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                match c.read(&mut buf) {
                    Ok(n) if n > 0 => head.extend_from_slice(&buf[..n]),
                    _ => break,
                }
            }
            while held.load(Ordering::SeqCst) == HANGS {
                held.store(HANGING, Ordering::SeqCst);
            }
            while held.load(Ordering::SeqCst) == HANGING {
                std::thread::sleep(Duration::from_millis(5));
            }
            let body = format!("Amount\n{}\n", held.load(Ordering::SeqCst));
            let _ = write!(
                c,
                "HTTP/1.1 200 OK\r\nContent-Type: text/csv\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (addr, now)
}

/// The events a page's stream has sent within `wait`, the page having all its data.
fn events(a: SocketAddr, auth: &str, p: &Page, wait: Duration) -> usize {
    for _ in 0..3 {
        state(a, auth, p);
    }
    let mut s = TcpStream::connect(a).unwrap();
    write!(
        s,
        "GET /w/a/view/api/events?v={} HTTP/1.1\r\nHost: 127.0.0.1\r\n{auth}\r\n",
        p.vid
    )
    .unwrap();
    s.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    let (mut out, mut buf) = (Vec::new(), [0u8; 4096]);
    let started = std::time::Instant::now();
    while started.elapsed() < wait {
        if let Ok(n) = s.read(&mut buf) {
            out.extend_from_slice(&buf[..n]);
        }
    }
    String::from_utf8_lossy(&out).matches("event: snapshot").count()
}

/// Makes the report `shop.pbip` of a live table, with a card of its total, and lets the session ask its source.
fn live_report(a: SocketAddr, ed: &str, web: SocketAddr) {
    let query = format!(
        "let S = Csv.Document(Web.Contents(\"http://{web}/\"), [Delimiter=\",\", Encoding=65001]), \
         P = Table.PromoteHeaders(S, [PromoteAllScalars=true]), \
         T = Table.TransformColumnTypes(P, {{{{\"Amount\", Int64.Type}}}}) in T"
    );
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": query}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "int64", "source_column": "Amount"}),
        ),
        (
            "table.set_storage_mode",
            json!({"table": "Sales", "mode": "directQuery"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
        ("page.set_active", json!({"page": "Main"})),
        (
            "visual.add",
            json!({"page": "Main", "visual_type": "card", "x": 0, "y": 0, "width": 100, "height": 100,
                   "fields": [{"role": "Values", "field": "[Total]"}]}),
        ),
    ] {
        run(a, ed, id, p);
    }
    run(a, ed, "file.save_as", json!({"path": "shop.pbip"}));
    run(
        a,
        ed,
        "view.set_direct_query",
        json!({"allow_connectors": ["web"]}),
    );
}

/// The name of the report's one card.
fn card_name(v: &Value) -> String {
    let pages = v["report"]["pages"].as_array().unwrap();
    let cards = pages.iter().flat_map(|p| p["visuals"].as_array().unwrap());
    cards.clone().next().unwrap()["name"]
        .as_str()
        .unwrap()
        .to_string()
}

/// An editor's unsaved change leaves the readers the source's figures: the saved file they then read asks it as the
/// session does, and no more once the session may not.
#[test]
fn a_reader_beside_an_unsaved_edit_keeps_the_live_figures() {
    let dir = workspace("live-beside");
    let t = tokens();
    let (web, now) = source();
    let server = start(
        &dir,
        HttpConfig {
            allow_network: true,
            connect_near: vec![web],
            ..config(&t)
        },
    );
    let (a, ed) = (server.addr(), &t.editor);
    live_report(a, ed, web);
    let (editor, reader) = (bearer(ed), bearer(&t.reader));
    let open = page(a, &reader);
    let shown = card_name(&state(a, &editor, &page(a, &editor)));
    assert_eq!(card(a, &reader, &open, &shown), json!(100));

    run(
        a,
        ed,
        "page.rename",
        json!({"page": "Main", "display_name": "Front"}),
    );
    now.store(200, Ordering::SeqCst);
    assert_eq!(card(a, &reader, &open, &shown), json!(200));
    assert_eq!(measure(a, &t.reader, "Total"), 200.0);

    // what the session is told next is told to the copy: to read its sources again, and how old they may be
    now.store(300, Ordering::SeqCst);
    assert_eq!(measure(a, &t.reader, "Total"), 200.0);
    run(
        a,
        ed,
        "view.set_direct_query",
        json!({"allow_connectors": ["web"], "max_age_seconds": 1}),
    );
    assert_eq!(measure(a, &t.reader, "Total"), 300.0);
    now.store(400, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(1_100));
    assert_eq!(measure(a, &t.reader, "Total"), 400.0);

    run(a, ed, "view.set_direct_query", json!({"allow_connectors": []}));
    let query = json!({"query": "EVALUATE ROW(\"v\", [Total])"});
    let r = call(a, &t.reader, "evaluate_dax_query", query);
    assert!(r.to_string().contains("DirectQuery"), "{r}");
}

#[test]
fn a_page_and_a_question_ask_a_live_source_again() {
    let dir = workspace("live");
    let t = tokens();
    let (web, now) = source();
    let server = start(
        &dir,
        HttpConfig {
            allow_network: true,
            connect_near: vec![web],
            ..config(&t)
        },
    );
    let a = server.addr();
    let ed = &t.editor;
    live_report(a, ed, web);
    let past = || std::thread::sleep(Duration::from_millis(1_100));
    let (editor, reader) = (bearer(ed), bearer(&t.reader));
    let open = page(a, &reader);
    let shown = card_name(&state(a, &editor, &page(a, &editor)));
    assert_eq!(card(a, &reader, &open, &shown), json!(100));
    now.store(200, Ordering::SeqCst);
    past();
    // nothing says how fresh the values must be: they stay
    assert_eq!(measure(a, &t.reader, "Total"), 100.0);
    assert_eq!(events(a, &reader, &open, Duration::from_secs(2)), 1);

    // the oldest the report shows: a reader's question asks again, and so does an editor's
    run(a, ed, "report.live_refresh", json!({"seconds": 1}));
    run(a, ed, "file.save", json!({}));
    assert_eq!(measure(a, &t.reader, "Total"), 200.0);
    let read = run(a, ed, "session.revision", json!({}))["revision"].clone();
    for (value, who) in [(300, &t.reader), (400, ed)] {
        now.store(value, Ordering::SeqCst);
        past();
        assert_eq!(measure(a, who, "Total"), value as f64);
    }
    // (read again, not edited: an editor's change is not refused for it)
    let rename = json!({"command": "page.rename", "params": {"page": "Main", "display_name": "Front"},
                        "expected_revision": read});
    ok(a, ed, "run_command", rename);
    run(a, ed, "report.live_refresh", json!({"seconds": 0}));

    // a page that asks again by itself is told to, and shows what it is then told
    run(
        a,
        ed,
        "report.live_refresh",
        json!({"page": "Front", "seconds": 1}),
    );
    run(a, ed, "file.save", json!({}));
    assert_eq!(card(a, &reader, &open, &shown), json!(400));
    now.store(500, Ordering::SeqCst);
    past();
    // (a question does not look at the interval of a page)
    assert_eq!(measure(a, &t.reader, "Total"), 400.0);
    let told = events(a, &reader, &open, Duration::from_secs(2));
    assert!(told > 1);
    assert_eq!(card(a, &reader, &open, &shown), json!(500));
}

/// An editor's page says how full the workspace is, a reader's does not, and nobody's without a quota.
#[test]
fn an_editors_page_says_how_full_the_workspace_is() {
    let t = tokens();
    for quota in [None, Some(1 << 30)] {
        let dir = workspace("live-storage");
        let server = start(
            &dir,
            HttpConfig {
                workspace_quota: quota,
                ..config(&t)
            },
        );
        let a = server.addr();
        shop(a, &t.editor);
        let storage = |auth: &str| state(a, auth, &page(a, auth))["view"]["storage"].clone();
        let mine = storage(&bearer(&t.editor));
        assert_eq!(mine["quota"].as_u64(), quota, "{mine}");
        assert_eq!(
            mine["used"].as_u64().is_some_and(|n| n > 0),
            quota.is_some(),
            "{mine}"
        );
        assert!(storage(&bearer(&t.reader)).is_null());
    }
}

/// The model is described once for the pages that see the same, and each caller is told what they are alone, whoever came first,
/// filtered or not, and after an edit.
#[test]
fn each_page_is_told_of_the_model_what_it_is_told_alone() {
    let t = tokens();
    let callers = [&t.editor, &t.reader, &t.reader2];
    let mut told: Vec<Vec<Value>> = Vec::new();
    for order in [[0, 1, 2], [2, 1, 0], [1, 0, 2]] {
        let dir = workspace("live-models");
        let server = start(&dir, config(&t));
        let a = server.addr();
        let (slicer, _) = shop(a, &t.editor);
        let mut seen = vec![Value::Null; 6];
        for i in order {
            let auth = bearer(callers[i]);
            let p = page(a, &auth);
            // (the second look has the report's checks)
            state(a, &auth, &p);
            seen[i] = state(a, &auth, &p)["model"].clone();
            let pick = json!({"action": "slicer_toggle", "page": "Main", "visual": slicer, "value": "Toys"});
            interact(a, &auth, &p, &pick);
            assert_eq!(state(a, &auth, &p)["model"], seen[i], "filtered");
        }
        let edit = json!({"name": "Total", "expression": "1 + 1"});
        run(a, &t.editor, "measure.set", edit);
        run(a, &t.editor, "file.save", json!({}));
        for i in order {
            let auth = bearer(callers[i]);
            let p = page(a, &auth);
            seen[i + 3] = state(a, &auth, &p)["model"].clone();
            assert!(seen[i + 3].to_string().contains("1 + 1"));
        }
        // (the time of the rows and the tags of the objects are each server's own)
        for v in &mut seen {
            plain(v);
        }
        told.push(seen);
    }
    assert!(told.iter().all(|s| *s == told[0]));
    assert_eq!(told[0][1], told[0][2]);
}

/// `v` without what differs from one run to another.
fn plain(v: &mut Value) {
    match v {
        Value::Object(o) => {
            o.remove("data_state");
            o.retain(|k, _| !k.contains("tag"));
            o.values_mut().for_each(plain);
        }
        Value::Array(a) => a.iter_mut().for_each(plain),
        _ => {}
    }
}

/// While a report is refreshed, its editors read it as it was, with their unsaved edits, on a page and by a question; then the new rows.
#[test]
fn editors_read_on_while_the_report_is_refreshed() {
    let dir = workspace("live-refresh");
    let t = tokens();
    let (web, now) = source();
    let server = start(
        &dir,
        HttpConfig {
            allow_network: true,
            connect_near: vec![web],
            ..config(&t)
        },
    );
    let a = server.addr();
    let ed = &t.editor;
    let (_, shown) = shop(a, ed);
    let query = format!(
        "let S = Csv.Document(Web.Contents(\"http://{web}/\"), [Delimiter=\",\", Encoding=65001]), \
         P = Table.PromoteHeaders(S, [PromoteAllScalars=true]), \
         T = Table.TransformColumnTypes(P, {{{{\"Amount\", Int64.Type}}}}) in T"
    );
    let table = json!({"name": "Rates", "partition": {"source_type": "m", "expression": query}});
    run(a, ed, "table.add", table);
    let column = json!({"table": "Rates", "name": "Amount", "data_type": "int64", "source_column": "Amount"});
    run(a, ed, "column.add", column);
    run(
        a,
        ed,
        "measure.set",
        json!({"name": "Total", "expression": "SUM(Rates[Amount])"}),
    );
    run(a, ed, "file.save", json!({}));
    let refresh = || {
        let args = json!({"allow_connectors": ["web"]});
        call(a, ed, "refresh_model", args)
    };
    let first = refresh();
    assert_eq!(first["isError"], false, "{first}");
    assert_eq!(measure(a, ed, "Total"), 100.0);
    let unsaved = json!({"name": "Total", "expression": "2 * SUM(Rates[Amount])"});
    run(a, ed, "measure.set", unsaved);
    now.store(HANGS, Ordering::SeqCst);
    std::thread::scope(|sc| {
        let refreshing = sc.spawn(refresh);
        while now.load(Ordering::SeqCst) != HANGING {
            assert!(!refreshing.is_finished(), "the refresh never asked its source");
            std::thread::sleep(Duration::from_millis(5));
        }
        let auth = bearer(ed);
        assert_eq!(measure(a, ed, "Total"), 200.0);
        assert_eq!(card(a, &auth, &page(a, &auth), &shown), json!(200));
        assert!(!refreshing.is_finished());
        now.store(300, Ordering::SeqCst);
        let done = refreshing.join().unwrap();
        assert_eq!(done["isError"], false, "{done}");
    });
    assert_eq!(measure(a, ed, "Total"), 600.0);
}

/// A page without a stream looks at the first word of one (G649): it tells whether the page has the newest state.
#[test]
fn a_look_says_whether_there_is_something_new() {
    let dir = workspace("looks");
    let t = tokens();
    let server = start(&dir, config(&t));
    let a = server.addr();
    shop(a, &t.editor);
    let auth = bearer(&t.editor);
    let p = page(a, &auth);
    // (until its data is there, each look asks for it again)
    let at = || {
        let mut s = TcpStream::connect(a).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        write!(
            s,
            "GET /w/a/view/api/events?v={} HTTP/1.1\r\nHost: 127.0.0.1\r\n{auth}\r\n",
            p.vid
        )
        .unwrap();
        let (mut out, mut buf) = (String::new(), [0u8; 4096]);
        loop {
            let n = s.read(&mut buf).unwrap();
            assert!(n > 0, "the stream ended: {out}");
            out.push_str(&String::from_utf8_lossy(&buf[..n]));
            if let Some(data) = out.split("data: ").nth(1).and_then(|d| d.split_once("\n\n")) {
                let event: Value = serde_json::from_str(data.0).unwrap();
                return event["at"].as_str().map(str::to_string);
            }
        }
    };
    let started = std::time::Instant::now();
    let known = loop {
        state(a, &auth, &p);
        if let Some(at) = at() {
            break at;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "its data never came");
    };
    assert_eq!(at().as_ref(), Some(&known), "nothing changed");
    let twice = json!({"name": "Total", "expression": "2 * SUM(Sales[Amount])"});
    run(a, &t.editor, "measure.set", twice);
    assert_ne!(at(), Some(known));
}
