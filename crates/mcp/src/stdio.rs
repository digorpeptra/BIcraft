//! The stdio transport (docs/dev/mcp.md, "Cancelling, ping and progress"): the messages are read while a call
//! runs, so that `notifications/cancelled` stops it, `ping` is answered at once and the end of the input
//! stops a question nobody waits for any more. The calls themselves run one at a time, in the order they
//! came: the session is one.
//!
//! Three threads: one reads the lines, one runs the calls on the session, and the caller's writes the
//! answers.
//!
//! Role: schedule command (mcp)

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use bicraft_engine::{Session, Writing};
use serde_json::{Value, json};

use crate::{Line, PARSE_ERROR, Server, error, read_line_capped, response, to_line, valid_id};

/// Most bytes of messages read ahead of the one that runs; past them the input is read no further until
/// some have run, but for one message, however long.
const MOST_WAITING: usize = 64 * 1024 * 1024;
/// What a message that waits costs beside its bytes.
const EACH_WAITING: usize = 512;
/// The characters of what a call does that its progress says at most.
const MOST_SAID: usize = 250;
/// How often a call that runs tells how far it is, when it was asked to.
pub(crate) const TELL_EVERY: Duration = Duration::from_secs(1);
/// How long the questions already read may still run once the input has ended: a script that writes its
/// messages and closes its end reads the answers of those that are quick.
const AFTER_THE_END: Duration = Duration::from_secs(1);

