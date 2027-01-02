//! The live viewer in server mode (docs/dev/web-deployment.md, "The pages on a server"; docs/dev/auth.md, "The
//! viewer in a browser"): `bicraft-cli serve` serves the viewer page of each workspace at `/w/<id>/view/`, with the
//! same `Host` check, authentication and ACL as the MCP endpoint.
//!
//! | Request | Answer |
//! |---|---|
//! | `GET /w/<id>/view` | 308 to `/w/<id>/view/` |
//! | `GET /w/<id>/view/` | the page, with a new private view (id and interaction token embedded) |
//! | `GET /w/<id>/view/app/` | the browser app (docs/dev/browser-app.md, "Serving") with a new private view, as the
//! page; its files under `app/` |
//! | `GET /w/<id>/view/embed/` | the browser app for another site's frame: no credential, framed only by the `--embed-origin` origins; it signs in with an embed token (docs/dev/embedding.md) |
//! | `POST …/api/session` | bearer or proxy credentials only: a new private view for a native client, `{version, view, token, access}` |
//! | `POST /w/<id>/view/embed-token` | an owner's: a new embed token, `{token, expires_at, expires_in, id}` (docs/dev/embedding.md) |
//! | `POST /w/<id>/view/embed-revoke` | an owner's: revokes an embed token by `{token}` or `{id}` and closes its views |
//! | `GET /w/<id>/view/embed-tokens` | an owner's: the embed tokens this server and the replicas sharing its private folder issued and that are still valid, without the tokens ([`embed_list`]) |
//! | `GET …/api/state?v=<view>` | the view's snapshot (JSON) |
//! | `GET …/api/events?v=<view>` | SSE: an `event: snapshot` whenever the view should refetch |
//! | `GET …/api/asset/<hash>?v=<view>` | an image of the view's snapshot, or its page drawn in high contrast |
//! | `GET …/api/contrast/<page>?v=<view>[&s=<scroll>]` | page `<page>` (0-based) of the view's snapshot drawn in high contrast by the renderer from the reader's scroll positions `s` (#35), with its hit map (`bicraft_view::draw_page`) |
//! | `GET …/api/drawn/<page>?v=<view>` | the same in the page's own colours (report-page tooltips) |
//! | `POST …/api/interact?v=<view>` | a slicer click, a selection, a page change on this view only; a read under its state (`records`, `rows`: See records, a window of a visual's rows) that changes nothing; an export (`export_data`, `export_pdf`) of this view |
//! | `GET …/api/reports?v=<view>` | the reports this reader may open, and no other ([`super::reports`]; `names=1`: without looking at them); `…/api/reports/picture/<name>?v=<view>`: the picture of one |
//! | `GET …/api/download/<id>?v=<view>` | the file an export of this view made (the view's token) |
//! | `POST /w/<id>/view/login` | with a bearer credential: a one-time login URL for a browser |
//! | `GET /w/<id>/view/login/<code>` | sets the viewer's login cookie, then 303 to the page |
//! | `POST …/api/logout?v=<view>` | ends the browser's login (cookie cleared); `{"all": true}`, an owner's: every login of the workspace |
//!
//! **Private views.** Each page load gets its own view state (slicers, selections, page), kept
//! here and bound to the identity that loaded the page; snapshots are computed from a shared
//! session with that state ([`Session::snapshot_view`]), so one viewer's interactions never
//! change another's view, and N viewers cost N small states, not N models. Editors see the
//! editor session (their MCP session, unsaved edits included); readers see the saved state
//! ([`super::readview`]). Nothing here writes the project: interactions are view state only, and
//! there is no open-in-Desktop route (the page offers a download of the saved file through the
//! file route instead).
//!
//! **Exports.** A frame (an embed token's caller) exports only what its token allows: the PDF
//! (and Print), a visual's data, never another export. A visual's Export data and the page's
//! Export to PDF run `visual.export_data` and `report.export_pdf` under the view's own state (its
//! slicers, selections and View as) on the session it reads, through `Session::export_view`: the
//! file comes back to the server, never into the workspace, and is offered to that view only at
//! `api/download/<id>` (10 minutes, a few files per view). A reader's export passes the
//! commands' reader policy first
//! (`Session::reader_check`: read-only without `out`), and the report's Export data setting
//! holds for every role (docs/dev/server-mode.md, "Exports from the viewer").
//!
//! **Browser credentials.** Behind an auth proxy (oauth2-proxy, the primary browser path) every
//! request carries the proxy's identity headers. Without a proxy, a holder of a bearer credential
//! (an API token, an OIDC access token) asks `POST …/view/login` for a one-time URL (60 s, single
//! use) and opens it in the browser: it sets an `HttpOnly`, `SameSite=Lax` cookie (`Secure` when
//! the public URL is `https`, or the server speaks TLS) naming a server-side login (12 h at most, 2 h idle; lost at a
//! restart unless `--viewer-logins-dir` keeps them, [`super::logins`]), valid for that
//! workspace's viewer and the `GET`/`HEAD` file routes only. `POST …/api/logout` ends it.
//!
//! **Embed tokens** (docs/dev/embedding.md): `Authorization: Bearer bce_…` on the view API only
//! ([`embed_caller`]): a reader of the token's one file, through its model roles; `api/session`
//! opens that file's document view whatever the body asks. A token of the same scope handed to
//! the frame later (renewal) takes over the frame's view; an owner revokes a token by its id at
//! `POST /w/<id>/view/embed-revoke` ([`embed_revoke`]), which ends its views at once. The
//! owner's screen of the app sends these three from its view (`?v=<view>` and the view's
//! token), which lets the login cookie sign them ([`embed_admin_route`]).
//!
//! **CSRF.** `POST` routes need the page's interaction token in `X-Bicraft-Token`, and, when the
//! browser sends them, `Origin` equal to the public origin and `Sec-Fetch-Site: same-origin`.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::net::IpAddr;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bicraft_auth::embed::Exports;
use bicraft_auth::{Access, Authenticator, Denial, Identity, ProviderSession};
use bicraft_engine::watch::{data_pending, short_for_now};
use bicraft_engine::{
    Interactions, LiveFor, ServedRoles, Session, SnapshotLimits, SnapshotStamp, Source, UiLanguage,
};
use bicraft_env::encode::is_hex;
use bicraft_http::{Conn, Head, Status};
use serde_json::{Value, json};

use super::logins::{self, Login, MAX_CODES, MAX_LOGINS, Pending};
use super::ops::Reopen;
use super::readview::{Served, Target, ViewError, Views, Way, identity_key};
use super::{Done, Queued, Reject, State, Workspace, public_base, unauthorized};

/// The login cookie's name.
pub const COOKIE: &str = "bicraft_view";
/// A one-time login URL is valid this long.
const CODE_TTL: Duration = Duration::from_secs(60);
/// A login lasts at most this long, and ends after this long unused.
const LOGIN_TTL: Duration = Duration::from_secs(12 * 3600);
const LOGIN_IDLE: Duration = Duration::from_secs(2 * 3600);
/// How often an event stream asks for a refetch while visuals still wait for their data.
const PENDING_POLL: Duration = Duration::from_millis(250);
/// A page asks again for values queried live no sooner than this after it got some.
const LIVE_LEAST: Duration = Duration::from_secs(1);
/// How often an event stream checks for a stop.
pub(super) const STREAM_TICK: Duration = Duration::from_millis(250);
/// How long an event stream looks, at each check, whether its page closed it: one thread looks at them all.
const STREAM_LOOK: Duration = Duration::ZERO;
/// How often an open stream looks again at what let its caller in ([`still_in`]).
const STREAM_RECHECK: Duration = Duration::from_secs(1);
/// How long a stream lasts when only a new request can check its caller (an OIDC token, a
/// proxy's headers): the page opens the next one.
const STREAM_LIFE: Duration = Duration::from_secs(3600);
/// A view unused for this long may be dropped when the workspace has too many.
const VIEW_IDLE_MS: u64 = 3_600_000;

/// Most bytes of serialized snapshots kept per workspace ([`KeptSnapshots`]); the least
/// recently used go first, and a snapshot over a quarter of it is not kept.
const KEPT_BYTES: usize = 16 << 20;

/// Images of a session's snapshot, by content hash.
pub(super) type AssetMap = Arc<HashMap<String, (&'static str, Arc<[u8]>)>>;

/// The views' last snapshots, serialized, by view id (docs/dev/web-deployment.md, "Many readers"): a
/// view asking again while its [`SnapKey`] holds is answered from it, with the session's last
/// command put in fresh, instead of building the snapshot again.
#[derive(Default)]
pub(super) struct KeptSnapshots {
    by_view: HashMap<String, Kept>,
    bytes: usize,
    tick: u64,
}

/// One view's kept snapshot.
struct Kept {
    key: SnapKey,
    /// The JSON before and after the value of `last_command` (the only part a session's
    /// read-only calls change).
    head: Arc<[u8]>,
    tail: Arc<[u8]>,
    /// The assets of the session it was built on, and their key in `Views::assets`.
    source: String,
    assets: AssetMap,
    drawings: AssetMap,
    used: u64,
}

/// What a view's snapshot was built from: the session's state, the view's own state (its
/// interaction count) and how it reads the session.
#[derive(Clone, PartialEq, Eq)]
struct SnapKey {
    stamp: SnapshotStamp,
    /// The minute, when a filter of the view changes within the day.
    minute: Option<i64>,
    seq: u64,
    served: &'static str,
    editor: bool,
    /// The snapshot offers the owner's embed tokens screen.
    embed_admin: bool,
    /// What the workspace holds, as the snapshot tells an editor.
    storage: Option<u64>,
    /// Another program changed the file.
    outside: bool,
    /// The exports the snapshot says a frame's token allows.
    embed_exports: Option<Exports>,
    doc: bool,
    /// The caller's model roles, user and custom data, whole: no two callers share a snapshot by
    /// a hash.
    roles: Option<ServedRoles>,
    /// The language of its words ([`super::readerlang`]), which the stamp does not hold.
    language: Option<UiLanguage>,
    /// With the pictures of its maps and BIcraft visuals.
    drawn: bool,
}

/// The model as the snapshots of a workspace describe it, serialized: the same bytes for every page of those who see the
/// same, whatever each of them has filtered.
#[derive(Default)]
pub(super) struct KeptModels {
    /// The last asked for at the end.
    kept: Vec<(ModelKey, Arc<[u8]>)>,
}

/// What the description of a model depends on.
#[derive(Clone, PartialEq, Eq)]
struct ModelKey {
    stamp: SnapshotStamp,
    editor: bool,
    embed: bool,
    /// Whole, as in [`SnapKey`].
    roles: Option<ServedRoles>,
    language: Option<UiLanguage>,
}

/// Models kept at most, and their bytes.
const KEPT_MODELS: usize = 8;
const KEPT_MODELS_BYTES: usize = 16 << 20;

impl KeptModels {
    fn get(&mut self, key: &ModelKey) -> Option<Arc<[u8]>> {
        let at = self.kept.iter().position(|(k, _)| k == key)?;
        let found = self.kept.remove(at);
        let bytes = Arc::clone(&found.1);
        self.kept.push(found);
        Some(bytes)
    }

    fn keep(&mut self, key: ModelKey, bytes: Arc<[u8]>) {
        // (a session that changed never comes back to an older state's stamp)
        let same = |k: &ModelKey| {
            ModelKey {
                stamp: key.stamp,
                ..k.clone()
            } == key
        };
        self.kept.retain(|(k, _)| !same(k));
        self.kept.push((key, bytes));
        let size =
            |k: &[(ModelKey, Arc<[u8]>)]| k.iter().map(|(_, b)| b.len()).fold(0, usize::saturating_add);
        while self.kept.len() > KEPT_MODELS || size(&self.kept) > KEPT_MODELS_BYTES {
            self.kept.remove(0);
        }
    }
}

/// A kept snapshot found for a view.
struct Hit {
    head: Arc<[u8]>,
    tail: Arc<[u8]>,
    source: String,
    assets: AssetMap,
    drawings: AssetMap,
}

impl KeptSnapshots {
    fn get(&mut self, vid: &str, key: &SnapKey) -> Option<Hit> {
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        let k = self.by_view.get_mut(vid).filter(|k| k.key == *key)?;
        k.used = tick;
        Some(Hit {
            head: Arc::clone(&k.head),
            tail: Arc::clone(&k.tail),
            source: k.source.clone(),
            assets: Arc::clone(&k.assets),
            drawings: Arc::clone(&k.drawings),
        })
    }

    /// Keeps `kept` as `vid`'s snapshot (its previous one goes), within [`KEPT_BYTES`].
    fn keep(&mut self, vid: &str, kept: Kept) {
        self.drop_view(vid);
        let size = kept.head.len().saturating_add(kept.tail.len());
        if size > KEPT_BYTES / 4 {
            return;
        }
        while self.bytes.saturating_add(size) > KEPT_BYTES {
            let Some(oldest) = self
                .by_view
                .iter()
                .min_by_key(|(_, k)| k.used)
                .map(|(v, _)| v.clone())
            else {
                break;
            };
            self.drop_view(&oldest);
        }
        self.tick = self.tick.wrapping_add(1);
        self.bytes = self.bytes.saturating_add(size);
        self.by_view.insert(
            vid.to_string(),
            Kept {
                used: self.tick,
                ..kept
            },
        );
    }

    fn drop_view(&mut self, vid: &str) {
        if let Some(k) = self.by_view.remove(vid) {
            self.bytes = self
                .bytes
                .saturating_sub(k.head.len().saturating_add(k.tail.len()));
        }
    }
}

/// A snapshot's JSON cut around the value of its `last_command`: the bytes before it, the value,
/// and the bytes after, which joined are `serde_json::to_vec(snap)`. `None` when it has none. `model`: what is
/// written for its `model`.
fn split_snapshot(snap: &Value, model: &[u8]) -> Option<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    let o = snap.as_object()?;
    let mut head = b"{".to_vec();
    let mut last = Vec::new();
    let mut tail = Vec::new();
    let mut found = false;
    for (i, (k, v)) in o.iter().enumerate() {
        let out = if found { &mut tail } else { &mut head };
        if i > 0 {
            out.push(b',');
        }
        serde_json::to_writer(&mut *out, k).ok()?;
        out.push(b':');
        if !found && k == "last_command" {
            found = true;
            serde_json::to_writer(&mut last, v).ok()?;
        } else if k == "model" {
            out.extend_from_slice(model);
        } else {
            serde_json::to_writer(&mut *out, v).ok()?;
        }
    }
    tail.push(b'}');
    found.then_some((head, last, tail))
}

/// One browser page's private view.
pub(super) struct Viewer {
    /// The identity that loaded the page ([`identity_key`], `local` without authentication).
    owner: String,
    /// The page's interaction token (CSRF).
    token: String,
    /// The view state.
    ix: Interactions,
    /// Bumped by this view's own interactions.
    seq: u64,
    /// Held by the interaction that is changing `ix`: one at a time, each from what the one
    /// before left (a browser sends a slicer's click and a page tab's at once).
    turn: Arc<Mutex<()>>,
    /// The last state left visuals without data (the stream asks for a refetch).
    pending: bool,
    /// When the values it queried live hold no more: the stream asks for a refetch, once.
    live_until: Option<Instant>,
    /// The interaction count at which the page shown was sent before the others: the next state
    /// with that count computes what was left.
    first_sent: Option<u64>,
    /// Which session's assets the last state referenced.
    source: String,
    /// The pictures of that state's maps and BIcraft visuals, for the HTML page (`drawn=1`): this
    /// view's alone, as its filters and its reader's roles are.
    drawings: AssetMap,
    /// The disk generation its last state was read at: a file written since is news to it.
    disk_sent: u64,
    last_used: u64,
    /// A document view: the view's own session on one workspace file (an editor's), or the file a
    /// reader's view reads (its saved state). `None`: a page's view, which follows the
    /// workspace's session.
    doc: Option<DocView>,
    /// Event streams open on this view now (a document view with one is never idle).
    streams: usize,
    /// A document view: the app page's view that opened it (`POST …/api/session?v=<page>`), where
    /// the control channel addresses it, and the workspace file it opened (its tab's).
    parent: Option<String>,
    file: Option<String>,
    /// The report its reader went to from the home of a phone, in place of the workspace's
    /// ([`super::reports`]).
    report: Option<Reopen>,
    /// How the reports it showed before were left, by path, where the server keeps none of it
    /// ([`keeps_view`]).
    left: HashMap<String, Interactions>,
    /// The view takes back, then keeps, what its reader left in the report
    /// ([`super::keptviews`]); `None`: it does neither ([`keeps_view`]).
    kept: Option<Return>,
    /// The scope of the embed token that opened it ([`bicraft_auth::embed::EmbedGrant::scope`]):
    /// a token of the same scope may take it over ([`adopt_embed_views`]).
    scope: Option<String>,
}

impl Viewer {
    /// Whether a page shows it now.
    pub(super) fn is_open(&self) -> bool {
        self.streams > 0
    }

    pub(super) fn document(&self) -> Option<&DocView> {
        self.doc.as_ref()
    }
}

/// Where a reader's view is with the state kept from their last visit.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Return {
    /// Not looked up yet: the view has shown no report.
    Awaited,
    /// Looked up: `true` while the view shows what it gave back (until the reader resets it).
    Done(bool),
}

/// What a document view reads (docs/dev/mcp.md, "Document views").
#[derive(Clone)]
pub(super) enum DocView {
    /// An editor's view: a session of its own, opened on the file, edited and saved on its own.
    Edit(Arc<Workspace>),
    /// A reader's view: the saved state of this file (the clean editor session or the shared
    /// read-only copy, [`super::readview`]).
    Read(Reopen),
}

/// The identity a browser login stands for now; `None` when the credential it was made with is
/// gone. A login made with an API token lasts only while that token (same name, same secret) is
/// configured, and takes the token's current groups and roles; one made with an OIDC token lasts
/// until its provider says that the session ended; the other modes are checked when the login is
/// made, and the ACL on every request.
fn current_identity(
    auth: &Authenticator,
    identity: &Identity,
    credential: Option<[u8; 32]>,
    session: Option<&ProviderSession>,
) -> Option<Identity> {
    if session.is_some_and(|s| auth.has_ended(s)) {
        return None;
    }
    if identity.source != bicraft_auth::Source::Token {
        return Some(identity.clone());
    }
    let entry = auth.token(&identity.subject)?;
    if credential != Some(entry.sha256) {
        return None;
    }
    Some(Identity {
        groups: entry.groups,
        roles: entry.roles,
        ..identity.clone()
    })
}

/// The caller of a viewer request.
#[derive(Clone)]
pub(super) struct Caller {
    pub(super) key: String,
    pub(super) access: Access,
    /// The model roles the ACL gives this reader, and its user (docs/dev/auth.md, "Model roles").
    pub(super) roles: Option<ServedRoles>,
    /// The workspace file an embed token opens (docs/dev/embedding.md): the caller reads that file
    /// only, through the embed page's API.
    pub(super) embed: Option<String>,
    /// The embed token's scope ([`bicraft_auth::embed::EmbedGrant::scope`]), given to its views.
    pub(super) embed_scope: Option<String>,
    /// The embed token's expiry (Unix seconds): its event streams end then.
    pub(super) embed_expires: Option<u64>,
    /// What an embed token's reader may export (`None`: not an embed token's caller, whose
    /// exports follow their role and the report).
    pub(super) embed_exports: Option<Exports>,
    /// The language an embed token gives its reader.
    pub(super) embed_lang: Option<String>,
    /// The key names one person or credential: neither a server without authentication, whose
    /// callers are all the same, nor an embed token's frame.
    pub(super) signed_in: bool,
    /// What let a signed-in caller in ([`still_in`]).
    held: Option<Held>,
}

/// What let a signed-in caller in, looked at again while a stream it opened lasts.
#[derive(Clone)]
struct Held {
    identity: Identity,
    /// The SHA-256 of an API token identity's token ([`current_identity`]).
    credential: Option<[u8; 32]>,
    /// The provider's session of an OIDC identity.
    session: Option<ProviderSession>,
    /// The key of the browser login its cookie names.
    login: Option<[u8; 32]>,
}

/// The browser login of workspace `id` that the cookie's key names, used now.
fn login_of(state: &State, auth: &Authenticator, key: &logins::Key, id: &str) -> Option<Held> {
    let now = Instant::now();
    let mut logins = state.logins.lock().unwrap_or_else(|e| e.into_inner());
    if !logins.sessions.contains_key(key) {
        // begun on another replica a moment ago
        logins_kept(state, logins.sync());
    }
    let login = logins.sessions.get(key)?;
    if login.expires <= now || login.idle_until <= now || login.workspace != id {
        return None;
    }
    let (credential, session) = (login.credential, login.session.clone());
    let Some(identity) = current_identity(auth, &login.identity, credential, session.as_ref()) else {
        // what it was made with is gone, and so is the login
        drop(logins);
        logins::change(state, |l, _| {
            let gone = l.end(|k, _| k == key);
            ((), gone > 0)
        });
        return None;
    };
    let write = logins.used(key, now, LOGIN_IDLE);
    drop(logins);
    if write {
        logins::change(state, |_, _| ((), true));
    }
    Some(Held {
        identity,
        credential,
        session,
        login: Some(*key),
    })
}

/// Whether what let `caller` in to workspace `id` still does, for a stream open for `open`: its
/// login has not ended, its API token is still configured, and the ACL still lets it in. What only a
/// new request can say (an OIDC token, a proxy's headers) holds for [`STREAM_LIFE`].
fn still_in(state: &State, caller: &Caller, id: &str, open: Duration) -> bool {
    let (Some(auth), Some(held)) = (&state.config.auth, &caller.held) else {
        return true;
    };
    match held.login {
        Some(key) => {
            let now = Instant::now();
            let logins = state.logins.lock().unwrap_or_else(|e| e.into_inner());
            let lasts = logins
                .sessions
                .get(&key)
                .is_some_and(|l| l.expires > now && l.idle_until > now && l.workspace == id);
            if !lasts {
                return false;
            }
        }
        None if held.identity.source != bicraft_auth::Source::Token && open >= STREAM_LIFE => return false,
        None => {}
    }
    current_identity(auth, &held.identity, held.credential, held.session.as_ref())
        .is_some_and(|identity| auth.access(&identity, id).is_some())
}

