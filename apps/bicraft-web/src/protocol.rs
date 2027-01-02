//! The browser source's protocol, without the browser: what the page gives the app, the URLs of
//! the viewer API relative to the page, and how answers are read. Pure functions, so they are
//! tested natively (`cargo test -p bicraft-web`); `web.rs` only moves bytes with `fetch` and
//! `EventSource`.
//!
//! The routes are the HTML page's (`docs/dev/viewer.md`, "Routes, tokens and limits", `docs/dev/web-deployment.md`,
//! "The pages on a server"):
//!
//! ```text
//! page                          API root          view query
//! http://127.0.0.1:P/app/       /api/…            (none: bicraft-cli view has one view)
//! https://h/w/sales/view/app/   /w/sales/view/api/…   ?v=<view id from the page>
//! ```

use bicraft_ui::remote::{Failure, MAX_ASSET_BYTES, MAX_SNAPSHOT_BYTES, classify, message};
use serde_json::Value;

/// What the server put in the page's `<meta>` slots (`bicraft_view::webui::app_page`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    /// `X-Bicraft-Token` of `api/interact` (`None`: a read-only viewer).
    pub interact_token: Option<String>,
    /// The open-in-Desktop token (`bicraft-cli view` only, without `--no-open-button`).
    pub open_token: Option<String>,
    /// The private view (`bicraft-cli serve` only).
    pub view: Option<String>,
    /// The page token of the UI control channel's relay (`bicraft-cli view --control`): the app takes
    /// the relayed requests and posts its replies with it. `None`: no control channel.
    pub control_token: Option<String>,
}

/// What `boot.js` leaves for the app on the window: the first page on a phone (`crate::first`).
pub const FIRST: &str = "bicraftFirst";

fn hex32(t: &str) -> Option<String> {
    let t = t.trim();
    (t.len() == 32 && t.bytes().all(|b| b.is_ascii_hexdigit())).then(|| t.to_string())
}

impl Config {
    /// Reads the slots with `meta(name)` (the `content` of `<meta name=…>`); a value that is not
    /// 32 hex digits counts as missing.
    pub fn from_meta(meta: impl Fn(&str) -> Option<String>) -> Config {
        let get = |name: &str| meta(name).as_deref().and_then(hex32);
        Config {
            interact_token: get("bicraft-interact-token"),
            open_token: get("bicraft-open-token"),
            view: get("bicraft-view-id"),
            control_token: get("bicraft-control-token"),
        }
    }
}

/// The API root of the page at `pathname`: the path up to the last `app/` or `embed/` segment
/// (`/w/sales/view/app/` → `/w/sales/view/`, `/w/sales/view/embed/` → `/w/sales/view/`,
/// `/app/index.html` → `/`); `/` when there is none.
pub fn api_root(pathname: &str) -> String {
    let mut root = match pathname.rfind("/app/").or_else(|| pathname.rfind("/embed/")) {
        Some(i) => pathname.get(..=i).unwrap_or("/").to_string(),
        None => match pathname
            .strip_suffix("/app")
            .or_else(|| pathname.strip_suffix("/embed"))
        {
            Some(p) => format!("{p}/"),
            None => "/".to_string(),
        },
    };
    if !root.starts_with('/') {
        root.insert(0, '/');
    }
    root
}

/// Whether `pathname` is a server's embed page (`/w/<id>/view/embed/`, docs/dev/embedding.md): the
/// report alone, opened with the embed token of the page's URL fragment.
pub fn is_embed(pathname: &str) -> bool {
    workspace_of(pathname).is_some()
        && pathname
            .strip_prefix("/w/")
            .and_then(|r| r.split_once('/'))
            .is_some_and(|(_, tail)| tail == "view/embed" || tail.starts_with("view/embed/"))
}

/// Longest embed token the page accepts from its fragment.
const MAX_EMBED_TOKEN: usize = 8192;

/// The embed token of the page's URL fragment (`#token=bce_…`, other `&`-separated pairs
/// ignored): `None` when there is none or it is not shaped like one (`bce_`, then base64url
/// and one `.`). The fragment never reaches the server or its logs.
pub fn embed_token(hash: &str) -> Option<String> {
    let h = hash.strip_prefix('#').unwrap_or(hash);
    h.split('&').take(16).find_map(|kv| {
        let t = kv.strip_prefix("token=")?;
        let body = t.strip_prefix("bce_")?;
        (t.len() <= MAX_EMBED_TOKEN
            && body.bytes().filter(|&b| b == b'.').count() == 1
            && body
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')))
        .then(|| t.to_string())
    })
}

/// The `type` of the message an embedding page posts to hand the frame a new token
/// (docs/dev/embedding.md, "Renewal in the frame"): `{"type": "bicraft-embed-token", "token": "bce_…"}`.
pub const RENEW_MESSAGE: &str = "bicraft-embed-token";
/// The `type` of the frame's answer to it, posted back to the embedding page's origin:
/// `{"type": "bicraft-embed-token-result", "accepted": true}` or `{…, "accepted": false,
/// "reason": "…"}`.
pub const RENEW_RESULT: &str = "bicraft-embed-token-result";
/// Longest message the frame reads (a token is 8 KiB at most).
pub const MAX_RENEW_MESSAGE: usize = 16 * 1024;

/// The origins allowed to frame the embed page, as the server lists them in the page's
/// `bicraft-embed-origins` slot (space-separated `scheme://host[:port]`, lowercase); anything else
/// in the list is dropped.
pub fn embed_origins(meta: &str) -> Vec<String> {
    meta.split_ascii_whitespace()
        .take(64)
        .filter(|o| {
            (o.starts_with("https://") || o.starts_with("http://"))
                && o.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-.:/[]".contains(&b))
        })
        .map(str::to_string)
        .collect()
}

/// An embed token's payload, read without its signature (the server checks the signature on every
/// request). `None` when it is not shaped like a token.
fn embed_payload(token: &str) -> Option<Value> {
    let t = embed_token(&format!("token={token}"))?;
    let (payload, _) = t.strip_prefix("bce_")?.split_once('.')?;
    let standard: String = payload
        .chars()
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            c => c,
        })
        .collect();
    let bytes = bicraft_env::encode::unbase64(&standard)?;
    serde_json::from_slice(&bytes).ok()
}

/// The workspace (`ws`) and the file an embed token names: the frame only makes sure a new token
/// opens the same report. `None` when it is not shaped like a token.
pub fn embed_scope(token: &str) -> Option<(String, String)> {
    let doc = embed_payload(token)?;
    let ws = doc.get("ws")?.as_str()?;
    let file = doc.get("file")?.as_str()?;
    Some((ws.to_string(), file.to_string()))
}

/// The header the page says its reader's language in to a server (docs/dev/server-mode.md, "The reader's
/// language").
pub const LANGUAGE_HEADER: &str = "X-Bicraft-Language";

/// The language tag an embed token gives its reader (`None`: the reader's own language).
pub fn embed_language(token: &str) -> Option<String> {
    language_tag(embed_payload(token)?.get("lang")?.as_str()?)
}

/// `tag` when it may go in a header and to the window: a language tag's characters, few of them.
pub fn language_tag(tag: &str) -> Option<String> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_');
    ((2..=35).contains(&tag.len()) && tag.bytes().all(plain)).then(|| tag.to_string())
}

/// Whether two embed tokens let the same reader in: everything but their ids, their times and the
/// language of the words around the same report (the roles, the user, the custom data, the exports). The server gives a token of another reader a view
/// of its own, never that of the first.
pub fn same_reader(a: &str, b: &str) -> bool {
    let of = |token: &str| {
        let mut doc = embed_payload(token)?;
        let o = doc.as_object_mut()?;
        for own in ["jti", "iat", "exp", "lang"] {
            o.remove(own);
        }
        Some(doc)
    };
    of(a).is_some_and(|a| of(b) == Some(a))
}