/// `notifications/progress` of a call that has run for `s` seconds: whole seconds, which only grow; `doing`:
/// what it does now, when that is known, in words and for a program ([`Now`]).
pub(crate) fn progress(token: &Value, s: u64, doing: &Now) -> String {
    let message = match doing.words.is_empty() {
        true => format!("running for {s} s"),
        false => format!("running for {s} s: {}", doing.words),
    };
    let mut params = json!({"progressToken": token, "progress": s, "message": message});
    if let (Some(told), Some(params)) = (&doing.told, params.as_object_mut()) {
        params.insert("_meta".into(), json!({DOING: told}));
    }
    to_line(&json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": params}))
}

/// The token of a request whose client asks for its progress (`_meta.progressToken`): a text or a whole
/// number.
pub(crate) fn progress_token(params: &Value) -> Option<Value> {
    let token = params.pointer("/_meta/progressToken")?;
    (token.is_string() || token.is_i64() || token.is_u64()).then(|| token.clone())
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The room of the messages that wait.
#[derive(Default)]
struct Room {
    /// The bytes that wait, and whether nobody takes them any more.
    held: Mutex<(usize, bool)>,
    freed: Condvar,
}

impl Room {
    /// Waits until `bytes` more may wait; `false` when nobody takes them any more.
    fn take(&self, bytes: usize) -> bool {
        let full = |h: &mut (usize, bool)| !h.1 && h.0 > 0 && h.0.saturating_add(bytes) > MOST_WAITING;
        let held = self.freed.wait_while(lock(&self.held), full);
        let mut held = held.unwrap_or_else(PoisonError::into_inner);
        held.0 = held.0.saturating_add(bytes);
        !held.1
    }

    fn give(&self, bytes: usize) {
        let mut held = lock(&self.held);
        held.0 = held.0.saturating_sub(bytes);
        self.freed.notify_all();
    }

    fn close(&self) {
        lock(&self.held).1 = true;
        self.freed.notify_all();
    }
}

/// The call that runs.
struct Running {
    /// Its flag, which stops it.
    stop: Arc<AtomicBool>,
    /// Whether it changes nothing: nobody misses it once its client left.
    asks: bool,
    /// The client's, when it asks for progress ([`progress_token`]).
    token: Option<Value>,
    since: Instant,
    told: Instant,
}

/// Whose client is still there.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Client {
    #[default]
    There,
    /// Its input has ended for longer than [`AFTER_THE_END`]: what only asks is not run.
    Left,
    /// Its output is closed: nothing more is run.
    Gone,
}

#[derive(Default)]
struct State {
    /// The flags of the requests that wait or run, by their id as JSON (`1` is not `"1"`).
    flags: HashMap<String, VecDeque<Arc<AtomicBool>>>,
    running: Option<Running>,
    client: Client,
}

/// The calls read and not ended, shared by the thread that hears of a cancellation and the one that runs
/// them.
#[derive(Default)]
pub(crate) struct Calls {
    state: Mutex<State>,
    /// What the call does now, for the progress told.
    doing: Doing,
}

/// The name of what a call does among the `_meta` of its progress: `{what, table?, rows?, done?, of?, begun?}`, for a
/// front end that says it in its reader's language. `begun`: how many tables it has begun to load, those whose
/// progress was not told included.
const DOING: &str = "bicraft/doing";

/// What a call does now.
#[derive(Clone, Default)]
pub(crate) struct Now {
    words: String,
    told: Option<Value>,
    /// The tables the call began to load.
    begun: std::collections::HashSet<String>,
}

/// What a call does now ([`bicraft_engine::Writing`]), as its progress says it.
#[derive(Clone, Default)]
pub(crate) struct Doing(Arc<Mutex<Now>>);

impl Doing {
    fn say(&self, now: Writing<'_>) {
        let name = |table: &str| table.chars().take(MOST_SAID).collect::<String>();
        let mut held = lock(&self.0);
        if let Writing::Loading(table) | Writing::Table(table, _) = now {
            held.begun.insert(table.to_string());
        }
        let mut told = match now {
            Writing::Loading(table) => json!({"what": "loading", "table": name(table)}),
            Writing::Read(table, rows) => json!({"what": "loading", "table": name(table), "rows": rows}),
            Writing::Table(table, rows) => json!({"what": "writing", "table": name(table), "rows": rows}),
            Writing::File => json!({"what": "file"}),
            Writing::Drawing(done, of) => json!({"what": "drawing", "done": done, "of": of}),
        };
        if !held.begun.is_empty() {
            told["begun"] = json!(held.begun.len());
        }
        held.words = now.to_string().chars().take(MOST_SAID).collect();
        held.told = Some(told);
    }

    fn clear(&self) {
        *lock(&self.0) = Now::default();
    }

    pub(crate) fn said(&self) -> Now {
        lock(&self.0).clone()
    }

    /// Has `session` say here what its commands do.
    pub(crate) fn of(&self, session: &mut Session) {
        let (loading, writing) = (self.clone(), self.clone());
        session.set_loading(move |table| loading.say(Writing::Loading(table)));
        session.set_writing(move |now| writing.say(now));
    }
}

impl Calls {
    /// A request was read.
    fn add(&self, id: &Value) {
        let flags = &mut lock(&self.state).flags;
        flags.entry(id.to_string()).or_default().push_back(Arc::default());
    }

    /// `notifications/cancelled`: the request of this id stops, or never begins. Nothing for one that is not
    /// known or has ended.
    fn cancel(&self, id: &Value) {
        let state = lock(&self.state);
        let flags = state.flags.get(&id.to_string());
        for flag in flags.into_iter().flat_map(|l| l.iter().rev()) {
            // (those read before it are raised too)
            if flag.swap(true, Ordering::SeqCst) {
                break;
            }
        }
    }

    /// The request of this id begins; `asks`: it changes nothing. `None`: it was cancelled, or its client left.
    pub(crate) fn begin(&self, id: &Value, asks: bool, params: &Value) -> Option<Arc<AtomicBool>> {
        let mut state = lock(&self.state);
        let stop = state.flags.get(&id.to_string()).and_then(|l| l.front().cloned());
        let stop = stop.unwrap_or_default();
        let left = state.client == Client::Gone || (state.client == Client::Left && asks);
        if left || stop.load(Ordering::SeqCst) {
            return None;
        }
        let now = Instant::now();
        self.doing.clear();
        state.running = Some(Running {
            stop: Arc::clone(&stop),
            asks,
            token: progress_token(params),
            since: now,
            told: now,
        });
        Some(stop)
    }

    /// The request of this id has ended, or was not run; whether it is to be answered: not when it was
    /// cancelled.
    pub(crate) fn end(&self, id: &Value) -> bool {
        let mut state = lock(&self.state);
        state.running = None;
        let key = id.to_string();
        let Some(flags) = state.flags.get_mut(&key) else {
            return true;
        };
        let flag = flags.pop_front();
        if flags.is_empty() {
            state.flags.remove(&key);
        }
        flag.is_none_or(|f| !f.load(Ordering::SeqCst))
    }

    /// Where the session says what the call that runs does.
    pub(crate) fn doing(&self) -> &Doing {
        &self.doing
    }

    fn client(&self, now: Client) {
        let mut state = lock(&self.state);
        state.client = now;
        if let Some(r) = state.running.as_ref().filter(|r| r.asks) {
            r.stop.store(true, Ordering::SeqCst);
        }
    }

    fn is_gone(&self) -> bool {
        lock(&self.state).client == Client::Gone
    }

    /// `notifications/progress` of the call that runs, when it asked for it and the time has come.
    fn progress(&self) -> Option<String> {
        let mut state = lock(&self.state);
        let r = state.running.as_mut()?;
        let token = r.token.clone()?;
        if r.told.elapsed() < TELL_EVERY || r.stop.load(Ordering::SeqCst) {
            return None;
        }
        r.told = Instant::now();
        let s = r.since.elapsed().as_secs();
        Some(progress(&token, s, &self.doing.said()))
    }
}

/// What the thread that writes hears of.
enum Event {
    Read(std::io::Result<(Line, Vec<u8>)>),
    /// A message was handled: its answer.
    Done(Option<String>),
    /// The thread that runs the calls has ended.
    Ended,
}

/// Says that the thread that runs the calls has ended, by a panic too.
struct Ends(Sender<Event>);

impl Drop for Ends {
    fn drop(&mut self) {
        let _ = self.0.send(Event::Ended);
    }
}

/// Stops what runs when the loop is left, however it is.
struct Leaves<'a>(&'a Calls, &'a Room);

impl Drop for Leaves<'_> {
    fn drop(&mut self) {
        self.0.client(Client::Gone);
        self.1.close();
    }
}

