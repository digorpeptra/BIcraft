//! The gateway: the controller's HTTP endpoint, in front of every workspace pod.
//!
//! - `/healthz`, `/readyz`: probes (no authentication, before the `Host` check).
//! - `/.well-known/oauth-protected-resource[/w/<id>/mcp]`: the protected resource metadata
//!   (RFC 9728), answered here so it never wakes a workspace.
//! - `POST /oidc/backchannel-logout`: a provider says that a session ended (docs/dev/auth.md, "A
//!   sign-out at the provider"): its access tokens are refused here from then on, by the next controller
//!   too ([`crate::signouts`]).
//! - `/api/v1/workspaces[/<id>[/wake|/stop]]`: the admin and agent API.
//! - `/w/<id>/…`: the workspace's MCP endpoint and files, forwarded to its pod after
//!   authentication and the workspace's grants; a workspace at zero replicas is woken up and the
//!   request held until the pod is ready.
//!
//! Forwarding streams both directions with one thread each (no body is buffered: 4 GiB uploads,
//! downloads and SSE pass through as they come). The request head is rebuilt: `Host` becomes the
//! workspace Service's name, the credentials (`Authorization`, identity headers) are removed and
//! the identity the gateway checked is sent in the `X-Bicraft-Gateway-*` headers, which the pod
//! accepts from the gateway's address only.
//!
//! **Model roles** (docs/dev/auth.md, "Model roles"). A reader goes with its scope: the model roles,
//! user name and custom data of the grants that match it ([`bicraft_auth::scope`]), computed for each
//! request. A reader held by roles is sent only to a pod whose `/readyz` says it applies them, and in
//! no access group, so a pod too old to read the scope opens nothing even if it answers in between.
//!
//! **Embedding** (docs/dev/embedding.md), when the workspace pods take it (`pod.embedOrigins` or
//! `pod.embedSecret`): the embed page `/w/<id>/view/embed/` and its files go to a running pod
//! without credentials (they wake none and count as no activity: a workspace that does not run is
//! answered with the page of [`crate::waiting`]), and a view request carrying an embed token (`Authorization: Bearer bce_…`) goes
//! with that header once the gateway has checked the token's signature and workspace with the
//! same secret (`BICRAFT_EMBED_SECRET_FILE`), so a forged token never wakes a pod; the pod checks
//! it again, with its revocations and routes ([`embed_request`]). Owners then reach the pod as
//! owners (they issue and revoke the tokens).

use std::io::{self, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use bicraft_auth::acl::{Access, Acl};
use bicraft_auth::scope::{ENFORCES_HEADER, ENFORCES_SCOPE};
use bicraft_auth::{Authenticator, Denial, GatewayScope, Identity, logout};
use bicraft_http::{
    Conn, Connections, Exempt, Handler, Head, Limits, Patience, ReadError, Slot, Status, accept_loop, finish,
    head_end, note_response, parse_head, read_body, respond_status, take_response_note, write_response,
};
use serde_json::{Value, json};

use crate::config::{
    ACCESS_GROUP_PREFIX, EDITOR_GROUP, EMAIL_HEADER, GROUPS_HEADER, KIND, OWNER_GROUP, READER_GROUP, Reclaim,
    SCOPE_HEADER, USER_HEADER, VERSION,
};
use crate::kube::Resource;
use crate::metrics::{self, Open, Route};
use crate::reconcile::{Controller, Phase};
use crate::render;
use crate::replicas::Places;
use crate::signouts::SignOuts;
use crate::spec::{Object, WorkspaceSpec, claim_name, recovery_claim_name, resolve};
use crate::waiting;

/// The protected resource metadata path (RFC 9728), as `bicraft-cli serve` serves it.
pub const RESOURCE_METADATA_PATH: &str = "/.well-known/oauth-protected-resource";
/// Largest API request body.
const MAX_API_BODY: usize = 64 * 1024;
/// Time to read an API body.
const API_BODY_DEADLINE: Duration = Duration::from_secs(10);
/// How often a waking workspace's `/readyz` is polled.
const READY_POLL: Duration = Duration::from_millis(500);
/// Wait for a read replica to take a connection before the next one is tried.
const READ_CONNECT: Duration = Duration::from_secs(2);
/// Connections at once, and those of one client address, when the operator says nothing.
pub const MAX_CONNECTIONS: usize = 512;
pub const MAX_PER_ADDRESS: usize = 64;
/// Buffer of the byte pump.
const PUMP_BUF: usize = 64 * 1024;

/// Upstream address of a workspace (`bws-<id>.<ns>.svc:7878` in a cluster).
pub type Upstream = Arc<dyn Fn(&str) -> String + Send + Sync>;
/// The ready read replicas of a workspace (the addresses of its headless Service).
pub type ReadUpstream = Arc<dyn Fn(&str) -> Vec<SocketAddr> + Send + Sync>;

/// The gateway's settings.
#[derive(Clone)]
pub struct GatewayConfig {
    pub auth: Arc<Authenticator>,
    /// Who may create and delete workspaces (grants on `*`).
    pub admins: Acl,
    /// The `Host` values answered; empty: loopback names only.
    pub hosts: Vec<String>,
    /// Browser origins allowed on the API (requests with another `Origin` get 403).
    pub allowed_origins: Vec<String>,
    /// Open connections at most. The event streams of the open pages are among them, and may take half.
    pub max_connections: usize,
    /// Open connections of one client address at most (`None`: as many as there are), without the event
    /// streams: behind an ingress every page is at its address.
    pub max_per_ip: Option<usize>,
    /// Where Prometheus reads the figures ([`crate::metrics`]); `None`: nowhere.
    pub metrics_listen: Option<SocketAddr>,
    /// Where the sessions ended at their provider are kept; `None`: in memory.
    pub sign_outs: Option<Arc<SignOuts>>,
    pub upstream: Upstream,
    pub read_upstream: ReadUpstream,
    /// Longest silence of the upstream (the longest DAX query is 600 s).
    pub upstream_idle: Duration,
    /// Longest wait for one write to a slow client.
    pub client_write: Duration,
    /// What a slow client may keep the gateway waiting over a whole answer.
    pub patience: Patience,
}

impl std::fmt::Debug for GatewayConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "GatewayConfig({} hosts)", self.hosts.len())
    }
}

impl GatewayConfig {
    pub fn new(auth: Arc<Authenticator>, admins: Acl, upstream: Upstream) -> Self {
        Self {
            auth,
            admins,
            hosts: Vec::new(),
            allowed_origins: Vec::new(),
            max_connections: MAX_CONNECTIONS,
            max_per_ip: Some(MAX_PER_ADDRESS),
            metrics_listen: None,
            sign_outs: None,
            upstream,
            read_upstream: Arc::new(|_| Vec::new()),
            upstream_idle: Duration::from_secs(660),
            client_write: Duration::from_secs(120),
            patience: Patience::default(),
        }
    }
}

/// A running gateway.
pub struct Gateway {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    conns: Arc<Connections>,
    accept: Option<JoinHandle<()>>,
    metrics: Option<metrics::Listener>,
}

impl std::fmt::Debug for Gateway {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Gateway({})", self.addr)
    }
}

struct Ctx {
    ctl: Arc<Controller>,
    cfg: GatewayConfig,
    draining: Arc<AtomicBool>,
    /// The read replica each reader is on.
    places: Places,
    conns: Arc<Connections>,
    /// The event streams of pages that are open.
    streams: AtomicUsize,
}

