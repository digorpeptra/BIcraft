//! L5: the live viewer page and its loopback server (no engine dependency: `bicraft-cli serve`
//! serves the same page from the MCP HTTP endpoint, [`server_page`]). Serves an embedded web page
//! on localhost and pushes session
//! snapshots (docs/dev/viewer.md, "The viewer server") to it as they are published.
//!
//! The server is plain `std`: a loopback-only [`TcpListener`], one short-lived thread per
//! connection (capped), and a tiny HTTP/1.1 `GET`-only handler. Routes:
//!
//! - `GET /`: the embedded single-page viewer (`page.html`, compiled in).
//! - `GET /app/`: the browser build of the egui app (docs/dev/browser-app.md, "Serving", [`webui`]), with its files
//!   `/app/boot.js`, `/app/bicraft_web.js` and `/app/bicraft_web_bg.wasm` (gzip when accepted,
//!   revalidated by entity tag); 404 in a build without it.
//! - `GET /api/state`: the latest snapshot JSON (`null` before the first publish).
//! - `GET /api/events`: Server-Sent Events. Each publish sends `event: snapshot` whose data is
//!   `{"revision","seq","snapshot"}`; `snapshot` is omitted when the JSON exceeds 1 MiB (the page
//!   then fetches `/api/state`). Comment keepalives are sent every 15 s.
//! - `GET /api/contrast/<page>`: page `<page>` (0-based) of the latest snapshot drawn in high
//!   contrast by the renderer, with its hit map, for the page's high-contrast option
//!   (`contrast.rs`); its image is served at `/api/asset/<id>`. The query's `s` holds the
//!   reader's scroll positions the page is drawn from (#35, `contrast.rs` `scroll_of`).
//! - `GET /api/drawn/<page>`: the same in the page's own colours, for page.html's report-page
//!   tooltips (the tooltip page under the hovered point).
//! - `POST /api/open-in-desktop`: opens the session's saved file with the OS default application
//!   (Power BI Desktop), when the server was started with an opener ([`start_with`]). Only the
//!   path the front end set with [`ViewHandle::set_open_target`] is opened, never one from the
//!   request (which has no body). The request must carry the per-run random token embedded in the
//!   page (`X-Bicraft-Token`), and a browser's `Origin` / `Sec-Fetch-Site` must be this server's.
//! - `POST /api/interact`: a reader action (a slicer click, a data-point selection, a page change,
//!   a button), when the server was started with interactions ([`ViewOptions::interactions`]).
//!   The JSON body (at most 64 KiB, `Content-Type: application/json`) is handed to the front end,
//!   which owns the session ([`ViewHandle::next_interaction`]); its answer is the response, and the
//!   new state reaches the page as the next snapshot. Same protections as the open-in-Desktop
//!   route: the per-run token, `Origin` and `Sec-Fetch-Site`.
//! - `GET /api/download/<id>`: a file the front end made for the page (an export of a visual's
//!   data, a PDF of the report), offered with [`ViewHandle::offer_download`] in answer to an
//!   interaction. Same token and origin checks as the POST routes (the page fetches it with its
//!   token and saves it); `id` is random, each file is served for 10 minutes, at most 8 are kept.
//! - `GET /api/asset/<id>`: an image the snapshot references (report wallpaper, backgrounds, image
//!   visuals), published with [`ViewHandle::publish_with_assets`]. `id` is a content hash
//!   (16-64 lowercase hex digits), so responses are cached as immutable. Only PNG, JPEG, GIF, WebP
//!   and SVG are served, each with its canonical `Content-Type`, `nosniff`, a sandboxing CSP (an
//!   SVG opened directly runs no script) and `Cross-Origin-Resource-Policy: same-origin` (other
//!   sites cannot embed them). Assets are capped per file, in number and in total.
//!
//! - `GET /api/font/<languages>/<characters>`: fonts with the glyphs of characters the browser app's
//!   bundled faces lack, made from the fonts of this computer ([`ViewOptions::faces`],
//!   `bicraft_render::face_server`). The request names characters and languages, never a file.
//!
//! Every request must carry a localhost `Host` header (DNS-rebinding protection). Hostile clients
//! are bounded by request size, header count, deadlines, write timeouts and connection caps.
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use std::collections::HashMap;
use std::io::{self, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

// The HTTP plumbing is shared with the MCP HTTP endpoint (`bicraft-http`).
#[cfg(test)]
use bicraft_http::head_end;
use bicraft_http::{
    COMMON_HEADERS, Connections, Handler, Limits, ReadError, Slot, Status, finish, host_allowed,
    random_token, respond_status, same_token, write_response,
};
use bicraft_render::face_server::FaceServer;
use serde_json::{Value, json};

mod contrast;
pub mod control;
pub mod first;
pub mod webui;

/// The embedded viewer page.
const PAGE: &str = include_str!("page.html");
/// The page's slot for the open-in-Desktop token (empty: no button).
const TOKEN_SLOT: &str = r#"<meta name="bicraft-open-token" content="">"#;
/// The header carrying the token.
pub const TOKEN_HEADER: &str = "X-Bicraft-Token";
/// The open-in-Desktop route.
pub const OPEN_ROUTE: &str = "/api/open-in-desktop";
/// The interaction route.
pub const INTERACT_ROUTE: &str = "/api/interact";
/// The page's slot for the interaction token (empty: the page is read-only).
const INTERACT_SLOT: &str = r#"<meta name="bicraft-interact-token" content="">"#;
/// Largest interaction body.
pub const MAX_BODY_BYTES: usize = 64 * 1024;

/// The page's slot for the private view id of server mode (empty: `bicraft-cli view`).
const VIEW_ID_SLOT: &str = r#"<meta name="bicraft-view-id" content="">"#;
/// The page's slot for server mode's download link (empty: no link).
const DOWNLOAD_SLOT: &str = r#"<meta name="bicraft-download" content="">"#;

/// The page as `bicraft-cli serve` serves it under `/w/<id>/view/` (docs/dev/web-deployment.md, "The pages on a server"):
/// the interaction token (`None`: read-only page), the page's private view id, and a download
/// link of the saved file instead of the "Open in Power BI Desktop" button. Both values must be
/// 32 lowercase hex digits ([`random_token`]); anything else leaves its slot empty.
pub fn server_page(interact_token: Option<&str>, view_id: &str) -> String {
    let hex = |t: &str| {
        t.len() == 32
            && t.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    let mut page = PAGE.to_string();
    if let Some(t) = interact_token.filter(|t| hex(t)) {
        page = page.replacen(
            INTERACT_SLOT,
            &format!(r#"<meta name="bicraft-interact-token" content="{t}">"#),
            1,
        );
    }
    if hex(view_id) {
        page = page.replacen(
            VIEW_ID_SLOT,
            &format!(r#"<meta name="bicraft-view-id" content="{view_id}">"#),
            1,
        );
    }
    page.replacen(DOWNLOAD_SLOT, r#"<meta name="bicraft-download" content="1">"#, 1)
}

/// Page `html` ([`server_page`], [`webui::app_page`]) of a server, told the language tag it opens in, and
/// whether its address asks for it (`given`: before what the reader chose on an earlier visit). A tag with
/// anything but letters, digits and hyphens leaves the page as it is.
pub fn with_language(html: &str, tag: &str, given: bool) -> String {
    if tag.is_empty() || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return html.to_string();
    }
    html.replacen(
        r#"<meta name="bicraft-language" content="">"#,
        &format!(r#"<meta name="bicraft-language" content="{tag}">"#),
        1,
    )
    .replacen(
        r#"<meta name="bicraft-language-given" content="">"#,
        &format!(
            r#"<meta name="bicraft-language-given" content="{}">"#,
            u8::from(given)
        ),
        1,
    )
}

/// The route of a page drawn in high contrast, relative to the viewer (`bicraft-cli serve` answers
/// it under `/w/<id>/view/` too); the page index follows.
pub const CONTRAST_ROUTE: &str = contrast::ROUTE;

/// The route of a page drawn in its own colours (report-page tooltips), relative to the viewer
/// (`bicraft-cli serve` answers it under `/w/<id>/view/` too); the page index follows, read as
/// [`contrast_page`] reads it.
pub const DRAWN_ROUTE: &str = contrast::DRAWN_ROUTE;

/// The page index of a high-contrast route's tail (`rest` after [`CONTRAST_ROUTE`]): a 0-based
/// decimal within the viewer's bound, else `None`.
pub fn contrast_page(rest: &str) -> Option<usize> {
    contrast::page_index(rest)
}

/// Page `page` of `snapshot` drawn by the renderer in high contrast (`high_contrast`, the
/// palette of `report.render {high_contrast}`) or in its own colours, with its hit map: the JSON
/// answer of [`CONTRAST_ROUTE`] (`{seq, page, asset, width, height, hits}`) and the PNG to serve
/// at `api/asset/<asset>`. `seq` must differ between drawings of one run, so asset ids do.
/// `scroll` is the query's `s`: the reader's scroll positions the page is drawn from (#35):
/// entries `<visual>.<first>` or `<visual>.<first>.<across>` joined by `-`, `<visual>` the
/// visual's index in the page's `visuals`, checked as hostile input. `Err` holds the status and message when there is nothing to draw or
/// `scroll` is malformed (400).
pub fn draw_page(
    snapshot: &Value,
    assets: &HashMap<String, Arc<[u8]>>,
    seq: u64,
    page: usize,
    high_contrast: bool,
    scroll: Option<&str>,
) -> Result<(Value, Vec<u8>), (Status, String)> {
    contrast::draw(snapshot, assets, seq, page, high_contrast, scroll)
}

/// Page `page` of `snapshot` drawn small, `width` pixels wide at most, as a PNG: the picture of a report in a
/// list. `None` when it cannot be drawn.
pub fn page_picture(
    snapshot: &Value,
    assets: &HashMap<String, Arc<[u8]>>,
    page: usize,
    width: u32,
) -> Option<Vec<u8>> {
    contrast::picture(snapshot, assets, page, width)
}

/// The page's `Content-Security-Policy` (also in server mode).
pub const PAGE_CONTENT_SECURITY_POLICY: &str = PAGE_CSP;
/// The headers of an asset response: inert as a document, same-origin only.
pub const ASSET_CONTENT_SECURITY_POLICY: &str = ASSET_CSP;
/// The `Cache-Control` of an asset (content-addressed, immutable) of a server's viewer: for the
/// browser that asked, not for a proxy its answer passes through.
pub const ASSET_CACHE_CONTROL: &str = "private, max-age=31536000, immutable";

/// Answers `body`, compressed when the client takes it: a snapshot is some hundreds of kilobytes of JSON, a
/// second of a phone's network. Not kept by the browser nor on the way.
pub fn write_squeezed(stream: &mut impl Write, head: &bicraft_http::Head, content_type: &str, body: &[u8]) {
    let mut headers = vec![("Cache-Control", "no-store"), ("Vary", "Accept-Encoding")];
    let small = (body.len() > 1400 && webui::accepts_gzip(head.header("accept-encoding")))
        .then(|| {
            // (the fast level: the server's time is the reader's too)
            let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            gz.write_all(body).ok()?;
            gz.finish().ok()
        })
        .flatten();
    if small.is_some() {
        headers.push(("Content-Encoding", "gzip"));
    }
    let sent = small.as_deref().unwrap_or(body);
    let _ = bicraft_http::write_response(stream, Status::Ok, content_type, &headers, sent);
}

/// The route of the fonts made for characters the browser app lacks, relative to the viewer
/// (`bicraft-cli serve` answers it under `/w/<id>/view/` too).
pub const FONT_ROUTE: &str = bicraft_render::face_server::ROUTE;
/// The `Content-Type` and headers of its answers: data for the app, not a document or a font a
/// page could load.
pub const FONT_MIME: &str = "application/octet-stream";
pub const FONT_HEADERS: [(&str, &str); 3] = [
    ("Cache-Control", "no-store"),
    ("Content-Security-Policy", ASSET_CSP),
    ("Cross-Origin-Resource-Policy", "same-origin"),
];

/// The answer to [`FONT_ROUTE`]'s tail `rest`: 400 when it is malformed, 404 without `faces`.
pub fn font_answer(faces: Option<&FaceServer>, rest: &str) -> (Status, Arc<Vec<u8>>) {
    let Some(faces) = faces else {
        return (Status::NotFound, Arc::default());
    };
    match faces.answer(rest) {
        Some(bytes) => (Status::Ok, bytes),
        None => (Status::BadRequest, Arc::default()),
    }
}

/// The served `Content-Type` of an accepted image type; `None` for anything else.
pub fn asset_mime(mime: &str) -> Option<&'static str> {
    canonical_mime(mime)
}

/// The SSE `event: snapshot` message (`snapshot` inline when at most 1 MiB; `None`: never
/// inline, the page then fetches the state itself).
pub fn snapshot_event(snapshot: Option<&str>, revision: u64, seq: u64) -> Vec<u8> {
    match snapshot {
        Some(json) => event_message(json, revision, seq),
        None => format!("event: snapshot\nid: {seq}\ndata: {{\"revision\":{revision},\"seq\":{seq}}}\n\n")
            .into_bytes(),
    }
}

/// [`snapshot_event`] for a page that shows one of several documents: `behind` names the views of the
/// others that have something new to read (a page holds one stream, the shown document's). `at` tells this state
/// of the view from the others, for a page that has no stream and looks now and then whether there is something
/// new (docs/dev/browser-app.md, "Several windows side by side"); `None`: there is, or may be.
pub fn snapshot_event_with(behind: &[String], at: Option<&str>, revision: u64, seq: u64) -> Vec<u8> {
    let mut data = serde_json::json!({"revision": revision, "seq": seq, "at": at});
    if !behind.is_empty() {
        data["behind"] = serde_json::json!(behind);
    }
    format!("event: snapshot\nid: {seq}\ndata: {data}\n\n").into_bytes()
}

/// How long a request waits for the front end's answer.
const INTERACT_TIMEOUT: Duration = Duration::from_secs(30);
/// Interactions queued for the front end at most (others get 503).
const MAX_QUEUED: usize = 16;
/// Minimum time between two launches (a double click opens one Desktop).
const OPEN_COOLDOWN: Duration = Duration::from_secs(3);

/// Opens a file with the OS default application (`bicraft_engine::open_with_default_app` in
/// the CLI; a recorder in tests).
pub type Opener = Arc<dyn Fn(&Path) -> Result<(), String> + Send + Sync>;

/// Options of [`start_with`].
#[derive(Default, Clone)]
pub struct ViewOptions {
    /// Enables `POST /api/open-in-desktop` and the page's "Open in Power BI Desktop" button.
    pub opener: Option<Opener>,
    /// Enables `POST /api/interact` (the page becomes a report reader: slicers, cross-filtering,
    /// navigation); the front end answers with [`ViewHandle::next_interaction`].
    pub interactions: bool,
    /// Enables the UI control channel's relay to the browser app (`/api/control`, [`control`]):
    /// an agent with [`ViewHandle::control_token`] drives the app page.
    pub control: bool,
    /// Answers `GET /api/font/…` from these fonts (else 404).
    pub faces: Option<Arc<FaceServer>>,
    /// The HTML page is the viewer (`--ui html`), not the browser app: `/` serves it, and
    /// [`ViewHandle::page_url`] names it.
    pub html: bool,
}

/// A reader action posted by the page, waiting for the front end's answer.
pub struct Interaction {
    /// The request body (a JSON object: `{action, …}`).
    pub action: Value,
    reply: std::sync::mpsc::SyncSender<Result<Value, String>>,
}

impl Interaction {
    /// Answers the page: `Ok` is sent as `{ok: true, result}` (200), `Err` as `{ok: false,
    /// error}` (400). Publish the new snapshot before answering, so the page's next state is
    /// already on its way.
    pub fn respond(self, result: Result<Value, String>) {
        let _ = self.reply.try_send(result);
    }
}

/// The interaction queue between connection threads and the front end.
struct InteractQueue {
    tx: std::sync::mpsc::SyncSender<Interaction>,
    rx: Mutex<std::sync::mpsc::Receiver<Interaction>>,
    /// Raised as an interaction is queued ([`ViewHandle::asked`]).
    asked: Arc<std::sync::atomic::AtomicBool>,
}

/// The open-in-Desktop action: its token, opener and current target.
struct OpenAction {
    token: String,
    opener: Opener,
    /// The session's saved file, and whether the session has edits that are not in it.
    target: Mutex<(Option<PathBuf>, bool)>,
    /// Last successful launch (cooldown).
    last: Mutex<Option<Instant>>,
}

/// Concurrent connections (all kinds, SSE included).
const MAX_CONNECTIONS: usize = 64;
/// Concurrent SSE subscribers (kept below `MAX_CONNECTIONS` so plain requests still get through).
const MAX_SUBSCRIBERS: usize = 32;
/// Whole-request deadline (slow-loris protection): the head's ([`Limits::default`]: 8 KiB, 64
/// headers, 2 KiB targets, 5 s) and the body's.
const REQUEST_DEADLINE: Duration = Duration::from_secs(5);
/// The request headers the viewer reads: each may appear once.
const UNIQUE_HEADERS: &[&str] = &[
    "host",
    "if-none-match",
    "origin",
    TOKEN_HEADER,
    "sec-fetch-site",
    "content-length",
    "content-type",
    "accept-encoding",
    "authorization",
];
/// A client that does not drain its socket within this time is dropped.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const KEEPALIVE: Duration = Duration::from_secs(15);
/// How often a stream with nothing to send looks whether its page is still there.
const STREAM_LOOK: Duration = Duration::from_secs(1);
/// Snapshots up to this size are sent inline in the SSE event.
const INLINE_LIMIT: usize = 1024 * 1024;
/// Largest asset served, and the total kept for one snapshot; assets past either cap are dropped.
pub const MAX_ASSET_BYTES: usize = 16 << 20;
pub const MAX_ASSETS_TOTAL_BYTES: usize = 128 << 20;
/// Most assets kept for one snapshot.
pub const MAX_ASSETS: usize = 1024;
/// The download route's prefix ([`ViewHandle::offer_download`]).
pub const DOWNLOAD_ROUTE: &str = "/api/download/";
/// Largest file offered for download.
pub const MAX_DOWNLOAD_BYTES: usize = 64 << 20;
/// Files offered for download at most (the oldest goes first).
const MAX_DOWNLOADS: usize = 8;
/// How long a file stays offered.
const DOWNLOAD_TTL: Duration = Duration::from_secs(600);

/// A file offered at `/api/download/<id>`.
struct Download {
    id: String,
    /// The name the browser saves it under (ASCII letters, digits, space, `.`, `_`, `-`).
    name: String,
    mime: &'static str,
    bytes: Arc<[u8]>,
    at: Instant,
}

/// The latest published snapshot, serialized once.
struct Latest {
    json: Arc<str>,
    revision: u64,
    /// Publish counter (0 = nothing published yet).
    seq: u64,
}

/// An image served at `/api/asset/<id>` (see [`ViewHandle::publish_with_assets`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    /// Content hash: 16 to 64 lowercase hex digits.
    pub id: String,
    /// `image/png`, `image/jpeg`, `image/gif`, `image/webp`, `image/bmp` or `image/svg+xml`.
    pub mime: String,
    pub bytes: Arc<[u8]>,
}

/// Assets by id, swapped as a whole on publish.
type Assets = Arc<HashMap<String, (&'static str, Arc<[u8]>)>>;

struct Shared {
    /// The page as served (with the token when the open action or interactions are enabled).
    page: Arc<str>,
    /// The browser app's page (`/app/`, docs/dev/browser-app.md, "Serving"), with the same tokens.
    app_page: Arc<str>,
    /// `/` serves the HTML page, not a redirect to the app ([`ViewOptions::html`]).
    html: bool,
    /// Somebody opened the HTML page of a viewer that opens the app (`?ui=html`).
    html_opened: AtomicBool,
    /// The same, until the publisher was told ([`ViewHandle::html_just_opened`]).
    html_news: AtomicBool,
    open: Option<OpenAction>,
    /// The per-run token of the POST routes (`None`: neither is enabled).
    token: Option<String>,
    interact: Option<InteractQueue>,
    /// The control channel's relay (`ViewOptions::control`).
    control: Option<control::Relay>,
    latest: Mutex<Latest>,
    assets: Mutex<Assets>,
    downloads: Mutex<Vec<Download>>,
    /// The high-contrast pages drawn lately (`GET /api/contrast/<page>`).
    contrast: Mutex<Vec<contrast::Drawn>>,
    faces: Option<Arc<FaceServer>>,
    changed: Condvar,
    stop: AtomicBool,
    connections: Arc<Connections>,
    subscribers: AtomicUsize,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Latest> {
        self.latest.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn assets(&self) -> Assets {
        Arc::clone(&self.assets.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }
}

/// A running viewer. Dropping it stops the server.
pub struct ViewHandle {
    addr: SocketAddr,
    shared: Arc<Shared>,
    accept: Option<JoinHandle<()>>,
}

impl ViewHandle {
    /// Address the server listens on (port 0 at start = OS-chosen).
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The viewer's origin, the root of its routes.
    pub fn url(&self) -> String {
        format!("http://{}/", self.addr)
    }

    /// The URL to open in a browser: the app's (`/app/`), or the HTML page's with
    /// [`ViewOptions::html`] and in a build without the app.
    pub fn page_url(&self) -> String {
        let app = webui::opens_app(self.shared.html, None);
        format!("{}{}", self.url(), if app { "app/" } else { "" })
    }

    /// Whether somebody looks at the HTML page, or may: it is sent the pictures of what it does not draw itself,
    /// which the app never asks for.
    pub fn shows_html(&self) -> bool {
        !webui::opens_app(self.shared.html, None) || self.shared.html_opened.load(Ordering::SeqCst)
    }

    /// Whether the HTML page was opened for the first time since the last call, on a viewer that opens the app: what
    /// was published has no pictures for it yet.
    pub fn html_just_opened(&self) -> bool {
        self.shared.html_news.swap(false, Ordering::SeqCst)
    }

    /// Publishes a new snapshot; connected pages update immediately.
    ///
    /// Never blocks on clients: subscribers pick up the latest snapshot on their own threads, and
    /// intermediate snapshots are skipped for clients that fall behind.
    pub fn publish(&self, snapshot: Value) {
        let Ok(json) = serde_json::to_string(&snapshot) else {
            return;
        };
        let json: Arc<str> = Arc::from(json);
        let old = {
            let mut latest = self.shared.lock();
            latest.seq = latest.seq.saturating_add(1);
            latest.revision = snapshot
                .get("revision")
                .and_then(Value::as_u64)
                .unwrap_or(latest.seq);
            std::mem::replace(&mut latest.json, json)
        };
        self.shared.changed.notify_all();
        drop(old);
    }

    /// Replaces the served assets, then publishes `snapshot`, so a page never sees a snapshot
    /// whose images are not served yet. Returns how many assets were accepted: invalid ids,
    /// unsupported types, duplicates and assets past [`MAX_ASSET_BYTES`], [`MAX_ASSETS`] or
    /// [`MAX_ASSETS_TOTAL_BYTES`] are dropped.
    pub fn publish_with_assets(&self, snapshot: Value, assets: impl IntoIterator<Item = Asset>) -> usize {
        let accepted = self.publish_assets(assets);
        self.publish(snapshot);
        accepted
    }

    /// Sets the file `POST /api/open-in-desktop` opens: the session's saved file (`None`: nothing
    /// to open), and whether the session has edits that are not in it. Call it on every publish.
    /// No effect when the server has no opener.
    pub fn set_open_target(&self, path: Option<PathBuf>, unsaved: bool) {
        if let Some(open) = &self.shared.open {
            *open.target.lock().unwrap_or_else(|e| e.into_inner()) = (path, unsaved);
        }
    }

    /// The per-run token `POST /api/open-in-desktop` requires (also embedded in the page);
    /// `None` when the server has no opener.
    pub fn open_token(&self) -> Option<&str> {
        self.shared.open.as_ref().map(|o| o.token.as_str())
    }

    /// The next reader action posted by the page, waiting at most `timeout`; `None` when there
    /// is none (or interactions are disabled). Answer it with [`Interaction::respond`].
    pub fn next_interaction(&self, timeout: Duration) -> Option<Interaction> {
        let q = self.shared.interact.as_ref()?;
        let rx = q.rx.lock().unwrap_or_else(|e| e.into_inner());
        if timeout.is_zero() {
            rx.try_recv().ok()
        } else {
            rx.recv_timeout(timeout).ok()
        }
    }

    /// The flag raised when the page asks for something ([`ViewHandle::next_interaction`]): the front end that
    /// computes meanwhile what nobody waits for lowers it, stops when it is raised and answers first.
    pub fn asked(&self) -> Arc<std::sync::atomic::AtomicBool> {
        let queue = self.shared.interact.as_ref();
        queue.map_or_else(Arc::default, |q| Arc::clone(&q.asked))
    }

    /// The per-run token `POST /api/interact` requires (also embedded in the page); `None` when
    /// interactions are disabled.
    pub fn interact_token(&self) -> Option<&str> {
        self.shared.interact.as_ref().and(self.shared.token.as_deref())
    }

    /// The token an agent sends to `POST /api/control` (`Authorization: Bearer`); `None` when
    /// the control channel is off. Never put it in a page or a log.
    pub fn control_token(&self) -> Option<&str> {
        self.shared.control.as_ref().map(|c| c.token.as_str())
    }

    /// App pages connected to the control channel now.
    pub fn control_pages(&self) -> usize {
        self.shared.control.as_ref().map_or(0, control::Relay::pages)
    }

    /// Whether `POST /api/interact` is enabled.
    pub fn interactions_enabled(&self) -> bool {
        self.shared.interact.is_some()
    }

    /// Offers `bytes` to the page as file `name` (a type [`download_mime`] names), and returns the
    /// URL the page fetches it from (`api/download/<id>`, relative to the page). `None` when
    /// interactions are disabled, the type is not one of those, or the file is larger than
    /// [`MAX_DOWNLOAD_BYTES`].
    pub fn offer_download(&self, name: &str, bytes: Vec<u8>) -> Option<String> {
        self.shared.interact.as_ref()?;
        let ext = Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)?;
        let mime = download_mime(&ext)?;
        if bytes.len() > MAX_DOWNLOAD_BYTES {
            return None;
        }
        let id = random_token();
        let mut list = self.shared.downloads.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        list.retain(|d| now.saturating_duration_since(d.at) < DOWNLOAD_TTL);
        while list.len() >= MAX_DOWNLOADS {
            list.remove(0);
        }
        list.push(Download {
            id: id.clone(),
            name: download_name(name, &ext),
            mime,
            bytes: Arc::from(bytes),
            at: now,
        });
        Some(format!("{}{id}", DOWNLOAD_ROUTE.trim_start_matches('/')))
    }

    /// Replaces the served assets (the previous set is dropped); see
    /// [`ViewHandle::publish_with_assets`].
    pub fn publish_assets(&self, assets: impl IntoIterator<Item = Asset>) -> usize {
        let mut map = HashMap::new();
        let mut total = 0usize;
        for a in assets {
            if map.len() >= MAX_ASSETS {
                break;
            }
            let Some(mime) = canonical_mime(&a.mime) else {
                continue;
            };
            if !valid_asset_id(&a.id) || a.bytes.len() > MAX_ASSET_BYTES || map.contains_key(&a.id) {
                continue;
            }
            let Some(next) = total
                .checked_add(a.bytes.len())
                .filter(|t| *t <= MAX_ASSETS_TOTAL_BYTES)
            else {
                continue;
            };
            total = next;
            map.insert(a.id, (mime, a.bytes));
        }
        let accepted = map.len();
        let old = {
            let mut guard = self.shared.assets.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::replace(&mut *guard, Arc::new(map))
        };
        drop(old);
        accepted
    }
}

/// The `Content-Type` of a file offered for download, by its extension: an export's PDF, CSV,
/// XLSX or PNG, a model documentation's HTML or Markdown, a converted PBIX, PBIT or project ZIP.
/// Every one is served as an attachment under a sandboxing `Content-Security-Policy`.
pub fn download_mime(ext: &str) -> Option<&'static str> {
    match ext {
        "pdf" => Some("application/pdf"),
        "csv" => Some("text/csv; charset=utf-8"),
        "xlsx" => Some("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
        "png" => Some("image/png"),
        "html" => Some("text/html; charset=utf-8"),
        "md" => Some("text/markdown; charset=utf-8"),
        "pbix" | "pbit" => Some("application/octet-stream"),
        "zip" => Some("application/zip"),
        _ => None,
    }
}

/// A file name safe in a `Content-Disposition` header: ASCII letters, digits, space, `.`, `_`
/// and `-` kept, anything else `_`, at most 100 characters, ending in `.ext`.
pub fn download_name(name: &str, ext: &str) -> String {
    let stem = Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("export");
    let mut s: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .take(100)
        .collect();
    let t = s.trim_matches(|c: char| c == ' ' || c == '.').to_string();
    s = if t.is_empty() {
        "export".into()
    } else {
        bicraft_env::files::no_device(t)
    };
    format!("{s}.{ext}")
}

/// `GET /api/download/<id>`: a file offered with [`ViewHandle::offer_download`]. Checks, in
/// order: interactions are enabled (404), the request comes from this server's page (403), the id
/// is well formed (400) and offered (404).
fn serve_download(stream: &mut TcpStream, shared: &Shared, request: &Request) {
    let (Some(_), Some(token)) = (&shared.interact, &shared.token) else {
        respond_status(stream, Status::NotFound, &[]);
        return;
    };
    if same_origin(request, token).is_err() {
        respond_status(stream, Status::Forbidden, &[]);
        return;
    }
    let id = request.path.strip_prefix(DOWNLOAD_ROUTE).unwrap_or_default();
    if id.len() != 32
        || !id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        respond_status(stream, Status::BadRequest, &[]);
        return;
    }
    let found = {
        let list = shared.downloads.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        list.iter()
            .find(|d| same_token(&d.id, id) && now.saturating_duration_since(d.at) < DOWNLOAD_TTL)
            .map(|d| (d.name.clone(), d.mime, Arc::clone(&d.bytes)))
    };
    let Some((name, mime, bytes)) = found else {
        respond_status(stream, Status::NotFound, &[("Cache-Control", "no-store")]);
        return;
    };
    let disposition = format!("attachment; filename=\"{name}\"");
    let _ = write_response(
        stream,
        Status::Ok,
        mime,
        &[
            ("Cache-Control", "no-store"),
            ("Content-Disposition", disposition.as_str()),
            ("Content-Security-Policy", "default-src 'none'; sandbox"),
            ("Cross-Origin-Resource-Policy", "same-origin"),
        ],
        &bytes,
    );
}

/// Asset ids are content hashes: 16 to 64 lowercase hex digits, nothing else.
pub fn valid_asset_id(id: &str) -> bool {
    (16..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The served `Content-Type` of an accepted image type; `None` for anything else.
fn canonical_mime(mime: &str) -> Option<&'static str> {
    const TYPES: [&str; 6] = [
        "image/png",
        "image/jpeg",
        "image/gif",
        "image/webp",
        "image/bmp",
        "image/svg+xml",
    ];
    let mime = mime.trim();
    TYPES.into_iter().find(|t| t.eq_ignore_ascii_case(mime))
}

impl Drop for ViewHandle {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        {
            // Taking the lock orders the stop flag with subscribers that are about to wait.
            let _guard = self.shared.lock();
            self.shared.changed.notify_all();
        }
        if let Some(c) = &self.shared.control {
            c.wake();
        }
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
    }
}

/// Starts the viewer on `addr` (use 127.0.0.1 only; port 0 picks a free port).
///
/// Non-loopback addresses are refused with [`io::ErrorKind::InvalidInput`].
pub fn start(addr: SocketAddr) -> io::Result<ViewHandle> {
    start_with(addr, ViewOptions::default())
}

/// [`start`] with options: `opener` enables the "Open in Power BI Desktop" button.
pub fn start_with(addr: SocketAddr, options: ViewOptions) -> io::Result<ViewHandle> {
    let token = (options.opener.is_some() || options.interactions || options.control).then(random_token);
    let open = options
        .opener
        .zip(token.clone())
        .map(|(opener, token)| OpenAction {
            token,
            opener,
            target: Mutex::new((None, false)),
            last: Mutex::new(None),
        });
    let mut page = PAGE.to_string();
    if let Some(o) = &open {
        page = page.replacen(
            TOKEN_SLOT,
            &format!(r#"<meta name="bicraft-open-token" content="{}">"#, o.token),
            1,
        );
    }
    let interact = match (&token, options.interactions) {
        (Some(t), true) => {
            page = page.replacen(
                INTERACT_SLOT,
                &format!(r#"<meta name="bicraft-interact-token" content="{t}">"#),
                1,
            );
            let (tx, rx) = std::sync::mpsc::sync_channel(MAX_QUEUED);
            Some(InteractQueue {
                tx,
                rx: Mutex::new(rx),
                asked: Arc::default(),
            })
        }
        _ => None,
    };
    let mut app_page = webui::app_page(
        interact.as_ref().and(token.as_deref()),
        open.as_ref().map(|o| o.token.as_str()),
        None,
    );
    let relay = match (&token, options.control) {
        (Some(t), true) => {
            app_page = webui::with_control(&app_page, t);
            Some(control::Relay::new(random_token()))
        }
        _ => None,
    };
    let app_page: Arc<str> = Arc::from(app_page);
    let page: Arc<str> = Arc::from(page);
    if !addr.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("the viewer only listens on loopback addresses, not {}", addr.ip()),
        ));
    }
    let listener = TcpListener::bind(addr)?;
    listener.set_nonblocking(true)?;
    let addr = listener.local_addr()?;
    let shared = Arc::new(Shared {
        page,
        app_page,
        html: options.html,
        html_opened: AtomicBool::new(false),
        html_news: AtomicBool::new(false),
        open,
        token,
        interact,
        control: relay,
        latest: Mutex::new(Latest {
            json: Arc::from("null"),
            revision: 0,
            seq: 0,
        }),
        assets: Mutex::new(Arc::new(HashMap::new())),
        downloads: Mutex::new(Vec::new()),
        contrast: Mutex::new(Vec::new()),
        faces: options.faces,
        changed: Condvar::new(),
        stop: AtomicBool::new(false),
        connections: Connections::new(MAX_CONNECTIONS, None),
        subscribers: AtomicUsize::new(0),
    });
    let accept_shared = Arc::clone(&shared);
    let accept = thread::Builder::new()
        .name("bicraft-view".into())
        .spawn(move || {
            let conn_shared = Arc::clone(&accept_shared);
            let handler: Handler = Arc::new(move |stream, _peer| handle_connection(stream, &conn_shared));
            bicraft_http::accept_loop(
                listener,
                &accept_shared.stop,
                &accept_shared.connections,
                "bicraft-view-conn",
                &handler,
            );
        })?;
    Ok(ViewHandle {
        addr,
        shared,
        accept: Some(accept),
    })
}

// ---------------------------------------------------------------------------------------------
// Connection handling (accept loop, caps and HTTP plumbing: `bicraft-http`)

fn handle_connection(mut stream: TcpStream, shared: &Shared) {
    if stream.set_write_timeout(Some(WRITE_TIMEOUT)).is_err() {
        return;
    }
    let (request, rest) = match read_request(&mut stream) {
        Ok(request) => request,
        Err(ReadError::Close) => return,
        Err(ReadError::Respond(status)) => {
            respond_status(&mut stream, status, &[]);
            finish(stream);
            return;
        }
    };
    if !request.host.as_deref().is_some_and(host_allowed) {
        let status = if request.host.is_none() {
            Status::BadRequest
        } else {
            Status::Forbidden
        };
        respond_status(&mut stream, status, &[]);
        finish(stream);
        return;
    }
    if request.path == OPEN_ROUTE {
        if request.method == "POST" {
            open_in_desktop(&mut stream, shared, &request);
        } else {
            respond_status(&mut stream, Status::MethodNotAllowed, &[("Allow", "POST")]);
        }
        finish(stream);
        return;
    }
    if [control::ROUTE, control::EVENTS_ROUTE, control::REPLY_ROUTE].contains(&request.path.as_str()) {
        control_route(&mut stream, shared, &request, rest);
        if request.path == control::EVENTS_ROUTE {
            let _ = stream.shutdown(Shutdown::Both);
            return;
        }
        finish(stream);
        return;
    }
    if request.path == INTERACT_ROUTE {
        if request.method == "POST" {
            interact(&mut stream, shared, &request, rest);
        } else {
            respond_status(&mut stream, Status::MethodNotAllowed, &[("Allow", "POST")]);
        }
        finish(stream);
        return;
    }
    if request.method != "GET" {
        respond_status(&mut stream, Status::MethodNotAllowed, &[("Allow", "GET")]);
        finish(stream);
        return;
    }
    match request.path.as_str() {
        "/" | "/index.html" if webui::opens_app(shared.html, request.ui.as_deref()) => {
            webui::write_to_app(&mut stream, "/app/");
        }
        "/" | "/index.html" => {
            if webui::opens_app(shared.html, None) && !shared.html_opened.swap(true, Ordering::SeqCst) {
                shared.html_news.store(true, Ordering::SeqCst);
            }
            let _ = write_response(
                &mut stream,
                Status::Ok,
                "text/html; charset=utf-8",
                &[
                    ("Cache-Control", "no-store"),
                    ("Content-Security-Policy", PAGE_CSP),
                ],
                shared.page.as_bytes(),
            );
        }
        "/app" => {
            respond_status(&mut stream, Status::PermanentRedirect, &[("Location", "/app/")]);
        }
        "/app/" | "/app/index.html" => {
            let _ = if webui::available() {
                webui::write_page(&mut stream, &shared.app_page)
            } else {
                webui::write_not_bundled(&mut stream)
            };
        }
        path if path.starts_with("/app/") => {
            let name = path.trim_start_matches("/app/");
            match webui::file(
                name,
                request.accept_encoding.as_deref(),
                request.if_none_match.as_deref(),
                None,
            ) {
                Some(f) => {
                    let _ = f.write(&mut stream);
                }
                None if !webui::available() => {
                    let _ = webui::write_not_bundled(&mut stream);
                }
                None => respond_status(&mut stream, Status::NotFound, &[]),
            }
        }
        "/api/state" => {
            let json = Arc::clone(&shared.lock().json);
            let _ = write_response(
                &mut stream,
                Status::Ok,
                "application/json; charset=utf-8",
                &[("Cache-Control", "no-store")],
                json.as_bytes(),
            );
        }
        path if path.starts_with("/api/asset/") => {
            serve_asset(&mut stream, shared, path, request.if_none_match.as_deref());
        }
        path if path.starts_with(FONT_ROUTE) => {
            let (status, body) = font_answer(shared.faces.as_deref(), path.trim_start_matches(FONT_ROUTE));
            let _ = write_response(&mut stream, status, FONT_MIME, &FONT_HEADERS, &body);
        }
        path if path.starts_with(DOWNLOAD_ROUTE) => serve_download(&mut stream, shared, &request),
        path if path.starts_with(contrast::ROUTE) => {
            contrast::serve(
                &mut stream,
                shared,
                path.trim_start_matches(contrast::ROUTE),
                true,
                request.scroll.as_deref(),
            );
        }
        path if path.starts_with(contrast::DRAWN_ROUTE) => {
            contrast::serve(
                &mut stream,
                shared,
                path.trim_start_matches(contrast::DRAWN_ROUTE),
                false,
                request.scroll.as_deref(),
            );
        }
        "/api/events" => {
            serve_events(&mut stream, shared);
            // The stream is open-ended; no lingering drain.
            let _ = stream.shutdown(Shutdown::Both);
            return;
        }
        _ => respond_status(&mut stream, Status::NotFound, &[]),
    }
    finish(stream);
}

const PAGE_CSP: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; \
                        img-src data: 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; \
                        frame-ancestors 'none'";

/// Asset responses: inert when opened as a document (an SVG runs no script and loads nothing).
const ASSET_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; sandbox";
const ASSET_CACHE: &str = "public, max-age=31536000, immutable";

fn serve_asset(stream: &mut TcpStream, shared: &Shared, path: &str, if_none_match: Option<&str>) {
    let id = path.strip_prefix("/api/asset/").unwrap_or_default();
    if !valid_asset_id(id) {
        respond_status(stream, Status::BadRequest, &[]);
        return;
    }
    let assets = shared.assets();
    // a high-contrast page drawn for `GET /api/contrast/<page>`, else an asset of the snapshot
    let drawn = contrast::png(shared, id);
    let Some((mime, bytes)) = drawn
        .as_ref()
        .map(|png| ("image/png", png))
        .or_else(|| assets.get(id).map(|(m, b)| (*m, b)))
    else {
        respond_status(stream, Status::NotFound, &[("Cache-Control", "no-store")]);
        return;
    };
    let etag = format!("\"{id}\"");
    let headers = [
        ("Cache-Control", ASSET_CACHE),
        ("ETag", etag.as_str()),
        ("Content-Security-Policy", ASSET_CSP),
        ("Cross-Origin-Resource-Policy", "same-origin"),
        ("Content-Disposition", "inline"),
    ];
    let matched = if_none_match.is_some_and(|v| {
        v.split(',')
            .map(|t| t.trim().trim_start_matches("W/"))
            .any(|t| t == etag || t == "*")
    });
    let (status, body): (Status, &[u8]) = if matched {
        (Status::NotModified, &[])
    } else {
        (Status::Ok, bytes)
    };
    let _ = write_response(stream, status, mime, &headers, body);
}

/// `POST /api/open-in-desktop`: opens the session's saved file. Checks, in order: the action is
/// enabled (404), the request comes from this server's page (403: token, `Origin`,
/// `Sec-Fetch-Site`), there is a file (409), no launch in the last few seconds (429). Answers
/// JSON `{ok, path?, unsaved?, error?}`.
fn open_in_desktop(stream: &mut TcpStream, shared: &Shared, request: &Request) {
    let reply = |stream: &mut TcpStream, status: Status, body: Value| {
        let _ = write_response(
            stream,
            status,
            "application/json; charset=utf-8",
            &[("Cache-Control", "no-store")],
            body.to_string().as_bytes(),
        );
    };
    let Some(open) = &shared.open else {
        reply(
            stream,
            Status::NotFound,
            json!({"ok": false, "error": "the open-in-Desktop button is disabled"}),
        );
        return;
    };
    if let Err(why) = same_origin(request, &open.token) {
        reply(stream, Status::Forbidden, json!({"ok": false, "error": why}));
        return;
    }
    let (path, unsaved) = open.target.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let Some(path) = path else {
        reply(
            stream,
            Status::Conflict,
            json!({"ok": false, "error": "nothing to open: save the session as a .pbix or .pbip file first"}),
        );
        return;
    };
    {
        let mut last = open.last.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|t| t.elapsed() < OPEN_COOLDOWN) {
            drop(last);
            reply(
                stream,
                Status::TooManyRequests,
                json!({"ok": false, "error": "already opening; try again in a few seconds"}),
            );
            return;
        }
        // Claimed before launching, so concurrent clicks start one Desktop.
        *last = Some(Instant::now());
    }
    match (open.opener)(&path) {
        Ok(()) => reply(
            stream,
            Status::Ok,
            json!({"ok": true, "path": path.display().to_string(), "unsaved": unsaved}),
        ),
        Err(e) => {
            *open.last.lock().unwrap_or_else(|e| e.into_inner()) = None;
            reply(stream, Status::InternalError, json!({"ok": false, "error": e}));
        }
    }
}

/// The request comes from this server's own page: the right token, and, when the client sends
/// them (browsers do), an `Origin` naming this host and `Sec-Fetch-Site: same-origin`.
fn same_origin(request: &Request, token: &str) -> Result<(), &'static str> {
    let host = request.host.as_deref().unwrap_or_default();
    bicraft_http::same_origin(
        request.token.as_deref(),
        token,
        request.origin.as_deref(),
        request.fetch_site.as_deref(),
        |origin| {
            origin
                .strip_prefix("http://")
                .is_some_and(|o| o.eq_ignore_ascii_case(host) && host_allowed(o))
        },
    )
}

/// `POST /api/interact`: hands a reader action to the front end and answers with its result.
/// Checks, in order: interactions are enabled (404), the request comes from this server's page
/// (403), a JSON body of at most [`MAX_BODY_BYTES`] (415, 411, 413, 400), the front end takes it
/// (503 when its queue is full or it does not answer in time).
fn interact(stream: &mut TcpStream, shared: &Shared, request: &Request, rest: Vec<u8>) {
    let reply = |stream: &mut TcpStream, status: Status, body: Value| {
        let _ = write_response(
            stream,
            status,
            "application/json; charset=utf-8",
            &[("Cache-Control", "no-store")],
            body.to_string().as_bytes(),
        );
    };
    let (Some(queue), Some(token)) = (&shared.interact, &shared.token) else {
        reply(
            stream,
            Status::NotFound,
            json!({"ok": false, "error": "interactions are disabled"}),
        );
        return;
    };
    if let Err(why) = same_origin(request, token) {
        reply(stream, Status::Forbidden, json!({"ok": false, "error": why}));
        return;
    }
    let json_type = request.content_type.as_deref().is_some_and(|t| {
        t.split(';')
            .next()
            .is_some_and(|m| m.trim().eq_ignore_ascii_case("application/json"))
    });
    if !json_type {
        reply(
            stream,
            Status::UnsupportedMedia,
            json!({"ok": false, "error": "the body must be application/json"}),
        );
        return;
    }
    let Some(length) = request.content_length else {
        reply(
            stream,
            Status::LengthRequired,
            json!({"ok": false, "error": "Content-Length is required"}),
        );
        return;
    };
    if length > MAX_BODY_BYTES {
        reply(
            stream,
            Status::PayloadTooLarge,
            json!({"ok": false, "error": "the body is too large"}),
        );
        return;
    }
    let body = match bicraft_http::read_body(stream, rest, length, REQUEST_DEADLINE) {
        Ok(b) => b,
        Err(status) => {
            respond_status(stream, status, &[]);
            return;
        }
    };
    let action: Value = match serde_json::from_slice(&body) {
        Ok(v @ Value::Object(_)) => v,
        _ => {
            reply(
                stream,
                Status::BadRequest,
                json!({"ok": false, "error": "the body must be a JSON object"}),
            );
            return;
        }
    };
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    if queue.tx.try_send(Interaction { action, reply: tx }).is_err() {
        reply(
            stream,
            Status::Unavailable,
            json!({"ok": false, "error": "busy; try again"}),
        );
        return;
    }
    queue.asked.store(true, std::sync::atomic::Ordering::SeqCst);
    match rx.recv_timeout(INTERACT_TIMEOUT) {
        Ok(Ok(v)) => reply(stream, Status::Ok, json!({"ok": true, "result": v})),
        Ok(Err(e)) => reply(stream, Status::BadRequest, json!({"ok": false, "error": e})),
        Err(_) => reply(
            stream,
            Status::Unavailable,
            json!({"ok": false, "error": "the viewer did not answer in time"}),
        ),
    }
}

/// The control channel's routes ([`control`]): 404 when it is off; the agent's POST, the page's
/// stream (GET) and the page's reply (POST, with the page token and this origin).
fn control_route(stream: &mut TcpStream, shared: &Shared, request: &Request, rest: Vec<u8>) {
    let (Some(relay), Some(token)) = (&shared.control, &shared.token) else {
        let body = json!({"ok": false, "error": "the control channel is off (bicraft-cli view --control)"});
        let _ = write_response(
            stream,
            Status::NotFound,
            "application/json; charset=utf-8",
            &[("Cache-Control", "no-store")],
            body.to_string().as_bytes(),
        );
        return;
    };
    let ask = control::Ask {
        token: request
            .authorization
            .as_deref()
            .and_then(|a| a.strip_prefix("Bearer ")),
        origin: request.origin.as_deref(),
        fetch_site: request.fetch_site.as_deref(),
        content_type: request.content_type.as_deref(),
        content_length: request.content_length,
    };
    let method = if request.path == control::EVENTS_ROUTE {
        "GET"
    } else {
        "POST"
    };
    if request.method != method {
        respond_status(stream, Status::MethodNotAllowed, &[("Allow", method)]);
        return;
    }
    match request.path.as_str() {
        control::ROUTE => {
            relay.agent(stream, &ask, rest, REQUEST_DEADLINE, &control::To::default());
        }
        control::EVENTS_ROUTE => relay.events(stream, None, &|| shared.stopped()),
        _ => match same_origin(request, token) {
            Err(why) => {
                let body = json!({"ok": false, "error": why});
                let _ = write_response(
                    stream,
                    Status::Forbidden,
                    "application/json; charset=utf-8",
                    &[("Cache-Control", "no-store")],
                    body.to_string().as_bytes(),
                );
            }
            Ok(()) => relay.page_reply(stream, &ask, rest, REPLY_DEADLINE, None),
        },
    }
}

/// How long the page has to send a reply body (a screenshot of a large window).
const REPLY_DEADLINE: Duration = Duration::from_secs(30);

// ---------------------------------------------------------------------------------------------
// Server-Sent Events

enum Next {
    Stop,
    Keepalive,
    Snapshot { json: Arc<str>, revision: u64, seq: u64 },
}

fn serve_events(stream: &mut TcpStream, shared: &Shared) {
    let Some(_subscriber) = Slot::acquire(&shared.subscribers, MAX_SUBSCRIBERS) else {
        respond_status(stream, Status::Unavailable, &[("Retry-After", "5")]);
        return;
    };
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-store\r\n\
         X-Accel-Buffering: no\r\n{COMMON_HEADERS}\r\nretry: 1000\n\n"
    );
    if stream.write_all(head.as_bytes()).is_err() {
        return;
    }
    let mut sent: Option<u64> = None;
    let mut last_write = Instant::now();
    loop {
        let Some(next) = wait_next(shared, sent, last_write, STREAM_LOOK) else {
            // a page that let go of its stream gives its place back now, not at the second write
            if bicraft_http::peer_closed(stream, Duration::ZERO) {
                return;
            }
            continue;
        };
        let message = match next {
            Next::Stop => return,
            Next::Keepalive => b": keepalive\n\n".to_vec(),
            Next::Snapshot { json, revision, seq } => {
                sent = Some(seq);
                event_message(&json, revision, seq)
            }
        };
        if stream.write_all(&message).is_err() || stream.flush().is_err() {
            return;
        }
        last_write = Instant::now();
    }
}

