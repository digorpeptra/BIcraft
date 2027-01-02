//! MCP over Streamable HTTP, revision `2026-07-28` only (docs/dev/web-deployment.md, "MCP over HTTP").
//!
//! One endpoint per workspace, `/w/<workspace-id>/mcp`, **POST only** (GET and DELETE answer 405:
//! this revision has no GET stream and no protocol session). Each POST carries one JSON-RPC
//! request or notification:
//!
//! - a notification is answered `202 Accepted` with no body;
//! - a request is answered with one JSON object (`application/json`), or, for `tools/call` when
//!   the client accepts `text/event-stream`, with an SSE stream scoped to that request (comment
//!   keepalives, or `notifications/progress` each second for a request with a `progressToken`, then
//!   the response, then the stream closes).
//!
//! The revision is stateless: there is no `initialize` handshake. Every request carries its
//! protocol version and client capabilities in `params._meta`
//! (`io.modelcontextprotocol/protocolVersion`, `io.modelcontextprotocol/clientCapabilities`),
//! mirrored in the `MCP-Protocol-Version` header; `Mcp-Method` mirrors `method` and `Mcp-Name`
//! mirrors `params.name` (`tools/call`) or `params.uri`. Any header that is missing, malformed or
//! disagrees with the body is a `400` with JSON-RPC error `-32020` (`HeaderMismatch`). Methods:
//! `server/discover`, `tools/list` and `tools/call`, with the stdio server's tools unchanged.
//!
//! BIcraft is stateful, so the workspace is named by the URL: each workspace (a subfolder of the
//! server root) has one engine [`Session`] in server mode rooted at that folder ([`HttpConfig::session`],
//! `docs/dev/server-mode.md`: tool paths are relative to the workspace and cannot leave it, commands
//! denied on a server are hidden from `tools/list` and `list_commands` and refused, network
//! access only with [`HttpConfig::allow_network`]). Reads of a workspace run side by side and changes alone
//! ([`rwgate`]), with a bounded queue (503 beyond); different workspaces run in parallel. Closing the
//! response stream cancels the request: the flag reaches the engine ([`Session::set_cancel`]), which stops
//! what runs.
//!
//! Hardening comes from `bicraft-http` (bounded heads and bodies, deadlines, connection caps per
//! server and per client address), plus a `Host` check (DNS rebinding), an `Origin` allow-list
//! (403 otherwise) and a body cap (8 MiB by default, 413 beyond).
//!
//! Operations (`docs/dev/web-deployment.md`, "Files" and "Probes, stop and idle close"): file upload, download,
//! listing and deletion per workspace at `/w/<id>/files/…` ([`files`]), the probes `/healthz`
//! and `/readyz`, a graceful drain ([`HttpServer::drain`]) and the idle close of workspaces
//! ([`HttpConfig::idle_timeout`]) live in the child modules.

mod beside;
mod departures;
mod embedlists;
mod files;
mod folder;
mod keptviews;
mod lastopen;
mod leaving;
#[cfg(test)]
mod leaving_tests;
mod logins;
mod metrics;
#[cfg(test)]
mod older_versions_tests;
mod ops;
mod outside;
mod overdue;
mod paths;
mod ratelimit;
mod readerlang;
mod readview;
mod reports;
mod reqlog;
mod rest;
mod rwgate;
mod signedout;
mod streams;
mod viewer;

pub use ops::{DrainReport, ShutdownSignal};
pub use ratelimit::RateLimit;
pub use reqlog::{LogFormat, LogSink, log_event};
pub use viewer::CONTROL_HEADER as VIEWER_CONTROL_HEADER;
pub use viewer::COOKIE as VIEWER_COOKIE;

use std::collections::HashMap;
use std::io::{self, Write};
use std::net::{IpAddr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use bicraft_auth::binding::ClientCert;
use bicraft_auth::{Access, Authenticator, Denial};
use bicraft_engine::{RecoveryConfig, ServerConfig, Session};
use bicraft_env::quota::Quota;
use bicraft_http::{Conn, Connections, Handler, Head, Limits, ReadError, Status, StreamLimits, Transport};
pub use bicraft_opc::ZipLimits;
use serde_json::{Map, Value, json};

use crate::{INSTRUCTIONS, INVALID_PARAMS, INVALID_REQUEST, METHOD_NOT_FOUND, PARSE_ERROR, stdio, tools};

/// The only MCP revision served over HTTP (the latest; stdio keeps [`crate::SUPPORTED_VERSIONS`]).
pub const HTTP_PROTOCOL_VERSION: &str = "2026-07-28";
/// Every revision served over HTTP.
pub const HTTP_SUPPORTED_VERSIONS: &[&str] = &[HTTP_PROTOCOL_VERSION];

/// The HTTP headers do not match the body, or a required one is missing or malformed.
pub const HEADER_MISMATCH: i64 = -32020;
/// The requested protocol version is not served (`data: {supported, requested}`).
pub const UNSUPPORTED_PROTOCOL_VERSION: i64 = -32022;
/// BIcraft's own codes, outside the JSON-RPC reserved range (the MCP spec asks for that).
/// The workspace's queue is full (HTTP 503).
pub const WORKSPACE_BUSY: i64 = -31001;
/// No such workspace (HTTP 404).
pub const WORKSPACE_NOT_FOUND: i64 = -31002;
/// Authentication failed or is missing (HTTP 401, 403 or 400 with `WWW-Authenticate`).
pub const UNAUTHORIZED: i64 = -31003;
/// The server is shutting down (HTTP 503 with `Retry-After`).
pub const SHUTTING_DOWN: i64 = -31004;
/// Too many requests from one identity, or too many failed authentications from one address
/// (HTTP 429 with `Retry-After`).
pub const RATE_LIMITED: i64 = -31005;

/// What a caller is told of a fault of the server's own.
pub(crate) const SERVER_FAULT: &str = "internal error: a fault of the server, not of this request; try again, and if it \
    comes back tell who runs the server, whose log has the time of it";

/// The protected resource metadata path (RFC 9728 §3), at the root or followed by the endpoint
/// path.
pub const RESOURCE_METADATA_PATH: &str = "/.well-known/oauth-protected-resource";
/// Where an OIDC provider sends its logout tokens (docs/dev/auth.md, "A sign-out at the provider").
pub const BACKCHANNEL_LOGOUT_PATH: &str = bicraft_auth::logout::PATH;

/// `_meta` keys of the revision.
pub const META_PROTOCOL_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
pub const META_CLIENT_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
pub const META_SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";

/// Request headers of the revision.
pub const H_PROTOCOL_VERSION: &str = "MCP-Protocol-Version";
pub const H_METHOD: &str = "Mcp-Method";
pub const H_NAME: &str = "Mcp-Name";

/// Freshness hint of `tools/list` (the tools never change while the server runs).
const TOOLS_TTL_MS: u64 = 3_600_000;
/// A client that does not drain its socket within this time is dropped.
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// How often a running request checks whether its client went away.
const WATCH_POLL: Duration = Duration::from_millis(50);

/// Which `Host` values the server answers (DNS-rebinding protection).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostPolicy {
    /// `localhost`, `*.localhost`, `127.x.x.x`, `[::1]` (with any port): a loopback server.
    Loopback,
    /// Exactly these `host[:port]` values (ASCII case-insensitive).
    Names(Vec<String>),
}

/// Limits and policies of the HTTP endpoint.
#[derive(Debug, Clone)]
pub struct HttpConfig {
    /// Largest request body (413 beyond). Default 8 MiB.
    pub max_body_bytes: usize,
    /// Browser origins allowed to call the endpoint (`scheme://host[:port]`, exact, ASCII
    /// case-insensitive). A request whose `Origin` is not listed gets 403; agents send none.
    pub allowed_origins: Vec<String>,
    pub hosts: HostPolicy,
    /// Tool calls per workspace, running and waiting (503 beyond). Default 8.
    pub queue_per_workspace: usize,
    /// Open sessions at most (503 for a new workspace beyond). Default 64.
    pub max_workspaces: usize,
    /// Open connections, in total and per client address. Defaults 128 and 32.
    pub max_connections: usize,
    pub max_connections_per_ip: Option<usize>,
    /// Request head bounds (16 KiB, 64 headers, 2 KiB targets, 10 s).
    pub head_limits: Limits,
    /// The body must arrive within this time. Default 60 s.
    pub body_deadline: Duration,
    /// SSE comment keepalive interval. Default 15 s.
    pub keepalive: Duration,
    /// Network access of the workspaces' sessions (the Databricks connector of `model.refresh`,
    /// `docs/dev/server-mode.md`). Default off; `bicraft-cli serve --allow-network` or
    /// `BICRAFT_SERVER_NETWORK=1` turns it on.
    pub allow_network: bool,
    /// Addresses of this machine or of its link the connectors may reach all the same
    /// (`--connect-near IP:PORT`, docs/dev/server-mode.md, "Where the connectors connect"). Default none.
    pub connect_near: Vec<SocketAddr>,
    /// Authentication and the workspace ACL (`docs/dev/auth.md`). `None`: no authentication, and the
    /// server only listens on loopback addresses.
    pub auth: Option<Arc<Authenticator>>,
    /// Largest file upload (`PUT /w/<id>/files/…`, a zipped project too), 413 beyond. Default
    /// 4 GiB.
    pub max_upload_bytes: u64,
    /// Time limits of an upload body: the longest stall (default 30 s) and the whole upload
    /// (default 2 h).
    pub upload_limits: StreamLimits,
    /// Caps of a zipped project's extraction (entries, bytes, expansion ratio).
    pub zip_limits: ZipLimits,
    /// How long an upload or a deletion waits for the workspace's running tool call before it
    /// answers 503. Default 30 s.
    pub commit_wait: Duration,
    /// Close a workspace's session after this long without a tool call (`None`, the default:
    /// never). A session with unsaved changes is never closed for idleness; the next call reopens
    /// the file lazily.
    pub idle_timeout: Option<Duration>,
    /// `/readyz` answers 503 while BIcraft's reserved memory is above this percentage of
    /// `BICRAFT_MEMORY_LIMIT` (`None`, the default: memory is not checked; without a limit it
    /// never is).
    pub ready_memory_percent: Option<u8>,
    /// Where Prometheus scrapes `/metrics` (`None`, the default: no metrics listener). A listener
    /// of its own, without authentication, serving `/metrics` and the probes `/healthz` and
    /// `/readyz`; the MCP listener never serves `/metrics` ([`metrics`]).
    pub metrics_listen: Option<SocketAddr>,
    /// Per-workspace metric series (label `workspace`; off by default: bounded by the workspace
    /// folders, capped at 1024).
    pub metrics_workspace_label: bool,
    /// The metrics listener speaks TLS too (`--metrics-tls`), with the acceptor of
    /// [`HttpConfig::tls`] (its certificate, its client certificates asked for, its reloads; a
    /// client certificate stays optional there even when the MCP port requires one);
    /// plain HTTP is then refused on that port. Needs `tls` and `metrics_listen`. Off by default:
    /// plain HTTP, the port being cluster-internal.
    pub metrics_tls: bool,
    /// The log: text (the default; no per-request line) or one JSON line per request
    /// ([`reqlog`]).
    pub log_format: LogFormat,
    /// Where log lines go (`None`: stderr).
    pub log_sink: Option<LogSink>,
    /// Serve the live viewer of each workspace at `/w/<id>/view/` ([`viewer`]). Default on.
    pub viewer: bool,
    /// The viewer's address gives the HTML page (`--ui html`), not the browser app. Default off.
    pub viewer_html: bool,
    /// The language of the words BIcraft writes in a report for whoever gives none (`--lang`,
    /// docs/dev/server-mode.md, "The reader's language"), and of the workspaces' sessions. Default none:
    /// English.
    pub ui_language: Option<bicraft_engine::UiLanguage>,
    /// The fonts the browser app gets the characters it lacks from (`GET …/view/api/font/…`):
    /// `--font-dir`, `BICRAFT_FONT_DIRS` and the system's on the command line. Default none.
    pub faces: Arc<bicraft_render::face_server::FaceServer>,
    /// Read-only copies of saved files kept for readers at most (one per file; [`readview`]).
    /// Default 1.
    pub viewer_copies: usize,
    /// Browser views (pages) kept per workspace at most (the least recently used goes beyond).
    /// Default 256.
    pub max_viewers: usize,
    /// Read-only tool calls (and viewer reads) running at once on one workspace's session
    /// (`--max-concurrent-reads`, default 4; 1 runs them one at a time). Calls that may change the
    /// session always run alone, and a waiting one goes before new reads.
    pub max_concurrent_reads: usize,
    /// Reads waiting for one of those places at most, on one session (`--max-waiting-reads`,
    /// default 64); beyond, a read is refused at once (503, `Retry-After`).
    pub max_waiting_reads: usize,
    /// Document views (a private session on one workspace file, [`viewer`]: the browser's
    /// document tabs) one identity may hold open at once, over every workspace. Default 8 (the
    /// UI's cap of document tabs).
    pub max_views_per_user: usize,
    /// Document views open at once on one workspace, whoever holds them. Default 32.
    pub max_views_per_workspace: usize,
    /// A document view without a request or an open event stream for this long is closed; one
    /// with unsaved edits is kept four times as long, then closed (its edits stay in the recovery
    /// journal when [`HttpConfig::recovery_dir`] is set, else they are lost). Default 30 min.
    pub view_idle: Duration,
    /// The time [`HttpConfig::idle_timeout`] and [`HttpConfig::view_idle`] are measured by, when
    /// the caller moves it itself (tests). `None`, the default: the time since the server started.
    pub idle_clock: Option<IdleClock>,
    /// Auto-recovery (`docs/dev/recovery.md`): the folder where editor sessions journal their unsaved
    /// edits, one subfolder per workspace (`--recovery-dir`). A view that expires, a session
    /// dropped with unsaved edits or a server restart then loses nothing: reopening the file offers
    /// them back. `None` (the default): no journal.
    pub recovery_dir: Option<PathBuf>,
    /// The UI may save PBIP projects automatically (`--allow-autosave`; the snapshot's
    /// `view.limits.autosave`). Off by default.
    pub allow_autosave: bool,
    /// The UI control channel relayed to the browser app pages of each workspace
    /// (`--viewer-control`, [`viewer`]): agents with an editor identity and this token drive and
    /// screenshot their own app pages. `None`, the default: off, the routes answer 404.
    pub viewer_control: Option<ControlToken>,
    /// Requests per authenticated identity (`--rate-limit`, [`ratelimit`]): beyond, 429 with
    /// `Retry-After`. `None`, the default: no limit.
    pub rate_limit: Option<RateLimit>,
    /// Failed authentications per client address (`--auth-failure-limit`): once spent, the
    /// address gets 429 before its credentials are even read. `None`, the default: no limit.
    pub auth_failure_limit: Option<RateLimit>,
    /// How often the API tokens files, and the TLS certificate files of [`HttpConfig::tls`], are
    /// checked for a change and read again ([`bicraft_auth::Authenticator::reload_tokens`],
    /// [`bicraft_http::TlsAcceptor::reload`]). Default 5 s; `None`: never.
    pub tokens_poll: Option<Duration>,
    /// The folder where the viewer's browser logins are kept across restarts (`--viewer-logins-dir`,
    /// [`logins`]): hashed, in an owner-only file. `None`, the default: in memory only.
    pub logins_dir: Option<PathBuf>,
    /// The longest DAX `timeout_ms` a session accepts (`--max-dax-timeout`). Default: the
    /// command's own maximum (600 s); `bicraft-cli serve` always sets its own cap (120 s unless
    /// told otherwise).
    pub max_dax_timeout_ms: u64,
    /// The most commands of one `batch` (`--max-batch`; default 500).
    pub max_batch_steps: usize,
    /// How long a call may run, a whole `batch` included (`--max-command-time`): past it the call
    /// is stopped and its workspace is free again. Default 10 min.
    pub max_command_time: Duration,
    /// The same for a call that refreshes the model (`--max-refresh-time`). Default 2 h.
    pub max_refresh_time: Duration,
    /// The disk a workspace may take, in bytes, its recovery journals included
    /// (`--workspace-quota`, docs/dev/server-mode.md, "Caps"). `None`, the default: what there is.
    pub workspace_quota: Option<u64>,
    /// TLS on the server's own port (`--tls-cert`, `--tls-key`, `--tls-client-ca`,
    /// `--tls-client-crl`, `--tls-require-client-cert`): every connection does its handshake on
    /// its own thread; client
    /// certificates it verifies, and no revocation list revokes, feed the
    /// certificate-bound token check, and the proxy's certificate header is then ignored.
    /// When made from files, they are read again on the [`HttpConfig::tokens_poll`] cadence and
    /// new connections use a changed certificate or revocation list. `None`, the default: plain
    /// HTTP.
    pub tls: Option<bicraft_http::TlsAcceptor>,
    /// Every workspace served read-only (`bicraft-cli serve --read-only`, docs/dev/server-mode.md,
    /// "Read-only servers"): every caller is served as a reader (editors and owners too), nothing
    /// is ever written under the root (no save, upload, deletion or upload temp folder cleanup),
    /// no recovery journal and no autosave, so several processes can serve the same folder at
    /// once (read replicas, docs/dev/kubernetes.md). Off by default.
    pub read_only: bool,
}

