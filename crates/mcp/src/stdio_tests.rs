//! Tests of the stdio transport: a cancellation, a ping and the end of the input are heard while a call
//! runs, whatever else the client sends.

use std::io::{BufReader, Cursor, Read, Write};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::{PARSE_ERROR, Server, serve_with_limit};

/// Longest wait for what comes at once, on a machine as busy as can be: far less than [`long`] takes.
const SOON: Duration = Duration::from_secs(20);
/// The longest line of these tests.
const MAX_LINE: usize = 1 << 20;

/// Input given piece by piece; dropping the sender ends it.
struct Given(Receiver<Vec<u8>>, Cursor<Vec<u8>>);

impl Read for Given {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let n = self.1.read(out)?;
            if n > 0 {
                return Ok(n);
            }
            match self.0.recv() {
                Ok(b) => self.1 = Cursor::new(b),
                Err(_) => return Ok(0),
            }
        }
    }
}

/// The output: what was written, or a closed pipe.
#[derive(Clone, Default)]
struct Out(Arc<Mutex<(Vec<u8>, bool)>>);

impl Write for Out {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let mut o = self.0.lock().unwrap();
        if o.1 {
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        o.0.extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A server and its client.
struct Talk {
    tx: Option<Sender<Vec<u8>>>,
    out: Out,
    served: JoinHandle<std::io::Result<Vec<String>>>,
}

impl Talk {
    /// A server with an empty model open, which ends with the names of its tables.
    fn begin() -> Talk {
        let (tx, rx) = channel();
        let out = Out::default();
        let to = out.clone();
        let served = std::thread::spawn(move || {
            let mut server = Server::new();
            server
                .session()
                .execute("model.new", &json!({"name": "M"}))
                .unwrap();
            let input = BufReader::new(Given(rx, Cursor::default()));
            serve_with_limit(&mut server, input, to, MAX_LINE)?;
            let model = server.session().model.as_ref().unwrap();
            Ok(model.tables.iter().map(|t| t.name.clone()).collect())
        });
        Talk {
            tx: Some(tx),
            out,
            served,
        }
    }

    fn raw(&self, line: impl Into<Vec<u8>>) {
        let mut line = line.into();
        line.push(b'\n');
        self.tx.as_ref().unwrap().send(line).unwrap();
    }

    fn send(&self, message: &Value) {
        self.raw(message.to_string());
    }

    fn call(&self, id: impl Into<Value>, tool: &str, arguments: Value) {
        self.send(&json!({"jsonrpc": "2.0", "id": id.into(), "method": "tools/call",
            "params": {"name": tool, "arguments": arguments}}));
    }

    fn cancel(&self, id: impl Into<Value>) {
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/cancelled",
            "params": {"requestId": id.into(), "reason": "changed my mind"}}));
    }

    fn ping(&self, id: &str) {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": "ping"}));
    }

    /// What the server wrote.
    fn said(&self) -> Vec<Value> {
        let o = self.out.0.lock().unwrap();
        let text = std::str::from_utf8(&o.0).unwrap();
        text.lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    fn answer(&self, id: &Value) -> Option<Value> {
        self.said().into_iter().find(|m| m.get("id") == Some(id))
    }

    /// The answer to `id`, which comes soon.
    fn wait(&self, id: impl Into<Value>) -> Value {
        let id = id.into();
        let t = Instant::now();
        loop {
            if let Some(a) = self.answer(&id) {
                return a;
            }
            assert!(t.elapsed() < SOON, "no answer to {id}: {:?}", self.said());
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Ends the input: what the server returns, which comes soon.
    fn end(mut self) -> (std::io::Result<Vec<String>>, Vec<Value>) {
        self.tx = None;
        let t = Instant::now();
        while !self.served.is_finished() {
            assert!(t.elapsed() < SOON, "still served");
            std::thread::sleep(Duration::from_millis(5));
        }
        let said = self.said();
        (self.served.join().unwrap(), said)
    }
}

/// A question that takes minutes.
fn long() -> Value {
    let q = "EVALUATE ROW(\"x\", SUMX(GENERATESERIES(1, 100000), SUMX(GENERATESERIES(1, 100000), [Value] * RAND())))";
    json!({"query": q, "timeout_ms": 600_000})
}

fn quick() -> Value {
    json!({"query": "EVALUATE ROW(\"n\", 1 + 1)"})
}

fn two(answer: &Value) -> bool {
    answer["result"]["structuredContent"]["results"][0]["rows"][0]["[n]"] == 2
}

/// Waits until the long question is evaluated, not only read.
fn running() {
    std::thread::sleep(Duration::from_millis(300));
}

#[test]
fn a_cancelled_question_stops_and_the_next_is_answered() {
    let t = Talk::begin();
    t.call(1, "evaluate_dax_query", long());
    running();
    t.ping("p");
    t.wait("p");
    assert!(
        t.answer(&json!(1)).is_none(),
        "answered while it runs: {:?}",
        t.said()
    );
    t.call(2, "evaluate_dax_query", quick());
    t.cancel(1);
    let next = t.wait(2);
    assert!(two(&next), "{next}");
    // the protocol asks for no answer to it, not even later
    let (_, said) = t.end();
    assert!(said.iter().all(|m| m["id"] != 1), "{said:?}");
}

#[test]
fn a_call_cancelled_before_its_turn_never_runs_and_the_others_keep_their_order() {
    let t = Talk::begin();
    t.call(1, "evaluate_dax_query", long());
    t.call("a", "add_table", json!({"name": "A"}));
    t.call("b", "add_table", json!({"name": "B"}));
    t.call("c", "add_table", json!({"name": "C"}));
    // (`"1"` is another id than `1`)
    t.cancel("1");
    t.cancel("b");
    t.cancel(1);
    t.wait("c");
    let (tables, said) = t.end();
    assert_eq!(tables.unwrap(), ["A", "C"]);
    let ids: Vec<&Value> = said.iter().map(|m| &m["id"]).collect();
    assert_eq!(ids, ["a", "c"]);
}

/// A batch stops between its steps, and nothing is left of it.
#[test]
fn a_cancelled_batch_is_rolled_back() {
    let t = Talk::begin();
    let step = |c: &str, p: Value| json!({"command": c, "params": p});
    let mut steps = vec![
        step("table.add", json!({"name": "A"})),
        step("dax.evaluate", long()),
    ];
    steps.push(step("table.add", json!({"name": "B"})));
    t.call(1, "batch", json!({"commands": steps}));
    running();
    t.cancel(1);
    t.call(2, "evaluate_dax_query", quick());
    assert!(two(&t.wait(2)));
    let (tables, _) = t.end();
    assert!(tables.unwrap().is_empty());
}

#[test]
fn hostile_cancellations_and_messages_are_survived_while_a_question_runs() {
    let t = Talk::begin();
    t.call(0, "evaluate_dax_query", quick());
    t.wait(0);
    t.call(1, "evaluate_dax_query", long());
    running();
    // of nothing, of what has ended, of what has no such id, and what is no cancellation
    t.cancel(0);
    t.cancel("never");
    for id in [
        Value::Null,
        json!({}),
        json!([1]),
        json!(1.0),
        json!(-1),
        json!(true),
    ] {
        t.cancel(id);
    }
    for odd in [
        json!({"method": "notifications/cancelled"}),
        json!({"method": "notifications/cancelled", "params": 1}),
        json!({"id": 1, "method": "notifications/cancelled", "params": {}}),
        json!([]),
        json!([1, null, {"id": {}}]),
        json!({"result": {}, "id": 1}),
    ] {
        t.send(&odd);
    }
    t.raw(vec![b'x'; MAX_LINE + 1]);
    t.raw([0xff, 0xfe]);
    for i in 0..20_000 {
        t.cancel(i + 10);
    }
    t.ping("p");
    t.wait("p");
    let refused = t
        .said()
        .iter()
        .filter(|m| m["error"]["code"] == PARSE_ERROR)
        .count();
    assert_eq!(
        refused,
        2,
        "the line too long and the one that is not UTF-8: {:?}",
        t.said()
    );
    assert!(t.said().iter().all(|m| m["id"] != 1), "still running");
    // twice, then as it ends
    t.cancel(1);
    t.cancel(1);
    for i in 0..2_000 {
        t.call(format!("q{i}"), "evaluate_dax_query", quick());
        t.cancel(format!("q{i}"));
    }
    t.cancel(1);
    t.call(2, "evaluate_dax_query", quick());
    assert!(two(&t.wait(2)));
    let (_, said) = t.end();
    assert!(said.iter().all(|m| m["id"] != 1), "{said:?}");
    // whatever the moment, a call has one answer or none
    let mut ids: Vec<String> = said
        .iter()
        .map(|m| m["id"].to_string())
        .filter(|i| i.starts_with("\"q"))
        .collect();
    let all = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), all);
}

