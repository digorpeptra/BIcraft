//! Tables with an incremental refresh policy on a server, over three simulated years: a PBIP and a PBIX
//! workspace are refreshed by an outside scheduler while the server's own clock is moved on (never the
//! machine's), in a zone eight hours behind UTC with a summer time, in the evening, when the date in
//! UTC is already the next day. The source changes every day; the policy changes in the second year,
//! refreshes are missed for two months, one is cut short, one reads a partition alone. While each refresh
//! runs a reader reads: the state before or the state after, whole. After each, partitions, rows and the requests the
//! source saw are those of a program that only knows the public description
//! (`testsupport/policy_years.rs`).
//!
//! One test in its binary on purpose: the clocks are the process's.

#[path = "../../../testsupport/policy_years.rs"]
mod policy_years;
#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::Duration;

use bicraft_auth::tokens::{self, entry_json};
use bicraft_auth::{Access, AuthConfig, Authenticator, Grant};
use bicraft_engine::{LocalClock, Session, set_local_clock, set_utc_clock};
use bicraft_mcp::http::HTTP_PROTOCOL_VERSION;
use bicraft_mcp::{HttpConfig, HttpServer};
use policy_years::{Day, Dice, Ledger, Policy, Source, a_day};
use serde_json::{Value, json};
use tempdir::TempDir;

const HOUR: i64 = 3_600_000;