/// Serves `input` on `server` until it ends (see the module). `poll`: how often the server's idle hook runs
/// while it is armed and no message waits.
pub(crate) fn serve<R: BufRead + Send + 'static, W: Write>(
    server: &mut Server,
    input: R,
    output: W,
    max_line: usize,
    poll: Duration,
) -> std::io::Result<()> {
    let calls = Arc::new(Calls::default());
    let room = Arc::new(Room::default());
    let (tx, events) = channel();
    read_lines(input, max_line, Arc::clone(&room), tx.clone())?;
    server.hears(Some(Arc::clone(&calls)));
    let served = std::thread::scope(|scope| {
        // (what runs is stopped before the scope waits for it)
        let _leaves = Leaves(&calls, &room);
        let (lines, waiting) = channel();
        let runs = std::thread::Builder::new().name("mcp-calls".into());
        let (server, all, freed) = (&mut *server, Arc::clone(&calls), Arc::clone(&room));
        bicraft_env::threads::let_go_in(scope, runs, move || {
            run_calls(server, &waiting, &all, &freed, &Ends(tx), poll);
        })?;
        write_answers(&events, lines, &calls, &room, output, max_line)
    });
    server.hears(None);
    served
}

/// Reads the lines of `input` on a thread of its own, which nobody waits for: a read may never end.
fn read_lines<R: BufRead + Send + 'static>(
    mut input: R,
    max_line: usize,
    room: Arc<Room>,
    tx: Sender<Event>,
) -> std::io::Result<()> {
    let thread = std::thread::Builder::new().name("mcp-stdin".into());
    bicraft_env::threads::let_go(thread, move || {
        let mut buf = Vec::new();
        loop {
            let read = read_line_capped(&mut input, &mut buf, max_line);
            let item = read.map(|l| (l, std::mem::take(&mut buf)));
            let bytes = item.as_ref().map_or(0, |(_, b)| cost(b));
            let more = matches!(item, Ok((Line::Complete | Line::TooLong, _)));
            if !room.take(bytes) || tx.send(Event::Read(item)).is_err() || !more {
                return;
            }
        }
    })
}

fn cost(line: &[u8]) -> usize {
    line.len().saturating_add(EACH_WAITING)
}

