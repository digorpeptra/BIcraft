//! What meets a session on its way out, or one whose file is being opened again: who opens the file of a view that
//! goes, an edit its view is made room for, a question an upload overtakes, a save of a file that is no more.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{HTTP_PROTOCOL_VERSION, HttpConfig, HttpServer, IdleClock, viewer};
use crate::tempdir::TempDir;

const MODEL: &str = include_str!("../../../engine/tests/table_functions/model.bim");

struct Served {
    dir: TempDir,
    server: HttpServer,
    clock: IdleClock,
}

impl Served {
    fn new(name: &str) -> Self {
        let dir = TempDir::new(name);
        let root = dir.join("root");
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::write(root.join("a/one.bim"), MODEL).unwrap();
        let clock = IdleClock::default();
        let config = HttpConfig {
            recovery_dir: Some(dir.join("recovery")),
            view_idle: Duration::from_secs(60),
            idle_timeout: Some(Duration::from_secs(600)),
            idle_clock: Some(clock.clone()),
            ..HttpConfig::default()
        };
        let server = HttpServer::start("127.0.0.1:0".parse().unwrap(), &root, config).unwrap();
        Self { dir, server, clock }
    }

    fn file(&self) -> PathBuf {
        self.dir.join("root/a/one.bim")
    }

    fn request(&self, method: &str, path: &str, headers: &str, body: &str) -> (u16, String) {
        let mut s = TcpStream::connect(self.server.addr()).unwrap();
        write!(
            s,
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n{headers}Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        let status = out.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
        let body = out.split_once("\r\n\r\n").map(|(_, b)| b.to_string());
        (status, body.unwrap_or_default())
    }

    /// Opens the file in a view: its id and token.
    fn view(&self) -> (String, String) {
        let json_type = "Content-Type: application/json\r\n";
        let (status, text) = self.request(
            "POST",
            "/w/a/view/api/session",
            json_type,
            r#"{"file": "one.bim"}"#,
        );
        assert_eq!(status, 200, "{text}");
        let v: Value = serde_json::from_str(&text).unwrap();
        let of = |k: &str| v[k].as_str().unwrap().to_string();
        (of("view"), of("token"))
    }

    fn run(&self, view: Option<&(String, String)>, command: &str, params: Value) -> Value {
        let (path, token) = match view {
            Some((v, t)) => (format!("/w/a/mcp/view/{v}"), format!("X-Bicraft-Token: {t}\r\n")),
            None => ("/w/a/mcp".to_string(), String::new()),
        };
        let headers = format!(
            "Content-Type: application/json\r\nAccept: application/json\r\nMcp-Method: tools/call\r\n\
             Mcp-Name: run_command\r\nMCP-Protocol-Version: {HTTP_PROTOCOL_VERSION}\r\n{token}"
        );
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": "run_command", "arguments": {"command": command, "params": params}, "_meta": {
                "io.modelcontextprotocol/protocolVersion": HTTP_PROTOCOL_VERSION,
                "io.modelcontextprotocol/clientCapabilities": {}}}});
        let (status, text) = self.request("POST", &path, &headers, &body.to_string());
        assert_eq!(status, 200, "{text}");
        serde_json::from_str::<Value>(&text).unwrap()["result"].clone()
    }
}

fn measure(name: &str) -> Value {
    json!({"table": "Product", "name": name, "expression": "1"})
}