/// A clock that moves only when told to ([`HttpConfig::idle_clock`]); its clones are the same clock.
#[derive(Clone, Debug, Default)]
pub struct IdleClock(Arc<AtomicU64>);

impl IdleClock {
    /// Moves the clock on by `by`.
    pub fn advance(&self, by: Duration) {
        let ms = u64::try_from(by.as_millis()).unwrap_or(u64::MAX);
        self.0.fetch_add(ms, Ordering::SeqCst);
    }
}

/// The control token of [`HttpConfig::viewer_control`]: never printed (`Debug` hides it).
#[derive(Clone, PartialEq, Eq)]
pub struct ControlToken(String);

impl ControlToken {
    /// A token of 32 to 256 visible ASCII characters (`bicraft-cli serve` makes 32 random hex
    /// digits).
    pub fn new(token: &str) -> Result<ControlToken, String> {
        let t = token.trim();
        if t.len() < 32 || t.len() > 256 || !t.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("a control token is 32 to 256 visible ASCII characters".into());
        }
        Ok(ControlToken(t.to_string()))
    }

    /// A new random token (128 bits, hex).
    pub fn random() -> Result<ControlToken, String> {
        bicraft_auth::tokens::random_hex(16).map(ControlToken)
    }

    /// The token, to write to its owner-only file.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for ControlToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ControlToken(***)")
    }
}

impl Default for HttpConfig {
    fn default() -> Self {
        Self {
            max_body_bytes: 8 * 1024 * 1024,
            allowed_origins: Vec::new(),
            hosts: HostPolicy::Loopback,
            queue_per_workspace: 8,
            max_workspaces: 64,
            max_connections: 128,
            max_connections_per_ip: Some(32),
            head_limits: Limits {
                max_head_bytes: 16 * 1024,
                max_headers: 64,
                max_target_len: 2048,
                head_deadline: Duration::from_secs(10),
            },
            body_deadline: Duration::from_secs(60),
            keepalive: Duration::from_secs(15),
            allow_network: false,
            connect_near: Vec::new(),
            auth: None,
            max_upload_bytes: 4 * 1024 * 1024 * 1024,
            upload_limits: StreamLimits {
                idle: Duration::from_secs(30),
                deadline: Duration::from_secs(2 * 3600),
            },
            zip_limits: ZipLimits::default(),
            commit_wait: Duration::from_secs(30),
            idle_timeout: None,
            ready_memory_percent: None,
            metrics_listen: None,
            metrics_workspace_label: false,
            metrics_tls: false,
            log_format: LogFormat::Text,
            log_sink: None,
            viewer: true,
            viewer_html: false,
            ui_language: None,
            faces: Arc::default(),
            viewer_copies: 1,
            max_viewers: 256,
            max_concurrent_reads: 4,
            max_waiting_reads: 64,
            max_views_per_user: 8,
            max_views_per_workspace: 32,
            view_idle: Duration::from_secs(30 * 60),
            idle_clock: None,
            recovery_dir: None,
            allow_autosave: false,
            viewer_control: None,
            rate_limit: None,
            auth_failure_limit: None,
            tokens_poll: Some(Duration::from_secs(5)),
            logins_dir: None,
            max_dax_timeout_ms: 600_000,
            max_batch_steps: 500,
            max_command_time: Duration::from_secs(600),
            max_refresh_time: Duration::from_secs(2 * 3600),
            workspace_quota: None,
            tls: None,
            read_only: false,
        }
    }
}

impl HttpConfig {
    /// A fresh server-mode session rooted at the workspace folder `dir` (`docs/dev/server-mode.md`):
    /// every path parameter is resolved inside `dir` (absolute paths, `..` and links leaving it
    /// are refused), commands denied in server mode are refused, network access follows
    /// [`HttpConfig::allow_network`], the caps on DAX timeouts, batches and time apply, and what
    /// it writes counts against `quota`.
    fn session(&self, dir: &Path, quota: Option<Arc<Quota>>) -> Result<Session, String> {
        let mut session = Session::server(
            ServerConfig::new(dir)?
                .allow_network(self.allow_network)
                .max_dax_timeout_ms(self.max_dax_timeout_ms)
                .max_batch_steps(self.max_batch_steps)
                .max_time(self.max_command_time, self.max_refresh_time)
                .with_quota(quota),
        );
        session.ui_language = self.ui_language.clone().unwrap_or_default();
        Ok(session)
    }
}

/// Headers the endpoint reads: each may appear once.
const UNIQUE_HEADERS: &[&str] = &[
    "host",
    "origin",
    "cookie",
    "sec-fetch-site",
    bicraft_view::TOKEN_HEADER,
    viewer::CONTROL_HEADER,
    readerlang::HEADER,
    "content-type",
    "content-length",
    H_PROTOCOL_VERSION,
    H_METHOD,
    H_NAME,
];

/// One workspace: its session, and how many requests (tool calls, viewer reads, file commits) and
/// how many tool calls run or wait for it.
struct Workspace {
    /// Read-only calls share it, the others run alone (`rwgate.rs`).
    session: rwgate::SessionLock<Session>,
    /// Incremented under the workspace map's lock ([`State::checkout`]), so the idle reaper,
    /// which checks it under the same lock, never closes a workspace someone is about to use.
    pending: AtomicUsize,
    /// Tool calls running or waiting: their places in the queue (`queue_per_workspace`). Viewer
    /// reads and file commits count in `pending` only, so they never take a tool call's place.
    calls: AtomicUsize,
    /// Milliseconds since [`State::epoch`] at the last tool call's start or end.
    last_used: AtomicU64,
    /// The file to reopen before the next tool call (after an idle close, or after an upload
    /// replaced the open file). Locked after `session`, never before.
    reopen: Mutex<Option<ops::Reopen>>,
    /// Why that file could not be reopened: told with the errors of the session, empty since.
    not_reopened: Mutex<Option<String>>,
    /// The idle reaper already said this workspace stays open because of unsaved changes.
    warned: AtomicBool,
    /// The file the session has open and the file revision it read ([`readview::Views::file_rev`]):
    /// a `file.save` over a file another session saved since is refused (`file_conflict`).
    file_seen: readview::Seen,
    /// The file the session has open while `model.refresh` runs on it: readers read its saved
    /// state from a copy instead of waiting for the sources ([`readview`]).
    refreshing: Mutex<Option<beside::Refresh>>,
    /// Whether the session may query sources live, as the last command left it: whoever reads it looks at
    /// the age of what they told ([`readview`], `renew_live`).
    live: AtomicBool,
    /// What the session was told of its live sources, as the last command left it: a copy of its saved file reads
    /// them as it does ([`readview`]).
    told: Mutex<Option<Arc<readview::Told>>>,
    /// When a long question last kept live values from being dropped.
    live_held: Mutex<Option<Instant>>,
    /// A question of an editor goes on beside the session ([`beside`]): one at a time.
    beside: AtomicBool,
    /// The uploads and deletions that wait for the session, or have it.
    replacing: AtomicUsize,
    /// Whether another program changed the open file ([`outside`]).
    outside: Mutex<outside::Outside>,
    /// Goes after the session, whose end leaves its journal to whoever opens the file ([`leaving`]). Last field:
    /// they are dropped in this order.
    here: Arc<leaving::Here>,
}

/// [`Workspace::replaces_file`].
struct Replacing<'a>(&'a AtomicUsize);

impl Drop for Replacing<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Clears [`Workspace::refreshing`] when the refresh is over.
struct Refreshing<'a>(&'a Mutex<Option<beside::Refresh>>);

impl Drop for Refreshing<'_> {
    fn drop(&mut self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

impl Workspace {
    /// Says a refresh of `session` runs, until the guard drops.
    fn refresh_starts(&self, session: &Session, dir: &Path) -> Refreshing<'_> {
        let refresh = beside::Refresh::of(session, dir);
        *self.refreshing.lock().unwrap_or_else(|e| e.into_inner()) = refresh;
        Refreshing(&self.refreshing)
    }

    /// Says that an upload or a deletion waits for the session to put another file in place, until the guard drops.
    fn replaces_file(&self) -> Replacing<'_> {
        self.replacing.fetch_add(1, Ordering::SeqCst);
        Replacing(&self.replacing)
    }

    /// Whether a file is left to open before anything is asked of the session. An upload may leave one to who waits
    /// for the session: looked at again once it is held.
    fn to_reopen(&self) -> bool {
        self.reopen.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    /// What to add to an error of `session`: why the file it had is not open.
    fn why_empty(&self, session: &Session) -> Option<String> {
        let mut why = self.not_reopened.lock().unwrap_or_else(|e| e.into_inner());
        if session.source.is_some() || session.model.is_some() || session.report.is_some() {
            *why = None;
        }
        why.clone()
    }

    /// A session with its own queue (a workspace's, or a document view's).
    fn new(session: Session, config: &HttpConfig, now_ms: u64) -> Self {
        Self {
            session: rwgate::SessionLock::new(session, config.max_concurrent_reads, config.max_waiting_reads),
            pending: AtomicUsize::new(0),
            calls: AtomicUsize::new(0),
            last_used: AtomicU64::new(now_ms),
            reopen: Mutex::new(None),
            not_reopened: Mutex::new(None),
            warned: AtomicBool::new(false),
            file_seen: Mutex::new(None),
            outside: Mutex::default(),
            refreshing: Mutex::new(None),
            live: AtomicBool::new(false),
            told: Mutex::new(None),
            live_held: Mutex::new(None),
            beside: AtomicBool::new(false),
            replacing: AtomicUsize::new(0),
            here: Arc::default(),
        }
    }
}

/// The disk a workspace may take.
struct Storage {
    quota: Arc<Quota>,
    /// What the log was told last: that it is nearly full (`false`) or full.
    told: Option<bool>,
}

struct State {
    config: HttpConfig,
    /// The server root, canonical.
    root: PathBuf,
    workspaces: Mutex<HashMap<String, Arc<Workspace>>>,
    /// Workspaces closed for idleness, with the file their next session reopens. Locked after
    /// `workspaces`, never before.
    closed: Mutex<HashMap<String, ops::Reopen>>,
    conns: Arc<Connections>,
    /// Headers that may appear once (lowercase): [`UNIQUE_HEADERS`], `Authorization` and the
    /// identity headers of the trusted-proxy mode.
    unique: Vec<String>,
    stop: AtomicBool,
    /// Draining (shutdown): `/readyz` answers 503 and new requests get 503.
    draining: AtomicBool,
    /// The grace period is over: running uploads and downloads stop.
    abort: AtomicBool,
    /// Requests in progress (probes excepted).
    active: AtomicUsize,
    /// Cancel flags of the running tool calls, raised when the grace period ends.
    running: Mutex<HashMap<u64, ops::RunningCall>>,
    next_call: AtomicU64,
    /// Serializes the final step of a workspace's uploads and deletions (checks, then renames): it
    /// waits for the workspace's tool call, and the other workspaces' do not wait with it.
    commits: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// The disk each workspace may take ([`HttpConfig::workspace_quota`]).
    quotas: Mutex<HashMap<String, Storage>>,
    epoch: Instant,
    /// Counters of `/metrics` ([`metrics`]).
    metrics: metrics::Metrics,
    /// Stops the metrics listener (after the drain, or when the server is dropped).
    metrics_stop: AtomicBool,
    /// The read views and browser views of each workspace ([`readview`], [`viewer`]).
    views: Mutex<HashMap<String, Arc<readview::Views>>>,
    /// The viewer's browser logins.
    logins: Mutex<logins::Logins>,
    /// The sessions their providers ended, as the shared folder has them.
    signed_out: signedout::SignedOut,
    /// The logins' folder failed last time (logged once).
    logins_failed: AtomicBool,
    /// The embed tokens revoked and issued (docs/dev/embedding.md), kept beside the logins when they
    /// are kept on disk.
    embed_lists: embedlists::EmbedLists,
    /// Their folder failed last time (logged once).
    embed_lists_failed: AtomicBool,
    /// Held while a report is looked at for a reader's list, one at a time ([`reports`]).
    looking: Mutex<()>,
    /// What each signed-in reader left in a report ([`keptviews`]).
    kept_views: keptviews::KeptViews,
    /// Viewer event streams open now.
    viewer_streams: AtomicUsize,
    /// Those one thread serves.
    streams: streams::Streams,
    /// The viewer's requests being answered, dropped when their reader leaves.
    departures: departures::Departures,
    /// The last revision of each workspace's closed sessions ([`State::revision_floor`]).
    last_revisions: Mutex<HashMap<String, u64>>,
    /// The last first revision given to a new session, of any workspace or view
    /// ([`State::revision_floor`]).
    last_floor: AtomicU64,
    /// The file each workspace has open, for the next run.
    last_open: lastopen::LastOpen,
    /// Requests per identity ([`HttpConfig::rate_limit`]).
    rate: Option<ratelimit::Buckets<String>>,
    /// Failed authentications per client address ([`HttpConfig::auth_failure_limit`]).
    failures: Option<ratelimit::Buckets<IpAddr>>,
}

/// A running MCP HTTP endpoint. Dropping it stops accepting connections.
pub struct HttpServer {
    addr: SocketAddr,
    state: Arc<State>,
    accept: Option<JoinHandle<()>>,
    /// The idle reaper: what a quiet workspace keeps for its readers, and its session when
    /// [`HttpConfig::idle_timeout`] is set.
    reaper: Option<JoinHandle<()>>,
    /// The metrics listener's address and accept loop, when [`HttpConfig::metrics_listen`] is set.
    metrics_addr: Option<SocketAddr>,
    metrics_accept: Option<JoinHandle<()>>,
    /// The thread that reads the API tokens files again when they change
    /// ([`HttpConfig::tokens_poll`]).
    tokens_watch: Option<JoinHandle<()>>,
    /// The thread that writes what readers left in their reports ([`HttpConfig::logins_dir`]).
    kept_watch: Option<JoinHandle<()>>,
    lists_watch: Option<JoinHandle<()>>,
    /// Gives back the memory that nobody uses any more ([`rest`]).
    rest_watch: Option<JoinHandle<()>>,
    /// The thread that looks for readers who left.
    departures_watch: Option<JoinHandle<()>>,
    /// Looks at the files that other programs may change ([`outside`]).
    outside_watch: Option<JoinHandle<()>>,
    /// The thread that serves the event streams of the open pages.
    streams_serve: Option<JoinHandle<()>>,
    /// The thread that reads the TLS certificate files again when they change
    /// ([`HttpConfig::tls`], on the [`HttpConfig::tokens_poll`] cadence).
    tls_watch: Option<JoinHandle<()>>,
}