impl Gateway {
    pub fn start(listen: SocketAddr, ctl: Arc<Controller>, cfg: GatewayConfig) -> io::Result<Gateway> {
        let listener = TcpListener::bind(listen)?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let conns = Connections::new(cfg.max_connections, cfg.max_per_ip);
        let ctx = Arc::new(Ctx {
            ctl,
            cfg,
            draining: Arc::clone(&stop),
            places: Places::default(),
            conns: Arc::clone(&conns),
            streams: AtomicUsize::new(0),
        });
        let metrics = match ctx.cfg.metrics_listen {
            Some(listen) => {
                let ctx = Arc::clone(&ctx);
                Some(metrics::Listener::start(listen, move || {
                    let open = Open {
                        connections: ctx.conns.open(),
                        most: ctx.cfg.max_connections,
                        streams: ctx.streams.load(Ordering::SeqCst),
                        refused: ctx.conns.refused(),
                    };
                    metrics::render(&ctx.ctl, open)
                })?)
            }
            None => None,
        };
        let handler: Handler = Arc::new(move |stream, peer| {
            let _ = take_response_note();
            let route = handle(&ctx, stream, peer);
            // (a connection that asked for nothing is no request)
            if let Some(route) = route {
                ctx.ctl.metrics.request(route, take_response_note().0);
            }
        });
        let (s, c) = (Arc::clone(&stop), Arc::clone(&conns));
        let accept = thread::Builder::new()
            .name("bicraft-gateway-accept".into())
            .spawn(move || accept_loop(listener, &s, &c, "bicraft-gateway", &handler))?;
        Ok(Gateway {
            addr,
            stop,
            conns,
            accept: Some(accept),
            metrics,
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Where the figures are, when they are asked for.
    pub fn metrics_addr(&self) -> Option<SocketAddr> {
        self.metrics.as_ref().map(|m| m.addr)
    }

    /// Open connections now.
    pub fn open_connections(&self) -> usize {
        self.conns.open()
    }

    /// Stops accepting, then waits up to `grace` for the open connections; whether they all
    /// finished.
    pub fn stop(mut self, grace: Duration) -> bool {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.accept.take() {
            let _ = t.join();
        }
        let start = Instant::now();
        while self.conns.open() > 0 && start.elapsed() < grace {
            thread::sleep(Duration::from_millis(50));
        }
        self.conns.open() == 0
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.accept.take() {
            let _ = t.join();
        }
    }
}

fn limits() -> Limits {
    Limits {
        max_head_bytes: 32 * 1024,
        max_headers: 100,
        max_target_len: 8192,
        head_deadline: Duration::from_secs(10),
    }
}

/// Reads a request head and keeps its raw bytes: (raw head, parsed head, bytes read past it).
fn read_head(
    stream: &mut TcpStream,
    limits: &Limits,
    unique: &[&str],
) -> Result<(Vec<u8>, Head, Vec<u8>), ReadError> {
    let deadline = Instant::now()
        .checked_add(limits.head_deadline)
        .unwrap_or_else(Instant::now);
    let mut buf: Vec<u8> = Vec::with_capacity(2048);
    let mut chunk = [0u8; 4096];
    loop {
        if let Some(end) = head_end(&buf) {
            let raw = buf.get(..end).unwrap_or_default().to_vec();
            let rest = buf.get(end..).unwrap_or_default().to_vec();
            let head = parse_head(&raw, limits, unique)?;
            return Ok((raw, head, rest));
        }
        let room = limits.max_head_bytes.saturating_sub(buf.len());
        if room == 0 {
            return Err(ReadError::Respond(Status::HeadersTooLarge));
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ReadError::Respond(Status::Timeout));
        }
        if stream.set_read_timeout(Some(left)).is_err() {
            return Err(ReadError::Close);
        }
        let want = room.min(chunk.len());
        match stream.read(chunk.get_mut(..want).unwrap_or_default()) {
            Ok(0) => return Err(ReadError::Close),
            Ok(n) => buf.extend_from_slice(chunk.get(..n).unwrap_or_default()),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                return Err(ReadError::Respond(Status::Timeout));
            }
            Err(_) => return Err(ReadError::Close),
        }
    }
}

fn json_response(stream: &mut TcpStream, status: Status, body: &Value, extra: &[(&str, &str)]) {
    let mut headers = vec![("Cache-Control", "no-store")];
    headers.extend_from_slice(extra);
    let _ = write_response(
        stream,
        status,
        "application/json",
        &headers,
        format!("{body}\n").as_bytes(),
    );
}

fn error(stream: &mut TcpStream, status: Status, msg: &str) {
    json_response(stream, status, &json!({"error": msg}), &[]);
}

/// Whether `host` is one of the answered names (ASCII case-insensitive).
fn host_ok(cfg: &GatewayConfig, host: Option<&str>) -> bool {
    let Some(h) = host else { return false };
    if cfg.hosts.is_empty() {
        return bicraft_http::host_allowed(h);
    }
    cfg.hosts.iter().any(|n| n.eq_ignore_ascii_case(h.trim()))
}

/// The workspace id of `/w/<id>/…` and the rest of the path.
fn workspace_of(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix("/w/")?;
    let (id, tail) = match rest.split_once('/') {
        Some((id, tail)) => (id, tail),
        None => (rest, ""),
    };
    (!id.is_empty()).then_some((id, tail))
}

/// Answers one request; what it asked for, `None` when nothing was asked.
fn handle(ctx: &Arc<Ctx>, mut stream: TcpStream, peer: SocketAddr) -> Option<Route> {
    let unique_owned = ctx.cfg.auth.unique_headers();
    let mut unique: Vec<&str> = unique_owned.iter().map(String::as_str).collect();
    unique.push("host");
    let (raw, head, rest) = match read_head(&mut stream, &limits(), &unique) {
        Ok(r) => r,
        Err(ReadError::Respond(s)) => {
            respond_status(&mut stream, s, &[]);
            finish(stream);
            return Some(Route::Other);
        }
        Err(ReadError::Close) => return None,
    };
    let route = Route::of(&head.path);
    answer(ctx, stream, peer, &raw, &head, rest);
    Some(route)
}

fn answer(ctx: &Arc<Ctx>, mut stream: TcpStream, peer: SocketAddr, raw: &[u8], head: &Head, rest: Vec<u8>) {
    let _ = stream.set_write_timeout(Some(ctx.cfg.client_write));
    match head.path.as_str() {
        "/healthz" => {
            let _ = write_response(&mut stream, Status::Ok, "text/plain; charset=utf-8", &[], b"ok\n");
            finish(stream);
            return;
        }
        "/readyz" => {
            let (s, body): (Status, &[u8]) = if ctx.draining.load(Ordering::SeqCst) {
                (Status::Unavailable, b"draining\n")
            } else if ctx.ctl.is_ready() && knows_sign_outs(ctx) {
                (Status::Ok, b"ok\n")
            } else if ctx.ctl.serves() {
                (Status::Unavailable, b"starting\n")
            } else {
                (Status::Unavailable, b"standby\n")
            };
            let _ = write_response(&mut stream, s, "text/plain; charset=utf-8", &[], body);
            finish(stream);
            return;
        }
        _ => {}
    }
    // Another replica leads (its Service sends nothing here): this one knows no workspace, and
    // would answer that they do not exist.
    if !ctx.ctl.serves() {
        json_response(
            &mut stream,
            Status::Unavailable,
            &json!({"error": "this controller stands by for another one; retry"}),
            &[("Retry-After", "2")],
        );
        finish(stream);
        return;
    }
    if !host_ok(&ctx.cfg, head.header("host")) {
        error(&mut stream, Status::Forbidden, "unknown Host");
        finish(stream);
        return;
    }
    let public = ctx.cfg.auth.public_url().map(str::to_string);
    if let Some(suffix) = head.path.strip_prefix(RESOURCE_METADATA_PATH) {
        let resource = format!("{}{suffix}", public.clone().unwrap_or_default());
        match (public.is_some(), ctx.cfg.auth.resource_metadata(&resource)) {
            (true, Some(doc)) => json_response(&mut stream, Status::Ok, &doc, &[]),
            _ => error(&mut stream, Status::NotFound, "no protected resource metadata"),
        }
        finish(stream);
        return;
    }
    if head.path == logout::PATH {
        sign_out(ctx, &mut stream, head, rest);
        finish(stream);
        return;
    }
    if let Some((ws, tail)) = workspace_of(&head.path) {
        match embed_request(ctx, head, ws, tail) {
            Some(Ok(EmbedRequest::Page)) => {
                embed_page(ctx, stream, raw, rest, head, ws, tail);
                return;
            }
            Some(Ok(EmbedRequest::Token)) => {
                let Ok(_stream) = PageStream::of(ctx, head, tail, peer.ip()) else {
                    return too_many_streams(stream);
                };
                proxy(ctx, stream, raw, rest, Forward::EmbedToken, ws);
                return;
            }
            Some(Err((status, why))) => {
                let mut extra = Vec::new();
                if status == Status::Unauthorized {
                    extra.push(("WWW-Authenticate", "Bearer error=\"invalid_token\""));
                }
                json_response(&mut stream, status, &json!({"error": why}), &extra);
                finish(stream);
                return;
            }
            None => {}
        }
    }
    // (somebody signed out before this controller started could be among the callers)
    if !knows_sign_outs(ctx) {
        json_response(
            &mut stream,
            Status::Unavailable,
            &json!({"error": "this controller is starting; retry"}),
            &[("Retry-After", "2")],
        );
        finish(stream);
        return;
    }
    let ws = workspace_of(&head.path).map(|(id, _)| id.to_string());
    let resources: Vec<String> = match (&public, &ws) {
        (Some(p), Some(id)) => vec![format!("{p}/w/{id}/mcp")],
        _ => Vec::new(),
    };
    let id = match ctx
        .cfg
        .auth
        .authenticate(peer.ip(), |n| head.header(n), &resources)
    {
        Ok(id) => id,
        Err(denial) => {
            deny(ctx, &mut stream, &denial, ws.as_deref());
            finish(stream);
            return;
        }
    };
    if let Some(ws) = ws {
        let tail = workspace_of(&head.path).map_or("", |(_, tail)| tail);
        let Ok(_stream) = PageStream::of(ctx, head, tail, peer.ip()) else {
            return too_many_streams(stream);
        };
        proxy(ctx, stream, raw, rest, Forward::As(&id), &ws);
    } else if head.path == "/api/v1/workspaces" || head.path.starts_with("/api/v1/workspaces/") {
        if let Some(o) = head.header("origin")
            && !ctx.cfg.allowed_origins.iter().any(|a| a.eq_ignore_ascii_case(o))
        {
            error(&mut stream, Status::Forbidden, "Origin not allowed");
        } else {
            api(ctx, &mut stream, head, rest, &id);
        }
        finish(stream);
    } else {
        error(&mut stream, Status::NotFound, "not found");
        finish(stream);
    }
}

/// Whether the sessions ended at their provider are known, which an earlier controller may have been told.
fn knows_sign_outs(ctx: &Ctx) -> bool {
    let kept = ctx
        .cfg
        .sign_outs
        .as_ref()
        .filter(|_| ctx.cfg.auth.takes_logouts());
    kept.is_none_or(|s| s.ready(&ctx.cfg.auth))
}

/// `POST /oidc/backchannel-logout`, as `bicraft-cli serve` answers it: 200 once the session ended, 400
/// for a token that is refused, 404 when no issuer's logouts are taken.
fn sign_out(ctx: &Ctx, stream: &mut TcpStream, head: &Head, rest: Vec<u8>) {
    if !ctx.cfg.auth.takes_logouts() {
        return error(stream, Status::NotFound, "not found");
    }
    if head.method != "POST" {
        return respond_status(stream, Status::MethodNotAllowed, &[("Allow", "POST")]);
    }
    let length = head.content_length.unwrap_or(0);
    if length > logout::MAX_BODY {
        return error(stream, Status::PayloadTooLarge, "the body is too large");
    }
    let body = match read_body(stream, rest, length, API_BODY_DEADLINE) {
        Ok(b) => b,
        Err(s) => return respond_status(stream, s, &[]),
    };
    match ctx.cfg.auth.logout(&logout::token_of(&body)) {
        Ok(_) => {
            if let Some(kept) = &ctx.cfg.sign_outs {
                kept.keep(&ctx.cfg.auth);
            }
            json_response(stream, Status::Ok, &json!({}), &[]);
        }
        Err(why) => json_response(
            stream,
            Status::BadRequest,
            &json!({"error": "invalid_request", "error_description": why}),
            &[],
        ),
    }
}

/// The event stream of an open page (`GET …/view/…/api/events`) of a caller who was let in: it lasts as long as
/// the page, so it is not counted for its address, and leaves half of the connections to the requests. The pod
/// limits how many pages one reader has open.
struct PageStream<'a> {
    _slot: Slot<'a>,
    _address: Option<Exempt>,
}

impl<'a> PageStream<'a> {
    /// `None` for any other request; `Err` when there are too many streams.
    fn of(ctx: &'a Ctx, head: &Head, tail: &str, peer: IpAddr) -> Result<Option<Self>, ()> {
        if head.method != "GET" || !tail.starts_with("view/") || !tail.ends_with("/api/events") {
            return Ok(None);
        }
        let most = (ctx.cfg.max_connections / 2).max(1);
        Ok(Some(Self {
            _slot: Slot::acquire(&ctx.streams, most).ok_or(())?,
            _address: ctx.conns.exempt(peer),
        }))
    }
}

fn too_many_streams(mut stream: TcpStream) {
    json_response(
        &mut stream,
        Status::Unavailable,
        &json!({"error": "too many pages are open; retry later"}),
        &[("Retry-After", "10")],
    );
    finish(stream);
}

/// How a request goes to the pod.
#[derive(Clone, Copy)]
enum Forward<'a> {
    /// With the identity the gateway checked, in its headers.
    As(&'a Identity),
    /// Without an identity, with its `Authorization` header: an embed token the gateway checked.
    EmbedToken,
}

/// An embed request ([`embed_request`]).
enum EmbedRequest {
    /// The embed page or one of its files: no credentials.
    Page,
    /// A view request with an embed token whose signature and workspace hold.
    Token,
}

/// Whether the workspace pods take embedding (docs/dev/embedding.md).
fn embedding(ctx: &Ctx) -> bool {
    let p = &ctx.ctl.cfg.pod;
    p.embed_secret.is_some() || !p.embed_origins.is_empty()
}

/// An embed request for workspace `ws` (path `/w/<ws>/<tail>`), when the pods take embedding: the
/// embed page and its files (forwarded without credentials: the page reads its token from its
/// address, [`embed_page`]), or a view request with an embed token, forwarded with it once its signature and
/// workspace hold (else the refusal, with a coarse reason). `None`: any other request, which
/// authenticates as usual.
fn embed_request(
    ctx: &Ctx,
    head: &Head,
    ws: &str,
    tail: &str,
) -> Option<Result<EmbedRequest, (Status, &'static str)>> {
    if !embedding(ctx) || !tail.starts_with("view/") {
        return None;
    }
    if tail == "view/embed" || tail.starts_with("view/embed/") {
        return Some(Ok(EmbedRequest::Page));
    }
    let mut values = head.headers_named("authorization");
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    let (scheme, token) = value.trim().split_once(' ')?;
    let token = token.trim();
    if !scheme.eq_ignore_ascii_case("bearer") || !bicraft_auth::embed::is_embed_token(token) {
        return None;
    }
    let Some(key) = ctx.cfg.auth.embed_key() else {
        return Some(Err((
            Status::Unauthorized,
            "this gateway checks no embed token: give it the embed secret (BICRAFT_EMBED_SECRET_FILE)",
        )));
    };
    Some(match bicraft_auth::embed::verify(key, token, ws) {
        Ok(_) => Ok(EmbedRequest::Token),
        Err(d) if d.status() == 403 => Err((Status::Forbidden, d.describe())),
        Err(d) => Err((Status::Unauthorized, d.describe())),
    })
}

fn deny(ctx: &Ctx, stream: &mut TcpStream, denial: &Denial, ws: Option<&str>) {
    let metadata = ctx.cfg.auth.public_url().map(|p| match ws {
        Some(id) => format!("{p}{RESOURCE_METADATA_PATH}/w/{id}/mcp"),
        None => format!("{p}{RESOURCE_METADATA_PATH}"),
    });
    let (code, challenge) = ctx.cfg.auth.challenge(denial, metadata.as_deref());
    let status = match code {
        403 => Status::Forbidden,
        400 => Status::BadRequest,
        _ => Status::Unauthorized,
    };
    json_response(
        stream,
        status,
        &json!({"error": "authentication required"}),
        &[("WWW-Authenticate", &challenge)],
    );
}

fn is_admin(ctx: &Ctx, id: &Identity) -> bool {
    // admin grants are on every workspace (`SUBJECT=*`), so any name matches them
    ctx.cfg.admins.access(id, "*").is_some()
}

/// Whether `id` may use workspace `ws`: an admin, a controller-wide grant, or the workspace's own
/// grants.
/// The access `id` has on workspace `ws`: editor for an admin, else the highest of the
/// controller-wide grants and the workspace's own `grants` (editor) and `readers` (reader).
fn access(ctx: &Ctx, id: &Identity, ws: &str) -> Option<Access> {
    access_under(ctx, &grants(ctx, ws), id, ws)
}

/// The grants that decide on `ws` now: the controller-wide ones and the workspace's own.
fn grants(ctx: &Ctx, ws: &str) -> Acl {
    let mut acl = ctx.cfg.auth.acl().clone();
    if let Some(info) = ctx.ctl.workspace(ws).and_then(|w| w.info) {
        acl.grants.extend(info.grants);
    }
    acl
}

/// [`access`] under `acl` ([`grants`]).
fn access_under(ctx: &Ctx, acl: &Acl, id: &Identity, ws: &str) -> Option<Access> {
    if is_admin(ctx, id) {
        return Some(Access::Editor);
    }
    acl.access(id, ws)
}

/// The scope a reader `id` goes to the pod with, under the grants its access came from; `Err`: why
/// nothing is shown (naming no role and no text).
fn reader_scope(acl: &Acl, id: &Identity, ws: &str) -> Result<Scope, &'static str> {
    let roles = acl.model_roles(id, ws);
    let custom_data = acl.custom_data(id, ws).map_err(|_| {
        "two of your grants on this workspace give different custom data, so nothing is shown: ask the server's administrator"
    })?;
    let restricted = !roles.is_empty();
    let scope = GatewayScope {
        workspace: ws.to_string(),
        user: if restricted {
            id.user_name().to_string()
        } else {
            String::new()
        },
        roles,
        custom_data,
    };
    let header = scope.encode().ok_or(
        "your model roles, user name or custom data cannot be passed on to this workspace (too long, or not plain text), so nothing is shown: ask the server's administrator",
    )?;
    Ok(Scope { header, restricted })
}

/// The access `id` has on a workspace object, which may not be in the controller's state (yet).
fn object_access(ctx: &Ctx, id: &Identity, o: &Object) -> Option<Access> {
    access(ctx, id, &o.name).or_else(|| {
        let spec = o.spec.as_ref().ok()?;
        let w = resolve(&ctx.ctl.cfg, &o.name, &o.uid, o.generation, spec).ok()?;
        Acl { grants: w.grants }.access(id, &o.name)
    })
}

