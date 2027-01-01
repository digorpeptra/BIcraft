//! The native client of a BIcraft server (`bicraft-cli serve`, `docs/dev/web-deployment.md`): the
//! workspace's viewer endpoints compute the snapshots and run the interactions; the app only
//! draws them. The pure half (URLs, the reading of answers, [`Failure`]) is shared with the
//! browser shell in [`bicraft_ui::remote`].
//!
//! ```text
//! POST {url}/w/{ws}/view/api/session          bearer token → {version, view, token, access}
//! GET  {url}/w/{ws}/view/api/state?v=VIEW     the view's snapshot
//! GET  {url}/w/{ws}/view/api/asset/ID?v=VIEW  its images
//! GET  {url}/w/{ws}/view/api/events?v=VIEW    SSE: `event: snapshot` when the view should refetch
//! POST {url}/w/{ws}/view/api/interact?v=VIEW  a `view.interact` action (X-Bicraft-Token)
//! ```
//!
//! The view is private to this window (its slicers and selections never reach anyone else),
//! readers see saved files, editors the editor session (`docs/dev/auth.md`, "Roles"). The token is
//! sent in `Authorization` only, never logged, never written to disk. HTTPS through rustls with
//! the bundled Mozilla roots. A view the server forgot (a restart, an idle eviction) is replaced
//! by a new one transparently.

use std::collections::HashMap;
use std::io::BufRead;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bicraft_ui::remote::{
    COMMAND_HEADERS, Failure, MAX_ANSWER_BYTES, MAX_ASSET_BYTES, MAX_EMBED_BYTES, MAX_SNAPSHOT_BYTES,
    asset_ids, classify, command_answer, command_body, embed_answer, embed_request, read_files,
    valid_workspace, view_base, workspace_base,
};
use bicraft_ui::source::{Assets, EmbedCall, Link, Loaded, Request, Server, Update, WsFile};
use serde_json::Value;

/// How often a running command's cancel flag is looked at ([`Client::command_until`]).
const CANCEL_POLL: Duration = Duration::from_millis(50);
/// Longest wait for an answer.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(120);

/// The client of one workspace's viewer.
pub struct Client {
    agent: ureq::Agent,
    base: String,
    /// `{url}/w/{ws}`: the workspace's MCP endpoint and file routes.
    ws_base: String,
    auth: Option<String>,
    /// The view id and its interaction token.
    view: Option<(String, String)>,
    pub access: String,
}

/// The language of the window, which a server writes the words of the visuals in (docs/dev/server-mode.md, "The
/// reader's language"): said with every request, as the browser app says its reader's.
static LANGUAGE: Mutex<String> = Mutex::new(String::new());

/// The window speaks the language of `tag`.
pub fn say_language(tag: &str) {
    let plain = tag.len() <= 40 && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let mut l = LANGUAGE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    l.clear();
    if plain {
        l.push_str(tag);
    }
}

/// `r` with the window's language, when it has one.
fn in_language<B>(r: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
    let tag = LANGUAGE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    if tag.is_empty() {
        r
    } else {
        r.header("X-Bicraft-Language", tag)
    }
}

fn agent(timeout: Option<Duration>) -> ureq::Agent {
    bicraft_env::authority::http_agent(config(timeout))
}

fn config(timeout: Option<Duration>) -> ureq::config::Config {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .proxy(None)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(timeout)
        .user_agent(concat!("bicraft-desktop/", env!("CARGO_PKG_VERSION")))
        .build()
}

/// A client whose calls another thread ends ([`Closable::close`]).
#[derive(Clone)]
struct Closable {
    agent: ureq::Agent,
    over: Arc<AtomicBool>,
}

impl Closable {
    fn new(timeout: Option<Duration>) -> Closable {
        let over = Arc::new(AtomicBool::new(false));
        let last = closable::Until(Arc::clone(&over));
        let agent = bicraft_env::authority::agent_with(
            config(timeout),
            bicraft_env::authority::Names::default(),
            last,
        );
        Closable { agent, over }
    }

    /// Closes its connections and ends the reads that wait on them.
    fn close(&self) {
        self.over.store(true, Ordering::SeqCst);
        self.agent.clone().shutdown();
    }
}