/// Whether `caller`'s views keep what they leave in a report between visits: a signed-in
/// reader's (an editor's are their working session).
fn keeps_view(caller: &Caller) -> bool {
    caller.signed_in && caller.embed.is_none() && caller.access < Access::Editor
}

/// The key of what `caller` left in the report `s` has open; `None` when it has none on disk.
fn kept_key(s: &Session, caller: &Caller, id: &str) -> Option<super::keptviews::Key> {
    s.report.as_ref()?;
    let file = source_file(s)?;
    let roles = caller.roles.as_ref();
    Some(super::keptviews::key(&caller.key, id, &file, roles))
}

/// A view's first look at its report: puts back into `ix` what the reader left there on their
/// last visit. `None` when there is no report to look at yet.
fn come_back(state: &State, s: &Session, caller: &Caller, id: &str, ix: &mut Interactions) -> Option<bool> {
    let key = kept_key(s, caller, id)?;
    let kept = state.kept_views.get(&key);
    // (the report may have stopped keeping what readers leave since: what was kept goes)
    if kept.is_some() && !s.keeps_reader_state() {
        state.kept_views.set(key, None);
        return Some(false);
    }
    Some(kept.is_some_and(|k| s.restore_kept(ix, &k)))
}

/// The model roles `identity` reads workspace `id` through (`None`: none, the data as stored).
/// Refused (403) when two of its grants give different `CUSTOMDATA()` texts; the answer and the
/// log name neither.
pub(super) fn served_roles(
    auth: &Authenticator,
    identity: &Identity,
    id: &str,
) -> Result<Option<ServedRoles>, Reject> {
    let roles = auth.model_roles(identity, id);
    let custom_data = auth.custom_data(identity, id).map_err(|_| {
        err(
            Status::Forbidden,
            "two of your grants on this workspace give different custom data, so nothing is shown: ask the server's administrator",
        )
    })?;
    Ok((!roles.is_empty()).then(|| ServedRoles {
        roles,
        user: identity.user_name().to_string(),
        custom_data,
    }))
}

/// `/w/<id>/view` (rest `""`) or `/w/<id>/view/<rest>` (rest starting with `/`).
pub(super) fn route(path: &str) -> Option<(&str, &str)> {
    let after = path.strip_prefix("/w/")?;
    let (id, tail) = after.split_once('/')?;
    if !super::valid_workspace_id(id) {
        return None;
    }
    let rest = tail.strip_prefix("view")?;
    (rest.is_empty() || rest.starts_with('/')).then_some((id, rest))
}

fn err(status: Status, message: &str) -> Reject {
    Reject::plain(status, super::files::FILE_ERROR, message)
}

fn busy(state: &State, why: &str) -> Reject {
    state.metrics.busy.fetch_add(1, Ordering::Relaxed);
    let mut r = Reject::plain(Status::Unavailable, super::WORKSPACE_BUSY, why);
    r.extra.push(("Retry-After", "2".into()));
    r
}

fn view_error(state: &State, e: ViewError) -> Reject {
    match e {
        ViewError::Busy(why) => busy(state, why),
        ViewError::Gone => {
            super::reqlog::outcome("cancelled", Some("cancelled"));
            err(Status::Unavailable, "the reader left")
        }
        ViewError::Failed(why) => err(Status::Conflict, &why),
    }
}

/// The value of the login cookie, when the request carries one.
pub(super) fn cookie(head: &Head) -> Option<&str> {
    head.headers_named("cookie")
        .flat_map(|v| v.split(';'))
        .find_map(|kv| kv.trim().strip_prefix(COOKIE)?.strip_prefix('='))
        .map(str::trim)
}

/// Authenticates a request to workspace `id` like the MCP endpoint does; with `allow_cookie`,
/// a request without credentials may use the viewer's login cookie instead. A workspace the
/// caller may not open answers 404, like a missing one.
pub(super) fn authenticate(
    state: &State,
    peer: IpAddr,
    head: &Head,
    host: &str,
    id: &str,
    allow_cookie: bool,
) -> Result<Caller, Reject> {
    let Some(auth) = &state.config.auth else {
        super::reqlog::caller("local");
        return Ok(Caller {
            key: "local".into(),
            access: state.served_access(Access::Editor),
            roles: None,
            embed: None,
            embed_scope: None,
            embed_expires: None,
            embed_exports: None,
            embed_lang: None,
            signed_in: false,
            held: None,
        });
    };
    let base = public_base(state, auth, host);
    let resource = format!("{base}/w/{id}/mcp");
    super::reqlog::caller("unauthenticated");
    let not_found = || Reject::plain(Status::NotFound, super::WORKSPACE_NOT_FOUND, "no such workspace");
    state.admit_peer(peer).map_err(Reject::for_files)?;
    let held = match auth.authenticate_session(
        peer,
        super::client_cert(),
        |n| head.header(n),
        &[resource, base.clone()],
    ) {
        Ok((identity, session)) => {
            super::reqlog::caller(match identity.label().split(':').next() {
                Some("oidc") => "oidc",
                Some("proxy") => "proxy",
                Some("token") => "token",
                _ => "other",
            });
            let credential = token_hash(&identity, head);
            Held {
                identity,
                credential,
                session,
                login: None,
            }
        }
        Err(Denial::Missing) if allow_cookie && cookie(head).is_some() => {
            let value = cookie(head).unwrap_or_default();
            let found = is_hex(value, 64)
                .then(|| login_of(state, auth, &bicraft_auth::tokens::digest(value), id))
                .flatten();
            let Some(held) = found else {
                state.auth_failed(peer);
                return Err(unauthorized(
                    auth,
                    &Denial::Missing,
                    &format!("{base}{}/w/{id}/mcp", super::RESOURCE_METADATA_PATH),
                )
                .for_files());
            };
            super::reqlog::caller("cookie");
            held
        }
        Err(d) => {
            state.auth_failed(peer);
            return Err(unauthorized(
                auth,
                &d,
                &format!("{base}{}/w/{id}/mcp", super::RESOURCE_METADATA_PATH),
            )
            .for_files());
        }
    };
    let key = identity_key(&held.identity);
    state.admit_identity(&key).map_err(Reject::for_files)?;
    let access = state.served_access(auth.access(&held.identity, id).ok_or_else(not_found)?);
    let roles = served_roles(auth, &held.identity, id)?;
    Ok(Caller {
        key,
        access,
        roles,
        embed: None,
        embed_scope: None,
        embed_expires: None,
        embed_exports: None,
        embed_lang: None,
        signed_in: true,
        held: Some(held),
    })
}

/// The SHA-256 of the API token the request of a token identity carries.
fn token_hash(identity: &Identity, head: &Head) -> Option<[u8; 32]> {
    (identity.source == bicraft_auth::Source::Token)
        .then(|| head.header("authorization").and_then(bicraft_auth::bearer_hash))
        .flatten()
}

/// The viewer routes an embed token reaches (docs/dev/embedding.md): its view's API, nothing else.
fn embed_route(rest: &str) -> bool {
    matches!(
        rest,
        "/api/session"
            | "/api/close"
            | "/api/state"
            | "/api/events"
            | "/api/interact"
            | bicraft_view::first::ROUTE
    ) || rest.starts_with(DOWNLOAD_ROUTE)
        || rest.starts_with(bicraft_view::CONTRAST_ROUTE)
        || rest.starts_with(bicraft_view::DRAWN_ROUTE)
        || rest.starts_with("/api/asset/")
        || rest.starts_with(bicraft_view::FONT_ROUTE)
}

/// The caller of a request carrying an embed token (`Authorization: Bearer bce_…`) on a server
/// with embed tokens on; `None` for any other request, which authenticates as usual. The token
/// must be valid for workspace `id` (401 or 403 otherwise, with a coarse reason), and reaches
/// only its view's API ([`embed_route`], 403 elsewhere), and not revoked (401). The caller is a
/// reader of the token's file, through the token's model roles and user, keyed by the token's id
/// (never by its value). A request naming a view (`?v=`) that an earlier token of the same scope
/// opened takes it over ([`adopt_embed_views`]): the frame was handed a renewed token.
fn embed_caller(
    state: &State,
    peer: IpAddr,
    head: &Head,
    id: &str,
    rest: &str,
) -> Option<Result<Caller, Reject>> {
    let key = state.config.auth.as_ref()?.embed_key()?;
    let mut values = head.headers_named("authorization");
    let value = values.next()?;
    if values.next().is_some() {
        // two credentials: the usual authentication refuses them
        return None;
    }
    let (scheme, token) = value.trim().split_once(' ')?;
    let token = token.trim();
    if !scheme.eq_ignore_ascii_case("bearer") || !bicraft_auth::embed::is_embed_token(token) {
        return None;
    }
    super::reqlog::caller("embed");
    Some((|| {
        state.admit_peer(peer).map_err(Reject::for_files)?;
        let deny = |d: bicraft_auth::embed::EmbedDenial| {
            state.auth_failed(peer);
            let status = if d.status() == 403 {
                Status::Forbidden
            } else {
                Status::Unauthorized
            };
            let mut r = Reject::plain(status, super::UNAUTHORIZED, d.describe());
            if status == Status::Unauthorized {
                r.extra
                    .push(("WWW-Authenticate", "Bearer error=\"invalid_token\"".to_string()));
            }
            r
        };
        let grant = bicraft_auth::embed::verify(key, token, id).map_err(deny)?;
        sync_revoked(state);
        if state.embed_lists.is_revoked(id, &grant.id) {
            return Err(deny(bicraft_auth::embed::EmbedDenial::Revoked));
        }
        if !embed_route(rest) {
            return Err(err(
                Status::Forbidden,
                "an embed token opens its report's view only",
            ));
        }
        let caller_key = embed_key_of(&grant.id);
        state.admit_identity(&caller_key).map_err(Reject::for_files)?;
        let scope = grant.scope();
        if let Some(vid) = head.query_param("v").filter(|v| is_hex(v, 32))
            && let Some(views) = state.views_if_any(id)
        {
            adopt_embed_views(&views, vid, &caller_key, &scope);
        }
        let roles = (!grant.roles.is_empty()).then(|| ServedRoles {
            roles: grant.roles.clone(),
            user: grant.user.clone().unwrap_or_default(),
            custom_data: grant.custom_data.clone(),
        });
        Ok(Caller {
            key: caller_key,
            access: Access::Reader,
            roles,
            embed: Some(grant.file),
            embed_scope: Some(scope),
            embed_expires: Some(grant.expires),
            embed_exports: Some(grant.exports),
            embed_lang: grant.lang,
            signed_in: false,
            // its expiry and its revocation end its views
            held: None,
        })
    })())
}

/// The caller key of the embed token with id `token_id`.
fn embed_key_of(token_id: &str) -> String {
    format!("embed:{token_id}")
}

/// Renewal in the frame (docs/dev/embedding.md): when view `vid` was opened by an embed token whose
/// scope is `scope` and that is not `key`'s, every view and download of that earlier token
/// becomes `key`'s. The view's id is known to its frame only, and the new token opens the same
/// file the same way, so this hands nothing the new token could not open itself.
fn adopt_embed_views(views: &Views, vid: &str, key: &str, scope: &str) {
    let old = {
        let mut map = views.viewers.lock().unwrap_or_else(|e| e.into_inner());
        let Some(old) = map
            .get(vid)
            .filter(|v| v.owner != key && v.scope.as_deref() == Some(scope))
            .map(|v| v.owner.clone())
        else {
            return;
        };
        for v in map.values_mut().filter(|v| v.owner == old) {
            v.owner = key.to_string();
        }
        old
    };
    let mut list = views.downloads.lock().unwrap_or_else(|e| e.into_inner());
    for d in list.iter_mut().filter(|d| d.owner == old) {
        d.owner = key.to_string();
    }
}

/// The route an owner revokes an embed token at.
const EMBED_REVOKE_ROUTE: &str = "/embed-revoke";

/// `POST /w/<id>/view/embed-revoke` (docs/dev/embedding.md, "Revoking a token"): an owner of the
/// workspace, with a bearer credential, the proxy's headers or the viewer's login cookie, revokes
/// one embed token of the workspace, named by `{"token": "bce_…"}` or by `{"id": "<its id>"}`.
/// The token is refused from now on until its expiry (an id alone is kept for the longest life
/// of a token), and the views it opened close at once. Answers `{"revoked": true, "id",
/// "until"}`, or `{"revoked": false, "reason": "expired"}` for a token already expired. 404 when
/// the server has no embed secret, 403 for anyone but an owner, 409 when the list is full.
fn embed_revoke(
    stream: &mut Conn,
    state: &State,
    caller: &Caller,
    head: &Head,
    rest: Vec<u8>,
    host: &str,
    id: &str,
) -> Result<Done, Reject> {
    let (key, o) = owner_asks(stream, state, caller, head, rest, host, "revokes")?;
    let now = bicraft_auth::embed::now_secs();
    let (token_id, until) = match (o.get("token"), o.get("id"), o.len()) {
        (Some(Value::String(t)), None, 1) => match bicraft_auth::embed::verify(key, t, id) {
            Ok(g) => (g.id, g.expires),
            Err(bicraft_auth::embed::EmbedDenial::Expired) => {
                let answer = json!({"revoked": false, "reason": "expired"});
                let _ = bicraft_http::write_response(
                    stream,
                    Status::Ok,
                    "application/json; charset=utf-8",
                    &[("Cache-Control", "no-store")],
                    answer.to_string().as_bytes(),
                );
                return Ok(Done::Answered);
            }
            Err(d) => return Err(err(Status::BadRequest, d.describe())),
        },
        (None, Some(Value::String(i)), 1) if bicraft_auth::embed::valid_id(i) => {
            // a token lives at most this long, its issue time up to the clock leeway ahead
            let longest = bicraft_auth::embed::MAX_TTL_SECS.saturating_add(60);
            (i.clone(), now.saturating_add(longest))
        }
        _ => {
            return Err(err(
                Status::BadRequest,
                "the body is {\"token\": \"bce_…\"} or {\"id\": \"<the token's id>\"}",
            ));
        }
    };
    let saved = state
        .embed_lists
        .revoke(id, &token_id, until)
        .map_err(|e| err(Status::Conflict, &e))?;
    lists_kept(state, saved);
    close_embed_views(state, id, &token_id);
    let answer = json!({"revoked": true, "id": token_id, "until": until});
    let _ = bicraft_http::write_response(
        stream,
        Status::Ok,
        "application/json; charset=utf-8",
        &[("Cache-Control", "no-store")],
        answer.to_string().as_bytes(),
    );
    Ok(Done::Answered)
}

/// Closes the views the embed token `token_id` of workspace `id` opened: their event streams end
/// with them.
fn close_embed_views(state: &State, id: &str, token_id: &str) {
    let gone: Vec<Viewer> = match state.views_if_any(id) {
        Some(views) => {
            let owner = embed_key_of(token_id);
            let mut map = views.viewers.lock().unwrap_or_else(|e| e.into_inner());
            let ids: Vec<String> = map
                .iter()
                .filter(|(_, v)| v.owner == owner)
                .map(|(k, _)| k.clone())
                .collect();
            let gone = ids.iter().filter_map(|k| take_out(&views, &mut map, k)).collect();
            forget_gone(&views, &map);
            drop(map);
            views.wake();
            gone
        }
        None => Vec::new(),
    };
    state.log(
        "info",
        "viewer",
        &format!(
            "an embed token of workspace {id} revoked ({} view(s) closed)",
            gone.len()
        ),
    );
    // their sessions go outside the locks
    drop(gone);
}

/// Takes in the embed tokens other replicas of the server revoked, and closes their views here.
pub(super) fn sync_revoked(state: &State) {
    lists_kept(state, state.embed_lists.sync_revoked());
    for (id, token_id) in state.embed_lists.take_learnt() {
        close_embed_views(state, &id, &token_id);
    }
}

/// Takes in what the other replicas wrote in the shared folder: tokens revoked, sessions their
/// provider ended, logins begun and ended. What this one could not write is tried again.
pub(super) fn sync_folder(state: &State) {
    sync_revoked(state);
    if let Some(auth) = &state.config.auth {
        let dir = state.config.logins_dir.as_deref();
        logins_kept(state, state.signed_out.sync(dir, auth));
    }
    let (read, due) = {
        let mut logins = state.logins.lock().unwrap_or_else(|e| e.into_inner());
        (logins.sync(), logins.due(Instant::now()))
    };
    if due {
        logins::change(state, |_, _| ((), true));
    } else {
        logins_kept(state, read);
    }
}

/// Logs why the logins are not those of the shared folder, once until they are again.
pub(super) fn logins_kept(state: &State, kept: Result<(), String>) {
    if let Some(e) = newly_failed(&state.logins_failed, kept) {
        state.log(
            "warn",
            "viewer",
            &format!("bicraft serve: the viewer logins could not be kept in their folder: {e}"),
        );
    }
}

/// The error, unless `failed` says that it has been told.
fn newly_failed(failed: &std::sync::atomic::AtomicBool, kept: Result<(), String>) -> Option<String> {
    let told = failed.swap(kept.is_err(), Ordering::SeqCst);
    kept.err().filter(|_| !told)
}

/// Logs why a list of embed tokens is not the one in the private folder, once until it is again.
fn lists_kept(state: &State, kept: Result<(), String>) {
    if let Some(e) = newly_failed(&state.embed_lists_failed, kept) {
        state.log(
            "warn",
            "viewer",
            &format!("bicraft serve: the embed token lists could not be shared through their folder: {e}"),
        );
    }
}

/// Whether the server embeds reports (docs/dev/embedding.md): embed tokens or framing origins are
/// configured.
fn embedding(state: &State) -> bool {
    state
        .config
        .auth
        .as_ref()
        .is_some_and(|a| a.embed_key().is_some() || !a.embed_origins().is_empty())
}

/// `GET /w/<id>/view/embed/` and its files: the browser app, with no credential and no view
/// (the page signs in with the embed token its URL fragment holds), framed only by the
/// `--embed-origin` origins. The same answer for any well-formed workspace id: no existence
/// oracle.
fn embed_page(stream: &mut Conn, state: &State, head: &Head, id: &str, rest: &str) -> Result<Done, Reject> {
    if !embedding(state) {
        return Err(err(Status::NotFound, "embedding is not enabled on this server"));
    }
    if head.method != "GET" {
        bicraft_http::respond_status(stream, Status::MethodNotAllowed, &[("Allow", "GET")]);
        return Ok(Done::Answered);
    }
    super::reqlog::view("embed");
    match rest {
        "/embed" => {
            let location = super::readerlang::kept_in(&format!("/w/{id}/view/embed/"), head);
            bicraft_http::respond_status(
                stream,
                Status::PermanentRedirect,
                &[("Location", location.as_str())],
            );
        }
        "/embed/" | "/embed/index.html" => {
            let origins = state
                .config
                .auth
                .as_ref()
                .map(|a| a.embed_origins().to_vec())
                .unwrap_or_default();
            let csp = bicraft_view::webui::embed_content_security_policy(&origins);
            let html = bicraft_view::webui::with_embed_origins(
                &bicraft_view::webui::app_page(None, None, None),
                &origins,
            );
            let _ =
                bicraft_view::webui::write_page_with_policy(stream, &in_language(state, head, html), &csp);
        }
        r => {
            let name = r.trim_start_matches("/embed/");
            match bicraft_view::webui::file(
                name,
                head.header("accept-encoding"),
                head.header("if-none-match"),
                head.query_param("h"),
            ) {
                Some(f) => {
                    let _ = f.write(stream);
                }
                None if !bicraft_view::webui::available() => {
                    let _ = bicraft_view::webui::write_not_bundled(stream);
                }
                None => return Err(err(Status::NotFound, "no such file of the browser app")),
            }
        }
    }
    Ok(Done::Answered)
}

/// What an owner of the workspace asks of its embed tokens, `does` (`issues`, `revokes`): the key
/// that signs them and the JSON object of the request's body.
fn owner_asks<'s>(
    stream: &mut Conn,
    state: &'s State,
    caller: &Caller,
    head: &Head,
    rest: Vec<u8>,
    host: &str,
    does: &str,
) -> Result<(&'s bicraft_auth::embed::EmbedKey, serde_json::Map<String, Value>), Reject> {
    let Some(key) = state.config.auth.as_ref().and_then(|a| a.embed_key()) else {
        return Err(err(
            Status::NotFound,
            "embed tokens are not enabled on this server",
        ));
    };
    if caller.access < Access::Owner {
        return Err(err(
            Status::Forbidden,
            &format!("only an owner of the workspace {does} embed tokens"),
        ));
    }
    let json_type = head.header("content-type").is_some_and(|t| {
        t.split(';')
            .next()
            .is_some_and(|m| m.trim().eq_ignore_ascii_case("application/json"))
    });
    if !json_type {
        return Err(err(Status::UnsupportedMedia, "the body must be application/json"));
    }
    let length = head.content_length.unwrap_or(0);
    if length > MAX_SESSION_BODY {
        return Err(err(Status::PayloadTooLarge, "the body is too large"));
    }
    origin_checks(state, head, host).map_err(|why| err(Status::Forbidden, why))?;
    let body = bicraft_http::read_body(stream, rest, length, state.config.body_deadline)
        .map_err(|status| err(status, status.line()))?;
    let Ok(Value::Object(o)) = serde_json::from_slice::<Value>(&body) else {
        return Err(err(Status::BadRequest, "the body must be a JSON object"));
    };
    Ok((key, o))
}

/// The route an owner asks an embed token from.
const EMBED_TOKEN_ROUTE: &str = "/embed-token";