/// The API's view of a workspace for a caller of access `level`: a reader is not told who else may
/// open it, the readers with their model roles and custom data, nor the editors.
fn view(o: &Object, level: Option<Access>) -> Value {
    let mut spec = o
        .spec
        .as_ref()
        .map_or(Value::Null, |s| serde_json::to_value(s).unwrap_or(Value::Null));
    if level < Some(Access::Editor)
        && let Some(fields) = spec.as_object_mut()
    {
        fields.remove("readers");
        fields.remove("grants");
    }
    let phase = o.status.get("phase").cloned().unwrap_or(json!("Pending"));
    // why it failed is a grant that does not parse, or what the cluster refused
    let message = if level < Some(Access::Editor) && phase == "Failed" {
        json!("the workspace could not be started: ask its editors or an administrator")
    } else {
        o.status.get("message").cloned().unwrap_or(json!(""))
    };
    json!({
        "name": o.name,
        "phase": phase,
        "message": message,
        "endpoint": o.status.get("endpoint").cloned().unwrap_or(Value::Null),
        "lastActivity": o.status.get("lastActivity").cloned().unwrap_or(Value::Null),
        "volumeClaim": o.status.get("volumeClaim").cloned().unwrap_or(Value::Null),
        "spec": spec,
    })
}

fn get_object(ctx: &Ctx, name: &str) -> Result<Option<Object>, String> {
    ctx.ctl
        .kube
        .get(Resource::Workspace, name)
        .map(|v| v.as_ref().and_then(Object::from_json))
        .map_err(|e| e.to_string())
}

/// Answers that the cluster refused or failed (`why`): to an admin with what it said, which names
/// its accounts and objects; to anyone else without, the log keeping it.
fn cluster_error(ctx: &Ctx, stream: &mut TcpStream, id: &Identity, status: Status, why: &str) {
    if is_admin(ctx, id) {
        return error(stream, status, why);
    }
    eprintln!("bicraft controller: a request of {}: {why}", id.label());
    error(
        stream,
        status,
        "the cluster did not carry this out: try again, or ask an administrator (the controller's log says why)",
    );
}

fn api(ctx: &Ctx, stream: &mut TcpStream, head: &Head, rest: Vec<u8>, id: &Identity) {
    let tail = head
        .path
        .strip_prefix("/api/v1/workspaces")
        .unwrap_or_default()
        .trim_start_matches('/');
    let mut parts = tail.splitn(2, '/');
    let name = parts.next().unwrap_or_default();
    let action = parts.next();
    let method = head.method.as_str();
    match (name, action, method) {
        ("", None, "GET") => match ctx.ctl.kube.list(Resource::Workspace, None) {
            Ok(items) => {
                let list: Vec<Value> = items
                    .iter()
                    .filter_map(Object::from_json)
                    .filter_map(|o| object_access(ctx, id, &o).map(|level| view(&o, Some(level))))
                    .collect();
                json_response(stream, Status::Ok, &json!({"workspaces": list}), &[]);
            }
            Err(e) => cluster_error(ctx, stream, id, Status::InternalError, &e.to_string()),
        },
        ("", None, "POST") => create(ctx, stream, head, rest, id),
        ("", None, _) => error(stream, Status::MethodNotAllowed, "GET or POST"),
        // the name becomes a part of the cluster API's address: only a workspace's goes there
        (n, _, _) if !crate::spec::valid_name(n) => error(stream, Status::NotFound, "no such workspace"),
        (n, None, "GET") => match get_object(ctx, n) {
            Ok(o) => match o.and_then(|o| object_access(ctx, id, &o).map(|level| view(&o, Some(level)))) {
                Some(body) => json_response(stream, Status::Ok, &body, &[]),
                None => error(stream, Status::NotFound, "no such workspace"),
            },
            Err(e) => cluster_error(ctx, stream, id, Status::InternalError, &e),
        },
        (n, None, "DELETE") => {
            if !is_admin(ctx, id) {
                return error(stream, Status::Forbidden, "deleting a workspace needs an admin");
            }
            let o = match get_object(ctx, n) {
                Ok(Some(o)) => o,
                Ok(None) => return error(stream, Status::NotFound, "no such workspace"),
                Err(e) => return error(stream, Status::InternalError, &e),
            };
            let reclaim = o
                .spec
                .as_ref()
                .ok()
                .and_then(|s| s.volume.reclaim_policy)
                .unwrap_or(ctx.ctl.cfg.default_reclaim_policy);
            match ctx.ctl.kube.delete(Resource::Workspace, n) {
                Ok(_) => {
                    eprintln!("bicraft controller: workspace {n} deleted by {}", id.label());
                    ctx.ctl.kick();
                    let volume = match reclaim {
                        Reclaim::Retain if ctx.ctl.cfg.recovery.enabled => {
                            format!("retained: {} and {}", claim_name(n), recovery_claim_name(n))
                        }
                        Reclaim::Retain => format!("retained: {}", claim_name(n)),
                        Reclaim::Delete => "deleted with the workspace".to_string(),
                    };
                    json_response(
                        stream,
                        Status::Accepted,
                        &json!({"name": n, "deleted": true, "volume": volume}),
                        &[],
                    );
                }
                Err(e) => error(stream, Status::InternalError, &e.to_string()),
            }
        }
        (n, Some(a @ ("wake" | "stop")), "POST") => {
            let Some(level) = access(ctx, id, n) else {
                return error(stream, Status::NotFound, "no such workspace");
            };
            let awake = a == "wake";
            if !awake && level < Access::Editor {
                return error(
                    stream,
                    Status::Forbidden,
                    "stopping a workspace needs editor access",
                );
            }
            if let Err(e) = ctx.ctl.set_awake(n, awake) {
                return cluster_error(ctx, stream, id, Status::Conflict, &e);
            }
            if awake && !wait_ready(ctx, n) {
                return error(
                    stream,
                    Status::Unavailable,
                    "the workspace did not become ready in time",
                );
            }
            match get_object(ctx, n) {
                Ok(Some(o)) => json_response(stream, Status::Ok, &view(&o, Some(level)), &[]),
                Ok(None) => error(stream, Status::NotFound, "no such workspace"),
                Err(e) => cluster_error(ctx, stream, id, Status::InternalError, &e),
            }
        }
        (_, Some(_), _) | (_, None, _) => error(stream, Status::NotFound, "not found"),
    }
}

fn create(ctx: &Ctx, stream: &mut TcpStream, head: &Head, rest: Vec<u8>, id: &Identity) {
    if !is_admin(ctx, id) {
        return error(stream, Status::Forbidden, "creating a workspace needs an admin");
    }
    let Some(len) = head.content_length else {
        return error(stream, Status::LengthRequired, "Content-Length required");
    };
    if len > MAX_API_BODY {
        return error(stream, Status::PayloadTooLarge, "body larger than 64 KiB");
    }
    let body = match read_body(stream, rest, len, API_BODY_DEADLINE) {
        Ok(b) => b,
        Err(s) => return error(stream, s, "could not read the body"),
    };
    let mut doc: Value = match serde_json::from_slice(&body) {
        Ok(v @ Value::Object(_)) => v,
        _ => return error(stream, Status::BadRequest, "the body is a JSON object"),
    };
    let name = match doc.as_object_mut().and_then(|o| o.remove("name")) {
        Some(Value::String(s)) => s,
        _ => return error(stream, Status::BadRequest, "`name` (a string) is required"),
    };
    let spec: WorkspaceSpec = match serde_json::from_value(doc) {
        Ok(s) => s,
        Err(e) => return error(stream, Status::BadRequest, &format!("spec: {e}")),
    };
    if let Err(e) = resolve(&ctx.ctl.cfg, &name, "", 0, &spec) {
        return error(stream, Status::BadRequest, &e);
    }
    let object = json!({
        "apiVersion": format!("{}/{VERSION}", ctx.ctl.cfg.crd_group),
        "kind": KIND,
        "metadata": {"name": name, "namespace": ctx.ctl.cfg.namespace},
        "spec": spec,
    });
    match ctx.ctl.kube.create(Resource::Workspace, &object) {
        Ok(v) => {
            eprintln!("bicraft controller: workspace {name} created by {}", id.label());
            if let Err(e) = ctx.ctl.reconcile_named(&name) {
                eprintln!("bicraft controller: workspace {name}: {e}");
            }
            let o = get_object(ctx, &name)
                .ok()
                .flatten()
                .or_else(|| Object::from_json(&v));
            let body = o
                .as_ref()
                .map_or_else(|| json!({"name": name}), |o| view(o, Some(Access::Editor)));
            json_response(stream, Status::Created, &body, &[]);
        }
        Err(e) if e.status == Some(409) => error(stream, Status::Conflict, "the workspace exists"),
        Err(e) if e.status == Some(422) || e.status == Some(400) => {
            error(stream, Status::BadRequest, &e.message)
        }
        Err(e) => error(stream, Status::InternalError, &e.to_string()),
    }
}

// ---------------------------------------------------------------------------------------------
// Forwarding

fn resolve_addr(addr: &str) -> Option<SocketAddr> {
    addr.to_socket_addrs().ok()?.next()
}

/// Longest `/readyz` answer head read.
const MAX_READY_HEAD: usize = 4096;

/// What a workspace pod's `/readyz` answers (nothing: `false` for both).
#[derive(Debug, Clone, Copy, Default)]
struct Ready {
    /// 200.
    ok: bool,
    /// It applies the scope of readers held by model roles.
    scope: bool,
}

/// Asks the workspace pod's `/readyz`.
fn upstream_ready(addr: &str) -> Ready {
    let Some(sa) = resolve_addr(addr) else {
        return Ready::default();
    };
    let Ok(mut s) = TcpStream::connect_timeout(&sa, Duration::from_secs(2)) else {
        return Ready::default();
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(3)));
    if s.write_all(format!("GET /readyz HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").as_bytes())
        .is_err()
    {
        return Ready::default();
    }
    let mut buf = Vec::new();
    let mut chunk = [0u8; 512];
    while head_end(&buf).is_none() && buf.len() < MAX_READY_HEAD {
        match s.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(chunk.get(..n).unwrap_or_default()),
        }
    }
    let head = buf.get(..head_end(&buf).unwrap_or(0)).unwrap_or_default();
    Ready {
        ok: buf.starts_with(b"HTTP/1.1 200") || buf.starts_with(b"HTTP/1.0 200"),
        scope: String::from_utf8_lossy(head)
            .lines()
            .filter_map(|l| l.split_once(':'))
            .any(|(n, v)| n.eq_ignore_ascii_case(ENFORCES_HEADER) && v.trim() == ENFORCES_SCOPE),
    }
}

/// Waits for the workspace's pod to be ready, within the configured wake timeout.
fn wait_ready(ctx: &Ctx, ws: &str) -> bool {
    let addr = (ctx.cfg.upstream)(ws);
    let limit = Duration::from_secs(ctx.ctl.cfg.wake_timeout_seconds);
    let start = Instant::now();
    loop {
        if upstream_ready(&addr).ok {
            return true;
        }
        if start.elapsed() >= limit || ctx.draining.load(Ordering::SeqCst) {
            return false;
        }
        thread::sleep(READY_POLL);
    }
}

/// A header value without control characters (identity values come from tokens and claims).
fn clean(v: &str) -> String {
    v.chars().filter(|c| !c.is_control()).take(4096).collect()
}

/// A reader's scope, as its header's value.
struct Scope {
    header: String,
    /// It names model roles.
    restricted: bool,
}

/// Who a request reaches the pod as: the identity and its access (a reader with its scope), or no
/// one (embedding).
enum Who<'a> {
    Editor(&'a Identity, Access),
    Reader(&'a Identity, Scope),
    EmbedPage,
    EmbedToken,
}

/// The request head sent to the pod.
fn upstream_head(ctx: &Ctx, raw: &[u8], who: &Who<'_>, host: &str) -> Vec<u8> {
    let text = String::from_utf8_lossy(raw);
    let mut lines = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l));
    let request_line = lines.next().unwrap_or_default();
    let mut drop: Vec<String> = ctx.cfg.auth.unique_headers();
    if matches!(who, Who::EmbedToken) {
        // the embed token the gateway checked: the pod checks it again
        drop.retain(|h| h != "authorization");
    }
    for h in [
        "host",
        USER_HEADER,
        EMAIL_HEADER,
        GROUPS_HEADER,
        SCOPE_HEADER,
        "x-forwarded-user",
        "x-forwarded-email",
        "x-forwarded-groups",
    ] {
        drop.push(h.to_ascii_lowercase());
    }
    let mut out = String::with_capacity(raw.len().saturating_add(256));
    out.push_str(request_line);
    out.push_str("\r\n");
    out.push_str(&format!("Host: {host}\r\n"));
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let name = line
            .split(':')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if drop.iter().any(|d| d.eq_ignore_ascii_case(&name)) {
            continue;
        }
        out.push_str(line);
        out.push_str("\r\n");
    }
    let (id, group) = match who {
        Who::EmbedPage | Who::EmbedToken => {
            // no identity: the pod's embed page and embed tokens need none
            out.push_str("\r\n");
            return out.into_bytes();
        }
        // an owner issues and revokes embed tokens on the pod (docs/dev/embedding.md)
        Who::Editor(id, Access::Owner) if ctx.ctl.cfg.pod.embed_secret.is_some() => (id, Some(OWNER_GROUP)),
        // otherwise the pod behind the gateway sees no browser login to manage: an owner is
        // an editor there
        Who::Editor(id, _) => (id, Some(EDITOR_GROUP)),
        Who::Reader(id, scope) => {
            out.push_str(&format!("{SCOPE_HEADER}: {}\r\n", scope.header));
            // held by model roles: no access group, the scope alone opens the workspace
            (id, (!scope.restricted).then_some(READER_GROUP))
        }
    };
    out.push_str(&format!("{USER_HEADER}: {}\r\n", clean(&id.label())));
    if let Some(e) = &id.email {
        out.push_str(&format!("{EMAIL_HEADER}: {}\r\n", clean(e)));
    }
    // The identity's groups, minus any that could pose as the gateway's access group, then the
    // access group the pod maps to editor or reader (none for a reader held by model roles).
    let mut groups: Vec<String> = id
        .groups
        .iter()
        .filter(|g| !g.contains(','))
        .map(|g| clean(g))
        .filter(|g| !g.is_empty() && !g.trim().to_ascii_lowercase().starts_with(ACCESS_GROUP_PREFIX))
        .collect();
    groups.extend(group.map(str::to_string));
    out.push_str(&format!("{GROUPS_HEADER}: {}\r\n", groups.join(",")));
    out.push_str("\r\n");
    out.into_bytes()
}

