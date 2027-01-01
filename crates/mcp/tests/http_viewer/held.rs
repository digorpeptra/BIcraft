//! A long question beside an editor's command (G1066): the command does not wait for a reader's, and
//! nobody waits behind a command that waits.

use super::*;

/// Minutes of evaluation: it ends when its client leaves.
const LONG: &str = "EVALUATE ROW(\"x\", SUMX(GENERATESERIES(1, 100000), \
                    SUMX(GENERATESERIES(1, 100000), [Value] * RAND())))";
const TOTAL: &str = "EVALUATE ROW(\"t\", [Total])";

/// Sends a tool call and leaves its connection open.
fn ask(a: SocketAddr, token: &str, tool: &str, args: Value) -> TcpStream {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
        "name": tool, "arguments": args,
        "_meta": {"io.modelcontextprotocol/protocolVersion": HTTP_PROTOCOL_VERSION,
                  "io.modelcontextprotocol/clientCapabilities": {}}}})
    .to_string();
    let mut s = TcpStream::connect(a).unwrap();
    write!(
        s,
        "POST /w/a/mcp HTTP/1.1\r\nHost: {a}\r\n{}Content-Type: application/json\r\n\
         Accept: application/json, text/event-stream\r\nMCP-Protocol-Version: {HTTP_PROTOCOL_VERSION}\r\n\
         Mcp-Method: tools/call\r\nMcp-Name: {tool}\r\nContent-Length: {}\r\n\r\n{body}",
        bearer(token),
        body.len()
    )
    .unwrap();
    s
}