/// `POST /w/<id>/view/embed-token` (docs/dev/embedding.md): an owner of the workspace, with a bearer
/// credential, the proxy's headers or the viewer's login cookie, asks an embed token for one of
/// its files: `{"file", "ttl_secs"?, "model_roles"?, "user"?, "custom_data"?, "export"?, "lang"?}` answers `{"token",
/// "expires_at", "expires_in", "id", "page"}` (`page`: the frame's address). 404 when the
/// server has no embed secret, 403 for anyone but an owner.
fn embed_token(
    stream: &mut Conn,
    state: &State,
    caller: &Caller,
    head: &Head,
    rest: Vec<u8>,
    host: &str,
    id: &str,
) -> Result<Done, Reject> {
    let (key, o) = owner_asks(stream, state, caller, head, rest, host, "issues")?;
    if o.keys().any(|k| {
        !matches!(
            k.as_str(),
            "file" | "ttl_secs" | "model_roles" | "user" | "custom_data" | "export" | "lang"
        )
    }) {
        return Err(err(
            Status::BadRequest,
            "unknown field: the body takes `file`, `ttl_secs`, `model_roles`, `user`, `custom_data`, `export` and `lang`",
        ));
    }
    let Some(file) = o.get("file").and_then(Value::as_str) else {
        return Err(err(Status::BadRequest, "`file` (a workspace file) is required"));
    };
    let ttl_secs = match o.get("ttl_secs") {
        None | Some(Value::Null) => bicraft_auth::embed::DEFAULT_TTL_SECS,
        Some(v) => v
            .as_u64()
            .ok_or_else(|| err(Status::BadRequest, "`ttl_secs` is a number of seconds"))?,
    };
    let roles = match o.get("model_roles") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|r| r.as_str().map(str::to_string))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| err(Status::BadRequest, "`model_roles` is a list of role names"))?,
        Some(_) => return Err(err(Status::BadRequest, "`model_roles` is a list of role names")),
    };
    let user = match o.get("user") {
        None | Some(Value::Null) => None,
        Some(Value::String(u)) => Some(u.clone()),
        Some(_) => return Err(err(Status::BadRequest, "`user` is a name")),
    };
    let custom_data = match o.get("custom_data") {
        None | Some(Value::Null) => None,
        Some(Value::String(d)) => Some(d.clone()),
        Some(_) => return Err(err(Status::BadRequest, "`custom_data` is a text")),
    };
    let exports = match o.get("export") {
        None | Some(Value::Null) => Some(Exports::default()),
        Some(Value::Array(a)) => a
            .iter()
            .map(Value::as_str)
            .collect::<Option<Vec<_>>>()
            .and_then(Exports::from_names),
        Some(_) => None,
    }
    .ok_or_else(|| err(Status::BadRequest, "`export` is a list of \"pdf\" and \"data\""))?;
    // (a language BIcraft has no phrases of says so in the answer, as `--lang` does)
    let language = match o.get("lang") {
        None | Some(Value::Null) => None,
        Some(Value::String(l)) => {
            Some(UiLanguage::parse(l).map_err(|e| err(Status::BadRequest, &format!("`lang`: {e}")))?)
        }
        Some(_) => return Err(err(Status::BadRequest, "`lang` is a language tag (e.g. fr-FR)")),
    };
    let Some(dir) = state.workspace_dir(id) else {
        return Err(err(Status::NotFound, "no such workspace"));
    };
    // the file must be one of the workspace's (its path is checked as a file.open's)
    let cfg = bicraft_engine::ServerConfig::new(&dir).map_err(|e| err(Status::InternalError, &e))?;
    let spec =
        Reopen::from_open_params(&cfg, &json!({"path": file})).map_err(|e| err(Status::BadRequest, &e))?;
    if !dir.join(spec.path()).exists() {
        return Err(err(Status::NotFound, "no such file in the workspace"));
    }
    let request = bicraft_auth::embed::EmbedRequest {
        workspace: id.to_string(),
        file: file.to_string(),
        roles,
        user,
        custom_data,
        exports,
        lang: language.as_ref().map(|l| l.tag().to_string()),
        ttl_secs,
    };
    let issued = bicraft_auth::embed::issue(key, &request).map_err(|e| err(Status::BadRequest, &e))?;
    state.log(
        "info",
        "viewer",
        &format!(
            "an embed token for workspace {id} issued ({ttl_secs} s, {} model role(s))",
            request.roles.len()
        ),
    );
    let listed = bicraft_auth::embed::IssuedToken {
        id: issued.id.clone(),
        file: request.file.clone(),
        roles: request.roles.clone(),
        exports: request.exports,
        expires: issued.expires_at,
    };
    lists_kept(state, state.embed_lists.add(id, listed));
    let mut answer = json!({"token": issued.token, "expires_at": issued.expires_at, "expires_in": ttl_secs,
                            "id": issued.id, "page": embed_page_url(state, host, id)});
    if let Some(note) = language.as_ref().and_then(UiLanguage::not_translated) {
        answer["note"] = json!(note);
    }
    let _ = bicraft_http::write_response(
        stream,
        Status::Ok,
        "application/json; charset=utf-8",
        &[("Cache-Control", "no-store")],
        answer.to_string().as_bytes(),
    );
    Ok(Done::Answered)
}

/// The route an owner lists the issued embed tokens at.
const EMBED_LIST_ROUTE: &str = "/embed-tokens";

/// The three routes of an owner's embed tokens.
fn embed_admin_route(rest: &str) -> bool {
    matches!(rest, EMBED_TOKEN_ROUTE | EMBED_REVOKE_ROUTE | EMBED_LIST_ROUTE)
}

/// The frame's address of workspace `id` (the token goes in its fragment).
fn embed_page_url(state: &State, host: &str, id: &str) -> String {
    format!("{}/w/{id}/view/embed/", expected_origin(state, host))
}

/// `GET /w/<id>/view/embed-tokens` (docs/dev/embedding.md, "The owner's screen"): the tokens of the
/// workspace this server process issued that are still valid, newest first, for an owner:
/// `{"tokens": [{"id", "file", "model_roles", "expires_at"}], "complete", "now",
/// "framed_by", "page"}`. Never a token, a user name or custom data; at most
/// [`bicraft_auth::embed::MAX_ISSUED`] (`complete`: false when some are left out). A token
/// issued with `bicraft-cli serve token embed` is not listed, nor one from before a restart
/// without `--viewer-logins-dir`. 404 when the
/// server has no embed secret, 403 for anyone but an owner.
fn embed_list(
    stream: &mut Conn,
    state: &State,
    caller: &Caller,
    host: &str,
    id: &str,
) -> Result<Done, Reject> {
    let Some(auth) = state.config.auth.as_ref().filter(|a| a.embed_key().is_some()) else {
        return Err(err(
            Status::NotFound,
            "embed tokens are not enabled on this server",
        ));
    };
    if caller.access < Access::Owner {
        return Err(err(
            Status::Forbidden,
            "only an owner of the workspace lists embed tokens",
        ));
    }
    let now = bicraft_auth::embed::now_secs();
    let answer = {
        let (tokens, complete, read) = state.embed_lists.list(id);
        lists_kept(state, read);
        let tokens: Vec<Value> = tokens
            .into_iter()
            .map(|t| {
                json!({"id": t.id, "file": t.file, "model_roles": t.roles,
                       "export": t.exports.names(), "expires_at": t.expires})
            })
            .collect();
        json!({"tokens": tokens, "complete": complete, "now": now,
               "framed_by": auth.embed_origins(), "page": embed_page_url(state, host, id)})
    };
    let _ = bicraft_http::write_response(
        stream,
        Status::Ok,
        "application/json; charset=utf-8",
        &[("Cache-Control", "no-store")],
        answer.to_string().as_bytes(),
    );
    Ok(Done::Answered)
}

/// The origin the server's pages are served from: the public URL, else `http://<Host>`
/// (`https://` when the server speaks TLS).
fn expected_origin(state: &State, host: &str) -> String {
    match &state.config.auth {
        Some(a) => public_base(state, a, host),
        None => format!("{}://{}", state.scheme(), host.to_ascii_lowercase()),
    }
}