impl HttpServer {
    /// Listens on `addr` and serves the workspaces found under `root` (each subfolder is one).
    /// With [`HostPolicy::Loopback`] or without [`HttpConfig::auth`], a non-loopback `addr` is
    /// refused ([`io::ErrorKind::InvalidInput`]).
    pub fn start(addr: SocketAddr, root: impl Into<PathBuf>, config: HttpConfig) -> io::Result<Self> {
        if config.hosts == HostPolicy::Loopback && !addr.ip().is_loopback() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "a loopback server only listens on loopback addresses, not {}",
                    addr.ip()
                ),
            ));
        }
        if config.auth.is_none() && !addr.ip().is_loopback() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "a server without authentication only listens on loopback addresses, not {}",
                    addr.ip()
                ),
            ));
        }
        let root = root.into();
        if !root.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("the workspace root {} is not a folder", root.display()),
            ));
        }
        // canonical (links resolved), so a workspace folder can be checked to stay under it
        let root = std::fs::canonicalize(&root)?;
        let listener = TcpListener::bind(addr)?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        // before the first session: what a caller's expression builds counts against the limit
        bicraft_mem::watch_evaluations();
        bicraft_engine::share_processors();
        // before the first session: an editor's query connects from this machine
        if config.allow_network {
            bicraft_engine::keep_off_this_machine(&config.connect_near);
        }
        let mut unique: Vec<String> = UNIQUE_HEADERS.iter().map(|h| h.to_ascii_lowercase()).collect();
        if let Some(a) = &config.auth {
            unique.extend(a.unique_headers());
        }
        // the metrics listener: its own port, never the MCP one
        if config.metrics_tls && (config.tls.is_none() || config.metrics_listen.is_none()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "TLS on the metrics port needs the server's TLS and a metrics listener \
                 (--tls-cert, --tls-key, --metrics-listen)",
            ));
        }
        let metrics_listener = match config.metrics_listen {
            Some(m) => {
                if m == addr || (m.port() == addr.port() && m.port() != 0 && m.ip().is_unspecified()) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "the metrics listener needs its own address (--metrics-listen)",
                    ));
                }
                let l = TcpListener::bind(m)?;
                l.set_nonblocking(true)?;
                Some(l)
            }
            None => None,
        };
        let metrics_addr = match &metrics_listener {
            Some(l) => Some(l.local_addr()?),
            None => None,
        };
        if config.read_only && (config.recovery_dir.is_some() || config.allow_autosave) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a read-only server keeps no recovery journal and never autosaves",
            ));
        }
        // upload leftovers of an earlier run that did not shut down cleanly (a read-only server
        // writes nothing: another process may be serving the same folder)
        if !config.read_only {
            ops::remove_temp_dirs(&root);
        }
        let metrics = metrics::Metrics::new(config.metrics_workspace_label);
        let (logins, logins_error) = logins::Logins::restore(config.logins_dir.clone());
        let (embed_lists, lists_errors) = embedlists::EmbedLists::restore(config.logins_dir.clone());
        let last_open = lastopen::LastOpen::new(config.logins_dir.as_deref(), config.recovery_dir.as_deref());
        let closed = last_open.restore(&root);
        let state = Arc::new(State {
            last_open,
            metrics,
            metrics_stop: AtomicBool::new(false),
            views: Mutex::new(HashMap::new()),
            logins: Mutex::new(logins),
            signed_out: signedout::SignedOut::new(),
            logins_failed: AtomicBool::new(false),
            embed_lists,
            embed_lists_failed: AtomicBool::new(false),
            looking: Mutex::new(()),
            kept_views: keptviews::KeptViews::restore(config.logins_dir.as_deref()),
            rate: config.rate_limit.map(ratelimit::Buckets::new),
            failures: config.auth_failure_limit.map(ratelimit::Buckets::new),
            viewer_streams: AtomicUsize::new(0),
            streams: streams::Streams::default(),
            departures: departures::Departures::default(),
            last_revisions: Mutex::new(HashMap::new()),
            last_floor: AtomicU64::new(0),
            conns: Connections::new(config.max_connections, config.max_connections_per_ip),
            unique,
            config,
            root,
            workspaces: Mutex::new(HashMap::new()),
            closed: Mutex::new(closed),
            stop: AtomicBool::new(false),
            draining: AtomicBool::new(false),
            abort: AtomicBool::new(false),
            active: AtomicUsize::new(0),
            running: Mutex::new(HashMap::new()),
            next_call: AtomicU64::new(0),
            commits: Mutex::new(HashMap::new()),
            quotas: Mutex::new(HashMap::new()),
            epoch: Instant::now(),
        });
        if let Some(e) = logins_error {
            state.log(
                "warn",
                "viewer",
                &format!("bicraft serve: the kept viewer logins could not be read (starting with none): {e}"),
            );
        }
        if let Some(auth) = &state.config.auth
            && let Err(e) = state.signed_out.sync(state.config.logins_dir.as_deref(), auth)
        {
            state.log(
                "warn",
                "viewer",
                &format!("bicraft serve: the sessions ended at their provider could not be read: {e}"),
            );
        }
        for e in lists_errors {
            state.log(
                "warn",
                "viewer",
                &format!("bicraft serve: a list of embed tokens could not be read (starting with none): {e}"),
            );
        }
        let tokens_watch = match (&state.config.auth, state.config.tokens_poll) {
            (Some(a), Some(every)) if a.has_tokens_files() => {
                let watch_state = Arc::clone(&state);
                Some(
                    thread::Builder::new()
                        .name("bicraft-tokens".into())
                        .spawn(move || watch_tokens(&watch_state, every))?,
                )
            }
            _ => None,
        };
        let kept_watch = if state.kept_views.on_disk() {
            let watch_state = Arc::clone(&state);
            Some(
                thread::Builder::new()
                    .name("bicraft-kept".into())
                    .spawn(move || watch_kept_views(&watch_state))?,
            )
        } else {
            None
        };
        let lists_watch = if state.config.logins_dir.is_some() {
            let watch_state = Arc::clone(&state);
            Some(
                thread::Builder::new()
                    .name("bicraft-embed".into())
                    .spawn(move || {
                        every_until_stop(&watch_state, FOLDER_EVERY, || {
                            viewer::sync_folder(&watch_state);
                        })
                    })?,
            )
        } else {
            None
        };
        let rest_state = Arc::clone(&state);
        let rest_watch = thread::Builder::new()
            .name("bicraft-rest".into())
            .spawn(move || {
                let mut rest = rest::Rest::default();
                every_until_stop(&rest_state, rest::EVERY, || rest.look(&rest_state));
            })?;
        let streams_serve = if state.config.viewer {
            let serve_state = Arc::clone(&state);
            Some(
                thread::Builder::new()
                    .name("bicraft-pages".into())
                    .spawn(move || serve_state.streams.run(&serve_state))?,
            )
        } else {
            None
        };
        let outside_watch = if state.config.viewer && !state.config.read_only {
            let watch_state = Arc::clone(&state);
            Some(
                thread::Builder::new()
                    .name("bicraft-outside".into())
                    .spawn(move || {
                        every_until_stop(&watch_state, outside::EVERY, || outside::look(&watch_state));
                    })?,
            )
        } else {
            None
        };
        let departures_watch = if state.config.viewer {
            let watch_state = Arc::clone(&state);
            Some(
                thread::Builder::new()
                    .name("bicraft-left".into())
                    .spawn(move || watch_state.departures.run(&watch_state.stop))?,
            )
        } else {
            None
        };
        let tls_watch = match (&state.config.tls, state.config.tokens_poll) {
            (Some(_), Some(every)) => {
                let watch_state = Arc::clone(&state);
                Some(
                    thread::Builder::new()
                        .name("bicraft-tls".into())
                        .spawn(move || watch_tls(&watch_state, every))?,
                )
            }
            _ => None,
        };
        let reaper_state = Arc::clone(&state);
        let reaper = thread::Builder::new()
            .name("bicraft-mcp-idle".into())
            .spawn(move || ops::idle_loop(&reaper_state, reaper_state.config.idle_timeout))?;
        let accept_state = Arc::clone(&state);
        let accept = thread::Builder::new()
            .name("bicraft-mcp-http".into())
            .spawn(move || {
                let conn_state = Arc::clone(&accept_state);
                let handler: Handler = Arc::new(move |stream, peer| {
                    let conn = match &conn_state.config.tls {
                        None => Conn::plain(stream),
                        // the handshake, on this connection's own thread; a failed one closes it
                        Some(tls) => match tls.accept(stream) {
                            Ok(c) => c,
                            Err(_) => return,
                        },
                    };
                    handle_connection(conn, peer.ip(), &conn_state);
                });
                bicraft_http::accept_loop(
                    listener,
                    &accept_state.stop,
                    &accept_state.conns,
                    "bicraft-mcp-http-conn",
                    &handler,
                );
            })?;
        let metrics_accept = match metrics_listener {
            Some(listener) => {
                let metrics_state = Arc::clone(&state);
                Some(
                    thread::Builder::new()
                        .name("bicraft-metrics".into())
                        .spawn(move || {
                            // a few scrapers at most: Prometheus, an operator's curl
                            let conns = Connections::new(8, Some(4));
                            let conn_state = Arc::clone(&metrics_state);
                            let handler: Handler = Arc::new(move |stream, peer| {
                                let conn = match &conn_state.config.tls {
                                    // the certificate stays optional here: probes present none
                                    Some(tls) if conn_state.config.metrics_tls => {
                                        match tls.accept_optional_client_cert(stream) {
                                            Ok(c) => c,
                                            Err(_) => return,
                                        }
                                    }
                                    _ => Conn::plain(stream),
                                };
                                metrics::serve_connection(conn, peer.ip(), &conn_state)
                            });
                            bicraft_http::accept_loop(
                                listener,
                                &metrics_state.metrics_stop,
                                &conns,
                                "bicraft-metrics-conn",
                                &handler,
                            );
                        })?,
                )
            }
            None => None,
        };
        Ok(Self {
            addr,
            state,
            accept: Some(accept),
            reaper: Some(reaper),
            metrics_addr,
            metrics_accept,
            tokens_watch,
            kept_watch,
            lists_watch,
            rest_watch: Some(rest_watch),
            departures_watch,
            outside_watch,
            streams_serve,
            tls_watch,
        })
    }

    /// The address of the metrics listener (`None`: no [`HttpConfig::metrics_listen`]).
    pub fn metrics_addr(&self) -> Option<SocketAddr> {
        self.metrics_addr
    }

    /// The Prometheus text exposition `/metrics` serves (also without a metrics listener).
    pub fn metrics_text(&self) -> String {
        metrics::render(&self.state)
    }

    /// Writes a server event to the log in the configured format ([`log_event`]).
    pub fn log(&self, level: &str, event: &str, message: &str) {
        log_event(
            self.state.config.log_format,
            self.state.config.log_sink.as_ref(),
            level,
            event,
            message,
        );
    }

    /// The URL of workspace `id`'s files (`…/files/`).
    pub fn files_url(&self, id: &str) -> String {
        format!("{}://{}/w/{id}/files/", self.state.scheme(), self.addr)
    }

    /// The root of workspace `id`'s live viewer (`…/view/`), which opens its page.
    pub fn view_url(&self, id: &str) -> String {
        format!("{}://{}/w/{id}/view/", self.state.scheme(), self.addr)
    }

    /// The page the live viewer of workspace `id` opens: the browser app (`…/view/app/`), or the
    /// HTML page with [`HttpConfig::viewer_html`] and in a build without the app.
    pub fn view_page_url(&self, id: &str) -> String {
        let app = bicraft_view::webui::opens_app(self.state.config.viewer_html, None);
        format!("{}{}", self.view_url(id), if app { "app/" } else { "" })
    }

    /// Whether the server is draining ([`HttpServer::drain`] started).
    pub fn is_draining(&self) -> bool {
        self.state.draining.load(Ordering::SeqCst)
    }

    /// Open workspace sessions now.
    pub fn open_workspaces(&self) -> usize {
        self.state
            .workspaces
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    /// The address the server listens on (port 0 at start = OS-chosen).
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The endpoint URL of workspace `id`.
    pub fn url(&self, id: &str) -> String {
        format!("{}://{}/w/{id}/mcp", self.state.scheme(), self.addr)
    }

    /// Open connections now.
    pub fn open_connections(&self) -> usize {
        self.state.conns.open()
    }

    /// Blocks until the accept loop ends (it ends when the server is dropped from another
    /// thread, or never: `bicraft-cli serve` runs until killed).
    pub fn wait(mut self) {
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
    }
}

impl Drop for HttpServer {
    fn drop(&mut self) {
        self.state.stop.store(true, Ordering::SeqCst);
        viewer::wake_controls(&self.state);
        // (the threads that look at something now and then sleep parked: they see the stop at once)
        let watches = [
            &self.reaper,
            &self.tokens_watch,
            &self.kept_watch,
            &self.lists_watch,
            &self.rest_watch,
            &self.departures_watch,
            &self.outside_watch,
            &self.tls_watch,
        ];
        for t in watches.into_iter().flatten() {
            t.thread().unpark();
        }
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
        if let Some(reaper) = self.reaper.take() {
            let _ = reaper.join();
        }
        self.state.metrics_stop.store(true, Ordering::SeqCst);
        if let Some(m) = self.metrics_accept.take() {
            let _ = m.join();
        }
        if let Some(t) = self.tokens_watch.take() {
            let _ = t.join();
        }
        if let Some(t) = self.kept_watch.take() {
            let _ = t.join();
        }
        if let Some(t) = self.rest_watch.take() {
            let _ = t.join();
        }
        if let Some(t) = self.lists_watch.take() {
            let _ = t.join();
        }
        if let Some(t) = self.streams_serve.take() {
            let _ = t.join();
        }
        if let Some(t) = self.outside_watch.take() {
            let _ = t.join();
        }
        if let Some(t) = self.departures_watch.take() {
            let _ = t.join();
        }
        if let Some(t) = self.tls_watch.take() {
            let _ = t.join();
        }
    }
}

/// Writes what readers left in their reports to its folder every [`KEPT_EVERY`] when it changed,
/// and once more when the server stops. A failure is logged once until a write works again.
fn watch_kept_views(state: &State) {
    let mut failed = false;
    let mut write = || match state.kept_views.flush() {
        Ok(()) => failed = false,
        Err(e) => {
            if !std::mem::replace(&mut failed, true) {
                state.log(
                    "warn",
                    "viewer",
                    &format!("bicraft serve: readers' kept views could not be written: {e}"),
                );
            }
        }
    };
    every_until_stop(state, KEPT_EVERY, &mut write);
    write();
}

/// How often [`watch_kept_views`] writes.
const KEPT_EVERY: Duration = Duration::from_secs(2);

/// How often what other replicas wrote in the shared folder is taken in: tokens revoked (which every
/// request looks for too), logins ended, sessions ended at their provider.
const FOLDER_EVERY: Duration = Duration::from_secs(1);

/// Reads the API tokens files again whenever they change, every `every`, until the server
/// stops: a good file replaces the tokens at once (no restart), a bad one keeps the previous
/// tokens and is logged (docs/dev/auth.md, "API tokens").
fn watch_tokens(state: &State, every: Duration) {
    let Some(auth) = state.config.auth.as_ref() else {
        return;
    };
    every_until_stop(state, every, || match auth.reload_tokens() {
        Ok(None) => {}
        Ok(Some(n)) => state.log(
            "info",
            "auth",
            &format!("bicraft serve: API tokens file changed: {n} API token(s) now"),
        ),
        Err(e) => state.log(
            "warn",
            "auth",
            &format!("bicraft serve: the API tokens file was not reloaded (the previous tokens stay): {e}"),
        ),
    });
}