/// Reads a message posted to the embed page (`data` is its JSON text) from `origin`, the frame
/// holding the token `current`: `Ok(None)` when it is not a renewal (other messages are ignored),
/// `Ok(Some(token))` when the new token is to be used for the next requests, and `Err(reason)`
/// when a renewal is refused: posted from an origin not allowed to frame the page (`allowed`,
/// exact match), not an embed token, or a token for another workspace or another file than the
/// current one's.
pub fn renewal(
    origin: &str,
    data: &str,
    allowed: &[String],
    current: Option<&str>,
) -> Result<Option<String>, &'static str> {
    if data.len() > MAX_RENEW_MESSAGE {
        return Ok(None);
    }
    let Ok(Value::Object(o)) = serde_json::from_str::<Value>(data) else {
        return Ok(None);
    };
    if o.get("type").and_then(Value::as_str) != Some(RENEW_MESSAGE) {
        return Ok(None);
    }
    if !allowed.iter().any(|a| a.eq_ignore_ascii_case(origin)) {
        return Err("posted from an origin not allowed to embed this report");
    }
    let token = o
        .get("token")
        .and_then(Value::as_str)
        .and_then(|t| embed_token(&format!("token={t}")))
        .ok_or("not an embed token")?;
    let now = current
        .and_then(embed_scope)
        .ok_or("this frame has no embed token to renew")?;
    let new = embed_scope(&token).ok_or("not an embed token")?;
    if new != now {
        return Err("an embed token for another report");
    }
    Ok(Some(token))
}

pub use bicraft_ui::remote::EventReader;

/// Whether the page's query asks for the WebGL2 backend (`?webgl`, `?a=1&webgl`).
pub fn wants_webgl(search: &str) -> bool {
    search
        .trim_start_matches('?')
        .split('&')
        .any(|p| p == "webgl" || p.starts_with("webgl="))
}

/// The workspace of a server page (`/w/<id>/view/app/`): the title, Open > Browse (its file
/// routes) and the commands (its MCP endpoint); `None` on `bicraft-cli view` (`/app/`), which has
/// none of them.
pub fn workspace_of(pathname: &str) -> Option<String> {
    let rest = pathname.strip_prefix("/w/")?;
    let (id, tail) = rest.split_once('/')?;
    (tail.starts_with("view") && bicraft_ui::remote::valid_workspace(id) && !id.bytes().all(|b| b == b'.'))
        .then(|| id.to_string())
}

