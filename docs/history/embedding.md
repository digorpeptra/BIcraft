# Embedding a report in another site

Status: implemented 2026-12-16, revocation and renewal in the frame 2026-12-17, the ended-access
message 2026-12-21 (G162; code
`crates/auth/src/embed.rs`, `crates/mcp/src/http/viewer.rs`, `crates/ui/src/reading.rs`,
`apps/bicraft-web/src/protocol.rs`, `apps/bicraft-web/src/web.rs`). Sources: BIcraft's own design;
the framing rule is the `frame-ancestors` directive of Content Security Policy Level 2, the token is
an HMAC-SHA-256 over BIcraft's own payload, the renewal message uses the HTML standard's
`window.postMessage`.

`bicraft-cli serve` can show one report inside a page of another site, an intranet portal or an
application, in an `<iframe>`. The person looking at it does not sign in to BIcraft: the site that
frames the report asks BIcraft for a short-lived **embed token** that opens that one report, as a
reader, under the model roles the site chose, and puts it in the frame's address. The report
appears alone, without BIcraft's ribbon, panes or status bar, and every reading interaction works:
slicers, cross-highlighting, drill, tooltips, bookmark and page navigators, buttons and the page
tabs.

Readers who sign in to BIcraft itself get the **viewer** described at the end: the report with its
page tabs and the reader's tools, nothing that edits.

## Turning it on

Two settings, both off by default; a server with neither has no embed page and frames nothing.

| Setting | Flag | Environment | Auth config file | Helm (`deploy/helm/bicraft`) |
|---|---|---|---|---|
| Origins allowed to frame the embed page | `--embed-origin ORIGIN` (repeatable) | `BICRAFT_EMBED_ORIGINS` (comma-separated) | `"embed_origins": [...]` | `viewer.embed.origins` |
| Secret embed tokens are signed with | `--embed-secret-file FILE` | `BICRAFT_EMBED_SECRET_FILE` | `"embed_secret_file": "..."` (relative to the file) | `viewer.embed.existingSecret` + `key` (mounted as a file) |

Both need an authentication mode (`--api-tokens`, OIDC, the trusted proxy or `--auth-config`):
the person who issues tokens is an owner of the workspace (docs/dev/auth.md, "Roles").

An origin is `https://host[:port]` (or `http://` for a test on one machine): a scheme, a host and
an optional port, nothing else. A path, a query, a user name, `*` or a wildcard host is refused at
start with the reason. The startup log says how many origins may frame the embed page and whether
embed tokens are on; it never shows the secret.

The secret is at least 32 bytes, read once at start (trailing whitespace dropped). Make one with

```sh
bicraft-cli serve token embed-secret > embed.secret   # 64 hex digits; keep the file owner-only
```

```sh needs-server
bicraft-cli serve --root /srv/ws --api-tokens tokens.json --grant token:portal=sales \
  --embed-origin https://intranet.example.com --embed-secret-file embed.secret
```

On Kubernetes, put the secret in a Secret and name it in `viewer.embed.existingSecret`; the chart
mounts it read-only and sets `BICRAFT_EMBED_SECRET_FILE` (the secret is never in the
environment).

With the workspace controller (`deploy/helm/bicraft-controller`, docs/dev/kubernetes.md) the same
settings are `workspaces.pod.embed.origins`, `.existingSecret` and `.key`: every workspace pod gets
the origins and the secret, and the controller gets the secret too, because its gateway sits in
front of the pods. The gateway forwards the embed page `/w/<id>/view/embed/` and its files to a
running workspace without credentials. Asking for the page wakes nothing: a workspace that sleeps is
answered with a page that says the report is opening, asks with the frame's token (which wakes the
workspace once the gateway has checked it) and loads again (docs/dev/kubernetes.md, "The gateway"). A
renewed token posted to the frame during that wait is not taken. The gateway forwards a view request carrying an embed
token only once it has checked the token's signature and workspace (a forged token never wakes a
pod; the pod checks the token again, with its revocations), and names owners to the pods as owners,
so they issue and revoke tokens through it.

## Framing

The embed page is `/w/<id>/view/embed/`. It is the only page a server lets another site frame:
its `Content-Security-Policy` says `frame-ancestors <the allowed origins>`. Every other page, the
viewer, the browser app at `/view/app/`, the login pages and every error page, keeps
`frame-ancestors 'none'`, with or without embedding. Without allowed origins the embed page is
not framed by anyone (`'none'`), and with embedding off entirely it answers 404.