/// Serves `/w/<id>/view…`.
#[allow(clippy::too_many_arguments)]
pub(super) fn serve(
    stream: &mut Conn,
    peer: IpAddr,
    state: &State,
    head: &Head,
    body: Vec<u8>,
    host: &str,
    id: &str,
    rest: &str,
) -> Result<Done, Reject> {
    if !state.config.viewer {
        return Err(err(Status::NotFound, "the viewer is disabled on this server"));
    }
    let method = head.method.as_str();
    if rest.is_empty() {
        if method != "GET" && method != "HEAD" {
            bicraft_http::respond_status(stream, Status::MethodNotAllowed, &[("Allow", "GET")]);
            return Ok(Done::Answered);
        }
        let location = super::readerlang::kept_in(&format!("/w/{id}/view/"), head);
        bicraft_http::respond_status(
            stream,
            Status::PermanentRedirect,
            &[("Location", location.as_str())],
        );
        return Ok(Done::Answered);
    }
    if rest == "/login" {
        super::reqlog::view("login");
        return login(stream, peer, state, head, host, id);
    }
    if let Some(code) = rest.strip_prefix("/login/") {
        super::reqlog::view("login");
        return redeem(stream, state, head, host, id, code);
    }
    // the embed page and its files: no credential (docs/dev/embedding.md)
    if rest == "/embed" || rest.starts_with("/embed/") {
        return embed_page(stream, state, head, id, rest);
    }
    // a native client's view (`apps/bicraft-desktop`): bearer credentials or the proxy's headers
    // only, never the browser cookie, so a cross-site form cannot mint a view and its token
    // the owner's screen names its view: then the login cookie may sign these, and the view's
    // token says the request comes from its page
    let from_view = embed_admin_route(rest) && head.query_param("v").is_some();
    let caller = match embed_caller(state, peer, head, id, rest) {
        Some(c) => c?,
        None => authenticate(
            state,
            peer,
            head,
            host,
            id,
            from_view || (rest != "/api/session" && rest != CONTROL_ROUTE && !embed_admin_route(rest)),
        )?,
    };
    // a reader's model roles hold for every snapshot, interaction and export of this request
    let _served = bicraft_engine::served_roles(caller.roles.clone());
    // and so does their language
    let server = state.config.ui_language.as_ref();
    let language = super::readerlang::of_request(head, caller.embed_lang.as_deref(), server);
    let _language = bicraft_engine::reader_language(language.clone());
    super::rwgate::set_caller(super::rwgate::Caller::named(&caller.key, None));
    let Some(dir) = state.workspace_dir(id) else {
        return Err(Reject::plain(
            Status::NotFound,
            super::WORKSPACE_NOT_FOUND,
            "no such workspace",
        ));
    };
    let views = state.views(id);
    purge_doc_views(state, id, &views);
    if from_view {
        let Found { token, .. } = view_of(&views, &caller, head, state.now_ms())?;
        same_origin(state, head, host, &token).map_err(|why| err(Status::Forbidden, why))?;
    }
    let only = |stream: &mut Conn, allowed: &str| -> Option<Result<Done, Reject>> {
        (method != allowed).then(|| {
            bicraft_http::respond_status(stream, Status::MethodNotAllowed, &[("Allow", allowed)]);
            Ok(Done::Answered)
        })
    };
    match rest {
        "/" | "/index.html" => {
            super::reqlog::view("page");
            if let Some(r) = only(stream, "GET") {
                return r;
            }
            // the app is the viewer; its own page makes the private view
            if bicraft_view::webui::opens_app(state.config.viewer_html, head.query_param("ui")) {
                let app = super::readerlang::kept_in(&format!("/w/{id}/view/app/"), head);
                bicraft_view::webui::write_to_app(stream, &app);
                return Ok(Done::Answered);
            }
            opened_as_a_page(head)?;
            page(stream, state, &views, &caller, head)
        }
        "/app" => {
            super::reqlog::view("app");
            let location = super::readerlang::kept_in(&format!("/w/{id}/view/app/"), head);
            bicraft_http::respond_status(
                stream,
                Status::PermanentRedirect,
                &[("Location", location.as_str())],
            );
            Ok(Done::Answered)
        }
        "/app/" | "/app/index.html" => {
            // the browser app (docs/dev/browser-app.md, "Serving"): its own private view, as the HTML page
            super::reqlog::view("app");
            if let Some(r) = only(stream, "GET") {
                return r;
            }
            if !bicraft_view::webui::available() {
                let _ = bicraft_view::webui::write_not_bundled(stream);
                return Ok(Done::Answered);
            }
            opened_as_a_page(head)?;
            let (vid, token) = new_view(state, &views, &caller)?;
            let mut html = bicraft_view::webui::app_page(Some(&token), None, Some(&vid));
            // the control channel's slot: the page takes relayed requests and answers them with
            // its view's token
            if state.config.viewer_control.is_some() {
                html = bicraft_view::webui::with_control(&html, &token);
            }
            let _ = bicraft_view::webui::write_page(stream, &in_language(state, head, html));
            Ok(Done::Answered)
        }
        r if r.starts_with("/app/") => {
            super::reqlog::view("app-file");
            if let Some(r) = only(stream, "GET") {
                return r;
            }
            let name = r.trim_start_matches("/app/");
            match bicraft_view::webui::file(
                name,
                head.header("accept-encoding"),
                head.header("if-none-match"),
                head.query_param("h"),
            ) {
                Some(f) => {
                    let _ = f.write(stream);
                }
                None if !bicraft_view::webui::available() => {
                    let _ = bicraft_view::webui::write_not_bundled(stream);
                }
                None => return Err(err(Status::NotFound, "no such file of the browser app")),
            }
            Ok(Done::Answered)
        }
        "/api/session" => {
            super::reqlog::view("session");
            if let Some(r) = only(stream, "POST") {
                return r;
            }
            let access = match caller.access {
                Access::Owner => "owner",
                Access::Editor => "editor",
                Access::Reader => "reader",
            };
            // with a body naming a file: a document view, a session of its own on that file
            let mut open = doc_params(state, stream, head, body, host)?;
            // model roles filter the file's own data
            if caller.roles.is_some()
                && caller.embed.is_none()
                && let Some(param) = open.as_ref().and_then(crate::tools::other_data)
            {
                return Err(err(
                    Status::Forbidden,
                    &format!(
                        "model roles apply to this identity: it opens a file with its own data, without `{param}`"
                    ),
                ));
            }
            // an embed token opens its own file, and no other
            if let Some(file) = &caller.embed {
                let asked = open.as_ref().and_then(|p| p.get("path")).and_then(Value::as_str);
                if asked.is_some_and(|a| a != file) {
                    return Err(err(Status::Forbidden, "this embed token opens another file"));
                }
                open = Some(json!({"path": file}));
            }
            let body = match open {
                None => {
                    let (vid, token) = new_view(state, &views, &caller)?;
                    json!({"version": 1, "view": vid, "token": token, "access": access})
                }
                Some(params) => {
                    let parent = page_view(&views, &caller, head.query_param("v"));
                    let (vid, token, file) = new_doc_view(state, &views, &caller, id, &dir, &params, parent)?;
                    json!({"version": 1, "view": vid, "token": token, "access": access,
                           "file": file, "limits": limits(state)})
                }
            };
            let _ = bicraft_http::write_response(
                stream,
                Status::Ok,
                "application/json; charset=utf-8",
                &[("Cache-Control", "no-store")],
                body.to_string().as_bytes(),
            );
            Ok(Done::Answered)
        }
        EMBED_TOKEN_ROUTE => {
            super::reqlog::view("embed-token");
            if let Some(r) = only(stream, "POST") {
                return r;
            }
            embed_token(stream, state, &caller, head, body, host, id)
        }
        EMBED_REVOKE_ROUTE => {
            super::reqlog::view("embed-revoke");
            if let Some(r) = only(stream, "POST") {
                return r;
            }
            embed_revoke(stream, state, &caller, head, body, host, id)
        }
        EMBED_LIST_ROUTE => {
            super::reqlog::view("embed-tokens");
            if let Some(r) = only(stream, "GET") {
                return r;
            }
            embed_list(stream, state, &caller, host, id)
        }
        "/api/close" => {
            super::reqlog::view("close");
            if let Some(r) = only(stream, "POST") {
                return r;
            }
            close_view(stream, state, &views, &caller, head, host)
        }
        "/api/logout" => {
            super::reqlog::view("logout");
            if let Some(r) = only(stream, "POST") {
                return r;
            }
            logout(stream, state, &views, &caller, head, body, host, id)
        }
        "/api/state" => {
            super::reqlog::view("state");
            if let Some(r) = only(stream, "GET") {
                return r;
            }
            state_route(stream, state, &views, &caller, head, id, &dir, language)
        }
        bicraft_view::first::ROUTE => {
            super::reqlog::view("first");
            if let Some(r) = only(stream, "GET") {
                return r;
            }
            first_route(stream, state, &views, &caller, head, id, &dir, language)
        }
        "/api/events" => {
            super::reqlog::view("events");
            if let Some(r) = only(stream, "GET") {
                return r;
            }
            events(stream, state, &views, &caller, head, id, peer)
        }
        "/api/interact" => {
            super::reqlog::view("interact");
            if let Some(r) = only(stream, "POST") {
                return r;
            }
            interact(
                stream, state, &views, &caller, head, body, host, id, &dir, language,
            )
        }
        REPORTS_ROUTE => {
            super::reqlog::view("reports");
            if let Some(r) = only(stream, "GET") {
                return r;
            }
            reports(stream, state, &views, &caller, head, id, &dir, language, None)
        }
        r if r.starts_with(PICTURE_ROUTE) => {
            super::reqlog::view("report-picture");
            if let Some(r) = only(stream, "GET") {
                return r;
            }
            let name = r.trim_start_matches(PICTURE_ROUTE);
            reports(
                stream,
                state,
                &views,
                &caller,
                head,
                id,
                &dir,
                language,
                Some(name),
            )
        }
        CONTROL_ROUTE | CONTROL_EVENTS_ROUTE | CONTROL_REPLY_ROUTE => {
            control(stream, state, &views, &caller, head, body, host, id, rest)
        }
        r if r.starts_with(DOWNLOAD_ROUTE) => {
            super::reqlog::view("download");
            if let Some(r) = only(stream, "GET") {
                return r;
            }
            download(
                stream,
                state,
                &views,
                &caller,
                head,
                host,
                r.trim_start_matches(DOWNLOAD_ROUTE),
            )
        }
        r if r.starts_with(bicraft_view::CONTRAST_ROUTE) => {
            super::reqlog::view("contrast");
            if let Some(r) = only(stream, "GET") {
                return r;
            }
            let rest = r.trim_start_matches(bicraft_view::CONTRAST_ROUTE);
            contrast(stream, state, &views, &caller, head, id, &dir, rest, true)
        }
        r if r.starts_with(bicraft_view::DRAWN_ROUTE) => {
            super::reqlog::view("drawn");
            if let Some(r) = only(stream, "GET") {
                return r;
            }
            let rest = r.trim_start_matches(bicraft_view::DRAWN_ROUTE);
            contrast(stream, state, &views, &caller, head, id, &dir, rest, false)
        }
        r if r.starts_with(bicraft_view::FONT_ROUTE) => {
            super::reqlog::view("font");
            if let Some(r) = only(stream, "GET") {
                return r;
            }
            let rest = r.trim_start_matches(bicraft_view::FONT_ROUTE);
            let (status, body) = bicraft_view::font_answer(Some(&state.config.faces), rest);
            let (mime, headers) = (bicraft_view::FONT_MIME, &bicraft_view::FONT_HEADERS);
            let _ = bicraft_http::write_response(stream, status, mime, headers, &body);
            Ok(Done::Answered)
        }
        r if r.starts_with("/api/asset/") => {
            super::reqlog::view("asset");
            if let Some(r) = only(stream, "GET") {
                return r;
            }
            asset(stream, &views, &caller, head, r.trim_start_matches("/api/asset/"))
        }
        _ => {
            // no open-in-Desktop on a server (the page offers a download instead), nothing else
            super::reqlog::view("other");
            Err(err(Status::NotFound, "no such viewer route"))
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The page and the views

/// A page opened as a page. Another site can ask for it as an image or in a frame, signed by the
/// caller's cookie or their auth proxy's: nobody sees the answer, but each would make a view and push
/// out the caller's own. Browsers say what they ask it for (`Sec-Fetch-Dest`); other clients say nothing.
fn opened_as_a_page(head: &Head) -> Result<(), Reject> {
    match head.header("sec-fetch-dest") {
        Some(d) if !d.trim().eq_ignore_ascii_case("document") => Err(err(
            Status::Forbidden,
            "the viewer's page opens in a tab of its own",
        )),
        _ => Ok(()),
    }
}

/// Page `html` told the language it opens in, and whether its address gives it.
fn in_language(state: &State, head: &Head, html: String) -> String {
    let server = state.config.ui_language.as_ref();
    match super::readerlang::of_address(head, server) {
        (Some(language), given) => bicraft_view::with_language(&html, language.tag(), given),
        (None, _) => html,
    }
}

/// Creates a private view for `caller`; returns its id and interaction token.
fn new_view(state: &State, views: &Views, caller: &Caller) -> Result<(String, String), Reject> {
    let (Ok(token), Ok(vid)) = (
        bicraft_auth::tokens::random_hex(16),
        bicraft_auth::tokens::random_hex(16),
    ) else {
        return Err(err(Status::InternalError, "the random generator failed"));
    };
    let now = state.now_ms();
    {
        let mut map = views.viewers.lock().unwrap_or_else(|e| e.into_inner());
        let cap = state.config.max_viewers.max(1);
        let before = map.len();
        map.retain(|_, v| {
            v.doc.is_some() || now.saturating_sub(v.last_used) < VIEW_IDLE_MS.saturating_mul(12)
        });
        // document views have their own caps and expiry (`new_doc_view`, `purge_doc_views`)
        while map.values().filter(|v| v.doc.is_none()).count() >= cap {
            // the least recently used view of the identity that holds the most goes (its page asks to
            // be reloaded): one identity loading pages does not push out the others'
            let mut held: HashMap<&str, usize> = HashMap::new();
            for v in map.values().filter(|v| v.doc.is_none()) {
                let n = held.entry(v.owner.as_str()).or_default();
                *n = n.saturating_add(1);
            }
            let most = held.values().copied().max().unwrap_or(0);
            let Some(oldest) = map
                .iter()
                .filter(|(_, v)| v.doc.is_none() && held.get(v.owner.as_str()) == Some(&most))
                .min_by_key(|(_, v)| v.last_used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            map.remove(&oldest);
        }
        if map.len() < before {
            forget_gone(views, &map);
        }
        map.insert(vid.clone(), Viewer::new(caller, &token, now, None));
    }
    state.metrics.viewer_pages.fetch_add(1, Ordering::Relaxed);
    Ok((vid, token))
}

fn page(
    stream: &mut Conn,
    state: &State,
    views: &Views,
    caller: &Caller,
    head: &Head,
) -> Result<Done, Reject> {
    let (vid, token) = new_view(state, views, caller)?;
    // this page has no way back to the report's own state
    if let Some(v) = views
        .viewers
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_mut(&vid)
    {
        v.kept = None;
    }
    let html = in_language(state, head, bicraft_view::server_page(Some(&token), &vid));
    let _ = bicraft_http::write_response(
        stream,
        Status::Ok,
        "text/html; charset=utf-8",
        &[
            ("Cache-Control", "no-store"),
            (
                "Content-Security-Policy",
                bicraft_view::PAGE_CONTENT_SECURITY_POLICY,
            ),
        ],
        html.as_bytes(),
    );
    Ok(Done::Answered)
}

/// The view named by `?v=`, when it exists and belongs to the caller (another identity's view
/// answers 404 like an unknown one). Returns its state and token.
fn view_of(views: &Views, caller: &Caller, head: &Head, now: u64) -> Result<Found, Reject> {
    let gone = || err(Status::NotFound, "this view expired: reload the page");
    let vid = head.query_param("v").filter(|v| is_hex(v, 32)).ok_or_else(gone)?;
    let mut map = views.viewers.lock().unwrap_or_else(|e| e.into_inner());
    let v = map
        .get_mut(vid)
        .filter(|v| v.owner == caller.key)
        .ok_or_else(gone)?;
    // as its MCP endpoint answers: the session of a former editor holds unsaved edits and exports
    // more than a reader may
    if matches!(v.doc, Some(DocView::Edit(_))) && caller.access < Access::Editor {
        return Err(err(
            Status::Forbidden,
            "this view was opened with editor access, which this identity no longer has: reload it",
        ));
    }
    v.last_used = now;
    Ok(Found {
        vid: vid.to_string(),
        ix: v.ix.clone(),
        seq: v.seq,
        turn: Arc::clone(&v.turn),
        token: v.token.clone(),
        doc: v.doc.clone().or_else(|| v.report.clone().map(DocView::Read)),
        kept: v.kept,
        rest: v.first_sent == Some(v.seq),
    })
}

/// A view found by [`view_of`].
struct Found {
    vid: String,
    ix: Interactions,
    /// The view's interaction count ([`Viewer::seq`]) with that state.
    seq: u64,
    turn: Arc<Mutex<()>>,
    token: String,
    doc: Option<DocView>,
    kept: Option<Return>,
    /// The page shown was sent: the other pages and the checks are next.
    rest: bool,
}

impl Viewer {
    fn new(caller: &Caller, token: &str, now: u64, doc: Option<DocView>) -> Self {
        Viewer {
            owner: caller.key.clone(),
            token: token.to_string(),
            ix: Interactions::default(),
            seq: 0,
            turn: Arc::default(),
            pending: false,
            live_until: None,
            first_sent: None,
            source: String::new(),
            drawings: AssetMap::default(),
            disk_sent: 0,
            last_used: now,
            doc,
            streams: 0,
            parent: None,
            file: None,
            report: None,
            left: HashMap::new(),
            kept: keeps_view(caller).then_some(Return::Awaited),
            scope: caller.embed_scope.clone(),
        }
    }
}

/// What a reader's view reads: the file it opened over MCP, else the workspace's.
fn target_of(views: &Views, caller: &Caller) -> Target {
    match views.reader_file(&caller.key) {
        Some(spec) => Target::File(spec),
        None => Target::Follow,
    }
}

/// A view's snapshot: kept (with the session's last command now), or built (with the key to
/// keep it under, `None` when it cannot be kept).
enum Answer {
    Kept(Hit, Value),
    Built(Box<(Built, Option<SnapKey>, Described)>),
}

/// The model of a snapshot built.
enum Described {
    /// Described for another page before.
    Kept(Arc<[u8]>),
    /// In the snapshot itself, to be kept under the key when there is one.
    Here(Option<ModelKey>),
}

/// The view's snapshot, computed on the session it reads; also the session's assets.
pub(super) struct Built {
    pub(super) snap: Value,
    assets: AssetMap,
    pending: bool,
    /// It may be kept: nothing in it is over by itself.
    lasts: bool,
}

impl Built {
    /// The images of the snapshot, for the renderer.
    pub(super) fn images(&self) -> HashMap<String, Arc<[u8]>> {
        self.assets
            .iter()
            .map(|(k, (_, bytes))| (k.clone(), Arc::clone(bytes)))
            .collect()
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build(
    id: &str,
    s: &Session,
    ix: &Interactions,
    served: &Served,
    editor: bool,
    state: &State,
    doc: bool,
    roles: Option<&ServedRoles>,
    limits: &SnapshotLimits,
    page: Option<usize>,
) -> Built {
    let refused = roles.and_then(|r| {
        let why = s.roles_refused()?;
        state.roles_refused(id, &r.roles, &why);
        Some(why)
    });
    // `page`: the one drawn alone, else those `limits` asks for
    let mut snap = match page {
        Some(i) => s.snapshot_of_pages(ix, limits, &[i]),
        None => s.snapshot_view_with(ix, limits),
    };
    s.background_work();
    let assets: HashMap<String, (&'static str, Arc<[u8]>)> = s
        .snapshot_assets()
        .into_iter()
        .filter_map(|a| {
            let mime = bicraft_view::asset_mime(a.mime)?;
            bicraft_view::valid_asset_id(&a.id).then_some((a.id, (mime, a.bytes)))
        })
        .take(bicraft_view::MAX_ASSETS)
        .collect();
    let pending = data_pending(&snap);
    let lasts = !pending && !short_for_now(&snap);
    rewrite_source(s, &mut snap);
    let file = snap.pointer("/source/path").cloned().unwrap_or(Value::Null);
    if let Some(o) = snap.as_object_mut() {
        // `session`: what the view reads (`view`: a document view's own session); `doc`: a
        // document view; `limits`: the server's caps on document views (the UI's tab cap)
        let session = if doc && editor { "view" } else { served.name() };
        let mut view = json!({"role": if editor { "editor" } else { "reader" }, "session": session,
                              "doc": doc, "limits": self::limits(state)});
        if doc {
            view["file"] = file;
        }
        // a read-only server serves its editors and owners as readers: say so
        if state.config.read_only {
            view["read_only"] = json!(
                "this server is read-only (bicraft-cli serve --read-only): every caller, editors and owners too, is served as a reader of the saved files"
            );
        }
        // the reader's model roles; the saved file holds every row, so it is not offered
        if let Some(r) = roles {
            view["model_roles"] = json!(r.roles);
            // said once, over a report without its pages, rather than in each visual
            if let Some(why) = refused {
                view["roles_refused"] = json!(why);
                if let Some(pages) = o.get_mut("report").and_then(|r| r.get_mut("pages")) {
                    *pages = json!([]);
                }
            }
            if let Some(src) = o.get_mut("source").and_then(Value::as_object_mut) {
                src.insert(
                    "download".into(),
                    json!({"path": null, "unsaved": false,
                           "reason": "model roles apply to you: the file holds every row"}),
                );
            }
        }
        o.insert("view".into(), view);
    }
    Built {
        snap,
        assets: Arc::new(assets),
        pending,
        lasts,
    }
}

/// Drops what is kept for views that are gone: the images no view's snapshot refers to, and the
/// serialized snapshots of closed views (`map`: the workspace's views, locked).
fn forget_gone(views: &Views, map: &HashMap<String, Viewer>) {
    let shown: HashSet<&str> = map.values().map(|v| v.source.as_str()).collect();
    views
        .assets
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|source, _| shown.contains(source.as_str()));
    let mut kept = views.kept.lock().unwrap_or_else(|e| e.into_inner());
    let gone: Vec<String> = kept
        .by_view
        .keys()
        .filter(|k| !map.contains_key(*k))
        .cloned()
        .collect();
    for vid in gone {
        kept.drop_view(&vid);
    }
}

/// Leaves out of a snapshot what is not for a reader: what other callers of the session it is
/// computed on did (the last command and its error, the recovery journal's offers, what the reader
/// of an imported file left out) and the
/// conditions of the filter cards the author hid from readers. A frame (`embed`) shows its report to people the workspace
/// does not know, so it gets no text of how the model is made either: DAX, M, roles and their
/// filters, saved queries and scripts, nor the name of what lies outside its file: the service a
/// thin report's model is on, the sources its rows are read from, the folder's other reports its
/// visuals drill through to.
fn readers_part(snap: &mut Value, embed: bool) {
    if let Some(o) = snap.as_object_mut() {
        for k in ["last_command", "recovery", "import"] {
            o.insert(k.into(), Value::Null);
        }
    }
    if let Some(report) = snap.get_mut("report") {
        shown_cards(report);
        for page in items(report, "pages") {
            shown_cards(page);
            items(page, "visuals").for_each(shown_cards);
        }
    }
    if !embed {
        return;
    }
    if let Some(live) = snap.pointer_mut("/source/live_connection") {
        *live = Value::Null;
    }
    if let Some(error) = snap.get_mut("model_error").filter(|e| !e.is_null()) {
        *error = json!("the report's model cannot be read here");
    }
    if let Some(report) = snap.get_mut("report") {
        for page in items(report, "pages") {
            for visual in items(page, "visuals") {
                let Some(o) = visual.get_mut("interaction").and_then(Value::as_object_mut) else {
                    continue;
                };
                if let Some(list) = o.get_mut("drillthrough").and_then(Value::as_array_mut) {
                    list.retain(|t| t.get("report").is_none_or(Value::is_null));
                    if list.is_empty() {
                        o.remove("drillthrough");
                    }
                }
            }
        }
    }
    for k in ["dax_queries", "tmdl_scripts"] {
        clear(snap.get_mut(k), &["tabs"]);
    }
    if let Some(v) = snap.get_mut("validation").and_then(Value::as_object_mut) {
        v.insert("model".into(), Value::Null);
    }
    let Some(model) = snap.get_mut("model") else {
        return;
    };
    clear(
        Some(&mut *model),
        &[
            "roles",
            "security",
            "functions",
            "expressions",
            "expression_details",
            "data_sources",
        ],
    );
    // when the rows were read, as under model roles (kept_data.rs)
    if let Some(state) = model.get_mut("data_state") {
        *state = json!({"read_at": state.get("read_at")});
    }
    for table in items(model, "tables") {
        for (list, texts) in [
            ("measures", &["expression"][..]),
            (
                "calculation_item_details",
                &["expression", "format_string_expression"][..],
            ),
        ] {
            for x in items(table, list) {
                for k in texts {
                    if let Some(text) = x.get_mut(*k) {
                        *text = json!("");
                    }
                }
            }
        }
        for c in items(table, "columns") {
            if let Some(c) = c.as_object_mut() {
                c.remove("group");
            }
        }
    }
}

/// The objects of list `key` of `v`.
fn items<'a>(v: &'a mut Value, key: &str) -> impl Iterator<Item = &'a mut Value> {
    v.get_mut(key).and_then(Value::as_array_mut).into_iter().flatten()
}

/// Empties lists `keys` of `v`.
fn clear(v: Option<&mut Value>, keys: &[&str]) {
    let Some(v) = v else { return };
    for k in keys {
        if let Some(x) = v.get_mut(*k) {
            *x = json!([]);
        }
    }
}

/// Leaves of `v`'s filter cards hidden from readers only their field and their flags (the app
/// still needs to know that the field has a card, and that it is not to be shown).
fn shown_cards(v: &mut Value) {
    for card in items(v, "filters") {
        if card.get("hidden").and_then(Value::as_bool) == Some(true)
            && let Some(o) = card.as_object_mut()
        {
            o.retain(|k, _| {
                matches!(
                    k.as_str(),
                    "field" | "kind" | "table" | "column" | "type" | "hidden" | "locked"
                )
            });
        }
    }
}

/// The same of the filter overrides in the state an interaction answers with.
fn shown_state(result: &mut Value) {
    let Some(state) = result.get_mut("state") else {
        return;
    };
    for scope in items(state, "bookmark_filters") {
        if let Some(list) = scope.get_mut("filters").and_then(Value::as_array_mut) {
            list.retain(|c| c.get("isHiddenInViewMode").and_then(Value::as_bool) != Some(true));
        }
    }
}

/// See records tells a reader how many filters it applied and left out, not what they say: a
/// condition may be a card the author hid from readers, or a formula of the model.
pub(super) fn readers_records(records: &mut Value) {
    if let Some(query) = records.get_mut("query") {
        *query = json!("");
    }
    for k in ["filters", "not_applied"] {
        for text in items(records, k) {
            *text = json!("");
        }
    }
}

/// Whether `action` is about another report of the workspace: a drillthrough to one, or the arrival
/// of one from there.
fn leaves_the_report(action: &Value) -> bool {
    match action.get("action").and_then(Value::as_str) {
        Some("drillthrough") => action.get("report").is_some_and(|r| !r.is_null()),
        Some("drillthrough_apply") => true,
        _ => false,
    }
}

/// The workspace-relative path of the file `s` has open.
fn source_file(s: &Session) -> Option<String> {
    let root = s.server_config()?.root();
    match s.source.as_ref()? {
        Source::Package { path, .. } | Source::Bim { path } | Source::Project { path, .. } => {
            super::ops::relative(root, path)
        }
    }
}

/// Server mode shows workspace-relative paths only, and the download of the saved file.
fn rewrite_source(s: &Session, snap: &mut Value) {
    let root = s.server_config().map(|c| c.root().to_path_buf());
    let rel = |p: &Path| root.as_deref().and_then(|r| super::ops::relative(r, p));
    let unsaved = s.dirty || s.report_dirty;
    let (path, download) = match &s.source {
        None => (
            None,
            json!({"path": null, "unsaved": unsaved, "reason": "nothing is saved yet"}),
        ),
        Some(Source::Package { path, .. } | Source::Bim { path }) => {
            let r = rel(path);
            (r.clone(), json!({"path": r, "unsaved": unsaved, "reason": null}))
        }
        Some(Source::Project { path, .. }) => (
            rel(path),
            json!({"path": null, "unsaved": unsaved,
                   "reason": "a project is a folder: its files are listed at ../files/"}),
        ),
    };
    if let Some(src) = snap.get_mut("source").and_then(Value::as_object_mut) {
        src.insert("path".into(), json!(path));
        src.insert("download".into(), download);
    }
}

fn source_key(served: &Served, snap: &Value) -> String {
    let path = snap
        .pointer("/source/path")
        .and_then(Value::as_str)
        .unwrap_or_default();
    format!("{}:{path}", served.name())
}

/// A reader waiting for an answer: once their connection is closed, their place in line is left and
/// the visuals evaluated for them stop ([`super::departures`]).
struct Attended {
    watch: Option<super::departures::Watch>,
    _cancel: Option<bicraft_engine::CancelScope>,
}

impl Attended {
    fn new(state: &State, caller: &Caller, stream: &Conn) -> Self {
        let watch = state.departures.watch(stream);
        let gone = watch.as_ref().map(|w| Arc::clone(&w.gone));
        super::rwgate::set_caller(super::rwgate::Caller::named(&caller.key, gone.clone()));
        Attended {
            watch,
            _cancel: gone.map(bicraft_engine::cancel_with),
        }
    }

    /// The reader left: what was evaluated for them may be cut short, and nobody is to be given it.
    fn left(&self) -> bool {
        self.watch.as_ref().is_some_and(|w| w.gone.load(Ordering::SeqCst))
    }
}

/// Runs `f` on the session `caller` views: the editor session for an editor, the read view for
/// a reader.
#[allow(clippy::too_many_arguments)]
fn on_view<R>(
    state: &State,
    views: &Views,
    caller: &Caller,
    id: &str,
    dir: &Path,
    doc: &Option<DocView>,
    f: impl FnOnce(&Session, &Served) -> R,
) -> Result<(R, Served), ViewError> {
    on_view_by(state, views, caller, id, dir, doc, Way::Shared, f)
}

/// [`on_view`] of what may take long: a reader's gives way to a command that waits for the session, and begins again on the
/// saved copy, once, as their questions do.
#[allow(clippy::too_many_arguments)]
fn on_view_giving_way<R>(
    state: &State,
    views: &Views,
    caller: &Caller,
    id: &str,
    dir: &Path,
    doc: &Option<DocView>,
    mut f: impl FnMut(&Session, &Served) -> R,
) -> Result<(R, Served), ViewError> {
    let wanted = super::rwgate::GiveWay::default();
    let first = {
        let _stop = bicraft_engine::stop_with(Arc::clone(&wanted));
        on_view_by(state, views, caller, id, dir, doc, Way::Yielding(&wanted), &mut f)?
    };
    if !wanted.load(Ordering::SeqCst) {
        return Ok(first);
    }
    match on_view_by(state, views, caller, id, dir, doc, Way::Aside, &mut f) {
        // (no copy to be had: beside the others again, however long it takes)
        Err(ViewError::Busy(_)) => on_view_by(state, views, caller, id, dir, doc, Way::Shared, &mut f),
        again => again,
    }
}

#[allow(clippy::too_many_arguments)]
fn on_view_by<R>(
    state: &State,
    views: &Views,
    caller: &Caller,
    id: &str,
    dir: &Path,
    doc: &Option<DocView>,
    way: Way<'_>,
    f: impl FnOnce(&Session, &Served) -> R,
) -> Result<(R, Served), ViewError> {
    match doc {
        // a document view: its own session, or its file's saved state
        Some(DocView::Edit(w)) => {
            let served = Served::Editor;
            return state
                .with_doc(id, w, |s| f(s, &served))
                .map(|r| (r, Served::Editor));
        }
        Some(DocView::Read(spec)) => {
            let target = Target::File(spec.clone());
            return state.with_read_view(id, dir, &target, way, |s, served| f(s.get(), served));
        }
        None => {}
    }
    if caller.access >= Access::Editor {
        let served = Served::Editor;
        state
            .with_editor(id, dir, |s| f(s, &served))
            .map(|r| (r, Served::Editor))
    } else {
        state.with_read_view(id, dir, &target_of(views, caller), way, |s, served| {
            f(s.get(), served)
        })
    }
}

/// `GET …/api/state`: the view's snapshot.
#[allow(clippy::too_many_arguments)]
fn state_route(
    stream: &mut Conn,
    state: &State,
    views: &Views,
    caller: &Caller,
    head: &Head,
    id: &str,
    dir: &Path,
    language: Option<UiLanguage>,
) -> Result<Done, Reject> {
    let Some((bytes, _)) = snapshot_for(stream, state, views, caller, head, id, dir, language)? else {
        return Ok(Done::Cancelled);
    };
    bicraft_view::write_squeezed(stream, head, "application/json; charset=utf-8", &bytes);
    Ok(Done::Answered)
}

/// `GET …/api/first`: the page a phone opens on, drawn, then the view's snapshot ([`bicraft_view::first`]).
/// The picture is drawn from the bytes of that very snapshot: what the reader's roles, filters and language
/// leave out of it is in no picture either. No other view is given it, and it is not kept.
#[allow(clippy::too_many_arguments)]
fn first_route(
    stream: &mut Conn,
    state: &State,
    views: &Views,
    caller: &Caller,
    head: &Head,
    id: &str,
    dir: &Path,
    language: Option<UiLanguage>,
) -> Result<Done, Reject> {
    use bicraft_view::first;
    let asked = |k: &str| head.query_param(k);
    let screen = first::Screen::of(asked("w"), asked("h"), asked("d"), asked("lying") == Some("1"));
    let alone = asked("alone") == Some("1");
    let named = asked("page").map(super::files::percent_decode);
    // (the app turns to the page its address names as soon as it is there: it is turned to before)
    if let Some(Some(name)) = &named
        && screen.is_some()
        && (alone || caller.access < Access::Editor)
    {
        turn_to(state, views, caller, head, id, dir, name.trim())?;
    }
    let Some((bytes, assets)) = snapshot_for(stream, state, views, caller, head, id, dir, language)? else {
        return Ok(Done::Cancelled);
    };
    let images: HashMap<String, Arc<[u8]>> = assets
        .iter()
        .map(|(k, (_, bytes))| (k.clone(), Arc::clone(bytes)))
        .collect();
    let drawn = screen.and_then(|screen| {
        let snap: Value = serde_json::from_slice(&bytes).ok()?;
        // (an editor's window opens on the editing tools, whatever its width)
        let reads = alone || snap.pointer("/view/role").and_then(Value::as_str) == Some("reader");
        // (a page that is not there, or that nobody turned to: the app says so, or turns to it)
        let reads = reads && named.is_none_or(|p| p.is_some_and(|p| first::opens_on(&snap, p.trim())));
        reads
            .then(|| first::draw(&snap, &images, Some(&state.config.faces), screen, alone))
            .flatten()
    });
    let body = first::body(drawn.as_ref(), &bytes, &images);
    bicraft_view::write_squeezed(stream, head, "application/octet-stream", &body);
    Ok(Done::Answered)
}

/// Turns the view a request names to the page `named`, as its reader would by its tab: by the page's name, else
/// by the one shown, as the app finds it. Nothing when it shows it already, or has no such page.
fn turn_to(
    state: &State,
    views: &Views,
    caller: &Caller,
    head: &Head,
    id: &str,
    dir: &Path,
    named: &str,
) -> Result<(), Reject> {
    let Found { vid, turn, doc, .. } = view_of(views, caller, head, state.now_ms())?;
    let _turn = turn.lock().unwrap_or_else(|e| e.into_inner());
    let Found { ix, kept, .. } = view_of(views, caller, head, state.now_ms())?;
    let (turned, _) = on_view(state, views, caller, id, dir, &doc, |s, _| {
        let pages = s.report.as_ref().map_or(&[][..], |r| &r.pages);
        let page = pages
            .iter()
            .find(|p| p.name == named)
            .or_else(|| pages.iter().find(|p| p.display_name.eq_ignore_ascii_case(named)))?;
        let action = json!({"action": "page", "page": page.name});
        let (result, ix, kept) = played(state, s, caller, id, (ix, kept), &action);
        let changed = result.is_ok_and(|v| v.get("changed").and_then(Value::as_bool) == Some(true));
        changed.then_some((ix, kept))
    })
    .map_err(|e| view_error(state, e))?;
    if let Some((ix, kept)) = turned {
        keep_played(views, &vid, ix, kept);
    }
    Ok(())
}

/// `action` on a view whose state is `ix`: its answer, and the state after it, which is what its reader finds
/// on their next visit.
fn played(
    state: &State,
    s: &Session,
    caller: &Caller,
    id: &str,
    (mut ix, mut kept): (Interactions, Option<Return>),
    action: &Value,
) -> (Result<Value, String>, Interactions, Option<Return>) {
    if kept == Some(Return::Awaited)
        && let Some(restored) = come_back(state, s, caller, id, &mut ix)
    {
        kept = Some(Return::Done(restored));
    }
    let r = s.interact_view(&mut ix, action);
    // what the reader leaves now is what they find on their next visit
    if r.is_ok()
        && action.get("action").and_then(Value::as_str) != Some("tooltip")
        && matches!(kept, Some(Return::Done(_)))
        && let Some(key) = kept_key(s, caller, id)
    {
        state.kept_views.set(key, s.kept_state(&ix).as_ref());
    }
    (r, ix, kept)
}

/// Writes the state an action left in the view `vid`.
fn keep_played(views: &Views, vid: &str, ix: Interactions, kept: Option<Return>) {
    let mut all = views.viewers.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(view) = all.get_mut(vid) {
        view.ix = ix;
        view.seq = view.seq.wrapping_add(1);
        view.kept = kept;
    }
}

/// The snapshot of the view a request names, serialized, and its images; `None`: the caller left.
#[allow(clippy::too_many_arguments)]
fn snapshot_for(
    stream: &Conn,
    state: &State,
    views: &Views,
    caller: &Caller,
    head: &Head,
    id: &str,
    dir: &Path,
    language: Option<UiLanguage>,
) -> Result<Option<(Vec<u8>, AssetMap)>, Reject> {
    let Found {
        vid,
        mut ix,
        mut seq,
        doc,
        kept,
        rest,
        ..
    } = view_of(views, caller, head, state.now_ms())?;
    let reader = Attended::new(state, caller, stream);
    // (before the state is read: a save meanwhile is news again)
    let disk = views.disk_generation();
    // the page shown first; what it left is computed when the stream asks again
    let first = SnapshotLimits {
        shown_page_only: !rest,
        validate: rest,
        ..SnapshotLimits::default()
    };
    let mut back = None;
    let editor = match &doc {
        Some(DocView::Edit(_)) => true,
        Some(DocView::Read(_)) => false,
        None => caller.access >= Access::Editor,
    };
    let prefixes = super::paths::workspace_prefixes(dir, &state.root);
    // an owner's app offers the embed tokens screen (the server checks each request again)
    let embed_admin = caller.access >= Access::Owner
        && state
            .config
            .auth
            .as_ref()
            .is_some_and(|a| a.embed_key().is_some());
    // Undo and Redo are offered for the caller's own steps
    let _author = bicraft_engine::author(Some(&caller.key));
    // how full the workspace is, for those who can make room (as last counted: a page does not wait for it)
    let storage = editor
        .then(|| state.quota_of(dir))
        .flatten()
        .map(|q| q.known())
        .map(|u| json!({"used": u.used, "quota": u.quota, "warning": u.warning()}));
    // (values queried live that hold no more are read again, for every page that shows them)
    let session = match &doc {
        Some(DocView::Edit(w)) => {
            if state.renew_live(w, Some(&ix)) {
                views.bump_view(&vid);
            }
            None
        }
        _ => state.checkout_open(id),
    };
    if let Some(w) = session {
        let _queued = Queued(&w.pending);
        if state.renew_live(&w, Some(&ix)) {
            views.bump();
        }
    }
    if views.renew_live_copies(Some(&ix)) {
        views.bump();
    }
    // another program changed the file since the session read it
    let outside = editor
        && match &doc {
            Some(DocView::Edit(w)) => w.changed_outside(),
            _ => state.checkout_open(id).is_some_and(|w| {
                let _queued = Queued(&w.pending);
                w.changed_outside()
            }),
        };
    let mut holds = None;
    // (the HTML page asks for the pictures of what it does not draw)
    let drawn = head.query_param("drawn") == Some("1");
    // the view's kept snapshot while nothing it shows changed, with the last command now; else
    // a new one
    let (answer, served) = on_view_giving_way(state, views, caller, id, dir, &doc, |s, served| {
        if kept == Some(Return::Awaited) && back.is_none() {
            back = come_back(state, s, caller, id, &mut ix);
            seq = seq.wrapping_add(u64::from(back == Some(true)));
        }
        let key = s.snapshot_stamp().map(|stamp| SnapKey {
            stamp,
            minute: s.snapshot_minute(&ix),
            seq,
            served: served.name(),
            editor,
            embed_admin,
            storage: storage.as_ref().map(|s| s["used"].as_u64().unwrap_or(u64::MAX)),
            outside,
            embed_exports: caller.embed_exports,
            doc: doc.is_some(),
            roles: caller.roles.clone(),
            language: language.clone(),
            drawn,
        });
        let hit = key
            .as_ref()
            .and_then(|k| views.kept.lock().unwrap_or_else(|e| e.into_inner()).get(&vid, k));
        let answer = match hit {
            Some(hit) => {
                let mut last = if editor {
                    json!(s.last_command_now())
                } else {
                    Value::Null
                };
                super::paths::scrub(&mut last, &prefixes);
                Answer::Kept(hit, last)
            }
            None => {
                let described = key.as_ref().map(|k| ModelKey {
                    stamp: k.stamp,
                    editor,
                    embed: caller.embed.is_some(),
                    roles: caller.roles.clone(),
                    language: language.clone(),
                });
                // the model was described for another page of the same: it is not once more
                let model = described
                    .as_ref()
                    .and_then(|k| views.models.lock().unwrap_or_else(|e| e.into_inner()).get(k));
                let limits = SnapshotLimits {
                    model: model.is_none(),
                    ..first
                };
                let built = build(
                    id,
                    s,
                    &ix,
                    served,
                    editor,
                    state,
                    doc.is_some(),
                    caller.roles.as_ref(),
                    &limits,
                    None,
                );
                let model = match model {
                    Some(bytes) => Described::Kept(bytes),
                    None => Described::Here(described.filter(|k| s.snapshot_stamp() == Some(k.stamp))),
                };
                // kept only when nothing moved while it was built (a shared call starting the
                // Performance analyzer, midnight)
                let key = key.filter(|k| s.snapshot_stamp() == Some(k.stamp));
                Answer::Built(Box::new((built, key, model)))
            }
        };
        holds = s.live_holds(LiveFor::View(&ix));
        answer
    })
    .map_err(|e| view_error(state, e))?;
    if reader.left() {
        return Ok(None);
    }
    drop(reader);
    let (bytes, source, assets, drawings, pending) = match answer {
        Answer::Kept(hit, last) => {
            state
                .metrics
                .viewer_snapshots_kept
                .fetch_add(1, Ordering::Relaxed);
            let last = serde_json::to_vec(&last).unwrap_or_else(|_| b"null".to_vec());
            let bytes = [&hit.head[..], &last, &hit.tail[..]].concat();
            (bytes, hit.source, hit.assets, hit.drawings, false)
        }
        Answer::Built(made) => {
            let (mut built, key, model) = *made;
            state
                .metrics
                .viewer_snapshots_built
                .fetch_add(1, Ordering::Relaxed);
            if embed_admin && let Some(view) = built.snap.get_mut("view").and_then(Value::as_object_mut) {
                view.insert("embed_tokens".into(), Value::Bool(true));
            }
            if let (Some(storage), Some(view)) = (
                &storage,
                built.snap.get_mut("view").and_then(Value::as_object_mut),
            ) {
                view.insert("storage".into(), storage.clone());
            }
            if outside && let Some(view) = built.snap.get_mut("view").and_then(Value::as_object_mut) {
                view.insert("changed_outside".into(), Value::Bool(true));
            }
            if kept.is_some()
                && let Some(view) = built.snap.get_mut("view").and_then(Value::as_object_mut)
            {
                let restored = back == Some(true) || kept == Some(Return::Done(true));
                view.insert(
                    "kept".into(),
                    json!({"changed": !ix.is_empty(), "restored": restored}),
                );
            }
            if !editor {
                readers_part(&mut built.snap, caller.embed.is_some());
            }
            // a frame's app shows the exports its token allows (the server checks each one again)
            if let Some(x) = caller.embed_exports
                && let Some(view) = built.snap.get_mut("view").and_then(Value::as_object_mut)
            {
                view.insert("embed_export".into(), json!({"pdf": x.pdf, "data": x.data}));
            }
            // the HTML page draws no map and none of BIcraft's visuals: it is sent their pictures
            let drawings = if drawn {
                let images = built.images();
                bicraft_engine::view_drawings::add_drawings(&mut built.snap, &images)
            } else {
                Vec::new()
            };
            let drawings: AssetMap = Arc::new(
                drawings
                    .into_iter()
                    .filter_map(|a| Some((a.id, (bicraft_view::asset_mime(a.mime)?, a.bytes))))
                    .collect(),
            );
            // workspace-relative paths only, in messages too (paths.rs)
            super::paths::scrub(&mut built.snap, &prefixes);
            // a document view's own session has assets of its own (its unsaved images)
            let source = match &doc {
                Some(DocView::Edit(_)) => format!("view:{vid}"),
                _ => source_key(&served, &built.snap),
            };
            let model = match model {
                Described::Kept(bytes) => bytes,
                Described::Here(key) => {
                    let model = built.snap.get("model").unwrap_or(&Value::Null);
                    let bytes: Arc<[u8]> = serde_json::to_vec(model)
                        .unwrap_or_else(|_| b"null".to_vec())
                        .into();
                    let checked = built.snap.pointer("/validation/pending").is_none();
                    if let Some(key) = key.filter(|_| checked && !model.is_null()) {
                        let mut kept = views.models.lock().unwrap_or_else(|e| e.into_inner());
                        kept.keep(key, Arc::clone(&bytes));
                    }
                    bytes
                }
            };
            let bytes = match split_snapshot(&built.snap, &model) {
                Some((before, last, after)) => {
                    let bytes = [&before[..], &last, &after[..]].concat();
                    // visuals still waiting for their data are asked for again
                    if let Some(key) = key.filter(|_| built.lasts) {
                        let kept = Kept {
                            key,
                            head: before.into(),
                            tail: after.into(),
                            source: source.clone(),
                            assets: Arc::clone(&built.assets),
                            drawings: Arc::clone(&drawings),
                            used: 0,
                        };
                        views
                            .kept
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .keep(&vid, kept);
                    }
                    bytes
                }
                None => serde_json::to_vec(&built.snap).unwrap_or_default(),
            };
            (bytes, source, built.assets, drawings, built.pending)
        }
    };
    {
        let mut map = views.viewers.lock().unwrap_or_else(|e| e.into_inner());
        views
            .assets
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(source.clone(), Arc::clone(&assets));
        if let Some(v) = map.get_mut(&vid) {
            v.pending = pending;
            v.disk_sent = disk;
            v.live_until = holds.and_then(|d| Instant::now().checked_add(d.max(LIVE_LEAST)));
            v.first_sent = Some(seq);
            v.source = source;
            v.drawings = drawings;
            // (another request of the view may have looked meanwhile)
            if let Some(restored) = back.filter(|_| v.kept == Some(Return::Awaited)) {
                v.kept = Some(Return::Done(restored));
                if restored {
                    v.ix = ix;
                    v.seq = seq;
                }
            }
        }
        forget_gone(views, &map);
    }
    Ok(Some((bytes, assets)))
}

/// `GET …/api/events`: answers with the head of the stream, then leaves it to the thread that serves them all
/// ([`super::streams`]).
#[allow(clippy::too_many_arguments)]
fn events(
    stream: &mut Conn,
    state: &State,
    views: &Arc<Views>,
    caller: &Caller,
    head: &Head,
    id: &str,
    peer: IpAddr,
) -> Result<Done, Reject> {
    let Found { vid, doc, .. } = view_of(views, caller, head, state.now_ms())?;
    let cap = (state.config.max_connections / 2).max(1);
    let Some(slot) = bicraft_http::Slot::acquire(&state.viewer_streams, cap) else {
        return Err(busy(state, "too many viewer streams; try again"));
    };
    // a page holds its stream for as long as it is open: readers behind one proxy would fill the
    // cap of its address and leave no connection for their requests, so a stream counts for its
    // reader instead
    let Some(own) = StreamsOf::enter(views, caller) else {
        return Err(busy(
            state,
            "you have too many pages of this workspace open; close one",
        ));
    };
    // (its connection is counted twice until this thread, which holds it too, has ended)
    let conn = state.conns.acquire(peer);
    let address = state.conns.exempt(peer);
    let kept = conn.and_then(|c| Some((stream.try_clone().ok()?, c)));
    // a document view with an open stream is in use (never idle-closed), from before its page is told
    let open = StreamOpen::enter(views, &vid);
    if bicraft_http::write_sse_head(stream, &[("X-Accel-Buffering", "no")]).is_err() {
        return Ok(Done::Answered);
    }
    let _ = stream.write_all(b"retry: 1000\n\n");
    let now = Instant::now();
    let mut page = PageStream {
        _open: open,
        _own: own,
        _address: address,
        _conn: None,
        caller: caller.clone(),
        id: id.to_string(),
        doc: doc.is_some(),
        vid,
        views: Arc::clone(views),
        lasts: Lasts::new(),
        sent: None,
        last_event: now,
        last_write: now,
        counter: 0,
    };
    match kept {
        Some((stream, conn)) => {
            page._conn = Some(conn);
            // (released with the stream, by the thread that has it)
            std::mem::forget(slot);
            state.streams.take(stream, page);
            Ok(Done::Kept)
        }
        // at the cap of connections: served here
        None => loop {
            let seen = page.views.seq();
            if !page.step(state, stream) {
                return Ok(Done::Answered);
            }
            page.views.wait_change(seen, STREAM_TICK);
        },
    }
}

/// The open event stream of a page.
pub(super) struct PageStream {
    _open: StreamOpen,
    _own: StreamsOf,
    _address: Option<bicraft_http::Exempt>,
    _conn: Option<bicraft_http::ConnGuard>,
    views: Arc<Views>,
    caller: Caller,
    id: String,
    vid: String,
    /// The page shows a document view.
    doc: bool,
    lasts: Lasts,
    sent: Option<(u64, u64)>,
    last_event: Instant,
    last_write: Instant,
    counter: u64,
}

impl PageStream {
    /// Sends what is due on `stream`; `false`: the stream is over.
    pub(super) fn step(&mut self, state: &State, stream: &mut Conn) -> bool {
        if state.stop.load(Ordering::SeqCst)
            || state.draining.load(Ordering::SeqCst)
            || !self.lasts.check(state, &self.caller, &self.id)
        {
            return false;
        }
        // a page that let go of its stream gives its place back now, not at the second write
        if bicraft_http::Transport::peer_closed(stream, STREAM_LOOK) {
            return false;
        }
        // an embed token's stream ends with the token: the frame asks again, with its renewed
        // token or to be told that its access ended (docs/dev/embedding.md)
        if self
            .caller
            .embed_expires
            .is_some_and(|t| bicraft_auth::embed::now_secs() >= t)
        {
            return false;
        }
        let ws_seq = self.views.seq();
        let own = {
            let mut map = self.views.viewers.lock().unwrap_or_else(|e| e.into_inner());
            map.get_mut(&self.vid).map(|v| {
                if self.doc {
                    v.last_used = state.now_ms();
                }
                let old = v.live_until.take_if(|t| Instant::now() >= *t).is_some();
                (v.seq, v.pending, old)
            })
        };
        let Some((own_seq, pending, old)) = own else {
            return false;
        };
        // a document view refreshes on its own changes and on the files' (saves, uploads), not
        // on every command of the workspace's session
        let now = if self.doc {
            (self.views.disk_generation(), own_seq)
        } else {
            (ws_seq, own_seq)
        };
        let due = old || self.sent != Some(now) || (pending && self.last_event.elapsed() >= PENDING_POLL);
        let message: Option<Vec<u8>> = if due {
            self.counter = self.counter.saturating_add(1);
            self.sent = Some(now);
            self.last_event = Instant::now();
            let behind = written_behind(&self.views, &self.vid);
            // (data still to come, or too old by now, is asked for again whatever the page has)
            let at = (!old && !pending).then(|| format!("{}.{}", now.0, now.1));
            Some(bicraft_view::snapshot_event_with(
                &behind,
                at.as_deref(),
                ws_seq,
                self.counter,
            ))
        } else if self.last_write.elapsed() >= state.config.keepalive {
            Some(b": keepalive\n\n".to_vec())
        } else {
            None
        };
        if let Some(m) = message {
            bicraft_http::note_bytes(u64::try_from(m.len()).unwrap_or(u64::MAX));
            if stream.write_all(&m).and_then(|()| stream.flush()).is_err() {
                return false;
            }
            self.last_write = Instant::now();
        }
        true
    }
}

/// The views of the other documents of the window that shows `vid` whose file was written since their
/// last state: they wait in tabs behind it, without a stream of their own (docs/dev/browser-app.md,
/// "Document tabs").
fn written_behind(views: &Views, vid: &str) -> Vec<String> {
    let map = views.viewers.lock().unwrap_or_else(|e| e.into_inner());
    let Some(shown) = map.get(vid) else {
        return Vec::new();
    };
    let page = shown.parent.as_deref().unwrap_or(vid);
    map.iter()
        .filter(|(k, v)| {
            k.as_str() != vid
                && v.owner == shown.owner
                && (k.as_str() == page || v.parent.as_deref() == Some(page))
        })
        .filter(|(_, v)| match &v.doc {
            // the workspace's own session, whose file is not known here
            None => views.disk_generation() > v.disk_sent,
            Some(DocView::Read(spec)) => views.written_since(spec.path(), v.disk_sent),
            Some(DocView::Edit(w)) => {
                let seen = w.file_seen.lock().unwrap_or_else(|e| e.into_inner());
                seen.as_ref()
                    .is_some_and(|(open, _)| views.written_since(open.path(), v.disk_sent))
            }
        })
        .map(|(k, _)| k.clone())
        .collect()
}

/// An open stream's look at its caller, every [`STREAM_RECHECK`] ([`still_in`]): what let it in may end
/// while the page sends nothing.
struct Lasts {
    opened: Instant,
    checked: std::cell::Cell<Instant>,
}

impl Lasts {
    fn new() -> Self {
        let now = Instant::now();
        Lasts {
            opened: now,
            checked: std::cell::Cell::new(now),
        }
    }

    fn check(&self, state: &State, caller: &Caller, id: &str) -> bool {
        if self.checked.get().elapsed() < STREAM_RECHECK {
            return true;
        }
        self.checked.set(Instant::now());
        still_in(state, caller, id, self.opened.elapsed())
    }
}

/// Event streams one signed-in reader, or one embed token, may hold on a workspace (without
/// authentication every caller is the same one: only the total is capped).
const MAX_STREAMS_PER_READER: usize = 32;

/// An event stream counted for its reader while it is open.
struct StreamsOf {
    views: Arc<Views>,
    reader: Option<String>,
}

impl StreamsOf {
    fn enter(views: &Arc<Views>, caller: &Caller) -> Option<Self> {
        let known = caller.signed_in || caller.embed.is_some();
        let reader = known.then(|| caller.key.clone());
        if let Some(who) = &reader {
            let mut map = views.streams.lock().unwrap_or_else(|e| e.into_inner());
            let n = map.entry(who.clone()).or_insert(0);
            if *n >= MAX_STREAMS_PER_READER {
                return None;
            }
            *n = n.saturating_add(1);
        }
        Some(StreamsOf {
            views: Arc::clone(views),
            reader,
        })
    }
}

impl Drop for StreamsOf {
    fn drop(&mut self) {
        let Some(who) = self.reader.take() else { return };
        let mut map = self.views.streams.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = map.get_mut(&who) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                map.remove(&who);
            }
        }
    }
}

/// Pages drawn (in high contrast, or report-page tooltips) kept per workspace (each view asks
/// again for a new snapshot).
const KEEP_DRAWN: usize = 16;

/// A page drawn in high contrast, or in its own colours, for one view ([`contrast`]), served at
/// `api/asset/<id>` to that view only.
pub(super) struct Drawing {
    id: String,
    vid: String,
    high_contrast: bool,
    png: Arc<[u8]>,
}

/// Answers `GET …/api/contrast/<page>?v=<view>` (`high_contrast`) or `GET
/// …/api/drawn/<page>?v=<view>`: the page of the view's own snapshot (its slicers, selections
/// and page, on the session it reads, with the caller's model roles) drawn by the renderer in
/// high contrast or in its own colours (a report-page tooltip), as `bicraft-cli view` answers
/// `GET /api/contrast/<page>` and `GET /api/drawn/<page>` (docs/dev/viewer.md, "The older HTML page" and "Drill,
/// drillthrough and page tooltips"). Read-only, for readers and editors
/// alike; the image goes to the view that asked, which keeps its latest drawing of each kind.
#[allow(clippy::too_many_arguments)]
fn contrast(
    stream: &mut Conn,
    state: &State,
    views: &Views,
    caller: &Caller,
    head: &Head,
    id: &str,
    dir: &Path,
    rest: &str,
    high_contrast: bool,
) -> Result<Done, Reject> {
    /// Numbers the drawings of this run, so their asset ids differ.
    static DRAWINGS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let page =
        bicraft_view::contrast_page(rest).ok_or_else(|| err(Status::BadRequest, "malformed page index"))?;
    let Found { vid, ix, doc, .. } = view_of(views, caller, head, state.now_ms())?;
    let editor = match &doc {
        Some(DocView::Edit(_)) => true,
        Some(DocView::Read(_)) => false,
        None => caller.access >= Access::Editor,
    };
    let reader = Attended::new(state, caller, stream);
    let (built, _) = on_view_giving_way(state, views, caller, id, dir, &doc, |s, served| {
        build(
            id,
            s,
            &ix,
            served,
            editor,
            state,
            doc.is_some(),
            caller.roles.as_ref(),
            &SnapshotLimits {
                validate: false,
                ..SnapshotLimits::default()
            },
            Some(page),
        )
    })
    .map_err(|e| view_error(state, e))?;
    if reader.left() {
        return Ok(Done::Cancelled);
    }
    drop(reader);
    let assets = built.images();
    let seq = DRAWINGS.fetch_add(1, Ordering::Relaxed);
    let scroll = head.query_param("s");
    let (status, body) = match bicraft_view::draw_page(&built.snap, &assets, seq, page, high_contrast, scroll)
    {
        Ok((body, png)) => {
            if let Some(asset) = body.get("asset").and_then(Value::as_str) {
                let mut drawn = views.drawn.lock().unwrap_or_else(|e| e.into_inner());
                drawn.retain(|d| d.vid != vid || d.high_contrast != high_contrast);
                drawn.push(Drawing {
                    id: asset.to_string(),
                    vid,
                    high_contrast,
                    png: Arc::from(png),
                });
                let extra = drawn.len().saturating_sub(KEEP_DRAWN);
                drawn.drain(..extra);
            }
            (Status::Ok, body)
        }
        // the page shows the message next to the page it draws as usual
        Err((status, message)) => (status, json!({ "error": message })),
    };
    let _ = bicraft_http::write_response(
        stream,
        status,
        "application/json; charset=utf-8",
        &[("Cache-Control", "no-store")],
        body.to_string().as_bytes(),
    );
    Ok(Done::Answered)
}

fn asset(stream: &mut Conn, views: &Views, caller: &Caller, head: &Head, id: &str) -> Result<Done, Reject> {
    if !bicraft_view::valid_asset_id(id) {
        return Err(err(Status::BadRequest, "malformed asset id"));
    }
    let gone = || err(Status::NotFound, "no such asset");
    let vid = head.query_param("v").filter(|v| is_hex(v, 32)).ok_or_else(gone)?;
    let (source, drawings) = {
        let map = views.viewers.lock().unwrap_or_else(|e| e.into_inner());
        map.get(vid)
            .filter(|v| v.owner == caller.key)
            .map(|v| (v.source.clone(), Arc::clone(&v.drawings)))
            .ok_or_else(gone)?
    };
    // the view's page drawn (in high contrast or as a tooltip), else an image of its snapshot
    let drawn = {
        let drawn = views.drawn.lock().unwrap_or_else(|e| e.into_inner());
        drawn
            .iter()
            .find(|d| d.id == id && d.vid == vid)
            .map(|d| Arc::clone(&d.png))
    };
    let drawn = drawn.or_else(|| drawings.get(id).map(|(_, png)| Arc::clone(png)));
    let (mime, bytes) = match drawn {
        Some(png) => ("image/png", png),
        None => {
            let assets = views
                .assets
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&source)
                .map(Arc::clone)
                .ok_or_else(gone)?;
            let (mime, bytes) = assets.get(id).ok_or_else(gone)?;
            (*mime, Arc::clone(bytes))
        }
    };
    let etag = format!("\"{id}\"");
    let matched = head.header("if-none-match").is_some_and(|v| {
        v.split(',')
            .map(|t| t.trim().trim_start_matches("W/"))
            .any(|t| t == etag || t == "*")
    });
    let headers = [
        ("Cache-Control", bicraft_view::ASSET_CACHE_CONTROL),
        ("ETag", etag.as_str()),
        (
            "Content-Security-Policy",
            bicraft_view::ASSET_CONTENT_SECURITY_POLICY,
        ),
        ("Cross-Origin-Resource-Policy", "same-origin"),
        ("Content-Disposition", "inline"),
    ];
    let (status, body): (Status, &[u8]) = if matched {
        (Status::NotModified, &[])
    } else {
        (Status::Ok, &bytes[..])
    };
    let _ = bicraft_http::write_response(stream, status, mime, &headers, body);
    Ok(Done::Answered)
}

/// The request comes from this server's page: the view's token, and, when the browser sends
/// them, `Origin` equal to the public origin and `Sec-Fetch-Site: same-origin`.
fn same_origin(state: &State, head: &Head, host: &str, token: &str) -> Result<(), &'static str> {
    bicraft_http::same_origin(
        head.header(bicraft_view::TOKEN_HEADER),
        token,
        head.header("origin"),
        head.header("sec-fetch-site"),
        |origin| page_origin(state, host, origin),
    )
}