/// What the stream sends next; `None` when there is nothing yet after `look`.
fn wait_next(shared: &Shared, sent: Option<u64>, last_write: Instant, look: Duration) -> Option<Next> {
    let began = Instant::now();
    let mut latest = shared.lock();
    loop {
        if shared.stopped() {
            return Some(Next::Stop);
        }
        if sent != Some(latest.seq) {
            return Some(Next::Snapshot {
                json: Arc::clone(&latest.json),
                revision: latest.revision,
                seq: latest.seq,
            });
        }
        let Some(left) = KEEPALIVE
            .checked_sub(last_write.elapsed())
            .filter(|d| !d.is_zero())
        else {
            return Some(Next::Keepalive);
        };
        let look = look.checked_sub(began.elapsed()).filter(|d| !d.is_zero())?;
        latest = match shared.changed.wait_timeout(latest, left.min(look)) {
            Ok((guard, _)) => guard,
            Err(poisoned) => poisoned.into_inner().0,
        };
    }
}

/// `event: snapshot` with the snapshot inline when it is small enough. Serialized JSON never
/// contains raw newlines, so a single `data:` line is enough.
fn event_message(json: &str, revision: u64, seq: u64) -> Vec<u8> {
    let inline = json.len() <= INLINE_LIMIT;
    let mut out = Vec::with_capacity(if inline { json.len().saturating_add(96) } else { 96 });
    out.extend_from_slice(
        format!("event: snapshot\nid: {seq}\ndata: {{\"revision\":{revision},\"seq\":{seq}").as_bytes(),
    );
    if inline {
        out.extend_from_slice(b",\"snapshot\":");
        out.extend_from_slice(json.as_bytes());
    }
    out.extend_from_slice(b"}\n\n");
    out
}

