//! Remote mode against an in-process `bicraft-cli serve` with API tokens: a reader and an editor
//! connect, see the saved report and click on it (their views only); a wrong token is a clear
//! 401; a server restart is survived; a command stopped here stops on the server, alone.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bicraft_auth::tokens::{self, entry_json};
use bicraft_auth::{Access, AuthConfig, Authenticator, Grant};
use bicraft_mcp::http::HTTP_PROTOCOL_VERSION;
use bicraft_mcp::{HttpConfig, HttpServer};
use serde_json::{Value, json};

use super::{Temp, click_hit, harness, ready, value, wait};
use crate::App;
use bicraft_ui::source::Server;

struct Tokens {
    editor: String,
    reader: String,
}

fn config(t: &Tokens) -> HttpConfig {
    let mut c = AuthConfig::default();
    let entries: Vec<Value> = [("ed", &t.editor), ("rd", &t.reader)]
        .iter()
        .map(|(name, token)| entry_json(name, &tokens::hash_token(token).unwrap(), &[], &[]))
        .collect();
    c.add_tokens(tokens::parse(&Value::Array(entries)).unwrap())
        .unwrap();
    for (g, access) in [("token:ed=a", Access::Editor), ("token:rd=a", Access::Reader)] {
        c.acl.grants.push(Grant::parse_text_as(g, access).unwrap());
    }
    HttpConfig {
        auth: Some(Arc::new(Authenticator::new(c).unwrap())),
        keepalive: Duration::from_secs(1),
        ..HttpConfig::default()
    }
}

/// One MCP `run_command` as the editor.
fn run(addr: SocketAddr, token: &str, command: &str, params: Value) -> Value {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
        "name": "run_command", "arguments": {"command": command, "params": params}, "_meta": {
            "io.modelcontextprotocol/protocolVersion": HTTP_PROTOCOL_VERSION,
            "io.modelcontextprotocol/clientCapabilities": {}}}})
    .to_string();
    let req = format!(
        "POST /w/a/mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nAccept: application/json\r\n\
         MCP-Protocol-Version: {HTTP_PROTOCOL_VERSION}\r\nMcp-Method: tools/call\r\nMcp-Name: run_command\r\n\
         Authorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    s.write_all(req.as_bytes()).unwrap();
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    let text = String::from_utf8_lossy(&out).into_owned();
    let body = text.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
    let v: Value = serde_json::from_str(body).unwrap_or_else(|e| panic!("{e}: {text}"));
    assert_eq!(v["result"]["isError"], false, "{command}: {v}");
    v["result"]["structuredContent"].clone()
}

fn start(root: &Path, t: &Tokens, addr: &str) -> HttpServer {
    HttpServer::start(addr.parse().unwrap(), root, config(t)).unwrap()
}

/// The fixture saved in workspace `a`, opened by the editor (what readers read).
fn workspace(name: &str) -> (Temp, super::Shop) {
    let dir = Temp::new(name);
    let ws = dir.path().join("a");
    std::fs::create_dir_all(&ws).unwrap();
    let (_, shop) = super::shop(&ws);
    (dir, shop)
}

fn app_for(addr: SocketAddr, token: &str) -> App {
    let mut app = crate::app("en-US", None).with_sync_render();
    app.open_server(Server {
        url: format!("http://{addr}"),
        workspace: "a".into(),
        token: token.into(),
    });
    app
}