fn until(what: &str, done: impl Fn() -> bool) {
    let started = std::time::Instant::now();
    while !done() {
        assert!(started.elapsed() < Duration::from_secs(60), "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_long_question_holds_neither_a_command_nor_the_others() {
    let dir = workspace("held");
    let t = tokens();
    let server = start(&dir, config(&t));
    let a = server.addr();
    shop(a, &t.editor);
    let shows = |what: &str| server.metrics_text().contains(&format!("\n{what}"));
    let total =
        || ok(a, &t.reader, "evaluate_dax_query", json!({"query": TOTAL}))["results"][0]["rows"].clone();
    let saved = total();

    // a reader's: the command goes first, and the question goes on beside it
    let question = json!({"query": LONG, "timeout_ms": 600_000});
    let long = ask(a, &t.reader, "evaluate_dax_query", question.clone());
    until("the long question never ran", || {
        shows("bicraft_concurrent_reads 1")
    });
    let twice = json!({"name": "Total", "expression": "2 * SUM(Sales[Amount])"});
    run(a, &t.editor, "measure.set", twice);
    until("the long question did not go on", || {
        shows("bicraft_concurrent_reads 1")
    });
    assert_eq!(total(), saved, "a reader sees the saved file");
    run(a, &t.editor, "file.save", json!({}));
    assert_ne!(total(), saved);
    drop(long);
    until("a question went on without its reader", || {
        shows("bicraft_concurrent_reads 0")
    });

    // an editor's, over an edit that is not saved: it goes on beside the session, and the command goes first too
    let unsaved = json!({"name": "Total", "expression": "3 * SUM(Sales[Amount])"});
    run(a, &t.editor, "measure.set", unsaved);
    let long = ask(a, &t.editor, "evaluate_dax_query", question);
    until("the long question never ran", || {
        shows("bicraft_concurrent_reads 1")
    });
    let other = json!({"table": "Sales", "name": "Other", "expression": "1"});
    let started = std::time::Instant::now();
    run(a, &t.editor, "measure.add", other);
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "the command waited for the question"
    );
    let mine = ok(a, &t.editor, "evaluate_dax_query", json!({"query": TOTAL}));
    assert_eq!(mine["results"][0]["rows"][0]["[t]"], json!(465.0));
    // the question still runs: one that its editor stops says so
    let stopped = ok(
        a,
        &t.editor,
        "run_command",
        json!({"command": "dax.cancel", "params": {}}),
    );
    drop(stopped);
    let mut said = String::new();
    let mut long = long;
    long.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let _ = long.read_to_string(&mut said);
    assert!(said.contains("isError\":true"), "{said}");
}

/// A question stopped while a command waits for it is stopped, whichever session it runs on by then.
#[test]
fn a_question_stopped_as_it_gives_way_does_not_go_on() {
    let dir = workspace("stopped");
    let t = tokens();
    let server = start(&dir, config(&t));
    let a = server.addr();
    shop(a, &t.editor);
    let shows = |what: &str| server.metrics_text().contains(&format!("\n{what}"));
    let mut long = ask(
        a,
        &t.editor,
        "evaluate_dax_query",
        json!({"query": LONG, "timeout_ms": 600_000}),
    );
    until("the long question never ran", || {
        shows("bicraft_concurrent_reads 1")
    });
    let edit = json!({"command": "measure.add",
                      "params": {"table": "Sales", "name": "Other", "expression": "1"}});
    let mut edit = ask(a, &t.editor, "run_command", edit);
    until("the command never waited", || {
        !shows("bicraft_tool_calls_queued 0")
    });
    let stop = json!({"command": "dax.cancel", "params": {}});
    assert_eq!(ok(a, &t.editor, "run_command", stop)["running"], 1);
    until("the question went on", || shows("bicraft_concurrent_reads 0"));
    let mut said = String::new();
    let _ = long.read_to_string(&mut said);
    assert!(said.contains("isError\":true"), "{said}");
    said.clear();
    let _ = edit.read_to_string(&mut said);
    assert!(said.contains("isError\":false"), "{said}");
}

/// What an editor's question answers beside the session is what the session said when it was asked: its unsaved edits, none made
/// since.
#[test]
fn a_question_beside_the_session_answers_what_it_was_asked_of() {
    let dir = workspace("beside");
    let t = tokens();
    let server = start(&dir, config(&t));
    let a = server.addr();
    shop(a, &t.editor);
    let set = |n: u32| {
        let p = json!({"name": "Total", "expression": format!("{n} * SUM(Sales[Amount])")});
        run(a, &t.editor, "measure.set", p);
    };
    set(3);
    // long enough to be waited for, on this machine, then it ends (a random number is made for each row, whatever is known)
    let asks = |n: u32| {
        format!(
            "EVALUATE ROW(\"t\", [Total], \"n\", SUMX(GENERATESERIES(1, {n}), SUMX(GENERATESERIES(1, 1000), IF(RAND() < 2, 1))))"
        )
    };
    let mut n = 500;
    let (query, alone) = loop {
        let started = std::time::Instant::now();
        let args = json!({"query": asks(n), "timeout_ms": 600_000});
        let rows = ok(a, &t.editor, "evaluate_dax_query", args)["results"][0]["rows"].clone();
        if started.elapsed() > Duration::from_secs(1) {
            break (asks(n), rows);
        }
        n *= 2;
    };
    assert_eq!(alone[0]["[t]"], json!(465.0));
    let args = json!({"query": query, "timeout_ms": 600_000});
    let mut long = ask(a, &t.editor, "evaluate_dax_query", args);
    until("the question never ran", || {
        server.metrics_text().contains("\nbicraft_concurrent_reads 1")
    });
    set(7);
    let mut said = String::new();
    long.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
    let _ = long.read_to_string(&mut said);
    let body = said.lines().find_map(|l| l.strip_prefix("data: ")).unwrap();
    let answer: Value = serde_json::from_str(body).unwrap_or_else(|e| panic!("{e}: {said}"));
    assert_eq!(answer["result"]["structuredContent"]["results"][0]["rows"], alone);
    assert_eq!(measure(a, &t.editor, "Total"), 7.0 * 155.0);
}
