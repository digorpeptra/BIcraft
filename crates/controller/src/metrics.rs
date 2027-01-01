//! The figures of the controller for Prometheus (docs/server/monitoring.md, "The controller"), on a listener of their
//! own (`--metrics-listen`), which answers `/metrics` and the probe `/healthz` and nothing else, without
//! authentication: no series names a workspace, a person or an address.
//!
//! Role: serve statistics http (server)
//!
//! Requests are counted by the kind of route and the status that the caller was sent: the pod's own, when the
//! request went to one. What the cluster has is read from the state of the last pass.

use std::fmt::Write as _;
use std::io;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use bicraft_http::{Connections, Handler, Limits, ReadError, Status, accept_loop, finish, respond_status};

use crate::reconcile::{Controller, Phase, unix_now};

/// The statuses counted by their own label; another is `code="other"`.
const CODES: [u16; 24] = [
    200, 201, 202, 204, 303, 304, 308, 400, 401, 403, 404, 405, 408, 409, 411, 412, 413, 414, 415, 429, 431,
    500, 503, 507,
];
/// The codes, `other`, and `none`: no answer was sent.
const SLOTS: usize = CODES.len() + 2;

/// What a request asked the gateway for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    /// A workspace's pod (`/w/<id>/…`).
    Workspace,
    Api,
    SignOut,
    Probe,
    Other,
}

impl Route {
    const ALL: [(Route, &'static str); 5] = [
        (Route::Workspace, "workspace"),
        (Route::Api, "api"),
        (Route::SignOut, "sign_out"),
        (Route::Probe, "probe"),
        (Route::Other, "other"),
    ];

    /// The route of a path.
    pub(crate) fn of(path: &str) -> Self {
        match path {
            "/healthz" | "/readyz" => Route::Probe,
            bicraft_auth::logout::PATH => Route::SignOut,
            p if p.starts_with("/w/") => Route::Workspace,
            p if p.starts_with("/api/") => Route::Api,
            _ => Route::Other,
        }
    }
}

/// What the gateway and the reconciler count.
#[derive(Debug)]
pub struct Metrics {
    started: u64,
    requests: [[AtomicU64; SLOTS]; Route::ALL.len()],
    /// Passes of the reconciler, and the faults they met (the API, a workspace).
    pub(crate) passes: AtomicU64,
    pub(crate) faults: AtomicU64,
    /// Workspaces woken by a request or through the API.
    pub(crate) wakes: AtomicU64,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            started: unix_now(),
            requests: std::array::from_fn(|_| std::array::from_fn(|_| AtomicU64::new(0))),
            passes: AtomicU64::new(0),
            faults: AtomicU64::new(0),
            wakes: AtomicU64::new(0),
        }
    }
}