/// Requests under one id: a cancellation is of those read before it.
#[test]
fn an_id_used_again_is_another_request() {
    let t = Talk::begin();
    t.call(1, "evaluate_dax_query", long());
    t.call(1, "add_table", json!({"name": "A"}));
    t.cancel(1);
    t.call(1, "add_table", json!({"name": "B"}));
    t.wait(1);
    assert_eq!(t.end().0.unwrap(), ["B"]);
}

/// The client left: a question that nobody waits for stops, and what writes is done all the same.
#[test]
fn the_end_of_the_input_stops_a_question_and_finishes_the_edits() {
    let t = Talk::begin();
    t.call(1, "evaluate_dax_query", long());
    t.call(2, "add_table", json!({"name": "A"}));
    let (tables, said) = t.end();
    assert_eq!(tables.unwrap(), ["A"]);
    assert!(
        said.iter().any(|m| m["id"] == 2) && said.iter().all(|m| m["id"] != 1),
        "{said:?}"
    );
}

#[test]
fn a_closed_output_stops_what_runs() {
    let t = Talk::begin();
    t.call(1, "evaluate_dax_query", long());
    t.call(2, "add_table", json!({"name": "A"}));
    running();
    t.out.0.lock().unwrap().1 = true;
    t.ping("p");
    let begun = Instant::now();
    while !t.served.is_finished() {
        assert!(begun.elapsed() < SOON, "still served");
        std::thread::sleep(Duration::from_millis(5));
    }
    let end = t.served.join().unwrap().unwrap_err();
    assert_eq!(end.kind(), std::io::ErrorKind::BrokenPipe);
}