/// The embed page or one of its files, asked without credentials: from the workspace's pod when it
/// runs, else [`waiting::answer`]. Nobody proved anything, so the request wakes nothing, waits for
/// nothing and does not put the idle stop off.
fn embed_page(
    ctx: &Ctx,
    mut stream: TcpStream,
    raw: &[u8],
    rest: Vec<u8>,
    head: &Head,
    ws: &str,
    tail: &str,
) {
    let addr = (ctx.cfg.upstream)(ws);
    let up = ctx
        .ctl
        .workspace(ws)
        .filter(|w| w.awake && (w.phase == Phase::Running || upstream_ready(&addr).ok))
        .and_then(|_| connect(&addr));
    match up {
        Some(up) => send_upstream(ctx, stream, up, raw, &rest, &Who::EmbedPage, ws),
        None => {
            waiting::answer(
                &mut stream,
                &head.method,
                ws,
                tail,
                &ctx.ctl.cfg.pod.embed_origins,
            );
            finish(stream);
        }
    }
}

fn connect(addr: &str) -> Option<TcpStream> {
    TcpStream::connect_timeout(&resolve_addr(addr)?, Duration::from_secs(10)).ok()
}

fn proxy(ctx: &Arc<Ctx>, mut stream: TcpStream, raw: &[u8], rest: Vec<u8>, forward: Forward<'_>, ws: &str) {
    let who = match forward {
        Forward::As(id) => {
            // the access and the scope from the same grants: a change between the two would give a
            // reader the scope of the editor it is becoming
            let acl = grants(ctx, ws);
            match access_under(ctx, &acl, id, ws) {
                Some(Access::Reader) => match reader_scope(&acl, id, ws) {
                    Ok(scope) => Who::Reader(id, scope),
                    Err(why) => {
                        error(&mut stream, Status::Forbidden, why);
                        finish(stream);
                        return;
                    }
                },
                Some(level) => Who::Editor(id, level),
                None => {
                    error(&mut stream, Status::NotFound, "no such workspace");
                    finish(stream);
                    return;
                }
            }
        }
        Forward::EmbedToken => Who::EmbedToken,
    };
    // Counted as activity from now on (before the state is read): the idle stop never races a
    // request.
    let _activity = ctx.ctl.begin(ws);
    let Some(state) = ctx.ctl.workspace(ws) else {
        error(&mut stream, Status::NotFound, "no such workspace");
        finish(stream);
        return;
    };
    if !state.awake
        && let Err(e) = ctx.ctl.set_awake(ws, true)
    {
        json_response(
            &mut stream,
            Status::Unavailable,
            &json!({"error": e}),
            &[("Retry-After", "10")],
        );
        finish(stream);
        return;
    }
    let addr = (ctx.cfg.upstream)(ws);
    if (state.phase != Phase::Running || !state.awake) && !wait_ready(ctx, ws) {
        json_response(
            &mut stream,
            Status::Unavailable,
            &json!({"error": "the workspace is starting; retry"}),
            &[("Retry-After", "10")],
        );
        finish(stream);
        return;
    }
    if let Who::Reader(id, scope) = &who
        && state.info.is_some_and(|i| i.read_replicas > 0)
        && let Some(up) = read_replica(ctx, ws, id, scope)
    {
        send_upstream(ctx, stream, up, raw, &rest, &who, ws);
        return;
    }
    let upstream = match connect(&addr) {
        Some(u) => u,
        // The pod may be restarting: wait for it once.
        None if wait_ready(ctx, ws) => match connect(&addr) {
            Some(u) => u,
            None => {
                error(&mut stream, Status::Unavailable, "the workspace is unreachable");
                finish(stream);
                return;
            }
        },
        None => {
            error(&mut stream, Status::Unavailable, "the workspace is unreachable");
            finish(stream);
            return;
        }
    };
    if matches!(&who, Who::Reader(_, scope) if scope.restricted) && !upstream_ready(&addr).scope {
        json_response(
            &mut stream,
            Status::Unavailable,
            &json!({"error": "this workspace's server does not apply model roles yet, so nothing is shown: it is being updated, or its image is older than the controller's"}),
            &[("Retry-After", "10")],
        );
        finish(stream);
        return;
    }
    send_upstream(ctx, stream, upstream, raw, &rest, &who, ws);
}

/// A connection to the read replica of `ws` that reader `id` is on, or to another one when it does
/// not answer; `None`: the workspace's own pod serves them.
fn read_replica(ctx: &Ctx, ws: &str, id: &Identity, scope: &Scope) -> Option<TcpStream> {
    let mut ready = (ctx.cfg.read_upstream)(ws);
    let reader = id.label();
    loop {
        let addr = ctx.places.place(ws, &reader, &ready, Instant::now())?;
        // as for the workspace's own pod: only one that applies model roles gets a reader held by them
        if (!scope.restricted || upstream_ready(&addr.to_string()).scope)
            && let Ok(up) = TcpStream::connect_timeout(&addr, READ_CONNECT)
        {
            return Some(up);
        }
        ready.retain(|a| *a != addr);
    }
}

/// Sends the request to the pod at `up` as `who`, and its answer back.
fn send_upstream(
    ctx: &Ctx,
    mut stream: TcpStream,
    mut up: TcpStream,
    raw: &[u8],
    rest: &[u8],
    who: &Who<'_>,
    ws: &str,
) {
    let host = render::upstream_host(&ctx.ctl.cfg, ws);
    let _ = up.set_nodelay(true);
    let _ = up.set_write_timeout(Some(ctx.cfg.upstream_idle));
    let new_head = upstream_head(ctx, raw, who, &host);
    if up.write_all(&new_head).and_then(|()| up.write_all(rest)).is_err() {
        error(
            &mut stream,
            Status::Unavailable,
            "the workspace closed the connection",
        );
        finish(stream);
        return;
    }
    pump(stream, up, &ctx.cfg);
}

/// Copies until EOF or an error (a timeout ends the copy too).
fn copy(mut from: impl Read, mut to: impl Write) -> u64 {
    let mut buf = vec![0u8; PUMP_BUF];
    let mut total = 0u64;
    loop {
        match from.read(&mut buf) {
            Ok(0) => return total,
            Ok(n) => {
                if to.write_all(buf.get(..n).unwrap_or_default()).is_err() {
                    return total;
                }
                total = total.saturating_add(n as u64);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return total,
        }
    }
}

/// Notes the status of the pod's answer, which then goes to the client as it comes.
fn note_status(pod: &TcpStream) {
    let mut line = [0u8; 12];
    // (looked at, not taken; a pod sends its head at once)
    let Ok(n) = pod.peek(&mut line) else { return };
    let said = std::str::from_utf8(line.get(..n).unwrap_or_default()).unwrap_or_default();
    if let Some(code) = said.strip_prefix("HTTP/1.1 ").and_then(|c| c.parse().ok()) {
        note_response(code, 0);
    }
}

/// How often the reader of a silent client looks whether the answer is over.
const UPLOAD_LOOK: Duration = Duration::from_secs(1);

/// A client's bytes until it closes or `done`: on Windows, shutting a socket down does not always
/// end a read that waits on it.
struct Until {
    from: TcpStream,
    done: Arc<AtomicBool>,
}

impl Read for Until {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            // (looked at first: a wait that runs out takes nothing from the socket)
            match self.from.peek(&mut [0u8; 1]) {
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                    if self.done.load(Ordering::SeqCst) {
                        return Ok(0);
                    }
                }
                Ok(0) => return Ok(0),
                Ok(_) => return self.from.read(buf),
                Err(e) => return Err(e),
            }
        }
    }
}