impl Metrics {
    /// Counts a request and the status it was answered with (0: none).
    pub(crate) fn request(&self, route: Route, status: u16) {
        let slot = CODES.iter().position(|c| *c == status).unwrap_or(if status == 0 {
            SLOTS - 1
        } else {
            SLOTS - 2
        });
        let row = Route::ALL.iter().position(|(r, _)| *r == route);
        if let Some(n) = row.and_then(|r| self.requests.get(r)).and_then(|r| r.get(slot)) {
            n.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// What the gateway has open, told when the figures are asked for.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Open {
    pub(crate) connections: usize,
    pub(crate) most: usize,
    pub(crate) streams: usize,
    /// Connections refused since the start, because too many were open.
    pub(crate) refused: u64,
}

fn series(out: &mut String, name: &str, kind: &str, help: &str) {
    let _ = writeln!(out, "# HELP {name} {help}\n# TYPE {name} {kind}");
}

fn one(out: &mut String, name: &str, kind: &str, help: &str, value: u64) {
    series(out, name, kind, help);
    let _ = writeln!(out, "{name} {value}");
}

fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// The figures, in Prometheus' text format.
pub(crate) fn render(ctl: &Controller, open: Open) -> String {
    let m = &ctl.metrics;
    let mut out = String::new();
    let o = &mut out;
    let name = "bicraft_gateway_requests_total";
    series(
        o,
        name,
        "counter",
        "Requests, by route and by the status the caller was sent.",
    );
    for ((_, route), row) in Route::ALL.iter().zip(&m.requests) {
        for (slot, n) in row.iter().enumerate() {
            let n = n.load(Ordering::Relaxed);
            if n == 0 {
                continue;
            }
            let code = match CODES.get(slot) {
                Some(c) => c.to_string(),
                None if slot == SLOTS - 1 => "none".into(),
                None => "other".into(),
            };
            let _ = writeln!(o, "{name}{{route=\"{route}\",code=\"{code}\"}} {n}");
        }
    }
    let (gauge, counter) = ("gauge", "counter");
    for (name, kind, help, value) in [
        (
            "bicraft_gateway_connections_open",
            gauge,
            "Connections of clients open now.",
            count(open.connections),
        ),
        (
            "bicraft_gateway_connections_max",
            gauge,
            "Connections open at once at most (--max-connections).",
            count(open.most),
        ),
        (
            "bicraft_gateway_connections_refused_total",
            counter,
            "Connections refused because too many were open, in all or from one address.",
            open.refused,
        ),
        (
            "bicraft_gateway_page_streams_open",
            gauge,
            "Event streams of pages open now.",
            count(open.streams),
        ),
        (
            "bicraft_controller_leading",
            gauge,
            "1 when this controller acts, 0 when it stands by for another one.",
            u64::from(ctl.acts()),
        ),
        (
            "bicraft_controller_passes_total",
            counter,
            "Passes over the workspaces.",
            m.passes.load(Ordering::Relaxed),
        ),
        (
            "bicraft_controller_faults_total",
            counter,
            "Passes that the cluster's API refused, and workspaces a pass could not bring to their state.",
            m.faults.load(Ordering::Relaxed),
        ),
        (
            "bicraft_controller_wakes_total",
            counter,
            "Workspaces woken.",
            m.wakes.load(Ordering::Relaxed),
        ),
    ] {
        one(o, name, kind, help, value);
    }
    let states = ctl.states();
    let name = "bicraft_controller_workspaces";
    series(o, name, gauge, "Workspaces, by phase.");
    for phase in Phase::ALL {
        let n = states.iter().filter(|(p, _)| *p == phase).count();
        let _ = writeln!(o, "{name}{{phase=\"{}\"}} {n}", phase.as_str());
    }
    let name = "bicraft_controller_pods";
    series(
        o,
        name,
        gauge,
        "Pods of the workspaces, by part (main, read replicas) and state (wanted, ready).",
    );
    let total = |f: fn(&Pods) -> u64| states.iter().map(|(_, p)| f(p)).fold(0u64, u64::saturating_add);
    for (part, state, n) in [
        ("main", "wanted", total(|p| p.main)),
        ("main", "ready", total(|p| p.main_ready)),
        ("read", "wanted", total(|p| p.read)),
        ("read", "ready", total(|p| p.read_ready)),
    ] {
        let _ = writeln!(o, "{name}{{part=\"{part}\",state=\"{state}\"}} {n}");
    }
    series(
        o,
        "bicraft_controller_build_info",
        gauge,
        "The version, as a label.",
    );
    let _ = writeln!(
        o,
        "bicraft_controller_build_info{{version=\"{}\"}} 1",
        env!("CARGO_PKG_VERSION")
    );
    one(
        o,
        "bicraft_controller_start_time_seconds",
        gauge,
        "When the controller started (Unix time).",
        m.started,
    );
    out
}

/// The pods of one workspace, as the last pass saw them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Pods {
    pub(crate) main: u64,
    pub(crate) main_ready: u64,
    pub(crate) read: u64,
    pub(crate) read_ready: u64,
}

/// The listener of the figures.
pub(crate) struct Listener {
    pub(crate) addr: SocketAddr,
    stop: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
}

impl Listener {
    /// Answers what `figures` says at each `GET /metrics`.
    pub(crate) fn start(
        listen: SocketAddr,
        figures: impl Fn() -> String + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind(listen)?;
        let addr = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        // (a few scrapers at most: Prometheus, an operator's curl)
        let conns = Connections::new(8, Some(4));
        let handler: Handler = Arc::new(move |stream, _| serve(stream, &figures));
        let stops = Arc::clone(&stop);
        let accept = thread::Builder::new()
            .name("bicraft-metrics".into())
            .spawn(move || accept_loop(listener, &stops, &conns, "bicraft-metrics-conn", &handler))?;
        Ok(Self {
            addr,
            stop,
            accept: Some(accept),
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.accept.take() {
            let _ = t.join();
        }
    }
}

fn serve(mut stream: TcpStream, figures: &dyn Fn() -> String) {
    const LIMITS: Limits = Limits {
        max_head_bytes: 8 * 1024,
        max_headers: 50,
        max_target_len: 1024,
        head_deadline: Duration::from_secs(5),
    };
    if stream.set_write_timeout(Some(Duration::from_secs(10))).is_err() {
        return;
    }
    match bicraft_http::read_request(&mut stream, &LIMITS, &["host"]) {
        Ok((head, _)) => {
            let text = match head.path.as_str() {
                "/metrics" => Some(figures()),
                "/healthz" => Some("ok\n".to_string()),
                _ => None,
            };
            match text {
                None => respond_status(&mut stream, Status::NotFound, &[]),
                Some(_) if head.method != "GET" => {
                    respond_status(&mut stream, Status::MethodNotAllowed, &[("Allow", "GET")]);
                }
                Some(text) => {
                    let _ = bicraft_http::write_response(
                        &mut stream,
                        Status::Ok,
                        "text/plain; version=0.0.4; charset=utf-8",
                        &[("Cache-Control", "no-store")],
                        text.as_bytes(),
                    );
                }
            }
        }
        Err(ReadError::Close) => return,
        Err(ReadError::Respond(status)) => respond_status(&mut stream, status, &[]),
    }
    finish(stream);
}