fn exec(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

struct Tokens {
    editor: String,
    reader: String,
}

fn start(root: &Path, t: &Tokens, web: SocketAddr) -> HttpServer {
    let mut auth = AuthConfig::default();
    let entries: Vec<Value> = [("ed", &t.editor), ("rd", &t.reader)]
        .iter()
        .map(|(name, token)| entry_json(name, &tokens::hash_token(token).unwrap(), &[], &[]))
        .collect();
    auth.add_tokens(tokens::parse(&Value::Array(entries)).unwrap())
        .unwrap();
    for (g, access) in [("token:ed=a,b", Access::Editor), ("token:rd=a,b", Access::Reader)] {
        auth.acl.grants.push(Grant::parse_text_as(g, access).unwrap());
    }
    let config = HttpConfig {
        auth: Some(Arc::new(Authenticator::new(auth).unwrap())),
        allow_network: true,
        connect_near: vec![web],
        ..HttpConfig::default()
    };
    HttpServer::start("127.0.0.1:0".parse().unwrap(), root, config).unwrap()
}

/// Sends a tool call and gives the open connection.
fn send(addr: SocketAddr, token: &str, ws: &str, tool: &str, args: &Value) -> TcpStream {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
        "name": tool, "arguments": args, "_meta": {
            "io.modelcontextprotocol/protocolVersion": HTTP_PROTOCOL_VERSION,
            "io.modelcontextprotocol/clientCapabilities": {}}}})
    .to_string();
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(90))).unwrap();
    s.write_all(
        format!(
            "POST /w/{ws}/mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\
             Content-Type: application/json\r\nAccept: application/json\r\n\
             MCP-Protocol-Version: {HTTP_PROTOCOL_VERSION}\r\nMcp-Method: tools/call\r\nMcp-Name: {tool}\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )
    .unwrap();
    s
}

/// The tool's result object; `Err` when the server did not answer 200.
fn call(addr: SocketAddr, token: &str, ws: &str, tool: &str, args: Value) -> Result<Value, String> {
    let mut out = String::new();
    let _ = send(addr, token, ws, tool, &args).read_to_string(&mut out);
    let (head, body) = out.split_once("\r\n\r\n").unwrap_or((&out, ""));
    if !head.starts_with("HTTP/1.1 200") {
        return Err(out);
    }
    Ok(serde_json::from_str::<Value>(body).map_err(|e| format!("{e}: {body}"))?["result"].clone())
}

/// Workspace `ws`: `Sales` reads the source between `RangeStart` and `RangeEnd`, saved as `file`.
fn build(ws: &Path, file: &str, source: &Source, p: &Policy) {
    std::fs::create_dir_all(ws).unwrap();
    let mut s = Session::new();
    exec(&mut s, "model.new", json!({"name": "Shop"}));
    for (name, date) in [("RangeStart", "2027, 1, 1"), ("RangeEnd", "2027, 1, 3")] {
        exec(
            &mut s,
            "expression.add",
            json!({"name": name, "expression": format!(
                "#datetime({date}, 0, 0, 0) meta [IsParameterQuery=true, Type=\"DateTime\", IsParameterQueryRequired=true]")}),
        );
    }
    exec(
        &mut s,
        "table.add",
        json!({"name": "Sales", "partition": {"source_type": "m", "expression": source.query()}}),
    );
    for (name, t) in [
        ("Id", "int64"),
        ("Day", "dateTime"),
        ("Amount", "int64"),
        ("Changed", "dateTime"),
    ] {
        exec(
            &mut s,
            "column.add",
            json!({"table": "Sales", "name": name, "data_type": t, "source_column": name}),
        );
    }
    exec(&mut s, "table.set_refresh_policy", p.params());
    let mut save = json!({"path": ws.join(file)});
    if file.ends_with(".pbix") {
        // its rows are read by the first refresh
        save["empty_tables"] = json!(true);
    }
    exec(&mut s, "file.save_as", save);
}

/// The simulated zone: eight hours behind UTC, seven from April to October.
fn offset_at(unix_ms: i64) -> i32 {
    let (_, m, _) = bicraft_locale::calendar::civil_from_days((unix_ms - 8 * HOUR).div_euclid(24 * HOUR));
    if (4..=10).contains(&m) { -420 } else { -480 }
}

/// What a reader sees: the partitions (name, start, end), and the number and sums of the rows.
#[derive(Debug, Clone, PartialEq, Default)]
struct Seen {
    parts: Vec<(String, String, String)>,
    rows: (i64, i64, i64),
}

impl Seen {
    fn of(l: &Ledger) -> Self {
        let rows = l.rows();
        Seen {
            parts: l
                .parts()
                .into_iter()
                .map(|p| (p.name, p.start.text(), p.end.text()))
                .collect(),
            rows: (
                rows.len() as i64,
                rows.iter().map(|r| r.id).sum(),
                rows.iter().map(|r| r.amount).sum(),
            ),
        }
    }
}

fn read(addr: SocketAddr, t: &Tokens, ws: &str) -> Result<Seen, String> {
    let q = "EVALUATE ROW(\"n\", COUNTROWS(Sales) + 0, \"i\", SUM(Sales[Id]) + 0, \"a\", SUM(Sales[Amount]) + 0)\n\
             EVALUATE SELECTCOLUMNS(INFO.PARTITIONS(), \"n\", [Name], \"s\", [RangeStart], \"e\", [RangeEnd])";
    let r = call(addr, &t.reader, ws, "evaluate_dax_query", json!({"query": q}))?;
    if r["isError"] == json!(true) {
        return Err(r.to_string());
    }
    let s = &r["structuredContent"]["results"];
    let row = &s[0]["rows"][0];
    let n = |k: &str| row[k].as_f64().unwrap_or(-1.0) as i64;
    let text = |r: &Value, k: &str| {
        r[k].as_str()
            .unwrap_or_default()
            .chars()
            .take(10)
            .collect::<String>()
    };
    Ok(Seen {
        parts: s[1]["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| (text(r, "[n]"), text(r, "[s]"), text(r, "[e]")))
            .collect(),
        rows: (n("[n]"), n("[i]"), n("[a]")),
    })
}

/// A tool of the editor's; its error as text.
fn edit(addr: SocketAddr, t: &Tokens, ws: &str, tool: &str, args: Value) -> Result<Value, String> {
    let r = call(addr, &t.editor, ws, tool, args)?;
    if r["isError"] == json!(true) {
        return Err(r["structuredContent"]["error"]
            .as_str()
            .unwrap_or_default()
            .to_string());
    }
    Ok(r["structuredContent"].clone())
}

/// One workspace over the three years, refreshed every `step` days or so.
struct Ws {
    id: &'static str,
    file: &'static str,
    first: Policy,
    later: Policy,
    step: u64,
}

fn three_years(server: &HttpServer, t: &Tokens, w: &Ws, source: &Source, clock: &AtomicI64, stamp: i64) {
    let a = server.addr();
    edit(a, t, w.id, "open_file", json!({"path": w.file})).unwrap();
    let mut dice = Dice(77 + w.step);
    let mut ledger = Ledger::default();
    let mut p = w.first;
    let (mut next_id, mut minute, mut wait, mut refreshes, mut during) = (1, 0, 0, 0, 0);
    let mut day = Day(2025, 1, 1);
    // 20:00 local time on that day
    let mut local = stamp;
    while day < Day(2029, 12, 3) {
        minute += 1440;
        a_day(
            &mut source.rows.lock().unwrap(),
            &mut dice,
            day,
            minute,
            &mut next_id,
        );
        let today = day;
        let now = local;
        day = day.next();
        local += 24 * HOUR;
        let missed = today >= Day(2028, 1, 20) && today < Day(2028, 3, 25);
        if today < Day(2026, 12, 1) || missed {
            continue;
        }
        if wait > 0 {
            wait -= 1;
            continue;
        }
        wait = if w.step == 1 { 0 } else { dice.roll(2 * w.step - 1) };
        let utc = [-480, -420]
            .iter()
            .map(|m| now - i64::from(*m) * 60_000)
            .find(|u| u + i64::from(offset_at(*u)) * 60_000 == now)
            .unwrap();
        clock.store(utc, Ordering::SeqCst);
        let at = format!("{}, {}", w.id, today.text());
        let mut args = json!({"allow_connectors": ["web"]});
        if refreshes == 0 {
            // asked for once
            args["apply_refresh_policy"] = json!(true);
        }
        refreshes += 1;
        if p != w.later && today >= Day(2027, 11, 15) {
            p = w.later;
            edit(
                a,
                t,
                w.id,
                "run_command",
                json!({"command": "table.set_refresh_policy", "params": p.params()}),
            )
            .unwrap();
            edit(
                a,
                t,
                w.id,
                "run_command",
                json!({"command": "file.save", "params": {}}),
            )
            .unwrap();
        }
        let rows = source.rows.lock().unwrap().clone();
        let before = Seen::of(&ledger);
        let mut after = ledger.clone();
        let asked = after.refresh(&p, today, &rows);
        if refreshes % 30 == 9 && asked.requests().len() > 1 {
            source.cut_after(Some(1));
            let e = edit(a, t, w.id, "refresh_model", args.clone()).expect_err(&at);
            source.cut_after(None);
            assert!(e.contains("nothing was refreshed"), "{at}: {e}");
            source.taken();
            assert_eq!(
                read(a, t, w.id).unwrap(),
                before,
                "{at}: after a refresh cut short"
            );
        }
        // a reader reads while the refresh runs
        let over = AtomicBool::new(false);
        let (answer, seen) = std::thread::scope(|s| {
            let reader = s.spawn(|| {
                let mut seen = Vec::new();
                while refreshes > 1 && !over.load(Ordering::SeqCst) {
                    seen.push(read(a, t, w.id));
                }
                seen
            });
            let answer = edit(a, t, w.id, "refresh_model", args.clone());
            over.store(true, Ordering::SeqCst);
            (answer, reader.join().unwrap())
        });
        let answer = answer.unwrap_or_else(|e| panic!("{at}: {e}"));
        asked.check_read(&answer, &at);
        assert_eq!(source.taken(), asked.requests(), "{at}: requests\n{answer}");
        let whole = Seen::of(&after);
        for r in seen {
            let r = r.unwrap_or_else(|e| panic!("{at}: {e}"));
            assert!(
                r == before || r == whole,
                "{at}: a reader read {r:?}, neither {before:?} nor {whole:?}"
            );
            during += 1;
        }
        assert_eq!(read(a, t, w.id).unwrap(), whole, "{at}");
        ledger = after;
        if refreshes % 45 == 12 {
            let parts = ledger.parts();
            let one = &parts[parts.len() / 2];
            let v = edit(
                a,
                t,
                w.id,
                "refresh_model",
                json!({"allow_connectors": ["web"], "tables": ["Sales"], "partitions": [one.name]}),
            )
            .unwrap_or_else(|e| panic!("{at}: {e}"));
            let asked = ledger.refresh_one(&p, &one.name, &rows);
            asked.check_read(&v, &at);
            assert_eq!(source.taken(), asked.requests(), "{at}, {} alone: {v}", one.name);
            assert_eq!(
                read(a, t, w.id).unwrap(),
                Seen::of(&ledger),
                "{at}, {} alone",
                one.name
            );
        }
    }
    assert!(
        refreshes > 45 && during > refreshes,
        "{refreshes} refreshes, {during} reads meanwhile"
    );
}

#[test]
fn three_years_of_refreshes_follow_the_policy() {
    let first = bicraft_locale::calendar::days_from_civil(2025, 1, 1) * 24 * HOUR + 20 * HOUR;
    let clock = Arc::new(AtomicI64::new(first));
    let c = Arc::clone(&clock);
    set_utc_clock(Some(Arc::new(move || c.load(Ordering::SeqCst))));
    set_local_clock(LocalClock::Zone(Arc::new(|ms| Some(offset_at(ms)))));
    let dir = TempDir::new("policy-years");
    let policy = |store, refresh, complete, detect| Policy {
        store,
        refresh,
        complete,
        detect,
    };
    let all = [
        Ws {
            id: "a",
            file: "Shop.pbip",
            first: policy((2, 3), (2, 0), true, false),
            later: policy((20, 1), (5, 0), false, true),
            step: 2,
        },
        Ws {
            id: "b",
            file: "Shop.pbix",
            first: policy((5, 2), (1, 1), false, true),
            later: policy((2, 3), (12, 0), false, false),
            step: 12,
        },
    ];
    let t = Tokens {
        editor: tokens::generate().unwrap(),
        reader: tokens::generate().unwrap(),
    };
    for w in &all {
        let source = Source::start();
        build(&dir.path().join(w.id), w.file, &source, &w.first);
        source.taken();
        let server = start(dir.path(), &t, source.addr);
        three_years(&server, &t, w, &source, &clock, first);
    }
}