/// A call that gave a token is told of while it runs, never once it has ended.
#[test]
fn a_long_call_tells_its_progress_to_who_asked() {
    let t = Talk::begin();
    let ask = |id: u64, token: Value| {
        let mut p = json!({"name": "evaluate_dax_query", "arguments": long()});
        p["_meta"] = json!({"progressToken": token});
        t.send(&json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": p}));
    };
    let told = || -> Vec<Value> {
        let all = t.said().into_iter();
        all.filter(|m| m["method"] == "notifications/progress").collect()
    };
    // (a token is a text or a whole number)
    ask(1, json!({"not": "one"}));
    ask(2, json!("tok"));
    running();
    t.cancel(1);
    let begun = Instant::now();
    while told().len() < 2 {
        assert!(begun.elapsed() < SOON, "{:?}", t.said());
        std::thread::sleep(Duration::from_millis(5));
    }
    t.cancel(2);
    t.call(3, "evaluate_dax_query", quick());
    t.wait(3);
    let l = told();
    assert!(l.iter().all(|m| m["params"]["progressToken"] == "tok"), "{l:?}");
    let at: Vec<u64> = l
        .iter()
        .map(|m| m["params"]["progress"].as_u64().unwrap())
        .collect();
    assert!(at.windows(2).all(|w| w[0] < w[1]), "{at:?}");
    let said = t.end().1;
    assert_eq!(said.last().map(|m| &m["id"]), Some(&json!(3)));
}

/// A refresh that reads for hours stops when the agent says so: the file on the disk and its rows are those
/// of before, and the same refresh is done once it can be.
#[test]
fn a_cancelled_refresh_stops_and_leaves_the_file() {
    let dir = crate::tempdir::TempDir::new("mcp-cancel-refresh");
    let t = Talk::begin();
    let run = |id: &str, command: &str, params: Value| {
        t.call(id, "run_command", json!({"command": command, "params": params}));
    };
    let ran = |id: &str, command: &str, params: Value| {
        run(id, command, params);
        let a = t.wait(id);
        assert_eq!(a["result"]["isError"], false, "{a}");
        a
    };
    let up_to = |n: u32| std::fs::write(dir.join("n.txt"), n.to_string()).unwrap();
    up_to(3);
    let m = "let N = Number.FromText(Text.FromBinary(File.Contents(\"n.txt\"))), \
             Counts = List.Transform({1..N}, each List.Count(List.Select({1..N}, each _ > 0))) in \
             #table(type table [N = Int64.Type], {{List.Max(Counts)}})";
    ran(
        "2",
        "table.import",
        json!({"name": "T", "m": m, "data_root": &*dir}),
    );
    let file = dir.join("T.pbix");
    ran("3", "file.save_as", json!({"path": file}));
    up_to(60_000);
    let saved = std::fs::read(&file).unwrap();
    let refresh = json!({"full": true, "data_root": &*dir});
    let args = json!({"command": "model.refresh", "params": refresh});
    let asked = json!({"name": "run_command", "arguments": args, "_meta": {"progressToken": "r"}});
    t.send(&json!({"jsonrpc": "2.0", "id": "6", "method": "tools/call", "params": asked}));
    running();
    // who asked is told which table it is at, in words and for a program
    let begun = Instant::now();
    let told = loop {
        let mut said = t.said().into_iter();
        if let Some(m) = said.find(|m| m["method"] == "notifications/progress") {
            break m;
        }
        assert!(begun.elapsed() < SOON, "{:?}", t.said());
        std::thread::sleep(Duration::from_millis(5));
    };
    let of = &told["params"]["_meta"]["bicraft/doing"];
    assert_eq!(
        (&of["what"], &of["table"]),
        (&json!("loading"), &json!("T")),
        "{told}"
    );
    assert!(
        told["params"]["message"]
            .as_str()
            .unwrap()
            .contains("loading `T`"),
        "{told}"
    );
    t.cancel("6");
    t.call(
        7,
        "evaluate_dax_query",
        json!({"query": "EVALUATE ROW(\"n\", MAX(T[N]) - 1)"}),
    );
    let next = t.wait(7);
    assert!(two(&next), "{next}");
    assert_eq!(std::fs::read(&file).unwrap(), saved);
    let there: Vec<_> = std::fs::read_dir(&*dir).unwrap().flatten().collect();
    assert_eq!(there.len(), 2, "{there:?}");
    assert!(t.end().1.iter().all(|m| m["id"] != "6"));
}