/// Reads that end once their client is closed: on Windows, shutting a socket down leaves a read
/// that waits on it waiting for two minutes.
mod closable {
    use std::io;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use ureq::unversioned::transport::{Buffers, ConnectionDetails, Connector, NextTimeout, Transport};

    /// How often a waiting read looks whether its client is closed.
    const LOOK: Duration = Duration::from_millis(250);

    #[derive(Debug)]
    pub(super) struct Until(pub(super) Arc<AtomicBool>);

    impl<In: Transport> Connector<In> for Until {
        type Out = Watched<In>;

        fn connect(
            &self,
            _: &ConnectionDetails,
            chained: Option<In>,
        ) -> Result<Option<Self::Out>, ureq::Error> {
            Ok(chained.map(|t| Watched(t, Arc::clone(&self.0))))
        }
    }

    #[derive(Debug)]
    pub(super) struct Watched<T>(T, Arc<AtomicBool>);

    impl<T: Transport> Transport for Watched<T> {
        fn buffers(&mut self) -> &mut dyn Buffers {
            self.0.buffers()
        }

        fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
            self.0.transmit_output(amount, timeout)
        }

        fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
            let started = Instant::now();
            loop {
                if self.1.load(Ordering::SeqCst) {
                    return Err(io::Error::from(io::ErrorKind::ConnectionAborted).into());
                }
                let left = timeout.after.saturating_sub(started.elapsed());
                if left <= LOOK {
                    let mut last = timeout;
                    last.after = left.into();
                    return self.0.await_input(last);
                }
                let mut look = timeout;
                look.after = LOOK.into();
                match self.0.await_input(look) {
                    Err(ureq::Error::Timeout(_)) => {}
                    r => return r,
                }
            }
        }

        fn is_open(&mut self) -> bool {
            self.0.is_open()
        }

        fn is_tls(&self) -> bool {
            self.0.is_tls()
        }
    }
}

impl Client {
    pub fn new(server: &Server) -> Client {
        let token = server.token.trim();
        Client {
            agent: agent(Some(ANSWER_TIMEOUT)),
            base: view_base(&server.url, &server.workspace),
            ws_base: workspace_base(&server.url, &server.workspace),
            auth: (!token.is_empty()).then(|| format!("Bearer {token}")),
            view: None,
            access: String::new(),
        }
    }

    fn get(&self, url: &str) -> ureq::RequestBuilder<ureq::typestate::WithoutBody> {
        let r = in_language(self.agent.get(url));
        match &self.auth {
            Some(a) => r.header("Authorization", a),
            None => r,
        }
    }

    fn post(&self, url: &str) -> ureq::RequestBuilder<ureq::typestate::WithBody> {
        self.post_on(&self.agent, url)
    }

    fn post_on(&self, agent: &ureq::Agent, url: &str) -> ureq::RequestBuilder<ureq::typestate::WithBody> {
        let r = in_language(agent.post(url));
        match &self.auth {
            Some(a) => r.header("Authorization", a),
            None => r,
        }
    }

    fn check(
        resp: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
        limit: u64,
        on_view: bool,
    ) -> Result<Vec<u8>, Failure> {
        let mut resp = resp.map_err(|e| Failure::Network(e.to_string()))?;
        let status = resp.status().as_u16();
        let body = resp
            .body_mut()
            .with_config()
            .limit(limit)
            .read_to_vec()
            .map_err(|e| Failure::Network(e.to_string()))?;
        classify(status, &body, on_view).map(|()| body)
    }

    /// Runs an engine command on the workspace's session through its MCP endpoint
    /// (`run_command`): editors only, under the server's policy (docs/dev/server-mode.md).
    pub fn command(&self, id: &str, params: &Value) -> Result<Value, String> {
        self.command_on(&self.agent, id, params)
    }