/// The viewer API's routes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route<'a> {
    State,
    Events,
    Interact,
    /// Opens the session's saved file in Power BI Desktop, on the computer of `bicraft-cli view`.
    OpenInDesktop,
    Asset(&'a str),
    /// Fonts for characters (`bicraft_render::face_server::path`).
    Font(&'a str),
    /// The control channel's request stream and replies (`bicraft-cli view --control`).
    ControlEvents,
    ControlReply,
    /// The file an export of the view made (`api/download/<id>`, [`offered`]).
    Download(&'a str),
}

/// Most bytes of an export's file (the server offers at most 64 MB).
pub const MAX_EXPORT_BYTES: u64 = 64 << 20;

/// The file a view's export answer offers (docs/dev/server-mode.md, "Exports from the viewer"): the
/// download id of its `download` (`api/download/<32 hex digits>`) and the name to save it under
/// (the base name of its `name`, `export` when it has none). `None`: the answer offers no file.
pub fn offered(result: &Value) -> Option<(String, String)> {
    let url = result.get("download").and_then(Value::as_str)?;
    let id = hex32(url.strip_prefix("api/download/")?)?;
    let name = result
        .get("name")
        .and_then(Value::as_str)
        .and_then(|n| n.rsplit(['/', '\\']).next())
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or("export");
    Some((id, name.chars().take(120).collect()))
}

/// The URL of `route`, with `?v=<view>` on a server.
pub fn url(root: &str, route: &Route<'_>, cfg: &Config) -> String {
    let path = match route {
        Route::State => "api/state".to_string(),
        Route::Events => "api/events".to_string(),
        Route::Interact => "api/interact".to_string(),
        Route::OpenInDesktop => "api/open-in-desktop".to_string(),
        Route::Asset(id) => format!("api/asset/{id}"),
        Route::Font(ask) => format!("api/font/{ask}"),
        Route::ControlEvents => "api/control/events".to_string(),
        Route::ControlReply => "api/control/reply".to_string(),
        Route::Download(id) => format!("api/download/{id}"),
    };
    match &cfg.view {
        Some(v) => format!("{root}{path}?v={v}"),
        None => format!("{root}{path}"),
    }
}

/// Largest list of reports read, and largest picture of one.
pub const MAX_REPORTS_BYTES: u64 = 4 << 20;
pub const MAX_PICTURE_BYTES: u64 = 8 << 20;

/// The reports the reader of `view` may open (docs/dev/server-mode.md); `names`: without more.
pub fn reports_url(root: &str, view: &str, names: bool) -> String {
    let names = if names { "&names=1" } else { "" };
    format!("{root}api/reports?v={view}{names}")
}

/// The picture of one of them.
pub fn report_picture_url(root: &str, view: &str, name: &str) -> String {
    format!("{root}api/reports/picture/{name}?v={view}")
}

/// The query of the page's address that names a report.
const REPORT: &str = "report";

/// The report the page's address asks for (`?report=north/Sales.pbix`).
pub fn asked_report(search: &str) -> Option<String> {
    let q = search.strip_prefix('?').unwrap_or(search);
    let value = q
        .split('&')
        .find_map(|kv| kv.strip_prefix(REPORT)?.strip_prefix('='))?;
    bicraft_ui::reading::percent_decode(value).filter(|r| bicraft_ui::remote::safe_relative(r))
}

/// `search` with `report` for the one it asks for, and without the page of another one.
pub fn with_report(search: &str, report: &str) -> String {
    let q = search.strip_prefix('?').unwrap_or(search);
    let mut all: Vec<String> = q
        .split('&')
        .filter(|kv| !kv.is_empty() && !matches!(kv.split('=').next(), Some(REPORT | "page")))
        .map(str::to_string)
        .collect();
    all.push(format!("{REPORT}={}", bicraft_env::encode::url_part(report)));
    format!("?{}", all.join("&"))
}

/// The address that opens `report` for somebody else: the page's own, with nothing of what its search or
/// its fragment may hold (a token, a choice of this reader).
pub fn report_link(origin: &str, pathname: &str, report: &str) -> String {
    format!("{origin}{pathname}{}", with_report("", report))
}

/// The answer of [`Route::OpenInDesktop`] (docs/dev/viewer.md): the path opened and whether
/// the session has changes that file does not hold, or why nothing was opened.
pub fn opened(status: u16, body: &[u8]) -> Result<(String, bool), String> {
    let v: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    match v.get("path").and_then(Value::as_str) {
        Some(path) if status == 200 && v.get("ok") == Some(&Value::Bool(true)) => Ok((
            path.to_string(),
            v.get("unsaved").and_then(Value::as_bool).unwrap_or_default(),
        )),
        // the viewer's own sentence (no file yet, one just opened), else the status
        _ => Err(Some(message(body))
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| Failure::Status(status, String::new()).to_string())),
    }
}

/// The event `boot.js` waits for on the loading line when the app cannot start (no way to draw),
/// and the attribute that says why.
pub const NO_START_EVENT: &str = "bicraft-no-start";
pub const NO_START_WHY: &str = "data-why";

/// The largest part accepted.
pub const MAX_PART_BYTES: u64 = bicraft_parts::MAX_PART_BYTES as u64;

/// The URL of part `name` of the app, relative to the page (`…/app/`, `…/embed/`), whose files it
/// is one of (docs/dev/browser-app.md, "Parts loaded when asked for").
pub fn part_url(name: &str) -> String {
    format!("parts/{name}")
}

/// The largest body accepted from `route` (as the desktop's client).
pub fn limit(route: &Route<'_>) -> u64 {
    match route {
        Route::State => MAX_SNAPSHOT_BYTES,
        Route::Asset(_) => MAX_ASSET_BYTES,
        Route::Download(_) => MAX_EXPORT_BYTES,
        Route::Font(_) => bicraft_render::face_server::MAX_ANSWER as u64 + (1 << 20),
        Route::Events
        | Route::Interact
        | Route::OpenInDesktop
        | Route::ControlEvents
        | Route::ControlReply => 1 << 20,
    }
}

/// The parts of the app page (`bicraft-view`'s `webui/app.html`) that hold the report in words for
/// screen readers: the hidden copy, its live region and the report (docs/dev/interface.md, "Screen readers in the
/// browser").
pub const WORDS_ID: &str = "bicraft_words";
pub const WORDS_STATUS_ID: &str = "bicraft_words_status";
/// Where the control the keyboard reached is said (`bicraft_ui::spoken`).
pub const WORDS_FOCUS_ID: &str = "bicraft_words_focus";
pub const WORDS_REPORT_ID: &str = "bicraft_words_report";
/// The full app's window in words (`bicraft_ui::window_words`).
pub const WORDS_WINDOW_ID: &str = "bicraft_words_window";

/// The element id of a control of the report in words, from its key (`Operable::key`).
pub fn words_control_id(key: &str) -> String {
    format!("{WORDS_ID}/{key}")
}

/// The element id of a control of the window in words (`bicraft_ui::window_words::Element::id`),
/// and the control an element id is of.
pub fn window_control_id(id: &str) -> String {
    format!("{WORDS_WINDOW_ID}/{id}")
}
pub fn window_control(element: &str) -> Option<&str> {
    element.strip_prefix(WORDS_WINDOW_ID)?.strip_prefix('/')
}

/// The server's error code for a workspace that is missing, or closed to the caller
/// (`bicraft_mcp::http::WORKSPACE_NOT_FOUND`).
const WORKSPACE_NOT_FOUND: i64 = -31002;

/// A snapshot answer: the JSON, or the failure (a 404 is the view gone, or the workspace closed
/// to the caller by the server's code).
pub fn read_state(status: u16, body: &[u8]) -> Result<Value, Failure> {
    if status == 404 && error_code(body) == Some(WORKSPACE_NOT_FOUND) {
        return Err(Failure::NoWorkspace);
    }
    classify(status, body, true)?;
    serde_json::from_slice(body).map_err(|e| Failure::Protocol(e.to_string()))
}

fn error_code(body: &[u8]) -> Option<i64> {
    let v: Value = serde_json::from_slice(body).ok()?;
    v.pointer("/error/code")?.as_i64()
}

/// Whether a refused snapshot means that the caller's access to the report has ended, so the page
/// stops asking and says so (docs/dev/embedding.md, "When access ends"): an embed token or a reader's
/// sign-in refused, or the workspace closed to them. `reader`: the page is an embed page, or its
/// caller a reader (an editor keeps the window, with its unsaved input, and an error). A server
/// that cannot be reached, is busy or forgot the view is not an end: those are retried.
pub fn access_ended(f: &Failure, reader: bool) -> bool {
    reader && matches!(f, Failure::Unauthorized | Failure::NoWorkspace)
}

/// What a reader does, one thing at a time and in its order: the browser has several connections, over which
/// two actions sent at once could arrive in the other order.
///
/// It also remembers what changed the view, so that a frame whose view the server lost (a restart, a workspace
/// that slept) finds its page, slicers and selections in the new one ([`Turns::again`]).
#[derive(Debug, Default)]
pub struct Turns {
    waiting: std::collections::VecDeque<Value>,
    /// One is on its way.
    busy: bool,
    done: Vec<Value>,
}

/// Most actions done again in a new view; a frame that did more opens on the report as it was saved.
pub const MAX_AGAIN: usize = 200;

impl Turns {
    /// A new action: whether the caller sends what waits (else whoever is sending already does).
    pub fn add(&mut self, action: Value) -> bool {
        self.waiting.push_back(action);
        !std::mem::replace(&mut self.busy, true)
    }

    /// The next one to send; `None` ends the turn.
    pub fn take_next(&mut self) -> Option<Value> {
        let next = self.waiting.pop_front();
        self.busy = next.is_some();
        next
    }

    /// `action` was answered with `result`: kept when it changed the view.
    pub fn answered(&mut self, action: &Value, result: &Value) {
        let changed = result.get("changed").and_then(Value::as_bool) == Some(true);
        // (one past the most, by which `again` knows that some are missing)
        if changed && self.done.len() <= MAX_AGAIN {
            self.done.push(action.clone());
        }
    }

    /// `action` found no view: it is the first of what a new one is told after the others.
    pub fn lost(&mut self, action: Value) {
        self.waiting.push_front(action);
    }

    /// The actions that give a new view the state of the one that is gone. What is done meanwhile waits
    /// until [`Turns::take_next`] is asked.
    pub fn again(&mut self) -> Vec<Value> {
        self.busy = true;
        if self.done.len() > MAX_AGAIN {
            self.done.clear();
        }
        self.done.clone()
    }

    /// Another reader's view: nothing of the first one's.
    pub fn forget(&mut self) {
        self.waiting.clear();
        self.done.clear();
    }
}

/// An interaction's answer as the window takes it: the action's result, or the reason it was
/// refused (worded as the desktop's remote client words it).
pub fn read_interaction(status: u16, body: &[u8]) -> Result<Value, String> {
    if status == 400 {
        return Err(Failure::Status(400, message(body)).to_string());
    }
    classify(status, body, true).map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_slice(body).map_err(|e| Failure::Protocol(e.to_string()).to_string())?;
    if v.get("ok").and_then(Value::as_bool) == Some(false) {
        return Err(Failure::Status(status, message(body)).to_string());
    }
    Ok(v.get("result").cloned().unwrap_or(Value::Null))
}

/// A relayed control request (the data of an SSE `control` event, `{"seq", "request", "doc"?}`):
/// its sequence number, the request, checked as the desktop's socket checks a line
/// (`bicraft_ui::control::parse`), and the workspace file whose document tab it runs in (a
/// request `bicraft-cli serve` relays to a document view). `Err` holds the seq and the reply to send
/// when the request is not one.
pub type ControlEvent = (u64, bicraft_ui::control::Request, Option<String>);

/// Reads a relayed control request ([`ControlEvent`]).
pub fn control_event(data: &str) -> Result<ControlEvent, Option<(u64, Value)>> {
    let v: Value = serde_json::from_str(data).map_err(|_| None)?;
    let seq = v.get("seq").and_then(Value::as_u64).ok_or(None)?;
    let request = v.get("request").ok_or(None)?.to_string();
    let doc = match v.get("doc") {
        None | Some(Value::Null) => None,
        Some(Value::String(f)) if !f.is_empty() && f.len() <= 1024 => Some(f.clone()),
        Some(_) => {
            return Err(Some((
                seq,
                bicraft_ui::control::err(&Value::Null, "the relayed `doc` is not a file name"),
            )));
        }
    };
    match bicraft_ui::control::parse(request.as_bytes()) {
        Ok((r, _)) => Ok((seq, r, doc)),
        Err(e) => Err(Some((seq, bicraft_ui::control::err(&Value::Null, e)))),
    }
}

/// The body of `api/control/reply`.
pub fn control_reply(seq: u64, reply: &Value) -> String {
    serde_json::json!({"seq": seq, "reply": reply}).to_string()
}

/// The snapshot carried by an SSE `snapshot` event, when it is inline (`bicraft-cli view` sends
/// snapshots up to 1 MiB inline; otherwise, and on a server, the app fetches `api/state`).
pub fn inline_snapshot(data: &str) -> Option<Value> {
    match serde_json::from_str::<Value>(data) {
        Ok(Value::Object(mut o)) => o.remove("snapshot"),
        _ => None,
    }
}

/// The views an SSE `snapshot` event says have something new to read, beside the one it is of: the
/// documents of the window that wait in tabs behind the one shown.
pub fn views_behind(data: &str) -> Vec<String> {
    let Ok(event) = serde_json::from_str::<Value>(data) else {
        return Vec::new();
    };
    let ids = event.get("behind").and_then(Value::as_array);
    ids.into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// What tells the state an SSE `snapshot` event is of from another (`at` on a server, the count of the snapshots
/// of `bicraft-cli view`); `None`: there is something to read, or there may be.
pub fn event_at(data: &str) -> Option<String> {
    let event = serde_json::from_str::<Value>(data).ok()?;
    match event.get("at") {
        Some(at) => at.as_str().map(str::to_string),
        None => event.get("seq").map(Value::to_string),
    }
}

/// The name of the places for event streams that the pages of a server share, followed by a number: the HTML page's
/// too (`PLACES` in `crates/view/src/page.html`).
pub const PLACE_NAME: &str = "bicraft stream";
/// A browser's six connections to a server over HTTP/1.1, less one for the requests and one for the control
/// channel of a page ([`CONTROL_PLACES`]).
pub const PLACES: std::ops::RangeInclusive<u32> = 1..=4;
/// Where a page looks for the place of its control channel: the fifth is for these alone.
pub const CONTROL_PLACES: [u32; 5] = [5, 4, 3, 2, 1];
/// How often a page without a stream looks whether there is something new, or a place.
pub const LOOK_MS: u32 = 2_000;

/// The caller's role on a server (`view.role` of the snapshot: `reader` or `editor`).
pub fn role(snap: &Value) -> Option<String> {
    snap.get("view")
        .and_then(|v| v.get("role"))
        .and_then(Value::as_str)
        .map(|r| r.chars().take(20).collect())
}

/// What a 404 on the view means in a browser: the page's view is gone and only a new page load
/// gets another one.
pub fn wording(f: &Failure) -> String {
    match f {
        Failure::ViewGone => "the server forgot this view (a restart?): reload the page".into(),
        Failure::Unauthorized => "your sign-in has ended: reload the page to sign in again".into(),
        other => other.to_string(),
    }
}

/// The URL of `POST …/api/session`: with the page's own view (`?v=`), so the server knows which
/// page holds the document view (the control channel addresses it there).
pub fn session_url(root: &str, page_view: Option<&str>) -> String {
    match page_view.and_then(hex32) {
        Some(v) => format!("{root}api/session?v={v}"),
        None => format!("{root}api/session"),
    }
}

/// The body of `POST …/api/session` that opens a document view on workspace file `file` (a
/// browser document tab, docs/dev/browser-app.md, "Document tabs in the browser").
pub fn session_body(file: &str) -> String {
    serde_json::json!({ "file": file }).to_string()
}

/// A document view the server opened: its own view id and interaction token, and the caller's
/// access (`editor`, `reader`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocView {
    pub cfg: Config,
    pub access: String,
}

/// Why a document view could not open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The server's limit or a 503 (its caps on open views, its memory, a busy workspace): the
    /// tab closes and the tab strip shows the message.
    Limit(String),
    /// The credentials are refused (an embed token expired or revoked).
    Unauthorized,
    /// Anything else (the file cannot be opened): an error in the tab.
    Error(String),
}