#[allow(clippy::too_many_arguments)]
fn interact(
    stream: &mut Conn,
    state: &State,
    views: &Views,
    caller: &Caller,
    head: &Head,
    rest: Vec<u8>,
    host: &str,
    id: &str,
    dir: &Path,
    language: Option<UiLanguage>,
) -> Result<Done, Reject> {
    let reply = |stream: &mut Conn, status: Status, body: Value| {
        let _ = bicraft_http::write_response(
            stream,
            status,
            "application/json; charset=utf-8",
            &[("Cache-Control", "no-store")],
            body.to_string().as_bytes(),
        );
        Ok(Done::Answered)
    };
    let Found {
        vid,
        mut ix,
        turn,
        token,
        doc,
        mut kept,
        ..
    } = view_of(views, caller, head, state.now_ms())?;
    if let Err(why) = same_origin(state, head, host, &token) {
        super::reqlog::error("forbidden");
        return reply(stream, Status::Forbidden, json!({"ok": false, "error": why}));
    }
    let json_type = head.header("content-type").is_some_and(|t| {
        t.split(';')
            .next()
            .is_some_and(|m| m.trim().eq_ignore_ascii_case("application/json"))
    });
    if !json_type {
        return reply(
            stream,
            Status::UnsupportedMedia,
            json!({"ok": false, "error": "the body must be application/json"}),
        );
    }
    let Some(length) = head.content_length else {
        return reply(
            stream,
            Status::LengthRequired,
            json!({"ok": false, "error": "Content-Length is required"}),
        );
    };
    if length > bicraft_view::MAX_BODY_BYTES {
        return reply(
            stream,
            Status::PayloadTooLarge,
            json!({"ok": false, "error": "the body is too large"}),
        );
    }
    let body = bicraft_http::read_body(stream, rest, length, state.config.body_deadline)
        .map_err(|status| err(status, status.line()))?;
    let action: Value = match serde_json::from_slice(&body) {
        Ok(v @ Value::Object(_)) => v,
        _ => {
            return reply(
                stream,
                Status::BadRequest,
                json!({"ok": false, "error": "the body must be a JSON object"}),
            );
        }
    };
    // a frame shows one file: nothing is said of the others, not even whether they exist
    if caller.embed.is_some() && leaves_the_report(&action) {
        super::reqlog::error("forbidden");
        return reply(
            stream,
            Status::Forbidden,
            json!({"ok": false, "error": "an embed token opens its own report only"}),
        );
    }
    if action.get("action").and_then(Value::as_str) == Some("open_report") {
        let body = match go_to_report(state, views, caller, stream, head, id, dir, language, &action) {
            Ok(v) => json!({"ok": true, "result": v}),
            Err(why) => {
                super::reqlog::error("no_report");
                return reply(stream, Status::NotFound, json!({"ok": false, "error": why}));
            }
        };
        return reply(stream, Status::Ok, body);
    }
    if bicraft_engine::is_view_export(&action) {
        // a frame exports only what its token allows, whatever the page shows
        let name = action.get("action").and_then(Value::as_str).unwrap_or_default();
        if caller.embed_exports.is_some_and(|x| !x.allows(name)) {
            super::reqlog::error("forbidden");
            return reply(
                stream,
                Status::Forbidden,
                json!({"ok": false, "error": "this embed token does not allow this export"}),
            );
        }
        let reader = match &doc {
            Some(DocView::Edit(_)) => false,
            Some(DocView::Read(_)) => true,
            None => caller.access < Access::Editor,
        };
        let waiting = Attended::new(state, caller, stream);
        let (result, _) = on_view_giving_way(state, views, caller, id, dir, &doc, |s, _| {
            let (cmd, mut params) = bicraft_engine::view_export_request(&action)?;
            // a token without the visuals' data gives no chart's values in the PDF either
            if cmd == "report.export_pdf" && caller.embed_exports.is_some_and(|x| !x.data) {
                params["data_tables"] = json!(false);
            }
            if reader {
                s.view_export_check(cmd, &params)?;
            }
            s.export_view(&ix, cmd, &params)
        })
        .map_err(|e| view_error(state, e))?;
        if waiting.left() {
            return Ok(Done::Cancelled);
        }
        drop(waiting);
        state.metrics.viewer_interactions.fetch_add(1, Ordering::Relaxed);
        let offered = result.and_then(|e| {
            let mut result = e.result;
            let url = offer(views, &vid, caller, &e.name, e.bytes)?;
            if let Some(o) = result.as_object_mut() {
                o.insert("download".into(), json!(url));
                o.insert("name".into(), json!(e.name));
            }
            Ok(result)
        });
        return match offered {
            // an export changes nothing the view shows: no new snapshot
            Ok(v) => reply(stream, Status::Ok, json!({"ok": true, "result": v})),
            Err(e) => {
                let mut body = json!({"ok": false, "error": e});
                super::paths::scrub(&mut body, &super::paths::workspace_prefixes(dir, &state.root));
                reply(stream, Status::BadRequest, body)
            }
        };
    }
    let act = action.get("action").and_then(Value::as_str).unwrap_or_default();
    // a read under the view's state (See records, a window of a visual's rows) changes nothing
    // the view shows: its state is not written back (another interaction may have changed it
    // meanwhile) and no stream refetches
    let read = matches!(act, "records" | "rows");
    // the others take turns, from the state the one before left
    let _turn = (!read).then(|| turn.lock().unwrap_or_else(|e| e.into_inner()));
    if !read {
        Found { ix, kept, .. } = view_of(views, caller, head, state.now_ms())?;
    }
    // (a click is applied whether its reader stays or not: it evaluates next to nothing)
    let waiting = read.then(|| Attended::new(state, caller, stream));
    let (result, _) = on_view(state, views, caller, id, dir, &doc, |s, _| {
        played(state, s, caller, id, (ix, kept), &action)
    })
    .map_err(|e| view_error(state, e))?;
    if waiting.as_ref().is_some_and(Attended::left) {
        return Ok(Done::Cancelled);
    }
    drop(waiting);
    let (result, ix, kept) = result;
    state.metrics.viewer_interactions.fetch_add(1, Ordering::Relaxed);
    match result {
        Ok(mut v) if read => {
            if caller.access < Access::Editor
                && let Some(records) = v.get_mut("records")
            {
                readers_records(records);
            }
            reply(stream, Status::Ok, json!({"ok": true, "result": v}))
        }
        Ok(mut v) => {
            if caller.access < Access::Editor {
                shown_state(&mut v);
            }
            let kept = kept.map(|k| if act == "reset" { Return::Done(false) } else { k });
            keep_played(views, &vid, ix, kept);
            // this view's stream refetches; the others compare and stay quiet
            views.wake();
            reply(stream, Status::Ok, json!({"ok": true, "result": v}))
        }
        Err(e) => {
            let mut body = json!({"ok": false, "error": e});
            super::paths::scrub(&mut body, &super::paths::workspace_prefixes(dir, &state.root));
            reply(stream, Status::BadRequest, body)
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The reports of the workspace

/// The list of reports of a reader, under `/w/<id>/view`, and the picture of one.
const REPORTS_ROUTE: &str = "/api/reports";
const PICTURE_ROUTE: &str = "/api/reports/picture/";
/// Reports whose state a view keeps itself at most.
const MAX_LEFT: usize = 32;

/// `GET …/api/reports?v=<view>` and, with `picture`, `GET …/api/reports/picture/<name>?v=<view>`: what the
/// view's reader may open ([`super::reports`]).
#[allow(clippy::too_many_arguments)]
fn reports(
    stream: &mut Conn,
    state: &State,
    views: &Views,
    caller: &Caller,
    head: &Head,
    id: &str,
    dir: &Path,
    language: Option<UiLanguage>,
    picture: Option<&str>,
) -> Result<Done, Reject> {
    view_of(views, caller, head, state.now_ms())?;
    if !super::reports::offered(caller) {
        return Err(err(
            Status::Forbidden,
            "the list of reports is for the readers of the workspace",
        ));
    }
    let reader = Attended::new(state, caller, stream);
    let all = super::reports::Reports {
        state,
        looks: &views.looks,
        caller,
        id,
        dir,
        language: language.map(|l| l.tag().to_string()),
        left: &|| reader.left(),
    };
    let (mime, cache, body) = match picture {
        Some(name) => {
            let png = all.picture(name).filter(|_| is_hex(name, 32));
            let png = png.ok_or_else(|| err(Status::NotFound, "no such picture"))?;
            ("image/png", bicraft_view::ASSET_CACHE_CONTROL, png.to_vec())
        }
        None => {
            let list = all
                .list(head.query_param("names") == Some("1"))
                .map_err(|why| err(Status::InternalError, &why))?;
            let body = serde_json::to_vec(&list).unwrap_or_default();
            ("application/json; charset=utf-8", "no-store", body)
        }
    };
    if reader.left() {
        return Ok(Done::Cancelled);
    }
    let headers = [
        ("Cache-Control", cache),
        (
            "Content-Security-Policy",
            bicraft_view::ASSET_CONTENT_SECURITY_POLICY,
        ),
        ("Cross-Origin-Resource-Policy", "same-origin"),
    ];
    let _ = bicraft_http::write_response(stream, Status::Ok, mime, &headers, &body);
    Ok(Done::Answered)
}

/// `{"action": "open_report", "report": <id>}`: the page's view reads that report from now on, as its reader
/// left it. A report that is not there and one they may not open are refused alike.
#[allow(clippy::too_many_arguments)]
fn go_to_report(
    state: &State,
    views: &Views,
    caller: &Caller,
    stream: &Conn,
    head: &Head,
    id: &str,
    dir: &Path,
    language: Option<UiLanguage>,
    action: &Value,
) -> Result<Value, String> {
    let gone = || super::reports::NO_REPORT.to_string();
    if !super::reports::offered(caller) {
        return Err(gone());
    }
    let path = action.get("report").and_then(Value::as_str).ok_or_else(gone)?;
    let reader = Attended::new(state, caller, stream);
    let all = super::reports::Reports {
        state,
        looks: &views.looks,
        caller,
        id,
        dir,
        language: language.map(|l| l.tag().to_string()),
        left: &|| reader.left(),
    };
    let spec = all.open(path).ok_or_else(gone)?;
    let Found { vid, doc, turn, .. } = view_of(views, caller, head, state.now_ms()).map_err(|_| gone())?;
    // a report that does not open leaves the view where it is
    let there = Some(DocView::Read(spec.clone()));
    let opens = on_view(state, views, caller, id, dir, &there, |s, _| s.report.is_some());
    if !matches!(opens, Ok((true, _))) {
        return Err(match opens {
            Err(ViewError::Busy(why)) => why.to_string(),
            _ => super::reports::NOT_READ.to_string(),
        });
    }
    let _turn = turn.lock().unwrap_or_else(|e| e.into_inner());
    let now = on_view(state, views, caller, id, dir, &doc, |s, _| source_file(s))
        .ok()
        .and_then(|(file, _)| file);
    let mut map = views.viewers.lock().unwrap_or_else(|e| e.into_inner());
    // (a document view shows the file it was opened on)
    let view = map.get_mut(&vid).filter(|v| v.doc.is_none()).ok_or_else(gone)?;
    if now.as_deref() != Some(spec.path()) {
        let left = std::mem::take(&mut view.ix);
        if view.kept.is_some() {
            view.kept = Some(Return::Awaited);
        } else {
            if let Some(now) = now.filter(|_| view.left.len() < MAX_LEFT) {
                view.left.insert(now, left);
            }
            view.ix = view.left.remove(spec.path()).unwrap_or_default();
        }
    }
    let file = spec.path().to_string();
    view.report = Some(spec);
    view.seq = view.seq.wrapping_add(1);
    view.first_sent = None;
    drop(map);
    views.wake();
    Ok(json!({"report": file}))
}

// ---------------------------------------------------------------------------------------------
// Exports

/// The download route of a view's exports, under `/w/<id>/view`.
const DOWNLOAD_ROUTE: &str = "/api/download/";
/// How long an export stays offered.
const DOWNLOAD_TTL: Duration = Duration::from_secs(600);
/// Exports offered at most per workspace, and their bytes at most (the oldest of the identity that
/// has the most go first).
const MAX_DOWNLOADS: usize = 256;
/// Exports offered at most to one view.
const MAX_VIEW_DOWNLOADS: usize = 8;
const MAX_DOWNLOAD_TOTAL: usize = 128 << 20;

/// A file an export of a view made, offered to that view only.
pub(super) struct Offered {
    id: String,
    vid: String,
    owner: String,
    /// The name the browser saves it under (`bicraft_view::download_name`).
    name: String,
    mime: &'static str,
    bytes: Arc<[u8]>,
    at: Instant,
}

/// Offers `bytes` to view `vid` as file `name` (a type `bicraft_view::download_mime` names);
/// returns the URL the page fetches it from (`api/download/<id>`, relative to the page).
fn offer(views: &Views, vid: &str, caller: &Caller, name: &str, bytes: Vec<u8>) -> Result<String, String> {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let mime = bicraft_view::download_mime(&ext).ok_or("this file type cannot be offered to the page")?;
    if bytes.len() > bicraft_view::MAX_DOWNLOAD_BYTES {
        return Err("the file cannot be offered to the page (more than 64 MB)".into());
    }
    let id = bicraft_auth::tokens::random_hex(16).map_err(|_| "the random generator failed".to_string())?;
    let mut list = views.downloads.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    list.retain(|d| now.saturating_duration_since(d.at) < DOWNLOAD_TTL);
    let fits = |list: &Vec<Offered>| {
        let total = list
            .iter()
            .map(|d| d.bytes.len())
            .fold(bytes.len(), usize::saturating_add);
        list.len() < MAX_DOWNLOADS && total <= MAX_DOWNLOAD_TOTAL
    };
    // this view's oldest make room first, whatever the others exported meanwhile
    let mine = list.iter().filter(|d| d.vid == vid).count();
    if mine >= MAX_VIEW_DOWNLOADS
        && let Some(oldest) = list.iter().position(|d| d.vid == vid)
    {
        list.remove(oldest);
    }
    while !list.is_empty() && !fits(&list) {
        let of = |d: &Offered| list.iter().filter(|x| x.owner == d.owner).count();
        let most = list.iter().map(of).max();
        let at = list.iter().position(|d| Some(of(d)) == most).unwrap_or(0);
        list.remove(at);
    }
    list.push(Offered {
        id: id.clone(),
        vid: vid.to_string(),
        owner: caller.key.clone(),
        name: bicraft_view::download_name(name, &ext),
        mime,
        bytes: Arc::from(bytes),
        at: now,
    });
    Ok(format!("{}{id}", DOWNLOAD_ROUTE.trim_start_matches('/')))
}

/// `GET …/api/download/<id>?v=<view>`: a file an export of that view made. Checks, in order:
/// the view is the caller's (404), the request comes from its page (the token; 403), the id is
/// well formed (400) and offered to that view (404).
fn download(
    stream: &mut Conn,
    state: &State,
    views: &Views,
    caller: &Caller,
    head: &Head,
    host: &str,
    id: &str,
) -> Result<Done, Reject> {
    let Found { vid, token, .. } = view_of(views, caller, head, state.now_ms())?;
    if same_origin(state, head, host, &token).is_err() {
        super::reqlog::error("forbidden");
        return Err(err(Status::Forbidden, "missing or wrong token"));
    }
    if !is_hex(id, 32) {
        return Err(err(Status::BadRequest, "malformed download id"));
    }
    let found = {
        let list = views.downloads.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        list.iter()
            .find(|d| {
                bicraft_http::same_token(&d.id, id)
                    && d.vid == vid
                    && d.owner == caller.key
                    && now.saturating_duration_since(d.at) < DOWNLOAD_TTL
            })
            .map(|d| (d.name.clone(), d.mime, Arc::clone(&d.bytes)))
    };
    let Some((name, mime, bytes)) = found else {
        return Err(err(
            Status::NotFound,
            "no such download (it expires after 10 minutes)",
        ));
    };
    let disposition = format!("attachment; filename=\"{name}\"");
    let _ = bicraft_http::write_response(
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
    Ok(Done::Answered)
}

// ---------------------------------------------------------------------------------------------
// Document views (docs/dev/mcp.md, "Document views")

/// A document view left unused this long by another identity may make room on a full
/// workspace.
const EVICT_OTHERS_MS: u64 = 60_000;
/// The longest body of `POST …/api/session` (a file name and two optional paths).
const MAX_SESSION_BODY: usize = 16 * 1024;

/// The server's caps on document views, as the snapshot and `POST …/api/session` report them.
fn limits(state: &State) -> Value {
    json!({
        "views_per_user": state.config.max_views_per_user.max(1),
        "views_per_workspace": state.config.max_views_per_workspace.max(1),
        "view_idle_secs": state.config.view_idle.as_secs(),
        "autosave": state.config.allow_autosave,
        "recovery": state.config.recovery_dir.is_some(),
        "read_only": state.config.read_only,
    })
}

/// `Origin` and `Sec-Fetch-Site`, when the browser sends them, say this server's page.
fn origin_checks(state: &State, head: &Head, host: &str) -> Result<(), &'static str> {
    bicraft_http::check_origin(head.header("origin"), head.header("sec-fetch-site"), |origin| {
        page_origin(state, host, origin)
    })
}

/// `origin` is this server's public origin or, behind a gateway that rewrites `Host` (the
/// workspace controller), one of the endpoint's allowed origins.
fn page_origin(state: &State, host: &str, origin: &str) -> bool {
    origin.trim().eq_ignore_ascii_case(&expected_origin(state, host)) || state.origin_ok(origin)
}

/// The `file.open` parameters of a `POST …/api/session` body (`{"file", "data_root",
/// "cache_abf"}`); `None` without a body (a view that follows the workspace's session).
fn doc_params(
    state: &State,
    stream: &mut Conn,
    head: &Head,
    rest: Vec<u8>,
    host: &str,
) -> Result<Option<Value>, Reject> {
    // a view without a body too: made from another site, they would take the caller's room
    origin_checks(state, head, host).map_err(|why| err(Status::Forbidden, why))?;
    let length = head.content_length.unwrap_or(0);
    if length == 0 {
        return Ok(None);
    }
    let json_type = head.header("content-type").is_some_and(|t| {
        t.split(';')
            .next()
            .is_some_and(|m| m.trim().eq_ignore_ascii_case("application/json"))
    });
    if !json_type {
        return Err(err(Status::UnsupportedMedia, "the body must be application/json"));
    }
    if length > MAX_SESSION_BODY {
        return Err(err(Status::PayloadTooLarge, "the body is too large"));
    }
    let body = bicraft_http::read_body(stream, rest, length, state.config.body_deadline)
        .map_err(|status| err(status, status.line()))?;
    let Ok(Value::Object(o)) = serde_json::from_slice::<Value>(&body) else {
        return Err(err(Status::BadRequest, "the body must be a JSON object"));
    };
    // `{}`: a page's view, as without a body
    if o.is_empty() {
        return Ok(None);
    }
    if o.keys()
        .any(|k| !matches!(k.as_str(), "file" | "data_root" | "cache_abf"))
    {
        return Err(err(
            Status::BadRequest,
            "unknown field: the body takes `file`, `data_root` and `cache_abf`",
        ));
    }
    let Some(file) = o.get("file").and_then(Value::as_str) else {
        return Err(err(Status::BadRequest, "`file` (a workspace file) is required"));
    };
    let mut params = json!({"path": file});
    for k in ["data_root", "cache_abf"] {
        if let Some(v) = o.get(k) {
            params[k] = v.clone();
        }
    }
    Ok(Some(params))
}

/// Whether nothing would be lost by closing document view `v` (no stream, no command running,
/// no unsaved edit).
fn closable(v: &Viewer) -> bool {
    v.streams == 0
        && match &v.doc {
            None => false,
            Some(DocView::Read(_)) => true,
            Some(DocView::Edit(w)) => {
                w.pending.load(Ordering::SeqCst) == 0
                    && w.session.try_write().is_some_and(|s| !s.holds_unsaved())
            }
        }
}

/// Whether the view `vid` is not one to make room with.
#[cfg(test)]
pub(super) fn in_use(views: &Views, vid: &str) -> bool {
    let map = views.viewers.lock().unwrap_or_else(|e| e.into_inner());
    map.get(vid).is_some_and(|v| !closable(v))
}

/// Makes room for one more document view of `caller` in `map` (this workspace's views), with
/// `elsewhere` views of the caller on other workspaces: under a cap, nothing to do; at a cap,
/// the least recently used view nobody uses goes (the caller's own; on a full workspace, also
/// another identity's unused for a minute); else the limit answer (429).
fn make_room(
    state: &State,
    views: &Views,
    map: &mut HashMap<String, Viewer>,
    caller: &Caller,
    elsewhere: usize,
) -> Result<Vec<Viewer>, Reject> {
    let per_user = state.config.max_views_per_user.max(1);
    let per_ws = state.config.max_views_per_workspace.max(1);
    let now = state.now_ms();
    let mut gone = Vec::new();
    loop {
        let docs = map.values().filter(|v| v.doc.is_some()).count();
        let mine = map
            .values()
            .filter(|v| v.doc.is_some() && v.owner == caller.key)
            .count()
            .saturating_add(elsewhere);
        let user_full = mine >= per_user;
        let ws_full = docs >= per_ws;
        if !user_full && !ws_full {
            return Ok(gone);
        }
        let victim = map
            .iter()
            .filter(|(_, v)| {
                v.owner == caller.key || (!user_full && now.saturating_sub(v.last_used) >= EVICT_OTHERS_MS)
            })
            .filter(|(_, v)| closable(v))
            .min_by_key(|(_, v)| v.last_used)
            .map(|(k, _)| k.clone());
        match victim.and_then(|k| take_out(views, map, &k)) {
            Some(v) => gone.push(v),
            None => {
                state.metrics.busy.fetch_add(1, Ordering::Relaxed);
                let why = if user_full {
                    format!(
                        "too many open files: at most {per_user} per user on this server; close a tab first"
                    )
                } else {
                    format!(
                        "too many open files on this workspace (at most {per_ws}); close a tab or try again later"
                    )
                };
                return Err(Reject::plain(
                    Status::TooManyRequests,
                    super::WORKSPACE_BUSY,
                    &why,
                ));
            }
        }
    }
}

/// The caller's document views on the other workspaces.
fn views_elsewhere(state: &State, here: &Views, caller: &Caller) -> usize {
    let all: Vec<Arc<Views>> = state
        .views
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .map(Arc::clone)
        .collect();
    all.iter()
        .filter(|v| !std::ptr::eq(Arc::as_ptr(v), here))
        .map(|v| {
            let map = v.viewers.lock().unwrap_or_else(|e| e.into_inner());
            map.values()
                .filter(|x| x.doc.is_some() && x.owner == caller.key)
                .count()
        })
        .fold(0usize, usize::saturating_add)
}

/// Refused while BIcraft's reserved memory is at [`super::HttpConfig::ready_memory_percent`]
/// (90 % by default) of `BICRAFT_MEMORY_LIMIT`: a new session would not fit.
pub(super) fn memory_left(state: &State) -> Result<(), Reject> {
    let stats = bicraft_mem::stats();
    let Some(limit) = stats.limit else {
        return Ok(());
    };
    let percent = u128::from(state.config.ready_memory_percent.unwrap_or(90).min(100));
    let used = u128::try_from(stats.used).unwrap_or(u128::MAX);
    let limit = u128::try_from(limit).unwrap_or(u128::MAX);
    if used.saturating_mul(100) >= limit.saturating_mul(percent) {
        return Err(busy(
            state,
            "the server's memory is nearly full: close a tab, or try again later",
        ));
    }
    Ok(())
}

/// Creates a document view of `caller` on the file `params` names (`file.open`'s parameters):
/// an editor gets a session of its own with the file open, a reader the file's saved state.
/// Returns the view's id, its interaction token and the file (workspace-relative).
fn new_doc_view(
    state: &State,
    views: &Views,
    caller: &Caller,
    id: &str,
    dir: &Path,
    params: &Value,
    parent: Option<String>,
) -> Result<(String, String, String), Reject> {
    let asked = params.get("path").and_then(Value::as_str).map(str::to_string);
    let cfg = bicraft_engine::ServerConfig::new(dir).map_err(|e| err(Status::InternalError, &e))?;
    let spec = Reopen::from_open_params(&cfg, params).map_err(|e| err(Status::BadRequest, &e))?;
    let file = spec.path().to_string();
    // the caps first (nothing loaded yet), then the memory
    let elsewhere = views_elsewhere(state, views, caller);
    let evicted = {
        let mut map = views.viewers.lock().unwrap_or_else(|e| e.into_inner());
        make_room(state, views, &mut map, caller, elsewhere)?
    };
    drop(evicted);
    memory_left(state)?;
    let (Ok(token), Ok(vid)) = (
        bicraft_auth::tokens::random_hex(16),
        bicraft_auth::tokens::random_hex(16),
    ) else {
        return Err(err(Status::InternalError, "the random generator failed"));
    };
    let doc = if caller.access >= Access::Editor {
        // (the edits a view of theirs kept are offered once its session is gone)
        views.leaving.wait(&caller.key);
        let mut s = state.session(dir).map_err(|e| err(Status::InternalError, &e))?;
        s.set_secured_gauge(state.metrics.secured_gauge(id));
        // revisions never repeat: an `expected_revision` of another session never matches
        s.revision = state.revision_floor(&format!("{id}/{vid}"));
        // its unsaved edits are journaled under the caller's own name (docs/dev/recovery.md)
        s.set_recovery(state.recovery_config(id, Some(&caller.key)));
        spec.apply_result(&mut s)
            .map_err(|e| err(Status::Conflict, &format!("the file cannot be opened: {e}")))?;
        let w = Workspace::new(s, &state.config, state.now_ms());
        {
            let g = w.session.read(None);
            views.note(&w.file_seen, &g, true);
        }
        DocView::Edit(Arc::new(w))
    } else {
        // a reader reads the saved file: load it now (the shared copy), so a bad file says so
        let target = Target::File(spec.clone());
        let (summary, _) = state
            .with_read_view(id, dir, &target, Way::Shared, |s, _| {
                s.get().execute_shared("model.summary", &json!({}), None)
            })
            .map_err(|e| view_error(state, e))?;
        summary.map_err(|e| err(Status::Conflict, &format!("the file cannot be read: {e}")))?;
        DocView::Read(spec)
    };
    // the caps again: other views may have opened while this one loaded
    let elsewhere = views_elsewhere(state, views, caller);
    let evicted = {
        let mut map = views.viewers.lock().unwrap_or_else(|e| e.into_inner());
        let evicted = make_room(state, views, &mut map, caller, elsewhere)?;
        let mut v = Viewer::new(caller, &token, state.now_ms(), Some(doc));
        v.parent = parent;
        v.file = asked;
        map.insert(vid.clone(), v);
        evicted
    };
    drop(evicted);
    state.metrics.viewer_pages.fetch_add(1, Ordering::Relaxed);
    Ok((vid, token, file))
}

/// Takes view `vid` out of `map`, the locked list of `views`: the way out of every document view. Its session goes
/// with what is given back, to be dropped outside the lock; who opens its file meanwhile waits for what it leaves.
fn take_out(views: &Views, map: &mut HashMap<String, Viewer>, vid: &str) -> Option<Viewer> {
    let gone = map.remove(vid)?;
    if let Some(DocView::Edit(w)) = &gone.doc {
        views.leaving.leaves(&gone.owner, w);
    }
    Some(gone)
}

/// Takes view `vid` out, and what was kept for it.
fn remove_view(views: &Views, vid: &str) -> Option<Viewer> {
    let mut map = views.viewers.lock().unwrap_or_else(|e| e.into_inner());
    let gone = take_out(views, &mut map, vid);
    forget_gone(views, &map);
    gone
}

/// `POST …/api/close?v=<view>`: the view goes now (a document view's session with it, unsaved
/// edits lost: the window asks first). Answers `{"ok": true}`.
fn close_view(
    stream: &mut Conn,
    state: &State,
    views: &Views,
    caller: &Caller,
    head: &Head,
    host: &str,
) -> Result<Done, Reject> {
    let found = view_of(views, caller, head, state.now_ms())?;
    if let Err(why) = same_origin(state, head, host, &found.token) {
        return Err(err(Status::Forbidden, why));
    }
    let gone = remove_view(views, &found.vid);
    // its session goes outside the lock
    drop(gone);
    views.wake();
    let _ = bicraft_http::write_response(
        stream,
        Status::Ok,
        "application/json; charset=utf-8",
        &[("Cache-Control", "no-store")],
        json!({"ok": true}).to_string().as_bytes(),
    );
    Ok(Done::Answered)
}

/// Closes the document views of workspace `id` left without a request or an event stream for
/// [`super::HttpConfig::view_idle`] (four times as long with unsaved edits, then logged: the
/// edits stay in the recovery journal when the server keeps one, and reopening the file offers them).
pub(super) fn purge_doc_views(state: &State, id: &str, views: &Views) {
    let idle = u64::try_from(state.config.view_idle.as_millis()).unwrap_or(u64::MAX);
    let now = state.now_ms();
    let gone: Vec<(String, Viewer, bool)> = {
        let mut map = views.viewers.lock().unwrap_or_else(|e| e.into_inner());
        let expired: Vec<(String, bool)> = map
            .iter()
            .filter(|(_, v)| v.doc.is_some() && v.streams == 0)
            .filter_map(|(k, v)| {
                let unused = now.saturating_sub(v.last_used);
                if unused < idle {
                    return None;
                }
                if closable(v) {
                    return Some((k.clone(), false));
                }
                let quiet = match &v.doc {
                    Some(DocView::Edit(w)) => w.pending.load(Ordering::SeqCst) == 0,
                    _ => true,
                };
                (quiet && unused >= idle.saturating_mul(4)).then(|| (k.clone(), true))
            })
            .collect();
        let gone: Vec<(String, Viewer, bool)> = expired
            .into_iter()
            .filter_map(|(k, dirty)| take_out(views, &mut map, &k).map(|v| (k, v, dirty)))
            .collect();
        if !gone.is_empty() {
            forget_gone(views, &map);
        }
        gone
    };
    if gone.is_empty() {
        return;
    }
    let lost = gone.iter().filter(|(_, _, dirty)| *dirty).count();
    if lost > 0 {
        let fate = if state.config.recovery_dir.is_some() {
            "kept for recovery"
        } else {
            "lost"
        };
        state.log(
            "warn",
            "view_idle",
            &format!("workspace {id}: {lost} idle document view(s) closed with unsaved edits ({fate})"),
        );
    }
    // the sessions go outside the lock
    drop(gone);
}

/// Counts an open event stream on a view while it lives.
struct StreamOpen {
    views: Arc<Views>,
    vid: String,
}

impl StreamOpen {
    fn enter(views: &Arc<Views>, vid: &str) -> Self {
        if let Some(v) = views
            .viewers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(vid)
        {
            v.streams = v.streams.saturating_add(1);
        }
        Self {
            views: Arc::clone(views),
            vid: vid.to_string(),
        }
    }
}

impl Drop for StreamOpen {
    fn drop(&mut self) {
        if let Some(v) = self
            .views
            .viewers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(&self.vid)
        {
            v.streams = v.streams.saturating_sub(1);
        }
    }
}

impl Views {
    /// The document view `vid` of identity `key`, checked against its token (MCP calls on the
    /// view's endpoint), and marked used. An editor's session is counted in its `pending`, under the list's lock:
    /// a view made room for meanwhile would take with it the edit it was just asked for. The caller releases it with
    /// [`super::Queued`].
    pub(super) fn doc_binding(
        &self,
        vid: &str,
        key: &str,
        token: Option<&str>,
        now: u64,
    ) -> Result<DocView, (Status, &'static str)> {
        let mut map = self.viewers.lock().unwrap_or_else(|e| e.into_inner());
        let v = map
            .get_mut(vid)
            .filter(|v| v.owner == key)
            .ok_or((Status::NotFound, "this view expired: open the file again"))?;
        if !token.is_some_and(|t| bicraft_http::same_token(t, &v.token)) {
            return Err((Status::Forbidden, "missing or wrong view token (X-Bicraft-Token)"));
        }
        let doc = v.doc.clone().ok_or((
            Status::NotFound,
            "not a document view: a page's view runs commands at /w/<id>/mcp",
        ))?;
        v.last_used = now;
        if let DocView::Edit(w) = &doc {
            w.pending.fetch_add(1, Ordering::SeqCst);
        }
        Ok(doc)
    }

    /// Document view `vid` changed: its event stream sends a new event (the others stay quiet).
    pub(super) fn bump_view(&self, vid: &str) {
        if let Some(v) = self
            .viewers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(vid)
        {
            v.seq = v.seq.wrapping_add(1);
        }
        self.wake();
    }

    /// The file a reader's document view reads.
    pub(super) fn view_file(&self, vid: &str) -> Option<Reopen> {
        let map = self.viewers.lock().unwrap_or_else(|e| e.into_inner());
        match map.get(vid).and_then(|v| v.doc.as_ref()) {
            Some(DocView::Read(spec)) => Some(spec.clone()),
            _ => None,
        }
    }

    /// A reader's `file.open` on its document view: the view reads that file from now on.
    pub(super) fn set_view_file(&self, vid: &str, spec: Reopen) {
        if let Some(v) = self
            .viewers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(vid)
            && matches!(v.doc, Some(DocView::Read(_)))
        {
            v.doc = Some(DocView::Read(spec));
            v.seq = v.seq.wrapping_add(1);
        }
        self.wake();
    }

    /// The sessions of this workspace's editors' document views.
    pub(super) fn doc_sessions(&self) -> Vec<Arc<Workspace>> {
        let map = self.viewers.lock().unwrap_or_else(|e| e.into_inner());
        map.values()
            .filter_map(|v| match &v.doc {
                Some(DocView::Edit(w)) => Some(Arc::clone(w)),
                _ => None,
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------------------------
// The UI control channel (docs/dev/web-deployment.md, "UI control channel"; docs/dev/interface.md, "Control channel
// in the browser")

/// The agent's route, the page's request stream and its replies, under `/w/<id>/view`.
const CONTROL_ROUTE: &str = "/api/control";
const CONTROL_EVENTS_ROUTE: &str = "/api/control/events";
const CONTROL_REPLY_ROUTE: &str = "/api/control/reply";
/// The header that carries the control token on the agent's route (`Authorization` carries the
/// server's own credential).
pub const CONTROL_HEADER: &str = "x-bicraft-control";
/// How long the page has to send a reply body (a screenshot of a large window).
const CONTROL_REPLY_DEADLINE: Duration = Duration::from_secs(30);

/// `v`, when it names a page's view (not a document view) of `caller`.
fn page_view(views: &Views, caller: &Caller, v: Option<&str>) -> Option<String> {
    let v = v.filter(|v| is_hex(v, 32))?;
    let map = views.viewers.lock().unwrap_or_else(|e| e.into_inner());
    map.get(v)
        .filter(|x| x.owner == caller.key && x.doc.is_none())
        .map(|_| v.to_string())
}

/// This workspace's relay, with the server's caps.
fn relay<'a>(state: &State, views: &'a Views) -> &'a bicraft_view::control::Relay {
    views.control.get_or_init(|| {
        let token = state
            .config
            .viewer_control
            .as_ref()
            .map(|t| t.reveal().to_string())
            .unwrap_or_default();
        bicraft_view::control::Relay::with_limits(
            token,
            bicraft_view::control::Limits {
                max_pages: state.config.max_viewers.max(1),
                max_queued: state
                    .config
                    .queue_per_workspace
                    .clamp(1, bicraft_view::control::MAX_QUEUED),
                per_second: bicraft_view::control::PER_SECOND,
                max_request_bytes: state
                    .config
                    .max_body_bytes
                    .min(bicraft_view::control::MAX_REQUEST_BYTES),
                reply_timeout: bicraft_view::control::REPLY_TIMEOUT,
                open_hint: "open this workspace's /w/<id>/view/app/ page",
            },
        )
    })
}

/// Wakes every workspace's page streams (the server drains or stops).
pub(super) fn wake_controls(state: &State) {
    let all: Vec<Arc<Views>> = state
        .views
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .map(Arc::clone)
        .collect();
    for v in all {
        if let Some(r) = v.control.get() {
            r.wake();
        }
    }
}

/// The control channel's routes on `/w/<id>/view`: 404 when the server runs without
/// `--viewer-control`.
///
/// - `POST …/api/control[?v=<view>]` (the agent): an editor identity (the server's credentials,
///   never the browser cookie) and the control token in [`CONTROL_HEADER`]; the request goes to
///   the caller's own app page: the one whose view `v` names, the one that opened document view
///   `v` (switched to that file's tab first), or without `v` the caller's page connected last.
/// - `GET …/api/control/events?v=<page view>` (the page): its stream of requests.
/// - `POST …/api/control/reply?v=<page view>` (the page): a reply, with the view's token and the
///   same origin checks as `/api/interact`.
#[allow(clippy::too_many_arguments)]
fn control(
    stream: &mut Conn,
    state: &State,
    views: &Views,
    caller: &Caller,
    head: &Head,
    body: Vec<u8>,
    host: &str,
    id: &str,
    rest: &str,
) -> Result<Done, Reject> {
    let answer = |stream: &mut Conn, status: Status, error: &str| {
        let _ = bicraft_http::write_response(
            stream,
            status,
            "application/json; charset=utf-8",
            &[("Cache-Control", "no-store")],
            json!({"id": null, "ok": false, "error": error})
                .to_string()
                .as_bytes(),
        );
        Ok(Done::Answered)
    };
    let Some(token) = &state.config.viewer_control else {
        super::reqlog::view("control");
        return answer(
            stream,
            Status::NotFound,
            "the UI control channel is off on this server (bicraft-cli serve --viewer-control)",
        );
    };
    let want = if rest == CONTROL_EVENTS_ROUTE {
        "GET"
    } else {
        "POST"
    };
    // the agent's route also lists the caller's views (GET)
    let listing = rest == CONTROL_ROUTE && head.method == "GET";
    if head.method != want && !listing {
        let allow = if rest == CONTROL_ROUTE { "GET, POST" } else { want };
        bicraft_http::respond_status(stream, Status::MethodNotAllowed, &[("Allow", allow)]);
        return Ok(Done::Answered);
    }
    let ask = bicraft_view::control::Ask {
        token: head.header(CONTROL_HEADER),
        origin: head.header("origin"),
        fetch_site: head.header("sec-fetch-site"),
        content_type: head.header("content-type"),
        content_length: head.content_length,
    };
    let relay = relay(state, views);
    match rest {
        CONTROL_ROUTE => {
            super::reqlog::view("control");
            let m = &state.metrics;
            m.control_requests.fetch_add(1, Ordering::Relaxed);
            let failed = || {
                m.control_errors.fetch_add(1, Ordering::Relaxed);
            };
            if ask.origin.is_some() || ask.fetch_site.is_some() {
                super::reqlog::error("forbidden");
                failed();
                return answer(
                    stream,
                    Status::Forbidden,
                    "the control route is not for web pages",
                );
            }
            if caller.access < Access::Editor {
                super::reqlog::error("forbidden");
                failed();
                return answer(
                    stream,
                    Status::Forbidden,
                    "the UI control channel needs editor access to this workspace",
                );
            }
            if !ask
                .token
                .map(str::trim)
                .is_some_and(|t| bicraft_http::same_token(t, token.reveal()))
            {
                super::reqlog::error("unauthorized");
                failed();
                return answer(
                    stream,
                    Status::Unauthorized,
                    "unauthorized: missing or wrong control token (X-Bicraft-Control)",
                );
            }
            if listing {
                let body = json!({"ok": true, "result": control_views(views, caller, relay)});
                let _ = bicraft_http::write_response(
                    stream,
                    Status::Ok,
                    "application/json; charset=utf-8",
                    &[("Cache-Control", "no-store")],
                    body.to_string().as_bytes(),
                );
                return Ok(Done::Answered);
            }
            let to = match control_target(views, caller, relay, head.query_param("v")) {
                Ok(to) => to,
                Err((status, why)) => {
                    failed();
                    return answer(stream, status, &why);
                }
            };
            if !relay.agent(stream, &ask, body, state.config.body_deadline, &to) {
                failed();
            }
            Ok(Done::Answered)
        }
        CONTROL_EVENTS_ROUTE => {
            super::reqlog::view("control-events");
            let found = view_of(views, caller, head, state.now_ms())?;
            if found.doc.is_some() {
                return Err(err(
                    Status::NotFound,
                    "a document view has no control stream: its page's view has",
                ));
            }
            let cap = (state.config.max_connections / 2).max(1);
            let Some(_slot) = bicraft_http::Slot::acquire(&state.viewer_streams, cap) else {
                return Err(busy(state, "too many viewer streams; try again"));
            };
            let lasts = Lasts::new();
            let stopped = || {
                state.stop.load(Ordering::SeqCst)
                    || state.draining.load(Ordering::SeqCst)
                    || !lasts.check(state, caller, id)
            };
            relay.events(stream, Some(&found.vid), &stopped);
            Ok(Done::Answered)
        }
        _ => {
            super::reqlog::view("control-reply");
            let found = view_of(views, caller, head, state.now_ms())?;
            if let Err(why) = same_origin(state, head, host, &found.token) {
                super::reqlog::error("forbidden");
                return answer(stream, Status::Forbidden, why);
            }
            relay.page_reply(stream, &ask, body, CONTROL_REPLY_DEADLINE, Some(&found.vid));
            Ok(Done::Answered)
        }
    }
}

/// `GET …/api/control`: the caller's views on this workspace, so an agent can address one: each
/// page's view (`connected`: its app page takes requests now), with the document views it
/// opened (their files: the page's document tabs).
fn control_views(views: &Views, caller: &Caller, relay: &bicraft_view::control::Relay) -> Value {
    let connected = relay.connected();
    let map = views.viewers.lock().unwrap_or_else(|e| e.into_inner());
    let mut pages: Vec<(&String, &Viewer)> = map
        .iter()
        .filter(|(_, v)| v.owner == caller.key && v.doc.is_none())
        .collect();
    pages.sort_by_key(|(_, v)| std::cmp::Reverse(v.last_used));
    let list: Vec<Value> = pages
        .into_iter()
        .take(64)
        .map(|(vid, _)| {
            let docs: Vec<Value> = map
                .iter()
                .filter(|(_, d)| d.owner == caller.key && d.parent.as_ref() == Some(vid))
                .map(|(dvid, d)| json!({"view": dvid, "file": d.file}))
                .collect();
            json!({"view": vid, "connected": connected.contains(vid), "docs": docs})
        })
        .collect();
    json!({"pages": list})
}

/// Where the agent's request goes ([`control`]): `v` names one of the caller's views (a page's,
/// or a document view and then the page that opened it); without `v`, the caller's app page
/// connected last.
fn control_target(
    views: &Views,
    caller: &Caller,
    relay: &bicraft_view::control::Relay,
    v: Option<&str>,
) -> Result<bicraft_view::control::To, (Status, String)> {
    use bicraft_view::control::To;
    let connected = relay.connected();
    let map = views.viewers.lock().unwrap_or_else(|e| e.into_inner());
    let Some(v) = v else {
        let page = connected.into_iter().rev().find(|k| {
            map.get(k)
                .is_some_and(|x| x.owner == caller.key && x.doc.is_none())
        });
        return match page {
            Some(page) => Ok(To {
                page: Some(page),
                doc: None,
            }),
            None => Err((
                Status::Unavailable,
                "none of your app pages is connected: open /w/<id>/view/app/ (or name a view with ?v=)"
                    .into(),
            )),
        };
    };
    let gone = || {
        (
            Status::NotFound,
            "no such view (expired, or not yours)".to_string(),
        )
    };
    if !is_hex(v, 32) {
        return Err(gone());
    }
    let x = map.get(v).filter(|x| x.owner == caller.key).ok_or_else(gone)?;
    if x.doc.is_none() {
        return Ok(To {
            page: Some(v.to_string()),
            doc: None,
        });
    }
    match (&x.parent, &x.file) {
        (Some(page), Some(file)) => Ok(To {
            page: Some(page.clone()),
            doc: Some(file.clone()),
        }),
        _ => Err((
            Status::Conflict,
            "this document view was not opened by an app page (a native client's): drive that client instead"
                .into(),
        )),
    }
}

// ---------------------------------------------------------------------------------------------
// Browser login

/// `POST /w/<id>/view/login`: a bearer-authenticated caller (an API token, an OIDC token, or
/// the proxy's headers) gets a one-time URL that logs a browser in to this workspace's viewer.
fn login(
    stream: &mut Conn,
    peer: IpAddr,
    state: &State,
    head: &Head,
    host: &str,
    id: &str,
) -> Result<Done, Reject> {
    if head.method != "POST" {
        bicraft_http::respond_status(stream, Status::MethodNotAllowed, &[("Allow", "POST")]);
        return Ok(Done::Answered);
    }
    let Some(auth) = &state.config.auth else {
        return Err(err(
            Status::NotFound,
            "this server has no authentication: open the viewer page directly",
        ));
    };
    // an auth proxy's cookie signs a request another site makes: its links would push out the caller's
    origin_checks(state, head, host).map_err(|why| err(Status::Forbidden, why))?;
    // credentials only (never the cookie: a login cannot extend itself)
    let base = public_base(state, auth, host);
    state.admit_peer(peer).map_err(Reject::for_files)?;
    let (identity, session) = auth
        .authenticate_session(
            peer,
            super::client_cert(),
            |n| head.header(n),
            &[format!("{base}/w/{id}/mcp"), base.clone()],
        )
        .map_err(|d| {
            state.auth_failed(peer);
            unauthorized(
                auth,
                &d,
                &format!("{base}{}/w/{id}/mcp", super::RESOURCE_METADATA_PATH),
            )
            .for_files()
        })?;
    state
        .admit_identity(&identity_key(&identity))
        .map_err(Reject::for_files)?;
    if auth.access(&identity, id).is_none() || state.workspace_dir(id).is_none() {
        return Err(Reject::plain(
            Status::NotFound,
            super::WORKSPACE_NOT_FOUND,
            "no such workspace",
        ));
    }
    // a token identity's login is bound to the token's secret ([`current_identity`])
    let credential = token_hash(&identity, head);
    let code = bicraft_auth::tokens::random_hex(32).map_err(|e| err(Status::InternalError, &e))?;
    let kept = logins::change(state, |logins, now| {
        logins.purge(now);
        logins.code_room(&identity);
        if logins.codes.len() >= MAX_CODES {
            return (false, false);
        }
        logins.codes.insert(
            bicraft_auth::tokens::digest(&code),
            Pending {
                identity,
                workspace: id.to_string(),
                credential,
                session,
                expires: now.checked_add(CODE_TTL).unwrap_or(now),
                kept: false,
            },
        );
        (true, true)
    });
    if !kept {
        return Err(busy(state, "too many pending logins; try again in a minute"));
    }
    let body = json!({
        "url": format!("{base}/w/{id}/view/login/{code}"),
        "expires_in": CODE_TTL.as_secs(),
    });
    let _ = bicraft_http::write_response(
        stream,
        Status::Ok,
        "application/json",
        &[("Cache-Control", "no-store")],
        body.to_string().as_bytes(),
    );
    Ok(Done::Answered)
}

/// `GET /w/<id>/view/login/<code>`: redeems a one-time code (single use, 60 s) for the login
/// cookie, then sends the browser to the page.
fn redeem(
    stream: &mut Conn,
    state: &State,
    head: &Head,
    host: &str,
    id: &str,
    code: &str,
) -> Result<Done, Reject> {
    if head.method != "GET" {
        bicraft_http::respond_status(stream, Status::MethodNotAllowed, &[("Allow", "GET")]);
        return Ok(Done::Answered);
    }
    let invalid = || {
        err(
            Status::NotFound,
            "this login link is invalid, expired or already used",
        )
    };
    let Some(auth) = &state.config.auth else {
        return Err(invalid());
    };
    if !is_hex(code, 64) {
        return Err(invalid());
    }
    let sid = bicraft_auth::tokens::random_hex(32).map_err(|e| err(Status::InternalError, &e))?;
    logins::change(state, |logins, now| {
        // single use: the code goes whatever happens next
        let Some(pending) = logins.redeem(&bicraft_auth::tokens::digest(code)) else {
            return (Err(invalid()), false);
        };
        let current = current_identity(
            auth,
            &pending.identity,
            pending.credential,
            pending.session.as_ref(),
        );
        if pending.expires <= now
            || pending.workspace != id
            || current.is_none_or(|current| auth.access(&current, id).is_none())
        {
            return (Err(invalid()), true);
        }
        logins.purge(now);
        logins.login_room(&pending.identity);
        if logins.sessions.len() >= MAX_LOGINS {
            return (Err(busy(state, "too many viewer logins; try again later")), true);
        }
        logins.sessions.insert(
            bicraft_auth::tokens::digest(&sid),
            Login {
                identity: pending.identity,
                workspace: id.to_string(),
                credential: pending.credential,
                session: pending.session,
                expires: now.checked_add(LOGIN_TTL).unwrap_or(now),
                idle_until: now.checked_add(LOGIN_IDLE).unwrap_or(now),
                kept: false,
            },
        );
        (Ok(()), true)
    })?;
    let secure = if expected_origin(state, host).starts_with("https://") {
        "; Secure"
    } else {
        ""
    };
    let cookie = format!(
        "{COOKIE}={sid}; Path=/w/{id}/; Max-Age={}; HttpOnly; SameSite=Lax{secure}",
        LOGIN_TTL.as_secs()
    );
    let location = format!("/w/{id}/view/");
    bicraft_http::respond_status(
        stream,
        Status::SeeOther,
        &[
            ("Location", location.as_str()),
            ("Set-Cookie", cookie.as_str()),
            ("Cache-Control", "no-store"),
        ],
    );
    Ok(Done::Answered)
}

/// `POST …/api/logout?v=<view>` (the view's token, same-origin checks): ends the login this
/// browser's cookie names and clears the cookie. With `{"all": true}`, an owner ends every
/// browser login of the workspace, the links not opened yet included (403 for anyone else). Answers `{"ok": true, "ended": n}`:
/// `ended` is 0 when the caller signed in another way (an auth proxy's headers, a bearer
/// token), whose session belongs to that provider.
#[allow(clippy::too_many_arguments)]
fn logout(
    stream: &mut Conn,
    state: &State,
    views: &Views,
    caller: &Caller,
    head: &Head,
    rest: Vec<u8>,
    host: &str,
    id: &str,
) -> Result<Done, Reject> {
    let found = view_of(views, caller, head, state.now_ms())?;
    if let Err(why) = same_origin(state, head, host, &found.token) {
        super::reqlog::error("forbidden");
        return Err(err(Status::Forbidden, why));
    }
    let length = head.content_length.unwrap_or(0);
    if length > MAX_SESSION_BODY {
        return Err(err(Status::PayloadTooLarge, "the body is too large"));
    }
    let all = if length == 0 {
        false
    } else {
        let body = bicraft_http::read_body(stream, rest, length, state.config.body_deadline)
            .map_err(|status| err(status, status.line()))?;
        match serde_json::from_slice::<Value>(&body) {
            Ok(Value::Object(o)) => match o.get("all") {
                None | Some(Value::Bool(false)) => false,
                Some(Value::Bool(true)) => true,
                Some(_) => return Err(err(Status::BadRequest, "`all` is true or false")),
            },
            _ => return Err(err(Status::BadRequest, "the body must be a JSON object")),
        }
    };
    if all && caller.access < Access::Owner {
        return Err(err(
            Status::Forbidden,
            "ending every login of a workspace is for its owners",
        ));
    }
    let own = cookie(head)
        .filter(|v| is_hex(v, 64))
        .map(bicraft_auth::tokens::digest);
    let ended = if all || own.is_some() {
        logins::change(state, |logins, _| {
            if all {
                logins.end_codes(|p| p.workspace == id);
            }
            let ended = logins.end(|k, l| l.workspace == id && (all || Some(*k) == own));
            (ended, all || ended > 0)
        })
    } else {
        0
    };
    // the page's own view goes too (its session outside the lock)
    let gone = remove_view(views, &found.vid);
    drop(gone);
    views.wake();
    let secure = if expected_origin(state, host).starts_with("https://") {
        "; Secure"
    } else {
        ""
    };
    let clear = format!("{COOKIE}=; Path=/w/{id}/; Max-Age=0; HttpOnly; SameSite=Lax{secure}");
    let _ = bicraft_http::write_response(
        stream,
        Status::Ok,
        "application/json; charset=utf-8",
        &[("Cache-Control", "no-store"), ("Set-Cookie", clear.as_str())],
        json!({"ok": true, "ended": ended}).to_string().as_bytes(),
    );
    Ok(Done::Answered)
}

/// `POST /oidc/backchannel-logout`, a form with `logout_token`: an OIDC provider says that a
/// session ended (OpenID Connect Back-Channel Logout 1.0, §2.5 to §2.8). The browser logins and
/// the login links made with that session's tokens end. 200 once done, whether there were some or
/// not; 400 for a token that is refused; 404 when no issuer's logouts are taken.
pub(super) fn backchannel_logout(
    stream: &mut Conn,
    peer: IpAddr,
    state: &State,
    head: &Head,
    rest: Vec<u8>,
) -> Result<Done, Reject> {
    let Some(auth) = state.config.auth.as_ref().filter(|a| a.takes_logouts()) else {
        bicraft_http::respond_status(stream, Status::NotFound, &[]);
        return Ok(Done::Answered);
    };
    if head.method != "POST" {
        bicraft_http::respond_status(stream, Status::MethodNotAllowed, &[("Allow", "POST")]);
        return Ok(Done::Answered);
    }
    state.admit_peer(peer).map_err(Reject::for_files)?;
    let length = head.content_length.unwrap_or(0);
    if length > bicraft_auth::logout::MAX_BODY {
        return Err(err(Status::PayloadTooLarge, "the body is too large"));
    }
    let body = bicraft_http::read_body(stream, rest, length, state.config.body_deadline)
        .map_err(|status| err(status, status.line()))?;
    let token = bicraft_auth::logout::token_of(&body);
    let (status, answer) = match auth.logout(&token) {
        Ok(ended) => {
            let dir = state.config.logins_dir.as_deref();
            logins_kept(state, state.signed_out.keep(dir, auth));
            let ends = |s: &Option<ProviderSession>| s.as_ref().is_some_and(|s| ended.ends(s));
            let gone = logins::change(state, |logins, _| {
                logins.end_codes(|p| ends(&p.session));
                (logins.end(|_, l| ends(&l.session)), true)
            });
            state.log(
                "info",
                "viewer",
                &format!("bicraft serve: a sign-out at the provider ended {gone} viewer login(s)"),
            );
            (Status::Ok, json!({}))
        }
        Err(why) => {
            state.auth_failed(peer);
            (
                Status::BadRequest,
                json!({"error": "invalid_request", "error_description": why}),
            )
        }
    };
    let _ = bicraft_http::write_response(
        stream,
        status,
        "application/json",
        &[("Cache-Control", "no-store")],
        answer.to_string().as_bytes(),
    );
    Ok(Done::Answered)
}

/// Document views open now, per workspace (sorted): editors' (`DocView::Edit`) and readers'
/// (`/metrics`).
pub(super) fn doc_view_counts(state: &State) -> Vec<(String, usize, usize)> {
    let views: Vec<(String, Arc<Views>)> = state
        .views
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|(k, v)| (k.clone(), Arc::clone(v)))
        .collect();
    let mut out: Vec<(String, usize, usize)> = views
        .into_iter()
        .filter_map(|(id, v)| {
            let map = v.viewers.lock().unwrap_or_else(|e| e.into_inner());
            let (mut edit, mut read) = (0usize, 0usize);
            for x in map.values() {
                match &x.doc {
                    Some(DocView::Edit(_)) => edit = edit.saturating_add(1),
                    Some(DocView::Read(_)) => read = read.saturating_add(1),
                    None => {}
                }
            }
            (edit > 0 || read > 0).then_some((id, edit, read))
        })
        .collect();
    out.sort();
    out
}

/// Open views and logins now (`/metrics`).
pub(super) fn counts(state: &State) -> (usize, usize) {
    let views: Vec<Arc<Views>> = state
        .views
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .map(Arc::clone)
        .collect();
    let open = views
        .iter()
        .map(|v| v.viewers.lock().unwrap_or_else(|e| e.into_inner()).len())
        .fold(0usize, usize::saturating_add);
    let logins = state
        .logins
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .sessions
        .len();
    (open, logins)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_and_cookies() {
        assert_eq!(route("/w/a/view"), Some(("a", "")));
        assert_eq!(route("/w/a/view/"), Some(("a", "/")));
        assert_eq!(route("/w/a/view/api/state"), Some(("a", "/api/state")));
        for bad in ["/w/a/viewer", "/w/../view", "/w/a", "/view", "/w//view"] {
            assert_eq!(route(bad), None, "{bad}");
        }
        let head = bicraft_http::parse_head(
            b"GET / HTTP/1.1\r\nCookie: a=b; bicraft_view=abc ; c=d\r\n\r\n",
            &bicraft_http::Limits::default(),
            &[],
        )
        .unwrap();
        assert_eq!(cookie(&head), Some("abc"));
        assert!(is_hex(&"a".repeat(64), 64) && !is_hex(&"A".repeat(64), 64) && !is_hex("ab", 64));
    }

    /// A thin report says where its model is published to those who sign in, not to a frame.
    #[test]
    fn a_frame_is_not_told_where_a_thin_reports_model_is() {
        let thin = json!({
            "source": {"kind": "package", "live_connection": {"data_source": "workspace-of-hr", "catalog": "Pay"}},
            "model_error": "the model is a live connection to workspace-of-hr",
            "report": {"pages": []},
        });
        for (frame, told) in [(false, true), (true, false)] {
            let mut snap = thin.clone();
            readers_part(&mut snap, frame);
            assert_eq!(snap.to_string().contains("workspace-of-hr"), told, "{snap}");
            // it still says that there is no model
            assert!(snap["model_error"].is_string());
        }
    }

    fn caller(key: &str) -> Caller {
        Caller {
            key: key.into(),
            access: Access::Reader,
            roles: None,
            embed: None,
            embed_scope: None,
            embed_expires: None,
            embed_exports: None,
            embed_lang: None,
            signed_in: true,
            held: None,
        }
    }

    /// A server that runs for weeks keeps nothing for the views that closed or moved to another file.
    #[test]
    fn what_was_kept_for_a_view_goes_with_it() {
        let views = Views::new(Arc::default());
        for (vid, source) in [("one", "editor:a.pbip"), ("two", "copy:b.pbip")] {
            let mut v = Viewer::new(&caller("rd"), "t", 0, None);
            v.source = source.into();
            views.viewers.lock().unwrap().insert(vid.into(), v);
            views
                .assets
                .lock()
                .unwrap()
                .insert(source.into(), AssetMap::default());
            let kept = Kept {
                key: SnapKey {
                    stamp: Session::new().snapshot_stamp().unwrap(),
                    minute: None,
                    seq: 0,
                    served: "copy",
                    editor: false,
                    embed_admin: false,
                    storage: None,
                    outside: false,
                    embed_exports: None,
                    doc: false,
                    roles: None,
                    language: None,
                    drawn: false,
                },
                head: Arc::from(&b"{"[..]),
                tail: Arc::from(&b"}"[..]),
                source: source.into(),
                assets: AssetMap::default(),
                drawings: AssetMap::default(),
                used: 0,
            };
            views.kept.lock().unwrap().keep(vid, kept);
        }
        assert!(remove_view(&views, "two").is_some());
        let sources: Vec<String> = views.assets.lock().unwrap().keys().cloned().collect();
        assert_eq!(sources, ["editor:a.pbip"]);
        let kept: Vec<String> = views.kept.lock().unwrap().by_view.keys().cloned().collect();
        assert_eq!(kept, ["one"]);
    }

    /// One identity's exports push out its own, not the one another waits for.
    #[test]
    fn one_identitys_exports_leave_the_others_offered() {
        let views = Views::new(Arc::default());
        let make = |view: &str, who: &str| offer(&views, view, &caller(who), "a.csv", b"x".to_vec()).unwrap();
        make("v", "other");
        // from as many views: one view's exports push out its own first
        for i in 0..MAX_DOWNLOADS * 2 {
            make(&format!("v{i}"), "busy");
        }
        let list = views.downloads.lock().unwrap();
        assert_eq!(list.len(), MAX_DOWNLOADS);
        assert_eq!(list.iter().filter(|d| d.owner == "other").count(), 1);
    }

    /// A proxy's headers say who asks at each request: a stream opened with them does not stand for
    /// them for ever.
    #[test]
    fn a_stream_only_a_request_can_check_ends_after_a_while() {
        let dir = crate::tempdir::TempDir::new("viewer-stream-life");
        std::fs::create_dir_all(dir.path().join("a")).unwrap();
        let mut c = bicraft_auth::AuthConfig::default();
        c.merge_json(
            &json!({"proxy": {"trusted": ["127.0.0.1/32"]},
                    "acl": [{"subject": "user:ana", "workspaces": ["a"], "access": "reader"}]}),
            Path::new("."),
        )
        .unwrap();
        let config = crate::HttpConfig {
            auth: Some(Arc::new(Authenticator::new(c).unwrap())),
            ..crate::HttpConfig::default()
        };
        let server = crate::HttpServer::start("127.0.0.1:0".parse().unwrap(), dir.path(), config).unwrap();
        let head = bicraft_http::parse_head(
            b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Forwarded-User: ana\r\n\r\n",
            &bicraft_http::Limits::default(),
            &[],
        )
        .unwrap();
        let peer = "127.0.0.1".parse().unwrap();
        let ana = authenticate(&server.state, peer, &head, "127.0.0.1", "a", false)
            .ok()
            .unwrap();
        assert!(still_in(&server.state, &ana, "a", Duration::from_secs(60)));
        assert!(!still_in(&server.state, &ana, "a", STREAM_LIFE));
    }

    #[test]
    fn a_split_snapshot_joins_to_its_json() {
        let snap = json!({"version": 1, "a\"b": [1, "x\n"], "last_command": {"id": "x", "error": "é\\"},
                          "model": {"tables": ["é"]}, "z": {"k": null}});
        let model = serde_json::to_vec(&snap["model"]).unwrap();
        let (before, last, after) = split_snapshot(&snap, &model).unwrap();
        assert_eq!(
            [&before[..], &last, &after[..]].concat(),
            serde_json::to_vec(&snap).unwrap()
        );
        assert_eq!(last, serde_json::to_vec(&snap["last_command"]).unwrap());
        assert!(split_snapshot(&json!({"version": 1}), b"null").is_none());
    }

    #[test]
    fn pending_data_is_detected() {
        let snap = |data: Value| json!({"report": {"pages": [{"visuals": [{"fields": [{"name": "x"}], "data": data}]}]}});
        assert!(data_pending(&snap(json!(null))));
        assert!(!data_pending(&snap(json!({"status": "ok"}))));
        assert!(!data_pending(&json!({"report": {"pages": "x"}})));
    }
}