    /// [`Client::command`], stopped when `stop` is raised: its connection, its own, is closed, the
    /// server stops that command (docs/dev/web-deployment.md, "Cancelling and progress") and the answer is
    /// [`bicraft_engine::CANCELLED`].
    pub fn command_until(&self, id: &str, params: &Value, stop: &AtomicBool) -> Result<Value, String> {
        let stopped = || Err(bicraft_engine::CANCELLED.to_string());
        if stop.load(Ordering::SeqCst) {
            return stopped();
        }
        let own = Closable::new(Some(ANSWER_TIMEOUT));
        let result = std::thread::scope(|scope| {
            // dropped once the command answered: the watcher ends at once
            let (_answered, answered) = channel::<()>();
            let watched = own.clone();
            // without a thread (none left), the command still runs; it cannot be stopped
            let _ = bicraft_env::threads::let_go_in(
                scope,
                std::thread::Builder::new().name("bicraft-cancel".into()),
                move || {
                    while let Err(RecvTimeoutError::Timeout) = answered.recv_timeout(CANCEL_POLL) {
                        if stop.load(Ordering::SeqCst) {
                            watched.close();
                            return;
                        }
                    }
                },
            );
            self.command_on(&own.agent, id, params)
        });
        match result {
            Err(_) if stop.load(Ordering::SeqCst) => stopped(),
            r => r,
        }
    }

    fn command_on(&self, agent: &ureq::Agent, id: &str, params: &Value) -> Result<Value, String> {
        let lost = |e: ureq::Error| {
            let e = Failure::Network(e.to_string());
            let said = e.to_string();
            bicraft_ui::remote::command_failure(id, &e, said)
        };
        let mut r = self.post_on(agent, &format!("{}/mcp", self.ws_base));
        for (k, v) in COMMAND_HEADERS {
            r = r.header(k, v);
        }
        let mut resp = r.send(command_body(id, params)).map_err(lost)?;
        let status = resp.status().as_u16();
        let body = resp
            .body_mut()
            .with_config()
            .limit(MAX_ANSWER_BYTES)
            .read_to_vec()
            .map_err(lost)?;
        command_answer(status, &body)
    }

    /// The workspace's files (`GET /w/<id>/files/`).
    pub fn files(&self) -> Result<Vec<WsFile>, String> {
        let url = format!("{}/files/", self.ws_base);
        let body = Self::check(self.get(&url).call(), 32 << 20, false).map_err(|e| e.to_string())?;
        read_files(&body)
    }

    /// An owner's embed tokens call (docs/dev/embedding.md, "The owner's screen"), with this view.
    pub fn embed(&mut self, call: &EmbedCall) -> Result<Value, String> {
        if self.view.is_none() {
            self.open_view().map_err(|e| e.to_string())?;
        }
        let (v, t) = self.view.clone().unwrap_or_default();
        let (route, body) = embed_request(call);
        let url = format!("{}/{route}?v={v}", self.base);
        let resp = match body {
            None => self.get(&url).header("X-Bicraft-Token", &t).call(),
            Some(body) => self
                .post(&url)
                .header("X-Bicraft-Token", &t)
                .header("Content-Type", "application/json")
                .send(body.as_bytes()),
        };
        let mut resp = resp.map_err(|e| Failure::Network(e.to_string()).to_string())?;
        let status = resp.status().as_u16();
        let answer = resp
            .body_mut()
            .with_config()
            .limit(MAX_EMBED_BYTES)
            .read_to_vec()
            .map_err(|e| Failure::Network(e.to_string()).to_string())?;
        embed_answer(status, &answer)
    }