/// Reads the TLS certificate and revocation list files again whenever they change, every
/// `every`, until the server stops: a good set serves new connections at once (no restart; open
/// ones keep theirs), a bad one keeps the previous configuration and is logged
/// (docs/dev/auth.md, "Certificate renewal without a restart").
fn watch_tls(state: &State, every: Duration) {
    let Some(tls) = state.config.tls.as_ref() else {
        return;
    };
    every_until_stop(state, every, || match tls.reload() {
        Ok(false) => {}
        Ok(true) => state.log(
            "info",
            "tls",
            "bicraft serve: TLS certificate files changed: new connections use them",
        ),
        Err(e) => state.log(
            "warn",
            "tls",
            &format!("bicraft serve: the TLS files were not reloaded (the previous certificate stays): {e}"),
        ),
    });
}

/// Calls `f` every `every` until the server stops, checking for the stop at least every 200 ms and when
/// the thread is unparked.
fn every_until_stop(state: &State, every: Duration, mut f: impl FnMut()) {
    let tick = every.min(Duration::from_millis(200));
    let mut last = Instant::now();
    while !state.stop.load(Ordering::SeqCst) {
        thread::park_timeout(tick);
        if last.elapsed() < every {
            continue;
        }
        f();
        last = Instant::now();
    }
}

/// Workspace ids: 1 to 64 ASCII letters, digits, `-`, `_` or `.`, not starting with `.`. They name
/// a subfolder of the root, so they can never be a path (`/`, `\`, `..`).
pub fn valid_workspace_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && !id.starts_with('.')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// The workspace id of an endpoint path `/w/<id>/mcp`.
fn route(path: &str) -> Option<&str> {
    let id = path.strip_prefix("/w/")?.strip_suffix("/mcp")?;
    valid_workspace_id(id).then_some(id)
}

/// The workspace id and the document view of a view's endpoint `/w/<id>/mcp/view/<view>`
/// (docs/dev/mcp.md, "Document views"): the same MCP endpoint, on that view's own session.
fn view_route(path: &str) -> Option<(&str, &str)> {
    let (id, vid) = path.strip_prefix("/w/")?.split_once("/mcp/view/")?;
    let hex = vid.len() == 32
        && vid
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    (valid_workspace_id(id) && hex).then_some((id, vid))
}

/// The server's public origin: the configured public URL, else `http://<Host>` (`https://` when
/// the server speaks TLS: a loopback or development server, or one without `--public-url`; the
/// `Host` value has passed the host policy).
fn public_base(state: &State, auth: &Authenticator, host: &str) -> String {
    match auth.public_url() {
        Some(u) => u.to_string(),
        None => format!("{}://{}", state.scheme(), host.to_ascii_lowercase()),
    }
}

thread_local! {
    /// The client certificate of the connection this thread serves (one thread per connection,
    /// set by [`handle_connection`]), so the authentication calls need no plumbing.
    static CLIENT_CERT: std::cell::Cell<ClientCert> = const { std::cell::Cell::new(ClientCert::Proxy) };
}

/// The client certificate of the connection being served ([`CLIENT_CERT`]).
fn client_cert() -> ClientCert {
    CLIENT_CERT.with(std::cell::Cell::get)
}

/// The answer to a request that is not authenticated: 401 (or 403 `insufficient_scope`, 400
/// `invalid_request`) with the `WWW-Authenticate` challenge naming the resource metadata.
fn unauthorized(auth: &Authenticator, denial: &Denial, metadata_url: &str) -> Reject {
    let (code, challenge) = auth.challenge(denial, Some(metadata_url));
    let (status, message) = match code {
        403 => (Status::Forbidden, "insufficient scope"),
        400 => (Status::BadRequest, "malformed credentials"),
        _ => (Status::Unauthorized, "authentication required"),
    };
    let mut r = Reject::new(status, None, UNAUTHORIZED, message);
    r.extra.push(("WWW-Authenticate", challenge));
    r
}

/// The answer once a rate limit is reached: 429 with `Retry-After`.
fn rate_limited(wait: Duration, what: &str) -> Reject {
    let after = ratelimit::retry_after(wait);
    let mut r = Reject::new(
        Status::TooManyRequests,
        None,
        RATE_LIMITED,
        &format!("too many {what}: retry after {after} s"),
    );
    r.extra.push(("Retry-After", after));
    r
}

/// `GET /.well-known/oauth-protected-resource[/w/<id>/mcp]`: the protected resource metadata
/// (RFC 9728) of the server (root) or of one workspace endpoint. Public (no authentication, any
/// origin), the same for any well-formed workspace id so it reveals nothing; 404 without OIDC.
fn resource_metadata(
    stream: &mut Conn,
    state: &State,
    head: &Head,
    host: &str,
    suffix: &str,
) -> Result<Done, Reject> {
    let Some(auth) = state.config.auth.as_ref().filter(|a| a.has_oidc()) else {
        bicraft_http::respond_status(stream, Status::NotFound, &[]);
        return Ok(Done::Answered);
    };
    let base = public_base(state, auth, host);
    let resource = if suffix.is_empty() {
        base
    } else if let Some(id) = route(suffix) {
        format!("{base}/w/{id}/mcp")
    } else {
        bicraft_http::respond_status(stream, Status::NotFound, &[]);
        return Ok(Done::Answered);
    };
    if head.method != "GET" {
        bicraft_http::respond_status(stream, Status::MethodNotAllowed, &[("Allow", "GET")]);
        return Ok(Done::Answered);
    }
    let doc = auth.resource_metadata(&resource).unwrap_or_default();
    let bytes = serde_json::to_vec(&doc).unwrap_or_default();
    let _ = bicraft_http::write_response(
        stream,
        Status::Ok,
        "application/json",
        &[
            ("Cache-Control", "public, max-age=3600"),
            ("Access-Control-Allow-Origin", "*"),
        ],
        &bytes,
    );
    Ok(Done::Answered)
}

impl State {
    /// The access a caller granted `granted` is served with: a reader's on a read-only server
    /// ([`HttpConfig::read_only`]), else its own.
    pub(super) fn served_access(&self, granted: Access) -> Access {
        if self.config.read_only {
            granted.min(Access::Reader)
        } else {
            granted
        }
    }

    /// `https` when the server speaks TLS, else `http`.
    fn scheme(&self) -> &'static str {
        if self.config.tls.is_some() {
            "https"
        } else {
            "http"
        }
    }

    fn host_ok(&self, host: &str) -> bool {
        match &self.config.hosts {
            HostPolicy::Loopback => bicraft_http::host_allowed(host),
            HostPolicy::Names(names) => names.iter().any(|n| n.eq_ignore_ascii_case(host.trim())),
        }
    }

    fn origin_ok(&self, origin: &str) -> bool {
        self.config
            .allowed_origins
            .iter()
            .any(|o| o.eq_ignore_ascii_case(origin.trim()))
    }

    /// The workspace folder of `id`: an existing subfolder of the root whose real location (links
    /// and junctions resolved) is the root's direct child named exactly `id`, so a workspace can
    /// never be another one (a link to it, or another spelling on a case-insensitive file
    /// system) or a folder outside the root. `None`: no such workspace.
    fn workspace_dir(&self, id: &str) -> Option<PathBuf> {
        let dir = std::fs::canonicalize(self.root.join(id)).ok()?;
        let exact =
            dir.parent() == Some(self.root.as_path()) && dir.file_name() == Some(std::ffi::OsStr::new(id));
        (exact && dir.is_dir()).then_some(dir)
    }

    /// A server event in the configured log format ([`log_event`]).
    fn log(&self, level: &str, event: &str, message: &str) {
        log_event(
            self.config.log_format,
            self.config.log_sink.as_ref(),
            level,
            event,
            message,
        );
    }

    /// Before authentication: a client address that spent its failed authentications
    /// ([`HttpConfig::auth_failure_limit`]) gets 429, before its credentials are read. Addresses
    /// count under their [`bicraft_http::peer_key`] (an IPv6 client by its /64).
    fn admit_peer(&self, peer: IpAddr) -> Result<(), Reject> {
        match &self.failures {
            Some(b) => b
                .check(&bicraft_http::peer_key(peer), Instant::now())
                .map_err(|wait| rate_limited(wait, "authentication failures")),
            None => Ok(()),
        }
    }

    /// A failed authentication from `peer` spends its bucket; when the provider could not be asked
    /// about the token, the log says why.
    fn auth_failed(&self, peer: IpAddr) {
        for why in self.config.auth.iter().flat_map(|a| a.take_troubles()) {
            self.log(
                "warn",
                "auth",
                &format!("bicraft serve: warning: tokens cannot be introspected: {why}"),
            );
        }
        if let Some(b) = &self.failures {
            let _ = b.take(&bicraft_http::peer_key(peer), Instant::now());
        }
    }

    /// An authenticated request spends its identity's bucket ([`HttpConfig::rate_limit`]): 429
    /// once empty.
    fn admit_identity(&self, key: &str) -> Result<(), Reject> {
        match &self.rate {
            Some(b) => b
                .take(&key.to_string(), Instant::now())
                .map_err(|wait| rate_limited(wait, "requests")),
            None => Ok(()),
        }
    }

    /// Milliseconds since the server started, or [`HttpConfig::idle_clock`]'s.
    fn now_ms(&self) -> u64 {
        if let Some(clock) = &self.config.idle_clock {
            return clock.0.load(Ordering::SeqCst);
        }
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// The workspace's session, created on first use (with the file an idle close left to
    /// reopen), counted in its `pending` under the map's lock (see [`Workspace::pending`]); the
    /// caller releases it with [`Queued`].
    fn checkout(&self, id: &str, dir: &Path) -> Result<Arc<Workspace>, WorkspaceError> {
        let mut map = self.workspaces.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(w) = map.get(id) {
            w.pending.fetch_add(1, Ordering::SeqCst);
            return Ok(Arc::clone(w));
        }
        if map.len() >= self.config.max_workspaces {
            return Err(WorkspaceError::TooMany);
        }
        let mut session = self.session(dir).map_err(WorkspaceError::Session)?;
        session.set_secured_gauge(self.metrics.secured_gauge(id));
        session.set_recovery(self.recovery_config(id, None));
        // revisions never repeat for a workspace: an `expected_revision` read from an older
        // session (before an idle close, or before a restart) never matches this one
        session.revision = self.revision_floor(id);
        let reopen = self.closed.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
        let w = Workspace::new(session, &self.config, self.now_ms());
        w.pending.store(1, Ordering::SeqCst);
        *w.reopen.lock().unwrap_or_else(|e| e.into_inner()) = reopen;
        let w = Arc::new(w);
        map.insert(id.to_string(), Arc::clone(&w));
        Ok(w)
    }

    /// A fresh session of the workspace folder `dir` ([`HttpConfig::session`]).
    pub(super) fn session(&self, dir: &Path) -> Result<Session, String> {
        self.config.session(dir, self.quota_of(dir))
    }

    /// The disk the workspace in folder `dir` may take ([`HttpConfig::workspace_quota`]).
    pub(super) fn quota_of(&self, dir: &Path) -> Option<Arc<Quota>> {
        let limit = self.config.workspace_quota?;
        let id = dir.file_name()?.to_str()?;
        let mut map = self.quotas.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = map.get(id) {
            return Some(Arc::clone(&s.quota));
        }
        let recovery = self.config.recovery_dir.as_ref().map(|r| r.join(id));
        let folders = std::iter::once(dir.to_path_buf()).chain(recovery).collect();
        let quota = Arc::new(Quota::new(folders, Some(dir.join(ops::TEMP_DIR)), limit));
        map.insert(
            id.to_string(),
            Storage {
                quota: Arc::clone(&quota),
                told: None,
            },
        );
        Some(quota)
    }

    /// What the workspaces used since the server started hold, by a recent count.
    pub(super) fn storage(&self) -> Vec<(String, u64)> {
        let quotas: Vec<(String, Arc<Quota>)> = self
            .quotas
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(id, s)| (id.clone(), Arc::clone(&s.quota)))
            .collect();
        quotas.into_iter().map(|(id, q)| (id, q.used().used)).collect()
    }

    /// `answer` to a write into workspace `id`, with a `warning` when its storage is nearly full.
    fn with_storage(&self, id: &str, dir: &Path, mut answer: Value) -> Value {
        if let Some(why) = self.storage_warning(id, dir) {
            answer["warning"] = json!(why);
        }
        answer
    }

    /// What to tell of the storage of workspace `id` after a write, from 80 % of its quota on. The
    /// log says it once as it gets there, and once when it is full.
    fn storage_warning(&self, id: &str, dir: &Path) -> Option<String> {
        let usage = self.quota_of(dir)?.used();
        let warning = usage.warning();
        let level = warning.as_ref().map(|_| usage.used >= usage.quota);
        let before = self
            .quotas
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(id)
            .map(|s| std::mem::replace(&mut s.told, level))?;
        if let Some(w) = warning.as_ref().filter(|_| level > before) {
            self.log("warn", "storage", &format!("bicraft serve: workspace {id}: {w}"));
        }
        warning
    }

    /// The first revision of a new session of workspace `id`: above every revision its earlier
    /// sessions in this process reached, and above the wall clock in milliseconds (above what
    /// an earlier process can have reached, unless it ran more than one command per millisecond).
    /// Two sessions never start at the same revision, even when opened in the same millisecond
    /// ([`next_floor`]).
    fn revision_floor(&self, id: &str) -> u64 {
        let clock = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        let last = self
            .last_revisions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .copied()
            .unwrap_or(0);
        next_floor(&self.last_floor, clock.max(last.saturating_add(1)))
    }

    /// The commit lock of workspace `id` (which exists: one entry a workspace folder at most).
    fn commit_lock(&self, id: &str) -> Arc<Mutex<()>> {
        let mut map = self.commits.lock().unwrap_or_else(|e| e.into_inner());
        Arc::clone(map.entry(id.to_string()).or_default())
    }

    /// The journal settings of an editor session of workspace `id` (`owner`: a document view's
    /// identity; `None`: the workspace's shared session), when auto-recovery is on.
    pub(super) fn recovery_config(&self, id: &str, owner: Option<&str>) -> Option<RecoveryConfig> {
        let dir = self.config.recovery_dir.as_ref()?.join(id);
        let cfg = RecoveryConfig::new(dir);
        Some(match owner {
            Some(o) => cfg.with_owner_of(o),
            None => cfg,
        })
    }

    /// Remembers the revision a closing session of `id` reached ([`State::revision_floor`]).
    pub(super) fn note_revision(&self, id: &str, revision: u64) {
        let mut map = self.last_revisions.lock().unwrap_or_else(|e| e.into_inner());
        let e = map.entry(id.to_string()).or_insert(0);
        *e = (*e).max(revision);
    }

    /// The workspace's session when one is open, with a queue place taken (released by
    /// [`Queued`]); `None` when it is not open.
    fn checkout_open(&self, id: &str) -> Option<Arc<Workspace>> {
        let map = self.workspaces.lock().unwrap_or_else(|e| e.into_inner());
        let w = map.get(id)?;
        w.pending.fetch_add(1, Ordering::SeqCst);
        Some(Arc::clone(w))
    }
}

/// Why a workspace's session is not available.
enum WorkspaceError {
    /// Too many open workspaces (503).
    TooMany,
    /// The folder cannot be a server root (it vanished, or cannot be read).
    Session(String),
}

// ---------------------------------------------------------------------------------------------
// Responses

fn server_info() -> Value {
    json!({"name": "bicraft", "title": "BIcraft", "version": env!("CARGO_PKG_VERSION")})
}

/// A JSON-RPC error message; `id` is left out when `None` (the request's id was unreadable).
fn rpc_error(id: Option<&Value>, code: i64, message: &str, data: Option<Value>) -> Value {
    let mut error = Map::new();
    error.insert("code".into(), json!(code));
    error.insert("message".into(), json!(message));
    if let Some(d) = data {
        error.insert("data".into(), d);
    }
    let mut o = Map::new();
    o.insert("jsonrpc".into(), json!("2.0"));
    if let Some(id) = id {
        o.insert("id".into(), id.clone());
    }
    o.insert("error".into(), Value::Object(error));
    Value::Object(o)
}