/// Runs the messages one at a time, in their order, until no more come.
fn run_calls(
    server: &mut Server,
    waiting: &Receiver<Vec<u8>>,
    calls: &Calls,
    room: &Room,
    tx: &Ends,
    poll: Duration,
) {
    loop {
        let line = if server.idle_pending() {
            match waiting.recv_timeout(poll) {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout) => {
                    server.run_idle();
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match waiting.recv() {
                Ok(line) => line,
                Err(_) => return,
            }
        };
        let gone = calls.is_gone();
        let reply = match std::str::from_utf8(&line) {
            Ok(text) if !gone => server.handle_line(text),
            _ => None,
        };
        room.give(cost(&line));
        let answered = reply.is_some();
        if tx.0.send(Event::Done(reply)).is_err() {
            return;
        }
        if answered {
            // after the answer: background work (aggregation jobs) the command asked for
            server.session().background_work();
        }
    }
}

fn write_line<W: Write>(output: &mut W, line: &str) -> std::io::Result<()> {
    output.write_all(line.as_bytes())?;
    output.write_all(b"\n")?;
    output.flush()
}

/// Hands the lines over to the thread that runs them, but for what does not wait, and writes the answers.
fn write_answers<W: Write>(
    events: &Receiver<Event>,
    lines: Sender<Vec<u8>>,
    calls: &Calls,
    room: &Room,
    mut output: W,
    max_line: usize,
) -> std::io::Result<()> {
    let mut lines = Some(lines);
    // the messages handed over and not handled yet
    let mut left = 0usize;
    // when what only asks is stopped, the input having ended
    let mut ends: Option<Instant> = None;
    loop {
        let event = if left == 0 && ends.is_none() {
            events.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            let end = ends.map(|e| e.saturating_duration_since(Instant::now()));
            events.recv_timeout(end.map_or(TELL_EVERY, |e| e.min(TELL_EVERY)))
        };
        if ends.is_some_and(|e| Instant::now() >= e) {
            calls.client(Client::Left);
            ends = None;
        }
        if let Some(told) = calls.progress() {
            write_line(&mut output, &told)?;
        }
        let (line, buf) = match event {
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) | Ok(Event::Ended) => {
                return match lines {
                    None => Ok(()),
                    Some(_) => Err(std::io::Error::other("the thread that runs the calls has ended")),
                };
            }
            Ok(Event::Done(reply)) => {
                left = left.saturating_sub(1);
                if let Some(reply) = reply {
                    write_line(&mut output, &reply)?;
                }
                continue;
            }
            Ok(Event::Read(item)) => item?,
        };
        let refused = match line {
            Line::Eof => {
                // the thread that runs the calls ends with those it has
                lines = None;
                ends = Instant::now().checked_add(AFTER_THE_END);
                continue;
            }
            Line::TooLong => format!("message longer than {max_line} bytes"),
            Line::Complete if std::str::from_utf8(&buf).is_err() => "message is not valid UTF-8".into(),
            Line::Complete => {
                match heard(&buf, calls) {
                    Heard::Over(reply) => {
                        room.give(cost(&buf));
                        if let Some(reply) = reply {
                            write_line(&mut output, &reply)?;
                        }
                    }
                    Heard::Waits => {
                        left = left.saturating_add(1);
                        // (its end is told by `Event::Ended`)
                        let _ = lines.as_ref().map(|l| l.send(buf));
                    }
                }
                continue;
            }
        };
        room.give(cost(&buf));
        write_line(&mut output, &to_line(&error(Value::Null, PARSE_ERROR, refused)))?;
    }
}

/// What becomes of a message as it is read.
enum Heard {
    /// Nothing is left to do but to write this.
    Over(Option<String>),
    /// It is run in its turn.
    Waits,
}

/// Hears the message `line`: a cancellation raises the flag of its request, a ping is answered, a request
/// waits for its turn.
fn heard(line: &[u8], calls: &Calls) -> Heard {
    // (what is not JSON is answered in its turn)
    let Ok(message) = serde_json::from_slice::<Value>(line) else {
        return Heard::Waits;
    };
    let method = |m: &Value| m.get("method").and_then(Value::as_str).map(str::to_string);
    let note = |m: &Value| {
        // `initialize` is not one that a client may cancel
        match (m.get("id").filter(|i| valid_id(i)), method(m).as_deref()) {
            (Some(id), Some(name)) if name != "initialize" => calls.add(id),
            (None, Some("notifications/cancelled")) if m.get("id").is_none() => {
                if let Some(id) = m.pointer("/params/requestId") {
                    calls.cancel(id);
                }
            }
            _ => {}
        }
    };
    if let Value::Array(batch) = &message {
        batch.iter().for_each(note);
        return Heard::Waits;
    }
    let id = message.get("id").filter(|i| valid_id(i));
    let plain = message.get("params").is_none_or(|p| p.is_object() || p.is_null());
    match (id, method(&message).as_deref()) {
        (Some(id), Some("ping")) if plain => Heard::Over(Some(to_line(&response(id.clone(), json!({}))))),
        (None, Some("notifications/cancelled")) => {
            note(&message);
            Heard::Over(None)
        }
        _ => {
            note(&message);
            Heard::Waits
        }
    }
}

#[cfg(test)]
#[path = "stdio_tests.rs"]
mod tests;