The embed page keeps its address and is the browser app, as it has always been; the reader's viewer
at `/view/` opens the same app since 2026-12-23 (`--ui html`: the HTML page, removed in 0.17.0).

The embed page itself holds no data and needs no credentials: it is the browser app, which reads
its token and asks for the report with it. It answers the same for every well-formed workspace id,
so it says nothing about which workspaces exist.

## Issuing a token

An embed token names one workspace, one file in it, the reader access, its expiry, and
optionally the model roles and the user name the report is filtered with. It is issued by the
site's back end, never in the browser of the person who looks at the report.

From the app connected to the server ("The owner's screen"), over HTTP, or from the command line.
Over HTTP, by an owner of the workspace (an editor or a reader gets 403; without embed tokens on,
404):

```http
POST /w/sales/view/embed-token
Authorization: Bearer <an owner's API token or OIDC access token>
Content-Type: application/json

{"file": "reports/sales.pbip", "ttl_secs": 900, "model_roles": ["East"], "user": "ana@example.com"}
```

```json
{"token": "bce_…", "expires_at": 1797400000, "expires_in": 900, "id": "3f9c…",
 "page": "https://bi.example.com/w/sales/view/embed/"}
```

`page` is the address of the embed page to frame, with the token in its fragment (`page#token=bce_…`).

`id` is the token's id (128 random bits in hex), by which an owner revokes it; it is not a
credential.

Or from the command line, with the secret file (no server needed):

```sh
bicraft-cli serve token embed --secret-file embed.secret --workspace sales \
  --file reports/sales.pbip --ttl 900 --role East --user ana@example.com --allow-export pdf
```

| Field | Meaning |
|---|---|
| `file` | the workspace-relative path of a file the workspace has (checked as a `file.open` path) |
| `ttl_secs` | lifetime, 60 s to 24 h; default 1 h |
| `model_roles` | the model roles applied to everything the report reads (docs/dev/auth.md, "Model roles"); none: the report unfiltered |
| `user` | what `USERPRINCIPALNAME()` and `USERNAME()` return, for row filters written on them; needs at least one role |
| `export` | what the frame's reader may export, a list of `"pdf"` (the page to PDF, and Print) and `"data"` (a visual's Export data); `--allow-export pdf` and `--allow-export data` on the command line; none by default ("Export and print") |
| `custom_data` | what `CUSTOMDATA()` returns, for row filters and measures written on it (`--custom-data TEXT` on the command line): 1 to 1024 characters, no control character; needs at least one role; blank when not given |

| `lang` | the language of the words BIcraft writes in the report and around it, a language tag (`fr-FR`; `--lang TAG` on the command line), before the reader's own ([server-mode.md](server-mode.md#the-readers-language-2026-12-30)); the reader's browser decides when not given. One BIcraft has no phrases of is said in the answer's `note` |

`custom_data` suits a site whose readers are not people the model knows: the site puts its tenant or
customer number there and one role filters on it (`[Tenant] = CUSTOMDATA()`). It is signed with the
rest of the token but not encrypted: whoever holds the token can read it, so it must not be a
secret. A token too long to be accepted (8 KiB, many long role names) is not issued.

The server logs that a token was issued for the workspace, its lifetime and how many roles it
carries; never the token. The command line prints the token on stdout and its id and expiry on
stderr.

## Revoking a token

An owner of the workspace can end one token before it expires (an editor or a reader gets 403;
without embed tokens on, 404):

```http
POST /w/sales/view/embed-revoke
Authorization: Bearer <an owner's API token or OIDC access token>
Content-Type: application/json

{"token": "bce_…"}
```

or `{"id": "3f9c…"}` with the id the token was issued with. The answer is
`{"revoked": true, "id": "3f9c…", "until": 1797400000}`, or `{"revoked": false, "reason":
"expired"}` for a token that has expired already (nothing to do). From then on the token is refused
with 401 and `embed token revoked` (with `WWW-Authenticate: Bearer error="invalid_token"`), and
the views it opened close at once: an open frame says that access has ended ("When access ends").

