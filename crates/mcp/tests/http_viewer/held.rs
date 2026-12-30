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

    // an editor's: the command waits for it, the readers do not wait for the command
    let saved = total();
    let long = ask(a, &t.editor, "evaluate_dax_query", question);
    until("the long question never ran", || {
        shows("bicraft_concurrent_reads 1")
    });
    let command = ask(
        a,
        &t.editor,
        "run_command",
        json!({"command": "measure.set", "params": {"name": "Total", "expression": "0"}}),
    );
    until("the command never waited", || {
        shows("bicraft_tool_calls_queued 1")
    });
    assert_eq!(total(), saved);
    assert!(
        shows("bicraft_tool_calls_queued 1"),
        "the command ran before the question ended"
    );
    // its editor leaves: nobody waits for it any more, and it never runs
    drop(command);
    until("a command waited without its editor", || {
        shows("bicraft_tool_calls_queued 0")
    });
    let mine = ok(a, &t.editor, "evaluate_dax_query", json!({"query": TOTAL}));
    assert_eq!(mine["results"][0]["rows"], saved);
    drop(long);
}