/// Whether an answer of `POST …/api/session` may be another in a moment: the server's caps, its
/// memory, a workspace that starts, a gateway without its server.
pub fn may_pass(status: u16) -> bool {
    status == 429 || (500..=599).contains(&status)
}

/// `POST …/api/session {file}`'s answer.
pub fn read_session(status: u16, body: &[u8]) -> Result<DocView, Refusal> {
    if status == 429 || status == 503 {
        return Err(Refusal::Limit(message(body)));
    }
    classify(status, body, false).map_err(|e| match e {
        Failure::Unauthorized => Refusal::Unauthorized,
        e => Refusal::Error(wording(&e)),
    })?;
    let v: Value = serde_json::from_slice(body)
        .map_err(|e| Refusal::Error(Failure::Protocol(e.to_string()).to_string()))?;
    let get = |k: &str| v.get(k).and_then(Value::as_str).and_then(hex32);
    let (Some(view), Some(token)) = (get("view"), get("token")) else {
        return Err(Refusal::Error(
            Failure::Protocol("the view has no id or token".into()).to_string(),
        ));
    };
    let access = v
        .get("access")
        .and_then(Value::as_str)
        .unwrap_or("reader")
        .chars()
        .take(20)
        .collect();
    Ok(DocView {
        cfg: Config {
            interact_token: Some(token),
            open_token: None,
            view: Some(view),
            control_token: None,
        },
        access,
    })
}

/// The URL of `POST …/api/close?v=<view>` (a closed tab's view goes on the server).
pub fn close_url(root: &str, cfg: &Config) -> Option<String> {
    cfg.view.as_ref().map(|v| format!("{root}api/close?v={v}"))
}

/// The document views this page holds open on the server, so that the page going away
/// (`pagehide`) releases them now instead of leaving them to `--view-idle` (docs/dev/browser-app.md,
/// "Document tabs in the browser"). Each entry is a view's close request: its URL and token.
#[derive(Debug, Default)]
pub struct Held(std::collections::BTreeMap<String, String>);

impl Held {
    /// A tab's view opened (`cfg` from [`read_session`]).
    pub fn hold(&mut self, root: &str, cfg: &Config) {
        if let Some(url) = close_url(root, cfg) {
            self.0.insert(url, cfg.interact_token.clone().unwrap_or_default());
        }
    }

    /// A tab closed: the close request of its view, once.
    pub fn release(&mut self, root: &str, cfg: &Config) -> Option<(String, String)> {
        let url = close_url(root, cfg)?;
        self.0.remove_entry(&url)
    }

    /// The page is hidden for good (`pagehide`; `persisted`: kept in the back-forward cache, it
    /// may come back, so its views stay): the close requests of every view still held.
    pub fn page_hidden(&mut self, persisted: bool) -> Vec<(String, String)> {
        if persisted {
            return Vec::new();
        }
        std::mem::take(&mut self.0).into_iter().collect()
    }
}

/// The MCP endpoint of workspace `ws` for the page's commands: the workspace's session
/// (`/w/<ws>/mcp`), or a document view's own (`/w/<ws>/mcp/view/<view>`).
pub fn mcp_url(ws: &str, doc_view: Option<&str>) -> String {
    match doc_view {
        Some(v) => format!("/w/{ws}/mcp/view/{v}"),
        None => format!("/w/{ws}/mcp"),
    }
}

/// The download URL of workspace file `rel` (`/w/<ws>/files/<rel>`, each segment
/// percent-encoded): the exports the page hands to the user. `None` for a path that leaves the
/// workspace (`..`, an absolute path, a drive) or is empty.
pub fn file_url(ws: &str, rel: &str) -> Option<String> {
    let rel = rel.replace('\\', "/");
    let segs: Vec<&str> = rel.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
    if segs.is_empty() || rel.starts_with('/') || segs.iter().any(|s| *s == ".." || s.contains(':')) {
        return None;
    }
    let mut out = format!("/w/{ws}/files");
    for s in segs {
        out.push('/');
        out.push_str(&bicraft_env::encode::url_part(s));
    }
    Some(out)
}

/// The server's cap on document views per user (`view.limits.views_per_user` of a snapshot).
pub fn views_per_user(snap: &Value) -> Option<usize> {
    let n = snap.pointer("/view/limits/views_per_user")?.as_u64()?;
    usize::try_from(n.min(1024)).ok()
}

/// Coalesces refetches: one request at a time, and one more after it when something changed
/// meanwhile (a burst of events is one fetch, never a queue).
#[derive(Debug, Default)]
pub struct Refetch {
    busy: bool,
    again: bool,
}

impl Refetch {
    /// A change was seen: `true` when the caller should fetch now.
    pub fn want(&mut self) -> bool {
        if self.busy {
            self.again = true;
            false
        } else {
            self.busy = true;
            true
        }
    }

    /// A fetch ended: `true` when the caller should fetch again.
    pub fn done(&mut self) -> bool {
        if self.again {
            self.again = false;
            true
        } else {
            self.busy = false;
            false
        }
    }
}

/// The reconnection delay of the event stream after `failures` failures in a row (0.5 s
/// doubling to 15 s, as the HTML page).
pub fn backoff_ms(failures: u32) -> u32 {
    500u32.saturating_mul(1u32 << failures.min(5)).min(15_000)
}

/// How often a document in a tab behind the one shown says that it is still open, for a server that
/// closes a document view left unused for `idle_secs` (`view.limits.view_idle_secs` of a
/// snapshot): well before that, and before the minute after which a full workspace gives the
/// place of an unused view to somebody else.
pub fn touch_ms(idle_secs: u64) -> u32 {
    let third = idle_secs.saturating_mul(1000) / 3;
    u32::try_from(third).unwrap_or(u32::MAX).clamp(1_000, 45_000)
}