#[test]
fn readers_and_editors_read_and_click_remotely() {
    let t = Tokens {
        editor: tokens::generate().unwrap(),
        reader: tokens::generate().unwrap(),
    };
    let (dir, n) = workspace("remote");
    let server = start(dir.path(), &t, "127.0.0.1:0");
    let addr = server.addr();
    run(addr, &t.editor, "file.open", json!({"path": "shop.pbip"}));

    // a reader: the saved report, their own view
    let mut r = harness(app_for(addr, &t.reader), (1280.0, 800.0));
    wait(&mut r, "the reader's snapshot", ready);
    assert_eq!(r.state().access.as_deref(), Some("reader"));
    assert!(
        r.state().title().starts_with("shop.pbip"),
        "{}",
        r.state().title()
    );
    assert_eq!(value(r.state(), &n.card), 175.0);
    let sent = click_hit(&mut r, &n.slicer, false, |a| {
        a["action"] == "slicer_toggle" && a["value"] == "Toys"
    });
    assert_eq!(sent["visual"], n.slicer.as_str());
    assert_eq!(value(r.state(), &n.card), 5.0);

    // an editor: another view, untouched by the reader's click
    let mut e = harness(app_for(addr, &t.editor), (1280.0, 800.0));
    wait(&mut e, "the editor's snapshot", ready);
    assert_eq!(e.state().access.as_deref(), Some("editor"));
    assert_eq!(value(e.state(), &n.card), 175.0);

    // the editor changes the model over MCP: the editor's window follows (change feed)
    run(
        addr,
        &t.editor,
        "measure.set",
        json!({"name": "Total", "expression": "SUM(Sales[Amount]) * 2"}),
    );
    wait(&mut e, "the editor's live update", |a| {
        value(a, &n.card) == 350.0 && ready(a)
    });
    // readers keep the saved state until it is saved
    r.step();
    assert_eq!(value(r.state(), &n.card), 5.0);

    // a server restart: the views are gone; the window reconnects and opens a new one
    drop(server);
    // meanwhile the window says when the server is asked again
    let deadline = Instant::now() + Duration::from_secs(60);
    let said = |r: &egui_kittest::Harness<'_, App>| {
        r.output().shapes.iter().any(|s| {
            matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text.starts_with("offline, retrying"))
        })
    };
    while !said(&r) {
        assert!(Instant::now() < deadline, "the stopped server is not said");
        std::thread::sleep(Duration::from_millis(20));
        r.step();
    }
    let server = start(dir.path(), &t, &addr.to_string());
    run(addr, &t.editor, "file.open", json!({"path": "shop.pbip"}));
    // the first click after the restart meets the old view: the client replaces it. The window may
    // have met the server before it had its file again, and the click an empty page: then the
    // click is made once the page is back. A click that was sent has its answer
    let games = |a: &Value| a["value"] == "Games";
    let before = r.state().answers;
    r.state_mut().last_action = None;
    while r.state().last_action.is_none() {
        wait(&mut r, "the slicer", |a| {
            a.shown
                .as_ref()
                .and_then(|(_, img)| img.as_ref().ok())
                .is_some_and(|img| img.hits.iter().any(|h| h.visual == n.slicer))
        });
        let pos = super::hit_pos(r.state(), &n.slicer, games);
        super::click(&mut r, pos, false);
    }
    wait(&mut r, "an answer", |a| a.answers > before);
    let sent = r.state().last_action.clone().unwrap();
    assert_eq!(sent["value"], "Games");
    wait(&mut r, "the reader after the restart", |a| {
        value(a, &n.card) == 20.0 && ready(a)
    });
    drop(server);
}

#[test]
fn authentication_failures_are_shown() {
    let t = Tokens {
        editor: tokens::generate().unwrap(),
        reader: tokens::generate().unwrap(),
    };
    let (dir, _) = workspace("remote-auth");
    let server = start(dir.path(), &t, "127.0.0.1:0");
    let addr = server.addr();
    let mut h = harness(app_for(addr, &tokens::generate().unwrap()), (900.0, 600.0));
    wait(&mut h, "the 401", |a| a.error.is_some());
    let err = h.state().error.clone().unwrap();
    assert!(err.contains("401"), "{err}");
    // the token never appears in what the window shows
    assert!(!err.contains("bct_"));
    // an unknown workspace looks missing
    let mut app = crate::app("en-US", None).with_sync_render();
    app.open_server(Server {
        url: format!("http://{addr}"),
        workspace: "nope".into(),
        token: t.reader.clone(),
    });
    let mut h = harness(app, (900.0, 600.0));
    wait(&mut h, "the 404", |a| a.error.is_some());
    assert!(h.state().error.clone().unwrap().contains("404"));
    // a server that is not there
    drop(server);
    let mut h = harness(app_for(addr, &t.reader), (900.0, 600.0));
    wait(&mut h, "the network error", |a| a.error.is_some());
    assert!(h.state().error.clone().unwrap().contains("cannot reach"));
}

/// A server writes the words of its visuals in the language of the window that reads it, and in the new one when
/// that changes.
#[test]
fn a_window_on_a_server_reads_in_its_own_language() {
    let t = Tokens {
        editor: tokens::generate().unwrap(),
        reader: tokens::generate().unwrap(),
    };
    let (dir, _) = workspace("remote-language");
    let server = start(dir.path(), &t, "127.0.0.1:0");
    let addr = server.addr();
    run(addr, &t.editor, "file.open", json!({"path": "shop.pbip"}));
    let mut h = harness(app_for(addr, &t.reader), (900.0, 600.0));
    let words = |a: &App| {
        let snap = &a.loaded.as_ref()?.snap;
        snap.pointer("/ui/language")?.as_str().map(str::to_string)
    };
    for tag in ["fr-FR", "de-DE"] {
        h.state_mut().set_language(tag);
        wait(&mut h, tag, |a| words(a).as_deref() == Some(tag));
    }
}