/// A result object completed with the revision's fields: `resultType` and the server's
/// identity in `_meta`.
fn complete(result: Value) -> Value {
    let mut o = match result {
        Value::Object(o) => o,
        other => {
            let mut o = Map::new();
            o.insert("value".into(), other);
            o
        }
    };
    o.insert("resultType".into(), json!("complete"));
    let meta = o.entry("_meta").or_insert_with(|| json!({}));
    if let Value::Object(m) = meta {
        m.insert(META_SERVER_INFO.into(), server_info());
    }
    Value::Object(o)
}

/// Why a request from `origin` is refused, with what would let it in. Only an address is written back.
fn origin_refused(origin: &str) -> String {
    let origin = origin.trim();
    let host = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"));
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']');
    match host {
        Some(h) if !h.is_empty() && h.len() <= 260 && h.chars().all(plain) => format!(
            "this page is at {origin}, an address from which this server takes no change: whoever runs it adds \
             --allow-origin {origin}"
        ),
        _ => {
            "this request's Origin is no address this server takes changes from (--allow-origin)".to_string()
        }
    }
}

fn rpc_result(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": complete(result)})
}

/// The reply that carries a tool's `result`, no path of `prefixes` in it (paths.rs), with the session's `revision`
/// when given. It is written straight from the result where none of its texts names such a path; else, or when it
/// has images, each text of its value is looked at. The bytes are the same.
fn tool_reply(id: &Value, result: tools::ToolResult, prefixes: &[String], revision: Option<u64>) -> String {
    let ended = |mut value: Value| {
        if let Some(r) = revision {
            with_revision(&mut value, r);
        }
        complete(value)
    };
    if let Value::Object(more) = ended(json!({}))
        && let Some(line) = result.line_with(id, &more, |json| !paths::named_in(json, prefixes))
    {
        return line;
    }
    let mut value = result.into_value();
    paths::scrub(&mut value, prefixes);
    let message = json!({"jsonrpc": "2.0", "id": id, "result": ended(value)});
    serde_json::to_string(&message).unwrap_or_default()
}

fn write_json(stream: &mut Conn, status: Status, body: &Value, extra: &[(&str, &str)]) {
    let bytes = serde_json::to_vec(body).unwrap_or_else(|_| {
        br#"{"jsonrpc":"2.0","error":{"code":-32603,"message":"serialization failed"}}"#.to_vec()
    });
    let mut headers = vec![("Cache-Control", "no-store")];
    headers.extend_from_slice(extra);
    let _ = bicraft_http::write_response(stream, status, "application/json", &headers, &bytes);
}

/// An error answer: `status` with a JSON-RPC error body.
struct Reject {
    status: Status,
    body: Value,
    extra: Vec<(&'static str, String)>,
}

impl Reject {
    fn new(status: Status, id: Option<&Value>, code: i64, message: &str) -> Self {
        Self {
            status,
            body: rpc_error(id, code, message, None),
            extra: Vec::new(),
        }
    }

    fn with_data(mut self, data: Value) -> Self {
        if let Some(e) = self.body.get_mut("error").and_then(Value::as_object_mut) {
            e.insert("data".into(), data);
        }
        self
    }

    /// A plain JSON error for the file routes: `{"error": {"code", "message"}}`.
    fn plain(status: Status, code: i64, message: &str) -> Self {
        Self {
            status,
            body: json!({"error": {"code": code, "message": message}}),
            extra: Vec::new(),
        }
    }

    /// The same error without the JSON-RPC envelope (the file routes are not JSON-RPC).
    fn for_files(mut self) -> Self {
        if let Some(e) = self.body.get("error").cloned() {
            self.body = json!({"error": e});
        }
        self
    }

    fn send(self, stream: &mut Conn) {
        let extra: Vec<(&str, &str)> = self.extra.iter().map(|(k, v)| (*k, v.as_str())).collect();
        write_json(stream, self.status, &self.body, &extra);
    }
}

// ---------------------------------------------------------------------------------------------
// Connections

/// What to do with a connection once its request is answered.
enum Close {
    /// Nothing was read: just drop it.
    Drop,
    /// Half-close and discard leftover input ([`bicraft_http::finish`]).
    Finish,
    /// A cancelled request: nothing more is sent.
    Reset,
    /// Left to another thread, which holds it too: it stays open.
    Kept,
}

fn handle_connection(mut stream: Conn, peer: IpAddr, state: &State) {
    if stream.set_write_timeout(Some(WRITE_TIMEOUT)).is_err() {
        return;
    }
    let cert = if stream.is_tls() {
        ClientCert::Tls(
            stream
                .client_certificate()
                .map(|der| bicraft_auth::binding::thumbprint(&der)),
        )
    } else {
        ClientCert::Proxy
    };
    CLIENT_CERT.with(|c| c.set(cert));
    reqlog::begin();
    let close = respond(&mut stream, peer, state);
    // counted and logged before the lingering close, which is not the request's time
    if !matches!(close, Close::Drop) {
        reqlog::end(state);
    }
    match close {
        Close::Drop | Close::Kept => {}
        Close::Finish => bicraft_http::finish(stream),
        Close::Reset => {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }
}

fn respond(stream: &mut Conn, peer: IpAddr, state: &State) -> Close {
    let unique: Vec<&str> = state.unique.iter().map(String::as_str).collect();
    let (head, rest) = match bicraft_http::read_request(stream, &state.config.head_limits, &unique) {
        Ok(r) => r,
        Err(ReadError::Close) => return Close::Drop,
        Err(ReadError::Respond(status)) => {
            bicraft_http::respond_status(stream, status, &[]);
            return Close::Finish;
        }
    };
    reqlog::head(&head);
    // probes: before the Host check (kubelet sends the pod address), no authentication, no data
    if ops::probe(stream, state, &head) {
        return Close::Finish;
    }
    // counted first, then the drain flag checked: a drain that sees no active request never
    // misses one that is about to start
    let _active = ops::Active::enter(&state.active);
    if state.draining.load(Ordering::SeqCst) {
        reqlog::error("shutting_down");
        ops::refuse_draining(stream, &head);
        return Close::Finish;
    }
    match serve(stream, peer, state, &head, rest) {
        Ok(Done::Answered) => {}
        Ok(Done::Kept) => return Close::Kept,
        Ok(Done::Cancelled) => {
            reqlog::outcome("cancelled", Some("cancelled"));
            return Close::Reset;
        }
        Err(mut reject) => {
            paths::scrub(&mut reject.body, &paths::prefixes(&state.root));
            let code = reject
                .body
                .get("error")
                .and_then(|e| e.get("code"))
                .and_then(Value::as_i64);
            // a known JSON-RPC code names the error; anything else falls back to the status class
            if let Some(kind) = code.map(reqlog::error_kind).filter(|k| *k != "other") {
                reqlog::error(kind);
            }
            reject.send(stream);
        }
    }
    Close::Finish
}

enum Done {
    Answered,
    /// Another thread has the connection from now on.
    Kept,
    Cancelled,
}

/// Checks the request in the order of the spec and serves it.
fn serve(stream: &mut Conn, peer: IpAddr, state: &State, head: &Head, rest: Vec<u8>) -> Result<Done, Reject> {
    let plain = |stream: &mut Conn, status: Status, extra: &[(&str, &str)]| {
        bicraft_http::respond_status(stream, status, extra);
        Ok(Done::Answered)
    };
    let host = match head.header("host") {
        None => return plain(stream, Status::BadRequest, &[]),
        Some(h) if !state.host_ok(h) => return plain(stream, Status::Forbidden, &[]),
        Some(h) => h.trim(),
    };
    if let Some(suffix) = head.path.strip_prefix(RESOURCE_METADATA_PATH) {
        return resource_metadata(stream, state, head, host, suffix);
    }
    if head.path == BACKCHANNEL_LOGOUT_PATH {
        return viewer::backchannel_logout(stream, peer, state, head, rest);
    }
    if let Some((id, rest_path)) = viewer::route(&head.path) {
        return viewer::serve(stream, peer, state, head, rest, host, id, rest_path);
    }
    if let Some((id, rest_path)) = files::route(&head.path) {
        // reads may use the viewer's login cookie (its download link); writes never do
        let reading = matches!(head.method.as_str(), "GET" | "HEAD");
        let access = if state.config.auth.is_none() {
            reqlog::caller("local");
            None
        } else {
            let caller = viewer::authenticate(state, peer, head, host, id, reading)?;
            if caller.roles.is_some() {
                return Err(files::refused_under_model_roles());
            }
            Some(caller.access)
        };
        return files::serve(stream, state, head, rest, id, rest_path, access);
    }
    let (id, view) = match (route(&head.path), view_route(&head.path)) {
        (Some(id), _) => (id, None),
        (None, Some((id, vid))) => (id, Some(vid)),
        (None, None) => return plain(stream, Status::NotFound, &[]),
    };
    // no authentication: every caller is an editor (a reader on a read-only server)
    let caller = authorize(state, peer, head, host, id)?;
    let role = tools::Role::from(state.served_access(caller.as_ref().map_or(Access::Editor, |(a, _, _)| *a)));
    // a reader's model roles hold for every command this request runs (docs/dev/auth.md)
    let _served = bicraft_engine::served_roles(caller.as_ref().and_then(|(_, _, r)| r.clone()));
    // a command of the viewer's page answers in its reader's language
    let _language = bicraft_engine::reader_language(readerlang::of_page(head));
    let who = caller.map(|(_, k, _)| k).unwrap_or_default();
    rwgate::set_caller(rwgate::Caller::named(&who, None));
    let not_found = || Reject::new(Status::NotFound, None, WORKSPACE_NOT_FOUND, "no such workspace");
    if head.method != "POST" {
        // no GET stream and no DELETE in this revision (no protocol session)
        return plain(stream, Status::MethodNotAllowed, &[("Allow", "POST")]);
    }
    if let Some(origin) = head.header("origin")
        && !state.origin_ok(origin)
    {
        return Err(Reject::new(
            Status::Forbidden,
            None,
            INVALID_REQUEST,
            &origin_refused(origin),
        ));
    }
    let Some(dir) = state.workspace_dir(id) else {
        return Err(not_found());
    };
    let json_type = head.header("content-type").is_some_and(|t| {
        t.split(';')
            .next()
            .is_some_and(|m| m.trim().eq_ignore_ascii_case("application/json"))
    });
    if !json_type {
        return Err(Reject::new(
            Status::UnsupportedMedia,
            None,
            INVALID_REQUEST,
            "the body must be application/json",
        ));
    }
    let Some(length) = head.content_length else {
        return Err(Reject::new(
            Status::LengthRequired,
            None,
            INVALID_REQUEST,
            "Content-Length is required",
        ));
    };
    if length > state.config.max_body_bytes {
        return Err(Reject::new(
            Status::PayloadTooLarge,
            None,
            INVALID_REQUEST,
            &format!("the body is larger than {} bytes", state.config.max_body_bytes),
        ));
    }
    let accept = Accept::of(head);
    if !accept.json && !accept.sse {
        return Err(Reject::new(
            Status::NotAcceptable,
            None,
            INVALID_REQUEST,
            "Accept must list application/json and text/event-stream",
        ));
    }
    let body = bicraft_http::read_body(stream, rest, length, state.config.body_deadline)
        .map_err(|status| Reject::new(status, None, INVALID_REQUEST, status.line()))?;
    let msg: Value = serde_json::from_slice(&body).map_err(|e| {
        Reject::new(
            Status::BadRequest,
            None,
            PARSE_ERROR,
            &format!("parse error: {e}"),
        )
    })?;
    drop(body);
    let Value::Object(o) = &msg else {
        let why = if msg.is_array() {
            "JSON-RPC batches are not supported: one message per POST"
        } else {
            "the body must be one JSON-RPC message (an object)"
        };
        return Err(Reject::new(Status::BadRequest, None, INVALID_REQUEST, why));
    };
    let Some(method) = o.get("method").and_then(Value::as_str) else {
        let why = if o.contains_key("result") || o.contains_key("error") {
            "clients must not send JSON-RPC responses"
        } else {
            "missing string `method`"
        };
        let id = o.get("id").filter(|i| valid_id(i));
        return Err(Reject::new(Status::BadRequest, id, INVALID_REQUEST, why));
    };
    reqlog::rpc(method);
    let Some(rid) = o.get("id") else {
        // a notification: accepted (this revision defines none on HTTP); a mirrored method
        // header, when sent, must still agree
        if let Some(h) = head.header(H_METHOD)
            && h != method
        {
            return Err(Reject::new(
                Status::BadRequest,
                None,
                HEADER_MISMATCH,
                &format!(
                    "Header mismatch: {H_METHOD} header value '{h}' does not match body value '{method}'"
                ),
            ));
        }
        let _ = bicraft_http::write_empty(stream, Status::Accepted, &[]);
        return Ok(Done::Answered);
    };
    if !valid_id(rid) {
        return Err(Reject::new(
            Status::BadRequest,
            None,
            INVALID_REQUEST,
            "`id` must be a string or a number",
        ));
    }
    let params = match o.get("params") {
        None | Some(Value::Null) => Value::Object(Map::new()),
        Some(p @ Value::Object(_)) => p.clone(),
        Some(_) => {
            return Err(Reject::new(
                Status::BadRequest,
                Some(rid),
                INVALID_PARAMS,
                "`params` must be an object",
            ));
        }
    };
    if method == "initialize" {
        // a legacy client: no fall-forward exists, so say which versions are served
        let requested = params.get("protocolVersion").cloned().unwrap_or(Value::Null);
        return Err(Reject::new(
            Status::BadRequest,
            Some(rid),
            UNSUPPORTED_PROTOCOL_VERSION,
            "this endpoint speaks MCP 2026-07-28 only: no initialize handshake; send each request \
             with _meta io.modelcontextprotocol/protocolVersion and the MCP-Protocol-Version header",
        )
        .with_data(json!({"supported": HTTP_SUPPORTED_VERSIONS, "requested": requested})));
    }
    check_headers(head, rid, method, &params)?;
    check_meta(head, rid, &params)?;
    match method {
        "server/discover" => {
            write_json(
                stream,
                Status::Ok,
                &rpc_result(
                    rid,
                    json!({
                        "supportedVersions": HTTP_SUPPORTED_VERSIONS,
                        "capabilities": {"tools": {}},
                        "instructions": INSTRUCTIONS,
                    }),
                ),
                &[],
            );
            Ok(Done::Answered)
        }
        "tools/list" => {
            write_json(
                stream,
                Status::Ok,
                &rpc_result(
                    rid,
                    json!({
                        "tools": tools::server_tool_definitions_for(role),
                        "ttlMs": TOOLS_TTL_MS,
                        "cacheScope": "private",
                    }),
                ),
                &[],
            );
            Ok(Done::Answered)
        }
        "tools/call" => {
            let view = view.map(|vid| (vid, head.header(bicraft_view::TOKEN_HEADER)));
            call(
                stream, state, id, &dir, rid, &params, accept.sse, role, &who, view,
            )
        }
        other => Err(Reject::new(
            Status::NotFound,
            Some(rid),
            METHOD_NOT_FOUND,
            &format!("method not found: {other}"),
        )),
    }
}

/// Authenticates a request to workspace `id` (MCP endpoint or files): `None` without
/// authentication, else the identity's access level, its key ([`readview::identity_key`]) and
/// the model roles the ACL gives it (docs/dev/auth.md, "Model roles").
/// Authentication comes before anything that
/// could tell whether the workspace exists; a workspace the identity may not open is answered
/// exactly like a missing one (404). The accepted token audiences are the workspace's MCP
/// endpoint and the server's base URL, for the file routes too, so one token serves both.
fn authorize(
    state: &State,
    peer: IpAddr,
    head: &Head,
    host: &str,
    id: &str,
) -> Result<Option<(Access, String, Option<bicraft_engine::ServedRoles>)>, Reject> {
    let Some(auth) = &state.config.auth else {
        reqlog::caller("local");
        return Ok(None);
    };
    let base = public_base(state, auth, host);
    let resource = format!("{base}/w/{id}/mcp");
    reqlog::caller("unauthenticated");
    state.admit_peer(peer)?;
    let identity = auth
        .authenticate_with(peer, client_cert(), |n| head.header(n), &[resource, base.clone()])
        .map_err(|d| {
            state.auth_failed(peer);
            unauthorized(auth, &d, &format!("{base}{RESOURCE_METADATA_PATH}/w/{id}/mcp"))
        })?;
    // the mode only (the label's prefix): never the subject
    reqlog::caller(match identity.label().split(':').next() {
        Some("oidc") => "oidc",
        Some("proxy") => "proxy",
        Some("token") => "token",
        _ => "other",
    });
    let key = readview::identity_key(&identity);
    state.admit_identity(&key)?;
    let access = auth
        .access(&identity, id)
        .ok_or_else(|| Reject::new(Status::NotFound, None, WORKSPACE_NOT_FOUND, "no such workspace"))?;
    let roles = viewer::served_roles(auth, &identity, id)?;
    Ok(Some((access, key, roles)))
}

fn valid_id(id: &Value) -> bool {
    id.is_string() || id.is_number()
}

/// What the client's `Accept` lists.
struct Accept {
    json: bool,
    sse: bool,
}

impl Accept {
    fn of(head: &Head) -> Self {
        let mut any = false;
        let (mut json, mut sse, mut wildcard) = (false, false, false);
        for value in head.headers_named("accept") {
            for item in value.split(',') {
                any = true;
                let media = item.split(';').next().unwrap_or_default().trim();
                if media.eq_ignore_ascii_case("application/json") {
                    json = true;
                } else if media.eq_ignore_ascii_case("text/event-stream") {
                    sse = true;
                } else if media == "*/*" || media.eq_ignore_ascii_case("application/*") {
                    wildcard = true;
                }
            }
        }
        // no Accept at all accepts anything; a wildcard gets plain JSON
        Self {
            json: json || wildcard || !any,
            sse,
        }
    }
}

/// A header value as RFC 9110 allows it: visible ASCII, spaces and tabs.
fn header_safe(v: &str) -> bool {
    v.bytes().all(|b| b == b'\t' || (b' '..=b'~').contains(&b))
}

/// Checks the mirrored headers against the body (`-32020` otherwise).
fn check_headers(head: &Head, rid: &Value, method: &str, params: &Value) -> Result<(), Reject> {
    let mismatch = |why: String| Reject::new(Status::BadRequest, Some(rid), HEADER_MISMATCH, &why);
    for name in [H_PROTOCOL_VERSION, H_METHOD, H_NAME] {
        if head.header(name).is_some_and(|v| !header_safe(v)) {
            return Err(mismatch(format!(
                "Header mismatch: {name} has invalid characters"
            )));
        }
    }
    if head.header(H_PROTOCOL_VERSION).is_none_or(str::is_empty) {
        return Err(mismatch(format!(
            "Header mismatch: the {H_PROTOCOL_VERSION} header is required"
        )));
    }
    match head.header(H_METHOD) {
        None => {
            return Err(mismatch(format!(
                "Header mismatch: the {H_METHOD} header is required"
            )));
        }
        Some(h) if h != method => {
            return Err(mismatch(format!(
                "Header mismatch: {H_METHOD} header value '{h}' does not match body value '{method}'"
            )));
        }
        Some(_) => {}
    }
    let named = match method {
        "tools/call" | "prompts/get" => Some(params.get("name")),
        "resources/read" => Some(params.get("uri")),
        _ => None,
    };
    if let Some(body_name) = named {
        let Some(raw) = head.header(H_NAME) else {
            return Err(mismatch(format!(
                "Header mismatch: the {H_NAME} header is required for {method}"
            )));
        };
        let Some(value) = decode_header_value(raw) else {
            return Err(mismatch(format!("Header mismatch: {H_NAME} is not valid base64")));
        };
        if body_name.and_then(Value::as_str) != Some(value.as_str()) {
            return Err(mismatch(format!(
                "Header mismatch: {H_NAME} header value does not match the body's {}",
                if method == "resources/read" {
                    "params.uri"
                } else {
                    "params.name"
                }
            )));
        }
    }
    Ok(())
}

/// Checks the per-request `_meta` fields (`-32602` when missing), that the version header agrees
/// with them (`-32020`) and that the version is served (`-32022`).
fn check_meta(head: &Head, rid: &Value, params: &Value) -> Result<(), Reject> {
    let invalid = |why: &str| Reject::new(Status::BadRequest, Some(rid), INVALID_PARAMS, why);
    let meta = params.get("_meta").and_then(Value::as_object);
    let Some(version) = meta
        .and_then(|m| m.get(META_PROTOCOL_VERSION))
        .and_then(Value::as_str)
    else {
        return Err(invalid(&format!(
            "params._meta[\"{META_PROTOCOL_VERSION}\"] is required"
        )));
    };
    if !meta
        .and_then(|m| m.get(META_CLIENT_CAPABILITIES))
        .is_some_and(Value::is_object)
    {
        return Err(invalid(&format!(
            "params._meta[\"{META_CLIENT_CAPABILITIES}\"] is required"
        )));
    }
    let header = head.header(H_PROTOCOL_VERSION).unwrap_or_default();
    if header != version {
        return Err(Reject::new(
            Status::BadRequest,
            Some(rid),
            HEADER_MISMATCH,
            &format!(
                "Header mismatch: {H_PROTOCOL_VERSION} header value '{header}' does not match body value '{version}'"
            ),
        ));
    }
    if !HTTP_SUPPORTED_VERSIONS.contains(&version) {
        return Err(Reject::new(
            Status::BadRequest,
            Some(rid),
            UNSUPPORTED_PROTOCOL_VERSION,
            "Unsupported protocol version",
        )
        .with_data(json!({"supported": HTTP_SUPPORTED_VERSIONS, "requested": version})));
    }
    Ok(())
}

/// A header value, decoded when it uses the `=?base64?…?=` sentinel; `None` when that encoding
/// is broken or does not decode to UTF-8.
fn decode_header_value(raw: &str) -> Option<String> {
    match raw.strip_prefix("=?base64?").and_then(|r| r.strip_suffix("?=")) {
        Some(b64) => String::from_utf8(base64_decode(b64)?).ok(),
        None => Some(raw.to_string()),
    }
}

/// Standard base64 with padding (RFC 4648 §4).
fn base64_decode(s: &str) -> Option<Vec<u8>> {
    fn sextet(c: u8) -> Option<u32> {
        Some(u32::from(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        }))
    }
    let bytes = s.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let groups = bytes.chunks(4).count();
    for (i, chunk) in bytes.chunks(4).enumerate() {
        let last = i + 1 == groups;
        let pad = chunk.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && !last) {
            return None;
        }
        let mut n = 0u32;
        for (j, &c) in chunk.iter().enumerate() {
            let v = if j >= 4 - pad { 0 } else { sextet(c)? };
            n = (n << 6) | v;
        }
        let [_, a, b, c] = n.to_be_bytes();
        out.push(a);
        if pad < 2 {
            out.push(b);
        }
        if pad < 1 {
            out.push(c);
        }
    }
    Some(out)
}