/// Whether the snapshot's document has edits that are not saved.
pub fn unsaved(snap: &Value) -> bool {
    let kinds = ["/dirty/model", "/dirty/report", "/dirty/queries"];
    kinds
        .iter()
        .any(|k| snap.pointer(k).and_then(Value::as_bool) == Some(true))
}

/// Whether a document view the server lost is opened again in its place: always while it held no
/// edit, and with edits (`unsaved`) where the server keeps a journal of them (`recovers`), since the
/// file then offers them again (docs/dev/recovery.md). Else the tab says that they are lost.
pub fn opens_again(unsaved: bool, recovers: bool) -> bool {
    !unsaved || recovers
}

/// How long what the window asks of a document waits for its view, looked at this often (ms).
pub const OPENING_WAIT_MS: u32 = 30_000;
pub const OPENING_LOOK_MS: u32 = 50;

/// Whether command `id` changes the open file, or writes it: one this build does not know may.
pub fn edits(id: &str) -> bool {
    use bicraft_ui::registry::{Effect, find};
    // (what the other session left is asked of the new one)
    !id.starts_with("recovery.") && find(id).is_none_or(|c| c.effect == Effect::Mutating)
}

/// Whether the file has edits that are not saved once command `id` is done, as far as its name says.
pub fn leaves_unsaved(id: &str) -> bool {
    edits(id) && !matches!(id, "file.save" | "file.save_as" | "project.new")
}

/// What becomes of something asked of a document whose view was being opened: sent once the view is `there`;
/// refused, nothing done, where it is not, or where it would change or save the file without the edits the view
/// before held (`edits_lost`).
pub fn asked_while_opening(there: bool, edits_lost: bool) -> Result<(), String> {
    match (there, edits_lost) {
        (false, _) => Err("the file is not open again on the server yet: nothing was done, try again".into()),
        (true, true) => Err(
            "the server closed this file, which is open again as it was last saved: nothing was done; recover the edits that were not saved, then do this again"
                .into(),
        ),
        (true, false) => Ok(()),
    }
}

/// Whether the server keeps a journal of unsaved edits (`view.limits.recovery`).
pub fn recovers(snap: &Value) -> bool {
    snap.pointer("/view/limits/recovery").and_then(Value::as_bool) == Some(true)
}

/// The server's time before it closes an unused document view (`view.limits.view_idle_secs`).
pub fn view_idle_secs(snap: &Value) -> Option<u64> {
    snap.pointer("/view/limits/view_idle_secs")?.as_u64()
}

/// How long a PDF to print may take to load in its frame before it is saved instead: what is
/// loaded is in the page's memory already.
pub const PRINT_WAIT_MS: i32 = 10_000;