    /// Opens a new private view.
    pub fn open_view(&mut self) -> Result<(), Failure> {
        let url = format!("{}/api/session", self.base);
        let body = Self::check(self.post(&url).send_empty(), 1 << 20, false)?;
        let v: Value = serde_json::from_slice(&body).map_err(|e| Failure::Protocol(e.to_string()))?;
        let hex32 = |s: &str| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit());
        match (
            v.get("view").and_then(Value::as_str),
            v.get("token").and_then(Value::as_str),
        ) {
            (Some(view), Some(token)) if hex32(view) && hex32(token) => {
                self.view = Some((view.to_string(), token.to_string()));
                self.access = v
                    .get("access")
                    .and_then(Value::as_str)
                    .unwrap_or("reader")
                    .chars()
                    .take(20)
                    .collect();
                Ok(())
            }
            _ => Err(Failure::Protocol(
                "no view in the answer (is this a BIcraft server with the viewer on?)".into(),
            )),
        }
    }

    pub fn view_id(&self) -> Option<&str> {
        self.view.as_ref().map(|(v, _)| v.as_str())
    }

    /// Runs `f` with the view, opening a new one when the server forgot it.
    fn with_view<T>(&mut self, f: impl Fn(&Client, &str, &str) -> Result<T, Failure>) -> Result<T, Failure> {
        if self.view.is_none() {
            self.open_view()?;
        }
        let (v, t) = self.view.clone().unwrap_or_default();
        match f(self, &v, &t) {
            Err(Failure::ViewGone) => {
                self.open_view()?;
                let (v, t) = self.view.clone().unwrap_or_default();
                f(self, &v, &t)
            }
            r => r,
        }
    }

    /// The view's snapshot.
    pub fn state(&mut self) -> Result<Value, Failure> {
        let body = self.with_view(|c, v, _| {
            let url = format!("{}/api/state?v={v}", c.base);
            Self::check(c.get(&url).call(), MAX_SNAPSHOT_BYTES, true)
        })?;
        serde_json::from_slice(&body).map_err(|e| Failure::Protocol(e.to_string()))
    }

    /// An image of the view's snapshot.
    pub fn asset(&self, id: &str) -> Result<Vec<u8>, Failure> {
        let v = self.view_id().unwrap_or_default();
        let url = format!("{}/api/asset/{id}?v={v}", self.base);
        Self::check(self.get(&url).call(), MAX_ASSET_BYTES, true)
    }

    /// Runs engine command `id`: a read under the view's own state (`visual.rows`,
    /// `visual.records`, [`bicraft_ui::remote::view_read`]) on the view, under the reader's own
    /// slicers and selections (#35), else on the session ([`Client::command`]). With whether it
    /// was such a read: it changes nothing, so no snapshot is fetched again. `stop`: the command's
    /// own cancel flag, when the window may stop it ([`Client::command_until`]).
    pub fn run_command(
        &mut self,
        id: &str,
        params: &Value,
        stop: Option<&AtomicBool>,
    ) -> (Result<Value, String>, bool) {
        match bicraft_ui::remote::view_read(id, params) {
            Some((action, key)) => (
                self.interact_within(&action, MAX_ANSWER_BYTES)
                    .map(|r| r.get(key).cloned().unwrap_or(Value::Null))
                    .map_err(|e| e.to_string()),
                true,
            ),
            None => match stop {
                Some(stop) => (self.command_until(id, params, stop), false),
                None => (self.command(id, params), false),
            },
        }
    }

    /// Runs a `view.interact` action on the view.
    pub fn interact(&mut self, action: &Value) -> Result<Value, Failure> {
        self.interact_within(action, 1 << 20)
    }

    /// [`Client::interact`], its answer read up to `limit` bytes.
    fn interact_within(&mut self, action: &Value, limit: u64) -> Result<Value, Failure> {
        let body = action.to_string();
        let out = self.with_view(|c, v, t| {
            let url = format!("{}/api/interact?v={v}", c.base);
            let r = c
                .post(&url)
                .header("X-Bicraft-Token", t)
                .header("Content-Type", "application/json")
                .send(body.as_bytes());
            match Self::check(r, limit, true) {
                // a refused action is a 400 with `{ok: false, error}`
                Err(Failure::Status(400, m)) => Ok(Err(m)),
                Err(e) => Err(e),
                Ok(b) => Ok(Ok(b)),
            }
        })?;
        match out {
            Err(m) => Err(Failure::Status(400, m)),
            Ok(b) => {
                let v: Value = serde_json::from_slice(&b).map_err(|e| Failure::Protocol(e.to_string()))?;
                Ok(v.get("result").cloned().unwrap_or(Value::Null))
            }
        }
    }

    fn events_url(&self) -> Option<String> {
        self.view_id().map(|v| format!("{}/api/events?v={v}", self.base))
    }
}

/// The view's snapshot with its images (kept from the previous snapshot when unchanged).
fn load(client: &mut Client, old: &Assets, seq: &mut u64) -> Result<Loaded, Failure> {
    let snap = client.state()?;
    let mut assets: Assets = HashMap::new();
    for id in asset_ids(&snap) {
        if let Some(b) = old.get(&id) {
            assets.insert(id, Arc::clone(b));
        } else if let Ok(b) = client.asset(&id) {
            // an image that cannot be read is drawn as missing, like the viewer's broken image
            assets.insert(id, Arc::from(b));
        }
    }
    *seq = seq.saturating_add(1);
    Ok(Loaded {
        snap: Arc::new(snap),
        assets: Arc::new(assets),
        seq: *seq,
    })
}