// ---------------------------------------------------------------------------------------------
// tools/call

/// Releases a queue place on drop.
struct Queued<'a>(&'a AtomicUsize);

impl Drop for Queued<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[allow(clippy::too_many_arguments)]
fn call(
    stream: &mut Conn,
    state: &State,
    id: &str,
    dir: &Path,
    rid: &Value,
    params: &Value,
    sse: bool,
    role: tools::Role,
    who: &str,
    view: Option<(&str, Option<&str>)>,
) -> Result<Done, Reject> {
    let name = params.get("name").and_then(Value::as_str).ok_or_else(|| {
        Reject::new(
            Status::BadRequest,
            Some(rid),
            INVALID_PARAMS,
            "missing string `name`",
        )
    })?;
    let args = match params.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(a @ Value::Object(_)) => a.clone(),
        Some(_) => {
            return Err(Reject::new(
                Status::BadRequest,
                Some(rid),
                INVALID_PARAMS,
                "`arguments` must be an object",
            ));
        }
    };
    if !tools::is_tool(name) {
        return Err(Reject::new(
            Status::BadRequest,
            Some(rid),
            INVALID_PARAMS,
            &format!("unknown tool `{name}` (see tools/list)"),
        ));
    }
    // fixed labels only: the tool's static name and the engine command id, never a parameter
    let label = tools::command_label(name, &args);
    if let Some(tool) = tools::static_tool_name(name) {
        reqlog::tool(tool, label);
    }
    let command = state.metrics.command_index(label);
    let busy = |why: &str| {
        state.metrics.busy.fetch_add(1, Ordering::Relaxed);
        let mut r = Reject::new(Status::Unavailable, Some(rid), WORKSPACE_BUSY, why);
        r.extra.push(("Retry-After", "1".into()));
        r
    };
    let reader = role == tools::Role::Reader && (state.config.auth.is_some() || state.config.read_only);
    // a document view's endpoint runs on that view's own session (docs/dev/mcp.md, "Document views")
    let mut bound: Option<&str> = None;
    let workspace = if let Some((vid, token)) = view {
        let views = state.views(id);
        viewer::purge_doc_views(state, id, &views);
        let key = if who.is_empty() { "local" } else { who };
        match views.doc_binding(vid, key, token, state.now_ms()) {
            Err((status, why)) => {
                let code = if status == Status::NotFound {
                    WORKSPACE_NOT_FOUND
                } else {
                    INVALID_REQUEST
                };
                return Err(Reject::new(status, Some(rid), code, why));
            }
            // a reader's view reads the saved state of its file
            Ok(viewer::DocView::Read(_)) => {
                return reader_call(
                    stream,
                    state,
                    id,
                    dir,
                    rid,
                    name,
                    &args,
                    sse,
                    who,
                    command,
                    Some(vid),
                    stdio::progress_token(params),
                );
            }
            Ok(viewer::DocView::Edit(w)) if reader => {
                drop(Queued(&w.pending));
                return Err(Reject::new(
                    Status::Forbidden,
                    Some(rid),
                    INVALID_REQUEST,
                    "this view was opened with editor access, which this identity no longer has: reload it",
                ));
            }
            Ok(viewer::DocView::Edit(w)) => {
                bound = Some(vid);
                w
            }
        }
    } else {
        // a reader reads the saved state, never the editor session's unsaved edits (readview.rs)
        if reader {
            let token = stdio::progress_token(params);
            return reader_call(
                stream, state, id, dir, rid, name, &args, sse, who, command, None, token,
            );
        }
        state.checkout(id, dir).map_err(|e| match e {
            WorkspaceError::TooMany => busy("too many open workspaces; try again later"),
            WorkspaceError::Session(why) => Reject::new(
                Status::InternalError,
                Some(rid),
                -32603,
                &format!("the workspace cannot be opened: {why}"),
            ),
        })?
    };
    let _queued = Queued(&workspace.pending);
    // the queue's places are the tool calls' own: waiting viewer reads never fill it
    let place = workspace.calls.fetch_add(1, Ordering::SeqCst);
    let _call = Queued(&workspace.calls);
    if place >= state.config.queue_per_workspace {
        return Err(busy("the workspace's queue is full; try again"));
    }
    // (what a view of theirs that goes leaves is there when they look for it)
    if bound.is_some() && matches!(label, "file.open" | "recovery.list" | "recovery.apply" | "batch") {
        state
            .views(id)
            .leaving
            .wait(if who.is_empty() { "local" } else { who });
    }
    // a question of theirs that went on beside the session is stopped with those that run on it
    let halted = tools::cancels_queries(name, &args).then(|| ops::stop_queries(state, id, who));
    let queued_at = Instant::now();
    let Ok(watch_stream) = stream.try_clone() else {
        return Err(Reject::new(
            Status::InternalError,
            Some(rid),
            -32603,
            SERVER_FAULT,
        ));
    };
    if sse && bicraft_http::write_sse_head(stream, &[]).is_err() {
        return Ok(Done::Cancelled);
    }
    let cancel = Arc::new(AtomicBool::new(false));
    // the drain raises every running call's flag when the grace period ends
    let registered = ops::Running::register(state, Arc::clone(&cancel));
    let keepalive = sse.then_some(state.config.keepalive);
    let token = stdio::progress_token(params).filter(|_| sse);
    let doing = stdio::Doing::default();
    // read-only calls share the session (`rwgate.rs`); a call that may change it, or a pending
    // reopen to apply first, runs alone
    let shared = !workspace.to_reopen() && tools::runs_shared(name, &args);
    // (while the session is refreshed, its editors read what it was before)
    let before = shared.then(|| state.meanwhile(&workspace, dir)).flatten();
    let before_refresh = std::cell::OnceCell::new();
    let workspace = before.unwrap_or_else(|| Arc::clone(&workspace));
    // the file revisions of the workspace's files (per-file save checks)
    let files = state.views(id);
    let mut guard: Option<SessionGuard<'_>> = None;
    let mut result = None;
    let mut ran: Option<Duration> = None;
    let mut changed = false;
    let mut refused = false;
    let mut revision = 0u64;
    // the file the call wrote, where it is one
    let mut written: Option<String> = None;
    // a question that can go on beside the session gives way to a command that waits for it, once
    let gives_way = rwgate::GiveWay::default();
    // whose edit it is: the editors of a workspace share its session, each undoes their own
    let _author = bicraft_engine::author(Some(if who.is_empty() { "local" } else { who }));
    let overdue = shared.then(|| Arc::new(overdue::Overdue::of(state, id, rid, name, &args, sse)));
    let begins = || {
        if let Some(o) = &overdue {
            o.begins();
        }
    };
    if shared && state.renew_live(&workspace, None) {
        match bound {
            Some(vid) => files.bump_view(vid),
            None => files.bump(),
        }
    }
    thread::scope(|_| {
        let watcher = Watcher::start(
            watch_stream,
            &cancel,
            keepalive,
            token.map(|t| (t, doing.clone())),
            overdue.clone(),
        );
        // (whoever left waits for nothing, and nobody waits behind them)
        let left = || cancel.load(Ordering::SeqCst);
        let waiting = Some(&state.metrics.waiting);
        let session = if shared {
            let way = tools::runs_query(name, &args).then(|| Arc::clone(&gives_way));
            // (a refresh that takes the session while this waits for it)
            let refreshed = || state.refresh_has_begun(&workspace);
            let own = loop {
                let own = workspace
                    .session
                    .read_until(waiting, &|| left() || refreshed(), way.clone());
                // (an upload that had it meanwhile left the new file to open)
                if own.is_none() || !workspace.to_reopen() {
                    break own;
                }
                drop(own);
                let _ = state.reopen_first(id, &workspace);
            };
            match own {
                None if !left() => {
                    let before = state.meanwhile(&workspace, dir);
                    let from: &Arc<Workspace> =
                        before_refresh.get_or_init(|| before.unwrap_or_else(|| Arc::clone(&workspace)));
                    from.session.read_until(waiting, &left, way)
                }
                own => own,
            }
            .map(SessionGuard::Read)
        } else {
            let t = Instant::now();
            let g = workspace.session.write_until(waiting, &left);
            state.metrics.write_wait.observe(t.elapsed());
            g.map(SessionGuard::Write)
        };
        let Some(session) = session else {
            watcher.finish();
            return;
        };
        let session = guard.insert(session);
        state.metrics.queue_wait.observe(queued_at.elapsed());
        let _running = state.metrics.calling();
        let _reading = shared.then(|| state.metrics.reading());
        workspace.last_used.store(state.now_ms(), Ordering::SeqCst);
        workspace.warned.store(false, Ordering::SeqCst);
        if !cancel.load(Ordering::SeqCst) {
            begins();
            // (a stop that comes while it passes from the session to another one finds it too)
            if shared && tools::runs_query(name, &args) {
                registered.asks(id, who);
            }
            let before = session.session().revision;
            let t = Instant::now();
            let (r, was_refused) = match session {
                SessionGuard::Read(s) => {
                    // (unless its session could not be made again beside it)
                    let _stop = beside::possible(state, &workspace, s)
                        .then(|| bicraft_engine::stop_with(Arc::clone(&gives_way)));
                    tools::call_tool_shared(s, name, &args, role, Some(Arc::clone(&cancel)))
                }
                SessionGuard::Write(session) => {
                    // a file an idle close (or an upload over the open file) left to reopen
                    let t = Instant::now();
                    if let Some(ok) = state.apply_reopen(id, &workspace, session) {
                        changed = true;
                        // a lazy reopen is a file.open too
                        let outcome = if ok {
                            metrics::Outcome::Ok
                        } else {
                            metrics::Outcome::Error
                        };
                        let open = state.metrics.command_index("file.open");
                        state.metrics.command(open, t.elapsed(), outcome);
                    }
                    // a save over a file another session saved since this one read it: refused,
                    // nothing written (docs/dev/mcp.md, "Document views")
                    // (a refresh of the open PBIX writes it in place too)
                    let refreshes = tools::refreshes_in_place(name, &args, session);
                    let conflict = (tools::saves_in_place(name, &args) || refreshes)
                        .then(|| files.conflict(&workspace.file_seen, session))
                        .flatten();
                    match conflict {
                        Some(c) => {
                            state.metrics.conflicts.fetch_add(1, Ordering::Relaxed);
                            (c, false)
                        }
                        None => {
                            let before = session.revision;
                            session.set_cancel(Some(Arc::clone(&cancel)));
                            doing.of(session);
                            let refreshing =
                                tools::refreshes(name, &args).then(|| workspace.refresh_starts(session, dir));
                            let r = tools::call_tool_role(session, name, &args, role);
                            let reads_file = label == "file.open" || label == "file.take_changes";
                            drop(refreshing);
                            session.set_cancel(None);
                            changed |= session.revision != before;
                            let ok = !r.0.is_error && !r.1;
                            if ok && (tools::saves(name, &args) || refreshes) {
                                files.saved(&workspace.file_seen, session);
                            } else {
                                files.note(&workspace.file_seen, session, ok && reads_file);
                            }
                            if ok && tools::changes_rows(name, &args) {
                                files.rows_changed(&workspace.file_seen, session);
                            }
                            let one =
                                tools::saves(name, &args) || refreshes || tools::changes_rows(name, &args);
                            if ok && one && label != "batch" {
                                written = ops::Reopen::of(session).map(|o| o.path().to_string());
                            }
                            if ok && reads_file {
                                state.check_roles(id, session);
                            }
                            r
                        }
                    }
                }
            };
            if tools::is_conflict(&r) {
                state.metrics.conflicts.fetch_add(1, Ordering::Relaxed);
            }
            let mut r = r;
            if r.is_error
                && let Some(why) = workspace.why_empty(session.session())
                && let Some(Value::String(error)) = r.structured.get_mut("error")
            {
                *error = format!("{error}; {why}");
            }
            changed |= session.session().revision != before;
            revision = session.session().revision;
            if bound.is_none()
                && changed
                && let Some(open) = ops::Reopen::of(session.session())
                && let Err(why) = state.last_open.note(id, &open)
            {
                state.log(
                    "warn",
                    "reopen",
                    &format!(
                        "workspace {id}: the file it has open could not be noted for the next start: {why}"
                    ),
                );
            }
            workspace
                .live
                .store(session.session().queries_live(), Ordering::SeqCst);
            readview::Told::note(&workspace.told, session.session());
            let gave_way = gives_way.load(Ordering::SeqCst) && r.is_error && !cancel.load(Ordering::SeqCst);
            let (r, was_refused) = if gave_way {
                // (its precondition held when it was asked)
                let args = tools::without_precondition(&args);
                let ask = |s: &Session| {
                    begins();
                    tools::call_tool_shared(s, name, &args, role, Some(Arc::clone(&cancel)))
                };
                match beside::Beside::of(state, &workspace, session.session(), dir) {
                    Some(aside) => {
                        // (the command that waits takes the session)
                        drop(guard.take());
                        aside.answer(state, dir, ask).or_else(|| {
                            // the file changed meanwhile: asked of the session as it is then, which it keeps
                            state.reopen_first(id, &workspace).ok()?;
                            let s = workspace.session.read_until(waiting, &left, None)?;
                            Some(ask(&s))
                        })
                    }
                    // another question is beside the session: this one keeps it
                    None => Some(ask(session.session())),
                }
                .unwrap_or((r, was_refused))
            } else {
                (r, was_refused)
            };
            result = Some(r);
            refused = was_refused;
            ran = Some(t.elapsed());
        }
        workspace.last_used.store(state.now_ms(), Ordering::SeqCst);
        watcher.finish();
    });
    // (those stopped before the session's own count are in it)
    if let Some(halted) = halted
        && let Some(running) = result.as_mut().and_then(|r| r.structured.get_mut("running"))
        && running
            .as_u64()
            .is_some_and(|n| n < u64::try_from(halted).unwrap_or(0))
    {
        *running = json!(halted);
    }
    // (its caller stopped it: they are still told so)
    let cancelled = cancel.load(Ordering::SeqCst) && !registered.stopped();
    if let Some(took) = ran {
        let outcome = match &result {
            _ if cancelled => metrics::Outcome::Cancelled,
            _ if refused => metrics::Outcome::Refused,
            Some(r) if r.is_error => metrics::Outcome::Error,
            _ => metrics::Outcome::Ok,
        };
        state.metrics.command(command, took, outcome);
        state.metrics.workspace_call(id, took);
        // what viewers show: a changed session refreshes them; a write makes copies stale. A
        // document view's change refreshes that view only.
        let wrote = outcome == metrics::Outcome::Ok
            && (WRITING_LABELS.contains(&label) || tools::changes_rows(name, &args));
        if wrote {
            state.storage_warning(id, dir);
        }
        match bound {
            Some(vid) => {
                if wrote {
                    files.disk_changed(written.take());
                }
                if changed || wrote {
                    files.bump_view(vid);
                }
            }
            None => {
                if wrote {
                    files.disk_changed(written.take());
                } else if changed {
                    files.bump();
                }
            }
        }
        match outcome {
            metrics::Outcome::Ok => reqlog::outcome("ok", None),
            metrics::Outcome::Error => reqlog::outcome("error", Some("command_error")),
            // the role refused it before anything ran (a reader calling an editing command)
            metrics::Outcome::Refused => reqlog::outcome("refused", Some("forbidden")),
            metrics::Outcome::Cancelled => {}
        }
    }
    let Some(result) = result.filter(|_| !cancelled) else {
        return Ok(Done::Cancelled);
    };
    // workspace-relative paths only (paths.rs), and the session's revision after the call (optimistic
    // concurrency: `expected_revision`)
    let text = tool_reply(
        rid,
        result,
        &paths::workspace_prefixes(dir, &state.root),
        Some(revision),
    );
    if sse {
        let event = bicraft_http::sse_event(None, &text);
        bicraft_http::note_bytes(u64::try_from(event.len()).unwrap_or(u64::MAX));
        let _ = stream.write_all(&event).and_then(|()| stream.flush());
    } else {
        let _ = bicraft_http::write_response(
            stream,
            Status::Ok,
            "application/json",
            &[("Cache-Control", "no-store")],
            text.as_bytes(),
        );
    }
    // after the answer, still holding the session: background work the command asked for
    if let Some(session) = guard.as_ref() {
        session.session().background_work();
    }
    drop(guard);
    Ok(Done::Answered)
}