The server keeps the revoked ids until each token's own expiry (a token named by its id alone: for
the longest life of a token, 24 h), then forgets them; it keeps 4096 at most for a workspace (and
32,768 in all), and refuses a revocation past that with 409 (rotate the secret instead). With `--viewer-logins-dir`, the list is
kept in that folder (`embed-revoked.json`, owner-only, ids and times only, never a token) and read
back at start, so a revocation survives a restart; without it, a restart forgets the list. 
**Replicas** given the same `--viewer-logins-dir`, on a volume they share, share the list: a token
revoked at one is refused at the others from their next request, and their open frames on it close
within about a second. A `--read-only` server serves owners as readers and so takes no revocation
itself, but it applies those of a writable server that shares its folder. A change takes a lock on the
folder (`embed-lists.lock`); on a file system without locks it is made all the same and the log says
so. A replica that can no longer read the folder keeps refusing what it knew to be revoked, and logs
why. The folder also holds the browser logins, which are not shared: each process writes its own list
over the others', and a sign-out ends the login on the process that served it. So give replicas one
folder only where nobody signs in through the viewer page, or keep each person on one replica. Without
a shared folder each process keeps its own list, and rotating the secret is the way to cancel tokens
early. The Helm charts mount such a folder for a single pod (`viewer.logins.enabled`,
`workspaces.pod.viewerLogins`), not for replicas.

A token revoked in a frame that is being renewed (below) stays revoked: the site's new token is
another token, with its own id.

## Renewal in the frame

The site does not need to reload the frame when its token nears its expiry: it asks its back end
for a new token for the same file (the same model roles, user and custom data, so the frame keeps its view,
its page, slicers and selections; its `lang` may be another, the open report then turns to it) and posts it to the frame:

```js
frame.contentWindow.postMessage(
  { type: "bicraft-embed-token", token: newToken },
  "https://bi.example.com"            // the BIcraft server's origin, never "*"
);
```

The app takes it only when the message comes from the frame's parent page, from one of the
origins the server allows to frame the embed page (`--embed-origin`, exactly, scheme and port
included), and when the new token names the same workspace and the same file as the one it holds;
it then sends it on its next requests, and the event stream takes it when it reconnects. It
answers the parent page, at that origin only:

| Message from the frame | Meaning |
|---|---|
| `{type: "bicraft-embed-token-result", accepted: true}` | the new token is in use |
| `{type: "bicraft-embed-token-result", accepted: false, reason: "…"}` | refused: not an embed token, or a token for another report |

A message from any other origin is refused without an answer; messages of other types are
ignored. The server checks every token as before: the app only makes sure a new token opens the
same report, and the server lets a token of the same scope (workspace, file, roles, user, custom data) take
over the frame's view, which only that frame knows the id of. A token for another reader (other
roles, another user, other custom data or exports) is taken too, since 2026-12-30: what the first reader saw
leaves the frame at once, and the report opens for the other one on the page shown, without their slicers.
Before, the frame accepted it, kept the first reader's figures on the screen and refused every click.

A complete page that renews its frame five minutes before each expiry, its back end answering
`GET /embed-token` with the JSON of `POST /w/<id>/view/embed-token`:

```html
<!doctype html>
<meta charset="utf-8">
<title>Sales</title>
<iframe id="report" title="Sales overview" style="width:100%;height:640px;border:0"></iframe>
<script>
const server = "https://bi.example.com";
const frame = document.getElementById("report");
async function fresh() {
  const r = await fetch("/embed-token", { credentials: "same-origin" });
  return r.json();                                  // {token, expires_in, id}
}
function renewBefore(expiresIn) {
  setTimeout(async () => {
    const t = await fresh();
    frame.contentWindow.postMessage({ type: "bicraft-embed-token", token: t.token }, server);
    renewBefore(t.expires_in);
  }, Math.max(60, expiresIn - 300) * 1000);
}
window.addEventListener("message", (e) => {
  if (e.origin === server && e.data && e.data.type === "bicraft-embed-token-result" && !e.data.accepted) {
    console.warn("BIcraft refused the new token:", e.data.reason);
  }
});
fresh().then((t) => {
  frame.src = `${server}/w/sales/view/embed/?tabs=0#token=${t.token}`;
  renewBefore(t.expires_in);
});
</script>
```

## When access ends

When the token is revoked, or expires without a renewal, the frame stops asking the server, drops
the report it held (its data, its drawing, its images) and shows only this, announced to screen
readers through a live region:

> **Your access to this report has ended**
> Reload the page, or ask the owner of the report for access.

(in French for a French browser). The server ends a frame's event stream when its token expires,
so an idle frame says so too, within the second or so its reconnection takes. A token the
embedding page posts afterwards ("Renewal in the frame") brings the report back: on the frame's own
view when only the token had expired, on a new one after a revocation, which closed it, opened on
the page shown before. A server that cannot be reached, is restarting or is busy is another matter:
the frame keeps its last drawing under an error line and tries again. When the server comes back
without the frame's view (a restart, a workspace that slept, another replica), or had no room to open
one (its caps on open views, its memory), the frame opens a view by itself with its token, on the page
it showed; its slicers and filters are the report's own again.

A signed-in reader's viewer (the browser app and the HTML page) says the same when their sign-in
ends or the workspace is closed to them. An editor's window stays, with its unsaved input, under
an error that asks to sign in again.

## The frame

```html
<iframe src="https://bi.example.com/w/sales/view/embed/?page=Overview&tabs=0#token=bce_…"
        title="Sales overview" style="width:100%;height:640px;border:0"
        allow="clipboard-read; clipboard-write"></iframe>