/// How long the change feed may say nothing before its connection is taken for lost: the server
/// says something every 15 seconds, but a computer that slept or a network that went away leaves a
/// connection nothing ever comes from.
const SILENT: Duration = Duration::from_secs(60);

/// The change feed as the source holds it: to end it, and to notice that it hears nothing.
struct Feed {
    stop: AtomicBool,
    /// The client of the connection being read, and when something last came from it.
    heard: Mutex<(Option<Closable>, Instant)>,
}

impl Feed {
    fn new() -> Feed {
        Feed {
            stop: AtomicBool::new(false),
            heard: Mutex::new((None, Instant::now())),
        }
    }

    fn heard(&self) -> std::sync::MutexGuard<'_, (Option<Closable>, Instant)> {
        self.heard
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// A client of its own for one connection: closing it ends that connection alone.
    fn connecting(&self) -> ureq::Agent {
        // no overall deadline: the stream lives as long as the view
        let own = Closable::new(None);
        let agent = own.agent.clone();
        *self.heard() = (Some(own), Instant::now());
        agent
    }

    /// Something came.
    fn hears(&self) {
        self.heard().1 = Instant::now();
    }

    /// Closes a connection that has said nothing for `limit`: the feed connects again.
    fn hang_up_after(&self, limit: Duration) {
        let mut heard = self.heard();
        if heard.1.elapsed() >= limit
            && let Some(own) = heard.0.take()
        {
            own.close();
        }
    }

    /// The source is over: so is the feed, whatever it waits for.
    fn end(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.hang_up_after(Duration::ZERO);
    }
}

/// Ends the feed however the source ends.
struct EndFeed(Arc<Feed>);

impl Drop for EndFeed {
    fn drop(&mut self) {
        self.0.end();
    }
}

/// The change feed: reads the view's SSE stream and asks the worker to refetch on every
/// `snapshot` event; reconnects (with a short back-off) when the stream ends, and tells the
/// window how long it waits while the server is out of reach.
fn feed(
    url: Arc<Mutex<Option<String>>>,
    auth: Option<String>,
    tx: Sender<Request>,
    updates: impl Fn(Update),
    feed: &Feed,
) {
    let mut backoff = Duration::from_millis(500);
    let mut lost = false;
    while !feed.stopped() {
        let current = url.lock().map(|u| u.clone()).unwrap_or(None);
        let Some(u) = current else {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };
        let agent = feed.connecting();
        if feed.stopped() {
            return;
        }
        let mut req = agent.get(&u).header("Accept", "text/event-stream");
        if let Some(a) = &auth {
            req = req.header("Authorization", a);
        }
        match req.call() {
            Ok(resp) if resp.status().as_u16() == 200 => {
                backoff = Duration::from_millis(500);
                // back in touch: what was missed meanwhile
                if std::mem::take(&mut lost) && tx.send(Request::Changed).is_err() {
                    return;
                }
                let reader = std::io::BufReader::new(resp.into_body().into_reader());
                for line in reader.lines() {
                    if feed.stopped() {
                        return;
                    }
                    let Ok(line) = line else { break };
                    feed.hears();
                    if line.trim() == "event: snapshot" && tx.send(Request::Changed).is_err() {
                        return;
                    }
                }
                // the stream ended (the server restarted or dropped the view): the worker
                // refetches, which opens a new view if needed
                let _ = tx.send(Request::Changed);
            }
            Ok(resp) if resp.status().as_u16() == 404 => {
                // the view is gone: the worker's next fetch replaces it
                let _ = tx.send(Request::Changed);
            }
            // the server answers and refuses: the worker's next fetch says why
            Ok(resp) if resp.status().as_u16() < 500 => {}
            _ if feed.stopped() => return,
            _ => {
                lost = true;
                updates(Update::Offline {
                    wait_ms: u64::try_from(backoff.as_millis()).unwrap_or(u64::MAX),
                });
            }
        }
        std::thread::sleep(backoff);
        backoff = (backoff * 2).min(Duration::from_secs(5));
    }
}