/// The file's own name in a workspace path.
pub fn file_name(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

/// Whether the page stops the browser's own action for a key press (`code` is the physical key,
/// `KeyN`): F5 alone (the browser's reload; the app's Refresh or Reload, docs/dev/browser-app.md "Keyboard in the
/// browser") and Alt+N (the app's New in a browser, which never hands Ctrl+N to a page).
/// Ctrl+F5, Shift+F5 and Ctrl+R still reload the page. F6, Ctrl+F6 and with Shift too are the
/// window's sections (Firefox moves the focus out of the page), Ctrl+M a new page (Firefox mutes the
/// tab) and Alt+Q the palette.
pub fn stops_browser_key(key: &str, code: &str, ctrl: bool, shift: bool, alt: bool, meta: bool) -> bool {
    let none = !ctrl && !shift && !alt && !meta;
    (key == "F5" && none)
        || (code == "KeyN" && alt && !ctrl && !shift && !meta)
        || (code == "KeyQ" && alt && !ctrl && !shift && !meta)
        // Ctrl+D is Duplicate (the browser's bookmark dialog otherwise)
        || (matches!(code, "KeyD" | "KeyM") && ctrl && !shift && !alt)
        || (code == "KeyD" && meta && !shift && !alt)
        || (key == "F6" && !alt && !meta)
}

/// Whether the press is Ctrl+F or Ctrl+H (Find, Replace), the app's where it has a text to search
/// ([`bicraft_ui::keyboard::finds`]) and the browser's elsewhere.
pub fn is_find_key(key: &str, ctrl: bool, shift: bool, alt: bool, meta: bool) -> bool {
    matches!(key, "f" | "F" | "h" | "H") && (ctrl || meta) && !shift && !alt
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file saved without the edits its lost view held, or a command sent with no view to go to, would be a
    /// loss nobody is told of.
    #[test]
    fn what_is_asked_while_a_view_opens_again_is_sent_to_it_or_refused() {
        assert_eq!(asked_while_opening(true, false), Ok(()));
        let (nowhere, lost) = (asked_while_opening(false, false), asked_while_opening(true, true));
        assert!(nowhere.is_err() && lost.is_err() && nowhere != lost);
        for id in [
            "file.save",
            "measure.add",
            "edit.undo",
            "model.refresh",
            "of.a.later.build",
        ] {
            assert!(edits(id), "{id}");
        }
        for id in ["recovery.list", "recovery.apply", "dax.evaluate", "query.preview"] {
            assert!(!edits(id), "{id}");
        }
        assert!(
            leaves_unsaved("measure.add") && !leaves_unsaved("file.save") && !leaves_unsaved("dax.evaluate")
        );
    }

    #[test]
    fn a_readers_actions_go_in_turn_and_once_more_in_a_new_view() {
        let act = |n: u32| serde_json::json!({"action": "slicer_toggle", "value": n});
        let changed = serde_json::json!({"changed": true});
        let mut t = Turns::default();
        assert!(t.add(act(1)), "nobody was sending");
        assert!(!t.add(act(2)), "the first is on its way");
        assert_eq!(t.take_next(), Some(act(1)));
        t.answered(&act(1), &changed);
        assert_eq!(t.take_next(), Some(act(2)));
        t.answered(&act(2), &serde_json::json!({"changed": false}));
        assert_eq!(t.take_next(), None);
        // the view is gone when the third arrives; the fourth waits behind it
        assert!(t.add(act(3)));
        let third = t.take_next().unwrap();
        t.lost(third);
        assert!(!t.add(act(4)));
        assert_eq!(t.again(), [act(1)], "what changed nothing is not done again");
        assert_eq!(
            (t.take_next(), t.take_next(), t.take_next()),
            (Some(act(3)), Some(act(4)), None)
        );
        // toggles with some missing would give another state: none is done again
        for n in 0..MAX_AGAIN as u32 {
            t.answered(&act(n), &changed);
        }
        assert!(t.again().is_empty());
        t.answered(&act(5), &changed);
        t.forget();
        assert!(t.again().is_empty(), "another reader's");
    }
    use serde_json::json;

    const V: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn download_urls_stay_in_the_workspace() {
        assert_eq!(
            file_url("sales", "out/Report 1.pdf").as_deref(),
            Some("/w/sales/files/out/Report%201.pdf")
        );
        assert_eq!(file_url("s", "é.csv").as_deref(), Some("/w/s/files/%C3%A9.csv"));
        for bad in ["", "/", "../x.pdf", "a/../../x", "/etc/passwd", "C:/x.pdf", "c:x"] {
            assert_eq!(file_url("s", bad), None, "{bad}");
        }
    }

    #[test]
    fn the_answer_of_open_in_desktop_is_read() {
        let cfg = Config::default();
        assert_eq!(url("/", &Route::OpenInDesktop, &cfg), "/api/open-in-desktop");
        let ok = json!({"ok": true, "path": "C:/r/Shop.pbip", "unsaved": true}).to_string();
        assert_eq!(
            opened(200, ok.as_bytes()),
            Ok(("C:/r/Shop.pbip".to_string(), true))
        );
        let why = "nothing to open: save the session as a .pbix or .pbip file first";
        let refused = json!({"ok": false, "error": why}).to_string();
        assert_eq!(opened(409, refused.as_bytes()), Err(why.to_string()));
        // never a success without the server's yes
        for (status, body) in [
            (200, refused.as_str()),
            (500, ok.as_str()),
            (200, "{}"),
            (502, ""),
        ] {
            assert!(opened(status, body.as_bytes()).is_err(), "{status} {body}");
        }
    }

    /// The loader of the page listens for the event the app sends when it cannot start.
    #[test]
    fn the_loader_hears_that_the_app_cannot_start() {
        let boot = include_str!("../../../crates/view/src/webui/boot.js");
        assert!(boot.contains(&format!("addEventListener(\"{NO_START_EVENT}\"")));
        assert_eq!(NO_START_WHY, "data-why");
        assert!(boot.contains("dataset.why"));
    }

    #[test]
    fn an_export_offers_only_its_own_download_route() {
        let ok = json!({"download": format!("api/download/{V}"), "name": "dir/Sales.csv"});
        assert_eq!(offered(&ok), Some((V.to_string(), "Sales.csv".to_string())));
        let unnamed = json!({"download": format!("api/download/{V}")});
        assert_eq!(offered(&unnamed).map(|o| o.1).as_deref(), Some("export"));
        for bad in [
            json!({"download": "/w/s/files/x.csv"}),
            json!({"download": format!("https://elsewhere/api/download/{V}")}),
            json!({"download": "api/download/0123"}),
            json!({"download": format!("api/download/{V}/../../files")}),
            json!({"rows": 3}),
        ] {
            assert_eq!(offered(&bad), None, "{bad}");
        }
        let server = Config {
            view: Some(V.into()),
            ..Config::default()
        };
        assert_eq!(
            url("/w/s/view/", &Route::Download(V), &server),
            format!("/w/s/view/api/download/{V}?v={V}")
        );
    }

    /// The page and the app agree on where the report's words go, in a live region and a part that
    /// is hidden from sight only: `display: none` or `aria-hidden` would hide it from a screen
    /// reader too.
    #[test]
    fn the_app_page_has_room_for_the_report_in_words() {
        let page = include_str!("../../../crates/view/src/webui/app.html");
        let tag = |id: &str| {
            let at = page.find(&format!("id=\"{id}\"")).unwrap();
            let start = page[..at].rfind('<').unwrap();
            &page[start..at + page[at..].find('>').unwrap()]
        };
        for id in [
            WORDS_ID,
            WORDS_STATUS_ID,
            WORDS_FOCUS_ID,
            WORDS_REPORT_ID,
            WORDS_WINDOW_ID,
        ] {
            assert!(
                !tag(id).contains("aria-hidden") && !tag(id).contains("hidden"),
                "{id}"
            );
        }
        assert!(tag(WORDS_STATUS_ID).contains("aria-live=\"polite\""));
        assert!(tag(WORDS_FOCUS_ID).contains("aria-live=\"assertive\""));
        let style = page.split_once(&format!("#{WORDS_ID} {{")).unwrap().1;
        let style = style.split_once('}').unwrap().0;
        assert!(
            !style.contains("display") && !style.contains("visibility"),
            "{style}"
        );
    }

    #[test]
    fn a_readers_refused_credentials_end_the_access_and_failures_do_not() {
        let refused = |status, body: Value| read_state(status, body.to_string().as_bytes()).unwrap_err();
        let gone = json!({"error": {"code": -31010, "message": "this view expired: reload the page"}});
        let closed = json!({"error": {"code": WORKSPACE_NOT_FOUND, "message": "no such workspace"}});
        let revoked = json!({"error": {"code": -31001, "message": "embed token revoked"}});
        for f in [refused(401, revoked.clone()), refused(404, closed)] {
            assert!(access_ended(&f, true), "{f}");
            assert!(!access_ended(&f, false), "an editor keeps the window: {f}");
        }
        for f in [
            refused(404, gone),
            refused(503, json!({"error": "busy"})),
            refused(429, json!({"error": "too many requests"})),
            Failure::Network("offline".into()),
        ] {
            assert!(!access_ended(&f, true), "{f}");
        }
        assert_eq!(
            read_session(401, revoked.to_string().as_bytes()),
            Err(Refusal::Unauthorized)
        );
    }

    #[test]
    fn the_workspace_of_the_page() {
        assert_eq!(workspace_of("/w/sales/view/app/").as_deref(), Some("sales"));
        assert_eq!(workspace_of("/w/sales/view/app"), Some("sales".into()));
        for none in [
            "/app/",
            "/",
            "/w/../view/app/",
            "/w/sales/files/",
            "/w/a b/view/app/",
            "",
        ] {
            assert_eq!(workspace_of(none), None, "{none}");
        }
    }

    #[test]
    fn config_from_the_page() {
        let c = Config::from_meta(|n| match n {
            "bicraft-interact-token" => Some(V.into()),
            "bicraft-view-id" => Some(format!(" {V} ")),
            "bicraft-open-token" => Some("\"><script>".into()),
            _ => None,
        });
        assert_eq!(c.interact_token.as_deref(), Some(V));
        assert_eq!(c.view.as_deref(), Some(V));
        assert_eq!(c.open_token, None);
        assert_eq!(c.control_token, None);
        let c = Config::from_meta(|n| (n == "bicraft-control-token").then(|| V.into()));
        assert_eq!(c.control_token.as_deref(), Some(V));
        assert_eq!(Config::from_meta(|_| Some(String::new())), Config::default());
    }

    /// A token shaped like the server's for `ws` and `file` (its signature is not checked here).
    fn token_for(ws: &str, file: &str) -> String {
        token_of(&serde_json::json!({"v": 1, "ws": ws, "file": file, "access": "reader", "jti": "1"}))
    }

    fn token_of(payload: &Value) -> String {
        let b64: String = bicraft_env::encode::base64(payload.to_string().as_bytes())
            .trim_end_matches('=')
            .chars()
            .map(|c| match c {
                '+' => '-',
                '/' => '_',
                c => c,
            })
            .collect();
        format!("bce_{b64}.c2ln")
    }

    #[test]
    fn a_renewal_is_taken_only_from_an_allowed_origin_for_the_same_report() {
        let allowed =
            embed_origins("https://intranet.example.com http://localhost:8080 *  javascript:x HTTPS://UP");
        assert_eq!(
            allowed,
            vec!["https://intranet.example.com", "http://localhost:8080"]
        );
        let origin = "https://intranet.example.com";
        let current = token_for("sales", "reports/sales.pbip");
        let renewed = token_for("sales", "reports/sales.pbip");
        assert_eq!(
            embed_scope(&current),
            Some(("sales".into(), "reports/sales.pbip".into()))
        );
        let msg = |t: &str| serde_json::json!({"type": RENEW_MESSAGE, "token": t}).to_string();
        assert_eq!(
            renewal(origin, &msg(&renewed), &allowed, Some(&current)),
            Ok(Some(renewed.clone()))
        );
        // not a renewal: ignored
        for other in ["", "\"hello\"", "{\"type\": \"something-else\"}", "[1]"] {
            assert_eq!(
                renewal(origin, other, &allowed, Some(&current)),
                Ok(None),
                "{other}"
            );
        }
        // another origin (a scheme, a port, a subdomain apart), or no origin
        for bad in [
            "https://evil.example.com",
            "http://intranet.example.com",
            "https://intranet.example.com:8443",
            "https://a.intranet.example.com",
            "null",
            "",
        ] {
            assert!(
                renewal(bad, &msg(&renewed), &allowed, Some(&current)).is_err(),
                "{bad}"
            );
        }
        assert!(renewal(origin, &msg(&renewed), &[], Some(&current)).is_err());
        // another file, another workspace, or not a token
        for bad in [
            token_for("sales", "reports/other.pbip"),
            token_for("hr", "reports/sales.pbip"),
            "bce_bm90IGpzb24.c2ln".to_string(),
            "abc".to_string(),
        ] {
            assert!(
                renewal(origin, &msg(&bad), &allowed, Some(&current)).is_err(),
                "{bad}"
            );
        }
        // a frame without a token renews nothing
        assert!(renewal(origin, &msg(&renewed), &allowed, None).is_err());
    }

    #[test]
    fn a_renewed_token_is_the_same_readers_but_for_its_id_and_its_times() {
        let of = |id: u64, more: Value| {
            let mut p = serde_json::json!({"v": 1, "ws": "sales", "file": "a.pbip", "access": "reader",
                "iat": id, "exp": id + 900, "jti": id.to_string(), "roles": ["East"], "user": null});
            for (k, v) in more.as_object().unwrap() {
                p[k] = v.clone();
            }
            token_of(&p)
        };
        let first = of(1, serde_json::json!({}));
        assert!(same_reader(&first, &of(2, serde_json::json!({}))));
        // (another language of the words is no other reader, and one that is none is not taken)
        let german = of(2, serde_json::json!({"lang": "de-DE"}));
        assert!(same_reader(&first, &german));
        assert_eq!(embed_language(&german).as_deref(), Some("de-DE"));
        assert_eq!(embed_language(&first), None);
        for bad in ["", "d", "de\r\nX: y", "de DE", &"d".repeat(40)] {
            assert_eq!(
                embed_language(&of(2, serde_json::json!({"lang": bad}))),
                None,
                "{bad:?}"
            );
        }
        for other in [
            serde_json::json!({"roles": ["West"]}),
            serde_json::json!({"roles": []}),
            serde_json::json!({"user": "ana@example.com"}),
            serde_json::json!({"custom_data": "42"}),
            serde_json::json!({"export": ["pdf"]}),
        ] {
            assert!(!same_reader(&first, &of(2, other.clone())), "{other}");
        }
        assert!(!same_reader("abc", "abc"), "not tokens");
    }

    #[test]
    fn the_embed_page_reads_its_token_and_its_events() {
        assert_eq!(api_root("/w/sales/view/embed/"), "/w/sales/view/");
        assert_eq!(api_root("/w/sales/view/embed"), "/w/sales/view/");
        assert!(is_embed("/w/sales/view/embed/"));
        assert!(!is_embed("/w/sales/view/app/"));
        assert!(!is_embed("/w/embed/view/app/"));
        let t = "bce_eyJ2IjoxfQ.c2ln-_";
        assert_eq!(embed_token(&format!("#token={t}")).as_deref(), Some(t));
        assert_eq!(embed_token(&format!("#a=1&token={t}")).as_deref(), Some(t));
        for bad in [
            "",
            "#token=",
            "#token=abc.def",
            "#token=bce_a.b.c",
            "#token=bce_a b.c",
            "#x=bce_a.b",
        ] {
            assert_eq!(embed_token(bad), None, "{bad}");
        }
        let mut r = EventReader::default();
        assert!(r.push(b"retry: 1000\n\n: keepalive\n\nevent: snap").is_empty());
        let got = r.push(b"shot\ndata: {\"a\":1}\n\nevent: snapshot\ndata: x\n");
        assert_eq!(got, vec![("snapshot".to_string(), "{\"a\":1}".to_string())]);
        assert_eq!(r.push(b"\n").len(), 1);
    }

    #[test]
    fn urls_relative_to_the_page() {
        assert_eq!(api_root("/app/"), "/");
        assert_eq!(api_root("/app/index.html"), "/");
        assert_eq!(api_root("/app"), "/");
        assert_eq!(api_root("/w/sales/view/app/"), "/w/sales/view/");
        assert_eq!(api_root("/prefix/w/a/view/app/index.html"), "/prefix/w/a/view/");
        assert_eq!(api_root("/elsewhere"), "/");
        assert_eq!(api_root(""), "/");
        let local = Config::default();
        assert_eq!(url("/", &Route::State, &local), "/api/state");
        assert_eq!(url("/", &Route::Asset("ab12"), &local), "/api/asset/ab12");
        let server = Config {
            view: Some(V.into()),
            ..Config::default()
        };
        assert_eq!(
            url("/w/s/view/", &Route::Interact, &server),
            format!("/w/s/view/api/interact?v={V}")
        );
        assert_eq!(
            url("/w/s/view/", &Route::Events, &server),
            format!("/w/s/view/api/events?v={V}")
        );
        assert_eq!(workspace_of("/w/sales/view/app/").as_deref(), Some("sales"));
        assert_eq!(workspace_of("/app/"), None);
        assert_eq!(workspace_of("/w/../view/app/"), None);
        assert!(limit(&Route::State) > limit(&Route::Asset("x")));
        assert_eq!(url("/", &Route::ControlEvents, &local), "/api/control/events");
        assert_eq!(url("/", &Route::ControlReply, &local), "/api/control/reply");
        assert!(wants_webgl("?webgl") && wants_webgl("?a=1&webgl=1"));
        assert!(!wants_webgl("") && !wants_webgl("?nowebgl") && !wants_webgl("?x=webgl"));
    }

    #[test]
    fn the_address_names_the_report_shown_and_gives_it_back() {
        let q = with_report("?lang=fr&report=old.pbix&page=Two&webgl", "nord/Été & co=1.pbix");
        assert_eq!(asked_report(&q).as_deref(), Some("nord/Été & co=1.pbix"));
        assert!(q.starts_with("?lang=fr&webgl&") && !q.contains("page=") && !q.contains("old"));
        let link = report_link("https://bi.example.com", "/w/shops/view/app/", "nord/a b.pbix");
        let (path, search) = link.split_at(link.find('?').unwrap());
        assert_eq!(path, "https://bi.example.com/w/shops/view/app/");
        assert_eq!(asked_report(search).as_deref(), Some("nord/a b.pbix"));
        assert_eq!(asked_report(""), None);
        for bad in [
            "?report=",
            "?report=../x.pbix",
            "?report=%2Fetc%2Fx",
            "?reports=a.pbix",
            "?report=%",
        ] {
            assert_eq!(asked_report(bad), None, "{bad}");
        }
    }

    #[test]
    fn an_event_says_which_state_it_is_of() {
        let of = |data: &str| event_at(data);
        assert_eq!(of(r#"{"revision":1,"seq":1,"at":"3.4"}"#).as_deref(), Some("3.4"));
        assert_ne!(of(r#"{"revision":1,"seq":1}"#), of(r#"{"revision":1,"seq":2}"#));
        // data still to come: asked for again each time
        assert_eq!(of(r#"{"revision":1,"seq":1,"at":null}"#), None);
        assert_eq!(of("no event"), None);
        // the HTML page takes its places among the same ones
        let html = include_str!("../../../crates/view/src/page.html");
        for n in PLACES {
            assert!(html.contains(&format!("'{PLACE_NAME} {n}'")), "{n}");
        }
    }

    #[test]
    fn answers() {
        assert_eq!(read_state(200, b"{\"a\":1}").unwrap(), json!({"a": 1}));
        assert_eq!(read_state(200, b"null").unwrap(), Value::Null);
        assert!(matches!(read_state(404, b""), Err(Failure::ViewGone)));
        assert!(matches!(read_state(401, b""), Err(Failure::Unauthorized)));
        assert!(matches!(read_state(200, b"{"), Err(Failure::Protocol(_))));
        assert!(wording(&Failure::ViewGone).contains("reload the page"));
        assert_eq!(
            read_interaction(200, br#"{"ok": true, "result": {"page": "p2"}}"#).unwrap(),
            json!({"page": "p2"})
        );
        let refused = read_interaction(400, br#"{"ok": false, "error": "no such visual"}"#).unwrap_err();
        assert!(refused.contains("no such visual"), "{refused}");
        let forbidden =
            read_interaction(403, br#"{"ok": false, "error": "missing or wrong token"}"#).unwrap_err();
        assert!(
            forbidden.contains("403") && forbidden.contains("token"),
            "{forbidden}"
        );
        assert!(read_interaction(200, b"not json").is_err());
        assert_eq!(
            inline_snapshot(r#"{"revision":1,"seq":2,"snapshot":{"x":1}}"#),
            Some(json!({"x": 1}))
        );
        assert_eq!(inline_snapshot(r#"{"revision":1,"seq":2}"#), None);
        assert_eq!(inline_snapshot("garbage"), None);
        assert_eq!(
            views_behind(r#"{"revision":1,"seq":2,"behind":["a","b"]}"#),
            ["a", "b"]
        );
        for none in [r#"{"revision":1,"seq":2}"#, "garbage", r#"{"behind":7}"#] {
            assert!(views_behind(none).is_empty(), "{none}");
        }
        assert_eq!(
            role(&json!({"view": {"role": "editor"}})).as_deref(),
            Some("editor")
        );
        assert_eq!(role(&json!({})), None);
    }

    #[test]
    fn document_views() {
        assert_eq!(
            session_body("reports/a \"b\".pbix"),
            r#"{"file":"reports/a \"b\".pbix"}"#
        );
        let ok = format!(r#"{{"version":1,"view":"{V}","token":"{V}","access":"editor","file":"a.pbix"}}"#);
        let d = read_session(200, ok.as_bytes()).unwrap();
        assert_eq!(d.cfg.view.as_deref(), Some(V));
        assert_eq!(d.cfg.interact_token.as_deref(), Some(V));
        assert_eq!(d.access, "editor");
        // the server's limit and a busy server: a message for the tab strip
        let limit = read_session(
            429,
            br#"{"error":{"code":-31001,"message":"too many open files: at most 8 per user"}}"#,
        );
        assert!(
            matches!(&limit, Err(Refusal::Limit(m)) if m.contains("at most 8")),
            "{limit:?}"
        );
        assert!(matches!(read_session(503, b"{}"), Err(Refusal::Limit(_))));
        // anything else is an error of the tab
        assert!(
            matches!(read_session(409, br#"{"error":{"message":"the file cannot be opened"}}"#), Err(Refusal::Error(m)) if m.contains("cannot be opened"))
        );
        assert_eq!(read_session(401, b""), Err(Refusal::Unauthorized));
        assert!(matches!(
            read_session(200, br#"{"view":"x","token":"y"}"#),
            Err(Refusal::Error(_))
        ));
        assert!(matches!(read_session(200, b"garbage"), Err(Refusal::Error(_))));
        let cfg = d.cfg;
        assert_eq!(
            close_url("/w/s/view/", &cfg),
            Some(format!("/w/s/view/api/close?v={V}"))
        );
        assert_eq!(close_url("/w/s/view/", &Config::default()), None);
        assert_eq!(mcp_url("s", None), "/w/s/mcp");
        assert_eq!(mcp_url("s", Some(V)), format!("/w/s/mcp/view/{V}"));
        assert_eq!(
            views_per_user(&json!({"view": {"limits": {"views_per_user": 3}}})),
            Some(3)
        );
        assert_eq!(views_per_user(&json!({"view": {}})), None);
        // a tab behind the one shown is used well before its view is closed or given away
        let idle = view_idle_secs(&json!({"view": {"limits": {"view_idle_secs": 90}}})).unwrap();
        assert!(u64::from(touch_ms(idle)) < idle * 1000 / 2);
        assert!(touch_ms(1800) < 60_000 && touch_ms(u64::MAX) < 60_000 && touch_ms(0) > 0);
        assert!(unsaved(&json!({"dirty": {"model": false, "report": true}})));
        assert!(!unsaved(&json!({"dirty": {"model": false}})) && !unsaved(&Value::Null));
    }

    #[test]
    fn a_hidden_page_releases_the_views_it_holds() {
        let view = |c: &str| Config {
            interact_token: Some(c.repeat(32)),
            view: Some(c.repeat(32)),
            ..Config::default()
        };
        let close = |c: &str| (format!("/w/s/view/api/close?v={}", c.repeat(32)), c.repeat(32));
        let (a, b) = (view("a"), view("b"));
        let mut held = Held::default();
        held.hold("/w/s/view/", &a);
        held.hold("/w/s/view/", &b);
        held.hold("/w/s/view/", &Config::default());
        // a closed tab's view is released once, by the tab
        assert_eq!(held.release("/w/s/view/", &a), Some(close("a")));
        assert_eq!(held.release("/w/s/view/", &a), None);
        // a page kept for the back button may come back: its views stay
        assert!(held.page_hidden(true).is_empty());
        // a page that goes releases what is left, once
        assert_eq!(held.page_hidden(false), vec![close("b")]);
        assert!(held.page_hidden(false).is_empty());
    }

    #[test]
    fn refetches_coalesce() {
        let mut r = Refetch::default();
        assert!(r.want());
        assert!(!r.want() && !r.want());
        // one more fetch for the whole burst, then idle
        assert!(r.done());
        assert!(!r.done());
        assert!(r.want());
        assert!(!r.done());
        assert_eq!(backoff_ms(0), 500);
        assert_eq!(backoff_ms(1), 1000);
        assert_eq!(backoff_ms(40), 15_000);
    }

    #[test]
    fn the_page_keeps_f5_and_alt_n() {
        assert!(stops_browser_key("F5", "F5", false, false, false, false));
        assert!(
            stops_browser_key("d", "KeyD", true, false, false, false),
            "Ctrl+D duplicates"
        );
        assert!(
            !stops_browser_key("D", "KeyD", true, true, false, false),
            "Ctrl+Shift+D is the browser's"
        );
        assert!(
            !stops_browser_key("F5", "F5", true, false, false, false),
            "Ctrl+F5 reloads"
        );
        assert!(
            !stops_browser_key("F5", "F5", false, true, false, false),
            "Shift+F5 reloads"
        );
        assert!(
            !stops_browser_key("r", "KeyR", true, false, false, false),
            "Ctrl+R reloads"
        );
        assert!(stops_browser_key("n", "KeyN", false, false, true, false));
        assert!(
            stops_browser_key("Dead", "KeyN", false, false, true, false),
            "Option+N on a Mac"
        );
        assert!(
            !stops_browser_key("n", "KeyN", true, false, false, false),
            "Ctrl+N is the browser's"
        );
        assert!(
            !stops_browser_key("n", "KeyN", false, false, false, false),
            "typing n"
        );
        // Firefox takes these from the page otherwise
        for (ctrl, shift) in [(false, false), (false, true), (true, false), (true, true)] {
            assert!(stops_browser_key("F6", "F6", ctrl, shift, false, false));
        }
        assert!(stops_browser_key("q", "KeyQ", false, false, true, false));
        assert!(
            !stops_browser_key("q", "KeyQ", true, false, false, false),
            "Ctrl+Q quits"
        );
        assert!(stops_browser_key("m", "KeyM", true, false, false, false));
        assert!(
            !stops_browser_key("m", "KeyM", false, false, false, true),
            "Cmd+M minimizes on a Mac"
        );
    }

    #[test]
    fn the_session_url_names_the_page() {
        let v = "0123456789abcdef0123456789abcdef";
        assert_eq!(
            session_url("/w/a/view/", Some(v)),
            format!("/w/a/view/api/session?v={v}")
        );
        assert_eq!(session_url("/w/a/view/", Some("x&y")), "/w/a/view/api/session");
        assert_eq!(session_url("/", None), "/api/session");
    }

    #[test]
    fn relayed_control_requests() {
        let (seq, r, doc) = control_event(r#"{"seq":7,"request":{"id":1,"method":"ui.inspect"}}"#).unwrap();
        assert_eq!(
            (seq, r.method.as_str(), r.id.clone(), doc),
            (7, "ui.inspect", serde_json::json!(1), None)
        );
        // addressed to a document view: its file's tab
        let (_, _, doc) =
            control_event(r#"{"seq":9,"request":{"method":"ui.inspect"},"doc":"reports/a.pbix"}"#).unwrap();
        assert_eq!(doc.as_deref(), Some("reports/a.pbix"));
        let Err(Some((10, _))) = control_event(r#"{"seq":10,"request":{"method":"m"},"doc":5}"#) else {
            panic!("a bad doc is refused")
        };
        // a request that is not one: the reply to send, with its seq
        let Err(Some((seq, reply))) = control_event(r#"{"seq":8,"request":{"id":1}}"#) else {
            panic!("refused")
        };
        assert_eq!(seq, 8);
        assert_eq!(reply["ok"], false);
        for junk in [
            "",
            "[]",
            "{\"request\":{}}",
            "{\"seq\":\"x\",\"request\":{}}",
            "{\"seq\":1}",
        ] {
            assert!(matches!(control_event(junk), Err(None)), "{junk}");
        }
        let body: Value = serde_json::from_str(&control_reply(3, &serde_json::json!({"ok": true}))).unwrap();
        assert_eq!(body, serde_json::json!({"seq": 3, "reply": {"ok": true}}));
    }
}