/// Streams the client's bytes to the pod and the pod's answer back, each on its own thread, until
/// the pod closes (it answers `Connection: close`).
fn pump(client: TcpStream, upstream: TcpStream, cfg: &GatewayConfig) {
    let _ = upstream.set_read_timeout(Some(cfg.upstream_idle));
    // The client side is read for as long as the pod works (up to 600 s), the client being silent
    // after its body; the copy ends when the pod's answer is complete and both sockets are shut
    // down below.
    let _ = client.set_write_timeout(Some(cfg.client_write));
    let (Ok(c_read), Ok(u_write)) = (client.try_clone(), upstream.try_clone()) else {
        return;
    };
    let answered = Arc::new(AtomicBool::new(false));
    let done = Arc::clone(&answered);
    // (on the handle that reads: on Windows a clone made before does not take a timeout set after)
    let _ = c_read.set_read_timeout(Some(UPLOAD_LOOK));
    let upload = thread::Builder::new()
        .name("bicraft-gateway-upload".into())
        .spawn(move || {
            let u2 = u_write.try_clone();
            copy(Until { from: c_read, done }, u_write);
            // The client finished sending (or left): tell the pod.
            if let Ok(u) = u2 {
                let _ = u.shutdown(Shutdown::Write);
            }
        });
    if let Ok(c_write) = client.try_clone() {
        let answer = upstream.try_clone().unwrap_or(upstream);
        note_status(&answer);
        copy(answer, Conn::patient(c_write, cfg.patience));
    }
    answered.store(true, Ordering::SeqCst);
    let _ = client.shutdown(Shutdown::Both);
    if let Ok(t) = upload {
        let _ = t.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::tests::sample;
    use crate::kube::{FakeKube, Kube};
    use bicraft_auth::{AuthConfig, Grant, TokenEntry};
    use std::sync::Mutex;

    const ADMIN: &str = "bicraft_admin_token_0000000000000000000000";
    const AGENT: &str = "bicraft_agent_token_0000000000000000000000";
    const OTHER: &str = "bicraft_other_token_0000000000000000000000";
    const VIEWER: &str = "bicraft_viewer_token_000000000000000000000";

    /// More than the sockets of a connection hold between two ends.
    const LARGE: usize = 64 << 20;

    fn token_entry(name: &str, token: &str) -> TokenEntry {
        TokenEntry {
            name: name.into(),
            sha256: bicraft_auth::tokens::digest(token),
            roles: Vec::new(),
            groups: Vec::new(),
        }
    }

    /// A fake pod: answers /readyz when `ready` (saying it applies scopes with `scope`, as a pod
    /// of this version does), streams [`LARGE`] bytes for `large.bin`, echoes what it received
    /// otherwise.
    struct FakePod {
        addr: SocketAddr,
        ready: Arc<AtomicBool>,
        scope: Arc<AtomicBool>,
        seen: Arc<Mutex<Vec<String>>>,
    }

    fn fake_pod() -> FakePod {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let ready = Arc::new(AtomicBool::new(false));
        let scope = Arc::new(AtomicBool::new(true));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (r, sc, s) = (ready.clone(), scope.clone(), seen.clone());
        thread::spawn(move || {
            for c in l.incoming() {
                let Ok(mut c) = c else { continue };
                let (r, sc, s) = (r.clone(), sc.clone(), s.clone());
                thread::spawn(move || {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let mut total = None;
                    loop {
                        let n = c.read(&mut chunk).unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(end) = head_end(&buf) {
                            let text = String::from_utf8_lossy(&buf[..end]).to_string();
                            let len = text
                                .lines()
                                .find_map(|l| l.strip_prefix("Content-Length: "))
                                .and_then(|v| v.trim().parse::<usize>().ok())
                                .unwrap_or(0);
                            total = Some(end + len);
                        }
                        if total.is_some_and(|t| buf.len() >= t) {
                            break;
                        }
                    }
                    let text = String::from_utf8_lossy(&buf).to_string();
                    if text.is_empty() {
                        // connected, then nothing sent: the gateway refused the request
                        return;
                    }
                    if text.starts_with("GET /readyz") {
                        let enforces = if sc.load(Ordering::SeqCst) {
                            format!("{ENFORCES_HEADER}: {ENFORCES_SCOPE}\r\n")
                        } else {
                            String::new()
                        };
                        let status = if r.load(Ordering::SeqCst) {
                            "200 OK"
                        } else {
                            "503 Service Unavailable"
                        };
                        let _ = c.write_all(
                            format!("HTTP/1.1 {status}\r\n{enforces}Content-Length: 0\r\nConnection: close\r\n\r\n")
                                .as_bytes(),
                        );
                        return;
                    }
                    s.lock().unwrap().push(text.clone());
                    if text.starts_with("GET ") && text.contains("/api/events") {
                        // a page's stream: open until the page leaves
                        let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n");
                        while c.read(&mut chunk).is_ok_and(|n| n > 0) {}
                        return;
                    }
                    if text.lines().next().is_some_and(|l| l.contains("large.bin")) {
                        let _ = c.write_all(
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {LARGE}\r\nConnection: close\r\n\r\n"
                            )
                            .as_bytes(),
                        );
                        let _ = c.write_all(&vec![b'x'; LARGE]);
                        return;
                    }
                    let body = format!("echo {} bytes", text.len());
                    let _ = c.write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    );
                });
            }
        });
        FakePod {
            addr,
            ready,
            scope,
            seen,
        }
    }

    struct Env {
        kube: Arc<FakeKube>,
        ctl: Arc<Controller>,
        gw: Gateway,
        pod: FakePod,
    }

    fn env() -> Env {
        env_with(|_, _| {})
    }

    /// [`env`] with its controller configuration and its authentication changed by `f`.
    fn env_with(f: impl FnOnce(&mut crate::config::Config, &mut AuthConfig)) -> Env {
        env_reading(f, Arc::new(|_| Vec::new()))
    }

    /// [`env_with`] with the read replicas `reads` tells.
    fn env_reading(f: impl FnOnce(&mut crate::config::Config, &mut AuthConfig), reads: ReadUpstream) -> Env {
        env_at(f, |gc| gc.read_upstream = reads)
    }

    /// [`env_with`] with the gateway's settings changed by `g`.
    fn env_at(
        f: impl FnOnce(&mut crate::config::Config, &mut AuthConfig),
        g: impl FnOnce(&mut GatewayConfig),
    ) -> Env {
        let kube = Arc::new(FakeKube::new());
        let mut cfg = sample();
        cfg.wake_timeout_seconds = 5;
        let mut ac = AuthConfig {
            tokens: vec![
                token_entry("admin", ADMIN),
                token_entry("agent", AGENT),
                token_entry("other", OTHER),
                // a group posing as the gateway's access group: dropped by the gateway
                TokenEntry {
                    groups: vec!["bicraft-gateway-editor".into()],
                    ..token_entry("viewer", VIEWER)
                },
            ],
            ..AuthConfig::default()
        };
        ac.acl.grants.push(Grant::parse_text("token:admin=*").unwrap());
        f(&mut cfg, &mut ac);
        let ctl = Controller::new(cfg, kube.clone(), vec!["127.0.0.1/32".into()]);
        let auth = Arc::new(Authenticator::new(ac).unwrap());
        let admins = Acl {
            grants: vec![Grant::parse_text("token:admin=*").unwrap()],
        };
        let pod = fake_pod();
        let pod_addr = pod.addr.to_string();
        let upstream: Upstream = Arc::new(move |_ws: &str| pod_addr.clone());
        let mut gc = GatewayConfig::new(auth, admins, upstream);
        g(&mut gc);
        let gw = Gateway::start("127.0.0.1:0".parse().unwrap(), ctl.clone(), gc).unwrap();
        Env { kube, ctl, gw, pod }
    }

    fn send(
        gw: &Gateway,
        method: &str,
        path: &str,
        token: Option<&str>,
        extra: &str,
        body: &str,
    ) -> (u16, String) {
        let mut s = TcpStream::connect(gw.addr()).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let auth = token
            .map(|t| format!("Authorization: Bearer {t}\r\n"))
            .unwrap_or_default();
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\n{auth}{extra}Content-Length: {}\r\n\r\n{body}",
            body.len()
        );
        // (a full gateway answers and closes before it reads: its answer is what is judged)
        let _ = s.write_all(request.as_bytes());
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out);
        let text = String::from_utf8_lossy(&out).to_string();
        let status = text.get(9..12).and_then(|c| c.parse().ok()).unwrap_or(0);
        let body = text
            .split_once("\r\n\r\n")
            .map(|(_, b)| b.to_string())
            .unwrap_or_default();
        (status, body)
    }

    /// A person signs out at the provider, which tells the gateway: the session's access token opens no
    /// workspace any more, another session's still does. Without a client listed there is no route.
    #[test]
    fn a_sign_out_at_the_provider_ends_the_sessions_access_token() {
        use crate::idp::{Idp, Key, now};
        let (key, forger) = (Key::ec("k"), Key::ec("k"));
        let idp = Idp::start(&[&key]);
        let gateway = |clients: &[&str]| {
            let mut issuer = bicraft_auth::IssuerConfig::new(idp.issuer.clone());
            issuer.audiences = vec!["bicraft".into()];
            issuer.logout_clients = clients.iter().map(|c| c.to_string()).collect();
            env_with(|_, ac| ac.issuers = vec![issuer])
        };
        let of = |sid: &str| {
            let mut c = idp.claims("bicraft");
            c["sid"] = json!(sid);
            key.token(&c)
        };
        let ends = |e: &Env, method: &str, by: &Key| {
            let claims = json!({"iss": idp.issuer, "aud": "app", "iat": now(), "exp": now() + 60,
                "jti": "j", "sid": "s1", "events": {"http://schemas.openid.net/event/backchannel-logout": {}}});
            let body = format!("logout_token={}", by.token(&claims));
            send(&e.gw, method, "/oidc/backchannel-logout", None, "", &body).0
        };
        let e = gateway(&["app"]);
        let lists = |token: &str| send(&e.gw, "GET", "/api/v1/workspaces", Some(token), "", "").0;
        let (gone, stays) = (of("s1"), of("s2"));
        assert_eq!((ends(&e, "GET", &key), ends(&e, "POST", &forger)), (405, 400));
        assert_eq!((lists(&gone), lists(&stays)), (200, 200));
        assert_eq!(ends(&e, "POST", &key), 200);
        assert_eq!((lists(&gone), lists(&stays)), (401, 200));
        assert_eq!(ends(&gateway(&[]), "POST", &key), 404);
    }

    /// A session ended at its provider stays ended for the next controller, and nobody is let in before it
    /// knows; one whose cluster takes no write keeps it once it does.
    #[test]
    fn a_sign_out_outlives_the_controller() {
        use crate::idp::{Idp, Key, now};
        let key = Key::ec("k");
        let idp = Idp::start(&[&key]);
        let cluster = Arc::new(FakeKube::new());
        let secret = json!({"metadata": {"name": "ended"}, "type": "Opaque"});
        cluster.create(Resource::Secret, &secret).unwrap();
        let gateway = || {
            let mut issuer = bicraft_auth::IssuerConfig::new(idp.issuer.clone());
            issuer.audiences = vec!["bicraft".into()];
            issuer.logout_clients = vec!["app".into()];
            let kept = SignOuts::new(cluster.clone(), "ended");
            env_at(|_, ac| ac.issuers = vec![issuer], |gc| gc.sign_outs = Some(kept))
        };
        let of = |sid: &str| {
            let mut c = idp.claims("bicraft");
            c["sid"] = json!(sid);
            key.token(&c)
        };
        let end = |e: &Env, sid: &str| {
            let claims = json!({"iss": idp.issuer, "aud": "app", "iat": now(), "exp": now() + 60,
                "jti": "j", "sid": sid, "events": {"http://schemas.openid.net/event/backchannel-logout": {}}});
            let body = format!("logout_token={}", key.token(&claims));
            send(&e.gw, "POST", "/oidc/backchannel-logout", None, "", &body).0
        };
        let lists = |e: &Env, sid: &str| send(&e.gw, "GET", "/api/v1/workspaces", Some(&of(sid)), "", "").0;
        let (first, other) = (gateway(), gateway());
        assert_eq!((lists(&first, "s1"), lists(&other, "s2")), (200, 200));
        assert_eq!((end(&first, "s1"), end(&other, "s2")), (200, 200));
        let next = gateway();
        assert_eq!(
            (lists(&next, "s1"), lists(&next, "s2"), lists(&next, "s3")),
            (401, 401, 200)
        );
        cluster.fail_writes(Some((Resource::Secret, 500)));
        assert_eq!((end(&next, "s3"), lists(&next, "s3")), (200, 401));
        cluster.fail_writes(None);
        let end = Instant::now() + Duration::from_secs(30);
        while lists(&gateway(), "s3") != 401 {
            assert!(Instant::now() < end, "the sign-out was never written");
            thread::sleep(Duration::from_millis(200));
        }
        assert_eq!(
            cluster.object(Resource::Secret, "ended").unwrap()["type"],
            "Opaque"
        );
    }

    /// Behind an ingress every page is at one address: the pages open do not take the connections of the
    /// requests, whatever their number, up to half of all.
    #[test]
    fn open_pages_leave_the_requests_their_connections() {
        let e = env_at(
            |_, _| {},
            |gc| {
                gc.max_connections = 12;
                gc.max_per_ip = Some(2);
            },
        );
        let create = json!({"name": "sales"}).to_string();
        assert_eq!(
            send(&e.gw, "POST", "/api/v1/workspaces", Some(ADMIN), "", &create).0,
            201
        );
        e.pod.ready.store(true, Ordering::SeqCst);
        let open = || {
            let mut s = TcpStream::connect(e.gw.addr()).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            let request = format!(
                "GET /w/sales/view/a.pbix/api/events?v=1 HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {ADMIN}\r\n\r\n"
            );
            // (the address has its connections again a moment after its pages close: until then the
            // gateway refuses at the door, before it reads, which may leave no answer to read)
            let _ = s.write_all(request.as_bytes());
            let mut head = [0u8; 12];
            let _ = s.read_exact(&mut head);
            (s, String::from_utf8_lossy(&head[9..]).to_string())
        };
        let pages: Vec<_> = (0..7).map(|_| open()).collect();
        let codes: Vec<&str> = pages.iter().map(|(_, c)| c.as_str()).collect();
        assert_eq!(codes, ["200", "200", "200", "200", "200", "200", "503"]);
        assert_eq!(send(&e.gw, "GET", "/w/sales/files/", Some(ADMIN), "", "").0, 200);
        drop(pages);
        let end = Instant::now() + Duration::from_secs(20);
        while open().1 != "200" {
            assert!(Instant::now() < end, "a page closed keeps its place");
            thread::sleep(Duration::from_millis(100));
        }
    }

    /// What was asked and answered, by whom it was answered, and what runs; never a name.
    #[test]
    fn the_figures_count_requests_refusals_and_pods() {
        let e = env_at(
            |_, _| {},
            |gc| {
                gc.metrics_listen = Some("127.0.0.1:0".parse().unwrap());
                gc.max_connections = 1;
            },
        );
        let figures = || {
            let mut s = TcpStream::connect(e.gw.metrics_addr().unwrap()).unwrap();
            write!(s, "GET /metrics HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
            let mut text = String::new();
            s.read_to_string(&mut text).unwrap();
            text
        };
        // (one connection is served at once: each ends before the next)
        let until = |open: usize| {
            let end = Instant::now() + Duration::from_secs(20);
            while e.gw.open_connections() != open {
                assert!(Instant::now() < end);
                thread::sleep(Duration::from_millis(5));
            }
        };
        let send = |method: &str, path: &str, token: Option<&str>, body: &str| {
            until(0);
            send(&e.gw, method, path, token, "", body).0
        };
        let create = json!({"name": "sales"}).to_string();
        assert_eq!(send("POST", "/api/v1/workspaces", Some(ADMIN), &create), 201);
        e.pod.ready.store(true, Ordering::SeqCst);
        assert_eq!(send("GET", "/w/sales/files/", Some(ADMIN), ""), 200);
        assert_eq!(send("GET", "/w/sales/files/", None, ""), 401);
        e.kube
            .set_status(Resource::Deployment, "bws-sales", json!({"readyReplicas": 1}));
        e.ctl.reconcile_all(Instant::now(), 0).unwrap();
        until(0);
        let held = TcpStream::connect(e.gw.addr()).unwrap();
        until(1);
        let refused = super::tests::send(&e.gw, "GET", "/w/sales/files/", Some(ADMIN), "", "");
        assert_eq!(refused.0, 503);
        drop(held);
        let text = figures();
        for line in [
            "bicraft_gateway_requests_total{route=\"api\",code=\"201\"} 1",
            "bicraft_gateway_requests_total{route=\"workspace\",code=\"200\"} 1",
            "bicraft_gateway_requests_total{route=\"workspace\",code=\"401\"} 1",
            "bicraft_gateway_connections_refused_total 1",
            "bicraft_controller_workspaces{phase=\"Running\"} 1",
            "bicraft_controller_pods{part=\"main\",state=\"ready\"} 1",
            "bicraft_controller_wakes_total 1",
        ] {
            assert!(text.contains(line), "{line}: {text}");
        }
        assert!(!text.contains("sales") && !text.contains("token:admin"), "{text}");
        // the figures are on their own port only
        assert_eq!(send("GET", "/metrics", Some(ADMIN), ""), 404);
    }

    #[test]
    fn probes_hosts_and_authentication() {
        let e = env();
        assert_eq!(send(&e.gw, "GET", "/healthz", None, "", "").0, 200);
        assert_eq!(send(&e.gw, "GET", "/readyz", None, "", "").0, 503);
        e.ctl.reconcile_all(Instant::now(), 0).unwrap();
        assert_eq!(send(&e.gw, "GET", "/readyz", None, "", "").0, 200);
        let (s, _) = send(&e.gw, "GET", "/api/v1/workspaces", None, "", "");
        assert_eq!(s, 401);
        let (s, _) = send(
            &e.gw,
            "GET",
            "/api/v1/workspaces",
            Some("bicraft_wrong_0000000000000000000000000"),
            "",
            "",
        );
        assert_eq!(s, 401);
        let mut st = TcpStream::connect(e.gw.addr()).unwrap();
        write!(
            st,
            "GET /api/v1/workspaces HTTP/1.1\r\nHost: evil.example\r\nAuthorization: Bearer {ADMIN}\r\n\r\n"
        )
        .unwrap();
        let mut out = String::new();
        let _ = st.read_to_string(&mut out);
        assert!(out.starts_with("HTTP/1.1 403"), "{out}");
        let (s, _) = send(
            &e.gw,
            "GET",
            "/api/v1/workspaces",
            Some(ADMIN),
            "Origin: https://evil.example\r\n",
            "",
        );
        assert_eq!(s, 403);
        assert_eq!(send(&e.gw, "GET", "/elsewhere", Some(ADMIN), "", "").0, 404);
    }

    #[test]
    fn readers_go_to_the_read_replicas_and_nobody_else() {
        let pods = [fake_pod(), fake_pod()];
        let listed = Arc::new(Mutex::new(Vec::new()));
        let l = Arc::clone(&listed);
        let e = env_reading(
            |_, ac| {
                let g = Grant::parse_text_as("token:other=sales:West", Access::Reader);
                ac.acl.grants.push(g.unwrap());
            },
            Arc::new(move |_| l.lock().unwrap().clone()),
        );
        let spec = json!({"grants": ["token:agent"], "readers": ["token:viewer"], "readReplicas": 2});
        e.kube
            .create(
                Resource::Workspace,
                &json!({"metadata": {"name": "sales"}, "spec": spec}),
            )
            .unwrap();
        e.ctl.reconcile_all(Instant::now(), 0).unwrap();
        e.pod.ready.store(true, Ordering::SeqCst);
        let get = |who: &str| {
            assert_eq!(send(&e.gw, "GET", "/w/sales/files/", Some(who), "", "").0, 200);
        };
        // the requests each pod got since last asked: the workspace's own, then the replicas
        let seen = || -> Vec<usize> {
            [&e.pod, &pods[0], &pods[1]]
                .iter()
                .map(|p| std::mem::take(&mut *p.seen.lock().unwrap()).len())
                .collect()
        };
        // none ready: the workspace's own pod serves its readers
        get(VIEWER);
        assert_eq!(seen(), [1, 0, 0]);
        *listed.lock().unwrap() = pods.iter().map(|p| p.addr).collect();
        for _ in 0..3 {
            get(OTHER);
            get(AGENT);
        }
        let n = seen();
        assert_eq!(n[0], 3, "an editor never reads from a replica");
        assert!(n[1] == 3 || n[2] == 3, "a reader stays on one replica: {n:?}");
        // that one no longer applies model roles: a reader held by them goes to the other
        let (at, rest) = if n[1] == 3 { (0, 1) } else { (1, 0) };
        pods[at].scope.store(false, Ordering::SeqCst);
        get(OTHER);
        assert_eq!(seen()[rest + 1], 1);
        // no pod applies them: nothing is shown
        pods[rest].scope.store(false, Ordering::SeqCst);
        e.pod.scope.store(false, Ordering::SeqCst);
        assert_eq!(send(&e.gw, "GET", "/w/sales/files/", Some(OTHER), "", "").0, 503);
        assert_eq!(seen(), [0, 0, 0]);
    }

    #[test]
    fn a_standby_serves_nothing() {
        let kube = Arc::new(FakeKube::new());
        let clock: crate::leader::Clock = Arc::new(Instant::now);
        let lead = |id: &str| crate::Leader::new(kube.clone(), "bi", "ctl", id, clock.clone());
        let (other, mine) = (lead("other"), lead("mine"));
        other.step();
        mine.step();
        let ctl = Controller::elected(sample(), kube.clone(), Vec::new(), mine.clone(), Duration::ZERO);
        let mut ac = AuthConfig {
            tokens: vec![token_entry("admin", ADMIN)],
            ..AuthConfig::default()
        };
        let admins = Acl {
            grants: vec![Grant::parse_text("token:admin=*").unwrap()],
        };
        ac.acl = admins.clone();
        let upstream: Upstream = Arc::new(|_: &str| "127.0.0.1:9".into());
        let gc = GatewayConfig::new(Arc::new(Authenticator::new(ac).unwrap()), admins, upstream);
        let gw = Gateway::start("127.0.0.1:0".parse().unwrap(), ctl.clone(), gc).unwrap();
        let ask = |path: &str| send(&gw, "GET", path, Some(ADMIN), "", "");
        // alive, not ready; a request that comes anyway is told to come back, not that there is
        // no such workspace
        assert_eq!(ask("/healthz").0, 200);
        assert_eq!(ask("/readyz"), (503, "standby\n".to_string()));
        assert_eq!(ask("/w/sales/mcp").0, 503);
        assert_eq!(ask("/api/v1/workspaces").0, 503);
        // the other one stops: this one leads, and is ready once it knows the workspaces
        assert!(other.release());
        mine.step();
        assert_eq!(ask("/readyz").0, 503);
        ctl.reconcile_all(Instant::now(), 0).unwrap();
        assert_eq!(ask("/readyz").0, 200);
        assert_eq!(ask("/api/v1/workspaces").0, 200);
    }

    #[test]
    fn the_api_creates_lists_and_deletes() {
        let e = env();
        let body = r#"{"name": "sales", "grants": ["token:agent"], "idleTimeoutSeconds": 60}"#;
        assert_eq!(
            send(&e.gw, "POST", "/api/v1/workspaces", Some(AGENT), "", body).0,
            403
        );
        let (s, b) = send(&e.gw, "POST", "/api/v1/workspaces", Some(ADMIN), "", body);
        assert_eq!(s, 201, "{b}");
        let v: Value = serde_json::from_str(&b).unwrap();
        assert_eq!(v["phase"], "Idle");
        assert!(e.kube.object(Resource::Deployment, "bws-sales").is_some());
        assert_eq!(
            send(&e.gw, "POST", "/api/v1/workspaces", Some(ADMIN), "", body).0,
            409
        );
        let bad = r#"{"name": "big", "sizeClass": "huge"}"#;
        let (s, b) = send(&e.gw, "POST", "/api/v1/workspaces", Some(ADMIN), "", bad);
        assert_eq!(s, 400);
        assert!(b.contains("sizeClass"));
        assert_eq!(
            send(
                &e.gw,
                "POST",
                "/api/v1/workspaces",
                Some(ADMIN),
                "",
                r#"{"name": "x", "memory": 1}"#
            )
            .0,
            400
        );
        assert_eq!(
            send(&e.gw, "POST", "/api/v1/workspaces", Some(ADMIN), "", "[1]").0,
            400
        );
        // Lists show what the caller may open.
        let (_, b) = send(&e.gw, "GET", "/api/v1/workspaces", Some(AGENT), "", "");
        assert!(b.contains("\"sales\""));
        let (_, b) = send(&e.gw, "GET", "/api/v1/workspaces", Some(OTHER), "", "");
        assert!(!b.contains("\"sales\""));
        assert_eq!(
            send(&e.gw, "GET", "/api/v1/workspaces/sales", Some(OTHER), "", "").0,
            404
        );
        assert_eq!(
            send(&e.gw, "GET", "/api/v1/workspaces/sales", Some(AGENT), "", "").0,
            200
        );
        assert_eq!(
            send(&e.gw, "DELETE", "/api/v1/workspaces/sales", Some(AGENT), "", "").0,
            403
        );
        let (s, b) = send(&e.gw, "DELETE", "/api/v1/workspaces/sales", Some(ADMIN), "", "");
        assert_eq!(s, 202);
        assert!(b.contains("retained: bws-sales-data"), "{b}");
        assert!(e.kube.object(Resource::Deployment, "bws-sales").is_none());
        assert!(e.kube.object(Resource::Claim, "bws-sales-data").is_some());
        assert_eq!(
            send(&e.gw, "DELETE", "/api/v1/workspaces/sales", Some(ADMIN), "", "").0,
            404
        );
    }

    #[test]
    fn a_request_wakes_the_workspace_and_is_forwarded_with_the_identity() {
        let e = env();
        e.kube
            .create(
                Resource::Workspace,
                &json!({"metadata": {"name": "sales"}, "spec": {"grants": ["token:agent"], "readers": ["token:viewer"]}}),
            )
            .unwrap();
        e.ctl.reconcile_all(Instant::now(), 0).unwrap();
        // Not granted: answered as missing, nothing wakes.
        assert_eq!(send(&e.gw, "POST", "/w/sales/mcp", Some(OTHER), "", "{}").0, 404);
        assert_eq!(
            send(&e.gw, "POST", "/w/nowhere/mcp", Some(ADMIN), "", "{}").0,
            404
        );
        assert!(!e.ctl.workspace("sales").unwrap().awake);
        // The pod becomes ready a moment after the wake-up.
        let ready = e.pod.ready.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(700));
            ready.store(true, Ordering::SeqCst);
        });
        let (s, b) = send(
            &e.gw,
            "POST",
            "/w/sales/mcp?x=1",
            Some(AGENT),
            "X-Bicraft-Gateway-User: forged\r\nX-Forwarded-User: forged\r\n",
            "{\"jsonrpc\":\"2.0\"}",
        );
        assert_eq!(s, 200, "{b}");
        assert!(b.starts_with("echo"));
        let d = e.kube.object(Resource::Deployment, "bws-sales").unwrap();
        assert_eq!(d["spec"]["replicas"], 1);
        let seen = e.pod.seen.lock().unwrap().clone();
        let req = seen.last().unwrap();
        assert!(req.starts_with("POST /w/sales/mcp?x=1 HTTP/1.1\r\n"), "{req}");
        assert!(req.contains("Host: bws-sales.bi.svc:7878\r\n"));
        assert!(req.contains("X-Bicraft-Gateway-User: token:agent\r\n"));
        assert!(
            req.contains("X-Bicraft-Gateway-Groups: bicraft-gateway-editor\r\n"),
            "{req}"
        );
        assert!(!req.contains("forged"));
        assert!(!req.contains("Authorization"));
        assert!(req.ends_with("{\"jsonrpc\":\"2.0\"}"));
        // Activity was recorded and released (the handler thread ends just after the answer).
        let t = Instant::now();
        while e.ctl.workspace("sales").unwrap().inflight > 0 && t.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(20));
        }
        let w = e.ctl.workspace("sales").unwrap();
        assert_eq!(w.inflight, 0);
        assert!(w.awake);
        // A reader is forwarded as a reader, whatever groups its identity claims, and may not stop it.
        let (s, _) = send(&e.gw, "POST", "/w/sales/mcp", Some(VIEWER), "", "{}");
        assert_eq!(s, 200);
        let seen = e.pod.seen.lock().unwrap().clone();
        let req = seen.last().unwrap();
        assert!(req.contains("X-Bicraft-Gateway-User: token:viewer\r\n"), "{req}");
        assert!(
            req.contains("X-Bicraft-Gateway-Groups: bicraft-gateway-reader\r\n"),
            "{req}"
        );
        assert!(!req.contains("bicraft-gateway-editor"), "{req}");
        assert_eq!(
            send(
                &e.gw,
                "POST",
                "/api/v1/workspaces/sales/stop",
                Some(VIEWER),
                "",
                ""
            )
            .0,
            403
        );
        assert_eq!(
            send(
                &e.gw,
                "POST",
                "/api/v1/workspaces/sales/wake",
                Some(VIEWER),
                "",
                ""
            )
            .0,
            200
        );
        assert_eq!(
            send(&e.gw, "DELETE", "/api/v1/workspaces/sales", Some(VIEWER), "", "").0,
            403
        );
    }

    /// Document views, their MCP endpoints and the UI control channel (`bicraft-cli serve
    /// --viewer-control`) go through as they are: paths, queries and the control token's header,
    /// with the checked identity instead of the credential.
    #[test]
    fn view_and_control_routes_reach_the_pod_with_the_control_header() {
        let e = env();
        e.kube
            .create(
                Resource::Workspace,
                &json!({"metadata": {"name": "sales"}, "spec": {"grants": ["token:agent"]}}),
            )
            .unwrap();
        e.ctl.reconcile_all(Instant::now(), 0).unwrap();
        e.pod.ready.store(true, Ordering::SeqCst);
        let view = "0123456789abcdef0123456789abcdef";
        for (method, path, extra) in [
            (
                "POST",
                "/w/sales/view/api/session".to_string(),
                "Content-Type: application/json\r\n",
            ),
            (
                "POST",
                format!("/w/sales/mcp/view/{view}"),
                "Mcp-Method: tools/call\r\n",
            ),
            (
                "GET",
                "/w/sales/view/api/control".to_string(),
                "X-Bicraft-Control: ctl-token-0123456789abcdef0123456789\r\n",
            ),
            (
                "POST",
                format!("/w/sales/view/api/control?v={view}"),
                "X-Bicraft-Control: ctl-token-0123456789abcdef0123456789\r\n",
            ),
            (
                "GET",
                format!("/w/sales/view/api/control/events?v={view}"),
                "Accept: text/event-stream\r\n",
            ),
            (
                "POST",
                format!("/w/sales/view/api/control/reply?v={view}"),
                "X-Bicraft-Token: page-token\r\n",
            ),
        ] {
            let (st, b) = send(&e.gw, method, &path, Some(AGENT), extra, "{}");
            assert_eq!(st, 200, "{path}: {b}");
            let seen = e.pod.seen.lock().unwrap().clone();
            let req = seen.last().unwrap();
            assert!(req.starts_with(&format!("{method} {path} HTTP/1.1\r\n")), "{req}");
            assert!(req.contains(extra), "{path}: the header goes through: {req}");
            assert!(req.contains("X-Bicraft-Gateway-User: token:agent\r\n"), "{req}");
            assert!(!req.contains("Authorization"), "{req}");
        }
    }

    /// Embedding (docs/dev/embedding.md): the embed page reaches the pod without credentials, an embed
    /// token reaches it once the gateway checked it, a forged one never wakes the pod, and owners
    /// reach the pod as owners.
    #[test]
    fn embed_pages_and_checked_embed_tokens_reach_the_pod() {
        use bicraft_auth::embed::{EmbedKey, EmbedRequest};
        let secret = b"an embed secret of the gateway tests, long enough";
        let token_for = |key: &EmbedKey, ws: &str| {
            let r = EmbedRequest {
                workspace: ws.into(),
                file: "a.pbip".into(),
                roles: Vec::new(),
                user: None,
                custom_data: None,
                lang: None,
                exports: Default::default(),
                ttl_secs: 600,
            };
            bicraft_auth::embed::issue(key, &r).unwrap().token
        };
        let key = EmbedKey::new(secret).unwrap();
        let workspace = json!({"metadata": {"name": "sales"}, "spec": {"grants": ["token:agent"]}});

        // off: the embed page and embed tokens are any request, authenticated as usual
        let e = env();
        e.kube.create(Resource::Workspace, &workspace).unwrap();
        e.ctl.reconcile_all(Instant::now(), 0).unwrap();
        e.pod.ready.store(true, Ordering::SeqCst);
        assert_eq!(send(&e.gw, "GET", "/w/sales/view/embed/", None, "", "").0, 401);
        let t = token_for(&key, "sales");
        assert_eq!(
            send(&e.gw, "GET", "/w/sales/view/api/state?v=x", Some(&t), "", "").0,
            401
        );
        assert!(e.pod.seen.lock().unwrap().is_empty());
        drop(e);

        let e = env_with(|cfg, ac| {
            cfg.pod.embed_origins = vec!["https://portal.example.com".into()];
            cfg.pod.embed_secret = Some(crate::config::SecretKey {
                name: "embed".into(),
                key: "secret".into(),
            });
            ac.embed_key = Some(EmbedKey::new(secret).unwrap());
            ac.acl
                .grants
                .push(Grant::parse_text_as("token:other=sales", Access::Owner).unwrap());
        });
        e.kube.create(Resource::Workspace, &workspace).unwrap();
        e.ctl.reconcile_all(Instant::now(), 0).unwrap();
        e.pod.ready.store(true, Ordering::SeqCst);
        let last = || e.pod.seen.lock().unwrap().last().cloned().unwrap_or_default();
        // a checked token, with its header and no identity
        let (s, b) = send(&e.gw, "GET", "/w/sales/view/api/state?v=x", Some(&t), "", "");
        assert_eq!(s, 200, "{b}");
        let req = last();
        assert!(req.contains(&format!("Authorization: Bearer {t}\r\n")), "{req}");
        assert!(!req.contains("X-Bicraft-Gateway-User"), "{req}");
        // the page of the workspace it woke, without credentials or identity
        let (s, b) = send(&e.gw, "GET", "/w/sales/view/embed/?tabs=0", None, "", "");
        assert_eq!(s, 200, "{b}");
        let req = last();
        assert!(
            req.starts_with("GET /w/sales/view/embed/?tabs=0 HTTP/1.1\r\n"),
            "{req}"
        );
        assert!(
            !req.contains("X-Bicraft-Gateway-User") && !req.contains("Authorization"),
            "{req}"
        );
        // forged, for another workspace, or outside the view: never forwarded as a token
        let before = e.pod.seen.lock().unwrap().len();
        let other_key = EmbedKey::new(b"another secret, as after a rotation of the key").unwrap();
        for (token, path, status) in [
            (token_for(&other_key, "sales"), "/w/sales/view/api/state?v=x", 401),
            (token_for(&key, "hr"), "/w/sales/view/api/state?v=x", 403),
            (t.clone(), "/w/sales/mcp", 401),
            (t.clone(), "/w/sales/files/", 401),
        ] {
            let (s, b) = send(&e.gw, "GET", path, Some(&token), "", "");
            assert_eq!(s, status, "{path}: {b}");
            assert!(!b.contains(&token));
        }
        assert_eq!(
            e.pod.seen.lock().unwrap().len(),
            before,
            "nothing reached the pod"
        );
        // an owner reaches the pod as an owner (embed tokens are theirs to issue)
        let (s, _) = send(&e.gw, "POST", "/w/sales/view/embed-token", Some(OTHER), "", "{}");
        assert_eq!(s, 200);
        let req = last();
        assert!(
            req.contains(&format!("{GROUPS_HEADER}: {OWNER_GROUP}\r\n")),
            "{req}"
        );
        assert!(!req.contains("Authorization"), "{req}");
    }

    /// The embed page of a workspace that does not run: the page that waits, for anyone, and nothing
    /// wakes; an embed token wakes it, and the page then comes from the pod.
    #[test]
    fn the_embed_page_wakes_nothing_and_keeps_nothing_awake() {
        use bicraft_auth::embed::{EmbedKey, EmbedRequest};
        let secret = b"an embed secret of the gateway tests, long enough";
        let e = env_with(|cfg, ac| {
            cfg.pod.embed_origins = vec!["https://portal.example.com".into()];
            ac.embed_key = Some(EmbedKey::new(secret).unwrap());
        });
        e.kube
            .create(
                Resource::Workspace,
                &json!({"metadata": {"name": "sales"}, "spec": {"idleTimeoutSeconds": 60}}),
            )
            .unwrap();
        e.ctl.reconcile_all(Instant::now(), 0).unwrap();
        e.pod.ready.store(true, Ordering::SeqCst);
        let page = |ws: &str| {
            let (s, b) = send(&e.gw, "GET", &format!("/w/{ws}/view/embed/?tabs=0"), None, "", "");
            assert_eq!(s, 200, "{b}");
            b
        };
        let without_nonce = |b: String| -> String { b.lines().filter(|l| !l.contains("nonce")).collect() };
        let waiting = page("sales");
        assert!(waiting.contains("Opening the report"), "{waiting}");
        // a workspace that does not exist is not told from one that sleeps
        assert_eq!(without_nonce(waiting), without_nonce(page("nowhere")));
        assert_eq!(send(&e.gw, "GET", "/w/sales/view/embed", None, "", "").0, 308);
        for (method, file) in [("GET", "boot.js"), ("POST", ""), ("PUT", "../../files/a")] {
            let (s, _) = send(
                &e.gw,
                method,
                &format!("/w/sales/view/embed/{file}"),
                None,
                "",
                "",
            );
            assert!(s == 503 || s == 405, "{method} {file}: {s}");
        }
        // a forged token is no better than none
        let forged = "bce_e30.AAAA";
        let (s, _) = send(
            &e.gw,
            "GET",
            "/w/sales/view/api/state?v=waiting",
            Some(forged),
            "",
            "",
        );
        assert_eq!(s, 401);
        assert!(!e.ctl.workspace("sales").unwrap().awake);
        assert!(e.pod.seen.lock().unwrap().is_empty());

        let request = EmbedRequest {
            workspace: "sales".into(),
            file: "a.pbip".into(),
            roles: Vec::new(),
            user: None,
            custom_data: None,
            lang: None,
            exports: Default::default(),
            ttl_secs: 600,
        };
        let token = bicraft_auth::embed::issue(&EmbedKey::new(secret).unwrap(), &request)
            .unwrap()
            .token;
        let (s, _) = send(
            &e.gw,
            "GET",
            "/w/sales/view/api/state?v=waiting",
            Some(&token),
            "",
            "",
        );
        assert_eq!(s, 200);
        assert!(e.ctl.workspace("sales").unwrap().awake);
        assert!(page("sales").starts_with("echo"));
        // asking for the page again and again does not put the idle stop off
        let t = Instant::now();
        while e.ctl.workspace("sales").unwrap().inflight > 0 && t.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(20));
        }
        let last = e.ctl.workspace("sales").unwrap().last;
        assert!(page("sales").starts_with("echo"));
        assert_eq!(e.ctl.workspace("sales").unwrap().last, last);
    }

    /// The page that waits is framed by the origins the embed page is, and runs its own script only.
    #[test]
    fn the_waiting_page_is_framed_by_the_allowed_origins_only() {
        for (origins, ancestors) in [
            (vec![], "frame-ancestors 'none'\r\n"),
            (
                vec!["https://portal.example.com".to_string()],
                "frame-ancestors https://portal.example.com\r\n",
            ),
        ] {
            let e = env_with(|cfg, _| {
                cfg.pod.embed_origins = origins;
                cfg.pod.embed_secret = Some(crate::config::SecretKey {
                    name: "embed".into(),
                    key: "secret".into(),
                });
            });
            let answer = || {
                let mut s = TcpStream::connect(e.gw.addr()).unwrap();
                write!(s, "GET /w/sales/view/embed/ HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
                let mut out = String::new();
                let _ = s.read_to_string(&mut out);
                out
            };
            let nonce = |out: &str| {
                let n = out.split("script-src 'nonce-").nth(1).unwrap();
                n.split('\'').next().unwrap().to_string()
            };
            let (one, two) = (answer(), answer());
            assert!(one.contains(ancestors), "{one}");
            assert!(
                one.contains(&format!("<script nonce=\"{}\">", nonce(&one))),
                "{one}"
            );
            assert_ne!(nonce(&one), nonce(&two));
        }
    }

    /// An awake workspace `sales` with editor `token:agent`, and controller-wide grants `grants`.
    fn roles_env(grants: Vec<Value>) -> Env {
        let e = env_with(|_, ac| {
            for g in &grants {
                ac.acl.grants.push(Grant::parse_json(g).unwrap());
            }
        });
        e.kube
            .create(
                Resource::Workspace,
                &json!({"metadata": {"name": "sales"}, "spec": {"grants": ["token:agent"]}}),
            )
            .unwrap();
        e.ctl.reconcile_all(Instant::now(), 0).unwrap();
        e.pod.ready.store(true, Ordering::SeqCst);
        e
    }

    fn reader(subject: &str, roles: Value, custom_data: Option<&str>) -> Value {
        let mut g =
            json!({"subject": subject, "workspaces": ["sales"], "access": "reader", "model_roles": roles});
        if let Some(d) = custom_data {
            g["custom_data"] = json!(d);
        }
        g
    }

    /// The values of header `name` in a request the pod received.
    fn values<'a>(req: &'a str, name: &str) -> Vec<&'a str> {
        req.lines()
            .filter_map(|l| l.split_once(':'))
            .filter(|(n, _)| n.trim().eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim())
            .collect()
    }

    #[test]
    fn a_reader_goes_with_its_model_roles_and_cannot_set_them() {
        let e = roles_env(vec![
            reader("token:other", json!(["West", "Nord, Est"]), Some("t7")),
            // united with the other grant's; a grant without roles lifts none
            reader("token:other", json!(["North"]), None),
            json!({"subject": "*", "workspaces": "*", "access": "reader"}),
        ]);
        let last = || e.pod.seen.lock().unwrap().last().cloned().unwrap_or_default();
        let forged = GatewayScope {
            workspace: "sales".into(),
            roles: vec!["Everything".into()],
            user: "boss".into(),
            custom_data: None,
        }
        .encode()
        .unwrap();
        for extra in [
            String::new(),
            format!("{SCOPE_HEADER}: {forged}\r\n"),
            format!("x-bicraft-gateway-scope: {forged}\r\nX-BICRAFT-GATEWAY-SCOPE:{forged}\r\n"),
            format!("{SCOPE_HEADER}:\r\n"),
        ] {
            let (s, b) = send(&e.gw, "POST", "/w/sales/mcp", Some(OTHER), &extra, "{}");
            assert_eq!(s, 200, "{extra}: {b}");
            let req = last();
            let got = values(&req, SCOPE_HEADER);
            assert_eq!(got.len(), 1, "{req}");
            assert_eq!(
                GatewayScope::decode(got[0]),
                Some(GatewayScope {
                    workspace: "sales".into(),
                    roles: vec!["West".into(), "Nord, Est".into(), "North".into()],
                    user: "other".into(),
                    custom_data: Some("t7".into()),
                }),
            );
            // in no access group: a pod that ignores the scope has no grant for it
            assert!(!req.contains(ACCESS_GROUP_PREFIX), "{req}");
            // an editor has no scope, a reader without roles says so
            let (s, _) = send(&e.gw, "POST", "/w/sales/mcp", Some(AGENT), &extra, "{}");
            assert_eq!(s, 200);
            let req = last();
            assert!(values(&req, SCOPE_HEADER).is_empty(), "{req}");
            assert_eq!(values(&req, GROUPS_HEADER), [EDITOR_GROUP]);
            let (s, _) = send(&e.gw, "POST", "/w/sales/mcp", Some(VIEWER), &extra, "{}");
            assert_eq!(s, 200);
            let req = last();
            assert_eq!(values(&req, GROUPS_HEADER), [READER_GROUP]);
            let scope = GatewayScope::decode(values(&req, SCOPE_HEADER)[0]).unwrap();
            assert!(scope.roles.is_empty() && scope.workspace == "sales");
        }
    }

    /// Roles from the workspace's own `spec.readers`: applied as the controller's, united with them,
    /// and told to no reader.
    #[test]
    fn a_workspace_holds_its_own_readers_to_model_roles() {
        let e = env_with(|_, ac| {
            let g = reader("token:other", json!(["North"]), None);
            ac.acl.grants.push(Grant::parse_json(&g).unwrap());
        });
        let readers = json!([
            {"subject": "token:other", "modelRoles": ["West"], "customData": "t7"},
            {"subject": "token:viewer", "modelRoles": ["East"]},
            // no roles: lifts none that another entry names
            "token:viewer",
        ]);
        let workspace = |readers: &Value| json!({"metadata": {"name": "sales"}, "spec": {"grants": ["token:agent"], "readers": readers}});
        e.kube.create(Resource::Workspace, &workspace(&readers)).unwrap();
        e.ctl.reconcile_all(Instant::now(), 0).unwrap();
        e.pod.ready.store(true, Ordering::SeqCst);
        let sent = |token: &str| {
            let (s, b) = send(&e.gw, "GET", "/w/sales/view/", Some(token), "", "");
            assert_eq!(s, 200, "{b}");
            let req = e.pod.seen.lock().unwrap().last().cloned().unwrap();
            assert!(!req.contains(ACCESS_GROUP_PREFIX), "{req}");
            GatewayScope::decode(values(&req, SCOPE_HEADER)[0]).unwrap()
        };
        let scope = sent(OTHER);
        assert_eq!(scope.roles, ["North", "West"]);
        assert_eq!(scope.custom_data.as_deref(), Some("t7"));
        assert_eq!(sent(VIEWER).roles, ["East"]);
        // the editor reads the entries back, a reader is told none, their own included
        for path in ["/api/v1/workspaces", "/api/v1/workspaces/sales"] {
            let (_, b) = send(&e.gw, "GET", path, Some(AGENT), "", "");
            assert!(b.contains("\"West\"") && b.contains("\"t7\""), "{b}");
            let (s, b) = send(&e.gw, "GET", path, Some(VIEWER), "", "");
            assert_eq!(s, 200);
            assert!(
                b.contains("sales") && !b.contains("West") && !b.contains("t7"),
                "{b}"
            );
            assert!(!b.contains("token:agent"), "nor who edits it: {b}");
        }
        let (s, b) = send(
            &e.gw,
            "POST",
            "/api/v1/workspaces/sales/wake",
            Some(VIEWER),
            "",
            "",
        );
        assert!(s == 200 && !b.contains("West"), "{b}");
        // an entry that lost its roles closes the workspace to its readers, and says no value
        let bad = r#"{"name": "hr", "readers": [{"subject": "token:other", "customData": "t7"}]}"#;
        let (s, b) = send(&e.gw, "POST", "/api/v1/workspaces", Some(ADMIN), "", bad);
        assert!(s == 400 && b.contains("modelRoles") && !b.contains("t7"), "{b}");
    }

    /// Why a workspace failed quotes the cluster or its grants: its editors read it, not its readers.
    #[test]
    fn a_reader_is_not_told_why_a_workspace_failed() {
        let why = "applying Deployment bws-sales: forbidden: system:serviceaccount:bi:controller";
        let o = Object::from_json(&json!({"metadata": {"name": "sales"}, "spec": {},
            "status": {"phase": "Failed", "message": why}}))
        .unwrap();
        let said = |level| view(&o, Some(level))["message"].clone();
        assert_eq!(said(Access::Editor), why);
        assert!(!said(Access::Reader).to_string().contains("serviceaccount"));
    }

    /// A Kubernetes API that refuses everything, naming its service account, and what it was asked.
    fn refusing_api() -> (String, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let seen = Arc::clone(&asked);
        thread::spawn(move || {
            for c in l.incoming() {
                let Ok(mut c) = c else { continue };
                let mut buf = [0u8; 4096];
                let n = c.read(&mut buf).unwrap_or(0);
                let line = String::from_utf8_lossy(&buf[..n])
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_string();
                seen.lock().unwrap().push(line);
                let body = r#"{"message": "forbidden: User system:serviceaccount:bi:controller"}"#;
                let _ = write!(
                    c,
                    "HTTP/1.1 403 Forbidden\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (url, asked)
    }

    /// What the cluster's API says goes to the admins; a name that no workspace has is not asked of
    /// it, whoever asks.
    #[test]
    fn a_caller_reaches_the_clusters_api_by_workspace_names_only() {
        let (url, asked) = refusing_api();
        let kube = crate::kube::HttpKube::with_url(&url, "bicraft.dev", "bi").unwrap();
        let ctl = Controller::new(sample(), Arc::new(kube), vec!["127.0.0.1/32".into()]);
        let mut ac = AuthConfig {
            tokens: vec![token_entry("admin", ADMIN), token_entry("agent", AGENT)],
            ..AuthConfig::default()
        };
        let admin = Grant::parse_text("token:admin=*").unwrap();
        ac.acl.grants = vec![admin.clone(), Grant::parse_text("token:agent=*").unwrap()];
        let auth = Arc::new(Authenticator::new(ac).unwrap());
        let admins = Acl { grants: vec![admin] };
        let upstream: Upstream = Arc::new(|_ws: &str| "127.0.0.1:1".to_string());
        let gw = Gateway::start(
            "127.0.0.1:0".parse().unwrap(),
            ctl,
            GatewayConfig::new(auth, admins, upstream),
        )
        .unwrap();
        for name in ["..", ".", "%2e%2e", "..%2Fsecrets", "a%2Fb", "Sales", "a_b"] {
            for (method, tail) in [("GET", ""), ("DELETE", ""), ("POST", "/wake")] {
                let path = format!("/api/v1/workspaces/{name}{tail}");
                let (s, b) = send(&gw, method, &path, Some(ADMIN), "", "");
                assert_eq!(s, 404, "{method} {path}: {b}");
            }
        }
        assert_eq!(asked.lock().unwrap().clone(), Vec::<String>::new());
        for path in ["/api/v1/workspaces", "/api/v1/workspaces/sales"] {
            let (s, b) = send(&gw, "GET", path, Some(AGENT), "", "");
            assert!(s == 500 && !b.contains("serviceaccount"), "{path}: {s} {b}");
            let (s, b) = send(&gw, "GET", path, Some(ADMIN), "", "");
            assert!(s == 500 && b.contains("serviceaccount"), "{path}: {s} {b}");
        }
        assert_eq!(asked.lock().unwrap().len(), 4);
    }

    /// A rollout: the pod answers from the old version, then the new one, then the old one again.
    #[test]
    fn a_pod_that_does_not_apply_roles_gets_no_reader_held_by_them() {
        let e = roles_env(vec![
            reader("token:other", json!(["West"]), None),
            json!({"subject": "token:viewer", "workspaces": "*", "access": "reader"}),
        ]);
        let seen = || e.pod.seen.lock().unwrap().len();
        for applies in [false, true, false] {
            e.pod.scope.store(applies, Ordering::SeqCst);
            for path in ["/w/sales/mcp", "/w/sales/view/api/state?v=x", "/w/sales/files/"] {
                let before = seen();
                let (s, b) = send(&e.gw, "GET", path, Some(OTHER), "", "");
                if applies {
                    assert_eq!((s, seen()), (200, before + 1), "{path}: {b}");
                } else {
                    assert_eq!((s, seen()), (503, before), "{path}: {b}");
                    assert!(b.contains("model roles") && !b.contains("West"), "{b}");
                }
            }
            // everyone else is served by either version
            for token in [AGENT, VIEWER] {
                assert_eq!(send(&e.gw, "GET", "/w/sales/mcp", Some(token), "", "").0, 200);
            }
        }
    }

    #[test]
    fn roles_that_cannot_be_told_whole_are_a_refusal_that_wakes_nothing() {
        let long: Vec<String> = (0..60).map(|i| format!("{i}{}", "r".repeat(200))).collect();
        let e = roles_env(vec![
            reader("token:other", json!(["Tenant"]), Some("t1")),
            reader("token:other", json!(["Tenant"]), Some("t2")),
            reader("token:viewer", json!(long), None),
        ]);
        for (token, why) in [(OTHER, "different custom data"), (VIEWER, "cannot be passed on")] {
            let (s, b) = send(&e.gw, "GET", "/w/sales/view/", Some(token), "", "");
            assert_eq!(s, 403, "{b}");
            assert!(b.contains(why) && !b.contains("t1") && !b.contains("rrr"), "{b}");
        }
        assert!(e.pod.seen.lock().unwrap().is_empty());
        assert!(!e.ctl.workspace("sales").unwrap().awake);
    }

    #[test]
    fn a_workspace_that_never_gets_ready_answers_503() {
        let e = env();
        e.kube
            .create(
                Resource::Workspace,
                &json!({"metadata": {"name": "slow"}, "spec": {}}),
            )
            .unwrap();
        e.ctl.reconcile_all(Instant::now(), 0).unwrap();
        let t = Instant::now();
        let (s, _) = send(&e.gw, "POST", "/w/slow/mcp", Some(ADMIN), "", "{}");
        assert_eq!(s, 503);
        assert!(t.elapsed() >= Duration::from_secs(4));
        // Stop on request.
        assert_eq!(
            send(&e.gw, "POST", "/api/v1/workspaces/slow/stop", Some(ADMIN), "", "").0,
            200
        );
        assert!(!e.ctl.workspace("slow").unwrap().awake);
        assert_eq!(
            e.kube.object(Resource::Deployment, "bws-slow").unwrap()["spec"]["replicas"],
            0
        );
    }

    #[test]
    fn large_bodies_stream_through() {
        let e = env();
        e.kube
            .create(
                Resource::Workspace,
                &json!({"metadata": {"name": "big"}, "spec": {}}),
            )
            .unwrap();
        e.ctl.reconcile_all(Instant::now(), 0).unwrap();
        e.pod.ready.store(true, Ordering::SeqCst);
        let body = "x".repeat(3 * 1024 * 1024);
        let (s, b) = send(&e.gw, "PUT", "/w/big/files/a.bin", Some(ADMIN), "", &body);
        assert_eq!(s, 200);
        let n: usize = b
            .trim_start_matches("echo ")
            .trim_end_matches(" bytes")
            .parse()
            .unwrap();
        assert!(n > body.len());
        assert!(e.gw.stop(Duration::from_secs(1)));
    }

    #[test]
    fn a_client_that_takes_an_answer_too_slowly_is_let_go() {
        // the client takes a little every 50 ms, well within the wait for one write; whether its
        // connection still holds the gateway at the end
        let held = |patience: Patience| {
            let e = env_at(|_, _| {}, |gc| gc.patience = patience);
            e.kube
                .create(
                    Resource::Workspace,
                    &json!({"metadata": {"name": "big"}, "spec": {}}),
                )
                .unwrap();
            e.ctl.reconcile_all(Instant::now(), 0).unwrap();
            e.pod.ready.store(true, Ordering::SeqCst);
            let mut s = TcpStream::connect(e.gw.addr()).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            write!(
                s,
                "GET /w/big/files/large.bin HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {ADMIN}\r\n\r\n"
            )
            .unwrap();
            let mut some = vec![0u8; 64 * 1024];
            assert!(s.read(&mut some).unwrap() > 0);
            let started = Instant::now();
            while e.gw.open_connections() > 0 && started.elapsed() < Duration::from_secs(4) {
                // (an error: the gateway let it go, and gives its place back a moment later)
                let _ = s.read(&mut some);
                thread::sleep(Duration::from_millis(50));
            }
            e.gw.open_connections() > 0
        };
        // (what fills the system's buffers counts as taken: the rate asked for is past it)
        let short = Patience {
            grace: Duration::from_millis(200),
            bytes_per_second: 1 << 30,
        };
        assert!(!held(short), "a slow reader holds the gateway");
        // a slow line within its time is served on
        assert!(held(Patience::default()));
    }

    #[test]
    fn paths() {
        assert_eq!(workspace_of("/w/sales/mcp"), Some(("sales", "mcp")));
        assert_eq!(workspace_of("/w/sales"), Some(("sales", "")));
        assert_eq!(workspace_of("/w/"), None);
        assert_eq!(workspace_of("/api"), None);
    }
}