fn eventually(what: &str, f: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(60);
    while !f() {
        assert!(Instant::now() < until, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A view goes in two times: it leaves the list, then its session is dropped, which frees the journal of its edits
/// (G1514). Whoever opens the file in between is offered them, whichever way the view goes.
#[test]
fn who_opens_a_file_while_its_view_goes_is_offered_what_it_kept() {
    for way in ["it expired", "its tab closed"] {
        let s = Served::new("leaving-view");
        let old = s.view();
        assert_eq!(
            s.run(Some(&old), "measure.add", measure("Unsaved"))["isError"],
            false
        );
        let views = s.server.state.views("a");
        // the drop held back: this handle is the session's last once the view has left the list
        let held = views.doc_sessions().pop().unwrap();
        match way {
            "it expired" => {
                s.clock.advance(Duration::from_secs(240));
                viewer::purge_doc_views(&s.server.state, "a", &views);
            }
            _ => {
                let token = format!("X-Bicraft-Token: {}\r\n", old.1);
                let (status, text) =
                    s.request("POST", &format!("/w/a/view/api/close?v={}", old.0), &token, "");
                assert_eq!(status, 200, "{text}");
            }
        }
        assert!(views.doc_sessions().is_empty(), "{way}: still in the list");
        let new = std::thread::scope(|t| {
            let opens = t.spawn(|| s.view());
            std::thread::sleep(Duration::from_millis(300));
            drop(held);
            opens.join().unwrap()
        });
        let list = s.run(Some(&new), "recovery.list", json!({}));
        let offers = list["structuredContent"]["offers"].as_array().unwrap().len();
        assert_eq!(offers, 1, "{way}: {list}");
        let back = s.run(Some(&new), "recovery.apply", json!({}));
        assert_eq!(back["structuredContent"]["complete"], true, "{way}: {back}");
    }
}

/// A full server makes room with the views nobody uses: one that was just asked for an edit, which has not taken the
/// session yet, is used. Else the edit is answered as done on a session that is gone.
#[test]
fn a_view_just_asked_for_an_edit_is_not_made_room_for() {
    let s = Served::new("leaving-asked");
    let (vid, token) = s.view();
    let views = s.server.state.views("a");
    let used = || viewer::in_use(&views, &vid);
    assert!(!used());
    let bound = views.doc_binding(&vid, "local", Some(&token), 0);
    let Ok(viewer::DocView::Edit(w)) = bound else {
        panic!("not an editor's view");
    };
    assert!(used());
    drop(super::Queued(&w.pending));
    assert!(!used());
}

/// An upload closes the session that has the file open, and leaves the new file to open. A question that waited behind
/// it was asked of the closed session: "no model is open".
#[test]
fn a_question_an_upload_overtakes_reads_the_new_file() {
    let s = Served::new("leaving-upload");
    s.run(None, "file.open", json!({"path": "one.bim"}));
    let state = Arc::clone(&s.server.state);
    let workspace = state.checkout_open("a").unwrap();
    let busy = workspace.session.write_within(None).unwrap();
    std::thread::scope(|t| {
        let puts = t.spawn(|| s.request("PUT", "/w/a/files/one.bim", "Overwrite: T\r\n", MODEL));
        eventually("the upload waits", || {
            workspace.replacing.load(Ordering::SeqCst) > 0
        });
        std::thread::sleep(Duration::from_millis(100));
        let asks = t.spawn(|| s.run(None, "model.summary", json!({})));
        eventually("the question waits", || {
            state.metrics.waiting.load(Ordering::SeqCst) > 0
        });
        drop(busy);
        let (status, text) = puts.join().unwrap();
        assert!(
            status < 300 && text.contains("\"session_closed\":true"),
            "{status} {text}"
        );
        let answer = asks.join().unwrap();
        assert_eq!(answer["isError"], false, "{answer}");
    });
    drop(super::Queued(&workspace.pending));
}

/// A file that cannot be opened again leaves the session empty: a save, an edit and an undo say which file and why,
/// until another is open.
#[test]
fn what_is_asked_of_a_file_that_is_no_more_says_so() {
    let s = Served::new("leaving-gone");
    s.run(None, "file.open", json!({"path": "one.bim"}));
    s.clock.advance(Duration::from_secs(1200));
    super::ops::reap_idle(&s.server.state, Duration::from_secs(600));
    assert!(s.server.state.checkout_open("a").is_none(), "still open");
    let aside = s.dir.join("aside.bim");
    std::fs::rename(s.file(), &aside).unwrap();
    for (command, params) in [("file.save", json!({})), ("measure.add", measure("Late"))] {
        let said = s.run(None, command, params);
        let error = said["structuredContent"]["error"].as_str().unwrap_or_default();
        assert_eq!(said["isError"], true, "{said}");
        assert!(error.contains("one.bim was open"), "{command}: {error}");
    }
    std::fs::rename(&aside, s.file()).unwrap();
    s.run(None, "file.open", json!({"path": "one.bim"}));
    let other = s.run(
        None,
        "measure.add",
        json!({"table": "No such table", "name": "X", "expression": "1"}),
    );
    assert_eq!(other["isError"], true);
    assert!(!other.to_string().contains("was open"), "{other}");
}