// ---------------------------------------------------------------------------------------------
// HTTP plumbing (the generic parts are `bicraft-http`'s)

#[derive(Debug, PartialEq, Eq)]
struct Request {
    method: String,
    /// Path without the query string.
    path: String,
    /// The query's `s`: the reader's scroll positions a drawing route draws from.
    scroll: Option<String>,
    /// The query's `ui`: `html` asks for the HTML page ([`webui::opens_app`]).
    ui: Option<String>,
    host: Option<String>,
    if_none_match: Option<String>,
    accept_encoding: Option<String>,
    origin: Option<String>,
    /// `X-Bicraft-Token`.
    token: Option<String>,
    /// `Sec-Fetch-Site`.
    fetch_site: Option<String>,
    /// `Content-Length` (POST bodies).
    content_length: Option<usize>,
    content_type: Option<String>,
    /// `Authorization` (the control channel's agent).
    authorization: Option<String>,
}

impl Request {
    fn from_head(head: bicraft_http::Head) -> Self {
        let get = |name: &str| head.header(name).map(str::to_string);
        Request {
            scroll: head.query_param("s").map(str::to_string),
            ui: head.query_param("ui").map(str::to_string),
            host: get("host"),
            if_none_match: get("if-none-match"),
            accept_encoding: get("accept-encoding"),
            origin: get("origin"),
            token: get(TOKEN_HEADER),
            fetch_site: get("sec-fetch-site"),
            content_type: get("content-type"),
            authorization: get("authorization"),
            content_length: head.content_length,
            method: head.method,
            path: head.path,
        }
    }
}