/// The session a tool call runs on: shared (read-only calls) or alone.
enum SessionGuard<'a> {
    Read(rwgate::ReadGuard<'a, Session>),
    Write(rwgate::WriteGuard<'a, Session>),
}

impl SessionGuard<'_> {
    fn session(&self) -> &Session {
        match self {
            SessionGuard::Read(g) => g,
            SessionGuard::Write(g) => g,
        }
    }
}

/// The `_meta` key of a tool result carrying the session's revision after the call.
pub const META_REVISION: &str = "io.bicraft/revision";

/// Adds the session's revision to a tool result's `_meta` ([`META_REVISION`]).
fn with_revision(value: &mut Value, revision: u64) {
    if let Value::Object(o) = value
        && let Value::Object(m) = o.entry("_meta").or_insert_with(|| json!({}))
    {
        m.insert(META_REVISION.into(), json!(revision));
    }
}

/// Commands that write the workspace's files (a batch may hold one): read-only copies loaded
/// before them are stale ([`readview`]).
const WRITING_LABELS: &[&str] = &[
    "file.save",
    "file.save_as",
    "file.convert",
    "project.new",
    "model.export_vpax",
    "theme.export",
    "identity.export",
    "batch",
];

/// A reader's tool call (`docs/dev/auth.md`, "What readers read"): it runs on the reader's read view, the saved
/// state of its file ([`readview`]), never on the editor session's unsaved edits. A reader's
/// `file.open` is private: it names the file this reader reads from now on (served from the
/// shared read-only copy of that saved file) and never touches the editor session or its undo
/// history. Every copy busy: 503 with `Retry-After` (or the same JSON-RPC error as the stream's
/// event).
#[allow(clippy::too_many_arguments)]
fn reader_call(
    stream: &mut Conn,
    state: &State,
    id: &str,
    dir: &Path,
    rid: &Value,
    name: &str,
    args: &Value,
    sse: bool,
    who: &str,
    command: usize,
    view: Option<&str>,
    token: Option<Value>,
) -> Result<Done, Reject> {
    let Ok(watch_stream) = stream.try_clone() else {
        return Err(Reject::new(
            Status::InternalError,
            Some(rid),
            -32603,
            SERVER_FAULT,
        ));
    };
    if sse && bicraft_http::write_sse_head(stream, &[]).is_err() {
        return Ok(Done::Cancelled);
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let registered = if tools::runs_query(name, args) {
        ops::Running::query(state, Arc::clone(&cancel), id, who)
    } else {
        ops::Running::register(state, Arc::clone(&cancel))
    };
    let keepalive = sse.then_some(state.config.keepalive);
    let token = token.filter(|_| sse);
    let doing = stdio::Doing::default();
    let mut outcome: Option<Result<(tools::ToolResult, bool), readview::ViewError>> = None;
    // (a reader's calls change nothing)
    let overdue = Arc::new(overdue::Overdue::of(state, id, rid, name, args, sse));
    let mut ran = Duration::ZERO;
    thread::scope(|_| {
        let watcher = Watcher::start(
            watch_stream,
            &cancel,
            keepalive,
            token.map(|t| (t, doing.clone())),
            Some(Arc::clone(&overdue)),
        );
        let _running = state.metrics.calling();
        let t = Instant::now();
        outcome = Some(reader_exec(
            state, id, dir, name, args, who, &cancel, view, &overdue,
        ));
        ran = t.elapsed();
        watcher.finish();
    });
    let cancelled = cancel.load(Ordering::SeqCst) && !registered.stopped();
    let prefixes = paths::workspace_prefixes(dir, &state.root);
    let text = match outcome {
        None => return Ok(Done::Cancelled),
        Some(Ok((result, refused))) => {
            let kind = match &result {
                _ if cancelled => metrics::Outcome::Cancelled,
                _ if refused => metrics::Outcome::Refused,
                r if r.is_error => metrics::Outcome::Error,
                _ => metrics::Outcome::Ok,
            };
            state.metrics.command(command, ran, kind);
            state.metrics.workspace_call(id, ran);
            match kind {
                metrics::Outcome::Ok => reqlog::outcome("ok", None),
                metrics::Outcome::Error => reqlog::outcome("error", Some("command_error")),
                metrics::Outcome::Refused => reqlog::outcome("refused", Some("forbidden")),
                metrics::Outcome::Cancelled => return Ok(Done::Cancelled),
            }
            tool_reply(rid, read_only_refusal(state, result, refused), &prefixes, None)
        }
        Some(Err(readview::ViewError::Busy(why))) => {
            state.metrics.busy.fetch_add(1, Ordering::Relaxed);
            if !sse {
                let mut r = Reject::new(Status::Unavailable, Some(rid), WORKSPACE_BUSY, why);
                r.extra.push(("Retry-After", "2".into()));
                return Err(r);
            }
            reqlog::outcome("rejected", Some("busy"));
            let refused = rpc_error(
                Some(rid),
                WORKSPACE_BUSY,
                why,
                Some(json!({"retry_after_secs": 2})),
            );
            serde_json::to_string(&refused).unwrap_or_default()
        }
        Some(Err(readview::ViewError::Gone)) => return Ok(Done::Cancelled),
        Some(Err(readview::ViewError::Failed(why))) => {
            reqlog::outcome("error", Some("command_error"));
            tool_reply(rid, tools::ToolResult::error(why), &prefixes, None)
        }
    };
    if cancelled {
        return Ok(Done::Cancelled);
    }
    if sse {
        let event = bicraft_http::sse_event(None, &text);
        bicraft_http::note_bytes(u64::try_from(event.len()).unwrap_or(u64::MAX));
        let _ = stream.write_all(&event).and_then(|()| stream.flush());
    } else {
        let _ = bicraft_http::write_response(
            stream,
            Status::Ok,
            "application/json",
            &[("Cache-Control", "no-store")],
            text.as_bytes(),
        );
    }
    Ok(Done::Answered)
}

/// A reader's refused call on a read-only server says why: nobody edits there, whatever their
/// grant ([`HttpConfig::read_only`]).
fn read_only_refusal(state: &State, mut result: tools::ToolResult, refused: bool) -> tools::ToolResult {
    if refused
        && state.config.read_only
        && let Some(Value::String(e)) = result.structured.get_mut("error")
    {
        *e = format!(
            "this server is read-only (bicraft-cli serve --read-only): every caller is served as a reader; {e}"
        );
    }
    result
}

/// Runs a reader's call on its read view, or on the file of its document view `view`;
/// `(result, refused)`.
#[allow(clippy::too_many_arguments)]
fn reader_exec(
    state: &State,
    id: &str,
    dir: &Path,
    name: &str,
    args: &Value,
    who: &str,
    cancel: &Arc<AtomicBool>,
    view: Option<&str>,
    overdue: &overdue::Overdue,
) -> Result<(tools::ToolResult, bool), readview::ViewError> {
    // a reader under model roles runs only what reads the data through them
    let restricted = bicraft_engine::served_now().is_some();
    if restricted && let Err(why) = tools::model_roles_check(name, args) {
        return Ok((tools::ToolResult::error(why), true));
    }
    // the session's `dax.cancel` stops every caller's queries: a reader's stops its own
    if tools::cancels_queries(name, args) {
        let running = ops::stop_queries(state, id, who);
        return Ok((tools::ToolResult::ok(json!({"running": running})), false));
    }
    let views = state.views(id);
    match readview::open_params(name, args) {
        Err(why) => Ok((tools::ToolResult::error(why), true)),
        Ok(Some(params)) => {
            let cfg = ServerConfig::new(dir).map_err(readview::ViewError::Failed)?;
            let spec = match ops::Reopen::from_open_params(&cfg, &params) {
                Ok(s) => s,
                Err(e) => return Ok((tools::ToolResult::error(e), false)),
            };
            let target = readview::Target::File(spec.clone());
            let (summary, served) =
                state.with_read_view(id, dir, &target, readview::Way::Shared, |s, _| {
                    s.get().execute_shared("model.summary", &json!({}), None)
                })?;
            let path = spec.path().to_string();
            match view {
                // the document view reads this file from now on
                Some(vid) => views.set_view_file(vid, spec),
                None => views.set_reader_file(who, spec, state.now_ms()),
            }
            Ok((
                tools::ToolResult::ok(json!({
                    "path": path,
                    "private": true,
                    "session": served.name(),
                    // under model roles the summary's counts would be the stored rows'
                    "summary": summary.ok().filter(|_| !restricted),
                    "note": "a reader's file.open is private: this reader now reads the saved state \
                             of this file; the workspace's session is unchanged",
                })),
                false,
            ))
        }
        Ok(None) => {
            let file = match view {
                Some(vid) => views.view_file(vid),
                None => views.reader_file(who),
            };
            let target = match file {
                Some(spec) => readview::Target::File(spec),
                None => readview::Target::Follow,
            };
            // a read-only call shares the session it reads; one that must run alone (a read with an
            // explicit `cache_abf`) takes it alone
            let exclusive = !tools::runs_shared(name, args);
            state.renew_live_of(id);
            let run = |way: readview::Way<'_>| {
                state.with_read_view(id, dir, &target, way, |s, _| {
                    overdue.begins();
                    match s {
                        readview::ViewSession::Shared(s) => tools::call_tool_shared(
                            s,
                            name,
                            args,
                            tools::Role::Reader,
                            Some(Arc::clone(cancel)),
                        ),
                        readview::ViewSession::Alone(s) => {
                            s.set_cancel(Some(Arc::clone(cancel)));
                            let r = tools::call_tool_role(s, name, args, tools::Role::Reader);
                            s.set_cancel(None);
                            r
                        }
                    }
                })
            };
            let (r, _) = if exclusive {
                run(readview::Way::Alone)?
            } else {
                // an editor's command never waits for a reader's long question: it is asked again on
                // the saved copy, once
                let wanted = rwgate::GiveWay::default();
                let first = {
                    let _stop = bicraft_engine::stop_with(Arc::clone(&wanted));
                    run(readview::Way::Yielding(&wanted))?
                };
                if wanted.load(Ordering::SeqCst) && !cancel.load(Ordering::SeqCst) {
                    // (no copy to be had: beside the others again, however long it takes)
                    match run(readview::Way::Aside) {
                        Err(readview::ViewError::Busy(_)) => run(readview::Way::Shared)?,
                        asked_again => asked_again?,
                    }
                } else {
                    first
                }
            };
            // the roles hide the model's formulas and the report's hidden filters: so does this
            let (mut result, refused) = r;
            if restricted && tools::reads_records(name, args) {
                viewer::readers_records(&mut result.structured);
            }
            Ok((result, refused))
        }
    }
}
/// Watches a request's connection on a thread of its own while the call runs: raises `cancel`
/// when the client closes it, and writes an SSE comment every `keepalive` (when the reply is a
/// stream), or the call's progress each second when the client gave a `progressToken`. [`Watcher::finish`] returns at once: the call never waits for the watcher's poll
/// (it used to join it, which added up to [`WATCH_POLL`] to every tool call); the watcher sees
/// it is finished at its next poll and ends.
struct Watcher {
    /// Set when the call is over; held while a keepalive is written, so the answer is never
    /// interleaved with one.
    finished: Arc<Mutex<bool>>,
}