/// Raising one command's flag closes its connection only: the server stops that preview, and
/// another user's runs on.
#[test]
fn a_stopped_command_stops_on_the_server_alone() {
    // far longer than the test: only a cancel ends it
    let long = json!({"timeout_ms": 600_000, "expression":
        "#table({\"t\"}, {{List.Accumulate(List.Numbers(1, 100000), 0, (s, x) => \
         s + List.Accumulate(List.Numbers(1, 100000), 0, (t, y) => t + y))}})"});
    let t = Tokens {
        editor: tokens::generate().unwrap(),
        reader: tokens::generate().unwrap(),
    };
    let (dir, _) = workspace("remote-stop");
    let server = start(dir.path(), &t, "127.0.0.1:0");
    let addr = server.addr();
    run(addr, &t.editor, "file.open", json!({"path": "shop.pbip"}));
    let ask = |token: &str| {
        let flag = Arc::new(AtomicBool::new(false));
        let (stop, params) = (Arc::clone(&flag), long.clone());
        let client = crate::remote::Client::new(&Server {
            url: format!("http://{addr}"),
            workspace: "a".into(),
            token: token.into(),
        });
        let asked = std::thread::spawn(move || client.command_until("query.preview", &params, &stop));
        (flag, asked)
    };
    let until = |what: &str, line: &str| {
        let started = std::time::Instant::now();
        while !server.metrics_text().lines().any(|l| l == line) {
            assert!(started.elapsed() < Duration::from_secs(60), "never: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let cancelled =
        |n: usize| format!("bicraft_commands_total{{command=\"query.preview\",outcome=\"cancelled\"}} {n}");
    let (reader_stop, reader) = ask(&t.reader);
    // twice: the second one runs beside the reader's only if stopping the first left it running
    for n in 1..=2 {
        let (editor_stop, editor) = ask(&t.editor);
        until("both running", "bicraft_tool_calls_running 2");
        editor_stop.store(true, Ordering::SeqCst);
        assert_eq!(editor.join().unwrap(), Err(bicraft_engine::CANCELLED.to_string()));
        until("only the editor's stopped", &cancelled(n));
        until("the reader's still running", "bicraft_tool_calls_running 1");
    }
    assert!(!reader.is_finished(), "another user's preview was stopped");

    reader_stop.store(true, Ordering::SeqCst);
    assert_eq!(reader.join().unwrap(), Err(bicraft_engine::CANCELLED.to_string()));
    until("the reader's stopped", &cancelled(3));
}

/// Cancel of the DAX query view, in a window connected to a server: the query ends there and the window has
/// its answer, where `dax.cancel` waited behind the query.
#[test]
fn cancel_ends_a_dax_query_that_runs_on_the_server() {
    // far longer than the test: only a cancel ends it
    let long = "EVALUATE ROW(\"x\", SUMX(GENERATESERIES(1, 1000000), VAR a = [Value] RETURN \
                SUMX(GENERATESERIES(1, 1000000), MOD([Value] * a, 7))))";
    let t = Tokens {
        editor: tokens::generate().unwrap(),
        reader: tokens::generate().unwrap(),
    };
    let (dir, _) = workspace("remote-dax-cancel");
    let server = start(dir.path(), &t, "127.0.0.1:0");
    let addr = server.addr();
    run(addr, &t.editor, "file.open", json!({"path": "shop.pbip"}));
    let mut h = harness(app_for(addr, &t.editor), (1280.0, 800.0));
    wait(&mut h, "the snapshot", ready);
    h.state_mut().tab = bicraft_ui::app::Tab::Query;
    wait(&mut h, "a query tab", |a| a.cmd.dax_query.active_tab().is_some());
    let active = h.state().cmd.dax_query.active;
    let counted = |line: &str| server.metrics_text().lines().any(|l| l == line);
    // what the tab asked for as it opened is answered: the next call is the query
    let quiet = std::cell::Cell::new(0);
    wait(&mut h, "a quiet server", |_| {
        let none = counted("bicraft_tool_calls_running 0");
        quiet.set(if none { quiet.get() + 1 } else { 0 });
        quiet.get() > 40
    });
    h.state_mut().cmd.dax_query.tabs[active].text = long.into();
    bicraft_ui::dax_query::run(h.state_mut());
    wait(&mut h, "the query on the server", |_| {
        counted("bicraft_tool_calls_running 1")
    });
    bicraft_ui::dax_query::cancel(h.state_mut());
    wait(&mut h, "the answer", |a| {
        a.cmd.dax_query.active_tab().is_some_and(|t| !t.running)
    });
    let said = h.state().cmd.dax_query.active_tab().unwrap().outcome.clone();
    assert!(
        matches!(&said, Some(bicraft_ui::dax_query::Outcome::Error(e)) if e == "The query was cancelled."),
        "{said:?}"
    );
    wait(&mut h, "the end on the server", |_| {
        counted("bicraft_commands_total{command=\"dax.evaluate\",outcome=\"cancelled\"} 1")
    });
}