/// The request head, and the bytes read past it (the start of a body).
fn read_request(stream: &mut TcpStream) -> Result<(Request, Vec<u8>), ReadError> {
    bicraft_http::read_request(stream, &Limits::default(), UNIQUE_HEADERS)
        .map(|(head, rest)| (Request::from_head(head), rest))
}

#[cfg(test)]
fn parse_head(head: &[u8]) -> Result<Request, ReadError> {
    bicraft_http::parse_head(head, &Limits::default(), UNIQUE_HEADERS).map(Request::from_head)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        for ok in [
            "localhost",
            "localhost:8080",
            "LOCALHOST.",
            "app.localhost:1",
            "127.0.0.1",
            "127.1.2.3:80",
            "[::1]",
            "[::1]:9",
        ] {
            assert!(host_allowed(ok), "{ok}");
        }
        for bad in [
            "",
            "evil.com",
            "evil.com:80",
            "localhost.evil.com",
            "localhost:99999",
            "localhost:",
            "localhost:x",
            "10.0.0.1",
            "0.0.0.0",
            "[::2]",
            "[::1",
            "[::1]x",
            ".localhost",
            "127.0.0.1.evil.com",
        ] {
            assert!(!host_allowed(bad), "{bad}");
        }
    }

    #[test]
    fn head_parsing() {
        let req =
            parse_head(b"GET /api/state?x=1 HTTP/1.1\r\nHost: localhost:1\r\nAccept: */*\r\n\r\n").unwrap();
        assert_eq!(req.method, "GET");
        assert_eq!(req.path, "/api/state");
        assert_eq!(req.host.as_deref(), Some("localhost:1"));
        assert_eq!(
            parse_head(b"GET / HTTP/2\r\n\r\n"),
            Err(ReadError::Respond(Status::VersionNotSupported))
        );
        assert_eq!(
            parse_head(b"GET  / HTTP/1.1\r\n\r\n"),
            Err(ReadError::Respond(Status::BadRequest))
        );
        assert_eq!(
            parse_head(b"GET http://x/ HTTP/1.1\r\n\r\n"),
            Err(ReadError::Respond(Status::BadRequest))
        );
        assert_eq!(
            parse_head(b"G(T / HTTP/1.1\r\n\r\n"),
            Err(ReadError::Respond(Status::BadRequest))
        );
        assert_eq!(
            parse_head(b"GET / HTTP/1.1\r\nno colon\r\n\r\n"),
            Err(ReadError::Respond(Status::BadRequest))
        );
        assert_eq!(
            parse_head(b"GET / HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n"),
            Err(ReadError::Respond(Status::BadRequest))
        );
        assert_eq!(
            parse_head(b"\xff\xfe / HTTP/1.1\r\n\r\n"),
            Err(ReadError::Respond(Status::BadRequest))
        );
        assert_eq!(head_end(b"GET / HTTP/1.1\r\n\r\nrest"), Some(18));
        assert_eq!(head_end(b"GET / HTTP/1.1\n\n"), Some(16));
        assert_eq!(head_end(b"GET / HTTP/1.1\r\n"), None);
    }

    #[test]
    fn inline_and_reference_events() {
        let small = String::from_utf8(event_message("{\"a\":1}", 3, 4)).unwrap();
        assert_eq!(
            small,
            "event: snapshot\nid: 4\ndata: {\"revision\":3,\"seq\":4,\"snapshot\":{\"a\":1}}\n\n"
        );
        let big = "x".repeat(INLINE_LIMIT + 1);
        let big = String::from_utf8(event_message(&big, 3, 4)).unwrap();
        assert_eq!(
            big,
            "event: snapshot\nid: 4\ndata: {\"revision\":3,\"seq\":4}\n\n"
        );
    }

    /// The first string literal of `s` (`'…'` or `"…"`) and what follows it.
    fn literal(s: &str) -> Option<(String, &str)> {
        let s = s.trim_start();
        let quote = s.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
        let (mut out, mut escaped) = (String::new(), false);
        for (i, c) in s.char_indices().skip(1) {
            match c {
                _ if escaped => {
                    out.push(c);
                    escaped = false;
                }
                '\\' => escaped = true,
                c if c == quote => return Some((out, &s[i + 1..])),
                c => out.push(c),
            }
        }
        None
    }

    /// Every phrase of the viewer, `T('français', 'English')`, is in the other languages, with the
    /// spaces that join it to its neighbours, and none is left of a phrase that is gone.
    #[test]
    fn the_viewers_words_are_in_every_language() {
        let mut said = std::collections::BTreeSet::new();
        for (at, _) in PAGE.match_indices("T(") {
            if PAGE[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                continue;
            }
            if let Some((_, rest)) = literal(&PAGE[at + 2..])
                && let Some((en, _)) = rest.trim_start().strip_prefix(',').and_then(literal)
            {
                said.insert(en);
            }
        }
        assert!(said.len() > 100, "{}", said.len());
        let table = PAGE.split_once("const WORDS = new Map([\n").unwrap().1;
        let table = table.split_once("\n]);").unwrap().0;
        let mut kept = std::collections::BTreeSet::new();
        for line in table.lines() {
            let row: (String, Vec<String>) = serde_json::from_str(line.trim().trim_end_matches(',')).unwrap();
            let (en, words) = row;
            assert_eq!(words.len(), 5, "{en}");
            for w in &words {
                assert!(!w.trim().is_empty(), "{en}");
                // full-width marks carry their own space
                let open = w.ends_with(['：', '～']);
                assert!(
                    !en.ends_with(' ') || open || w.ends_with(' '),
                    "{en:?} joins the next text, {w:?} does not"
                );
            }
            kept.insert(en);
        }
        assert_eq!(said, kept);
    }

    #[test]
    fn the_page_has_the_token_slot_once() {
        assert_eq!(PAGE.matches(TOKEN_SLOT).count(), 1);
        assert_eq!(PAGE.matches(INTERACT_SLOT).count(), 1);
        assert_eq!(PAGE.matches(VIEW_ID_SLOT).count(), 1);
        assert_eq!(PAGE.matches(DOWNLOAD_SLOT).count(), 1);
    }

    #[test]
    fn server_pages_fill_their_slots_with_hex_only() {
        let (t, v) = (random_token(), random_token());
        let page = server_page(Some(&t), &v);
        assert!(page.contains(&format!(r#"<meta name="bicraft-interact-token" content="{t}">"#)));
        assert!(page.contains(&format!(r#"<meta name="bicraft-view-id" content="{v}">"#)));
        assert!(page.contains(r#"<meta name="bicraft-download" content="1">"#));
        // never the open-in-Desktop token in server mode
        assert_eq!(page.matches(TOKEN_SLOT).count(), 1);
        // anything but 32 lowercase hex digits leaves the slot empty
        let page = server_page(Some("\"><script>"), "ABCDEF0123456789ABCDEF0123456789");
        assert_eq!(page.matches(INTERACT_SLOT).count(), 1);
        assert_eq!(page.matches(VIEW_ID_SLOT).count(), 1);
        assert_eq!(server_page(None, &v).matches(INTERACT_SLOT).count(), 1);
        assert_eq!(
            String::from_utf8(snapshot_event(None, 3, 4)).unwrap(),
            "event: snapshot\nid: 4\ndata: {\"revision\":3,\"seq\":4}\n\n"
        );
    }

    #[test]
    fn tokens_are_random_hex() {
        let (a, b) = (random_token(), random_token());
        assert_eq!(a.len(), 32);
        assert!(
            a.bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        assert_ne!(a, b);
        assert!(same_token(&a, &a.clone()));
        assert!(!same_token(&a, &b));
        assert!(!same_token(&a, &a[..31]));
        assert!(!same_token("", &a));
    }

    #[test]
    fn same_origin_checks() {
        let req = |origin: Option<&str>, token: Option<&str>, site: Option<&str>| Request {
            method: "POST".into(),
            path: OPEN_ROUTE.into(),
            scroll: None,
            ui: None,
            host: Some("127.0.0.1:8080".into()),
            if_none_match: None,
            accept_encoding: None,
            origin: origin.map(Into::into),
            token: token.map(Into::into),
            fetch_site: site.map(Into::into),
            content_length: None,
            content_type: None,
            authorization: None,
        };
        let t = "0123456789abcdef0123456789abcdef";
        assert!(same_origin(&req(None, Some(t), None), t).is_ok());
        assert!(
            same_origin(
                &req(Some("http://127.0.0.1:8080"), Some(t), Some("same-origin")),
                t
            )
            .is_ok()
        );
        for bad in [
            req(None, None, None),
            req(None, Some(""), None),
            req(None, Some("0123456789abcdef0123456789abcdee"), None),
            req(Some("http://evil.com"), Some(t), None),
            req(Some("null"), Some(t), None),
            req(Some("https://127.0.0.1:8080"), Some(t), None),
            req(Some("http://127.0.0.1:8081"), Some(t), None),
            req(Some("http://localhost:8080"), Some(t), None),
            req(None, Some(t), Some("cross-site")),
            req(None, Some(t), Some("same-site")),
        ] {
            assert!(same_origin(&bad, t).is_err(), "{bad:?}");
        }
        let parsed = parse_head(
            b"POST /api/open-in-desktop HTTP/1.1\r\nHost: localhost\r\nOrigin: http://localhost\r\n\
              x-bicraft-token: abc\r\nSec-Fetch-Site: same-origin\r\n\r\n",
        )
        .unwrap();
        assert_eq!(parsed.origin.as_deref(), Some("http://localhost"));
        assert_eq!(parsed.token.as_deref(), Some("abc"));
        assert_eq!(parsed.fetch_site.as_deref(), Some("same-origin"));
        // a repeated token or origin is refused
        assert_eq!(
            parse_head(b"POST / HTTP/1.1\r\nX-Bicraft-Token: a\r\nX-Bicraft-Token: b\r\n\r\n"),
            Err(ReadError::Respond(Status::BadRequest))
        );
        assert_eq!(
            parse_head(b"POST / HTTP/1.1\r\nOrigin: a\r\norigin: b\r\n\r\n"),
            Err(ReadError::Respond(Status::BadRequest))
        );
    }

    #[test]
    fn refuses_non_loopback() {
        let err = start("0.0.0.0:0".parse().unwrap()).err().unwrap();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }
}