pub fn run(server: &Server, link: &Link) {
    let mut client = Client::new(server);
    if !valid_workspace(&server.workspace) {
        link.send(Update::Error(format!(
            "`{}` is not a workspace id (letters, digits, -, _ and . only)",
            server.workspace
        )));
        return;
    }
    let host = bicraft_ui::source::host_of(&server.url);
    link.send(Update::Status(format!("{host}…")));
    let events = Arc::new(Mutex::new(None::<String>));
    let feeding = EndFeed(Arc::new(Feed::new()));
    let mut seq = 0u64;
    let mut assets: Arc<Assets> = Arc::new(HashMap::new());
    let mut connected = false;
    // the first fetch opens the view; the feed starts once there is one
    let mut refresh = |client: &mut Client, assets: &mut Arc<Assets>, connected: &mut bool| match load(
        client, assets, &mut seq,
    ) {
        Ok(l) => {
            if !*connected {
                *connected = true;
                link.send(Update::Connected {
                    access: client.access.clone(),
                });
            }
            if let Ok(mut u) = events.lock() {
                *u = client.events_url();
            }
            *assets = Arc::clone(&l.assets);
            link.send(Update::Snapshot(l));
            link.send(Update::Status(String::new()));
            true
        }
        Err(e) => {
            // the next success says so again (the window clears the error)
            *connected = false;
            link.send(Update::Error(format!("{host}: {e}")));
            false
        }
    };
    refresh(&mut client, &mut assets, &mut connected);
    {
        let (events, heard, tx) = (
            Arc::clone(&events),
            Arc::clone(&feeding.0),
            link.requests_tx.clone(),
        );
        let auth = client.auth.clone();
        let updates = link.updates();
        let _ = bicraft_env::threads::let_go(
            std::thread::Builder::new().name("bicraft-feed".into()),
            move || feed(events, auth, tx, updates, &heard),
        );
    }
    loop {
        feeding.0.hang_up_after(SILENT);
        match link.requests.recv_timeout(Duration::from_secs(30)) {
            Ok(Request::Interact(action)) => {
                let r = client.interact(&action).map_err(|e| e.to_string());
                // the next snapshot first, then the answer (as the local source does)
                if r.is_ok() {
                    refresh(&mut client, &mut assets, &mut connected);
                }
                link.send(Update::Interacted(r));
            }
            Ok(Request::Changed) => {
                // coalesce a burst of events into one fetch
                let mut answers = Vec::new();
                let mut ran = Vec::new();
                while let Ok(r) = link.requests.try_recv() {
                    match r {
                        Request::Changed | Request::Shown(_) => {}
                        Request::Stop => return,
                        Request::Interact(a) => answers.push(client.interact(&a).map_err(|e| e.to_string())),
                        Request::Command { tag, id, params } => {
                            let stop = link.calls.flag(tag);
                            let result = client.run_command(&id, &params, stop.as_deref()).0;
                            link.calls.done(tag);
                            ran.push(Update::Ran { tag, result });
                        }
                        Request::ListFiles => ran.push(Update::Files(client.files())),
                        Request::Export { tag, .. } => ran.push(Update::Ran {
                            tag,
                            result: Err(bicraft_ui::source::NO_VIEW_EXPORT.into()),
                        }),
                        Request::EmbedTokens { tag, call } => ran.push(Update::Ran {
                            tag,
                            result: client.embed(&call),
                        }),
                        Request::Reload => {}
                    }
                }
                refresh(&mut client, &mut assets, &mut connected);
                for r in answers {
                    link.send(Update::Interacted(r));
                }
                for u in ran {
                    link.send(u);
                }
            }
            Ok(Request::Command { tag, id, params }) => {
                // a preview a newer one replaces stops (its own flag, `CallFlags`)
                let stop = link.calls.flag(tag);
                let (result, read) = client.run_command(&id, &params, stop.as_deref());
                link.calls.done(tag);
                if result.is_ok() && !read {
                    refresh(&mut client, &mut assets, &mut connected);
                }
                link.send(Update::Ran { tag, result });
            }
            Ok(Request::Shown(_)) => {}
            Ok(Request::ListFiles) => link.send(Update::Files(client.files())),
            Ok(Request::EmbedTokens { tag, call }) => {
                let result = client.embed(&call);
                link.send(Update::Ran { tag, result });
            }
            Ok(Request::Export { tag, .. }) => link.send(Update::Ran {
                tag,
                result: Err(bicraft_ui::source::NO_VIEW_EXPORT.into()),
            }),
            Ok(Request::Reload) => {
                refresh(&mut client, &mut assets, &mut connected);
            }
            Ok(Request::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            // without a feed (a proxy that buffers SSE), still notice changes now and then
            Err(RecvTimeoutError::Timeout) => {
                refresh(&mut client, &mut assets, &mut connected);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unreachable_server_is_a_network_failure() {
        let server = Server {
            url: "http://127.0.0.1:9".into(),
            workspace: "a".into(),
            token: "t".into(),
        };
        let mut c = Client::new(&server);
        assert!(matches!(c.open_view(), Err(Failure::Network(_))));
    }

    /// A server whose connection opens and never says anything more, as one a computer that slept
    /// comes back to: the feed connects again once it is taken for lost, and ends with its source.
    #[test]
    fn a_feed_that_hears_nothing_connects_again_and_ends() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/events", listener.local_addr().unwrap());
        let heard = Arc::new(Feed::new());
        let (tx, _rx) = channel();
        let (ended, end) = channel();
        let f = Arc::clone(&heard);
        std::thread::spawn(move || {
            feed(Arc::new(Mutex::new(Some(url))), None, tx, |_| {}, &f);
            let _ = ended.send(());
        });
        listener.set_nonblocking(true).unwrap();
        let connected = || {
            let until = Instant::now() + Duration::from_secs(30);
            let mut c = loop {
                match listener.accept() {
                    Ok((c, _)) => break c,
                    Err(_) => assert!(Instant::now() < until, "the feed never connected again"),
                }
                std::thread::sleep(Duration::from_millis(10));
            };
            c.set_nonblocking(false).unwrap();
            let _ = c.read(&mut [0u8; 4096]);
            c.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n: here\n\n")
                .unwrap();
            c
        };
        let _first = connected();
        // still within its time: nothing is closed
        heard.hang_up_after(Duration::from_secs(3600));
        assert!(end.recv_timeout(Duration::from_millis(300)).is_err());
        heard.hang_up_after(Duration::ZERO);
        let _second = connected();
        std::thread::sleep(Duration::from_millis(300));
        heard.end();
        assert!(
            end.recv_timeout(Duration::from_secs(30)).is_ok(),
            "the feed outlives its source"
        );
    }

    /// A server with a certificate of the company's own authority (`BICRAFT_CA_FILE`, G434). The
    /// variable is the process's: a child of this test asks.
    #[test]
    fn a_companys_own_authority_is_trusted() {
        const URL: &str = "BICRAFT_TEST_REMOTE_URL";
        if let Ok(url) = std::env::var(URL) {
            let mut c = Client::new(&Server {
                url,
                workspace: "a".into(),
                token: "t".into(),
            });
            let why = match c.open_view() {
                Err(Failure::Network(e)) => e,
                other => format!("answered: {}", other.is_err()),
            };
            println!("CHILD {why}");
            return;
        }
        let server = crate::tls_server::TlsServer::start(|_, _| (404, "{}".into()));
        let dir = crate::tempdir::TempDir::new("remote-authority");
        let file = dir.path().join("ca.pem");
        std::fs::write(&file, &server.ca_pem).unwrap();
        let ask = |ca: Option<&std::path::Path>| {
            let mut c = std::process::Command::new(std::env::current_exe().unwrap());
            c.args(["a_companys_own_authority_is_trusted", "--nocapture"])
                .env(URL, &server.url)
                .env_remove(bicraft_env::authority::CA_FILE);
            if let Some(f) = ca {
                c.env(bicraft_env::authority::CA_FILE, f);
            }
            String::from_utf8_lossy(&c.output().unwrap().stdout).into_owned()
        };
        let asked = || server.requests.load(std::sync::atomic::Ordering::SeqCst);
        let said = ask(None);
        assert!(said.contains(bicraft_env::authority::CA_FILE), "{said}");
        assert_eq!(asked(), 0, "refused before any request");
        let said = ask(Some(&file));
        assert!(asked() > 0, "{said}");
    }
}