impl Watcher {
    fn start(
        stream: Conn,
        cancel: &Arc<AtomicBool>,
        keepalive: Option<Duration>,
        told: Option<(Value, stdio::Doing)>,
        overdue: Option<Arc<overdue::Overdue>>,
    ) -> Watcher {
        let finished = Arc::new(Mutex::new(false));
        let (f, c) = (Arc::clone(&finished), Arc::clone(cancel));
        // without a thread (none left), the call still runs; it cannot be cancelled
        let _ =
            bicraft_env::threads::let_go(thread::Builder::new().name("bicraft-watch".into()), move || {
                watch(stream, &c, &f, keepalive, told.as_ref(), overdue.as_deref())
            });
        Watcher { finished }
    }

    /// The call is over: no keepalive and no cancel from now on (a keepalive being written ends
    /// first).
    fn finish(self) {
        *self.finished.lock().unwrap_or_else(|e| e.into_inner()) = true;
    }
}

fn watch(
    stream: Conn,
    cancel: &AtomicBool,
    finished: &Mutex<bool>,
    keepalive: Option<Duration>,
    told: Option<&(Value, stdio::Doing)>,
    overdue: Option<&overdue::Overdue>,
) {
    let mut stream = stream;
    let begun = Instant::now();
    let mut last = begun;
    // (what tells the progress keeps the stream alive too)
    let every = keepalive.map(|k| told.map_or(k, |_| k.min(stdio::TELL_EVERY)));
    let over = || *finished.lock().unwrap_or_else(|e| e.into_inner());
    while !over() {
        if stream.peer_closed(WATCH_POLL) {
            if !over() {
                cancel.store(true, Ordering::SeqCst);
            }
            return;
        }
        // its thread does not come back: answered here, and what it says later goes nowhere
        if let Some((late, answer)) = overdue.and_then(|o| Some((o, o.answer()?))) {
            let mut f = finished.lock().unwrap_or_else(|e| e.into_inner());
            if *f {
                return;
            }
            *f = true;
            cancel.store(true, Ordering::SeqCst);
            let _ = stream.write_all(answer).and_then(|()| stream.flush());
            let _ = stream.shutdown(std::net::Shutdown::Both);
            late.tell();
            return;
        }
        if let Some(every) = every
            && last.elapsed() >= every
        {
            let f = finished.lock().unwrap_or_else(|e| e.into_inner());
            if *f {
                return;
            }
            let told = match told {
                Some((t, doing)) => {
                    let said = stdio::progress(t, begun.elapsed().as_secs(), &doing.said());
                    format!("data: {said}\n\n")
                }
                None => ":\n\n".to_string(),
            };
            if stream
                .write_all(told.as_bytes())
                .and_then(|()| stream.flush())
                .is_err()
            {
                cancel.store(true, Ordering::SeqCst);
                return;
            }
            drop(f);
            last = Instant::now();
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Fuzzing

/// The authenticator of [`fuzz_request`]: an API token, a trusted proxy (`10.0.0.0/8`) and an
/// HMAC issuer, so that nothing goes to the network; every identity may open every workspace.
fn fuzz_authenticator() -> Option<&'static Authenticator> {
    static AUTH: std::sync::OnceLock<Option<Authenticator>> = std::sync::OnceLock::new();
    AUTH.get_or_init(|| {
        let mut c = bicraft_auth::AuthConfig::default();
        let hash = bicraft_auth::tokens::hash_token(FUZZ_TOKEN).ok()?;
        let doc = json!([bicraft_auth::tokens::entry_json("fuzz", &hash, &[], &[])]);
        c.add_tokens(bicraft_auth::tokens::parse(&doc).ok()?).ok()?;
        c.proxy = Some(bicraft_auth::ProxyConfig::new(vec![
            bicraft_auth::Cidr::parse("10.0.0.0/8").ok()?,
        ]));
        let mut issuer = bicraft_auth::IssuerConfig::new("https://issuer.example");
        issuer.algorithms = vec![bicraft_auth::Alg::parse("HS256")?];
        issuer.hmac_secret = Some(bicraft_auth::Secret(b"fuzz-hmac-secret".to_vec()));
        issuer.audiences = vec!["https://bicraft.example".into()];
        c.issuers.push(issuer);
        c.acl
            .grants
            .push(bicraft_auth::Grant::parse_text_as("*=*", Access::Editor).ok()?);
        Authenticator::new(c).ok()
    })
    .as_ref()
}

/// The API token [`fuzz_request`]'s authenticator knows (a fuzz input may carry it).
#[doc(hidden)]
pub const FUZZ_TOKEN: &str = "bct_fuzz-token-0123456789abcdefghijklmnopqrstuv";

/// The fuzz targets' entry point (docs/dev/checks.md, "The cargo-fuzz targets", `http_request`): a request head
/// through the
/// endpoint's own parsing, routing and authentication, without a socket. `parse_head` under the
/// server's default limits and unique headers, every route parser on the path, the file routes'
/// path decoding, the login cookie, `Accept`, the mirrored MCP headers against a `tools/call`
/// body, then the authenticator of [`fuzz_authenticator`] from a trusted and an untrusted peer and
/// the ACL. Returns the parsed head, for the caller's own checks.
#[doc(hidden)]
pub fn fuzz_request(data: &[u8]) -> Option<Head> {
    let auth = fuzz_authenticator();
    let mut unique: Vec<String> = UNIQUE_HEADERS.iter().map(|h| h.to_string()).collect();
    if let Some(a) = auth {
        unique.extend(a.unique_headers());
    }
    let unique: Vec<&str> = unique.iter().map(String::as_str).collect();
    let end = bicraft_http::head_end(data).unwrap_or(data.len());
    let head =
        bicraft_http::parse_head(data.get(..end)?, &HttpConfig::default().head_limits, &unique).ok()?;
    let path = head.path.as_str();
    let id = route(path)
        .or_else(|| view_route(path).map(|(id, _)| id))
        .or_else(|| viewer::route(path).map(|(id, _)| id));
    if let Some((_, raw)) = files::route(path) {
        let _ = files::percent_decode(raw).and_then(|d| files::normalize(&d));
    }
    let _ = viewer::cookie(&head);
    let _ = Accept::of(&head);
    let rid = json!(1);
    let name = head
        .header(H_NAME)
        .and_then(decode_header_value)
        .unwrap_or_default();
    let params = json!({"name": name, "_meta": {
        META_PROTOCOL_VERSION: head.header(H_PROTOCOL_VERSION).unwrap_or_default(),
        META_CLIENT_CAPABILITIES: {}}});
    let _ = check_headers(&head, &rid, "tools/call", &params);
    let _ = check_meta(&head, &rid, &params);
    if let Some(auth) = auth {
        let resources = ["https://bicraft.example/w/a/mcp".to_string()];
        for peer in [IpAddr::from([10, 1, 2, 3]), IpAddr::from([192, 0, 2, 1])] {
            if let Ok(identity) = auth.authenticate(peer, |n| head.header(n), &resources) {
                let _ = auth.access(&identity, id.unwrap_or("a"));
                let _ = readview::identity_key(&identity);
            }
        }
    }
    Some(head)
}

/// The first revision of a new session, at least `candidate` and above every first revision
/// given before (`last`, updated): sessions opened in the same millisecond with the same number
/// of commands never show the same revision.
fn next_floor(last: &AtomicU64, candidate: u64) -> u64 {
    let mut prev = last.load(Ordering::SeqCst);
    loop {
        let floor = candidate.max(prev.saturating_add(1));
        match last.compare_exchange_weak(prev, floor, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return floor,
            Err(actual) => prev = actual,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A reply written straight from its result is the value's, byte for byte; the texts that name the server's
    /// folder are rewritten, in the rows of a query too.
    #[test]
    fn a_reply_written_at_once_is_that_of_its_value() {
        let prefixes = vec!["/srv/root/demo".to_string(), "/srv/root".to_string()];
        let mut s = bicraft_engine::Session::new();
        s.execute("model.new", &json!({"name": "M"})).unwrap();
        let queries = [
            "EVALUATE {1.5, 2}",
            "EVALUATE {\"q\"\"uote\", \"/srv/other\"}",
            "EVALUATE {\"/srv/root/demo/a.pbix\", \"é\"}",
        ];
        let mut results: Vec<tools::ToolResult> = queries
            .iter()
            .map(|q| {
                let args = json!({"command": "dax.evaluate", "params": {"query": q}});
                tools::call_tool_text(&mut s, "run_command", &args)
            })
            .collect();
        results.push(tools::ToolResult::error("no file /srv/root/demo/b.pbix"));
        results.push(tools::ToolResult::error_with(json!({"error": "no", "code": "x"})));
        for r in results {
            for revision in [None, Some(7)] {
                let mut value = r.clone().into_value();
                paths::scrub(&mut value, &prefixes);
                if let Some(n) = revision {
                    with_revision(&mut value, n);
                }
                let whole = rpc_result(&json!("id"), value);
                let text = tool_reply(&json!("id"), r.clone(), &prefixes, revision);
                assert_eq!(text, serde_json::to_string(&whole).unwrap());
                assert!(!text.contains("/srv/root"), "{text}");
            }
        }
    }

    #[test]
    fn sessions_opened_at_once_start_at_different_revisions() {
        let last = AtomicU64::new(0);
        let a = next_floor(&last, 1_000);
        let b = next_floor(&last, 1_000);
        let c = next_floor(&last, 5_000);
        assert!(a >= 1_000 && b > a, "{a} {b}");
        assert!(c >= 5_000 && c > b, "{b} {c}");
    }

    /// A read whose thread never comes back is answered for by the one that watches its connection, once, and the log says so; one
    /// that ends in its time answers itself.
    #[test]
    fn a_read_that_never_ends_is_answered_for() {
        for ends in [true, false] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let mut client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let (server, _) = listener.accept().unwrap();
            let lines = Arc::new(Mutex::new(Vec::new()));
            let sink = Arc::clone(&lines);
            let log = LogSink(Arc::new(move |l: &str| sink.lock().unwrap().push(l.to_string())));
            let late = Arc::new(overdue::Overdue::for_tests(
                Duration::from_millis(300),
                b"stopped",
                log,
            ));
            let cancel = Arc::new(AtomicBool::new(false));
            let watcher = Watcher::start(Conn::plain(server), &cancel, None, None, Some(Arc::clone(&late)));
            late.begins();
            if ends {
                watcher.finish();
            } else {
                // (its thread waits for ever: `finish` is not called)
                let mut said = String::new();
                client.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
                io::Read::read_to_string(&mut client, &mut said).unwrap();
                assert_eq!(said, "stopped");
                let since = Instant::now();
                while lines.lock().unwrap().is_empty() && since.elapsed() < Duration::from_secs(30) {
                    thread::sleep(Duration::from_millis(5));
                }
                assert!(cancel.load(Ordering::SeqCst), "what it does later is not sent");
            }
            thread::sleep(Duration::from_millis(400));
            assert_eq!(lines.lock().unwrap().len(), usize::from(!ends));
            assert_eq!(cancel.load(Ordering::SeqCst), !ends);
        }
    }

    #[test]
    fn workspace_ids_and_routes() {
        for ok in ["a", "sales-2026", "A_b.c", &"x".repeat(64)] {
            assert!(valid_workspace_id(ok), "{ok}");
        }
        for bad in [
            "",
            ".",
            "..",
            ".hidden",
            "a/b",
            "a\\b",
            "é",
            &"x".repeat(65),
            "a b",
        ] {
            assert!(!valid_workspace_id(bad), "{bad}");
        }
        assert_eq!(route("/w/sales/mcp"), Some("sales"));
        for bad in ["/w//mcp", "/w/../mcp", "/w/a/b/mcp", "/mcp", "/w/a/mcp/", "/w/a"] {
            assert_eq!(route(bad), None, "{bad}");
        }
    }

    #[test]
    fn base64_sentinel() {
        assert_eq!(decode_header_value("plain").as_deref(), Some("plain"));
        assert_eq!(
            decode_header_value("=?base64?SGVsbG8sIOS4lueVjA==?=").as_deref(),
            Some("Hello, 世界")
        );
        assert_eq!(
            decode_header_value("=?base64?IHBhZGRlZCA=?=").as_deref(),
            Some(" padded ")
        );
        assert_eq!(
            decode_header_value("=?base64?PT9iYXNlNjQ/bGl0ZXJhbD89?=").as_deref(),
            Some("=?base64?literal?=")
        );
        for bad in [
            "=?base64?abc?=",
            "=?base64?a===?=",
            "=?base64?ab=c?=",
            "=?base64?////?=",
        ] {
            assert!(decode_header_value(bad).is_none(), "{bad}");
        }
        assert_eq!(decode_header_value("=?base64??=").as_deref(), Some(""));
    }

    #[test]
    fn results_carry_the_revision_fields() {
        let r = complete(json!({"tools": []}));
        assert_eq!(r["resultType"], "complete");
        assert_eq!(r["_meta"][META_SERVER_INFO]["name"], "bicraft");
        assert_eq!(complete(json!(3))["value"], 3);
    }
}