```

The token goes in the address's **fragment** (`#token=`). Browsers never send a fragment to the
server, so it is not in the server's access log, a proxy's log or a `Referer` header. The app reads
it, removes it from the frame's address (so a copied link or the frame's history does not carry
it), and sends it as `Authorization: Bearer` on each of its requests, its event stream included
(read with `fetch`, since the browser's `EventSource` cannot send that header).

Query parameters of the embed page and of the browser app (`/w/<id>/view/app/?embed=1…`, the same
report-only view for a person signed in to BIcraft; that page is never framed):

| Parameter | Values | Default |
|---|---|---|
| `embed` | `1` or `true`: the report alone (implied on the embed page) | off |
| `page` | the page to open, by its name or its display name (any case) | the report's active page |
| `tabs` | `0` or `false` hides the page tabs | shown |
| `lang` | the language of the report's words, a language tag, unless the token gives one | the reader's |
| `play`, `pages` | the pages turn by themselves: `play=20s` ([server-mode.md](server-mode.md#a-report-on-a-wall-screen-2026-12-30)) | off |

**Keyboard.** Tab enters the frame from the page around it and goes through the report: the export
buttons when there are any, the page, each visual, then the page tabs, and out of the frame on the
other side; Shift+Tab goes back the same way (2026-12-23; before, Tab stayed among the page tabs and
never left the frame). Ctrl+Right enters the focused visual's data points or a slicer's items, the
arrows move among them, Space or Enter picks one, Escape comes back.

A `page` the report does not have opens the active page and says so in the status line.

Give the `<iframe>` a `title`: a screen reader names the frame by it, then reads the report in words
inside (docs/dev/interface.md, "Screen readers").

## The owner's screen

An owner connected to the server, from the desktop app or the browser, has an **Embed** button in
the status bar while a saved report is open and embed tokens are on. It opens **Embed tokens**:

- **Make a token** for the report open: a lifetime (15 minutes, 1 hour, 8 hours or 24 hours), the
  model roles checked in the model's list, with a role a user name and custom data, and the
  exports the frame allows (both unchecked), and the language of the frame (that of the reader's browser unless one is chosen). The token
  is shown once, with **Copy token** and **Copy HTML** (the `<iframe>` that frames the report with
  it). It is kept by the open dialog alone: closing it forgets it.
- **The tokens issued** by this server process, and by the replicas that share its folder, that still
  hold, newest first: file, roles, time
  left, exports and id, never the token, with **Revoke**.

An editor or a reader is not offered the button, and the server refuses them whatever a page
shows. The screen uses `GET /w/<id>/view/embed-tokens`, `POST …/view/embed-token` and
`POST …/view/embed-revoke`. From the screen these are signed like any other request of the view:
the session cookie, the view's id (`?v=`), its `X-Bicraft-Token` and the same origin. An owner's
API token or OIDC access token works on them too, without a view.

```http
GET /w/sales/view/embed-tokens
Authorization: Bearer <an owner's API token or OIDC access token>
```

```json
{"tokens": [{"id": "3f9c…", "file": "reports/sales.pbip", "model_roles": ["East"],
             "export": ["pdf"], "expires_at": 1797400000}],
 "complete": true, "now": 1797399100, "framed_by": ["https://intranet.example.com"],
 "page": "https://bi.example.com/w/sales/view/embed/"}
```

With `--viewer-logins-dir` the list is kept in that folder (`embed-issued.json`, owner-only, what the
screen lists and never a token), read back at start and shared by the replicas that have the same
folder ("Revoking a token"); without it, it is the process's own and starts empty after a restart. It
does not hold tokens made by `bicraft-cli serve token embed`. It keeps 256 tokens and
256 KiB of names per workspace; past that the ones that expire first are left out and `complete`
is `false` until they expire (they stay valid and can be revoked by token or id).

## What a person looking at an embedded report can do

Everything a reader does with a report: slicers, the filters a visual's header offers when the
report shows headers, cross-highlighting and cross-filtering, drill down and up, drillthrough,
tooltips and tooltip pages, the bookmark and page navigators, buttons, and the page tabs when they
are shown. Each frame is a view of its own on the server (selections, slicers and the page are not
shared with anyone).

The page they chose, their slicers and their filters end with the frame: they are not kept for a
next visit, as a signed-in reader's are ([auth.md](auth.md), "The viewer in a browser"), because the
token names no person the server knows.

They cannot edit anything, open another file, list the workspace's files, download the file, run
an engine command, open the MCP endpoint or sign in further, and they export nothing unless the
token allows it (below). The model roles and the user of the token hold for everything drawn and
exported; View as can only narrow them.

## Export and print

A frame exports nothing by default. The token may allow two things, each on its own:

| `export` | The frame offers | The server answers |
|---|---|---|
| `pdf` | **Export to PDF** and **Print** above the report, for the page shown, all the pages or a range (**Pages**: `1-3, 5`, counted as the page tabs are) | `export_pdf`, `print` |
| `data` | a visual's **Export data** (More options and the right-click menu), as the report's Export data setting allows | `export_data` |

The file holds only what the frame's reader sees: it is made under the token's model roles, user
and custom data and the view's own slicers, selections and View as. Without the permission the
server refuses the request (403, `this embed token does not allow this export`) whatever the page
shows. A frame never gets the other viewer exports (a PNG of a page, the model's documentation,
Convert, Redact a copy). A PDF asked for with a token that does not allow `data` leaves out the tables of its
charts' values that screen readers are given ([render.md](../dev/render.md#pdf-and-printing)). The permissions are signed in the token and are part of its scope: a
token with others opens a view of its own. A permission holds until the token expires or is
revoked.

Since 2026-12-30 the frame says beside the buttons, and to a screen reader, what became of the file: "Downloaded",
with its name, or "Sent to your browser's print dialog"; until the next export or another page.

The permissions gate the files the server makes. What a frame shows, a visual's records
included, can still be copied from the screen.

## Security model

- **Signature.** A token is `bce_` + base64url(payload) + `.` + base64url(HMAC-SHA-256(secret,
  `bicraft-embed-v1.` + payload)). The signature is checked first, in constant time; nothing of an
  unsigned payload is read.
- **Scope.** A token opens one file of one workspace as a reader. It is refused (401, with
  `WWW-Authenticate: Bearer error="invalid_token"`) when it is malformed, tampered with, signed with
  another secret, expired or issued more than 60 s in the future, and refused with 403 when it is
  for another workspace, not reader-scoped, or used to ask for another file. The answers say which class of
  refusal it is, never the token, the secret or the payload.
- **Reach.** An embed token is accepted on the embed view's API only (`api/session`, `api/state`,
  `api/events`, `api/interact`, `api/close`, its images and its viewer exports): never on the MCP
  endpoint, the file routes, the viewer's own pages, the login and logout routes,
  `embed-token` or `embed-revoke`.
- **What a token reaches**, each checked by `an_embed_token_reaches_its_views_routes_and_no_other`
  (`crates/mcp/tests/http_viewer/embed.rs`). Under `/w/<id>/view/`, with `v` the view it opened:

  | Request | Answer |
  |---|---|
  | `POST api/session` | a new view of the token's file: its id and its own token; another file: 403 |
  | `GET api/state?v=` | the report as the token's roles let it be seen ("What the frame is sent") |
  | `GET api/events?v=` | that the view changed, never what; ends with the token |
  | `POST api/interact?v=` (the view's token too) | the page, slicers, filters of unlocked cards, selection, drill, sort, tooltip, bookmarks, focus, a visual's rows and records, View as (narrower only); an export only as the token allows, else 403 |
  | `GET api/download/<id>?v=` (the view's token too) | the file an allowed export just made |
  | `GET api/first?v=&w=&h=&d=` | the page drawn for a phone that opens it, then that view's snapshot ([interface.md](../dev/browser-app.md#the-first-page-on-a-phone)) |
  | `GET api/contrast/<page>?v=`, `api/drawn/<page>?v=`, `api/asset/<id>?v=` | the page drawn for that view, an image of its snapshot |
  | `GET api/font/…` | glyphs for characters the app lacks; nothing of the report |
  | `POST api/close?v=` (the view's token too) | closes the view |

  A view another token opened is 404 to it, unless that token has the same scope (a renewal). Every
  other route of the viewer answers 403; the MCP endpoint and the files 401; another workspace 403 or
  401. `embed/` and its files need no token and hold no data.
- **No cookies.** The embed page sets and reads no cookie, so a page of another site cannot use
  the framed page's credentials (no cross-site request forgery through the frame).
- **Expiry, renewal, revocation and rotation.** When a token expires the frame's requests are
  refused; the site hands the frame a new token before that ("Renewal in the frame") or reloads it.
  An owner revokes one token by its id ("Revoking a token"). Changing the secret (and restarting)
  invalidates every token issued with the old one at once.
- **Renewal messages.** The frame takes a token posted from its parent page at an allowed origin
  only, for the same workspace and file, and answers that origin only; the server still checks
  every token.
- **Caps.** An embed frame is a reader's document view, counted against the server's view caps
  like any other (docs/dev/server-mode.md, "Caps"); each token is its own identity for those caps.

- **What the frame is sent.** Its report as drawn, and of the model the names, types and formats the
  drawing needs: no DAX or M text, no role or row filter, no saved query or script, no data source,
  nor the service a thin report's model is on, and nothing another caller of the workspace did
  (2026-12-23).
- **Its one file.** The workspace's other reports are not named to a frame, their drillthrough pages
  included, and it is refused a drillthrough to or from one (403, the same answer whether the file
  exists or not): a page that drills through to another report does not offer it in a frame
  (2026-12-23).

## The viewer for readers

A reader who signs in to BIcraft (docs/dev/auth.md, "The viewer in a browser"), and every caller of a
server started with `--read-only`, gets the viewer instead of the editing app: the report with
its page tabs and a toolbar of the reader's tools: Filters (unless the report hides the pane from
readers; a reader changes the unlocked cards for their own view only, and sees no hidden card),
Bookmarks, View as, Export to PDF, Print and Report only. There is no editing
ribbon, no Data, Build, Format, Selection or Sync slicers pane and no Power Query editor; the
engine refuses a reader's edits in any case. An editor has the full app and can switch with
**View › Reading view** (and back with **Edit report**), or show the page alone with **View ›
Report only** (Esc leaves it). These are view settings of the window, not engine commands.

## Limits

- One file per token. A token for a set of reports, or for a dashboard of tiles from several
  reports, does not exist.
- A revocation names one token: the tokens issued before it for the same frame, and those issued
  after it, are others, with their own ids.
- Without `--viewer-logins-dir`, a restart forgets the revoked ids (rotate the secret for a lasting
  cancel).
- The owner's screen has not been tried in a browser, nor the dialog Print opens, which a headless
  browser does not show.
- Checked in a browser on 2026-12-21 (release 0.10.0, Chromium): framing, drawing, cross-highlight,
  renewal, refusal of another report's token and revocation behave as described. The ended-access
  message is newer than that check. Working the report from its words was checked the same way on
  2026-12-23.
- Tried whole on 2026-12-23 in headless Chromium, on a synthetic report, by tests that can be run again
  (`apps/bicraft-cli/tests/browser_control/embedding.rs`, [checks.md](../dev/checks.md#the-browser-tests)): the page of
  "Renewal in the frame" word for word on another site, its token renewed by the page, revoked and
  given back; a site that is not allowed; two readers with their roles on two replicas; Export to PDF
  and Print; the keyboard alone and the accessibility tree; a server without room; a workspace asleep
  behind the controller's gateway, then stopped under the frame.
- The same tests pass in Firefox 162 and WebKitGTK 2.52 since 2026-12-24 (Linux; Safari itself not tried).
  Two things differ there. Firefox opens a PDF it saves in a tab of its own, as its settings say. WebKit
  refuses the page its own PDF in a frame, so Print saves the file, for the reader to print.
- Screen readers read the report's page, visuals and values from a hidden copy in words, and
  work the report there: pages, slicers, data points and drill (docs/dev/interface.md, "Screen readers"). Not
  tried with one.
